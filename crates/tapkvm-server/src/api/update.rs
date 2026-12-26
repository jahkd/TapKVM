//! Updates from signed packages (D89): status, upload-and-apply, going back.
//! The work happens in the root helper (`crate::update`); this side checks
//! permissions, hands over a database copy and writes the audit trail.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).

use super::*;
use std::sync::Arc;

pub(crate) async fn update_status(State(app): St, h: HeaderMap, m: Method) -> R {
    // Reading: anyone who may read settings (gap G11); installing needs system.manage.
    need(&app, &h, &m, Perm::SettingsView).or_else(|_| need(&app, &h, &m, Perm::SystemManage))?;
    let mut r = netd(&app, NetdRequest::UpdateStatus).await?;
    r.0["installs"] = install_history(&app).into();
    r.0["github"] = json!({
        "repo": github_repo(&app),
        "setting": repo_setting(&app),
        "built_in": crate::update_github::BUILT_IN_REPO,
        "auto": crate::auto_update::on(&app),
        "last": app.db.setting("update.github_last").ok().flatten().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).filter(|v| v.is_object())
            .map(|v| crate::update_github::as_of(v, env!("CARGO_PKG_VERSION"))),
    });
    Ok(r)
}

/// D133: the GitHub repository updates come from ("owner/name"; empty = off).
/// The repository updates come from: the admin's choice, `off`, or (unset)
/// the one this build names (D138). Empty = none.
pub(crate) fn github_repo(app: &App) -> String {
    effective_repo(&repo_setting(app), crate::update_github::BUILT_IN_REPO)
}

fn repo_setting(app: &App) -> String {
    app.db.setting("update.github_repo").ok().flatten().unwrap_or_default().trim().to_string()
}

pub(crate) fn effective_repo(setting: &str, built_in: &str) -> String {
    match setting.trim() {
        "off" => String::new(),
        "" => built_in.to_string(),
        s => s.to_string(),
    }
}

/// What the newest GitHub release offers (`GET /api/update/github`). Also
/// remembered for the Update card and the dashboard.
pub(crate) async fn update_github_check(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): ConnectInfo<SocketAddr>) -> R {
    let a = need(&app, &h, &m, Perm::SettingsView).or_else(|_| need(&app, &h, &m, Perm::SystemManage))?;
    github_check(&app, &a.username, &ip_of(&addr)).await.map(Json).map_err(|e| ApiErr(StatusCode::BAD_GATEWAY, e, None, None))
}

/// Ask the newest GitHub release. What it finds goes into the audit trail
/// (`update.check`, 1.0.15) when it differs from the last finding written
/// there, so a page that looks again doesn't repeat it.
pub(crate) async fn github_check(app: &App, by: &str, ip: &str) -> Result<serde_json::Value, String> {
    let repo = github_repo(app);
    if repo.is_empty() {
        return Err("no GitHub repository is set (System → Maintenance → Update TapKVM)".into());
    }
    let r = app.netd.request(&NetdRequest::UpdateGithubCheck { repo: repo.clone() }).await.map_err(|e| e.to_string());
    let r = r.and_then(|r| if r.ok { Ok(r.data) } else { Err(r.error.unwrap_or_else(|| "failed".into())) });
    let finding = match &r {
        Ok(v) => {
            let latest = v["latest"].as_str().or(v["release"].as_str()).unwrap_or("?");
            if v["newer"].as_bool().unwrap_or(false) {
                format!("TapKVM {latest} is out")
            } else {
                format!("up to date (newest release {latest})")
            }
        }
        Err(e) => format!("failed: {e}"),
    };
    let said = format!("{repo}: {finding}");
    if app.db.setting("update.check_reported").ok().flatten().as_deref() != Some(said.as_str()) {
        let _ = app.db.set_setting_quiet("update.check_reported", &said);
        audit(app, by, ip, "update.check", &repo, &finding);
    }
    let mut v = r?;
    v["checked"] = crate::db::unix_now().into();
    let _ = app.db.set_setting_quiet("update.github_last", &v.to_string());
    Ok(v)
}

#[derive(serde::Deserialize)]
pub(crate) struct GithubSettings {
    repo: String,
    auto: bool,
}

