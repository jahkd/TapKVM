//! Fixes from the 1.2.0 audit of the server API, the admin page's API and the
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

// ------------------------------------------------- fixes from the re-audit

/// One open pairing code and one open sign-in code of `uid`.
fn open_codes(app: &App, uid: i64) -> (String, String) {
    let ttl = Duration::from_secs(600);
    (app.sessions.create_pairing(uid, ttl), app.sessions.create_login_code(uid, ttl))
}

/// Both codes do nothing any more.
fn assert_codes_ended(app: &App, codes: &(String, String), why: &str) {
    assert_eq!(app.sessions.take_pairing(&codes.0), None, "{why}: the pairing code");
    assert_eq!(app.sessions.take_login_code(&codes.1), None, "{why}: the sign-in code");
}

/// A code made with a leaked password does not outlive that password: each password
/// change or reset ends the account's open codes, with or without *Also sign out apps*.
#[tokio::test]
async fn each_password_change_ends_the_open_codes() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let vid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    let aid = app.db.user_by_name("admin").unwrap().unwrap().id;
    let mut tv = Http::new(&app);
    tv.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    let other = open_codes(&app, aid);
    for body in [
        json!({ "reset_password": true }),
        json!({ "password": "Zq-Set-Pass-7731x-k" }),
        json!({ "reset_password": true, "sign_out_apps": true }),
    ] {
        let codes = open_codes(&app, vid);
        if body["sign_out_apps"].is_null() {
            assert_eq!(tv.get("/api/session").await.status, S::OK, "the app stays signed in");
        }
        assert_eq!(a.post(&format!("/api/users/{vid}"), body.clone()).await.status, S::OK);
        assert_codes_ended(&app, &codes, &body.to_string());
    }
    assert_eq!(app.sessions.take_pairing(&other.0), Some(aid), "another account's code stays");
    let codes = open_codes(&app, vid);
    execute(&app.db, Some(&app), Ctl::UserPasswd { name: "viewer".into(), password: None }).await.unwrap();
    assert_codes_ended(&app, &codes, "admin user passwd");
    // Your own password.
    let codes = open_codes(&app, aid);
    let r = a.post("/api/me/password", json!({ "old": ADMIN_PW.as_str(), "new": "Zq-New-Pass-7731x-k" })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_codes_ended(&app, &codes, "own password");
    assert_eq!(a.get("/api/session").await.status, S::OK, "this session stays");
}

/// A change of the groups, the permissions or the role ends the account's open codes,
/// and not its sessions.
#[tokio::test]
async fn an_access_change_ends_the_open_codes_and_keeps_the_sessions() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let id = user_in(&app, &a, "desk", &[crate::perm::OPERATOR.id]).await;
    let desk = web(&app, "desk", "user-password-1").await;
    let mut tv = Http::new(&app);
    tv.login_device("desk", "user-password-1", "tv").await;
    for body in [json!({ "perms": ["users.view"] }), json!({ "groups": [crate::perm::AUDITOR.id] }), json!({ "role": "admin" })] {
        let codes = open_codes(&app, id);
        let r = a.post(&format!("/api/users/{id}"), body.clone()).await;
        assert_eq!(r.status, S::OK, "{}", r.json);
        assert_codes_ended(&app, &codes, &body.to_string());
    }
    let codes = open_codes(&app, id);
    execute(&app.db, Some(&app), Ctl::UserRole { name: "desk".into(), role: "viewer".into() }).await.unwrap();
    assert_codes_ended(&app, &codes, "admin user role");
    assert_eq!(desk.get("/api/session").await.status, S::OK, "the admin-page session stays");
    assert_eq!(tv.get("/api/session").await.status, S::OK, "the app stays signed in");
    // More rights for a group: also for the codes of its members.
    let g = app.db.create_group("night shift", "", &[crate::perm::Perm::StreamView].into_iter().collect()).unwrap();
    assert_eq!(a.post(&format!("/api/users/{id}"), json!({ "groups": [g] })).await.status, S::OK);
    let codes = open_codes(&app, id);
    let r = a.post(&format!("/api/groups/{g}"), json!({ "name": "night shift", "perms": ["users.view"] })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_codes_ended(&app, &codes, "group update");
    // A change of the note ends nothing.
    let codes = open_codes(&app, id);
    assert_eq!(a.post(&format!("/api/users/{id}"), json!({ "note": "front desk" })).await.status, S::OK);
    assert_eq!(app.sessions.take_pairing(&codes.0), Some(id));
}

