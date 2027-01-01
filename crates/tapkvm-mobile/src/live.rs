//! A box from the Android app: sign in (`POST /api/login`, the certificate
//! pinned), then the stream WebSocket (docs/PROTOCOL.md §3). The packets go
//! to the decoder (decoder.rs), and each new picture to a [`Sink`] (the
//! screen's surface, window.rs).
//!
//! The device token lives in memory only; it is never logged or saved.

use super::tls;
use crate::decoder::{Decoding, Player, Screen};
use crate::recording::Recording;
use crate::sound::{self, Sound};
use futures_util::{SinkExt, StreamExt};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapkvm_proto::{AudioState, Control, FrameHeader, MediaKind, flags};
use tapkvm_reach::restart::Restart;
use tapkvm_reach::video_queue;
use tokio_tungstenite::tungstenite::Message;

/// Where each new picture goes: the screen's surface on a phone, nothing in tests.
pub type Sink = Arc<dyn Screen>;

/// The pictures of a stream: where they go, and how they are decoded (D215). Its sound (D226),
/// and its recording (D227).
pub struct Output {
    pub sink: Sink,
    pub decoding: Arc<Decoding>,
    pub sound: Arc<Sound>,
    pub recording: Arc<Recording>,
}

impl From<Sink> for Output {
    fn from(sink: Sink) -> Self {
        Self { sink, decoding: Default::default(), sound: Default::default(), recording: Default::default() }
    }
}

#[cfg(test)]
#[path = "live_tests.rs"]
pub(crate) mod tests;

/// `host:port` for an address as typed or pasted, read as the desktop reads it.
pub fn host_port(address: &str) -> String {
    tapkvm_proto::normalize_address(address)
}

/// The certificate a box presented, when it is not the pinned one.
pub type Seen = Arc<Mutex<Option<String>>>;

/// HTTPS to a box with its certificate pinned (`None`: any, to see which it presents).
pub fn https(fp: Option<&str>) -> Result<(reqwest::Client, Seen), String> {
    let (b, seen) = https_builder(fp);
    Ok((b.build().map_err(|e| e.to_string())?, seen))
}

/// [`https`] before it is built, for the first contact, which fixes the addresses too.
pub fn https_builder(fp: Option<&str>) -> (reqwest::ClientBuilder, Seen) {
    let (cfg, seen) = tls::client_config(fp);
    let b = reqwest::Client::builder()
        .tls_backend_preconfigured((*cfg).clone())
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(8));
    (b, seen)
}

/// Run one request's worth of async work on this thread.
pub fn block_on<T>(f: impl std::future::Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?.block_on(f)
}

/// End a sign-in on the box: its token is not valid any more. It goes the way that the box
/// answers on now, which can be its tunnel, and only to the pinned certificate.
pub fn sign_out(address: &str, fp: &str, token: &str) -> Result<(), String> {
    block_on(async {
        let (c, _) = https(Some(fp))?;
        let (at, _) = tapkvm_reach::route::address(&host_port(address)).await;
        let r = c.post(format!("https://{at}/api/logout")).bearer_auth(token).send().await;
        r.and_then(reqwest::Response::error_for_status).map(|_| ()).map_err(|e| format!("{e:#}"))
    })
}

/// Sign in as an app (a device on the box, with the name `device`); returns the device token.
pub fn sign_in(address: &str, fp: &str, user: &str, password: &str, totp: &str, device: &str) -> Result<String, String> {
    block_on(async {
        let (c, _) = https(Some(fp))?;
        let mut body = serde_json::json!({
            "username": user,
            "password": password,
            "device": { "name": device, "platform": crate::app::get().platform() },
        });
        if !totp.trim().is_empty() {
            body["totp"] = totp.trim().into();
        }
        let r = c.post(format!("https://{}/api/login", host_port(address))).json(&body).send().await.map_err(|e| format!("{e:#}"))?;
        let status = r.status();
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        if !status.is_success() {
            let code = v["code"].as_str().unwrap_or("");
            return Err(match code {
                "totp_required" => "This account needs the authenticator code.".into(),
                "totp_invalid" => "Wrong or already used authenticator code.".into(),
                _ => format!("{} ({status})", v["error"].as_str().unwrap_or("sign-in refused")),
            });
        }
        log::info!("tapkvm: signed in (role {})", v["role"].as_str().unwrap_or("?"));
        v["token"].as_str().map(str::to_string).ok_or_else(|| "no token in the answer".into())
    })
}

