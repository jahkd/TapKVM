//! The stream without a network (docs/PROTOCOL.md §3): addresses, answers,
//! what reaches the decoder, and the numbers on the statistics overlay.

use super::*;
use std::time::{Duration, Instant};
use tapkvm_proto::{Control, FrameHeader, MediaKind, flags};

fn frame(kind: MediaKind, fl: u8, generation: u16) -> Vec<u8> {
    FrameHeader { kind, flags: fl, generation, pts_us: 0 }.encode(&[0, 0, 0, 1, 0x65])
}

fn video(key: bool, generation: u16) -> Vec<u8> {
    frame(MediaKind::Video, if key { flags::KEYFRAME } else { 0 }, generation)
}

fn parse(reply: Option<String>) -> Control {
    let r = reply.expect("an answer");
    serde_json::from_str(&r).unwrap_or_else(|e| panic!("{r} is not a protocol message: {e}"))
}

/// The next message of the phone, but not the one that says "no diagnostics" in each stream (D263).
/// `device_details_go_to_the_box_only_with_consent` looks at that one.
fn heard(ws: &mut crate::fake_server::Ws) -> Option<Control> {
    loop {
        match crate::fake_server::recv(ws) {
            Some(Control::ClientInfo { app, .. }) if app.is_empty() => {}
            other => return other,
        }
    }
}

/// An address is read as the desktop client reads it (`tapkvm_proto::normalize_address`):
/// a pasted `https://` link, a port, an IPv6 address with or without brackets.
#[test]
fn addresses_are_read_as_on_the_desktop() {
    for (typed, want) in [
        ("tapkvm.lan", "tapkvm.lan:443"),
        ("10.0.0.5", "10.0.0.5:443"),
        ("box.lan:8443", "box.lan:8443"),
        ("https://box.lan/", "box.lan:443"),
        ("https://box.lan:8443", "box.lan:8443"),
        ("  box.lan  ", "box.lan:443"),
        ("[::1]", "[::1]:443"),
        ("[::1]:8443", "[::1]:8443"),
        ("fe80::1", "[fe80::1]:443"),
    ] {
        assert_eq!(host_port(typed), want, "{typed:?}");
        assert_eq!(host_port(typed), tapkvm_proto::normalize_address(typed), "{typed:?}: as the desktop");
    }
}

/// hello is answered with the token, ping with the same pong; every answer is
/// a message the box's own parser accepts.
#[test]
fn the_box_is_answered_as_the_protocol_says() {
    let mut s = Session::new("tok-1".into());
    let mut st = Stats::default();
    let hello = Control::Hello { protocol: tapkvm_proto::PROTOCOL_VERSION, server_name: "rack".into(), server_version: "1.0.17".into() };
    assert_eq!(parse(s.text(&mut st, &hello.to_json()).unwrap()), Control::Auth { token: "tok-1".into() });
    assert_eq!(st.server, "rack 1.0.17");
    assert_eq!(parse(s.text(&mut st, &Control::Ping { t: 42 }.to_json()).unwrap()), Control::Pong { t: 42 });
    // Unknown messages are ignored (a newer box), and so is text that is no message.
    for t in [r#"{"type":"something_new","x":1}"#, "not json", "", "{}", r#"{"type":5}"#] {
        assert_eq!(s.text(&mut st, t), Ok(None), "{t:?}");
    }
}

/// auth_error and kicked end the stream with the box's reason; nothing is answered.
#[test]
fn a_refusal_ends_the_stream_with_the_reason() {
    let mut st = Stats::default();
    let e = Session::new("t".into()).text(&mut st, &Control::AuthError { reason: "token revoked".into() }.to_json()).unwrap_err();
    assert!(e.contains("token revoked"), "{e}");
    let e = Session::new("t".into()).text(&mut st, &Control::Kicked { reason: "server full".into() }.to_json()).unwrap_err();
    assert!(e.contains("server full"), "{e}");
}

/// The statistics overlay and the control buttons follow what the box says.
#[test]
fn stats_and_control_follow_the_box() {
    let mut s = Session::new("t".into());
    let mut st = Stats::default();
    let ok = Control::AuthOk { user: "ann".into(), role: "viewer".into(), device_id: Some(3) };
    s.text(&mut st, &ok.to_json()).unwrap();
    assert_eq!((st.role.as_str(), st.state.as_str()), ("viewer", "Connected"));
    let cfg = Control::Config {
        video: Some(tapkvm_proto::VideoConfig { codec: "avc1".into(), width: 1280, height: 1024, fps: 30, bitrate_kbps: 2500, level: 0 }),
        audio: None,
    };
    s.text(&mut st, &cfg.to_json()).unwrap();
    assert_eq!(st.video, "avc1 1280×1024 30 fps 2500 kbit/s");
    let status = Control::Status {
        input: tapkvm_proto::InputState::Locked,
        audio: tapkvm_proto::AudioState::Active,
        viewers: 1,
        level: 0,
        auto_quality: true,
        hint: None,
    };
    s.text(&mut st, &status.to_json()).unwrap();
    assert_eq!(st.input, "locked");
    let kvm = |available, you| Control::KvmState {
        available,
        note: (!available).then(|| "Remote control is off".to_string()),
        controller: None,
        you,
        mode: "absolute".into(),
        macros: vec![],
    };
    s.text(&mut st, &kvm(true, true).to_json()).unwrap();
    assert!(st.kvm_available && st.you, "control taken: {st:?}");
    s.text(&mut st, &kvm(false, false).to_json()).unwrap();
    assert!(!st.kvm_available && !st.you, "control off on the box: {st:?}");
    assert_eq!(st.kvm_note.as_deref(), Some("Remote control is off"));
}

/// What the box says about control, quality and macros, and its answers (D125, D75, D73).
#[test]
fn the_box_says_what_this_account_may_change() {
    let mut s = Session::new("t".into());
    let mut st = Stats::default();
    let mut say = |st: &mut Stats, c: Control| s.text(st, &c.to_json()).unwrap();
    let level = tapkvm_proto::QualityLevel { width: 1280, height: 720, fps: 60, bitrate_kbps: 2500 };
    let options = Control::TuneOptions {
        quality: true,
        mouse: false,
        quality_auto: true,
        level: 0,
        levels: vec![level.clone()],
        mouse_mode: "relative".into(),
    };
    say(&mut st, options);
    let t = st.tune.clone().unwrap();
    assert!(t.may_quality && !t.may_mouse && t.auto);
    assert_eq!(t.levels[0].words(), "1280×720 at 60 fps, 2.5 Mbit/s");
    let state = Control::KvmState {
        available: true,
        note: None,
        controller: Some("ann".into()),
        you: false,
        mode: "relative".into(),
        macros: vec!["Open menu".into()],
    };
    say(&mut st, state);
    assert_eq!((st.controller.as_deref(), st.mouse.as_str(), st.macros.len()), (Some("ann"), "relative", 1));
    say(&mut st, Control::PowerResult { ok: false, message: "not wired".into() });
    say(&mut st, Control::TuneResult { ok: true, message: "Quality changed".into() });
    say(&mut st, Control::KvmTyped { typed: 3, skipped: "ö".into(), error: None });
    say(&mut st, Control::KvmTyped { typed: 0, skipped: String::new(), error: Some("take control first".into()) });
    let words: Vec<_> = st.answers.iter().map(String::as_str).collect();
    assert_eq!(
        words,
        [
            "Power: not wired",
            "Quality changed",
            "Typed 3 characters. The source's keyboard layout has no key for: ö",
            "Not typed: take control first"
        ]
    );
    for _ in 0..50 {
        say(&mut st, Control::PowerResult { ok: true, message: "pressed".into() });
    }
    assert_eq!(st.answers.len(), 4, "a box that sends many does not fill the memory");
    say(&mut st, Control::Hello { protocol: 1, server_name: "r".into(), server_version: "1.7.0".into() });
    assert!(st.tune.is_none() && st.macros.is_empty(), "the next connection says its own");
}

