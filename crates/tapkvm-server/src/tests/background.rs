//! Background jobs against local stand-ins: a fake root helper, scripted
//! programs (`netd_tools::host`), local TCP/UDP/TLS collectors. Never the network.
#![cfg(unix)]

use super::{FakeNetd, test_app, test_app_netd};
use crate::audit_forward::{self as af, Record};
use crate::netctl::NetdResponse;
use crate::netd_tools::host::script::{Script, machine};
use crate::netd_tools::host::with;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn rec(id: i64, target: &str) -> Record {
    Record {
        id,
        ts: 1_780_000_000_123,
        actor: "alice".into(),
        ip: "10.0.0.5".into(),
        action: "settings.change".into(),
        target: target.into(),
        result: "ok".into(),
        hash: "ab".repeat(32),
    }
}

// ------------------------------------------------------------------ audit forwarding

#[tokio::test]
async fn entries_reach_a_udp_collector() {
    let (app, _rx) = test_app();
    let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    app.db.set_setting("audit.forward.target", &format!("udp://127.0.0.1:{}", sock.local_addr().unwrap().port())).unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(af::QUEUE);
    tokio::spawn(af::run(app.clone(), rx));
    tx.send(rec(7, "udp-entry")).await.unwrap();
    let mut buf = [0u8; 4096];
    let n = tokio::time::timeout(Duration::from_secs(10), sock.recv(&mut buf)).await.unwrap().unwrap();
    let m = String::from_utf8_lossy(&buf[..n]);
    assert!(m.starts_with("<165>1 ") && m.contains("target=\"udp-entry\""), "one datagram per entry, no framing: {m}");
    let st = af::status();
    assert!(st["sent"].as_u64().unwrap() >= 1 && st["queue_size"] == af::QUEUE);
}

#[tokio::test]
async fn forwarding_off_or_misconfigured_sends_nothing() {
    let (app, _rx) = test_app();
    let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(af::QUEUE);
    tokio::spawn(af::run(app.clone(), rx));
    tx.send(rec(1, "off")).await.unwrap(); // no target: the local trail has it
    app.db.set_setting("audit.forward.target", "http://clear.text/").unwrap();
    tx.send(rec(2, "bad")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    app.db.set_setting("audit.forward.target", &format!("udp://127.0.0.1:{}", sock.local_addr().unwrap().port())).unwrap();
    tx.send(rec(3, "on")).await.unwrap();
    let mut buf = [0u8; 4096];
    let n = tokio::time::timeout(Duration::from_secs(10), sock.recv(&mut buf)).await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).contains("target=\"on\""), "the first entry to go out is the one sent while it was on");
    drop(tx); // the task ends with its queue
}

#[tokio::test]
async fn the_last_entry_is_sent_and_waited_for() {
    use tokio::io::AsyncReadExt;
    let (app, _rx) = test_app();
    let db = &app.db;
    assert_eq!(af::send_now(db, &rec(1, "x"), Duration::from_secs(5)).await, Ok(false), "forwarding off");
    db.set_setting("audit.forward.target", "ftp://x:1").unwrap();
    assert!(af::send_now(db, &rec(1, "x"), Duration::from_secs(5)).await.is_err());
    // UDP
    let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    db.set_setting("audit.forward.target", &format!("udp://127.0.0.1:{}", sock.local_addr().unwrap().port())).unwrap();
    assert_eq!(af::send_now(db, &rec(2, "reset"), Duration::from_secs(5)).await, Ok(true));
    let mut buf = [0u8; 4096];
    let n = sock.recv(&mut buf).await.unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).contains("target=\"reset\""));
    // TCP, closed politely so the bytes leave before the process ends.
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{}", l.local_addr().unwrap().port())).unwrap();
    let server = tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut all = String::new();
        s.read_to_string(&mut all).await.unwrap();
        all
    });
    assert_eq!(af::send_now(db, &rec(3, "tcp-last"), Duration::from_secs(5)).await, Ok(true));
    let got = server.await.unwrap();
    assert!(got.contains("target=\"tcp-last\"") && got.split(' ').next().unwrap().parse::<usize>().is_ok(), "octet counted: {got}");
    // Nothing listening: an error, not a hang.
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{closed}")).unwrap();
    assert!(af::send_now(db, &rec(4, "x"), Duration::from_secs(5)).await.unwrap_err().contains("127.0.0.1"));
}

