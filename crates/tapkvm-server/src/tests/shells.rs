//! Web terminal (D66) and serial console (D76) WebSockets over a real TCP
//! listener: the single-use token, every refusal, and a whole terminal
//! session against a fake root helper that plays the shell.

use super::stream::serve;
use super::*;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio_tungstenite::tungstenite::Message;

type Ws = super::stream::Ws;

async fn ws(addr: SocketAddr, path: &str) -> Ws {
    tokio_tungstenite::connect_async(format!("ws://{addr}{path}")).await.unwrap().0
}

/// The next message that isn't a ping.
async fn next(ws: &mut Ws) -> Option<Message> {
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next()).await.expect("a message in time") {
            Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => continue,
            Some(Ok(m)) => return Some(m),
            _ => return None,
        }
    }
}

/// The reason in the server's `{"closed": …}`.
async fn closed(ws: &mut Ws) -> String {
    loop {
        match next(ws).await {
            Some(Message::Text(t)) => {
                let v: Value = serde_json::from_str(&t).unwrap();
                if let Some(c) = v["closed"].as_str() {
                    return c.to_string();
                }
            }
            Some(_) => continue,
            None => panic!("closed without a reason"),
        }
    }
}

fn audits(app: &App, action: &str) -> Vec<(String, String, String)> {
    app.db.audit_list(0, None, "").unwrap().into_iter().filter(|e| e.action == action).map(|e| (e.actor, e.target, e.result)).collect()
}

/// An elevated admin-page session for `admin`: its token.
fn web_session(app: &App) -> (i64, String) {
    let id = app.db.user_by_name("admin").unwrap().unwrap().id;
    let (web, _, _) = app.sessions.issue(id, None, "web", 3600).unwrap();
    app.sessions.elevate(&web).unwrap();
    (id, web)
}

/// A fake root helper that answers a terminal request with `header`, then
/// plays a shell: typed bytes come back as they are, a resize as
/// `size CxR`, and `exit\r` hangs up.
fn fake_shell(name: &str, header: &'static str) -> (std::path::PathBuf, Arc<Mutex<Vec<Value>>>) {
    let dir = crate::testtmp::dir(&format!("sh-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("n.sock");
    let l = tokio::net::UnixListener::bind(&path).unwrap();
    let seen: Arc<Mutex<Vec<Value>>> = Default::default();
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((sock, _)) = l.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let mut r = BufReader::new(sock);
                let mut line = String::new();
                if r.read_line(&mut line).await.is_err() {
                    return;
                }
                log.lock().unwrap().push(serde_json::from_str(&line).unwrap_or(Value::Null));
                let mut s = r.into_inner();
                s.write_all(format!("{header}\n").as_bytes()).await.unwrap();
                loop {
                    let mut head = [0u8; 3];
                    if s.read_exact(&mut head).await.is_err() {
                        return;
                    }
                    let mut p = vec![0u8; u16::from_be_bytes([head[1], head[2]]) as usize];
                    s.read_exact(&mut p).await.unwrap();
                    match head[0] {
                        0 if p == b"exit\r" => return,
                        0 => s.write_all(&p).await.unwrap(),
                        _ => {
                            let (c, r) = (u16::from_be_bytes([p[0], p[1]]), u16::from_be_bytes([p[2], p[3]]));
                            s.write_all(format!("size {c}x{r}").as_bytes()).await.unwrap();
                        }
                    }
                }
            });
        }
    });
    (path, seen)
}

fn app_with_netd(path: &std::path::Path) -> Arc<App> {
    let mut cfg = Config::default();
    cfg.network.netd_socket = path.to_string_lossy().into_owned();
    test_app_with(cfg).0
}

async fn open_terminal(addr: SocketAddr, first: Value) -> Ws {
    let mut w = ws(addr, "/api/terminal/ws").await;
    w.send(Message::Text(first.to_string().into())).await.unwrap();
    w
}

async fn bin(ws: &mut Ws) -> Vec<u8> {
    match next(ws).await {
        Some(Message::Binary(b)) => b.to_vec(),
        m => panic!("binary expected, got {m:?}"),
    }
}

