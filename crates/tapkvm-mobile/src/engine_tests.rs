//! The engine without the network: the saved boxes, edits, removal and the
//! answers the screens read. Sign-in and pairing against a stand-in box are
//! in live_tests.rs and pairing_tests.rs.

use super::*;
use crate::store::TestSealer;

fn engine(dir: &std::path::Path) -> Engine {
    Engine::new(Some(dir.join("boxes.json")), Box::new(TestSealer), no_sink())
}

fn boxes(e: &Engine) -> Vec<Value> {
    serde_json::from_str::<Vec<Value>>(&e.list()).unwrap()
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

/// The person removes the box while its sign-in runs: the box does not come back. The same
/// when another box is at that address by now.
#[test]
fn a_sign_in_that_ends_after_the_removal_keeps_nothing() {
    let d = dir("late");
    let mut e = engine(&d);
    e.trust("192.0.2.8", "Office", &"cd".repeat(32));
    let copy = e.saved("192.0.2.8").unwrap();
    e.remove("192.0.2.8");
    assert_eq!(e.signed_in(copy.clone(), "late".into()), NOT_LISTED);
    assert!(boxes(&e).is_empty());
    e.trust("192.0.2.8", "Other", &"ef".repeat(32));
    assert_eq!(e.signed_in(copy, "late".into()), NOT_LISTED);
    assert_eq!(e.saved("192.0.2.8").unwrap().token, None);
    assert!(!std::fs::read_to_string(d.join("boxes.json")).unwrap().contains("token_sealed"));
}

/// As above for a pairing.
#[test]
fn a_pairing_that_ends_after_the_removal_keeps_nothing() {
    let d = dir("latepair");
    let mut e = engine(&d);
    e.trust("192.0.2.9", "Office", &"cd".repeat(32));
    let l = pairing::parse(&format!("tapkvm://pair?host=192.0.2.9&code=123456&fp={}", "cd".repeat(32))).unwrap();
    assert!(e.re_pin(&l).is_none());
    let no = e.new_pairing();
    e.remove("192.0.2.9");
    let done = pairing::Paired { name: "Office".into(), token: "late".into(), role: "admin".into(), tunnel: None };
    let r = e.paired(&l, done, no).unwrap_err();
    assert!(r.contains("stopped") && !r.contains("late"), "{r}");
    assert!(boxes(&e).is_empty(), "{:?}", boxes(&e));
    assert!(!std::fs::read_to_string(d.join("boxes.json")).unwrap().contains("token_sealed"));
}

/// The box is slow, and the person closes the sheet, and can remove the box too. The answer
/// then changes nothing on the phone, and the new sign-in is ended on the box. A pairing that
/// the person waits for is kept.
#[test]
fn a_late_pairing_is_ended_on_the_box() {
    // The number of the pairing goes up: when its sheet closes, or when the box is removed.
    for (listed, removed, waits) in [(true, true, false), (true, false, false), (false, false, false), (false, false, true)] {
        let (answer, may_answer) = mpsc::channel::<()>();
        let may_answer = Mutex::new(may_answer);
        let s = Server::start(move |r| {
            if r.is("GET", "/api/info") {
                return Reply::json(200, json!({ "name": "Rack" }));
            }
            if r.is("POST", "/api/pair") {
                may_answer.lock().unwrap().recv_timeout(Duration::from_secs(20)).unwrap();
                return Reply::json(200, json!({ "token": "pair-token", "role": "viewer" }));
            }
            Reply::json(if r.is("POST", "/api/logout") { 200 } else { 404 }, json!({}))
        });
        let mut e = engine(&dir("latepair2"));
        if listed {
            e.trust(&s.addr, "Mine", &s.fingerprint);
        }
        let no = e.new_pairing();
        let e = Mutex::new(e);
        let link = format!("tapkvm://pair?host={}&code=123456&fp={}", s.addr, s.fingerprint);
        let r = std::thread::scope(|t| {
            let pairs = t.spawn(|| pair(&e, &link, "Phone", no));
            wait_for("the code", || s.log().iter().any(|l| l == "POST /api/pair"));
            // The engine is free while the box is slow.
            match (removed, waits) {
                (true, _) => e.lock().unwrap().remove(&s.addr),
                (_, false) => _ = e.lock().unwrap().new_pairing(),
                _ => {}
            }
            answer.send(()).unwrap();
            pairs.join().unwrap()
        });
        let case = format!("listed {listed}, removed {removed}, waits {waits}");
        let r: Value = serde_json::from_str(&r).unwrap();
        let e = e.into_inner().unwrap();
        let token = e.saved(&s.addr).map(|b| b.token);
        let ended: Vec<_> = s.requests().into_iter().filter(|r| r.is("POST", "/api/logout")).collect();
        if waits {
            assert_eq!((r["name"].as_str(), token, ended.len()), (Some("Rack"), Some(Some("pair-token".into())), 0), "{case}");
        } else {
            assert_eq!(r["stopped"], "Rack", "{case}");
            assert_eq!(token, (listed && !removed).then_some(None), "{case}");
            assert_eq!(ended.len(), 1, "{case}");
            assert_eq!(ended[0].header("authorization"), Some("Bearer pair-token"), "{case}");
        }
    }
}

/// A box takes two phones with one name as one device: each installation has its own name,
/// and keeps it.
#[test]
fn each_phone_has_its_own_name() {
    let name = |d: &std::path::Path| {
        let mut e = engine(d);
        e.name_device("Phone 8");
        e.device_name()
    };
    let folders: Vec<_> = (0..8).map(|n| dir(&format!("name{n}"))).collect();
    let names: std::collections::BTreeSet<_> = folders.iter().map(|d| name(d)).collect();
    assert!(names.len() > 1 && names.iter().all(|n| n.starts_with("Phone 8 (")), "{names:?}");
    assert_eq!(name(&folders[0]), name(&folders[0]), "kept between runs");
    std::fs::write(folders[0].join("device-mark"), "damaged file").unwrap();
    assert!(!name(&folders[0]).contains("damaged"));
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
fn a_pairing_link_never_re_pins_a_box_this_phone_trusts() {
    // A link can come from any app or page. For a box on the list with another certificate,
    // it is refused before the pairing sheet, and a pair call with it sends nothing (D177).
    let d = dir("repin");
    let mut e = engine(&d);
    e.trust("192.0.2.15", "Desk", &"0a".repeat(32));
    let no = e.new_pairing();
    let other = format!("tapkvm://pair?host=192.0.2.15:443&code=123456&fp={}", "0b".repeat(32));
    let r: Value = serde_json::from_str(&e.pair_link(&other)).unwrap();
    assert!(r["error"].as_str().is_some_and(|s| s.contains("not the one this phone trusts")), "{r}");
    let e = Mutex::new(e);
    let r: Value = serde_json::from_str(&pair(&e, &other, "Android (TapKVM)", no)).unwrap();
    let mut e = e.into_inner().unwrap();
    assert!(r["error"].as_str().is_some_and(|s| s.contains("not the one this phone trusts")), "{r}");
    let l = pairing::parse(&other).unwrap();
    let done = pairing::Paired { name: "x".into(), token: "t".into(), role: "admin".into(), tunnel: None };
    let r: Value = serde_json::from_str(&e.paired(&l, done, no).unwrap_err()).unwrap();
    assert!(r["error"].is_string(), "{r}");
    let b = e.saved("192.0.2.15").unwrap();
    assert_eq!((b.fp.as_str(), b.token.as_deref()), ("0a".repeat(32).as_str(), None));
    // The same certificate pairs as before.
    let same = format!("tapkvm://pair?host=192.0.2.15&code=123456&fp={}", "0a".repeat(32));
    let r: Value = serde_json::from_str(&e.pair_link(&same)).unwrap();
    assert!(r["error"].is_null() && r["host"].as_str().is_some_and(|h| h.starts_with("192.0.2.15")), "{r}");
}

#[test]
fn add_never_re_pins_a_saved_box() {
    // Add with the address of a saved box, written another way, and another certificate:
    // refused. The certificate and the token stay. The same certificate keeps the token.
    let d = dir("addrepin");
    let mut e = engine(&d);
    let (fp1, fp2) = ("1a".repeat(32), "2b".repeat(32));
    e.trust("a.lan", "A", &fp1);
    let b = e.saved("a.lan").unwrap();
    e.signed_in(b, "tok-a".into());
    let r = e.trust("https://a.lan/", "Other", &fp2);
    assert!(r.contains("another certificate") && r.contains("Remove the box first"), "{r}");
    let b = e.saved("a.lan").unwrap();
    assert_eq!((b.fp.as_str(), b.token.as_deref(), b.name.as_str()), (fp1.as_str(), Some("tok-a"), "A"));
    assert_eq!(e.trust("A.LAN:443", "A2", &fp1.to_uppercase()), "");
    let b = e.saved("a.lan").unwrap();
    assert_eq!((b.fp.as_str(), b.token.as_deref(), b.name.as_str()), (fp1.as_str(), Some("tok-a"), "A2"));
    assert_eq!(boxes(&e).len(), 1);
    assert_eq!(engine(&d).saved("a.lan").unwrap().fp, fp1, "kept in the file");
}

#[test]
fn a_paired_box_keeps_the_name_it_had() {
    let d = dir("paired");
    let mut e = engine(&d);
    e.trust("192.0.2.14", "My name", &"06".repeat(32));
    let l = pairing::parse(&format!("tapkvm://pair?host=192.0.2.14&code=123456&fp={}", "06".repeat(32))).unwrap();
    let done = pairing::Paired { name: "box-name".into(), token: "t".into(), role: "admin".into(), tunnel: Some("kvm.example.com".into()) };
    let r: Value = serde_json::from_str(&e.paired(&l, done, 0).unwrap()).unwrap();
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

// ------------------------------------------------------------ against a stand-in box

use crate::fake_server::{Reply, Server, frame, greet, recv, send};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tapkvm_proto::{MediaKind, flags};

fn h264_keyframe(w: usize, h: usize) -> Vec<u8> {
    use openh264::formats::{RgbaSliceU8, YUVBuffer};
    let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, 90, 200, 255]).collect();
    let yuv = YUVBuffer::from_rgb_source(RgbaSliceU8::new(&rgba, (w, h)));
    openh264::encoder::Encoder::new().unwrap().encode(&yuv).unwrap().to_vec()
}

fn stream_json(e: &mut Engine) -> Value {
    serde_json::from_str(&e.stream()).unwrap()
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(15);
    while !ok() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A box that answers first contact and sign-in, streams one picture, gives
/// control when asked, and reports every input it gets.
fn stand_in_box(input: mpsc::Sender<Control>) -> Server {
    let key = h264_keyframe(64, 48);
    Server::start(move |r| {
        if r.is("GET", "/api/info") {
            return Reply::json(200, json!({"name": "Rack", "protocol": 1, "fingerprint": "reported-fp"}));
        }
        if r.is("POST", "/api/login") {
            return Reply::json(200, json!({"token": "engine-token"}));
        }
        if r.is("POST", "/api/pair") {
            let good = r.json()["code"] == "123456";
            return if good { Reply::json(200, json!({"token": "engine-token", "role": "viewer"})) } else { Reply::json(401, json!({})) };
        }
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, json!({}));
        }
        let (input, key) = (input.clone(), key.clone());
        Reply::ws(move |ws| {
            assert_eq!(greet(ws, "1.1.1"), "engine-token", "the stream uses the token from sign-in");
            let video =
                tapkvm_proto::VideoConfig { codec: "avc1.42c01e".into(), width: 64, height: 48, fps: 30, bitrate_kbps: 500, level: 0 };
            send(ws, &Control::Config { video: Some(video), audio: None });
            let state =
                |you| Control::KvmState { available: true, note: None, controller: None, you, mode: "absolute".into(), macros: vec![] };
            send(ws, &state(false));
            frame(ws, MediaKind::Video, flags::KEYFRAME, 1, 0, &key);
            while let Some(c) = recv(ws) {
                if c == Control::KvmTake {
                    send(ws, &state(true));
                }
                if matches!(
                    c,
                    Control::KvmTake
                        | Control::KvmRelease
                        | Control::KvmPointer { .. }
                        | Control::KvmKey { .. }
                        | Control::KvmText { .. }
                        | Control::KvmMove { .. }
                        | Control::KvmMacro { .. }
                        | Control::KvmRehome
                        | Control::KvmKeysUp
                        | Control::Power { .. }
                        | Control::Tune { .. }
                        | Control::RequestKeyframe
                ) {
                    let _ = input.send(c);
                }
            }
        })
    })
}

