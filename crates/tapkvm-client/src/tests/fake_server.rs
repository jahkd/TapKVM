//! A stand-in TapKVM box for the client's tests (docs/PROTOCOL.md): HTTPS
//! with a self-signed certificate made when the test runs, the REST calls the
//! client makes, and the stream WebSocket played from a script. Optionally
//! without TLS, like the unencrypted local-network video link (D62).
//!
//! Plain threads and blocking sockets: each connection gets a thread, reads
//! one request, and answers it with what the test's handler says.
//! Used by the unit tests and, through `#[path]`, by `tests/cli.rs`.

#![allow(dead_code)] // each user of this file needs a different part of it

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex, OnceLock};
use tokio_tungstenite::tungstenite::{Message, WebSocket, handshake::derive_accept_key, protocol::Role};

pub trait Rw: Read + Write + Send {}
impl<T: Read + Write + Send> Rw for T {}
/// The server's side of a stream WebSocket.
pub type Ws = WebSocket<Box<dyn Rw>>;

/// An address where nothing answers, for a box that moved away from it. The port stays taken
/// until the tests end: all stand-in boxes have one certificate, so a box of another test at this
/// port would be taken for the one that moved.
pub fn left_address() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap().to_string();
    std::mem::forget(l);
    at
}

/// One HTTP request as the box received it.
#[derive(Debug, Clone)]
pub struct Req {
    pub method: String,
    /// Path with the query string.
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Req {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }
    /// `true` for this method and path (query string ignored).
    pub fn is(&self, method: &str, path: &str) -> bool {
        self.method == method && self.path.split('?').next() == Some(path)
    }
}

/// What the box answers.
pub enum Reply {
    /// Status and body (sent as JSON when it parses as JSON).
    Http(u16, Vec<u8>),
    /// Accept the WebSocket upgrade and run the script on it.
    Ws(Box<dyn FnOnce(&mut Ws) + Send>),
    /// Close the connection without an answer.
    Drop,
}

impl Reply {
    pub fn json(status: u16, v: serde_json::Value) -> Self {
        Reply::Http(status, v.to_string().into_bytes())
    }
    pub fn ws(script: impl FnOnce(&mut Ws) + Send + 'static) -> Self {
        Reply::Ws(Box::new(script))
    }
}

/// A certificate and its key (Ed25519), made fresh.
#[derive(Clone)]
pub struct Cert {
    pub der: Vec<u8>,
    key: Vec<u8>,
}

fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let n = content.len();
    let mut v = vec![tag];
    match n {
        0..=127 => v.push(n as u8),
        128..=255 => v.extend([0x81, n as u8]),
        _ => v.extend([0x82, (n >> 8) as u8, n as u8]),
    }
    v.extend_from_slice(content);
    v
}

fn seq(parts: &[&[u8]]) -> Vec<u8> {
    der(0x30, &parts.concat())
}

