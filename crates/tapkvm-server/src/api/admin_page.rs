//! The admin page opened from the apps (D185), at home and through the tunnel.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).
//! An administrator's app asks for a page session with its own sign-in. The session
//! goes to the local proxy in the app, not to the browser. It ends with the app's
//! sign-in. Through the tunnel it needs the switch, and the check of Elevate: the
//! authenticator code, or the password of an account without an authenticator.

use super::*;
use crate::tunnel::{KEY_ADMIN_PAGE, tunnelled};

/// The confirmation of a person who holds a signed-in app.
#[derive(Deserialize, Default)]
pub(crate) struct Confirm {
    code: Option<String>,
    password: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct RemoteSet {
    on: bool,
    #[serde(flatten)]
    confirm: Confirm,
}

/// What the app shows: the switch, and what this account may do.
pub(crate) async fn admin_page_get(State(app): St, h: HeaderMap, m: Method) -> R {
    let (s, _) = caller(&app, &h, &m)?;
    let totp = app.db.user_by_id(s.user_id)?.is_some_and(|u| u.totp_enabled);
    Ok(Json(json!({
        "remote": crate::tunnel::admin_page(&app),
        "locked": crate::tunnel::page_locked(&app),
        "tunnel": crate::tunnel::enabled(&app),
        "can_open": if tunnelled() { crate::perm::remote_admin(&s.perms) } else { crate::perm::web_access(&s.perms) },
        "can_change": s.perms.contains(&Perm::SecurityManage),
        "totp_enabled": totp,
    })))
}

/// The check of Elevate, for a caller without an elevated session. Wrong answers
/// count toward the limits of a sign-in, also the tunnel's shared one (D175).
async fn confirm(app: &Arc<App>, s: &Session, c: &Confirm, ip: &str) -> Result<(), ApiErr> {
    if tunnelled() && !app.sessions.tunnel.login_allowed() {
        return Err(tunnel_busy());
    }
    let u = app.db.user_by_id(s.user_id)?.ok_or_else(ApiErr::unauth)?;
    let given = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    let answer = given(if u.totp_enabled { &c.code } else { &c.password });
    let Some(answer) = answer else {
        let what = if u.totp_enabled { "enter the 6-digit code from your authenticator app" } else { "enter your password" };
        return Err(ApiErr(StatusCode::UNAUTHORIZED, what.into(), Some("confirm_required"), Some(json!({ "totp": u.totp_enabled }))));
    };
    let r = if u.totp_enabled {
        check_totp(app, u.id, &answer, ip)
    } else {
        check_password(app, &u.username, &answer, ip).await.map(|_| ()).map_err(ApiErr::wrong_password)
    };
    if r.as_ref().is_err_and(|e| e.0 == StatusCode::UNAUTHORIZED) && tunnelled() {
        app.sessions.tunnel.login_failed();
    }
    r
}

/// A refusal in the audit trail: one entry for each account, action and kind of
/// refusal in the limiter's window, so that a lost app that asks again and again does
/// not fill the trail (review A1).
fn refused(app: &App, s: &Session, ip: &str, action: &str, kind: &str, why: &str) {
    if app.login_ip.refusal(&format!("{action}|{}|{kind}", s.user_id)).is_some() {
        audit(app, &s.username, ip, action, "", &format!("refused: {why}"));
    }
}

/// A failed check in the trail: each wrong answer, and once that the limit is reached.
fn check_failed(app: &App, s: &Session, ip: &str, action: &str, e: &ApiErr) {
    match e {
        e if e.2 == Some("confirm_required") => {}
        e if e.0 == StatusCode::TOO_MANY_REQUESTS => refused(app, s, ip, action, "limit", &e.1),
        e => audit(app, &s.username, ip, action, "", &format!("failed: {}", e.1)),
    }
}

/// Open the admin page: a page session for the proxy of the app that asks.
pub(crate) async fn admin_page_open(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Confirm>) -> R {
    let (s, tok) = caller(&app, &h, &m)?;
    let ip = ip_of(&addr);
    if s.kind != "device" {
        return Err(ApiErr::forbidden("only the TapKVM apps open the admin page this way"));
    }
    if !crate::perm::web_access(&s.perms) {
        refused(&app, &s, &ip, "admin_page.open", "access", "no admin-page access");
        return Err(ApiErr::forbidden("this account can only watch. Ask an administrator for admin-page access"));
    }
    if tunnelled() {
        if !crate::perm::remote_admin(&s.perms) {
            refused(&app, &s, &ip, "admin_page.open", "access", "not an administrator");
            return Err(ApiErr::forbidden(
                "only an administrator can open the admin page over the internet. At home, your account can open it",
            ));
        }
        if !crate::tunnel::admin_page(&app) {
            refused(&app, &s, &ip, "admin_page.open", "off", "the admin page over the internet is off");
            return Err(ApiErr::forbidden(
                "the admin page over the internet is off. An administrator can turn it on in the app's settings",
            ));
        }
        if mfa_blocked(&app, s.user_id, &s.perms) {
            refused(&app, &s, &ip, "admin_page.open", "totp", "authenticator required (auth.require_totp)");
            return Err(totp_enrol_required());
        }
        if let Err(e) = confirm(&app, &s, &b, &ip).await {
            check_failed(&app, &s, &ip, "admin_page.open", &e);
            return Err(e);
        }
    }
    let ttl = crate::sessions_cfg::SessionTimes::load(&app).ttl_secs();
    let session = app.sessions.issue_page(s.user_id, &tok, tunnelled(), ttl)?;
    app.sessions.set_origin(&session, &ip, "TapKVM app");
    audit(&app, &s.username, &ip, "admin_page.open", "", "ok");
    Ok(Json(json!({ "session": session, "ttl": ttl })))
}

/// Off, and every page that is open through the tunnel ends (also the scanner's Fix, D187).
pub(crate) fn turn_off(app: &App) -> anyhow::Result<()> {
    app.db.set_setting(KEY_ADMIN_PAGE, "0")?;
    app.sessions.end_remote_pages();
    Ok(())
}

/// The switch. Off ends every page that is open through the tunnel.
pub(crate) async fn admin_page_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<RemoteSet>) -> R {
    let (s, _) = caller(&app, &h, &m)?;
    let ip = ip_of(&addr);
    let action = if b.on { "admin_page.remote_on" } else { "admin_page.remote_off" };
    if s.kind == "web" {
        need_elev(&app, &h, &m, Perm::SecurityManage)?;
    } else {
        if !s.perms.contains(&Perm::SecurityManage) {
            refused(&app, &s, &ip, action, "access", "not an administrator");
            return Err(ApiErr::forbidden("only an administrator can change this"));
        }
        if mfa_blocked(&app, s.user_id, &s.perms) {
            refused(&app, &s, &ip, action, "totp", "authenticator required (auth.require_totp)");
            return Err(totp_enrol_required());
        }
        if let Err(e) = confirm(&app, &s, &b.confirm, &ip).await {
            check_failed(&app, &s, &ip, action, &e);
            return Err(e);
        }
    }
    if b.on && crate::tunnel::page_locked(&app) {
        refused(&app, &s, &ip, action, "locked", "locked on the box");
        return Err(ApiErr::forbidden(
            "the admin page over the internet is locked on the box. Only root can unlock it there: sudo tapkvm-server admin tunnel page-on",
        ));
    }
    if b.on && !crate::tunnel::enabled(&app) {
        return Err(ApiErr::bad("turn on remote access through Cloudflare first (Settings → Network)"));
    }
    if b.on {
        app.db.set_setting(KEY_ADMIN_PAGE, "1")?;
    } else {
        turn_off(&app)?;
    }
    audit(&app, &s.username, &ip, action, "", "ok");
    Ok(Json(json!({ "remote": b.on })))
}