/// The settings and the hardware of the phone are in the diagnostics (D215).
#[test]
fn diagnostics_name_the_video_decoder() {
    use crate::decoder::Choice;
    let d = dir("decoder");
    let e = engine(&d);
    let has = |line: &str| assert!(e.diagnostics().lines().any(|l| l == line), "{line}: {}", e.diagnostics());
    has("video decoding: automatic");
    has("video hardware: none for H.264");
    e.decoding.set_caps(crate::decoder::tests::CAPS);
    for (choice, line) in [(Choice::Software, "video decoding: software"), (Choice::Hardware, "video decoding: hardware")] {
        e.decoding.choose(choice);
        has(line);
    }
    has("video hardware: c2.maker.avc.decoder, up to 640×480 at 60 fps, low latency");
}

/// The path the screens take: first contact shows the certificate, trust saves
/// it, sign-in keeps the token, the stream plays, and the person's input
/// reaches the box. Closing gives control back.
#[test]
fn the_engine_takes_a_box_from_first_contact_to_input() {
    let (tx, input) = mpsc::channel();
    let s = stand_in_box(tx);
    let d = dir("stream");
    let mut e = engine(&d);

    let c: Value = serde_json::from_str(&Engine::contact(&s.addr)).unwrap();
    assert_eq!(c["name"], "Rack");
    assert_eq!(c["protocol"], 1);
    assert_eq!(c["fingerprint"].as_str(), Some(s.fingerprint.as_str()), "the certificate seen, not the one the box reports");
    assert_eq!(c["reported"], "reported-fp");

    // A password made at run time: a test value, not a secret in the code.
    let pw = format!("test-{}", std::process::id());
    assert_eq!(e.open(&s.addr), NOT_LISTED);
    assert_eq!(e.sign_in(&s.addr, "ann", &pw, ""), NOT_LISTED);
    e.trust(&s.addr, "Rack", c["fingerprint"].as_str().unwrap());
    assert_eq!(e.open(&s.addr), "Sign in to this box first.");
    assert_eq!(e.sign_in(&s.addr, "ann", &pw, ""), "");
    assert_eq!(boxes(&e)[0]["signedIn"], true);

    assert_eq!(stream_json(&mut e)["ended"], "Not connected", "no stream before open");
    assert_eq!(e.open(&s.addr), "");
    wait_for("the picture", || stream_json(&mut e)["width"] == 64);
    let st = stream_json(&mut e);
    assert_eq!((st["height"].as_u64(), st["keyboard"].as_bool(), st["control"].as_bool()), (Some(48), Some(true), Some(false)));
    assert!(st["ended"].is_null(), "{st}");
    assert!(st["details"].as_str().unwrap().contains("video frames"), "{st}");
    assert!(st["details"].as_str().unwrap().contains("\ndecoder OpenH264 (software): "), "{st}");
    assert_eq!((st["decoder"].as_str(), st["hardware"].as_bool()), (Some("OpenH264 (software)"), Some(false)));
    // The app looks at the colours in each way of the hardware.
    let name = |n: &str| e.live.as_ref().unwrap().1.stats.lock().unwrap().decoder = n.into();
    name("c2.mojo (hardware), as images, rows of 64 bytes");
    let hardware = stream_json(&mut e)["hardware"].clone();
    e.live.as_ref().unwrap().1.stats.lock().unwrap().decoder = "OpenH264 (software)".into();
    assert_eq!(hardware, true);
    assert_eq!(st["surface"], 0, "no new surface is necessary");

    assert!(st["say"].is_null(), "{st}");
    e.live.as_ref().unwrap().1.stats.lock().unwrap().fell_back = true;
    assert_eq!(stream_json(&mut e)["say"], FELL_BACK);
    assert!(stream_json(&mut e)["say"].is_null(), "said once");

    e.control(true);
    wait_for("control", || stream_json(&mut e)["control"] == true);
    e.pointer(2.0, -1.0, 1, 0);
    e.key("Enter", &[]);
    e.typed("c", &["ControlLeft".into()]);
    e.text("hi");
    e.text("");
    e.send_special(0);
    e.keyframe();
    e.close();
    assert_eq!(stream_json(&mut e)["ended"], "Not connected");

    let mut got = Vec::new();
    while let Ok(c) = input.recv_timeout(Duration::from_secs(15)) {
        got.push(c);
        if got.last() == Some(&Control::KvmRelease) {
            break;
        }
    }
    let keys = |codes: &[&str]| -> Vec<Control> {
        let mut v: Vec<Control> = codes.iter().map(|c| Control::KvmKey { code: c.to_string(), down: true }).collect();
        v.extend(codes.iter().rev().map(|c| Control::KvmKey { code: c.to_string(), down: false }));
        v
    };
    let mut want = vec![Control::KvmTake, Control::KvmPointer { x: 1.0, y: 0.0, buttons: 1, wheel: 0 }];
    want.extend(keys(&["Enter"]));
    want.extend(keys(&["ControlLeft", "KeyC"]));
    want.push(Control::KvmText { text: "hi".into() });
    want.extend(keys::special(0));
    want.extend([Control::RequestKeyframe, Control::KvmRelease]);
    let tail = &got[got.len().saturating_sub(want.len())..];
    assert_eq!(tail, &want[..], "the input, in order, clamped to the picture; empty text sends nothing");
}

