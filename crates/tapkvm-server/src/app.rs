//! Shared application state handed to every task and HTTP handler.

use crate::auth::{RateLimiter, Sessions};
use crate::config::Config;
use crate::db::Db;
use crate::events::EventLog;
use crate::hub::Hub;
use crate::netctl::NetdClient;
use crate::quality::QualityController;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Commands from the API to the input supervisor.
#[derive(Debug, Clone, Copy)]
pub enum SupervisorCmd {
    /// Quality settings changed in the DB: re-read and apply.
    ApplyQuality,
    /// Restart the video pipeline.
    Restart,
    /// The admin selected another encoder (`video.encoder_mode`).
    Encoder,
    /// Force an HDMI rescan (re-apply EDID → source re-handshakes).
    Rescan,
}

/// Fault injection for testing without hardware (`tapkvm-server serve --simulate-*`).
#[derive(Debug, Clone, Default)]
pub struct Simulation {
    /// Every `period`, report "no signal" for `duration`.
    pub input_drop: Option<(Duration, Duration)>,
    /// Every `period`, stop delivering frames (pipeline alive) for `duration`.
    pub stall: Option<(Duration, Duration)>,
    /// Toggle audio availability every N (simulates I2S wires plugged/unplugged).
    pub audio_toggle: Option<Duration>,
    pub started: Option<Instant>,
}

impl Simulation {
    fn in_window(&self, w: Option<(Duration, Duration)>) -> bool {
        let (Some((period, dur)), Some(start)) = (w, self.started) else { return false };
        let t = start.elapsed().as_secs_f64() % period.as_secs_f64();
        // The window sits at the end of each period so the stream runs first.
        t >= period.as_secs_f64() - dur.as_secs_f64()
    }
    pub fn input_dropped(&self) -> bool {
        self.in_window(self.input_drop)
    }
    pub fn stalled(&self) -> bool {
        self.in_window(self.stall)
    }
    pub fn audio_off(&self) -> bool {
        match (self.audio_toggle, self.started) {
            (Some(p), Some(s)) => (s.elapsed().as_secs_f64() / p.as_secs_f64()) as u64 % 2 == 1,
            _ => false,
        }
    }
}

/// Live info about the video input, shown on the dashboard.
#[derive(Debug, Clone, Default, Serialize)]
pub struct InputInfo {
    pub backend: String,
    pub encoder: String,
    pub device: String,
    pub source: Option<(u32, u32, u32)>,
    pub output: Option<(u32, u32, u32, u32)>,
    pub edid_profile: String,
    /// The modes that the capture card lists (D212), for the settings page.
    #[serde(skip)]
    pub card_choices: Vec<crate::v4l2::CardChoice>,
    pub zero_copy: bool,
    pub generation: u16,
    pub restarts: u64,
    pub failures: u32,
    pub delivered_fps: f32,
    /// Why only 1080p30 is in use although the encoder should do more: it was too slow.
    pub slow: Option<String>,
    /// The light stream that runs now: width, height, frames a second, kbit/s.
    pub light: Option<(u32, u32, u32, u32)>,
    pub light_fps: f32,
    /// A second stream can start when a viewer needs it.
    pub second_ready: bool,
    /// Why there is no second stream, if it is not off.
    pub second_note: Option<String>,
    pub last_error: Option<String>,
    pub lost_since: Option<i64>,
    pub pipeline: String,
    /// The variable that the command needs for its VA-API driver.
    pub va_driver: Option<String>,
    /// Plain-language diagnosis when there is no picture (G6).
    pub hint: Option<String>,
    /// The source protects its picture with HDCP (D258). `None`: the receiver did not say it.
    pub protected: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AudioInfo {
    pub source: Option<String>,
    pub reason: Option<String>,
    pub channels: Option<u8>,
    /// Samples a second that the source sends, if the receiver tells it (D251).
    pub rate: Option<u32>,
    /// The source sends sound, but it is silent.
    pub silent: bool,
    pub pipeline: String,
}

/// Persistence status for the dashboard (D31).
#[derive(Debug, Clone, Default, Serialize)]
pub struct StorageInfo {
    pub last_flush: Option<i64>,
    pub last_bytes: Option<usize>,
    pub last_sha256: Option<String>,
    pub flushes: u64,
    pub skipped: u64,
    pub last_error: Option<String>,
}

impl StorageInfo {
    pub fn record(&mut self, r: Result<&crate::db::FlushResult, String>) {
        match r {
            Ok(crate::db::FlushResult::Written { bytes, sha256 }) => {
                self.last_flush = Some(crate::db::unix_now());
                self.last_bytes = Some(*bytes);
                self.last_sha256 = Some(sha256.clone());
                self.flushes += 1;
                self.last_error = None;
            }
            Ok(_) => self.skipped += 1,
            Err(e) => self.last_error = Some(e),
        }
    }
}

/// Writable RAM directory for temporary files (backup snapshots, dumps).
/// `/run/tapkvm-server` (systemd RuntimeDirectory) on the Pi, else the temp dir.
pub fn runtime_dir() -> std::path::PathBuf {
    let p = std::env::var("TAPKVM_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("/run/tapkvm-server"));
    if std::fs::create_dir_all(&p).is_ok() && std::fs::metadata(&p).map(|m| !m.permissions().readonly()).unwrap_or(false) {
        p
    } else {
        let t = std::env::temp_dir().join("tapkvm-server");
        let _ = std::fs::create_dir_all(&t);
        t
    }
}

/// Exclusive lock on the runtime folder, held by the running server: the control socket and
/// the tunnel socket are there. A second server with another data folder would replace them
/// and send its own settings to the same root helper.
/// The lock is on the folder itself, not on a file in it: root and the service account can
/// both open it. It ends with the process, so a restart finds the folder free.
#[cfg(unix)]
pub fn lock_runtime_dir() -> anyhow::Result<Option<std::fs::File>> {
    let dir = runtime_dir();
    // A folder that cannot be locked at all stops nothing: the check is only a guard.
    let (f, free) = match std::fs::File::open(&dir).and_then(|f| crate::db::lock_within_a_second(&f).map(|free| (f, free))) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("cannot lock the runtime folder {}: {e}", dir.display());
            return Ok(None);
        }
    };
    anyhow::ensure!(
        free,
        "another tapkvm-server already runs on this computer ({}). For a second one set TAPKVM_RUNTIME_DIR to another folder and use --no-netd",
        dir.display()
    );
    Ok(Some(f))
}

