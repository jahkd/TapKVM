//! HTTPS routes: REST API, viewer WebSocket and the embedded web GUI.
//! Endpoint reference: `docs/PROTOCOL.md` § REST API.
//!
//! Auth: `Authorization: Bearer <token>` (apps) or the `tapkvm_session` cookie
//! (browser, admins only — D27). Cookie-authenticated state-changing requests
//! must send the `X-CSRF-Token` header from `/api/login` or `/api/session`.
//!
//! Very serious actions (D30) additionally need an **elevated** web session:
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
use tracing::{info, warn};
use tapkvm_proto::api::{LoginRequest, LoginResponse, PairRequest};

#[path = "api_ops.rs"]
pub(crate) mod ops;

type St = State<Arc<App>>;
type Ip = ConnectInfo<SocketAddr>;

// ------------------------------------------------------------------ errors

pub struct ApiErr(StatusCode, String, Option<&'static str>);

impl ApiErr {
    pub fn bad(m: impl ToString) -> Self {
        Self(StatusCode::BAD_REQUEST, m.to_string(), None)
    }
    fn unauth() -> Self {
        Self(StatusCode::UNAUTHORIZED, "login required".into(), None)
    }
    fn forbidden(m: &str) -> Self {
        Self(StatusCode::FORBIDDEN, m.into(), None)
    }
    fn not_found() -> Self {
        Self(StatusCode::NOT_FOUND, "not found".into(), None)
    }
    fn elevation() -> Self {
        Self(
            StatusCode::FORBIDDEN,
            "this action needs elevation: confirm with your TOTP code (or password)".into(),
            Some("elevation_required"),
        )
    }
    fn unavailable(m: impl ToString) -> Self {
        Self(StatusCode::SERVICE_UNAVAILABLE, m.to_string(), None)
    }
}

impl<E: std::fmt::Display> From<E> for ApiErr {
    fn from(e: E) -> Self {
        Self(StatusCode::INTERNAL_SERVER_ERROR, e.to_string(), None)
    }
}

impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        let mut body = json!({ "error": self.1 });
        if let Some(code) = self.2 {
            body["code"] = code.into();
        }
        (self.0, Json(body)).into_response()
    }
}

type R<T = Json<Value>> = Result<T, ApiErr>;

// -------------------------------------------------------------------- auth

const COOKIE: &str = "tapkvm_session";

fn cookie_token(h: &HeaderMap) -> Option<String> {
    h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|kv| {
        let (k, v) = kv.trim().split_once('=')?;
        (k == COOKIE).then(|| v.to_string())
    })
}

fn bearer(h: &HeaderMap) -> Option<String> {
    h.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ").map(|s| s.trim().to_string())
}

/// Authenticated caller (any role). Enforces CSRF on cookie auth for mutating methods.
fn caller(app: &App, h: &HeaderMap, method: &Method) -> Result<(Session, String), ApiErr> {
    if let Some(t) = bearer(h) {
        let s = app.sessions.lookup(&t).filter(|s| s.kind == "device").ok_or_else(ApiErr::unauth)?;
        return Ok((s, t));
    }
    let t = cookie_token(h).ok_or_else(ApiErr::unauth)?;
    let s = app.sessions.lookup(&t).filter(|s| s.kind == "web").ok_or_else(ApiErr::unauth)?;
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
        return Err(ApiErr::forbidden(&format!("you don't have the permission \"{}\" ({})", p.info().label, p.key())));
    }
    if p.needs_elevation() && !s.elevated {
        return Err(ApiErr::elevation());
    }
    Ok(s)
}

/// Like [`need`], and always elevated (for serious actions under a
/// permission that isn't serious by itself, e.g. alert destinations).
pub(crate) fn need_elev(app: &App, h: &HeaderMap, method: &Method, p: Perm) -> Result<Session, ApiErr> {
    let s = need(app, h, method, p)?;
    if !s.elevated {
        return Err(ApiErr::elevation());
    }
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
        Err(ApiErr::forbidden(&format!("{what} needs permissions you don't have yourself: {}", missing.join(", "))))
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

/// Append to the audit trail (and the operational log).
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
        .route("/api/stream/plain", get(plain_get).post(plain_set))
        .route("/api/rdp", get(rdp_get).post(rdp_set))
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
        .route("/api/elevate", post(elevate))
        .route("/api/elevate/drop", post(elevate_drop))
        .route("/api/me/password", post(change_own_password))
        .route("/api/me/totp/setup", post(totp_setup))
        .route("/api/me/totp/enable", post(totp_enable))
        .route("/api/me/totp/disable", post(totp_disable))
        .route("/api/me/totp/recovery-codes", post(totp_recovery_codes))
        .route("/api/status", get(status))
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
        .route("/api/recording", get(ops::recording_status))
        .route("/api/recording/start", post(ops::recording_start))
        .route("/api/recording/stop", post(ops::recording_stop))
        .route("/api/recording/download", get(ops::recording_download))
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
        .route("/api/system/backup", get(backup))
        .route("/api/system/restore", post(restore).layer(big))
        .route("/api/system/update", post(update).layer(big))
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
        .route("/api/shares", get(shares_get).post(share_save))
        .route("/api/shares/{name}", delete(share_delete))
        .route("/api/compliance/fix", post(compliance_fix))
        .route("/api/linux-users/delete", post(linux_user_delete))
        .route("/api/linux-users/password", post(linux_user_password))
        .route("/api/files/list", get(files_list))
        .route("/api/files/download", get(files_download))
        .route("/api/files/upload", post(files_upload).layer(big))
        .route("/api/files/mkdir", post(files_mkdir))
        .route("/api/files/rename", post(files_rename))
        .route("/api/files/delete", post(files_delete))
        .fallback(crate::web::static_handler)
        .layer(axum::middleware::from_fn(crate::web::no_crawlers))
        .with_state(app)
}

// ------------------------------------------------------------------- public

/// Public, before sign-in: only what an app needs to pin the certificate and
/// check compatibility. No software version: it would tell an attacker which
/// known flaws to try (signed-in admins see it in `/api/status`).
async fn info_h(State(app): St) -> Json<Value> {
    Json(json!({
        "name": app.server_name,
        "protocol": tapkvm_proto::PROTOCOL_VERSION,
        "fingerprint": app.tls_fingerprint,
    }))
}

pub(crate) async fn check_password(app: &Arc<App>, username: &str, password: &str, ip: &str) -> Result<crate::db::User, ApiErr> {
    // Real usernames are ≤ 32 characters, passwords ≤ 128 (security review A1:
    // huge values would otherwise fill memory and the audit trail).
    if username.chars().count() > 64 || password.len() > 1024 {
        return Err(ApiErr::bad("username or password too long"));
    }
    let ukey = format!("u:{}", username.to_lowercase());
    // The per-username lock doesn't apply from an address this user signed in
    // from successfully before (review A6: otherwise anyone could keep an admin
    // locked out); the per-address limit still does.
    let known = app.login_known.contains(&format!("{ukey}|{ip}"));
    if !app.login_ip.allowed(ip) || (!known && !app.login_user.allowed(&ukey)) {
        // Audit the first refusal per key and window only (review A1).
        if app.login_ip.first_refusal(ip) | app.login_user.first_refusal(&ukey) {
            audit(app, username, ip, "login", "", "throttled (further attempts in this window are not logged)");
        }
        return Err(ApiErr(StatusCode::TOO_MANY_REQUESTS, "too many failed attempts; try again in 10 minutes".into(), None));
    }
    let user = app.db.user_by_name(username)?;
    let pw = password.to_string();
    // At most two argon2 checks at once (App::password_checks; each about 1 s and 8 MiB on a
    // Pi Zero): a burst of attempts or repeated clicks then waits its turn
    // instead of slowing every check down; after 10 s of waiting: "busy".
    let _permit = match tokio::time::timeout(std::time::Duration::from_secs(10), app.password_checks.acquire()).await {
        Ok(Ok(p)) => p,
        _ => {
            return Err(ApiErr(
                StatusCode::SERVICE_UNAVAILABLE,
                "the box is busy checking other sign-ins; try again in a moment".into(),
                None,
            ));
        }
    };
    let ok = match &user {
        Some(u) => {
            let h = u.pw_hash.clone();
            tokio::task::spawn_blocking(move || auth::verify_password(&h, &pw)).await?
        }
        None => {
            tokio::task::spawn_blocking(move || auth::dummy_verify(&pw)).await?;
            false
        }
    };
    match user {
        Some(u) if ok && !u.disabled => {
            app.login_ip.success(ip);
            app.login_user.success(&ukey);
            app.login_known.insert(&format!("{ukey}|{ip}"));
            Ok(u)
        }
        _ => {
            app.login_ip.fail(ip);
            app.login_user.fail(&ukey);
            audit(app, username, ip, "login", "", "failed: wrong username or password");
            Err(ApiErr(StatusCode::UNAUTHORIZED, "wrong username or password".into(), None))
        }
    }
}

/// Verify a TOTP code — or a one-time recovery code (G3) — for `uid`, with
/// replay protection. Returns Ok(()) if valid.
pub(crate) fn check_totp(app: &App, uid: i64, code: &str, ip: &str) -> Result<(), ApiErr> {
    check_totp_at(app, uid, code, ip, unix_now() as u64)
}

/// [`check_totp`] at an explicit time (the browser's, when our clock is untrusted; D40).
fn check_totp_at(app: &App, uid: i64, code: &str, ip: &str, at: u64) -> Result<(), ApiErr> {
    check_totp_inner(app, uid, code, ip, at, false)
}

/// `allow_last_step`: also accept the most recently used code (only for a
/// confirmation inside an already elevated session — the user just typed it
/// to elevate and the authenticator has not shown a new one yet).
fn check_totp_inner(app: &App, uid: i64, code: &str, ip: &str, at: u64, allow_last_step: bool) -> Result<(), ApiErr> {
    let (secret, enabled, last) = app.db.totp(uid)?;
    let last = if allow_last_step { last - 1 } else { last };
    if enabled && code.trim().is_empty() {
        // Nothing entered (e.g. a password sent instead): not a guess, don't count it.
        return Err(ApiErr(StatusCode::UNAUTHORIZED, "enter the code from your authenticator app".into(), Some("totp_required")));
    }
    let secret = secret.filter(|_| enabled).ok_or_else(|| ApiErr::bad("TOTP is not enabled"))?;
    let key = format!("totp:{uid}");
    if !app.totp_limit.allowed(&key) {
        return Err(ApiErr(
            StatusCode::TOO_MANY_REQUESTS,
            "too many wrong authenticator codes; try again in 10 minutes".into(),
            Some("totp_throttled"),
        ));
    }
    let r = verify_second_factor(app, uid, &secret, last, code, ip, at);
    match &r {
        Ok(()) => app.totp_limit.success(&key),
        Err(_) => app.totp_limit.fail(&key),
    }
    r
}

fn verify_second_factor(app: &App, uid: i64, secret: &str, last: i64, code: &str, ip: &str, at: u64) -> Result<(), ApiErr> {
    if let Some(rc) = auth::normalize_recovery(code) {
        let name = app.db.user_by_id(uid)?.map(|u| u.username).unwrap_or_default();
        if app.db.use_recovery_code(uid, &auth::token_hash(&rc))? {
            let left = app.db.recovery_codes_left(uid)?;
            audit(app, &name, ip, "totp.recovery_code", &format!("{left} left"), "ok");
            if left <= 2 {
                warn!("{name} has only {left} TOTP recovery codes left; generate new ones in Security");
            }
            return Ok(());
        }
        audit(app, &name, ip, "totp.recovery_code", "", "failed: unknown or used code");
        return Err(ApiErr(StatusCode::UNAUTHORIZED, "unknown or already used recovery code".into(), Some("totp_invalid")));
    }
    match crate::totp::verify(secret, code, at, last) {
        Some(step) => {
            app.db.set_totp_last_step(uid, step)?;
            Ok(())
        }
        None => {
            let mut msg = String::from("wrong or already used TOTP code");
            if let Some(w) = crate::clock::status_for(&app.clock).warning {
                msg.push_str(" — note: ");
                msg.push_str(&w);
            }
            Err(ApiErr(StatusCode::UNAUTHORIZED, msg, Some("totp_invalid")))
        }
    }
}

