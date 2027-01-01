//! The Hub: fan-out of the encoded stream, or of both streams, to every viewer.
//!
//! * Media (video access units, Opus packets) is broadcast as pre-encoded wire
//!   messages (`Arc<Media>`), so serialising happens once, not per viewer.
//! * The current GOP (keyframe + following frames) is cached so a new viewer
//!   starts with a decodable picture immediately.
//! * The light stream (`viewer_stream.rs`) has a channel, a GOP and a configuration of its
//!   own. The sound goes to both channels. [`Hub::subscribe`] is always the main stream.
//! * Control messages (Config/Status/Kicked) go out on a separate channel.
//! * Viewers register here; the quality controller reads [`Hub::sample`] to
//!   learn how many viewers there are, how many are lagging and how much we send.

use crate::quality::{Decoder, LEVELS, Level, Sample};
use crate::viewer_stream::{Facts, Follow, Limit, StreamId, Why};
use bytes::Bytes;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapkvm_proto::{AudioConfig, AudioState, Control, FrameHeader, InputState, MediaKind, VideoConfig, flags};
use tokio::sync::{Notify, broadcast, watch};

/// One media unit, already serialised for the wire.
#[derive(Debug)]
pub struct Media {
    pub kind: MediaKind,
    pub keyframe: bool,
    /// When it was published ([`Hub::pts_us`]).
    pub pts_us: u64,
    /// The size and rate of a picture above 1080p30, which not every viewer can play.
    pub large: Option<Level>,
    /// With a keyframe: what this stream is, for a viewer that comes from the other one.
    pub config: Option<Arc<VideoConfig>>,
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

/// The device of a viewer in its own words (`client_info`, D259).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct About {
    pub app: String,
    pub system: String,
    pub playing: String,
    pub hardware: String,
}

impl About {
    /// The texts come from the network: one line each, at most 300 characters, and no characters
    /// that hide or turn a text.
    pub fn new(app: &str, system: &str, playing: &str, hardware: &str) -> Self {
        let hidden = |c: char| {
            c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        };
        let line = |t: &str| t.chars().filter(|c| !hidden(*c)).take(300).collect::<String>().trim().to_string();
        Self { app: line(app), system: line(system), playing: line(playing), hardware: line(hardware) }
    }
}

/// For the database, in this order (D263).
#[derive(Debug, PartialEq)]
pub enum Keep {
    /// A connection of this device, with its stream.
    Save(i64, crate::db::DeviceReport),
    /// The person does not allow it, or not any more.
    Forget(i64),
}

/// How many changes of its details a viewer can send: some at once, then one each 5 seconds.
const ABOUT_BURST: u32 = 10;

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
    /// Personal data: never in the list, only for [`Hub::about`].
    #[serde(skip)]
    about: Option<About>,
    /// The person allows the box to keep this connection (D263). `None`: the app did not say.
    #[serde(skip)]
    keep: Option<bool>,
    /// ms since 1970.
    #[serde(skip)]
    started_ms: i64,
    /// Changes of `about` that count, and since when.
    #[serde(skip)]
    about_left: (u32, Instant),
    /// Its stream as it says, only while `about` is there (D262).
    #[serde(skip)]
    reports: Option<crate::stream_report::Reports>,
    /// It has until then to say it, before the picture for everyone becomes smaller.
    #[serde(skip)]
    pub silent_until: Option<Instant>,
    /// The stream that it gets now.
    pub stream: StreamId,
    /// Why it needs the light stream.
    pub stream_reason: Option<Why>,
    /// What was too much for its connection.
    #[serde(skip)]
    pub limit: Limit,
    /// It always gets the main stream (Home Assistant, RTSP).
    #[serde(skip)]
    pub main_only: bool,
    /// For such a viewer: since when it is behind, and its memory. The others have their own.
    #[serde(skip)]
    behind: Option<Instant>,
    #[serde(skip)]
    follow: Follow,
}

impl ViewerInfo {
    /// This connection for the database: only of a paired device, and only if the person allows it.
    fn kept(&self) -> Option<Keep> {
        let (device, about) = (self.device_id?, self.about.as_ref()?);
        if self.keep != Some(true) {
            return None;
        }
        let mut body = self.reports.as_ref().map(|r| r.summary()).unwrap_or_default();
        body["about"] = serde_json::to_value(about).ok()?;
        body["hardware"] = self.decoder.as_ref().is_some_and(|d| d.hardware).into();
        let reports = self.reports.as_ref().map_or(0, |r| r.count()).into();
        Some(Keep::Save(device, crate::db::DeviceReport { started: self.started_ms, ended: crate::events::now_ms(), reports, body }))
    }

    /// It cannot play `l`, or did not say that it can.
    fn weak(&self, l: &Level, now: Instant) -> bool {
        !l.is_basic()
            && match &self.decoder {
                Some(d) => !d.plays(l),
                None => self.silent_until.is_none_or(|t| now >= t),
            }
    }

    /// Its connection was too slow for the main stream `l`.
    fn slow(&self, l: &Level) -> bool {
        self.limit.lowest().is_some_and(|k| l.bitrate_kbps >= k)
    }

    /// The same, or it is behind now, and `l` needs no less than the stream that runs (`main_kbps`).
    fn behind(&self, l: &Level, main_kbps: u32) -> bool {
        self.slow(l) || (self.stream == StreamId::Main && self.lagging.load(Ordering::Relaxed) && l.bitrate_kbps >= main_kbps)
    }

    /// The memory of a viewer that always gets the main stream.
    fn remember(&mut self, now: Instant, main_kbps: u32, levels: &[Level; LEVELS]) {
        self.behind = self.lagging.load(Ordering::Relaxed).then(|| self.behind.unwrap_or(now));
        let levels = levels.map(|l| l.bitrate_kbps);
        let f = Facts { behind_since: self.behind, main_kbps: Some(main_kbps), levels, ..Default::default() };
        self.follow.decide(now, &f, || true);
        self.limit = self.follow.limit();
    }

    /// It follows the main stream with `l`, and stays there.
    fn follows(&self, l: &Level, main_kbps: u32, now: Instant) -> bool {
        !self.weak(l, now) && (self.main_only || !self.behind(l, main_kbps))
    }

    /// It needs the light stream while `l` runs.
    fn needs_light(&self, l: &Level, now: Instant) -> bool {
        !self.main_only && (self.weak(l, now) || self.slow(l))
    }
}

