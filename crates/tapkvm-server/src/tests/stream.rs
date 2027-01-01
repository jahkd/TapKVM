//! The viewer WebSocket over a real TCP socket (plain ws; TLS is axum-server's job).

use super::perms::web;
use super::*;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tapkvm_proto::{Control, FrameHeader, MediaKind};
use tokio_tungstenite::tungstenite::Message;

pub(super) type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub(super) async fn serve(app: Arc<App>) -> SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let r = crate::api::router(app);
    tokio::spawn(async move {
        axum::serve(l, r.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
    });
    addr
}

pub(super) async fn connect(addr: SocketAddr) -> Ws {
    tokio_tungstenite::connect_async(format!("ws://{addr}/api/stream")).await.unwrap().0
}

/// Next text message as a Control, skipping binary frames and the server's
/// keep-alive pings (real clients answer those in the background).
pub(super) async fn next_ctl(ws: &mut Ws) -> Control {
    loop {
        let m = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("timeout").expect("closed").unwrap();
        if let Message::Text(t) = m {
            match Control::from_json(&t).unwrap() {
                Control::Ping { .. } => continue,
                c => return c,
            }
        }
    }
}

async fn next_bin(ws: &mut Ws) -> Vec<u8> {
    loop {
        let m = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("timeout").expect("closed").unwrap();
        if let Message::Binary(b) = m {
            return b.to_vec();
        }
    }
}

pub(super) async fn send(ws: &mut Ws, c: Control) {
    ws.send(Message::Text(c.to_json().into())).await.unwrap();
}

pub(super) async fn device_token(app: &Arc<App>, name: &str) -> String {
    let mut h = Http::new(app);
    h.login_device("viewer", VIEWER_PW.as_str(), name).await;
    h.bearer.unwrap()
}

/// hello -> auth -> auth_ok, config, status
pub(super) async fn authed(addr: SocketAddr, token: &str) -> Ws {
    let mut ws = connect(addr).await;
    assert!(matches!(next_ctl(&mut ws).await, Control::Hello { protocol: 1, .. }));
    send(&mut ws, Control::Auth { token: token.into() }).await;
    assert!(matches!(next_ctl(&mut ws).await, Control::AuthOk { .. }), "auth ok");
    assert!(matches!(next_ctl(&mut ws).await, Control::Config { .. }));
    assert!(matches!(next_ctl(&mut ws).await, Control::Status { .. }));
    ws
}

#[tokio::test]
async fn handshake_and_media_delivery() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let t = device_token(&app, "tv").await;
    // Frames published *before* connecting: the GOP from the last keyframe is replayed.
    app.hub.publish_video(b"old-p", false, false, 1, false);
    app.hub.publish_video(b"idr", true, true, 1, false);
    app.hub.publish_video(b"p1", false, false, 1, false);
    let mut ws = authed(addr, &t).await;
    let first = next_bin(&mut ws).await;
    let (h, p) = FrameHeader::decode(&first).unwrap();
    assert!(h.is_keyframe() && h.kind == MediaKind::Video);
    assert_eq!(p, b"idr");
    let second = next_bin(&mut ws).await;
    assert_eq!(FrameHeader::decode(&second).unwrap().1, b"p1");
    // Live audio follows.
    app.hub.publish_audio(b"opus", 1);
    let a = next_bin(&mut ws).await;
    let (ah, ap) = FrameHeader::decode(&a).unwrap();
    assert_eq!((ah.kind, ap), (MediaKind::Audio, &b"opus"[..]));
    // Viewer is registered and visible to the admin.
    assert_eq!(app.hub.viewer_count(), 1);
    assert_eq!(app.hub.viewers_json()[0]["device_name"], "tv");
}

#[tokio::test]
async fn invalid_token_and_web_cookie_are_rejected() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let mut ws = connect(addr).await;
    next_ctl(&mut ws).await;
    send(&mut ws, Control::Auth { token: "nope".into() }).await;
    assert!(matches!(next_ctl(&mut ws).await, Control::AuthError { .. }));
    // An admin *web* session token must not open the stream (browsers use stream tokens).
    let mut h = Http::new(&app);
    h.login_web("admin", ADMIN_PW.as_str(), None).await;
    let mut ws = connect(addr).await;
    next_ctl(&mut ws).await;
    send(&mut ws, Control::Auth { token: h.cookie.unwrap() }).await;
    assert!(matches!(next_ctl(&mut ws).await, Control::AuthError { .. }));
}