async fn login(State(app): St, ConnectInfo(addr): Ip, h: HeaderMap, Json(req): Json<LoginRequest>) -> Result<Response, ApiErr> {
    let recv_ms = crate::events::now_ms();
    let ip = ip_of(&addr);
    let user = check_password(&app, &req.username, &req.password, &ip).await?;
    // D40: an admin's browser time counts while our own clock is untrusted.
    let browser_ms = req
        .client_time_ms
        .filter(|_| req.device.is_none() && !user.disabled && crate::perm::web_access(&app.db.user_perms(user.id).unwrap_or_default()))
        .filter(|_| !app.clock.trusted(unix_now()) && crate::timefix::TimeSettings::load(&app).browser_fix)
        .filter(|t| *t / 1000 >= crate::clock::EARLIEST_SANE);
    // How the second factor relates to the clocks (D40): a code valid at OUR time
    // proves our clock is right (±30 s), one valid only at the browser's time
    // proves the browser's clock is.
    let mut totp_at_server = false;
    let mut totp_at_browser = false;
    if user.totp_enabled {
        match req.totp.as_deref().filter(|c| !c.trim().is_empty()) {
            None => {
                return Err(ApiErr(
                    StatusCode::UNAUTHORIZED,
                    "enter the 6-digit code from your authenticator app".into(),
                    Some("totp_required"),
                ));
            }
            Some(code) => {
                let r = check_totp(&app, user.id, code, &ip);
                totp_at_server = r.is_ok() && auth::normalize_recovery(code).is_none();
                if let Err(e) = r {
                    // Skew fix: our clock may be off — try the code at the browser's time.
                    let skewed = browser_ms.filter(|b| (b - recv_ms).abs() > 30_000 && code.trim().len() == 6);
                    let ok = skewed.is_some_and(|b| check_totp_at(&app, user.id, code, &ip, (b / 1000) as u64).is_ok());
                    if !ok {
                        app.login_ip.fail(&ip);
                        app.login_user.fail(&format!("u:{}", req.username.to_lowercase()));
                        audit(&app, &user.username, &ip, "login", "", "failed: wrong TOTP code");
                        return Err(e);
                    }
                    totp_at_browser = true;
                    audit(
                        &app,
                        &user.username,
                        &ip,
                        "login.totp_browser_time",
                        &format!("server clock off by {:+.0} s", (skewed.unwrap_or(0) - recv_ms) as f64 / 1000.0),
                        "ok",
                    );
                }
            }
        }
    }
    match req.device {
        Some(dev) => {
            let name: String = dev.name.chars().take(64).collect();
            let d = app.db.upsert_device(user.id, &name, dev.platform.as_str(), &ip)?;
            let ttl = app.cfg.server.device_token_days as i64 * 86_400;
            let (token, _, expires) = app.sessions.issue(user.id, Some(d.id), "device", ttl)?;
            audit(&app, &user.username, &ip, "login.device", &format!("{} ({})", d.name, d.platform), "ok");
            Ok(Json(LoginResponse { token, user: user.username, role: user.role, device_id: Some(d.id), expires }).into_response())
        }
        None => {
            if !crate::perm::web_access(&app.db.user_perms(user.id)?) {
                audit(&app, &user.username, &ip, "login.web", "", "refused: viewer accounts use the app");
                return Err(ApiErr::forbidden("this account can only watch with the TapKVM app; ask an administrator for admin-page access"));
            }
            let ttl = crate::sessions_cfg::SessionTimes::load(&app).ttl_secs();
            let (token, csrf, _) = app.sessions.issue(user.id, None, "web", ttl)?;
            let agent = h.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
            app.sessions.set_origin(&token, &ip, agent);
            audit(&app, &user.username, &ip, "login.web", "", "ok");
            // D40: correct the clock from the signed-in admin's browser.
            if let Some(b) = browser_ms.filter(|b| (b - recv_ms).abs() >= crate::timefix::MIN_CORRECTION_MS && !totp_at_server) {
                let target = b + (crate::events::now_ms() - recv_ms);
                match crate::timefix::auto_target_ok(&app, target, totp_at_browser) {
                    Ok(()) => {
                        let who = user.username.clone();
                        let who_ip = ip.clone();
                        let app2 = app.clone();
                        tokio::spawn(async move {
                            if let Err(e) =
                                crate::timefix::apply(&app2, target, &format!("admin browser ({who})"), &who, &who_ip, true).await
                            {
                                warn!("clock not corrected from {who}'s browser: {e}");
                            }
                        });
                    }
                    Err(why) => warn!(
                        "clock not corrected automatically from {}'s browser: {why}; use Settings → Time if the browser is right",
                        user.username
                    ),
                }
            }
            let cookie = format!("{COOKIE}={token}; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age={ttl}");
            Ok((
                [(header::SET_COOKIE, cookie)],
                Json(json!({ "user": user.username, "role": user.role, "csrf": csrf, "totp_enabled": user.totp_enabled })),
            )
                .into_response())
        }
    }
}

async fn pair(State(app): St, ConnectInfo(addr): Ip, Json(req): Json<PairRequest>) -> R<Json<LoginResponse>> {
    let ip = ip_of(&addr);
    if !app.login_ip.allowed(&ip) {
        return Err(ApiErr(StatusCode::TOO_MANY_REQUESTS, "too many failed attempts".into(), None));
    }
    let code: String = req.code.chars().filter(|c| c.is_ascii_digit()).collect();
    let Some(uid) = app.sessions.take_pairing(&code) else {
        app.login_ip.fail(&ip);
        if app.sessions.pairing_failed() {
            warn!(
                "pairing: {} wrong codes in 10 minutes from all addresses; all open pairing codes were cancelled",
                crate::auth::PAIR_FAIL_BUDGET
            );
            audit(&app, "system", &ip, "pair.codes_cancelled", "too many wrong codes", "ok");
        }
        audit(&app, "-", &ip, "pair", "", "failed: invalid code");
        return Err(ApiErr(StatusCode::UNAUTHORIZED, "invalid or expired pairing code".into(), None));
    };
    let user = app.db.user_by_id(uid)?.filter(|u| !u.disabled).ok_or_else(ApiErr::unauth)?;
    let name: String = req.device.name.chars().take(64).collect();
    let d = app.db.upsert_device(uid, &name, req.device.platform.as_str(), &ip)?;
    let ttl = app.cfg.server.device_token_days as i64 * 86_400;
    let (token, _, expires) = app.sessions.issue(uid, Some(d.id), "device", ttl)?;
    audit(&app, &user.username, &ip, "pair", &format!("{} ({})", d.name, d.platform), "ok");
    Ok(Json(LoginResponse { token, user: user.username, role: user.role, device_id: Some(d.id), expires }))
}

/// Is the break-glass sign-in code compiled in (`--features login-code`)?
/// Development builds only; shown as a warning in the admin page.
pub const LOGIN_CODE_BUILD: bool = cfg!(feature = "login-code");

#[derive(Deserialize)]
struct LoginCode {
    code: String,
}

/// Sign in with a one-time code from `sudo tapkvm-server admin login-code` (SSH,
/// root only). The session starts elevated: whoever has root over SSH can do
/// everything anyway. Rate-limited like passwords; audited.
async fn login_code(State(app): St, ConnectInfo(addr): Ip, h: HeaderMap, Json(b): Json<LoginCode>) -> Result<Response, ApiErr> {
    // Build-time switch (owner: "we disable when we go prod"): without the
    // `login-code` cargo feature this endpoint doesn't exist (404).
    if !LOGIN_CODE_BUILD {
        return Err(ApiErr::not_found());
    }
    let ip = ip_of(&addr);
    if !app.login_ip.allowed(&ip) {
        return Err(ApiErr(StatusCode::TOO_MANY_REQUESTS, "too many failed attempts; try again in 10 minutes".into(), None));
    }
    let code: String = b.code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(64).collect();
    let user = app.sessions.take_login_code(&code).and_then(|uid| app.db.user_by_id(uid).ok().flatten()).filter(|u| !u.disabled);
    let Some(user) = user.filter(|u| crate::perm::web_access(&app.db.user_perms(u.id).unwrap_or_default())) else {
        app.login_ip.fail(&ip);
        audit(&app, "-", &ip, "login.code", "", "failed: invalid or expired code");
        return Err(ApiErr(StatusCode::UNAUTHORIZED, "invalid or expired sign-in code".into(), None));
    };
    let ttl = crate::sessions_cfg::SessionTimes::load(&app).ttl_secs();
    let (token, csrf, _) = app.sessions.issue(user.id, None, "web", ttl)?;
    let agent = h.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    app.sessions.set_origin(&token, &ip, agent);
    app.sessions.elevate(&token);
    audit(&app, &user.username, &ip, "login.code", "one-time code from the server's command line (elevated)", "ok");
    let cookie = format!("{COOKIE}={token}; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age={ttl}");
    Ok((
        [(header::SET_COOKIE, cookie)],
        Json(json!({ "user": user.username, "role": user.role, "csrf": csrf, "totp_enabled": user.totp_enabled })),
    )
        .into_response())
}

// ------------------------------------------------------------------ session

async fn logout(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> Result<Response, ApiErr> {
    let (s, tok) = caller(&app, &h, &m)?;
    app.sessions.delete(&tok);
    audit(&app, &s.username, &ip_of(&addr), "logout", &s.kind, "ok");
    let cookie = format!("{COOKIE}=; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age=0");
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({"ok": true}))).into_response())
}

async fn session_h(State(app): St, h: HeaderMap, m: Method) -> R {
    let (s, tok) = caller(&app, &h, &m)?;
    let totp = app.db.user_by_id(s.user_id)?.map(|u| u.totp_enabled).unwrap_or(false);
    Ok(Json(json!({
        "user": s.username, "role": s.role, "csrf": s.csrf, "device_id": s.device_id,
        "totp_enabled": totp, "elevated_secs": app.sessions.elevation_left(&tok),
        "recovery_codes_left": if totp { app.db.recovery_codes_left(s.user_id)? } else { 0 },
    })))
}

// ----------------------------------------------------------- sessions (G4)

/// Live web sessions and app sign-ins (all users).
/// Live web sessions and app sign-ins: everyone's with `users.view`, else only the caller's own.
async fn sessions_list(State(app): St, h: HeaderMap, m: Method) -> R {
    let (s, tok) = own(&app, &h, &m, false)?;
    let all = s.perms.contains(&Perm::UsersView);
    let web: Vec<_> = app.sessions.list_web(Some(&tok)).into_iter().filter(|w| all || w.user_id == s.user_id).collect();
    let apps: Vec<_> = app.db.list_device_sessions()?.into_iter().filter(|d| all || d.user_id == s.user_id).collect();
    Ok(Json(json!({ "web": web, "apps": apps })))
}

#[derive(Deserialize)]
struct SessId {
    id: String,
}

/// Sign out one session (web or app). Another admin's session needs elevation.
async fn sessions_revoke(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<SessId>) -> R {
    let (a, _) = own(&app, &h, &m, false)?;
    let owner = app.sessions.web_owner(&b.id).or(app.db.session_owner_by_prefix(&b.id)?).ok_or_else(ApiErr::not_found)?;
    let target = app.db.user_by_id(owner)?;
    // Your own sessions: always. Someone else's: devices.manage; a user who
    // can manage users is serious (D30): users.manage, elevated.
    let a = if owner == a.user_id {
        a
    } else if app.db.is_user_manager(owner)? {
        need_elev(&app, &h, &m, Perm::UsersManage)?
    } else {
        need(&app, &h, &m, Perm::DevicesManage)?
    };
    not_above(&app, &a, owner)?;
    let name = target.map(|u| u.username).unwrap_or_default();
    let device = app.db.session_device_by_prefix(&b.id)?;
    let ok = app.sessions.revoke_web(&b.id) || app.db.delete_session_by_prefix(&b.id)?;
    if !ok {
        return Err(ApiErr::not_found());
    }
    // An app token: end its live stream too (tokens are only checked at connect).
    if let Some(d) = device {
        app.hub.kick_where(|v| v.device_id == Some(d));
    }
    audit(&app, &a.username, &ip_of(&addr), "session.revoke", &format!("{name} #{}", b.id), "ok");
    Ok(Json(json!({"ok": true})))
}

