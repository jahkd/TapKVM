//! Home Assistant integration (D43): admin API, the RTSP endpoint driven by a
//! raw RTSP client over a real TCP socket, and the MQTT status card against an
//! in-process fake broker. (Real ffmpeg + Mosquitto runs live in the e2e suite.)

use super::*;
use crate::mqtt;
use axum::http::StatusCode as S;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn admin_elevated(app: &Arc<App>) -> Http {
    let mut a = Http::new(app);
    assert_eq!(a.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    a
}

fn audit_has(app: &App, action: &str, result_starts: &str) -> bool {
    app.db.audit_list(200, None, "").unwrap().iter().any(|r| r.action == action && r.result.starts_with(result_starts))
}

async fn free_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap().port()
}

#[tokio::test]
async fn ha_logins_are_stream_only_and_need_elevation() {
    let (app, _rx) = test_app();
    let mut a = Http::new(&app);
    assert_eq!(a.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    let r = a.post("/api/ha/logins", json!({ "label": "Home Assistant" })).await;
    assert_eq!(r.status, S::FORBIDDEN, "creating a login is elevated: {:?}", r.json);
    let mut v = Http::from_ip(&app, "10.7.7.7");
    v.login_device("viewer", VIEWER_PW.as_str(), "phone").await;
    assert_eq!(v.get("/api/ha").await.status, S::FORBIDDEN, "viewers can't see it");

    let a = admin_elevated(&app).await;
    let r = a.post("/api/ha/logins", json!({ "label": "Home Assistant" })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let (user, pw) = (r.json["username"].as_str().unwrap().to_string(), r.json["password"].as_str().unwrap().to_string());
    assert_eq!(user, "home-assistant");
    assert_eq!(pw.len(), 24);
    assert!(r.json["rtsp_url"].as_str().unwrap().ends_with(":8554/stream"));
    assert_eq!(r.json["rtsp_enabled"], false, "camera stays off until turned on");
    assert!(
        r.json["qr_svg"].as_str().unwrap().starts_with("<?xml") || r.json["qr_svg"].as_str().unwrap().contains("<svg"),
        "QR code for phones"
    );
    assert!(r.json["rtsp_url_with_login"].as_str().unwrap().starts_with(&format!("rtsp://{user}:{pw}@")));
    let r2 = a.post("/api/ha/logins", json!({ "label": "Home Assistant" })).await;
    assert_eq!(r2.json["username"], "home-assistant-2", "names stay unique");
    assert_eq!(a.post("/api/ha/logins", json!({ "label": "  " })).await.status, S::BAD_REQUEST);

    // The list never contains the password or its hash.
    let g = a.get("/api/ha").await;
    assert_eq!(g.json["logins"].as_array().unwrap().len(), 2);
    let text = g.json.to_string();
    assert!(!text.contains(&pw) && !text.contains(&crate::ha::ha1(&user, &pw)));
    // Stored as the Digest hash only.
    assert_eq!(app.db.ha_login_by_username(&user).unwrap().unwrap().ha1, crate::ha::ha1(&user, &pw));
    // It is not an TapKVM user: no web or app sign-in.
    let mut h = Http::from_ip(&app, "10.9.9.9");
    assert_eq!(h.login_web(&user, &pw, None).await.status, S::UNAUTHORIZED);
    assert!(audit_has(&app, "ha.login.create", "ok"));

    // Revoke.
    let id = g.json["logins"][0]["id"].as_i64().unwrap();
    assert_eq!(a.req("DELETE", &format!("/api/ha/logins/{id}"), None).await.status, S::OK);
    assert_eq!(a.req("DELETE", &format!("/api/ha/logins/{id}"), None).await.status, S::NOT_FOUND);
    assert!(app.db.ha_login_by_username(&user).unwrap().is_none());
    assert!(audit_has(&app, "ha.login.revoke", "ok"));
}

#[tokio::test]
async fn ha_settings_are_validated_and_secrets_hidden() {
    let (app, _rx) = test_app();
    let mut plain = Http::new(&app);
    plain.login_web("admin", ADMIN_PW.as_str(), None).await;
    assert_eq!(plain.post("/api/ha", json!({ "rtsp_enabled": true })).await.status, S::FORBIDDEN, "elevated");
    let a = admin_elevated(&app).await;
    assert_eq!(a.post("/api/ha", json!({ "rtsp_port": 80 })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/ha", json!({ "nope": 1 })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/ha", json!({ "mqtt_host": "bad host\nx" })).await.status, S::BAD_REQUEST);
    let r = a
        .post(
            "/api/ha",
            json!({ "rtsp_enabled": true, "rtsp_port": "9554", "mqtt_host": "homeassistant.local", "mqtt_user": "tapkvm",
                    "mqtt_password": "s3cret pass", "allow_control": false }),
        )
        .await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let g = a.get("/api/ha").await.json;
    assert_eq!((g["rtsp_enabled"].as_bool(), g["rtsp_port"].as_u64()), (Some(true), Some(9554)));
    assert_eq!(g["mqtt_password_set"], true);
    assert!(!g.to_string().contains("s3cret"), "MQTT password never returned");
    assert_eq!(crate::ha::HaSettings::load(&app).mqtt_password, "s3cret pass", "spaces kept");
    let row = app.db.audit_list(10, None, "").unwrap().into_iter().find(|r| r.action == "ha.change").unwrap();
    assert!(row.target.contains("mqtt_password=***") && !row.target.contains("s3cret"));
}

// ------------------------------------------------------------------ RTSP

struct Rtsp {
    s: TcpStream,
    buf: Vec<u8>,
    cseq: u32,
}

impl Rtsp {
    async fn connect(port: u16) -> Self {
        Self { s: TcpStream::connect(("127.0.0.1", port)).await.unwrap(), buf: vec![], cseq: 0 }
    }

    async fn fill(&mut self) -> bool {
        let mut t = [0u8; 8192];
        match tokio::time::timeout(Duration::from_secs(5), self.s.read(&mut t)).await {
            Ok(Ok(n)) if n > 0 => {
                self.buf.extend_from_slice(&t[..n]);
                true
            }
            _ => false,
        }
    }

    /// Send a request, return (status, headers, body).
    async fn req(&mut self, method: &str, uri: &str, extra: &[(&str, String)]) -> (u16, Vec<(String, String)>, String) {
        self.cseq += 1;
        let mut r = format!("{method} {uri} RTSP/1.0\r\nCSeq: {}\r\n", self.cseq);
        for (k, v) in extra {
            r.push_str(&format!("{k}: {v}\r\n"));
        }
        r.push_str("\r\n");
        self.s.write_all(r.as_bytes()).await.unwrap();
        loop {
            if let Some(end) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8(self.buf[..end].to_vec()).unwrap();
                let mut lines = head.split("\r\n");
                let code: u16 = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
                let headers: Vec<(String, String)> =
                    lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
                let len = headers.iter().find(|(k, _)| k == "Content-Length").map(|(_, v)| v.parse::<usize>().unwrap()).unwrap_or(0);
                while self.buf.len() < end + 4 + len {
                    assert!(self.fill().await);
                }
                let body = String::from_utf8(self.buf[end + 4..end + 4 + len].to_vec()).unwrap();
                self.buf.drain(..end + 4 + len);
                return (code, headers, body);
            }
            assert!(self.fill().await, "no response to {method}");
        }
    }

    /// Next interleaved packet: (channel, data).
    async fn packet(&mut self) -> Option<(u8, Vec<u8>)> {
        loop {
            if self.buf.len() >= 4 && self.buf[0] == b'$' {
                let n = u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize;
                if self.buf.len() >= 4 + n {
                    let ch = self.buf[1];
                    let d = self.buf[4..4 + n].to_vec();
                    self.buf.drain(..4 + n);
                    return Some((ch, d));
                }
            }
            if !self.fill().await {
                return None;
            }
        }
    }
}

fn hdr<'a>(h: &'a [(String, String)], k: &str) -> &'a str {
    h.iter().find(|(x, _)| x.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str()).unwrap_or("")
}

