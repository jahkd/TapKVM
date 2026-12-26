//! Restoring a backup made by another TapKVM version (D92).
//!
//! Every start stamps the database with the running version and the settings
//! this version knows (`meta.version`, `meta.known_keys`), so a backup carries
//! both. Then:
//! - **A newer backup** (made by a later TapKVM) is refused by the root helper
//!   before anything is replaced: update TapKVM first, then restore.
//! - **An older backup:** settings of features added since the backup was made
//!   aren't in it. Their current values are carried over from the database
//!   being replaced (it is kept as `tapkvm.db.before-restore` for the audit
//!   carry-over). A value that doesn't validate any more stays at its default.
//!   Settings the backup's version did know keep the backup's value, also when
//!   that is "not set" (= default): restoring means going back.
//!   A backup from before this stamp existed has no list; then nothing is
//!   carried over and the audit trail names the settings that differ.
//! - **The system follows:** after any restore the server re-applies what
//!   lives outside its database (network-share mounts, the journal setting; the
//!   firewall and the USB device reconcile by themselves), so the system
//!   doesn't keep state the restored settings no longer describe.

use std::collections::BTreeSet;
use std::path::Path;

pub const KEY_VERSION: &str = "meta.version";
pub const KEY_KNOWN: &str = "meta.known_keys";

/// Settings kept outside the schema (lists stored as JSON): they belong to a
/// feature like any other setting.
const EXTRA_KEYS: &[&str] = &["shares.list", "firewall.rules", "kvm.macros"];

/// Settings that describe this database, not a feature: never carried over.
fn internal(k: &str) -> bool {
    k.starts_with("meta.")
        || matches!(
            k,
            "video.edid_fallback"
                | "audit.anchor"
                | "audit.anchor_ts"
                | "backup.last"
                | "backup.last_scheduled"
                | "backup.last_download"
                | "backup.last_error"
                | "backup.last_audited_error"
                | "clock.last_good"
                | "health.probe"
                | "hw.last"
                | "hw.last_board"
                | "hw.last_device"
                | "network.last_hostname"
                | "network.last_addresses"
                | "power.pins_board"
                | "prune.basis"
        )
}

/// The settings this version knows: the schema, the extra lists, and whatever
/// is stored (a key that exists was known to whoever wrote it).
pub fn known_keys(stored: &[(String, String)]) -> BTreeSet<String> {
    let mut s: BTreeSet<String> = crate::config_schema::SCHEMA.iter().map(|k| k.key.to_string()).collect();
    s.extend(EXTRA_KEYS.iter().map(|k| k.to_string()));
    s.extend(stored.iter().map(|(k, _)| k.clone()).filter(|k| !internal(k)));
    s
}

/// Write the stamp (quietly: it is saved with the next flush).
pub fn stamp(db: &crate::db::Db) -> anyhow::Result<()> {
    let stored = db.all_settings()?;
    let known: Vec<String> = known_keys(&stored).into_iter().collect();
    db.set_setting_quiet(KEY_VERSION, env!("CARGO_PKG_VERSION"))?;
    db.set_setting_quiet(KEY_KNOWN, &serde_json::to_string(&known)?)?;
    Ok(())
}

/// Is a backup made by `backup_version` newer than this TapKVM?
pub fn is_newer(backup_version: &str) -> bool {
    crate::update::version_key(backup_version) > crate::update::version_key(env!("CARGO_PKG_VERSION"))
}

/// Checks a value against the schema (`None`: a key outside the schema).
pub type Validate = dyn Fn(&str, &str) -> Option<Result<String, String>>;

#[derive(Debug, Default, PartialEq)]
pub struct Merge {
    /// Carried over from the database being replaced: (key, value).
    pub carried: Vec<(String, String)>,
    /// Newer settings whose value doesn't validate any more: at default.
    pub defaulted: Vec<String>,
    /// Backup without a known-keys list: settings that differ from before the
    /// restore (the backup's value, or the default, applies).
    pub unknown_era: Vec<String>,
}