/// "Sign out everywhere else": every other web session of the caller.
async fn sessions_revoke_others(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let (s, tok) = own(&app, &h, &m, false)?;
    let n = app.sessions.revoke_other_web(s.user_id, &tok);
    audit(&app, &s.username, &ip_of(&addr), "session.revoke_others", &format!("{n} sessions"), "ok");
    Ok(Json(json!({ "revoked": n })))
}

async fn stream_token(State(app): St, h: HeaderMap, m: Method) -> R {
    let s = need(&app, &h, &m, Perm::PreviewView)?;
    let (_, parent) = caller(&app, &h, &m)?;
    let token = app.sessions.issue_stream(s.user_id, &parent)?;
    Ok(Json(json!({ "token": token })))
}

#[derive(Deserialize)]
struct Elevate {
    code: Option<String>,
    password: Option<String>,
}

/// Unlock very serious actions for 20 minutes (D30).
async fn elevate(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Elevate>) -> R {
    let (s, tok) = caller(&app, &h, &m)?;
    let ip = ip_of(&addr);
    if s.kind != "web" || !crate::perm::web_access(&s.perms) {
        return Err(ApiErr::forbidden("only admin-page sessions can be elevated"));
    }
    let u = app.db.user_by_id(s.user_id)?.ok_or_else(ApiErr::unauth)?;
    let res = if u.totp_enabled {
        check_totp(&app, u.id, b.code.as_deref().unwrap_or(""), &ip)
    } else {
        check_password(&app, &u.username, b.password.as_deref().unwrap_or(""), &ip).await.map(|_| ())
    };
    if let Err(e) = res {
        audit(&app, &s.username, &ip, "elevate", "", "failed");
        return Err(e);
    }
    let secs = app.sessions.elevate(&tok).ok_or_else(ApiErr::unauth)?;
    audit(&app, &s.username, &ip, "elevate", if u.totp_enabled { "totp" } else { "password" }, "ok");
    Ok(Json(json!({ "elevated_secs": secs })))
}

async fn elevate_drop(State(app): St, h: HeaderMap, m: Method) -> R {
    let (_, tok) = caller(&app, &h, &m)?;
    app.sessions.drop_elevation(&tok);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct PwChange {
    old: String,
    new: String,
}

async fn change_own_password(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<PwChange>) -> R {
    let (s, tok) = caller(&app, &h, &m)?;
    let ip = ip_of(&addr);
    check_password(&app, &s.username, &b.old, &ip).await?;
    if !auth::valid_password(&b.new) {
        return Err(ApiErr::bad("password must be 8–128 characters"));
    }
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&b.new)).await??;
    app.db.set_password(s.user_id, &hash)?;
    // A changed password ends the account's other admin-page sessions (SOC 2,
    // D60): if it leaked, whoever used it is signed out now. App devices keep
    // their own revocable credential (Devices).
    let ended = app.sessions.revoke_other_web(s.user_id, &tok);
    audit(&app, &s.username, &ip, "password.change", &format!("{} (ended {ended} other admin-page sessions)", s.username), "ok");
    Ok(Json(json!({"ok": true, "ended_sessions": ended})))
}

// --------------------------------------------------------------------- TOTP

pub(crate) fn qr_svg(data: &str) -> String {
    qrcode::QrCode::new(data.as_bytes())
        .map(|q| q.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).quiet_zone(true).build())
        .unwrap_or_default()
}

/// Start authenticator enrolment. Elevated: otherwise anyone holding an
/// unlocked browser of an admin without TOTP could enrol their own phone and
/// then elevate with it (security review A3).
async fn totp_setup(State(app): St, h: HeaderMap, m: Method) -> R {
    let (s, _) = own(&app, &h, &m, true)?;
    if app.db.user_by_id(s.user_id)?.map(|u| u.totp_enabled).unwrap_or(false) {
        return Err(ApiErr::bad("TOTP is already enabled"));
    }
    let secret = crate::totp::generate_secret();
    let uri = crate::totp::otpauth_uri(&format!("TapKVM {}", app.server_name), &s.username, &secret);
    app.sessions.set_totp_pending(s.user_id, secret.clone());
    Ok(Json(json!({ "secret": secret, "uri": uri, "qr_svg": qr_svg(&uri) })))
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

async fn totp_enable(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Code>) -> R {
    let (s, _) = own(&app, &h, &m, true)?;
    let key = format!("totp-enable:{}", s.user_id);
    if !app.login_user.allowed(&key) {
        return Err(ApiErr(StatusCode::TOO_MANY_REQUESTS, "too many wrong codes; try again in 10 minutes".into(), None));
    }
    let secret =
        app.sessions.totp_pending(s.user_id).ok_or_else(|| ApiErr::bad("start the TOTP setup first (it expires after 10 minutes)"))?;
    let Some(step) = crate::totp::verify(&secret, &b.code, unix_now() as u64, 0) else {
        app.login_user.fail(&key);
        return Err(ApiErr(StatusCode::UNAUTHORIZED, "wrong code — check the time on your phone".into(), Some("totp_invalid")));
    };
    app.db.set_totp(s.user_id, Some(&secret), true)?;
    app.db.set_totp_last_step(s.user_id, step)?;
    app.sessions.clear_totp_pending(s.user_id);
    let codes = new_recovery_codes(&app, s.user_id)?;
    audit(&app, &s.username, &ip_of(&addr), "totp.enable", &s.username, "ok");
    Ok(Json(json!({"ok": true, "recovery_codes": codes})))
}

/// Issue a new set of recovery codes (old ones stop working). Only hashes are stored.
fn new_recovery_codes(app: &App, uid: i64) -> Result<Vec<String>, ApiErr> {
    let codes = auth::recovery_codes();
    let hashes: Vec<String> = codes.iter().filter_map(|c| auth::normalize_recovery(c)).map(|c| auth::token_hash(&c)).collect();
    app.db.set_recovery_codes(uid, &hashes)?;
    Ok(codes)
}

/// Replace the recovery codes (G3). Elevated, since they bypass the authenticator.
async fn totp_recovery_codes(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let (s, _) = own(&app, &h, &m, true)?;
    if !app.db.user_by_id(s.user_id)?.is_some_and(|u| u.totp_enabled) {
        return Err(ApiErr::bad("turn on the authenticator (TOTP) first"));
    }
    let codes = new_recovery_codes(&app, s.user_id)?;
    audit(&app, &s.username, &ip_of(&addr), "totp.recovery_codes.regenerate", &s.username, "ok");
    Ok(Json(json!({ "recovery_codes": codes })))
}

async fn totp_disable(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Code>) -> R {
    let (s, _) = own(&app, &h, &m, true)?;
    let ip = ip_of(&addr);
    if let Err(e) = check_totp_inner(&app, s.user_id, &b.code, &ip, unix_now() as u64, true) {
        audit(&app, &s.username, &ip, "totp.disable", &s.username, "failed: wrong code");
        return Err(e);
    }
    app.db.set_totp(s.user_id, None, false)?;
    audit(&app, &s.username, &ip, "totp.disable", &s.username, "ok");
    Ok(Json(json!({"ok": true})))
}

// ------------------------------------------------------------------- status

async fn status(State(app): St, h: HeaderMap, m: Method) -> R {
    let (s, tok) = own(&app, &h, &m, false)?;
    let me = json!({ "user": s.username, "role": s.role, "elevated_secs": app.sessions.elevation_left(&tok), "perms": crate::perm::keys(&s.perms), "build": { "login_code": LOGIN_CODE_BUILD } });
    if !s.perms.contains(&Perm::DashboardView) {
        // Signed in, but no dashboard permission: only who they are.
        return Ok(Json(json!({ "server": { "name": app.server_name }, "me": me })));
    }
    let st = app.hub.status();
    let sys = crate::sysinfo::collect(&app.cfg.network.wifi_iface).await;
    let (warns, errors) = app.db.event_counts(crate::events::now_ms() - 86_400_000)?;
    let q = {
        let q = app.quality.lock().unwrap();
        let now = std::time::Instant::now();
        json!({
            "level": q.level(),
            "pinned": q.pinned(),
            "budget_kbps": q.cfg.budget_kbps,
            "effective_budget_kbps": q.effective_budget(now),
            "ladder": q.ladder().iter().map(|l| json!({"width": l.width, "height": l.height, "fps": l.fps, "bitrate_kbps": l.bitrate_kbps})).collect::<Vec<_>>(),
        })
    };
    let mut wifi = app.wifi.lock().unwrap().clone();
    if let Some(w) = wifi.as_object_mut() {
        w.remove("events");
    }
    Ok(Json(json!({
        "server": { "name": app.server_name, "version": env!("CARGO_PKG_VERSION"), "uptime_s": app.started.elapsed().as_secs(), "fingerprint": crate::tls::pretty(&app.tls_fingerprint), "custom_tls": crate::tls::is_custom(&app.cfg.server.data_dir) },
        "recording": *app.recorder.status.lock().unwrap(),
        "metrics_token": app.db.setting("metrics.token_hash")?.is_some_and(|t| !t.is_empty()),
        "stream": st,
        "video": app.hub.video_config(),
        "input": *app.input.lock().unwrap(),
        "audio": *app.audio.lock().unwrap(),
        "quality": q,
        "viewers": app.hub.viewer_count(),
        "max_viewers": app.cfg.server.max_viewers,
        "web_sessions": app.sessions.active_web_sessions(),
        "system": sys,
        "events_24h": { "warn": warns, "error": errors },
        "storage": *app.storage.lock().unwrap(),
        "wifi": wifi,
        "clock": crate::clock::status_for(&app.clock),
        "backup": crate::monitor::backup_status(&app),
        "me": me,
    })))
}

async fn ws_upgrade(State(app): St, ConnectInfo(addr): Ip, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(64 * 1024).on_upgrade(move |sock| crate::stream::handle(sock, app, addr))
}

// ------------------------------------------------------------------ viewers

async fn viewers(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::UsersView)?;
    Ok(Json(json!(app.hub.viewers_json())))
}

async fn kick_viewer(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<u64>) -> R {
    let a = need(&app, &h, &m, Perm::DevicesManage)?;
    if !app.hub.kick(id) {
        return Err(ApiErr::not_found());
    }
    audit(&app, &a.username, &ip_of(&addr), "viewer.kick", &format!("#{id}"), "ok");
    Ok(Json(json!({"ok": true})))
}

// -------------------------------------------------------------------- users

async fn list_users(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::UsersView)?;
    let mut out = vec![];
    for u in app.db.list_users()? {
        let mut v = json!(u);
        v["groups"] = json!(app.db.user_group_ids(u.id)?);
        v["direct_perms"] = json!(crate::perm::keys(&app.db.user_direct_perms(u.id)?));
        v["perms"] = json!(crate::perm::keys(&app.db.user_perms(u.id)?));
        out.push(v);
    }
    Ok(Json(json!(out)))
}

// ------------------------------------------------------------ groups (D49)

/// Permission catalogue and all groups (for the user and group editors).
async fn perms_catalogue(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::UsersView)?;
    Ok(Json(json!({ "perms": crate::perm::catalogue(), "groups": app.db.list_groups()? })))
}

#[derive(Deserialize)]
struct GroupBody {
    name: String,
    #[serde(default)]
    description: String,
    perms: Vec<String>,
}

fn group_fields(b: &GroupBody) -> Result<(String, String, crate::perm::PermSet), ApiErr> {
    let name = b.name.trim();
    if name.is_empty() || name.chars().count() > 40 || name.chars().any(|c| c.is_control()) {
        return Err(ApiErr::bad("group name: 1–40 characters"));
    }
    let desc: String = b.description.chars().filter(|c| !c.is_control()).take(200).collect();
    let mut p = crate::perm::PermSet::new();
    for k in &b.perms {
        p.insert(Perm::parse(k).ok_or_else(|| ApiErr::bad(format!("unknown permission '{k}'")))?);
    }
    Ok((name.to_string(), desc, p))
}

