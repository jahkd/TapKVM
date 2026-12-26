//! Off-box audit forwarding (DECISIONS.md D114).
//!
//! Every audit-trail entry can also be sent to a machine the device doesn't
//! control (a syslog server, a SIEM, a log service), so the record survives
//! even if the device is lost, wiped or tampered with. This is the copy an
//! auditor asks for; the hash chain on the device stays the primary record.
//!
//! * **Never blocks.** [`offer`] puts the entry in a bounded queue
//!   ([`QUEUE`] entries) with `try_send` and returns at once. When the queue is
//!   full (the receiver is down for a long time) the entry is counted as
//!   dropped, never waited for: requests and video can't stall on logging.
//!   Dropped entries stay in the local audit trail.
//! * **Targets** (setting `audit.forward.target`):
//!   - `udp://host:port`: RFC 5424 over UDP (RFC 5426), one datagram each;
//!   - `tcp://host:port`: RFC 5424 with octet counting (RFC 6587);
//!   - `tls://host:port`: the same over TLS (RFC 5425); the certificate is
//!     checked against the system's CA bundle, or pinned with
//!     `audit.forward.tls_fingerprint` (SHA-256 of the certificate) for a
//!     self-signed collector;
//!   - `https://…`: a webhook, JSON batches (up to [`BATCH`] entries, at most
//!     every two seconds) through `curl`, like the alerts (D39).
//! * **Message:** `<PRI>1 TIME HOST tapkvm-server - audit [tapkvm-audit@32473
//!   id="…" actor="…" ip="…" action="…" target="…" result="…" hash="…"]
//!   actor@ip action target -> result`. 32473 is the private enterprise number
//!   RFC 5612 sets aside for documentation; `hash` is the entry's link in the
//!   audit chain, so the receiver can verify the chain from its copy.
//! * While a stream target is unreachable, entries wait in the queue and the
//!   connection is retried with a growing pause (up to a minute).
//! * A stream can die without a word, for example when the box gets another address
//!   (D192). The entries that the receiver's system has not confirmed are kept and
//!   sent again on the next connection, so an entry can arrive twice (same `id` and
//!   `hash`), but it is not lost.

use crate::app::App;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

/// Entries waiting to be sent. About 1,000 × ~300 bytes: a few hundred KB of RAM at most.
pub const QUEUE: usize = 1000;
/// Webhook entries per request.
pub const BATCH: usize = 100;
/// syslog facility `local4` (20) for security/audit messages, severity
/// notice (5) for success and warning (4) for anything else.
const FACILITY: u8 = 20;

/// One audit-trail entry, as written.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Record {
    pub id: i64,
    pub ts: i64,
    pub actor: String,
    pub ip: String,
    pub action: String,
    pub target: String,
    pub result: String,
    pub hash: String,
}

static TX: OnceLock<mpsc::Sender<Record>> = OnceLock::new();
static SENT: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
static LAST_SENT: AtomicU64 = AtomicU64::new(0);

/// Hand an entry to the forwarder (called by `Db::audit` after the write).
/// Never blocks; a full queue counts a drop.
pub fn offer(r: Record) {
    if let Some(tx) = TX.get() {
        offer_to(tx, r);
    }
}

/// False when the entry was dropped (and counted).
fn offer_to(tx: &mpsc::Sender<Record>, r: Record) -> bool {
    let taken = tx.try_send(r).is_ok();
    if !taken {
        DROPPED.fetch_add(1, Relaxed);
    }
    taken
}

/// Where entries go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Udp(String),
    Tcp(String),
    Tls { addr: String, host: String },
    Webhook(String),
}

