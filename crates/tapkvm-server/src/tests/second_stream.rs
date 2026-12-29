//! The second, lighter stream (1.6.0) over real WebSocket connections. The test sends the
//! pictures of both streams itself, in the place of the video program.

use super::stream::{authed, can, device_token, send, serve};
use super::*;
use futures_util::{SinkExt, StreamExt};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use tapkvm_proto::{Control, FrameHeader, MediaKind, VideoConfig, flags};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

fn cfg(width: u32, height: u32, fps: u32, bitrate_kbps: u32) -> VideoConfig {
    VideoConfig { codec: format!("avc1.{height}"), width, height, fps, bitrate_kbps, level: 0 }
}

/// 1080p60 and the light stream.
fn two_streams(app: &App) {
    app.hub.set_video_config(Some(cfg(1920, 1080, 60, 12_000)));
    app.hub.set_light_config(cfg(1280, 720, 30, 2000));
}

/// What a viewer gets, in order.
#[derive(Debug, PartialEq, Clone)]
enum Got {
    /// The width of a new configuration.
    Config(u32),
    /// A keyframe or not, with DISCONTINUITY or not, and its data.
    Video(bool, bool, String),
    Audio(String),
}
use Got::*;

async fn next<S: AsyncRead + AsyncWrite + Unpin>(ws: &mut WebSocketStream<S>) -> Got {
    loop {
        match tokio::time::timeout(Duration::from_secs(15), ws.next()).await.expect("timeout").expect("closed").unwrap() {
            Message::Binary(b) => {
                let (h, p) = FrameHeader::decode(&b).unwrap();
                let data = String::from_utf8_lossy(p).into_owned();
                return match h.kind {
                    MediaKind::Video => Video(h.is_keyframe(), h.flags & flags::DISCONTINUITY != 0, data),
                    _ => Audio(data),
                };
            }
            Message::Text(t) => {
                if let Ok(Control::Config { video: Some(v), .. }) = Control::from_json(&t) {
                    return Config(v.width);
                }
            }
            _ => {}
        }
    }
}

fn key(s: &str) -> Got {
    Video(true, true, s.into())
}
fn viewer(app: &App, name: &str) -> serde_json::Value {
    app.hub.viewers_json().into_iter().find(|v| v["device_name"] == name).unwrap_or_default()
}

/// An app that says that it cannot play 1080p60, and one that says nothing (1.5.1): they get
/// the light stream from its last keyframe, with its configuration before it. The third
/// viewer keeps the main stream, and it loses nothing.
#[tokio::test]
async fn weak_and_silent_viewers_get_the_light_stream() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    two_streams(&app);
    let mut good = authed(addr, &device_token(&app, "pc").await).await;
    send(&mut good, can(3840, 2160, 60)).await;
    eventually("it said it", 5, || !viewer(&app, "pc")["decoder"].is_null()).await;
    app.hub.publish_video(b"M1", true, true, 1, false);
    app.hub.publish_light(b"L1", true, true, 1, false);
    app.hub.publish_light(b"l2", false, false, 1, false);
    let mut weak = authed(addr, &device_token(&app, "tablet").await).await;
    send(&mut weak, can(1280, 720, 60)).await;
    let mut silent = authed(addr, &device_token(&app, "old").await).await;
    for ws in [&mut weak, &mut silent] {
        assert_eq!(next(ws).await, Config(1280));
        assert_eq!(next(ws).await, key("L1"));
        assert_eq!(next(ws).await, Video(false, false, "l2".into()));
    }
    for (name, why) in [("tablet", "decoder"), ("old", "silent")] {
        eventually("the list shows it", 5, || viewer(&app, name)["stream"] == "light").await;
        assert_eq!(viewer(&app, name)["stream_reason"], why);
    }
    app.hub.publish_audio(b"a", 1);
    app.hub.publish_video(b"m2", false, false, 1, false);
    app.hub.publish_light(b"L3", true, true, 1, false);
    assert_eq!(next(&mut good).await, Video(true, false, "M1".into()));
    assert_eq!(next(&mut good).await, Audio("a".into()));
    assert_eq!(next(&mut good).await, Video(false, false, "m2".into()));
    for ws in [&mut weak, &mut silent] {
        assert_eq!(next(ws).await, Audio("a".into()));
        assert_eq!(next(ws).await, Video(true, false, "L3".into()), "no second break");
    }
    assert_eq!((viewer(&app, "pc")["stream"].clone(), viewer(&app, "pc")["stream_reason"].is_null()), ("main".into(), true));
}

