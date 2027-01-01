//! Accounts, permission groups and paired apps (D49, D60).
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).

use super::*;

// -------------------------------------------------------------------- users

pub(crate) async fn list_users(State(app): St, h: HeaderMap, m: Method) -> R {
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
pub(crate) async fn perms_catalogue(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::UsersView)?;
    Ok(Json(json!({ "perms": crate::perm::catalogue(), "groups": app.db.list_groups()? })))
}

#[derive(Deserialize)]
pub(crate) struct GroupBody {
    name: String,
    #[serde(default)]
    description: String,
    perms: Vec<String>,
}

pub(crate) fn group_fields(b: &GroupBody) -> Result<(String, String, crate::perm::PermSet), ApiErr> {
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

pub(crate) async fn group_create(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<GroupBody>) -> R {
    let a = need_elev(&app, &h, &m, Perm::UsersManage)?;
    let (name, desc, p) = group_fields(&b)?;
    // The caller can write another name each time: one entry for all of them.
    within(&a, &p, "this group").map_err(|e| refused_as(&app, &a, &ip_of(&addr), "group.create", ("", &name), e))?;
    if app.db.list_groups()?.iter().any(|g| g.name.eq_ignore_ascii_case(&name)) {
        return Err(ApiErr::bad("a group with that name exists"));
    }
    let id = app.db.create_group(&name, &desc, &p)?;
    audit(&app, &a.username, &ip_of(&addr), "group.create", &format!("{name}: [{}]", crate::perm::to_list(&p)), "ok");
    Ok(Json(json!({ "id": id })))
}

pub(crate) async fn group_update(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Path(id): Path<i64>,
    Json(b): Json<GroupBody>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::UsersManage)?;
    if id < crate::perm::FIRST_CUSTOM_GROUP {
        return Err(ApiErr::bad("you cannot change built-in groups. Make your own group instead"));
    }
    if !app.db.group_exists(id)? {
        return Err(ApiErr::not_found());
    }
    let (name, desc, p) = group_fields(&b)?;
    let old = app.db.group_perms(id)?;
    let was = app.db.list_groups()?.into_iter().find(|g| g.id == id).map(|g| g.name).unwrap_or_default();
    let refuse = |e: ApiErr| refused(&app, &a, &ip_of(&addr), "group.update", &was, e);
    // Both what the group holds now and what it would hold (D60).
    within(&a, &old, "changing this group").map_err(refuse)?;
    within(&a, &p, "this group").map_err(refuse)?;
    // Never leave nobody able to manage users (the check and the change are one step, D175).
    if !app.db.update_group_keeping_a_manager(id, &name, &desc, &p)? {
        return Err(refuse(ApiErr::bad(NO_MANAGER_LEFT)));
    }
    // An open code gives the rights that its account has when it is used (D175).
    for u in app.db.list_users()? {
        if app.db.user_group_ids(u.id)?.contains(&id) {
            app.sessions.end_codes(u.id);
        }
    }
    audit(&app, &a.username, &ip_of(&addr), "group.update", &format!("{name}: [{}]", crate::perm::to_list(&p)), "ok");
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn group_delete(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>) -> R {
    let a = need_elev(&app, &h, &m, Perm::UsersManage)?;
    if id < crate::perm::FIRST_CUSTOM_GROUP {
        return Err(ApiErr::bad("you cannot delete built-in groups"));
    }
    let g = app.db.list_groups()?.into_iter().find(|g| g.id == id).ok_or_else(ApiErr::not_found)?;
    let refuse = |e: ApiErr| refused(&app, &a, &ip_of(&addr), "group.delete", &g.name, e);
    within(&a, &app.db.group_perms(id)?, "deleting this group").map_err(refuse)?;
    if g.members > 0 {
        return Err(refuse(ApiErr::bad(format!("{} users are in this group. Move them to another group first", g.members))));
    }
    app.db.delete_group(id)?;
    audit(&app, &a.username, &ip_of(&addr), "group.delete", &g.name, "ok");
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct NewUser {
    username: String,
    password: Option<String>,
    role: Option<String>,
    note: Option<String>,
    /// A weak password accepted as a risk (D142).
    #[serde(default)]
    risk_ack: Option<String>,
}

/// The refusal when a change would leave no enabled user who can manage users.
const NO_MANAGER_LEFT: &str = "that would leave nobody able to manage users. Give that permission to someone else first";

/// A refused change to the account or group `target` (more permissions than the caller has, or
/// a rule that prevents a lockout), in the trail once for each window, caller, action, target
/// and kind of refusal: a harmless mistake does not hide an attempt to get more rights.
pub(crate) fn refused(app: &App, a: &Session, ip: &str, action: &str, target: &str, e: ApiErr) -> ApiErr {
    refused_as(app, a, ip, action, (target, target), e)
}

/// The same for a target that does not exist yet. `(key, target)`: what counts as the same
/// target, and the name in the entry.
fn refused_as(app: &App, a: &Session, ip: &str, action: &str, (key, target): (&str, &str), e: ApiErr) -> ApiErr {
    if app.login_ip.refusal(&format!("{action}|{}|{}|{key}", a.user_id, e.0.as_u16())).is_some() {
        audit(app, &a.username, ip, action, target, &format!("refused: {}", e.message()));
    }
    e
}

/// The longest note on an account (D175).
pub(crate) const NOTE_MAX: usize = 200;

/// A note as stored: no control characters, at most [`NOTE_MAX`] characters.
fn note_of(n: &str) -> Result<String, ApiErr> {
    let n: String = n.chars().filter(|c| !c.is_control()).collect();
    if n.chars().count() > NOTE_MAX {
        return Err(ApiErr::bad(format!("note: at most {NOTE_MAX} characters")));
    }
    Ok(n)
}

pub(crate) async fn create_user_inner(app: &App, b: NewUser, who: (&str, &str)) -> Result<(i64, String, String), ApiErr> {
    if !auth::valid_username(&b.username) {
        return Err(ApiErr::bad("username: 2–32 characters, letters/digits/._-"));
    }
    let note = note_of(b.note.as_deref().unwrap_or(""))?;
    let role = b.role.unwrap_or_else(|| "viewer".into());
    if role != "admin" && role != "viewer" {
        return Err(ApiErr::bad("role must be admin or viewer"));
    }
    if app.db.user_by_name(&b.username)?.is_some() {
        return Err(ApiErr(StatusCode::CONFLICT, "username already exists".into(), None, None));
    }
    let pw = match b.password.filter(|p| !p.is_empty()) {
        Some(p) => {
            password_allowed(app, &p, &b.username, b.risk_ack.as_deref(), who)?;
            p
        }
        None => auth::generate_password_for(&b.username, auth::password_min(&app.db).max(14)),
    };
    let p2 = pw.clone();
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&p2)).await??;
    let id = app.db.create_user(&b.username, &hash, &role, &note)?;
    Ok((id, pw, role))
}