/// A client on a slow link that sent nothing in time was not refused: with `auth_error`, a
/// player would take its device for a removed one.
#[tokio::test]
async fn no_sign_in_in_time_closes_without_a_refusal() {
    let (app, _rx) = test_app();
    let mut ws = connect(serve(app).await).await;
    next_ctl(&mut ws).await;
    let end = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while let Some(Ok(m)) = futures_util::StreamExt::next(&mut ws).await {
            if let tokio_tungstenite::tungstenite::Message::Text(t) = m {
                panic!("said {t}");
            }
        }
    });
    end.await.expect("the connection is closed after 10 s");
}

#[tokio::test]
async fn harmless_messages_before_auth_are_tolerated() {
    // Regression: a client sending stats before auth was rejected (devlog 2026-12-01).
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let t = device_token(&app, "tv").await;
    let mut ws = connect(addr).await;
    send(&mut ws, Control::ClientStats { fps: 0.0, dropped: 0, buffer_ms: 0 }).await;
    send(&mut ws, Control::Ping { t: 1 }).await;
    next_ctl(&mut ws).await; // hello
    send(&mut ws, Control::Auth { token: t }).await;
    assert!(matches!(next_ctl(&mut ws).await, Control::AuthOk { .. }));
}

#[tokio::test]
async fn other_messages_before_auth_are_refused() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let mut ws = connect(addr).await;
    next_ctl(&mut ws).await;
    send(&mut ws, Control::RequestKeyframe).await;
    assert!(matches!(next_ctl(&mut ws).await, Control::AuthError { .. }));
}

#[tokio::test]
async fn stream_tokens_are_single_use() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let mut h = Http::new(&app);
    h.login_web("admin", ADMIN_PW.as_str(), None).await;
    let t = h.post("/api/session/stream-token", serde_json::json!({})).await.json["token"].as_str().unwrap().to_string();
    let _ws = authed(addr, &t).await;
    let mut ws2 = connect(addr).await;
    next_ctl(&mut ws2).await;
    send(&mut ws2, Control::Auth { token: t }).await;
    assert!(matches!(next_ctl(&mut ws2).await, Control::AuthError { .. }));
}

