//! Databases as older releases left them on disk (fixtures/, rebuilt by
//! fixtures/make.py from each release's schema), and damaged database files
//! (test plan group 2, D137).

use crate::db::{Db, migrate};
use std::path::{Path, PathBuf};

const FIXTURE_PW: &str = "fixture-pass-1";
/// The release before this one: a step back goes there. `fixtures/make.py` makes its files.
const LAST_RELEASE: &str = "1.7.3";
/// A setting that only a later version has.
const LATER: &str = "later.setting";
const FIXTURE_TOTP: &str = "JBSWY3DPEHPK3PXP";

fn copy_fixture(version: &str) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(version);
    // A folder for each call: tests that run at the same time use the same version.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let d = crate::testtmp::dir(&format!("upgrade-{version}-{n}"));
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
    for v in &fixture_versions() {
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

/// The releases with a database in fixtures/.
fn fixture_versions() -> Vec<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.path().join("tapkvm.db").exists())
        .map(|e| e.file_name().into_string().unwrap())
        .collect();
    v.sort();
    assert!(v.len() >= 7 && v.iter().any(|x| x == LAST_RELEASE), "{v:?}");
    v
}

/// The tables as SQLite knows them: columns, keys and indexes, in an order that does not depend on the age.
fn shape(c: &rusqlite::Connection) -> String {
    let mut out = vec![];
    for t in names(c, "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name") {
        let part = |sql: String| {
            let mut v = names(c, &sql);
            v.sort();
            v.join("; ")
        };
        out.push(format!(
            "{t}: {} | {} | {}",
            part(format!("SELECT name||' '||type||' '||\"notnull\"||' '||coalesce(dflt_value,'-')||' '||pk FROM pragma_table_info('{t}')")),
            part(format!("SELECT \"from\"||'>'||\"table\"||'.'||coalesce(\"to\",'')||' '||on_delete FROM pragma_foreign_key_list('{t}')")),
            part(format!(
                "SELECT l.\"unique\"||' '||l.origin||' '||(SELECT group_concat(name) FROM pragma_index_info(l.name)) FROM pragma_index_list('{t}') l"
            )),
        ));
    }
    out.join("\n")
}

/// A step that is released never changes: another database would have the same number with other
/// tables. A change of the tables is a new step at the end of `STEPS`, with a new line here.
#[test]
fn each_format_of_the_database_has_its_own_number() {
    const SHAPES: [&str; 2] = [
        "30866005f90a4eef5b21a874bddc79d1e92bee0f71c79ecbbf775135a8641611",
        "714c49abc3a8d57c47dffa8af903e966db67b8f04f8d4422e8fa23ee1dbe45ed",
    ];
    let d = crate::testtmp::dir("db-format");
    let _ = std::fs::remove_dir_all(&d);
    let path = d.join("tapkvm.db");
    Db::open(&path).unwrap().flush().unwrap();
    let c = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(migrate::format_of(&c).unwrap(), migrate::LATEST);
    assert_eq!(SHAPES.len() as i64, migrate::LATEST, "one line for each step");
    assert_eq!(crate::db::sha256_hex(shape(&c).as_bytes()), SHAPES[SHAPES.len() - 1], "the tables changed without a new step");
    let _ = std::fs::remove_dir_all(&d);
}