/// A self-signed collector, trusted by its pinned SHA-256.
fn tls_collector() -> (tokio_rustls::TlsAcceptor, String) {
    use sha2::{Digest, Sha256};
    let kp = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap().self_signed(&kp).unwrap();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(kp.serialize_der()));
    let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], key)
        .unwrap();
    (tokio_rustls::TlsAcceptor::from(Arc::new(cfg)), hex::encode(Sha256::digest(cert.der().as_ref())))
}

#[tokio::test]
async fn tls_collectors_are_trusted_only_by_their_pinned_certificate() {
    use tokio::io::AsyncReadExt;
    let (app, _rx) = test_app();
    let (acceptor, fp) = tls_collector();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    app.db.set_setting("audit.forward.target", &format!("tls://localhost:{port}")).unwrap();
    app.db.set_setting("audit.forward.tls_fingerprint", &fp.to_uppercase()).unwrap();
    let server = tokio::spawn(async move {
        let mut out = vec![];
        for _ in 0..2 {
            let (s, _) = l.accept().await.unwrap();
            out.push(match acceptor.accept(s).await {
                Ok(mut t) => {
                    let mut all = String::new();
                    let _ = t.read_to_string(&mut all).await;
                    all
                }
                Err(e) => format!("refused: {e}"),
            });
        }
        out
    });
    assert_eq!(af::send_now(&app.db, &rec(1, "over-tls"), Duration::from_secs(10)).await, Ok(true));
    // Another certificate's fingerprint: the handshake is refused.
    app.db.set_setting("audit.forward.tls_fingerprint", &"00".repeat(32)).unwrap();
    let e = af::send_now(&app.db, &rec(2, "x"), Duration::from_secs(10)).await.unwrap_err();
    assert!(e.contains("not the pinned one"), "{e}");
    let got = server.await.unwrap();
    assert!(got[0].contains("target=\"over-tls\""), "{got:?}");
    // A collector that never answers the handshake: the limit holds.
    let mute = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    app.db.set_setting("audit.forward.target", &format!("tls://localhost:{}", mute.local_addr().unwrap().port())).unwrap();
    let e = af::send_now(&app.db, &rec(3, "x"), Duration::from_secs(1)).await.unwrap_err();
    assert!(e.contains("no answer within 1 s"), "{e}");
}

#[tokio::test]
async fn the_queue_waits_for_a_collector_that_comes_back() {
    use tokio::io::AsyncReadExt;
    let (app, _rx) = test_app();
    let (acceptor, fp) = tls_collector();
    // Nothing listens yet: the entry is kept and retried.
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    app.db.set_setting("audit.forward.target", &format!("tls://localhost:{port}")).unwrap();
    app.db.set_setting("audit.forward.tls_fingerprint", &fp).unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(af::QUEUE);
    tokio::spawn(af::run(app.clone(), rx));
    tx.send(rec(1, "kept")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let l = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let (s, _) = tokio::time::timeout(Duration::from_secs(10), l.accept()).await.unwrap().unwrap();
    let mut t = acceptor.accept(s).await.unwrap();
    let mut buf = [0u8; 4096];
    let n = tokio::time::timeout(Duration::from_secs(10), t.read(&mut buf)).await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).contains("target=\"kept\""), "nothing lost while the collector was away");
}

// ------------------------------------------------------------------ clock (D40)

/// RFC 7231 date for `t` (unix seconds).
fn http_date(t: i64) -> String {
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    // Civil date from days (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let wd = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][days.rem_euclid(7) as usize];
    let mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(m - 1) as usize];
    format!("{wd}, {d:02} {mon} {y} {:02}:{:02}:{:02} GMT", secs / 3600, secs / 60 % 60, secs % 60)
}

fn head(t: i64) -> String {
    format!("HTTP/2 200\r\ndate: {}\r\n\r\n", http_date(t))
}

#[test]
fn the_test_dates_read_back() {
    for t in [784_111_777, 1_796_205_600, 1_956_441_599] {
        assert_eq!(crate::timefix::parse_http_date(&http_date(t)), Some(t), "{}", http_date(t));
    }
}

/// A root helper that sets the clock (reporting `delta`) and answers NTP refreshes with `ntp`.
fn clock_netd(name: &str, delta: i64, ntp: Arc<Mutex<NetdResponse>>) -> FakeNetd {
    FakeNetd::start(name, move |r| match r["cmd"].as_str() {
        Some("set_clock") => NetdResponse::ok(json!({ "delta_ms": delta, "source": r["source"] })),
        Some("ntp_refresh") => ntp.lock().unwrap().clone(),
        _ => NetdResponse::err("unexpected"),
    })
}

