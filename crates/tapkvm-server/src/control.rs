//! Local admin control channel for the `tapkvm-server admin …` CLI (DECISIONS.md D34).
//!
//! The running server listens on `<runtime_dir>/control.sock` (on the Pi:
//! `/run/tapkvm-server/control.sock`). Only **root** (or the same OS user the
//! server runs as) may connect (checked with SO_PEERCRED). This is the
//! recovery path for a lost TOTP device: `sudo tapkvm-server admin totp reset <user>`
//! over SSH.
//!
//! When the server is not running, the CLI executes the same [`Ctl`] commands
//! directly against the database file and flushes it with verification.

use crate::app::App;
use crate::auth;
use crate::db::Db;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

pub const ACTOR: &str = "cli(root)";
pub const IP: &str = "local";

/// The actor of the entries that a command makes.
pub fn actor() -> String {
    let name = PERSON.try_with(Clone::clone).unwrap_or_default();
    if name.is_empty() { ACTOR.into() } else { format!("cli(root, {name})") }
}

tokio::task_local! {
    static PERSON: String;
}

/// Who used `sudo` for this process.
pub fn person() -> Option<String> {
    std::env::var("SUDO_USER").ok().filter(|n| n != "root")
}

/// Run `f` for the person `name`.
pub async fn as_person<F: std::future::Future>(name: Option<&str>, f: F) -> F::Output {
    let plain = |n: &&str| {
        n.len() <= 32
            && n.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            && n.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
    };
    PERSON.scope(name.filter(plain).unwrap_or_default().to_string(), f).await
}

