//! The engine without the network: the saved boxes, edits, removal and the
//! answers the screens read. Sign-in and pairing against a stand-in box are
//! in live_tests.rs and pairing_tests.rs.

use super::*;
use crate::store::TestSealer;

fn engine(dir: &std::path::Path) -> Engine {
    Engine::new(Some(dir.join("boxes.json")), Box::new(TestSealer), no_sink())
}

fn boxes(e: &Engine) -> Vec<Value> {
    serde_json::from_str::<Vec<Value>>(&e.boxes()).unwrap()
}

fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("tapkvm-engine-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_trusted_box_is_saved_and_kept_between_runs() {
    let d = dir("kept");
    let mut e = engine(&d);
    assert!(boxes(&e).is_empty());
    e.trust("kvm.example.com", "Rack", &"AB".repeat(32));
    let b = &boxes(&e)[0];
    assert_eq!((b["name"].as_str(), b["address"].as_str()), (Some("Rack"), Some("kvm.example.com")));
    assert_eq!(b["signedIn"], false);
    assert_eq!(b["status"], "unknown", "not checked yet");
    let again = engine(&d);
    assert_eq!(boxes(&again).len(), 1, "read back from the file");
    assert_eq!(again.saved("kvm.example.com:443").unwrap().fp, "ab".repeat(32), "the fingerprint kept in lower case");
}

#[test]
fn a_token_from_sign_in_is_kept_sealed() {
    let d = dir("token");
    let mut e = engine(&d);
    e.trust("192.0.2.7", "Office", &"cd".repeat(32));
    let b = e.saved("192.0.2.7").unwrap();
    e.signed_in(b, "secret-token".into());
    assert_eq!(boxes(&e)[0]["signedIn"], true);
    let file = std::fs::read_to_string(d.join("boxes.json")).unwrap();
    assert!(!file.contains("secret-token"), "the token is never in the file in the clear");
    assert_eq!(engine(&d).saved("192.0.2.7").unwrap().token.as_deref(), Some("secret-token"));
}

#[test]
fn the_internet_address_is_never_given_to_the_screens() {
    let d = dir("tunnel");
    let mut e = engine(&d);
    e.trust("192.0.2.8", "Lab", &"ef".repeat(32));
    assert_eq!(e.edit("192.0.2.8", "Lab", "kvm.example.com"), "");
    let all = e.boxes();
    assert!(!all.contains("kvm.example.com"), "{all}");
    assert_eq!(boxes(&e)[0]["tunnel"], true, "only that there is one");
    assert_eq!(e.edit("192.0.2.8", "Lab 2", ""), "", "empty keeps the internet address");
    assert_eq!(e.saved("192.0.2.8").unwrap().tunnel.as_deref(), Some("kvm.example.com"));
    assert_eq!(boxes(&e)[0]["name"], "Lab 2");
}

#[test]
fn an_edit_needs_a_name_and_a_good_host_name() {
    let d = dir("edit");
    let mut e = engine(&d);
    e.trust("192.0.2.9", "Lab", &"01".repeat(32));
    assert_eq!(e.edit("192.0.2.9", "  ", ""), "Give the box a name.");
    assert!(!e.edit("192.0.2.9", "Lab", "not a host/with path?").is_empty());
    assert_eq!(e.edit("192.0.2.99", "Lab", ""), NOT_LISTED);
}

#[test]
fn a_box_is_removed_with_its_token() {
    let d = dir("remove");
    let mut e = engine(&d);
    e.trust("192.0.2.10", "A", &"02".repeat(32));
    e.trust("192.0.2.11", "B", &"03".repeat(32));
    e.remove("192.0.2.10:443");
    assert_eq!(boxes(&e).iter().map(|b| b["name"].as_str().unwrap()).collect::<Vec<_>>(), ["B"]);
    assert_eq!(boxes(&engine(&d)).len(), 1);
}

#[test]
fn the_same_box_is_saved_once() {
    let d = dir("once");
    let mut e = engine(&d);
    e.trust("Box.Lan", "One", &"04".repeat(32));
    e.trust("box.lan:443", "One again", &"04".repeat(32));
    assert_eq!(boxes(&e).len(), 1);
    assert_eq!(boxes(&e)[0]["name"], "One again");
}

#[test]
fn a_box_opens_only_when_signed_in() {
    let d = dir("open");
    let mut e = engine(&d);
    assert_eq!(e.open("192.0.2.12"), NOT_LISTED);
    e.trust("192.0.2.12", "C", &"05".repeat(32));
    assert_eq!(e.open("192.0.2.12"), "Sign in to this box first.");
    let s: Value = serde_json::from_str(&e.stream()).unwrap();
    assert_eq!(s["ended"], "Not connected", "no stream");
}

#[test]
fn a_pairing_link_reads_or_says_what_is_wrong() {
    let d = dir("pair");
    let e = engine(&d);
    let fp = "ab".repeat(32);
    let ok: Value = serde_json::from_str(&e.pair_link(&format!("tapkvm://pair?host=192.0.2.13:443&code=123456&fp={fp}"))).unwrap();
    assert_eq!((ok["host"].as_str(), ok["code"].as_str()), (Some("192.0.2.13:443"), Some("123456")));
    let bad: Value = serde_json::from_str(&e.pair_link("https://example.com")).unwrap();
    assert!(bad["error"].as_str().is_some_and(|s| !s.is_empty()), "{bad}");
}

#[test]
fn a_paired_box_keeps_the_name_it_had() {
    let d = dir("paired");
    let mut e = engine(&d);
    e.trust("192.0.2.14", "My name", &"06".repeat(32));
    let l = pairing::parse(&format!("tapkvm://pair?host=192.0.2.14&code=123456&fp={}", "06".repeat(32))).unwrap();
    let done = pairing::Paired { name: "box-name".into(), token: "t".into(), role: "admin".into(), tunnel: Some("kvm.example.com".into()) };
    let r: Value = serde_json::from_str(&e.paired(&l, done)).unwrap();
    assert_eq!(r["name"], "My name");
    let b = e.saved("192.0.2.14").unwrap();
    assert_eq!((b.token.as_deref(), b.tunnel.as_deref()), (Some("t"), Some("kvm.example.com")));
}

#[test]
fn diagnostics_give_no_addresses() {
    let d = dir("diag");
    let mut e = engine(&d);
    e.trust("192.0.2.15", "Secret name", &"07".repeat(32));
    let t = e.diagnostics();
    assert!(t.contains("saved boxes: 1") && !t.contains("192.0.2.15") && !t.contains("Secret name"), "{t}");
}

#[test]
fn the_release_build_has_no_sample_boxes() {
    let d = dir("samples");
    let e = engine(&d);
    assert_eq!(boxes(&e).len(), if cfg!(feature = "samples") { 2 } else { 0 });
}