pub struct App {
    pub cfg: Config,
    pub db: Arc<Db>,
    /// Device tokens (SQLite) + RAM-only web/stream sessions and pairing codes.
    pub sessions: Sessions,
    /// device id -> (last_seen unix, ip), flushed to SQLite every 10 min (D21).
    pub seen: Mutex<HashMap<i64, (i64, String)>>,
    pub hub: Arc<Hub>,
    pub events: Arc<EventLog>,
    pub netd: NetdClient,
    pub quality: Mutex<QualityController>,
    pub input: Mutex<InputInfo>,
    pub audio: Mutex<AudioInfo>,
    pub sup_tx: mpsc::Sender<SupervisorCmd>,
    pub login_ip: RateLimiter,
    /// Concurrent password checks (argon2 is slow on purpose; see api::check_password).
    pub password_checks: tokio::sync::Semaphore,
    pub login_user: RateLimiter,
    /// (user, address) pairs that signed in before (security review A6).
    pub login_known: crate::auth::KnownGood,
    /// Wrong TOTP/recovery codes per user (sign-in, elevation, TOTP off). Not
    /// reset by a correct password, so a known password doesn't allow guessing.
    pub totp_limit: RateLimiter,
    pub tls_fingerprint: String,
    /// The name shown to people: `[server] name`, else the hostname. See [`App::server_name`].
    pub name: std::sync::RwLock<String>,
    pub started: Instant,
    pub sim: Simulation,
    pub netd_seq: AtomicU64,
    /// Last Wi-Fi status reported by tapkvm-netd (refreshed every 5 s).
    pub wifi: Mutex<serde_json::Value>,
    pub storage: Mutex<StorageInfo>,
    /// Server-side recording (G13).
    pub recorder: crate::recording::Recorder,
    /// What the hardware can do, from real probes (D142).
    pub caps: crate::capabilities::Capabilities,
    /// The H.264 encoders, their tests and the one in use (1.6.0).
    pub encoders: crate::encoders::Encoders,
    /// Clock corrections and trust (D40).
    pub clock: crate::clock::ClockState,
    /// Home Assistant: RTSP camera + MQTT status card (D43).
    pub ha: crate::ha::HaState,
    /// Remote keyboard/mouse for the HDMI source (D44).
    pub kvm: crate::kvm::Kvm,
    /// The box's own private addresses, and when they change (D192).
    pub addresses: crate::addrwatch::Addresses,
    /// The job for system updates and the restart after it (D197).
    pub os_updates: crate::os_updates::Runtime,
    /// The backup that is made now: (kind, started).
    pub backup_running: Mutex<Option<(String, i64)>>,
}

impl App {
    pub fn server_name(&self) -> String {
        self.name.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The device has another hostname (D193). A fixed `[server] name` stays.
    pub fn set_hostname(&self, host: &str) {
        if self.cfg.server.name.is_empty() {
            *self.name.write().unwrap_or_else(|e| e.into_inner()) = host.into();
        }
    }

    pub fn setting_bool(&self, key: &str, default: bool) -> bool {
        self.db.setting_bool(key, default)
    }
    pub fn setting_u32(&self, key: &str, default: u32) -> u32 {
        self.db.setting_u32(key, default)
    }
    /// How many can watch at the same time: the admin page, else the config file (D266).
    pub fn max_viewers(&self) -> u32 {
        self.setting_u32("server.max_viewers", self.cfg.server.max_viewers)
    }
    pub fn audio_enabled(&self) -> bool {
        self.setting_bool("audio.enabled", self.cfg.audio.enabled)
    }
}
