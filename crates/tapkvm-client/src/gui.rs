//! Desktop GUI (feature `gui`): egui window + software decoding.
//!
//! Threads:
//! * **tokio runtime** (background): networking (`net::run_stream`), sign-in, discovery.
//! * **router** task: splits stream events — video → decoder thread, audio →
//!   audio player, control/status → shared UI state.
//! * **video decoder** thread: openh264 → RGBA frame → `Shared::frame` → repaint.
//! * **audio**: pure-Rust Opus decoder → ring buffer → cpal output callback
//!   (volume/mute applied there from lock-free atomics, [`AudioControl`]).
//! * **UI** (main thread): eframe/egui.
//!
//! A/V sync (`avsync.rs`): video is shown as soon as it is decoded; audio is
//! padded/trimmed to follow the pts of the last displayed frame.
//!
//! Stability behaviour (DECISIONS.md D8): on "buffering"/"no signal"/reconnect
//! the last decoded frame stays on screen with an overlay; audio pauses.

use crate::avsync::{self, SyncAction};
use crate::config::{ClientConfig, ServerEntry};
use crate::net::{self, StreamEvent};
use crate::tls;
use eframe::egui;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc as smpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapkvm_proto::{AudioState, Control, InputState, VideoConfig};
use tokio::sync::{mpsc, watch};

// ================================================================= shared state

/// RGBA pixels as a PNG file.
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
    cert_change: Option<(String, String)>,
    fps: f32,
    mbps: f32,
    decode_errors: u64,
    /// Frames skipped because the decoder fell behind (caught up at a keyframe).
    skipped: u64,
    audio_stats: AudioStats,
    /// Remote keyboard/mouse state from the server (admins only, D44).
    kvm: Option<KvmView>,
    /// The server's answer to the last "Type clipboard" (D73).
    kvm_typed: Option<String>,
    /// The server's answer to the last power action (D75).
    power_msg: Option<String>,
}

#[derive(Clone, Default)]
struct KvmView {
    available: bool,
    note: Option<String>,
    controller: Option<String>,
    you: bool,
    /// Saved keyboard macros on the server (G17).
    macros: Vec<String>,
}

#[derive(Default, Clone, Copy)]
struct AudioStats {
    buffer_ms: u32,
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

// ================================================================ video decoder

enum VideoMsg {
    Au { keyframe: bool, reset: bool, pts_us: u64, data: Vec<u8> },
}

fn spawn_video_decoder(shared: Arc<Mutex<Shared>>, ctx: egui::Context) -> smpsc::SyncSender<VideoMsg> {
    // Bounded: if decoding falls behind we drop frames until the next keyframe.
    let (tx, rx) = smpsc::sync_channel::<VideoMsg>(30);
    std::thread::Builder::new()
        .name("tapkvm-video".into())
        .spawn(move || {
            use openh264::formats::YUVSource;
            let mut dec = match openh264::decoder::Decoder::new() {
                Ok(d) => d,
                Err(e) => {
                    shared.lock().unwrap().fatal = Some(format!("H.264 decoder init failed: {e}"));
                    return;
                }
            };
            let mut rgba = Vec::new();
            let mut need_key = true;
            while let Ok(VideoMsg::Au { keyframe, reset, pts_us, data }) = rx.recv() {
                if reset {
                    if let Ok(d) = openh264::decoder::Decoder::new() {
                        dec = d;
                    }
                    need_key = true;
                    shared.lock().unwrap().shown = None;
                }
                if need_key && !keyframe {
                    continue;
                }
                need_key = false;
                match dec.decode(&data) {
                    Ok(Some(yuv)) => {
                        let (w, h) = yuv.dimensions();
                        rgba.resize(w * h * 4, 0);
                        yuv.write_rgba8(&mut rgba);
                        let mut s = shared.lock().unwrap();
                        s.frame_seq += 1;
                        let seq = s.frame_seq;
                        s.frame = Some(Frame { w, h, rgba: rgba.clone(), seq });
                        s.shown = Some((pts_us, Instant::now()));
                        drop(s);
                        ctx.request_repaint();
                    }
                    Ok(None) => {}
                    Err(_) => {
                        shared.lock().unwrap().decode_errors += 1;
                        need_key = true;
                    }
                }
            }
        })
        .expect("spawn decoder thread");
    tx
}

// ================================================================= audio player

/// Most audio kept queued for the device (bounds latency and sync padding).
const MAX_AUDIO_QUEUE_MS: usize = 500;

struct AudioPlayer {
    buf: Arc<Mutex<VecDeque<f32>>>,
    out_rate: u32,
    out_channels: usize,
    decoder: Option<opus_decoder::OpusDecoder>,
    stats: AudioStats,
    _stream: Option<cpal::Stream>,
}

impl AudioPlayer {
    fn new(ctl: Arc<AudioControl>) -> Self {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let buf = Arc::new(Mutex::new(VecDeque::<f32>::new()));
        let mut p = Self {
            buf: buf.clone(),
            out_rate: 48_000,
            out_channels: 2,
            decoder: opus_decoder::OpusDecoder::new(48_000, 2).ok(),
            stats: AudioStats::default(),
            _stream: None,
        };
        let host = cpal::default_host();
        let Some(dev) = host.default_output_device() else {
            tracing::warn!("no audio output device; playing video only");
            return p;
        };
        let Ok(sc) = dev.default_output_config() else { return p };
        let fmt = sc.sample_format();
        let cfg: cpal::StreamConfig = sc.config();
        p.out_rate = cfg.sample_rate;
        p.out_channels = cfg.channels as usize;
        let b2 = buf.clone();
        let err = |e| tracing::warn!("audio output error: {e}");
        let stream = match fmt {
            cpal::SampleFormat::F32 => dev.build_output_stream::<f32, _, _>(
                cfg,
                move |out: &mut [f32], _| {
                    let gain = ctl.gain();
                    let mut b = b2.lock().unwrap();
                    for s in out.iter_mut() {
                        *s = b.pop_front().unwrap_or(0.0) * gain;
                    }
                },
                err,
                None,
            ),
            cpal::SampleFormat::I16 => dev.build_output_stream::<i16, _, _>(
                cfg,
                move |out: &mut [i16], _| {
                    let gain = ctl.gain();
                    let mut b = b2.lock().unwrap();
                    for s in out.iter_mut() {
                        *s = ((b.pop_front().unwrap_or(0.0) * gain).clamp(-1.0, 1.0) * 32767.0) as i16;
                    }
                },
                err,
                None,
            ),
            other => {
                tracing::warn!("unsupported audio sample format {other:?}; playing video only");
                return p;
            }
        };
        match stream {
            Ok(s) => {
                let _ = s.play();
                p._stream = Some(s);
            }
            Err(e) => tracing::warn!("cannot open audio output: {e}"),
        }
        p
    }

