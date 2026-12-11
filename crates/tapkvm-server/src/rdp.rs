//! Remote Desktop (RDP) server (DECISIONS.md D65).
//!
//! Lets Windows Remote Desktop, the Mac "Windows App", Remmina or FreeRDP show
//! the HDMI picture and, for users allowed to, control the source with the
//! existing USB keyboard/mouse (D44). Built on IronRDP:
//!
//! * **Security: TLS mode.** The connection is TLS (same certificate and cipher
//!   order as the admin page, D59). Sign-in is checked by TapKVM itself with the
//!   same rules as the admin page: rate limits, the slow password check, and
//!   — for accounts with an authenticator — the 6-digit code typed **after the
//!   password** in the RDP password box (`password123456`). Clients warn that
//!   the server "doesn't support NLA"; that is expected (NLA is a
//!   Windows-domain method).
//! * **Who may connect:** the `rdp.connect` permission (built-in group
//!   "Remote desktop user", Operator, Administrator). Controlling also needs
//!   `kvm.control` and remote control turned on; otherwise the session is
//!   view-only. Rechecked every few seconds: disabling the user, removing the
//!   permission or turning RDP off ends the session.
//! * **Picture:** the H.264 stream the encoder already makes is passed through
//!   unchanged as RDP "AVC420" graphics (no extra CPU on the Pi). Clients
//!   without H.264 graphics support (some phone apps) see no picture.
//! * **One connection at a time** (IronRDP serves connections in turn; the Pi
//!   has one encoder anyway). Session length follows `session.max_hours`.
//! * Every sign-in, refusal and disconnect is in the audit trail
//!   (`rdp.login`, `rdp.end`).
//!
//! Settings: `rdp.enabled` (off by default), `rdp.port` (3389). Both are
//! security settings (root on the CLI, elevation on the admin page).

use crate::app::App;
use crate::perm::Perm;
use ironrdp_server::{
    BitmapUpdate, CredentialDecision, CredentialValidationError, CredentialValidator, Credentials, DesktopSize, DisplayUpdate,
    KeyboardEvent, MouseEvent, RdpServer, RdpServerDisplay, RdpServerDisplayUpdates, RdpServerInputHandler, ServerEvent, ServerEventSender,
};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tracing::{info, warn};

pub const DEFAULT_PORT: u16 = 3389;
/// A connection must finish signing in within this time.
pub const SIGN_IN_LIMIT: Duration = Duration::from_secs(30);

/// The address RDP listens on: `server.bind` from the config, like HTTPS.
fn bind_addr(bind: &str) -> std::net::IpAddr {
    bind.parse().unwrap_or(std::net::IpAddr::from([0, 0, 0, 0]))
}

/// Who signed in on the current connection (one at a time).
#[derive(Debug, Clone)]
struct Who {
    user_id: i64,
    username: String,
    ip: String,
    /// May control the source (kvm.control); checked again before every take.
    control: bool,
}

#[derive(Default)]
struct Shared {
    who: Mutex<Option<Who>>,
    /// Address of the connection being signed in (set on accept).
    peer: Mutex<Option<SocketAddr>>,
    /// When the current connection was accepted; cleared when it ends.
    accepted_at: Mutex<Option<std::time::Instant>>,
    events: Mutex<Option<mpsc::UnboundedSender<ServerEvent>>>,
    /// Client negotiated H.264 graphics and is ready for frames.
    gfx_ready: AtomicBool,
    /// Counts connections. A pump that is still waiting for a sign-in stops
    /// when a newer connection has started (its own is gone).
    generation: std::sync::atomic::AtomicU64,
}

impl Shared {
    fn quit(&self, why: &str) {
        if let Some(tx) = self.events.lock().unwrap().as_ref() {
            let _ = tx.send(ServerEvent::Quit(why.into()));
        }
    }
}

pub fn enabled(app: &App) -> bool {
    app.setting_bool("rdp.enabled", false)
}

pub fn port(app: &App) -> u16 {
    app.db.setting("rdp.port").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_PORT)
}

