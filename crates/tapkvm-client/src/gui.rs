//! Desktop GUI (feature `gui`): egui window + software decoding.
//!
//! Threads:
//! * **tokio runtime** (background): networking (`net::run_display`), sign-in, discovery.
//! * **router** task: splits stream events: video → decoder thread, audio →
//!   audio player, control/status → shared UI state.
//! * **video decoder** thread: `decode` (graphics chip or OpenH264) → RGBA frame → `Shared::frame` → repaint.
//! * **audio**: pure-Rust Opus decoder → ring buffer → cpal output callback
//!   (volume/mute applied there from lock-free atomics, [`AudioControl`]).
//! * **UI** (main thread): eframe/egui.
//!
//! A/V sync (`avsync.rs`): video is shown as soon as it is decoded; audio is
//! padded/trimmed to follow the pts of the last displayed frame.
//!
//! Stability behaviour (DECISIONS.md D8): on "buffering"/"no signal"/reconnect
//! the last decoded frame stays on screen with an overlay; audio pauses.

mod actions;
mod admin_page;
mod chrome;
#[cfg(test)]
#[path = "tests/gui_clicks.rs"]
mod click_tests;
mod dialogs;
#[cfg(test)]
#[path = "tests/gui_engine.rs"]
mod engine_tests;
#[cfg(any(test, debug_assertions))]
mod fixtures;
mod gui_sys;
mod look;
#[cfg(debug_assertions)]
mod shots;
#[cfg(debug_assertions)]
mod shots_sys;
#[cfg(test)]
mod ui_tests;

use crate::avsync::{self, SyncAction};
use crate::config::{AppPrefs, ClientConfig, LocalCursor, Profile, ServerEntry};
use crate::net::{self, StreamEvent};
use crate::tls;
use actions::Action;
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc as smpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapkvm_proto::record::Recorder;
use tapkvm_proto::{AudioState, Control, InputState, VideoConfig};
use tapkvm_reach::video_queue;
use tokio::sync::{mpsc, watch};

pub use gui_sys::run;

// ================================================================= shared state

/// RGBA pixels as a PNG file.
#[cfg(test)]
fn encode_png(w: usize, h: usize, rgba: &[u8]) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(w > 0 && h > 0 && rgba.len() == w * h * 4, "bad frame size");
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header()?;
    wr.write_image_data(rgba)?;
    wr.finish()?;
    Ok(out)
}

struct Frame {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
    seq: u64,
}

#[derive(Default)]
struct Shared {
    /// The person lets the box show the details of this computer (D259).
    share_details: bool,
    frame: Option<Frame>,
    frame_seq: u64,
    /// Video clock: pts of the last displayed frame and when it was displayed.
    shown: Option<(u64, Instant)>,
    connection: String,
    connected: bool,
    fatal: Option<String>,
    input: Option<InputState>,
    audio: Option<AudioState>,
    video: Option<VideoConfig>,
    viewers: u32,
    /// Server's diagnosis when there is no picture (no signal / HDCP / mode).
    hint: Option<String>,
    /// (pinned, presented) when the server's certificate changed (D41).
    /// The pinned one, the one presented, and whether it came through the tunnel.
    cert_change: Option<(String, String, bool)>,
    /// A tunnel hostname the box reported, to be saved with it (D159).
    tunnel_learned: Option<Option<String>>,
    /// The private addresses the box reported, to be saved with it (D192).
    also_learned: Option<Vec<String>>,
    fps: f32,
    mbps: f32,
    /// The video decoder in use.
    decoder: Option<crate::decode::State>,
    /// Hardware decoding failed: to be said once.
    hardware_failed: bool,
    decode_errors: u64,
    /// The time to decode a picture, for the report (D262). 0: not known.
    decode_ms: f32,
    /// Frames skipped because the decoder fell behind (caught up at a keyframe).
    skipped: u64,
    audio_stats: AudioStats,
    /// Remote keyboard/mouse state from the server (admins only, D44).
    kvm: Option<KvmView>,
    /// The server's answer to the last "Type clipboard" (D73).
    kvm_typed: Option<String>,
    /// The server's answer to the last power action (D75).
    power_msg: Option<String>,
    /// What the server said about this connection (D124).
    conn: ConnInfo,
    /// Picture quality level in use, and whether the box chooses it.
    level: Option<u8>,
    auto_quality: bool,
    /// What this connection may change on the box, with the choices (D125).
    tune: Option<TuneView>,
    /// The box's answer to the last change: worked?, in words.
    tune_msg: Option<(bool, String)>,
    /// Connections the box accepted since the player started (reconnects too).
    joins: u64,
    /// The recording in progress (D144): the router writes what comes.
    recorder: Option<Recorder>,
    /// Why the recording stopped by itself (a full disk).
    record_error: Option<String>,
    /// The box restarts soon, after system updates (D198).
    restart: Option<tapkvm_reach::restart::Restart>,
    /// The restart was postponed or called off: said once.
    restart_off: bool,
}

/// `tune_options` from the server: mouse type and picture quality (D125).
#[derive(Clone, Default)]
struct TuneView {
    may_quality: bool,
    may_mouse: bool,
    quality_auto: bool,
    level: u8,
    levels: Vec<tapkvm_proto::QualityLevel>,
}

/// One quality level in words: "1280×720 at 60 fps, 6 Mbit/s".
fn level_words(l: &tapkvm_proto::QualityLevel) -> String {
    l.words()
}

/// Facts about the connection, for the status bar and Connection details.
#[derive(Clone, Default)]
struct ConnInfo {
    version: String,
    role: String,
    /// `Some(false)`: the unencrypted local-network video link (D62).
    encrypted: Option<bool>,
    /// Through the box's tunnel (D159).
    tunnel: bool,
}

#[derive(Clone, Default)]
struct KvmView {
    available: bool,
    note: Option<String>,
    controller: Option<String>,
    you: bool,
    /// Saved keyboard macros on the server (G17).
    macros: Vec<String>,
    /// The mouse the box presents to the source: `absolute` or `relative`.
    mode: String,
}

#[derive(Default, Clone, Copy)]
struct AudioStats {
    buffer_ms: u32,
    /// What the jitter buffer aims to hold, and how often it ran dry (D134).
    target_ms: u32,
    underruns: u64,
    /// Audio minus video clock, ms (> 0: audio early). `None` = not syncing.
    offset_ms: Option<i32>,
    corrections: u64,
}

/// Volume and mute, shared with the audio callback without locks.
pub struct AudioControl {
    volume_bits: AtomicU32,
    muted: AtomicBool,
}

impl AudioControl {
    fn new(volume: f32, muted: bool) -> Self {
        Self { volume_bits: AtomicU32::new(volume.clamp(0.0, 1.0).to_bits()), muted: AtomicBool::new(muted) }
    }
    fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }
    fn set_volume(&self, v: f32) {
        self.volume_bits.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
    fn muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }
    fn set_muted(&self, m: bool) {
        self.muted.store(m, Ordering::Relaxed);
    }
    /// Sample multiplier: 0 when muted, else a perceptual (squared) curve of the slider.
    fn gain(&self) -> f32 {
        if self.muted() {
            0.0
        } else {
            let v = self.volume();
            v * v
        }
    }
}

// ================================================================ drawing

/// How the window is drawn (D142).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drawing {
    /// wgpu: Vulkan, Metal, DirectX 12 or OpenGL ES 3.
    Wgpu,
    /// OpenGL (ES) 2 and up: the boards whose graphics wgpu can't use (a
    /// Raspberry Pi 3 has no Vulkan and only OpenGL ES 2), where wgpu fell
    /// back to drawing on the processor and took every core for a picture.
    Glow,
}

/// `TAPKVM_RENDERER=glow|wgpu` decides; otherwise wgpu when it finds a real
/// graphics chip, OpenGL when it finds only a software renderer or nothing.
/// `gpu` is asked only when the setting doesn't decide.
pub(crate) fn pick_drawing(setting: Option<&str>, gpu: impl FnOnce() -> Option<bool>) -> Drawing {
    let d = match setting.map(str::trim) {
        Some("glow") | Some("gl") | Some("opengl") => Drawing::Glow,
        Some("wgpu") => Drawing::Wgpu,
        _ => match gpu() {
            Some(true) => Drawing::Wgpu,
            _ => Drawing::Glow,
        },
    };
    tracing::info!("drawing with {}", if d == Drawing::Glow { "OpenGL" } else { "wgpu" });
    d
}

#[cfg(test)]
mod drawing_tests {
    use super::{Drawing, pick_drawing};

    #[test]
    fn a_software_renderer_means_opengl() {
        assert_eq!(pick_drawing(None, || Some(true)), Drawing::Wgpu);
        assert_eq!(pick_drawing(None, || Some(false)), Drawing::Glow, "only llvmpipe: OpenGL");
        assert_eq!(pick_drawing(None, || None), Drawing::Glow, "wgpu couldn't be asked");
        assert_eq!(pick_drawing(Some("anything"), || Some(true)), Drawing::Wgpu);
    }

    #[test]
    fn the_setting_wins_and_skips_the_question() {
        assert_eq!(pick_drawing(Some("glow"), || panic!("not asked")), Drawing::Glow);
        assert_eq!(pick_drawing(Some(" opengl "), || panic!("not asked")), Drawing::Glow);
        assert_eq!(pick_drawing(Some("wgpu"), || panic!("not asked")), Drawing::Wgpu);
    }
}

// ================================================================ video decoder

enum VideoMsg {
    Au { keyframe: bool, reset: bool, pts_us: u64, data: Vec<u8> },
}

fn spawn_video_decoder(
    shared: Arc<Mutex<Shared>>,
    ctx: egui::Context,
    open: crate::decode::Opener,
    setting: Arc<crate::decode::Setting>,
) -> video_queue::Sender<VideoMsg> {
    use crate::decode::{Decoding, Step};
    // Bounded: if decoding falls behind we drop frames until the next keyframe.
    let (tx, rx) = video_queue::queue();
    std::thread::Builder::new()
        .name("tapkvm-video".into())
        .spawn(move || {
            let mut dec = match Decoding::new(open, setting) {
                Ok(d) => d,
                Err(e) => {
                    shared.lock().unwrap().fatal = Some(format!("H.264 decoder init failed: {e}"));
                    return;
                }
            };
            let mut state = dec.state();
            shared.lock().unwrap().decoder = Some(state.clone());
            let mut rgba = Vec::new();
            let mut joins = 0;
            while let Ok(VideoMsg::Au { keyframe, reset, pts_us, data }) = rx.recv() {
                {
                    let mut s = shared.lock().unwrap();
                    if std::mem::replace(&mut joins, s.joins) != s.joins {
                        dec.new_connection();
                    }
                    if reset {
                        s.shown = None;
                    }
                }
                let step = dec.feed(&data, keyframe, reset, &mut rgba);
                let mut s = shared.lock().unwrap();
                match step {
                    Step::Picture((w, h)) => {
                        s.decode_ms = dec.took_ms();
                        s.frame_seq += 1;
                        let seq = s.frame_seq;
                        let old = s.frame.replace(Frame { w, h, rgba: std::mem::take(&mut rgba), seq });
                        // The buffer of the replaced picture is used for the next one.
                        rgba = old.map(|f| f.rgba).unwrap_or_default();
                        s.shown = Some((pts_us, Instant::now()));
                    }
                    Step::Nothing => {}
                    Step::Error => s.decode_errors += 1,
                }
                let now = dec.state();
                if now != state {
                    s.hardware_failed |= now.failed && !state.failed;
                    s.decoder = Some(now.clone());
                    state = now;
                }
                drop(s);
                if matches!(step, Step::Picture(_)) {
                    ctx.request_repaint();
                }
            }
        })
        .expect("spawn decoder thread");
    tx
}

// ================================================================= audio player

/// Plays the stream's sound through a jitter buffer (`audio_out`, D134): waits
/// for enough audio, fades over every gap, resamples continuously and follows
/// the clocks by tiny speed changes, so Wi-Fi bursts don't crackle.
struct AudioPlayer {
    follow: avsync::Follow,
    jit: Arc<Mutex<crate::audio_out::Jitter>>,
    rs: crate::audio_out::Resampler,
    out_rate: u32,
    out_channels: usize,
    decoder: Option<opus_decoder::OpusDecoder>,
    stats: AudioStats,
    scratch: Vec<f32>,
    /// The sound device is open: packets are played.
    playing: bool,
    /// Set by the sound device's error callback when the device is gone.
    lost: Arc<AtomicBool>,
    /// Opens the default sound device (`true`: not the first try).
    open: Box<dyn FnMut(bool) -> Option<gui_sys::Output> + Send>,
    /// With no sound device open, not before this time is it tried again.
    retry_at: Instant,
    /// The wait after the next failed try.
    wait: Duration,
    _stream: Option<cpal::Stream>,
}

/// The time between two tries to open the sound device. It doubles with each
/// failed try up to the maximum: ALSA itself writes some lines to the log each time.
const REOPEN_EVERY: Duration = Duration::from_secs(10);
const REOPEN_MAX: Duration = Duration::from_secs(300);

/// Fill the sound device's buffer from the jitter buffer at `gain`.
fn fill_f32(jit: &Mutex<crate::audio_out::Jitter>, gain: f32, out: &mut [f32]) {
    jit.lock().unwrap().fill(out);
    out.iter_mut().for_each(|s| *s *= gain);
}

/// The same for a device that takes 16-bit samples (`tmp`: reused scratch).
fn fill_i16(jit: &Mutex<crate::audio_out::Jitter>, gain: f32, tmp: &mut Vec<f32>, out: &mut [i16]) {
    tmp.resize(out.len(), 0.0);
    jit.lock().unwrap().fill(tmp);
    for (o, s) in out.iter_mut().zip(tmp.iter()) {
        *o = ((s * gain).clamp(-1.0, 1.0) * 32767.0) as i16;
    }
}

impl AudioPlayer {
    /// A player with no sound device yet (nothing is played).
    fn silent() -> Self {
        Self {
            jit: Arc::new(Mutex::new(crate::audio_out::Jitter::new(48_000, 2))),
            rs: crate::audio_out::Resampler::default(),
            out_rate: 48_000,
            out_channels: 2,
            decoder: opus_decoder::OpusDecoder::new(48_000, 2).ok(),
            stats: AudioStats::default(),
            scratch: Vec::new(),
            playing: false,
            lost: Arc::default(),
            follow: avsync::Follow::default(),
            open: Box::new(|_| None),
            retry_at: Instant::now() + REOPEN_EVERY,
            wait: REOPEN_EVERY,
            _stream: None,
        }
    }

