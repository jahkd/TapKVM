//! Permissions and groups (D49) and the access-revocation fixes from the
//! security review (A2–A5) through the real router.

use super::stream::{Ws, authed, serve};
use super::*;
use axum::http::StatusCode as S;
use serde_json::json;
use tapkvm_proto::Control;

pub(super) async fn web(app: &Arc<App>, user: &str, pw: &str) -> Http {
    let mut h = Http::new(app);
    let r = h.login_web(user, pw, None).await;
    assert_eq!(r.status, S::OK, "{user}: {:?}", r.json);
    h
}

pub(crate) async fn elevated_admin(app: &Arc<App>) -> Http {
    let a = web(app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    a
}

/// Create `name` with password PW and put them in `groups`.
pub(super) async fn user_in(app: &Arc<App>, a: &Http, name: &str, groups: &[i64]) -> i64 {
    let r = a.post("/api/users", json!({ "username": name, "password": "user-password-1", "role": "viewer" })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let id = r.json["id"].as_i64().unwrap();
    let r = a.post(&format!("/api/users/{id}"), json!({ "groups": groups })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let _ = app;
    id
}

#[tokio::test]
async fn existing_roles_become_groups() {
    let (app, _rx) = test_app();
    let admin = app.db.user_by_name("admin").unwrap().unwrap().id;
    let viewer = app.db.user_by_name("viewer").unwrap().unwrap().id;
    assert_eq!(app.db.user_group_ids(admin).unwrap(), vec![crate::perm::ADMINISTRATOR.id]);
    assert_eq!(app.db.user_group_ids(viewer).unwrap(), vec![crate::perm::VIEWER.id]);
    assert_eq!(app.db.user_perms(admin).unwrap().len(), crate::perm::Perm::ALL.len());
}

#[tokio::test]
async fn operator_and_auditor_see_only_their_part() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    user_in(&app, &a, "op", &[crate::perm::OPERATOR.id]).await;
    user_in(&app, &a, "aud", &[crate::perm::AUDITOR.id]).await;

    let op = web(&app, "op", "user-password-1").await;
    let st = op.get("/api/status").await;
    assert_eq!(st.status, S::OK);
    assert!(st.json["me"]["perms"].as_array().unwrap().iter().any(|p| p == "kvm.control"));
    assert!(st.json["stream"].is_object(), "operator sees the dashboard");
    assert!(st.json["disk_kind"].is_string() || st.json["disk_kind"].is_null(), "the detected disk (P-A9): {:?}", st.json["disk_kind"]);
    assert!(st.json.get("disk_kind").is_some(), "disk_kind is sent");
    assert_eq!(op.post("/api/session/stream-token", json!({})).await.status, S::OK, "live preview");
    assert_eq!(op.post("/api/input/rescan", json!({})).await.status, S::OK);
    assert_eq!(op.get("/api/users").await.status, S::FORBIDDEN);
    assert_eq!(op.get("/api/viewers").await.status, S::FORBIDDEN, "who is watching needs users.view (P-A3)");
    assert_eq!(op.get("/api/audit").await.status, S::FORBIDDEN);
    assert_eq!(op.post("/api/settings", json!({ "audio_enabled": false })).await.status, S::FORBIDDEN);
    let r = op.post("/api/elevate", json!({ "password": "user-password-1" })).await;
    assert_eq!(r.status, S::OK, "elevation alone grants nothing new");
    assert_eq!(op.post("/api/system/reboot", json!({})).await.status, S::FORBIDDEN);

    let aud = web(&app, "aud", "user-password-1").await;
    assert_eq!(aud.get("/api/audit").await.status, S::OK);
    assert_eq!(aud.get("/api/audit/verify").await.status, S::OK);
    assert_eq!(aud.get("/api/users").await.status, S::OK);
    assert_eq!(aud.post("/api/clients", json!({ "name": "tv" })).await.status, S::FORBIDDEN, "auditor changes nothing");
    assert_eq!(aud.post("/api/session/stream-token", json!({})).await.status, S::FORBIDDEN, "no live preview");
}

#[tokio::test]
async fn viewers_and_app_tokens_cannot_use_the_admin_page() {
    let (app, _rx) = test_app();
    let mut v = Http::new(&app);
    assert_eq!(v.login_web("viewer", VIEWER_PW.as_str(), None).await.status, S::FORBIDDEN, "viewer: apps only");
    // An admin's 365-day app token can watch but not administer (review A4).
    let mut d = Http::new(&app);
    assert_eq!(d.login_device("admin", ADMIN_PW.as_str(), "laptop").await.status, S::OK);
    let r = d.get("/api/users").await;
    assert_eq!(r.status, S::FORBIDDEN);
    assert!(r.json["error"].as_str().unwrap().contains("can only watch"), "{:?}", r.json);
    assert_eq!(d.get("/api/session").await.status, S::OK, "own session info still works");
}

#[tokio::test]
async fn groups_extra_permissions_and_lockout_protection() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let cat = a.get("/api/perms").await;
    assert_eq!(cat.json["groups"].as_array().unwrap().len(), crate::perm::BUILTINS.len(), "built-in groups");
    assert!(cat.json["perms"].as_array().unwrap().iter().any(|p| p["key"] == "audit.view"));

    // Built-ins are fixed.
    assert_eq!(a.post("/api/groups/4", json!({ "name": "x", "perms": [] })).await.status, S::BAD_REQUEST);
    // A custom group, then a user in it with one extra permission.
    let g = a.post("/api/groups", json!({ "name": "Night shift", "perms": ["dashboard.view", "logs.view"] })).await;
    assert_eq!(g.status, S::OK, "{:?}", g.json);
    let gid = g.json["id"].as_i64().unwrap();
    assert!(gid >= crate::perm::FIRST_CUSTOM_GROUP);
    assert_eq!(a.post("/api/groups", json!({ "name": "night SHIFT", "perms": [] })).await.status, S::BAD_REQUEST, "unique name");
    assert_eq!(a.post("/api/groups", json!({ "name": "x", "perms": ["root.everything"] })).await.status, S::BAD_REQUEST);
    let id = user_in(&app, &a, "night", &[gid]).await;
    assert_eq!(a.post(&format!("/api/users/{id}"), json!({ "perms": ["audit.view"] })).await.status, S::OK);
    let n = web(&app, "night", "user-password-1").await;
    assert_eq!(n.get("/api/events").await.status, S::OK, "from the group");
    assert_eq!(n.get("/api/audit").await.status, S::OK, "extra permission");
    assert_eq!(n.get("/api/users").await.status, S::FORBIDDEN);
    // Changes apply at once to the live session.
    assert_eq!(a.post(&format!("/api/users/{id}"), json!({ "perms": [] })).await.status, S::OK);
    assert_eq!(n.get("/api/audit").await.status, S::FORBIDDEN, "revoked immediately");
    // A group in use can't be deleted.
    assert_eq!(a.req("DELETE", &format!("/api/groups/{gid}"), None).await.status, S::BAD_REQUEST);

    // Never leave nobody able to manage users.
    let admin = app.db.user_by_name("admin").unwrap().unwrap().id;
    let r = a.post(&format!("/api/users/{admin}"), json!({ "groups": [crate::perm::OPERATOR.id] })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{:?}", r.json);
    // Access changes are audited.
    assert!(app.db.audit_list(50, None, "").unwrap().iter().any(|r| r.action == "user.access" && r.target.contains("Night shift")));
}

#[tokio::test]
async fn access_changes_and_admin_impersonation_need_elevation() {
    let (app, _rx) = test_app();
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    // Watch-only accounts are routine…
    let r = a.post("/api/clients", json!({ "name": "tv" })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    // …giving admin-page access is not.
    let vid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    let r = a.post(&format!("/api/users/{vid}"), json!({ "groups": [crate::perm::OPERATOR.id] })).await;
    assert_eq!(r.json["code"], "elevation_required");
    let r = a.post("/api/groups", json!({ "name": "g", "perms": [] })).await;
    assert_eq!(r.json["code"], "elevation_required");
    // A pairing code for another admin-page user = impersonation (review A4).
    let e = elevated_admin(&app).await;
    let op = user_in(&app, &e, "op", &[crate::perm::OPERATOR.id]).await;
    assert_eq!(a.post(&format!("/api/users/{op}/pairing"), json!({})).await.json["code"], "elevation_required");
    assert_eq!(a.post(&format!("/api/users/{vid}/pairing"), json!({})).await.status, S::OK, "a viewer's is routine");
    // Enrolling an authenticator needs elevation (review A3).
    assert_eq!(a.post("/api/me/totp/setup", json!({})).await.json["code"], "elevation_required");
}

#[tokio::test]
async fn many_wrong_pairing_codes_cancel_all_open_codes() {
    let (app, _rx) = test_app();
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let vid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    let code = a.post(&format!("/api/users/{vid}/pairing"), json!({})).await.json["code"].as_str().unwrap().to_string();
    // Wrong codes from many addresses (each under its own per-IP limit).
    for i in 0..crate::auth::PAIR_FAIL_BUDGET {
        let mut h = Http::new(&app);
        h.ip = SocketAddr::from(([10, 0, (i / 200) as u8, (i % 200) as u8 + 1], 5000));
        let r = h.post("/api/pair", json!({ "code": "000000", "device": { "name": "x", "platform": "linux" } })).await;
        assert_eq!(r.status, S::UNAUTHORIZED);
    }
    let r = Http::new(&app).post("/api/pair", json!({ "code": code, "device": { "name": "tv", "platform": "linux" } })).await;
    assert_eq!(r.status, S::UNAUTHORIZED, "the real code was cancelled too");
}

#[tokio::test]
async fn signing_out_ends_the_browser_preview_and_remote_control() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let tok = a.post("/api/session/stream-token", json!({})).await.json["token"].as_str().unwrap().to_string();
    let mut ws = authed(addr, &tok).await;
    assert_eq!(a.post("/api/logout", json!({})).await.status, S::OK);
    let why = kicked_within(&mut ws, 12).await;
    assert!(why.contains("signed out"), "{why}");
}

#[tokio::test]
async fn removing_the_watch_permission_ends_an_app_stream() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let mut v = Http::new(&app);
    v.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    let mut ws = authed(addr, v.bearer.as_deref().unwrap()).await;
    // Move the viewer into an empty custom group: no stream.view any more.
    let e = elevated_admin(&app).await;
    let gid = e.post("/api/groups", json!({ "name": "nothing", "perms": [] })).await.json["id"].as_i64().unwrap();
    let vid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    assert_eq!(e.post(&format!("/api/users/{vid}"), json!({ "groups": [gid] })).await.status, S::OK);
    kicked_within(&mut ws, 12).await;
}

/// Wait up to `secs` for a `kicked` message (live re-checks run every 5 s).
/// Returns its reason, or "closed" if the server just closed the socket.
async fn kicked_within(ws: &mut Ws, secs: u64) -> String {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message;
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        match tokio::time::timeout_at(end, ws.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => {
                if let Ok(Control::Kicked { reason }) = Control::from_json(&t) {
                    return reason;
                }
            }
            Ok(Some(Ok(_))) => continue,
            Ok(_) => return "closed".into(),
            Err(_) => panic!("not kicked within {secs} s"),
        }
    }
}

