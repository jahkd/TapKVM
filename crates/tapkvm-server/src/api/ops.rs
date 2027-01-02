//! Operations endpoints (child module of `api`, so it shares its auth guards):
//! recording (G13), Prometheus metrics (G14), custom TLS certificate (G10)
//! and client self-update downloads (G12). Reference: docs/PROTOCOL.md § REST.

use super::{ApiErr, Ip, R, St, attachment, audit, caller, content_length, ip_of, need, need_elev};
use crate::app::App;
use crate::perm::Perm;
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query};
use axum::http::{HeaderMap, Method, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

// ---------------------------------------------------------- capabilities

/// What this machine's hardware can do, probed again now (D142, `crate::capabilities`).
pub async fn capabilities_get(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::DashboardView)?;
    let a = app.clone();
    tokio::task::spawn_blocking(move || a.caps.reprobe_cheap()).await?;
    Ok(Json(app.caps.json()))
}

// ---------------------------------------------------------- accepted risks

/// The risks accepted on this device and kept (D142, `crate::risk`).
pub async fn risk_list(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    Ok(Json(json!({ "accepted": crate::risk::list(&app) })))
}

#[derive(Deserialize)]
pub struct RiskReset {
    code: String,
    #[serde(default)]
    target: String,
}

/// Forget an accepted risk: the action asks again next time.
pub async fn risk_reset(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<RiskReset>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::SettingsManage)?;
    let Some(r) = crate::risk::find(&b.code) else {
        return Err(ApiErr::bad("not a known risk"));
    };
    // The board limit is accepted for one board: without a name, this one.
    let here = (r.code == crate::risk::VIDEO_BOARD_LIMIT).then(crate::boxid::this_board);
    let target = Some(b.target.as_str()).filter(|t| !t.is_empty()).or(here);
    let was = crate::risk::reset(&app, r.code, target);
    if was && r.code == crate::risk::VIDEO_BOARD_LIMIT {
        // The pipeline reads the limit when it starts.
        let _ = app.sup_tx.send(crate::app::SupervisorCmd::Restart).await;
    }
    let what = match target {
        Some(t) => format!("{} {t}", r.code),
        None => r.code.to_string(),
    };
    audit(&app, &a.username, &ip_of(&addr), "risk.reset", &what, if was { "ok" } else { "ok (was not accepted)" });
    Ok(Json(json!({ "ok": true, "was_accepted": was })))
}

// ---------------------------------------------------------------- recording

/// The longest "Stop after" a recording takes (minutes); more is cut to it.
pub const REC_MAX_MINUTES: u32 = 24 * 60;

pub fn recording_dir(app: &App) -> PathBuf {
    match app.db.setting("recording.dir").ok().flatten().filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => {
            let d = crate::app::runtime_dir().join("recordings");
            let _ = std::fs::create_dir_all(&d);
            d
        }
    }
}

pub async fn recording_status(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::Query(page): axum::extract::Query<crate::page::Page>,
) -> R {
    need(&app, &h, &m, Perm::DashboardView)?;
    let dir = recording_dir(&app);
    // A share that stopped answering must not hold a worker (item 4).
    let d = dir.clone();
    let probed = crate::fsprobe::run(&dir, move || (crate::recording::check_dir(&d), crate::recording::list(&d))).await;
    let (usable, list) = match probed {
        Ok((usable, list)) => (usable, list),
        Err(e) => (Err(e), vec![]),
    };
    let (total, rows) = (list.len(), page.of(list.len()));
    let files: Vec<Value> = list[rows.clone()].iter().map(|(n, size, t)| json!({"name": n, "size": size, "modified": t})).collect();
    Ok(Json(json!({
        "status": *app.recorder.status.lock().unwrap(),
        "dir": dir.to_string_lossy(),
        "dir_ok": usable.is_ok(),
        "dir_error": usable.err(),
        "ram_dir": crate::app::runtime_dir().join("recordings").to_string_lossy(),
        "files": files,
        "offset": rows.start,
        "total": total,
    })))
}

#[derive(Deserialize)]
pub struct RecStart {
    dir: Option<String>,
    max_minutes: Option<u32>,
    segment_minutes: Option<u32>,
    /// A cap above the default 100 MB for recordings in memory (accepted risk).
    ram_limit_mb: Option<u64>,
    /// The risk the caller accepts (D142, `crate::risk`).
    risk_ack: Option<String>,
}

pub async fn recording_start(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<RecStart>,
) -> R {
    let a = need(&app, &h, &m, Perm::RecordingManage)?;
    let ip = ip_of(&addr);
    let ack = b.risk_ack.as_deref();
    // Before anything is asked or saved for a start that cannot be.
    if app.recorder.status.lock().unwrap().active {
        return Err(ApiErr::bad("already recording"));
    }
    if app.hub.video_config().is_none() {
        return Err(ApiErr::bad("no video yet: recording starts once the input is streaming"));
    }
    let new_dir = b.dir.as_deref().map(str::trim).filter(|d| !d.is_empty());
    let dir = match new_dir {
        Some(d) => {
            // D97: inside a storage location. Checked, and the wear risk asked,
            // before anything is created: a refused start leaves no folder.
            crate::api::hardware::storage_root(&app, std::path::Path::new(d))?;
            PathBuf::from(d)
        }
        None => recording_dir(&app),
    };
    // A share or drive that isn't mounted is refused before the wear question (P-B6).
    crate::api::hardware::storage_mounted(&dir).await?;
    // So is a folder that exists and can't be used (read-only): accepting the
    // wear risk for it would be asked, saved and audited for nothing. A
    // missing one is checked once it is created below.
    let d = dir.clone();
    if let Some(Err(why)) =
        crate::fsprobe::run(&dir, move || d.exists().then(|| crate::recording::check_dir(&d))).await.map_err(ApiErr::bad)?
    {
        return Err(ApiErr::bad(why));
    }
    let d = dir.clone();
    if let Some(why) = crate::fsprobe::run(&dir, move || crate::recording::wear_risk(&d)).await.map_err(ApiErr::bad)? {
        crate::risk::check(&app, crate::risk::RECORDING_WEAR, Some(&dir.to_string_lossy()), ack, &why, (&a.username, &ip))?;
    }
    let ram_limit = match b.ram_limit_mb.filter(|mb| *mb * 1024 * 1024 > crate::recording::RAM_LIMIT) {
        Some(mb) => {
            // At most half the memory, whatever was accepted.
            let max_mb = (crate::hwprofile::current().ram_mb / 2).max(100);
            if mb > max_mb {
                return Err(ApiErr::bad(format!("at most {max_mb} MB of recordings in memory on this device")));
            }
            let detail = format!("{mb} MB of recordings in memory, of {} MB on this device.", crate::hwprofile::current().ram_mb);
            crate::risk::check(&app, crate::risk::RECORDING_RAM, None, ack, &detail, (&a.username, &ip))?;
            mb * 1024 * 1024
        }
        None => 0,
    };
    if let Some(d) = new_dir {
        // Created for TapKVM if missing.
        crate::api::hardware::prepare_storage_dir(&app, d).await?;
        let p = PathBuf::from(d);
        crate::fsprobe::run(&p.clone(), move || crate::recording::check_dir(&p)).await.map_err(ApiErr::bad)?.map_err(ApiErr::bad)?;
        app.db.set_setting("recording.dir", d)?;
    }
    app.recorder.set_ram_limit(ram_limit);
    let max = b.max_minutes.filter(|m| *m > 0).map(|m| m.min(REC_MAX_MINUTES));
    crate::recording::start(&app, dir.clone(), max, b.segment_minutes.unwrap_or(30).clamp(1, 240)).map_err(ApiErr::bad)?;
    audit(&app, &a.username, &ip, "recording.start", &dir.to_string_lossy(), "ok");
    // `active`: the state the dashboard's button shows next (P-A8).
    Ok(Json(json!({"ok": true, "active": true})))
}

pub async fn recording_stop(axum::extract::State(app): St, h: HeaderMap, m: Method, axum::extract::ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::RecordingManage)?;
    app.recorder.stop();
    audit(&app, &a.username, &ip_of(&addr), "recording.stop", "", "ok");
    Ok(Json(json!({"ok": true, "active": false})))
}

#[derive(Deserialize)]
pub struct NameQ {
    name: String,
}

pub async fn recording_download(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Query(q): Query<NameQ>,
) -> Result<Response, ApiErr> {
    let a = need(&app, &h, &m, Perm::RecordingManage)?;
    let p = crate::recording::file_in(&recording_dir(&app), &q.name).ok_or_else(ApiErr::not_found)?;
    let f = tokio::fs::File::open(&p).await?;
    let len = f.metadata().await?.len();
    audit(&app, &a.username, &ip_of(&addr), "recording.download", &q.name, "ok");
    let mut r = attachment(&q.name, "video/x-matroska", Body::from_stream(tokio_util::io::ReaderStream::new(f)));
    r.headers_mut().insert(header::CONTENT_LENGTH, len.into());
    Ok(r)
}