/// A new generation (the pipeline restarted) or a discontinuity starts the decoder again.
#[test]
fn a_new_generation_or_a_discontinuity_restarts_the_decoder() {
    let mut s = Session::new("t".into());
    let mut st = Stats::default();
    let p = s.binary(&mut st, &video(true, 1)).unwrap();
    assert!(p.key && !p.reset && p.data == [0, 0, 0, 1, 0x65]);
    assert!(!s.binary(&mut st, &video(false, 1)).unwrap().reset);
    assert!(s.binary(&mut st, &video(true, 2)).unwrap().reset, "new generation");
    assert!(s.binary(&mut st, &frame(MediaKind::Video, flags::KEYFRAME | flags::DISCONTINUITY, 2)).unwrap().reset);
    assert!(s.binary(&mut st, &frame(MediaKind::Audio, 0, 2)).is_none(), "sound is not video");
    assert_eq!((st.frames_in, st.audio_packets), (4, 1));
    // Not a frame: ignored, nothing counted, no panic.
    for b in [&b""[..], &b"short"[..], &[0u8; 64][..]] {
        assert!(s.binary(&mut st, b).is_none());
    }
    assert_eq!(st.frames_in, 4);
}

/// A packet the decoder could not take leaves a hole: every packet after it
/// refers to the lost one, so only the next keyframe may go to the decoder.
#[test]
fn after_a_lost_packet_only_a_keyframe_goes_to_the_decoder() {
    let mut s = Session::new("t".into());
    let mut st = Stats::default();
    assert!(s.binary(&mut st, &video(true, 1)).is_some());
    assert!(s.binary(&mut st, &video(false, 1)).is_some());
    s.lost();
    for _ in 0..3 {
        assert!(s.binary(&mut st, &video(false, 1)).is_none(), "a picture that refers to the lost one");
    }
    assert!(s.binary(&mut st, &video(true, 1)).is_some(), "the next keyframe");
    assert!(s.binary(&mut st, &video(false, 1)).is_some(), "and the pictures after it");
    assert_eq!(st.frames_in, 7, "every packet still counts as received");
}

/// While it waits for a keyframe the app asks the box for one, at most once a
/// second (the box may send its next one only every few seconds).
#[test]
fn a_lost_packet_asks_the_box_for_a_keyframe_at_most_once_a_second() {
    let mut s = Session::new("t".into());
    let mut st = Stats::default();
    let t0 = Instant::now();
    assert_eq!(s.keyframe_request(t0), None, "nothing lost, nothing to ask");
    s.binary(&mut st, &video(true, 1));
    s.lost();
    assert_eq!(parse(s.keyframe_request(t0)), Control::RequestKeyframe);
    assert_eq!(s.keyframe_request(t0 + Duration::from_millis(500)), None, "asked half a second ago");
    assert_eq!(parse(s.keyframe_request(t0 + Duration::from_millis(1100))), Control::RequestKeyframe, "still waiting");
    s.binary(&mut st, &video(true, 1));
    assert_eq!(s.keyframe_request(t0 + Duration::from_secs(5)), None, "the keyframe came");
}

/// The overlay's frame rate falls to zero when pictures stop, instead of
/// showing the last rate for ever.
#[test]
fn the_frame_rate_falls_to_zero_when_pictures_stop() {
    let t0 = Instant::now();
    let st = Stats { fps: 30.0, last_frame: Some(t0), ..Default::default() };
    assert_eq!(st.fps_now(t0 + Duration::from_millis(500)), 30.0);
    assert_eq!(st.fps_now(t0 + Duration::from_secs(3)), 0.0, "no picture for 3 s");
    assert_eq!(Stats::default().fps_now(t0), 0.0, "none yet");
}

/// Whatever the box or the network sends, the stream code answers or ignores it; it never panics.
#[test]
fn any_bytes_are_answered_or_ignored() {
    let mut s = Session::new("t".into());
    let mut st = Stats::default();
    let mut x = 0x2545_f491_4f6c_dd1du64;
    for n in 0..2000usize {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let mut b: Vec<u8> = (0..(n % 64)).map(|i| (x >> (i % 8 * 8)) as u8).collect();
        if n % 3 == 0 {
            b = frame(MediaKind::Video, (x & 7) as u8, (x >> 8) as u16);
            b.truncate(n % (b.len() + 1));
        }
        let _ = s.binary(&mut st, &b);
        let _ = s.text(&mut st, &String::from_utf8_lossy(&b));
    }
}

// ------------------------------------------------------------ against a stand-in box

use crate::fake_server::{Reply, Server};

/// A picture encoded with OpenH264, as the box would send it (as the desktop's tests do).
fn h264_keyframe(w: usize, h: usize) -> Vec<u8> {
    use openh264::formats::{RgbaSliceU8, YUVBuffer};
    let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, 90, 200, 255]).collect();
    let yuv = YUVBuffer::from_rgb_source(RgbaSliceU8::new(&rgba, (w, h)));
    openh264::encoder::Encoder::new().unwrap().encode(&yuv).unwrap().to_vec()
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(15);
    while !ok() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn login_box() -> Server {
    Server::start(|r| {
        if !r.is("POST", "/api/login") {
            return Reply::json(404, serde_json::json!({}));
        }
        match r.json()["username"].as_str().unwrap_or("") {
            "ann" => Reply::json(200, serde_json::json!({"token": "dev-token", "user": "ann", "role": "viewer"})),
            "otp" if r.json()["totp"] == "123456" => Reply::json(200, serde_json::json!({"token": "otp-token"})),
            "otp" => Reply::json(401, serde_json::json!({"error": "authenticator code required", "code": "totp_required"})),
            _ => Reply::json(401, serde_json::json!({"error": "wrong username or password"})),
        }
    })
}

/// A password for a stand-in box, new for each call: code scanning flags a fixed one.
fn new_password() -> String {
    use std::hash::{BuildHasher, Hasher};
    format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish())
}

