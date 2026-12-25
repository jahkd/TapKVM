//! When TapKVM installs its own update without a click (D199).
//!
//! The setting `update.github_auto` is on unless an administrator turned it off. The job
//! *Look for updates on GitHub* finds a release at any time of the day. It installs the
//! release only at night, when nobody uses the box and nothing else runs. Until then, the
//! version waits, and the scheduler starts the job again in the quiet hours.

use crate::app::App;

pub const KEY: &str = "update.github_auto";
/// The version that waits for the night, and the time when it was found. A record of the
/// job, like its last result.
const WAITING: &str = "job.update_check.waiting";
/// Seconds between two tries in one night. Each try asks GitHub.
const RETRY: i64 = 15 * 60;
/// A version that waits longer than this gets a warning: the box is never free at night.
const LONG: i64 = 2 * 86_400;

/// Unset is on. Only a stored "0" is off.
pub fn on(app: &App) -> bool {
    app.setting_bool(KEY, true)
}

/// What is known when a newer release with a package for this box was found.
pub struct Facts {
    pub on: bool,
    /// Installed from a `.deb` or `.rpm`: the package manager owns the files.
    pub packaged: bool,
    /// This version was installed here before, and it went back.
    pub failed: bool,
    pub clock_trusted: bool,
    /// The local hour.
    pub hour: u32,
    /// The person or the work that a restart of TapKVM would interrupt.
    pub busy: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Only say that the version is there.
    Tell,
    Packaged,
    Failed,
    /// Install it later, for this reason.
    Wait(String),
    Install,
}

pub fn decide(f: Facts) -> Step {
    if !f.on {
        Step::Tell
    } else if f.packaged {
        Step::Packaged
    } else if f.failed {
        Step::Failed
    } else if !f.clock_trusted {
        Step::Wait("the clock is not set yet".into())
    } else if !crate::jobs::quiet_hour(f.hour) {
        Step::Wait("it installs between 03:00 and 05:00".into())
    } else if let Some(what) = f.busy {
        Step::Wait(what)
    } else {
        Step::Install
    }
}

/// Who uses the box now. Home Assistant and full-screen displays do not count.
pub fn in_use(app: &App) -> Option<String> {
    if let Some(c) = app.kvm.controller() {
        return Some(format!("{} controls the source", c.user));
    }
    if app.recorder.status.lock().unwrap_or_else(|e| e.into_inner()).active {
        return Some("a recording runs".into());
    }
    if crate::terminal::in_use() || crate::console::in_use() {
        return Some("a terminal is open".into());
    }
    app.hub.watcher().map(|_| "someone watches".into())
}

/// The version that waits, and since when.
fn waiting(app: &App) -> Option<(String, i64)> {
    let v = app.db.setting(WAITING).ok().flatten()?;
    let (version, since) = v.split_once(' ')?;
    Some((version.to_string(), since.parse().ok()?))
}

/// Has a version waited so long that a person must know?
pub fn waits_long(app: &App, now: i64) -> bool {
    waiting(app).is_some_and(|(_, since)| now - since > LONG)
}

/// The decision for `version`, which was just found. A version that must wait is
/// remembered for [`due`].
pub async fn step(app: &App, version: &str) -> Step {
    let now = crate::db::unix_now();
    let status = app.netd.request(&crate::netctl::NetdRequest::UpdateStatus).await.ok().filter(|r| r.ok).map(|r| r.data);
    let channel = status.as_ref().and_then(|v| v["channel"].as_str()).unwrap_or("");
    let mut busy = in_use(app).or_else(|| crate::jobs::other_running("update_check"));
    if busy.is_none() {
        busy = crate::jobs::restart_waits_for(app).await;
    }
    let step = decide(Facts {
        on: on(app),
        packaged: matches!(channel, "deb" | "rpm"),
        failed: crate::api::failed_releases(app).iter().any(|v| v == version),
        clock_trusted: app.clock.trusted(now),
        hour: crate::jobs::local_hour(now),
        busy,
    });
    // After `Install` it stays: a download that fails is tried again in the same night.
    let waits = matches!(step, Step::Wait(_) | Step::Install);
    let since = waiting(app).filter(|(v, _)| v == version).map_or(now, |(_, t)| t);
    let _ = app.db.set_setting_quiet(WAITING, &if waits { format!("{version} {since}") } else { String::new() });
    step
}

/// Must the job run now, before its next turn, because a version waits for the night?
pub fn due(app: &App, now: i64, clock_trusted: bool, since_last_run: Option<i64>) -> bool {
    let Some((version, _)) = waiting(app) else { return false };
    clock_trusted
        && crate::jobs::quiet_hour(crate::jobs::local_hour(now))
        && since_last_run.is_none_or(|s| s >= RETRY)
        && on(app)
        && crate::update::version_key(&version) > crate::update::version_key(env!("CARGO_PKG_VERSION"))
        && !crate::api::failed_releases(app).contains(&version)
        && in_use(app).is_none()
}

#[cfg(test)]
#[path = "tests/auto_update.rs"]
mod tests;