/// Watch a recording in the browser (item 9): `Range` requests, so the
/// player can seek; also while it is still being written.
pub async fn recording_view(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Query(q): Query<NameQ>,
) -> Result<Response, ApiErr> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let a = need(&app, &h, &m, Perm::RecordingManage)?;
    let p = crate::recording::file_in(&recording_dir(&app), &q.name).ok_or_else(ApiErr::not_found)?;
    let mut f = tokio::fs::File::open(&p).await?;
    let total = f.metadata().await?.len();
    let plan = crate::httprange::parse_range(h.get(header::RANGE).and_then(|v| v.to_str().ok()), total);
    let (offset, len) = match plan {
        crate::httprange::Plan::Full => (0, total),
        crate::httprange::Plan::Part { offset, len } => (offset, len),
        crate::httprange::Plan::Unsatisfiable => (0, 0),
    };
    f.seek(std::io::SeekFrom::Start(offset)).await?;
    audit(&app, &a.username, &ip_of(&addr), "recording.view", &q.name, "ok");
    let body = if len == 0 { Body::empty() } else { Body::from_stream(tokio_util::io::ReaderStream::new(f.take(len))) };
    crate::httprange::head(&q.name, total, plan).body(body).map_err(|e| ApiErr::unavailable(e.to_string()))
}

pub async fn recording_delete(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(q): Json<NameQ>,
) -> R {
    let a = need(&app, &h, &m, Perm::RecordingManage)?;
    let r = if app.recorder.status.lock().unwrap().file.as_deref() == Some(q.name.as_str()) {
        Err(ApiErr::bad("stop the recording first"))
    } else {
        let p = crate::recording::file_in(&recording_dir(&app), &q.name).ok_or_else(ApiErr::not_found)?;
        std::fs::remove_file(p).map_err(ApiErr::from)
    };
    let result = match &r {
        Ok(()) => "ok",
        Err(e) => e.message(),
    };
    audit(&app, &a.username, &ip_of(&addr), "recording.delete", &q.name, result);
    r.map(|()| Json(json!({"ok": true})))
}

// ------------------------------------------------------------------ metrics

/// Prometheus text exposition (format 0.0.4) of the dashboard numbers.
pub fn render_metrics(app: &App, sys: &crate::sysinfo::SysInfo) -> String {
    use std::fmt::Write;
    let mut o = String::with_capacity(4096);
    let mut g = |name: &str, help: &str, kind: &str, samples: &[(String, f64)]| {
        let _ = writeln!(o, "# HELP tapkvm_{name} {help}\n# TYPE tapkvm_{name} {kind}");
        for (labels, v) in samples {
            let _ = writeln!(o, "tapkvm_{name}{labels} {v}");
        }
    };
    let one = |v: f64| vec![(String::new(), v)];
    let st = app.hub.status();
    let input = app.input.lock().unwrap().clone();
    let storage = app.storage.lock().unwrap().clone();
    let q = app.quality.lock().unwrap().level();
    g("up", "1 while the server runs", "gauge", &one(1.0));
    g("uptime_seconds", "Server uptime", "gauge", &one(app.started.elapsed().as_secs() as f64));
    g("viewers", "Connected stream viewers", "gauge", &one(app.hub.viewer_count() as f64));
    let states = ["locked", "unstable", "lost", "starting"];
    let cur = serde_json::to_value(st.input).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    g(
        "input_state",
        "HDMI input state (1 = current)",
        "gauge",
        &states.iter().map(|s| (format!("{{state=\"{s}\"}}"), if cur == *s { 1.0 } else { 0.0 })).collect::<Vec<_>>(),
    );
    g("input_hint", "1 while a diagnosis hint (no signal / HDCP / mode) is shown", "gauge", &one(input.hint.is_some() as u8 as f64));
    g("light_stream", "1 while the second, lighter stream runs", "gauge", &one(input.light.is_some() as u8 as f64));
    g("light_fps", "Frames per second delivered by the encoder of the light stream", "gauge", &one(input.light_fps as f64));
    g("input_fps", "Frames per second delivered by the encoder", "gauge", &one(input.delivered_fps as f64));
    g("pipeline_restarts_total", "Video pipeline starts", "counter", &one(input.restarts as f64));
    g("input_failures", "Consecutive input failures", "gauge", &one(input.failures as f64));
    g("quality_level", "Quality ladder level (0 = best)", "gauge", &one(q as f64));
    g("quality_auto", "1 when quality is automatic", "gauge", &one(st.auto_quality as u8 as f64));
    g("output_bitrate_kbps", "Target encoder bitrate", "gauge", &one(input.output.map(|o| o.3 as f64).unwrap_or(0.0)));
    let audio_active = serde_json::to_value(st.audio).ok().and_then(|v| v.as_str().map(|s| s == "active")).unwrap_or(false);
    g("audio_active", "1 when HDMI audio is streaming", "gauge", &one(audio_active as u8 as f64));
    g("frames_total", "Video frames published", "counter", &one(app.hub.frames.load(std::sync::atomic::Ordering::Relaxed) as f64));
    g("sent_bytes_total", "Bytes sent to viewers", "counter", &one(app.hub.total_sent() as f64));
    g("web_sessions", "Signed-in admin web sessions", "gauge", &one(app.sessions.active_web_sessions() as f64));
    g("db_flushes_total", "Verified database flushes", "counter", &one(storage.flushes as f64));
    g("db_flush_error", "1 if the last flush failed", "gauge", &one(storage.last_error.is_some() as u8 as f64));
    g("db_last_flush_timestamp_seconds", "Unix time of the last flush", "gauge", &one(storage.last_flush.unwrap_or(0) as f64));
    let clock = crate::clock::status_for(&app.clock);
    g("clock_ok", "1 when the clock is plausible and synchronised (or unknown)", "gauge", &one(clock.warning.is_none() as u8 as f64));
    let rec = app.recorder.status.lock().unwrap().clone();
    g("recording", "1 while recording", "gauge", &one(rec.active as u8 as f64));
    g("recording_bytes", "Bytes written by the current/last recording", "gauge", &one(rec.bytes as f64));
    if let Ok((w, e)) = app.db.event_counts(crate::events::now_ms() - 86_400_000) {
        g(
            "events_24h",
            "Log events in the last 24 h",
            "gauge",
            &[("{level=\"warn\"}".into(), w as f64), ("{level=\"error\"}".into(), e as f64)],
        );
    }
    if let Some(c) = sys.cpu_percent {
        g("cpu_percent", "CPU use", "gauge", &one(c as f64));
    }
    if let Some(t) = sys.temp_c {
        g("temperature_celsius", "SoC temperature", "gauge", &one(t as f64));
    }
    if let (Some(u), Some(t)) = (sys.mem_used_mb, sys.mem_total_mb) {
        g("memory_used_bytes", "Memory in use", "gauge", &one(u as f64 * 1_048_576.0));
        g("memory_total_bytes", "Memory installed", "gauge", &one(t as f64 * 1_048_576.0));
    }
    if sys.throttled.is_some() {
        let now = crate::monitor::current_power_flags(&sys.throttled_flags);
        g("power_problem", "1 while under-voltage/throttling is active", "gauge", &one(!now.is_empty() as u8 as f64));
    }
    if let Some(s) = sys.wifi_signal_dbm {
        g("wifi_signal_dbm", "Wi-Fi signal strength", "gauge", &one(s as f64));
    }
    o
}

fn metrics_token_ok(app: &App, h: &HeaderMap) -> bool {
    let Some(t) = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")) else {
        return false;
    };
    let want = app.db.setting("metrics.token_hash").ok().flatten().unwrap_or_default();
    !want.is_empty() && crate::auth::token_hash(t.trim()) == want
}

/// `GET /metrics`: a metrics bearer token (from the GUI) or an admin session.
pub async fn metrics(axum::extract::State(app): St, h: HeaderMap, m: Method) -> Result<Response, ApiErr> {
    if !metrics_token_ok(&app, &h) {
        need(&app, &h, &m, Perm::SettingsView)?;
    }
    let sys = crate::sysinfo::collect(&app.cfg.network.wifi_iface).await;
    Ok(([(header::CONTENT_TYPE, "text/plain; version=0.0.4; charset=utf-8")], render_metrics(&app, &sys)).into_response())
}

#[derive(Deserialize)]
pub struct MetricsTok {
    #[serde(default)]
    disable: bool,
}

