//! The tunnel listener (D159) with the real API behind it: what cloudflared would
//! send (a WebSocket with CF-Connecting-IP), the app's TLS pinned to the box inside.

use super::*;
use crate::tests::test_app;
use futures_util::{SinkExt, StreamExt};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use sha2::Digest;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::{Message as WsMsg, client::IntoClientRequest};

#[derive(Debug)]
struct Pin(String);

impl rustls::client::danger::ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        end: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        let fp: String = sha2::Sha256::digest(end).iter().map(|b| format!("{b:02x}")).collect();
        if fp == self.0 { Ok(rustls::client::danger::ServerCertVerified::assertion()) } else { Err(rustls::Error::General("pin".into())) }
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &tapkvm_reach::tls::provider().signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &tapkvm_reach::tls::provider().signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        tapkvm_reach::tls::provider().signature_verification_algorithms.supported_schemes()
    }
}

/// The box's TLS settings made active, as `serve` does (once for every test:
/// they are the process's); returns the fingerprint.
pub(crate) fn active_tls() -> String {
    static FP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    FP.get_or_init(|| {
        let dir = crate::testtmp::dir("tunnel-tls");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = crate::tls::ensure(&dir, "pi").unwrap();
        let cfg = crate::tls_server::server_config(&f.cert, &f.key, crate::tls_server::CipherOrder::Auto).unwrap();
        crate::tls_server::set_active(axum_server::tls_rustls::RustlsConfig::from_config(Arc::new(cfg)), &f.cert, &f.key);
        f.fingerprint
    })
    .clone()
}

pub(crate) async fn listener(app: Arc<App>) -> SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, relay(app)).await });
    a
}

/// One HTTP/1.1 request through the tunnel as cloudflared would carry it; the
/// answer's status line and body, or the WebSocket refusal.
async fn through(addr: SocketAddr, cf_ip: Option<&str>, fp: &str, req: &str) -> Result<(u16, String), String> {
    let mut tls = dial(addr, cf_ip, fp).await?;
    tls.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tls.read_to_end(&mut out).await;
    let out = String::from_utf8_lossy(&out).to_string();
    let status = out.split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or(format!("no answer: {out:?}"))?;
    Ok((status, out.split("\r\n\r\n").nth(1).unwrap_or("").to_string()))
}

/// The app's TLS connection through the tunnel, before any request.
pub(crate) async fn dial(addr: SocketAddr, cf_ip: Option<&str>, fp: &str) -> Result<AppTls, String> {
    let mut r = format!("ws://{addr}{E2E_PATH}").into_client_request().unwrap();
    if let Some(ip) = cf_ip {
        r.headers_mut().insert("cf-connecting-ip", ip.parse().unwrap());
    }
    let (ws, _) = tokio_tungstenite::connect_async(r).await.map_err(|e| e.to_string())?;
    let (sink, stream) = ws.split();
    let rx = stream.map(|m| match m {
        Ok(WsMsg::Binary(b)) => Ok(Some(b.to_vec())),
        Ok(WsMsg::Close(_)) | Err(_) => Err(()),
        Ok(_) => Ok(None),
    });
    let tx = sink.with(|b: Vec<u8>| async move { Ok::<_, tokio_tungstenite::tungstenite::Error>(WsMsg::Binary(b.into())) });
    let bytes = tapkvm_reach::pipe::pipe(rx, Box::pin(tx));
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(tapkvm_reach::tls::provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pin(fp.into())))
        .with_no_client_auth();
    tokio_rustls::TlsConnector::from(Arc::new(cfg)).connect(ServerName::try_from("pi").unwrap(), bytes).await.map_err(|e| e.to_string())
}

fn get(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: kvm.example.com\r\nConnection: close\r\n\r\n")
}

/// Off unless turned on; on, the apps' API answers through the box's own TLS, the
/// admin pages do not, and a connection without Cloudflare's client address (or
/// with a local one) is refused.
#[tokio::test(flavor = "multi_thread")]
async fn the_tunnel_serves_the_apps_api_end_to_end() {
    let fp = active_tls();
    let (app, _rx) = test_app();
    let addr = listener(app.clone()).await;
    let off = through(addr, Some("203.0.113.7"), &fp, &get("/api/info")).await.unwrap_err();
    assert!(off.contains("404"), "off by default: {off}");
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let (st, body) = through(addr, Some("203.0.113.7"), &fp, &get("/api/info")).await.unwrap();
    assert_eq!(st, 200, "{body}");
    assert!(body.contains("\"name\":\"test\""), "the box's own info: {body}");
    for page in ["/", "/index.html", "/admin", "/theme.js"] {
        assert_eq!(through(addr, Some("203.0.113.7"), &fp, &get(page)).await.unwrap().0, 404, "{page}: the admin pages are not served");
    }
    for bad in [None, Some("192.168.1.20"), Some("127.0.0.1"), Some("not an address"), Some("0.0.0.0")] {
        let e = through(addr, bad, &fp, &get("/api/info")).await.unwrap_err();
        assert!(e.contains("400"), "{bad:?}: {e}");
    }
    let wrong = "00".repeat(32);
    assert!(through(addr, Some("203.0.113.7"), &wrong, &get("/api/info")).await.unwrap_err().contains("pin"));
}

/// The details of a device and the stream reports also come through the tunnel (D259, D262). They
/// are inside the TLS of the app: what the tunnel carries has no readable part of them.
#[tokio::test(flavor = "multi_thread")]
async fn details_and_reports_come_through_the_tunnel() {
    use tapkvm_proto::{Control, StreamReport};
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let token = app_token(&app, "viewer", crate::tests::VIEWER_PW.as_str(), "tablet").await;
    let tls = dial(listener(app.clone()).await, Some("203.0.113.7"), &fp).await.unwrap();
    let (mut ws, _) = tokio_tungstenite::client_async("ws://pi/api/stream", tls).await.unwrap();
    let text = |c: Control| WsMsg::Text(c.to_json().into());
    ws.send(text(Control::Auth { token })).await.unwrap();
    let wait = async |ws: &mut tokio_tungstenite::WebSocketStream<AppTls>, want: fn(&Control) -> bool| {
        loop {
            let m = tokio::time::timeout(Duration::from_secs(10), ws.next()).await.expect("an answer").unwrap().unwrap();
            if let WsMsg::Text(t) = m
                && want(&Control::from_json(&t).unwrap())
            {
                return;
            }
        }
    };
    wait(&mut ws, |c| matches!(c, Control::AuthOk { .. })).await;
    let me = Control::ClientInfo {
        app: "TapKVM".into(),
        system: "Android 14".into(),
        playing: "OpenH264".into(),
        hardware: "none".into(),
        keep: false,
    };
    for c in [me, Control::StreamReport(StreamReport { seconds: 10.0, ..Default::default() }), Control::Ping { t: 3 }] {
        ws.send(text(c)).await.unwrap();
    }
    wait(&mut ws, |c| matches!(c, Control::Pong { t: 3 })).await;
    let id = app.hub.viewers_json()[0]["id"].as_u64().unwrap();
    assert_eq!(app.hub.about(id).unwrap().system, "Android 14");
    let r = app.hub.reports(id).expect("the box takes reports from this viewer");
    assert_eq!(r["snapshots"], serde_json::json!([]), "one in the first seconds does not count");
}

