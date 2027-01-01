//! Settings pages: video and audio, TLS cipher order, unencrypted video, session times, storage, alerts and log forwarding, scheduled backups.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).

use super::*;
use crate::pipeline::second::SecondStream;

// ----------------------------------------------------------------- settings

pub(crate) async fn get_settings(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    Ok(Json(json!({
        "quality_auto": app.setting_bool("quality.auto", app.cfg.quality.auto),
        "pinned_level": app.setting_u32("quality.pinned_level", app.cfg.quality.pinned_level as u32),
        "budget_kbps": app.setting_u32("quality.budget_kbps", app.cfg.quality.budget_kbps),
        "max_viewers": app.max_viewers(),
        "audio_enabled": app.audio_enabled(),
        "edid_fallback": app.db.setting("video.edid_fallback")?,
        // HDMI mode offered to the source (D45): the admin's choice, else the config file.
        "edid_profile": app.db.setting("video.edid_profile")?.filter(|s| !s.is_empty()).unwrap_or_else(|| app.cfg.video.edid_profile.clone()),
        "edid_active": app.input.lock().unwrap().edid_profile.clone(),
        "edid_color": app.db.setting("video.edid_color")?.filter(|s| !s.is_empty()).unwrap_or_else(|| "auto".into()),
        "edid_force": app.setting_bool("video.edid_force", false),
        // D212: only a USB or PCIe capture card has modes to choose from.
        "card": card_modes(&app),
        "max_mode": app.db.setting("video.max_mode")?.unwrap_or_else(|| "auto".into()),
        "second_stream": app.db.setting(SecondStream::KEY)?.unwrap_or_else(|| "auto".into()),
        // Why there is no light stream now, for the text under the setting.
        "second_note": app.input.lock().unwrap().second_note.clone(),
        "encoder_limit": app.encoders.limit(crate::pipeline::Backend::parse(&app.input.lock().unwrap().backend).unwrap_or(crate::pipeline::Backend::Uvc)),
        "encoder_mode": app.db.setting(crate::encoders::KEY_MODE)?.unwrap_or_default(),
        "encoder_config": app.cfg.video.encoder.clone(),
        "encoder_instead": app.encoders.instead(),
        // The list is not complete yet: a test runs, or it comes soon after the start.
        "encoder_testing": !app.encoders.is_complete(),
        "encoder_choices": app.encoders.working().into_iter().map(|(v, l)| json!({ "value": v, "label": l })).collect::<Vec<_>>(),
        "edid_learned": crate::input::learned_rate(&app).map(|p| p.as_str()),
        // D133/D142: the board's recommended video limits, and whether the admin went beyond them.
        "board_limit": {
            "max_bitrate_kbps": board_video().max_bitrate_kbps,
            "max_fps": board_video().max_fps,
            "max_fps_1080": board_video().max_fps_1080,
            "lifted": crate::quality::board_limit_lifted(&app.db),
        },
        "edid_choices": ([
            json!({ "value": crate::input::RATE_AUTO, "label": "720p, automatic rate (30, 60 or 50 Hz, whichever the source sends)" }),
            json!({ "value": "auto", "label": "Automatic: 1080p 30 Hz, drops to 25 Hz if the board cannot keep up" }),
        ]
        .into_iter()
            .chain(crate::edid::EdidProfile::ALL.iter().map(|p| json!({ "value": p.as_str(), "label": p.label(), "aspect": p.aspect() })))
            .collect::<Vec<_>>()),
    })))
}

fn card_modes(app: &App) -> Value {
    let i = app.input.lock().unwrap();
    if i.backend != "uvc" {
        return Value::Null;
    }
    let mode = crate::input::card_choice(&app.db).map_or_else(|| "auto".into(), crate::v4l2::choice_text);
    json!({ "mode": mode, "modes": i.card_choices.iter().copied().map(crate::v4l2::choice_text).collect::<Vec<_>>() })
}

#[derive(Deserialize)]
pub(crate) struct SetSettings {
    quality_auto: Option<bool>,
    pinned_level: Option<u32>,
    budget_kbps: Option<u32>,
    /// D266: how many can watch at the same time.
    max_viewers: Option<u32>,
    audio_enabled: Option<bool>,
    reset_edid_fallback: Option<bool>,
    edid_profile: Option<String>,
    /// D95: `auto` or `rgb`.
    edid_color: Option<String>,
    /// D212: the mode of a capture card, `auto` or like `1920x1080@30`.
    card_mode: Option<String>,
    /// The largest video (`video.max_mode`).
    max_mode: Option<String>,
    /// The second, lighter stream (`video.second_stream`).
    second_stream: Option<String>,
    /// The encoder (`video.encoder_mode`).
    encoder_mode: Option<String>,
    /// D142: offer only the chosen mode.
    edid_force: Option<bool>,
    /// D142: video beyond the board profile's recommended limits (accepted risk).
    beyond_board_limit: Option<bool>,
    risk_ack: Option<String>,
}

