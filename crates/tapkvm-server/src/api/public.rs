//! Routes anyone can reach: server info, sign-in, pairing, the one-time sign-in code.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).

use super::*;

// ------------------------------------------------------------------- public

/// Public, before sign-in: only what an app needs to pin the certificate and
/// check compatibility. No software version: it would tell an attacker which
/// known flaws to try (signed-in admins see it in `/api/status`).
pub(crate) async fn info_h(State(app): St) -> Json<Value> {
    Json(json!({
        "name": app.server_name,
        "protocol": tapkvm_proto::PROTOCOL_VERSION,
        "fingerprint": app.tls_fingerprint,
        // The tunnel's hostname while remote access is on (D159): the apps keep it and
        // use it when the private network does not answer.
        "tunnel": crate::tunnel::host(&app),
    }))
}

/// The key of the lock of a user name: one for the private network, one for the tunnel.
fn user_key(username: &str) -> String {
    auth::place_key(&format!("u:{}", username.trim().to_lowercase()))
}

pub(crate) async fn check_password(app: &Arc<App>, username: &str, password: &str, ip: &str) -> Result<crate::db::User, ApiErr> {
    // Item 16 F5: a space a phone keyboard or a paste adds is not part of the
    // name (lookup and lock-out key alike); the password is never trimmed.
    let username = username.trim();
    // Real usernames are ≤ 32 characters, passwords ≤ 128 (security review A1:
    // huge values would otherwise fill memory and the audit trail).
    if username.chars().count() > 64 || password.len() > 1024 {
        return Err(ApiErr::bad("username or password too long"));
    }
    let ukey = user_key(username);
    // IPv6: one limit per /64 network (D175). The audit trail keeps the real address.
    let lk = auth::limit_key(ip);
    let lk = lk.as_str();
    // The per-username lock doesn't apply from an address this user signed in
    // from successfully before (review A6: otherwise anyone could keep an admin
    // locked out); the per-address limit still does.
    // The exact address counts, not its /64: a neighbour there is another host.
    let known_key = format!("{ukey}|{}", auth::exact_address(ip));
    let known = app.login_known.contains(&known_key);
    if !app.login_ip.allowed(lk) || (!known && !app.login_user.allowed(&ukey)) {
        // Audit the first refusal per key and window only (review A1).
        if app.login_ip.first_refusal(lk) | app.login_user.first_refusal(&ukey) {
            audit(app, username, ip, "login", "", "throttled (further attempts in this window are not logged)");
        }
        return Err(ApiErr(StatusCode::TOO_MANY_REQUESTS, "too many failed attempts. Try again in 10 minutes".into(), None, None));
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
                "the box is busy with other sign-ins. Try again in a moment".into(),
                None,
                None,
            ));
        }
    };
    // Ask the limits again now that this attempt holds a slot: failures are
    // counted while the slot is held, so a burst of parallel guesses that all
    // passed the check above while the count was still 0 stops here instead
    // of being checked one after another (at most one over the limit with two
    // slots).
    if !app.login_ip.allowed(lk) || (!known && !app.login_user.allowed(&ukey)) {
        if app.login_ip.first_refusal(lk) | app.login_user.first_refusal(&ukey) {
            audit(app, username, ip, "login", "", "throttled (further attempts in this window are not logged)");
        }
        return Err(ApiErr(StatusCode::TOO_MANY_REQUESTS, "too many failed attempts. Try again in 10 minutes".into(), None, None));
    }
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
            app.login_ip.success(lk);
            app.login_user.success(&ukey);
            app.login_known.insert(&known_key);
            Ok(u)
        }
        _ => {
            app.login_ip.fail(lk);
            app.login_user.fail(&ukey);
            audit(app, username, ip, "login", "", "failed: wrong username or password");
            Err(ApiErr(StatusCode::UNAUTHORIZED, "wrong username or password".into(), None, None))
        }
    }
}

/// Verify a TOTP code, or a one-time recovery code (G3), for `uid`, with
/// replay protection. Returns Ok(()) if valid.
/// What someone with an authenticator is told while the device key is locked (D140).
pub(crate) const KEY_LOCKED_2FA: &str = "The key of this device is locked (its TPM changed or cannot be used), so authenticator codes cannot be checked. Sign in with one of your recovery codes. Then see Settings → Security → Hardware trust for the recovery steps. The steps are: put the original TPM back, restore an encrypted backup (System → Storage & backup → Backups), or factory-reset the device from the root command line (docs/SECURITY.md, \"Locked device key\").";

