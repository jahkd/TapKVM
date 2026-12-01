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
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;
use tapkvm_proto::api::{DeviceInfo, LoginRequest, LoginResponse, PairRequest, Platform};
use tapkvm_proto::{Control, FrameHeader, MediaKind};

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
        version: v["version"].as_str().unwrap_or("?").into(),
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
    let body = LoginRequest { username: username.into(), password: password.into(), totp, device: Some(device) };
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
        let reason = match session(&server, &tx, &mut outgoing, &mut stop).await {
            Ok(None) => return, // stopped
            Ok(Some(fatal)) => {
                let _ = tx.send(StreamEvent::Fatal(fatal));
                return;
            }
            Err(e) => format!("{e:#}"),
        };
        if reason.contains("certificate changed") {
            let _ = tx.send(StreamEvent::Fatal(reason));
            return;
        }
        // A connection that lasted a while resets the backoff.
        if started.elapsed() > Duration::from_secs(30) {
            attempt = 1;
        }
        let retry_in = Duration::from_secs((1u64 << attempt.min(4).saturating_sub(1)).min(10));
        let _ = tx.send(StreamEvent::Disconnected { reason, retry_in });
        tokio::select! {
            _ = tokio::time::sleep(retry_in) => {}
            _ = stop.changed() => return,
        }
    }
}

/// One connection. `Ok(None)` = stopped by us, `Ok(Some(msg))` = fatal, `Err` = retry.
async fn session(
    server: &ServerEntry,
    tx: &mpsc::UnboundedSender<StreamEvent>,
    outgoing: &mut mpsc::UnboundedReceiver<Control>,
    stop: &mut watch::Receiver<bool>,
) -> anyhow::Result<Option<String>> {
    let (cfg, _) = tls::client_config(Some(&server.fingerprint));
    let url = format!("wss://{}/api/stream", server.host_port());
    let ws_cfg = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(16 << 20));
    let fut = tokio_tungstenite::connect_async_tls_with_config(url, Some(ws_cfg), true, Some(tokio_tungstenite::Connector::Rustls(cfg)));
    let (ws, _) = tokio::time::timeout(Duration::from_secs(10), fut).await.map_err(|_| anyhow::anyhow!("connect timed out"))??;
    let (mut sink, mut stream) = ws.split();
    let mut authed = false;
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
                        match &c {
                            Control::Hello { .. } => {
                                sink.send(Message::Text(Control::Auth { token: server.token.clone() }.to_json().into())).await?;
                            }
                            Control::AuthOk { user, .. } => {
                                authed = true;
                                let _ = tx.send(StreamEvent::Connected { server_name: server.name.clone(), user: user.clone() });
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