/// Sign-in as an app: the device is an Android phone, the authenticator code
/// goes only when there is one, and the box's answers come back as words.
#[test]
fn sign_in_as_an_app_over_the_pinned_certificate() {
    let pw = new_password();
    let s = login_box();
    assert_eq!(sign_in(&s.addr, &s.fingerprint, "ann", &pw, "  ", "Phone 8 (1a2b)"), Ok("dev-token".into()));
    let b = s.requests()[0].json();
    assert_eq!(
        (b["username"].as_str(), b["password"].as_str(), b["device"]["platform"].as_str()),
        (Some("ann"), Some(pw.as_str()), Some("android"))
    );
    assert!(b.get("totp").is_none(), "no code typed, none sent: {b}");
    assert_eq!(b["device"]["name"], "Phone 8 (1a2b)");
    assert_eq!(sign_in(&s.addr, &s.fingerprint, "otp", &pw, " 123456 ", "Phone 8 (1a2b)"), Ok("otp-token".into()));
    let e = sign_in(&s.addr, &s.fingerprint, "otp", &pw, "", "Phone 8 (1a2b)").unwrap_err();
    assert!(e.contains("authenticator code"), "{e}");
    let e = sign_in(&s.addr, &s.fingerprint, "bob", &pw, "", "Phone 8 (1a2b)").unwrap_err();
    assert!(e.contains("wrong username or password") && e.contains("401"), "{e}");
}

/// A sign-in that is not kept is ended on the box.
#[test]
fn a_sign_out_ends_the_token_on_the_box() {
    let s = Server::start(|r| Reply::json(if r.is("POST", "/api/logout") { 200 } else { 404 }, serde_json::json!({})));
    sign_out(&s.addr, &s.fingerprint, "dev-token").unwrap();
    assert_eq!(s.requests()[0].header("authorization"), Some("Bearer dev-token"));
    assert!(sign_out(&s.addr, &"ab".repeat(32), "dev-token").is_err());
    assert_eq!(s.log().len(), 1, "never to another certificate");
}

/// Away from home, the sign-in is ended through the tunnel.
#[test]
fn a_sign_out_goes_through_the_tunnel() {
    let s = Server::start(|_| Reply::json(200, serde_json::json!({})));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let url = rt.block_on(relay_to(s.addr.clone()));
    let gone = crate::fake_server::left_address();
    let (pinned, _) = tls::client_config(Some(&s.fingerprint));
    tapkvm_reach::route::register_local_tunnel(&gone, &url, pinned);
    sign_out(&gone, &s.fingerprint, "dev-token").unwrap();
    assert_eq!(s.log(), ["POST /api/logout"]);
}

/// The password never reaches a box that presents another certificate than the pinned one.
#[test]
fn the_password_goes_only_to_the_pinned_box() {
    let pw = new_password();
    let s = login_box();
    let e = sign_in(&s.addr, &"ab".repeat(32), "ann", &pw, "", "Phone 8 (1a2b)").unwrap_err();
    assert!(!e.is_empty());
    assert!(s.log().is_empty(), "nothing was sent: {:?}", s.log());
    // Nobody listening: an error, not a hang or a panic.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    assert!(sign_in(&format!("127.0.0.1:{port}"), &s.fingerprint, "ann", &pw, "", "Phone 8 (1a2b)").is_err());
}

/// The whole stream against a stand-in box: sign-in with the token, the box's
/// settings, a real H.264 picture decoded and shown, sound counted, ping
/// answered, control asked for, and the box's reason when it ends the stream.
#[test]
fn the_stream_plays_from_a_stand_in_box() {
    use crate::fake_server::{frame, greet, send, until_closed};
    let (got_tx, got) = std::sync::mpsc::channel::<Control>();
    let key = h264_keyframe(64, 48);
    let s = Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        let (got_tx, key) = (got_tx.clone(), key.clone());
        Reply::ws(move |ws| {
            let token = greet(ws, "1.0.17");
            got_tx.send(Control::Auth { token }).unwrap();
            let video =
                tapkvm_proto::VideoConfig { codec: "avc1.42c01e".into(), width: 64, height: 48, fps: 30, bitrate_kbps: 500, level: 0 };
            send(ws, &Control::Config { video: Some(video), audio: None });
            send(
                ws,
                &Control::KvmState { available: true, note: None, controller: None, you: false, mode: "absolute".into(), macros: vec![] },
            );
            send(ws, &Control::Ping { t: 7 });
            frame(ws, MediaKind::Video, flags::KEYFRAME, 1, 0, &key);
            frame(ws, MediaKind::Audio, 0, 1, 0, &[1, 2, 3]);
            for _ in 0..3 {
                if let Some(c) = heard(ws) {
                    got_tx.send(c).unwrap();
                }
            }
            send(ws, &Control::Kicked { reason: "signed out or access removed".into() });
            until_closed(ws);
        })
    });
    let drawn = Arc::new(Mutex::new(Vec::new()));
    let sink: Sink = {
        let d = drawn.clone();
        Arc::new(move |f: &Frame| d.lock().unwrap().push((f.w, f.h, f.seq)))
    };
    let lv = start(&s.addr, &s.fingerprint, None, vec![], "tok-9".into(), sink);
    let next = || got.recv_timeout(Duration::from_secs(15)).expect("a message at the box");
    assert_eq!(next(), Control::Auth { token: "tok-9".into() });
    wait_for("the picture", || lv.frame.lock().unwrap().is_some());
    assert_eq!(*drawn.lock().unwrap(), [(64, 48, 1)], "each picture goes to the screen's sink");
    {
        let f = lv.frame.lock().unwrap();
        let f = f.as_ref().unwrap();
        assert_eq!((f.w, f.h, f.rgba.len(), f.seq), (64, 48, 64 * 48 * 4, 1));
    }
    assert!(matches!(next(), Control::DecoderInfo { hardware: false, .. }), "what this phone decodes, right after auth_ok");
    assert_eq!(next(), Control::Pong { t: 7 });
    lv.control(Control::KvmTake);
    assert_eq!(next(), Control::KvmTake);
    wait_for("the box's reason", || lv.stats.lock().unwrap().state.contains("signed out"));
    let st = lv.stats.lock().unwrap().clone();
    assert_eq!((st.server.as_str(), st.role.as_str()), ("box 1.0.17", "operator"));
    assert_eq!(st.video, "avc1.42c01e 64×48 30 fps 500 kbit/s");
    // The box said control was free; the stream has ended since, and with it control.
    assert!(st.kvm.contains("available true you false"), "{st:?}");
    assert!(st.ended && !st.kvm_available && !st.you, "{st:?}");
    assert_eq!((st.frames_in, st.frames_decoded, st.audio_packets, st.decode_errors), (1, 1, 1, 0));
    assert!(st.first_frame_ms.is_some() && st.last_frame.is_some(), "{st:?}");
}

/// A box that presents another certificate than the pinned one gets no token,
/// and an address where nobody answers ends in an error on the screen.
#[test]
fn the_stream_goes_only_to_the_pinned_box() {
    let s = Server::start(|_| Reply::json(404, serde_json::json!({})));
    let lv = start(&s.addr, &"ab".repeat(32), None, vec![], "tok".into(), crate::engine::no_sink());
    wait_for("the refusal", || lv.stats.lock().unwrap().state != "Connecting…");
    assert!(s.log().is_empty(), "nothing was sent: {:?}", s.log());
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let lv = start(&format!("127.0.0.1:{port}"), &s.fingerprint, None, vec![], "tok".into(), crate::engine::no_sink());
    wait_for("the error", || lv.stats.lock().unwrap().state != "Connecting…");
}