/// Parse `audit.forward.target`. Empty: forwarding off.
pub fn parse_target(t: &str) -> Result<Option<Target>, String> {
    let t = t.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if t.len() > 500 || t.chars().any(|c| c.is_control() || c == ' ') {
        return Err("audit forwarding: not a valid target".into());
    }
    if t.starts_with("https://") {
        return Ok(Some(Target::Webhook(t.into())));
    }
    let (scheme, rest) = t.split_once("://").ok_or("audit forwarding: start with udp://, tcp://, tls:// or https://")?;
    match scheme {
        "udp" | "tcp" | "tls" => {}
        "http" => return Err("audit forwarding: use https:// (entries must not cross the network in clear text)".into()),
        _ => return Err("audit forwarding: start with udp://, tcp://, tls:// or https://".into()),
    }
    let (host, port) = rest.rsplit_once(':').ok_or("audit forwarding: give host:port")?;
    let port: u16 = port.parse().map_err(|_| "audit forwarding: bad port")?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() || host.contains(['/', '@', '?', '#']) || port == 0 {
        return Err("audit forwarding: give host:port".into());
    }
    let addr = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    match scheme {
        "udp" => Ok(Some(Target::Udp(addr))),
        "tcp" => Ok(Some(Target::Tcp(addr))),
        _ => Ok(Some(Target::Tls { addr, host: host.into() })),
    }
}

/// A SHA-256 certificate fingerprint as hex (colons and case allowed); empty is fine.
pub fn parse_fingerprint(f: &str) -> Result<Option<[u8; 32]>, String> {
    let h: String = f.chars().filter(|c| *c != ':' && !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    if h.is_empty() {
        return Ok(None);
    }
    let v = hex::decode(&h).map_err(|_| "certificate fingerprint: SHA-256 in hex".to_string())?;
    v.try_into().map(Some).map_err(|_| "certificate fingerprint: SHA-256 is 32 bytes (64 hex digits)".to_string())
}

/// The RFC 5424 message for one entry.
pub fn format_5424(r: &Record, host: &str) -> String {
    let sev = if r.result == "ok" { 5 } else { 4 };
    // SD-PARAM values escape `"`, `\` and `]` (RFC 5424 §6.3.3).
    let sd = |s: &str| -> String {
        s.chars().filter(|c| !c.is_control()).flat_map(|c| if matches!(c, '"' | '\\' | ']') { vec!['\\', c] } else { vec![c] }).collect()
    };
    let plain = |s: &str| -> String { s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect() };
    let host: String = host.chars().filter(|c| c.is_ascii_graphic()).take(255).collect();
    format!(
        "<{}>1 {} {} tapkvm-server - audit [tapkvm-audit@32473 id=\"{}\" actor=\"{}\" ip=\"{}\" action=\"{}\" target=\"{}\" result=\"{}\" hash=\"{}\"] {}@{} {} {} -> {}",
        FACILITY * 8 + sev,
        crate::events::fmt_ts(r.ts),
        if host.is_empty() { "-".into() } else { host },
        r.id,
        sd(&r.actor),
        sd(&r.ip),
        sd(&r.action),
        sd(&r.target),
        sd(&r.result),
        sd(&r.hash),
        plain(&r.actor),
        plain(&r.ip),
        plain(&r.action),
        plain(&r.target),
        plain(&r.result),
    )
}

/// RFC 6587 octet counting: `LEN SP MSG`.
pub fn frame(msg: &str) -> Vec<u8> {
    format!("{} {msg}", msg.len()).into_bytes()
}

/// For the settings page.
pub fn status() -> serde_json::Value {
    serde_json::json!({
        "sent": SENT.load(Relaxed),
        "dropped": DROPPED.load(Relaxed),
        "queued": TX.get().map(|t| QUEUE - t.capacity()).unwrap_or(0),
        "queue_size": QUEUE,
        "last_sent": match LAST_SENT.load(Relaxed) { 0 => serde_json::Value::Null, t => t.into() },
        "last_error": LAST_ERROR.lock().ok().and_then(|e| e.clone()),
    })
}

fn set_error(e: Option<String>) {
    if let Some(m) = &e {
        tracing::warn!(target: "audit_forward", "audit forwarding: {m}");
    }
    if let Ok(mut l) = LAST_ERROR.lock() {
        *l = e;
    }
}

fn sent(n: u64) {
    SENT.fetch_add(n, Relaxed);
    LAST_SENT.store(crate::db::unix_now() as u64, Relaxed);
}

/// An open stream to a syslog receiver.
enum Conn {
    Tcp(tokio::net::TcpStream),
    Tls(Box<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>),
}

impl Conn {
    /// Did the receiver's system confirm every byte? Yes where the system cannot tell.
    fn confirmed(&self) -> bool {
        self.unsent() == 0
    }

    /// The bytes that the receiver's system did not confirm yet.
    fn unsent(&self) -> i32 {
        let s = match self {
            Conn::Tcp(s) => s,
            Conn::Tls(s) => s.get_ref().0,
        };
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            let mut waiting: libc::c_int = 0;
            // SAFETY: the socket is open, and SIOCOUTQ (the same number as TIOCOUTQ) writes one int.
            let r = unsafe { libc::ioctl(s.as_raw_fd(), libc::TIOCOUTQ, &mut waiting) };
            if r == 0 { waiting } else { 0 }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = s;
            0
        }
    }

    async fn send(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        match self {
            Conn::Tcp(s) => s.write_all(bytes).await,
            Conn::Tls(s) => {
                s.write_all(bytes).await?;
                s.flush().await
            }
        }
    }
}

