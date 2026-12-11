//! Server configuration (`/etc/tapkvm/config.toml`).
//!
//! Every field has a default, so an empty file (or no file) works. A fully
//! commented example lives in `deploy/config.example.toml`. Settings that the
//! admin can change in the web GUI (quality, audio on/off) are stored in the
//! SQLite `settings` table and override the values here at runtime.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct Config {
    pub server: ServerCfg,
    pub video: VideoCfg,
    pub audio: AudioCfg,
    pub quality: QualityCfg,
    pub network: NetworkCfg,
    pub logging: LoggingCfg,
    pub kvm: KvmCfg,
}

/// Remote keyboard/mouse (D44): HID gadget devices created by tapkvm-netd.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct KvmCfg {
    pub keyboard_dev: String,
    pub mouse_dev: String,
    /// Folder of disk images for virtual media (D74). Empty = `<data_dir>/media`.
    pub media_dir: String,
}

impl Default for KvmCfg {
    fn default() -> Self {
        Self { keyboard_dev: "/dev/hidg0".into(), mouse_dev: "/dev/hidg1".into(), media_dir: String::new() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerCfg {
    /// Name shown to clients and advertised over mDNS. Empty = hostname.
    pub name: String,
    pub bind: String,
    pub https_port: u16,
    /// Plain-HTTP port: redirects to HTTPS, and serves the Wi-Fi setup page to
    /// hotspot clients. 0 disables it.
    pub http_port: u16,
    pub data_dir: PathBuf,
    /// Maximum simultaneous stream viewers (web preview counts too).
    pub max_viewers: u32,
    /// Session lifetime for app/device tokens (days).
    pub device_token_days: u32,
    /// Session lifetime for web logins (hours).
    pub web_session_hours: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoCfg {
    /// `auto`, `tc358743` (C790/B101 HDMI-CSI bridge), `uvc` (USB capture card),
    /// `avf` (macOS camera/capture), `mf` (Windows), `test` (test pattern).
    pub backend: String,
    pub device: String,
    /// `auto`, `v4l2` (Raspberry Pi ≤ 4 hardware), `x264`, `openh264`, `vtenc` (macOS), `mf` (Windows).
    pub encoder: String,
    /// EDID profile (HDMI-in mode) written to the TC358743: `720p30` (default, D58), `auto` (1080p30, falls back to 25), `1080p30`, `1080p25`,
    /// `1080p24`, `720p60`, `720p50`. The admin GUI's `video.edid_profile` setting overrides it (D45).
    pub edid_profile: String,
    /// Mode used by backends that cannot report the source timing (uvc/test/avf/mf).
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Keyframe interval in seconds (new viewers start at the next/last keyframe).
    pub keyframe_interval_s: u32,
    /// Use DMA-buf zero-copy between capture and encoder on the Pi (auto-disabled on repeated failure).
    pub zero_copy: bool,
    /// Path to gst-launch-1.0 (override for unusual installs).
    pub gst_launch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioCfg {
    pub enabled: bool,
    /// ALSA capture device, or `auto` to look for the TC358743 I2S card. For
    /// `test` video backend a test tone is used.
    pub alsa_device: String,
    pub bitrate: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct QualityCfg {
    pub auto: bool,
    /// Pinned ladder level (0..=3) used when `auto = false`.
    pub pinned_level: u8,
    /// Total uplink budget for all viewers, kbit/s. Zero W ≈ 16000 realistic on 2.4 GHz.
    pub budget_kbps: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkCfg {
    /// Run the Wi-Fi watchdog / hotspot (false in Docker or on wired-only hosts;
    /// netd then only provides the admin operations).
    pub manage_wifi: bool,
    /// Unix socket of the root helper (`tapkvm-server netd`). Empty = no Wi-Fi management.
    pub netd_socket: String,
    pub wifi_iface: String,
    pub hotspot_ssid_prefix: String,
    /// Seconds without Wi-Fi before the setup hotspot starts.
    pub offline_timeout_s: u64,
    /// While in hotspot mode with nobody connected, retry saved networks this often.
    pub hotspot_retry_s: u64,
    /// File (root-only) holding the hotspot password. Written by setup/GUI.
    pub hotspot_password_file: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LoggingCfg {
    /// `RUST_LOG`-style filter for the console/journal.
    pub filter: String,
    /// Operational log retention (D32).
    pub retention_days: u32,
    pub max_rows: u32,
    /// Audit trail retention (D33).
    pub audit_retention_days: u32,
}

impl Default for ServerCfg {
    fn default() -> Self {
        Self {
            name: String::new(),
            bind: "0.0.0.0".into(),
            https_port: 443,
            http_port: 80,
            data_dir: "/var/lib/tapkvm".into(),
            max_viewers: 6,
            device_token_days: 365,
            web_session_hours: 12,
        }
    }
}

impl Default for VideoCfg {
    fn default() -> Self {
        Self {
            backend: "auto".into(),
            device: "/dev/video0".into(),
            encoder: "auto".into(),
            edid_profile: crate::input::RATE_AUTO.into(),
            width: 1920,
            height: 1080,
            fps: 30,
            keyframe_interval_s: 1,
            zero_copy: true,
            gst_launch: "gst-launch-1.0".into(),
        }
    }
}

impl Default for AudioCfg {
    fn default() -> Self {
        Self { enabled: true, alsa_device: "auto".into(), bitrate: 96_000 }
    }
}

impl Default for QualityCfg {
    fn default() -> Self {
        Self { auto: true, pinned_level: 0, budget_kbps: 16_000 }
    }
}

impl Default for NetworkCfg {
    fn default() -> Self {
        Self {
            manage_wifi: true,
            netd_socket: "/run/tapkvm/netd.sock".into(),
            wifi_iface: "wlan0".into(),
            hotspot_ssid_prefix: "TapKVM-Setup".into(),
            offline_timeout_s: 120,
            hotspot_retry_s: 300,
            hotspot_password_file: "/etc/tapkvm/hotspot.psk".into(),
        }
    }
}

impl Default for LoggingCfg {
    fn default() -> Self {
        Self { filter: "info".into(), retention_days: 90, max_rows: 100_000, audit_retention_days: 365 }
    }
}

impl Config {
    /// Load from `path`; a missing file yields defaults.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(s) => Ok(toml::from_str(&s).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
        }
    }

    pub fn server_name(&self) -> String {
        if !self.server.name.is_empty() {
            return self.server.name.clone();
        }
        hostname()
    }

    pub fn db_path(&self) -> PathBuf {
        self.server.data_dir.join("tapkvm.db")
    }
}

/// The Linux account (and group of the same name) the server runs as (D85).
/// A system account with no password and no login shell; the installer
/// creates it (`scripts/install/60-files.sh`), and the root helper lets only
/// its group open the helper's socket.
pub const SERVICE_USER: &str = "tapkvm";

pub fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .unwrap_or_else(|| "tapkvm".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_toml_is_default_and_partial_overrides() {
        let c: Config = toml::from_str("").unwrap();
        assert_eq!(c.server.https_port, 443);
        let c: Config = toml::from_str("[server]\nhttps_port = 8443\n[video]\nbackend = \"test\"").unwrap();
        assert_eq!(c.server.https_port, 8443);
        assert_eq!(c.server.http_port, 80);
        assert_eq!(c.video.backend, "test");
        assert_eq!(c.video.fps, 30);
    }

    #[test]
    fn example_config_parses() {
        let s = include_str!("../../../deploy/config.example.toml");
        let c: Config = toml::from_str(s).unwrap();
        assert_eq!(c.audio.bitrate, 96_000);
    }
}