fn sources(app: &crate::app::App, n: usize) {
    let s: Vec<String> = (0..n).map(|i| format!("https://time{i}.example")).collect();
    app.db.set_setting("clock.https_sources", &s.join(",")).unwrap();
}

#[tokio::test]
async fn https_time_corrects_the_clock_when_the_sources_agree() {
    let ntp = Arc::new(Mutex::new(NetdResponse::ok(json!({}))));
    let n = clock_netd("tf-https", -90_000, ntp);
    let (app, _rx, _) = test_app_netd("tf-https", &n);
    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    sources(&app, 3);
    let behind = crate::db::unix_now() + 3600;
    let s = Script::new()
        .on("curl -sS -I --max-time 8 --proto =https https://time2", Err("Could not resolve host"))
        .on_fn("curl", move |_| Ok(head(behind)));
    let (fk, _, _) = machine("tf-https", s);
    let r = with(fk, crate::timefix::try_https(&app)).await;
    assert_eq!(r["result"]["delta_ms"], -90_000, "{r}");
    assert_eq!(r["sources"][2]["error"], "Could not resolve host");
    assert_eq!(r["sources"][0]["verified_tls"], true);
    let fix = app.clock.last_fix.lock().unwrap().clone().unwrap();
    assert!(fix.trusted && fix.source == "https (2 sources)", "{fix:?}");
    assert!(app.db.setting("clock.last_good").unwrap().is_some(), "a trusted time becomes the floor");
    assert!(app.db.audit_list(20, None, "").unwrap().iter().any(|a| a.action == "clock.set" && a.target.starts_with("https (2 sources)")));
    assert!(n.requests.lock().unwrap().iter().any(|q| q["cmd"] == "set_clock"));
}

#[tokio::test]
async fn a_clock_within_two_seconds_is_left_alone_and_disagreement_changes_nothing() {
    let (app, _rx) = test_app();
    sources(&app, 2);
    let (fk, _, _) = machine("tf-ok", Script::new().on_fn("curl", |_| Ok(head(crate::db::unix_now()))));
    let r = with(fk, crate::timefix::try_https(&app)).await;
    assert_eq!(r["result"]["unchanged"], true, "{r}");
    assert_eq!(app.clock.last_fix.lock().unwrap().as_ref().unwrap().source, "https (checked, no change)");
    // Two sources a day apart: no answer.
    let now = crate::db::unix_now();
    let s = Script::new()
        .on("curl -sS -I --max-time 8 --proto =https https://time0", Ok(head(now).as_str()))
        .on("curl", Ok(head(now + 86_400).as_str()));
    let (fk, _, _) = machine("tf-disagree", s);
    let r = with(fk, crate::timefix::try_https(&app)).await;
    assert_eq!(r["result"]["error"], "sources did not answer or did not agree");
    // No Date header.
    let (fk, _, _) = machine("tf-nodate", Script::new().on("curl", Ok("HTTP/2 200\r\n\r\n")));
    let r = with(fk, crate::timefix::try_https(&app)).await;
    assert_eq!(r["sources"][0]["error"], "no Date header");
    // Turned off.
    app.db.set_setting("clock.https_enabled", "0").unwrap();
    assert_eq!(crate::timefix::try_https(&app).await, json!({ "skipped": "HTTPS time is turned off" }));
}

#[tokio::test]
async fn a_clock_too_far_behind_for_tls_asks_again_unverified_but_only_forward() {
    let later = crate::db::unix_now() + 30 * 86_400;
    let s = Script::new()
        .on_fn("curl -sS -I --max-time 8 --proto =https -k", move |_| Ok(head(later)))
        .on("curl", Err("curl: (60) SSL certificate problem: certificate is not yet valid"));
    let (fk, s, _) = machine("tf-unverified", s);
    let srcs: Vec<String> = vec!["https://a.example".into(), "https://b.example".into(), "ftp://bad".into()];
    let (off, report, verified) = with(fk, crate::timefix::https_offset(&srcs, false)).await;
    assert!(!verified && report.len() == 2, "invalid sources are never asked: {report:?}");
    assert!(off.unwrap() > 29 * 86_400_000);
    assert_eq!(report[0]["verified_tls"], false);
    assert_eq!(s.calls().iter().filter(|c| c.contains(" -k ")).count(), 2);
    // Any other certificate problem looks like an interceptor: never retried unverified.
    let (fk, s, _) = machine("tf-mitm", Script::new().on("curl", Err("curl: (60) SSL certificate problem: self-signed certificate")));
    let (off, _, verified) = with(fk, crate::timefix::https_offset(&srcs, false)).await;
    assert!(off.is_none() && verified);
    assert!(!s.calls().iter().any(|c| c.contains(" -k ")));
}

