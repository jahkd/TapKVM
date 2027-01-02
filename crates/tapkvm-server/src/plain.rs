//! Optional unencrypted video on the local network (DECISIONS.md D62).
//!
//! For boards too weak to encrypt the stream (after ChaCha20, D59, this should
//! rarely be needed). Off by default; turning it on is `security.manage` +
//! elevation, audited, and shows as a **failed** check on the Security checks
//! page (SOC 2 CC6.7: data in transit is encrypted) for as long as it's on.
//!
//! What stays encrypted: sign-in, passwords, the app's device token, every REST
//! call and remote control. How:
//! 1. The app asks over HTTPS (`POST /api/stream/plain-token`) for a single-use
//!    60 s token. It's only given to local addresses, while the setting is on.
//! 2. It connects to `ws://<device>:<port>/api/stream` (this listener, local
//!    addresses only) with that token. Plain tokens work only here, and the
//!    HTTPS stream doesn't accept them, so a sniffed token is useless.
//! 3. The connection is view-only: remote control is refused. It's re-checked
//!    every 5 s against the app's device sign-in and the setting, so revoking
//!    the device or turning the setting off ends it.
//!
//! Browsers can't use this (an https page can't open ws://); they keep using
//! the encrypted preview.

use crate::app::App;
use axum::{
    Router,
    extract::{ConnectInfo, Query, State, WebSocketUpgrade},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tracing::{info, warn};

pub const DEFAULT_PORT: u16 = 8090;
pub const KEY_ENABLED: &str = "stream.plain_lan";
pub const KEY_PORT: &str = "stream.plain_port";

static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn enabled(app: &App) -> bool {
    app.setting_bool(KEY_ENABLED, false)
}

pub fn port(app: &App) -> u16 {
    app.db.setting(KEY_PORT).ok().flatten().and_then(|v| v.parse().ok()).filter(|p| *p >= 1024).unwrap_or(DEFAULT_PORT)
}

/// Is the listener currently up?
pub fn running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

async fn upgrade(
    State(app): State<Arc<App>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Query(q): Query<crate::stream::StreamQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    if !crate::stream::is_local(&addr.ip()) || !enabled(&app) {
        return StatusCode::FORBIDDEN.into_response();
    }
    ws.max_message_size(64 * 1024).on_upgrade(move |sock| crate::stream::handle_with(sock, app, addr, true, q.display()))
}

/// The unencrypted listener's only route.
pub fn router(app: Arc<App>) -> Router {
    Router::new().route("/api/stream", get(upgrade)).with_state(app).layer(axum::middleware::from_fn(crate::web::no_crawlers))
}

/// Keeps the listener in step with the setting: starts it when turned on,
/// stops it (and new connections) when turned off. Live connections are ended
/// by the stream's own 5 s re-check.
pub async fn run(app: Arc<App>) {
    loop {
        if enabled(&app) && !running() {
            let p = port(&app);
            let addr: SocketAddr = match format!("{}:{p}", app.cfg.server.bind).parse() {
                Ok(a) => a,
                Err(e) => {
                    warn!("unencrypted LAN stream: bad address: {e}");
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    continue;
                }
            };
            match tokio::net::TcpListener::bind(addr).await {
                Ok(l) => {
                    RUNNING.store(true, Ordering::Relaxed);
                    warn!("UNENCRYPTED video stream for the local network on ws://{addr}/api/stream (D62)");
                    let r = router(app.clone());
                    let stop_app = app.clone();
                    let stop = async move {
                        while enabled(&stop_app) && port(&stop_app) == p {
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                    };
                    let end = axum::serve(l, r.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(stop).await;
                    if let Err(e) = end {
                        warn!("the unencrypted stream listener failed: {e}");
                    }
                    RUNNING.store(false, Ordering::Relaxed);
                    info!("unencrypted LAN stream listener stopped");
                }
                Err(e) => {
                    warn!("unencrypted LAN stream: cannot listen on {addr}: {e}");
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn local_addresses() {
        use crate::stream::is_local;
        for a in ["192.168.1.5", "10.0.0.2", "172.16.4.4", "169.254.1.1", "127.0.0.1", "::1", "fd00::5", "fe80::1", "::ffff:192.168.1.9"] {
            assert!(is_local(&a.parse().unwrap()), "{a}");
        }
        for a in ["8.8.8.8", "100.64.0.1", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!is_local(&a.parse().unwrap()), "{a}");
        }
    }
}
