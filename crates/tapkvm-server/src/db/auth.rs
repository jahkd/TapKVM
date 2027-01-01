//! Everything that proves who is calling: authenticator secrets, recovery codes, Home Assistant logins, paired apps and their tokens, web sessions.
//!
//! Part of [`Db`] (`db/mod.rs` has the types, the schema and opening).

use super::*;

impl Db {
    // ------------------------------------------------------------------- TOTP
    /// (secret, enabled, last used step)
    /// The secret is stored encrypted (D135) and comes back decrypted.
    pub fn totp(&self, id: i64) -> Result<(Option<String>, bool, i64)> {
        let (secret, enabled, last): (Option<String>, bool, i64) =
            self.c().query_row("SELECT totp_secret, totp_enabled, totp_last_step FROM users WHERE id=?1", [id], |r| {
                Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get(2)?))
            })?;
        let secret = secret.map(|s| crate::secretbox::open(id, &s)).transpose()?;
        Ok((secret, enabled, last))
    }

    /// (enabled, last used step) without opening the secret: works while
    /// the device key is locked (D140).
    pub fn totp_state(&self, id: i64) -> Result<(bool, i64)> {
        Ok(self
            .c()
            .query_row("SELECT totp_enabled, totp_last_step FROM users WHERE id=?1", [id], |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?)))?)
    }

    pub fn set_totp(&self, id: i64, secret: Option<&str>, enabled: bool) -> Result<()> {
        if !enabled {
            // Recovery codes belong to one TOTP enrolment (G3).
            self.exec_critical("DELETE FROM recovery_codes WHERE user_id=?1", [id])?;
        }
        let sealed = secret.map(|s| crate::secretbox::seal(id, s)).transpose()?;
        self.exec_critical(
            "UPDATE users SET totp_secret=?2, totp_enabled=?3, totp_last_step=0 WHERE id=?1",
            params![id, sealed, enabled as i64],
        )?;
        Ok(())
    }

    /// D135 migration: encrypt authenticator secrets still stored as plain
    /// text (databases from before 1.0.12, restores of older backups).
    /// Returns how many were encrypted.
    pub fn encrypt_plain_secrets(&self) -> Result<usize> {
        let plain: Vec<(i64, String)> = {
            let c = self.c();
            let mut st = c.prepare("SELECT id, totp_secret FROM users WHERE totp_secret IS NOT NULL AND totp_secret NOT LIKE 'enc1:%'")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        };
        for (id, s) in &plain {
            let sealed = crate::secretbox::seal(*id, s)?;
            self.exec_critical("UPDATE users SET totp_secret=?2 WHERE id=?1", params![id, sealed])?;
        }
        Ok(plain.len())
    }

    /// After the clock moved backwards: no "last used step" may lie in the future.
    pub fn clamp_totp_steps(&self, now_step: i64) -> Result<usize> {
        self.exec_critical("UPDATE users SET totp_last_step=?1 WHERE totp_last_step > ?1", [now_step])
    }

    /// Record `step` as used only if the stored step is still `seen` (the
    /// value the check read): of several parallel requests with the same code,
    /// one wins. False = someone else used a code in between.
    pub fn claim_totp_step(&self, id: i64, seen: i64, step: i64) -> Result<bool> {
        Ok(self.exec_critical("UPDATE users SET totp_last_step=?3 WHERE id=?1 AND totp_last_step=?2", params![id, seen, step])? == 1)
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
                "SELECT d.id, d.user_id, u.username, d.name, d.platform, d.created, d.last_seen, d.last_ip, d.revoked,
                    (SELECT count(*) FROM device_reports r WHERE r.device_id = d.id)
                 FROM devices d JOIN users u ON u.id = d.user_id WHERE d.id=?1",
                [id],
                row_device,
            )
            .optional()?)
    }

    pub fn list_devices(&self) -> Result<Vec<Device>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT d.id, d.user_id, u.username, d.name, d.platform, d.created, d.last_seen, d.last_ip, d.revoked,
                    (SELECT count(*) FROM device_reports r WHERE r.device_id = d.id)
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
    /// prefix of the token hash: never the token itself.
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

    /// App sign-ins may not outlive a new, shorter limit (D115): each ends at
    /// the latest `max_secs` after it was issued. Returns how many were shortened.
    pub fn cap_app_sign_ins(&self, max_secs: i64) -> Result<usize> {
        self.exec_critical("UPDATE sessions SET expires = created + ?1 WHERE device_id IS NOT NULL AND expires > created + ?1", [max_secs])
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
    /// jumped): only the row-count cap applies, and nothing is deleted by age,
    /// since a wrong clock would wipe sessions, logs and audit history.
    /// Delete old rows relative to `now`: pass [`prune_clock`], not the wall
    /// clock, so a clock moved far ahead can't delete a year of audit trail at
    /// once (security review D1).
    /// Returns the audit entries that went, for the entry that [`crate::prune_logs`] writes.
    pub fn prune(&self, retention_days: u32, max_rows: u32, audit_days: u32, clock_trusted: bool, now: i64) -> Result<Option<AuditPruned>> {
        let c = self.c();
        if !clock_trusted {
            c.execute("DELETE FROM events WHERE id <= (SELECT id FROM events ORDER BY id DESC LIMIT 1 OFFSET ?1)", [max_rows as i64])?;
            return Ok(None);
        }
        c.execute("DELETE FROM sessions WHERE expires <= ?1", [now])?;
        c.execute("DELETE FROM device_reports WHERE ended < ?1", [(now - KEEP_DAYS * 86_400) * 1000])?;
        let cutoff_ms = (now - retention_days as i64 * 86_400) * 1000;
        c.execute("DELETE FROM events WHERE ts < ?1", [cutoff_ms])?;
        c.execute("DELETE FROM events WHERE id <= (SELECT id FROM events ORDER BY id DESC LIMIT 1 OFFSET ?1)", [max_rows as i64])?;
        let audit_cut = (now - audit_days as i64 * 86_400) * 1000;
        // Only entries from the start of the chain go (D175): the chain is in id
        // order, the times need not be (a clock that was wrong for a while).
        // Deleting an entry in the middle would break the chain.
        //
        // The first entry inside the retention time ends the part that can go. A time
        // more than a day ahead is wrong and ends nothing, or one such entry would
        // stop the pruning until that date.
        let ahead = (now + 86_400) * 1000;
        let keep_from: Option<i64> =
            c.query_row("SELECT MIN(id) FROM audit WHERE ts >= ?1 AND ts <= ?2", [audit_cut, ahead], |r| r.get(0))?;
        // In front of it, everything up to the last old entry is old, also an entry
        // with a future time: it was written before that one. After the last old entry
        // its true time is not known, so it stays until a later entry is old. An entry
        // with a time before the ones in front of it (a clock that fell back) proves
        // nothing either; `audit.anchor_ts` is the time of the newest deleted entry.
        let mut newest: i64 = c
            .query_row("SELECT value FROM settings WHERE key='audit.anchor_ts'", [], |r| r.get::<_, String>(0))
            .optional()?
            .and_then(|v| v.parse().ok())
            .unwrap_or(i64::MIN);
        // At most once a day: each deletion leaves an entry of its own.
        if newest > audit_cut - 86_400_000 {
            return Ok(None);
        }
        let mut last_old: Option<(i64, String)> = None;
        {
            let mut st = c.prepare("SELECT id, ts, hash FROM audit WHERE id < ?1 AND ts < ?2 ORDER BY id")?;
            let mut rows = st.query([keep_from.unwrap_or(i64::MAX), audit_cut])?;
            while let Some(r) = rows.next()? {
                let ts: i64 = r.get(1)?;
                if ts >= newest {
                    newest = ts;
                    last_old = Some((r.get(0)?, r.get(2)?));
                }
            }
        }
        let Some((last, anchor)) = last_old else { return Ok(None) };
        let gone = c.query_row("SELECT COUNT(*), MIN(id), MIN(ts), MAX(ts) FROM audit WHERE id <= ?1", [last], |r| {
            Ok(AuditPruned { count: r.get(0)?, first: r.get(1)?, last, from: r.get(2)?, to: r.get(3)? })
        })?;
        // One step: an anchor without its deletion would look like tampering.
        let tx = c.unchecked_transaction()?;
        for (key, value) in [("audit.anchor", anchor), ("audit.anchor_ts", newest.to_string())] {
            tx.execute(
                "INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [key, &value],
            )?;
        }
        tx.execute("DELETE FROM audit WHERE id <= ?1", [last])?;
        tx.commit()?;
        Ok(Some(gone))
    }

    /// Audit entries at the times `ts` (ms), chained as [`Db::audit`] does (tests:
    /// a clock that was wrong for a while).
    #[cfg(test)]
    pub fn audit_rows_at_for_test(&self, ts: &[i64]) -> Result<()> {
        let c = self.c();
        for t in ts {
            let prev: String = c
                .query_row("SELECT hash FROM audit ORDER BY id DESC LIMIT 1", [], |r| r.get(0))
                .optional()?
                .or(c.query_row("SELECT value FROM settings WHERE key='audit.anchor'", [], |r| r.get(0)).optional()?)
                .unwrap_or_else(|| GENESIS.into());
            let h = Self::audit_hash(&prev, *t, "a", "ip", "x", "", "ok");
            c.execute(
                "INSERT INTO audit(ts, actor, ip, action, target, result, prev_hash, hash) VALUES (?1,'a','ip','x','','ok',?2,?3)",
                params![t, prev, h],
            )?;
        }
        Ok(())
    }
}