/// The stream is over: say why, and nobody controls the source through it any more
/// (else "You control" stayed and Back could only toggle it).
pub fn ended(st: &mut Stats, why: String) {
    st.state = why;
    st.ended = true;
    st.you = false;
    st.kvm_available = false;
    st.restart = None;
}

/// What the stream has shown so far.
#[derive(Default, Clone, Debug)]
pub struct Stats {
    pub state: String,
    pub server: String,
    pub role: String,
    pub input: String,
    pub video: String,
    pub frames_in: u64,
    pub frames_decoded: u64,
    pub decode_errors: u64,
    /// Packets left out because the decoder was behind.
    pub dropped: u64,
    /// How often the sound had nothing to play, and what waits now.
    pub sound_gaps: u64,
    pub sound_buffer_ms: u32,
    /// The size of the last picture.
    pub size: (usize, usize),
    /// The decoder in use, and why it is not the hardware when that failed.
    pub decoder: String,
    /// Software took over from the hardware: said once.
    pub fell_back: bool,
    /// From a packet to its picture, in the mean.
    pub decode_ms: f32,
    /// Packets that the hardware has and that gave no picture yet.
    pub waiting: usize,
    pub audio_packets: u64,
    /// The box has sound to send, as it says: none before its first status.
    pub sends_sound: Option<bool>,
    /// The sound on this phone, for the statistics.
    pub sound: String,
    /// The sound device is open.
    pub playing: bool,
    pub bytes: u64,
    pub fps: f32,
    pub started: Option<Instant>,
    pub first_frame_ms: Option<u128>,
    /// When the last picture was decoded.
    pub last_frame: Option<Instant>,
    pub kvm: String,
    /// The box's `kvm_state`: whether control can be taken, and whether this phone has it.
    pub kvm_available: bool,
    pub you: bool,
    pub kvm_note: Option<String>,
    /// Who holds control, `absolute` or `relative`, and the names of the macros.
    pub controller: Option<String>,
    pub mouse: String,
    pub macros: Vec<String>,
    /// What this account may change on the box for everyone, and the values now (D125).
    pub tune: Option<Tune>,
    /// The version of the box, and the account.
    pub version: String,
    pub user: String,
    pub viewers: u32,
    /// Answers of the box to a power action, a change or a text: each is said once.
    pub answers: std::collections::VecDeque<String>,
    /// The stream's thread has ended (`ended`).
    pub ended: bool,
    /// Which way the stream goes: this network, or the box's tunnel (D159).
    pub route: String,
    /// The tunnel the box named on its own network, when that differs from what the
    /// app had: the app saves it for when the phone is away from home (taken once).
    pub tunnel_learned: Option<Option<String>>,
    /// The private addresses the box has, as it says (taken once, D192).
    pub also_learned: Option<Vec<String>>,
    /// The same, for the next connection of this stream.
    pub said: Option<Vec<String>>,
    /// The box restarts soon, after system updates (D198).
    pub restart: Option<Restart>,
    /// The restart was postponed or called off: said once.
    pub restart_off: bool,
}

/// `tune_options` of the box.
#[derive(Clone, Debug, PartialEq)]
pub struct Tune {
    pub may_quality: bool,
    pub may_mouse: bool,
    pub auto: bool,
    pub level: u8,
    pub levels: Vec<tapkvm_proto::QualityLevel>,
}

