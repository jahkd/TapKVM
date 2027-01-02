//! Scheduled jobs (DECISIONS.md D100): work that runs on a timer instead of
//! when someone opens a page, listed on System → Jobs.
//!
//! * Jobs this module runs ("owned"): checking for package updates, keeping
//!   Lynis up to date, the Lynis scan. Each has a schedule the admin can change
//!   (`job.<id>.every`), a "run now" button, and a short history.
//! * Jobs other loops run on their own timing ("external"): scheduled backups
//!   (`monitor::backups`, schedule under Storage & backup) and the hourly time
//!   sync (`timefix`). They report their runs here with [`record`], so the
//!   Jobs page shows everything that runs by itself in one place.
//!
//! Bookkeeping lives in settings (`job.<id>.last`, `.ok`, `.result`, `.ms`,
//! `.history`), so it survives restarts and is part of backups. A job never
//! runs twice at once, and nothing runs on a schedule while the clock is not
//! trusted (a box that boots in 1970 must not think a week has passed).

use crate::app::App;
use crate::perm::Perm;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::{info, warn};

/// How often a job may run (every schedule choice must be one of these).
#[cfg(test)]
pub const EVERY: &[&str] = &["off", "hourly", "daily", "weekly", "monthly"];

pub fn period_secs(every: &str) -> Option<i64> {
    match every {
        "hourly" => Some(3_600),
        "daily" => Some(86_400),
        "weekly" => Some(7 * 86_400),
        "monthly" => Some(30 * 86_400),
        _ => None,
    }
}

pub struct Job {
    pub id: &'static str,
    pub title: &'static str,
    pub what: &'static str,
    /// Schedule choices; empty for external jobs (their timing is set elsewhere).
    pub choices: &'static [&'static str],
    pub default: &'static str,
    /// Permission needed to run it now.
    pub run_perm: Perm,
    /// Where its own settings are (external jobs), as a page link.
    pub link: Option<&'static str>,
}

pub const JOBS: &[Job] = &[
    Job {
        id: "packages",
        title: "Check for package updates",
        what: "Refreshes the system's package lists and counts available updates. Installs nothing.",
        choices: &["off", "daily", "weekly"],
        default: "daily",
        run_perm: Perm::SettingsManage,
        link: None,
    },
    Job {
        id: "lynis_update",
        title: "Keep Lynis up to date",
        what: "Installs the newest Lynis release, only if CISOfy's signature on it checks out. Skipped while Lynis is not installed.",
        choices: &["off", "daily", "weekly"],
        default: "daily",
        run_perm: Perm::ComplianceFix,
        link: None,
    },
    Job {
        id: "tunnel_update",
        title: "Keep cloudflared up to date",
        what: "Installs Cloudflare's newest cloudflared for remote access when both of GitHub's checksums for it agree. If a version does not connect within a minute, the job puts back the previous one. Skipped while remote access is off.",
        choices: &["off", "daily", "weekly"],
        default: "daily",
        run_perm: Perm::SecurityManage,
        link: None,
    },
    Job {
        id: "lynis_scan",
        title: "Lynis security scan",
        what: "Runs a full Lynis audit at low priority. The report appears under Security checks → Lynis. Skipped while Lynis is not installed.",
        choices: &["off", "daily", "weekly", "monthly"],
        default: "weekly",
        run_perm: Perm::ComplianceFix,
        link: None,
    },
    Job {
        id: "health",
        title: "Check system health",
        what: "Reads disk health (SMART, eMMC wear, SD card errors), read-only file systems, errors of the file systems (ext4, btrfs, XFS, F2FS, FAT) and out-of-memory kills. Compares the saved database with its checksums, and writes it again if it changed on the disk. Warns (and alerts) when something gets worse.",
        choices: &["off", "hourly", "daily"],
        default: "hourly",
        run_perm: Perm::DashboardView,
        link: Some("#system/health"),
    },
    Job {
        id: "disk_read",
        title: "Read test of the system disk",
        what: "Reads the disk with the system on it, to find places that cannot be read. It works with each distribution and file system, and changes nothing. It reads slowly in the background, for one hour at most, and the next test goes on from there.",
        choices: &["off", "weekly", "monthly"],
        default: "monthly",
        run_perm: Perm::SystemManage,
        link: Some("#system/health"),
    },
    Job {
        id: "restarts",
        title: "Check services needing a restart",
        what: "Asks needrestart which services still run libraries an update replaced, and whether a newer kernel waits for a restart. Only lists: it restarts nothing.",
        choices: &["off", "daily", "weekly"],
        default: "daily",
        run_perm: Perm::DashboardView,
        link: Some("#system/restarts"),
    },
    Job {
        id: "hardware",
        title: "Watch for hardware changes",
        what: "Compares the network interfaces, disks, PCI, video and sound devices with the last run. Each device that appeared or went is written to the audit trail and logged as a warning (which reaches alerts). Virtual interfaces and plain USB devices are not watched.",
        choices: &["off", "hourly", "daily"],
        default: "hourly",
        run_perm: Perm::DashboardView,
        link: Some("#system/hardware"),
    },
    Job {
        id: "hardening",
        title: "Keep hardening applied",
        what: "Checks the hardening fixes you applied under Security checks and puts back any that changed back (each one audited).",
        choices: &["off", "daily", "weekly"],
        default: "daily",
        run_perm: Perm::ComplianceFix,
        link: None,
    },
    Job {
        id: "update_check",
        title: "Look for updates on GitHub",
        what: "Asks the project's GitHub releases (System → Maintenance → Update TapKVM) whether a newer signed release exists. If it can install by itself (on by default), it does so between 03:00 and 05:00 local time, while nobody controls, records or watches. An install from a .deb or .rpm only gets a notice. Does nothing while no repository is set.",
        choices: &["off", "daily", "weekly"],
        default: "daily",
        run_perm: Perm::SystemManage,
        link: Some("#system/update"),
    },
    Job {
        id: crate::os_updates::SECURITY_ID,
        title: "Security updates of the system",
        what: "The automatic updates that the system makes by itself. TapKVM only shows them.",
        choices: &[],
        default: "",
        run_perm: Perm::SystemManage,
        link: Some("#compliance/checks"),
    },
    Job {
        id: crate::os_updates::ID,
        title: "All other system updates",
        what: "Installs all updates of the operating system once a month, in the time that you choose. It does not change TapKVM or the release of the system. It asks before a restart, unless you choose something else.",
        choices: &["off", "monthly"],
        default: "off",
        run_perm: Perm::SystemManage,
        link: None,
    },
    Job {
        id: "reboot_daily",
        title: "Restart the device every day",
        what: "Restarts the whole device (all viewers reconnect within a minute or two), between 03:00 and 05:00 local time, never within an hour of starting. The first restart comes a day after it is turned on.",
        choices: &["off", "daily"],
        default: "off",
        run_perm: Perm::SystemManage,
        link: None,
    },
    Job {
        id: "reboot_weekly",
        title: "Restart the device every week",
        what: "Like the daily restart, but once a week. It restarts between 03:00 and 05:00 local time, never within an hour of starting. The first restart comes a week after the device is turned on.",
        choices: &["off", "weekly"],
        default: "off",
        run_perm: Perm::SystemManage,
        link: None,
    },
    Job {
        id: "backup",
        title: "Scheduled backup",
        what: "Saves a backup archive to the chosen storage location.",
        choices: &[],
        default: "",
        run_perm: Perm::SystemManage,
        link: Some("#system/storage"),
    },
    Job {
        id: "log_prune",
        title: "Prune old logs and audit rows",
        what: "Removes log and audit entries older than the retention set in the configuration file, at most as fast as real time passes.",
        choices: &[],
        default: "",
        run_perm: Perm::SystemManage,
        link: Some("#logs"),
    },
    Job {
        id: "save_to_sd",
        title: "Save logs and settings to disk",
        what: "Writes the in-memory database to the system disk (verified), soon after security changes and every few minutes otherwise.",
        choices: &[],
        default: "",
        run_perm: Perm::SystemManage,
        link: Some("#settings/device"),
    },
    Job {
        id: "firewall_check",
        title: "Firewall check",
        what: "While the firewall is on, changes its rules within 10 seconds after a feature goes on or off. Every 5 minutes, puts them back if something removed them.",
        choices: &[],
        default: "",
        run_perm: Perm::SecurityManage,
        link: Some("#settings/network"),
    },
    Job {
        id: "time_sync",
        title: "Clock sync (NTP)",
        what: "Synchronises the clock at start and every hour: internet time servers first, then the local network's.",
        choices: &[],
        default: "",
        run_perm: Perm::SettingsManage,
        link: Some("#settings/network"),
    },
];

