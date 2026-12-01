//! Desktop GUI (feature `gui`): egui window + software decoding.
//!
//! Threads:
//! * **tokio runtime** (background): networking (`net::run_stream`), sign-in, discovery.
//! * **router** task: splits stream events — video → decoder thread, audio →
//!   audio player, control/status → shared UI state.
//! * **video decoder** thread: openh264 → RGBA frame → `Shared::frame` → repaint.
//! * **audio**: pure-Rust Opus decoder → ring buffer → cpal output callback.
//! * **UI** (main thread): eframe/egui.
//!
//! Stability behaviour (DECISIONS.md D8): on "buffering"/"no signal"/reconnect
//! the last decoded frame stays on screen with an overlay; audio pauses.

use crate::config::{ClientConfig, ServerEntry};
use crate::net::{self, StreamEvent};
use crate::tls;
use eframe::egui;
use std::collections::VecDeque;
use std::sync::mpsc as smpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};
use tapkvm_proto::{AudioState, Control, InputState, VideoConfig};

// ================================================================= shared state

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
    connection: String,
    connected: bool,
    fatal: Option<String>,
    input: Option<InputState>,
    audio: Option<AudioState>,
    video: Option<VideoConfig>,
    viewers: u32,
    fps: f32,
    mbps: f32,
    decode_errors: u64,
}

// ================================================================ video decoder

