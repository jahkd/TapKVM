//! Remote Desktop (RDP) server (DECISIONS.md D65).
//!
//! Lets Windows Remote Desktop, the Mac "Windows App", Remmina or FreeRDP show
//! the HDMI picture and, for users allowed to, control the source with the
//! existing USB keyboard/mouse (D44). Built on IronRDP:
//!
//! * **Security: TLS mode.** The connection is TLS (same certificate and cipher
//!   order as the admin page, D59). Sign-in is checked by TapKVM itself with the
//!   same rules as the admin page: rate limits, the slow password check, and
//!   (for accounts with an authenticator) the 6-digit code typed **after the
//!   password** in the RDP password box (`password123456`). Clients warn that
//!   the server "doesn't support NLA"; that is expected (NLA is a
//!   Windows-domain method).
//! * **Who may connect:** the `rdp.connect` permission (built-in group
//!   "Remote desktop user", Operator, Administrator). Controlling also needs
//!   `kvm.control` and remote control turned on; otherwise the session is
//!   view-only. Rechecked every few seconds: disabling the user, removing the
//!   permission or turning RDP off ends the session.
//! * **Picture:** the H.264 stream the encoder already makes is passed through
//!   unchanged as RDP "AVC420" graphics (no extra CPU on the Pi). An app that
//!   can't show H.264 (Remmina with a FreeRDP built without it, as on Ubuntu;
//!   some phone apps) gets **still pictures** instead: the box decodes each
//!   keyframe (about one a second) and sends it as an ordinary bitmap, of
//!   which only the changed parts travel (D127). Slow, but enough to see what
//!   is being clicked.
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
    /// Where still pictures for the current connection go (D127); set when
    /// the library asks for the connection's display updates.
    stills: Mutex<Option<mpsc::Sender<DisplayUpdate>>>,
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
        warn!("Remote Desktop: cannot start its thread: {e}");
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
                warn!("Remote Desktop: cannot start on port {port}: {e:#}");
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
                failed_from(&app, &ip);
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
        .with_display_handler(Display { size, shared: shared.clone() })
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
                failed_from(app, &ip);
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
        if crate::api::mfa_blocked(app, user.id, &perms) {
            crate::api::audit(app, &user.username, &ip, "rdp.login", "", "refused: authenticator required (auth.require_totp)");
            return Err("authenticator required");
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

/// A failed sign-in from [ip]: counted for its limit key, the /64 of an IPv6 address (D175).
fn failed_from(app: &App, ip: &str) {
    app.login_ip.fail(&crate::auth::limit_key(ip));
}

impl ironrdp_server::ConnectionHandler for Conn {
    fn on_accept(&mut self, peer: SocketAddr) -> bool {
        // Same address limiter as the admin page sign-in.
        if !self.app.login_ip.allowed(&crate::auth::limit_key(&peer.ip().to_string())) {
            return false;
        }
        // Home network and VPN addresses only, like RTSP (D43): RDP has no NLA
        // and must never answer the internet, even behind a mistaken port forward.
        if !crate::ha::is_local(peer.ip()) {
            crate::api::audit_refusal(&self.app, &peer.ip().to_string(), "rdp.login", "failed: not a local or VPN address");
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
    shared: Arc<Shared>,
}

/// The classic display path: empty while the picture goes over H.264
/// graphics, still pictures for an app that can't show those (D127).
struct Stills(mpsc::Receiver<DisplayUpdate>);

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Stills {
    async fn next_update(&mut self) -> anyhow::Result<Option<DisplayUpdate>> {
        match self.0.recv().await {
            Some(u) => Ok(Some(u)),
            // The pump is gone; the connection ends by its own means.
            None => {
                std::future::pending::<()>().await;
                Ok(None)
            }
        }
    }
}

#[async_trait::async_trait]
impl RdpServerDisplay for Display {
    async fn size(&mut self) -> DesktopSize {
        self.size
    }
    async fn updates(&mut self) -> anyhow::Result<Box<dyn RdpServerDisplayUpdates>> {
        // One picture waiting at most: a slow app gets the newest, not a queue.
        let (tx, rx) = mpsc::channel(1);
        *self.shared.stills.lock().unwrap() = Some(tx);
        Ok(Box::new(Stills(rx)))
    }
}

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
    // Still pictures instead of H.264 (D127): `None` while H.264 is tried.
    let mut stills: Option<std::sync::mpsc::SyncSender<Arc<crate::hub::Media>>> = None;
    let (mut last_sent, mut sent_any) = (Instant::now(), false);
    let size = desktop_size(&app);
    let mut recheck = tokio::time::interval(Duration::from_secs(5));
    let mut pending: std::collections::VecDeque<Arc<crate::hub::Media>> = gop.into_iter().collect();
    // "No HDMI signal" (D129): shown while no video arrives, through the same path as video.
    let mut look = tokio::time::interval(crate::notice::EVERY);
    let (mut last_video, mut noticing) = (Instant::now(), false);
    let mut notice: Option<Arc<crate::hub::Media>> = None;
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
                _ = look.tick() => {
                    if last_video.elapsed() > crate::notice::AFTER {
                        let s = desktop_size(&app);
                        notice = crate::notice::frame_async(s.width, s.height).await;
                        pending.extend(notice.clone());
                    }
                    continue;
                }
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
        if m.kind != tapkvm_proto::MediaKind::Video {
            continue;
        }
        let is_notice = notice.as_ref().is_some_and(|n| Arc::ptr_eq(n, &m));
        if is_notice {
            if !noticing {
                info!("Remote Desktop: no HDMI signal, showing the notice to {}", who.username);
            }
            noticing = true;
        } else {
            last_video = Instant::now();
            if noticing {
                // Back from the notice: the picture starts again at a keyframe.
                (noticing, need_key) = (false, true);
            }
        }
        if let Some(to_decoder) = &stills {
            // The decoder takes one keyframe at a time; while it is busy the next is skipped.
            if m.keyframe {
                let _ = to_decoder.try_send(m);
            }
            continue;
        }
        if !shared.gfx_ready.load(Ordering::Relaxed) {
            // No H.264 graphics offered by the app at all.
            if started.elapsed() > NO_GFX_AFTER {
                stills = start_stills(&app, &shared, &who, size, "it did not turn on H.264 graphics");
            }
            continue;
        }
        if need_key && !m.keyframe {
            continue;
        }
        let Ok((hdr, h264)) = tapkvm_proto::FrameHeader::decode(&m.msg) else { continue };
        let (w, h) = match app.hub.video_config() {
            Some(cfg) => (cfg.width as u16, cfg.height as u16),
            None if is_notice => (size.width, size.height),
            None => continue,
        };
        let messages = {
            let mut g = gfx.lock().unwrap();
            if surface.is_none_or(|(_, sw, sh)| sw != w || sh != h) {
                match open_surface(&mut g, w, h) {
                    Some(id) => surface = Some((id, w, h)),
                    None => continue,
                }
            }
            let Some(channel) = g.channel_id() else { continue };
            let Some((id, _, _)) = surface else { continue };
            let region = ironrdp_egfx::pdu::Avc420Region::full_frame(w, h, 22);
            let sent = g.send_avc420_frame(id, h264, &[region], (hdr.pts_us / 1000) as u32);
            // A dropped frame breaks the chain of P-frames: wait for a keyframe.
            need_key = sent.is_none();
            // The app must acknowledge frames. One that never does has closed its
            // graphics channel: it could not decode H.264 (D127).
            match sent {
                Some(_) => {
                    last_sent = Instant::now();
                    sent_any = true;
                }
                None if sent_any && last_sent.elapsed() > STALL_AFTER && g.frames_in_flight() > 0 => {
                    drop(g);
                    stills = start_stills(&app, &shared, &who, size, "it did not acknowledge the H.264 picture");
                    continue;
                }
                None => {}
            }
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

/// No frame accepted for this long while earlier ones are unacknowledged:
/// the app has stopped taking the H.264 picture.
const STALL_AFTER: Duration = Duration::from_secs(3);
/// Signed in for this long without H.264 graphics: the app has none.
const NO_GFX_AFTER: Duration = Duration::from_secs(4);

/// Switch this connection to still pictures (D127): a thread decodes one
/// keyframe at a time and hands the bitmap to the library, which sends the
/// parts that changed. `None` if the connection has no place for them.
fn start_stills(
    app: &Arc<App>,
    shared: &Arc<Shared>,
    who: &Who,
    size: DesktopSize,
    why: &str,
) -> Option<std::sync::mpsc::SyncSender<Arc<crate::hub::Media>>> {
    let out = shared.stills.lock().unwrap().clone()?;
    info!(
        "Remote Desktop: {}'s app cannot show the H.264 picture ({why}). Sending a still picture per keyframe instead (about one a second)",
        who.username
    );
    let _ = app.db.audit(&who.username, &who.ip, "rdp.stills", why, "ok");
    let (tx, rx) = std::sync::mpsc::sync_channel::<Arc<crate::hub::Media>>(1);
    let spawned = std::thread::Builder::new().name("tapkvm-rdp-stills".into()).spawn(move || {
        let mut dec = match openh264::decoder::Decoder::new() {
            Ok(d) => d,
            Err(e) => {
                warn!("Remote Desktop: no H.264 decoder for still pictures: {e}");
                return;
            }
        };
        // Ends when the pump drops its sender (the connection is over).
        while let Ok(m) = rx.recv() {
            let Ok((_, h264)) = tapkvm_proto::FrameHeader::decode(&m.msg) else { continue };
            let Some(update) = still_from(&mut dec, h264, size) else { continue };
            if out.blocking_send(DisplayUpdate::Bitmap(update)).is_err() {
                return;
            }
        }
    });
    match spawned {
        Ok(_) => Some(tx),
        Err(e) => {
            warn!("Remote Desktop: could not start the still-picture thread: {e}");
            None
        }
    }
}

/// One keyframe as a bitmap for the desktop of `size`: the top-left part
/// that fits, should the picture be larger than the desktop the app was given.
fn still_from(dec: &mut openh264::decoder::Decoder, h264: &[u8], size: DesktopSize) -> Option<BitmapUpdate> {
    use openh264::formats::YUVSource;
    let yuv = dec.decode(h264).ok()??;
    let (w, h) = yuv.dimensions();
    let mut rgba = vec![0u8; w * h * 4];
    yuv.write_rgba8(&mut rgba);
    bitmap_of(rgba, w, h, size)
}

fn bitmap_of(rgba: Vec<u8>, w: usize, h: usize, size: DesktopSize) -> Option<BitmapUpdate> {
    use std::num::{NonZeroU16, NonZeroUsize};
    let width = NonZeroU16::new(w.min(usize::from(size.width)) as u16)?;
    let height = NonZeroU16::new(h.min(usize::from(size.height)) as u16)?;
    let stride = NonZeroUsize::new(w * 4)?;
    // Rows beyond the desktop are cut off; columns are skipped through the stride.
    let mut data = rgba;
    data.truncate(usize::from(height.get()) * stride.get());
    Some(BitmapUpdate { x: 0, y: 0, width, height, format: ironrdp_server::PixelFormat::RgbX32, data: data.into(), stride })
}

/// One monitor covering the whole picture, for "reset graphics".
fn monitor(w: u16, h: u16) -> ironrdp_pdu::gcc::Monitor {
    ironrdp_pdu::gcc::Monitor {
        left: 0,
        top: 0,
        right: i32::from(w) - 1,
        bottom: i32::from(h) - 1,
        flags: ironrdp_pdu::gcc::MonitorFlags::PRIMARY,
    }
}

/// (Re)create the surface the picture is drawn on, `w`×`h`, shown at the top
/// left. "Reset graphics" goes first and names one monitor: the library's
/// own reset names none, which FreeRDP 3.x since about 3.10 (Remmina on
/// current distributions) rejects, closing its graphics channel: a blank
/// white window and no picture (D127).
fn open_surface(g: &mut ironrdp_egfx::server::GraphicsPipelineServer, w: u16, h: u16) -> Option<u16> {
    // Resets the size, removes the old surfaces and forgets unacknowledged frames.
    g.resize_with_monitors(w, h, vec![monitor(w, h)]);
    let id = g.create_surface(w, h)?;
    g.map_surface_to_output(id, 0, 0);
    Some(id)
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
    let perms = app.db.user_perms(who.user_id).unwrap_or_default();
    if !perms.contains(&Perm::RdpConnect) {
        return Some("Remote Desktop permission removed".into());
    }
    // D137: "Authenticator needed" turned on during the session ends it,
    // as it stops serious actions in an elevated admin-page session at once.
    if crate::api::mfa_blocked(app, who.user_id, &perms) {
        return Some("an authenticator is now required for this account".into());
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
                (self.x, self.y) = normalise(x, y, size.width, size.height);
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

/// A pointer position from the app (pixels of the desktop it was given) as
/// 0–1 of the picture. Apps can send positions past the edge (or a desktop
/// size of 0 after a resize race): clamped, never more than the picture.
pub fn normalise(x: u16, y: u16, w: u16, h: u16) -> (f32, f32) {
    let f = |v: u16, max: u16| (f32::from(v) / f32::from(max.saturating_sub(1).max(1))).clamp(0.0, 1.0);
    (f(x, w), f(y, h))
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

    struct Quiet;
    impl ironrdp_egfx::server::GraphicsPipelineHandler for Quiet {
        fn capabilities_advertise(&mut self, _: &ironrdp_egfx::pdu::CapabilitiesAdvertisePdu) {}
        fn on_ready(&mut self, _: &ironrdp_egfx::pdu::CapabilitySet) {}
    }

    /// All bytes the graphics server has queued for the client.
    fn queued(g: &mut ironrdp_egfx::server::GraphicsPipelineServer) -> Vec<u8> {
        g.drain_output().iter().flat_map(|m| ironrdp_core::encode_vec(m.as_ref()).unwrap()).collect()
    }

    /// D127: "reset graphics" must name one monitor covering the picture, or
    /// FreeRDP 3.x (Remmina) closes its graphics channel and shows nothing.
    #[test]
    fn reset_graphics_names_one_monitor() {
        use ironrdp_dvc::DvcProcessor;
        let mut g = ironrdp_egfx::server::GraphicsPipelineServer::new(Box::new(Quiet));
        g.start(7).unwrap();
        // What a client sends first: "capabilities advertise" with version 10.7.
        let mut caps = vec![0x12, 0, 0, 0, 22, 0, 0, 0, 1, 0];
        caps.extend_from_slice(&0x000A_0701u32.to_le_bytes());
        caps.extend_from_slice(&4u32.to_le_bytes());
        caps.extend_from_slice(&0u32.to_le_bytes());
        g.process(7, &caps).unwrap();
        assert!(g.is_ready(), "capabilities accepted");
        queued(&mut g);

        let id = open_surface(&mut g, 1280, 720).expect("a surface");
        let out = queued(&mut g);
        // RDPGFX_RESET_GRAPHICS_PDU: cmdId 0x000E, flags 0, length 340, then
        // width, height, monitorCount and the monitors (left, top, right, bottom, flags).
        let head = [0x0E, 0, 0, 0, 0x54, 0x01, 0, 0];
        let at = out.windows(8).position(|w| w == head).expect("reset graphics is sent");
        let u = |i: usize| u32::from_le_bytes(out[at + 8 + i * 4..at + 12 + i * 4].try_into().unwrap());
        assert_eq!((u(0), u(1)), (1280, 720));
        assert_eq!(u(2), 1, "exactly one monitor (none is what broke Remmina)");
        assert_eq!((u(3), u(4), u(5), u(6), u(7)), (0, 0, 1279, 719, 1), "the whole picture, primary");
        // Create surface (0x0009) comes after the reset.
        let create = out.windows(4).position(|w| w == [0x09, 0, 0, 0]).expect("create surface");
        assert!(create > at);

        // A new size: reset again, the old surface is gone.
        let id2 = open_surface(&mut g, 1920, 1080).expect("a surface");
        let out = queued(&mut g);
        let at = out.windows(8).position(|w| w == head).expect("reset graphics again");
        let u = |i: usize| u32::from_le_bytes(out[at + 8 + i * 4..at + 12 + i * 4].try_into().unwrap());
        assert_eq!((u(0), u(1), u(2), u(5), u(6)), (1920, 1080, 1, 1919, 1079));
        assert!(g.get_surface(id2).is_some() && (id == id2 || g.get_surface(id).is_none()));
    }

    /// D127: a still picture is the decoded frame, cut to the desktop the
    /// app was given when the picture is larger.
    #[test]
    fn still_pictures_fit_the_desktop() {
        let px = |w: usize, h: usize| (0..w * h * 4).map(|i| (i % 251) as u8).collect::<Vec<u8>>();
        let desk = DesktopSize { width: 1280, height: 720 };
        let b = bitmap_of(px(1280, 720), 1280, 720, desk).unwrap();
        assert_eq!((b.x, b.y, b.width.get(), b.height.get(), b.stride.get()), (0, 0, 1280, 720, 1280 * 4));
        assert_eq!(b.data.len(), 1280 * 720 * 4);
        assert_eq!(b.format, ironrdp_server::PixelFormat::RgbX32, "the decoder writes red, green, blue, unused");
        // Larger than the desktop (the source changed its size mid-session): the top-left part.
        let b = bitmap_of(px(1920, 1080), 1920, 1080, desk).unwrap();
        assert_eq!((b.width.get(), b.height.get(), b.stride.get()), (1280, 720, 1920 * 4));
        assert_eq!(b.data.len(), 720 * 1920 * 4, "rows beyond the desktop are dropped");
        assert_eq!(&b.data[..8], &px(1920, 1080)[..8]);
        // Smaller: as it is.
        let b = bitmap_of(px(640, 480), 640, 480, desk).unwrap();
        assert_eq!((b.width.get(), b.height.get()), (640, 480));
        assert!(bitmap_of(vec![], 0, 0, desk).is_none());
    }

    /// The classic display path hands on what the pump sends, and waits
    /// (instead of ending the session) once the pump is gone.
    #[tokio::test]
    async fn still_pictures_reach_the_library() {
        let shared = Arc::new(Shared::default());
        let mut d = Display { size: DesktopSize { width: 64, height: 64 }, shared: shared.clone() };
        let mut updates = d.updates().await.unwrap();
        let tx = shared.stills.lock().unwrap().clone().expect("a place for still pictures");
        tx.send(DisplayUpdate::Bitmap(bitmap_of(vec![7; 64 * 64 * 4], 64, 64, d.size).unwrap())).await.unwrap();
        match updates.next_update().await.unwrap() {
            Some(DisplayUpdate::Bitmap(b)) => assert_eq!((b.width.get(), b.data[0]), (64, 7)),
            _ => panic!("a bitmap"),
        }
        // A second picture while the first waits is refused, not queued.
        tx.try_send(DisplayUpdate::HidePointer).unwrap();
        assert!(tx.try_send(DisplayUpdate::HidePointer).is_err());
        updates.next_update().await.unwrap();
        drop(tx);
        *shared.stills.lock().unwrap() = None;
        let ended = tokio::time::timeout(Duration::from_millis(100), updates.next_update()).await;
        assert!(ended.is_err(), "no more pictures is not the end of the session");
        // A new connection gets its own channel.
        let _again = d.updates().await.unwrap();
        assert!(shared.stills.lock().unwrap().is_some());
    }

    /// RDP uses the admin page's sign-in rules (D65): same password check,
    /// the permission, and every outcome in the audit trail.
    #[tokio::test]
    async fn sign_in_needs_the_password_and_the_permission() {
        let (app, _rx) = test_app();
        let v = validator(&app);
        let who = v.check(&creds("admin", ADMIN_PW.as_str())).await.unwrap_or_else(|e| panic!("{e}"));
        assert!(who.control, "an administrator may also control");
        assert_eq!(who.ip, "192.168.1.50");
        assert_eq!(last_audit(&app), "admin rdp.login 192.168.1.50 ok");
        assert_eq!(
            v.check(&creds(" admin ", ADMIN_PW.as_str())).await.map(|w| w.username).unwrap(),
            "admin",
            "spaces around the name are ignored"
        );
        assert_eq!(v.check(&creds("admin", &format!("wrong-{}", ADMIN_PW.as_str()))).await.err(), Some("password"));
        assert!(last_audit(&app).contains("failed: wrong username or password"));
        assert_eq!(v.check(&creds("nobody", ADMIN_PW.as_str())).await.err(), Some("password"), "unknown accounts look the same");
        // A watch-only account has no Remote Desktop permission.
        assert_eq!(v.check(&creds("viewer", VIEWER_PW.as_str())).await.err(), Some("permission"));
        assert!(last_audit(&app).contains("refused: no Remote Desktop permission"));
        // What the library sees: accept (and who it is), or reject.
        assert!(matches!(v.validate(&creds("viewer", VIEWER_PW.as_str())).await, Ok(CredentialDecision::Reject)));
        assert!(v.shared.who.lock().unwrap().is_none());
        assert!(matches!(v.validate(&creds("admin", ADMIN_PW.as_str())).await, Ok(CredentialDecision::Accept)));
        assert_eq!(v.shared.who.lock().unwrap().as_ref().map(|w| w.username.clone()).as_deref(), Some("admin"));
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
        let mut wrong = format!("{:06}", rand::random::<u32>() % 1_000_000);
        while wrong == code {
            wrong = format!("{:06}", rand::random::<u32>() % 1_000_000);
        }
        assert_eq!(v.check(&creds("admin", ADMIN_PW.as_str())).await.err(), Some("code missing"));
        assert!(last_audit(&app).contains("authenticator code missing"));
        assert_eq!(v.check(&creds("admin", &format!("{}{wrong}", ADMIN_PW.as_str()))).await.err(), Some("code"));
        assert_eq!(
            v.check(&creds("admin", &format!("wrong-{}{code}", ADMIN_PW.as_str()))).await.err(),
            Some("password"),
            "the code alone is not enough"
        );
        assert!(v.check(&creds("admin", &format!("{}{code}", ADMIN_PW.as_str()))).await.is_ok());
        assert_eq!(v.check(&creds("admin", &format!("{}{code}", ADMIN_PW.as_str()))).await.err(), Some("code"), "a code works once");
    }

    /// D137: `auth.require_totp` also holds here: an administrator without an
    /// authenticator is refused after the password (audited), and gets in
    /// once one is set up, with the code.
    #[tokio::test]
    async fn required_authenticator_refuses_admins_without_one() {
        let (app, _rx) = test_app();
        app.db.set_setting("auth.require_totp", "1").unwrap();
        let v = validator(&app);
        assert_eq!(v.check(&creds("admin", ADMIN_PW.as_str())).await.err(), Some("authenticator required"));
        assert_eq!(last_audit(&app), "admin rdp.login 192.168.1.50 refused: authenticator required (auth.require_totp)");
        // The wrong password still says "password": the rule doesn't reveal who has an authenticator.
        assert_eq!(v.check(&creds("admin", &format!("wrong-{}", ADMIN_PW.as_str()))).await.err(), Some("password"));
        let id = app.db.user_by_name("admin").unwrap().unwrap().id;
        let secret = crate::totp::generate_secret();
        app.db.set_totp(id, Some(&secret), true).unwrap();
        let code = crate::totp::code_at(&secret, crate::db::unix_now() as u64).unwrap();
        assert!(v.check(&creds("admin", &format!("{}{code}", ADMIN_PW.as_str()))).await.is_ok());
    }

    /// The same live checks as VNC, including D137's required authenticator.
    #[tokio::test]
    async fn live_sessions_end_when_no_longer_allowed() {
        let (app, _rx) = test_app();
        app.db.set_setting("rdp.enabled", "1").unwrap();
        let who = validator(&app).check(&creds("admin", ADMIN_PW.as_str())).await.unwrap_or_else(|e| panic!("{e}"));
        let (now, hour) = (Instant::now(), Duration::from_secs(3600));
        assert_eq!(still_allowed(&app, &who, now, hour), None);
        app.db.set_setting("auth.require_totp", "1").unwrap();
        assert_eq!(still_allowed(&app, &who, now, hour).as_deref(), Some("an authenticator is now required for this account"));
        app.db.set_setting("auth.require_totp", "0").unwrap();
        app.db.set_role(who.user_id, "viewer").unwrap();
        assert_eq!(still_allowed(&app, &who, now, hour).as_deref(), Some("Remote Desktop permission removed"));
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

    // ------------------------------------------------ connection, picture, input

    /// Pump tests share the static viewer id for remote control: one at a time.
    static PUMP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// An app with remote control on, the HID gadget standing in as plain files.
    fn kvm_app(name: &str) -> (Arc<App>, std::path::PathBuf) {
        let dir = crate::testtmp::dir(&format!("rdp-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = crate::config::Config::default();
        cfg.network.netd_socket.clear();
        cfg.server.data_dir = dir.clone();
        cfg.kvm.keyboard_dev = dir.join("hidg0").to_string_lossy().into_owned();
        cfg.kvm.mouse_dev = dir.join("hidg1").to_string_lossy().into_owned();
        std::fs::write(&cfg.kvm.keyboard_dev, b"").unwrap();
        std::fs::write(&cfg.kvm.mouse_dev, b"").unwrap();
        let (app, _rx) = crate::tests::test_app_with(cfg);
        app.db.set_setting("kvm.enabled", "1").unwrap();
        app.db.set_setting("rdp.enabled", "1").unwrap();
        (app, dir)
    }

    fn video_64(app: &App) {
        app.hub.set_video_config(Some(tapkvm_proto::VideoConfig {
            codec: "avc1.42c01f".into(),
            width: 64,
            height: 64,
            fps: 30,
            bitrate_kbps: 1000,
            level: 0,
        }));
    }

    /// A 64×64 H.264 keyframe, all mid grey.
    fn keyframe() -> Vec<u8> {
        let rgb = vec![128u8; 64 * 64 * 3];
        let yuv = openh264::formats::YUVBuffer::from_rgb_source(openh264::formats::RgbSliceU8::new(&rgb, (64, 64)));
        openh264::encoder::Encoder::new().unwrap().encode(&yuv).unwrap().to_vec()
    }

    fn admin(app: &App, control: bool) -> Who {
        let u = app.db.user_by_name("admin").unwrap().unwrap();
        Who { user_id: u.id, username: u.username, ip: "192.168.1.50".into(), control }
    }

    /// What a client sends to turn on H.264 graphics (version 10.7).
    fn advertise(g: &mut ironrdp_egfx::server::GraphicsPipelineServer) {
        use ironrdp_dvc::DvcProcessor;
        g.start(7).unwrap();
        let mut caps = vec![0x12, 0, 0, 0, 22, 0, 0, 0, 1, 0];
        caps.extend_from_slice(&0x000A_0701u32.to_le_bytes());
        caps.extend_from_slice(&4u32.to_le_bytes());
        caps.extend_from_slice(&0u32.to_le_bytes());
        g.process(7, &caps).unwrap();
    }

    async fn next_event(rx: &mut mpsc::UnboundedReceiver<ServerEvent>, secs: u64) -> ServerEvent {
        tokio::time::timeout(Duration::from_secs(secs), rx.recv()).await.expect("an event in time").expect("the sender is alive")
    }

    /// RDP answers home-network and VPN addresses only (D43, D65), counts
    /// against the sign-in limiter, and audits the end of a signed-in session.
    #[test]
    fn connections_from_outside_are_refused_and_ends_are_audited() {
        let (app, _rx) = test_app();
        let shared = Arc::new(Shared::default());
        let mut c = Conn { app: app.clone(), shared: shared.clone() };
        use ironrdp_server::ConnectionHandler;
        assert!(!c.on_accept("8.8.8.8:4000".parse().unwrap()), "an internet address");
        let e = app.db.audit_list(1, None, "").unwrap().remove(0);
        assert_eq!((e.action.as_str(), e.ip.as_str()), ("rdp.login", "8.8.8.8"));
        assert!(e.result.starts_with("failed: not a local or VPN address"), "{}", e.result);
        assert!(shared.accepted_at.lock().unwrap().is_none());

        shared.gfx_ready.store(true, Ordering::Relaxed);
        *shared.who.lock().unwrap() = Some(admin(&app, true));
        assert!(c.on_accept("192.168.1.50:4000".parse().unwrap()));
        assert!(shared.accepted_at.lock().unwrap().is_some());
        assert_eq!(shared.peer.lock().unwrap().unwrap().port(), 4000);
        assert!(shared.who.lock().unwrap().is_none(), "a new connection starts signed out");
        assert!(!shared.gfx_ready.load(Ordering::Relaxed));

        // Not signed in: the end leaves no trace in the audit trail.
        let before = app.db.audit_list(0, None, "").unwrap().len();
        let peer = "192.168.1.50:4000".parse().unwrap();
        c.on_disconnected(peer, Duration::from_secs(3), None);
        assert_eq!(app.db.audit_list(0, None, "").unwrap().len(), before);
        // Signed in: who, how long and why.
        *shared.who.lock().unwrap() = Some(admin(&app, true));
        shared.gfx_ready.store(true, Ordering::Relaxed);
        c.on_disconnected(peer, Duration::from_secs(42), Some(&anyhow::anyhow!("connection reset")));
        let e = app.db.audit_list(1, None, "").unwrap().remove(0);
        assert_eq!((e.actor.as_str(), e.action.as_str(), e.target.as_str()), ("admin", "rdp.end", "after 42s: connection reset"));
        assert!(shared.who.lock().unwrap().is_none() && shared.accepted_at.lock().unwrap().is_none());
        assert!(!shared.gfx_ready.load(Ordering::Relaxed));
        *shared.who.lock().unwrap() = Some(admin(&app, true));
        c.on_disconnected(peer, Duration::from_secs(1), None);
        assert_eq!(app.db.audit_list(1, None, "").unwrap().remove(0).target, "after 1s: closed");

        // Too many failed sign-ins from one address: refused before anything else.
        for _ in 0..30 {
            app.login_ip.fail("192.168.1.77");
        }
        assert!(!c.on_accept("192.168.1.77:4000".parse().unwrap()));
        // An IPv6 client picks any address in its /64: the limit is for the /64 (D175).
        for i in 0..30 {
            failed_from(&app, &format!("fd00:1:2:3::{i:x}"));
        }
        assert!(!c.on_accept("[fd00:1:2:3::abcd]:4000".parse().unwrap()), "another address of the same /64");
    }

    /// Settings and the desktop the app is given.
    #[test]
    fn settings_and_desktop_size() {
        let (app, _rx) = test_app();
        assert!(!enabled(&app), "off by default");
        assert_eq!(port(&app), DEFAULT_PORT);
        app.db.set_setting("rdp.port", "13389").unwrap();
        assert_eq!(port(&app), 13389);
        app.db.set_setting("rdp.port", "not a port").unwrap();
        assert_eq!(port(&app), DEFAULT_PORT);
        let s = desktop_size(&app);
        assert_eq!((s.width, s.height), (1280, 720), "before the first frame");
        app.hub.set_video_config(Some(tapkvm_proto::VideoConfig {
            codec: "avc1.42c01f".into(),
            width: 16,
            height: 1080,
            fps: 30,
            bitrate_kbps: 1000,
            level: 0,
        }));
        let s = desktop_size(&app);
        assert_eq!((s.width, s.height), (64, 1080), "never smaller than 64 pixels");
        assert_eq!(normalise(0, 0, 1280, 720), (0.0, 0.0));
        assert_eq!(normalise(1279, 719, 1280, 720), (1.0, 1.0));
        assert_eq!(normalise(5000, 5, 0, 0), (1.0, 1.0), "a desktop of 0 after a resize race");
    }

    /// The server's live checks: turned off, time limit, account disabled.
    #[tokio::test]
    async fn live_checks_cover_every_reason() {
        let (app, _rx) = test_app();
        let who = admin(&app, true);
        let (now, hour) = (Instant::now(), Duration::from_secs(3600));
        assert_eq!(still_allowed(&app, &who, now, hour).as_deref(), Some("Remote Desktop turned off"));
        app.db.set_setting("rdp.enabled", "1").unwrap();
        assert_eq!(still_allowed(&app, &who, now, Duration::ZERO).as_deref(), Some("session time limit reached"));
        app.db.set_disabled(who.user_id, true).unwrap();
        assert_eq!(still_allowed(&app, &who, now, hour).as_deref(), Some("account disabled or removed"));
        let gone = Who { user_id: 9999, ..admin(&app, false) };
        assert_eq!(still_allowed(&app, &gone, now, hour).as_deref(), Some("account disabled or removed"));
    }

    /// A pump whose connection never signs in stops: on a newer connection,
    /// or when the connection is gone.
    #[tokio::test]
    async fn a_pump_without_sign_in_stops() {
        let (app, _rx) = test_app();
        let g = || Arc::new(Mutex::new(ironrdp_egfx::server::GraphicsPipelineServer::new(Box::new(Quiet))));
        let shared = Arc::new(Shared::default());
        shared.generation.store(2, Ordering::SeqCst);
        tokio::time::timeout(Duration::from_secs(2), pump(app.clone(), shared.clone(), g(), 1)).await.expect("a newer connection");
        let (tx, rx) = mpsc::unbounded_channel();
        *shared.events.lock().unwrap() = Some(tx);
        drop(rx);
        tokio::time::timeout(Duration::from_secs(2), pump(app.clone(), shared, g(), 2)).await.expect("the connection is gone");
        assert!(app.hub.viewers_json().is_empty(), "never a viewer");
    }

    /// A whole H.264 session: the connection's pump waits for the sign-in,
    /// shows "No HDMI signal" while no video comes, then the picture as
    /// AVC420 graphics; keyboard and mouse reach the USB gadget; a kick from
    /// the admin page ends it and releases control.
    #[tokio::test]
    async fn h264_session_with_remote_control() {
        let _one = PUMP.lock().await;
        let (app, dir) = kvm_app("h264");
        let shared = Arc::new(Shared::default());
        let (tx, mut events) = mpsc::unbounded_channel();
        let mut gfx = Gfx { app: app.clone(), shared: shared.clone(), handle: Mutex::new(None) };
        gfx.set_sender(tx);
        let mut input = Input { app: app.clone(), shared: shared.clone(), buttons: 0, x: 0.5, y: 0.5 };
        // Not signed in: input goes nowhere.
        input.keyboard(KeyboardEvent::Pressed { code: 0x1E, extended: false });
        input.mouse(MouseEvent::LeftPressed);

        use ironrdp_server::GfxServerFactory;
        let (_bridge, handle) = gfx.build_server_with_handle().expect("graphics for the connection");
        assert!(gfx.handle.lock().unwrap().is_some());
        assert_eq!(shared.generation.load(Ordering::SeqCst), 1);
        advertise(&mut handle.lock().unwrap());
        assert!(shared.gfx_ready.load(Ordering::Relaxed), "the app turned on H.264 graphics");

        *shared.who.lock().unwrap() = Some(admin(&app, true));
        crate::tests::eventually("a viewer with control", 5, || app.kvm.controller().is_some_and(|c| c.user == "admin")).await;
        assert_eq!(app.hub.viewers_json()[0]["platform"], "rdp");

        // No video yet: after a few seconds the notice goes out as graphics.
        video_64(&app);
        let ServerEvent::Egfx(_) = next_event(&mut events, 10).await else { panic!("graphics messages") };
        // Real video: a keyframe is sent too (P-frames before it are skipped).
        let key = keyframe();
        app.hub.publish_video(&key[..8], false, false, 0, false);
        app.hub.publish_video(&key, true, true, 0, false);
        let ServerEvent::Egfx(_) = next_event(&mut events, 5).await else { panic!("graphics messages") };
        app.hub.publish_audio(&[1, 2, 3], 0);

        // Keyboard: KeyA down and up; a phone keyboard's characters are not mapped.
        input.keyboard(KeyboardEvent::Pressed { code: 0x1E, extended: false });
        input.keyboard(KeyboardEvent::Released { code: 0x1E, extended: false });
        input.keyboard(KeyboardEvent::UnicodePressed(65));
        input.keyboard(KeyboardEvent::Pressed { code: 0x7F, extended: false });
        let keys = || std::fs::read(dir.join("hidg0")).unwrap();
        crate::tests::eventually("KeyA pressed and released", 5, || keys().chunks(8).any(|r| r[2] == 0x04) && keys().ends_with(&[0; 8]))
            .await;
        // Mouse: a move, every button, the wheel, relative moves.
        let mouse_len = || std::fs::read(dir.join("hidg1")).unwrap().len();
        let before = mouse_len();
        input.mouse(MouseEvent::Move { x: 32, y: 16 });
        assert!((input.x - 32.0 / 63.0).abs() < 1e-6 && (input.y - 16.0 / 63.0).abs() < 1e-6);
        for (e, b) in [
            (MouseEvent::LeftPressed, 1),
            (MouseEvent::RightPressed, 3),
            (MouseEvent::MiddlePressed, 7),
            (MouseEvent::LeftReleased, 6),
            (MouseEvent::RightReleased, 4),
            (MouseEvent::MiddleReleased, 0),
        ] {
            input.mouse(e);
            assert_eq!(input.buttons, b);
        }
        for v in [120, -120, 0] {
            input.mouse(MouseEvent::VerticalScroll { value: v });
        }
        input.mouse(MouseEvent::RelMove { x: 100_000, y: -5 });
        input.mouse(MouseEvent::Button4Pressed);
        crate::tests::eventually("mouse reports", 5, || mouse_len() > before).await;

        // Ended from the admin page.
        let id = app.hub.viewers_json()[0]["id"].as_u64().unwrap();
        assert!(app.hub.kick(id));
        loop {
            if let ServerEvent::Quit(why) = next_event(&mut events, 5).await {
                assert_eq!(why, "ended from the admin page");
                break;
            }
        }
        assert!(app.kvm.controller().is_none(), "control is released");
        assert!(app.hub.viewers_json().is_empty());
        assert!(KVM_VIEWER.lock().unwrap().is_none());
        // The release's keys-up report is written by the writer thread: let it land first.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let n = std::fs::read(dir.join("hidg0")).unwrap().len();
        input.keyboard(KeyboardEvent::Pressed { code: 0x1E, extended: false });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(std::fs::read(dir.join("hidg0")).unwrap().len(), n, "no control after the end");
    }

    /// D127: an app that never turns on H.264 graphics gets still pictures
    /// (audited), decoded from keyframes; view-only without kvm.control; the
    /// session ends when Remote Desktop is turned off.
    #[tokio::test]
    async fn an_app_without_h264_gets_still_pictures() {
        let _one = PUMP.lock().await;
        let (app, _dir) = kvm_app("stills");
        let shared = Arc::new(Shared::default());
        let (tx, mut events) = mpsc::unbounded_channel();
        *shared.events.lock().unwrap() = Some(tx);
        let mut display = Display { size: DesktopSize { width: 64, height: 64 }, shared: shared.clone() };
        assert_eq!(display.size().await.width, 64);
        let mut updates = display.updates().await.unwrap();
        video_64(&app);
        let handle = Arc::new(Mutex::new(ironrdp_egfx::server::GraphicsPipelineServer::new(Box::new(Quiet))));
        shared.generation.store(1, Ordering::SeqCst);
        *shared.who.lock().unwrap() = Some(admin(&app, false));
        let task = tokio::spawn(pump(app.clone(), shared.clone(), handle, 1));
        let key = keyframe();
        let publisher = {
            let app = app.clone();
            tokio::spawn(async move {
                loop {
                    app.hub.publish_video(&key, true, true, 0, false);
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
        };
        let u = tokio::time::timeout(Duration::from_secs(20), updates.next_update()).await.expect("a still picture").unwrap();
        publisher.abort();
        match u {
            Some(DisplayUpdate::Bitmap(b)) => {
                assert_eq!((b.width.get(), b.height.get()), (64, 64));
                assert!((100..160).contains(&b.data[0]), "grey: {}", b.data[0]);
            }
            _ => panic!("a bitmap"),
        }
        let e = app.db.audit_list(0, None, "").unwrap().into_iter().find(|e| e.action == "rdp.stills").expect("audited");
        assert_eq!(e.target, "it did not turn on H.264 graphics");
        assert!(app.kvm.controller().is_none(), "view-only");
        app.db.set_setting("rdp.enabled", "0").unwrap();
        loop {
            if let ServerEvent::Quit(why) = next_event(&mut events, 10).await {
                assert_eq!(why, "Remote Desktop turned off");
                break;
            }
        }
        task.await.unwrap();
        assert!(app.hub.viewers_json().is_empty());
    }

    /// A still picture needs somewhere to go; without that the pump keeps
    /// trying H.264 instead.
    #[test]
    fn stills_need_a_display() {
        let (app, _rx) = test_app();
        let shared = Arc::new(Shared::default());
        let size = DesktopSize { width: 64, height: 64 };
        assert!(start_stills(&app, &shared, &admin(&app, false), size, "test").is_none());
        let mut dec = openh264::decoder::Decoder::new().unwrap();
        assert!(still_from(&mut dec, &[0, 0, 0, 1, 9, 0xf0], size).is_none(), "no picture in the data");
        let b = still_from(&mut dec, &keyframe(), size).expect("a picture");
        assert_eq!((b.width.get(), b.height.get()), (64, 64));
    }

    /// The server thread: listens on the configured port while Remote
    /// Desktop is on, drops connections that don't speak RDP, and stops
    /// listening when it is turned off.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn server_listens_only_while_turned_on() {
        let (app, dir) = kvm_app("server");
        crate::tls::ensure(&dir, "pi").unwrap();
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        app.db.set_setting("rdp.port", &port.to_string()).unwrap();
        start(app.clone());
        let addr = format!("127.0.0.1:{port}");
        let mut up = false;
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(&addr).await.is_ok() {
                up = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(up, "listening on {addr}");
        // Not RDP: the connection is closed.
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut s = tokio::net::TcpStream::connect(&addr).await.unwrap();
        s.write_all(b"GET / HTTP/1.0\r\n\r\n").await.unwrap();
        let mut buf = [0u8; 64];
        let r = tokio::time::timeout(Duration::from_secs(10), s.read(&mut buf)).await.expect("closed in time");
        assert!(matches!(r, Ok(0) | Err(_)), "{r:?}");
        app.db.set_setting("rdp.enabled", "0").unwrap();
        let mut down = false;
        for _ in 0..200 {
            if tokio::net::TcpStream::connect(&addr).await.is_err() {
                down = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(down, "no longer listening");
    }
}
