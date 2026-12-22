//! Fixes from the 1.1.7 audit of the server API, the admin page's API and the
//! admin command line (D175). Each test failed before its fix.

use super::perms::{elevated_admin, user_in, web};
use super::stream::{connect, next_ctl, send, serve};
use super::*;
use crate::control::{Ctl, execute};
use crate::netctl::NetdResponse;
use axum::http::StatusCode as S;
use serde_json::json;
use tapkvm_proto::Control;

/// A pairing code ends with its user: after the account is deleted, a new account
/// that gets the same id cannot use it (user ids can be used again).
#[tokio::test]
async fn a_pairing_code_dies_with_its_user() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let r = a.post("/api/clients", json!({ "name": "tv", "pairing": true })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let (id, code) = (r.json["id"].as_i64().unwrap(), r.json["pairing"]["code"].as_str().unwrap().to_string());
    assert_eq!(a.req("DELETE", &format!("/api/users/{id}"), None).await.status, S::OK);
    let r = a.post("/api/users", json!({ "username": "intruder", "password": "Qx-Pass-9182x-zz", "role": "viewer" })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(r.json["id"].as_i64(), Some(id), "the database gives the id again");
    let p = Http::new(&app).post("/api/pair", json!({ "code": code, "device": { "name": "box", "platform": "android" } })).await;
    assert_eq!(p.status, S::UNAUTHORIZED, "{}", p.json);
}

/// A pairing code names its user. When the account behind the id is another one
/// (the row was replaced without the server), the code does nothing.
#[tokio::test]
async fn a_pairing_code_is_bound_to_the_user_name() {
    let (app, _rx) = test_app();
    let id = app.db.create_user("tv", "x", "viewer", "").unwrap();
    let code = app.sessions.create_pairing(id, Duration::from_secs(600));
    app.db.delete_user(id).unwrap();
    assert_eq!(app.db.create_user("other", "x", "viewer", "").unwrap(), id);
    assert_eq!(app.sessions.take_pairing(&code), None);
}

/// Disabling an account ends its open pairing codes, sign-in codes and a started
/// authenticator set-up.
#[tokio::test]
async fn disabling_an_account_ends_its_open_codes() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let vid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    let code = app.sessions.create_pairing(vid, Duration::from_secs(600));
    let login = app.sessions.create_login_code(vid, Duration::from_secs(600));
    app.sessions.set_totp_pending(vid, "SECRET".into());
    assert_eq!(a.post(&format!("/api/users/{vid}"), json!({ "disabled": true })).await.status, S::OK);
    assert_eq!(a.post(&format!("/api/users/{vid}"), json!({ "disabled": false })).await.status, S::OK);
    assert_eq!(app.sessions.take_pairing(&code), None);
    assert_eq!(app.sessions.take_login_code(&login), None);
    assert_eq!(app.sessions.totp_pending(vid), None);
}

/// All IPv6 addresses of one /64 network share one limit: a client can change its
/// address in its /64 at will.
#[tokio::test]
async fn ipv6_addresses_share_the_limit_of_their_64_network() {
    let (app, _rx) = test_app();
    let dev = json!({ "name": "box", "platform": "android" });
    for i in 1..=20 {
        let h = Http::from_ip(&app, &format!("[2001:db8:1:2::{i:x}]"));
        assert_eq!(h.post("/api/pair", json!({ "code": "000000", "device": dev })).await.status, S::UNAUTHORIZED);
    }
    let same = Http::from_ip(&app, "[2001:db8:1:2:aaaa:bbbb:cccc:dddd]");
    assert_eq!(same.post("/api/pair", json!({ "code": "000000", "device": dev })).await.status, S::TOO_MANY_REQUESTS);
    let mut same = same;
    assert_eq!(same.login_device("viewer", VIEWER_PW.as_str(), "box").await.status, S::TOO_MANY_REQUESTS);
    let other = Http::from_ip(&app, "[2001:db8:1:3::1]");
    assert_eq!(other.post("/api/pair", json!({ "code": "000000", "device": dev })).await.status, S::UNAUTHORIZED, "another /64");
    assert_eq!(crate::auth::limit_key("2001:db8:1:2:aaaa::1"), "2001:db8:1:2::/64");
    assert_eq!(crate::auth::limit_key("203.0.113.7"), "203.0.113.7");
    assert_eq!(crate::auth::limit_key("::ffff:203.0.113.7"), "203.0.113.7");
}