impl Stats {
    /// An answer to show. A box that sends many keeps only the last ones.
    fn answer(&mut self, text: String) {
        if self.answers.len() >= 4 {
            self.answers.pop_front();
        }
        self.answers.push_back(text);
    }

    /// Pictures a second, as shown now: none when no picture came for 2 s.
    pub fn fps_now(&self, now: Instant) -> f32 {
        match self.last_frame {
            Some(t) if now.saturating_duration_since(t) <= Duration::from_secs(2) => self.fps,
            _ => 0.0,
        }
    }
}

/// One video packet for the decoder.
pub struct Packet {
    pub key: bool,
    pub reset: bool,
    pub data: Vec<u8>,
}

/// The stream's protocol (docs/PROTOCOL.md §3) without the network: what to
/// answer each message with, and which video packets go to the decoder.
pub struct Session {
    token: String,
    last_gen: Option<u16>,
    /// A packet was lost: only a keyframe may go to the decoder.
    need_key: bool,
    /// When a keyframe was last asked for while waiting for one.
    asked_at: Option<Instant>,
    /// The box accepted the token (`auth_ok`).
    authed: bool,
}

impl Session {
    pub fn new(token: String) -> Self {
        Self { token, last_gen: None, need_key: false, asked_at: None, authed: false }
    }

    /// Whether the box accepted the token. Before `auth_ok`, only the answers
    /// to the box go out (docs/PROTOCOL.md §3).
    pub fn authed(&self) -> bool {
        self.authed
    }

    /// A text message: the answer to send, or why the stream ends. Read with the
    /// box's own message types; one this app does not know is ignored (a newer box).
    pub fn text(&mut self, s: &mut Stats, t: &str) -> Result<Option<String>, String> {
        let Ok(c) = serde_json::from_str::<Control>(t) else { return Ok(None) };
        let reply = match c {
            Control::Hello { server_name, server_version, .. } => {
                s.server = format!("{server_name} {server_version}");
                s.version = server_version;
                // Of the connection before: this one says its own.
                (s.tune, s.controller, s.macros) = (None, None, vec![]);
                s.state = "Signing in…".into();
                Some(Control::Auth { token: self.token.clone() })
            }
            Control::AuthOk { user, role, .. } => {
                (s.user, s.role) = (user, role);
                s.state = "Connected".into();
                self.authed = true;
                log::info!("tapkvm: stream auth_ok, role {}", s.role);
                None
            }
            Control::AuthError { reason } => return Err(format!("sign-in refused: {reason}")),
            // Tried again: the box can still count the connection that this phone lost.
            Control::Kicked { reason } if reason.contains("full") => return Err(reason),
            Control::Kicked { reason } => return Err(format!("disconnected by the box: {reason}")),
            Control::Ping { t } => Some(Control::Pong { t }),
            Control::Addresses { addresses } => {
                let a = tapkvm_reach::route::private_addresses(&addresses);
                (s.said, s.also_learned) = (Some(a.clone()), Some(a));
                None
            }
            Control::Status { input, audio, viewers, .. } => {
                s.viewers = viewers;
                s.sends_sound = Some(!matches!(audio, AudioState::Disabled | AudioState::Unavailable));
                s.input = serde_json::to_value(input).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                None
            }
            Control::RestartNotice { seconds, reason, can_postpone } => {
                let told = Restart::told(seconds, &reason, can_postpone, Instant::now());
                s.restart_off = told.is_none() && s.restart.is_some();
                s.restart = told;
                None
            }
            Control::Config { video: Some(c), .. } => {
                s.video = format!("{} {}×{} {} fps {} kbit/s", c.codec, c.width, c.height, c.fps, c.bitrate_kbps);
                log::info!("tapkvm: config {}", s.video);
                None
            }
            Control::KvmState { available, note, controller, you, mode, macros } => {
                s.kvm = format!("available {available} you {you} mode {mode}");
                (s.kvm_available, s.you, s.kvm_note) = (available, you, note);
                (s.controller, s.mouse, s.macros) = (controller, mode, macros);
                None
            }
            Control::TuneOptions { quality, mouse, quality_auto, level, levels, .. } => {
                s.tune = Some(Tune { may_quality: quality, may_mouse: mouse, auto: quality_auto, level, levels });
                None
            }
            Control::TuneResult { message, .. } => {
                s.answer(message);
                None
            }
            Control::PowerResult { ok, message } => {
                s.answer(if ok { message } else { format!("Power: {message}") });
                None
            }
            Control::KvmTyped { typed, skipped, error } => {
                s.answer(match error {
                    Some(e) => format!("Not typed: {e}"),
                    None if skipped.is_empty() => format!("Typed {typed} characters"),
                    None => format!("Typed {typed} characters. The source's keyboard layout has no key for: {skipped}"),
                });
                None
            }
            _ => None,
        };
        Ok(reply.map(|c| c.to_json()))
    }

