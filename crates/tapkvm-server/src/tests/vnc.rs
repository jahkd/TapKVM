//! VNC server (D128) against a real app: sign-in rules, the handshake over
//! real TLS, and both kinds of picture through a whole session.
#![cfg(feature = "vnc")]

use super::*;
use crate::vnc;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn audits(app: &crate::app::App, action: &str) -> Vec<(String, String)> {
    app.db.audit_list(0, None, "").unwrap().into_iter().filter(|r| r.action == action).map(|r| (r.actor, r.result)).collect()
}

#[tokio::test]
async fn sign_in_follows_the_admin_page_rules() {
    let (app, _rx) = test_app();
    // Wrong password, an account without the permission, then a good one.
    assert_eq!(vnc::sign_in(&app, "10.0.0.9", "admin", &format!("wrong-{}", ADMIN_PW.as_str())).await.unwrap_err(), "password");
    assert_eq!(vnc::sign_in(&app, "10.0.0.9", "viewer", VIEWER_PW.as_str()).await.unwrap_err(), "permission");
    assert!(vnc::sign_in(&app, "10.0.0.9", " admin ", ADMIN_PW.as_str()).await.is_ok(), "names are trimmed like on the page");
    let seen = audits(&app, "vnc.login");
    assert!(seen.contains(&("admin".into(), "failed: wrong username or password".into())), "{seen:?}");
    assert!(seen.contains(&("viewer".into(), "refused: no VNC permission".into())), "{seen:?}");
    assert!(seen.contains(&("admin".into(), "ok".into())), "{seen:?}");
    // A disabled account is refused even with the right password.
    let admin = app.db.user_by_name("admin").unwrap().unwrap();
    app.db.create_user("second", &crate::auth::hash_password("second-password-1").unwrap(), "admin", "").unwrap();
    app.db.set_disabled(admin.id, true).unwrap();
    assert!(vnc::sign_in(&app, "10.0.0.9", "admin", ADMIN_PW.as_str()).await.is_err());
}

/// A 64×64 H.264 keyframe: left half red, right half blue.
fn keyframe() -> Vec<u8> {
    let mut rgb = Vec::with_capacity(64 * 64 * 3);
    for _y in 0..64 {
        for x in 0..64 {
            rgb.extend_from_slice(if x < 32 { &[255, 0, 0] } else { &[0, 0, 255] });
        }
    }
    let yuv = openh264::formats::YUVBuffer::from_rgb_source(openh264::formats::RgbSliceU8::new(&rgb, (64, 64)));
    openh264::encoder::Encoder::new().unwrap().encode(&yuv).unwrap().to_vec()
}

fn video_64(app: &crate::app::App) {
    app.hub.set_video_config(Some(tapkvm_proto::VideoConfig {
        codec: "avc1.42c01f".into(),
        width: 64,
        height: 64,
        fps: 30,
        bitrate_kbps: 1000,
        level: 0,
    }));
}

/// Start a session over an in-memory pipe as `admin`; returns the app's end
/// after ClientInit/ServerInit.
async fn connect(app: &Arc<crate::app::App>) -> (tokio::io::DuplexStream, tokio::task::JoinHandle<String>) {
    app.db.set_setting("vnc.enabled", "1").unwrap();
    let who = vnc::sign_in(app, "10.0.0.9", "admin", ADMIN_PW.as_str()).await.unwrap();
    let (mut ours, theirs) = tokio::io::duplex(1 << 22);
    let task = {
        let app = app.clone();
        tokio::spawn(async move { vnc::session(&app, theirs, &who).await })
    };
    ours.write_all(&[1]).await.unwrap();
    let mut init = [0u8; 24];
    ours.read_exact(&mut init).await.unwrap();
    assert_eq!(&init[..4], [0, 64, 0, 64], "the picture's size");
    assert_eq!(&init[4..8], [32, 24, 0, 1], "32 bits, depth 24, little-endian, true colour");
    let n = u32::from_be_bytes(init[20..24].try_into().unwrap()) as usize;
    let mut name = vec![0u8; n];
    ours.read_exact(&mut name).await.unwrap();
    assert!(String::from_utf8(name).unwrap().starts_with("TapKVM"));
    (ours, task)
}