/// The open stream, and the entries written to it that are not confirmed yet.
struct Stream {
    target: Target,
    conn: Conn,
    unconfirmed: VecDeque<Record>,
    /// Did the receiver confirm anything on this connection?
    works: bool,
}

impl Stream {
    /// Write one entry. `false`: the connection is lost.
    async fn send(&mut self, r: &Record, host: &str) -> bool {
        // Never more than a queue of them: a receiver that is far behind gets time.
        let mut watch = Progress { left: i32::MAX, since: Instant::now() };
        while !self.conn.confirmed() && self.unconfirmed.len() >= QUEUE {
            if watch.stalled(self.conn.unsent(), Instant::now()) {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if self.conn.confirmed() {
            self.works |= !self.unconfirmed.is_empty();
            self.unconfirmed.clear();
        }
        let msg = frame(&format_5424(r, host));
        if !tokio::time::timeout(Duration::from_secs(10), self.conn.send(&msg)).await.is_ok_and(|r| r.is_ok()) {
            return false;
        }
        self.unconfirmed.push_back(r.clone());
        true
    }

    /// Close it. The entries that are not confirmed go back in front of `waiting`.
    fn give_back(mut self, waiting: &mut VecDeque<Record>) {
        if self.conn.confirmed() {
            return;
        }
        SENT.fetch_sub(self.unconfirmed.len() as u64, Relaxed);
        self.unconfirmed.append(waiting);
        *waiting = self.unconfirmed;
    }
}

/// Is a slow connection still moving? Dead is one that confirms nothing for 10 seconds.
struct Progress {
    left: i32,
    since: Instant,
}

impl Progress {
    fn stalled(&mut self, left: i32, now: Instant) -> bool {
        if left < self.left {
            *self = Progress { left, since: now };
        }
        now.duration_since(self.since) >= Duration::from_secs(10)
    }
}

/// The CA bundle wherever this distribution keeps it.
fn system_roots() -> rustls::RootCertStore {
    use rustls::pki_types::{CertificateDer, pem::PemObject};
    let mut roots = rustls::RootCertStore::empty();
    for p in [
        "/etc/ssl/certs/ca-certificates.crt", // Debian, Ubuntu, Arch, Raspberry Pi OS
        "/etc/pki/tls/certs/ca-bundle.crt",   // Fedora, Enterprise Linux
        "/etc/ssl/cert.pem",
    ] {
        if let Ok(it) = CertificateDer::pem_file_iter(p) {
            for c in it.flatten() {
                let _ = roots.add(c);
            }
            if !roots.is_empty() {
                break;
            }
        }
    }
    roots
}

/// Accepts exactly one certificate, by its SHA-256 (a self-signed collector).
#[derive(Debug)]
struct Pinned([u8; 32], Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        use sha2::{Digest, Sha256};
        if Sha256::digest(end_entity.as_ref()).as_slice() == self.0 {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("the collector's certificate is not the pinned one".into()))
        }
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &rustls::pki_types::CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.1.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &rustls::pki_types::CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.1.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.1.signature_verification_algorithms.supported_schemes()
    }
}

