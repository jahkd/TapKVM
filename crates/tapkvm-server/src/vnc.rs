//! VNC server (DECISIONS.md D128).
//!
//! Lets a VNC app (TigerVNC, Remmina, and others that know VeNCrypt) show the
//! HDMI picture and, for users allowed to, control the source with the USB
//! keyboard/mouse (D44). The protocol (RFB 3.8) is small enough to speak
//! directly; no library.
//!
//! * **Security: VeNCrypt "X509Plain" only.** The connection is TLS (same
//!   certificate and cipher order as the admin page, D59) and the app sends a
//!   TapKVM username and password inside it. Checked with the admin page's
//!   rules: rate limits, the slow password check, and for accounts with an
//!   authenticator the 6-digit code typed **after the password**
//!   (`password123456`). Classic VNC passwords (one shared password, at most
//!   8 characters, weak cipher) and unencrypted sessions are not offered at
//!   all; an app that only knows those can't connect.
//! * **Who may connect:** the `vnc.connect` permission. Controlling also
//!   needs `kvm.control` and remote control turned on; otherwise view-only.
//!   Rechecked every few seconds, like Remote Desktop (D65).
//! * **Picture:** an app that lists the "Open H.264" encoding gets the
//!   encoder's stream unchanged (no extra CPU on the box). Every other app
//!   gets **still pictures**: the box decodes each keyframe (about one a
//!   second) and sends the tiles that changed, compressed (ZRLE) or raw.
//! * **Home network and VPN addresses only**, a few connections at a time,
//!   session length from `session.max_hours`. Sign-ins, refusals and ends are
//!   in the audit trail (`vnc.login`, `vnc.end`).
//!
//! Settings: `vnc.enabled` (off by default), `vnc.port` (5900). Security
//! settings: root on the CLI, elevation on the admin page.

use crate::app::App;
use crate::perm::Perm;
use crate::ws_send::SEND_LIMIT;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tracing::{info, warn};

pub const DEFAULT_PORT: u16 = 5900;
/// A connection must finish signing in within this time.
pub const SIGN_IN_LIMIT: Duration = Duration::from_secs(30);
/// Connections at the same time (each one is a viewer; one controls).
pub const MAX_CONNECTIONS: usize = 3;
/// Connections from one address at the same time (D142): one address can't
/// take every slot, so someone else on the network can still connect.
pub const MAX_PER_ADDRESS: usize = 2;
const _: () = assert!(MAX_PER_ADDRESS < MAX_CONNECTIONS, "another address must still get a slot");

/// Why a connection got no slot.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Full {
    All,
    Address,
}

/// The connection slots: `MAX_CONNECTIONS` in all, `MAX_PER_ADDRESS` per address.
#[derive(Default)]
pub(crate) struct Slots(Mutex<(usize, std::collections::HashMap<std::net::IpAddr, usize>)>);

/// A taken slot, given back when dropped (the connection ended).
pub(crate) struct Slot(Arc<Slots>, std::net::IpAddr);

impl Slots {
    pub(crate) fn take(self: &Arc<Self>, ip: std::net::IpAddr) -> Result<Slot, Full> {
        let mut g = self.0.lock().unwrap();
        let (total, per) = &mut *g;
        if *total >= MAX_CONNECTIONS {
            return Err(Full::All);
        }
        let n = per.entry(ip).or_insert(0);
        if *n >= MAX_PER_ADDRESS {
            return Err(Full::Address);
        }
        *n += 1;
        *total += 1;
        Ok(Slot(self.clone(), ip))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut g = self.0.0.lock().unwrap();
        let (total, per) = &mut *g;
        *total = total.saturating_sub(1);
        if let Some(n) = per.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                per.remove(&self.1);
            }
        }
    }
}

const SEC_VENCRYPT: u8 = 19;
const VENCRYPT_X509_PLAIN: u32 = 262;
const ENC_RAW: i32 = 0;
const ENC_ZRLE: i32 = 16;
const ENC_H264: i32 = 50;
const ENC_DESKTOP_SIZE: i32 = -223;
const TILE: usize = 64;

pub fn enabled(app: &App) -> bool {
    app.setting_bool("vnc.enabled", false)
}

pub fn port(app: &App) -> u16 {
    app.db.setting("vnc.port").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_PORT)
}

pub fn start(app: Arc<App>) {
    tokio::spawn(run(app));
}

/// Listen while `vnc.enabled` is on; listen again when the port changes.
async fn run(app: Arc<App>) {
    let open = Arc::new(Slots::default());
    loop {
        if !enabled(&app) {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        }
        let port = port(&app);
        let bind: std::net::IpAddr = app.cfg.server.bind.parse().unwrap_or(std::net::IpAddr::from([0, 0, 0, 0]));
        let listener = match tokio::net::TcpListener::bind(SocketAddr::new(bind, port)).await {
            Ok(l) => l,
            Err(e) => {
                warn!("VNC: cannot listen on port {port}: {e}");
                tokio::time::sleep(Duration::from_secs(30)).await;
                continue;
            }
        };
        let tls = match acceptor(&app) {
            Ok(t) => t,
            Err(e) => {
                warn!("VNC: no TLS certificate: {e:#}");
                tokio::time::sleep(Duration::from_secs(30)).await;
                continue;
            }
        };
        info!("VNC listening on port {port} (TLS, VeNCrypt)");
        let mut settings = tokio::time::interval(Duration::from_secs(3));
        loop {
            tokio::select! {
                _ = settings.tick() => {
                    if !enabled(&app) || crate::vnc::port(&app) != port {
                        break;
                    }
                }
                a = listener.accept() => {
                    let Ok((sock, peer)) = a else { continue };
                    let _ = sock.set_nodelay(true);
                    if !accept_from(&app, peer) {
                        continue;
                    }
                    let slot = match open.take(peer.ip()) {
                        Ok(s) => s,
                        Err(full) => {
                            let why = match full {
                                Full::All => "refused: too many VNC connections",
                                Full::Address => "refused: too many VNC connections from this address",
                            };
                            crate::api::audit_refusal(&app, &peer.ip().to_string(), "vnc.login", why);
                            continue;
                        }
                    };
                    let (app, tls) = (app.clone(), tls.clone());
                    tokio::spawn(async move {
                        connection(app, tls, sock, peer).await;
                        drop(slot);
                    });
                }
            }
        }
    }
}

pub(crate) fn acceptor(app: &App) -> anyhow::Result<tokio_rustls::TlsAcceptor> {
    let order = crate::tls_server::CipherOrder::parse(&app.db.setting("tls.cipher_order")?.unwrap_or_default())
        .unwrap_or(crate::tls_server::CipherOrder::Auto);
    let d = &app.cfg.server.data_dir;
    let mut tls = crate::tls_server::server_config(&d.join("cert.pem"), &d.join("key.pem"), order)?;
    tls.alpn_protocols.clear();
    Ok(tokio_rustls::TlsAcceptor::from(Arc::new(tls)))
}

/// The address checks before a byte is answered: the sign-in limiter, and home
/// network or VPN addresses only (like Remote Desktop and RTSP).
pub(crate) fn accept_from(app: &App, peer: SocketAddr) -> bool {
    let ip = peer.ip().to_string();
    if !app.login_ip.allowed(&crate::auth::limit_key(&ip)) {
        return false;
    }
    if !crate::ha::is_local(peer.ip()) {
        crate::api::audit_refusal(app, &ip, "vnc.login", "failed: not a local or VPN address");
        return false;
    }
    true
}

/// Who signed in on a connection.
#[derive(Debug, Clone)]
pub(crate) struct Who {
    user_id: i64,
    username: String,
    ip: String,
    control: bool,
}

