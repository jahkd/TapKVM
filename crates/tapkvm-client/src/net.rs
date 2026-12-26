//! Network side of the client: REST sign-in/pairing and the stream WebSocket
//! (protocol: docs/PROTOCOL.md). Everything goes over pinned TLS (`tls.rs`).
//!
//! [`run_display`] keeps a connection alive: it reconnects with backoff
//! (1, 2, 4 … 10 s) after network errors or server restarts, and stops only on
//! an authentication error (revoked device, deleted user) or when asked to.

use crate::config::ServerEntry;
use crate::tls;
use futures_util::{SinkExt, StreamExt};
use std::time::{Duration, Instant};
use tapkvm_proto::api::{DeviceInfo, LoginRequest, LoginResponse, PairRequest, Platform};
use tapkvm_proto::{Control, FrameHeader, MediaKind};
use tapkvm_reach::first_contact::{self, Checked};
pub use tapkvm_reach::route::Way;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

/// Why a connection ended, short enough to read: the TLS library explains a plain close with
/// a long text and a link to its manual.
pub fn plain_reason(r: &str) -> &str {
    if r.contains("without sending TLS close_notify") { "the box closed the connection" } else { r.strip_prefix("IO error: ").unwrap_or(r) }
}

/// Server info from `/api/info` plus the certificate it presented.
#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub fingerprint: String,
    /// The box's tunnel hostname, when remote access is on (D159).
    pub tunnel: Option<String>,
}

fn http_client(fp: Option<&str>) -> anyhow::Result<(reqwest::Client, std::sync::Arc<std::sync::Mutex<Option<String>>>)> {
    build_client(fp, Duration::from_secs(20), None)
}

fn build_client(
    fp: Option<&str>,
    timeout: Duration,
    at: Option<&Checked>,
) -> anyhow::Result<(reqwest::Client, std::sync::Arc<std::sync::Mutex<Option<String>>>)> {
    let (cfg, seen) = tls::client_config(fp);
    let mut b =
        reqwest::Client::builder().tls_backend_preconfigured((*cfg).clone()).timeout(timeout).connect_timeout(Duration::from_secs(8));
    if let Some(at) = at {
        // To the checked addresses only: no second lookup, no proxy that makes
        // its own, and no redirect to another place.
        b = b.resolve_to_addrs(at.host(), at.addrs()).no_proxy().redirect(reqwest::redirect::Policy::none());
    }
    Ok((b.build()?, seen))
}

/// HTTPS client pinned to `fp` with a custom total timeout (large downloads).
pub fn http_client_timeout(fp: Option<&str>, timeout: Duration) -> anyhow::Result<reqwest::Client> {
    Ok(build_client(fp, timeout, None)?.0)
}

pub async fn api_error(r: reqwest::Response) -> anyhow::Error {
    let status = r.status();
    let body: serde_json::Value = r.json().await.unwrap_or_default();
    let msg = body["error"].as_str().unwrap_or(status.canonical_reason().unwrap_or("error")).to_string();
    match body["code"].as_str() {
        Some(code) => anyhow::anyhow!("{msg} [{code}]"),
        None => anyhow::anyhow!("{msg}"),
    }
}

/// Fetch `/api/info`. With `fp = None`, any certificate is accepted this once:
/// only for a box saved with its certificate, which the caller compares. The
/// first contact with any other box is [`first_info`].
pub async fn info(address: &str, fp: Option<&str>) -> anyhow::Result<ServerInfo> {
    ask_info(http_client(fp)?, &crate::config::normalize_address(address)).await
}

/// The first contact with a box at a typed address (trust on first use): only at
/// a private address, and the connection goes to the address that was checked.
/// The error is a [`tapkvm_reach::first_contact::Refused`] when nothing was sent.
#[allow(dead_code)] // the window only; not the test client
pub async fn first_info(address: &str) -> anyhow::Result<ServerInfo> {
    first_info_at(&first_contact::check(&crate::config::normalize_address(address)).await?).await
}

#[allow(dead_code)] // as `first_info`
async fn first_info_at(at: &Checked) -> anyhow::Result<ServerInfo> {
    ask_info(build_client(None, Duration::from_secs(20), Some(at))?, &at.host_port()).await
}

async fn ask_info(
    (c, seen): (reqwest::Client, std::sync::Arc<std::sync::Mutex<Option<String>>>),
    host_port: &str,
) -> anyhow::Result<ServerInfo> {
    let r = c.get(format!("https://{host_port}/api/info")).send().await?;
    if !r.status().is_success() {
        return Err(api_error(r).await);
    }
    let v: serde_json::Value = r.json().await?;
    let seen_fp = seen.lock().unwrap().clone().unwrap_or_default();
    Ok(ServerInfo {
        name: v["name"].as_str().unwrap_or("tapkvm").into(),
        // Servers since 0.1.0 no longer publish it before sign-in (empty then).
        version: v["version"].as_str().unwrap_or("").into(),
        fingerprint: seen_fp,
        tunnel: v["tunnel"].as_str().filter(|t| tapkvm_reach::tunnel_url(t).is_some()).map(str::to_string),
    })
}

/// Where to reach `server` now (D159): its own address, or the local end of its
/// tunnel when it has one and does not answer on its own address within 2 s. A box
/// without a pinned certificate is never reached through a tunnel. A tunnel that
/// presents another certificate is returned too, for the warning (D41).
pub async fn reach(server: &ServerEntry) -> (String, Way) {
    let hp = server.host_port();
    let (cfg, _) = tls::client_config(Some(&server.fingerprint));
    let tunnel = server.tunnel.as_deref().filter(|_| !tls::normalize_fp(&server.fingerprint).is_empty());
    tapkvm_reach::route::register(&hp, tunnel, cfg);
    tapkvm_reach::route::identify(&hp, &server.fingerprint, &[server.also.as_slice(), &server.was].concat());
    let (addr, way) = tapkvm_reach::route::address(&hp).await;
    // The tunnel leads to the box's address but another certificate: connect
    // there, so the pin refuses it and the warning of D41 shows what it
    // presented (1.2.0 audit; before, the private address was tried for ever).
    if way == Way::Private
        && let Some(at) = tapkvm_reach::route::tunnel_mismatch(&hp)
    {
        return (at, Way::Tunnel);
    }
    (addr, way)
}

/// The error a session ends with when its box answers on its own address again.
const MOVED_BACK: &str = "the box answers on its own network again";

pub fn device_info(name: &str) -> DeviceInfo {
    DeviceInfo { name: name.chars().take(64).collect(), platform: Platform::current() }
}

pub async fn login(
    address: &str,
    fp: &str,
    username: &str,
    password: &str,
    totp: Option<String>,
    device: DeviceInfo,
) -> anyhow::Result<LoginResponse> {
    let (c, _) = http_client(Some(fp))?;
    let body = LoginRequest { username: username.into(), password: password.into(), totp, device: Some(device), client_time_ms: None };
    let r = c.post(format!("https://{}/api/login", crate::config::normalize_address(address))).json(&body).send().await?;
    if !r.status().is_success() {
        return Err(api_error(r).await);
    }
    Ok(r.json().await?)
}

pub async fn pair(address: &str, fp: &str, code: &str, device: DeviceInfo) -> anyhow::Result<LoginResponse> {
    let (c, _) = http_client(Some(fp))?;
    let body = PairRequest { code: code.into(), device };
    let r = c.post(format!("https://{}/api/pair", crate::config::normalize_address(address))).json(&body).send().await?;
    if !r.status().is_success() {
        return Err(api_error(r).await);
    }
    Ok(r.json().await?)
}

/// End a sign-in on the box: its token is not valid any more.
#[allow(dead_code)] // the window only; not the test client
pub async fn sign_out(server: &ServerEntry) -> anyhow::Result<()> {
    let (at, _) = reach(server).await;
    let (c, _) = http_client(Some(&server.fingerprint))?;
    let r = c.post(format!("https://{at}/api/logout")).bearer_auth(&server.token).send().await?;
    if r.status().is_success() { Ok(()) } else { Err(api_error(r).await) }
}