pub(crate) fn check_totp(app: &App, uid: i64, code: &str, ip: &str) -> Result<(), ApiErr> {
    check_totp_at(app, uid, code, ip, unix_now() as u64)
}

/// [`check_totp`] at an explicit time (the browser's, when our clock is untrusted; D40).
pub(crate) fn check_totp_at(app: &App, uid: i64, code: &str, ip: &str, at: u64) -> Result<(), ApiErr> {
    check_totp_inner(app, uid, code, ip, at, false)
}

/// `allow_last_step`: also accept the most recently used code (only for a
/// confirmation inside an already elevated session: the user just typed it
/// to elevate and the authenticator has not shown a new one yet).
pub(crate) fn check_totp_inner(app: &App, uid: i64, code: &str, ip: &str, at: u64, allow_last_step: bool) -> Result<(), ApiErr> {
    let (secret, enabled, seen) = match app.db.totp(uid) {
        Ok(t) => t,
        // The device key is locked (TPM mismatch, D135): authenticator codes
        // can't be checked, recovery codes (stored as hashes) still can (D140).
        // A damaged secret is treated the same way. Either way the second
        // factor is still required: only a valid recovery code passes.
        Err(e) => {
            let (enabled, seen) = app.db.totp_state(uid)?;
            if enabled && auth::normalize_recovery(code).is_some() {
                (Some(String::new()), true, seen)
            } else if crate::hwtrust::key_problem().is_some() {
                return Err(ApiErr(StatusCode::SERVICE_UNAVAILABLE, KEY_LOCKED_2FA.into(), Some("device_key_locked"), None));
            } else {
                warn!("the authenticator secret of user {uid} cannot be opened: {e:#}");
                return Err(ApiErr(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "your authenticator secret cannot be read on this device. Sign in with one of your recovery codes".into(),
                    Some("totp_unreadable"),
                    None,
                ));
            }
        }
    };
    let last = if allow_last_step { seen - 1 } else { seen };
    if enabled && code.trim().is_empty() {
        // Nothing entered (e.g. a password sent instead): not a guess, don't count it.
        return Err(ApiErr(StatusCode::UNAUTHORIZED, "enter the code from your authenticator app".into(), Some("totp_required"), None));
    }
    let secret = secret.filter(|_| enabled).ok_or_else(|| ApiErr::bad("TOTP is not enabled"))?;
    let key = auth::place_key(&format!("totp:{uid}"));
    if !app.totp_limit.allowed(&key) {
        return Err(ApiErr(
            StatusCode::TOO_MANY_REQUESTS,
            "too many wrong authenticator codes. Try again in 10 minutes".into(),
            Some("totp_throttled"),
            None,
        ));
    }
    let r = verify_second_factor(app, uid, &secret, seen, last, code, ip, at);
    match &r {
        Ok(()) => app.totp_limit.success(&key),
        Err(_) => app.totp_limit.fail(&key),
    }
    r
}

/// `seen` is the used step as read from the database, `last` the newest step
/// that may not be used again (`seen`, or one less for a confirmation).
#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_second_factor(
    app: &App,
    uid: i64,
    secret: &str,
    seen: i64,
    last: i64,
    code: &str,
    ip: &str,
    at: u64,
) -> Result<(), ApiErr> {
    if let Some(rc) = auth::normalize_recovery(code) {
        let name = app.db.user_by_id(uid)?.map(|u| u.username).unwrap_or_default();
        if app.db.use_recovery_code(uid, &auth::token_hash(&rc))? {
            let left = app.db.recovery_codes_left(uid)?;
            audit(app, &name, ip, "totp.recovery_code", &format!("{left} left"), "ok");
            if left <= 2 {
                warn!("{name} has only {left} TOTP recovery codes left. Make new ones in Security");
            }
            return Ok(());
        }
        audit(app, &name, ip, "totp.recovery_code", "", "failed: unknown or used code");
        return Err(ApiErr(StatusCode::UNAUTHORIZED, "unknown or already used recovery code".into(), Some("totp_invalid"), None));
    }
    match crate::totp::verify(secret, code, at, last) {
        // Claimed atomically: the same code sent twice at once works once.
        Some(step) if app.db.claim_totp_step(uid, seen, step)? => Ok(()),
        Some(_) => Err(ApiErr(StatusCode::UNAUTHORIZED, "wrong or already used TOTP code".into(), Some("totp_invalid"), None)),
        None => {
            let mut msg = String::from("wrong or already used TOTP code");
            if let Some(w) = crate::clock::status_for(&app.clock).warning {
                msg.push_str(". Note: ");
                msg.push_str(&w);
            }
            Err(ApiErr(StatusCode::UNAUTHORIZED, msg, Some("totp_invalid"), None))
        }
    }
}