async fn connection(app: Arc<App>, tls: tokio_rustls::TlsAcceptor, sock: tokio::net::TcpStream, peer: SocketAddr) {
    let ip = peer.ip().to_string();
    let signed_in = tokio::time::timeout(SIGN_IN_LIMIT, handshake(&app, tls, sock, &ip)).await;
    let (stream, who) = match signed_in {
        Ok(Ok(x)) => x,
        Ok(Err(why)) => {
            // Wrong passwords are audited where they are checked; this is the rest.
            if !why.is_empty() {
                info!("VNC: connection from {ip} ended before sign-in: {why}");
            }
            return;
        }
        Err(_) => {
            app.login_ip.fail(&crate::auth::limit_key(&ip));
            crate::api::audit(
                &app,
                "-",
                &ip,
                "vnc.login",
                "",
                &format!("failed: no sign-in within {} s, connection dropped", SIGN_IN_LIMIT.as_secs()),
            );
            return;
        }
    };
    let started = Instant::now();
    let why = session(&app, stream, &who).await;
    crate::api::audit(&app, &who.username, &who.ip, "vnc.end", &format!("after {}s: {why}", started.elapsed().as_secs()), "ok");
    info!("VNC: {} disconnected ({why})", who.username);
}

type Tls = tokio_rustls::server::TlsStream<tokio::net::TcpStream>;

/// RFB 3.8 up to a checked sign-in. `Err("")` = already audited.
pub(crate) async fn handshake(
    app: &Arc<App>,
    tls: tokio_rustls::TlsAcceptor,
    mut s: tokio::net::TcpStream,
    ip: &str,
) -> Result<(Tls, Who), String> {
    let io = |e: std::io::Error| e.to_string();
    s.write_all(b"RFB 003.008\n").await.map_err(io)?;
    let mut ver = [0u8; 12];
    s.read_exact(&mut ver).await.map_err(io)?;
    if &ver != b"RFB 003.008\n" {
        return Err(format!("the app speaks {:?}, not RFB 3.8", String::from_utf8_lossy(&ver).trim()));
    }
    // One security type: VeNCrypt. No "None", no classic VNC password.
    s.write_all(&[1, SEC_VENCRYPT]).await.map_err(io)?;
    if s.read_u8().await.map_err(io)? != SEC_VENCRYPT {
        return Err("the app did not choose VeNCrypt (encrypted sign-in). It may only know classic VNC passwords".into());
    }
    s.write_all(&[0, 2]).await.map_err(io)?;
    let mut v = [0u8; 2];
    s.read_exact(&mut v).await.map_err(io)?;
    if v != [0, 2] {
        s.write_all(&[1]).await.map_err(io)?;
        return Err(format!("the app wants VeNCrypt {}.{}, not 0.2", v[0], v[1]));
    }
    s.write_all(&[0]).await.map_err(io)?;
    // One sub-type: TLS with our certificate, then username and password.
    let mut sub = vec![1u8];
    sub.extend_from_slice(&VENCRYPT_X509_PLAIN.to_be_bytes());
    s.write_all(&sub).await.map_err(io)?;
    if s.read_u32().await.map_err(io)? != VENCRYPT_X509_PLAIN {
        s.write_all(&[0]).await.map_err(io)?;
        return Err("the app did not choose \"X509Plain\" (TLS with username and password)".into());
    }
    s.write_all(&[1]).await.map_err(io)?;
    let mut s = tls.accept(s).await.map_err(|e| format!("TLS: {e}"))?;
    let (ulen, plen) = (s.read_u32().await.map_err(io)? as usize, s.read_u32().await.map_err(io)? as usize);
    if ulen > 256 || plen > 1024 {
        return Err("username or password too long".into());
    }
    let mut user = vec![0u8; ulen];
    let mut pw = vec![0u8; plen];
    s.read_exact(&mut user).await.map_err(io)?;
    s.read_exact(&mut pw).await.map_err(io)?;
    let (user, pw) = (String::from_utf8_lossy(&user).into_owned(), String::from_utf8_lossy(&pw).into_owned());
    match sign_in(app, ip, &user, &pw).await {
        Ok(who) => {
            s.write_all(&0u32.to_be_bytes()).await.map_err(io)?;
            Ok((s, who))
        }
        Err(_) => {
            // One answer for every reason: the app must not learn which part was wrong.
            let reason = b"Sign-in refused";
            let mut m = 1u32.to_be_bytes().to_vec();
            m.extend_from_slice(&(reason.len() as u32).to_be_bytes());
            m.extend_from_slice(reason);
            let _ = s.write_all(&m).await;
            let _ = s.shutdown().await;
            Err(String::new())
        }
    }
}

/// Split `password` + 6-digit authenticator code. Only used for accounts
/// that have an authenticator.
fn split_code(pw: &str) -> Option<(&str, &str)> {
    let n = pw.len();
    (n > 6 && pw.is_char_boundary(n - 6) && pw[n - 6..].bytes().all(|b| b.is_ascii_digit())).then(|| (&pw[..n - 6], &pw[n - 6..]))
}

/// The admin page's sign-in rules (as for Remote Desktop, D65): rate limits,
/// the slow password check, the authenticator code after the password, the
/// permission; every outcome in the audit trail.
pub(crate) async fn sign_in(app: &Arc<App>, ip: &str, username: &str, password: &str) -> Result<Who, &'static str> {
    let name = username.trim();
    let has_totp = app.db.user_by_name(name).ok().flatten().is_some_and(|u| u.totp_enabled);
    let (pw, code) = match (has_totp, split_code(password)) {
        (true, Some((p, k))) => (p, Some(k)),
        (true, None) => {
            // The same slow check anyway, so timing doesn't show which accounts have an authenticator.
            let _ = crate::api::check_password(app, name, password, ip).await;
            app.login_ip.fail(&crate::auth::limit_key(ip));
            crate::api::audit(app, name, ip, "vnc.login", "", "failed: authenticator code missing");
            return Err("code missing");
        }
        (false, _) => (password, None),
    };
    let user = match crate::api::check_password(app, name, pw, ip).await {
        Ok(u) => u,
        Err(_) => {
            crate::api::audit(app, name, ip, "vnc.login", "", "failed: wrong username or password");
            return Err("password");
        }
    };
    if let Some(code) = code
        && crate::api::check_totp(app, user.id, code, ip).is_err()
    {
        crate::api::audit(app, &user.username, ip, "vnc.login", "", "failed: wrong authenticator code");
        return Err("code");
    }
    let perms = app.db.user_perms(user.id).unwrap_or_default();
    if user.disabled || !perms.contains(&Perm::VncConnect) {
        crate::api::audit(app, &user.username, ip, "vnc.login", "", "refused: no VNC permission");
        return Err("permission");
    }
    if crate::api::mfa_blocked(app, user.id, &perms) {
        crate::api::audit(app, &user.username, ip, "vnc.login", "", "refused: authenticator required (auth.require_totp)");
        return Err("authenticator required");
    }
    crate::api::audit(app, &user.username, ip, "vnc.login", "", "ok");
    Ok(Who { user_id: user.id, username: user.username, ip: ip.to_string(), control: perms.contains(&Perm::KvmControl) })
}

/// `None` while the session may continue, else why it must end.
fn still_allowed(app: &App, who: &Who, started: Instant, max: Duration) -> Option<String> {
    if !enabled(app) {
        return Some("VNC turned off".into());
    }
    if started.elapsed() >= max {
        return Some("session time limit reached".into());
    }
    match app.db.user_by_id(who.user_id) {
        Ok(Some(u)) if !u.disabled => {}
        _ => return Some("account disabled or removed".into()),
    }
    let perms = app.db.user_perms(who.user_id).unwrap_or_default();
    if !perms.contains(&Perm::VncConnect) {
        return Some("VNC permission removed".into());
    }
    // D137: "Authenticator needed" turned on during the session ends it,
    // as it stops serious actions in an elevated admin-page session at once.
    if crate::api::mfa_blocked(app, who.user_id, &perms) {
        return Some("an authenticator is now required for this account".into());
    }
    None
}