/// Which settings of the replaced database to carry into the restored one.
/// `known`: the restored database's list (`None`: made before the stamp).
pub fn plan(known: Option<&BTreeSet<String>>, restored: &[(String, String)], before: &[(String, String)], validate: &Validate) -> Merge {
    let mut m = Merge::default();
    let has = |k: &str| restored.iter().any(|(r, _)| r == k);
    for (k, v) in before.iter().filter(|(k, _)| !internal(k)) {
        match known {
            Some(known) if !known.contains(k) && !has(k) => match validate(k, v) {
                Some(Ok(v)) => m.carried.push((k.clone(), v)),
                Some(Err(_)) => m.defaulted.push(k.clone()),
                None => m.carried.push((k.clone(), v.clone())),
            },
            Some(_) => {}
            None => {
                if restored.iter().find(|(r, _)| r == k).map(|(_, rv)| rv) != Some(v) {
                    m.unknown_era.push(k.clone());
                }
            }
        }
    }
    m
}

/// At start after a restore: [`merge_after_restore`] with the replaced database. Without
/// one that can be read, nobody knows whether the page was open: it is closed (D188).
/// Power pins that can be of another board wait for a confirmation (D193).
pub fn after_restore(db: &crate::db::Db, replaced: Option<&Path>) {
    let merged = match replaced.map(|r| merge_after_restore(db, r)) {
        Some(Ok(_)) => true,
        Some(Err(e)) => {
            tracing::error!("could not carry newer settings over after the restore: {e}");
            false
        }
        None => false,
    };
    crate::power::restored(db);
    // The backup can hold a failure of the time when it was made. The same failure
    // here is a new one, for the audit trail and the alerts.
    for k in ["backup.last_error", "backup.last_audited_error"] {
        let _ = db.delete_setting(k);
    }
    // An accepted board limit without a board, from a backup that does not name
    // its board either: it can be of another one, so it is asked again.
    let limit = crate::risk::key(crate::risk::VIDEO_BOARD_LIMIT, None);
    let has = |k: &str| db.setting(k).ok().flatten().is_some_and(|v| !v.is_empty());
    if has(&limit) && !has(crate::boxid::KEY_BOARD) && db.delete_setting(&limit).is_ok() {
        let what = format!("{} (the backup does not name its board)", crate::risk::VIDEO_BOARD_LIMIT);
        let _ = db.audit("system", "", "risk.reset", &what, "ok");
    }
    let page = crate::tunnel::KEY_ADMIN_PAGE;
    if !merged && db.setting(page).ok().flatten().is_some_and(|v| v != "0") {
        if let Err(e) = db.set_setting(page, "0") {
            tracing::error!("could not close the admin page over the internet: {e}");
        }
        let _ = db.audit("system", "", "restore.merge", "The admin page over the internet stays off", "ok");
    }
}