/// A tunnelled client is its real (Cloudflare-reported) address, never local:
/// what it does is logged with that address, and the unencrypted stream (local
/// network only, D62) is refused before anything else.
#[tokio::test(flavor = "multi_thread")]
async fn a_tunnelled_client_is_never_local() {
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let addr = listener(app.clone()).await;
    // An app's sign-in (an admin-page sign-in is not served through the tunnel, D174).
    let body = r#"{"username":"nobody","password":"wrong","device":{"name":"Phone","platform":"android"}}"#;
    let login = format!(
        "POST /api/login HTTP/1.1\r\nHost: kvm.example.com\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let (st, _) = through(addr, Some("203.0.113.7"), &fp, &login).await.unwrap();
    assert_eq!(st, 401);
    let rows = app.db.audit_list(20, None, "").unwrap();
    assert!(
        rows.iter().any(|r| r.action == "login" && r.ip == "203.0.113.7"),
        "{:?}",
        rows.iter().map(|r| (&r.action, &r.ip)).collect::<Vec<_>>()
    );
    assert!(
        client_ip(&[("cf-connecting-ip", "10.0.0.5")].into_iter().map(|(k, v)| (k.parse().unwrap(), v.parse().unwrap())).collect())
            .is_none()
    );
    assert!(!crate::stream::is_local(&"203.0.113.7".parse().unwrap()));
}

/// The hostname the apps get is the admin's, checked; none while remote access is off.
#[test]
fn the_host_is_shown_only_when_on() {
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_HOST, " KVM.example.com ").unwrap();
    assert_eq!(host(&app), None);
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    assert_eq!(host(&app).as_deref(), Some("kvm.example.com"));
    app.db.set_setting(KEY_HOST, "http://10.0.0.5:8080").unwrap();
    assert_eq!(host(&app), None);
}

/// `/api/info` names the tunnel while remote access is on, so an app on the
/// private network learns where to go when it is away; `null` otherwise.
#[tokio::test(flavor = "multi_thread")]
async fn info_names_the_tunnel_while_on() {
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let addr = listener(app.clone()).await;
    let info = |b: &str| serde_json::from_str::<serde_json::Value>(b).unwrap()["tunnel"].clone();
    let (_, b) = through(addr, Some("203.0.113.7"), &fp, &get("/api/info")).await.unwrap();
    assert_eq!(info(&b), serde_json::Value::Null, "no hostname set");
    app.db.set_setting(KEY_HOST, "kvm.example.com").unwrap();
    let (_, b) = through(addr, Some("203.0.113.7"), &fp, &get("/api/info")).await.unwrap();
    assert_eq!(info(&b), "kvm.example.com");
}

/// The real listener: a Unix socket that cloudflared's user can open (0666 in a
/// 0755 folder), serving the same as above.
#[tokio::test(flavor = "multi_thread")]
async fn the_listener_is_a_unix_socket_cloudflared_can_open() {
    use std::os::unix::fs::PermissionsExt;
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let dir = crate::testtmp::dir("tunnel-sock");
    let _ = std::fs::remove_dir_all(&dir);
    tokio::spawn(serve_in(app, dir.clone()));
    let path = dir.join("e2e.sock");
    for _ in 0..100 {
        if path.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o666);
    let unix = tokio::net::UnixStream::connect(&path).await.unwrap();
    let mut r = format!("ws://localhost{E2E_PATH}").into_client_request().unwrap();
    r.headers_mut().insert("cf-connecting-ip", "198.51.100.4".parse().unwrap());
    let (ws, _) = tokio_tungstenite::client_async(r, unix).await.unwrap();
    let (sink, stream) = ws.split();
    let rx = stream.map(|m| match m {
        Ok(WsMsg::Binary(b)) => Ok(Some(b.to_vec())),
        Ok(WsMsg::Close(_)) | Err(_) => Err(()),
        Ok(_) => Ok(None),
    });
    let tx = sink.with(|b: Vec<u8>| async move { Ok::<_, tokio_tungstenite::tungstenite::Error>(WsMsg::Binary(b.into())) });
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(tapkvm_reach::tls::provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pin(fp)))
        .with_no_client_auth();
    let mut tls = tokio_rustls::TlsConnector::from(Arc::new(cfg))
        .connect(ServerName::try_from("pi").unwrap(), tapkvm_reach::pipe::pipe(rx, Box::pin(tx)))
        .await
        .unwrap();
    tls.write_all(get("/api/info").as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tls.read_to_end(&mut out).await;
    assert!(String::from_utf8_lossy(&out).starts_with("HTTP/1.1 200"), "{}", String::from_utf8_lossy(&out));
}

/// A pairing link names the tunnel while remote access is on, so an app away from the
/// box's network can pair through it, with the certificate in the link pinned (D176).
#[test]
fn a_pairing_link_names_the_tunnel_while_remote_access_is_on() {
    let (app, _rx) = test_app();
    assert_eq!(pairing_link(&app, "kvm.lan", "123456"), format!("tapkvm://pair?host=kvm.lan&code=123456&fp={}", app.tls_fingerprint));
    app.db.set_setting(KEY_HOST, "kvm.example.com").unwrap();
    assert!(!pairing_link(&app, "kvm.lan", "123456").contains("tunnel="), "remote access off: no tunnel");
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    assert_eq!(
        pairing_link(&app, "kvm.lan", "123456"),
        format!("tapkvm://pair?host=kvm.lan&code=123456&fp={}&tunnel=kvm.example.com", app.tls_fingerprint)
    );
}

