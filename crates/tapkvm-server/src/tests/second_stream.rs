//! The second, lighter stream (1.6.0) over real WebSocket connections. The test sends the
//! pictures of both streams itself, in the place of the video program.

use super::stream::{Ws, authed, can, device_token, send, serve};
use super::*;
use futures_util::StreamExt;
use std::sync::atomic::Ordering;
use tapkvm_proto::{Control, FrameHeader, MediaKind, VideoConfig, flags};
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

async fn next(ws: &mut Ws) -> Got {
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
