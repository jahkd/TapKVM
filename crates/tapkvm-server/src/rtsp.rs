//! RTSP endpoint for Home Assistant (D43).
//!
//! Home Assistant (Generic Camera / go2rtc) and tools like ffmpeg or VLC read
//! `rtsp://<box>:8554/stream`. We serve the H.264 we already encode and the
//! Opus audio, repackaged as RTP (RFC 6184 / RFC 7587): no second encode, so
//! one RTSP reader costs about one extra viewer.
//!
//! * **Transport:** RTP interleaved over the RTSP TCP connection (recommended:
//!   one port, no loss on Wi-Fi) **or** RTP/UDP unicast, which many phone
//!   players (VLC, ExoPlayer-based apps) try first. UDP packets go only to the
//!   address of the signed-in RTSP connection (a `destination=` is ignored), so
//!   the server can't be used to send traffic elsewhere. Multicast: `461`.
//! * **Auth:** HTTP Digest (MD5, RFC 2617) against **Home Assistant logins**
//!   (`ha_logins` table, created in the admin GUI). The password never crosses
//!   the network. Nonces are stateless (time + keyed hash, 5 min). Failed
//!   attempts are rate limited per IP. No Basic auth.
//! * **Exposure:** off by default; home network / VPN addresses only unless
//!   the admin allows public addresses; at most [`MAX_SESSIONS`] connections.
//! * **Revocation:** deleting a login or turning RTSP off ends live streams.

use crate::app::App;
use crate::db::HaLogin;
use crate::ha::{self, HaSettings};
use base64::Engine;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tapkvm_proto::{FrameHeader, MediaKind};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast::error::RecvError;
use tracing::{debug, info, warn};

pub const PATH: &str = "/stream";
/// Signed-in RTSP sessions at once (each costs about one extra viewer).
pub const MAX_SESSIONS: usize = 4;
/// Open connections at once, signed in or not, and per address. Unsigned
/// connections must sign in within [`PRE_AUTH_S`]: together these stop anyone on
/// the network from holding every slot without a login (security review T1).
const MAX_CONNS: usize = 16;
const MAX_CONNS_PER_IP: usize = 4;
const PRE_AUTH_S: u64 = 10;
const MAX_REQUEST: usize = 16 * 1024;
/// RTP payload size: fits a 1500-byte MTU with IP/TCP/RTP headers.
const RTP_MTU: usize = 1400;
const NONCE_TTL_S: i64 = 300;
const SKIP_MSGS: usize = 200;
const PT_H264: u8 = 96;
const PT_OPUS: u8 = 97;

// ------------------------------------------------------------------ requests

#[derive(Debug, Default, Clone)]
pub struct Request {
    pub method: String,
    pub uri: String,
    pub headers: Vec<(String, String)>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn cseq(&self) -> &str {
        self.header("CSeq").unwrap_or("0")
    }
}

/// One complete request at the start of `buf`: `Ok(None)` if more bytes are needed.
pub fn parse_request(buf: &[u8]) -> Result<Option<(Request, usize)>, String> {
    let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return if buf.len() > MAX_REQUEST { Err("request too large".into()) } else { Ok(None) };
    };
    let head = std::str::from_utf8(&buf[..end]).map_err(|_| "request is not UTF-8")?;
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let mut parts = first.split(' ');
    let (Some(method), Some(uri), Some(ver)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(format!("bad request line: {first:.80}"));
    };
    if !ver.starts_with("RTSP/1.") || method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') {
        return Err(format!("not an RTSP request: {first:.80}"));
    }
    let mut headers = vec![];
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let req = Request { method: method.into(), uri: uri.into(), headers };
    let body = req.header("Content-Length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    if body > MAX_REQUEST {
        return Err("request body too large".into());
    }
    let total = end + 4 + body;
    if buf.len() < total {
        return Ok(None);
    }
    Ok(Some((req, total)))
}

/// Path of an RTSP URI (`rtsp://host:port/stream/trackID=0?x` → `/stream/trackID=0`).
pub fn uri_path(uri: &str) -> &str {
    let rest = uri.split_once("://").map(|(_, r)| r).unwrap_or(uri);
    let p = rest.find('/').map(|i| &rest[i..]).unwrap_or("/");
    p.split(['?', '#']).next().unwrap_or("/")
}

/// Which track a SETUP URI addresses: `Some(0)` video, `Some(1)` audio.
pub fn track_of(uri: &str) -> Option<u8> {
    let p = uri_path(uri).trim_end_matches('/');
    let rest = p.strip_prefix(PATH)?;
    match rest {
        "/trackID=0" => Some(0),
        "/trackID=1" => Some(1),
        _ => None,
    }
}

fn path_ok(uri: &str) -> bool {
    let p = uri_path(uri).trim_end_matches('/');
    p == PATH || p == "*" || track_of(uri).is_some() || uri == "*"
}