/// New scrape token (shown once; only its hash is stored), or disable token access.
pub async fn metrics_token(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<MetricsTok>,
) -> R {
    let a = need(&app, &h, &m, Perm::SecurityManage)?;
    if b.disable {
        app.db.set_setting("metrics.token_hash", "")?;
        audit(&app, &a.username, &ip_of(&addr), "metrics.token.disable", "", "ok");
        return Ok(Json(json!({"ok": true})));
    }
    let t = crate::auth::new_token();
    app.db.set_setting("metrics.token_hash", &crate::auth::token_hash(&t))?;
    audit(&app, &a.username, &ip_of(&addr), "metrics.token.create", "", "ok");
    Ok(Json(json!({ "token": t })))
}

// --------------------------------------------------------------------- TLS

#[derive(Deserialize)]
pub struct TlsUpload {
    cert_pem: String,
    key_pem: String,
}

async fn restart_soon(app: &Arc<App>) -> bool {
    if !app.netd.enabled() {
        return false;
    }
    let app = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let _ = app.netd.request(&crate::netctl::NetdRequest::RestartServer).await;
    });
    true
}

/// Use an admin-provided certificate (e.g. Tailscale / own CA). Elevated.
/// Clients pinned to the old fingerprint must re-trust the server.
pub async fn tls_upload(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<TlsUpload>,
) -> R {
    let a = need(&app, &h, &m, Perm::SecurityManage)?;
    if b.cert_pem.len() > 64 * 1024 || b.key_pem.len() > 16 * 1024 {
        return Err(ApiErr::bad("certificate or key too large"));
    }
    let fp = crate::tls::install_custom(&app.cfg.server.data_dir, &b.cert_pem, &b.key_pem).map_err(|e| ApiErr::bad(format!("{e:#}")))?;
    audit(&app, &a.username, &ip_of(&addr), "tls.install", &crate::tls::pretty(&fp), "ok");
    let restarting = restart_soon(&app).await;
    Ok(Json(json!({ "fingerprint": crate::tls::pretty(&fp), "restarting": restarting })))
}

pub async fn tls_self_signed(axum::extract::State(app): St, h: HeaderMap, m: Method, axum::extract::ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SecurityManage)?;
    // A new self-signed certificate would break the pin of every app for nothing.
    if !crate::tls::is_custom(&app.cfg.server.data_dir) {
        return Err(ApiErr::bad("this box already uses its self-signed certificate"));
    }
    let fp =
        crate::tls::revert_self_signed(&app.cfg.server.data_dir, &crate::config::hostname()).map_err(|e| ApiErr::bad(format!("{e:#}")))?;
    audit(&app, &a.username, &ip_of(&addr), "tls.self_signed", &crate::tls::pretty(&fp), "ok");
    let restarting = restart_soon(&app).await;
    Ok(Json(json!({ "fingerprint": crate::tls::pretty(&fp), "restarting": restarting })))
}

// -------------------------------------------------------------- clock (D40)

pub async fn clock_get(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let st = crate::timefix::TimeSettings::load(&app);
    Ok(Json(json!({
        "status": crate::clock::status_for(&app.clock),
        "https_enabled": st.https_enabled,
        "https_sources": st.https_sources,
        "ntp_servers": st.ntp_servers,
        "browser_fix": st.browser_fix,
        "last_good": app.db.setting("clock.last_good")?.and_then(|v| v.parse::<i64>().ok()),
    })))
}

#[derive(Deserialize)]
pub struct ClockSettings {
    https_enabled: Option<bool>,
    https_sources: Option<Vec<String>>,
    ntp_servers: Option<Vec<String>>,
    browser_fix: Option<bool>,
}

/// Time sources. Elevated: they decide what the clock (and so TOTP) trusts.
pub async fn clock_settings(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<ClockSettings>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::SettingsManage)?;
    let mut changed = vec![];
    if let Some(v) = b.https_enabled {
        app.db.set_setting("clock.https_enabled", if v { "1" } else { "0" })?;
        changed.push(format!("https_enabled={v}"));
    }
    if let Some(v) = b.browser_fix {
        app.db.set_setting("clock.browser_fix", if v { "1" } else { "0" })?;
        changed.push(format!("browser_fix={v}"));
    }
    if let Some(l) = b.https_sources {
        let l = crate::lists::urls(l);
        if let Some(bad) = l.iter().find(|u| !crate::timefix::valid_source(u)) {
            return Err(ApiErr::bad(format!("not an https:// URL: {bad}")));
        }
        if l.len() > 6 {
            return Err(ApiErr::bad("at most 6 HTTPS time sources"));
        }
        app.db.set_setting("clock.https_sources", &l.join(","))?;
        changed.push(format!("https_sources={}", crate::config_schema::shown("clock.https_sources", &l.join(","))));
    }
    if let Some(l) = b.ntp_servers {
        let l = crate::lists::hosts(l);
        if let Some(bad) = l.iter().find(|s| !crate::netd_time::valid_server(s)) {
            return Err(ApiErr::bad(format!("not a host name or IP: {bad}")));
        }
        if l.len() > 10 {
            return Err(ApiErr::bad("at most 10 NTP servers"));
        }
        app.db.set_setting("clock.ntp_servers", &l.join(","))?;
        changed.push(format!("ntp_servers={}", l.join(",")));
        if app.netd.enabled() {
            let _ = crate::timefix::push_ntp(&app, false).await;
        }
    }
    audit(&app, &a.username, &ip_of(&addr), "clock.settings", &changed.join(", "), "ok");
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct ClockSet {
    client_time_ms: i64,
}

/// "Set clock from this browser" (elevated). Refused while NTP keeps the clock.
pub async fn clock_set(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<ClockSet>,
) -> R {
    let recv = crate::events::now_ms();
    let a = need_elev(&app, &h, &m, Perm::SettingsManage)?;
    let target = b.client_time_ms + (crate::events::now_ms() - recv);
    let r = crate::timefix::apply(&app, target, &format!("admin browser ({})", a.username), &a.username, &ip_of(&addr), true).await;
    r.map(|d| Json(json!({ "delta_ms": d }))).map_err(ApiErr::bad)
}

/// "Sync now": refresh NTP servers and try HTTPS time once.
pub async fn clock_sync(axum::extract::State(app): St, h: HeaderMap, m: Method, axum::extract::ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SettingsManage)?;
    // Who asked, even when nothing needed correcting (corrections are audited as clock.set).
    audit(&app, &a.username, &ip_of(&addr), "clock.sync", "NTP and HTTPS time", "ok");
    let ntp = if app.netd.enabled() {
        crate::timefix::push_ntp(&app, true).await.unwrap_or_else(|e| json!({ "error": e }))
    } else {
        json!({ "error": "system helper (netd) not running" })
    };
    let https = if app.clock.kernel_synced() == Some(true) {
        json!({ "skipped": "already synchronised by NTP" })
    } else if app.netd.enabled() {
        crate::timefix::try_https(&app).await
    } else {
        json!({ "skipped": "system helper (netd) not running" })
    };
    Ok(Json(json!({ "ntp": ntp, "https": https, "status": crate::clock::status_for(&app.clock) })))
}

// ----------------------------------------------------------- client updates

/// A parsed `x.y.z[-pre][+build]` version, ordered by SemVer precedence
/// (numeric pre-release identifiers compare numerically: rc.9 < rc.10; a
/// release is newer than its pre-releases). Same rules as the client.
#[derive(Debug, PartialEq, Eq)]
pub struct Version {
    core: (u64, u64, u64),
    pre: Vec<String>,
}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        self.core.cmp(&o.core).then_with(|| match (self.pre.is_empty(), o.pre.is_empty()) {
            (true, true) => Equal,
            (true, false) => Greater,
            (false, true) => Less,
            (false, false) => {
                for (a, b) in self.pre.iter().zip(&o.pre) {
                    let c = match (a.parse::<u64>(), b.parse::<u64>()) {
                        (Ok(x), Ok(y)) => x.cmp(&y),
                        (Ok(_), Err(_)) => Less,
                        (Err(_), Ok(_)) => Greater,
                        _ => a.cmp(b),
                    };
                    if c != Equal {
                        return c;
                    }
                }
                self.pre.len().cmp(&o.pre.len())
            }
        })
    }
}

pub fn version_key(v: &str) -> Option<Version> {
    let v = v.trim().trim_start_matches('v');
    let v = v.split('+').next().unwrap_or(v);
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, p.split('.').map(String::from).collect::<Vec<_>>()),
        None => (v, vec![]),
    };
    if pre.iter().any(|p| p.is_empty()) {
        return None;
    }
    let mut it = core.split('.').map(|p| p.parse::<u64>());
    let (a, b, c) = (it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?);
    if it.next().is_some() {
        return None;
    }
    Some(Version { core: (a, b, c), pre })
}

