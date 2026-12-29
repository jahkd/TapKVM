//! The root-helper pages through the real router against a fake helper:
//! Wi-Fi and hotspot, reboot/restart/save, diagnostics, restore from an
//! upload, SSH keys and settings, Linux users and the file manager. Each:
//! the success path with what reaches the helper and the audit trail, the
//! permission or elevation refusal, and bad input.

use super::perms::{elevated_admin, user_in, web};
use super::*;
use crate::netctl::NetdResponse;
use axum::http::StatusCode as S;
use serde_json::json;

fn helper(name: &str) -> FakeNetd {
    FakeNetd::start(name, |r| match r["cmd"].as_str() {
        Some("status") => NetdResponse::ok(json!({ "mode": "client", "ssid": "home", "events": [{ "seq": 1, "message": "x" }] })),
        Some("scan") => NetdResponse::ok(json!({ "networks": [{ "ssid": "home", "signal": 70 }] })),
        Some("linux_users") => NetdResponse::ok(json!({ "users": [{ "name": "pi", "uid": 1000 }] })),
        Some("ssh_keys") => NetdResponse::ok(json!({ "keys": [{ "fingerprint": "SHA256:abc" }], "raw": "ssh-ed25519 AAAAC3 pi@laptop\n" })),
        Some("download") if r["path"].as_str().is_some_and(|p| p.contains("missing")) => NetdResponse::err("no such file"),
        Some("download") => NetdResponse::ok(json!({ "name": "notes.txt" })),
        Some("diagnostics") => NetdResponse::ok(json!({ "name": "tapkvm-diagnostics.tar.gz" })),
        Some("restore") => NetdResponse::ok(json!({ "token": "t9", "report": { "version": "1.0.13" } })),
        Some("upload") if r["path"].as_str().is_some_and(|p| p.starts_with("/proc")) => NetdResponse::err("read-only place"),
        Some("list_dir") => NetdResponse::ok(json!({ "path": r["path"], "entries": [{ "name": "a.txt", "dir": false }] })),
        Some("connect") if r["ssid"] == "bad" => NetdResponse::err("wrong password"),
        _ => NetdResponse::ok(json!({})),
    })
}

fn audit_of(app: &App, action: &str) -> Vec<(String, String)> {
    app.db.audit_list(0, None, action).unwrap().into_iter().filter(|r| r.action == action).map(|r| (r.target, r.result)).collect()
}

/// A raw body with extra headers, optionally without Content-Length.
async fn raw(h: &Http, path: &str, bytes: &[u8], headers: &[(&str, &str)], length: bool) -> Resp {
    let mut b = Request::builder().method("POST").uri(path);
    if let Some(c) = &h.cookie {
        b = b.header(header::COOKIE, format!("tapkvm_session={c}"));
    }
    if let Some(c) = &h.csrf {
        b = b.header("x-csrf-token", c);
    }
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    if length {
        b = b.header(header::CONTENT_LENGTH, bytes.len());
    }
    let req = b.header(header::CONTENT_TYPE, "application/octet-stream").body(Body::from(bytes.to_vec())).unwrap();
    let router = crate::api::router(h.app.clone()).layer(MockConnectInfo(h.ip));
    let resp = router.oneshot(req).await.unwrap();
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap().to_vec();
    Resp { status, json: serde_json::from_slice(&body).unwrap_or(Value::Null), set_cookie: None, body, headers: Default::default() }
}

/// A GET that keeps the response headers (downloads).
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