async fn group_create(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<GroupBody>) -> R {
    let a = need_elev(&app, &h, &m, Perm::UsersManage)?;
    let (name, desc, p) = group_fields(&b)?;
    within(&a, &p, "this group")?;
    if app.db.list_groups()?.iter().any(|g| g.name.eq_ignore_ascii_case(&name)) {
        return Err(ApiErr::bad("a group with that name exists"));
    }
    let id = app.db.create_group(&name, &desc, &p)?;
    audit(&app, &a.username, &ip_of(&addr), "group.create", &format!("{name}: [{}]", crate::perm::to_list(&p)), "ok");
    Ok(Json(json!({ "id": id })))
}

async fn group_update(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>, Json(b): Json<GroupBody>) -> R {
    let a = need_elev(&app, &h, &m, Perm::UsersManage)?;
    if id < crate::perm::FIRST_CUSTOM_GROUP {
        return Err(ApiErr::bad("built-in groups can't be changed; make your own group instead"));
    }
    if !app.db.group_exists(id)? {
        return Err(ApiErr::not_found());
    }
    let (name, desc, p) = group_fields(&b)?;
    let old = app.db.group_perms(id)?;
    // Both what the group holds now and what it would hold (D60).
    within(&a, &old, "changing this group")?;
    within(&a, &p, "this group")?;
    app.db.update_group(id, &name, &desc, &p)?;
    // Never leave nobody able to manage users.
    if app.db.count_admins()? == 0 {
        app.db.update_group(id, &name, &desc, &old)?;
        return Err(ApiErr::bad("that would leave nobody able to manage users"));
    }
    audit(&app, &a.username, &ip_of(&addr), "group.update", &format!("{name}: [{}]", crate::perm::to_list(&p)), "ok");
    Ok(Json(json!({ "ok": true })))
}

async fn group_delete(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>) -> R {
    let a = need_elev(&app, &h, &m, Perm::UsersManage)?;
    if id < crate::perm::FIRST_CUSTOM_GROUP {
        return Err(ApiErr::bad("built-in groups can't be deleted"));
    }
    let g = app.db.list_groups()?.into_iter().find(|g| g.id == id).ok_or_else(ApiErr::not_found)?;
    within(&a, &app.db.group_perms(id)?, "deleting this group")?;
    if g.members > 0 {
        return Err(ApiErr::bad(format!("{} users are in this group; move them first", g.members)));
    }
    app.db.delete_group(id)?;
    audit(&app, &a.username, &ip_of(&addr), "group.delete", &g.name, "ok");
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct NewUser {
    username: String,
    password: Option<String>,
    role: Option<String>,
    note: Option<String>,
}

async fn create_user_inner(app: &App, b: NewUser) -> Result<(i64, String, String), ApiErr> {
    if !auth::valid_username(&b.username) {
        return Err(ApiErr::bad("username: 2–32 characters, letters/digits/._-"));
    }
    let role = b.role.unwrap_or_else(|| "viewer".into());
    if role != "admin" && role != "viewer" {
        return Err(ApiErr::bad("role must be admin or viewer"));
    }
    if app.db.user_by_name(&b.username)?.is_some() {
        return Err(ApiErr(StatusCode::CONFLICT, "username already exists".into(), None));
    }
    let pw = match b.password.filter(|p| !p.is_empty()) {
        Some(p) if auth::valid_password(&p) => p,
        Some(_) => return Err(ApiErr::bad("password must be 8–128 characters")),
        None => auth::generate_password(14),
    };
    let p2 = pw.clone();
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&p2)).await??;
    let id = app.db.create_user(&b.username, &hash, &role, b.note.as_deref().unwrap_or(""))?;
    Ok((id, pw, role))
}

async fn create_user(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<NewUser>) -> R {
    let a = need_users(&app, &h, &m, b.role.as_deref() == Some("admin"))?;
    if b.role.as_deref() == Some("admin") {
        within(&a, &crate::perm::builtin_perms(crate::perm::ADMINISTRATOR.id), "an administrator account")?;
    }
    let username = b.username.clone();
    let (id, pw, role) = create_user_inner(&app, b).await?;
    audit(&app, &a.username, &ip_of(&addr), "user.create", &format!("{username} ({role})"), "ok");
    Ok(Json(json!({ "id": id, "username": username, "password": pw, "role": role })))
}

#[derive(Deserialize)]
struct UpdUser {
    password: Option<String>,
    reset_password: Option<bool>,
    disabled: Option<bool>,
    role: Option<String>,
    note: Option<String>,
    /// Replace the user's groups (D49).
    groups: Option<Vec<i64>>,
    /// Replace the user's extra permissions (D49).
    perms: Option<Vec<String>>,
}

async fn update_user(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>, Json(b): Json<UpdUser>) -> R {
    let u = app.db.user_by_id(id)?.ok_or_else(ApiErr::not_found)?;
    let pw_change = b.reset_password == Some(true) || b.password.as_deref().is_some_and(|p| !p.is_empty());
    // Role changes, password resets of admins and any change to another admin need elevation.
    let serious = b.role.is_some() || (u.role == "admin" && (pw_change || b.disabled.is_some()));
    let serious = serious || b.groups.is_some() || b.perms.is_some() || has_web_access(&app, id)?;
    let a = need_users(&app, &h, &m, serious)?;
    not_above(&app, &a, id)?;
    if b.role.as_deref() == Some("admin") {
        within(&a, &crate::perm::builtin_perms(crate::perm::ADMINISTRATOR.id), "making this an administrator")?;
    }
    let ip = ip_of(&addr);
    let mut out = json!({"ok": true});
    // "admin" here means: can manage users (D49). Never leave nobody able to.
    let last_admin = app.db.is_user_manager(id)? && app.db.count_admins()? <= 1;
    if b.groups.is_some() || b.perms.is_some() {
        let groups = match &b.groups {
            Some(g) => {
                for gid in g {
                    if !app.db.group_exists(*gid)? {
                        return Err(ApiErr::bad(format!("no group with id {gid}")));
                    }
                }
                g.clone()
            }
            None => app.db.user_group_ids(id)?,
        };
        let direct: crate::perm::PermSet = match &b.perms {
            Some(p) => {
                let mut s = crate::perm::PermSet::new();
                for k in p {
                    s.insert(Perm::parse(k).ok_or_else(|| ApiErr::bad(format!("unknown permission '{k}'")))?);
                }
                s
            }
            None => app.db.user_direct_perms(id)?,
        };
        let mut after = direct.clone();
        for g in &groups {
            after.extend(app.db.group_perms(*g)?);
        }
        if last_admin && !after.contains(&Perm::UsersManage) {
            return Err(ApiErr::bad("this is the last user who can manage users; give that permission to someone else first"));
        }
        if id == a.user_id && !after.contains(&Perm::UsersManage) {
            return Err(ApiErr::bad("you can't remove your own permission to manage users"));
        }
        // Also stops anyone giving themselves more than they have (D60).
        within(&a, &after, "this access")?;
        app.db.set_user_access(id, &groups, &direct)?;
        let names: Vec<String> = app.db.list_groups()?.into_iter().filter(|g| groups.contains(&g.id)).map(|g| g.name).collect();
        audit(
            &app,
            &a.username,
            &ip,
            "user.access",
            &format!("{}: groups [{}], extra [{}]", u.username, names.join(", "), crate::perm::to_list(&direct)),
            "ok",
        );
    }
    if let Some(r) = &b.role {
        if r != "admin" && r != "viewer" {
            return Err(ApiErr::bad("role must be admin or viewer"));
        }
        if last_admin && r != "admin" {
            return Err(ApiErr::bad("cannot demote the last admin"));
        }
        app.db.set_role(id, r)?;
        audit(&app, &a.username, &ip, "user.role", &format!("{} -> {r}", u.username), "ok");
    }
    if let Some(d) = b.disabled {
        if d && (last_admin || id == a.user_id) {
            return Err(ApiErr::bad("cannot disable yourself or the last admin"));
        }
        app.db.set_disabled(id, d)?;
        if d {
            app.sessions.delete_user(id);
            app.hub.kick_where(|v| v.user.eq_ignore_ascii_case(&u.username));
        }
        audit(&app, &a.username, &ip, if d { "user.disable" } else { "user.enable" }, &u.username, "ok");
    }
    let new_pw = if b.reset_password == Some(true) { Some(auth::generate_password(14)) } else { b.password.filter(|p| !p.is_empty()) };
    if let Some(p) = new_pw {
        if !auth::valid_password(&p) {
            return Err(ApiErr::bad("password must be 8–128 characters"));
        }
        let p2 = p.clone();
        let hash = tokio::task::spawn_blocking(move || auth::hash_password(&p2)).await??;
        app.db.set_password(id, &hash)?;
        if b.reset_password == Some(true) {
            out["password"] = p.into();
        }
        // Their admin-page sessions end (D60); your own current one stays.
        let ended = app.sessions.revoke_other_web(id, if id == a.user_id { tok_of(&app, &h, &m) } else { String::new() }.as_str());
        out["ended_sessions"] = ended.into();
        audit(&app, &a.username, &ip, "user.password_reset", &format!("{} (ended {ended} admin-page sessions)", u.username), "ok");
    }
    if let Some(n) = &b.note {
        app.db.set_note(id, n)?;
    }
    Ok(Json(out))
}

async fn delete_user(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>) -> R {
    let u = app.db.user_by_id(id)?.ok_or_else(ApiErr::not_found)?;
    let a = need_users(&app, &h, &m, has_web_access(&app, id)?)?;
    not_above(&app, &a, id)?;
    if id == a.user_id || (app.db.is_user_manager(id)? && app.db.count_admins()? <= 1) {
        return Err(ApiErr::bad("cannot delete yourself or the last user who can manage users"));
    }
    app.db.delete_user(id)?;
    app.sessions.delete_user(id);
    app.hub.kick_where(|v| v.user.eq_ignore_ascii_case(&u.username));
    audit(&app, &a.username, &ip_of(&addr), "user.delete", &u.username, "ok");
    Ok(Json(json!({"ok": true})))
}

/// Host (and port) the admin used to reach us; put into pairing links/QR codes.
fn host_for_links(h: &HeaderMap) -> String {
    h.get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| crate::localname::fqdn(&crate::config::hostname()))
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(*c))
        .collect()
}

fn pairing_payload(app: &App, h: &HeaderMap, uid: i64) -> Value {
    let code = app.sessions.create_pairing(uid, std::time::Duration::from_secs(600));
    let uri = format!("tapkvm://pair?host={}&code={code}&fp={}", host_for_links(h), app.tls_fingerprint);
    json!({ "code": code, "expires": unix_now() + 600, "uri": uri, "qr_svg": qr_svg(&uri) })
}

async fn new_pairing(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>) -> R {
    let a = need(&app, &h, &m, Perm::DevicesManage)?;
    let u = app.db.user_by_id(id)?.ok_or_else(ApiErr::not_found)?;
    // A pairing code signs an app in as that user (security review A4). For
    // someone else who can use the admin page, that's impersonation: only with
    // users.manage (elevated).
    if id != a.user_id && crate::perm::web_access(&app.db.user_perms(id)?) {
        need_elev(&app, &h, &m, Perm::UsersManage)?;
    }
    // A pairing code signs in as that user: never for someone more powerful (D60).
    not_above(&app, &a, id)?;
    audit(&app, &a.username, &ip_of(&addr), "pairing.create", &u.username, "ok");
    Ok(Json(pairing_payload(&app, &h, id)))
}

#[derive(Deserialize)]
struct NewClient {
    name: String,
    note: Option<String>,
    #[serde(default = "yes")]
    pairing: bool,
}
fn yes() -> bool {
    true
}

/// "Add client": a viewer account named after the client + generated password + optional pairing code.
async fn create_client(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<NewClient>) -> R {
    let a = need(&app, &h, &m, Perm::UsersManage)?;
    let username: String =
        b.name.trim().chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).take(32).collect();
    let (id, pw, _) =
        create_user_inner(&app, NewUser { username: username.clone(), password: None, role: Some("viewer".into()), note: b.note }).await?;
    let mut out = json!({ "id": id, "username": username, "password": pw });
    if b.pairing {
        out["pairing"] = pairing_payload(&app, &h, id);
    }
    audit(&app, &a.username, &ip_of(&addr), "client.create", &username, "ok");
    Ok(Json(out))
}

// ------------------------------------------------------------------ devices

async fn list_devices(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::UsersView)?;
    Ok(Json(json!(app.db.list_devices()?)))
}