/// Back to the main stream: only at a keyframe, with its configuration before it, and no
/// sound is lost or comes twice.
#[tokio::test]
async fn the_way_back_is_at_a_keyframe_and_keeps_the_sound() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    two_streams(&app);
    app.hub.publish_video(b"M1", true, true, 1, false);
    app.hub.publish_light(b"L1", true, true, 1, false);
    let mut ws = authed(addr, &device_token(&app, "tablet").await).await;
    send(&mut ws, can(1280, 720, 60)).await;
    assert_eq!((next(&mut ws).await, next(&mut ws).await), (Config(1280), key("L1")));
    send(&mut ws, can(1920, 1080, 60)).await;
    // It can play it now. After the stable time it waits for the keyframe.
    eventually("it needs the light stream no longer", 10, || viewer(&app, "tablet")["stream_reason"].is_null()).await;
    app.hub.publish_audio(b"a1", 1);
    app.hub.publish_video(b"m2", false, false, 1, false);
    app.hub.publish_light(b"l2", false, false, 1, false);
    app.hub.publish_audio(b"a2", 1);
    for want in [Audio("a1".into()), Video(false, false, "l2".into()), Audio("a2".into())] {
        assert_eq!(next(&mut ws).await, want);
    }
    assert_eq!(viewer(&app, "tablet")["stream"], "light");
    app.hub.publish_audio(b"a3", 1);
    app.hub.publish_video(b"M3", true, true, 1, false);
    app.hub.publish_audio(b"a4", 1);
    app.hub.publish_light(b"L3", true, true, 1, false);
    let mut got = vec![];
    while got.last() != Some(&key("M3")) {
        got.push(next(&mut ws).await);
    }
    app.hub.publish_video(b"m4", false, false, 1, false);
    app.hub.publish_audio(b"a5", 1);
    while got.last() != Some(&Audio("a5".into())) {
        got.push(next(&mut ws).await);
    }
    let sound: Vec<_> = got.iter().filter(|g| matches!(g, Audio(_))).cloned().collect();
    assert_eq!(sound, ["a3", "a4", "a5"].map(|a| Audio(a.into())), "{got:?}");
    let at = got.iter().position(|g| *g == key("M3")).unwrap_or_else(|| panic!("{got:?}"));
    assert_eq!(got[at - 1], Config(1920), "{got:?}");
    assert!(got[at..].contains(&Video(false, false, "m4".into())), "{got:?}");
    assert!(!got[at..].iter().any(|g| matches!(g, Video(_, _, d) if d == "L3")), "{got:?}");
    assert_eq!(viewer(&app, "tablet")["stream"], "main");
}

/// The light stream ends (the encoder failed): its viewers go to the main stream, and wait
/// there until it is small enough for them.
#[tokio::test]
async fn without_the_light_stream_everybody_gets_the_main_one() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    two_streams(&app);
    app.hub.publish_video(b"M1", true, true, 1, false);
    app.hub.publish_light(b"L1", true, true, 1, false);
    let mut ws = authed(addr, &device_token(&app, "tablet").await).await;
    send(&mut ws, can(1280, 720, 60)).await;
    assert_eq!((next(&mut ws).await, next(&mut ws).await), (Config(1280), key("L1")));
    app.hub.clear_gop();
    app.hub.stop_light();
    app.hub.set_video_config(Some(cfg(1920, 1080, 30, 6000)));
    app.hub.publish_video(b"M2", true, true, 2, true);
    let mut got = vec![];
    while got.last() != Some(&key("M2")) {
        got.push(next(&mut ws).await);
    }
    assert_eq!(got[got.len() - 2], Config(1920), "{got:?}");
    assert!(got.iter().all(|g| !matches!(g, Video(..)) || *g == key("M2")), "{got:?}");
    eventually("the list shows it", 5, || viewer(&app, "tablet")["stream"] == "main").await;
}