/// How the second stream can help now, for [`Hub::sample_two`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Two {
    /// The encoder has room for it next to level 0.
    pub top: bool,
    /// The same for level 1.
    pub next: bool,
    /// The same for the level in use.
    pub now: bool,
    /// Somebody else needs the main stream: a recording.
    pub other: bool,
    /// The light stream runs, and somebody followed the level in use a short time ago. So a
    /// short gap changes nothing for everybody.
    pub lately: bool,
    /// The bitrate of the light stream (kbit/s).
    pub light_kbps: u32,
    /// The levels, if the memory of slow viewers selects between them ([`Sample::slow`]).
    pub levels: Option<[Level; LEVELS]>,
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
    light_gop: Vec<Arc<Media>>,
    light_cfg: Option<VideoConfig>,
    audio_cfg: Option<AudioConfig>,
    status: StreamStatus,
}

/// How long a disconnect on the unencrypted link waits for the app's next TLS stream.
const KICK_REPEAT: Duration = Duration::from_secs(10);
/// At most this many of them at once.
const KICKS_KEPT: usize = 64;

pub struct Hub {
    tx: broadcast::Sender<Arc<Media>>,
    light_tx: broadcast::Sender<Arc<Media>>,
    /// Is there a light stream now?
    light_on: watch::Sender<bool>,
    ctl: broadcast::Sender<Control>,
    /// Remote keyboard/mouse state changed (each connection builds its own `kvm_state`).
    kvm: broadcast::Sender<()>,
    inner: Mutex<Inner>,
    viewers: Mutex<HashMap<u64, ViewerInfo>>,
    /// What the database does not have yet ([`Hub::take_kept`]).
    kept: Mutex<Vec<Keep>>,
    /// How many there are, for a task that waits for that.
    count: watch::Sender<u32>,
    next_id: AtomicU64,
    clock: Instant,
    /// Signalled on viewer join/leave so the quality controller re-evaluates at once.
    pub membership: Notify,
    /// Optional simulated uplink limit (testing congestion handling).
    pub throttle: Option<Arc<TokenBucket>>,
    /// When it was measured, the bytes until then, and the rate (kbit/s).
    last_sample: Mutex<(Instant, u64, Option<u32>)>,
    /// Level 0 and what the second stream could do then.
    last_two: Mutex<Option<(Level, Two)>>,
    /// App sign-ins (token hash) disconnected on the unencrypted link, and when
    /// ([`Hub::remember_kick`]). In RAM only.
    kicked_plain: Mutex<HashMap<String, Instant>>,
    total_sent: AtomicU64,
    /// Video frames published (for fps measurement by the input supervisor).
    pub frames: AtomicU64,
    /// Encoded video bytes published (D95: a flat picture costs almost nothing).
    pub video_bytes: AtomicU64,
    /// Frames of the light stream.
    pub light_frames: AtomicU64,
    /// Tests: this time instead of the real one ([`Hub::now`]).
    #[cfg(test)]
    pub pretend_now: Mutex<Option<Instant>>,
}

/// Max frames kept in the GOP cache (bounded memory even if keyframes stop).
const GOP_MAX: usize = 300;