pub(crate) async fn create_user(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<NewUser>) -> R {
    let a = need_users(&app, &h, &m, b.role.as_deref() == Some("admin"))?;
    let username = b.username.clone();
    let ip = ip_of(&addr);
    if b.role.as_deref() == Some("admin") {
        within(&a, &crate::perm::builtin_perms(crate::perm::ADMINISTRATOR.id), "an administrator account")
            .map_err(|e| refused_as(&app, &a, &ip, "user.create", ("", &username), e))?;
    }
    let (id, pw, role) = create_user_inner(&app, b, (&a.username, &ip)).await?;
    audit(&app, &a.username, &ip, "user.create", &format!("{username} ({role})"), "ok");
    Ok(Json(json!({ "id": id, "username": username, "password": pw, "role": role })))
}

#[derive(Deserialize)]
pub(crate) struct UpdUser {
    password: Option<String>,
    reset_password: Option<bool>,
    disabled: Option<bool>,
    role: Option<String>,
    note: Option<String>,
    /// Replace the user's groups (D49).
    groups: Option<Vec<i64>>,
    /// Replace the user's extra permissions (D49).
    perms: Option<Vec<String>>,
    /// A weak password accepted as a risk (D142).
    risk_ack: Option<String>,
    /// With a new password: also sign out the account's apps (D175). Without it,
    /// only its admin-page sessions end.
    #[serde(default)]
    sign_out_apps: bool,
}

/// Sign out every app of `uid` (its device sign-ins) and end its live app streams.
/// Returns how many streams ended.
pub(crate) fn sign_out_apps(app: &App, uid: i64, username: &str) -> Result<usize, ApiErr> {
    app.db.delete_user_sessions(uid)?;
    Ok(app.hub.kick_where(|v| v.device_id.is_some() && v.user.eq_ignore_ascii_case(username)))
}

