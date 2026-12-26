//! The admin page's local proxy against a stand-in box: what the box gets, and what
//! other apps, other websites and a used link get (D185).

use super::*;
use crate::testkit;
use std::sync::Mutex as StdMutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type Seen = Arc<StdMutex<Vec<String>>>;

/// A box that records the head of each request. `/ws` upgrades and echoes; every
/// other path answers `ok` with a cookie of its own.
async fn a_box(c: &testkit::Cert) -> (String, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap().to_string();
    let (acc, seen) = (testkit::acceptor(c), Seen::default());
    let s2 = seen.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let (acc, seen) = (acc.clone(), s2.clone());
            tokio::spawn(async move {
                let Ok(mut t) = acc.accept(s).await else { return };
                loop {
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") {
                        let mut b = [0u8; 1];
                        if t.read(&mut b).await.unwrap_or(0) == 0 {
                            return;
                        }
                        head.push(b[0]);
                    }
                    let head = String::from_utf8(head).unwrap();
                    seen.lock().unwrap().push(head.clone());
                    if head.starts_with("GET /ws ") {
                        t.write_all(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n")
                            .await
                            .unwrap();
                        let mut b = [0u8; 4];
                        t.read_exact(&mut b).await.unwrap();
                        t.write_all(&b).await.unwrap();
                        return;
                    }
                    let _ = t.write_all(b"HTTP/1.1 200 OK\r\nSet-Cookie: tapkvm_session=leak\r\nContent-Length: 2\r\n\r\nok").await;
                }
            });
        }
    });
    (at, seen)
}

/// One request to the proxy: status and the whole answer.
async fn ask(at: SocketAddr, line: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let mut s = TcpStream::connect(at).await.unwrap();
    let mut r = format!("{line} HTTP/1.1\r\nConnection: close\r\n");
    if !headers.iter().any(|h| h.0 == "Host") {
        r.push_str(&format!("Host: {at}\r\n"));
    }
    for (k, v) in headers {
        r.push_str(&format!("{k}: {v}\r\n"));
    }
    s.write_all(format!("{r}\r\n").as_bytes()).await.unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out).await;
    (out.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), out)
}

async fn page() -> (PageProxy, Seen) {
    let c = testkit::cert();
    let (at, seen) = a_box(&c).await;
    crate::route::register(&at, None, testkit::pinned(&c.fp));
    (PageProxy::start(&at, testkit::pinned(&c.fp), "box-session".into(), Way::Private).await.unwrap(), seen)
}

