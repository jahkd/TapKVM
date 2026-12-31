//! Plain-HTTP listener (port 80).
//!
//! * Clients on the **setup hotspot** (10.42.0.0/24) get the Wi-Fi setup page
//!   (`setup.html`) and its small API, with no login: the hotspot itself is
//!   WPA2-protected with the hotspot password. Any other path (captive-portal
//!   probes like `/generate_204`, `/hotspot-detect.html`) redirects to the
//!   setup page so phones open it automatically.
//! * Everyone else is redirected to HTTPS.

use crate::app::App;
use crate::netctl::NetdRequest;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tracing::info;

pub fn is_hotspot_client(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 10 && o[1] == 42 && o[2] == 0
        }
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(|v| is_hotspot_client(&IpAddr::V4(v))).unwrap_or(false),
    }
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/setup/status", get(status))
        .route("/api/setup/scan", post(scan))
        .route("/api/setup/connect", post(connect))
        .fallback(fallback)
        .layer(axum::middleware::from_fn(crate::web::no_crawlers))
        .with_state(app)
}

/// Host part of a `Host` header without the port. Handles bracketed IPv6
/// (`[fe80::1]:80`). Returns `None` for anything that isn't a plain host name
/// or address, so nothing odd can be injected into the redirect `Location`.
pub fn host_without_port(h: &str) -> Option<String> {
    let host = if let Some(rest) = h.strip_prefix('[') {
        let end = rest.find(']')?;
        format!("[{}]", &rest[..end])
    } else {
        h.split(':').next().unwrap_or(h).to_string()
    };
    let ok = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-[]:".contains(c));
    ok.then_some(host)
}

fn https_redirect(app: &App, headers: &HeaderMap, uri: &Uri, keep: bool) -> Response {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).and_then(host_without_port).unwrap_or_else(|| "tapkvm.local".into());
    let port = if app.cfg.server.https_port == 443 { String::new() } else { format!(":{}", app.cfg.server.https_port) };
    let pq = uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
    let to = format!("https://{host}{port}{pq}");
    if keep { Redirect::permanent(&to) } else { Redirect::temporary(&to) }.into_response()
}

/// The setup page is only for a phone on the **running** setup hotspot. The
/// address alone isn't enough (security review P1): on the normal network
/// someone could give themselves a 10.42.0.x address. So the hotspot must also
/// be up, as the root helper reports it (cached status first, then a fresh ask).
async fn on_setup_hotspot(app: &App, addr: &SocketAddr) -> bool {
    if !is_hotspot_client(&addr.ip()) {
        return false;
    }
    let cached = app.wifi.lock().unwrap()["mode"] == "hotspot";
    if cached {
        return true;
    }
    matches!(app.netd.request(&NetdRequest::Status).await, Ok(r) if r.ok && r.data["mode"] == "hotspot")
}

async fn fallback(State(app): State<Arc<App>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, uri: Uri) -> Response {
    if !on_setup_hotspot(&app, &addr).await {
        // A phone can be on the hotspot a moment before this server knows that it runs. It must not
        // remember this answer: its next check has to reach the setup page (D252).
        return https_redirect(&app, &headers, &uri, !is_hotspot_client(&addr.ip()));
    }
    match uri.path() {
        "/" | "/setup" | "/setup.html" => crate::web::serve_page("setup.html", &headers).await,
        // The scripts, styles and fonts of the build (D225).
        p if p.starts_with("/assets/") => crate::web::serve_page(p.trim_start_matches('/'), &headers).await,
        "/theme.js" | "/robots.txt" | "/ai.txt" | "/logo.svg" | "/favicon-32.png" => crate::web::serve(uri.path().trim_start_matches('/')),
        "/favicon.ico" => crate::web::serve("favicon-32.png"),
        // Captive-portal probes and anything else: send them to the setup page.
        _ => Redirect::temporary("http://10.42.0.1/").into_response(),
    }
}