    /// A player on the default sound device (silent if there is none).
    fn new(ctl: Arc<AudioControl>) -> Self {
        let mut p = Self::silent();
        p.open = Box::new(move |again| gui_sys::open_output(ctl.clone(), again));
        p.open_device(false);
        p
    }

    /// Open the default sound device and play on it from now on.
    fn open_device(&mut self, again: bool) {
        let Some(o) = (self.open)(again) else {
            self.retry_at = Instant::now() + self.wait;
            self.wait = (self.wait * 2).min(REOPEN_MAX);
            return;
        };
        self.retry_at = Instant::now() + REOPEN_EVERY;
        self.wait = REOPEN_EVERY;
        self.out_rate = o.rate;
        self.out_channels = o.channels;
        self.jit = o.jit;
        self.lost = o.lost;
        self._stream = o.stream;
        self.rs = crate::audio_out::Resampler::default();
        self.playing = true;
    }

    /// Decode one Opus packet (48 kHz stereo) into the jitter buffer, then
    /// keep the sound with the displayed picture (`video`: pts of the last
    /// shown frame and when it was shown).
    fn push(&mut self, packet: &[u8], pts_us: u64, video: Option<(u64, Instant)>) {
        if self.lost.swap(false, Ordering::Relaxed) {
            self.playing = false;
            self._stream = None;
            self.pause();
        }
        if !self.playing && Instant::now() >= self.retry_at {
            self.open_device(true);
        }
        if !self.playing {
            return;
        }
        let Some(dec) = self.decoder.as_mut() else { return };
        let mut pcm = [0f32; 5760 * 2];
        let Ok(n) = dec.decode_float(packet, &mut pcm, false) else { return };
        if n == 0 {
            return;
        }
        let ch = self.out_channels.max(1);
        let mut j = self.jit.lock().unwrap();
        let step = 48_000.0 / self.out_rate as f64 * j.speed();
        self.scratch.clear();
        self.rs.process(&pcm, n, step, ch, &mut self.scratch);
        j.push(&self.scratch);
        // A/V sync. The jitter buffer is a deliberate delay, so the sound may
        // lag the picture by up to its target before anything is corrected;
        // larger gaps are fixed with a crossfaded skip or a short silence.
        self.stats.offset_ms = None;
        if let Some((vpts, shown_at)) = video {
            let age = shown_at.elapsed().as_micros() as u64;
            let playing = avsync::audio_playing_pts(pts_us, avsync::frames_to_us(n, 48_000), j.waiting(), self.out_rate);
            if age <= avsync::MAX_VIDEO_AGE_US {
                let video_now = vpts + age.min(avsync::MAX_EXTRAPOLATE_US);
                self.stats.offset_ms = Some(((playing as i64 - video_now as i64) / 1000) as i32);
            }
            let allowance = avsync::frames_to_us(j.target(), self.out_rate);
            match self.follow.next(playing + allowance, vpts, age, self.out_rate) {
                SyncAction::Keep => {}
                SyncAction::Pad(frames) => {
                    j.delay(frames);
                    self.stats.corrections += 1;
                }
                SyncAction::Drop(frames) => {
                    j.skip(frames);
                    self.stats.corrections += 1;
                }
            }
        }
        self.stats.buffer_ms = j.ms(j.level());
        self.stats.target_ms = j.ms(j.target());
        self.stats.underruns = j.underruns;
    }

    /// Stop playing what is queued and forget the sync state.
    fn pause(&mut self) {
        self.jit.lock().unwrap().clear();
        self.follow = avsync::Follow::default();
        self.rs = crate::audio_out::Resampler::default();
        self.stats.offset_ms = None;
        self.stats.buffer_ms = 0;
    }
}

/// The box accepted a connection (the first or a reconnect): each one counts
/// for "take control on connect".
fn joined(s: &mut Shared, connection: String) {
    tracing::info!("connected: {connection}");
    s.connected = true;
    s.connection = connection;
    s.joins += 1;
    if let Some(d) = &mut s.decoder {
        d.new_connection();
    }
}

/// The link dropped: what the box said about this connection goes with it
/// (it gives remote control up on its side), so nothing shows "You control"
/// or holds the pointer while reconnecting. The last picture stays.
fn lost(s: &mut Shared, reason: String, retry_in: Duration) {
    tracing::info!("connection lost: {reason}. The next try is in {} s", retry_in.as_secs());
    s.connected = false;
    s.connection = format!("connection lost ({}); retrying in {} s", net::plain_reason(&reason), retry_in.as_secs());
    s.shown = None;
    s.kvm = None;
    s.tune = None;
    s.input = None;
    s.hint = None;
    s.level = None;
    s.kvm_typed = None;
    s.tune_msg = None;
    s.restart = None;
}

/// Write to the recording in progress, if any; a failed write ends it and
/// says why.
fn record(shared: &Mutex<Shared>, write: impl FnOnce(&mut Recorder) -> std::io::Result<()>) {
    let mut s = shared.lock().unwrap();
    let Some(r) = s.recorder.as_mut() else { return };
    if let Err(e) = write(r) {
        let kept = s.recorder.take().map(|r| r.finish());
        s.record_error = Some(match kept {
            Some(Ok(saved)) => format!(
                "Recording stopped: {e}. What was recorded is in {}.",
                saved.files.last().map(|f| f.display().to_string()).unwrap_or_default()
            ),
            _ => format!("Recording stopped: {e}."),
        });
    }
}

/// The router: passes stream events on (video to the decoder, sound to the
/// player, the rest into the shared state) and reports statistics to the
/// box once a second, until the stream ends.
fn route(
    mut rx: mpsc::UnboundedReceiver<StreamEvent>,
    shared: &Mutex<Shared>,
    vtx: &mut video_queue::Sender<VideoMsg>,
    mut audio: Option<AudioPlayer>,
    out_tx: &mpsc::UnboundedSender<Control>,
    ctx2: &egui::Context,
) {
    let mut generation = None;
    let mut audio_generation = None;
    let mut dropping = false;
    // What the box knows about the decoder.
    let mut told: Option<Control> = None;
    // What the box knows about this computer (D259).
    let mut described: Option<Control> = None;
    let (mut meter, mut all_frames, mut all_bytes) = (tapkvm_proto::report::Meter::default(), 0u64, 0u64);
    let (mut frames, mut bytes, mut since) = (0u32, 0u64, Instant::now());
    while let Some(ev) = rx.blocking_recv() {
        match ev {
            StreamEvent::Connecting { attempt } => {
                shared.lock().unwrap().connection =
                    if attempt == 1 { "connecting…".into() } else { format!("reconnecting (attempt {attempt})…") };
            }
            StreamEvent::Connected { server_name, user, version, role, encrypted, tunnel } => {
                (told, described, meter) = (None, None, Default::default());
                vtx.start();
                let mut s = shared.lock().unwrap();
                s.conn = ConnInfo { version, role, encrypted: Some(encrypted), tunnel };
                joined(
                    &mut s,
                    if tunnel { format!("{server_name} · {user} · over the internet") } else { format!("{server_name} · {user}") },
                );
            }
            StreamEvent::Tunnel(t) => {
                shared.lock().unwrap().tunnel_learned = Some(t);
                ctx2.request_repaint();
            }
            StreamEvent::Addresses(a) => {
                shared.lock().unwrap().also_learned = Some(a);
                ctx2.request_repaint();
            }
            StreamEvent::Disconnected { reason, retry_in } => {
                let mut s = shared.lock().unwrap();
                lost(&mut s, reason, retry_in);
                if let Some(a) = audio.as_mut() {
                    a.pause();
                }
            }
            StreamEvent::Fatal(e) => {
                shared.lock().unwrap().fatal = Some(e);
                ctx2.request_repaint();
                break;
            }
            StreamEvent::CertificateChanged { pinned, presented, tunnel } => {
                shared.lock().unwrap().cert_change = Some((pinned, presented, tunnel));
                ctx2.request_repaint();
                break;
            }
            StreamEvent::Control(Control::Status { input, audio: a, viewers, hint, level, auto_quality }) => {
                let mut s = shared.lock().unwrap();
                s.level = Some(level);
                s.auto_quality = auto_quality;
                s.hint = hint;
                s.input = Some(input);
                s.audio = Some(a);
                s.viewers = viewers;
                if (input != InputState::Locked || a != AudioState::Active)
                    && let Some(p) = audio.as_mut()
                {
                    p.pause();
                }
                if input != InputState::Locked {
                    s.shown = None; // frozen picture: don't sync audio to it
                }
            }
            StreamEvent::Control(Control::KvmState { available, note, controller, you, macros, mode }) => {
                shared.lock().unwrap().kvm = Some(KvmView { available, note, controller, you, macros, mode });
                ctx2.request_repaint();
            }
            StreamEvent::Control(Control::TuneOptions { quality, mouse, quality_auto, level, levels, mouse_mode: _ }) => {
                shared.lock().unwrap().tune = Some(TuneView { may_quality: quality, may_mouse: mouse, quality_auto, level, levels });
                ctx2.request_repaint();
            }
            StreamEvent::Control(Control::TuneResult { ok, message }) => {
                shared.lock().unwrap().tune_msg = Some((ok, message));
                ctx2.request_repaint();
            }
            StreamEvent::Control(Control::PowerResult { ok, message }) => {
                shared.lock().unwrap().power_msg = Some(if ok { message } else { format!("Power: {message}") });
                ctx2.request_repaint();
            }
            StreamEvent::Control(Control::RestartNotice { seconds, reason, can_postpone }) => {
                let mut s = shared.lock().unwrap();
                let told = tapkvm_reach::restart::Restart::told(seconds, &reason, can_postpone, Instant::now());
                s.restart_off = told.is_none() && s.restart.is_some();
                s.restart = told;
                ctx2.request_repaint();
            }
            StreamEvent::Control(Control::KvmTyped { typed, skipped, error }) => {
                shared.lock().unwrap().kvm_typed = Some(match error {
                    Some(e) => format!("Not typed: {e}"),
                    None if skipped.is_empty() => format!("Typed {typed} characters"),
                    None => format!("Typed {typed} characters. The source's keyboard layout has no key for: {skipped}"),
                });
                ctx2.request_repaint();
            }
            StreamEvent::Control(Control::Config { video, .. }) => {
                shared.lock().unwrap().video = video;
            }
            StreamEvent::Video { keyframe, discontinuity, generation: g, pts_us, data } => {
                frames += 1;
                bytes += data.len() as u64;
                all_frames += 1;
                all_bytes += data.len() as u64;
                meter.packet(Instant::now());
                let reset = discontinuity || generation.is_some_and(|x| x != g);
                generation = Some(g);
                record(shared, |r| r.video(keyframe, reset, pts_us, &data));
                if reset {
                    vtx.start();
                    // Sync restarts with the first frame of the new stream.
                    shared.lock().unwrap().shown = None;
                }
                if dropping && !keyframe {
                    shared.lock().unwrap().skipped += 1;
                    continue;
                }
                dropping = false;
                match vtx.try_send(VideoMsg::Au { keyframe, reset, pts_us, data }) {
                    Ok(()) => {}
                    Err(smpsc::TrySendError::Full(_)) => {
                        // catch up at next keyframe
                        dropping = true;
                        shared.lock().unwrap().skipped += 1;
                    }
                    Err(smpsc::TrySendError::Disconnected(_)) => break,
                }
            }
            StreamEvent::Audio { generation: g, pts_us, data } => {
                record(shared, |r| r.audio(pts_us, &data));
                if let Some(a) = audio.as_mut() {
                    if audio_generation.is_some_and(|x| x != g) {
                        a.pause(); // audio encoder restarted: start over
                    }
                    audio_generation = Some(g);
                    let video = shared.lock().unwrap().shown;
                    a.push(&data, pts_us, video);
                }
            }
            _ => {}
        }
        {
            let s = shared.lock().unwrap();
            let now = s.decoder.as_ref().filter(|_| s.connected).map(crate::decode::State::message);
            if now.is_some() && now != told {
                let _ = now.clone().map(|m| out_tx.send(m));
                told = now;
            }
            let about = || s.decoder.as_ref().filter(|_| s.frame_seq > 0).map(crate::decode::State::about);
            // Never over the unencrypted link (D262).
            let share = s.share_details && s.conn.encrypted == Some(true);
            if s.connected {
                // On the unencrypted link nothing, and that is no withdrawal (D263).
                if s.conn.encrypted == Some(true)
                    && let Some(m) = Control::client_info(&mut described, share, about)
                {
                    let _ = out_tx.send(m);
                }
                let counters = tapkvm_proto::report::Counters {
                    bytes: all_bytes,
                    received: all_frames,
                    shown: s.frame_seq,
                    dropped: s.skipped,
                    errors: s.decode_errors,
                    sound_gaps: audio.as_ref().map_or(0, |a| a.stats.underruns),
                };
                if let Some(mut r) = meter.report(Instant::now(), share, counters) {
                    (r.width, r.height) = s.video.as_ref().map_or((0, 0), |v| (v.width, v.height));
                    r.sound_buffer_ms = s.audio_stats.buffer_ms;
                    r.decode_ms = s.decode_ms;
                    let _ = out_tx.send(Control::StreamReport(r));
                }
            }
        }
        if since.elapsed() >= Duration::from_secs(1) {
            let secs = since.elapsed().as_secs_f32();
            let mut s = shared.lock().unwrap();
            s.fps = frames as f32 / secs;
            s.mbps = bytes as f32 * 8.0 / 1e6 / secs;
            s.audio_stats = audio.as_ref().map(|a| a.stats).unwrap_or_default();
            let _ = out_tx.send(Control::ClientStats {
                fps: s.fps,
                dropped: (s.decode_errors + s.skipped) as u32,
                buffer_ms: s.audio_stats.buffer_ms,
            });
            (frames, bytes, since) = (0, 0, Instant::now());
            drop(s);
            ctx2.request_repaint();
        }
    }
}

// ===================================================================== the app

enum Screen {
    Servers,
    Trust {
        address: String,
        info: net::ServerInfo,
    },
    Login {
        address: String,
        info: net::ServerInfo,
        fingerprint: String,
    },
    /// The certificate changed: warn, accept (re-pin) or reject (D41).
    CertChanged {
        server: Box<ServerEntry>,
        presented: String,
        /// It came through the tunnel, not from the private address.
        tunnel: bool,
        /// Found when signing in again (the box's answer): accepting goes to
        /// the sign-in, not to the picture.
        sign_in: Option<net::ServerInfo>,
    },
    Player,
}