/// Each older database ends with the tables of a new one, keeps a copy of what it was, and is
/// changed one time only.
#[test]
fn an_older_database_gets_the_tables_of_a_new_one() {
    let new = Db::open_in_memory().unwrap();
    let want = shape(&new.c());
    for v in &fixture_versions() {
        let path = copy_fixture(v);
        let before = std::fs::read(&path).unwrap();
        let from = migrate::format_of(&rusqlite::Connection::open(&path).unwrap()).unwrap();
        let changes = |db: &Db| db.audit_list(0, None, "").unwrap().into_iter().filter(|r| r.action == "db.migrated").count();
        let db = Db::open(&path).unwrap();
        assert_eq!(shape(&db.c()), want, "{v}");
        assert_eq!(changes(&db), (from < migrate::LATEST) as usize, "{v}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "{v}: the file changes with the first save, not before");
        let copy = migrate::copy_of(&path);
        // A release without a new format changes nothing, thus there is nothing to keep.
        assert_eq!(copy.exists(), from < migrate::LATEST, "{v}: a copy only before a change");
        if copy.exists() {
            assert_eq!(std::fs::read(&copy).unwrap(), before, "{v}: the copy");
        }
        #[cfg(unix)]
        if copy.exists() {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&copy).unwrap().permissions().mode() & 0o077, 0, "{v}: only for TapKVM");
        }
        db.flush().unwrap();
        drop(db);
        let again = Db::open(&path).unwrap();
        assert_eq!(migrate::format_of(&again.c()).unwrap(), migrate::LATEST, "{v}: the number is saved");
        assert_eq!(changes(&again), (from < migrate::LATEST) as usize, "{v}: not again");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

/// A step that fails changes nothing: no table, no number, no file. The next version can try again.
#[test]
fn a_step_that_fails_leaves_the_database_as_it_was() {
    use migrate::{Step, run};
    const GOOD: Step =
        Step { what: "a note", columns: &[("users", "later", "ALTER TABLE users ADD COLUMN later TEXT")], sql: "CREATE TABLE later(x)" };
    const BAD: Step = Step { what: "a mistake", columns: &[], sql: "DELETE FROM users; INSERT INTO not_there VALUES (1)" };
    // A device of a user that is gone: the tables no longer fit together.
    const LOOSE: Step = Step { what: "a loose end", columns: &[], sql: "DELETE FROM users" };
    // Format 0: the steps of this test are its first ones.
    let path = copy_fixture("1.7.0");
    for (steps, says) in [(&[GOOD, BAD][..], "a mistake"), (&[GOOD, LOOSE][..], "reference")] {
        let c = rusqlite::Connection::open(&path).unwrap();
        let was = shape(&c);
        let e = format!("{:#}", run(&c, steps).unwrap_err());
        assert!(e.contains(says), "{e}");
        assert_eq!((shape(&c), migrate::format_of(&c).unwrap()), (was, 0));
        assert_eq!(names(&c, "SELECT username FROM users ORDER BY 1"), ["admin", "ops"]);
        assert_eq!(run(&c, &[GOOD]).unwrap(), (0, 1), "with a good step it works");
        assert_eq!(run(&c, &[GOOD]).unwrap(), (1, 1), "and only one time");
        c.execute_batch("DROP TABLE later; ALTER TABLE users DROP COLUMN later; PRAGMA user_version = 0").unwrap();
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// A database of a later version opens, and keeps its number: a step back must not run the
/// steps of the later version a second time after the next update.
#[test]
fn a_database_of_a_later_version_keeps_its_number() {
    let path = copy_fixture(LAST_RELEASE);
    let later = migrate::LATEST + 3;
    Db::open(&path).unwrap().flush().unwrap();
    rusqlite::Connection::open(&path).unwrap().execute_batch(&format!("PRAGMA user_version = {later}; CREATE TABLE later(x)")).unwrap();
    crate::db::forget_generations(&path);
    let db = Db::open(&path).unwrap();
    assert_eq!(db.list_users().unwrap().len(), 2);
    db.audit("admin", "", "login", "web", "ok").unwrap();
    db.flush().unwrap();
    drop(db);
    assert_eq!(migrate::format_of(&rusqlite::Connection::open(&path).unwrap()).unwrap(), later);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// The copy has the passwords (hashes) of that time: it does not stay for ever.
#[test]
fn the_copy_of_the_old_database_goes_after_a_month() {
    // Format 1: the update of it makes a copy.
    let path = copy_fixture("1.7.1");
    Db::open(&path).unwrap().flush().unwrap();
    let copy = migrate::copy_of(&path);
    Db::open(&path).unwrap();
    assert!(copy.exists(), "a day later it is there");
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(31 * 86_400);
    std::fs::File::options().write(true).open(&copy).unwrap().set_modified(old).unwrap();
    Db::open(&path).unwrap();
    assert!(!copy.exists());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// The tests above must know the last release. Its files: `fixtures/make.py <version>`. The
/// changelog names it. If the changes of the older releases are in the section of this version,
/// it is the newest release with a fixture.
#[test]
fn the_fixtures_have_the_last_release() {
    let log = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../CHANGELOG-server.md")).unwrap();
    let number = |v: &str| v.split('.').map(|n| n.parse::<u32>().ok()).collect::<Option<Vec<_>>>();
    let own = number(env!("CARGO_PKG_VERSION"));
    let named = log
        .lines()
        .filter_map(|l| l.strip_prefix("## [")?.split(']').next())
        .find(|v| *v != "Unreleased" && *v != env!("CARGO_PKG_VERSION"))
        .map(str::to_string);
    let newest = || {
        let fixtures = std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures")).unwrap();
        let names = fixtures.map(|e| e.unwrap().file_name().into_string().unwrap());
        names.filter(|n| number(n).is_some() && number(n) < own).max_by_key(|n| number(n)).unwrap()
    };
    let last = named.unwrap_or_else(newest);
    assert_eq!(LAST_RELEASE, last, "run fixtures/make.py {last}, then change LAST_RELEASE");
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

/// A start with an older save, or with no save at all, is in the audit trail: accounts and
/// settings can have changed, and nobody did that.
#[test]
fn a_start_with_an_older_save_or_with_none_is_audited() {
    let entry = |db: &Db, action: &str| db.audit_list(0, None, "").unwrap().into_iter().filter(|r| r.action == action).count();
    let (d, path) = two_generations("dbaudit");
    let db = Db::open(&path).unwrap();
    assert_eq!((entry(&db, "db.recovered"), entry(&db, "db.lost")), (0, 0), "a good database");
    drop(db);
    std::fs::write(&path, [0u8; 4096]).unwrap();
    let db = Db::open(&path).unwrap();
    assert_eq!((entry(&db, "db.recovered"), entry(&db, "db.lost")), (1, 0));
    assert!(db.audit_verify().unwrap().ok);
    db.flush().unwrap();
    drop(db);
    let db = Db::open(&path).unwrap();
    assert_eq!(entry(&db, "db.recovered"), 1, "once, not at each start");
    drop(db);
    std::fs::write(&path, [0u8; 4096]).unwrap();
    std::fs::write(d.join("tapkvm.db.prev"), [0u8; 4096]).unwrap();
    let db = Db::open(&path).unwrap();
    assert_eq!((entry(&db, "db.recovered"), entry(&db, "db.lost")), (0, 1));
    assert!(db.audit_verify().unwrap().ok);
    let _ = std::fs::remove_dir_all(&d);
    // The first start of a new box is no loss.
    let d = crate::testtmp::dir("dbaudit-new");
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(entry(&Db::open(&d.join("tapkvm.db")).unwrap(), "db.lost"), 0);
    let _ = std::fs::remove_dir_all(&d);
}

/// A save that changes on the disk while the server runs is found and written again from
/// the database in RAM. Both saves are good afterwards, and the audit trail says so.
#[test]
fn a_save_that_changes_on_the_disk_is_found_and_written_again() {
    for which in [&["tapkvm.db"][..], &["tapkvm.db.prev"], &["tapkvm.db", "tapkvm.db.prev"], &["gone"]] {
        let (d, path) = two_generations("dbrest");
        let db = Db::open(&path).unwrap();
        db.create_user("three", "h", "viewer", "").unwrap();
        db.flush().unwrap();
        assert!(db.check_saved().unwrap().is_empty(), "good saves");
        for f in which {
            if *f == "gone" {
                std::fs::remove_file(&path).unwrap();
                continue;
            }
            // One byte, as from a bad cell. The size and the date say nothing.
            let mut b = std::fs::read(d.join(f)).unwrap();
            let i = b.len() / 2;
            b[i] ^= 0x10;
            std::fs::write(d.join(f), b).unwrap();
        }
        let found = db.check_saved().unwrap();
        assert_eq!(found.len(), which.len(), "{which:?}: {found:?}");
        assert!(db.check_saved().unwrap().is_empty(), "{which:?}: repaired");
        assert_eq!(db.audit_list(0, None, "").unwrap().iter().filter(|r| r.action == "db.repaired").count(), 1, "{which:?}");
        drop(db);
        assert_eq!(corrupt_files(&d), 0, "nothing piles up on a bad card");
        for f in ["tapkvm.db", "tapkvm.db.prev"] {
            let sum = std::fs::read_to_string(d.join(format!("{f}.sha256"))).unwrap();
            assert!(sum.starts_with(&crate::db::sha256_file_hex(&d.join(f))), "{which:?}: {f}");
        }
        assert_eq!(Db::open(&path).unwrap().list_users().unwrap().len(), 3, "{which:?}");
        let _ = std::fs::remove_dir_all(&d);
    }
    assert!(Db::open_in_memory().unwrap().check_saved().unwrap().is_empty());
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

fn no_quarantine(d: &Path) -> Vec<String> {
    std::fs::read_dir(d)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".corrupt-"))
        .collect()
}

/// D142: a real flush cut short at each of its steps (the fault hook in
/// `write_snapshot`), then a start. Up to the rotation the previous save is
/// loaded; from there on the new one, also when the database file itself is
/// missing (the durable `.tmp` is finished) or its checksum didn't make it.
/// Nothing valid is ever set aside as damaged.
#[test]
fn a_flush_cut_at_each_step_keeps_the_newest_complete_save() {
    use crate::db::persistence_crash_at as crash;
    for step in 1..=6u8 {
        let d = crate::testtmp::dir(&format!("crash-step-{step}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("tapkvm.db");
        {
            let db = Db::open(&path).unwrap();
            db.set_setting("quality.budget_kbps", "3000").unwrap();
            db.flush().unwrap();
            db.set_setting("quality.budget_kbps", "4000").unwrap();
            crash(step);
            let e = db.flush().unwrap_err().to_string();
            crash(0);
            assert!(e.contains(&format!("step {step}")), "{e}");
        }
        let db = Db::open(&path).unwrap();
        let want = if step >= 3 { "4000" } else { "3000" };
        assert_eq!(db.setting("quality.budget_kbps").unwrap().as_deref(), Some(want), "cut at step {step}");
        assert!(no_quarantine(&d).is_empty(), "step {step}: valid file set aside: {:?}", no_quarantine(&d));
        // The next save works normally from that state.
        db.set_setting("quality.budget_kbps", "5000").unwrap();
        db.flush().unwrap();
        drop(db);
        assert_eq!(Db::open(&path).unwrap().setting("quality.budget_kbps").unwrap().as_deref(), Some("5000"), "step {step}");
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// D142: the states a power cut leaves behind, set up by hand: an empty or
/// cut-off checksum next to a complete database (the 1.0.12 "damaged
/// database"), no checksum, only the previous generation, a leftover `.tmp`.
/// A checksum that is complete but wrong still sets the file aside.
#[test]
fn empty_cut_or_missing_checksums_never_discard_a_good_database() {
    let d = crate::testtmp::dir("sidecar-states");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let path = d.join("tapkvm.db");
    let side = d.join("tapkvm.db.sha256");
    let fresh = |v: &str| {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            std::fs::remove_file(e.path()).unwrap();
        }
        let db = Db::open(&path).unwrap();
        db.set_setting("quality.budget_kbps", v).unwrap();
        db.flush().unwrap();
    };
    let value = || Db::open(&path).unwrap().setting("quality.budget_kbps").unwrap();
    for (name, damage) in [
        ("empty", Box::new(|| std::fs::write(&side, "").unwrap()) as Box<dyn Fn()>),
        ("cut off", Box::new(|| std::fs::write(&side, "3fa9").unwrap())),
        ("garbage", Box::new(|| std::fs::write(&side, "\0\0\0\0").unwrap())),
        ("missing", Box::new(|| std::fs::remove_file(&side).unwrap())),
        ("leftover tmp", Box::new(|| std::fs::write(d.join("tapkvm.db.tmp"), b"half").unwrap())),
    ] {
        fresh("3100");
        damage();
        assert_eq!(value().as_deref(), Some("3100"), "{name}");
        assert!(no_quarantine(&d).is_empty(), "{name}: {:?}", no_quarantine(&d));
    }
    // Only the previous generation (the database file lost): it is loaded.
    fresh("3200");
    {
        let db = Db::open(&path).unwrap();
        db.set_setting("quality.budget_kbps", "3300").unwrap();
        db.flush().unwrap();
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(&side).unwrap();
    assert_eq!(value().as_deref(), Some("3200"));
    // A complete checksum that doesn't match: still set aside, as before.
    fresh("3400");
    std::fs::write(&side, format!("{}  tapkvm.db\n", "ab".repeat(32))).unwrap();
    let _ = value();
    assert_eq!(no_quarantine(&d).len(), 1, "a real mismatch is still caught");
    let _ = std::fs::remove_dir_all(&d);
}

/// D142, property: random histories of saves, each possibly cut at a random
/// step; after every start the loaded value is the last completed save or the
/// interrupted one (never older), and nothing valid is set aside.
#[test]
fn random_power_cuts_never_lose_more_than_the_interrupted_save() {
    use crate::db::persistence_crash_at as crash;
    let mut x: u64 = 0xD1B5_4A32_D192_ED03;
    let mut r = |n: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x % n
    };
    for run in 0..12 {
        let d = crate::testtmp::dir(&format!("crash-random-{run}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("tapkvm.db");
        let mut last_done = 1000u64;
        {
            let db = Db::open(&path).unwrap();
            db.set_setting("quality.budget_kbps", &last_done.to_string()).unwrap();
            db.flush().unwrap();
        }
        for i in 0..8u64 {
            let v = 1001 + run * 100 + i;
            let step = r(9) as u8; // 0 = no cut; 7, 8 = no cut either
            let db = Db::open(&path).unwrap();
            let got: u64 = db.setting("quality.budget_kbps").unwrap().unwrap().parse().unwrap();
            assert!(got >= last_done, "run {run}: loaded {got}, but {last_done} was saved");
            last_done = got;
            db.set_setting("quality.budget_kbps", &v.to_string()).unwrap();
            crash(step);
            let ok = db.flush().is_ok();
            crash(0);
            if ok {
                last_done = v;
            }
            assert!(no_quarantine(&d).is_empty(), "run {run}: {:?}", no_quarantine(&d));
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}

// ------------------------------------------------------------------ a step back

/// What a table looks like: name -> (type, not null, has a default, part of the key).
fn columns(c: &rusqlite::Connection, table: &str) -> std::collections::BTreeMap<String, (String, bool, bool, bool)> {
    let mut st = c.prepare(&format!("PRAGMA table_info({table})")).unwrap();
    st.query_map([], |r| {
        Ok((r.get(1)?, (r.get(2)?, r.get::<_, i64>(3)? != 0, r.get::<_, Option<String>>(4)?.is_some(), r.get::<_, i64>(5)? != 0)))
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

fn names(c: &rusqlite::Connection, sql: &str) -> Vec<String> {
    c.prepare(sql).unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
}

/// A step back without a database copy, and a kill in the middle of one: the last release opens
/// the database that this version wrote. A version leaves a later format as it is. So each table and column of the last release
/// must still be there with the same meaning, and a new column must not be necessary for it.
#[test]
fn the_last_release_can_use_the_database_of_this_version() {
    let old_path = copy_fixture(LAST_RELEASE);
    let d = crate::testtmp::dir("downgrade-db");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let path = d.join("tapkvm.db");
    {
        let db = Db::open(&path).unwrap();
        let id = db.create_user("ops", &crate::auth::hash_password(FIXTURE_PW).unwrap(), "admin", "").unwrap();
        db.set_totp(id, Some(FIXTURE_TOTP), true).unwrap();
        db.upsert_device(id, "tv", "android", "192.0.2.7").unwrap();
        // A setting and a permission of a later version stay without harm.
        db.set_setting(LATER, "x").unwrap();
        db.exec_raw(&format!("INSERT INTO user_perms(user_id, perm) VALUES ({id}, 'later.permission')")).unwrap();
        for a in ["login", "user.add"] {
            db.audit("ops", "192.0.2.7", a, "x|y", "ok").unwrap();
        }
        db.flush().unwrap();
    }
    let (old, new) = (rusqlite::Connection::open(&old_path).unwrap(), rusqlite::Connection::open(&path).unwrap());
    let tables = "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name";
    let known = names(&old, tables);
    assert!(known.len() >= 12, "{known:?}");
    for t in &known {
        let (was, is) = (columns(&old, t), columns(&new, t));
        for (col, old_col) in &was {
            assert_eq!(is.get(col), Some(old_col), "{t}.{col} is not as {LAST_RELEASE} knows it");
        }
        for (col, (_, not_null, default, key)) in is.iter().filter(|(c, _)| !was.contains_key(*c)) {
            assert!((!not_null || *default) && !key, "{LAST_RELEASE} cannot write a row of {t}: it does not know {col}");
        }
    }
    assert_eq!(names(&new, "SELECT name FROM sqlite_master WHERE type='trigger'"), [] as [&str; 0], "unknown to an older version");
    // The limits of the tables too (UNIQUE, CHECK, REFERENCES): each row of the last release goes in.
    new.execute_batch("PRAGMA foreign_keys=ON; DELETE FROM users; DELETE FROM settings; DELETE FROM audit; DELETE FROM events;").unwrap();
    new.execute("ATTACH ?1 AS was", [old_path.to_str().unwrap()]).unwrap();
    for t in ["users", "devices", "settings", "events", "audit"] {
        let cols = columns(&old, t).into_keys().collect::<Vec<_>>().join(", ");
        let n =
            new.execute(&format!("INSERT INTO main.{t} ({cols}) SELECT {cols} FROM was.{t}"), []).unwrap_or_else(|e| panic!("{t}: {e}"));
        assert!(n > 0, "{t}");
    }
    drop(new);
    let _ = std::fs::remove_dir_all(old_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&d);
}

/// The audit chain and the secrets in a form that the last release checks: written out here as it
/// does it, not with this version's functions.
#[test]
fn the_last_release_can_check_the_audit_trail_of_this_version() {
    use sha2::{Digest, Sha256};
    let d = crate::testtmp::dir("downgrade-audit");
    let _ = std::fs::remove_dir_all(&d);
    let path = d.join("tapkvm.db");
    {
        let db = Db::open(&path).unwrap();
        let id = db.create_user("ops", &crate::auth::hash_password(FIXTURE_PW).unwrap(), "admin", "").unwrap();
        db.set_totp(id, Some(FIXTURE_TOTP), true).unwrap();
        for i in 0..5 {
            db.audit("ops", "192.0.2.7", "user.add", &format!("u{i}"), "ok").unwrap();
        }
        db.flush().unwrap();
    }
    let c = rusqlite::Connection::open(&path).unwrap();
    let mut st = c.prepare("SELECT ts, actor, ip, action, target, result, prev_hash, hash FROM audit ORDER BY id").unwrap();
    let rows: Vec<(i64, [String; 7])> = st
        .query_map([], |r| Ok((r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?])))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(rows.len() >= 5);
    let mut prev = "GENESIS".to_string();
    for (ts, [actor, ip, action, target, result, prev_hash, hash]) in rows {
        assert_eq!(prev_hash, prev);
        prev = hex::encode(Sha256::digest(format!("{prev}|{ts}|{actor}|{ip}|{action}|{target}|{result}")));
        assert_eq!(hash, prev);
    }
    let (secret, pw): (String, String) =
        c.query_row("SELECT totp_secret, pw_hash FROM users WHERE username='ops'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!(secret.starts_with("enc1:"), "the authenticator secret is not sealed");
    assert!(pw.starts_with("$argon2id$v=19$"), "the password hash has another form");
    let _ = std::fs::remove_dir_all(&d);
}

/// config.toml: a setting that the last release knows keeps its type, so that it reads the file of
/// this version. And a file of a later version reads here: what is not known is left out.
#[test]
fn config_files_of_two_versions_read_in_both() {
    use crate::config::Config;
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(LAST_RELEASE).join("config.toml");
    let old: toml::Table = std::fs::read_to_string(fixture).unwrap().parse().unwrap();
    let example = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../deploy/config.example.toml")).unwrap();
    let written = crate::config::with_terminal_policy(&example, true, &["root".into()]).unwrap();
    for (what, text) in
        [("the example", example), ("admin terminal allow", written), ("all settings", toml::to_string(&Config::default()).unwrap())]
    {
        let new: toml::Table = text.parse().unwrap();
        let mut same = 0;
        for (section, keys) in &old {
            for (key, value) in keys.as_table().unwrap() {
                let Some(now) = new.get(section).and_then(|s| s.get(key)) else { continue };
                assert_eq!(now.type_str(), value.type_str(), "{what}: {LAST_RELEASE} does not read [{section}] {key}");
                same += 1;
            }
        }
        assert!(same > 20, "{what}: only {same} settings compared");
    }
    let c: Config =
        toml::from_str("later_too = 1\n[server]\nhttps_port = 8443\nlater = [1]\n[later]\nx = \"y\"\n[terminal]\nlater = true\n").unwrap();
    assert_eq!(c.server.https_port, 8443);
    assert!(!c.terminal.allowed, "an unknown setting opens nothing");
}

/// Going back and going on, as `update-apply.sh` does it: the database of this version, then an
/// older copy, then this one again. This version opens each, and no audit entry is lost.
#[test]
fn a_database_of_a_later_version_opens_and_keeps_what_is_not_known() {
    let d = crate::testtmp::dir("later-db");
    let _ = std::fs::remove_dir_all(&d);
    let path = d.join("tapkvm.db");
    {
        let db = Db::open(&path).unwrap();
        db.create_user("ops", "h", "admin", "").unwrap();
        db.audit("ops", "", "login", "", "ok").unwrap();
        db.exec_raw("ALTER TABLE users ADD COLUMN later TEXT").unwrap();
        db.exec_raw("UPDATE users SET later = 'kept'").unwrap();
        db.exec_raw("CREATE TABLE later (x TEXT)").unwrap();
        db.exec_raw("INSERT INTO later VALUES ('kept')").unwrap();
        db.set_setting(LATER, "kept").unwrap();
        db.flush().unwrap();
    }
    let db = Db::open(&path).unwrap();
    db.create_user("new", "h", "viewer", "").unwrap();
    db.audit("ops", "", "user.add", "new", "ok").unwrap();
    db.flush().unwrap();
    drop(db);
    let db = Db::open(&path).unwrap();
    assert!(db.audit_verify().unwrap().ok);
    assert_eq!(db.list_users().unwrap().len(), 2);
    assert_eq!(db.query_one_string("SELECT later FROM users WHERE username='ops'").unwrap(), "kept");
    assert_eq!(db.query_one_string("SELECT x FROM later").unwrap(), "kept");
    assert_eq!(db.setting(LATER).unwrap().as_deref(), Some("kept"));
    let _ = std::fs::remove_dir_all(&d);
}

/// The video settings of 1.6.0 (D215, D216) in a backup, as the start after the restore reads it.
/// A backup of 1.6.0 brings its own. An older one does not know them, so this box keeps what
/// it has. One without a list of settings (before 1.0.12) brings the defaults and says so.
#[test]
fn a_restore_handles_the_video_settings_of_this_version() {
    use crate::pipeline::{limit::MaxMode, second::SecondStream};
    use crate::restore_sync::{KEY_KNOWN, KEY_VERSION, stamp};
    let d = crate::testtmp::dir("restore-video");
    let keys = ["video.encoder_mode", "video.max_mode", "video.second_stream"];
    let here = ["software", "1080p60", "off"];
    let of_backup = ["nvh264enc", "1440p60", "on"];
    let set = |db: &Db, v: [&str; 3]| keys.iter().zip(v).for_each(|(k, v)| db.set_setting(k, v).unwrap());
    for (case, want) in [("this version", of_backup.map(Some)), ("1.5.1", here.map(Some)), ("no list", [None; 3])] {
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (path, replaced) = (d.join("tapkvm.db"), d.join("tapkvm.db.before-restore"));
        {
            let db = Db::open(&path).unwrap();
            set(&db, here);
            db.flush().unwrap();
        }
        // The root helper keeps the database of this box and puts that of the backup there.
        std::fs::rename(&path, &replaced).unwrap();
        std::fs::remove_file(d.join("tapkvm.db.sha256")).unwrap();
        if case == "no list" {
            std::fs::copy(copy_fixture("1.0.0"), &path).unwrap();
        } else {
            let db = Db::open(&path).unwrap();
            stamp(&db).unwrap();
            if case == "1.5.1" {
                let known: Vec<String> = serde_json::from_str(&db.setting(KEY_KNOWN).unwrap().unwrap()).unwrap();
                let old: Vec<&String> = known.iter().filter(|k| !keys.contains(&k.as_str())).collect();
                assert_eq!(known.len() - old.len(), 3, "each one is in the list of this version");
                db.set_setting(KEY_KNOWN, &serde_json::to_string(&old).unwrap()).unwrap();
                db.set_setting(KEY_VERSION, case).unwrap();
            } else {
                set(&db, of_backup);
            }
            db.flush().unwrap();
        }
        std::fs::write(d.join("restore-result.json"), r#"{"state":"applied","identity":"backup"}"#).unwrap();
        let db = Db::open(&path).unwrap();
        assert!(crate::restore_start::finish(&db, &d, &replaced), "{case}");
        assert_eq!(keys.map(|k| db.setting(k).unwrap()).each_ref().map(|v| v.as_deref()), want, "{case}");
        let said = &db.audit_list(0, None, "restore.merge").unwrap()[0].target;
        assert_eq!(said.contains("video.max_mode"), case != "this version", "{case}: {said}");
        // What the video uses then. Values that are not there are the automatic ones.
        let used = (crate::input::max_mode(&db), crate::input::second_mode(&db));
        let auto = (MaxMode::Auto, SecondStream::Auto);
        assert_eq!(used == auto, case == "no list", "{case}: {used:?}");
    }
    let _ = std::fs::remove_dir_all(&d);
}