/// At start after a restore: carry newer settings over from `replaced`, and
/// say what happened in the audit trail.
pub fn merge_after_restore(db: &crate::db::Db, replaced: &Path) -> anyhow::Result<Merge> {
    let old = rusqlite::Connection::open_with_flags(replaced, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let before: Vec<(String, String)> = {
        let mut st = old.prepare("SELECT key, value FROM settings")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    let restored = db.all_settings()?;
    let backup_version = db.setting(KEY_VERSION)?.unwrap_or_else(|| "unknown (older than this check)".into());
    let known: Option<BTreeSet<String>> = db.setting(KEY_KNOWN)?.and_then(|t| serde_json::from_str(&t).ok());
    let validate = |k: &str, v: &str| crate::config_schema::find(k).map(|_| crate::config_schema::validate(k, v));
    let m = plan(known.as_ref(), &restored, &before, &validate);
    for (k, v) in &m.carried {
        db.set_setting(k, v)?;
    }
    // A backup does not open the admin page to the internet (D188).
    let page = crate::tunnel::KEY_ADMIN_PAGE;
    let was_open = before.iter().any(|(k, v)| k == page && v == "1");
    let closed = !was_open && db.setting(page)?.as_deref() == Some("1");
    if closed {
        db.set_setting(page, "0")?;
    }
    // The clock never goes back (D40): keep the later of the two floors.
    let floor = |v: Option<String>| v.and_then(|t| t.parse::<u64>().ok()).unwrap_or(0);
    let old_floor = floor(before.iter().find(|(k, _)| k == "clock.last_good").map(|(_, v)| v.clone()));
    if old_floor > floor(db.setting("clock.last_good")?) {
        db.set_setting_quiet("clock.last_good", &old_floor.to_string())?;
    }
    let mut what = format!("backup made by TapKVM {backup_version}");
    if !m.carried.is_empty() {
        let keys: Vec<&str> = m.carried.iter().map(|(k, _)| k.as_str()).collect();
        what += &format!(". Kept settings newer than the backup: {}", keys.join(", "));
    }
    if !m.defaulted.is_empty() {
        what += &format!(". At their defaults (value no longer valid): {}", m.defaulted.join(", "));
    }
    if !m.unknown_era.is_empty() {
        what += &format!(". The backup has no settings list, so these are as in the backup or default: {}", m.unknown_era.join(", "));
    }
    if closed {
        what += ". The admin page over the internet stays off";
    }
    db.audit("system", "", "restore.merge", &what, "ok")?;
    Ok(m)
}

/// Bring what lives outside the database in line with it, after a restore.
pub async fn sync_system(app: &crate::app::App) {
    use crate::netctl::NetdRequest;
    if !app.netd.enabled() {
        return;
    }
    let shares = crate::api::shares_list(app);
    let names: Vec<String> = shares.iter().map(|s| s.name.clone()).collect();
    let mut notes = vec![];
    // What did not work, as `<what>: <reason>`.
    let mut failed: Vec<String> = vec![];
    match app.netd.request(&NetdRequest::SharesKeep { names: names.clone() }).await {
        Ok(r) if r.ok => {
            let gone: Vec<String> = serde_json::from_value(r.data["removed"].clone()).unwrap_or_default();
            if !gone.is_empty() {
                notes.push(format!("removed shares the backup does not have: {}", gone.join(", ")));
            }
        }
        Ok(r) => failed.push(format!("shares: {}", r.error.unwrap_or_default())),
        Err(e) => failed.push(format!("shares: {e}")),
    }
    let mut mounted = vec![];
    for s in shares {
        // Re-creates the mount from the restored settings; credentials come
        // from the restored /etc/tapkvm (password None keeps them).
        match app.netd.request(&NetdRequest::ShareSave { share: s.clone(), password: None }).await {
            Ok(r) if r.ok => mounted.push(s.name),
            Ok(r) => failed.push(format!("share {}: {}", s.name, r.error.unwrap_or_default())),
            Err(e) => failed.push(format!("share {}: {e}", s.name)),
        }
    }
    if !mounted.is_empty() {
        notes.push(format!("mounted again: {}", mounted.join(", ")));
    }
    // Hardening the restored settings say was applied (D102), put in place now.
    let ids = crate::jobs::hardening_applied(app);
    if !ids.is_empty() {
        match app.netd.request(&NetdRequest::HardeningReapply { ids }).await {
            Ok(r) if r.ok => {
                let n = r.data["reapplied"].as_array().map_or(0, |a| a.len());
                if n > 0 {
                    notes.push(format!("hardening applied again: {n} item(s)"));
                }
            }
            Ok(r) => failed.push(format!("hardening: {}", r.error.unwrap_or_default())),
            Err(e) => failed.push(format!("hardening: {e}")),
        }
    }
    let result = if failed.is_empty() { "ok" } else { "failed" };
    notes.extend(failed);
    let what = if notes.is_empty() { "system matches the restored settings".to_string() } else { notes.join(". ") };
    let _ = app.db.audit("system", "", "restore.sync", &what, result);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kv(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    /// The first good scheduled backup is made while the last failure is still
    /// noted. A restore of it must not hide the same failure on the new device.
    #[test]
    fn a_restored_backup_does_not_hide_the_next_failure() {
        for with_replaced in [false, true] {
            let d = crate::testtmp::dir("restore-failure");
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let (db, old) = (crate::db::Db::open(&d.join("new.db")).unwrap(), d.join("old.db"));
            crate::db::Db::open(&old).unwrap().flush().unwrap();
            for k in ["backup.last_error", "backup.last_audited_error"] {
                db.set_setting(k, "the share is not mounted").unwrap();
            }
            after_restore(&db, with_replaced.then_some(old.as_path()));
            for k in ["backup.last_error", "backup.last_audited_error"] {
                assert!(db.setting(k).unwrap().is_none_or(|v| v.is_empty()), "{k} is from the backup");
            }
        }
    }

    #[test]
    fn an_older_backup_keeps_newer_features_and_goes_back_on_the_rest() {
        // The backup's version knew terminal.* and kvm.*, not firewall.* or shares.
        let known: BTreeSet<String> = ["terminal.enabled", "terminal.user", "kvm.enabled"].iter().map(|s| s.to_string()).collect();
        let restored = kv(&[("terminal.enabled", "0"), ("meta.version", "0.1.0")]);
        let before = kv(&[
            ("terminal.enabled", "1"),      // known then: the backup's value wins
            ("kvm.enabled", "1"),           // known then, unset = default: stays unset
            ("firewall.enabled", "1"),      // new feature: carried
            ("shares.list", "[{\"n\":1}]"), // new, outside the schema: carried as is
            ("power.wol_mac", "not-a-mac"), // new, no longer valid: default
            ("meta.version", "0.2.0"),      // internal: never
            ("audit.anchor", "ab12"),       // belongs to the replaced chain: never
            ("audit.anchor_ts", "1000"),    // the same
        ]);
        let validate = |k: &str, v: &str| match k {
            "firewall.enabled" => Some(Ok(v.to_string())),
            "power.wol_mac" => Some(Err("bad".to_string())),
            "terminal.enabled" | "kvm.enabled" => Some(Ok(v.to_string())),
            _ => None,
        };
        let m = plan(Some(&known), &restored, &before, &validate);
        assert_eq!(m.carried, kv(&[("firewall.enabled", "1"), ("shares.list", "[{\"n\":1}]")]));
        assert_eq!(m.defaulted, vec!["power.wol_mac".to_string()]);
        assert!(m.unknown_era.is_empty());
    }

    #[test]
    fn a_backup_without_a_list_carries_nothing_and_says_what_differs() {
        let restored = kv(&[("terminal.enabled", "0")]);
        let before = kv(&[("terminal.enabled", "0"), ("firewall.enabled", "1"), ("meta.version", "0.2.0")]);
        let m = plan(None, &restored, &before, &|_, v| Some(Ok(v.to_string())));
        assert!(m.carried.is_empty());
        assert_eq!(m.unknown_era, vec!["firewall.enabled".to_string()]);
    }

    /// D188: the page over the internet is open after a restore only when it was open before.
    #[test]
    fn a_restore_never_opens_the_admin_page_to_the_internet() {
        let dir = crate::testtmp::dir("restore-page");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let key = crate::tunnel::KEY_ADMIN_PAGE;
        for (n, (was, backup, after)) in
            [(None, "1", "0"), (Some("0"), "1", "0"), (Some("1"), "1", "1"), (Some("1"), "0", "0")].into_iter().enumerate()
        {
            let old = dir.join(format!("{n}.db"));
            let now = crate::db::Db::open(&old).unwrap();
            if let Some(v) = was {
                now.set_setting(key, v).unwrap();
            }
            now.flush().unwrap();
            drop(now);
            let db = crate::db::Db::open_in_memory().unwrap();
            db.set_setting(key, backup).unwrap();
            stamp(&db).unwrap();
            merge_after_restore(&db, &old).unwrap();
            assert_eq!(db.setting(key).unwrap().as_deref(), Some(after), "before {was:?}, backup {backup}");
            let said = db.audit_list(0, None, "restore.merge").unwrap()[0].target.contains("stays off");
            assert_eq!(said, backup == "1" && after == "0");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// D193: a backup from before the board was noted, restored on a device that has its own
    /// board noted. The pins can be of another board, so they wait, with and without the old
    /// database. The notes about this device never come from the replaced database.
    #[test]
    fn pins_of_an_old_backup_wait_after_a_real_restore() {
        let dir = crate::testtmp::dir("restore-pins");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("old.db");
        let here = crate::boxid::this_board();
        let now = crate::db::Db::open(&old).unwrap();
        for (k, v) in [
            ("power.pins_board", here),
            ("hw.last_board", here),
            ("hw.last_device", "0a1b2c3d4e5f6071"),
            ("network.last_hostname", "me"),
            ("network.last_addresses", "10.0.0.2"),
        ] {
            now.set_setting(k, v).unwrap();
        }
        now.flush().unwrap();
        drop(now);
        for replaced in [Some(old.as_path()), None] {
            let db = crate::db::Db::open_in_memory().unwrap();
            db.set_setting("power.button_line", "17").unwrap();
            stamp(&db).unwrap();
            after_restore(&db, replaced);
            let merged = db.audit_list(0, None, "restore.merge").unwrap();
            assert!(merged.iter().all(|e| !e.target.contains("hw.last")), "{merged:?}");
            let board = db.setting("power.pins_board").unwrap();
            assert!(board.as_deref().is_some_and(|b| b != here), "{replaced:?}: {board:?}");
            for k in ["hw.last_board", "hw.last_device", "network.last_hostname", "network.last_addresses"] {
                assert_eq!(db.setting(k).unwrap(), None, "{k}");
            }
            // A backup that names this board: nothing to confirm.
            let db = crate::db::Db::open_in_memory().unwrap();
            db.set_setting("power.button_line", "17").unwrap();
            db.set_setting("power.pins_board", here).unwrap();
            after_restore(&db, replaced);
            assert_eq!(db.setting("power.pins_board").unwrap().as_deref(), Some(here));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Nobody can tell whether the page was open before: it is closed.
    #[test]
    fn a_restore_without_the_old_database_closes_the_page() {
        let key = crate::tunnel::KEY_ADMIN_PAGE;
        let none = crate::testtmp::dir("restore-gone").join("no.db");
        for replaced in [None, Some(none.as_path())] {
            let db = crate::db::Db::open_in_memory().unwrap();
            db.set_setting(key, "1").unwrap();
            after_restore(&db, replaced);
            assert_eq!(db.setting(key).unwrap().as_deref(), Some("0"), "{replaced:?}");
            assert!(db.audit_list(0, None, "restore.merge").unwrap()[0].target.contains("stays off"));
        }
    }

    /// The backup of another box: its group 100 is another group than this box's.
    #[test]
    fn accounts_kept_in_a_restore_keep_their_own_groups() {
        use crate::perm::{Perm, PermSet};
        let dir = crate::testtmp::dir("restore-groups");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("now.db");
        let now = crate::db::Db::open(&old).unwrap();
        let few: PermSet = [Perm::StreamView].into_iter().collect();
        let g = now.create_group("Guests", "", &few).unwrap();
        let u = now.create_user("sam", "h", "viewer", "").unwrap();
        now.set_user_access(u, &[g], &PermSet::default()).unwrap();
        now.flush().unwrap();
        drop(now);
        let db = crate::db::Db::open_in_memory().unwrap();
        let many: PermSet = Perm::ALL.into_iter().collect();
        assert_eq!(db.create_group("Owners", "", &many).unwrap(), g, "the same number");
        db.carry_over_accounts(&old).unwrap();
        let sam = db.user_by_name("sam").unwrap().unwrap();
        assert_eq!(db.user_perms(sam.id).unwrap(), few, "no right that sam did not have");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn versions() {
        assert!(is_newer("999.0.0"));
        assert!(!is_newer("0.0.1"));
        assert!(!is_newer(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn the_stamp_lists_what_this_version_knows() {
        let db = crate::db::Db::open_in_memory().unwrap();
        db.set_setting("ha.node_id", "x").unwrap();
        stamp(&db).unwrap();
        assert_eq!(db.setting(KEY_VERSION).unwrap().as_deref(), Some(env!("CARGO_PKG_VERSION")));
        let k: BTreeSet<String> = serde_json::from_str(&db.setting(KEY_KNOWN).unwrap().unwrap()).unwrap();
        assert!(k.contains("firewall.enabled") && k.contains("shares.list") && k.contains("ha.node_id"));
        assert!(!k.iter().any(|x| x.starts_with("meta.")));
    }
}

/// What the root helper's restore says happened (D108), from
/// `<data_dir>/restore-result.json`.
#[derive(Debug, Clone, serde::Deserialize, PartialEq)]
pub struct Outcome {
    pub state: String,
    #[serde(default)]
    pub identity: String,
    #[serde(default)]
    pub error: Option<String>,
}

/// Read the restore result once: the file is moved aside, so nothing done
/// "after a restore" repeats at the next start (external audit LOG-1).
pub fn take_outcome(data_dir: &std::path::Path) -> Option<Outcome> {
    let p = data_dir.join("restore-result.json");
    let text = std::fs::read_to_string(&p).ok()?;
    let _ = std::fs::rename(&p, data_dir.join("restore-result.json.read"));
    serde_json::from_str(&text).ok()
}

#[cfg(test)]
mod outcome_tests {
    use super::*;

    #[test]
    fn the_restore_result_is_read_once() {
        let d = crate::testtmp::dir("outcome");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("restore-result.json"), r#"{"state":"applied","identity":"keep","at":1,"error":null}"#).unwrap();
        let o = take_outcome(&d).unwrap();
        assert_eq!((o.state.as_str(), o.identity.as_str()), ("applied", "keep"));
        assert!(take_outcome(&d).is_none(), "not again at the next start");
    }
}