/// Pairing through the tunnel (D176): the right code gives a device token, each try is
/// logged with the real (Cloudflare-reported) address, and a wrong code counts toward
/// that address's limit, as on the private network.
#[tokio::test(flavor = "multi_thread")]
async fn pairing_works_through_the_tunnel_and_is_logged_with_the_real_address() {
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let addr = listener(app.clone()).await;
    let post = |body: String| {
        format!(
            "POST /api/pair HTTP/1.1\r\nHost: kvm.example.com\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    };
    let device = r#""device":{"name":"Phone","platform":"android"}"#;
    let (st, _) = through(addr, Some("203.0.113.8"), &fp, &post(format!(r#"{{"code":"000000",{device}}}"#))).await.unwrap();
    assert_eq!(st, 401, "a wrong code");
    let uid = app.db.user_by_name("admin").unwrap().unwrap().id;
    let code = app.sessions.create_pairing(uid, std::time::Duration::from_secs(600));
    let (st, body) = through(addr, Some("203.0.113.8"), &fp, &post(format!(r#"{{"code":"{code}",{device}}}"#))).await.unwrap();
    assert_eq!(st, 200, "{body}");
    assert!(body.contains("\"token\""), "{body}");
    let rows = app.db.audit_list(20, None, "").unwrap();
    let pairs: Vec<_> = rows.iter().filter(|r| r.action == "pair").map(|r| (r.ip.as_str(), r.result.as_str())).collect();
    assert!(
        pairs.contains(&("203.0.113.8", "ok")) && pairs.iter().any(|(ip, r)| *ip == "203.0.113.8" && r.starts_with("failed")),
        "{pairs:?}"
    );
    let d = app.db.list_devices().unwrap();
    assert!(d.iter().any(|d| d.name == "Phone" && d.user_id == uid), "the phone is a device of the user");
}

/// A JSON POST through the tunnel, with extra header lines (`Cookie: …\r\n`).
fn post_json(path: &str, body: &str, extra: &str) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: kvm.example.com\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}",
        body.len()
    )
}

/// D174: through the tunnel only the routes the apps use answer. The admin API is
/// not there (404), even for a route that exists on the private network.
#[tokio::test(flavor = "multi_thread")]
async fn the_tunnel_serves_only_the_routes_the_apps_use() {
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let addr = listener(app.clone()).await;
    for path in ["/api/users", "/api/status", "/api/session", "/api/audit", "/api/settings", "/api/tunnel", "/metrics"] {
        assert_eq!(through(addr, Some("203.0.113.7"), &fp, &get(path)).await.unwrap().0, 404, "{path}");
    }
    for path in ["/api/elevate", "/api/login/code", "/api/logout", "/api/session/stream-token", "/api/stream/plain-token"] {
        assert_eq!(through(addr, Some("203.0.113.7"), &fp, &post_json(path, "{}", "")).await.unwrap().0, 404, "{path}");
    }
    // The apps' own routes are there.
    assert_eq!(through(addr, Some("203.0.113.7"), &fp, &get("/api/info")).await.unwrap().0, 200);
    let (st, _) = through(addr, Some("203.0.113.7"), &fp, &get("/api/client/update?platform=linux-x86_64&version=1.0.0")).await.unwrap();
    assert_eq!(st, 401, "the update check is there, and needs an app sign-in");
    assert_eq!(through(addr, Some("203.0.113.7"), &fp, &get("/api/client/download/linux-x86_64")).await.unwrap().0, 401);
    let body = format!(
        r#"{{"username":"viewer","password":"{}","device":{{"name":"Phone","platform":"android"}}}}"#,
        crate::tests::VIEWER_PW.as_str()
    );
    let (st, b) = through(addr, Some("203.0.113.7"), &fp, &post_json("/api/login", &body, "")).await.unwrap();
    assert_eq!(st, 200, "an app sign-in works through the tunnel: {b}");
    let token = serde_json::from_str::<serde_json::Value>(&b).unwrap()["token"].as_str().unwrap().to_string();
    let auth = format!(
        "GET /api/client/update?platform=linux-x86_64&version=1.0.0 HTTP/1.1\r\nHost: kvm.example.com\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    );
    assert_eq!(through(addr, Some("203.0.113.7"), &fp, &auth).await.unwrap().0, 200, "the app's token opens its routes");
}

/// D174: an admin-page sign-in (no `device`) is refused through the tunnel, with
/// the right password too: no cookie comes back.
#[tokio::test(flavor = "multi_thread")]
async fn a_web_sign_in_is_refused_through_the_tunnel() {
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let addr = listener(app.clone()).await;
    let body = format!(r#"{{"username":"admin","password":"{}"}}"#, crate::tests::ADMIN_PW.as_str());
    let (st, b) = through(addr, Some("203.0.113.7"), &fp, &post_json("/api/login", &body, "")).await.unwrap();
    assert_eq!(st, 403, "{b}");
    assert!(!b.contains("csrf"), "{b}");
    let rows = app.db.audit_list(20, None, "").unwrap();
    assert!(!rows.iter().any(|r| r.action == "login.web" && r.result == "ok"), "no web sign-in was made");
}

/// D174: a cookie of the admin page, made on the private network, opens nothing
/// through the tunnel.
#[tokio::test(flavor = "multi_thread")]
async fn a_cookie_from_the_private_network_is_refused_through_the_tunnel() {
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let addr = listener(app.clone()).await;
    let mut lan = crate::tests::Http::new(&app);
    assert_eq!(lan.login_web("admin", crate::tests::ADMIN_PW.as_str(), None).await.status, axum::http::StatusCode::OK);
    let cookie = lan.cookie.clone().unwrap();
    let with_cookie = |path: &str| {
        format!("GET {path} HTTP/1.1\r\nHost: kvm.example.com\r\nCookie: tapkvm_session={cookie}\r\nConnection: close\r\n\r\n")
    };
    let (st, b) = through(addr, Some("203.0.113.7"), &fp, &with_cookie("/api/users")).await.unwrap();
    assert!(st == 401 || st == 404, "{st} {b}");
    assert!(!b.contains("\"admin\""), "{b}");
    let (st, _) =
        through(addr, Some("203.0.113.7"), &fp, &with_cookie("/api/client/update?platform=linux-x86_64&version=1.0.0")).await.unwrap();
    assert_eq!(st, 401, "a web cookie is not an app sign-in, on an app route too");
}

/// D175: what is done through the tunnel says so in the audit trail, and the
/// chain still verifies.
#[tokio::test(flavor = "multi_thread")]
async fn audit_entries_made_through_the_tunnel_say_so() {
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let addr = listener(app.clone()).await;
    let body = format!(
        r#"{{"username":"viewer","password":"{}","device":{{"name":"Phone","platform":"android"}}}}"#,
        crate::tests::VIEWER_PW.as_str()
    );
    assert_eq!(through(addr, Some("203.0.113.7"), &fp, &post_json("/api/login", &body, "")).await.unwrap().0, 200);
    let mut lan = crate::tests::Http::new(&app);
    lan.login_device("viewer", crate::tests::VIEWER_PW.as_str(), "Laptop").await;
    let rows = app.db.audit_list(20, None, "").unwrap();
    let dev: Vec<_> = rows.iter().filter(|r| r.action == "login.device").map(|r| r.target.as_str()).collect();
    assert!(dev.iter().any(|t| t.starts_with("Phone") && t.ends_with(crate::tunnel::AUDIT_MARK)), "{dev:?}");
    assert!(dev.iter().any(|t| t.starts_with("Laptop") && !t.contains(crate::tunnel::AUDIT_MARK)), "{dev:?}");
    assert!(app.db.audit_verify().unwrap().ok);
}

/// D175: wrong pairing codes through the tunnel have a budget of their own. They do
/// not cancel the open codes of people on the private network.
#[tokio::test(flavor = "multi_thread")]
async fn tunnelled_wrong_pairing_codes_do_not_cancel_the_codes_of_the_private_network() {
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let addr = listener(app.clone()).await;
    let uid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    let code = app.sessions.create_pairing(uid, std::time::Duration::from_secs(600));
    for _ in 0..crate::auth::PAIR_FAIL_BUDGET - 1 {
        assert!(!app.sessions.pairing_failed());
    }
    let body = r#"{"code":"000000","device":{"name":"Phone","platform":"android"}}"#;
    assert_eq!(through(addr, Some("203.0.113.9"), &fp, &post_json("/api/pair", body, "")).await.unwrap().0, 401);
    let lan = crate::tests::Http::new(&app);
    let r = lan.post("/api/pair", serde_json::json!({ "code": code, "device": { "name": "TV", "platform": "linux" } })).await;
    assert_eq!(r.status, axum::http::StatusCode::OK, "the private network's code still works: {}", r.json);
    // The tunnel's own budget: once spent, pairing through the tunnel waits.
    for _ in 0..crate::auth::TUNNEL_PAIR_BUDGET {
        app.sessions.tunnel.pair_failed();
    }
    let code = app.sessions.create_pairing(uid, std::time::Duration::from_secs(600));
    let body = format!(r#"{{"code":"{code}","device":{{"name":"Phone","platform":"android"}}}}"#);
    assert_eq!(through(addr, Some("198.51.100.3"), &fp, &post_json("/api/pair", &body, "")).await.unwrap().0, 429);
}

/// D175: wrong sign-ins through the tunnel, from all addresses together, have one
/// budget. Once spent, sign-ins through the tunnel wait; the private network does not.
#[tokio::test(flavor = "multi_thread")]
async fn tunnelled_sign_ins_share_one_failure_budget() {
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let addr = listener(app.clone()).await;
    for _ in 0..crate::auth::TUNNEL_LOGIN_BUDGET - 1 {
        app.sessions.tunnel.login_failed();
    }
    let dev = r#""device":{"name":"Phone","platform":"android"}"#;
    let wrong = format!(r#"{{"username":"viewer","password":"wrong-password",{dev}}}"#);
    assert_eq!(through(addr, Some("203.0.113.20"), &fp, &post_json("/api/login", &wrong, "")).await.unwrap().0, 401);
    let right = format!(r#"{{"username":"viewer","password":"{}",{dev}}}"#, crate::tests::VIEWER_PW.as_str());
    assert_eq!(through(addr, Some("203.0.113.21"), &fp, &post_json("/api/login", &right, "")).await.unwrap().0, 429);
    let mut lan = crate::tests::Http::new(&app);
    assert_eq!(lan.login_device("viewer", crate::tests::VIEWER_PW.as_str(), "TV").await.status, axum::http::StatusCode::OK);
}

// ------------------------------------------- the admin page through the tunnel (D185)

/// An app sign-in of `user` made on the private network: its token.
async fn app_token(app: &Arc<App>, user: &str, pw: &str, device: &str) -> String {
    let mut c = crate::tests::Http::new(app);
    assert_eq!(c.login_device(user, pw, device).await.status, StatusCode::OK);
    c.bearer.unwrap()
}

fn bearer_line(token: &str) -> String {
    format!("Authorization: Bearer {token}\r\n")
}

fn get_as(path: &str, cookie: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: kvm.example.com\r\nCookie: tapkvm_session={cookie}\r\nConnection: close\r\n\r\n")
}

const AWAY: Option<&str> = Some("203.0.113.7");

/// A box with remote access and the admin page over the internet on, its listener,
/// and an administrator's app.
async fn remote_page() -> (String, Arc<App>, SocketAddr, String) {
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    app.db.set_setting(KEY_ADMIN_PAGE, "1").unwrap();
    let addr = listener(app.clone()).await;
    let token = app_token(&app, "admin", crate::tests::ADMIN_PW.as_str(), "Phone").await;
    (fp, app, addr, token)
}

/// Open the admin page from away with the administrator's password: its session.
async fn open_away(fp: &str, addr: SocketAddr, token: &str) -> String {
    let body = format!(r#"{{"password":"{}"}}"#, crate::tests::ADMIN_PW.as_str());
    let (st, b) = through(addr, AWAY, fp, &post_json("/api/admin-page/open", &body, &bearer_line(token))).await.unwrap();
    assert_eq!(st, 200, "{b}");
    serde_json::from_str::<serde_json::Value>(&b).unwrap()["session"].as_str().unwrap().to_string()
}

/// The switch is off by default: the right password opens nothing from away.
#[tokio::test(flavor = "multi_thread")]
async fn the_admin_page_is_closed_through_the_tunnel_until_it_is_turned_on() {
    let (fp, app, addr, token) = remote_page().await;
    app.db.set_setting(KEY_ADMIN_PAGE, "0").unwrap();
    let body = format!(r#"{{"password":"{}"}}"#, crate::tests::ADMIN_PW.as_str());
    let (st, b) = through(addr, AWAY, &fp, &post_json("/api/admin-page/open", &body, &bearer_line(&token))).await.unwrap();
    assert_eq!(st, 403, "{b}");
    assert!(!b.contains("session\":"), "{b}");
}

/// From away the app's sign-in is not enough: the check is the one of Elevate.
#[tokio::test(flavor = "multi_thread")]
async fn opening_the_admin_page_from_away_asks_for_the_code_or_password() {
    let (fp, app, addr, token) = remote_page().await;
    let open = |body: &str| post_json("/api/admin-page/open", body, &bearer_line(&token));
    let (st, b) = through(addr, AWAY, &fp, &open("{}")).await.unwrap();
    assert_eq!(st, 401, "{b}");
    assert!(b.contains("confirm_required"), "{b}");
    let (st, b) = through(addr, AWAY, &fp, &open(r#"{"password":"not-the-password"}"#)).await.unwrap();
    assert_eq!(st, 401, "{b}");
    let page = open_away(&fp, addr, &token).await;
    let (st, b) = through(addr, AWAY, &fp, &get_as("/api/users", &page)).await.unwrap();
    assert_eq!(st, 200, "the admin API answers this session: {b}");
    assert_eq!(through(addr, AWAY, &fp, &get_as("/", &page)).await.unwrap().0, 200, "and the page itself");
    let rows = app.db.audit_list(20, None, "").unwrap();
    assert!(rows.iter().any(|r| r.action == "admin_page.open" && r.result == "ok" && r.target.ends_with(crate::tunnel::AUDIT_MARK)));
    assert!(rows.iter().any(|r| r.action == "admin_page.open" && r.result != "ok"), "the wrong password is in the trail");
}

/// On the private network the app's sign-in opens it, and that session does not
/// work from away: it was made without the check.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_opened_at_home_needs_no_code_and_does_not_work_from_away() {
    let (fp, app, addr, token) = remote_page().await;
    let mut lan = crate::tests::Http::new(&app);
    lan.bearer = Some(token);
    let r = lan.post("/api/admin-page/open", serde_json::json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let page = r.json["session"].as_str().unwrap().to_string();
    lan.bearer = None;
    lan.cookie = Some(page.clone());
    assert_eq!(lan.get("/api/users").await.status, StatusCode::OK);
    assert_eq!(through(addr, AWAY, &fp, &get_as("/api/users", &page)).await.unwrap().0, 404);
}

/// An account that can only watch gets no admin page, at home or away.
#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_cannot_open_the_admin_page_from_the_app() {
    let (fp, app, addr, _) = remote_page().await;
    let pw = crate::tests::VIEWER_PW.as_str();
    let token = app_token(&app, "viewer", pw, "Tablet").await;
    let mut lan = crate::tests::Http::new(&app);
    lan.bearer = Some(token.clone());
    assert_eq!(lan.post("/api/admin-page/open", serde_json::json!({ "password": pw })).await.status, StatusCode::FORBIDDEN);
    let set = serde_json::json!({ "on": false, "password": pw });
    assert_eq!(lan.post("/api/admin-page", set).await.status, StatusCode::FORBIDDEN);
    let body = format!(r#"{{"password":"{pw}"}}"#);
    let (st, b) = through(addr, AWAY, &fp, &post_json("/api/admin-page/open", &body, &bearer_line(&token))).await.unwrap();
    assert_eq!(st, 403, "{b}");
}

/// Only an administrator opens the page from away (D185). Every other account that
/// can use the admin page opens it at home only, also with the right password.
#[tokio::test(flavor = "multi_thread")]
async fn only_an_administrator_opens_the_admin_page_from_away() {
    let (fp, app, addr, _) = remote_page().await;
    let pw = crate::tests::VIEWER_PW.as_str();
    let id = app.db.user_by_name("viewer").unwrap().unwrap().id;
    let body = format!(r#"{{"password":"{pw}"}}"#);
    // Operator, Auditor, User manager, System administrator; then the Security officer.
    for (group, away) in [(2, 403), (3, 403), (6, 403), (7, 403), (5, 200)] {
        app.db.set_user_access(id, &[group], &Default::default()).unwrap();
        let token = app_token(&app, "viewer", pw, "Tablet").await;
        let (st, b) = through(addr, AWAY, &fp, &post_json("/api/admin-page/open", &body, &bearer_line(&token))).await.unwrap();
        assert_eq!(st, away, "group {group}: {b}");
        let get = format!("GET /api/admin-page HTTP/1.1\r\nHost: kvm.example.com\r\n{}Connection: close\r\n\r\n", bearer_line(&token));
        let (_, b) = through(addr, AWAY, &fp, &get).await.unwrap();
        let can = serde_json::from_str::<serde_json::Value>(&b).unwrap()["can_open"].as_bool();
        assert_eq!(can, Some(away == 200), "group {group}: the app shows the button only when it works");
        let mut lan = crate::tests::Http::new(&app);
        lan.bearer = Some(token);
        let r = lan.post("/api/admin-page/open", serde_json::json!({})).await;
        assert_eq!(r.status, StatusCode::OK, "group {group} at home: {}", r.json);
        assert_eq!(lan.get("/api/admin-page").await.json["can_open"].as_bool(), Some(true), "group {group} at home");
    }
    let rows = app.db.audit_list(50, None, "").unwrap();
    assert!(rows.iter().any(|r| r.action == "admin_page.open" && r.result != "ok"), "the refusal is in the trail");
}

/// An open page from away ends when its account is no longer an administrator.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_page_from_away_ends_with_the_administrator_right() {
    let (fp, app, addr, _) = remote_page().await;
    let pw = crate::tests::VIEWER_PW.as_str();
    let id = app.db.user_by_name("viewer").unwrap().unwrap().id;
    app.db.set_user_access(id, &[4], &Default::default()).unwrap();
    let token = app_token(&app, "viewer", pw, "Tablet").await;
    let body = format!(r#"{{"password":"{pw}"}}"#);
    let (st, b) = through(addr, AWAY, &fp, &post_json("/api/admin-page/open", &body, &bearer_line(&token))).await.unwrap();
    assert_eq!(st, 200, "{b}");
    let page = serde_json::from_str::<serde_json::Value>(&b).unwrap()["session"].as_str().unwrap().to_string();
    assert_eq!(through(addr, AWAY, &fp, &get_as("/api/users", &page)).await.unwrap().0, 200);
    app.db.set_user_access(id, &[3], &Default::default()).unwrap();
    assert_eq!(through(addr, AWAY, &fp, &get_as("/api/users", &page)).await.unwrap().0, 404);
}

/// The switch, the device and the password each end an open page at once.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_page_ends_with_the_switch_the_device_and_the_password() {
    let (fp, app, addr, token) = remote_page().await;
    let alive = |page: String| {
        let fp = fp.clone();
        async move { through(addr, AWAY, &fp, &get_as("/api/users", &page)).await.unwrap().0 == 200 }
    };
    let mut lan = crate::tests::Http::new(&app);
    lan.bearer = Some(token.clone());

    let page = open_away(&fp, addr, &token).await;
    assert!(alive(page.clone()).await);
    let set = |on: bool| serde_json::json!({ "on": on, "password": crate::tests::ADMIN_PW.as_str() });
    assert_eq!(lan.post("/api/admin-page", set(false)).await.status, StatusCode::OK);
    assert!(!alive(page.clone()).await);
    assert_eq!(lan.post("/api/admin-page", set(true)).await.status, StatusCode::OK);
    assert!(!alive(page).await, "on again does not bring an ended page back");

    let page = open_away(&fp, addr, &token).await;
    let id = app.sessions.lookup(&token).unwrap().device_id.unwrap();
    app.db.revoke_device(id).unwrap();
    assert!(!alive(page.clone()).await, "a removed device");
    assert!(!app.sessions.web_alive(&crate::auth::token_hash(&page)), "its live terminal and preview end too");

    let token = app_token(&app, "admin", crate::tests::ADMIN_PW.as_str(), "New phone").await;
    let page = open_away(&fp, addr, &token).await;
    app.sessions.revoke_other_web(app.db.user_by_name("admin").unwrap().unwrap().id, "");
    assert!(!alive(page).await, "a changed password");
}

/// Changing the switch from an app needs the code or password, each time.
#[tokio::test(flavor = "multi_thread")]
async fn the_switch_needs_the_code_or_password() {
    let (_fp, app, _addr, token) = remote_page().await;
    app.db.set_setting(KEY_ADMIN_PAGE, "0").unwrap();
    let mut lan = crate::tests::Http::new(&app);
    lan.bearer = Some(token);
    assert_eq!(lan.post("/api/admin-page", serde_json::json!({ "on": true })).await.status, StatusCode::UNAUTHORIZED);
    assert!(!admin_page(&app));
    let set = serde_json::json!({ "on": true, "password": crate::tests::ADMIN_PW.as_str() });
    assert_eq!(lan.post("/api/admin-page", set).await.status, StatusCode::OK);
    assert!(admin_page(&app));
    let g = lan.get("/api/admin-page").await;
    assert_eq!((g.json["remote"].as_bool(), g.json["can_change"].as_bool()), (Some(true), Some(true)), "{}", g.json);
}

/// The app's own token stays what it was: it opens no route of the admin API.
#[tokio::test(flavor = "multi_thread")]
async fn the_app_token_itself_opens_no_admin_route_from_away() {
    let (fp, _app, addr, token) = remote_page().await;
    let req = format!("GET /api/users HTTP/1.1\r\nHost: kvm.example.com\r\n{}Connection: close\r\n\r\n", bearer_line(&token));
    assert_eq!(through(addr, AWAY, &fp, &req).await.unwrap().0, 404);
}

/// Wrong passwords here use up the tunnel's shared budget, as sign-ins do.
#[tokio::test(flavor = "multi_thread")]
async fn guessing_at_the_admin_page_uses_the_tunnels_budget() {
    let (fp, app, addr, token) = remote_page().await;
    for _ in 0..crate::auth::TUNNEL_LOGIN_BUDGET {
        app.sessions.tunnel.login_failed();
    }
    let body = format!(r#"{{"password":"{}"}}"#, crate::tests::ADMIN_PW.as_str());
    let (st, _) = through(addr, AWAY, &fp, &post_json("/api/admin-page/open", &body, &bearer_line(&token))).await.unwrap();
    assert_eq!(st, 429);
}

/// One request to the page's port on the app's device, as the browser sends it: the
/// status, the head and the body.
async fn browser(at: SocketAddr, method: &str, path: &str, extra: &str, body: &[u8]) -> (u16, String, String) {
    let mut s = tokio::net::TcpStream::connect(at).await.unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {at}\r\nOrigin: http://{at}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).await.unwrap();
    // The server can answer before it has read everything.
    let _ = s.write_all(body).await;
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out).await;
    let out = String::from_utf8_lossy(&out).to_string();
    let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
    (head.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), head.to_string(), body.to_string())
}

/// The whole way of D185: the app's calls and its local proxy, the tunnel, this server.
/// The link opens the page once; after Elevate a setting changes, a large request arrives whole
/// and the preview's WebSocket works; the switch ends all of it.
#[tokio::test(flavor = "multi_thread")]
async fn the_admin_page_works_from_the_app_through_the_tunnel() {
    use tapkvm_reach::{page, route};
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let token = app_token(&app, "admin", crate::tests::ADMIN_PW.as_str(), "Phone").await;
    // cloudflared's part: it adds the client's address.
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let edge = format!("ws://{}{E2E_PATH}", l.local_addr().unwrap());
    let r = relay(app.clone()).layer(axum::middleware::map_request(|mut r: axum::extract::Request| async move {
        r.headers_mut().insert("cf-connecting-ip", "203.0.113.7".parse().unwrap());
        r
    }));
    tokio::spawn(async move { axum::serve(l, r).await });
    // The private address does not answer: the app is away.
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(tapkvm_reach::tls::provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pin(fp)))
        .with_no_client_auth();
    let pinned = Arc::new(cfg);
    route::register_local_tunnel(&gone, &edge, pinned.clone());
    let api = page::PageApi { target: gone, pinned, token };
    let pw = page::Confirm::typed(false, crate::tests::ADMIN_PW.as_str());
    let none = page::Confirm::default();

    let s = api.status().await.unwrap();
    assert!(!s.remote && s.tunnel && s.can_open && s.can_change);
    assert!(matches!(api.open(&pw).await, Err(page::PageError::Failed(w)) if w.contains("is off")));
    assert_eq!(api.set_remote(true, &none).await, Err(page::PageError::Confirm { totp: false }));
    assert_eq!(api.set_remote(true, &pw).await, Ok(true));
    assert!(matches!(api.open(&none).await, Err(page::PageError::Confirm { totp: false })));
    assert!(matches!(api.open(&page::Confirm::typed(false, "wrong")).await, Err(page::PageError::Wrong { totp: false, .. })));
    let p = api.open(&pw).await.map_err(|e| format!("{e:?}")).unwrap();
    let at = p.addr();
    let path = p.link().split_once(&at.to_string()).unwrap().1.to_string();

    let (st, head, _) = browser(at, "GET", &path, "", b"").await;
    assert_eq!(st, 303, "{head}");
    assert!(!head.contains("tapkvm_session"), "the browser never sees the box's session");
    let cookie = head.lines().find_map(|l| l.strip_prefix("set-cookie: tapkvm_page_")).unwrap().split(';').next().unwrap();
    let me = format!("Cookie: tapkvm_page_{cookie}\r\n");
    assert_eq!(browser(at, "GET", &path, "", b"").await.0, 403, "the link works once");
    let (st, _, html) = browser(at, "GET", "/", &me, b"").await;
    assert!(st == 200 && html.contains("<div id=\"app\">"), "{st}: {html}");
    let script = html.split('"').find(|p| p.starts_with("/assets/") && p.ends_with(".js")).expect("the page's script");
    let (st, head, _) = browser(at, "GET", script, &me, b"").await;
    assert!(st == 200 && head.contains("javascript"), "{script}: {st} {head}");
    let (st, _, b) = browser(at, "GET", "/api/session", &me, b"").await;
    assert_eq!(st, 200, "{b}");
    let csrf = serde_json::from_str::<serde_json::Value>(&b).unwrap()["csrf"].as_str().unwrap().to_string();
    let json = format!("{me}Content-Type: application/json\r\nX-CSRF-Token: {csrf}\r\n");

    // A serious change needs Elevate here too, then it works.
    let set = br#"{"on":true}"#;
    assert_ne!(browser(at, "POST", "/api/admin-page", &json, set).await.0, 200, "not without Elevate");
    let up = format!(r#"{{"password":"{}"}}"#, crate::tests::ADMIN_PW.as_str());
    let (st, _, b) = browser(at, "POST", "/api/elevate", &json, up.as_bytes()).await;
    assert_eq!(st, 200, "{b}");
    let (st, _, b) = browser(at, "POST", "/api/admin-page", &json, set).await;
    assert_eq!(st, 200, "{b}");

    // A large request arrives whole: its last field is the one that counts.
    let big = format!(r#"{{"pad":"{}","code":"","password":"{}"}}"#, "x".repeat(1_500_000), crate::tests::ADMIN_PW.as_str());
    let (st, _, b) = browser(at, "POST", "/api/elevate", &json, big.as_bytes()).await;
    assert_eq!(st, 200, "{b}");

    // The preview's stream: a WebSocket through the proxy and the tunnel.
    let mut r = format!("ws://{at}/api/stream").into_client_request().unwrap();
    r.headers_mut().insert("origin", format!("http://{at}").parse().unwrap());
    r.headers_mut().insert("cookie", format!("tapkvm_page_{cookie}").parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(r).await.unwrap();
    let first = ws.next().await.unwrap().unwrap();
    assert!(first.to_text().unwrap().contains("server_version"), "{first:?}");

    // Each action through the tunnel says so in the audit log.
    let rows = app.db.audit_list(30, None, "").unwrap();
    for a in ["admin_page.open", "admin_page.remote_on", "elevate"] {
        assert!(rows.iter().any(|r| r.action == a && r.target.ends_with(crate::tunnel::AUDIT_MARK)), "{a}");
    }
    assert_eq!(api.set_remote(false, &pw).await, Ok(false));
    assert_ne!(browser(at, "GET", "/api/session", &me, b"").await.0, 200, "the switch ends the page");
    let ended = async {
        while let Some(Ok(m)) = ws.next().await {
            if m.is_close() {
                break;
            }
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), ended).await.expect("and its stream");
}

/// A lost app that asks again and again leaves one entry for each kind of refusal,
/// not one for each request: the trail stays readable and the card does not fill.
#[tokio::test(flavor = "multi_thread")]
async fn refused_admin_pages_are_in_the_trail_once() {
    let (fp, app, addr, token) = remote_page().await;
    let viewer = app_token(&app, "viewer", crate::tests::VIEWER_PW.as_str(), "Tablet").await;
    let body = format!(r#"{{"password":"{}"}}"#, crate::tests::ADMIN_PW.as_str());
    let rows = |what: &str| {
        let all = app.db.audit_list(0, None, "").unwrap();
        all.iter().filter(|r| r.action == "admin_page.open" && r.result.contains(what)).count()
    };
    for _ in 0..4 {
        let (st, _) = through(addr, AWAY, &fp, &post_json("/api/admin-page/open", "{}", &bearer_line(&viewer))).await.unwrap();
        assert_eq!(st, 403);
    }
    assert_eq!(rows("no admin-page access"), 1);
    app.db.set_setting(KEY_ADMIN_PAGE, "0").unwrap();
    for _ in 0..4 {
        let (st, _) = through(addr, AWAY, &fp, &post_json("/api/admin-page/open", &body, &bearer_line(&token))).await.unwrap();
        assert_eq!(st, 403);
    }
    assert_eq!(rows("over the internet is off"), 1, "the attempt is in the trail");
    app.db.set_setting(KEY_ADMIN_PAGE, "1").unwrap();
    for _ in 0..crate::auth::TUNNEL_LOGIN_BUDGET {
        app.sessions.tunnel.login_failed();
    }
    for _ in 0..4 {
        let (st, _) = through(addr, AWAY, &fp, &post_json("/api/admin-page/open", &body, &bearer_line(&token))).await.unwrap();
        assert_eq!(st, 429);
    }
    assert_eq!(rows("too many"), 1);
}

/// What a task of a tunnelled request writes to the trail has the mark too.
#[tokio::test(flavor = "multi_thread")]
async fn a_background_task_keeps_the_mark_of_the_tunnel() {
    let (app, _rx) = test_app();
    let run = |key: &'static str| {
        let a = app.clone();
        let work = async move {
            let _ = a.db.audit("admin", "203.0.113.7", key, "", "ok");
            Ok(String::new())
        };
        crate::bell::task(&app, "admin", crate::perm::Perm::SystemManage, key, "Test", "", work).unwrap();
    };
    crate::tunnel::as_tunnelled(async { run("task.away") }).await;
    run("task.home");
    let find = |key: &str| app.db.audit_list(0, None, "").unwrap().into_iter().find(|r| r.action == key);
    for _ in 0..100 {
        if find("task.away").is_some() && find("task.home").is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(find("task.away").unwrap().target.ends_with(crate::tunnel::AUDIT_MARK));
    assert!(!find("task.home").unwrap().target.ends_with(crate::tunnel::AUDIT_MARK));
}

/// The list of sign-ins (and the access review) has no page of a removed device.
#[tokio::test(flavor = "multi_thread")]
async fn a_removed_devices_page_is_not_a_live_sign_in() {
    let (fp, app, addr, token) = remote_page().await;
    open_away(&fp, addr, &token).await;
    let pages = || app.sessions.list_web(None).iter().filter(|s| s.agent == "TapKVM app").count();
    assert_eq!(pages(), 1);
    app.db.revoke_device(app.sessions.lookup(&token).unwrap().device_id.unwrap()).unwrap();
    assert_eq!(pages(), 0);
}

/// The master lock: root closes the page to the internet on the box. The open page
/// ends, and no administrator opens it again from an app or the page, at home or away.
#[tokio::test(flavor = "multi_thread")]
async fn the_lock_on_the_box_beats_every_administrator() {
    let (fp, app, addr, token) = remote_page().await;
    let page = open_away(&fp, addr, &token).await;
    set_page_lock(&lock_file(&app), true).unwrap();
    // The file alone does it, also when nothing tells the server.
    assert_eq!(through(addr, AWAY, &fp, &get_as("/api/users", &page)).await.unwrap().0, 404);
    crate::control::execute(&app.db, Some(&app), crate::control::Ctl::Page { on: false }).await.unwrap();
    assert!(app.sessions.lookup(&page).is_none(), "the open page ends");
    let body = format!(r#"{{"on":true,"password":"{}"}}"#, crate::tests::ADMIN_PW.as_str());
    let (st, b) = through(addr, AWAY, &fp, &post_json("/api/admin-page", &body, &bearer_line(&token))).await.unwrap();
    assert_eq!(st, 403, "{b}");
    assert!(b.contains("locked on the box"), "{b}");
    let web = crate::tests::perms::elevated_admin(&app).await;
    assert_eq!(web.post("/api/admin-page", serde_json::json!({ "on": true })).await.status, StatusCode::FORBIDDEN);
    assert_eq!(web.get("/api/admin-page").await.json["locked"], true);
    app.db.set_setting(KEY_ADMIN_PAGE, "1").unwrap();
    assert!(!admin_page(&app), "not by a restored setting either");
    // The apps' own remote access goes on.
    let info = "GET /api/info HTTP/1.1\r\nHost: kvm.example.com\r\nConnection: close\r\n\r\n";
    assert_eq!(through(addr, AWAY, &fp, info).await.unwrap().0, 200);

    app.db.set_setting(KEY_ADMIN_PAGE, "0").unwrap();
    set_page_lock(&lock_file(&app), false).unwrap();
    set_page_lock(&lock_file(&app), false).unwrap();
    assert!(!admin_page(&app));
    crate::control::execute(&app.db, Some(&app), crate::control::Ctl::Page { on: true }).await.unwrap();
    assert!(admin_page(&app), "root turns it on again");
    assert_eq!(web.post("/api/admin-page", serde_json::json!({ "on": false })).await.status, StatusCode::OK);
    app.db.set_setting(KEY_ENABLED, "0").unwrap();
    // Without remote access the lock goes, the page stays closed, and the trail has it.
    let unlocked = || app.db.audit_list(0, None, "").unwrap().iter().filter(|r| r.action == "admin_page.unlocked").count();
    let before = unlocked();
    let r = crate::control::execute(&app.db, Some(&app), crate::control::Ctl::Page { on: true }).await.unwrap();
    assert_eq!((r["on"].as_bool(), unlocked()), (Some(false), before + 1));
    assert_eq!(app.db.setting(KEY_ADMIN_PAGE).unwrap().as_deref(), Some("0"));
    let rows = app.db.audit_list(0, None, "").unwrap();
    for a in ["admin_page.locked", "admin_page.unlocked"] {
        assert!(rows.iter().any(|r| r.action == a), "{a}");
    }
}

pub(crate) type AppTls = tokio_rustls::client::TlsStream<tokio::io::DuplexStream>;

/// Limits that a test reaches in a moment.
fn small(total: usize, each: usize) -> Limits {
    Limits { total, each, head: Duration::from_millis(600), body: Duration::from_millis(600) }
}

async fn limited(limits: Limits) -> (String, Arc<App>, SocketAddr) {
    let fp = active_tls();
    let (app, _rx) = test_app();
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    let r = relay_with(app.clone(), limits);
    tokio::spawn(async move { axum::serve(l, r).await });
    (fp, app, a)
}

/// Does the box end this connection within 5 seconds?
async fn ends(tls: &mut (impl tokio::io::AsyncRead + Unpin)) -> bool {
    let mut out = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), tls.read_to_end(&mut out)).await.is_ok()
}

/// A person who knows only the hostname cannot keep every place: connections that send
/// nothing, a part of a request, or nothing after a first request are closed.
#[tokio::test(flavor = "multi_thread")]
async fn silent_connections_do_not_lock_the_apps_out() {
    let (fp, _app, addr) = limited(small(4, 4)).await;
    let ip = Some("203.0.113.66");
    let mut silent = dial(addr, ip, &fp).await.unwrap();
    let mut version = dial(addr, ip, &fp).await.unwrap();
    version.write_all(b"PRI * HT").await.unwrap();
    let mut part = dial(addr, ip, &fp).await.unwrap();
    part.write_all(b"GET /api/info HTTP/1.1\r\nHost: kvm.exa").await.unwrap();
    let mut after = dial(addr, ip, &fp).await.unwrap();
    after.write_all(b"GET /api/info HTTP/1.1\r\nHost: kvm.example.com\r\n\r\n").await.unwrap();
    assert!(through(addr, Some("198.51.100.9"), &fp, &get("/api/info")).await.unwrap_err().contains("503"), "every place is in use");
    let (a, b, c, d) = tokio::join!(ends(&mut silent), ends(&mut version), ends(&mut part), ends(&mut after));
    assert_eq!((a, b, c, d), (true, true, true, true), "silent, part of the version, part of the head, idle after a request");
    assert_eq!(through(addr, Some("198.51.100.9"), &fp, &get("/api/info")).await.unwrap().0, 200, "the places are free again");
}

/// A request whose body never comes, or comes a byte at a time, does not keep its place.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_request_body_does_not_keep_a_place() {
    let (fp, _app, addr) = limited(small(4, 4)).await;
    for path in ["/api/login", "/api/pair", "/api/admin-page/open"] {
        let tls = dial(addr, Some("203.0.113.66"), &fp).await.unwrap();
        let (mut r, mut w) = tokio::io::split(tls);
        let head =
            format!("POST {path} HTTP/1.1\r\nHost: kvm.example.com\r\nContent-Type: application/json\r\nContent-Length: 500\r\n\r\n");
        w.write_all(head.as_bytes()).await.unwrap();
        let drip = tokio::spawn(async move {
            while w.write_all(b" ").await.is_ok() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        assert!(ends(&mut r).await, "{path}");
        drip.abort();
    }
}

/// One address gets its share of the places and no more; an IPv6 client is its /64 network.
#[tokio::test(flavor = "multi_thread")]
async fn one_address_cannot_take_every_place() {
    let (fp, _app, addr) = limited(Limits { head: Duration::from_secs(60), ..small(8, 2) }).await;
    for (mine, same, other) in
        [("203.0.113.66", "203.0.113.66", "203.0.113.67"), ("2001:db8:1:2::1", "2001:db8:1:2:ffff::9", "2001:db8:1:3::1")]
    {
        let first = dial(addr, Some(mine), &fp).await.unwrap();
        let _second = dial(addr, Some(mine), &fp).await.unwrap();
        let e = through(addr, Some(same), &fp, &get("/api/info")).await.unwrap_err();
        assert!(e.contains("429"), "{same}: {e}");
        assert_eq!(through(addr, Some(other), &fp, &get("/api/info")).await.unwrap().0, 200, "{other}");
        drop(first);
        let mut st = 0;
        for _ in 0..50 {
            st = through(addr, Some(same), &fp, &get("/api/info")).await.map_or(0, |r| r.0);
            if st == 200 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(st, 200, "{same}: a closed connection gives its place back");
    }
}

/// An open stream keeps its place for as long as it is open, and the time limit for a
/// request does not end it.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_stream_keeps_its_place_and_is_not_cut() {
    let (fp, _app, addr) = limited(small(8, 1)).await;
    let ip = Some("203.0.113.66");
    let mut s = dial(addr, ip, &fp).await.unwrap();
    let up = "GET /api/stream HTTP/1.1\r\nHost: kvm.example.com\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";
    s.write_all(up.as_bytes()).await.unwrap();
    let mut b = [0u8; 12];
    s.read_exact(&mut b).await.unwrap();
    assert_eq!(&b, b"HTTP/1.1 101");
    // Longer than the limit for a request, shorter than the stream's limit for a sign-in (10 s).
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(through(addr, ip, &fp, &get("/api/info")).await.unwrap_err().contains("429"), "the stream is open and has its place");
    drop(s);
    for _ in 0..50 {
        if through(addr, ip, &fp, &get("/api/info")).await.is_ok_and(|r| r.0 == 200) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the place of a closed stream did not come back");
}

/// The limits leave room for the apps: one app can open its most connections, and the
/// admin page can use an idle connection again.
#[test]
fn the_limits_leave_room_for_the_apps() {
    let l = Limits::default();
    assert!(l.each >= tapkvm_reach::forward::MAX_CONNECTIONS, "one app");
    assert!(l.each < l.total, "one address never has every place");
    assert!(l.head >= tapkvm_reach::page::KEEP_FOR + Duration::from_secs(10), "an idle connection of the admin page");
}

/// The tunnel lost its connection: one alert after two bad answers in a row, for those who
/// manage security. An answer that does not tell the state is not a bad one.
#[tokio::test]
async fn a_lost_tunnel_gives_one_alert() {
    use crate::netctl::NetdResponse;
    use crate::tests::{FakeNetd, test_app_netd};
    let answer = Arc::new(Mutex::new(serde_json::json!({ "running": true, "connected": true })));
    let a = answer.clone();
    let n = FakeNetd::start("tunnel-watch", move |_| NetdResponse::ok(a.lock().unwrap().clone()));
    let (app, _rx, dir) = test_app_netd("tunnel-watch", &n);
    let mut bad = 0;
    let say = |v: serde_json::Value| *answer.lock().unwrap() = v;
    let lost = serde_json::json!({ "running": true, "connected": false });
    say(lost.clone());
    assert_eq!((check_connection(&app, &mut bad).await, check_connection(&app, &mut bad).await), (None, None), "off: not checked");
    assert!(n.sent("tunnel").is_empty());
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    assert_eq!(check_connection(&app, &mut bad).await, None, "one bad answer can be a restart");
    let text = check_connection(&app, &mut bad).await.expect("an alert at the second one");
    for _ in 0..5 {
        assert_eq!(check_connection(&app, &mut bad).await, None, "one time only");
    }
    let e = crate::events::Event { ts: 0, level: "WARN".into(), source: "tunnel".into(), message: text.into() };
    assert_eq!(crate::bell::alert_for(&e), Some((crate::perm::Perm::SecurityManage, "warn")));
    // Connected again, then a stopped cloudflared: a new alert.
    say(serde_json::json!({ "running": true, "connected": true }));
    assert_eq!(check_connection(&app, &mut bad).await, None);
    say(serde_json::json!({ "running": false, "connected": false }));
    assert_eq!(check_connection(&app, &mut bad).await, None);
    say(serde_json::json!({ "running": true, "connected": null }));
    assert_eq!(check_connection(&app, &mut bad).await, None, "no claim");
    say(lost);
    assert!(check_connection(&app, &mut bad).await.is_some());
    let _ = std::fs::remove_dir_all(dir);
}

/// D270: a route that is not from TapKVM gives one alert for those who manage security, and one
/// entry in the audit trail. It comes again only after a change.
#[tokio::test]
async fn a_foreign_route_gives_one_alert() {
    use crate::netctl::NetdResponse;
    use crate::tests::{FakeNetd, test_app_netd};
    let answer = Arc::new(Mutex::new(serde_json::json!({ "foreign_routes": ["ssh://localhost:22"] })));
    let a = answer.clone();
    let n = FakeNetd::start("tunnel-routes", move |_| NetdResponse::ok(a.lock().unwrap().clone()));
    let (app, _rx, dir) = test_app_netd("tunnel-routes", &n);
    let say = |v: serde_json::Value| *answer.lock().unwrap() = serde_json::json!({ "foreign_routes": v });
    assert_eq!(check_routes(&app).await, None, "off: not checked");
    app.db.set_setting(KEY_ENABLED, "1").unwrap();
    let text = check_routes(&app).await.expect("an alert");
    assert!(text.contains("ssh://localhost:22"), "{text}");
    let e = crate::events::Event { ts: 0, level: "WARN".into(), source: "tunnel".into(), message: text };
    assert_eq!(crate::bell::alert_for(&e), Some((crate::perm::Perm::SecurityManage, "warn")));
    assert_eq!(check_routes(&app).await, None, "one time only");
    say(serde_json::Value::Null);
    assert_eq!(check_routes(&app).await, None, "no claim");
    say(serde_json::json!([]));
    assert_eq!(check_routes(&app).await, None, "the route is gone");
    say(serde_json::json!(["ssh://localhost:22"]));
    assert!(check_routes(&app).await.is_some(), "it is back");
    let rows = app.db.audit_list(0, None, "tunnel.foreign_route").unwrap();
    let results: Vec<&str> = rows.iter().map(|r| r.result.as_str()).collect();
    assert_eq!(results, ["blocked", "gone", "blocked"], "also when it went away");
    assert!(rows.iter().all(|r| r.target == "ssh://localhost:22"));
    // What was told is in the database, so a restart does not tell it again.
    assert_eq!(app.db.setting(KEY_FOREIGN).unwrap().as_deref(), Some("ssh://localhost:22"));
    let _ = std::fs::remove_dir_all(dir);
}