#[tokio::test]
async fn pings_are_answered_and_status_changes_pushed() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let t = device_token(&app, "tv").await;
    let mut ws = authed(addr, &t).await;
    while !matches!(next_ctl(&mut ws).await, Control::TuneOptions { .. }) {} // what it may change (D125) ends the greeting
    send(&mut ws, Control::Ping { t: 42 }).await;
    assert_eq!(next_ctl(&mut ws).await, Control::Pong { t: 42 });
    app.hub.update_status(|s| s.input = tapkvm_proto::InputState::Lost);
    match next_ctl(&mut ws).await {
        Control::Status { input, .. } => assert_eq!(input, tapkvm_proto::InputState::Lost),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn admin_kick_disconnects_and_unregisters() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let t = device_token(&app, "tv").await;
    let mut ws = authed(addr, &t).await;
    while !matches!(next_ctl(&mut ws).await, Control::TuneOptions { .. }) {} // what it may change (D125) ends the greeting
    let id = app.hub.viewers_json()[0]["id"].as_u64().unwrap();
    assert!(app.hub.kick(id));
    assert!(matches!(next_ctl(&mut ws).await, Control::Kicked { .. }));
    for _ in 0..50 {
        if app.hub.viewer_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(app.hub.viewer_count(), 0);
}

#[tokio::test]
async fn server_full_is_reported() {
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.server.max_viewers = 1;
    let (app, _rx) = test_app_with(cfg);
    let addr = serve(app.clone()).await;
    let t = device_token(&app, "a").await;
    let _first = authed(addr, &t).await;
    let t2 = device_token(&app, "b").await;
    let mut ws = connect(addr).await;
    next_ctl(&mut ws).await;
    send(&mut ws, Control::Auth { token: t2 }).await;
    match next_ctl(&mut ws).await {
        Control::Kicked { reason } => assert!(reason.contains("full")),
        other => panic!("{other:?}"),
    }
}

/// D266: the admin page sets the number of viewers. It counts from the next viewer on, without
/// a restart. A lower number sends nobody away.
#[tokio::test]
async fn the_page_sets_how_many_can_watch() {
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.server.max_viewers = 1;
    let (app, _rx) = test_app_with(cfg);
    let addr = serve(app.clone()).await;
    let admin = super::perms::elevated_admin(&app).await;
    let set = async |n: u32| {
        assert_eq!(admin.post("/api/settings", serde_json::json!({ "max_viewers": n })).await.status, axum::http::StatusCode::OK)
    };
    let refused = async |name: &str| {
        let t = device_token(&app, name).await;
        let mut ws = connect(addr).await;
        next_ctl(&mut ws).await;
        send(&mut ws, Control::Auth { token: t }).await;
        match next_ctl(&mut ws).await {
            Control::Kicked { reason } => reason,
            other => panic!("{other:?}"),
        }
    };
    let _a = authed(addr, &device_token(&app, "a").await).await;
    assert_eq!(refused("b").await, "server full (1 viewers)", "the config file counts until the page sets it");
    set(3).await;
    let _b = authed(addr, &device_token(&app, "b2").await).await;
    let _c = authed(addr, &device_token(&app, "c").await).await;
    assert_eq!(refused("d").await, "server full (3 viewers)");
    set(1).await;
    assert_eq!(app.hub.viewer_count(), 3, "those who watch stay");
    assert_eq!(refused("e").await, "server full (1 viewers)");
}

/// A viewer whose network dropped keeps its place until the box notices; the
/// same app reconnecting must not be refused because of its own dead
/// connections (seen on a Pi 3B: five dead ones filled all six places, D132).
#[tokio::test]
async fn a_reconnecting_app_takes_the_place_of_its_own_silent_connections() {
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.server.max_viewers = 2;
    let (app, _rx) = test_app_with(cfg);
    let addr = serve(app.clone()).await;
    let tv = device_token(&app, "tv").await;
    let mut dead1 = authed(addr, &tv).await;
    let mut dead2 = authed(addr, &tv).await;
    assert_eq!(app.hub.viewer_count(), 2);
    for v in app.hub.viewers_json() {
        app.hub.heard_ago(v["id"].as_u64().unwrap(), crate::hub::SILENT_GONE + Duration::from_secs(1));
    }
    // Full, but both are the same device's and silent: it comes back in.
    let mut back = authed(addr, &tv).await;
    let list = app.hub.viewers_json();
    assert_eq!(list.len(), 1, "{list:?}");
    // The dead ones are closed, without a message saying an admin did it.
    for ws in [&mut dead1, &mut dead2] {
        loop {
            match tokio::time::timeout(Duration::from_secs(3), ws.next()).await {
                Ok(Some(Ok(Message::Text(t)))) => assert!(!t.contains("kicked"), "{t}"),
                Ok(Some(Ok(Message::Close(_))) | None | Some(Err(_))) => break,
                Ok(Some(Ok(_))) => {}
                Err(_) => panic!("the replaced connection stayed open"),
            }
        }
    }
    // The new one works.
    while !matches!(next_ctl(&mut back).await, Control::TuneOptions { .. }) {}
    send(&mut back, Control::Ping { t: 7 }).await;
    loop {
        match next_ctl(&mut back).await {
            Control::Pong { t } => break assert_eq!(t, 7),
            Control::Status { viewers, .. } => assert!(viewers <= 2),
            c => panic!("{c:?}"),
        }
    }
    // A live viewer is never pushed out: another device is still refused when full.
    let tv2 = device_token(&app, "tv2").await;
    let _second = authed(addr, &tv2).await;
    let other = device_token(&app, "other").await;
    let mut ws = connect(addr).await;
    next_ctl(&mut ws).await;
    send(&mut ws, Control::Auth { token: other }).await;
    match next_ctl(&mut ws).await {
        Control::Kicked { reason } => assert!(reason.contains("full")),
        c => panic!("{c:?}"),
    }
}

#[tokio::test]
async fn slow_viewer_skips_to_next_keyframe_instead_of_lagging_forever() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let t = device_token(&app, "slow").await;
    let mut ws = authed(addr, &t).await;
    // Flood far more than the broadcast buffer (512) without reading.
    for i in 0..1500u32 {
        app.hub.publish_video(format!("p{i}").as_bytes(), false, false, 1, false);
    }
    app.hub.publish_video(b"KEY", true, true, 1, false);
    app.hub.publish_video(b"after-key", false, false, 1, false);
    let mut saw_key = false;
    for _ in 0..2000 {
        let b = next_bin(&mut ws).await;
        let (h, p) = FrameHeader::decode(&b).unwrap();
        if h.is_keyframe() {
            assert_eq!(p, b"KEY");
            saw_key = true;
            break;
        }
    }
    assert!(saw_key);
    let v = &app.hub.viewers_json()[0];
    assert!(v["skipped"].as_u64().unwrap() > 0, "{v}");
}