#[allow(clippy::result_large_err)] // the error *is* the response to send
async fn guard(app: &App, addr: &SocketAddr) -> Result<(), Response> {
    if on_setup_hotspot(app, addr).await {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, Json(json!({"error": "only available on the setup hotspot"}))).into_response())
    }
}

async fn forward(app: &App, req: NetdRequest) -> Response {
    match app.netd.request(&req).await {
        Ok(r) if r.ok => Json(r.data).into_response(),
        Ok(r) => (StatusCode::BAD_REQUEST, Json(json!({"error": r.error}))).into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": e.to_string()}))).into_response(),
    }
}

async fn status(State(app): State<Arc<App>>, ConnectInfo(addr): ConnectInfo<SocketAddr>) -> Response {
    if let Err(r) = guard(&app, &addr).await {
        return r;
    }
    let mut resp = forward(&app, NetdRequest::Status).await;
    if resp.status().is_success() {
        let body = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap_or_default();
        let v: Value = serde_json::from_slice(&body).unwrap_or_default();
        resp = Json(setup_view(&v, &app.server_name())).into_response();
    }
    resp
}

/// What the unauthenticated setup page gets (P-A7): only what it shows. Saved
/// Wi-Fi names, addresses and the event history stay with the admin page.
fn setup_view(v: &Value, server_name: &str) -> Value {
    let networks: Vec<Value> = v["networks"]
        .as_array()
        .map(|a| a.iter().map(|n| json!({ "ssid": n["ssid"], "signal": n["signal"], "security": n["security"] })).collect())
        .unwrap_or_default();
    json!({
        "networks": networks,
        "last_error": v["last_error"],
        "connecting": v["connecting"],
        "mode": v["mode"],
        "server_name": server_name,
    })
}

async fn scan(State(app): State<Arc<App>>, ConnectInfo(addr): ConnectInfo<SocketAddr>) -> Response {
    if let Err(r) = guard(&app, &addr).await {
        return r;
    }
    forward(&app, NetdRequest::Scan).await
}

async fn connect(
    State(app): State<Arc<App>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(b): Json<crate::api::WifiConnect>,
) -> Response {
    if let Err(r) = guard(&app, &addr).await {
        return r;
    }
    info!("setup page ({}) asked to join Wi-Fi '{}'", addr.ip(), b.ssid);
    // Changes the box's network without a sign-in (physical proximity is the
    // credential): always in the audit trail, with the result (D60).
    let ssid: String = b.ssid.chars().filter(|c| !c.is_control()).take(64).collect();
    let r = forward(&app, NetdRequest::Connect { ssid: b.ssid, password: b.password, hidden: false }).await;
    let result = if r.status().is_success() { "ok".to_string() } else { format!("failed ({})", r.status().as_u16()) };
    crate::api::audit(&app, "setup-hotspot", &addr.ip().to_string(), "wifi.connect", &ssid, &result);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirect_host_parsing() {
        assert_eq!(host_without_port("tapkvm.local:80"), Some("tapkvm.local".into()));
        assert_eq!(host_without_port("192.168.1.5"), Some("192.168.1.5".into()));
        assert_eq!(host_without_port("[fe80::1]:80"), Some("[fe80::1]".into()));
        assert_eq!(host_without_port("[fe80::1]"), Some("[fe80::1]".into()));
        assert_eq!(host_without_port("evil.com/x?y"), None, "no injection into the Location header");
    }

    #[test]
    fn hotspot_subnet() {
        assert!(is_hotspot_client(&"10.42.0.17".parse().unwrap()));
        assert!(!is_hotspot_client(&"10.42.1.17".parse().unwrap()));
        assert!(!is_hotspot_client(&"192.168.1.5".parse().unwrap()));
        assert!(is_hotspot_client(&"::ffff:10.42.0.9".parse().unwrap()));
    }
}
