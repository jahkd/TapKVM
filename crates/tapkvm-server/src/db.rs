//! Storage: SQLite **in RAM**, flushed to the SD card with verification
//! (DECISIONS.md D31, D32, D33).
//!
//! ## Lifecycle
//! * [`Db::open`] creates an in-memory database and loads `<data_dir>/tapkvm.db`
//!   into it — only after the file's SHA-256 matches its sidecar
//!   `tapkvm.db.sha256` and SQLite's `quick_check` passes. Otherwise it tries the
//!   previous generation `tapkvm.db.prev`, and failing that starts empty (bad files
//!   are kept as `*.corrupt-<unix>`).
//! * [`Db::flush`] serialises the RAM database while holding the DB lock (new
//!   writes simply wait those few milliseconds — they are "buffered"), then,
//!   outside the lock: hash → write `tapkvm.db.tmp` → fsync → **read back and
//!   verify the hash** → rotate `tapkvm.db` to `tapkvm.db.prev` → rename → write the
//!   sidecar → fsync the directory. Unchanged databases are not rewritten.
//! * Writers of security-relevant data call [`Db::mark_critical`]; the flusher
//!   task writes those within 10 s. Everything else (logs) is flushed every
//!   10 minutes and at shutdown.
//!
//! ## Tables
//! `users` (argon2id hashes, optional TOTP), `devices`, `sessions` (device
//! tokens only — web sessions are RAM-only), `events` (operational log, all
//! levels), `audit` (hash-chained trail), `settings`.