/// Wrong sign-ins through the tunnel lock the name for the tunnel, not at home; and
/// the other way round.
#[tokio::test]
async fn the_lock_of_a_name_is_separate_for_the_tunnel() {
    use crate::tunnel::as_tunnelled;
    let (app, _rx) = test_app();
    for i in 0..10 {
        let mut h = Http::from_ip(&app, &format!("203.0.113.{i}"));
        assert_eq!(as_tunnelled(h.login_device("viewer", "wrong-password", "x")).await.status, S::UNAUTHORIZED);
    }
    let mut far = Http::from_ip(&app, "198.51.100.1");
    let locked = as_tunnelled(far.login_device("viewer", VIEWER_PW.as_str(), "x")).await;
    assert_eq!(locked.status, S::TOO_MANY_REQUESTS, "locked in the tunnel");
    let mut home = Http::from_ip(&app, "10.5.0.1");
    assert_eq!(home.login_device("viewer", VIEWER_PW.as_str(), "tv").await.status, S::OK, "not locked at home");
    // An address known at home is not a known address in the tunnel.
    let mut same = Http::from_ip(&app, "10.5.0.1");
    assert_eq!(as_tunnelled(same.login_device("viewer", VIEWER_PW.as_str(), "x")).await.status, S::TOO_MANY_REQUESTS);

    let (app, _rx) = test_app();
    for i in 0..10 {
        let mut h = Http::from_ip(&app, &format!("10.5.1.{i}"));
        assert_eq!(h.login_device("viewer", "wrong-password", "x").await.status, S::UNAUTHORIZED);
    }
    let mut home = Http::from_ip(&app, "10.5.0.1");
    assert_eq!(home.login_device("viewer", VIEWER_PW.as_str(), "tv").await.status, S::TOO_MANY_REQUESTS, "locked at home");
    let mut far = Http::from_ip(&app, "198.51.100.1");
    assert_eq!(as_tunnelled(far.login_device("viewer", VIEWER_PW.as_str(), "x")).await.status, S::OK, "not locked in the tunnel");
}

/// The same for wrong authenticator codes.
#[tokio::test]
async fn the_lock_of_authenticator_codes_is_separate_for_the_tunnel() {
    use crate::tunnel::as_tunnelled;
    let (app, _rx) = test_app();
    let vid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    let secret = crate::totp::generate_secret();
    app.db.set_totp(vid, Some(&secret), true).unwrap();
    let good = crate::totp::code_at(&secret, unix_now()).unwrap();
    let wrong = if good == "000000" { "000001" } else { "000000" };
    let body = |code: &str| {
        json!({ "username": "viewer", "password": VIEWER_PW.as_str(), "totp": code,
                "device": { "name": "x", "platform": "android" } })
    };
    for i in 0..5 {
        let h = Http::from_ip(&app, &format!("203.0.113.{i}"));
        let r = as_tunnelled(h.post("/api/login", body(wrong))).await;
        assert_eq!((r.status, r.json["code"].as_str()), (S::UNAUTHORIZED, Some("totp_invalid")));
    }
    let r = as_tunnelled(Http::from_ip(&app, "198.51.100.1").post("/api/login", body(&good))).await;
    assert_eq!(r.json["code"], "totp_throttled", "locked in the tunnel");
    let r = Http::from_ip(&app, "10.5.0.1").post("/api/login", body(&good)).await;
    assert_eq!(r.status, S::OK, "not locked at home: {}", r.json);
}