/// The uplink budget for all viewers, kbit/s (the page's field limits match, GC9).
pub(crate) const BUDGET_KBPS: (u32, u32) = (1000, 200_000);
/// How many can watch at the same time (D266).
pub(crate) const MAX_VIEWERS: (u32, u32) = (1, 100);

/// The board profile's video limits (tests can stand in a board with limits).
fn board_video() -> crate::board::Video {
    #[cfg(test)]
    if let Some(v) = TEST_BOARD_VIDEO.with(|t| t.borrow().clone()) {
        return v;
    }
    crate::board::current().video.clone()
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_BOARD_VIDEO: std::cell::RefCell<Option<crate::board::Video>> = const { std::cell::RefCell::new(None) };
}

pub(crate) async fn set_settings(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<SetSettings>) -> R {
    let a = need(&app, &h, &m, Perm::SettingsManage)?;
    let mut changed = vec![];
    let ip = ip_of(&addr);
    // Every field is checked before any is written (P-C16): a bad value
    // changes nothing, reaches no pipeline and is not audited.
    if b.pinned_level.is_some_and(|v| v > 3) {
        return Err(ApiErr::bad("pinned_level must be 0–3"));
    }
    if b.budget_kbps.is_some_and(|v| !(BUDGET_KBPS.0..=BUDGET_KBPS.1).contains(&v)) {
        return Err(ApiErr::bad("budget must be 1000–200000 kbps"));
    }
    if b.max_viewers.is_some_and(|v| !(MAX_VIEWERS.0..=MAX_VIEWERS.1).contains(&v)) {
        return Err(ApiErr::bad("max_viewers must be 1–100"));
    }
    if let Some(v) = &b.edid_profile
        && v != "auto"
        && v != crate::input::RATE_AUTO
        && crate::edid::EdidProfile::parse(v).is_none()
    {
        return Err(ApiErr::bad("edid_profile must be 720p-auto, auto, 720p30, 1080p30, 1080p25, 1080p24, 720p60 or 720p50"));
    }
    if b.edid_color.as_deref().is_some_and(|v| v != "auto" && v != "rgb") {
        return Err(ApiErr::bad("edid_color must be auto or rgb"));
    }
    let card_mode = b.card_mode.map(|v| crate::config_schema::validate("video.card_mode", &v)).transpose().map_err(ApiErr::bad)?;
    let mut hardware = vec![];
    for (key, v) in [("video.max_mode", b.max_mode), (SecondStream::KEY, b.second_stream), (crate::encoders::KEY_MODE, b.encoder_mode)] {
        let Some(v) = v else { continue };
        let v = crate::config_schema::validate(key, &v).map_err(ApiErr::bad)?;
        let old = app.db.setting(key)?.unwrap_or_default();
        if v != old {
            if key == crate::encoders::KEY_MODE {
                app.encoders.check_mode(&app.cfg, &v).await.map_err(ApiErr::bad)?;
            }
            if key == SecondStream::KEY {
                app.encoders.check_second(&v).map_err(ApiErr::bad)?;
            }
            hardware.push((key, v, old));
        }
    }
    let mut limit_changed = false;
    let board = crate::boxid::this_board();
    // Asked before anything is written: the question changes nothing.
    match b.beyond_board_limit {
        Some(true) if crate::quality::board_limits(&board_video()) && !crate::quality::board_limit_lifted(&app.db) => {
            let v = board_video();
            let detail = format!(
                "This board is set up for at most {} kbit/s{}.",
                v.max_bitrate_kbps,
                if v.max_fps > 0 { format!(" and {} frames a second", v.max_fps) } else { String::new() }
            );
            crate::risk::check(&app, crate::risk::VIDEO_BOARD_LIMIT, Some(board), b.risk_ack.as_deref(), &detail, (&a.username, &ip))?;
            changed.push("video beyond the board's limits".to_string());
            limit_changed = true;
        }
        Some(false) if crate::risk::reset(&app, crate::risk::VIDEO_BOARD_LIMIT, Some(board)) => {
            audit(&app, &a.username, &ip, "risk.reset", &format!("{} {board}", crate::risk::VIDEO_BOARD_LIMIT), "ok");
            changed.push("video within the board's limits".to_string());
            limit_changed = true;
        }
        _ => {}
    }
    if let Some(v) = b.quality_auto {
        app.db.set_setting("quality.auto", if v { "1" } else { "0" })?;
        changed.push(format!("quality.auto={v}"));
    }
    if let Some(v) = b.pinned_level {
        app.db.set_setting("quality.pinned_level", &v.to_string())?;
        changed.push(format!("quality.pinned_level={v}"));
    }
    if let Some(v) = b.budget_kbps {
        app.db.set_setting("quality.budget_kbps", &v.to_string())?;
        changed.push(format!("quality.budget_kbps={v}"));
    }
    if let Some(v) = b.max_viewers {
        app.db.set_setting("server.max_viewers", &v.to_string())?;
        changed.push(format!("server.max_viewers={v}"));
    }
    if let Some(v) = b.audio_enabled {
        app.db.set_setting("audio.enabled", if v { "1" } else { "0" })?;
        changed.push(format!("audio.enabled={v}"));
    }
    if b.reset_edid_fallback == Some(true) {
        app.db.set_setting("video.edid_fallback", "")?;
        changed.push("video.edid_fallback reset".into());
    }
    let mut rescan = false;
    if let Some(v) = b.edid_profile {
        app.db.set_setting("video.edid_profile", &v)?;
        // A fresh choice also forgets the automatic 1080p25 fallback.
        app.db.set_setting("video.edid_fallback", "")?;
        changed.push(format!("video.edid_profile={v}"));
        rescan = true;
    }
    if let Some(v) = b.edid_color {
        app.db.set_setting("video.edid_color", &v)?;
        changed.push(format!("video.edid_color={v}"));
        rescan = true;
    }
    if let Some(v) = b.edid_force {
        app.db.set_setting("video.edid_force", if v { "1" } else { "0" })?;
        changed.push(format!("video.edid_force={}", u8::from(v)));
        rescan = true;
    }
    let mut encoder_changed = false;
    for (key, v, old) in hardware {
        app.db.set_setting(key, &v)?;
        let name = |v: &str| if v.is_empty() { "not set".to_string() } else { v.to_string() };
        changed.push(format!("{key}={} (was {})", name(&v), name(&old)));
        encoder_changed |= key == crate::encoders::KEY_MODE;
    }
    let card_changed = card_mode.is_some();
    if let Some(v) = card_mode {
        app.db.set_setting("video.card_mode", &v)?;
        changed.push(format!("video.card_mode={v}"));
    }
    let _ = app.sup_tx.send(SupervisorCmd::ApplyQuality).await;
    if encoder_changed {
        let _ = app.sup_tx.send(SupervisorCmd::Encoder).await;
    }
    if rescan {
        // Re-send the EDID: the source re-reads it and switches mode (a few seconds without picture).
        let _ = app.sup_tx.send(SupervisorCmd::Rescan).await;
    } else if limit_changed || card_changed {
        // The pipeline reads the limit when it starts (a rescan starts it too).
        let _ = app.sup_tx.send(SupervisorCmd::Restart).await;
    }
    audit(&app, &a.username, &ip, "settings.change", &changed.join(", "), "ok");
    Ok(Json(json!({"ok": true})))
}

