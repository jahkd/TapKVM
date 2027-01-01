//! The format of the database and the steps from an older one (D260).
//!
//! The file has the number of its format (`PRAGMA user_version`), so the database itself says
//! where to start. All releases up to 1.7.0 wrote 0. At the start, TapKVM runs each step after
//! that number in one transaction on the copy in RAM. If one step fails, nothing changes, the
//! file on the disk stays as it was, and the updater goes back to the version before.
//!
//! **To change the tables:** add a step at the end of [`STEPS`]. Never change a released step.
//! The version before must be able to use the new database (a step back): add a table, or a
//! column that can be empty or has a default. Do not rename or remove anything that it uses.

use super::*;

/// One change of the tables: first `sql`, then each column that is missing. A statement that
/// fills a new column goes in the next step.
pub struct Step {
    pub what: &'static str,
    pub sql: &'static str,
    /// Table, column, and the statement that adds it.
    pub columns: &'static [(&'static str, &'static str, &'static str)],
}

/// The format that this version writes.
pub const LATEST: i64 = STEPS.len() as i64;
/// How long the copy of the database from before the last change stays.
const KEEP_COPY: Duration = Duration::from_secs(30 * 86_400);

/// Step 1 is for a new database and for each release up to 1.7.0, whatever tables it has.
pub const STEPS: &[Step] = &[
    Step {
        what: "the tables of 1.0.0 to 1.7.0",
        sql: TABLES,
        columns: &[
            ("users", "totp_secret", "ALTER TABLE users ADD COLUMN totp_secret TEXT"),
            ("users", "totp_enabled", "ALTER TABLE users ADD COLUMN totp_enabled INTEGER NOT NULL DEFAULT 0"),
            ("users", "totp_last_step", "ALTER TABLE users ADD COLUMN totp_last_step INTEGER NOT NULL DEFAULT 0"),
        ],
    },
    Step { what: "the stream reports of the devices (D263)", sql: DEVICE_REPORTS, columns: &[] },
];

/// One row for each connection of a device whose person allows it. `started` and `ended`: ms since
/// 1970. `reports`: how many stream reports came. `body`: JSON, for a person to read.
const DEVICE_REPORTS: &str = r#"
CREATE TABLE IF NOT EXISTS device_reports (
    id        INTEGER PRIMARY KEY,
    device_id INTEGER NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    started   INTEGER NOT NULL,
    ended     INTEGER NOT NULL,
    reports   INTEGER NOT NULL,
    body      TEXT NOT NULL,
    UNIQUE (device_id, started)
);
"#;