    /// A binary message: the video packet for the decoder, if any.
    pub fn binary(&mut self, s: &mut Stats, b: &[u8]) -> Option<Packet> {
        let (h, payload) = FrameHeader::decode(b).ok()?;
        s.bytes += b.len() as u64;
        match h.kind {
            MediaKind::Video => {
                s.frames_in += 1;
                let reset = h.flags & flags::DISCONTINUITY != 0 || self.last_gen.is_some_and(|g| g != h.generation);
                self.last_gen = Some(h.generation);
                if self.need_key && !h.is_keyframe() {
                    // It refers to the lost picture: the decoder would only smear it.
                    s.dropped += 1;
                    return None;
                }
                if h.is_keyframe() {
                    (self.need_key, self.asked_at) = (false, None);
                }
                Some(Packet { key: h.is_keyframe(), reset, data: payload.to_vec() })
            }
            MediaKind::Audio => {
                s.audio_packets += 1;
                None
            }
        }
    }

    /// The decoder could not take a packet (it fell behind) or could not decode one.
    pub fn lost(&mut self) {
        self.need_key = true;
    }

    /// A keyframe request to send now: while waiting for a keyframe, at most once a second.
    pub fn keyframe_request(&mut self, now: Instant) -> Option<String> {
        if !self.need_key || self.asked_at.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(1)) {
            return None;
        }
        self.asked_at = Some(now);
        Some(Control::RequestKeyframe.to_json())
    }
}

pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    pub seq: u64,
}

impl Stats {
    fn counters(&self) -> tapkvm_proto::report::Counters {
        tapkvm_proto::report::Counters {
            bytes: self.bytes,
            received: self.frames_in,
            shown: self.frames_decoded,
            dropped: self.dropped,
            errors: self.decode_errors,
            sound_gaps: self.sound_gaps,
        }
    }
    /// What is not a counter.
    fn complete(&self, r: tapkvm_proto::StreamReport) -> tapkvm_proto::StreamReport {
        tapkvm_proto::StreamReport {
            width: self.size.0 as u32,
            height: self.size.1 as u32,
            decode_ms: self.decode_ms,
            sound_buffer_ms: self.sound_buffer_ms,
            ..r
        }
    }
}

pub struct Live {
    pub frame: Arc<Mutex<Option<Frame>>>,
    pub stats: Arc<Mutex<Stats>>,
    pub send: tokio::sync::mpsc::UnboundedSender<String>,
}

impl Live {
    /// Send a control message to the box.
    pub fn control(&self, c: Control) {
        let _ = self.send.send(c.to_json());
    }
}

/// The box sends a ping every 5 s: after this long without a message the link is
/// dead, also when TCP reports nothing (as the desktop client).
const SILENT: Duration = Duration::from_secs(20);

fn no_data(silent: Duration) -> String {
    format!("no data from the box for {} s", silent.as_secs())
}