/// The functions that the desktop client has too (D229): each sends its message, and nothing else does.
#[test]
fn the_functions_of_the_desktop_client_reach_the_box() {
    let (tx, input) = mpsc::channel();
    let s = stand_in_box(tx);
    let mut e = engine(&dir("same-functions"));
    let pw = format!("test-{}", std::process::id());
    assert_eq!(e.details(), "[]", "no stream");
    e.trust(&s.addr, "Rack", &s.fingerprint);
    assert_eq!(e.sign_in(&s.addr, "ann", &pw, ""), "");
    assert_eq!(e.open(&s.addr), "");
    wait_for("the picture", || stream_json(&mut e)["width"] == 64);
    e.moved(12, -70000, 1, 0);
    e.play_macro("Open menu");
    e.rehome();
    e.power("wake");
    e.power("press");
    e.power("force-off");
    e.tune("relative", "");
    e.tune("", "auto");
    let next = || input.recv_timeout(Duration::from_secs(15)).expect("a message at the box");
    let tune = |m: Option<&str>, q: Option<&str>| Control::Tune { mouse_mode: m.map(Into::into), quality: q.map(Into::into) };
    for want in [
        Control::KvmMove { dx: 12, dy: -2000, buttons: 1, wheel: 0 },
        Control::KvmMacro { name: "Open menu".into() },
        Control::KvmRehome,
        Control::Power { action: "wake".into() },
        Control::Power { action: "press".into() },
        tune(Some("relative"), None),
        tune(None, Some("auto")),
    ] {
        assert_eq!(next(), want, "the forced power-off is only on the admin page");
    }
    let rows: Vec<(String, String)> = serde_json::from_str(&e.details()).unwrap();
    let value = |k: &str| rows.iter().find(|r| r.0 == k).map(|r| r.1.as_str());
    assert_eq!((value("Server"), value("Server version")), (Some("Rack"), Some("1.1.1")));
    assert_eq!(value("Certificate"), Some(s.fingerprint.as_str()));
    assert_eq!((value("Remote control"), value("Mouse type")), (Some("free"), Some("absolute mouse")));
    assert!(!e.details().contains("engine-token"), "no token on the screen");
}