/// What changing setting `key` (a job's schedule, an automation's switch)
/// from the page needs (P-B2): security.manage for a security setting (marked
/// in the schema), settings.manage for the rest. The lists send it as
/// `set_perm`, so the page shows a control exactly to those the API lets in.
pub fn set_perm(key: &str) -> Perm {
    // As *Update TapKVM* and *Reboot device*: it changes the whole system (D197).
    if key == crate::os_updates::KEY_EVERY || key.starts_with("sysupdates.") {
        return Perm::SystemManage;
    }
    if crate::config_schema::find(key).is_some_and(|s| s.security) { Perm::SecurityManage } else { Perm::SettingsManage }
}

pub fn find(id: &str) -> Option<&'static Job> {
    JOBS.iter().find(|j| j.id == id)
}

/// The schedule of an owned job.
pub fn every(app: &App, j: &Job) -> String {
    app.db
        .setting(&format!("job.{}.every", j.id))
        .ok()
        .flatten()
        .filter(|v| j.choices.contains(&v.as_str()))
        .unwrap_or_else(|| j.default.into())
}

static RUNNING: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

fn claim(id: &'static str) -> bool {
    RUNNING.lock().unwrap().get_or_insert_with(HashSet::new).insert(id)
}
fn release(id: &'static str) {
    if let Some(s) = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        s.remove(id);
    }
}
pub fn is_running(id: &str) -> bool {
    RUNNING.lock().unwrap().as_ref().is_some_and(|s| s.contains(id))
}
/// Is any job running now?
pub(crate) fn any_running() -> bool {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| !s.is_empty())
}
/// Another job than `id` that runs now.
pub(crate) fn other_running(id: &str) -> Option<String> {
    let running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    running.as_ref()?.iter().find(|j| **j != id).map(|j| format!("a job runs ({j})"))
}
/// Releases a claimed job when dropped, also when the job's task panics or
/// is cancelled: else the job would stay "running" until the next start.
struct Claimed(&'static str);
impl Drop for Claimed {
    fn drop(&mut self) {
        release(self.0);
    }
}

const HISTORY: usize = 20;

/// Record one run of job `id` (owned or external). `by` is "schedule" or a username.
pub fn record(app: &App, id: &str, ok: bool, result: &str, ms: u64, by: &str) {
    record_at(app, id, ok, result, ms, by, crate::db::unix_now());
    // D161: a scheduled run that failed is an alert for whoever may run the job
    // (a run started by hand is its starter's task instead).
    if !ok
        && by == "schedule"
        && let Some(j) = find(id)
    {
        let result: String = result.chars().take(300).collect();
        let _ = app.db.notice_alert(j.run_perm.key(), "error", &format!("{} failed: {result}", j.title), &format!("job:{id}"));
    }
}

/// The record alone, of a run that ended at `now`.
pub fn record_at(app: &App, id: &str, ok: bool, result: &str, ms: u64, by: &str, now: i64) {
    let result: String = result.chars().take(300).collect();
    let set = |k: &str, v: &str| {
        let _ = app.db.set_setting_quiet(&format!("job.{id}.{k}"), v);
    };
    set("last", &now.to_string());
    set("ok", if ok { "1" } else { "0" });
    set("result", &result);
    set("ms", &ms.to_string());
    let mut h: Vec<Value> =
        app.db.setting(&format!("job.{id}.history")).ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    h.insert(0, json!({ "t": now, "ok": ok, "result": result, "ms": ms, "by": by }));
    h.truncate(HISTORY);
    set("history", &Value::Array(h).to_string());
}

/// Is an owned job due? Never with an untrusted clock, never twice at once.
pub fn due(every: &str, last: i64, now: i64, clock_trusted: bool) -> bool {
    match period_secs(every) {
        Some(p) if clock_trusted => last <= 0 || now - last >= p || last > now + 300,
        _ => false,
    }
}

/// [`due`] for a scheduler that saw the last run itself (GB7): `mono` is the
/// time since then by the monotonic clock, which a wall clock jumping an hour
/// or a day either way doesn't move. When known it decides whether a period
/// has passed; the wall clock (`last`) only for a run before this start.
pub fn due_at(every: &str, last: i64, now: i64, clock_trusted: bool, mono: Option<i64>) -> bool {
    match (period_secs(every), mono) {
        (Some(p), Some(m)) if clock_trusted => m >= p,
        _ => due(every, last, now, clock_trusted),
    }
}
/// [`reboot_due`] with the monotonic time since a run this process saw (as [`due_at`]).
pub fn reboot_due_at(every: &str, last: i64, now: i64, hour: u32, clock_trusted: bool, mono: Option<i64>) -> bool {
    match (period_secs(every), mono) {
        (Some(p), Some(m)) if clock_trusted && last > 0 => m >= p - 3 * 3600 && quiet_hour(hour),
        _ => reboot_due(every, last, now, hour, clock_trusted),
    }
}

/// When each job last started in this process (monotonic): see [`due_at`].
static STARTED: Mutex<Option<std::collections::HashMap<&'static str, Instant>>> = Mutex::new(None);
/// Record that job `id` starts now (scheduled or by hand).
pub fn note_start(id: &'static str) {
    STARTED.lock().unwrap().get_or_insert_with(Default::default).insert(id, Instant::now());
}
/// Seconds since job `id` last started in this process, by the monotonic clock.
pub fn since_start(id: &str) -> Option<i64> {
    STARTED.lock().unwrap().as_ref().and_then(|m| m.get(id)).map(|t| t.elapsed().as_secs() as i64)
}

/// D133: the restart jobs. A restart ends this server before it could note
/// the run, so the run is noted first; and a box that has just started never
/// restarts (no restart loops). They wait for the quiet hours.
pub fn is_reboot(id: &str) -> bool {
    matches!(id, "reboot_daily" | "reboot_weekly")
}
/// Quiet hours for a scheduled restart: 03:00 to 05:00 local time.
pub fn quiet_hour(hour: u32) -> bool {
    (3..5).contains(&hour)
}
/// Is a restart job due? Not before it has a first run time (turning it on
/// sets one: the first restart is a full period later), up to 3 h early so the
/// quiet hours catch it every day, and only in the quiet hours.
pub fn reboot_due(every: &str, last: i64, now: i64, hour: u32, clock_trusted: bool) -> bool {
    match period_secs(every) {
        // A last run in the future means the clock was ahead then: run in the
        // next quiet hours rather than wait until real time catches up (as `due`).
        Some(p) if clock_trusted && last > 0 => (now - last >= p - 3 * 3600 || last > now + 300) && quiet_hour(hour),
        _ => false,
    }
}
/// When a restart job really runs next (P-B12), as [`reboot_due`] decides it
/// for a scheduler that looks every minute: the first moment, from `now`, that
/// is at most 3 h before `last + period` (or at once when `last` is ahead of
/// the clock) and inside the quiet hours, 03:00 to 05:00 at `utc_offset`
/// seconds east of UTC. A job without a first run time yet (`last` 0) gets
/// one now, so its first restart is a full period away. None when off.
pub fn next_reboot(period: Option<i64>, last: i64, now: i64, utc_offset: i64) -> Option<i64> {
    let p = period?;
    let last = if last <= 0 { now } else { last };
    let earliest = if last > now + 300 { now } else { now.max(last + p - 3 * 3600) };
    let local = earliest + utc_offset;
    let day = local - local.rem_euclid(86_400);
    let start = day + 3 * 3600;
    let at = if local < start {
        start
    } else if local < start + 2 * 3600 {
        local
    } else {
        start + 86_400
    };
    Some(at - utc_offset)
}
/// Seconds east of UTC of the local time at `t` (0 where unknown).
pub(crate) fn utc_offset(t: i64) -> i64 {
    #[cfg(unix)]
    return crate::localtime::offset(t);
    #[cfg(not(unix))]
    {
        let _ = t;
        0
    }
}
pub(crate) fn local_hour(t: i64) -> u32 {
    ((t + utc_offset(t)).rem_euclid(86_400) / 3600) as u32
}
/// Tests stand in for /proc/uptime with this (0: read the real one).
#[cfg(test)]
pub static TEST_UPTIME: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) fn uptime_secs() -> u64 {
    #[cfg(test)]
    if let n @ 1.. = TEST_UPTIME.load(std::sync::atomic::Ordering::Relaxed) {
        return n;
    }
    std::fs::read_to_string("/proc/uptime").ok().and_then(|s| s.split('.').next().and_then(|x| x.parse().ok())).unwrap_or(u64::MAX)
}
/// A restart job's run (P-B4): saved like *Reboot device* first. A scheduled
/// one notes the run, puts the request in the audit trail and saves both,
/// with the event log, to the system disk; a failed save means no restart
/// (the run is recorded failed with the reason). Run now did the same in the
/// API first (`api::jobs::job_run`: refused, or the risk accepted).
async fn reboot(app: &Arc<App>, id: &str, by: &str) -> Result<String, String> {
    let what = if by == "schedule" { "restarting the device (scheduled)" } else { "restarting the device (run by hand)" };
    if by == "schedule" {
        if uptime_secs() < 3600 {
            return Err("started less than an hour ago: not restarting".into());
        }
        record(app, id, true, what, 0, by);
        crate::api::audit(app, "system", "-", "system.reboot", id, "requested. Saving to the system disk first");
        if let Err(e) = crate::api::save_for_power(app) {
            let why = format!("not saved to the system disk ({e}): not restarting");
            crate::api::audit(app, "system", "-", "system.reboot", id, &why);
            return Err(why);
        }
    } else {
        // By hand: the API asked and saved first (or the risk was accepted);
        // note this run and save it too, so it is on the disk after the restart.
        record(app, id, true, what, 0, by);
        crate::api::audit(app, by, "-", "system.reboot", id, "started");
        let _ = crate::api::save_for_power(app);
    }
    let r = netd_text(app, crate::netctl::NetdRequest::Reboot).await.map(|_| what.to_string());
    r.map_err(|e| crate::risk::from_helper(&e).map_or(e, |q| q.message().to_string()))
}