pub fn valid_platform(p: &str) -> bool {
    let parts: Vec<&str> = p.split('-').collect();
    let ok_os = |s: &str| ["linux", "macos", "windows"].contains(&s);
    let ok_arch = |s: &str| ["x86_64", "aarch64", "armv6", "armv7", "riscv64", "arm"].contains(&s);
    match parts.as_slice() {
        [os, arch] => ok_os(os) && ok_arch(arch),
        [os, arch, "headless"] => ok_os(os) && ok_arch(arch),
        // D153: the Linux client linked for glibc 2.17, for older systems.
        ["linux", arch, "compat"] => ["x86_64", "aarch64", "armv7"].contains(arch),
        _ => false,
    }
}

/// Published binary for a platform: `<data_dir>/clients/<platform>/tapkvm-client[.exe]`
/// (on 32-bit ARM, an ARMv6 build too), plus its version. macOS is `macos-aarch64`
/// only (D147: no universal build to fall back to).
pub fn find_build(app: &App, platform: &str) -> Option<(PathBuf, String)> {
    if !valid_platform(platform) {
        return None;
    }
    let root = app.cfg.server.data_dir.join("clients");
    let mut cands = vec![platform.to_string()];
    cands.extend(arm_fallbacks(platform));
    for c in cands {
        let d = root.join(&c);
        for exe in ["tapkvm-client", "tapkvm-client.exe"] {
            let p = d.join(exe);
            if p.is_file() {
                // No version, no offer (D190): the version of the box says nothing about a client.
                let ver = std::fs::read_to_string(d.join("VERSION")).ok().map(|v| v.trim().to_string());
                if let Some(ver) = ver.filter(|v| version_key(v).is_some()) {
                    return Some((p, ver));
                }
            }
        }
    }
    None
}

fn sha256_file(p: &std::path::Path) -> std::io::Result<(String, u64)> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut n_total = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        n_total += n as u64;
        h.update(&buf[..n]);
    }
    Ok((hex::encode(h.finalize()), n_total))
}

#[derive(Deserialize)]
pub struct UpdQ {
    platform: String,
    version: String,
}

/// Any signed-in client: is a newer build published for my platform?
pub async fn client_update(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Query(q): Query<UpdQ>,
) -> R {
    let (s, _) = caller(&app, &h, &m)?;
    let mine = version_key(&q.version).ok_or_else(|| ApiErr::bad("version must be x.y.z"))?;
    if valid_platform(&q.platform) {
        note_viewer_version(&app, &s.username, &addr.ip().to_string(), &q.platform, &q.version);
    }
    // Nothing newer kept for it: a viewer older than the newest client release
    // makes the box fetch that one from GitHub (offered next time, D179).
    let fetching = |local: Option<&str>| {
        let root = app.cfg.server.data_dir.join("clients");
        valid_platform(&q.platform) && crate::viewer_builds::fetch_later(&app, &root, &q.platform, local, &q.version)
    };
    let Some((path, ver)) = find_build(&app, &q.platform) else {
        return Ok(Json(if fetching(None) { json!({ "available": false, "fetching": true }) } else { json!({ "available": false }) }));
    };
    if version_key(&ver).is_none_or(|v| v <= mine) {
        let mut r = json!({ "available": false, "version": ver });
        if fetching(Some(&ver)) {
            r["fetching"] = json!(true);
        }
        return Ok(Json(r));
    }
    let p2 = path.clone();
    let (sha, size) = tokio::task::spawn_blocking(move || sha256_file(&p2)).await??;
    Ok(Json(json!({
        "available": true, "version": ver, "size": size, "sha256": sha,
        "url": format!("/api/client/download/{}", q.platform),
    })))
}

pub async fn client_download(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Path(platform): Path<String>,
) -> Result<Response, ApiErr> {
    let (s, _) = caller(&app, &h, &m)?;
    let (path, ver) = find_build(&app, &platform).ok_or_else(ApiErr::not_found)?;
    let f = tokio::fs::File::open(&path).await?;
    let len = f.metadata().await?.len();
    audit(&app, &s.username, &addr.ip().to_string(), "update.viewer_download", &format!("{ver} ({platform})"), "ok");
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "tapkvm-client".into());
    let mut r = attachment(&name, "application/octet-stream", Body::from_stream(tokio_util::io::ReaderStream::new(f)));
    r.headers_mut().insert(header::CONTENT_LENGTH, len.into());
    // The build kept here can be older than the newest release. That one comes for the next check, and
    // only now: the client compares this download with the checksum it was offered (the open file stays
    // this build when the new one takes its name).
    crate::viewer_builds::fetch_later(&app, &app.cfg.server.data_dir.join("clients"), &platform, Some(&ver), &ver);
    Ok(r)
}

/// The version each viewer account last reported per platform, per database
/// (a test runs many). Filled from the audit trail on first use.
type Seen = std::collections::HashMap<(String, String, String), String>;
static VIEWER_VERSIONS: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);

/// 1.0.15: a viewer's reported version goes into the audit trail when it
/// changes (`update.viewer_version`, "updated from x.y.z"), not on every check.
fn note_viewer_version(app: &App, user: &str, ip: &str, platform: &str, version: &str) {
    let key = (app.cfg.server.data_dir.to_string_lossy().into_owned(), user.to_string(), platform.to_string());
    let mut g = VIEWER_VERSIONS.lock().unwrap();
    let seen = g.get_or_insert_with(Default::default);
    let known = seen.get(&key).cloned().or_else(|| {
        let prefix = format!("{platform}: ");
        let rows = app.db.audit_list(0, None, "update.viewer_version").ok()?;
        rows.into_iter()
            .find(|r| r.action == "update.viewer_version" && r.actor == user && r.target.starts_with(&prefix))
            // Only the version: the audit trail can add the tunnel's mark, and a restore
            // its note, after it.
            .and_then(|r| r.target[prefix.len()..].split(' ').next().map(String::from))
    });
    if known.as_deref() == Some(version) {
        seen.insert(key, version.to_string());
        return;
    }
    let result = match &known {
        None => "ok".to_string(),
        Some(old) if version_key(old).is_some_and(|o| version_key(version).is_some_and(|n| n > o)) => format!("updated from {old}"),
        Some(old) => format!("changed from {old}"),
    };
    seen.insert(key, version.to_string());
    drop(g);
    audit(app, user, ip, "update.viewer_version", &format!("{platform}: {version}"), &result);
}

/// Admin overview of published client builds.
pub async fn client_builds(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let root = app.cfg.server.data_dir.join("clients");
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(&root) {
        for e in rd.flatten() {
            let p = e.file_name().to_string_lossy().into_owned();
            if let Some((path, ver)) = find_build(&app, &p).filter(|_| valid_platform(&p)) {
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                out.push(json!({ "platform": p, "version": ver, "size": size }));
            }
        }
    }
    out.sort_by(|a, b| a["platform"].as_str().cmp(&b["platform"].as_str()));
    Ok(Json(json!({ "dir": root.to_string_lossy(), "builds": out })))
}

// ------------------------------------------------------ Home Assistant (D43)

/// Host name the admin used to reach us (for ready-to-paste RTSP URLs).
fn request_host(h: &HeaderMap, app: &App) -> String {
    let host = h.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    let host = if host.starts_with('[') {
        host.split(']').next().map(|x| format!("{x}]")).unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or("").to_string()
    };
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || ".-[]:".contains(c)) {
        crate::localname::fqdn(&app.server_name())
    } else {
        host
    }
}

pub async fn ha_get(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let s = crate::ha::HaSettings::load(&app);
    let host = request_host(&h, &app);
    let logins: Vec<Value> = app
        .db
        .ha_logins()?
        .into_iter()
        .map(|l| {
            let live = app.ha.active.lock().unwrap().values().filter(|x| **x == l.id).count();
            json!({"id": l.id, "label": l.label, "username": l.username, "created": l.created,
                   "last_used": l.last_used, "last_ip": l.last_ip, "streaming": live})
        })
        .collect();
    Ok(Json(json!({
        "rtsp_enabled": s.rtsp_enabled, "rtsp_port": s.rtsp_port, "rtsp_allow_public": s.rtsp_allow_public,
        "mqtt_enabled": s.mqtt_enabled, "mqtt_host": s.mqtt_host, "mqtt_port": s.mqtt_port, "mqtt_user": s.mqtt_user,
        "mqtt_password_set": !s.mqtt_password.is_empty(), "mqtt_prefix": s.mqtt_prefix, "allow_control": s.allow_control,
        "rtsp_url": format!("rtsp://{host}:{}{}", s.rtsp_port, crate::rtsp::PATH),
        "rtsp_status": *app.ha.rtsp.lock().unwrap(),
        "mqtt_status": *app.ha.mqtt.lock().unwrap(),
        "node_id": crate::ha_mqtt::node_id(&app),
        "logins": logins,
    })))
}