/// A new configuration of the main stream is not for a viewer of the light one.
#[tokio::test]
async fn a_viewer_of_the_light_stream_keeps_its_configuration() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    two_streams(&app);
    app.hub.publish_light(b"L1", true, true, 1, false);
    let mut ws = authed(addr, &device_token(&app, "tablet").await).await;
    send(&mut ws, can(1280, 720, 60)).await;
    app.hub.publish_video(b"M1", true, true, 1, false);
    assert_eq!((next(&mut ws).await, next(&mut ws).await), (Config(1280), key("L1")));
    app.hub.set_video_config(Some(cfg(2560, 1440, 60, 18_000)));
    app.hub.set_audio_config(Some(tapkvm_proto::AudioConfig { codec: "opus".into(), sample_rate: 48_000, channels: 2 }));
    app.hub.publish_light(b"l2", false, false, 1, false);
    let mut got = vec![];
    while got.last() != Some(&Video(false, false, "l2".into())) {
        got.push(next(&mut ws).await);
    }
    assert!(got[..got.len() - 1].iter().all(|g| *g == Config(1280)), "{got:?}");
    // The light stream itself changes: before its next keyframe.
    app.hub.set_light_config(cfg(1280, 800, 30, 2000));
    app.hub.publish_light(b"l3", false, false, 1, false);
    app.hub.set_light_config(cfg(1024, 768, 30, 2000));
    app.hub.publish_light(b"L4", true, true, 1, true);
    for want in [Video(false, false, "l3".into()), Config(1024), key("L4")] {
        // The change of the sound can come late: it repeats the configuration.
        let mut g = next(&mut ws).await;
        while g == Config(1280) {
            g = next(&mut ws).await;
        }
        assert_eq!(g, want);
    }
}

/// 30 pictures of 400 KB each second on the main stream fill the buffers of a connection at
/// once. The task ends with the number of pictures.
fn heavy(app: &Arc<App>) -> (Arc<std::sync::atomic::AtomicBool>, tokio::task::JoinHandle<u32>) {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (a, s) = (app.clone(), stop.clone());
    let video = tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(33));
        let mut n = 0u32;
        while !s.load(Ordering::Relaxed) {
            tick.tick().await;
            let k = n.is_multiple_of(15);
            a.hub.publish_video(&vec![if k { b'M' } else { b'm' }; 400_000], k, k, 1, false);
            a.hub.publish_light(if k { b"L" } else { b"l" }, k, k, 1, false);
            n += 1;
        }
        n
    });
    (stop, video)
}

/// A viewer that reads too slowly for some seconds gets the light stream, with somebody else on
/// the main one. The other viewer gets each picture.
#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_that_reads_too_slowly_gets_the_light_stream() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    two_streams(&app);
    let mut good = authed(addr, &device_token(&app, "pc").await).await;
    let mut slow = authed(addr, &device_token(&app, "phone").await).await;
    for ws in [&mut good, &mut slow] {
        send(ws, can(1920, 1080, 60)).await;
    }
    eventually("both said it", 5, || app.hub.viewers_json().iter().all(|v| !v["decoder"].is_null())).await;
    let (stop, video) = heavy(&app);
    let reader = tokio::spawn(async move {
        let mut n = 0;
        while let Ok(Some(Ok(m))) = tokio::time::timeout(Duration::from_secs(2), good.next()).await {
            n += u32::from(matches!(m, Message::Binary(_)));
        }
        n
    });
    let end = Instant::now() + Duration::from_secs(20);
    let mut before = None;
    loop {
        assert!(Instant::now() < end, "{}", viewer(&app, "phone"));
        // Slowly: less than the main stream needs, more than enough for the light one.
        let g = next(&mut slow).await;
        match &g {
            Video(k, d, data) if data.starts_with(['L', 'l']) => {
                assert_eq!((*k, *d, before), (true, true, Some(Config(1280))), "at a keyframe, with its configuration");
                break;
            }
            Video(..) => tokio::time::sleep(Duration::from_millis(100)).await,
            _ => {}
        }
        before = Some(g);
    }
    assert_eq!(viewer(&app, "phone")["stream_reason"], "slow");
    eventually("it keeps up now", 10, || viewer(&app, "phone")["lagging"] == false && viewer(&app, "phone")["stream"] == "light").await;
    assert_eq!(viewer(&app, "pc")["stream"], "main");
    assert_eq!(viewer(&app, "pc")["skipped"], 0);
    stop.store(true, Ordering::Relaxed);
    let sent = video.await.unwrap();
    assert_eq!(reader.await.unwrap(), sent, "the other viewer got each picture");
}

