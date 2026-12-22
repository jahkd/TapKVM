//! Live connections over time: a viewer on a slow link, the idle sign-out
//! during work, permission changes, text playback, and apps that stall.

use super::stream::{Ws, authed, device_token, send, serve};
use super::*;
use crate::auth::token_hash;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tapkvm_proto::{Control, FrameHeader, MediaKind};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio_tungstenite::tungstenite::Message;

/// An app with remote control on and plain files for the keyboard and mouse.
fn kvm_app(name: &str) -> (Arc<App>, std::path::PathBuf) {
    let dir = crate::testtmp::dir(&format!("streams-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.kvm.keyboard_dev = dir.join("hidg0").to_string_lossy().into_owned();
    cfg.kvm.mouse_dev = dir.join("hidg1").to_string_lossy().into_owned();
    std::fs::write(&cfg.kvm.keyboard_dev, b"").unwrap();
    std::fs::write(&cfg.kvm.mouse_dev, b"").unwrap();
    let (app, _rx) = test_app_with(cfg);
    app.db.set_setting("kvm.enabled", "1").unwrap();
    (app, dir)
}

fn keyboard(dir: &std::path::Path) -> Vec<[u8; 8]> {
    std::fs::read(dir.join("hidg0")).unwrap().chunks(8).map(|c| c.try_into().unwrap()).collect()
}

fn user_id(app: &App, name: &str) -> i64 {
    app.db.user_by_name(name).unwrap().unwrap().id
}

// ------------------------------------------------------------- slow links

/// A stream for 10 s (30 fps, a keyframe each second, and sound packets of
/// `sound` bytes if not 0) over a link that carries a fifth of the video.
/// Returns the age in ms of each picture on arrival, and when it arrived.
async fn over_a_slow_link(sound: usize) -> Vec<(u128, u64)> {
    let (mut app, _rx) = test_app();
    Arc::get_mut(&mut app).unwrap().hub = hub::Hub::new(Some(200));
    let addr = serve(app.clone()).await;
    let t = device_token(&app, "phone").await;
    let mut ws = authed(addr, &t).await;
    let source = {
        let app = app.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_micros(33_333));
            for i in 0..300u32 {
                tick.tick().await;
                app.hub.publish_video(&[1; 4000], i % 30 == 0, i % 30 == 0, 1, false);
                if sound > 0 {
                    app.hub.publish_audio(&vec![2; sound], 1);
                }
            }
        })
    };
    let start = Instant::now();
    let mut seen = vec![];
    while start.elapsed() < Duration::from_secs(10) {
        let Ok(Some(Ok(m))) = tokio::time::timeout(Duration::from_millis(500), ws.next()).await else { continue };
        let Message::Binary(b) = m else { continue };
        let (h, _) = FrameHeader::decode(&b).unwrap();
        if h.kind == MediaKind::Video {
            seen.push((start.elapsed().as_millis(), app.hub.pts_us().saturating_sub(h.pts_us) / 1000));
        }
    }
    source.abort();
    seen
}

/// Without sound there are fewer messages for the same time: the limit is the
/// age of the picture, and the skip ends at a live picture, not at an old one.
#[tokio::test]
async fn a_slow_viewer_without_sound_stays_close_to_the_live_picture() {
    let seen = over_a_slow_link(0).await;
    let oldest = seen.iter().map(|s| s.1).max().unwrap();
    assert!(oldest < 4000, "a picture was {oldest} ms old: {seen:?}");
    let behind = seen.iter().position(|s| s.1 > 2000).expect("the link is too slow for the stream");
    assert!(seen[behind..].iter().any(|s| s.1 < 1000), "never back at the live picture: {seen:?}");
}

/// Sound alone fills this link: old sound is skipped too, so that the picture
/// comes back.
#[tokio::test]
async fn sound_on_a_slow_link_does_not_freeze_the_picture() {
    let seen = over_a_slow_link(1200).await;
    let oldest = seen.iter().map(|s| s.1).max().unwrap();
    assert!(oldest < 4000, "a picture was {oldest} ms old: {seen:?}");
    assert!(seen.iter().any(|s| s.0 > 7000), "the picture froze: {seen:?}");
}

