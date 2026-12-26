//! The start after a restore or a step back to the previous version (D89, D108): what the
//! server does with the database that was replaced, and what the audit trail says about it.

use crate::db::{Access, Db};
use crate::perm::Perm;
use crate::restore_sync;
use std::path::Path;
use tracing::{error, warn};

const METRICS_TOKEN: &str = "metrics.token_hash";

/// `replaced`: the database that a restore replaced, when there is one. True when there was.
pub fn finish(db: &Db, data_dir: &Path, replaced: &Path) -> bool {
    let restored = replaced.exists();
    // First, before this start writes entries of its own.
    let carried = restored.then(|| db.carry_over_audit(replaced));
    // D108: what the root helper's restore says happened (read once: LOG-1).
    let outcome = restore_sync::take_outcome(data_dir);
    if let Some(o) = &outcome
        && o.state == "rolled_back"
    {
        let why = o.error.clone().unwrap_or_default();
        error!("the restore failed and everything was put back: {why}");
        let _ = db.audit("system", "", "backup.restore_failed", &why, "rolled back");
    }
    if !restored && outcome.as_ref().is_none_or(|o| o.state != "applied") {
        return false;
    }
    // D92: settings of features newer than the backup keep their values.
    restore_sync::after_restore(db, restored.then_some(replaced));
    // A restore without a result file: a step back to the previous version, or an older helper.
    let identity = outcome.map(|o| o.identity);
    let before = Db::access_in(replaced);
    let mut parts = vec![format!("identity: {}", identity.as_deref().unwrap_or("backup"))];
    let mut failed = vec![];
    // The sign-ins of the backup end here, also when its accounts go below.
    let ended = db.sign_everyone_out().map_or(0, |(s, _)| s);
    // D108 (audit BKP-3): identity "keep" puts this device's accounts back.
    if identity.as_deref() == Some("keep") {
        let kept = db.carry_over_accounts(replaced).and_then(|n| {
            let had = before.as_ref().map_or(0, |b| b.users.len());
            anyhow::ensure!(n >= had, "only {n} of {had} accounts were kept");
            Ok(n)
        });
        match kept {
            Ok(n) => parts.push(format!("{n} accounts kept")),
            Err(e) => {
                failed.push(format!("the accounts of the backup are in use: {e}"));
                let text = "After the restore the accounts of the backup are in use, not the accounts of this device. Check each account in Access, and delete the ones that must not be here";
                let _ = db.notice_alert(Perm::SecurityManage.key(), "error", text, "restore accounts");
            }
        }
    }
    // Always: nothing signed in before the restore stays signed in.
    match db.sign_everyone_out() {
        Ok((s, d)) => parts.push(format!("{} sessions ended, {d} apps revoked", s + ended)),
        Err(e) => {
            failed.push(format!("old sessions not ended: {e}"));
            let text = "After the restore the old sign-ins could not be ended. Sign out each session in Sessions";
            let _ = db.notice_alert(Perm::SecurityManage.key(), "error", text, "restore sessions");
        }
    }
    // The metrics token is a sign-in too. That of the backup never comes back by itself.
    let token = match &before {
        Ok(b) if identity.as_deref() != Some("backup") => b.metrics_token.as_str(),
        _ => "",
    };
    if db.setting(METRICS_TOKEN).ok().flatten().unwrap_or_default() != token {
        match db.set_setting(METRICS_TOKEN, token) {
            Ok(()) if token.is_empty() => parts.push("metrics token turned off".into()),
            Ok(()) => parts.push("metrics token of this device kept".into()),
            Err(e) => failed.push(format!("the metrics token of the backup is in use: {e}")),
        }
    }
    let target = parts.join(", ");
    let result = if failed.is_empty() { "ok".to_string() } else { format!("failed: {}", failed.join(". ")) };
    if failed.is_empty() {
        warn!("restore: {target}. Everybody must sign in, and each app must pair again");
    } else {
        error!("restore: {target}. {result}");
    }
    let _ = db.audit("system", "", "backup.restore_applied", &target, &result);
    match &before {
        Ok(b) => name_the_changes(db, b),
        Err(e) if restored => {
            let _ = db.audit(
                "system",
                "",
                "backup.accounts_changed",
                "the accounts before the restore cannot be read",
                &format!("failed: {e}"),
            );
        }
        Err(_) => {}
    }
    let Some(carried) = carried else { return false };
    let done = match carried {
        Ok(n) => {
            warn!("database restored from an older copy, {n} later audit entries carried over");
            db.flush().map(|_| ()).map_err(|e| format!("could not save the restored database ({e})"))
        }
        Err(e) => Err(format!("could not carry audit entries over ({e})")),
    };
    match done {
        Ok(()) if failed.is_empty() => {
            let _ = std::fs::remove_file(replaced);
        }
        // LOG-1: never repeat this at every start: set the file aside. It is the last copy.
        r => {
            let aside = replaced.with_extension(format!("before-restore.failed-{}", crate::db::unix_now()));
            let _ = std::fs::rename(replaced, &aside);
            let why = r.err().unwrap_or_else(|| "the restore is not complete".into());
            error!("{why}. The old database is kept as {}", aside.display());
        }
    }
    true
}