/// Pair with a box from its pairing link (D176), as the Android app does: the
/// own address of the box first, its tunnel when that does not answer, with the
/// certificate of the link pinned both ways. The code goes only to that
/// certificate: Cloudflare carries ciphertext and cannot read or take it. The
/// box is saved with its tunnel: the one `/api/info` reports, else the link's.
#[allow(dead_code)] // the window only; not the test client
pub async fn pair_link(host: &str, fp: &str, tunnel: Option<&str>, code: &str, device: DeviceInfo) -> anyhow::Result<ServerEntry> {
    let fp = tls::normalize_fp(fp);
    anyhow::ensure!(fp.len() == 64, "The pairing link has no valid certificate fingerprint.");
    let way = ServerEntry { address: host.to_string(), fingerprint: fp.clone(), tunnel: tunnel.map(str::to_string), ..Default::default() };
    let (at, _) = reach(&way).await;
    let (c, seen) = http_client(Some(&fp))?;
    let refused = |e: reqwest::Error| match seen.lock().unwrap().clone() {
        Some(other) if other != fp => anyhow::anyhow!(
            "The certificate of the box is not the one in the pairing link ({}): the code was not sent.",
            tls::pretty(&other)
        ),
        _ => anyhow::anyhow!("Could not reach {host}: {e}"),
    };
    let r = c.get(format!("https://{at}/api/info")).send().await.map_err(refused)?;
    let v: serde_json::Value = if r.status().is_success() { r.json().await.unwrap_or_default() } else { Default::default() };
    let body = PairRequest { code: code.into(), device };
    let r = c.post(format!("https://{at}/api/pair")).json(&body).send().await.map_err(refused)?;
    if !r.status().is_success() {
        return Err(api_error(r).await);
    }
    let l: LoginResponse = r.json().await?;
    let reported = v["tunnel"].as_str().filter(|t| tapkvm_reach::tunnel_url(t).is_some()).map(str::to_string);
    Ok(ServerEntry {
        name: v["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(host).to_string(),
        address: host.to_string(),
        fingerprint: fp,
        username: l.user,
        token: l.token,
        device_id: l.device_id,
        profile: Default::default(),
        tunnel: reported.or_else(|| tunnel.map(str::to_string)),
        ..Default::default()
    })
}

/// What the stream task reports to the UI / player.
/// (The GUI uses `pts_us`/`generation` for A/V sync, `avsync.rs`; the headless
/// players rely on arrival order / GStreamer.)
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum StreamEvent {
    Connecting {
        attempt: u32,
    },
    Connected {
        server_name: String,
        user: String,
        /// The server's version, from its greeting.
        version: String,
        /// The account's role on the server.
        role: String,
        /// `false` while this is the unencrypted local-network video link
        /// (D62): picture and sound only, no keyboard, mouse or power.
        encrypted: bool,
        /// Through the box's tunnel, encrypted end to end (D159).
        tunnel: bool,
    },
    /// The box's tunnel hostname as it now says (D159): kept with the saved box.
    Tunnel(Option<String>),
    Control(Control),
    Video {
        keyframe: bool,
        discontinuity: bool,
        generation: u16,
        pts_us: u64,
        data: Vec<u8>,
    },
    Audio {
        generation: u16,
        pts_us: u64,
        data: Vec<u8>,
    },
    /// The private addresses the box has now (D192).
    Addresses(Vec<String>),
    /// The server presented a different certificate than the pinned one. The
    /// stream stops; the app asks the user to accept or reject it (D41).
    CertificateChanged {
        pinned: String,
        presented: String,
        /// It came through the box's tunnel, not from its private address.
        tunnel: bool,
    },
    /// Connection lost; will retry after `retry_in`.
    Disconnected {
        reason: String,
        retry_in: Duration,
    },
    /// Unrecoverable (auth failure / kicked / certificate changed): stopped.
    Fatal(String),
}

/// [`run_display`] for the test client, which is no display. The parameters stay as they are:
/// `scripts/test-compat.sh` compiles that client with the code of the last release too.
#[cfg(feature = "test-tools")]
pub async fn run_stream(
    server: ServerEntry,
    tx: mpsc::UnboundedSender<StreamEvent>,
    outgoing: mpsc::UnboundedReceiver<Control>,
    stop: watch::Receiver<bool>,
) {
    run_display(server, watch::channel(false).1, tx, outgoing, stop).await
}

/// Maintain a stream connection until `stop` becomes true or a fatal error.
/// `display`: a full-screen display (see [`stream_url`]). A change connects again, because
/// only the address says it.
pub async fn run_display(
    server: ServerEntry,
    mut display: watch::Receiver<bool>,
    tx: mpsc::UnboundedSender<StreamEvent>,
    mut outgoing: mpsc::UnboundedReceiver<Control>,
    mut stop: watch::Receiver<bool>,
) {
    let mut attempt = 0u32;
    let mut server = server;
    let mut learned = false;
    // The unencrypted link said no (sign-in refused, kicked): believed only over TLS.
    let mut no_plain = false;
    loop {
        if *stop.borrow() {
            return;
        }
        attempt += 1;
        let _ = tx.send(StreamEvent::Connecting { attempt });
        let started = Instant::now();
        let presented = std::sync::Arc::new(std::sync::Mutex::new(None));
        let reason = match session(&mut server, &mut display, &mut learned, &mut no_plain, &tx, &mut outgoing, &mut stop, &presented).await
        {
            Ok(None) => return, // stopped
            Ok(Some(fatal)) => {
                let _ = tx.send(StreamEvent::Fatal(fatal));
                return;
            }
            Err(e) if [MOVED_BACK, PLAIN_REFUSED, DISPLAY_CHANGED].contains(&e.to_string().as_str()) => {
                // Straight back on the box's own address, over TLS or with the other address, no wait.
                attempt = 0;
                continue;
            }
            Err(e) => {
                // Look again next time: the private network, else the tunnel.
                tapkvm_reach::route::forget(&server.host_port());
                format!("{e:#}")
            }
        };
        if reason.contains("certificate changed") {
            match presented.lock().unwrap().clone() {
                Some((presented, tunnel)) => {
                    let pinned = tls::normalize_fp(&server.fingerprint);
                    let _ = tx.send(StreamEvent::CertificateChanged { pinned, presented, tunnel });
                }
                None => {
                    let _ = tx.send(StreamEvent::Fatal(reason));
                }
            }
            return;
        }
        // A connection that lasted a while resets the backoff.
        if started.elapsed() > Duration::from_secs(30) {
            attempt = 1;
        }
        // The profile can ask not to keep trying.
        if !server.profile.reconnect {
            let _ = tx.send(StreamEvent::Fatal(format!("connection lost ({})", plain_reason(&reason))));
            return;
        }
        let retry_in = Duration::from_secs((1u64 << attempt.min(4).saturating_sub(1)).min(10));
        let _ = tx.send(StreamEvent::Disconnected { reason, retry_in });
        tokio::select! {
            _ = tokio::time::sleep(retry_in) => {}
            _ = stop.changed() => return,
        }
    }
}

/// The host part of `host:port` (brackets kept for IPv6).
pub fn host_of(host_port: &str) -> &str {
    match host_port.rfind(':') {
        Some(i) if !host_port[i..].contains(']') => &host_port[..i],
        _ => host_port,
    }
}

/// May the unencrypted video go to this address? Its certificate answered there, but a relay on
/// the network can pass that on, and then sees the video. So: only where the person saved the
/// box, or where the box itself says it is, over TLS (D192).
fn said_by_the_box(server: &ServerEntry, at: &str) -> bool {
    server.also.iter().any(|a| a == at) || (server.was.is_empty() && server.host_port() == at)
}

/// The address of the stream. `display`: this client only shows the box on a screen, full
/// screen. A restart of the box after updates (D197) does not wait for it, as it does for a
/// person who watches. Boxes before 1.4.0 ignore this.
fn stream_url(scheme: &str, at: &str, display: bool) -> String {
    format!("{scheme}://{at}/api/stream{}", if display { "?display=1" } else { "" })
}

/// If the server offers unencrypted video on the local network (D62), a
/// single-use token and the ws:// URL for it. Asked over HTTPS with the device
/// token, which itself never travels unencrypted. Any failure = use TLS.
async fn plain_offer(server: &ServerEntry, at: &str, display: bool) -> Option<(String, String)> {
    let (c, _) = http_client(Some(&server.fingerprint)).ok()?;
    let r = c.post(format!("https://{at}/api/stream/plain-token")).bearer_auth(&server.token).send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    let v: serde_json::Value = r.json().await.ok()?;
    let token = v["token"].as_str()?.to_string();
    let port = v["port"].as_u64()?;
    Some((stream_url("ws", &format!("{}:{port}", host_of(at)), display), token))
}

/// The error a session ends with when the unencrypted link refuses or kicks:
/// anyone on the network can say that there, so the next try is over TLS.
const PLAIN_REFUSED: &str = "the unencrypted link refused the connection: trying the encrypted one";

/// The person left full screen on a display, or went back to it.
const DISPLAY_CHANGED: &str = "full screen changed: connecting again to say so";

/// One connection. `Ok(None)` = stopped by us, `Ok(Some(msg))` = fatal, `Err` = retry.
#[allow(clippy::too_many_arguments)]
async fn session(
    server: &mut ServerEntry,
    shows_only: &mut watch::Receiver<bool>,
    learned: &mut bool,
    no_plain: &mut bool,
    tx: &mpsc::UnboundedSender<StreamEvent>,
    outgoing: &mut mpsc::UnboundedReceiver<Control>,
    stop: &mut watch::Receiver<bool>,
    presented: &std::sync::Arc<std::sync::Mutex<Option<(String, bool)>>>,
) -> anyhow::Result<Option<String>> {
    let display = *shows_only.borrow_and_update();
    let (cfg, seen) = tls::client_config(Some(&server.fingerprint));
    let seen2 = seen.clone();
    let presented2 = presented.clone();
    let through = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let through2 = through.clone();
    let _keep = scopeguard_copy(move || {
        let tunnel = through2.load(std::sync::atomic::Ordering::Relaxed);
        *presented2.lock().unwrap() = seen2.lock().unwrap().clone().map(|fp| (fp, tunnel));
    });
    let ws_cfg = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(16 << 20));
    let mut auth_token = server.token.clone();
    // Everything until the connection is up. Dropped at once when the person leaves, also in the
    // middle of a try to reach a box that does not answer.
    let dial = async {
        let (addr, way) = reach(server).await;
        let tunnel = way == Way::Tunnel;
        through.store(tunnel, std::sync::atomic::Ordering::Relaxed);
        // Once per run, on the box's own network: does it have a tunnel now? (D159)
        if !*learned && !tunnel && !tls::normalize_fp(&server.fingerprint).is_empty() {
            *learned = true;
            if let Ok(Ok(i)) = tokio::time::timeout(Duration::from_secs(5), info(&addr, Some(&server.fingerprint))).await
                && i.tunnel != server.tunnel
            {
                server.tunnel = i.tunnel.clone();
                let _ = tx.send(StreamEvent::Tunnel(i.tunnel));
            }
        }
        // Unencrypted LAN video if the admin turned it on (D62), else TLS (and TLS
        // whenever the plain connection can't be made).
        let mut ws = None;
        // True while this connection is the unencrypted one: it carries video
        // only. Keys, pasted text and power commands never leave over it, and
        // what it says about remote control is not believed.
        let mut plain = false;
        // The profile can insist on TLS whatever the box offers.
        // Never through the tunnel: that is the internet.
        if server.profile.allow_unencrypted_video
            && !tunnel
            && !*no_plain
            && said_by_the_box(server, &addr)
            && let Some((url, tok)) = plain_offer(server, &addr, display).await
        {
            let fut = tokio_tungstenite::connect_async_with_config(url, Some(ws_cfg), true);
            if let Ok(Ok((w, _))) = tokio::time::timeout(Duration::from_secs(5), fut).await {
                auth_token = tok;
                ws = Some(w);
                plain = true;
            }
        }
        let ws = match ws {
            Some(w) => w,
            None => {
                let url = stream_url("wss", &addr, display);
                let fut = tokio_tungstenite::connect_async_tls_with_config(
                    url,
                    Some(ws_cfg),
                    true,
                    Some(tokio_tungstenite::Connector::Rustls(cfg)),
                );
                tokio::time::timeout(Duration::from_secs(10), fut).await.map_err(|_| anyhow::anyhow!("connect timed out"))??.0
            }
        };
        anyhow::Ok((ws, tunnel, plain))
    };
    let (ws, tunnel, plain) = tokio::select! {
        r = dial => r?,
        _ = stop.wait_for(|s| *s) => return Ok(None),
    };
    let (mut sink, mut stream) = ws.split();
    let mut authed = false;
    let mut server_version = String::new();
    let mut last_rx = Instant::now();
    let mut watchdog = tokio::time::interval(Duration::from_secs(5));
    // On the tunnel: watch for the box's own address in the background (D159).
    let hp = server.host_port();
    let back = async { if tunnel { tapkvm_reach::route::wait_for_private(&hp).await } else { std::future::pending().await } };
    tokio::pin!(back);
    loop {
        tokio::select! {
            _ = &mut back => anyhow::bail!(MOVED_BACK),
            m = stream.next() => {
                let Some(m) = m else { anyhow::bail!("connection closed") };
                let m = m?;
                last_rx = Instant::now();
                match m {
                    Message::Text(t) => {
                        let Ok(mut c) = Control::from_json(&t) else { continue };
                        // The unencrypted link is not believed about remote control or power.
                        if plain && matches!(c, Control::Addresses { .. } | Control::KvmState { .. } | Control::KvmTyped { .. } | Control::PowerResult { .. } | Control::TuneOptions { .. } | Control::TuneResult { .. }) {
                            continue;
                        }
                        // The countdown shows there too, but Postpone never goes unencrypted.
                        if plain && let Control::RestartNotice { can_postpone, .. } = &mut c {
                            *can_postpone = false;
                        }
                        match &c {
                            Control::Hello { server_version: v, .. } => {
                                server_version = v.clone();
                                send_text(&mut sink, &Control::Auth { token: auth_token.clone() }, last_rx + SILENT).await?;
                            }
                            Control::AuthOk { user, role, .. } => {
                                authed = true;
                                // Clicks and keys from while the link was down
                                // are stale: never sent in a burst now.
                                while outgoing.try_recv().is_ok() {}
                                let _ = tx.send(StreamEvent::Connected {
                                    server_name: server.name.clone(),
                                    user: user.clone(),
                                    version: server_version.clone(),
                                    role: role.clone(),
                                    encrypted: !plain,
                                    tunnel,
                                });
                            }
                            // On the unencrypted link (D62) anyone on the network can
                            // send these: never fatal there (1.2.0 audit).
                            Control::AuthError { .. } | Control::Kicked { .. } if plain => {
                                *no_plain = true;
                                anyhow::bail!(PLAIN_REFUSED);
                            }
                            Control::AuthError { reason } => return Ok(Some(format!("sign-in rejected: {reason} (sign in again)"))),
                            Control::Kicked { reason } if reason.contains("full") => anyhow::bail!("{reason}"),
                            Control::Kicked { reason } => return Ok(Some(format!("disconnected by server: {reason}"))),
                            Control::Ping { t } => {
                                send_text(&mut sink, &Control::Pong { t: *t }, last_rx + SILENT).await?;
                                continue;
                            }
                            Control::Addresses { addresses } => {
                                // For the next try of this stream too, not only for the saved entry.
                                server.also = tapkvm_reach::route::private_addresses(addresses);
                                let _ = tx.send(StreamEvent::Addresses(server.also.clone()));
                                continue;
                            }
                            _ => {}
                        }
                        let _ = tx.send(StreamEvent::Control(c));
                    }
                    Message::Binary(b) => {
                        if !authed {
                            continue;
                        }
                        let Ok((h, payload)) = FrameHeader::decode(&b) else { continue };
                        let ev = match h.kind {
                            MediaKind::Video => StreamEvent::Video {
                                keyframe: h.is_keyframe(),
                                discontinuity: h.flags & tapkvm_proto::flags::DISCONTINUITY != 0,
                                generation: h.generation,
                                pts_us: h.pts_us,
                                data: payload.to_vec(),
                            },
                            MediaKind::Audio => StreamEvent::Audio { generation: h.generation, pts_us: h.pts_us, data: payload.to_vec() },
                        };
                        if tx.send(ev).is_err() {
                            return Ok(None);
                        }
                    }
                    Message::Close(_) => anyhow::bail!("server closed the connection"),
                    _ => {}
                }
            }
            // Nothing may be sent before the server has accepted our token.
            c = outgoing.recv(), if authed => {
                if let Some(c) = c {
                    if plain && control_only_over_tls(&c) {
                        continue;
                    }
                    send_text(&mut sink, &c, last_rx + SILENT).await?;
                }
            }
            _ = watchdog.tick() => {
                if last_rx.elapsed() > SILENT {
                    anyhow::bail!(NO_DATA);
                }
            }
            _ = stop.changed() => {
                let _ = tokio::time::timeout(Duration::from_secs(2), sink.send(Message::Close(None))).await;
                return Ok(None);
            }
            Ok(()) = shows_only.changed() => {
                let _ = tokio::time::timeout(Duration::from_secs(2), sink.send(Message::Close(None))).await;
                anyhow::bail!(DISPLAY_CHANGED);
            }
        }
    }
}