pub(crate) async fn update_user(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Path(id): Path<i64>,
    Json(b): Json<UpdUser>,
) -> R {
    // The permission first: without it, "not found" would tell which ids exist.
    need(&app, &h, &m, Perm::UsersManage)?;
    let u = app.db.user_by_id(id)?.ok_or_else(ApiErr::not_found)?;
    let pw_change = b.reset_password == Some(true) || b.password.as_deref().is_some_and(|p| !p.is_empty());
    // Role changes, password resets of admins and any change to another admin need elevation.
    let serious = b.role.is_some() || (u.role == "admin" && (pw_change || b.disabled.is_some()));
    let serious = serious || b.groups.is_some() || b.perms.is_some() || has_web_access(&app, id)?;
    let a = need_users(&app, &h, &m, serious)?;
    let ip = ip_of(&addr);
    let refuse = |action: &str, e: ApiErr| refused(&app, &a, &ip, action, &u.username, e);
    if let Err(e) = not_above(&app, &a, id) {
        let action = match (&b.role, b.disabled) {
            _ if b.groups.is_some() || b.perms.is_some() => "user.access",
            (Some(_), _) => "user.role",
            (None, Some(true)) => "user.disable",
            (None, Some(false)) => "user.enable",
            _ if pw_change => "user.password_reset",
            _ => "user.note",
        };
        return Err(refuse(action, e));
    }
    if b.role.as_deref() == Some("admin") {
        within(&a, &crate::perm::builtin_perms(crate::perm::ADMINISTRATOR.id), "making this an administrator")
            .map_err(|e| refuse("user.role", e))?;
    }
    let note = b.note.as_deref().map(note_of).transpose()?;
    // A new password is checked before anything changes (a refusal or the
    // weak-password question leaves the account as it was).
    if b.reset_password != Some(true)
        && let Some(p) = b.password.as_deref().filter(|p| !p.is_empty())
    {
        password_allowed(&app, p, &u.username, b.risk_ack.as_deref(), (&a.username, &ip))?;
    }
    let mut out = json!({"ok": true});
    // "admin" here means: can manage users (D49). Never leave nobody able to.
    // A disabled one does not count, so it is never the last.
    let last_admin = !u.disabled && app.db.is_user_manager(id)? && app.db.count_admins()? <= 1;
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
            let e = "this is the last user who can manage users. Give that permission to someone else first";
            return Err(refuse("user.access", ApiErr::bad(e)));
        }
        if id == a.user_id && !after.contains(&Perm::UsersManage) {
            return Err(refuse("user.access", ApiErr::bad("you cannot remove your own permission to manage users")));
        }
        // Also stops anyone giving themselves more than they have (D60).
        within(&a, &after, "this access").map_err(|e| refuse("user.access", e))?;
        if !app.db.set_user_access_keeping_a_manager(id, &groups, &direct)? {
            return Err(refuse("user.access", ApiErr::bad(NO_MANAGER_LEFT)));
        }
        app.sessions.end_codes(id);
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
            return Err(refuse("user.role", ApiErr::bad("cannot demote the last admin")));
        }
        if !app.db.set_role_keeping_a_manager(id, r)? {
            return Err(refuse("user.role", ApiErr::bad(NO_MANAGER_LEFT)));
        }
        app.sessions.end_codes(id);
        audit(&app, &a.username, &ip, "user.role", &format!("{} -> {r}", u.username), "ok");
    }
    if let Some(d) = b.disabled {
        if d && (last_admin || id == a.user_id) {
            return Err(refuse("user.disable", ApiErr::bad("cannot disable yourself or the last admin")));
        }
        if !app.db.set_disabled_keeping_a_manager(id, d)? {
            return Err(refuse(if d { "user.disable" } else { "user.enable" }, ApiErr::bad(NO_MANAGER_LEFT)));
        }
        if d {
            app.sessions.delete_user(id);
            app.hub.kick_where(|v| v.user.eq_ignore_ascii_case(&u.username));
        }
        audit(&app, &a.username, &ip, if d { "user.disable" } else { "user.enable" }, &u.username, "ok");
    }
    let new_pw = if b.reset_password == Some(true) {
        Some(auth::generate_password_for(&u.username, auth::password_min(&app.db).max(14)))
    } else {
        b.password.filter(|p| !p.is_empty())
    };
    if let Some(p) = new_pw {
        let p2 = p.clone();
        let hash = tokio::task::spawn_blocking(move || auth::hash_password(&p2)).await??;
        app.db.set_password(id, &hash)?;
        if b.reset_password == Some(true) {
            out["password"] = p.into();
        }
        // Their admin-page sessions end (D60); your own current one stays.
        let ended = app.sessions.revoke_other_web(id, if id == a.user_id { tok_of(&app, &h, &m) } else { String::new() }.as_str());
        // After the sessions, so that none of them makes a new code.
        app.sessions.end_codes(id);
        out["ended_sessions"] = ended.into();
        // D175: on request, its apps too (a leaked password may have signed one in).
        let apps = if b.sign_out_apps {
            let n = sign_out_apps(&app, id, &u.username)?;
            out["apps_signed_out"] = true.into();
            format!(", signed out its apps ({n} live)")
        } else {
            String::new()
        };
        audit(&app, &a.username, &ip, "user.password_reset", &format!("{} (ended {ended} admin-page sessions{apps})", u.username), "ok");
    }
    if let Some(n) = note.filter(|n| *n != u.note) {
        app.db.set_note(id, &n)?;
        audit(&app, &a.username, &ip, "user.note", &format!("{}: {n}", u.username), "ok");
    }
    Ok(Json(out))
}