impl Hub {
    pub fn new(throttle_kbps: Option<u32>) -> Arc<Self> {
        let (tx, _) = broadcast::channel(512);
        let (light_tx, _) = broadcast::channel(512);
        let (ctl, _) = broadcast::channel(64);
        let (kvm, _) = broadcast::channel(16);
        Arc::new(Self {
            tx,
            light_tx,
            light_on: watch::channel(false).0,
            ctl,
            kvm,
            inner: Mutex::new(Inner {
                gop: Vec::new(),
                video_cfg: None,
                light_gop: Vec::new(),
                light_cfg: None,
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
            kept: Default::default(),
            count: Default::default(),
            next_id: AtomicU64::new(1), // 0 is no viewer
            clock: Instant::now(),
            membership: Notify::new(),
            throttle: throttle_kbps.map(|k| Arc::new(TokenBucket::new(k as u64 * 1000 / 8))),
            last_sample: Mutex::new((Instant::now(), 0, None)),
            last_two: Default::default(),
            kicked_plain: Default::default(),
            total_sent: AtomicU64::new(0),
            frames: AtomicU64::new(0),
            video_bytes: AtomicU64::new(0),
            light_frames: AtomicU64::new(0),
            #[cfg(test)]
            pretend_now: Default::default(),
        })
    }

    /// The time for the rules of the streams.
    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(t) = *self.pretend_now.lock().unwrap() {
            return t;
        }
        Instant::now()
    }

    pub fn pts_us(&self) -> u64 {
        self.clock.elapsed().as_micros() as u64
    }

    pub fn publish_video(&self, data: &[u8], keyframe: bool, has_config: bool, generation: u16, discontinuity: bool) {
        self.video_bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.publish(StreamId::Main, data, keyframe, has_config, generation, discontinuity);
    }

    /// A picture of the light stream. The first keyframe says that this stream is there.
    pub fn publish_light(&self, data: &[u8], keyframe: bool, has_config: bool, generation: u16, discontinuity: bool) {
        self.light_frames.fetch_add(1, Ordering::Relaxed);
        self.publish(StreamId::Light, data, keyframe, has_config, generation, discontinuity);
        if keyframe {
            self.light_on.send_if_modified(|on| !std::mem::replace(on, true));
        }
    }

    fn publish(&self, stream: StreamId, data: &[u8], keyframe: bool, has_config: bool, generation: u16, discontinuity: bool) {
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
        let mut inner = self.inner.lock().unwrap();
        // With the lock: the times of both streams and of the sound are in order.
        let h = FrameHeader { kind: MediaKind::Video, flags: f, generation, pts_us: self.pts_us() };
        let msg = Bytes::from(h.encode(data));
        let inner = &mut *inner;
        let (cfg, gop, tx) = match stream {
            StreamId::Main => (&inner.video_cfg, &mut inner.gop, &self.tx),
            StreamId::Light => (&inner.light_cfg, &mut inner.light_gop, &self.light_tx),
        };
        let size = cfg.as_ref().map(|c| Level { width: c.width, height: c.height, fps: c.fps, bitrate_kbps: c.bitrate_kbps });
        let large = size.filter(|l| !l.is_basic());
        let config = cfg.clone().filter(|_| keyframe).map(Arc::new);
        let m = Arc::new(Media { kind: MediaKind::Video, keyframe, pts_us: h.pts_us, large, config, msg });
        if keyframe {
            gop.clear();
        }
        if gop.len() < GOP_MAX && (keyframe || !gop.is_empty()) {
            gop.push(m.clone());
        }
        // Send while holding the lock so `subscribe` never misses or duplicates a frame.
        let _ = tx.send(m);
    }

    pub fn publish_audio(&self, packet: &[u8], generation: u16) {
        let _g = self.inner.lock().unwrap();
        let h = FrameHeader { kind: MediaKind::Audio, flags: 0, generation, pts_us: self.pts_us() };
        let msg = Bytes::from(h.encode(packet));
        let m = Arc::new(Media { kind: MediaKind::Audio, keyframe: false, pts_us: h.pts_us, large: None, config: None, msg });
        let _ = self.light_tx.send(m.clone());
        let _ = self.tx.send(m);
    }

    /// Drop the cached GOPs (pipeline restarted; old frames are useless).
    pub fn clear_gop(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.gop.clear();
        inner.light_gop.clear();
    }

    /// There is no light stream any more: its viewers go to the main one.
    pub fn stop_light(&self) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.light_gop.clear();
            inner.light_cfg = None;
        }
        self.light_on.send_if_modified(|on| std::mem::replace(on, false));
    }

    /// Is there a light stream? The receiver says when that changes.
    pub fn watch_light(&self) -> watch::Receiver<bool> {
        self.light_on.subscribe()
    }

    /// What the light stream is. Its viewers get it with the next keyframe.
    pub fn set_light_config(&self, cfg: VideoConfig) {
        self.inner.lock().unwrap().light_cfg = Some(cfg);
    }

    /// Subscribe to the main stream: returns the cached GOP to send first, then the live receiver.
    pub fn subscribe(&self) -> (Vec<Arc<Media>>, broadcast::Receiver<Arc<Media>>) {
        self.subscribe_to(StreamId::Main)
    }

    pub fn subscribe_to(&self, stream: StreamId) -> (Vec<Arc<Media>>, broadcast::Receiver<Arc<Media>>) {
        let inner = self.inner.lock().unwrap();
        match stream {
            StreamId::Main => (inner.gop.clone(), self.tx.subscribe()),
            StreamId::Light => (inner.light_gop.clone(), self.light_tx.subscribe()),
        }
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

    /// The size, rate and bitrate of the main stream.
    pub fn main_level(&self) -> Option<Level> {
        let c = self.inner.lock().unwrap().video_cfg.clone()?;
        Some(Level { width: c.width, height: c.height, fps: c.fps, bitrate_kbps: c.bitrate_kbps })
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

    /// After each change of the viewers.
    fn broadcast_status(&self) {
        self.count.send_modify(|n| *n = self.viewer_count());
        let _ = self.ctl.send(self.status_msg());
    }

    // ---------------------------------------------------------------- viewers
    pub fn viewer_count(&self) -> u32 {
        self.viewers.lock().unwrap().len() as u32
    }

    /// The number of viewers. The receiver says when that changes.
    pub fn watch_viewers(&self) -> watch::Receiver<u32> {
        self.count.subscribe()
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
                about: None,
                keep: None,
                started_ms: crate::events::now_ms(),
                about_left: (ABOUT_BURST, Instant::now()),
                reports: None,
                silent_until: wait.map(|d| self.now() + d),
                stream: StreamId::Main,
                stream_reason: None,
                limit: Limit::default(),
                main_only: wait.is_none(),
                behind: None,
                follow: Follow::default(),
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
                    self.kept.lock().unwrap().extend(v.kept());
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
        if let Some(v) = self.viewers.lock().unwrap().remove(&id) {
            self.kept.lock().unwrap().extend(v.kept());
        }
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

    /// What the database must save or delete, in this order. `live`: also the connections of now.
    pub fn take_kept(&self, live: bool) -> Vec<Keep> {
        if live {
            // Under both locks: a withdrawal that comes now is after this in the list.
            let viewers = self.viewers.lock().unwrap();
            self.kept.lock().unwrap().extend(viewers.values().filter_map(ViewerInfo::kept));
        }
        std::mem::take(&mut *self.kept.lock().unwrap())
    }

    /// Viewer `id` says what its device is. `keep`: the person allows the box to keep it.
    pub fn note_about(&self, id: u64, about: About, keep: bool) {
        if let Some(v) = self.viewers.lock().unwrap().get_mut(&id) {
            if v.keep != Some(keep) {
                v.keep = Some(keep);
                if let Some(device) = v.device_id.filter(|_| !keep) {
                    self.kept.lock().unwrap().push(Keep::Forget(device));
                }
            }
            // Empty: the person withdrew the consent. That always counts.
            if about == About::default() {
                (v.about, v.reports) = (None, None);
                return;
            }
            let now = Instant::now();
            let more = (now.duration_since(v.about_left.1).as_secs() / 5).min(ABOUT_BURST.into()) as u32;
            if more > 0 {
                v.about_left = ((v.about_left.0 + more).min(ABOUT_BURST), now);
            }
            if v.about_left.0 == 0 {
                return;
            }
            v.about_left.0 -= 1;
            v.about = Some(about);
            v.reports.get_or_insert_with(|| crate::stream_report::Reports::new(now, v.bytes_sent.load(Ordering::Relaxed)));
        }
    }

    /// The last ten seconds of viewer `id`. Without the details of its device, nothing is kept.
    pub fn note_report(&self, id: u64, r: &tapkvm_proto::StreamReport) {
        if let Some(v) = self.viewers.lock().unwrap().get_mut(&id)
            && let Some(list) = v.reports.as_mut()
        {
            let hardware = v.decoder.as_ref().is_some_and(|d| d.hardware);
            list.add(r, Instant::now(), crate::events::now_ms(), v.bytes_sent.load(Ordering::Relaxed), hardware);
        }
    }

    /// The stream of viewer `id` in its own reports, with what they say.
    pub fn reports(&self, id: u64) -> Option<serde_json::Value> {
        self.viewers.lock().unwrap().get(&id)?.reports.as_ref().map(|r| r.json())
    }

    /// The device of viewer `id`, if it said so.
    pub fn about(&self, id: u64) -> Option<About> {
        self.viewers.lock().unwrap().get(&id)?.about.clone()
    }

    /// How many viewers cannot play `l`. One that is new and did not say it yet does not count.
    pub fn weak_viewers(&self, l: &Level) -> u32 {
        let now = self.now();
        self.viewers.lock().unwrap().values().filter(|v| v.weak(l, now)).count() as u32
    }

    /// Viewer `id` gets this stream now.
    pub fn note_stream(&self, id: u64, stream: StreamId) {
        if let Some(v) = self.viewers.lock().unwrap().get_mut(&id) {
            v.stream = stream;
        }
        self.membership.notify_one();
    }

    /// Viewer `id` needs the light stream, or no longer.
    pub fn note_follow(&self, id: u64, why: Option<Why>, limit: Limit) {
        if let Some(v) = self.viewers.lock().unwrap().get_mut(&id) {
            (v.stream_reason, v.limit) = (why, limit);
        }
        self.membership.notify_one();
    }

    /// Tests: the same, and a slow viewer is too slow for the main stream that runs now.
    #[cfg(test)]
    pub fn note_need(&self, id: u64, why: Option<Why>) {
        self.note_follow(id, why, Limit { slow: (why == Some(Why::Slow)).then(|| self.main_kbps()), late: None });
    }

    /// The bitrate of the main stream, 0 before the first one.
    fn main_kbps(&self) -> u32 {
        self.main_level().map_or(0, |l| l.bitrate_kbps)
    }

    /// The size of the picture that viewer `id` gets.
    pub fn picture_of(&self, id: u64) -> Option<(u32, u32)> {
        let stream = self.viewers.lock().unwrap().get(&id).map_or(StreamId::Main, |v| v.stream);
        let inner = self.inner.lock().unwrap();
        let light = inner.light_cfg.as_ref().filter(|_| stream == StreamId::Light);
        light.or(inner.video_cfg.as_ref()).map(|c| (c.width, c.height))
    }

    /// Does a viewer other than `id` follow the main stream with `l`?
    pub fn others_follow(&self, id: u64, l: &Level) -> bool {
        let (now, main_kbps) = (self.now(), self.main_kbps());
        self.viewers.lock().unwrap().values().any(|v| v.id != id && v.follows(l, main_kbps, now))
    }

    /// Can viewer `id` have the light stream next to the main one (`l`)? The encoder has room for
    /// both, and somebody else uses the main stream. A short delay of that one changes nothing.
    pub fn light_helps(&self, id: u64, l: &Level) -> bool {
        let now = self.now();
        let Some((_, two)) = *self.last_two.lock().unwrap() else { return false };
        two.now && (two.other || self.viewers.lock().unwrap().values().any(|v| v.id != id && !v.weak(l, now) && !v.slow(l)))
    }

    /// May viewer `id`, which was slow, go back to the main stream `l`? `room(main, light)`: is
    /// there room for one more viewer next to so many of each stream? If yes, it counts at
    /// once as a viewer of the main stream, so two of them never take the same room.
    pub fn may_return(&self, id: u64, l: &Level, room: impl FnOnce(u32, u32) -> bool) -> bool {
        let now = self.now();
        let mut v = self.viewers.lock().unwrap();
        let others = || v.values().filter(|x| x.id != id);
        // One with a short delay is still a viewer of the main stream.
        let light = others().filter(|x| x.needs_light(l, now)).count();
        let main = others().count() - light;
        let yes = main == 0 || room(main as u32, light as u32);
        let Some(me) = v.get_mut(&id).filter(|_| yes) else { return false };
        (me.stream_reason, me.limit) = (None, Limit::default());
        true
    }

    /// May viewer `id`, which was slow, try the next better level, and not only the one that it
    /// can follow for sure? Not if that makes the picture of the others smaller: the light stream
    /// of a slow viewer can be the reason that a level fits. `l`: the level in use.
    pub fn may_try(&self, id: u64, l: &Level, q: &crate::quality::QualityController, now: Instant) -> bool {
        let Some(limit) = self.viewers.lock().unwrap().get(&id).map(|v| v.limit) else { return true };
        let raised = limit.raised(q.bitrates());
        let over = |k: Option<u32>| k.is_some_and(|k| l.bitrate_kbps >= k);
        if over(limit.lowest()) && !over(raised.lowest()) {
            return self.may_return(id, l, |main, light| q.room_for_more(now, main, light));
        }
        let Some((best, two)) = *self.last_two.lock().unwrap() else { return true };
        let main_kbps = self.main_kbps();
        let mut v = self.viewers.lock().unwrap();
        let mut with = |limit| {
            if let Some(me) = v.get_mut(&id) {
                me.limit = limit;
            }
            q.best_for(now, &count(&v, &best, l, &two, main_kbps, now))
        };
        let (tried, kept) = (with(raised), with(limit));
        tried <= kept
    }

    /// Does a viewer follow the main stream with `l`?
    pub fn followed(&self, l: &Level) -> bool {
        self.others_follow(0, l)
    }

    /// Does a viewer need the light stream while `l` runs?
    pub fn light_needed(&self, l: &Level) -> bool {
        let now = self.now();
        self.viewers.lock().unwrap().values().any(|v| v.needs_light(l, now))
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
                j["details"] = v.about.is_some().into();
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
    #[cfg(test)]
    pub fn sample(&self, best: &Level) -> Sample {
        self.sample_two(best, best, &Two::default(), Instant::now())
    }

    /// [`Hub::sample`] with a second stream. A viewer that can use the light stream does not
    /// hold the main one down, as long as somebody else follows the main one. `level`: the
    /// one in use.
    pub fn sample_two(&self, best: &Level, level: &Level, two: &Two, now: Instant) -> Sample {
        let total = self.total_sent.load(Ordering::Relaxed);
        let mut last = self.last_sample.lock().unwrap();
        let dt = now.saturating_duration_since(last.0).as_secs_f64().max(0.001);
        // Viewers that come, go or change can ask many times a second. A rate over so short
        // a time says nothing.
        let sent_kbps = match last.2 {
            Some(k) if dt < 0.2 => k,
            _ => {
                let k = ((total - last.1) as f64 * 8.0 / 1000.0 / dt) as u32;
                *last = (now, total, Some(k));
                k
            }
        };
        let main_kbps = self.main_kbps();
        let mut v = self.viewers.lock().unwrap();
        if let Some(levels) = &two.levels {
            v.values_mut().filter(|x| x.main_only).for_each(|x| x.remember(now, main_kbps, levels));
        }
        *self.last_two.lock().unwrap() = Some((*best, *two));
        Sample { sent_kbps, ..count(&v, best, level, two, main_kbps, now) }
    }
}

/// The viewers of each stream, for [`Hub::sample_two`].
fn count(v: &HashMap<u64, ViewerInfo>, best: &Level, level: &Level, two: &Two, main_kbps: u32, now: Instant) -> Sample {
    let followed = |l: &Level| two.other || (two.lately && l == level) || v.values().any(|x| x.follows(l, main_kbps, now));
    let (top, here) = (two.top && followed(best), two.now && followed(level));
    let second = two.levels.as_ref().map_or(level, |l| &l[1]);
    let next = two.next && followed(second);
    let count = |f: &dyn Fn(&ViewerInfo) -> bool| v.values().filter(|x| f(x)).count() as u32;
    let behind = |x: &ViewerInfo| x.stream == StreamId::Main && x.lagging.load(Ordering::Relaxed);
    Sample {
        viewers: v.len() as u32,
        lagging: count(&|x| behind(x) && !(here && !x.main_only)),
        sent_kbps: 0,
        weak: count(&|x| x.weak(best, now) && !(top && !x.main_only)),
        light_top: if top { count(&|x| !x.main_only && (x.weak(best, now) || x.behind(best, main_kbps))) } else { 0 },
        light: if next { count(&|x| !x.main_only && x.behind(second, main_kbps)) } else { 0 },
        light_kbps: two.light_kbps,
        idle: !two.other && !v.values().any(|x| x.decoder.as_ref().is_some_and(|d| d.plays(best))),
        undecided: if top { count(&|x| x.decoder.is_none() && x.silent_until.is_some_and(|t| now < t)) } else { 0 },
        slow: two.levels.map(|levels| {
            let light = [top, next, false, false];
            std::array::from_fn(|i| count(&|x| x.limit.slow.is_some_and(|k| levels[i].bitrate_kbps >= k) && !(light[i] && !x.main_only)))
        }),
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

    const fn level(width: u32, height: u32, fps: u32, bitrate_kbps: u32) -> Level {
        Level { width, height, fps, bitrate_kbps }
    }
    const BEST: Level = level(1920, 1080, 60, 12_000);
    const BASIC: Level = level(1920, 1080, 30, 6000);

    fn cfg(l: Level) -> VideoConfig {
        VideoConfig { codec: "avc1.640028".into(), width: l.width, height: l.height, fps: l.fps, bitrate_kbps: l.bitrate_kbps, level: 0 }
    }
    fn viewer(hub: &Hub, name: &str, plays: Option<Level>) -> ViewerHandle {
        let h = hub.register_as(name.into(), None, "d".into(), "x".into(), "10.0.0.1".into(), Some(Duration::ZERO));
        if let Some(l) = plays {
            hub.note_decoder(h.id, &Decoder::new("d", true, l.width, l.height, l.fps));
        }
        h
    }

    /// Each stream has its own pictures, GOP and configuration. The sound is in both, and
    /// the main one is what everybody gets that asks for nothing.
    #[test]
    fn two_streams_do_not_mix() {
        let hub = Hub::new(None);
        hub.set_video_config(Some(cfg(BEST)));
        hub.set_light_config(cfg(level(1280, 720, 30, 2000)));
        let on = hub.watch_light();
        assert!(!*on.borrow());
        let (_, mut main) = hub.subscribe();
        let (_, mut light) = hub.subscribe_to(StreamId::Light);
        hub.publish_video(b"M", true, true, 1, false);
        hub.publish_light(b"l", false, false, 1, false);
        assert!(!*on.borrow(), "not before a keyframe");
        hub.publish_light(b"L", true, true, 1, false);
        assert!(*on.borrow());
        hub.publish_audio(b"a", 1);
        hub.publish_video(b"m", false, false, 1, false);
        let all = |rx: &mut broadcast::Receiver<Arc<Media>>| {
            let mut v = vec![];
            while let Ok(m) = rx.try_recv() {
                v.push((FrameHeader::decode(&m.msg).unwrap().1.to_vec(), m.large.is_some(), m.config.as_ref().map(|c| c.width)));
            }
            v
        };
        let is = |b: &[u8], large, w| (b.to_vec(), large, w);
        assert_eq!(all(&mut main), [is(b"M", true, Some(1920)), is(b"a", false, None), is(b"m", true, None)]);
        assert_eq!(all(&mut light), [is(b"l", false, None), is(b"L", false, Some(1280)), is(b"a", false, None)]);
        assert_eq!((hub.subscribe().0.len(), hub.subscribe_to(StreamId::Light).0.len()), (2, 1));
        assert_eq!((hub.frames.load(Ordering::Relaxed), hub.light_frames.load(Ordering::Relaxed)), (2, 2));
        assert_eq!(hub.video_config().unwrap().width, 1920, "recording and RTSP");
        for _ in 0..2 * GOP_MAX {
            hub.publish_light(b"l", false, false, 1, false);
        }
        assert_eq!(hub.subscribe_to(StreamId::Light).0.len(), GOP_MAX);
        hub.stop_light();
        assert!(!*on.borrow() && hub.subscribe_to(StreamId::Light).0.is_empty());
        assert_eq!(hub.subscribe().0.len(), 2, "the main stream goes on");
    }

    #[test]
    fn with_a_second_stream_a_weak_viewer_holds_nobody_down() {
        let hub = Hub::new(None);
        let two = Two { top: true, next: true, now: true, light_kbps: 2000, ..Two::default() };
        let s = |two: &Two| {
            let s = hub.sample_two(&BEST, &BEST, two, Instant::now());
            (s.viewers, s.weak, s.lagging, s.light_top, s.light)
        };
        let good = viewer(&hub, "good", Some(BEST));
        let silent = viewer(&hub, "silent", None);
        let weak = viewer(&hub, "weak", Some(BASIC));
        assert_eq!(s(&Two::default()), (3, 2, 0, 0, 0), "one stream: as before");
        assert_eq!(s(&two), (3, 0, 0, 2, 0));
        assert_eq!(s(&Two { top: false, ..two }), (3, 2, 0, 0, 0), "no room next to level 0");
        assert!(hub.light_needed(&BEST) && !hub.light_needed(&BASIC));
        // A slow one: for its first seconds it only has the mark.
        silent.lagging.store(true, Ordering::Relaxed);
        assert_eq!(s(&two), (3, 0, 0, 2, 1));
        assert_eq!(s(&Two::default()).2, 1);
        assert!(!hub.light_needed(&BASIC), "a short delay starts nothing");
        hub.note_need(silent.id, Some(Why::Slow));
        assert!(hub.light_needed(&BASIC));
        hub.note_stream(silent.id, StreamId::Light);
        assert_eq!(s(&two), (3, 0, 0, 2, 1), "slow on the light stream: the main one is not the reason");
        // Nobody is left who follows the main stream: the old rules.
        hub.unregister(good.id);
        assert_eq!(s(&two), (2, 2, 0, 0, 0));
        assert_eq!(s(&Two { other: true, ..two }), (2, 0, 0, 2, 1), "a recording needs the main stream");
        weak.lagging.store(true, Ordering::Relaxed);
        assert_eq!(s(&two).2, 1);
    }

    /// Level 0 is of use for a viewer that can play it, and for a recording.
    #[test]
    fn nobody_needs_level_0_without_a_viewer_that_plays_it() {
        let hub = Hub::new(None);
        let idle = |other| hub.sample_two(&BEST, &BEST, &Two { other, ..Two::default() }, Instant::now()).idle;
        assert!(idle(false) && !idle(true));
        viewer(&hub, "silent", None);
        viewer(&hub, "weak", Some(BASIC));
        assert!(idle(false));
        let good = viewer(&hub, "good", Some(BEST));
        assert!(!idle(false));
        good.lagging.store(true, Ordering::Relaxed);
        assert!(!idle(false), "a slow network is another reason");
        hub.unregister(good.id);
        assert!(idle(false));
    }

    /// Many viewers that come and go ask many times a second. A burst of data between two of
    /// these questions is not the rate of the network.
    #[test]
    fn two_measurements_in_a_short_time_give_the_same_rate() {
        let hub = Hub::new(None);
        let t0 = Instant::now();
        let sent = |ms| hub.sample_two(&BASIC, &BASIC, &Two::default(), t0 + Duration::from_millis(ms)).sent_kbps;
        sent(0);
        hub.add_sent(125_000);
        let rate = sent(1000);
        assert!((990..=1010).contains(&rate), "1 Mbit in 1 s: {rate}");
        hub.add_sent(125_000);
        assert_eq!((sent(1005), sent(1190)), (rate, rate));
        hub.add_sent(125_000);
        let next = sent(1500);
        assert!((3990..=4010).contains(&next), "the burst counts in the next measurement: 2 Mbit in 0.5 s: {next}");
    }

    /// The video starts again: a viewer that joins either stream gets no picture from before.
    #[test]
    fn a_restart_forgets_the_pictures_of_both_streams() {
        let hub = Hub::new(None);
        hub.publish_video(b"M", true, true, 1, false);
        hub.publish_light(b"L", true, true, 1, false);
        let kept = || [StreamId::Main, StreamId::Light].map(|s| hub.subscribe_to(s).0.len());
        assert_eq!(kept(), [1, 1]);
        hub.clear_gop();
        assert_eq!(kept(), [0, 0]);
    }

    /// The default uplink budget: 1080p60 for one viewer and one light stream fit, two times
    /// 1080p60 do not. A new viewer that then gets the light stream changes nothing.
    #[test]
    fn a_weak_or_silent_viewer_that_joins_does_not_change_the_level() {
        use crate::quality::{QualityConfig, QualityController, Reason};
        let hub = Hub::new(None);
        let two = Two { top: true, next: true, now: true, light_kbps: 2000, ..Two::default() };
        let ladder = vec![BEST, BASIC, level(1280, 720, 30, 3000), level(1280, 720, 30, 2000)];
        let mut q = QualityController::new(QualityConfig::default(), ladder, Instant::now());
        let mut eval = |two: &Two| {
            let now = Instant::now();
            let s = hub.sample_two(&BEST, &q.current(), two, now);
            q.evaluate(now, s).map(|c| (c.to, c.reason))
        };
        let join = |n: &str| hub.register_as(n.into(), None, "d".into(), "x".into(), "10.0.0.1".into(), Some(Duration::from_secs(600)));
        let good = Decoder::new("d", true, 1920, 1080, 60);
        let first = join("good");
        assert_eq!(eval(&two), None);
        hub.note_decoder(first.id, &good);
        assert_eq!(eval(&two), None);

        let weak = join("weak");
        assert_eq!(eval(&two), None, "nobody knows yet what it can play");
        hub.note_decoder(weak.id, &Decoder::new("d", true, 1280, 720, 30));
        assert_eq!(eval(&two), None);
        hub.unregister(weak.id);
        assert_eq!(eval(&two), None);

        let silent = join("silent");
        assert_eq!(eval(&two), None);
        hub.viewers.lock().unwrap().get_mut(&silent.id).unwrap().silent_until = Some(Instant::now());
        assert_eq!(eval(&two), None, "its time is over");
        hub.unregister(silent.id);
        assert_eq!(eval(&two), None);

        let second = join("second");
        assert_eq!(eval(&two), None);
        hub.note_decoder(second.id, &good);
        assert_eq!(eval(&two), Some((1, Reason::ViewerJoined)), "two that can play all do not fit");
        // Without a second stream the new viewer is one of the main stream from the start.
        hub.unregister(second.id);
        let mut q = QualityController::new(QualityConfig::default(), vec![BEST, BASIC], Instant::now());
        assert_eq!(q.evaluate(Instant::now(), hub.sample(&BEST)), None);
        join("third");
        assert_eq!(q.evaluate(Instant::now(), hub.sample(&BEST)).map(|c| c.to), Some(1));
    }

    /// The hub and the controller with a simulated clock: one step is one second.
    struct Clock {
        hub: Arc<Hub>,
        q: crate::quality::QualityController,
        t0: Instant,
        now: u64,
        /// The encoder has room for the light stream.
        room: bool,
        changes: Vec<(u64, usize)>,
    }

    impl Clock {
        fn new(room: bool) -> Self {
            Self::with(room, BEST, 16_000)
        }
        fn with(room: bool, best: Level, budget_kbps: u32) -> Self {
            use crate::quality::{QualityConfig, QualityController};
            let t0 = Instant::now();
            let ladder = vec![best, BASIC, level(1280, 720, 30, 3000), level(1280, 720, 30, 2000)];
            let q = QualityController::new(QualityConfig { budget_kbps, ..Default::default() }, ladder, t0);
            Self { hub: Hub::new(None), q, t0, now: 0, room, changes: vec![] }
        }
        fn step(&mut self) {
            self.now += 1;
            let now = self.t0 + Duration::from_secs(self.now);
            let levels = self.q.ladder().try_into().ok();
            let two = Two { top: self.room, next: self.room, now: self.room, light_kbps: 2000, levels, ..Two::default() };
            let s = self.hub.sample_two(&self.q.ladder()[0], &self.q.current(), &two, now);
            self.changes.extend(self.q.evaluate(now, s).map(|c| (self.now, c.to)));
        }
        fn run(&mut self, secs: u64) {
            (0..secs).for_each(|_| self.step());
        }
        /// A new viewer that did not say yet what it can play. It has two seconds for that.
        fn join(&self, name: &str) -> ViewerHandle {
            let h = viewer(&self.hub, name, None);
            let until = self.t0 + Duration::from_secs(self.now) + DECODER_WAIT;
            self.hub.viewers.lock().unwrap().get_mut(&h.id).unwrap().silent_until = Some(until);
            h
        }
        fn camera(&self) -> ViewerHandle {
            self.hub.register("cam".into(), None, "HA".into(), crate::ha::PLATFORM.into(), "10.0.0.2".into())
        }
        fn says(&self, h: &ViewerHandle, l: &Level) {
            self.hub.note_decoder(h.id, &Decoder::new("d", true, l.width, l.height, l.fps));
        }
        /// The seconds until level 0 runs, at most `max`.
        fn best_after(&mut self, max: u64) -> Option<u64> {
            (0..=max).find(|_| {
                let there = self.q.level() == 0;
                if !there {
                    self.step();
                }
                there
            })
        }
        fn within(&self, from: u64, to: u64) -> usize {
            self.changes.iter().filter(|(t, _)| (from..to).contains(t)).count()
        }
    }

    /// The default uplink budget has room for one viewer of 1080p60. A second one that connects
    /// and leaves all the time starts the video again for the first one only some times.
    #[test]
    fn a_viewer_that_comes_and_goes_does_not_start_the_video_again_and_again() {
        for room in [true, false] {
            let mut c = Clock::new(room);
            viewer(&c.hub, "good", Some(BEST));
            c.run(10);
            while c.now < 3600 {
                if c.q.level() == 0 {
                    let h = viewer(&c.hub, "attacker", Some(level(3840, 2160, 60, 0)));
                    c.run(6);
                    c.hub.unregister(h.id);
                }
                c.step();
            }
            assert!(c.within(0, 60) >= 3, "one mistake costs only some seconds: {:?}", c.changes);
            assert!(c.within(0, 600) <= 16 && c.within(1800, 3600) <= 8, "room {room}: {:?}", c.changes);
        }
    }

    /// The same with one connection that only says "weak", then "good".
    #[test]
    fn a_viewer_that_changes_its_decoder_does_not_start_the_video_again_and_again() {
        for waits in [1, 0] {
            let mut c = Clock::new(true);
            viewer(&c.hub, "good", Some(BEST));
            let other = viewer(&c.hub, "attacker", Some(BASIC));
            let (mut runs, mut too_much) = (0, 0);
            while c.now < 3600 {
                let l = if runs > waits { BEST } else { BASIC };
                c.hub.note_decoder(other.id, &Decoder::new("d", true, l.width, l.height, l.fps));
                c.step();
                let best = c.q.level() == 0;
                runs = if best { runs + 1 } else { 0 };
                too_much = if best && l == BEST { too_much + 1 } else { 0 };
                assert!(too_much < 2, "{} s: two viewers of 1080p60 need more than the budget", c.now);
            }
            assert!(c.within(0, 600) <= 16 && c.within(1800, 3600) <= 8, "{:?}", c.changes);
        }
    }

    /// An old app is always connected, for example on a TV. A PC that visits gets 1080p60 after
    /// some seconds, each time. The end of a visit is no reason to wait longer.
    #[test]
    fn each_visit_next_to_an_old_app_gets_the_best_level_soon() {
        for (stays, gap) in [(180, 86_400), (240, 86_400), (180, 420), (180, 120), (60, 60)] {
            let mut c = Clock::new(true);
            viewer(&c.hub, "tv", None);
            c.run(100);
            for visit in 0..12 {
                let pc = viewer(&c.hub, "pc", Some(BEST));
                let after = c.best_after(stays);
                assert!(after.is_some_and(|s| s <= 6), "visit {visit} of {stays} s each {gap} s: {after:?}, {:?}", c.changes);
                c.run(stays);
                c.hub.unregister(pc.id);
                c.run(gap);
            }
        }
        // Visits of some seconds, all the time: the TV is not started again without an end.
        let mut c = Clock::new(true);
        viewer(&c.hub, "tv", None);
        c.run(100);
        let from = c.now;
        while c.now < from + 3600 {
            let pc = viewer(&c.hub, "pc", Some(BEST));
            if c.best_after(20).is_some() {
                c.run(3);
            }
            c.hub.unregister(pc.id);
            c.step();
        }
        assert!(c.within(from, from + 600) <= 16 && c.within(from + 1800, from + 3600) <= 12, "{:?}", c.changes);
    }

    /// While level 0 rests, a weak viewer that comes and goes starts nothing again. So the next
    /// good viewer does not pay for it.
    #[test]
    fn a_weak_viewer_in_the_rest_costs_the_next_one_nothing() {
        for room in [true, false] {
            for (times, on, off) in [(10, 20, 220), (10, 60, 60), (8, 5, 25)] {
                let mut c = Clock::new(room);
                c.run(100);
                assert_eq!(c.changes, [(61, 1)], "it rests");
                for _ in 0..times {
                    let phone = viewer(&c.hub, "phone", Some(BASIC));
                    c.run(on);
                    c.hub.unregister(phone.id);
                    c.run(off);
                }
                assert_eq!(c.changes.len(), 1);
                viewer(&c.hub, "pc", Some(BEST));
                let after = c.best_after(700);
                assert!(after.is_some_and(|s| s <= 2), "{times} times {on} s on, {off} s off: {after:?}");
            }
        }
    }

    const BEST50: Level = level(1920, 1080, 50, 10_000);

    /// Old apps use the light stream only next to level 0. So level 1 can need more of the uplink
    /// than level 0. That must not keep level 0 away.
    #[test]
    fn level_0_comes_back_also_if_level_1_does_not_fit() {
        for (best, budget, old) in [(BEST50, 16_000, 2), (BEST, 18_000, 2), (BEST, 21_000, 3), (BEST, 25_000, 4), (BEST, 30_000, 5)] {
            for pc_first in [true, false] {
                let what = format!("{best:?}, budget {budget}, {old} old apps, PC first: {pc_first}");
                let mut c = Clock::with(true, best, budget);
                let pc = |c: &mut Clock| {
                    let h = c.join("pc");
                    c.step();
                    c.says(&h, &best);
                };
                if pc_first {
                    pc(&mut c);
                }
                for _ in 0..old {
                    c.join("old");
                    c.step();
                }
                if !pc_first {
                    pc(&mut c);
                }
                assert!(c.best_after(10).is_some(), "{what}: {:?}", c.changes);
                c.run(400);
                assert_eq!(c.q.level(), 0, "{what}");
                // Home Assistant brings all viewers to 1080p30 or less, and only for its visit.
                let cam = c.camera();
                let from = c.now;
                c.run(20);
                assert_ne!(c.q.level(), 0, "{what}");
                assert_eq!(c.within(from, c.now + 1), 1, "{what}, one new start: {:?}", c.changes);
                c.hub.unregister(cam.id);
                assert!(c.best_after(10).is_some(), "{what}: {:?}", c.changes);
                // After too much traffic, the network still has its 30 seconds.
                c.run(400);
                for _ in 0..5 {
                    c.hub.add_sent(u64::from(budget) * 150);
                    c.step();
                }
                assert!(c.q.level() >= 2, "{what}: {:?}", c.changes);
                let after = c.best_after(100);
                assert!(after.is_some_and(|s| s >= 25), "{what}: {after:?}, {:?}", c.changes);
            }
        }
    }

    /// Three viewers of 1080p30 are too much for these budgets. The level goes down at once,
    /// also while nobody knows what the viewers can play, and with a second stream too.
    #[test]
    fn viewers_that_connect_together_lower_the_level_at_once() {
        for room in [true, false] {
            for budget in [16_000, 18_000, 21_000] {
                let mut c = Clock::with(room, BEST, budget);
                c.run(100);
                assert_eq!(c.changes, [(61, 1)], "it rests");
                let all = [c.join("a"), c.join("b"), c.join("c")];
                c.step();
                assert_eq!(c.q.level(), 2, "budget {budget}, second stream {room}");
                all.iter().for_each(|h| c.says(h, &BEST));
                c.run(600);
                assert_eq!(c.changes.len(), 2, "budget {budget}, second stream {room}: {:?}", c.changes);
            }
        }
    }

    /// Three old apps connect before the rest begins. With the end of level 0, the level must
    /// fit too.
    #[test]
    fn the_level_after_a_weak_viewer_fits_the_uplink() {
        for room in [true, false] {
            let mut c = Clock::new(room);
            c.run(5);
            for _ in 0..3 {
                viewer(&c.hub, "old", None);
            }
            c.run(2);
            assert_eq!((c.q.level(), c.changes.len()), (2, 1), "second stream {room}: {:?}", c.changes);
        }
    }

    /// Random viewers that come, go, speak late or have a slow connection for a time. After a
    /// quiet time, the level is the best one that fits, whatever was before.
    #[test]
    fn after_a_quiet_time_the_level_is_the_best_one_that_fits() {
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut r = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        for round in 0..1500 {
            let best = [BEST, BEST50, level(2560, 1440, 60, 18_000)][r(3) as usize];
            let budget = [16_000, 18_000, 21_000, 25_000, 30_000, 40_000, 100_000][r(7) as usize];
            let room = r(4) > 0;
            let mut c = Clock::with(room, best, budget);
            let mut there: Vec<(ViewerHandle, u64)> = vec![];
            for _ in 0..25 {
                for _ in 0..1 + r(3) {
                    match r(6) {
                        0..=2 if there.len() < 7 => {
                            let kind = r(4);
                            there.push((if kind == 0 { c.camera() } else { c.join("v") }, kind));
                        }
                        3 | 4 if !there.is_empty() => {
                            let i = r(there.len() as u64) as usize;
                            c.hub.unregister(there.swap_remove(i).0.id);
                        }
                        5 if !there.is_empty() => {
                            let i = r(there.len() as u64) as usize;
                            there[i].0.lagging.store(r(2) == 0, Ordering::Relaxed);
                        }
                        _ => {}
                    }
                }
                if r(2) == 0 {
                    there.iter().filter(|v| v.1 > 1).for_each(|v| c.says(&v.0, &best));
                }
                c.run([1, 3, 10, 70, 400][r(5) as usize]);
            }
            for v in &there {
                v.0.lagging.store(false, Ordering::Relaxed);
                if v.1 > 1 {
                    c.says(&v.0, &best);
                }
            }
            c.run(2000);
            let (good, all) = (there.iter().filter(|v| v.1 > 1).count() as u32, there.len() as u32);
            let light = if room && good > 0 { there.iter().filter(|v| v.1 == 1).count() as u32 } else { 0 };
            let fits = |i: usize| {
                let l = if i == 0 { light } else { 0 };
                let main = (all - l).max(1) * c.q.ladder()[i].bitrate_kbps;
                main * 100 <= budget * 85 && (l == 0 || (main + l * 2000) * 10 <= budget * 9)
            };
            let top = usize::from(good == 0 || good + light < all);
            let want = (top..4).find(|&i| fits(i)).unwrap_or(3);
            assert_eq!(c.q.level(), want, "round {round}: {best:?}, budget {budget}, second stream {room}, {good} of {all} good");
        }
    }

    /// A slow viewer goes back only where it lowers the picture of nobody.
    #[test]
    fn a_slow_viewer_goes_back_if_there_is_room() {
        let hub = Hub::new(None);
        let slow = |n: &str| {
            let h = viewer(&hub, n, Some(BEST));
            hub.note_need(h.id, Some(Why::Slow));
            hub.note_stream(h.id, StreamId::Light);
            h
        };
        let (a, b) = (slow("a"), slow("b"));
        assert!(hub.may_return(a.id, &BEST, |_, _| panic!("alone, the level follows it")));
        hub.note_need(a.id, Some(Why::Slow));
        let good = viewer(&hub, "good", Some(BEST));
        viewer(&hub, "weak", Some(BASIC));
        let mut seen = vec![];
        assert!(!hub.may_return(a.id, &BEST, |main, light| {
            seen.push((main, light));
            false
        }));
        assert_eq!(seen, [(1, 2)], "good, and then b and weak");
        good.lagging.store(true, Ordering::Relaxed);
        assert!(!hub.may_return(a.id, &BEST, |main, _| main < 1), "a short delay of the good one changes nothing");
        good.lagging.store(false, Ordering::Relaxed);
        assert_eq!(hub.viewers.lock().unwrap()[&a.id].stream_reason, Some(Why::Slow));
        // Room for one more: the first gets it, the second does not.
        let one = |main, _| main < 2;
        assert!(hub.may_return(a.id, &BEST, one) && !hub.may_return(b.id, &BEST, one));
        assert!(hub.may_return(b.id, &BASIC, |main, light| (main, light) == (3, 0)), "each viewer plays 1080p30");
        hub.note_need(b.id, Some(Why::Slow));
        // Nobody else follows the main stream any more.
        hub.unregister(good.id);
        hub.unregister(a.id);
        assert!(hub.may_return(b.id, &BEST, |_, _| false));
        assert!(!hub.may_return(9999, &BEST, |_, _| true), "it left");
    }

    /// Home Assistant always gets the main stream. So it still brings it to 1080p30.
    #[test]
    fn a_camera_stream_never_moves() {
        let hub = Hub::new(None);
        let two = Two { top: true, next: true, now: true, light_kbps: 2000, ..Two::default() };
        viewer(&hub, "good", Some(BEST));
        let cam = hub.register("cam".into(), None, "HA".into(), crate::ha::PLATFORM.into(), "10.0.0.2".into());
        assert!(!hub.light_needed(&BEST));
        let s = hub.sample_two(&BEST, &BEST, &two, Instant::now());
        assert_eq!((s.weak, s.light_top), (1, 0));
        cam.lagging.store(true, Ordering::Relaxed);
        let s = hub.sample_two(&BEST, &BASIC, &two, Instant::now());
        assert_eq!((s.lagging, s.light), (1, 0));
    }

    #[test]
    fn the_picture_of_a_viewer_is_that_of_its_stream() {
        let hub = Hub::new(None);
        let (a, b) = (viewer(&hub, "a", Some(BEST)), viewer(&hub, "b", None));
        assert_eq!(hub.picture_of(a.id), None);
        hub.set_video_config(Some(cfg(BEST)));
        hub.note_stream(b.id, StreamId::Light);
        assert_eq!(hub.picture_of(b.id), Some((1920, 1080)), "no light stream yet");
        hub.set_light_config(cfg(level(1280, 720, 30, 2000)));
        assert_eq!((hub.picture_of(a.id), hub.picture_of(b.id)), (Some((1920, 1080)), Some((1280, 720))));
        assert!(hub.others_follow(b.id, &BEST) && !hub.others_follow(a.id, &BEST));
        let j = hub.viewers_json();
        let of = |n: &str| j.iter().find(|v| v["user"] == n).unwrap().clone();
        assert_eq!((of("a")["stream"].clone(), of("b")["stream"].clone()), ("main".into(), "light".into()));
        hub.note_need(b.id, Some(Why::Silent));
        assert_eq!(hub.viewers_json().iter().find(|v| v["user"] == "b").unwrap()["stream_reason"], "silent");
    }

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