fn encodings(list: &[i32]) -> Vec<u8> {
    let mut m = vec![2u8, 0];
    m.extend_from_slice(&(list.len() as u16).to_be_bytes());
    for e in list {
        m.extend_from_slice(&e.to_be_bytes());
    }
    m
}

const REQUEST_ALL: [u8; 10] = [3, 0, 0, 0, 0, 0, 0, 64, 0, 64];

#[tokio::test]
async fn an_app_without_h264_gets_still_pictures() {
    let (app, _rx) = test_app();
    video_64(&app);
    let (mut c, task) = connect(&app).await;
    // Only raw and ZRLE: no H.264.
    c.write_all(&encodings(&[16, 0])).await.unwrap();
    c.write_all(&REQUEST_ALL).await.unwrap();
    eventually("the app is a viewer", 5, || app.hub.viewers_json().len() == 1).await;
    let key = keyframe();
    // Keep publishing until the decoder has produced the picture (the first frames can arrive before SetEncodings is read).
    let publisher = {
        let app = app.clone();
        tokio::spawn(async move {
            loop {
                app.hub.publish_video(&key, true, true, 0, false);
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
    };
    let mut head = [0u8; 16];
    tokio::time::timeout(std::time::Duration::from_secs(20), c.read_exact(&mut head)).await.expect("a still picture arrives").unwrap();
    publisher.abort();
    assert_eq!(&head[..4], [0, 0, 0, 1], "one rectangle");
    assert_eq!(&head[4..12], [0, 0, 0, 0, 0, 64, 0, 64], "the whole picture");
    assert_eq!(i32::from_be_bytes(head[12..16].try_into().unwrap()), 16, "ZRLE");
    let len = c.read_u32().await.unwrap() as usize;
    let mut packed = vec![0u8; len];
    c.read_exact(&mut packed).await.unwrap();
    let mut plain = Vec::with_capacity(64 * 64 * 3 + 64);
    flate2::Decompress::new(true).decompress_vec(&packed, &mut plain, flate2::FlushDecompress::Sync).unwrap();
    assert_eq!(plain.len(), 1 + 64 * 64 * 3, "one raw tile of 3-byte pixels");
    // Pixels are blue, green, red in memory. Left side red, right side blue (lossy video: near enough).
    let px = |x: usize, y: usize| &plain[1 + (y * 64 + x) * 3..][..3];
    let (l, r) = (px(8, 32), px(56, 32));
    assert!(l[2] > 180 && l[0] < 80, "left is red: {l:?}");
    assert!(r[0] > 180 && r[2] < 80, "right is blue: {r:?}");
    // Nothing changed: an incremental request gets no answer until the picture does.
    c.write_all(&[3, 1, 0, 0, 0, 0, 0, 64, 0, 64]).await.unwrap();
    let mut one = [0u8; 1];
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(400), c.read_exact(&mut one)).await.is_err(),
        "no update without a change"
    );
    drop(c);
    assert_eq!(tokio::time::timeout(std::time::Duration::from_secs(10), task).await.unwrap().unwrap(), "closed");
    assert!(app.hub.viewers_json().is_empty(), "the viewer is gone with the connection");
}

#[tokio::test]
async fn an_app_with_h264_gets_the_stream_unchanged() {
    let (app, _rx) = test_app();
    video_64(&app);
    let (mut c, task) = connect(&app).await;
    c.write_all(&encodings(&[50, 16, 0, -223])).await.unwrap();
    c.write_all(&REQUEST_ALL).await.unwrap();
    eventually("the app is a viewer", 5, || app.hub.viewers_json().len() == 1).await;
    let key = keyframe();
    let publisher = {
        let (app, key) = (app.clone(), key.clone());
        tokio::spawn(async move {
            loop {
                app.hub.publish_video(&key, true, true, 0, false);
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
    };
    let mut head = [0u8; 24];
    tokio::time::timeout(std::time::Duration::from_secs(20), c.read_exact(&mut head)).await.expect("a frame arrives").unwrap();
    assert_eq!(&head[..12], [0, 0, 0, 1, 0, 0, 0, 0, 0, 64, 0, 64]);
    assert_eq!(i32::from_be_bytes(head[12..16].try_into().unwrap()), 50, "Open H.264");
    assert_eq!(u32::from_be_bytes(head[16..20].try_into().unwrap()) as usize, key.len());
    assert_eq!(&head[20..24], [0, 0, 0, 1], "first frame: reset the decoder");
    let mut data = vec![0u8; key.len()];
    c.read_exact(&mut data).await.unwrap();
    assert!(data == key, "the encoder's bytes, untouched");
    // One frame per request: nothing more until the app asks again.
    let mut one = [0u8; 1];
    assert!(tokio::time::timeout(std::time::Duration::from_millis(300), c.read_exact(&mut one)).await.is_err());
    // Turning VNC off ends the session within a few seconds.
    publisher.abort();
    app.db.set_setting("vnc.enabled", "0").unwrap();
    let why = tokio::time::timeout(std::time::Duration::from_secs(15), task).await.unwrap().unwrap();
    assert_eq!(why, "VNC turned off");
}

#[tokio::test]
async fn keys_and_mouse_reach_remote_control() {
    let (app, _rx) = test_app();
    video_64(&app);
    app.db.set_setting("kvm.enabled", "1").unwrap();
    let (mut c, _task) = connect(&app).await;
    eventually("the app is a viewer", 5, || app.hub.viewers_json().len() == 1).await;
    // Whether control was granted depends on the USB side, which tests don't have;
    // the messages must be read and the session must stay up either way.
    c.write_all(&[4, 1, 0, 0, 0, 0, 0, b'a']).await.unwrap();
    c.write_all(&[4, 0, 0, 0, 0, 0, 0, b'a']).await.unwrap();
    c.write_all(&[5, 1, 0, 32, 0, 32]).await.unwrap();
    c.write_all(&[6, 0, 0, 0, 0, 0, 0, 2, b'h', b'i']).await.unwrap();
    c.write_all(&encodings(&[0])).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(app.hub.viewers_json().len(), 1, "still connected");
    // A colour-mapped format can't be filled: the session ends and says why.
    let mut bad = vec![0u8, 0, 0, 0];
    bad.extend_from_slice(&[8, 8, 0, 0, 0, 7, 0, 7, 0, 3, 0, 3, 6, 0, 0, 0]);
    c.write_all(&bad).await.unwrap();
    eventually("the session ended", 5, || app.hub.viewers_json().is_empty()).await;
}

/// No source: both kinds of app get the "No HDMI signal" notice instead of a blank window (D129).
#[tokio::test]
async fn without_a_signal_the_app_gets_a_notice() {
    let (app, _rx) = test_app();
    video_64(&app);
    // An app without H.264: a still picture of the notice.
    let (mut c, _task) = connect(&app).await;
    c.write_all(&encodings(&[16, 0])).await.unwrap();
    c.write_all(&REQUEST_ALL).await.unwrap();
    let mut head = [0u8; 16];
    tokio::time::timeout(std::time::Duration::from_secs(20), c.read_exact(&mut head)).await.expect("the notice arrives").unwrap();
    assert_eq!(&head[4..12], [0, 0, 0, 0, 0, 64, 0, 64], "the whole picture");
    assert_eq!(i32::from_be_bytes(head[12..16].try_into().unwrap()), 16, "ZRLE");
    let len = c.read_u32().await.unwrap() as usize;
    let mut packed = vec![0u8; len];
    c.read_exact(&mut packed).await.unwrap();
    let mut plain = Vec::with_capacity(64 * 64 * 3 + 64);
    flate2::Decompress::new(true).decompress_vec(&packed, &mut plain, flate2::FlushDecompress::Sync).unwrap();
    let corner = &plain[1..4];
    assert!(corner.iter().all(|v| *v < 90), "the notice's dark background: {corner:?}");
    drop(c);

    // An app with H.264: the notice as a keyframe, with "reset the decoder".
    let (mut c, _task) = connect(&app).await;
    c.write_all(&encodings(&[50, 16, 0])).await.unwrap();
    c.write_all(&REQUEST_ALL).await.unwrap();
    let mut head = [0u8; 24];
    tokio::time::timeout(std::time::Duration::from_secs(20), c.read_exact(&mut head)).await.expect("the notice arrives").unwrap();
    assert_eq!(i32::from_be_bytes(head[12..16].try_into().unwrap()), 50, "Open H.264");
    assert_eq!(&head[20..24], [0, 0, 0, 1], "reset the decoder");
    let n = u32::from_be_bytes(head[16..20].try_into().unwrap()) as usize;
    let mut data = vec![0u8; n];
    c.read_exact(&mut data).await.unwrap();
    let notice = crate::notice::frame(64, 64).unwrap();
    assert!(data == tapkvm_proto::FrameHeader::decode(&notice.msg).unwrap().1, "the notice frame itself");
    // The source comes back: the real picture follows, again from a keyframe with a reset.
    let key = keyframe();
    c.write_all(&REQUEST_ALL).await.unwrap();
    let publisher = {
        let (app, key) = (app.clone(), key.clone());
        tokio::spawn(async move {
            loop {
                app.hub.publish_video(&key, true, true, 0, false);
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
    };
    tokio::time::timeout(std::time::Duration::from_secs(20), c.read_exact(&mut head)).await.expect("the picture returns").unwrap();
    publisher.abort();
    assert_eq!(u32::from_be_bytes(head[16..20].try_into().unwrap()) as usize, key.len(), "the source's frame, not the notice");
    assert_eq!(&head[20..24], [0, 0, 0, 1], "another stream: reset again");
}

/// The whole handshake over real TLS, with the box's certificate trusted by the app.
#[tokio::test]
async fn handshake_over_tls() {
    let dir = crate::testtmp::dir("vnc-tls");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let kp = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap().self_signed(&kp).unwrap();
    std::fs::write(dir.join("cert.pem"), cert.pem()).unwrap();
    std::fs::write(dir.join("key.pem"), kp.serialize_pem()).unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.server.data_dir = dir.clone();
    let (app, _rx) = test_app_with(cfg);
    let acceptor = vnc::acceptor(&app).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = {
        let app = app.clone();
        tokio::spawn(async move {
            let mut out = vec![];
            for _ in 0..3 {
                let (s, _) = listener.accept().await.unwrap();
                out.push(vnc::handshake(&app, acceptor.clone(), s, "127.0.0.1").await.map(|(_, w)| w));
            }
            out
        })
    };
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.der().clone()).unwrap();
    let client = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(client));

    // Up to the point where TLS starts.
    async fn until_tls(addr: std::net::SocketAddr) -> tokio::net::TcpStream {
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut ver = [0u8; 12];
        s.read_exact(&mut ver).await.unwrap();
        assert_eq!(&ver, b"RFB 003.008\n");
        s.write_all(&ver).await.unwrap();
        let mut types = [0u8; 2];
        s.read_exact(&mut types).await.unwrap();
        assert_eq!(types, [1, 19], "one security type: VeNCrypt. No \"None\", no classic VNC password");
        s
    }
    async fn sign_in(s: tokio::net::TcpStream, connector: &tokio_rustls::TlsConnector, user: &str, pw: &str) -> (u32, Vec<u8>) {
        let mut s = s;
        s.write_all(&[19, 0, 2]).await.unwrap();
        let mut b = [0u8; 2];
        s.read_exact(&mut b).await.unwrap();
        assert_eq!(b, [0, 2], "VeNCrypt 0.2");
        assert_eq!(s.read_u8().await.unwrap(), 0, "version accepted");
        assert_eq!(s.read_u8().await.unwrap(), 1, "one sub-type");
        assert_eq!(s.read_u32().await.unwrap(), 262, "X509Plain");
        s.write_all(&262u32.to_be_bytes()).await.unwrap();
        assert_eq!(s.read_u8().await.unwrap(), 1, "go ahead with TLS");
        let mut t = connector.connect("localhost".try_into().unwrap(), s).await.expect("TLS with the box's certificate");
        let mut m = (user.len() as u32).to_be_bytes().to_vec();
        m.extend_from_slice(&(pw.len() as u32).to_be_bytes());
        m.extend_from_slice(user.as_bytes());
        m.extend_from_slice(pw.as_bytes());
        t.write_all(&m).await.unwrap();
        let result = t.read_u32().await.unwrap();
        let mut rest = vec![];
        if result != 0 {
            let _ = t.read_to_end(&mut rest).await;
        }
        (result, rest)
    }
    // 1: a good sign-in.
    assert_eq!(sign_in(until_tls(addr).await, &connector, "admin", ADMIN_PW.as_str()).await.0, 0);
    // 2: a wrong password: "failed" with one fixed reason.
    let (result, rest) = sign_in(until_tls(addr).await, &connector, "admin", "wrong").await;
    assert_eq!(result, 1);
    assert_eq!(&rest[4..], b"Sign-in refused");
    // 3: an app that asks for the classic VNC password (type 2) is not served.
    let mut s = until_tls(addr).await;
    s.write_all(&[2]).await.unwrap();
    let mut rest = vec![];
    let _ = s.read_to_end(&mut rest).await;
    assert!(rest.is_empty(), "no challenge is ever sent");

    let out = server.await.unwrap();
    assert!(out[0].is_ok());
    assert_eq!(out[1].as_ref().unwrap_err(), "", "already audited");
    assert!(out[2].as_ref().unwrap_err().contains("classic VNC passwords"));
    assert!(audits(&app, "vnc.login").contains(&("admin".into(), "failed: wrong username or password".into())));
}

#[tokio::test]
async fn settings_route_and_firewall() {
    let (app, _rx) = test_app();
    let mut h = Http::new(&app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, StatusCode::OK);
    let v = h.get("/api/vnc").await;
    assert_eq!(v.status, StatusCode::OK);
    assert_eq!(
        (v.json["enabled"].as_bool(), v.json["port"].as_u64(), v.json["available"].as_bool()),
        (Some(false), Some(5900), Some(true))
    );
    let open = |app: &crate::app::App, port: u16| crate::firewall::served_ports(app).contains(&(port, "tcp".to_string()));
    assert!(!open(&app, 5900), "closed while off");
    // Opening a port is a security change: not without elevation.
    assert_ne!(h.post("/api/vnc", json!({ "enabled": true, "port": 5901 })).await.status, StatusCode::OK);
    assert!(!vnc::enabled(&app));
    super::api::elevate_pw(&h).await;
    assert_eq!(h.post("/api/vnc", json!({ "enabled": true, "port": 80 })).await.status, StatusCode::BAD_REQUEST, "no low ports");
    assert_eq!(
        h.post("/api/vnc", json!({ "enabled": true, "port": 3389 })).await.status,
        StatusCode::BAD_REQUEST,
        "not Remote Desktop's port"
    );
    assert_eq!(h.post("/api/vnc", json!({ "enabled": true, "port": 5901 })).await.status, StatusCode::OK);
    assert!(vnc::enabled(&app) && vnc::port(&app) == 5901);
    assert!(open(&app, 5901), "the firewall opens it");
    assert!(audits(&app, "vnc.settings").contains(&("admin".into(), "ok".into())));
    // The security check warns while it is on and offers to turn it off.
    let c = h.get("/api/compliance").await;
    let check = c.json["checks"].as_array().unwrap().iter().find(|x| x["id"] == "vnc").unwrap().clone();
    assert_eq!((check["status"].as_str(), check["fix"].as_str()), (Some("warn"), Some("vnc_off")));
}

/// An app that vanishes half-way through a message, or claims a huge
/// clipboard, ends its session cleanly: the task finishes, the viewer's
/// place is freed, nothing waits forever (test plan group 5).
#[tokio::test]
async fn partial_messages_and_oversized_lengths_end_the_session_cleanly() {
    let (app, _rx) = test_app();
    video_64(&app);
    // Half a pointer event, then the connection drops.
    let (mut c, task) = connect(&app).await;
    eventually("the app is a viewer", 5, || app.hub.viewers_json().len() == 1).await;
    c.write_all(&[5, 1, 0]).await.unwrap();
    drop(c);
    let why = tokio::time::timeout(std::time::Duration::from_secs(5), task).await.expect("the session ended").unwrap();
    assert!(!why.is_empty(), "says why it ended");
    eventually("the place is free", 5, || app.hub.viewers_json().is_empty()).await;
    // A 4 GB clipboard claim: refused, not read.
    let (mut c, task) = connect(&app).await;
    c.write_all(&[6, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), task).await.expect("ended without reading 4 GB").unwrap();
    eventually("the place is free again", 5, || app.hub.viewers_json().is_empty()).await;
    drop(c);
}

/// D142: a scan or reconnect loop from outside the home network used to write
/// one audit row per attempt. Now: one row per address and window, and the
/// attempts count against the address limiter, which then drops it silently.
#[test]
fn a_thousand_refusals_from_outside_write_one_audit_row() {
    let (app, _rx) = test_app();
    let outside: std::net::SocketAddr = "203.0.113.7:40000".parse().unwrap();
    for _ in 0..1000 {
        assert!(!vnc::accept_from(&app, outside));
    }
    let rows = audits(&app, "vnc.login");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].1.starts_with("failed: not a local or VPN address"), "{rows:?}");
    assert!(!app.login_ip.allowed("203.0.113.7"), "outside address now held off by the limiter");
    // Another outside address still gets its own (single) row.
    for _ in 0..50 {
        assert!(!vnc::accept_from(&app, "198.51.100.4:1".parse().unwrap()));
    }
    assert_eq!(audits(&app, "vnc.login").len(), 2);
    // Home addresses are not counted as failures.
    assert!(vnc::accept_from(&app, "192.168.1.20:5000".parse().unwrap()));
    // Remote Desktop uses the same helper.
    for _ in 0..1000 {
        crate::api::audit_refusal(&app, "203.0.113.9", "rdp.login", "failed: not a local or VPN address");
    }
    assert_eq!(audits(&app, "rdp.login").len(), 1);
}

/// D142: one address can't take every VNC slot.
#[test]
fn one_address_cannot_take_every_vnc_slot() {
    use crate::vnc::{Full, MAX_PER_ADDRESS, Slots};
    let slots = std::sync::Arc::new(Slots::default());
    let a: std::net::IpAddr = "192.168.1.10".parse().unwrap();
    let b: std::net::IpAddr = "192.168.1.11".parse().unwrap();
    let mine: Vec<_> = (0..MAX_PER_ADDRESS).map(|_| slots.take(a).unwrap()).collect();
    assert_eq!(slots.take(a).err(), Some(Full::Address), "one more from the same address is refused");
    let theirs = slots.take(b).expect("another address still gets in");
    assert_eq!(slots.take("192.168.1.12".parse().unwrap()).err(), Some(Full::All), "then all slots are taken");
    drop(theirs);
    drop(mine);
    let again: Vec<_> = (0..MAX_PER_ADDRESS).map(|_| slots.take(a).unwrap()).collect();
    assert_eq!(again.len(), MAX_PER_ADDRESS, "slots come back when connections end");
}
