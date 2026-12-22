//! Features that meet (test plan group 6, D137): each is tested on its own
//! elsewhere; these check that two of them together still behave.

use super::api::elevate_pw;
use super::*;
use axum::http::StatusCode as S;
use serde_json::json;

async fn admin(app: &Arc<App>) -> Http {
    let mut h = Http::new(app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    elevate_pw(&h).await;
    h
}

fn auto_ports(app: &App) -> Vec<u16> {
    let mut v: Vec<u16> = crate::firewall::auto_rules(app).into_iter().map(|r| r.port).collect();
    v.sort_unstable();
    v
}

/// The camera stream and the unencrypted stream, each switched on from its own
/// page: they cannot share a port, and the firewall opens exactly the ports of the
/// features that are on, closing them again when they go off.
#[tokio::test]
async fn services_cannot_share_a_port_and_the_firewall_follows_them() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let base = auto_ports(&app);
    let plain = |on: bool, port: u16| json!({ "enabled": on, "port": port });
    let r = a.post("/api/stream/plain", plain(true, crate::ha::DEFAULT_RTSP_PORT)).await;
    assert_eq!(r.status, S::BAD_REQUEST, "the camera's port: {:?}", r.json);
    let https = app.cfg.server.https_port;
    assert_eq!(a.post("/api/stream/plain", plain(true, https)).await.status, S::BAD_REQUEST, "the admin page's port");
    assert_eq!(a.post("/api/stream/plain", plain(true, 8091)).await.status, S::OK);
    let mut want = base.clone();
    want.push(8091);
    want.sort_unstable();
    assert_eq!(auto_ports(&app), want);
    assert_eq!(a.post("/api/stream/plain", plain(false, 8091)).await.status, S::OK);
    assert_eq!(auto_ports(&app), base, "the port closes with it");
    assert!(crate::config_schema::check_change(&app, &[]).is_ok());
}

/// The required authenticator (D135, D137) against every other way in at
/// once: with the rule on, an administrator without one gets no app token
/// and can still set one up in the admin page; a
/// watch-only account is untouched by all of it.
#[tokio::test]
async fn required_authenticator_against_every_way_in() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    assert_eq!(a.post("/api/sign-in-rules", json!({ "require_totp": true })).await.status, S::OK);
    assert_eq!(Http::new(&app).login_device("admin", ADMIN_PW.as_str(), "laptop").await.json["code"], "totp_enrol_required");
    assert_eq!(Http::new(&app).login_device("viewer", VIEWER_PW.as_str(), "tv").await.status, S::OK, "watch-only: unaffected");
    // Setting one up is still possible from the admin page, then everything works.
    let secret = a.post("/api/me/totp/setup", json!({})).await.json["secret"].as_str().unwrap().to_string();
    let code = crate::totp::code_at(&secret, unix_now()).unwrap();
    assert_eq!(a.post("/api/me/totp/enable", json!({ "code": code })).await.status, S::OK);
    let next = crate::totp::code_at(&secret, unix_now() + 30).unwrap();
    let mut app_in = json!({ "username": "admin", "password": ADMIN_PW.as_str(), "totp": next });
    app_in["device"] = json!({ "name": "laptop", "platform": "linux" });
    assert_eq!(Http::new(&app).post("/api/login", app_in).await.status, S::OK);
}