fn digest(user: &str, pw: &str, method: &str, uri: &str, www: &str) -> String {
    let p = crate::rtsp::parse_digest(www).unwrap();
    let nonce = &p["nonce"];
    let ha2 = crate::ha::md5_hex(&format!("{method}:{uri}"));
    let resp = crate::ha::md5_hex(&format!("{}:{nonce}:{ha2}", crate::ha::ha1(user, pw)));
    format!(r#"Digest username="{user}", realm="TapKVM", nonce="{nonce}", uri="{uri}", response="{resp}""#)
}

/// A keyframe access unit with SPS/PPS and a slice larger than one RTP packet.
fn keyframe() -> Vec<u8> {
    let mut v = vec![0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0xac, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, 0, 0, 0, 1, 0x65];
    v.extend((0..4000u32).map(|i| (i % 251) as u8 | 1));
    v
}

#[tokio::test]
async fn rtsp_needs_digest_login_and_streams_rtp() {
    let (app, _rx) = test_app();
    let right = format!("right-{}", hex::encode(rand::random::<[u8; 8]>()));
    let port = free_port().await;
    app.db.set_setting("ha.rtsp_enabled", "1").unwrap();
    app.db.set_setting("ha.rtsp_port", &port.to_string()).unwrap();
    let id = app.db.create_ha_login("Home Assistant", "homeassistant", &crate::ha::ha1("homeassistant", &right)).unwrap();
    app.hub.publish_video(&keyframe(), true, true, 1, false);
    tokio::spawn(crate::rtsp::run(app.clone()));
    eventually("RTSP listening", 5, || app.ha.rtsp.lock().unwrap().listening == Some(port)).await;

    let base = format!("rtsp://127.0.0.1:{port}/stream");
    let mut c = Rtsp::connect(port).await;
    assert_eq!(c.req("OPTIONS", &base, &[]).await.0, 200, "OPTIONS needs no login");
    let (code, h, _) = c.req("DESCRIBE", &base, &[]).await;
    assert_eq!(code, 401);
    let www = hdr(&h, "WWW-Authenticate").to_string();
    assert!(www.starts_with("Digest realm=\"TapKVM\""), "{www}");
    assert!(!www.contains("Basic"));
    let (code, _, _) =
        c.req("DESCRIBE", &base, &[("Authorization", digest("homeassistant", &format!("wrong-{right}"), "DESCRIBE", &base, &www))]).await;
    assert_eq!(code, 401, "wrong password");
    let (code, h, sdp) = c.req("DESCRIBE", &base, &[("Authorization", digest("homeassistant", &right, "DESCRIBE", &base, &www))]).await;
    assert_eq!(code, 200);
    assert_eq!(hdr(&h, "Content-Type"), "application/sdp");
    assert!(sdp.contains("m=video 0 RTP/AVP 96") && sdp.contains("sprop-parameter-sets=Z2QAKKw=,aO48gA=="), "{sdp}");
    assert!(sdp.contains("m=audio 0 RTP/AVP 97"), "audio offered while enabled, even before it flows");

    let t0 = format!("{base}/trackID=0");
    let auth = |m: &str, u: &str| ("Authorization", digest("homeassistant", &right, m, u, &www));
    let (code, _, _) = c.req("SETUP", &t0, &[auth("SETUP", &t0), ("Transport", "RTP/AVP;multicast;port=5000-5001".into())]).await;
    assert_eq!(code, 461, "multicast is refused");
    let (code, h, _) = c.req("SETUP", &t0, &[auth("SETUP", &t0), ("Transport", "RTP/AVP/TCP;unicast;interleaved=0-1".into())]).await;
    assert_eq!(code, 200);
    assert!(hdr(&h, "Transport").starts_with("RTP/AVP/TCP;unicast;interleaved=0-1"));
    let session = hdr(&h, "Session").split(';').next().unwrap().to_string();
    let (code, h, _) = c.req("PLAY", &base, &[auth("PLAY", &base), ("Session", session)]).await;
    assert_eq!(code, 200);
    assert!(hdr(&h, "RTP-Info").contains("trackID=0;seq="));

    // The cached keyframe arrives as RTP: SPS, PPS, then FU-A fragments of the IDR slice.
    let mut nal_types = vec![];
    let mut idr = vec![];
    loop {
        let (ch, p) = c.packet().await.expect("RTP packet");
        if ch != 0 {
            continue;
        }
        assert_eq!(p[0], 0x80);
        assert_eq!(p[1] & 0x7f, 96);
        let pl = &p[12..];
        match pl[0] & 0x1f {
            28 => {
                if pl[1] & 0x80 != 0 {
                    idr.push(0x60 | (pl[1] & 0x1f));
                }
                idr.extend_from_slice(&pl[2..]);
            }
            t => nal_types.push(t),
        }
        if p[1] & 0x80 != 0 {
            break; // marker: end of the access unit
        }
    }
    assert_eq!(nal_types, vec![7, 8], "AUD dropped, SPS + PPS as single NAL packets");
    assert_eq!(idr.len(), 4001);
    assert_eq!(idr[0] & 0x1f, 5);
    assert_eq!(app.hub.viewer_count(), 1);
    assert!(app.hub.viewers_json()[0].to_string().contains(crate::ha::PLATFORM));

    // Revoking the login ends the stream.
    app.db.delete_ha_login(id).unwrap();
    assert_eq!(crate::ha::kick_logins(&app, Some(id)), 1);
    let mut closed = false;
    for _ in 0..50 {
        if c.packet().await.is_none() {
            closed = true;
            break;
        }
    }
    assert!(closed, "connection closed after revocation");
    eventually("viewer unregistered", 5, || app.hub.viewer_count() == 0).await;
}

#[tokio::test]
async fn rtsp_wrong_logins_are_rate_limited_and_turning_it_off_closes_the_port() {
    let (app, _rx) = test_app();
    let right = format!("right-{}", hex::encode(rand::random::<[u8; 8]>()));
    let port = free_port().await;
    app.db.set_setting("ha.rtsp_enabled", "1").unwrap();
    app.db.set_setting("ha.rtsp_port", &port.to_string()).unwrap();
    app.db.create_ha_login("HA", "ha", &crate::ha::ha1("ha", &right)).unwrap();
    tokio::spawn(crate::rtsp::run(app.clone()));
    eventually("RTSP listening", 5, || app.ha.rtsp.lock().unwrap().listening == Some(port)).await;
    let base = format!("rtsp://127.0.0.1:{port}/stream");
    let mut c = Rtsp::connect(port).await;
    let (_, h, _) = c.req("DESCRIBE", &base, &[]).await;
    let www = hdr(&h, "WWW-Authenticate").to_string();
    let mut blocked = false;
    for _ in 0..25 {
        let (code, _, _) =
            c.req("DESCRIBE", &base, &[("Authorization", digest("ha", &format!("guess-{right}"), "DESCRIBE", &base, &www))]).await;
        if code == 403 {
            blocked = true;
            break;
        }
        assert_eq!(code, 401);
    }
    assert!(blocked, "403 after repeated wrong passwords");
    // Even the right password is refused from that address now.
    let mut c2 = Rtsp::connect(port).await;
    let (code, _, _) = c2.req("DESCRIBE", &base, &[("Authorization", digest("ha", &right, "DESCRIBE", &base, &www))]).await;
    assert_eq!(code, 403);

    // A forged nonce is not accepted either (and an unknown user looks the same as a wrong password).
    let mut c3 = Rtsp::connect(port).await;
    app.login_ip.success("rtsp:127.0.0.1");
    // Change the last MAC character of an otherwise valid nonce.
    let p = crate::rtsp::parse_digest(&www).unwrap();
    let n = &p["nonce"];
    let last = if n.ends_with('0') { '1' } else { '0' };
    let forged = www.replace(n.as_str(), &format!("{}{last}", &n[..n.len() - 1]));
    let (code, _, _) = c3.req("DESCRIBE", &base, &[("Authorization", digest("ha", &right, "DESCRIBE", &base, &forged))]).await;
    assert_eq!(code, 401);

    app.db.set_setting("ha.rtsp_enabled", "0").unwrap();
    app.ha.notify_changed();
    eventually("listener stopped", 15, || app.ha.rtsp.lock().unwrap().listening.is_none()).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err(), "port closed");
}