enum AsyncResult {
    Probe(String, anyhow::Result<net::ServerInfo>),
    /// The number of the sign-in ([`TapKvmApp::login`]) and what the box said.
    Login(u64, anyhow::Result<ServerEntry>),
    Discovered(Vec<crate::discover::Found>),
    Snapshot(anyhow::Result<PathBuf>),
    /// What this box answered (GitHub had nothing newer, or was not asked).
    Update(Box<ServerEntry>, anyhow::Result<Option<crate::update::UpdateInfo>>),
    /// What GitHub's newest release offers (1.0.15).
    Github(anyhow::Result<Option<crate::github_update::Offer>>),
    /// Help → Install update finished (D144).
    Installed(anyhow::Result<crate::update::Outcome>),
    /// Preferences → Full screen at login done, in words.
    Kiosk(anyhow::Result<String>),
    /// The admin page (D185): the box asked, the question, whether a confirmation was typed.
    AdminPage(String, admin_page::PageAsk, bool, Result<admin_page::PageAnswer, tapkvm_reach::page::PageError>),
}

/// An update found, kept for Help → Install update.
#[derive(Clone)]
enum UpdateOffer {
    Box(Box<ServerEntry>, crate::update::UpdateInfo),
    Github(crate::github_update::Offer),
}

impl UpdateOffer {
    fn version(&self) -> &str {
        match self {
            Self::Box(_, i) => &i.version,
            Self::Github(o) => &o.version,
        }
    }
}

/// How the program was started, and how it ends.
#[derive(Clone, Default)]
pub struct Launch {
    /// Started by the full-screen service or with `--fullscreen`: a display.
    pub display: bool,
    /// Something starts this program again when it ends ([`crate::kiosk::kept`]).
    pub kept: bool,
    /// The window that a restart replaces.
    pub resume: Option<Resume>,
    /// Set at the end: exit with [`crate::kiosk::RESTART_EXIT`].
    pub restart: Arc<AtomicBool>,
}

impl Launch {
    fn fullscreen(&self) -> bool {
        self.resume.as_ref().map_or(self.display, |r| r.fullscreen)
    }

    /// The size and the place of the window at start.
    fn window(&self, v: egui::ViewportBuilder) -> egui::ViewportBuilder {
        let r = self.resume.as_ref();
        let v = v.with_inner_size(r.and_then(|r| r.size).unwrap_or([1280.0, 760.0])).with_fullscreen(self.fullscreen());
        let v = v.with_maximized(r.is_some_and(|r| r.maximized));
        match r.and_then(|r| r.pos) {
            Some(p) => v.with_position(p),
            None => v,
        }
    }
}

/// The window as it was before a restart (D198), given to the new program as one argument.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Resume {
    /// In points at the scale 1. `None`: full screen, or not known.
    size: Option<[f32; 2]>,
    /// `None` on Wayland, which does not tell.
    pos: Option<[f32; 2]>,
    maximized: bool,
    fullscreen: bool,
    /// A box was on the screen (its address is the argument after this one). Else the
    /// list opens, also if the preferences say to connect at start.
    playing: bool,
}

impl Resume {
    /// `None`: not readable, the window opens as usual. A size or a place that no screen
    /// has is left out.
    pub fn parse(s: &str) -> Option<Self> {
        serde_json::from_str(s).ok().map(Self::checked)
    }

    fn checked(mut self) -> Self {
        self.size = self.size.filter(|s| s.iter().all(|v| (200.0..=16_000.0).contains(v)));
        self.pos = self.pos.filter(|p| p.iter().all(|v| (-32_000.0..=32_000.0).contains(v)));
        self
    }
}

/// The box and the window, for the next start by a service: that has its own fixed arguments (D198).
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct Handover {
    pub server: Option<String>,
    pub resume: Resume,
}

impl Handover {
    pub fn path() -> std::path::PathBuf {
        crate::config::path().with_file_name("restart.json")
    }

    /// What the client before this one left, one time. Not when it is older than a minute:
    /// then the service was stopped meanwhile, and its own arguments count.
    pub fn take(p: &std::path::Path) -> Option<Self> {
        let text = std::fs::read_to_string(p).ok()?;
        let age = std::fs::metadata(p).and_then(|m| m.modified()).ok()?.elapsed();
        std::fs::remove_file(p).ok()?;
        let h: Self = serde_json::from_str(&text).ok().filter(|_| age.is_ok_and(|a| a < Duration::from_secs(60)))?;
        Some(Self { resume: h.resume.checked(), ..h })
    }

    fn leave(&self, p: &std::path::Path) -> anyhow::Result<()> {
        crate::config::write_private(p, serde_json::to_string(self)?.as_bytes())
    }

    /// The arguments that open the window again.
    fn args(self, display: bool) -> Vec<String> {
        let mut args: Vec<String> = vec![];
        if display {
            args.push("--fullscreen".into());
        }
        args.push("--resume-window".into());
        args.push(serde_json::to_string(&self.resume).unwrap_or_default());
        args.extend(self.server);
        args
    }
}

pub struct TapKvmApp {
    /// How this run was started.
    launch: Launch,
    /// The last key, mouse or touch in the window.
    last_touch: Instant,
    /// The end of the notice of a display before it starts an update.
    restart_at: Option<Instant>,
    /// The version of an update that did not stay: offered, never installed by itself.
    update_failed: Option<String>,
    rt: tokio::runtime::Runtime,
    cfg: ClientConfig,
    screen: Screen,
    shared: Arc<Mutex<Shared>>,
    /// The admin page that is open in the browser, served from here (D185), and the address
    /// of its box.
    admin_page: Option<(String, tapkvm_reach::page::PageProxy)>,
    /// The box of the list whose admin page was asked for; none: the one that plays.
    page_box: Option<ServerEntry>,
    /// A box was asked for its admin page and did not answer yet.
    page_opening: bool,
    /// A link for the browser, opened in the next frame.
    open_link: Option<String>,
    results_tx: smpsc::Sender<AsyncResult>,
    results_rx: smpsc::Receiver<AsyncResult>,
    // inputs
    address: String,
    username: String,
    password: String,
    totp: String,
    pair_code: String,
    use_pairing: bool,
    /// The name of this device as typed in the sign-in form, saved with the sign-in.
    device: Option<String>,
    /// The number of the last sign-in or pairing. The answer of one with another number comes
    /// too late: the person went back, forgot the box or plays another one.
    login: u64,
    /// The address of the box of that sign-in.
    login_box: String,
    busy: bool,
    error: Option<String>,
    discovered: Vec<crate::discover::Found>,
    // player
    stop: Option<watch::Sender<bool>>,
    /// What the stream tells the box: is this a display that nobody sits at?
    as_display: watch::Sender<bool>,
    texture: Option<egui::TextureHandle>,
    shown_seq: u64,
    fullscreen: bool,
    audio_on: bool,
    audio_ctl: Arc<AudioControl>,
    /// Volume/mute changed and not yet saved (saved ~1 s after the last change).
    audio_prefs_dirty: Option<Instant>,
    show_stats: bool,
    /// Video decoding, for the decoder thread.
    decoding: Arc<crate::decode::Setting>,
    /// Short message at the bottom of the video (snapshot saved, …) and its expiry.
    toast: Option<(String, Instant)>,
    /// The update checks of this run (D170).
    schedule: crate::auto_update::Schedule,
    update_notice: Option<String>,
    /// The notice that was a dialog already.
    notice_shown: Option<String>,
    update_offer: Option<UpdateOffer>,
    installing: bool,
    /// The install in progress was asked for (Check or Install update), not automatic.
    install_asked: bool,
    /// Install the offer at the next frame: `Some(asked)` (D170).
    install_wanted: Option<bool>,
    /// The version installed or downloaded in this run: never done twice.
    update_done: Option<String>,
    /// What the install did, kept for Restart now and Help → Install update.
    update_ready: Option<crate::update::Outcome>,
    /// How this copy is updated (found once, when first needed).
    install_kind: Option<crate::auto_update::InstallKind>,
    /// Close the stream, start the new version and quit at the next frame.
    relaunch_wanted: bool,
    /// The new version was started (the tests start nothing).
    relaunched: bool,
    /// When the recording in progress started.
    recording_since: Option<Instant>,
    current: Option<ServerEntry>,
    /// Server to start playing once the UI has a context (after sign-in).
    pending_connect: Option<ServerEntry>,
    /// Messages to the server on the current stream (remote control).
    out: Option<mpsc::UnboundedSender<Control>>,
    kvm_in: crate::kvm_input::KvmInput,
    kvm_was_you: bool,
    /// Control was taken while in full screen: leaving full screen gives it
    /// back (D133); control taken in the window stays (D142).
    kvm_taken_in_fullscreen: bool,
    /// The dialog box that is open (D124).
    dialog: Option<dialogs::Dialog>,
    /// The user asked for the update check (say so when there is none).
    update_asked: bool,
    /// Quit was chosen or confirmed: don't ask again when the window closes.
    quit_confirmed: bool,
    /// Control was taken by itself for this connection (profile), once.
    auto_took: bool,
    /// `Shared::joins` when `auto_took` was last reset.
    auto_joins: u64,
    /// The window holds the pointer (relative mouse while in control).
    grabbed: bool,
    /// The hold began: egui must forget where the pointer is, or what is there stays lit.
    pointer_gone: bool,
    /// The events of this frame while the pointer is held, the clicks too (`hold_input`).
    held: Option<Vec<egui::Event>>,
    /// The user freed the pointer for the menus and is still in control (D237).
    pointer_free: bool,
    /// Take control once the encrypted link is up: Take control was asked for
    /// on the unencrypted video link, which carries video only (D62, D133).
    take_when_secure: bool,
}

/// How long a short message stays.
const TOAST: Duration = Duration::from_secs(6);

impl TapKvmApp {
    /// The app as the window opens: saved settings, their look, a search of
    /// the network, and the server to play straight away, if any.
    /// `said`: a message about the settings file from before the window.
    fn start(ctx: &egui::Context, autoconnect: Option<ServerEntry>, said: Option<String>, launch: Launch) -> Self {
        // A file that does not read is moved aside and said, never written over (1.2.0 audit).
        let (cfg, unread) = ClientConfig::load_or_recover(&crate::config::path());
        let mut app = Self::build(cfg);
        app.error = unread.or(said);
        // The check at start (D170): the tests built with `build` have none.
        app.schedule = crate::auto_update::Schedule::new(Instant::now());
        app.launch = launch;
        // An update started another version than this one: the old one came back, or the
        // release has a wrong file. Never install it again in a loop.
        app.update_failed = crate::update::failed_version(&crate::update::tried_path(), crate::update::CURRENT_VERSION);
        if let Some(v) = &app.update_failed {
            tracing::warn!(
                "the update to {v} did not stay, version {} runs: it is not installed by itself again",
                crate::update::CURRENT_VERSION
            );
        }
        bundled_fonts(ctx);
        apply_prefs(ctx, &app.cfg.app);
        app.discover(ctx);
        // A server named on the command line, else the default one if the
        // preferences say to connect when the app starts.
        let at_start = app.cfg.app.connect_on_start && app.launch.resume.is_none();
        // The window opens full screen: the app knows it, so the bar works and is shown
        // first (D133). Before the stream, which tells the box.
        if app.launch.fullscreen() {
            app.set_fullscreen(true, ctx);
        }
        // The box to open is not saved: the message is in the list, not behind another box.
        let at_start = at_start && app.error.is_none();
        let auto = autoconnect.or_else(|| at_start.then(|| app.cfg.find(None).cloned()).flatten());
        if let Some(s) = auto {
            app.start_player(s, ctx);
        }
        // After a restart the window is as it was, not as the profile says.
        if app.fullscreen && app.launch.resume.is_some() && !app.launch.fullscreen() {
            app.set_fullscreen(false, ctx);
        }
        app
    }

