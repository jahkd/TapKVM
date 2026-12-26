//! More of the REST API through the real router: storage locations, USB
//! drives and shares (api/hardware.rs), the Security checks fixes and facts
//! (api/compliance.rs), status, viewers, logs and the audit export
//! (api/status.rs, api/logs.rs), the firewall confirmation (api/firewall.rs)
//! and the keyboard/mouse test, image library and power pins (api/ops.rs).

use super::perms::{elevated_admin, user_in, web};
use super::*;
use crate::netctl::NetdResponse;
use axum::http::StatusCode as S;
use serde_json::json;

fn audit_of(app: &App, action: &str) -> Vec<(String, String)> {
    app.db.audit_list(0, None, action).unwrap().into_iter().filter(|r| r.action == action).map(|r| (r.target, r.result)).collect()
}

async fn get_headers(h: &Http, path: &str) -> (S, axum::http::HeaderMap, Vec<u8>) {
    let mut b = Request::builder().method("GET").uri(path);
    if let Some(c) = &h.cookie {
        b = b.header(header::COOKIE, format!("tapkvm_session={c}"));
    }
    let router = crate::api::router(h.app.clone()).layer(MockConnectInfo(h.ip));
    let resp = router.oneshot(b.body(Body::empty()).unwrap()).await.unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    (status, headers, axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap().to_vec())
}

fn helper(name: &str) -> FakeNetd {
    FakeNetd::start(name, |r| match r["cmd"].as_str() {
        Some("usb_list") => NetdResponse::ok(json!({ "volumes": [{ "uuid": "1234-ABCD", "label": "STICK" }] })),
        Some("usb_add") if r["uuid"] == "dead-beef" => NetdResponse::err("not plugged in"),
        Some("usb_add") => NetdResponse::ok(json!({ "id": "1234abcd" })),
        Some("usb_remove") if r["id"] == "dead" => NetdResponse::err("busy"),
        Some("share_save") if r["share"]["name"] == "flaky" => NetdResponse::err("mounting failed: host down"),
        Some("share_save") if r["share"]["name"] == "refused" => NetdResponse::err("bad options"),
        Some("share_remove") if r["name"] == "stuck" => NetdResponse::err("still in use"),
        Some("compliance_probe") => NetdResponse::ok(json!({
            "hotspot_default_password": false, "backup_recovery": true, "wifi_present": true,
            "fix_results": {
                "ssh_harden": { "at": 100, "ok": true },
                "fail2ban_on": { "at": 200, "ok": false, "error": "apt failed" },
            },
        })),
        Some("firewall_others") => NetdResponse::ok(json!({ "manager": "ufw", "blocked": [{ "port": 443, "proto": "tcp" }] })),
        Some("firewall_status") => NetdResponse::ok(json!({ "active": false, "pending_secs": 0, "backend": "nft" })),
        Some("firewall_apply") => NetdResponse::ok(json!({ "pending_secs": 60 })),
        Some("firewall_confirm") => NetdResponse::err("the change was already undone"),
        Some("ntp_refresh") => NetdResponse::ok(json!({ "changed": true })),
        Some("gpio_list") => NetdResponse::ok(json!({ "chips": [{ "name": "gpiochip0", "lines": 54 }] })),
        Some("gpio_read") => NetdResponse::ok(json!({ "active": true })),
        _ => NetdResponse::ok(json!({})),
    })
}