pub(crate) async fn delete_user(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>) -> R {
    need(&app, &h, &m, Perm::UsersManage)?;
    let u = app.db.user_by_id(id)?.ok_or_else(ApiErr::not_found)?;
    let a = need_users(&app, &h, &m, has_web_access(&app, id)?)?;
    let refuse = |e: ApiErr| refused(&app, &a, &ip_of(&addr), "user.delete", &u.username, e);
    not_above(&app, &a, id).map_err(refuse)?;
    if id == a.user_id {
        return Err(refuse(ApiErr::bad("you cannot delete yourself")));
    }
    if !app.db.delete_user_keeping_a_manager(id)? {
        return Err(refuse(ApiErr::bad(NO_MANAGER_LEFT)));
    }
    app.sessions.delete_user(id);
    app.hub.kick_where(|v| v.user.eq_ignore_ascii_case(&u.username));
    audit(&app, &a.username, &ip_of(&addr), "user.delete", &u.username, "ok");
    Ok(Json(json!({"ok": true})))
}

/// Host (and port) the admin used to reach us; put into pairing links/QR codes.
pub(crate) fn host_for_links(h: &HeaderMap) -> String {
    h.get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| crate::localname::fqdn(&crate::config::hostname()))
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(*c))
        .collect()
}

pub(crate) fn pairing_payload(app: &App, h: &HeaderMap, uid: i64) -> Value {
    let code = app.sessions.create_pairing(uid, std::time::Duration::from_secs(600));
    let uri = crate::tunnel::pairing_link(app, &host_for_links(h), &code);
    json!({ "code": code, "expires": unix_now() + 600, "uri": uri, "qr_svg": qr_svg(&uri) })
}

pub(crate) async fn new_pairing(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>) -> R {
    let a = need(&app, &h, &m, Perm::DevicesManage)?;
    let u = app.db.user_by_id(id)?.ok_or_else(ApiErr::not_found)?;
    // A pairing code signs an app in as that user (security review A4). For
    // someone else who can use the admin page, that's impersonation: only with
    // users.manage (elevated).
    if id != a.user_id && crate::perm::web_access(&app.db.user_perms(id)?) {
        need_elev(&app, &h, &m, Perm::UsersManage)?;
    }
    // A pairing code signs in as that user: never for someone with more permissions (D60).
    not_above(&app, &a, id).map_err(|e| refused(&app, &a, &ip_of(&addr), "pairing.create", &u.username, e))?;
    audit(&app, &a.username, &ip_of(&addr), "pairing.create", &u.username, "ok");
    Ok(Json(pairing_payload(&app, &h, id)))
}

#[derive(Deserialize)]
pub(crate) struct NewClient {
    name: String,
    note: Option<String>,
    #[serde(default = "yes")]
    pairing: bool,
}
pub(crate) fn yes() -> bool {
    true
}

/// The user name an "Add client" name becomes (item 16 F7; pure.js
/// `clientUsername` shows it while typing): trimmed, other characters as
/// "-", at most 32; fewer than 2 left is refused naming the field.
pub(crate) fn client_username(name: &str) -> Result<String, String> {
    let u: String = name.trim().chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).take(32).collect();
    if u.chars().count() < 2 {
        return Err("name: at least 2 letters or digits (it becomes the client's user name)".into());
    }
    Ok(u)
}