    /// The app with these settings and no window yet (also used by the tests).
    fn build(cfg: ClientConfig) -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio runtime");
        let (results_tx, results_rx) = smpsc::channel();
        let audio_ctl = Arc::new(AudioControl::new(cfg.volume, cfg.muted));
        Self {
            launch: Launch::default(),
            last_touch: Instant::now(),
            restart_at: None,
            update_failed: None,
            rt,
            cfg,
            screen: Screen::Servers,
            shared: Arc::new(Mutex::new(Shared::default())),
            admin_page: None,
            page_box: None,
            page_opening: false,
            open_link: None,
            results_tx,
            results_rx,
            address: String::new(),
            username: String::new(),
            password: String::new(),
            totp: String::new(),
            pair_code: String::new(),
            use_pairing: false,
            device: None,
            login: 0,
            login_box: String::new(),
            busy: false,
            error: None,
            discovered: vec![],
            stop: None,
            as_display: watch::Sender::new(false),
            texture: None,
            shown_seq: 0,
            fullscreen: false,
            audio_on: true,
            audio_ctl,
            audio_prefs_dirty: None,
            show_stats: false,
            decoding: Arc::default(),
            toast: None,
            schedule: crate::auto_update::Schedule::without_start(Instant::now()),
            update_notice: None,
            notice_shown: None,
            update_offer: None,
            installing: false,
            install_asked: false,
            install_wanted: None,
            update_done: None,
            update_ready: None,
            install_kind: None,
            relaunch_wanted: false,
            relaunched: false,
            recording_since: None,
            current: None,
            pending_connect: None,
            out: None,
            kvm_in: Default::default(),
            kvm_was_you: false,
            kvm_taken_in_fullscreen: false,
            dialog: None,
            update_asked: false,
            quit_confirmed: false,
            auto_took: false,
            auto_joins: 0,
            grabbed: false,
            pointer_gone: false,
            held: None,
            pointer_free: false,
            take_when_secure: false,
        }
    }

    fn discover(&self, ctx: &egui::Context) {
        let tx = self.results_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let found = crate::discover::browse(Duration::from_secs(3)).unwrap_or_default();
            let _ = tx.send(AsyncResult::Discovered(found));
            ctx.request_repaint();
        });
    }

    fn probe(&mut self, address: String, ctx: &egui::Context) {
        self.busy = true;
        self.error = None;
        self.forget_secrets();
        let tx = self.results_tx.clone();
        let ctx = ctx.clone();
        let hp = crate::config::normalize_address(&address);
        let saved = self.cfg.servers.iter().any(|s| s.host_port() == hp && !s.fingerprint.is_empty());
        self.rt.spawn(async move {
            let r = if saved { net::info(&address, None).await } else { net::first_info(&address).await };
            let _ = tx.send(AsyncResult::Probe(address, r));
            ctx.request_repaint();
        });
    }

    /// Add by address: an address is probed; a pairing link pairs (D176).
    /// The internet address of a box alone is never probed: a first contact
    /// through the tunnel cannot check the certificate.
    fn add_by_address(&mut self, text: String, ctx: &egui::Context) {
        let text = text.trim().to_string();
        if !crate::pairing::is_link(&text) {
            match crate::pairing::internet_name(&text, &self.cfg.servers) {
                Some(m) => self.error = Some(m),
                None => self.probe(text, ctx),
            }
            return;
        }
        self.error = None;
        let link = match crate::pairing::parse(&text) {
            Ok(l) => l,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        // Only Accept new certificate changes the pin of a saved box (D173).
        if let Some(s) = self.cfg.servers.iter().find(|s| s.host_port() == link.host)
            && tls::normalize_fp(&s.fingerprint) != link.fp
        {
            self.error = Some(format!(
                "\"{}\" is saved with another certificate than the one in the pairing link. The code was not sent. Use Sign in again… on the box to see the certificate.",
                s.name
            ));
            return;
        }
        self.busy = true;
        self.forget_secrets();
        // The link holds the one-time code: not kept in the field.
        self.address.clear();
        let (tx, no) = (self.results_tx.clone(), self.new_login(&link.host));
        let ctx = ctx.clone();
        let device = net::device_info(&self.cfg.device_name());
        self.rt.spawn(async move {
            let r = net::pair_link(&link.host, &link.fp, link.tunnel.as_deref(), &link.code, device).await;
            let _ = tx.send(AsyncResult::Login(no, r));
            ctx.request_repaint();
        });
    }

    /// Typed password, authenticator code and pairing code: kept only while the
    /// sign-in screen needs them (1.2.0 audit).
    fn forget_secrets(&mut self) {
        self.password.clear();
        self.totp.clear();
        self.pair_code.clear();
    }

    /// The number of a sign-in or a pairing that starts now.
    fn new_login(&mut self, address: &str) -> u64 {
        self.login_box = crate::config::normalize_address(address);
        self.login += 1;
        self.login
    }

    /// The person does not wait for the sign-in that runs, if any: its answer comes too late.
    fn drop_login(&mut self) {
        self.login += 1;
        self.busy = false;
    }

    /// A sign-in worked after the person went away from it: nothing is saved or opened. The
    /// box is asked to end it, and the device can still be on its list.
    fn late_login(&mut self, entry: ServerEntry) {
        self.notify(format!(
            "The sign-in to \"{}\" was stopped. This computer can be on the list of devices of the box.",
            shown_name(&entry)
        ));
        self.rt.spawn(async move {
            if let Err(e) = net::sign_out(&entry).await {
                tracing::warn!("a sign-in that was stopped is not ended on the box: {e:#}");
            }
        });
    }

    /// Forget a saved box. What still uses its sign-in here ends too: the stream, the admin
    /// page in the browser, and a sign-in or a question that waits for an answer.
    fn forget(&mut self, address: &str, ctx: &egui::Context) {
        let hp = crate::config::normalize_address(address);
        let entry = self.cfg.servers.iter().find(|s| s.host_port() == hp).cloned().unwrap_or_default();
        let this = |a: &str| a == hp || entry.was.iter().any(|w| w == a);
        if self.current.as_ref().is_some_and(|c| c.host_port() == hp) {
            self.perform_now(Action::Disconnect, ctx);
        }
        self.admin_page.take_if(|(a, _)| this(a));
        self.page_box.take_if(|b| this(&b.host_port()));
        if this(&self.login_box) {
            self.drop_login();
        }
        self.change_cfg(move |c| {
            if !c.remove(&hp) {
                // Another window saved its new address (D192).
                c.servers.retain(|s| !(s.was.contains(&hp) && s.fingerprint == entry.fingerprint));
                c.check_default();
            }
        });
    }

    /// The box answered a probe. A box saved at that address is checked against
    /// its saved certificate (D41): another one is the red warning, never the
    /// first-contact question; the same one goes straight to the sign-in.
    fn probed(&mut self, address: String, info: net::ServerInfo) {
        let hp = crate::config::normalize_address(&address);
        let saved = self.cfg.servers.iter().find(|s| s.host_port() == hp).cloned();
        self.screen = match saved {
            Some(server) if tls::normalize_fp(&server.fingerprint) != tls::normalize_fp(&info.fingerprint) => {
                Screen::CertChanged { server: server.into(), presented: info.fingerprint.clone(), tunnel: false, sign_in: Some(info) }
            }
            Some(server) => Screen::Login { address, info, fingerprint: server.fingerprint },
            None => Screen::Trust { address, info },
        };
    }

    fn sign_in(&mut self, address: String, info: net::ServerInfo, fingerprint: String, ctx: &egui::Context) {
        self.busy = true;
        self.error = None;
        let (tx, no) = (self.results_tx.clone(), self.new_login(&address));
        let ctx = ctx.clone();
        let (user, pw, totp, code, pairing) =
            (self.username.clone(), self.password.clone(), self.totp.clone(), self.pair_code.clone(), self.use_pairing);
        let typed = self.device.as_deref().map(str::trim).filter(|d| !d.is_empty());
        let device = net::device_info(&typed.map_or_else(|| self.cfg.device_name(), str::to_string));
        self.rt.spawn(async move {
            let r = if pairing {
                net::pair(&address, &fingerprint, &code, device).await
            } else {
                net::login(&address, &fingerprint, &user, &pw, (!totp.is_empty()).then_some(totp), device).await
            };
            let r = r.map(|l| ServerEntry {
                name: info.name.clone(),
                address: address.clone(),
                fingerprint: fingerprint.clone(),
                username: l.user,
                token: l.token,
                device_id: l.device_id,
                profile: Default::default(),
                tunnel: info.tunnel.clone(),
                ..Default::default()
            });
            let _ = tx.send(AsyncResult::Login(no, r));
            ctx.request_repaint();
        });
    }

    fn start_player(&mut self, server: ServerEntry, ctx: &egui::Context) {
        self.stop_player();
        self.drop_login();
        let (tx, rx) = mpsc::unbounded_channel::<StreamEvent>();
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let (stop_tx, stop_rx) = watch::channel(false);
        self.out = Some(out_tx.clone());
        // This server's profile (D124): sound, input, statistics, fullscreen.
        let profile = server.profile.clone();
        self.audio_on = profile.audio;
        self.apply_profile_audio(&profile);
        self.show_stats = profile.show_stats;
        self.kvm_in.opts = crate::kvm_input::InputOptions {
            invert_scroll: profile.invert_scroll,
            scroll_speed: profile.scroll_speed,
            ..Default::default()
        };
        self.kvm_in.reset();
        self.kvm_was_you = false;
        self.kvm_taken_in_fullscreen = false;
        (self.auto_took, self.auto_joins) = (false, 0);
        if profile.start_fullscreen && !self.fullscreen {
            self.set_fullscreen(true, ctx);
        }
        self.as_display = watch::Sender::new(self.is_display());
        self.pass_on_decoding();
        self.rt.spawn(net::run_display(server.clone(), self.as_display.subscribe(), tx, out_rx, stop_rx));
        let mut vtx = spawn_video_decoder(self.shared.clone(), ctx.clone(), crate::decode::opener(), self.decoding.clone());
        let shared = self.shared.clone();
        let ctx2 = ctx.clone();
        let audio_on = self.audio_on;
        let audio_ctl = self.audio_ctl.clone();
        // Router: runs on a plain thread so the (non-Send) cpal stream can live there.
        std::thread::Builder::new()
            .name("tapkvm-router".into())
            .spawn(move || {
                let audio = if audio_on { Some(AudioPlayer::new(audio_ctl)) } else { None };
                route(rx, &shared, &mut vtx, audio, &out_tx, &ctx2);
            })
            .expect("spawn router");
        self.stop = Some(stop_tx);
        self.current = Some(server);
        self.screen = Screen::Player;
    }

    /// The settings of Video decoding and of the device details, for the threads of the stream.
    fn pass_on_decoding(&self) {
        use crate::decode::{AUTOMATIC_USES_HARDWARE, Want};
        self.decoding.set(Want::of(self.cfg.app.video_decoding, AUTOMATIC_USES_HARDWARE));
        self.shared.lock().unwrap().share_details = self.current.as_ref().is_some_and(|c| c.profile.share_details);
    }

    /// A display that nobody sits at. Out of full screen, a person uses the window.
    fn is_display(&self) -> bool {
        self.launch.display && self.fullscreen
    }

    /// Tell the box when full screen changed on a display. This breaks the connection for a
    /// moment, so it waits for the end of control and of a recording.
    fn tell_display(&mut self) {
        let now = self.is_display();
        if *self.as_display.borrow() == now || self.controls_or_records() {
            return;
        }
        let s = self.shared.lock().unwrap();
        // The same visit to the box: control that the person gave back is not taken again.
        if s.connected {
            self.auto_joins = s.joins + 1;
        }
        drop(s);
        self.as_display.send_replace(now);
    }

    fn kvm_send(&self, m: Control) {
        if let Some(o) = &self.out {
            let _ = o.send(m);
        }
    }

    fn stop_player(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(true);
        }
        self.stop_recording();
        self.save_audio_prefs();
        self.texture = None;
        self.current = None;
        // A question about the admin page was for the box until now: what the person typed
        // must not go to the next one. Its answer comes too late.
        self.page_box = None;
        self.dialog.take_if(|d| matches!(d, dialogs::Dialog::PageConfirm { .. } | dialogs::Dialog::PageRemote { .. }));
        self.out = None; // closing the stream also ends remote control on the server
        self.kvm_in.reset();
        self.kvm_was_you = false;
        self.kvm_taken_in_fullscreen = false;
        self.take_when_secure = false;
        // The server list shows no connection (Help → Check for a newer version
        // needs one). A new object: the threads of this stream can still write to the
        // old one, and must not change what the next box shows.
        self.shared = Arc::new(Mutex::new(Shared::default()));
    }

    fn poll_results(&mut self) {
        while let Ok(r) = self.results_rx.try_recv() {
            let late = matches!(&r, AsyncResult::Login(no, _) if *no != self.login);
            if matches!(r, AsyncResult::Discovered(_) | AsyncResult::Probe(..) | AsyncResult::Login(..)) && !late {
                self.busy = false;
            }
            match r {
                AsyncResult::AdminPage(host, ask, typed, r) => self.admin_page_answer(host, ask, typed, r),
                AsyncResult::Snapshot(Ok(path)) => self.notify(format!("Snapshot saved: {}", path.display())),
                AsyncResult::Snapshot(Err(e)) => self.notify(format!("Snapshot failed: {e:#}")),
                AsyncResult::Github(Ok(Some(o))) => {
                    self.schedule.end();
                    let msg = format!("Update {} available on GitHub ({}): Help → Install update", o.version, o.repo);
                    self.offer_found(UpdateOffer::Github(o), msg);
                }
                AsyncResult::Github(Ok(None)) => {
                    self.schedule.end();
                    if std::mem::take(&mut self.update_asked) {
                        self.dialog = Some(dialogs::Dialog::Message {
                            title: "No newer version".into(),
                            text: format!("Version {} is the newest the box and GitHub have for this computer.", env!("CARGO_PKG_VERSION")),
                        });
                    }
                }
                AsyncResult::Github(Err(e)) => {
                    self.schedule.end();
                    tracing::debug!("update check on GitHub failed: {e:#}");
                    if std::mem::take(&mut self.update_asked) {
                        self.dialog = Some(dialogs::Dialog::Message {
                            title: "Could not check GitHub for a newer version".into(),
                            text: format!("GitHub: {e:#}"),
                        });
                    }
                }
                AsyncResult::Update(_, Ok(Some(info))) if !info.available => {
                    self.schedule.end();
                    if std::mem::take(&mut self.update_asked) {
                        self.dialog = Some(dialogs::Dialog::Message {
                            title: "Getting the newer version".into(),
                            text: "The box is getting a newer client from its release. Check again in a minute: Help → Check for a newer version."
                                .into(),
                        });
                    }
                }
                AsyncResult::Update(server, Ok(Some(info))) => {
                    self.schedule.end();
                    let msg = format!(
                        "\"{}\" offers version {} (signature not checked): Help → Install update",
                        shown_name(&server),
                        info.version
                    );
                    self.offer_found(UpdateOffer::Box(server, info), msg);
                }
                AsyncResult::Kiosk(Ok(m)) => self.notify(m),
                AsyncResult::Kiosk(Err(e)) => {
                    self.dialog =
                        Some(dialogs::Dialog::Message { title: "Full screen at login not changed".into(), text: format!("{e:#}") })
                }
                AsyncResult::Installed(r) => {
                    self.installing = false;
                    let asked = std::mem::take(&mut self.install_asked);
                    self.installed(r, asked);
                }
                AsyncResult::Update(_, Ok(None)) => {
                    self.schedule.end();
                    if std::mem::take(&mut self.update_asked) {
                        self.dialog = Some(dialogs::Dialog::Message {
                            title: "No newer version".into(),
                            text: format!("Version {} is the newest this box has for this computer.", env!("CARGO_PKG_VERSION")),
                        });
                    }
                }
                AsyncResult::Update(_, Err(e)) => {
                    self.schedule.end();
                    tracing::debug!("update check failed: {e:#}");
                    if std::mem::take(&mut self.update_asked) {
                        self.dialog =
                            Some(dialogs::Dialog::Message { title: "Could not check for a newer version".into(), text: format!("{e:#}") });
                    }
                }
                AsyncResult::Discovered(f) => self.discovered = f,
                // A late answer does not hide a stream that runs.
                AsyncResult::Probe(_, Ok(_)) if matches!(self.screen, Screen::Player) => {}
                AsyncResult::Probe(address, Ok(info)) => self.probed(address, info),
                AsyncResult::Probe(address, Err(e)) => {
                    use tapkvm_reach::first_contact::Refused;
                    self.error = Some(match e.downcast_ref::<Refused>() {
                        // Nothing was sent: the reason, which names the pairing link.
                        Some(r @ Refused::Public(_)) => r.to_string(),
                        _ => {
                            let hint = crate::pairing::hint_for(&address).map(|h| format!(". {h}")).unwrap_or_default();
                            format!("cannot reach server: {}{hint}", format!("{e:#}").trim_end_matches('.'))
                        }
                    });
                }
                AsyncResult::Login(_, Ok(entry)) if late => self.late_login(entry),
                AsyncResult::Login(_, Err(_)) if late => {}
                AsyncResult::Login(_, Ok(entry)) => {
                    self.forget_secrets();
                    let device = self.device.take();
                    // Signing in again keeps the server's own name and profile.
                    let entry = self.change_cfg(move |c| {
                        if let Some(d) = &device {
                            c.name_device(d);
                        }
                        c.signed_in(entry.clone())
                    });
                    self.pending_connect = Some(entry);
                }
                AsyncResult::Login(_, Err(e)) => self.error = Some(format!("{e:#}")),
            }
        }
    }
}

