//! System → Jobs and System → Automations (D100), and the Lynis page (D101).

use super::*;

/// Every job: schedule, last run, next run, history.
pub(crate) async fn jobs_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let mut list: Vec<Value> = crate::jobs::JOBS.iter().map(|j| crate::jobs::view(&app, j)).collect();
    if app.netd.enabled()
        && let Some(row) = list.iter_mut().find(|j| j["id"] == crate::os_updates::SECURITY_ID)
    {
        *row = crate::os_updates::security_row(&app, row.take()).await;
    }
    Ok(Json(json!({ "jobs": list, "clock_trusted": app.clock.trusted(crate::db::unix_now()) })))
}

#[derive(Deserialize)]
pub(crate) struct JobSet {
    every: String,
}

/// Change an owned job's schedule (audited).
pub(crate) async fn job_set(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Path(id): Path<String>,
    Json(b): Json<JobSet>,
) -> R {
    let j = crate::jobs::find(&id).ok_or_else(ApiErr::not_found)?;
    // Turning off a security job (Lynis, hardening, health, updates) is a
    // security change: security.manage and elevation, like on the command line.
    // The page reads the same answer from the list (`set_perm`, P-B2).
    // The rights stand here in words for the access matrix (docs/ACCESS.md).
    let a = match crate::jobs::set_perm(&format!("job.{}.every", j.id)) {
        Perm::SettingsManage => need(&app, &h, &m, Perm::SettingsManage)?,
        Perm::SystemManage => need_elev(&app, &h, &m, Perm::SystemManage)?,
        _ => need_elev(&app, &h, &m, Perm::SecurityManage)?,
    };
    if j.choices.is_empty() {
        return Err(ApiErr::bad("this job's timing is set on its own page"));
    }
    if !j.choices.contains(&b.every.as_str()) {
        return Err(ApiErr::bad(format!("choose one of: {}", j.choices.join(", "))));
    }
    let what = if j.id == crate::os_updates::ID {
        // Its own route has more checks (D197). A percent-encoded id comes here.
        set_schedule(&app, UpdatesSet { every: Some(b.every), ..Default::default() }).await?
    } else {
        app.db.set_setting(&format!("job.{}.every", j.id), &b.every)?;
        format!("{}: {}", j.id, b.every)
    };
    audit(&app, &a.username, &ip_of(&addr), "job.schedule", &what, "ok");
    Ok(Json(crate::jobs::view(&app, j)))
}

/// Run a job now. Returns at once; the page reloads the list to see the result.
pub(crate) async fn job_run(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Path(id): Path<String>,
    b: axum::body::Bytes,
) -> R {
    // Seeing the jobs is the base; running one also needs that job's own
    // permission (e.g. a Lynis scan needs compliance.fix).
    need(&app, &h, &m, Perm::SettingsView)?;
    let j = crate::jobs::find(&id).ok_or_else(ApiErr::not_found)?;
    if !crate::jobs::can_run(j.id) {
        return Err(ApiErr::bad("this job runs by itself and has no run-now"));
    }
    let a = need(&app, &h, &m, j.run_perm)?;
    if crate::jobs::is_running(j.id) {
        return Err(ApiErr::bad("already running"));
    }
    audit(&app, &a.username, &ip_of(&addr), "job.run", j.id, "started");
    if crate::jobs::is_reboot(j.id) {
        // Like Reboot device (P-B4): noted, saved to the system disk, or the
        // unsaved restart accepted (`risk_ack` in the optional body).
        let ack = super::system::power_body(&b).risk_ack;
        crate::jobs::record(&app, j.id, true, "restarting the device (run by hand)", 0, &a.username);
        if let Err(e) = super::system::saved_or_accepted(&app, &a.username, &ip_of(&addr), "system.reboot", j.id, "restart", ack.as_deref())
        {
            crate::jobs::record(&app, j.id, false, "not started: not saved to the system disk", 0, &a.username);
            return Err(e);
        }
    }
    // D161: followed in the bell as the starter's task.
    let (app2, user, jid) = (app.clone(), a.username.clone(), j.id);
    let work = async move { crate::jobs::run(&app2, jid, &user).await };
    let (task, _) =
        crate::bell::task(&app, &a.username, j.run_perm, &format!("job:{}", j.id), &format!("Run now: {}", j.title), "#system/jobs", work)?;
    Ok(Json(json!({ "started": true, "task": task })))
}

