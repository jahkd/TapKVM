//! Storage: SQLite **in RAM**, flushed to the SD card with verification
//! (DECISIONS.md D31, D32, D33).
//!
//! ## Lifecycle
//! * [`Db::open`] creates an in-memory database and loads `<data_dir>/tapkvm.db`
//!   into it: only after the file's SHA-256 matches its sidecar
//!   `tapkvm.db.sha256` and SQLite's `quick_check` passes. Otherwise it tries the
//!   previous generation `tapkvm.db.prev`, and failing that starts empty (bad files
//!   are kept as `*.corrupt-<unix>`).
//! * [`Db::flush`] serialises the RAM database while holding the DB lock (new
//!   writes wait those few milliseconds; they are "buffered"), then,
//!   outside the lock: hash → write `tapkvm.db.tmp` → fsync → **read back and
//!   verify the hash** → rotate `tapkvm.db` to `tapkvm.db.prev` → rename → write the
//!   sidecar → fsync the directory. Unchanged databases are not rewritten.
//! * Writers of security-relevant data call [`Db::mark_critical`]; the flusher
//!   task writes those within 10 s. Everything else (logs) is flushed every
//!   10 minutes and at shutdown.
//!
//! ## Tables
//! `users` (argon2id hashes, optional TOTP), `devices`, `sessions` (device
//! tokens only: web sessions are RAM-only), `events` (operational log, all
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

// `impl Db` continues in one file per area (ROADMAP 3.8): each is another
// `impl Db { … }` block and starts with `use super::*;`.
mod auth;
mod logs;
mod notices;
pub use notices::Notice;
mod persistence;
pub(crate) use persistence::create_with;
#[cfg(unix)]
pub(crate) use persistence::{give_to, owner_for};
mod settings;
mod users;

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
    pub(super) fn from_row(r: &rusqlite::Row) -> rusqlite::Result<Self> {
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

/// An event as stored, with its row id (the paging cursor is `ts:id`).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EventRow {
    pub id: i64,
    #[serde(flatten)]
    pub event: Event,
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

/// What a database lets in: account names, labels of the Home Assistant logins, and the hash
/// of the metrics token ("" = off).
pub struct Access {
    pub users: Vec<String>,
    pub ha_logins: Vec<String>,
    pub metrics_token: String,
}

/// Audit entries that the retention deleted: how many, their numbers and their times (ms).
#[derive(Debug, Clone, PartialEq)]
pub struct AuditPruned {
    pub count: i64,
    pub first: i64,
    pub last: i64,
    pub from: i64,
    pub to: i64,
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
        let path = data_dir.join("tapkvm.lock");
        let why = |e: &std::io::Error| match e.kind() {
            std::io::ErrorKind::PermissionDenied => format!(
                "cannot open {}: this folder belongs to the TapKVM service. Run the command with sudo, or use --data-dir for another folder",
                path.display()
            ),
            _ => format!("cannot open {}", path.display()),
        };
        std::fs::create_dir_all(data_dir).map_err(|e| anyhow::anyhow!("{} ({e})", why(&e)))?;
        let mut o = std::fs::OpenOptions::new();
        o.create(true).truncate(false).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NOFOLLOW);
        let file = o.open(&path).map_err(|e| anyhow::anyhow!("{} ({e})", why(&e)))?;
        // A command of root that comes before the first start must not keep the service out.
        #[cfg(unix)]
        give_to(&file, owner_for(&path, crate::config::euid()), &|f, u, g| std::os::unix::fs::fchown(f, Some(u), Some(g)))?;
        #[cfg(unix)]
        if !lock_within_a_second(&file).unwrap_or(false) {
            return Ok(None);
        }
        Ok(Some(Self { file }))
    }
}

