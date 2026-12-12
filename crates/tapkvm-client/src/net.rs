//! Network side of the client: REST sign-in/pairing and the stream WebSocket
//! (protocol: docs/PROTOCOL.md). Everything goes over pinned TLS (`tls.rs`).
//!
//! [`run_stream`] keeps a connection alive: it reconnects with backoff
//! (1, 2, 4 … 10 s) after network errors or server restarts, and stops only on
//! an authentication error (revoked device, deleted user) or when asked to.

use crate::config::ServerEntry;
use crate::tls;
use futures_util::{SinkExt, StreamExt};
use std::time::{Duration, Instant};
use tapkvm_proto::api::{DeviceInfo, LoginRequest, LoginResponse, PairRequest, Platform};
use tapkvm_proto::{Control, FrameHeader, MediaKind};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

/// Server info from `/api/info` plus the certificate it presented.
#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub fingerprint: String,
}

fn http_client(fp: Option<&str>) -> anyhow::Result<(reqwest::Client, std::sync::Arc<std::sync::Mutex<Option<String>>>)> {
    build_client(fp, Duration::from_secs(20))
}

fn build_client(
    fp: Option<&str>,
    timeout: Duration,
) -> anyhow::Result<(reqwest::Client, std::sync::Arc<std::sync::Mutex<Option<String>>>)> {
    let (cfg, seen) = tls::client_config(fp);
    let c = reqwest::Client::builder()
        .tls_backend_preconfigured((*cfg).clone())
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(8))
        .build()?;
    Ok((c, seen))
}

/// HTTPS client pinned to `fp` with a custom total timeout (large downloads).
pub fn http_client_timeout(fp: Option<&str>, timeout: Duration) -> anyhow::Result<reqwest::Client> {
    Ok(build_client(fp, timeout)?.0)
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

/// Fetch `/api/info`. With `fp = None` this is the trust-on-first-use probe.
pub async fn info(address: &str, fp: Option<&str>) -> anyhow::Result<ServerInfo> {
    let (c, seen) = http_client(fp)?;
    let r = c.get(format!("https://{}/api/info", crate::config::normalize_address(address))).send().await?;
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
    })
}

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
    },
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
    /// The server presented a different certificate than the pinned one. The
    /// stream stops; the app asks the user to accept or reject it (D41).
    CertificateChanged {
        pinned: String,
        presented: String,
    },
    /// Connection lost; will retry after `retry_in`.
    Disconnected {
        reason: String,
        retry_in: Duration,
    },
    /// Unrecoverable (auth failure / kicked / certificate changed): stopped.
    Fatal(String),
}

