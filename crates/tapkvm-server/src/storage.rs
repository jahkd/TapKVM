//! How often TapKVM writes to the SD card (DECISIONS.md D52).
//!
//! Everything TapKVM logs (event log, audit trail, settings, users) lives in a RAM
//! database that is saved to the card with verification (D31): periodically,
//! and soon after security-relevant changes. The Linux system log (journald) is
//! kept in RAM by default (D21) and can optionally be kept on the card.
//!
//! The admin can tune these, but only within limits that can't wear out an SD
//! card ("never too much"), and never so slowly that audit records would sit in
//! RAM for long (SOC 2: audit evidence must survive a power cut quickly).

use crate::app::App;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Periodic save of the RAM database, minutes: default, minimum, maximum.
pub const FLUSH_MIN_DEFAULT: u32 = 10;
pub const FLUSH_MIN_RANGE: (u32, u32) = (5, 60);
/// Delay before saving after a security change (users, permissions, audit), seconds.
/// The upper limit is short on purpose: audit records should reach the card fast.
pub const SECURITY_FLUSH_DEFAULT: u32 = 10;
pub const SECURITY_FLUSH_RANGE: (u32, u32) = (10, 120);
/// journald `SyncIntervalSec` when the system log is kept on the card, minutes.
pub const JOURNAL_SYNC_DEFAULT: u32 = 15;
pub const JOURNAL_SYNC_RANGE: (u32, u32) = (5, 60);
/// Size cap for the system log on the card, MB.
pub const JOURNAL_MAX_DEFAULT: u32 = 64;
pub const JOURNAL_MAX_RANGE: (u32, u32) = (16, 256);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageSettings {
    pub flush_minutes: u32,
    pub security_flush_seconds: u32,
    /// Keep the Linux system log on the SD card (survives reboots) instead of RAM.
    pub journal_on_sd: bool,
    pub journal_sync_minutes: u32,
    pub journal_max_mb: u32,
}

impl Default for StorageSettings {
    fn default() -> Self {
        Self {
            flush_minutes: FLUSH_MIN_DEFAULT,
            security_flush_seconds: SECURITY_FLUSH_DEFAULT,
            journal_on_sd: false,
            journal_sync_minutes: JOURNAL_SYNC_DEFAULT,
            journal_max_mb: JOURNAL_MAX_DEFAULT,
        }
    }
}

fn in_range(v: u32, (lo, hi): (u32, u32), what: &str, unit: &str) -> Result<u32, String> {
    if (lo..=hi).contains(&v) { Ok(v) } else { Err(format!("{what} must be {lo}–{hi} {unit}")) }
}

impl StorageSettings {
    /// Settings as stored; values outside the limits (an old or hand-edited
    /// database) are clamped back into them.
    pub fn load(app: &App) -> Self {
        // D93: automatic mode follows the hardware, re-checked at every start.
        if crate::hwprofile::auto(app) {
            return crate::hwprofile::recommend(crate::hwprofile::current());
        }
        Self::load_manual(app)
    }

    /// What the owner set by hand (used when automatic mode is off).
    pub fn load_manual(app: &App) -> Self {
        let clamp = |v: u32, (lo, hi): (u32, u32)| v.clamp(lo, hi);
        Self {
            flush_minutes: clamp(app.setting_u32("storage.flush_minutes", FLUSH_MIN_DEFAULT), FLUSH_MIN_RANGE),
            security_flush_seconds: clamp(app.setting_u32("storage.security_flush_seconds", SECURITY_FLUSH_DEFAULT), SECURITY_FLUSH_RANGE),
            journal_on_sd: app.setting_bool("storage.journal_on_sd", false),
            journal_sync_minutes: clamp(app.setting_u32("storage.journal_sync_minutes", JOURNAL_SYNC_DEFAULT), JOURNAL_SYNC_RANGE),
            journal_max_mb: clamp(app.setting_u32("storage.journal_max_mb", JOURNAL_MAX_DEFAULT), JOURNAL_MAX_RANGE),
        }
    }

    /// Reject anything outside the limits (the admin page shows the message).
    pub fn validate(&self) -> Result<(), String> {
        in_range(self.flush_minutes, FLUSH_MIN_RANGE, "Database save interval", "minutes")?;
        in_range(self.security_flush_seconds, SECURITY_FLUSH_RANGE, "Save after a security change", "seconds")?;
        in_range(self.journal_sync_minutes, JOURNAL_SYNC_RANGE, "System log write interval", "minutes")?;
        in_range(self.journal_max_mb, JOURNAL_MAX_RANGE, "System log size", "MB")?;
        Ok(())
    }