/// Runs `f` when dropped (copies the presented fingerprint out of the TLS
/// verifier whichever way `session` ends).
fn scopeguard_copy<F: FnOnce()>(f: F) -> impl Drop {
    struct G<F: FnOnce()>(Option<F>);
    impl<F: FnOnce()> Drop for G<F> {
        fn drop(&mut self) {
            if let Some(f) = self.0.take() {
                f();
            }
        }
    }
    G(Some(f))
}

/// No data for this long: the link is dead.
const SILENT: Duration = Duration::from_secs(20);
const NO_DATA: &str = "no data from server for 20 s";

/// Send one message to the box. On a dead link this waits for many minutes when the
/// buffers are full, and nothing else runs while it waits: `until` ends the wait.
async fn send_text<S>(sink: &mut S, c: &Control, until: Instant) -> anyhow::Result<()>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let sent = tokio::time::timeout_at(until.into(), sink.send(Message::Text(c.to_json().into()))).await;
    Ok(sent.map_err(|_| anyhow::anyhow!(NO_DATA))??)
}

#[cfg(test)]
mod plain_tests {
    #[test]
    fn host_of_strips_the_port() {
        assert_eq!(super::host_of("10.0.0.5:443"), "10.0.0.5");
        assert_eq!(super::host_of("tapkvm.local:8443"), "tapkvm.local");
        assert_eq!(super::host_of("[fe80::1]:443"), "[fe80::1]");
        assert_eq!(super::host_of("[fe80::1]"), "[fe80::1]");
    }
}

