//! The caller's own session: who am I, elevation and lock, session list, authenticator and recovery codes.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).

use super::*;

// ------------------------------------------------------------------ session

pub(crate) async fn logout(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> Result<Response, ApiErr> {
    let (s, tok) = caller(&app, &h, &m)?;
    app.sessions.delete(&tok);
    audit(&app, &s.username, &ip_of(&addr), "logout", &s.kind, "ok");
    let cookie = format!("{COOKIE}=; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age=0");
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({"ok": true}))).into_response())
}

pub(crate) async fn session_h(State(app): St, h: HeaderMap, m: Method) -> R {
    let (s, tok) = caller(&app, &h, &m)?;
    let totp = app.db.user_by_id(s.user_id)?.map(|u| u.totp_enabled).unwrap_or(false);
    Ok(Json(json!({
        "user": s.username, "role": s.role, "csrf": s.csrf, "device_id": s.device_id,
        "totp_enabled": totp, "elevated_secs": app.sessions.elevation_left(&tok),
        "recovery_codes_left": if totp { app.db.recovery_codes_left(s.user_id)? } else { 0 },
        // How long an elevation lasts (setting session.elevated_minutes): the unlock dialog says it.
        "elevated_minutes": crate::sessions_cfg::SessionTimes::load(&app).elevated_minutes,
        // Item 16 F3: what the password dialogs say and limit (not secret).
        "password_rules": { "min": crate::auth::password_min(&app.db), "max": 128 },
    })))
}

// ----------------------------------------------------------- sessions (G4)

/// Live web sessions and app sign-ins (all users).
/// Live web sessions and app sign-ins: everyone's with `users.view`, else only the caller's own.
pub(crate) async fn sessions_list(State(app): St, h: HeaderMap, m: Method) -> R {
    let (s, tok) = own(&app, &h, &m, false)?;
    let all = s.perms.contains(&Perm::UsersView);
    let web: Vec<_> = app.sessions.list_web(Some(&tok)).into_iter().filter(|w| all || w.user_id == s.user_id).collect();
    let apps: Vec<_> = app.db.list_device_sessions()?.into_iter().filter(|d| all || d.user_id == s.user_id).collect();
    // `me`: the page offers "Sign out" on your own rows (and others' with the right permission).
    Ok(Json(json!({ "web": web, "apps": apps, "me": s.user_id })))
}

#[derive(Deserialize)]
pub(crate) struct SessId {
    id: String,
}

/// Sign out one session (web or app). Another admin's session needs elevation.
pub(crate) async fn sessions_revoke(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<SessId>) -> R {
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
    let name = target.map(|u| u.username).unwrap_or_default();
    not_above(&app, &a, owner).map_err(|e| refused(&app, &a, &ip_of(&addr), "session.revoke", &name, e))?;
    let device = app.db.session_device_by_prefix(&b.id)?;
    // Read before the sign-in goes: nobody can find the device by the number later.
    let what = match device.map(|d| app.db.device(d)).transpose()?.flatten() {
        Some(d) => format!("app {} ({}) of {name}", d.name, d.platform),
        None => match app.sessions.list_web(None).into_iter().find(|w| w.id == b.id) {
            Some(w) => format!("admin page of {name} from {}", w.ip),
            None => format!("sign-in of {name}"),
        },
    };
    let ok = app.sessions.revoke_web(&b.id) || app.db.delete_session_by_prefix(&b.id)?;
    if !ok {
        return Err(ApiErr::not_found());
    }
    // An app token: end its live stream too (tokens are only checked at connect).
    if let Some(d) = device {
        app.hub.kick_where(|v| v.device_id == Some(d));
    }
    audit(&app, &a.username, &ip_of(&addr), "session.revoke", &format!("{what} #{}", b.id), "ok");
    Ok(Json(json!({"ok": true})))
}

/// "Sign out everywhere else": every other web session of the caller.
pub(crate) async fn sessions_revoke_others(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let (s, tok) = own(&app, &h, &m, false)?;
    let n = app.sessions.revoke_other_web(s.user_id, &tok);
    audit(&app, &s.username, &ip_of(&addr), "session.revoke_others", &format!("{n} sessions"), "ok");
    Ok(Json(json!({ "revoked": n })))
}