pub(super) async fn wait_kicked(ws: &mut Ws) -> String {
    for _ in 0..50 {
        match tokio::time::timeout(Duration::from_secs(3), next_ctl(ws)).await {
            Ok(Control::Kicked { reason }) => return reason,
            Ok(_) => continue,
            Err(_) => break,
        }
    }
    panic!("not kicked");
}

#[tokio::test]
async fn revoking_the_device_or_disabling_the_user_ends_live_streams() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let mut a = Http::new(&app);
    assert_eq!(a.login_web("admin", ADMIN_PW.as_str(), None).await.status, axum::http::StatusCode::OK);

    let t = device_token(&app, "tv").await;
    let mut ws = authed(addr, &t).await;
    let dev = app.db.list_devices().unwrap().into_iter().find(|d| d.name == "tv").unwrap();
    assert_eq!(a.post(&format!("/api/devices/{}/revoke", dev.id), serde_json::json!({})).await.status, axum::http::StatusCode::OK);
    wait_kicked(&mut ws).await;
    // The revoked token can't reconnect.
    let mut again = connect(addr).await;
    next_ctl(&mut again).await;
    send(&mut again, Control::Auth { token: t }).await;
    assert!(matches!(next_ctl(&mut again).await, Control::AuthError { .. }));

    // Disabling the user (elevation not needed for viewers) kicks their other devices too.
    let t2 = device_token(&app, "phone").await;
    let mut ws2 = authed(addr, &t2).await;
    let vid = app.db.user_by_name("viewer").unwrap().unwrap().id;
    assert_eq!(a.post(&format!("/api/users/{vid}"), serde_json::json!({ "disabled": true })).await.status, axum::http::StatusCode::OK);
    wait_kicked(&mut ws2).await;
}

/// D192: a signed-in app gets the box's private addresses, and the new ones at a change.
/// Nothing before the sign-in, nothing while the list is empty.
#[tokio::test]
async fn a_signed_in_app_gets_the_addresses_and_each_change() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let t = device_token(&app, "tv").await;
    // Empty list: no message.
    let mut early = authed(addr, &t).await;
    assert!(matches!(next_ctl(&mut early).await, Control::TuneOptions { .. }));

    let first = vec!["192.168.1.20:443".to_string(), "100.64.0.7:443".into()];
    app.addresses.list.send_replace(first.clone());
    assert_eq!(next_ctl(&mut early).await, Control::Addresses { addresses: first.clone() }, "a connected app hears of it");

    // Order: auth_ok, config, status, addresses, tune options.
    let mut ws = authed(addr, &t).await;
    assert_eq!(next_ctl(&mut ws).await, Control::Addresses { addresses: first });
    assert!(matches!(next_ctl(&mut ws).await, Control::TuneOptions { .. }));

    // Before the sign-in: only the greeting, also when the addresses change.
    let mut stranger = connect(addr).await;
    assert!(matches!(next_ctl(&mut stranger).await, Control::Hello { .. }));
    let next = vec!["192.168.1.35:443".to_string()];
    app.addresses.list.send_replace(next.clone());
    loop {
        match next_ctl(&mut ws).await {
            Control::Addresses { addresses } => break assert_eq!(addresses, next),
            Control::Status { .. } => {}
            c => panic!("{c:?}"),
        }
    }
    send(&mut stranger, Control::Auth { token: "nope".into() }).await;
    assert!(matches!(next_ctl(&mut stranger).await, Control::AuthError { .. }), "no address for a stranger");
}