/// One entry with the accounts and Home Assistant logins that came or went with the copy.
fn name_the_changes(db: &Db, before: &Access) {
    let users: Vec<String> = db.list_users().unwrap_or_default().into_iter().map(|u| u.username).collect();
    let ha: Vec<String> = db.ha_logins().unwrap_or_default().into_iter().map(|l| l.label).collect();
    let not_in = |a: &[String], b: &[String]| -> Vec<String> { a.iter().filter(|n| !b.contains(n)).cloned().collect() };
    let changes: Vec<String> = [
        ("accounts that came back", not_in(&users, &before.users)),
        ("accounts that are gone", not_in(&before.users, &users)),
        ("Home Assistant logins that came back", not_in(&ha, &before.ha_logins)),
        ("Home Assistant logins that are gone", not_in(&before.ha_logins, &ha)),
    ]
    .iter()
    .filter(|(_, l)| !l.is_empty())
    .map(|(what, l)| format!("{what}: {}", names(l)))
    .collect();
    if !changes.is_empty() {
        let _ = db.audit("system", "", "backup.accounts_changed", &changes.join(". "), "ok");
    }
}

/// `list` for an audit entry: the first ten names, then a count.
fn names(list: &[String]) -> String {
    let more = list.len().saturating_sub(10);
    let first = list[..list.len() - more].join(", ");
    if more > 0 { format!("{first} and {more} more") } else { first }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// The data folder after a restore: `now` prepared the replaced database, `copy` the
    /// restored one. Both start from the same first entry.
    struct Case {
        dir: PathBuf,
        db: Db,
        replaced: PathBuf,
    }

    impl Case {
        fn new(name: &str, identity: Option<&str>, now: impl FnOnce(&Db), copy: impl FnOnce(&Db)) -> Self {
            let dir = crate::testtmp::dir(&format!("restore-start-{name}"));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let (path, replaced) = (dir.join("tapkvm.db"), dir.join("tapkvm.db.before-restore"));
            let db = Db::open(&path).unwrap();
            db.audit("boss", "", "first.entry", "", "ok").unwrap();
            db.flush().unwrap();
            drop(db);
            std::fs::copy(&path, &replaced).unwrap();
            for (p, f) in [(&replaced, Box::new(now) as Box<dyn FnOnce(&Db)>), (&path, Box::new(copy))] {
                let db = Db::open(p).unwrap();
                f(&db);
                db.flush().unwrap();
            }
            if let Some(i) = identity {
                std::fs::write(dir.join("restore-result.json"), format!(r#"{{"state":"applied","identity":"{i}"}}"#)).unwrap();
            }
            Self { db: Db::open(&path).unwrap(), dir, replaced }
        }

        fn finish(&self) -> bool {
            finish(&self.db, &self.dir, &self.replaced)
        }

        /// The newest entry with this action, as (target, result).
        fn entry(&self, action: &str) -> Option<(String, String)> {
            self.db.audit_list(0, None, "").unwrap().into_iter().find(|e| e.action == action).map(|e| (e.target, e.result))
        }

        fn set_aside(&self) -> bool {
            std::fs::read_dir(&self.dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains("before-restore.failed-"))
        }

        fn users(&self) -> Vec<String> {
            self.db.list_users().unwrap().into_iter().map(|u| u.username).collect()
        }
    }

    impl Drop for Case {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn admin(name: &'static str) -> impl FnOnce(&Db) {
        move |db| {
            let u = db.create_user(name, "h", "admin", "").unwrap();
            let d = db.upsert_device(u, "tv", "android", "").unwrap();
            db.create_session("tok", u, Some(d.id), "device", "", crate::db::unix_now() + 600).unwrap();
        }
    }

    #[test]
    fn accounts_that_are_kept_are_counted() {
        let c = Case::new("keep", Some("keep"), admin("anna"), admin("bob"));
        assert!(c.finish());
        assert_eq!(c.users(), ["anna"]);
        let (target, result) = c.entry("backup.restore_applied").unwrap();
        for word in ["identity: keep", "1 accounts kept", "1 sessions ended", "1 apps revoked"] {
            assert!(target.contains(word), "{word}: {target}");
        }
        assert_eq!(result, "ok");
        assert_eq!(c.entry("backup.accounts_changed"), None, "nothing came back");
        assert!(!c.replaced.exists() && !c.set_aside());
    }

    /// The accounts of the backup are in use although the admin chose to keep those of this
    /// device: the trail says so, an administrator sees it, and the old database stays.
    #[test]
    fn accounts_that_could_not_be_kept_are_no_success() {
        let broken = |db: &Db| {
            db.create_user("anna", "h", "admin", "").unwrap();
            // The audit trail can be read, the accounts cannot.
            db.exec_raw("ALTER TABLE users RENAME COLUMN username TO name_lost").unwrap();
        };
        let c = Case::new("damaged", Some("keep"), broken, admin("bob"));
        assert!(c.finish());
        assert_eq!(c.users(), ["bob"], "nobody is locked out");
        let (target, result) = c.entry("backup.restore_applied").unwrap();
        assert!(target.contains("identity: keep"), "{target}");
        assert!(result.starts_with("failed: the accounts of the backup are in use"), "{result}");
        let alert = c.db.notices_all().unwrap();
        assert!(alert.iter().any(|n| n.perm == "security.manage" && n.title.contains("accounts of the backup")), "{alert:?}");
        assert!(!c.replaced.exists() && c.set_aside(), "the last copy of the accounts stays");
        // A file that is no database at all.
        let c = Case::new("no-db", Some("keep"), |_| {}, admin("bob"));
        std::fs::write(&c.replaced, "not a database").unwrap();
        c.finish();
        assert!(c.entry("backup.restore_applied").unwrap().1.starts_with("failed: the accounts of the backup are in use"));
    }

    /// A deleted account that the copy brings back is named, also after a step back to the
    /// previous version (no result file).
    #[test]
    fn accounts_that_came_back_are_named() {
        for (name, identity) in [("back-restore", Some("backup")), ("back-update", None)] {
            let c = Case::new(name, identity, admin("anna"), |db| {
                admin("bob")(db);
                db.create_ha_login("Kitchen", "ha-kitchen", "x").unwrap();
            });
            c.finish();
            let (target, _) = c.entry("backup.accounts_changed").expect("an entry with the names");
            assert!(target.contains("came back: bob") && target.contains("are gone: anna"), "{target}");
            assert!(target.contains("Home Assistant logins that came back: Kitchen"), "{target}");
            assert_eq!(c.db.device(1).unwrap().map(|d| d.revoked), Some(true));
        }
    }

    /// A metrics token that was turned off since the backup stays off (D108).
    #[test]
    fn a_metrics_token_does_not_come_back() {
        const KEY: &str = "metrics.token_hash";
        let token = |v: Option<&'static str>| {
            move |db: &Db| {
                if let Some(v) = v {
                    db.set_setting(KEY, v).unwrap();
                }
                restore_sync::stamp(db).unwrap();
            }
        };
        for (identity, now, copy, want) in [
            (Some("keep"), None, Some("old"), None),
            (Some("keep"), Some(""), Some("old"), None),
            (Some("keep"), Some("new"), Some("old"), Some("new")),
            (Some("backup"), Some("new"), Some("old"), None),
            (None, None, Some("old"), None),
            (None, Some("same"), Some("same"), Some("same")),
        ] {
            let c = Case::new("metrics", identity, token(now), token(copy));
            c.finish();
            let got = c.db.setting(KEY).unwrap().filter(|v| !v.is_empty());
            assert_eq!(got.as_deref(), want, "{identity:?} now {now:?} copy {copy:?}");
            let (target, _) = c.entry("backup.restore_applied").unwrap();
            assert_eq!(target.contains("metrics token"), want != copy, "{target}");
        }
    }

    /// Without the replaced database nobody can tell what was turned off: everyone signs in again.
    #[test]
    fn a_restore_without_the_replaced_database_signs_everyone_out() {
        let c = Case::new("alone", Some("backup"), |_| {}, admin("bob"));
        std::fs::remove_file(&c.replaced).unwrap();
        c.db.set_setting("metrics.token_hash", "old").unwrap();
        assert!(!c.finish());
        assert!(c.db.session("tok").unwrap().is_none());
        assert_eq!(c.db.setting("metrics.token_hash").unwrap().unwrap_or_default(), "");
        assert!(c.entry("backup.restore_applied").unwrap().0.contains("1 sessions ended"));
    }

    #[test]
    fn a_long_list_of_names_is_cut_with_a_count() {
        let all: Vec<String> = (0..14).map(|i| format!("u{i}")).collect();
        assert_eq!(names(&all[..2]), "u0, u1");
        assert!(names(&all).ends_with("u9 and 4 more"), "{}", names(&all));
    }
}
