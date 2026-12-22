//! HTTPS routes: REST API, viewer WebSocket and the embedded web GUI.
//! Endpoint reference: `docs/PROTOCOL.md` § REST API.
//!
//! Auth: `Authorization: Bearer <token>` (apps) or the `tapkvm_session` cookie
//! (browser, admins only: D27). Cookie-authenticated state-changing requests
//! must send the `X-CSRF-Token` header from `/api/login` or `/api/session`.
//!
//! Serious actions (D30) additionally need an **elevated** web session:
//! `POST /api/elevate` with a TOTP code (or the password when the admin has no
//! TOTP) unlocks them for 20 minutes. Every security-relevant action is written
//! to the hash-chained audit trail (D33).

use crate::app::{App, SupervisorCmd};
use crate::auth;
use crate::db::{Session, unix_now};
use crate::netctl::NetdRequest;
use crate::perm::Perm;
use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State, WebSocketUpgrade};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use tapkvm_proto::api::{LoginRequest, LoginResponse, PairRequest};
use tracing::{info, warn};

mod admin_page;
pub(crate) mod ops;

type St = State<Arc<App>>;
type Ip = ConnectInfo<SocketAddr>;

// ---------------------------------------------------------------- sections
// Handlers live in one file per area (ROADMAP 3.8). Each starts with
// `use super::*;`, and everything is re-exported here so the router below and
// other modules (`crate::api::audit`, `crate::api::check_password`…) find
// them under the same names as before the split.
mod access_review;
mod compliance;
mod firewall;
pub(crate) mod hardware;
mod jobs;
mod logs;
mod notices;
mod public;
mod sessions;
pub(crate) mod settings;
mod status;
mod system;
mod tools;
mod tunnel;
mod update;
mod users;

pub(crate) use access_review::access_review;
pub(crate) use compliance::*;
pub(crate) use hardware::*;
pub(crate) use jobs::*;
pub(crate) use logs::*;
pub(crate) use public::*;
pub(crate) use sessions::*;
pub(crate) use settings::*;
pub(crate) use status::*;
pub(crate) use system::*;
pub(crate) use tools::*;
pub(crate) use update::*;
pub(crate) use users::*;

// ------------------------------------------------------------------ errors

#[derive(Debug)]
pub struct ApiErr(StatusCode, String, Option<&'static str>, Option<Value>);

impl ApiErr {
    /// The HTTP status it answers with.
    #[cfg(test)]
    pub fn status(&self) -> StatusCode {
        self.0
    }

    /// The message shown to the user.
    pub fn message(&self) -> &str {
        &self.1
    }
    pub fn bad(m: impl ToString) -> Self {
        Self(StatusCode::BAD_REQUEST, m.to_string(), None, None)
    }
    fn unauth() -> Self {
        Self(StatusCode::UNAUTHORIZED, "login required".into(), None, None)
    }
    fn forbidden(m: &str) -> Self {
        Self(StatusCode::FORBIDDEN, m.into(), None, None)
    }
    fn not_found() -> Self {
        Self(StatusCode::NOT_FOUND, "not found".into(), None, None)
    }
    fn elevation() -> Self {
        Self(
            StatusCode::FORBIDDEN,
            "this action needs elevation: confirm with your TOTP code (or password)".into(),
            Some("elevation_required"),
            None,
        )
    }
    /// 409 risk_required: the action goes ahead only when the caller resends it
    /// with `risk_ack` set to this code (accepted risks, `crate::risk`).
    pub(crate) fn risk(code: &'static str, reason: String) -> Self {
        Self(StatusCode::CONFLICT, reason.clone(), Some("risk_required"), Some(json!({ "risk": code, "reason": reason })))
    }
    /// 400 missing_hardware: the probe found no device for this feature
    /// (`crate::capabilities`); the page shows the reason.
    pub(crate) fn missing_hardware(feature: &str, reason: &str) -> Self {
        Self(
            StatusCode::BAD_REQUEST,
            format!("Not available on this hardware: {reason}"),
            Some("missing_hardware"),
            Some(json!({ "feature": feature, "reason": reason })),
        )
    }
    /// A wrong password inside an open session: 401 with a code, because a 401 without
    /// one tells the page that the session ended. Other answers stay as they are.
    fn wrong_password(self) -> Self {
        if self.0 == StatusCode::UNAUTHORIZED { Self(self.0, "wrong password".into(), Some("wrong_password"), None) } else { self }
    }
    fn unavailable(m: impl ToString) -> Self {
        Self(StatusCode::SERVICE_UNAVAILABLE, m.to_string(), None, None)
    }
}

impl<E: std::fmt::Display> From<E> for ApiErr {
    fn from(e: E) -> Self {
        Self(StatusCode::INTERNAL_SERVER_ERROR, e.to_string(), None, None)
    }
}

impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        let mut body = json!({ "error": self.1 });
        if let Some(code) = self.2 {
            body["code"] = code.into();
        }
        // Extra fields of the answer (an accepted-risk question: risk, reason).
        if let Some(Value::Object(extra)) = self.3 {
            for (k, v) in extra {
                body[k] = v;
            }
        }
        (self.0, Json(body)).into_response()
    }
}