/// Too slow for 12 Mbit/s: when the main stream becomes smaller, the viewer gets it at once, and
/// not after a wait of 30 seconds.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_viewer_gets_a_smaller_main_stream_at_once() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    two_streams(&app);
    let mut good = authed(addr, &device_token(&app, "pc").await).await;
    let mut slow = authed(addr, &device_token(&app, "phone").await).await;
    for ws in [&mut good, &mut slow] {
        send(ws, can(1920, 1080, 60)).await;
    }
    eventually("both said it", 5, || app.hub.viewers_json().iter().all(|v| !v["decoder"].is_null())).await;
    let (stop, video) = heavy(&app);
    tokio::spawn(async move { while let Some(Ok(_)) = good.next().await {} });
    let end = Instant::now() + Duration::from_secs(20);
    while viewer(&app, "phone")["stream"] != "light" {
        assert!(Instant::now() < end, "{}", viewer(&app, "phone"));
        next(&mut slow).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    app.hub.set_video_config(Some(cfg(1920, 1080, 30, 6000)));
    tokio::spawn(async move { while let Some(Ok(_)) = slow.next().await {} });
    eventually("the main stream", 10, || viewer(&app, "phone")["stream"] == "main").await;
    stop.store(true, Ordering::Relaxed);
    video.await.unwrap();
}

/// The way back of a slow viewer after its wait: not while the others would get a smaller
/// picture for it. With room, and also when nobody else follows the main stream, it goes back.
#[tokio::test]
async fn a_slow_viewer_goes_back_only_with_room() {
    for (budget, room) in [(16_000, false), (100_000, true)] {
        let (app, _rx) = test_app();
        let addr = serve(app.clone()).await;
        two_streams(&app);
        {
            let mut q = app.quality.lock().unwrap();
            q.cfg.budget_kbps = budget;
            let l = |width, height, fps, bitrate_kbps| crate::quality::Level { width, height, fps, bitrate_kbps };
            q.set_ladder(vec![l(1920, 1080, 60, 12_000), l(1920, 1080, 30, 6000), l(1280, 720, 30, 3000), l(1280, 720, 30, 2000)]);
        }
        let mut good = authed(addr, &device_token(&app, "pc").await).await;
        let slow = authed(addr, &device_token(&app, "phone").await).await;
        send(&mut good, can(1920, 1080, 60)).await;
        eventually("the PC said it", 5, || !viewer(&app, "pc")["decoder"].is_null()).await;
        let id = viewer(&app, "phone")["id"].as_u64().unwrap();
        app.hub.note_decoder(id, &crate::quality::Decoder::new("x", true, 1920, 1080, 60));
        app.hub.note_need(id, Some(crate::viewer_stream::Why::Slow));
        let may = || crate::stream::may_return(&app, id);
        assert_eq!(may(), room, "{budget}");
        assert_eq!(viewer(&app, "phone")["stream_reason"].is_null(), room);
        app.hub.note_need(id, Some(crate::viewer_stream::Why::Slow));
        drop(good);
        eventually("the PC left", 5, || app.hub.viewer_count() == 1).await;
        assert!(may());
        drop(slow);
    }
}

