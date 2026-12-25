//! The player against a stand-in box and a stand-in video program.
use super::*;
use crate::fake_server::{self as fake, Cert, Reply, Server, Ws};
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::AtomicUsize;
use tapkvm_proto::{MediaKind, VideoConfig, flags};

const KEY: u8 = flags::KEYFRAME;

/// A stand-in for `gst-launch-1.0`: notes each start in `starts`, then runs `body`.
fn gst(dir: &Path, body: &str) -> PathBuf {
    let p = dir.join("gst");
    std::fs::write(&p, format!("#!/bin/sh\ncd '{}'\necho \"$*\" >> starts\n{body}\n", dir.display())).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn options(dir: &Path, body: &str) -> Options {
    let mut o = Options::new(dir.join("client.toml"));
    o.gst_launch = gst(dir, body);
    o.again = Duration::from_millis(50);
    o.kicked = Duration::from_millis(100);
    o
}

fn save(dir: &Path, s: &Server, fingerprint: &str) {
    let mut e = ServerEntry {
        name: "box".into(),
        address: s.addr.clone(),
        fingerprint: fingerprint.into(),
        token: "tok".into(),
        ..Default::default()
    };
    e.profile.allow_unencrypted_video = false;
    let mut c = ClientConfig::default();
    c.upsert(e);
    c.save_to(&dir.join("client.toml")).unwrap();
}

/// A box whose stream runs `script`, given the number of the connection (from 0).
fn stream_box(script: impl Fn(usize, &mut Ws) + Send + Sync + Clone + 'static) -> Server {
    let n = Arc::new(AtomicUsize::new(0));
    Server::start(move |r| {
        if !r.is("GET", "/api/stream") {
            return Reply::json(404, serde_json::json!({}));
        }
        let (script, n) = (script.clone(), n.fetch_add(1, Ordering::SeqCst));
        Reply::ws(move |ws| script(n, ws))
    })
}

fn size(ws: &mut Ws, w: u32, h: u32) {
    let v = VideoConfig { codec: "avc1.640028".into(), width: w, height: h, fps: 30, bitrate_kbps: 3000, level: 0 };
    fake::send(ws, &Control::Config { video: Some(v), audio: None });
}

/// Run the player until `done`, then stop it; or until it ends by itself.
async fn play(o: Options, done: impl Fn() -> bool) -> anyhow::Result<()> {
    let (stop, stop_rx) = watch::channel(false);
    let mut run = tokio::spawn(run(o, stop_rx));
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if run.is_finished() {
            return run.await.unwrap();
        }
        if done() {
            let _ = stop.send(true);
            return tokio::time::timeout(Duration::from_secs(10), &mut run).await.expect("it stops when asked").unwrap();
        }
        assert!(Instant::now() < until, "not done in 20 s");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// How many streams were asked for.
fn streams(s: &Server) -> usize {
    s.requests().iter().filter(|r| r.is("GET", "/api/stream")).count()
}

fn read(p: PathBuf) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

#[test]
fn frames_pass_from_a_keyframe_and_not_after_a_cut() {
    let mut g = Gate::default();
    assert!(!g.pass(false, false), "nothing before a keyframe");
    assert!(g.pass(true, false) && g.pass(false, false));
    assert!(!g.pass(false, true) && !g.pass(false, false), "a cut: the next keyframe first");
    assert!(g.pass(true, true));
    g.close();
    assert!(!g.pass(false, false));
}

#[test]
fn the_log_tells_the_rate_and_what_was_left_out() {
    let mut r = Report { at: Instant::now() - Duration::from_secs(60), every: Duration::from_secs(60), shown: 0, skipped: 0 };
    assert_eq!(r.line(1800, 3), "30.0 pictures per second, 3 left out, in 60 s");
    r.at -= Duration::from_secs(10);
    assert_eq!(r.line(2100, 3), "30.0 pictures per second, 0 left out, in 10 s");
    assert_eq!(r.every, Duration::from_secs(600));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_video_program_gets_the_stream_from_a_keyframe_and_no_sound() {
    let d = fake::tmp("player-stream");
    let s = stream_box(|_, ws| {
        fake::greet(ws, "1.3.3");
        size(ws, 1280, 720);
        fake::frame(ws, MediaKind::Video, 0, 1, 0, b"xx");
        fake::frame(ws, MediaKind::Video, KEY, 1, 1, b"KK");
        fake::frame(ws, MediaKind::Audio, 0, 1, 1, b"sound");
        fake::frame(ws, MediaKind::Video, 0, 1, 2, b"aa");
        fake::frame(ws, MediaKind::Video, flags::DISCONTINUITY, 1, 3, b"yy");
        fake::frame(ws, MediaKind::Video, KEY, 1, 4, b"LL");
        fake::until_closed(ws);
    });
    save(&d, &s, &s.fingerprint);
    let out = d.join("got");
    play(options(&d, "exec cat > got"), || read(out.clone()).len() >= 6).await.unwrap();
    assert_eq!(read(out), "KKaaLL");
    let args = read(d.join("starts"));
    assert_eq!(args.lines().count(), 1, "one program for the whole stream: {args}");
    assert!(args.starts_with("-q fdsrc fd=0 ! h264parse ! v4l2h264dec ! kmssink"), "{args}");
}

#[tokio::test(flavor = "multi_thread")]
async fn another_picture_size_starts_the_video_program_again() {
    let d = fake::tmp("player-size");
    let s = stream_box(|_, ws| {
        fake::greet(ws, "1.3.3");
        size(ws, 1280, 720);
        fake::frame(ws, MediaKind::Video, KEY, 1, 1, b"A");
        std::thread::sleep(Duration::from_millis(700));
        size(ws, 1280, 720); // the same one: nothing
        size(ws, 1920, 1080);
        // The new program must begin with a keyframe: the box is asked for it.
        while !matches!(fake::recv(ws), Some(Control::RequestKeyframe) | None) {}
        fake::frame(ws, MediaKind::Video, 0, 1, 2, b"x");
        fake::frame(ws, MediaKind::Video, KEY, 1, 3, b"B");
        fake::until_closed(ws);
    });
    save(&d, &s, &s.fingerprint);
    let two = d.join("got.2");
    play(options(&d, "exec cat > got.$(wc -l < starts)"), || !read(two.clone()).is_empty()).await.unwrap();
    assert_eq!((read(d.join("got.1")), read(two)), ("A".into(), "B".into()));
    assert_eq!(read(d.join("starts")).lines().count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_video_program_that_stops_starts_again_on_the_same_connection() {
    let d = fake::tmp("player-crash");
    let s = stream_box(|n, ws| {
        assert_eq!(n, 0, "the connection stays");
        fake::greet(ws, "1.3.3");
        while !matches!(fake::recv(ws), Some(Control::RequestKeyframe) | None) {}
        fake::frame(ws, MediaKind::Video, KEY, 1, 1, b"K");
        fake::until_closed(ws);
    });
    save(&d, &s, &s.fingerprint);
    let out = d.join("got");
    play(options(&d, "[ $(wc -l < starts) = 1 ] && exit 1\nexec cat > got"), || read(out.clone()) == "K").await.unwrap();
    assert_eq!(s.log().iter().filter(|l| l.contains("/api/stream")).count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_video_program_that_takes_nothing_is_started_again() {
    let d = fake::tmp("player-stall");
    let s = stream_box(|_, ws| {
        fake::greet(ws, "1.3.3");
        let big = vec![b'x'; 40_000];
        for i in 0..400 {
            fake::frame(ws, MediaKind::Video, KEY, 1, i, &big);
            std::thread::sleep(Duration::from_millis(20));
        }
        fake::until_closed(ws);
    });
    save(&d, &s, &s.fingerprint);
    let mut o = options(&d, "[ $(wc -l < starts) = 1 ] && exec sleep 60\nexec cat > got");
    o.stalled = Duration::from_millis(1500);
    let out = d.join("got");
    play(o, || std::fs::metadata(&out).is_ok_and(|m| m.len() > 0)).await.unwrap();
    assert_eq!(read(d.join("starts")).lines().count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_video_program_that_never_lasts_ends_the_player() {
    let d = fake::tmp("player-broken");
    let s = stream_box(|_, ws| {
        fake::greet(ws, "1.3.3");
        fake::until_closed(ws);
    });
    save(&d, &s, &s.fingerprint);
    let mut o = options(&d, "exit 3");
    o.again = Duration::from_millis(1);
    let e = play(o.clone(), || false).await.unwrap_err();
    assert!(e.to_string().contains("times in a row") && e.downcast_ref::<Refused>().is_none(), "systemd tries again: {e}");
    o.gst_launch = d.join("missing");
    assert!(play(o, || false).await.unwrap_err().to_string().contains("cannot start"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_connection_and_a_kick_are_tried_again() {
    let d = fake::tmp("player-again");
    let s = stream_box(|n, ws| {
        fake::greet(ws, "1.3.3");
        match n {
            0 => {} // the box goes away
            1 => {
                fake::send(ws, &Control::Kicked { reason: "by an administrator".into() });
                fake::until_closed(ws);
            }
            _ => {
                fake::frame(ws, MediaKind::Video, KEY, 1, 1, b"back");
                fake::until_closed(ws);
            }
        }
    });
    save(&d, &s, &s.fingerprint);
    let out = d.join("got");
    play(options(&d, "exec cat > got"), || read(out.clone()) == "back").await.unwrap();
    assert_eq!(read(d.join("starts")).lines().count(), 1, "the last picture stays on the screen");
}

/// The router can give the old address of the box to another device. That device gets no
/// token, and the player goes on until the box itself answers.
#[tokio::test(flavor = "multi_thread")]
async fn another_certificate_gets_no_token_and_the_box_is_looked_for_again() {
    let d = fake::tmp("player-cert");
    let other = stream_box(|_, _| panic!("the token must not leave"));
    let s = stream_box(|_, ws| {
        fake::greet(ws, "1.4.0");
        fake::frame(ws, MediaKind::Video, KEY, 1, 1, b"box");
        fake::until_closed(ws);
    });
    save(&d, &other, &"ab".repeat(32));
    let (file, out) = (d.join("client.toml"), d.join("got"));
    let until = Instant::now() + Duration::from_secs(2);
    play(options(&d, "exec cat > got"), || Instant::now() > until).await.unwrap();
    assert!(other.requests().is_empty(), "nothing goes to a device with another certificate");
    assert_eq!(read(out.clone()), "", "no picture from it");
    let mut c = ClientConfig::load_from(&file).unwrap();
    (c.servers[0].address, c.servers[0].fingerprint) = (s.addr.clone(), s.fingerprint.clone());
    c.save_to(&file).unwrap();
    play(options(&d, "exec cat > got"), || read(out.clone()) == "box").await.unwrap();
}

/// One refused sign-in can be a fault of the moment. Three in a row need a person.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_refused_three_times_ends_the_player_for_good() {
    fn refuse(ws: &mut Ws) {
        fake::send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1".into() });
        fake::recv(ws);
        fake::send(ws, &Control::AuthError { reason: "device revoked".into() });
        fake::until_closed(ws);
    }
    let d = fake::tmp("player-signin");
    let s = stream_box(|n, ws| match n {
        2 => {
            fake::greet(ws, "1.4.0");
            fake::frame(ws, MediaKind::Video, KEY, 1, 1, b"K");
        }
        _ => refuse(ws),
    });
    save(&d, &s, &s.fingerprint);
    let e = play(options(&d, "exec cat > got"), || false).await.unwrap_err();
    assert!(e.downcast_ref::<Refused>().is_some_and(|r| r.0.contains("device revoked")), "{e}");
    assert_eq!(streams(&s), 6, "two refusals, a picture, then three in a row");
}

/// What the box says about its other addresses counts in this run, not only after a restart.
#[tokio::test(flavor = "multi_thread")]
async fn an_address_learned_in_this_run_is_used_after_a_kick() {
    let d = fake::tmp("player-learned");
    let at = Arc::new(std::sync::OnceLock::<String>::new());
    let own = at.clone();
    let s = stream_box(move |n, ws| {
        fake::greet(ws, "1.4.0");
        if n == 0 {
            fake::send(ws, &Control::Addresses { addresses: vec![own.get().unwrap().clone()] });
            fake::send(ws, &Control::Kicked { reason: "by an administrator".into() });
        } else {
            fake::frame(ws, MediaKind::Video, KEY, 1, 1, b"back");
        }
        fake::until_closed(ws);
    });
    at.set(s.addr.clone()).unwrap();
    // The saved address: a way to the box that works for the first stream only.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let first = l.local_addr().unwrap().to_string();
    let (to, seen) = (s.addr.clone(), s.reqs.clone());
    std::thread::spawn(move || {
        for a in l.incoming().flatten() {
            if seen.lock().unwrap().iter().any(|r| r.is("GET", "/api/stream")) {
                continue; // closed at once
            }
            let b = std::net::TcpStream::connect(&to).unwrap();
            for (mut from, mut to) in [(a.try_clone().unwrap(), b.try_clone().unwrap()), (b, a)] {
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut from, &mut to);
                    let _ = to.shutdown(std::net::Shutdown::Both);
                });
            }
        }
    });
    save(&d, &s, &s.fingerprint);
    let file = d.join("client.toml");
    let mut c = ClientConfig::load_from(&file).unwrap();
    c.servers[0].address = first;
    c.save_to(&file).unwrap();
    let out = d.join("got");
    play(options(&d, "exec cat > got"), || read(out.clone()) == "back").await.unwrap();
}

/// With its source off, a box sends no picture. An accepted sign-in still ends the count.
#[tokio::test(flavor = "multi_thread")]
async fn refusals_with_a_good_sign_in_between_do_not_add_up() {
    let d = fake::tmp("player-apart");
    let s = stream_box(|n, ws| {
        if n % 2 == 0 {
            fake::send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1".into() });
            fake::recv(ws);
            fake::send(ws, &Control::AuthError { reason: "for a moment".into() });
        } else {
            fake::greet(ws, "1.4.0");
            fake::send(ws, &Control::Kicked { reason: "restart".into() });
        }
        fake::until_closed(ws);
    });
    save(&d, &s, &s.fingerprint);
    play(options(&d, "exec cat > got"), || streams(&s) >= 8).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_box_forgotten_during_the_wait_leaves_the_screen_at_once() {
    let d = fake::tmp("player-forget-wait");
    let s = stream_box(|_, ws| {
        fake::greet(ws, "1.4.0");
        fake::frame(ws, MediaKind::Video, KEY, 1, 1, b"K");
        std::thread::sleep(Duration::from_millis(300));
        fake::send(ws, &Control::Kicked { reason: "removed".into() });
        fake::until_closed(ws);
    });
    save(&d, &s, &s.fingerprint);
    let file = d.join("client.toml");
    let mut o = options(&d, "exec cat > got");
    o.kicked = Duration::from_secs(60);
    let from = Instant::now();
    let e = play(o, || {
        if from.elapsed() > Duration::from_secs(2) {
            ClientConfig::default().save_to(&file).unwrap();
        }
        false
    });
    assert!(e.await.unwrap_err().downcast_ref::<Refused>().is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forgotten_box_leaves_the_screen() {
    let d = fake::tmp("player-forget");
    let s = stream_box(|_, ws| {
        fake::greet(ws, "1.4.0");
        fake::frame(ws, MediaKind::Video, KEY, 1, 1, b"K");
        fake::until_closed(ws);
    });
    save(&d, &s, &s.fingerprint);
    let (file, out) = (d.join("client.toml"), d.join("got"));
    let e = play(options(&d, "exec cat > got"), || {
        if read(out.clone()) == "K" {
            ClientConfig::default().save_to(&file).unwrap();
        }
        false
    })
    .await
    .unwrap_err();
    assert!(e.downcast_ref::<Refused>().is_some_and(|r| r.0.contains("No box is paired")), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_paired_box_the_player_says_what_to_do() {
    let d = fake::tmp("player-none");
    let e = play(options(&d, "exec cat > got"), || false).await.unwrap_err();
    assert!(e.downcast_ref::<Refused>().is_some_and(|r| r.0.contains("sudo tapkvm-player pair")), "{e}");
    assert!(!d.join("starts").exists(), "the screen is not touched");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_box_at_a_new_address_is_found_and_saved() {
    let d = fake::tmp("player-moved");
    let s = stream_box(|_, ws| {
        fake::greet(ws, "1.3.3");
        fake::frame(ws, MediaKind::Video, KEY, 1, 1, b"K");
        fake::until_closed(ws);
    });
    save(&d, &s, &s.fingerprint);
    let file = d.join("client.toml");
    let (old, new) = (fake::left_address(), s.addr.clone());
    let mut c = ClientConfig::load_from(&file).unwrap();
    c.servers[0].address = old.clone();
    c.servers[0].also = vec![new.clone()];
    c.save_to(&file).unwrap();
    let now = || ClientConfig::load_from(&file).unwrap().servers[0].clone();
    play(options(&d, "exec cat > got"), || now().address == new).await.unwrap();
    assert_eq!((now().was, now().token), (vec![old], "tok".to_string()));
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_saves_one_box_and_a_failure_keeps_the_old_one() {
    let d = fake::tmp("player-pair");
    let file = d.join("client.toml");
    let s = Server::start(|r| {
        if r.is("GET", "/api/info") {
            Reply::json(200, serde_json::json!({ "name": "living room", "protocol": 1 }))
        } else if r.is("POST", "/api/pair") && r.json()["code"] == "123456" {
            Reply::json(200, serde_json::json!({ "token": "secret-token", "user": "tv", "role": "viewer", "device_id": 7, "expires": 0 }))
        } else {
            Reply::json(403, serde_json::json!({ "error": "wrong code" }))
        }
    });
    let link = |code: &str, fp: &str| format!("tapkvm://pair?host={}&code={code}&fp={fp}\n", s.addr);
    // Another box is saved, at another address.
    save(&d, &s, "old");
    let mut c = ClientConfig::load_from(&file).unwrap();
    c.servers[0].address = "192.0.2.9:443".into();
    c.save_to(&file).unwrap();
    let before = std::fs::read(&file).unwrap();
    for bad in ["123456".to_string(), link("000000", &s.fingerprint), link("123456", &Cert::new().fingerprint())] {
        assert!(pair(&file, &bad).await.is_err());
        assert_eq!(std::fs::read(&file).unwrap(), before, "the old box stays");
    }
    pair(&file, &link("123456", &s.fingerprint)).await.unwrap();
    let c = ClientConfig::load_from(&file).unwrap();
    assert_eq!(c.servers.len(), 1);
    let b = saved_box(&file).unwrap();
    assert_eq!((b.name.as_str(), b.token.as_str(), &b.fingerprint), ("living room", "secret-token", &s.fingerprint));
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
}
