//! Background jobs against local stand-ins: a fake root helper, scripted
//! programs (`netd_tools::host`), local TCP/UDP/TLS collectors. Never the network.
#![cfg(unix)]

use super::{FakeNetd, test_app, test_app_netd};
use crate::audit_forward::{self as af, Record};
use crate::netctl::NetdResponse;
use crate::netd_tools::host::script::{Script, machine};
use crate::netd_tools::host::with;
use serde_json::json;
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
    let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(tapkvm_reach::tls::provider()))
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

/// D192: the connection is dead (here: the collector closed it), and the entry written to
/// it is lost on the way. After an address change the box connects at once and sends
/// that entry again, before the next one.
#[tokio::test]
async fn an_entry_sent_on_a_dead_connection_is_sent_again_after_an_address_change() {
    use tokio::io::AsyncReadExt;
    async fn read_until(s: &mut tokio::net::TcpStream, what: &str) -> String {
        let (mut got, mut buf) = (String::new(), [0u8; 4096]);
        while !got.contains(what) {
            let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf)).await.expect("no entry").unwrap();
            assert!(n > 0, "closed before {what}: {got}");
            got.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        got
    }
    let (app, _rx) = test_app();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    app.db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{}", l.local_addr().unwrap().port())).unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(af::QUEUE);
    tokio::spawn(af::run(app.clone(), rx));
    tx.send(rec(1, "arrived")).await.unwrap();
    let (mut s, _) = l.accept().await.unwrap();
    read_until(&mut s, "target=\"arrived\"").await;
    drop(s);
    tokio::time::sleep(Duration::from_millis(100)).await;
    tx.send(rec(2, "lost-on-the-way")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    app.addresses.moved.send_modify(|n| *n += 1);
    let (mut s, _) = tokio::time::timeout(Duration::from_secs(5), l.accept()).await.expect("no new connection").unwrap();
    let got = read_until(&mut s, "target=\"lost-on-the-way\"").await;
    assert!(!got.contains("arrived"), "an entry that arrived is not sent twice: {got}");
    tx.send(rec(3, "after")).await.unwrap();
    read_until(&mut s, "target=\"after\"").await;
}

/// The same without an address change: the next entry finds the dead connection, and
/// the entry before it is not lost.
#[tokio::test]
async fn an_entry_sent_on_a_closed_connection_is_sent_again_with_the_next_one() {
    use tokio::io::AsyncReadExt;
    let (app, _rx) = test_app();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    app.db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{}", l.local_addr().unwrap().port())).unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(af::QUEUE);
    tokio::spawn(af::run(app.clone(), rx));
    tx.send(rec(1, "one")).await.unwrap();
    let (mut s, _) = l.accept().await.unwrap();
    let mut buf = [0u8; 4096];
    assert!(s.read(&mut buf).await.unwrap() > 0);
    drop(s);
    for (i, t) in [(2, "two"), (3, "three")] {
        tokio::time::sleep(Duration::from_millis(100)).await;
        tx.send(rec(i, t)).await.unwrap();
    }
    let (mut s, _) = tokio::time::timeout(Duration::from_secs(5), l.accept()).await.expect("no new connection").unwrap();
    let mut got = String::new();
    while !got.contains("target=\"three\"") {
        let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf)).await.expect("no entry").unwrap();
        assert!(n > 0);
        got.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    let (two, three) = (got.find("target=\"two\""), got.find("target=\"three\""));
    assert!(two.is_some() && two < three, "in order, none lost: {got}");
}