async fn revoke_device(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>) -> R {
    let a = need(&app, &h, &m, Perm::DevicesManage)?;
    let d = app.db.device(id)?.ok_or_else(ApiErr::not_found)?;
    device_owner_not_above(&app, &a, &d)?;
    app.db.revoke_device(id)?;
    let n = app.hub.kick_where(|v| v.device_id == Some(id));
    audit(&app, &a.username, &ip_of(&addr), "device.revoke", &format!("{} of {} ({n} live)", d.name, d.username), "ok");
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Rename {
    name: String,
}

/// Devices of an account more powerful than the caller are off limits (D60).
fn device_owner_not_above(app: &App, a: &Session, d: &crate::db::Device) -> Result<(), ApiErr> {
    match app.db.user_by_name(&d.username)? {
        Some(u) => not_above(app, a, u.id),
        None => Ok(()),
    }
}

async fn rename_device(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>, Json(b): Json<Rename>) -> R {
    let a = need(&app, &h, &m, Perm::DevicesManage)?;
    let name: String = b.name.trim().chars().filter(|c| !c.is_control()).take(64).collect();
    if name.is_empty() {
        return Err(ApiErr::bad("name required"));
    }
    let d = app.db.device(id)?.ok_or_else(ApiErr::not_found)?;
    device_owner_not_above(&app, &a, &d)?;
    app.db.rename_device(id, &name)?;
    // Every change is audited (SOC 2; this one wasn't before, D60).
    audit(&app, &a.username, &ip_of(&addr), "device.rename", &format!("{} of {} → {name}", d.name, d.username), "ok");
    Ok(Json(json!({"ok": true})))
}

async fn delete_device(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>) -> R {
    let a = need(&app, &h, &m, Perm::DevicesManage)?;
    let d = app.db.device(id)?.ok_or_else(ApiErr::not_found)?;
    device_owner_not_above(&app, &a, &d)?;
    app.hub.kick_where(|v| v.device_id == Some(id));
    app.db.delete_device(id)?;
    audit(&app, &a.username, &ip_of(&addr), "device.delete", &format!("{} of {}", d.name, d.username), "ok");
    Ok(Json(json!({"ok": true})))
}

// ------------------------------------------------------------ events & audit

#[derive(Deserialize)]
struct EvQ {
    level: Option<String>,
    q: Option<String>,
    limit: Option<u32>,
    before: Option<i64>,
}

fn flush_events(app: &App) {
    let p = app.events.take_pending();
    let _ = app.db.insert_events(&p);
}

async fn events(State(app): St, h: HeaderMap, m: Method, Query(q): Query<EvQ>) -> R {
    need(&app, &h, &m, Perm::LogsView)?;
    flush_events(&app);
    let v = app.db.query_events(
        q.level.as_deref().unwrap_or("info"),
        q.q.as_deref().unwrap_or(""),
        q.limit.unwrap_or(200).min(5000),
        q.before,
    )?;
    Ok(Json(json!(v)))
}

fn attachment(name: &str, ctype: &str, body: Body) -> Response {
    let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).collect();
    ([(header::CONTENT_TYPE, ctype.to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{safe}\""))], body)
        .into_response()
}

/// The **full** operational log as text (D32).
async fn events_download(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Query(q): Query<EvQ>) -> Result<Response, ApiErr> {
    let a = need(&app, &h, &m, Perm::LogsView)?;
    flush_events(&app);
    let v = app.db.query_events(q.level.as_deref().unwrap_or("info"), q.q.as_deref().unwrap_or(""), 0, None)?;
    let mut out = String::with_capacity(v.len() * 100);
    for e in v.iter().rev() {
        out.push_str(&format!("{}\t{}\t{}\t{}\n", crate::events::fmt_ts(e.ts), e.level, e.source, e.message));
    }
    audit(&app, &a.username, &ip_of(&addr), "logs.download", &format!("{} events", v.len()), "ok");
    Ok(attachment(&format!("tapkvm-log-{}.txt", unix_now()), "text/plain; charset=utf-8", Body::from(out)))
}

async fn events_live(State(app): St, h: HeaderMap, m: Method) -> Result<impl IntoResponse, ApiErr> {
    let s = need(&app, &h, &m, Perm::LogsView)?;
    let hash = cookie_token(&h).map(|t| auth::token_hash(&t)).unwrap_or_default();
    let uid = s.user_id;
    let mut rx = app.events.subscribe();
    let app2 = app.clone();
    // Ends when the sign-in ends or logs.view is taken away (security review
    // A2), checked every 10 s without counting as activity.
    let still_allowed = move || app2.sessions.web_alive(&hash) && app2.db.user_perms(uid).is_ok_and(|p| p.contains(&Perm::LogsView));
    let s = async_stream::stream! {
        let mut check = tokio::time::interval(std::time::Duration::from_secs(10));
        loop {
            tokio::select! {
                e = rx.recv() => match e {
                    Ok(e) => yield Ok::<_, std::convert::Infallible>(SseEvent::default().data(serde_json::to_string(&e).unwrap_or_default())),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                },
                _ = check.tick() => if !still_allowed() { break },
            }
        }
    };
    Ok(Sse::new(s).keep_alive(KeepAlive::default()))
}

#[derive(Deserialize)]
struct AuQ {
    q: Option<String>,
    limit: Option<u32>,
    before: Option<i64>,
}

async fn audit_list(State(app): St, h: HeaderMap, m: Method, Query(q): Query<AuQ>) -> R {
    need(&app, &h, &m, Perm::AuditView)?;
    Ok(Json(json!(app.db.audit_list(q.limit.unwrap_or(200).min(5000), q.before, q.q.as_deref().unwrap_or(""))?)))
}

async fn audit_verify(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::AuditView)?;
    Ok(Json(json!(app.db.audit_verify()?)))
}

async fn audit_download(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> Result<Response, ApiErr> {
    let a = need(&app, &h, &m, Perm::AuditView)?;
    let rows = app.db.audit_list(0, None, "")?;
    let check = app.db.audit_verify()?;
    let mut out = format!(
        "# TapKVM audit trail — {} rows — chain {}\nid,time,actor,ip,action,target,result,sha256\n",
        check.rows,
        if check.ok { "VERIFIED" } else { "BROKEN" }
    );
    let csv = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    for r in rows.iter().rev() {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{}\n",
            r.id,
            crate::events::fmt_ts(r.ts),
            csv(&r.actor),
            csv(&r.ip),
            csv(&r.action),
            csv(&r.target),
            csv(&r.result),
            r.hash
        ));
    }
    audit(&app, &a.username, &ip_of(&addr), "audit.download", &format!("{} rows", rows.len()), "ok");
    Ok(attachment(&format!("tapkvm-audit-{}.csv", unix_now()), "text/csv; charset=utf-8", Body::from(out)))
}

// ----------------------------------------------------------------- settings