/// A box nobody answers: first contact gives the reason, not a hang.
#[test]
fn first_contact_with_no_box_gives_the_reason() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let c: Value = serde_json::from_str(&Engine::contact(&format!("127.0.0.1:{port}"))).unwrap();
    assert!(c["error"].as_str().is_some_and(|e| !e.is_empty()), "{c}");
}

/// An address on the internet gets no first contact: another computer, such as a proxy,
/// can answer there with its own certificate (D176). Refused before anything is sent.
#[test]
fn a_public_address_gets_no_first_contact() {
    let c: Value = serde_json::from_str(&Engine::contact("[2001:db8::1]:443")).unwrap();
    let e = c["error"].as_str().unwrap_or_default();
    assert!(e.contains("pairing code") && e.contains("internet"), "{c}");
}

/// The source sleeps or its cable is out: the state says so in place of "Connected".
/// A short gap does not, and a lost connection keeps its own text.
#[test]
fn no_signal_shows_as_the_state() {
    use tapkvm_proto::{AudioState, InputState};
    let mut e = engine(&dir("nosignal"));
    let stats = std::sync::Arc::new(std::sync::Mutex::new(live::Stats::default()));
    let (send, _recv) = tokio::sync::mpsc::unbounded_channel();
    e.live = Some(("192.0.2.20".into(), live::Live { frame: Default::default(), stats: stats.clone(), send }));
    let mut says = |state: &str, input| {
        let status = Control::Status { input, audio: AudioState::Active, viewers: 1, level: 0, auto_quality: true, hint: None };
        let mut st = stats.lock().unwrap();
        live::Session::new("t".into()).text(&mut st, &status.to_json()).unwrap();
        st.state = state.into();
        drop(st);
        stream_json(&mut e)["state"].as_str().unwrap().to_string()
    };
    assert_eq!(says("Connected", InputState::Lost), "No HDMI signal");
    for i in [InputState::Locked, InputState::Unstable, InputState::Starting] {
        assert_eq!(says("Connected", i), "Connected", "{i:?}");
    }
    assert_eq!(says("Connection lost (x): trying again in 1 s", InputState::Lost), "Connection lost (x): trying again in 1 s");
}

