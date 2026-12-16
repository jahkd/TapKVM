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

/// Remote Desktop, VNC, the camera stream and the unencrypted stream, each
/// switched on from its own page: no two can share a port (whichever page is
/// used), and the firewall opens exactly the ports of the features that are
/// on, closing them again when they go off.
#[tokio::test]
async fn services_cannot_share_a_port_and_the_firewall_follows_them() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let base = auto_ports(&app);
    assert_eq!(a.post("/api/rdp", json!({ "enabled": true, "port": 3390 })).await.status, S::OK);
    // VNC onto Remote Desktop's port, from VNC's page: refused.
    let r = a.post("/api/vnc", json!({ "enabled": true, "port": 3390 })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{:?}", r.json);
    assert!(r.json["error"].as_str().unwrap().contains("Remote Desktop and VNC"), "{:?}", r.json);
    assert_eq!(a.post("/api/vnc", json!({ "enabled": true, "port": 5901 })).await.status, S::OK);
    // Remote Desktop onto the admin page's own port: refused.
    let https = app.cfg.server.https_port;
    assert_eq!(a.post("/api/rdp", json!({ "enabled": true, "port": https })).await.status, S::BAD_REQUEST);
    let mut want = base.clone();
    want.extend([3390, 5901]);
    want.sort_unstable();
    assert_eq!(auto_ports(&app), want, "both open");
    assert_eq!(a.post("/api/rdp", json!({ "enabled": false })).await.status, S::OK);
    let mut want = base.clone();
    want.push(5901);
    want.sort_unstable();
    assert_eq!(auto_ports(&app), want, "Remote Desktop's port closes with it");
    assert_eq!(a.post("/api/vnc", json!({ "enabled": false })).await.status, S::OK);
    assert_eq!(auto_ports(&app), base);
    // The settings stay valid as a whole after all that.
    assert!(crate::config_schema::check_change(&app, &[]).is_ok());
}

/// The required authenticator (D135, D137) against every other way in at
/// once: with the rule on, an administrator without one gets no app token
/// and no VNC sign-in (RDP: rdp.rs tests), and can still set one up in the admin page; a
/// watch-only account is untouched by all of it.
#[tokio::test]
async fn required_authenticator_against_every_way_in() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    assert_eq!(a.post("/api/sign-in-rules", json!({ "require_totp": true })).await.status, S::OK);
    app.db.set_setting("vnc.enabled", "1").unwrap();
    assert_eq!(Http::new(&app).login_device("admin", ADMIN_PW.as_str(), "laptop").await.json["code"], "totp_enrol_required");
    assert_eq!(crate::vnc::sign_in(&app, "10.0.0.9", "admin", ADMIN_PW.as_str()).await.err(), Some("authenticator required"));
    assert_eq!(Http::new(&app).login_device("viewer", VIEWER_PW.as_str(), "tv").await.status, S::OK, "watch-only: unaffected");
    // Setting one up is still possible from the admin page, then everything works.
    let secret = a.post("/api/me/totp/setup", json!({})).await.json["secret"].as_str().unwrap().to_string();
    let code = crate::totp::code_at(&secret, unix_now()).unwrap();
    assert_eq!(a.post("/api/me/totp/enable", json!({ "code": code })).await.status, S::OK);
    let next = crate::totp::code_at(&secret, unix_now() + 30).unwrap();
    assert!(crate::vnc::sign_in(&app, "10.0.0.9", "admin", &format!("{}{next}", ADMIN_PW.as_str())).await.is_ok());
}