async fn get_settings(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    Ok(Json(json!({
        "quality_auto": app.setting_bool("quality.auto", app.cfg.quality.auto),
        "pinned_level": app.setting_u32("quality.pinned_level", app.cfg.quality.pinned_level as u32),
        "budget_kbps": app.setting_u32("quality.budget_kbps", app.cfg.quality.budget_kbps),
        "audio_enabled": app.audio_enabled(),
        "edid_fallback": app.db.setting("video.edid_fallback")?,
        // HDMI mode offered to the source (D45): the admin's choice, else the config file.
        "edid_profile": app.db.setting("video.edid_profile")?.filter(|s| !s.is_empty()).unwrap_or_else(|| app.cfg.video.edid_profile.clone()),
        "edid_active": app.input.lock().unwrap().edid_profile.clone(),
        "edid_choices": std::iter::once(json!({ "value": "auto", "label": "Automatic: 1080p 30 Hz, drops to 25 Hz if the Pi can't keep up" }))
            .chain(crate::edid::EdidProfile::ALL.iter().map(|p| json!({ "value": p.as_str(), "label": p.label() })))
            .collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct SetSettings {
    quality_auto: Option<bool>,
    pinned_level: Option<u32>,
    budget_kbps: Option<u32>,
    audio_enabled: Option<bool>,
    reset_edid_fallback: Option<bool>,
    edid_profile: Option<String>,
}

async fn set_settings(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<SetSettings>) -> R {
    let a = need(&app, &h, &m, Perm::SettingsManage)?;
    let mut changed = vec![];
    if let Some(v) = b.quality_auto {
        app.db.set_setting("quality.auto", if v { "1" } else { "0" })?;
        changed.push(format!("quality.auto={v}"));
    }
    if let Some(v) = b.pinned_level {
        if v > 3 {
            return Err(ApiErr::bad("pinned_level must be 0–3"));
        }
        app.db.set_setting("quality.pinned_level", &v.to_string())?;
        changed.push(format!("quality.pinned_level={v}"));
    }
    if let Some(v) = b.budget_kbps {
        if !(1000..=200_000).contains(&v) {
            return Err(ApiErr::bad("budget must be 1000–200000 kbps"));
        }
        app.db.set_setting("quality.budget_kbps", &v.to_string())?;
        changed.push(format!("quality.budget_kbps={v}"));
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
        if v != "auto" && crate::edid::EdidProfile::parse(&v).is_none() {
            return Err(ApiErr::bad("edid_profile must be auto, 720p30, 1080p30, 1080p25, 1080p24, 720p60 or 720p50"));
        }
        app.db.set_setting("video.edid_profile", &v)?;
        // A fresh choice also forgets the automatic 1080p25 fallback.
        app.db.set_setting("video.edid_fallback", "")?;
        changed.push(format!("video.edid_profile={v}"));
        rescan = true;
    }
    let _ = app.sup_tx.send(SupervisorCmd::ApplyQuality).await;
    if rescan {
        // Re-send the EDID: the source re-reads it and switches mode (a few seconds without picture).
        let _ = app.sup_tx.send(SupervisorCmd::Rescan).await;
    }
    audit(&app, &a.username, &ip_of(&addr), "settings.change", &changed.join(", "), "ok");
    Ok(Json(json!({"ok": true})))
}

// ------------------------------------------------ connected devices (D54)

async fn connected_get(State(app): St, h: HeaderMap, m: Method) -> R {
    let s = need(&app, &h, &m, Perm::DashboardView)?;
    let show_mac = s.perms.contains(&Perm::NetworkManage);
    let usb = crate::devices::usb_devices(std::path::Path::new("/sys/bus/usb/devices"));
    let gadget: Vec<Value> = crate::devices::usb_gadget_links(std::path::Path::new("/sys/class/udc"))
        .into_iter()
        .map(|(udc, state, speed)| json!({ "controller": udc, "state": state, "speed": speed, "words": crate::devices::gadget_state_words(&state) }))
        .collect();
    let arp = std::fs::read_to_string("/proc/net/arp").unwrap_or_default();
    let input = app.input.lock().unwrap().clone();
    Ok(Json(json!({
        "usb": usb,
        "usb_host_link": gadget,
        "hdmi": { "source": input.source, "device": input.device, "backend": input.backend, "lost_since": input.lost_since, "hint": input.hint },
        "network": crate::devices::arp_neighbours(&arp, show_mac),
        "viewers": app.hub.viewer_count(),
    })))
}

// --------------------------------------------------- network shares (D55)

fn shares_list(app: &App) -> Vec<crate::shares::Share> {
    app.db.setting("shares.list").ok().flatten().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

async fn shares_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let list = shares_list(&app);
    let names: Vec<String> = list.iter().map(|s| s.name.clone()).collect();
    let status = if app.netd.enabled() && !names.is_empty() {
        app.netd.request(&NetdRequest::ShareStatus { names }).await.ok().filter(|r| r.ok).map(|r| r.data).unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let shares: Vec<Value> = list
        .iter()
        .map(|s| {
            let mut v = serde_json::to_value(s).unwrap_or_default();
            v["mount_point"] = json!(s.mount_point());
            v["status"] = status.get(&s.name).cloned().unwrap_or(Value::Null);
            v
        })
        .collect();
    Ok(Json(json!({ "shares": shares, "max": crate::shares::MAX_SHARES })))
}

#[derive(Deserialize)]
struct ShareSaveReq {
    share: crate::shares::Share,
    /// SMB only; omitted = keep the stored password.
    password: Option<String>,
}

async fn share_save(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<ShareSaveReq>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    b.share.validate().map_err(|e| ApiErr::bad(&e))?;
    let mut list = shares_list(&app);
    let exists = list.iter().any(|s| s.name == b.share.name);
    if !exists && list.len() >= crate::shares::MAX_SHARES {
        return Err(ApiErr::bad("at most 8 network shares"));
    }
    let what = format!("{} {:?} {}", b.share.name, b.share.kind, b.share.what());
    let r = netd(&app, NetdRequest::ShareSave { share: b.share.clone(), password: b.password }).await;
    // Saved in the list even when mounting failed now (it retries at boot);
    // only a validation error from the helper leaves the list unchanged.
    let keep = r.is_ok() || r.as_ref().err().is_some_and(|e| e.1.contains("mounting failed"));
    if keep {
        list.retain(|s| s.name != b.share.name);
        list.push(b.share);
        app.db.set_setting("shares.list", &serde_json::to_string(&list).unwrap_or_default())?;
    }
    audit(&app, &a.username, &ip_of(&addr), "share.save", &what, if r.is_ok() { "ok" } else { "failed" });
    r
}

async fn share_delete(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(name): Path<String>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let mut list = shares_list(&app);
    if !list.iter().any(|s| s.name == name) {
        return Err(ApiErr::not_found());
    }
    let r = netd(&app, NetdRequest::ShareRemove { name: name.clone() }).await;
    if r.is_ok() {
        list.retain(|s| s.name != name);
        app.db.set_setting("shares.list", &serde_json::to_string(&list).unwrap_or_default())?;
    }
    audit(&app, &a.username, &ip_of(&addr), "share.remove", &name, if r.is_ok() { "ok" } else { "failed" });
    r
}

// ---------------------------------------------------- compliance (D53)

/// Facts for [`crate::compliance::evaluate`]: database and settings here, the
/// rest from the root helper (missing helper = those checks show "unknown").
async fn compliance_facts(app: &App) -> crate::compliance::Facts {
    let web_users = app
        .db
        .list_users()
        .unwrap_or_default()
        .into_iter()
        .filter(|u| !u.disabled)
        .map(|u| {
            let web = app.db.user_perms(u.id).map(|p| crate::perm::web_access(&p)).unwrap_or(false);
            (u.username, web, u.totp_enabled)
        })
        .collect();
    let ha = crate::ha::HaSettings::load(app);
    let times = crate::sessions_cfg::SessionTimes::load(app);
    let backup = crate::monitor::backup_status(app);
    let now = unix_now();
    let security_admins = app
        .db
        .list_users()
        .unwrap_or_default()
        .into_iter()
        .filter(|u| !u.disabled)
        .filter(|u| app.db.user_perms(u.id).is_ok_and(|p| p.contains(&Perm::SecurityManage) || p.contains(&Perm::UsersManage)))
        .map(|u| u.username)
        .collect();
    let mut root = None;
    let mut hotspot_default = None;
    let (mut wifi_present, mut hotspot_unavailable) = (None, None);
    if app.netd.enabled()
        && let Ok(r) = app.netd.request(&NetdRequest::ComplianceProbe).await
        && r.ok
    {
        hotspot_default = r.data["hotspot_default_password"].as_bool();
        wifi_present = r.data["wifi_present"].as_bool();
        hotspot_unavailable = r.data["hotspot_unavailable"].as_str().map(String::from);
        root = Some(r.data);
    }
    crate::compliance::Facts {
        web_users,
        audit_ok: app.db.audit_verify().ok().map(|c| c.ok),
        clock_synced: app.clock.kernel_synced(),
        custom_tls: crate::tls::is_custom(&app.cfg.server.data_dir),
        dev_build: LOGIN_CODE_BUILD,
        rtsp_enabled: ha.rtsp_enabled,
        rtsp_public: ha.rtsp_allow_public,
        plain_lan: crate::plain::enabled(app),
        backup_schedule: app.db.setting("backup.schedule").ok().flatten(),
        alert_channels: crate::alerts::AlertCfg::load(app).channels().len(),
        journal_on_sd: crate::storage::StorageSettings::load(app).journal_on_sd,
        hotspot_default_password: hotspot_default,
        wifi_present,
        hotspot_unavailable,
        rdp_enabled: crate::rdp::enabled(app),
        terminal_user: crate::terminal::enabled(app).then(|| crate::terminal::user(app)),
        mqtt_enabled: ha.mqtt_enabled,
        syslog_remote: app.db.setting("syslog.target").ok().flatten().is_some_and(|t| !t.trim().is_empty()),
        session: Some((times.max_hours, times.idle_minutes, times.elevated_minutes)),
        backup_age_days: backup["last"].as_i64().map(|t| ((now - t).max(0) / 86_400) as u64),
        backup_period_days: match backup["schedule"].as_str() {
            Some("daily") => Some(1),
            Some("weekly") => Some(7),
            _ => None,
        },
        backup_error: backup["last_error"].as_str().map(str::to_string),
        flush_error: app.storage.lock().unwrap().last_error.clone(),
        security_admins,
        root,
    }
}

async fn compliance_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::ComplianceView)?;
    let checks = crate::compliance::evaluate(&compliance_facts(&app).await);
    Ok(Json(json!({
        "summary": crate::compliance::summary(&checks),
        "checks": checks,
        "note": "These checks support SOC 2 controls; they are evidence for an audit, not a certification.",
    })))
}

#[derive(Deserialize)]
struct FixReq {
    id: String,
}

async fn compliance_fix(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<FixReq>) -> R {
    let a = need_elev(&app, &h, &m, Perm::ComplianceFix)?;
    if !crate::compliance::FIXES.contains(&b.id.as_str()) {
        return Err(ApiErr::bad("unknown fix"));
    }
    let res: Result<Value, ApiErr> = match b.id.as_str() {
        "ssh_password_off" => netd(&app, NetdRequest::SetSshSettings { password_auth: Some(false), root_login: None }).await.map(|j| j.0),
        "ssh_root_keys_only" => {
            netd(&app, NetdRequest::SetSshSettings { password_auth: None, root_login: Some("prohibit-password".into()) }).await.map(|j| j.0)
        }
        "rtsp_local_only" => app.db.set_setting("ha.rtsp_allow_public", "0").map(|_| json!({})).map_err(ApiErr::from),
        "plain_off" => app.db.set_setting(crate::plain::KEY_ENABLED, "0").map(|_| json!({})).map_err(ApiErr::from),
        "clock_sync" => crate::timefix::push_ntp(&app, true).await.map_err(|e| ApiErr::bad(&e)),
        "journal_on_sd" => {
            let mut s = crate::storage::StorageSettings::load(&app);
            s.journal_on_sd = true;
            match netd(&app, NetdRequest::SetJournal { on_sd: true, sync_minutes: s.journal_sync_minutes, max_mb: s.journal_max_mb }).await
            {
                Ok(_) => s.save(&app).map(|_| json!({})).map_err(ApiErr::from),
                Err(e) => Err(e),
            }
        }
        other => netd(&app, NetdRequest::ComplianceFix { id: other.into() }).await.map(|j| j.0),
    };
    audit(&app, &a.username, &ip_of(&addr), "compliance.fix", &b.id, if res.is_ok() { "ok" } else { "failed" });
    res.map(Json)
}

#[derive(Deserialize)]
struct SudoReq {
    name: String,
    nopasswd: bool,
}

/// Passwordless sudo on/off for a Linux account (Clients & users → Linux users).
async fn linux_user_sudo(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<SudoReq>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SshManage)?;
    let t = format!("{} nopasswd={}", b.name, b.nopasswd);
    netd_audited(&app, &a.username, &ip_of(&addr), "linux.user.sudo", &t, NetdRequest::SetSudoNopasswd { name: b.name, on: b.nopasswd })
        .await
}

// -------------------------------------------------- TLS cipher order (D59)

async fn tls_ciphers_get(State(app): St, h: HeaderMap, m: Method) -> R {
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
struct TlsCiphers {
    order: String,
}

/// Encryption settings are a security control: `security.manage` + elevation,
/// audited. Every choice stays encrypted; only the preferred cipher changes.
async fn tls_ciphers_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<TlsCiphers>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let order = crate::tls_server::CipherOrder::parse(&b.order).ok_or_else(|| ApiErr::bad("order must be auto, chacha or aes"))?;
    let old = app.db.setting("tls.cipher_order")?.unwrap_or_else(|| "auto".into());
    crate::tls_server::reload(order)?;
    app.db.set_setting("tls.cipher_order", order.as_str())?;
    audit(&app, &a.username, &ip_of(&addr), "tls.ciphers", &format!("{old} → {} ({})", order.as_str(), order.describe()), "ok");
    Ok(Json(json!({ "ok": true, "active": order.describe() })))
}

// ------------------------------------------- unencrypted LAN video (D62)

async fn plain_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    Ok(Json(json!({
        "enabled": crate::plain::enabled(&app),
        "port": crate::plain::port(&app),
        "running": crate::plain::running(),
    })))
}

#[derive(Deserialize)]
struct PlainSet {
    enabled: bool,
    port: Option<u16>,
}

/// Turning encryption off is a security decision: `security.manage` +
/// elevation, audited; the Security checks page shows it as failed while on.
async fn plain_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<PlainSet>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let port = b.port.unwrap_or_else(|| crate::plain::port(&app));
    let reserved =
        [app.cfg.server.https_port, app.cfg.server.http_port, crate::ha::HaSettings::load(&app).rtsp_port, crate::rdp::port(&app)];
    if port < 1024 || reserved.contains(&port) {
        return Err(ApiErr::bad("port must be 1024–65535 and not used by TapKVM's other services"));
    }
    app.db.set_setting(crate::plain::KEY_PORT, &port.to_string())?;
    app.db.set_setting(crate::plain::KEY_ENABLED, if b.enabled { "1" } else { "0" })?;
    let what = if b.enabled { format!("ON (unencrypted video, port {port}, local network only)") } else { "off".into() };
    audit(&app, &a.username, &ip_of(&addr), "stream.plain_lan", &what, "ok");
    Ok(Json(json!({ "ok": true })))
}

/// Remote Desktop server settings (D65). Works in builds without RDP too
/// (`available: false`), so the page can say so.
async fn rdp_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let port = app.db.setting("rdp.port")?.and_then(|v| v.parse::<u16>().ok()).unwrap_or(3389);
    Ok(Json(json!({
        "available": cfg!(feature = "rdp"),
        "enabled": app.setting_bool("rdp.enabled", false),
        "port": port,
        "fingerprint": app.tls_fingerprint,
    })))
}

#[derive(Deserialize)]
struct RdpSet {
    enabled: bool,
    port: Option<u16>,
}

/// Opening a remote-access port is a security decision: `security.manage` +
/// elevation, audited.
async fn rdp_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<RdpSet>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    if b.enabled && !cfg!(feature = "rdp") {
        return Err(ApiErr::bad("this build has no Remote Desktop server"));
    }
    let port = b.port.unwrap_or(3389);
    let reserved =
        [app.cfg.server.https_port, app.cfg.server.http_port, crate::ha::HaSettings::load(&app).rtsp_port, crate::plain::port(&app)];
    if port < 1024 || reserved.contains(&port) {
        return Err(ApiErr::bad("port must be 1024–65535 and not used by TapKVM's other services"));
    }
    app.db.set_setting("rdp.port", &port.to_string())?;
    app.db.set_setting("rdp.enabled", if b.enabled { "1" } else { "0" })?;
    let what = if b.enabled { format!("on, port {port}") } else { "off".into() };
    audit(&app, &a.username, &ip_of(&addr), "rdp.settings", &what, "ok");
    Ok(Json(json!({ "ok": true })))
}

/// Kernel modules (D67): loaded now, and the boot list. Reading needs no root.
async fn modules_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    Ok(Json(json!({ "loaded": crate::modules::loaded(), "boot": crate::modules::persisted() })))
}

#[derive(Deserialize)]
struct ModuleSet {
    name: String,
    load: bool,
    #[serde(default)]
    persist: bool,
}