pub(crate) async fn stream_token(State(app): St, h: HeaderMap, m: Method) -> R {
    let s = need(&app, &h, &m, Perm::PreviewView)?;
    let (_, parent) = caller(&app, &h, &m)?;
    let token = app.sessions.issue_stream(s.user_id, &parent)?;
    Ok(Json(json!({ "token": token })))
}

#[derive(Deserialize)]
pub(crate) struct Elevate {
    code: Option<String>,
    password: Option<String>,
}

/// Unlock serious actions for `session.elevated_minutes` (default 20, D30).
pub(crate) async fn elevate(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Elevate>) -> R {
    let (s, tok) = caller(&app, &h, &m)?;
    let ip = ip_of(&addr);
    if s.kind != "web" || !crate::perm::web_access(&s.perms) {
        return Err(ApiErr::forbidden("only admin-page sessions can be elevated"));
    }
    if crate::tunnel::tunnelled() && !app.sessions.tunnel.login_allowed() {
        return Err(tunnel_busy());
    }
    let u = app.db.user_by_id(s.user_id)?.ok_or_else(ApiErr::unauth)?;
    let res = if u.totp_enabled {
        check_totp(&app, u.id, &b.code.clone().unwrap_or_default(), &ip)
    } else {
        check_password(&app, &u.username, &b.password.clone().unwrap_or_default(), &ip).await.map(|_| ()).map_err(ApiErr::wrong_password)
    };
    if let Err(e) = res {
        if crate::tunnel::tunnelled() && e.0 == StatusCode::UNAUTHORIZED {
            app.sessions.tunnel.login_failed();
        }
        audit(&app, &s.username, &ip, "elevate", "", "failed");
        return Err(e);
    }
    let secs = app.sessions.elevate(&tok).ok_or_else(ApiErr::unauth)?;
    // D135: without an authenticator while one is required, the elevation
    // only unlocks setting one up (own account); serious actions stay refused.
    let enrol_only = !u.totp_enabled && app.setting_bool("auth.require_totp", false);
    let how = match (u.totp_enabled, enrol_only) {
        (true, _) => "totp",
        (false, true) => "password (authenticator required: only for setting one up)",
        _ => "password",
    };
    audit(&app, &s.username, &ip, "elevate", how, "ok");
    Ok(Json(json!({ "elevated_secs": secs, "totp_enrol_required": enrol_only })))
}

pub(crate) async fn elevate_drop(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let (s, tok) = caller(&app, &h, &m)?;
    app.sessions.drop_elevation(&tok);
    // Gap G22: leaving elevated mode is part of the trail too.
    audit(&app, &s.username, &ip_of(&addr), "elevate.drop", "", "ok");
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub(crate) struct PwChange {
    old: String,
    new: String,
    /// A weak password accepted as a risk (D142).
    risk_ack: Option<String>,
    /// Also sign out this account's apps (D175).
    #[serde(default)]
    sign_out_apps: bool,
}

pub(crate) async fn change_own_password(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<PwChange>) -> R {
    let (s, tok) = caller(&app, &h, &m)?;
    let ip = ip_of(&addr);
    check_password(&app, &s.username, &b.old, &ip).await.map_err(ApiErr::wrong_password)?;
    if let Some(why) = auth::password_length_problem(&b.new, auth::password_min(&app.db)) {
        audit(&app, &s.username, &ip, "password.change", &s.username, &format!("refused: {why}"));
        return Err(ApiErr::bad(why));
    }
    password_allowed(&app, &b.new, &s.username, b.risk_ack.as_deref(), (&s.username, &ip))?;
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&b.new)).await??;
    app.db.set_password(s.user_id, &hash)?;
    // A changed password ends the account's other admin-page sessions (SOC 2,
    // D60): if it leaked, whoever used it is signed out now. App devices keep
    // their own revocable credential (Devices), unless asked to sign out too (D175).
    let ended = app.sessions.revoke_other_web(s.user_id, &tok);
    // After the sessions, so that none of them makes a new code.
    app.sessions.end_codes(s.user_id);
    let apps = if b.sign_out_apps {
        format!(", signed out its apps ({} live)", sign_out_apps(&app, s.user_id, &s.username)?)
    } else {
        String::new()
    };
    audit(&app, &s.username, &ip, "password.change", &format!("{} (ended {ended} other admin-page sessions{apps})", s.username), "ok");
    Ok(Json(json!({"ok": true, "ended_sessions": ended, "apps_signed_out": b.sign_out_apps})))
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
pub(crate) async fn totp_setup(State(app): St, h: HeaderMap, m: Method) -> R {
    let (s, _) = own(&app, &h, &m, true)?;
    if app.db.user_by_id(s.user_id)?.map(|u| u.totp_enabled).unwrap_or(false) {
        return Err(ApiErr::bad("TOTP is already enabled"));
    }
    let secret = crate::totp::generate_secret();
    let uri = crate::totp::otpauth_uri(&format!("TapKVM {}", app.server_name()), &s.username, &secret);
    app.sessions.set_totp_pending(s.user_id, secret.clone());
    Ok(Json(json!({ "secret": secret, "uri": uri, "qr_svg": qr_svg(&uri) })))
}

