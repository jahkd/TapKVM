//! The Hub: fan-out of the single encoded stream to every viewer.
//!
//! * Media (video access units, Opus packets) is broadcast as pre-encoded wire
//!   messages (`Arc<Media>`), so serialising happens once, not per viewer.
//! * The current GOP (keyframe + following frames) is cached so a new viewer
//!   starts with a decodable picture immediately.
//! * Control messages (Config/Status/Kicked) go out on a separate channel.
//! * Viewers register here; the quality controller reads [`Hub::sample`] to
//!   learn how many viewers there are, how many are lagging and how much we send.

use crate::quality::{Decoder, Level, Sample};
use bytes::Bytes;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapkvm_proto::{AudioConfig, AudioState, Control, FrameHeader, InputState, MediaKind, VideoConfig, flags};
use tokio::sync::{Notify, broadcast};

/// One media unit, already serialised for the wire.
#[derive(Debug)]
pub struct Media {
    pub kind: MediaKind,
    pub keyframe: bool,
    /// When it was published ([`Hub::pts_us`]).
    pub pts_us: u64,
    /// The size and rate of a picture above 1080p30, which not every viewer can play.
    pub large: Option<Level>,
    pub msg: Bytes,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StreamStatus {
    pub input: InputState,
    pub audio: AudioState,
    pub level: u8,
    pub auto_quality: bool,
    /// Why the input is not locked (HDCP / unsupported mode), if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// Live information about a connected viewer (shown in the admin GUI).
#[derive(Debug, Serialize)]
pub struct ViewerInfo {
    pub id: u64,
    pub user: String,
    pub device_id: Option<i64>,
    pub device_name: String,
    pub platform: String,
    pub ip: String,
    pub connected_at: i64,
    #[serde(skip)]
    pub bytes_sent: Arc<AtomicU64>,
    #[serde(skip)]
    pub lagging: Arc<AtomicBool>,
    #[serde(skip)]
    pub skipped: Arc<AtomicU64>,
    #[serde(skip)]
    pub kick: Arc<Notify>,
    /// When the viewer was last heard from (ms since the Unix epoch). 0 = this
    /// kind of connection has no heartbeat (RTSP).
    #[serde(skip)]
    pub last_heard: Arc<AtomicU64>,
    /// Set when the box ends the connection because a newer one replaced it.
    #[serde(skip)]
    pub replaced: Arc<AtomicBool>,
    /// A full-screen display that nobody has to sit at (`?display=1`, D197).
    pub display: bool,
    pub rtt_ms: Option<u32>,
    pub client_fps: Option<f32>,
    /// What it can decode (`decoder_info`). `None`: it did not say, so 1080p30 at most.
    pub decoder: Option<Decoder>,
    /// It has until then to say it, before the picture for everyone becomes smaller.
    #[serde(skip)]
    pub silent_until: Option<Instant>,
}

/// Handle given to a viewer task.
pub struct ViewerHandle {
    pub id: u64,
    pub bytes_sent: Arc<AtomicU64>,
    pub lagging: Arc<AtomicBool>,
    pub skipped: Arc<AtomicU64>,
    pub kick: Arc<Notify>,
    pub last_heard: Arc<AtomicU64>,
    pub replaced: Arc<AtomicBool>,
}

/// A new viewer says within this time what it can decode. Until then it gets no picture
/// above 1080p30, and the others keep theirs.
pub const DECODER_WAIT: Duration = Duration::from_secs(2);

/// A viewer with a heartbeat that has said nothing for this long is gone: the
/// app answers the box's ping every 5 s (D132).
pub const SILENT_GONE: Duration = Duration::from_secs(20);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl ViewerHandle {
    /// The viewer said something: it is alive.
    pub fn heard(&self) {
        self.last_heard.store(now_ms(), Ordering::Relaxed);
    }
}

struct Inner {
    gop: Vec<Arc<Media>>,
    video_cfg: Option<VideoConfig>,
    audio_cfg: Option<AudioConfig>,
    status: StreamStatus,
}

/// How long a disconnect on the unencrypted link waits for the app's next TLS stream.
const KICK_REPEAT: Duration = Duration::from_secs(10);
/// At most this many of them at once.
const KICKS_KEPT: usize = 64;

pub struct Hub {
    tx: broadcast::Sender<Arc<Media>>,
    ctl: broadcast::Sender<Control>,
    /// Remote keyboard/mouse state changed (each connection builds its own `kvm_state`).
    kvm: broadcast::Sender<()>,
    inner: Mutex<Inner>,
    viewers: Mutex<HashMap<u64, ViewerInfo>>,
    next_id: AtomicU64,
    clock: Instant,
    /// Signalled on viewer join/leave so the quality controller re-evaluates at once.
    pub membership: Notify,
    /// Optional simulated uplink limit (testing congestion handling).
    pub throttle: Option<Arc<TokenBucket>>,
    /// When it was measured, the bytes until then, and the rate (kbit/s).
    last_sample: Mutex<(Instant, u64, Option<u32>)>,
    /// App sign-ins (token hash) disconnected on the unencrypted link, and when
    /// ([`Hub::remember_kick`]). In RAM only.
    kicked_plain: Mutex<HashMap<String, Instant>>,
    total_sent: AtomicU64,
    /// Video frames published (for fps measurement by the input supervisor).
    pub frames: AtomicU64,
    /// Encoded video bytes published (D95: a flat picture costs almost nothing).
    pub video_bytes: AtomicU64,
}

/// Max frames kept in the GOP cache (bounded memory even if keyframes stop).
const GOP_MAX: usize = 300;

impl Hub {
    pub fn new(throttle_kbps: Option<u32>) -> Arc<Self> {
        let (tx, _) = broadcast::channel(512);
        let (ctl, _) = broadcast::channel(64);
        let (kvm, _) = broadcast::channel(16);
        Arc::new(Self {
            tx,
            ctl,
            kvm,
            inner: Mutex::new(Inner {
                gop: Vec::new(),
                video_cfg: None,
                audio_cfg: None,
                status: StreamStatus {
                    input: InputState::Starting,
                    audio: AudioState::Unavailable,
                    level: 0,
                    auto_quality: true,
                    hint: None,
                },
            }),
            viewers: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            clock: Instant::now(),
            membership: Notify::new(),
            throttle: throttle_kbps.map(|k| Arc::new(TokenBucket::new(k as u64 * 1000 / 8))),
            last_sample: Mutex::new((Instant::now(), 0, None)),
            kicked_plain: Default::default(),
            total_sent: AtomicU64::new(0),
            frames: AtomicU64::new(0),
            video_bytes: AtomicU64::new(0),
        })
    }

    pub fn pts_us(&self) -> u64 {
        self.clock.elapsed().as_micros() as u64
    }

    pub fn publish_video(&self, data: &[u8], keyframe: bool, has_config: bool, generation: u16, discontinuity: bool) {
        self.video_bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
        let mut f = 0u8;
        if keyframe {
            f |= flags::KEYFRAME;
        }
        if has_config {
            f |= flags::HAS_CONFIG;
        }
        if discontinuity {
            f |= flags::DISCONTINUITY;
        }
        let h = FrameHeader { kind: MediaKind::Video, flags: f, generation, pts_us: self.pts_us() };
        let msg = Bytes::from(h.encode(data));
        self.frames.fetch_add(1, Ordering::Relaxed);
        let mut inner = self.inner.lock().unwrap();
        let size = inner.video_cfg.as_ref().map(|c| Level { width: c.width, height: c.height, fps: c.fps, bitrate_kbps: c.bitrate_kbps });
        let large = size.filter(|l| !l.is_basic());
        let m = Arc::new(Media { kind: MediaKind::Video, keyframe, pts_us: h.pts_us, large, msg });
        if keyframe {
            inner.gop.clear();
        }
        if inner.gop.len() < GOP_MAX && (keyframe || !inner.gop.is_empty()) {
            inner.gop.push(m.clone());
        }
        // Send while holding the lock so `subscribe` never misses or duplicates a frame.
        let _ = self.tx.send(m);
    }

    pub fn publish_audio(&self, packet: &[u8], generation: u16) {
        let h = FrameHeader { kind: MediaKind::Audio, flags: 0, generation, pts_us: self.pts_us() };
        let m =
            Arc::new(Media { kind: MediaKind::Audio, keyframe: false, pts_us: h.pts_us, large: None, msg: Bytes::from(h.encode(packet)) });
        let _g = self.inner.lock().unwrap();
        let _ = self.tx.send(m);
    }

    /// Drop the cached GOP (pipeline restarted; old frames are useless).
    pub fn clear_gop(&self) {
        self.inner.lock().unwrap().gop.clear();
    }

    /// Subscribe to media: returns the cached GOP to send first, then the live receiver.
    pub fn subscribe(&self) -> (Vec<Arc<Media>>, broadcast::Receiver<Arc<Media>>) {
        let inner = self.inner.lock().unwrap();
        (inner.gop.clone(), self.tx.subscribe())
    }

    pub fn subscribe_control(&self) -> broadcast::Receiver<Control> {
        self.ctl.subscribe()
    }

    pub fn subscribe_kvm(&self) -> broadcast::Receiver<()> {
        self.kvm.subscribe()
    }

    pub fn notify_kvm(&self) {
        let _ = self.kvm.send(());
    }

    pub fn set_video_config(&self, cfg: Option<VideoConfig>) {
        let mut inner = self.inner.lock().unwrap();
        if inner.video_cfg == cfg {
            return;
        }
        inner.video_cfg = cfg.clone();
        let _ = self.ctl.send(Control::Config { video: cfg, audio: inner.audio_cfg.clone() });
    }

    pub fn set_audio_config(&self, cfg: Option<AudioConfig>) {
        let mut inner = self.inner.lock().unwrap();
        if inner.audio_cfg == cfg {
            return;
        }
        inner.audio_cfg = cfg.clone();
        let _ = self.ctl.send(Control::Config { video: inner.video_cfg.clone(), audio: cfg });
    }

    pub fn config_msg(&self) -> Control {
        let inner = self.inner.lock().unwrap();
        Control::Config { video: inner.video_cfg.clone(), audio: inner.audio_cfg.clone() }
    }

    pub fn audio_config(&self) -> Option<AudioConfig> {
        self.inner.lock().unwrap().audio_cfg.clone()
    }

    /// Total bytes sent to all viewers since start (metrics).
    pub fn total_sent(&self) -> u64 {
        self.total_sent.load(Ordering::Relaxed)
    }

    pub fn video_config(&self) -> Option<VideoConfig> {
        self.inner.lock().unwrap().video_cfg.clone()
    }

    pub fn status(&self) -> StreamStatus {
        self.inner.lock().unwrap().status.clone()
    }

    /// Update parts of the status; broadcasts only if something changed.
    pub fn update_status(&self, f: impl FnOnce(&mut StreamStatus)) {
        let mut inner = self.inner.lock().unwrap();
        let before = inner.status.clone();
        f(&mut inner.status);
        if inner.status != before {
            let msg = self.status_msg_locked(&inner.status);
            let _ = self.ctl.send(msg);
        }
    }

    fn status_msg_locked(&self, s: &StreamStatus) -> Control {
        Control::Status {
            input: s.input,
            audio: s.audio,
            viewers: self.viewer_count(),
            level: s.level,
            auto_quality: s.auto_quality,
            hint: s.hint.clone(),
        }
    }

    pub fn status_msg(&self) -> Control {
        let s = self.status();
        self.status_msg_locked(&s)
    }

    fn broadcast_status(&self) {
        let _ = self.ctl.send(self.status_msg());
    }

    // ---------------------------------------------------------------- viewers
    pub fn viewer_count(&self) -> u32 {
        self.viewers.lock().unwrap().len() as u32
    }

    /// A viewer of a kind that never says what it can decode.
    pub fn register(&self, user: String, device_id: Option<i64>, device_name: String, platform: String, ip: String) -> ViewerHandle {
        self.register_as(user, device_id, device_name, platform, ip, None)
    }

    /// A viewer that has `wait` to say what it can decode.
    pub fn register_as(
        &self,
        user: String,
        device_id: Option<i64>,
        device_name: String,
        platform: String,
        ip: String,
        wait: Option<Duration>,
    ) -> ViewerHandle {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let bytes_sent = Arc::new(AtomicU64::new(0));
        let lagging = Arc::new(AtomicBool::new(false));
        let skipped = Arc::new(AtomicU64::new(0));
        let kick = Arc::new(Notify::new());
        let last_heard = Arc::new(AtomicU64::new(0));
        let replaced = Arc::new(AtomicBool::new(false));
        self.viewers.lock().unwrap().insert(
            id,
            ViewerInfo {
                id,
                user,
                device_id,
                device_name,
                platform,
                ip,
                connected_at: crate::db::unix_now(),
                bytes_sent: bytes_sent.clone(),
                lagging: lagging.clone(),
                skipped: skipped.clone(),
                kick: kick.clone(),
                last_heard: last_heard.clone(),
                replaced: replaced.clone(),
                display: false,
                rtt_ms: None,
                client_fps: None,
                decoder: None,
                silent_until: wait.map(|d| Instant::now() + d),
            },
        );
        self.membership.notify_one();
        self.broadcast_status();
        ViewerHandle { id, bytes_sent, lagging, skipped, kick, last_heard, replaced }
    }

    /// Viewer `id` says that it is a full-screen display.
    pub fn mark_display(&self, id: u64) {
        if let Some(v) = self.viewers.lock().unwrap().get_mut(&id) {
            v.display = true;
        }
    }

    /// Someone who watches in person: not Home Assistant, not a full-screen display.
    pub fn watcher(&self) -> Option<String> {
        let v = self.viewers.lock().unwrap();
        v.values().find(|v| !v.display && v.platform != crate::ha::PLATFORM).map(|v| v.user.clone())
    }

    /// Before a viewer is let in: connections with a heartbeat that have been
    /// silent for `SILENT_GONE` are dead (their network dropped and the box
    /// has not noticed yet). Those of the same device, or the same user from
    /// the same address when there is no device, are always removed, because
    /// that is the same app reconnecting; when the box is full, every dead one
    /// is. Removed at once, so they free their place now; their own task ends
    /// within seconds. Returns how many were removed (D132).
    pub fn drop_silent(&self, device_id: Option<i64>, user: &str, ip: &str, max: u32) -> usize {
        let now = now_ms();
        let silent = |v: &ViewerInfo| {
            let t = v.last_heard.load(Ordering::Relaxed);
            t != 0 && now.saturating_sub(t) >= SILENT_GONE.as_millis() as u64
        };
        let same = |v: &ViewerInfo| match device_id {
            Some(d) => v.device_id == Some(d),
            None => v.device_id.is_none() && v.user == user && v.ip == ip,
        };
        let mut gone = vec![];
        {
            let mut map = self.viewers.lock().unwrap();
            let mut ids: Vec<u64> = map.values().filter(|v| silent(v) && same(v)).map(|v| v.id).collect();
            if map.len() - ids.len() >= max as usize {
                ids = map.values().filter(|v| silent(v)).map(|v| v.id).collect();
            }
            for id in ids {
                if let Some(v) = map.remove(&id) {
                    v.replaced.store(true, Ordering::Relaxed);
                    v.kick.notify_one();
                    gone.push((v.user, v.device_name, v.ip));
                }
            }
        }
        for (user, device, ip) in &gone {
            tracing::info!("viewer {user} ({device}) from {ip}: silent for {} s, place given to a new connection", SILENT_GONE.as_secs());
        }
        if !gone.is_empty() {
            self.membership.notify_one();
            self.broadcast_status();
        }
        gone.len()
    }

    pub fn unregister(&self, id: u64) {
        self.viewers.lock().unwrap().remove(&id);
        self.membership.notify_one();
        self.broadcast_status();
    }

    pub fn note_rtt(&self, id: u64, rtt_ms: u32) {
        if let Some(v) = self.viewers.lock().unwrap().get_mut(&id) {
            v.rtt_ms = Some(rtt_ms);
        }
    }

    pub fn note_client_fps(&self, id: u64, fps: f32) {
        if let Some(v) = self.viewers.lock().unwrap().get_mut(&id) {
            v.client_fps = Some(fps);
        }
    }

    /// Viewer `id` says what it can decode. False: nothing new.
    pub fn note_decoder(&self, id: u64, d: &Decoder) -> bool {
        let changed = match self.viewers.lock().unwrap().get_mut(&id) {
            Some(v) if v.decoder.as_ref() != Some(d) => {
                v.decoder = Some(d.clone());
                true
            }
            _ => false,
        };
        if changed {
            self.membership.notify_one();
        }
        changed
    }

    /// How many viewers cannot play `l`. One that is new and did not say it yet does not count.
    pub fn weak_viewers(&self, l: &Level) -> u32 {
        if l.is_basic() {
            return 0;
        }
        let now = Instant::now();
        let weak = |v: &ViewerInfo| match &v.decoder {
            Some(d) => !d.plays(l),
            None => v.silent_until.is_none_or(|t| now >= t),
        };
        self.viewers.lock().unwrap().values().filter(|v| weak(v)).count() as u32
    }

    pub fn add_sent(&self, n: u64) {
        self.total_sent.fetch_add(n, Ordering::Relaxed);
    }

    /// Snapshot for the admin GUI: (info json, bytes sent, lagging, skipped).
    pub fn viewers_json(&self) -> Vec<serde_json::Value> {
        self.viewers
            .lock()
            .unwrap()
            .values()
            .map(|v| {
                let mut j = serde_json::to_value(v).unwrap_or_default();
                j["bytes_sent"] = v.bytes_sent.load(Ordering::Relaxed).into();
                j["lagging"] = v.lagging.load(Ordering::Relaxed).into();
                j["skipped"] = v.skipped.load(Ordering::Relaxed).into();
                j
            })
            .collect()
    }

    /// Tests: pretend viewer `id` was last heard `ago` before now.
    #[cfg(test)]
    pub fn heard_ago(&self, id: u64, ago: Duration) {
        if let Some(v) = self.viewers.lock().unwrap().get(&id) {
            v.last_heard.store(now_ms().saturating_sub(ago.as_millis() as u64), Ordering::Relaxed);
        }
    }

    /// Kick one viewer (admin action). Returns false if not connected.
    pub fn kick(&self, id: u64) -> bool {
        match self.viewers.lock().unwrap().get(&id) {
            Some(v) => {
                v.kick.notify_one();
                true
            }
            None => false,
        }
    }

    /// An app was disconnected on the unencrypted link (D62). Anyone on the network can
    /// forge that message, so the client asks again over TLS, and that stream repeats it
    /// ([`Hub::take_kick`]). `sign_in`: the token hash of the app's device sign-in.
    pub fn remember_kick(&self, sign_in: &str, now: Instant) {
        let mut m = self.kicked_plain.lock().unwrap();
        m.retain(|_, t| now.saturating_duration_since(*t) < KICK_REPEAT);
        if m.len() >= KICKS_KEPT
            && let Some(oldest) = m.iter().min_by_key(|(_, t)| **t).map(|(k, _)| k.clone())
        {
            m.remove(&oldest);
        }
        m.insert(sign_in.to_string(), now);
    }

    /// Was this sign-in disconnected on the unencrypted link a moment ago? True once.
    pub fn take_kick(&self, sign_in: &str, now: Instant) -> bool {
        self.kicked_plain.lock().unwrap().remove(sign_in).is_some_and(|t| now.saturating_duration_since(t) < KICK_REPEAT)
    }

    /// Kick every viewer of a device / user (after revoke or disable).
    pub fn kick_where(&self, pred: impl Fn(&ViewerInfo) -> bool) -> usize {
        let v = self.viewers.lock().unwrap();
        let mut n = 0;
        for x in v.values().filter(|x| pred(x)) {
            x.kick.notify_one();
            n += 1;
        }
        n
    }

    /// Measurement for the quality controller since the previous call. `best`: level 0.
    pub fn sample(&self, best: &Level) -> Sample {
        let weak = self.weak_viewers(best);
        let total = self.total_sent.load(Ordering::Relaxed);
        let mut last = self.last_sample.lock().unwrap();
        let dt = last.0.elapsed().as_secs_f64().max(0.001);
        // Viewers that come, go or change can ask many times a second. A rate over so short
        // a time says nothing.
        let kbps = match last.2 {
            Some(k) if dt < 0.2 => k,
            _ => {
                let k = ((total - last.1) as f64 * 8.0 / 1000.0 / dt) as u32;
                *last = (Instant::now(), total, Some(k));
                k
            }
        };
        let v = self.viewers.lock().unwrap();
        Sample {
            viewers: v.len() as u32,
            lagging: v.values().filter(|x| x.lagging.load(Ordering::Relaxed)).count() as u32,
            sent_kbps: kbps,
            weak,
        }
    }
}

/// Simple async token bucket (bytes/second), used to simulate a slow uplink.
pub struct TokenBucket {
    rate: u64,
    state: tokio::sync::Mutex<(f64, Instant)>,
}

impl TokenBucket {
    pub fn new(bytes_per_sec: u64) -> Self {
        Self { rate: bytes_per_sec.max(1), state: tokio::sync::Mutex::new((0.0, Instant::now())) }
    }

    pub async fn acquire(&self, n: u64) {
        let mut s = self.state.lock().await;
        let cap = self.rate as f64 * 0.25;
        let now = Instant::now();
        s.0 = (s.0 + now.duration_since(s.1).as_secs_f64() * self.rate as f64).min(cap);
        s.1 = now;
        s.0 -= n as f64;
        if s.0 < 0.0 {
            let wait = Duration::from_secs_f64(-s.0 / self.rate as f64);
            tokio::time::sleep(wait).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Random joins, heartbeats (fresh, silent, none), leaves and reconnect
    /// sweeps, checked against a model of D132's rules: only silent viewers
    /// are ever dropped (never one without a heartbeat, such as RTSP), other
    /// devices' only when the box is full, and the count always matches.
    #[test]
    fn reconnect_sweeps_follow_the_rules_for_random_histories() {
        #[derive(Clone, Copy, PartialEq)]
        enum Beat {
            None,
            Alive,
            Silent,
        }
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut r = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        for _round in 0..300 {
            let hub = Hub::new(None);
            let mut model: Vec<(ViewerHandle, Option<i64>, String, String, Beat)> = vec![];
            for _ in 0..40 {
                match r(5) {
                    0 | 1 => {
                        let dev = [None, Some(1), Some(2), Some(3)][r(4) as usize];
                        let (user, ip) = (format!("u{}", r(2)), format!("10.0.0.{}", r(2)));
                        let h = hub.register(user.clone(), dev, "d".into(), "x".into(), ip.clone());
                        model.push((h, dev, user, ip, Beat::None));
                    }
                    2 if !model.is_empty() => {
                        let i = r(model.len() as u64) as usize;
                        let beat = [Beat::Alive, Beat::Silent][r(2) as usize];
                        model[i].0.heard();
                        let ago = if beat == Beat::Silent { SILENT_GONE + Duration::from_secs(1) } else { Duration::from_secs(r(15)) };
                        hub.heard_ago(model[i].0.id, ago);
                        model[i].4 = beat;
                    }
                    3 if !model.is_empty() => {
                        let i = r(model.len() as u64) as usize;
                        hub.unregister(model.remove(i).0.id);
                    }
                    _ => {
                        let dev = [None, Some(1), Some(2), Some(3)][r(4) as usize];
                        let (user, ip, max) = (format!("u{}", r(2)), format!("10.0.0.{}", r(2)), 1 + r(6) as u32);
                        let same = |m: &(ViewerHandle, Option<i64>, String, String, Beat)| match dev {
                            Some(d) => m.1 == Some(d),
                            None => m.1.is_none() && m.2 == user && m.3 == ip,
                        };
                        let own: Vec<u64> = model.iter().filter(|m| m.4 == Beat::Silent && same(m)).map(|m| m.0.id).collect();
                        let mut expect = own.clone();
                        if model.len() - own.len() >= max as usize {
                            expect = model.iter().filter(|m| m.4 == Beat::Silent).map(|m| m.0.id).collect();
                        }
                        let n = hub.drop_silent(dev, &user, &ip, max);
                        let mut gone: Vec<u64> = model.iter().filter(|m| m.0.replaced.load(Ordering::Relaxed)).map(|m| m.0.id).collect();
                        gone.sort_unstable();
                        expect.sort_unstable();
                        assert_eq!(gone, expect, "dev {dev:?} max {max}");
                        assert_eq!(n, expect.len());
                        model.retain(|m| !m.0.replaced.load(Ordering::Relaxed));
                    }
                }
                assert_eq!(hub.viewer_count() as usize, model.len());
            }
        }
    }

    #[test]
    fn only_silent_viewers_are_dropped_and_others_only_when_full() {
        let hub = Hub::new(None);
        let reg = |dev: Option<i64>, user: &str, ip: &str| hub.register(user.into(), dev, "d".into(), "linux".into(), ip.into());
        let old = reg(Some(1), "u", "10.0.0.2");
        let live = reg(Some(1), "u", "10.0.0.2");
        let other = reg(Some(2), "v", "10.0.0.3");
        let rtsp = reg(None, "ha", "10.0.0.4"); // no heartbeat: never judged silent
        for h in [&old, &live, &other] {
            h.heard();
        }
        hub.heard_ago(old.id, SILENT_GONE + Duration::from_secs(1));
        hub.heard_ago(other.id, SILENT_GONE + Duration::from_secs(1));
        hub.heard_ago(live.id, SILENT_GONE - Duration::from_secs(5));
        // Device 1 reconnects, room to spare: only its own silent connection goes.
        assert_eq!(hub.drop_silent(Some(1), "u", "10.0.0.2", 6), 1);
        assert!(old.replaced.load(Ordering::Relaxed));
        assert!(!live.replaced.load(Ordering::Relaxed), "heard 15 s ago: alive");
        assert_eq!(hub.viewer_count(), 3);
        // Device 3 arrives and the box is full (3 of 3): every silent one goes, not the
        // live one, not the one without a heartbeat.
        assert_eq!(hub.drop_silent(Some(3), "w", "10.0.0.5", 3), 1);
        assert!(other.replaced.load(Ordering::Relaxed));
        assert!(!rtsp.replaced.load(Ordering::Relaxed));
        assert_eq!(hub.viewer_count(), 2);
        // Nothing silent left: nothing more to drop, however full.
        assert_eq!(hub.drop_silent(Some(4), "x", "10.0.0.6", 1), 0);
        // Without a device (the browser preview): same user from the same address.
        let tab = reg(None, "u", "10.0.0.7");
        tab.heard();
        hub.heard_ago(tab.id, SILENT_GONE * 2);
        assert_eq!(hub.drop_silent(None, "u", "10.0.0.8", 6), 0, "another address is another browser");
        assert_eq!(hub.drop_silent(None, "u", "10.0.0.7", 6), 1);
        // The removed one leaves the list at once; its task unregistering again later is harmless.
        hub.unregister(old.id);
        assert_eq!(hub.viewer_count(), 2);
    }

    #[tokio::test]
    async fn new_subscriber_gets_gop_from_keyframe() {
        let hub = Hub::new(None);
        hub.publish_video(b"p-before", false, false, 0, false); // no keyframe yet -> not cached
        hub.publish_video(b"idr", true, true, 0, false);
        hub.publish_video(b"p1", false, false, 0, false);
        let (gop, mut rx) = hub.subscribe();
        assert_eq!(gop.len(), 2);
        assert!(gop[0].keyframe);
        hub.publish_video(b"p2", false, false, 0, false);
        let m = rx.recv().await.unwrap();
        let (h, payload) = FrameHeader::decode(&m.msg).unwrap();
        assert_eq!(payload, b"p2");
        assert_eq!(h.kind, MediaKind::Video);
        hub.publish_video(b"idr2", true, true, 1, true);
        let (gop, _) = hub.subscribe();
        assert_eq!(gop.len(), 1, "new keyframe resets the cache");
    }

    #[tokio::test]
    async fn gop_cache_is_bounded_and_audio_is_not_cached() {
        let hub = Hub::new(None);
        hub.publish_video(b"idr", true, true, 0, false);
        for _ in 0..(GOP_MAX + 100) {
            hub.publish_video(b"p", false, false, 0, false);
        }
        hub.publish_audio(b"a", 0);
        let (gop, _) = hub.subscribe();
        assert_eq!(gop.len(), GOP_MAX, "memory stays bounded if keyframes stop");
        assert!(gop.iter().all(|m| m.kind == MediaKind::Video));
        assert_eq!(hub.frames.load(Ordering::Relaxed), (GOP_MAX + 101) as u64);
    }

    #[tokio::test]
    async fn viewers_and_sample() {
        let hub = Hub::new(None);
        let a = hub.register("u".into(), None, "web".into(), "web".into(), "1.1.1.1".into());
        let _b = hub.register("v".into(), None, "mac".into(), "macos".into(), "1.1.1.2".into());
        a.lagging.store(true, Ordering::Relaxed);
        hub.add_sent(125_000);
        let s = hub.sample(&Level { width: 1920, height: 1080, fps: 30, bitrate_kbps: 6000 });
        assert_eq!((s.viewers, s.lagging), (2, 1));
        assert!(s.sent_kbps > 0);
        assert!(hub.kick(a.id));
        hub.unregister(a.id);
        assert_eq!(hub.viewer_count(), 1);
        assert!(!hub.kick(a.id));
    }

    #[tokio::test]
    async fn status_change_broadcasts_once() {
        let hub = Hub::new(None);
        let mut rx = hub.subscribe_control();
        hub.update_status(|s| s.input = InputState::Lost);
        hub.update_status(|s| s.input = InputState::Lost);
        assert!(matches!(rx.try_recv().unwrap(), Control::Status { input: InputState::Lost, .. }));
        assert!(rx.try_recv().is_err());
    }
}

#[cfg(test)]
mod more_tests {
    use super::*;

    /// The simulated slow uplink: a burst up to a quarter second of the
    /// rate goes at once, more waits for the tokens.
    #[tokio::test]
    async fn the_token_bucket_holds_the_rate() {
        let hub = Hub::new(Some(8)); // 8 kbit/s = 1000 bytes a second
        let tb = hub.throttle.clone().expect("a throttle");
        let t = Instant::now();
        tb.acquire(400).await;
        let waited = t.elapsed();
        assert!(waited >= Duration::from_millis(350), "{waited:?}");
        // After the wait the bucket is empty again: a small packet waits its share.
        let t = Instant::now();
        tb.acquire(100).await;
        assert!(t.elapsed() >= Duration::from_millis(80), "{:?}", t.elapsed());
        assert!(Hub::new(None).throttle.is_none());
    }

    /// A kick on the unencrypted link is kept for one answer, for 10 s, and not without
    /// a limit on their number.
    #[test]
    fn a_kick_to_repeat_is_used_once_ends_and_is_bounded() {
        let hub = Hub::new(None);
        let t = Instant::now();
        hub.remember_kick("tv", t);
        assert!(!hub.take_kick("pc", t));
        assert!(hub.take_kick("tv", t + Duration::from_secs(9)));
        assert!(!hub.take_kick("tv", t + Duration::from_secs(9)), "once");
        hub.remember_kick("tv", t);
        assert!(!hub.take_kick("tv", t + KICK_REPEAT), "too late");
        for i in 0..KICKS_KEPT as u64 + 5 {
            hub.remember_kick(&format!("d{i}"), t + Duration::from_millis(i));
        }
        assert_eq!(hub.kicked_plain.lock().unwrap().len(), KICKS_KEPT);
        assert!(!hub.take_kick("d0", t) && hub.take_kick(&format!("d{}", KICKS_KEPT + 4), t + Duration::from_secs(1)), "the newest stay");
    }

    /// Kicks by predicate, and the sound format in the config message.
    #[tokio::test]
    async fn kicks_by_device_and_the_sound_format() {
        let hub = Hub::new(None);
        let a = hub.register("u".into(), Some(1), "tv".into(), "linux".into(), "10.0.0.1".into());
        let b = hub.register("u".into(), Some(2), "phone".into(), "android".into(), "10.0.0.2".into());
        assert_eq!(hub.kick_where(|v| v.device_id == Some(1)), 1);
        tokio::time::timeout(Duration::from_secs(1), a.kick.notified()).await.expect("the tv is kicked");
        assert!(tokio::time::timeout(Duration::from_millis(50), b.kick.notified()).await.is_err(), "the phone is not");
        assert!(!hub.kick(9999));
        hub.set_audio_config(Some(AudioConfig { codec: "opus".into(), sample_rate: 48_000, channels: 1 }));
        match hub.config_msg() {
            Control::Config { audio: Some(a), .. } => assert_eq!(a.channels, 1),
            other => panic!("{other:?}"),
        }
        hub.set_audio_config(None);
        assert!(hub.audio_config().is_none());
        hub.add_sent(500);
        assert_eq!(hub.total_sent(), 500);
    }
}