// -------------------------------------------------- TLS cipher order (D59)

pub(crate) async fn tls_ciphers_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    use crate::tls_server::CipherOrder;
    let order = CipherOrder::parse(&app.db.setting("tls.cipher_order")?.unwrap_or_default()).unwrap_or(CipherOrder::Auto);
    Ok(Json(json!({
        "order": order.as_str(),
        "active": order.describe(),
        "aes_hardware": crate::tls_server::aes_in_hardware(),
        "choices": ["auto", "chacha", "aes"],
    })))
}

#[derive(Deserialize)]
pub(crate) struct TlsCiphers {
    order: String,
}

/// Encryption settings are a security control: `security.manage` + elevation,
/// audited. Every choice stays encrypted; only the preferred cipher changes.
pub(crate) async fn tls_ciphers_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<TlsCiphers>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let order = crate::tls_server::CipherOrder::parse(&b.order).ok_or_else(|| ApiErr::bad("order must be auto, chacha or aes"))?;
    let old = app.db.setting("tls.cipher_order")?.unwrap_or_else(|| "auto".into());
    crate::tls_server::reload(order)?;
    app.db.set_setting("tls.cipher_order", order.as_str())?;
    audit(&app, &a.username, &ip_of(&addr), "tls.ciphers", &format!("{old} → {} ({})", order.as_str(), order.describe()), "ok");
    Ok(Json(json!({ "ok": true, "active": order.describe() })))
}

// ------------------------------------------- unencrypted LAN video (D62)

pub(crate) async fn plain_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    Ok(Json(json!({
        "enabled": crate::plain::enabled(&app),
        "port": crate::plain::port(&app),
        "running": crate::plain::running(),
    })))
}

#[derive(Deserialize)]
pub(crate) struct PlainSet {
    enabled: bool,
    port: Option<u16>,
}

