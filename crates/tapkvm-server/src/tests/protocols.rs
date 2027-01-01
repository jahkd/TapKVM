//! The RTSP server (D43) over real TCP: every request in every
//! state of an RTSP session, the listener's own refusals.

use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn free_port() -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap().port()
}

// ------------------------------------------------------------------ RTSP

struct Rtsp {
    s: TcpStream,
    buf: Vec<u8>,
    cseq: u32,
    www: String,
}

type Reply = (u16, Vec<(String, String)>, String);

impl Rtsp {
    async fn connect(port: u16) -> Self {
        Self { s: TcpStream::connect(("127.0.0.1", port)).await.unwrap(), buf: vec![], cseq: 0, www: String::new() }
    }

    async fn fill(&mut self) -> bool {
        let mut t = [0u8; 8192];
        match tokio::time::timeout(Duration::from_secs(8), self.s.read(&mut t)).await {
            Ok(Ok(n)) if n > 0 => {
                self.buf.extend_from_slice(&t[..n]);
                true
            }
            _ => false,
        }
    }

    /// Send a request; skip interleaved packets until the reply.
    async fn req(&mut self, method: &str, uri: &str, extra: &[(&str, String)]) -> Reply {
        self.cseq += 1;
        let mut r = format!("{method} {uri} RTSP/1.0\r\nCSeq: {}\r\n", self.cseq);
        for (k, v) in extra {
            r.push_str(&format!("{k}: {v}\r\n"));
        }
        r.push_str("\r\n");
        self.s.write_all(r.as_bytes()).await.unwrap();
        loop {
            while self.buf.first() == Some(&b'$') && self.buf.len() >= 4 {
                let n = 4 + u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize;
                if self.buf.len() < n {
                    break;
                }
                self.buf.drain(..n);
            }
            if self.buf.first() != Some(&b'$')
                && let Some(end) = self.buf.windows(4).position(|w| w == b"\r\n\r\n")
            {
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

    /// A request signed with the login (asking for a challenge first).
    async fn signed(&mut self, method: &str, uri: &str, extra: &[(&str, String)]) -> Reply {
        if self.www.is_empty() {
            let (code, h, _) = self.req("OPTIONS", uri, &[]).await;
            assert_eq!(code, 200);
            let _ = h;
            let (code, h, _) = self.req("GET_PARAMETER", uri, &[]).await;
            assert_eq!(code, 401);
            self.www = hdr(&h, "WWW-Authenticate").to_string();
        }
        let p = crate::rtsp::parse_digest(&self.www).unwrap();
        let nonce = &p["nonce"];
        let ha2 = crate::ha::md5_hex(&format!("{method}:{uri}"));
        let resp = crate::ha::md5_hex(&format!("{}:{nonce}:{ha2}", crate::ha::ha1("ha", &RTSP_PW)));
        let auth = format!(r#"Digest username="ha", realm="TapKVM", nonce="{nonce}", uri="{uri}", response="{resp}""#);
        let mut all = vec![("Authorization", auth)];
        all.extend(extra.iter().cloned());
        self.req(method, uri, &all).await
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

fn keyframe() -> Vec<u8> {
    let mut v = vec![0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0xac, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, 0, 0, 0, 1, 0x65];
    v.extend((0..200u32).map(|i| (i % 251) as u8 | 1));
    v
}

/// The RTSP login password of these tests, random for each test run.
static RTSP_PW: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| format!("pw-{}", hex::encode(rand::random::<[u8; 8]>())));

async fn rtsp_app(port: u16) -> Arc<App> {
    let (app, _rx) = test_app();
    app.db.set_setting("ha.rtsp_enabled", "1").unwrap();
    app.db.set_setting("ha.rtsp_port", &port.to_string()).unwrap();
    app.db.create_ha_login("HA", "ha", &crate::ha::ha1("ha", &RTSP_PW)).unwrap();
    tokio::spawn(crate::rtsp::run(app.clone()));
    eventually("RTSP listening", 5, || app.ha.rtsp.lock().unwrap().listening == Some(port)).await;
    app
}

/// Before PLAY: unknown paths, tracks and methods, PLAY without a track,
/// keep-alives and a TEARDOWN that ends the connection.
#[tokio::test]
async fn rtsp_requests_before_play() {
    let port = free_port().await;
    let app = rtsp_app(port).await;
    let base = format!("rtsp://127.0.0.1:{port}/stream");
    let mut c = Rtsp::connect(port).await;
    let other = format!("rtsp://127.0.0.1:{port}/other");
    assert_eq!(c.signed("DESCRIBE", &other, &[]).await.0, 404, "only the one stream");
    assert_eq!(
        c.signed("SETUP", &base, &[("Transport", "RTP/AVP/TCP;unicast;interleaved=0-1".into())]).await.0,
        404,
        "SETUP names a track"
    );
    assert_eq!(c.signed("PLAY", &base, &[]).await.0, 455, "nothing set up yet");
    let (code, h, _) = c.signed("GET_PARAMETER", &base, &[]).await;
    assert_eq!(code, 200);
    assert!(!hdr(&h, "Session").is_empty());
    assert_eq!(c.signed("ANNOUNCE", &base, &[]).await.0, 501);
    // Interleaved data before PLAY is skipped, not misread as a request.
    c.s.write_all(b"$\x01\x00\x02hi").await.unwrap();
    assert_eq!(c.signed("TEARDOWN", &base, &[]).await.0, 200);
    assert!(!c.fill().await, "the connection is closed after TEARDOWN");
    assert_eq!(app.hub.viewer_count(), 0);
}

/// Video and audio over the RTSP connection, requests while streaming,
/// sender reports, and TEARDOWN.
#[tokio::test]
async fn rtsp_streams_video_and_audio_with_sender_reports() {
    let port = free_port().await;
    let app = rtsp_app(port).await;
    app.hub.publish_video(&keyframe(), true, true, 1, false);
    let base = format!("rtsp://127.0.0.1:{port}/stream");
    let mut c = Rtsp::connect(port).await;
    for (t, il) in [(0, "0-1"), (1, "2-3")] {
        let u = format!("{base}/trackID={t}");
        let (code, h, _) = c.signed("SETUP", &u, &[("Transport", format!("RTP/AVP/TCP;unicast;interleaved={il}"))]).await;
        assert_eq!(code, 200, "track {t}");
        assert!(hdr(&h, "Transport").contains(&format!("interleaved={il}")));
    }
    let (code, h, _) = c.signed("PLAY", &base, &[]).await;
    assert_eq!(code, 200);
    let info = hdr(&h, "RTP-Info");
    assert!(info.contains("trackID=0;seq=") && info.contains("trackID=1;seq="), "{info}");
    eventually("a viewer", 5, || app.hub.viewer_count() == 1).await;

    // The cached keyframe, then an audio packet on its own channel.
    let (ch, _) = c.packet().await.unwrap();
    assert_eq!(ch, 0);
    app.hub.publish_audio(&[0xfc, 1, 2, 3], 1);
    app.hub.publish_audio(&[], 1);
    let mut audio = None;
    for _ in 0..20 {
        let (ch, p) = c.packet().await.unwrap();
        if ch == 2 {
            audio = Some(p);
            break;
        }
    }
    let p = audio.expect("an audio packet");
    assert_eq!(p[1] & 0x7f, 97, "Opus");
    assert_eq!(&p[12..], [0xfc, 1, 2, 3]);

    // Requests while streaming.
    assert_eq!(c.req("OPTIONS", &base, &[]).await.0, 200);
    assert_eq!(c.req("SET_PARAMETER", &base, &[]).await.0, 200);
    assert_eq!(c.req("DESCRIBE", &base, &[]).await.0, 455);
    c.s.write_all(b"$\x01\x00\x04rtcp").await.unwrap();

    // A sender report for each track that has sent something (every 5 s).
    let mut reports = std::collections::HashSet::new();
    let deadline = Instant::now() + Duration::from_secs(12);
    while reports.len() < 2 && Instant::now() < deadline {
        let (ch, p) = c.packet().await.unwrap();
        if ch % 2 == 1 {
            assert_eq!(p[1], 200, "RTCP sender report");
            reports.insert(ch);
        }
    }
    assert_eq!(reports.len(), 2, "{reports:?}");
    assert_eq!(c.req("TEARDOWN", &base, &[]).await.0, 200);
    eventually("the viewer is gone", 5, || app.hub.viewer_count() == 0).await;
}

/// A full box refuses PLAY; a port that is taken is reported.
#[tokio::test]
async fn rtsp_full_box_and_taken_port() {
    let port = free_port().await;
    let app = rtsp_app(port).await;
    let held: Vec<_> = (0..app.cfg.server.max_viewers)
        .map(|i| app.hub.register(format!("v{i}"), None, "x".into(), "linux".into(), "10.0.0.1".into()))
        .collect();
    let base = format!("rtsp://127.0.0.1:{port}/stream");
    let mut c = Rtsp::connect(port).await;
    let u = format!("{base}/trackID=0");
    assert_eq!(c.signed("SETUP", &u, &[("Transport", "RTP/AVP/TCP;unicast;interleaved=0-1".into())]).await.0, 200);
    assert_eq!(c.signed("PLAY", &base, &[]).await.0, 453, "no room for another viewer");
    // D266: with more places on the page, the same player can start.
    app.db.set_setting("server.max_viewers", &(app.cfg.server.max_viewers + 1).to_string()).unwrap();
    assert_eq!(c.signed("PLAY", &base, &[]).await.0, 200, "the setting of the page counts here too");
    drop(held);

    // Another listener holds the port: the status says so.
    let taken = std::net::TcpListener::bind(("::", 0)).or_else(|_| std::net::TcpListener::bind(("0.0.0.0", 0))).unwrap();
    let busy = taken.local_addr().unwrap().port();
    let (app, _rx) = test_app();
    app.db.set_setting("ha.rtsp_enabled", "1").unwrap();
    app.db.set_setting("ha.rtsp_port", &busy.to_string()).unwrap();
    tokio::spawn(crate::rtsp::run(app.clone()));
    eventually("the error is shown", 5, || {
        app.ha.rtsp.lock().unwrap().error.as_deref().is_some_and(|e| e.starts_with(&format!("port {busy}")))
    })
    .await;
    assert_eq!(app.ha.rtsp.lock().unwrap().listening, None);
}