/// Messages that control the HDMI source (keys, mouse, pasted text, macros,
/// power) or the box (postpone its restart). They are only ever sent inside TLS: on the unencrypted video link
/// (D62) anyone on the network path could read them, or pose as the server.
fn control_only_over_tls(c: &Control) -> bool {
    matches!(
        c,
        Control::KvmTake
            | Control::KvmRelease
            | Control::KvmPointer { .. }
            | Control::KvmKey { .. }
            | Control::KvmKeysUp
            | Control::KvmRehome
            | Control::KvmMove { .. }
            | Control::KvmText { .. }
            | Control::KvmMacro { .. }
            | Control::Power { .. }
            | Control::PostponeRestart
    )
}

#[cfg(test)]
mod plain_link_tests {
    use super::*;

    #[test]
    fn nothing_that_controls_the_source_is_sent_unencrypted() {
        for c in [Control::KvmTake, Control::KvmKeysUp, Control::KvmText { text: "secret".into() }, Control::PostponeRestart] {
            assert!(control_only_over_tls(&c), "{}", c.to_json());
        }
        assert!(!control_only_over_tls(&Control::RequestKeyframe), "video housekeeping still works");
    }
}

/// Against a stand-in box (`tests/fake_server.rs`): sign-in calls and whole
/// stream sessions, over real TLS with a pinned certificate.
#[cfg(test)]
pub(crate) mod server_tests {
    use super::*;
    use crate::fake_server::{self as fake, Cert, Reply, Server};
    use std::sync::{Arc, Mutex};
    use tapkvm_proto::{AudioState, InputState, MediaKind};

    fn entry(s: &Server) -> ServerEntry {
        let mut e = ServerEntry {
            name: "box".into(),
            address: s.addr.clone(),
            fingerprint: s.fingerprint.clone(),
            username: "viewer".into(),
            token: "tok".into(),
            ..Default::default()
        };
        e.profile.allow_unencrypted_video = false;
        e
    }

    fn status() -> Control {
        Control::Status { input: InputState::Locked, audio: AudioState::Active, viewers: 1, level: 0, auto_quality: true, hint: None }
    }

    pub(crate) struct Run {
        pub(crate) ev: mpsc::UnboundedReceiver<StreamEvent>,
        out: mpsc::UnboundedSender<Control>,
        stop: watch::Sender<bool>,
        task: tokio::task::JoinHandle<()>,
    }

    pub(crate) fn run(e: ServerEntry) -> Run {
        run_as(e, false)
    }

    fn run_as(e: ServerEntry, display: bool) -> Run {
        let (tx, ev) = mpsc::unbounded_channel();
        let (out, out_rx) = mpsc::unbounded_channel();
        let (stop, stop_rx) = watch::channel(false);
        let task = tokio::spawn(run_display(e, watch::channel(display).1, tx, out_rx, stop_rx));
        Run { ev, out, stop, task }
    }

    impl Run {
        /// The next event that `want` accepts (others are skipped).
        pub(crate) async fn until(&mut self, what: &str, want: impl Fn(&StreamEvent) -> bool) -> StreamEvent {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
            loop {
                let ev = tokio::time::timeout_at(deadline, self.ev.recv())
                    .await
                    .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
                    .unwrap_or_else(|| panic!("stream ended before {what}"));
                if want(&ev) {
                    return ev;
                }
            }
        }
        async fn finished(self) {
            tokio::time::timeout(Duration::from_secs(10), self.task).await.expect("run_display ends").unwrap();
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn info_is_the_trust_on_first_use_probe_and_a_pin_is_enforced() {
        let s = Server::start(|r| {
            if r.is("GET", "/api/info") {
                Reply::json(200, serde_json::json!({"name": "Rack DVR", "version": "1.0.14"}))
            } else {
                Reply::json(404, serde_json::json!({}))
            }
        });
        let i = info(&s.addr, None).await.unwrap();
        assert_eq!((i.name.as_str(), i.version.as_str()), ("Rack DVR", "1.0.14"));
        assert_eq!(i.fingerprint, s.fingerprint, "the certificate it presented, for the user to compare");
        // Pinned to this certificate: accepted, also written with colons.
        assert!(info(&s.addr, Some(&tls::pretty(&s.fingerprint))).await.is_ok());
        // Pinned to another: refused, whatever the server says.
        let e = info(&s.addr, Some(&"ab".repeat(32))).await.unwrap_err();
        assert!(format!("{e:#}").contains("certificate changed"), "{e:#}");
        // An empty saved pin trusts nothing (security review C1).
        assert!(info(&s.addr, Some("")).await.is_err());
    }

    /// The first contact goes to private addresses only: a name with only public
    /// addresses is refused before a request is sent, and with both kinds, the public
    /// ones are never used. An allowed name is not resolved
    /// again: the connection goes to the address that was checked ("box.invalid" is
    /// in no DNS), and a redirect is not followed.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_first_contact_goes_only_to_the_checked_private_address() {
        use tapkvm_reach::first_contact::{Refused, check_with};
        let s = Server::start(|_| Reply::json(200, serde_json::json!({"name": "Rack DVR"})));
        let first =
            |ips: &'static [&'static str]| {
                let at = format!("box.invalid:{}", s.port);
                async move {
                    let at = check_with(&at, |_, p| async move {
                        Ok(ips.iter().map(|i| (i.parse::<std::net::IpAddr>().unwrap(), p).into()).collect())
                    });
                    first_info_at(&at.await?).await
                }
            };
        let e = first(&["203.0.113.5", "2001:db8::20"]).await.map(|i| i.name).unwrap_err();
        assert_eq!(e.downcast_ref(), Some(&Refused::Public("box.invalid".into())), "{e:#}");
        assert!(s.log().is_empty(), "nothing was sent: {:?}", s.log());
        let i = first(&["203.0.113.5", "127.0.0.1"]).await.unwrap();
        assert_eq!((i.name.as_str(), i.fingerprint.as_str()), ("Rack DVR", s.fingerprint.as_str()));
        assert_eq!(first_info(&s.addr).await.unwrap().name, "Rack DVR", "a private IP address");
    }

