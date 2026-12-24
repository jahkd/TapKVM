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
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tapkvm_reach::E2E_PATH;
use tracing::{info, warn};

pub const KEY_ENABLED: &str = "tunnel.enabled";
/// The tunnel's public hostname, as set in Cloudflare (e.g. kvm.example.com).
pub const KEY_HOST: &str = "tunnel.host";
/// Setting: the admin page through the tunnel, for administrators' apps (D185). Off by default.
pub const KEY_ADMIN_PAGE: &str = "tunnel.admin_page";
/// Tunnelled connections at once (each app uses two or three).
pub const MAX_CONNECTIONS: usize = 32;
/// Added to the target of each audit entry made through the tunnel (D175).
pub const AUDIT_MARK: &str = " (through the tunnel)";

static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_CONNECTIONS);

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
    serve_in(app, socket_dir()).await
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
    let inner = apps_only(app.clone(), crate::api::router(app.clone()));
    Router::new().route(E2E_PATH, get(upgrade)).with_state((app, inner))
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
fn apps_only(app: Arc<App>, r: Router) -> Router {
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
            }
            TUNNELLED.scope((), next.run(req)).await
        }
    }))
}

async fn upgrade(State((app, inner)): State<(Arc<App>, Router)>, h: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !enabled(&app) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(ip) = client_ip(&h) else {
        warn!("tunnel: a connection without Cloudflare's client address was refused");
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(permit) = SLOTS.try_acquire() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    ws.max_message_size(4 * tapkvm_reach::pipe::CHUNK).on_upgrade(move |socket| async move {
        let _permit = permit;
        carry(socket, inner, ip).await;
    })
}

/// One tunnelled connection: the box's TLS inside the WebSocket, then the apps' API.
async fn carry(socket: axum::extract::ws::WebSocket, inner: Router, ip: IpAddr) {
    let (sink, stream) = socket.split();
    let rx = stream.map(|m| match m {
        Ok(Message::Binary(b)) => Ok(Some(b.to_vec())),
        Ok(Message::Close(_)) | Err(_) => Err(()),
        Ok(_) => Ok(None),
    });
    let tx = sink.with(|b: Vec<u8>| async move { Ok::<_, axum::Error>(Message::Binary(b.into())) });
    let bytes = tapkvm_reach::pipe::pipe(rx, Box::pin(tx));
    let Some(cfg) = crate::tls_server::active_config() else { return };
    let tls = match tokio::time::timeout(Duration::from_secs(15), tokio_rustls::TlsAcceptor::from(cfg).accept(bytes)).await {
        Ok(Ok(t)) => t,
        _ => return,
    };
    let svc = inner.layer(axum::Extension(ConnectInfo(SocketAddr::new(ip, 0)))).layer(axum::Extension(Tunnelled));
    let svc = hyper_util::service::TowerToHyperService::new(svc);
    let _ = hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new())
        .serve_connection_with_upgrades(hyper_util::rt::TokioIo::new(tls), svc)
        .await;
}

#[cfg(test)]
#[path = "tests/tunnel.rs"]
mod tests;