/// The addresses are for the apps: the preview of the admin page does not get them.
#[tokio::test]
async fn the_browser_preview_gets_no_addresses() {
    let (app, _rx) = test_app();
    app.addresses.list.send_replace(vec!["192.168.1.20:443".into()]);
    let addr = serve(app.clone()).await;
    let mut h = Http::new(&app);
    h.login_web("viewer", VIEWER_PW.as_str(), None).await;
    let t = h.post("/api/session/stream-token", serde_json::json!({})).await.json["token"].as_str().map(String::from);
    let t = match t {
        Some(t) => t,
        None => {
            h.login_web("admin", ADMIN_PW.as_str(), None).await;
            h.post("/api/session/stream-token", serde_json::json!({})).await.json["token"].as_str().unwrap().to_string()
        }
    };
    let mut ws = authed(addr, &t).await;
    app.addresses.list.send_replace(vec!["192.168.1.35:443".into()]);
    send(&mut ws, Control::Ping { t: 9 }).await;
    loop {
        match next_ctl(&mut ws).await {
            Control::Pong { .. } => break,
            Control::Addresses { .. } => panic!("the browser got the addresses"),
            _ => {}
        }
    }
}

/// `/api/info` is public: it never has a private address (D192).
#[tokio::test]
async fn the_public_info_has_no_private_address() {
    let (app, _rx) = test_app();
    app.addresses.list.send_replace(vec!["192.168.1.20:443".into(), "[fd00::20]:443".into()]);
    let r = Http::new(&app).get("/api/info").await;
    assert_eq!(r.status, axum::http::StatusCode::OK);
    let body = String::from_utf8_lossy(&r.body).into_owned();
    assert!(!body.contains("192.168.1.20") && !body.contains("fd00::20") && !body.contains("addresses"), "{body}");
}

fn picture(app: &App, width: u32, height: u32, fps: u32) {
    let (codec, bitrate_kbps, level) = ("avc1.640033".into(), 18_000, 0);
    app.hub.set_video_config(Some(tapkvm_proto::VideoConfig { codec, width, height, fps, bitrate_kbps, level }));
}

pub(super) fn can(width: u32, height: u32, fps: u32) -> Control {
    Control::DecoderInfo { decoder: "test".into(), hardware: true, width, height, fps }
}

/// An app of 1.5.1 says nothing, and a small decoder says so: they get no picture above
/// 1080p30. One that can play it gets it from the keyframe.
#[tokio::test]
async fn a_large_picture_goes_only_to_a_viewer_that_can_play_it() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let t = device_token(&app, "tv").await;
    picture(&app, 2560, 1440, 60);
    app.hub.publish_video(b"idr", true, true, 1, false);
    app.hub.publish_video(b"p1", false, false, 1, false);
    let mut ws = authed(addr, &t).await;
    let best = crate::quality::Level { width: 2560, height: 1440, fps: 60, bitrate_kbps: 18_000 };
    assert_eq!(app.hub.weak_viewers(&best), 0, "it has a moment to say it");
    eventually("a silent viewer counts as weak", 5, || app.hub.weak_viewers(&best) == 1).await;
    send(&mut ws, can(1920, 1080, 60)).await;
    eventually("the decoder is stored", 5, || app.hub.viewers_json()[0]["decoder"]["fps"] == 60).await;
    assert_eq!(app.hub.weak_viewers(&best), 1);
    app.hub.publish_video(b"p2", false, false, 1, false);
    app.hub.publish_audio(b"opus", 1);
    let kind = |b: &[u8]| FrameHeader::decode(b).unwrap().0.kind;
    assert_eq!(kind(&next_bin(&mut ws).await), MediaKind::Audio, "the first thing that it gets is sound");
    // The level for everyone became smaller: from the keyframe on.
    picture(&app, 1920, 1080, 30);
    app.hub.publish_video(b"late", false, false, 1, false);
    app.hub.publish_video(b"small", true, true, 2, false);
    let b = next_bin(&mut ws).await;
    assert_eq!(FrameHeader::decode(&b).unwrap().1, b"small");
    // Large again, and now it says that it can.
    picture(&app, 2560, 1440, 60);
    app.hub.publish_video(b"idr2", true, true, 3, true);
    app.hub.publish_video(b"p3", false, false, 3, false);
    app.hub.publish_audio(b"opus", 3);
    assert_eq!(kind(&next_bin(&mut ws).await), MediaKind::Audio);
    send(&mut ws, can(3840, 2160, 30)).await;
    for want in [&b"idr2"[..], b"p3"] {
        assert_eq!(FrameHeader::decode(&next_bin(&mut ws).await).unwrap().1, want);
    }
    assert_eq!(app.hub.weak_viewers(&best), 0);
}