/// D133: look for a newer release on GitHub. `auto_update` decides if it is installed now (D199).
pub(crate) async fn update_check(app: &Arc<App>, by: &str) -> Result<String, String> {
    let (text, installs) = update_look(app, by).await?;
    if installs {
        return Ok(text);
    }
    // The record of apt or dnf did not follow the last update (D224): GitHub answers now.
    let status = app.netd.request(&crate::netctl::NetdRequest::UpdateStatus).await.ok().filter(|r| r.ok).map(|r| r.data);
    let behind = status.is_some_and(|s| s["busy"] != true && s["package"]["in_step"] == false && s["package"]["held"] != true);
    if !behind {
        return Ok(text);
    }
    Ok(match netd_text(app, crate::netctl::NetdRequest::UpdatePackageRecord).await {
        Ok(_) => format!("{text}. The package record of this system is brought up to date"),
        Err(e) => {
            warn!("the package record of this system could not be brought up to date: {e}");
            format!("{text}. The package record of this system is not up to date: {e}")
        }
    })
}

/// What the look at GitHub found, and whether it starts an installation.
async fn update_look(app: &Arc<App>, by: &str) -> Result<(String, bool), String> {
    let told = |t: String| Ok((t, false));
    if crate::api::github_repo(app).is_empty() {
        return told("no GitHub repository set: nothing to check".into());
    }
    let o = crate::api::github_check(app, if by == "schedule" { "system" } else { by }, "-").await?;
    let latest = o["latest"].as_str().unwrap_or("?").to_string();
    if !o["newer"].as_bool().unwrap_or(false) {
        return told(format!("up to date (newest release {latest})"));
    }
    if !o["installable"].as_bool().unwrap_or(false) {
        return told(format!("TapKVM {latest} is out, but has no package for this device"));
    }
    use crate::auto_update::Step;
    match crate::auto_update::step(app, &latest).await {
        Step::Tell => {
            warn!("TapKVM {latest} is available: System → Maintenance → Update TapKVM installs it");
            told(format!("TapKVM {latest} is available (System → Maintenance → Update TapKVM)"))
        }
        Step::Held => {
            warn!("TapKVM {latest} is available, but apt keeps the installed version (apt-mark hold)");
            told(format!(
                "TapKVM {latest} is available. It does not install by itself, because apt keeps the installed version (apt-mark hold)"
            ))
        }
        Step::Failed => {
            warn!("TapKVM {latest} failed to install here before: not retrying by itself (System → Maintenance → Update TapKVM can)");
            told(format!("TapKVM {latest} failed here before: install it by hand from System → Maintenance → Update TapKVM"))
        }
        Step::Wait(why) => {
            if by == "schedule" && crate::auto_update::waits_long(app, crate::db::unix_now()) {
                warn!(
                    "TapKVM {latest} waits for days, because the box is in use each night: System → Maintenance → Update TapKVM installs it"
                );
            }
            told(format!("TapKVM {latest} is available and waits for a quiet moment at night: {why}"))
        }
        Step::Install => crate::api::github_install(app, if by == "schedule" { "system" } else { by }, "-", false)
            .await
            .map(|_| (format!("installing TapKVM {latest}"), true)),
    }
}