/// A picture the decoder can't decode makes the app ask the box for a keyframe;
/// the box closing the stream is shown as such.
#[test]
fn a_broken_picture_asks_the_box_for_a_keyframe() {
    use crate::fake_server::{frame, greet, recv};
    let (got_tx, got) = std::sync::mpsc::channel::<Control>();
    let key = h264_keyframe(64, 48);
    let s = Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        let (got_tx, key) = (got_tx.clone(), key.clone());
        Reply::ws(move |ws| {
            greet(ws, "1.0.17");
            assert!(matches!(recv(ws), Some(Control::DecoderInfo { .. })));
            // Before any keyframe: skipped. Then a picture, a restart, and a broken keyframe.
            frame(ws, MediaKind::Video, 0, 1, 0, &key);
            frame(ws, MediaKind::Video, flags::KEYFRAME, 1, 1, &key);
            frame(ws, MediaKind::Video, flags::KEYFRAME | flags::DISCONTINUITY, 2, 2, &key);
            frame(ws, MediaKind::Video, flags::KEYFRAME, 2, 3, &[0, 0, 0, 1, 0x65, 0xff, 0x00, 0xff, 0x12]);
            // Give the decoder time, then the next picture carries the news to the stream.
            std::thread::sleep(Duration::from_millis(500));
            frame(ws, MediaKind::Video, 0, 2, 4, &[0, 0, 0, 1, 0x41, 0x9a]);
            if let Some(c) = heard(ws) {
                got_tx.send(c).unwrap();
            }
            let _ = ws.close(None);
            let _ = ws.flush();
        })
    });
    let lv = start(&s.addr, &s.fingerprint, None, vec![], "tok".into(), crate::engine::no_sink());
    assert_eq!(got.recv_timeout(Duration::from_secs(15)), Ok(Control::RequestKeyframe));
    wait_for("the end", || lv.stats.lock().unwrap().state.contains("closed the stream"));
    let st = lv.stats.lock().unwrap().clone();
    assert!(st.decode_errors >= 1 && st.frames_decoded == 2, "{st:?}");
}

/// The box sends all pictures since its last keyframe at once to a viewer that joins, also after a
/// lost connection and after a break in the stream. The decoder does not take them that fast. Each
/// one shows, and nobody asks the box for a keyframe.
#[test]
fn the_pictures_since_the_last_keyframe_wait_for_the_decoder() {
    use crate::fake_server::{frame, greet, recv, send, until_closed};
    const START: u64 = 100;
    const AFTER_A_BREAK: u64 = 50;
    let (got_tx, got) = std::sync::mpsc::channel::<Option<Control>>();
    let key = h264_keyframe(64, 48);
    let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let s = Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        let (got_tx, key, n) = (got_tx.clone(), key.clone(), n.clone());
        Reply::ws(move |ws| {
            greet(ws, "1.6.0");
            assert!(matches!(recv(ws), Some(Control::DecoderInfo { .. })));
            for i in 0..START + AFTER_A_BREAK {
                let again = if i == START { flags::DISCONTINUITY } else { 0 };
                frame(ws, MediaKind::Video, flags::KEYFRAME | again, 1, i, &key);
            }
            send(ws, &Control::Ping { t: 1 });
            // The answer comes after the last picture went to the queue.
            got_tx.send(heard(ws)).unwrap();
            if n.fetch_add(1, Ordering::SeqCst) > 0 {
                until_closed(ws);
            }
        })
    });
    // The screen takes no picture while the test holds this lock.
    let screen = Arc::new(Mutex::new(()));
    let still = screen.lock().unwrap();
    let sink: Sink = {
        let screen = screen.clone();
        Arc::new(move |_: &Frame| drop(screen.lock()))
    };
    let lv = start(&s.addr, &s.fingerprint, None, vec![], "tok".into(), sink);
    let next = || got.recv_timeout(Duration::from_secs(15)).expect("an answer at the box");
    let shown = |n: u64| wait_for("each picture", || lv.stats.lock().unwrap().frames_decoded == n);
    assert_eq!(next(), Some(Control::Pong { t: 1 }), "no picture of the start was lost");
    drop(still);
    shown(START + AFTER_A_BREAK);
    let still = screen.lock().unwrap();
    assert_eq!(next(), Some(Control::Pong { t: 1 }), "none after a lost connection");
    drop(still);
    shown(2 * (START + AFTER_A_BREAK));
}

/// A WebSocket relay in Cloudflare's place: each WebSocket carried to `to` as bytes.
pub(crate) async fn relay_to(to: String) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}{}", l.local_addr().unwrap(), tapkvm_reach::E2E_PATH);
    tokio::spawn(async move {
        while let Ok((tcp, _)) = l.accept().await {
            let to = to.clone();
            tokio::spawn(async move {
                let Ok(ws) = tokio_tungstenite::accept_async(tcp).await else { return };
                let Ok(mut boxc) = tokio::net::TcpStream::connect(&to).await else { return };
                let (sink, stream) = ws.split();
                let rx = stream.map(|m| match m {
                    Ok(Message::Binary(b)) => Ok(Some(b.to_vec())),
                    Ok(Message::Close(_)) | Err(_) => Err(()),
                    Ok(_) => Ok(None),
                });
                let tx = sink.with(|b: Vec<u8>| async move { Ok::<_, tokio_tungstenite::tungstenite::Error>(Message::Binary(b.into())) });
                let mut far = tapkvm_reach::pipe::pipe(rx, Box::pin(tx));
                let _ = tokio::io::copy_bidirectional(&mut far, &mut boxc).await;
            });
        }
    });
    url
}

/// The box's own address does not answer: the stream goes through its tunnel,
/// signed in over the pinned certificate inside it, and says which way (D159).
#[test]
fn the_stream_goes_through_the_tunnel_when_the_box_is_not_on_this_network() {
    use crate::fake_server::{recv, send, until_closed};
    let s = Server::start(|r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        Reply::ws(|ws| {
            send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1.0.18".into() });
            if let Some(Control::Auth { token }) = recv(ws) {
                assert_eq!(token, "tok-t");
                send(ws, &Control::AuthOk { user: "ann".into(), role: "viewer".into(), device_id: None });
            }
            until_closed(ws);
        })
    });
    let rt = tokio::runtime::Runtime::new().unwrap();
    let url = rt.block_on(relay_to(s.addr.clone()));
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let (pinned, _) = tls::client_config(Some(&s.fingerprint));
    tapkvm_reach::route::register_local_tunnel(&gone, &url, pinned);
    let lv = start(&gone, &s.fingerprint, None, vec![], "tok-t".into(), crate::engine::no_sink());
    wait_for("signed in through the tunnel", || lv.stats.lock().unwrap().state == "Connected");
    assert_eq!(lv.stats.lock().unwrap().route, tapkvm_reach::route::Way::Tunnel.label());
}