/// Turning encryption off is a security decision: `security.manage` +
/// elevation, audited; the Security checks page shows it as failed while on.
pub(crate) async fn plain_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<PlainSet>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let port = b.port.unwrap_or_else(|| crate::plain::port(&app));
    if port < 1024 {
        return Err(ApiErr::bad("port must be 1024–65535"));
    }
    crate::config_schema::check_change(&app, &[(crate::plain::KEY_PORT, port.to_string())]).map_err(ApiErr::bad)?;
    app.db.set_setting(crate::plain::KEY_PORT, &port.to_string())?;
    app.db.set_setting(crate::plain::KEY_ENABLED, if b.enabled { "1" } else { "0" })?;
    let what = if b.enabled { format!("ON (unencrypted video, port {port}, local network only)") } else { "off".into() };
    audit(&app, &a.username, &ip_of(&addr), "stream.plain_lan", &what, "ok");
    Ok(Json(json!({ "ok": true })))
}

/// Kernel modules (D67): loaded now, and the boot list. Reading needs no root.
pub(crate) async fn modules_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    Ok(Json(json!({ "loaded": crate::modules::loaded(), "boot": crate::modules::persisted() })))
}

#[derive(Deserialize)]
pub(crate) struct ModuleSet {
    name: String,
    load: bool,
    #[serde(default)]
    persist: bool,
}

/// Load/unload a module (and the boot list): `system.manage` + elevation, audited.
pub(crate) async fn modules_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<ModuleSet>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let name = b.name.trim().to_string();
    if !crate::modules::valid_name(&name) {
        return Err(ApiErr::bad("not a valid module name"));
    }
    #[cfg(unix)]
    let blocked = crate::netd_hardening::blocked_now(&name);
    #[cfg(not(unix))]
    let blocked = false;
    if b.load && blocked {
        return Err(ApiErr::bad(format!(
            "{name} is blocked by the security fix \"unused network protocols\" (Security checks → Checks). Undo that fix first"
        )));
    }
    if !b.load && crate::modules::protected(&name) {
        return Err(ApiErr::bad(format!("{name} is needed by TapKVM and cannot be unloaded from here")));
    }
    let what = format!("{}{}", if b.load { "load" } else { "unload" }, if b.persist { ", at boot too" } else { "" });
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "system.module",
        &format!("{name}: {what}"),
        NetdRequest::ModuleSet { name, load: b.load, persist: b.persist },
    )
    .await
}

/// Available package updates (read-only) and the commands the page runs in
/// the web terminal to install or upgrade (D67).
/// Web terminal settings (D66).
pub(crate) async fn terminal_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    // D113: what root allows (read-only here; the root helper enforces it).
    let p = crate::config::terminal_policy_now();
    Ok(Json(json!({
        "enabled": crate::terminal::enabled(&app), "user": crate::terminal::user(&app), "users": crate::terminal::users(&app),
        "accounts": crate::netd_term::choices(&std::fs::read_to_string("/etc/passwd").unwrap_or_default(), &p),
        "policy": { "allowed": p.allowed, "users": p.users },
    })))
}

#[derive(Deserialize)]
pub(crate) struct TerminalSet {
    enabled: bool,
    /// One account, or several separated by spaces (older form).
    #[serde(default)]
    user: String,
    /// The accounts a terminal may be opened as (D120).
    #[serde(default)]
    users: Vec<String>,
}

/// Turning the terminal on is a security decision: `security.manage` +
/// elevation, audited.
pub(crate) async fn terminal_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<TerminalSet>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let mut names: Vec<&str> = Vec::new();
    for n in b.users.iter().map(String::as_str).chain(b.user.split_whitespace()).map(str::trim).filter(|n| !n.is_empty()) {
        if !crate::netd_term::valid_name(n) {
            return Err(ApiErr::bad("not a valid Linux user name"));
        }
        if !names.contains(&n) {
            names.push(n);
        }
    }
    if names.len() > crate::terminal::MAX_ACCOUNTS {
        return Err(ApiErr::bad(format!("at most {} accounts", crate::terminal::MAX_ACCOUNTS)));
    }
    if b.enabled && names.is_empty() {
        return Err(ApiErr::bad("choose the Linux account the terminal runs as"));
    }
    // Refuse a typo or a system account now, not when someone opens the terminal.
    if b.enabled {
        let policy = crate::config::terminal_policy_now();
        for n in &names {
            let acc = crate::netd_term::account(n).map_err(|e| ApiErr::bad(format!("{e}")))?;
            // D113: say now what the root helper would refuse later.
            policy.permits(n, acc.uid).map_err(ApiErr::bad)?;
        }
    }
    let user = &names.join(" ");
    app.db.set_setting("terminal.user", user)?;
    app.db.set_setting("terminal.enabled", if b.enabled { "1" } else { "0" })?;
    let what = if b.enabled { format!("on, as {}", names.join(", ")) } else { "off".into() };
    audit(&app, &a.username, &ip_of(&addr), "terminal.settings", &what, "ok");
    Ok(Json(json!({ "ok": true })))
}