#[tokio::test]
async fn storage_locations_usb_drives_and_shares() {
    let n = helper("more-usb");
    let (app, _rx, dir) = test_app_netd("more-usb", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let l = a.get("/api/storage/locations").await;
    assert_eq!(l.status, S::OK);
    assert!(l.json["locations"].as_array().unwrap().len() >= 2, "this device and memory at least: {}", l.json);
    // Item 3: "This device" says whether it is the wearing system disk; memory never is.
    let this = l.json["locations"].as_array().unwrap().iter().find(|x| x["id"] == "internal").unwrap().clone();
    assert!(this["wears"].is_boolean() && this["free_bytes"].as_u64().is_some_and(|b| b > 0), "{this}");
    {
        let _w = crate::recording::force_wear(std::path::Path::new(this["path"].as_str().unwrap()));
        let l = a.get("/api/storage/locations").await;
        let by = |id: &str| l.json["locations"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap()["wears"].clone();
        assert_eq!((by("internal"), by("ram")), (serde_json::json!(true), serde_json::json!(false)));
    }
    assert_eq!(a.get("/api/usb").await.json["volumes"][0]["label"], "STICK");
    assert_eq!(a.post("/api/usb", json!({ "uuid": "1234-ABCD" })).await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(a.post("/api/usb", json!({ "uuid": "../../etc" })).await.status, S::BAD_REQUEST);
    assert!(n.sent("usb_add").is_empty(), "a bad id never reaches the helper");
    assert_eq!(a.post("/api/usb", json!({ "uuid": "1234-ABCD" })).await.json["id"], "1234abcd");
    let r = a.post("/api/usb", json!({ "uuid": "dead-beef" })).await;
    assert_eq!((r.status, r.json["error"].as_str()), (S::BAD_REQUEST, Some("not plugged in")));
    assert_eq!(audit_of(&app, "usb.add"), [("dead-beef not plugged in".into(), "failed".into()), ("1234-ABCD".into(), "ok".into())]);
    assert_eq!(a.req("DELETE", "/api/usb/NOT-HEX", None).await.status, S::BAD_REQUEST);
    // A drive recordings or backups go to can't be removed.
    app.db.set_setting("backup.dir", &format!("{}/backups", crate::usb_storage::mount_point("1234abcd"))).unwrap();
    let r = a.req("DELETE", "/api/usb/1234abcd", None).await;
    assert!(r.json["error"].as_str().unwrap().contains("scheduled backups"), "{}", r.json);
    app.db.delete_setting("backup.dir").unwrap();
    assert_eq!(a.req("DELETE", "/api/usb/1234abcd", None).await.status, S::OK);
    assert_eq!(a.req("DELETE", "/api/usb/dead", None).await.status, S::BAD_REQUEST);
    let rows = [("dead", "failed"), ("1234abcd", "ok"), ("1234abcd", "failed")].map(|(t, r)| (t.to_string(), r.to_string()));
    assert_eq!(audit_of(&app, "usb.remove"), rows, "newest first: the refusal while backups go there is the oldest");
    // Shares: a mount that fails now is kept (retried at boot); a refused one is not.
    let share = |name: &str| json!({ "share": { "name": name, "kind": "nfs", "server": "nas.lan", "path": "/export/tapkvm" } });
    assert_eq!(a.post("/api/shares", share("flaky")).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/shares", share("refused")).await.status, S::BAD_REQUEST);
    let names: Vec<String> = crate::api::shares_list(&app).into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["flaky"]);
    assert_eq!(a.req("DELETE", "/api/shares/nothing", None).await.status, S::NOT_FOUND);
    a.post("/api/shares", share("stuck")).await;
    assert_eq!(a.req("DELETE", "/api/shares/stuck", None).await.status, S::BAD_REQUEST);
    assert_eq!(crate::api::shares_list(&app).len(), 2, "still there when the helper couldn't remove it");
    for i in 0..crate::shares::MAX_SHARES {
        a.post("/api/shares", share(&format!("s{i}"))).await;
    }
    let r = a.post("/api/shares", share("onemore")).await;
    assert!(r.json["error"].as_str().unwrap().contains("at most"), "{}", r.json);
    assert!(audit_of(&app, "share.remove").iter().any(|(t, r)| t == "stuck" && r == "failed"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn usb_drives_without_the_helper() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let g = a.get("/api/usb").await;
    assert_eq!((g.json["volumes"].clone(), g.json["note"].as_str()), (json!([]), Some("the system helper is not running")));
    assert_eq!(a.post("/api/usb", json!({ "uuid": "1234-ABCD" })).await.status, S::SERVICE_UNAVAILABLE);
}

/// D53: facts from the helper, background fix results audited once, the
/// other firewall's blocked ports, and the fixes that only change settings
/// or ask the helper.
#[tokio::test]
async fn security_checks_facts_and_fixes() {
    let n = helper("more-comp");
    let (app, _rx, dir) = test_app_netd("more-comp", &n);
    let a = elevated_admin(&app).await;
    let c = a.get("/api/compliance").await;
    assert_eq!(c.status, S::OK);
    assert!(c.json.to_string().contains("ufw"), "the other firewall is reported");
    let mut results = audit_of(&app, "compliance.fix.result");
    results.sort();
    assert_eq!(results, [("fail2ban_on: apt failed".into(), "failed".into()), ("ssh_harden".into(), "ok".into())]);
    a.get("/api/compliance").await;
    assert_eq!(audit_of(&app, "compliance.fix.result").len(), 2, "each result once");
    let fix = |id: &'static str| {
        let a = &a;
        async move { a.post("/api/compliance/fix", json!({ "id": id })).await }
    };
    for (id, key, want) in [
        ("plain_off", crate::plain::KEY_ENABLED, "0"),
        ("ha_control_off", "ha.allow_control", "0"),
        ("terminal_off", "terminal.enabled", "0"),
        ("console_off", "console.enabled", "0"),
        ("admin_page_off", "tunnel.admin_page", "0"),
        ("password_min_raise", "auth.password_min_length", "12"),
        ("media_off", "kvm.media", "0"),
        // Last: from now on this admin (no authenticator) must set one up first.
        ("require_totp_on", "auth.require_totp", "1"),
    ] {
        let r = fix(id).await;
        assert_eq!(r.status, S::OK, "{id}: {}", r.json);
        assert_eq!(app.db.setting(key).unwrap().as_deref(), Some(want), "{id}");
    }
    app.db.set_setting("auth.require_totp", "0").unwrap();
    assert_eq!(fix("ssh_root_keys_only").await.status, S::OK);
    assert_eq!(n.sent("set_ssh_settings")[0]["root_login"], "prohibit-password");
    assert_eq!(fix("clock_sync").await.status, S::OK);
    assert_eq!(n.sent("ntp_refresh")[0]["sync"], true);
    assert_eq!(fix("other_firewall_open").await.status, S::OK);
    assert_eq!(n.sent("firewall_others_open")[0]["ports"], json!([[443, "tcp"]]), "only the ports the check named as blocked");
    assert_eq!(fix("firewall_on").await.status, S::OK);
    assert_eq!(n.sent("firewall_apply")[0]["enabled"], true);
    // Limits longer than the default get shorter, and stricter ones stay.
    let times = |h: &str, idle: &str, elev: &str, days: &str| {
        for (k, v) in [("max_hours", h), ("idle_minutes", idle), ("elevated_minutes", elev), ("app_token_days", days)] {
            app.db.set_setting(&format!("session.{k}"), v).unwrap();
        }
    };
    let d = crate::sessions_cfg::SessionTimes::defaults(&app);
    times("24", "5", "5", "30");
    assert_eq!(fix("session_defaults").await.status, S::OK);
    let now = crate::sessions_cfg::SessionTimes::load(&app);
    assert_eq!((now.max_hours, now.idle_minutes, now.elevated_minutes, now.app_token_days), (d.max_hours, 5, 5, 30));
    times("2", "120", "60", "365");
    assert_eq!(fix("session_defaults").await.status, S::OK);
    let now = crate::sessions_cfg::SessionTimes::load(&app);
    assert_eq!(
        (now.max_hours, now.idle_minutes, now.elevated_minutes, now.app_token_days),
        (2, d.idle_minutes, d.elevated_minutes, d.app_token_days)
    );
    // The system journal on the SD card: the helper sets it, the choice is stored.
    let r = fix("journal_on_sd").await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(app.db.setting("storage.auto").unwrap().as_deref(), Some("0"), "a fixed choice now");
    // The first-run file goes only once the password in it is no longer in use.
    assert_eq!(fix("first_run_file_remove").await.status, S::BAD_REQUEST);
    app.db.set_setting(crate::auth::INIT_USER_KEY, "admin").unwrap();
    app.db.set_setting(crate::auth::INIT_PW_KEY, "an-old-mark").unwrap();
    assert_eq!(fix("first_run_file_remove").await.status, S::OK);
    assert_eq!(n.sent("compliance_fix")[0]["id"], "first_run_file_remove");
    let rows = audit_of(&app, "compliance.fix");
    assert!(rows.iter().any(|(t, r)| t == "first_run_file_remove" && r == "failed"));
    assert!(rows.iter().filter(|(_, r)| r == "ok").count() >= 14, "{rows:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn journal_fix_refused_by_the_helper() {
    let n = FakeNetd::start("more-journal", |_| NetdResponse::err("journald not found"));
    let (app, _rx, dir) = test_app_netd("more-journal", &n);
    let a = elevated_admin(&app).await;
    let r = a.post("/api/compliance/fix", json!({ "id": "journal_on_sd" })).await;
    assert_eq!((r.status, r.json["error"].as_str()), (S::BAD_REQUEST, Some("journald not found")));
    assert_eq!(app.db.setting("storage.auto").unwrap(), None, "nothing stored");
    assert_eq!(audit_of(&app, "compliance.fix"), [("journal_on_sd".into(), "failed".into())]);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn status_viewers_and_logs() {
    let (app, _rx) = test_app();
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    // Signed in without the dashboard permission: only who they are.
    let id = app.db.create_user("reader", &crate::auth::hash_password("reader-password-1").unwrap(), "viewer", "").unwrap();
    app.db.set_user_access(id, &[], &[crate::perm::Perm::LogsView].into()).unwrap();
    let r = web(&app, "reader", "reader-password-1").await;
    let st = r.get("/api/status").await;
    assert_eq!(st.status, S::OK);
    assert!(st.json.get("stream").is_none() && st.json["me"]["user"] == "reader", "{}", st.json);
    assert_eq!(r.get("/api/viewers").await.status, S::FORBIDDEN);
    *app.wifi.lock().unwrap() = json!({ "ssid": "home", "events": [1, 2] });
    let full = a.get("/api/status").await.json;
    assert_eq!(full["wifi"], json!({ "ssid": "home" }), "the helper's events are not shown");
    assert_eq!(a.get("/api/viewers").await.json, json!([]));
    assert_eq!(a.post("/api/viewers/999/kick", json!({})).await.status, S::NOT_FOUND);
    assert_eq!(a.get("/api/system/stats").await.status, S::OK);
    // The event log: filtered list, full download (audited).
    for (lvl, msg) in [("info", "boot done"), ("warn", "wifi weak"), ("error", "capture lost")] {
        app.events.push(crate::events::Event {
            ts: crate::events::now_ms(),
            level: lvl.into(),
            source: "test".into(),
            message: msg.into(),
        });
    }
    let w = r.get("/api/events?level=warn&limit=10").await.json;
    let msgs: Vec<&str> = w.as_array().unwrap().iter().filter_map(|e| e["message"].as_str()).collect();
    assert!(msgs.contains(&"wifi weak") && msgs.contains(&"capture lost") && !msgs.contains(&"boot done"), "{msgs:?}");
    assert_eq!(r.get("/api/events?q=capture").await.json.as_array().unwrap().len(), 1);
    let (s, h, body) = get_headers(&r, "/api/events/download?level=warn").await;
    assert_eq!(s, S::OK);
    assert!(h[header::CONTENT_DISPOSITION].to_str().unwrap().starts_with("attachment; filename=\"tapkvm-log-"));
    let text = String::from_utf8(body).unwrap();
    assert!(text.contains("\twarn\ttest\twifi weak\n") && !text.contains("boot done"), "{text}");
    assert_eq!(audit_of(&app, "logs.download")[0].0, "2 events");
    // The audit trail as CSV, with its check on the first line.
    let (s, h, body) = get_headers(&a, "/api/audit/download").await;
    assert_eq!(s, S::OK);
    assert_eq!(h[header::CONTENT_TYPE], "text/csv; charset=utf-8");
    let csv = String::from_utf8(body).unwrap();
    assert!(csv.starts_with("# TapKVM audit trail: ") && csv.lines().next().unwrap().ends_with("chain VERIFIED"), "{csv}");
    assert!(csv.contains("\"logs.download\""), "{csv}");
    assert_eq!(audit_of(&app, "audit.download").len(), 1);
    assert_eq!(a.get("/api/audit/verify").await.json["ok"], true);
    assert_eq!(a.get("/api/audit?q=logs.download&limit=5").await.json.as_array().unwrap().len(), 1);
    assert_eq!(r.get("/api/audit").await.status, S::FORBIDDEN, "the log is not the audit trail");
}

/// The live log (server-sent events): new events arrive as they happen.
#[tokio::test]
async fn the_live_log_streams_new_events() {
    use futures_util::StreamExt;
    let (app, _rx) = test_app();
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let req = Request::builder()
        .uri("/api/events/live")
        .header(header::COOKIE, format!("tapkvm_session={}", a.cookie.as_deref().unwrap()))
        .body(Body::empty())
        .unwrap();
    let resp = crate::api::router(app.clone()).layer(MockConnectInfo(a.ip)).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), S::OK);
    assert_eq!(resp.headers()[header::CONTENT_TYPE], "text/event-stream");
    let mut body = resp.into_body().into_data_stream();
    let app2 = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        app2.events.push(crate::events::Event { ts: 1, level: "warn".into(), source: "test".into(), message: "live-one".into() });
    });
    let mut seen = String::new();
    while !seen.contains("live-one") {
        let chunk = tokio::time::timeout(Duration::from_secs(5), body.next()).await.expect("an event within 5 s").unwrap().unwrap();
        seen.push_str(&String::from_utf8_lossy(&chunk));
    }
    assert!(seen.starts_with("data: "), "{seen}");
    assert_eq!(Http::new(&app).get("/api/events/live").await.status, S::UNAUTHORIZED);
}

/// A change the helper had already undone can't be kept: said so, audited.
#[tokio::test]
async fn firewall_confirmation_after_the_change_was_undone() {
    let n = helper("more-fw");
    let (app, _rx, dir) = test_app_netd("more-fw", &n);
    let a = elevated_admin(&app).await;
    assert_eq!(a.post("/api/firewall", json!({ "enabled": true, "rules": [] })).await.status, S::OK);
    let c = a.post("/api/firewall/confirm", json!({})).await;
    assert_eq!(c.status, S::BAD_REQUEST, "{}", c.json);
    assert_eq!(audit_of(&app, "firewall.confirm"), [(String::new(), "undone".to_string())]);
    let _ = std::fs::remove_dir_all(dir);
}

/// D72, D74, D134: the adapter test, the image library and the power pins.
#[tokio::test]
async fn keyboard_test_image_library_and_power_pins() {
    let n = helper("more-ops");
    let (app, _rx, dir) = test_app_netd("more-ops", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(a.post_raw("/api/kvm/media/upload?name=rescue.iso", b"ISO").await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/kvm/test", json!({})).await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let t = a.post("/api/kvm/test", json!({})).await;
    assert_eq!((t.status, t.json["adapter"].as_str(), t.json["ok"].as_bool()), (S::OK, Some("gadget"), Some(false)));
    app.db.set_setting("kvm.adapter", "ch9329").unwrap();
    assert_eq!(a.post("/api/kvm/test", json!({})).await.status, S::BAD_REQUEST, "no port chosen");
    app.db.set_setting("kvm.serial_port", "/dev/ttyUSB-tapkvm-test").unwrap();
    let t = a.post("/api/kvm/test", json!({})).await;
    assert_eq!((t.json["adapter"].as_str(), t.json["serial_port"].as_str()), (Some("ch9329"), Some("/dev/ttyUSB-tapkvm-test")));
    // Image library: elevated, named, never overwritten by accident.
    let up = |q: &'static str, body: &'static [u8]| {
        let a = &a;
        async move { a.post_raw(&format!("/api/kvm/media/upload?{q}"), body).await }
    };
    let r = up("name=rescue.iso", b"ISO-1").await;
    assert_eq!((r.status, r.json["bytes"].as_u64()), (S::OK, Some(5)), "{}", r.json);
    let lib = crate::kvm::media::dir(&app.cfg);
    assert_eq!(std::fs::read(lib.join("rescue.iso")).unwrap(), b"ISO-1");
    assert_eq!(up("name=rescue.iso", b"ISO-2").await.status, S::BAD_REQUEST, "exists");
    assert_eq!(up("name=rescue.iso&overwrite=true", b"ISO-2").await.status, S::OK);
    assert_eq!(std::fs::read(lib.join("rescue.iso")).unwrap(), b"ISO-2");
    assert_eq!(up("name=../evil.iso", b"x").await.status, S::BAD_REQUEST);
    let rows = audit_of(&app, "kvm.media_upload");
    assert_eq!(rows.iter().filter(|(_, r)| r == "ok").count(), 2);
    assert!(rows.iter().any(|(t, r)| t == "../evil.iso (1 bytes)" && r == "failed"), "{rows:?}");
    assert_eq!(a.req("DELETE", "/api/kvm/media/images/rescue.iso", None).await.status, S::OK);
    assert!(!lib.join("rescue.iso").exists());
    assert_eq!(a.req("DELETE", "/api/kvm/media/images/rescue.iso", None).await.status, S::BAD_REQUEST);
    assert_eq!(audit_of(&app, "kvm.media_delete"), [("rescue.iso".into(), "ok".into())]);
    // Power pins: the board's lines, and reading an LED line before saving it.
    let g = a.get("/api/power/gpio").await;
    assert_eq!((g.status, g.json["chips"][0]["name"].as_str()), (S::OK, Some("gpiochip0")));
    assert!(g.json["board_defaults"].is_object());
    for bad in [
        json!({ "chip": "gpiochip0", "line": 9999 }),
        json!({ "chip": "/dev/gpiochip0", "line": 4 }),
        json!({ "chip": "gpiochip0", "line": 4, "bias": "sideways" }),
    ] {
        assert_eq!(a.post("/api/power/test-led", bad.clone()).await.status, S::BAD_REQUEST, "{bad}");
    }
    let r = a.post("/api/power/test-led", json!({ "chip": "gpiochip0", "line": 22, "active_low": true, "bias": "pull-up" })).await;
    assert_eq!((r.status, r.json["active"].as_bool()), (S::OK, Some(true)));
    let q = &n.sent("gpio_read")[0];
    assert_eq!((q["line"].as_u64(), q["active_low"].as_bool(), q["bias"].as_str()), (Some(22), Some(true), Some("pull-up")));
    // Operators press buttons but don't rewire.
    user_in(&app, &a, "op", &[crate::perm::OPERATOR.id]).await;
    let op = web(&app, "op", "user-password-1").await;
    assert_eq!(op.get("/api/power/gpio").await.status, S::FORBIDDEN);
    assert_eq!(op.post("/api/kvm/test", json!({})).await.status, S::FORBIDDEN);
    let _ = std::fs::remove_dir_all(dir);
}

/// Devices (D60): renamed, revoked and deleted with an audit line each;
/// nobody touches the devices of an account with more permissions; pairing codes for
/// someone who can use the admin page need elevation.
#[tokio::test]
async fn devices_and_pairing_codes_are_guarded() {
    let (app, _rx) = test_app();
    let mut tv = Http::new(&app);
    assert_eq!(tv.login_device("viewer", VIEWER_PW.as_str(), "tv").await.status, S::OK);
    let mut laptop = Http::new(&app);
    assert_eq!(laptop.login_device("admin", ADMIN_PW.as_str(), "laptop").await.status, S::OK);
    let devs = app.db.list_devices().unwrap();
    let id_of = |n: &str| devs.iter().find(|d| d.name == n).unwrap().id;
    let (tv_id, laptop_id) = (id_of("tv"), id_of("laptop"));
    let a = elevated_admin(&app).await;
    assert_eq!(a.post(&format!("/api/devices/{tv_id}/rename"), json!({ "name": " \n " })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post(&format!("/api/devices/{tv_id}/rename"), json!({ "name": " Kitchen TV " })).await.status, S::OK);
    assert_eq!(app.db.device(tv_id).unwrap().unwrap().name, "Kitchen TV");
    assert_eq!(audit_of(&app, "device.rename"), [("tv of viewer → Kitchen TV".into(), "ok".into())]);
    for (m, p) in [("POST", "/api/devices/999/rename"), ("POST", "/api/devices/999/revoke"), ("DELETE", "/api/devices/999")] {
        let body = (m == "POST").then(|| json!({ "name": "x" }));
        assert_eq!(a.req(m, p, body).await.status, S::NOT_FOUND, "{m} {p}");
    }
    // A user manager handles watch-only accounts' devices, not an admin's.
    user_in(&app, &a, "um", &[crate::perm::USER_MANAGER.id]).await;
    let um = web(&app, "um", "user-password-1").await;
    assert_eq!(um.post(&format!("/api/devices/{laptop_id}/rename"), json!({ "name": "mine now" })).await.status, S::FORBIDDEN);
    assert_eq!(um.req("DELETE", &format!("/api/devices/{laptop_id}"), None).await.status, S::FORBIDDEN);
    assert_eq!(um.req("DELETE", &format!("/api/devices/{tv_id}"), None).await.status, S::OK);
    assert!(app.db.device(tv_id).unwrap().is_none());
    // Also the refused attempt.
    let mut deleted = audit_of(&app, "device.delete");
    let refused = deleted.pop().unwrap();
    assert!(refused.0 == "laptop of admin" && refused.1.starts_with("refused: "), "{refused:?}");
    assert_eq!(deleted, [("Kitchen TV of viewer".into(), "ok".into())]);
    // Pairing codes.
    let admin_id = app.db.user_by_name("admin").unwrap().unwrap().id;
    let viewer_id = app.db.user_by_name("viewer").unwrap().unwrap().id;
    assert_eq!(um.post(&format!("/api/users/{admin_id}/pairing"), json!({})).await.status, S::FORBIDDEN);
    let p = um.post(&format!("/api/users/{viewer_id}/pairing"), json!({})).await;
    assert_eq!(p.status, S::OK, "{}", p.json);
    assert_eq!(p.json["code"].as_str().unwrap().len(), 6);
    assert!(p.json["uri"].as_str().unwrap().starts_with("tapkvm://pair?host=") && p.json["qr_svg"].as_str().unwrap().contains("<svg"));
    assert_eq!(a.post("/api/users/999/pairing", json!({})).await.status, S::NOT_FOUND);
    let plain = web(&app, "admin", ADMIN_PW.as_str()).await;
    let um_id = app.db.user_by_name("um").unwrap().unwrap().id;
    assert_eq!(plain.post(&format!("/api/users/{um_id}/pairing"), json!({})).await.json["code"], "elevation_required");
    assert_eq!(a.post(&format!("/api/users/{um_id}/pairing"), json!({})).await.status, S::OK);
    assert_eq!(audit_of(&app, "pairing.create").len(), 2);
}

/// D62: the unencrypted stream is for apps on the local network only.
#[tokio::test]
async fn the_plain_stream_token_is_for_local_apps_only() {
    let (app, _rx) = test_app();
    app.db.set_setting(crate::plain::KEY_ENABLED, "1").unwrap();
    let mut far = Http::from_ip(&app, "203.0.113.9");
    assert_eq!(far.login_device("viewer", VIEWER_PW.as_str(), "phone").await.status, S::OK);
    let r = far.post("/api/stream/plain-token", json!({})).await;
    assert_eq!(r.status, S::FORBIDDEN);
    assert!(r.json["error"].as_str().unwrap().contains("local network"), "{}", r.json);
}

/// Security review A1: huge sign-in values are refused before any work.
/// With both password-check slots taken for 10 s, a sign-in says "busy"
/// instead of piling up (this test waits those 10 s).
#[tokio::test]
async fn sign_in_refuses_huge_values_and_says_busy() {
    let (app, _rx) = test_app();
    let h = Http::new(&app);
    let long = "x".repeat(65);
    let r = h.post("/api/login", json!({ "username": long, "password": "pw" })).await;
    assert_eq!((r.status, r.json["error"].as_str()), (S::BAD_REQUEST, Some("username or password too long")));
    let r = h.post("/api/login", json!({ "username": "admin", "password": "p".repeat(1025) })).await;
    assert_eq!(r.status, S::BAD_REQUEST);
    let _slots = (app.password_checks.acquire().await.unwrap(), app.password_checks.acquire().await.unwrap());
    let r = h.post("/api/login", json!({ "username": "admin", "password": ADMIN_PW.as_str() })).await;
    assert_eq!(r.status, S::SERVICE_UNAVAILABLE);
    assert!(r.json["error"].as_str().unwrap().contains("busy"), "{}", r.json);
    assert!(audit_of(&app, "login").is_empty(), "neither is a failed guess");
}

/// P-C5 / GC6: paging through the event log and the audit trail with the
/// cursor the page keeps (the last row's `ts:id`, or the audit row's id)
/// gives every row once, also when many rows share a timestamp, for every
/// level and with a search term.
#[tokio::test]
async fn paging_events_and_audit_misses_and_repeats_nothing() {
    let (app, _rx) = test_app();
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let levels = ["info", "warn", "error"];
    let evs: Vec<crate::events::Event> = (0..50)
        .map(|i| crate::events::Event {
            // Clustered: 5 timestamps, 10 rows each.
            ts: 1_000 + i / 10,
            level: levels[(i % 3) as usize].into(),
            source: "gc6".into(),
            message: format!("gc6-{i}{}", if i % 4 == 0 { " needle" } else { "" }),
        })
        .collect();
    app.db.insert_events(&evs).unwrap();
    for (level, q) in [("info", ""), ("warn", ""), ("error", ""), ("info", "needle"), ("warn", "needle")] {
        let mut seen: Vec<String> = vec![];
        let mut cursor: Option<String> = None;
        for _ in 0..40 {
            let mut path = format!("/api/events?level={level}&q={q}&limit=7");
            if let Some(c) = &cursor {
                path.push_str(&format!("&before={c}"));
            }
            let r = a.get(&path).await;
            assert_eq!(r.status, S::OK, "{}", r.json);
            let rows = r.json.as_array().unwrap().clone();
            let Some(last) = rows.last() else { break };
            cursor = Some(match last.get("id") {
                Some(id) => format!("{}:{id}", last["ts"]),
                None => last["ts"].to_string(),
            });
            seen.extend(rows.iter().filter_map(|e| e["message"].as_str()).filter(|m| m.starts_with("gc6-")).map(String::from));
        }
        let rank = |l: &str| levels.iter().position(|x| *x == l).unwrap();
        let mut want: Vec<String> =
            evs.iter().filter(|e| rank(&e.level) >= rank(level) && e.message.contains(q)).map(|e| e.message.clone()).collect();
        let mut got = seen.clone();
        got.sort();
        got.dedup();
        assert_eq!(got.len(), seen.len(), "{level} {q:?}: rows repeated: {seen:?}");
        want.sort();
        assert_eq!(got, want, "{level} {q:?}: every row once");
    }
    // A plain timestamp still works: everything older than it.
    let r = a.get("/api/events?level=info&limit=100&before=1002").await;
    assert!(r.json.as_array().unwrap().iter().all(|e| e["ts"].as_i64().unwrap() < 1002), "{}", r.json);
    assert_eq!(a.get("/api/events?before=x:y").await.status, S::BAD_REQUEST);

    // The audit trail pages by id: same promise, timestamps clustered too.
    for i in 0..50 {
        app.db.audit("gc6", "", "gc6.action", &format!("t{i}{}", if i % 4 == 0 { " needle" } else { "" }), "ok").unwrap();
    }
    app.db.exec_raw("UPDATE audit SET ts = 2000 + id % 3 WHERE actor = 'gc6'").unwrap();
    for q in ["gc6", "needle"] {
        let mut seen: Vec<String> = vec![];
        let mut before: Option<i64> = None;
        for _ in 0..40 {
            let path = format!("/api/audit?q={q}&limit=7{}", before.map(|b| format!("&before={b}")).unwrap_or_default());
            let r = a.get(&path).await;
            let rows = r.json.as_array().unwrap().clone();
            let Some(last) = rows.last() else { break };
            before = last["id"].as_i64();
            seen.extend(rows.iter().filter(|x| x["actor"] == "gc6").filter_map(|x| x["target"].as_str()).map(String::from));
        }
        let n = seen.len();
        seen.sort();
        seen.dedup();
        assert_eq!((seen.len(), n), (if q == "gc6" { 50 } else { 13 }, seen.len()), "{q}: every audit row once");
    }
}

/// P-C8: the reason for an accepted risk is counted in characters (not
/// bytes) and a line break becomes a space, the same rule as the page.
#[tokio::test]
async fn accepted_risk_reasons_count_characters_and_stay_on_one_line() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let acc = |note: String| json!({ "id": "SSH-7408", "accept": true, "note": note });
    let r = a.post("/api/compliance/lynis", acc("LAN only,\nkeys\tonly".into())).await;
    assert_eq!(r.status, S::OK, "a line break is fine: {}", r.json);
    assert_eq!(a.get("/api/compliance/lynis").await.json["accepted"]["SSH-7408"]["note"], "LAN only, keys only", "stored on one line");
    assert_eq!(a.post("/api/compliance/lynis", acc("é".repeat(300))).await.status, S::OK, "300 characters, 600 bytes");
    assert_eq!(a.post("/api/compliance/lynis", acc("é".repeat(301))).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/compliance/lynis", acc("abcd".into())).await.status, S::BAD_REQUEST, "4 characters");
    assert_eq!(a.post("/api/compliance/lynis", acc("ab\u{7}cde".into())).await.status, S::BAD_REQUEST, "other control characters");
}

/// P-C19: without `report` the helper is asked for no particular scan, and
/// its choice (the newest) is what the page gets as `selected`.
#[tokio::test]
async fn the_lynis_page_defaults_to_the_newest_scan() {
    let n = FakeNetd::start("lynis-newest", |r| match r["cmd"].as_str() {
        Some("lynis_report") => {
            let sel = r["id"].as_i64().unwrap_or(1_800_000_300);
            NetdResponse::ok(
                json!({ "installed": true, "running": false, "selected": sel, "history": [{ "id": 1_800_000_300 }, { "id": 1_800_000_100 }] }),
            )
        }
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("lynis-newest", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let r = a.get("/api/lynis").await;
    assert_eq!(r.json["selected"], r.json["history"][0]["id"], "{}", r.json);
    assert!(n.sent("lynis_report")[0]["id"].is_null(), "no scan asked for");
    let r = a.get("/api/lynis?report=1800000100").await;
    assert_eq!(r.json["selected"], 1_800_000_100);
    let _ = std::fs::remove_dir_all(dir);
}

/// P-C20: the audit CSV can't start a formula in a spreadsheet: a field
/// beginning with = + - @ tab or CR gets a leading ' (inside its quotes).
#[tokio::test]
async fn the_audit_csv_is_safe_for_spreadsheets() {
    let (app, _rx) = test_app();
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    app.db.audit("=cmd|' /C calc'!A0", "", "file.upload", "=HYPERLINK(\"x\")", "ok").unwrap();
    app.db.audit("admin", "", "note", "-2+3", "@SUM(A1)").unwrap();
    let r = a.get("/api/audit/download").await;
    assert_eq!(r.status, S::OK);
    let body = r.body.clone();
    let text = String::from_utf8_lossy(&body);
    assert!(text.contains(r#","'=HYPERLINK(""x"")","#), "{text}");
    assert!(text.contains(r#""'=cmd|' /C calc'!A0""#), "{text}");
    assert!(text.contains(r#""'-2+3","'@SUM(A1)""#), "{text}");
    assert!(text.contains(r#","file.upload","#) || text.contains(r#""file.upload""#), "plain fields stay as they are");
}

/// P-B6: recordings and scheduled backups never go to a network share that
/// isn't mounted (its mount point would be a folder on the system disk), and
/// the disk-wear question is never asked for one; a share that isn't set up
/// here is refused too.
#[tokio::test]
async fn recordings_and_backups_refuse_a_share_that_is_not_mounted() {
    let (app, _rx) = test_app();
    app.hub.set_video_config(Some(tapkvm_proto::VideoConfig {
        codec: "avc1.640028".into(),
        width: 1280,
        height: 720,
        fps: 30,
        bitrate_kbps: 2000,
        level: 3,
    }));
    let share = json!([{ "name": "nas", "kind": "nfs", "server": "nas.lan", "path": "/export/tapkvm" }]);
    app.db.set_setting("shares.list", &share.to_string()).unwrap();
    let a = elevated_admin(&app).await;
    let dir = "/mnt/tapkvm/nas/tapkvm/recordings";
    {
        // Even where the system disk wears: "not mounted", not the wear question.
        let _w = crate::recording::force_wear(std::path::Path::new(dir));
        let r = a.post("/api/recording/start", json!({ "dir": dir })).await;
        assert_eq!(r.status, S::BAD_REQUEST, "{}", r.json);
        assert_eq!(r.json["error"], "nas is not mounted");
    }
    assert!(!app.recorder.status.lock().unwrap().active);
    let r = a.post("/api/backup/schedule", json!({ "schedule": "daily", "dir": "/mnt/tapkvm/nas/tapkvm/backups", "keep": 7 })).await;
    assert_eq!((r.status, r.json["error"].as_str()), (S::BAD_REQUEST, Some("nas is not mounted")), "{}", r.json);
    assert_eq!(app.db.setting("backup.dir").unwrap(), None, "nothing saved");
    let r = a.post("/api/recording/start", json!({ "dir": "/mnt/tapkvm/ghost/tapkvm" })).await;
    assert!(r.json["error"].as_str().unwrap_or("").contains("ghost is not a network share set up here"), "{}", r.json);
}

/// P-B7: a share that recordings or scheduled backups are set to use, or that
/// a recording is writing to, can't be removed (like a USB drive); the root
/// helper is not asked.
#[tokio::test]
async fn a_share_in_use_is_not_removed() {
    let n = FakeNetd::start("share-in-use", |_| NetdResponse::ok(json!({ "removed": "nas" })));
    let (app, _rx, dir) = test_app_netd("share-in-use", &n);
    let share = json!([{ "name": "nas", "kind": "nfs", "server": "nas.lan", "path": "/export/tapkvm" }]);
    app.db.set_setting("shares.list", &share.to_string()).unwrap();
    let a = elevated_admin(&app).await;
    for (key, what) in [("backup.dir", "scheduled backups"), ("recording.dir", "recordings")] {
        app.db.set_setting(key, "/mnt/tapkvm/nas/tapkvm").unwrap();
        let r = a.req("DELETE", "/api/shares/nas", None).await;
        assert_eq!(r.status, S::BAD_REQUEST, "{}", r.json);
        assert!(r.json["error"].as_str().unwrap().contains(what), "{key}: {}", r.json);
        app.db.delete_setting(key).unwrap();
    }
    {
        let mut st = app.recorder.status.lock().unwrap();
        st.active = true;
        st.dir = Some("/mnt/tapkvm/nas/rec".into());
    }
    let r = a.req("DELETE", "/api/shares/nas", None).await;
    assert!(r.json["error"].as_str().unwrap_or("").contains("a recording is running there"), "{}", r.json);
    assert!(n.sent("share_remove").is_empty(), "the helper was not asked");
    assert_eq!(crate::api::shares_list(&app).len(), 1);
    app.recorder.status.lock().unwrap().active = false;
    assert_eq!(a.req("DELETE", "/api/shares/nas", None).await.status, S::OK);
    assert_eq!(n.sent("share_remove").len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

/// The hotspot password Fix while the hotspot runs: the restart would cut the
/// page off before it shows the only copy, so the Fix refuses.
#[tokio::test]
async fn the_hotspot_password_fix_refuses_while_the_hotspot_runs() {
    let n = FakeNetd::start("hs-fix-on", |r| match r["cmd"].as_str() {
        Some("status") => NetdResponse::ok(json!({ "mode": "hotspot" })),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("hs-fix-on", &n);
    let a = elevated_admin(&app).await;
    let r = a.post("/api/compliance/fix", json!({ "id": "hotspot_password_new" })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{}", r.json);
    assert!(r.json["error"].as_str().unwrap().contains("Settings → Network → Setup hotspot"), "{}", r.json);
    assert!(n.sent("set_hotspot").is_empty(), "the password stays as it is");
    assert_eq!(audit_of(&app, "compliance.fix"), [("hotspot_password_new".into(), "failed".into())]);
    let _ = std::fs::remove_dir_all(dir);
}

/// Nothing blocked any more: the Fix adds no rule.
#[tokio::test]
async fn the_other_firewall_fix_opens_nothing_when_nothing_is_blocked() {
    let n = FakeNetd::start("fw-none", |r| match r["cmd"].as_str() {
        Some("firewall_others") => NetdResponse::ok(json!({ "manager": "ufw", "blocked": [] })),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("fw-none", &n);
    let a = elevated_admin(&app).await;
    let r = a.post("/api/compliance/fix", json!({ "id": "other_firewall_open" })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert!(n.sent("firewall_others_open").is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// With the authenticator rule on, an administrator without one cannot open
/// the page over the internet, so the check does not name that account.
#[tokio::test]
async fn the_remote_access_check_knows_the_authenticator_rule() {
    let (app, _rx) = test_app();
    app.db.set_setting(crate::tunnel::KEY_ENABLED, "1").unwrap();
    app.db.set_setting(crate::tunnel::KEY_ADMIN_PAGE, "1").unwrap();
    let check = async || {
        let f = crate::api::compliance_facts(&app).await;
        assert!(f.remote_access && f.remote_page);
        crate::compliance::evaluate(&f).into_iter().find(|c| c.id == "remote_access").unwrap()
    };
    let c = check().await;
    assert_eq!(c.status, crate::compliance::Status::Fail);
    assert!(c.detail.contains("admin"), "{}", c.detail);
    app.db.set_setting("auth.require_totp", "1").unwrap();
    let c = check().await;
    assert_eq!((c.status, c.fix), (crate::compliance::Status::Pass, None), "{}", c.detail);
}

/// A delete that is refused because the thing is in use is in the audit
/// trail, like a delete that failed.
#[tokio::test]
async fn refused_deletes_are_audited() {
    let n = helper("more-refused");
    let (app, _rx, dir) = test_app_netd("more-refused", &n);
    let a = elevated_admin(&app).await;
    let one = |action: &str, target: &str, why: &str| {
        let rows = audit_of(&app, action);
        assert_eq!(rows.len(), 1, "{action}: {rows:?}");
        assert!(rows[0].0 == target && rows[0].1.contains(why), "{action}: {rows:?}");
    };
    // A drive and a share that backups go to.
    let backups = |at: String| app.db.set_setting("backup.dir", &format!("{at}/backups")).unwrap();
    backups(crate::usb_storage::mount_point("1234abcd"));
    assert_eq!(a.req("DELETE", "/api/usb/1234abcd", None).await.status, S::BAD_REQUEST);
    one("usb.remove", "1234abcd", "failed");
    let share = json!({ "share": { "name": "nas", "kind": "nfs", "server": "nas.example", "path": "/export" } });
    assert_eq!(a.post("/api/shares", share).await.status, S::OK);
    backups("/mnt/tapkvm/nas".into());
    assert_eq!(a.req("DELETE", "/api/shares/nas", None).await.status, S::BAD_REQUEST);
    one("share.remove", "nas", "failed");
    assert!(n.sent("usb_remove").is_empty() && n.sent("share_remove").is_empty());
    // The recording that runs.
    app.recorder.status.lock().unwrap().file = Some("tapkvm-1.mkv".into());
    assert_eq!(a.post("/api/recording/delete", json!({ "name": "tapkvm-1.mkv" })).await.status, S::BAD_REQUEST);
    app.recorder.status.lock().unwrap().file = None;
    one("recording.delete", "tapkvm-1.mkv", "stop the recording first");
    // The image in the drive.
    let media = crate::kvm::media::dir(&app.cfg);
    std::fs::create_dir_all(&media).unwrap();
    std::fs::write(media.join("a.iso"), b"iso").unwrap();
    let gadget = dir.join("gadget");
    let lun = gadget.join("functions").join(crate::kvm::media::FUNCTION).join("lun.0");
    std::fs::create_dir_all(&lun).unwrap();
    std::fs::write(lun.join("file"), format!("{}\n", media.join("a.iso").display())).unwrap();
    crate::api::ops::TEST_GADGET.with(|t| *t.borrow_mut() = Some(gadget));
    let r = a.req("DELETE", "/api/kvm/media/images/a.iso", None).await;
    crate::api::ops::TEST_GADGET.with(|t| *t.borrow_mut() = None);
    assert_eq!(r.status, S::BAD_REQUEST);
    one("kvm.media_delete", "a.iso", "in the drive");
    assert!(media.join("a.iso").exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// The entry names the drive as the page does. A drive that the root helper
/// did not answer for is audited too.
#[tokio::test]
async fn a_removed_usb_drive_is_named_in_the_audit_trail() {
    let n = FakeNetd::start("more-usbname", |r| match r["id"].as_str() {
        Some("1234abcd") => NetdResponse::ok(json!({ "removed": "1234abcd", "label": "FILMS", "uuid": "1234-ABCD" })),
        _ => NetdResponse::ok(json!({ "removed": "x", "label": "", "uuid": "" })),
    });
    let (app, _rx, dir) = test_app_netd("more-usbname", &n);
    let a = elevated_admin(&app).await;
    assert_eq!(a.req("DELETE", "/api/usb/1234abcd", None).await.status, S::OK);
    assert_eq!(a.req("DELETE", "/api/usb/beef", None).await.status, S::OK);
    let rows = audit_of(&app, "usb.remove");
    assert_eq!(rows, [("beef".into(), "ok".into()), ("FILMS (1234-ABCD)".into(), "ok".into())]);
    let _ = std::fs::remove_dir_all(dir);
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    assert_eq!(a.req("DELETE", "/api/usb/beef", None).await.status, S::SERVICE_UNAVAILABLE);
    assert_eq!(audit_of(&app, "usb.remove"), [("beef".into(), "failed".into())]);
}