/// Start the RDP thread. IronRDP's server isn't `Send`, so it runs on its own
/// thread with a single-threaded runtime (one connection at a time anyway).
pub fn start(app: Arc<App>) {
    let r = std::thread::Builder::new().name("rdp".into()).spawn(move || {
        match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt.block_on(run(app)),
            Err(e) => warn!("Remote Desktop: no runtime: {e}"),
        }
    });
    if let Err(e) = r {
        warn!("Remote Desktop: can't start its thread: {e}");
    }
}

/// Run the RDP server while `rdp.enabled` is on; restart it when the port or
/// certificate changes.
async fn run(app: Arc<App>) {
    loop {
        if !enabled(&app) {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        }
        let port = port(&app);
        let shared = Arc::new(Shared::default());
        let mut server = match build(&app, port, shared.clone()) {
            Ok(s) => s,
            Err(e) => {
                warn!("Remote Desktop: can't start on port {port}: {e:#}");
                tokio::time::sleep(Duration::from_secs(30)).await;
                continue;
            }
        };
        info!("Remote Desktop listening on port {port} (TLS)");
        // Stop the server when RDP is turned off or the port changes.
        let watch = {
            let (app, shared) = (app.clone(), shared.clone());
            let tx = server.event_sender().clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    if !enabled(&app) || crate::rdp::port(&app) != port {
                        shared.quit("Remote Desktop turned off");
                        // Twice: once for an open connection, once for the accept loop.
                        let _ = tx.send(ServerEvent::Quit("settings changed".into()));
                        let _ = tx.send(ServerEvent::Quit("settings changed".into()));
                        return;
                    }
                }
            })
        };
        // One connection at a time (D65): a client that connects and never
        // finishes signing in would hold the only slot. Dropping the run
        // future closes that connection; the loop then listens again.
        let stalled = {
            let shared = shared.clone();
            async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let waiting = shared.accepted_at.lock().unwrap().is_some_and(|t| t.elapsed() > SIGN_IN_LIMIT);
                    if waiting && shared.who.lock().unwrap().is_none() {
                        return *shared.peer.lock().unwrap();
                    }
                }
            }
        };
        tokio::select! {
            r = server.run() => {
                if let Err(e) = r {
                    warn!("Remote Desktop stopped: {e:#}");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
            peer = stalled => {
                let ip = peer.map(|p| p.ip().to_string()).unwrap_or_default();
                app.login_ip.fail(&ip);
                crate::api::audit(&app, "-", &ip, "rdp.login", "", &format!("failed: no sign-in within {} s, connection dropped", SIGN_IN_LIMIT.as_secs()));
            }
        }
        watch.abort();
    }
}

fn build(app: &Arc<App>, port: u16, shared: Arc<Shared>) -> anyhow::Result<RdpServer> {
    let order = crate::tls_server::CipherOrder::parse(&app.db.setting("tls.cipher_order")?.unwrap_or_default())
        .unwrap_or(crate::tls_server::CipherOrder::Auto);
    let d = &app.cfg.server.data_dir;
    let mut tls = crate::tls_server::server_config(&d.join("cert.pem"), &d.join("key.pem"), order)?;
    tls.alpn_protocols.clear();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
    let size = desktop_size(app);
    let server = RdpServer::builder()
        .with_addr(SocketAddr::new(bind_addr(&app.cfg.server.bind), port))
        .with_tls(acceptor)
        .with_input_handler(Input { app: app.clone(), shared: shared.clone(), buttons: 0, x: 0.5, y: 0.5 })
        .with_display_handler(Display { size })
        .with_gfx_factory(Some(Box::new(Gfx { app: app.clone(), shared: shared.clone(), handle: Mutex::new(None) })))
        .with_credential_validator(Some(Arc::new(Validator { app: app.clone(), shared: shared.clone() })))
        .with_connection_handler(Some(Box::new(Conn { app: app.clone(), shared })))
        .build();
    Ok(server)
}

fn desktop_size(app: &App) -> DesktopSize {
    let (w, h) = app.hub.video_config().map(|v| (v.width as u16, v.height as u16)).unwrap_or((1280, 720));
    DesktopSize { width: w.max(64), height: h.max(64) }
}

// --------------------------------------------------------------- sign-in

