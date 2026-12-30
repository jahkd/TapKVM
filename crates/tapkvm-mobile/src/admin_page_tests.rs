use super::*;
use crate::fake_server::{Reply, Server};
use std::io::{Read, Write};

fn saved(s: &Server) -> Option<Saved> {
    Some(Saved {
        name: "rack".into(),
        addr: s.addr.clone(),
        fp: s.fingerprint.clone(),
        token: Some("tok".into()),
        tunnel: None,
        ..Default::default()
    })
}

fn a_box() -> Server {
    Server::start(|r| {
        if r.is("GET", "/") {
            return Reply::Http(200, b"the page".to_vec());
        }
        assert_eq!(r.header("authorization"), Some("Bearer tok"));
        if r.is("GET", "/api/admin-page") {
            return Reply::json(200, json!({ "remote": false, "tunnel": true, "can_open": true, "can_change": true }));
        }
        let b = r.json();
        match b["code"].as_str() {
            None => Reply::json(401, json!({ "error": "code", "code": "confirm_required", "totp": true })),
            Some("123456") if r.is("POST", "/api/admin-page/open") => Reply::json(200, json!({ "session": "s", "ttl": 60 })),
            Some("123456") => Reply::json(200, json!({ "remote": b["on"] })),
            Some(_) => Reply::json(401, json!({ "error": "That code is wrong." })),
        }
    })
}

fn v(s: String) -> Value {
    serde_json::from_str(&s).unwrap()
}

/// One request to the page's port, as the web view sends it.
fn get(at: &str, path: &str, cookie: &str) -> std::io::Result<String> {
    let mut c = std::net::TcpStream::connect(at)?;
    write!(c, "GET {path} HTTP/1.1\r\nHost: {at}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n")?;
    let mut s = String::new();
    c.read_to_string(&mut s)?;
    Ok(s)
}

/// The box's question, a wrong answer and the right one; then the page works on its port
/// until it is closed.
#[test]
fn the_page_opens_after_the_check_and_ends_when_closed() {
    let s = a_box();
    assert_eq!(v(open(saved(&s), "", "")), json!({ "confirm": "code" }));
    assert_eq!(v(open(saved(&s), "code", "000000")), json!({ "confirm": "code", "why": "That code is wrong." }));
    let r = v(open(saved(&s), "code", "123456"));
    let link = r["link"].as_str().unwrap().strip_prefix("http://").unwrap();
    let (at, path) = link.split_once('/').unwrap();
    assert!(at.starts_with("127.0.0.1:"), "{at}");
    let a = get(at, &format!("/{path}"), "").unwrap();
    let cookie = a.lines().find_map(|l| l.strip_prefix("set-cookie: tapkvm_page_")).unwrap();
    let cookie = format!("tapkvm_page_{}", cookie.split(';').next().unwrap());
    assert!(get(at, "/", &cookie).unwrap().ends_with("the page"));
    close();
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(!get(at, "/", &cookie).unwrap_or_default().contains("the page"), "the closed page answers no more");
}

#[test]
fn the_switch_and_the_state_as_json() {
    let s = a_box();
    assert_eq!(v(status(saved(&s))), json!({ "remote": false, "tunnel": true, "canOpen": true, "canChange": true }));
    assert_eq!(v(set_remote(saved(&s), true, "", "")), json!({ "confirm": "code" }));
    assert_eq!(v(set_remote(saved(&s), true, "code", "123456")), json!({ "remote": true }));
    assert_eq!(v(set_remote(saved(&s), false, "code", "123456")), json!({ "remote": false }));
}

/// Nothing is asked of a box without a sign-in, and an older box says it is too old.
#[test]
fn a_box_that_cannot_open_its_page_says_why() {
    assert!(v(open(None, "", ""))["error"].as_str().unwrap().contains("not on the list"));
    let s = Server::start(|_| Reply::json(404, json!({})));
    let out = saved(&s).map(|b| Saved { token: None, ..b });
    assert!(v(status(out))["error"].as_str().unwrap().contains("Sign in"));
    assert!(s.log().is_empty());
    assert!(v(open(saved(&s), "", ""))["error"].as_str().unwrap().contains("too old"));
}
