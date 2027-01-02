//! Remote access through a Cloudflare tunnel, end to end encrypted (D159).
//!
//! cloudflared (its own user and unit, `netd_tunnel.rs`) may reach one thing on the
//! box: this listener, a Unix socket (`e2e.sock` in [`socket_dir`]; reachable by any
//! process on the box, as a loopback port would be; its unit is denied every
//! loopback and private address, so no port of the box or the network is in
//! reach, whatever the tunnel's settings at Cloudflare say). It takes a WebSocket at
//! `/e2e` and runs the box's own TLS inside it, with the box's own certificate, so
//! Cloudflare, which ends the outer HTTPS at its edge, carries only ciphertext; the
//! apps pin the certificate as on the private network (`tapkvm-reach`).
//!
//! Inside, only the routes the apps use are served ([`app_route`], D174). The admin
//! page and its API are for the private network, with one exception (D185): while
//! [`KEY_ADMIN_PAGE`] is on, the session of a page that an administrator's app opened
//! through the tunnel. Each other cookie is removed, none can be made here
//! (`/api/login` needs `device`), and a tunnelled request is marked ([`Tunnelled`], [`tunnelled`]): the stream takes only app sign-ins
//! from it, and its audit entries say so ([`AUDIT_MARK`]). A tunnelled client never
//! counts as local: its address is the one Cloudflare reports (`CF-Connecting-IP`,
//! required, never a private one), so the unencrypted stream (D62) is refused and
//! every limit is per real address, with one more limit for all tunnelled clients
//! together (`auth::TunnelLimits`).
//! Off unless the admin turned remote access on ([`KEY_ENABLED`]).

use crate::app::App;
use axum::Router;
use axum::extract::{ConnectInfo, State, WebSocketUpgrade, ws::Message};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tapkvm_reach::E2E_PATH;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tracing::{info, warn};

pub const KEY_ENABLED: &str = "tunnel.enabled";
/// The routes from Cloudflare that are not from TapKVM, as the audit trail has them (D270).
const KEY_FOREIGN: &str = "tunnel.foreign_routes";
/// The tunnel's public hostname, as set in Cloudflare (e.g. kvm.example.com).
pub const KEY_HOST: &str = "tunnel.host";
/// Setting: the admin page through the tunnel, for administrators' apps (D185). Off by default.
pub const KEY_ADMIN_PAGE: &str = "tunnel.admin_page";
/// The limits of the listener. Everyone who knows the hostname can connect, so no
/// connection keeps its place without a use, and no address gets every place.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Connections at once, for all clients together.
    pub total: usize,
    /// Connections at once for one address (IPv6: one /64 network). An app opens 16 at most.
    pub each: usize,
    /// The longest wait for a complete request head: the first one, and each next one.
    pub head: Duration,
    /// The longest wait for the complete body of an app's request.
    pub body: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self { total: 32, each: 16, head: Duration::from_secs(30), body: Duration::from_secs(15) }
    }
}
/// Added to the target of each audit entry made through the tunnel (D175).
pub const AUDIT_MARK: &str = " (through the tunnel)";

pub fn enabled(app: &App) -> bool {
    app.setting_bool(KEY_ENABLED, false)
}

/// The hostname the apps should use, when remote access is on.
pub fn host(app: &App) -> Option<String> {
    if !enabled(app) {
        return None;
    }
    let h = app.db.setting(KEY_HOST).ok().flatten()?;
    tapkvm_reach::tunnel_url(&h).map(|_| h.trim().to_ascii_lowercase())
}

/// The master lock of the admin page over the internet (D188): while this file is there,
/// no setting opens the page. Its folder is root's, so the server cannot remove it.
pub fn lock_file(app: &App) -> std::path::PathBuf {
    #[cfg(test)]
    return std::env::temp_dir().join(format!("tapkvm-{}-{:p}.lock", std::process::id(), app));
    #[cfg(not(test))]
    {
        let _ = app;
        crate::config::config_path_or_default().with_file_name(LOCK)
    }
}
pub const LOCK: &str = "admin-page.lock";