#[tokio::test]
async fn ntp_syncs_are_recorded_by_where_the_time_came_from() {
    let ntp = Arc::new(Mutex::new(NetdResponse::ok(json!({ "sync": { "synced": true, "via": "internet" } }))));
    let n = clock_netd("tf-ntp", 0, ntp.clone());
    let (app, _rx, _) = test_app_netd("tf-ntp", &n);
    app.db.set_setting("clock.ntp_servers", "ntp.lan").unwrap();
    assert_eq!(crate::timefix::sync_now(&app, "run from the Jobs page").await.unwrap(), "synchronised from the internet");
    assert_eq!(n.requests.lock().unwrap()[0]["extra"], json!(["ntp.lan"]));
    *ntp.lock().unwrap() = NetdResponse::ok(json!({ "sync": { "synced": true, "via": "local" } }));
    assert_eq!(crate::timefix::sync_now(&app, "hourly").await.unwrap(), "synchronised from the local network");
    *ntp.lock().unwrap() = NetdResponse::ok(json!({ "sync": { "synced": false } }));
    assert_eq!(crate::timefix::sync_now(&app, "hourly").await.unwrap_err(), "no NTP server answered");
    *ntp.lock().unwrap() = NetdResponse::err("timesyncd missing");
    assert!(crate::timefix::sync_now(&app, "hourly").await.is_err());
    assert_eq!(crate::timefix::push_ntp(&app, false).await.unwrap_err(), "timesyncd missing");
    let h: Value = serde_json::from_str(&app.db.setting("job.time_sync.history").unwrap().unwrap()).unwrap();
    assert_eq!(h.as_array().unwrap().len(), 4);
    assert_eq!((h[3]["by"].clone(), h[2]["by"].clone(), h[0]["ok"].clone()), (json!("admin"), json!("schedule"), json!(false)));
    // Without a root helper at all.
    let (app, _rx) = test_app();
    assert!(crate::timefix::push_ntp(&app, false).await.is_err());
}

#[tokio::test]
async fn the_clock_never_runs_behind_the_last_trusted_time() {
    let ntp = Arc::new(Mutex::new(NetdResponse::ok(json!({}))));
    let n = clock_netd("tf-floor", 5_000, ntp);
    let (app, _rx, _) = test_app_netd("tf-floor", &n);
    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    assert!(crate::timefix::apply_floor(&app).await.is_none(), "no floor yet");
    let floor = crate::db::unix_now() + 3600;
    app.db.set_setting("clock.last_good", &floor.to_string()).unwrap();
    assert_eq!(crate::timefix::apply_floor(&app).await, Some(Ok(5_000)));
    let fix = app.clock.last_fix.lock().unwrap().clone().unwrap();
    assert!(!fix.trusted && fix.source == "last known time", "the floor is not a trusted source");
    assert_eq!(crate::timefix::floor_secs(&app), floor);
    // NTP has it: nothing to do.
    *app.clock.synced_override.lock().unwrap() = Some(Some(true));
    assert!(crate::timefix::apply_floor(&app).await.is_none());
}

#[tokio::test]
async fn a_backward_correction_resets_used_totp_steps_and_helper_errors_are_reported() {
    let n = FakeNetd::start("tf-back", |_| NetdResponse::ok(json!({ "delta_ms": -60_000 })));
    let (app, _rx, _) = test_app_netd("tf-back", &n);
    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    let d = crate::timefix::apply(&app, crate::events::now_ms() - 60_000, "admin browser", "admin", "10.0.0.1", true).await.unwrap();
    assert_eq!(d, -60_000);
    let n = FakeNetd::start("tf-refused", |_| NetdResponse::err("refusing an implausible time"));
    let (app, _rx, _) = test_app_netd("tf-refused", &n);
    *app.clock.synced_override.lock().unwrap() = Some(Some(false));
    assert_eq!(crate::timefix::apply(&app, 0, "x", "system", "-", false).await.unwrap_err(), "refusing an implausible time");
}

