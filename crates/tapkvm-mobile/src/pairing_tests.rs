//! Pairing links as the admin page writes them, and pairing against the client's stand-in box.

use super::*;
use crate::fake_server::{Reply, Server};

const FP: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn link(host: &str, code: &str, fp: &str) -> String {
    format!("tapkvm://pair?host={host}&code={code}&fp={fp}")
}

/// The link the admin page writes, and the ways people and phones hand it over.
#[test]
fn a_pairing_link_is_read() {
    let want = PairLink { host: "tapkvm.lan:443".into(), code: "123456".into(), fp: FP.into(), tunnel: None };
    for text in [
        link("tapkvm.lan", "123456", FP),
        format!("  {}\n", link("tapkvm.lan", "123456", FP)),
        // Upper-case hex, colons, the scheme in capitals: as fingerprints are written and links are typed.
        link("tapkvm.lan", "123456", &tls::pretty(FP)),
        link("tapkvm.lan", "123456", &FP.to_uppercase()).replace("tapkvm://pair", "TAPKVM://PAIR"),
        // Parameters in any order, unknown ones ignored (a newer box).
        format!("tapkvm://pair?fp={FP}&v=2&code=123456&host=tapkvm.lan"),
    ] {
        assert_eq!(parse(&text), Ok(want.clone()), "{text:?}");
    }
    let p = parse(&link("10.0.0.5:8443", "000001", FP)).unwrap();
    assert_eq!((p.host.as_str(), p.code.as_str()), ("10.0.0.5:8443", "000001"));
    // An IPv6 address, bracketed and percent-encoded as a link carries it.
    assert_eq!(parse(&link("%5Bfe80%3A%3A1%5D%3A8443", "123456", FP)).unwrap().host, "[fe80::1]:8443");
    assert_eq!(parse(&link("[fe80::1]", "123456", FP)).unwrap().host, "[fe80::1]:443");
}

/// A broken link says what is wrong; nothing is guessed.
#[test]
fn a_broken_pairing_link_says_what_is_wrong() {
    for (text, says) in [
        ("https://tapkvm.lan/".to_string(), "not a TapKVM pairing code"),
        ("tapkvm://login?host=a&code=123456".to_string(), "not a TapKVM pairing code"),
        (format!("tapkvm://pair?code=123456&fp={FP}"), "no box address"),
        (link("", "123456", FP), "no box address"),
        (link("evil.lan/x", "123456", FP), "no box address"),
        (link("user@evil.lan", "123456", FP), "no box address"),
        (link("a b", "123456", FP), "no box address"),
        (link("tapkvm.lan", "12345", FP), "6 digits"),
        (link("tapkvm.lan", "1234567", FP), "6 digits"),
        (link("tapkvm.lan", "12a456", FP), "6 digits"),
        (format!("tapkvm://pair?host=tapkvm.lan&fp={FP}"), "6 digits"),
        (link("tapkvm.lan", "123456", "abcd"), "fingerprint"),
        (link("tapkvm.lan", "123456", &format!("{}zz", &FP[2..])), "fingerprint"),
        ("tapkvm://pair?host=tapkvm.lan&code=123456".to_string(), "fingerprint"),
        (format!("{}&host=other.lan", link("tapkvm.lan", "123456", FP)), "twice"),
        (link("tapkvm.lan", "123456", "%zz"), "fingerprint"),
    ] {
        let e = parse(&text).unwrap_err();
        assert!(e.contains(says), "{text:?}: {e:?} should say {says:?}");
    }
}

/// What is meant as a pairing link is told apart from a box's address.
#[test]
fn a_pairing_link_is_told_from_an_address() {
    for t in ["tapkvm://pair?host=x", " TAPKVM://anything", "tapkvm:pair"] {
        assert!(is_link(t), "{t:?}");
    }
    for t in ["tapkvm.lan", "tapkvm.lan:8443", "https://tapkvm.lan", "10.0.0.5", ""] {
        assert!(!is_link(t), "{t:?}");
    }
}