    /// The pin and the handshake signature are checked over TLS 1.2 too (tls.rs).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tls12_box_is_pinned_the_same_way() {
        let s = Server::start_tls12(|_| Reply::json(200, serde_json::json!({"name": "old box"})));
        let i = info(&s.addr, Some(&s.fingerprint)).await.unwrap();
        assert_eq!((i.name.as_str(), i.fingerprint.as_str()), ("old box", s.fingerprint.as_str()));
        let e = info(&s.addr, Some(&"ab".repeat(32))).await.unwrap_err();
        assert!(format!("{e:#}").contains("certificate changed"), "{e:#}");
    }

    /// The person leaves while the box does not answer: the attempt ends at once, and says
    /// nothing more. It went on for 10 s, and its end was shown for the next box.
    #[tokio::test(flavor = "multi_thread")]
    async fn leaving_ends_an_attempt_that_waits_for_the_box() {
        let server = ServerEntry { address: fake::left_address(), fingerprint: "ab".repeat(32), token: "t".into(), ..Default::default() };
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (_out, out) = mpsc::unbounded_channel();
        let (stop, stopped) = watch::channel(false);
        let run = tokio::spawn(run_display(server, watch::channel(false).1, tx, out, stopped));
        assert!(matches!(rx.recv().await, Some(StreamEvent::Connecting { .. })));
        tokio::time::sleep(Duration::from_millis(100)).await;
        stop.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(1), run).await.expect("it goes on").unwrap();
        assert!(rx.recv().await.is_none(), "nothing after the stop");
    }

    /// A send on a dead link must not hold up the loop that notices the dead link.
    #[tokio::test]
    async fn a_send_that_the_box_never_takes_ends() {
        struct Full;
        impl futures_util::Sink<Message> for Full {
            type Error = tokio_tungstenite::tungstenite::Error;
            fn poll_ready(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), Self::Error>> {
                std::task::Poll::Pending
            }
            fn start_send(self: std::pin::Pin<&mut Self>, _: Message) -> Result<(), Self::Error> {
                Ok(())
            }
            fn poll_flush(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), Self::Error>> {
                std::task::Poll::Pending
            }
            fn poll_close(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), Self::Error>> {
                std::task::Poll::Pending
            }
        }
        let until = Instant::now() + Duration::from_millis(50);
        let sent = tokio::time::timeout(Duration::from_secs(5), send_text(&mut Full, &Control::Pong { t: 1 }, until)).await;
        assert!(sent.expect("the wait ends").unwrap_err().to_string().contains("no data from server"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn api_errors_carry_the_servers_message_and_code() {
        let s = Server::start(|r| match r.path.as_str() {
            "/api/info" => Reply::json(503, serde_json::json!({"error": "starting up", "code": "busy"})),
            _ => Reply::Http(404, b"nope".to_vec()),
        });
        assert_eq!(info(&s.addr, None).await.unwrap_err().to_string(), "starting up [busy]");
        let d = device_info("desk");
        assert_eq!(pair(&s.addr, &s.fingerprint, "123456", d).await.unwrap_err().to_string(), "Not Found", "no JSON: the status");
        // Older servers don't publish their version before sign-in.
        let s = Server::start(|_| Reply::json(200, serde_json::json!({})));
        let i = info(&s.addr, None).await.unwrap();
        assert_eq!((i.name.as_str(), i.version.as_str()), ("tapkvm", ""));
    }

    fn login_ok() -> Reply {
        Reply::json(200, serde_json::json!({"token": "dev-token", "user": "alice", "role": "admin", "device_id": 9, "expires": 0}))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sign_in_with_a_password_or_a_pairing_code() {
        use std::hash::{BuildHasher, Hasher};
        let mut h = std::hash::RandomState::new().build_hasher();
        h.write_u8(1);
        let pw = format!("pw-{:x}", h.finish());
        let wrong = format!("wrong-{pw}");
        let (pw_mock, totp) = (pw.clone(), "123456");
        let s = Server::start(move |r| {
            let b = r.json();
            match r.path.as_str() {
                "/api/login" if b["totp"].is_null() => {
                    Reply::json(401, serde_json::json!({"error": "two-factor code needed", "code": "totp_required"}))
                }
                "/api/login" if b["totp"] == totp && b["password"] == pw_mock.as_str() => login_ok(),
                "/api/login" => Reply::json(401, serde_json::json!({"error": "wrong password"})),
                "/api/pair" if b["code"] == "654321" => login_ok(),
                _ => Reply::json(400, serde_json::json!({"error": "bad code"})),
            }
        });
        let d = device_info(&"x".repeat(100));
        assert_eq!(d.name.chars().count(), 64, "the device name is cut to what the box keeps");
        let e = login(&s.addr, &s.fingerprint, "alice", &pw, None, d.clone()).await.unwrap_err();
        assert!(e.to_string().contains("totp_required"), "the CLI asks for the code on this: {e}");
        let ok = login(&s.addr, &s.fingerprint, "alice", &pw, Some("123456".into()), d.clone()).await.unwrap();
        assert_eq!((ok.token.as_str(), ok.user.as_str(), ok.device_id), ("dev-token", "alice", Some(9)));
        let sent = s.requests().into_iter().rfind(|r| r.is("POST", "/api/login")).unwrap().json();
        assert_eq!(sent["username"], "alice");
        assert_eq!(sent["device"]["name"], "x".repeat(64));
        assert_eq!(
            login(&s.addr, &s.fingerprint, "alice", &wrong, Some("123456".into()), d.clone()).await.unwrap_err().to_string(),
            "wrong password"
        );
        assert_eq!(pair(&s.addr, &s.fingerprint, "654321", d.clone()).await.unwrap().token, "dev-token");
        assert_eq!(pair(&s.addr, &s.fingerprint, "000000", d).await.unwrap_err().to_string(), "bad code");
    }

    /// D198: a full-screen display says so on the address, so a restart of the box after
    /// updates does not wait for it. A window does not say it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_full_screen_display_says_so_on_the_stream_address() {
        for (display, address) in [(true, "GET /api/stream?display=1"), (false, "GET /api/stream")] {
            let s = Server::start(|r| if r.is("GET", "/api/stream") { Reply::ws(|ws| drop(fake::greet(ws, "1"))) } else { Reply::Drop });
            let mut r = run_as(entry(&s), display);
            r.until("connected", |e| matches!(e, StreamEvent::Connected { .. })).await;
            assert!(s.log().iter().any(|l| l == address), "{:?}", s.log());
        }
        assert_eq!(stream_url("ws", "192.0.2.7:81", true), "ws://192.0.2.7:81/api/stream?display=1", "the unencrypted link too");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_whole_session_media_controls_pings_and_stop() {
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen2 = seen.clone();
        let s = Server::start(move |r| {
            let seen = seen2.clone();
            if !r.is("GET", "/api/stream") {
                return Reply::json(404, serde_json::json!({}));
            }
            Reply::ws(move |ws| {
                fake::send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1.2.3".into() });
                // Media before sign-in is not passed on.
                fake::frame(ws, MediaKind::Video, tapkvm_proto::flags::KEYFRAME, 1, 1, b"early");
                if let Some(Control::Auth { token }) = fake::recv(ws) {
                    seen.lock().unwrap().push(format!("auth {token}"));
                }
                fake::send(ws, &Control::AuthOk { user: "viewer".into(), role: "operator".into(), device_id: None });
                ws.send(Message::Text("not a control message".into())).unwrap();
                fake::send(ws, &Control::Ping { t: 42 });
                if let Some(c) = fake::recv(ws) {
                    seen.lock().unwrap().push(c.to_json());
                }
                fake::send(ws, &status());
                ws.send(Message::Binary(b"too short".to_vec().into())).unwrap();
                fake::frame(ws, MediaKind::Video, tapkvm_proto::flags::KEYFRAME, 3, 1000, b"key");
                fake::frame(ws, MediaKind::Video, tapkvm_proto::flags::DISCONTINUITY, 4, 2000, b"cut");
                fake::frame(ws, MediaKind::Audio, 0, 2, 1500, b"opus");
                if let Some(c) = fake::recv(ws) {
                    seen.lock().unwrap().push(c.to_json());
                }
                fake::until_closed(ws);
                seen.lock().unwrap().push("closed".into());
            })
        });
        let mut r = run(entry(&s));
        assert!(matches!(r.until("connecting", |_| true).await, StreamEvent::Connecting { attempt: 1 }));
        let c = r.until("connected", |e| matches!(e, StreamEvent::Connected { .. })).await;
        let StreamEvent::Connected { server_name, user, version, role, encrypted, tunnel } = c else { unreachable!() };
        assert_eq!(
            (server_name.as_str(), user.as_str(), version.as_str(), role.as_str(), encrypted, tunnel),
            ("box", "viewer", "1.2.3", "operator", true, false)
        );
        r.until("status", |e| matches!(e, StreamEvent::Control(Control::Status { .. }))).await;
        let v = r.until("video", |e| matches!(e, StreamEvent::Video { .. })).await;
        assert!(
            matches!(v, StreamEvent::Video { keyframe: true, discontinuity: false, generation: 3, pts_us: 1000, ref data } if data == b"key"),
            "{v:?}"
        );
        let v = r.until("video", |e| matches!(e, StreamEvent::Video { .. })).await;
        assert!(matches!(v, StreamEvent::Video { keyframe: false, discontinuity: true, generation: 4, .. }), "{v:?}");
        let a = r.until("audio", |e| matches!(e, StreamEvent::Audio { .. })).await;
        assert!(matches!(a, StreamEvent::Audio { generation: 2, pts_us: 1500, ref data } if data == b"opus"));
        r.out.send(Control::RequestKeyframe).unwrap();
        // Wait for the box to have it, then stop.
        for _ in 0..100 {
            if seen.lock().unwrap().len() >= 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        r.stop.send(true).unwrap();
        r.finished().await;
        for _ in 0..100 {
            if seen.lock().unwrap().len() >= 4 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            *seen.lock().unwrap(),
            vec!["auth tok".to_string(), Control::Pong { t: 42 }.to_json(), Control::RequestKeyframe.to_json(), "closed".into()],
            "token after hello, ping answered, our message after sign-in, a clean close"
        );
    }

    fn one_reply(c: Control) -> Server {
        Server::start(move |r| {
            let c = c.clone();
            if !r.is("GET", "/api/stream") {
                return Reply::json(404, serde_json::json!({}));
            }
            Reply::ws(move |ws| {
                fake::send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1".into() });
                fake::recv(ws);
                fake::send(ws, &c);
                fake::until_closed(ws);
            })
        })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_rejected_token_or_a_kick_stops_for_good() {
        let s = one_reply(Control::AuthError { reason: "device revoked".into() });
        let mut r = run(entry(&s));
        let f = r.until("fatal", |e| matches!(e, StreamEvent::Fatal(_))).await;
        assert!(matches!(&f, StreamEvent::Fatal(m) if m == "sign-in rejected: device revoked (sign in again)"), "{f:?}");
        r.finished().await;
        let s = one_reply(Control::Kicked { reason: "removed by admin".into() });
        let mut r = run(entry(&s));
        let f = r.until("fatal", |e| matches!(e, StreamEvent::Fatal(_))).await;
        assert!(matches!(&f, StreamEvent::Fatal(m) if m == "disconnected by server: removed by admin"), "{f:?}");
        r.finished().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_full_box_is_tried_again_with_backoff_until_stopped() {
        let s = one_reply(Control::Kicked { reason: "server full (4 viewers)".into() });
        let mut r = run(entry(&s));
        let d = r.until("disconnected", |e| matches!(e, StreamEvent::Disconnected { .. })).await;
        assert!(
            matches!(&d, StreamEvent::Disconnected { reason, retry_in } if reason.contains("full") && *retry_in == Duration::from_secs(1)),
            "{d:?}"
        );
        r.until("second attempt", |e| matches!(e, StreamEvent::Connecting { attempt: 2 })).await;
        let d = r.until("disconnected", |e| matches!(e, StreamEvent::Disconnected { .. })).await;
        assert!(matches!(&d, StreamEvent::Disconnected { retry_in, .. } if *retry_in == Duration::from_secs(2)), "backoff doubles: {d:?}");
        // Stopped while waiting to try again.
        r.stop.send(true).unwrap();
        r.finished().await;
    }

    /// 1.0.15: what the user clicked while the link was down (take control,
    /// typed text, a macro) is dropped, not sent in one burst once the box
    /// accepts the next connection.
    #[tokio::test(flavor = "multi_thread")]
    async fn input_from_while_disconnected_is_not_sent_after_reconnecting() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let conns = Arc::new(AtomicUsize::new(0));
        let got = Arc::new(Mutex::new(Vec::new()));
        let (c2, g2) = (conns.clone(), got.clone());
        let s = Server::start(move |r| {
            if !r.is("GET", "/api/stream") {
                return Reply::json(404, serde_json::json!({}));
            }
            let n = c2.fetch_add(1, Ordering::SeqCst);
            let g = g2.clone();
            Reply::ws(move |ws| {
                fake::greet(ws, "1");
                if n == 0 {
                    return; // the link drops
                }
                if let Some(c) = fake::recv(ws) {
                    g.lock().unwrap().push(c);
                }
                fake::until_closed(ws);
            })
        });
        let mut r = run(entry(&s));
        r.until("connected", |e| matches!(e, StreamEvent::Connected { .. })).await;
        r.until("disconnected", |e| matches!(e, StreamEvent::Disconnected { .. })).await;
        r.out.send(Control::KvmTake).unwrap();
        r.out.send(Control::KvmText { text: "typed while away".into() }).unwrap();
        r.until("connected again", |e| matches!(e, StreamEvent::Connected { .. })).await;
        r.out.send(Control::RequestKeyframe).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while got.lock().unwrap().is_empty() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(got.lock().unwrap().first(), Some(&Control::RequestKeyframe), "the first message after reconnecting");
        r.stop.send(true).unwrap();
        r.finished().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn without_reconnect_a_lost_connection_is_the_end() {
        let s = Server::start(|r| {
            if !r.is("GET", "/api/stream") {
                return Reply::json(404, serde_json::json!({}));
            }
            Reply::ws(|ws| {
                fake::greet(ws, "1");
                let _ = ws.close(None);
                let _ = ws.flush();
            })
        });
        let mut e = entry(&s);
        e.profile.reconnect = false;
        let mut r = run(e);
        r.until("connected", |e| matches!(e, StreamEvent::Connected { .. })).await;
        let f = r.until("fatal", |e| matches!(e, StreamEvent::Fatal(_))).await;
        assert!(matches!(&f, StreamEvent::Fatal(m) if m == "connection lost (server closed the connection)"), "{f:?}");
        r.finished().await;
        // A box that hangs up mid-stream, or refuses the upgrade: tried again.
        let s = Server::start(|r| if r.is("GET", "/api/stream") { Reply::ws(|ws| drop(fake::greet(ws, "1"))) } else { Reply::Drop });
        let mut r = run(entry(&s));
        r.until("connected", |e| matches!(e, StreamEvent::Connected { .. })).await;
        r.until("disconnected", |e| matches!(e, StreamEvent::Disconnected { .. })).await;
        r.stop.send(true).unwrap();
        r.finished().await;
        let s = Server::start(|_| Reply::Drop);
        let mut r = run(entry(&s));
        r.until("disconnected", |e| matches!(e, StreamEvent::Disconnected { .. })).await;
        r.stop.send(true).unwrap();
        r.finished().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_changed_certificate_stops_and_says_which_one_was_presented() {
        let other = Cert::new();
        let presented = other.fingerprint();
        let s = Server::start_with(other, |_| Reply::json(404, serde_json::json!({})));
        let mut e = entry(&s);
        let pinned = Cert::shared().fingerprint();
        e.fingerprint = tls::pretty(&pinned);
        let mut r = run(e);
        let c = r.until("certificate", |e| matches!(e, StreamEvent::CertificateChanged { .. })).await;
        assert!(
            matches!(&c, StreamEvent::CertificateChanged { pinned: p, presented: n, tunnel: false } if *p == pinned && *n == presented),
            "{c:?}"
        );
        r.finished().await;
        assert!(s.log().is_empty(), "nothing was sent to the impostor");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_unencrypted_link_carries_video_only() {
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen2 = seen.clone();
        let plain = Server::start_plain(move |r| {
            let seen = seen2.clone();
            if !r.is("GET", "/api/stream") {
                return Reply::Drop;
            }
            Reply::ws(move |ws| {
                let token = fake::greet(ws, "1.0.14");
                seen.lock().unwrap().push(format!("auth {token}"));
                // What the plain link says about control and power is not believed.
                fake::send(
                    ws,
                    &Control::KvmState {
                        available: true,
                        note: None,
                        controller: None,
                        you: true,
                        mode: "absolute".into(),
                        macros: vec![],
                    },
                );
                fake::send(ws, &Control::PowerResult { ok: true, message: "pressed".into() });
                fake::send(ws, &Control::RestartNotice { seconds: Some(300), reason: "updates".into(), can_postpone: true });
                fake::send(ws, &status());
                if let Some(c) = fake::recv(ws) {
                    seen.lock().unwrap().push(c.to_json());
                }
                fake::until_closed(ws);
            })
        });
        let port = plain.port;
        let s = Server::start(move |r| {
            if r.is("POST", "/api/stream/plain-token") && r.header("authorization") == Some("Bearer tok") {
                Reply::json(200, serde_json::json!({"token": "one-time", "port": port}))
            } else {
                Reply::json(404, serde_json::json!({}))
            }
        });
        let mut e = entry(&s);
        e.profile.allow_unencrypted_video = true;
        let mut r = run(e);
        let c = r.until("connected", |e| matches!(e, StreamEvent::Connected { .. })).await;
        assert!(matches!(c, StreamEvent::Connected { encrypted: false, .. }));
        let next = r
            .until("the notice", |e| {
                matches!(e, StreamEvent::Control(Control::RestartNotice { .. } | Control::KvmState { .. } | Control::PowerResult { .. }))
            })
            .await;
        let StreamEvent::Control(Control::RestartNotice { seconds, can_postpone, .. }) = next else {
            panic!("control and power news dropped: {next:?}");
        };
        assert_eq!((seconds, can_postpone), (Some(300), false), "the notice shows, and Postpone needs TLS");
        let next = r.until("status", |e| matches!(e, StreamEvent::Control(_))).await;
        assert!(matches!(next, StreamEvent::Control(Control::Status { .. })), "control and power news dropped: {next:?}");
        // Keys never leave over it; video housekeeping does.
        r.out.send(Control::KvmTake).unwrap();
        r.out.send(Control::KvmText { text: "password".into() }).unwrap();
        r.out.send(Control::PostponeRestart).unwrap();
        r.out.send(Control::RequestKeyframe).unwrap();
        for _ in 0..100 {
            if seen.lock().unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        r.stop.send(true).unwrap();
        r.finished().await;
        assert_eq!(*seen.lock().unwrap(), vec!["auth one-time".to_string(), Control::RequestKeyframe.to_json()]);
        assert!(!s.log().iter().any(|l| l.contains("/api/stream ")), "{:?}", s.log());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn without_an_offer_the_video_goes_over_tls() {
        let s = Server::start(|r| {
            if r.is("GET", "/api/stream") {
                Reply::ws(|ws| {
                    fake::greet(ws, "1");
                    fake::until_closed(ws);
                })
            } else {
                Reply::json(404, serde_json::json!({"error": "off"}))
            }
        });
        let mut e = entry(&s);
        e.profile.allow_unencrypted_video = true;
        let mut r = run(e);
        let c = r.until("connected", |e| matches!(e, StreamEvent::Connected { .. })).await;
        assert!(matches!(c, StreamEvent::Connected { encrypted: true, .. }));
        r.stop.send(true).unwrap();
        r.finished().await;
        // Whether the box has a tunnel (D159), then the offer, then the TLS stream.
        assert_eq!(s.log()[..2], ["GET /api/info", "POST /api/stream/plain-token"], "asked first");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn nobody_listening_any_more_ends_the_stream() {
        let s = Server::start(|r| {
            if !r.is("GET", "/api/stream") {
                return Reply::json(404, serde_json::json!({}));
            }
            Reply::ws(|ws| {
                fake::greet(ws, "1");
                for i in 0..200u64 {
                    fake::frame(ws, MediaKind::Video, tapkvm_proto::flags::KEYFRAME, 1, i, b"f");
                    std::thread::sleep(Duration::from_millis(20));
                }
            })
        });
        let mut r = run(entry(&s));
        r.until("connected", |e| matches!(e, StreamEvent::Connected { .. })).await;
        let Run { ev, task, .. } = r;
        drop(ev);
        tokio::time::timeout(Duration::from_secs(10), task).await.expect("ends once the player is gone").unwrap();
    }

    /// A WebSocket relay in Cloudflare's place (D159): each WebSocket is carried to
    /// `to` as raw bytes, as the box's tunnel listener does. Returns its ws:// URL.
    async fn relay_to(to: String) -> String {
        use futures_util::{SinkExt, StreamExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}{}", l.local_addr().unwrap(), tapkvm_reach::E2E_PATH);
        tokio::spawn(async move {
            while let Ok((tcp, _)) = l.accept().await {
                let to = to.clone();
                tokio::spawn(async move {
                    let Ok(ws) = tokio_tungstenite::accept_async(tcp).await else { return };
                    let Ok(mut boxc) = tokio::net::TcpStream::connect(&to).await else { return };
                    let (sink, stream) = ws.split();
                    let rx = stream.map(|m| match m {
                        Ok(Message::Binary(b)) => Ok(Some(b.to_vec())),
                        Ok(Message::Close(_)) | Err(_) => Err(()),
                        Ok(_) => Ok(None),
                    });
                    let tx =
                        sink.with(|b: Vec<u8>| async move { Ok::<_, tokio_tungstenite::tungstenite::Error>(Message::Binary(b.into())) });
                    let mut far = tapkvm_reach::pipe::pipe(rx, Box::pin(tx));
                    let _ = tokio::io::copy_bidirectional(&mut far, &mut boxc).await;
                });
            }
        });
        url
    }

    /// A private address held for the whole test (freeing a port and binding it again
    /// later lets another test take it): connections are dropped, as from a box that is
    /// not there, until the flag is set; then they are carried to `to`.
    async fn gated_tcp(to: String) -> (String, Arc<std::sync::atomic::AtomicBool>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = l.local_addr().unwrap().to_string();
        let open = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let is_open = open.clone();
        tokio::spawn(async move {
            while let Ok((mut a, _)) = l.accept().await {
                if !is_open.load(std::sync::atomic::Ordering::SeqCst) {
                    continue;
                }
                let to = to.clone();
                tokio::spawn(async move {
                    if let Ok(mut b) = tokio::net::TcpStream::connect(&to).await {
                        let _ = tokio::io::copy_bidirectional(&mut a, &mut b).await;
                    }
                });
            }
        });
        (at, open)
    }

    /// The box says where else it is, and then loses the address in use, on a network without
    /// mDNS: the same stream goes on at the other address (D192).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_running_stream_uses_the_addresses_the_box_just_said() {
        let s = Server::start(|r| {
            if !r.is("GET", "/api/stream") {
                return Reply::json(404, serde_json::json!({}));
            }
            let here = r.header("host").unwrap_or_default().to_string();
            Reply::ws(move |ws| {
                fake::greet(ws, &here);
                fake::until_closed(ws);
            })
        });
        // The first address leads to a box that says "I am also at s", closes, and is gone.
        let also = s.addr.clone();
        let used = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let first = Server::start(move |r| {
            if !r.is("GET", "/api/stream") || used.swap(true, std::sync::atomic::Ordering::SeqCst) {
                return Reply::Drop;
            }
            let also = also.clone();
            Reply::ws(move |ws| {
                fake::greet(ws, "1");
                fake::send(ws, &Control::Addresses { addresses: vec![also] });
            })
        });
        let (at, open) = gated_tcp(first.addr.clone()).await;
        open.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut e = entry(&s);
        e.address = at;
        e.profile.allow_unencrypted_video = false;
        let mut r = run(e);
        r.until("the addresses", |e| matches!(e, StreamEvent::Addresses(_))).await;
        open.store(false, std::sync::atomic::Ordering::SeqCst);
        let c = r.until("connected again", |e| matches!(e, StreamEvent::Connected { .. })).await;
        let StreamEvent::Connected { version, .. } = c else { unreachable!() };
        assert_eq!(version, s.addr, "at the other address");
        r.stop.send(true).unwrap();
        r.finished().await;
    }

    /// The box does not answer on its own address: the stream goes through its tunnel,
    /// pinned and signed in as usual, and says so. When the address answers again the
    /// stream moves back by itself, without a "connection lost" in between (D159).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_stream_uses_the_tunnel_and_moves_back() {
        let s = Server::start(|r| {
            if r.is("GET", "/api/info") {
                return Reply::json(200, serde_json::json!({ "name": "box" }));
            }
            if !r.is("GET", "/api/stream") {
                return Reply::json(404, serde_json::json!({}));
            }
            Reply::ws(|ws| {
                fake::send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1.2.3".into() });
                if let Some(Control::Auth { .. }) = fake::recv(ws) {
                    fake::send(ws, &Control::AuthOk { user: "viewer".into(), role: "operator".into(), device_id: None });
                }
                fake::until_closed(ws);
            })
        });
        let (gone, back) = gated_tcp(s.addr.clone()).await;
        let mut e = entry(&s);
        e.address = gone.clone();
        e.profile.allow_unencrypted_video = true; // never used through the tunnel
        let (pinned, _) = tls::client_config(Some(&s.fingerprint));
        tapkvm_reach::route::register_local_tunnel(&gone, &relay_to(s.addr.clone()).await, pinned);
        let mut r = run(e);
        let c = r.until("connected", |e| matches!(e, StreamEvent::Connected { .. })).await;
        assert!(matches!(c, StreamEvent::Connected { tunnel: true, encrypted: true, .. }), "{c:?}");
        // The box's own address answers again.
        back.store(true, std::sync::atomic::Ordering::SeqCst);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let ev = tokio::time::timeout_at(deadline, r.ev.recv()).await.expect("moved back within 20 s").unwrap();
            match ev {
                StreamEvent::Connected { tunnel: false, encrypted, .. } => {
                    assert!(encrypted);
                    break;
                }
                StreamEvent::Disconnected { reason, .. } => panic!("moving back is not a lost connection: {reason}"),
                StreamEvent::Fatal(f) => panic!("{f}"),
                _ => {}
            }
        }
        assert_eq!(tapkvm_reach::route::current(&gone), Some(tapkvm_reach::route::Way::Private));
        r.stop.send(true).unwrap();
        r.finished().await;
    }

    /// 1.2.0 audit: on the unencrypted link (D62) anyone on the network can pose
    /// as the box, so its refusal or kick is not believed: the stream tries again
    /// over TLS, where the box's own answer counts.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_refusal_on_the_unencrypted_link_is_tried_again_over_tls() {
        for lie in [Control::AuthError { reason: "device revoked".into() }, Control::Kicked { reason: "removed by admin".into() }] {
            let plain = Server::start_plain(move |r| {
                let lie = lie.clone();
                if !r.is("GET", "/api/stream") {
                    return Reply::Drop;
                }
                Reply::ws(move |ws| {
                    fake::send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1".into() });
                    fake::recv(ws);
                    fake::send(ws, &lie);
                    fake::until_closed(ws);
                })
            });
            let port = plain.port;
            let s = Server::start(move |r| {
                if r.is("POST", "/api/stream/plain-token") {
                    Reply::json(200, serde_json::json!({"token": "one-time", "port": port}))
                } else if r.is("GET", "/api/stream") {
                    Reply::ws(|ws| {
                        fake::greet(ws, "1");
                        fake::until_closed(ws);
                    })
                } else {
                    Reply::json(404, serde_json::json!({}))
                }
            });
            let mut e = entry(&s);
            e.profile.allow_unencrypted_video = true;
            let mut r = run(e);
            let c = r
                .until("connected over TLS", |e| matches!(e, StreamEvent::Connected { encrypted: true, .. } | StreamEvent::Fatal(_)))
                .await;
            assert!(matches!(c, StreamEvent::Connected { encrypted: true, .. }), "{c:?}");
            r.stop.send(true).unwrap();
            r.finished().await;
        }
    }

    /// The router gave the box another address (D192): the stream finds it there, also for the
    /// unencrypted video, and passes on the private addresses the box says it has.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stream_finds_the_box_at_its_new_address() {
        let news = |a: &str| Control::Addresses { addresses: vec![a.into(), "203.0.113.5:443".into(), "kvm.example.com:443".into()] };
        let plain = Server::start_plain(move |_| {
            Reply::ws(move |ws| {
                fake::greet(ws, "1");
                // Not believed here: anyone on the network can say this on the unencrypted link.
                fake::send(ws, &news("192.168.1.66:443"));
                fake::send(ws, &status());
                fake::until_closed(ws);
            })
        });
        let port = plain.port;
        let s = Server::start(move |r| {
            if r.is("POST", "/api/stream/plain-token") {
                Reply::json(200, serde_json::json!({"token": "one-time", "port": port}))
            } else if r.is("GET", "/api/stream") {
                Reply::ws(move |ws| {
                    fake::greet(ws, "1");
                    fake::send(ws, &news("192.168.1.55:443"));
                    fake::until_closed(ws);
                })
            } else {
                Reply::json(404, serde_json::json!({}))
            }
        });
        // An address that the box did not say itself (`was`, or a claim on the network) can be a
        // relay: the unencrypted video never goes there.
        for (unencrypted, told) in [(false, true), (true, true), (true, false)] {
            let gone = fake::left_address();
            let mut e = entry(&s);
            e.address = gone.clone();
            *(if told { &mut e.also } else { &mut e.was }) = vec![s.addr.clone()];
            e.profile.allow_unencrypted_video = unencrypted;
            let mut r = run(e);
            let c = r.until("connected", |e| matches!(e, StreamEvent::Connected { .. })).await;
            assert!(matches!(c, StreamEvent::Connected { encrypted, tunnel: false, .. } if encrypted != (unencrypted && told)), "{c:?}");
            let unencrypted = unencrypted && told;
            let next = r.until("the news", |e| matches!(e, StreamEvent::Addresses(_) | StreamEvent::Control(Control::Status { .. }))).await;
            match next {
                StreamEvent::Addresses(a) if !unencrypted => assert_eq!(a, ["192.168.1.55:443"], "private addresses only"),
                StreamEvent::Control(_) if unencrypted => {}
                e => panic!("{e:?}"),
            }
            assert_eq!(tapkvm_reach::route::moved(&gone, &s.fingerprint), Some(s.addr.clone()));
            r.stop.send(true).unwrap();
            r.finished().await;
        }
    }

    /// The box says a disconnect again over TLS: that one is final. The unencrypted
    /// link alone cannot end the stream (the test above).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_disconnect_that_the_box_repeats_over_tls_is_final() {
        let kick = || Control::Kicked { reason: "disconnected by admin".into() };
        let plain = Server::start_plain(move |_| {
            Reply::ws(move |ws| {
                fake::greet(ws, "1");
                fake::send(ws, &kick());
                fake::until_closed(ws);
            })
        });
        let port = plain.port;
        let s = Server::start(move |r| {
            if r.is("POST", "/api/stream/plain-token") {
                Reply::json(200, serde_json::json!({"token": "one-time", "port": port}))
            } else if r.is("GET", "/api/stream") {
                Reply::ws(move |ws| {
                    fake::greet(ws, "1");
                    fake::send(ws, &kick());
                    fake::until_closed(ws);
                })
            } else {
                Reply::json(404, serde_json::json!({}))
            }
        });
        let mut e = entry(&s);
        e.profile.allow_unencrypted_video = true;
        let mut r = run(e);
        r.until("the unencrypted link", |e| matches!(e, StreamEvent::Connected { encrypted: false, .. })).await;
        r.until("the end", |e| matches!(e, StreamEvent::Fatal(m) if m == "disconnected by server: disconnected by admin")).await;
        r.finished().await;
        assert_eq!(s.log().iter().filter(|l| *l == "GET /api/stream").count(), 1, "one connection over TLS");
    }

    /// 1.2.0 audit: a tunnel that leads to another certificate was taken as "no
    /// answer", and the stream tried the private address for ever. It is now the
    /// changed-certificate warning (D41), with the certificate presented.
    #[tokio::test(flavor = "multi_thread")]
    async fn through_the_tunnel_a_changed_certificate_is_said() {
        let other = Cert::new();
        let presented = other.fingerprint();
        let s = Server::start_with(other, |_| Reply::json(404, serde_json::json!({})));
        let (gone, _back) = gated_tcp(s.addr.clone()).await;
        let pinned = Cert::shared().fingerprint();
        let mut e = entry(&s);
        e.address = gone.clone();
        e.fingerprint = pinned.clone();
        let (cfg, _) = tls::client_config(Some(&pinned));
        tapkvm_reach::route::register_local_tunnel(&gone, &relay_to(s.addr.clone()).await, cfg);
        let mut r = run(e);
        let c = r
            .until("certificate", |e| {
                matches!(e, StreamEvent::CertificateChanged { .. } | StreamEvent::Disconnected { .. } | StreamEvent::Fatal(_))
            })
            .await;
        assert!(
            matches!(&c, StreamEvent::CertificateChanged { pinned: p, presented: n, tunnel: true } if *p == pinned && *n == presented),
            "{c:?}"
        );
        r.finished().await;
        assert!(s.log().is_empty(), "nothing was sent to the impostor");
    }

    /// A box that pairs with code 654321 and reports no tunnel of its own.
    fn pairing_box(cert: Cert) -> Server {
        Server::start_with(cert, |r| {
            if r.is("GET", "/api/info") {
                return Reply::json(200, serde_json::json!({ "name": "Rack Pi" }));
            }
            if r.is("POST", "/api/pair") && r.json()["code"] == "654321" {
                return Reply::json(
                    200,
                    serde_json::json!({"token": "pair-token", "user": "tv", "role": "viewer", "device_id": 4, "expires": 0}),
                );
            }
            Reply::json(401, serde_json::json!({"error": "wrong code"}))
        })
    }

    /// A pairing link with a tunnel, away from the network of the box (D176): the
    /// private address does not answer, so the code goes through the tunnel, to the
    /// certificate of the link. The box is saved with the tunnel of the link.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pairing_link_pairs_through_the_tunnel() {
        let s = pairing_box(Cert::shared());
        let (gone, _back) = gated_tcp(s.addr.clone()).await;
        let (pinned, _) = tls::client_config(Some(&s.fingerprint));
        tapkvm_reach::route::register_local_tunnel(&gone, &relay_to(s.addr.clone()).await, pinned);
        let e = pair_link(&gone, &s.fingerprint, Some("kvm.example.com"), "654321", device_info("desk")).await.unwrap();
        assert_eq!(
            (e.name.as_str(), e.address.as_str(), e.fingerprint.as_str(), e.token.as_str(), e.username.as_str()),
            ("Rack Pi", gone.as_str(), s.fingerprint.as_str(), "pair-token", "tv")
        );
        assert_eq!((e.device_id, e.tunnel.as_deref()), (Some(4), Some("kvm.example.com")), "the tunnel of the link is kept");
        assert_eq!(tapkvm_reach::route::current(&gone), Some(Way::Tunnel));
        assert_eq!(s.log(), ["GET /api/info", "POST /api/pair"]);
        // A wrong code: the answer of the box.
        let err = pair_link(&gone, &s.fingerprint, Some("kvm.example.com"), "000000", device_info("desk")).await.unwrap_err();
        assert_eq!(err.to_string(), "wrong code");
    }

    /// On the network of the box the link pairs directly; a tunnel the box reports
    /// replaces the one of the link.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pairing_link_pairs_on_the_own_network_first() {
        let s = Server::start(|r| {
            if r.is("GET", "/api/info") {
                return Reply::json(200, serde_json::json!({ "name": "Rack Pi", "tunnel": "new.example.com" }));
            }
            Reply::json(200, serde_json::json!({"token": "pair-token", "user": "tv", "role": "viewer", "device_id": 4, "expires": 0}))
        });
        let e = pair_link(&s.addr, &tls::pretty(&s.fingerprint), Some("old.example.com"), "654321", device_info("desk")).await.unwrap();
        assert_eq!((e.fingerprint.as_str(), e.tunnel.as_deref()), (s.fingerprint.as_str(), Some("new.example.com")));
        assert_eq!(tapkvm_reach::route::current(&s.addr), Some(Way::Private));
    }

    /// The code never goes to another certificate: not through the tunnel (where
    /// Cloudflare or anyone in between could answer), not on the private address.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pairing_code_is_never_sent_to_another_certificate() {
        let other = Cert::new();
        let presented = tls::pretty(&other.fingerprint());
        let link_fp = Cert::shared().fingerprint();
        // Through the tunnel.
        let s = pairing_box(other.clone());
        let (gone, _back) = gated_tcp(s.addr.clone()).await;
        let (cfg, _) = tls::client_config(Some(&link_fp));
        tapkvm_reach::route::register_local_tunnel(&gone, &relay_to(s.addr.clone()).await, cfg);
        let e = pair_link(&gone, &link_fp, Some("kvm.example.com"), "654321", device_info("desk")).await.unwrap_err().to_string();
        assert!(e.contains("not the one in the pairing link") && e.contains(&presented) && e.contains("not sent"), "{e}");
        assert!(s.log().is_empty(), "nothing reached the impostor: {:?}", s.log());
        // On the private address.
        let s = pairing_box(other);
        let e = pair_link(&s.addr, &link_fp, None, "654321", device_info("desk")).await.unwrap_err().to_string();
        assert!(e.contains("not the one in the pairing link") && e.contains("not sent"), "{e}");
        assert!(s.log().is_empty(), "{:?}", s.log());
    }
}