/// Load/unload a module (and the boot list): `system.manage` + elevation, audited.
async fn modules_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<ModuleSet>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let name = b.name.trim().to_string();
    if !crate::modules::valid_name(&name) {
        return Err(ApiErr::bad("not a valid module name"));
    }
    if !b.load && crate::modules::protected(&name) {
        return Err(ApiErr::bad(format!("{name} is needed by TapKVM and can't be unloaded from here")));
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
async fn packages_get(State(app): St, h: HeaderMap, m: Method) -> R {
    // Read-only, so no elevation prompt just for opening the System page.
    need(&app, &h, &m, Perm::SettingsView)?;
    let r = app.netd.request(&NetdRequest::PackageUpdates).await.map_err(ApiErr::unavailable)?;
    if !r.ok {
        return Err(ApiErr::bad(r.error.unwrap_or_else(|| "failed".into())));
    }
    let pm = r.data["pm"].as_str().unwrap_or("").to_string();
    let user = crate::terminal::user(&app);
    let cmds = crate::modules::package_commands(&pm, user == "root");
    Ok(Json(json!({
        "pm": pm,
        "updates": r.data["updates"],
        "upgrade_cmd": cmds.as_ref().map(|c| c.0.clone()),
        "install_cmd": cmds.map(|c| c.1),
        "terminal": crate::terminal::enabled(&app),
    })))
}

/// Web terminal settings (D66).
async fn terminal_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    Ok(Json(json!({ "enabled": crate::terminal::enabled(&app), "user": crate::terminal::user(&app) })))
}

#[derive(Deserialize)]
struct TerminalSet {
    enabled: bool,
    user: String,
}

/// Turning the terminal on is a security decision: `security.manage` +
/// elevation, audited.
async fn terminal_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<TerminalSet>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let user = b.user.trim();
    if !user.is_empty() && !crate::netd_term::valid_name(user) {
        return Err(ApiErr::bad("not a valid Linux user name"));
    }
    if b.enabled && user.is_empty() {
        return Err(ApiErr::bad("choose the Linux account the terminal runs as"));
    }
    // Refuse a typo or a system account now, not when someone opens the terminal.
    if b.enabled
        && let Err(e) = crate::netd_term::account(user)
    {
        return Err(ApiErr::bad(format!("{e}")));
    }
    app.db.set_setting("terminal.user", user)?;
    app.db.set_setting("terminal.enabled", if b.enabled { "1" } else { "0" })?;
    let what = if b.enabled { format!("on, as {user}") } else { "off".into() };
    audit(&app, &a.username, &ip_of(&addr), "terminal.settings", &what, "ok");
    Ok(Json(json!({ "ok": true })))
}

/// Single-use token to open the terminal: `terminal.use` and an elevated
/// session (D66).
async fn terminal_token(State(app): St, h: HeaderMap, m: Method) -> R {
    let s = need_elev(&app, &h, &m, Perm::TerminalUse)?;
    if !crate::terminal::enabled(&app) {
        return Err(ApiErr::bad("the web terminal is off (Settings → Web terminal)"));
    }
    let (_, parent) = caller(&app, &h, &m)?;
    let token = app.sessions.issue_terminal(s.user_id, &parent)?;
    Ok(Json(json!({ "token": token })))
}

async fn terminal_ws(State(app): St, ConnectInfo(addr): Ip, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(64 * 1024).on_upgrade(move |sock| crate::terminal::handle(sock, app, addr))
}

/// A single-use token for the unencrypted LAN stream, for apps (device
/// sign-ins) on a local address while the setting is on (D62).
async fn plain_token(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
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

// -------------------------------------------------- session times (D56)

async fn session_times_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    use crate::sessions_cfg::*;
    Ok(Json(json!({
        "settings": SessionTimes::load(&app),
        "defaults": SessionTimes::defaults(&app),
        "limits": { "max_hours": MAX_HOURS_RANGE, "idle_minutes": IDLE_MINUTES_RANGE, "elevated_minutes": ELEVATED_MINUTES_RANGE },
    })))
}

/// A security control (SOC 2 session management): `security.manage` + elevation, audited.
async fn session_times_set(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Json(b): Json<crate::sessions_cfg::SessionTimes>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    b.validate().map_err(|e| ApiErr::bad(&e))?;
    let old = crate::sessions_cfg::SessionTimes::load(&app);
    b.save(&app)?;
    b.apply(&app);
    audit(
        &app,
        &a.username,
        &ip_of(&addr),
        "session.times",
        &format!(
            "session {}→{} h, idle {}→{} min, elevated {}→{} min",
            old.max_hours, b.max_hours, old.idle_minutes, b.idle_minutes, old.elevated_minutes, b.elevated_minutes
        ),
        "ok",
    );
    Ok(Json(json!({ "ok": true })))
}

// ------------------------------------------------------- storage (D52)

async fn storage_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let s = crate::storage::StorageSettings::load(&app);
    let db_bytes = std::fs::metadata(app.cfg.db_path()).map(|m| m.len()).unwrap_or(0);
    // Quick saves: assume ~20 security changes a day for the estimate.
    Ok(Json(json!({
        "settings": s,
        "limits": {
            "flush_minutes": crate::storage::FLUSH_MIN_RANGE,
            "security_flush_seconds": crate::storage::SECURITY_FLUSH_RANGE,
            "journal_sync_minutes": crate::storage::JOURNAL_SYNC_RANGE,
            "journal_max_mb": crate::storage::JOURNAL_MAX_RANGE,
        },
        "defaults": crate::storage::StorageSettings::default(),
        "db_bytes": db_bytes,
        "estimate": crate::storage::estimate(&s, db_bytes, 20),
    })))
}

async fn storage_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<crate::storage::StorageSettings>) -> R {
    let old = crate::storage::StorageSettings::load(&app);
    // Where the system log lives is a system change (root helper): elevated.
    let journal_changed =
        (b.journal_on_sd, b.journal_sync_minutes, b.journal_max_mb) != (old.journal_on_sd, old.journal_sync_minutes, old.journal_max_mb);
    let a = if journal_changed { need_elev(&app, &h, &m, Perm::SystemManage)? } else { need(&app, &h, &m, Perm::SettingsManage)? };
    b.validate().map_err(|e| ApiErr::bad(&e))?;
    if journal_changed {
        let _ =
            netd(&app, NetdRequest::SetJournal { on_sd: b.journal_on_sd, sync_minutes: b.journal_sync_minutes, max_mb: b.journal_max_mb })
                .await?;
    }
    b.save(&app)?;
    let what = format!(
        "database every {} min, {} s after security changes, system log {}",
        b.flush_minutes,
        b.security_flush_seconds,
        if b.journal_on_sd {
            format!("on SD (every {} min, max {} MB)", b.journal_sync_minutes, b.journal_max_mb)
        } else {
            "in RAM".into()
        }
    );
    audit(&app, &a.username, &ip_of(&addr), "storage.change", &what, "ok");
    Ok(Json(json!({ "ok": true })))
}

// ------------------------------------------------- alerts + syslog (G8, G18)

async fn alerts_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let c = crate::alerts::AlertCfg::load(&app);
    let g = |k: &str| app.db.setting(k).ok().flatten().unwrap_or_default();
    Ok(Json(json!({
        "webhook_url": c.webhook_url, "ntfy_url": c.ntfy_url,
        "smtp_url": c.smtp_url, "smtp_user": c.smtp_user, "smtp_password_set": !c.smtp_password.is_empty(),
        "email_from": c.email_from, "email_to": c.email_to, "min_level": c.min_level,
        "channels": c.channels(),
        "syslog_target": g("syslog.target"),
        "syslog_min_level": Some(g("syslog.min_level")).filter(|l| !l.is_empty()).unwrap_or_else(|| "info".into()),
    })))
}

/// Change alert destinations. Elevated: they decide where log text is sent.
async fn alerts_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<serde_json::Map<String, Value>>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SettingsManage)?;
    let mut changed = vec![];
    let mut writes = vec![];
    for (k, v) in &b {
        let v = v.as_str().ok_or_else(|| ApiErr::bad(format!("{k}: expected a string")))?.trim().to_string();
        match k.as_str() {
            "syslog_target" => {
                crate::syslog::normalize_target(&v).map_err(ApiErr::bad)?;
                writes.push(("syslog.target".to_string(), v));
            }
            "syslog_min_level" => {
                if !["info", "warn", "error"].contains(&v.as_str()) {
                    return Err(ApiErr::bad("syslog_min_level must be info, warn or error"));
                }
                writes.push(("syslog.min_level".to_string(), v));
            }
            k if crate::alerts::KEYS.contains(&k) => {
                crate::alerts::validate(k, &v).map_err(ApiErr::bad)?;
                writes.push((format!("alerts.{k}"), v));
            }
            other => return Err(ApiErr::bad(format!("unknown field {other}"))),
        }
    }
    for (k, v) in writes {
        app.db.set_setting(&k, &v)?;
        changed.push(if k.contains("password") { format!("{k}=***") } else { format!("{k}={v}") });
    }
    audit(&app, &a.username, &ip_of(&addr), "alerts.change", &changed.join(", "), "ok");
    Ok(Json(json!({"ok": true})))
}

async fn alerts_test(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SettingsManage)?;
    let cfg = crate::alerts::AlertCfg::load(&app);
    if cfg.channels().is_empty() {
        return Err(ApiErr::bad("no alert destination configured"));
    }
    let ev = crate::events::Event {
        ts: crate::events::now_ms(),
        level: "warn".into(),
        source: "alerts".into(),
        message: format!("Test alert from {} (sent by {})", app.server_name, a.username),
    };
    let res = crate::alerts::deliver(&cfg, &app.server_name, &[ev]).await;
    let out: Vec<Value> = res.iter().map(|(c, r)| json!({ "channel": c, "ok": r.is_ok(), "error": r.as_ref().err() })).collect();
    let ok = res.iter().all(|(_, r)| r.is_ok());
    audit(&app, &a.username, &ip_of(&addr), "alerts.test", "", if ok { "ok" } else { "failed" });
    Ok(Json(json!({ "results": out })))
}

// ------------------------------------------------------ scheduled backups (G9)

#[derive(Deserialize)]
struct BackupSched {
    schedule: String,
    dir: Option<String>,
    keep: Option<usize>,
}

async fn backup_schedule(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<BackupSched>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SettingsManage)?;
    if !["off", "daily", "weekly"].contains(&b.schedule.as_str()) {
        return Err(ApiErr::bad("schedule must be off, daily or weekly"));
    }
    let dir = b.dir.unwrap_or_default().trim().to_string();
    if b.schedule != "off" && !dir.starts_with('/') {
        return Err(ApiErr::bad("choose an absolute directory, ideally on a USB drive (e.g. /media/usb/tapkvm-backups)"));
    }
    if dir.chars().any(|c| c.is_control()) || dir.contains("..") {
        return Err(ApiErr::bad("invalid directory"));
    }
    let keep = b.keep.unwrap_or(7);
    if !(1..=100).contains(&keep) {
        return Err(ApiErr::bad("keep must be 1–100"));
    }
    app.db.set_setting("backup.schedule", &b.schedule)?;
    app.db.set_setting("backup.dir", &dir)?;
    app.db.set_setting("backup.keep", &keep.to_string())?;
    audit(&app, &a.username, &ip_of(&addr), "backup.schedule", &format!("{} {dir} keep {keep}", b.schedule), "ok");
    Ok(Json(crate::monitor::backup_status(&app)))
}

async fn backup_run(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SettingsManage)?;
    flush_events(&app);
    let r = crate::monitor::backup_now(&app).await;
    audit(&app, &a.username, &ip_of(&addr), "backup.run", "", if r.is_ok() { "ok" } else { "failed" });
    r.map(Json).map_err(ApiErr::bad)
}

async fn input_rescan(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::InputControl)?;
    audit(&app, &a.username, &ip_of(&addr), "input.rescan", "", "ok");
    app.sup_tx.send(SupervisorCmd::Rescan).await?;
    Ok(Json(json!({"ok": true})))
}

async fn input_restart(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::InputControl)?;
    audit(&app, &a.username, &ip_of(&addr), "input.restart", "", "ok");
    app.sup_tx.send(SupervisorCmd::Restart).await?;
    Ok(Json(json!({"ok": true})))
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

#[cfg(not(unix))]
async fn netd_download(_app: &App, _req: NetdRequest, _n: &str) -> Result<Response, ApiErr> {
    Err(ApiErr::unavailable("only available on Linux"))
}