/// Run job `id` now. Returns the result text; also recorded in its history.
pub async fn run(app: &Arc<App>, id: &str, by: &str) -> Result<String, String> {
    let j = find(id).ok_or_else(|| format!("unknown job {id}"))?;
    if j.id == crate::os_updates::ID {
        // It outlives this server, and has its own records (D197).
        return crate::os_updates::run_now(app, by, "-").await;
    }
    if !claim(j.id) {
        return Err("already running".into());
    }
    let claimed = Claimed(j.id);
    // A backup notes its own start, and only when it succeeds: a failed one is tried again.
    if j.id != "backup" {
        note_start(j.id);
    }
    let t = Instant::now();
    let r = match j.id {
        "packages" => packages(app).await,
        "lynis_update" => netd_text(app, crate::netctl::NetdRequest::LynisUpdate).await,
        "tunnel_update" => netd_text(app, crate::netctl::NetdRequest::Tunnel { action: "update".into(), token: None }).await,
        "hardening" => hardening(app).await,
        "restarts" => restarts(app).await,
        "hardware" => crate::hwinfo::watch(app).await,
        "health" => crate::health::check(app).await,
        "disk_read" => crate::health::read_disk(app).await,
        "lynis_scan" => netd_text(app, crate::netctl::NetdRequest::ComplianceFix { id: "lynis_scan".into() }).await,
        "backup" => crate::monitor::backup_now(app, "scheduled").await.map(|v| crate::monitor::backup_text(&v)),
        "time_sync" => crate::timefix::sync_now(app, "run from the Jobs page").await,
        "reboot_daily" | "reboot_weekly" => reboot(app, j.id, by).await,
        "update_check" => update_check(app, by).await,
        _ => Err("no runner".into()),
    };
    drop(claimed);
    let ms = t.elapsed().as_millis() as u64;
    // External jobs record themselves where they run (backups, time sync).
    if j.choices.is_empty() {
        if j.id == "backup" {
            record(app, j.id, r.is_ok(), r.as_ref().map_or_else(|e| e.as_str(), |s| s.as_str()), ms, by);
        }
    } else {
        record(app, j.id, r.is_ok(), r.as_ref().map_or_else(|e| e.as_str(), |s| s.as_str()), ms, by);
    }
    match &r {
        Ok(t) => info!("job {}: {t}", j.id),
        Err(e) => warn!("job {} failed: {e}", j.id),
    }
    r
}

async fn netd_text(app: &App, req: crate::netctl::NetdRequest) -> Result<String, String> {
    let r = app.netd.request(&req).await.map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "failed".into()));
    }
    Ok(r.data["message"].as_str().or(r.data.as_str()).unwrap_or("done").to_string())
}

/// Package-update check: refresh the lists (as root) and keep the result for
/// System → Terminal & packages, which shows it without checking again.
async fn packages(app: &App) -> Result<String, String> {
    let r = app.netd.request(&crate::netctl::NetdRequest::PackageUpdates { refresh: true }).await.map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "failed".into()));
    }
    let n = r.data["updates"].as_array().map_or(0, |a| a.len());
    let mut data = r.data.clone();
    data["checked"] = json!(crate::db::unix_now());
    let _ = app.db.set_setting_quiet("job.packages.data", &data.to_string());
    Ok(if n == 0 { "everything is up to date".into() } else { format!("{n} update{} available", if n == 1 { "" } else { "s" }) })
}

/// Hardening items an admin applied (D102).
pub fn hardening_applied(app: &App) -> Vec<String> {
    app.db.setting("hardening.applied").ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

/// needrestart's check (D119); the root helper keeps the result for the
/// security checks and the dashboard.
async fn restarts(app: &App) -> Result<String, String> {
    let r = app.netd.request(&crate::netctl::NetdRequest::NeedrestartStatus).await.map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "failed".into()));
    }
    let v = r.data;
    if v["installed"] != json!(true) {
        return Ok("needrestart is not installed: nothing to check".into());
    }
    let n = v["services"].as_array().map_or(0, |a| a.len());
    let k = if v["kernel"]["reboot"] == json!(true) { ". A newer kernel waits for a restart" } else { "" };
    Ok(format!("{n} service(s) need a restart{k}"))
}

/// Re-apply drifted hardening items; each re-apply is audited.
async fn hardening(app: &App) -> Result<String, String> {
    let ids = hardening_applied(app);
    if ids.is_empty() {
        return Ok("no hardening applied yet: nothing to keep".into());
    }
    let r = app.netd.request(&crate::netctl::NetdRequest::HardeningReapply { ids: ids.clone() }).await.map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "failed".into()));
    }
    let touched = r.data["reapplied"].as_array().cloned().unwrap_or_default();
    let mut failed = 0;
    for t in &touched {
        let ok = t["ok"] == true;
        failed += usize::from(!ok);
        crate::api::audit(app, "system", "-", "hardening.reapply", t["id"].as_str().unwrap_or("?"), if ok { "ok" } else { "failed" });
    }
    match (touched.len(), failed) {
        (0, _) => Ok(format!("all {} item(s) in place", ids.len())),
        (n, 0) => Ok(format!("put back {n} item(s) that had changed")),
        (n, f) => Err(format!("{f} of {n} changed item(s) could not be put back")),
    }
}

/// The last package check, as saved by the job (None before the first one).
pub fn packages_data(app: &App) -> Option<Value> {
    app.db.setting("job.packages.data").ok().flatten().and_then(|v| serde_json::from_str(&v).ok())
}

