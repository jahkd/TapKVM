//! Access Review export (DECISIONS.md D115).
//!
//! One file a reviewer can sign off: every account that can reach the device
//! and what it may do, as of now. Covers TapKVM users (role, groups,
//! effective permissions, authenticator, disabled), permission groups,
//! live admin-page sessions, app sign-ins with their expiry, Home Assistant
//! camera logins, and the Linux accounts with their sudo rights (from the
//! root helper; left out with a note when it can't be reached).
//!
//! `GET /api/access-review` (JSON) or `?format=csv` (one row per account or
//! sign-in). Needs `users.view` and `audit.view`, elevated, and each export is
//! itself an audit entry: who pulled the list of everyone's access, and when.

use super::*;

/// The review as JSON.
pub(crate) async fn build(app: &App) -> anyhow::Result<Value> {
    let groups = app.db.list_groups()?;
    let group_name = |id: i64| groups.iter().find(|g| g.id == id).map(|g| g.name.clone()).unwrap_or_else(|| format!("#{id}"));
    let mut users = vec![];
    for u in app.db.list_users()? {
        let mut perms: Vec<&str> = app.db.user_perms(u.id)?.iter().map(|p| p.key()).collect();
        perms.sort_unstable();
        let direct: Vec<&str> = app.db.user_direct_perms(u.id)?.iter().map(|p| p.key()).collect();
        users.push(json!({
            "id": u.id, "username": u.username, "role": u.role, "disabled": u.disabled,
            "totp": u.totp_enabled, "created": u.created, "note": u.note,
            "groups": app.db.user_group_ids(u.id)?.into_iter().map(group_name).collect::<Vec<_>>(),
            "direct_permissions": direct,
            "permissions": perms,
        }));
    }
    let linux = match app.netd.request(&crate::netctl::NetdRequest::LinuxUsers).await {
        Ok(r) if r.ok => r.data["users"].clone(),
        Ok(r) => json!({ "unavailable": r.error.unwrap_or_default() }),
        Err(e) => json!({ "unavailable": e.to_string() }),
    };
    let times = crate::sessions_cfg::SessionTimes::load(app);
    Ok(json!({
        "generated": crate::db::unix_now(),
        "server": app.server_name(),
        "version": env!("CARGO_PKG_VERSION"),
        "session_limits": times,
        "users": users,
        "groups": groups,
        "web_sessions": app.sessions.list_web(None),
        "app_sign_ins": app.db.list_device_sessions()?,
        "home_assistant_logins": app.db.ha_logins()?,
        "linux_accounts": linux,
    }))
}

/// `s` with a leading `'` when a spreadsheet would read it as a formula
/// (it starts with = + - @, a tab or CR): CSV injection (P-C20).
pub(crate) fn formula_safe(s: &str) -> String {
    if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{s}") } else { s.to_string() }
}

/// One CSV field (RFC 4180), with a leading `=+-@` neutralised so a
/// spreadsheet doesn't run it as a formula (CSV injection).
fn field(s: &str) -> String {
    let s = formula_safe(s);
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
}

/// The review flattened: `kind,name,status,role,groups,permissions,totp,sudo,created,expires,last_seen,detail`.
pub(crate) fn to_csv(v: &Value) -> String {
    let s = |x: &Value| match x {
        Value::Null => String::new(),
        Value::String(t) => t.clone(),
        Value::Array(a) => a.iter().map(|e| e.as_str().map(str::to_string).unwrap_or_else(|| e.to_string())).collect::<Vec<_>>().join(" "),
        o => o.to_string(),
    };
    let mut out = String::from("kind,name,status,role,groups,permissions,totp,sudo,created,expires,last_seen,detail\r\n");
    let mut row = |cols: [String; 12]| {
        out += &cols.iter().map(|c| field(c)).collect::<Vec<_>>().join(",");
        out += "\r\n";
    };
    let e = String::new;
    for u in v["users"].as_array().into_iter().flatten() {
        row([
            "user".into(),
            s(&u["username"]),
            if u["disabled"] == true { "disabled".into() } else { "enabled".into() },
            s(&u["role"]),
            s(&u["groups"]),
            s(&u["permissions"]),
            s(&u["totp"]),
            e(),
            s(&u["created"]),
            e(),
            e(),
            s(&u["note"]),
        ]);
    }
    for g in v["groups"].as_array().into_iter().flatten() {
        let members = format!("{} members", s(&g["members"]));
        row([
            "group".into(),
            s(&g["name"]),
            if g["builtin"] == true { "built-in".into() } else { "custom".into() },
            e(),
            e(),
            s(&g["perms"]),
            e(),
            e(),
            e(),
            e(),
            e(),
            members,
        ]);
    }
    for w in v["web_sessions"].as_array().into_iter().flatten() {
        let detail = format!("{} {}", s(&w["ip"]), s(&w["agent"]));
        row([
            "web_session".into(),
            s(&w["username"]),
            if w["elevated"] == true { "elevated".into() } else { "active".into() },
            e(),
            e(),
            e(),
            e(),
            e(),
            s(&w["created"]),
            e(),
            e(),
            detail,
        ]);
    }
    for a in v["app_sign_ins"].as_array().into_iter().flatten() {
        let detail = format!("{} ({}) {}", s(&a["device"]), s(&a["platform"]), s(&a["last_ip"]));
        row([
            "app_sign_in".into(),
            s(&a["username"]),
            "active".into(),
            e(),
            e(),
            "stream.view".into(),
            e(),
            e(),
            s(&a["created"]),
            s(&a["expires"]),
            s(&a["last_seen"]),
            detail,
        ]);
    }
    for h in v["home_assistant_logins"].as_array().into_iter().flatten() {
        let detail = format!("{} {}", s(&h["label"]), s(&h["last_ip"]));
        row([
            "camera_login".into(),
            s(&h["username"]),
            "active".into(),
            e(),
            e(),
            "rtsp".into(),
            e(),
            e(),
            s(&h["created"]),
            e(),
            s(&h["last_used"]),
            detail,
        ]);
    }
    for l in v["linux_accounts"].as_array().into_iter().flatten() {
        let sudo = if l["nopasswd"] == true {
            "nopasswd"
        } else if l["sudo"] == true {
            "yes"
        } else {
            "no"
        };
        let detail = format!("uid {} {} {} ssh keys", s(&l["uid"]), s(&l["shell"]), s(&l["keys"]));
        row(["linux_account".into(), s(&l["name"]), e(), e(), e(), e(), e(), sudo.into(), e(), e(), e(), detail]);
    }
    if let Some(why) = v["linux_accounts"]["unavailable"].as_str() {
        row(["linux_account".into(), e(), "unknown".into(), e(), e(), e(), e(), e(), e(), e(), e(), format!("not listed: {why}")]);
    }
    out
}

