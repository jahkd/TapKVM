//! REST API behaviour through the real router (docs/PROTOCOL.md §4, SECURITY.md).

use super::*;
use axum::http::StatusCode as S;
use serde_json::json;

async fn admin(app: &Arc<App>) -> Http {
    let mut h = Http::new(app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    h
}

pub(super) async fn elevate_pw(h: &Http) {
    let r = h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
}

/// Elevate a non-admin web session with its own password.
pub(super) async fn elevate_pw_as(h: &Http, pw: &str) {
    let r = h.post("/api/elevate", json!({ "password": pw })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
}

#[tokio::test]
async fn info_is_public_and_status_needs_admin() {
    let (app, _rx) = test_app();
    let anon = Http::new(&app);
    let r = anon.get("/api/info").await;
    assert_eq!(r.status, S::OK);
    assert_eq!(r.json["protocol"], 1);
    assert!(r.json.get("version").is_none(), "no software version before sign-in");
    assert_eq!(anon.get("/api/status").await.status, S::UNAUTHORIZED);
    let a = admin(&app).await;
    let s = a.get("/api/status").await;
    assert_eq!(s.status, S::OK);
    assert_eq!(s.json["me"]["user"], "admin");
}

#[tokio::test]
async fn login_errors_and_rate_limit() {
    let (app, _rx) = test_app();
    let mut h = Http::from_ip(&app, "10.9.9.9");
    assert_eq!(h.login_web("admin", "wrong-password", None).await.status, S::UNAUTHORIZED);
    assert_eq!(h.login_web("nobody", "whatever-pass", None).await.status, S::UNAUTHORIZED);
    // 10 failures per username within 10 minutes -> 429 even with the right password.
    for _ in 0..10 {
        h.login_web("admin", "wrong-password", None).await;
    }
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::TOO_MANY_REQUESTS);
    // Failed logins are audited.
    let rows = app.db.audit_list(0, None, "").unwrap();
    assert!(rows.iter().any(|r| r.action == "login" && r.result.starts_with("failed")));
}

#[tokio::test]
async fn csrf_is_required_for_cookie_sessions() {
    let (app, _rx) = test_app();
    let mut a = admin(&app).await;
    let good_csrf = a.csrf.take();
    assert_eq!(a.post("/api/clients", json!({ "name": "tv" })).await.status, S::FORBIDDEN, "no CSRF header");
    a.csrf = Some("wrong".into());
    assert_eq!(a.post("/api/clients", json!({ "name": "tv" })).await.status, S::FORBIDDEN, "wrong CSRF");
    a.csrf = good_csrf;
    assert_eq!(a.post("/api/clients", json!({ "name": "tv" })).await.status, S::OK);
    // GET needs no CSRF.
    a.csrf = None;
    assert_eq!(a.get("/api/users").await.status, S::OK);
}

#[tokio::test]
async fn viewers_use_apps_not_the_web_gui() {
    let (app, _rx) = test_app();
    let mut v = Http::new(&app);
    assert_eq!(v.login_web("viewer", VIEWER_PW.as_str(), None).await.status, S::FORBIDDEN);
    assert_eq!(v.login_device("viewer", VIEWER_PW.as_str(), "tv").await.status, S::OK);
    assert_eq!(v.get("/api/session").await.status, S::OK);
    for p in ["/api/users", "/api/status", "/api/devices", "/api/events", "/api/audit"] {
        assert_eq!(v.get(p).await.status, S::FORBIDDEN, "{p}");
    }
    assert_eq!(v.post("/api/session/stream-token", json!({})).await.status, S::FORBIDDEN);
    assert_eq!(v.post("/api/elevate", json!({ "password": VIEWER_PW.as_str() })).await.status, S::FORBIDDEN);
}

#[tokio::test]
async fn elevation_gates_serious_actions_and_can_be_dropped() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let r = a.post("/api/users", json!({ "username": "boss", "role": "admin" })).await;
    assert_eq!((r.status, r.json["code"].as_str()), (S::FORBIDDEN, Some("elevation_required")));
    assert_eq!(a.post("/api/elevate", json!({ "password": "nope-nope" })).await.status, S::UNAUTHORIZED);
    elevate_pw(&a).await;
    assert!(a.get("/api/session").await.json["elevated_secs"].as_u64().unwrap() > 1100);
    assert_eq!(a.post("/api/users", json!({ "username": "boss", "role": "admin" })).await.status, S::OK);
    assert_eq!(a.post("/api/elevate/drop", json!({})).await.status, S::OK);
    let r = a.post("/api/users", json!({ "username": "boss2", "role": "admin" })).await;
    assert_eq!(r.json["code"], "elevation_required", "dropped elevation");
    // Creating a *viewer* never needs elevation.
    assert_eq!(a.post("/api/users", json!({ "username": "tv2", "role": "viewer" })).await.status, S::OK);
}

#[tokio::test]
async fn root_level_endpoints_need_elevation_then_netd() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let calls = [
        ("/api/ssh/keys", json!({ "user": "root", "key": "x" })),
        ("/api/files/mkdir", json!({ "path": "/tmp/x" })),
        ("/api/linux-users", json!({ "name": "bob" })),
        ("/api/system/reboot", json!({})),
        ("/api/ssh/settings", json!({ "password_auth": true })),
    ];
    for (p, b) in &calls {
        assert_eq!(a.post(p, b.clone()).await.json["code"], "elevation_required", "{p}");
    }
    elevate_pw(&a).await;
    // Elevated, but netd isn't running in tests -> 503 (not 500, not success).
    for (p, b) in &calls {
        assert_eq!(a.post(p, b.clone()).await.status, S::SERVICE_UNAVAILABLE, "{p}");
    }
    assert_eq!(a.get("/api/files/download?path=/etc/hostname").await.status, S::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn totp_enrol_login_replay_and_disable() {
    let (app, _rx) = test_app();
    let mut a = admin(&app).await;
    elevate_pw(&a).await; // enrolling an authenticator needs elevation (security review A3)
    let setup = a.post("/api/me/totp/setup", json!({})).await;
    let secret = setup.json["secret"].as_str().unwrap().to_string();
    assert!(setup.json["uri"].as_str().unwrap().starts_with("otpauth://totp/"));
    assert!(setup.json["qr_svg"].as_str().unwrap().contains("<svg"));
    assert_eq!(a.post("/api/me/totp/enable", json!({ "code": "000000" })).await.status, S::UNAUTHORIZED);
    let now = unix_now();
    let code = crate::totp::code_at(&secret, now).unwrap();
    assert_eq!(a.post("/api/me/totp/enable", json!({ "code": code })).await.status, S::OK);
    assert_eq!(a.post("/api/me/totp/setup", json!({})).await.status, S::BAD_REQUEST, "already enabled");

    let mut b = Http::from_ip(&app, "10.1.2.4");
    let r = b.login_web("admin", ADMIN_PW.as_str(), None).await;
    assert_eq!(r.json["code"], "totp_required");
    let r = b.login_web("admin", ADMIN_PW.as_str(), Some(&code)).await;
    assert_eq!(r.json["code"], "totp_invalid", "same code twice = replay");
    let next = crate::totp::code_at(&secret, now + 30).unwrap();
    assert_eq!(b.login_web("admin", ADMIN_PW.as_str(), Some(&next)).await.status, S::OK);
    // Elevation now wants a code, not the password.
    assert_eq!(b.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::UNAUTHORIZED);
    // Turning TOTP off needs elevation first.
    assert_eq!(b.post("/api/me/totp/disable", json!({ "code": next })).await.json["code"], "elevation_required");
    // CLI reset (lost authenticator) turns it off.
    crate::control::execute(&app.db, Some(&app), crate::control::Ctl::TotpReset { name: "admin".into() }).await.unwrap();
    a.cookie = None;
    assert_eq!(a.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
}

/// D135: with `auth.require_totp`, an administrator without an authenticator
/// can sign in and set one up, but makes no serious change until then, and
/// can't turn it off afterwards.
#[tokio::test]
async fn required_authenticator_blocks_serious_changes_until_set_up() {
    let (app, _rx) = test_app();
    let mut a = admin(&app).await;
    elevate_pw(&a).await;
    assert_eq!(a.post("/api/sign-in-rules", json!({ "require_totp": true })).await.status, S::OK);
    // Already elevated before the rule: serious actions stop at once.
    let r = a.post("/api/users", json!({ "username": "late", "role": "admin" })).await;
    assert_eq!((r.status, r.json["code"].as_str()), (S::FORBIDDEN, Some("totp_enrol_required")));
    // A new elevation by password unlocks setting up the authenticator only.
    let r = a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await;
    assert_eq!((r.status, r.json["totp_enrol_required"].as_bool()), (S::OK, Some(true)));
    assert_eq!(a.post("/api/users", json!({ "username": "late", "role": "admin" })).await.json["code"], "totp_enrol_required");
    let secret = a.post("/api/me/totp/setup", json!({})).await.json["secret"].as_str().unwrap().to_string();
    let now = unix_now();
    let code = crate::totp::code_at(&secret, now).unwrap();
    assert_eq!(a.post("/api/me/totp/enable", json!({ "code": code })).await.status, S::OK);
    // With the authenticator set up, the same elevated session may work.
    assert_eq!(a.post("/api/users", json!({ "username": "late", "role": "admin" })).await.status, S::OK);
    // It can't be turned off while the rule is on.
    let r = a.post("/api/me/totp/disable", json!({ "code": code })).await;
    assert_eq!(r.status, S::FORBIDDEN);
    // A new sign-in needs the code.
    a.cookie = None;
    assert_eq!(a.login_web("admin", ADMIN_PW.as_str(), None).await.json["code"], "totp_required");
    let rows = app.db.audit_list(0, None, "").unwrap();
    assert!(rows.iter().any(|r| r.action == "totp.disable" && r.result.contains("required")));
    assert!(rows.iter().any(|r| r.action == "elevate" && r.target.contains("only for setting one up")));
}

/// D137: the rule holds on every way in, not just the admin page. An admin
/// without an authenticator gets no app token (sign-in or pairing); a
/// watch-only account is unaffected; once set up, the app sign-in works.
#[tokio::test]
async fn required_authenticator_holds_for_app_sign_in_and_pairing() {
    let (app, _rx) = test_app();
    app.db.set_setting("auth.require_totp", "1").unwrap();
    let mut d = Http::new(&app);
    let r = d.login_device("admin", ADMIN_PW.as_str(), "laptop").await;
    assert_eq!((r.status, r.json["code"].as_str()), (S::FORBIDDEN, Some("totp_enrol_required")), "{:?}", r.json);
    assert!(d.bearer.is_none());
    // A pairing code made for the admin (root console) gives no token either, and is used up.
    let admin_id = app.db.user_by_name("admin").unwrap().unwrap().id;
    let code = app.sessions.create_pairing(admin_id, std::time::Duration::from_secs(600));
    let dev = json!({ "name": "box", "platform": "android" });
    let r = d.post("/api/pair", json!({ "code": code, "device": dev })).await;
    assert_eq!((r.status, r.json["code"].as_str()), (S::FORBIDDEN, Some("totp_enrol_required")));
    assert!(app.db.list_devices().unwrap().iter().all(|d| d.user_id != admin_id), "no device row for a refused pairing");
    // Watch-only accounts hold no serious permission: the rule doesn't apply.
    assert_eq!(Http::new(&app).login_device("viewer", VIEWER_PW.as_str(), "tv").await.status, S::OK);
    let rows = app.db.audit_list(0, None, "").unwrap();
    for act in ["login.device", "pair"] {
        assert!(rows.iter().any(|r| r.action == act && r.result.contains("authenticator required")), "{act} not audited");
    }
    // With an authenticator, the same admin signs in with the code.
    let secret = crate::totp::generate_secret();
    app.db.set_totp(admin_id, Some(&secret), true).unwrap();
    let code = crate::totp::code_at(&secret, unix_now()).unwrap();
    let r = d
        .post(
            "/api/login",
            json!({ "username": "admin", "password": ADMIN_PW.as_str(), "totp": code, "device": { "name": "laptop", "platform": "linux" } }),
        )
        .await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
}

/// A burst of parallel wrong guesses can't get past the sign-in limits: each
/// waits for a password-check slot, and the limits are asked again once it
/// has one (before, all of them passed the check while the count was 0).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_wrong_guesses_stop_at_the_limit() {
    let (app, _rx) = test_app();
    let app = std::sync::Arc::new(app);
    let tasks: Vec<_> = (0..60)
        .map(|i| {
            let app = app.clone();
            tokio::spawn(async move { crate::api::check_password(&app, "admin", &format!("wrong-{i}"), "10.9.9.9").await })
        })
        .collect();
    let (mut checked, mut throttled) = (0, 0);
    for t in tasks {
        match t.await.unwrap() {
            Err(e) if e.status() == S::UNAUTHORIZED => checked += 1,
            Err(e) if e.status() == S::TOO_MANY_REQUESTS => throttled += 1,
            other => panic!("{:?}", other.map(|u| u.username).map_err(|e| e.status())),
        }
    }
    // The per-name limit is 10; two slots let at most one more through.
    assert!(checked <= 11, "{checked} guesses were checked");
    assert_eq!(checked + throttled, 60);
    // The right password is refused too now, from this address (and the name is locked).
    assert_eq!(
        crate::api::check_password(&app, "admin", ADMIN_PW.as_str(), "10.9.9.9").await.err().map(|e| e.status()),
        Some(S::TOO_MANY_REQUESTS)
    );
}

/// The same authenticator code sent many times at once is accepted once
/// (the used step is claimed atomically, not read and then written).
#[test]
fn one_code_sent_in_parallel_works_once() {
    let (app, _rx) = test_app();
    let uid = app.db.user_by_name("admin").unwrap().unwrap().id;
    let secret = crate::totp::generate_secret();
    app.db.set_totp(uid, Some(&secret), true).unwrap();
    let now = unix_now();
    let code = crate::totp::code_at(&secret, now).unwrap();
    let ok = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..16 {
            s.spawn(|| {
                if crate::api::check_totp_at(&app, uid, &code, "10.0.0.1", now).is_ok() {
                    ok.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            });
        }
    });
    assert_eq!(ok.into_inner(), 1);
    assert_eq!(app.db.totp(uid).unwrap().2, (now / 30) as i64, "the step is recorded as used");
    // The 15 refused copies count as wrong codes: the account's code limit (5) now holds.
    let next = crate::totp::code_at(&secret, now + 30).unwrap();
    let e = crate::api::check_totp_at(&app, uid, &next, "10.0.0.1", now + 30).unwrap_err();
    assert_eq!(e.status(), S::TOO_MANY_REQUESTS);
}