/// One job for System → Jobs.
pub fn view(app: &App, j: &Job) -> Value {
    let g = |k: &str| app.db.setting(&format!("job.{}.{k}", j.id)).ok().flatten();
    let last = g("last").and_then(|v| v.parse::<i64>().ok());
    let mut running = is_running(j.id);
    let (schedule, next) = if j.id == crate::os_updates::ID {
        let (schedule, next, works) = crate::os_updates::row(app);
        running = works;
        (schedule, next)
    } else if j.choices.is_empty() {
        match j.id {
            "backup" => {
                let s = crate::monitor::BackupSchedule::load(app);
                // Only scheduled backups count (P-B11): one made by hand doesn't move it.
                (s.every.clone(), s.period_secs().map(|p| crate::monitor::last_scheduled(app).max(0) + p))
            }
            "log_prune" | "time_sync" => ("hourly".to_string(), last.map(|l| l + 3_600)),
            "save_to_sd" => {
                let m = crate::storage::StorageSettings::load(app).flush_minutes;
                (format!("every {m} min"), last.map(|l| l + m as i64 * 60))
            }
            "firewall_check" => {
                let on = app.setting_bool(crate::firewall::KEY_ENABLED, false);
                (if on { "every 10 s".into() } else { "off (firewall disabled)".into() }, None)
            }
            _ => (String::new(), None),
        }
    } else if is_reboot(j.id) {
        let e = every(app, j);
        let now = crate::db::unix_now();
        (e.clone(), next_reboot(period_secs(&e), last.unwrap_or(0), now, utc_offset(now)))
    } else {
        let e = every(app, j);
        let next = period_secs(&e).map(|p| last.map_or(0, |l| l + p));
        (e, next)
    };
    json!({
        "id": j.id, "title": j.title, "what": j.what,
        "choices": j.choices, "schedule": schedule, "link": j.link,
        "last": last, "ok": g("ok").map(|v| v == "1"), "result": g("result"),
        "ms": g("ms").and_then(|v| v.parse::<u64>().ok()),
        "next": next, "running": running, "can_run": can_run(j.id),
        "reboot": is_reboot(j.id),
        "set_perm": (!j.choices.is_empty()).then(|| set_perm(&format!("job.{}.every", j.id)).key()),
        "run_perm": j.run_perm.key(),
        "history": g("history").and_then(|v| serde_json::from_str::<Value>(&v).ok()).unwrap_or(json!([])),
    })
}

/// Jobs with a "run now" button (the rest run on their own, often).
pub fn can_run(id: &str) -> bool {
    matches!(
        id,
        "packages"
            | "lynis_update"
            | "tunnel_update"
            | "lynis_scan"
            | "hardening"
            | "health"
            | "disk_read"
            | "restarts"
            | "hardware"
            | "backup"
            | "time_sync"
            | "reboot_daily"
            | "reboot_weekly"
            | "update_check"
            | crate::os_updates::ID
    )
}