/// The same over a real connection: the wait of 30 s ends, and the viewer still stays on the
/// light stream. The admin gives more budget, and it goes back.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_viewer_stays_on_the_light_stream_until_there_is_room() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    two_streams(&app);
    let l = |width, height, fps, bitrate_kbps| crate::quality::Level { width, height, fps, bitrate_kbps };
    app.quality.lock().unwrap().set_ladder(vec![l(1920, 1080, 60, 12_000), l(1280, 720, 30, 2000)]);
    let mut good = authed(addr, &device_token(&app, "pc").await).await;
    let mut slow = authed(addr, &device_token(&app, "phone").await).await;
    for ws in [&mut good, &mut slow] {
        send(ws, can(1920, 1080, 60)).await;
    }
    eventually("both said it", 5, || app.hub.viewers_json().iter().all(|v| !v["decoder"].is_null())).await;
    let (stop, video) = heavy(&app);
    // The server ends a connection that says nothing for 30 seconds.
    let alive = || Message::Text(Control::Ping { t: 1 }.to_json().into());
    tokio::spawn(async move {
        let mut said = Instant::now();
        while let Some(Ok(_)) = good.next().await {
            if said.elapsed() > Duration::from_secs(5) {
                said = Instant::now();
                good.send(alive()).await.unwrap();
            }
        }
    });
    let end = Instant::now() + Duration::from_secs(20);
    while viewer(&app, "phone")["stream"] != "light" {
        assert!(Instant::now() < end, "{}", viewer(&app, "phone"));
        next(&mut slow).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // From here on it reads as fast as it can. The wait counts from its last delay.
    let (mut calm, mut said) = (None, Instant::now());
    while calm.is_none_or(|t: Instant| t.elapsed() < Duration::from_secs(33)) {
        next(&mut slow).await;
        if said.elapsed() > Duration::from_secs(5) {
            said = Instant::now();
            slow.send(alive()).await.unwrap();
        }
        let v = viewer(&app, "phone");
        assert_eq!((&v["stream"], &v["stream_reason"]), (&"light".into(), &"slow".into()));
        if v["lagging"] == false {
            calm.get_or_insert_with(Instant::now);
        } else {
            calm = None;
        }
    }
    app.quality.lock().unwrap().cfg.budget_kbps = 100_000;
    let end = Instant::now() + Duration::from_secs(10);
    while viewer(&app, "phone")["stream"] != "main" {
        assert!(Instant::now() < end, "{}", viewer(&app, "phone"));
        next(&mut slow).await;
    }
    stop.store(true, Ordering::Relaxed);
    video.await.unwrap();
}

