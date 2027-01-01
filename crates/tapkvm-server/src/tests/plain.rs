//! Unencrypted LAN video (D62): off by default, a failed security check while
//! on, view-only, plain tokens only on the plain listener and nowhere else.

use super::stream::{authed, connect, device_token, next_ctl, send, serve};
use super::*;
use axum::http::StatusCode as S;
use futures_util::StreamExt;
use serde_json::json;
use tapkvm_proto::Control;

async fn serve_plain(app: Arc<App>) -> SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let r = crate::plain::router(app);
    tokio::spawn(async move {
        axum::serve(l, r.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
    });
    addr
}

async fn rejected(addr: SocketAddr, token: &str) -> bool {
    let mut ws = connect(addr).await;
    let _hello = next_ctl(&mut ws).await;
    send(&mut ws, Control::Auth { token: token.into() }).await;
    matches!(next_ctl(&mut ws).await, Control::AuthError { .. })
}

fn check(app: &Arc<App>, a: &Http) -> impl std::future::Future<Output = String> {
    let _ = app;
    async move {
        let r = a.get("/api/compliance").await;
        let c = r.json["checks"].as_array().unwrap().iter().find(|c| c["id"] == "stream_encrypted").cloned().unwrap();
        c["status"].as_str().unwrap().to_string()
    }
}

#[tokio::test]
async fn unencrypted_lan_video() {
    // Remote control on, real HID files, so "view-only" is really tested.
    let dir = crate::testtmp::dir("plain");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.kvm.keyboard_dev = dir.join("hidg0").to_string_lossy().into_owned();
    cfg.kvm.mouse_dev = dir.join("hidg1").to_string_lossy().into_owned();
    std::fs::write(&cfg.kvm.keyboard_dev, b"").unwrap();
    std::fs::write(&cfg.kvm.mouse_dev, b"").unwrap();
    let (app, _rx) = test_app_with(cfg);
    app.db.set_setting("kvm.enabled", "1").unwrap();
    let https = serve(app.clone()).await;
    let plain = serve_plain(app.clone()).await;
    let mut a = Http::new(&app);
    assert_eq!(a.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    // An administrator's app: it holds kvm.control, so only the plain rule stops it.
    let mut ah = Http::new(&app);
    assert_eq!(ah.login_device("admin", ADMIN_PW.as_str(), "laptop").await.status, S::OK);
    let dev = ah.bearer.unwrap();
    let _viewer = device_token(&app, "tv").await;
    let mut d = Http::new(&app);
    d.bearer = Some(dev.clone());

    // Off by default: no token, passing check.
    assert_eq!(d.post("/api/stream/plain-token", json!({})).await.status, S::NOT_FOUND);
    assert_eq!(check(&app, &a).await, "pass");
    // Turning it on needs elevation, and is audited.
    assert_eq!(a.post("/api/stream/plain", json!({ "enabled": true })).await.status, S::FORBIDDEN);
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(a.post("/api/stream/plain", json!({ "enabled": true, "port": 443 })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/stream/plain", json!({ "enabled": true })).await.status, S::OK);
    assert!(app.db.audit_list(0, None, "").unwrap().iter().any(|e| e.action == "stream.plain_lan" && e.target.starts_with("ON")));
    assert_eq!(check(&app, &a).await, "fail");

    // Browsers (web sign-ins) don't get plain tokens; apps do.
    assert_eq!(a.post("/api/stream/plain-token", json!({})).await.status, S::FORBIDDEN);
    let r = d.post("/api/stream/plain-token", json!({})).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let tok = r.json["token"].as_str().unwrap().to_string();
    assert_eq!(r.json["port"], crate::plain::DEFAULT_PORT);

    // The real device token never works on the plain listener; the plain token
    // never works on HTTPS.
    assert!(rejected(plain, &dev).await);
    assert!(rejected(https, &tok).await, "plain token on the encrypted stream");
    // Fresh token (the failed HTTPS try didn't use it up? it did: single use).
    let tok = d.post("/api/stream/plain-token", json!({})).await.json["token"].as_str().unwrap().to_string();
    let mut ws = authed(plain, &tok).await;
    assert!(rejected(plain, &tok).await, "single use");

    // Nothing about the device of a person over the unencrypted link (D262).
    let me = Control::ClientInfo { app: "a".into(), system: "b".into(), playing: "c".into(), hardware: "d".into(), keep: false };
    send(&mut ws, me).await;
    send(&mut ws, Control::StreamReport(Default::default())).await;
    send(&mut ws, Control::Ping { t: 5 }).await;
    while !matches!(crate::tests::stream::next_ctl(&mut ws).await, Control::Pong { t: 5 }) {}
    assert!(app.hub.viewers_json().iter().all(|v| v["details"] == false));

    // View-only: taking remote control is refused on a plain connection.
    send(&mut ws, Control::KvmTake).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(app.kvm.controller().is_none(), "no remote control over an unencrypted connection");
    // Control check: the same admin over HTTPS can take it.
    let mut enc = authed(https, &dev).await;
    send(&mut enc, Control::KvmTake).await;
    let mut taken = false;
    for _ in 0..40 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        if app.kvm.controller().is_some() {
            taken = true;
            break;
        }
    }
    assert!(taken, "the encrypted connection can take control");
    drop(enc);

    // Turning it off ends the live plain stream within the 5 s re-check.
    assert_eq!(a.post("/api/stream/plain", json!({ "enabled": false })).await.status, S::OK);
    // Up to two 5 s re-check rounds; the stream may be quiet in between.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(12);
    let mut kicked = false;
    while std::time::Instant::now() < end {
        match tokio::time::timeout(std::time::Duration::from_secs(1), ws.next()).await {
            Ok(Some(Ok(tokio_tungstenite::tungstenite::Message::Text(t)))) => {
                if matches!(Control::from_json(&t), Ok(Control::Kicked { .. })) {
                    kicked = true;
                    break;
                }
            }
            Ok(None | Some(Err(_))) => {
                kicked = true;
                break;
            }
            _ => {}
        }
    }
    assert!(kicked, "turning it off ends the live plain stream");
    assert_eq!(check(&app, &a).await, "pass");
}

/// D192: the box's private addresses never go over the unencrypted link, neither
/// after the sign-in nor at a change.
#[tokio::test]
async fn the_unencrypted_link_never_carries_the_addresses() {
    let (app, _rx) = test_app();
    app.db.set_setting(crate::plain::KEY_ENABLED, "1").unwrap();
    app.addresses.list.send_replace(vec!["192.168.1.20:443".into()]);
    let plain = serve_plain(app.clone()).await;
    let mut d = Http::new(&app);
    d.bearer = Some(device_token(&app, "tv").await);
    let r = d.post("/api/stream/plain-token", json!({})).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let mut ws = authed(plain, r.json["token"].as_str().unwrap()).await;
    app.addresses.list.send_replace(vec!["192.168.1.35:443".into()]);
    tokio::time::sleep(Duration::from_millis(200)).await;
    send(&mut ws, Control::Ping { t: 9 }).await;
    loop {
        match next_ctl(&mut ws).await {
            Control::Pong { .. } => break,
            Control::Addresses { .. } => panic!("the addresses went over the unencrypted link"),
            _ => {}
        }
    }
}