    /// Decode one Opus packet (48 kHz stereo) into the output buffer, then
    /// nudge the queue so audio follows the displayed video (`video`: pts of
    /// the last shown frame and when it was shown).
    fn push(&mut self, packet: &[u8], pts_us: u64, video: Option<(u64, Instant)>) {
        if self._stream.is_none() {
            return;
        }
        let Some(dec) = self.decoder.as_mut() else { return };
        let mut pcm = [0f32; 5760 * 2];
        let Ok(n) = dec.decode_float(packet, &mut pcm, false) else { return };
        if n == 0 {
            return;
        }
        let ch = self.out_channels.max(1);
        let mut b = self.buf.lock().unwrap();
        // Simple linear resample 48 kHz -> device rate, and channel mapping.
        let ratio = 48_000.0 / self.out_rate as f64;
        let out_frames = (n as f64 / ratio) as usize;
        for i in 0..out_frames {
            let src = i as f64 * ratio;
            let i0 = (src as usize).min(n - 1);
            let i1 = (i0 + 1).min(n - 1);
            let t = (src - i0 as f64) as f32;
            let l = pcm[i0 * 2] * (1.0 - t) + pcm[i1 * 2] * t;
            let r = pcm[i0 * 2 + 1] * (1.0 - t) + pcm[i1 * 2 + 1] * t;
            for c in 0..ch {
                b.push_back(match c {
                    0 => l,
                    1 => r,
                    _ => 0.0,
                });
            }
        }
        // A/V sync against the video clock.
        self.stats.offset_ms = None;
        if let Some((vpts, shown_at)) = video {
            let age = shown_at.elapsed().as_micros() as u64;
            let playing = avsync::audio_playing_pts(pts_us, avsync::frames_to_us(n, 48_000), b.len() / ch, self.out_rate);
            if age <= avsync::MAX_VIDEO_AGE_US {
                let video_now = vpts + age.min(avsync::MAX_EXTRAPOLATE_US);
                self.stats.offset_ms = Some(((playing as i64 - video_now as i64) / 1000) as i32);
            }
            match avsync::sync_action(playing, vpts, age, self.out_rate) {
                SyncAction::Keep => {}
                SyncAction::Pad(frames) => {
                    for _ in 0..frames * ch {
                        b.push_front(0.0);
                    }
                    self.stats.corrections += 1;
                }
                SyncAction::Drop(frames) => {
                    let k = (frames * ch).min(b.len());
                    b.drain(..k);
                    self.stats.corrections += 1;
                }
            }
        }
        // Keep latency bounded.
        let max = self.out_rate as usize * MAX_AUDIO_QUEUE_MS / 1000 * ch;
        if b.len() > max {
            let excess = b.len() - max;
            b.drain(..excess);
        }
        self.stats.buffer_ms = (avsync::frames_to_us(b.len() / ch, self.out_rate) / 1000) as u32;
    }

