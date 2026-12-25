//! System → Jobs → All other system updates (D197): schedule, run now, log,
//! and the restart after it. The rules are in `os_updates/`.

use super::*;
use crate::os_updates::{self as job, Env, Schedule, restart};

/// Settings, the last run with its packages, the next window, the restart.
pub(crate) async fn updates_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    Ok(Json(job::details(&app).await))
}

/// Only the given fields change. Also what `admin updates schedule` sends.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, Deserialize)]
#[serde(default)]
pub struct UpdatesSet {
    pub every: Option<String>,
    pub day: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub restart: Option<String>,
}

pub(crate) async fn updates_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<UpdatesSet>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let what = set_schedule(&app, b).await?;
    audit(&app, &a.username, &ip_of(&addr), "job.schedule", &what, "ok");
    Ok(Json(job::details(&app).await))
}

/// Store the settings, for the page and the command line. Returns the words for the audit trail.
pub(crate) async fn set_schedule(app: &App, b: UpdatesSet) -> Result<String, ApiErr> {
    let on = b.every.as_deref().is_some_and(|e| e != "off");
    // All fields are checked before the first one is stored.
    let mut set = vec![];
    for (key, value) in
        [(job::KEY_EVERY, b.every), (job::KEY_DAY, b.day), (job::KEY_FROM, b.from), (job::KEY_TO, b.to), (job::KEY_RESTART, b.restart)]
    {
        if let Some(v) = value {
            set.push((key, crate::config_schema::validate(key, &v).map_err(ApiErr::bad)?));
        }
    }
    if set.is_empty() {
        return Err(ApiErr::bad("nothing to change"));
    }
    let mut times = Schedule::load(app).times;
    for (key, v) in &set {
        match *key {
            job::KEY_FROM => times.from = job::window::parse_time(v).unwrap_or(times.from),
            job::KEY_TO => times.to = job::window::parse_time(v).unwrap_or(times.to),
            _ => {}
        }
    }
    if times.minutes() < job::SHORTEST_MINUTES {
        return Err(ApiErr::bad(format!("the time from start to end must be at least {} minutes", job::SHORTEST_MINUTES)));
    }
    if on
        && app.netd.enabled()
        && let Some(why) = job::status(app).await.ok().and_then(|s| s.unsupported)
    {
        return Err(ApiErr::bad(why));
    }
    for (key, v) in &set {
        app.db.set_setting(key, v)?;
    }
    job::settle(app, &Env::live(app));
    let s = Schedule::load(app);
    let on = if s.on { "monthly" } else { "off" };
    Ok(format!("{}: {on}, {}, restart {}", job::ID, s.text(), json!(s.restart).as_str().unwrap_or("")))
}

/// Run now: at any time, but with every safety check. A refusal is the answer.
pub(crate) async fn updates_run(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let ip = ip_of(&addr);
    audit(&app, &a.username, &ip, "job.run", job::ID, "ok");
    let id = job::start(&app, &Env::live(&app), &a.username, &ip, None).await.map_err(|e| ApiErr::bad(e.text()))?;
    let (app2, key) = (app.clone(), format!("job:{}", job::ID));
    let work = async move { job::wait(&app2, id).await };
    let (task, _) =
        crate::bell::task(&app, &a.username, Perm::SystemManage, &key, "Run now: All other system updates", "#system/jobs", work)?;
    Ok(Json(json!({ "started": true, "task": task, "id": id })))
}

#[derive(Deserialize)]
pub(crate) struct LogQ {
    /// A run (its start time). Missing: the last one.
    id: Option<i64>,
}

/// The log of a run. The root helper leaves out passwords.
pub(crate) async fn updates_log(State(app): St, h: HeaderMap, m: Method, Query(q): Query<LogQ>) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    netd(&app, NetdRequest::SystemUpdatesLog { id: q.id }).await
}

/// Restart now, for the updates that wait for it. Like Reboot device, and it
/// asks first when someone uses the device.
pub(crate) async fn updates_restart(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, b: axum::body::Bytes) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let (ip, ack) = (ip_of(&addr), power_body(&b).risk_ack);
    let req = restart_request(&app, &a.username, &ip, ack.as_deref())?;
    let r = saved_then(&app, &a.username, &ip, "system.reboot", "reboot", req, ack.as_deref()).await;
    restart_answer(&app, r)
}

/// The checks before the save, also for the command line.
pub(crate) fn restart_request(app: &App, actor: &str, ip: &str, ack: Option<&str>) -> Result<NetdRequest, ApiErr> {
    use crate::risk;
    if job::state(app).restart.is_none() {
        return Err(ApiErr::bad("no restart is waiting"));
    }
    // The questions after this one come only when it was answered.
    let asked_later = matches!(ack, Some(risk::REBOOT_UNSAVED | risk::REBOOT_UPDATES));
    if let Some(who) = restart::in_use(app).filter(|_| !asked_later) {
        risk::check(app, risk::REBOOT_IN_USE, None, ack, &format!("Now: {who}."), (actor, ip))?;
    }
    let req = reboot_request(app, actor, ip, ack)?;
    // Before the save, so that it is on the disk after the restart.
    restart::by_hand(app, &Env::live(app)).map_err(ApiErr::bad)?;
    Ok(req)
}

/// What came of it: without a restart, the page offers it again.
pub(crate) fn restart_answer(app: &App, r: R) -> R {
    if r.is_err() {
        restart::not_restarted(app);
    }
    r.map_err(reboot_question)
}

#[derive(Deserialize)]
pub(crate) struct Postpone {
    until: restart::Until,
}

/// Not now: an hour later, or in the next window. Who may take control of the
/// source may say so without elevation: it changes no setting.
pub(crate) async fn updates_postpone(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Postpone>) -> R {
    let a = match need(&app, &h, &m, Perm::KvmControl) {
        Ok(a) => a,
        Err(_) => need(&app, &h, &m, Perm::SystemManage)?,
    };
    if !restart::may_postpone(&app, a.user_id) {
        return Err(totp_enrol_required());
    }
    let after = restart::postpone(&app, &Env::live(&app), &a.username, &ip_of(&addr), b.until).map_err(ApiErr::bad)?;
    Ok(Json(json!({ "after": after })))
}