/// Lock or unlock (root, on the command line).
pub fn set_page_lock(file: &std::path::Path, on: bool) -> anyhow::Result<()> {
    if on {
        return crate::config::write_root_file(
            file,
            "The admin page over the internet is locked: sudo tapkvm-server admin tunnel page-on\n",
        );
    }
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Is it locked? Yes too when that cannot be told.
pub fn page_locked(app: &App) -> bool {
    lock_file(app).try_exists().unwrap_or(true)
}

/// May administrators' apps open the admin page through the tunnel (D185)?
pub fn admin_page(app: &App) -> bool {
    enabled(app) && app.setting_bool(KEY_ADMIN_PAGE, false) && !page_locked(app)
}

/// A pairing link (QR code) for the apps. While remote access is on it also names the
/// tunnel: an app away from the box's network pairs through it, with the certificate
/// in the link pinned, so Cloudflare cannot take the code or stand in for the box (D176).
pub fn pairing_link(app: &App, at: &str, code: &str) -> String {
    let mut uri = format!("tapkvm://pair?host={at}&code={code}&fp={}", app.tls_fingerprint);
    if let Some(t) = host(app) {
        uri.push_str("&tunnel=");
        uri.push_str(&t);
    }
    uri
}

/// The client's address as Cloudflare reports it; `None` when it is missing,
/// unreadable or local (only a process on the box itself could send that).
pub fn client_ip(h: &HeaderMap) -> Option<IpAddr> {
    let ip: IpAddr = h.get("cf-connecting-ip")?.to_str().ok()?.trim().parse().ok()?;
    (!crate::stream::is_local(&ip) && !ip.is_unspecified()).then_some(ip)
}

/// The folder cloudflared's unit sees (read-only, bound in as `/run/tapkvm-e2e`).
pub fn socket_dir() -> PathBuf {
    crate::app::runtime_dir().join("e2e")
}

/// The listener; runs for the server's life. Without remote access on, every
/// connection is refused.
pub async fn run(app: Arc<App>) {
    tokio::join!(serve_in(app.clone(), socket_dir()), watch(app));
}

/// How often the box asks whether the tunnel is connected, while remote access is on.
const WATCH_EVERY: Duration = Duration::from_secs(180);

/// An alert (`bell.rs`) when the tunnel lost its connection: without it, the owner learns
/// of it when an app away from home cannot connect.
async fn watch(app: Arc<App>) {
    let mut bad = 0;
    loop {
        tokio::time::sleep(WATCH_EVERY).await;
        if let Some(lost) = check_connection(&app, &mut bad).await {
            warn!("{lost}");
        }
        if let Some(foreign) = check_routes(&app).await {
            warn!("{foreign}");
        }
    }
}

/// What does Cloudflare tell the tunnel to do (D270)? A route that is not from TapKVM gives one
/// alert and an entry in the audit trail: somebody else can have access to the owner's account, or
/// to Cloudflare. The kernel refuses the connection in any case.
async fn check_routes(app: &App) -> Option<String> {
    use crate::netctl::NetdRequest;
    if !enabled(app) {
        return None;
    }
    let r = app.netd.request(&NetdRequest::Tunnel { action: "status".into(), token: None }).await.ok().filter(|r| r.ok)?;
    let routes: Vec<String> = r.data["foreign_routes"].as_array()?.iter().filter_map(|v| v.as_str().map(String::from)).collect();
    // In the database: a restart of the server does not tell the same again.
    let list = routes.join(", ");
    let known = app.db.setting(KEY_FOREIGN).ok().flatten().unwrap_or_default();
    if list == known {
        return None;
    }
    let _ = app.db.set_setting_quiet(KEY_FOREIGN, &list);
    if list.is_empty() {
        let _ = app.db.audit("system", "", "tunnel.foreign_route", &known, "gone");
        return None;
    }
    let _ = app.db.audit("system", "", "tunnel.foreign_route", &list, "blocked");
    Some(format!(
        "remote access: Cloudflare gave the tunnel a route that is not from TapKVM: {list}. This device blocks it. Look at the routes of the tunnel in your Cloudflare account"
    ))
}

/// One check. The warning comes at the second bad answer in a row, one time until the
/// tunnel is connected again. An answer that does not tell the state changes nothing.
async fn check_connection(app: &App, bad: &mut u32) -> Option<&'static str> {
    use crate::netctl::NetdRequest;
    if !enabled(app) {
        *bad = 0;
        return None;
    }
    let r = app.netd.request(&NetdRequest::Tunnel { action: "status".into(), token: None }).await.ok().filter(|r| r.ok)?;
    if r.data["connected"] == true {
        *bad = 0;
    } else if r.data["running"] == false || r.data["connected"] == false {
        *bad = bad.saturating_add(1);
        return (*bad == 2).then_some("remote access: the tunnel lost its connection to Cloudflare");
    }
    None
}