type R<T = Json<Value>> = Result<T, ApiErr>;

// -------------------------------------------------------------------- auth

const COOKIE: &str = "tapkvm_session";

pub(crate) fn cookie_token(h: &HeaderMap) -> Option<String> {
    h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|kv| {
        let (k, v) = kv.trim().split_once('=')?;
        (k == COOKIE).then(|| v.to_string())
    })
}

fn bearer(h: &HeaderMap) -> Option<String> {
    h.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ").map(|s| s.trim().to_string())
}

/// `X-TapKVM-Background: 1`: a poll the admin page makes on its own (status,
/// statistics, viewers, connected devices), not something the user did.
fn background(h: &HeaderMap) -> bool {
    h.get("x-tapkvm-background").is_some_and(|v| v.as_bytes() == b"1")
}

/// Authenticated caller (any role). Enforces CSRF on cookie auth for mutating methods.
fn caller(app: &App, h: &HeaderMap, method: &Method) -> Result<(Session, String), ApiErr> {
    if let Some(t) = bearer(h) {
        let s = app.sessions.lookup(&t).filter(|s| s.kind == "device").ok_or_else(ApiErr::unauth)?;
        return Ok((s, t));
    }
    let t = cookie_token(h).ok_or_else(ApiErr::unauth)?;
    // The admin page's background polls are not activity (P-A1).
    let s = if background(h) { app.sessions.lookup_passive(&t) } else { app.sessions.lookup(&t) };
    let s = s.filter(|s| s.kind == "web").ok_or_else(ApiErr::unauth)?;
    if method != Method::GET && method != Method::HEAD {
        let csrf = h.get("x-csrf-token").and_then(|v| v.to_str().ok()).unwrap_or("");
        // Constant-time comparison (security review A9).
        let same = csrf.len() == s.csrf.len() && csrf.bytes().zip(s.csrf.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0;
        if csrf.is_empty() || !same {
            return Err(ApiErr::forbidden("missing or wrong CSRF token"));
        }
    }
    Ok((s, t))
}

/// Caller holding permission `p` (D49). App (device) tokens can only ever
/// watch: everything else needs a signed-in web session, so a 365-day app
/// token can't be used for the admin API. Serious permissions also need an
/// elevated session (D30).
pub(crate) fn need(app: &App, h: &HeaderMap, method: &Method, p: Perm) -> Result<Session, ApiErr> {
    let (s, _) = caller(app, h, method)?;
    if s.kind != "web" && p != Perm::StreamView {
        return Err(ApiErr::forbidden("sign in to the admin page for this (app sign-ins can only watch)"));
    }
    if !s.perms.contains(&p) {
        return Err(ApiErr::forbidden(&format!("you do not have the permission \"{}\" ({})", p.info().label, p.key())));
    }
    if p.needs_elevation() {
        if !s.elevated {
            return Err(ApiErr::elevation());
        }
        // D135: turned on while this session was elevated without an authenticator.
        if totp_required_but_missing(app, s.user_id) {
            return Err(totp_enrol_required());
        }
        renew(app, h, method);
    }
    Ok(s)
}

/// D137: `auth.require_totp` blocks this account outside the admin page: it
/// can make serious changes (holds a permission that needs elevation) and has
/// no authenticator. Remote Desktop, VNC, app sign-ins, pairing and taking
/// control refuse it; the admin page lets it in only to set one up.
pub(crate) fn mfa_blocked(app: &App, user_id: i64, perms: &crate::perm::PermSet) -> bool {
    crate::perm::admin_capable(perms) && totp_required_but_missing(app, user_id)
}

/// `auth.require_totp` is on and this account has no authenticator (D135).
pub(crate) fn totp_required_but_missing(app: &App, user_id: i64) -> bool {
    app.setting_bool("auth.require_totp", false) && !app.db.user_by_id(user_id).ok().flatten().is_some_and(|u| u.totp_enabled)
}

pub(crate) fn totp_enrol_required() -> ApiErr {
    ApiErr(
        StatusCode::FORBIDDEN,
        "this device needs an authenticator for serious changes. Set one up under Settings → Security (your account), then try again"
            .into(),
        Some("totp_enrol_required"),
        None,
    )
}

/// An elevated action restarts the elevation window (see `Sessions::renew_elevation`).
/// Reading (GET/HEAD) doesn't count: an open page that keeps listing files or
/// keys must not keep the session elevated after the admin walks away
/// (external audit SEC-2).
fn renew(app: &App, h: &HeaderMap, method: &Method) {
    if *method == Method::GET || *method == Method::HEAD {
        return;
    }
    if let Some(t) = cookie_token(h) {
        app.sessions.renew_elevation(&t);
    }
}

/// Like [`need`], and always elevated (for serious actions under a
/// permission that isn't serious by itself, e.g. alert destinations).
pub(crate) fn need_elev(app: &App, h: &HeaderMap, method: &Method, p: Perm) -> Result<Session, ApiErr> {
    let s = need(app, h, method, p)?;
    if !s.elevated {
        return Err(ApiErr::elevation());
    }
    if totp_required_but_missing(app, s.user_id) {
        return Err(totp_enrol_required());
    }
    renew(app, h, method);
    Ok(s)
}

/// `users.manage`, elevated when `serious`: the change touches someone who can
/// use the admin page, or gives/takes admin-page access (D30, D49). Managing
/// watch-only accounts stays routine.
fn need_users(app: &App, h: &HeaderMap, method: &Method, serious: bool) -> Result<Session, ApiErr> {
    if serious { need_elev(app, h, method, Perm::UsersManage) } else { need(app, h, method, Perm::UsersManage) }
}

/// No privilege escalation (SOC 2, DECISIONS.md D60): nobody can grant a
/// permission they don't hold themselves. `grant` = the permissions a group or
/// a user's access would carry.
fn within(actor: &Session, grant: &crate::perm::PermSet, what: &str) -> Result<(), ApiErr> {
    let missing: Vec<&str> = grant.difference(&actor.perms).map(|p| p.key()).collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(ApiErr::forbidden(&format!("{what} needs permissions that you do not have yourself: {}", missing.join(", "))))
    }
}