/// Send one message to the box. On a dead link this can wait for many minutes when the
/// buffers are full, and nothing is received while it waits: `until` ends the wait.
async fn send_text<S>(sink: &mut S, text: String, until: Instant, silent: Duration) -> Result<(), String>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let sent = tokio::time::timeout_at(until.into(), sink.send(Message::Text(text.into()))).await;
    sent.map_err(|_| no_data(silent))?.map_err(|e| e.to_string())
}

/// The error a connection ends with when the box answers on its own address again.
const MOVED_BACK: &str = "the box answers on its own network again";

/// The tunnel of the box leads to a box with another certificate, and the box does not answer
/// on this network. The desktop client shows its certificate warning then.
const WRONG_BOX: &str = "The internet address of this box leads to a box with another certificate. Nothing was sent to it. \
     If you are at home, check that the box is on. If not, check the tunnel in Cloudflare: each box needs its own.";

/// Ends the stream for good instead of trying again: the box refused the
/// token, sent this phone away, or showed another certificate.
fn gives_up(e: &str) -> bool {
    e.starts_with("sign-in refused") || e.starts_with("disconnected by the box") || e.contains("certificate")
}

/// How long to wait before attempt `n` (1, 1, 2, 4, 8 then 10 s), as the desktop client.
fn retry_in(n: u32) -> Duration {
    Duration::from_secs((1u64 << n.min(4).saturating_sub(1)).min(10))
}

/// The box's tunnel hostname, as its `/api/info` says (pinned; D159): `Some(None)` when
/// the box says that it has none, `None` when the box gave no good answer. Only an
/// answer may change the saved tunnel.
async fn tunnel_of(addr: &str, fp: &str) -> Option<Option<String>> {
    let (c, _) = https(Some(fp)).ok()?;
    let r = c.get(format!("https://{addr}/api/info")).send().await.ok()?.error_for_status().ok()?;
    let v: serde_json::Value = r.json().await.ok()?;
    v.get("protocol")?;
    Some(v["tunnel"].as_str().filter(|t| tapkvm_reach::tunnel_url(t).is_some()).map(str::to_string))
}

/// The stream to a box: on its own address, or through its tunnel when it does not
/// answer there and the tunnel reaches it (D159); back to its own address in the
/// background as soon as that answers again.
/// `also`: the other private addresses where the box can be (D192).
pub fn start(address: &str, fp: &str, tunnel: Option<String>, also: Vec<String>, token: String, out: impl Into<Output>) -> Live {
    start_with(address, fp, tunnel, also, token, out, SILENT)
}