/// D192: a box found at a new address is saved there with its name, token and tunnel. A screen
/// that still names the old address reaches it. A box added later at the old address is its own.
#[test]
fn a_box_found_at_a_new_address_is_saved_there() {
    let s = Server::start(|_| Reply::json(200, json!({})));
    let old = crate::fake_server::left_address();
    let d = dir("moved");
    let mut e = engine(&d);
    e.trust(&old, "Rack", &s.fingerprint);
    let b = Saved { tunnel: Some("kvm.example.com".into()), also: vec![s.addr.clone()], ..e.saved(&old).unwrap() };
    e.signed_in(b.clone(), "tok".into());
    e.keep(Saved { token: Some("tok".into()), ..b.clone() });
    let target = Target { addr: old.clone(), fp: b.fp.clone(), tunnel: None, also: b.elsewhere() };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    assert_eq!(rt.block_on(crate::status::check(&target)), Status::Online);
    let list = e.boxes();
    assert!(list.contains(&s.addr) && !list.contains(&old), "{list}");
    let now = e.saved(&s.addr).unwrap();
    assert_eq!((now.name.as_str(), now.token.as_deref(), now.tunnel.as_deref()), ("Rack", Some("tok"), Some("kvm.example.com")));
    assert_eq!(engine(&d).saved(&s.addr), Some(now.clone()), "kept between runs");
    assert_eq!(e.saved(&old), Some(now), "a screen opened before the change");
    // The router gave the old address to another box: it can be added, and is not mixed up.
    assert_eq!(e.trust(&old, "Other", &"cd".repeat(32)), "");
    assert_eq!(e.saved(&old).unwrap().name, "Other");
    e.remove(&old);
    assert_eq!(e.saved(&s.addr).unwrap().name, "Rack", "only the other box is removed");
}