/// Change Home Assistant settings. Elevated: they open a port / send data out.
pub async fn ha_set(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<serde_json::Map<String, Value>>,
) -> R {
    let a = need(&app, &h, &m, Perm::SecurityManage)?;
    let mut writes = vec![];
    // Item 13: removing the saved MQTT password is explicit; empty keeps it.
    let clear_pw = match b.get("clear_mqtt_password") {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(_) => return Err(ApiErr::bad("clear_mqtt_password: expected true or false")),
    };
    if clear_pw && b.get("mqtt_password").and_then(Value::as_str).is_some_and(|p| !p.is_empty()) {
        return Err(ApiErr::bad("give a new MQTT password or remove the saved one, not both"));
    }
    for (k, v) in &b {
        if k == "clear_mqtt_password" || (k == "mqtt_password" && v.as_str() == Some("")) {
            continue;
        }
        if !crate::ha::KEYS.contains(&k.as_str()) {
            return Err(ApiErr::bad(format!("unknown field {k}")));
        }
        let v = match v {
            Value::Bool(x) => x.to_string(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
            _ => return Err(ApiErr::bad(format!("{k}: expected a string, number or boolean"))),
        };
        writes.push((k.clone(), crate::ha::validate(k, &v).map_err(ApiErr::bad)?));
    }
    let pending: Vec<(String, String)> = writes.iter().map(|(k, v)| (format!("ha.{k}"), v.clone())).collect();
    let pending: Vec<(&str, String)> = pending.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    crate::config_schema::check_change(&app, &pending).map_err(ApiErr::bad)?;
    let mut changed = vec![];
    for (k, v) in writes {
        app.db.set_setting(&format!("ha.{k}"), &v)?;
        changed.push(if k == "mqtt_password" { format!("{k}=***") } else { format!("{k}={v}") });
    }
    if clear_pw {
        app.db.set_setting("ha.mqtt_password", "")?;
        changed.push("mqtt_password cleared".into());
    }
    app.ha.notify_changed();
    audit(&app, &a.username, &ip_of(&addr), "ha.change", &changed.join(", "), "ok");
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct HaLoginNew {
    label: String,
}

/// Create a stream-only Home Assistant login. The password is shown once.
pub async fn ha_login_create(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<HaLoginNew>,
) -> R {
    let a = need(&app, &h, &m, Perm::SecurityManage)?;
    let label = b.label.trim();
    if label.is_empty() || label.chars().count() > 64 || label.chars().any(char::is_control) {
        return Err(ApiErr::bad("label: 1–64 printable characters (e.g. \"Home Assistant\")"));
    }
    if app.db.ha_logins()?.len() >= 20 {
        return Err(ApiErr::bad("at most 20 Home Assistant logins"));
    }
    let base = crate::ha::username_from_label(label);
    let mut username = base.clone();
    let mut n = 2;
    while app.db.ha_login_by_username(&username)?.is_some() {
        username = format!("{base}-{n}");
        n += 1;
    }
    let password = crate::ha::new_password();
    let id = app.db.create_ha_login(label, &username, &crate::ha::ha1(&username, &password))?;
    audit(&app, &a.username, &ip_of(&addr), "ha.login.create", &format!("{label} ({username})"), "ok");
    let s = crate::ha::HaSettings::load(&app);
    let host = request_host(&h, &app);
    let with_login = format!("rtsp://{username}:{password}@{host}:{}{}", s.rtsp_port, crate::rtsp::PATH);
    Ok(Json(json!({
        "id": id, "label": label, "username": username, "password": password,
        "rtsp_url": format!("rtsp://{host}:{}{}", s.rtsp_port, crate::rtsp::PATH),
        "rtsp_url_with_login": with_login.clone(),
        // For phones: scan to get the full address (login included) into a player app.
        "qr_svg": super::qr_svg(&with_login),
        "rtsp_enabled": s.rtsp_enabled,
    })))
}

/// Revoke a Home Assistant login: it stops working at once, live streams end.
pub async fn ha_login_delete(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Path(id): Path<i64>,
) -> R {
    let a = need(&app, &h, &m, Perm::SecurityManage)?;
    let label = app
        .db
        .ha_logins()?
        .into_iter()
        .find(|l| l.id == id)
        .map(|l| format!("{} ({})", l.label, l.username))
        .ok_or_else(ApiErr::not_found)?;
    app.db.delete_ha_login(id)?;
    let kicked = crate::ha::kick_logins(&app, Some(id));
    audit(&app, &a.username, &ip_of(&addr), "ha.login.revoke", &label, "ok");
    Ok(Json(json!({"ok": true, "streams_ended": kicked})))
}

// ------------------------------------------------- remote keyboard/mouse (D44)

fn kvm_json(app: &App) -> Value {
    let s = crate::kvm::KvmSettings::load(app);
    let (available, note) = app.kvm.availability(app);
    let c = app.kvm.controller();
    let ports = crate::kvm::serial_ports();
    let board_usb = crate::kvm::board_usb_ports(&ports);
    json!({
        "port_warning": crate::kvm::port_warning(&s, &board_usb, &ports), "board_usb_ports": board_usb,
        "adapter_advice": crate::kvm::adapter_advice(crate::board::current()), "adapter_needed": !crate::board::current().usb_gadget.supported,
        "unconfirmed": s.adapter.is_serial() && app.kvm.unconfirmed(app),
        "enabled": s.enabled, "mouse_mode": s.mode.as_str(), "rel_step": s.rel_step, "rel_scale": s.rel_scale,
        "usb_layout": if s.shape.computer { "computer" } else { "device" }, "split_clicks": s.shape.split,
        "usb_speed": s.usb_speed.as_str(), "usb_power": if s.bus_powered { "bus" } else { "self" }, "usb_ma": s.usb_ma,
        "media": s.media,
        "layout": crate::kvm::typing::layout(app).id, "type_delay_ms": crate::kvm::typing::delay(app).as_millis() as u64,
        "jiggle_secs": app.setting_u32("kvm.jiggle_secs", 0),
        "layouts": crate::kvm::layout::LAYOUTS.iter().map(|l| json!({ "id": l.id, "name": l.name, "missing": l.missing_ascii() })).collect::<Vec<_>>(),
        "adapter": s.adapter.as_str(), "serial_port": s.serial_port, "serial_baud": s.serial_baud,
        "adapters": crate::kvm::Adapter::ALL.map(|a| json!({ "id": a.as_str(), "label": a.label(), "serial": a.is_serial(), "default_baud": a.default_baud() })),
        "ports": ports, "bauds": crate::kvm::adapter::BAUDS, "adapter_info": app.kvm.adapter_info(),
        "available": available, "note": note, "help": app.kvm.help(app), "usb_state": crate::kvm::usb_state(),
        "firmware": app.kvm.firmware_json(),
        "controller": c.map(|c| json!({"user": c.user, "ip": c.ip, "since_s": c.since.elapsed().as_secs()})),
    })
}

pub async fn kvm_get(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    Ok(Json(kvm_json(&app)))
}

// ------------------------------------------------------ virtual media (D74)

/// The virtual USB drive: what is in it, the image library, free space.
pub async fn kvm_media_get(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::KvmMedia)?;
    Ok(Json(crate::kvm::media_json(&app)))
}

#[derive(Deserialize)]
pub struct MediaInsert {
    name: String,
    /// `cdrom` or `disk`; default: CD-ROM for `.iso`, disk otherwise.
    #[serde(default)]
    mode: Option<String>,
    /// Disks only; default true (the source can't change the image).
    #[serde(default)]
    read_only: Option<bool>,
}

/// Insert an image. Elevated: the source can boot from it.
pub async fn kvm_media_insert(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<MediaInsert>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::KvmMedia)?;
    let cdrom = match b.mode.as_deref() {
        None => crate::kvm::media::is_iso(&b.name),
        Some("cdrom") => true,
        Some("disk") => false,
        Some(_) => return Err(ApiErr::bad("mode: cdrom or disk")),
    };
    let read_only = cdrom || b.read_only.unwrap_or(true);
    let what = format!("{} ({}, {})", b.name, if cdrom { "CD-ROM" } else { "disk" }, if read_only { "read-only" } else { "writable" });
    let r = crate::kvm::media_set(&app, Some(b.name.clone()), cdrom, read_only).await;
    audit(&app, &a.username, &ip_of(&addr), "kvm.media_insert", &what, if r.is_ok() { "ok" } else { "failed" });
    r.map_err(ApiErr::bad)?;
    Ok(Json(crate::kvm::media_json(&app)))
}