/// What to do when the box offers an update to a copy from a package
/// manager or a disk image (the box has the program only).
fn package_manager_dialog(manager: &str, version: &str) -> dialogs::Dialog {
    if manager == "disk-image" {
        return dialogs::Dialog::Message {
            title: "Update from the disk image".into(),
            text: format!(
                "TapKVM on a Mac is updated from its signed disk image, not with the program of a box (that would \
                 break the app's signature). Install version {version}: Help → Check for a newer version gets \
                 TapKVM-{version}-macos-apple-silicon.dmg from GitHub, or download it from the release."
            ),
        };
    }
    dialogs::Dialog::Message {
        title: "Update with the package manager".into(),
        text: format!(
            "TapKVM was installed with {manager}, which keeps track of its files. Install version {version} \
             the same way: download tapkvm-client {version} for this computer from the release and \
             install it with {manager}."
        ),
    }
}

/// Start the program at `exe` beside this one. A Mac app is opened by the system: it is
/// then an app of its own, not a child of this one.
fn launch(exe: &std::path::Path, args: &[String]) -> std::io::Result<()> {
    use std::process::Command;
    let Some(app) = crate::mac_bundle::bundle_of(exe) else {
        return Command::new(exe).args(args).spawn().map(|_| ());
    };
    let st = Command::new("open").arg("-n").arg(app).arg("--args").args(args).status()?;
    if st.success() { Ok(()) } else { Err(std::io::Error::other(format!("open: {st}"))) }
}

/// A key, the mouse or a touch, not what the system tells the window.
fn by_a_person(e: &egui::Event) -> bool {
    use egui::Event::*;
    matches!(
        e,
        Copy | Cut
            | Paste(_)
            | Text(_)
            | Key { .. }
            | PointerMoved(_)
            | MouseMoved(_)
            | PointerButton { .. }
            | Zoom(_)
            | Ime(_)
            | Touch { .. }
            | MouseWheel { .. }
    )
}

/// The name of a box for a message: the box chose it, so only a short line of it.
fn shown_name(server: &ServerEntry) -> String {
    server.name.chars().filter(|c| !c.is_control()).take(40).collect()
}

/// The question before the program that a box offers is installed: the box itself
/// gives the size and the checksum, so nothing shows that it is TapKVM's release.
/// The offer goes with the question: the button installs what the text names.
fn question_for_box(server: ServerEntry, info: crate::update::UpdateInfo) -> dialogs::Dialog {
    let name = shown_name(&server);
    dialogs::Dialog::Confirm {
        title: format!("Install the program from \"{name}\"?"),
        text: format!(
            "Version {} comes from the box \"{name}\" ({}), not from the signed release on GitHub. The client does not check the release signature of this program. \
             The size and the checksum come from the same box. If another person controls the box, the program can do on this computer all that you can do.\n\n\
             Install it only if you trust this box. After the install, the client closes the stream and starts again.",
            info.version,
            server.host_port()
        ),
        ok: format!("Install from \"{name}\""),
        then: dialogs::Pending::InstallFromBox(Box::new((server, info))),
    }
}

/// The last step of a downloaded package or disk image, in a dialog.
fn step_dialog(o: &crate::update::Outcome) -> dialogs::Dialog {
    use crate::update::Outcome;
    match o {
        Outcome::Package { path, command, version } if command.starts_with("open ") => dialogs::Dialog::Message {
            title: "Update downloaded".into(),
            text: format!(
                "TapKVM {version} is downloaded to {} (signature and checksum checked). Open it \
                 and drag TapKVM to Applications, replacing the old one:\n\n{command}",
                path.display()
            ),
        },
        Outcome::Package { path, command, version } => dialogs::Dialog::Message {
            title: "Update downloaded".into(),
            text: format!(
                "tapkvm-client {version} is downloaded to {} (signature and checksum checked). \
                 TapKVM was installed with a package manager; install it with:\n\n{command}",
                path.display()
            ),
        },
        Outcome::Restart { version } => dialogs::Dialog::Message {
            title: "Update installed".into(),
            text: format!("Version {version} is installed. It runs from the next start."),
        },
        Outcome::UsePackageManager { manager, version } => package_manager_dialog(manager, version),
    }
}

/// Does the box send sound (D134)? Off (HDMI sound switched off on the box)
/// and unavailable (nothing connected) mean no: the sound controls then show
/// muted and can't be used. Not known yet (not connected) counts as yes.
pub(crate) fn box_sends_sound(audio: Option<AudioState>) -> bool {
    !matches!(audio, Some(AudioState::Disabled | AudioState::Unavailable))
}

impl TapKvmApp {
    /// The box this client is connected to sends no sound (D134).
    pub(crate) fn box_silent(&self) -> bool {
        let s = self.shared.lock().unwrap();
        s.connected && !box_sends_sound(s.audio)
    }

    fn notify(&mut self, msg: String) {
        self.toast = Some((msg, Instant::now() + TOAST));
    }

    fn set_volume(&mut self, v: f32) {
        self.audio_ctl.set_volume((v * 100.0).round() / 100.0);
        self.audio_prefs_dirty = Some(Instant::now());
    }

    fn toggle_mute(&mut self) {
        self.audio_ctl.set_muted(!self.audio_ctl.muted());
        self.audio_prefs_dirty = Some(Instant::now());
    }

    /// Volume and mute for this connection: the server's own if its profile
    /// has them, else the app's.
    fn apply_profile_audio(&mut self, p: &Profile) {
        self.audio_ctl.set_volume(p.volume.unwrap_or(self.cfg.volume));
        self.audio_ctl.set_muted(p.muted.unwrap_or(self.cfg.muted));
    }

    /// Persist volume/mute: into the connected server's profile when it has
    /// its own volume, else app-wide.
    fn save_audio_prefs(&mut self) {
        if self.audio_prefs_dirty.take().is_none() {
            return;
        }
        let (volume, muted) = (self.audio_ctl.volume(), self.audio_ctl.muted());
        let own = self.current.as_ref().filter(|c| c.profile.volume.is_some()).map(|c| c.host_port());
        let set = move |cfg: &mut ClientConfig| match &own {
            Some(hp) => {
                if let Some(s) = cfg.servers.iter_mut().find(|s| s.host_port() == *hp) {
                    s.profile.volume = Some(volume);
                    s.profile.muted = Some(muted);
                }
            }
            None => {
                cfg.volume = volume;
                cfg.muted = muted;
            }
        };
        if let (_, Err(e)) = self.cfg.update(set) {
            tracing::warn!("could not save volume: {e:#}");
        }
        if let Some(c) = self.current.as_mut().filter(|c| c.profile.volume.is_some()) {
            c.profile.volume = Some(volume);
            c.profile.muted = Some(muted);
        }
    }

    /// Record, or stop recording: the stream being shown, into the folder
    /// snapshots go to (Preferences), else Videos/TapKVM.
    fn toggle_recording(&mut self) {
        if self.shared.lock().unwrap().recorder.is_some() {
            self.stop_recording();
            return;
        }
        if self.current.is_none() {
            self.notify("Connect to a box to record it".into());
            return;
        }
        let d = self.cfg.app.snapshot_dir.trim();
        let dir = if d.is_empty() { default_recording_dir() } else { PathBuf::from(d) };
        let sound = !self.box_silent();
        match Recorder::start(&dir, &crate::local_time::file_name(), concat!("tapkvm-client ", env!("CARGO_PKG_VERSION")), sound) {
            Ok(r) => {
                self.shared.lock().unwrap().recorder = Some(r);
                // The file starts with a full picture: do not wait for the next one.
                self.kvm_send(Control::RequestKeyframe);
                self.recording_since = Some(Instant::now());
                self.notify(format!("Recording into {}", dir.display()));
            }
            Err(e) => self.dialog = Some(dialogs::Dialog::Message { title: "Not recording".into(), text: format!("{e:#}") }),
        }
    }

    fn stop_recording(&mut self) {
        let r = self.shared.lock().unwrap().recorder.take();
        self.recording_since = None;
        let Some(r) = r else { return };
        match r.finish() {
            Ok(s) => {
                let files: Vec<_> = s.files.iter().map(|f| f.display().to_string()).collect();
                let quiet = if s.audio_packets == 0 { " (no sound came)" } else { "" };
                self.notify(format!("Recording saved: {}{quiet}", files.join(" and ")));
            }
            Err(e) => self.dialog = Some(dialogs::Dialog::Message { title: "Recording not saved".into(), text: format!("{e:#}") }),
        }
    }

    /// Where snapshots go: the folder from the preferences, else Pictures.
    fn snapshot_dir(&self) -> PathBuf {
        let d = self.cfg.app.snapshot_dir.trim();
        if d.is_empty() { default_snapshot_dir() } else { PathBuf::from(d) }
    }