const TABLES: &str = r#"
CREATE TABLE IF NOT EXISTS users (
    id        INTEGER PRIMARY KEY,
    username  TEXT NOT NULL UNIQUE COLLATE NOCASE,
    pw_hash   TEXT NOT NULL,
    role      TEXT NOT NULL CHECK (role IN ('admin','viewer')),
    disabled  INTEGER NOT NULL DEFAULT 0,
    note      TEXT NOT NULL DEFAULT '',
    created   INTEGER NOT NULL
);
-- Permission groups (D49). Built-in groups (id < 100) get their permissions
-- from perm.rs; `perms` is only used for custom groups.
CREATE TABLE IF NOT EXISTS perm_groups (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE COLLATE NOCASE,
    description TEXT NOT NULL DEFAULT '',
    perms       TEXT NOT NULL DEFAULT '',
    created     INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS user_groups (
    user_id  INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    group_id INTEGER NOT NULL REFERENCES perm_groups(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, group_id)
);
-- Extra permissions granted to one user on top of their groups.
CREATE TABLE IF NOT EXISTS user_perms (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    perm    TEXT NOT NULL,
    PRIMARY KEY (user_id, perm)
);
CREATE TABLE IF NOT EXISTS devices (
    id        INTEGER PRIMARY KEY,
    user_id   INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name      TEXT NOT NULL,
    platform  TEXT NOT NULL,
    created   INTEGER NOT NULL,
    last_seen INTEGER NOT NULL,
    last_ip   TEXT NOT NULL DEFAULT '',
    revoked   INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    device_id  INTEGER REFERENCES devices(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,
    csrf       TEXT NOT NULL DEFAULT '',
    created    INTEGER NOT NULL,
    expires    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS sessions_expires ON sessions(expires);
CREATE TABLE IF NOT EXISTS events (
    id      INTEGER PRIMARY KEY,
    ts      INTEGER NOT NULL,
    level   TEXT NOT NULL,
    source  TEXT NOT NULL,
    message TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS events_ts ON events(ts);
CREATE TABLE IF NOT EXISTS audit (
    id        INTEGER PRIMARY KEY,
    ts        INTEGER NOT NULL,
    actor     TEXT NOT NULL,
    ip        TEXT NOT NULL,
    action    TEXT NOT NULL,
    target    TEXT NOT NULL,
    result    TEXT NOT NULL,
    prev_hash TEXT NOT NULL,
    hash      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS audit_ts ON audit(ts);
CREATE TABLE IF NOT EXISTS notices (
    id       INTEGER PRIMARY KEY,
    kind     TEXT NOT NULL,
    actor    TEXT NOT NULL,
    perm     TEXT NOT NULL,
    key      TEXT NOT NULL,
    title    TEXT NOT NULL,
    link     TEXT NOT NULL,
    state    TEXT NOT NULL,
    step     TEXT NOT NULL DEFAULT '',
    progress INTEGER,
    result   TEXT NOT NULL DEFAULT '',
    count    INTEGER NOT NULL DEFAULT 1,
    created  INTEGER NOT NULL,
    updated  INTEGER NOT NULL,
    finished INTEGER
);
CREATE INDEX IF NOT EXISTS notices_updated ON notices(updated);
CREATE TABLE IF NOT EXISTS notice_marks (
    notice_id INTEGER NOT NULL,
    user_id   INTEGER NOT NULL,
    read      INTEGER NOT NULL DEFAULT 0,
    dismissed INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (notice_id, user_id)
);
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ha_logins (
    id        INTEGER PRIMARY KEY,
    label     TEXT NOT NULL,
    username  TEXT NOT NULL UNIQUE,
    ha1       TEXT NOT NULL,
    created   INTEGER NOT NULL,
    last_used INTEGER NOT NULL DEFAULT 0,
    last_ip   TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS recovery_codes (
    user_id   INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    code_hash TEXT NOT NULL,
    used      INTEGER,
    PRIMARY KEY (user_id, code_hash)
);
"#;

/// The number in the file. 0: a new database, or one of a release up to 1.7.0.
pub fn format_of(c: &Connection) -> Result<i64> {
    Ok(c.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// Run the steps after the number in the database, all or none. Gives the number before and after.
/// A database of a later version keeps its number and its tables: nothing runs.
pub fn run(c: &Connection, steps: &[Step]) -> Result<(i64, i64)> {
    let (from, to) = (format_of(c)?, steps.len() as i64);
    anyhow::ensure!(from >= 0, "the number of the format is {from}");
    if from >= to {
        return Ok((from, from));
    }
    // SQLite can change the keys check only outside a transaction. A step may make a table again.
    c.execute_batch("PRAGMA foreign_keys=OFF")?;
    let loose = |c: &Connection| -> Result<i64> { Ok(c.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?) };
    let work = || -> Result<()> {
        let tx = c.unchecked_transaction()?;
        let before = loose(&tx)?;
        for (n, s) in (1..).zip(steps).skip(from as usize) {
            one(&tx, s).with_context(|| format!("step {n} ({})", s.what))?;
        }
        anyhow::ensure!(loose(&tx)? <= before, "rows lost the row that they reference");
        tx.pragma_update(None, "user_version", to)?;
        Ok(tx.commit()?)
    };
    let done = work();
    c.execute_batch("PRAGMA foreign_keys=ON")?;
    done.map(|()| (from, to))
}

fn one(c: &Connection, s: &Step) -> Result<()> {
    c.execute_batch(s.sql)?;
    for (table, column, sql) in s.columns {
        let there: i64 = c.query_row("SELECT count(*) FROM pragma_table_info(?1) WHERE name=?2", [table, column], |r| r.get(0))?;
        if there == 0 {
            c.execute_batch(sql)?;
        }
    }
    Ok(())
}

/// The copy of the database from before the last change of the format.
pub fn copy_of(path: &Path) -> PathBuf {
    with_suffix(path, ".before-update")
}

/// Before the steps: keep the file `loaded` as it is now next to the database. After a month the
/// copy goes, because it has the accounts of that time. A copy that fails does not stop the
/// start: the file itself changes only with the first save.
pub(super) fn before(path: &Path, loaded: &Path, from: i64) {
    let copy = copy_of(path);
    if from < LATEST {
        let write = || -> Result<()> {
            use std::io::Write;
            let mut f = create_with(&copy, 0o600)?;
            f.write_all(&std::fs::read(loaded)?)?;
            Ok(f.sync_all()?)
        };
        if let Err(e) = write() {
            tracing::warn!("no copy of the database from before the change: {e:#}");
            let _ = std::fs::remove_file(&copy);
        }
    } else if from > LATEST {
        tracing::warn!("the database is from a later version (format {from}, this version has {LATEST}). TapKVM uses it as it is");
    }
    let old = |m: std::fs::Metadata| m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > KEEP_COPY);
    if std::fs::symlink_metadata(&copy).is_ok_and(old) {
        let _ = std::fs::remove_file(&copy);
    }
}