async fn connect(t: &Target, pin: Option<[u8; 32]>) -> Result<Conn, String> {
    let addr = match t {
        Target::Tcp(a) | Target::Tls { addr: a, .. } => a.clone(),
        _ => return Err("not a stream target".into()),
    };
    let tcp = tokio::time::timeout(Duration::from_secs(10), tokio::net::TcpStream::connect(&addr))
        .await
        .map_err(|_| format!("{addr}: connection timed out"))?
        .map_err(|e| format!("{addr}: {e}"))?;
    let _ = tcp.set_nodelay(true);
    let Target::Tls { host, .. } = t else { return Ok(Conn::Tcp(tcp)) };
    let provider = Arc::new(tapkvm_reach::tls::provider());
    let builder =
        rustls::ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions().map_err(|e| e.to_string())?;
    let cfg = match pin {
        Some(fp) => builder.dangerous().with_custom_certificate_verifier(Arc::new(Pinned(fp, provider))).with_no_client_auth(),
        None => {
            let roots = system_roots();
            if roots.is_empty() {
                return Err("no CA certificates found on this system: pin the collector's certificate instead".into());
            }
            builder.with_root_certificates(roots).with_no_client_auth()
        }
    };
    let name = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|e| format!("{host}: {e}"))?;
    let s = tokio::time::timeout(Duration::from_secs(10), tokio_rustls::TlsConnector::from(Arc::new(cfg)).connect(name, tcp))
        .await
        .map_err(|_| format!("{addr}: TLS handshake timed out"))?
        .map_err(|e| format!("{addr}: TLS: {e}"))?;
    Ok(Conn::Tls(Box::new(s)))
}

/// The webhook request: a JSON array of entries.
pub fn webhook_request(url: &str, host: &str, batch: &[Record]) -> (String, Vec<u8>) {
    let mut c = String::from("silent\nshow-error\nfail\nmax-time = 20\nconnect-timeout = 10\n");
    c += &format!("url = {}\n", crate::alerts::curl_quote(url));
    c += "proto = \"=https\"\nheader = \"Content-Type: application/json\"\ndata-binary = \"@-\"\n";
    let body = serde_json::json!({ "source": "tapkvm-server", "host": host, "audit": batch });
    (c, body.to_string().into_bytes())
}

/// Send one entry now and wait for it (at most `limit`), outside the queue:
/// for the last entry a process writes before the records it would go with
/// are deleted (`factory-reset`, D140). `Ok(false)`: forwarding is off.
pub async fn send_now(db: &crate::db::Db, r: &Record, limit: Duration) -> Result<bool, String> {
    let raw = db.setting("audit.forward.target").ok().flatten().unwrap_or_default();
    let Some(target) = parse_target(&raw)? else { return Ok(false) };
    let host = crate::config::hostname();
    let job = async {
        match &target {
            Target::Udp(addr) => {
                let a = tokio::net::lookup_host(addr).await.map_err(|e| e.to_string())?.next().ok_or("cannot resolve")?;
                let s = tokio::net::UdpSocket::bind(if a.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" }).await.map_err(|e| e.to_string())?;
                let msg = format_5424(r, &host);
                s.send_to(&msg.as_bytes()[..msg.len().min(2048)], a).await.map_err(|e| e.to_string())?;
            }
            Target::Webhook(url) => {
                let (cfg, body) = webhook_request(url, &host, std::slice::from_ref(r));
                crate::alerts::curl(&cfg, &body).await?;
            }
            Target::Tcp(_) | Target::Tls { .. } => {
                let pin = parse_fingerprint(&db.setting("audit.forward.tls_fingerprint").ok().flatten().unwrap_or_default()).ok().flatten();
                let mut c = connect(&target, pin).await?;
                c.send(&frame(&format_5424(r, &host))).await.map_err(|e| e.to_string())?;
                // Closing politely makes sure the bytes left before the process ends.
                match &mut c {
                    Conn::Tcp(s) => s.shutdown().await.map_err(|e| e.to_string())?,
                    Conn::Tls(s) => s.shutdown().await.map_err(|e| e.to_string())?,
                }
            }
        }
        Ok::<_, String>(())
    };
    tokio::time::timeout(limit, job)
        .await
        .map_err(|_| format!("{}: no answer within {} s", crate::lists::shown_address(&raw), limit.as_secs()))??;
    Ok(true)
}

/// Start the queue; call once, before the first audit entry is written.
pub fn init() -> Option<mpsc::Receiver<Record>> {
    let (tx, rx) = mpsc::channel(QUEUE);
    TX.set(tx).ok().map(|_| rx)
}

/// Wait before the next try. Another address of this device ends the wait (it is handled at the
/// top of the loop), and so does another target.
async fn rest(app: &App, moved: &mut tokio::sync::watch::Receiver<u64>, pause: &mut Duration, target: &str) {
    let until = Instant::now() + *pause;
    *pause = (*pause * 2).min(Duration::from_secs(60));
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        tokio::select! {
            _ = tokio::time::sleep(left.min(Duration::from_secs(1))) => {}
            Ok(()) = moved.changed() => return moved.mark_changed(),
        }
        if app.db.setting("audit.forward.target").ok().flatten().unwrap_or_default() != target {
            *pause = Duration::from_secs(1);
            return;
        }
    }
}