/// D135: length floor, common passwords and the user name, everywhere a password
/// is set. In the admin page a weak password is a question (D142 accepted risk).
#[tokio::test]
async fn password_rules_apply_to_new_and_changed_passwords() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    elevate_pw(&a).await;
    let r = a.post("/api/users", json!({ "username": "carol", "role": "viewer", "password": "password123" })).await;
    assert!(
        r.status == S::CONFLICT && r.json["risk"] == "password.weak" && r.json["error"].as_str().unwrap().contains("common"),
        "{:?}",
        r.json
    );
    let r = a.post("/api/users", json!({ "username": "carol", "role": "viewer", "password": "carol-is-me" })).await;
    assert!(r.status == S::CONFLICT && r.json["error"].as_str().unwrap().contains("user name"), "{:?}", r.json);
    assert_eq!(a.post("/api/sign-in-rules", json!({ "password_min_length": 12 })).await.status, S::OK);
    assert_eq!(a.post("/api/sign-in-rules", json!({ "password_min_length": 4 })).await.status, S::BAD_REQUEST);
    let r = a.post("/api/users", json!({ "username": "carol", "role": "viewer", "password": "s3cret-pw-1" })).await;
    assert!(r.json["error"].as_str().unwrap().contains("12–128"), "11 characters now too short");
    assert_eq!(a.post("/api/users", json!({ "username": "carol", "role": "viewer", "password": "s3cret-pw-12" })).await.status, S::OK);
    let r = a.post("/api/me/password", json!({ "old": ADMIN_PW.as_str(), "new": "short-pw" })).await;
    assert_eq!(r.status, S::BAD_REQUEST);
    assert!(app.db.audit_list(0, None, "").unwrap().iter().any(|r| r.action == "password.change" && r.result.starts_with("refused")));
    // The root command line follows the same rules.
    let e = crate::control::execute(
        &app.db,
        Some(&app),
        crate::control::Ctl::UserPasswd { name: "carol".into(), password: Some("Carol-2026-xyz".into()) },
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("user name"), "{e}");
}

#[tokio::test]
async fn last_admin_and_self_protection() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    elevate_pw(&a).await;
    let me = app.db.user_by_name("admin").unwrap().unwrap().id;
    assert_eq!(a.req("DELETE", &format!("/api/users/{me}"), None).await.status, S::BAD_REQUEST);
    assert_eq!(a.post(&format!("/api/users/{me}"), json!({ "role": "viewer" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post(&format!("/api/users/{me}"), json!({ "disabled": true })).await.status, S::BAD_REQUEST);
}

#[tokio::test]
async fn disabling_or_resetting_a_user_revokes_access() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let mut v = Http::new(&app);
    v.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    assert_eq!(v.get("/api/session").await.status, S::OK);
    let vid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    // Viewer password reset needs no elevation and returns the new password.
    let r = a.post(&format!("/api/users/{vid}"), json!({ "reset_password": true })).await;
    assert_eq!(r.status, S::OK);
    assert_eq!(r.json["password"].as_str().unwrap().len(), 14);
    assert_eq!(a.post(&format!("/api/users/{vid}"), json!({ "disabled": true })).await.status, S::OK);
    assert_eq!(v.get("/api/session").await.status, S::UNAUTHORIZED, "disabled user's device token stops working");
}

#[tokio::test]
async fn clients_pairing_and_device_revocation() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let r = a.post("/api/clients", json!({ "name": "Living room TV!", "pairing": true })).await;
    assert_eq!(r.status, S::OK);
    assert_eq!(r.json["username"], "Living-room-TV-", "name sanitised into a username");
    let code = r.json["pairing"]["code"].as_str().unwrap().to_string();
    assert!(r.json["pairing"]["uri"].as_str().unwrap().contains(&format!("code={code}")));
    let anon = Http::new(&app);
    let dev = json!({ "name": "box", "platform": "android" });
    let p = anon.post("/api/pair", json!({ "code": code, "device": dev })).await;
    assert_eq!(p.status, S::OK);
    assert_eq!(anon.post("/api/pair", json!({ "code": code, "device": dev })).await.status, S::UNAUTHORIZED, "single use");
    let mut d = Http::new(&app);
    d.bearer = p.json["token"].as_str().map(String::from);
    assert_eq!(d.get("/api/session").await.status, S::OK);
    let id = p.json["device_id"].as_i64().unwrap();
    assert_eq!(a.post(&format!("/api/devices/{id}/revoke"), json!({})).await.status, S::OK);
    assert_eq!(d.get("/api/session").await.status, S::UNAUTHORIZED, "revoked");
    // A new login on the same (revoked) device name creates a fresh device.
    let mut d2 = Http::new(&app);
    d2.login_device(r.json["username"].as_str().unwrap(), r.json["password"].as_str().unwrap(), "box").await;
    assert_eq!(d2.get("/api/session").await.status, S::OK);
}

#[tokio::test]
async fn logout_invalidates_the_session() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    assert_eq!(a.post("/api/logout", json!({})).await.status, S::OK);
    assert_eq!(a.get("/api/session").await.status, S::UNAUTHORIZED);
}

#[tokio::test]
async fn settings_are_validated_persisted_and_applied() {
    let (app, mut sup) = test_app();
    let a = admin(&app).await;
    assert_eq!(a.post("/api/settings", json!({ "pinned_level": 9 })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/settings", json!({ "budget_kbps": 10 })).await.status, S::BAD_REQUEST);
    let r = a.post("/api/settings", json!({ "quality_auto": false, "pinned_level": 2, "budget_kbps": 9000, "audio_enabled": false })).await;
    assert_eq!(r.status, S::OK);
    let s = a.get("/api/settings").await.json;
    assert_eq!((s["quality_auto"].as_bool(), s["pinned_level"].as_u64(), s["budget_kbps"].as_u64()), (Some(false), Some(2), Some(9000)));
    assert_eq!(s["audio_enabled"], false);
    assert!(matches!(sup.try_recv(), Ok(crate::app::SupervisorCmd::ApplyQuality)), "supervisor told to apply");
}

#[tokio::test]
async fn audit_trail_records_and_verifies() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    a.post("/api/clients", json!({ "name": "tv" })).await;
    let v = a.get("/api/audit/verify").await.json;
    assert_eq!(v["ok"], true);
    assert!(v["rows"].as_u64().unwrap() >= 2);
    let csv = a.get("/api/audit/download").await;
    let text = String::from_utf8(csv.body).unwrap();
    assert!(text.contains("VERIFIED") && text.contains("client.create"));
    // The full log download includes every level, oldest first.
    for (i, level) in ["info", "warn", "error"].iter().enumerate() {
        app.events.push(crate::events::Event {
            ts: 1_000 + i as i64,
            level: (*level).into(),
            source: "t".into(),
            message: format!("m{i}"),
        });
    }
    let log = String::from_utf8(a.get("/api/events/download").await.body).unwrap();
    let pos: Vec<_> = ["m0", "m1", "m2"].iter().map(|m| log.find(m).expect(m)).collect();
    assert!(pos[0] < pos[1] && pos[1] < pos[2], "oldest first: {log}");
}

#[tokio::test]
async fn stream_token_is_admin_only_and_short_lived() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let t = a.post("/api/session/stream-token", json!({})).await.json["token"].as_str().unwrap().to_string();
    let s = app.sessions.lookup(&t).unwrap();
    assert_eq!(s.kind, "stream");
    // A stream token can't be used as a REST bearer token.
    let mut h = Http::new(&app);
    h.bearer = Some(t);
    assert_eq!(h.get("/api/session").await.status, S::UNAUTHORIZED);
}

#[tokio::test]
async fn unknown_api_paths_are_json_404_and_gui_is_served() {
    let (app, _rx) = test_app();
    let h = Http::new(&app);
    let r = h.get("/api/does-not-exist").await;
    assert_eq!(r.status, S::NOT_FOUND);
    assert_eq!(r.json["error"], "not found");
    let r = h.get("/").await;
    assert_eq!(r.status, S::OK);
    assert!(String::from_utf8_lossy(&r.body).contains("<title>TapKVM</title>"));
    let r = h.get("/app.css").await;
    assert_eq!(r.status, S::OK);
    assert_eq!(h.get("/src/app.css").await.status, S::OK, "unknown asset falls back to the SPA");
    assert!(!String::from_utf8_lossy(&h.get("/src/app.css").await.body).contains("@import \"tailwindcss\""), "CSS source not embedded");
}

#[tokio::test]
async fn totp_recovery_codes_are_single_use_and_can_be_regenerated() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    elevate_pw(&a).await; // enrolling an authenticator needs elevation (security review A3)
    let secret = a.post("/api/me/totp/setup", json!({})).await.json["secret"].as_str().unwrap().to_string();
    let now = unix_now();
    let r = a.post("/api/me/totp/enable", json!({ "code": crate::totp::code_at(&secret, now).unwrap() })).await;
    assert_eq!(r.status, S::OK);
    let codes: Vec<String> = r.json["recovery_codes"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().into()).collect();
    assert_eq!(codes.len(), crate::auth::RECOVERY_CODES);
    // Only hashes are stored.
    assert!(app.db.audit_list(0, None, &codes[0]).unwrap().is_empty());

    // Lost phone: sign in with a recovery code (upper case, no dash also works).
    let mut b = Http::from_ip(&app, "10.1.2.5");
    let typed = codes[0].replace('-', "").to_uppercase();
    assert_eq!(b.login_web("admin", ADMIN_PW.as_str(), Some(&typed)).await.status, S::OK);
    assert_eq!(b.get("/api/session").await.json["recovery_codes_left"], 9);
    // Single use.
    let mut c = Http::from_ip(&app, "10.1.2.6");
    assert_eq!(c.login_web("admin", ADMIN_PW.as_str(), Some(&codes[0])).await.json["code"], "totp_invalid");
    assert!(app.db.audit_list(0, None, "").unwrap().iter().any(|r| r.action == "totp.recovery_code" && r.result == "ok"));

    // Elevate with another code, then turn TOTP off with a third.
    assert_eq!(b.post("/api/elevate", json!({ "code": codes[1] })).await.status, S::OK);
    // Regenerate: old codes die.
    let r = b.post("/api/me/totp/recovery-codes", json!({})).await;
    assert_eq!(r.status, S::OK);
    let fresh = r.json["recovery_codes"][0].as_str().unwrap().to_string();
    assert_eq!(b.post("/api/me/totp/disable", json!({ "code": codes[2] })).await.status, S::UNAUTHORIZED, "old set revoked");
    assert_eq!(b.post("/api/me/totp/disable", json!({ "code": fresh })).await.status, S::OK);
    let me = app.db.user_by_name("admin").unwrap().unwrap().id;
    assert_eq!(app.db.recovery_codes_left(me).unwrap(), 0, "codes removed with TOTP");
}