#[tokio::test]
async fn wifi_and_hotspot_go_to_the_helper_and_are_audited() {
    let n = helper("sys-wifi");
    let (app, _rx, dir) = test_app_netd("sys-wifi", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let st = a.get("/api/wifi").await;
    assert_eq!((st.status, st.json["ssid"].as_str()), (S::OK, Some("home")));
    assert!(st.json.get("events").is_none(), "the helper's event queue is not for the page: {}", st.json);
    assert_eq!(a.post("/api/wifi/scan", json!({})).await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(a.post("/api/wifi/scan", json!({})).await.json["networks"][0]["ssid"], "home");
    assert_eq!(a.post("/api/wifi/connect", json!({ "ssid": "cafe", "password": "latte-latte" })).await.status, S::OK);
    let sent = n.sent("connect");
    assert_eq!((sent[0]["ssid"].as_str(), sent[0]["password"].as_str()), (Some("cafe"), Some("latte-latte")));
    let r = a.post("/api/wifi/connect", json!({ "ssid": "bad", "password": "nope-nope" })).await;
    assert_eq!((r.status, r.json["error"].as_str()), (S::BAD_REQUEST, Some("wrong password")));
    assert_eq!(audit_of(&app, "wifi.connect"), [("bad".into(), "wrong password".into()), ("cafe".into(), "ok".into())]);
    assert!(!app.db.audit_list(0, None, "").unwrap().iter().any(|r| r.target.contains("latte")), "never the Wi-Fi password");
    assert_eq!(a.post("/api/wifi/forget", json!({ "ssid": "cafe" })).await.status, S::OK);
    assert_eq!(n.sent("forget")[0]["ssid"], "cafe");
    assert_eq!(a.post("/api/hotspot", json!({ "password": "", "ssid": "TapKVM-Desk" })).await.status, S::OK);
    let h = &n.sent("set_hotspot")[0];
    assert_eq!((h["password"].clone(), h["ssid"].clone()), (json!(null), json!("TapKVM-Desk")), "an empty password is not sent");
    assert_eq!(a.post("/api/hotspot/start", json!({})).await.status, S::OK);
    assert_eq!(a.post("/api/hotspot/stop", json!({})).await.status, S::OK);
    assert_eq!((n.sent("start_hotspot").len(), n.sent("stop_hotspot").len()), (1, 1));
    // D220: the radios.
    assert_eq!(a.post("/api/network/radio", json!({ "wifi": "hotspot" })).await.status, S::OK);
    assert_eq!(a.post("/api/network/radio", json!({ "bluetooth": false })).await.status, S::OK);
    let sent = n.sent("set_radio");
    assert_eq!((sent[0]["wifi"].clone(), sent[1]["bluetooth"].clone()), (json!("hotspot"), json!(false)));
    for wrong in [json!({}), json!({ "wifi": "off", "bluetooth": true }), json!({ "wifi": "maybe" })] {
        assert!(a.post("/api/network/radio", wrong).await.status.is_client_error());
    }
    let trail = audit_of(&app, "wifi.radio");
    assert_eq!(trail, [("bluetooth: off".into(), "ok".into()), ("wifi: only for the setup hotspot".into(), "ok".into())]);
    // The same from the command line (`admin radio`), with its own entries. A look changes nothing.
    use crate::control::{Ctl, execute};
    let cli = |wifi, bluetooth| execute(&app.db, Some(&app), Ctl::Radio { wifi, bluetooth });
    cli(None, None).await.unwrap();
    assert_eq!(n.sent("set_radio").len(), 2);
    cli(Some(crate::netd_compliance::WifiChoice::On), None).await.unwrap();
    assert!(cli(Some(crate::netd_compliance::WifiChoice::Off), Some(true)).await.is_err(), "one at a time");
    assert_eq!(n.sent("set_radio").last().unwrap()["wifi"], "on");
    assert_eq!(audit_of(&app, "wifi.radio").len(), 3);
    for act in ["wifi.forget", "hotspot.settings", "hotspot.start", "hotspot.stop"] {
        assert_eq!(audit_of(&app, act).len(), 1, "{act}");
    }
    // Missing body fields are refused before the helper is asked.
    assert!(a.post("/api/wifi/connect", json!({})).await.status.is_client_error());
    // Read-only accounts see the status but change nothing.
    let admin = elevated_admin(&app).await;
    user_in(&app, &admin, "aud", &[crate::perm::AUDITOR.id]).await;
    let aud = web(&app, "aud", "user-password-1").await;
    assert_eq!(aud.get("/api/wifi").await.status, S::OK);
    assert_eq!(aud.post("/api/wifi/scan", json!({})).await.status, S::FORBIDDEN);
    assert_eq!(aud.post("/api/hotspot/start", json!({})).await.status, S::FORBIDDEN);
    assert_eq!(n.sent("start_hotspot").len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

/// D142: a reboot or restart from the admin page puts the request in the
/// audit trail and saves it, with the event log and everything else, to the
/// card before the root helper is asked; when the save fails, nothing is asked.
#[tokio::test]
async fn reboot_and_restart_are_saved_to_the_card_before_they_start() {
    let n = helper("sys-saved");
    let dir = crate::testtmp::dir("appn-sys-saved");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket = n.path.to_string_lossy().into_owned();
    cfg.server.data_dir = dir.clone();
    let file = dir.join("tapkvm.db");
    let (app, _rx) = test_app_with_db(cfg, crate::db::Db::open(&file).unwrap());
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    // What the card holds, read the way the next start would.
    let on_card = || {
        let copy = dir.join("copy.db");
        std::fs::copy(&file, &copy).unwrap();
        let db = crate::db::Db::open(&copy).unwrap();
        let audit: Vec<(String, String)> = db.audit_list(100, None, "").unwrap().into_iter().map(|e| (e.action, e.result)).collect();
        let events = format!("{:?}", db.query_events("info", "", 100, None).unwrap());
        (audit, events)
    };
    for (path, action, req) in
        [("/api/system/reboot", "system.reboot", "reboot"), ("/api/system/restart", "system.restart", "restart_server")]
    {
        app.events.push(crate::events::Event {
            ts: crate::events::now_ms(),
            level: "info".into(),
            source: "test".into(),
            message: format!("just before the {req}"),
        });
        assert_eq!(a.post(path, json!({})).await.status, S::OK);
        assert_eq!(n.sent(req).len(), 1);
        let (audit, events) = on_card();
        assert!(
            audit.contains(&(action.to_string(), "requested. Saving to the system disk first".to_string())),
            "{action} not on the card: {audit:?}"
        );
        assert!(events.contains(&format!("just before the {req}")), "the event log was not saved first: {events}");
    }
    // The disk is gone: asked first (D142 accepted risk), the helper not asked.
    std::fs::remove_dir_all(&dir).unwrap();
    let r = a.post("/api/system/reboot", json!({})).await;
    assert_eq!(r.status, S::CONFLICT, "{}", r.json);
    assert_eq!((r.json["code"].as_str(), r.json["risk"].as_str()), (Some("risk_required"), Some("reboot.unsaved")));
    assert!(r.json["reason"].as_str().unwrap().contains("Could not save to the system disk first"), "{}", r.json);
    assert_eq!(n.sent("reboot").len(), 1, "no second reboot asked for");
    let rows: Vec<String> = audit_of(&app, "system.reboot").into_iter().map(|(_, result)| result).collect();
    assert!(rows[0].starts_with("not saved to the system disk"), "newest first: {rows:?}");
    // Reboot anyway: exactly one more reboot, the acceptance audited.
    let r = a.post("/api/system/reboot", json!({ "risk_ack": "reboot.unsaved" })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(n.sent("reboot").len(), 2);
    assert_eq!(audit_of(&app, "risk.accepted").len(), 1);
    // Asked again the next time: never remembered.
    assert_eq!(a.post("/api/system/reboot", json!({})).await.status, S::CONFLICT);
    assert_eq!(n.sent("reboot").len(), 2);
    assert!(app.db.setting("risk.reboot.unsaved").unwrap().is_none());
}

/// P-B4: the restart jobs save like *Reboot device*. A scheduled restart
/// notes the run and saves it, with the event log, to the system disk before
/// the helper is asked, and never restarts after a failed save (the run is
/// recorded failed with the reason); Run now asks to accept the risk, as the
/// reboot button does.
#[tokio::test]
async fn restart_jobs_save_to_the_disk_first_and_never_restart_unsaved() {
    crate::jobs::TEST_UPTIME.store(86_400, std::sync::atomic::Ordering::Relaxed);
    let n = helper("sys-jobsaved");
    let dir = crate::testtmp::dir("appn-sys-jobsaved");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket = n.path.to_string_lossy().into_owned();
    cfg.server.data_dir = dir.clone();
    let file = dir.join("tapkvm.db");
    let (app, _rx) = test_app_with_db(cfg, crate::db::Db::open(&file).unwrap());
    let on_card = || {
        let copy = dir.join("copy.db");
        std::fs::copy(&file, &copy).unwrap();
        let db = crate::db::Db::open(&copy).unwrap();
        let audit: Vec<(String, String)> = db.audit_list(100, None, "").unwrap().into_iter().map(|e| (e.action, e.result)).collect();
        let events = format!("{:?}", db.query_events("info", "", 100, None).unwrap());
        (audit, events, db.setting(&format!("job.{}.last", "reboot_daily")).unwrap())
    };
    app.events.push(crate::events::Event {
        ts: crate::events::now_ms(),
        level: "info".into(),
        source: "test".into(),
        message: "just before the scheduled restart".into(),
    });
    let r = crate::jobs::run(&app, "reboot_daily", "schedule").await;
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(n.sent("reboot").len(), 1);
    let (audit, events, last) = on_card();
    assert!(audit.iter().any(|(a, r)| a == "system.reboot" && r.starts_with("requested")), "the restart is on the disk: {audit:?}");
    assert!(events.contains("just before the scheduled restart"), "the event log was saved first: {events}");
    assert!(last.is_some(), "the run was noted on the disk before the restart");
    // The disk is gone: no restart, the run recorded failed with the reason.
    std::fs::remove_dir_all(&dir).unwrap();
    let r = crate::jobs::run(&app, "reboot_daily", "schedule").await;
    assert!(r.as_ref().is_err_and(|e| e.contains("not saved to the system disk")), "{r:?}");
    assert_eq!(n.sent("reboot").len(), 1, "never restarted unsaved");
    let j = crate::jobs::view(&app, crate::jobs::find("reboot_daily").unwrap());
    assert_eq!(j["ok"], false, "{j}");
    assert!(j["result"].as_str().unwrap().contains("not saved to the system disk"), "{j}");
    // Run now follows the reboot button: asked to accept the risk, then once.
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let r = a.post("/api/jobs/reboot_daily/run", json!({})).await;
    assert_eq!(r.status, S::CONFLICT, "{}", r.json);
    assert_eq!(r.json["risk"], "reboot.unsaved");
    assert_eq!(n.sent("reboot").len(), 1, "nothing asked of the helper");
    // An oversized body accepts nothing (bounded_json), even with the right risk in it.
    let big = json!({ "risk_ack": "reboot.unsaved", "pad": "x".repeat(crate::bounded_json::SMALL_BODY) });
    let r = a.post("/api/jobs/reboot_daily/run", big).await;
    assert_eq!((r.status, r.json["risk"].as_str()), (S::CONFLICT, Some("reboot.unsaved")), "{}", r.json);
    assert_eq!(n.sent("reboot").len(), 1, "nothing asked of the helper");
    let r = a.post("/api/jobs/reboot_daily/run", json!({ "risk_ack": "reboot.unsaved" })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    eventually("the restart asked for", 10, || n.sent("reboot").len() == 2).await;
}

/// D197: the helper refuses a restart during the system updates, the page asks,
/// and the accepted answer goes out as the other request.
#[tokio::test]
async fn a_reboot_during_system_updates_is_an_accepted_risk() {
    let n = FakeNetd::start("sys-updates", |r| match r["cmd"].as_str() {
        Some("reboot") => NetdResponse::err("[reboot.updates] The system updates are running."),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, _dir) = test_app_netd("sys-updates", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let r = a.post("/api/system/reboot", json!({})).await;
    assert_eq!((r.status, r.json["risk"].as_str()), (S::CONFLICT, Some("reboot.updates")), "{}", r.json);
    assert!(n.sent("reboot_during_updates").is_empty());
    assert_eq!(a.post("/api/system/reboot", json!({ "risk_ack": "reboot.updates" })).await.status, S::OK);
    assert_eq!((n.sent("reboot").len(), n.sent("reboot_during_updates").len()), (1, 1));
    assert_eq!(audit_of(&app, "risk.accepted").len(), 1);
}

/// The save fails while the system updates run: two questions, and one request
/// that answers both.
#[tokio::test]
async fn a_reboot_with_two_risks_takes_both_answers() {
    let n = FakeNetd::start("sys-two", |r| match r["cmd"].as_str() {
        Some("reboot") => NetdResponse::err("[reboot.updates] The system updates are running."),
        _ => NetdResponse::ok(json!({})),
    });
    let dir = crate::testtmp::dir("appn-sys-two");
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket = n.path.to_string_lossy().into_owned();
    cfg.server.data_dir = dir.clone();
    let (app, _rx) = test_app_with_db(cfg, crate::db::Db::open(&dir.join("tapkvm.db")).unwrap());
    let a = elevated_admin(&app).await;
    std::fs::remove_dir_all(&dir).unwrap();
    let ask = async |acks: &str| {
        let r = a.post("/api/system/reboot", json!({ "risk_ack": acks })).await;
        (r.status, r.json["risk"].as_str().unwrap_or("").to_string())
    };
    assert_eq!(ask("").await, (S::CONFLICT, "reboot.unsaved".into()));
    assert_eq!(ask("reboot.unsaved").await, (S::CONFLICT, "reboot.updates".into()));
    assert_eq!(ask("reboot.updates").await, (S::CONFLICT, "reboot.unsaved".into()), "one answer is not the other");
    assert!(n.sent("reboot_during_updates").is_empty());
    assert_eq!(ask("reboot.unsaved,reboot.updates").await, (S::OK, "".into()));
    assert_eq!(n.sent("reboot_during_updates").len(), 1);
}

#[tokio::test]
async fn reboot_restart_save_and_diagnostics() {
    let n = helper("sys-power");
    let (app, _rx, dir) = test_app_netd("sys-power", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(a.post("/api/system/reboot", json!({})).await.json["code"], "elevation_required");
    assert!(n.sent("reboot").is_empty());
    let r = a.post("/api/system/flush", json!({})).await;
    assert_eq!((r.status, r.json.clone()), (S::OK, json!("NoFile")), "an in-memory database has nothing to write");
    assert_eq!(audit_of(&app, "db.flush").len(), 1);
    assert_eq!(app.storage.lock().unwrap().flushes, 0);
    let (st, _, _) = get_headers(&a, "/api/system/diagnostics").await;
    assert_eq!(st, S::FORBIDDEN, "diagnostics need elevation");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(a.post("/api/system/reboot", json!({})).await.status, S::OK);
    assert_eq!(a.post("/api/system/restart", json!({})).await.status, S::OK);
    assert_eq!((n.sent("reboot").len(), n.sent("restart_server").len()), (1, 1));
    assert_eq!((audit_of(&app, "system.reboot").len(), audit_of(&app, "system.restart").len()), (1, 1));
    app.events.push(crate::events::Event {
        ts: crate::events::now_ms(),
        level: "warn".into(),
        source: "test".into(),
        message: "diag-line".into(),
    });
    let (st, h, _) = get_headers(&a, "/api/system/diagnostics").await;
    assert_eq!(st, S::OK);
    assert!(h[header::CONTENT_DISPOSITION].to_str().unwrap().contains("tapkvm-diagnostics.tar.gz"));
    let extra = n.sent("diagnostics")[0]["extra"].as_str().unwrap().to_string();
    assert!(std::fs::read_to_string(&extra).unwrap().contains("diag-line"), "the event log goes along");
    assert_eq!(audit_of(&app, "diagnostics.download").len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn restore_from_an_upload() {
    let n = helper("sys-restore");
    let (app, _rx, dir) = test_app_netd("sys-restore", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(raw(&a, "/api/system/restore", b"TKVBAK01", &[], true).await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let r = raw(&a, "/api/system/restore", b"TKVBAK01", &[], false).await;
    assert_eq!(r.status, S::LENGTH_REQUIRED);
    let r = raw(&a, "/api/system/restore", b"TKVBAK01", &[("x-backup-passphrase", "a long recovery phrase")], true).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!((r.json["token"].as_str(), r.json["default_identity"].as_str()), (Some("t9"), Some("keep")));
    let sent = &n.sent("restore")[0];
    assert_eq!((sent["size"].as_u64(), sent["passphrase"].as_str()), (Some(8), Some("a long recovery phrase")));
    // A fresh install (only its first admin, no apps) takes the backup's accounts.
    app.db.delete_user(app.db.user_by_name("viewer").unwrap().unwrap().id).unwrap();
    let r = raw(&a, "/api/system/restore", b"TKVBAK01", &[("x-backup-passphrase", "")], true).await;
    assert_eq!((r.json["fresh_install"].as_bool(), r.json["default_identity"].as_str()), (Some(true), Some("backup")));
    assert_eq!(n.sent("restore")[1]["passphrase"], json!(null), "an empty passphrase is none");
    let rows = audit_of(&app, "backup.restore_prepare");
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|(t, r)| t == "upload, 8 bytes" && r == "ok"), "{rows:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn ssh_keys_settings_and_linux_users() {
    let n = helper("sys-ssh");
    let (app, _rx, dir) = test_app_netd("sys-ssh", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(a.get("/api/ssh/users").await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(a.get("/api/ssh/users").await.json["users"][0]["name"], "pi");
    let k = a.get("/api/ssh/keys?user=pi").await;
    assert_eq!(k.json["keys"][0]["fingerprint"], "SHA256:abc");
    assert!(k.json.get("raw").is_none(), "the raw file only as a download");
    let (st, h, body) = get_headers(&a, "/api/ssh/keys/download?user=pi").await;
    assert_eq!(st, S::OK);
    assert!(h[header::CONTENT_DISPOSITION].to_str().unwrap().contains("authorized_keys-pi"));
    assert_eq!(body, b"ssh-ed25519 AAAAC3 pi@laptop\n");
    assert_eq!(audit_of(&app, "ssh.keys.download"), [("pi".into(), "ok".into())]);
    assert_eq!(a.post("/api/ssh/keys", json!({ "user": "pi", "key": "ssh-ed25519 AAAAC3 new" })).await.status, S::OK);
    assert_eq!(n.sent("add_ssh_key")[0]["key"], "ssh-ed25519 AAAAC3 new");
    assert_eq!(a.post("/api/ssh/keys/delete", json!({ "user": "pi", "fingerprint": "SHA256:abc" })).await.status, S::OK);
    assert_eq!(audit_of(&app, "ssh.key.remove"), [("pi SHA256:abc".into(), "ok".into())]);
    let s = a.post("/api/ssh/settings", json!({ "password_auth": false, "root_login": "no" })).await;
    assert_eq!(s.status, S::OK);
    assert_eq!(audit_of(&app, "sshd.settings")[0].0, "password_auth=Some(false) root_login=Some(\"no\")");
    // A new key is a credential: elevated, audited with its type, never the passphrase.
    let keygen = json!({ "user": "pi", "comment": "ci", "authorize": true, "passphrase": "secret-words" });
    assert_eq!(a.post("/api/ssh/keygen", keygen).await.status, S::OK);
    let g = &n.sent("ssh_keygen")[0];
    assert_eq!(
        (g["key_type"].as_str(), g["passphrase"].as_str(), g["comment"].as_str()),
        (Some("ed25519"), Some("secret-words"), Some("ci"))
    );
    assert_eq!(audit_of(&app, "ssh.keygen")[0].0, "pi (ed25519, passphrase=true, authorize=true)");
    a.post("/api/ssh/keygen", json!({ "user": "pi", "key_type": "rsa" })).await;
    assert_eq!(n.sent("ssh_keygen")[1]["passphrase"], "");
    assert!(!app.db.audit_list(0, None, "").unwrap().iter().any(|r| r.target.contains("secret-words")));
    // Linux users.
    assert_eq!(a.post("/api/linux-users", json!({ "name": "bob", "password": "bob-password-1", "sudo": true })).await.status, S::OK);
    assert_eq!(audit_of(&app, "linux.user.create")[0].0, "bob (sudo=true)");
    assert_eq!(a.post("/api/linux-users/password", json!({ "name": "bob" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/linux-users/password", json!({ "name": "bob", "password": "bob-password-2" })).await.status, S::OK);
    assert_eq!(n.sent("set_linux_password")[0]["password"], "bob-password-2");
    assert_eq!(a.post("/api/linux-users/delete", json!({ "name": "bob", "remove_home": true })).await.status, S::OK);
    assert_eq!(audit_of(&app, "linux.user.delete")[0].0, "bob (remove_home=true)");
    assert!(!app.db.audit_list(0, None, "").unwrap().iter().any(|r| r.target.contains("bob-password")));
    // Not for an auditor.
    user_in(&app, &a, "aud", &[crate::perm::AUDITOR.id]).await;
    let aud = web(&app, "aud", "user-password-1").await;
    assert_eq!(aud.get("/api/ssh/users").await.status, S::FORBIDDEN);
    assert_eq!(aud.post("/api/linux-users", json!({ "name": "eve" })).await.status, S::FORBIDDEN);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn the_file_manager() {
    let n = helper("sys-files");
    let (app, _rx, dir) = test_app_netd("sys-files", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(a.get("/api/files/list?path=/home/pi").await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let l = a.get("/api/files/list?path=/home/pi").await;
    assert_eq!((l.status, l.json["entries"][0]["name"].as_str()), (S::OK, Some("a.txt")));
    let (st, h, _) = get_headers(&a, "/api/files/download?path=/home/pi/notes.txt").await;
    assert_eq!(st, S::OK);
    assert!(h[header::CONTENT_DISPOSITION].to_str().unwrap().contains("notes.txt"));
    let (st, _, _) = get_headers(&a, "/api/files/download?path=/home/pi/missing.txt").await;
    assert_eq!(st, S::BAD_REQUEST);
    assert_eq!(
        audit_of(&app, "file.download"),
        [("/home/pi/missing.txt".into(), "failed".into()), ("/home/pi/notes.txt".into(), "ok".into())]
    );
    let up = a.post_raw("/api/files/upload?path=/home/pi/b.txt&overwrite=true", b"hello").await;
    assert_eq!(up.status, S::OK, "{}", up.json);
    let u = &n.sent("upload")[0];
    assert_eq!((u["path"].as_str(), u["size"].as_u64(), u["overwrite"].as_bool()), (Some("/home/pi/b.txt"), Some(5), Some(true)));
    let bad = a.post_raw("/api/files/upload?path=/proc/x", b"hello").await;
    assert_eq!(bad.status, S::BAD_REQUEST);
    assert_eq!(
        audit_of(&app, "file.upload"),
        [("/proc/x (5 bytes)".into(), "read-only place".into()), ("/home/pi/b.txt (5 bytes)".into(), "ok".into())]
    );
    assert_eq!(a.post("/api/files/mkdir", json!({})).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/files/mkdir", json!({ "path": "/home/pi/new" })).await.status, S::OK);
    assert_eq!(a.post("/api/files/rename", json!({ "from": "/home/pi/new" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/files/rename", json!({ "to": "/home/pi/old" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/files/rename", json!({ "from": "/home/pi/new", "to": "/home/pi/old" })).await.status, S::OK);
    assert_eq!(audit_of(&app, "file.rename")[0].0, "/home/pi/new -> /home/pi/old");
    assert_eq!(a.post("/api/files/delete", json!({})).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/files/delete", json!({ "path": "/home/pi/old", "recursive": true })).await.status, S::OK);
    assert_eq!(audit_of(&app, "file.delete")[0].0, "/home/pi/old (recursive=true)");
    assert_eq!(n.sent("delete")[0]["recursive"], true);
    // An auditor may not even list files (they give root access to the device).
    user_in(&app, &elevated_admin(&app).await, "aud", &[crate::perm::AUDITOR.id]).await;
    let aud = web(&app, "aud", "user-password-1").await;
    assert_eq!(aud.get("/api/files/list?path=/").await.status, S::FORBIDDEN);
    assert_eq!(aud.post_raw("/api/files/upload?path=/tmp/x", b"x").await.status, S::FORBIDDEN);
    assert_eq!(n.sent("upload").len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

/// Without the root helper every one of these pages says so (503), never 500.
#[tokio::test]
async fn without_the_helper_the_pages_say_it_is_unavailable() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    for p in ["/api/wifi", "/api/ssh/users", "/api/ssh/keys?user=pi", "/api/files/list?path=/"] {
        assert_eq!(a.get(p).await.status, S::SERVICE_UNAVAILABLE, "{p}");
    }
    let (st, _, _) = get_headers(&a, "/api/files/download?path=/x").await;
    assert_eq!(st, S::SERVICE_UNAVAILABLE);
    assert_eq!(a.post("/api/wifi/scan", json!({})).await.status, S::SERVICE_UNAVAILABLE);
    assert_eq!(a.post_raw("/api/files/upload?path=/x", b"x").await.status, S::SERVICE_UNAVAILABLE);
}

/// D107: downloading a backup from the list (elevated, audited, remembered
/// for the reminder), and a list the helper can't read.
#[tokio::test]
async fn a_backup_download_and_a_failing_list() {
    let n = FakeNetd::start("sys-bkdl", |r| match r["cmd"].as_str() {
        Some("backup_fetch") => NetdResponse::ok(json!({ "name": r["name"], "size": 0 })),
        Some("backup_list") => NetdResponse::err("the USB drive is not mounted"),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("sys-bkdl", &n);
    let a = elevated_admin(&app).await;
    let name = "tapkvm-backup-x-v1.0.14-1-manual.tapkvmbak";
    let (st, h, body) = get_headers(&a, &format!("/api/backups/download?name={name}")).await;
    assert_eq!(st, S::OK);
    assert!(h[header::CONTENT_DISPOSITION].to_str().unwrap().contains(name));
    assert_eq!((h[header::CONTENT_LENGTH].to_str().unwrap(), body.len()), ("0", 0));
    assert_eq!(n.sent("backup_fetch")[0]["name"], name);
    assert_eq!(audit_of(&app, "backup.download"), [(name.to_string(), "ok".to_string())]);
    assert!(app.db.setting("backup.last_download").unwrap().is_some());
    let l = a.get("/api/backups").await;
    assert_eq!((l.status, l.json["error"].as_str()), (S::BAD_REQUEST, Some("the USB drive is not mounted")));
    let _ = std::fs::remove_dir_all(dir);
}

/// A helper whose files are in memory, answering the viewer like the real one
/// (the range planned against the file's size, then just those bytes).
fn viewer_helper(name: &str) -> FakeNetd {
    FakeNetd::start_streaming(name, |r| {
        let files: &[(&str, &[u8])] =
            &[("/home/pi/notes.txt", b"read me"), ("/home/pi/x.html", b"<script>alert(1)</script>"), ("/home/pi/y.svg", b"<svg onload=x>")];
        let path = r["path"].as_str().unwrap_or_default();
        let Some((_, bytes)) = files.iter().find(|(p, _)| *p == path) else { return (NetdResponse::err("no such file"), vec![]) };
        let plan = crate::httprange::parse_range(r["range"].as_str(), bytes.len() as u64);
        let body = match plan {
            crate::httprange::Plan::Full => bytes.to_vec(),
            crate::httprange::Plan::Part { offset, len } => bytes[offset as usize..(offset + len) as usize].to_vec(),
            crate::httprange::Plan::Unsatisfiable => vec![],
        };
        let name = path.rsplit('/').next().unwrap();
        (NetdResponse::ok(json!({ "name": name, "size": bytes.len(), "plan": plan })), body)
    })
}

/// Item 9: the file manager's viewer answers byte ranges inline, in a
/// sandbox, never a web page as a web page; elevated, audited, and only
/// for those who may read files; paths that try to climb out never reach
/// the helper.
#[tokio::test]
async fn the_file_viewer_answers_ranges_inline_in_a_sandbox() {
    let n = viewer_helper("sys-view");
    let (app, _rx, dir) = test_app_netd("sys-view", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(a.get("/api/files/view?path=/home/pi/notes.txt").await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let r = a.get_with("/api/files/view?path=/home/pi/notes.txt", &[("range", "bytes=2-4")]).await;
    assert_eq!(r.status, S::PARTIAL_CONTENT);
    assert_eq!((r.header("content-range"), r.header("accept-ranges"), r.header("content-length")), ("bytes 2-4/7", "bytes", "3"));
    assert_eq!(r.body, b"ad ");
    let r = a.get_with("/api/files/view?path=/home/pi/notes.txt", &[("range", "bytes=100-")]).await;
    assert_eq!((r.status, r.header("content-range")), (S::RANGE_NOT_SATISFIABLE, "bytes */7"));
    let r = a.get("/api/files/view?path=/home/pi/notes.txt").await;
    assert_eq!((r.status, r.body.as_slice()), (S::OK, &b"read me"[..]));
    assert!(r.header("content-disposition").starts_with("inline"));
    assert_eq!(r.header("x-content-type-options"), "nosniff");
    assert!(r.header("content-security-policy").contains("sandbox") && r.header("content-security-policy").contains("default-src 'none'"));
    for page in ["x.html", "y.svg"] {
        let r = a.get(&format!("/api/files/view?path=/home/pi/{page}")).await;
        assert_eq!(r.header("content-type"), "text/plain; charset=utf-8", "{page} only ever as text");
    }
    let r = a.get("/api/files/view?path=/home/pi/missing.txt").await;
    assert_eq!(r.status, S::BAD_REQUEST);
    let rows = audit_of(&app, "file.view");
    assert_eq!(rows[0], ("/home/pi/missing.txt".into(), "failed".into()));
    assert!(rows.iter().filter(|r| r.1 == "ok").count() >= 4);
    // Ways out: refused here, before the helper.
    let before = n.sent("file_view").len();
    for bad in [
        "/home/pi/..%2f..%2fetc/shadow",
        "/home/pi/%2e%2e/%2e%2e/etc/shadow",
        "/home/pi/%252e%252e/etc/shadow",
        "/home/pi/notes.txt%00.png",
        "relative.txt",
        "/home/pi/./../x",
    ] {
        let r = a.get(&format!("/api/files/view?path={bad}")).await;
        assert!(r.status.is_client_error(), "{bad}: {}", r.status);
    }
    let sent = n.sent("file_view");
    for s in &sent[before..] {
        let p = s["path"].as_str().unwrap();
        assert!(!p.contains("..") && !p.contains('\0') && p.starts_with('/'), "reached the helper: {p}");
    }
    // Only for those who may read files.
    user_in(&app, &a, "aud", &[crate::perm::AUDITOR.id]).await;
    let aud = web(&app, "aud", "user-password-1").await;
    assert_eq!(aud.get("/api/files/view?path=/home/pi/notes.txt").await.status, S::FORBIDDEN);
    user_in(&app, &a, "op", &[crate::perm::OPERATOR.id]).await;
    let v = web(&app, "op", "user-password-1").await;
    assert_eq!(v.get("/api/files/view?path=/home/pi/notes.txt").await.status, S::FORBIDDEN);
    let _ = std::fs::remove_dir_all(dir);
}

/// Item 16 F7: "New folder" sends the folder and one name; the name is one
/// path segment (no "/", not "." or ".."), trimmed, joined on the server.
#[tokio::test]
async fn new_folder_is_one_name_in_the_folder() {
    let n = helper("sys-mkdir");
    let (app, _rx, _dir) = test_app_netd("sys-mkdir", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    for bad in ["a/b", "", "  ", ".", "..", "x\0y"] {
        let r = a.post("/api/files/mkdir", json!({ "path": "/home/pi", "name": bad })).await;
        assert_eq!(r.status, S::BAD_REQUEST, "{bad:?}: {}", r.json);
    }
    assert!(n.sent("mkdir").is_empty(), "nothing reached the helper");
    let r = a.post("/api/files/mkdir", json!({ "path": "/home/pi/", "name": " photos " })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(n.sent("mkdir")[0]["path"], "/home/pi/photos");
}

/// P-C10: the hotspot name can go back to the default (the helper drops the
/// saved name); an empty name still keeps the saved one.
#[tokio::test]
async fn the_hotspot_name_goes_back_to_the_default() {
    let n = helper("sys-hs-reset");
    let (app, _rx, dir) = test_app_netd("sys-hs-reset", &n);
    let a = elevated_admin(&app).await;
    assert_eq!(a.post("/api/hotspot", json!({ "ssid": "" })).await.status, S::OK);
    let h = &n.sent("set_hotspot")[0];
    assert_eq!((h["ssid"].clone(), h["reset_ssid"].as_bool().unwrap_or(false)), (json!(null), false), "empty keeps the saved name");
    assert_eq!(a.post("/api/hotspot", json!({ "reset_ssid": true, "ssid": "ignored" })).await.status, S::OK);
    let h = &n.sent("set_hotspot")[1];
    assert_eq!((h["ssid"].clone(), h["reset_ssid"].as_bool()), (json!(null), Some(true)), "{h}");
    let _ = std::fs::remove_dir_all(dir);
}

/// P-C18: joining a hidden network: the page says so and the helper is told.
#[tokio::test]
async fn a_hidden_network_is_joined_by_name() {
    let n = helper("sys-hidden");
    let (app, _rx, dir) = test_app_netd("sys-hidden", &n);
    let a = elevated_admin(&app).await;
    assert_eq!(a.post("/api/wifi/connect", json!({ "ssid": "Attic", "password": "long enough", "hidden": true })).await.status, S::OK);
    assert_eq!(a.post("/api/wifi/connect", json!({ "ssid": "Cafe" })).await.status, S::OK);
    let sent = n.sent("connect");
    assert_eq!((sent[0]["ssid"].as_str(), sent[0]["hidden"].as_bool()), (Some("Attic"), Some(true)), "{}", sent[0]);
    assert!(!sent[1]["hidden"].as_bool().unwrap_or(false), "a visible network: {}", sent[1]);
    let _ = std::fs::remove_dir_all(dir);
}

/// P-B1: an Auditor opening System sees the update status, while the Linux
/// users stay closed (ssh.manage); nothing there waits for the other.
#[tokio::test]
async fn an_auditor_reads_the_update_status_but_not_the_linux_users() {
    let n = helper("sys-auditor");
    let (app, _rx, dir) = test_app_netd("sys-auditor", &n);
    let admin = elevated_admin(&app).await;
    user_in(&app, &admin, "aud", &[crate::perm::AUDITOR.id]).await;
    let aud = web(&app, "aud", "user-password-1").await;
    assert_eq!(aud.get("/api/update").await.status, S::OK);
    assert_eq!(aud.get("/api/ssh/users").await.status, S::FORBIDDEN);
    let body = super::consistency::js_fn_body(include_str!("../../web/app.js"), "loadSystem");
    assert!(body.contains("systemLoads(") && !body.contains("await "), "each card on its own, nothing awaited: {body}");
    let mut c = super::js::page();
    assert_eq!(super::js::js(&mut c, "SYSTEM_LOADS[0].load"), "\"loadUpdate\"", "the update card first");
    assert!(include_str!("../../web/app.js").contains("const SYSTEM_LOADERS = { loadUpdate,"));
    assert!(!body.contains("/api/ssh/users"), "Linux users load in their own function: {body}");
    let lx = super::consistency::js_fn_body(include_str!("../../web/app.js"), "loadLinuxUsers");
    assert!(lx.contains("Unlock") && lx.contains("can(\"ssh.manage\")"), "{lx}");
    let _ = std::fs::remove_dir_all(dir);
}

/// GB8: the System page's settings round-trip through the API: every value
/// a control offers is saved and read back as saved, then the old value is
/// put back and read back too. Backup schedule (schedule, folder, keep),
/// every job's every schedule, every automation switch, needrestart's mode
/// (through the root helper), the update source and automatic installs, and
/// the web terminal's accounts.
#[tokio::test]
async fn system_settings_round_trip() {
    let mode = std::sync::Arc::new(std::sync::Mutex::new("l".to_string()));
    let m2 = mode.clone();
    let n = FakeNetd::start("sys-roundtrip", move |r| match r["cmd"].as_str() {
        Some("needrestart_mode") => {
            *m2.lock().unwrap() = r["mode"].as_str().unwrap_or("").to_string();
            NetdResponse::ok(json!({ "mode": r["mode"] }))
        }
        Some("tools_status") => NetdResponse::ok(json!({ "tools": { "needrestart": { "installed": true, "mode": *m2.lock().unwrap() } } })),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("sys-roundtrip", &n);
    let a = elevated_admin(&app).await;
    let ok = |r: &super::Resp, what: &str| assert_eq!(r.status, S::OK, "{what}: {}", r.json);

    // Backups.
    let base = crate::storage_locations::internal_root(&dir).to_string_lossy().into_owned();
    let before = a.get("/api/status").await.json["backup"].clone();
    for (sched, sub, keep) in [("daily", "tapkvm/a", 1), ("weekly", "tapkvm/b", 100), ("off", "tapkvm/c", 7)] {
        let d = format!("{base}/{sub}");
        ok(&a.post("/api/backup/schedule", json!({ "schedule": sched, "dir": d, "keep": keep })).await, "backup schedule");
        let b = a.get("/api/status").await.json["backup"].clone();
        assert_eq!((b["schedule"].as_str(), b["dir"].as_str(), b["keep"].as_u64()), (Some(sched), Some(d.as_str()), Some(keep)), "{b}");
    }
    ok(
        &a.post("/api/backup/schedule", json!({ "schedule": before["schedule"], "dir": before["dir"], "keep": before["keep"] })).await,
        "restore",
    );
    assert_eq!(a.get("/api/status").await.json["backup"]["schedule"], before["schedule"]);

    // Every job, every choice.
    let jobs = a.get("/api/jobs").await.json["jobs"].as_array().unwrap().clone();
    for j in jobs.iter().filter(|j| !j["choices"].as_array().unwrap().is_empty()) {
        let id = j["id"].as_str().unwrap();
        for c in j["choices"].as_array().unwrap().iter().chain(std::iter::once(&j["schedule"])) {
            ok(&a.post(&format!("/api/jobs/{id}"), json!({ "every": c })).await, id);
            let now = a.get("/api/jobs").await.json["jobs"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap().clone();
            assert_eq!(&now["schedule"], c, "{id}");
        }
    }

    // Every switch, both ways and back.
    let autos = a.get("/api/automations").await.json["automations"].as_array().unwrap().clone();
    for au in autos.iter().filter(|x| x["switch"] == true) {
        let id = au["id"].as_str().unwrap();
        for on in [!au["on"].as_bool().unwrap(), au["on"].as_bool().unwrap()] {
            ok(&a.post(&format!("/api/automations/{id}"), json!({ "on": on })).await, id);
            let now =
                a.get("/api/automations").await.json["automations"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap().clone();
            assert_eq!(now["on"], on, "{id}");
        }
    }

    // needrestart: list only / automatic, as the helper keeps it.
    for m in ["a", "l"] {
        ok(&a.post("/api/needrestart/mode", json!({ "mode": m })).await, "needrestart mode");
        assert_eq!(a.get("/api/tools").await.json["tools"]["needrestart"]["mode"], m);
    }

    // Updates: source and automatic installs.
    let old = a.get("/api/update").await.json["github"].clone();
    for (repo, auto) in [("owner/fork", true), ("owner/fork", false), ("", false)] {
        ok(&a.post("/api/update/github/settings", json!({ "repo": repo, "auto": auto })).await, "update settings");
        let g = a.get("/api/update").await.json["github"].clone();
        // `setting` is what was saved; `repo` the one used (the built-in one when empty).
        assert_eq!((g["setting"].as_str(), g["auto"].as_bool()), (Some(repo), Some(auto)), "{g}");
    }
    ok(&a.post("/api/update/github/settings", json!({ "repo": old["setting"], "auto": old["auto"] })).await, "restore");
    assert_eq!(a.get("/api/update").await.json["github"]["setting"], old["setting"]);

    // Web terminal accounts (off: no account needs to exist here).
    let old = a.get("/api/terminal").await.json;
    for users in [vec!["alice"], vec!["alice", "bob"], vec![]] {
        ok(&a.post("/api/terminal", json!({ "enabled": false, "users": users })).await, "terminal");
        let t = a.get("/api/terminal").await.json;
        assert_eq!((t["enabled"].as_bool(), t["users"].clone()), (Some(false), json!(users)), "{t}");
    }
    ok(&a.post("/api/terminal", json!({ "enabled": false, "users": old["users"] })).await, "restore");
    let _ = std::fs::remove_dir_all(dir);
}

/// A deleted Linux account goes out of the web terminal too: a later account
/// of the same name must not get a terminal that nobody chose for it.
#[tokio::test]
async fn a_deleted_linux_account_leaves_the_web_terminal() {
    let n = FakeNetd::start("sys-term-del", |r| match r["name"].as_str() {
        Some("stuck") => NetdResponse::err("in use"),
        Some("pi") => NetdResponse::ok(json!({ "warning": "the home folder /home/pi stays" })),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("sys-term-del", &n);
    let a = elevated_admin(&app).await;
    app.db.set_setting("terminal.enabled", "1").unwrap();
    app.db.set_setting("terminal.user", "pi bob").unwrap();
    let del = |name: &'static str| {
        let a = &a;
        async move { a.post("/api/linux-users/delete", json!({ "name": name })).await.status }
    };
    let now = || (crate::terminal::enabled(&app), crate::terminal::users(&app));
    // Another account, and one that was not deleted: nothing changes.
    assert_eq!(del("eve").await, S::OK);
    app.db.set_setting("terminal.user", "pi bob stuck").unwrap();
    assert_eq!(del("stuck").await, S::BAD_REQUEST);
    assert_eq!(now(), (true, vec!["pi".into(), "bob".into(), "stuck".into()]));
    assert!(audit_of(&app, "terminal.settings").is_empty());
    app.db.set_setting("terminal.user", "pi bob").unwrap();
    assert_eq!(del("bob").await, S::OK);
    assert_eq!(now(), (true, vec!["pi".into()]));
    assert_eq!(audit_of(&app, "terminal.settings"), [("on, as pi (the account bob was deleted)".into(), "ok".into())]);
    // The last one: the terminal is off.
    assert!(audit_of(&app, "linux.user.delete").iter().all(|e| !e.0.contains("folder")));
    assert_eq!(del("pi").await, S::OK);
    // Its home folder stayed: the entry says so.
    assert_eq!(audit_of(&app, "linux.user.delete")[0], ("pi (remove_home=false): the home folder /home/pi stays".into(), "ok".into()));
    assert_eq!(now(), (false, vec![]));
    assert_eq!(audit_of(&app, "terminal.settings")[0].0, "off (the account pi was deleted)");
    let _ = std::fs::remove_dir_all(dir);
}