/// Where updates come from and whether they install by themselves
/// (`POST /api/update/github/settings`): `system.manage` + elevation, audited.
pub(crate) async fn update_github_settings(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Json(b): Json<GithubSettings>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let repo = crate::config_schema::validate("update.github_repo", b.repo.trim()).map_err(ApiErr::bad)?;
    let auto = if b.auto && !effective_repo(&repo, crate::update_github::BUILT_IN_REPO).is_empty() { "1" } else { "0" };
    app.db.set_setting("update.github_repo", &repo)?;
    app.db.set_setting("update.github_auto", auto)?;
    let _ = app.db.set_setting_quiet("update.github_last", "");
    audit(&app, &a.username, &ip_of(&addr), "update.github_settings", &format!("repo={repo}, auto={auto}"), "ok");
    Ok(Json(json!({ "ok": true })))
}

/// Download and install the newest GitHub release (`POST /api/update/github`):
/// `system.manage` + elevation, audited, like an upload.
pub(crate) async fn update_github_install(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, b: axum::body::Bytes) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let ip = ip_of(&addr);
    let ack = ack_of(&b);
    let (_, allow_pm) = update_risks(&app, ack.risk_ack.as_deref(), (&a.username, &ip))?;
    github_install(&app, &a.username, &ip, allow_pm, ack.reinstall)
        .await
        .map(Json)
        .map_err(|e| crate::risk::from_helper(&e).unwrap_or(ApiErr(StatusCode::BAD_GATEWAY, e, None, None)))
}

/// Download and install the newest release; `allow_package_managed`: the admin
/// accepted updating a package-managed install from here (the job never does).
pub(crate) async fn github_install(
    app: &Arc<App>,
    who: &str,
    ip: &str,
    allow_package_managed: bool,
    reinstall: bool,
) -> Result<serde_json::Value, String> {
    let repo = github_repo(app);
    if repo.is_empty() {
        return Err("no GitHub repository is set (System → Maintenance → Update TapKVM)".into());
    }
    flush_events(app);
    let snap = crate::app::runtime_dir().join(format!("update-{:016x}.db", rand::random::<u64>()));
    app.db.snapshot_to(&snap).map_err(|e| e.to_string())?;
    let r = app
        .netd
        .request(&NetdRequest::UpdateGithubInstall {
            repo: repo.clone(),
            db_snapshot: snap.to_string_lossy().into_owned(),
            allow_package_managed,
            reinstall,
        })
        .await;
    let _ = std::fs::remove_file(&snap);
    let r = match r {
        Ok(r) if r.ok => Ok(r.data),
        Ok(r) => Err(r.error.unwrap_or_else(|| "failed".into())),
        Err(e) => Err(e.to_string()),
    };
    let to = r.as_ref().ok().and_then(|j| j["release"].as_str().map(String::from)).unwrap_or_default();
    audit(
        app,
        who,
        ip,
        if reinstall { "update.github.reinstall" } else { "update.github" },
        &format!("{repo}: from {} to {to}", env!("CARGO_PKG_VERSION")),
        match &r {
            Ok(_) => "started",
            Err(e) => e,
        },
    );
    let _ = app.db.flush();
    // The job can end before it restarts this server.
    if r.is_ok() {
        report_finished(app);
    }
    r
}

/// D134: versions whose update failed here, or that an admin went back from; the automatic GitHub install
/// never tries them again (an admin still can, by hand). `to` is the
/// release folder name, which starts with the version.
pub(crate) fn note_failed_release(app: &App, to: &str) {
    let v = to.split('-').next().unwrap_or("").trim();
    if v.is_empty() {
        return;
    }
    let mut list = failed_releases(app);
    if !list.iter().any(|x| x == v) {
        list.push(v.to_string());
        let keep = list.len().saturating_sub(10);
        list.drain(..keep);
        let _ = app.db.set_setting("update.github_failed", &list.join(","));
    }
}

pub(crate) fn failed_releases(app: &App) -> Vec<String> {
    app.db
        .setting("update.github_failed")
        .ok()
        .flatten()
        .unwrap_or_default()
        .split(',')
        .filter(|x| !x.is_empty())
        .map(String::from)
        .collect()
}