    /// Stop playing what is queued and forget the sync state.
    fn pause(&mut self) {
        self.buf.lock().unwrap().clear();
        self.stats.offset_ms = None;
        self.stats.buffer_ms = 0;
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
        server: ServerEntry,
        presented: String,
    },
    Player,
}

enum AsyncResult {
    Probe(String, anyhow::Result<net::ServerInfo>),
    Login(anyhow::Result<ServerEntry>),
    Discovered(Vec<crate::discover::Found>),
    Snapshot(anyhow::Result<PathBuf>),
    Update(anyhow::Result<Option<crate::update::UpdateInfo>>),
}

pub struct TapKvmApp {
    rt: tokio::runtime::Runtime,
    cfg: ClientConfig,
    screen: Screen,
    shared: Arc<Mutex<Shared>>,
    results_tx: smpsc::Sender<AsyncResult>,
    results_rx: smpsc::Receiver<AsyncResult>,
    // inputs
    address: String,
    username: String,
    password: String,
    totp: String,
    pair_code: String,
    use_pairing: bool,
    busy: bool,
    error: Option<String>,
    discovered: Vec<crate::discover::Found>,
    // player
    stop: Option<watch::Sender<bool>>,
    texture: Option<egui::TextureHandle>,
    shown_seq: u64,
    fullscreen: bool,
    audio_on: bool,
    audio_ctl: Arc<AudioControl>,
    /// Volume/mute changed and not yet saved (saved ~1 s after the last change).
    audio_prefs_dirty: Option<Instant>,
    show_stats: bool,
    /// Short message at the bottom of the video (snapshot saved, …) and its expiry.
    toast: Option<(String, Instant)>,
    update_checked: bool,
    update_notice: Option<String>,
    current: Option<ServerEntry>,
    /// Server to start playing once the UI has a context (after sign-in).
    pending_connect: Option<ServerEntry>,
    /// Messages to the server on the current stream (remote control).
    out: Option<mpsc::UnboundedSender<Control>>,
    kvm_in: crate::kvm_input::KvmInput,
    kvm_was_you: bool,
}

impl TapKvmApp {
    pub fn new(cc: &eframe::CreationContext<'_>, autoconnect: Option<ServerEntry>) -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio runtime");
        let (results_tx, results_rx) = smpsc::channel();
        let cfg = ClientConfig::load().unwrap_or_default();
        let audio_ctl = Arc::new(AudioControl::new(cfg.volume, cfg.muted));
        let mut app = Self {
            rt,
            cfg,
            screen: Screen::Servers,
            shared: Arc::new(Mutex::new(Shared::default())),
            results_tx,
            results_rx,
            address: String::new(),
            username: String::new(),
            password: String::new(),
            totp: String::new(),
            pair_code: String::new(),
            use_pairing: false,
            busy: false,
            error: None,
            discovered: vec![],
            stop: None,
            texture: None,
            shown_seq: 0,
            fullscreen: false,
            audio_on: true,
            audio_ctl,
            audio_prefs_dirty: None,
            show_stats: false,
            toast: None,
            update_checked: false,
            update_notice: None,
            current: None,
            pending_connect: None,
            out: None,
            kvm_in: Default::default(),
            kvm_was_you: false,
        };
        apply_look(&cc.egui_ctx);
        app.discover(&cc.egui_ctx);
        if let Some(s) = autoconnect {
            app.start_player(s, &cc.egui_ctx);
        }
        app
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
        let tx = self.results_tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let r = net::info(&address, None).await;
            let _ = tx.send(AsyncResult::Probe(address, r));
            ctx.request_repaint();
        });
    }

    fn sign_in(&mut self, address: String, info: net::ServerInfo, fingerprint: String, ctx: &egui::Context) {
        self.busy = true;
        self.error = None;
        let tx = self.results_tx.clone();
        let ctx = ctx.clone();
        let (user, pw, totp, code, pairing) =
            (self.username.clone(), self.password.clone(), self.totp.clone(), self.pair_code.clone(), self.use_pairing);
        let device = net::device_info(&self.cfg.device_name());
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
            });
            let _ = tx.send(AsyncResult::Login(r));
            ctx.request_repaint();
        });
    }

    fn start_player(&mut self, server: ServerEntry, ctx: &egui::Context) {
        self.stop_player();
        *self.shared.lock().unwrap() = Shared::default();
        let (tx, mut rx) = mpsc::unbounded_channel::<StreamEvent>();
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let (stop_tx, stop_rx) = watch::channel(false);
        self.out = Some(out_tx.clone());
        self.kvm_in.reset();
        self.kvm_was_you = false;
        self.rt.spawn(net::run_stream(server.clone(), tx, out_rx, stop_rx));
        let vtx = spawn_video_decoder(self.shared.clone(), ctx.clone());
        let shared = self.shared.clone();
        let ctx2 = ctx.clone();
        let audio_on = self.audio_on;
        let audio_ctl = self.audio_ctl.clone();
        // Router: runs on a plain thread so the (non-Send) cpal stream can live there.
        std::thread::Builder::new()
            .name("tapkvm-router".into())
            .spawn(move || {
                let mut audio = if audio_on { Some(AudioPlayer::new(audio_ctl)) } else { None };
                let mut generation = None;
                let mut audio_generation = None;
                let mut dropping = false;
                let (mut frames, mut bytes, mut since) = (0u32, 0u64, Instant::now());
                while let Some(ev) = rx.blocking_recv() {
                    match ev {
                        StreamEvent::Connecting { attempt } => {
                            shared.lock().unwrap().connection =
                                if attempt == 1 { "connecting…".into() } else { format!("reconnecting (attempt {attempt})…") };
                        }
                        StreamEvent::Connected { server_name, user } => {
                            let mut s = shared.lock().unwrap();
                            s.connected = true;
                            s.connection = format!("{server_name} · {user}");
                        }
                        StreamEvent::Disconnected { reason, retry_in } => {
                            let mut s = shared.lock().unwrap();
                            s.connected = false;
                            s.connection = format!("connection lost ({reason}); retrying in {} s", retry_in.as_secs());
                            s.shown = None;
                            if let Some(a) = audio.as_mut() {
                                a.pause();
                            }
                        }
                        StreamEvent::Fatal(e) => {
                            shared.lock().unwrap().fatal = Some(e);
                            ctx2.request_repaint();
                            break;
                        }
                        StreamEvent::CertificateChanged { pinned, presented } => {
                            shared.lock().unwrap().cert_change = Some((pinned, presented));
                            ctx2.request_repaint();
                            break;
                        }
                        StreamEvent::Control(Control::Status { input, audio: a, viewers, hint, .. }) => {
                            let mut s = shared.lock().unwrap();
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
                        StreamEvent::Control(Control::KvmState { available, note, controller, you, macros, .. }) => {
                            shared.lock().unwrap().kvm = Some(KvmView { available, note, controller, you, macros });
                            ctx2.request_repaint();
                        }
                        StreamEvent::Control(Control::PowerResult { ok, message }) => {
                            shared.lock().unwrap().power_msg = Some(if ok { message } else { format!("Power: {message}") });
                            ctx2.request_repaint();
                        }
                        StreamEvent::Control(Control::KvmTyped { typed, skipped, error }) => {
                            shared.lock().unwrap().kvm_typed = Some(match error {
                                Some(e) => format!("Not typed: {e}"),
                                None if skipped.is_empty() => format!("Typed {typed} characters"),
                                None => format!("Typed {typed} characters; no key on the source's keyboard layout for: {skipped}"),
                            });
                            ctx2.request_repaint();
                        }
                        StreamEvent::Control(Control::Config { video, .. }) => {
                            shared.lock().unwrap().video = video;
                        }
                        StreamEvent::Video { keyframe, discontinuity, generation: g, pts_us, data } => {
                            frames += 1;
                            bytes += data.len() as u64;
                            let reset = discontinuity || generation.is_some_and(|x| x != g);
                            generation = Some(g);
                            if reset {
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
            })
            .expect("spawn router");
        self.stop = Some(stop_tx);
        self.current = Some(server);
        self.screen = Screen::Player;
    }

    /// Save the picture on screen as a PNG in the Pictures folder (D77).
    fn save_screenshot(&mut self) {
        let res = (|| -> anyhow::Result<std::path::PathBuf> {
            let (w, h, rgba) = {
                let s = self.shared.lock().unwrap();
                let f = s.frame.as_ref().ok_or_else(|| anyhow::anyhow!("no picture yet"))?;
                (f.w, f.h, f.rgba.clone())
            };
            let dir = dirs::picture_dir().or_else(dirs::home_dir).ok_or_else(|| anyhow::anyhow!("no Pictures folder"))?.join("TapKVM");
            std::fs::create_dir_all(&dir)?;
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let path = dir.join(format!("tapkvm-{secs}.png"));
            std::fs::write(&path, encode_png(w, h, &rgba)?)?;
            Ok(path)
        })();
        self.toast = Some((
            match res {
                Ok(p) => format!("Screenshot saved: {}", p.display()),
                Err(e) => format!("Screenshot failed: {e}"),
            },
            Instant::now() + Duration::from_secs(6),
        ));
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
        self.save_audio_prefs();
        self.texture = None;
        self.current = None;
        self.out = None; // closing the stream also ends remote control on the server
        self.kvm_in.reset();
        self.kvm_was_you = false;
    }

    fn poll_results(&mut self) {
        while let Ok(r) = self.results_rx.try_recv() {
            if matches!(r, AsyncResult::Discovered(_) | AsyncResult::Probe(..) | AsyncResult::Login(_)) {
                self.busy = false;
            }
            match r {
                AsyncResult::Snapshot(Ok(path)) => self.notify(format!("Snapshot saved: {}", path.display())),
                AsyncResult::Snapshot(Err(e)) => self.notify(format!("Snapshot failed: {e:#}")),
                AsyncResult::Update(Ok(Some(info))) => {
                    let msg = format!("Update {} available — run `tapkvm-client update`", info.version);
                    self.notify(msg.clone());
                    self.update_notice = Some(msg);
                }
                AsyncResult::Update(Ok(None)) => {}
                AsyncResult::Update(Err(e)) => tracing::debug!("update check failed: {e:#}"),
                AsyncResult::Discovered(f) => self.discovered = f,
                AsyncResult::Probe(address, Ok(info)) => self.screen = Screen::Trust { address, info },
                AsyncResult::Probe(_, Err(e)) => self.error = Some(format!("cannot reach server: {e:#}")),
                AsyncResult::Login(Ok(entry)) => {
                    self.password.clear();
                    self.totp.clear();
                    self.pair_code.clear();
                    self.cfg.upsert(entry.clone());
                    if let Err(e) = self.cfg.save() {
                        self.error = Some(format!("could not save config: {e}"));
                    }
                    self.pending_connect = Some(entry);
                }
                AsyncResult::Login(Err(e)) => self.error = Some(format!("{e:#}")),
            }
        }
    }
}

impl TapKvmApp {
    fn notify(&mut self, msg: String) {
        self.toast = Some((msg, Instant::now() + Duration::from_secs(6)));
    }

    fn set_volume(&mut self, v: f32) {
        self.audio_ctl.set_volume((v * 100.0).round() / 100.0);
        self.audio_prefs_dirty = Some(Instant::now());
    }

    fn toggle_mute(&mut self) {
        self.audio_ctl.set_muted(!self.audio_ctl.muted());
        self.audio_prefs_dirty = Some(Instant::now());
    }

    /// Persist volume/mute. Re-reads the file so changes made meanwhile by the CLI are kept.
    fn save_audio_prefs(&mut self) {
        if self.audio_prefs_dirty.take().is_none() {
            return;
        }
        let (volume, muted) = (self.audio_ctl.volume(), self.audio_ctl.muted());
        self.cfg.volume = volume;
        self.cfg.muted = muted;
        let mut fresh = ClientConfig::load().unwrap_or_else(|_| self.cfg.clone());
        fresh.volume = volume;
        fresh.muted = muted;
        if let Err(e) = fresh.save() {
            tracing::warn!("could not save volume: {e:#}");
        }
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
        std::thread::spawn(move || {
            let dir = dirs::picture_dir().filter(|d| d.is_dir()).or_else(|| std::env::current_dir().ok()).unwrap_or_else(|| ".".into());
            let path = dir.join(snapshot_name(std::time::SystemTime::now()));
            let r = crate::png::encode_rgba(w, h, &rgba).and_then(|png| {
                std::fs::write(&path, png).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
                Ok(path)
            });
            let _ = tx.send(AsyncResult::Snapshot(r));
            ctx.request_repaint();
        });
    }

    /// Once per run, after the first successful connection: ask the server for a newer client.
    fn check_update_once(&mut self, ctx: &egui::Context) {
        if self.update_checked {
            return;
        }
        let Some(server) = self.current.clone() else { return };
        self.update_checked = true;
        let tx = self.results_tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let r = crate::update::check(&server).await;
            let _ = tx.send(AsyncResult::Update(r));
            ctx.request_repaint();
        });
    }

    fn take_pending(&mut self, ctx: &egui::Context) {
        if let Some(e) = self.pending_connect.take() {
            self.start_player(e, ctx);
        }
    }
}

impl eframe::App for TapKvmApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_results();
        self.take_pending(&ctx);
        if matches!(self.screen, Screen::Player) {
            let change = self.shared.lock().unwrap().cert_change.take();
            if let (Some((_, presented)), Some(server)) = (change, self.current.clone()) {
                self.stop_player();
                self.fullscreen = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                self.screen = Screen::CertChanged { server, presented };
            } else {
                self.player_ui(ui, &ctx);
                return;
            }
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("TapKVM");
            if let Some(e) = &self.error {
                ui.colored_label(egui::Color32::LIGHT_RED, e);
            }
            ui.add_space(6.0);
            match std::mem::replace(&mut self.screen, Screen::Servers) {
                Screen::Servers => self.servers_ui(ui, &ctx),
                Screen::Trust { address, info } => self.trust_ui(ui, address, info),
                Screen::Login { address, info, fingerprint } => self.login_ui(ui, &ctx, address, info, fingerprint),
                Screen::CertChanged { server, presented } => self.cert_changed_ui(ui, &ctx, server, presented),
                Screen::Player => {}
            }
        });
    }
}