use crate::events::Event;
use anyhow::{Context, Result};
use rusqlite::{Connection, MAIN_DB, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const SCHEMA: &str = r#"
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

/// Columns added after the first schema version (idempotent migrations).
const MIGRATIONS: &[(&str, &str, &str)] = &[
    ("users", "totp_secret", "ALTER TABLE users ADD COLUMN totp_secret TEXT"),
    ("users", "totp_enabled", "ALTER TABLE users ADD COLUMN totp_enabled INTEGER NOT NULL DEFAULT 0"),
    ("users", "totp_last_step", "ALTER TABLE users ADD COLUMN totp_last_step INTEGER NOT NULL DEFAULT 0"),
];

const GENESIS: &str = "GENESIS";

pub struct Db {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
    flushed_changes: AtomicU64,
    critical_since: Mutex<Option<Instant>>,
    flush_lock: Mutex<()>,
}

/// One permission group, for the GUI and CLI.
#[derive(Debug, Clone, Serialize)]
pub struct GroupRow {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub builtin: bool,
    pub perms: Vec<&'static str>,
    pub members: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    #[serde(skip)]
    pub pw_hash: String,
    pub role: String,
    pub disabled: bool,
    pub note: String,
    pub created: i64,
    pub totp_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct HaLogin {
    pub id: i64,
    pub label: String,
    pub username: String,
    #[serde(skip)]
    pub ha1: String,
    pub created: i64,
    pub last_used: i64,
    pub last_ip: String,
}

impl HaLogin {
    fn from_row(r: &rusqlite::Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?,
            label: r.get(1)?,
            username: r.get(2)?,
            ha1: r.get(3)?,
            created: r.get(4)?,
            last_used: r.get(5)?,
            last_ip: r.get(6)?,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Device {
    pub id: i64,
    pub user_id: i64,
    pub username: String,
    pub name: String,
    pub platform: String,
    pub created: i64,
    pub last_seen: i64,
    pub last_ip: String,
    pub revoked: bool,
}

#[derive(Debug, Clone)]
pub struct Session {
    pub user_id: i64,
    pub username: String,
    pub role: String,
    pub device_id: Option<i64>,
    pub kind: String,
    pub csrf: String,
    #[allow(dead_code)]
    pub expires: i64,
    /// Elevated ("sudo") until this instant (web sessions only, D30).
    pub elevated: bool,
    /// The user's effective permissions, read on every lookup (D49) so
    /// changes apply at once. App (device) tokens only ever use `stream.view`.
    pub perms: crate::perm::PermSet,
    /// Stream tokens: hash of the web session that issued them, so signing
    /// out (or idling out) also ends the browser preview and remote control.
    pub parent: Option<String>,
}

/// A persisted app sign-in (G4 sessions view).
#[derive(Debug, Clone, Serialize)]
pub struct DeviceSession {
    pub id: String,
    pub user_id: i64,
    pub username: String,
    pub device_id: Option<i64>,
    pub device: String,
    pub platform: String,
    pub created: i64,
    pub expires: i64,
    pub last_seen: i64,
    pub last_ip: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AuditRow {
    pub id: i64,
    pub ts: i64,
    pub actor: String,
    pub ip: String,
    pub action: String,
    pub target: String,
    pub result: String,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AuditCheck {
    pub ok: bool,
    pub rows: u64,
    pub first_bad_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub enum FlushResult {
    /// Nothing changed since the last flush.
    Unchanged,
    /// Written and verified.
    Written { bytes: usize, sha256: String },
    /// In-memory database without a file (tests).
    NoFile,
}

/// Exclusive lock on `<data_dir>/tapkvm.lock` held by the running server for its
/// whole lifetime. Offline tools (`admin --offline`, `init`) take it too, so the
/// database file is never edited underneath a server whose RAM copy would later
/// overwrite those edits. `Ok(None)` = someone else holds it.
pub struct DataLock {
    #[allow(dead_code)]
    file: std::fs::File,
}

impl DataLock {
    pub fn try_acquire(data_dir: &Path) -> Result<Option<Self>> {
        std::fs::create_dir_all(data_dir)?;
        let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(data_dir.join("tapkvm.lock"))?;
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // SAFETY: valid fd; LOCK_NB makes this non-blocking.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                return Ok(None);
            }
        }
        Ok(Some(Self { file }))
    }
}

/// The time used for pruning: the wall clock, but never more than the real
/// time elapsed (`elapsed_s`, monotonic) plus an hour past the previous prune's
/// time (`basis`). A clock pushed years ahead (rogue NTP) then only advances
/// pruning at the speed of real time.
pub fn prune_clock(wall: i64, basis: Option<i64>, elapsed_s: i64) -> i64 {
    match basis {
        Some(b) if b <= wall => wall.min(b + elapsed_s.max(0) + 3600),
        _ => wall,
    }
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn sha256_hex(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

fn row_user(r: &rusqlite::Row) -> rusqlite::Result<User> {
    Ok(User {
        id: r.get(0)?,
        username: r.get(1)?,
        pw_hash: r.get(2)?,
        role: r.get(3)?,
        disabled: r.get::<_, i64>(4)? != 0,
        note: r.get(5)?,
        created: r.get(6)?,
        totp_enabled: r.get::<_, i64>(7)? != 0,
    })
}

const USER_COLS: &str = "id, username, pw_hash, role, disabled, note, created, totp_enabled";

fn sidecar(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".sha256");
    PathBuf::from(s)
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Check a DB file against its sidecar hash. `Ok(false)` = mismatch.
fn verify_file(p: &Path) -> Result<bool> {
    let bytes = std::fs::read(p)?;
    match std::fs::read_to_string(sidecar(p)) {
        Ok(h) => Ok(h.split_whitespace().next() == Some(sha256_hex(&bytes).as_str())),
        // No sidecar (e.g. first install or legacy file): accept, quick_check decides.
        Err(_) => Ok(true),
    }
}

impl Db {
    /// Open (load into RAM) the database file at `path`.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut conn = Connection::open_in_memory()?;
        let prev = with_suffix(path, ".prev");
        let mut loaded = false;
        for cand in [path.to_path_buf(), prev.clone()] {
            if !cand.exists() {
                continue;
            }
            let good = verify_file(&cand).unwrap_or(false)
                && conn.restore(MAIN_DB, &cand, None::<fn(rusqlite::backup::Progress)>).is_ok()
                && conn.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0)).map(|s| s == "ok").unwrap_or(false);
            if good {
                if cand != path {
                    tracing::error!("database {} failed verification; loaded previous generation {}", path.display(), cand.display());
                }
                loaded = true;
                break;
            }
            let bad = with_suffix(&cand, &format!(".corrupt-{}", unix_now()));
            tracing::error!("database file {} failed verification; kept as {}", cand.display(), bad.display());
            let _ = std::fs::rename(&cand, &bad);
            conn = Connection::open_in_memory()?;
        }
        if !loaded && (path.exists() || prev.exists()) {
            tracing::error!("no valid database found; starting with an empty one");
        }
        let db = Self::init(conn, Some(path.to_path_buf()))?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, None)
    }

    fn init(conn: Connection, path: Option<PathBuf>) -> Result<Self> {
        conn.execute_batch("PRAGMA journal_mode=MEMORY; PRAGMA foreign_keys=ON; PRAGMA temp_store=MEMORY;")?;
        conn.execute_batch(SCHEMA)?;
        for (table, col, sql) in MIGRATIONS {
            let exists: bool = conn
                .prepare(&format!("PRAGMA table_info({table})"))?
                .query_map([], |r| r.get::<_, String>(1))?
                .filter_map(|x| x.ok())
                .any(|c| c == *col);
            if !exists {
                conn.execute_batch(sql)?;
            }
        }
        // Built-in permission groups, and (once) existing users into the group
        // matching their old role: admin -> Administrator, viewer -> Viewer.
        for g in crate::perm::BUILTINS {
            conn.execute(
                "INSERT INTO perm_groups(id, name, description, created) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET name=excluded.name, description=excluded.description",
                params![g.id, g.name, g.description, unix_now()],
            )?;
        }
        let migrated: Option<String> =
            conn.query_row("SELECT value FROM settings WHERE key='perm.migrated'", [], |r| r.get(0)).optional()?;
        if migrated.is_none() {
            conn.execute_batch(&format!(
                "INSERT OR IGNORE INTO user_groups(user_id, group_id)
                   SELECT id, CASE role WHEN 'admin' THEN {} ELSE {} END FROM users;
                 INSERT OR REPLACE INTO settings(key, value) VALUES ('perm.migrated', '1');",
                crate::perm::ADMINISTRATOR.id,
                crate::perm::VIEWER.id
            ))?;
        }
        let db = Self {
            conn: Mutex::new(conn),
            path,
            flushed_changes: AtomicU64::new(u64::MAX),
            critical_since: Mutex::new(None),
            flush_lock: Mutex::new(()),
        };
        Ok(db)
    }

    fn c(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    // ------------------------------------------------------------ persistence

    /// Security-relevant data changed: flush within ~10 s.
    pub fn mark_critical(&self) {
        let mut c = self.critical_since.lock().unwrap();
        if c.is_none() {
            *c = Some(Instant::now());
        }
    }

    /// True if a critical change has waited at least `after`.
    pub fn critical_due(&self, after: Duration) -> bool {
        self.critical_since.lock().unwrap().is_some_and(|t| t.elapsed() >= after)
    }

    /// Serialise the RAM DB and write it to disk with verification (see module docs).
    pub fn flush(&self) -> Result<FlushResult> {
        let Some(path) = self.path.clone() else { return Ok(FlushResult::NoFile) };
        let _only_one = self.flush_lock.lock().unwrap();
        // 1. Consistent snapshot. Writers wait on the DB lock for these few ms.
        //    The "security change pending" flag is taken while the DB lock is
        //    held: a writer blocked on the lock marks it again afterwards, so
        //    its change (not in this snapshot) still gets its 10 s flush.
        let (bytes, changes, was_critical) = {
            let mut c = self.c();
            let d = c.serialize(MAIN_DB)?;
            let was = self.critical_since.lock().unwrap().take();
            (d.to_vec(), c.total_changes(), was)
        };
        let r = self.write_snapshot(&path, bytes, changes);
        if r.is_err()
            && let Some(t) = was_critical
        {
            // Failed: keep the pending flag so the 10 s retry happens.
            let mut cs = self.critical_since.lock().unwrap();
            if cs.is_none() {
                *cs = Some(t);
            }
        }
        r
    }

    fn write_snapshot(&self, path: &Path, bytes: Vec<u8>, changes: u64) -> Result<FlushResult> {
        let path = path.to_path_buf();
        if changes == self.flushed_changes.load(Ordering::Relaxed) && path.exists() {
            return Ok(FlushResult::Unchanged);
        }
        let hash = sha256_hex(&bytes);
        let tmp = with_suffix(&path, ".tmp");
        // 2. Write + fsync, 3. read back + verify (retry once on mismatch).
        let mut ok = false;
        for _ in 0..2 {
            {
                use std::io::Write;
                let mut f = std::fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
                f.write_all(&bytes)?;
                f.sync_all()?;
            }
            if sha256_hex(&std::fs::read(&tmp)?) == hash {
                ok = true;
                break;
            }
            tracing::error!("database flush verification failed (read-back hash mismatch); retrying");
        }
        if !ok {
            let _ = std::fs::remove_file(&tmp);
            anyhow::bail!("database flush verification failed twice; previous file kept");
        }
        // 4. Rotate generations, 5. install, 6. sidecar, 7. fsync dir.
        if path.exists() {
            std::fs::rename(&path, with_suffix(&path, ".prev"))?;
            let _ = std::fs::rename(sidecar(&path), sidecar(&with_suffix(&path, ".prev")));
        }
        std::fs::rename(&tmp, &path)?;
        let side_tmp = with_suffix(&sidecar(&path), ".tmp");
        std::fs::write(&side_tmp, format!("{hash}  tapkvm.db\n"))?;
        std::fs::rename(&side_tmp, sidecar(&path))?;
        if let Some(dir) = path.parent()
            && let Ok(d) = std::fs::File::open(dir)
        {
            let _ = d.sync_all();
        }
        self.flushed_changes.store(changes, Ordering::Relaxed);
        Ok(FlushResult::Written { bytes: bytes.len(), sha256: hash })
    }

    /// Consistent copy of the RAM DB (for backups).
    pub fn snapshot_to(&self, dest: &Path) -> Result<()> {
        let bytes = self.c().serialize(MAIN_DB)?.to_vec();
        std::fs::write(dest, bytes)?;
        Ok(())
    }

    // ------------------------------------------------------------------ users
    /// Create a user. `role` (`admin`/`viewer`) picks the starting group
    /// (Administrator/Viewer); change groups later with [`Db::set_user_groups`].
    pub fn create_user(&self, username: &str, pw_hash: &str, role: &str, note: &str) -> Result<i64> {
        let id = {
            let c = self.c();
            c.execute(
                "INSERT INTO users(username, pw_hash, role, note, created) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![username, pw_hash, role, note, unix_now()],
            )?;
            let id = c.last_insert_rowid();
            let g = if role == "admin" { crate::perm::ADMINISTRATOR.id } else { crate::perm::VIEWER.id };
            c.execute("INSERT OR IGNORE INTO user_groups(user_id, group_id) VALUES (?1, ?2)", params![id, g])?;
            id
        };
        self.mark_critical();
        Ok(id)
    }

    pub fn user_by_name(&self, username: &str) -> Result<Option<User>> {
        Ok(self.c().query_row(&format!("SELECT {USER_COLS} FROM users WHERE username = ?1"), [username], row_user).optional()?)
    }

    pub fn user_by_id(&self, id: i64) -> Result<Option<User>> {
        Ok(self.c().query_row(&format!("SELECT {USER_COLS} FROM users WHERE id = ?1"), [id], row_user).optional()?)
    }

    pub fn list_users(&self) -> Result<Vec<User>> {
        let c = self.c();
        let mut st = c.prepare(&format!("SELECT {USER_COLS} FROM users ORDER BY role, username"))?;
        let v = st.query_map([], row_user)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    /// Enabled users who can manage users ([`Perm::UsersManage`]). Used to
    /// refuse changes that would leave nobody able to manage users.
    ///
    /// [`Perm::UsersManage`]: crate::perm::Perm::UsersManage
    pub fn count_admins(&self) -> Result<i64> {
        let ids: Vec<i64> = {
            let c = self.c();
            let mut st = c.prepare("SELECT id FROM users WHERE disabled=0")?;
            st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let mut n = 0;
        for id in ids {
            if self.is_user_manager(id)? {
                n += 1;
            }
        }
        Ok(n)
    }

    // ------------------------------------------------------------ permissions
    /// Does this user (enabled or not) hold `users.manage`?
    pub fn is_user_manager(&self, id: i64) -> Result<bool> {
        Ok(self.user_perms(id)?.contains(&crate::perm::Perm::UsersManage))
    }

    /// Group ids of a user.
    pub fn user_group_ids(&self, id: i64) -> Result<Vec<i64>> {
        let c = self.c();
        let mut st = c.prepare("SELECT group_id FROM user_groups WHERE user_id=?1 ORDER BY group_id")?;
        Ok(st.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Permissions granted directly to a user (on top of their groups).
    pub fn user_direct_perms(&self, id: i64) -> Result<crate::perm::PermSet> {
        let c = self.c();
        let mut st = c.prepare("SELECT perm FROM user_perms WHERE user_id=?1")?;
        let v: Vec<String> = st.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(v.iter().filter_map(|k| crate::perm::Perm::parse(k)).collect())
    }

    /// Effective permissions: every group's plus the direct ones.
    pub fn user_perms(&self, id: i64) -> Result<crate::perm::PermSet> {
        let mut p = self.user_direct_perms(id)?;
        for g in self.user_group_ids(id)? {
            p.extend(self.group_perms(g)?);
        }
        Ok(p)
    }

    /// A group's permissions (built-ins from perm.rs, custom from the table).
    pub fn group_perms(&self, id: i64) -> Result<crate::perm::PermSet> {
        if id < crate::perm::FIRST_CUSTOM_GROUP {
            return Ok(crate::perm::builtin_perms(id));
        }
        let s: Option<String> = self.c().query_row("SELECT perms FROM perm_groups WHERE id=?1", [id], |r| r.get(0)).optional()?;
        Ok(s.map(|s| crate::perm::parse_list(&s)).unwrap_or_default())
    }

    /// All groups: (id, name, description, permissions, member count).
    pub fn list_groups(&self) -> Result<Vec<GroupRow>> {
        let rows: Vec<(i64, String, String)> = {
            let c = self.c();
            let mut st = c.prepare("SELECT id, name, description FROM perm_groups ORDER BY id")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
        };
        let mut out = vec![];
        for (id, name, description) in rows {
            let members: i64 = self.c().query_row("SELECT COUNT(*) FROM user_groups WHERE group_id=?1", [id], |r| r.get(0))?;
            let perms = self.group_perms(id)?;
            out.push(GroupRow {
                id,
                name,
                description,
                builtin: id < crate::perm::FIRST_CUSTOM_GROUP,
                perms: crate::perm::keys(&perms),
                members,
            });
        }
        Ok(out)
    }

    /// Create a custom group; returns its id (>= FIRST_CUSTOM_GROUP).
    pub fn create_group(&self, name: &str, description: &str, perms: &crate::perm::PermSet) -> Result<i64> {
        let id = {
            let c = self.c();
            let next: i64 = c
                .query_row("SELECT MAX(id) FROM perm_groups", [], |r| r.get::<_, Option<i64>>(0))?
                .unwrap_or(0)
                .max(crate::perm::FIRST_CUSTOM_GROUP - 1)
                + 1;
            c.execute(
                "INSERT INTO perm_groups(id, name, description, perms, created) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![next, name, description, crate::perm::to_list(perms), unix_now()],
            )?;
            next
        };
        self.mark_critical();
        Ok(id)
    }

    /// Change a custom group (built-ins are refused by the caller).
    pub fn update_group(&self, id: i64, name: &str, description: &str, perms: &crate::perm::PermSet) -> Result<()> {
        self.exec_critical(
            "UPDATE perm_groups SET name=?2, description=?3, perms=?4 WHERE id=?1",
            params![id, name, description, crate::perm::to_list(perms)],
        )?;
        Ok(())
    }

    pub fn delete_group(&self, id: i64) -> Result<()> {
        self.exec_critical("DELETE FROM perm_groups WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn group_exists(&self, id: i64) -> Result<bool> {
        Ok(self.c().query_row("SELECT COUNT(*) FROM perm_groups WHERE id=?1", [id], |r| r.get::<_, i64>(0))? > 0)
    }

    /// Replace a user's groups and direct permissions in one go, and keep the
    /// legacy `role` column in step (admin = in the Administrator group).
    pub fn set_user_access(&self, id: i64, groups: &[i64], direct: &crate::perm::PermSet) -> Result<()> {
        {
            let mut c = self.c();
            let tx = c.transaction()?;
            tx.execute("DELETE FROM user_groups WHERE user_id=?1", [id])?;
            for g in groups {
                tx.execute("INSERT OR IGNORE INTO user_groups(user_id, group_id) VALUES (?1, ?2)", params![id, g])?;
            }
            tx.execute("DELETE FROM user_perms WHERE user_id=?1", [id])?;
            for p in direct {
                tx.execute("INSERT INTO user_perms(user_id, perm) VALUES (?1, ?2)", params![id, p.key()])?;
            }
            tx.execute("UPDATE users SET role=?2 WHERE id=?1", params![id, crate::perm::legacy_role(groups)])?;
            tx.commit()?;
        }
        self.mark_critical();
        Ok(())
    }

    fn exec_critical(&self, sql: &str, p: impl rusqlite::Params) -> Result<usize> {
        let n = self.c().execute(sql, p)?;
        self.mark_critical();
        Ok(n)
    }

    pub fn set_password(&self, id: i64, pw_hash: &str) -> Result<()> {
        self.exec_critical("UPDATE users SET pw_hash=?2 WHERE id=?1", params![id, pw_hash])?;
        Ok(())
    }

    pub fn set_disabled(&self, id: i64, disabled: bool) -> Result<()> {
        self.exec_critical("UPDATE users SET disabled=?2 WHERE id=?1", params![id, disabled as i64])?;
        Ok(())
    }

    /// Legacy role change (CLI `admin user role`, older GUI): `admin` adds the
    /// Administrator group, `viewer` removes it (and adds Viewer if no group is
    /// left). Other groups and direct permissions are kept.
    pub fn set_role(&self, id: i64, role: &str) -> Result<()> {
        let mut groups = self.user_group_ids(id)?;
        let direct = self.user_direct_perms(id)?;
        let admin = crate::perm::ADMINISTRATOR.id;
        if role == "admin" {
            if !groups.contains(&admin) {
                groups.push(admin);
            }
        } else {
            groups.retain(|g| *g != admin);
            if groups.is_empty() {
                groups.push(crate::perm::VIEWER.id);
            }
        }
        self.set_user_access(id, &groups, &direct)
    }

    pub fn set_note(&self, id: i64, note: &str) -> Result<()> {
        self.exec_critical("UPDATE users SET note=?2 WHERE id=?1", params![id, note])?;
        Ok(())
    }

    pub fn delete_user(&self, id: i64) -> Result<()> {
        self.exec_critical("DELETE FROM users WHERE id=?1", [id])?;
        Ok(())
    }

    // ------------------------------------------------------------------- TOTP
    /// (secret, enabled, last used step)
    pub fn totp(&self, id: i64) -> Result<(Option<String>, bool, i64)> {
        Ok(self.c().query_row("SELECT totp_secret, totp_enabled, totp_last_step FROM users WHERE id=?1", [id], |r| {
            Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get(2)?))
        })?)
    }

    pub fn set_totp(&self, id: i64, secret: Option<&str>, enabled: bool) -> Result<()> {
        if !enabled {
            // Recovery codes belong to one TOTP enrolment (G3).
            self.exec_critical("DELETE FROM recovery_codes WHERE user_id=?1", [id])?;
        }
        self.exec_critical(
            "UPDATE users SET totp_secret=?2, totp_enabled=?3, totp_last_step=0 WHERE id=?1",
            params![id, secret, enabled as i64],
        )?;
        Ok(())
    }

    /// After the clock moved backwards: no "last used step" may lie in the future.
    pub fn clamp_totp_steps(&self, now_step: i64) -> Result<usize> {
        self.exec_critical("UPDATE users SET totp_last_step=?1 WHERE totp_last_step > ?1", [now_step])
    }

    pub fn set_totp_last_step(&self, id: i64, step: i64) -> Result<()> {
        self.exec_critical("UPDATE users SET totp_last_step=?2 WHERE id=?1", params![id, step])?;
        Ok(())
    }

    // --------------------------------------------------------- recovery codes
    /// Replace the user's TOTP recovery codes with these SHA-256 hashes (G3).
    pub fn set_recovery_codes(&self, user_id: i64, hashes: &[String]) -> Result<()> {
        let mut c = self.c();
        let tx = c.transaction()?;
        tx.execute("DELETE FROM recovery_codes WHERE user_id=?1", [user_id])?;
        for h in hashes {
            tx.execute("INSERT INTO recovery_codes(user_id, code_hash) VALUES (?1, ?2)", params![user_id, h])?;
        }
        tx.commit()?;
        drop(c);
        self.mark_critical();
        Ok(())
    }

    /// Consume an unused recovery code. Returns true if it was valid.
    pub fn use_recovery_code(&self, user_id: i64, hash: &str) -> Result<bool> {
        let n = self.exec_critical(
            "UPDATE recovery_codes SET used=?3 WHERE user_id=?1 AND code_hash=?2 AND used IS NULL",
            params![user_id, hash, unix_now()],
        )?;
        Ok(n == 1)
    }

    pub fn recovery_codes_left(&self, user_id: i64) -> Result<i64> {
        Ok(self.c().query_row("SELECT COUNT(*) FROM recovery_codes WHERE user_id=?1 AND used IS NULL", [user_id], |r| r.get(0))?)
    }

    // -------------------------------------------------- Home Assistant (D43)
    /// Create a stream-only login for Home Assistant. `ha1` is the RTSP Digest
    /// hash MD5(username:realm:password); the password itself is never stored.
    pub fn create_ha_login(&self, label: &str, username: &str, ha1: &str) -> Result<i64> {
        let id = {
            let c = self.c();
            c.execute(
                "INSERT INTO ha_logins(label, username, ha1, created) VALUES (?1, ?2, ?3, ?4)",
                params![label, username, ha1, unix_now()],
            )?;
            c.last_insert_rowid()
        };
        self.mark_critical();
        Ok(id)
    }

    pub fn ha_logins(&self) -> Result<Vec<HaLogin>> {
        let c = self.c();
        let mut st = c.prepare("SELECT id, label, username, ha1, created, last_used, last_ip FROM ha_logins ORDER BY id")?;
        let rows = st.query_map([], HaLogin::from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn ha_login_by_username(&self, username: &str) -> Result<Option<HaLogin>> {
        Ok(self
            .c()
            .query_row(
                "SELECT id, label, username, ha1, created, last_used, last_ip FROM ha_logins WHERE username=?1",
                [username],
                HaLogin::from_row,
            )
            .optional()?)
    }

    /// Delete (revoke) a Home Assistant login. Returns false if it did not exist.
    pub fn delete_ha_login(&self, id: i64) -> Result<bool> {
        let n = self.exec_critical("DELETE FROM ha_logins WHERE id=?1", params![id])?;
        Ok(n == 1)
    }

    /// Note a successful connection (not critical: flushed with the next normal write).
    pub fn touch_ha_login(&self, id: i64, ip: &str) -> Result<()> {
        self.c().execute("UPDATE ha_logins SET last_used=?2, last_ip=?3 WHERE id=?1", params![id, unix_now(), ip])?;
        Ok(())
    }

    // ---------------------------------------------------------------- devices
    /// Find the user's device with this name+platform, or create it.
    pub fn upsert_device(&self, user_id: i64, name: &str, platform: &str, ip: &str) -> Result<Device> {
        let now = unix_now();
        let id = {
            let c = self.c();
            let existing: Option<i64> = c
                .query_row(
                    "SELECT id FROM devices WHERE user_id=?1 AND name=?2 AND platform=?3 AND revoked=0",
                    params![user_id, name, platform],
                    |r| r.get(0),
                )
                .optional()?;
            match existing {
                Some(id) => {
                    c.execute("UPDATE devices SET last_seen=?2, last_ip=?3 WHERE id=?1", params![id, now, ip])?;
                    id
                }
                None => {
                    c.execute(
                        "INSERT INTO devices(user_id, name, platform, created, last_seen, last_ip) VALUES (?1,?2,?3,?4,?4,?5)",
                        params![user_id, name, platform, now, ip],
                    )?;
                    c.last_insert_rowid()
                }
            }
        };
        self.mark_critical();
        Ok(self.device(id)?.expect("device just written"))
    }

    pub fn device(&self, id: i64) -> Result<Option<Device>> {
        Ok(self
            .c()
            .query_row(
                "SELECT d.id, d.user_id, u.username, d.name, d.platform, d.created, d.last_seen, d.last_ip, d.revoked
                 FROM devices d JOIN users u ON u.id = d.user_id WHERE d.id=?1",
                [id],
                row_device,
            )
            .optional()?)
    }

    pub fn list_devices(&self) -> Result<Vec<Device>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT d.id, d.user_id, u.username, d.name, d.platform, d.created, d.last_seen, d.last_ip, d.revoked
             FROM devices d JOIN users u ON u.id = d.user_id ORDER BY d.revoked, d.last_seen DESC",
        )?;
        let v = st.query_map([], row_device)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    /// Batched `last_seen` updates (RAM only until the next flush).
    pub fn flush_last_seen(&self, items: &[(i64, i64, String)]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let mut c = self.c();
        let tx = c.transaction()?;
        {
            let mut st = tx.prepare("UPDATE devices SET last_seen=?2, last_ip=?3 WHERE id=?1")?;
            for (id, ts, ip) in items {
                st.execute(params![id, ts, ip])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn revoke_device(&self, id: i64) -> Result<()> {
        {
            let c = self.c();
            c.execute("UPDATE devices SET revoked=1 WHERE id=?1", [id])?;
            c.execute("DELETE FROM sessions WHERE device_id=?1", [id])?;
        }
        self.mark_critical();
        Ok(())
    }

    pub fn rename_device(&self, id: i64, name: &str) -> Result<()> {
        self.exec_critical("UPDATE devices SET name=?2 WHERE id=?1", params![id, name])?;
        Ok(())
    }

    pub fn delete_device(&self, id: i64) -> Result<()> {
        self.exec_critical("DELETE FROM devices WHERE id=?1", [id])?;
        Ok(())
    }

    // --------------------------------------------------------------- sessions
    /// Live app (device) sign-ins for the sessions view (G4). `id` is a short
    /// prefix of the token hash — never the token itself.
    pub fn list_device_sessions(&self) -> Result<Vec<DeviceSession>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT substr(s.token_hash, 1, 16), s.user_id, u.username, s.device_id, COALESCE(d.name, ''), COALESCE(d.platform, ''),
                    s.created, s.expires, COALESCE(d.last_seen, 0), COALESCE(d.last_ip, '')
             FROM sessions s JOIN users u ON u.id = s.user_id LEFT JOIN devices d ON d.id = s.device_id
             WHERE s.expires > ?1 AND (s.device_id IS NULL OR d.revoked = 0)
             ORDER BY d.last_seen DESC",
        )?;
        let rows = st.query_map([unix_now()], |r| {
            Ok(DeviceSession {
                id: r.get(0)?,
                user_id: r.get(1)?,
                username: r.get(2)?,
                device_id: r.get(3)?,
                device: r.get(4)?,
                platform: r.get(5)?,
                created: r.get(6)?,
                expires: r.get(7)?,
                last_seen: r.get(8)?,
                last_ip: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Owner of the persisted session whose hash starts with `id` (16 hex chars).
    pub fn session_owner_by_prefix(&self, id: &str) -> Result<Option<i64>> {
        if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        Ok(self.c().query_row("SELECT user_id FROM sessions WHERE substr(token_hash, 1, 16) = ?1", [id], |r| r.get(0)).optional()?)
    }

    /// Device of the persisted session whose hash starts with `id` (16 hex chars).
    pub fn session_device_by_prefix(&self, id: &str) -> Result<Option<i64>> {
        if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        Ok(self
            .c()
            .query_row("SELECT device_id FROM sessions WHERE substr(token_hash, 1, 16) = ?1", [id], |r| r.get::<_, Option<i64>>(0))
            .optional()?
            .flatten())
    }

    /// Delete the persisted session whose hash starts with `id`. Returns true if one was removed.
    pub fn delete_session_by_prefix(&self, id: &str) -> Result<bool> {
        if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(false);
        }
        Ok(self.exec_critical("DELETE FROM sessions WHERE substr(token_hash, 1, 16) = ?1", [id])? > 0)
    }

    pub fn create_session(
        &self,
        token_hash: &str,
        user_id: i64,
        device_id: Option<i64>,
        kind: &str,
        csrf: &str,
        expires: i64,
    ) -> Result<()> {
        self.exec_critical(
            "INSERT INTO sessions(token_hash, user_id, device_id, kind, csrf, created, expires) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![token_hash, user_id, device_id, kind, csrf, unix_now(), expires],
        )?;
        Ok(())
    }

    /// Valid persisted session: not expired, user enabled, device (if any) not revoked.
    pub fn session(&self, token_hash: &str) -> Result<Option<Session>> {
        Ok(self
            .c()
            .query_row(
                "SELECT s.user_id, u.username, u.role, s.device_id, s.kind, s.csrf, s.expires
                 FROM sessions s JOIN users u ON u.id = s.user_id
                 LEFT JOIN devices d ON d.id = s.device_id
                 WHERE s.token_hash=?1 AND s.expires > ?2 AND u.disabled = 0
                   AND (s.device_id IS NULL OR d.revoked = 0)",
                params![token_hash, unix_now()],
                |r| {
                    Ok(Session {
                        user_id: r.get(0)?,
                        username: r.get(1)?,
                        role: r.get(2)?,
                        device_id: r.get(3)?,
                        kind: r.get(4)?,
                        csrf: r.get(5)?,
                        expires: r.get(6)?,
                        elevated: false,
                        perms: Default::default(),
                        parent: None,
                    })
                },
            )
            .optional()?)
    }

    pub fn delete_session(&self, token_hash: &str) -> Result<()> {
        self.exec_critical("DELETE FROM sessions WHERE token_hash=?1", [token_hash])?;
        Ok(())
    }

    pub fn delete_user_sessions(&self, user_id: i64) -> Result<()> {
        self.exec_critical("DELETE FROM sessions WHERE user_id=?1", [user_id])?;
        Ok(())
    }

    /// Retention (D32, D33). Audit pruning keeps an anchor hash so the chain stays verifiable.
    /// Delete old data. `clock_trusted = false` (clock unsynchronised / just
    /// jumped): only the row-count cap applies — nothing is deleted by age,
    /// since a wrong clock would wipe sessions, logs and audit history.
    /// Delete old rows relative to `now`: pass [`prune_clock`], not the wall
    /// clock, so a clock moved far ahead can't delete a year of audit trail at
    /// once (security review D1).
    pub fn prune(&self, retention_days: u32, max_rows: u32, audit_days: u32, clock_trusted: bool, now: i64) -> Result<()> {
        let c = self.c();
        if !clock_trusted {
            c.execute("DELETE FROM events WHERE id <= (SELECT id FROM events ORDER BY id DESC LIMIT 1 OFFSET ?1)", [max_rows as i64])?;
            return Ok(());
        }
        c.execute("DELETE FROM sessions WHERE expires <= ?1", [now])?;
        let cutoff_ms = (now - retention_days as i64 * 86_400) * 1000;
        c.execute("DELETE FROM events WHERE ts < ?1", [cutoff_ms])?;
        c.execute("DELETE FROM events WHERE id <= (SELECT id FROM events ORDER BY id DESC LIMIT 1 OFFSET ?1)", [max_rows as i64])?;
        let audit_cut = (now - audit_days as i64 * 86_400) * 1000;
        let last_old: Option<String> =
            c.query_row("SELECT hash FROM audit WHERE ts < ?1 ORDER BY id DESC LIMIT 1", [audit_cut], |r| r.get(0)).optional()?;
        if let Some(anchor) = last_old {
            c.execute(
                "INSERT INTO settings(key, value) VALUES ('audit.anchor', ?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [anchor],
            )?;
            c.execute("DELETE FROM audit WHERE ts < ?1", [audit_cut])?;
        }
        Ok(())
    }

    // ----------------------------------------------------------------- events
    pub fn insert_events(&self, evs: &[Event]) -> Result<()> {
        if evs.is_empty() {
            return Ok(());
        }
        let mut c = self.c();
        let tx = c.transaction()?;
        {
            let mut st = tx.prepare("INSERT INTO events(ts, level, source, message) VALUES (?1,?2,?3,?4)")?;
            for e in evs {
                st.execute(params![e.ts, e.level, e.source, e.message])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Query events, newest first. `min_level`: "info" | "warn" | "error". `limit` 0 = no limit.
    pub fn query_events(&self, min_level: &str, q: &str, limit: u32, before_ts: Option<i64>) -> Result<Vec<Event>> {
        let levels: &[&str] = match min_level {
            "error" => &["error"],
            "warn" => &["warn", "error"],
            _ => &["info", "warn", "error"],
        };
        let c = self.c();
        let mut st = c.prepare(
            "SELECT ts, level, source, message FROM events
             WHERE level IN (?1, ?2, ?3) AND (?4 = '' OR message LIKE '%' || ?4 || '%' OR source LIKE '%' || ?4 || '%')
               AND ts < ?5
             ORDER BY ts DESC, id DESC LIMIT ?6",
        )?;
        let l = |i: usize| levels.get(i).copied().unwrap_or(levels[0]);
        let lim = if limit == 0 { -1i64 } else { limit as i64 };
        let v = st
            .query_map(params![l(0), l(1), l(2), q, before_ts.unwrap_or(i64::MAX), lim], |r| {
                Ok(Event { ts: r.get(0)?, level: r.get(1)?, source: r.get(2)?, message: r.get(3)? })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    pub fn event_counts(&self, since_ms: i64) -> Result<(u64, u64)> {
        Ok(self.c().query_row(
            "SELECT COALESCE(SUM(level='warn'),0), COALESCE(SUM(level='error'),0) FROM events WHERE ts >= ?1",
            [since_ms],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
        )?)
    }

    // ------------------------------------------------------------------ audit
    fn audit_hash(prev: &str, ts: i64, actor: &str, ip: &str, action: &str, target: &str, result: &str) -> String {
        sha256_hex(format!("{prev}|{ts}|{actor}|{ip}|{action}|{target}|{result}").as_bytes())
    }

    /// Append to the hash-chained audit trail (D33).
    pub fn audit(&self, actor: &str, ip: &str, action: &str, target: &str, result: &str) -> Result<()> {
        {
            let c = self.c();
            let prev: String = c
                .query_row("SELECT hash FROM audit ORDER BY id DESC LIMIT 1", [], |r| r.get(0))
                .optional()?
                .or(c.query_row("SELECT value FROM settings WHERE key='audit.anchor'", [], |r| r.get(0)).optional()?)
                .unwrap_or_else(|| GENESIS.into());
            let ts = crate::events::now_ms();
            let h = Self::audit_hash(&prev, ts, actor, ip, action, target, result);
            c.execute(
                "INSERT INTO audit(ts, actor, ip, action, target, result, prev_hash, hash) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                params![ts, actor, ip, action, target, result, prev, h],
            )?;
        }
        self.mark_critical();
        Ok(())
    }

    /// Newest-first audit rows. `limit` 0 = all.
    pub fn audit_list(&self, limit: u32, before_id: Option<i64>, q: &str) -> Result<Vec<AuditRow>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id, ts, actor, ip, action, target, result, hash FROM audit
             WHERE id < ?1 AND (?2 = '' OR actor LIKE '%'||?2||'%' OR action LIKE '%'||?2||'%' OR target LIKE '%'||?2||'%' OR ip LIKE '%'||?2||'%')
             ORDER BY id DESC LIMIT ?3",
        )?;
        let lim = if limit == 0 { -1i64 } else { limit as i64 };
        let v = st
            .query_map(params![before_id.unwrap_or(i64::MAX), q, lim], |r| {
                Ok(AuditRow {
                    id: r.get(0)?,
                    ts: r.get(1)?,
                    actor: r.get(2)?,
                    ip: r.get(3)?,
                    action: r.get(4)?,
                    target: r.get(5)?,
                    result: r.get(6)?,
                    hash: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    /// Recompute the whole chain.
    pub fn audit_verify(&self) -> Result<AuditCheck> {
        let c = self.c();
        let mut prev: String = c
            .query_row("SELECT value FROM settings WHERE key='audit.anchor'", [], |r| r.get(0))
            .optional()?
            .unwrap_or_else(|| GENESIS.into());
        let mut st = c.prepare("SELECT id, ts, actor, ip, action, target, result, prev_hash, hash FROM audit ORDER BY id")?;
        let mut rows = st.query([])?;
        let mut n = 0u64;
        while let Some(r) = rows.next()? {
            n += 1;
            let id: i64 = r.get(0)?;
            let (ts, actor, ip, action, target, result, prev_hash, hash): (i64, String, String, String, String, String, String, String) =
                (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?);
            let expect = Self::audit_hash(&prev, ts, &actor, &ip, &action, &target, &result);
            if prev_hash != prev || hash != expect {
                return Ok(AuditCheck { ok: false, rows: n, first_bad_id: Some(id) });
            }
            prev = hash;
        }
        Ok(AuditCheck { ok: true, rows: n, first_bad_id: None })
    }

    // --------------------------------------------------------------- settings
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.c().query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.exec_critical(
            "INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Remove a setting, so its default applies again (config CLI, D64).
    pub fn delete_setting(&self, key: &str) -> Result<()> {
        self.exec_critical("DELETE FROM settings WHERE key=?1", params![key])?;
        Ok(())
    }

    /// Store a setting **without** triggering a security flush: it is saved
    /// with the next periodic flush (used for the clock floor, D40).
    pub fn set_setting_quiet(&self, key: &str, value: &str) -> Result<()> {
        self.c().execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Raw SQL access for tests (tamper simulation).
    #[cfg(test)]
    pub fn exec_raw(&self, sql: &str) -> Result<()> {
        self.c().execute_batch(sql)?;
        Ok(())
    }
}

fn row_device(r: &rusqlite::Row) -> rusqlite::Result<Device> {
    Ok(Device {
        id: r.get(0)?,
        user_id: r.get(1)?,
        username: r.get(2)?,
        name: r.get(3)?,
        platform: r.get(4)?,
        created: r.get(5)?,
        last_seen: r.get(6)?,
        last_ip: r.get(7)?,
        revoked: r.get::<_, i64>(8)? != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tapkvm-db-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn users_devices_sessions() {
        let db = Db::open_in_memory().unwrap();
        let uid = db.create_user("Alice", "h", "viewer", "").unwrap();
        assert!(db.user_by_name("alice").unwrap().is_some(), "case-insensitive");
        assert!(db.create_user("ALICE", "h", "viewer", "").is_err(), "unique");
        let d = db.upsert_device(uid, "Mac", "macos", "1.2.3.4").unwrap();
        let d2 = db.upsert_device(uid, "Mac", "macos", "1.2.3.5").unwrap();
        assert_eq!(d.id, d2.id);
        db.create_session("t1", uid, Some(d.id), "device", "", unix_now() + 60).unwrap();
        db.create_session("t2", uid, None, "device", "", unix_now() - 1).unwrap();
        assert!(db.session("t1").unwrap().is_some());
        assert!(db.session("t2").unwrap().is_none(), "expired");
        db.revoke_device(d.id).unwrap();
        assert!(db.session("t1").unwrap().is_none(), "revoked device kills session");
    }

    #[test]
    fn deleting_a_user_removes_devices_and_tokens() {
        let db = Db::open_in_memory().unwrap();
        let uid = db.create_user("gone", "h", "viewer", "").unwrap();
        let d = db.upsert_device(uid, "tv", "android", "").unwrap();
        db.create_session("tok", uid, Some(d.id), "device", "", unix_now() + 60).unwrap();
        db.delete_user(uid).unwrap();
        assert!(db.device(d.id).unwrap().is_none(), "device cascaded");
        assert!(db.session("tok").unwrap().is_none(), "token cascaded");
        assert!(db.list_devices().unwrap().is_empty());
    }

    #[test]
    fn last_seen_batch_and_totp_columns() {
        let db = Db::open_in_memory().unwrap();
        let uid = db.create_user("bob", "h", "admin", "").unwrap();
        let d = db.upsert_device(uid, "tv", "android", "1.1.1.1").unwrap();
        db.flush_last_seen(&[(d.id, 42, "2.2.2.2".into())]).unwrap();
        let d2 = db.device(d.id).unwrap().unwrap();
        assert_eq!((d2.last_seen, d2.last_ip.as_str()), (42, "2.2.2.2"));
        assert_eq!(db.totp(uid).unwrap(), (None, false, 0));
        db.set_totp(uid, Some("SECRET"), true).unwrap();
        db.set_totp_last_step(uid, 99).unwrap();
        assert_eq!(db.totp(uid).unwrap(), (Some("SECRET".into()), true, 99));
        assert!(db.user_by_id(uid).unwrap().unwrap().totp_enabled);
    }

    #[test]
    fn events_query_and_prune() {
        let db = Db::open_in_memory().unwrap();
        let now = unix_now() * 1000;
        let mk = |ts, level: &str, m: &str| Event { ts, level: level.into(), source: "input".into(), message: m.into() };
        db.insert_events(&[mk(now - 10, "info", "started"), mk(now - 5, "warn", "signal lost"), mk(now, "error", "recovery failed")])
            .unwrap();
        assert_eq!(db.query_events("info", "", 0, None).unwrap().len(), 3);
        assert_eq!(db.query_events("warn", "", 100, None).unwrap().len(), 2);
        assert_eq!(db.query_events("info", "signal", 100, None).unwrap()[0].level, "warn");
        assert_eq!(db.event_counts(0).unwrap(), (1, 1));
        db.prune(90, 1, 365, true, unix_now()).unwrap();
        assert_eq!(db.query_events("info", "", 100, None).unwrap().len(), 1);
    }

    #[test]
    fn audit_chain_detects_tampering() {
        let db = Db::open_in_memory().unwrap();
        db.audit("admin", "1.1.1.1", "login", "web", "ok").unwrap();
        db.audit("admin", "1.1.1.1", "ssh.key.add", "root", "ok").unwrap();
        db.audit("admin", "1.1.1.1", "file.delete", "/tmp/x", "ok").unwrap();
        assert_eq!(db.audit_verify().unwrap(), AuditCheck { ok: true, rows: 3, first_bad_id: None });
        assert_eq!(db.audit_list(0, None, "ssh").unwrap().len(), 1);
        db.exec_raw("UPDATE audit SET target='/etc' WHERE id=3").unwrap();
        let c = db.audit_verify().unwrap();
        assert!(!c.ok);
        assert_eq!(c.first_bad_id, Some(3));
    }

    #[test]
    fn audit_prune_keeps_anchor() {
        let db = Db::open_in_memory().unwrap();
        db.audit("a", "ip", "old", "", "ok").unwrap();
        db.exec_raw("UPDATE audit SET ts = 0").unwrap();
        // Re-chain the modified old row so the starting state is valid.
        let h = Db::audit_hash(GENESIS, 0, "a", "ip", "old", "", "ok");
        db.exec_raw(&format!("UPDATE audit SET hash='{h}'")).unwrap();
        db.audit("a", "ip", "new", "", "ok").unwrap();
        assert!(db.audit_verify().unwrap().ok);
        db.prune(90, 1000, 365, true, unix_now()).unwrap();
        let c = db.audit_verify().unwrap();
        assert!(c.ok && c.rows == 1, "{c:?}");
    }

    #[test]
    fn flush_verify_reload_and_corruption_fallback() {
        let dir = tmpdir("flush");
        let path = dir.join("tapkvm.db");
        {
            let db = Db::open(&path).unwrap();
            db.create_user("u1", "h", "admin", "").unwrap();
            assert!(matches!(db.flush().unwrap(), FlushResult::Written { .. }));
            assert_eq!(db.flush().unwrap(), FlushResult::Unchanged, "no rewrite when unchanged");
            db.create_user("u2", "h", "viewer", "").unwrap();
            assert!(matches!(db.flush().unwrap(), FlushResult::Written { .. }));
        }
        assert!(path.exists() && sidecar(&path).exists() && with_suffix(&path, ".prev").exists());
        let db = Db::open(&path).unwrap();
        assert_eq!(db.list_users().unwrap().len(), 2);
        drop(db);
        // Corrupt the newest generation: loader must fall back to .prev (1 user).
        let mut b = std::fs::read(&path).unwrap();
        let n = b.len();
        b[n / 2] ^= 0xFF;
        std::fs::write(&path, b).unwrap();
        let db = Db::open(&path).unwrap();
        assert_eq!(db.list_users().unwrap().len(), 1);
        assert!(std::fs::read_dir(&dir).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains(".corrupt-")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn data_lock_is_exclusive() {
        let dir = tmpdir("lock");
        let a = DataLock::try_acquire(&dir).unwrap();
        assert!(a.is_some());
        assert!(DataLock::try_acquire(&dir).unwrap().is_none(), "second holder refused");
        drop(a);
        assert!(DataLock::try_acquire(&dir).unwrap().is_some(), "released on drop");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn critical_marking() {
        let db = Db::open_in_memory().unwrap();
        assert!(!db.critical_due(Duration::ZERO));
        db.set_setting("k", "v").unwrap();
        assert!(db.critical_due(Duration::ZERO));
        assert!(!db.critical_due(Duration::from_secs(10)));
    }
}

#[cfg(test)]
mod prune_clock_tests {
    use super::prune_clock;

    #[test]
    fn a_clock_pushed_ahead_only_advances_pruning_at_real_speed() {
        let day = 86_400;
        assert_eq!(prune_clock(1_000_000, None, 5), 1_000_000, "first prune: wall clock");
        assert_eq!(prune_clock(1_000_000, Some(996_400), 3600), 1_000_000, "normal hourly prune");
        // Clock jumps 2 years ahead between two hourly prunes.
        let basis = 1_000_000;
        let wall = basis + 730 * day;
        let now = prune_clock(wall, Some(basis), 3600);
        assert_eq!(now, basis + 7200, "at most elapsed + 1 h");
        // Clock moved back below the basis: use the wall clock.
        assert_eq!(prune_clock(900_000, Some(1_000_000), 3600), 900_000);
    }
}