/// Background task: send queued entries to the configured target.
pub async fn run(app: Arc<App>, mut rx: mpsc::Receiver<Record>) {
    let mut stream: Option<Stream> = None;
    let mut pause = Duration::from_secs(1);
    // Taken from the queue and not sent yet.
    let mut waiting: VecDeque<Record> = VecDeque::new();
    let mut moved = app.addresses.moved.subscribe();
    loop {
        let host = crate::config::hostname(); // it can change (D193)
        // Another address: the open stream is dead (D192).
        if moved.has_changed().unwrap_or(false) {
            moved.mark_unchanged();
            pause = Duration::from_secs(1);
            if let Some(s) = stream.take() {
                s.give_back(&mut waiting);
            }
        }
        let r = match waiting.pop_front() {
            Some(r) => r,
            None => tokio::select! {
                r = rx.recv() => match r {
                    Some(r) => r,
                    None => return,
                },
                Ok(()) = moved.changed() => {
                    moved.mark_changed(); // handled above
                    continue;
                }
            },
        };
        let raw = app.db.setting("audit.forward.target").ok().flatten().unwrap_or_default();
        let target = match parse_target(&raw) {
            Ok(Some(t)) => t,
            Ok(None) => {
                stream = None;
                continue; // off: the local audit trail has it
            }
            Err(e) => {
                set_error(Some(e));
                continue;
            }
        };
        // Another collector: what the old one did not confirm goes to the new one, in order.
        if let Some(s) = stream.take_if(|s| s.target != target) {
            waiting.push_front(r);
            s.give_back(&mut waiting);
            continue;
        }
        match &target {
            Target::Udp(addr) => {
                let msg = format_5424(&r, &host);
                let res = async {
                    let a = tokio::net::lookup_host(addr).await.map_err(|e| e.to_string())?.next().ok_or("cannot resolve")?;
                    let s =
                        tokio::net::UdpSocket::bind(if a.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" }).await.map_err(|e| e.to_string())?;
                    let b = msg.as_bytes();
                    s.send_to(&b[..b.len().min(2048)], a).await.map_err(|e| e.to_string())?;
                    Ok::<_, String>(())
                }
                .await;
                match res {
                    Ok(()) => {
                        sent(1);
                        set_error(None);
                    }
                    // UDP is fire-and-forget: a failure here is a local problem; count it.
                    Err(e) => {
                        DROPPED.fetch_add(1, Relaxed);
                        set_error(Some(format!("{addr}: {e}")));
                    }
                }
            }
            Target::Webhook(url) => {
                // Collect a batch: what is queued now, plus what arrives within 2 s.
                let mut batch = vec![r];
                let until = Instant::now() + Duration::from_secs(2);
                while batch.len() < BATCH {
                    if let Some(x) = waiting.pop_front() {
                        batch.push(x);
                        continue;
                    }
                    match tokio::time::timeout_at(until.into(), rx.recv()).await {
                        Ok(Some(x)) => batch.push(x),
                        _ => break,
                    }
                }
                let (cfg, body) = webhook_request(url, &host, &batch);
                match crate::alerts::curl(&cfg, &body).await {
                    Ok(()) => {
                        sent(batch.len() as u64);
                        set_error(None);
                        pause = Duration::from_secs(1);
                    }
                    Err(e) => {
                        // Not retried: a webhook that keeps failing would hold the queue.
                        DROPPED.fetch_add(batch.len() as u64, Relaxed);
                        set_error(Some(e));
                        rest(&app, &mut moved, &mut pause, &raw).await;
                    }
                }
            }
            Target::Tcp(_) | Target::Tls { .. } => {
                let pin =
                    parse_fingerprint(&app.db.setting("audit.forward.tls_fingerprint").ok().flatten().unwrap_or_default()).ok().flatten();
                if stream.is_none() {
                    match connect(&target, pin).await {
                        Ok(c) => {
                            stream = Some(Stream { target: target.clone(), conn: c, unconfirmed: VecDeque::new(), works: false });
                        }
                        Err(e) => {
                            // Keep the entry and wait; new ones queue up (and are
                            // counted as dropped only when the queue is full).
                            set_error(Some(e));
                            waiting.push_front(r);
                            rest(&app, &mut moved, &mut pause, &raw).await;
                            continue;
                        }
                    }
                }
                let ok = match &mut stream {
                    Some(s) => s.send(&r, &host).await,
                    None => false,
                };
                if ok {
                    if stream.as_ref().is_some_and(|s| s.works) {
                        pause = Duration::from_secs(1);
                    }
                    sent(1);
                    set_error(None);
                } else {
                    waiting.push_front(r);
                    if let Some(s) = stream.take() {
                        if s.works {
                            pause = Duration::from_secs(1);
                        }
                        s.give_back(&mut waiting);
                    }
                    set_error(Some("the connection to the collector was lost. TapKVM connects again".into()));
                    // A collector that closes each connection must not cause a tight loop.
                    rest(&app, &mut moved, &mut pause, &raw).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(action: &str, target: &str, result: &str) -> Record {
        Record {
            id: 42,
            ts: 1_780_000_000_123,
            actor: "alice".into(),
            ip: "10.0.0.5".into(),
            action: action.into(),
            target: target.into(),
            result: result.into(),
            hash: "ab".repeat(32),
        }
    }

    /// A slow link that still moves is not dead, however long the queue takes.
    #[test]
    fn a_slow_connection_that_moves_is_kept() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut w = Progress { left: i32::MAX, since: t };
        for (s, left) in [(0, 900), (9, 800), (18, 700), (27, 600)] {
            assert!(!w.stalled(left, at(s)), "{s} s");
        }
        assert!(!w.stalled(600, at(36)));
        assert!(w.stalled(600, at(37)), "nothing for 10 s");
    }

    #[test]
    fn targets_are_parsed_and_clear_text_http_is_refused() {
        assert_eq!(parse_target("").unwrap(), None);
        assert_eq!(parse_target("udp://logs.lan:514").unwrap(), Some(Target::Udp("logs.lan:514".into())));
        assert_eq!(parse_target("tcp://10.0.0.9:601").unwrap(), Some(Target::Tcp("10.0.0.9:601".into())));
        assert_eq!(
            parse_target("tls://siem.example.com:6514").unwrap(),
            Some(Target::Tls { addr: "siem.example.com:6514".into(), host: "siem.example.com".into() })
        );
        assert_eq!(parse_target("tcp://[fd00::9]:601").unwrap(), Some(Target::Tcp("[fd00::9]:601".into())));
        assert_eq!(
            parse_target("https://hooks.example.com/a?k=1").unwrap(),
            Some(Target::Webhook("https://hooks.example.com/a?k=1".into()))
        );
        assert!(parse_target("http://hooks.example.com/").unwrap_err().contains("https"));
        for bad in ["logs.lan:514", "udp://logs.lan", "udp://:514", "tcp://x:0", "tcp://x:99999", "ftp://x:21", "udp://a b:1"] {
            assert!(parse_target(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn fingerprints_accept_the_usual_spellings() {
        let hex64 = "AB".repeat(32);
        let colons = hex64.as_bytes().chunks(2).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join(":");
        assert_eq!(parse_fingerprint(&hex64).unwrap(), Some([0xab; 32]));
        assert_eq!(parse_fingerprint(&colons).unwrap(), Some([0xab; 32]));
        assert_eq!(parse_fingerprint("").unwrap(), None);
        assert!(parse_fingerprint("abcd").is_err() && parse_fingerprint(&"zz".repeat(32)).is_err());
    }

    /// RFC 5424 with the audit fields as structured data; hostile text can't
    /// break out of a parameter or add a line.
    #[test]
    fn messages_are_rfc5424_with_escaped_structured_data() {
        let m = format_5424(&rec("user.create", "bob (admin)", "ok"), "tap kvm");
        assert!(m.starts_with("<165>1 2026-"), "local4.notice: {m}");
        assert!(
            m.contains(
                " tapkvm tapkvm-server - audit [tapkvm-audit@32473 id=\"42\" actor=\"alice\" ip=\"10.0.0.5\" action=\"user.create\""
            ),
            "{m}"
        );
        assert!(m.contains(&format!("hash=\"{}\"]", "ab".repeat(32))), "the chain link travels with it: {m}");
        assert!(m.ends_with(" alice@10.0.0.5 user.create bob (admin) -> ok"), "{m}");
        let evil = format_5424(&rec("login.web", "x\"] [fake@1 a=\"b\\\nnext line", "failed: bad password"), "h");
        assert!(evil.starts_with("<164>1 "), "a failure is a warning");
        assert!(evil.contains("target=\"x\\\"\\] [fake@1 a=\\\"b\\\\next line\""), "{evil}");
        assert!(!evil.contains('\n'), "one line");
        assert_eq!(frame("<165>1 x"), b"8 <165>1 x".to_vec(), "octet counting");
    }

    #[test]
    fn webhook_batches_are_json_over_https_only() {
        let (cfg, body) = webhook_request("https://hooks.example.com/x", "box", &[rec("a", "b", "ok"), rec("c", "d", "ok")]);
        assert!(cfg.contains("proto = \"=https\""), "curl may not follow to plain http: {cfg}");
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["audit"].as_array().unwrap().len(), 2);
        assert_eq!(v["audit"][0]["hash"], "ab".repeat(32));
    }

    /// The point of the design: forwarding never makes a caller wait. Nothing
    /// reads this queue, so a call that waits for a place would never end. The
    /// long limit is only for that case: a busy computer must not fail the test.
    #[test]
    fn a_full_queue_drops_and_counts_instead_of_blocking() {
        let (tx, mut rx) = mpsc::channel::<Record>(2);
        let before = DROPPED.load(Relaxed);
        let (done, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let taken: Vec<bool> = (0..10).map(|_| offer_to(&tx, rec("a", "b", "ok"))).collect();
            let _ = done.send(taken);
        });
        let taken = ended.recv_timeout(Duration::from_secs(30)).expect("a full queue made the caller wait");
        assert_eq!(taken, [true, true, false, false, false, false, false, false, false, false]);
        assert!(DROPPED.load(Relaxed) - before >= 8, "each drop is counted");
        assert!(rx.try_recv().is_ok(), "the first entries are kept");
    }

    /// End to end over TCP: entries arrive octet-counted, in order, with the
    /// chain hash; a receiver that comes back late still gets what was queued.
    #[tokio::test]
    async fn entries_reach_a_tcp_collector_in_order() {
        use tokio::io::AsyncReadExt;
        let (app, _rx) = crate::tests::test_app();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        app.db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel(QUEUE);
        tokio::spawn(run(app.clone(), rx));
        for i in 0..3 {
            tx.send(Record { id: i, ..rec("settings.change", &format!("k{i}"), "ok") }).await.unwrap();
        }
        let (mut s, _) = l.accept().await.unwrap();
        let mut got = String::new();
        let mut buf = [0u8; 4096];
        while got.matches("tapkvm-audit@32473").count() < 3 {
            let n = tokio::time::timeout(Duration::from_secs(10), s.read(&mut buf)).await.unwrap().unwrap();
            assert!(n > 0);
            got.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        let (k0, k2) = (got.find("target=\"k0\"").unwrap(), got.find("target=\"k2\"").unwrap());
        assert!(k0 < k2, "in order");
        let first_len: usize = got.split(' ').next().unwrap().parse().unwrap();
        assert!(got[got.find(' ').unwrap() + 1..].starts_with("<165>1 ") && first_len > 100, "octet counted: {got}");
    }
}