/// "Add client": a viewer account named after the client + generated password + optional pairing code.
pub(crate) async fn create_client(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<NewClient>) -> R {
    let a = need(&app, &h, &m, Perm::UsersManage)?;
    let username = client_username(&b.name).map_err(ApiErr::bad)?;
    let (id, pw, _) = create_user_inner(
        &app,
        NewUser { username: username.clone(), password: None, role: Some("viewer".into()), note: b.note, risk_ack: None },
        (&a.username, &ip_of(&addr)),
    )
    .await?;
    let mut out = json!({ "id": id, "username": username, "password": pw });
    if b.pairing {
        out["pairing"] = pairing_payload(&app, &h, id);
    }
    audit(&app, &a.username, &ip_of(&addr), "client.create", &username, "ok");
    Ok(Json(out))
}

// ------------------------------------------------------------------ devices

pub(crate) async fn list_devices(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::UsersView)?;
    Ok(Json(json!(app.db.list_devices()?)))
}

/// The stream of a device in its last connections (D263): as [`super::viewer_details`], with a
/// confirmation and an audit entry, because it is about the device of a person.
pub(crate) async fn device_reports(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>) -> R {
    let a = need_elev(&app, &h, &m, Perm::UsersView)?;
    let d = app.db.device(id)?.ok_or_else(ApiErr::not_found)?;
    crate::keep_reports(&app, true);
    let list = app.db.device_reports(id)?;
    audit(&app, &a.username, &ip_of(&addr), "device.reports", &format!("{} of {}", d.name, d.username), "ok");
    Ok(Json(json!({
        "user": d.username, "device_name": d.name, "connections": list,
        "keep_connections": crate::db::KEEP_SESSIONS, "keep_days": crate::db::KEEP_DAYS,
    })))
}

pub(crate) async fn revoke_device(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>) -> R {
    let a = need(&app, &h, &m, Perm::DevicesManage)?;
    let d = app.db.device(id)?.ok_or_else(ApiErr::not_found)?;
    device_owner_not_above(&app, &a, &d)
        .map_err(|e| refused(&app, &a, &ip_of(&addr), "device.revoke", &format!("{} of {}", d.name, d.username), e))?;
    app.db.revoke_device(id)?;
    let n = app.hub.kick_where(|v| v.device_id == Some(id));
    audit(&app, &a.username, &ip_of(&addr), "device.revoke", &format!("{} of {} ({n} live)", d.name, d.username), "ok");
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub(crate) struct Rename {
    name: String,
}

/// Devices of an account with more permissions than the caller are off limits (D60).
fn device_owner_not_above(app: &App, a: &Session, d: &crate::db::Device) -> Result<(), ApiErr> {
    match app.db.user_by_name(&d.username)? {
        Some(u) => not_above(app, a, u.id),
        None => Ok(()),
    }
}

pub(crate) async fn rename_device(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Path(id): Path<i64>,
    Json(b): Json<Rename>,
) -> R {
    let a = need(&app, &h, &m, Perm::DevicesManage)?;
    let name: String = b.name.trim().chars().filter(|c| !c.is_control()).take(64).collect();
    if name.is_empty() {
        return Err(ApiErr::bad("name required"));
    }
    let d = app.db.device(id)?.ok_or_else(ApiErr::not_found)?;
    device_owner_not_above(&app, &a, &d)
        .map_err(|e| refused(&app, &a, &ip_of(&addr), "device.rename", &format!("{} of {}", d.name, d.username), e))?;
    app.db.rename_device(id, &name)?;
    // Every change is audited (SOC 2; this one wasn't before, D60).
    audit(&app, &a.username, &ip_of(&addr), "device.rename", &format!("{} of {} → {name}", d.name, d.username), "ok");
    Ok(Json(json!({"ok": true})))
}

pub(crate) async fn delete_device(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>) -> R {
    let a = need(&app, &h, &m, Perm::DevicesManage)?;
    let d = app.db.device(id)?.ok_or_else(ApiErr::not_found)?;
    device_owner_not_above(&app, &a, &d)
        .map_err(|e| refused(&app, &a, &ip_of(&addr), "device.delete", &format!("{} of {}", d.name, d.username), e))?;
    app.hub.kick_where(|v| v.device_id == Some(id));
    app.db.delete_device(id)?;
    audit(&app, &a.username, &ip_of(&addr), "device.delete", &format!("{} of {}", d.name, d.username), "ok");
    Ok(Json(json!({"ok": true})))
}
