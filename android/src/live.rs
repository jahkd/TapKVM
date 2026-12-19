//! A real box, from the Android build: sign in (`POST /api/login`, the
//! certificate pinned), then the stream WebSocket (docs/PROTOCOL.md §3), with
//! H.264 decoded by openh264 into RGBA for the picture. A preview: the real app
//! uses the desktop's `net::run_stream` and decoder thread instead.
//!
//! The device token lives in memory only; it is never logged or saved.

use super::tls;
use futures_util::{SinkExt, StreamExt};
use std::sync::mpsc as smpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapkvm_proto::{FrameHeader, MediaKind, flags};
use tokio_tungstenite::tungstenite::Message;

pub type Slot<T> = Arc<Mutex<Option<Result<T, String>>>>;

fn host_port(address: &str) -> String {
    if address.contains(':') && !address.starts_with('[') { address.to_string() } else { format!("{address}:443") }
}

/// Sign in as an app (a device on the box); returns the device token.
pub fn sign_in(address: &str, fp: &str, user: &str, password: &str, totp: &str) -> Result<String, String> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    rt.block_on(async {
        let (cfg, _) = tls::client_config(Some(fp));
        let c = reqwest::Client::builder()
            .tls_backend_preconfigured((*cfg).clone())
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| e.to_string())?;
        let mut body = serde_json::json!({
            "username": user,
            "password": password,
            "device": { "name": "Android (TapKVM preview)", "platform": "android" },
        });
        if !totp.trim().is_empty() {
            body["totp"] = totp.trim().into();
        }
        let r = c.post(format!("https://{}/api/login", host_port(address))).json(&body).send().await.map_err(|e| format!("{e:#}"))?;
        let status = r.status();
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        if !status.is_success() {
            let code = v["code"].as_str().unwrap_or("");
            return Err(match code {
                "totp_required" => "This account needs the authenticator code.".into(),
                "totp_invalid" => "Wrong or already used authenticator code.".into(),
                _ => format!("{} ({status})", v["error"].as_str().unwrap_or("sign-in refused")),
            });
        }
        log::info!("tapkvm-android: signed in as {} (role {})", v["user"].as_str().unwrap_or("?"), v["role"].as_str().unwrap_or("?"));
        v["token"].as_str().map(str::to_string).ok_or_else(|| "no token in the answer".into())
    })
}

/// What the stream has shown so far.
#[derive(Default, Clone, Debug)]
pub struct Stats {
    pub state: String,
    pub server: String,
    pub role: String,
    pub input: String,
    pub video: String,
    pub frames_in: u64,
    pub frames_decoded: u64,
    pub decode_errors: u64,
    pub audio_packets: u64,
    pub bytes: u64,
    pub fps: f32,
    pub started: Option<Instant>,
    pub first_frame_ms: Option<u128>,
    pub kvm: String,
}

pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    pub seq: u64,
}

pub struct Live {
    pub frame: Arc<Mutex<Option<Frame>>>,
    pub stats: Arc<Mutex<Stats>>,
    pub send: tokio::sync::mpsc::UnboundedSender<String>,
}

impl Live {
    /// Send a control message (JSON, e.g. `{"type":"kvm_take"}`).
    pub fn control(&self, json: &str) {
        let _ = self.send.send(json.to_string());
    }
}