/// The tunnel leads to another box (one tunnel token on two boxes): the stream ends and says
/// so, as the desktop warns. It tried the private address for ever and showed "connect timed
/// out". The other box gets no request.
#[test]
fn a_tunnel_to_another_box_ends_the_stream_with_the_reason() {
    let other = Server::start(|_| Reply::json(200, serde_json::json!({})));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let url = rt.block_on(relay_to(other.addr.clone()));
    let gone = crate::fake_server::left_address();
    let fp = "cd".repeat(32);
    let (pinned, _) = tls::client_config(Some(&fp));
    tapkvm_reach::route::register_local_tunnel(&gone, &url, pinned);
    let lv = start(&gone, &fp, None, vec![], "tok-w".into(), crate::engine::no_sink());
    wait_for("the end", || lv.stats.lock().unwrap().ended);
    let why = lv.stats.lock().unwrap().state.clone();
    assert!(why.contains("a box with another certificate") && why.contains("Nothing was sent"), "{why}");
    assert!(other.log().is_empty(), "{:?}", other.log());
}

/// A lost connection is tried again, as on the desktop: the stand-in box drops
/// the first stream right after the sign-in and the app comes back by itself,
/// with the same token, saying what happened meanwhile. A refusal is not retried.
#[test]
fn a_lost_stream_is_tried_again() {
    use crate::fake_server::{greet, send, until_closed};
    let (got_tx, got) = std::sync::mpsc::channel::<String>();
    let n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let s = Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        let (got_tx, n) = (got_tx.clone(), n.clone());
        Reply::ws(move |ws| {
            let token = greet(ws, "1.0.17");
            got_tx.send(token).unwrap();
            if n.fetch_add(1, Ordering::SeqCst) == 0 {
                return; // dropped, as when the network goes away
            }
            send(ws, &Control::Ping { t: 1 });
            until_closed(ws);
        })
    });
    let lv = start(&s.addr, &s.fingerprint, None, vec![], "tok-r".into(), crate::engine::no_sink());
    let next = || got.recv_timeout(Duration::from_secs(15)).expect("a sign-in at the box");
    assert_eq!(next(), "tok-r");
    assert_eq!(next(), "tok-r", "a second connection, with the same token");
    let st = lv.stats.lock().unwrap().clone();
    assert!(!st.ended, "still going: {st:?}");

    let refused = Server::start(|r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        Reply::ws(|ws| {
            let _ = greet(ws, "1.0.17");
            send(ws, &Control::AuthError { reason: "token revoked".into() });
            until_closed(ws);
        })
    });
    let lv = start(&refused.addr, &refused.fingerprint, None, vec![], "old".into(), crate::engine::no_sink());
    wait_for("the refusal", || lv.stats.lock().unwrap().ended);
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(refused.log().iter().filter(|l| l.contains("/api/stream")).count(), 1, "not tried again: {:?}", refused.log());
}

/// On the box's own network the stream asks the box for its tunnel and reports
/// it, so the app can keep it for when the phone is away from home (D159).
#[test]
fn the_stream_reports_the_tunnel_it_learns_at_home() {
    use crate::fake_server::{recv, send, until_closed};
    let s = Server::start(|r| {
        if r.is("GET", "/api/info") {
            return Reply::json(200, serde_json::json!({"name": "box", "protocol": 1, "tunnel": "kvm.example.com"}));
        }
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        Reply::ws(|ws| {
            send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1.1.0".into() });
            if let Some(Control::Auth { .. }) = recv(ws) {
                send(ws, &Control::AuthOk { user: "ann".into(), role: "viewer".into(), device_id: None });
            }
            until_closed(ws);
        })
    });
    let lv = start(&s.addr, &s.fingerprint, None, vec![], "tok".into(), crate::engine::no_sink());
    wait_for("the tunnel learned", || lv.stats.lock().unwrap().tunnel_learned.is_some());
    assert_eq!(lv.stats.lock().unwrap().tunnel_learned, Some(Some("kvm.example.com".to_string())));
}

/// The router gave the box another address (D192): the stream finds it there, and reports the
/// private addresses that the box says it has.
#[test]
fn the_stream_finds_the_box_at_its_new_address() {
    use crate::fake_server::{recv, send, until_closed};
    let s = Server::start(|r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        Reply::ws(|ws| {
            send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1.3.3".into() });
            if let Some(Control::Auth { .. }) = recv(ws) {
                send(ws, &Control::AuthOk { user: "ann".into(), role: "viewer".into(), device_id: None });
                send(ws, &Control::Addresses { addresses: vec!["192.168.1.55:443".into(), "203.0.113.5:443".into()] });
            }
            until_closed(ws);
        })
    });
    let old = crate::fake_server::left_address();
    let lv = start(&old, &s.fingerprint, None, vec![s.addr.clone()], "tok".into(), crate::engine::no_sink());
    wait_for("the addresses", || lv.stats.lock().unwrap().also_learned.is_some());
    assert_eq!(lv.stats.lock().unwrap().also_learned, Some(vec!["192.168.1.55:443".to_string()]), "private ones only");
    assert_eq!(tapkvm_reach::route::moved(&old, &s.fingerprint), Some(s.addr.clone()));
}

/// The box says where else it is and is then gone from the address in use: the same stream goes
/// on at the other address (D192), without mDNS.
#[test]
fn a_running_stream_uses_the_addresses_the_box_just_said() {
    use crate::fake_server::{recv, send, until_closed};
    let hello = |ws: &mut crate::fake_server::Ws, v: &str| {
        send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: v.into() });
        if let Some(Control::Auth { .. }) = recv(ws) {
            send(ws, &Control::AuthOk { user: "ann".into(), role: "viewer".into(), device_id: None });
        }
    };
    let second = Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        Reply::ws(move |ws| {
            hello(ws, "second");
            until_closed(ws);
        })
    });
    let also = second.addr.clone();
    let first = Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::Drop;
        }
        let also = also.clone();
        Reply::ws(move |ws| {
            hello(ws, "first");
            send(ws, &Control::Addresses { addresses: vec![also] });
        })
    });
    // In front of the first one: carries one connection each for the check, the question about
    // the tunnel and the stream, then nothing more.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (at, to) = (l.local_addr().unwrap().to_string(), first.addr.clone());
    let left = Arc::new(AtomicBool::new(false));
    let gone = left.clone();
    std::thread::spawn(move || {
        for a in l.incoming().flatten() {
            if gone.load(Ordering::SeqCst) {
                continue;
            }
            let Ok(b) = std::net::TcpStream::connect(&to) else { continue };
            let (a2, b2) = (a.try_clone().unwrap(), b.try_clone().unwrap());
            for (mut from, mut into) in [(a, b), (b2, a2)] {
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut from, &mut into);
                    let _ = into.shutdown(std::net::Shutdown::Both);
                });
            }
        }
    });
    let lv = start(&at, &first.fingerprint, None, vec![], "tok".into(), crate::engine::no_sink());
    wait_for("the addresses", || lv.stats.lock().unwrap().also_learned.is_some());
    left.store(true, Ordering::SeqCst);
    wait_for("the other address", || lv.stats.lock().unwrap().server == "box second");
}