struct Validator {
    app: Arc<App>,
    shared: Arc<Shared>,
}

/// Split `password` + 6-digit authenticator code (D65). Only used for accounts
/// that have an authenticator.
fn split_code(pw: &str) -> Option<(&str, &str)> {
    let n = pw.len();
    (n > 6 && pw.is_char_boundary(n - 6) && pw[n - 6..].bytes().all(|b| b.is_ascii_digit())).then(|| (&pw[..n - 6], &pw[n - 6..]))
}

impl Validator {
    async fn check(&self, c: &Credentials) -> Result<Who, &'static str> {
        let app = &self.app;
        let ip = self.shared.peer.lock().unwrap().map(|p| p.ip().to_string()).unwrap_or_default();
        let name = c.username.trim();
        // Accounts with an authenticator type the code after the password.
        let has_totp = app.db.user_by_name(name).ok().flatten().is_some_and(|u| u.totp_enabled);
        let (pw, code) = match (has_totp, split_code(&c.password)) {
            (true, Some((p, k))) => (p, Some(k)),
            (true, None) => {
                // Run the same slow password check anyway: the answer must take
                // as long, and count against the limiter, as any other wrong
                // sign-in, or timing would show which accounts have an authenticator.
                let _ = crate::api::check_password(app, name, &c.password, &ip).await;
                app.login_ip.fail(&ip);
                crate::api::audit(app, name, &ip, "rdp.login", "", "failed: authenticator code missing");
                return Err("code missing");
            }
            (false, _) => (c.password.as_str(), None),
        };
        // Same checks as the admin page: rate limits, slow hash, audit on failure.
        let user = match crate::api::check_password(app, name, pw, &ip).await {
            Ok(u) => u,
            Err(_) => {
                crate::api::audit(app, name, &ip, "rdp.login", "", "failed: wrong username or password");
                return Err("password");
            }
        };
        if let Some(code) = code
            && crate::api::check_totp(app, user.id, code, &ip).is_err()
        {
            crate::api::audit(app, &user.username, &ip, "rdp.login", "", "failed: wrong authenticator code");
            return Err("code");
        }
        let perms = app.db.user_perms(user.id).unwrap_or_default();
        if user.disabled || !perms.contains(&Perm::RdpConnect) {
            crate::api::audit(app, &user.username, &ip, "rdp.login", "", "refused: no Remote Desktop permission");
            return Err("permission");
        }
        crate::api::audit(app, &user.username, &ip, "rdp.login", "", "ok");
        Ok(Who { user_id: user.id, username: user.username, ip, control: perms.contains(&Perm::KvmControl) })
    }
}

#[async_trait::async_trait]
impl CredentialValidator for Validator {
    async fn validate(&self, c: &Credentials) -> Result<CredentialDecision, CredentialValidationError> {
        match self.check(c).await {
            Ok(who) => {
                *self.shared.who.lock().unwrap() = Some(who);
                Ok(CredentialDecision::Accept)
            }
            Err(_) => Ok(CredentialDecision::Reject),
        }
    }
}

// ------------------------------------------------------- connection life

struct Conn {
    app: Arc<App>,
    shared: Arc<Shared>,
}

impl ironrdp_server::ConnectionHandler for Conn {
    fn on_accept(&mut self, peer: SocketAddr) -> bool {
        // Same address limiter as the admin page sign-in.
        if !self.app.login_ip.allowed(&peer.ip().to_string()) {
            return false;
        }
        // Home network and VPN addresses only, like RTSP (D43): RDP has no NLA
        // and must never answer the internet, even behind a mistaken port forward.
        if !crate::ha::is_local(peer.ip()) {
            crate::api::audit(&self.app, "-", &peer.ip().to_string(), "rdp.login", "", "failed: not a local or VPN address");
            return false;
        }
        *self.shared.accepted_at.lock().unwrap() = Some(std::time::Instant::now());
        *self.shared.peer.lock().unwrap() = Some(peer);
        *self.shared.who.lock().unwrap() = None;
        self.shared.gfx_ready.store(false, Ordering::Relaxed);
        true
    }