#[tokio::test]
async fn sessions_view_lists_and_signs_out() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let mut a2 = Http::from_ip(&app, "10.7.7.7");
    a2.login_web("admin", ADMIN_PW.as_str(), None).await;
    let mut v = Http::new(&app);
    v.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    app.db.create_user("boss", &crate::auth::hash_password(ADMIN_PW.as_str()).unwrap(), "admin", "").unwrap();
    let mut boss = Http::from_ip(&app, "10.8.8.8");
    boss.login_web("boss", ADMIN_PW.as_str(), None).await;

    let r = a.get("/api/sessions").await;
    assert_eq!(r.status, S::OK);
    let web = r.json["web"].as_array().unwrap();
    assert_eq!(web.len(), 3);
    assert_eq!(web.iter().filter(|s| s["current"] == true).count(), 1);
    assert!(web.iter().any(|s| s["ip"] == "10.7.7.7"));
    let apps = r.json["apps"].as_array().unwrap();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0]["device"], "tv");
    assert_eq!(v.get("/api/sessions").await.status, S::FORBIDDEN, "viewers can't list sessions");

    // Signing out another admin's session needs elevation; own sessions don't.
    let boss_id = web.iter().find(|s| s["username"] == "boss").unwrap()["id"].as_str().unwrap().to_string();
    assert_eq!(a.post("/api/sessions/revoke", json!({ "id": boss_id })).await.json["code"], "elevation_required");
    elevate_pw(&a).await;
    assert_eq!(a.post("/api/sessions/revoke", json!({ "id": boss_id })).await.status, S::OK);
    let trail = || app.db.audit_list(0, None, "session.revoke").unwrap()[0].target.clone();
    assert_eq!(trail(), format!("admin page of boss from 10.8.8.8 #{boss_id}"));
    assert_eq!(boss.get("/api/session").await.status, S::UNAUTHORIZED);
    // App token: sign the TV out (device itself is not revoked).
    let app_id = apps[0]["id"].as_str().unwrap().to_string();
    assert_eq!(a.post("/api/sessions/revoke", json!({ "id": app_id })).await.status, S::OK);
    assert_eq!(trail(), format!("app tv (linux) of viewer #{app_id}"));
    assert_eq!(v.get("/api/session").await.status, S::UNAUTHORIZED);
    assert_eq!(a.post("/api/sessions/revoke", json!({ "id": "0000000000000000" })).await.status, S::NOT_FOUND);

    // Everywhere else.
    assert_eq!(a.post("/api/sessions/revoke-others", json!({})).await.json["revoked"], 1);
    assert_eq!(a2.get("/api/session").await.status, S::UNAUTHORIZED);
    assert_eq!(a.get("/api/session").await.status, S::OK);
}

