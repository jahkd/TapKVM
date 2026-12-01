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
        Some("backup_to_dir") => NetdResponse::ok(
            json!({ "path": format!("{}/tapkvm-backup-x-1.tar.gz", r["dir"].as_str().unwrap_or("")), "size": 1234, "removed": [] }),
        ),
        Some("restart_server") => NetdResponse::ok(json!({})),
        _ => NetdResponse::err("unexpected request"),
    })
}

async fn admin(app: &Arc<App>) -> Http {
    let mut h = Http::new(app);
    assert_eq!(h.login_web("admin", ADMIN_PW, None).await.status, S::OK);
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
    let d = crate::timefix::apply(&app, target, "https (2 sources)", "system", true).await.unwrap();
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
    let login = |t: i64| json!({ "username": "admin", "password": ADMIN_PW, "client_time_ms": t });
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
        .post("/api/login", json!({ "username": "viewer", "password": VIEWER_PW, "device": { "name": "tv", "platform": "linux" }, "client_time_ms": crate::events::now_ms() + 600_000 }))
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
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW })).await.status, S::OK);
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
    app.db.set_setting("backup.dir", "/media/usb/tapkvm").unwrap();
    app.db.set_setting("backup.keep", "3").unwrap();
    let r = crate::monitor::backup_now(&app).await.unwrap();
    assert_eq!(r["size"], 1234);
    let req = &n.sent("backup_to_dir")[0];
    assert_eq!((req["dir"].as_str(), req["keep"].as_u64()), (Some("/media/usb/tapkvm"), Some(3)));
    assert!(!std::path::Path::new(req["db_snapshot"].as_str().unwrap()).exists(), "snapshot removed afterwards");
    let st = crate::monitor::backup_status(&app);
    assert!(st["last"].is_i64() && st["last_error"].is_null() && st["reminder"] == false, "{st}");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn failing_backup_is_reported_and_kept_in_status() {
    let n = FakeNetd::start("bkfail", |_| NetdResponse::err("backup directory does not exist: /media/usb (is the USB drive mounted?)"));
    let (app, _rx, dir) = test_app_netd("bkfail", &n);
    app.db.set_setting("backup.dir", "/media/usb").unwrap();
    let e = crate::monitor::backup_now(&app).await.unwrap_err();
    assert!(e.contains("USB drive"), "{e}");
    assert!(crate::monitor::backup_status(&app)["last_error"].as_str().unwrap().contains("USB"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn tls_upload_restarts_the_server_via_netd() {
    let n = clock_netd("tlsr");
    let (app, _rx, dir) = test_app_netd("tlsr", &n);
    crate::tls::ensure(&dir, "pi").unwrap();
    let a = admin(&app).await;
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW })).await.status, S::OK);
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
    tokio::spawn(crate::alerts::run(app.clone()));
    tokio::time::sleep(Duration::from_millis(100)).await;
    let ev = |level: &str, msg: &str| crate::events::Event {
        ts: crate::events::now_ms(),
        level: level.into(),
        source: "input".into(),
        message: msg.into(),
    };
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
    assert_eq!(msgs.len(), 2, "{msgs:?}");
    assert!(msgs[0].contains("#5") && msgs[1].contains("setup hotspot"));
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

// ------------------------------------------------------------- DB upgrade

/// A database written by the first release (no TOTP columns, no recovery
/// codes table) opens, is migrated and keeps its users.
#[test]
fn database_from_first_release_is_migrated() {
    let dir = std::env::temp_dir().join(format!("tapkvm-mig-{}", std::process::id()));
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