/// A collector that takes the connection and closes it, for example because it wants a client
/// certificate: the box waits longer after each try. It does not connect in a tight loop.
#[tokio::test]
async fn a_collector_that_closes_each_connection_is_not_asked_without_a_pause() {
    let (app, _rx) = test_app();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    app.db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{}", l.local_addr().unwrap().port())).unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(af::QUEUE);
    tokio::spawn(af::run(app.clone(), rx));
    // Entries come all the time, so each closed connection is noticed at once.
    tokio::spawn(async move {
        for i in 0..100_000 {
            let _ = tx.try_send(rec(i, "one of many"));
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    let mut tries = 0;
    let end = tokio::time::Instant::now() + Duration::from_millis(3500);
    while let Ok(Ok((s, _))) = tokio::time::timeout_at(end, l.accept()).await {
        // After the first entry, so that the connection counts as made. The unread data makes
        // the close a reset.
        let _ = tokio::time::timeout_at(end, s.readable()).await;
        drop(s);
        tries += 1;
    }
    assert!((2..=4).contains(&tries), "{tries} connections in 3.5 s: at least 1 s between two");
}

/// The collector is dead and an administrator sets another one: the entries that did not
/// arrive go to the new collector, whatever its kind.
#[tokio::test]
async fn entries_that_did_not_arrive_go_to_the_new_collector() {
    use tokio::io::AsyncReadExt;
    for udp in [false, true] {
        let (app, _rx) = test_app();
        let old = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        app.db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{}", old.local_addr().unwrap().port())).unwrap();
        let (tx, rx) = tokio::sync::mpsc::channel(af::QUEUE);
        tokio::spawn(af::run(app.clone(), rx));
        tx.send(rec(1, "one")).await.unwrap();
        let (mut s, _) = old.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        assert!(s.read(&mut buf).await.unwrap() > 0);
        drop(s);
        tokio::time::sleep(Duration::from_millis(100)).await;
        tx.send(rec(2, "two")).await.unwrap(); // into the dead connection
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut got = String::new();
        if udp {
            let new = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
            app.db.set_setting("audit.forward.target", &format!("udp://127.0.0.1:{}", new.local_addr().unwrap().port())).unwrap();
            tx.send(rec(3, "three")).await.unwrap();
            while !got.contains("target=\"three\"") {
                let n = tokio::time::timeout(Duration::from_secs(5), new.recv(&mut buf)).await.expect("no entry").unwrap();
                got.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        } else {
            let new = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            app.db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{}", new.local_addr().unwrap().port())).unwrap();
            tx.send(rec(3, "three")).await.unwrap();
            let (mut s, _) = tokio::time::timeout(Duration::from_secs(5), new.accept()).await.expect("no connection").unwrap();
            while !got.contains("target=\"three\"") {
                let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf)).await.expect("no entry").unwrap();
                assert!(n > 0, "{got}");
                got.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        }
        let (two, three) = (got.find("target=\"two\""), got.find("target=\"three\""));
        assert!(two.is_some() && two < three && !got.contains("target=\"one\""), "udp {udp}: {got}");
    }
}

/// A collector that confirms each entry and then resets the connection works: the box does not
/// wait longer and longer.
#[tokio::test]
async fn a_collector_that_confirms_and_resets_gets_no_growing_pause() {
    use tokio::io::AsyncReadExt;
    let (app, _rx) = test_app();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    app.db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{}", l.local_addr().unwrap().port())).unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(af::QUEUE);
    tokio::spawn(af::run(app.clone(), rx));
    tx.send(rec(0, "first")).await.unwrap();
    let start = tokio::time::Instant::now();
    for i in 1..=4 {
        let (mut s, _) = tokio::time::timeout(Duration::from_secs(10), l.accept()).await.expect("no connection").unwrap();
        assert!(s.read(&mut [0u8; 4096]).await.unwrap() > 0);
        tokio::time::sleep(Duration::from_millis(100)).await;
        s.set_zero_linger().unwrap();
        drop(s); // a reset, after the entry arrived
        tokio::time::sleep(Duration::from_millis(100)).await;
        tx.send(rec(i, "next")).await.unwrap();
    }
    let took = start.elapsed();
    assert!(took < Duration::from_millis(5500), "three pauses of 1 s, not 1, 2 and 4 s: {took:?}");
}

/// The address of the collector was wrong and the pause has grown. The corrected address is
/// used at once.
#[tokio::test]
async fn a_corrected_collector_address_ends_the_wait() {
    let (app, _rx) = test_app();
    let gone = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = gone.local_addr().unwrap().port();
    drop(gone);
    app.db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{port}")).unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(af::QUEUE);
    tokio::spawn(af::run(app.clone(), rx));
    tx.send(rec(1, "waits")).await.unwrap();
    // Tries at 0, 1, 3 and 7 s: the next one is at 15 s.
    tokio::time::sleep(Duration::from_millis(7500)).await;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    app.db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{}", l.local_addr().unwrap().port())).unwrap();
    tokio::time::timeout(Duration::from_secs(3), l.accept()).await.expect("still waiting").unwrap();
}

/// The collector is away and the pause between two tries has grown. An address change
/// ends the pause.
#[tokio::test]
async fn an_address_change_ends_the_wait_for_the_collector() {
    let (app, _rx) = test_app();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    app.db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{port}")).unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(af::QUEUE);
    tokio::spawn(af::run(app.clone(), rx));
    tx.send(rec(1, "waits")).await.unwrap();
    // Tries at 0, 1, 3 and 7 s: the next one is at 15 s.
    tokio::time::sleep(Duration::from_millis(7500)).await;
    let l = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    app.addresses.moved.send_modify(|n| *n += 1);
    tokio::time::timeout(Duration::from_secs(3), l.accept()).await.expect("still waiting").unwrap();
}

// ------------------------------------------------------------------ clock (D40)

/// RFC 7231 date for `t` (unix seconds).
pub(crate) fn http_date(t: i64) -> String {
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
    let h = crate::jobs::view(&app, crate::jobs::find("time_sync").unwrap())["history"].clone();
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
    assert_eq!(run(&app, "restarts", "admin").await.unwrap(), "1 service(s) need a restart. A newer kernel waits for a restart");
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
    assert_eq!(run(&app, "restarts", "admin").await.unwrap(), "needrestart is not installed: nothing to check");
    assert_eq!(run(&app, "lynis_update", "admin").await.unwrap_err(), "helper down");
}

// ------------------------------------------------------------------ v4l2-ctl and media-ctl (D42)

#[tokio::test]
async fn an_mc_centric_receiver_is_driven_through_its_bridge_subdevice() {
    use crate::netd_tools::host::script::put;
    use crate::v4l2;
    let timings = "\tActive width: 1920\n\tActive height: 1080\n\tPixelclock: 148500000 Hz (60.00 frames per second)\n";
    let s = Script::new()
        .on("v4l2-ctl -d /dev/video7 --info", Ok("Driver Info:\n\tDriver name : rp1-cfe\nDevice Caps : 0x24a00001\n\tI/O MC\n"))
        .on("v4l2-ctl -d /dev/v4l-subdev0 --query-dv-timings", Ok(timings))
        .on("v4l2-ctl -d /dev/v4l-subdev0 --set-dv-bt-timings query", Ok("BT timings set\n"))
        .on("v4l2-ctl -d /dev/v4l-subdev0 --set-edid", Err("Invalid argument"))
        .on("v4l2-ctl -d /dev/v4l-subdev0 --clear-edid", Ok(""))
        .on("v4l2-ctl -d /dev/v4l-subdev0 --get-ctrl=audio_present", Ok("audio_present: 1\n"))
        .on("v4l2-ctl -d /dev/v4l-subdev0 --get-ctrl", Err("unknown control"))
        .on("v4l2-ctl -d /dev/video7 --get-fmt-video", Ok("\tPixel Format      : 'UYVY' (UYVY 4:2:2)\n\tColorspace        : Rec. 709\n"))
        .on("v4l2-ctl -d /dev/video7 --list-formats-ext", Ok("\t[0]: 'MJPG' (Motion-JPEG, compressed)\n\t\tSize: Discrete 1920x1080\n"))
        .on("v4l2-ctl -d /dev/v4l-subdev0 --log-status", Ok("Status Log:\n   [1.0] tc358743 10-000f: HDCP encrypted content: no\n   [9.0] tc358743 10-000f: HDCP encrypted content: yes\n   [9.1] tc358743 10-000f: AV Mute: off\n"))
        .on("media-ctl -d /dev/media3 -V 'tc358743 10-000f':0", Ok(""))
        .on("media-ctl", Err("Unable to parse link"));
    let (fk, s, root) = machine("v4l2-mc", s);
    put(&root, "/sys/class/video4linux/v4l-subdev0/name", "tc358743 10-000f\n");
    put(&root, "/sys/class/video4linux/v4l-subdev1/name", "csi2\n");
    std::fs::create_dir_all(root.join("sys/class/video4linux/video7/device/media3")).unwrap();
    with(fk, async {
        let n = v4l2::nodes("/dev/video7").await;
        assert_eq!((n.control.as_str(), n.mc, n.media.as_deref()), ("/dev/v4l-subdev0", true, Some("/dev/media3")));
        assert_eq!(n.receiver_entity.as_deref(), Some("csi2"));
        assert_eq!(v4l2::query_dv_timings("/dev/video7").await.unwrap(), Some(v4l2::Timings { width: 1920, height: 1080, fps: 60 }));
        v4l2::set_dv_timings_from_query("/dev/video7").await.unwrap();
        let e = v4l2::set_edid("/dev/video7", std::path::Path::new("/tmp/e.hex")).await.unwrap_err().to_string();
        assert!(e.contains("set-edid failed: Invalid argument"), "{e}");
        v4l2::clear_edid("/dev/video7").await.unwrap();
        assert_eq!(v4l2::get_ctrl("/dev/video7", "audio_present").await, Some(1));
        assert_eq!(v4l2::get_ctrl("/dev/video7", "audio_sampling_rate").await, None);
        assert_eq!(v4l2::protected("/dev/video7").await, Some(true), "the last report counts");
        assert_eq!(v4l2::protected("/dev/v4l-subdev1").await, None, "no report");
        let (app, _rx) = crate::tests::test_app();
        crate::input::read_protection(&app, "/dev/video7").await;
        assert_eq!(app.input.lock().unwrap().protected, Some(true), "the dashboard shows it (D258)");
        assert_eq!(v4l2::capture_format("/dev/video7").await, v4l2::CaptureFormat { pixel: Some("UYVY"), colorimetry: Some("bt709") });
        let mode = v4l2::read_card_mode("/dev/video7", 1920, 1080, 30).await.unwrap();
        assert_eq!((mode.format, mode.width, mode.fps), ("MJPG", 1920, 30));
        assert_eq!(v4l2::read_card_mode("/dev/video9", 1920, 1080, 30).await, None, "the list cannot be read");
        v4l2::configure_media("/dev/video7", 1920, 1080).await; // the receiver's pad fails: logged, not fatal
        // Controls given as a subdevice are used as they are.
        assert_eq!(v4l2::get_ctrl("/dev/v4l-subdev0", "audio_present").await, Some(1));
    })
    .await;
    let c = s.calls();
    assert!(
        c.contains(&"media-ctl -d /dev/media3 -V 'tc358743 10-000f':0 [fmt:UYVY8_1X16/1920x1080 field:none colorspace:srgb]".to_string()),
        "{c:?}"
    );
    assert!(c.iter().any(|x| x.starts_with("media-ctl -d /dev/media3 -V 'csi2':0")));
    assert_eq!(c.iter().filter(|x| x.ends_with("--info")).count(), 1, "the nodes are probed once and kept");
}

#[tokio::test]
async fn a_legacy_receiver_keeps_everything_on_the_video_node() {
    use crate::v4l2;
    let s = Script::new()
        .on("v4l2-ctl -d /dev/video5 --info", Ok("Device Caps : 0x05200001\n\tVideo Capture\n"))
        .on("v4l2-ctl -d /dev/video5 --query-dv-timings", Err("VIDIOC_QUERY_DV_TIMINGS: failed: No link"))
        .on("v4l2-ctl -d /dev/video5 --set-dv-bt-timings", Err("No signal"))
        .on("v4l2-ctl -d /dev/video5 --get-fmt-video", Err("busy"));
    let (fk, s, _) = machine("v4l2-legacy", s);
    with(fk, async {
        assert_eq!(v4l2::query_dv_timings("/dev/video5").await.unwrap(), None, "no signal is not an error");
        assert!(v4l2::set_dv_timings_from_query("/dev/video5").await.unwrap_err().to_string().contains("No signal"));
        assert_eq!(v4l2::capture_format("/dev/video5").await, v4l2::CaptureFormat::default());
        v4l2::configure_media("/dev/video5", 1280, 720).await;
    })
    .await;
    assert!(!s.ran("media-ctl"), "nothing to configure on a video-node-centric kernel");
}

// ------------------------------------------------------------------ updates (D89, D134)

fn release(root: &std::path::Path, name: &str, script: bool) -> std::path::PathBuf {
    use crate::netd_tools::host::script::put;
    let d = root.join("opt/tapkvm/releases").join(name);
    put(
        root,
        &format!("/opt/tapkvm/releases/{name}/manifest.json"),
        &json!({ "version": name, "commit": "abc", "created": 1 }).to_string(),
    );
    if script {
        put(root, &format!("/opt/tapkvm/releases/{name}/src/scripts/update-apply.sh"), "#!/bin/bash\n");
    }
    d
}

#[tokio::test]
async fn an_update_adopts_the_installed_program_keeps_the_database_and_starts_its_job() {
    use crate::netd_tools::host::script::put;
    use crate::update;
    let s = Script::new().on("systemctl list-units", Ok("")).on("cp -a", Ok("")).on("systemd-run", Ok(""));
    let (fk, s, root) = machine("upd-begin", s);
    put(&root, "/usr/local/bin/tapkvm-server", "binary");
    put(&root, "/opt/tapkvm/src/scripts/setup-pi.sh", "#!/bin/sh\n");
    let new = release(&root, "9.9.9-1-1", true);
    let db_copy = root.join("db-copy");
    std::fs::write(&db_copy, "db").unwrap();
    let st = with(fk.clone(), async { update::begin(&new, &db_copy, std::path::Path::new("/var/lib/tapkvm/tapkvm.db")) }).await.unwrap();
    assert_eq!((st.status.as_str(), st.to.as_str()), ("applying", "9.9.9-1-1"));
    let cur = std::fs::read_link(root.join("opt/tapkvm/current")).unwrap();
    assert_eq!(std::fs::read_to_string(cur.join("bin/tapkvm-server")).unwrap(), "binary", "the installed program is the way back");
    assert_eq!(std::fs::read_to_string(cur.join("db-before-update.db")).unwrap(), "db");
    assert!(s.ran("cp -a") && s.ran(&format!("systemd-run --unit=tapkvm-update-{}", st.started)));
    assert!(std::path::Path::new(&st.log).is_file() && st.log.starts_with(root.to_str().unwrap()));
    // While it runs, a second one (or a rollback) is refused.
    with(fk.clone(), async {
        assert!(update::read_state().unwrap().running());
        assert!(update::begin(&new, &db_copy, std::path::Path::new("/db")).unwrap_err().to_string().contains("already running"));
        assert!(update::rollback(std::path::Path::new("/db")).unwrap_err().to_string().contains("an update is running"));
        let v = update::status();
        assert_eq!(
            (v["busy"].clone(), v["channel"].clone(), v["current"]["installer"].clone()),
            (json!(true), json!("installer"), json!(false))
        );
    })
    .await;
    // A log line that mentions a password is never shown.
    std::fs::write(&st.log, "step 1\nsetting password for x\nstep 2\n").unwrap();
    let mut done = with(fk.clone(), async { update::read_state() }).await.unwrap();
    done.status = "done".into();
    std::fs::write(root.join("opt/tapkvm/update-state.json"), serde_json::to_vec(&done).unwrap()).unwrap();
    let v = with(fk.clone(), async { update::status() }).await;
    assert_eq!(v["log"], json!(["step 1", "(line hidden: mentions a password)", "step 2"]));
    // The installed release again, or one without the apply script: refused.
    let cur = std::fs::read_link(root.join("opt/tapkvm/current")).unwrap();
    with(fk.clone(), async {
        assert!(update::begin(&cur, &db_copy, std::path::Path::new("/db")).unwrap_err().to_string().contains("already installed"));
        let bare = release(&root, "9.9.10-1-1", false);
        std::fs::remove_file(cur.join("db-before-update.db")).unwrap();
        let e = update::begin(&bare, &db_copy, std::path::Path::new("/db")).unwrap_err().to_string();
        assert!(e.contains("no update-apply.sh"), "{e}");
    })
    .await;
}

#[tokio::test]
async fn going_back_needs_both_releases_and_a_job_that_starts() {
    use crate::update;
    let (fk, s, root) = machine("upd-rollback", Script::new().on("systemd-run", Err("Failed to start transient service")));
    std::fs::create_dir_all(root.join("opt/tapkvm")).unwrap();
    let db = std::path::Path::new("/var/lib/tapkvm/tapkvm.db");
    with(fk.clone(), async {
        assert!(update::rollback(db).unwrap_err().to_string().contains("no release is recorded as installed"));
    })
    .await;
    let a = release(&root, "1.0.0-1-1", true);
    std::os::unix::fs::symlink(&a, root.join("opt/tapkvm/current")).unwrap();
    with(fk.clone(), async { assert!(update::rollback(db).unwrap_err().to_string().contains("no previous release")) }).await;
    let b = release(&root, "0.9.0-1-1", true);
    std::os::unix::fs::symlink(&b, root.join("opt/tapkvm/previous")).unwrap();
    let e = with(fk.clone(), async { update::rollback(db) }).await.unwrap_err().to_string();
    assert!(e.contains("could not start the update job"), "{e}");
    let st = with(fk.clone(), async { update::read_state() }).await.unwrap();
    assert_eq!((st.status.as_str(), st.from.as_str(), st.to.as_str()), ("rollback-failed", "1.0.0-1-1", "0.9.0-1-1"));
    assert!(s.calls()[0].contains(" rollback "), "{:?}", s.calls());
    let v = with(fk, async { update::status() }).await;
    assert_eq!((v["current"]["version"].clone(), v["previous"]["version"].clone()), (json!("1.0.0-1-1"), json!("0.9.0-1-1")));
}

#[tokio::test]
async fn a_running_update_job_blocks_a_new_update() {
    // A running job unit also blocks a new update.
    let (fk, _, _) = machine("upd-unit", Script::new().on("systemctl list-units", Ok("tapkvm-update-17.service loaded active running\n")));
    let e = with(fk, async { crate::update::begin(std::path::Path::new("/x"), std::path::Path::new("/y"), std::path::Path::new("/z")) })
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("tapkvm-update-*"), "{e}");
}

/// The state file of an update, as `update-apply.sh` leaves it.
fn update_state(root: &std::path::Path, status: &str, from: &str, to: &str, started: u64, finished: u64) {
    let v = json!({ "status": status, "from": from, "to": to, "started": started, "finished": finished, "message": "m", "log": "" });
    crate::netd_tools::host::script::put(root, "/opt/tapkvm/update-state.json", &v.to_string());
}

/// A job that was killed never writes its result. The root helper sees that systemd does not know
/// it any more and writes the end, so that the page does not say "installing" for ever, the next
/// update can start, and the links name the program that is installed.
#[tokio::test]
async fn a_killed_update_job_gets_an_end_and_the_next_update_starts() {
    use crate::netd_tools::host::script::put;
    use crate::update;
    let now = crate::db::unix_now() as u64;
    let db = std::path::Path::new("/var/lib/tapkvm/tapkvm.db");
    // What is installed after the kill, and what the links must say then.
    for (mode, installed, current) in [
        ("applying", "new", "9.9.9-1-1"),
        ("applying", "old", "1.0.0-1-1"),
        ("rolling-back", "new", "9.9.9-1-1"),
        ("applying", "part", "1.0.0-1-1"),
    ] {
        let s = Script::new().on("systemctl list-units", Ok("")).on("systemd-run", Ok(""));
        let (fk, s, root) = machine("upd-killed", s);
        let (old, new) = (release(&root, "1.0.0-1-1", true), release(&root, "9.9.9-1-1", true));
        put(&root, "/opt/tapkvm/releases/1.0.0-1-1/bin/tapkvm-server", "old");
        put(&root, "/opt/tapkvm/releases/9.9.9-1-1/bin/tapkvm-server", "new");
        put(&root, "/usr/local/bin/tapkvm-server", installed);
        std::os::unix::fs::symlink(&old, root.join("opt/tapkvm/current")).unwrap();
        let link = |n: &str| std::fs::read_link(root.join("opt/tapkvm").join(n)).ok().map(|p| p.file_name().unwrap().to_owned());
        // It started a moment ago: systemd can need a moment too.
        update_state(&root, mode, "1.0.0-1-1", "9.9.9-1-1", now, 0);
        let v = with(fk.clone(), async { update::status() }).await;
        assert_eq!((v["state"]["status"].as_str(), v["busy"].as_bool()), (Some(mode), Some(true)));
        // Two minutes: long before the 20 minutes without an answer of systemd. A clock that went
        // back at the power cut (no battery) changes nothing.
        for started in [now - 120, now + 3600] {
            update_state(&root, mode, "1.0.0-1-1", "9.9.9-1-1", started, 0);
            let v = with(fk.clone(), async { update::status() }).await;
            assert_eq!((v["state"]["status"].as_str(), v["busy"].as_bool()), (Some("interrupted"), Some(false)), "{mode} {installed}");
            let st = with(fk.clone(), async { update::read_state() }).await.unwrap();
            assert!(st.status == "interrupted" && st.finished >= now, "the end is written: {st:?}");
        }
        let (ver, prev) = if current.starts_with('9') { ("9.9.9", Some("1.0.0-1-1".into())) } else { ("1.0.0", None) };
        let msg = v_message(&fk).await;
        assert!(if installed == "part" { msg.contains("did not find") } else { msg.contains(&format!("TapKVM {ver}")) }, "{msg}");
        assert_eq!((link("current"), link("previous")), (Some(current.into()), prev), "{mode} {installed}");
        // The next update starts, with what is installed as the way back.
        let next = release(&root, "9.9.10-1-1", true);
        put(&root, "/db-copy", "db");
        update_state(&root, mode, "1.0.0-1-1", "9.9.9-1-1", now - 120, 0);
        let st = with(fk.clone(), async { update::begin(&next, &root.join("db-copy"), db) }).await.unwrap();
        assert!(st.unfinished() && s.ran("systemd-run"), "{st:?}");
        let from = std::fs::read_to_string(root.join("opt/tapkvm/releases").join(&st.from).join("bin/tapkvm-server")).unwrap();
        assert_eq!(from, installed, "{mode}");
        drop(new);
    }
}

async fn v_message(fk: &crate::netd_tools::host::Fake) -> String {
    with(fk.clone(), async { crate::update::read_state() }).await.unwrap().message
}

/// A job that systemd still knows is never taken for a dead one, however long it runs. Without an
/// answer of systemd, only the time counts.
#[tokio::test]
async fn a_slow_update_job_is_not_a_dead_one() {
    use crate::update;
    let now = crate::db::unix_now() as u64;
    let unit = "tapkvm-update-17.service loaded active running\n";
    for (answer, started, alive) in
        [(Ok(unit), now - 7200, true), (Err("no bus"), now - 600, true), (Err("no bus"), now - 7200, false), (Ok(""), now - 600, false)]
    {
        let (fk, _, root) = machine("upd-slow", Script::new().on("systemctl list-units", answer));
        update_state(&root, "applying", "1.0.0-1-1", "9.9.9-1-1", started, 0);
        with(fk, async {
            assert_eq!(update::busy(), alive, "{answer:?} {started}");
            assert_eq!(update::settle().unwrap().unfinished(), alive, "{answer:?}");
            if alive {
                assert!(update::rollback(std::path::Path::new("/db")).unwrap_err().to_string().contains("an update is running"));
            }
        })
        .await;
    }
}

/// The job starts the services again when it ends, also when it is killed after it stopped them.
#[tokio::test]
async fn the_update_job_never_leaves_the_server_stopped() {
    let (fk, s, root) = machine("upd-stop-post", Script::new().on("systemctl list-units", Ok("")).on("systemd-run", Ok("")));
    let (a, b) = (release(&root, "1.0.0-1-1", true), release(&root, "0.9.0-1-1", true));
    std::os::unix::fs::symlink(&a, root.join("opt/tapkvm/current")).unwrap();
    std::os::unix::fs::symlink(&b, root.join("opt/tapkvm/previous")).unwrap();
    with(fk, async { crate::update::rollback(std::path::Path::new("/db")) }).await.unwrap();
    let run = s.calls().into_iter().find(|c| c.starts_with("systemd-run")).unwrap();
    assert!(run.contains("--property=ExecStopPost=-/bin/systemctl --no-block start tapkvm-netd tapkvm-server /bin/bash"), "{run}");
}

/// The folder of the installed release is damaged: the next update keeps what is really installed
/// as the way back, not the damaged folder.
#[tokio::test]
async fn an_update_never_keeps_a_damaged_release_as_the_way_back() {
    use crate::netd_tools::host::script::put;
    for damaged in [None, Some(""), Some("binarX")] {
        let s = Script::new().on("systemctl list-units", Ok("")).on("cp -a", Ok("")).on("systemd-run", Ok(""));
        let (fk, _, root) = machine("upd-damaged", s);
        put(&root, "/usr/local/bin/tapkvm-server", "binary");
        let cur = release(&root, "1.0.0-1-1", true);
        if let Some(text) = damaged {
            put(&root, "/opt/tapkvm/releases/1.0.0-1-1/bin/tapkvm-server", text);
        }
        std::os::unix::fs::symlink(&cur, root.join("opt/tapkvm/current")).unwrap();
        let new = release(&root, "9.9.9-1-1", true);
        put(&root, "/db-copy", "db");
        let st = with(fk, async { crate::update::begin(&new, &root.join("db-copy"), std::path::Path::new("/db")) }).await.unwrap();
        let from = root.join("opt/tapkvm/releases").join(&st.from);
        assert_eq!(std::fs::read_to_string(from.join("bin/tapkvm-server")).unwrap(), "binary", "{damaged:?}");
        assert_eq!(std::fs::read_to_string(from.join("db-before-update.db")).unwrap(), "db");
        assert_eq!(std::fs::read_link(root.join("opt/tapkvm/current")).unwrap(), from);
    }
}

/// Each end of an update that is not "installed" leaves one audit entry and one alert, at the
/// default level of the alerts and in the bell, and is said once.
#[tokio::test]
async fn an_update_that_went_back_or_failed_is_audited_and_alerts() {
    use tracing_subscriber::prelude::*;
    let now = crate::db::unix_now() as u64;
    let min = crate::config_schema::find("alerts.min_level").unwrap().default;
    for (status, action, level, failed) in [
        ("done", "update.finished", None, None),
        ("failed-rolled-back", "update.finished", Some("error"), Some("9.9.9")),
        ("rolled-back", "update.rolled_back", Some("warn"), Some("1.0.0")),
        ("rollback-failed", "update.finished", Some("error"), Some("9.9.9")),
        ("interrupted", "update.finished", Some("error"), Some("9.9.9")),
    ] {
        let (fk, _, root) = machine("upd-report", Script::new());
        update_state(&root, status, "1.0.0-1-1", "9.9.9-1-1", now - 60, now);
        let (app, _rx) = super::test_app();
        let log = crate::events::EventLog::new();
        let sub = tracing_subscriber::registry().with(crate::events::EventLayer { log: log.clone() });
        let _on = tracing::subscriber::set_default(sub);
        with(fk, async {
            for _ in 0..2 {
                assert!(crate::api::report_step(&app).await, "nothing to wait for");
            }
        })
        .await;
        let rows = app.db.audit_list(0, None, "").unwrap();
        let rows: Vec<_> = rows.iter().filter(|r| r.action.starts_with("update.")).collect();
        assert_eq!(rows.len(), 1, "{status}: said once: {rows:?}");
        assert_eq!((rows[0].action.as_str(), rows[0].result.as_str()), (action, status));
        assert!(rows[0].target == "1.0.0-1-1 -> 9.9.9-1-1" && rows[0].actor == "system");
        let alerts: Vec<_> = log.take_pending().into_iter().filter(|e| crate::alerts::important(e, min)).collect();
        assert_eq!(
            alerts.iter().map(|e| e.level.as_str()).collect::<Vec<_>>(),
            level.into_iter().collect::<Vec<_>>(),
            "{status}: {alerts:?}"
        );
        for e in &alerts {
            assert_eq!(crate::bell::alert_for(e).map(|(p, _)| p), Some(crate::perm::Perm::SystemManage), "{status}: the bell");
            assert!(e.message.contains("1.0.0-1-1 -> 9.9.9-1-1"), "{}", e.message);
        }
        // The version that failed, or that somebody left, does not install itself again at night.
        assert_eq!(crate::api::failed_releases(&app), failed.into_iter().collect::<Vec<_>>(), "{status}");
    }
}

/// While the job runs, the server waits and says nothing. A dead job is said when the root helper
/// writes its end, or after 20 minutes when no helper answers.
#[tokio::test]
async fn the_server_reports_a_job_that_was_killed() {
    let now = crate::db::unix_now() as u64;
    let results = |app: &crate::app::App| -> Vec<String> {
        app.db.audit_list(0, None, "update.finished").unwrap().into_iter().map(|r| r.result).collect()
    };
    // Without a helper.
    let (fk, _, root) = machine("upd-dead", Script::new());
    let (app, _rx) = super::test_app();
    update_state(&root, "applying", "1.0.0-1-1", "9.9.9-1-1", now - 600, 0);
    assert!(!with(fk.clone(), crate::api::report_step(&app)).await && results(&app).is_empty());
    update_state(&root, "applying", "1.0.0-1-1", "9.9.9-1-1", now - 1300, 0);
    assert!(with(fk.clone(), crate::api::report_step(&app)).await);
    assert_eq!(results(&app), ["interrupted"]);
    // With one: a slow job is waited for, and the end comes from the helper.
    let (r2, ended) = (root.clone(), Arc::new(std::sync::atomic::AtomicBool::new(false)));
    let e2 = ended.clone();
    let netd = super::FakeNetd::start("upd-dead", move |_| {
        if e2.load(std::sync::atomic::Ordering::SeqCst) {
            update_state(&r2, "interrupted", "1.0.0-1-1", "9.9.9-1-1", now - 1300, now);
        }
        crate::netctl::NetdResponse::ok(json!({}))
    });
    let (app, _rx, _d) = super::test_app_netd("upd-dead", &netd);
    update_state(&root, "applying", "1.0.0-1-1", "9.9.9-1-1", now - 1300, 0);
    assert!(!with(fk.clone(), crate::api::report_step(&app)).await && results(&app).is_empty(), "a slow job");
    ended.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(with(fk, crate::api::report_step(&app)).await);
    assert_eq!(results(&app), ["interrupted"]);
}

/// The Jobs page shows how the last change of the firewall's rules ended, also a failure that
/// comes again each few seconds: one record for each reason.
#[tokio::test]
async fn the_firewall_check_keeps_its_last_result() {
    use crate::jobs::{find, view};
    let works = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let w = works.clone();
    let n = FakeNetd::start("firewall-record", move |r| match r["cmd"].as_str() {
        Some("firewall_status") => NetdResponse::ok(json!({ "active": false })),
        Some("firewall_apply") if w.load(std::sync::atomic::Ordering::SeqCst) => NetdResponse::ok(json!({})),
        _ => NetdResponse::err("nft: no kernel support"),
    });
    let (app, _rx, _) = test_app_netd("firewall-record", &n);
    app.db.set_setting(crate::firewall::KEY_ENABLED, "1").unwrap();
    let task = tokio::spawn(crate::firewall::run(app.clone()));
    let shown = || view(&app, find("firewall_check").unwrap());
    let wait = async |ok: bool| {
        for _ in 0..200 {
            if shown()["ok"] == ok {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("no record with ok={ok}: {}", shown());
    };
    wait(false).await;
    assert!(shown()["result"].as_str().unwrap().contains("nft: no kernel support"), "{}", shown());
    // Two more tries with the same reason: no new record.
    while n.sent("firewall_apply").len() < 3 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(shown()["history"].as_array().unwrap().len(), 1, "{}", shown());
    works.store(true, std::sync::atomic::Ordering::SeqCst);
    wait(true).await;
    task.abort();
}
