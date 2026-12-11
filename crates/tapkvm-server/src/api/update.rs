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
    netd(&app, NetdRequest::UpdateStatus).await
}

pub(crate) async fn update_apply(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, body: Body) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let size = content_length(&h)?;
    flush_events(&app);
    // A copy of the database as it is now, kept with the release we leave so a
    // failed update can put it back.
    let snap = crate::app::runtime_dir().join("update.db");
    app.db.snapshot_to(&snap)?;
    let r = netd_upload(&app, NetdRequest::UpdateApply { size, db_snapshot: snap.to_string_lossy().into_owned() }, body).await;
    let _ = std::fs::remove_file(&snap);
    let to = r.as_ref().ok().and_then(|j| j.0["release"].as_str().map(String::from)).unwrap_or_default();
    audit(
        &app,
        &a.username,
        &ip_of(&addr),
        "update.apply",
        &format!("from {} to {to}", env!("CARGO_PKG_VERSION")),
        match &r {
            Ok(_) => "started",
            Err(e) => &e.1,
        },
    );
    let _ = app.db.flush();
    r
}

pub(crate) async fn update_rollback(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let r = netd(&app, NetdRequest::UpdateRollback).await;
    let to = r.as_ref().ok().and_then(|j| j.0["to"].as_str().map(String::from)).unwrap_or_default();
    audit(&app, &a.username, &ip_of(&addr), "update.rollback", &to, if r.is_ok() { "started" } else { "failed" });
    let _ = app.db.flush();
    r
}

/// Record how an update or a going-back ended (audit trail, and a warning if it
/// failed), once. The job finishes *after* the new server has started (it
/// waits for it to answer), so a check at start alone never sees the end:
/// keep looking every 15 s while a job is running, for up to 20 minutes.
/// The state file is world-readable; the server only reads it.
pub(crate) fn report_finished(app: &Arc<App>) {
    report_once(app);
    let app = app.clone();
    tokio::spawn(async move {
        for _ in 0..80 {
            if !crate::update::read_state().is_some_and(|s| s.running()) {
                report_once(&app);
                return;
            }
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        }
    });
}

fn report_once(app: &App) {
    let Some(s) = crate::update::read_state() else { return };
    if s.finished == 0 || s.running() {
        return;
    }
    let key = format!("{}:{}", s.started, s.status);
    if app.db.setting("update.reported").ok().flatten().as_deref() == Some(key.as_str()) {
        return;
    }
    let ok = matches!(s.status.as_str(), "done" | "rolled-back");
    audit(
        app,
        "system",
        "",
        if s.status == "rolled-back" { "update.rolled_back" } else { "update.finished" },
        &format!("{} -> {}", s.from, s.to),
        &s.status,
    );
    if ok {
        tracing::info!("update finished: {} ({} -> {})", s.message, s.from, s.to);
    } else {
        tracing::error!("update did not complete: {} ({} -> {}); see System → Update", s.message, s.from, s.to);
    }
    let _ = app.db.set_setting("update.reported", &key);
    let _ = app.db.flush();
    let _ = app.db.flush();
}