pub async fn kvm_media_eject(axum::extract::State(app): St, h: HeaderMap, m: Method, axum::extract::ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::KvmMedia)?;
    let r = crate::kvm::media_set(&app, None, false, true).await;
    audit(&app, &a.username, &ip_of(&addr), "kvm.media_eject", "", if r.is_ok() { "ok" } else { "failed" });
    r.map_err(ApiErr::bad)?;
    Ok(Json(crate::kvm::media_json(&app)))
}

#[derive(Deserialize)]
pub struct MediaUploadQ {
    name: String,
    #[serde(default)]
    overwrite: bool,
}

/// The USB device that shows the images (tests can stand in one).
fn gadget_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(d) = TEST_GADGET.with(|t| t.borrow().clone()) {
        return d;
    }
    std::path::Path::new(crate::netd_kvm::GADGET_ROOT).join(crate::netd_kvm::GADGET)
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_GADGET: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Upload an image into the library (the request body is the file).
pub async fn kvm_media_upload(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Query(q): Query<MediaUploadQ>,
    body: Body,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::KvmMedia)?;
    let size = content_length(&h)?;
    let dir = crate::kvm::media::dir(&app.cfg);
    // Replacing the image that is in the drive would change it under the source.
    let gadget = gadget_dir();
    let r = if crate::kvm::media::status(&gadget).1.is_some_and(|i| i.name == q.name) {
        Err("that image is in the drive: eject it first".to_string())
    } else {
        crate::kvm::media::save_upload(&dir, &q.name, size, q.overwrite, body.into_data_stream()).await
    };
    audit(
        &app,
        &a.username,
        &ip_of(&addr),
        "kvm.media_upload",
        &format!("{} ({size} bytes)", q.name),
        if r.is_ok() { "ok" } else { "failed" },
    );
    let n = r.map_err(ApiErr::bad)?;
    Ok(Json(json!({ "uploaded": q.name, "bytes": n })))
}

pub async fn kvm_media_delete(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Path(name): Path<String>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::KvmMedia)?;
    let gadget = gadget_dir();
    let dir = crate::kvm::media::dir(&app.cfg);
    // A name that is no image of the library is a mistake, not a delete.
    let known = crate::kvm::media::valid_name(&name) && dir.join(&name).is_file();
    let r = if crate::kvm::media::status(&gadget).1.is_some_and(|i| i.name == name) {
        Err("that image is in the drive: eject it first".to_string())
    } else {
        crate::kvm::media::delete(&dir, &name)
    };
    if known {
        audit(&app, &a.username, &ip_of(&addr), "kvm.media_delete", &name, r.as_ref().map_or_else(|e| e.as_str(), |()| "ok"));
    }
    r.map_err(ApiErr::bad)?;
    Ok(Json(json!({ "deleted": name })))
}

/// Saved macros (D73). Whoever may control gets the names (to run them);
/// the scripts are only shown to those who may change them.
pub async fn kvm_macros(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    let a = need(&app, &h, &m, Perm::KvmControl)?;
    let full = a.perms.contains(&Perm::SecurityManage);
    let list: Vec<Value> = crate::kvm::typing::macros_of(&app.db)
        .into_iter()
        .map(|x| if full { json!({ "name": x.name, "script": x.script }) } else { json!({ "name": x.name }) })
        .collect();
    Ok(Json(json!({ "macros": list, "can_edit": full, "layout": crate::kvm::typing::layout(&app).id })))
}

#[derive(Deserialize)]
pub struct MacroBody {
    name: String,
    script: String,
}

/// Add or replace a macro. It is checked against the source's layout first.
/// The audit trail gets the name, never the content.
pub async fn kvm_macro_save(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<MacroBody>,
) -> R {
    let a = need(&app, &h, &m, Perm::SecurityManage)?;
    crate::kvm::typing::save_macro(&app.db, crate::kvm::typing::layout(&app), &b.name, &b.script).map_err(ApiErr::bad)?;
    audit(&app, &a.username, &ip_of(&addr), "kvm.macro_save", &b.name, "ok");
    Ok(Json(json!({ "saved": b.name })))
}

pub async fn kvm_macro_delete(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Path(name): Path<String>,
) -> R {
    let a = need(&app, &h, &m, Perm::SecurityManage)?;
    if !crate::kvm::typing::delete_macro(&app.db, &name).map_err(ApiErr::bad)? {
        return Err(ApiErr::bad(format!("no macro called \"{name}\"")));
    }
    audit(&app, &a.username, &ip_of(&addr), "kvm.macro_delete", &name, "ok");
    Ok(Json(json!({ "deleted": name })))
}

/// Is the keyboard/mouse device there, and has the HDMI source recognised it?
/// Asks a serial adapter (D72); for the board's own USB port it reports the
/// USB state. Sends nothing the source would see as input.
pub async fn kvm_test(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SecurityManage)?;
    let s = crate::kvm::KvmSettings::load(&app);
    if !s.adapter.is_serial() {
        let state = crate::kvm::usb_state();
        return Ok(Json(json!({ "ok": state.as_deref() == Some("configured"), "usb_state": state, "adapter": "gadget" })));
    }
    if s.serial_port.is_empty() {
        return Err(ApiErr::bad("choose the adapter's serial port first"));
    }
    let a = app.clone();
    let mut out = tokio::task::spawn_blocking(move || a.kvm.test(&a)).await.map_err(|e| ApiErr::bad(e.to_string()))?;
    out["adapter"] = json!(s.adapter.as_str());
    out["serial_port"] = json!(s.serial_port);
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct SpeedBody {
    baud: u32,
}

/// Store another line speed in a CH9329 module, and use it here as soon as the module does.
pub async fn kvm_speed(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<SpeedBody>,
) -> R {
    let a = need(&app, &h, &m, Perm::SecurityManage)?;
    if !crate::kvm::adapter::BAUDS.contains(&b.baud) {
        return Err(ApiErr::bad("baud: expected 9600/19200/38400/57600/115200"));
    }
    if crate::kvm::KvmSettings::load(&app).adapter != crate::kvm::Adapter::Ch9329 {
        return Err(ApiErr::bad("Only a CH9329 module has a speed to change. Select it and save first."));
    }
    app.kvm.release(&app, None, "the adapter's speed changes");
    let a2 = app.clone();
    let r = tokio::task::spawn_blocking(move || a2.kvm.set_speed(&a2, b.baud)).await.unwrap_or_else(|e| Err(e.to_string()));
    let what = r.as_ref().map_or_else(|e| e.clone(), |c| if *c == crate::kvm::SpeedChange::Done { "ok" } else { "after power-on" }.into());
    audit(&app, &a.username, &ip_of(&addr), "kvm.adapter_speed", &b.baud.to_string(), &what);
    let done = r.map_err(ApiErr::bad)? == crate::kvm::SpeedChange::Done;
    if done {
        app.db.set_setting("kvm.serial_baud", &b.baud.to_string())?;
        app.kvm.refresh_output(&app);
    }
    let note = if done {
        format!("The module now uses {} baud.", b.baud)
    } else {
        format!(
            "The module stored {} baud and uses it after its next power-on. Unplug it for a moment, then select {} here and save.",
            b.baud, b.baud
        )
    };
    Ok(Json(json!({ "done": done, "baud": b.baud, "note": note })))
}

#[derive(Deserialize)]
pub struct FirmwareBody {
    action: crate::kvm::firmware::Job,
}

/// The firmware of a Pico (D248): look, install the packaged one, or open its USB drive.
/// Elevated: it changes the keyboard that the source trusts. There is no way to give a file.
pub async fn kvm_firmware(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<FirmwareBody>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    crate::kvm::firmware_job(&app, b.action, &a.username, &ip_of(&addr)).await.map(Json).map_err(ApiErr::bad)
}