    pub fn save(&self, app: &App) -> anyhow::Result<()> {
        app.db.set_setting("storage.flush_minutes", &self.flush_minutes.to_string())?;
        app.db.set_setting("storage.security_flush_seconds", &self.security_flush_seconds.to_string())?;
        app.db.set_setting("storage.journal_on_sd", if self.journal_on_sd { "1" } else { "0" })?;
        app.db.set_setting("storage.journal_sync_minutes", &self.journal_sync_minutes.to_string())?;
        app.db.set_setting("storage.journal_max_mb", &self.journal_max_mb.to_string())?;
        Ok(())
    }
}

/// Rough SD-card writes per day, for the admin page. `db_bytes` is the size of
/// the database file; each save rewrites it (plus a verification read).
/// `security_changes_per_day` is an estimate of how many quick saves happen.
pub fn estimate(s: &StorageSettings, db_bytes: u64, security_changes_per_day: u64) -> Value {
    let periodic = (24 * 60 / s.flush_minutes) as u64;
    let saves = periodic + security_changes_per_day;
    let db_mb_day = saves * db_bytes / 1_000_000;
    // The system log writes what it gathered, at most once per interval.
    let journal_syncs = if s.journal_on_sd { (24 * 60 / s.journal_sync_minutes) as u64 } else { 0 };
    json!({
        "db_saves_per_day": saves,
        "db_mb_per_day": db_mb_day,
        "journal_syncs_per_day": journal_syncs,
        // Typical SD cards survive tens of terabytes of writes; this many MB a day
        // is well inside that for years. Shown so the admin can compare choices.
        "note": "Each database save rewrites the whole file, then reads it back to verify it.",
    })
}

#[cfg(unix)]
/// The journald drop-in netd writes for these settings. Named so it sorts after
/// the installer's `tapkvm-volatile.conf` and therefore wins (journald reads
/// drop-ins in order; later files override earlier ones).
pub const JOURNAL_DROPIN: &str = "/etc/systemd/journald.conf.d/tapkvm-zz-storage.conf";

#[cfg(unix)]
pub fn journal_dropin(on_sd: bool, sync_minutes: u32, max_mb: u32) -> String {
    if on_sd {
        format!(
            "# Written by TapKVM (Settings → Device → Storage, DECISIONS.md D52). Do not edit: the admin page rewrites it.\n\
             [Journal]\nStorage=persistent\nSyncIntervalSec={}m\nSystemMaxUse={}M\nRuntimeMaxUse=32M\n",
            sync_minutes.clamp(JOURNAL_SYNC_RANGE.0, JOURNAL_SYNC_RANGE.1),
            max_mb.clamp(JOURNAL_MAX_RANGE.0, JOURNAL_MAX_RANGE.1)
        )
    } else {
        "# Written by TapKVM (Settings → Device → Storage, DECISIONS.md D52). System log kept in RAM.\n[Journal]\nStorage=volatile\nRuntimeMaxUse=32M\n"
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_enforced() {
        assert!(StorageSettings::default().validate().is_ok());
        for bad in [
            StorageSettings { flush_minutes: 1, ..Default::default() },
            StorageSettings { flush_minutes: 61, ..Default::default() },
            StorageSettings { security_flush_seconds: 5, ..Default::default() },
            StorageSettings { security_flush_seconds: 600, ..Default::default() },
            StorageSettings { journal_sync_minutes: 1, ..Default::default() },
            StorageSettings { journal_max_mb: 4096, ..Default::default() },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn estimate_counts_saves() {
        let s = StorageSettings::default();
        let e = estimate(&s, 2_000_000, 20);
        assert_eq!(e["db_saves_per_day"], 144 + 20);
        assert_eq!(e["db_mb_per_day"], 328);
        assert_eq!(e["journal_syncs_per_day"], 0);
        let e = estimate(&StorageSettings { journal_on_sd: true, ..s }, 2_000_000, 0);
        assert_eq!(e["journal_syncs_per_day"], 96);
    }

    #[test]
    fn journal_dropin_is_clamped_and_overrides_the_installer() {
        let t = journal_dropin(true, 1, 100_000);
        assert!(t.contains("Storage=persistent") && t.contains("SyncIntervalSec=5m") && t.contains("SystemMaxUse=256M"), "{t}");
        assert!(journal_dropin(false, 15, 64).contains("Storage=volatile"));
        assert!("tapkvm-zz-storage.conf" > "tapkvm-volatile.conf", "sorts after the installer's file");
    }
}