/// D198: the viewer gets the countdown in words, and *Postpone* reaches the box once.
#[test]
fn a_restart_of_the_box_shows_and_can_be_postponed() {
    let mut e = engine(&dir("restart"));
    let stats = std::sync::Arc::new(std::sync::Mutex::new(live::Stats { state: "Connected".into(), ..Default::default() }));
    let (send, mut out) = tokio::sync::mpsc::unbounded_channel();
    e.postpone_restart(); // no stream: nothing happens
    e.live = Some(("192.0.2.20".into(), live::Live { frame: Default::default(), stats: stats.clone(), send }));
    let tell = |seconds, can_postpone| {
        let c = Control::RestartNotice { seconds, reason: "System updates are installed.".into(), can_postpone };
        live::Session::new("t".into()).text(&mut stats.lock().unwrap(), &c.to_json()).unwrap();
    };
    assert!(stream_json(&mut e)["restart"].is_null());
    tell(Some(300), true);
    let want = json!({ "text": "The box restarts in 5:00.", "reason": "System updates are installed.", "postpone": "offer" });
    assert_eq!(stream_json(&mut e)["restart"], want);
    e.postpone_restart();
    e.postpone_restart();
    assert_eq!(out.try_recv().ok(), Some(Control::PostponeRestart.to_json()));
    assert!(out.try_recv().is_err(), "asked once");
    assert_eq!(stream_json(&mut e)["restart"]["postpone"], "asked");
    tell(None, false);
    let s = stream_json(&mut e);
    assert_eq!((&s["restart"], &s["say"]), (&Value::Null, &json!("The box does not restart now.")));
    assert!(stream_json(&mut e)["say"].is_null(), "said once");
    tell(Some(300), false);
    assert_eq!(stream_json(&mut e)["restart"]["postpone"], "no");
    e.postpone_restart();
    assert!(out.try_recv().is_err(), "not without the right");
}