/// Change remote keyboard/mouse settings. Elevated: it hands the HDMI source's
/// own admin menus to whoever controls. Re-creates the USB gadget.
pub async fn kvm_set(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<serde_json::Map<String, Value>>,
) -> R {
    let a = need(&app, &h, &m, Perm::SecurityManage)?;
    let mut writes = vec![];
    // Item 16 F10: an empty number field is sent as null = back to the default.
    let mut resets = vec![];
    for (k, v) in &b {
        if v.is_null() && ["rel_step", "rel_scale", "usb_ma", "type_delay_ms", "jiggle_secs"].contains(&k.as_str()) {
            resets.push(k.clone());
            continue;
        }
        let val = match (k.as_str(), v) {
            ("enabled", Value::Bool(x)) => (if *x { "1" } else { "0" }).to_string(),
            ("mouse_mode", Value::String(x)) if crate::kvm::MouseMode::parse(x).is_some() => x.clone(),
            ("usb_layout", Value::String(x)) if x == "device" || x == "computer" => x.clone(),
            ("split_clicks", Value::Bool(x)) => (if *x { "1" } else { "0" }).to_string(),
            ("usb_layout" | "split_clicks", _) => {
                return Err(ApiErr::bad(format!("{k}: expected usb_layout device/computer, split_clicks true/false")));
            }
            ("rel_step", Value::Number(n)) if n.as_u64().is_some_and(|x| (1..=127).contains(&x)) => n.to_string(),
            ("rel_scale", Value::Number(n)) if n.as_f64().is_some_and(|x| (0.1..=10.0).contains(&x)) => n.to_string(),
            ("usb_speed", Value::String(x)) if crate::netd_kvm::UsbSpeed::parse(x).is_some() => x.clone(),
            ("usb_power", Value::String(x)) if x == "self" || x == "bus" => x.clone(),
            ("usb_ma", Value::Number(n)) if n.as_u64().is_some_and(|x| (2..=900).contains(&x)) => n.to_string(),
            ("adapter", Value::String(x)) if crate::kvm::Adapter::parse(x).is_some() => x.clone(),
            ("serial_port", Value::String(x)) if x.is_empty() || crate::kvm::adapter::valid_port(x) => x.clone(),
            ("serial_baud", Value::Number(n)) if n.as_u64().is_some_and(|x| crate::kvm::adapter::BAUDS.contains(&(x as u32))) => {
                n.to_string()
            }
            ("media", Value::Bool(x)) => (if *x { "1" } else { "0" }).to_string(),
            ("media", _) => return Err(ApiErr::bad("media: expected true/false")),
            ("layout", Value::String(x)) if crate::kvm::layout::by_id(x).is_some() => x.clone(),
            ("type_delay_ms", Value::Number(n)) if n.as_u64().is_some_and(|x| x <= 200) => n.to_string(),
            ("jiggle_secs", Value::Number(n)) if n.as_u64().is_some_and(|x| x <= 3600) => n.to_string(),
            ("jiggle_secs", _) => return Err(ApiErr::bad("jiggle_secs: 0 (off) to 3600")),
            ("layout" | "type_delay_ms", _) => {
                return Err(ApiErr::bad(format!("{k}: expected layout us/uk/de/fr/es/it, type_delay_ms 0–200")));
            }
            ("adapter" | "serial_port" | "serial_baud", _) => {
                return Err(ApiErr::bad(format!(
                    "{k}: expected adapter gadget/ch9329/bridge, serial_port a serial device such as /dev/ttyUSB0 (or empty), serial_baud 9600/19200/38400/57600/115200"
                )));
            }
            ("enabled" | "mouse_mode" | "rel_step" | "rel_scale" | "usb_speed" | "usb_power" | "usb_ma", _) => {
                return Err(ApiErr::bad(format!(
                    "{k}: expected enabled true/false, mouse_mode absolute/relative, rel_step 1–127, rel_scale 0.1–10, usb_speed full/high/super, usb_power self/bus, usb_ma 2–900"
                )));
            }
            _ => return Err(ApiErr::bad(format!("unknown field {k}"))),
        };
        writes.push((k.clone(), val));
    }
    // Turning the USB keyboard/mouse on needs a USB device controller (probed now, D142).
    let turns_on = writes.iter().any(|(k, v)| k == "enabled" && v == "1");
    let adapter = writes
        .iter()
        .find(|(k, _)| k == "adapter")
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| crate::kvm::KvmSettings::load(&app).adapter.as_str().to_string());
    if turns_on && adapter == "gadget" {
        app.caps.reprobe(crate::capabilities::Feature::Usb);
        app.caps.need(crate::capabilities::Feature::Usb)?;
    }
    let pending: Vec<(String, String)> = writes.iter().map(|(k, v)| (format!("kvm.{k}"), v.clone())).collect();
    let pending: Vec<(&str, String)> = pending.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    crate::config_schema::check_change(&app, &pending).map_err(ApiErr::bad)?;
    let before = crate::kvm::KvmSettings::load(&app);
    // Virtual media turned off: take the image out first, while ejecting is
    // still allowed, so the source can't keep booting from it (gap G1).
    let media_off = before.media && writes.iter().any(|(k, v)| k == "media" && v == "0");
    if media_off {
        let _ = crate::kvm::media_set(&app, None, false, true).await;
    }
    for (k, v) in &writes {
        app.db.set_setting(&format!("kvm.{k}"), v)?;
    }
    for k in &resets {
        app.db.delete_setting(&format!("kvm.{k}"))?;
    }
    let after = crate::kvm::KvmSettings::load(&app);
    let changed: Vec<String> =
        writes.iter().map(|(k, v)| format!("{k}={v}")).chain(resets.iter().map(|k| format!("{k}=default"))).collect();
    audit(&app, &a.username, &ip_of(&addr), "kvm.change", &changed.join(", "), "ok");
    // The gadget and the adapter's port only change with on/off, the mouse
    // type, the USB speed/power, virtual media on/off (the drive is part of
    // the USB device), or another adapter, port or serial speed.
    let mut gadget = Value::Null;
    let usb = |s: &crate::kvm::KvmSettings| {
        (s.enabled, s.mode, s.usb_speed, s.bus_powered, s.usb_ma, s.media, s.adapter, s.serial_port.clone(), s.serial_baud, s.shape)
    };
    if usb(&before) != usb(&after) {
        app.kvm.release(&app, None, "settings changed");
        gadget = match crate::kvm::apply_gadget(&app).await {
            Ok(v) => v,
            Err(e) => json!({ "error": e }),
        };
    }
    app.kvm.broadcast(&app);
    let mut out = kvm_json(&app);
    out["gadget"] = gadget;
    Ok(Json(out))
}

/// End whoever is controlling (e.g. someone left a browser open).
pub async fn kvm_release(axum::extract::State(app): St, h: HeaderMap, m: Method, axum::extract::ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::KvmControl)?;
    let released = app.kvm.release(&app, None, &format!("ended by {} from the admin page", a.username));
    if released {
        audit(&app, &a.username, &ip_of(&addr), "kvm.end", "", "ok");
    }
    Ok(Json(json!({ "released": released })))
}

// ------------------------------------------------------ power control (D75)

/// Is the source on (by its LED), which actions are set up, and the settings.
pub async fn power_get(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    // Reading the power state and wiring: also for read-only roles (gap G11).
    let a = need(&app, &h, &m, Perm::PowerControl).or_else(|_| need(&app, &h, &m, Perm::SettingsView))?;
    let mut j = crate::power::json(&app).await;
    j["can_edit"] = json!(a.perms.contains(&Perm::SecurityManage));
    Ok(Json(j))
}

/// The board's GPIO chips and lines (D134), for picking the wiring: names,
/// and which lines a driver or program already holds. For whoever may change
/// the wiring.
pub async fn power_gpio(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SecurityManage)?;
    let mut j = crate::power::gpio_list(&app).await.map_err(ApiErr::bad)?;
    j["board_defaults"] = crate::power::board_defaults();
    Ok(Json(j))
}

/// Read a power-LED line before saving it (D134): `{chip, line, active_low,
/// bias}` → `{active}`. Reading an input drives nothing.
pub async fn power_test_led(axum::extract::State(app): St, h: HeaderMap, m: Method, Json(b): Json<Value>) -> R {
    need(&app, &h, &m, Perm::SecurityManage)?;
    let chip = b["chip"].as_str().unwrap_or("").to_string();
    let line = b["line"].as_u64().filter(|l| *l <= crate::netd_gpio::MAX_LINE as u64).ok_or_else(|| ApiErr::bad("line: 0–511"))? as u32;
    if !crate::netd_gpio::valid_chip_ref(&chip) {
        return Err(ApiErr::bad("chip: a chip name like gpiochip0, or its label"));
    }
    let bias = b["bias"].as_str().unwrap_or("").to_string();
    crate::netd_gpio::bias_flags(&bias).map_err(ApiErr::bad)?;
    let active_low = b["active_low"].as_bool().unwrap_or(false);
    let r = crate::power::read_line(&app, chip, line, active_low, bias).await.map_err(ApiErr::bad)?;
    Ok(Json(json!({ "active": r })))
}

