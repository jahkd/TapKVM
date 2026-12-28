//! Key/value settings changed from the admin page or `admin config`.
//!
//! Part of [`Db`] (`db/mod.rs` has the types, the schema and opening).

use super::*;

impl Db {
    // --------------------------------------------------------------- settings
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.c().query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn setting_bool(&self, key: &str, default: bool) -> bool {
        match self.setting(key).ok().flatten().as_deref() {
            Some("1") | Some("true") => true,
            Some("0") | Some("false") => false,
            _ => default,
        }
    }

    pub fn setting_u32(&self, key: &str, default: u32) -> u32 {
        self.setting(key).ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(default)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.exec_critical(
            "INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Every stored setting (restore merge, D92).
    pub fn all_settings(&self) -> Result<Vec<(String, String)>> {
        let c = self.c();
        let mut st = c.prepare("SELECT key, value FROM settings ORDER BY key")?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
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

    /// Tests: one text value from a query.
    #[cfg(test)]
    pub fn query_one_string(&self, sql: &str) -> Result<String> {
        Ok(self.c().query_row(sql, [], |r| r.get(0))?)
    }

    /// Raw SQL access for tests (tamper simulation).
    #[cfg(test)]
    pub fn exec_raw(&self, sql: &str) -> Result<()> {
        self.c().execute_batch(sql)?;
        Ok(())
    }
}