impl TapKvmApp {
    fn servers_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.label(egui::RichText::new("Saved servers").strong());
        let servers = self.cfg.servers.clone();
        if servers.is_empty() {
            ui.weak("None yet — add one below.");
        }
        for s in servers {
            ui.horizontal(|ui| {
                ui.label(format!("{}  ({}, {})", s.name, s.address, s.username));
                if ui.button("Connect").clicked() {
                    self.start_player(s.clone(), ctx);
                }
                if ui.button("Forget").clicked() {
                    self.cfg.remove(&s.address);
                    let _ = self.cfg.save();
                }
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("On this network").strong());
            if ui.small_button("Rescan").clicked() {
                self.discover(ctx);
            }
        });
        if self.discovered.is_empty() {
            ui.weak("No servers found via mDNS (over VPN, add by address).");
        }
        for f in self.discovered.clone() {
            ui.horizontal(|ui| {
                ui.label(format!("{}  {}", f.name, f.address));
                if ui.button("Add").clicked() && !self.busy {
                    self.probe(f.address.clone(), ctx);
                }
            });
        }
        ui.separator();
        ui.label(egui::RichText::new("Add by address").strong());
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.address).hint_text("tapkvm.local, 192.168.1.20 or host:port"));
            if ui.add_enabled(!self.busy && !self.address.trim().is_empty(), egui::Button::new("Add")).clicked() {
                self.probe(self.address.trim().to_string(), ctx);
            }
        });
        if self.busy {
            ui.spinner();
        }
    }

    fn trust_ui(&mut self, ui: &mut egui::Ui, address: String, info: net::ServerInfo) {
        ui.label(egui::RichText::new("⚠ Self-signed certificate").strong().color(egui::Color32::from_rgb(230, 170, 40)));
        let v = if info.version.is_empty() { String::new() } else { format!(" (v{})", info.version) };
        ui.label(format!("Server \"{}\"{v} at {address}", info.name));
        ui.add_space(4.0);
        ui.label("TapKVM boxes use their own (self-signed) certificate, so it can't be checked automatically. Its fingerprint is:");
        ui.monospace(tls::pretty(&info.fingerprint));
        ui.weak("Accept only if it matches the fingerprint on the server's dashboard or in /root/tapkvm-admin-credentials.txt. It is remembered, and you will be warned if it ever changes.");
        let mut next = Screen::Trust { address: address.clone(), info: info.clone() };
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Accept").clicked() {
                next = Screen::Login { address: address.clone(), info: info.clone(), fingerprint: info.fingerprint.clone() };
            }
            if ui.button("Reject").clicked() {
                next = Screen::Servers;
            }
        });
        self.screen = next;
    }

    /// The pinned certificate changed (D41): warn, then accept (re-pin + reconnect) or reject.
    fn cert_changed_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, server: ServerEntry, presented: String) {
        ui.label(egui::RichText::new("⚠ The server's certificate has changed").strong().color(egui::Color32::LIGHT_RED));
        ui.label(format!("Server \"{}\" at {}", server.name, server.address));
        egui::Grid::new("certchg").num_columns(2).show(ui, |ui| {
            ui.label("Accepted before:");
            ui.monospace(tls::pretty(&server.fingerprint));
            ui.end_row();
            ui.label("Presented now:");
            ui.monospace(tls::pretty(&presented));
            ui.end_row();
        });
        ui.weak("This is expected after the server was reinstalled, restored with a new certificate, or when the admin installed their own certificate. Otherwise someone may be intercepting the connection. Accept only if the new fingerprint matches the server's dashboard.");
        let mut next = Screen::CertChanged { server: server.clone(), presented: presented.clone() };
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Accept new certificate").clicked() {
                let mut s = server.clone();
                s.fingerprint = presented.clone();
                self.cfg.upsert(s.clone());
                if let Err(e) = self.cfg.save() {
                    self.error = Some(format!("could not save: {e:#}"));
                }
                self.start_player(s, ctx);
                next = Screen::Player;
            }
            if ui.button("Reject").clicked() {
                next = Screen::Servers;
            }
        });
        self.screen = next;
    }

    fn login_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, address: String, info: net::ServerInfo, fingerprint: String) {
        ui.label(format!("Sign in to \"{}\"", info.name));
        ui.checkbox(&mut self.use_pairing, "Use a 6-digit pairing code from the admin");
        egui::Grid::new("login").num_columns(2).show(ui, |ui| {
            if self.use_pairing {
                ui.label("Pairing code");
                ui.text_edit_singleline(&mut self.pair_code);
                ui.end_row();
            } else {
                ui.label("Username");
                ui.text_edit_singleline(&mut self.username);
                ui.end_row();
                ui.label("Password");
                ui.add(egui::TextEdit::singleline(&mut self.password).password(true));
                ui.end_row();
                ui.label("Authenticator code");
                ui.add(egui::TextEdit::singleline(&mut self.totp).hint_text("only if enabled"));
                ui.end_row();
            }
            ui.label("This device");
            let mut dn = self.cfg.device_name();
            if ui.text_edit_singleline(&mut dn).changed() {
                self.cfg.device_name = Some(dn);
            }
            ui.end_row();
        });
        let mut next = Screen::Login { address: address.clone(), info: info.clone(), fingerprint: fingerprint.clone() };
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.busy, egui::Button::new("Sign in")).clicked() {
                self.sign_in(address.clone(), info.clone(), fingerprint.clone(), ctx);
            }
            if ui.button("Back").clicked() {
                next = Screen::Servers;
            }
            if self.busy {
                ui.spinner();
            }
        });
        self.screen = next;
    }

    fn player_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let kvm = self.shared.lock().unwrap().kvm.clone().unwrap_or_default();
        if kvm.you != self.kvm_was_you {
            self.kvm_in.reset();
            self.kvm_was_you = kvm.you;
            if kvm.you {
                self.notify("Remote control on: mouse and keyboard go to the source. Ctrl+Alt+R releases.".into());
            }
        }
        if kvm.you && ctx.input(|i| i.modifiers.ctrl && i.modifiers.alt && i.key_pressed(egui::Key::R)) {
            self.kvm_send(Control::KvmRelease);
        }
        // While in control every key goes to the source, so the player's own
        // shortcuts are off (and nothing in this window keeps keyboard focus).
        if kvm.you
            && let Some(id) = ctx.memory(|m| m.focused())
        {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
        // Keyboard: F / double-click = fullscreen, Esc = leave fullscreen.
        // M = mute, +/- = volume, S = statistics, P = snapshot.
        let (f, esc, m, up, down, stats, snap) = ctx.input(|i| {
            if kvm.you {
                return (false, false, false, false, false, false, false);
            }
            (
                i.key_pressed(egui::Key::F),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::M),
                i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals),
                i.key_pressed(egui::Key::Minus),
                i.key_pressed(egui::Key::S),
                i.key_pressed(egui::Key::P),
            )
        });
        if f || (esc && self.fullscreen) {
            self.fullscreen = if esc { false } else { !self.fullscreen };
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        }
        if m {
            self.toggle_mute();
        }
        if up || down {
            let v = self.audio_ctl.volume() + if up { 0.1 } else { -0.1 };
            self.set_volume(v);
            if self.audio_ctl.muted() && up {
                self.audio_ctl.set_muted(false);
            }
            self.notify(format!("Volume {:.0}%", self.audio_ctl.volume() * 100.0));
        }
        if stats {
            self.show_stats = !self.show_stats;
        }
        if snap {
            self.snapshot(ctx);
        }
        if self.audio_prefs_dirty.is_some_and(|t| t.elapsed() > Duration::from_secs(1)) && !ctx.input(|i| i.pointer.any_down()) {
            self.save_audio_prefs();
        }
        if self.toast.as_ref().is_some_and(|(_, until)| Instant::now() >= *until) {
            self.toast = None;
        }
        // Upload the newest decoded frame (the last one stays on screen otherwise).
        {
            let s = self.shared.lock().unwrap();
            if let Some(fr) = &s.frame
                && fr.seq != self.shown_seq
            {
                let img = egui::ColorImage::from_rgba_unmultiplied([fr.w, fr.h], &fr.rgba);
                match &mut self.texture {
                    Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                    None => self.texture = Some(ctx.load_texture("video", img, egui::TextureOptions::LINEAR)),
                }
                self.shown_seq = fr.seq;
            }
        }
        let hint = self.shared.lock().unwrap().hint.clone();
        let (conn, connected, fatal, input, audio, video, viewers, fps, mbps) = {
            let s = self.shared.lock().unwrap();
            (s.connection.clone(), s.connected, s.fatal.clone(), s.input, s.audio, s.video.clone(), s.viewers, s.fps, s.mbps)
        };
        if connected {
            self.check_update_once(ctx);
        }
        let stats_text = self.show_stats.then(|| {
            let s = self.shared.lock().unwrap();
            let mut t = String::new();
            if let Some(v) = &video {
                t += &format!("stream   {}×{} @ {} fps, {} kbit/s target\n", v.width, v.height, v.fps, v.bitrate_kbps);
            }
            t += &format!("received {fps:.1} fps · {mbps:.2} Mbit/s\n");
            t += &format!("decode   {} errors · {} skipped\n", s.decode_errors, s.skipped);
            t += &format!(
                "audio    {} ms queued · {}\n",
                s.audio_stats.buffer_ms,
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
            t += &format!("viewers  {viewers}");
            t
        });
        let mut leave = false;
        if !self.fullscreen {
            egui::Panel::top("bar").show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("⏴ Servers").clicked() {
                        leave = true;
                    }
                    ui.label(&conn);
                    // Power of the source (D75). The server checks the permission
                    // and says so; forcing off and reset are admin-page only.
                    ui.menu_button("Power", |ui| {
                        if ui.button("Wake (network)").clicked() {
                            self.kvm_send(Control::Power { action: "wake".into() });
                            ui.close();
                        }
                        if ui.button("Press power button").clicked() {
                            self.kvm_send(Control::Power { action: "press".into() });
                            ui.close();
                        }
                        if let Some(m) = self.shared.lock().unwrap().power_msg.clone() {
                            ui.separator();
                            ui.weak(m);
                        }
                    });
                    if ui.button("Screenshot").on_hover_text("Saves the picture as a PNG in Pictures/TapKVM").clicked() {
                        self.save_screenshot();
                    }
                    if let Some(v) = &video {
                        ui.weak(format!("{}×{} @ {} · {:.0} fps · {:.1} Mbps · {viewers} viewer(s)", v.width, v.height, v.fps, fps, mbps));
                    }
                    if kvm.you {
                        if ui.button("Release control (Ctrl+Alt+R)").clicked() {
                            self.kvm_send(Control::KvmRelease);
                        }
                        if ui
                            .button("Type clipboard")
                            .on_hover_text("Types the text on this computer's clipboard into the source, key by key (passwords, commands). Ctrl+V sends Ctrl+V instead.")
                            .clicked()
                        {
                            self.kvm_in.type_next_paste = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                        }
                        // Saved macros (G17): played on the source like typed keys.
                        if !kvm.macros.is_empty() {
                            ui.menu_button("Macros", |ui| {
                                for name in &kvm.macros {
                                    if ui.button(name).clicked() {
                                        self.kvm_send(Control::KvmMacro { name: name.clone() });
                                        ui.close();
                                    }
                                }
                            });
                        }
                        if let Some(t) = self.shared.lock().unwrap().kvm_typed.clone() {
                            ui.weak(t);
                        }
                    } else if kvm.available || kvm.controller.is_some() {
                        let label = match &kvm.controller {
                            Some(c) => format!("🖱 Take over from {c}"),
                            None => "🖱 Take control".into(),
                        };
                        if ui
                            .add_enabled(kvm.available, egui::Button::new(label))
                            .on_hover_text("Use this window as the source's keyboard and mouse")
                            .clicked()
                        {
                            self.kvm_send(Control::KvmTake);
                        }
                    }
                    if let Some(n) = &kvm.note {
                        ui.weak(n);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Fullscreen (F)").clicked() {
                            self.fullscreen = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                        }
                        let mut pct = (self.audio_ctl.volume() * 100.0).round() as u32;
                        let resp = ui.add(egui::Slider::new(&mut pct, 0..=100).suffix("%")).on_hover_text("Volume (+ / −)");
                        if resp.changed() {
                            self.set_volume(pct as f32 / 100.0);
                        }
                        let muted = self.audio_ctl.muted();
                        if ui.button(if muted { "🔇" } else { "🔊" }).on_hover_text(if muted { "Unmute (M)" } else { "Mute (M)" }).clicked()
                        {
                            self.toggle_mute();
                        }
                        if let Some(n) = self.update_notice.clone() {
                            if ui.small_button("✕").on_hover_text("Dismiss").clicked() {
                                self.update_notice = None;
                            }
                            ui.colored_label(egui::Color32::LIGHT_BLUE, n);
                        }
                    });
                });
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::BLACK)).show(ui, |ui| {
            let avail = ui.available_rect_before_wrap();
            let resp = ui.allocate_rect(avail, if kvm.you { egui::Sense::click_and_drag() } else { egui::Sense::click() });
            let mut pic = avail;
            if let Some(t) = &self.texture {
                let [w, h] = t.resolution();
                let scale = (avail.width() / w as f32).min(avail.height() / h as f32);
                pic = egui::Rect::from_center_size(avail.center(), egui::vec2(w as f32 * scale, h as f32 * scale));
            }
            if kvm.you {
                let events = ctx.input(|i| i.events.clone());
                let hovered = resp.hovered() || resp.dragged();
                for m in self.kvm_in.frame(&events, pic, hovered) {
                    self.kvm_send(m);
                }
                if resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                }
            } else if resp.double_clicked() {
                self.fullscreen = !self.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
            }
            if let Some(t) = &self.texture {
                let [w, h] = t.resolution();
                let scale = (avail.width() / w as f32).min(avail.height() / h as f32);
                let size = egui::vec2(w as f32 * scale, h as f32 * scale);
                let rect = egui::Rect::from_center_size(avail.center(), size);
                ui.painter().image(
                    t.id(),
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            // Status overlay (the last frame stays visible underneath).
            let msg = if let Some(f) = &fatal {
                Some(f.clone())
            } else if !connected {
                Some(if conn.is_empty() { "connecting…".into() } else { conn.clone() })
            } else {
                match input {
                    Some(InputState::Unstable) => Some("Buffering…".into()),
                    Some(InputState::Lost) => Some(match &hint {
                        Some(h) => format!("No picture\n\n{h}"),
                        None => "No HDMI signal — waiting for the source".into(),
                    }),
                    Some(InputState::Starting) | None => Some("Starting stream…".into()),
                    Some(InputState::Locked) => None,
                }
            };
            let overlay = msg.is_some();
            if let Some(m) = msg {
                let p = ui.painter();
                p.rect_filled(avail, 0.0, egui::Color32::from_black_alpha(110));
                p.text(avail.center(), egui::Align2::CENTER_CENTER, m, egui::FontId::proportional(22.0), egui::Color32::WHITE);
            }
            // D95: the input is locked but the server says the picture is flat
            // (all black): say so over the picture, like the admin page.
            if connected
                && !overlay
                && let Some(h) = hint.as_deref()
            {
                let p = ui.painter();
                let band = egui::Rect::from_min_size(avail.left_bottom() - egui::vec2(0.0, 64.0), egui::vec2(avail.width(), 64.0));
                p.rect_filled(band, 0.0, egui::Color32::from_black_alpha(170));
                p.text(band.center(), egui::Align2::CENTER_CENTER, h, egui::FontId::proportional(15.0), egui::Color32::WHITE);
            }
            if connected && matches!(audio, Some(AudioState::Unavailable)) {
                ui.painter().text(
                    avail.left_top() + egui::vec2(12.0, 12.0),
                    egui::Align2::LEFT_TOP,
                    "No audio",
                    egui::FontId::proportional(14.0),
                    egui::Color32::from_white_alpha(200),
                );
            } else if self.audio_ctl.muted() {
                ui.painter().text(
                    avail.left_top() + egui::vec2(12.0, 12.0),
                    egui::Align2::LEFT_TOP,
                    "🔇 Muted",
                    egui::FontId::proportional(14.0),
                    egui::Color32::from_white_alpha(200),
                );
            }
            if let Some(t) = stats_text {
                boxed_text(
                    ui.painter(),
                    avail.right_top() + egui::vec2(-12.0, 12.0),
                    egui::Align2::RIGHT_TOP,
                    t,
                    egui::FontId::monospace(13.0),
                );
            }
            if let Some((t, _)) = &self.toast {
                boxed_text(
                    ui.painter(),
                    avail.left_bottom() + egui::vec2(12.0, -12.0),
                    egui::Align2::LEFT_BOTTOM,
                    t.clone(),
                    egui::FontId::proportional(15.0),
                );
            }
        });
        if (fatal.is_some() || leave) && (leave || ctx.input(|i| i.pointer.any_click())) {
            self.stop_player();
            self.screen = Screen::Servers;
            if let Some(f) = fatal {
                self.error = Some(f);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

/// Text on a translucent dark box, anchored at `pos`.
fn boxed_text(p: &egui::Painter, pos: egui::Pos2, anchor: egui::Align2, text: String, font: egui::FontId) {
    let galley = p.layout_no_wrap(text, font, egui::Color32::WHITE);
    let pad = egui::vec2(8.0, 6.0);
    let rect = anchor.anchor_size(pos, galley.size() + pad * 2.0);
    p.rect_filled(rect, 4.0, egui::Color32::from_black_alpha(170));
    p.galley(rect.min + pad, galley, egui::Color32::WHITE);
}

/// `tapkvm-YYYY-MM-DD_HH-MM-SS.png` (UTC) for a snapshot taken at `t`.
fn snapshot_name(t: std::time::SystemTime) -> String {
    let d = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs();
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("tapkvm-{year:04}-{month:02}-{day:02}_{:02}-{:02}-{:02}-{:03}.png", rem / 3600, rem / 60 % 60, rem % 60, d.subsec_millis())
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

/// Start the GUI. `autoconnect` jumps straight to playback.
pub fn run(autoconnect: Option<ServerEntry>, fullscreen: bool) -> anyhow::Result<()> {
    let opts = eframe::NativeOptions {
        viewport: {
            let v = egui::ViewportBuilder::default()
                .with_title("TapKVM")
                .with_app_id("tapkvm")
                .with_inner_size([1280.0, 760.0])
                .with_fullscreen(fullscreen);
            match window_icon() {
                Some(i) => v.with_icon(std::sync::Arc::new(i)),
                None => v,
            }
        },
        ..Default::default()
    };
    eframe::run_native("TapKVM", opts, Box::new(move |cc| Ok(Box::new(TapKvmApp::new(cc, autoconnect)))))
        .map_err(|e| anyhow::anyhow!("GUI failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn snapshot_names_are_utc_dates() {
        let at = |s: u64| snapshot_name(std::time::UNIX_EPOCH + Duration::from_secs(s));
        assert_eq!(at(0), "tapkvm-1970-01-01_00-00-00-000.png");
        assert_eq!(at(951_782_400), "tapkvm-2000-02-29_00-00-00-000.png");
        assert_eq!(at(1_796_212_983), "tapkvm-2026-12-02_12-03-03-000.png");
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

/// The app's look (D96), matching the admin page: the same cyan-blue accent,
/// small corner radii, and light or dark following the system setting.
fn apply_look(ctx: &egui::Context) {
    let accent = egui::Color32::from_rgb(0x0b, 0x8b, 0xc4);
    ctx.set_theme(egui::ThemePreference::System);
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        ctx.style_mut_of(theme, |s| {
            s.visuals.selection.bg_fill = accent;
            s.visuals.hyperlink_color = accent;
            s.visuals.widgets.hovered.bg_stroke.color = accent;
            for w in [
                &mut s.visuals.widgets.inactive,
                &mut s.visuals.widgets.hovered,
                &mut s.visuals.widgets.active,
                &mut s.visuals.widgets.noninteractive,
            ] {
                w.corner_radius = egui::CornerRadius::same(4);
            }
            s.visuals.window_corner_radius = egui::CornerRadius::same(6);
        });
    }
}