/// Nobody can act on an account that holds permissions they don't (change its
/// access or password, disable, delete, sign in as it, end its devices) (D60).
/// Your own account is always fine here; other rules cover self-changes.
fn not_above(app: &App, actor: &Session, target: i64) -> Result<(), ApiErr> {
    if target == actor.user_id {
        return Ok(());
    }
    within(actor, &app.db.user_perms(target)?, "acting on this account")
}

/// The caller's own session token (empty if none), e.g. to keep it when ending others.
fn tok_of(app: &App, h: &HeaderMap, m: &Method) -> String {
    caller(app, h, m).map(|(_, t)| t).unwrap_or_default()
}

/// Can this user use the admin page (any permission beyond watching)?
fn has_web_access(app: &App, uid: i64) -> Result<bool, ApiErr> {
    Ok(crate::perm::web_access(&app.db.user_perms(uid)?))
}

/// A signed-in web user acting on their own account (password, authenticator,
/// own sessions). `elevate`: also require an elevated session.
fn own(app: &App, h: &HeaderMap, method: &Method, elevate: bool) -> Result<(Session, String), ApiErr> {
    let (s, tok) = caller(app, h, method)?;
    if s.kind != "web" || !crate::perm::web_access(&s.perms) {
        return Err(ApiErr::forbidden("admin page sign-ins only"));
    }
    if elevate && !s.elevated {
        return Err(ApiErr::elevation());
    }
    Ok((s, tok))
}