/// D174: through the tunnel only the apps sign in; the admin page is for the private network.
const TUNNEL_WEB: &str = "the admin page is only on the box's own network. Through remote access, only the TapKVM apps sign in";

/// D175: wrong sign-ins through the tunnel, from all addresses together, are used up.
pub(crate) fn tunnel_busy() -> ApiErr {
    ApiErr(
        StatusCode::TOO_MANY_REQUESTS,
        "too many failed attempts through remote access. Try again in 10 minutes, or on the box's own network".into(),
        None,
        None,
    )
}

pub(crate) async fn login(State(app): St, ConnectInfo(addr): Ip, h: HeaderMap, Json(req): Json<LoginRequest>) -> Result<Response, ApiErr> {
    let recv_ms = crate::events::now_ms();
    let ip = ip_of(&addr);
    let tunnel = crate::tunnel::tunnelled();
    if tunnel && req.device.is_none() {
        // Not a guess at the password (it is not checked), but it counts toward the
        // address's limit, so a loop of these is soon refused without a word.
        app.login_ip.fail(&auth::limit_key(&ip));
        if app.login_ip.refusal(&format!("login.web.tunnel|{}", auth::limit_key(&ip))).is_some() {
            audit(&app, &req.username, &ip, "login.web", "", "refused: the admin page is not served through remote access");
        }
        return Err(ApiErr::forbidden(TUNNEL_WEB));
    }
    if tunnel && !app.sessions.tunnel.login_allowed() {
        return Err(tunnel_busy());
    }
    let user = match check_password(&app, &req.username, &req.password, &ip).await {
        Ok(u) => u,
        Err(e) => {
            if tunnel && e.0 == StatusCode::UNAUTHORIZED {
                app.sessions.tunnel.login_failed();
            }
            return Err(e);
        }
    };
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
                    None,
                ));
            }
            Some(code) => {
                let r = check_totp(&app, user.id, code, &ip);
                totp_at_server = r.is_ok() && auth::normalize_recovery(code).is_none();
                if let Err(e) = r {
                    // Skew fix: our clock may be off, so try the code at the browser's time.
                    let skewed = browser_ms.filter(|b| (b - recv_ms).abs() > 30_000 && code.trim().len() == 6);
                    let ok = skewed.is_some_and(|b| check_totp_at(&app, user.id, code, &ip, (b / 1000) as u64).is_ok());
                    if !ok {
                        app.login_ip.fail(&auth::limit_key(&ip));
                        if tunnel {
                            app.sessions.tunnel.login_failed();
                        }
                        app.login_user.fail(&user_key(&req.username));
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
            if mfa_blocked(&app, user.id, &app.db.user_perms(user.id)?) {
                audit(&app, &user.username, &ip, "login.device", "", "refused: authenticator required (auth.require_totp)");
                return Err(ApiErr(StatusCode::FORBIDDEN, MFA_FIRST.into(), Some("totp_enrol_required"), None));
            }
            let name: String = dev.name.chars().take(64).collect();
            let d = app.db.upsert_device(user.id, &name, dev.platform.as_str(), &ip)?;
            let ttl = crate::sessions_cfg::SessionTimes::load(&app).app_token_secs();
            let (token, _, expires) = app.sessions.issue(user.id, Some(d.id), "device", ttl)?;
            audit(&app, &user.username, &ip, "login.device", &format!("{} ({})", d.name, d.platform), "ok");
            Ok(Json(LoginResponse { token, user: user.username, role: user.role, device_id: Some(d.id), expires }).into_response())
        }
        None => {
            if !crate::perm::web_access(&app.db.user_perms(user.id)?) {
                audit(&app, &user.username, &ip, "login.web", "", "refused: viewer accounts use the app");
                return Err(ApiErr::forbidden(
                    "this account can only watch with the TapKVM app. Ask an administrator for admin-page access",
                ));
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
                        "clock not corrected automatically from {}'s browser: {why}. If the browser is right, use Settings → Device → Time",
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

pub(crate) async fn pair(State(app): St, ConnectInfo(addr): Ip, Json(req): Json<PairRequest>) -> R<Json<LoginResponse>> {
    let ip = ip_of(&addr);
    let key = auth::limit_key(&ip);
    let tunnel = crate::tunnel::tunnelled();
    if !app.login_ip.allowed(&key) || (tunnel && !app.sessions.tunnel.pair_allowed()) {
        return Err(ApiErr(StatusCode::TOO_MANY_REQUESTS, "too many failed attempts".into(), None, None));
    }
    let code: String = req.code.chars().filter(|c| c.is_ascii_digit()).collect();
    let Some(uid) = app.sessions.take_pairing(&code) else {
        app.login_ip.fail(&key);
        // D175: wrong codes through the tunnel have a budget of their own, so
        // guessing from the internet does not cancel the codes of the private network.
        if tunnel {
            app.sessions.tunnel.pair_failed();
        } else if app.sessions.pairing_failed() {
            warn!(
                "pairing: {} wrong codes in 10 minutes from all addresses. All open pairing codes are cancelled",
                crate::auth::PAIR_FAIL_BUDGET
            );
            audit(&app, "system", &ip, "pair.codes_cancelled", "too many wrong codes", "ok");
        }
        audit(&app, "-", &ip, "pair", "", "failed: invalid code");
        return Err(ApiErr(StatusCode::UNAUTHORIZED, "invalid or expired pairing code".into(), None, None));
    };
    let user = app.db.user_by_id(uid)?.filter(|u| !u.disabled).ok_or_else(ApiErr::unauth)?;
    if mfa_blocked(&app, user.id, &app.db.user_perms(user.id)?) {
        audit(&app, &user.username, &ip, "pair", "", "refused: authenticator required (auth.require_totp)");
        return Err(ApiErr(StatusCode::FORBIDDEN, MFA_FIRST.into(), Some("totp_enrol_required"), None));
    }
    let name: String = req.device.name.chars().take(64).collect();
    let d = app.db.upsert_device(uid, &name, req.device.platform.as_str(), &ip)?;
    let ttl = crate::sessions_cfg::SessionTimes::load(&app).app_token_secs();
    let (token, _, expires) = app.sessions.issue(uid, Some(d.id), "device", ttl)?;
    audit(&app, &user.username, &ip, "pair", &format!("{} ({})", d.name, d.platform), "ok");
    Ok(Json(LoginResponse { token, user: user.username, role: user.role, device_id: Some(d.id), expires }))
}

/// D137: refused to accounts `auth.require_totp` blocks outside the admin page.
const MFA_FIRST: &str =
    "this device needs an authenticator for your account. Sign in to the admin page and set one up (Settings → Security), then try again";

/// Is the break-glass sign-in code compiled in (`--features login-code`)?
/// Development builds only; shown as a warning in the admin page.
pub const LOGIN_CODE_BUILD: bool = cfg!(feature = "login-code");

#[derive(Deserialize)]
pub(crate) struct LoginCode {
    code: String,
}

/// Sign in with a one-time code from `sudo tapkvm-server admin login-code` (SSH,
/// root only). The session starts elevated: whoever has root over SSH can do
/// everything anyway. Rate-limited like passwords; audited.
pub(crate) async fn login_code(State(app): St, ConnectInfo(addr): Ip, h: HeaderMap, Json(b): Json<LoginCode>) -> Result<Response, ApiErr> {
    // Build-time switch (off in production builds): without the
    // `login-code` cargo feature this endpoint doesn't exist (404).
    if !LOGIN_CODE_BUILD {
        return Err(ApiErr::not_found());
    }
    let ip = ip_of(&addr);
    if !app.login_ip.allowed(&auth::limit_key(&ip)) {
        return Err(ApiErr(StatusCode::TOO_MANY_REQUESTS, "too many failed attempts. Try again in 10 minutes".into(), None, None));
    }
    let code: String = b.code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(64).collect();
    let user = app.sessions.take_login_code(&code).and_then(|uid| app.db.user_by_id(uid).ok().flatten()).filter(|u| !u.disabled);
    let Some(user) = user.filter(|u| crate::perm::web_access(&app.db.user_perms(u.id).unwrap_or_default())) else {
        app.login_ip.fail(&auth::limit_key(&ip));
        audit(&app, "-", &ip, "login.code", "", "failed: invalid or expired code");
        return Err(ApiErr(StatusCode::UNAUTHORIZED, "invalid or expired sign-in code".into(), None, None));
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
