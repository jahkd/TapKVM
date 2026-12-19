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
        rustls::crypto::verify_tls12_signature(m, c, d, &rustls::crypto::ring::default_provider().signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &rustls::crypto::ring::default_provider().signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider().signature_verification_algorithms.supported_schemes()
    }
}

/// The box's TLS settings made active, as `serve` does (once for every test:
/// they are the process's); returns the fingerprint.
fn active_tls() -> String {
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

async fn listener(app: Arc<App>) -> SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, relay(app)).await });
    a
}

/// One HTTP/1.1 request through the tunnel as cloudflared would carry it; the
/// answer's status line and body, or the WebSocket refusal.
async fn through(addr: SocketAddr, cf_ip: Option<&str>, fp: &str, req: &str) -> Result<(u16, String), String> {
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
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pin(fp.into())))
        .with_no_client_auth();
    let mut tls = tokio_rustls::TlsConnector::from(Arc::new(cfg))
        .connect(ServerName::try_from("pi").unwrap(), bytes)
        .await
        .map_err(|e| e.to_string())?;
    tls.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tls.read_to_end(&mut out).await;
    let out = String::from_utf8_lossy(&out).to_string();
    let status = out.split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or(format!("no answer: {out:?}"))?;
    Ok((status, out.split("\r\n\r\n").nth(1).unwrap_or("").to_string()))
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
    for page in ["/", "/index.html", "/admin", "/app.js"] {
        assert_eq!(through(addr, Some("203.0.113.7"), &fp, &get(page)).await.unwrap().0, 404, "{page}: the admin pages are not served");
    }
    for bad in [None, Some("192.168.1.20"), Some("127.0.0.1"), Some("not an address"), Some("0.0.0.0")] {
        let e = through(addr, bad, &fp, &get("/api/info")).await.unwrap_err();
        assert!(e.contains("400"), "{bad:?}: {e}");
    }
    let wrong = "00".repeat(32);
    assert!(through(addr, Some("203.0.113.7"), &wrong, &get("/api/info")).await.unwrap_err().contains("pin"));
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
    let body = r#"{"username":"nobody","password":"wrong"}"#;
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
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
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
