//! Operations paths that need the root helper on a real Pi, run against a
//! fake netd (`FakeNetd`): clock correction (D40), scheduled backups (G9),
//! NTP server push, TLS restart (G10), plus the alerts loop end to end (G8).

use super::*;
use crate::netctl::NetdResponse;
use axum::http::StatusCode as S;
use serde_json::json;

/// netd that "sets" the clock: answers set_clock with the delta it would apply.
fn clock_netd(name: &str) -> FakeNetd {
    FakeNetd::start(name, |r| match r["cmd"].as_str() {
        Some("set_clock") => {
            NetdResponse::ok(json!({ "delta_ms": r["unix_ms"].as_i64().unwrap_or(0) - crate::events::now_ms(), "source": r["source"] }))
        }
        Some("ntp_refresh") => {
            NetdResponse::ok(json!({ "dhcp": ["192.168.1.1"], "gateway": "192.168.1.1", "extra": r["extra"], "changed": true }))
        }
        Some("backup_to_dir") => NetdResponse::ok(json!({
            "name": format!("tapkvm-backup-x-v0.1.0-1-{}.tapkvmbak", r["kind"].as_str().unwrap_or("")),
            "path": format!("{}/tapkvm-backup-x-v0.1.0-1-{}.tapkvmbak", r["dir"].as_str().unwrap_or(""), r["kind"].as_str().unwrap_or("")),
            "size": 1234, "removed": [], "kind": r["kind"],
        })),
        Some("storage_dir") => NetdResponse::ok(json!({})),
        Some("backup_list") => NetdResponse::ok(json!({
            "dir": r["dir"], "recovery_set": false, "cipher": "AES-256-GCM", "aes_hw": true,
            "backups": [{ "name": "tapkvm-backup-x-v0.1.0-1-manual.tapkvmbak", "size": 1234, "created": 1, "kind": "manual", "encrypted": true }],
        })),
        Some("backup_restore_file") => NetdResponse::ok(json!({ "token": "t1", "report": { "version": "0.1.0", "warnings": [] } })),
        Some("restore_apply") => NetdResponse::ok(json!({ "applying": true, "identity": r["identity"] })),
        Some("backup_upload") => {
            NetdResponse::ok(json!({ "name": "tapkvm-backup-x-v0.1.0-1-uploaded.tapkvmbak", "size": r["size"], "kind": "uploaded" }))
        }
        Some("backup_delete") | Some("backup_recovery") => NetdResponse::ok(json!({})),
        Some("restart_server") => NetdResponse::ok(json!({})),
        _ => NetdResponse::err("unexpected request"),
    })
}