    fn on_disconnected(
        &mut self,
        _peer: SocketAddr,
        duration: Duration,
        error: Option<&anyhow::Error>,
    ) -> ironrdp_server::PostConnectionAction {
        if let Some(w) = self.shared.who.lock().unwrap().take() {
            let why = error.map(|e| format!("{e:#}")).unwrap_or_else(|| "closed".into());
            crate::api::audit(&self.app, &w.username, &w.ip, "rdp.end", &format!("after {}s: {why}", duration.as_secs()), "ok");
        }
        self.shared.gfx_ready.store(false, Ordering::Relaxed);
        *self.shared.accepted_at.lock().unwrap() = None;
        ironrdp_server::PostConnectionAction::Continue
    }
}

// ----------------------------------------------------------------- picture

/// The classic display path stays empty: the picture goes over H.264 graphics.
struct Display {
    size: DesktopSize,
}

struct NoUpdates;

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for NoUpdates {
    async fn next_update(&mut self) -> anyhow::Result<Option<DisplayUpdate>> {
        std::future::pending::<()>().await;
        Ok(None)
    }
}

#[async_trait::async_trait]
impl RdpServerDisplay for Display {
    async fn size(&mut self) -> DesktopSize {
        self.size
    }
    async fn updates(&mut self) -> anyhow::Result<Box<dyn RdpServerDisplayUpdates>> {
        Ok(Box::new(NoUpdates))
    }
}

#[allow(dead_code)] // keeps the import list honest if bitmap fallback is added
fn _bitmap_type(_: BitmapUpdate) {}

struct Gfx {
    app: Arc<App>,
    shared: Arc<Shared>,
    handle: Mutex<Option<ironrdp_server::GfxServerHandle>>,
}

impl ServerEventSender for Gfx {
    fn set_sender(&mut self, sender: mpsc::UnboundedSender<ServerEvent>) {
        *self.shared.events.lock().unwrap() = Some(sender);
    }
}

struct GfxReady(Arc<Shared>);

impl ironrdp_egfx::server::GraphicsPipelineHandler for GfxReady {
    fn capabilities_advertise(&mut self, _caps: &ironrdp_egfx::pdu::CapabilitiesAdvertisePdu) {}

    fn on_ready(&mut self, negotiated: &ironrdp_egfx::pdu::CapabilitySet) {
        info!("Remote Desktop: graphics ready ({negotiated:?})");
        self.0.gfx_ready.store(true, Ordering::Relaxed);
    }
}

impl ironrdp_server::GfxServerFactory for Gfx {
    fn build_gfx_handler(&self) -> Box<dyn ironrdp_egfx::server::GraphicsPipelineHandler> {
        Box::new(GfxReady(self.shared.clone()))
    }

    fn build_server_with_handle(&self) -> Option<(ironrdp_server::GfxDvcBridge, ironrdp_server::GfxServerHandle)> {
        let server = ironrdp_egfx::server::GraphicsPipelineServer::new(self.build_gfx_handler());
        let handle: ironrdp_server::GfxServerHandle = Arc::new(Mutex::new(server));
        *self.handle.lock().unwrap() = Some(handle.clone());
        // One pump per connection: hub frames -> AVC420 -> client.
        let generation = self.shared.generation.fetch_add(1, Ordering::SeqCst) + 1;
        tokio::spawn(pump(self.app.clone(), self.shared.clone(), handle.clone(), generation));
        Some((ironrdp_server::GfxDvcBridge::new(handle.clone()), handle))
    }
}

