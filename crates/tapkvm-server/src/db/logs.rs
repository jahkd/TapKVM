//! The event log and the hash-chained audit trail (D21).
//!
//! Part of [`Db`] (`db/mod.rs` has the types, the schema and opening).

use super::*;
use std::path::Path;

impl Db {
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
    /// `before_ts`: only events older than this (Unix ms).
    pub fn query_events(&self, min_level: &str, q: &str, limit: u32, before_ts: Option<i64>) -> Result<Vec<Event>> {
        let rows = self.query_events_page(min_level, q, limit, before_ts.map(|ts| (ts, i64::MIN)))?;
        Ok(rows.into_iter().map(|r| r.event).collect())
    }

    /// One page of events, newest first, each with its row id. `before`
    /// (ts, id) is the last row of the previous page: rows that share its
    /// timestamp but come after it are still returned (P-C5), so paging
    /// misses and repeats nothing.
    pub fn query_events_page(&self, min_level: &str, q: &str, limit: u32, before: Option<(i64, i64)>) -> Result<Vec<EventRow>> {
        let levels: &[&str] = match min_level {
            "error" => &["error"],
            "warn" => &["warn", "error"],
            _ => &["info", "warn", "error"],
        };
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id, ts, level, source, message FROM events
             WHERE level IN (?1, ?2, ?3) AND (?4 = '' OR message LIKE '%' || ?4 || '%' OR source LIKE '%' || ?4 || '%')
               AND (ts, id) < (?5, ?6)
             ORDER BY ts DESC, id DESC LIMIT ?7",
        )?;
        let l = |i: usize| levels.get(i).copied().unwrap_or(levels[0]);
        let lim = if limit == 0 { -1i64 } else { limit as i64 };
        let (b_ts, b_id) = before.unwrap_or((i64::MAX, i64::MAX));
        let v = st
            .query_map(params![l(0), l(1), l(2), q, b_ts, b_id, lim], |r| {
                Ok(EventRow { id: r.get(0)?, event: Event { ts: r.get(1)?, level: r.get(2)?, source: r.get(3)?, message: r.get(4)? } })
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
    pub(super) fn audit_hash(prev: &str, ts: i64, actor: &str, ip: &str, action: &str, target: &str, result: &str) -> String {
        sha256_hex(format!("{prev}|{ts}|{actor}|{ip}|{action}|{target}|{result}").as_bytes())
    }

    /// Append to the hash-chained audit trail (D33).
    /// An entry made through the tunnel says so in its target (D175).
    pub fn audit(&self, actor: &str, ip: &str, action: &str, target: &str, result: &str) -> Result<()> {
        let marked;
        let target = if crate::tunnel::tunnelled() {
            marked = format!("{target}{}", crate::tunnel::AUDIT_MARK);
            marked.as_str()
        } else {
            target
        };
        {
            let c = self.c();
            // D114: a copy for off-box forwarding (never blocks; see audit_forward.rs).
            crate::audit_forward::offer(Self::append(&c, actor, ip, action, target, result)?);
        }
        self.mark_critical();
        Ok(())
    }

    /// The next entry of the chain, written on `c`.
    fn append(
        c: &Connection,
        actor: &str,
        ip: &str,
        action: &str,
        target: &str,
        result: &str,
    ) -> rusqlite::Result<crate::audit_forward::Record> {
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
        Ok(crate::audit_forward::Record {
            id: c.last_insert_rowid(),
            ts,
            actor: actor.into(),
            ip: ip.into(),
            action: action.into(),
            target: target.into(),
            result: result.into(),
            hash: h,
        })
    }

    /// A restore (backup, or going back after an update) replaces the database
    /// with an older copy, which would silently drop every audit entry made
    /// since. Whoever replaces it first keeps the replaced file next to it
    /// (`<db>.before-restore`); at start the server appends those later
    /// entries again, marked with their original time, plus one entry saying
    /// what happened. The chain stays valid (they are new entries) and nothing
    /// is lost. Returns how many were carried over.
    pub fn carry_over_audit(&self, replaced: &Path) -> Result<usize> {
        let old = rusqlite::Connection::open_with_flags(replaced, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // The last entry that both have: the ones after it in the replaced database are
        // the later ones. The times do not tell: this start has already written entries,
        // and a clock can have been wrong.
        let common: Option<i64> = {
            // Read once: a search for each entry is slow on a small board.
            let mut st = old.prepare("SELECT hash, id FROM audit")?;
            let theirs: std::collections::HashMap<String, i64> =
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            let c = self.c();
            let mut mine = c.prepare("SELECT hash FROM audit ORDER BY id DESC")?;
            let mut hashes = mine.query([])?;
            loop {
                let Some(r) = hashes.next()? else { break None };
                if let Some(id) = theirs.get(&r.get::<_, String>(0)?) {
                    break Some(*id);
                }
            }
        };
        let rows: Vec<(i64, String, String, String, String, String)> = {
            let mut st = old.prepare("SELECT ts, actor, ip, action, target, result FROM audit WHERE id > ?1 ORDER BY id")?;
            // None in common (the backup is from another device): all of them. The times of
            // two devices say nothing about which entries the backup lacks.
            st.query_map([common.unwrap_or(i64::MIN)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        {
            // One step: a part of them would look like all of them. They do not go to the
            // off-box collector again: it got them when they were made.
            let c = self.c();
            let tx = c.unchecked_transaction()?;
            for (ts, actor, ip, action, target, result) in &rows {
                let when = crate::events::fmt_ts(*ts);
                Self::append(&tx, actor, ip, action, &format!("{target} [from before the restore, {when}]"), result)?;
            }
            tx.commit()?;
        }
        let what = match common {
            Some(_) => format!("the database was replaced by an older copy, {} later audit entries carried over", rows.len()),
            None => {
                format!("the database was replaced by a copy with another history, all {} entries of this device carried over", rows.len())
            }
        };
        self.audit("system", "", "db.restored", &what, "ok")?;
        Ok(rows.len())
    }

    /// D108 (audit BKP-3), identity "keep": put this device's accounts back
    /// after a restore, from the database that was replaced: web users with
    /// their passwords and second factors, their groups and own permissions,
    /// recovery codes, paired devices and Home Assistant logins. The groups come
    /// too: the same number can be another group in the backup of another box (D188).
    /// The tasks in the bell get a mark, so that nobody here sees them as their own.
    /// The bell's marks go: they are those of the backup's users, with the same numbers (D161).
    /// Returns how many accounts were carried. An error changes nothing: also when no account
    /// that can manage users would be left, although this device had one.
    pub fn carry_over_accounts(&self, replaced: &Path) -> Result<usize> {
        const TABLES: &[&str] = &["perm_groups", "users", "user_groups", "user_perms", "recovery_codes", "devices", "ha_logins"];
        let old = rusqlite::Connection::open_with_flags(replaced, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let c = self.c();
        let cols_of = |conn: &rusqlite::Connection, t: &str| -> Result<Vec<String>> {
            let mut st = conn.prepare(&format!("PRAGMA table_info({t})"))?;
            let v = st.query_map([], |r| r.get::<_, String>(1))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(v)
        };
        c.execute_batch("BEGIN")?;
        let res = (|| -> Result<usize> {
            // Children first, then the accounts (ON DELETE CASCADE would do it,
            // but explicit is clearer).
            for t in TABLES.iter().rev() {
                c.execute(&format!("DELETE FROM {t}"), [])?;
            }
            for t in TABLES {
                let have = cols_of(&c, t)?;
                let cols: Vec<String> = cols_of(&old, t)?.into_iter().filter(|x| have.contains(x)).collect();
                if cols.is_empty() {
                    continue;
                }
                let list = cols.join(", ");
                let marks = vec!["?"; cols.len()].join(", ");
                let mut st = old.prepare(&format!("SELECT {list} FROM {t}"))?;
                let rows = st
                    .query_map([], |r| {
                        (0..cols.len()).map(|i| r.get::<_, rusqlite::types::Value>(i)).collect::<rusqlite::Result<Vec<_>>>()
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for row in rows {
                    // A row that no longer fits (e.g. a group the backup lacks) is skipped.
                    let _ = c.execute(&format!("INSERT OR IGNORE INTO {t} ({list}) VALUES ({marks})"), rusqlite::params_from_iter(row));
                }
            }
            c.execute("DELETE FROM notice_marks", [])?;
            // The tasks in the backup are of its own people: an account of this device can have
            // the same name. The mark is one that no user name can have.
            c.execute(
                "UPDATE notices SET actor = actor || ' (from a backup)' WHERE kind='task' AND actor<>'' AND actor NOT LIKE '%)'",
                [],
            )?;
            anyhow::ensure!(
                super::users::managers_in(&c)? > 0 || super::users::managers_in(&old).is_ok_and(|n| n == 0),
                "the accounts in the replaced database cannot be read"
            );
            Ok(c.query_row("SELECT COUNT(*) FROM users", [], |r| r.get::<_, i64>(0))? as usize)
        })();
        match res {
            Ok(n) => {
                c.execute_batch("COMMIT")?;
                Ok(n)
            }
            Err(e) => {
                let _ = c.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    /// D108 (audit BKP-3): after any restore, nothing signed in before it
    /// stays signed in: every web and app session ends and every paired app is
    /// revoked (it pairs again). Returns (sessions ended, apps revoked).
    pub fn sign_everyone_out(&self) -> Result<(usize, usize)> {
        let c = self.c();
        let s = c.execute("DELETE FROM sessions", [])?;
        let d = c.execute("UPDATE devices SET revoked = 1 WHERE revoked = 0", [])?;
        Ok((s, d))
    }

    /// Who could sign in with the database `replaced`.
    pub fn access_in(replaced: &Path) -> Result<Access> {
        let old = rusqlite::Connection::open_with_flags(replaced, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let list =
            |sql: &str| -> Result<Vec<String>> { Ok(old.prepare(sql)?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?) };
        Ok(Access {
            users: list("SELECT username FROM users ORDER BY username")?,
            ha_logins: list("SELECT label FROM ha_logins ORDER BY label")?,
            metrics_token: list("SELECT value FROM settings WHERE key = 'metrics.token_hash'")?.pop().unwrap_or_default(),
        })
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
}
