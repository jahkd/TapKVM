//! The viewer WebSocket (`stream.rs`) beyond watching: power control from an
//! app (D75), the browser preview's sign-in, and remote control ending
//! with its permission.

use super::stream::{Ws, authed, next_ctl, send, serve};
use super::*;
use tapkvm_proto::Control;

async fn admin_device(app: &Arc<App>, name: &str) -> String {
    let mut h = Http::new(app);
    assert_eq!(h.login_device("admin", ADMIN_PW.as_str(), name).await.status, axum::http::StatusCode::OK);
    h.bearer.unwrap()
}

async fn power(ws: &mut Ws, action: &str) -> (bool, String) {
    send(ws, Control::Power { action: action.into() }).await;
    loop {
        if let Control::PowerResult { ok, message } = next_ctl(ws).await {
            return (ok, message);
        }
    }
}

/// D75: only the gentle actions from an app, only with the permission,
/// audited like the admin page.
#[tokio::test]
async fn power_control_from_an_app() {
    let _turn = super::POWER_BUTTON.lock().await;
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let mut ws = authed(addr, &admin_device(&app, "tablet").await).await;
    let (ok, m) = power(&mut ws, "wake").await;
    assert!(!ok && m.contains("Wake-on-LAN is not set up"), "{m}");
    assert!(app.db.audit_list(0, None, "").unwrap().iter().any(|e| e.action == "power.wake" && e.result == "failed"));
    let (ok, m) = power(&mut ws, "press").await;
    assert!(!ok && m.contains("not wired up"), "{m}");
    let (ok, m) = power(&mut ws, "force_off").await;
    assert!(!ok && m.contains("only possible in the admin page"), "{m}");
    assert_eq!(power(&mut ws, "explode").await, (false, "unknown power action".to_string()));
    // Wake-on-LAN set up: the packet goes out.
    app.db.set_setting("power.wol_mac", "02:00:00:00:00:01").unwrap();
    app.db.set_setting("power.wol_broadcast", "127.0.0.1").unwrap();
    let (ok, m) = power(&mut ws, "wake").await;
    assert!(ok && m.starts_with("wake packet sent"), "{m}");

    // A viewer may not.
    let mut v = Http::new(&app);
    v.login_device("viewer", VIEWER_PW.as_str(), "phone").await;
    let mut ws = authed(addr, &v.bearer.unwrap()).await;
    assert_eq!(power(&mut ws, "wake").await, (false, "you do not have the power-control permission".to_string()));
}

/// The browser preview's stream token is tied to the admin-page sign-in:
/// signing out ends the preview within a few seconds.
#[tokio::test]
async fn the_preview_ends_with_the_admin_page_session() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let id = app.db.user_by_name("admin").unwrap().unwrap().id;
    let (web, _, _) = app.sessions.issue(id, None, "web", 3600).unwrap();
    let tok = app.sessions.issue_stream(id, &web).unwrap();
    let mut ws = authed(addr, &tok).await;
    send(&mut ws, Control::Pong { t: 0 }).await;
    send(&mut ws, Control::ClientStats { fps: 29.5, dropped: 0, buffer_ms: 40 }).await;
    super::eventually("the app's frame rate is noted", 5, || app.hub.viewers_json().iter().any(|v| v["client_fps"] == 29.5)).await;
    app.sessions.delete(&web);
    loop {
        match tokio::time::timeout(Duration::from_secs(10), next_ctl(&mut ws)).await.expect("kicked in time") {
            Control::Kicked { reason } => {
                assert_eq!(reason, "signed out or access removed");
                break;
            }
            _ => continue,
        }
    }
    super::eventually("the viewer is gone", 5, || app.hub.viewer_count() == 0).await;
}

/// Remote control ends when the permission goes; watching goes on.
#[tokio::test]
async fn remote_control_ends_with_its_permission() {
    let dir = crate::testtmp::dir("viewer-kvm");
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
    app.db.create_user("boss", &crate::auth::hash_password(ADMIN_PW.as_str()).unwrap(), "admin", "").unwrap();
    let addr = serve(app.clone()).await;
    let mut h = Http::new(&app);
    h.login_device("boss", ADMIN_PW.as_str(), "laptop").await;
    let mut ws = authed(addr, &h.bearer.unwrap()).await;
    send(&mut ws, Control::KvmTake).await;
    super::eventually("in control", 5, || app.kvm.controller().is_some_and(|c| c.user == "boss")).await;
    let id = app.db.user_by_name("boss").unwrap().unwrap().id;
    app.db.set_role(id, "viewer").unwrap();
    super::eventually("control released", 10, || app.kvm.controller().is_none()).await;
    assert_eq!(app.hub.viewer_count(), 1, "still watching");
    assert!(app.db.audit_list(0, None, "").unwrap().iter().any(|e| e.action == "kvm.release" && e.target == "permission removed"));
}

/// 1.0.15: a viewer that stops reading (a kiosk that froze, a link gone
/// one way) and is then replaced by its own reconnect must still end on the
/// box: its connection closed and remote control given back. The last
/// "close" to it waited for ever, so on a Pi Zero these piled up (14 at once
/// from one Pi 3B), each holding its socket, and control stayed with it.
#[tokio::test]
async fn a_replaced_viewer_that_stopped_reading_ends_and_gives_control_back() {
    let dir = crate::testtmp::dir("viewer-stuck");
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
    app.db.create_user("boss", &crate::auth::hash_password(ADMIN_PW.as_str()).unwrap(), "admin", "").unwrap();
    let addr = serve(app.clone()).await;
    let mut h = Http::new(&app);
    h.login_device("boss", ADMIN_PW.as_str(), "kiosk").await;
    let token = h.bearer.unwrap();
    let mut stuck = authed(addr, &token).await;
    send(&mut stuck, Control::KvmTake).await;
    super::eventually("in control", 5, || app.kvm.controller().is_some_and(|c| c.user == "boss")).await;
    // It stops reading: the box's sends fill both socket buffers.
    let big = vec![7u8; 256 * 1024];
    for _ in 0..400 {
        app.hub.publish_video(&big, true, true, 1, false);
        tokio::task::yield_now().await;
    }
    for v in app.hub.viewers_json() {
        app.hub.heard_ago(v["id"].as_u64().unwrap(), crate::hub::SILENT_GONE + Duration::from_secs(1));
    }
    let _back = authed(addr, &token).await;
    super::eventually("control given back by the replaced connection", 25, || app.kvm.controller().is_none()).await;
    drop(stuck);
}

#[test]
fn local_addresses_for_unencrypted_streams() {
    use crate::stream::is_local;
    let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
    for yes in ["192.168.1.2", "10.0.0.1", "169.254.1.1", "127.0.0.1", "::1", "fd00::1", "fe80::1", "::ffff:192.168.1.2"] {
        assert!(is_local(&ip(yes)), "{yes}");
    }
    for no in ["8.8.8.8", "2001:db8::1", "::ffff:8.8.8.8", "100.64.0.1"] {
        assert!(!is_local(&ip(no)), "{no}");
    }
}