/// Change the wiring and Wake-on-LAN settings (`null` or `""` clears one).
/// Elevated: this decides which pin of the board gets driven.
pub async fn power_set(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(mut b): Json<serde_json::Map<String, Value>>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    // D193: the pins as they are after this change are right for this board.
    let confirm = match b.remove("confirm_pins") {
        None => false,
        Some(Value::Bool(v)) => v,
        Some(_) => return Err(ApiErr::bad("confirm_pins: true or false")),
    };
    let first_pins = !crate::power::has_pins(&app);
    let changes = crate::power::validate(&b).map_err(ApiErr::bad)?;
    // Check the result as a whole before anything is stored.
    let before: Vec<(&str, Option<String>)> = changes.iter().map(|(k, _)| (*k, app.db.setting(k).ok().flatten())).collect();
    let store = |list: &[(&str, Option<String>)]| -> Result<(), ApiErr> {
        for (k, v) in list {
            match v {
                Some(v) => app.db.set_setting(k, v),
                None => app.db.delete_setting(k),
            }
            .map_err(ApiErr::unavailable)?;
        }
        Ok(())
    };
    store(&changes)?;
    if let Err(e) = crate::power::lines_distinct(&crate::power::Settings::load(&app)) {
        store(&before)?;
        return Err(ApiErr::bad(e));
    }
    let what = changes.iter().map(|(k, v)| format!("{k}={}", v.as_deref().unwrap_or(""))).collect::<Vec<_>>().join(" ");
    if !changes.is_empty() {
        audit(&app, &a.username, &ip_of(&addr), "power.settings", &what, "ok");
    }
    if first_pins {
        crate::power::pins_are_for_this_board(&app).map_err(ApiErr::unavailable)?;
    } else if !confirm {
        // The page sends the whole form: only a value that is another one counts.
        let of_pins = |k: &str| ["_line", "_chip", "_active_low", "_bias"].iter().any(|e| k.ends_with(e));
        if before.iter().any(|(k, was)| of_pins(k) && app.db.setting(k).ok().flatten() != *was) {
            crate::power::pins_changed_unconfirmed(&app).map_err(ApiErr::unavailable)?;
        }
    } else if changes.is_empty() || crate::power::Settings::load(&app).paused.is_some() {
        let what = crate::power::confirm_pins(&app).map_err(ApiErr::bad)?;
        audit(&app, &a.username, &ip_of(&addr), "power.pins_confirmed", &what, "ok");
    }
    Ok(Json(crate::power::json(&app).await))
}

#[derive(Deserialize)]
pub struct PowerAction {
    action: String,
}

/// Wake the source or press a button. The forced power-off and reset cut
/// the source off without asking it, so they need elevation.
pub async fn power_action(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<PowerAction>,
) -> R {
    let act = crate::power::Action::parse(&b.action).ok_or_else(|| ApiErr::bad("action: wake, press, force_off or reset"))?;
    let a = if act.disruptive() { need_elev(&app, &h, &m, Perm::PowerControl)? } else { need(&app, &h, &m, Perm::PowerControl)? };
    let r = crate::power::act(&app, act).await;
    audit(
        &app,
        &a.username,
        &ip_of(&addr),
        &format!("power.{}", act.as_str()),
        r.as_deref().unwrap_or(""),
        if r.is_ok() { "ok" } else { "failed" },
    );
    let message = r.map_err(ApiErr::bad)?;
    Ok(Json(json!({ "ok": true, "message": message })))
}

// ----------------------------------------------------- serial console (D76)

fn console_json(app: &App) -> Value {
    let c = crate::console::Cfg::load(app);
    let problem = crate::console::problem(&c, crate::console::kvm_port(app).as_deref());
    json!({
        "enabled": c.enabled, "port": c.port, "baud": c.baud,
        "ready": problem.is_none(), "note": problem, "in_use": crate::console::in_use(),
        "ports": crate::kvm::devices::serial_ports(), "bauds": crate::console::BAUDS,
    })
}

pub async fn console_get(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    Ok(Json(console_json(&app)))
}

#[derive(Deserialize)]
pub struct ConsoleSet {
    enabled: bool,
    #[serde(default)]
    port: String,
    #[serde(default)]
    baud: Option<u32>,
}

/// Turning the console on, or pointing it at a port, is a security decision:
/// `security.manage` + elevation, audited.
pub async fn console_set(
    axum::extract::State(app): St,
    h: HeaderMap,
    m: Method,
    axum::extract::ConnectInfo(addr): Ip,
    Json(b): Json<ConsoleSet>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let port = crate::config_schema::validate("console.port", b.port.trim()).map_err(ApiErr::bad)?;
    let baud = crate::config_schema::validate("console.baud", &b.baud.unwrap_or(115_200).to_string()).map_err(ApiErr::bad)?;
    let new = crate::console::Cfg { enabled: b.enabled, port: port.clone(), baud: baud.parse().unwrap_or(115_200) };
    if new.enabled
        && let Some(why) = crate::console::problem(&new, crate::console::kvm_port(&app).as_deref())
    {
        return Err(ApiErr::bad(why));
    }
    for (k, v) in [("console.enabled", if b.enabled { "1" } else { "0" }), ("console.port", port.as_str()), ("console.baud", baud.as_str())]
    {
        app.db.set_setting(k, v).map_err(ApiErr::unavailable)?;
    }
    audit(&app, &a.username, &ip_of(&addr), "console.settings", &format!("enabled={} port={port} baud={baud}", b.enabled), "ok");
    Ok(Json(console_json(&app)))
}

/// Single-use token to open the console's WebSocket. Elevated.
pub async fn console_token(axum::extract::State(app): St, h: HeaderMap, m: Method) -> R {
    let s = need_elev(&app, &h, &m, Perm::ConsoleUse)?;
    if let Some(why) = crate::console::problem(&crate::console::Cfg::load(&app), crate::console::kvm_port(&app).as_deref()) {
        return Err(ApiErr::bad(why));
    }
    let (_, parent) = caller(&app, &h, &m)?;
    let token = app.sessions.issue_console(s.user_id, &parent).map_err(ApiErr::unavailable)?;
    Ok(Json(json!({ "token": token })))
}

pub async fn console_ws(
    axum::extract::State(app): St,
    axum::extract::ConnectInfo(addr): Ip,
    ws: axum::extract::WebSocketUpgrade,
) -> axum::response::Response {
    let ws = ws.max_message_size(64 * 1024);
    // The audit entries of a page opened through the tunnel say so (D185).
    if crate::tunnel::tunnelled() {
        return ws.on_upgrade(move |sock| crate::tunnel::as_tunnelled(crate::console::handle(sock, app, addr)));
    }
    ws.on_upgrade(move |sock| crate::console::handle(sock, app, addr))
}

/// 32-bit ARM (external audit PORT-2): ARMv6 code runs on ARMv7, never the
/// other way round. So an ARMv7 client may fall back to the ARMv6 build, and a
/// client that only says "arm" (before PORT-2) gets ARMv6, never ARMv7. The
/// old `linux-arm` folder held the ARMv6 build and is still read.
fn arm_fallbacks(platform: &str) -> Vec<String> {
    let (base, suffix) = match platform.strip_suffix("-headless") {
        Some(b) => (b, "-headless"),
        None => (platform, ""),
    };
    let tail: &[&str] = match base {
        "linux-armv7" => &["linux-armv6", "linux-arm"],
        "linux-armv6" => &["linux-arm"],
        "linux-arm" => &["linux-armv6"],
        _ => &[],
    };
    tail.iter().map(|t| format!("{t}{suffix}")).collect()
}

#[cfg(test)]
mod port2_tests {
    use super::*;

    #[test]
    fn arm_clients_never_get_a_build_they_cant_run() {
        assert_eq!(arm_fallbacks("linux-armv7-headless"), vec!["linux-armv6-headless", "linux-arm-headless"]);
        assert_eq!(arm_fallbacks("linux-armv6"), vec!["linux-arm"]);
        let old = arm_fallbacks("linux-arm-headless");
        assert_eq!(old, vec!["linux-armv6-headless"], "an old client gets ARMv6");
        assert!(!old.iter().chain(arm_fallbacks("linux-armv6").iter()).any(|p| p.contains("armv7")), "ARMv6 never gets ARMv7");
        assert!(arm_fallbacks("linux-x86_64").is_empty());
        for k in ["linux-armv6", "linux-armv7-headless", "linux-riscv64", "linux-arm"] {
            assert!(valid_platform(k), "{k}");
        }
        assert!(!valid_platform("linux-mips"));
        assert!(!valid_platform("macos-universal"), "no universal macOS build (D147)");
    }

    #[test]
    fn compat_clients_have_their_own_platform() {
        // D153: the Linux client's second build, linked for glibc 2.17, asks for its own kind.
        for k in ["linux-x86_64-compat", "linux-aarch64-compat", "linux-armv7-compat"] {
            assert!(valid_platform(k), "{k}");
            assert!(arm_fallbacks(k).is_empty(), "{k}: a compat client is never offered another build");
        }
        for k in ["windows-x86_64-compat", "macos-aarch64-compat", "linux-x86_64-headless-compat", "linux-x86_64-compat-headless"] {
            assert!(!valid_platform(k), "{k}");
        }
    }
}