pub fn start(address: &str, fp: &str, token: String, repaint: eframe::egui::Context) -> Live {
    let frame = Arc::new(Mutex::new(None::<Frame>));
    let stats = Arc::new(Mutex::new(Stats { state: "Connecting…".into(), started: Some(Instant::now()), ..Default::default() }));
    let (send, mut recv) = tokio::sync::mpsc::unbounded_channel::<String>();
    // Decoder thread: drops frames until the next keyframe when it falls behind.
    let (vtx, vrx) = smpsc::sync_channel::<(bool, bool, Vec<u8>)>(30);
    {
        let (frame, stats, repaint) = (frame.clone(), stats.clone(), repaint.clone());
        std::thread::spawn(move || {
            use openh264::formats::YUVSource;
            let mut dec = match openh264::decoder::Decoder::new() {
                Ok(d) => d,
                Err(e) => {
                    stats.lock().unwrap().state = format!("decoder failed: {e}");
                    return;
                }
            };
            let (mut need_key, mut seq, mut rgba) = (true, 0u64, Vec::new());
            let mut window = (Instant::now(), 0u32);
            while let Ok((key, reset, data)) = vrx.recv() {
                if reset {
                    if let Ok(d) = openh264::decoder::Decoder::new() {
                        dec = d;
                    }
                    need_key = true;
                }
                if need_key && !key {
                    continue;
                }
                need_key = false;
                match dec.decode(&data) {
                    Ok(Some(yuv)) => {
                        let (w, h) = yuv.dimensions();
                        rgba.resize(w * h * 4, 0);
                        yuv.write_rgba8(&mut rgba);
                        seq += 1;
                        *frame.lock().unwrap() = Some(Frame { w, h, rgba: rgba.clone(), seq });
                        let mut s = stats.lock().unwrap();
                        s.frames_decoded += 1;
                        if s.first_frame_ms.is_none() {
                            s.first_frame_ms = s.started.map(|t| t.elapsed().as_millis());
                            log::info!("tapkvm-android: first picture {w}×{h} after {:?} ms", s.first_frame_ms);
                        }
                        window.1 += 1;
                        if window.0.elapsed() >= Duration::from_secs(1) {
                            s.fps = window.1 as f32 / window.0.elapsed().as_secs_f32();
                            window = (Instant::now(), 0);
                        }
                        drop(s);
                        repaint.request_repaint();
                    }
                    Ok(None) => {}
                    Err(_) => {
                        stats.lock().unwrap().decode_errors += 1;
                        need_key = true;
                    }
                }
            }
        });
    }
    let url = format!("wss://{}/api/stream", host_port(address));
    let fp = fp.to_string();
    let st = stats.clone();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(r) => r,
            Err(e) => {
                st.lock().unwrap().state = e.to_string();
                return;
            }
        };
        let r: Result<(), String> = rt.block_on(async {
            let (cfg, _) = tls::client_config(Some(&fp));
            let fut = tokio_tungstenite::connect_async_tls_with_config(url, None, true, Some(tokio_tungstenite::Connector::Rustls(cfg)));
            let (ws, _) = tokio::time::timeout(Duration::from_secs(10), fut).await.map_err(|_| "connect timed out".to_string())?.map_err(|e| e.to_string())?;
            let (mut sink, mut stream) = ws.split();
            let mut last_gen = None;
            loop {
                tokio::select! {
                    m = stream.next() => {
                        let Some(m) = m else { return Err("the box closed the stream".into()) };
                        match m.map_err(|e| e.to_string())? {
                            Message::Text(t) => {
                                let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
                                // The lock is let go before anything is sent (the decoder thread shares it).
                                let reply = {
                                    let mut s = st.lock().unwrap();
                                    match v["type"].as_str().unwrap_or("") {
                                        "hello" => {
                                            s.server = format!("{} {}", v["server_name"].as_str().unwrap_or(""), v["server_version"].as_str().unwrap_or(""));
                                            s.state = "Signing in…".into();
                                            Some(serde_json::json!({"type": "auth", "token": token}).to_string())
                                        }
                                        "auth_ok" => {
                                            s.role = v["role"].as_str().unwrap_or("").into();
                                            s.state = "Connected".into();
                                            log::info!("tapkvm-android: stream auth_ok, role {}", s.role);
                                            None
                                        }
                                        "auth_error" => return Err(format!("sign-in refused: {}", v["reason"].as_str().unwrap_or(""))),
                                        "kicked" => return Err(format!("disconnected by the box: {}", v["reason"].as_str().unwrap_or(""))),
                                        "ping" => Some(serde_json::json!({"type": "pong", "t": v["t"]}).to_string()),
                                        "status" => {
                                            s.input = v["input"].as_str().unwrap_or("").into();
                                            None
                                        }
                                        "config" => {
                                            let c = &v["video"];
                                            if c.is_object() {
                                                s.video = format!("{} {}×{} {} fps {} kbit/s", c["codec"].as_str().unwrap_or(""), c["width"], c["height"], c["fps"], c["bitrate_kbps"]);
                                                log::info!("tapkvm-android: config {}", s.video);
                                            }
                                            None
                                        }
                                        "kvm_state" => {
                                            s.kvm = format!("available {} you {} mode {}", v["available"], v["you"], v["mode"].as_str().unwrap_or(""));
                                            None
                                        }
                                        _ => None,
                                    }
                                };
                                if let Some(r) = reply {
                                    sink.send(Message::Text(r.into())).await.map_err(|e| e.to_string())?;
                                }
                            }
                            Message::Binary(b) => {
                                let Ok((h, payload)) = FrameHeader::decode(&b) else { continue };
                                let mut s = st.lock().unwrap();
                                s.bytes += b.len() as u64;
                                match h.kind {
                                    MediaKind::Video => {
                                        s.frames_in += 1;
                                        drop(s);
                                        let reset = h.flags & flags::DISCONTINUITY != 0 || last_gen.is_some_and(|g| g != h.generation);
                                        last_gen = Some(h.generation);
                                        let _ = vtx.try_send((h.is_keyframe(), reset, payload.to_vec()));
                                    }
                                    MediaKind::Audio => s.audio_packets += 1,
                                }
                            }
                            Message::Close(_) => return Err("the box closed the stream".into()),
                            _ => {}
                        }
                    }
                    out = recv.recv() => {
                        let Some(out) = out else { return Ok(()) };
                        sink.send(Message::Text(out.into())).await.map_err(|e| e.to_string())?;
                    }
                }
            }
        });
        if let Err(e) = r {
            log::info!("tapkvm-android: stream ended: {e}");
            st.lock().unwrap().state = e;
        }
    });
    Live { frame, stats, send }
}