/// Maintain a stream connection until `stop` becomes true or a fatal error.
pub async fn run_stream(
    server: ServerEntry,
    tx: mpsc::UnboundedSender<StreamEvent>,
    mut outgoing: mpsc::UnboundedReceiver<Control>,
    mut stop: watch::Receiver<bool>,
) {
    let mut attempt = 0u32;
    loop {
        if *stop.borrow() {
            return;
        }
        attempt += 1;
        let _ = tx.send(StreamEvent::Connecting { attempt });
        let started = Instant::now();
        let presented = std::sync::Arc::new(std::sync::Mutex::new(None));
        let reason = match session(&server, &tx, &mut outgoing, &mut stop, &presented).await {
            Ok(None) => return, // stopped
            Ok(Some(fatal)) => {
                let _ = tx.send(StreamEvent::Fatal(fatal));
                return;
            }
            Err(e) => format!("{e:#}"),
        };
        if reason.contains("certificate changed") {
            match presented.lock().unwrap().clone() {
                Some(p) => {
                    let _ = tx.send(StreamEvent::CertificateChanged { pinned: tls::normalize_fp(&server.fingerprint), presented: p });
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
            let _ = tx.send(StreamEvent::Fatal(format!("connection lost ({reason})")));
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

/// If the server offers unencrypted video on the local network (D62), a
/// single-use token and the ws:// URL for it. Asked over HTTPS with the device
/// token, which itself never travels unencrypted. Any failure = use TLS.
async fn plain_offer(server: &ServerEntry) -> Option<(String, String)> {
    let (c, _) = http_client(Some(&server.fingerprint)).ok()?;
    let r = c.post(format!("https://{}/api/stream/plain-token", server.host_port())).bearer_auth(&server.token).send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    let v: serde_json::Value = r.json().await.ok()?;
    let token = v["token"].as_str()?.to_string();
    let port = v["port"].as_u64()?;
    Some((format!("ws://{}:{port}/api/stream", host_of(&server.host_port())), token))
}

/// One connection. `Ok(None)` = stopped by us, `Ok(Some(msg))` = fatal, `Err` = retry.
async fn session(
    server: &ServerEntry,
    tx: &mpsc::UnboundedSender<StreamEvent>,
    outgoing: &mut mpsc::UnboundedReceiver<Control>,
    stop: &mut watch::Receiver<bool>,
    presented: &std::sync::Arc<std::sync::Mutex<Option<String>>>,
) -> anyhow::Result<Option<String>> {
    let (cfg, seen) = tls::client_config(Some(&server.fingerprint));
    let seen2 = seen.clone();
    let presented2 = presented.clone();
    let _keep = scopeguard_copy(move || *presented2.lock().unwrap() = seen2.lock().unwrap().clone());
    let ws_cfg = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(16 << 20));
    // Unencrypted LAN video if the admin turned it on (D62), else TLS (and TLS
    // whenever the plain connection can't be made).
    let mut auth_token = server.token.clone();
    let mut ws = None;
    // True while this connection is the unencrypted one: it carries video
    // only. Keys, pasted text and power commands never leave over it, and
    // what it says about remote control is not believed.
    let mut plain = false;
    // The profile can insist on TLS whatever the box offers.
    if server.profile.allow_unencrypted_video
        && let Some((url, tok)) = plain_offer(server).await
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
            let url = format!("wss://{}/api/stream", server.host_port());
            let fut =
                tokio_tungstenite::connect_async_tls_with_config(url, Some(ws_cfg), true, Some(tokio_tungstenite::Connector::Rustls(cfg)));
            tokio::time::timeout(Duration::from_secs(10), fut).await.map_err(|_| anyhow::anyhow!("connect timed out"))??.0
        }
    };
    let (mut sink, mut stream) = ws.split();
    let mut authed = false;
    let mut server_version = String::new();
    let mut last_rx = Instant::now();
    let mut watchdog = tokio::time::interval(Duration::from_secs(5));
    loop {
        tokio::select! {
            m = stream.next() => {
                let Some(m) = m else { anyhow::bail!("connection closed") };
                let m = m?;
                last_rx = Instant::now();
                match m {
                    Message::Text(t) => {
                        let Ok(c) = Control::from_json(&t) else { continue };
                        // The unencrypted link is not believed about remote control or power.
                        if plain && matches!(c, Control::KvmState { .. } | Control::KvmTyped { .. } | Control::PowerResult { .. } | Control::TuneOptions { .. } | Control::TuneResult { .. }) {
                            continue;
                        }
                        match &c {
                            Control::Hello { server_version: v, .. } => {
                                server_version = v.clone();
                                sink.send(Message::Text(Control::Auth { token: auth_token.clone() }.to_json().into())).await?;
                            }
                            Control::AuthOk { user, role, .. } => {
                                authed = true;
                                let _ = tx.send(StreamEvent::Connected {
                                    server_name: server.name.clone(),
                                    user: user.clone(),
                                    version: server_version.clone(),
                                    role: role.clone(),
                                    encrypted: !plain,
                                });
                            }
                            Control::AuthError { reason } => return Ok(Some(format!("sign-in rejected: {reason} (sign in again)"))),
                            Control::Kicked { reason } if reason.contains("full") => anyhow::bail!("{reason}"),
                            Control::Kicked { reason } => return Ok(Some(format!("disconnected by server: {reason}"))),
                            Control::Ping { t } => {
                                sink.send(Message::Text(Control::Pong { t: *t }.to_json().into())).await?;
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
                    sink.send(Message::Text(c.to_json().into())).await?;
                }
            }
            _ = watchdog.tick() => {
                if last_rx.elapsed() > Duration::from_secs(20) {
                    anyhow::bail!("no data from server for 20 s");
                }
            }
            _ = stop.changed() => {
                let _ = sink.send(Message::Close(None)).await;
                return Ok(None);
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

/// Error returned by `play` when the certificate changed (lets the CLI ask).
#[derive(Debug)]
pub struct CertChanged {
    pub pinned: String,
    pub presented: String,
}

impl std::fmt::Display for CertChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "server certificate changed: pinned {} but the server presented {}",
            tls::pretty(&self.pinned),
            tls::pretty(&self.presented)
        )
    }
}

impl std::error::Error for CertChanged {}

/// The warning text shown when a certificate is new or has changed (D41).
pub fn cert_warning(name: &str, pinned: Option<&str>, presented: &str) -> String {
    match pinned {
        None => format!(
            "\"{name}\" uses a self-signed certificate, which is normal for an TapKVM box. \
             Accept it only if this fingerprint matches the one on the server's dashboard \
             (or /root/tapkvm-admin-credentials.txt):\n  {}\nIt is remembered; you will be warned if it ever changes.",
            tls::pretty(presented)
        ),
        Some(p) => format!(
            "WARNING: the certificate of \"{name}\" has CHANGED.\n  before: {}\n  now:    {}\n\
             Expected after a reinstall, a restored backup with a new certificate, or when the admin installed \
             their own certificate. Otherwise someone may be intercepting the connection. \
             Accept only if the new fingerprint matches the server's dashboard.",
            tls::pretty(p),
            tls::pretty(presented)
        ),
    }
}

#[cfg(test)]
mod cert_tests {
    use super::*;

    #[test]
    fn warning_texts() {
        let a = "ab".repeat(32);
        let b = "cd".repeat(32);
        let first = cert_warning("box", None, &a);
        assert!(first.contains("self-signed") && first.contains(&tls::pretty(&a)));
        let changed = cert_warning("box", Some(&a), &b);
        assert!(changed.contains("CHANGED") && changed.contains(&tls::pretty(&a)) && changed.contains(&tls::pretty(&b)));
        let e = CertChanged { pinned: a.clone(), presented: b.clone() };
        assert!(e.to_string().contains("certificate changed"));
        let any: anyhow::Error = anyhow::Error::new(e);
        assert!(any.downcast_ref::<CertChanged>().is_some(), "CLI can detect it");
    }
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
/// power). They are only ever sent inside TLS: on the unencrypted video link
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
    )
}

#[cfg(test)]
mod plain_link_tests {
    use super::*;

    #[test]
    fn nothing_that_controls_the_source_is_sent_unencrypted() {
        for c in [Control::KvmTake, Control::KvmKeysUp, Control::KvmText { text: "secret".into() }] {
            assert!(control_only_over_tls(&c), "{}", c.to_json());
        }
        assert!(!control_only_over_tls(&Control::RequestKeyframe), "video housekeeping still works");
    }
}