pub(super) fn pair_box() -> Server {
    Server::start(|r| {
        if r.is("GET", "/api/info") {
            return Reply::json(200, serde_json::json!({"name": "Rack Pi", "protocol": 1}));
        }
        if !r.is("POST", "/api/pair") {
            return Reply::json(404, serde_json::json!({}));
        }
        match r.json()["code"].as_str().unwrap_or("") {
            "123456" => Reply::json(200, serde_json::json!({"token": "pair-token", "user": "tv", "role": "viewer", "device_id": 4})),
            "222222" => Reply::json(403, serde_json::json!({"error": "set up an authenticator first", "code": "totp_enrol_required"})),
            "333333" => Reply::json(429, serde_json::json!({"error": "too many failed attempts"})),
            _ => Reply::json(401, serde_json::json!({"error": "invalid or expired pairing code"})),
        }
    })
}

/// Pairing against a stand-in box: the box's name over the pinned certificate,
/// then the code and this phone for a token.
#[test]
fn pairing_gets_a_token_from_the_pinned_box() {
    let s = pair_box();
    let l = PairLink { host: s.addr.clone(), code: "123456".into(), fp: s.fingerprint.clone(), tunnel: None };
    assert_eq!(pair(&l, "Pixel 8"), Ok(Paired { name: "Rack Pi".into(), token: "pair-token".into(), role: "viewer".into(), tunnel: None }));
    let reqs = s.requests();
    let b = reqs.iter().find(|r| r.is("POST", "/api/pair")).unwrap().json();
    assert_eq!(b, serde_json::json!({"code": "123456", "device": {"name": "Pixel 8", "platform": "android"}}));
}

/// The box's refusals come back in words a person can act on.
#[test]
fn a_refused_pairing_says_why() {
    let s = pair_box();
    for (code, says) in [("999999", "wrong, used or expired"), ("222222", "authenticator"), ("333333", "Too many tries")] {
        let l = PairLink { host: s.addr.clone(), code: code.into(), fp: s.fingerprint.clone(), tunnel: None };
        let e = pair(&l, "Pixel 8").unwrap_err();
        assert!(e.contains(says), "{code}: {e}");
    }
}

/// The code goes only to the box whose certificate the QR code names.
#[test]
fn the_code_goes_only_to_the_box_in_the_qr_code() {
    let s = pair_box();
    let l = PairLink { host: s.addr.clone(), code: "123456".into(), fp: FP.into(), tunnel: None };
    let e = pair(&l, "Pixel 8").unwrap_err();
    assert!(e.contains("certificate"), "{e}");
    assert!(s.log().is_empty(), "nothing was sent: {:?}", s.log());
}

/// The box's tunnel hostname comes with the pairing when it has one, and only a
/// plain hostname is taken (D159).
#[test]
fn pairing_keeps_the_boxs_tunnel() {
    for (said, kept) in [(Some("kvm.example.com"), Some("kvm.example.com")), (Some("http://10.0.0.1:8080/x"), None), (None, None)] {
        let s = Server::start(move |r| {
            if r.is("GET", "/api/info") {
                return Reply::json(200, serde_json::json!({"name": "Rack Pi", "tunnel": said}));
            }
            Reply::json(200, serde_json::json!({"token": "pair-token", "role": "viewer"}))
        });
        let l = PairLink { host: s.addr.clone(), code: "123456".into(), fp: s.fingerprint.clone(), tunnel: None };
        assert_eq!(pair(&l, "Pixel 8").unwrap().tunnel.as_deref(), kept, "{said:?}");
    }
}