enum VideoMsg {
    Au { keyframe: bool, reset: bool, data: Vec<u8> },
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
            while let Ok(VideoMsg::Au { keyframe, reset, data }) = rx.recv() {
                if reset {
                    if let Ok(d) = openh264::decoder::Decoder::new() {
                        dec = d;
                    }
                    need_key = true;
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

struct AudioPlayer {
    buf: Arc<Mutex<VecDeque<f32>>>,
    out_rate: u32,
    out_channels: usize,
    decoder: Option<opus_decoder::OpusDecoder>,
    _stream: Option<cpal::Stream>,
}

impl AudioPlayer {
    fn new() -> Self {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let buf = Arc::new(Mutex::new(VecDeque::<f32>::new()));
        let mut p = Self {
            buf: buf.clone(),
            out_rate: 48_000,
            out_channels: 2,
            decoder: opus_decoder::OpusDecoder::new(48_000, 2).ok(),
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
                    let mut b = b2.lock().unwrap();
                    for s in out.iter_mut() {
                        *s = b.pop_front().unwrap_or(0.0);
                    }
                },
                err,
                None,
            ),
            cpal::SampleFormat::I16 => dev.build_output_stream::<i16, _, _>(
                cfg,
                move |out: &mut [i16], _| {
                    let mut b = b2.lock().unwrap();
                    for s in out.iter_mut() {
                        *s = (b.pop_front().unwrap_or(0.0).clamp(-1.0, 1.0) * 32767.0) as i16;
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

    /// Decode one Opus packet (48 kHz stereo) into the output buffer.
    fn push(&mut self, packet: &[u8]) {
        if self._stream.is_none() {
            return;
        }
        let Some(dec) = self.decoder.as_mut() else { return };
        let mut pcm = [0f32; 5760 * 2];
        let Ok(n) = dec.decode_float(packet, &mut pcm, false) else { return };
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
            for c in 0..self.out_channels {
                b.push_back(match c {
                    0 => l,
                    1 => r,
                    _ => 0.0,
                });
            }
        }
        // Keep latency bounded (~250 ms).
        let max = self.out_rate as usize * self.out_channels / 4;
        while b.len() > max {
            b.pop_front();
        }
    }

    fn pause(&mut self) {
        self.buf.lock().unwrap().clear();
    }
}

// ===================================================================== the app

enum Screen {
    Servers,
    Trust { address: String, info: net::ServerInfo },
    Login { address: String, info: net::ServerInfo, fingerprint: String },
    Player,
}

enum AsyncResult {
    Probe(String, anyhow::Result<net::ServerInfo>),
    Login(anyhow::Result<ServerEntry>),
    Discovered(Vec<crate::discover::Found>),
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
    current: Option<ServerEntry>,
    /// Server to start playing once the UI has a context (after sign-in).
    pending_connect: Option<ServerEntry>,
}

impl TapKvmApp {
    pub fn new(cc: &eframe::CreationContext<'_>, autoconnect: Option<ServerEntry>) -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio runtime");
        let (results_tx, results_rx) = smpsc::channel();
        let mut app = Self {
            rt,
            cfg: ClientConfig::load().unwrap_or_default(),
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
            current: None,
            pending_connect: None,
        };
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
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
        self.rt.spawn(net::run_stream(server.clone(), tx, out_rx, stop_rx));
        let vtx = spawn_video_decoder(self.shared.clone(), ctx.clone());
        let shared = self.shared.clone();
        let ctx2 = ctx.clone();
        let audio_on = self.audio_on;
        // Router: runs on a plain thread so the (non-Send) cpal stream can live there.
        std::thread::Builder::new()
            .name("tapkvm-router".into())
            .spawn(move || {
                let mut audio = if audio_on { Some(AudioPlayer::new()) } else { None };
                let mut generation = None;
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
                            if let Some(a) = audio.as_mut() {
                                a.pause();
                            }
                        }
                        StreamEvent::Fatal(e) => {
                            shared.lock().unwrap().fatal = Some(e);
                            ctx2.request_repaint();
                            break;
                        }
                        StreamEvent::Control(Control::Status { input, audio: a, viewers, .. }) => {
                            let mut s = shared.lock().unwrap();
                            s.input = Some(input);
                            s.audio = Some(a);
                            s.viewers = viewers;
                            if (input != InputState::Locked || a != AudioState::Active)
                                && let Some(p) = audio.as_mut()
                            {
                                p.pause();
                            }
                        }
                        StreamEvent::Control(Control::Config { video, .. }) => {
                            shared.lock().unwrap().video = video;
                        }
                        StreamEvent::Video { keyframe, discontinuity, generation: g, data, .. } => {
                            frames += 1;
                            bytes += data.len() as u64;
                            let reset = discontinuity || generation.is_some_and(|x| x != g);
                            generation = Some(g);
                            if dropping && !keyframe {
                                continue;
                            }
                            dropping = false;
                            match vtx.try_send(VideoMsg::Au { keyframe, reset, data }) {
                                Ok(()) => {}
                                Err(smpsc::TrySendError::Full(_)) => dropping = true, // catch up at next keyframe
                                Err(smpsc::TrySendError::Disconnected(_)) => break,
                            }
                        }
                        StreamEvent::Audio { data, .. } => {
                            if let Some(a) = audio.as_mut() {
                                a.push(&data);
                            }
                        }
                        _ => {}
                    }
                    if since.elapsed() >= Duration::from_secs(1) {
                        let secs = since.elapsed().as_secs_f32();
                        let mut s = shared.lock().unwrap();
                        s.fps = frames as f32 / secs;
                        s.mbps = bytes as f32 * 8.0 / 1e6 / secs;
                        let _ = out_tx.send(Control::ClientStats { fps: s.fps, dropped: s.decode_errors as u32, buffer_ms: 0 });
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

    fn stop_player(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(true);
        }
        self.texture = None;
        self.current = None;
    }

    fn poll_results(&mut self) {
        while let Ok(r) = self.results_rx.try_recv() {
            self.busy = false;
            match r {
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
            self.player_ui(ui, &ctx);
            return;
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
        ui.label(format!("Server \"{}\" (v{}) at {address}", info.name, info.version));
        ui.add_space(4.0);
        ui.label("Its certificate fingerprint is:");
        ui.monospace(tls::pretty(&info.fingerprint));
        ui.weak("Compare it with the one on the server's dashboard or in /root/tapkvm-admin-credentials.txt. It is remembered from now on; a different certificate later is refused.");
        let mut next = Screen::Trust { address: address.clone(), info: info.clone() };
        ui.horizontal(|ui| {
            if ui.button("Trust and continue").clicked() {
                next = Screen::Login { address: address.clone(), info: info.clone(), fingerprint: info.fingerprint.clone() };
            }
            if ui.button("Cancel").clicked() {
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
        // Keyboard: F / double-click = fullscreen, Esc = leave fullscreen.
        let (f, esc) = ctx.input(|i| (i.key_pressed(egui::Key::F), i.key_pressed(egui::Key::Escape)));
        if f || (esc && self.fullscreen) {
            self.fullscreen = if esc { false } else { !self.fullscreen };
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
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
        let (conn, connected, fatal, input, audio, video, viewers, fps, mbps) = {
            let s = self.shared.lock().unwrap();
            (s.connection.clone(), s.connected, s.fatal.clone(), s.input, s.audio, s.video.clone(), s.viewers, s.fps, s.mbps)
        };
        let mut leave = false;
        if !self.fullscreen {
            egui::Panel::top("bar").show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("⏴ Servers").clicked() {
                        leave = true;
                    }
                    ui.label(&conn);
                    if let Some(v) = &video {
                        ui.weak(format!("{}×{} @ {} · {:.0} fps · {:.1} Mbps · {viewers} viewer(s)", v.width, v.height, v.fps, fps, mbps));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Fullscreen (F)").clicked() {
                            self.fullscreen = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                        }
                    });
                });
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::BLACK)).show(ui, |ui| {
            let avail = ui.available_rect_before_wrap();
            let resp = ui.allocate_rect(avail, egui::Sense::click());
            if resp.double_clicked() {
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
                    Some(InputState::Lost) => Some("No HDMI signal — waiting for the source".into()),
                    Some(InputState::Starting) | None => Some("Starting stream…".into()),
                    Some(InputState::Locked) => None,
                }
            };
            if let Some(m) = msg {
                let p = ui.painter();
                p.rect_filled(avail, 0.0, egui::Color32::from_black_alpha(110));
                p.text(avail.center(), egui::Align2::CENTER_CENTER, m, egui::FontId::proportional(22.0), egui::Color32::WHITE);
            }
            if connected && matches!(audio, Some(AudioState::Unavailable)) {
                ui.painter().text(
                    avail.left_top() + egui::vec2(12.0, 12.0),
                    egui::Align2::LEFT_TOP,
                    "No audio",
                    egui::FontId::proportional(14.0),
                    egui::Color32::from_white_alpha(200),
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

/// Start the GUI. `autoconnect` jumps straight to playback.
pub fn run(autoconnect: Option<ServerEntry>, fullscreen: bool) -> anyhow::Result<()> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("TapKVM").with_inner_size([1280.0, 760.0]).with_fullscreen(fullscreen),
        ..Default::default()
    };
    eframe::run_native("TapKVM", opts, Box::new(move |cc| Ok(Box::new(TapKvmApp::new(cc, autoconnect)))))
        .map_err(|e| anyhow::anyhow!("GUI failed: {e}"))
}