async fn admin(app: &Arc<App>) -> Http {
    let mut h = Http::new(app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    h
}

#[tokio::test]
async fn clock_floor_moves_forward_only_when_behind_and_untrusted() {
    let n = clock_netd("floor");
    let (app, _rx, dir) = test_app_netd("floor", &n);
    let now = crate::db::unix_now();
    // Floor in the past: nothing to do.
    app.db.set_setting("clock.last_good", &(now - 100).to_string()).unwrap();
    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    assert!(crate::timefix::apply_floor(&app).await.is_none());
    // Floor ahead of the clock (power cut, clock restarted from an old save).
    app.db.set_setting("clock.last_good", &(now + 3600).to_string()).unwrap();
    *app.clock.synced_override.lock().unwrap() = Some(Some(true));
    assert!(crate::timefix::apply_floor(&app).await.is_none(), "NTP-synced: never touched");
    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    let d = crate::timefix::apply_floor(&app).await.unwrap().unwrap();
    assert!((3_590_000..=3_610_000).contains(&d), "delta {d}");
    let sent = n.sent("set_clock");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["unix_ms"].as_i64(), Some((now + 3600) * 1000));
    let fix = app.clock.last_fix.lock().unwrap().clone().unwrap();
    assert!(!fix.trusted, "the floor is not a trusted source");
    assert!(!app.clock.trusted(now), "still untrusted after a floor correction");
    assert!(app.db.audit_list(0, None, "clock.set").unwrap().iter().any(|r| r.actor == "system"));
    // An implausible floor is ignored.
    app.db.set_setting("clock.last_good", "1000").unwrap();
    assert!(crate::timefix::apply_floor(&app).await.is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn trusted_correction_updates_state_and_floor() {
    let n = clock_netd("trusted");
    let (app, _rx, dir) = test_app_netd("trusted", &n);
    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    let target = crate::events::now_ms() + 42_000;
    let d = crate::timefix::apply(&app, target, "https (2 sources)", "system", "-", true).await.unwrap();
    assert!((41_000..=43_000).contains(&d));
    let now = crate::db::unix_now();
    assert!(app.clock.trusted(now), "HTTPS/browser corrections are trusted for a while");
    let st = crate::clock::status_for(&app.clock);
    assert!(st.warning.is_none() && st.trusted && st.last_fix.is_some());
    assert!(app.db.setting("clock.last_good").unwrap().is_some(), "floor updated");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn admin_browser_time_corrects_the_clock_only_when_untrusted() {
    let n = clock_netd("browser");
    let (app, _rx, dir) = test_app_netd("browser", &n);
    let login = |t: i64| json!({ "username": "admin", "password": ADMIN_PW.as_str(), "client_time_ms": t });
    // Trusted (NTP): browser time ignored.
    *app.clock.synced_override.lock().unwrap() = Some(Some(true));
    let h = Http::from_ip(&app, "10.5.5.5");
    assert_eq!(h.post("/api/login", login(crate::events::now_ms() + 600_000)).await.status, S::OK);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(n.sent("set_clock").is_empty());
    // Untrusted, small skew (< 2 s): left to NTP.
    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    assert_eq!(h.post("/api/login", login(crate::events::now_ms() + 500)).await.status, S::OK);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(n.sent("set_clock").is_empty());
    // Viewer apps never move the clock.
    let r = h
        .post("/api/login", json!({ "username": "viewer", "password": VIEWER_PW.as_str(), "device": { "name": "tv", "platform": "linux" }, "client_time_ms": crate::events::now_ms() + 600_000 }))
        .await;
    assert_eq!(r.status, S::OK);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(n.sent("set_clock").is_empty());
    // Wrong password: never.
    assert_eq!(
        h.post("/api/login", json!({ "username": "admin", "password": "wrong-pass", "client_time_ms": crate::events::now_ms() + 600_000 }))
            .await
            .status,
        S::UNAUTHORIZED
    );
    // Untrusted admin sign-in, 10 minutes off: corrected to the browser's time.
    let browser = crate::events::now_ms() + 600_000;
    assert_eq!(h.post("/api/login", login(browser)).await.status, S::OK);
    eventually("set_clock from the browser", 3, || !n.sent("set_clock").is_empty()).await;
    let t = n.sent("set_clock")[0]["unix_ms"].as_i64().unwrap();
    assert!((t - browser).abs() < 2_000, "target {t} vs browser {browser}");
    assert!(n.sent("set_clock")[0]["source"].as_str().unwrap().contains("admin browser (admin)"));
    assert!(app.db.audit_list(0, None, "clock.set").unwrap().iter().any(|r| r.actor == "admin"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn clock_set_button_and_sync_now_go_through_netd() {
    let n = clock_netd("button");
    let (app, _rx, dir) = test_app_netd("button", &n);
    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    app.db.set_setting("clock.https_enabled", "0").unwrap();
    app.db.set_setting("clock.ntp_servers", "ntp.lan").unwrap();
    let a = admin(&app).await;
    assert_eq!(
        a.post("/api/clock/set", json!({ "client_time_ms": crate::events::now_ms() + 5_000 })).await.json["code"],
        "elevation_required"
    );
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let r = a.post("/api/clock/set", json!({ "client_time_ms": crate::events::now_ms() + 5_000 })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert!((3_000..=7_000).contains(&r.json["delta_ms"].as_i64().unwrap()));
    let s = a.post("/api/clock/sync", json!({})).await.json;
    assert_eq!(s["ntp"]["extra"], json!(["ntp.lan"]), "extra NTP servers sent to netd: {s}");
    assert_eq!(s["https"]["skipped"], "HTTPS time is turned off");
    // Saving NTP servers pushes them to netd straight away.
    a.post("/api/clock/settings", json!({ "ntp_servers": ["10.9.9.9"] })).await;
    assert!(n.sent("ntp_refresh").iter().any(|r| r["extra"] == json!(["10.9.9.9"])));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn scheduled_backup_through_netd_records_status() {
    let n = clock_netd("backup");
    let (app, _rx, dir) = test_app_netd("backup", &n);
    app.db.set_setting("backup.schedule", "weekly").unwrap();
    // This device's own storage (a USB folder would have to be mounted).
    let bdir = crate::storage_locations::internal_root(&app.cfg.server.data_dir).join("tapkvm").to_string_lossy().into_owned();
    app.db.set_setting("backup.dir", &bdir).unwrap();
    app.db.set_setting("backup.keep", "3").unwrap();
    // Re-audit: a scheduled restart waits while the backup is made.
    let (r, waits) = tokio::join!(crate::monitor::backup_now(&app, "scheduled"), crate::jobs::restart_waits_for(&app));
    assert!(waits.as_deref().is_some_and(|w| w.ends_with("backup is being made")), "{waits:?}");
    let r = r.unwrap();
    assert_eq!(r["size"], 1234);
    let req = &n.sent("backup_to_dir")[0];
    assert_eq!(req["kind"], "scheduled");
    assert_eq!((req["dir"].as_str(), req["keep"].as_u64()), (Some(bdir.as_str()), Some(3)));
    assert!(!std::path::Path::new(req["db_snapshot"].as_str().unwrap()).exists(), "snapshot removed afterwards");
    let st = crate::monitor::backup_status(&app);
    assert!(st["last"].is_i64() && st["last_error"].is_null() && st["reminder"] == false, "{st}");
    let _ = std::fs::remove_dir_all(dir);
}

/// P-B11: a backup made by hand doesn't move the next scheduled one: the
/// schedule, the Jobs page's Next and "Last scheduled backup" count only
/// scheduled backups (`backup.last_scheduled`).
#[tokio::test]
async fn a_manual_backup_does_not_move_the_scheduled_one() {
    let n = clock_netd("bkmanual");
    let (app, _rx, dir) = test_app_netd("bkmanual", &n);
    app.db.set_setting("backup.schedule", "daily").unwrap();
    let bdir = crate::storage_locations::internal_root(&app.cfg.server.data_dir).join("tapkvm").to_string_lossy().into_owned();
    app.db.set_setting("backup.dir", &bdir).unwrap();
    crate::monitor::backup_now(&app, "scheduled").await.unwrap();
    let sched = crate::monitor::backup_status(&app)["last_scheduled"].as_i64().expect("the scheduled backup is noted");
    // Ten hours ago, as far as the schedule knows.
    let t = sched - 36_000;
    for k in ["backup.last", "backup.last_scheduled"] {
        app.db.set_setting(k, &t.to_string()).unwrap();
    }
    let next = || crate::jobs::view(&app, crate::jobs::find("backup").unwrap())["next"].as_i64();
    assert_eq!(next(), Some(t + 86_400));
    let a = admin(&app).await;
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(a.post("/api/backups", json!({})).await.status, S::OK);
    eventually("the manual backup", 10, || n.sent("backup_to_dir").len() == 2 && crate::monitor::backup_running(&app).is_none()).await;
    assert_eq!(n.sent("backup_to_dir")[1]["kind"], "manual");
    assert_eq!(next(), Some(t + 86_400), "the next scheduled backup stays where it was");
    let st = a.get("/api/status").await.json;
    assert_eq!(st["backup"]["last_scheduled"].as_i64(), Some(t), "{}", st["backup"]);
    let s = crate::monitor::BackupSchedule::load(&app);
    assert!(!crate::monitor::backup_due(&s, crate::monitor::last_scheduled(&app), crate::db::unix_now()), "not due ten hours later");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn failing_backup_is_reported_and_kept_in_status() {
    let n = FakeNetd::start("bkfail", |_| NetdResponse::err("backup directory does not exist: /media/usb (is the USB drive mounted?)"));
    let (app, _rx, dir) = test_app_netd("bkfail", &n);
    app.db.set_setting("backup.dir", "/media/usb").unwrap();
    // Refused before the helper is asked (not a mounted drive): still recorded.
    let e = crate::monitor::backup_now(&app, "scheduled").await.unwrap_err();
    assert!(!e.is_empty());
    assert!(crate::monitor::backup_status(&app)["last_error"].is_string(), "a folder problem shows on the page");
    let bdir = crate::storage_locations::internal_root(&app.cfg.server.data_dir).join("tapkvm").to_string_lossy().into_owned();
    app.db.set_setting("backup.dir", &bdir).unwrap();
    let e = crate::monitor::backup_now(&app, "scheduled").await.unwrap_err();
    assert!(e.contains("USB drive"), "{e}");
    assert!(crate::monitor::backup_status(&app)["last_error"].as_str().unwrap().contains("USB"));
    // A failure does not count as the backup of this period: the next look at
    // the schedule tries again. (Tests that run beside this one can make a
    // backup in the same second, so it looks more than once.)
    let mut kept = false;
    for _ in 0..5 {
        crate::jobs::note_start("backup");
        tokio::time::sleep(Duration::from_millis(1100)).await;
        let e = crate::monitor::backup_now(&app, "scheduled").await.unwrap_err();
        kept |= e.contains("USB drive") && crate::jobs::since_start("backup").is_some_and(|s| s >= 1);
        if kept {
            break;
        }
    }
    assert!(kept, "a failed backup started a new period");
    // It is tried again about every hour: the same failure is one alert, not one an hour.
    use tracing_subscriber::prelude::*;
    let log = crate::events::EventLog::new();
    let _sub = tracing::subscriber::set_default(tracing_subscriber::registry().with(crate::events::EventLayer { log: log.clone() }));
    let mut levels: Vec<String> = vec![];
    app.db.set_setting("backup.last_error", "").unwrap();
    for _ in 0..200 {
        let _ = crate::monitor::backup_now(&app, "scheduled").await;
        levels.extend(log.take_pending().into_iter().filter(|e| e.message.starts_with("scheduled backup failed")).map(|e| e.level));
        if levels.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(levels, ["error", "warn"]);
    let _ = std::fs::remove_dir_all(dir);
}

/// The backup list (D107): made in the background, listed, and every action
/// that hands out or changes a backup needs elevation and is audited.
#[tokio::test]
async fn the_backup_list_is_guarded_and_audited() {
    let n = clock_netd("bklist");
    let (app, _rx, dir) = test_app_netd("bklist", &n);
    let a = admin(&app).await;
    // No folder chosen yet: this device's own storage.
    let l = a.get("/api/backups").await;
    assert_eq!(l.status, S::OK, "{}", l.json);
    assert!(l.json["dir"].as_str().unwrap().ends_with("storage/tapkvm/backups"), "{}", l.json);
    assert_eq!(l.json["backups"][0]["kind"], "manual");
    assert_eq!(l.json["max_age_days"], 90);
    // Downloading, deleting, restoring, making one and the recovery
    // passphrase: elevation first.
    let name = "tapkvm-backup-x-v0.1.0-1-manual.tapkvmbak";
    assert_eq!(a.post("/api/backups", json!({})).await.json["code"], "elevation_required");
    assert_eq!(a.get(&format!("/api/backups/download?name={name}")).await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/backups/delete", json!({ "name": name })).await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/backups/restore", json!({ "name": name })).await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/backups/recovery", json!({ "passphrase": "a long recovery phrase" })).await.json["code"], "elevation_required");
    assert_eq!(a.post_raw("/api/backups/upload", b"TKVBAK01 backup bytes").await.json["code"], "elevation_required");
    assert!(n.sent("backup_upload").is_empty(), "nothing reaches the helper without elevation");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    // Made by hand, in the background.
    assert_eq!(a.post("/api/backups", json!({})).await.status, S::OK);
    for _ in 0..50 {
        if crate::monitor::backup_running(&app).is_none() && !n.sent("backup_to_dir").is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(n.sent("backup_to_dir")[0]["kind"], "manual");
    let rows = app.db.audit_list(50, None, "").unwrap();
    assert!(rows.iter().any(|r| r.action == "backup.created" && r.target.ends_with("-manual.tapkvmbak")), "audited when done");
    assert_eq!(a.post("/api/backups/recovery", json!({ "passphrase": "short" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/backups/recovery", json!({ "passphrase": "a long recovery phrase" })).await.status, S::OK);
    assert_eq!(n.sent("backup_recovery")[0]["passphrase"], "a long recovery phrase");
    assert_eq!(a.post("/api/backups/delete", json!({ "name": name })).await.status, S::OK);
    assert_eq!(n.sent("backup_delete")[0]["name"], name);
    // D112: a backup file added to the list goes to the configured folder;
    // the helper names it, and the name is audited.
    let up = a.post_raw("/api/backups/upload", b"TKVBAK01 backup bytes").await;
    assert_eq!(up.status, S::OK, "{}", up.json);
    let sent = &n.sent("backup_upload")[0];
    assert_eq!(sent["size"], 21);
    assert!(sent["dir"].as_str().unwrap().ends_with("storage/tapkvm/backups"), "{sent}");
    let rows = app.db.audit_list(50, None, "").unwrap();
    assert!(
        rows.iter().any(|r| r.action == "backup.upload"
            && r.target == "tapkvm-backup-x-v0.1.0-1-uploaded.tapkvmbak (21 bytes)"
            && r.result == "ok")
    );
    let rows = app.db.audit_list(50, None, "").unwrap();
    assert!(rows.iter().any(|r| r.action == "backup.recovery_set"));
    assert!(rows.iter().any(|r| r.action == "backup.delete" && r.target == name));
    assert!(!rows.iter().any(|r| r.target.contains("long recovery phrase")), "the passphrase is never audited");
    // D108: a restore is prepared first (nothing changes), then applied with
    // the account choice. This test app has more than its first admin, so
    // keeping this device's accounts is suggested.
    let p = a.post("/api/backups/restore", json!({ "name": name })).await;
    assert_eq!(p.status, S::OK, "{}", p.json);
    assert_eq!((p.json["token"].as_str(), p.json["default_identity"].as_str()), (Some("t1"), Some("keep")), "{}", p.json);
    assert!(n.sent("restore_apply").is_empty(), "preparing changes nothing");
    assert_eq!(a.post("/api/backups/restore/apply", json!({ "token": "t1", "identity": "everyone" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/backups/restore/apply", json!({ "token": "t1", "identity": "keep" })).await.status, S::OK);
    assert_eq!(n.sent("restore_apply")[0]["identity"], "keep");
    let rows = app.db.audit_list(80, None, "").unwrap();
    assert!(rows.iter().any(|r| r.action == "backup.restore_prepare" && r.target == name));
    assert!(rows.iter().any(|r| r.action == "backup.restore" && r.target == "identity: keep"), "the choice is audited");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn tls_upload_restarts_the_server_via_netd() {
    let n = clock_netd("tlsr");
    let (app, _rx, dir) = test_app_netd("tlsr", &n);
    crate::tls::ensure(&dir, "pi").unwrap();
    let a = admin(&app).await;
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let kp = rcgen::KeyPair::generate().unwrap();
    let c = rcgen::CertificateParams::new(vec!["pi.example".into()]).unwrap().self_signed(&kp).unwrap();
    let r = a.post("/api/system/tls", json!({ "cert_pem": c.pem(), "key_pem": kp.serialize_pem() })).await;
    assert_eq!(r.json["restarting"], true);
    eventually("restart requested", 5, || !n.sent("restart_server").is_empty()).await;
    let _ = std::fs::remove_dir_all(dir);
}

/// The alerts task end to end: batching, de-duplication and delivery through
/// real `curl` to a local HTTP listener. Skipped without curl.
#[tokio::test]
async fn alerts_loop_batches_and_deduplicates() {
    if std::process::Command::new("curl").arg("--version").output().is_err() {
        return;
    }
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let bodies: Arc<Mutex<Vec<String>>> = Default::default();
    let b2 = bodies.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let mut got = Vec::new();
            let mut buf = vec![0u8; 65536];
            loop {
                let n = s.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
                let t = String::from_utf8_lossy(&got).to_string();
                if let Some(i) = t.find("\r\n\r\n") {
                    let len: usize = t
                        .lines()
                        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
                        .unwrap_or(0);
                    if got.len() >= i + 4 + len {
                        b2.lock().unwrap().push(t[i + 4..].to_string());
                        break;
                    }
                }
            }
            let _ = s.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n").await;
        }
    });
    let (app, _rx) = test_app();
    app.db.set_setting("alerts.webhook_url", &format!("http://127.0.0.1:{port}/h")).unwrap();
    let ev = |level: &str, msg: &str| crate::events::Event {
        ts: crate::events::now_ms(),
        level: level.into(),
        source: "input".into(),
        message: msg.into(),
    };
    // One from the start of the server, before the channels listened.
    tokio::spawn(crate::alerts::run(app.clone(), vec![ev("error", "database file failed verification"), ev("info", "started")]));
    tokio::time::sleep(Duration::from_millis(100)).await;
    app.events.push(ev("error", "video input failure #5 after 12 s"));
    app.events.push(ev("error", "video input failure #6 after 14 s")); // duplicate (digits ignored)
    app.events.push(ev("info", "quality level 0 -> 1")); // not important
    app.events.push(ev("warn", "setup hotspot 'TapKVM-Setup-ab12' started (offline)")); // important warning
    eventually("one batch delivered", 20, || !bodies.lock().unwrap().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let all = bodies.lock().unwrap().clone();
    assert_eq!(all.len(), 1, "one batch: {all:?}");
    let v: Value = serde_json::from_str(&all[0]).unwrap();
    let msgs: Vec<&str> = v["events"].as_array().unwrap().iter().map(|e| e["message"].as_str().unwrap()).collect();
    assert_eq!(msgs.len(), 3, "{msgs:?}");
    assert!(msgs[0].contains("database file") && msgs[1].contains("#5") && msgs[2].contains("setup hotspot"));
    assert_eq!(v["level"], "error");
}

// ------------------------------------------------------------ setup portal

async fn portal_req(app: &Arc<App>, ip: &str, method: &str, path: &str, body: Option<Value>) -> (S, axum::http::HeaderMap, Vec<u8>) {
    use axum::extract::connect_info::MockConnectInfo;
    use tower::ServiceExt;
    let addr: std::net::SocketAddr = format!("{ip}:5000").parse().unwrap();
    let mut b = axum::http::Request::builder().method(method).uri(path).header("host", "tapkvm.local");
    let req = match body {
        Some(v) => b.header("content-type", "application/json").body(axum::body::Body::from(v.to_string())).unwrap(),
        None => {
            b = b.header("x-none", "1");
            b.body(axum::body::Body::empty()).unwrap()
        }
    };
    let r = crate::portal::router(app.clone()).layer(MockConnectInfo(addr)).oneshot(req).await.unwrap();
    let (st, h) = (r.status(), r.headers().clone());
    (st, h, axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec())
}

#[tokio::test]
async fn setup_portal_only_serves_hotspot_clients_and_hides_events() {
    let n = FakeNetd::start("portal", |r| match r["cmd"].as_str() {
        Some("status") => {
            NetdResponse::ok(json!({ "mode": "hotspot", "events": [{ "message": "secret-ish internal event" }], "networks": [] }))
        }
        Some("connect") => NetdResponse::ok(json!({ "connecting": r["ssid"] })),
        _ => NetdResponse::err("unexpected"),
    });
    let (app, _rx, dir) = test_app_netd("portal", &n);
    // LAN client: API refused, other paths redirect to HTTPS.
    assert_eq!(portal_req(&app, "192.168.1.50", "GET", "/api/setup/status", None).await.0, S::FORBIDDEN);
    assert_eq!(portal_req(&app, "192.168.1.50", "POST", "/api/setup/connect", Some(json!({ "ssid": "x" }))).await.0, S::FORBIDDEN);
    let (st, h, _) = portal_req(&app, "192.168.1.50", "GET", "/login?x=1", None).await;
    assert!(st.is_redirection());
    assert!(h["location"].to_str().unwrap().starts_with("https://tapkvm.local"), "{h:?}");
    assert_eq!(st, S::PERMANENT_REDIRECT);
    // Hotspot client.
    let (st, _, body) = portal_req(&app, "10.42.0.7", "GET", "/api/setup/status", None).await;
    assert_eq!(st, S::OK);
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert!(v.get("events").is_none(), "internal events hidden: {v}");
    assert_eq!(v["server_name"], "test");
    let (st, _, _) =
        portal_req(&app, "10.42.0.7", "POST", "/api/setup/connect", Some(json!({ "ssid": "Home", "password": "pw-12345678" }))).await;
    assert_eq!(st, S::OK);
    assert_eq!(n.sent("connect")[0]["ssid"], "Home");
    // Captive-portal probes from hotspot clients land on the setup page.
    let (st, h, _) = portal_req(&app, "10.42.0.7", "GET", "/generate_204", None).await;
    assert!(st.is_redirection() && h["location"] == "http://10.42.0.1/", "{st} {h:?}");
    let (st, _, body) = portal_req(&app, "10.42.0.7", "GET", "/", None).await;
    assert_eq!(st, S::OK);
    assert!(String::from_utf8_lossy(&body).contains("<html"), "setup page served");
    let _ = std::fs::remove_dir_all(dir);
}

/// D252: a phone that is on the hotspot before this server knows about it gets an answer that it
/// does not remember, so its next check opens the setup page.
#[tokio::test]
async fn a_phone_that_comes_early_does_not_remember_the_redirect() {
    let up = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let now = up.clone();
    let n = FakeNetd::start("portal-early", move |_| {
        NetdResponse::ok(json!({ "mode": if now.load(std::sync::atomic::Ordering::SeqCst) { "hotspot" } else { "client" } }))
    });
    let (app, _rx, dir) = test_app_netd("portal-early", &n);
    let (st, h, _) = portal_req(&app, "10.42.0.7", "GET", "/generate_204", None).await;
    assert!(st == S::TEMPORARY_REDIRECT && h["location"].to_str().unwrap().starts_with("https://"), "{st} {h:?}");
    up.store(true, std::sync::atomic::Ordering::SeqCst);
    let (st, h, _) = portal_req(&app, "10.42.0.7", "GET", "/generate_204", None).await;
    assert!(st == S::TEMPORARY_REDIRECT && h["location"] == "http://10.42.0.1/", "{st} {h:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Item 16 F16: the setup page uses the shared page components and field
/// checks, so the hotspot serves ui.js and pure.js too; nothing else is new.
#[tokio::test]
async fn setup_portal_serves_the_shared_scripts() {
    let n = FakeNetd::start("portal-js", |r| match r["cmd"].as_str() {
        Some("status") => NetdResponse::ok(json!({ "mode": "hotspot", "networks": [] })),
        _ => NetdResponse::err("unexpected"),
    });
    let (app, _rx, dir) = test_app_netd("portal-js", &n);
    let (st, _, page) = portal_req(&app, "10.42.0.7", "GET", "/", None).await;
    let page = String::from_utf8_lossy(&page).into_owned();
    assert!(st == S::OK && page.contains("TapKVM Wi-Fi setup"), "{st}: {page}");
    // Each script and style that the page names is there, without a sign-in.
    let files: Vec<&str> = page.split(['"', '\'']).filter(|p| p.starts_with("/assets/") || *p == "/theme.js").collect();
    assert!(files.iter().any(|f| f.ends_with(".css")) && files.iter().filter(|f| f.ends_with(".js")).count() >= 2, "{files:?}");
    for path in files {
        let (st, h, _) = portal_req(&app, "10.42.0.7", "GET", path, None).await;
        assert_eq!(st, S::OK, "{path}");
        let kind = h["content-type"].to_str().unwrap();
        assert!(kind.contains(if path.ends_with(".css") { "css" } else { "javascript" }), "{path}: {kind}");
    }
    // The admin page stays off the hotspot.
    for path in ["/index.html", "/system/jobs", "/manifest.webmanifest"] {
        let (st, h, _) = portal_req(&app, "10.42.0.7", "GET", path, None).await;
        assert!(st.is_redirection() && h["location"] == "http://10.42.0.1/", "{path}: {st}");
    }
    let (st, _, _) = portal_req(&app, "10.42.0.7", "GET", "/assets/none.js", None).await;
    assert_eq!(st, S::NOT_FOUND);
    let _ = std::fs::remove_dir_all(dir);
}

/// P-A7: the setup page (no sign-in) gets only what it shows: the networks
/// in range (name, signal, security), the last error, the join in progress,
/// the mode and the box's name. Saved Wi-Fi names, addresses and the event
/// history stay with the admin page.
#[tokio::test]
async fn setup_portal_status_sends_only_what_the_page_shows() {
    let n = FakeNetd::start("portal-keys", |r| match r["cmd"].as_str() {
        Some("status") => NetdResponse::ok(json!({
            "mode": "hotspot", "connected": false, "ethernet": true, "ip": "192.0.2.10", "ssid": null,
            "hotspot_ssid": "tapkvm-setup", "hotspot_clients": 1, "offline_secs": 30,
            "saved": ["Home", "Office"], "events": [{ "message": "internal" }],
            "connecting": null, "last_error": "wrong password for Home",
            "networks": [{ "ssid": "Home", "signal": 70, "security": "WPA2", "saved": true }],
        })),
        _ => NetdResponse::err("unexpected"),
    });
    let (app, _rx, dir) = test_app_netd("portal-keys", &n);
    let (st, _, body) = portal_req(&app, "10.42.0.7", "GET", "/api/setup/status", None).await;
    assert_eq!(st, S::OK);
    let v: Value = serde_json::from_slice(&body).unwrap();
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(|k| k.as_str()).collect();
    keys.sort();
    assert_eq!(keys, ["connecting", "last_error", "mode", "networks", "server_name"], "{v}");
    assert_eq!(v["networks"], json!([{ "ssid": "Home", "signal": 70, "security": "WPA2" }]), "no saved flag");
    assert_eq!(v["last_error"], "wrong password for Home");
    for leak in ["Office", "192.0.2.10", "internal", "tapkvm-setup"] {
        assert!(!String::from_utf8_lossy(&body).contains(leak), "{leak} leaked: {v}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Security review P1: a hotspot-range address is not enough while the hotspot is off.
#[tokio::test]
async fn setup_portal_needs_the_hotspot_to_be_running() {
    let n = FakeNetd::start("portal-off", |r| match r["cmd"].as_str() {
        Some("status") => NetdResponse::ok(json!({ "mode": "client", "networks": [] })),
        _ => NetdResponse::err("unexpected"),
    });
    let (app, _rx, dir) = test_app_netd("portal-off", &n);
    assert_eq!(portal_req(&app, "10.42.0.7", "GET", "/api/setup/status", None).await.0, S::FORBIDDEN);
    assert_eq!(portal_req(&app, "10.42.0.7", "POST", "/api/setup/connect", Some(json!({ "ssid": "x" }))).await.0, S::FORBIDDEN);
    assert!(n.sent("connect").is_empty());
    let (st, h, _) = portal_req(&app, "10.42.0.7", "GET", "/", None).await;
    assert!(st.is_redirection() && h["location"].to_str().unwrap().starts_with("https://"), "{st} {h:?}");
    let _ = std::fs::remove_dir_all(dir);
}

// ------------------------------------------------------------- DB upgrade

/// A database written by the first release (no TOTP columns, no recovery
/// codes table) opens, is migrated and keeps its users.
#[test]
fn database_from_first_release_is_migrated() {
    let dir = crate::testtmp::dir("mig");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tapkvm.db");
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(
            "CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT NOT NULL UNIQUE COLLATE NOCASE, pw_hash TEXT NOT NULL,
               role TEXT NOT NULL CHECK (role IN ('admin','viewer')), disabled INTEGER NOT NULL DEFAULT 0, note TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL);
             CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO users(username, pw_hash, role, created) VALUES ('oldadmin', 'h', 'admin', 1);
             INSERT INTO settings VALUES ('quality.auto', '0');",
        )
        .unwrap();
    }
    let db = crate::db::Db::open(&path).unwrap();
    let u = db.user_by_name("oldadmin").unwrap().expect("user kept");
    assert!(!u.totp_enabled);
    assert_eq!(db.totp(u.id).unwrap(), (None, false, 0));
    db.set_recovery_codes(u.id, &["a".into(), "b".into()]).unwrap();
    assert_eq!(db.recovery_codes_left(u.id).unwrap(), 2);
    assert_eq!(db.setting("quality.auto").unwrap().as_deref(), Some("0"));
    db.audit("t", "-", "x", "y", "ok").unwrap();
    assert!(db.audit_verify().unwrap().ok);
    assert!(matches!(db.flush().unwrap(), crate::db::FlushResult::Written { .. }));
    let _ = std::fs::remove_dir_all(dir);
}

// --------------------------------------------------------------- recording

#[tokio::test]
async fn recording_starts_a_new_file_when_the_pipeline_restarts() {
    let (app, _rx) = test_app();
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
    let dir = crate::app::runtime_dir().join(format!("rec-rot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    crate::recording::start(&app, dir.clone(), None, 30).unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    for g in [1u16, 1, 2] {
        app.hub.publish_video(&key, true, true, g, true);
        for _ in 0..3 {
            app.hub.publish_video(&p, false, false, g, false);
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    // A P-frame of a new generation without a keyframe must not start a file.
    app.hub.publish_video(&p, false, false, 3, false);
    tokio::time::sleep(Duration::from_millis(50)).await;
    app.recorder.stop();
    eventually("recording stopped", 3, || !app.recorder.status.lock().unwrap().active).await;
    let st = app.recorder.status.lock().unwrap().clone();
    assert_eq!(st.files, 2, "{st:?}");
    assert_eq!(crate::recording::list(&dir).len(), 2);
    assert!(st.last_error.is_none());
    let _ = std::fs::remove_dir_all(dir);
}

/// The memory cap for recordings: a recording in memory stops at the cap; with a
/// larger (accepted) cap the same amount keeps going. The cap is the recorder's
/// setting, so the test needs kilobytes, not 100 MB.
#[tokio::test]
async fn recordings_in_memory_stop_at_the_cap_and_a_larger_cap_lets_them_run() {
    let (app, _rx) = test_app();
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
    let big = vec![0x41u8; 20_000];
    for (cap, stops) in [(4_000u64, true), (50_000_000, false)] {
        let dir = crate::app::runtime_dir().join(format!("rec-cap-{cap}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        app.recorder.set_ram_limit(cap);
        crate::recording::start(&app, dir.clone(), None, 30).unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        app.hub.publish_video(&key, true, true, 1, true);
        // Keyframes with a large slice: each closes a cluster, so the file grows on disk.
        for _ in 0..10 {
            let mut f = key.to_vec();
            f.extend_from_slice(&big);
            app.hub.publish_video(&f, true, true, 1, false);
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        if stops {
            eventually("stopped at the cap", 3, || !app.recorder.status.lock().unwrap().active).await;
            let st = app.recorder.status.lock().unwrap().clone();
            assert!(st.last_error.as_deref().unwrap_or("").contains("not enough space"), "{st:?}");
        } else {
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert!(app.recorder.status.lock().unwrap().active, "a larger cap keeps it running");
            app.recorder.stop();
            eventually("recording stopped", 3, || !app.recorder.status.lock().unwrap().active).await;
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A Stop that comes before the recording task waits for it is not lost.
#[tokio::test]
async fn a_stop_right_after_the_start_ends_the_recording() {
    let (app, _rx) = test_app();
    app.hub.set_video_config(Some(tapkvm_proto::VideoConfig {
        codec: "avc1.640028".into(),
        width: 1280,
        height: 720,
        fps: 30,
        bitrate_kbps: 2000,
        level: 3,
    }));
    let dir = crate::app::runtime_dir().join(format!("rec-quick-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    crate::recording::start(&app, dir.clone(), None, 30).unwrap();
    app.recorder.stop();
    eventually("recording stopped", 3, || !app.recorder.status.lock().unwrap().active).await;
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn automatic_clock_moves_are_bounded() {
    let (app, _rx) = test_app();
    let now = crate::events::now_ms();
    assert!(crate::timefix::auto_target_ok(&app, now + 3_600_000, false).is_ok(), "an hour forward is fine");
    assert!(crate::timefix::auto_target_ok(&app, now - 60_000, false).unwrap_err().contains("backwards"));
    assert!(crate::timefix::auto_target_ok(&app, now + 2 * 365 * 86_400_000, false).unwrap_err().contains("year"));
    assert!(crate::timefix::auto_target_ok(&app, now + 2 * 365 * 86_400_000, true).is_ok(), "a TOTP code at that time vouches for it");
    app.db.set_setting("clock.last_good", &((now / 1000) + 7200).to_string()).unwrap();
    assert!(crate::timefix::auto_target_ok(&app, now + 3_600_000, false).unwrap_err().contains("last trusted"));
}

#[tokio::test]
async fn browser_time_is_ignored_when_wrong_or_when_totp_proves_our_clock() {
    let n = clock_netd("bounds");
    let (app, _rx, dir) = test_app_netd("bounds", &n);
    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    let h = Http::from_ip(&app, "10.5.5.6");
    let login = |t: i64, totp: Option<String>| {
        let mut b = json!({ "username": "admin", "password": ADMIN_PW.as_str(), "client_time_ms": t });
        if let Some(c) = totp {
            b["totp"] = c.into();
        }
        b
    };
    // Browser 2 years ahead, no TOTP: refused automatically.
    assert_eq!(h.post("/api/login", login(crate::events::now_ms() + 2 * 365 * 86_400_000, None)).await.status, S::OK);
    // Browser behind: never automatically backwards.
    assert_eq!(h.post("/api/login", login(crate::events::now_ms() - 3_600_000, None)).await.status, S::OK);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(n.sent("set_clock").is_empty(), "{:?}", n.sent("set_clock"));
    // With TOTP valid at OUR time, our clock is right: browser ignored.
    let mut a = Http::from_ip(&app, "10.5.5.7");
    a.login_web("admin", ADMIN_PW.as_str(), None).await;
    assert!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status.is_success(), "elevate before enrolling (A3)");
    let secret = a.post("/api/me/totp/setup", json!({})).await.json["secret"].as_str().unwrap().to_string();
    let now = unix_now();
    a.post("/api/me/totp/enable", json!({ "code": crate::totp::code_at(&secret, now).unwrap() })).await;
    let code = crate::totp::code_at(&secret, now + 30).unwrap();
    assert_eq!(h.post("/api/login", login(crate::events::now_ms() + 600_000, Some(code))).await.status, S::OK);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(n.sent("set_clock").is_empty(), "TOTP at server time proves the server clock");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn moving_the_clock_back_clamps_totp_steps() {
    let n = FakeNetd::start("clamp", |_| NetdResponse::ok(json!({ "delta_ms": -3_600_000 })));
    let (app, _rx, dir) = test_app_netd("clamp", &n);
    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    let uid = app.db.user_by_name("admin").unwrap().unwrap().id;
    app.db.set_totp(uid, Some("JBSWY3DPEHPK3PXP"), true).unwrap();
    let future_step = crate::db::unix_now() / 30 + 1000;
    app.db.set_totp_last_step(uid, future_step).unwrap();
    crate::timefix::apply(&app, crate::events::now_ms() - 3_600_000, "admin browser (admin)", "admin", "10.0.0.5", true).await.unwrap();
    let (_, _, last) = app.db.totp(uid).unwrap();
    assert!(last <= crate::db::unix_now() / 30, "future step clamped ({last})");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn untrusted_clock_prunes_nothing_by_age() {
    let db = crate::db::Db::open_in_memory().unwrap();
    let uid = db.create_user("u", "h", "viewer", "").unwrap();
    let d = db.upsert_device(uid, "tv", "linux", "").unwrap();
    db.create_session("h1", uid, Some(d.id), "device", "", crate::db::unix_now() - 10).unwrap();
    db.exec_raw(
        "INSERT INTO audit(ts, actor, ip, action, target, result, prev_hash, hash) VALUES (1, 'a', '-', 'x', '', 'ok', 'GENESIS', 'h')",
    )
    .unwrap();
    db.insert_events(&[crate::events::Event { ts: 1, level: "info".into(), source: "t".into(), message: "old".into() }]).unwrap();
    db.prune(90, 1000, 365, false, crate::db::unix_now()).unwrap();
    assert_eq!(db.list_device_sessions().unwrap().len(), 0, "expired sessions are not *listed*");
    assert_eq!(db.audit_list(0, None, "").unwrap().len(), 1, "old audit kept while the clock is untrusted");
    assert_eq!(db.query_events("info", "", 0, None).unwrap().len(), 1, "old events kept");
    db.prune(90, 1000, 365, true, crate::db::unix_now()).unwrap();
    assert_eq!(db.query_events("info", "", 0, None).unwrap().len(), 0);
}

#[test]
fn failed_flush_keeps_the_security_flush_pending() {
    let dir = crate::testtmp::dir("ff");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = crate::db::Db::open(&dir.join("tapkvm.db")).unwrap();
    db.create_user("x", "h", "viewer", "").unwrap(); // marks critical
    std::fs::remove_dir_all(&dir).unwrap(); // the SD card "disappears"
    std::thread::sleep(Duration::from_millis(1500));
    assert!(db.critical_due(Duration::from_secs(1)));
    assert!(db.flush().is_err());
    assert!(!db.critical_due(Duration::from_secs(1)), "the wait starts again: no attempt every second");
    assert!(db.critical_due(Duration::ZERO), "still pending, so the 10 s retry happens");
}

#[test]
fn backup_due_when_last_backup_is_in_the_future() {
    let s = crate::monitor::BackupSchedule { every: "weekly".into(), dir: "/media/usb".into(), keep: 7 };
    let now = crate::clock::EARLIEST_SANE + 100 * 86_400;
    assert!(!crate::monitor::backup_due(&s, now - 86_400, now));
    assert!(crate::monitor::backup_due(&s, now + 300 * 86_400, now), "clock was ahead at the last backup");
}

/// D52: SD-card write intervals are adjustable only within safe limits; moving
/// the system log is a root action that needs elevation and is audited.
#[tokio::test]
async fn storage_intervals_have_limits_and_the_journal_needs_elevation() {
    let n = FakeNetd::start("storage", |r| match r["cmd"].as_str() {
        Some("set_journal") => NetdResponse::ok(json!({ "on_sd": r["on_sd"] })),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("storage", &n);
    let mut a = Http::new(&app);
    a.login_web("admin", ADMIN_PW.as_str(), None).await;
    // D93: automatic by default: the settings are the hardware's recommendation.
    let g = a.get("/api/storage").await;
    assert_eq!((g.json["auto"].clone(), g.json["settings"].clone()), (json!(true), g.json["recommended"].clone()));
    assert!(g.json["hardware_summary"].as_str().unwrap().contains("MB memory"));
    // The rest is about values set by hand.
    app.db.set_setting("storage.auto", "0").unwrap();
    let g = a.get("/api/storage").await;
    assert_eq!(g.json["settings"]["flush_minutes"], 10);
    assert_eq!(g.json["limits"]["flush_minutes"], json!([5, 60]));
    let base = json!({ "flush_minutes": 30, "security_flush_seconds": 20, "journal_on_sd": false, "journal_sync_minutes": 15, "journal_max_mb": 64 });
    assert_eq!(a.post("/api/storage", base.clone()).await.status, S::OK, "intervals alone: routine");
    assert_eq!(crate::storage::StorageSettings::load(&app).flush_minutes, 30);
    let mut too_often = base.clone();
    too_often["flush_minutes"] = json!(1);
    assert_eq!(a.post("/api/storage", too_often).await.status, S::BAD_REQUEST, "never too much");
    let mut too_slow = base.clone();
    too_slow["security_flush_seconds"] = json!(3600);
    assert_eq!(a.post("/api/storage", too_slow).await.status, S::BAD_REQUEST, "audit must reach the card fast");
    let mut sd = base.clone();
    sd["journal_on_sd"] = json!(true);
    assert_eq!(a.post("/api/storage", sd.clone()).await.status, S::FORBIDDEN, "system log location needs elevation");
    assert!(n.sent("set_journal").is_empty());
    super::api::elevate_pw(&a).await;
    assert_eq!(a.post("/api/storage", sd).await.status, S::OK);
    assert_eq!(n.sent("set_journal")[0]["on_sd"], true);
    assert!(
        app.db.audit_list(0, None, "").unwrap().iter().any(|e| e.action == "storage.change" && e.target.contains("on the system disk"))
    );
    // Back to automatic: elevated (it can move the system log), the hand-set
    // values are kept for later.
    let mut auto = base.clone();
    auto["auto"] = json!(true);
    assert_eq!(a.post("/api/storage", auto).await.status, S::OK);
    let rec = crate::hwprofile::recommend(crate::hwprofile::current());
    assert_eq!(crate::storage::StorageSettings::load(&app), rec);
    assert_eq!(crate::storage::StorageSettings::load_manual(&app).flush_minutes, 30);
    let _ = std::fs::remove_dir_all(dir);
}

/// D53: the compliance page reports root-side facts, offers only listed fixes,
/// needs compliance.fix + elevation for them, and audits each one.
#[tokio::test]
async fn compliance_checks_and_fixes() {
    let n = FakeNetd::start("compliance", |r| match r["cmd"].as_str() {
        Some("compliance_probe") => NetdResponse::ok(json!({
            "sshd": { "password_auth": true, "root_login": "prohibit-password" },
            "nopasswd_users": ["rpi"],
            "unattended_upgrades": { "installed": false, "enabled": false },
            "firewall": { "nft": true, "has_input_filter": false },
            "wifi_blocked": { "soft": false, "hard": false },
            "lynis": { "installed": false, "running": false, "report": null },
            "busy": [],
            "hotspot_default_password": false,
        })),
        Some("set_ssh_settings") | Some("compliance_fix") | Some("set_sudo_nopasswd") => NetdResponse::ok(json!({})),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("compliance", &n);
    let mut a = Http::new(&app);
    a.login_web("admin", ADMIN_PW.as_str(), None).await;
    let r = a.get("/api/compliance").await;
    assert_eq!(r.status, S::OK);
    let checks = r.json["checks"].as_array().unwrap();
    let get = |id: &str| checks.iter().find(|c| c["id"] == id).unwrap_or_else(|| panic!("{id}")).clone();
    assert_eq!(get("mfa")["status"], "fail", "admin has no authenticator");
    assert_eq!(get("ssh_password")["fix"], "ssh_password_off");
    assert!(get("sudo_nopasswd")["detail"].as_str().unwrap().contains("rpi"));
    assert!(r.json["note"].as_str().unwrap().contains("not a certification"));

    // Fixes: elevated, allow-listed, audited.
    assert_eq!(a.post("/api/compliance/fix", json!({ "id": "ssh_password_off" })).await.status, S::FORBIDDEN);
    super::api::elevate_pw(&a).await;
    assert_eq!(a.post("/api/compliance/fix", json!({ "id": "rm_rf" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/compliance/fix", json!({ "id": "ssh_password_off" })).await.status, S::OK);
    assert_eq!(n.sent("set_ssh_settings")[0]["password_auth"], false);
    assert_eq!(a.post("/api/compliance/fix", json!({ "id": "lynis_install" })).await.status, S::OK);
    assert_eq!(n.sent("compliance_fix")[0]["id"], "lynis_install");
    assert_eq!(a.post("/api/linux-users/sudo", json!({ "name": "rpi", "nopasswd": false })).await.status, S::OK);
    assert_eq!(n.sent("set_sudo_nopasswd")[0]["on"], false);
    let audit = app.db.audit_list(0, None, "").unwrap();
    assert!(audit.iter().any(|e| e.action == "compliance.fix" && e.target == "ssh_password_off"));
    assert!(audit.iter().any(|e| e.action == "linux.user.sudo" && e.target.contains("rpi nopasswd=false")));

    // An Auditor can read the page but not fix anything.
    app.db.create_user("aud", &crate::auth::hash_password("aud-password-1").unwrap(), "viewer", "").unwrap();
    let uid = app.db.user_by_name("aud").unwrap().unwrap().id;
    app.db.set_user_access(uid, &[3], &Default::default()).unwrap();
    let mut au = Http::new(&app);
    assert_eq!(au.login_web("aud", "aud-password-1", None).await.status, S::OK);
    assert_eq!(au.get("/api/compliance").await.status, S::OK);
    assert_eq!(au.post("/api/compliance/fix", json!({ "id": "clock_sync" })).await.status, S::FORBIDDEN);
    let _ = std::fs::remove_dir_all(dir);
}

/// D55: shares are validated before the root helper sees them, need
/// system.manage + elevation, never store the SMB password in the database,
/// and are audited.
#[tokio::test]
async fn network_shares_are_validated_elevated_and_audited() {
    let n = FakeNetd::start("shares", |r| match r["cmd"].as_str() {
        Some("share_save") => NetdResponse::ok(json!({ "mounted": true })),
        Some("share_remove") => NetdResponse::ok(json!({})),
        Some("share_status") => NetdResponse::ok(json!({ "office": { "mounted": true, "free_bytes": 1000, "total_bytes": 2000 } })),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("shares", &n);
    let mut a = Http::new(&app);
    a.login_web("admin", ADMIN_PW.as_str(), None).await;
    let smb = json!({ "share": { "name": "office", "kind": "smb", "server": "nas.local", "path": "backups", "username": "tapkvm" }, "password": "s3cret-pw" });
    assert_eq!(a.post("/api/shares", smb.clone()).await.status, S::FORBIDDEN, "elevation");
    super::api::elevate_pw(&a).await;
    let bad = json!({ "share": { "name": "office", "kind": "nfs", "server": "nas.local", "path": "/x,exec" } });
    assert_eq!(a.post("/api/shares", bad).await.status, S::BAD_REQUEST, "options can't be injected");
    assert!(n.sent("share_save").is_empty(), "invalid shares never reach the root helper");
    assert_eq!(a.post("/api/shares", smb).await.status, S::OK);
    assert_eq!(n.sent("share_save")[0]["password"], "s3cret-pw");
    let stored = app.db.setting("shares.list").unwrap().unwrap();
    assert!(stored.contains("office") && !stored.contains("s3cret"), "password not in the database: {stored}");
    let g = a.get("/api/shares").await;
    assert_eq!(g.json["shares"][0]["mount_point"], "/mnt/tapkvm/office");
    assert_eq!(g.json["shares"][0]["status"]["mounted"], true);
    assert_eq!(a.req("DELETE", "/api/shares/office", None).await.status, S::OK);
    assert_eq!(n.sent("share_remove")[0]["name"], "office");
    let audit = app.db.audit_list(0, None, "").unwrap();
    assert!(audit.iter().any(|e| e.action == "share.save" && !e.target.contains("s3cret")));
    assert!(audit.iter().any(|e| e.action == "share.remove"));

    // Connected devices: anyone with the dashboard; hardware addresses only for network managers.
    let c = a.get("/api/connected").await;
    assert_eq!(c.status, S::OK);
    assert!(c.json["usb"].is_array() && c.json["network"].is_array());
    let _ = std::fs::remove_dir_all(dir);
}

// ------------------------------------------------------- hung shares (item 4)

/// A share whose server is gone must not stall the server: the recordings and
/// backups pages answer "folder not answering" within a few seconds, other
/// requests go on meanwhile, and a start into such a folder creates nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hung_share_answers_not_answering_and_stalls_nothing() {
    use std::time::Instant;
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.server.data_dir = crate::testtmp::dir("hung-share");
    let _ = std::fs::remove_dir_all(&cfg.server.data_dir);
    let (app, _rx) = test_app_with(cfg);
    let storage = crate::storage_locations::internal_root(&app.cfg.server.data_dir);
    let share = storage.join("share");
    std::fs::create_dir_all(share.join("rec")).unwrap();
    app.db.set_setting("recording.dir", &share.join("rec").to_string_lossy()).unwrap();
    app.db.set_setting("backup.dir", &share.join("backups").to_string_lossy()).unwrap();
    let a = super::perms::web(&app, "admin", ADMIN_PW.as_str()).await;
    let other = Http::new(&app);
    app.hub.set_video_config(Some(tapkvm_proto::VideoConfig {
        codec: "avc1.640028".into(),
        width: 1280,
        height: 720,
        fps: 30,
        bitrate_kbps: 2000,
        level: 3,
    }));
    // The share stops answering; a watchdog lets it go after 3 s, so code that
    // waits for it shows up as a 3 s answer instead of hanging the test.
    let g = crate::fsprobe::hang(&share);
    let watchdog = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        drop(g);
    });
    let t0 = Instant::now();
    let (rec, info) = tokio::join!(a.get("/api/recording"), async {
        let r = other.get("/api/info").await;
        (r, t0.elapsed())
    });
    assert_eq!(rec.status, S::OK, "{:?}", rec.json);
    assert!(t0.elapsed() < Duration::from_secs(2), "answered in {:?}", t0.elapsed());
    assert!(info.1 < Duration::from_secs(1), "another request waited {:?}", info.1);
    assert_eq!(rec.json["dir_ok"], false);
    assert!(rec.json["dir_error"].as_str().unwrap().contains(crate::fsprobe::NOT_ANSWERING), "{:?}", rec.json);
    let t1 = Instant::now();
    let b = a.get("/api/backups").await;
    assert!(t1.elapsed() < Duration::from_secs(2), "backups answered in {:?}", t1.elapsed());
    assert_eq!(b.status, S::BAD_REQUEST, "{:?}", b.json);
    assert!(b.json["error"].as_str().unwrap().contains(crate::fsprobe::NOT_ANSWERING), "{:?}", b.json);
    let t2 = Instant::now();
    let into = share.join("new-rec");
    let s = a.post("/api/recording/start", json!({ "dir": into.to_string_lossy() })).await;
    assert!(t2.elapsed() < Duration::from_secs(2), "start answered in {:?}", t2.elapsed());
    assert_eq!(s.status, S::BAD_REQUEST, "{:?}", s.json);
    assert!(s.json["error"].as_str().unwrap().contains(crate::fsprobe::NOT_ANSWERING), "{:?}", s.json);
    assert!(!app.recorder.status.lock().unwrap().active);
    watchdog.join().unwrap();
    // The probe threads have let go by now; nothing was created meanwhile.
    std::thread::sleep(Duration::from_millis(100));
    assert!(!into.exists(), "nothing created in the hung folder");
    let _ = std::fs::remove_dir_all(&app.cfg.server.data_dir);
}

/// Item 5: a recording into a folder the service can't write is refused at
/// once with a clear message and leaves nothing behind.
#[tokio::test]
async fn a_recording_into_a_read_only_folder_is_refused_at_once() {
    use std::os::unix::fs::PermissionsExt;
    if crate::config::is_root() {
        return;
    }
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.server.data_dir = crate::testtmp::dir("rec-readonly");
    let _ = std::fs::remove_dir_all(&cfg.server.data_dir);
    let (app, _rx) = test_app_with(cfg);
    let ro = crate::storage_locations::internal_root(&app.cfg.server.data_dir).join("made-by-hand");
    std::fs::create_dir_all(&ro).unwrap();
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
    // On a disk that wears (an SD card) whatever disk the tests run on: the
    // read-only refusal comes before the wear question, which a folder that
    // can't be used must not ask (GitHub's runners asked it first).
    let _wear = crate::recording::force_wear(&app.cfg.server.data_dir);
    app.hub.set_video_config(Some(tapkvm_proto::VideoConfig {
        codec: "avc1.640028".into(),
        width: 1280,
        height: 720,
        fps: 30,
        bitrate_kbps: 2000,
        level: 3,
    }));
    let a = super::perms::web(&app, "admin", ADMIN_PW.as_str()).await;
    let r = a.post("/api/recording/start", json!({ "dir": ro.to_string_lossy() })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{:?}", r.json);
    assert!(r.json["error"].as_str().unwrap().contains("not writable"), "{:?}", r.json);
    assert!(!app.recorder.status.lock().unwrap().active);
    assert_eq!(std::fs::read_dir(&ro).unwrap().count(), 0, "nothing created");
    assert!(!crate::risk::accepted(&app, crate::risk::RECORDING_WEAR, Some(&ro.to_string_lossy())), "no risk asked or saved");
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = a.post("/api/recording/start", json!({ "dir": ro.to_string_lossy() })).await;
    assert_eq!(r.status, S::CONFLICT, "a folder the service can write, on a wearing disk: the question: {:?}", r.json);
    assert_eq!(r.json["risk"], crate::risk::RECORDING_WEAR, "{:?}", r.json);
    let r = a.post("/api/recording/start", json!({ "dir": ro.to_string_lossy(), "risk_ack": crate::risk::RECORDING_WEAR })).await;
    assert_eq!(r.status, S::OK, "the risk accepted: {:?}", r.json);
    app.recorder.stop();
    eventually("recording stopped", 3, || !app.recorder.status.lock().unwrap().active).await;
    let _ = std::fs::remove_dir_all(&app.cfg.server.data_dir);
}

/// Entries that the retention removes leave one entry that says how many and from when.
#[tokio::test]
async fn the_deletion_of_old_audit_entries_is_in_the_trail() {
    let (app, _rx) = test_app();
    let now = crate::db::unix_now();
    let old = (now - 400 * 86_400) * 1000;
    app.db.audit_rows_at_for_test(&[old, old + 1000, old + 2000]).unwrap();
    app.db.audit("admin", "10.0.0.2", "user.create", "anna", "ok").unwrap();
    let pruned = || app.db.audit_list(0, None, "audit.pruned").unwrap();
    crate::prune_logs(&app, false, now);
    assert!(pruned().is_empty(), "the clock is not trusted");
    crate::prune_logs(&app, true, now);
    let e = pruned();
    assert_eq!(e.len(), 1);
    let (from, to) = (crate::events::fmt_ts(old), crate::events::fmt_ts(old + 2000));
    assert_eq!(e[0].target, format!("3 entries older than 365 days (numbers 1 to 3, {from} to {to})"));
    assert!(app.db.audit_verify().unwrap().ok);
    crate::prune_logs(&app, true, now);
    assert_eq!(pruned().len(), 1, "nothing to delete, nothing to say");
    // Not each hour: the entries that get old during a day go in one step. An old entry
    // about a deletion goes too, so only the newest one counts here.
    let first = pruned()[0].hash.clone();
    let soon = now + 365 * 86_400 + 3600;
    crate::prune_logs(&app, true, soon);
    let second = pruned()[0].hash.clone();
    assert_ne!(second, first);
    app.db.audit_rows_at_for_test(&[(now + 7200) * 1000]).unwrap();
    crate::prune_logs(&app, true, soon + 7200);
    assert_eq!(pruned()[0].hash, second, "the next step is a day later");
    crate::prune_logs(&app, true, soon + 2 * 86_400);
    assert_ne!(pruned()[0].hash, second);
}

/// Old scheduled backups are deleted by the schedule: each run leaves one
/// entry with the new backup and the names of the deleted ones.
#[tokio::test]
async fn a_scheduled_backup_leaves_one_entry_with_what_it_deleted() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    static GONE: AtomicUsize = AtomicUsize::new(0);
    let n = FakeNetd::start("bkgone", |_| {
        let removed: Vec<String> = (0..GONE.load(SeqCst)).map(|i| format!("tapkvm-backup-{i:03}.tapkvmbak")).collect();
        let stuck: &[&str] = if removed.len() == 2 { &["tapkvm-backup-stuck.tapkvmbak"] } else { &[] };
        NetdResponse::ok(
            json!({ "name": "new.tapkvmbak", "path": "/x/new.tapkvmbak", "size": 1, "removed": removed, "not_removed": stuck }),
        )
    });
    let (app, _rx, dir) = test_app_netd("bkgone", &n);
    let mut entries = vec![];
    for gone in [0, 2, 60] {
        GONE.store(gone, SeqCst);
        // Another test can make a backup at this moment: then this one says busy.
        while crate::monitor::backup_now(&app, "scheduled").await.is_err() {
            app.db.set_setting("backup.last_error", "").unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        entries = app.db.audit_list(0, None, "backup.created").unwrap();
        entries.retain(|e| e.result == "ok");
    }
    let said: Vec<&str> = entries.iter().rev().map(|e| e.target.as_str()).collect();
    assert_eq!(said.len(), 3, "one entry for each run: {said:?}");
    assert!(entries.iter().all(|e| e.actor == "system"));
    assert_eq!(said[0], "new.tapkvmbak");
    assert!(said[1].starts_with("new.tapkvmbak") && said[1].contains("keep 7"), "{}", said[1]);
    assert!(said[1].contains("tapkvm-backup-000.tapkvmbak, tapkvm-backup-001.tapkvmbak"), "{}", said[1]);
    assert!(said[1].contains("Could not delete 1 old scheduled backup(s): tapkvm-backup-stuck.tapkvmbak"), "{}", said[1]);
    assert!(!said[2].contains("Could not delete"), "{}", said[2]);
    let made = json!({ "path": "/x/new", "removed": ["a"], "not_removed": ["b", "c"] });
    assert_eq!(crate::monitor::backup_text(&made), "saved /x/new, 1 old backup(s) deleted, 2 old backup(s) could not be deleted");
    assert!(said[2].contains("60") && said[2].contains("tapkvm-backup-000.") && said[2].contains("tapkvm-backup-059."), "{}", said[2]);
    assert!(said[2].len() < 1500, "{}", said[2].len());
    let _ = std::fs::remove_dir_all(dir);
}

/// A failed scheduled backup is in the audit trail once for each reason, not
/// at every new try.
#[tokio::test]
async fn a_failed_scheduled_backup_is_audited_once_for_each_reason() {
    let n = FakeNetd::start("bkfail2", |_| NetdResponse::err("the drive is full"));
    let (app, _rx, dir) = test_app_netd("bkfail2", &n);
    let failed = || -> Vec<(String, String)> {
        let rows = app.db.audit_list(0, None, "backup.created").unwrap();
        rows.into_iter().filter(|r| r.target.contains("full")).map(|r| (r.target, r.result)).collect()
    };
    let mut tries = 0;
    while tries < 3 {
        tries += usize::from(crate::monitor::backup_now(&app, "scheduled").await.unwrap_err().contains("full"));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(failed(), [("the drive is full".to_string(), "failed".to_string())]);
    let _ = std::fs::remove_dir_all(dir);
}

/// The reason of a failure can be known already: 1.4.0 stored it, or a backup
/// by hand failed first. The first failure of the schedule is still audited, and
/// so is the same failure after a scheduled backup that worked.
#[tokio::test]
async fn a_failed_scheduled_backup_is_audited_although_the_reason_was_seen_before() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    static FULL: AtomicBool = AtomicBool::new(true);
    let n = FakeNetd::start("bkfail3", |_| {
        if FULL.load(SeqCst) {
            NetdResponse::err("the drive is full")
        } else {
            NetdResponse::ok(json!({ "name": "n.tapkvmbak", "removed": [] }))
        }
    });
    let (app, _rx, dir) = test_app_netd("bkfail3", &n);
    let failed = || app.db.audit_list(0, None, "backup.created").unwrap().iter().filter(|r| r.result == "failed").count();
    // Another test can make a backup at this moment: then this one says busy.
    let run = async |kind: &str| {
        loop {
            match crate::monitor::backup_now(&app, kind).await {
                Err(e) if e.contains("being made already") => tokio::time::sleep(Duration::from_millis(10)).await,
                r => break r.is_ok(),
            }
        }
    };
    app.db.set_setting("backup.last_error", "the drive is full").unwrap();
    for _ in 0..2 {
        assert!(!run("scheduled").await);
        assert_eq!(failed(), 1);
    }
    FULL.store(false, SeqCst);
    assert!(run("manual").await);
    FULL.store(true, SeqCst);
    assert!(!run("scheduled").await);
    assert_eq!(failed(), 1, "a backup by hand does not end the failure of the schedule");
    FULL.store(false, SeqCst);
    assert!(run("scheduled").await);
    FULL.store(true, SeqCst);
    assert!(!run("manual").await);
    assert_eq!(failed(), 1, "a backup by hand has its own entry");
    assert!(!run("scheduled").await);
    assert_eq!(failed(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

/// "Automatic" decides where the system log goes: a change of it from the
/// command line reaches the system, as from the page.
#[tokio::test]
async fn automatic_storage_from_the_command_line_moves_the_system_log() {
    let n = FakeNetd::start("storage-auto", |_| NetdResponse::ok(json!({})));
    let (app, _rx, dir) = test_app_netd("storage-auto", &n);
    app.db.set_setting("storage.auto", "0").unwrap();
    app.db.set_setting("storage.journal_max_mb", "77").unwrap();
    for (i, v) in [None, Some("0")].into_iter().enumerate() {
        let c = crate::control::Ctl::ConfigCommit { changes: vec![("storage.auto".into(), v.map(String::from))] };
        crate::control::execute(&app.db, Some(&app), c).await.unwrap();
        let sent = n.sent("set_journal");
        assert_eq!(sent.len(), i + 1, "{sent:?}");
        let s = crate::storage::StorageSettings::load(&app);
        assert_eq!((sent[i]["on_sd"].clone(), sent[i]["max_mb"].clone()), (json!(s.journal_on_sd), json!(s.journal_max_mb)));
    }
    assert_eq!(n.sent("set_journal")[1]["max_mb"], 77);
    let _ = std::fs::remove_dir_all(dir);
}

/// After a restore, a share that the helper refuses is not "mounted again".
#[tokio::test]
async fn a_restore_says_which_shares_did_not_mount() {
    let run = |name: &'static str, bad: &'static str| async move {
        let n = FakeNetd::start(name, move |r| match r["cmd"].as_str() {
            Some("share_save") if r["share"]["name"] == bad => NetdResponse::err("mounting failed: host down"),
            _ => NetdResponse::ok(json!({})),
        });
        let (app, _rx, dir) = test_app_netd(name, &n);
        let share = |n: &str| json!({ "name": n, "kind": "nfs", "server": "nas.example", "path": "/export" });
        app.db.set_setting("shares.list", &json!([share("good"), share("films")]).to_string()).unwrap();
        crate::restore_sync::sync_system(&app).await;
        let r = app.db.audit_list(0, None, "restore.sync").unwrap().remove(0);
        let _ = std::fs::remove_dir_all(dir);
        (r.target, r.result)
    };
    let (what, result) = run("restore-shares", "films").await;
    assert_eq!(result, "failed");
    assert!(what.contains("share films: mounting failed: host down"), "{what}");
    assert!(what.contains("mounted again: good") && !what.contains("good, films"), "{what}");
    let (what, result) = run("restore-shares-ok", "none").await;
    assert_eq!((what.as_str(), result.as_str()), ("mounted again: good, films", "ok"));
}
