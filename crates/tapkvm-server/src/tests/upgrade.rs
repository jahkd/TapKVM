//! Databases as older releases left them on disk (fixtures/, rebuilt by
//! fixtures/make.py from each release's schema), and damaged database files
//! (test plan group 2, D137).

use crate::db::Db;
use std::path::{Path, PathBuf};

const FIXTURE_PW: &str = "fixture-pass-1";
const FIXTURE_TOTP: &str = "JBSWY3DPEHPK3PXP";

fn copy_fixture(version: &str) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(version);
    let d = crate::testtmp::dir(&format!("upgrade-{version}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    for f in ["tapkvm.db", "tapkvm.db.sha256"] {
        std::fs::copy(src.join(f), d.join(f)).unwrap();
    }
    d.join("tapkvm.db")
}

/// Each older release's database opens as it was left: accounts and their
/// passwords, the old plain authenticator secret (now sealed, same code),
/// devices, settings, permissions from the old role, an audit chain that
/// still verifies and grows; and it survives a flush and reload.
#[test]
fn databases_of_older_releases_open_and_migrate() {
    for v in ["1.0.0", "1.0.10"] {
        let path = copy_fixture(v);
        let db = Db::open(&path).unwrap_or_else(|e| panic!("{v}: {e:#}"));
        let users = db.list_users().unwrap();
        let names: Vec<&str> = users.iter().map(|u| u.username.as_str()).collect();
        assert_eq!(names, ["admin", "ops"], "{v}");
        let ops = db.user_by_name("ops").unwrap().unwrap();
        assert!(crate::auth::verify_password(&ops.pw_hash, FIXTURE_PW), "{v}: password");
        assert_eq!(db.totp(ops.id).unwrap(), (Some(FIXTURE_TOTP.to_string()), true, 0), "{v}: authenticator");
        let stored: String = db.query_one_string(&format!("SELECT totp_secret FROM users WHERE id={}", ops.id)).unwrap();
        assert!(stored.starts_with("enc1:"), "{v}: sealed at open");
        let perms = db.user_perms(ops.id).unwrap();
        assert!(perms.contains(&crate::perm::Perm::SecurityManage), "{v}: the old admin role keeps its rights");
        assert_eq!(db.setting("quality.budget_kbps").unwrap().as_deref(), Some("3000"), "{v}");
        assert_eq!(db.list_devices().unwrap().len(), 1, "{v}");
        let check = db.audit_verify().unwrap();
        assert!(check.ok && check.rows >= 4, "{v}: {check:?}");
        let rows = db.audit_list(0, None, "").unwrap();
        assert!(rows.iter().any(|r| r.action == "security.secrets_encrypted"), "{v}: the migration is audited");
        db.audit("admin", "10.0.0.3", "login", "web", "ok").unwrap();
        db.flush().unwrap();
        drop(db);
        let again = Db::open(&path).unwrap();
        assert!(again.audit_verify().unwrap().ok, "{v}: after reload");
        assert_eq!(again.list_users().unwrap().len(), 2);
        assert_eq!(again.totp(ops.id).unwrap().0.as_deref(), Some(FIXTURE_TOTP));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

fn corrupt_files(dir: &Path) -> usize {
    std::fs::read_dir(dir).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains(".corrupt-")).count()
}

/// Two generations: one user in `.prev`, two in the current file.
fn two_generations(name: &str) -> (PathBuf, PathBuf) {
    let d = crate::testtmp::dir(name);
    let _ = std::fs::remove_dir_all(&d);
    let path = d.join("tapkvm.db");
    let db = Db::open(&path).unwrap();
    db.create_user("one", "h", "admin", "").unwrap();
    db.flush().unwrap();
    db.create_user("two", "h", "viewer", "").unwrap();
    db.flush().unwrap();
    (d, path)
}

/// A damaged current file (empty, cut short, wrong checksum, not SQLite)
/// falls back to the previous generation and is kept aside; when both are
/// damaged the device starts empty and keeps both. A missing checksum on an
/// intact file is accepted (first install, a restored copy).
#[test]
fn damaged_database_files_fall_back_and_are_kept() {
    type Damage = fn(&Path);
    let cases: [(&str, Damage); 5] = [
        ("empty", |p| std::fs::write(p, b"").unwrap()),
        ("empty-no-checksum", |p| {
            std::fs::write(p, b"").unwrap();
            let _ = std::fs::remove_file(p.with_extension("db.sha256"));
        }),
        ("truncated", |p| {
            let b = std::fs::read(p).unwrap();
            std::fs::write(p, &b[..b.len() / 3]).unwrap();
        }),
        ("bad-checksum", |p| std::fs::write(p.with_extension("db.sha256"), format!("{}  tapkvm.db\n", "0".repeat(64))).unwrap()),
        ("not-sqlite", |p| {
            std::fs::write(p, b"hello, this is not a database").unwrap();
            let _ = std::fs::remove_file(p.with_extension("db.sha256"));
        }),
    ];
    for (name, damage) in cases {
        let (d, path) = two_generations(&format!("dbfall-{name}"));
        damage(&path);
        let db = Db::open(&path).unwrap();
        let names: Vec<String> = db.list_users().unwrap().into_iter().map(|u| u.username).collect();
        assert_eq!(names, ["one"], "{name}: the previous generation is loaded");
        assert_eq!(corrupt_files(&d), 1, "{name}: the damaged file is kept aside");
        let _ = std::fs::remove_dir_all(&d);
    }
    // Both damaged: start empty, keep both.
    let (d, path) = two_generations("dbfall-both");
    std::fs::write(&path, b"x").unwrap();
    let prev = d.join("tapkvm.db.prev");
    let b = std::fs::read(&prev).unwrap();
    std::fs::write(&prev, &b[..100]).unwrap();
    let db = Db::open(&path).unwrap();
    assert!(db.list_users().unwrap().is_empty());
    assert_eq!(corrupt_files(&d), 2);
    // Intact file without a checksum: accepted.
    db.create_user("fresh", "h", "admin", "").unwrap();
    db.flush().unwrap();
    drop(db);
    std::fs::remove_file(d.join("tapkvm.db.sha256")).unwrap();
    assert_eq!(Db::open(&path).unwrap().list_users().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&d);
}

/// Audit entries appended from many threads at once form one valid chain.
#[test]
fn concurrent_audit_appends_keep_one_chain() {
    let db = Db::open_in_memory().unwrap();
    std::thread::scope(|s| {
        for t in 0..8 {
            let db = &db;
            s.spawn(move || {
                for i in 0..50 {
                    db.audit(&format!("t{t}"), "10.0.0.1", "test.append", &i.to_string(), "ok").unwrap();
                }
            });
        }
    });
    let c = db.audit_verify().unwrap();
    assert!(c.ok && c.rows == 400, "{c:?}");
}

/// The audit chain across a prune, a restore of an older copy and going back
/// again (what update-apply.sh's rollback does): it verifies at every step and
/// no entry made after the copy is lost.
#[test]
fn audit_chain_survives_prune_restore_and_rollback() {
    let d = crate::testtmp::dir("audit-prune-restore");
    let _ = std::fs::remove_dir_all(&d);
    let path = d.join("tapkvm.db");
    let (copy, replaced, replaced2) = (d.join("copy.db"), d.join("tapkvm.db.before-restore"), d.join("second.before-restore"));
    let tick = || std::thread::sleep(std::time::Duration::from_millis(3));
    {
        let db = Db::open(&path).unwrap();
        db.audit("admin", "10.0.0.2", "a.one", "", "ok").unwrap();
        db.audit("admin", "10.0.0.2", "a.two", "", "ok").unwrap();
        db.flush().unwrap();
        std::fs::copy(&path, &copy).unwrap(); // a backup
        tick();
        db.audit("admin", "10.0.0.2", "a.three", "", "ok").unwrap();
        // Retention: everything counts as old; the chain keeps its anchor.
        db.prune(90, 1000, 365, true, crate::db::unix_now() + 400 * 86_400).unwrap();
        assert!(db.audit_verify().unwrap().ok);
        tick();
        db.audit("admin", "10.0.0.2", "a.four", "", "ok").unwrap();
        db.flush().unwrap();
    }
    // Restore the older copy, carrying over what came after it.
    std::fs::copy(&path, &replaced).unwrap();
    std::fs::copy(&copy, &path).unwrap();
    crate::db::forget_generations(&path);
    {
        let db = Db::open(&path).unwrap();
        db.carry_over_audit(&replaced).unwrap();
        assert!(db.audit_verify().unwrap().ok, "after the restore");
        let acts: Vec<String> = db.audit_list(0, None, "").unwrap().into_iter().rev().map(|r| r.action).collect();
        assert!(acts.starts_with(&["a.one".into(), "a.two".into()]), "{acts:?}");
        assert!(acts.contains(&"a.four".to_string()) && acts.last().unwrap() == "db.restored", "{acts:?}");
        db.flush().unwrap();
    }
    // Go back to the pruned database, carrying over the restore's entries.
    tick();
    std::fs::copy(&path, &replaced2).unwrap();
    std::fs::copy(&replaced, &path).unwrap();
    crate::db::forget_generations(&path);
    let db = Db::open(&path).unwrap();
    db.carry_over_audit(&replaced2).unwrap();
    let c = db.audit_verify().unwrap();
    assert!(c.ok, "after going back: {c:?}");
    let acts: Vec<String> = db.audit_list(0, None, "").unwrap().into_iter().map(|r| r.action).collect();
    assert!(acts.iter().filter(|a| *a == "db.restored").count() >= 2, "both swaps recorded: {acts:?}");
    assert!(acts.contains(&"a.four".to_string()));
    let _ = std::fs::remove_dir_all(&d);
}

/// What `kill -9` (or a power cut) can leave at each step of a flush (write
/// tmp → rotate to .prev → install → write the checksum): every state opens
/// the new or the previous generation, never an empty database, and the next
/// flush works.
#[test]
fn a_kill_at_any_step_of_a_flush_loses_at_most_that_flush() {
    let d = crate::testtmp::dir("kill-flush");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let path = d.join("tapkvm.db");
    // Two generations: "old" (one user) and "new" (two), as files.
    let (old, new) = (d.join("old.db"), d.join("new.db"));
    {
        let db = Db::open(&path).unwrap();
        db.create_user("one", "h", "admin", "").unwrap();
        db.flush().unwrap();
        std::fs::copy(&path, &old).unwrap();
        db.create_user("two", "h", "viewer", "").unwrap();
        db.snapshot_to(&new).unwrap();
    }
    let sum = |f: &Path| format!("{}  tapkvm.db\n", crate::db::sha256_file_hex(f));
    let (old_sum, new_sum) = (sum(&old), sum(&new));
    let p = |s: &str| d.join(s);
    type Step = (&'static str, &'static [&'static str]);
    // name, files present (contents decided below), users expected
    let states: [(Step, usize); 5] = [
        (("tmp half written", &["tapkvm.db", "tapkvm.db.sha256", "tapkvm.db.tmp"]), 1),
        (("rotated, checksum not yet", &["tapkvm.db.prev", "tapkvm.db.sha256", "tapkvm.db.tmp"]), 1),
        (("rotated with checksum", &["tapkvm.db.prev", "tapkvm.db.prev.sha256", "tapkvm.db.tmp"]), 1),
        (("installed, no checksum", &["tapkvm.db", "tapkvm.db.prev", "tapkvm.db.prev.sha256"]), 2),
        (("checksum tmp not renamed", &["tapkvm.db", "tapkvm.db.prev", "tapkvm.db.prev.sha256", "tapkvm.db.sha256.tmp"]), 2),
    ];
    for ((name, files), users) in states {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            if e.file_name().to_string_lossy().starts_with("tapkvm.db") {
                std::fs::remove_file(e.path()).unwrap();
            }
        }
        let installed = files.contains(&"tapkvm.db") && !files.contains(&"tapkvm.db.sha256");
        for f in files {
            match *f {
                "tapkvm.db" => std::fs::copy(if installed { &new } else { &old }, p(f)).map(|_| ()).unwrap(),
                "tapkvm.db.prev" => std::fs::copy(&old, p(f)).map(|_| ()).unwrap(),
                // Before the rotation of the checksum, tapkvm.db.sha256 still describes the old file.
                "tapkvm.db.sha256" | "tapkvm.db.prev.sha256" => std::fs::write(p(f), &old_sum).unwrap(),
                "tapkvm.db.tmp" => std::fs::write(p(f), &std::fs::read(&new).unwrap()[..1000]).unwrap(),
                "tapkvm.db.sha256.tmp" => std::fs::write(p(f), &new_sum).unwrap(),
                _ => unreachable!(),
            }
        }
        let db = Db::open(&path).unwrap();
        assert_eq!(db.list_users().unwrap().len(), users, "{name}");
        db.create_user("after", "h", "viewer", "").unwrap();
        assert!(matches!(db.flush().unwrap(), crate::db::FlushResult::Written { .. }), "{name}: the next flush");
        drop(db);
        assert_eq!(Db::open(&path).unwrap().list_users().unwrap().len(), users + 1, "{name}: after the next flush");
    }
    let _ = std::fs::remove_dir_all(&d);
}
