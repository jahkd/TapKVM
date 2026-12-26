//! The bell (D161): tasks (a long action someone started, with its step and
//! result) and alerts (important warnings and errors, one item per kind of
//! problem, counted). Each item names the permission whose holders may see it;
//! its starter always may. Read and dismissed are kept per user.

use super::Db;
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Notice {
    pub id: i64,
    /// "task" or "alert".
    pub kind: String,
    /// Who started a task; empty for alerts.
    pub actor: String,
    /// The permission key whose holders see it.
    pub perm: String,
    /// What makes two items the same: a running task of the same key is handed
    /// back instead of starting another; an alert of the same key counts up.
    pub key: String,
    pub title: String,
    /// A page of the admin page (`#system/maintenance`), or empty.
    pub link: String,
    /// Tasks: running, ok, failed. Alerts: warn, error.
    pub state: String,
    pub step: String,
    pub progress: Option<u8>,
    pub result: String,
    pub count: i64,
    pub created: i64,
    pub updated: i64,
    pub finished: Option<i64>,
}

const COLS: &str = "id, kind, actor, perm, key, title, link, state, step, progress, result, count, created, updated, finished";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Notice> {
    Ok(Notice {
        id: r.get(0)?,
        kind: r.get(1)?,
        actor: r.get(2)?,
        perm: r.get(3)?,
        key: r.get(4)?,
        title: r.get(5)?,
        link: r.get(6)?,
        state: r.get(7)?,
        step: r.get(8)?,
        progress: r.get::<_, Option<i64>>(9)?.map(|p| p.clamp(0, 100) as u8),
        result: r.get(10)?,
        count: r.get(11)?,
        created: r.get(12)?,
        updated: r.get(13)?,
        finished: r.get(14)?,
    })
}

/// Text shown in the bell: one line, at most 300 characters.
fn line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect()
}

fn running(c: &Connection, key: &str) -> Result<Option<i64>> {
    let sql = "SELECT id FROM notices WHERE kind='task' AND state='running' AND key=?1 AND key<>''";
    Ok(c.query_row(sql, [key], |r| r.get(0)).optional()?)
}

impl Db {
    /// The running task with this key.
    pub fn notice_running(&self, key: &str) -> Result<Option<i64>> {
        running(&self.c(), key)
    }

    /// Start a task, or hand back the running one with the same key.
    pub fn notice_task_keyed(&self, actor: &str, perm: &str, key: &str, title: &str, link: &str) -> Result<(i64, bool)> {
        let c = self.c();
        if let Some(id) = running(&c, key)? {
            return Ok((id, false));
        }
        let now = crate::events::now_ms();
        c.execute(
            "INSERT INTO notices(kind, actor, perm, key, title, link, state, created, updated) VALUES ('task',?1,?2,?3,?4,?5,'running',?6,?6)",
            params![actor, perm, key, line(title), link, now],
        )?;
        Ok((c.last_insert_rowid(), true))
    }

    /// Start a task with no key (never handed back).
    pub fn notice_task(&self, actor: &str, perm: &str, title: &str, link: &str) -> Result<i64> {
        Ok(self.notice_task_keyed(actor, perm, "", title, link)?.0)
    }

    /// A running task's current step and progress (0 to 100), when known.
    pub fn notice_step(&self, id: i64, step: &str, progress: Option<u8>) -> Result<()> {
        self.c().execute(
            "UPDATE notices SET step=?2, progress=?3, updated=?4 WHERE id=?1 AND state='running'",
            params![id, line(step), progress.map(i64::from), crate::events::now_ms()],
        )?;
        Ok(())
    }

    /// A task ends: its result, and unread again for everyone who sees it.
    pub fn notice_finish(&self, id: i64, ok: bool, result: &str) -> Result<()> {
        let c = self.c();
        let now = crate::events::now_ms();
        c.execute(
            "UPDATE notices SET state=?2, result=?3, step='', progress=NULL, updated=?4, finished=?4 WHERE id=?1 AND state='running'",
            params![id, if ok { "ok" } else { "failed" }, line(result), now],
        )?;
        c.execute("UPDATE notice_marks SET read=0 WHERE notice_id=?1", [id])?;
        Ok(())
    }

    /// Raise an alert ("warn" or "error"). The same key again counts up, keeps
    /// the newest wording and is unread (and shown) again for everyone.
    pub fn notice_alert(&self, perm: &str, level: &str, title: &str, key: &str) -> Result<i64> {
        self.notice_alert_link(perm, level, title, key, "")
    }