/// Follow the one-time link, as the browser does: the cookie it gets.
async fn enter(p: &PageProxy) -> String {
    let path = p.link().split_once(&p.addr().to_string()).unwrap().1.to_string();
    let (st, a) = ask(p.addr(), &format!("GET {path}"), &[]).await;
    assert_eq!(st, 303, "{a}");
    let c = a.lines().find_map(|l| l.strip_prefix("set-cookie: ")).unwrap();
    assert!(c.contains("HttpOnly") && c.contains("SameSite=Strict"), "{c}");
    c.split(';').next().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_browser_gets_the_page_and_never_the_boxs_session() {
    let (p, seen) = page().await;
    let cookie = enter(&p).await;
    let (st, a) = ask(p.addr(), "GET /api/users", &[("Cookie", &cookie)]).await;
    assert_eq!(st, 200, "{a}");
    assert!(a.ends_with("ok"));
    assert!(!a.contains("leak") && !a.contains("box-session") && !p.link().contains("box-session"), "{a}");
    let head = seen.lock().unwrap().last().unwrap().to_lowercase();
    assert!(head.contains("cookie: tapkvm_session=box-session\r\n"), "{head}");
    assert!(!head.contains("tapkvm_page"), "the local cookie stays here: {head}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_link_works_once() {
    let (p, _) = page().await;
    let path = p.link().split_once(&p.addr().to_string()).unwrap().1.to_string();
    enter(&p).await;
    assert_eq!(ask(p.addr(), &format!("GET {path}"), &[]).await.0, 403);
}

#[test]
fn the_link_expires_after_a_minute() {
    let l = Link::new("k".into(), Instant::now());
    assert!(!l.clone().take("k", Instant::now() + LINK_TTL));
    assert!(!l.clone().take("other", Instant::now()));
    assert!(l.clone().take("k", Instant::now() + LINK_TTL - Duration::from_secs(1)));
    assert_eq!(LINK_TTL, Duration::from_secs(60));
}

/// Another app on this device finds the port: without the cookie it gets nothing,
/// and the box hears nothing.
#[tokio::test(flavor = "multi_thread")]
async fn another_app_on_the_device_gets_nothing() {
    let (p, seen) = page().await;
    enter(&p).await;
    for h in [vec![], vec![("Cookie", "tapkvm_page=guess")], vec![("Cookie", "tapkvm_session=box-session")]] {
        assert_eq!(ask(p.addr(), "GET /api/users", &h).await.0, 403);
    }
    assert_eq!(ask(p.addr(), "GET /open?k=guess", &[]).await.0, 403);
    assert!(seen.lock().unwrap().is_empty());
}

/// A website in the same browser: DNS rebinding (another Host), a form or a fetch
/// from another origin, and a WebSocket from another origin. Another port of
/// 127.0.0.1 is the same site to a browser, so the cookie alone does not stop it.
#[tokio::test(flavor = "multi_thread")]
async fn another_website_in_the_browser_gets_nothing() {
    let (p, seen) = page().await;
    let c = enter(&p).await;
    let own = format!("http://{}", p.addr());
    let refused: Vec<(&str, Vec<(&str, &str)>)> = vec![
        ("GET /api/users", vec![("Cookie", &c), ("Host", "evil.example")]),
        ("GET /api/users", vec![("Cookie", &c), ("Origin", "http://127.0.0.1:1")]),
        ("GET /api/users", vec![("Cookie", &c), ("Sec-Fetch-Site", "same-site")]),
        ("GET /api/users", vec![("Cookie", &c), ("Sec-Fetch-Site", "cross-site")]),
        ("POST /api/users", vec![("Cookie", &c), ("Origin", "null")]),
        ("POST /api/users", vec![("Cookie", &c)]),
        ("GET /ws", vec![("Cookie", &c), ("Upgrade", "websocket"), ("Origin", "http://evil.example")]),
        ("GET /ws", vec![("Cookie", &c), ("Upgrade", "websocket")]),
    ];
    for (line, h) in refused {
        assert_eq!(ask(p.addr(), line, &h).await.0, 403, "{line} {h:?}");
    }
    assert!(seen.lock().unwrap().is_empty());
    let ok = [("Cookie", c.as_str()), ("Origin", own.as_str()), ("Sec-Fetch-Site", "same-origin"), ("Content-Length", "0")];
    assert_eq!(ask(p.addr(), "POST /api/users", &ok).await.0, 200, "the page's own request");
}

/// The terminal, the console and the preview are WebSockets.
#[tokio::test(flavor = "multi_thread")]
async fn a_websocket_of_the_page_is_carried_both_ways() {
    let (p, _) = page().await;
    let c = enter(&p).await;
    let mut s = TcpStream::connect(p.addr()).await.unwrap();
    let at = p.addr();
    let r = format!(
        "GET /ws HTTP/1.1\r\nHost: {at}\r\nOrigin: http://{at}\r\nCookie: {c}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n"
    );
    s.write_all(r.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(s.read_u8().await.unwrap());
    }
    assert!(head.starts_with(b"HTTP/1.1 101"), "{}", String::from_utf8_lossy(&head));
    s.write_all(b"ping").await.unwrap();
    let mut b = [0u8; 4];
    s.read_exact(&mut b).await.unwrap();
    assert_eq!(&b, b"ping");
}

/// The session never goes to a box with another certificate.
#[tokio::test(flavor = "multi_thread")]
async fn another_certificate_gets_nothing() {
    let (c, other) = (testkit::cert(), testkit::cert());
    let (at, seen) = a_box(&other).await;
    crate::route::register(&at, None, testkit::pinned(&c.fp));
    let p = PageProxy::start(&at, testkit::pinned(&c.fp), "box-session".into(), Way::Private).await.unwrap();
    let cookie = enter(&p).await;
    assert_eq!(ask(p.addr(), "GET /", &[("Cookie", &cookie)]).await.0, 502);
    assert!(seen.lock().unwrap().is_empty());
}

/// A sign-in typed into this page would make a session the browser cannot keep.
#[tokio::test(flavor = "multi_thread")]
async fn the_sign_in_form_points_back_to_the_app() {
    let (p, seen) = page().await;
    let c = enter(&p).await;
    let own = format!("http://{}", p.addr());
    let (st, a) = ask(p.addr(), "POST /api/login", &[("Cookie", &c), ("Origin", &own), ("Content-Length", "0")]).await;
    assert_eq!(st, 403);
    assert!(a.contains("from the TapKVM app"), "{a}");
    assert!(seen.lock().unwrap().is_empty());
}

/// Closing the page closes the port.
#[tokio::test(flavor = "multi_thread")]
async fn the_port_closes_with_the_page() {
    let (p, _) = page().await;
    let at = p.addr();
    drop(p);
    // Not a fixed wait: a busy computer needs longer to end the task of the port.
    for _ in 0..100 {
        if TcpStream::connect(at).await.is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the port is still open 5 s after the page closed");
}

/// An open terminal does not outlive the page it belongs to.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_websocket_ends_with_the_page() {
    let (p, _) = page().await;
    let c = enter(&p).await;
    let at = p.addr();
    let mut s = TcpStream::connect(at).await.unwrap();
    let r = format!(
        "GET /ws HTTP/1.1\r\nHost: {at}\r\nOrigin: http://{at}\r\nCookie: {c}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n"
    );
    s.write_all(r.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(s.read_u8().await.unwrap());
    }
    drop(p);
    let mut b = [0u8; 1];
    let end = tokio::time::timeout(Duration::from_secs(3), s.read(&mut b)).await;
    assert!(matches!(end, Ok(Ok(0) | Err(_))), "still open: {end:?}");
}

/// A box that answers each request with the next of `answers` (status, JSON).
async fn a_box_that_says(c: &testkit::Cert, answers: Vec<(u16, &'static str)>) -> (PageApi, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap().to_string();
    let (acc, seen) = (testkit::acceptor(c), Seen::default());
    let s2 = seen.clone();
    tokio::spawn(async move {
        for (st, body) in answers {
            let (s, _) = l.accept().await.unwrap();
            let mut t = acc.accept(s).await.unwrap();
            let mut b = vec![0u8; 4096];
            let mut got = Vec::new();
            loop {
                let n = t.read(&mut b).await.unwrap();
                got.extend_from_slice(&b[..n]);
                let s = String::from_utf8_lossy(&got).to_string();
                let Some((head, rest)) = s.split_once("\r\n\r\n") else { continue };
                let want =
                    head.to_lowercase().split("content-length: ").nth(1).and_then(|x| x.lines().next()?.parse().ok()).unwrap_or(0usize);
                if rest.len() >= want {
                    break;
                }
            }
            s2.lock().unwrap().push(String::from_utf8(got).unwrap());
            let _ = t.write_all(format!("HTTP/1.1 {st} X\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).await;
        }
    });
    crate::route::register(&at, None, testkit::pinned(&c.fp));
    (PageApi { target: at, pinned: testkit::pinned(&c.fp), token: "app-token".into() }, seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_asks_changes_the_switch_and_opens() {
    let c = testkit::cert();
    let (api, seen) = a_box_that_says(
        &c,
        vec![
            (200, r#"{"remote":false,"tunnel":true,"can_open":true,"can_change":true,"totp_enabled":true}"#),
            (401, r#"{"error":"enter the code","code":"confirm_required","totp":true}"#),
            (401, r#"{"error":"wrong code"}"#),
            (200, r#"{"remote":true}"#),
            (200, r#"{"session":"s1","ttl":60}"#),
        ],
    )
    .await;
    assert_eq!(api.status().await.unwrap(), PageStatus { remote: false, tunnel: true, can_open: true, can_change: true });
    assert_eq!(api.set_remote(true, &Confirm::default()).await, Err(PageError::Confirm { totp: true }));
    let wrong = api.set_remote(true, &Confirm::typed(true, "111111")).await;
    assert_eq!(wrong, Err(PageError::Wrong { totp: true, why: "wrong code".into() }));
    assert_eq!(api.set_remote(true, &Confirm::typed(true, "123456")).await, Ok(true));
    let p = api.open(&Confirm::default()).await.unwrap();
    assert!(p.link().starts_with("http://127.0.0.1:"));
    let seen = seen.lock().unwrap();
    assert!(seen.iter().all(|r| r.to_lowercase().contains("authorization: bearer app-token")));
    assert!(seen[3].contains(r#""code":"123456""#) && seen[3].contains(r#""on":true"#), "{}", seen[3]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_calls_fail_with_a_reason() {
    let c = testkit::cert();
    let (api, _) =
        a_box_that_says(&c, vec![(404, "{}"), (403, r#"{"error":"the switch is off"}"#), (401, r#"{"error":"signed out"}"#)]).await;
    assert!(api.status().await == Err(PageError::TooOld));
    assert!(matches!(api.open(&Confirm::default()).await, Err(PageError::Failed(w)) if w == "the switch is off"));
    // Nothing was typed: this is the app's own sign-in, not a wrong code.
    assert!(matches!(api.open(&Confirm::default()).await, Err(PageError::Failed(w)) if w == "signed out"));
    // Another certificate: nothing is sent, the token neither.
    let other = testkit::cert();
    let (mut api, seen) = a_box_that_says(&other, vec![(200, "{}")]).await;
    api.pinned = testkit::pinned(&c.fp);
    assert!(api.status().await.is_err());
    assert!(seen.lock().unwrap().is_empty());
}

/// The app used the tunnel, and now the phone is at home again: the calls and the
/// page take the private network, not the way that was right before.
#[tokio::test(flavor = "multi_thread")]
async fn at_home_again_the_private_network_is_used() {
    let c = testkit::cert();
    let (at, seen) = a_box(&c).await;
    crate::route::register(&at, Some("kvm.example.com"), testkit::pinned(&c.fp));
    // A tunnel that nothing answers.
    let away = || async {
        let f = crate::forward::Forwarder::start("ws://127.0.0.1:9/e2e").await.unwrap();
        crate::route::set(&at, Way::Tunnel, Some(Arc::new(f)));
    };
    away().await;
    let api = PageApi { target: at.clone(), pinned: testkit::pinned(&c.fp), token: "app-token".into() };
    assert!(api.status().await.is_ok());
    assert_eq!(seen.lock().unwrap().len(), 1);
    let p = PageProxy::start(&at, testkit::pinned(&c.fp), "box-session".into(), Way::Private).await.unwrap();
    let cookie = enter(&p).await;
    away().await;
    let (st, a) = ask(p.addr(), "GET /api/users", &[("Cookie", &cookie)]).await;
    assert_eq!(st, 200, "{a}");
}

/// The computer slept: an idle connection is dead and nothing says so. The next
/// request takes a new one.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_idle_connection_is_not_used_again() {
    let c = testkit::cert();
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap().to_string();
    let acc = testkit::acceptor(&c);
    tokio::spawn(async move {
        // Each connection answers one request, then stays open and says nothing.
        while let Ok((s, _)) = l.accept().await {
            let acc = acc.clone();
            tokio::spawn(async move {
                let mut t = acc.accept(s).await.unwrap();
                let mut b = [0u8; 4096];
                let _ = t.read(&mut b).await;
                let _ = t.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await;
                while t.read(&mut b).await.is_ok_and(|n| n > 0) {}
            });
        }
    });
    crate::route::register(&at, None, testkit::pinned(&c.fp));
    let p = PageProxy::start(&at, testkit::pinned(&c.fp), "box-session".into(), Way::Private).await.unwrap();
    let cookie = enter(&p).await;
    let h = [("Cookie", cookie.as_str())];
    assert_eq!(ask(p.addr(), "GET /", &h).await.0, 200);
    tokio::time::sleep(KEEP_FOR * 2).await;
    let r = tokio::time::timeout(Duration::from_secs(3), ask(p.addr(), "GET /", &h)).await;
    assert_eq!(r.expect("the request hangs").0, 200);
}

/// Another user of the computer connects to the port: Linux says whose connection it is.
#[cfg(target_os = "linux")]
#[test]
fn a_connection_has_an_owner() {
    let v4 = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 1 1 0 100 0 0 10 0\n\
   1: 0100007F:C350 0100007F:1F90 01 00000000:00000000 00:00000000 00000000  1001        0 2 1 0 20 4 30 10 -1\n";
    let v6 = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid\n\
   0: 0000000000000000FFFF00000100007F:C351 0000000000000000FFFF00000100007F:1F90 01 00000000:00000000 00:00000000 00000000  1002        0 3\n";
    let at: SocketAddr = "127.0.0.1:8080".parse().unwrap();
    let from = |p: u16| SocketAddr::from(([127, 0, 0, 1], p));
    assert_eq!(owner_in(v4, from(50000), at), Some(1001));
    assert_eq!(owner_in(v6, from(50001), at), Some(1002), "a client with an IPv6 socket");
    assert_eq!(owner_in(v4, from(50001), at), None);
    assert_eq!(owner_in(v4, from(50000), from(9)), None, "another port");
}

/// A sign-in link of the box has no place in this page either.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_code_is_not_taken_here() {
    let (p, seen) = page().await;
    let c = enter(&p).await;
    let own = format!("http://{}", p.addr());
    let h = [("Cookie", c.as_str()), ("Origin", own.as_str()), ("Content-Length", "0")];
    assert_eq!(ask(p.addr(), "POST /api/login/code", &h).await.0, 403);
    assert!(seen.lock().unwrap().is_empty());
}