/// A command from an account that may not run it.
/// In the trail once for each window: the server's own account has no reason to try.
pub fn refuse(app: &App, uid: u32, c: &Ctl) {
    let what = serde_json::to_value(c).ok().and_then(|v| v["cmd"].as_str().map(String::from)).unwrap_or_default();
    tracing::warn!("rejected root-only admin command {what} from uid {uid}");
    if app.login_ip.refusal(&format!("cli|{uid}|{what}")).is_some() {
        let _ = app.db.audit(&format!("cli(uid {uid})"), IP, "cli.refused", &what, "refused: this command needs root");
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Ctl {
    Status,
    UserList,
    UserAdd {
        name: String,
        role: String,
        password: Option<String>,
    },
    UserDel {
        name: String,
    },
    UserPasswd {
        name: String,
        password: Option<String>,
    },
    UserRole {
        name: String,
        role: String,
    },
    /// Replace a user's permission groups (names or ids), keeping extra permissions (G15).
    UserGroups {
        name: String,
        groups: Vec<String>,
    },
    /// Permission groups with their permissions (G15).
    GroupList,
    UserEnable {
        name: String,
        enabled: bool,
    },
    SessionsRevoke {
        name: String,
    },
    TotpStatus {
        name: String,
    },
    TotpReset {
        name: String,
    },
    DeviceList,
    DeviceRevoke {
        id: i64,
    },
    /// The stream of a device in its last connections (D263).
    DeviceReports {
        id: i64,
    },
    Pair {
        name: String,
    },
    /// Virtual media (D74): status, or insert the named image / eject first.
    KvmMedia {
        #[serde(default)]
        insert: Option<String>,
        #[serde(default)]
        eject: bool,
        #[serde(default)]
        cdrom: bool,
        #[serde(default)]
        read_only: bool,
    },
    /// Macro names, or one macro's script (D73).
    KvmMacros {
        #[serde(default)]
        name: Option<String>,
    },
    KvmMacroSet {
        name: String,
        script: String,
    },
    KvmMacroRm {
        name: String,
    },
    /// Firewall (D84): status, or do `action` first (on, off, allow, deny, confirm).
    Firewall {
        #[serde(default)]
        action: Option<String>,
        /// For allow and deny: `8080`, `8080/tcp`, `53/udp`.
        #[serde(default)]
        port: Option<String>,
        #[serde(default)]
        from: String,
        #[serde(default)]
        note: String,
    },
    /// Power control (D75): status, or do `action` first (wake, press, force_off, reset).
    Power {
        #[serde(default)]
        action: Option<String>,
    },
    /// Remote keyboard/mouse status; `test` also asks a serial adapter (D72).
    Kvm {
        #[serde(default)]
        test: bool,
    },
    /// The firmware of a Pico on the serial line (D248).
    KvmFirmware {
        action: crate::kvm::firmware::Job,
    },
    LoginCode {
        name: String,
    },
    AuditVerify,
    AuditList {
        limit: u32,
    },
    Logs {
        level: String,
        limit: u32,
        q: String,
    },
    Flush,
    /// The security tools (D119, D121). `enable`: `None` only reports;
    /// `Some(names)` schedules those (all four when empty) for installing.
    /// `once`: do nothing if this device was offered them before.
    Tools {
        enable: Option<Vec<String>>,
        once: bool,
    },
    SettingsList,
    SettingSet {
        key: String,
        value: String,
    },
    /// Every setting with value, default, type and help (D64).
    ConfigShow,
    /// Apply staged changes atomically: `None` = back to the default.
    ConfigCommit {
        changes: Vec<(String, Option<String>)>,
    },
    /// The admin page over the internet, from the command line (D188): off (with the
    /// lock file, which the command line writes itself as root), or on again.
    Page {
        on: bool,
    },
    /// Remote access through Cloudflare (D159): status, or turn it off.
    Tunnel {
        #[serde(default)]
        off: bool,
    },
    /// Wi-Fi and Bluetooth (D220): status, or change one of them.
    Radio {
        #[serde(default)]
        wifi: Option<crate::netd_compliance::WifiChoice>,
        #[serde(default)]
        bluetooth: Option<bool>,
    },
    /// The monthly system updates (D197): schedule, last run, waiting restart.
    UpdatesStatus,
    /// The log of a run (its id), or of the last one.
    UpdatesLog {
        #[serde(default)]
        id: Option<i64>,
    },
    UpdatesSchedule {
        #[serde(flatten)]
        set: crate::api::UpdatesSet,
    },
    UpdatesRun,
    /// `force`: also while someone uses the device.
    UpdatesRestart {
        #[serde(default)]
        force: bool,
    },
    /// `window`: to the next window, else by an hour.
    UpdatesPostpone {
        #[serde(default)]
        window: bool,
    },
    /// Record an action the command line did itself as root (updates, D89).
    AuditNote {
        action: String,
        target: String,
        result: String,
    },
}

#[cfg(unix)]
/// Commands only root may run (root actions need a root check):
/// the server's own account is not enough. Debug builds (a developer's PC,
/// where the server runs as you) also accept the server's uid.
pub fn root_only(c: &Ctl) -> bool {
    // What only reads. Everything else, a new command too, is root's (D188).
    !matches!(
        c,
        Ctl::Status
            | Ctl::UserList
            | Ctl::GroupList
            | Ctl::TotpStatus { .. }
            | Ctl::DeviceList
            | Ctl::KvmMedia { insert: None, eject: false, .. }
            | Ctl::KvmMacros { .. }
            | Ctl::Firewall { action: None, .. }
            | Ctl::Power { action: None }
            | Ctl::Kvm { test: false }
            | Ctl::AuditVerify
            | Ctl::AuditList { .. }
            | Ctl::Logs { .. }
            | Ctl::Tools { enable: None, .. }
            | Ctl::SettingsList
            | Ctl::ConfigShow
            | Ctl::Tunnel { off: false }
            | Ctl::Radio { wifi: None, bluetooth: None }
            | Ctl::UpdatesStatus
            | Ctl::UpdatesLog { .. }
    )
}

#[cfg(unix)]
/// May `uid` run `c`? `server_uid`: the uid the server runs as.
pub fn peer_allowed(c: &Ctl, uid: u32, server_uid: u32) -> bool {
    uid == 0 || (uid == server_uid && (!root_only(c) || cfg!(debug_assertions)))
}

/// Commands that need the live server (RAM-only state).
pub fn needs_server(c: &Ctl) -> bool {
    matches!(
        c,
        Ctl::Pair { .. }
            | Ctl::Tunnel { .. }
            | Ctl::Radio { .. }
            | Ctl::LoginCode { .. }
            | Ctl::Tools { .. }
            | Ctl::Kvm { .. }
            | Ctl::KvmFirmware { .. }
            | Ctl::KvmMedia { .. }
            | Ctl::Power { .. }
            | Ctl::Firewall { .. }
            | Ctl::UpdatesStatus
            | Ctl::UpdatesLog { .. }
            | Ctl::UpdatesSchedule { .. }
            | Ctl::UpdatesRun
            | Ctl::UpdatesRestart { .. }
            | Ctl::UpdatesPostpone { .. }
    )
}

/// Which of the security tools to schedule on this system (D121): the ones
/// asked for (all when `names` is empty) that this OS can have, and the rest.
/// `status`: the root helper's report (`tools.<name>.supported`).
pub fn plan_tools(status: &Value, names: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut on, mut unsupported) = (vec![], vec![]);
    for t in crate::netd_tools::TOOLS {
        if !names.is_empty() && !names.iter().any(|n| n == t) {
            continue;
        }
        if status["tools"][*t]["supported"] == json!(true) { on.push(t.to_string()) } else { unsupported.push(t.to_string()) }
    }
    (on, unsupported)
}

/// The refusal when a change would leave no enabled user who can manage users.
const LAST_MANAGER: &str =
    "refused: that removes the last admin (the last enabled user who can manage users). Give that permission to someone else first";

/// [`LAST_MANAGER`] as the answer, with an entry in the trail: refused commands are recorded too.
fn last_manager<T>(db: &Db, action: &str, target: &str) -> anyhow::Result<T> {
    let _ = db.audit(&actor(), IP, action, target, "refused: last user manager");
    anyhow::bail!("{LAST_MANAGER}")
}

fn user(db: &Db, name: &str) -> anyhow::Result<crate::db::User> {
    db.user_by_name(name)?.ok_or_else(|| anyhow::anyhow!("no such user '{name}'"))
}

/// `admin updates …` (D197): the same functions as the admin page.
async fn system_updates(a: &App, c: Ctl, audit: &impl Fn(&str, &str)) -> anyhow::Result<Value> {
    use crate::os_updates::{self as job, Env, restart};
    let refused = |e: crate::api::ApiErr| anyhow::anyhow!(e.message().to_string());
    let (who, env) = (actor(), Env::live(a));
    match c {
        Ctl::UpdatesLog { id } => return job::log(a, id).await.map_err(|e| anyhow::anyhow!(e)),
        Ctl::UpdatesSchedule { set } => {
            let what = crate::api::set_schedule(a, set).await.map_err(refused)?;
            audit("job.schedule", &what);
        }
        Ctl::UpdatesRun => {
            audit("job.run", job::ID);
            let id = job::start(a, &env, &who, IP, None).await.map_err(|e| anyhow::anyhow!(e.text().to_string()))?;
            return Ok(json!({ "started": id }));
        }
        Ctl::UpdatesRestart { force } => {
            if !force && let Some(user) = restart::in_use(a) {
                anyhow::bail!("{user}. To restart in any case, use --force");
            }
            let ack = force.then_some(crate::risk::REBOOT_IN_USE);
            let req = crate::api::restart_request(a, &who, IP, ack).map_err(refused)?;
            let r = crate::api::saved_then(a, &who, IP, "system.reboot", "reboot", req, ack).await;
            let _ = crate::api::restart_answer(a, r).map_err(refused)?;
            return Ok(json!({ "restarting": true }));
        }
        Ctl::UpdatesPostpone { window } => {
            let until = if window { restart::Until::Window } else { restart::Until::Hour };
            let after = restart::postpone(a, &env, &who, IP, until).map_err(|e| anyhow::anyhow!(e))?;
            return Ok(json!({ "after": after }));
        }
        _ => {}
    }
    Ok(job::details(a).await)
}

/// Execute a command. `app` is `Some` inside the running server.
pub async fn execute(db: &Db, app: Option<&App>, c: Ctl) -> anyhow::Result<Value> {
    let audit = |action: &str, target: &str| {
        let who = actor();
        let _ = db.audit(&who, IP, action, target, "ok");
        tracing::warn!("AUDIT {who}: {action} {target}");
    };
    Ok(match c {
        Ctl::Status => {
            let users = db.list_users()?;
            let mut v = json!({
                "server": if app.is_some() { "running" } else { "stopped" },
                "users": users.len(),
                "admins": users.iter().filter(|u| u.role == "admin").count(),
                "devices": db.list_devices()?.len(),
                "audit": db.audit_verify()?,
            });
            if let Some(a) = app {
                v["version"] = env!("CARGO_PKG_VERSION").into();
                v["name"] = a.server_name().into();
                v["uptime_s"] = a.started.elapsed().as_secs().into();
                v["stream"] = json!(a.hub.status());
                v["video"] = json!(a.hub.video_config());
                v["viewers"] = a.hub.viewer_count().into();
                v["input"] = json!(*a.input.lock().unwrap());
                v["audio"] = json!(*a.audio.lock().unwrap());
                v["storage"] = json!(*a.storage.lock().unwrap());
                v["fingerprint"] = crate::tls::pretty(&a.tls_fingerprint).into();
            }
            v
        }
        Ctl::UserList => json!(db.list_users()?),
        Ctl::UserAdd { name, role, password } => {
            anyhow::ensure!(auth::valid_username(&name), "invalid username (2–32 chars: letters, digits, . _ -)");
            anyhow::ensure!(role == "admin" || role == "viewer", "role must be admin or viewer");
            anyhow::ensure!(db.user_by_name(&name)?.is_none(), "user '{name}' already exists");
            let pw = password.unwrap_or_else(|| auth::generate_password_for(&name, auth::password_min(db).max(16)));
            if let Some(why) = auth::password_problem(&pw, &name, auth::password_min(db)) {
                anyhow::bail!(why);
            }
            let p2 = pw.clone();
            let hash = tokio::task::spawn_blocking(move || auth::hash_password(&p2)).await??;
            let id = db.create_user(&name, &hash, &role, "created by CLI")?;
            audit("user.create", &format!("{name} ({role})"));
            json!({ "id": id, "username": name, "role": role, "password": pw })
        }
        Ctl::UserDel { name } => {
            let u = user(db, &name)?;
            // By permission, not by the old role (D175); check and change in one step.
            if !db.delete_user_keeping_a_manager(u.id)? {
                return last_manager(db, "user.delete", &name);
            }
            if let Some(a) = app {
                a.sessions.delete_user(u.id);
                a.hub.kick_where(|v| v.user.eq_ignore_ascii_case(&name));
            }
            audit("user.delete", &name);
            json!({ "deleted": name })
        }
        Ctl::UserPasswd { name, password } => {
            let u = user(db, &name)?;
            let pw = password.unwrap_or_else(|| auth::generate_password_for(&name, auth::password_min(db).max(16)));
            if let Some(why) = auth::password_problem(&pw, &name, auth::password_min(db)) {
                anyhow::bail!(why);
            }
            let p2 = pw.clone();
            let hash = tokio::task::spawn_blocking(move || auth::hash_password(&p2)).await??;
            db.set_password(u.id, &hash)?;
            // The recovery path: a new password also enables the account, and the
            // audit trail says so (D175).
            if u.disabled {
                db.set_disabled(u.id, false)?;
                audit("user.enable", &format!("{name} (with a new password)"));
            }
            match app {
                Some(a) => a.sessions.delete_user(u.id),
                None => db.delete_user_sessions(u.id)?,
            }
            audit("user.password_reset", &name);
            json!({ "username": name, "password": pw, "sessions_revoked": true })
        }
        Ctl::UserRole { name, role } => {
            let u = user(db, &name)?;
            anyhow::ensure!(role == "admin" || role == "viewer", "role must be admin or viewer");
            if !db.set_role_keeping_a_manager(u.id, &role)? {
                return last_manager(db, "user.role", &format!("{name} -> {role}"));
            }
            if let Some(a) = app {
                a.sessions.end_codes(u.id);
            }
            audit("user.role", &format!("{name} -> {role}"));
            json!({ "username": name, "role": role })
        }
        Ctl::GroupList => {
            let mut v = vec![];
            for g in db.list_groups()? {
                v.push(json!({ "id": g.id, "name": g.name, "description": g.description, "perms": crate::perm::to_list(&db.group_perms(g.id)?) }));
            }
            json!(v)
        }
        Ctl::UserGroups { name, groups } => {
            let u = user(db, &name)?;
            let all = db.list_groups()?;
            let mut ids = vec![];
            for g in groups.iter().map(|g| g.trim()).filter(|g| !g.is_empty()) {
                let found = all.iter().find(|x| x.name.eq_ignore_ascii_case(g) || x.id.to_string() == g);
                let found = found.ok_or_else(|| {
                    anyhow::anyhow!("no group '{g}' (the groups are listed on the admin page: Clients & users → Permission groups)")
                })?;
                if !ids.contains(&found.id) {
                    ids.push(found.id);
                }
            }
            let direct = db.user_direct_perms(u.id)?;
            let mut after = direct.clone();
            for g in &ids {
                after.extend(db.group_perms(*g)?);
            }
            // As on the page: never leave nobody able to manage users.
            let names: Vec<String> = all.iter().filter(|g| ids.contains(&g.id)).map(|g| g.name.clone()).collect();
            let what = format!("{name}: groups [{}], extra [{}]", names.join(", "), crate::perm::to_list(&direct));
            if !db.set_user_access_keeping_a_manager(u.id, &ids, &direct)? {
                return last_manager(db, "user.access", &what);
            }
            audit("user.access", &what);
            if let Some(a) = app {
                // Permissions are read at sign-in: sign them out so the change applies now.
                a.sessions.delete_user(u.id);
            }
            json!({ "username": name, "groups": names })
        }
        Ctl::UserEnable { name, enabled } => {
            let u = user(db, &name)?;
            if !db.set_disabled_keeping_a_manager(u.id, !enabled)? {
                return last_manager(db, if enabled { "user.enable" } else { "user.disable" }, &name);
            }
            if !enabled && let Some(a) = app {
                a.sessions.delete_user(u.id);
                a.hub.kick_where(|v| v.user.eq_ignore_ascii_case(&name));
            }
            audit(if enabled { "user.enable" } else { "user.disable" }, &name);
            json!({ "username": name, "enabled": enabled })
        }
        Ctl::SessionsRevoke { name } => {
            let u = user(db, &name)?;
            match app {
                Some(a) => {
                    a.sessions.delete_user(u.id);
                    a.hub.kick_where(|v| v.user.eq_ignore_ascii_case(&name));
                }
                None => db.delete_user_sessions(u.id)?,
            }
            audit("sessions.revoke", &name);
            json!({ "username": name, "revoked": true })
        }
        Ctl::TotpStatus { name } => {
            let u = user(db, &name)?;
            json!({ "username": name, "totp_enabled": u.totp_enabled, "recovery_codes_left": db.recovery_codes_left(u.id)? })
        }
        Ctl::TotpReset { name } => {
            let u = user(db, &name)?;
            db.set_totp(u.id, None, false)?;
            audit("totp.reset", &name);
            json!({ "username": name, "totp_enabled": false })
        }
        Ctl::DeviceList => json!(db.list_devices()?),
        Ctl::DeviceReports { id } => {
            let d = db.device(id)?.ok_or_else(|| anyhow::anyhow!("no device #{id}"))?;
            if let Some(a) = app {
                crate::keep_reports(a, true);
            }
            let list = db.device_reports(id)?;
            audit("device.reports", &format!("{} of {}", d.name, d.username));
            json!({ "user": d.username, "device_name": d.name, "connections": list })
        }
        Ctl::DeviceRevoke { id } => {
            let d = db.device(id)?.ok_or_else(|| anyhow::anyhow!("no device #{id}"))?;
            db.revoke_device(id)?;
            if let Some(a) = app {
                a.hub.kick_where(|v| v.device_id == Some(id));
            }
            audit("device.revoke", &format!("{} of {}", d.name, d.username));
            json!({ "revoked": id })
        }
        Ctl::Firewall { action, port, from, note } => {
            use crate::firewall as fw;
            let a = app.ok_or_else(|| anyhow::anyhow!("this needs the running server"))?;
            let mut done = None;
            if let Some(act) = action {
                let mut rules = fw::custom_rules(a);
                let mut on = fw::enabled(a);
                let named = || fw::parse_port(port.as_deref().unwrap_or("")).map_err(|e| anyhow::anyhow!(e));
                match act.as_str() {
                    "confirm" => {}
                    "on" => on = true,
                    "off" => on = false,
                    "allow" => {
                        let (p, proto) = named()?;
                        rules.retain(|r| !(r.port == p && r.proto == proto));
                        rules.push(fw::Rule { port: p, proto, from: from.clone(), note: note.clone() });
                    }
                    "deny" => {
                        let (p, proto) = named()?;
                        let before = rules.len();
                        rules.retain(|r| !(r.port == p && r.proto == proto));
                        anyhow::ensure!(
                            rules.len() != before,
                            "no rule of your own for {p}/{proto} (the ports TapKVM opens itself close when the feature is turned off)"
                        );
                    }
                    other => anyhow::bail!("unknown firewall action: {other}"),
                }
                if act == "confirm" {
                    done = Some(match fw::confirm_pending(a).await.map_err(|e| anyhow::anyhow!(e))? {
                        Some(e) => {
                            audit("firewall.confirm", if e { "on" } else { "off" });
                            "kept".to_string()
                        }
                        None => "nothing was waiting".to_string(),
                    });
                } else {
                    fw::apply_pending(a, on, rules).await.map_err(|e| anyhow::anyhow!(e))?;
                    audit("firewall.change", &format!("{act} {} (to be confirmed)", port.clone().unwrap_or_default()));
                    done = Some(format!("applied: undone in {} s unless confirmed", fw::CONFIRM_SECS));
                }
            }
            let mut j = fw::status_json(a).await;
            j["done"] = json!(done);
            j
        }
        Ctl::Power { action } => {
            let a = app.ok_or_else(|| anyhow::anyhow!("this needs the running server"))?;
            let mut done = None;
            if action.as_deref() == Some("confirm_pins") {
                let what = crate::power::confirm_pins(a).map_err(|e| anyhow::anyhow!(e))?;
                audit("power.pins_confirmed", &what);
                done = Some(format!("pins confirmed: {what}"));
            } else if let Some(name) = action {
                let act = crate::power::Action::parse(&name).ok_or_else(|| anyhow::anyhow!("unknown power action: {name}"))?;
                let msg = crate::power::act(a, act).await.map_err(|e| anyhow::anyhow!(e))?;
                audit(&format!("power.{}", act.as_str()), &msg);
                done = Some(msg);
            }
            let mut j = crate::power::json(a).await;
            j["done"] = json!(done);
            j
        }
        Ctl::KvmMedia { insert, eject, cdrom, read_only } => {
            let a = app.ok_or_else(|| anyhow::anyhow!("this needs the running server"))?;
            if let Some(name) = insert {
                let what =
                    format!("{name} ({}, {})", if cdrom { "CD-ROM" } else { "disk" }, if read_only { "read-only" } else { "writable" });
                crate::kvm::media_set(a, Some(name), cdrom, read_only).await.map_err(|e| anyhow::anyhow!(e))?;
                audit("kvm.media_insert", &what);
            } else if eject {
                crate::kvm::media_set(a, None, false, true).await.map_err(|e| anyhow::anyhow!(e))?;
                audit("kvm.media_eject", "");
            }
            crate::kvm::media_json(a)
        }
        Ctl::KvmMacros { name } => {
            let all = crate::kvm::typing::macros_of(db);
            match name {
                Some(n) => {
                    let m = all.into_iter().find(|m| m.name == n).ok_or_else(|| anyhow::anyhow!("no macro called \"{n}\""))?;
                    json!({ "name": m.name, "script": m.script })
                }
                None => json!({ "macros": all.into_iter().map(|m| m.name).collect::<Vec<_>>() }),
            }
        }
        Ctl::KvmMacroSet { name, script } => {
            let layout =
                db.setting("kvm.layout")?.as_deref().and_then(crate::kvm::layout::by_id).unwrap_or_else(crate::kvm::layout::default);
            crate::kvm::typing::save_macro(db, layout, &name, &script).map_err(|e| anyhow::anyhow!(e))?;
            audit("kvm.macro_save", &name);
            json!({ "saved": name })
        }
        Ctl::KvmMacroRm { name } => {
            anyhow::ensure!(crate::kvm::typing::delete_macro(db, &name).map_err(|e| anyhow::anyhow!(e))?, "no macro called \"{name}\"");
            audit("kvm.macro_delete", &name);
            json!({ "deleted": name })
        }
        Ctl::KvmFirmware { action } => {
            let a = app.ok_or_else(|| anyhow::anyhow!("this needs the running server"))?;
            match action {
                crate::kvm::firmware::Job::Newest => crate::kvm::firmware_newest(a, &actor(), "").await,
                _ => tokio::task::block_in_place(|| crate::kvm::firmware_job_now(a, action, &actor(), "")),
            }
            .map_err(|e| anyhow::anyhow!(e))?
        }
        Ctl::Kvm { test } => {
            let a = app.ok_or_else(|| anyhow::anyhow!("this needs the running server"))?;
            let s = crate::kvm::KvmSettings::load(a);
            // Waits for the adapter (some seconds at most) on this worker thread.
            let asked = (test && s.adapter.is_serial() && !s.serial_port.is_empty()).then(|| tokio::task::block_in_place(|| a.kvm.test(a)));
            let (available, note) = a.kvm.availability(a);
            let ports = crate::kvm::serial_ports();
            json!({
                "help": a.kvm.help(a),
                "port_warning": crate::kvm::port_warning(&s, &crate::kvm::board_usb_ports(&ports), &ports),
                "adapter_advice": crate::kvm::adapter_advice(crate::board::current()), "adapter_needed": !crate::board::current().usb_gadget.supported,
                "enabled": s.enabled, "adapter": s.adapter.as_str(), "adapter_label": s.adapter.label(),
                "serial_port": s.serial_port, "serial_baud": s.serial_baud, "mouse_mode": s.mode.as_str(),
                "available": available, "note": note, "usb_state": crate::kvm::usb_state(),
                "adapter_info": asked.unwrap_or_else(|| a.kvm.adapter_info()), "ports": ports, "firmware": a.kvm.firmware_json(),
            })
        }
        Ctl::Tools { enable, once } => {
            let a = app.ok_or_else(|| anyhow::anyhow!("the security tools need the running server"))?;
            let r = a.netd.request(&crate::netctl::NetdRequest::ToolsStatus).await?;
            anyhow::ensure!(r.ok, "{}", r.error.unwrap_or_else(|| "the system helper could not report the tools".into()));
            let st = r.data;
            let offered = db.setting("tools.offered")?.is_some();
            let mut out = json!({ "pm": st["pm"], "tools": st["tools"], "kept": crate::jobs::hardening_applied(a), "offered": offered });
            if let Some(names) = enable {
                for n in &names {
                    anyhow::ensure!(
                        crate::netd_tools::TOOLS.contains(&n.as_str()),
                        "unknown tool {n} (one of: {})",
                        crate::netd_tools::TOOLS.join(", ")
                    );
                }
                if once && offered {
                    out["skipped"] = json!("offered before. Manage what is installed in the admin page");
                    return Ok(out);
                }
                let (on, unsupported) = plan_tools(&st, &names);
                let mut kept = crate::jobs::hardening_applied(a);
                for t in &on {
                    let id = crate::netd_tools::hardening_id(t).unwrap_or_default().to_string();
                    if !kept.contains(&id) {
                        kept.push(id);
                    }
                }
                // The installer, one time on a new device. Later only an admin changes them.
                let new = if once { &crate::netd_hardening::NEW_DEVICE[..] } else { &[] };
                let new: Vec<&str> = new.iter().copied().filter(|id| !kept.iter().any(|k| k == id)).collect();
                kept.extend(new.iter().map(|id| id.to_string()));
                db.set_setting("hardening.applied", &serde_json::to_string(&kept)?)?;
                db.set_setting_quiet("tools.offered", "1")?;
                // The "Keep hardening applied" job installs what is missing: make it due now.
                db.set_setting_quiet("job.hardening.last", "0")?;
                audit("tools.enable", &on.iter().map(String::as_str).chain(new.iter().copied()).collect::<Vec<_>>().join(" "));
                out["enabled"] = json!(on);
                out["unsupported"] = json!(unsupported);
                out["kept"] = json!(kept);
            }
            out
        }
        Ctl::Pair { name } => {
            let a = app.ok_or_else(|| anyhow::anyhow!("pairing codes need the running server"))?;
            let u = user(db, &name)?;
            anyhow::ensure!(!u.disabled, "user '{name}' is disabled");
            let code = a.sessions.create_pairing(u.id, std::time::Duration::from_secs(600));
            let host = crate::localname::fqdn(&crate::config::hostname());
            let uri = crate::tunnel::pairing_link(a, &host, &code);
            audit("pairing.create", &name);
            json!({ "username": name, "code": code, "valid_secs": 600, "uri": uri })
        }
        Ctl::LoginCode { name } => {
            let a = app.ok_or_else(|| anyhow::anyhow!("sign-in codes need the running server"))?;
            // No name given: the admin account the installer created, while it can use the page.
            let name = if name.is_empty() {
                let first = db.setting(crate::auth::INIT_USER_KEY)?.map(|n| db.user_by_name(&n)).transpose()?.flatten();
                match first {
                    Some(u) if !u.disabled && crate::perm::web_access(&db.user_perms(u.id)?) => u.username,
                    _ => anyhow::bail!("which account? (tapkvm-server admin user list)"),
                }
            } else {
                name
            };
            let u = user(db, &name)?;
            anyhow::ensure!(!u.disabled, "user '{name}' is disabled");
            anyhow::ensure!(crate::perm::web_access(&db.user_perms(u.id)?), "'{name}' cannot use the admin page (watch-only account)");
            let code = a.sessions.create_login_code(u.id, std::time::Duration::from_secs(600));
            let host = crate::localname::fqdn(&crate::config::hostname());
            audit("login_code.create", &name);
            json!({
                "username": name,
                "code": code,
                "valid_secs": 600,
                "url": format!("https://{host}{}/#login-code={code}", crate::localname::port_part(a.cfg.server.https_port)),
                "note": "single use. It signs in elevated. The fragment after # is never sent to the server's logs",
            })
        }
        Ctl::Page { on } => {
            // Without remote access only the lock goes: the page stays off.
            let open = on && db.setting(crate::tunnel::KEY_ENABLED)?.as_deref() == Some("1");
            db.set_setting(crate::tunnel::KEY_ADMIN_PAGE, if open { "1" } else { "0" })?;
            if !on && let Some(a) = app {
                a.sessions.end_remote_pages();
            }
            // Root's lock is a file: "locked" is only true when the server sees it too.
            if !on && app.is_some_and(|a| !crate::tunnel::page_locked(a)) {
                let _ = db.audit(&actor(), IP, "admin_page.locked", "", "the server does not see the lock");
                anyhow::bail!(
                    "the page is off, but the server does not see the lock: an administrator can turn the page on again. Do the server and this command use the same /etc/tapkvm?"
                );
            }
            audit(if on { "admin_page.unlocked" } else { "admin_page.locked" }, "");
            json!({ "on": open })
        }
        Ctl::Tunnel { off } => {
            use crate::netctl::NetdRequest;
            let a = app.ok_or_else(|| anyhow::anyhow!("remote access needs the running server"))?;
            if off {
                // The same path as the admin page: off only when the helper stopped it.
                let r = a.netd.request(&NetdRequest::Tunnel { action: "off".into(), token: None }).await;
                let r = match r {
                    Ok(r) if r.ok => Ok(()),
                    Ok(r) => Err(r.error.unwrap_or_else(|| "failed".into())),
                    Err(e) => Err(e.to_string()),
                };
                let _ = db.audit(&actor(), IP, "tunnel.off", "", r.as_ref().map(|_| "ok").unwrap_or_else(|e| e));
                r.map_err(|e| anyhow::anyhow!("remote access is still on: {e}"))?;
                db.set_setting(crate::tunnel::KEY_ENABLED, "0")?;
                a.sessions.end_remote_pages();
            }
            let helper = a.netd.request(&NetdRequest::Tunnel { action: "status".into(), token: None }).await;
            json!({
                "enabled": crate::tunnel::enabled(a),
                "host": db.setting(crate::tunnel::KEY_HOST)?.unwrap_or_default(),
                "helper": helper.ok().filter(|r| r.ok).map(|r| r.data),
            })
        }
        Ctl::Radio { wifi, bluetooth } => {
            use crate::netctl::NetdRequest;
            let a = app.ok_or_else(|| anyhow::anyhow!("Wi-Fi and Bluetooth need the running server"))?;
            if wifi.is_some() || bluetooth.is_some() {
                let target = crate::api::radio_target(wifi, bluetooth).ok_or_else(|| anyhow::anyhow!("change one of the two at a time"))?;
                let r = match a.netd.request(&NetdRequest::SetRadio { wifi, bluetooth }).await {
                    Ok(r) if r.ok => Ok(()),
                    Ok(r) => Err(r.error.unwrap_or_else(|| "failed".into())),
                    Err(e) => Err(e.to_string()),
                };
                let _ = db.audit(&actor(), IP, "wifi.radio", &target, r.as_ref().map(|_| "ok").unwrap_or_else(|e| e));
                r.map_err(|e| anyhow::anyhow!("{e}"))?;
            }
            let st = a.netd.request(&NetdRequest::Status).await?;
            anyhow::ensure!(st.ok, "the system helper did not answer: {}", st.error.unwrap_or_default());
            let of = |k: &str| st.data[k].clone();
            json!({ "wifi": of("wifi_choice"), "wifi_present": of("wifi_present"), "bluetooth": of("bluetooth"),
                    "bluetooth_unavailable": of("bluetooth_unavailable"), "hotspot": st.data["mode"] == "hotspot" })
        }
        c @ (Ctl::UpdatesStatus
        | Ctl::UpdatesLog { .. }
        | Ctl::UpdatesSchedule { .. }
        | Ctl::UpdatesRun
        | Ctl::UpdatesRestart { .. }
        | Ctl::UpdatesPostpone { .. }) => {
            let a = app.ok_or_else(|| anyhow::anyhow!("system updates need the running server"))?;
            system_updates(a, c, &audit).await?
        }
        Ctl::AuditVerify => json!(db.audit_verify()?),
        Ctl::AuditList { limit } => json!(db.audit_list(limit, None, "")?),
        Ctl::Logs { level, limit, q } => {
            if let Some(a) = app {
                let _ = db.insert_events(&a.events.take_pending());
            }
            json!(db.query_events(&level, &q, limit, None)?)
        }
        Ctl::AuditNote { action, target, result } => {
            let _ = db.audit(&actor(), IP, &action, &target, &result);
            tracing::warn!("AUDIT {}: {action} {target} ({result})", actor());
            json!({ "ok": true })
        }
        Ctl::Flush => {
            if let Some(a) = app {
                let _ = db.insert_events(&a.events.take_pending());
            }
            // Gap G22: the page's "Save now" is audited; the command line's too.
            audit("db.flush", "");
            let r = db.flush()?;
            if let Some(a) = app {
                a.storage.lock().unwrap().record(Ok(&r));
            }
            json!(r)
        }
        Ctl::SettingsList => {
            let mut m = serde_json::Map::new();
            for s in crate::config_schema::SCHEMA {
                let v = db.setting(s.key)?;
                m.insert(s.key.into(), if s.secret && v.is_some() { json!("(set)") } else { json!(v) });
            }
            Value::Object(m)
        }
        // The old one-key command: a commit of one change.
        Ctl::SettingSet { key, value } => Box::pin(execute(db, app, Ctl::ConfigCommit { changes: vec![(key, Some(value))] })).await?,
        Ctl::ConfigShow => {
            let mut out = vec![];
            for s in crate::config_schema::SCHEMA {
                let v = db.setting(s.key)?;
                out.push(json!({
                    "key": s.key,
                    "value": if s.secret && v.as_deref().is_some_and(|x| !x.is_empty()) { Some("(set)".to_string()) } else { v },
                    "default": s.default, "kind": s.kind, "help": s.help, "security": s.security, "internal": false,
                }));
            }
            for (k, help) in crate::config_schema::INTERNAL {
                let v = db.setting(k)?;
                let secret = k.contains("token") || k.contains("hash");
                out.push(json!({
                    "key": k, "value": if secret && v.is_some() { Some("(set)".to_string()) } else { v },
                    "help": help, "internal": true,
                }));
            }
            json!(out)
        }
        Ctl::ConfigCommit { changes } => {
            use crate::config_schema as cs;
            anyhow::ensure!(!changes.is_empty(), "no changes to commit");
            // Validate everything first: all or nothing.
            let mut norm: Vec<(String, Option<String>)> = vec![];
            for (k, v) in &changes {
                match v {
                    Some(v) => norm.push((k.clone(), Some(cs::validate(k, v).map_err(|e| anyhow::anyhow!(e))?))),
                    None => {
                        cs::find(k).ok_or_else(|| anyhow::anyhow!("unknown setting {k}"))?;
                        norm.push((k.clone(), None));
                    }
                }
            }
            let after = |key: &str| -> Option<String> {
                match norm.iter().rev().find(|(k, _)| k == key) {
                    Some((_, Some(v))) => Some(v.clone()),
                    Some((_, None)) => cs::find(key).map(|s| s.default.to_string()).filter(|d| !d.is_empty()),
                    None => db.setting(key).ok().flatten(),
                }
            };
            // Gap G23: with the server running, turning the firewall on goes
            // through `admin firewall on`, which undoes it unless you confirm
            // you can still connect. Off (or the server stopped) is allowed.
            if app.is_some()
                && norm.iter().any(|(k, _)| k == crate::firewall::KEY_ENABLED)
                && after(crate::firewall::KEY_ENABLED).as_deref() == Some("1")
                && db.setting(crate::firewall::KEY_ENABLED)?.as_deref() != Some("1")
            {
                anyhow::bail!(
                    "turn the firewall on with `tapkvm-server admin firewall on`: it checks you can still connect and undoes the change otherwise"
                );
            }
            // The admin page's ports: from the running server, or the defaults.
            let server_ports = match app {
                Some(a) => vec![a.cfg.server.https_port, a.cfg.server.http_port],
                None => {
                    let d = crate::config::Config::default();
                    vec![d.server.https_port, d.server.http_port]
                }
            };
            cs::validate_together(&after, &server_ports).map_err(|e| anyhow::anyhow!(e))?;
            // Only the running server knows which encoders work.
            if let (Some(a), Some((_, Some(v)))) = (app, norm.iter().rev().find(|(k, _)| k == crate::encoders::KEY_MODE)) {
                a.encoders.check_mode(&a.cfg, v).await.map_err(|e| anyhow::anyhow!(e))?;
            }
            let second = crate::pipeline::second::SecondStream::KEY;
            if let (Some(a), Some((_, Some(v)))) = (app, norm.iter().rev().find(|(k, _)| k == second)) {
                a.encoders.check_second(v).map_err(|e| anyhow::anyhow!(e))?;
            }
            if norm.iter().any(|(k, _)| [crate::os_updates::KEY_FROM, crate::os_updates::KEY_TO].contains(&k.as_str())) {
                cs::check_update_window(&after).map_err(|e| anyhow::anyhow!(e))?;
            }
            let mut keys = vec![];
            for (k, v) in &norm {
                let old = db.setting(k)?;
                let secret = cs::find(k).is_some_and(|s| s.secret);
                match v {
                    Some(v) => db.set_setting(k, v)?,
                    None => db.delete_setting(k)?,
                }
                let shown =
                    |x: Option<&str>| if secret { "(secret)".to_string() } else { x.map_or("(default)".into(), |x| cs::shown(k, x)) };
                audit("settings.change", &format!("{k}: {} → {}", shown(old.as_deref()), shown(v.as_deref())));
                // D115: a shorter app sign-in limit also applies to sign-ins already issued.
                if k == "session.app_token_days" {
                    let days = |x: Option<&str>| x.and_then(|s| s.parse::<i64>().ok());
                    let new = days(after(k).as_deref()).unwrap_or(i64::from(crate::sessions_cfg::APP_TOKEN_DAYS_DEFAULT));
                    if days(old.as_deref()).is_none_or(|o| new < o) {
                        let n = db.cap_app_sign_ins(new * 86_400)?;
                        audit("session.app_sign_ins_shortened", &format!("{n} app sign-ins now end within {new} days"));
                    }
                }
                keys.push(k.clone());
            }
            if let Some(a) = app {
                crate::settings_apply::apply(a, &keys).await?;
            }
            json!({ "committed": keys })
        }
    })
}

/// The longest request the control socket reads (D175).
pub const MAX_REQUEST: u64 = 64 * 1024;

/// One request line from the control socket: `None` when it is longer than
/// [`MAX_REQUEST`], is not text, or cannot be read.
pub async fn read_request<R: tokio::io::AsyncRead + Unpin>(r: R) -> Option<String> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt};
    let mut buf = Vec::new();
    tokio::io::BufReader::new(r.take(MAX_REQUEST)).read_until(b'\n', &mut buf).await.ok()?;
    if !buf.ends_with(b"\n") && buf.len() as u64 >= MAX_REQUEST {
        return None;
    }
    String::from_utf8(buf).ok()
}