    /// The same with a page of the admin page that it opens.
    pub fn notice_alert_link(&self, perm: &str, level: &str, title: &str, key: &str, link: &str) -> Result<i64> {
        let c = self.c();
        let now = crate::events::now_ms();
        let state = if level == "error" { "error" } else { "warn" };
        if let Some(id) = c.query_row("SELECT id FROM notices WHERE kind='alert' AND key=?1", [key], |r| r.get::<_, i64>(0)).optional()? {
            c.execute(
                "UPDATE notices SET count=count+1, title=?2, state=?3, perm=?4, updated=?5, link=?6 WHERE id=?1",
                params![id, line(title), state, perm, now, link],
            )?;
            c.execute("UPDATE notice_marks SET read=0, dismissed=0 WHERE notice_id=?1", [id])?;
            return Ok(id);
        }
        c.execute(
            "INSERT INTO notices(kind, actor, perm, key, title, link, state, created, updated, finished) VALUES ('alert','',?1,?2,?3,?6,?4,?5,?5,?5)",
            params![perm, key, line(title), state, now, link],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// Take back the alert with this key: what it asked for is done.
    pub fn notice_remove(&self, key: &str) -> Result<()> {
        let c = self.c();
        c.execute("DELETE FROM notice_marks WHERE notice_id IN (SELECT id FROM notices WHERE kind='alert' AND key=?1)", [key])?;
        c.execute("DELETE FROM notices WHERE kind='alert' AND key=?1", [key])?;
        Ok(())
    }

    pub fn notice(&self, id: i64) -> Result<Option<Notice>> {
        Ok(self.c().query_row(&format!("SELECT {COLS} FROM notices WHERE id=?1"), [id], row).optional()?)
    }

    pub fn notices_all(&self) -> Result<Vec<Notice>> {
        let c = self.c();
        let mut st = c.prepare(&format!("SELECT {COLS} FROM notices ORDER BY updated DESC, id DESC"))?;
        let v = st.query_map([], row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    /// What `user` sees: started by them or needing a permission they hold,
    /// not dismissed by them; with whether they have read it. Newest first.
    pub fn notices_for(&self, user_id: i64, username: &str, perms: &crate::perm::PermSet) -> Result<Vec<(Notice, bool)>> {
        let keys = crate::perm::keys(perms);
        let c = self.c();
        let mut st = c.prepare(&format!(
            "SELECT {COLS}, COALESCE(m.read,0), COALESCE(m.dismissed,0) FROM notices n
             LEFT JOIN notice_marks m ON m.notice_id=n.id AND m.user_id=?1 ORDER BY n.updated DESC, n.id DESC"
        ))?;
        let rows = st.query_map([user_id], |r| Ok((row(r)?, r.get::<_, i64>(15)? != 0, r.get::<_, i64>(16)? != 0)))?;
        let mut out = Vec::new();
        for r in rows {
            let (n, read, dismissed) = r?;
            if !dismissed && (n.actor == username || keys.contains(&n.perm.as_str())) {
                out.push((n, read));
            }
        }
        Ok(out)
    }

    /// Mark `ids` read or dismissed for `user_id` (the caller checked they see them).
    pub fn notices_mark(&self, user_id: i64, ids: &[i64], dismiss: bool) -> Result<()> {
        let c = self.c();
        for id in ids {
            c.execute("INSERT OR IGNORE INTO notice_marks(notice_id, user_id) VALUES (?1,?2)", params![id, user_id])?;
            if dismiss {
                c.execute("UPDATE notice_marks SET dismissed=1, read=1 WHERE notice_id=?1 AND user_id=?2", params![id, user_id])?;
            } else {
                c.execute("UPDATE notice_marks SET read=1 WHERE notice_id=?1 AND user_id=?2", params![id, user_id])?;
            }
        }
        Ok(())
    }

    /// Finished items older than `days`, and beyond the newest `keep`, go;
    /// running tasks stay.
    pub fn notices_prune(&self, now_ms: i64, days: i64, keep: i64) -> Result<usize> {
        let c = self.c();
        let mut n = c.execute("DELETE FROM notices WHERE state<>'running' AND updated < ?1", [now_ms - days * 86_400_000])?;
        n += c.execute(
            "DELETE FROM notices WHERE state<>'running' AND id NOT IN
             (SELECT id FROM notices WHERE state<>'running' ORDER BY updated DESC, id DESC LIMIT ?1)",
            [keep],
        )?;
        c.execute("DELETE FROM notice_marks WHERE notice_id NOT IN (SELECT id FROM notices) OR user_id NOT IN (SELECT id FROM users)", [])?;
        Ok(n)
    }

    /// At start: a task still "running" was cut off by a restart.
    pub fn notices_interrupted(&self) -> Result<usize> {
        let now = crate::events::now_ms();
        Ok(self.c().execute(
            "UPDATE notices SET state='failed', result='TapKVM restarted while this ran; check the outcome and start it again if needed',
             step='', progress=NULL, updated=?1, finished=?1 WHERE state='running'",
            [now],
        )?)
    }

    #[cfg(test)]
    pub fn notice_backdate(&self, id: i64, ms: i64) -> Result<()> {
        self.c().execute("UPDATE notices SET updated=?2, created=?2 WHERE id=?1", params![id, ms])?;
        Ok(())
    }
}