    /// Save the current frame as a PNG (Pictures folder, else the working directory).
    fn snapshot(&mut self, ctx: &egui::Context) {
        let frame = self.shared.lock().unwrap().frame.as_ref().map(|f| (f.w, f.h, f.rgba.clone()));
        let Some((w, h, rgba)) = frame else {
            self.notify("No picture to save yet".into());
            return;
        };
        let tx = self.results_tx.clone();
        let ctx = ctx.clone();
        let dir = self.snapshot_dir();
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join(crate::local_time::file_name() + ".png");
            let r = crate::png::encode_rgba(w, h, &rgba).and_then(|png| {
                std::fs::write(&path, png).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
                Ok(path)
            });
            let _ = tx.send(AsyncResult::Snapshot(r));
            ctx.request_repaint();
        });
    }

    /// The automatic checks (D170): at start, after the first connection,
    /// every 24 hours. One at a time.
    fn auto_check(&mut self, ctx: &egui::Context) {
        let connected = self.current.is_some() && self.shared.lock().unwrap().connected;
        if let Some(t) = self.schedule.next(Instant::now(), connected) {
            self.start_check(t, ctx);
        }
        // Wake the window for the next one, also when nothing moves.
        ctx.request_repaint_after(self.schedule.wait(Instant::now()).max(Duration::from_secs(1)));
    }

    /// Ask the box and GitHub for a newer client, in the background. With a
    /// check running already, Help → Check for a newer version shows its answer.
    fn start_check(&mut self, t: crate::auto_update::Trigger, ctx: &egui::Context) {
        use crate::auto_update::{Answer, Trigger, look, sources};
        let repo = crate::github_update::repo_for(&self.cfg.app);
        let connected = self.current.is_some() && self.shared.lock().unwrap().connected;
        let src = sources(t, self.cfg.app.check_updates, connected, repo.is_some());
        if t == Trigger::Asked {
            self.update_asked = true;
        }
        if !self.schedule.begin(t, Instant::now()) {
            return;
        }
        if !src.any() {
            self.schedule.end();
            if std::mem::take(&mut self.update_asked) {
                self.dialog = Some(dialogs::Dialog::Message {
                    title: "Nothing to ask for a newer version".into(),
                    text: "Connect to a box, or turn on GitHub in Preferences → Updates.".into(),
                });
            }
            return;
        }
        let server = self.current.clone().filter(|_| src.on_box);
        let repo = repo.filter(|_| src.github);
        let tx = self.results_tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let exe = crate::update::program_path().unwrap_or_default();
            let github = repo.as_ref().map(|r| crate::github_update::check(r, &exe));
            let msg = match (look(github, server.as_ref().map(crate::update::check)).await, server) {
                (Answer::OnBox(r), Some(server)) => AsyncResult::Update(Box::new(server), r),
                (Answer::Github(r), _) => AsyncResult::Github(r),
                (Answer::OnBox(_), None) => unreachable!("no box was asked"),
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    /// How this copy is updated (D170), found once.
    fn install_kind(&mut self) -> crate::auto_update::InstallKind {
        *self.install_kind.get_or_insert_with(|| {
            let exe = crate::update::program_path().unwrap_or_default();
            crate::auto_update::install_kind_of(&exe, std::path::Path::new("/"))
        })
    }

    /// A check found an update: say so, or install it by itself (D170).
    fn offer_found(&mut self, offer: UpdateOffer, msg: String) {
        use crate::auto_update::{OnOffer, on_offer};
        let asked = std::mem::take(&mut self.update_asked);
        if matches!(offer, UpdateOffer::Box(..)) {
            // What a box offers never takes the place of the signed release: one
            // installed or downloaded, or one found.
            if self.update_ready.is_some() {
                if asked {
                    self.finish_asked();
                }
                return;
            }
            if matches!(self.update_offer, Some(UpdateOffer::Github(_))) {
                if asked {
                    self.install_wanted = Some(true);
                }
                return;
            }
        }
        let (version, from_box) = match &offer {
            UpdateOffer::Box(_, i) => (i.version.clone(), true),
            UpdateOffer::Github(o) => (o.version.clone(), false),
        };
        let kind = self.install_kind();
        let auto = self.cfg.app.install_updates && self.update_failed.as_deref() != Some(version.as_str());
        match on_offer(asked, auto, kind, from_box, &version, self.update_done.as_deref()) {
            OnOffer::Notify => {
                self.notify(msg.clone());
                self.update_notice = Some(msg);
                self.update_offer = Some(offer);
            }
            OnOffer::Install => {
                self.update_offer = Some(offer);
                self.install_wanted = Some(asked);
            }
            // Installed or downloaded already: the button finishes it.
            OnOffer::AlreadyDone if asked => self.finish_asked(),
            OnOffer::AlreadyDone => {}
        }
    }

    /// The end of an install: start the new version, or say what is left (D170).
    fn installed(&mut self, r: anyhow::Result<crate::update::Outcome>, asked: bool) {
        use crate::update::Outcome;
        match r {
            Ok(Outcome::UsePackageManager { manager, version }) => {
                let d = package_manager_dialog(manager, &version);
                if asked {
                    self.dialog = Some(d);
                } else if let dialogs::Dialog::Message { title, .. } = d {
                    self.update_notice = Some(format!("{title}: Help → Install update"));
                }
            }
            Ok(o @ (Outcome::Restart { .. } | Outcome::Package { .. })) => {
                let version = match &o {
                    Outcome::Restart { version } | Outcome::Package { version, .. } => version.clone(),
                    Outcome::UsePackageManager { .. } => unreachable!(),
                };
                self.update_done = Some(version);
                self.update_offer = None;
                self.update_ready = Some(o);
                if asked {
                    self.finish_asked();
                } else {
                    self.finish_ready(false);
                }
            }
            Err(e) if asked => {
                self.dialog = Some(dialogs::Dialog::Message { title: "Update not installed".into(), text: format!("{e:#}") })
            }
            Err(e) => {
                tracing::warn!("automatic update not installed: {e:#}");
                self.update_notice = Some(format!("Update not installed: {e:#}. Help → Install update tries again."));
            }
        }
    }

    /// The window does nothing the user could lose: no stream, and not [`Self::in_use`].
    fn idle(&self) -> bool {
        matches!(self.screen, Screen::Servers) && self.current.is_none() && !self.in_use()
    }

    /// The person controls the source, or takes control now, or records.
    fn controls_or_records(&self) -> bool {
        let s = self.shared.lock().unwrap();
        self.take_when_secure || s.kvm.as_ref().is_some_and(|k| k.you) || s.recorder.is_some()
    }

    /// The person does something that a restart would end: control, a recording, a dialog,
    /// a message, a sign-in, something typed, an admin page that the browser uses.
    fn in_use(&self) -> bool {
        if self.controls_or_records() {
            return true;
        }
        let s = self.shared.lock().unwrap();
        s.record_error.is_some()
            || !matches!(self.screen, Screen::Servers | Screen::Player)
            // The dialog about an update holds nothing that a restart could lose.
            || self.dialog.as_ref().is_some_and(|d| !matches!(d, dialogs::Dialog::Update))
            // A message not read yet (the settings file could not be read).
            || self.error.is_some()
            || self.busy
            || self.pending_connect.is_some()
            || self.admin_page.is_some()
            || self.page_opening
            || !self.address.is_empty()
            || !self.password.is_empty()
    }

    /// An installed update starts without a click when nobody uses the window (D198).
    fn restart_by_itself(&mut self, ctx: &egui::Context) {
        use crate::auto_update::{RESTART_NOTICE, Relaunch, Use, relaunch};
        let version = match &self.update_ready {
            Some(crate::update::Outcome::Restart { version }) if self.cfg.app.install_updates => version.clone(),
            _ => return,
        };
        let now = Instant::now();
        let when = relaunch(Use {
            blocked: self.in_use(),
            display: self.is_display(),
            untouched: now.saturating_duration_since(self.last_touch),
            notice: self.restart_at.map(|t| t.saturating_duration_since(now)),
        });
        match when {
            Relaunch::Now => self.relaunch_wanted = true,
            Relaunch::Notice => {
                let text = format!("Version {version} is installed. The client starts again in {} seconds.", RESTART_NOTICE.as_secs());
                self.toast = Some((text, now + RESTART_NOTICE));
                self.restart_at = Some(now + RESTART_NOTICE);
                ctx.request_repaint_after(RESTART_NOTICE);
            }
            Relaunch::In(d) => ctx.request_repaint_after(d),
            Relaunch::Blocked => self.restart_at = None,
        }
    }

    /// What the person asked for is ready, perhaps an hour after the click. Control or a
    /// recording that began meanwhile is not ended: the notice has Restart now.
    fn finish_asked(&mut self) {
        let restarts = matches!(self.update_ready, Some(crate::update::Outcome::Restart { .. }));
        self.finish_ready(!(restarts && self.controls_or_records()));
    }

    /// The last step of an update installed or downloaded: restart, or show
    /// what is left.
    fn finish_ready(&mut self, asked: bool) {
        use crate::auto_update::{AfterInstall, after_install};
        use crate::update::Outcome;
        let Some(ready) = &self.update_ready else { return };
        let replaced = matches!(ready, Outcome::Restart { .. });
        match (after_install(replaced, asked, self.idle()), ready) {
            (AfterInstall::Relaunch, _) => self.relaunch_wanted = true,
            (AfterInstall::RestartNotice, Outcome::Restart { version }) => {
                let mut msg = format!("Version {version} is installed. It runs from the next start.");
                if self.cfg.app.install_updates {
                    msg += " The client starts again by itself when nobody uses it.";
                }
                self.notify(msg.clone());
                self.update_notice = Some(msg);
            }
            (AfterInstall::StepDialog, o) => self.dialog = Some(step_dialog(o)),
            (AfterInstall::StepNotice, Outcome::Package { version, .. }) => {
                let msg = format!("Version {version} is downloaded: Help → Install update shows the last step.");
                self.notify(msg.clone());
                self.update_notice = Some(msg);
            }
            _ => {}
        }
    }

    /// Help → Install update: finish an update ready, else install the release
    /// found on GitHub, else ask about the program of a box, else check for one.
    fn install_update(&mut self, ctx: &egui::Context) {
        if self.update_ready.is_some() {
            self.finish_ready(true);
            if std::mem::take(&mut self.relaunch_wanted) {
                self.restart(ctx);
            }
            return;
        }
        if self.update_offer.is_none() {
            self.start_check(crate::auto_update::Trigger::Asked, ctx);
            return;
        }
        match self.update_offer.clone() {
            Some(UpdateOffer::Box(server, info)) => {
                self.dialog = Some(match self.install_kind() {
                    crate::auto_update::InstallKind::Package(m) => package_manager_dialog(m, &info.version),
                    crate::auto_update::InstallKind::DiskImage => package_manager_dialog("disk-image", &info.version),
                    _ => question_for_box(*server, info),
                });
            }
            Some(o) => self.start_install(o, true, ctx),
            None => {}
        }
    }

    /// Install `offer`, in the background. One from a box comes only from the button
    /// of [`question_for_box`].
    fn start_install(&mut self, offer: UpdateOffer, asked: bool, ctx: &egui::Context) {
        if std::mem::replace(&mut self.installing, true) {
            return;
        }
        self.install_asked = asked;
        if asked {
            self.notify("Installing the update…".into());
        }
        let tx = self.results_tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let work = async |exe: std::path::PathBuf| {
                let done = match &offer {
                    UpdateOffer::Box(server, info) => crate::update::install_from_box(server, info, &exe, std::path::Path::new("/")).await,
                    UpdateOffer::Github(o) => crate::update::install_from_github(o, &exe).await,
                }?;
                if matches!(done, crate::update::Outcome::Restart { .. }) {
                    tokio::task::spawn_blocking(move || crate::update::check_new(&exe)).await??;
                }
                Ok(done)
            };
            let r = crate::update::one_window(offer.version(), work).await;
            let _ = tx.send(AsyncResult::Installed(r));
            ctx.request_repaint();
        });
    }

    /// The update steps a frame asks for (they need the window's context).
    fn take_update_steps(&mut self, ctx: &egui::Context) {
        // Only GitHub's signed release is installed without the question.
        if let (Some(asked), Some(o @ UpdateOffer::Github(_))) = (self.install_wanted.take(), self.update_offer.clone()) {
            self.start_install(o, asked, ctx);
        }
        self.restart_by_itself(ctx);
        if std::mem::take(&mut self.relaunch_wanted) {
            self.restart(ctx);
        }
    }

    /// Preferences → Full screen at login, in the background (the system's
    /// own tools run).
    fn set_kiosk(&mut self, on: bool, server: Option<String>, ctx: &egui::Context) {
        let tx = self.results_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = crate::kiosk::set_at_login(on, server.as_deref()).map(|()| match (on, server) {
                (true, Some(s)) => format!("Full screen at login: on, playing {s}"),
                (true, None) => "Full screen at login: on".to_string(),
                (false, _) => "Full screen at login: off".to_string(),
            });
            let _ = tx.send(AsyncResult::Kiosk(r));
            ctx.request_repaint();
        });
    }

    /// What opens this window again: the same box, or the list, in a window like this one.
    fn handover(&self, ctx: &egui::Context) -> Handover {
        let (scale, v) = (ctx.zoom_factor(), ctx.input(|i| i.viewport().clone()));
        let at = |x: f32, y: f32| Some([x * scale, y * scale]);
        let resume = Resume {
            size: v.inner_rect.filter(|_| !self.fullscreen).and_then(|r| at(r.width(), r.height())),
            pos: v.outer_rect.filter(|_| !self.fullscreen).and_then(|r| at(r.min.x, r.min.y)),
            maximized: v.maximized.unwrap_or(false),
            fullscreen: self.fullscreen,
            playing: self.current.is_some(),
        };
        Handover { server: self.current.as_ref().map(ServerEntry::host_port), resume }
    }

    /// Start this program again (the new version after an update) and close
    /// this window. The stream is closed first, which gives back keyboard and
    /// mouse control, as Quit does. From the path recorded at start (audit
    /// B1): after an update, the running file is the `.old` one.
    /// Where a service keeps this program running, it only ends: the service
    /// would stop a program started from here (D198). A file says what to open.
    fn restart(&mut self, ctx: &egui::Context) {
        let handover = self.handover(ctx);
        self.stop_player();
        // The tests start nothing and leave no mark.
        if !cfg!(test)
            && let Some(v) = &self.update_done
        {
            crate::update::mark_tried(&crate::update::tried_path(), v);
        }
        let started = if self.launch.kept {
            if let Err(e) = handover.leave(&Handover::path()) {
                tracing::warn!("the new version opens as the service starts it: {e:#}");
            }
            self.launch.restart.store(true, Ordering::Relaxed);
            Ok(())
        } else {
            crate::update::program_path()
                .and_then(|exe| if cfg!(test) { Ok(()) } else { launch(&exe, &handover.args(self.launch.display)) })
        };
        match started {
            Ok(()) => {
                self.relaunched = true;
                self.quit_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => {
                self.screen = Screen::Servers;
                // The version that runs now is the one to start next time.
                self.update_failed = self.update_done.take();
                self.update_ready = None;
                self.update_notice = None;
                let back = crate::update::program_path().is_ok_and(|exe| crate::update::go_back(&exe).is_ok());
                self.dialog = Some(dialogs::Dialog::Message {
                    title: "Could not restart".into(),
                    text: if back {
                        format!("The new version does not start, so the version from before stays. ({e})")
                    } else {
                        format!("Start TapKVM again yourself. ({e})")
                    },
                })
            }
        }
    }

    fn take_pending(&mut self, ctx: &egui::Context) {
        if let Some(e) = self.pending_connect.take() {
            self.start_player(e, ctx);
        }
    }
}