pub fn socket_path() -> std::path::PathBuf {
    crate::app::runtime_dir().join("control.sock")
}

/// Server side: accept CLI connections (root or same user only).
#[cfg(unix)]
pub async fn serve(app: Arc<App>) {
    serve_at(app, &socket_path()).await
}

/// [`serve`] on the socket `path`.
#[cfg(unix)]
pub async fn serve_at(app: Arc<App>, path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::AsyncWriteExt;
    let _ = std::fs::remove_file(path);
    let listener = match tokio::net::UnixListener::bind(path) {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(
                "admin control socket unavailable at {}: {e} (Unix socket paths must be < 108 bytes, so set TAPKVM_RUNTIME_DIR to a short directory)",
                path.display()
            );
            return;
        }
    };
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    loop {
        let Ok((sock, _)) = listener.accept().await else { continue };
        let uid = sock.peer_cred().map(|c| c.uid()).unwrap_or(u32::MAX);
        let app = app.clone();
        tokio::spawn(async move {
            let (r, mut w) = sock.into_split();
            // Who it is first, then at most 64 KiB of request (D175).
            let resp = if uid != 0 && uid != me {
                tracing::warn!("rejected admin CLI connection from uid {uid}");
                json!({ "ok": false, "error": "permission denied: run as root (sudo)" })
            } else if let Some(line) = read_request(r).await {
                let by = serde_json::from_str::<Value>(&line).ok().and_then(|v| v["by"].as_str().map(String::from));
                match serde_json::from_str::<Ctl>(&line) {
                    Ok(c) if !peer_allowed(&c, uid, me) => {
                        refuse(&app, uid, &c);
                        json!({ "ok": false, "error": "permission denied: this command needs root (sudo)" })
                    }
                    Ok(c) => match as_person(by.as_deref(), execute(&app.db, Some(&app), c)).await {
                        Ok(v) => json!({ "ok": true, "data": v }),
                        Err(e) => json!({ "ok": false, "error": format!("{e:#}") }),
                    },
                    Err(e) => json!({ "ok": false, "error": format!("bad request: {e}") }),
                }
            } else {
                json!({ "ok": false, "error": "bad request: too long or not text" })
            };
            let mut out = resp.to_string();
            out.push('\n');
            let _ = w.write_all(out.as_bytes()).await;
        });
    }
}