// ------------------------------------------------------------------ MQTT

struct Broker {
    l: TcpListener,
}

struct BrokerConn {
    s: TcpStream,
}

impl BrokerConn {
    async fn read(&mut self) -> (u8, Vec<u8>) {
        tokio::time::timeout(Duration::from_secs(10), mqtt::read_raw(&mut self.s)).await.expect("broker read timeout").unwrap()
    }
    /// Collect publishes until `pred` has seen what it wants.
    async fn publishes_until(&mut self, mut done: impl FnMut(&[(String, Vec<u8>, bool)]) -> bool) -> Vec<(String, Vec<u8>, bool)> {
        let mut got = vec![];
        while !done(&got) {
            let (first, body) = self.read().await;
            match first >> 4 {
                3 => {
                    if let mqtt::Packet::Publish { topic, payload, .. } = mqtt::parse(first, &body).unwrap() {
                        got.push((topic, payload, first & 1 == 1));
                    }
                }
                8 => self.s.write_all(&[0x90, 3, body[0], body[1], 0]).await.unwrap(), // SUBACK
                12 => self.s.write_all(&[0xd0, 0]).await.unwrap(),                     // PINGRESP
                _ => {}
            }
        }
        got
    }
    async fn send(&mut self, topic: &str, payload: &[u8]) {
        self.s.write_all(&mqtt::publish(topic, payload, false)).await.unwrap();
    }
}