impl Cert {
    /// A new self-signed X.509 v3 certificate, as a TapKVM box makes its own.
    pub fn new() -> Self {
        let provider = tapkvm_reach::tls::provider();
        let mut seed = [0u8; 32];
        provider.secure_random.fill(&mut seed).unwrap();
        // PKCS#8 v1 wrapping of an Ed25519 seed (RFC 8410).
        let mut pkcs8 = vec![0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20];
        pkcs8.extend_from_slice(&seed);
        let signing = provider.key_provider.load_private_key(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8.clone()))).unwrap();
        let spki = signing.public_key().unwrap().as_ref().to_vec();
        let alg: &[u8] = &[0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70];
        let name = seq(&[&der(0x31, &seq(&[&[0x06, 0x03, 0x55, 0x04, 0x03], &der(0x0c, b"tapkvm-test")]))]);
        let validity = seq(&[&der(0x17, b"250101000000Z"), &der(0x18, b"20991231235959Z")]);
        let serial = der(0x02, &[0x01, seed[0] & 0x7f]);
        let tbs = seq(&[&[0xa0, 0x03, 0x02, 0x01, 0x02], &serial, alg, &name, &validity, &name, &spki]);
        let sig = signing.choose_scheme(&[rustls::SignatureScheme::ED25519]).unwrap().sign(&tbs).unwrap();
        let mut bits = vec![0u8];
        bits.extend_from_slice(&sig);
        Cert { der: seq(&[&tbs, alg, &der(0x03, &bits)]), key: pkcs8 }
    }

    /// One certificate for every test that doesn't care which.
    pub fn shared() -> Self {
        static C: OnceLock<Cert> = OnceLock::new();
        C.get_or_init(Cert::new).clone()
    }

    /// SHA-256 of the certificate: what the client pins (lowercase hex).
    pub fn fingerprint(&self) -> String {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(&self.der))
    }

    fn server_config(&self, versions: &[&'static rustls::SupportedProtocolVersion]) -> Arc<rustls::ServerConfig> {
        let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(tapkvm_reach::tls::provider()))
            .with_protocol_versions(versions)
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(self.der.clone())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key.clone())),
            )
            .unwrap();
        Arc::new(cfg)
    }
}

type Handler = Arc<dyn Fn(&Req) -> Reply + Send + Sync>;

/// A running stand-in box.
pub struct Server {
    /// `127.0.0.1:<port>`.
    pub addr: String,
    pub port: u16,
    /// The pinned fingerprint of its certificate (empty without TLS).
    pub fingerprint: String,
    /// `METHOD path` of every request, in order.
    pub log: Arc<Mutex<Vec<String>>>,
    /// The requests themselves.
    pub reqs: Arc<Mutex<Vec<Req>>>,
}

impl Server {
    /// HTTPS with the shared certificate.
    pub fn start(h: impl Fn(&Req) -> Reply + Send + Sync + 'static) -> Server {
        Self::run(Some(Cert::shared()), Arc::new(h))
    }

    /// HTTPS with this certificate.
    pub fn start_with(cert: Cert, h: impl Fn(&Req) -> Reply + Send + Sync + 'static) -> Server {
        Self::run(Some(cert), Arc::new(h))
    }

    /// No TLS: the unencrypted local-network video link (D62).
    pub fn start_plain(h: impl Fn(&Req) -> Reply + Send + Sync + 'static) -> Server {
        Self::run(None, Arc::new(h))
    }

    /// HTTPS that speaks only TLS 1.2 (older boxes and middleboxes).
    pub fn start_tls12(h: impl Fn(&Req) -> Reply + Send + Sync + 'static) -> Server {
        Self::run_with(Some(Cert::shared()), &[&rustls::version::TLS12], Arc::new(h))
    }

    fn run(cert: Option<Cert>, h: Handler) -> Server {
        Self::run_with(cert, rustls::DEFAULT_VERSIONS, h)
    }

    fn run_with(cert: Option<Cert>, versions: &[&'static rustls::SupportedProtocolVersion], h: Handler) -> Server {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let fingerprint = cert.as_ref().map(Cert::fingerprint).unwrap_or_default();
        let cfg = cert.map(|c| c.server_config(versions));
        let log = Arc::new(Mutex::new(vec![]));
        let reqs = Arc::new(Mutex::new(vec![]));
        let (log2, reqs2) = (log.clone(), reqs.clone());
        std::thread::spawn(move || {
            for tcp in l.incoming() {
                let Ok(tcp) = tcp else { continue };
                let (h, cfg, log, reqs) = (h.clone(), cfg.clone(), log2.clone(), reqs2.clone());
                std::thread::spawn(move || {
                    let _ = tcp.set_read_timeout(Some(std::time::Duration::from_secs(30)));
                    let s: Box<dyn Rw> = match cfg {
                        Some(cfg) => Box::new(rustls::StreamOwned::new(rustls::ServerConnection::new(cfg).unwrap(), tcp)),
                        None => Box::new(tcp),
                    };
                    serve(s, &*h, &log, &reqs);
                });
            }
        });
        Server { addr: format!("127.0.0.1:{port}"), port, fingerprint, log, reqs }
    }

    pub fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    pub fn requests(&self) -> Vec<Req> {
        self.reqs.lock().unwrap().clone()
    }
}

fn read_head(s: &mut dyn Rw) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) => head.push(b[0]),
            _ => return None,
        }
        if head.len() > 64 << 10 {
            return None;
        }
    }
    Some(head)
}