#[cfg(not(unix))]
pub async fn serve(_app: Arc<App>) {}

/// CLI side: send one command to the running server. `Ok(None)` = server not reachable.
#[cfg(unix)]
pub async fn send(c: &Ctl, path: &std::path::Path) -> anyhow::Result<Option<Value>> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut s = match tokio::net::UnixStream::connect(path).await {
        Ok(s) => s,
        Err(_) => return Ok(None),
    };
    let mut req = serde_json::to_value(c)?;
    if let Some(p) = person() {
        req["by"] = p.into();
    }
    let mut line = req.to_string();
    line.push('\n');
    s.write_all(line.as_bytes()).await?;
    let mut out = String::new();
    BufReader::new(s).read_line(&mut out).await?;
    let v: Value = serde_json::from_str(&out)?;
    if v["ok"].as_bool() == Some(true) { Ok(Some(v["data"].clone())) } else { anyhow::bail!("{}", v["error"].as_str().unwrap_or("failed")) }
}

#[cfg(not(unix))]
pub async fn send(_c: &Ctl, _path: &std::path::Path) -> anyhow::Result<Option<Value>> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn offline_commands_and_audit() {
        let db = Db::open_in_memory().unwrap();
        let r = execute(&db, None, Ctl::UserAdd { name: "boss".into(), role: "admin".into(), password: None }).await.unwrap();
        assert_eq!(r["password"].as_str().unwrap().len(), 16);
        db.set_totp(db.user_by_name("boss").unwrap().unwrap().id, Some("X"), true).unwrap();
        assert_eq!(execute(&db, None, Ctl::TotpStatus { name: "boss".into() }).await.unwrap()["totp_enabled"], true);
        execute(&db, None, Ctl::TotpReset { name: "boss".into() }).await.unwrap();
        assert_eq!(execute(&db, None, Ctl::TotpStatus { name: "boss".into() }).await.unwrap()["totp_enabled"], false);
        assert!(execute(&db, None, Ctl::UserDel { name: "boss".into() }).await.is_err(), "last admin");
        assert!(execute(&db, None, Ctl::UserRole { name: "boss".into(), role: "viewer".into() }).await.is_err(), "last admin");
        assert!(execute(&db, None, Ctl::Pair { name: "boss".into() }).await.is_err(), "needs server");
        assert!(execute(&db, None, Ctl::SettingSet { key: "bogus".into(), value: "1".into() }).await.is_err());
        execute(&db, None, Ctl::SettingSet { key: "quality.auto".into(), value: "0".into() }).await.unwrap();
        let v = execute(&db, None, Ctl::AuditVerify).await.unwrap();
        assert_eq!(v["ok"], true);
        assert!(v["rows"].as_u64().unwrap() >= 3);
        let s = execute(&db, None, Ctl::Status).await.unwrap();
        assert_eq!(s["server"], "stopped");
        assert_eq!(s["admins"], 1);
    }
}