/// Only the exact address of an earlier sign-in passes the lock of the name, not each
/// host of its IPv6 /64 network.
#[tokio::test]
async fn a_neighbour_of_a_known_ipv6_address_is_not_known() {
    let (app, _rx) = test_app();
    let mut mine = Http::from_ip(&app, "[2001:db8:1:2::1]");
    assert_eq!(mine.login_device("viewer", VIEWER_PW.as_str(), "tv").await.status, S::OK);
    let mut v4 = Http::from_ip(&app, "[::ffff:203.0.113.7]");
    assert_eq!(v4.login_device("viewer", VIEWER_PW.as_str(), "pc").await.status, S::OK);
    for i in 0..10 {
        let mut h = Http::from_ip(&app, &format!("10.6.0.{i}"));
        assert_eq!(h.login_device("viewer", "wrong-password", "x").await.status, S::UNAUTHORIZED);
    }
    let mut neighbour = Http::from_ip(&app, "[2001:db8:1:2::2]");
    assert_eq!(neighbour.login_device("viewer", VIEWER_PW.as_str(), "x").await.status, S::TOO_MANY_REQUESTS);
    let mut v4 = Http::from_ip(&app, "203.0.113.7");
    assert_eq!(v4.login_device("viewer", "wrong-password", "pc").await.status, S::UNAUTHORIZED, "the same IPv4 address is known");
    assert_eq!(mine.login_device("viewer", VIEWER_PW.as_str(), "tv").await.status, S::OK, "the known address signs in");
}

const DAY: i64 = 86_400;

/// A database with audit entries at `days` (days from now; negative: the past).
fn audit_at(now: i64, days: &[i64]) -> crate::db::Db {
    let db = crate::db::Db::open_in_memory().unwrap();
    db.audit_rows_at_for_test(&days.iter().map(|d| (now + d * DAY) * 1000).collect::<Vec<_>>()).unwrap();
    db
}

/// Prune with one year of retention at `now`; the days of the entries that are left.
/// The chain verifies each time.
fn left_after(db: &crate::db::Db, now: i64, base: i64) -> Vec<i64> {
    db.prune(90, 1000, 365, true, now).unwrap();
    let check = db.audit_verify().unwrap();
    assert!(check.ok, "{check:?}");
    db.audit_list(0, None, "").unwrap().iter().rev().map(|r| (r.ts / 1000 - base) / DAY).collect()
}

/// An audit entry with a time far in the future (a clock that was wrong) does not stop
/// the pruning, and goes when an entry after it is older than the retention time.
#[test]
fn a_future_audit_entry_does_not_stop_the_pruning() {
    let now = crate::db::unix_now();
    let db = audit_at(now, &[-500, 3650, -400, -10, -1]);
    assert_eq!(left_after(&db, now, now), [-10, -1]);
    // Between an old entry and a recent one, its true time is not known: it stays
    // until the entry after it is old.
    let db = audit_at(now, &[-400, 3650, -10, -1]);
    assert_eq!(left_after(&db, now, now), [3650, -10, -1]);
    assert_eq!(left_after(&db, now + 360 * DAY, now), [-1]);
    // Only future entries: they stay until a later entry with a correct time is old.
    let db = audit_at(now, &[3650, 3651]);
    assert_eq!(left_after(&db, now, now), [3650, 3651]);
    db.audit_rows_at_for_test(&[now * 1000]).unwrap();
    assert_eq!(left_after(&db, now, now), [3650, 3651, 0]);
    assert_eq!(left_after(&db, now + 366 * DAY, now), [] as [i64; 0]);
    db.audit("a", "ip", "x", "", "ok").unwrap();
    assert!(db.audit_verify().unwrap().ok, "the next entry continues the chain");
}

/// An entry with a time before the entry in front of it (a clock that fell back) says
/// nothing about its age: it stays until an entry after it is old.
#[test]
fn an_audit_entry_of_a_clock_that_fell_back_is_kept() {
    let now = crate::db::unix_now();
    let back = -(now / DAY);
    let db = audit_at(now, &[-400, back, -10]);
    assert_eq!(left_after(&db, now, now), [back, -10]);
    assert_eq!(left_after(&db, now + 3600, now), [back, -10], "also when it is the first entry");
    assert_eq!(left_after(&db, now + 356 * DAY, now), [] as [i64; 0]);
    let db = audit_at(now, &[-400, 3650, back, -10]);
    assert_eq!(left_after(&db, now, now), [3650, back, -10]);
    assert_eq!(left_after(&db, now + 3600, now), [3650, back, -10]);
    // A clock that is not trusted deletes nothing.
    let db = audit_at(now, &[-500, 3650, -400]);
    db.prune(90, 1000, 365, false, now).unwrap();
    assert_eq!(db.audit_verify().unwrap().rows, 3);
}