/// Only an answer of the box changes the saved tunnel: with an error in place of its
/// `/api/info`, or no answer, the tunnel stays, else remote access is lost away from home.
#[test]
fn a_failed_question_never_deletes_the_saved_tunnel() {
    use crate::fake_server::{recv, send, until_closed};
    for (status, body, learned) in
        [(500, serde_json::json!({"error": "busy"}), None), (200, serde_json::json!({"name": "box", "protocol": 1}), Some(None))]
    {
        let s = Server::start(move |r| {
            if r.is("GET", "/api/info") {
                return Reply::json(status, body.clone());
            }
            if !r.is("GET", "/api/stream") {
                return Reply::json(404, serde_json::json!({}));
            }
            Reply::ws(|ws| {
                send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1.1.0".into() });
                if let Some(Control::Auth { .. }) = recv(ws) {
                    send(ws, &Control::AuthOk { user: "ann".into(), role: "viewer".into(), device_id: None });
                }
                until_closed(ws);
            })
        });
        let lv = start(&s.addr, &s.fingerprint, Some("kvm.example.com".into()), vec![], "tok".into(), crate::engine::no_sink());
        wait_for("the sign-in", || lv.stats.lock().unwrap().state == "Connected");
        assert_eq!(lv.stats.lock().unwrap().tunnel_learned, learned, "answer {status}");
    }
}

/// What the engine writes to the log while the tests run (logcat on a phone).
pub(crate) fn logs() -> Arc<Mutex<Vec<String>>> {
    struct Capture(Arc<Mutex<Vec<String>>>);
    impl log::Log for Capture {
        fn enabled(&self, m: &log::Metadata) -> bool {
            m.level() <= log::Level::Info
        }
        fn log(&self, r: &log::Record) {
            if self.enabled(r.metadata()) {
                self.0.lock().unwrap_or_else(|e| e.into_inner()).push(r.args().to_string());
            }
        }
        fn flush(&self) {}
    }
    static LINES: std::sync::OnceLock<Arc<Mutex<Vec<String>>>> = std::sync::OnceLock::new();
    LINES
        .get_or_init(|| {
            let lines = Arc::new(Mutex::new(Vec::new()));
            if log::set_logger(Box::leak(Box::new(Capture(lines.clone())))).is_ok() {
                log::set_max_level(log::LevelFilter::Info);
            }
            lines
        })
        .clone()
}

/// The log has no account name and no password: logcat can be read by other tools on the phone.
#[test]
fn the_log_names_no_account() {
    let pw = new_password();
    let lines = logs();
    let s = Server::start(|r| {
        if r.is("POST", "/api/login") {
            return Reply::json(200, serde_json::json!({"token": "log-token", "user": "log-user-q7", "role": "viewer"}));
        }
        Reply::json(404, serde_json::json!({}))
    });
    assert_eq!(sign_in(&s.addr, &s.fingerprint, "log-user-q7", &pw, "", "Phone 8 (1a2b)"), Ok("log-token".into()));
    let lines = lines.lock().unwrap().clone();
    assert!(!lines.iter().any(|l| l.contains("log-user-q7") || l.contains(&pw)), "an account name or a password is in the log");
}

/// Input that the person gave while the stream connects is not sent before the box
/// accepts the token: the box would refuse the stream for good (AGENTS.md, stream handshake).
#[test]
fn nothing_goes_to_the_box_before_auth_ok() {
    use crate::fake_server::{recv, send, until_closed};
    let (got_tx, got) = std::sync::mpsc::channel::<Option<Control>>();
    let s = Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        let got_tx = got_tx.clone();
        Reply::ws(move |ws| {
            // The input is in the queue before the box says hello.
            std::thread::sleep(Duration::from_millis(300));
            send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1.2.0".into() });
            let first = recv(ws);
            let _ = got_tx.send(first.clone());
            if !matches!(first, Some(Control::Auth { .. })) {
                send(ws, &Control::AuthError { reason: "auth expected".into() });
                until_closed(ws);
                return;
            }
            send(ws, &Control::AuthOk { user: "u".into(), role: "operator".into(), device_id: Some(1) });
            send(ws, &Control::Ping { t: 5 });
            let _ = got_tx.send(recv(ws));
            let _ = got_tx.send(recv(ws));
            until_closed(ws);
        })
    });
    let lv = start(&s.addr, &s.fingerprint, None, vec![], "tok-early".into(), crate::engine::no_sink());
    lv.control(Control::KvmTake);
    lv.control(Control::KvmPointer { x: 0.5, y: 0.5, buttons: 1, wheel: 0 });
    let next = || got.recv_timeout(Duration::from_secs(15)).expect("a message at the box");
    assert_eq!(next(), Some(Control::Auth { token: "tok-early".into() }), "the token goes first");
    wait_for("the stream", || lv.stats.lock().unwrap().state == "Connected");
    assert!(matches!(next(), Some(Control::DecoderInfo { .. })), "only after auth_ok");
    assert_eq!(next(), Some(Control::Pong { t: 5 }), "the input from before auth_ok is not sent");
    assert!(!lv.stats.lock().unwrap().ended);
}

/// The box loses power: no close arrives and nothing more comes. The app says so and
/// tries again. Input that the person gives does not count as a sign of life.
#[test]
fn a_silent_box_is_a_lost_connection() {
    use crate::fake_server::{greet, until_closed};
    let s = Server::start(|r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        Reply::ws(|ws| {
            greet(ws, "1.2.0");
            until_closed(ws);
        })
    });
    let lv = start_with(&s.addr, &s.fingerprint, None, vec![], "tok".into(), crate::engine::no_sink(), Duration::from_secs(1));
    wait_for("the lost connection", || {
        lv.control(Control::RequestKeyframe);
        lv.stats.lock().unwrap().state.starts_with("Connection lost (no data from the box")
    });
    assert!(!lv.stats.lock().unwrap().ended, "it is tried again");
    wait_for("a second connection", || s.log().iter().filter(|l| l.contains("/api/stream")).count() >= 2);
}

/// The person moves the pointer on the frozen picture until the phone cannot send more:
/// the app still says that the connection is lost.
#[test]
fn input_that_cannot_be_sent_does_not_hide_a_lost_connection() {
    let s = Server::start(|r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        Reply::ws(|ws| {
            crate::fake_server::greet(ws, "1.2.0");
            // Nothing is read: the buffers of the connection fill up.
            std::thread::sleep(Duration::from_secs(20));
        })
    });
    let lv = start_with(&s.addr, &s.fingerprint, None, vec![], "tok".into(), crate::engine::no_sink(), Duration::from_secs(1));
    wait_for("the stream", || lv.stats.lock().unwrap().state == "Connected");
    for _ in 0..32 {
        lv.control(Control::KvmText { text: "x".repeat(1 << 20) });
    }
    wait_for("the lost connection", || lv.stats.lock().unwrap().state.starts_with("Connection lost (no data from the box"));
}

/// A box with nothing to show still sends its pings: the stream stays open.
#[test]
fn an_idle_box_that_pings_stays_connected() {
    use crate::fake_server::{greet, send};
    let (done_tx, done) = std::sync::mpsc::channel();
    let s = Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        let done_tx = done_tx.clone();
        Reply::ws(move |ws| {
            greet(ws, "1.2.0");
            for t in 0..20 {
                send(ws, &Control::Ping { t });
                std::thread::sleep(Duration::from_millis(200));
            }
            let _ = done_tx.send(());
        })
    });
    let _lv = start_with(&s.addr, &s.fingerprint, None, vec![], "tok".into(), crate::engine::no_sink(), Duration::from_secs(2));
    done.recv_timeout(Duration::from_secs(15)).expect("the pings of one connection");
    assert_eq!(s.log().iter().filter(|l| l.contains("/api/stream")).count(), 1, "{:?}", s.log());
}