#[cfg(test)]
mod setting_tests {
    fn v(k: &str, val: &str) -> Result<String, String> {
        crate::config_schema::validate(k, val)
    }

    #[test]
    fn cli_settings_follow_the_gui_rules() {
        for (k, good, bad) in [
            ("video.edid_profile", "720p60", "1080p60"),
            ("video.edid_profile", "auto", "4k"),
            ("video.card_mode", "1280x720@60", "4k"),
            ("video.card_mode", "auto", "1280x720"),
            ("video.max_mode", "1440p60", "8k"),
            ("video.max_mode", "auto", ""),
            ("video.second_stream", "on", "yes"),
            ("video.second_stream", "off", "On"),
            ("video.second_stream", "auto", ""),
            ("video.encoder_mode", "software", "filesink"),
            ("video.encoder_mode", "varenderD129h264enc", "nvh264enc ! filesink"),
            ("kvm.enabled", "1", "maybe"),
            ("kvm.mouse_mode", "relative", "tablet"),
            ("kvm.rel_step", "8", "0"),
            ("kvm.rel_step", "127", "128"),
            ("kvm.rel_scale", "2.5", "0"),
        ] {
            assert!(v(k, good).is_ok(), "{k}={good}");
            assert!(v(k, bad).is_err(), "{k}={bad}");
        }
        assert!(crate::config_schema::find("kvm.mouse_mode").is_some());
    }