/// Single-use token to open the terminal: `terminal.use` and an elevated
/// session (D66).
pub(crate) async fn terminal_token(State(app): St, h: HeaderMap, m: Method) -> R {
    let s = need_elev(&app, &h, &m, Perm::TerminalUse)?;
    if !crate::terminal::enabled(&app) {
        return Err(ApiErr::bad("the web terminal is off (System → Terminal & packages → Web terminal)"));
    }
    // D113: root may have withdrawn it since it was turned on here.
    if !crate::config::terminal_policy_now().allowed {
        return Err(ApiErr::bad("the web terminal is not allowed on this device (root decides: sudo tapkvm-server admin terminal allow)"));
    }
    let (_, parent) = caller(&app, &h, &m)?;
    let token = app.sessions.issue_terminal(s.user_id, &parent)?;
    Ok(Json(json!({ "token": token })))
}

pub(crate) async fn terminal_ws(State(app): St, ConnectInfo(addr): Ip, ws: WebSocketUpgrade) -> Response {
    let ws = ws.max_message_size(64 * 1024);
    // The audit entries of a page opened through the tunnel say so (D185).
    if crate::tunnel::tunnelled() {
        return ws.on_upgrade(move |sock| crate::tunnel::as_tunnelled(crate::terminal::handle(sock, app, addr)));
    }
    ws.on_upgrade(move |sock| crate::terminal::handle(sock, app, addr))
}

/// A single-use token for the unencrypted LAN stream, for apps (device
/// sign-ins) on a local address while the setting is on (D62).
pub(crate) async fn plain_token(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let s = need(&app, &h, &m, Perm::StreamView)?;
    if !crate::plain::enabled(&app) {
        return Err(ApiErr::not_found());
    }
    if s.kind != "device" {
        return Err(ApiErr::forbidden("only the apps can use the unencrypted stream"));
    }
    if !crate::stream::is_local(&addr.ip()) {
        return Err(ApiErr::forbidden("unencrypted video is only for the local network"));
    }
    let (_, tok) = caller(&app, &h, &m)?;
    let token = app.sessions.issue_plain(s.user_id, s.device_id, &tok)?;
    Ok(Json(json!({ "token": token, "port": crate::plain::port(&app) })))
}

// -------------------------------------------------- sign-in rules (D135)

pub(crate) async fn sign_in_rules_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    Ok(Json(json!({
        "require_totp": app.setting_bool("auth.require_totp", false),
        "password_min_length": crate::auth::password_min(&app.db),
        "limits": { "password_min_length": [8, 64] },
    })))
}

#[derive(Deserialize)]
pub(crate) struct SignInRules {
    require_totp: Option<bool>,
    password_min_length: Option<u32>,
}

/// A security control (SOC 2 CC6.1): `security.manage` + elevation, audited.
/// Turning the authenticator rule on can't lock anyone out: people without
/// one can still sign in and set it up, and root can reset it.
pub(crate) async fn sign_in_rules_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<SignInRules>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let mut pairs: Vec<(&str, String)> = vec![];
    if let Some(v) = b.require_totp {
        pairs.push(("auth.require_totp", if v { "1" } else { "0" }.into()));
    }
    if let Some(n) = b.password_min_length {
        if !(8..=64).contains(&n) {
            return Err(ApiErr::bad("the shortest password must be 8–64 characters"));
        }
        pairs.push(("auth.password_min_length", n.to_string()));
    }
    let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    crate::settings_apply::set_and_apply(&app, &refs).await.map_err(|e| ApiErr::bad(e.to_string()))?;
    let what = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ");
    audit(&app, &a.username, &ip_of(&addr), "auth.rules", &what, "ok");
    Ok(Json(json!({ "ok": true })))
}

// -------------------------------------------------- session times (D56)

pub(crate) async fn session_times_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    use crate::sessions_cfg::*;
    Ok(Json(json!({
        "settings": SessionTimes::load(&app),
        "defaults": SessionTimes::defaults(&app),
        "limits": { "max_hours": MAX_HOURS_RANGE, "idle_minutes": IDLE_MINUTES_RANGE, "elevated_minutes": ELEVATED_MINUTES_RANGE, "app_token_days": APP_TOKEN_DAYS_RANGE },
    })))
}