/// Two viewers: the weak one decides for both, and its end gives the picture back.
#[tokio::test]
async fn one_weak_viewer_counts_until_it_leaves() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let best = crate::quality::Level { width: 3840, height: 2160, fps: 30, bitrate_kbps: 20_000 };
    let mut a = authed(addr, &device_token(&app, "pc").await).await;
    let mut b = authed(addr, &device_token(&app, "old").await).await;
    send(&mut a, can(3840, 2160, 60)).await;
    send(&mut b, can(1920, 1080, 60)).await;
    eventually("both said it", 5, || app.hub.viewers_json().iter().all(|v| !v["decoder"].is_null())).await;
    assert_eq!(app.hub.weak_viewers(&best), 1);
    assert_eq!(app.hub.sample(&best).weak, 1);
    drop(b);
    eventually("it left", 5, || app.hub.viewer_count() == 1).await;
    assert_eq!(app.hub.weak_viewers(&best), 0);
}

/// A viewer that says all the time that it can and cannot play the picture gets each group of
/// pictures one time. After that, it waits for the next keyframe.
#[tokio::test]
async fn the_same_pictures_are_not_sent_again_and_again() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    picture(&app, 2560, 1440, 60);
    let mut ws = authed(addr, &device_token(&app, "odd").await).await;
    app.hub.publish_video(b"idr1", true, true, 1, false);
    let mut got: Vec<String> = vec![];
    // Everything up to this sound: the server looked at what came before it.
    let mut until = async |ws: &mut Ws, name: String| {
        app.hub.publish_audio(name.as_bytes(), 1);
        loop {
            let b = next_bin(ws).await;
            let data = String::from_utf8_lossy(FrameHeader::decode(&b).unwrap().1).into_owned();
            if data == name {
                break;
            }
            got.push(data);
        }
        got.clone()
    };
    for i in 0..10 {
        for (says, height) in [(can(1920, 1080, 30), 1080), (can(3840, 2160, 60), 2160)] {
            send(&mut ws, says).await;
            eventually("it said it", 5, || app.hub.viewers_json()[0]["decoder"]["height"] == height).await;
            app.hub.publish_video(b"p", false, false, 1, false);
            until(&mut ws, format!("sound {i} {height}")).await;
        }
    }
    let all = until(&mut ws, "end".into()).await;
    assert_eq!(all.iter().filter(|d| *d == "idr1").count(), 1, "{all:?}");
    app.hub.publish_video(b"idr2", true, true, 1, false);
    assert_eq!(until(&mut ws, "last".into()).await.last().map(String::as_str), Some("idr2"), "the picture goes on");
}

/// The message comes from the network: nonsense and a flood change nothing for the others.
#[tokio::test]
async fn a_flood_of_decoder_messages_is_harmless() {
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let mut ws = authed(addr, &device_token(&app, "odd").await).await;
    for i in 0..3000u32 {
        send(&mut ws, can(i % 2 * u32::MAX, u32::MAX, i)).await;
    }
    for bad in [r#"{"type":"decoder_info"}"#, r#"{"type":"decoder_info","decoder":1,"width":-5}"#] {
        ws.send(Message::Text(bad.into())).await.unwrap();
    }
    let decoder = "<b>\n".repeat(1000);
    send(&mut ws, Control::DecoderInfo { decoder, hardware: false, width: 0, height: u32::MAX, fps: u32::MAX }).await;
    send(&mut ws, Control::Ping { t: 7 }).await;
    while !matches!(next_ctl(&mut ws).await, Control::Pong { t: 7 }) {}
    let v = &app.hub.viewers_json()[0]["decoder"];
    assert_eq!((v["width"].as_u64(), v["height"].as_u64(), v["fps"].as_u64()), (Some(0), Some(8192), Some(240)), "{v}");
    let name = v["name"].as_str().unwrap();
    assert!(name.len() <= 32 && !name.contains('\n'), "{name:?}");
}