#[tokio::test]
async fn alert_syslog_and_backup_settings() {
    let (app, _rx, _dir) = app_in_tmp("alerts-backup");
    let a = admin(&app).await;
    assert_eq!(a.get("/api/alerts").await.json["channels"].as_array().unwrap().len(), 0);
    let body = json!({ "webhook_url": "https://hooks.example/x", "smtp_url": "smtps://m:465", "smtp_password": "s3cret",
                       "email_to": "a@b.c", "syslog_target": "logs.lan", "risk_ack": crate::risk::FORWARD_CLEARTEXT });
    assert_eq!(a.post("/api/alerts", body.clone()).await.json["code"], "elevation_required");
    elevate_pw(&a).await;
    assert_eq!(a.post("/api/alerts", json!({ "webhook_url": "file:///etc/shadow" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/alerts", json!({ "syslog_target": "x:y" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/alerts", json!({ "bogus": "1" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/alerts", body).await.status, S::OK);
    let g = a.get("/api/alerts").await.json;
    assert_eq!(g["smtp_password_set"], true);
    assert!(!g.to_string().contains("s3cret"), "password never returned");
    assert_eq!(g["channels"], json!(["webhook", "email"]));
    assert_eq!(g["syslog_target"], "logs.lan");
    let audit = app.db.audit_list(0, None, "alerts.change").unwrap();
    assert!(!audit[0].target.contains("s3cret"), "{}", audit[0].target);

    // Backups: status + schedule validation; running needs netd (absent in tests).
    assert_eq!(a.get("/api/status").await.json["backup"]["schedule"], "off");
    assert_eq!(a.post("/api/backup/schedule", json!({ "schedule": "daily", "dir": "relative" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/backup/schedule", json!({ "schedule": "hourly", "dir": "/media/usb" })).await.status, S::BAD_REQUEST);
    // D97: only folders inside a storage location; this device's is created on demand.
    assert_eq!(
        a.post("/api/backup/schedule", json!({ "schedule": "weekly", "dir": "/etc/cron.d", "keep": 4 })).await.status,
        S::BAD_REQUEST
    );
    let inside = crate::storage_locations::internal_root(&app.cfg.server.data_dir).join("tapkvm/backups");
    let r = a.post("/api/backup/schedule", json!({ "schedule": "weekly", "dir": inside, "keep": 4 })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert!(inside.is_dir(), "the folder was created");
    assert_eq!((r.json["schedule"].as_str(), r.json["keep"].as_u64()), (Some("weekly"), Some(4)));
    assert_eq!(a.post("/api/backup/run", json!({})).await.status, S::BAD_REQUEST, "netd unavailable -> error");
    assert!(a.get("/api/status").await.json["backup"]["last_error"].is_string());
}

fn app_in_tmp(name: &str) -> (Arc<App>, tokio::sync::mpsc::Receiver<crate::app::SupervisorCmd>, std::path::PathBuf) {
    let dir = crate::testtmp::dir(&format!("api-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.server.data_dir = dir.clone();
    let (app, rx) = test_app_with(cfg);
    (app, rx, dir)
}

#[tokio::test]
async fn metrics_need_a_token_or_admin() {
    let (app, _rx) = test_app();
    let anon = Http::new(&app);
    assert_eq!(anon.get("/metrics").await.status, S::UNAUTHORIZED);
    let a = admin(&app).await;
    let r = a.get("/metrics").await;
    assert_eq!(r.status, S::OK);
    let text = String::from_utf8(r.body).unwrap();
    assert!(text.contains("# TYPE tapkvm_up gauge\ntapkvm_up 1\n"), "{text}");
    assert!(text.contains("tapkvm_input_state{state=\"starting\"} 1"));
    assert_eq!(a.post("/api/metrics/token", json!({})).await.json["code"], "elevation_required");
    elevate_pw(&a).await;
    let tok = a.post("/api/metrics/token", json!({})).await.json["token"].as_str().unwrap().to_string();
    let mut p = Http::new(&app);
    p.bearer = Some(tok.clone());
    assert_eq!(p.get("/metrics").await.status, S::OK, "scrape token works");
    assert_eq!(p.get("/api/status").await.status, S::UNAUTHORIZED, "but only for /metrics");
    assert_eq!(a.post("/api/metrics/token", json!({ "disable": true })).await.status, S::OK);
    assert_eq!(p.get("/metrics").await.status, S::UNAUTHORIZED);
}

#[tokio::test]
async fn custom_tls_certificate_upload_and_revert() {
    let (app, _rx, dir) = app_in_tmp("tls");
    crate::tls::ensure(&dir, "pi").unwrap();
    let a = admin(&app).await;
    let kp = rcgen::KeyPair::generate().unwrap();
    let c = rcgen::CertificateParams::new(vec!["pi.example".into()]).unwrap().self_signed(&kp).unwrap();
    let body = json!({ "cert_pem": c.pem(), "key_pem": kp.serialize_pem() });
    assert_eq!(a.post("/api/system/tls", body.clone()).await.json["code"], "elevation_required");
    elevate_pw(&a).await;
    // Nothing to go back to: the certificate that the apps trust stays.
    let own = std::fs::read(dir.join("cert.pem")).unwrap();
    assert_eq!(a.post("/api/system/tls/self-signed", json!({})).await.status, S::BAD_REQUEST);
    assert_eq!(std::fs::read(dir.join("cert.pem")).unwrap(), own);
    assert_eq!(a.post("/api/system/tls", json!({ "cert_pem": c.pem(), "key_pem": "nope" })).await.status, S::BAD_REQUEST);
    let r = a.post("/api/system/tls", body).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert_eq!(r.json["restarting"], false, "no netd in tests");
    assert_eq!(a.get("/api/status").await.json["server"]["custom_tls"], true);
    assert_eq!(a.post("/api/system/tls/self-signed", json!({})).await.status, S::OK);
    assert_eq!(a.get("/api/status").await.json["server"]["custom_tls"], false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn client_update_check_and_download() {
    let (app, _rx, dir) = app_in_tmp("upd");
    let d = dir.join("clients/linux-x86_64");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("tapkvm-client"), b"new client binary").unwrap();
    std::fs::write(d.join("VERSION"), "9.9.9\n").unwrap();
    let anon = Http::new(&app);
    assert_eq!(anon.get("/api/client/update?platform=linux-x86_64&version=0.1.0").await.status, S::UNAUTHORIZED);
    let mut v = Http::new(&app);
    v.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    let r = v.get("/api/client/update?platform=linux-x86_64&version=0.1.0").await;
    assert_eq!(r.json["available"], true, "{:?}", r.json);
    assert_eq!(r.json["version"], "9.9.9");
    assert_eq!(r.json["size"], 17);
    use sha2::Digest;
    assert_eq!(r.json["sha256"], hex::encode(sha2::Sha256::digest(b"new client binary")));
    assert_eq!(r.json["url"], "/api/client/download/linux-x86_64");
    let dl = v.get("/api/client/download/linux-x86_64").await;
    assert_eq!(dl.body, b"new client binary");
    assert_eq!(v.get("/api/client/update?platform=linux-x86_64&version=9.9.9").await.json["available"], false, "same version");
    assert_eq!(v.get("/api/client/update?platform=linux-x86_64&version=10.0.0-rc.1").await.json["available"], false, "newer pre-release");
    let r = v.get("/api/client/update?platform=windows-aarch64&version=0.1.0").await;
    assert_eq!(r.json["available"], false, "no build");
    // 1.0.15: a viewer older than the box makes the box fetch its own
    // version's viewer from the release (in the background; offered on the
    // viewer's next check). Not for a viewer as new as the box, nor for a
    // platform the release has no viewer for.
    assert_eq!(r.json["fetching"], true, "{:?}", r.json);
    let same = v.get(&format!("/api/client/update?platform=linux-aarch64&version={}", env!("CARGO_PKG_VERSION"))).await;
    assert_eq!(same.json["fetching"], serde_json::Value::Null, "{:?}", same.json);
    assert_eq!(v.get("/api/client/update?platform=linux-armv6&version=0.1.0").await.json["fetching"], serde_json::Value::Null);
    // GitHub turned off on the box (System → Maintenance → Update TapKVM):
    // nothing is fetched from it for viewers either.
    app.db.set_setting("update.github_repo", "off").unwrap();
    let off = v.get("/api/client/update?platform=windows-x86_64&version=0.1.0").await;
    assert_eq!(off.json["fetching"], serde_json::Value::Null, "{:?}", off.json);
    app.db.set_setting("update.github_repo", "").unwrap();
    assert_eq!(v.get("/api/client/update?platform=..%2F..%2Fetc&version=0.1.0").await.json["available"], false);
    assert_eq!(v.get("/api/client/download/..").await.status, S::NOT_FOUND);
    assert_eq!(v.get("/api/client/update?platform=linux-x86_64&version=banana").await.status, S::BAD_REQUEST);
    let a = admin(&app).await;
    assert_eq!(a.get("/api/client/builds").await.json["builds"][0]["platform"], "linux-x86_64");
    // macOS: Apple Silicon's own folder; a universal one (before D147) is not read.
    let m = dir.join("clients/macos-universal");
    std::fs::create_dir_all(&m).unwrap();
    std::fs::write(m.join("tapkvm-client"), b"mac").unwrap();
    assert_eq!(v.get("/api/client/update?platform=macos-aarch64&version=0.0.1").await.json["available"], false);
    assert_eq!(v.get("/api/client/update?platform=macos-universal&version=0.0.1").await.json["available"], false);
    let m = dir.join("clients/macos-aarch64");
    std::fs::create_dir_all(&m).unwrap();
    std::fs::write(m.join("tapkvm-client"), b"mac").unwrap();
    // D190: a build with no version is not offered. The version of the box says nothing about it.
    assert_eq!(v.get("/api/client/update?platform=macos-aarch64&version=0.0.1").await.json["available"], false);
    std::fs::write(m.join("VERSION"), "9.9.9\n").unwrap();
    assert_eq!(v.get("/api/client/update?platform=macos-aarch64&version=0.0.1").await.json["available"], true);
    let _ = std::fs::remove_dir_all(&dir);
}

/// D179: a client is offered the newest client release, whatever version the box has.
#[tokio::test]
async fn the_box_gets_the_newest_client_release_for_its_clients() {
    let (app, _rx, dir) = app_in_tmp("upd-newest");
    app.db.set_setting("update.github_repo", "o/tapkvm").unwrap();
    let own = env!("CARGO_PKG_VERSION");
    // A platform no other test asks for: the running fetches are kept for the process.
    let ask = |v: &str| format!("/api/client/update?platform=linux-armv7-compat&version={v}");
    let mut v = Http::new(&app);
    v.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    assert_eq!(v.get(&ask(own)).await.json["fetching"], serde_json::Value::Null, "nothing newer is known");
    crate::viewer_builds::remember(&app, "9.4.0", "client-v9.4.0");
    assert_eq!(crate::viewer_builds::newest_known(&app), "9.4.0");
    assert_eq!(v.get(&ask("9.4.0")).await.json["fetching"], serde_json::Value::Null, "it has the newest one");
    // The newest one is kept already: offered, not fetched again.
    let d = dir.join("clients/linux-armv7-compat");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("tapkvm-client"), b"new").unwrap();
    std::fs::write(d.join("VERSION"), "9.4.0\n").unwrap();
    let r = v.get(&ask(own)).await.json;
    assert_eq!((r["available"].as_bool(), r["version"].as_str(), r.get("fetching")), (Some(true), Some("9.4.0"), None), "{r}");
    std::fs::remove_dir_all(&d).unwrap();
    app.db.set_setting("update.github_repo", "off").unwrap();
    assert_eq!(v.get(&ask(own)).await.json["fetching"], serde_json::Value::Null, "GitHub is off");
    // Another repository: what the first one had says nothing about it.
    app.db.set_setting("update.github_repo", "o/fork").unwrap();
    assert_ne!(crate::viewer_builds::newest_known(&app), "9.4.0");
    assert_eq!(v.get(&ask(own)).await.json["fetching"], serde_json::Value::Null, "nothing newer is known there");
    app.db.set_setting("update.github_repo", "o/tapkvm").unwrap();
    // An older build is kept: the client gets it now, and the newest one is on its way.
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("tapkvm-client"), b"older").unwrap();
    std::fs::write(d.join("VERSION"), "9.3.0\n").unwrap();
    assert!(!crate::viewer_builds::is_fetching("linux-armv7-compat"));
    assert_eq!(v.get(&ask(own)).await.json["version"], "9.3.0");
    assert!(!crate::viewer_builds::is_fetching("linux-armv7-compat"), "the offered build must not change before its download");
    assert_eq!(v.get("/api/client/download/linux-armv7-compat").await.body, b"older"[..]);
    assert!(crate::viewer_builds::is_fetching("linux-armv7-compat"), "the newest one comes for the next check");
    std::fs::remove_dir_all(&d).unwrap();
    assert_eq!(v.get(&ask(own)).await.json["fetching"], true, "a client of the box's own version");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 1.0.15: viewer updates leave an audit trail: the version each viewer
/// reports (once per change), each download of a build, and each build the
/// box fetched from the release for its viewers.
#[tokio::test]
async fn viewer_updates_leave_an_audit_trail() {
    let (app, _rx, dir) = app_in_tmp("upd-audit");
    let d = dir.join("clients/linux-x86_64");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("tapkvm-client"), b"new client binary").unwrap();
    std::fs::write(d.join("VERSION"), "9.9.9\n").unwrap();
    let rows = |action: &str| -> Vec<(String, String, String)> {
        app.db
            .audit_list(0, None, action)
            .unwrap()
            .into_iter()
            .filter(|r| r.action == action)
            .map(|r| (r.actor, r.target, r.result))
            .collect()
    };
    let mut v = Http::new(&app);
    v.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    v.get("/api/client/update?platform=linux-x86_64&version=0.1.0").await;
    v.get("/api/client/update?platform=linux-x86_64&version=0.1.0").await;
    assert_eq!(rows("update.viewer_version"), [("viewer".into(), "linux-x86_64: 0.1.0".into(), "ok".into())], "once, not on every check");
    assert_eq!(v.get("/api/client/download/linux-x86_64").await.body, b"new client binary");
    assert_eq!(rows("update.viewer_download"), [("viewer".into(), "9.9.9 (linux-x86_64)".into(), "ok".into())]);
    v.get("/api/client/update?platform=linux-x86_64&version=9.9.9").await;
    assert_eq!(rows("update.viewer_version")[0], ("viewer".into(), "linux-x86_64: 9.9.9".into(), "updated from 0.1.0".into()));
    // The box's own fetch from the release, when it ends.
    crate::viewer_builds::finished(&app, "linux-aarch64", &Ok("1.0.15".into()));
    for ms in [30_001, 30_007] {
        crate::viewer_builds::finished(
            &app,
            "linux-x86_64",
            &Err(anyhow::anyhow!("curl: (28) Connection timed out after {ms} milliseconds")),
        );
    }
    assert_eq!(rows("update.viewer_fetch").iter().filter(|r| r.2.contains("timed out")).count(), 1, "one failure, one entry");
    crate::viewer_builds::finished(&app, "windows-x86_64", &Err(anyhow::anyhow!("signature does not match")));
    // The same failure an hour later is not written again.
    crate::viewer_builds::finished(&app, "windows-x86_64", &Err(anyhow::anyhow!("signature does not match")));
    assert_eq!(
        rows("update.viewer_fetch"),
        [
            ("system".into(), "windows-x86_64".into(), "failed: signature does not match".into()),
            ("system".into(), "linux-x86_64".into(), "failed: curl: (28) Connection timed out after 30001 milliseconds".into()),
            ("system".into(), "1.0.15 (linux-aarch64)".into(), "ok".into()),
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn version_ordering() {
    use crate::api::ops::version_key as k;
    assert!(k("0.2.0") > k("0.1.9"));
    assert!(k("1.0.0") > k("1.0.0-rc.1"));
    assert!(k("v1.2.3") == k("1.2.3"));
    assert!(k("1.2").is_none() && k("a.b.c").is_none() && k("1.2.3.4").is_none());
    assert!(k("1.0.0-rc.10") > k("1.0.0-rc.9"), "numeric pre-release identifiers (same rule as the client)");
    assert!(k("1.0.0-alpha.1") < k("1.0.0-beta"));
    assert!(k("1.0.0-alpha") < k("1.0.0-alpha.1"));
    assert!(k("1.0.0+build.5") == k("1.0.0"));
}

#[tokio::test]
async fn recording_writes_a_matroska_file() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    assert_eq!(a.post("/api/recording/start", json!({})).await.status, S::BAD_REQUEST, "no video yet");
    // The answer says the state the button shows next (P-A8).
    assert_eq!(a.post("/api/recording/stop", json!({})).await.json, json!({ "ok": true, "active": false }));
    assert_eq!(a.post("/api/recording/start", json!({ "dir": "relative" })).await.status, S::BAD_REQUEST);
    let key = [
        0u8, 0, 0, 1, 0x09, 0xf0, 0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0xac, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, 0, 0, 0, 1, 0x65, 0x88,
        0x84,
    ];
    let p = [0u8, 0, 0, 1, 0x41, 0x9a, 0x01];
    app.hub.set_video_config(Some(tapkvm_proto::VideoConfig {
        codec: "avc1.640028".into(),
        width: 1280,
        height: 720,
        fps: 30,
        bitrate_kbps: 2000,
        level: 3,
    }));
    app.hub.publish_video(&key, true, true, 1, true);
    let r = a.post("/api/recording/start", json!({ "dir": "", "max_minutes": 5 })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert_eq!(r.json["active"], true, "{:?}", r.json);
    assert_eq!(a.post("/api/recording/start", json!({})).await.status, S::BAD_REQUEST, "already recording");
    // A refused start leaves the folder of the running recording as it is.
    let other = crate::storage_locations::ram_root().join("tapkvm-test-refused-rec");
    let r = a.post("/api/recording/start", json!({ "dir": other.to_string_lossy() })).await;
    let saved = app.db.setting("recording.dir").unwrap();
    let made = other.exists();
    let _ = std::fs::remove_dir_all(&other);
    assert_eq!((r.status, r.json["error"].as_str()), (S::BAD_REQUEST, Some("already recording")));
    assert_eq!((saved, made), (None, false), "the refused start changed the folder");
    for i in 0..20 {
        app.hub.publish_video(if i % 10 == 0 { &key[..] } else { &p[..] }, i % 10 == 0, i % 10 == 0, 1, false);
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let st = a.get("/api/recording").await.json;
    assert_eq!(st["status"]["active"], true, "{st}");
    let name = st["status"]["file"].as_str().unwrap().to_string();
    // Item 9: viewable while it is being written.
    let v = a.get_with(&format!("/api/recording/view?name={name}"), &[("range", "bytes=0-3")]).await;
    assert_eq!((v.status, v.body.as_slice()), (S::PARTIAL_CONTENT, &[0x1a, 0x45, 0xdf, 0xa3][..]), "while recording");
    assert_eq!(a.post("/api/recording/delete", json!({ "name": name })).await.status, S::BAD_REQUEST, "busy");
    assert_eq!(a.post("/api/recording/stop", json!({})).await.status, S::OK);
    // The writer closes the file on its own task: wait for it (a slow CI runner
    // can take more than a fixed pause).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let st = loop {
        let st = a.get("/api/recording").await.json;
        if st["status"]["active"] == false || std::time::Instant::now() > deadline {
            break st;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    };
    assert_eq!(st["status"]["active"], false, "{st}");
    assert!(st["files"].as_array().unwrap().iter().any(|f| f["name"] == name.as_str()));
    let (shown, total) = (st["files"].as_array().unwrap().len() as u64, st["total"].as_u64().unwrap());
    assert_eq!((shown, &st["offset"]), (total.min(200), &json!(0)));
    let past = a.get("/api/recording?offset=5000&limit=1").await.json;
    assert_eq!(past["files"].as_array().unwrap().len(), 1, "after the end: the last page");
    let dl = a.get(&format!("/api/recording/download?name={name}")).await;
    assert_eq!(&dl.body[..4], &[0x1a, 0x45, 0xdf, 0xa3], "EBML magic");
    assert!(dl.body.len() > 200);
    assert_eq!(a.get("/api/recording/download?name=../../etc/passwd").await.status, S::NOT_FOUND);
    // Item 9: the browser's player gets the file inline and can seek.
    let v = a.get(&format!("/api/recording/view?name={name}")).await;
    assert_eq!((v.status, v.header("content-type")), (S::OK, "video/x-matroska"));
    assert_eq!((v.body.len(), v.header("accept-ranges")), (dl.body.len(), "bytes"));
    assert!(v.header("content-disposition").starts_with("inline"));
    let v = a.get_with(&format!("/api/recording/view?name={name}"), &[("range", "bytes=0-3")]).await;
    assert_eq!((v.status, v.body.as_slice()), (S::PARTIAL_CONTENT, &[0x1a, 0x45, 0xdf, 0xa3][..]));
    assert_eq!(v.header("content-range"), format!("bytes 0-3/{}", dl.body.len()));
    let v = a.get_with(&format!("/api/recording/view?name={name}"), &[("range", "bytes=99999999-")]).await;
    assert_eq!(v.status, S::RANGE_NOT_SATISFIABLE);
    assert_eq!(a.get("/api/recording/view?name=../../etc/passwd").await.status, S::NOT_FOUND);
    assert_eq!(a.post("/api/recording/delete", json!({ "name": name })).await.status, S::OK);
}

/// Video for the recorder, as in `recording_writes_a_matroska_file`.
fn feed_video(app: &Arc<App>) {
    let key = [
        0u8, 0, 0, 1, 0x09, 0xf0, 0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0xac, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, 0, 0, 0, 1, 0x65, 0x88,
        0x84,
    ];
    app.hub.set_video_config(Some(tapkvm_proto::VideoConfig {
        codec: "avc1.640028".into(),
        width: 1280,
        height: 720,
        fps: 30,
        bitrate_kbps: 2000,
        level: 3,
    }));
    app.hub.publish_video(&key, true, true, 1, true);
}

/// Stop the recording and wait until it has ended.
async fn stop_recording(a: &Http) {
    assert_eq!(a.post("/api/recording/stop", json!({})).await.status, S::OK);
    for _ in 0..100 {
        if a.get("/api/recording").await.json["status"]["active"] == false {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the recording did not stop");
}

fn risk_rows(app: &App, action: &str) -> Vec<String> {
    app.db.audit_list(0, None, action).unwrap().into_iter().filter(|r| r.action == action).map(|r| r.target).collect()
}

/// D142 accepted risks: a recording folder on a disk that wears out is asked
/// about once per folder, nothing is created before the answer, and the
/// acknowledgement can be listed and reset.
#[tokio::test]
async fn recording_on_a_wearing_disk_asks_first_and_remembers_the_folder() {
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.server.data_dir = crate::testtmp::dir("rec-wear");
    let (app, _rx) = test_app_with(cfg);
    let a = admin(&app).await;
    feed_video(&app);
    let storage = app.cfg.server.data_dir.join("storage");
    std::fs::create_dir_all(&storage).unwrap();
    let _wear = crate::recording::force_wear(&storage);
    let sd = storage.join("sd/test");
    let dir = sd.to_string_lossy().to_string();
    // 1. Asked, nothing created, nothing accepted.
    let r = a.post("/api/recording/start", json!({ "dir": dir })).await;
    assert_eq!(r.status, S::CONFLICT, "{:?}", r.json);
    assert_eq!((r.json["code"].as_str(), r.json["risk"].as_str()), (Some("risk_required"), Some("recording.wear")));
    assert!(r.json["reason"].as_str().unwrap().contains("wear"), "{:?}", r.json);
    assert!(!sd.exists(), "a refused start creates no folder");
    assert!(risk_rows(&app, "risk.accepted").is_empty());
    // 4. Another code in risk_ack doesn't count.
    let r = a.post("/api/recording/start", json!({ "dir": dir, "risk_ack": "password.weak" })).await;
    assert_eq!(r.status, S::CONFLICT);
    // 2. Accepted: recording, audited with the code and the folder, kept.
    let r = a.post("/api/recording/start", json!({ "dir": dir, "risk_ack": "recording.wear" })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let acc = risk_rows(&app, "risk.accepted");
    assert_eq!(acc.len(), 1);
    assert!(acc[0].contains("recording.wear") && acc[0].contains(&dir), "{acc:?}");
    assert!(app.db.setting(&format!("risk.recording.wear.{dir}")).unwrap().is_some());
    // 3. The same folder again: no second question; another folder asks.
    stop_recording(&a).await;
    let r = a.post("/api/recording/start", json!({ "dir": dir })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    stop_recording(&a).await;
    let other = storage.join("sd/other").to_string_lossy().to_string();
    assert_eq!(a.post("/api/recording/start", json!({ "dir": other })).await.status, S::CONFLICT);
    // 6. Listed.
    let l = a.get("/api/risk").await;
    assert_eq!(l.status, S::OK);
    let items = l.json["accepted"].as_array().unwrap();
    assert!(items.iter().any(|i| i["code"] == "recording.wear" && i["target"] == dir.as_str()), "{:?}", l.json);
    // 5. Reset: needs elevation and the settings permission; then asked again.
    let body = json!({ "code": "recording.wear", "target": dir });
    assert_eq!(a.post("/api/risk/reset", body.clone()).await.json["code"], "elevation_required");
    super::perms::user_in(&app, &super::perms::elevated_admin(&app).await, "op", &[crate::perm::OPERATOR.id]).await;
    let op = super::perms::web(&app, "op", "user-password-1").await;
    assert_eq!(op.post("/api/risk/reset", body.clone()).await.status, S::FORBIDDEN);
    elevate_pw(&a).await;
    let r = a.post("/api/risk/reset", body.clone()).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert!(app.db.setting(&format!("risk.recording.wear.{dir}")).unwrap().is_none());
    assert_eq!(risk_rows(&app, "risk.reset").len(), 1);
    assert_eq!(a.post("/api/recording/start", json!({ "dir": dir })).await.status, S::CONFLICT);
    assert_eq!(a.post("/api/risk/reset", json!({ "code": "nope" })).await.status, S::BAD_REQUEST);
}

/// D142: a weak password (common, the user name, a straight run) is asked about
/// every time; the 8–128 length limits stay hard, with or without the ack.
#[tokio::test]
async fn weak_passwords_are_a_risk_to_accept_and_length_stays_a_limit() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    elevate_pw(&a).await;
    // Create.
    let r = a.post("/api/users", json!({ "username": "carol", "password": "password123", "role": "viewer" })).await;
    assert_eq!((r.status, r.json["risk"].as_str()), (S::CONFLICT, Some("password.weak")), "{:?}", r.json);
    assert!(r.json["reason"].as_str().unwrap().starts_with("That password is too common"), "{:?}", r.json);
    assert!(app.db.user_by_name("carol").unwrap().is_none(), "nothing created");
    let r = a
        .post("/api/users", json!({ "username": "carol", "password": "password123", "role": "viewer", "risk_ack": "password.weak" }))
        .await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let id = r.json["id"].as_i64().unwrap();
    // Set another user's password: user name inside; nothing else changes on the question.
    let r = a.post(&format!("/api/users/{id}"), json!({ "password": "carol-2026", "note": "changed" })).await;
    assert_eq!(r.json["risk"], "password.weak", "{:?}", r.json);
    assert_eq!(app.db.user_by_id(id).unwrap().unwrap().note, "", "the question leaves the account as it was");
    let r = a.post(&format!("/api/users/{id}"), json!({ "password": "carol-2026", "risk_ack": "password.weak" })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    // Own password: a straight run; once only.
    let r = a.post("/api/me/password", json!({ "old": ADMIN_PW.as_str(), "new": "abcdefghij" })).await;
    assert_eq!(r.json["risk"], "password.weak", "{:?}", r.json);
    let r = a.post("/api/me/password", json!({ "old": ADMIN_PW.as_str(), "new": "abcdefghij", "risk_ack": "password.weak" })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let mut fresh = Http::new(&app);
    assert_eq!(fresh.login_web("admin", "abcdefghij", None).await.status, S::OK, "the new password signs in");
    let r = fresh.post("/api/me/password", json!({ "old": "abcdefghij", "new": "qwertyuiop" })).await;
    assert_eq!(r.json["risk"], "password.weak", "asked again: never remembered");
    // Seven characters: refused whatever is acknowledged.
    let r = fresh.post("/api/me/password", json!({ "old": "abcdefghij", "new": "abcdefg", "risk_ack": "password.weak" })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{:?}", r.json);
    assert!(r.json["error"].as_str().unwrap().contains("8–128"));
    assert_eq!(risk_rows(&app, "risk.accepted").len(), 3);
}

/// More than 100 MB of recordings in memory is a risk to accept; the default cap needs none.
#[tokio::test]
async fn a_larger_memory_cap_for_recordings_asks_first() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    feed_video(&app);
    let r = a.post("/api/recording/start", json!({ "dir": "", "ram_limit_mb": 400 })).await;
    assert_eq!((r.status, r.json["risk"].as_str()), (S::CONFLICT, Some("recording.ram_cap")), "{:?}", r.json);
    let r = a.post("/api/recording/start", json!({ "dir": "", "ram_limit_mb": 400, "risk_ack": "recording.ram_cap" })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert_eq!(
        a.post("/api/recording/start", json!({ "dir": "", "ram_limit_mb": 1_000_000, "risk_ack": "recording.ram_cap" })).await.status,
        S::BAD_REQUEST,
        "never more than half the memory"
    );
    assert_eq!(app.recorder.ram_limit(), 400 * 1024 * 1024);
    stop_recording(&a).await;
    // Kept: the next start with the larger cap isn't asked; without one it is the default.
    assert_eq!(a.post("/api/recording/start", json!({ "dir": "", "ram_limit_mb": 400 })).await.status, S::OK);
    stop_recording(&a).await;
    assert_eq!(a.post("/api/recording/start", json!({ "dir": "" })).await.status, S::OK);
    assert_eq!(app.recorder.ram_limit(), crate::recording::RAM_LIMIT);
    stop_recording(&a).await;
}

#[tokio::test]
async fn totp_accepted_at_browser_time_only_while_clock_untrusted() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    elevate_pw(&a).await; // enrolling an authenticator needs elevation (security review A3)
    let secret = a.post("/api/me/totp/setup", json!({})).await.json["secret"].as_str().unwrap().to_string();
    let now = unix_now();
    assert_eq!(a.post("/api/me/totp/enable", json!({ "code": crate::totp::code_at(&secret, now).unwrap() })).await.status, S::OK);
    // The "real" time (the phone's and browser's) is 10 minutes ahead of the server.
    let real = now + 600;
    let code = crate::totp::code_at(&secret, real).unwrap();
    let body = |t: i64| json!({ "username": "admin", "password": ADMIN_PW.as_str(), "totp": code, "client_time_ms": t });

    *app.clock.synced_override.lock().unwrap() = Some(Some(true));
    let b = Http::from_ip(&app, "10.3.3.3");
    assert_eq!(b.post("/api/login", body(real as i64 * 1000)).await.json["code"], "totp_invalid", "NTP-synced: server time wins");

    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    assert_eq!(
        b.post("/api/login", body(real as i64 * 1000 + 7_200_000)).await.json["code"],
        "totp_invalid",
        "wrong browser time does not help"
    );
    let r = b.post("/api/login", body(real as i64 * 1000)).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert!(app.db.audit_list(0, None, "").unwrap().iter().any(|r| r.action == "login.totp_browser_time"));
    // Replay of the same code is still refused.
    assert_eq!(b.post("/api/login", body(real as i64 * 1000)).await.json["code"], "totp_invalid");
    // Viewers/apps never use client time.
    assert!(crate::clock::status_for(&app.clock).warning.is_some());
}

#[tokio::test]
async fn clock_endpoints() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let g = a.get("/api/clock").await.json;
    assert!(g["status"]["now_ms"].as_i64().unwrap() > 0);
    assert_eq!(g["https_enabled"], true);
    assert_eq!(g["https_sources"].as_array().unwrap().len(), crate::timefix::DEFAULT_SOURCES.len());
    assert_eq!(a.post("/api/clock/settings", json!({ "https_enabled": false })).await.json["code"], "elevation_required");
    elevate_pw(&a).await;
    assert_eq!(a.post("/api/clock/settings", json!({ "https_sources": ["http://plain.example"] })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/clock/settings", json!({ "ntp_servers": ["bad value"] })).await.status, S::BAD_REQUEST);
    let r = a
        .post(
            "/api/clock/settings",
            json!({ "https_enabled": false, "ntp_servers": ["ntp.lan", "192.168.1.1"], "https_sources": ["https://time.example"] }),
        )
        .await;
    assert_eq!(r.status, S::OK);
    let g = a.get("/api/clock").await.json;
    assert_eq!((g["https_enabled"].as_bool(), g["ntp_servers"][1].as_str()), (Some(false), Some("192.168.1.1")));
    *app.clock.synced_override.lock().unwrap() = Some(Some(true));
    let r = a.post("/api/clock/set", json!({ "client_time_ms": crate::events::now_ms() + 60_000 })).await;
    assert!(r.json["error"].as_str().unwrap().contains("NTP"), "{:?}", r.json);
    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    assert_eq!(
        a.post("/api/clock/set", json!({ "client_time_ms": crate::events::now_ms() })).await.status,
        S::BAD_REQUEST,
        "no netd in tests"
    );
    let s = a.post("/api/clock/sync", json!({})).await.json;
    assert!(s["ntp"]["error"].is_string() && s["https"]["skipped"].is_string(), "{s}");
}

#[tokio::test]
async fn totp_guessing_is_rate_limited_per_user() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    elevate_pw(&a).await; // enrolling an authenticator needs elevation (security review A3)
    let secret = a.post("/api/me/totp/setup", json!({})).await.json["secret"].as_str().unwrap().to_string();
    let now = unix_now();
    assert_eq!(a.post("/api/me/totp/enable", json!({ "code": crate::totp::code_at(&secret, now).unwrap() })).await.status, S::OK);
    // Elevation: 5 wrong codes, then even the right one is refused for a while.
    for _ in 0..5 {
        assert_eq!(a.post("/api/elevate", json!({ "code": "000000" })).await.status, S::UNAUTHORIZED);
    }
    let good = crate::totp::code_at(&secret, now + 30).unwrap();
    let r = a.post("/api/elevate", json!({ "code": good })).await;
    assert_eq!((r.status, r.json["code"].as_str()), (S::TOO_MANY_REQUESTS, Some("totp_throttled")));
    // The same budget applies at sign-in, even though the password is right each time.
    let mut b = Http::from_ip(&app, "10.6.6.6");
    let r = b.login_web("admin", ADMIN_PW.as_str(), Some(&good)).await;
    assert_eq!(r.status, S::TOO_MANY_REQUESTS, "known password does not reset the TOTP limit");
}

#[tokio::test]
async fn turning_totp_off_accepts_the_code_just_used_to_elevate() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    elevate_pw(&a).await; // enrolling an authenticator needs elevation (security review A3)
    let secret = a.post("/api/me/totp/setup", json!({})).await.json["secret"].as_str().unwrap().to_string();
    let now = unix_now();
    assert_eq!(a.post("/api/me/totp/enable", json!({ "code": crate::totp::code_at(&secret, now).unwrap() })).await.status, S::OK);
    let code = crate::totp::code_at(&secret, now + 30).unwrap();
    assert_eq!(a.post("/api/elevate", json!({ "code": code })).await.status, S::OK);
    let r = a.post("/api/me/totp/disable", json!({ "code": code })).await;
    assert_eq!(r.status, S::OK, "same code confirms inside the elevated session: {:?}", r.json);
    // Outside that case, replays are still refused.
    let mut b = Http::from_ip(&app, "10.6.6.7");
    assert_eq!(b.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK, "TOTP is off now");
}

#[tokio::test]
async fn signing_out_an_app_session_ends_its_stream_registration() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let mut v = Http::new(&app);
    v.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    let dev = app.db.list_devices().unwrap()[0].id;
    let _h = app.hub.register("viewer".into(), Some(dev), "tv".into(), "linux".into(), "1.2.3.4".into());
    assert_eq!(app.hub.viewer_count(), 1);
    let id = a.get("/api/sessions").await.json["apps"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(a.post("/api/sessions/revoke", json!({ "id": id })).await.status, S::OK);
    let kicked = tokio::time::timeout(std::time::Duration::from_millis(200), _h.kick.notified()).await.is_ok();
    assert!(kicked, "live viewer of that device was kicked");
}

/// D45: the admin picks the HDMI mode offered in the EDID; the source is asked
/// to re-detect, and the supervisor uses the choice over the config file.
#[tokio::test]
async fn hdmi_mode_picker() {
    use crate::app::SupervisorCmd as C;
    use crate::edid::EdidProfile as P;
    let (app, mut sup) = test_app();
    let a = admin(&app).await;
    let g = a.get("/api/settings").await;
    assert_eq!(g.json["edid_profile"], "720p-auto", "default: 720p at the rate the source sends (D58, D94)");
    let values: Vec<&str> = g.json["edid_choices"].as_array().unwrap().iter().map(|c| c["value"].as_str().unwrap()).collect();
    assert_eq!(
        values,
        [
            "720p-auto",
            "auto",
            "720p30",
            "1080p30",
            "1080p25",
            "1080p24",
            "720p60",
            "720p50",
            // D133: computer and DVR modes, each labelled with its shape.
            "1600x900p60",
            "1440x900p60",
            "1280x1024p60",
            "1280x960p60",
            "1280x800p60",
            "1024x768p60",
            "800x600p60"
        ]
    );
    let dvr = g.json["edid_choices"].as_array().unwrap().iter().find(|c| c["value"] == "1280x1024p60").unwrap();
    assert!(dvr["label"].as_str().unwrap().contains("5:4"), "{dvr}");
    assert_eq!(crate::input::chosen_profile(&app), (P::P720p30, false));
    // D94: the rate the last source locked on is offered first.
    app.db.set_setting("video.edid_learned", "720p60").unwrap();
    assert_eq!(crate::input::chosen_profile(&app), (P::P720p60, false));
    assert!(crate::input::rate_search(&app));
    app.db.set_setting("video.edid_learned", "1080p30").unwrap();
    assert_eq!(crate::input::chosen_profile(&app), (P::P720p30, false), "only 720p rates are remembered");

    for bad in ["1080p60", "4k", ""] {
        assert_eq!(a.post("/api/settings", json!({ "edid_profile": bad })).await.status, S::BAD_REQUEST, "{bad}");
    }
    while sup.try_recv().is_ok() {}

    app.db.set_setting("video.edid_profile", "auto").unwrap();
    assert_eq!(crate::input::chosen_profile(&app), (P::P1080p30, true));
    app.db.set_setting("video.edid_fallback", "1080p25").unwrap();
    assert_eq!(crate::input::chosen_profile(&app), (P::P1080p25, true), "auto remembers the 25 Hz fallback");
    assert_eq!(a.post("/api/settings", json!({ "edid_profile": "720p60" })).await.status, S::OK);
    assert!(matches!(sup.try_recv(), Ok(C::ApplyQuality)));
    assert!(matches!(sup.try_recv(), Ok(C::Rescan)), "source asked to re-detect");
    assert_eq!(crate::input::chosen_profile(&app), (P::P720p60, false), "fixed choice, no automatic fallback");
    assert_eq!(app.db.setting("video.edid_fallback").unwrap().as_deref(), Some(""), "old fallback forgotten");
    assert_eq!(a.get("/api/settings").await.json["edid_profile"], "720p60");

    assert_eq!(a.post("/api/settings", json!({ "edid_profile": "auto" })).await.status, S::OK);
    assert_eq!(crate::input::chosen_profile(&app), (P::P1080p30, true));
    assert!(
        app.db
            .audit_list(50, None, "")
            .unwrap()
            .iter()
            .any(|r| r.action == "settings.change" && r.target.contains("video.edid_profile=720p60"))
    );

    // Viewers can't change it.
    let mut v = Http::from_ip(&app, "10.5.5.5");
    v.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    assert_eq!(v.post("/api/settings", json!({ "edid_profile": "720p50" })).await.status, S::FORBIDDEN);
}

/// D212: the mode of a capture card, on the page and in the command line.
#[tokio::test]
async fn capture_card_mode_picker() {
    use crate::app::SupervisorCmd as C;
    let (app, mut sup) = test_app();
    let a = admin(&app).await;
    let restarts =
        |sup: &mut tokio::sync::mpsc::Receiver<C>| std::iter::from_fn(|| sup.try_recv().ok()).filter(|c| matches!(c, C::Restart)).count();
    app.input.lock().unwrap().backend = "tc358743".into();
    assert_eq!(a.get("/api/settings").await.json["card"], json!(null), "not a capture card: the HDMI mode is chosen instead");
    {
        let mut i = app.input.lock().unwrap();
        i.backend = "uvc".into();
        i.card_choices = vec![(1920, 1080, 30), (1280, 720, 60)];
    }
    assert_eq!(a.get("/api/settings").await.json["card"], json!({ "mode": "auto", "modes": ["1920x1080@30", "1280x720@60"] }));
    for bad in ["", "4k", "1920x1080", "1920x1080@30 ! filesink"] {
        assert_eq!(a.post("/api/settings", json!({ "card_mode": bad, "audio_enabled": false })).await.status, S::BAD_REQUEST, "{bad}");
    }
    assert_eq!(app.db.setting("video.card_mode").unwrap(), None);
    assert_ne!(app.db.setting("audio.enabled").unwrap().as_deref(), Some("0"), "a bad value changes nothing at all");
    assert_eq!(restarts(&mut sup), 0);
    assert_eq!(a.post("/api/settings", json!({ "card_mode": "1280x720@60" })).await.status, S::OK);
    assert_eq!(restarts(&mut sup), 1, "the pipeline starts again with it");
    assert_eq!(a.get("/api/settings").await.json["card"]["mode"], "1280x720@60");
    assert!(
        app.db
            .audit_list(50, None, "")
            .unwrap()
            .iter()
            .any(|r| r.action == "settings.change" && r.target.contains("video.card_mode=1280x720@60"))
    );
    // `admin config commit` has the same effect.
    crate::settings_apply::apply(&app, &["video.card_mode".into()]).await.unwrap();
    assert_eq!(restarts(&mut sup), 1);

    let mut v = Http::from_ip(&app, "10.5.5.5");
    v.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    assert_eq!(v.post("/api/settings", json!({ "card_mode": "auto" })).await.status, S::FORBIDDEN);
    assert_eq!(app.db.setting("video.card_mode").unwrap().as_deref(), Some("1280x720@60"));
}

/// D63: crawlers, AI agents, archives and self-identifying scanners get 403;
/// every response says noindex/noarchive/noai; robots.txt, ai.txt and the
/// icons are served.
#[tokio::test]
async fn crawlers_and_ai_agents_are_refused() {
    use axum::body::Body;
    use axum::extract::connect_info::MockConnectInfo;
    use axum::http::{Request, header};
    use tower::ServiceExt;
    let (app, _rx) = test_app();
    let get = |path: &str, ua: &str| {
        let req = Request::builder().uri(path).header(header::USER_AGENT, ua).body(Body::empty()).unwrap();
        crate::api::router(app.clone()).layer(MockConnectInfo("10.1.2.3:4000".parse::<SocketAddr>().unwrap())).oneshot(req)
    };
    let browser = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/140.0 Safari/537.36";
    for ua in [
        "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; GPTBot/1.2; +https://openai.com/gptbot)",
        "Mozilla/5.0 (compatible; ClaudeBot/1.0; +claudebot@anthropic.com)",
        "CCBot/2.0 (https://commoncrawl.org/faq/)",
        "Mozilla/5.0 (compatible; archive.org_bot +http://archive.org/details/archive.org_bot)",
        "Mozilla/5.0 (compatible; CensysInspect/1.1; +https://about.censys.io/)",
        "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
    ] {
        let r = get("/", ua).await.unwrap();
        assert_eq!(r.status(), S::FORBIDDEN, "{ua}");
        let r = get("/api/info", ua).await.unwrap();
        assert_eq!(r.status(), S::FORBIDDEN, "API too: {ua}");
    }
    let r = get("/", browser).await.unwrap();
    assert_eq!(r.status(), S::OK);
    assert!(r.headers()["x-robots-tag"].to_str().unwrap().contains("noai"));
    assert_eq!(r.headers()["tdm-reservation"], "1");
    let html = String::from_utf8(axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
    assert!(html.contains(r#"name="robots" content="noindex"#) && html.contains("/manifest.webmanifest"));
    for (p, needle) in [("/robots.txt", "User-agent: GPTBot"), ("/ai.txt", "Disallow"), ("/manifest.webmanifest", "\"icons\"")] {
        let r = get(p, browser).await.unwrap();
        assert_eq!(r.status(), S::OK, "{p}");
        let b = String::from_utf8(axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
        assert!(b.contains(needle), "{p}");
    }
    for p in ["/logo.svg", "/favicon-32.png", "/favicon.ico", "/apple-touch-icon.png", "/icon-512.png"] {
        let r = get(p, browser).await.unwrap();
        assert_eq!(r.status(), S::OK, "{p}");
        assert_ne!(r.headers()[header::CONTENT_TYPE], "text/html; charset=utf-8", "{p} is the real file, not the app page");
    }
}

/// Gap G23: with the server running, `admin config set firewall.enabled=1`
/// is refused (it would skip the "can you still connect?" window); turning it
/// off, and changes while the server is stopped, are allowed.
#[tokio::test]
async fn the_command_line_turns_the_firewall_on_only_the_confirmed_way() {
    use crate::control::{Ctl, execute};
    let (app, _rx) = test_app();
    let on = || Ctl::ConfigCommit { changes: vec![("firewall.enabled".into(), Some("1".into()))] };
    let e = execute(&app.db, Some(&app), on()).await.unwrap_err().to_string();
    assert!(e.contains("admin firewall on"), "{e}");
    assert_ne!(app.db.setting("firewall.enabled").unwrap().as_deref(), Some("1"));
    execute(&app.db, None, on()).await.unwrap();
    assert_eq!(app.db.setting("firewall.enabled").unwrap().as_deref(), Some("1"));
    let off = Ctl::ConfigCommit { changes: vec![("firewall.enabled".into(), Some("0".into()))] };
    execute(&app.db, Some(&app), off).await.unwrap();
}

/// A background fix (package install) answers "started"; how it ended is
/// audited once when the security checks are next read, and a failure is
/// shown on its check.
#[tokio::test]
async fn background_fix_outcomes_reach_the_audit_trail_once() {
    let (app, _rx) = test_app();
    let root = json!({ "fix_results": {
        "lynis_install": { "ok": false, "error": "EPEL is not enabled", "at": 1_700_000_100u64 },
        "updates_on": { "ok": true, "at": 1_700_000_050u64 },
    }});
    crate::api::record_fix_results(&app, Some(&root));
    crate::api::record_fix_results(&app, Some(&root));
    let rows: Vec<_> = app.db.audit_list(0, None, "").unwrap().into_iter().filter(|e| e.action == "compliance.fix.result").collect();
    assert_eq!(rows.len(), 2, "each outcome once");
    assert!(rows.iter().any(|e| e.result == "failed" && e.target.contains("EPEL")));
    assert!(rows.iter().any(|e| e.result == "ok" && e.target == "updates_on"));
}

/// D99: accepting a Lynis finding as a known risk needs a reason, is
/// recorded in the audit trail, and can be withdrawn.
#[tokio::test]
async fn lynis_risk_acceptance_needs_a_reason_and_is_audited() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    assert_eq!(
        a.post("/api/compliance/lynis", json!({ "id": "SSH-7408", "accept": true, "note": "LAN only" })).await.status,
        S::FORBIDDEN,
        "needs elevation"
    );
    assert_eq!(a.post("/api/elevate", json!({ "password": super::ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(
        a.post("/api/compliance/lynis", json!({ "id": "SSH-7408", "accept": true, "note": "" })).await.status,
        S::BAD_REQUEST,
        "no reason"
    );
    assert_eq!(
        a.post("/api/compliance/lynis", json!({ "id": "../x", "accept": true, "note": "fine here" })).await.status,
        S::BAD_REQUEST,
        "not a test ID"
    );
    let r = a.post("/api/compliance/lynis", json!({ "id": "SSH-7408", "accept": true, "note": "LAN only, key login enforced" })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let g = a.get("/api/compliance/lynis").await.json;
    assert_eq!(g["accepted"]["SSH-7408"]["note"], "LAN only, key login enforced");
    let has = |action: &str, target: &str| {
        app.db.audit_list(50, None, "").unwrap().iter().any(|r| r.action == action && r.target.starts_with(target))
    };
    assert!(has("lynis.accept", "SSH-7408: LAN only"));
    assert_eq!(a.post("/api/compliance/lynis", json!({ "id": "SSH-7408", "accept": false })).await.status, S::OK);
    assert!(a.get("/api/compliance/lynis").await.json["accepted"].as_object().unwrap().is_empty());
    assert!(has("lynis.unaccept", "SSH-7408"));
}

/// Reading an elevated page doesn't renew elevation; an elevated action does
/// (external audit SEC-2).
#[tokio::test]
async fn only_actions_renew_elevation() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    // The shortest window (5 minutes), so the countdown shows within the test.
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let mut t = a.get("/api/session-times").await.json["settings"].clone();
    t["elevated_minutes"] = json!(5);
    assert_eq!(a.post("/api/session-times", t).await.status, S::OK);
    assert_eq!(a.post("/api/elevate/drop", json!({})).await.status, S::OK);
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let before = a.get("/api/session").await.json["elevated_secs"].as_u64().unwrap();
    assert!(before <= 298, "the window counts down: {before}");
    // An elevated GET (listing SSH keys) leaves the window where it was.
    let _ = a.get("/api/ssh/keys").await;
    assert!(a.get("/api/session").await.json["elevated_secs"].as_u64().unwrap() <= before, "a read must not renew elevation");
    // An elevated action starts it again.
    let _ = a.post("/api/clock/settings", json!({})).await;
    assert!(a.get("/api/session").await.json["elevated_secs"].as_u64().unwrap() >= 299, "an action renews elevation");
}

/// D133: every version change is noted at start, whatever installed it, and
/// shown on the Update card; the same version again adds nothing.
#[test]
fn version_changes_are_recorded_whatever_installed_them() {
    let (app, _rx) = test_app();
    crate::api::note_version_as(&app, "1.0.10", None);
    crate::api::note_version_as(&app, "1.0.10", None);
    crate::api::note_version_as(&app, "1.0.11", None);
    let job = crate::update::State {
        status: "done".into(),
        from: "tapkvm-1.0.11".into(),
        to: "tapkvm-1.0.12-arm".into(),
        started: crate::db::unix_now() as u64 - 60,
        finished: 0,
        message: String::new(),
        log: String::new(),
    };
    crate::api::note_version_as(&app, "1.0.12", Some(&job));
    let h = crate::api::install_history(&app);
    let got: Vec<(String, String, String)> = h
        .iter()
        .map(|e| (e["version"].as_str().unwrap().into(), e["from"].as_str().unwrap().into(), e["how"].as_str().unwrap().into()))
        .collect();
    assert_eq!(
        got,
        [
            ("1.0.12".into(), "1.0.11".into(), "update package".into()),
            ("1.0.11".into(), "1.0.10".into(), "installer (SSH, .deb or .rpm)".into()),
            ("1.0.10".into(), String::new(), "installed".into()),
        ]
    );
    let audit = app.db.audit_list(50, None, "version.installed").unwrap();
    assert_eq!(audit.iter().filter(|a| a.action == "version.installed").count(), 3);
}

/// D134: a release that failed to install here is remembered (last 10) so
/// the automatic GitHub install never retries it.
#[test]
fn failed_releases_are_remembered_once() {
    let (app, _rx) = test_app();
    crate::api::note_failed_release(&app, "1.0.12-1765000000-1765000100");
    crate::api::note_failed_release(&app, "1.0.12-1765000000-1765000200");
    crate::api::note_failed_release(&app, "1.0.13-1");
    assert_eq!(crate::api::failed_releases(&app), ["1.0.12", "1.0.13"]);
    for i in 0..20 {
        crate::api::note_failed_release(&app, &format!("2.0.{i}-x"));
    }
    assert_eq!(crate::api::failed_releases(&app).len(), 10);
}

/// One request with exactly these headers (bytes, so non-UTF-8 values can be sent).
async fn raw(app: &Arc<App>, method: &str, path: &str, headers: &[(&str, Vec<u8>)]) -> S {
    use axum::body::Body;
    use axum::extract::connect_info::MockConnectInfo;
    use tower::ServiceExt;
    let mut b = axum::http::Request::builder().method(method).uri(path);
    for (k, v) in headers {
        b = b.header(*k, axum::http::HeaderValue::from_bytes(v).unwrap());
    }
    let req = if method == "GET" {
        b.body(Body::empty()).unwrap()
    } else {
        b.header("content-type", "application/json").body(Body::from("{}")).unwrap()
    };
    let addr: std::net::SocketAddr = "10.1.2.3:4000".parse().unwrap();
    crate::api::router(app.clone()).layer(MockConnectInfo(addr)).oneshot(req).await.unwrap().status()
}

/// Tokens, cookies and CSRF headers as an attacker might send them: refused
/// (never a panic, never another session's rights), and a real session keeps
/// working beside junk.
#[tokio::test]
async fn malformed_tokens_cookies_and_csrf_are_refused() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let mut d = Http::new(&app);
    d.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    let (cookie, csrf, device) = (a.cookie.clone().unwrap(), a.csrf.clone().unwrap(), d.bearer.clone().unwrap());
    let c = |v: String| ("cookie", v.into_bytes());
    let bearer = |v: &[u8]| ("authorization", [b"Bearer ".as_slice(), v].concat());

    // Bearer tokens: empty, huge, non-UTF-8, wrong scheme case, a web token as bearer.
    for h in [bearer(b""), bearer(&[b'a'; 65_536]), bearer(&[0xff, 0xfe, b'x']), ("authorization", format!("bearer {device}").into_bytes())]
    {
        assert_eq!(raw(&app, "GET", "/api/session", &[h]).await, S::UNAUTHORIZED);
    }
    assert_eq!(raw(&app, "GET", "/api/session", &[bearer(cookie.as_bytes())]).await, S::UNAUTHORIZED, "web token as bearer");
    assert_eq!(raw(&app, "GET", "/api/session", &[bearer(device.as_bytes())]).await, S::OK);
    // A bearer token never lets an app do admin work, whatever else is sent.
    assert_eq!(raw(&app, "GET", "/api/status", &[bearer(device.as_bytes()), c(format!("tapkvm_session={cookie}"))]).await, S::FORBIDDEN);

    // Cookies: junk around the real one is fine; the app's token as a cookie, a
    // name without a value, a prefix of the token and a huge one are not.
    assert_eq!(raw(&app, "GET", "/api/session", &[c(format!("a=b; ;=; tapkvm_session={cookie}; x"))]).await, S::OK);
    for v in [
        format!("tapkvm_session={device}"),
        "tapkvm_session".into(),
        format!("tapkvm_session={}", &cookie[..cookie.len() - 1]),
        format!("tapkvm_session={}", "z".repeat(65_536)),
        "TAPKVM_SESSION=x".into(),
    ] {
        assert_eq!(raw(&app, "GET", "/api/session", &[c(v.clone())]).await, S::UNAUTHORIZED, "{}", &v[..v.len().min(40)]);
    }
    // Cookie tossing: a planted cookie before the real one wins and fails closed.
    assert_eq!(raw(&app, "GET", "/api/session", &[c(format!("tapkvm_session=planted; tapkvm_session={cookie}"))]).await, S::UNAUTHORIZED);

    // CSRF on a change: missing, one character off, a prefix, longer, another session's, non-UTF-8.
    let mut b = Http::from_ip(&app, "10.1.2.9");
    b.login_web("admin", ADMIN_PW.as_str(), None).await;
    let other = b.csrf.clone().unwrap();
    let mut off = csrf.clone().into_bytes();
    off[0] ^= 1;
    let sess = c(format!("tapkvm_session={cookie}"));
    for bad in
        [vec![], off, csrf.as_bytes()[..csrf.len() - 1].to_vec(), format!("{csrf}0").into_bytes(), other.into_bytes(), vec![0xff; 32]]
    {
        let hs = if bad.is_empty() { vec![sess.clone()] } else { vec![sess.clone(), ("x-csrf-token", bad)] };
        assert_eq!(raw(&app, "POST", "/api/elevate", &hs).await, S::FORBIDDEN);
    }
    // Reading needs no CSRF token; the right one is accepted (the body is then checked).
    assert_eq!(raw(&app, "GET", "/api/session", std::slice::from_ref(&sess)).await, S::OK);
    assert_ne!(raw(&app, "POST", "/api/elevate", &[sess, ("x-csrf-token", csrf.into_bytes())]).await, S::FORBIDDEN);
}

/// Idle sign-outs and elevation expiry hold through the router, also for a
/// session that was signed in before the limit was shortened.
#[tokio::test]
async fn idle_sessions_and_elevation_expire_through_the_router() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    elevate_pw(&a).await;
    assert_eq!(a.post("/api/users", json!({ "username": "e1", "role": "admin" })).await.status, S::OK);
    app.sessions.set_timings(Duration::from_secs(3600), Duration::from_millis(200));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let r = a.post("/api/users", json!({ "username": "e2", "role": "admin" })).await;
    assert_eq!(r.json["code"], "elevation_required", "elevation shortened under a running session: {} {:?}", r.status, r.json);
    assert_eq!(a.get("/api/session").await.status, S::OK, "the sign-in itself is still valid");
    app.sessions.set_timings(Duration::from_millis(200), Duration::from_millis(200));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(a.get("/api/session").await.status, S::UNAUTHORIZED, "idle too long");
    // A new sign-in works under the short limit.
    app.sessions.set_timings(Duration::from_secs(60), Duration::from_secs(60));
    let mut b = Http::new(&app);
    assert_eq!(b.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    assert_eq!(b.get("/api/session").await.status, S::OK);
}

/// One recovery code sent many times at once is accepted once.
#[test]
fn one_recovery_code_sent_in_parallel_works_once() {
    let (app, _rx) = test_app();
    let uid = app.db.user_by_name("admin").unwrap().unwrap().id;
    app.db.set_totp(uid, Some(&crate::totp::generate_secret()), true).unwrap();
    let codes = crate::auth::recovery_codes();
    app.db
        .set_recovery_codes(
            uid,
            &codes.iter().map(|c| crate::auth::token_hash(&crate::auth::normalize_recovery(c).unwrap())).collect::<Vec<_>>(),
        )
        .unwrap();
    let ok = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| {
                if crate::api::check_totp(&app, uid, &codes[3], "10.0.0.1").is_ok() {
                    ok.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            });
        }
    });
    assert_eq!(ok.into_inner(), 1);
    assert_eq!(app.db.recovery_codes_left(uid).unwrap(), crate::auth::RECOVERY_CODES as i64 - 1);
}

/// D135 secrets at rest, as sign-in sees them: a sealed secret copied to
/// another account, or damaged (as with the wrong device key), refuses the
/// sign-in instead of skipping the second factor; a half-migrated database
/// (some plain, some sealed) works for everyone, before and after migration.
#[tokio::test]
async fn moved_damaged_and_half_migrated_secrets() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    elevate_pw(&a).await;
    let pw2 = a.post("/api/users", json!({ "username": "second", "role": "admin" })).await.json["password"].as_str().unwrap().to_string();
    let (id1, id2) = (app.db.user_by_name("admin").unwrap().unwrap().id, app.db.user_by_name("second").unwrap().unwrap().id);
    let s1 = crate::totp::generate_secret();
    app.db.set_totp(id1, Some(&s1), true).unwrap();
    let now = unix_now();
    let code = |s: &str, t: u64| crate::totp::code_at(s, t).unwrap();

    // Moved: admin's sealed secret copied onto "second" (by editing the database).
    app.db
        .exec_raw(&format!("UPDATE users SET totp_secret=(SELECT totp_secret FROM users WHERE id={id1}), totp_enabled=1 WHERE id={id2}"))
        .unwrap();
    let r = Http::from_ip(&app, "10.3.0.1").login_web("second", &pw2, Some(&code(&s1, now))).await;
    assert!(r.status.is_client_error() || r.status.is_server_error(), "moved secret accepted: {} {:?}", r.status, r.json);
    assert!(r.set_cookie.is_none());
    // Without a code it still asks for one: the account's factor is not dropped.
    assert_ne!(Http::from_ip(&app, "10.3.0.2").login_web("second", &pw2, None).await.status, S::OK);

    // Damaged (the same path as a key that doesn't fit): refused, the owner unaffected elsewhere.
    app.db.exec_raw(&format!("UPDATE users SET totp_secret='enc1:{}' WHERE id={id2}", "00".repeat(40))).unwrap();
    let r = Http::from_ip(&app, "10.3.0.3").login_web("second", &pw2, Some("123456")).await;
    assert_eq!((r.status, r.json["code"].as_str()), (S::SERVICE_UNAVAILABLE, Some("totp_unreadable")), "{:?}", r.json);
    assert!(r.json["error"].as_str().unwrap().contains("recovery code"), "says what to do instead");
    // D140: a recovery code (stored as a hash) still signs in, once.
    let rc = crate::auth::recovery_codes();
    app.db
        .set_recovery_codes(
            id2,
            &rc.iter().map(|c| crate::auth::token_hash(&crate::auth::normalize_recovery(c).unwrap())).collect::<Vec<_>>(),
        )
        .unwrap();
    assert_eq!(Http::from_ip(&app, "10.3.0.8").login_web("second", &pw2, Some(&rc[0])).await.status, S::OK);
    assert_ne!(Http::from_ip(&app, "10.3.0.9").login_web("second", &pw2, Some(&rc[0])).await.status, S::OK, "used once");
    assert_ne!(Http::from_ip(&app, "10.3.0.10").login_web("second", "wrong-password", Some(&rc[1])).await.status, S::OK);
    assert_eq!(Http::from_ip(&app, "10.3.0.4").login_web("admin", ADMIN_PW.as_str(), Some(&code(&s1, now))).await.status, S::OK);

    // Half-migrated: "second" holds an old plain secret, admin a sealed one.
    let s2 = crate::totp::generate_secret();
    app.db.exec_raw(&format!("UPDATE users SET totp_secret='{s2}', totp_last_step=0 WHERE id={id2}")).unwrap();
    assert_eq!(Http::from_ip(&app, "10.3.0.5").login_web("second", &pw2, Some(&code(&s2, now))).await.status, S::OK);
    assert_eq!(app.db.encrypt_plain_secrets().unwrap(), 1, "only the plain one is migrated");
    assert_eq!(Http::from_ip(&app, "10.3.0.6").login_web("second", &pw2, Some(&code(&s2, now + 30))).await.status, S::OK);
    assert_eq!(Http::from_ip(&app, "10.3.0.7").login_web("admin", ADMIN_PW.as_str(), Some(&code(&s1, now + 30))).await.status, S::OK);
}

/// D138: the update source. Saving a repository works (it was refused by a
/// missing validation rule before), "off" turns GitHub off, empty falls back
/// to the repository this build names, junk is refused.
#[tokio::test]
async fn update_source_can_be_saved_turned_off_and_falls_back_to_the_built_in_one() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    elevate_pw(&a).await;
    let r = a.post("/api/update/github/settings", json!({ "repo": "o/tapkvm", "auto": true })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    // (`GET /api/update` also asks the root helper, which tests don't have.)
    let auto = || app.db.setting("update.github_auto").unwrap();
    assert_eq!((crate::api::github_repo(&app), auto().as_deref()), ("o/tapkvm".to_string(), Some("1")));
    assert_eq!(a.post("/api/update/github/settings", json!({ "repo": "off", "auto": true })).await.status, S::OK);
    assert_eq!((crate::api::github_repo(&app), auto().as_deref()), (String::new(), Some("0")), "off: nothing to install from");
    for bad in ["https://github.com/o/t", "o/t/x", "o", "../x"] {
        assert_eq!(a.post("/api/update/github/settings", json!({ "repo": bad, "auto": false })).await.status, S::BAD_REQUEST, "{bad}");
    }
    assert_eq!(a.post("/api/update/github/settings", json!({ "repo": "", "auto": false })).await.status, S::OK);
    assert_eq!(crate::api::github_repo(&app), crate::update_github::BUILT_IN_REPO);
    assert_eq!(crate::api::effective_repo("", "o/built"), "o/built");
    assert_eq!(crate::api::effective_repo("off", "o/built"), "");
    assert_eq!(crate::api::effective_repo("me/fork", "o/built"), "me/fork");
    assert!(app.db.audit_list(0, None, "").unwrap().iter().any(|r| r.action == "update.github_settings"));
}

/// Item 12: time server lists are stored and shown without repeats, a save
/// doesn't grow them, and an upgraded device's saved repeats are cleaned.
#[tokio::test]
async fn clock_lists_have_no_repeats() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    elevate_pw(&a).await;
    let body =
        json!({ "ntp_servers": ["ntp.lan", "ntp.lan", "NTP.LAN"], "https_sources": ["https://time.example", "https://time.example"] });
    for _ in 0..2 {
        assert_eq!(a.post("/api/clock/settings", body.clone()).await.status, S::OK);
        let g = a.get("/api/clock").await.json;
        assert_eq!((g["ntp_servers"].clone(), g["https_sources"].clone()), (json!(["ntp.lan"]), json!(["https://time.example"])));
    }
    assert_eq!(app.db.setting("clock.ntp_servers").unwrap().as_deref(), Some("ntp.lan"));
    assert_eq!(app.db.setting("clock.https_sources").unwrap().as_deref(), Some("https://time.example"));
    for bad in [json!({ "ntp_servers": ["..."] }), json!({ "https_sources": ["https://"] })] {
        assert_eq!(a.post("/api/clock/settings", bad.clone()).await.status, S::BAD_REQUEST, "{bad}");
    }
    let many: Vec<String> = (0..11).map(|i| format!("ntp{i}.lan")).collect();
    assert_eq!(a.post("/api/clock/settings", json!({ "ntp_servers": many })).await.status, S::BAD_REQUEST);
    // As an older version left them.
    app.db.set_setting("clock.ntp_servers", "a.lan,a.lan,b.lan").unwrap();
    app.db.set_setting("clock.https_sources", "https://x.example,https://x.example").unwrap();
    let g = a.get("/api/clock").await.json;
    assert_eq!(g["ntp_servers"], json!(["a.lan", "b.lan"]));
    crate::timefix::clean_saved_lists(&app);
    assert_eq!(app.db.setting("clock.ntp_servers").unwrap().as_deref(), Some("a.lan,b.lan"));
    assert_eq!(app.db.setting("clock.https_sources").unwrap().as_deref(), Some("https://x.example"));
    let rows: Vec<_> =
        app.db.audit_list(0, None, "clock.settings").unwrap().into_iter().filter(|r| r.target.contains("duplicates removed")).collect();
    assert_eq!(rows.len(), 1, "one audit row for the clean-up");
    crate::timefix::clean_saved_lists(&app);
    assert_eq!(
        app.db.audit_list(0, None, "clock.settings").unwrap().into_iter().filter(|r| r.target.contains("duplicates removed")).count(),
        1,
        "nothing more to clean"
    );
}

/// Item 16 F5: the sign-in name is looked up without surrounding spaces (a
/// phone keyboard or a paste adds one), failures with and without them count
/// against the same name, and the password stays exact.
#[tokio::test]
async fn sign_in_name_ignores_surrounding_spaces() {
    let (app, _rx) = test_app();
    let mut h = Http::from_ip(&app, "10.7.0.1");
    let r = h.login_web(" admin ", ADMIN_PW.as_str(), None).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let mut h2 = Http::from_ip(&app, "10.7.0.2");
    assert_eq!(
        h2.login_web("admin", &format!("{} ", ADMIN_PW.as_str()), None).await.status,
        S::UNAUTHORIZED,
        "the password is not trimmed"
    );
    for i in 0..10 {
        let name = if i % 2 == 0 { "admin " } else { " ADMIN" };
        let _ = crate::api::check_password(&app, name, &format!("wrong-{}", ADMIN_PW.as_str()), &format!("10.7.1.{i}")).await;
    }
    let r = crate::api::check_password(&app, "admin", ADMIN_PW.as_str(), "10.7.2.1").await;
    assert_eq!(r.err().map(|e| e.status()), Some(S::TOO_MANY_REQUESTS), "one lock-out for the name, spaces or not");
}

/// Item 16 F3: the session tells the page the password rules, so the
/// dialogs show the server's minimum, not a hard-coded 8.
#[tokio::test]
async fn the_session_carries_the_password_rules() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    assert_eq!(a.get("/api/session").await.json["password_rules"], json!({ "min": 8, "max": 128 }));
    elevate_pw(&a).await;
    let r = a.post("/api/sign-in-rules", json!({ "password_min_length": 12 })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(a.get("/api/session").await.json["password_rules"]["min"], 12);
}

/// Elevation with the password or the code left out fails like a wrong one,
/// and is audited as failed; the right one still works afterwards.
#[tokio::test]
async fn elevation_without_the_password_or_code_fails() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let failed = |app: &Arc<App>| {
        let e = app.db.audit_list(1, None, "").unwrap().remove(0);
        (e.action, e.result)
    };
    assert_eq!(a.post("/api/elevate", json!({})).await.status, S::UNAUTHORIZED, "no password");
    assert_eq!(failed(&app), ("elevate".to_string(), "failed".to_string()));
    elevate_pw(&a).await;
    let secret = a.post("/api/me/totp/setup", json!({})).await.json["secret"].as_str().unwrap().to_string();
    let now = unix_now();
    assert_eq!(a.post("/api/me/totp/enable", json!({ "code": crate::totp::code_at(&secret, now).unwrap() })).await.status, S::OK);
    assert_eq!(a.post("/api/elevate", json!({})).await.status, S::UNAUTHORIZED, "no code");
    assert_eq!(
        a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status,
        S::UNAUTHORIZED,
        "a password instead of the code"
    );
    assert_eq!(failed(&app), ("elevate".to_string(), "failed".to_string()));
    let good = crate::totp::code_at(&secret, now + 30).unwrap();
    assert_eq!(a.post("/api/elevate", json!({ "code": good })).await.status, S::OK, "the right code still works");
}