/// A security control (SOC 2 session management): `security.manage` + elevation, audited.
pub(crate) async fn session_times_set(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Json(mut b): Json<crate::sessions_cfg::SessionTimes>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let old = crate::sessions_cfg::SessionTimes::load(&app);
    if b.app_token_days == 0 {
        b.app_token_days = old.app_token_days; // an older page or client
    }
    b.validate().map_err(|e| ApiErr::bad(&e))?;
    b.save(&app)?;
    b.apply(&app);
    let shortened = if b.app_token_days < old.app_token_days { app.db.cap_app_sign_ins(b.app_token_secs())? } else { 0 };
    audit(
        &app,
        &a.username,
        &ip_of(&addr),
        "session.times",
        &format!(
            "session {}→{} h, idle {}→{} min, elevated {}→{} min, app sign-ins {}→{} days ({shortened} existing shortened)",
            old.max_hours,
            b.max_hours,
            old.idle_minutes,
            b.idle_minutes,
            old.elevated_minutes,
            b.elevated_minutes,
            old.app_token_days,
            b.app_token_days
        ),
        "ok",
    );
    Ok(Json(json!({ "ok": true })))
}

// ------------------------------------------------------- storage (D52)

pub(crate) async fn storage_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let s = crate::storage::StorageSettings::load(&app);
    let db_bytes = std::fs::metadata(app.cfg.db_path()).map(|m| m.len()).unwrap_or(0);
    // Quick saves: assume ~20 security changes a day for the estimate.
    Ok(Json(json!({
        "settings": s,
        // The values set by hand, kept while Automatic is on (the form gets them back when it is turned off).
        "manual": crate::storage::StorageSettings::load_manual(&app),
        "limits": {
            "flush_minutes": crate::storage::FLUSH_MIN_RANGE,
            "security_flush_seconds": crate::storage::SECURITY_FLUSH_RANGE,
            "journal_sync_minutes": crate::storage::JOURNAL_SYNC_RANGE,
            "journal_max_mb": crate::storage::JOURNAL_MAX_RANGE,
        },
        "defaults": crate::storage::StorageSettings::default(),
        // D93: automatic = recommended for this hardware.
        "auto": crate::hwprofile::auto(&app),
        "hardware": crate::hwprofile::current(),
        "hardware_summary": crate::hwprofile::current().summary(),
        "recommended": crate::hwprofile::recommend(crate::hwprofile::current()),
        "reasons": crate::hwprofile::reasons(crate::hwprofile::current()),
        "db_bytes": db_bytes,
        "estimate": crate::storage::estimate(&s, db_bytes, 20),
    })))
}

#[derive(Deserialize)]
pub(crate) struct StorageBody {
    /// D93: follow the hardware's recommendation.
    #[serde(default)]
    auto: bool,
    #[serde(flatten)]
    settings: crate::storage::StorageSettings,
}

pub(crate) async fn storage_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(body): Json<StorageBody>) -> R {
    let old = crate::storage::StorageSettings::load(&app);
    let was_auto = crate::hwprofile::auto(&app);
    // Automatic: the recommendation, whatever the form held.
    let b = if body.auto { crate::hwprofile::recommend(crate::hwprofile::current()) } else { body.settings };
    // Where the system log lives is a system change (root helper): elevated.
    let journal_changed =
        (b.journal_on_sd, b.journal_sync_minutes, b.journal_max_mb) != (old.journal_on_sd, old.journal_sync_minutes, old.journal_max_mb);
    // Switching automatic mode can move the system log too: same rule.
    let journal_changed = journal_changed || body.auto != was_auto;
    let a = if journal_changed { need_elev(&app, &h, &m, Perm::SystemManage)? } else { need(&app, &h, &m, Perm::SettingsManage)? };
    b.validate().map_err(|e| ApiErr::bad(&e))?;
    if journal_changed {
        let _ =
            netd(&app, NetdRequest::SetJournal { on_sd: b.journal_on_sd, sync_minutes: b.journal_sync_minutes, max_mb: b.journal_max_mb })
                .await?;
    }
    app.db.set_setting("storage.auto", if body.auto { "1" } else { "0" })?;
    // Automatic keeps the hand-set values for when it is turned off again.
    if !body.auto {
        b.save(&app)?;
    }
    let what = format!(
        "{}database every {} min, {} s after security changes, system log {}",
        if body.auto { "automatic (recommended for this hardware): " } else { "" },
        b.flush_minutes,
        b.security_flush_seconds,
        if b.journal_on_sd {
            format!("on the system disk (every {} min, max {} MB)", b.journal_sync_minutes, b.journal_max_mb)
        } else {
            "in RAM".into()
        }
    );
    audit(&app, &a.username, &ip_of(&addr), "storage.change", &what, "ok");
    Ok(Json(json!({ "ok": true })))
}

// ------------------------------------------------- audit forwarding (D114)

/// Where audit entries are copied to, and how that is going.
pub(crate) async fn audit_forward_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let g = |k: &str| app.db.setting(k).ok().flatten().unwrap_or_default();
    Ok(Json(json!({
        "target": g("audit.forward.target"),
        "tls_fingerprint": g("audit.forward.tls_fingerprint"),
        "status": crate::audit_forward::status(),
    })))
}

#[derive(Deserialize)]
pub(crate) struct AuditForwardSet {
    target: String,
    #[serde(default)]
    tls_fingerprint: String,
    #[serde(default)]
    risk_ack: Option<String>,
}