impl Broker {
    async fn new() -> (Self, u16) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let p = l.local_addr().unwrap().port();
        (Self { l }, p)
    }
    /// Accept a client, check its CONNECT, answer with `rc`.
    async fn accept(&self, rc: u8) -> (BrokerConn, Vec<u8>) {
        let (s, _) = tokio::time::timeout(Duration::from_secs(20), self.l.accept()).await.expect("no MQTT connection").unwrap();
        let mut c = BrokerConn { s };
        let (first, body) = c.read().await;
        assert_eq!(first, 0x10, "CONNECT first");
        c.s.write_all(&[0x20, 2, 0, rc]).await.unwrap();
        (c, body)
    }
}

#[tokio::test]
async fn mqtt_status_card_discovery_state_and_guarded_commands() {
    let (app, mut sup) = test_app();
    let (broker, port) = Broker::new().await;
    for (k, v) in [("mqtt_enabled", "1"), ("mqtt_host", "127.0.0.1"), ("mqtt_user", "tapkvm"), ("mqtt_password", "wrong")] {
        app.db.set_setting(&format!("ha.{k}"), v).unwrap();
    }
    app.db.set_setting("ha.mqtt_port", &port.to_string()).unwrap();
    tokio::spawn(crate::ha_mqtt::run(app.clone()));

    // 1. Wrong password: the broker refuses, the status says why.
    let (_c, connect) = broker.accept(4).await;
    let text = String::from_utf8_lossy(&connect);
    assert!(
        text.contains("tapkvm") && text.contains("wrong") && text.contains("/availability") && text.contains("offline"),
        "user, password, last will"
    );
    eventually("status shows the error", 10, || app.ha.mqtt.lock().unwrap().error.as_deref().is_some_and(|e| e.contains("password"))).await;

    // 2. Right password (settings change wakes the task immediately).
    app.db.set_setting("ha.mqtt_password", "right").unwrap();
    app.ha.notify_changed();
    let (mut c, _) = broker.accept(0).await;
    let id = crate::ha_mqtt::node_id(&app);
    let avail = format!("tapkvm/{id}/availability");
    let state_t = format!("tapkvm/{id}/state");
    let got = c.publishes_until(|g| g.iter().any(|(t, _, _)| *t == state_t)).await;
    let find = |t: &str| {
        got.iter()
            .find(|(x, _, _)| x == t)
            .unwrap_or_else(|| panic!("no publish to {t}: {:?}", got.iter().map(|g| &g.0).collect::<Vec<_>>()))
    };
    let (_, p, retain) = find(&format!("homeassistant/sensor/{id}/hdmi_input/config"));
    assert!(*retain, "discovery is retained");
    let cfg: Value = serde_json::from_slice(p).unwrap();
    assert_eq!(cfg["state_topic"], state_t);
    assert_eq!(find(&avail).1, b"online");
    // Control off: the switch and button are removed, recording is read-only.
    assert!(find(&format!("homeassistant/switch/{id}/recording/config")).1.is_empty());
    assert!(!find(&format!("homeassistant/binary_sensor/{id}/recording/config")).1.is_empty());
    let st: Value = serde_json::from_slice(&find(&state_t).1).unwrap();
    assert_eq!(st["viewers"], 0);
    assert_eq!(st["recording"], false);
    assert!(st["input"].is_string() && st.get("power_problem").is_some());
    eventually("connected", 5, || app.ha.mqtt.lock().unwrap().connected).await;

    // 3. A command while control is off is refused and audited.
    c.send(&format!("tapkvm/{id}/rescan/press"), b"PRESS").await;
    eventually("refusal audited", 5, || audit_has(&app, "ha.rescan", "refused")).await;
    assert!(sup.try_recv().is_err(), "no rescan happened");

    // 4. Allow control: reconnect, controls published, the button works.
    app.db.set_setting("ha.allow_control", "1").unwrap();
    app.ha.notify_changed();
    let offline = c.publishes_until(|g| g.iter().any(|(t, p, _)| *t == avail && p == b"offline")).await;
    assert!(!offline.is_empty(), "says offline before reconnecting");
    let (mut c, _) = broker.accept(0).await;
    let got = c.publishes_until(|g| g.iter().any(|(t, _, _)| *t == avail)).await;
    let sw = got.iter().find(|(t, _, _)| *t == format!("homeassistant/switch/{id}/recording/config")).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&sw.1).unwrap()["command_topic"], format!("tapkvm/{id}/recording/set"));
    c.send(&format!("tapkvm/{id}/rescan/press"), b"PRESS").await;
    let cmd = tokio::time::timeout(Duration::from_secs(5), sup.recv()).await.unwrap().unwrap();
    assert!(matches!(cmd, SupervisorCmd::Rescan));
    assert!(audit_has(&app, "input.rescan", "ok"));
    // Recording can't start without video: refused, audited, nothing breaks.
    c.send(&format!("tapkvm/{id}/recording/set"), b"ON").await;
    eventually("recording attempt audited", 5, || audit_has(&app, "recording.start", "no video")).await;
    assert!(app.db.audit_list(200, None, "").unwrap().iter().any(|r| r.actor == "homeassistant"));
    // Status changes are pushed without waiting for the 30 s timer.
    app.hub.update_status(|s| s.input = tapkvm_proto::InputState::Lost);
    let got = c.publishes_until(|g| g.iter().any(|(t, p, _)| *t == state_t && String::from_utf8_lossy(p).contains("No signal"))).await;
    assert!(!got.is_empty());
}