#[derive(Deserialize)]
pub(crate) struct Code {
    code: String,
}

pub(crate) async fn totp_enable(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Code>) -> R {
    let (s, _) = own(&app, &h, &m, true)?;
    let key = format!("totp-enable:{}", s.user_id);
    if !app.login_user.allowed(&key) {
        return Err(ApiErr(StatusCode::TOO_MANY_REQUESTS, "too many wrong codes. Try again in 10 minutes".into(), None, None));
    }
    let secret =
        app.sessions.totp_pending(s.user_id).ok_or_else(|| ApiErr::bad("start the TOTP setup first (it expires after 10 minutes)"))?;
    let Some(step) = crate::totp::verify(&secret, &b.code, unix_now() as u64, 0) else {
        app.login_user.fail(&key);
        return Err(ApiErr(StatusCode::UNAUTHORIZED, "wrong code: check the time on your phone".into(), Some("totp_invalid"), None));
    };
    app.db.set_totp(s.user_id, Some(&secret), true)?;
    app.db.set_totp_last_step(s.user_id, step)?;
    app.sessions.clear_totp_pending(s.user_id);
    let codes = new_recovery_codes(&app, s.user_id)?;
    audit(&app, &s.username, &ip_of(&addr), "totp.enable", &s.username, "ok");
    Ok(Json(json!({"ok": true, "recovery_codes": codes})))
}

/// Issue a new set of recovery codes (old ones stop working). Only hashes are stored.
pub(crate) fn new_recovery_codes(app: &App, uid: i64) -> Result<Vec<String>, ApiErr> {
    let codes = auth::recovery_codes();
    let hashes: Vec<String> = codes.iter().filter_map(|c| auth::normalize_recovery(c)).map(|c| auth::token_hash(&c)).collect();
    app.db.set_recovery_codes(uid, &hashes)?;
    Ok(codes)
}

/// Replace the recovery codes (G3). Elevated, since they bypass the authenticator.
pub(crate) async fn totp_recovery_codes(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let (s, _) = own(&app, &h, &m, true)?;
    if !app.db.user_by_id(s.user_id)?.is_some_and(|u| u.totp_enabled) {
        return Err(ApiErr::bad("turn on the authenticator (TOTP) first"));
    }
    let codes = new_recovery_codes(&app, s.user_id)?;
    audit(&app, &s.username, &ip_of(&addr), "totp.recovery_codes.regenerate", &s.username, "ok");
    Ok(Json(json!({ "recovery_codes": codes })))
}

pub(crate) async fn totp_disable(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Code>) -> R {
    let (s, _) = own(&app, &h, &m, true)?;
    let ip = ip_of(&addr);
    if app.setting_bool("auth.require_totp", false) && crate::perm::admin_capable(&s.perms) {
        audit(&app, &s.username, &ip, "totp.disable", &s.username, "refused: required for this account (auth.require_totp)");
        return Err(ApiErr::forbidden("this device needs an authenticator for your account, so you cannot turn it off"));
    }
    if let Err(e) = check_totp_inner(&app, s.user_id, &b.code, &ip, unix_now() as u64, true) {
        audit(&app, &s.username, &ip, "totp.disable", &s.username, "failed: wrong code");
        return Err(e);
    }
    app.db.set_totp(s.user_id, None, false)?;
    audit(&app, &s.username, &ip, "totp.disable", &s.username, "ok");
    Ok(Json(json!({"ok": true})))
}