    /// The update window has one shortest length, also from the command line.
    /// A default counts too. Other settings can still change.
    #[tokio::test]
    async fn config_commit_keeps_the_update_window_long_enough() {
        use super::*;
        let db = Db::open_in_memory().unwrap();
        let c = |changes: Vec<(&str, Option<&str>)>| Ctl::ConfigCommit {
            changes: changes.into_iter().map(|(k, v)| (k.to_string(), v.map(String::from))).collect(),
        };
        let short = |r: anyhow::Result<Value>| {
            let e = r.unwrap_err().to_string();
            assert!(e.contains("the time from start to end must be at least 30 minutes"), "{e}");
        };
        short(execute(&db, None, c(vec![("sysupdates.from", Some("04:45"))])).await);
        short(execute(&db, None, c(vec![("sysupdates.from", Some("02:00")), ("sysupdates.to", Some("02:29"))])).await);
        execute(&db, None, c(vec![("sysupdates.from", Some("04:45")), ("sysupdates.to", Some("06:00"))])).await.unwrap();
        short(execute(&db, None, c(vec![("sysupdates.to", None)])).await);
        assert_eq!(db.setting("sysupdates.to").unwrap().as_deref(), Some("06:00"));
        execute(&db, None, c(vec![("sysupdates.from", Some("23:50")), ("sysupdates.to", Some("00:20"))])).await.unwrap();
        // Stored by an older version: another setting can still change.
        db.set_setting("sysupdates.to", "23:55").unwrap();
        execute(&db, None, c(vec![("quality.auto", Some("0"))])).await.unwrap();
        short(execute(&db, None, c(vec![("sysupdates.from", Some("23:51"))])).await);
    }