/// The listener on `e2e.sock` in `dir` (made 0755; the socket 0666).
pub async fn serve_in(app: Arc<App>, dir: PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("e2e.sock");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755));
    let _ = std::fs::remove_file(&path);
    let l = match tokio::net::UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => return warn!("tunnel listener on {}: {e} (remote access unavailable)", path.display()),
    };
    // cloudflared runs as its own user: it must be able to connect.
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666));
    info!("tunnel listener on {} (remote access {})", path.display(), if enabled(&app) { "on" } else { "off" });
    let _ = axum::serve(l, relay(app)).await;
}

/// The listener's routes: `/e2e` and nothing else.
pub fn relay(app: Arc<App>) -> Router {
    relay_with(app, Limits::default())
}

fn relay_with(app: Arc<App>, limits: Limits) -> Router {
    let inner = apps_only(app.clone(), crate::api::router(app.clone()), limits.body);
    Router::new().route(E2E_PATH, get(upgrade)).with_state(Relay { app, inner, limits, places: Arc::default() })
}

#[derive(Clone)]
struct Relay {
    app: Arc<App>,
    inner: Router,
    limits: Limits,
    places: Arc<Places>,
}

/// The open connections: how many each address has ([`crate::auth::limit_key`]).
#[derive(Default)]
struct Places(Mutex<HashMap<String, usize>>);

/// The place of one connection; free again when dropped.
struct Place(Arc<Places>, String);

impl Places {
    fn take(self: &Arc<Self>, ip: IpAddr, l: &Limits) -> Result<Place, StatusCode> {
        let key = crate::auth::limit_key(&ip.to_string());
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if m.get(&key).is_some_and(|n| *n >= l.each) {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        if m.values().sum::<usize>() >= l.total {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        *m.entry(key.clone()).or_default() += 1;
        Ok(Place(self.clone(), key))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut m = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = m.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.1);
            }
        }
    }
}

/// A connection with its place. hyper hands the connection itself to an open stream,
/// so the stream keeps the place too.
struct Placed<T> {
    io: T,
    _place: Place,
}

impl<T: AsyncRead + Unpin> AsyncRead for Placed<T> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Placed<T> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, b: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, b)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

/// The largest body of an app's request (a sign-in, a pairing, the page switch).
const APP_BODY: usize = 64 * 1024;

/// An app's request with its whole body, or the refusal when the body does not come in
/// time. These routes answer before a sign-in, so a slow body would keep its place.
async fn whole(req: axum::extract::Request, limit: Duration) -> Result<axum::extract::Request, Response> {
    let (head, body) = req.into_parts();
    let no = |st: StatusCode| (st, [(header::CONNECTION, "close")]).into_response();
    match tokio::time::timeout(limit, axum::body::to_bytes(body, APP_BODY)).await {
        Ok(Ok(b)) => Ok(axum::extract::Request::from_parts(head, b.into())),
        Ok(Err(_)) => Err(no(StatusCode::PAYLOAD_TOO_LARGE)),
        Err(_) => Err(no(StatusCode::REQUEST_TIMEOUT)),
    }
}

/// A request that came through the tunnel (request extension, set by `carry`).
#[derive(Clone, Copy, Debug)]
pub struct Tunnelled;

tokio::task_local! {
    static TUNNELLED: ();
}

/// Is the request being handled now one that came through the tunnel? True inside
/// its handler (and the audit entries it writes); false everywhere else.
pub fn tunnelled() -> bool {
    TUNNELLED.try_with(|_| ()).is_ok()
}

/// Run `f` as part of a tunnelled request (the stream, after its upgrade).
pub async fn as_tunnelled<F: std::future::Future>(f: F) -> F::Output {
    TUNNELLED.scope((), f).await
}