/// After a restart the last reported viewer version comes from the audit trail, also
/// from an entry made through the tunnel or carried over a restore: the same version is
/// not a change.
#[tokio::test]
async fn a_viewer_version_from_the_tunnel_is_read_back_without_the_mark() {
    for (n, restored) in ["", " [from before the restore, 2026-12-01 10:00:00]"].into_iter().enumerate() {
        let mut cfg = Config::default();
        cfg.network.netd_socket.clear();
        cfg.server.data_dir = crate::testtmp::dir(&format!("viewer-version-mark-{n}"));
        let (app, _rx) = test_app_with(cfg);
        let target = format!("linux-x86_64: 1.1.6{}{restored}", crate::tunnel::AUDIT_MARK);
        app.db.audit("viewer", "203.0.113.7", "update.viewer_version", &target, "ok").unwrap();
        let mut v = Http::new(&app);
        v.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
        v.get("/api/client/update?platform=linux-x86_64&version=1.1.6").await;
        let rows = app.db.audit_list(0, None, "update.viewer_version").unwrap();
        assert_eq!(rows.len(), 1, "no change: {:?}", rows.iter().map(|r| (&r.target, &r.result)).collect::<Vec<_>>());
        v.get("/api/client/update?platform=linux-x86_64&version=1.2.0").await;
        assert_eq!(app.db.audit_list(0, None, "update.viewer_version").unwrap()[0].result, "updated from 1.1.6");
    }
}

/// With one enabled user manager left, a disabled one can be deleted or demoted: that
/// one does not count.
#[tokio::test]
async fn a_disabled_user_manager_can_be_deleted_and_demoted() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let aid = app.db.user_by_name("admin").unwrap().unwrap().id;
    let boss = [crate::perm::ADMINISTRATOR.id];
    let ids = [user_in(&app, &a, "b1", &boss).await, user_in(&app, &a, "b2", &boss).await, user_in(&app, &a, "b3", &boss).await];
    for id in ids {
        assert_eq!(a.post(&format!("/api/users/{id}"), json!({ "disabled": true })).await.status, S::OK);
    }
    let r = a.post(&format!("/api/users/{}", ids[0]), json!({ "role": "viewer" })).await;
    assert_eq!(r.status, S::OK, "role: {}", r.json);
    let r = a.post(&format!("/api/users/{}", ids[1]), json!({ "groups": [crate::perm::VIEWER.id] })).await;
    assert_eq!(r.status, S::OK, "groups: {}", r.json);
    let r = a.req("DELETE", &format!("/api/users/{}", ids[2]), None).await;
    assert_eq!(r.status, S::OK, "delete: {}", r.json);
    // The last enabled one stays.
    let r = a.req("DELETE", &format!("/api/users/{aid}"), None).await;
    assert_eq!((r.status, r.json["error"].as_str()), (S::BAD_REQUEST, Some("you cannot delete yourself")));
    for body in [json!({ "role": "viewer" }), json!({ "disabled": true }), json!({ "groups": [crate::perm::VIEWER.id] })] {
        assert_eq!(a.post(&format!("/api/users/{aid}"), body).await.status, S::BAD_REQUEST);
    }
}

/// A wrong password or code in an open session has a machine-readable code, so the page
/// can tell it from a session that ended. The sign-in keeps its answer without a code
/// (docs/PROTOCOL.md).
#[tokio::test]
async fn a_wrong_password_in_a_session_has_a_code() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let r = a.post("/api/me/password", json!({ "old": "wrong-password", "new": "Zq-New-Pass-7731x-k" })).await;
    assert_eq!((r.status, r.json["code"].as_str()), (S::UNAUTHORIZED, Some("wrong_password")), "{}", r.json);
    let r = a.post("/api/elevate", json!({ "password": "wrong-password" })).await;
    assert_eq!((r.status, r.json["code"].as_str()), (S::UNAUTHORIZED, Some("wrong_password")), "{}", r.json);
    a.post("/api/me/totp/setup", json!({})).await;
    let r = a.post("/api/me/totp/enable", json!({ "code": "x" })).await;
    assert_eq!((r.status, r.json["code"].as_str()), (S::UNAUTHORIZED, Some("totp_invalid")), "{}", r.json);
    let r = Http::new(&app).login_web("admin", "wrong-password", None).await;
    assert_eq!((r.status, r.json["code"].as_str()), (S::UNAUTHORIZED, None));
    let r = Http::new(&app).get("/api/session").await;
    assert_eq!((r.status, r.json["code"].as_str()), (S::UNAUTHORIZED, None), "no session: no code");
}