/// Fuzzing: every request body type of the admin API, from any JSON, plus the
/// checks that run on them before anything is stored.
#[cfg(any(fuzzing, test))]
pub(crate) fn fuzz_bodies(v: &serde_json::Value) {
    macro_rules! parse {
        ($($t:ty),*) => { $( let _ = serde_json::from_value::<$t>(v.clone()); )* };
    }
    parse!(
        users::GroupBody,
        users::NewUser,
        users::UpdUser,
        users::NewClient,
        users::Rename,
        public::LoginCode,
        sessions::SessId,
        sessions::Elevate,
        admin_page::Confirm,
        admin_page::RemoteSet,
        sessions::PwChange,
        sessions::Code,
        settings::SetSettings,
        settings::TlsCiphers,
        settings::PlainSet,
        settings::RdpSet,
        settings::ModuleSet,
        settings::TerminalSet,
        settings::SignInRules,
        settings::StorageBody,
        settings::AuditForwardSet,
        settings::BackupSched
    );
    if let Ok(t) = serde_json::from_value::<crate::sessions_cfg::SessionTimes>(v.clone()) {
        let _ = t.validate();
    }
    if let (Some(p), Some(u)) = (v["password"].as_str(), v["username"].as_str()) {
        let _ = crate::auth::password_problem(p, u, 8);
        let _ = crate::auth::valid_username(u);
    }
}

/// A new password from the admin page (D135, D142): the length limits are
/// hard; a weak password (common, the user name, a straight run) is asked
/// about each time (accepted risk `password.weak`).
pub(crate) fn password_allowed(app: &App, p: &str, username: &str, ack: Option<&str>, who: (&str, &str)) -> Result<(), ApiErr> {
    if let Some(why) = auth::password_length_problem(p, auth::password_min(&app.db)) {
        return Err(ApiErr::bad(why));
    }
    if let Some(why) = auth::password_weakness(p, username) {
        let mut c = why.chars();
        let sentence = c.next().map(|f| format!("{}{}.", f.to_uppercase(), c.as_str())).unwrap_or_default();
        crate::risk::check(app, crate::risk::PASSWORD_WEAK, None, ack, &sentence, who)?;
    }
    Ok(())
}

/// Append to the audit trail (and the operational log).
/// A connection refused before sign-in (VNC, Remote Desktop; D142). Logged
/// once per address, event and window of the address limiter, with how many
/// were left out before: a scan or a reconnect loop used to write one audit
/// row per attempt. Refusals of addresses outside the home network and VPN
/// also count as failed attempts, so such an address is soon dropped
/// silently by the limiter.
#[cfg(any(feature = "rdp", feature = "vnc"))] // only the RDP and VNC sign-ins refuse this way
pub fn audit_refusal(app: &App, ip: &str, action: &str, reason: &str) {
    if ip.parse().is_ok_and(|a| !crate::ha::is_local(a)) {
        app.login_ip.fail(&auth::limit_key(ip));
    }
    let Some(quiet) = app.login_ip.refusal(&format!("{action}|{ip}")) else { return };
    let mins = app.login_ip.window().as_secs() / 60;
    let note = match quiet {
        0 => format!("{reason} (repeats from this address are logged once per {mins} minutes)"),
        n => format!("{reason} ({n} more from this address in the previous {mins} minutes were not logged)"),
    };
    audit(app, "-", ip, action, "", &note);
}