/// Every automation: what it does, whether it is on, where to configure it.
pub(crate) async fn automations_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let list: Vec<Value> = crate::automations::AUTOMATIONS.iter().map(|a| crate::automations::view(&app, a)).collect();
    Ok(Json(json!({ "automations": list })))
}

#[derive(Deserialize)]
pub(crate) struct AutoSet {
    on: bool,
}

/// Switch an automation on or off (only those with a switch; audited).
pub(crate) async fn automation_set(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Path(id): Path<String>,
    Json(b): Json<AutoSet>,
) -> R {
    let au = crate::automations::find(&id).ok_or_else(ApiErr::not_found)?;
    let crate::automations::Ctl::Toggle(key, _) = &au.ctl else {
        return Err(ApiErr::bad("this one is configured on its own page"));
    };
    // The same rule as the list sends to the page (`set_perm`).
    let a = match crate::jobs::set_perm(key) {
        Perm::SettingsManage => need(&app, &h, &m, Perm::SettingsManage)?,
        _ => need_elev(&app, &h, &m, Perm::SecurityManage)?,
    };
    app.db.set_setting(key, if b.on { "1" } else { "0" })?;
    audit(&app, &a.username, &ip_of(&addr), "automation.set", &format!("{}: {}", au.id, if b.on { "on" } else { "off" }), "ok");
    Ok(Json(crate::automations::view(&app, au)))
}

/// Package updates as the daily job last saw them (no check on page load).
pub(crate) async fn packages_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let d = crate::jobs::packages_data(&app).unwrap_or(json!({}));
    let pm = d["pm"].as_str().map(str::to_string).unwrap_or_else(|| crate::modules::package_manager().to_string());
    let user = crate::terminal::user(&app);
    let cmds = crate::modules::package_commands(&pm, user == "root");
    Ok(Json(json!({
        "pm": pm,
        "updates": d["updates"],
        "checked": d["checked"],
        "running": crate::jobs::is_running("packages"),
        "upgrade_cmd": cmds.as_ref().map(|c| c.0.clone()),
        "install_cmd": cmds.map(|c| c.1),
        "terminal": crate::terminal::enabled(&app),
    })))
}

#[derive(Deserialize)]
pub(crate) struct LynisQ {
    report: Option<i64>,
}

fn accepted_risks(app: &App) -> serde_json::Map<String, Value> {
    app.db.setting("lynis.accepted").ok().flatten().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The Lynis page: version, update job, kept scans, chosen report, changes.
pub(crate) async fn lynis_page(State(app): St, h: HeaderMap, m: Method, Query(q): Query<LynisQ>) -> R {
    need(&app, &h, &m, Perm::ComplianceView)?;
    let mut v = if app.netd.enabled() {
        let r = app.netd.request(&NetdRequest::LynisReport { id: q.report }).await.map_err(|e| ApiErr::unavailable(e.to_string()))?;
        if !r.ok {
            return Err(ApiErr::unavailable(r.error.unwrap_or_default()));
        }
        r.data
    } else {
        json!({ "installed": false, "running": false, "report": null, "raw": null, "history": [], "note": "the system helper is not running" })
    };
    v["accepted"] = Value::Object(accepted_risks(&app));
    for id in ["lynis_update", "lynis_scan"] {
        v["jobs"][id] = crate::jobs::view(&app, crate::jobs::find(id).unwrap());
    }
    Ok(Json(v))
}

/// Delete a kept report (elevated, audited).
pub(crate) async fn lynis_delete(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<i64>) -> R {
    let a = need_elev(&app, &h, &m, Perm::ComplianceFix)?;
    // The number is the time of the audit run.
    let what = format!("{id} (report of {})", crate::events::fmt_ts(id.saturating_mul(1000)));
    netd_audited(&app, &a.username, &ip_of(&addr), "lynis.report_delete", &what, NetdRequest::LynisDelete { id }).await
}

/// System health (D103): the last check's verdicts; the page's "Check now"
/// runs the `health` job.
pub(crate) async fn health_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::DashboardView)?;
    let j = crate::jobs::view(&app, crate::jobs::find("health").expect("health job"));
    let mut v = match crate::health::last(&app) {
        Some(mut v) => {
            v["job"] = j;
            v
        }
        None => json!({ "checked": null, "items": [], "job": j }),
    };
    // Live, not from the last hourly check (D135).
    v["hardware"] = crate::hwtrust::json();
    Ok(Json(v))
}

/// TPM, hardware clock and crypto instructions (D135).
pub(crate) async fn hardware_trust_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::DashboardView)?;
    Ok(Json(crate::hwtrust::json()))
}