// ------------------------------------------------------------ pixel formats

/// How the app wants its pixels (RFB `PIXEL_FORMAT`). Only true colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PixelFormat {
    bpp: u8,
    depth: u8,
    big_endian: bool,
    true_colour: bool,
    max: [u16; 3],
    shift: [u8; 3],
}

impl PixelFormat {
    /// What the server announces: 32 bits, red in the third byte.
    pub(crate) const OURS: PixelFormat =
        PixelFormat { bpp: 32, depth: 24, big_endian: false, true_colour: true, max: [255, 255, 255], shift: [16, 8, 0] };

    fn parse(b: &[u8; 16]) -> PixelFormat {
        PixelFormat {
            bpp: b[0],
            depth: b[1],
            big_endian: b[2] != 0,
            true_colour: b[3] != 0,
            max: [u16::from_be_bytes([b[4], b[5]]), u16::from_be_bytes([b[6], b[7]]), u16::from_be_bytes([b[8], b[9]])],
            shift: [b[10], b[11], b[12]],
        }
    }

    fn bytes(&self) -> [u8; 16] {
        let mut b = [0u8; 16];
        b[0] = self.bpp;
        b[1] = self.depth;
        b[2] = self.big_endian as u8;
        b[3] = self.true_colour as u8;
        for i in 0..3 {
            b[4 + i * 2..6 + i * 2].copy_from_slice(&self.max[i].to_be_bytes());
            b[10 + i] = self.shift[i];
        }
        b
    }

    /// Formats we can fill: true colour in 8, 16 or 32 bits whose fields fit.
    fn usable(&self) -> bool {
        self.true_colour
            && matches!(self.bpp, 8 | 16 | 32)
            && (0..3).all(|i| {
                self.max[i] > 0
                    && u32::from(self.shift[i]) < u32::from(self.bpp)
                    && (u64::from(self.max[i]) << self.shift[i]) < (1u64 << self.bpp)
            })
    }

    fn value(&self, r: u8, g: u8, b: u8) -> u32 {
        let f = |c: u8, i: usize| ((u32::from(c) * u32::from(self.max[i]) + 127) / 255) << self.shift[i];
        f(r, 0) | f(g, 1) | f(b, 2)
    }

    /// One pixel as the app's `bpp` bytes.
    fn put(&self, out: &mut Vec<u8>, r: u8, g: u8, b: u8) {
        let v = self.value(r, g, b);
        match (self.bpp, self.big_endian) {
            (8, _) => out.push(v as u8),
            (16, true) => out.extend_from_slice(&(v as u16).to_be_bytes()),
            (16, false) => out.extend_from_slice(&(v as u16).to_le_bytes()),
            (_, true) => out.extend_from_slice(&v.to_be_bytes()),
            (_, false) => out.extend_from_slice(&v.to_le_bytes()),
        }
    }

    /// ZRLE's compact pixel: 3 bytes when a 32-bit format keeps one byte unused.
    /// `Some(true)` = the three least significant bytes, `Some(false)` = the three most.
    fn cpixel3(&self) -> Option<bool> {
        if self.bpp != 32 || self.depth > 24 {
            return None;
        }
        let all = (0..3).fold(0u32, |a, i| a | (u32::from(self.max[i]) << self.shift[i]));
        if all & 0xff00_0000 == 0 {
            Some(true)
        } else if all & 0x0000_00ff == 0 {
            Some(false)
        } else {
            None
        }
    }

    fn put_cpixel(&self, out: &mut Vec<u8>, r: u8, g: u8, b: u8) {
        let Some(low) = self.cpixel3() else { return self.put(out, r, g, b) };
        let v = self.value(r, g, b);
        let bytes = if self.big_endian { v.to_be_bytes() } else { v.to_le_bytes() };
        // In memory order: little-endian keeps the low bytes first, big-endian last.
        let skip_first = low == self.big_endian;
        out.extend_from_slice(if skip_first { &bytes[1..] } else { &bytes[..3] });
    }
}

// ------------------------------------------------------------------ picture

/// A decoded picture, 4 bytes a pixel (red, green, blue, unused).
pub(crate) struct Picture {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

/// A rectangle of the picture, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

/// The parts of `new` that differ from `old`, as runs of 64-pixel tiles in a
/// row (everything when there is no `old`, or the size changed).
pub(crate) fn changed(old: Option<&Picture>, new: &Picture) -> Vec<Rect> {
    let Some(old) = old.filter(|o| o.w == new.w && o.h == new.h) else {
        return vec![Rect { x: 0, y: 0, w: new.w, h: new.h }];
    };
    let mut out: Vec<Rect> = vec![];
    for ty in (0..new.h).step_by(TILE) {
        let th = TILE.min(new.h - ty);
        let mut run: Option<Rect> = None;
        for tx in (0..new.w).step_by(TILE) {
            let tw = TILE.min(new.w - tx);
            let differs = (ty..ty + th).any(|y| {
                let a = (y * new.w + tx) * 4;
                old.rgba[a..a + tw * 4] != new.rgba[a..a + tw * 4]
            });
            match (differs, run.as_mut()) {
                (true, Some(r)) => r.w += tw,
                (true, None) => run = Some(Rect { x: tx, y: ty, w: tw, h: th }),
                (false, _) => out.extend(run.take()),
            }
        }
        out.extend(run.take());
    }
    out
}

/// Encoder state of one connection for still pictures.
pub(crate) struct Stills {
    zlib: flate2::Compress,
}

impl Stills {
    pub(crate) fn new() -> Self {
        Stills { zlib: flate2::Compress::new(flate2::Compression::fast(), true) }
    }

    /// One `FramebufferUpdate` with `rects` of `pic`, ZRLE or raw.
    pub(crate) fn update(&mut self, pic: &Picture, rects: &[Rect], pf: &PixelFormat, zrle: bool) -> Vec<u8> {
        let mut m = vec![0u8, 0];
        m.extend_from_slice(&(rects.len() as u16).to_be_bytes());
        for r in rects {
            for v in [r.x, r.y, r.w, r.h] {
                m.extend_from_slice(&(v as u16).to_be_bytes());
            }
            m.extend_from_slice(&(if zrle { ENC_ZRLE } else { ENC_RAW }).to_be_bytes());
            if !zrle {
                for y in r.y..r.y + r.h {
                    for x in r.x..r.x + r.w {
                        let p = &pic.rgba[(y * pic.w + x) * 4..];
                        pf.put(&mut m, p[0], p[1], p[2]);
                    }
                }
                continue;
            }
            // ZRLE: 64-pixel tiles, each "raw" (sub-encoding 0), through the
            // connection's one zlib stream.
            let mut plain = Vec::with_capacity(r.w * r.h * 4 + (r.w / TILE + 1) * (r.h / TILE + 1));
            for ty in (r.y..r.y + r.h).step_by(TILE) {
                for tx in (r.x..r.x + r.w).step_by(TILE) {
                    plain.push(0);
                    for y in ty..(ty + TILE).min(r.y + r.h) {
                        for x in tx..(tx + TILE).min(r.x + r.w) {
                            let p = &pic.rgba[(y * pic.w + x) * 4..];
                            pf.put_cpixel(&mut plain, p[0], p[1], p[2]);
                        }
                    }
                }
            }
            let packed = self.deflate(&plain);
            m.extend_from_slice(&(packed.len() as u32).to_be_bytes());
            m.extend_from_slice(&packed);
        }
        m
    }