/// D227: the person records the open stream, from the full picture that the app asks for, and
/// the file is complete after the stop. Leaving the box ends a recording and keeps it.
#[test]
fn the_open_stream_is_recorded() {
    use crate::fake_server::{frame, greet, recv, send};
    use tapkvm_proto::{MediaKind, flags, samples::COLOURS};
    let s = Server::start(|r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, json!({}));
        }
        Reply::ws(|ws| {
            greet(ws, "1.7.0");
            let mut pts = 0;
            while let Some(c) = recv(ws) {
                if c == Control::RequestKeyframe {
                    frame(ws, MediaKind::Video, flags::KEYFRAME, 1, pts, COLOURS[4].data);
                    frame(ws, MediaKind::Audio, 0, 1, pts + 5_000, &[0xfc, 0xff, 0xfe]);
                    send(ws, &Control::Ping { t: 1 });
                    pts += 100_000;
                }
            }
        })
    });
    let d = dir("record");
    let mut e = engine(&d);
    assert_eq!(e.record("tapkvm-1"), "Open a box to record it.");
    let done = |e: &mut Engine| serde_json::from_str::<Value>(&e.stop_recording()).unwrap();
    assert_eq!(done(&mut e), json!({ "files": [], "sound": null, "error": null }));
    e.trust(&s.addr, "Rack", &s.fingerprint);
    let b = e.saved(&s.addr).unwrap();
    assert_eq!(e.signed_in(b, "tok".into()), "");
    assert_eq!(e.open(&s.addr), "");
    wait_for("the stream", || stream_json(&mut e)["state"] == "Connected");
    assert!(stream_json(&mut e)["recording"].is_null());

    assert_eq!(e.record("tapkvm-1"), "");
    assert_eq!(e.record("tapkvm-2"), "", "one at a time");
    assert_eq!(stream_json(&mut e)["recording"], 0);
    let sounds = |e: &Engine| e.live.as_ref().unwrap().1.stats.lock().unwrap().audio_packets;
    wait_for("the sound", || sounds(&e) == 1);
    let first = d.join("recordings/done/tapkvm-1.mkv");
    // The network thread counts a packet after it is in the recording.
    assert_eq!(done(&mut e), json!({ "files": [first], "sound": true, "error": null }));
    assert!(std::fs::read(&first).unwrap().windows(6).any(|w| w == b"A_OPUS"));
    std::fs::remove_file(&first).unwrap(); // the screens copied it

    assert_eq!(e.record("tapkvm-3"), "");
    wait_for("the sound", || sounds(&e) == 2);
    e.close();
    assert_eq!(done(&mut e), json!({ "files": [d.join("recordings/done/tapkvm-3.mkv")], "sound": true, "error": null }));
    assert_eq!(done(&mut e)["sound"], Value::Null, "told once");
    let _ = std::fs::remove_dir_all(&d);
}