/// The break-glass sign-in code (D50, D188): in every build; single use; signs in elevated; audited; never for watch-only users.
#[tokio::test]
async fn one_time_sign_in_code() {
    let (app, _rx) = test_app();
    let admin = app.db.user_by_name("admin").unwrap().unwrap().id;
    let code = app.sessions.create_login_code(admin, Duration::from_secs(600));
    let mut h = Http::new(&app);
    let r = h.post("/api/login/code", json!({ "code": code })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert!(r.set_cookie.as_deref().unwrap().contains("HttpOnly"));
    let c = r.set_cookie.unwrap();
    h.cookie = Some(c.split(';').next().unwrap().trim_start_matches("tapkvm_session=").to_string());
    h.csrf = r.json["csrf"].as_str().map(String::from);
    assert!(h.get("/api/session").await.json["elevated_secs"].as_u64().unwrap() > 1100, "starts elevated");
    // Single use.
    assert_eq!(Http::new(&app).post("/api/login/code", json!({ "code": code })).await.status, S::UNAUTHORIZED);
    assert!(app.db.audit_list(20, None, "").unwrap().iter().any(|a| a.action == "login.code" && a.result == "ok"));
    // Watch-only accounts can't use one.
    let viewer = app.db.user_by_name("viewer").unwrap().unwrap().id;
    let vc = app.sessions.create_login_code(viewer, Duration::from_secs(600));
    assert_eq!(Http::new(&app).post("/api/login/code", json!({ "code": vc })).await.status, S::UNAUTHORIZED);
}

/// Review A1: oversized usernames are refused before anything is stored, and a
/// throttled flood leaves one audit row, not one per attempt.
#[tokio::test]
async fn login_floods_dont_fill_the_audit_trail() {
    let (app, _rx) = test_app();
    let h = Http::new(&app);
    let big = "x".repeat(100_000);
    let r = h.post("/api/login", json!({ "username": big, "password": "y" })).await;
    assert_eq!(r.status, S::BAD_REQUEST);
    let audit_rows = || app.db.audit_list(0, None, "").unwrap().len();
    let before = audit_rows();
    for _ in 0..40 {
        h.post("/api/login", json!({ "username": "admin", "password": "wrong-password" })).await;
    }
    let throttled = app.db.audit_list(0, None, "").unwrap().iter().filter(|a| a.result.starts_with("throttled")).count();
    assert!(throttled <= 2, "one per limiter and window, got {throttled}");
    assert!(audit_rows() - before <= 25, "failures are audited, the flood isn't: {}", audit_rows() - before);
}

/// Review A6: a password-guessing flood from elsewhere doesn't lock the admin
/// out of an address they signed in from before.
#[tokio::test]
async fn username_lock_spares_known_good_addresses() {
    let (app, _rx) = test_app();
    let mut home = Http::from_ip(&app, "192.168.1.20");
    assert_eq!(home.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    // An attacker from several addresses locks the username.
    for i in 0..12 {
        let h = Http::from_ip(&app, &format!("10.9.0.{i}"));
        h.post("/api/login", json!({ "username": "admin", "password": "guess" })).await;
    }
    let other = Http::from_ip(&app, "10.9.0.200");
    assert_eq!(other.post("/api/login", json!({ "username": "admin", "password": ADMIN_PW.as_str() })).await.status, S::TOO_MANY_REQUESTS);
    let mut again = Http::from_ip(&app, "192.168.1.20");
    assert_eq!(again.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK, "known-good address still works");
}

/// D56: session times are a security setting (elevated, audited, limited) and
/// take effect at once.
#[tokio::test]
async fn session_times_are_limited_elevated_and_apply_at_once() {
    let (app, _rx) = test_app();
    let mut a = Http::new(&app);
    assert_eq!(a.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    let g = a.get("/api/session-times").await;
    assert_eq!(g.json["settings"]["idle_minutes"], 30);
    assert_eq!(g.json["limits"]["elevated_minutes"], json!([5, 60]));
    let t = json!({ "max_hours": 8, "idle_minutes": 15, "elevated_minutes": 5 });
    assert_eq!(a.post("/api/session-times", t.clone()).await.status, S::FORBIDDEN, "needs elevation");
    let r = a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await;
    assert_eq!(r.json["elevated_secs"], 1200);
    assert_eq!(
        a.post("/api/session-times", json!({ "max_hours": 8, "idle_minutes": 15, "elevated_minutes": 240 })).await.status,
        S::BAD_REQUEST
    );
    assert_eq!(a.post("/api/session-times", t).await.status, S::OK);
    // The running elevation is cut to the new, shorter limit; new ones use it.
    let left = a.get("/api/session").await.json["elevated_secs"].as_u64().unwrap();
    assert!(left <= 300, "running elevation shortened: {left}");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.json["elevated_secs"], 300);
    assert_eq!(app.sessions.idle(), std::time::Duration::from_secs(15 * 60));
    assert!(app.db.audit_list(0, None, "").unwrap().iter().any(|e| e.action == "session.times" && e.target.contains("idle 30→15 min")));
}

/// D60: nobody can grant more than they hold, or act on someone with more permissions.
#[tokio::test]
async fn no_privilege_escalation() {
    use crate::perm::{ADMINISTRATOR, SYSTEM_ADMIN, USER_MANAGER, VIEWER};
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let admin_id = app.db.user_by_name("admin").unwrap().unwrap().id;
    user_in(&app, &a, "onboarder", &[USER_MANAGER.id]).await;
    let um = web(&app, "onboarder", "user-password-1").await;
    assert_eq!(um.post("/api/elevate", json!({ "password": "user-password-1" })).await.status, S::OK);

    // Routine work: a watch-only account in the Viewer group.
    let tv = user_in(&app, &um, "lobby-tv", &[VIEWER.id]).await;
    // Grants beyond its own permissions are refused, and say why.
    let r = um.post(&format!("/api/users/{tv}"), json!({ "groups": [SYSTEM_ADMIN.id] })).await;
    assert_eq!(r.status, S::FORBIDDEN, "{:?}", r.json);
    assert!(r.json["error"].as_str().unwrap().contains("system.manage"), "{:?}", r.json);
    assert_eq!(um.post(&format!("/api/users/{tv}"), json!({ "perms": ["files.read"] })).await.status, S::FORBIDDEN);
    assert_eq!(um.post("/api/groups", json!({ "name": "Escalate", "perms": ["system.manage"] })).await.status, S::FORBIDDEN);
    assert_eq!(
        um.post("/api/users", json!({ "username": "boss2", "password": "user-password-1", "role": "admin" })).await.status,
        S::FORBIDDEN
    );
    // Not on itself either.
    let me = app.db.user_by_name("onboarder").unwrap().unwrap().id;
    assert_eq!(um.post(&format!("/api/users/{me}"), json!({ "groups": [USER_MANAGER.id, ADMINISTRATOR.id] })).await.status, S::FORBIDDEN);
    // Nothing on the administrator with more permissions: password, disable, delete, pairing.
    assert_eq!(um.post(&format!("/api/users/{admin_id}"), json!({ "reset_password": true })).await.status, S::FORBIDDEN);
    assert_eq!(um.post(&format!("/api/users/{admin_id}"), json!({ "disabled": true })).await.status, S::FORBIDDEN);
    assert_eq!(um.req("DELETE", &format!("/api/users/{admin_id}"), None).await.status, S::FORBIDDEN);
    assert_eq!(um.post(&format!("/api/users/{admin_id}/pairing"), json!({})).await.status, S::FORBIDDEN);
    // An administrator's custom group can't be edited by it either.
    let g = a.post("/api/groups", json!({ "name": "Ops", "perms": ["system.manage", "users.view"] })).await.json["id"].as_i64().unwrap();
    assert_eq!(um.post(&format!("/api/groups/{g}"), json!({ "name": "Ops", "perms": ["users.view"] })).await.status, S::FORBIDDEN);
    // The admin is unaffected.
    assert_eq!(a.post(&format!("/api/users/{tv}"), json!({ "groups": [SYSTEM_ADMIN.id] })).await.status, S::OK);
    // Refusals don't change anything.
    assert_eq!(app.db.user_group_ids(me).unwrap(), vec![USER_MANAGER.id]);
    assert!(!app.db.user_by_id(admin_id).unwrap().unwrap().disabled);
}

/// D60: device renames are audited now, deletes name the device and owner.
#[tokio::test]
async fn device_changes_are_audited() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let uid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    let did = app.db.upsert_device(uid, "Phone", "android", "10.0.0.9").unwrap().id;
    assert_eq!(a.post(&format!("/api/devices/{did}/rename"), json!({ "name": "Kitchen phone" })).await.status, S::OK);
    assert_eq!(a.req("DELETE", &format!("/api/devices/{did}"), None).await.status, S::OK);
    let log = app.db.audit_list(0, None, "").unwrap();
    assert!(log.iter().any(|e| e.action == "device.rename" && e.target.contains("Phone of viewer → Kitchen phone")));
    assert!(log.iter().any(|e| e.action == "device.delete" && e.target.contains("Kitchen phone of viewer")));
}

/// D60: a changed password signs out the account's other admin-page sessions.
#[tokio::test]
async fn password_changes_end_other_sessions() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let uid = user_in(&app, &a, "ops", &[crate::perm::OPERATOR.id]).await;
    let laptop = web(&app, "ops", "user-password-1").await;
    let phone = web(&app, "ops", "user-password-1").await;
    // Own change: the other browser is signed out, this one stays.
    let r = laptop.post("/api/me/password", json!({ "old": "user-password-1", "new": "user-password-2" })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert_eq!(r.json["ended_sessions"], 1);
    assert_eq!(laptop.get("/api/session").await.status, S::OK);
    assert_eq!(phone.get("/api/session").await.status, S::UNAUTHORIZED);
    // An admin's reset signs out all of theirs.
    let r = a.post(&format!("/api/users/{uid}"), json!({ "reset_password": true })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert_eq!(laptop.get("/api/session").await.status, S::UNAUTHORIZED);
    assert!(app.db.audit_list(0, None, "").unwrap().iter().any(|e| e.action == "user.password_reset" && e.target.contains("ended 1")));
}

/// D78: dashboard statistics need the dashboard permission and have the
/// shape the page draws from.
#[tokio::test]
async fn system_stats_for_the_dashboard() {
    let (app, _rx) = test_app();
    let mut a = Http::new(&app);
    assert_eq!(a.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    let r = a.get("/api/system/stats").await;
    assert_eq!(r.status, S::OK);
    let j = &r.json;
    assert_eq!((j["interval_s"].clone(), j["info"]["version"].clone()), (json!(5), json!(env!("CARGO_PKG_VERSION"))));
    assert!(j["info"]["cores"].as_u64().unwrap() >= 1 && j["info"]["arch"].is_string());
    let s = j["samples"].as_array().unwrap();
    assert!(!s.is_empty(), "the first request samples on the spot");
    let last = s.last().unwrap();
    assert!(last["mem_total_mb"].as_u64().unwrap() > 0 && last["load"].as_array().unwrap().len() == 3);
    assert!(last["disks"].as_array().unwrap().iter().any(|d| d["name"] == "system" && d["total"].as_u64().unwrap() > 0));
    assert!(last["net"].is_array() && last["viewers"] == 0);
    // A watch-only user has no dashboard.
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    user_in(&app, &a, "watcher", &[1]).await;
    let mut v = Http::new(&app);
    let _ = v.login_web("watcher", "user-password-1", None).await;
    assert_ne!(v.get("/api/system/stats").await.status, S::OK);
}

/// P-B8: an Operator (recording.manage, no settings.view) sees where a
/// recording can go and starts one in memory.
#[tokio::test]
async fn recording_operators_see_the_locations_and_record_to_memory() {
    let (app, _rx) = test_app();
    app.hub.set_video_config(Some(tapkvm_proto::VideoConfig {
        codec: "avc1.640028".into(),
        width: 1280,
        height: 720,
        fps: 30,
        bitrate_kbps: 2000,
        level: 3,
    }));
    let admin = elevated_admin(&app).await;
    user_in(&app, &admin, "op", &[crate::perm::OPERATOR.id]).await;
    let op = web(&app, "op", "user-password-1").await;
    let r = op.get("/api/storage/locations").await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let ram = r.json["locations"].as_array().unwrap().iter().find(|l| l["kind"] == "ram").expect("memory is listed").clone();
    let dir = format!("{}/op-{}", ram["path"].as_str().unwrap(), std::process::id());
    let r = op.post("/api/recording/start", json!({ "dir": dir, "max_minutes": 1 })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert!(app.recorder.status.lock().unwrap().active);
    assert_eq!(op.post("/api/recording/stop", json!({})).await.status, S::OK);
    // Still nothing else of the settings.
    assert_eq!(op.get("/api/shares").await.status, S::FORBIDDEN);
    let _ = std::fs::remove_dir_all(dir);
}

/// The table that the portal's own tests read too (portal/src/guards/actions.test.ts).
fn portal_table() -> serde_json::Value {
    serde_json::from_str(include_str!("../../../../portal/src/guards/permissions.json")).unwrap()
}

#[derive(serde::Deserialize)]
struct Action {
    route: String,
    perm: String,
    /// A body that the route accepts, so that a refusal is about the permission.
    body: Option<serde_json::Value>,
}

/// The portal asks for the code before a download of one of these.
#[test]
fn the_portal_knows_the_downloads_that_need_the_code() {
    let mut routes = super::access::elevated_get_routes();
    routes.sort();
    assert_eq!(portal_table()["elevated_downloads"], json!(routes));
}

/// The role matrix (portal audit GA4/GB5/GC7): for every built-in group that
/// can open the admin page, every control in pure.js `ACTION_PERMS` is
/// refused (403) exactly when the group lacks its permission. The page hides
/// controls from the same table, so hidden == refused.
#[tokio::test]
async fn every_group_is_refused_exactly_the_actions_it_lacks() {
    // Its own data folder: the certificate actions write there.
    let dir = std::env::temp_dir().join(format!("tapkvm-matrix-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.server.data_dir = dir.clone();
    let (app, mut rx) = test_app_with(cfg);
    assert!(!app.netd.enabled(), "no root helper: the restart and update actions do nothing");
    // Settings changes queue supervisor commands; nobody else reads them here.
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let admin = elevated_admin(&app).await;
    let table = &portal_table()["actions"];
    let table: Vec<Action> = serde_json::from_value(table.clone()).unwrap();
    // Real targets for routes with `{user}` / `{group}`, so a refusal can't
    // hide behind "not found".
    let target = user_in(&app, &admin, "matrix-target", &[crate::perm::VIEWER.id]).await.to_string();
    let r = admin.post("/api/groups", json!({ "name": "Matrix target", "perms": [] })).await;
    let group = r.json["id"].as_i64().map(|i| i.to_string()).unwrap_or_default();
    let mut checked = 0;
    for g in crate::perm::BUILTINS {
        let name = format!("matrix{}", g.id);
        user_in(&app, &admin, &name, &[g.id]).await;
        let mut h = Http::new(&app);
        if h.login_web(&name, "user-password-1", None).await.status != S::OK {
            continue; // no admin page for this group (Viewer, App operator)
        }
        // Elevated, so a refusal can only be the permission.
        let _ = h.post("/api/elevate", json!({ "password": "user-password-1" })).await;
        let has = crate::perm::builtin_perms(g.id);
        for Action { route, perm, body } in &table {
            let (method, path) = route.split_once(' ').unwrap();
            let path = path.replace("{user}", &target).replace("{group}", &group);
            let path = path.as_str();
            let allowed = perm.split('|').any(|p| crate::perm::Perm::parse(p).is_some_and(|p| has.contains(&p)));
            let body = if method == "GET" { None } else { Some(body.clone().unwrap_or_else(|| json!({}))) };
            let r = h.req(method, path, body).await;
            if allowed {
                assert_ne!(r.status, S::FORBIDDEN, "{} may use {route} ({perm}) but is refused: {}", g.name, r.json);
            } else {
                assert_eq!(r.status, S::FORBIDDEN, "{} lacks {perm} but {route} was allowed: {}", g.name, r.json);
            }
            checked += 1;
        }
    }
    assert!(checked >= table.len() * 4, "only {checked} checks");
    let _ = std::fs::remove_dir_all(dir);
}

/// Item 16 F7: the client's user name follows the shared case table, and a
/// name that leaves too little is refused naming the field.
#[tokio::test]
async fn client_names_follow_the_shared_rule() {
    for (typed, want) in super::js::CLIENT_NAME_CASES {
        assert_eq!(crate::api::client_username(typed).unwrap_or_default(), *want, "{typed:?}");
    }
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let r = a.post("/api/clients", json!({ "name": "   " })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{}", r.json);
    assert!(r.json["error"].as_str().unwrap_or("").starts_with("name:"), "{}", r.json);
}

/// P-A1/GA7: the page's background polls (status, stats, viewers, connected
/// devices) carry `X-TapKVM-Background: 1` and do not count as activity, so
/// an open tab no longer defeats the idle sign-out. A request without the
/// header still does, and neither kind renews an elevation.
#[tokio::test]
async fn background_polls_do_not_keep_a_session_alive() {
    use std::time::Duration;
    const BG: &[(&str, &str)] = &[("x-tapkvm-background", "1")];
    let (app, _rx) = test_app();
    app.sessions.set_timings(Duration::from_millis(1000), Duration::from_secs(60));
    // The test moves the clock, so a slow request on a busy machine changes nothing.
    app.sessions.freeze_clock();
    let polled = web(&app, "admin", ADMIN_PW.as_str()).await;
    let active = web(&app, "admin", ADMIN_PW.as_str()).await;
    for step in 0..16 {
        for path in ["/api/status", "/api/system/stats", "/api/viewers", "/api/connected"] {
            let young = step < 5;
            let r = polled.get_with(path, BG).await;
            assert!(!young || r.status != S::UNAUTHORIZED, "{path} while the session is still young");
        }
        assert_eq!(active.get("/api/status").await.status, S::OK);
        app.sessions.advance_clock(Duration::from_millis(100));
    }
    assert_eq!(polled.get("/api/session").await.status, S::UNAUTHORIZED, "only background polls: idle sign-out");
    assert_eq!(active.get("/api/session").await.status, S::OK, "real requests keep the session");

    // Polling does not renew an elevation.
    app.sessions.set_timings(Duration::from_secs(60), Duration::from_millis(300));
    let e = elevated_admin(&app).await;
    for _ in 0..5 {
        let _ = e.get_with("/api/status", BG).await;
        app.sessions.advance_clock(Duration::from_millis(100));
    }
    let st = e.get_with("/api/status", BG).await;
    assert_eq!(st.json["me"]["elevated_secs"].as_u64().unwrap_or(0), 0, "{:?}", st.json["me"]);
    // The idle time a background poll sees keeps growing.
    let first = e.get_with("/api/sessions", BG).await;
    app.sessions.advance_clock(Duration::from_millis(1100));
    let _ = e.get_with("/api/status", BG).await;
    let second = e.get_with("/api/sessions", BG).await;
    let idle =
        |r: &Resp| r.json["web"].as_array().and_then(|a| a.iter().find(|s| s["current"] == true)).and_then(|s| s["idle_secs"].as_u64());
    assert!(idle(&second) > idle(&first), "{:?} then {:?}", first.json, second.json);
}

/// P-A6: a password reset says how many admin-page sessions it ended (the
/// page shows it instead of "existing sessions keep working").
#[tokio::test]
async fn a_password_reset_reports_the_sessions_it_ended() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let id = user_in(&app, &a, "resetme", &[crate::perm::OPERATOR.id]).await;
    let one = web(&app, "resetme", "user-password-1").await;
    let two = web(&app, "resetme", "user-password-1").await;
    let r = a.post(&format!("/api/users/{id}"), json!({ "reset_password": true })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert_eq!(r.json["ended_sessions"], 2, "{:?}", r.json);
    assert!(r.json["password"].as_str().is_some_and(|p| p.len() >= 14));
    assert_eq!(one.get("/api/session").await.status, S::UNAUTHORIZED);
    assert_eq!(two.get("/api/session").await.status, S::UNAUTHORIZED);
    // Nobody signed in: nothing ended, and the answer says so.
    let r = a.post(&format!("/api/users/{id}"), json!({ "reset_password": true })).await;
    assert_eq!(r.json["ended_sessions"], 0, "{:?}", r.json);
}

/// GA5: what Clients saves survives a save and a restart: a group created
/// and then renamed with new permissions, a renamed device and a user's
/// groups and extra permissions, read back through the API and then from the
/// database file as the next start loads it.
#[tokio::test]
async fn clients_changes_survive_a_save_and_a_restart() {
    let dir = crate::testtmp::dir("ga5-round-trip");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = crate::config::Config::default();
    cfg.network.netd_socket.clear();
    cfg.server.data_dir = dir.clone();
    let file = dir.join("tapkvm.db");
    let (app, _rx) = test_app_with_db(cfg, crate::db::Db::open(&file).unwrap());
    let a = elevated_admin(&app).await;

    // Group: create, then rename with other permissions.
    let g = a.post("/api/groups", json!({ "name": "Night shift", "description": "first", "perms": ["dashboard.view"] })).await;
    assert_eq!(g.status, S::OK, "{:?}", g.json);
    let gid = g.json["id"].as_i64().unwrap();
    let r = a
        .post(
            &format!("/api/groups/{gid}"),
            json!({ "name": "Late shift", "description": "after 22:00", "perms": ["dashboard.view", "logs.view"] }),
        )
        .await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let cat = a.get("/api/perms").await;
    let got = cat.json["groups"].as_array().unwrap().iter().find(|x| x["id"] == gid).cloned().unwrap();
    assert_eq!((got["name"].as_str(), got["description"].as_str()), (Some("Late shift"), Some("after 22:00")));
    let mut perms: Vec<&str> = got["perms"].as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
    perms.sort();
    assert_eq!(perms, ["dashboard.view", "logs.view"]);

    // User: groups and an extra permission.
    let uid = user_in(&app, &a, "ga5-user", &[gid]).await;
    assert_eq!(
        a.post(&format!("/api/users/{uid}"), json!({ "groups": [gid, crate::perm::VIEWER.id], "perms": ["audit.view"] })).await.status,
        S::OK
    );
    let users = a.get("/api/users").await;
    let u = users.json.as_array().unwrap().iter().find(|x| x["id"] == uid).cloned().unwrap();
    assert_eq!(u["groups"], json!([crate::perm::VIEWER.id, gid]), "{u}");
    assert_eq!(u["direct_perms"], json!(["audit.view"]), "{u}");

    // Device: an app sign-in, renamed.
    let mut d = Http::new(&app);
    assert_eq!(d.login_device("admin", ADMIN_PW.as_str(), "laptop").await.status, S::OK);
    let dev = a.get("/api/devices").await.json.as_array().unwrap().iter().find(|x| x["name"] == "laptop").cloned().unwrap();
    let did = dev["id"].as_i64().unwrap();
    assert_eq!(a.post(&format!("/api/devices/{did}/rename"), json!({ "name": "Lobby TV" })).await.status, S::OK);
    let dev = a.get("/api/devices").await.json.as_array().unwrap().iter().find(|x| x["id"] == did).cloned().unwrap();
    assert_eq!(dev["name"], "Lobby TV");

    // Save, then open the file the way the next start does.
    let r = a.post("/api/system/flush", json!({})).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let copy = dir.join("reopened.db");
    std::fs::copy(&file, &copy).unwrap();
    let db = crate::db::Db::open(&copy).unwrap();
    let g = db.list_groups().unwrap().into_iter().find(|x| x.id == gid).expect("group saved");
    let mut gp = g.perms.clone();
    gp.sort();
    assert_eq!((g.name.as_str(), g.description.as_str(), gp), ("Late shift", "after 22:00", vec!["dashboard.view", "logs.view"]));
    assert_eq!(db.user_group_ids(uid).unwrap(), vec![crate::perm::VIEWER.id, gid]);
    let direct: Vec<&str> = db.user_direct_perms(uid).unwrap().iter().map(|p| p.key()).collect();
    assert_eq!(direct, ["audit.view"]);
    assert_eq!(db.device(did).unwrap().expect("device saved").name, "Lobby TV");
    let _ = std::fs::remove_dir_all(&dir);
}

/// P-C2: a user who may only look at the settings is refused every change
/// the Settings and Security checks pages offer (the page hides them too).
#[tokio::test]
async fn settings_viewers_are_refused_the_settings_actions() {
    let (app, mut rx) = test_app();
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let admin = elevated_admin(&app).await;
    let r = admin.post("/api/groups", json!({ "name": "Settings readers", "perms": ["settings.view"] })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let g = r.json["id"].as_i64().unwrap();
    user_in(&app, &admin, "reader", &[g]).await;
    let h = web(&app, "reader", "user-password-1").await;
    assert_eq!(h.post("/api/elevate", json!({ "password": "user-password-1" })).await.status, S::OK);
    for (path, body) in [
        ("/api/wifi/scan", json!({})),
        ("/api/wifi/connect", json!({ "ssid": "Home" })),
        ("/api/wifi/forget", json!({ "ssid": "Home" })),
        ("/api/hotspot", json!({ "ssid": "Spot" })),
        ("/api/hotspot/start", json!({})),
        ("/api/settings", json!({ "audio_enabled": false })),
        ("/api/kvm", json!({ "jiggle_secs": 0 })),
        ("/api/kvm/test", json!({})),
        ("/api/kvm/speed", json!({ "baud": 9600 })),
        ("/api/kvm/firmware", json!({ "action": "check" })),
        ("/api/kvm/release", json!({})),
        ("/api/jobs/lynis_scan", json!({ "every": "weekly" })),
    ] {
        assert_eq!(h.post(path, body).await.status, S::FORBIDDEN, "{path}");
    }
    assert_eq!(h.get("/api/settings").await.status, S::OK, "reading stays allowed");
}

/// P-C2: someone who may only see the users can't sign another user out;
/// the session list says whose each sign-in is and who is asking.
#[tokio::test]
async fn user_viewers_cannot_sign_others_out() {
    let (app, _rx) = test_app();
    let admin = elevated_admin(&app).await;
    let r = admin.post("/api/groups", json!({ "name": "User readers", "perms": ["users.view", "settings.view"] })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let g = r.json["id"].as_i64().unwrap();
    let me = user_in(&app, &admin, "uview", &[g]).await;
    let other = user_in(&app, &admin, "victim", &[crate::perm::OPERATOR.id]).await;
    let _victim = web(&app, "victim", "user-password-1").await;
    let h = web(&app, "uview", "user-password-1").await;
    let list = h.get("/api/sessions").await;
    assert_eq!(list.status, S::OK);
    assert_eq!(list.json["me"], me, "the page compares rows with this");
    let rows = list.json["web"].as_array().unwrap();
    let theirs = rows.iter().find(|x| x["user_id"] == other).expect("the other user's sign-in is listed");
    let id = theirs["id"].as_str().unwrap();
    assert_eq!(h.post("/api/sessions/revoke", json!({ "id": id })).await.status, S::FORBIDDEN);
    let mine = rows.iter().find(|x| x["user_id"] == me && x["current"] == false);
    assert!(mine.is_none(), "only this browser is signed in as uview");
    assert_eq!(admin.post("/api/sessions/revoke", json!({ "id": id })).await.status, S::OK, "an admin may");
}

/// GB5 (P-B1): for every built-in group that sees the System tab, every read
/// in pure.js `SYSTEM_LOADS` answers 200 exactly when the group has its
/// permission, and none asks for the authenticator code unless the table
/// marks it `lazy` (loaded only once unlocked); those answer once elevated.
#[tokio::test]
async fn the_system_page_reads_are_allowed_exactly_by_their_permission() {
    use crate::netctl::NetdResponse;
    let n = FakeNetd::start("sys-loads", |r| match r["cmd"].as_str() {
        Some("usb_list") => NetdResponse::ok(json!({ "volumes": [] })),
        Some("backup_list") => NetdResponse::ok(json!({ "dir": r["dir"], "backups": [], "recovery_set": false })),
        Some("linux_users") => NetdResponse::ok(json!({ "users": [], "sshd": {} })),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("sys-loads", &n);
    let admin = elevated_admin(&app).await;
    let loads = portal_table()["loads"].as_array().unwrap().clone();
    let tab: Vec<String> = ["system.manage", "ssh.manage", "logs.view"].map(String::from).to_vec();
    let pure = super::js::pure_js();
    assert!(pure.contains(r#"system: ["system.manage", "ssh.manage", "logs.view"]"#), "TAB_PERMS.system changed: update this test");
    let mut checked = 0;
    for g in crate::perm::BUILTINS {
        let has = crate::perm::builtin_perms(g.id);
        if !has.iter().any(|p| tab.contains(&p.key().to_string())) {
            continue;
        }
        let name = format!("sys{}", g.id);
        user_in(&app, &admin, &name, &[g.id]).await;
        let mut h = Http::new(&app);
        if h.login_web(&name, "user-password-1", None).await.status != S::OK {
            continue;
        }
        let may = |perm: &str| perm.split('|').any(|p| crate::perm::Perm::parse(p).is_some_and(|p| has.contains(&p)));
        for elevated in [false, true] {
            if elevated {
                assert_eq!(h.post("/api/elevate", json!({ "password": "user-password-1" })).await.status, S::OK);
            }
            for l in &loads {
                let (get, perm, lazy) = (l["get"].as_str().unwrap(), l["perm"].as_str().unwrap(), l["lazy"] == true);
                let r = h.get(get).await;
                let what = format!("{} {get} ({perm}{}) elevated {elevated}", g.name, if lazy { ", lazy" } else { "" });
                if !may(perm) {
                    assert_eq!(r.status, S::FORBIDDEN, "{what}: {}", r.json);
                    assert_ne!(r.json["code"], "elevation_required", "{what}");
                } else if lazy && !elevated {
                    assert_eq!(r.json["code"], "elevation_required", "{what}: {}", r.json);
                } else {
                    assert_eq!(r.status, S::OK, "{what}: {}", r.json);
                }
                checked += 1;
            }
        }
    }
    assert!(checked >= loads.len() * 8, "only {checked}");
    let _ = std::fs::remove_dir_all(dir);
}

/// An account without `settings.view` still reaches its own account: the
/// authenticator setup and the list with its own sign-ins.
#[tokio::test]
async fn an_operator_and_a_user_manager_reach_their_own_account() {
    let (app, _rx) = test_app();
    let admin = elevated_admin(&app).await;
    for (name, group) in [("own-op", crate::perm::OPERATOR.id), ("own-um", 6)] {
        assert!(!crate::perm::builtin_perms(group).contains(&crate::perm::Perm::SettingsView), "{name}: a case without settings.view");
        let id = user_in(&app, &admin, name, &[group]).await;
        let h = web(&app, name, "user-password-1").await;
        assert_eq!(h.get("/api/session").await.json["totp_enabled"], false);
        assert_eq!(h.get("/api/settings").await.status, S::FORBIDDEN, "{name}: the page does not ask for it");
        let list = h.get("/api/sessions").await;
        assert_eq!(list.status, S::OK, "{name}: {}", list.json);
        let web_rows = list.json["web"].as_array().unwrap();
        assert!(web_rows.iter().any(|x| x["user_id"] == id && x["current"] == true), "{name}: {}", list.json);
        // Only users.view shows the sign-ins of others.
        let others = crate::perm::builtin_perms(group).contains(&crate::perm::Perm::UsersView);
        assert_eq!(web_rows.iter().any(|x| x["user_id"] != id), others, "{name}: {}", list.json);
        assert_eq!(h.post("/api/elevate", json!({ "password": "user-password-1" })).await.status, S::OK);
        let r = h.post("/api/me/totp/setup", json!({})).await;
        assert_eq!(r.status, S::OK, "{name}: {}", r.json);
    }
}

/// An Operator reads the power state and may not change the wiring.
#[tokio::test]
async fn an_operator_reads_the_power_state() {
    let (app, _rx) = test_app();
    let admin = elevated_admin(&app).await;
    user_in(&app, &admin, "pw-op", &[crate::perm::OPERATOR.id]).await;
    let h = web(&app, "pw-op", "user-password-1").await;
    let r = h.get("/api/power").await;
    assert_eq!((r.status, &r.json["can_edit"]), (S::OK, &json!(false)), "{}", r.json);
    assert!(r.json["actions"].is_array(), "{}", r.json);
    assert_eq!(h.post("/api/power", json!({})).await.status, S::FORBIDDEN);
}

/// D186: an older box's Remote Desktop and VNC settings and permissions go at the
/// first start. Nobody gains a right, and the group for the apps keeps its members.
#[test]
fn what_remote_desktop_and_vnc_stored_is_removed() {
    let dir = crate::testtmp::dir("no-rdp");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let conn = rusqlite::Connection::open(dir.join("old.db")).unwrap();
    let db = crate::db::Db::init(conn, None).unwrap();
    let user = db.create_user("remote", "x", "viewer", "").unwrap();
    drop(db);
    let c = rusqlite::Connection::open(dir.join("old.db")).unwrap();
    c.execute_batch(&format!(
        "INSERT INTO settings(key, value) VALUES ('rdp.enabled','1'), ('rdp.port','3389'), ('vnc.enabled','1'), ('vnc.port','5900');
         DELETE FROM user_groups WHERE user_id={user}; INSERT INTO user_groups(user_id, group_id) VALUES ({user}, 8);
         INSERT INTO perm_groups(id, name, description, perms, created) VALUES (100, 'Desk', '', 'rdp.connect,vnc.connect,logs.view', 0);
         UPDATE perm_groups SET name='Remote desktop user' WHERE id=8;
         INSERT INTO perm_groups(id, name, description, perms, created) VALUES (101, 'app operator', '', 'logs.view', 0);
         INSERT INTO user_perms(user_id, perm) VALUES ({user}, 'rdp.connect'), ({user}, 'vnc.connect');"
    ))
    .unwrap();
    let db = crate::db::Db::init(c, None).unwrap();
    for k in ["rdp.enabled", "rdp.port", "vnc.enabled", "vnc.port"] {
        assert_eq!(db.setting(k).unwrap(), None, "{k}");
    }
    assert_eq!(crate::perm::to_list(&db.user_perms(user).unwrap()), "stream.view,kvm.control");
    let left: (String, i64) = db
        .c()
        .query_row("SELECT (SELECT perms FROM perm_groups WHERE id=100), (SELECT COUNT(*) FROM user_perms)", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(left, ("logs.view".to_string(), 0));
    // A group of the owner had the name that group 8 has now: both stay.
    let name = |id: i64| db.c().query_row("SELECT name FROM perm_groups WHERE id=?1", [id], |r| r.get::<_, String>(0)).unwrap();
    assert_eq!((name(8).as_str(), name(101).as_str()), ("App operator", "app operator (101)"));
    let _ = std::fs::remove_dir_all(dir);
}

/// Attempts against an account with more permissions, and against the last user manager,
/// are in the trail with the name of the account, once in a while and not for each click.
#[tokio::test]
async fn refused_changes_to_other_accounts_are_in_the_trail() {
    let (app, _rx) = test_app();
    let admin = elevated_admin(&app).await;
    let r = admin.post("/api/groups", json!({ "name": "Helpdesk", "perms": ["users.view", "users.manage"] })).await;
    user_in(&app, &admin, "helper", &[r.json["id"].as_i64().unwrap()]).await;
    let h = web(&app, "helper", "user-password-1").await;
    assert_eq!(h.post("/api/elevate", json!({ "password": "user-password-1" })).await.status, S::OK);
    let boss = app.db.user_by_name("admin").unwrap().unwrap().id;
    let refused = |action: &str| -> Vec<(String, String)> {
        let all = app.db.audit_list(0, None, action).unwrap();
        all.into_iter().filter(|e| e.action == action && e.result.starts_with("refused: ")).map(|e| (e.actor, e.target)).collect()
    };
    let one = [("helper".to_string(), "admin".to_string())];
    for _ in 0..3 {
        assert_eq!(h.req("DELETE", &format!("/api/users/{boss}"), None).await.status, S::FORBIDDEN);
        for (body, action) in [
            (json!({ "disabled": true }), "user.disable"),
            (json!({ "groups": [crate::perm::VIEWER.id] }), "user.access"),
            (json!({ "role": "viewer" }), "user.role"),
            (json!({ "reset_password": true }), "user.password_reset"),
        ] {
            assert_eq!(h.post(&format!("/api/users/{boss}"), body).await.status, S::FORBIDDEN);
            assert_eq!(refused(action), one, "{action}");
        }
        assert_eq!(refused("user.delete"), one);
    }
    // Attempts to get more rights, for the own account and with a group.
    let me = app.db.user_by_name("helper").unwrap().unwrap().id;
    let team = admin.post("/api/groups", json!({ "name": "Team", "perms": ["system.manage"] })).await.json["id"].as_i64().unwrap();
    let full = admin.post("/api/groups", json!({ "name": "Full", "perms": ["users.view"] })).await.json["id"].as_i64().unwrap();
    user_in(&app, &admin, "member", &[full]).await;
    let by_helper = |action: &str, target: &str| {
        let all = app.db.audit_list(0, None, action).unwrap();
        let mine = |e: &&crate::db::AuditRow| e.action == action && e.actor == "helper" && e.target == target;
        all.iter().filter(mine).filter(|e| e.result.starts_with("refused: ")).count()
    };
    for _ in 0..3 {
        for (method, path, body, status, action, target) in [
            ("POST", format!("/api/users/{me}"), json!({ "role": "admin" }), S::FORBIDDEN, "user.role", "helper"),
            // One entry for a harmless mistake does not hide an attempt to get more rights.
            ("POST", format!("/api/users/{me}"), json!({ "groups": [crate::perm::VIEWER.id] }), S::BAD_REQUEST, "user.access", "helper"),
            (
                "POST",
                format!("/api/users/{me}"),
                json!({ "groups": [crate::perm::ADMINISTRATOR.id] }),
                S::FORBIDDEN,
                "user.access",
                "helper",
            ),
            ("POST", format!("/api/users/{me}"), json!({ "disabled": true }), S::BAD_REQUEST, "user.disable", "helper"),
            ("DELETE", format!("/api/users/{me}"), json!({}), S::BAD_REQUEST, "user.delete", "helper"),
            ("POST", format!("/api/groups/{team}"), json!({ "name": "Mine", "perms": [] }), S::FORBIDDEN, "group.update", "Team"),
            ("DELETE", format!("/api/groups/{team}"), json!({}), S::FORBIDDEN, "group.delete", "Team"),
            ("DELETE", format!("/api/groups/{full}"), json!({}), S::BAD_REQUEST, "group.delete", "Full"),
        ] {
            let r = h.req(method, &path, Some(body)).await;
            assert_eq!(r.status, status, "{action}: {}", r.json);
            assert!(by_helper(action, target) >= 1, "{action} {target}");
        }
    }
    // Once for each action, target and kind of refusal, not for each click.
    for (action, target, n) in [
        ("user.role", "helper", 1),
        ("user.access", "helper", 2),
        ("user.disable", "helper", 1),
        ("user.delete", "helper", 1),
        ("group.update", "Team", 1),
        ("group.delete", "Team", 1),
        ("group.delete", "Full", 1),
    ] {
        assert_eq!(by_helper(action, target), n, "{action} {target}");
    }
    // A new name each time makes no new entry each time.
    for i in 0..3 {
        let r = h.post("/api/groups", json!({ "name": format!("G{i}"), "perms": ["system.manage"] })).await;
        assert_eq!(r.status, S::FORBIDDEN);
        let r = h.post("/api/users", json!({ "username": format!("extra{i}"), "role": "admin" })).await;
        assert_eq!(r.status, S::FORBIDDEN);
    }
    assert_eq!(refused("group.create"), [("helper".to_string(), "G0".to_string())]);
    assert_eq!(refused("user.create"), [("helper".to_string(), "extra0".to_string())]);
    // The last one who can manage users.
    let helper = app.db.user_by_name("helper").unwrap().unwrap().id;
    app.db.set_user_access(helper, &[crate::perm::VIEWER.id], &Default::default()).unwrap();
    assert_eq!(admin.post(&format!("/api/users/{boss}"), json!({ "groups": [crate::perm::VIEWER.id] })).await.status, S::BAD_REQUEST);
    assert!(refused("user.access").contains(&("admin".into(), "admin".into())));
}

/// The same for the ways to sign in as another account, or to end its sign-ins and streams.
#[tokio::test]
async fn refused_sign_ins_and_sign_outs_of_other_accounts_are_in_the_trail() {
    let (app, _rx) = test_app();
    let admin = elevated_admin(&app).await;
    let r = admin.post("/api/groups", json!({ "name": "Desk", "perms": ["users.view", "users.manage", "devices.manage"] })).await;
    user_in(&app, &admin, "helper", &[r.json["id"].as_i64().unwrap()]).await;
    let mut phone = Http::new(&app);
    assert_eq!(phone.login_device("admin", ADMIN_PW.as_str(), "phone").await.status, S::OK);
    let h = web(&app, "helper", "user-password-1").await;
    assert_eq!(h.post("/api/elevate", json!({ "password": "user-password-1" })).await.status, S::OK);
    let boss = app.db.user_by_name("admin").unwrap().unwrap().id;
    let device = app.db.list_devices().unwrap().into_iter().find(|d| d.username == "admin").unwrap().id;
    let web_row = app.sessions.list_web(None).into_iter().find(|w| w.user_id == boss).unwrap().id;
    let viewer = app.hub.register("admin".into(), Some(device), "phone".into(), "linux".into(), "10.0.0.9".into());
    let device_name = "phone of admin";
    for _ in 0..3 {
        for (method, path, body, action, target) in [
            ("POST", format!("/api/users/{boss}/pairing"), json!({}), "pairing.create", "admin"),
            ("POST", "/api/sessions/revoke".into(), json!({ "id": web_row }), "session.revoke", "admin"),
            ("POST", format!("/api/devices/{device}/revoke"), json!({}), "device.revoke", device_name),
            ("POST", format!("/api/devices/{device}/rename"), json!({ "name": "x" }), "device.rename", device_name),
            ("DELETE", format!("/api/devices/{device}"), json!({}), "device.delete", device_name),
            ("POST", format!("/api/viewers/{}/kick", viewer.id), json!({}), "viewer.kick", "admin"),
        ] {
            let r = h.req(method, &path, Some(body)).await;
            assert_eq!(r.status, S::FORBIDDEN, "{action}: {}", r.json);
            let all = app.db.audit_list(0, None, action).unwrap();
            let rows: Vec<_> = all.iter().filter(|e| e.action == action).collect();
            assert_eq!(rows.len(), 1, "{action}: {rows:?}");
            assert_eq!((rows[0].actor.as_str(), rows[0].target.as_str()), ("helper", target));
            assert!(rows[0].result.starts_with("refused: "), "{}", rows[0].result);
        }
    }
}
