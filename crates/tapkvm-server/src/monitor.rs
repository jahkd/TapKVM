//! Background health monitors and schedules:
//! * clock sanity (G2): log when the wall clock is wrong / unsynchronised,
//! * power and throttling (Pi firmware flags): "power problem: …" warnings,
//!   which are alert-worthy (G8),
//! * scheduled backups (G9): via netd into a directory (ideally USB storage).

use crate::app::App;
use crate::netctl::NetdRequest;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tracing::{error, info, warn};

/// Clock: first report after 2 min (normal NTP sync takes seconds), then on change.
pub async fn clock(_app: Arc<App>) {
    tokio::time::sleep(Duration::from_secs(120)).await;
    let mut last: Option<bool> = None;
    loop {
        let c = crate::clock::status_for(&_app.clock);
        let bad = c.warning.is_some();
        if last != Some(bad) {
            match &c.warning {
                Some(w) => warn!("clock: {w}"),
                None if last.is_some() => info!("clock synchronised"),
                None => {}
            }
            last = Some(bad);
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

/// Current-state throttling flags ("… now") from the decoded list.
pub fn current_power_flags(flags: &[String]) -> Vec<String> {
    flags.iter().filter(|f| f.ends_with(" now")).cloned().collect()
}

/// Power / thermal throttling on a Pi: warn when it starts, info when it ends.
pub async fn power(app: Arc<App>) {
    let mut last: Vec<String> = vec![];
    loop {
        let s = crate::sysinfo::collect(&app.cfg.network.wifi_iface).await;
        if s.throttled.is_none() {
            return; // not a Pi (no vcgencmd): nothing to watch
        }
        let now = current_power_flags(&s.throttled_flags);
        if now != last {
            if now.is_empty() {
                info!("power problem cleared");
            } else {
                warn!("power problem: {}. Use a 5.1 V / 2.5 A supply and a short, thick cable (docs/SETUP.md § Power)", now.join(", "));
            }
            last = now;
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

// ------------------------------------------------------------- backups (G9)

#[derive(Debug, Clone, PartialEq)]
pub struct BackupSchedule {
    /// `off`, `daily` or `weekly`.
    pub every: String,
    pub dir: String,
    pub keep: usize,
}

impl BackupSchedule {
    pub fn load(app: &App) -> Self {
        let g = |k: &str| app.db.setting(&format!("backup.{k}")).ok().flatten().unwrap_or_default();
        Self {
            every: Some(g("schedule")).filter(|s| s == "daily" || s == "weekly").unwrap_or_else(|| "off".into()),
            dir: g("dir"),
            keep: g("keep").parse().ok().filter(|k| (1..=100).contains(k)).unwrap_or(7),
        }
    }

    pub fn period_secs(&self) -> Option<i64> {
        match self.every.as_str() {
            "daily" => Some(86_400),
            "weekly" => Some(7 * 86_400),
            _ => None,
        }
    }
}

/// When the last scheduled backup was made (0: never), P-B11: a backup made
/// by hand doesn't move the next scheduled one. A database from before this
/// key has only `backup.last`, which then stands in.
pub fn last_scheduled(app: &App) -> i64 {
    let num = |k: &str| app.db.setting(k).ok().flatten().and_then(|v| v.parse::<i64>().ok());
    num("backup.last_scheduled").or_else(|| num("backup.last")).unwrap_or(0)
}

/// Is a scheduled backup due? `last` = unix time of the last success (0 = never).
pub fn backup_due(s: &BackupSchedule, last: i64, now: i64) -> bool {
    match s.period_secs() {
        // `last` in the future = the clock was wrong (ahead) then: due now.
        Some(p) if !s.dir.is_empty() => (now - last >= p || last > now + 3600) && now >= crate::clock::EARLIEST_SANE,
        _ => false,
    }
}

/// [`backup_due`] for the backup loop (GB7): nothing while the clock is not
/// trusted, and when this process made the last scheduled backup, `mono`
/// (seconds since, by the monotonic clock) decides, whatever the wall clock did.
pub fn backup_due_at(s: &BackupSchedule, last: i64, now: i64, trusted: bool, mono: Option<i64>) -> bool {
    match (s.period_secs(), mono) {
        _ if !trusted => false,
        (Some(p), Some(m)) if !s.dir.is_empty() => m >= p,
        _ => backup_due(s, last, now),
    }
}

/// The backup folder: the one chosen on the page, or this device's own
/// storage (`<data_dir>/storage/tapkvm/backups`) until one is chosen. Created
/// for TapKVM if missing.
pub async fn backup_dir(app: &App) -> Result<String, String> {
    let s = BackupSchedule::load(app);
    let dir = if s.dir.is_empty() {
        crate::storage_locations::internal_root(&app.cfg.server.data_dir).join("tapkvm/backups").to_string_lossy().into_owned()
    } else {
        s.dir
    };
    crate::api::hardware::prepare_storage_dir(app, &dir).await.map_err(|e| e.message().to_string())?;
    Ok(dir)
}

/// A backup being made in the background: (kind, started).
static RUNNING: std::sync::Mutex<Option<(String, i64)>> = std::sync::Mutex::new(None);

pub fn backup_running() -> Option<(String, i64)> {
    RUNNING.lock().ok().and_then(|r| r.clone())
}

/// Make one encrypted backup now (D107): `scheduled` (old scheduled ones are
/// pruned) or `manual` (kept until deleted). One at a time.
pub async fn backup_now(app: &App, kind: &str) -> Result<Value, String> {
    {
        let mut r = RUNNING.lock().map_err(|_| "busy".to_string())?;
        if let Some((k, _)) = r.as_ref() {
            return Err(format!("a {k} backup is being made already"));
        }
        *r = Some((kind.to_string(), crate::db::unix_now()));
    }
    let res = backup_once(app, kind).await;
    // Only a backup that was made starts a new period.
    if kind == "scheduled" && res.is_ok() {
        crate::jobs::note_start("backup");
    }
    if let Ok(mut r) = RUNNING.lock() {
        *r = None;
    }
    res
}

async fn backup_once(app: &App, kind: &str) -> Result<Value, String> {
    // Every failure (folder, snapshot, helper) ends up in the status the page shows.
    async {
        let s = BackupSchedule::load(app);
        let dir = backup_dir(app).await?;
        let snap = crate::app::runtime_dir().join(format!("{kind}-backup.db"));
        app.db.snapshot_to(&snap).map_err(|e| e.to_string())?;
        let r = app
            .netd
            .request(&NetdRequest::BackupToDir { db_snapshot: snap.to_string_lossy().into_owned(), dir, keep: s.keep, kind: kind.into() })
            .await;
        let _ = std::fs::remove_file(&snap);
        match r {
            Ok(r) if r.ok => {
                let now = crate::db::unix_now().to_string();
                let _ = app.db.set_setting("backup.last", &now);
                if kind == "scheduled" {
                    let _ = app.db.set_setting("backup.last_scheduled", &now);
                }
                let _ = app.db.set_setting("backup.last_error", "");
                if kind == "scheduled" {
                    let _ = app.db.set_setting("backup.last_audited_error", "");
                    let what = format!("{}{}", r.data["name"].as_str().unwrap_or("?"), pruned_names(&r.data, s.keep));
                    let stuck = names(&r.data, "not_removed").len();
                    if stuck > 0 {
                        warn!("{stuck} old scheduled backup(s) could not be deleted, so the backup folder grows");
                    }
                    let _ = app.db.audit("system", "", "backup.created", &what, "ok");
                }
                info!("{kind} backup written to {} ({} bytes)", r.data["path"].as_str().unwrap_or("?"), r.data["size"]);
                Ok(r.data)
            }
            Ok(r) => Err(r.error.unwrap_or_else(|| "backup failed".into())),
            Err(e) => Err(e.to_string()),
        }
    }
    .await
    .inspect_err(|e| {
        let before = app.db.setting("backup.last_error").ok().flatten();
        let _ = app.db.set_setting("backup.last_error", e);
        // Tried again about every hour: the same failure sends one alert (an error does).
        if before.as_deref() == Some(e.as_str()) {
            warn!("{kind} backup failed: {e}");
        } else {
            error!("{kind} backup failed: {e}");
        }
        // Audited once for each reason too. A backup by hand has its own entry, and it
        // also writes `last_error`, so the schedule remembers what it audited itself.
        const AUDITED: &str = "backup.last_audited_error";
        if kind == "scheduled"
            && app.db.setting(AUDITED).ok().flatten().as_deref() != Some(e.as_str())
            && app.db.audit("system", "", "backup.created", e, "failed").is_ok()
        {
            let _ = app.db.set_setting(AUDITED, e);
        }
    })
}

/// The old backups in `made`: "removed", or "not_removed" when the delete failed.
fn names<'a>(made: &'a Value, list: &str) -> Vec<&'a str> {
    made[list].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

/// For the audit entry: the old scheduled backups that this run deleted or could
/// not delete, by name. A long list is cut: the names are in the order of their age.
fn pruned_names(made: &Value, keep: usize) -> String {
    const MOST: usize = 20;
    let part = |list: &str, what: &str, kept: &str| {
        let all = names(made, list);
        let (Some(last), n) = (all.last(), all.len()) else { return String::new() };
        let names = if n <= MOST { all.join(", ") } else { format!("{} and {} more, up to {last}", all[..MOST].join(", "), n - MOST) };
        format!(". {what} {n} old scheduled backup(s){kept}: {names}")
    };
    part("removed", "Deleted", &format!(" (keep {keep})")) + &part("not_removed", "Could not delete", "")
}

/// What the Jobs page says about a scheduled backup.
pub fn backup_text(made: &Value) -> String {
    let at = made["path"].as_str().or(made["name"].as_str()).unwrap_or("the archive");
    let mut text = format!("saved {at}");
    for (list, what) in [("removed", "deleted"), ("not_removed", "could not be deleted")] {
        let n = names(made, list).len();
        if n > 0 {
            text += &format!(", {n} old backup(s) {what}");
        }
    }
    text
}

/// Backup status for the dashboard (includes the "download reminder").
pub fn backup_status(app: &App) -> Value {
    let s = BackupSchedule::load(app);
    let num = |k: &str| app.db.setting(k).ok().flatten().and_then(|v| v.parse::<i64>().ok());
    let last = num("backup.last");
    let last_download = num("backup.last_download");
    let now = crate::db::unix_now();
    let newest = last.max(last_download);
    let reminder = s.period_secs().is_none() && newest.is_none_or(|t| now - t > 30 * 86_400);
    json!({
        "schedule": s.every, "dir": s.dir, "keep": s.keep,
        "last": last, "last_scheduled": num("backup.last_scheduled").or(last), "last_download": last_download,
        "last_error": app.db.setting("backup.last_error").ok().flatten().filter(|e| !e.is_empty()),
        "reminder": reminder,
    })
}

pub async fn backups(app: Arc<App>) {
    tokio::time::sleep(Duration::from_secs(300)).await; // let the box settle after boot
    loop {
        let s = BackupSchedule::load(&app);
        let last = last_scheduled(&app);
        let failed_recently = app.db.setting("backup.last_error").ok().flatten().is_some_and(|e| !e.is_empty());
        let now = crate::db::unix_now();
        if backup_due_at(&s, last, now, app.clock.trusted(now), crate::jobs::since_start("backup")) && app.netd.enabled() {
            // The device is about to restart: a backup now would be cut off.
            if ["reboot_daily", "reboot_weekly"].iter().any(|j| crate::jobs::is_running(j)) {
                tokio::time::sleep(Duration::from_secs(60)).await;
                continue;
            }
            let t = std::time::Instant::now();
            let r = backup_now(&app, "scheduled").await;
            let ms = t.elapsed().as_millis() as u64;
            match &r {
                Ok(v) => crate::jobs::record(&app, "backup", true, &backup_text(v), ms, "schedule"),
                Err(e) => crate::jobs::record(&app, "backup", false, e, ms, "schedule"),
            }
            if failed_recently {
                // Don't hammer a missing USB stick: wait an hour after repeated failure.
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
        }
        tokio::time::sleep(Duration::from_secs(600)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_flags() {
        let f = crate::sysinfo::decode_throttled(0x50005);
        assert_eq!(current_power_flags(&f), vec!["under-voltage now".to_string(), "throttled now".to_string()]);
        assert!(current_power_flags(&crate::sysinfo::decode_throttled(0x50000)).is_empty(), "past events only");
    }

    #[test]
    fn backup_schedule_due() {
        let now = crate::clock::EARLIEST_SANE + 10 * 86_400;
        let s = |every: &str, dir: &str| BackupSchedule { every: every.into(), dir: dir.into(), keep: 7 };
        assert!(!backup_due(&s("off", "/media/usb"), 0, now));
        assert!(!backup_due(&s("daily", ""), 0, now), "no dir");
        assert!(backup_due(&s("daily", "/media/usb"), 0, now), "never ran");
        assert!(!backup_due(&s("daily", "/media/usb"), now - 3600, now));
        assert!(backup_due(&s("daily", "/media/usb"), now - 86_400, now));
        assert!(!backup_due(&s("weekly", "/media/usb"), now - 3 * 86_400, now));
        assert!(!backup_due(&s("daily", "/media/usb"), 0, 1_000_000), "never with a wrong clock");
    }

    #[test]
    fn schedule_loads_with_defaults_and_reminder() {
        let (app, _rx) = crate::tests::test_app();
        assert_eq!(BackupSchedule::load(&app), BackupSchedule { every: "off".into(), dir: String::new(), keep: 7 });
        assert_eq!(backup_status(&app)["reminder"], true, "never backed up");
        app.db.set_setting("backup.last_download", &crate::db::unix_now().to_string()).unwrap();
        assert_eq!(backup_status(&app)["reminder"], false);
        app.db.set_setting("backup.schedule", "hourly").unwrap();
        assert_eq!(BackupSchedule::load(&app).every, "off", "unknown values are off");
    }
}