pub fn response(code: u16, reason: &str, cseq: &str, extra: &[(&str, String)], body: &str) -> Vec<u8> {
    let mut s = format!("RTSP/1.0 {code} {reason}\r\nCSeq: {cseq}\r\nServer: TapKVM\r\n");
    for (k, v) in extra {
        s.push_str(&format!("{k}: {v}\r\n"));
    }
    if !body.is_empty() {
        s.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    s.push_str("\r\n");
    s.push_str(body);
    s.into_bytes()
}

// -------------------------------------------------------------------- digest

/// The nonce's MAC covers its time **and the client's address**, so a sign-in
/// captured on the network can't be replayed from another machine (security
/// review T2).
fn nonce_mac(key: &[u8; 32], ts: i64, ip: &str) -> String {
    let mut h = Sha256::new();
    h.update(key);
    h.update(ts.to_le_bytes());
    h.update(ip.as_bytes());
    hex::encode(&h.finalize()[..12])
}

pub fn make_nonce(key: &[u8; 32], now: i64, ip: &str) -> String {
    format!("{now:x}{}", nonce_mac(key, now, ip))
}

#[derive(Debug, PartialEq, Eq)]
pub enum NonceCheck {
    Valid,
    Stale,
    Invalid,
}

pub fn check_nonce(key: &[u8; 32], nonce: &str, now: i64, ip: &str) -> NonceCheck {
    if nonce.len() <= 24 || !nonce.is_ascii() {
        return NonceCheck::Invalid;
    }
    let (ts, mac) = nonce.split_at(nonce.len() - 24);
    let Ok(ts) = i64::from_str_radix(ts, 16) else { return NonceCheck::Invalid };
    if !ct_eq(mac.as_bytes(), nonce_mac(key, ts, ip).as_bytes()) {
        return NonceCheck::Invalid;
    }
    // Saturating: a clock that is badly wrong makes nonces stale, not a panic.
    if now.saturating_sub(ts) > NONCE_TTL_S || ts > now.saturating_add(60) { NonceCheck::Stale } else { NonceCheck::Valid }
}

/// `Digest username="a", realm="TapKVM", …` → map of lowercase keys.
pub fn parse_digest(h: &str) -> Option<HashMap<String, String>> {
    let rest = h.trim().strip_prefix("Digest")?.trim_start();
    let mut m = HashMap::new();
    let mut s = rest;
    while !s.is_empty() {
        let (k, after) = s.split_once('=')?;
        let k = k.trim().trim_start_matches(',').trim().to_ascii_lowercase();
        let after = after.trim_start();
        let (v, next) = if let Some(q) = after.strip_prefix('"') {
            let end = q.find('"')?;
            (&q[..end], &q[end + 1..])
        } else {
            let end = after.find(',').unwrap_or(after.len());
            (after[..end].trim(), &after[end..])
        };
        m.insert(k, v.to_string());
        s = next.trim_start().trim_start_matches(',').trim_start();
    }
    Some(m)
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Check a Digest response against the stored HA1 (RFC 2617, with or without qop=auth).
pub fn verify_digest(p: &HashMap<String, String>, method: &str, ha1: &str) -> bool {
    let (Some(nonce), Some(uri), Some(resp)) = (p.get("nonce"), p.get("uri"), p.get("response")) else { return false };
    if p.get("algorithm").is_some_and(|a| !a.eq_ignore_ascii_case("MD5")) {
        return false;
    }
    let ha2 = ha::md5_hex(&format!("{method}:{uri}"));
    let expect = match p.get("qop").map(String::as_str) {
        Some("auth") => {
            let (Some(nc), Some(cnonce)) = (p.get("nc"), p.get("cnonce")) else { return false };
            ha::md5_hex(&format!("{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}"))
        }
        Some(_) => return false,
        None => ha::md5_hex(&format!("{ha1}:{nonce}:{ha2}")),
    };
    ct_eq(expect.as_bytes(), resp.to_ascii_lowercase().as_bytes())
}

// ----------------------------------------------------------------------- SDP

pub fn sdp(sps: Option<&[u8]>, pps: Option<&[u8]>, audio_channels: Option<u8>, session_id: u64) -> String {
    let b64 = base64::engine::general_purpose::STANDARD;
    let profile = sps.filter(|s| s.len() >= 4).map(|s| hex::encode(&s[1..4])).unwrap_or_else(|| "640028".into());
    let mut fmtp = format!("packetization-mode=1;profile-level-id={profile}");
    if let (Some(s), Some(p)) = (sps, pps) {
        fmtp.push_str(&format!(";sprop-parameter-sets={},{}", b64.encode(s), b64.encode(p)));
    }
    let mut out = format!(
        "v=0\r\no=- {session_id} 1 IN IP4 0.0.0.0\r\ns=TapKVM\r\nc=IN IP4 0.0.0.0\r\nt=0 0\r\na=control:*\r\na=range:npt=0-\r\n\
         m=video 0 RTP/AVP {PT_H264}\r\na=rtpmap:{PT_H264} H264/90000\r\na=fmtp:{PT_H264} {fmtp}\r\na=control:trackID=0\r\n"
    );
    if let Some(ch) = audio_channels {
        // RFC 7587: always opus/48000/2 in rtpmap; sprop-stereo says what we send.
        out.push_str(&format!(
            "m=audio 0 RTP/AVP {PT_OPUS}\r\na=rtpmap:{PT_OPUS} opus/48000/2\r\na=fmtp:{PT_OPUS} sprop-stereo={}\r\na=control:trackID=1\r\n",
            u8::from(ch >= 2)
        ));
    }
    out
}

// ----------------------------------------------------------------------- RTP

/// NAL units of an Annex-B access unit (start codes removed, empty ones skipped).
pub fn split_nals(au: &[u8]) -> Vec<&[u8]> {
    let mut starts = vec![];
    let mut i = 0;
    while i + 3 <= au.len() {
        if au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 1 {
            starts.push((i, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = vec![];
    for (n, &(sc, data)) in starts.iter().enumerate() {
        let _ = sc;
        let mut end = starts.get(n + 1).map(|&(s, _)| s).unwrap_or(au.len());
        // A 4-byte start code leaves a trailing zero on the previous NAL.
        while end > data && au[end - 1] == 0 && n + 1 < starts.len() {
            end -= 1;
        }
        if end > data {
            out.push(&au[data..end]);
        }
    }
    out
}

/// SPS and PPS from an access unit (keyframes carry them: `repeat_sequence_header=1`).
pub fn param_sets(au: &[u8]) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let mut sps = None;
    let mut pps = None;
    for n in split_nals(au) {
        match n[0] & 0x1f {
            7 if sps.is_none() => sps = Some(n.to_vec()),
            8 if pps.is_none() => pps = Some(n.to_vec()),
            _ => {}
        }
    }
    (sps, pps)
}

/// RTP payloads for one NAL unit: single NAL packet or FU-A fragments (RFC 6184).
pub fn packetize_h264(nal: &[u8], mtu: usize) -> Vec<Vec<u8>> {
    if nal.len() <= mtu {
        return vec![nal.to_vec()];
    }
    let ind = (nal[0] & 0xe0) | 28;
    let typ = nal[0] & 0x1f;
    let body = &nal[1..];
    let chunk = mtu - 2;
    let n = body.len().div_ceil(chunk);
    (0..n)
        .map(|i| {
            let part = &body[i * chunk..((i + 1) * chunk).min(body.len())];
            let mut hdr = typ;
            if i == 0 {
                hdr |= 0x80;
            }
            if i == n - 1 {
                hdr |= 0x40;
            }
            let mut v = Vec::with_capacity(part.len() + 2);
            v.extend_from_slice(&[ind, hdr]);
            v.extend_from_slice(part);
            v
        })
        .collect()
}

/// RTP/RTCP over UDP for one track. Packets go only to the RTSP peer's address.
pub struct Udp {
    pub rtp: tokio::net::UdpSocket,
    pub rtcp: tokio::net::UdpSocket,
    pub to_rtp: SocketAddr,
    pub to_rtcp: SocketAddr,
}

pub struct Track {
    /// Interleaved channel (TCP); for UDP only an internal tag (RTP = channel, RTCP = channel + 1).
    pub channel: u8,
    pub pt: u8,
    pub ssrc: u32,
    pub seq: u16,
    pub clock: u32,
    pub ts_base: u32,
    pub packets: u32,
    pub octets: u32,
    pub udp: Option<Udp>,
}

impl Track {
    pub fn new(channel: u8, pt: u8, clock: u32) -> Self {
        Self { channel, pt, ssrc: rand::random(), seq: rand::random(), clock, ts_base: rand::random(), packets: 0, octets: 0, udp: None }
    }

    pub fn rtp_ts(&self, pts_us: u64) -> u32 {
        self.ts_base.wrapping_add((pts_us as u128 * self.clock as u128 / 1_000_000) as u32)
    }

    /// One interleaved RTP packet (`$`, channel, length, RTP header, payload).
    pub fn packet(&mut self, out: &mut Vec<u8>, marker: bool, ts: u32, payload: &[u8]) {
        let len = 12 + payload.len();
        out.extend_from_slice(&[b'$', self.channel]);
        out.extend_from_slice(&(len as u16).to_be_bytes());
        out.push(0x80);
        out.push(self.pt | if marker { 0x80 } else { 0 });
        out.extend_from_slice(&self.seq.to_be_bytes());
        out.extend_from_slice(&ts.to_be_bytes());
        out.extend_from_slice(&self.ssrc.to_be_bytes());
        out.extend_from_slice(payload);
        self.seq = self.seq.wrapping_add(1);
        self.packets = self.packets.wrapping_add(1);
        self.octets = self.octets.wrapping_add(payload.len() as u32);
    }

    /// RTCP sender report on channel+1: maps wall clock to RTP time so the
    /// receiver can line audio up with video.
    pub fn sender_report(&self, out: &mut Vec<u8>, now_pts_us: u64, unix_us: u128) {
        const NTP_OFFSET: u128 = 2_208_988_800;
        let secs = unix_us / 1_000_000 + NTP_OFFSET;
        let frac = ((unix_us % 1_000_000) << 32) / 1_000_000;
        out.extend_from_slice(&[b'$', self.channel.wrapping_add(1), 0, 28]);
        out.extend_from_slice(&[0x80, 200, 0, 6]);
        out.extend_from_slice(&self.ssrc.to_be_bytes());
        out.extend_from_slice(&(secs as u32).to_be_bytes());
        out.extend_from_slice(&(frac as u32).to_be_bytes());
        out.extend_from_slice(&self.rtp_ts(now_pts_us).to_be_bytes());
        out.extend_from_slice(&self.packets.to_be_bytes());
        out.extend_from_slice(&self.octets.to_be_bytes());
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Transport {
    /// Interleaved channels on the RTSP connection.
    Tcp(u8, u8),
    /// Client RTP and RTCP ports.
    Udp(u16, u16),
}

/// Pick the first transport we support from a Transport header (it may list
/// several, comma-separated, in the client's order of preference).
pub fn choose_transport(header: &str, default_ch: u8) -> Option<Transport> {
    for spec in header.split(',') {
        let parts: Vec<&str> = spec.split(';').map(str::trim).collect();
        let proto = parts.first().copied().unwrap_or("").to_ascii_uppercase();
        if parts.iter().any(|p| p.eq_ignore_ascii_case("multicast")) {
            continue;
        }
        match proto.as_str() {
            "RTP/AVP/TCP" => {
                return Some(Transport::Tcp(
                    interleaved(spec).map(|x| x.0).unwrap_or(default_ch),
                    interleaved(spec).map(|x| x.1).unwrap_or(default_ch + 1),
                ));
            }
            "RTP/AVP" | "RTP/AVP/UDP" => {
                let v = parts.iter().find_map(|p| p.strip_prefix("client_port="))?;
                let (a, b) = v.split_once('-').unwrap_or((v, ""));
                let a: u16 = a.trim().parse().ok().filter(|p| *p > 0)?;
                let b: u16 = if b.is_empty() { a.checked_add(1)? } else { b.trim().parse().ok()? };
                return Some(Transport::Udp(a, b));
            }
            _ => continue,
        }
    }
    None
}

/// Bind an RTP/RTCP socket pair (even/odd ports when possible) matching the peer's address family.
async fn bind_pair(peer: &SocketAddr) -> std::io::Result<(tokio::net::UdpSocket, tokio::net::UdpSocket)> {
    use tokio::net::UdpSocket;
    let any = if peer.is_ipv4() { "0.0.0.0" } else { "[::]" };
    for _ in 0..20 {
        let a = UdpSocket::bind(format!("{any}:0")).await?;
        let p = a.local_addr()?.port();
        if p % 2 == 0
            && p < u16::MAX
            && let Ok(b) = UdpSocket::bind(format!("{any}:{}", p + 1)).await
        {
            return Ok((a, b));
        }
    }
    Ok((UdpSocket::bind(format!("{any}:0")).await?, UdpSocket::bind(format!("{any}:0")).await?))
}

/// Send what a track produced: as-is on the RTSP connection (TCP), or one
/// datagram per packet (UDP; dropped rather than stalling when the buffer is full).
async fn deliver(c: &mut Conn, t: &Track, out: &[u8]) -> bool {
    let Some(u) = &t.udp else { return c.send(out).await };
    let mut i = 0;
    while i + 4 <= out.len() {
        let n = u16::from_be_bytes([out[i + 2], out[i + 3]]) as usize;
        let Some(d) = out.get(i + 4..i + 4 + n) else { break };
        let (sock, to) = if out[i + 1] == t.channel { (&u.rtp, u.to_rtp) } else { (&u.rtcp, u.to_rtcp) };
        let _ = sock.try_send_to(d, to);
        i += 4 + n;
    }
    true
}

/// Wait for an RTCP datagram from the client on any UDP track (liveness).
async fn rtcp_in(video: &Option<Track>, audio: &Option<Track>) {
    let mut buf = [0u8; 1500];
    let socks: Vec<&tokio::net::UdpSocket> = [video, audio].into_iter().flatten().filter_map(|t| t.udp.as_ref()).map(|u| &u.rtcp).collect();
    match socks.as_slice() {
        [] => std::future::pending().await,
        [a] => {
            let _ = a.recv_from(&mut buf).await;
        }
        [a, b, ..] => {
            let mut buf2 = [0u8; 1500];
            tokio::select! { _ = a.recv_from(&mut buf) => {}, _ = b.recv_from(&mut buf2) => {} }
        }
    }
}

/// Parse `interleaved=a-b` from a Transport header.
pub fn interleaved(transport: &str) -> Option<(u8, u8)> {
    let v = transport.split(';').find_map(|p| p.trim().strip_prefix("interleaved="))?;
    let (a, b) = v.split_once('-').unwrap_or((v, ""));
    let a: u8 = a.trim().parse().ok()?;
    let b: u8 = if b.is_empty() { a.checked_add(1)? } else { b.trim().parse().ok()? };
    Some((a, b))
}

// -------------------------------------------------------------------- server

/// Listener task: follows the settings (on/off, port) until the server exits.
pub async fn run(app: Arc<App>) {
    let conns = Arc::new(AtomicUsize::new(0));
    let authed = Arc::new(AtomicUsize::new(0));
    let per_ip: Arc<std::sync::Mutex<HashMap<std::net::IpAddr, usize>>> = Default::default();
    loop {
        let s = HaSettings::load(&app);
        if !s.rtsp_enabled {
            *app.ha.rtsp.lock().unwrap() = Default::default();
            ha::kick_logins(&app, None);
            wait_change(&app, Duration::from_secs(10)).await;
            continue;
        }
        let listener = match bind(s.rtsp_port).await {
            Ok(l) => l,
            Err(e) => {
                warn!("RTSP: cannot listen on port {}: {e}", s.rtsp_port);
                *app.ha.rtsp.lock().unwrap() = ha::RtspStatus { listening: None, error: Some(format!("port {}: {e}", s.rtsp_port)) };
                wait_change(&app, Duration::from_secs(30)).await;
                continue;
            }
        };
        info!(
            "RTSP for Home Assistant listening on port {} ({})",
            s.rtsp_port,
            if s.rtsp_allow_public { "all addresses" } else { "home network/VPN only" }
        );
        *app.ha.rtsp.lock().unwrap() = ha::RtspStatus { listening: Some(s.rtsp_port), error: None };
        loop {
            tokio::select! {
                r = listener.accept() => {
                    let Ok((sock, peer)) = r else { continue };
                    if !s.rtsp_allow_public && !ha::is_local(peer.ip()) {
                        debug!("RTSP: refused {peer}: not a home network/VPN address");
                        continue;
                    }
                    if conns.load(Ordering::Relaxed) >= MAX_CONNS {
                        debug!("RTSP: refused {peer}: {MAX_CONNS} connections already");
                        continue;
                    }
                    {
                        let mut m = per_ip.lock().unwrap();
                        let n = m.entry(peer.ip()).or_insert(0);
                        if *n >= MAX_CONNS_PER_IP {
                            debug!("RTSP: refused {peer}: {MAX_CONNS_PER_IP} connections from this address already");
                            continue;
                        }
                        *n += 1;
                    }
                    conns.fetch_add(1, Ordering::Relaxed);
                    let (app, conns, per_ip, authed) = (app.clone(), conns.clone(), per_ip.clone(), authed.clone());
                    tokio::spawn(async move {
                        session(&app, sock, peer, authed).await;
                        conns.fetch_sub(1, Ordering::Relaxed);
                        let mut m = per_ip.lock().unwrap();
                        if let Some(n) = m.get_mut(&peer.ip()) {
                            *n -= 1;
                            if *n == 0 {
                                m.remove(&peer.ip());
                            }
                        }
                    });
                }
                _ = wait_change(&app, Duration::from_secs(10)) => {
                    let now = HaSettings::load(&app);
                    if (now.rtsp_enabled, now.rtsp_port, now.rtsp_allow_public) != (s.rtsp_enabled, s.rtsp_port, s.rtsp_allow_public) {
                        info!("RTSP settings changed: restarting the listener");
                        ha::kick_logins(&app, None);
                        break;
                    }
                }
            }
        }
    }
}

async fn wait_change(app: &App, max: Duration) {
    let _ = tokio::time::timeout(max, app.ha.changed.notified()).await;
}

async fn bind(port: u16) -> std::io::Result<TcpListener> {
    match TcpListener::bind(("::", port)).await {
        Ok(l) => Ok(l), // dual-stack on Linux: IPv4 arrives as ::ffff:a.b.c.d
        Err(_) => TcpListener::bind(("0.0.0.0", port)).await,
    }
}

struct Conn {
    rd: tokio::net::tcp::OwnedReadHalf,
    wr: tokio::net::tcp::OwnedWriteHalf,
    buf: Vec<u8>,
}

#[derive(Debug)]
pub(crate) enum Input {
    Request(Request),
    /// Interleaved data from the client (RTCP receiver reports): ignored.
    Data,
}

/// Take the next request or interleaved packet off the front of `buf`:
/// `Ok(None)` = more bytes needed, `Err` = the connection can't be followed.
pub(crate) fn next_input(buf: &mut Vec<u8>) -> Result<Option<Input>, String> {
    if buf.first() == Some(&b'$') {
        if buf.len() >= 4 {
            let n = 4 + u16::from_be_bytes([buf[2], buf[3]]) as usize;
            if buf.len() >= n {
                buf.drain(..n);
                return Ok(Some(Input::Data));
            }
        }
    } else if !buf.is_empty()
        && let Some((r, n)) = parse_request(buf)?
    {
        buf.drain(..n);
        return Ok(Some(Input::Request(r)));
    }
    if buf.len() > 2 * MAX_REQUEST + 70_000 {
        return Err("too much buffered".into());
    }
    Ok(None)
}

impl Conn {
    /// Next request or interleaved packet; `None` on EOF/error.
    async fn next(&mut self) -> Option<Input> {
        loop {
            match next_input(&mut self.buf) {
                Ok(Some(i)) => return Some(i),
                Ok(None) => {}
                Err(e) => {
                    debug!("RTSP: {e}");
                    return None;
                }
            }
            let mut tmp = [0u8; 4096];
            match self.rd.read(&mut tmp).await {
                Ok(0) | Err(_) => return None,
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
            }
        }
    }

    async fn send(&mut self, b: &[u8]) -> bool {
        matches!(tokio::time::timeout(Duration::from_secs(10), self.wr.write_all(b)).await, Ok(Ok(())))
    }
}

enum Auth {
    Ok(HaLogin),
    /// Respond 401 (optionally `stale`), after counting a failure if `failed`.
    Challenge {
        stale: bool,
        failed: bool,
    },
}

fn authenticate(app: &App, req: &Request, ip: &str) -> Auth {
    let Some(p) = req.header("Authorization").and_then(parse_digest) else {
        return Auth::Challenge { stale: false, failed: false };
    };
    let now = crate::db::unix_now();
    match check_nonce(&app.ha.nonce_key, p.get("nonce").map(String::as_str).unwrap_or(""), now, ip) {
        NonceCheck::Valid => {}
        NonceCheck::Stale => return Auth::Challenge { stale: true, failed: false },
        NonceCheck::Invalid => return Auth::Challenge { stale: false, failed: true },
    }
    // The signed URI must be this request's (no reusing a response for another request).
    if p.get("realm").map(String::as_str) != Some(ha::REALM) || p.get("uri").map(String::as_str) != Some(req.uri.as_str()) {
        return Auth::Challenge { stale: false, failed: true };
    }
    let user = p.get("username").cloned().unwrap_or_default();
    match app.db.ha_login_by_username(&user).ok().flatten() {
        Some(l) if verify_digest(&p, &req.method, &l.ha1) => Auth::Ok(l),
        _ => Auth::Challenge { stale: false, failed: true },
    }
}

fn challenge(app: &App, req: &Request, stale: bool, ip: &str) -> Vec<u8> {
    let nonce = make_nonce(&app.ha.nonce_key, crate::db::unix_now(), ip);
    let mut v = format!("Digest realm=\"{}\", nonce=\"{nonce}\", algorithm=MD5", ha::REALM);
    if stale {
        v.push_str(", stale=TRUE");
    }
    response(401, "Unauthorized", req.cseq(), &[("WWW-Authenticate", v)], "")
}

async fn describe_sdp(app: &App, session_id: u64) -> String {
    // Wait briefly for a keyframe (SPS/PPS); without one the parameter sets
    // still arrive in-band with every keyframe. A picture above 1080p30 says nothing:
    // this session gets the smaller one that follows, so its sets stay out.
    let deadline = Instant::now() + Duration::from_secs(4);
    let (mut sps, mut pps) = (None, None);
    loop {
        let (gop, _) = app.hub.subscribe();
        if let Some(k) = gop.first().filter(|m| m.kind == MediaKind::Video && m.keyframe)
            && let Ok((_, payload)) = FrameHeader::decode(&k.msg)
        {
            if k.large.is_some() {
                break;
            }
            (sps, pps) = param_sets(payload);
        }
        if sps.is_some() || Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // Offer audio whenever it is turned on, not only while it flows: a reader
    // that connects during a gap (source silent, I2S re-plugged) would
    // otherwise stay without an audio track for its whole session.
    let audio = if app.audio_enabled() { Some(app.hub.audio_config().map(|a| a.channels).unwrap_or(2)) } else { None };
    sdp(sps.as_deref(), pps.as_deref(), audio, session_id)
}

/// Releases a signed-in slot when the session ends, however it ends.
struct AuthedGuard(Arc<AtomicUsize>);

impl Drop for AuthedGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn session(app: &Arc<App>, sock: TcpStream, peer: SocketAddr, authed: Arc<AtomicUsize>) {
    let _ = sock.set_nodelay(true);
    let ip = match peer.ip() {
        std::net::IpAddr::V6(v) => v.to_ipv4_mapped().map(|m| m.to_string()).unwrap_or_else(|| v.to_string()),
        v4 => v4.to_string(),
    };
    let peer_v4 = match peer.ip() {
        std::net::IpAddr::V6(v) => v.to_ipv4_mapped().map(|m| SocketAddr::new(m.into(), peer.port())).unwrap_or(peer),
        _ => peer,
    };
    let (rd, wr) = sock.into_split();
    let mut c = Conn { rd, wr, buf: Vec::with_capacity(4096) };
    let limit_key = format!("rtsp:{}", crate::auth::limit_key(&ip.to_string()));
    let session_id: u64 = rand::random::<u64>() >> 1;
    let sid = format!("{session_id:X}");
    let mut login: Option<HaLogin> = None;
    let pre_auth_deadline = tokio::time::Instant::now() + Duration::from_secs(PRE_AUTH_S);
    // Holds one of the MAX_SESSIONS signed-in slots until this function returns.
    let mut _counted: Option<AuthedGuard> = None;
    let mut video: Option<Track> = None;
    let mut audio: Option<Track> = None;

    // ---- setup phase: until PLAY (60 s idle limit).
    loop {
        // Until signed in, the whole connection gets PRE_AUTH_S; after, 60 s per request.
        let wait = match login {
            Some(_) => Duration::from_secs(60),
            None => pre_auth_deadline.saturating_duration_since(tokio::time::Instant::now()),
        };
        let Ok(Some(input)) = tokio::time::timeout(wait, c.next()).await else { return };
        let Input::Request(req) = input else { continue };
        let cseq = req.cseq().to_string();
        if req.method == "OPTIONS" {
            let r = response(200, "OK", &cseq, &[("Public", "OPTIONS, DESCRIBE, SETUP, PLAY, TEARDOWN, GET_PARAMETER".into())], "");
            if !c.send(&r).await {
                return;
            }
            continue;
        }
        if !app.login_ip.allowed(&limit_key) {
            let _ = c.send(&response(403, "Forbidden", &cseq, &[], "")).await;
            warn!("RTSP: {ip} blocked after repeated wrong logins");
            return;
        }
        match authenticate(app, &req, &ip) {
            Auth::Ok(l) => {
                if login.is_none() {
                    app.login_ip.success(&limit_key);
                    if authed.fetch_add(1, Ordering::Relaxed) >= MAX_SESSIONS {
                        authed.fetch_sub(1, Ordering::Relaxed);
                        let _ = c.send(&response(453, "Not Enough Bandwidth", &cseq, &[], "")).await;
                        debug!("RTSP: refused {ip}: {MAX_SESSIONS} signed-in sessions already");
                        return;
                    }
                    _counted = Some(AuthedGuard(authed.clone()));
                }
                login = Some(l);
            }
            Auth::Challenge { stale, failed } => {
                if failed {
                    app.login_ip.fail(&limit_key);
                    debug!("RTSP: wrong login from {ip}");
                }
                if !c.send(&challenge(app, &req, stale, &ip)).await {
                    return;
                }
                continue;
            }
        }
        if !path_ok(&req.uri) {
            if !c.send(&response(404, "Not Found", &cseq, &[], "")).await {
                return;
            }
            continue;
        }
        let r = match req.method.as_str() {
            "DESCRIBE" => {
                let body = describe_sdp(app, session_id).await;
                let base = format!("{}/", req.uri.trim_end_matches('/'));
                response(200, "OK", &cseq, &[("Content-Type", "application/sdp".into()), ("Content-Base", base)], &body)
            }
            "SETUP" => {
                let transport = req.header("Transport").unwrap_or("");
                match track_of(&req.uri) {
                    None => response(404, "Not Found", &cseq, &[], ""),
                    Some(t) => match choose_transport(transport, t * 2) {
                        None => response(461, "Unsupported Transport", &cseq, &[], ""),
                        Some(Transport::Tcp(a, b)) => {
                            let tr = if t == 0 { Track::new(a, PT_H264, 90_000) } else { Track::new(a, PT_OPUS, 48_000) };
                            let tv = format!("RTP/AVP/TCP;unicast;interleaved={a}-{b};ssrc={:08X}", tr.ssrc);
                            if t == 0 {
                                video = Some(tr)
                            } else {
                                audio = Some(tr)
                            }
                            response(200, "OK", &cseq, &[("Transport", tv), ("Session", format!("{sid};timeout=60"))], "")
                        }
                        Some(Transport::Udp(cr, cc)) => match bind_pair(&peer_v4).await {
                            Err(e) => {
                                warn!("RTSP: no UDP ports: {e}");
                                response(461, "Unsupported Transport", &cseq, &[], "")
                            }
                            Ok((rtp, rtcp)) => {
                                let sp =
                                    (rtp.local_addr().map(|a| a.port()).unwrap_or(0), rtcp.local_addr().map(|a| a.port()).unwrap_or(0));
                                let mut tr = if t == 0 { Track::new(t * 2, PT_H264, 90_000) } else { Track::new(t * 2, PT_OPUS, 48_000) };
                                let ip = peer_v4.ip();
                                tr.udp = Some(Udp { rtp, rtcp, to_rtp: SocketAddr::new(ip, cr), to_rtcp: SocketAddr::new(ip, cc) });
                                let tv =
                                    format!("RTP/AVP;unicast;client_port={cr}-{cc};server_port={}-{};ssrc={:08X}", sp.0, sp.1, tr.ssrc);
                                if t == 0 {
                                    video = Some(tr)
                                } else {
                                    audio = Some(tr)
                                }
                                response(200, "OK", &cseq, &[("Transport", tv), ("Session", format!("{sid};timeout=60"))], "")
                            }
                        },
                    },
                }
            }
            "PLAY" => {
                if video.is_none() && audio.is_none() {
                    response(455, "Method Not Valid in This State", &cseq, &[], "")
                } else if app.hub.viewer_count() >= app.cfg.server.max_viewers {
                    response(453, "Not Enough Bandwidth", &cseq, &[], "")
                } else {
                    let now = app.hub.pts_us();
                    let base = req.uri.trim_end_matches('/').to_string();
                    let mut info = vec![];
                    for (n, t) in [(0, &video), (1, &audio)] {
                        if let Some(t) = t {
                            info.push(format!("url={base}/trackID={n};seq={};rtptime={}", t.seq, t.rtp_ts(now)));
                        }
                    }
                    let r = response(
                        200,
                        "OK",
                        &cseq,
                        &[("Session", sid.clone()), ("Range", "npt=0.000-".into()), ("RTP-Info", info.join(","))],
                        "",
                    );
                    if !c.send(&r).await {
                        return;
                    }
                    break;
                }
            }
            "GET_PARAMETER" | "SET_PARAMETER" => response(200, "OK", &cseq, &[("Session", sid.clone())], ""),
            "TEARDOWN" => {
                let _ = c.send(&response(200, "OK", &cseq, &[], "")).await;
                return;
            }
            _ => response(501, "Not Implemented", &cseq, &[], ""),
        };
        if !c.send(&r).await {
            return;
        }
    }

    // ---- streaming phase
    let Some(login) = login else { return };
    let _ = app.db.touch_ha_login(login.id, &ip);
    let h = app.hub.register("Home Assistant".into(), None, login.label.clone(), ha::PLATFORM.into(), ip.clone());
    app.ha.active.lock().unwrap().insert(h.id, login.id);
    info!("Home Assistant camera stream started: login '{}' from {ip}", login.username);
    let started = Instant::now();
    let (gop, mut rx) = app.hub.subscribe();
    let mut skip_to_key = true;
    let mut calm_since: Option<Instant> = None;
    let mut sr = tokio::time::interval(Duration::from_secs(5));
    let mut reason = "disconnected";
    let mut out = Vec::with_capacity(64 * 1024);
    let mut last_heard = Instant::now();

    let mut pending: std::collections::VecDeque<Arc<crate::hub::Media>> = gop.into();
    'run: loop {
        let m = if let Some(m) = pending.pop_front() {
            m
        } else {
            tokio::select! {
                r = rx.recv() => match r {
                    Ok(m) => {
                        if rx.len() > SKIP_MSGS {
                            skip_to_key = true;
                            h.lagging.store(true, Ordering::Relaxed);
                            calm_since = None;
                        } else if rx.len() < 10 && calm_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(2) {
                            h.lagging.store(false, Ordering::Relaxed);
                        }
                        m
                    }
                    Err(RecvError::Lagged(n)) => {
                        h.skipped.fetch_add(n, Ordering::Relaxed);
                        h.lagging.store(true, Ordering::Relaxed);
                        calm_since = None;
                        skip_to_key = true;
                        continue;
                    }
                    Err(RecvError::Closed) => break,
                },
                _ = rtcp_in(&video, &audio) => { last_heard = Instant::now(); continue; }
                i = c.next() => match i {
                    Some(Input::Data) => { last_heard = Instant::now(); continue; }
                    Some(Input::Request(req)) => {
                        last_heard = Instant::now();
                        let cseq = req.cseq().to_string();
                        let r = match req.method.as_str() {
                            "TEARDOWN" => { let _ = c.send(&response(200, "OK", &cseq, &[], "")).await; reason = "closed by client"; break 'run; }
                            "OPTIONS" | "GET_PARAMETER" | "SET_PARAMETER" => response(200, "OK", &cseq, &[("Session", sid.clone())], ""),
                            _ => response(455, "Method Not Valid in This State", &cseq, &[], ""),
                        };
                        if !c.send(&r).await { break }
                        continue;
                    }
                    None => break,
                },
                _ = sr.tick() => {
                    // UDP clients prove they are alive with RTCP or RTSP keep-alives.
                    let udp = [&video, &audio].into_iter().flatten().any(|t| t.udp.is_some());
                    if udp && last_heard.elapsed() > Duration::from_secs(90) { reason = "UDP client silent for 90 s"; break }
                    let now = app.hub.pts_us();
                    let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros()).unwrap_or(0);
                    let mut ok = true;
                    for t in [&video, &audio].into_iter().flatten() {
                        if t.packets > 0 {
                            out.clear();
                            t.sender_report(&mut out, now, wall);
                            ok &= deliver(&mut c, t, &out).await;
                        }
                    }
                    if !ok { reason = "send timeout"; break }
                    continue;
                }
                _ = h.kick.notified() => { reason = "access revoked or RTSP turned off"; break }
            }
        };
        let Ok((fh, payload)) = FrameHeader::decode(&m.msg) else { continue };
        out.clear();
        match m.kind {
            MediaKind::Video => {
                let Some(t) = video.as_mut() else { continue };
                // This viewer never says what it can decode. The level for everyone follows.
                if m.large.is_some() {
                    skip_to_key = true;
                    continue;
                }
                if skip_to_key {
                    if !m.keyframe {
                        h.skipped.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    skip_to_key = false;
                }
                let ts = t.rtp_ts(fh.pts_us);
                let nals: Vec<&[u8]> = split_nals(payload).into_iter().filter(|n| n[0] & 0x1f != 9).collect();
                for (i, nal) in nals.iter().enumerate() {
                    let pk = packetize_h264(nal, RTP_MTU);
                    let last_nal = i + 1 == nals.len();
                    let np = pk.len();
                    for (j, p) in pk.iter().enumerate() {
                        t.packet(&mut out, last_nal && j + 1 == np, ts, p);
                    }
                }
            }
            MediaKind::Audio => {
                let Some(t) = audio.as_mut() else { continue };
                if payload.is_empty() || payload.len() > 4000 {
                    continue;
                }
                let ts = t.rtp_ts(fh.pts_us);
                t.packet(&mut out, false, ts, payload);
            }
        }
        if out.is_empty() {
            continue;
        }
        let t = if m.kind == MediaKind::Video { video.as_ref() } else { audio.as_ref() };
        if let Some(t) = t
            && !deliver(&mut c, t, &out).await
        {
            reason = "send timeout";
            break;
        }
        h.bytes_sent.fetch_add(out.len() as u64, Ordering::Relaxed);
        app.hub.add_sent(out.len() as u64);
    }
    app.ha.active.lock().unwrap().remove(&h.id);
    app.hub.unregister(h.id);
    info!("Home Assistant camera stream ended: login '{}' from {ip} after {}s ({reason})", login.username, started.elapsed().as_secs());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_requests_incrementally() {
        let raw = b"DESCRIBE rtsp://tapkvm.local:8554/stream RTSP/1.0\r\nCSeq: 2\r\nAccept: application/sdp\r\n\r\n";
        assert!(parse_request(&raw[..20]).unwrap().is_none());
        let (r, n) = parse_request(raw).unwrap().unwrap();
        assert_eq!((r.method.as_str(), r.cseq(), n), ("DESCRIBE", "2", raw.len()));
        assert_eq!(r.header("accept"), Some("application/sdp"));
        let body = b"SET_PARAMETER rtsp://h/stream RTSP/1.0\r\nCSeq: 3\r\nContent-Length: 4\r\n\r\nab";
        assert!(parse_request(body).unwrap().is_none(), "waits for the body");
        assert!(parse_request(b"GET / HTTP/1.1\r\n\r\n").is_err());
        assert!(parse_request(&vec![b'A'; MAX_REQUEST + 1]).is_err());
    }

    #[test]
    fn uris_and_tracks() {
        assert_eq!(uri_path("rtsp://10.0.0.2:8554/stream/trackID=1?x=1"), "/stream/trackID=1");
        assert_eq!(track_of("rtsp://h:8554/stream/trackID=0"), Some(0));
        assert_eq!(track_of("rtsp://h:8554/stream/trackID=1/"), Some(1));
        assert_eq!(track_of("rtsp://h:8554/stream/trackID=7"), None);
        assert!(path_ok("rtsp://h:8554/stream/"));
        assert!(!path_ok("rtsp://h:8554/other"));
        assert_eq!(interleaved("RTP/AVP/TCP;unicast;interleaved=2-3"), Some((2, 3)));
        assert_eq!(interleaved("RTP/AVP/TCP;interleaved=4"), Some((4, 5)));
        assert_eq!(interleaved("RTP/AVP;unicast;client_port=5000-5001"), None);
    }

    #[test]
    fn transport_choice() {
        assert_eq!(choose_transport("RTP/AVP/TCP;unicast;interleaved=2-3", 0), Some(Transport::Tcp(2, 3)));
        assert_eq!(choose_transport("RTP/AVP/TCP;unicast", 2), Some(Transport::Tcp(2, 3)));
        assert_eq!(choose_transport("RTP/AVP;unicast;client_port=5000-5001", 0), Some(Transport::Udp(5000, 5001)));
        assert_eq!(choose_transport("RTP/AVP/UDP;unicast;client_port=6000", 0), Some(Transport::Udp(6000, 6001)));
        assert_eq!(choose_transport("RTP/AVP;multicast;port=5000-5001", 0), None);
        assert_eq!(
            choose_transport("RTP/AVP;multicast,RTP/AVP/TCP;interleaved=0-1", 0),
            Some(Transport::Tcp(0, 1)),
            "first supported wins"
        );
        assert_eq!(choose_transport("RTP/AVP;unicast;client_port=0-1", 0), None);
        assert_eq!(choose_transport("RAW/RAW/UDP;unicast", 0), None);
        // A destination= is ignored: packets always go to the RTSP peer.
        assert_eq!(choose_transport("RTP/AVP;unicast;destination=8.8.8.8;client_port=7000-7001", 0), Some(Transport::Udp(7000, 7001)));
    }

    #[test]
    fn nonces_expire_and_cannot_be_forged() {
        let k: [u8; 32] = rand::random();
        let other_key: [u8; 32] = rand::random();
        let t0 = 1_000_000 + i64::from(rand::random::<u16>());
        let n = make_nonce(&k, t0, "10.0.0.5");
        assert_eq!(check_nonce(&k, &n, t0 + 100, "10.0.0.5"), NonceCheck::Valid);
        assert_eq!(check_nonce(&k, &n, t0 + 100, "10.0.0.6"), NonceCheck::Invalid, "replayed from another address");
        assert_eq!(check_nonce(&k, &n, t0 + NONCE_TTL_S + 1, "10.0.0.5"), NonceCheck::Stale);
        assert_eq!(check_nonce(&other_key, &n, t0 + 100, "10.0.0.5"), NonceCheck::Invalid, "other server key");
        let forged_at = t0 + i64::from(rand::random::<u16>()) + 1;
        let forged = format!("{forged_at:x}{}", &n[n.len() - 24..]);
        assert_eq!(check_nonce(&k, &forged, forged_at, "10.0.0.5"), NonceCheck::Invalid, "timestamp not covered by the MAC");
        assert_eq!(check_nonce(&k, &hex::encode(rand::random::<[u8; 4]>()), 0, "10.0.0.5"), NonceCheck::Invalid);
        // Malformed nonces from the network: refused, never a panic (split_at
        // on a character boundary, an overlong or signed time, extreme clocks).
        let mac = &n[n.len() - 24..];
        for bad in [
            format!("é{mac}"),
            format!("{}{}", "f".repeat(40), mac),
            format!("-8000000000000000{mac}"),
            format!("+{mac}"),
            "x".repeat(24),
            format!("{}é", &n[..n.len() - 2]),
        ] {
            assert_eq!(check_nonce(&k, &bad, 1_000_100, "10.0.0.5"), NonceCheck::Invalid, "{bad:?}");
        }
        assert_eq!(check_nonce(&k, &n, i64::MIN, "10.0.0.5"), NonceCheck::Stale, "a clock far behind");
        assert_eq!(check_nonce(&k, &n, i64::MAX, "10.0.0.5"), NonceCheck::Stale, "a clock far ahead");
    }

    #[test]
    fn digest_with_and_without_qop() {
        let secret = hex::encode(rand::random::<[u8; 8]>());
        let ha1 = ha::ha1("homeassistant", &secret);
        let nonce = "abc";
        let uri = "rtsp://h:8554/stream";
        let ha2 = ha::md5_hex(&format!("DESCRIBE:{uri}"));
        let plain = ha::md5_hex(&format!("{ha1}:{nonce}:{ha2}"));
        let hdr = format!(r#"Digest username="homeassistant", realm="TapKVM", nonce="{nonce}", uri="{uri}", response="{plain}""#);
        let p = parse_digest(&hdr).unwrap();
        assert_eq!(p["username"], "homeassistant");
        assert!(verify_digest(&p, "DESCRIBE", &ha1));
        assert!(!verify_digest(&p, "PLAY", &ha1), "method is part of the hash");
        assert!(!verify_digest(&p, "DESCRIBE", &ha::ha1("homeassistant", &format!("wrong-{secret}"))));
        let q = ha::md5_hex(&format!("{ha1}:{nonce}:00000001:xyz:auth:{ha2}"));
        let hdr = format!(
            r#"Digest username="homeassistant",realm="TapKVM",nonce="{nonce}",uri="{uri}",qop=auth,nc=00000001,cnonce="xyz",response="{q}",algorithm=MD5"#
        );
        assert!(verify_digest(&parse_digest(&hdr).unwrap(), "DESCRIBE", &ha1));
        assert!(parse_digest("Basic dXNlcjpwYXNz").is_none(), "no Basic auth");
    }

    fn au() -> Vec<u8> {
        let mut v = vec![0, 0, 0, 1, 9, 0x10]; // AUD
        v.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0xac]); // SPS
        v.extend_from_slice(&[0, 0, 1, 0x68, 0xee, 0x3c, 0x80]); // PPS (3-byte start code)
        v.extend_from_slice(&[0, 0, 0, 1, 0x65]);
        v.extend(std::iter::repeat_n(0xab, 3000)); // IDR slice
        v
    }

    #[test]
    fn splits_annex_b_and_finds_parameter_sets() {
        let a = au();
        let n = split_nals(&a);
        assert_eq!(n.len(), 4);
        assert_eq!(n[0], &[9, 0x10]);
        assert_eq!(n[1], &[0x67, 0x64, 0x00, 0x28, 0xac], "trailing zero of the 4-byte start code removed");
        assert_eq!(n[3].len(), 3001);
        let (sps, pps) = param_sets(&a);
        assert_eq!(sps.unwrap()[0], 0x67);
        assert_eq!(pps.unwrap(), vec![0x68, 0xee, 0x3c, 0x80]);
        let s = sdp(Some(&[0x67, 0x64, 0x00, 0x28, 0xac]), Some(&[0x68, 0xee]), Some(2), 42);
        assert!(s.contains("profile-level-id=640028"));
        assert!(s.contains("sprop-parameter-sets=Z2QAKKw=,aO4="));
        assert!(s.contains("a=rtpmap:97 opus/48000/2") && s.contains("sprop-stereo=1"));
        assert!(!sdp(None, None, None, 1).contains("m=audio"));
    }

    /// This session never gets a picture above 1080p30, so the SDP does not describe one.
    #[tokio::test]
    async fn the_sdp_never_describes_a_picture_that_is_not_sent() {
        let (app, _rx) = crate::tests::test_app();
        let show = |height, level: u8| {
            let codec = "avc1".to_string();
            let (width, fps, bitrate_kbps) = (height * 16 / 9, 30, 6000);
            app.hub.set_video_config(Some(tapkvm_proto::VideoConfig { codec, width, height, fps, bitrate_kbps, level: 0 }));
            let mut a = au();
            assert_eq!(a[13], 0x28);
            a[13] = level;
            app.hub.publish_video(&a, true, true, 1, false);
        };
        let describe =
            async || tokio::time::timeout(Duration::from_secs(2), describe_sdp(&app, 1)).await.expect("no wait: there is a picture");
        show(2160, 0x33);
        let s = describe().await;
        assert!(!s.contains("sprop-parameter-sets") && !s.contains("640033"), "{s}");
        assert!(s.contains("m=video 0 RTP/AVP 96") && s.contains("profile-level-id=640028"), "{s}");
        show(1080, 0x28);
        let s = describe().await;
        assert!(s.contains("profile-level-id=640028;sprop-parameter-sets=Z2QAKKw=,"), "{s}");
    }

    #[test]
    fn fu_a_fragmentation_reassembles() {
        let nal: Vec<u8> = std::iter::once(0x65).chain((0..5000u32).map(|i| i as u8)).collect();
        let pk = packetize_h264(&nal, 1400);
        assert_eq!(pk.len(), 4);
        assert_eq!(pk[0][0], 0x60 | 28, "NRI kept, type FU-A");
        assert_eq!(pk[0][1], 0x80 | 5, "start bit + IDR type");
        assert_eq!(pk[3][1], 0x40 | 5, "end bit");
        assert!(pk.iter().all(|p| p.len() <= 1400));
        let mut back = vec![0x65];
        for p in &pk {
            back.extend_from_slice(&p[2..]);
        }
        assert_eq!(back, nal);
        assert_eq!(packetize_h264(&[0x41, 1, 2], 1400), vec![vec![0x41, 1, 2]]);
    }

    #[test]
    fn rtp_and_rtcp_framing() {
        let mut t = Track::new(2, PT_H264, 90_000);
        t.ts_base = 1000;
        t.seq = 65535;
        assert_eq!(t.rtp_ts(1_000_000), 91_000);
        let mut out = vec![];
        t.packet(&mut out, true, 5, &[1, 2, 3]);
        assert_eq!(&out[..4], &[b'$', 2, 0, 15]);
        assert_eq!(out[4], 0x80);
        assert_eq!(out[5], 0x80 | PT_H264, "marker bit");
        assert_eq!(&out[6..8], &[0xff, 0xff]);
        assert_eq!(t.seq, 0, "sequence wraps");
        out.clear();
        t.sender_report(&mut out, 0, 1_700_000_000_000_000);
        assert_eq!(out.len(), 32);
        assert_eq!(&out[..4], &[b'$', 3, 0, 28], "RTCP on channel + 1");
        assert_eq!(out[5], 200);
        assert_eq!(u32::from_be_bytes(out[24..28].try_into().unwrap()), 1, "packet count");
    }
}
