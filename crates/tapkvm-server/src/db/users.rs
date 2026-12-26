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
        managers_in(&self.c())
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

    /// [`Db::update_group`], kept only when a user manager is left (D175).
    pub fn update_group_keeping_a_manager(&self, id: i64, name: &str, description: &str, perms: &crate::perm::PermSet) -> Result<bool> {
        self.keeping_a_manager(|c| {
            c.execute(
                "UPDATE perm_groups SET name=?2, description=?3, perms=?4 WHERE id=?1",
                params![id, name, description, crate::perm::to_list(perms)],
            )
            .map(|_| ())
        })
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
            write_access(&tx, id, groups, direct)?;
            tx.commit()?;
        }
        self.mark_critical();
        Ok(())
    }

    /// [`Db::set_user_access`], kept only when a user manager is left (D175).
    pub fn set_user_access_keeping_a_manager(&self, id: i64, groups: &[i64], direct: &crate::perm::PermSet) -> Result<bool> {
        self.keeping_a_manager(|c| write_access(c, id, groups, direct))
    }

    /// Disable (or enable) a user, kept only when a user manager is left (D175).
    pub fn set_disabled_keeping_a_manager(&self, id: i64, disabled: bool) -> Result<bool> {
        self.keeping_a_manager(|c| c.execute("UPDATE users SET disabled=?2 WHERE id=?1", params![id, disabled as i64]).map(|_| ()))
    }

    /// Delete a user, kept only when a user manager is left (D175).
    pub fn delete_user_keeping_a_manager(&self, id: i64) -> Result<bool> {
        self.keeping_a_manager(|c| remove_user(c, id))
    }

    /// [`Db::set_role`], kept only when a user manager is left (D175).
    pub fn set_role_keeping_a_manager(&self, id: i64, role: &str) -> Result<bool> {
        let (groups, direct) = self.role_access(id, role)?;
        self.set_user_access_keeping_a_manager(id, &groups, &direct)
    }

    /// The groups and direct permissions `id` has after a legacy role change.
    fn role_access(&self, id: i64, role: &str) -> Result<(Vec<i64>, crate::perm::PermSet)> {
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
        Ok((groups, direct))
    }

    /// Run `change` and keep it only when an enabled user who can manage users is
    /// left (D175). Returns false (nothing changed) otherwise.
    /// The change and the check are one transaction under the connection's lock,
    /// so two changes at the same time cannot both pass the check.
    pub fn keeping_a_manager(&self, change: impl FnOnce(&Connection) -> rusqlite::Result<()>) -> Result<bool> {
        {
            let mut c = self.c();
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            change(&tx)?;
            if managers_in(&tx)? == 0 {
                tx.rollback()?;
                return Ok(false);
            }
            tx.commit()?;
        }
        self.mark_critical();
        Ok(true)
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
        let (groups, direct) = self.role_access(id, role)?;
        self.set_user_access(id, &groups, &direct)
    }

    pub fn set_note(&self, id: i64, note: &str) -> Result<()> {
        self.exec_critical("UPDATE users SET note=?2 WHERE id=?1", params![id, note])?;
        Ok(())
    }

    pub fn delete_user(&self, id: i64) -> Result<()> {
        {
            let mut c = self.c();
            let tx = c.transaction()?;
            remove_user(&tx, id)?;
            tx.commit()?;
        }
        self.mark_critical();
        Ok(())
    }
}

/// Delete `id` with what does not go by itself (`ON DELETE CASCADE`): the next account can get
/// the same number or the same name. Its dismissed notices go, and its tasks keep the name with
/// a mark that no user name can have, so that a new account does not see them as its own.
fn remove_user(c: &Connection, id: i64) -> rusqlite::Result<()> {
    c.execute("DELETE FROM notice_marks WHERE user_id=?1", [id])?;
    c.execute(
        "UPDATE notices SET actor = actor || ' (deleted)' WHERE kind='task' AND actor = (SELECT username FROM users WHERE id=?1)",
        [id],
    )?;
    c.execute("DELETE FROM users WHERE id=?1", [id])?;
    Ok(())
}

/// The groups and direct permissions of `id`, and its legacy role, in one go.
fn write_access(c: &Connection, id: i64, groups: &[i64], direct: &crate::perm::PermSet) -> rusqlite::Result<()> {
    c.execute("DELETE FROM user_groups WHERE user_id=?1", [id])?;
    for g in groups {
        c.execute("INSERT OR IGNORE INTO user_groups(user_id, group_id) VALUES (?1, ?2)", params![id, g])?;
    }
    c.execute("DELETE FROM user_perms WHERE user_id=?1", [id])?;
    for p in direct {
        c.execute("INSERT INTO user_perms(user_id, perm) VALUES (?1, ?2)", params![id, p.key()])?;
    }
    c.execute("UPDATE users SET role=?2 WHERE id=?1", params![id, crate::perm::legacy_role(groups)])?;
    Ok(())
}

/// Enabled users who hold `users.manage` (their groups' permissions or their
/// own), read on `c` (inside a transaction too).
pub(super) fn managers_in(c: &Connection) -> Result<i64> {
    let ids: Vec<i64> = {
        let mut st = c.prepare("SELECT id FROM users WHERE disabled=0")?;
        st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    let key = crate::perm::Perm::UsersManage.key();
    let mut n = 0;
    for id in ids {
        let direct: i64 = c.query_row("SELECT COUNT(*) FROM user_perms WHERE user_id=?1 AND perm=?2", params![id, key], |r| r.get(0))?;
        let mut has = direct > 0;
        if !has {
            let mut st = c.prepare("SELECT group_id FROM user_groups WHERE user_id=?1")?;
            let groups: Vec<i64> = st.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            for g in groups {
                let perms = if g < crate::perm::FIRST_CUSTOM_GROUP {
                    crate::perm::builtin_perms(g)
                } else {
                    let p: Option<String> = c.query_row("SELECT perms FROM perm_groups WHERE id=?1", [g], |r| r.get(0)).optional()?;
                    p.map(|p| crate::perm::parse_list(&p)).unwrap_or_default()
                };
                if perms.contains(&crate::perm::Perm::UsersManage) {
                    has = true;
                    break;
                }
            }
        }
        n += i64::from(has);
    }
    Ok(n)
}
