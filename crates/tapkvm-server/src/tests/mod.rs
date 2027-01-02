//! In-process integration tests for the server (`cargo test -p tapkvm-server`).
//!
//! * `api`: REST API through the real axum router (auth, CSRF, elevation,
//!   TOTP, users, pairing, devices, settings, audit)
//! * `stream`: the viewer WebSocket over a real TCP listener
//! * `supervisor`: the input supervisor with a scripted fake `gst-launch-1.0`
//!
//! Everything runs against an in-memory database with netd disabled, so the
//! tests need no root, network, GStreamer or hardware.

mod access;
mod admin_cli;
mod api;
mod api_more;
mod api_settings;
mod api_system;
mod api_tunnel;
pub(crate) mod background;
mod consistency;
/// Everything that deletes, revokes or resets something.
mod deletes;
mod golden;
mod ha;
/// Fixes from the 1.2.0 audit (D175).
mod hardening;
mod help_text;
mod households;
mod interactions;
mod jobs;
pub(crate) mod js;
mod kvm;
mod lifecycle;
mod netd_extra;
/// The bell: tasks and alerts by permission (D161).
mod notices;
mod ops;
pub(crate) mod perms;
mod pipelines;
mod plain;
mod portal_src;
mod protocols;
mod real_colours;
mod second_stream;
mod shells;
mod soc2;
mod stream;
/// Slow links, activity and permission changes during live connections.
mod streams;
mod supervisor;
/// The monthly system updates and the restart after them (D197).
mod system_updates;
mod terminal;
mod tools;
mod upgrade;
mod viewer;

use crate::app::{App, Simulation, SupervisorCmd};
use crate::config::Config;
use crate::{auth, db, events, hub, netctl, quality};
use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Request, StatusCode, header};
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tower::ServiceExt;

/// A password made fresh for each test run. It ends in a letter,
/// so that no test password looks like one with a 6-digit code after it.
fn random_password(role: &str) -> String {
    format!("{role}-{}x", hex::encode(rand::random::<[u8; 12]>()))
}
pub static ADMIN_PW: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| random_password("admin"));
pub static VIEWER_PW: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| random_password("viewer"));

#[test]
fn random_test_passwords_never_end_in_an_authenticator_code() {
    for role in ["admin", "viewer"] {
        for _ in 0..1000 {
            let pw = random_password(role);
            let tail = &pw[pw.len() - 6..];
            assert!(!tail.bytes().all(|b| b.is_ascii_digit()), "{role}: the password ends in 6 digits");
        }
    }
}

/// A complete App with an in-memory DB and no netd. Users: `admin` (admin), `viewer` (viewer).
pub fn test_app_with(cfg: Config) -> (Arc<App>, mpsc::Receiver<SupervisorCmd>) {
    test_app_with_db(cfg, db::Db::open_in_memory().unwrap())
}

/// The same with a given database (one kept in a file, to see what is saved).
pub fn test_app_with_db(cfg: Config, db: db::Db) -> (Arc<App>, mpsc::Receiver<SupervisorCmd>) {
    test_app_with_caps(cfg, db, crate::capabilities::Capabilities::all_present())
}

/// The same with given hardware probes (`Capabilities::in_tree` over a temporary tree).
pub fn test_app_with_caps(
    mut cfg: Config,
    db: db::Db,
    caps: crate::capabilities::Capabilities,
) -> (Arc<App>, mpsc::Receiver<SupervisorCmd>) {
    // The GStreamer of this computer is never part of a unit test.
    if cfg.video.gst_launch == Config::default().video.gst_launch {
        cfg.video.gst_launch = "/nonexistent/gst-launch-1.0".into();
    }
    let db = Arc::new(db);
    // A database opened again (a restart, GC8) has them already.
    if db.user_by_name("admin").unwrap().is_none() {
        db.create_user("admin", &auth::hash_password(ADMIN_PW.as_str()).unwrap(), "admin", "").unwrap();
        db.create_user("viewer", &auth::hash_password(VIEWER_PW.as_str()).unwrap(), "viewer", "").unwrap();
    }
    let src = quality::SourceMode { width: cfg.video.width, height: cfg.video.height, fps: cfg.video.fps };
    let qc = quality::QualityController::new(
        quality::QualityConfig { budget_kbps: cfg.quality.budget_kbps, ..Default::default() },
        quality::ladder(src, 30),
        Instant::now(),
    );
    let (sup_tx, sup_rx) = mpsc::channel(16);
    let app = Arc::new(App {
        name: std::sync::RwLock::new("test".into()),
        netd: netctl::NetdClient::new(&cfg.network.netd_socket),
        sessions: auth::Sessions::new(db.clone()),
        seen: Mutex::new(Default::default()),
        db,
        hub: hub::Hub::new(None),
        events: events::EventLog::new(),
        quality: Mutex::new(qc),
        input: Mutex::new(Default::default()),
        audio: Mutex::new(Default::default()),
        sup_tx,
        login_ip: auth::RateLimiter::new(20, Duration::from_secs(600)),
        login_user: auth::RateLimiter::new(10, Duration::from_secs(600)),
        login_known: Default::default(),
        password_checks: tokio::sync::Semaphore::new(2),
        totp_limit: auth::RateLimiter::new(5, Duration::from_secs(600)),
        tls_fingerprint: "ab".repeat(32),
        started: Instant::now(),
        sim: Simulation::default(),
        netd_seq: Default::default(),
        wifi: Mutex::new(Value::Null),
        storage: Mutex::new(Default::default()),
        recorder: Default::default(),
        caps,
        encoders: Default::default(),
        ha: Default::default(),
        kvm: Default::default(),
        clock: Default::default(),
        addresses: Default::default(),
        os_updates: Default::default(),
        backup_running: Default::default(),
        cfg,
    });
    (app, sup_rx)
}