#[tokio::test]
async fn rtsp_over_udp_sends_only_to_the_signed_in_peer() {
    let (app, _rx) = test_app();
    let right = format!("right-{}", hex::encode(rand::random::<[u8; 8]>()));
    let port = free_port().await;
    app.db.set_setting("ha.rtsp_enabled", "1").unwrap();
    app.db.set_setting("ha.rtsp_port", &port.to_string()).unwrap();
    app.db.create_ha_login("Phone", "phone", &crate::ha::ha1("phone", &right)).unwrap();
    tokio::spawn(crate::rtsp::run(app.clone()));
    eventually("RTSP listening", 5, || app.ha.rtsp.lock().unwrap().listening == Some(port)).await;

    let rtp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let rtcp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (pr, pc) = (rtp.local_addr().unwrap().port(), rtcp.local_addr().unwrap().port());
    let base = format!("rtsp://127.0.0.1:{port}/stream");
    let t0 = format!("{base}/trackID=0");
    let mut c = Rtsp::connect(port).await;
    let (_, h, _) = c.req("DESCRIBE", &base, &[]).await;
    let www = hdr(&h, "WWW-Authenticate").to_string();
    let auth = |m: &str, u: &str| ("Authorization", digest("phone", &right, m, u, &www));
    // A destination= pointing elsewhere is ignored.
    let tr = format!("RTP/AVP;unicast;destination=192.0.2.1;client_port={pr}-{pc}");
    let (code, h, _) = c.req("SETUP", &t0, &[auth("SETUP", &t0), ("Transport", tr)]).await;
    assert_eq!(code, 200);
    let t = hdr(&h, "Transport").to_string();
    assert!(t.starts_with(&format!("RTP/AVP;unicast;client_port={pr}-{pc};server_port=")), "{t}");
    assert!(!t.contains("192.0.2.1"));
    let session = hdr(&h, "Session").split(';').next().unwrap().to_string();
    let (code, _, _) = c.req("PLAY", &base, &[auth("PLAY", &base), ("Session", session)]).await;
    assert_eq!(code, 200);
    app.hub.publish_video(&keyframe(), true, true, 1, false);

    let mut buf = [0u8; 2000];
    let mut types = vec![];
    loop {
        let (n, from) = tokio::time::timeout(Duration::from_secs(5), rtp.recv_from(&mut buf)).await.expect("RTP datagram").unwrap();
        assert_eq!(from.ip().to_string(), "127.0.0.1");
        assert_eq!(buf[1] & 0x7f, 96, "H.264 payload type");
        assert!(n <= 12 + 1400);
        types.push(buf[12] & 0x1f);
        if buf[1] & 0x80 != 0 {
            break;
        }
    }
    assert_eq!(&types[..2], &[7, 8], "SPS, PPS, then FU-A fragments");
    assert!(types[2..].iter().all(|t| *t == 28));
    // The RTSP connection closing ends the stream.
    drop(c);
    eventually("viewer gone", 5, || app.hub.viewer_count() == 0).await;
}