/// The device of a viewer (D259): the list only says that there are details. They need the
/// confirmation, each look is in the audit trail, and they go with the connection.
#[tokio::test]
async fn the_details_of_a_viewer_need_elevation_and_leave_an_audit_entry() {
    use axum::http::StatusCode as S;
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let mut ws = authed(addr, &device_token(&app, "tablet").await).await;
    let info = |playing: &str| Control::ClientInfo {
        app: "TapKVM for Android 1.7.1".into(),
        system: "Android 14, secret-model".into(),
        playing: playing.into(),
        hardware: "x".repeat(5000),
        keep: false,
    };
    send(&mut ws, Control::Ping { t: 6 }).await;
    while !matches!(next_ctl(&mut ws).await, Control::Pong { t: 6 }) {}
    assert_eq!(app.hub.viewers_json()[0]["details"], false, "an older app says nothing");
    send(&mut ws, info("OpenH264\n\u{202e}(software)")).await;
    send(&mut ws, Control::Ping { t: 7 }).await;
    while !matches!(next_ctl(&mut ws).await, Control::Pong { t: 7 }) {}

    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let list = a.get("/api/viewers").await.json;
    assert_eq!(list[0]["details"], true);
    assert!(!list.to_string().contains("secret-model"), "the list has no device information: {list}");
    let path = format!("/api/viewers/{}/details", list[0]["id"]);
    let r = a.post(&path, json!({})).await;
    assert_eq!(r.status, S::FORBIDDEN, "{}", r.json);
    assert!(!r.json.to_string().contains("secret-model"));
    assert!(app.db.audit_list(0, None, "viewer.details").unwrap().is_empty());
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let r = a.post(&path, json!({})).await;
    assert_eq!((r.status, r.json["system"].as_str()), (S::OK, Some("Android 14, secret-model")), "{}", r.json);
    assert_eq!(r.json["playing"], "OpenH264(software)", "no control or direction characters");
    assert_eq!(r.json["hardware"].as_str().unwrap().len(), 300, "a limit for each text");
    assert_eq!(r.json["stream"]["snapshots"], json!([]), "no report yet: {}", r.json);
    let rows = app.db.audit_list(0, None, "viewer.details").unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].target.contains("tablet") && !rows[0].target.contains("secret-model"), "{rows:?}");

    let nothing =
        Control::ClientInfo { app: String::new(), system: String::new(), playing: String::new(), hardware: String::new(), keep: false };
    send(&mut ws, nothing).await;
    send(&mut ws, Control::Ping { t: 8 }).await;
    while !matches!(next_ctl(&mut ws).await, Control::Pong { t: 8 }) {}
    assert_eq!(a.get("/api/viewers").await.json[0]["details"], false, "the person withdrew the consent");
    assert_eq!(a.post(&path, json!({})).await.status, S::NOT_FOUND);
    // Many changes do not all count, but a withdrawal does (above).
    for i in 0..50 {
        send(&mut ws, info(&format!("again {i}"))).await;
    }
    send(&mut ws, Control::Ping { t: 9 }).await;
    while !matches!(next_ctl(&mut ws).await, Control::Pong { t: 9 }) {}
    let r = a.post(&path, json!({})).await;
    assert_eq!(r.json["playing"], "again 8", "ten changes at once, and one was the first");
    drop(ws);
    for _ in 0..200 {
        if app.hub.viewer_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(a.post(&path, json!({})).await.status, S::NOT_FOUND, "gone with the connection");
}