/// At its viewer limit the box still counts the connection that this phone lost: a
/// "server full" is tried again, as on the desktop. Other reasons end the stream.
#[test]
fn a_full_box_is_tried_again() {
    use crate::fake_server::{greet, recv, send, until_closed};
    let n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let s = Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        let n = n.clone();
        Reply::ws(move |ws| {
            if n.fetch_add(1, Ordering::SeqCst) == 0 {
                send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1.2.0".into() });
                recv(ws);
                send(ws, &Control::Kicked { reason: "server full (6 viewers)".into() });
            } else {
                greet(ws, "1.2.0");
            }
            until_closed(ws);
        })
    });
    let lv = start(&s.addr, &s.fingerprint, None, vec![], "tok".into(), crate::engine::no_sink());
    wait_for("the reason", || lv.stats.lock().unwrap().state.contains("server full (6 viewers)"));
    assert!(!lv.stats.lock().unwrap().ended, "it is tried again");
    wait_for("the next connection", || lv.stats.lock().unwrap().state == "Connected");
}

/// Pictures of different sizes, one after the other: each has its own size and all its pixels.
#[test]
fn each_picture_has_its_own_size_and_pixels() {
    use crate::fake_server::{frame, greet, until_closed};
    use openh264::formats::YUVSource;
    use tapkvm_proto::yuv;
    const SIZES: [(usize, usize); 4] = [(64, 48), (128, 96), (32, 32), (64, 48)];
    let s = Server::start(|r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        Reply::ws(|ws| {
            greet(ws, "1.2.0");
            for (i, (w, h)) in SIZES.into_iter().enumerate() {
                frame(ws, MediaKind::Video, flags::KEYFRAME, i as u16, 0, &h264_keyframe(w, h));
            }
            until_closed(ws);
        })
    });
    let drawn = Arc::new(Mutex::new(Vec::new()));
    let sink: Sink = {
        let d = drawn.clone();
        Arc::new(move |f: &Frame| d.lock().unwrap().push((f.w, f.h, f.rgba.clone())))
    };
    let lv = start(&s.addr, &s.fingerprint, None, vec![], "tok".into(), sink);
    wait_for("the last picture", || lv.frame.lock().unwrap().as_ref().is_some_and(|f| f.seq == 4));
    let drawn = drawn.lock().unwrap();
    assert_eq!(drawn.iter().map(|d| (d.0, d.1)).collect::<Vec<_>>(), SIZES);
    for (w, h, rgba) in drawn.iter() {
        let mut dec = openh264::decoder::Decoder::new().unwrap();
        let data = h264_keyframe(*w, *h);
        let yuv = dec.decode(&data).unwrap().expect("a picture");
        let mut want = vec![0; w * h * 4];
        yuv.write_rgba8(&mut want);
        // The converter of the crate rounds down, ours to the nearest number.
        assert!(rgba.len() == want.len() && rgba.iter().zip(&want).all(|(a, b)| a.abs_diff(*b) <= 1), "the pixels of the {w}×{h} picture");
        let chroma = yuv::Chroma::I420 { u: yuv.u(), v: yuv.v(), u_stride: yuv.strides().1, v_stride: yuv.strides().2 };
        assert!(yuv::Picture { size: (*w, *h), y: yuv.y(), y_stride: yuv.strides().0, chroma }.to_rgba(Default::default(), &mut want));
        assert!(*rgba == want, "each pixel of the {w}×{h} picture");
    }
    assert!(lv.frame.lock().unwrap().as_ref().unwrap().rgba == drawn[3].2, "the kept picture is the one drawn last");
}

/// D198: the countdown to a restart of the box stays until the box calls it off or the
/// connection ends. The box tells it again to an app that connects during it.
#[test]
fn a_restart_of_the_box_is_kept_until_it_ends() {
    let (mut s, mut st) = (Session::new("t".into()), Stats::default());
    let notice = |seconds| Control::RestartNotice { seconds, reason: "updates".into(), can_postpone: true }.to_json();
    assert_eq!(s.text(&mut st, &notice(None)), Ok(None));
    assert!(st.restart.is_none() && !st.restart_off, "nothing was called off");
    assert_eq!(s.text(&mut st, &notice(Some(300))), Ok(None));
    assert_eq!(st.restart.as_ref().map(|r| r.reason()), Some("updates"));
    s.text(&mut st, &notice(None)).unwrap();
    assert!(st.restart.is_none() && st.restart_off);
    s.text(&mut st, &notice(Some(300))).unwrap();
    assert!(st.restart.is_some() && !st.restart_off, "a new countdown");
    ended(&mut st, "over".into());
    assert!(st.restart.is_none());
}

/// The box goes away for its restart: the card goes too, also while the app connects again.
#[test]
fn a_lost_connection_ends_the_countdown() {
    use crate::fake_server::{greet, send};
    let s = Server::start(|r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        Reply::ws(|ws| {
            greet(ws, "1.4.0");
            send(ws, &Control::RestartNotice { seconds: Some(9), reason: String::new(), can_postpone: false });
            std::thread::sleep(Duration::from_millis(600));
        })
    });
    let lv = start(&s.addr, &s.fingerprint, None, vec![], "t".into(), crate::engine::no_sink());
    wait_for("the countdown", || lv.stats.lock().unwrap().restart.is_some());
    wait_for("the end of it", || {
        let s = lv.stats.lock().unwrap();
        s.state.starts_with("Connection lost") && s.restart.is_none()
    });
}

/// D215: right after `auth_ok`, the box hears what this phone can decode, and again when the
/// video hardware does not work. Before `auth_ok`, it hears nothing of it.
#[test]
fn the_box_hears_what_this_phone_decodes() {
    use crate::decoder::{Hardware, HwError, Place, Screen};
    use crate::fake_server::{frame, send, until_closed};
    struct Broken;
    impl Screen for Broken {
        fn draw(&self, _: &Frame) {}
        fn place(&self) -> Place {
            Place::Ready
        }
        fn open(&self, _: &str, _: &tapkvm_proto::h264::Info, _: crate::memory::Way) -> Result<Box<dyn Hardware>, HwError> {
            Err(HwError::Failed("no".into()))
        }
    }
    let (got_tx, got) = std::sync::mpsc::channel::<Control>();
    let key = h264_keyframe(64, 48);
    let s = Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        let (got_tx, key) = (got_tx.clone(), key.clone());
        Reply::ws(move |ws| {
            crate::fake_server::greet(ws, "1.6.0");
            got_tx.send(heard(ws).unwrap()).unwrap();
            frame(ws, MediaKind::Video, flags::KEYFRAME, 1, 0, &key);
            got_tx.send(heard(ws).unwrap()).unwrap();
            send(ws, &Control::Ping { t: 7 });
            got_tx.send(heard(ws).unwrap()).unwrap();
            until_closed(ws);
        })
    });
    let decoding = Arc::new(Decoding::with(true));
    decoding.set_caps(crate::decoder::tests::CAPS);
    let out = Output { sink: Arc::new(Broken), decoding, sound: Default::default(), recording: Default::default() };
    let _lv = start(&s.addr, &s.fingerprint, None, vec![], "tok".into(), out);
    let next = || got.recv_timeout(Duration::from_secs(15)).expect("a message at the box");
    let info = |c| match c {
        Control::DecoderInfo { decoder, hardware, width, height, fps } => (decoder, hardware, width, height, fps),
        c => panic!("{c:?}"),
    };
    assert_eq!(info(next()), ("mediacodec".into(), true, 640, 480, 60));
    assert_eq!(info(next()), ("openh264".into(), false, 1920, 1080, 30));
    assert_eq!(next(), Control::Pong { t: 7 }, "told once");
}