/// Ending a viewer: never one of an account with more permissions than yours, and
/// the audit trail says whose viewer it was.
#[tokio::test]
async fn kicking_a_viewer_needs_the_same_rank_and_names_whose() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let id = user_in(&app, &a, "desk", &[crate::perm::VIEWER.id]).await;
    let r = a.post(&format!("/api/users/{id}"), json!({ "perms": ["devices.manage", "users.view"] })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let desk = web(&app, "desk", "user-password-1").await;
    let boss = app.hub.register("admin".into(), None, "laptop".into(), "linux".into(), "10.0.0.2".into());
    let tv = app.hub.register("viewer".into(), None, "tv".into(), "linux".into(), "10.0.0.3".into());
    assert_eq!(desk.post(&format!("/api/viewers/{}/kick", boss.id), json!({})).await.status, S::FORBIDDEN);
    assert_eq!(desk.post(&format!("/api/viewers/{}/kick", tv.id), json!({})).await.status, S::OK);
    let rows = app.db.audit_list(0, None, "viewer.kick").unwrap();
    assert!(
        rows.iter().any(|r| r.target.contains("viewer") && r.target.contains("tv")),
        "{:?}",
        rows.iter().map(|r| &r.target).collect::<Vec<_>>()
    );
}

/// A user's note is at most 200 characters, and a change is in the audit trail.
#[tokio::test]
async fn user_notes_are_capped_and_audited() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let vid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    let long = "n".repeat(201);
    assert_eq!(a.post(&format!("/api/users/{vid}"), json!({ "note": long })).await.status, S::BAD_REQUEST);
    let r = a.post("/api/users", json!({ "username": "tv2", "password": "Qx-Pass-9182x-zz", "note": long })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{}", r.json);
    assert_eq!(a.post(&format!("/api/users/{vid}"), json!({ "note": "n".repeat(200) })).await.status, S::OK);
    let rows = app.db.audit_list(0, None, "user.note").unwrap();
    assert!(rows.iter().any(|r| r.action == "user.note" && r.target.starts_with("viewer")), "audited");
}

/// The stream takes only the tokens made for it: an app's sign-in and the admin
/// page's preview token. A serial-console token (or a web session) is refused.
#[tokio::test]
async fn only_app_and_preview_tokens_open_the_stream() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let id = app.db.user_by_name("admin").unwrap().unwrap().id;
    let (web_tok, _, _) = app.sessions.issue(id, None, "web", 3600).unwrap();
    for tok in [app.sessions.issue_console(id, &web_tok).unwrap(), app.sessions.issue_terminal(id, &web_tok).unwrap(), web_tok.clone()] {
        let mut ws = connect(addr).await;
        assert!(matches!(next_ctl(&mut ws).await, Control::Hello { .. }));
        send(&mut ws, Control::Auth { token: tok }).await;
        assert!(matches!(next_ctl(&mut ws).await, Control::AuthError { .. }));
    }
    for (kind, link, ok) in [
        ("device", crate::stream::Link::Https, true),
        ("stream", crate::stream::Link::Https, true),
        ("plain", crate::stream::Link::Https, false),
        ("console", crate::stream::Link::Https, false),
        ("plain", crate::stream::Link::Plain, true),
        ("device", crate::stream::Link::Plain, false),
        ("device", crate::stream::Link::Tunnel, true),
        ("stream", crate::stream::Link::Tunnel, false),
        ("plain", crate::stream::Link::Tunnel, false),
    ] {
        assert_eq!(crate::stream::token_fits(kind, link), ok, "{kind} on {link:?}");
    }
}

/// The last user manager cannot be lost: the check and the change are one step,
/// so two changes at the same time cannot both pass.
#[tokio::test]
async fn the_last_user_manager_is_kept_in_one_step() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let second = user_in(&app, &a, "second", &[crate::perm::ADMINISTRATOR.id]).await;
    let admin = app.db.user_by_id(app.db.user_by_name("admin").unwrap().unwrap().id).unwrap().unwrap().id;
    // Two changes, each fine alone, together leave nobody.
    assert!(app.db.keeping_a_manager(|c| c.execute("UPDATE users SET disabled=1 WHERE id=?1", [second]).map(|_| ())).unwrap());
    assert!(!app.db.keeping_a_manager(|c| c.execute("UPDATE users SET disabled=1 WHERE id=?1", [admin]).map(|_| ())).unwrap());
    assert!(!app.db.user_by_id(admin).unwrap().unwrap().disabled, "the refused change was not kept");
    assert_eq!(app.db.count_admins().unwrap(), 1);
}