pub fn audit(app: &App, actor: &str, ip: &str, action: &str, target: &str, result: &str) {
    // Bounded fields: unauthenticated input (usernames) ends up here, and the
    // audit table is kept for a year (security review A1).
    let cut = |s: &str, n: usize| -> String { s.chars().filter(|c| !c.is_control()).take(n).collect() };
    let (actor, target, result) = (cut(actor, 64), cut(target, 300), cut(result, 200));
    let (actor, target, result) = (actor.as_str(), target.as_str(), result.as_str());
    if result == "ok" {
        info!("AUDIT {actor}@{ip}: {action} {target}");
    } else {
        warn!("AUDIT {actor}@{ip}: {action} {target} -> {result}");
    }
    if let Err(e) = app.db.audit(actor, ip, action, target, result) {
        tracing::error!("audit write failed: {e}");
    }
}

fn ip_of(a: &SocketAddr) -> String {
    a.ip().to_string()
}

// ------------------------------------------------------------------ router

pub fn router(app: Arc<App>) -> Router {
    let big = DefaultBodyLimit::disable();
    Router::new()
        .route("/api/info", get(info_h))
        .route("/api/storage", get(storage_get).post(storage_set))
        .route("/api/session-times", get(session_times_get).post(session_times_set))
        .route("/api/sign-in-rules", get(sign_in_rules_get).post(sign_in_rules_set))
        .route("/api/stream/plain", get(plain_get).post(plain_set))
        .route("/api/rdp", get(rdp_get).post(rdp_set))
        .route("/api/vnc", get(vnc_get).post(vnc_set))
        .route("/api/terminal", get(terminal_get).post(terminal_set))
        .route("/api/system/modules", get(modules_get).post(modules_set))
        .route("/api/system/packages", get(packages_get))
        .route("/api/terminal/token", post(terminal_token))
        .route("/api/terminal/ws", get(terminal_ws))
        .route("/api/stream/plain-token", post(plain_token))
        .route("/api/tls/ciphers", get(tls_ciphers_get).post(tls_ciphers_set))
        .route("/api/login", post(login))
        .route("/api/pair", post(pair))
        .route("/api/login/code", post(login_code))
        .route("/api/logout", post(logout))
        .route("/api/session", get(session_h))
        .route("/api/session/stream-token", post(stream_token))
        .route("/api/sessions", get(sessions_list))
        .route("/api/sessions/revoke", post(sessions_revoke))
        .route("/api/sessions/revoke-others", post(sessions_revoke_others))
        .route("/api/admin-page", get(admin_page::admin_page_get))
        .route("/api/admin-page/open", post(admin_page::admin_page_open))
        .route("/api/admin-page/remote", post(admin_page::admin_page_set))
        .route("/api/elevate", post(elevate))
        .route("/api/elevate/drop", post(elevate_drop))
        .route("/api/me/password", post(change_own_password))
        .route("/api/me/totp/setup", post(totp_setup))
        .route("/api/me/totp/enable", post(totp_enable))
        .route("/api/me/totp/disable", post(totp_disable))
        .route("/api/me/totp/recovery-codes", post(totp_recovery_codes))
        .route("/api/status", get(status))
        .route("/api/system/stats", get(system_stats))
        .route("/api/health", get(jobs::health_get))
        .route("/api/hardware-trust", get(jobs::hardware_trust_get))
        .route("/api/stream", get(ws_upgrade))
        .route("/api/viewers", get(viewers))
        .route("/api/viewers/{id}/kick", post(kick_viewer))
        .route("/api/users", get(list_users).post(create_user))
        .route("/api/perms", get(perms_catalogue))
        .route("/api/groups", post(group_create))
        .route("/api/groups/{id}", post(group_update).delete(group_delete))
        .route("/api/users/{id}", post(update_user).delete(delete_user))
        .route("/api/users/{id}/pairing", post(new_pairing))
        .route("/api/clients", post(create_client))
        .route("/api/devices", get(list_devices))
        .route("/api/devices/{id}/revoke", post(revoke_device))
        .route("/api/devices/{id}/rename", post(rename_device))
        .route("/api/devices/{id}", delete(delete_device))
        .route("/api/events", get(events))
        .route("/api/events/live", get(events_live))
        .route("/api/events/download", get(events_download))
        .route("/api/audit", get(audit_list))
        .route("/api/audit/verify", get(audit_verify))
        .route("/api/audit/download", get(audit_download))
        .route("/api/settings", get(get_settings).post(set_settings))
        .route("/api/alerts", get(alerts_get).post(alerts_set))
        .route("/api/alerts/test", post(alerts_test))
        .route("/api/backup/schedule", post(backup_schedule))
        .route("/api/backup/run", post(backup_run))
        .route("/api/ha", get(ops::ha_get).post(ops::ha_set))
        .route("/api/ha/logins", post(ops::ha_login_create))
        .route("/api/ha/logins/{id}", delete(ops::ha_login_delete))
        .route("/api/kvm", get(ops::kvm_get).post(ops::kvm_set))
        .route("/api/kvm/release", post(ops::kvm_release))
        .route("/api/kvm/test", post(ops::kvm_test))
        .route("/api/console", get(ops::console_get).post(ops::console_set))
        .route("/api/console/token", post(ops::console_token))
        .route("/api/console/ws", get(ops::console_ws))
        .route("/api/power", get(ops::power_get).post(ops::power_set))
        .route("/api/power/action", post(ops::power_action))
        .route("/api/power/gpio", get(ops::power_gpio))
        .route("/api/power/test-led", post(ops::power_test_led))
        .route("/api/firewall", get(firewall::firewall_get).post(firewall::firewall_set))
        .route("/api/firewall/confirm", post(firewall::firewall_confirm))
        .route("/api/tunnel", get(tunnel::tunnel_get).post(tunnel::tunnel_set))
        .route("/api/notices", get(notices::notices_get))
        .route("/api/notices/read", post(notices::notices_read))
        .route("/api/notices/dismiss", post(notices::notices_dismiss))
        .route("/api/tunnel/update", post(tunnel::tunnel_update))
        .route("/api/kvm/media", get(ops::kvm_media_get))
        .route("/api/kvm/media/insert", post(ops::kvm_media_insert))
        .route("/api/kvm/media/eject", post(ops::kvm_media_eject))
        .route("/api/kvm/media/upload", post(ops::kvm_media_upload).layer(big))
        .route("/api/kvm/media/images/{name}", delete(ops::kvm_media_delete))
        .route("/api/kvm/macros", get(ops::kvm_macros).post(ops::kvm_macro_save))
        .route("/api/kvm/macros/{name}", delete(ops::kvm_macro_delete))
        .route("/api/capabilities", get(ops::capabilities_get))
        .route("/api/risk", get(ops::risk_list))
        .route("/api/risk/reset", post(ops::risk_reset))
        .route("/api/recording", get(ops::recording_status))
        .route("/api/recording/start", post(ops::recording_start))
        .route("/api/recording/stop", post(ops::recording_stop))
        .route("/api/recording/download", get(ops::recording_download))
        .route("/api/recording/view", get(ops::recording_view))
        .route("/api/recording/delete", post(ops::recording_delete))
        .route("/metrics", get(ops::metrics))
        .route("/api/metrics/token", post(ops::metrics_token))
        .route("/api/system/tls", post(ops::tls_upload))
        .route("/api/system/tls/self-signed", post(ops::tls_self_signed))
        .route("/api/clock", get(ops::clock_get))
        .route("/api/clock/settings", post(ops::clock_settings))
        .route("/api/clock/set", post(ops::clock_set))
        .route("/api/clock/sync", post(ops::clock_sync))
        .route("/api/client/update", get(ops::client_update))
        .route("/api/client/download/{platform}", get(ops::client_download))
        .route("/api/client/builds", get(ops::client_builds))
        .route("/api/input/rescan", post(input_rescan))
        .route("/api/input/restart", post(input_restart))
        .route("/api/wifi", get(wifi_status))
        .route("/api/wifi/scan", post(wifi_scan))
        .route("/api/wifi/connect", post(wifi_connect))
        .route("/api/wifi/forget", post(wifi_forget))
        .route("/api/hotspot", post(hotspot_set))
        .route("/api/hotspot/start", post(hotspot_start))
        .route("/api/hotspot/stop", post(hotspot_stop))
        .route("/api/system/reboot", post(reboot))
        .route("/api/system/restart", post(restart))
        .route("/api/system/flush", post(flush_db))
        .route("/api/backups", get(backups_list).post(backups_create))
        .route("/api/backups/download", get(backups_download))
        .route("/api/backups/delete", post(backups_delete))
        .route("/api/audit/forward", get(audit_forward_get).post(audit_forward_set))
        .route("/api/access-review", get(access_review))
        .route("/api/backups/upload", post(backups_upload).layer(DefaultBodyLimit::disable()))
        .route("/api/backups/restore", post(backups_restore))
        .route("/api/backups/restore/apply", post(backups_restore_apply))
        .route("/api/backups/recovery", post(backups_recovery))
        .route("/api/system/restore", post(restore).layer(big))
        .route("/api/update", get(update_status).post(update_apply).layer(big))
        .route("/api/update/github", get(update_github_check).post(update_github_install))
        .route("/api/update/github/settings", post(update_github_settings))
        .route("/api/update/rollback", post(update_rollback))
        .route("/api/system/diagnostics", get(diagnostics))
        .route("/api/ssh/users", get(ssh_users))
        .route("/api/ssh/keys", get(ssh_keys).post(ssh_key_add))
        .route("/api/ssh/keys/delete", post(ssh_key_delete))
        .route("/api/ssh/keys/download", get(ssh_keys_download))
        .route("/api/ssh/keygen", post(ssh_keygen))
        .route("/api/ssh/settings", post(ssh_settings))
        .route("/api/linux-users", post(linux_user_create))
        .route("/api/linux-users/sudo", post(linux_user_sudo))
        .route("/api/compliance", get(compliance_get))
        .route("/api/connected", get(connected_get))
        .route("/api/system/hardware", get(hardware_get))
        .route("/api/system/hardware/download", get(hardware_download))
        .route("/api/shares", get(shares_get).post(share_save))
        .route("/api/shares/{name}", delete(share_delete))
        .route("/api/storage/locations", get(storage_locations))
        .route("/api/usb", get(usb_get).post(usb_add))
        .route("/api/usb/{id}", delete(usb_remove))
        .route("/api/compliance/fix", post(compliance_fix))
        .route("/api/tools", get(tools_get))
        .route("/api/tools/remove", post(tool_remove))
        .route("/api/fail2ban", get(fail2ban_get))
        .route("/api/fail2ban/unban", post(fail2ban_unban))
        .route("/api/fail2ban/settings", post(fail2ban_settings))
        .route("/api/needrestart", get(needrestart_get))
        .route("/api/needrestart/restart", post(needrestart_restart))
        .route("/api/needrestart/mode", post(needrestart_mode))
        .route("/api/listbugs", get(listbugs_get).post(listbugs_check))
        .route("/api/compliance/lynis", get(lynis_page).post(lynis_accept))
        .route("/api/lynis", get(lynis_page))
        .route("/api/lynis/reports/{id}", delete(lynis_delete))
        .route("/api/jobs", get(jobs_get))
        .route("/api/jobs/{id}", post(job_set))
        .route("/api/jobs/{id}/run", post(job_run))
        .route("/api/automations", get(automations_get))
        .route("/api/automations/{id}", post(automation_set))
        .route("/api/linux-users/delete", post(linux_user_delete))
        .route("/api/linux-users/password", post(linux_user_password))
        .route("/api/files/list", get(files_list))
        .route("/api/files/download", get(files_download))
        .route("/api/files/view", get(files_view))
        .route("/api/files/upload", post(files_upload).layer(big))
        .route("/api/files/mkdir", post(files_mkdir))
        .route("/api/files/rename", post(files_rename))
        .route("/api/files/delete", post(files_delete))
        .fallback(crate::web::static_handler)
        .layer(axum::middleware::from_fn(finish_actions))
        .layer(axum::middleware::from_fn(crate::web::no_crawlers))
        .with_state(app)
}

