//! Accounts, permission groups and what each account may do (D49, D60).
//!
//! Part of [`Db`] (`db/mod.rs` has the types, the schema and opening).

use super::*;

impl Db {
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

    pub(super) fn exec_critical(&self, sql: &str, p: impl rusqlite::Params) -> Result<usize> {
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
}