#[test]
fn automatic_corrections_only_move_forward_and_not_too_far() {
    use crate::timefix::{AUTO_MAX_FORWARD_SECS, auto_target_ok};
    let (app, _rx) = test_app();
    let now = crate::events::now_ms();
    assert!(auto_target_ok(&app, now - 10_000, false).unwrap_err().contains("backwards"));
    assert!(auto_target_ok(&app, now + 60_000, false).is_ok());
    let far = now + (AUTO_MAX_FORWARD_SECS + 86_400) * 1000;
    assert!(auto_target_ok(&app, far, false).unwrap_err().contains("more than a year ahead"));
    assert!(auto_target_ok(&app, far, true).is_ok(), "a TOTP code vouches for it");
    app.db.set_setting("clock.last_good", &(crate::db::unix_now() + 7200).to_string()).unwrap();
    assert!(auto_target_ok(&app, now + 60_000, false).unwrap_err().contains("earlier than the last trusted time"));
}

#[tokio::test]
async fn internet_checks_only_try_https_hosts() {
    let (app, _rx) = test_app();
    // Port 443 on loopback is closed here; an empty host is skipped.
    app.db.set_setting("clock.https_sources", "https://,https://127.0.0.1/x").unwrap();
    assert!(!crate::timefix::internet_up(&app).await);
}

// ------------------------------------------------------------------ jobs (D133)

fn jobs_netd(name: &str) -> FakeNetd {
    FakeNetd::start(name, |r| match r["cmd"].as_str() {
        Some("lynis_update") => NetdResponse::ok(json!({ "message": "Lynis 3.1.8 is the newest release" })),
        Some("needrestart_status") => {
            NetdResponse::ok(json!({ "installed": true, "services": [{ "name": "ssh.service" }], "kernel": { "reboot": true } }))
        }
        Some("compliance_fix") => NetdResponse::err("Lynis is not installed"),
        Some("reboot") => NetdResponse::ok(json!("rebooting")),
        Some("ntp_refresh") => NetdResponse::ok(json!({ "sync": { "synced": true, "via": "internet" } })),
        _ => NetdResponse::ok(json!({})),
    })
}

#[tokio::test]
async fn jobs_run_through_the_root_helper_and_keep_their_history() {
    use crate::jobs::{find, run, view};
    let n = jobs_netd("jobs-run");
    let (app, _rx, _) = test_app_netd("jobs-run", &n);
    assert_eq!(run(&app, "lynis_update", "admin").await.unwrap(), "Lynis 3.1.8 is the newest release");
    assert_eq!(run(&app, "restarts", "admin").await.unwrap(), "1 service(s) need a restart; a newer kernel waits for a restart");
    assert_eq!(run(&app, "lynis_scan", "admin").await.unwrap_err(), "Lynis is not installed");
    assert_eq!(run(&app, "time_sync", "admin").await.unwrap(), "synchronised from the internet");
    assert!(run(&app, "nope", "admin").await.unwrap_err().contains("unknown job nope"));
    // A restart by hand is noted and audited before the helper is asked.
    assert_eq!(run(&app, "reboot_weekly", "admin").await.unwrap(), "restarting the device (run by hand)");
    assert!(n.requests.lock().unwrap().iter().any(|q| q["cmd"] == "reboot"));
    assert!(app.db.audit_list(20, None, "").unwrap().iter().any(|a| a.action == "system.reboot" && a.target == "reboot_weekly"));
    let v = view(&app, find("lynis_scan").unwrap());
    assert_eq!((v["ok"].clone(), v["result"].clone(), v["can_run"].clone()), (json!(false), json!("Lynis is not installed"), json!(true)));
    assert_eq!(v["history"][0]["by"], "admin");
    let v = view(&app, find("restarts").unwrap());
    assert!(v["next"].as_i64().unwrap() > v["last"].as_i64().unwrap(), "next run after the last: {v}");
    // The jobs that run on their own say how often.
    for (id, schedule) in [("log_prune", "hourly"), ("firewall_check", "off (firewall disabled)")] {
        assert_eq!(view(&app, find(id).unwrap())["schedule"], schedule, "{id}");
    }
    assert!(view(&app, find("save_to_sd").unwrap())["schedule"].as_str().unwrap().starts_with("every "));
    assert!(view(&app, find("backup").unwrap())["schedule"].is_string());
    // needrestart not installed; a helper error.
    let n = FakeNetd::start("jobs-run2", |r| match r["cmd"].as_str() {
        Some("needrestart_status") => NetdResponse::ok(json!({ "installed": false })),
        _ => NetdResponse::err("helper down"),
    });
    let (app, _rx, _) = test_app_netd("jobs-run2", &n);
    assert_eq!(run(&app, "restarts", "admin").await.unwrap(), "needrestart isn't installed: nothing to check");
    assert_eq!(run(&app, "lynis_update", "admin").await.unwrap_err(), "helper down");
}