/// Middleware: a request that changes something runs to its end, also when the
/// client goes away. The root helper finishes its work in any case, so the
/// audit entry that follows must be written. An upload still ends: its body does.
async fn finish_actions(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    if matches!(*req.method(), Method::GET | Method::HEAD) {
        return next.run(req).await;
    }
    // The mark of a tunnelled request does not follow into a new task.
    let run =
        if crate::tunnel::tunnelled() { tokio::spawn(crate::tunnel::as_tunnelled(next.run(req))) } else { tokio::spawn(next.run(req)) };
    run.await.unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

// ------------------------------------------------------------- netd helpers

async fn netd(app: &App, req: NetdRequest) -> R {
    let r = app.netd.request(&req).await.map_err(ApiErr::unavailable)?;
    if !r.ok {
        return Err(ApiErr::bad(r.error.unwrap_or_else(|| "failed".into())));
    }
    Ok(Json(r.data))
}

/// netd call + audit line with the outcome.
async fn netd_audited(app: &App, actor: &str, ip: &str, action: &str, target: &str, req: NetdRequest) -> R {
    let r = netd(app, req).await;
    audit(
        app,
        actor,
        ip,
        action,
        target,
        match &r {
            Ok(_) => "ok",
            Err(e) => &e.1,
        },
    );
    r
}

#[cfg(unix)]
async fn netd_download(app: &App, req: NetdRequest, fallback_name: &str) -> Result<Response, ApiErr> {
    let (head, reader) = app.netd.download(&req).await.map_err(ApiErr::unavailable)?;
    if !head.ok {
        return Err(ApiErr::bad(head.error.unwrap_or_else(|| "failed".into())));
    }
    let name = head.data["name"].as_str().unwrap_or(fallback_name).to_string();
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(reader));
    let mut resp = attachment(&name, "application/octet-stream", body);
    if let Some(size) = head.data["size"].as_u64() {
        resp.headers_mut().insert(header::CONTENT_LENGTH, size.into());
    }
    Ok(resp)
}