#[derive(Deserialize)]
pub(crate) struct Fmt {
    #[serde(default)]
    format: String,
}

pub(crate) async fn access_review(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    axum::extract::Query(q): axum::extract::Query<Fmt>,
) -> Result<Response, ApiErr> {
    let a = need_elev(&app, &h, &m, Perm::AuditView)?;
    if !a.perms.contains(&Perm::UsersView) {
        return Err(ApiErr::forbidden("the access review needs the users.view permission too"));
    }
    let v = build(&app).await?;
    let csv = q.format == "csv";
    let users = v["users"].as_array().map_or(0, Vec::len);
    audit(&app, &a.username, &ip_of(&addr), "access.review", &format!("{} ({users} users)", if csv { "CSV" } else { "JSON" }), "ok");
    let date = crate::events::fmt_ts(crate::events::now_ms()).chars().take(10).collect::<String>();
    let (body, ctype, ext) =
        if csv { (to_csv(&v), "text/csv; charset=utf-8", "csv") } else { (serde_json::to_string_pretty(&v)?, "application/json", "json") };
    Ok((
        [
            (header::CONTENT_TYPE, ctype.to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"tapkvm-access-review-{date}.{ext}\"")),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        body,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_fields_are_quoted_and_formulas_neutralised() {
        assert_eq!(field("plain"), "plain");
        assert_eq!(field("a,b"), "\"a,b\"");
        assert_eq!(field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(field("=HYPERLINK(\"x\")"), "\"'=HYPERLINK(\"\"x\"\")\"");
        assert_eq!(field("-2+3"), "'-2+3");
        assert_eq!(field("@SUM(A1)"), "'@SUM(A1)");
    }

    #[test]
    fn every_account_kind_becomes_a_row() {
        let v = json!({
            "users": [{ "username": "alice", "disabled": false, "role": "admin", "groups": ["Administrators"], "permissions": ["audit.view", "users.manage"], "totp": true, "created": 1, "note": "=1+1" }],
            "groups": [{ "name": "Viewers", "builtin": true, "perms": ["stream.view"], "members": 2 }],
            "web_sessions": [{ "username": "alice", "elevated": true, "ip": "10.0.0.2", "agent": "Firefox", "created": 5 }],
            "app_sign_ins": [{ "username": "bob", "device": "TV", "platform": "linux", "last_ip": "10.0.0.3", "created": 6, "expires": 7, "last_seen": 8 }],
            "home_assistant_logins": [{ "username": "ha-cam", "label": "HA", "last_ip": "", "created": 9, "last_used": 0 }],
            "linux_accounts": [{ "name": "ops", "uid": 1000, "shell": "/bin/zsh", "keys": 1, "sudo": true, "nopasswd": true }],
        });
        let c = to_csv(&v);
        let lines: Vec<&str> = c.split("\r\n").filter(|l| !l.is_empty()).collect();
        assert_eq!(lines.len(), 7, "header + one row each: {c}");
        assert!(lines[1].starts_with("user,alice,enabled,admin,Administrators,audit.view users.manage,true,,1,,,'=1+1"), "{}", lines[1]);
        assert!(lines[3].starts_with("web_session,alice,elevated,"));
        assert!(lines[4].contains(",7,8,TV (linux) 10.0.0.3"), "app sign-in shows its expiry: {}", lines[4]);
        assert!(lines[6].starts_with("linux_account,ops,,,,,,nopasswd,"), "{}", lines[6]);
        let unavailable = to_csv(&json!({ "linux_accounts": { "unavailable": "helper down" } }));
        assert!(unavailable.contains("not listed: helper down"), "a missing section is said, not silently empty");
    }
}