/// The box keeps a connection only if the person allows it, and deletes it after a withdrawal,
/// also one from a time without a connection (D263).
#[tokio::test]
async fn the_reports_of_a_device_stay_only_with_the_consent() {
    use axum::http::StatusCode as S;
    let (app, _rx) = test_app();
    let addr = serve(app.clone()).await;
    let token = device_token(&app, "tablet").await;
    let id = app.db.list_devices().unwrap().into_iter().find(|d| d.name == "tablet").unwrap().id;
    let info = |keep: bool| Control::ClientInfo {
        app: "TapKVM for Android".into(),
        system: "secret-model".into(),
        playing: "OpenH264".into(),
        hardware: "none".into(),
        keep,
    };
    let nothing =
        || Control::ClientInfo { app: String::new(), system: String::new(), playing: String::new(), hardware: String::new(), keep: false };
    // Connects, says `first` (or nothing), and leaves.
    let visit = async |first: Option<Control>| {
        let mut ws = authed(addr, &token).await;
        if let Some(c) = first {
            send(&mut ws, c).await;
        }
        send(&mut ws, Control::Ping { t: 7 }).await;
        while !matches!(next_ctl(&mut ws).await, Control::Pong { t: 7 }) {}
        drop(ws);
        for _ in 0..200 {
            if app.hub.viewer_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        crate::keep_reports(&app, false);
        app.db.device_reports(id).unwrap().len()
    };
    let deleted = || app.db.audit_list(0, None, "device.reports_deleted").unwrap();
    assert_eq!(visit(Some(info(false))).await, 0, "1.7.1: the person read that the box forgets it");
    assert_eq!(visit(Some(info(true))).await, 1, "a few seconds are enough for the decoder");
    assert_eq!(visit(None).await, 1, "no picture came, so the app said nothing: that is no withdrawal");

    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let list = a.get("/api/devices").await.json;
    let mine = list.as_array().unwrap().iter().find(|d| d["id"] == id).unwrap();
    assert!(mine["reports"] == 1 && !list.to_string().contains("secret-model"), "{list}");
    let path = format!("/api/devices/{id}/reports");
    let r = a.post(&path, json!({})).await;
    assert!(r.status == S::FORBIDDEN && !r.json.to_string().contains("secret-model"), "{}", r.json);
    assert!(app.db.audit_list(0, None, "device.reports").unwrap().is_empty());
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let r = a.post(&path, json!({})).await;
    assert_eq!((r.status, &r.json["connections"][0]["about"]["system"]), (S::OK, &json!("secret-model")), "{}", r.json);
    assert_eq!(a.post("/api/devices/999/reports", json!({})).await.status, S::NOT_FOUND);
    let looks = app.db.audit_list(0, None, "device.reports").unwrap();
    assert!(looks.len() == 1 && looks[0].target.contains("tablet") && !looks[0].target.contains("secret-model"), "{looks:?}");

    // A connection of now is in the answer too, once.
    let mut ws = authed(addr, &token).await;
    send(&mut ws, info(true)).await;
    send(&mut ws, Control::Ping { t: 8 }).await;
    while !matches!(next_ctl(&mut ws).await, Control::Pong { t: 8 }) {}
    for _ in 0..2 {
        assert_eq!(a.post(&path, json!({})).await.json["connections"].as_array().unwrap().len(), 1, "the newest short one");
    }
    drop(ws);
    assert!(deleted().is_empty());
    // Turned off while the app was not connected: the next connection says it.
    assert_eq!(visit(Some(nothing())).await, 0);
    assert_eq!(deleted().len(), 1, "{:?}", deleted());
    assert_eq!(visit(Some(nothing())).await, 0);
    assert_eq!(deleted().len(), 1, "no entry if there was nothing");
}

/// Before the sign-in it is refused like every other message.
#[tokio::test]
async fn decoder_info_before_the_sign_in_is_refused() {
    let (app, _rx) = test_app();
    let mut ws = connect(serve(app.clone()).await).await;
    next_ctl(&mut ws).await;
    send(&mut ws, can(3840, 2160, 60)).await;
    assert!(matches!(next_ctl(&mut ws).await, Control::AuthError { .. }));
    assert_eq!(app.hub.viewer_count(), 0);
}