/// Version changes this device has seen, newest first (D133).
pub(crate) fn install_history(app: &App) -> Vec<serde_json::Value> {
    app.db.setting("version.history").ok().flatten().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// At start: note a version change, whatever installed it (D133). An update
/// from the admin page has its own record; one from the installer over SSH, a
/// `.deb` or an `.rpm` had none, and the Update card said "none yet". Now each
/// change is audited (`version.installed`) and kept (last 10) for the card.
pub(crate) fn note_version(app: &App) {
    note_version_as(app, env!("CARGO_PKG_VERSION"), crate::update::read_state().as_ref());
}

pub(crate) fn note_version_as(app: &App, now_v: &str, job: Option<&crate::update::State>) {
    let last = app.db.setting("version.running").ok().flatten();
    if last.as_deref() == Some(now_v) {
        return;
    }
    let t = crate::db::unix_now();
    let by_package = job.is_some_and(|s| s.to.contains(now_v) && t.saturating_sub(s.started as i64) < 3600);
    let how = if by_package {
        "update package"
    } else if last.is_none() {
        "installed"
    } else {
        "installer (SSH, .deb or .rpm)"
    };
    let from = last.unwrap_or_default();
    audit(app, "system", "", "version.installed", &format!("{} -> {now_v} ({how})", if from.is_empty() { "none" } else { &from }), "ok");
    let mut h = install_history(app);
    h.insert(0, serde_json::json!({ "version": now_v, "from": from, "at": t, "how": how }));
    h.truncate(10);
    let _ = app.db.set_setting("version.history", &serde_json::Value::from(h).to_string());
    let _ = app.db.set_setting("version.running", now_v);
    let _ = app.db.flush();
}

/// `?risk_ack=<code>` on an upload or a GitHub install (the body is the package).
#[derive(serde::Deserialize, Default)]
pub(crate) struct UpdateAck {
    risk_ack: Option<String>,
    /// Install the release that runs again (D163).
    #[serde(default)]
    reinstall: bool,
}

/// The optional body of a GitHub install: an accepted risk, if any. A body that
/// is not this JSON, or longer than a small body may be, accepts nothing.
fn ack_of(b: &[u8]) -> UpdateAck {
    crate::bounded_json::parse(b, crate::bounded_json::SMALL_BODY, "body").unwrap_or_default()
}

/// D142: the risks an update may ask about. An acknowledgement in this request
/// is recorded now; a saved one for a package-managed install counts too.
fn update_risks(app: &App, ack: Option<&str>, who: (&str, &str)) -> Result<(bool, bool), ApiErr> {
    use crate::risk::{UPDATE_DOWNGRADE, UPDATE_PACKAGED};
    for code in [UPDATE_DOWNGRADE, UPDATE_PACKAGED] {
        if crate::risk::acked(ack, code) {
            crate::risk::check(app, code, None, ack, "", who)?;
        }
    }
    let acked = |code| crate::risk::acked(ack, code);
    Ok((acked(UPDATE_DOWNGRADE), crate::risk::accepted(app, UPDATE_PACKAGED, None) || acked(UPDATE_PACKAGED)))
}

/// A helper refusal that names a risk is the question (409); the rest unchanged.
fn risk_or<T>(r: Result<T, ApiErr>) -> Result<T, ApiErr> {
    r.map_err(|e| crate::risk::from_helper(e.message()).unwrap_or(e))
}

pub(crate) async fn update_apply(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, q: Query<UpdateAck>, body: Body) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let ip = ip_of(&addr);
    let (allow_downgrade, allow_package_managed) = update_risks(&app, q.risk_ack.as_deref(), (&a.username, &ip))?;
    let size = content_length(&h)?;
    flush_events(&app);
    // A copy of the database as it is now, kept with the release we leave so a
    // failed update can put it back.
    let snap = crate::app::runtime_dir().join(format!("update-{:016x}.db", rand::random::<u64>()));
    app.db.snapshot_to(&snap)?;
    let req = NetdRequest::UpdateApply { size, db_snapshot: snap.to_string_lossy().into_owned(), allow_downgrade, allow_package_managed };
    let r = risk_or(netd_upload(&app, req, body).await);
    let _ = std::fs::remove_file(&snap);
    let to = r.as_ref().ok().and_then(|j| j.0["release"].as_str().map(String::from)).unwrap_or_default();
    audit(
        &app,
        &a.username,
        &ip,
        "update.apply",
        &format!("from {} to {to}", env!("CARGO_PKG_VERSION")),
        match &r {
            Ok(_) => "started",
            Err(e) => &e.1,
        },
    );
    let _ = app.db.flush();
    // The job can end before it restarts this server.
    if r.is_ok() {
        report_finished(&app);
    }
    r
}