impl TapKvmApp {
    /// One frame of the whole window.
    fn draw(&mut self, ui: &mut egui::Ui) {
        self.pass_on_decoding();
        if std::mem::take(&mut self.shared.lock().unwrap().hardware_failed) {
            self.notify("The hardware video decoder failed. The app now decodes in software. View → Statistics shows the reason.".into());
        }
        if let Some(e) = self.shared.lock().unwrap().record_error.take() {
            self.recording_since = None;
            self.dialog = Some(dialogs::Dialog::Message { title: "Recording stopped".into(), text: e });
        }
        // The box's answer to a change of mouse type or quality (D125).
        let answer = self.shared.lock().unwrap().tune_msg.take();
        match answer {
            Some((true, m)) => self.notify(m),
            Some((false, m)) => self.dialog = Some(dialogs::Dialog::Message { title: "Not changed".into(), text: m }),
            None => {}
        }
        if std::mem::take(&mut self.shared.lock().unwrap().restart_off) {
            self.notify(tapkvm_reach::restart::CALLED_OFF.into());
        }
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.events.iter().any(by_a_person)) || self.held.iter().flatten().any(by_a_person) {
            self.last_touch = Instant::now();
        }
        self.poll_results();
        if let Some(link) = self.open_link.take() {
            ctx.open_url(egui::OpenUrl::new_tab(link));
        }
        self.take_pending(&ctx);
        self.auto_check(&ctx);
        self.take_update_steps(&ctx);
        // Closing the window while controlling a source: ask first (D124).
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit_confirmed {
            let in_control = self.shared.lock().unwrap().kvm.as_ref().is_some_and(|k| k.you);
            if in_control && self.cfg.app.confirm_close {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                let (title, text, ok) = chrome::QUIT_WHILE_CONTROLLING;
                self.dialog = Some(dialogs::Dialog::Confirm {
                    title: title.into(),
                    text: text.into(),
                    ok: ok.into(),
                    then: dialogs::Pending::Do(Action::Quit),
                });
            } else {
                self.stop_player();
            }
        }
        self.keep_learned_tunnel();
        self.keep_new_addresses();
        if matches!(self.screen, Screen::Player) {
            let change = self.shared.lock().unwrap().cert_change.take();
            if let (Some((_, presented, tunnel)), Some(server)) = (change, self.current.clone()) {
                self.stop_player();
                self.fullscreen = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                self.screen = Screen::CertChanged { server: server.into(), presented, tunnel, sign_in: None };
            } else {
                self.player_ui(ui, &ctx);
                self.dialogs_ui(&ctx);
                return;
            }
        }
        self.release_pointer(&ctx);
        self.shortcuts_input(&ctx, false);
        self.messages_as_dialogs();
        let v = self.view();
        egui::Panel::top("menu").show(ui, |ui| {
            look::bar(ui);
            self.menu_bar(ui, &ctx, &v);
        });
        if self.cfg.app.show_status_bar {
            egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui, &v));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(4.0);
            match std::mem::replace(&mut self.screen, Screen::Servers) {
                Screen::Servers => self.servers_ui(ui, &ctx),
                Screen::Player => {}
                // A question or a sign-in: one card in the middle.
                screen => {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.add_space(24.0);
                        look::page(ui, look::FORM, |ui| {
                            look::card(ui, |ui| {
                                ui.add_space(4.0);
                                match screen {
                                    Screen::Trust { address, info } => self.trust_ui(ui, address, info),
                                    Screen::Login { address, info, fingerprint } => self.login_ui(ui, &ctx, address, info, fingerprint),
                                    Screen::CertChanged { server, presented, tunnel, sign_in } => {
                                        self.cert_changed_ui(ui, &ctx, *server, presented, tunnel, sign_in)
                                    }
                                    Screen::Servers | Screen::Player => {}
                                }
                                ui.add_space(4.0);
                            });
                        });
                    });
                }
            }
            if self.dialog.is_none() {
                self.toast_ui(ui.painter(), ui.max_rect());
            } else if let Some((_, until)) = &mut self.toast {
                // The dialog covers it: its time starts when the dialog closes.
                *until = Instant::now() + TOAST;
            }
        });
        self.dialogs_ui(&ctx);
    }

    /// Away from the picture, an error or an update to tell about is a dialog, one at a time.
    /// An update is told once, and never while the person types or waits for something.
    fn messages_as_dialogs(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        if let Some(e) = self.error.take() {
            let (title, text) = dialogs::error_words(&e, matches!(self.screen, Screen::Login { .. }));
            self.dialog = Some(dialogs::Dialog::Message { title: title.into(), text });
        } else if self.update_notice.is_some() && self.update_notice != self.notice_shown && self.idle() {
            self.notice_shown = self.update_notice.clone();
            self.dialog = Some(dialogs::Dialog::Update);
            // The dialog says it: not the short message too.
            self.toast.take_if(|(t, _)| Some(&*t) == self.update_notice.as_ref());
        }
    }

    /// The short message at the bottom left, for a few seconds.
    fn toast_ui(&mut self, p: &egui::Painter, room: egui::Rect) {
        if self.toast.as_ref().is_some_and(|(_, until)| Instant::now() >= *until) {
            self.toast = None;
        }
        if let Some((t, until)) = &self.toast {
            boxed_text(p, room, egui::Align2::LEFT_BOTTOM, t.clone(), egui::FontId::proportional(15.0));
            p.ctx().request_repaint_after(until.saturating_duration_since(Instant::now()));
        }
    }

    /// Before each frame. While the window holds the pointer, the mouse is that of the source (D237).
    /// The hidden pointer stays where it was, often on "Release control": without this, a click
    /// for the source is a click on that button too.
    fn hold_input(&mut self, input: &mut egui::RawInput) {
        self.held = None;
        if !self.grabbed || self.dialog.is_some() || !matches!(self.screen, Screen::Player) {
            return;
        }
        // A finger is not the hidden pointer: it can reach the buttons of the window.
        if self.kvm_in.touch.active() || input.events.iter().any(|e| matches!(e, egui::Event::Touch { .. })) {
            return;
        }
        self.held = Some(input.events.clone());
        // A button can be down since before the hold: its release passes.
        input.events.retain(|e| {
            !matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerButton { pressed: true, .. } | egui::Event::MouseWheel { .. })
        });
        if std::mem::take(&mut self.pointer_gone) {
            input.events.push(egui::Event::PointerGone);
        }
    }

    /// Give the pointer back to the desktop (relative mouse capture ended).
    fn release_pointer(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.grabbed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::None));
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(true));
        }
    }

    fn trust_ui(&mut self, ui: &mut egui::Ui, address: String, info: net::ServerInfo) {
        ui.label(egui::RichText::new("⚠ Self-signed certificate").heading().color(ui.visuals().warn_fg_color));
        let v = if info.version.is_empty() { String::new() } else { format!(" (v{})", info.version) };
        ui.label(format!("Server \"{}\"{v} at {address}", info.name));
        ui.add_space(4.0);
        ui.label("TapKVM boxes use their own (self-signed) certificate, so it can't be checked automatically. Its fingerprint is:");
        ui.monospace(tls::pretty(&info.fingerprint));
        ui.weak("Accept only if it matches the fingerprint on the server's dashboard or in /root/tapkvm-admin-credentials.txt. It is remembered, and you will be warned if it ever changes.");
        let mut next = Screen::Trust { address: address.clone(), info: info.clone() };
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.add(look::primary("Accept")).clicked() {
                next = Screen::Login { address: address.clone(), info: info.clone(), fingerprint: info.fingerprint.clone() };
            }
            if ui.button("Reject").clicked() {
                self.forget_secrets();
                next = Screen::Servers;
            }
        });
        self.screen = next;
    }

    /// The pinned certificate changed (D41): warn, then accept (re-pin + reconnect) or reject.
    fn cert_changed_ui(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        server: ServerEntry,
        presented: String,
        tunnel: bool,
        sign_in: Option<net::ServerInfo>,
    ) {
        ui.label(egui::RichText::new("⚠ The server's certificate has changed").heading().color(ui.visuals().error_fg_color));
        ui.label(format!("Server \"{}\" at {}", server.name, server.address));
        // Each on lines of its own, which wrap: all of it must be in view to compare it.
        for (what, fingerprint) in [("Accepted before:", &server.fingerprint), ("Presented now:", &presented)] {
            ui.add_space(4.0);
            ui.label(what);
            ui.monospace(tls::pretty(fingerprint));
        }
        ui.add_space(4.0);
        // Also the certificate of another entry. Through the tunnel it is the wrong box: one
        // tunnel token on two boxes. On the private address it can be right: one box saved two
        // times, or one certificate that an admin installed on two boxes.
        let fp = tls::normalize_fp(&presented);
        let other = |s: &&ServerEntry| s.host_port() != server.host_port() && tls::normalize_fp(&s.fingerprint) == fp;
        let other = self.cfg.servers.iter().find(other).map(|s| s.name.clone()).filter(|_| !fp.is_empty());
        let wrong_box = tunnel && other.is_some();
        if let Some(name) = &other {
            ui.label(if wrong_box {
                format!(
                    "This is the certificate of your saved box \"{name}\". The tunnel of \"{}\" leads to the wrong box. Your sign-in was not sent.",
                    server.name
                )
            } else {
                format!(
                    "This is also the certificate of your saved box \"{name}\". Accept it only if \"{0}\" and \"{name}\" are the same box, or if an admin installed one certificate on both boxes. Otherwise the address of \"{0}\" can lead to the wrong box. Your sign-in was not sent.",
                    server.name
                )
            });
        }
        if wrong_box {
            ui.weak("Each box needs its own tunnel and its own tunnel token. If both entries are for the same box, connect to this one on the network of the box and accept the certificate there.");
        } else {
            ui.weak("This is expected after the server was reinstalled, restored with a new certificate, or when the admin installed their own certificate. Otherwise someone may be intercepting the connection. Accept only if the new fingerprint matches the server's dashboard.");
        }
        let mut next =
            Screen::CertChanged { server: server.clone().into(), presented: presented.clone(), tunnel, sign_in: sign_in.clone() };
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if !wrong_box && ui.button("Accept new certificate").clicked() {
                let mut s = server.clone();
                s.fingerprint = presented.clone();
                let (address, fp) = (s.address.clone(), presented.clone());
                self.change_cfg(move |c| c.accept_certificate(&address, &fp));
                next = match &sign_in {
                    // Signing in again: the sign-in, pinned to the accepted certificate.
                    Some(info) => Screen::Login { address: s.address.clone(), info: info.clone(), fingerprint: presented.clone() },
                    None => {
                        self.start_player(s, ctx);
                        Screen::Player
                    }
                };
            }
            if ui.button("Reject").clicked() {
                self.forget_secrets();
                next = Screen::Servers;
            }
        });
        self.screen = next;
    }

    fn login_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, address: String, info: net::ServerInfo, fingerprint: String) {
        ui.heading(format!("Sign in to \"{}\"", info.name));
        ui.weak(&address);
        ui.checkbox(&mut self.use_pairing, "Use a 6-digit pairing code from the admin page");
        let mut enter = false;
        let entered = |ui: &egui::Ui, r: egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        egui::Grid::new("login").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            if self.use_pairing {
                ui.label("Pairing code");
                let r = ui.text_edit_singleline(&mut self.pair_code);
                enter |= entered(ui, r);
                ui.end_row();
            } else {
                ui.label("Username");
                ui.text_edit_singleline(&mut self.username);
                ui.end_row();
                ui.label("Password");
                let r = ui.add(egui::TextEdit::singleline(&mut self.password).password(true));
                enter |= entered(ui, r);
                ui.end_row();
                ui.label("Authenticator code");
                let r = ui.add(egui::TextEdit::singleline(&mut self.totp).hint_text("only if enabled"));
                enter |= entered(ui, r);
                ui.end_row();
            }
            ui.label("This device");
            let mut dn = self.device.clone().unwrap_or_else(|| self.cfg.device_name());
            if ui.text_edit_singleline(&mut dn).changed() {
                self.device = Some(dn);
            }
            ui.end_row();
        });
        let mut next = Screen::Login { address: address.clone(), info: info.clone(), fingerprint: fingerprint.clone() };
        ui.horizontal(|ui| {
            let clicked = ui.add_enabled(!self.busy, look::primary("Sign in")).clicked();
            if clicked || (enter && !self.busy) {
                self.sign_in(address.clone(), info.clone(), fingerprint.clone(), ctx);
            }
            if ui.button("Back").clicked() {
                self.forget_secrets();
                self.drop_login();
                self.device = None;
                next = Screen::Servers;
            }
            if self.busy {
                ui.spinner();
            }
        });
        self.screen = next;
    }

    fn player_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let v = self.view();
        let kvm = v.kvm.clone();
        let profile = self.profile();
        self.tell_display();
        if kvm.you != self.kvm_was_you {
            self.kvm_in.reset();
            self.kvm_was_you = kvm.you;
            self.pointer_free = false;
            self.kvm_taken_in_fullscreen = kvm.you && self.fullscreen;
            if kvm.you {
                self.notify(if kvm.mode == "relative" {
                    format!(
                        "Remote control on. The box presents a relative mouse, so this window holds the pointer. {} frees it for the menus. {} gives control back.",
                        actions::keys(&Action::FreePointer),
                        actions::keys(&Action::ReleaseControl)
                    )
                } else {
                    format!("Remote control on: mouse and keyboard go to the source. {} releases.", actions::keys(&Action::ReleaseControl))
                });
            }
        }
        // The profile can take control as soon as it is possible, once per
        // connection; a reconnect is a new connection (the box gave control up).
        let joins = self.shared.lock().unwrap().joins;
        if joins > self.auto_joins {
            self.auto_joins = joins;
            self.auto_took = false;
        }
        if (profile.take_control_on_connect || self.take_when_secure)
            && !self.auto_took
            && v.connected
            && kvm.available
            && !kvm.you
            && kvm.controller.is_none()
        {
            self.auto_took = true;
            self.take_when_secure = false;
            self.kvm_send(Control::KvmTake);
        }
        // While in control every key goes to the source, so the client's own
        // shortcuts are off (and nothing in this window keeps keyboard focus).
        if kvm.you
            && self.dialog.is_none()
            && let Some(id) = ctx.memory(|m| m.focused())
        {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
        self.shortcuts_input(ctx, kvm.you);
        if self.audio_prefs_dirty.is_some_and(|t| t.elapsed() > Duration::from_secs(1)) && !ctx.input(|i| i.pointer.any_down()) {
            self.save_audio_prefs();
        }
        // Upload the newest decoded frame (the last one stays on screen otherwise).
        {
            let s = self.shared.lock().unwrap();
            if let Some(fr) = &s.frame
                && (fr.seq != self.shown_seq || self.texture.is_none())
            {
                // The decoder writes opaque pixels: no conversion of the alpha.
                let img = egui::ColorImage::from_rgba_premultiplied([fr.w, fr.h], &fr.rgba);
                let how = if profile.smooth { egui::TextureOptions::LINEAR } else { egui::TextureOptions::NEAREST };
                match &mut self.texture {
                    Some(t) => t.set(img, how),
                    None => self.texture = Some(ctx.load_texture("video", img, how)),
                }
                self.shown_seq = fr.seq;
            }
        }
        let hint = self.shared.lock().unwrap().hint.clone();
        let (conn, connected, fatal, input, audio, video, viewers, fps, mbps) = {
            let s = self.shared.lock().unwrap();
            (s.connection.clone(), s.connected, s.fatal.clone(), s.input, s.audio, s.video.clone(), s.viewers, s.fps, s.mbps)
        };
        let stats_text = self.show_stats.then(|| {
            let s = self.shared.lock().unwrap();
            let mut t = String::new();
            if let Some(v) = &video {
                t += &format!("stream   {}×{} @ {} fps, {} kbit/s target\n", v.width, v.height, v.fps, v.bitrate_kbps);
            }
            // What shows now: the box can move this viewer to a smaller stream.
            if let Some(f) = &s.frame {
                t += &format!("picture  {}×{}\n", f.w, f.h);
            }
            t += &format!("received {fps:.1} fps · {mbps:.2} Mbit/s\n");
            if let Some(d) = &s.decoder {
                t += &format!("decoder  {}\n", d.label);
                if let Some(why) = &d.why {
                    t += &format!("         no hardware decoding: {why}\n");
                }
            }
            t += &format!("decode   {} errors · {} skipped\n", s.decode_errors, s.skipped);
            t += &format!(
                "audio    {} ms queued (aims for {} ms, {} dropouts) · {}\n",
                s.audio_stats.buffer_ms,
                s.audio_stats.target_ms,
                s.audio_stats.underruns,
                match (self.audio_ctl.muted(), self.audio_ctl.volume()) {
                    (true, _) => "muted".to_string(),
                    (false, v) => format!("volume {:.0}%", v * 100.0),
                }
            );
            t += &match s.audio_stats.offset_ms {
                Some(o) => {
                    format!(
                        "A/V      {o:+} ms (audio {}) · {} corrections\n",
                        if o >= 0 { "early" } else { "late" },
                        s.audio_stats.corrections
                    )
                }
                None => format!("A/V      not syncing · {} corrections\n", s.audio_stats.corrections),
            };
            t += &format!("link     {}\n", encryption_words(s.conn.encrypted));
            t += &format!("viewers  {viewers}");
            t
        });
        // The menu, the toolbar and, in fullscreen, the status line: one bar,
        // never two. In fullscreen the toolbar always shows (even if hidden in
        // the View menu), with Exit full screen and Quit (D142: a bar that hid
        // itself left people without a way out).
        egui::Panel::top("menu").show(ui, |ui| {
            look::bar(ui);
            self.menu_bar(ui, ctx, &v);
            if self.cfg.app.show_toolbar || self.fullscreen {
                ui.add(egui::Separator::default().spacing(1.0));
                self.toolbar(ui, ctx, &v);
            }
            if self.fullscreen {
                ui.add(egui::Separator::default().spacing(1.0));
                self.status_bar(ui, &v);
            }
            ui.add_space(1.0);
        });
        if !self.fullscreen && self.cfg.app.show_status_bar {
            egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui, &v));
        }
        self.restart_card(ui);
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::BLACK)).show(ui, |ui| {
            let avail = ui.available_rect_before_wrap();
            let resp = ui.allocate_rect(avail, if kvm.you { egui::Sense::click_and_drag() } else { egui::Sense::click() });
            // Where the picture goes (the profile's size setting).
            let mut pic = avail;
            let mut source_w = 0.0;
            if let Some(t) = &self.texture {
                let [w, h] = t.resolution();
                // In pixels of this picture. The box knows which stream it sends to this viewer, and
                // makes pixels of the main stream of a movement (`Control::KvmMove`).
                source_w = w as f32;
                let (pw, ph) = profile.scaling.size(w as f32, h as f32, avail.width(), avail.height(), ctx.pixels_per_point());
                pic = egui::Rect::from_center_size(avail.center(), egui::vec2(pw, ph));
            }
            // Keyboard and mouse for the source. With a relative mouse the
            // window holds the pointer and sends movement, like a real mouse.
            let relative = kvm.you && kvm.mode == "relative";
            // A click on the picture holds the pointer again. This click is not for the source.
            let free = self.pointer_free;
            if free && resp.clicked() {
                self.pointer_free = false;
            }
            let capture =
                relative && !self.pointer_free && connected && fatal.is_none() && self.dialog.is_none() && ctx.input(|i| i.focused);
            if capture != self.grabbed {
                if capture {
                    // Not every system can lock the pointer in place; keeping it inside the window always works.
                    ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::Confined));
                    ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::Locked));
                    ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(false));
                    self.grabbed = true;
                    self.pointer_gone = true;
                } else {
                    self.release_pointer(ctx);
                }
            }
            // A dialog takes the input (one can open by itself): let go of
            // what is held first, or it stays down on the source.
            if kvm.you && self.dialog.is_some() {
                for m in self.kvm_in.all_up() {
                    self.kvm_send(m);
                }
            }
            if kvm.you && self.dialog.is_none() {
                self.kvm_in.opts.relative = relative;
                self.kvm_in.opts.source_px_per_point = if pic.width() > 0.0 && source_w > 0.0 { source_w / pic.width() } else { 1.0 };
                let mut events = ctx.input(|i| i.events.clone());
                if let Some(mut held) = self.held.take() {
                    // Without the keys that a shortcut of the client took.
                    held.retain(|e| !matches!(e, egui::Event::Key { .. }) || events.contains(e));
                    events = held;
                }
                let hovered = (resp.hovered() || resp.dragged() || self.grabbed) && !(relative && free);
                let on_picture = (resp.hovered() || resp.dragged()) && !(relative && free);
                let mut said = self.kvm_in.touches(&mut events, pic, on_picture, ctx.input(|i| i.time));
                said.extend(self.kvm_in.frame(&events, pic, hovered));
                for m in said {
                    self.kvm_send(m);
                }
                if self.kvm_in.touch.waits() {
                    ctx.request_repaint_after(Duration::from_millis(50)); // a long press gives no event
                }
                if self.kvm_in.type_next_paste {
                    ctx.request_repaint(); // the wait is counted in frames
                }
                if std::mem::take(&mut self.kvm_in.no_text) {
                    self.notify("The clipboard has no text".into());
                }
                if self.grabbed {
                    // Always: any other icon makes the system show the pointer again.
                    ctx.set_cursor_icon(egui::CursorIcon::None);
                } else if resp.hovered() {
                    ctx.set_cursor_icon(match profile.cursor {
                        _ if self.pointer_free => egui::CursorIcon::Default,
                        LocalCursor::Crosshair => egui::CursorIcon::Crosshair,
                        LocalCursor::Arrow => egui::CursorIcon::Default,
                        LocalCursor::Hidden => egui::CursorIcon::None,
                    });
                }
            } else if resp.double_clicked() {
                self.set_fullscreen(!self.fullscreen, ctx);
            }
            if let Some(t) = &self.texture {
                ui.painter().with_clip_rect(avail).image(
                    t.id(),
                    pic,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            // Status overlay (the last frame stays visible underneath).
            let msg = if let Some(f) = &fatal {
                Some(format!("{f}\n\nClick to go back to the server list"))
            } else if !connected {
                Some(if conn.is_empty() { "connecting…".into() } else { conn.clone() })
            } else {
                match input {
                    Some(InputState::Unstable) => Some("Buffering…".into()),
                    Some(InputState::Lost) => Some(match &hint {
                        Some(h) => format!("No picture\n\n{h}"),
                        None => "No HDMI signal: waiting for the source".into(),
                    }),
                    Some(InputState::Starting) | None => Some("Starting stream…".into()),
                    Some(InputState::Locked) => None,
                }
            };
            let overlay = msg.is_some();
            if let Some(m) = msg {
                let p = ui.painter();
                p.rect_filled(avail, 0.0, egui::Color32::from_black_alpha(110));
                centred_text(p, avail, m, 22.0);
            }
            // D95: the input is locked but the server says the picture is flat
            // (all black): say so over the picture, like the admin page.
            if connected
                && !overlay
                && let Some(h) = hint.as_deref()
            {
                let p = ui.painter();
                // As high as its text needs, up to half of the picture.
                let text = wrapped(p, h.to_string(), egui::FontId::proportional(15.0), text_room(avail), egui::Align::Center);
                let high = (text.size().y + 24.0).max(48.0).min((avail.height() / 2.0).max(0.0));
                let band = egui::Rect::from_min_max(egui::pos2(avail.left(), avail.bottom() - high), avail.max);
                p.rect_filled(band, 0.0, egui::Color32::from_black_alpha(170));
                // A text that is still too long loses its end, not its start.
                let top = (band.center().y - text.size().y / 2.0).max(band.top());
                p.with_clip_rect(band).galley(egui::pos2(band.center().x, top), text, egui::Color32::WHITE);
            }
            // With the status bar hidden, say over the picture what it would. Not in
            // full screen: the status line is at the top there (D142).
            if !self.fullscreen && !self.cfg.app.show_status_bar {
                let note = if connected && matches!(audio, Some(AudioState::Unavailable)) {
                    Some("No audio")
                } else if self.audio_ctl.muted() {
                    Some("🔇 Muted")
                } else {
                    None
                };
                if let Some(n) = note {
                    ui.painter().text(
                        avail.left_top() + egui::vec2(12.0, 12.0),
                        egui::Align2::LEFT_TOP,
                        n,
                        egui::FontId::proportional(14.0),
                        egui::Color32::from_white_alpha(200),
                    );
                }
            }
            if let Some(t) = stats_text {
                boxed_text(ui.painter(), avail, egui::Align2::RIGHT_TOP, t, egui::FontId::monospace(13.0));
            }
            self.toast_ui(ui.painter(), avail);
            if fatal.is_some() && resp.clicked() {
                self.release_pointer(ctx);
                self.set_fullscreen(false, ctx);
                self.stop_player();
                self.screen = Screen::Servers;
                self.error = fatal.clone();
            }
        });
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