/// The unencrypted link: anyone on the network can forge its `Kicked`, so the client
/// asks again over TLS. A real *Disconnect* there is repeated to that app's next TLS
/// stream, once, and to no other app.
#[tokio::test]
async fn a_disconnect_on_the_unencrypted_link_is_repeated_once_over_tls() {
    let (app, _rx) = test_app();
    app.db.set_setting(crate::plain::KEY_ENABLED, "1").unwrap();
    let https = serve(app.clone()).await;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let plain = l.local_addr().unwrap();
    let r = crate::plain::router(app.clone());
    tokio::spawn(async move { axum::serve(l, r.into_make_service_with_connect_info::<SocketAddr>()).await });
    let answer = async |addr, token: &str| {
        let mut ws = connect(addr).await;
        next_ctl(&mut ws).await; // hello
        send(&mut ws, Control::Auth { token: token.into() }).await;
        (next_ctl(&mut ws).await, ws)
    };
    let a = elevated_admin(&app).await;
    let kick = async || {
        let v = app.hub.viewers_json();
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(a.post(&format!("/api/viewers/{}/kick", v[0]["id"]), json!({})).await.status, S::OK);
    };
    let gone = || eventually("the viewer is gone", 5, || app.hub.viewer_count() == 0);
    let (mut tv, mut pc) = (Http::new(&app), Http::new(&app));
    tv.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    pc.login_device("viewer", VIEWER_PW.as_str(), "pc").await;
    let (tv_token, pc_token) = (tv.bearer.clone().unwrap(), pc.bearer.clone().unwrap());

    // Kicked on the unencrypted link.
    let on_plain = async || {
        let t = tv.post("/api/stream/plain-token", json!({})).await.json["token"].as_str().unwrap().to_string();
        let (c, mut ws) = answer(plain, &t).await;
        assert!(matches!(c, Control::AuthOk { .. }), "{c:?}");
        kick().await;
        loop {
            if let Control::Kicked { reason } = next_ctl(&mut ws).await {
                break reason;
            }
        }
    };
    let said = on_plain().await;
    gone().await;
    assert!(matches!(answer(https, "not-a-token").await.0, Control::AuthError { .. }), "a sign-in comes first");
    let (c, ws) = answer(https, &pc_token).await;
    assert!(matches!(c, Control::AuthOk { .. }), "another app of the same user: {c:?}");
    drop(ws);
    gone().await;
    let (c, _) = answer(https, &tv_token).await;
    assert!(matches!(&c, Control::Kicked { reason } if *reason == said), "the same message over TLS: {c:?}");
    let (c, ws) = answer(https, &tv_token).await;
    assert!(matches!(c, Control::AuthOk { .. }), "only once: {c:?}");

    // Kicked over TLS: the client believes it, so nothing is repeated.
    kick().await;
    gone().await;
    drop(ws);
    let (c, ws) = answer(https, &tv_token).await;
    assert!(matches!(c, Control::AuthOk { .. }), "after a kick over TLS: {c:?}");
    drop(ws);
    gone().await;

    // A revoked device is told that its sign-in is not valid, as before.
    on_plain().await;
    let id = app.db.list_devices().unwrap().into_iter().find(|d| d.name == "tv").unwrap().id;
    app.db.revoke_device(id).unwrap();
    assert!(matches!(answer(https, &tv_token).await.0, Control::AuthError { .. }));
}

/// The request of a signed-in browser as bytes, with `len` announced.
fn raw_post(a: &Http, path: &str, ctype: &str, len: usize) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: box\r\nCookie: tapkvm_session={}\r\nX-CSRF-Token: {}\r\nContent-Type: {ctype}\r\nContent-Length: {len}\r\n\r\n",
        a.cookie.as_deref().unwrap(),
        a.csrf.as_deref().unwrap()
    )
}