pub(crate) async fn update_rollback(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let r = netd(&app, NetdRequest::UpdateRollback).await;
    let to = r.as_ref().ok().and_then(|j| j.0["to"].as_str().map(String::from)).unwrap_or_default();
    audit(&app, &a.username, &ip_of(&addr), "update.rollback", &to, if r.is_ok() { "started" } else { "failed" });
    let _ = app.db.flush();
    // The job can end before it restarts this server.
    if r.is_ok() {
        report_finished(&app);
    }
    r
}

/// Record how an update or a going-back ended (audit trail, and a warning if it
/// failed, or if TapKVM went back), once. The job finishes *after* the new server
/// has started (it waits for it to answer), so a check at start alone never sees
/// the end: keep looking every 15 s until the job has a result. The state file is
/// world-readable; the server only reads it.
pub(crate) fn report_finished(app: &Arc<App>) {
    let app = app.clone();
    tokio::spawn(async move {
        while !report_step(&app).await {
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        }
    });
}

/// One look for [`report_finished`]: true when there is nothing (more) to wait for.
pub(crate) async fn report_step(app: &App) -> bool {
    let Some(mut s) = crate::update::read_state() else { return true };
    if s.unfinished() {
        // The root helper knows whether the job is dead, and then writes the result.
        let helper = app.netd.enabled() && app.netd.request(&NetdRequest::UpdateStatus).await.is_ok_and(|r| r.ok);
        s = crate::update::read_state().unwrap_or(s);
        if s.unfinished() {
            if helper || s.running() {
                return false;
            }
            s.status = crate::update::INTERRUPTED.into();
            s.message = "the update did not end, and the system helper does not answer".into();
        }
    }
    report(app, &s);
    true
}

fn report(app: &App, s: &crate::update::State) {
    // Two looks at the same moment: one report.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let key = format!("{}:{}", s.started, s.status);
    if app.db.setting("update.reported").ok().flatten().as_deref() == Some(key.as_str()) {
        return;
    }
    audit(
        app,
        "system",
        "",
        if s.status == "rolled-back" { "update.rolled_back" } else { "update.finished" },
        &format!("{} -> {}", s.from, s.to),
        &s.status,
    );
    match s.status.as_str() {
        "done" => tracing::info!("update finished: {} ({} -> {})", s.message, s.from, s.to),
        "rolled-back" => {
            // Somebody left this version: it does not come back by itself at night.
            note_failed_release(app, &s.from);
            // An alert at each level (`alerts::IMPORTANT_WARNINGS`).
            tracing::warn!("TapKVM went back to the previous version: {} ({} -> {})", s.message, s.from, s.to);
        }
        _ => {
            note_failed_release(app, &s.to);
            tracing::error!("update did not complete: {} ({} -> {}). See System → Maintenance → Update TapKVM", s.message, s.from, s.to);
        }
    }
    let _ = app.db.set_setting("update.reported", &key);
    let _ = app.db.flush();
}

#[cfg(test)]
mod ack_tests {
    #[test]
    fn the_body_accepts_a_risk_only_when_small_and_well_formed() {
        assert_eq!(super::ack_of(br#"{"risk_ack":"update.packages"}"#).risk_ack.as_deref(), Some("update.packages"));
        assert_eq!(super::ack_of(b"").risk_ack, None, "no body");
        assert_eq!(super::ack_of(b"not json").risk_ack, None);
        let big = format!(r#"{{"risk_ack":"update.packages","pad":"{}"}}"#, "x".repeat(crate::bounded_json::SMALL_BODY));
        assert_eq!(super::ack_of(big.as_bytes()).risk_ack, None, "an oversized body accepts nothing");
    }
}