/// The routes the apps use through the tunnel (D174): the box's identity, an app's
/// sign-in and pairing, the stream, and the viewer's update check and download.
pub fn app_route(method: &Method, path: &str) -> bool {
    match (method.as_str(), path) {
        ("GET", "/api/info" | "/api/stream" | "/api/client/update" | "/api/admin-page")
        | ("POST", "/api/login" | "/api/pair" | "/api/admin-page" | "/api/admin-page/open") => true,
        ("GET", p) => p.strip_prefix("/api/client/download/").is_some_and(|k| !k.is_empty() && !k.contains('/')),
        _ => false,
    }
}

/// Only the apps' routes: everything else answers 404, as an unknown path would. The
/// one exception (D185): a request with the session of a page that was opened through
/// the tunnel, while the switch is on, reaches the admin page and its API.
/// A request without the tunnel's mark is refused the same way (fail closed).
fn apps_only(app: Arc<App>, r: Router, body: Duration) -> Router {
    r.layer(axum::middleware::from_fn(move |mut req: axum::extract::Request, next: axum::middleware::Next| {
        let page = admin_page(&app)
            && crate::api::cookie_token(req.headers()).is_some_and(|t| {
                // Checked for each request: a page ends when the account loses the right.
                app.sessions.remote_page(&t) && app.sessions.lookup_passive(&t).is_some_and(|s| crate::perm::remote_admin(&s.perms))
            });
        async move {
            if req.extensions().get::<Tunnelled>().is_none() || !(page || app_route(req.method(), req.uri().path())) {
                return StatusCode::NOT_FOUND.into_response();
            }
            // A sign-in made on the private network never comes through the tunnel.
            if !page {
                req.headers_mut().remove(header::COOKIE);
                req = match whole(req, body).await {
                    Ok(r) => r,
                    Err(refused) => return refused,
                };
            }
            TUNNELLED.scope((), next.run(req)).await
        }
    }))
}

async fn upgrade(State(Relay { app, inner, limits, places }): State<Relay>, h: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !enabled(&app) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(ip) = client_ip(&h) else {
        warn!("tunnel: a connection without Cloudflare's client address was refused");
        return StatusCode::BAD_REQUEST.into_response();
    };
    let place = match places.take(ip, &limits) {
        Ok(p) => p,
        Err(full) => return full.into_response(),
    };
    ws.max_message_size(4 * tapkvm_reach::pipe::CHUNK).on_upgrade(move |socket| carry(socket, inner, ip, place, limits.head))
}

/// One tunnelled connection: the box's TLS inside the WebSocket, then the apps' API.
async fn carry(socket: axum::extract::ws::WebSocket, inner: Router, ip: IpAddr, place: Place, head: Duration) {
    let (sink, stream) = socket.split();
    let rx = stream.map(|m| match m {
        Ok(Message::Binary(b)) => Ok(Some(b.to_vec())),
        Ok(Message::Close(_)) | Err(_) => Err(()),
        Ok(_) => Ok(None),
    });
    let tx = sink.with(|b: Vec<u8>| async move { Ok::<_, axum::Error>(Message::Binary(b.into())) });
    let bytes = tapkvm_reach::pipe::pipe(rx, Box::pin(tx));
    let Some(cfg) = crate::tls_server::active_config() else { return };
    // HTTP/1 only, as the apps use: with a choice, the wait for the version has no limit.
    let mut cfg = (*cfg).clone();
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    let cfg = Arc::new(cfg);
    let tls = match tokio::time::timeout(Duration::from_secs(15), tokio_rustls::TlsAcceptor::from(cfg).accept(bytes)).await {
        Ok(Ok(t)) => t,
        _ => return,
    };
    let svc = inner.layer(axum::Extension(ConnectInfo(SocketAddr::new(ip, 0)))).layer(axum::Extension(Tunnelled));
    let svc = hyper_util::service::TowerToHyperService::new(svc);
    let io = hyper_util::rt::TokioIo::new(Placed { io: tls, _place: place });
    // hyper has a limit for the head only with a timer.
    let mut http = hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new()).http1_only();
    http.http1().timer(hyper_util::rt::TokioTimer::new()).header_read_timeout(head);
    let _ = http.serve_connection_with_upgrades(io, svc).await;
}

#[cfg(test)]
#[path = "tests/tunnel.rs"]
pub(crate) mod tests;