/// Security review T1/T2: connections that never sign in can't hold every slot,
/// and a signed request can't be reused for another URI.
#[tokio::test]
async fn rtsp_slots_need_a_login_and_signatures_are_bound() {
    let (app, _rx) = test_app();
    let right = format!("right-{}", hex::encode(rand::random::<[u8; 8]>()));
    let port = free_port().await;
    app.db.set_setting("ha.rtsp_enabled", "1").unwrap();
    app.db.set_setting("ha.rtsp_port", &port.to_string()).unwrap();
    app.db.create_ha_login("Home Assistant", "homeassistant", &crate::ha::ha1("homeassistant", &right)).unwrap();
    app.hub.publish_video(&keyframe(), true, true, 1, false);
    tokio::spawn(crate::rtsp::run(app.clone()));
    eventually("RTSP listening", 5, || app.ha.rtsp.lock().unwrap().listening == Some(port)).await;
    let base = format!("rtsp://127.0.0.1:{port}/stream");

    // Four idle connections from one address are the most it gets.
    let mut idle = vec![];
    for _ in 0..4 {
        idle.push(Rtsp::connect(port).await);
    }
    let mut fifth = Rtsp::connect(port).await;
    assert!(!fifth.fill().await, "fifth connection from the same address is closed at once");
    // Unsigned connections are dropped after the sign-in deadline.
    tokio::time::sleep(std::time::Duration::from_secs(11)).await;
    assert!(!idle[0].fill().await, "closed after 10 s without signing in");
    drop(idle);

    // A response signed for one URI doesn't work for another.
    let mut c = Rtsp::connect(port).await;
    let (_, h, _) = c.req("DESCRIBE", &base, &[]).await;
    let www = hdr(&h, "WWW-Authenticate").to_string();
    let other = format!("{base}/trackID=0");
    let (code, _, _) = c.req("DESCRIBE", &base, &[("Authorization", digest("homeassistant", &right, "DESCRIBE", &other, &www))]).await;
    assert_eq!(code, 401, "signature for another URI");
    let (code, _, _) = c.req("DESCRIBE", &base, &[("Authorization", digest("homeassistant", &right, "DESCRIBE", &base, &www))]).await;
    assert_eq!(code, 200);
}