/// How the link to the box is protected, in words.
impl TapKvmApp {
    /// Save where a box is now (D192): the addresses it reported, and its new address when it
    /// was found at another one. A dialog names its box by address, so that one waits for it.
    fn keep_new_addresses(&mut self) {
        let learned = self.shared.lock().unwrap().also_learned.take();
        let mut changed = false;
        let mut found = None;
        if let (Some(also), Some(cur)) = (learned, self.current.as_mut()) {
            changed = self.cfg.set_also(&cur.host_port(), &also);
            cur.also = also.clone();
            found = Some((cur.host_port(), also));
        }
        let mut moves = vec![];
        if self.dialog.is_none() {
            let moved = |s: &ServerEntry| Some((s.host_port(), tapkvm_reach::route::moved(&s.host_port(), &s.fingerprint)?));
            for (old, new) in self.cfg.servers.iter().filter_map(moved).collect::<Vec<_>>() {
                if !self.cfg.relocate(&old, &new) {
                    continue;
                }
                changed = true;
                if let Some(cur) = self.current.as_mut().filter(|c| c.host_port() == old) {
                    cur.was.insert(0, old.clone());
                    cur.address = new.clone();
                }
                moves.push((old, new));
            }
        }
        if changed {
            self.change_cfg(move |c| {
                if let Some((at, also)) = &found {
                    c.set_also(at, also);
                }
                moves.iter().for_each(|(old, new)| _ = c.relocate(old, new));
            });
        }
    }

    /// A tunnel hostname the box reported while connected is saved with the box (D159).
    fn keep_learned_tunnel(&mut self) {
        let learned = self.shared.lock().unwrap().tunnel_learned.take();
        if let (Some(t), Some(cur)) = (learned, self.current.as_mut()) {
            cur.tunnel = t.clone();
            let hp = cur.host_port();
            if self.cfg.set_tunnel(&hp, t.clone()) {
                self.change_cfg(move |c| c.set_tunnel(&hp, t.clone()));
            }
        }
    }
}

fn encryption_words(encrypted: Option<bool>) -> &'static str {
    match encrypted {
        Some(true) => "Encrypted (TLS, certificate pinned)",
        Some(false) => "Unencrypted video on the local network (picture and sound only)",
        None => "not connected",
    }
}

/// The mouse the box presents to the source, in words.
fn mouse_words(mode: &str) -> &'static str {
    match mode {
        "relative" => "relative mouse",
        "absolute" => "absolute mouse",
        _ => "mouse type unknown",
    }
}

/// The Pictures folder (else the home or working folder).
/// Videos/TapKVM, else the home folder.
fn default_recording_dir() -> PathBuf {
    dirs::video_dir()
        .map(|d| d.join("TapKVM"))
        .or_else(dirs::home_dir)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| ".".into())
}

fn default_snapshot_dir() -> PathBuf {
    dirs::picture_dir()
        .filter(|d| d.is_dir())
        .or_else(dirs::home_dir)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| ".".into())
}

/// The most room for a text over the picture: not the whole width of a wide window.
fn text_room(room: egui::Rect) -> egui::Vec2 {
    egui::vec2((room.width() - 48.0).clamp(40.0, 760.0), (room.height() - 48.0).max(20.0))
}

/// `text` in at most `room`: it wraps, also inside a long word. A text that is too high gets
/// smaller, and at the smallest size its end is left out.
fn wrapped(p: &egui::Painter, text: String, font: egui::FontId, room: egui::Vec2, align: egui::Align) -> std::sync::Arc<egui::Galley> {
    const SMALLEST: f32 = 12.0;
    let mut size = font.size;
    loop {
        let font = egui::FontId::new(size, font.family.clone());
        let row = p.fonts_mut(|f| f.row_height(&font));
        let mut job = egui::text::LayoutJob::simple(text.clone(), font, egui::Color32::WHITE, room.x);
        job.halign = align;
        if size <= SMALLEST {
            job.wrap.max_rows = ((room.y / row) as usize).max(1);
        }
        let galley = p.layout_job(job);
        if galley.size().y <= room.y || size <= SMALLEST {
            return galley;
        }
        size = (size * 0.8).max(SMALLEST);
    }
}

/// A message in the middle of `room`, across and down.
fn centred_text(p: &egui::Painter, room: egui::Rect, text: String, size: f32) {
    let galley = wrapped(p, text, egui::FontId::proportional(size), text_room(room), egui::Align::Center);
    p.galley(egui::pos2(room.center().x, room.center().y - galley.size().y / 2.0), galley, egui::Color32::WHITE);
}

/// Text on a translucent dark box, anchored at `pos`.
fn boxed_text(p: &egui::Painter, room: egui::Rect, anchor: egui::Align2, text: String, font: egui::FontId) {
    let galley = wrapped(p, text, font, text_room(room), egui::Align::Min);
    let pad = egui::vec2(8.0, 6.0);
    let rect = anchor.align_size_within_rect(galley.size() + pad * 2.0, room.shrink(12.0));
    p.rect_filled(rect, 4.0, egui::Color32::from_black_alpha(170));
    p.galley(rect.min + pad, galley, egui::Color32::WHITE);
}

/// The TapKVM logo for the window and task bar (the admin page's 192 px icon,
/// rendered from `logo.svg` by `cargo xtask icons`).
fn window_icon() -> Option<egui::IconData> {
    const PNG: &[u8] = include_bytes!("../../tapkvm-server/web/icon-192.png");
    let mut d = png::Decoder::new(std::io::Cursor::new(PNG));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => buf[..info.buffer_size()].chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        _ => return None,
    };
    Some(egui::IconData { rgba, width: info.width, height: info.height })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D134: the sound controls follow what the box sends.
    #[test]
    fn sound_controls_follow_the_box() {
        assert!(box_sends_sound(Some(AudioState::Active)));
        assert!(box_sends_sound(Some(AudioState::Paused)), "paused: comes back by itself");
        assert!(box_sends_sound(None), "not known yet");
        assert!(!box_sends_sound(Some(AudioState::Disabled)), "HDMI sound off on the box");
        assert!(!box_sends_sound(Some(AudioState::Unavailable)), "nothing connected");
    }

    /// The window gets the TapKVM logo, not the toolkit's default icon.
    #[test]
    fn the_window_icon_is_the_logo() {
        let i = window_icon().expect("icon-192.png decodes");
        assert_eq!((i.width, i.height), (192, 192));
        assert_eq!(i.rgba.len(), 192 * 192 * 4);
        let mid = ((96 * 192 + 4) * 4) as usize;
        assert_eq!(&i.rgba[mid..mid + 4], &[0x0b, 0x8b, 0xc4, 255], "brand blue at the left edge");
    }

    #[test]
    fn volume_gain() {
        let c = AudioControl::new(0.5, false);
        assert_eq!(c.gain(), 0.25);
        c.set_muted(true);
        assert_eq!(c.gain(), 0.0);
        c.set_muted(false);
        c.set_volume(7.0);
        assert_eq!(c.volume(), 1.0, "clamped");
        c.set_volume(-1.0);
        assert_eq!(c.gain(), 0.0);
    }
}

#[cfg(test)]
mod screenshot_tests {
    use super::encode_png;

    #[test]
    fn a_frame_becomes_a_png_that_decodes_to_the_same_pixels() {
        let (w, h) = (3usize, 2usize);
        let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 7) as u8).collect();
        let file = encode_png(w, h, &rgba).unwrap();
        assert_eq!(&file[..8], b"\x89PNG\r\n\x1a\n");
        let mut r = png::Decoder::new(std::io::Cursor::new(&file)).read_info().unwrap();
        let mut buf = vec![0; w * h * 4];
        let info = r.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (3, 2));
        assert_eq!(buf, rgba);
        assert!(encode_png(3, 2, &rgba[..5]).is_err() && encode_png(0, 2, &[]).is_err());
    }
}

/// The fonts the client brings along, for text and for symbols, so every computer draws the same
/// signs. Hack is the last one: it has → and ⋯, which the others lack.
fn bundled_fonts(ctx: &egui::Context) {
    let mut f = egui::FontDefinitions::default();
    f.families.entry(egui::FontFamily::Proportional).or_default().push("Hack".into());
    ctx.set_fonts(f);
}

/// The app's look (`look.rs`): light or dark and the size of its text and
/// buttons follow the preferences (D124).
fn apply_prefs(ctx: &egui::Context, prefs: &AppPrefs) {
    ctx.set_theme(match prefs.theme {
        crate::config::Theme::System => egui::ThemePreference::System,
        crate::config::Theme::Dark => egui::ThemePreference::Dark,
        crate::config::Theme::Light => egui::ThemePreference::Light,
    });
    ctx.set_zoom_factor(prefs.ui_scale.clamp(0.75, 2.0));
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        ctx.style_mut_of(theme, |s| look::style(s, theme == egui::Theme::Dark));
    }
}