    /// D64: commit is all-or-nothing, audited, resets with None, and security
    /// keys need root.
    #[tokio::test]
    async fn config_commit() {
        use super::*;
        let db = Db::open_in_memory().unwrap();
        let c = |changes: Vec<(&str, Option<&str>)>| Ctl::ConfigCommit {
            changes: changes.into_iter().map(|(k, v)| (k.to_string(), v.map(String::from))).collect(),
        };
        // One bad value: nothing is written.
        assert!(execute(&db, None, c(vec![("quality.auto", Some("0")), ("session.max_hours", Some("99"))])).await.is_err());
        assert_eq!(db.setting("quality.auto").unwrap(), None);
        // Cross-key rule.
        assert!(execute(&db, None, c(vec![("session.max_hours", Some("1")), ("session.idle_minutes", Some("90"))])).await.is_err());
        // Good batch, normalised values, audited.
        execute(&db, None, c(vec![("quality.auto", Some("off")), ("clock.ntp_servers", Some(" a.lan , b.lan "))])).await.unwrap();
        assert_eq!(db.setting("quality.auto").unwrap().as_deref(), Some("0"));
        assert_eq!(db.setting("clock.ntp_servers").unwrap().as_deref(), Some("a.lan,b.lan"));
        assert!(db.audit_list(10, None, "").unwrap().iter().any(|e| e.action == "settings.change" && e.target.starts_with("quality.auto")));
        // Reset to default.
        execute(&db, None, c(vec![("quality.auto", None)])).await.unwrap();
        assert_eq!(db.setting("quality.auto").unwrap(), None);
        // Read-only and unknown keys are refused.
        assert!(execute(&db, None, c(vec![("clock.last_good", Some("1"))])).await.is_err());
        // Security keys are root-only; others aren't.
        assert!(root_only(&c(vec![("quality.auto", Some("1")), ("tls.cipher_order", Some("aes"))])));
        assert!(root_only(&c(vec![("quality.auto", Some("1"))])), "each change is root's (D188)");
        // Secrets are never shown.
        execute(&db, None, c(vec![("alerts.smtp_password", Some("hunter2-hunter2"))])).await.unwrap();
        let shown = execute(&db, None, Ctl::ConfigShow).await.unwrap().to_string();
        assert!(!shown.contains("hunter2"));
        assert!(!db.audit_list(50, None, "").unwrap().iter().any(|e| e.target.contains("hunter2")));
    }
}