/// A broker setting saved while the box connects (nothing waits for the
/// change then) still ends the session with the old settings.
#[tokio::test]
async fn a_change_during_the_mqtt_sign_in_is_not_missed() {
    let (app, _rx) = test_app();
    let (broker, port) = Broker::new().await;
    for (k, v) in [("mqtt_enabled", "1"), ("mqtt_host", "127.0.0.1"), ("mqtt_port", port.to_string().as_str())] {
        app.db.set_setting(&format!("ha.{k}"), v).unwrap();
    }
    let task = tokio::spawn(crate::ha_mqtt::run(app.clone()));
    let (s, _) = tokio::time::timeout(Duration::from_secs(20), broker.l.accept()).await.unwrap().unwrap();
    let mut c = BrokerConn { s };
    assert_eq!(c.read().await.0, 0x10, "CONNECT first");
    app.db.set_setting("ha.mqtt_enabled", "0").unwrap();
    app.ha.notify_changed();
    c.s.write_all(&[0x20, 2, 0, 0]).await.unwrap();
    let avail = format!("tapkvm/{}/availability", crate::ha_mqtt::node_id(&app));
    c.publishes_until(|g| g.iter().any(|(t, p, _)| *t == avail && p == b"offline")).await;
    eventually("off", 5, || !app.ha.mqtt.lock().unwrap().connected).await;
    task.abort();
}