/// Forward the encoder's H.264 to the client until the connection ends, and
/// enforce the session rules (permission, user enabled, session length,
/// kicks from the admin page).
async fn pump(app: Arc<App>, shared: Arc<Shared>, gfx: ironrdp_server::GfxServerHandle, generation: u64) {
    // Wait for sign-in, but not forever: a connection that is opened and
    // dropped before signing in must not leave a task behind that would wake
    // up as an extra viewer when somebody else signs in later.
    let waiting_since = Instant::now();
    let who = loop {
        if shared.generation.load(Ordering::SeqCst) != generation || waiting_since.elapsed() > SIGN_IN_WAIT {
            return;
        }
        if let Some(w) = shared.who.lock().unwrap().clone() {
            break w;
        }
        if shared.events.lock().unwrap().as_ref().is_some_and(|t| t.is_closed()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let viewer = app.hub.register(who.username.clone(), None, "Remote Desktop".into(), "rdp".into(), who.ip.clone());
    *KVM_VIEWER.lock().unwrap() = Some(viewer.id);
    let started = Instant::now();
    let max = Duration::from_secs(crate::sessions_cfg::SessionTimes::load(&app).max_hours as u64 * 3600);
    // Remote control if allowed and available; otherwise view-only.
    if who.control {
        match app.kvm.take(&app, viewer.id, &who.username, &who.ip) {
            Ok(_) => info!("Remote Desktop: {} has remote control", who.username),
            Err(e) => info!("Remote Desktop: {} is view-only ({e})", who.username),
        }
    }
    let (gop, mut rx) = app.hub.subscribe();
    let mut surface: Option<(u16, u16, u16)> = None; // id, w, h
    let mut need_key = true;
    let mut recheck = tokio::time::interval(Duration::from_secs(5));
    let mut pending: std::collections::VecDeque<Arc<crate::hub::Media>> = gop.into_iter().collect();
    let end = loop {
        let m = if let Some(m) = pending.pop_front() {
            m
        } else {
            tokio::select! {
                r = rx.recv() => match r {
                    Ok(m) => m,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => { need_key = true; continue; }
                    Err(_) => break "server stopping".to_string(),
                },
                _ = viewer.kick.notified() => break "ended from the admin page".into(),
                _ = recheck.tick() => {
                    if let Some(why) = still_allowed(&app, &who, started, max) {
                        break why;
                    }
                    // Remote control ends when its permission is taken away; watching goes on.
                    if who.control
                        && !app.db.user_perms(who.user_id).unwrap_or_default().contains(&Perm::KvmControl)
                        && app.kvm.release(&app, Some(viewer.id), "remote-control permission removed")
                    {
                        info!("Remote Desktop: {} lost the remote-control permission", who.username);
                    }
                    if shared.events.lock().unwrap().as_ref().is_none_or(|t| t.is_closed()) {
                        break "client disconnected".into();
                    }
                    continue;
                }
            }
        };
        if m.kind != tapkvm_proto::MediaKind::Video || !shared.gfx_ready.load(Ordering::Relaxed) {
            continue;
        }
        if need_key && !m.keyframe {
            continue;
        }
        let Ok((hdr, h264)) = tapkvm_proto::FrameHeader::decode(&m.msg) else { continue };
        let Some(cfg) = app.hub.video_config() else { continue };
        let (w, h) = (cfg.width as u16, cfg.height as u16);
        let messages = {
            let mut g = gfx.lock().unwrap();
            if surface.is_none_or(|(_, sw, sh)| sw != w || sh != h) {
                if let Some((id, _, _)) = surface.take() {
                    g.delete_surface(id);
                }
                match g.create_surface(w, h) {
                    Some(id) => {
                        g.map_surface_to_output(id, 0, 0);
                        surface = Some((id, w, h));
                    }
                    None => continue,
                }
            }
            let Some(channel) = g.channel_id() else { continue };
            let (id, _, _) = surface.unwrap();
            let region = ironrdp_egfx::pdu::Avc420Region::full_frame(w, h, 22);
            let sent = g.send_avc420_frame(id, h264, &[region], (hdr.pts_us / 1000) as u32);
            // A dropped frame breaks the chain of P-frames: wait for a keyframe.
            need_key = sent.is_none();
            ironrdp_dvc::encode_dvc_messages(channel, g.drain_output(), ironrdp_svc::ChannelFlags::empty()).unwrap_or_default()
        };
        if !messages.is_empty() {
            let tx = shared.events.lock().unwrap().clone();
            if let Some(tx) = tx {
                let _ = tx.send(ServerEvent::Egfx(ironrdp_server::EgfxServerMessage::SendMessages { messages }));
            }
        }
    };
    app.kvm.release(&app, Some(viewer.id), "Remote Desktop session ended");
    *KVM_VIEWER.lock().unwrap() = None;
    app.hub.unregister(viewer.id);
    info!("Remote Desktop: {} disconnected ({end})", who.username);
    shared.quit(&end);
}

/// How long a connection may take from its first packet to a finished sign-in.
const SIGN_IN_WAIT: Duration = Duration::from_secs(120);

/// `None` while the session may continue, else why it must end.
fn still_allowed(app: &App, who: &Who, started: Instant, max: Duration) -> Option<String> {
    if !enabled(app) {
        return Some("Remote Desktop turned off".into());
    }
    if started.elapsed() >= max {
        return Some("session time limit reached".into());
    }
    match app.db.user_by_id(who.user_id) {
        Ok(Some(u)) if !u.disabled => {}
        _ => return Some("account disabled or removed".into()),
    }
    if !app.db.user_perms(who.user_id).unwrap_or_default().contains(&Perm::RdpConnect) {
        return Some("Remote Desktop permission removed".into());
    }
    None
}

// ------------------------------------------------------------------- input

/// Viewer id of the RDP session for remote control (set by the pump).
static KVM_VIEWER: Mutex<Option<u64>> = Mutex::new(None);

struct Input {
    app: Arc<App>,
    shared: Arc<Shared>,
    buttons: u8,
    x: f32,
    y: f32,
}

impl Input {
    fn viewer(&self) -> Option<u64> {
        self.shared.who.lock().unwrap().as_ref()?;
        *KVM_VIEWER.lock().unwrap()
    }
    fn pointer(&mut self, wheel: i8) {
        if let Some(v) = self.viewer() {
            self.app.kvm.pointer(&self.app, v, self.x, self.y, self.buttons, wheel);
        }
    }
}

impl RdpServerInputHandler for Input {
    fn keyboard(&mut self, event: KeyboardEvent) {
        let Some(v) = self.viewer() else { return };
        let (code, extended, down) = match event {
            KeyboardEvent::Pressed { code, extended } => (code, extended, true),
            KeyboardEvent::Released { code, extended } => (code, extended, false),
            // Characters typed by phone keyboards: not mapped yet (scancodes cover desktops).
            _ => return,
        };
        if let Some(name) = scancode_to_code(code, extended) {
            self.app.kvm.key(&self.app, v, name, down);
        }
    }

    fn mouse(&mut self, event: MouseEvent) {
        let size = desktop_size(&self.app);
        let bit = |b: &mut u8, m: u8, on: bool| if on { *b |= m } else { *b &= !m };
        match event {
            MouseEvent::Move { x, y } => {
                self.x = x as f32 / size.width.max(1) as f32;
                self.y = y as f32 / size.height.max(1) as f32;
                self.pointer(0);
            }
            MouseEvent::LeftPressed => {
                bit(&mut self.buttons, 1, true);
                self.pointer(0)
            }
            MouseEvent::LeftReleased => {
                bit(&mut self.buttons, 1, false);
                self.pointer(0)
            }
            MouseEvent::RightPressed => {
                bit(&mut self.buttons, 2, true);
                self.pointer(0)
            }
            MouseEvent::RightReleased => {
                bit(&mut self.buttons, 2, false);
                self.pointer(0)
            }
            MouseEvent::MiddlePressed => {
                bit(&mut self.buttons, 4, true);
                self.pointer(0)
            }
            MouseEvent::MiddleReleased => {
                bit(&mut self.buttons, 4, false);
                self.pointer(0)
            }
            MouseEvent::VerticalScroll { value } => self.pointer(if value > 0 {
                1
            } else if value < 0 {
                -1
            } else {
                0
            }),
            MouseEvent::RelMove { x, y } => {
                if let Some(v) = self.viewer() {
                    let c = |n: i32| n.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
                    self.app.kvm.move_by(&self.app, v, c(x), c(y), self.buttons, 0);
                }
            }
            _ => {}
        }
    }
}

/// RDP keyboard scancode (PC set 1) → the key code names `kvm.rs` understands
/// (the browser's `KeyboardEvent.code`).
pub fn scancode_to_code(sc: u8, extended: bool) -> Option<&'static str> {
    const DIGITS: [&str; 10] = ["Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8", "Digit9", "Digit0"];
    const QP: [&str; 10] = ["KeyQ", "KeyW", "KeyE", "KeyR", "KeyT", "KeyY", "KeyU", "KeyI", "KeyO", "KeyP"];
    const AL: [&str; 9] = ["KeyA", "KeyS", "KeyD", "KeyF", "KeyG", "KeyH", "KeyJ", "KeyK", "KeyL"];
    const ZM: [&str; 7] = ["KeyZ", "KeyX", "KeyC", "KeyV", "KeyB", "KeyN", "KeyM"];
    const F1_10: [&str; 10] = ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10"];
    Some(match (sc, extended) {
        (0x01, _) => "Escape",
        (0x02..=0x0B, _) => DIGITS[(sc - 0x02) as usize],
        (0x0C, _) => "Minus",
        (0x0D, _) => "Equal",
        (0x0E, _) => "Backspace",
        (0x0F, _) => "Tab",
        (0x10..=0x19, _) => QP[(sc - 0x10) as usize],
        (0x1A, _) => "BracketLeft",
        (0x1B, _) => "BracketRight",
        (0x1C, false) => "Enter",
        (0x1C, true) => "NumpadEnter",
        (0x1D, false) => "ControlLeft",
        (0x1D, true) => "ControlRight",
        (0x1E..=0x26, _) => AL[(sc - 0x1E) as usize],
        (0x27, _) => "Semicolon",
        (0x28, _) => "Quote",
        (0x29, _) => "Backquote",
        (0x2A, _) => "ShiftLeft",
        (0x2B, _) => "Backslash",
        (0x2C..=0x32, _) => ZM[(sc - 0x2C) as usize],
        (0x33, _) => "Comma",
        (0x34, _) => "Period",
        (0x35, false) => "Slash",
        (0x35, true) => "NumpadDivide",
        (0x36, _) => "ShiftRight",
        (0x37, false) => "NumpadMultiply",
        (0x37, true) => "PrintScreen",
        (0x38, false) => "AltLeft",
        (0x38, true) => "AltRight",
        (0x39, _) => "Space",
        (0x3A, _) => "CapsLock",
        (0x3B..=0x44, _) => F1_10[(sc - 0x3B) as usize],
        (0x45, _) => "NumLock",
        (0x46, _) => "ScrollLock",
        (0x47, false) => "Numpad7",
        (0x47, true) => "Home",
        (0x48, false) => "Numpad8",
        (0x48, true) => "ArrowUp",
        (0x49, false) => "Numpad9",
        (0x49, true) => "PageUp",
        (0x4A, _) => "NumpadSubtract",
        (0x4B, false) => "Numpad4",
        (0x4B, true) => "ArrowLeft",
        (0x4C, _) => "Numpad5",
        (0x4D, false) => "Numpad6",
        (0x4D, true) => "ArrowRight",
        (0x4E, _) => "NumpadAdd",
        (0x4F, false) => "Numpad1",
        (0x4F, true) => "End",
        (0x50, false) => "Numpad2",
        (0x50, true) => "ArrowDown",
        (0x51, false) => "Numpad3",
        (0x51, true) => "PageDown",
        (0x52, false) => "Numpad0",
        (0x52, true) => "Insert",
        (0x53, false) => "NumpadDecimal",
        (0x53, true) => "Delete",
        (0x56, _) => "IntlBackslash",
        (0x57, _) => "F11",
        (0x58, _) => "F12",
        (0x5B, true) => "MetaLeft",
        (0x5C, true) => "MetaRight",
        (0x5D, true) => "ContextMenu",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{ADMIN_PW, VIEWER_PW, test_app};

    fn validator(app: &Arc<App>) -> Validator {
        let shared = Arc::new(Shared::default());
        *shared.peer.lock().unwrap() = Some("192.168.1.50:50000".parse().unwrap());
        Validator { app: app.clone(), shared }
    }

    fn creds(user: &str, pw: &str) -> Credentials {
        Credentials { username: user.into(), password: pw.into(), domain: None }
    }

    fn last_audit(app: &App) -> String {
        let e = app.db.audit_list(1, None, "").unwrap().remove(0);
        format!("{} {} {} {}", e.actor, e.action, e.ip, e.result)
    }

    /// RDP uses the admin page's sign-in rules (D65): same password check,
    /// the permission, and every outcome in the audit trail.
    #[tokio::test]
    async fn sign_in_needs_the_password_and_the_permission() {
        let (app, _rx) = test_app();
        let v = validator(&app);
        let who = v.check(&creds("admin", ADMIN_PW)).await.unwrap_or_else(|e| panic!("{e}"));
        assert!(who.control, "an administrator may also control");
        assert_eq!(who.ip, "192.168.1.50");
        assert_eq!(last_audit(&app), "admin rdp.login 192.168.1.50 ok");
        assert_eq!(v.check(&creds(" admin ", ADMIN_PW)).await.map(|w| w.username).unwrap(), "admin", "spaces around the name are ignored");
        assert_eq!(v.check(&creds("admin", "wrong-password")).await.err(), Some("password"));
        assert!(last_audit(&app).contains("failed: wrong username or password"));
        assert_eq!(v.check(&creds("nobody", ADMIN_PW)).await.err(), Some("password"), "unknown accounts look the same");
        // A watch-only account has no Remote Desktop permission.
        assert_eq!(v.check(&creds("viewer", VIEWER_PW)).await.err(), Some("permission"));
        assert!(last_audit(&app).contains("refused: no Remote Desktop permission"));
    }

    /// An account with an authenticator types the code after the password:
    /// RDP is not a way around the second factor, and a code works once.
    #[tokio::test]
    async fn accounts_with_an_authenticator_need_the_code() {
        let (app, _rx) = test_app();
        let v = validator(&app);
        let id = app.db.user_by_name("admin").unwrap().unwrap().id;
        let secret = crate::totp::generate_secret();
        app.db.set_totp(id, Some(&secret), true).unwrap();
        let code = crate::totp::code_at(&secret, crate::db::unix_now() as u64).unwrap();
        let wrong = if code == "000000" { "111111" } else { "000000" };
        assert_eq!(v.check(&creds("admin", ADMIN_PW)).await.err(), Some("code missing"));
        assert!(last_audit(&app).contains("authenticator code missing"));
        assert_eq!(v.check(&creds("admin", &format!("{ADMIN_PW}{wrong}"))).await.err(), Some("code"));
        assert_eq!(
            v.check(&creds("admin", &format!("wrong-password{code}"))).await.err(),
            Some("password"),
            "the code alone is not enough"
        );
        assert!(v.check(&creds("admin", &format!("{ADMIN_PW}{code}"))).await.is_ok());
        assert_eq!(v.check(&creds("admin", &format!("{ADMIN_PW}{code}"))).await.err(), Some("code"), "a code works once");
    }

    #[test]
    fn listens_on_the_configured_address() {
        assert_eq!(bind_addr("127.0.0.1").to_string(), "127.0.0.1");
        assert_eq!(bind_addr("::").to_string(), "::");
        assert_eq!(bind_addr("").to_string(), "0.0.0.0", "unset or unreadable: all IPv4 addresses, as before");
    }

    #[test]
    fn every_scancode_maps_to_a_known_key() {
        let mut n = 0;
        for sc in 0..=0x7F {
            for ext in [false, true] {
                if let Some(code) = scancode_to_code(sc, ext) {
                    n += 1;
                    assert!(
                        crate::kvm::usage(code).is_some() || crate::kvm::modifier_bit(code).is_some(),
                        "{sc:#x} ext={ext} -> {code} unknown to kvm.rs"
                    );
                }
            }
        }
        assert!(n > 100, "{n}");
        assert_eq!(scancode_to_code(0x1E, false), Some("KeyA"));
        assert_eq!(scancode_to_code(0x48, true), Some("ArrowUp"));
        assert_eq!(scancode_to_code(0x48, false), Some("Numpad8"));
    }

    #[test]
    fn password_and_code() {
        assert_eq!(split_code("hunter2123456"), Some(("hunter2", "123456")));
        assert_eq!(split_code("123456"), None, "a code alone is not enough");
        assert_eq!(split_code("hunter2"), None);
        assert_eq!(split_code("pässwörd654321"), Some(("pässwörd", "654321")));
    }
}