/// The typed pairing code signs in to a box that the person added: only over the certificate
/// that the person accepted, and the box keeps its place and name on the list.
#[test]
fn a_typed_pairing_code_signs_in() {
    let (tx, _input) = mpsc::channel();
    let s = stand_in_box(tx);
    let mut e = engine(&dir("typedcode"));
    e.trust(&s.addr, "Mine", &s.fingerprint);
    let e = Mutex::new(e);
    let code = |c: &str| crate::calls::pair_code(&e, &s.addr, c);
    for c in ["", "12345", "1234567", "12a456"] {
        assert_eq!(code(c), "The pairing code must be 6 digits.");
    }
    assert!(!s.log().iter().any(|l| l == "POST /api/pair"), "no request for a code that cannot be right");
    assert!(code("654321").contains("wrong, used or expired"));
    assert_eq!(boxes(&e.lock().unwrap())[0]["signedIn"], false);
    assert_eq!(code(" 123456 "), "");
    let list = boxes(&e.lock().unwrap());
    assert_eq!((list.len(), list[0]["name"].as_str(), list[0]["signedIn"].as_bool()), (1, Some("Mine"), Some(true)));
    assert_eq!(crate::calls::pair_code(&e, "192.0.2.77", "123456"), NOT_LISTED);
    // Another computer at the address of the box: it does not get the code.
    let other = pairing::tests_box();
    e.lock().unwrap().trust(&other.addr, "Other", &"ef".repeat(32));
    assert!(crate::calls::pair_code(&e, &other.addr, "123456").contains("certificate"));
    assert!(other.log().is_empty(), "{:?}", other.log());
}

/// A real keyboard holds its keys: each press and each release goes out by itself.
#[test]
fn the_keys_of_a_real_keyboard_stay_down_until_they_go_up() {
    let (tx, input) = mpsc::channel();
    let s = stand_in_box(tx);
    let mut e = engine(&dir("hold"));
    e.trust(&s.addr, "Rack", &s.fingerprint);
    let pw = format!("test-{}", std::process::id());
    assert_eq!(e.sign_in(&s.addr, "ann", &pw, ""), "");
    assert_eq!(e.open(&s.addr), "");
    wait_for("the picture", || stream_json(&mut e)["width"] == 64);
    e.hold("ShiftLeft", true);
    e.hold("KeyA", true);
    e.hold("KeyA", false);
    e.keys_up();
    let want = [("ShiftLeft", true), ("KeyA", true), ("KeyA", false)].map(|(c, down)| Control::KvmKey { code: c.into(), down });
    let mut got = Vec::new();
    while got.last() != Some(&Control::KvmKeysUp) {
        got.push(input.recv_timeout(Duration::from_secs(15)).unwrap());
    }
    got.retain(|c| *c != Control::RequestKeyframe);
    assert_eq!(got[..3], want);
}

/// The default box is remembered by this: the address of a box can change (D192), its certificate stays.
#[test]
fn a_box_has_an_id_that_stays_when_its_address_changes() {
    let mut e = engine(&dir("boxid"));
    e.trust("192.0.2.8", "Office", &"CD".repeat(32));
    assert_eq!(boxes(&e)[0]["id"], "cd".repeat(32));
}