/// [`start`] with the longest silence of the box to accept (shorter in tests).
fn start_with(
    address: &str,
    fp: &str,
    tunnel: Option<String>,
    also: Vec<String>,
    token: String,
    out: impl Into<Output>,
    silent: Duration,
) -> Live {
    let Output { sink, decoding, sound, recording } = out.into();
    let frame = Arc::new(Mutex::new(None::<Frame>));
    let stats = Arc::new(Mutex::new(Stats { state: "Connecting…".into(), started: Some(Instant::now()), ..Default::default() }));
    let (send, mut recv) = tokio::sync::mpsc::unbounded_channel::<String>();
    // Decoder thread: drops frames until the next keyframe when it falls behind.
    let (mut vtx, vrx) = video_queue::queue::<Packet>();
    // Set by the decoder when it needs a keyframe.
    let broken = Arc::new(AtomicBool::new(false));
    // What this phone can decode: for the box after `auth_ok`, and when it changes.
    let (info_tx, mut info) = tokio::sync::watch::channel(decoding.info(false));
    let about = decoding.clone();
    let player = Player::new(sink, decoding, frame.clone(), stats.clone(), broken.clone(), info_tx);
    std::thread::spawn(move || player.run(vrx));
    let sound = sound.play(stats.clone());
    let hp = host_port(address);
    let (mut tunnel, mut also) = (tunnel, also);
    let fp = fp.to_string();
    let st = stats.clone();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(r) => r,
            Err(e) => {
                st.lock().unwrap().state = e.to_string();
                return;
            }
        };
        let r: Result<(), String> = rt.block_on(async {
            let mut learned = false;
            let mut attempt: u32 = 0;
            loop {
                let started = Instant::now();
                // What the box said on the last connection, for this one too.
                if let Some(said) = st.lock().unwrap().said.take() {
                    also.retain(|a| !said.contains(a));
                    also.splice(0..0, said);
                }
                let (pinned, _) = tls::client_config(Some(&fp));
                tapkvm_reach::route::register(&hp, tunnel.as_deref(), pinned);
                tapkvm_reach::route::identify(&hp, &fp, &also);
                let (addr, way) = tapkvm_reach::route::address(&hp).await;
                // `Private` is also the answer when neither way reaches the box.
                if way == tapkvm_reach::route::Way::Private && tapkvm_reach::route::tunnel_mismatch(&hp).is_some() {
                    tapkvm_reach::route::forget(&hp);
                    return Err(WRONG_BOX.to_string());
                }
                if !learned
                    && way == tapkvm_reach::route::Way::Private
                    && let Some(t) = tunnel_of(&addr, &fp).await
                {
                    learned = true;
                    if t != tunnel {
                        st.lock().unwrap().tunnel_learned = Some(t.clone());
                        tunnel = t;
                        let (pinned, _) = tls::client_config(Some(&fp));
                        tapkvm_reach::route::register(&hp, tunnel.as_deref(), pinned);
                    }
                }
                st.lock().unwrap().route = way.label().to_string();
                let one: Result<(), String> = async {
                    let (cfg, _) = tls::client_config(Some(&fp));
                    let url = format!("wss://{addr}/api/stream");
                    let fut =
                        tokio_tungstenite::connect_async_tls_with_config(url, None, true, Some(tokio_tungstenite::Connector::Rustls(cfg)));
                    let (ws, _) = tokio::time::timeout(Duration::from_secs(10), fut)
                        .await
                        .map_err(|_| "connect timed out".to_string())?
                        .map_err(|e| e.to_string())?;
                    let (mut sink, mut stream) = ws.split();
                    let mut session = Session::new(token.clone());
                    let (mut described, mut meter) = (None, tapkvm_proto::report::Meter::default());
                    vtx.start();
                    recording.connected();
                    let back = async {
                        if way == tapkvm_reach::route::Way::Tunnel {
                            tapkvm_reach::route::wait_for_private(&hp).await
                        } else {
                            std::future::pending().await
                        }
                    };
                    tokio::pin!(back);
                    let mut last_rx = Instant::now();
                    loop {
                        tokio::select! {
                            _ = tokio::time::sleep_until((last_rx + silent).into()) => {
                                return Err(no_data(silent));
                            }
                            _ = &mut back => return Err(MOVED_BACK.to_string()),
                            m = stream.next() => {
                                let Some(m) = m else { return Err("the box closed the stream".into()) };
                                last_rx = Instant::now();
                                match m.map_err(|e| e.to_string())? {
                                    Message::Text(t) => {
                                        // The lock is let go before anything is sent (the decoder thread shares it).
                                        let before = session.authed();
                                        let reply = session.text(&mut st.lock().unwrap(), &t)?;
                                        if let Some(r) = reply {
                                            send_text(&mut sink, r, last_rx + silent, silent).await?;
                                        }
                                        if session.authed() && !before {
                                            let i = info.borrow_and_update().to_json();
                                            send_text(&mut sink, i, last_rx + silent, silent).await?;
                                        }
                                    }
                                    Message::Binary(b) => {
                                        // A full queue: the sound thread waits for its device.
                                        if let Some(p) = sound::packet(&b) {
                                            let _ = sound.try_send(p);
                                        }
                                        recording.packet(&b);
                                        if broken.swap(false, Ordering::Relaxed) {
                                            session.lost();
                                        }
                                        // The details of this device, if the person allows it (D259).
                                        let share = about.share.load(Ordering::Relaxed);
                                        let now = || {
                                            let playing = st.lock().unwrap().decoder.clone();
                                            (!playing.is_empty()).then(|| about.about(&playing))
                                        };
                                        if session.authed()
                                            && let Some(c) = Control::client_info(&mut described, share, now)
                                        {
                                            send_text(&mut sink, c.to_json(), last_rx + silent, silent).await?;
                                        }
                                        let (packet, report) = {
                                            let mut s = st.lock().unwrap();
                                            let before = s.frames_in;
                                            let packet = session.binary(&mut s, &b);
                                            if s.frames_in > before {
                                                meter.packet(Instant::now());
                                            }
                                            (packet, meter.report(Instant::now(), share && session.authed(), s.counters()).map(|r| s.complete(r)))
                                        };
                                        // The last ten seconds, with the same consent (D262).
                                        if let Some(r) = report {
                                            send_text(&mut sink, Control::StreamReport(r).to_json(), last_rx + silent, silent).await?;
                                        }
                                        if let Some(pk) = packet {
                                            if pk.reset {
                                                vtx.start();
                                            }
                                            if vtx.try_send(pk).is_err() {
                                                st.lock().unwrap().dropped += 1;
                                                session.lost();
                                            }
                                        }
                                        if let Some(r) = session.keyframe_request(Instant::now()) {
                                            send_text(&mut sink, r, last_rx + silent, silent).await?;
                                        }
                                    }
                                    Message::Close(_) => return Err("the box closed the stream".into()),
                                    _ => {}
                                }
                            }
                            // Only after `auth_ok`: the first one goes out with that.
                            Ok(()) = info.changed(), if session.authed() => {
                                let i = info.borrow_and_update().to_json();
                                send_text(&mut sink, i, last_rx + silent, silent).await?;
                            }
                            out = recv.recv() => {
                                let Some(out) = out else { return Ok(()) };
                                // Input from before auth_ok is dropped: the box refuses a stream
                                // that sends it, and it was meant for a picture not shown yet.
                                if !session.authed() {
                                    continue;
                                }
                                send_text(&mut sink, out, last_rx + silent, silent).await?;
                            }
                        }
                    }
                }
                .await;
                // The box tells it again on the next connection.
                st.lock().unwrap().restart = None;
                match one {
                    Err(e) if e == MOVED_BACK => {
                        log::info!("tapkvm: back on the box's own network");
                        st.lock().unwrap().state = "Connecting…".into();
                    }
                    Err(e) if gives_up(&e) => {
                        tapkvm_reach::route::forget(&hp);
                        return Err(e);
                    }
                    Err(e) => {
                        // As the desktop client does: look again (the private network,
                        // else the tunnel) and try again with backoff until the user leaves.
                        tapkvm_reach::route::forget(&hp);
                        if started.elapsed() > Duration::from_secs(30) {
                            attempt = 0;
                        }
                        attempt += 1;
                        let wait = retry_in(attempt);
                        log::info!("tapkvm: stream lost ({e}). Trying again in {}s", wait.as_secs());
                        {
                            let mut s = st.lock().unwrap();
                            s.state = format!("Connection lost ({e}): trying again in {} s", wait.as_secs());
                            s.kvm_available = false;
                            s.you = false;
                        }
                        let sleep = tokio::time::sleep(wait);
                        tokio::pin!(sleep);
                        loop {
                            tokio::select! {
                                _ = &mut sleep => break,
                                out = recv.recv() => if out.is_none() { return Ok(()) },
                            }
                        }
                        st.lock().unwrap().state = "Connecting…".into();
                    }
                    Ok(()) => return Ok(()),
                }
            }
        });
        let why = match r {
            Err(e) => e,
            Ok(()) => "The box ended the stream".into(),
        };
        log::info!("tapkvm: stream ended: {why}");
        ended(&mut st.lock().unwrap_or_else(|e| e.into_inner()), why);
    });
    Live { frame, stats, send }
}