/// A link from a box with remote access names its tunnel; only a plain hostname is taken (D176).
#[test]
fn a_pairing_link_reads_the_tunnel() {
    let t = parse(&format!("{}&tunnel=kvm.example.com", link("tapkvm.lan", "123456", FP))).unwrap();
    assert_eq!(t.tunnel.as_deref(), Some("kvm.example.com"));
    for bad in ["http://10.0.0.1:8080/x", "", "not a host"] {
        let t = parse(&format!("{}&tunnel={bad}", link("tapkvm.lan", "123456", FP))).unwrap();
        assert_eq!(t.tunnel, None, "{bad:?}");
    }
}

/// Away from the box's network the code goes through the tunnel, inside the box's own
/// TLS, pinned to the certificate in the link (D176).
#[test]
fn pairing_goes_through_the_tunnel_when_the_box_is_not_on_this_network() {
    let s = pair_box();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let url = rt.block_on(crate::live::tests::relay_to(s.addr.clone()));
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let (pinned, _) = tls::client_config(Some(&s.fingerprint));
    tapkvm_reach::route::register_local_tunnel(&gone, &url, pinned);
    let l = PairLink { host: gone, code: "123456".into(), fp: s.fingerprint.clone(), tunnel: Some("kvm.example.com".into()) };
    let p = pair(&l, "Pixel 8").unwrap();
    assert_eq!((p.token.as_str(), p.tunnel.as_deref()), ("pair-token", Some("kvm.example.com")));
    assert!(s.requests().iter().any(|r| r.is("POST", "/api/pair")));
}

/// Whatever answers at the tunnel, the code goes only to the certificate in the link:
/// Cloudflare, or anyone in its place, gets nothing (D176).
#[test]
fn the_code_never_goes_through_the_tunnel_to_another_certificate() {
    let s = pair_box();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let url = rt.block_on(crate::live::tests::relay_to(s.addr.clone()));
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let (pinned, _) = tls::client_config(Some(FP));
    tapkvm_reach::route::register_local_tunnel(&gone, &url, pinned);
    let l = PairLink { host: gone, code: "123456".into(), fp: FP.into(), tunnel: Some("kvm.example.com".into()) };
    let e = pair(&l, "Pixel 8").unwrap_err();
    assert!(e.contains("certificate") || e.contains("reach"), "{e}");
    assert!(s.log().is_empty(), "nothing was sent: {:?}", s.log());
}

/// A host name has at most 253 characters (RFC 1035), and a port can follow.
/// A longer one is refused, not sent to the resolver.
#[test]
fn a_pairing_link_with_a_too_long_host_is_refused() {
    let long = |n: usize| ["a".repeat(63), "b".repeat(63), "c".repeat(63), "d".repeat(63)].join(".")[..n].to_string();
    assert_eq!(parse(&link(&long(253), "123456", FP)).unwrap().host, format!("{}:443", long(253)));
    assert_eq!(parse(&link(&format!("{}:8443", long(253)), "123456", FP)).unwrap().host, format!("{}:8443", long(253)));
    for host in [long(254), format!("{}:8443", long(254)), "x".repeat(5000)] {
        let e = parse(&link(&host, "123456", FP)).unwrap_err();
        assert!(e.contains("too long"), "{}: {e}", host.len());
    }
}

/// The log has no box name: logcat can be read by other tools on the phone.
#[test]
fn the_pairing_log_names_no_box() {
    let lines = crate::live::tests::logs();
    let s = Server::start(|r| {
        if r.is("GET", "/api/info") {
            return Reply::json(200, serde_json::json!({"name": "log-box-k3"}));
        }
        Reply::json(200, serde_json::json!({"token": "pair-token", "role": "viewer"}))
    });
    let l = PairLink { host: s.addr.clone(), code: "123456".into(), fp: s.fingerprint.clone(), tunnel: None };
    assert_eq!(pair(&l, "Pixel 8").unwrap().name, "log-box-k3");
    let lines = lines.lock().unwrap().clone();
    assert!(!lines.iter().any(|l| l.contains("log-box-k3")), "{lines:?}");
}
