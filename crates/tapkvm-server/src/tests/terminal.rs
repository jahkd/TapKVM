//! Web terminal (D66): who may open it, and when. The shell itself is tested
//! in `netd_term.rs` (a real pseudo-terminal); here the rules in front of it.

use super::perms::{elevated_admin, user_in, web};
use super::*;
use axum::http::StatusCode as S;
use serde_json::json;

#[tokio::test]
async fn terminal_needs_permission_elevation_and_the_switch() {
    // D113: root allows a terminal as root on this (test) device.
    crate::config::set_test_terminal_policy(Some(crate::config::TerminalCfg { allowed: true, users: vec!["root".into()] }));
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    // Off by default: no token even for an elevated administrator.
    assert_eq!(a.get("/api/terminal").await.json["enabled"], false);
    assert_eq!(a.post("/api/terminal/token", json!({})).await.status, S::BAD_REQUEST);
    // Turning it on needs an account name; then it's audited.
    assert_eq!(a.post("/api/terminal", json!({ "enabled": true, "user": "" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/terminal", json!({ "enabled": true, "user": "../root" })).await.status, S::BAD_REQUEST);
    assert_eq!(
        a.post("/api/terminal", json!({ "enabled": true, "user": "no-such-account-tapkvm" })).await.status,
        S::BAD_REQUEST,
        "a typo is refused at once"
    );
    assert_eq!(
        a.post("/api/terminal", json!({ "enabled": true, "user": "daemon" })).await.status,
        S::BAD_REQUEST,
        "system accounts are refused"
    );
    assert_eq!(a.post("/api/terminal", json!({ "enabled": true, "user": "root" })).await.status, S::OK);
    assert!(app.db.audit_list(20, None, "").unwrap().iter().any(|e| e.action == "terminal.settings" && e.target.contains("as root")));
    // Elevated administrator: a single-use "term" token.
    let r = a.post("/api/terminal/token", json!({})).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let tok = r.json["token"].as_str().unwrap().to_string();
    let s = app.sessions.lookup(&tok).unwrap();
    assert_eq!(s.kind, "term");
    assert!(s.parent.is_some(), "tied to the admin-page session");
    // Not elevated: refused (elevation required).
    let plain = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_ne!(plain.post("/api/terminal/token", json!({})).await.status, S::OK);
    // An operator (no terminal.use) can't, even elevated.
    user_in(&app, &a, "op", &[crate::perm::OPERATOR.id]).await;
    let op = web(&app, "op", "user-password-1").await;
    super::api::elevate_pw_as(&op, "user-password-1").await;
    assert_eq!(op.post("/api/terminal/token", json!({})).await.status, S::FORBIDDEN);
    // A system administrator can.
    user_in(&app, &a, "sys", &[crate::perm::SYSTEM_ADMIN.id]).await;
    let sys = web(&app, "sys", "user-password-1").await;
    super::api::elevate_pw_as(&sys, "user-password-1").await;
    assert_eq!(sys.post("/api/terminal/token", json!({})).await.status, S::OK);
    // Turning it off is audited too.
    assert_eq!(a.post("/api/terminal", json!({ "enabled": false, "user": "root" })).await.status, S::OK);
    assert_eq!(sys.post("/api/terminal/token", json!({})).await.status, S::BAD_REQUEST);
}

/// Kernel modules (D67): anyone with settings.view can list them; changing
/// needs system.manage + elevation; TapKVM's own modules can't be unloaded and
/// bad names never reach the root helper.
#[tokio::test]
async fn kernel_module_rules() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let r = a.get("/api/system/modules").await;
    assert_eq!(r.status, S::OK);
    assert!(r.json["loaded"].is_array() && r.json["boot"].is_array());
    for (name, load) in [("brcmfmac", false), ("tc358743", false), ("dwc2", false), ("bcm2835-codec", false)] {
        let r = a.post("/api/system/modules", json!({ "name": name, "load": load })).await;
        assert_eq!(r.status, S::BAD_REQUEST, "{name}: {:?}", r.json);
        assert!(r.json["error"].as_str().unwrap_or("").contains("needed by TapKVM"), "{name}");
    }
    for bad in ["../evil", "a b", "", "x;reboot", "-r", "--remove"] {
        assert_eq!(a.post("/api/system/modules", json!({ "name": bad, "load": true })).await.status, S::BAD_REQUEST, "{bad}");
    }
    // A fine request goes to the helper (absent in tests) and is audited either way.
    let r = a.post("/api/system/modules", json!({ "name": "i2c_dev", "load": true, "persist": true })).await;
    assert_ne!(r.status, S::OK);
    assert!(
        app.db
            .audit_list(20, None, "")
            .unwrap()
            .iter()
            .any(|e| e.action == "system.module" && e.target.contains("i2c_dev: load, at boot too"))
    );
    // Not elevated, or without system.manage: refused.
    let plain = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_ne!(plain.post("/api/system/modules", json!({ "name": "i2c_dev", "load": true })).await.status, S::OK);
    user_in(&app, &a, "op", &[crate::perm::OPERATOR.id]).await;
    let op = web(&app, "op", "user-password-1").await;
    super::api::elevate_pw_as(&op, "user-password-1").await;
    assert_eq!(op.post("/api/system/modules", json!({ "name": "i2c_dev", "load": true })).await.status, S::FORBIDDEN);
}

/// Ports can't collide: the unencrypted-video port may not be the RDP port
/// (the RDP setting already refuses the other way round).
#[tokio::test]
async fn plain_video_port_cannot_be_the_rdp_port() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let rdp = crate::rdp::port(&app);
    let r = a.post("/api/stream/plain", json!({ "enabled": false, "port": rdp })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{:?}", r.json);
}

/// D113: the admin page can't turn on a terminal root didn't allow, and a
/// token is refused once root withdraws it.
#[tokio::test]
async fn the_root_policy_limits_the_admin_page() {
    use crate::config::{TerminalCfg, set_test_terminal_policy};
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    set_test_terminal_policy(Some(TerminalCfg::default()));
    let r = a.post("/api/terminal", json!({ "enabled": true, "user": "root" })).await;
    assert_eq!(r.status, S::BAD_REQUEST);
    assert!(r.json["error"].as_str().unwrap().contains("root decides"), "{}", r.json);
    assert_eq!(a.get("/api/terminal").await.json["policy"], json!({ "allowed": false, "users": [] }));
    set_test_terminal_policy(Some(TerminalCfg { allowed: true, users: vec![] }));
    let r = a.post("/api/terminal", json!({ "enabled": true, "user": "root" })).await;
    assert!(r.json["error"].as_str().unwrap().contains("by name"), "root only when named: {}", r.json);
    set_test_terminal_policy(Some(TerminalCfg { allowed: true, users: vec!["root".into()] }));
    assert_eq!(a.post("/api/terminal", json!({ "enabled": true, "user": "root" })).await.status, S::OK);
    assert_eq!(a.post("/api/terminal/token", json!({})).await.status, S::OK);
    // Root withdraws it: no new terminal, even though the page still says on.
    set_test_terminal_policy(Some(TerminalCfg::default()));
    let r = a.post("/api/terminal/token", json!({})).await;
    assert_eq!(r.status, S::BAD_REQUEST);
    assert!(r.json["error"].as_str().unwrap().contains("not allowed"));
    set_test_terminal_policy(None);
}

/// D120: the terminal can be on for several Linux accounts; each is checked
/// against root's policy, and a terminal opens only as one that is on.
#[tokio::test]
async fn several_accounts_can_be_turned_on_and_each_is_checked() {
    use crate::config::{TerminalCfg, set_test_terminal_policy};
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    set_test_terminal_policy(Some(TerminalCfg { allowed: true, users: vec!["root".into()] }));
    // One bad name in the list refuses the whole change.
    let r = a.post("/api/terminal", json!({ "enabled": true, "users": ["root", "daemon"] })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{}", r.json);
    let r = a.post("/api/terminal", json!({ "enabled": true, "users": ["root", "no-such-account-tapkvm"] })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{}", r.json);
    assert_eq!(a.post("/api/terminal", json!({ "enabled": true, "users": [] })).await.status, S::BAD_REQUEST, "none ticked");
    let many: Vec<String> = (0..9).map(|i| format!("user{i}")).collect();
    assert_eq!(a.post("/api/terminal", json!({ "enabled": false, "users": many })).await.status, S::BAD_REQUEST, "too many");
    // The list is stored without repeats; the first is the default.
    assert_eq!(a.post("/api/terminal", json!({ "enabled": true, "users": ["root", "root"] })).await.status, S::OK);
    let t = a.get("/api/terminal").await.json;
    assert_eq!(t["users"], json!(["root"]));
    assert_eq!(t["user"], "root");
    assert!(t["accounts"].is_array(), "the page's account list");
    // The settings command line takes the same list.
    assert_eq!(crate::config_schema::validate("terminal.user", "rpi  ann").unwrap(), "rpi ann");
    assert!(crate::config_schema::validate("terminal.user", "rpi ../x").is_err());
    set_test_terminal_policy(None);
}

#[test]
fn a_terminal_opens_only_as_an_account_that_is_on() {
    use crate::terminal::pick;
    let on = vec!["rpi".to_string(), "ann".to_string()];
    assert_eq!(pick(&on, None).unwrap(), "rpi", "the first one when none is named");
    assert_eq!(pick(&on, Some("")).unwrap(), "rpi");
    assert_eq!(pick(&on, Some("ann")).unwrap(), "ann");
    assert!(pick(&on, Some("root")).is_err(), "not on: refused, never a fallback");
    assert!(pick(&[], None).is_err());
}