#[cfg(test)]
mod peer_tests {
    use super::*;

    /// The trail says who used sudo, and a refused command is in it.
    #[tokio::test]
    async fn the_trail_names_the_person_and_the_refusal() {
        assert_eq!(actor(), ACTOR);
        let app = crate::tests::test_app().0;
        let user = || Ctl::UserAdd { name: "x1".into(), role: "viewer".into(), password: None };
        as_person(Some("jk"), execute(&app.db, Some(&app), user())).await.unwrap();
        let by = |a: &str| app.db.audit_list(0, None, a).unwrap().into_iter().map(|r| (r.actor, r.target)).collect::<Vec<_>>();
        assert_eq!(by("user.create")[0].0, "cli(root, jk)");
        // A name is data from outside: only a plain account name counts.
        for bad in ["", "root) ok", "a\nb", "-x", &"a".repeat(40)] {
            assert_eq!(as_person(Some(bad), async { actor() }).await, ACTOR, "{bad:?}");
        }
        refuse(&app, 999, &user());
        refuse(&app, 999, &user());
        let r = by("cli.refused");
        assert_eq!(r.len(), 1, "one entry, not one for each try: {r:?}");
        assert!(r[0].0.contains("999") && r[0].1 == "user_add", "{r:?}");
    }

    #[tokio::test]
    async fn group_changes_from_the_command_line_keep_a_user_manager() {
        let db = Db::open_in_memory().unwrap();
        execute(&db, None, Ctl::UserAdd { name: "boss".into(), role: "admin".into(), password: None }).await.unwrap();
        let groups = execute(&db, None, Ctl::GroupList).await.unwrap();
        assert!(groups.as_array().unwrap().len() >= 8, "the built-in groups: {groups}");
        let viewer = groups.as_array().unwrap().iter().find(|g| g["perms"].as_str().is_some_and(|p| !p.contains("users.manage"))).unwrap()
            ["name"]
            .as_str()
            .unwrap()
            .to_string();
        let last = execute(&db, None, Ctl::UserGroups { name: "boss".into(), groups: vec![viewer.clone()] }).await;
        assert!(last.is_err(), "the last user manager keeps that permission");
        assert!(execute(&db, None, Ctl::UserGroups { name: "boss".into(), groups: vec!["nope".into()] }).await.is_err());
        execute(&db, None, Ctl::UserAdd { name: "op".into(), role: "viewer".into(), password: None }).await.unwrap();
        let r = execute(&db, None, Ctl::UserGroups { name: "op".into(), groups: vec![viewer.to_lowercase()] }).await.unwrap();
        assert_eq!(r["groups"], json!([viewer]), "names match case-insensitively");
        assert!(db.audit_list(10, None, "").unwrap().iter().any(|a| a.action == "user.access"));
        assert!(root_only(&Ctl::UserGroups { name: "x".into(), groups: vec![] }), "access changes need root");
        assert!(root_only(&Ctl::UserAdd { name: "x".into(), role: "admin".into(), password: None }));
        assert!(!root_only(&Ctl::GroupList));
        // D188: the server's own account only reads; every change is root's.
        let changes = [
            Ctl::SessionsRevoke { name: "x".into() },
            Ctl::DeviceRevoke { id: 1 },
            Ctl::KvmMedia { insert: Some("a.iso".into()), eject: false, cdrom: true, read_only: true },
            Ctl::KvmMedia { insert: None, eject: true, cdrom: false, read_only: false },
            Ctl::KvmMacroSet { name: "x".into(), script: String::new() },
            Ctl::KvmMacroRm { name: "x".into() },
            Ctl::KvmFirmware { action: crate::kvm::firmware::Job::Check },
            Ctl::KvmFirmware { action: crate::kvm::firmware::Job::Update },
            Ctl::KvmFirmware { action: crate::kvm::firmware::Job::Newest },
            Ctl::Power { action: Some("press".into()) },
            Ctl::Power { action: Some("confirm_pins".into()) },
            Ctl::SettingSet { key: "quality.auto".into(), value: "0".into() },
            Ctl::Page { on: true },
            Ctl::Page { on: false },
            Ctl::Tunnel { off: true },
            Ctl::Radio { wifi: Some(crate::netd_compliance::WifiChoice::Off), bluetooth: None },
            Ctl::Radio { wifi: None, bluetooth: Some(false) },
        ];
        for c in changes {
            assert!(root_only(&c), "{c:?}");
        }
        let reads = [
            Ctl::Status,
            Ctl::Power { action: None },
            Ctl::KvmMacros { name: None },
            Ctl::KvmMedia { insert: None, eject: false, cdrom: false, read_only: false },
            Ctl::Tunnel { off: false },
            Ctl::Radio { wifi: None, bluetooth: None },
            Ctl::AuditVerify,
        ];
        for c in reads {
            assert!(!root_only(&c), "{c:?}");
        }
    }

    #[test]
    fn root_only_commands_need_uid_0_in_release_builds() {
        let code = Ctl::LoginCode { name: "admin".into() };
        let status = Ctl::Status;
        assert!(peer_allowed(&code, 0, 999), "root always");
        assert!(peer_allowed(&status, 999, 999), "the server's own account: ordinary commands");
        assert!(!peer_allowed(&status, 1000, 999), "anyone else: nothing");
        // Root-only: the server's account only in debug (developer) builds.
        assert_eq!(peer_allowed(&code, 999, 999), cfg!(debug_assertions));
        assert!(!peer_allowed(&code, 1000, 999));
    }
}