fn content_length(h: &HeaderMap) -> Result<u64, ApiErr> {
    h.get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| ApiErr(StatusCode::LENGTH_REQUIRED, "Content-Length required".into(), None))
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

// --------------------------------------------------------------------- wifi

async fn wifi_status(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let mut v = netd(&app, NetdRequest::Status).await?.0;
    if let Some(o) = v.as_object_mut() {
        o.remove("events");
    }
    Ok(Json(v))
}

async fn wifi_scan(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::NetworkManage)?;
    netd(&app, NetdRequest::Scan).await
}

#[derive(Deserialize)]
pub struct WifiConnect {
    pub ssid: String,
    pub password: Option<String>,
}

async fn wifi_connect(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<WifiConnect>) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    let t = b.ssid.clone();
    netd_audited(&app, &a.username, &ip_of(&addr), "wifi.connect", &t, NetdRequest::Connect { ssid: b.ssid, password: b.password }).await
}

#[derive(Deserialize)]
struct Ssid {
    ssid: String,
}

async fn wifi_forget(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Ssid>) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    let t = b.ssid.clone();
    netd_audited(&app, &a.username, &ip_of(&addr), "wifi.forget", &t, NetdRequest::Forget { ssid: b.ssid }).await
}

#[derive(Deserialize)]
struct Hotspot {
    password: Option<String>,
    ssid: Option<String>,
}

async fn hotspot_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Hotspot>) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    let req = NetdRequest::SetHotspot { password: b.password.filter(|p| !p.is_empty()), ssid: b.ssid.filter(|s| !s.is_empty()) };
    netd_audited(&app, &a.username, &ip_of(&addr), "hotspot.settings", "", req).await
}

async fn hotspot_start(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    netd_audited(&app, &a.username, &ip_of(&addr), "hotspot.start", "", NetdRequest::StartHotspot).await
}

async fn hotspot_stop(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    netd_audited(&app, &a.username, &ip_of(&addr), "hotspot.stop", "", NetdRequest::StopHotspot).await
}

// ------------------------------------------------------------------- system

async fn reboot(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    let _ = app.db.flush();
    netd_audited(&app, &a.username, &ip_of(&addr), "system.reboot", "", NetdRequest::Reboot).await
}

async fn restart(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    let _ = app.db.flush();
    netd_audited(&app, &a.username, &ip_of(&addr), "system.restart", "", NetdRequest::RestartServer).await
}

async fn flush_db(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SettingsManage)?;
    flush_events(&app);
    let r = app.db.flush()?;
    audit(&app, &a.username, &ip_of(&addr), "db.flush", "", "ok");
    app.storage.lock().unwrap().record(Ok(&r));
    Ok(Json(json!(r)))
}

async fn backup(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> Result<Response, ApiErr> {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    flush_events(&app);
    let snap = crate::app::runtime_dir().join("backup.db");
    app.db.snapshot_to(&snap)?;
    audit(&app, &a.username, &ip_of(&addr), "backup.download", "", "ok");
    let _ = app.db.set_setting("backup.last_download", &unix_now().to_string());
    let r = netd_download(&app, NetdRequest::Backup { db_snapshot: snap.to_string_lossy().into_owned() }, "tapkvm-backup.tar.gz").await;
    // The netd side reads the snapshot before streaming starts; remove it shortly after.
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        let _ = std::fs::remove_file(snap);
    });
    r
}

async fn restore(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, body: Body) -> R {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    let size = content_length(&h)?;
    let _ = app.db.flush();
    let r = netd_upload(&app, NetdRequest::Restore { size }, body).await;
    audit(&app, &a.username, &ip_of(&addr), "backup.restore", &format!("{size} bytes"), if r.is_ok() { "ok" } else { "failed" });
    let _ = app.db.flush();
    r
}

async fn update(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, body: Body) -> R {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    let size = content_length(&h)?;
    let r = netd_upload(&app, NetdRequest::Update { size }, body).await;
    let target = r.as_ref().ok().and_then(|j| j.0["version"].as_str().map(String::from)).unwrap_or_default();
    audit(
        &app,
        &a.username,
        &ip_of(&addr),
        "server.update",
        &format!("from {} to {target}", env!("CARGO_PKG_VERSION")),
        match &r {
            Ok(_) => "ok",
            Err(e) => &e.1,
        },
    );
    let _ = app.db.flush();
    r
}

async fn diagnostics(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> Result<Response, ApiErr> {
    let a = need_elev(&app, &h, &m, Perm::LogsView)?;
    flush_events(&app);
    let dump = crate::app::runtime_dir().join("events.txt");
    let evs = app.db.query_events("info", "", 0, None)?;
    let text: String =
        evs.iter().rev().map(|e| format!("{}\t{}\t{}\t{}\n", crate::events::fmt_ts(e.ts), e.level, e.source, e.message)).collect();
    std::fs::write(&dump, text)?;
    audit(&app, &a.username, &ip_of(&addr), "diagnostics.download", "", "ok");
    netd_download(&app, NetdRequest::Diagnostics { extra: Some(dump.to_string_lossy().into_owned()) }, "tapkvm-diagnostics.tar.gz").await
}

// ---------------------------------------------------------------------- SSH

#[derive(Deserialize)]
struct UserQ {
    user: String,
}

async fn ssh_users(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SshManage)?;
    netd(&app, NetdRequest::LinuxUsers).await
}

async fn ssh_keys(State(app): St, h: HeaderMap, m: Method, Query(q): Query<UserQ>) -> R {
    need(&app, &h, &m, Perm::SshManage)?;
    let mut v = netd(&app, NetdRequest::SshKeys { user: q.user }).await?.0;
    if let Some(o) = v.as_object_mut() {
        o.remove("raw");
    }
    Ok(Json(v))
}

async fn ssh_keys_download(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Query(q): Query<UserQ>,
) -> Result<Response, ApiErr> {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let v = netd(&app, NetdRequest::SshKeys { user: q.user.clone() }).await?.0;
    audit(&app, &a.username, &ip_of(&addr), "ssh.keys.download", &q.user, "ok");
    Ok(attachment(&format!("authorized_keys-{}", q.user), "text/plain", Body::from(v["raw"].as_str().unwrap_or("").to_string())))
}

#[derive(Deserialize)]
struct KeyAdd {
    user: String,
    key: String,
}

async fn ssh_key_add(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<KeyAdd>) -> R {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let t = b.user.clone();
    netd_audited(&app, &a.username, &ip_of(&addr), "ssh.key.add", &t, NetdRequest::AddSshKey { user: b.user, key: b.key }).await
}

#[derive(Deserialize)]
struct KeyDel {
    user: String,
    fingerprint: String,
}

async fn ssh_key_delete(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<KeyDel>) -> R {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let t = format!("{} {}", b.user, b.fingerprint);
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "ssh.key.remove",
        &t,
        NetdRequest::RemoveSshKey { user: b.user, fingerprint: b.fingerprint },
    )
    .await
}

#[derive(Deserialize)]
struct Keygen {
    user: String,
    comment: Option<String>,
    #[serde(default)]
    authorize: bool,
    key_type: Option<String>,
    passphrase: Option<String>,
}

async fn ssh_keygen(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Keygen>) -> R {
    // A new key is a credential: elevated, and audited with its type (never the passphrase).
    let a = need_elev(&app, &h, &m, Perm::SshManage)?;
    let kt = b.key_type.clone().unwrap_or_else(|| "ed25519".into());
    let pp = b.passphrase.clone().unwrap_or_default();
    let t = format!("{} ({kt}, passphrase={}, authorize={})", b.user, !pp.is_empty(), b.authorize);
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "ssh.keygen",
        &t,
        NetdRequest::SshKeygen {
            user: b.user,
            comment: b.comment.unwrap_or_default(),
            authorize: b.authorize,
            key_type: kt,
            passphrase: pp,
        },
    )
    .await
}

#[derive(Deserialize)]
struct SshSet {
    password_auth: Option<bool>,
    root_login: Option<String>,
}

async fn ssh_settings(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<SshSet>) -> R {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let t = format!("password_auth={:?} root_login={:?}", b.password_auth, b.root_login);
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "sshd.settings",
        &t,
        NetdRequest::SetSshSettings { password_auth: b.password_auth, root_login: b.root_login },
    )
    .await
}

#[derive(Deserialize)]
struct LinuxUser {
    name: String,
    password: Option<String>,
    #[serde(default)]
    sudo: bool,
    #[serde(default)]
    remove_home: bool,
}

async fn linux_user_create(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<LinuxUser>) -> R {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let t = format!("{} (sudo={})", b.name, b.sudo);
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "linux.user.create",
        &t,
        NetdRequest::CreateLinuxUser { name: b.name, password: b.password, sudo: b.sudo },
    )
    .await
}

async fn linux_user_delete(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<LinuxUser>) -> R {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let t = format!("{} (remove_home={})", b.name, b.remove_home);
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "linux.user.delete",
        &t,
        NetdRequest::DeleteLinuxUser { name: b.name, remove_home: b.remove_home },
    )
    .await
}

async fn linux_user_password(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<LinuxUser>) -> R {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let t = b.name.clone();
    let pw = b.password.ok_or_else(|| ApiErr::bad("password required"))?;
    netd_audited(&app, &a.username, &ip_of(&addr), "linux.user.password", &t, NetdRequest::SetLinuxPassword { name: b.name, password: pw })
        .await
}

// -------------------------------------------------------------------- files

#[derive(Deserialize)]
struct PathQ {
    path: String,
    #[serde(default)]
    overwrite: bool,
}

async fn files_list(State(app): St, h: HeaderMap, m: Method, Query(q): Query<PathQ>) -> R {
    need(&app, &h, &m, Perm::FilesRead)?;
    netd(&app, NetdRequest::ListDir { path: q.path }).await
}

async fn files_download(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Query(q): Query<PathQ>,
) -> Result<Response, ApiErr> {
    let a = need(&app, &h, &m, Perm::FilesRead)?;
    let r = netd_download(&app, NetdRequest::Download { path: q.path.clone() }, "download").await;
    audit(&app, &a.username, &ip_of(&addr), "file.download", &q.path, if r.is_ok() { "ok" } else { "failed" });
    r
}

async fn files_upload(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Query(q): Query<PathQ>, body: Body) -> R {
    let a = need(&app, &h, &m, Perm::FilesWrite)?;
    let size = content_length(&h)?;
    let r = netd_upload(&app, NetdRequest::Upload { path: q.path.clone(), size, overwrite: q.overwrite }, body).await;
    audit(
        &app,
        &a.username,
        &ip_of(&addr),
        "file.upload",
        &format!("{} ({size} bytes)", q.path),
        match &r {
            Ok(_) => "ok",
            Err(e) => &e.1,
        },
    );
    r
}

#[derive(Deserialize)]
struct FileOp {
    path: Option<String>,
    from: Option<String>,
    to: Option<String>,
    #[serde(default)]
    recursive: bool,
}

async fn files_mkdir(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<FileOp>) -> R {
    let a = need(&app, &h, &m, Perm::FilesWrite)?;
    let p = b.path.ok_or_else(|| ApiErr::bad("path required"))?;
    netd_audited(&app, &a.username, &ip_of(&addr), "file.mkdir", &p.clone(), NetdRequest::Mkdir { path: p }).await
}

async fn files_rename(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<FileOp>) -> R {
    let a = need(&app, &h, &m, Perm::FilesWrite)?;
    let (f, t) = (b.from.ok_or_else(|| ApiErr::bad("from required"))?, b.to.ok_or_else(|| ApiErr::bad("to required"))?);
    netd_audited(&app, &a.username, &ip_of(&addr), "file.rename", &format!("{f} -> {t}"), NetdRequest::Rename { from: f, to: t }).await
}

async fn files_delete(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<FileOp>) -> R {
    let a = need(&app, &h, &m, Perm::FilesWrite)?;
    let p = b.path.ok_or_else(|| ApiErr::bad("path required"))?;
    let t = format!("{p} (recursive={})", b.recursive);
    netd_audited(&app, &a.username, &ip_of(&addr), "file.delete", &t, NetdRequest::Delete { path: p, recursive: b.recursive }).await
}