/// A whole terminal: the window size goes with the request, typing and
/// resizes reach the shell, its output reaches the browser, and the end is
/// audited with byte counts only.
#[tokio::test]
async fn a_terminal_session_end_to_end() {
    let _one = crate::terminal::SLOT_TESTS.lock().await;
    let (sock, seen) = fake_shell("term", r#"{"ok":true}"#);
    let app = app_with_netd(&sock);
    app.db.set_setting("terminal.enabled", "1").unwrap();
    app.db.set_setting("terminal.user", "pi root").unwrap();
    let addr = serve(app.clone()).await;
    let (id, web) = web_session(&app);

    let tok = app.sessions.issue_terminal(id, &web).unwrap();
    let mut w = open_terminal(addr, json!({ "token": tok, "resize": [100, 30], "user": "root" })).await;
    w.send(Message::Binary(b"ls\r".to_vec().into())).await.unwrap();
    assert_eq!(bin(&mut w).await, b"ls\r");
    w.send(Message::Text(r#"{"resize":[120,40]}"#.into())).await.unwrap();
    assert_eq!(bin(&mut w).await, b"size 120x40");
    w.send(Message::Text(r#"{"other":1}"#.into())).await.unwrap();
    w.send(Message::Ping(vec![1].into())).await.unwrap();
    w.close(None).await.unwrap();
    eventually("the close is audited", 5, || !audits(&app, "terminal.close").is_empty()).await;
    let req = seen.lock().unwrap()[0].clone();
    assert_eq!(
        (req["cmd"].as_str(), req["user"].as_str(), req["cols"].as_u64(), req["rows"].as_u64()),
        (Some("terminal"), Some("root"), Some(100), Some(30))
    );
    assert_eq!(audits(&app, "terminal.open"), [("admin".to_string(), "as root".to_string(), "ok".to_string())]);
    let (_, t, _) = audits(&app, "terminal.close").remove(0);
    assert!(t.starts_with("as root, after ") && t.ends_with("3 bytes typed, 14 bytes shown: browser closed"), "{t}");

    // The token was single use.
    let mut w = open_terminal(addr, json!({ "token": tok })).await;
    assert_eq!(closed(&mut w).await, "invalid or expired token");

    // The shell exits: the session ends (default account: the first one).
    let tok = app.sessions.issue_terminal(id, &web).unwrap();
    let mut w = open_terminal(addr, json!({ "token": tok })).await;
    w.send(Message::Binary(b"exit\r".to_vec().into())).await.unwrap();
    eventually("the shell's end is audited", 5, || audits(&app, "terminal.close").len() == 2).await;
    assert!(audits(&app, "terminal.close")[0].1.ends_with("shell exited") || audits(&app, "terminal.close")[1].1.ends_with("shell exited"));
    assert_eq!(seen.lock().unwrap()[1]["user"], "pi");
    let _ = w.close(None).await;

    // Turned off during the session: ended by the next check, with the reason.
    let tok = app.sessions.issue_terminal(id, &web).unwrap();
    let mut w = open_terminal(addr, json!({ "token": tok })).await;
    w.send(Message::Binary(b"x".to_vec().into())).await.unwrap();
    assert_eq!(bin(&mut w).await, b"x");
    app.db.set_setting("terminal.enabled", "0").unwrap();
    assert_eq!(closed(&mut w).await, "the terminal was turned off");
}

/// Every way a terminal is refused before a shell starts.
#[tokio::test]
async fn terminal_refusals() {
    let _one = crate::terminal::SLOT_TESTS.lock().await;
    let (sock, _seen) = fake_shell("term-no", r#"{"ok":false,"error":"no such account"}"#);
    let app = app_with_netd(&sock);
    app.db.set_setting("terminal.user", "pi").unwrap();
    let addr = serve(app.clone()).await;
    let (id, web) = web_session(&app);

    let mut w = open_terminal(addr, json!({ "token": "nope" })).await;
    assert_eq!(closed(&mut w).await, "invalid or expired token");
    assert_eq!(audits(&app, "terminal.open")[0].2, "failed: invalid, expired or already used token");
    // Not a terminal token.
    let mut w = open_terminal(addr, json!({ "token": web })).await;
    assert_eq!(closed(&mut w).await, "invalid or expired token");

    // Turned off.
    let mut w = open_terminal(addr, json!({ "token": app.sessions.issue_terminal(id, &web).unwrap() })).await;
    assert_eq!(closed(&mut w).await, "not allowed");
    app.db.set_setting("terminal.enabled", "1").unwrap();
    // An account that isn't turned on.
    let mut w = open_terminal(addr, json!({ "token": app.sessions.issue_terminal(id, &web).unwrap(), "user": "root" })).await;
    assert_eq!(closed(&mut w).await, "the web terminal is not turned on for root");
    assert!(
        audits(&app, "terminal.open").iter().any(|(_, t, r)| t == "root" && r.starts_with("failed: the web terminal is not turned on"))
    );
    // The root helper refuses.
    let mut w = open_terminal(addr, json!({ "token": app.sessions.issue_terminal(id, &web).unwrap() })).await;
    assert_eq!(closed(&mut w).await, "no such account");
    assert!(audits(&app, "terminal.open").iter().any(|(_, t, r)| t == "pi" && r == "failed: no such account"));
    // Something that isn't a first message at all.
    let mut w = ws(addr, "/api/terminal/ws").await;
    w.send(Message::Binary(vec![1, 2].into())).await.unwrap();
    assert!(next(&mut w).await.is_none_or(|m| matches!(m, Message::Close(_))));

    // Too many wrong tokens from one address.
    for _ in 0..30 {
        app.login_ip.fail("127.0.0.1");
    }
    let mut w = open_terminal(addr, json!({ "token": "nope" })).await;
    assert_eq!(closed(&mut w).await, "too many attempts; try again later");
}

async fn open_console(addr: SocketAddr, token: &str) -> String {
    let mut w = ws(addr, "/api/console/ws").await;
    w.send(Message::Text(json!({ "token": token }).to_string().into())).await.unwrap();
    closed(&mut w).await
}

/// The serial console refuses before touching a port: token, permission,
/// settings; then the root helper's grant and the port itself (audited).
#[tokio::test]
async fn console_refusals() {
    let _one = crate::console::SLOT_TESTS.lock().await;
    let refusing =
        FakeNetd::start("console-no", |_| crate::netctl::NetdResponse { ok: false, error: Some("port busy".into()), ..Default::default() });
    let (app, _rx, _dir) = test_app_netd("console-no", &refusing);
    let addr = serve(app.clone()).await;
    let (id, web) = web_session(&app);

    assert_eq!(open_console(addr, "nope").await, "invalid or expired token");
    assert_eq!(audits(&app, "console.open")[0].2, "failed: invalid, expired or already used token");
    // Off.
    assert_eq!(
        open_console(addr, &app.sessions.issue_console(id, &web).unwrap()).await,
        "the serial console is off (Settings → Remote control → Serial console)"
    );
    app.db.set_setting("console.enabled", "1").unwrap();
    app.db.set_setting("console.port", "/dev/ttyUSB97").unwrap();
    // The helper refuses the port.
    assert_eq!(open_console(addr, &app.sessions.issue_console(id, &web).unwrap()).await, "port busy");
    assert_eq!(refusing.sent("serial_grant")[0]["port"], "/dev/ttyUSB97");
    assert!(audits(&app, "console.open").iter().any(|(_, t, r)| t == "/dev/ttyUSB97 at 115200 baud" && r == "failed: port busy"));
    // A viewer's token (no console.use).
    let viewer = app.db.user_by_name("viewer").unwrap().unwrap().id;
    let (vweb, _, _) = app.sessions.issue(viewer, None, "web", 3600).unwrap();
    assert_eq!(open_console(addr, &app.sessions.issue_console(viewer, &vweb).unwrap()).await, "not allowed");

    // Granted, but there is no such port.
    let granting = FakeNetd::start("console-ok", |_| crate::netctl::NetdResponse::ok(Value::Null));
    let (app, _rx, _dir) = test_app_netd("console-ok", &granting);
    app.db.set_setting("console.enabled", "1").unwrap();
    app.db.set_setting("console.port", "/dev/ttyUSB97").unwrap();
    let addr = serve(app.clone()).await;
    let (id, web) = web_session(&app);
    let why = open_console(addr, &app.sessions.issue_console(id, &web).unwrap()).await;
    assert!(why.starts_with("/dev/ttyUSB97: "), "{why}");
    assert!(!crate::console::in_use(), "the slot is free again");

    // No root helper at all.
    let (app, _rx) = test_app();
    app.db.set_setting("console.enabled", "1").unwrap();
    app.db.set_setting("console.port", "/dev/ttyUSB97").unwrap();
    let addr = serve(app.clone()).await;
    let (id, web) = web_session(&app);
    let why = open_console(addr, &app.sessions.issue_console(id, &web).unwrap()).await;
    assert!(why.contains("system helper"), "{why}");
    for _ in 0..30 {
        app.login_ip.fail("127.0.0.1");
    }
    assert_eq!(open_console(addr, "nope").await, "too many attempts; try again later");
}