pub fn test_app() -> (Arc<App>, mpsc::Receiver<SupervisorCmd>) {
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    test_app_with(cfg)
}

/// HTTP client for the in-process router (one fake source address).
pub struct Http {
    app: Arc<App>,
    ip: SocketAddr,
    pub cookie: Option<String>,
    pub csrf: Option<String>,
    pub bearer: Option<String>,
}

pub struct Resp {
    pub status: StatusCode,
    pub json: Value,
    pub set_cookie: Option<String>,
    pub body: Vec<u8>,
    pub headers: axum::http::HeaderMap,
}

impl Resp {
    /// A response header as text ("" when absent).
    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
    }
}

impl Http {
    pub fn new(app: &Arc<App>) -> Self {
        Self { app: app.clone(), ip: "10.1.2.3:4000".parse().unwrap(), cookie: None, csrf: None, bearer: None }
    }

    pub fn from_ip(app: &Arc<App>, ip: &str) -> Self {
        Self { ip: format!("{ip}:4000").parse().unwrap(), ..Self::new(app) }
    }

    pub async fn req(&self, method: &str, path: &str, body: Option<Value>) -> Resp {
        self.req_with(method, path, body, &[]).await
    }

    /// GET with extra request headers (`Range`, …).
    pub async fn get_with(&self, path: &str, headers: &[(&str, &str)]) -> Resp {
        self.req_with("GET", path, None, headers).await
    }

    pub async fn req_with(&self, method: &str, path: &str, body: Option<Value>, headers: &[(&str, &str)]) -> Resp {
        let mut b = Request::builder().method(method).uri(path);
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        if let Some(c) = &self.cookie {
            b = b.header(header::COOKIE, format!("tapkvm_session={c}"));
        }
        if let Some(c) = &self.csrf {
            b = b.header("x-csrf-token", c);
        }
        if let Some(t) = &self.bearer {
            b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let req = match body {
            Some(v) => b.header(header::CONTENT_TYPE, "application/json").body(Body::from(v.to_string())).unwrap(),
            None => b.body(Body::empty()).unwrap(),
        };
        let router = crate::api::router(self.app.clone()).layer(MockConnectInfo(self.ip));
        let resp = router.oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let set_cookie = resp.headers().get(header::SET_COOKIE).map(|v| v.to_str().unwrap().to_string());
        let body = axum::body::to_bytes(resp.into_body(), 64 << 20).await.unwrap().to_vec();
        let json = serde_json::from_slice(&body).unwrap_or(Value::Null);
        Resp { status, json, set_cookie, body, headers }
    }

    /// POST a raw body (`application/octet-stream`), as the page sends file
    /// uploads.
    pub async fn post_raw(&self, path: &str, bytes: &[u8]) -> Resp {
        let mut b = Request::builder().method("POST").uri(path);
        if let Some(c) = &self.cookie {
            b = b.header(header::COOKIE, format!("tapkvm_session={c}"));
        }
        if let Some(c) = &self.csrf {
            b = b.header("x-csrf-token", c);
        }
        let req = b
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, bytes.len())
            .body(Body::from(bytes.to_vec()))
            .unwrap();
        let router = crate::api::router(self.app.clone()).layer(MockConnectInfo(self.ip));
        let resp = router.oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let body = axum::body::to_bytes(resp.into_body(), 64 << 20).await.unwrap().to_vec();
        let json = serde_json::from_slice(&body).unwrap_or(Value::Null);
        Resp { status, json, set_cookie: None, body, headers }
    }

