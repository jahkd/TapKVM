//! RTSP (D43) and VNC (D128) servers over real TCP: every request in every
//! state of an RTSP session, the listener's own refusals, and VNC from the
//! listener through the TLS handshake into a session and out again.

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

// ------------------------------------------------------------------- VNC

#[cfg(feature = "vnc")]
mod vnc {
    use super::*;

    fn tls_app(name: &str) -> (Arc<App>, rustls::pki_types::CertificateDer<'static>) {
        let dir = crate::testtmp::dir(&format!("proto-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let kp = rcgen::KeyPair::generate().unwrap();
        let cert = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap().self_signed(&kp).unwrap();
        std::fs::write(dir.join("cert.pem"), cert.pem()).unwrap();
        std::fs::write(dir.join("key.pem"), kp.serialize_pem()).unwrap();
        let mut cfg = Config::default();
        cfg.network.netd_socket.clear();
        cfg.server.data_dir = dir;
        cfg.server.bind = "127.0.0.1".into();
        (test_app_with(cfg).0, cert.der().clone())
    }

    fn connector(cert: rustls::pki_types::CertificateDer<'static>) -> tokio_rustls::TlsConnector {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert).unwrap();
        let client = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        tokio_rustls::TlsConnector::from(Arc::new(client))
    }

    /// The RFB greeting, VeNCrypt 0.2 and X509Plain: up to TLS.
    async fn to_tls(s: &mut TcpStream) {
        let mut ver = [0u8; 12];
        s.read_exact(&mut ver).await.unwrap();
        s.write_all(&ver).await.unwrap();
        let mut types = [0u8; 2];
        s.read_exact(&mut types).await.unwrap();
        s.write_all(&[19, 0, 2]).await.unwrap();
        let mut b = [0u8; 4];
        s.read_exact(&mut b).await.unwrap();
        assert_eq!(b, [0, 2, 0, 1], "VeNCrypt 0.2 accepted, one sub-type");
        assert_eq!(s.read_u32().await.unwrap(), 262);
        s.write_all(&262u32.to_be_bytes()).await.unwrap();
        assert_eq!(s.read_u8().await.unwrap(), 1);
    }

    /// The listener (on while turned on), the handshake, a session and its
    /// audited end; an app that speaks another RFB version is dropped.
    #[tokio::test]
    async fn vnc_from_the_listener_to_the_end_of_a_session() {
        let (app, cert) = tls_app("vnc");
        let port = free_port().await;
        app.db.set_setting("vnc.port", &port.to_string()).unwrap();
        app.db.set_setting("vnc.enabled", "1").unwrap();
        crate::vnc::start(app.clone());
        let addr = format!("127.0.0.1:{port}");
        let mut s = loop {
            if let Ok(s) = TcpStream::connect(&addr).await {
                break s;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        to_tls(&mut s).await;
        let mut t = connector(cert).connect("localhost".try_into().unwrap(), s).await.unwrap();
        let (u, p) = (b"admin", ADMIN_PW.as_str().as_bytes());
        let mut m = (u.len() as u32).to_be_bytes().to_vec();
        m.extend_from_slice(&(p.len() as u32).to_be_bytes());
        m.extend_from_slice(u);
        m.extend_from_slice(p);
        t.write_all(&m).await.unwrap();
        assert_eq!(t.read_u32().await.unwrap(), 0, "signed in");
        t.write_all(&[1]).await.unwrap();
        let mut init = [0u8; 24];
        t.read_exact(&mut init).await.unwrap();
        assert_eq!(&init[..4], [5, 0, 2, 208], "1280×720 before the first frame");
        eventually("a VNC viewer", 5, || app.hub.viewers_json().iter().any(|v| v["platform"] == "vnc")).await;
        drop(t);
        eventually("the end is audited", 10, || app.db.audit_list(0, None, "").unwrap().iter().any(|e| e.action == "vnc.end")).await;
        let end = app.db.audit_list(0, None, "").unwrap().into_iter().find(|e| e.action == "vnc.end").unwrap();
        assert_eq!(end.actor, "admin");
        assert!(end.target.starts_with("after ") && end.target.ends_with("s: closed"), "{}", end.target);

        // RFB 3.3 is not served.
        let mut s = TcpStream::connect(&addr).await.unwrap();
        let mut ver = [0u8; 12];
        s.read_exact(&mut ver).await.unwrap();
        s.write_all(b"RFB 003.003\n").await.unwrap();
        let mut rest = vec![];
        let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut rest)).await;
        assert!(rest.is_empty(), "nothing more after a wrong version");

        // Turned off: the listener closes within a few seconds.
        app.db.set_setting("vnc.enabled", "0").unwrap();
        let mut closed = false;
        for _ in 0..100 {
            if TcpStream::connect(&addr).await.is_err() {
                closed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(closed, "no longer listening");
    }

    /// Every way the handshake can go wrong before a password is checked.
    #[tokio::test]
    async fn vnc_handshake_refusals() {
        let (app, cert) = tls_app("vnc-hs");
        let acceptor = crate::vnc::acceptor(&app).unwrap();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let server = {
            let app = app.clone();
            tokio::spawn(async move {
                let mut out = vec![];
                for _ in 0..4 {
                    let (s, _) = l.accept().await.unwrap();
                    out.push(crate::vnc::handshake(&app, acceptor.clone(), s, "127.0.0.1").await.map(|_| ()).unwrap_err());
                }
                out
            })
        };
        async fn greet(addr: SocketAddr) -> TcpStream {
            let mut s = TcpStream::connect(addr).await.unwrap();
            let mut ver = [0u8; 12];
            s.read_exact(&mut ver).await.unwrap();
            s
        }
        // Another RFB version.
        let mut s = greet(addr).await;
        s.write_all(b"RFB 003.007\n").await.unwrap();
        drop(s);
        // VeNCrypt 0.1.
        let mut s = greet(addr).await;
        s.write_all(b"RFB 003.008\n").await.unwrap();
        let mut b = [0u8; 2];
        s.read_exact(&mut b).await.unwrap();
        s.write_all(&[19, 0, 1]).await.unwrap();
        let mut b = [0u8; 3];
        s.read_exact(&mut b).await.unwrap();
        assert_eq!(b, [0, 2, 1], "0.2 offered, 0.1 refused");
        drop(s);
        // Another sub-type (plain, without TLS).
        let mut s = greet(addr).await;
        s.write_all(b"RFB 003.008\n").await.unwrap();
        let mut b = [0u8; 2];
        s.read_exact(&mut b).await.unwrap();
        s.write_all(&[19, 0, 2]).await.unwrap();
        let mut b = [0u8; 8];
        s.read_exact(&mut b).await.unwrap();
        s.write_all(&256u32.to_be_bytes()).await.unwrap();
        assert_eq!(s.read_u8().await.unwrap(), 0, "refused");
        drop(s);
        // A username longer than any account's, after TLS.
        let mut s = greet(addr).await;
        s.write_all(b"RFB 003.008\n").await.unwrap();
        let mut b = [0u8; 2];
        s.read_exact(&mut b).await.unwrap();
        s.write_all(&[19, 0, 2]).await.unwrap();
        let mut b = [0u8; 8];
        s.read_exact(&mut b).await.unwrap();
        s.write_all(&262u32.to_be_bytes()).await.unwrap();
        assert_eq!(s.read_u8().await.unwrap(), 1);
        let mut t = connector(cert).connect("localhost".try_into().unwrap(), s).await.unwrap();
        t.write_all(&[0, 0, 4, 0, 0, 0, 0, 1]).await.unwrap();
        let mut rest = vec![];
        let _ = tokio::time::timeout(Duration::from_secs(5), t.read_to_end(&mut rest)).await;

        let out = server.await.unwrap();
        assert!(out[0].contains("not RFB 3.8"), "{}", out[0]);
        assert!(out[1].contains("VeNCrypt 0.1"), "{}", out[1]);
        assert!(out[2].contains("X509Plain"), "{}", out[2]);
        assert_eq!(out[3], "username or password too long");
    }

    fn video(app: &App, w: u32) {
        app.hub.set_video_config(Some(tapkvm_proto::VideoConfig {
            codec: "avc1.42c01f".into(),
            width: w,
            height: w,
            fps: 30,
            bitrate_kbps: 1000,
            level: 0,
        }));
    }

    /// A signed-in session over an in-memory pipe, past ServerInit.
    async fn session(app: &Arc<App>, encodings: &[i32]) -> (tokio::io::DuplexStream, tokio::task::JoinHandle<String>) {
        app.db.set_setting("vnc.enabled", "1").unwrap();
        let who = crate::vnc::sign_in(app, "10.0.0.9", "admin", ADMIN_PW.as_str()).await.unwrap();
        let (mut ours, theirs) = tokio::io::duplex(1 << 20);
        let task = {
            let app = app.clone();
            tokio::spawn(async move { crate::vnc::session(&app, theirs, &who).await })
        };
        ours.write_all(&[1]).await.unwrap();
        let mut init = [0u8; 24];
        ours.read_exact(&mut init).await.unwrap();
        let mut name = vec![0u8; u32::from_be_bytes(init[20..24].try_into().unwrap()) as usize];
        ours.read_exact(&mut name).await.unwrap();
        let mut m = vec![2u8, 0];
        m.extend_from_slice(&(encodings.len() as u16).to_be_bytes());
        for e in encodings {
            m.extend_from_slice(&e.to_be_bytes());
        }
        ours.write_all(&m).await.unwrap();
        eventually("a viewer", 5, || app.hub.viewers_json().len() == 1).await;
        (ours, task)
    }

    async fn ended(task: tokio::task::JoinHandle<String>) -> String {
        tokio::time::timeout(Duration::from_secs(10), task).await.expect("the session ended").unwrap()
    }

    const H264: i32 = 50;
    const DESKTOP_SIZE: i32 = -223;

    /// Keyframes every 50 ms until dropped (the first may come before the app's encodings are read).
    fn keyframes(app: &Arc<App>) -> tokio::task::JoinHandle<()> {
        let app = app.clone();
        tokio::spawn(async move {
            loop {
                app.hub.publish_video(&[0, 0, 0, 1, 0x65, 1], true, true, 0, false);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
    }

    async fn read16(c: &mut tokio::io::DuplexStream) -> [u8; 16] {
        let mut m = [0u8; 16];
        tokio::time::timeout(Duration::from_secs(10), c.read_exact(&mut m)).await.expect("an update in time").unwrap();
        m
    }

    /// The picture changes size: an app that listed DesktopSize is told the
    /// new size; one that didn't is asked to connect again.
    #[tokio::test]
    async fn vnc_picture_size_changes() {
        let (app, _rx) = test_app();
        video(&app, 64);
        let (mut c, task) = session(&app, &[H264, DESKTOP_SIZE]).await;
        video(&app, 128);
        let frames = keyframes(&app);
        let m = read16(&mut c).await;
        assert_eq!(&m[..4], [0, 0, 0, 1], "one rectangle");
        assert_eq!(&m[8..12], [0, 128, 0, 128], "the new size");
        assert_eq!(i32::from_be_bytes(m[12..16].try_into().unwrap()), DESKTOP_SIZE);
        // An H.264 frame is sent once the app asks for one.
        c.write_all(&[3, 0, 0, 0, 0, 0, 0, 128, 0, 128]).await.unwrap();
        let m = read16(&mut c).await;
        assert_eq!(i32::from_be_bytes(m[12..16].try_into().unwrap()), H264);
        frames.abort();
        drop(c);
        assert_eq!(ended(task).await, "closed");

        let (app, _rx) = test_app();
        video(&app, 64);
        let (_c, task) = session(&app, &[H264]).await;
        video(&app, 128);
        let frames = keyframes(&app);
        assert_eq!(ended(task).await, "the picture changed size. Connect again");
        frames.abort();
    }

    /// A colour format TapKVM can't fill ends the session with a reason.
    #[tokio::test]
    async fn vnc_unusable_colour_format() {
        let (app, _rx) = test_app();
        video(&app, 64);
        let (mut c, task) = session(&app, &[0]).await;
        // 8 bits, not true colour (a palette).
        let mut m = vec![0u8, 0, 0, 0, 8, 8, 0, 0];
        m.extend_from_slice(&[0; 12]);
        c.write_all(&m).await.unwrap();
        assert_eq!(ended(task).await, "the app asked for a colour format TapKVM cannot fill (8 bits, true colour false)");
        assert!(app.hub.viewers_json().is_empty());
    }

    /// Ended from the admin page; control is released with it.
    #[tokio::test]
    async fn vnc_kick_and_live_checks() {
        let (app, _rx) = test_app();
        video(&app, 64);
        let (_c, task) = session(&app, &[H264]).await;
        let id = app.hub.viewers_json()[0]["id"].as_u64().unwrap();
        assert!(app.hub.kick(id));
        assert_eq!(ended(task).await, "ended from the admin page");

        // Turned off: the next check ends it.
        let (_c, task) = session(&app, &[H264]).await;
        app.db.set_setting("vnc.enabled", "0").unwrap();
        assert_eq!(ended(task).await, "VNC turned off");
    }
}