/// A security control (an auditor relies on the off-box copy):
/// `security.manage` + elevation, and the change itself is audited, so it is
/// the first entry the new target receives. A webhook's path and query (often
/// a secret token) are not written to the audit trail.
pub(crate) async fn audit_forward_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<AuditForwardSet>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let target = b.target.trim().to_string();
    let t = crate::audit_forward::parse_target(&target).map_err(ApiErr::bad)?;
    crate::audit_forward::parse_fingerprint(&b.tls_fingerprint).map_err(ApiErr::bad)?;
    // Item 13: udp:// and tcp:// carry the entries unencrypted.
    let old = app.db.setting("audit.forward.target").ok().flatten().unwrap_or_default();
    if matches!(t, Some(crate::audit_forward::Target::Udp(_) | crate::audit_forward::Target::Tcp(_))) && target != old {
        let detail = format!("Audit entries to {target} are not encrypted.");
        crate::risk::check(&app, crate::risk::FORWARD_CLEARTEXT, None, b.risk_ack.as_deref(), &detail, (&a.username, &ip_of(&addr)))?;
    }
    app.db.set_setting("audit.forward.target", &target)?;
    app.db.set_setting("audit.forward.tls_fingerprint", b.tls_fingerprint.trim())?;
    let what = if t.is_none() { "off".to_string() } else { crate::lists::shown_address(&target) };
    audit(&app, &a.username, &ip_of(&addr), "audit.forward", &what, "ok");
    Ok(Json(json!({ "ok": true })))
}

// ------------------------------------------------- alerts + syslog (G8, G18)

pub(crate) async fn alerts_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let c = crate::alerts::AlertCfg::load(&app);
    let g = |k: &str| app.db.setting(k).ok().flatten().unwrap_or_default();
    Ok(Json(json!({
        "webhook_url": c.webhook_url, "ntfy_url": c.ntfy_url,
        "smtp_url": c.smtp_url, "smtp_user": c.smtp_user, "smtp_password_set": !c.smtp_password.is_empty(),
        "email_from": c.email_from, "email_to": c.email_to, "min_level": c.min_level,
        "address_change": if c.address_change { "1" } else { "0" },
        "channels": c.channels(),
        "syslog_target": g("syslog.target"),
        "syslog_min_level": Some(g("syslog.min_level")).filter(|l| !l.is_empty()).unwrap_or_else(|| "info".into()),
    })))
}

/// Change alert destinations. Elevated: they decide where log text is sent.
pub(crate) async fn alerts_set(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Json(b): Json<serde_json::Map<String, Value>>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::SettingsManage)?;
    let mut changed = vec![];
    let mut writes = vec![];
    let ack = b.get("risk_ack").and_then(Value::as_str);
    // Item 13: removing a saved password is explicit; an empty field keeps it.
    let clear_pw = match b.get("clear_smtp_password") {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(_) => return Err(ApiErr::bad("clear_smtp_password: expected true or false")),
    };
    if clear_pw && b.get("smtp_password").and_then(Value::as_str).is_some_and(|p| !p.is_empty()) {
        return Err(ApiErr::bad("give a new SMTP password or remove the saved one, not both"));
    }
    let now = |k: &str| app.db.setting(k).ok().flatten().unwrap_or_default();
    let mut clear_text = vec![];
    for (k, v) in &b {
        if k == "risk_ack" || k == "clear_smtp_password" {
            continue;
        }
        let raw = v.as_str().ok_or_else(|| ApiErr::bad(format!("{k}: expected a string")))?;
        // A password as typed (item 16 F6); everything else trimmed.
        let v = if k == "smtp_password" { raw.to_string() } else { raw.trim().to_string() };
        match k.as_str() {
            "syslog_target" => {
                crate::syslog::normalize_target(&v).map_err(ApiErr::bad)?;
                if !v.is_empty() && v != now("syslog.target") {
                    clear_text.push(format!("Remote syslog to {v} uses plain UDP."));
                }
                writes.push(("syslog.target".to_string(), v));
            }
            "syslog_min_level" => {
                if !["info", "warn", "error"].contains(&v.as_str()) {
                    return Err(ApiErr::bad("syslog_min_level must be info, warn or error"));
                }
                writes.push(("syslog.min_level".to_string(), v));
            }
            "smtp_password" if v.is_empty() => {} // unchanged
            k if crate::alerts::KEYS.contains(&k) => {
                let v = crate::alerts::validate(k, &v).map_err(ApiErr::bad)?;
                if (k == "webhook_url" || k == "ntfy_url") && v.starts_with("http://") && v != now(&format!("alerts.{k}")) {
                    let host = v["http://".len()..].split(['/', '?', '#']).next().unwrap_or_default().to_string();
                    clear_text.push(format!("Alerts to http://{host} are not encrypted."));
                }
                writes.push((format!("alerts.{k}"), v));
            }
            other => return Err(ApiErr::bad(format!("unknown field {other}"))),
        }
    }
    if !clear_text.is_empty() {
        crate::risk::check(&app, crate::risk::FORWARD_CLEARTEXT, None, ack, &clear_text.join(" "), (&a.username, &ip_of(&addr)))?;
    }
    for (k, v) in writes {
        app.db.set_setting(&k, &v)?;
        changed.push(if k.contains("password") { format!("{k}=***") } else { format!("{k}={}", crate::config_schema::shown(&k, &v)) });
    }
    if clear_pw {
        app.db.set_setting("alerts.smtp_password", "")?;
        changed.push("alerts.smtp_password cleared".into());
    }
    audit(&app, &a.username, &ip_of(&addr), "alerts.change", &changed.join(", "), "ok");
    Ok(Json(json!({"ok": true})))
}