/// Alone, a slow viewer stays on the main stream: that becomes smaller for it (quality.rs),
/// which gives it more than the light stream.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_viewer_that_is_alone_stays() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    two_streams(&app);
    let mut ws = authed(addr, &device_token(&app, "phone").await).await;
    send(&mut ws, can(1920, 1080, 60)).await;
    let (stop, video) = heavy(&app);
    // It reads slowly until it was behind for long enough.
    let end = Instant::now() + Duration::from_secs(20);
    while viewer(&app, "phone")["stream_reason"] != "slow" {
        assert!(Instant::now() < end, "{}", viewer(&app, "phone"));
        next(&mut ws).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    for _ in 0..20 {
        if let Video(_, _, data) = next(&mut ws).await {
            assert!(data.starts_with(['M', 'm']), "{}", &data[..1]);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(viewer(&app, "phone")["stream"], "main");
    stop.store(true, Ordering::Relaxed);
    video.await.unwrap();
}

/// A recording and Home Assistant's camera path get the main stream, also while an app gets
/// the light one.
#[tokio::test]
async fn a_recording_and_the_camera_path_keep_the_main_stream() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    two_streams(&app);
    // SPS, PPS and a slice of 600 equal bytes.
    let frame = |fill: u8| {
        let mut f = vec![0, 0, 0, 1, 0x67, 0x64, 0, 0x28, 0xac, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, 0, 0, 0, 1, 0x65];
        f.resize(f.len() + 600, fill);
        f
    };
    // In memory: a recording on a system disk that wears needs the consent of an admin.
    let dir = crate::app::runtime_dir().join(format!("two-recording-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    crate::recording::start(&app, dir.clone(), None, 30).unwrap();
    let mut camera = super::streams::rtsp_play(&app).await;
    let mut weak = authed(addr, &device_token(&app, "tv").await).await;
    send(&mut weak, can(1920, 1080, 30)).await;
    let video = {
        let app = app.clone();
        tokio::spawn(async move {
            loop {
                app.hub.publish_light(&frame(0xbb), true, true, 1, false);
                app.hub.publish_video(&frame(0xaa), true, true, 1, false);
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
    };
    eventually("both watch, one the light stream", 5, || app.hub.viewer_count() == 2 && viewer(&app, "tv")["stream"] == "light").await;
    let has = |data: &[u8], b: u8| data.windows(100).any(|w| w == [b; 100]);
    while !matches!(next(&mut weak).await, Video(_, _, d) if d.len() > 600) {}
    assert_eq!(viewer(&app, "Home Assistant")["stream"], "main");
    // The camera path waits for a main stream that each decoder can play.
    app.hub.set_video_config(Some(cfg(1920, 1080, 30, 6000)));
    let (mut got, mut buf) = (vec![], [0; 4096]);
    while got.len() < 20_000 {
        let n = tokio::time::timeout(Duration::from_secs(5), camera.read(&mut buf)).await.expect("the camera path").unwrap();
        assert!(n > 0, "closed");
        got.extend_from_slice(&buf[..n]);
    }
    assert!(has(&got, 0xaa) && !has(&got, 0xbb), "the camera path");
    app.recorder.stop();
    eventually("recording stopped", 5, || !app.recorder.status.lock().unwrap().active).await;
    video.abort();
    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| std::fs::read(e.unwrap().path()).unwrap()).collect();
    assert!(files.iter().any(|f| has(f, 0xaa)) && !files.iter().any(|f| has(f, 0xbb)), "the recording");
    let _ = std::fs::remove_dir_all(dir);
}

/// An app through the Cloudflare tunnel, as cloudflared brings it: a WebSocket of the relay,
/// with the TLS of the box in it, and in that the stream.
async fn through_the_tunnel(app: &Arc<App>, name: &str, says: Control) -> WebSocketStream<crate::tunnel::tests::AppTls> {
    use crate::tunnel::tests::{active_tls, dial, listener};
    let fp = active_tls();
    app.db.set_setting(crate::tunnel::KEY_ENABLED, "1").unwrap();
    let tls = dial(listener(app.clone()).await, Some("203.0.113.66"), &fp).await.unwrap();
    let mut ws = tokio_tungstenite::client_async("ws://kvm.example.com/api/stream", tls).await.unwrap().0;
    let token = device_token(app, name).await;
    for c in [Control::Auth { token }, says] {
        ws.send(Message::Text(c.to_json().into())).await.unwrap();
    }
    ws
}

/// The same through the tunnel (`viewer_stream.rs`: there with the first delay).
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_viewer_through_the_tunnel_gets_the_light_stream() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    two_streams(&app);
    let mut good = authed(addr, &device_token(&app, "pc").await).await;
    send(&mut good, can(1920, 1080, 60)).await;
    let mut far = through_the_tunnel(&app, "phone", can(1920, 1080, 60)).await;
    eventually("both said it", 5, || app.hub.viewer_count() == 2 && app.hub.viewers_json().iter().all(|v| !v["decoder"].is_null())).await;
    assert_eq!(viewer(&app, "phone")["ip"], "203.0.113.66");
    let (stop, video) = heavy(&app);
    tokio::spawn(async move { while let Some(Ok(_)) = good.next().await {} });
    let end = Instant::now() + Duration::from_secs(20);
    let mut before = None;
    loop {
        assert!(Instant::now() < end, "{}", viewer(&app, "phone"));
        let g = next(&mut far).await;
        match &g {
            Video(k, d, data) if data.starts_with(['L', 'l']) => {
                assert_eq!((*k, *d, before), (true, true, Some(Config(1280))));
                break;
            }
            Video(..) => tokio::time::sleep(Duration::from_millis(100)).await,
            _ => {}
        }
        before = Some(g);
    }
    assert_eq!((viewer(&app, "phone")["stream"].clone(), viewer(&app, "pc")["stream"].clone()), ("light".into(), "main".into()));
    stop.store(true, Ordering::Relaxed);
    video.await.unwrap();
}

/// What one client of the real test got.
#[derive(Default)]
struct Seen {
    /// (second, the width of the picture, pictures, bytes)
    seconds: Vec<(u64, u32, u32, usize)>,
    /// (time in ms, the new width, was it a keyframe with DISCONTINUITY and its configuration)
    changes: Vec<(u128, u32, bool)>,
    /// The longest time between two pictures (ms).
    gap: u128,
}

/// A client that reads at most `kbps`, until `end`. A new decoder starts at each change, so
/// each part is a video of its own in `<dir>/<name>-<n>.h264`.
async fn real_client<S: AsyncRead + AsyncWrite + Unpin>(
    mut ws: WebSocketStream<S>,
    kbps: Option<u32>,
    begin: Instant,
    end: Instant,
    main: u32,
    file: PathBuf,
) -> Seen {
    let mut s = Seen::default();
    // The sign-in read the first configuration already.
    let (mut said, mut width, mut parts, mut last) = (main, main, 0u32, None::<Instant>);
    let part = |n: u32| std::io::BufWriter::new(std::fs::File::create(file.with_extension(format!("{n}.h264"))).unwrap());
    let mut out = part(0);
    let mut free = Instant::now();
    while Instant::now() < end {
        let m = match tokio::time::timeout(Duration::from_secs(5), ws.next()).await {
            Ok(Some(Ok(m))) => m,
            other => panic!("{}: the stream ended: {other:?}", file.display()),
        };
        if let Some(k) = kbps {
            free = free.max(Instant::now()) + Duration::from_micros(m.len() as u64 * 8000 / u64::from(k));
            tokio::time::sleep_until(free.into()).await;
        }
        match m {
            Message::Text(t) => match Control::from_json(&t) {
                Ok(Control::Config { video: Some(v), .. }) => said = v.width,
                Ok(Control::Ping { t }) => ws.send(Message::Text(Control::Pong { t }.to_json().into())).await.unwrap(),
                _ => {}
            },
            Message::Binary(b) => {
                let (h, data) = FrameHeader::decode(&b).unwrap();
                if h.kind != MediaKind::Video {
                    continue;
                }
                if let Some(l) = last.replace(Instant::now()) {
                    s.gap = s.gap.max(l.elapsed().as_millis());
                }
                if h.flags & flags::DISCONTINUITY != 0 {
                    s.changes.push((begin.elapsed().as_millis(), said, h.is_keyframe()));
                    width = said;
                    if s.changes.len() > 1 {
                        parts += 1;
                        out = part(parts);
                    }
                }
                out.write_all(data).unwrap();
                let sec = begin.elapsed().as_secs();
                match s.seconds.last_mut() {
                    Some(x) if x.0 == sec && x.1 == width => (x.2, x.3) = (x.2 + 1, x.3 + data.len()),
                    _ => s.seconds.push((sec, width, 1, data.len())),
                }
            }
            _ => {}
        }
    }
    s
}

/// Two streams with the GStreamer and the encoder of this PC, and four real clients: a good
/// one, one that cannot play the main stream, one that reads slowly, and a slow one through
/// the tunnel. `TAPKVM_REAL_DIR` gets what each one received, to look at with ffmpeg.
///
/// `TAPKVM_REAL_DIR=/tmp/two cargo test -p tapkvm-server --lib -- --ignored --nocapture two_streams_on_a_real_encoder`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs GStreamer and a fast encoder"]
async fn two_streams_on_a_real_encoder() {
    use std::os::unix::fs::PermissionsExt;
    // The full run starts the ignored tests too (scripts/check.sh).
    let Ok(dir) = std::env::var("TAPKVM_REAL_DIR").map(PathBuf::from) else {
        eprintln!("skipped: TAPKVM_REAL_DIR names no folder");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    // Why the server changes something is in its log.
    let _ = tracing_subscriber::fmt().with_max_level(tracing::Level::INFO).with_test_writer().try_init();
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.into());
    let (only, budget) = (env("TAPKVM_REAL_ONLY", ""), env("TAPKVM_REAL_BUDGET", "150000"));
    let secs = std::env::var("TAPKVM_REAL_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    // The usual test picture needs almost no bits. This one has an area of noise, and is
    // made faster than a picture that is noise only.
    for (name, text) in
        [("gst-launch-1.0", "exec gst-launch-1.0 \"${@/pattern=ball/pattern=smpte}\""), ("gst-inspect-1.0", "exec gst-inspect-1.0 \"$@\"")]
    {
        std::fs::write(dir.join(name), format!("#!/bin/bash\n{text}\n")).unwrap();
        std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    for (label, width, height, fps) in [("1080p60", 1920, 1080, 60), ("1440p60", 2560, 1440, 60), ("4K30", 3840, 2160, 30)] {
        if !only.is_empty() && only != label {
            continue;
        }
        let mut cfg = crate::config::Config::default();
        cfg.network.netd_socket.clear();
        cfg.video.backend = "test".into();
        cfg.video.gst_launch = dir.join("gst-launch-1.0").to_string_lossy().into_owned();
        (cfg.video.width, cfg.video.height, cfg.video.fps) = (width, height, fps);
        cfg.quality.budget_kbps = budget.parse().unwrap();
        let (mut app, rx) = test_app_with(cfg);
        Arc::get_mut(&mut app).unwrap().encoders = crate::encoders::Encoders::real();
        tokio::spawn(crate::input::run(app.clone(), rx));
        tokio::spawn(crate::encoders::run(app.clone()));
        eventually("the encoder is measured and the main stream runs", 120, || {
            app.hub.main_level().is_some_and(|l| (l.height, l.fps) == (height, fps))
        })
        .await;
        let info = || app.input.lock().unwrap().clone();
        println!("== {label}: {} {:?}, restarts {}", info().encoder, info().output, info().restarts);
        let addr = serve(app.clone()).await;
        let (begin, end) = (Instant::now(), Instant::now() + Duration::from_secs(secs));
        let best = || can(3840, 2160, 60);
        let mut good = authed(addr, &device_token(&app, "good").await).await;
        send(&mut good, best()).await;
        let file = |n: &str| dir.join(format!("{label}-{n}"));
        let mut all = vec![("good", tokio::spawn(real_client(good, None, begin, end, width, file("good"))))];
        tokio::time::sleep(Duration::from_secs(3)).await;
        let before = info().restarts;
        let mut weak = authed(addr, &device_token(&app, "weak").await).await;
        send(&mut weak, can(1920, 1080, 30)).await;
        all.push(("weak", tokio::spawn(real_client(weak, None, begin, end, width, file("weak")))));
        let asked = Instant::now();
        eventually("the light stream", 20, || viewer(&app, "weak")["stream"] == "light").await;
        println!("   light stream after {} ms, restarts {before} -> {}", asked.elapsed().as_millis(), info().restarts);
        let mut slow = authed(addr, &device_token(&app, "slow").await).await;
        send(&mut slow, best()).await;
        all.push(("slow", tokio::spawn(real_client(slow, Some(4000), begin, end, width, file("slow")))));
        let far = through_the_tunnel(&app, "tunnel", best()).await;
        all.push(("tunnel", tokio::spawn(real_client(far, Some(4000), begin, end, width, file("tunnel")))));
        for name in ["slow", "tunnel"] {
            eventually(name, 40, || viewer(&app, name)["stream"] == "light").await;
            println!("   {name}: on the light stream after {:.1} s", begin.elapsed().as_secs_f32());
        }
        let i = info();
        println!(
            "   {:?} + {:?}: {:.0} and {:.0} pictures a second, level {}",
            i.output,
            i.light,
            i.delivered_fps,
            i.light_fps,
            app.quality.lock().unwrap().level()
        );
        assert_eq!(app.quality.lock().unwrap().level(), 0, "no weak viewer lowers the main stream");
        for (name, task) in all {
            let s = task.await.unwrap();
            println!("   {name}: changes {:?}, longest gap {} ms", s.changes, s.gap);
            let line: Vec<_> = s.seconds.iter().map(|(t, w, n, b)| format!("{t}:{w}/{n}/{}k", b * 8 / 1000)).collect();
            println!("      {}", line.join(" "));
            assert!(s.changes.iter().all(|c| c.2), "each change is at a keyframe");
        }
        let _ = app.sup_tx.send(crate::app::SupervisorCmd::Restart).await;
        assert_eq!(info().failures, 0);
    }
}