/// Signed-in RTSP over TCP, playing the video track.
async fn rtsp_play(app: &Arc<App>) -> tokio::net::TcpStream {
    let port = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    app.db.set_setting("ha.rtsp_enabled", "1").unwrap();
    app.db.set_setting("ha.rtsp_port", &port.to_string()).unwrap();
    let pw = super::VIEWER_PW.as_str();
    let ha1 = crate::ha::ha1("ha", pw);
    app.db.create_ha_login("Home Assistant", "ha", &ha1).unwrap();
    tokio::spawn(crate::rtsp::run(app.clone()));
    eventually("RTSP listening", 5, || app.ha.rtsp.lock().unwrap().listening == Some(port)).await;
    let mut s = BufReader::new(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    let base = format!("rtsp://127.0.0.1:{port}/stream");
    let track = format!("{base}/trackID=0");
    let (mut nonce, mut session) = (String::new(), String::new());
    for (method, uri, extra) in
        [("DESCRIBE", &base, ""), ("SETUP", &track, "Transport: RTP/AVP/TCP;unicast;interleaved=0-1\r\n"), ("PLAY", &base, "")]
    {
        loop {
            let ha2 = crate::ha::md5_hex(&format!("{method}:{uri}"));
            let sum = crate::ha::md5_hex(&format!("{ha1}:{nonce}:{ha2}"));
            let auth = format!(r#"Digest username="ha", realm="TapKVM", nonce="{nonce}", uri="{uri}", response="{sum}""#);
            let auth = if nonce.is_empty() { String::new() } else { format!("Authorization: {auth}\r\n") };
            let req = format!("{method} {uri} RTSP/1.0\r\nCSeq: 1\r\n{auth}{session}{extra}\r\n");
            s.write_all(req.as_bytes()).await.unwrap();
            let (mut code, mut len) = (String::new(), 0usize);
            loop {
                let mut line = String::new();
                s.read_line(&mut line).await.unwrap();
                let line = line.trim_end();
                if line.is_empty() {
                    break;
                }
                if code.is_empty() {
                    code = line.split(' ').nth(1).unwrap().into();
                } else if let Some(v) = line.strip_prefix("WWW-Authenticate: ") {
                    nonce = crate::rtsp::parse_digest(v).unwrap()["nonce"].clone();
                } else if let Some(v) = line.strip_prefix("Content-Length: ") {
                    len = v.parse().unwrap();
                } else if let Some(v) = line.strip_prefix("Session: ") {
                    session = format!("Session: {}\r\n", v.split(';').next().unwrap());
                }
            }
            s.read_exact(&mut vec![0; len]).await.unwrap();
            if code == "401" {
                continue;
            }
            assert_eq!(code, "200", "{method}");
            break;
        }
    }
    s.into_inner()
}

/// A camera link that stalls for a moment and recovers no longer counts as
/// lagging: else automatic quality keeps every viewer at the lowest level.
#[tokio::test]
async fn a_camera_stream_that_recovers_is_not_lagging_any_more() {
    let (app, _rx) = test_app();
    let mut frame = vec![0, 0, 0, 1, 0x65];
    frame.resize(60_000, 0x55);
    app.hub.publish_video(&frame, true, true, 1, false);
    let mut s = rtsp_play(&app).await;
    eventually("the camera is a viewer", 5, || app.hub.viewer_count() == 1).await;
    let lagging = || app.hub.viewers_json()[0]["lagging"] == true;
    // Nothing is read: the messages wait.
    for i in 0..500 {
        app.hub.publish_video(&frame, i % 30 == 0, false, 1, false);
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let reader = tokio::spawn(async move {
        let mut buf = vec![0; 1 << 20];
        while s.read(&mut buf).await.is_ok_and(|n| n > 0) {}
    });
    eventually("the stall is seen", 5, lagging).await;
    // The link is good again.
    let start = Instant::now();
    let mut i = 0;
    while lagging() && start.elapsed() < Duration::from_secs(8) {
        app.hub.publish_video(&frame, i % 30 == 0, false, 1, false);
        i += 1;
        tokio::time::sleep(Duration::from_millis(33)).await;
    }
    assert!(!lagging(), "still lagging {} s after the link recovered", start.elapsed().as_secs());
    reader.abort();
}

// ------------------------------------------------- activity and permissions

/// A web session for `admin` that ends after an hour.
fn web(app: &App) -> String {
    app.sessions.issue(user_id(app, "admin"), None, "web", 3600).unwrap().0
}

async fn preview(app: &App, addr: SocketAddr, web: &str) -> Ws {
    authed(addr, &app.sessions.issue_stream(user_id(app, "admin"), web).unwrap()).await
}

/// Reads messages until `pick` takes one. The server looks at a live
/// connection every 5 s, so this waits for two of those checks.
async fn until<T>(ws: &mut Ws, what: &str, mut pick: impl FnMut(Control) -> Option<T>) -> T {
    let read = async {
        loop {
            if let Message::Text(t) = ws.next().await.expect("open").unwrap()
                && let Some(x) = pick(Control::from_json(&t).unwrap())
            {
                return x;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(12), read).await.unwrap_or_else(|_| panic!("the viewer was not told: {what}"))
}

async fn kicked(ws: &mut Ws) -> String {
    until(ws, "disconnected", |c| if let Control::Kicked { reason } = c { Some(reason) } else { None }).await
}

fn key(code: &str) -> Control {
    Control::KvmKey { code: code.into(), down: true }
}

const IDLE: Duration = Duration::from_secs(300);
/// Input renews the sign-in at most once in this time.
const RENEW: Duration = Duration::from_millis(1100);

/// The person who controls the source is active: the idle sign-out does not
/// end the preview. A person who only watches is not, whatever the page sends
/// by itself. The absolute limit ends both.
#[tokio::test]
async fn control_is_activity_and_watching_is_not() {
    let (app, _dir) = kvm_app("idle");
    app.sessions.freeze_clock();
    app.sessions.set_timings(IDLE, IDLE);
    let addr = serve(app.clone()).await;
    let (working, watching) = (web(&app), web(&app));
    let mut a = preview(&app, addr, &working).await;
    let mut b = preview(&app, addr, &watching).await;
    send(&mut a, Control::KvmTake).await;
    eventually("control", 5, || app.kvm.controller().is_some()).await;
    for _ in 0..3 {
        app.sessions.advance_clock(IDLE / 2);
        send(&mut a, key("KeyA")).await;
        send(&mut a, Control::KvmKey { code: "KeyA".into(), down: false }).await;
        // Automatic messages, and input without control.
        send(&mut b, Control::Ping { t: 1 }).await;
        send(&mut b, Control::ClientStats { fps: 30.0, dropped: 0, buffer_ms: 0 }).await;
        send(&mut b, Control::KvmKeysUp).await;
        send(&mut b, key("KeyB")).await;
        tokio::time::sleep(RENEW).await;
    }
    assert!(app.sessions.web_alive(&token_hash(&working)), "the person who controls was signed out as idle");
    assert!(!app.sessions.web_alive(&token_hash(&watching)), "watching counted as activity");
    assert_eq!(kicked(&mut b).await, "signed out or access removed");
    assert!(app.kvm.controller().is_some(), "control goes on");

    app.sessions.set_timings(Duration::from_secs(100_000), IDLE);
    send(&mut a, key("KeyA")).await;
    app.sessions.advance_clock(Duration::from_secs(3600));
    send(&mut a, key("KeyC")).await;
    assert_eq!(kicked(&mut a).await, "signed out or access removed", "the absolute limit stays");
}

/// Typing in the web terminal is activity. Its output, its size and what the
/// terminal answers by itself are not.
#[cfg(unix)]
#[tokio::test]
async fn typing_in_the_terminal_is_activity() {
    let _one = crate::terminal::SLOT_TESTS.lock().await;
    let dir = crate::testtmp::dir("streams-term");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let l = tokio::net::UnixListener::bind(dir.join("n.sock")).unwrap();
    tokio::spawn(async move {
        let mut s = BufReader::new(l.accept().await.unwrap().0);
        s.read_line(&mut String::new()).await.unwrap();
        s.write_all(b"{\"ok\":true}\n").await.unwrap();
        tokio::io::copy(&mut s, &mut tokio::io::sink()).await.unwrap();
    });
    let mut cfg = Config::default();
    cfg.network.netd_socket = dir.join("n.sock").to_string_lossy().into_owned();
    let (app, _rx) = test_app_with(cfg);
    app.db.set_setting("terminal.enabled", "1").unwrap();
    app.db.set_setting("terminal.user", "pi").unwrap();
    app.sessions.freeze_clock();
    app.sessions.set_timings(IDLE, IDLE);
    let web = web(&app);
    app.sessions.elevate(&web).unwrap();
    let addr = serve(app.clone()).await;
    let mut w = tokio_tungstenite::connect_async(format!("ws://{addr}/api/terminal/ws")).await.unwrap().0;
    let token = app.sessions.issue_terminal(user_id(&app, "admin"), &web).unwrap();
    w.send(Message::Text(json!({ "token": token }).to_string().into())).await.unwrap();
    eventually("the terminal is open", 5, || app.db.audit_list(0, None, "").unwrap().iter().any(|e| e.action == "terminal.open")).await;
    for _ in 0..3 {
        app.sessions.advance_clock(IDLE / 2);
        w.send(Message::Binary(b"l".to_vec().into())).await.unwrap();
        tokio::time::sleep(RENEW).await;
        assert!(app.sessions.web_alive(&token_hash(&web)), "the person who types was signed out as idle");
    }
    for _ in 0..2 {
        app.sessions.advance_clock(IDLE / 2);
        w.send(Message::Text(r#"{"resize":[90,30]}"#.into())).await.unwrap();
        w.send(Message::Binary(b"\x1b[12;40R".to_vec().into())).await.unwrap(); // the cursor position, asked for by a program
        tokio::time::sleep(RENEW).await;
    }
    assert!(!app.sessions.web_alive(&token_hash(&web)), "automatic messages counted as activity");
}

/// The next `kvm_state` and the `tune_options` after it.
async fn told(ws: &mut Ws, what: &str) -> (bool, bool, Option<String>, bool) {
    let mut state = None;
    until(ws, what, |c| match c {
        Control::KvmState { available, you, note, .. } => {
            state = Some((available, you, note));
            None
        }
        Control::TuneOptions { mouse, .. } => state.take().map(|(available, you, note)| (available, you, note, mouse)),
        _ => None,
    })
    .await
}

/// A viewer learns within the 5 s check that its remote-control permission
/// was given or taken away.
#[tokio::test]
async fn a_viewer_is_told_when_its_control_permission_changes() {
    let (app, _dir) = kvm_app("perm");
    let addr = serve(app.clone()).await;
    let t = device_token(&app, "laptop").await;
    let mut ws = authed(addr, &t).await;
    let id = user_id(&app, "viewer");

    app.db.set_role(id, "admin").unwrap();
    let (available, you, note, _) = told(&mut ws, "told about the permission").await;
    assert!(available && !you, "{note:?}");
    send(&mut ws, Control::KvmTake).await;
    let (_, you, _, mouse) = told(&mut ws, "in control").await;
    assert!(you && mouse);

    app.db.set_role(id, "viewer").unwrap();
    let (available, you, note, mouse) = told(&mut ws, "told about the removal").await;
    assert!(!available && !you && !mouse);
    assert_eq!(note.as_deref(), Some("you do not have the remote-control permission"));
    assert!(app.kvm.controller().is_none());
}

// --------------------------------------------------------------- playback

/// A new playback stops the old one and releases what it held, once. The old
/// one does not touch the keys of the new one.
#[tokio::test]
async fn a_stopped_playback_leaves_the_keys_of_the_new_one_alone() {
    use crate::kvm::typing::{Step, play};
    let (app, dir) = kvm_app("playback");
    app.kvm.take(&app, 7, "admin", "10.0.0.9").unwrap();
    let step = |code: &'static str, down| Step::Key { code: code.into(), down };
    play(app.clone(), 7, vec![step("ShiftLeft", true), Step::Wait(300), step("F5", true)], Duration::ZERO);
    eventually("the first playback holds Shift", 5, || keyboard(&dir).last() == Some(&[2, 0, 0, 0, 0, 0, 0, 0])).await;
    let before = keyboard(&dir).len();
    let keys = vec![step("ControlLeft", true), step("KeyA", true), step("KeyA", false), step("ControlLeft", false)];
    play(app.clone(), 7, keys, Duration::from_millis(400));
    tokio::time::sleep(Duration::from_millis(1700)).await;
    assert_eq!(
        keyboard(&dir)[before..],
        [[0; 8], [1, 0, 0, 0, 0, 0, 0, 0], [1, 0, 4, 0, 0, 0, 0, 0], [1, 0, 0, 0, 0, 0, 0, 0], [0; 8]],
        "Shift up, then Ctrl+A without a break"
    );
}

// -------------------------------------------------------------------- VNC

/// An app that stops reading in the middle of a picture is disconnected, so
/// that its place and remote control are free again.
#[cfg(feature = "vnc")]
#[tokio::test]
async fn a_vnc_app_that_stops_reading_is_disconnected() {
    let (app, _dir) = kvm_app("vnc");
    app.db.set_setting("vnc.enabled", "1").unwrap();
    let who = crate::vnc::sign_in(&app, "10.0.0.9", "admin", ADMIN_PW.as_str()).await.unwrap();
    let (mut ours, theirs) = tokio::io::duplex(4096);
    let mut task = {
        let app = app.clone();
        tokio::spawn(async move { crate::vnc::session(&app, theirs, &who).await })
    };
    ours.write_all(&[1]).await.unwrap();
    // SetEncodings with H.264 (50), then a request for the whole picture.
    ours.write_all(&[2, 0, 0, 1, 0, 0, 0, 50]).await.unwrap();
    ours.write_all(&[3, 0, 0, 0, 0, 0, 5, 0, 2, 0xd0]).await.unwrap();
    eventually("the app controls", 5, || app.kvm.controller().is_some()).await;
    let start = Instant::now();
    let end = loop {
        app.hub.publish_video(&[1; 100_000], true, true, 1, false);
        match tokio::time::timeout(Duration::from_millis(100), &mut task).await {
            Ok(end) => break end.unwrap(),
            Err(_) => assert!(start.elapsed() < Duration::from_secs(20), "the stalled app keeps its place"),
        }
    };
    assert_eq!(end, "the app stopped taking the picture");
    assert!(app.hub.viewers_json().is_empty() && app.kvm.controller().is_none());
}
