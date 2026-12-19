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
//! Inside, only the apps' API is served (`/api/…`; the admin pages are for the
//! private network). A tunnelled client never counts as local: its address is the
//! one Cloudflare reports (`CF-Connecting-IP`, required, never a private one), so
//! the unencrypted stream (D62) is refused and every limit is per real address.
//! Off unless the admin turned remote access on ([`KEY_ENABLED`]).

use crate::app::App;
use axum::Router;
use axum::extract::{ConnectInfo, State, WebSocketUpgrade, ws::Message};
use axum::http::{HeaderMap, StatusCode};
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
/// Tunnelled connections at once (each app uses two or three).
pub const MAX_CONNECTIONS: usize = 32;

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
    let inner = apps_only(crate::api::router(app.clone()));
    Router::new().route(E2E_PATH, get(upgrade)).with_state((app, inner))
}

/// Only the apps' API: everything else answers 404, as an unknown path would.
fn apps_only(r: Router) -> Router {
    r.layer(axum::middleware::from_fn(|req: axum::extract::Request, next: axum::middleware::Next| async move {
        if req.uri().path().starts_with("/api/") { next.run(req).await } else { StatusCode::NOT_FOUND.into_response() }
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
    let svc = inner.layer(axum::Extension(ConnectInfo(SocketAddr::new(ip, 0))));
    let svc = hyper_util::service::TowerToHyperService::new(svc);
    let _ = hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new())
        .serve_connection_with_upgrades(hyper_util::rt::TokioIo::new(tls), svc)
        .await;
}

#[cfg(test)]
#[path = "tests/tunnel.rs"]
mod tests;