    fn deflate(&mut self, plain: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(plain.len() / 4 + 64);
        let mut done = 0usize;
        loop {
            out.reserve(4096);
            let before = self.zlib.total_in();
            let status = self.zlib.compress_vec(&plain[done..], &mut out, flate2::FlushCompress::Sync);
            done += (self.zlib.total_in() - before) as usize;
            // Finished when everything went in and the flush fitted in the space left.
            if status.is_err() || (done == plain.len() && out.len() < out.capacity()) {
                return out;
            }
        }
    }
}

/// One `FramebufferUpdate` carrying an H.264 access unit ("Open H.264").
pub(crate) fn h264_update(w: u16, h: u16, data: &[u8], reset: bool) -> Vec<u8> {
    let mut m = vec![0u8, 0, 0, 1, 0, 0, 0, 0];
    m.extend_from_slice(&w.to_be_bytes());
    m.extend_from_slice(&h.to_be_bytes());
    m.extend_from_slice(&ENC_H264.to_be_bytes());
    m.extend_from_slice(&(data.len() as u32).to_be_bytes());
    m.extend_from_slice(&u32::from(reset).to_be_bytes());
    m.extend_from_slice(data);
    m
}

/// "The desktop is now this size" (only for apps that listed the pseudo-encoding).
fn resize_update(w: u16, h: u16) -> Vec<u8> {
    let mut m = vec![0u8, 0, 0, 1, 0, 0, 0, 0];
    m.extend_from_slice(&w.to_be_bytes());
    m.extend_from_slice(&h.to_be_bytes());
    m.extend_from_slice(&ENC_DESKTOP_SIZE.to_be_bytes());
    m
}

// -------------------------------------------------------------------- input

/// Fuzzing: what the server does with a pixel format an app asked for.
#[cfg(any(fuzzing, test))]
pub(crate) fn fuzz_pixel_format(pf: &PixelFormat) {
    if pf.usable() {
        let mut out = vec![];
        pf.put(&mut out, 255, 128, 0);
        let _ = pf.cpixel3();
        assert_eq!(out.len(), usize::from(pf.bpp / 8));
    }
}

/// What the app sends after signing in.
#[derive(Debug, PartialEq)]
pub(crate) enum FromApp {
    PixelFormat(PixelFormat),
    Encodings(Vec<i32>),
    Request {
        incremental: bool,
    },
    Key {
        down: bool,
        keysym: u32,
    },
    Pointer {
        mask: u8,
        x: u16,
        y: u16,
    },
    /// Clipboard text: read and ignored.
    Cut,
}

/// Read one client message. `Ok(None)` = an unknown message type (the stream can't be followed further).
pub(crate) async fn read_message<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<Option<FromApp>> {
    Ok(Some(match r.read_u8().await? {
        0 => {
            let mut b = [0u8; 19];
            r.read_exact(&mut b).await?;
            FromApp::PixelFormat(PixelFormat::parse(b[3..19].try_into().unwrap()))
        }
        2 => {
            r.read_u8().await?;
            let n = r.read_u16().await? as usize;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                v.push(r.read_i32().await?);
            }
            FromApp::Encodings(v)
        }
        3 => {
            let mut b = [0u8; 9];
            r.read_exact(&mut b).await?;
            FromApp::Request { incremental: b[0] != 0 }
        }
        4 => {
            let mut b = [0u8; 7];
            r.read_exact(&mut b).await?;
            FromApp::Key { down: b[0] != 0, keysym: u32::from_be_bytes([b[3], b[4], b[5], b[6]]) }
        }
        5 => {
            let mut b = [0u8; 5];
            r.read_exact(&mut b).await?;
            FromApp::Pointer { mask: b[0], x: u16::from_be_bytes([b[1], b[2]]), y: u16::from_be_bytes([b[3], b[4]]) }
        }
        6 => {
            let mut b = [0u8; 7];
            r.read_exact(&mut b).await?;
            let n = u32::from_be_bytes([b[3], b[4], b[5], b[6]]) as u64;
            if n > 1 << 20 {
                return Err(std::io::Error::other("clipboard text too long"));
            }
            tokio::io::copy(&mut r.take(n), &mut tokio::io::sink()).await?;
            FromApp::Cut
        }
        _ => return Ok(None),
    }))
}

/// X11 keysym → the key code names `kvm` understands (the browser's
/// `KeyboardEvent.code`). Characters are taken as typed on a US keyboard:
/// the app sends Shift itself, so `!` is the `1` key.
pub fn keysym_to_code(k: u32) -> Option<&'static str> {
    const LETTERS: [&str; 26] = [
        "KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK", "KeyL", "KeyM", "KeyN", "KeyO", "KeyP",
        "KeyQ", "KeyR", "KeyS", "KeyT", "KeyU", "KeyV", "KeyW", "KeyX", "KeyY", "KeyZ",
    ];
    const DIGITS: [&str; 10] = ["Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8", "Digit9"];
    const FKEYS: [&str; 12] = ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"];
    const NUMPAD: [&str; 10] =
        ["Numpad0", "Numpad1", "Numpad2", "Numpad3", "Numpad4", "Numpad5", "Numpad6", "Numpad7", "Numpad8", "Numpad9"];
    if let Some(c) = char::from_u32(k).filter(|_| (0x20..0x7f).contains(&k)) {
        return Some(match c {
            'a'..='z' => LETTERS[(c as u8 - b'a') as usize],
            'A'..='Z' => LETTERS[(c as u8 - b'A') as usize],
            '0'..='9' => DIGITS[(c as u8 - b'0') as usize],
            ' ' => "Space",
            ')' => "Digit0",
            '!' => "Digit1",
            '@' => "Digit2",
            '#' => "Digit3",
            '$' => "Digit4",
            '%' => "Digit5",
            '^' => "Digit6",
            '&' => "Digit7",
            '*' => "Digit8",
            '(' => "Digit9",
            '-' | '_' => "Minus",
            '=' | '+' => "Equal",
            '[' | '{' => "BracketLeft",
            ']' | '}' => "BracketRight",
            '\\' | '|' => "Backslash",
            ';' | ':' => "Semicolon",
            '\'' | '"' => "Quote",
            '`' | '~' => "Backquote",
            ',' | '<' => "Comma",
            '.' | '>' => "Period",
            '/' | '?' => "Slash",
            _ => return None,
        });
    }
    Some(match k {
        0xff08 => "Backspace",
        0xff09 | 0xfe20 => "Tab",
        0xff0d => "Enter",
        0xff1b => "Escape",
        0xff63 => "Insert",
        0xffff => "Delete",
        0xff50 => "Home",
        0xff57 => "End",
        0xff55 => "PageUp",
        0xff56 => "PageDown",
        0xff51 => "ArrowLeft",
        0xff52 => "ArrowUp",
        0xff53 => "ArrowRight",
        0xff54 => "ArrowDown",
        0xffbe..=0xffc9 => FKEYS[(k - 0xffbe) as usize],
        0xffe1 => "ShiftLeft",
        0xffe2 => "ShiftRight",
        0xffe3 => "ControlLeft",
        0xffe4 => "ControlRight",
        0xffe9 => "AltLeft",
        0xffea | 0xfe03 => "AltRight",
        0xffe7 | 0xffeb => "MetaLeft",
        0xffe8 | 0xffec => "MetaRight",
        0xffe5 => "CapsLock",
        0xff7f => "NumLock",
        0xff14 => "ScrollLock",
        0xff61 => "PrintScreen",
        0xff13 => "Pause",
        0xff67 => "ContextMenu",
        0xffb0..=0xffb9 => NUMPAD[(k - 0xffb0) as usize],
        0xff8d => "NumpadEnter",
        0xffab => "NumpadAdd",
        0xffad => "NumpadSubtract",
        0xffaa => "NumpadMultiply",
        0xffaf => "NumpadDivide",
        0xffae => "NumpadDecimal",
        _ => return None,
    })
}