/// The browser goes away while the root helper works: the helper finishes, so
/// the audit trail must say who asked.
#[tokio::test(flavor = "multi_thread")]
async fn an_action_is_audited_when_the_browser_goes_away() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::AsyncWriteExt;
    let asked = Arc::new(AtomicBool::new(false));
    let seen = asked.clone();
    let n = FakeNetd::start("gone-audit", move |r| {
        if r["cmd"] == "backup_recovery" {
            seen.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(400));
        }
        NetdResponse::ok(json!({}))
    });
    let (app, _rx, dir) = test_app_netd("gone-audit", &n);
    let a = elevated_admin(&app).await;
    let mut c = tokio::net::TcpStream::connect(serve(app.clone()).await).await.unwrap();
    let body = r#"{"passphrase":"a long recovery phrase"}"#;
    let req = raw_post(&a, "/api/backups/recovery", "application/json", body.len()) + body;
    c.write_all(req.as_bytes()).await.unwrap();
    eventually("the helper is asked", 5, || asked.load(Ordering::SeqCst)).await;
    drop(c);
    eventually("the audit entry", 5, || {
        app.db.audit_list(50, None, "").unwrap().iter().any(|r| r.action == "backup.recovery_set" && r.result == "ok")
    })
    .await;
    let _ = std::fs::remove_dir_all(dir);
}

/// An upload whose client goes away stops, is audited as failed and leaves
/// nothing half-written: neither here nor with the root helper.
#[tokio::test(flavor = "multi_thread")]
async fn an_upload_stops_when_the_client_goes_away() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = crate::testtmp::dir("gone-up");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("media")).unwrap();
    let l = tokio::net::UnixListener::bind(dir.join("n.sock")).unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket = dir.join("n.sock").to_string_lossy().into_owned();
    cfg.server.data_dir = dir.clone();
    let (app, _rx) = test_app_with(cfg);
    let a = elevated_admin(&app).await;
    let addr = serve(app.clone()).await;
    let failed = |action: &str| app.db.audit_list(50, None, "").unwrap().iter().any(|r| r.action == action && r.result != "ok");

    // The server writes the file itself (virtual media).
    let (img, part) = (dir.join("media/disk.img"), dir.join("media/.disk.img.part"));
    std::fs::write(&img, "the old image").unwrap();
    let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
    c.write_all(raw_post(&a, "/api/kvm/media/upload?name=disk.img&overwrite=true", "application/octet-stream", 100_000).as_bytes())
        .await
        .unwrap();
    c.write_all(&[7; 1000]).await.unwrap();
    eventually("the upload runs", 5, || part.exists()).await;
    drop(c);
    eventually("the upload is audited", 5, || failed("kvm.media_upload")).await;
    assert!(!part.exists(), "the half file is removed");
    assert_eq!(std::fs::read_to_string(&img).unwrap(), "the old image");

    // The root helper writes it: its connection ends before the announced size.
    let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
    c.write_all(raw_post(&a, "/api/files/upload?path=/srv/x.bin", "application/octet-stream", 100_000).as_bytes()).await.unwrap();
    c.write_all(&[7; 1000]).await.unwrap();
    let (mut h, _) = tokio::time::timeout(Duration::from_secs(5), l.accept()).await.unwrap().unwrap();
    drop(c);
    let mut got = vec![];
    tokio::time::timeout(Duration::from_secs(5), h.read_to_end(&mut got)).await.expect("the helper is let go").unwrap();
    let line = got.iter().position(|b| *b == b'\n').unwrap() + 1;
    assert!(String::from_utf8_lossy(&got[..line]).contains("\"upload\"") && got.len() - line <= 1000, "{} bytes", got.len());
    eventually("the file upload is audited", 5, || failed("file.upload")).await;
    let _ = std::fs::remove_dir_all(dir);
}

/// A refused address on the internet counts for its /64, as the check does: another
/// address of the same network does not start again (D175).
#[test]
fn refusals_count_for_the_network_of_an_ipv6_address() {
    let (app, _rx) = test_app();
    for i in 0..30 {
        crate::api::audit_refusal(&app, &format!("2001:db8::{i:x}"), "vnc.login", "failed: not a local or VPN address");
    }
    assert!(!app.login_ip.allowed(&crate::auth::limit_key("2001:db8::ffff")));
}