fn serve(mut s: Box<dyn Rw>, h: &dyn Fn(&Req) -> Reply, log: &Mutex<Vec<String>>, reqs: &Mutex<Vec<Req>>) {
    let Some(head) = read_head(&mut *s) else { return };
    let head = String::from_utf8_lossy(&head).to_string();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let (method, path) = (first.next().unwrap_or("").to_string(), first.next().unwrap_or("").to_string());
    let headers: Vec<(String, String)> =
        lines.filter_map(|l| l.split_once(':')).map(|(n, v)| (n.trim().to_string(), v.trim().to_string())).collect();
    let mut req = Req { method, path, headers, body: vec![] };
    let len: usize = req.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut body = vec![0u8; len];
    if s.read_exact(&mut body).is_err() {
        return;
    }
    req.body = body;
    log.lock().unwrap().push(format!("{} {}", req.method, req.path));
    reqs.lock().unwrap().push(req.clone());
    match h(&req) {
        Reply::Http(status, body) => {
            let ctype =
                if serde_json::from_slice::<serde_json::Value>(&body).is_ok() { "application/json" } else { "application/octet-stream" };
            let _ =
                write!(s, "HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(&body);
            let _ = s.flush();
        }
        Reply::Ws(script) => {
            let key = req.header("sec-websocket-key").unwrap_or("").to_string();
            let _ = write!(
                s,
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                derive_accept_key(key.as_bytes())
            );
            let _ = s.flush();
            let mut ws = WebSocket::from_raw_socket(s, Role::Server, None);
            script(&mut ws);
        }
        Reply::Drop => {}
    }
}

// ------------------------------------------------------------ stream scripts

/// Send a control message.
pub fn send(ws: &mut Ws, c: &tapkvm_proto::Control) {
    ws.send(Message::Text(c.to_json().into())).unwrap();
}

/// The next control message from the client (pongs and binary skipped
/// unless asked for).
pub fn recv(ws: &mut Ws) -> Option<tapkvm_proto::Control> {
    loop {
        match ws.read().ok()? {
            Message::Text(t) => return tapkvm_proto::Control::from_json(&t).ok(),
            Message::Close(_) => return None,
            _ => {}
        }
    }
}

/// The greeting and sign-in, as a box does it: `hello`, wait for `auth`
/// (its token returned), `auth_ok`.
pub fn greet(ws: &mut Ws, version: &str) -> String {
    use tapkvm_proto::Control;
    send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: version.into() });
    let token = match recv(ws) {
        Some(Control::Auth { token }) => token,
        other => panic!("expected auth, got {other:?}"),
    };
    send(ws, &Control::AuthOk { user: "viewer".into(), role: "operator".into(), device_id: Some(7) });
    token
}

/// A media frame as the box sends it.
pub fn frame(ws: &mut Ws, kind: tapkvm_proto::MediaKind, flags: u8, generation: u16, pts_us: u64, payload: &[u8]) {
    let h = tapkvm_proto::FrameHeader { kind, flags, generation, pts_us };
    ws.send(Message::Binary(h.encode(payload).into())).unwrap();
}

/// Wait until the client closes (or the connection ends).
pub fn until_closed(ws: &mut Ws) {
    while let Ok(m) = ws.read() {
        if matches!(m, Message::Close(_)) {
            break;
        }
    }
}

/// A fresh folder for one test's files.
pub fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("tapkvm-client-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