/// RFB button mask → ours (1 left, 2 right, 4 middle) and a wheel step for a
/// wheel "button" that has just gone down.
pub(crate) fn pointer_of(mask: u8, before: u8) -> (u8, i8) {
    let buttons = (mask & 1) | ((mask & 4) >> 1) | ((mask & 2) << 1);
    let pressed = mask & !before;
    let wheel = if pressed & 8 != 0 {
        1
    } else if pressed & 16 != 0 {
        -1
    } else {
        0
    };
    (buttons, wheel)
}

// ------------------------------------------------------------------ session

/// A thread that decodes one keyframe at a time into the newest picture.
fn spawn_decoder(latest: tokio::sync::watch::Sender<Option<Arc<Picture>>>) -> std::sync::mpsc::SyncSender<Arc<crate::hub::Media>> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Arc<crate::hub::Media>>(1);
    let _ = std::thread::Builder::new().name("tapkvm-vnc-stills".into()).spawn(move || {
        use openh264::formats::YUVSource;
        let Ok(mut dec) = openh264::decoder::Decoder::new() else {
            warn!("VNC: no H.264 decoder for still pictures");
            return;
        };
        while let Ok(m) = rx.recv() {
            let Ok((_, h264)) = tapkvm_proto::FrameHeader::decode(&m.msg) else { continue };
            let Ok(Some(yuv)) = dec.decode(h264) else { continue };
            let (w, h) = yuv.dimensions();
            let mut rgba = vec![0u8; w * h * 4];
            yuv.write_rgba8(&mut rgba);
            if latest.send(Some(Arc::new(Picture { w, h, rgba }))).is_err() {
                return;
            }
        }
    });
    tx
}

/// Why a session ends when the app takes nothing more.
const STALLED: &str = "the app stopped taking the picture";

/// Send a message to the app. The limit is for each part of it, so a large
/// picture may take its time on a slow link, but an app that takes nothing ends.
async fn send<W: AsyncWrite + Unpin>(wr: &mut W, msg: &[u8], limit: Duration) -> Result<(), &'static str> {
    for part in msg.chunks(16 * 1024) {
        match tokio::time::timeout(limit, wr.write_all(part)).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => return Err("closed"),
            Err(_) => return Err(STALLED),
        }
    }
    Ok(())
}

