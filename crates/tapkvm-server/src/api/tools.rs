//! fail2ban, needrestart, apt-listbugs and libpam-tmpdir (D119).
//!
//! Installing a tool is the matching Security checks Fix (`/api/compliance/fix`
//! with its hardening id), so the daily "Keep hardening applied" job keeps it.
//! Removing it here also forgets that id, or the job would reinstall it.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).

use super::*;

/// Every tool: supported here, installed, mode; plus needrestart's last check.
pub(crate) async fn tools_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::DashboardView)?;
    let mut v = netd(&app, NetdRequest::ToolsStatus).await?.0;
    v["applied"] = json!(crate::jobs::hardening_applied(&app));
    Ok(Json(v))
}

#[derive(Deserialize)]
pub(crate) struct ToolReq {
    tool: String,
}

pub(crate) async fn tool_remove(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<ToolReq>) -> R {
    let Some(hid) = crate::netd_tools::hardening_id(&b.tool) else {
        return Err(ApiErr::bad("unknown tool"));
    };
    // Security tools vs system maintenance.
    let a = match b.tool.as_str() {
        "fail2ban" | "libpam-tmpdir" => need_elev(&app, &h, &m, Perm::SecurityManage)?,
        _ => need_elev(&app, &h, &m, Perm::SystemManage)?,
    };
    let r = netd_audited(&app, &a.username, &ip_of(&addr), "tools.remove", &b.tool, NetdRequest::ToolRemove { tool: b.tool.clone() }).await;
    if r.is_ok() {
        // Forget the hardening item, or the daily job would put the tool back.
        let mut l = crate::jobs::hardening_applied(&app);
        l.retain(|x| x != hid);
        let _ = app.db.set_setting("hardening.applied", &serde_json::to_string(&l).unwrap_or_default());
    }
    r
}

pub(crate) async fn fail2ban_get(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    need(&app, &h, &m, Perm::ComplianceView)?;
    let mut v = netd(&app, NetdRequest::Fail2banStatus).await?.0;
    // For "Add my address" (never ban the admin's own computer).
    v["your_ip"] = json!(ip_of(&addr));
    Ok(Json(v))
}

#[derive(Deserialize)]
pub(crate) struct UnbanReq {
    jail: String,
    ip: String,
}

pub(crate) async fn fail2ban_unban(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<UnbanReq>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let target = format!("{} in {}", b.ip, b.jail);
    netd_audited(&app, &a.username, &ip_of(&addr), "fail2ban.unban", &target, NetdRequest::Fail2banUnban { jail: b.jail, ip: b.ip }).await
}

pub(crate) async fn fail2ban_settings(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Json(b): Json<crate::netd_tools::F2b>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    // Checked here too, so a bad value is a clear 400 before the helper is asked.
    b.validate().map_err(|e| ApiErr::bad(e.to_string()))?;
    let target = format!("{} tries in {} min → {} min ban; {} never banned", b.maxretry, b.findtime_min, b.bantime_min, b.ignoreip.len());
    netd_audited(&app, &a.username, &ip_of(&addr), "fail2ban.settings", &target, NetdRequest::Fail2banSettings { limits: b }).await
}

/// A fresh needrestart check (can take a minute or two on a small board).
pub(crate) async fn needrestart_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::DashboardView)?;
    netd(&app, NetdRequest::NeedrestartStatus).await
}

#[derive(Deserialize)]
pub(crate) struct RestartReq {
    service: String,
}

pub(crate) async fn needrestart_restart(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<RestartReq>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let svc = b.service.clone();
    netd_audited(&app, &a.username, &ip_of(&addr), "needrestart.restart", &svc, NetdRequest::NeedrestartRestart { service: b.service })
        .await
}

#[derive(Deserialize)]
pub(crate) struct ModeReq {
    mode: String,
}

pub(crate) async fn needrestart_mode(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<ModeReq>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let mode = b.mode.clone();
    netd_audited(&app, &a.username, &ip_of(&addr), "needrestart.mode", &mode, NetdRequest::NeedrestartMode { mode: b.mode }).await
}

pub(crate) async fn listbugs_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    netd(&app, NetdRequest::ListbugsResult).await
}

/// Start a check of pending updates against Debian's bug tracker (reads only;
/// asks the internet, so it is audited).
pub(crate) async fn listbugs_check(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    netd_audited(&app, &a.username, &ip_of(&addr), "listbugs.check", "pending updates", NetdRequest::ListbugsCheck).await
}