/// Take the exclusive lock of `file`. It ends when `file` is closed, also after a crash.
/// False: somebody else holds it. An error: this file system has no such locks.
/// A child process another thread is starting shares the lock for the moment between
/// fork and exec: wait up to a second for that.
#[cfg(unix)]
pub(crate) fn lock_within_a_second(file: &std::fs::File) -> std::io::Result<bool> {
    use std::os::unix::io::AsRawFd;
    let give_up = std::time::Instant::now() + std::time::Duration::from_secs(1);
    // SAFETY: valid fd; LOCK_NB makes this non-blocking.
    while unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = std::io::Error::last_os_error();
        if !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted) {
            return Err(e);
        }
        if std::time::Instant::now() >= give_up {
            return Ok(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Ok(true)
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

/// Tests: the checksum file's hash of a file.
#[cfg(test)]
pub fn sha256_file_hex(p: &Path) -> String {
    sha256_hex(&std::fs::read(p).unwrap())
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
    let bytes = persistence::read_from_disk(p)?;
    let recorded = std::fs::read_to_string(sidecar(p)).ok();
    match recorded.as_deref().and_then(parse_sidecar) {
        Some(h) => Ok(h == sha256_hex(&bytes)),
        // No sidecar (first install, legacy file), or an empty or cut-off one
        // (a power cut while it was written, D142): it proves nothing either
        // way, so quick_check and the users table decide.
        None => {
            if recorded.is_some() {
                tracing::warn!("{} is empty or unreadable. Checking {} by its contents", sidecar(p).display(), p.display());
            }
            Ok(true)
        }
    }
}

/// One setting from the database file at `path`, without a change to any file: for a script
/// that asks while the server runs or is stopped. A file that [`Db::open`] would not take
/// is passed over for the generation before it. `None`: no database, or no such setting.
pub fn setting_in_file(path: &Path, key: &str) -> Result<Option<String>> {
    Ok(settings_in_file(path)?.into_iter().find(|(k, _)| k == key).map(|(_, v)| v))
}

/// Each setting of the database file at `path`, as [`setting_in_file`].
pub fn settings_in_file(path: &Path) -> Result<Vec<(String, String)>> {
    let read = |p: &Path| -> Result<Vec<(String, String)>> {
        anyhow::ensure!(verify_file(p)?, "its checksum is wrong");
        let c = Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut all = c.prepare("SELECT key, value FROM settings")?;
        Ok(all.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    };
    let mut failed = None;
    for p in [path.to_path_buf(), with_suffix(path, ".prev")] {
        // The folder belongs to the service account: no links, and nothing that blocks a read.
        if !std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
            continue;
        }
        match read(&p) {
            Ok(v) => return Ok(v),
            Err(e) => failed = failed.or(Some(e.context(format!("cannot read {}", p.display())))),
        }
    }
    failed.map_or(Ok(vec![]), Err)
}

/// The SHA-256 in a sidecar file: 64 hex digits as the first word, else none.
fn parse_sidecar(text: &str) -> Option<&str> {
    text.split_whitespace().next().filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A flush cut short after the new file and its checksum were made durable
/// but before they were renamed into place (D142): when the database itself
/// is missing, they are the newest complete data. Moved into place if the
/// checksum matches; otherwise left alone.
fn finish_interrupted_flush(path: &Path) {
    let (tmp, side_tmp) = (with_suffix(path, ".tmp"), with_suffix(&sidecar(path), ".tmp"));
    if path.exists() || !tmp.exists() {
        return;
    }
    let matches = std::fs::read_to_string(&side_tmp).ok().as_deref().and_then(parse_sidecar).map(str::to_string)
        == std::fs::read(&tmp).ok().map(|b| sha256_hex(&b));
    if matches && std::fs::rename(&tmp, path).is_ok() {
        let _ = std::fs::rename(&side_tmp, sidecar(path));
        tracing::warn!("{}: finished a save that a power cut interrupted", path.display());
    }
}

/// Tests: cut the next flushes on this thread at step `n` (0 = never, D142).
#[cfg(test)]
pub fn persistence_crash_at(n: u8) {
    persistence::CRASH_AT.with(|c| c.set(n));
}

#[cfg(unix)]
/// After a database file was put back from a copy (a backup restore, going
/// back after an update): remove its checksum and the previous generation,
/// which describe the database that was replaced. Otherwise the restored file
/// fails the checksum, is set aside as damaged and the newer `.prev` is loaded
/// instead, so the restore silently doesn't happen. `PRAGMA quick_check` still
/// decides whether the restored file is usable.
pub fn forget_generations(path: &Path) {
    let prev = with_suffix(path, ".prev");
    for p in [sidecar(path), prev.clone(), sidecar(&prev)] {
        let _ = std::fs::remove_file(p);
    }
}

impl Db {
    /// Open (load into RAM) the database file at `path`.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
            // The key for secrets at rest lives next to the database (D135).
            crate::secretbox::init(dir)?;
        }
        finish_interrupted_flush(path);
        let mut conn = Connection::open_in_memory()?;
        let prev = with_suffix(path, ".prev");
        let mut loaded = false;
        let mut damaged = vec![];
        for cand in [path.to_path_buf(), prev.clone()] {
            if !cand.exists() {
                continue;
            }
            let good = verify_file(&cand).unwrap_or(false)
                && conn.restore(MAIN_DB, &cand, None::<fn(rusqlite::backup::Progress)>).is_ok()
                && conn.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0)).map(|s| s == "ok").unwrap_or(false)
                // An empty file is a valid empty SQLite database, but never a
                // TapKVM one: without this, a 0-byte file with no checksum beat
                // a good previous generation, which the next flush then replaced.
                && conn.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='users'", [], |r| r.get::<_, i64>(0)).map(|n| n == 1).unwrap_or(false);
            if good {
                if cand != path {
                    tracing::error!(
                        "database {} failed verification, so TapKVM loaded the previous generation {}. The last changes can be missing. Check the storage of this device",
                        path.display(),
                        cand.display()
                    );
                }
                loaded = true;
                break;
            }
            let bad = with_suffix(&cand, &format!(".corrupt-{}", unix_now()));
            tracing::error!("database file {} failed verification, kept as {}", cand.display(), bad.display());
            let _ = std::fs::rename(&cand, &bad);
            damaged.push(bad.file_name().unwrap_or_default().to_string_lossy().into_owned());
            conn = Connection::open_in_memory()?;
        }
        if !loaded && !damaged.is_empty() {
            tracing::error!("no valid database found, so TapKVM starts with an empty one: no accounts and no settings. Restore a backup");
        }
        let db = Self::init(conn, Some(path.to_path_buf()))?;
        // Accounts and settings changed, and nobody did that (CC7.2, A1.2).
        if !damaged.is_empty() {
            let kept = format!("damaged: {}", damaged.join(", "));
            let _ = match loaded {
                true => db.audit("system", "", "db.recovered", &format!("the previous save is in use, {kept}"), "ok"),
                false => db.audit("system", "", "db.lost", &format!("started empty, {kept}"), "failed"),
            };
        }
        for e in crate::hwtrust::take_events() {
            let _ = db.audit("system", "", e.action, &e.detail, e.result);
        }
        match db.encrypt_plain_secrets() {
            Ok(0) => {}
            Ok(n) => {
                tracing::info!("encrypted {n} authenticator secret(s) at rest (D135)");
                let _ = db.audit("system", "", "security.secrets_encrypted", &format!("{n} authenticator secret(s)"), "ok");
            }
            Err(e) => tracing::error!("could not encrypt the authenticator secrets at rest: {e:#}"),
        }
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, None)
    }

    pub(super) fn init(conn: Connection, path: Option<PathBuf>) -> Result<Self> {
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
            // A group of the owner may have the name already: it stays, with its number.
            conn.execute("UPDATE perm_groups SET name = name || ' (' || id || ')' WHERE id >= 100 AND name = ?1 COLLATE NOCASE", [g.name])?;
            conn.execute(
                "INSERT INTO perm_groups(id, name, description, created) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET name=excluded.name, description=excluded.description",
                params![g.id, g.name, g.description, unix_now()],
            )?;
        }
        // Remote Desktop and VNC are gone (D186): their settings and permissions too, so
        // that nothing comes back on with a later version.
        conn.execute_batch(
            "DELETE FROM settings WHERE key IN ('rdp.enabled', 'rdp.port', 'vnc.enabled', 'vnc.port');
             DELETE FROM user_perms WHERE perm IN ('rdp.connect', 'vnc.connect');
             UPDATE perm_groups SET perms = trim(replace(replace(',' || perms || ',', ',rdp.connect,', ','), ',vnc.connect,', ','), ',')
               WHERE perms LIKE '%rdp.connect%' OR perms LIKE '%vnc.connect%';",
        )?;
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

    pub(super) fn c(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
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

    /// D115: only app sign-ins longer than the new limit are shortened; web
    /// sessions and shorter app sign-ins stay as they are.
    #[test]
    fn shortening_app_sign_ins_touches_only_longer_ones() {
        let db = Db::open_in_memory().unwrap();
        let u = db.create_user("ann", "h", "viewer", "").unwrap();
        let c = db.c();
        c.execute("INSERT INTO devices (user_id, name, platform, created, last_seen) VALUES (?1, 'tv', 'linux', 1, 1)", [u]).unwrap();
        let d = c.last_insert_rowid();
        for (tok, dev, exp) in
            [("long", Some(d), 1000 + 400 * 86_400), ("short", Some(d), 1000 + 86_400), ("web", None, 1000 + 400 * 86_400)]
        {
            c.execute(
                "INSERT INTO sessions (token_hash, user_id, device_id, kind, created, expires) VALUES (?1, ?2, ?3, 'x', 1000, ?4)",
                rusqlite::params![tok, u, dev, exp],
            )
            .unwrap();
        }
        drop(c);
        assert_eq!(db.cap_app_sign_ins(90 * 86_400).unwrap(), 1);
        let exp = |t: &str| -> i64 { db.c().query_row("SELECT expires FROM sessions WHERE token_hash=?1", [t], |r| r.get(0)).unwrap() };
        assert_eq!(exp("long"), 1000 + 90 * 86_400);
        assert_eq!(exp("short"), 1000 + 86_400);
        assert_eq!(exp("web"), 1000 + 400 * 86_400, "web sessions have their own limits");
    }

    fn tmpdir(name: &str) -> PathBuf {
        let d = crate::testtmp::dir(&format!("db-test-{name}"));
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
        // D135: stored encrypted, read back in plain.
        let stored: String = db.c().query_row("SELECT totp_secret FROM users WHERE id=?1", [uid], |r| r.get(0)).unwrap();
        assert!(stored.starts_with("enc1:") && !stored.contains("SECRET"), "{stored}");
        db.c().execute("UPDATE users SET totp_secret='OLDPLAIN' WHERE id=?1", [uid]).unwrap();
        assert_eq!(db.totp(uid).unwrap().0.as_deref(), Some("OLDPLAIN"), "older plain secrets still work");
        assert_eq!(db.encrypt_plain_secrets().unwrap(), 1);
        assert_eq!(db.encrypt_plain_secrets().unwrap(), 0, "only once");
        assert_eq!(db.totp(uid).unwrap().0.as_deref(), Some("OLDPLAIN"));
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

    /// P-C5: ten events in the same millisecond, pages of three: every
    /// event once, at each level.
    #[test]
    fn event_pages_share_a_timestamp_without_gaps() {
        let db = Db::open_in_memory().unwrap();
        let lv = ["info", "warn", "error"];
        let evs: Vec<Event> =
            (0..10).map(|i| Event { ts: 5_000, level: lv[i % 3].into(), source: "t".into(), message: format!("e{i}") }).collect();
        db.insert_events(&evs).unwrap();
        for (min, want) in [("info", 10), ("warn", 6), ("error", 3)] {
            let mut seen = vec![];
            let mut before = None;
            loop {
                let page = db.query_events_page(min, "", 3, before).unwrap();
                let Some(last) = page.last() else { break };
                before = Some((last.event.ts, last.id));
                seen.extend(page.into_iter().map(|r| r.event.message));
            }
            let n = seen.len();
            seen.sort();
            seen.dedup();
            assert_eq!((n, seen.len()), (want, want), "{min}: {seen:?}");
        }
        // The old cursor (a timestamp alone) means "older than": nothing here.
        assert!(db.query_events("info", "", 0, Some(5_000)).unwrap().is_empty());
        assert_eq!(db.query_events("info", "", 0, Some(5_001)).unwrap().len(), 10);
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
    fn a_database_put_back_from_a_copy_is_the_one_loaded() {
        let dir = tmpdir("restore");
        let path = dir.join("tapkvm.db");
        let copy = dir.join("copy.db");
        {
            let db = Db::open(&path).unwrap();
            db.create_user("before", "h", "admin", "").unwrap();
            db.flush().unwrap();
            std::fs::copy(&path, &copy).unwrap(); // the backup / pre-update copy
            db.create_user("after", "h", "viewer", "").unwrap();
            db.flush().unwrap();
            db.create_user("later", "h", "viewer", "").unwrap();
            db.flush().unwrap();
        }
        // Put the copy back the way a restore does.
        std::fs::copy(&copy, &path).unwrap();
        forget_generations(&path);
        let db = Db::open(&path).unwrap();
        let names: Vec<String> = db.list_users().unwrap().into_iter().map(|u| u.username).collect();
        assert_eq!(names, vec!["before".to_string()], "the restored copy must be loaded, not a newer generation");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_restore_loses_no_audit_entries_and_the_chain_stays_valid() {
        let dir = tmpdir("carry");
        let path = dir.join("tapkvm.db");
        let copy = dir.join("copy.db");
        {
            let db = Db::open(&path).unwrap();
            db.audit("alice", "10.0.0.2", "user.create", "bob", "ok").unwrap();
            db.flush().unwrap();
            std::fs::copy(&path, &copy).unwrap();
            std::thread::sleep(Duration::from_millis(5));
            db.audit("alice", "10.0.0.2", "user.delete", "bob", "ok").unwrap();
            db.audit("root", "", "update.apply", "0.1.0 -> 0.2.0", "started").unwrap();
            db.flush().unwrap();
        }
        // What update-apply.sh / the backup restore do: keep the replaced file, put the copy back.
        std::fs::copy(&path, path.with_extension("db.before-restore")).unwrap();
        std::fs::copy(&copy, &path).unwrap();
        forget_generations(&path);
        let db = Db::open(&path).unwrap();
        assert_eq!(db.carry_over_audit(&path.with_extension("db.before-restore")).unwrap(), 2);
        let rows = db.audit_list(0, None, "").unwrap();
        let actions: Vec<&str> = rows.iter().rev().map(|r| r.action.as_str()).collect();
        assert_eq!(actions, vec!["user.create", "user.delete", "update.apply", "db.restored"]);
        assert!(rows.iter().any(|r| r.action == "user.delete" && r.target.contains("from before the restore")));
        assert!(db.audit_verify().unwrap().ok, "the chain must still verify");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The start after a restore writes entries of its own before it looks for the later
    /// ones, and an entry can have a time that is far ahead: neither may hide them.
    #[test]
    fn later_audit_entries_come_back_whatever_the_clock_says() {
        let dir = tmpdir("carry-clock");
        let (path, copy) = (dir.join("tapkvm.db"), dir.join("copy.db"));
        {
            let db = Db::open(&path).unwrap();
            db.audit_rows_at_for_test(&[1_000, 4_000_000_000_000]).unwrap();
            db.flush().unwrap();
            std::fs::copy(&path, &copy).unwrap();
            db.audit("alice", "10.0.0.2", "user.delete", "bob", "ok").unwrap();
            db.audit("root", "", "update.apply", "", "started").unwrap();
            db.flush().unwrap();
        }
        let replaced = path.with_extension("db.before-restore");
        std::fs::copy(&path, &replaced).unwrap();
        std::fs::copy(&copy, &path).unwrap();
        forget_generations(&path);
        let db = Db::open(&path).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        db.audit("system", "", "backup.restore_applied", "identity: keep", "ok").unwrap();
        assert_eq!(db.carry_over_audit(&replaced).unwrap(), 2, "both later entries");
        let rows = db.audit_list(0, None, "").unwrap();
        let actions: Vec<&str> = rows.iter().rev().map(|r| r.action.as_str()).collect();
        assert_eq!(actions, ["x", "x", "backup.restore_applied", "user.delete", "update.apply", "db.restored"]);
        assert!(db.audit_verify().unwrap().ok);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A backup from another device: the two trails have no entry in common, and the trail
    /// of the backup is newer than most of this device's. All of this device's entries stay.
    #[test]
    fn a_backup_of_another_device_drops_no_entry_of_this_one() {
        let dir = tmpdir("carry-other");
        let (here, other) = (dir.join("here.db"), dir.join("tapkvm.db"));
        let old: Vec<i64> = (1..=5).map(|i| i * 1_000_000).collect();
        for (p, times) in [(&here, old.as_slice()), (&other, &[2_000_000_000_000][..])] {
            let db = Db::open(p).unwrap();
            db.audit_rows_at_for_test(times).unwrap();
            db.flush().unwrap();
        }
        let db = Db::open(&other).unwrap();
        // This start writes an entry before it looks for the others.
        db.audit("system", "", "security.tpm_unbound", "", "ok").unwrap();
        assert_eq!(db.carry_over_audit(&here).unwrap(), old.len());
        let rows = db.audit_list(0, None, "").unwrap();
        for t in &old {
            let when = crate::events::fmt_ts(*t);
            assert_eq!(rows.iter().filter(|r| r.target.contains(&when)).count(), 1, "{when}");
        }
        assert!(rows[0].action == "db.restored" && rows[0].target.contains("all 5 entries of this device"), "{}", rows[0].target);
        assert!(db.audit_verify().unwrap().ok);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_data_folder_of_another_account_is_named() {
        use std::os::unix::fs::PermissionsExt;
        if crate::config::is_root() {
            eprintln!("skipped: root can write to each folder");
            return;
        }
        let dir = tmpdir("lock-denied");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let e = format!("{:#}", DataLock::try_acquire(&dir).err().expect("no permission"));
        assert!(e.contains(&dir.join("tapkvm.lock").display().to_string()) && e.contains("sudo") && e.contains("--data-dir"), "{e}");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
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

    /// Another thread's child process, between fork and exec, briefly shares
    /// every open file of the process, the lock's included, so a lock just
    /// released could read as held ("tapkvm-server is running", a flaky
    /// `init` test). A holder that lets go within a second is waited for.
    #[cfg(unix)]
    #[test]
    fn a_lock_released_a_moment_later_is_waited_for() {
        use std::os::unix::io::AsRawFd;
        let dir = tmpdir("lock-late");
        let a = DataLock::try_acquire(&dir).unwrap().unwrap();
        // SAFETY: duplicating a valid descriptor, as fork does (close-on-exec,
        // so other tests' child programs don't keep it).
        let dup = unsafe { libc::fcntl(a.file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
        assert!(dup >= 0);
        drop(a);
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            // SAFETY: our own duplicate, closed once (as exec does).
            unsafe { libc::close(dup) };
        });
        assert!(DataLock::try_acquire(&dir).unwrap().is_some(), "waited for the brief holder");
        t.join().unwrap();
        // Really held: still refused (after the wait).
        let held = DataLock::try_acquire(&dir).unwrap().unwrap();
        let t0 = std::time::Instant::now();
        assert!(DataLock::try_acquire(&dir).unwrap().is_none());
        assert!(t0.elapsed() < std::time::Duration::from_secs(3));
        drop(held);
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
#[cfg(test)]
mod restore_account_tests {
    use super::*;

    /// D108 (audit BKP-3): identity "keep" gives this device's accounts back
    /// after a restore, and every session and paired app is signed out.
    #[test]
    fn a_restore_keeps_this_devices_accounts_and_signs_everyone_out() {
        let dir = crate::testtmp::dir("restore-accounts");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // This device today: alice (with a second factor) and a paired app.
        let now = Db::open(&dir.join("now.db")).unwrap();
        let alice = now.create_user("alice", "hash-now", "admin", "").unwrap();
        now.c().execute("UPDATE users SET totp_secret = 'NEWSECRET' WHERE id = ?1", [alice]).unwrap();
        now.flush().unwrap();
        // The backup: an old admin "mallory" since deleted, alice without 2FA.
        let old = Db::open(&dir.join("old.db")).unwrap();
        old.create_user("mallory", "hash-old", "admin", "").unwrap();
        old.create_user("alice", "hash-old", "admin", "").unwrap();
        let m = old.list_users().unwrap()[0].id;
        old.c()
            .execute("INSERT INTO devices (user_id, name, platform, created, last_seen) VALUES (?1, 'laptop', 'linux', 1, 1)", [m])
            .unwrap();
        old.c()
            .execute("INSERT INTO sessions (token_hash, user_id, kind, created, expires) VALUES ('t', ?1, 'web', 1, 9999999999)", [m])
            .unwrap();
        // keep: the restored database gets this device's accounts back.
        // The tasks in the backup are those of the people of the backup: its "alice" can be another one.
        let task = old.notice_task("alice", "security.manage", "Turn remote access on", "").unwrap();
        old.notice_finish(task, false, "a secret detail").unwrap();
        let gone = old.notice_task("mallory (deleted)", "security.manage", "x", "").unwrap();
        let n = old.carry_over_accounts(&dir.join("now.db")).unwrap();
        assert_eq!(n, 1);
        let few = crate::perm::PermSet::new();
        assert!(old.notices_for(alice, "alice", &few).unwrap().is_empty(), "the tasks of another person");
        let many = [crate::perm::Perm::SecurityManage].into_iter().collect();
        let seen: Vec<_> = old.notices_for(alice, "alice", &many).unwrap().into_iter().map(|(n, _)| (n.id, n.actor)).collect();
        assert!(seen.contains(&(task, "alice (from a backup)".into())), "{seen:?}");
        assert!(seen.contains(&(gone, "mallory (deleted)".into())), "one mark is enough: {seen:?}");
        let users = old.list_users().unwrap();
        assert_eq!(users.iter().map(|u| u.username.as_str()).collect::<Vec<_>>(), ["alice"], "the deleted admin stays deleted");
        let secret: Option<String> = old.c().query_row("SELECT totp_secret FROM users", [], |r| r.get(0)).unwrap();
        assert_eq!(secret.as_deref(), Some("NEWSECRET"), "today's second factor, not the backup's");
        // Always: nobody signed in before the restore stays signed in.
        let other = Db::open(&dir.join("other.db")).unwrap();
        let u = other.create_user("bob", "h", "admin", "").unwrap();
        other
            .c()
            .execute("INSERT INTO devices (user_id, name, platform, created, last_seen) VALUES (?1, 'phone', 'android', 1, 1)", [u])
            .unwrap();
        let (_, apps) = other.sign_everyone_out().unwrap();
        assert_eq!(apps, 1);
        let revoked: i64 = other.c().query_row("SELECT COUNT(*) FROM devices WHERE revoked = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(revoked, 1);
        let sessions: i64 = other.c().query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0)).unwrap();
        assert_eq!(sessions, 0);
        let _ = std::fs::remove_dir_all(&dir);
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