/// After sign-in: the picture out, keyboard and mouse in. Returns why it ended.
pub(crate) async fn session<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(app: &Arc<App>, stream: S, who: &Who) -> String {
    let (mut rd, mut wr) = tokio::io::split(stream);
    // ClientInit (shared flag: ignored, others stay), then ServerInit.
    if rd.read_u8().await.is_err() {
        return "closed".into();
    }
    let (mut w, mut h) = app.hub.video_config().map(|v| (v.width as u16, v.height as u16)).unwrap_or((1280, 720));
    let mut init = Vec::new();
    init.extend_from_slice(&w.to_be_bytes());
    init.extend_from_slice(&h.to_be_bytes());
    init.extend_from_slice(&PixelFormat::OURS.bytes());
    let name = format!("TapKVM ({})", app.cfg.server.name);
    init.extend_from_slice(&(name.len() as u32).to_be_bytes());
    init.extend_from_slice(name.as_bytes());
    if wr.write_all(&init).await.is_err() {
        return "closed".into();
    }

    let viewer = app.hub.register(who.username.clone(), None, "VNC".into(), "vnc".into(), who.ip.clone());
    if who.control {
        match app.kvm.take(app, viewer.id, &who.username, &who.ip) {
            Ok(_) => info!("VNC: {} has remote control", who.username),
            Err(e) => info!("VNC: {} is view-only ({e})", who.username),
        }
    }
    // The app's messages, read on their own task so a slow picture never blocks the keyboard.
    let (ev_tx, mut ev_rx) = mpsc::channel::<FromApp>(256);
    let reader = tokio::spawn(async move {
        loop {
            match read_message(&mut rd).await {
                Ok(Some(m)) => {
                    if ev_tx.send(m).await.is_err() {
                        return;
                    }
                }
                _ => return,
            }
        }
    });

    let started = Instant::now();
    let max = Duration::from_secs(crate::sessions_cfg::SessionTimes::load(app).max_hours as u64 * 3600);
    let (gop, mut rx) = app.hub.subscribe();
    let mut pending: std::collections::VecDeque<Arc<crate::hub::Media>> = gop.into_iter().collect();
    let mut recheck = tokio::time::interval(Duration::from_secs(5));
    let (pic_tx, mut pic_rx) = tokio::sync::watch::channel::<Option<Arc<Picture>>>(None);
    let mut decoder: Option<std::sync::mpsc::SyncSender<Arc<crate::hub::Media>>> = None;
    let mut pic_tx = Some(pic_tx);

    let mut pf = PixelFormat::OURS;
    let mut encodings: Option<Vec<i32>> = None;
    let (mut wanted, mut full) = (false, true); // an update is asked for; it must be the whole picture
    let (mut need_key, mut reset) = (true, true);
    let mut shown: Option<Arc<Picture>> = None;
    let mut stills = Stills::new();
    let mut mask = 0u8;
    let mut mode_said = false;
    // "No HDMI signal" (D129): shown while no video arrives, through the same path as video.
    let mut look = tokio::time::interval(crate::notice::EVERY);
    let (mut last_video, mut noticing) = (Instant::now(), false);
    let mut notice: Option<Arc<crate::hub::Media>> = None;

    let end = loop {
        // What the app can take, as it stands at the start of this round.
        let has = {
            let list = encodings.clone().unwrap_or_default();
            move |e: i32| list.contains(&e)
        };
        let h264 = has(ENC_H264);
        tokio::select! {
            ev = ev_rx.recv() => {
                let Some(ev) = ev else { break "closed".to_string() };
                match ev {
                    FromApp::PixelFormat(p) => {
                        if !p.usable() {
                            break format!("the app asked for a colour format TapKVM cannot fill ({} bits, true colour {})", p.bpp, p.true_colour);
                        }
                        pf = p;
                        full = true;
                    }
                    FromApp::Encodings(v) => {
                        encodings = Some(v);
                        (full, need_key, reset) = (true, true, true);
                    }
                    FromApp::Request { incremental } => {
                        wanted = true;
                        full |= !incremental;
                    }
                    FromApp::Key { down, keysym } => {
                        if let Some(code) = keysym_to_code(keysym) {
                            app.kvm.key(app, viewer.id, code, down);
                        }
                    }
                    FromApp::Pointer { mask: now, x, y } => {
                        let (buttons, wheel) = pointer_of(now, mask);
                        mask = now;
                        app.kvm.pointer(app, viewer.id, f32::from(x) / f32::from(w.max(1)), f32::from(y) / f32::from(h.max(1)), buttons, wheel);
                    }
                    FromApp::Cut => {}
                }
            }
            m = async { match pending.pop_front() { Some(m) => Ok(m), None => rx.recv().await } } => {
                let m = match m {
                    Ok(m) => m,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => { need_key = true; continue; }
                    Err(_) => break "server stopping".to_string(),
                };
                if m.kind != tapkvm_proto::MediaKind::Video || encodings.is_none() {
                    continue;
                }
                let is_notice = notice.as_ref().is_some_and(|n| Arc::ptr_eq(n, &m));
                if is_notice != noticing {
                    // To the notice or back: another stream, so the app's decoder starts afresh at a keyframe.
                    noticing = is_notice;
                    (need_key, reset) = (true, true);
                    if is_notice {
                        info!("VNC: no HDMI signal, showing the notice to {}", who.username);
                    }
                }
                if !is_notice {
                    last_video = Instant::now();
                }
                if !mode_said {
                    mode_said = true;
                    info!("VNC: {} gets {}", who.username, if h264 { "the H.264 picture unchanged" } else { "a still picture per keyframe (the app has no H.264)" });
                }
                // The picture changed size: tell an app that can follow, else end (it reconnects at the new size).
                if let Some(cfg) = app.hub.video_config().filter(|c| !is_notice && (c.width as u16, c.height as u16) != (w, h)) {
                    if !has(ENC_DESKTOP_SIZE) {
                        break "the picture changed size. Connect again".to_string();
                    }
                    (w, h) = (cfg.width as u16, cfg.height as u16);
                    if let Err(why) = send(&mut wr, &resize_update(w, h), SEND_LIMIT).await {
                        break why.to_string();
                    }
                    (full, need_key, reset, shown) = (true, true, true, None);
                }
                if !h264 {
                    if m.keyframe {
                        let d = decoder.get_or_insert_with(|| spawn_decoder(pic_tx.take().expect("one decoder a session")));
                        let _ = d.try_send(m);
                    }
                    continue;
                }
                // H.264 unchanged: one frame per request; a frame nobody asked for breaks the chain until the next keyframe.
                if (need_key && !m.keyframe) || !wanted {
                    need_key |= !wanted;
                    continue;
                }
                let Ok((_, data)) = tapkvm_proto::FrameHeader::decode(&m.msg) else { continue };
                let msg = h264_update(w, h, data, reset);
                if let Err(why) = send(&mut wr, &msg, SEND_LIMIT).await {
                    break why.to_string();
                }
                viewer.bytes_sent.fetch_add(msg.len() as u64, Ordering::Relaxed);
                (wanted, need_key, reset, full) = (false, false, false, false);
            }
            changed_pic = pic_rx.changed(), if !h264 => {
                if changed_pic.is_err() {
                    break "decoder stopped".to_string();
                }
            }
            _ = look.tick() => {
                if last_video.elapsed() > crate::notice::AFTER && encodings.is_some() {
                    notice = crate::notice::frame_async(w, h).await;
                    pending.extend(notice.clone());
                }
            }
            _ = viewer.kick.notified() => break "ended from the admin page".to_string(),
            _ = recheck.tick() => {
                if let Some(why) = still_allowed(app, who, started, max) {
                    break why;
                }
                if who.control
                    && !app.db.user_perms(who.user_id).unwrap_or_default().contains(&Perm::KvmControl)
                    && app.kvm.release(app, Some(viewer.id), "remote-control permission removed")
                {
                    info!("VNC: {} lost the remote-control permission", who.username);
                }
                if reader.is_finished() {
                    break "closed".to_string();
                }
            }
        }
        // Still pictures: answer a request once there is something new (or the whole picture is asked for).
        if !h264 && wanted {
            let Some(pic) = pic_rx.borrow().clone() else { continue };
            if (pic.w, pic.h) != (usize::from(w), usize::from(h)) {
                continue;
            }
            let rects = changed(if full { None } else { shown.as_deref() }, &pic);
            if rects.is_empty() {
                continue;
            }
            let msg = stills.update(&pic, &rects, &pf, has(ENC_ZRLE));
            if let Err(why) = send(&mut wr, &msg, SEND_LIMIT).await {
                break why.to_string();
            }
            viewer.bytes_sent.fetch_add(msg.len() as u64, Ordering::Relaxed);
            shown = Some(pic);
            (wanted, full) = (false, false);
        }
    };
    reader.abort();
    app.kvm.release(app, Some(viewer.id), "VNC session ended");
    app.hub.unregister(viewer.id);
    let _ = tokio::time::timeout(Duration::from_secs(2), wr.shutdown()).await;
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A slow app gets the whole picture, however long it takes. One that takes
    /// nothing for the limit does not hold the session.
    #[tokio::test]
    async fn a_slow_app_is_not_a_stalled_one() {
        let limit = Duration::from_millis(500);
        let (mut app, mut ours) = tokio::io::duplex(1024);
        let msg = vec![7u8; 128 * 1024];
        let read = async {
            let mut part = vec![0u8; 16 * 1024];
            for _ in 0..8 {
                tokio::time::sleep(limit / 5).await;
                app.read_exact(&mut part).await.unwrap();
            }
            app
        };
        let started = Instant::now();
        let (sent, app) = tokio::join!(send(&mut ours, &msg, limit), read);
        assert_eq!(sent, Ok(()));
        assert!(started.elapsed() > limit, "longer than the limit in total");
        assert_eq!(send(&mut ours, &msg, limit).await, Err(STALLED));
        drop(app);
        assert_eq!(send(&mut ours, &msg, limit).await, Err("closed"));
    }

    #[test]
    fn keys_from_a_vnc_app() {
        assert_eq!(keysym_to_code('a' as u32), Some("KeyA"));
        assert_eq!(keysym_to_code('Z' as u32), Some("KeyZ"));
        assert_eq!(keysym_to_code('!' as u32), Some("Digit1"), "the app holds Shift itself");
        assert_eq!(keysym_to_code('?' as u32), Some("Slash"));
        assert_eq!(keysym_to_code(0xff0d), Some("Enter"));
        assert_eq!(keysym_to_code(0xffc9), Some("F12"));
        assert_eq!(keysym_to_code(0xffe3), Some("ControlLeft"));
        assert_eq!(keysym_to_code(0xffb7), Some("Numpad7"));
        assert_eq!(keysym_to_code(0x1000_0000), None);
        // Every name we produce is a key the USB keyboard knows.
        let all = (0x20u32..0x7f).chain(0xfe00..=0xffff);
        let mut known = 0;
        for k in all {
            if let Some(code) = keysym_to_code(k) {
                assert!(crate::kvm::usage(code).is_some() || crate::kvm::modifier_bit(code).is_some(), "{code} (keysym {k:#x})");
                known += 1;
            }
        }
        assert!(known > 150, "{known}");
    }

    #[test]
    fn mouse_buttons_and_wheel() {
        assert_eq!(pointer_of(0b001, 0), (1, 0), "left");
        assert_eq!(pointer_of(0b100, 0), (2, 0), "right is the third RFB button");
        assert_eq!(pointer_of(0b010, 0), (4, 0), "middle");
        assert_eq!(pointer_of(0b101, 0b001), (3, 0));
        assert_eq!(pointer_of(0b01000, 0), (0, 1), "wheel up is a button press");
        assert_eq!(pointer_of(0b01000, 0b01000), (0, 0), "held: no second step");
        assert_eq!(pointer_of(0b10001, 0b00001), (1, -1));
    }

    #[test]
    fn pixel_formats() {
        let ours = PixelFormat::OURS;
        assert!(ours.usable());
        assert_eq!(PixelFormat::parse(&ours.bytes()), ours);
        let mut v = vec![];
        ours.put(&mut v, 0x11, 0x22, 0x33);
        assert_eq!(v, [0x33, 0x22, 0x11, 0], "blue first in memory for the announced format");
        // ZRLE drops the unused byte.
        assert_eq!(ours.cpixel3(), Some(true));
        let mut c = vec![];
        ours.put_cpixel(&mut c, 0x11, 0x22, 0x33);
        assert_eq!(c, [0x33, 0x22, 0x11]);
        let be = PixelFormat { big_endian: true, ..ours };
        let mut c = vec![];
        be.put_cpixel(&mut c, 0x11, 0x22, 0x33);
        assert_eq!(c, [0x11, 0x22, 0x33]);
        // Colour in the upper three bytes: those are kept.
        let hi = PixelFormat { shift: [24, 16, 8], ..ours };
        assert_eq!(hi.cpixel3(), Some(false));
        let mut c = vec![];
        hi.put_cpixel(&mut c, 0x11, 0x22, 0x33);
        assert_eq!(c, [0x33, 0x22, 0x11], "little-endian: bytes 1 to 3");
        // 16 bits (5-6-5) and 8 bits (3-3-2), as Remmina asks for at low quality.
        let p565 = PixelFormat { bpp: 16, depth: 16, big_endian: false, true_colour: true, max: [31, 63, 31], shift: [11, 5, 0] };
        assert!(p565.usable() && p565.cpixel3().is_none());
        let mut v = vec![];
        p565.put(&mut v, 255, 0, 255);
        assert_eq!(v, 0xf81fu16.to_le_bytes());
        let p332 = PixelFormat { bpp: 8, depth: 8, big_endian: false, true_colour: true, max: [7, 7, 3], shift: [0, 3, 6] };
        let mut v = vec![];
        p332.put(&mut v, 255, 255, 255);
        assert_eq!(v, [0xff]);
        // Colour maps and odd sizes are refused.
        assert!(!PixelFormat { true_colour: false, ..ours }.usable());
        assert!(!PixelFormat { bpp: 24, ..ours }.usable());
        assert!(!PixelFormat { shift: [40, 8, 0], ..ours }.usable());
        assert!(!PixelFormat { max: [0, 255, 255], ..ours }.usable());
    }

    fn picture(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> Picture {
        let mut rgba = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let c = f(x, y);
                rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        Picture { w, h, rgba }
    }

    #[test]
    fn only_changed_tiles_are_sent() {
        let a = picture(200, 130, |_, _| [10, 20, 30]);
        assert_eq!(changed(None, &a), [Rect { x: 0, y: 0, w: 200, h: 130 }]);
        assert!(changed(Some(&a), &a).is_empty());
        // One pixel in the second tile of the first row, and the last (narrow, short) tile.
        let b = picture(200, 130, |x, y| if (x, y) == (70, 3) || (x, y) == (199, 129) { [0, 0, 0] } else { [10, 20, 30] });
        assert_eq!(changed(Some(&a), &b), [Rect { x: 64, y: 0, w: 64, h: 64 }, Rect { x: 192, y: 128, w: 8, h: 2 }]);
        // Neighbours in a row become one rectangle.
        let c = picture(200, 130, |x, y| if y == 70 && (60..130).contains(&x) { [0, 0, 0] } else { [10, 20, 30] });
        assert_eq!(changed(Some(&a), &c), [Rect { x: 0, y: 64, w: 192, h: 64 }]);
        // Another size: everything.
        assert_eq!(changed(Some(&a), &picture(64, 64, |_, _| [1, 2, 3])).len(), 1);
    }

    /// One pixel as a VNC app reads it in pixel format `pf`: 3 or 4 bytes,
    /// either byte order. Anything else is an error, not a panic.
    fn pixel_from(b: &[u8], pf: &PixelFormat) -> Result<[u8; 3], String> {
        let v = match (b.len(), pf.big_endian) {
            (3, false) => u32::from_le_bytes([b[0], b[1], b[2], 0]),
            (4, false) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            (3, true) => u32::from_be_bytes([0, b[0], b[1], b[2]]),
            (4, true) => u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
            (n, _) => return Err(format!("{n}-byte pixels are not a format TapKVM sends")),
        };
        Ok([0, 1, 2].map(|i| (((v >> pf.shift[i]) & u32::from(pf.max[i])) * 255 / u32::from(pf.max[i].max(1))) as u8))
    }

    #[test]
    fn pixels_in_both_byte_orders_and_odd_sizes_refused() {
        let mut pf = PixelFormat::OURS;
        let le = pixel_from(&[0x10, 0x20, 0x30, 0], &pf).unwrap();
        pf.big_endian = true;
        assert_eq!(pixel_from(&[0, 0x30, 0x20, 0x10], &pf).unwrap(), le, "the same pixel, big-endian");
        assert!(pixel_from(&[1, 2], &pf).is_err());
        assert!(pixel_from(&[], &pf).is_err());
    }

    /// Undo what `Stills::update` made, as a VNC app would.
    fn unpack(msg: &[u8], inflate: &mut flate2::Decompress, pf: &PixelFormat, into: &mut Picture) {
        assert_eq!(&msg[..2], [0, 0], "FramebufferUpdate");
        let n = u16::from_be_bytes([msg[2], msg[3]]) as usize;
        let mut at = 4;
        let px = if pf.cpixel3().is_some() { 3 } else { usize::from(pf.bpp / 8) };
        for _ in 0..n {
            let f = |i: usize| u16::from_be_bytes([msg[at + i * 2], msg[at + i * 2 + 1]]) as usize;
            let (x, y, w, h) = (f(0), f(1), f(2), f(3));
            let enc = i32::from_be_bytes(msg[at + 8..at + 12].try_into().unwrap());
            at += 12;
            let read = |b: &[u8]| -> [u8; 3] { pixel_from(b, pf).unwrap_or_else(|e| panic!("test decoder: {e}")) };
            let mut set = |px_x: usize, px_y: usize, c: [u8; 3]| into.rgba[(px_y * into.w + px_x) * 4..][..3].copy_from_slice(&c);
            if enc == ENC_RAW {
                for py in y..y + h {
                    for pxx in x..x + w {
                        set(pxx, py, read(&msg[at..at + 4]));
                        at += 4;
                    }
                }
                continue;
            }
            assert_eq!(enc, ENC_ZRLE);
            let len = u32::from_be_bytes(msg[at..at + 4].try_into().unwrap()) as usize;
            at += 4;
            let mut plain = Vec::with_capacity(w * h * 4 + 4096);
            inflate.decompress_vec(&msg[at..at + len], &mut plain, flate2::FlushDecompress::Sync).unwrap();
            at += len;
            let mut p = 0;
            for ty in (y..y + h).step_by(TILE) {
                for tx in (x..x + w).step_by(TILE) {
                    assert_eq!(plain[p], 0, "raw tile");
                    p += 1;
                    for py in ty..(ty + TILE).min(y + h) {
                        for pxx in tx..(tx + TILE).min(x + w) {
                            set(pxx, py, read(&plain[p..p + px]));
                            p += px;
                        }
                    }
                }
            }
            assert_eq!(p, plain.len(), "nothing left over in the rectangle");
        }
        assert_eq!(at, msg.len());
    }

    #[test]
    fn still_pictures_survive_the_trip() {
        let pf = PixelFormat::OURS;
        let first = picture(150, 100, |x, y| [(x * 3 % 256) as u8, (y * 5 % 256) as u8, ((x + y) % 256) as u8]);
        let second = picture(150, 100, |x, y| {
            if x > 100 && y > 70 { [255, 0, 0] } else { [(x * 3 % 256) as u8, (y * 5 % 256) as u8, ((x + y) % 256) as u8] }
        });
        for zrle in [true, false] {
            let mut enc = Stills::new();
            let mut inflate = flate2::Decompress::new(true);
            let mut seen = picture(150, 100, |_, _| [0, 0, 0]);
            let m1 = enc.update(&first, &changed(None, &first), &pf, zrle);
            unpack(&m1, &mut inflate, &pf, &mut seen);
            assert!(seen.rgba == first.rgba, "the whole picture arrives (zrle {zrle})");
            // The second update continues the same zlib stream and carries only what changed.
            let rects = changed(Some(&first), &second);
            assert!(!rects.is_empty() && rects.iter().all(|r| r.x >= 64 && r.y >= 64));
            let m2 = enc.update(&second, &rects, &pf, zrle);
            assert!(m2.len() < m1.len());
            unpack(&m2, &mut inflate, &pf, &mut seen);
            assert!(seen.rgba == second.rgba, "and the change (zrle {zrle})");
        }
        // A large flat picture compresses to very little.
        let flat = picture(1280, 720, |_, _| [16, 16, 16]);
        let m = Stills::new().update(&flat, &changed(None, &flat), &pf, true);
        assert!(m.len() < 40_000, "{}", m.len());
    }

    #[test]
    fn h264_rectangle() {
        let m = h264_update(1280, 720, &[0, 0, 0, 1, 0x67], true);
        assert_eq!(&m[..4], [0, 0, 0, 1], "one rectangle");
        assert_eq!(&m[4..12], [0, 0, 0, 0, 5, 0, 2, 0xd0], "the whole 1280×720");
        assert_eq!(i32::from_be_bytes(m[12..16].try_into().unwrap()), 50);
        assert_eq!(&m[16..24], [0, 0, 0, 5, 0, 0, 0, 1], "length, then flags: reset the decoder");
        assert_eq!(&m[24..], [0, 0, 0, 1, 0x67]);
        assert_eq!(h264_update(4, 4, &[], false)[20..24], [0, 0, 0, 0]);
    }

    /// The same sign-in rules as Remote Desktop: password, permission, the
    /// authenticator code after the password, and D137's required
    /// authenticator; each outcome audited.
    #[tokio::test]
    async fn sign_in_rules_and_the_required_authenticator() {
        use crate::tests::{ADMIN_PW, VIEWER_PW, test_app};
        let (app, _rx) = test_app();
        let app = Arc::new(app);
        let last = |app: &App| {
            let e = app.db.audit_list(1, None, "").unwrap().remove(0);
            format!("{} {} {}", e.actor, e.action, e.result)
        };
        assert!(sign_in(&app, "10.0.0.9", "admin", ADMIN_PW.as_str()).await.unwrap().control);
        assert_eq!(sign_in(&app, "10.0.0.9", "admin", &format!("wrong-{}", ADMIN_PW.as_str())).await.err(), Some("password"));
        assert_eq!(sign_in(&app, "10.0.0.9", "viewer", VIEWER_PW.as_str()).await.err(), Some("permission"));
        app.db.set_setting("auth.require_totp", "1").unwrap();
        assert_eq!(sign_in(&app, "10.0.0.9", "admin", ADMIN_PW.as_str()).await.err(), Some("authenticator required"));
        assert_eq!(last(&app), "admin vnc.login refused: authenticator required (auth.require_totp)");
        let id = app.db.user_by_name("admin").unwrap().unwrap().id;
        let secret = crate::totp::generate_secret();
        app.db.set_totp(id, Some(&secret), true).unwrap();
        let code = crate::totp::code_at(&secret, crate::db::unix_now() as u64).unwrap();
        assert_eq!(sign_in(&app, "10.0.0.9", "admin", ADMIN_PW.as_str()).await.err(), Some("code missing"));
        assert!(sign_in(&app, "10.0.0.9", "admin", &format!("{}{code}", ADMIN_PW.as_str())).await.is_ok());
        assert_eq!(last(&app), "admin vnc.login ok");
    }

    /// A live session ends within one check when it is no longer allowed:
    /// VNC off, time limit, permission gone, account disabled, or (D137) an
    /// authenticator now required for an account without one.
    #[tokio::test]
    async fn live_sessions_end_when_no_longer_allowed() {
        use crate::tests::{ADMIN_PW, test_app};
        let (app, _rx) = test_app();
        let app = Arc::new(app);
        app.db.set_setting("vnc.enabled", "1").unwrap();
        let who = sign_in(&app, "10.0.0.9", "admin", ADMIN_PW.as_str()).await.unwrap();
        let (now, hour) = (Instant::now(), Duration::from_secs(3600));
        assert_eq!(still_allowed(&app, &who, now, hour), None);
        assert_eq!(still_allowed(&app, &who, now, Duration::ZERO).as_deref(), Some("session time limit reached"));
        app.db.set_setting("auth.require_totp", "1").unwrap();
        assert_eq!(still_allowed(&app, &who, now, hour).as_deref(), Some("an authenticator is now required for this account"));
        let secret = crate::totp::generate_secret();
        app.db.set_totp(who.user_id, Some(&secret), true).unwrap();
        assert_eq!(still_allowed(&app, &who, now, hour), None, "set up meanwhile: the session goes on");
        app.db.set_role(who.user_id, "viewer").unwrap();
        assert_eq!(still_allowed(&app, &who, now, hour).as_deref(), Some("VNC permission removed"));
        app.db.set_role(who.user_id, "admin").unwrap();
        app.db.set_disabled(who.user_id, true).unwrap();
        assert_eq!(still_allowed(&app, &who, now, hour).as_deref(), Some("account disabled or removed"));
        app.db.set_disabled(who.user_id, false).unwrap();
        app.db.set_setting("vnc.enabled", "0").unwrap();
        assert_eq!(still_allowed(&app, &who, now, hour).as_deref(), Some("VNC turned off"));
    }

    #[tokio::test]
    async fn messages_from_the_app() {
        let mut bytes: Vec<u8> = vec![0, 0, 0, 0];
        bytes.extend_from_slice(&PixelFormat::OURS.bytes());
        bytes.extend_from_slice(&[2, 0, 0, 3]);
        for e in [ENC_H264, ENC_ZRLE, ENC_DESKTOP_SIZE] {
            bytes.extend_from_slice(&e.to_be_bytes());
        }
        bytes.extend_from_slice(&[3, 1, 0, 0, 0, 0, 5, 0, 2, 0xd0]);
        bytes.extend_from_slice(&[4, 1, 0, 0, 0, 0, 0xff, 0x0d]);
        bytes.extend_from_slice(&[5, 0b101, 0x02, 0x80, 0x01, 0x68]);
        bytes.extend_from_slice(&[6, 0, 0, 0, 0, 0, 0, 3, b'a', b'b', b'c']);
        bytes.extend_from_slice(&[3, 0, 0, 0, 0, 0, 0, 1, 0, 1]);
        bytes.push(99);
        let mut r = &bytes[..];
        assert_eq!(read_message(&mut r).await.unwrap(), Some(FromApp::PixelFormat(PixelFormat::OURS)));
        assert_eq!(read_message(&mut r).await.unwrap(), Some(FromApp::Encodings(vec![50, 16, -223])));
        assert_eq!(read_message(&mut r).await.unwrap(), Some(FromApp::Request { incremental: true }));
        assert_eq!(read_message(&mut r).await.unwrap(), Some(FromApp::Key { down: true, keysym: 0xff0d }));
        assert_eq!(read_message(&mut r).await.unwrap(), Some(FromApp::Pointer { mask: 5, x: 640, y: 360 }));
        assert_eq!(read_message(&mut r).await.unwrap(), Some(FromApp::Cut), "clipboard text is skipped whole");
        assert_eq!(read_message(&mut r).await.unwrap(), Some(FromApp::Request { incremental: false }));
        assert_eq!(read_message(&mut r).await.unwrap(), None, "an unknown message ends the session");
        // A clipboard claim of 4 GB is refused instead of read.
        let mut r = &[6u8, 0, 0, 0, 0xff, 0xff, 0xff, 0xff][..];
        assert!(read_message(&mut r).await.is_err());
    }
}