/// A viewer answer streamed from the root helper (`NetdRequest::FileView`).
#[cfg(unix)]
async fn netd_view(app: &App, req: NetdRequest) -> Result<Response, ApiErr> {
    let (head, reader) = app.netd.download(&req).await.map_err(ApiErr::unavailable)?;
    if !head.ok {
        return Err(ApiErr::bad(head.error.unwrap_or_else(|| "failed".into())));
    }
    let name = head.data["name"].as_str().unwrap_or("file").to_string();
    let total = head.data["size"].as_u64().unwrap_or(0);
    let plan: crate::httprange::Plan = serde_json::from_value(head.data["plan"].clone()).map_err(|e| ApiErr::unavailable(e.to_string()))?;
    let body = match plan {
        crate::httprange::Plan::Unsatisfiable => Body::empty(),
        _ => Body::from_stream(tokio_util::io::ReaderStream::new(reader)),
    };
    crate::httprange::head(&name, total, plan).body(body).map_err(|e| ApiErr::unavailable(e.to_string()))
}

#[cfg(not(unix))]
async fn netd_view(_app: &App, _req: NetdRequest) -> Result<Response, ApiErr> {
    Err(ApiErr::unavailable("only available on Linux"))
}

#[cfg(not(unix))]
async fn netd_download(_app: &App, _req: NetdRequest, _n: &str) -> Result<Response, ApiErr> {
    Err(ApiErr::unavailable("only available on Linux"))
}

fn content_length(h: &HeaderMap) -> Result<u64, ApiErr> {
    h.get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| ApiErr(StatusCode::LENGTH_REQUIRED, "Content-Length required".into(), None, None))
}

#[cfg(unix)]
async fn netd_upload(app: &App, req: NetdRequest, body: Body) -> R {
    let r = app.netd.upload(&req, body.into_data_stream()).await.map_err(ApiErr::unavailable)?;
    if !r.ok {
        return Err(ApiErr::bad(r.error.unwrap_or_else(|| "failed".into())));
    }
    Ok(Json(r.data))
}

#[cfg(not(unix))]
async fn netd_upload(_app: &App, _req: NetdRequest, _body: Body) -> R {
    Err(ApiErr::unavailable("only available on Linux"))
}