pub(crate) async fn alerts_test(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SettingsManage)?;
    let cfg = crate::alerts::AlertCfg::load(&app);
    if cfg.channels().is_empty() {
        return Err(ApiErr::bad("no alert destination configured"));
    }
    let ev = crate::events::Event {
        ts: crate::events::now_ms(),
        level: "warn".into(),
        source: "alerts".into(),
        message: format!("Test alert from {} (sent by {})", app.server_name(), a.username),
    };
    let res = crate::alerts::deliver(&cfg, &app.server_name(), &[ev]).await;
    let out: Vec<Value> = res.iter().map(|(c, r)| json!({ "channel": c, "ok": r.is_ok(), "error": r.as_ref().err() })).collect();
    let ok = res.iter().all(|(_, r)| r.is_ok());
    audit(&app, &a.username, &ip_of(&addr), "alerts.test", "", if ok { "ok" } else { "failed" });
    Ok(Json(json!({ "results": out })))
}

// ------------------------------------------------------ scheduled backups (G9)

#[derive(Deserialize)]
pub(crate) struct BackupSched {
    schedule: String,
    dir: Option<String>,
    keep: Option<usize>,
}

pub(crate) async fn backup_schedule(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<BackupSched>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SettingsManage)?;
    if !["off", "daily", "weekly"].contains(&b.schedule.as_str()) {
        return Err(ApiErr::bad("schedule must be off, daily or weekly"));
    }
    let dir = b.dir.unwrap_or_default().trim().to_string();
    if b.schedule != "off" && dir.is_empty() {
        return Err(ApiErr::bad("choose where backups go: a USB drive or network share is best"));
    }
    if dir.chars().any(|c| c.is_control()) || dir.contains("..") {
        return Err(ApiErr::bad("invalid directory"));
    }
    let keep = b.keep.unwrap_or(7);
    if !(1..=100).contains(&keep) {
        return Err(ApiErr::bad("keep must be 1–100"));
    }
    // Only once everything else is valid (external audit BKP-2).
    if !dir.is_empty() {
        // D97: inside a storage location; created for TapKVM if missing. Off
        // must work without the folder (a share that is gone), and each later
        // use of the folder checks it again.
        let ready = crate::api::hardware::prepare_storage_dir(&app, &dir).await;
        if b.schedule != "off" {
            ready?;
        }
    }
    app.db.set_setting("backup.schedule", &b.schedule)?;
    app.db.set_setting("backup.dir", &dir)?;
    app.db.set_setting("backup.keep", &keep.to_string())?;
    audit(&app, &a.username, &ip_of(&addr), "backup.schedule", &format!("{} {dir} keep {keep}", b.schedule), "ok");
    Ok(Json(crate::monitor::backup_status(&app)))
}

pub(crate) async fn backup_run(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    // As a backup by hand: it writes to the storage, and it deletes old backups.
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    flush_events(&app);
    let r = crate::monitor::backup_now(&app, "scheduled").await;
    let (what, result) = match &r {
        Ok(v) => (v["name"].as_str().unwrap_or_default(), "ok"),
        Err(e) => (e.as_str(), "failed"),
    };
    audit(&app, &a.username, &ip_of(&addr), "backup.run", what, result);
    r.map(Json).map_err(ApiErr::bad)
}

pub(crate) async fn input_rescan(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::InputControl)?;
    audit(&app, &a.username, &ip_of(&addr), "input.rescan", "", "ok");
    app.sup_tx.send(SupervisorCmd::Rescan).await?;
    Ok(Json(json!({"ok": true})))
}

pub(crate) async fn input_restart(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::InputControl)?;
    audit(&app, &a.username, &ip_of(&addr), "input.restart", "", "ok");
    app.sup_tx.send(SupervisorCmd::Restart).await?;
    Ok(Json(json!({"ok": true})))
}