/// The scheduler: checks every minute which owned jobs are due.
pub async fn scheduler(app: Arc<App>) {
    tokio::time::sleep(Duration::from_secs(180)).await; // let the box settle after boot
    loop {
        let now = crate::db::unix_now();
        if app.netd.enabled() {
            let a = app.clone();
            tick(&app, now, app.clock.trusted(now), move |id| {
                let a = a.clone();
                async move {
                    let _ = run(&a, id, "schedule").await;
                }
            })
            .await;
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// What a restart of the device would cut off now (1.2.0 re-audit). The job
/// that starts an update or a Lynis scan ends at once, and the scheduled
/// backup is not a job of this list, so [`any_running`] does not see them. The
/// root helper knows the first two. Only the scheduled restart asks: a person
/// who restarts the device decides for themselves.
pub(crate) async fn restart_waits_for(app: &App) -> Option<String> {
    if let Some((kind, _)) = crate::monitor::backup_running(app) {
        return Some(format!("a {kind} backup is being made"));
    }
    helper_works(app).await
}

/// The part of [`restart_waits_for`] that the root helper knows.
pub(crate) async fn helper_works(app: &App) -> Option<String> {
    if !app.netd.enabled() {
        return None;
    }
    let v = match app.netd.request(&crate::netctl::NetdRequest::UpdateStatus).await {
        Ok(r) if r.ok => r.data,
        Ok(r) => return Some(format!("the system helper did not answer ({})", r.error.unwrap_or_default())),
        Err(e) => return Some(format!("the system helper did not answer ({e})")),
    };
    if v["busy"] == true {
        return Some("an update is running".into());
    }
    v["work"].as_array().and_then(|w| w.first()).map(|w| format!("the system helper is busy ({})", w.as_str().unwrap_or("a fix")))
}

/// One look of the scheduler at `now`: each due job starts in its own task
/// (1.2.0 audit), so a long job (a package check, an update) never delays
/// another due job. The claim in [`run`] stops a second copy of a job that
/// still runs. A restart job starts only when no other job runs, so that a
/// restart never cuts a job off. Returns the started tasks.
pub(crate) async fn tick<F, Fut>(app: &Arc<App>, now: i64, trusted: bool, start: F) -> Vec<tokio::task::JoinHandle<()>>
where
    F: Fn(&'static str) -> Fut,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let mut started = vec![];
    // The restart jobs last: they start only when nothing else did.
    // The system updates have their own schedule (`os_updates`).
    let own = |j: &&Job| !j.choices.is_empty() && !is_reboot(j.id) && j.id != crate::os_updates::ID;
    let order = JOBS.iter().filter(own).chain(JOBS.iter().filter(|j| is_reboot(j.id)));
    for j in order {
        let last = app.db.setting(&format!("job.{}.last", j.id)).ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0);
        if is_reboot(j.id) {
            let e = every(app, j);
            if period_secs(&e).is_none() {
                // Off: forget the run time, so turning it on starts a full period later.
                if last != 0 {
                    let _ = app.db.set_setting(&format!("job.{}.last", j.id), "0");
                }
                continue;
            }
            if last <= 0 && trusted {
                let _ = app.db.set_setting(&format!("job.{}.last", j.id), &now.to_string());
                continue;
            }
            if reboot_due_at(&e, last, now, local_hour(now), trusted, since_start(j.id)) && started.is_empty() && !any_running() {
                match restart_waits_for(app).await {
                    // Not a failed run: the next minute looks again.
                    Some(what) => tracing::info!("{} waits: {what}", j.id),
                    None => started.push(tokio::spawn(start(j.id))),
                }
            }
            continue;
        }
        let e = every(app, j);
        let since = since_start(j.id);
        // D199: an update that waits for the night does not wait for the next turn of its job.
        let night = j.id == "update_check" && e != "off" && crate::auto_update::due(app, now, trusted, since);
        if (due_at(&e, last, now, trusted, since) || night) && !is_running(j.id) {
            started.push(tokio::spawn(start(j.id)));
        }
    }
    started
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_jobs_are_off_by_default_and_wait_for_a_full_period_and_the_quiet_hours() {
        for id in ["reboot_daily", "reboot_weekly"] {
            let j = find(id).unwrap();
            assert_eq!(j.default, "off", "{id}");
            assert!(can_run(id) && is_reboot(id));
        }
        let day = 86_400;
        let t0 = 1_800_000_000;
        // Never without a first run time, never with a wrong clock.
        assert!(!reboot_due("daily", 0, t0, 4, true));
        assert!(!reboot_due("daily", t0 - 2 * day, t0, 4, false));
        // A day later, but outside the quiet hours: waits.
        assert!(!reboot_due("daily", t0 - day, t0, 15, true));
        // In the quiet hours, a little under a day after the last one: runs (daily at about the same time).
        assert!(reboot_due("daily", t0 - day + 3600, t0, 4, true));
        // Too soon (the same night again).
        assert!(!reboot_due("daily", t0 - 3600, t0, 4, true));
        // Weekly: not after a day, yes after a week.
        assert!(!reboot_due("weekly", t0 - day, t0, 4, true));
        assert!(reboot_due("weekly", t0 - 7 * day, t0, 3, true));
        assert!(quiet_hour(3) && quiet_hour(4) && !quiet_hour(5) && !quiet_hour(2));
    }

    /// Two weeks of the scheduler, minute by minute, with a mocked clock: a
    /// daily restart runs once a night in the quiet hours (21–27 h apart), a
    /// weekly one once a week, nothing while the clock is untrusted, and a
    /// run recorded under a clock that was ahead (now corrected) doesn't stop
    /// the job until real time catches up.
    #[test]
    fn restart_schedule_over_two_weeks_with_a_mocked_clock() {
        let hour_of = |t: i64| ((t.rem_euclid(86_400)) / 3600) as u32;
        let run = |every: &str, start_last: i64, untrusted: std::ops::Range<i64>| {
            let t0 = 1_800_000_000 - 1_800_000_000 % 86_400; // midnight
            let mut last = start_last;
            let mut runs = vec![];
            for m in 0..14 * 24 * 60 {
                let now = t0 + m * 60;
                let trusted = !untrusted.contains(&(now - t0));
                if reboot_due(every, last, now, hour_of(now), trusted) {
                    runs.push(now - t0);
                    last = now;
                }
            }
            runs
        };
        let t0 = 1_800_000_000 - 1_800_000_000 % 86_400;
        // Turned on at midnight before day 0: the first restart is a full period later.
        let daily = run("daily", t0 - 86_400, 0..0);
        assert_eq!(daily.len(), 14, "{daily:?}");
        for w in daily.windows(2) {
            assert!((21 * 3600..=27 * 3600).contains(&(w[1] - w[0])), "{w:?}");
        }
        assert!(daily.iter().all(|t| quiet_hour(hour_of(t0 + t))));
        let weekly = run("weekly", t0 - 86_400, 0..0);
        assert_eq!(weekly.len(), 2, "{weekly:?}");
        // Untrusted clock on days 3–5: no restart those nights, back after.
        let gap = run("daily", t0 - 86_400, 3 * 86_400..6 * 86_400);
        assert!(gap.iter().all(|t| !(3 * 86_400..6 * 86_400).contains(t)) && gap.len() == 11, "{gap:?}");
        // Last run recorded a year ahead (a clock that was wrong but trusted):
        // the job goes on in the next quiet hours instead of waiting a year.
        let ahead = run("daily", t0 + 365 * 86_400, 0..0);
        assert!(!ahead.is_empty() && ahead[0] < 86_400, "{ahead:?}");
    }

    #[test]
    fn due_follows_the_schedule_and_never_trusts_a_wrong_clock() {
        let now = 1_800_000_000;
        assert!(due("daily", 0, now, true), "never ran");
        assert!(!due("daily", now - 3_600, now, true));
        assert!(due("daily", now - 86_400, now, true));
        assert!(!due("weekly", now - 3 * 86_400, now, true));
        assert!(!due("off", 0, now, true));
        assert!(!due("daily", 0, now, false), "untrusted clock: wait");
        assert!(due("daily", now + 86_400, now, true), "last run in the future (clock was wrong): run again");
    }

    #[test]
    fn every_owned_job_has_a_valid_default_and_schedule_setting() {
        for j in JOBS {
            if j.choices.is_empty() {
                assert!(j.link.is_some(), "{}: external jobs link to their own settings", j.id);
                continue;
            }
            assert!(j.choices.contains(&j.default), "{}", j.id);
            assert!(j.choices.iter().all(|c| EVERY.contains(c)), "{}", j.id);
            let key = format!("job.{}.every", j.id);
            assert!(crate::config_schema::find(&key).is_some(), "{key} is in the settings schema");
        }
    }

    /// P-B12: the Jobs page's "Next" for a restart job is when the scheduler
    /// really restarts (the quiet hours, up to 3 h early), not last + period.
    #[test]
    fn the_jobs_page_shows_when_a_restart_really_comes() {
        let (app, _rx) = crate::tests::test_app();
        app.db.set_setting("job.reboot_daily.every", "daily").unwrap();
        let now = crate::db::unix_now();
        let j = find("reboot_daily").unwrap();
        for back in [3600, 5 * 3600, 20 * 3600, 23 * 3600 + 1800, 26 * 3600] {
            let last = now - back;
            app.db.set_setting(&format!("job.{}.last", j.id), &last.to_string()).unwrap();
            let next = view(&app, j)["next"].as_i64().unwrap();
            // The scheduler, minute by minute from now.
            let first = (0..3 * 24 * 60).map(|m| now + m * 60).find(|t| reboot_due("daily", last, *t, local_hour(*t), true)).unwrap();
            assert!((0..60).contains(&(first - next)), "last {back} s ago: page says {next}, the scheduler runs at {first}");
        }
    }

    /// P-B12: next_reboot agrees with a minute-by-minute run of reboot_due in
    /// every time zone from UTC-12 to UTC+14, including no first run time yet
    /// and a last run recorded under a clock that was ahead.
    #[test]
    fn next_reboot_matches_the_scheduler_in_every_time_zone() {
        let day = 86_400;
        let t0 = 1_800_000_000 - 1_800_000_000 % day; // midnight UTC
        let hour_at = |t: i64, off: i64| ((t + off).rem_euclid(day) / 3600) as u32;
        // A fixed table (UTC): last at 04:00, now 12:00 the next day → 03:00 the day after.
        assert_eq!(next_reboot(Some(day), t0 + 4 * 3600, t0 + day + 12 * 3600, 0), Some(t0 + 2 * day + 3 * 3600));
        // Inside the window and due: now.
        assert_eq!(next_reboot(Some(day), t0 + 4 * 3600, t0 + day + 3 * 3600 + 60, 0), Some(t0 + day + 3 * 3600 + 60));
        // Up to 3 h early: last at 04:30, the next one at 03:00 the next night (not 04:30).
        assert_eq!(next_reboot(Some(day), t0 + 4 * 3600 + 1800, t0 + 10 * 3600, 0), Some(t0 + day + 3 * 3600));
        // No first run time: a full period from now (as the scheduler sets it).
        assert_eq!(next_reboot(Some(day), 0, t0 + 12 * 3600, 0), Some(t0 + 2 * day + 3 * 3600));
        // Clock ahead then (last a year ahead): the next quiet hours.
        assert_eq!(next_reboot(Some(day), t0 + 365 * day, t0 + 12 * 3600, 0), Some(t0 + day + 3 * 3600));
        assert_eq!(next_reboot(None, t0, t0, 0), None, "off");
        // UTC+2: 03:00 local is 01:00 UTC.
        assert_eq!(next_reboot(Some(day), t0 + 4 * 3600, t0 + day + 12 * 3600, 2 * 3600), Some(t0 + 2 * day + 3600));
        for off_h in -12..=14 {
            let off = off_h * 3600;
            for every in ["daily", "weekly"] {
                let p = period_secs(every);
                for (last_from_now, now_shift) in [(0, 0), (-3600, 7), (-20 * 3600, 13), (-26 * 3600, 2), (-8 * day, 5), (300 * day, 11)] {
                    let now = t0 + now_shift * 3600 + 17 * 60;
                    let last = if last_from_now == 0 { 0 } else { now + last_from_now };
                    let next = next_reboot(p, last, now, off).unwrap();
                    // The scheduler gives a job without a first run time one now.
                    let sim_last = if last == 0 { now } else { last };
                    let first = (0..10 * 24 * 60)
                        .map(|m| now + m * 60)
                        .find(|t| reboot_due(every, sim_last, *t, hour_at(*t, off), true))
                        .unwrap_or_else(|| panic!("{every} UTC{off_h:+}: never due"));
                    assert!((0..60).contains(&(first - next)), "{every} UTC{off_h:+} last {last_from_now}: next {next}, scheduler {first}");
                    assert!(quiet_hour(hour_at(next, off)), "{every} UTC{off_h:+}: {next} is in the quiet hours");
                }
            }
        }
    }

    #[test]
    fn history_keeps_the_newest_runs() {
        let (app, _rx) = crate::tests::test_app();
        for i in 0..25 {
            record(&app, "packages", i % 2 == 0, &format!("run {i}"), 5, "schedule");
        }
        let v = view(&app, find("packages").unwrap());
        assert_eq!(v["history"].as_array().unwrap().len(), HISTORY);
        assert_eq!(v["history"][0]["result"], "run 24", "newest first");
        assert_eq!(v["result"], "run 24");
        assert_eq!(v["ok"], true);
    }
}

/// GB7: the schedules under clock jumps. Thirty days, minute by minute, of a
/// scheduler that keeps running while the wall clock jumps an hour or a day
/// either way, or a year ahead and back two days later, and is untrusted for
/// two days; restart jobs in every time zone from UTC-12 to UTC+14. Measured
/// in real time: never two runs within period - 3 h, nothing while the clock
/// is untrusted, and once it is trusted a run within period + 24 h of the
/// last run (or of trust coming back). `next_reboot` always names a moment
/// from now in the quiet hours, and now when the job is due.
#[cfg(test)]
mod clock_jumps {
    use crate::jobs::{due_at, next_reboot, period_secs, quiet_hour, reboot_due_at};
    use crate::monitor::{BackupSchedule, backup_due_at};

    const MIN: i64 = 60;
    const HOUR: i64 = 3600;
    const DAY: i64 = 86_400;
    const SPAN: i64 = 30 * DAY;
    const T0: i64 = 1_800_000_000 - 1_800_000_000 % DAY;

    /// (real time, change of the wall clock): the jump scenarios.
    fn scenarios() -> Vec<(&'static str, Vec<(i64, i64)>)> {
        vec![
            ("steady", vec![]),
            ("+1 h", vec![(5 * DAY + 7 * HOUR, HOUR)]),
            ("-1 h", vec![(5 * DAY + 7 * HOUR, -HOUR)]),
            ("+1 day", vec![(5 * DAY + 7 * HOUR, DAY)]),
            ("-1 day", vec![(5 * DAY + 7 * HOUR, -DAY)]),
            ("+1 year and back", vec![(5 * DAY + 7 * HOUR, 365 * DAY), (7 * DAY + 7 * HOUR, -365 * DAY)]),
            (
                "jumps right after runs",
                vec![(DAY + 4 * HOUR + 2 * MIN, DAY), (3 * DAY + 4 * HOUR + 2 * MIN, -DAY), (9 * DAY + 4 * HOUR + 2 * MIN, HOUR)],
            ),
        ]
    }
    const UNTRUSTED: std::ops::Range<i64> = 12 * DAY..14 * DAY;

    /// Runs (real time) of a job decided by `due(last, now, hour, trusted, mono)`.
    fn simulate(jumps: &[(i64, i64)], off: i64, start_last: i64, due: impl Fn(i64, i64, u32, bool, Option<i64>) -> bool) -> Vec<i64> {
        let (mut last, mut last_real, mut runs) = (start_last, None::<i64>, vec![]);
        for r in (0..SPAN).step_by(MIN as usize) {
            let wall = T0 + r + jumps.iter().filter(|(at, _)| *at <= r).map(|(_, d)| d).sum::<i64>();
            let hour = ((wall + off).rem_euclid(DAY) / HOUR) as u32;
            let trusted = !UNTRUSTED.contains(&r);
            if due(last, wall, hour, trusted, last_real.map(|l| r - l)) {
                runs.push(r);
                last = wall;
                last_real = Some(r);
            }
        }
        runs
    }

    fn check(what: &str, runs: &[i64], p: i64, early: i64, slack: i64) {
        let hours: Vec<i64> = runs.iter().map(|r| r / HOUR).collect();
        assert!(!runs.is_empty(), "{what}: never ran");
        for w in runs.windows(2) {
            assert!(w[1] - w[0] >= p - early, "{what}: two runs {} min apart (run hours {hours:?})", (w[1] - w[0]) / MIN);
        }
        assert!(runs.iter().all(|r| !UNTRUSTED.contains(r)), "{what}: ran while the clock was untrusted (run hours {hours:?})");
        // Each gap, counted from the run before it or from trust coming back.
        let mut prev = 0;
        for &next in runs.iter().chain(std::iter::once(&SPAN)) {
            let from = if prev < UNTRUSTED.end && next > UNTRUSTED.start { prev.max(UNTRUSTED.end) } else { prev };
            assert!(
                next - from <= p + slack,
                "{what}: {} h without a run from hour {} (run hours {hours:?})",
                (next - from) / HOUR,
                from / HOUR
            );
            prev = next;
        }
    }

    #[test]
    fn owned_jobs_under_clock_jumps() {
        for every in ["hourly", "daily", "weekly"] {
            let p = period_secs(every).unwrap();
            for (name, jumps) in scenarios() {
                let runs = simulate(&jumps, 0, T0 - p / 2, |last, now, _, trusted, mono| due_at(every, last, now, trusted, mono));
                check(&format!("{every} {name}"), &runs, p, 0, DAY);
            }
        }
    }

    #[test]
    fn scheduled_backups_under_clock_jumps() {
        for every in ["daily", "weekly"] {
            let s = BackupSchedule { every: every.into(), dir: "/media/usb".into(), keep: 7 };
            let p = s.period_secs().unwrap();
            for (name, jumps) in scenarios() {
                let runs = simulate(&jumps, 0, T0 - p / 2, |last, now, _, trusted, mono| backup_due_at(&s, last, now, trusted, mono));
                check(&format!("backup {every} {name}"), &runs, p, 0, DAY);
            }
        }
    }

    #[test]
    fn restart_jobs_under_clock_jumps_in_every_time_zone() {
        for off in (-12..=14).map(|h| h * HOUR) {
            for every in ["daily", "weekly"] {
                let p = period_secs(every).unwrap();
                for (name, jumps) in scenarios() {
                    let what = format!("restart {every} UTC{:+} {name}", off / HOUR);
                    let runs = simulate(&jumps, off, T0 - p / 2, |last, now, hour, trusted, mono| {
                        let due = reboot_due_at(every, last, now, hour, trusted, mono);
                        if trusted && mono.is_none() {
                            // What the Jobs page shows agrees with the scheduler.
                            let next = next_reboot(Some(p), last, now, off).unwrap();
                            assert!(
                                next >= now && quiet_hour(((next + off).rem_euclid(DAY) / HOUR) as u32),
                                "{what}: next {next} at {now}"
                            );
                            assert_eq!(due, next == now, "{what}: due {due} but next {next} at {now}");
                        }
                        due
                    });
                    check(&what, &runs, p, 3 * HOUR, DAY);
                }
            }
        }
    }

    /// A time in the quiet hours here, at least a day after `T0`.
    fn quiet_now() -> i64 {
        (0..48).map(|h| T0 + 2 * DAY + h * HOUR).find(|t| quiet_hour(crate::jobs::local_hour(*t))).unwrap()
    }

    /// Re-audit: a scheduled restart waits while the root helper still installs
    /// an update or runs a Lynis scan, long after the job that started it ended.
    #[tokio::test]
    async fn a_scheduled_restart_waits_for_the_work_of_the_helper() {
        use crate::jobs::tick;
        use std::sync::{Arc, Mutex};
        for busy in [serde_json::json!({ "busy": true }), serde_json::json!({ "busy": false, "work": ["lynis_scan"] })] {
            let answer = busy.clone();
            let n = crate::tests::FakeNetd::start("reboot-wait", move |r| {
                crate::netctl::NetdResponse::ok(if r["cmd"] == "update_status" { answer.clone() } else { serde_json::json!({}) })
            });
            let (app, _rx, _d) = crate::tests::test_app_netd("reboot-wait", &n);
            let now = quiet_now();
            app.db.set_setting("job.reboot_daily.every", "daily").unwrap();
            // Only the restart is due.
            for j in crate::jobs::JOBS {
                let last = if j.id == "reboot_daily" { now - DAY } else { now };
                app.db.set_setting(&format!("job.{}.last", j.id), &last.to_string()).unwrap();
            }
            // Other tests' jobs share the list of running jobs: look a few times.
            for _ in 0..20 {
                let started: Arc<Mutex<Vec<&'static str>>> = Arc::default();
                let s = started.clone();
                for h in tick(&app, now, true, move |id| {
                    let s = s.clone();
                    async move { s.lock().unwrap().push(id) }
                })
                .await
                {
                    h.await.unwrap();
                }
                assert!(!started.lock().unwrap().contains(&"reboot_daily"), "restarted during {busy}");
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            assert!(crate::jobs::restart_waits_for(&app).await.is_some());
            assert_eq!(
                app.db.setting(&format!("job.{}.last", "reboot_daily")).unwrap().unwrap(),
                (now - DAY).to_string(),
                "waiting is no run"
            );
        }
        // Idle: the restart starts (other tests' backups and jobs may delay it).
        let n = crate::tests::FakeNetd::start("reboot-idle", |_| {
            crate::netctl::NetdResponse::ok(serde_json::json!({ "busy": false, "work": [] }))
        });
        let (app, _rx, _d) = crate::tests::test_app_netd("reboot-idle", &n);
        let now = quiet_now();
        app.db.set_setting("job.reboot_daily.every", "daily").unwrap();
        for j in crate::jobs::JOBS {
            let last = if j.id == "reboot_daily" { now - DAY } else { now };
            app.db.set_setting(&format!("job.{}.last", j.id), &last.to_string()).unwrap();
        }
        let mut ran = false;
        for _ in 0..2000 {
            // Another test can have started this job: then it is not due for a day.
            if let Some(m) = super::STARTED.lock().unwrap().as_mut() {
                m.remove("reboot_daily");
            }
            for h in tick(&app, now, true, |_| async {}).await {
                h.await.unwrap();
                ran = true;
            }
            if ran {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert!(ran, "nothing runs: the restart starts");
        // A helper that refuses to answer: wait, it may be at work.
        let n = crate::tests::FakeNetd::start("reboot-mute", |_| crate::netctl::NetdResponse::err("no"));
        let (app, _rx, _d) = crate::tests::test_app_netd("reboot-mute", &n);
        assert!(crate::jobs::restart_waits_for(&app).await.is_some());
    }

    /// 1.2.0 audit: a slow job (a package check on a Pi Zero W) does not
    /// delay another job that is due at the same time: each runs in its own
    /// task. Here the first job waits until the test lets it go, which is
    /// only after every other due job has started.
    #[tokio::test]
    async fn a_slow_job_does_not_delay_another_due_job() {
        use crate::jobs::tick;
        use std::sync::{Arc, Mutex};
        use std::time::Duration;
        let (app, _rx) = crate::tests::test_app();
        let started: Arc<Mutex<Vec<&'static str>>> = Arc::default();
        let gate = Arc::new(tokio::sync::Notify::new());
        let (s, g) = (started.clone(), gate.clone());
        let looked = tokio::time::timeout(
            Duration::from_secs(5),
            tick(&app, 1_800_000_000, true, move |id| {
                let (s, g) = (s.clone(), g.clone());
                async move {
                    let first = {
                        let mut v = s.lock().unwrap();
                        v.push(id);
                        v.len() == 1
                    };
                    if first {
                        g.notified().await;
                    }
                }
            }),
        )
        .await;
        let handles = looked.expect("the scheduler waited for the slow job");
        // Every due job is running while the first one still waits.
        let mut tries = 0;
        while started.lock().unwrap().len() < 2 && tries < 100 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            tries += 1;
        }
        let v = started.lock().unwrap().clone();
        assert!(v.len() >= 2, "two jobs are due on a new device: {v:?}");
        gate.notify_one();
        for h in handles {
            h.await.unwrap();
        }
    }
}