/// The box gets the details of this device only while the person allows it (D259).
#[test]
fn device_details_go_to_the_box_only_with_consent() {
    use crate::fake_server::{frame, recv, send, until_closed};
    let key = h264_keyframe(64, 48);
    let (got_tx, got) = std::sync::mpsc::channel();
    let (go_tx, go) = std::sync::mpsc::channel::<()>();
    let go = Arc::new(Mutex::new(go));
    let s = Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        let (got_tx, key, go) = (got_tx.clone(), key.clone(), go.clone());
        Reply::ws(move |ws| {
            crate::fake_server::greet(ws, "1.7.1");
            assert!(matches!(recv(ws), Some(Control::DecoderInfo { .. })));
            for t in 0..6 {
                let _ = go.lock().unwrap().recv();
                frame(ws, MediaKind::Video, flags::KEYFRAME, 1, t, &key);
                send(ws, &Control::Ping { t });
                loop {
                    match recv(ws) {
                        Some(Control::Pong { t: n }) if n == t => break,
                        Some(Control::ClientInfo { app, playing, .. }) => got_tx.send((t, app, playing)).unwrap(),
                        Some(_) => {}
                        None => return,
                    }
                }
            }
            drop(got_tx);
            until_closed(ws);
        })
    });
    let decoding = Arc::new(Decoding::with(false));
    let out =
        Output { sink: Arc::new(|_: &Frame| {}), decoding: decoding.clone(), sound: Default::default(), recording: Default::default() };
    let lv = start(&s.addr, &s.fingerprint, None, vec![], "tok".into(), out);
    let step = || {
        go_tx.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(150));
    };
    step();
    wait_for("the picture", || lv.frame.lock().unwrap().is_some());
    let (_, app, playing) = got.recv_timeout(Duration::from_secs(10)).expect("a withdrawal from before");
    assert_eq!((app.as_str(), playing.as_str()), ("", ""), "no data without the consent");
    step();
    assert!(got.try_recv().is_err(), "once");
    decoding.share.store(true, Ordering::Relaxed);
    step();
    let (_, app, playing) = got.recv_timeout(Duration::from_secs(10)).expect("the details");
    assert!(app.starts_with("TapKVM for Android ") && playing.contains("software"), "{app} {playing}");
    step();
    assert!(got.try_recv().is_err(), "once");
    decoding.share.store(false, Ordering::Relaxed);
    step();
    let (_, app, playing) = got.recv_timeout(Duration::from_secs(10)).expect("the withdrawal");
    assert_eq!((app.as_str(), playing.as_str()), ("", ""), "the box forgets them");
}

/// Each ten seconds, the first after six (D263), and only with the consent (D262).
#[test]
fn a_stream_report_goes_to_the_box_each_ten_seconds() {
    use crate::fake_server::{frame, greet, recv, until_closed};
    let run = |share: bool| {
        let key = h264_keyframe(64, 48);
        let (tx, rx) = std::sync::mpsc::channel();
        let s = Server::start(move |r| {
            if !r.is("GET", "/api/stream") {
                return Reply::json(404, serde_json::json!({}));
            }
            let (tx, key) = (tx.clone(), key.clone());
            Reply::ws(move |ws| {
                greet(ws, "1.7.1");
                assert!(matches!(recv(ws), Some(Control::DecoderInfo { .. })));
                for t in 0..75 {
                    frame(ws, MediaKind::Video, flags::KEYFRAME, 1, t, &key);
                    std::thread::sleep(Duration::from_millis(100));
                }
                crate::fake_server::send(ws, &Control::Ping { t: 1 });
                let mut reports = vec![];
                loop {
                    match recv(ws) {
                        Some(Control::StreamReport(r)) => reports.push(r),
                        Some(Control::Pong { .. }) | None => break,
                        Some(_) => {}
                    }
                }
                tx.send(reports).unwrap();
                until_closed(ws);
            })
        });
        let decoding = Arc::new(Decoding::with(false));
        decoding.share.store(share, Ordering::Relaxed);
        let out = Output { sink: Arc::new(|_: &Frame| {}), decoding, sound: Default::default(), recording: Default::default() };
        let _lv = start(&s.addr, &s.fingerprint, None, vec![], "tok".into(), out);
        rx.recv_timeout(Duration::from_secs(40)).expect("the end of the stream")
    };
    std::thread::scope(|t| {
        let silent = t.spawn(|| run(false));
        let got = run(true);
        assert_eq!(got.len(), 1, "{got:?}");
        let r = got[0];
        assert!((30..=70).contains(&r.received) && r.shown > 0 && r.shown <= r.received + 2, "{r:?}");
        assert!((r.width, r.height) == (64, 48) && r.decode_ms > 0.0 && r.longest_gap_ms >= 90, "{r:?}");
        assert!(silent.join().unwrap().is_empty(), "nothing without the consent");
    });
}

/// The sound of the box comes out of this phone (D226), and the app knows if the box has any.
#[test]
fn the_sound_of_the_stream_is_played() {
    use crate::fake_server::{frame, greet, until_closed};
    use crate::sound::tests::Bench;
    use crate::tone::{level, tone};
    let s = Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        Reply::ws(move |ws| {
            greet(ws, "1.7.0");
            for p in &tone()[..12] {
                frame(ws, MediaKind::Audio, 0, 1, 0, p.as_slice());
            }
            until_closed(ws);
        })
    });
    let bench = Arc::new(Bench::default());
    let sink: Sink = Arc::new(|_: &Frame| ());
    let out = Output { sink, decoding: Default::default(), sound: bench.sound(), recording: Default::default() };
    let lv = start(&s.addr, &s.fingerprint, None, vec![], "tok".into(), out);
    wait_for("the sound", || lv.stats.lock().unwrap().sound.starts_with("2"));
    bench.heard(48 * 60);
    let x = bench.heard(48 * 100);
    assert!((level(&x, 1000.0) - 0.5).abs() < 0.08, "{}", level(&x, 1000.0));
}

#[test]
fn the_box_says_if_it_has_sound() {
    let mut s = Session::new("t".into());
    let mut st = Stats::default();
    for (audio, has) in
        [(AudioState::Active, true), (AudioState::Paused, true), (AudioState::Unavailable, false), (AudioState::Disabled, false)]
    {
        let c = Control::Status { input: tapkvm_proto::InputState::Locked, audio, viewers: 1, level: 0, auto_quality: true, hint: None };
        s.text(&mut st, &c.to_json()).unwrap();
        assert_eq!(st.sends_sound, Some(has), "{audio:?}");
    }
}