/// D192: at an address change the open session is dead. It ends at once, and the box
/// signs in to the broker again; a wait after a failure ends too.
#[tokio::test]
async fn mqtt_connects_again_when_the_address_changes() {
    let (app, _rx) = test_app();
    let (broker, port) = Broker::new().await;
    for (k, v) in [("mqtt_enabled", "1"), ("mqtt_host", "127.0.0.1"), ("mqtt_port", port.to_string().as_str())] {
        app.db.set_setting(&format!("ha.{k}"), v).unwrap();
    }
    let task = tokio::spawn(crate::ha_mqtt::run(app.clone()));
    let (_first, _) = broker.accept(0).await;
    eventually("connected", 10, || app.ha.mqtt.lock().unwrap().connected).await;
    app.addresses.moved.send_modify(|n| *n += 1);
    let again = tokio::time::timeout(Duration::from_secs(4), broker.accept(4)).await;
    assert!(again.is_ok(), "no new session after the address change");
    // Refused: the task now waits 5 s before the next try. A change ends the wait.
    eventually("the refusal is seen", 5, || app.ha.mqtt.lock().unwrap().error.is_some()).await;
    app.addresses.moved.send_modify(|n| *n += 1);
    let t = Instant::now();
    broker.accept(0).await;
    assert!(t.elapsed() < Duration::from_secs(3), "waited {:?}", t.elapsed());
    task.abort();
}

/// MQTT turned off, or moved to another broker or prefix: the retained
/// discovery messages go, so Home Assistant has no dead device. Other changes
/// leave them, since the next session writes them again.
#[tokio::test]
async fn the_old_broker_forgets_the_device_when_mqtt_is_off_or_moves() {
    let old = "homeassistant";
    for (key, value, goes) in
        [("ha.mqtt_enabled", "0", true), ("ha.mqtt_prefix", "ha2", true), ("ha.mqtt_host", "", true), ("ha.allow_control", "1", false)]
    {
        let (app, _rx) = test_app();
        let (broker, port) = Broker::new().await;
        for (k, v) in [("mqtt_enabled", "1"), ("mqtt_host", "127.0.0.1"), ("mqtt_port", port.to_string().as_str())] {
            app.db.set_setting(&format!("ha.{k}"), v).unwrap();
        }
        let task = tokio::spawn(crate::ha_mqtt::run(app.clone()));
        let (mut c, _) = broker.accept(0).await;
        let id = crate::ha_mqtt::node_id(&app);
        let (state, avail) = (format!("tapkvm/{id}/state"), format!("tapkvm/{id}/availability"));
        let mut kept: std::collections::BTreeSet<String> = c
            .publishes_until(|g| g.iter().any(|(t, _, _)| *t == state))
            .await
            .into_iter()
            .filter(|p| p.2 && !p.1.is_empty())
            .map(|p| p.0)
            .collect();
        assert!(kept.iter().filter(|t| t.starts_with(old)).count() > 5, "{kept:?}");
        eventually("connected", 5, || app.ha.mqtt.lock().unwrap().connected).await;
        app.db.set_setting(key, value).unwrap();
        app.ha.notify_changed();
        let last: &[u8] = if goes { b"" } else { b"offline" };
        let sent = c.publishes_until(|g| g.iter().any(|(t, p, _)| *t == avail && p == last)).await;
        assert!(sent.iter().any(|(t, p, _)| *t == avail && p == b"offline"), "{key}: a dashboard that is open sees it go");
        for (t, p, retained) in sent {
            if retained && p.is_empty() {
                kept.remove(&t);
            }
        }
        if goes {
            assert!(kept.is_empty(), "{key}: {kept:?} stays");
        } else {
            assert!(kept.contains(&state) && kept.iter().filter(|t| t.starts_with(old)).count() > 5, "{key}: {kept:?}");
        }
        task.abort();
    }
}