    pub async fn get(&self, path: &str) -> Resp {
        self.req("GET", path, None).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Resp {
        self.req("POST", path, Some(body)).await
    }

    /// Web login; stores cookie + CSRF on success.
    pub async fn login_web(&mut self, user: &str, pw: &str, totp: Option<&str>) -> Resp {
        let mut body = serde_json::json!({ "username": user, "password": pw });
        if let Some(t) = totp {
            body["totp"] = t.into();
        }
        let r = self.post("/api/login", body).await;
        if r.status == StatusCode::OK {
            let c = r.set_cookie.clone().unwrap();
            self.cookie = Some(c.split(';').next().unwrap().trim_start_matches("tapkvm_session=").to_string());
            self.csrf = r.json["csrf"].as_str().map(String::from);
        }
        r
    }

    /// App (device) login; stores the bearer token.
    pub async fn login_device(&mut self, user: &str, pw: &str, device: &str) -> Resp {
        let r = self
            .post("/api/login", serde_json::json!({ "username": user, "password": pw, "device": { "name": device, "platform": "linux" } }))
            .await;
        if r.status == StatusCode::OK {
            self.bearer = r.json["token"].as_str().map(String::from);
        }
        r
    }
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

/// A fake root helper (`tapkvm-server netd`) on a temporary Unix socket: records
/// every request (as JSON) and answers with `respond`. Lets in-process tests
/// cover paths that need root on a real Pi (clock, backups, Wi-Fi, restarts).
pub struct FakeNetd {
    pub path: std::path::PathBuf,
    pub requests: Arc<Mutex<Vec<Value>>>,
}

impl FakeNetd {
    pub fn start(name: &str, respond: impl Fn(&Value) -> crate::netctl::NetdResponse + Send + Sync + 'static) -> Self {
        Self::start_streaming(name, move |v| (respond(v), Vec::new()))
    }

    /// The same, with bytes sent after the answer line (streamed downloads).
    pub fn start_streaming(name: &str, respond: impl Fn(&Value) -> (crate::netctl::NetdResponse, Vec<u8>) + Send + Sync + 'static) -> Self {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let dir = crate::testtmp::dir(&format!("fn-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("n.sock");
        let l = tokio::net::UnixListener::bind(&path).unwrap();
        let requests: Arc<Mutex<Vec<Value>>> = Default::default();
        let (reqs, respond) = (requests.clone(), Arc::new(respond));
        tokio::spawn(async move {
            while let Ok((sock, _)) = l.accept().await {
                let (reqs, respond) = (reqs.clone(), respond.clone());
                tokio::spawn(async move {
                    let (r, mut w) = sock.into_split();
                    let mut line = String::new();
                    if BufReader::new(r).read_line(&mut line).await.is_err() {
                        return;
                    }
                    let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                    // On a thread of its own: an answer that waits must not hold a
                    // thread of the test's runtime, or the test itself can stop.
                    let ask = v.clone();
                    let Ok((resp, bytes)) = tokio::task::spawn_blocking(move || respond(&ask)).await else { return };
                    reqs.lock().unwrap().push(v);
                    let mut out = serde_json::to_string(&resp).unwrap();
                    out.push('\n');
                    let _ = w.write_all(out.as_bytes()).await;
                    let _ = w.write_all(&bytes).await;
                });
            }
        });
        Self { path, requests }
    }

    /// Requests with this `cmd`.
    pub fn sent(&self, cmd: &str) -> Vec<Value> {
        self.requests.lock().unwrap().iter().filter(|r| r["cmd"] == cmd).cloned().collect()
    }
}

/// App wired to a fake netd, with a private data dir.
pub fn test_app_netd(name: &str, netd: &FakeNetd) -> (Arc<App>, mpsc::Receiver<SupervisorCmd>, std::path::PathBuf) {
    let dir = crate::testtmp::dir(&format!("appn-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket = netd.path.to_string_lossy().into_owned();
    cfg.server.data_dir = dir.clone();
    let (app, rx) = test_app_with(cfg);
    (app, rx, dir)
}

/// Poll until `f` is true (async tests).
pub async fn eventually(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out after {secs}s waiting for: {what}");
}

/// Only one button press at a time is right for a box, and all tests are one program: the tests
/// that press a button take turns.
pub(crate) static POWER_BUTTON: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