/// Many requests at once that each disable or delete another user manager:
/// at least one manager is left.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_changes_leave_a_user_manager() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let mut ids = vec![];
    for n in 0..4 {
        ids.push(user_in(&app, &a, &format!("boss{n}"), &[crate::perm::ADMINISTRATOR.id]).await);
    }
    let admin = app.db.user_by_name("admin").unwrap().unwrap().id;
    // Each boss disables the next one, and the admin; all at once.
    let mut hs = vec![];
    for n in 0..4 {
        let h = web(&app, &format!("boss{n}"), "user-password-1").await;
        assert_eq!(h.post("/api/elevate", json!({ "password": "user-password-1" })).await.status, S::OK);
        hs.push(h);
    }
    let mut tasks = vec![];
    for (n, h) in hs.into_iter().enumerate() {
        let targets = [ids[(n + 1) % 4], admin];
        tasks.push(tokio::spawn(async move {
            for t in targets {
                let _ = h.post(&format!("/api/users/{t}"), json!({ "disabled": true })).await;
            }
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    assert!(app.db.count_admins().unwrap() >= 1);
}

/// A password reset by an admin, or a change of your own password, can also sign
/// out the account's apps.
#[tokio::test]
async fn a_password_change_can_also_sign_out_apps() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let vid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    let mut v = Http::new(&app);
    v.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    assert_eq!(a.post(&format!("/api/users/{vid}"), json!({ "reset_password": true })).await.status, S::OK);
    assert_eq!(v.get("/api/session").await.status, S::OK, "apps stay signed in by default");
    let r = a.post(&format!("/api/users/{vid}"), json!({ "reset_password": true, "sign_out_apps": true })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(v.get("/api/session").await.status, S::UNAUTHORIZED, "the app is signed out");
    // Your own password.
    let mut mine = Http::new(&app);
    mine.login_device("admin", ADMIN_PW.as_str(), "phone").await;
    let new = "Zq-New-Pass-7731x-k";
    let r = a.post("/api/me/password", json!({ "old": ADMIN_PW.as_str(), "new": new, "sign_out_apps": true })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(mine.get("/api/session").await.status, S::UNAUTHORIZED);
    assert_eq!(a.get("/api/session").await.status, S::OK, "this admin-page session stays");
}

/// Audit pruning removes only entries from the start of the chain. With times out
/// of order (a clock that was wrong for a while), the chain still verifies.
#[test]
fn audit_pruning_keeps_the_chain_whole() {
    let db = crate::db::Db::open_in_memory().unwrap();
    let now = crate::db::unix_now();
    let year = 365 * 86_400;
    let old = (now - 400 * 86_400) * 1000;
    let recent = (now - 10) * 1000;
    db.audit_rows_at_for_test(&[old, recent, old, recent]).unwrap();
    assert!(db.audit_verify().unwrap().ok);
    db.prune(90, 1000, (year / 86_400) as u32, true, now).unwrap();
    let check = db.audit_verify().unwrap();
    assert!(check.ok, "{check:?}");
    assert_eq!(check.rows, 3, "only the old entry at the start goes");
}

// ------------------------------------------------------------- command line

/// The command line keeps a user manager by permission, not by the old role.
#[tokio::test]
async fn the_command_line_keeps_a_user_manager_by_permission() {
    let db = crate::db::Db::open_in_memory().unwrap();
    execute(&db, None, Ctl::UserAdd { name: "boss".into(), role: "admin".into(), password: None }).await.unwrap();
    execute(&db, None, Ctl::UserAdd { name: "sec".into(), role: "viewer".into(), password: None }).await.unwrap();
    let sec = db.user_by_name("sec").unwrap().unwrap().id;
    let mut p = crate::perm::PermSet::new();
    p.insert(crate::perm::Perm::UsersManage);
    db.set_user_access(sec, &[crate::perm::VIEWER.id], &p).unwrap();
    assert_eq!(db.user_by_name("sec").unwrap().unwrap().role, "viewer");
    execute(&db, None, Ctl::UserDel { name: "boss".into() }).await.unwrap();
    assert!(execute(&db, None, Ctl::UserDel { name: "sec".into() }).await.is_err(), "the last user manager");
    assert!(execute(&db, None, Ctl::UserEnable { name: "sec".into(), enabled: false }).await.is_err());
    assert!(execute(&db, None, Ctl::UserRole { name: "sec".into(), role: "viewer".into() }).await.is_ok(), "keeps users.manage");
    assert_eq!(db.count_admins().unwrap(), 1);
}

/// `admin user passwd` on a disabled account enables it again, and says so in the
/// audit trail.
#[tokio::test]
async fn a_new_password_from_the_command_line_records_the_enable() {
    let db = crate::db::Db::open_in_memory().unwrap();
    execute(&db, None, Ctl::UserAdd { name: "boss".into(), role: "admin".into(), password: None }).await.unwrap();
    execute(&db, None, Ctl::UserAdd { name: "tv".into(), role: "viewer".into(), password: None }).await.unwrap();
    execute(&db, None, Ctl::UserEnable { name: "tv".into(), enabled: false }).await.unwrap();
    let before = db.audit_list(0, None, "user.enable").unwrap().len();
    execute(&db, None, Ctl::UserPasswd { name: "tv".into(), password: None }).await.unwrap();
    assert!(!db.user_by_name("tv").unwrap().unwrap().disabled);
    let rows = db.audit_list(0, None, "user.enable").unwrap();
    assert_eq!(rows.iter().filter(|r| r.action == "user.enable").count(), before + 1);
}

/// `admin pair` is for root only, and refuses a disabled account.
#[tokio::test]
async fn pairing_from_the_command_line_is_for_root_and_enabled_accounts() {
    assert!(crate::control::root_only(&Ctl::Pair { name: "tv".into() }));
    let (app, _rx) = test_app();
    let vid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    app.db.set_disabled(vid, true).unwrap();
    assert!(execute(&app.db, Some(&app), Ctl::Pair { name: "viewer".into() }).await.is_err());
}

/// The control socket reads at most 64 KiB for one request.
#[tokio::test]
async fn the_control_socket_reads_a_limited_request() {
    let big = vec![b'x'; 70 * 1024];
    assert_eq!(crate::control::read_request(&big[..]).await, None);
    assert_eq!(crate::control::read_request(&b"{\"cmd\":\"status\"}\n"[..]).await.as_deref(), Some("{\"cmd\":\"status\"}\n"));
}

/// A firewall change waits for Enter. No input at all (end of file) is no
/// confirmation.
#[test]
fn a_firewall_change_is_not_confirmed_by_the_end_of_input() {
    assert!(!crate::cli::confirmed(Ok(0)));
    assert!(!crate::cli::confirmed(Err(std::io::Error::other("closed"))));
    assert!(crate::cli::confirmed(Ok(1)));
}

fn tunnel_helper(name: &str, off_works: bool) -> FakeNetd {
    FakeNetd::start(name, move |r| match (r["cmd"].as_str(), r["action"].as_str()) {
        (Some("tunnel"), Some("off")) if !off_works => NetdResponse::err("cloudflared did not stop"),
        (Some("tunnel"), Some("status")) => NetdResponse::ok(json!({ "running": true, "connected": true })),
        (Some("tunnel"), _) => NetdResponse::ok(json!({ "message": "done" })),
        _ => NetdResponse::ok(json!({})),
    })
}

/// Turning remote access off: when the helper cannot stop the tunnel, the setting
/// stays on and the admin sees the error.
#[tokio::test]
async fn remote_access_stays_on_when_the_helper_cannot_stop_it() {
    let n = tunnel_helper("tunnel-off-fails", false);
    let (app, _rx, _dir) = test_app_netd("tunnel-off-fails", &n);
    app.db.set_setting(crate::tunnel::KEY_ENABLED, "1").unwrap();
    let a = elevated_admin(&app).await;
    let r = a.post("/api/tunnel", json!({ "enabled": false })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{}", r.json);
    assert!(crate::tunnel::enabled(&app), "still on: the tunnel still runs");
    let n = tunnel_helper("tunnel-off-works", true);
    let (app, _rx, _dir) = test_app_netd("tunnel-off-works", &n);
    app.db.set_setting(crate::tunnel::KEY_ENABLED, "1").unwrap();
    let a = elevated_admin(&app).await;
    assert_eq!(a.post("/api/tunnel", json!({ "enabled": false })).await.status, S::OK);
    assert!(!crate::tunnel::enabled(&app));
}

/// `admin tunnel status` and `admin tunnel off`: off is for root, audited, and
/// goes through the same helper path as the admin page.
#[tokio::test]
async fn the_command_line_shows_and_turns_off_remote_access() {
    assert!(crate::control::root_only(&Ctl::Tunnel { off: true }));
    assert!(!crate::control::root_only(&Ctl::Tunnel { off: false }));
    let n = tunnel_helper("tunnel-cli-fails", false);
    let (app, _rx, _dir) = test_app_netd("tunnel-cli-fails", &n);
    app.db.set_setting(crate::tunnel::KEY_ENABLED, "1").unwrap();
    app.db.set_setting(crate::tunnel::KEY_HOST, "kvm.example.com").unwrap();
    let s = execute(&app.db, Some(&app), Ctl::Tunnel { off: false }).await.unwrap();
    assert_eq!((s["enabled"].clone(), s["host"].clone()), (json!(true), json!("kvm.example.com")));
    assert!(execute(&app.db, Some(&app), Ctl::Tunnel { off: true }).await.is_err());
    assert!(crate::tunnel::enabled(&app));
    let n = tunnel_helper("tunnel-cli-works", true);
    let (app, _rx, _dir) = test_app_netd("tunnel-cli-works", &n);
    app.db.set_setting(crate::tunnel::KEY_ENABLED, "1").unwrap();
    execute(&app.db, Some(&app), Ctl::Tunnel { off: true }).await.unwrap();
    assert!(!crate::tunnel::enabled(&app));
    assert!(app.db.audit_list(0, None, "tunnel.off").unwrap().iter().any(|r| r.action == "tunnel.off" && r.result == "ok"));
}
