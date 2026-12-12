//! `tapkvm-server admin …` — management CLI for the device's shell (DECISIONS.md D34).
//!
//! Talks to the running server over the root-only control socket; if the
//! server is stopped it edits the database file directly (and flushes it with
//! verification). Human-readable output by default, `--json` for scripts.
//!
//! ```text
//! sudo tapkvm-server admin status
//! sudo tapkvm-server admin user list
//! sudo tapkvm-server admin user add alice --role admin
//! sudo tapkvm-server admin user passwd alice          # prints a new random password
//! sudo tapkvm-server admin totp reset alice           # lost authenticator
//! sudo tapkvm-server admin pair living-room-tv        # 6-digit code + terminal QR
//! sudo tapkvm-server admin audit verify
//! sudo tapkvm-server admin logs --level warn --limit 50
//! ```

use crate::config::Config;
use crate::control::{self, Ctl};
use clap::{Args, Subcommand};
use serde_json::Value;

#[derive(Args)]
pub struct AdminArgs {
    /// Print raw JSON (for scripts).
    #[arg(long, global = true)]
    json: bool,
    /// Control socket of the running server.
    #[arg(long, global = true, env = "TAPKVM_CONTROL_SOCKET")]
    socket: Option<std::path::PathBuf>,
    /// Never contact the running server; edit the database file directly
    /// (only safe while the server is stopped).
    #[arg(long, global = true)]
    offline: bool,
    #[command(subcommand)]
    cmd: AdminCmd,
}

#[derive(Subcommand)]
enum UpdateCmd {
    /// The installed and previous release, the last update and its log.
    Status,
    /// Check, unpack and apply a package. TapKVM restarts; if it doesn't come
    /// back within two minutes, the previous release is put back.
    Apply {
        file: std::path::PathBuf,
        /// Allow a package older than the running version.
        #[arg(long)]
        allow_downgrade: bool,
    },
    /// Go back to the previous release, with the database as it was when we
    /// left it (changes made since are lost).
    Rollback {
        /// Don't ask.
        #[arg(long)]
        yes: bool,
    },
    /// The keys packages must be signed with (/etc/tapkvm/update-keys).
    Keys,
}

#[derive(Subcommand)]
enum AdminCmd {
    /// Server, stream, storage and audit-chain status.
    Status,
    /// Web/app accounts.
    User {
        #[command(subcommand)]
        cmd: UserCmd,
    },
    /// Two-factor authentication.
    Totp {
        #[command(subcommand)]
        cmd: TotpCmd,
    },
    /// App devices (one per signed-in app install).
    Device {
        #[command(subcommand)]
        cmd: DeviceCmd,
    },
    /// Remote keyboard/mouse: which device plays keyboard and mouse for the
    /// HDMI source and whether it is ready (`status`), or ask an external
    /// adapter whether it is there (`test`). Needs the running server.
    /// Change it with `admin config set kvm.adapter=… kvm.serial_port=…`.
    Kvm {
        #[command(subcommand)]
        cmd: KvmCmd,
    },
    /// Power of the HDMI source (D75): is it on, wake it over the network,
    /// press its power or reset button. Needs the running server and the
    /// wiring set up (`admin config set power.…`, or Settings → Power).
    Power {
        #[command(subcommand)]
        cmd: PowerCmd,
    },
    /// Firewall (D84): only what TapKVM serves, SSH and your own rules are
    /// reachable. A change is undone after a minute unless you confirm you
    /// can still connect.
    Firewall {
        #[command(subcommand)]
        cmd: FirewallCmd,
    },
    /// Create a 6-digit pairing code (10 min) for a user's app. Needs the running server.
    Pair { username: String },
    /// One-time sign-in link for the admin page (10 min, single use, signs in
    /// elevated). Root over SSH only: for a lost password/authenticator, or to
    /// let a helper test without your password. Needs the running server.
    /// Development builds only (cargo feature `login-code`, off in production).
    LoginCode {
        /// Default: the admin account the installer created.
        username: Option<String>,
    },
    /// Hash-chained audit trail.
    Audit {
        #[command(subcommand)]
        cmd: AuditCmd,
    },
    /// Operational log (newest first).
    Logs {
        #[arg(long, default_value = "info")]
        level: String,
        #[arg(long, default_value_t = 100)]
        limit: u32,
        /// Only lines containing this text.
        #[arg(long, default_value = "")]
        grep: String,
    },
    /// Write the RAM database to the SD card now (verified).
    Flush,
    /// Runtime settings stored in the database (older form; see `config`).
    Settings {
        #[command(subcommand)]
        cmd: Option<SettingsCmd>,
    },
    /// fail2ban, needrestart, apt-listbugs and libpam-tmpdir (D119, D121):
    /// what this system supports and has, or schedule them for installing.
    /// Needs the running server; `enable` is root only.
    Tools {
        #[command(subcommand)]
        cmd: ToolsCmd,
    },
    /// The web terminal policy (D113): whether the admin page may open a
    /// shell on this device, and as which accounts. Root only; kept in the
    /// config file, which only root can change.
    Terminal {
        #[command(subcommand)]
        cmd: TerminalCmd,
    },
    /// Update TapKVM from a signed package (.tapkvmpkg), see how the last update
    /// went, or go back to the previous release (D89). Root only.
    Update {
        #[command(subcommand)]
        cmd: UpdateCmd,
    },
    /// Every runtime setting, OpenWrt-uci style: show, get, set (staged),
    /// changes, revert, commit, export, import (DECISIONS.md D64).
    Config {
        #[command(subcommand)]
        cmd: Option<ConfigCmd>,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// `key=value` for every setting (or those starting with PREFIX).
    /// Staged changes are marked. -v adds type, default and description.
    Show {
        prefix: Option<String>,
        #[arg(short, long)]
        verbose: bool,
    },
    /// Print one value (the default if unset). Exit 1 if unknown.
    Get { key: String },
    /// Stage `key=value` (several allowed); checked now, applied by `commit`.
    /// `--now` commits at once.
    Set {
        #[arg(required = true)]
        assignments: Vec<String>,
        #[arg(long)]
        now: bool,
    },
    /// Stage resetting KEY to its default.
    Delete { key: String },
    /// List staged changes.
    Changes,
    /// Drop staged changes (all, or one key).
    Revert { key: Option<String> },
    /// Apply all staged changes at once (all or nothing), audited.
    Commit,
    /// `key=value` lines of settings that differ from the default (--all: every
    /// setting), for backup or another device. Secrets are left out.
    Export {
        prefix: Option<String>,
        #[arg(long)]
        all: bool,
    },
    /// Stage the `key=value` lines of a file (`-` = standard input).
    Import { file: String },
}

/// Staged changes live next to the control socket (root-only runtime dir, RAM).
fn staged_path(sock: &std::path::Path) -> std::path::PathBuf {
    sock.parent().unwrap_or(std::path::Path::new("/tmp")).join("config-staged.json")
}

fn load_staged(p: &std::path::Path) -> Vec<(String, Option<String>)> {
    std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_staged(p: &std::path::Path, v: &[(String, Option<String>)]) -> anyhow::Result<()> {
    if v.is_empty() {
        let _ = std::fs::remove_file(p);
        return Ok(());
    }
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    o.mode(0o600);
    o.open(p)
        .map_err(|e| anyhow::anyhow!("can't write {}: {e} (run with sudo)", p.display()))?
        .write_all(serde_json::to_string(v)?.as_bytes())?;
    Ok(())
}

/// Stage one change (replacing an earlier staged change of the same key).
fn stage(v: &mut Vec<(String, Option<String>)>, key: &str, value: Option<String>) {
    v.retain(|(k, _)| k != key);
    v.push((key.to_string(), value));
}

/// `key=value` or `key value` → (key, value); validated against the schema.
fn parse_assignment(a: &str) -> anyhow::Result<(String, String)> {
    let (k, v) = a.split_once('=').ok_or_else(|| anyhow::anyhow!("use key=value: {a}"))?;
    let k = k.trim();
    let v = crate::config_schema::validate(k, v.trim().trim_matches('\'').trim_matches('"')).map_err(|e| anyhow::anyhow!(e))?;
    Ok((k.to_string(), v))
}

async fn config_cli(cfg: &Config, sock: std::path::PathBuf, offline: bool, json: bool, cmd: Option<ConfigCmd>) -> anyhow::Result<()> {
    let sp = staged_path(&sock);
    let mut staged = load_staged(&sp);
    let show = || exec(cfg, &sock, offline, json, Ctl::ConfigShow);
    match cmd.unwrap_or(ConfigCmd::Show { prefix: None, verbose: false }) {
        ConfigCmd::Show { prefix, verbose } => {
            let (d, _) = show().await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&d)?);
                return Ok(());
            }
            for e in d.as_array().into_iter().flatten() {
                let key = e["key"].as_str().unwrap_or("");
                if prefix.as_deref().is_some_and(|p| !key.starts_with(p)) {
                    continue;
                }
                let internal = e["internal"].as_bool() == Some(true);
                let val = e["value"].as_str().map(String::from).unwrap_or_else(|| e["default"].as_str().unwrap_or("").to_string());
                let set = !e["value"].is_null();
                let mark = staged.iter().find(|(k, _)| k == key).map(|(_, v)| match v {
                    Some(v) => format!("   # staged: {v}"),
                    None => "   # staged: reset to default".into(),
                });
                println!(
                    "{key}='{val}'{}{}",
                    if internal {
                        "   # read-only"
                    } else if !set {
                        "   # default"
                    } else {
                        ""
                    },
                    mark.unwrap_or_default()
                );
                if verbose {
                    let kind = &e["kind"];
                    let t = match kind["type"].as_str() {
                        Some("int") => format!("integer {}–{}", kind["min"], kind["max"]),
                        Some("float") => format!("number {}–{}", kind["min"], kind["max"]),
                        Some("enum") => format!(
                            "one of {}",
                            kind["values"]
                                .as_array()
                                .map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("|"))
                                .unwrap_or_default()
                        ),
                        Some("bool") => "1/0".into(),
                        Some(_) => "text".into(),
                        None => "kept by TapKVM".into(),
                    };
                    println!(
                        "    {} — {t}{}{}",
                        s(&e["help"]),
                        e["default"].as_str().filter(|x| !x.is_empty()).map(|x| format!(", default {x}")).unwrap_or_default(),
                        if e["security"].as_bool() == Some(true) { ", security: root only" } else { "" }
                    );
                }
            }
        }
        ConfigCmd::Get { key } => {
            let (d, _) = show().await?;
            let e = d
                .as_array()
                .into_iter()
                .flatten()
                .find(|e| e["key"] == key.as_str())
                .ok_or_else(|| anyhow::anyhow!("unknown setting {key}"))?;
            println!("{}", e["value"].as_str().or(e["default"].as_str()).unwrap_or(""));
        }
        ConfigCmd::Set { assignments, now } => {
            for a in &assignments {
                let (k, v) = parse_assignment(a)?;
                stage(&mut staged, &k, Some(v));
            }
            if now {
                return commit(cfg, &sock, offline, json, &sp, staged).await;
            }
            save_staged(&sp, &staged)?;
            println!("staged {} change(s); `tapkvm-server admin config commit` applies them", assignments.len());
        }
        ConfigCmd::Delete { key } => {
            crate::config_schema::find(&key).ok_or_else(|| anyhow::anyhow!("unknown or read-only setting {key}"))?;
            stage(&mut staged, &key, None);
            save_staged(&sp, &staged)?;
            println!("staged: {key} back to its default");
        }
        ConfigCmd::Changes => {
            if staged.is_empty() {
                println!("no staged changes");
            }
            for (k, v) in &staged {
                match v {
                    Some(v) => println!("{k}='{v}'"),
                    None => println!("-{k}   # back to default"),
                }
            }
        }
        ConfigCmd::Revert { key } => {
            let before = staged.len();
            match &key {
                Some(k) => staged.retain(|(x, _)| x != k),
                None => staged.clear(),
            }
            save_staged(&sp, &staged)?;
            println!("dropped {} staged change(s)", before - staged.len());
        }
        ConfigCmd::Commit => return commit(cfg, &sock, offline, json, &sp, staged).await,
        ConfigCmd::Export { prefix, all } => {
            let (d, _) = show().await?;
            println!("# tapkvm-server admin config import <this file>");
            for e in d.as_array().into_iter().flatten() {
                let key = e["key"].as_str().unwrap_or("");
                let secret = e["value"] == "(set)";
                if e["internal"].as_bool() == Some(true) || secret || prefix.as_deref().is_some_and(|p| !key.starts_with(p)) {
                    continue;
                }
                match e["value"].as_str() {
                    Some(v) => println!("{key}={v}"),
                    None if all => println!("{key}={}", e["default"].as_str().unwrap_or("")),
                    None => {}
                }
            }
        }
        ConfigCmd::Import { file } => {
            let text = if file == "-" { std::io::read_to_string(std::io::stdin())? } else { std::fs::read_to_string(&file)? };
            let mut n = 0;
            for (i, l) in text.lines().enumerate() {
                let l = l.trim();
                if l.is_empty() || l.starts_with('#') {
                    continue;
                }
                let (k, v) = parse_assignment(l).map_err(|e| anyhow::anyhow!("line {}: {e}", i + 1))?;
                stage(&mut staged, &k, Some(v));
                n += 1;
            }
            save_staged(&sp, &staged)?;
            println!("staged {n} change(s) from {file}; review with `config changes`, apply with `config commit`");
        }
    }
    Ok(())
}

async fn commit(
    cfg: &Config,
    sock: &std::path::Path,
    offline: bool,
    json: bool,
    sp: &std::path::Path,
    staged: Vec<(String, Option<String>)>,
) -> anyhow::Result<()> {
    anyhow::ensure!(!staged.is_empty(), "no staged changes (use `config set key=value` first)");
    let (d, live) = exec(cfg, sock, offline, json, Ctl::ConfigCommit { changes: staged }).await?;
    save_staged(sp, &[])?;
    if json {
        println!("{}", serde_json::to_string_pretty(&d)?);
    } else {
        let n = d["committed"].as_array().map(|a| a.len()).unwrap_or(0);
        println!("committed {n} change(s){}", if live { ", applied" } else { " (applied when the server starts)" });
    }
    Ok(())
}

#[derive(Subcommand)]
enum UserCmd {
    List,
    Add {
        username: String,
        #[arg(long, default_value = "viewer", value_parser = ["viewer", "admin"])]
        role: String,
        /// Omit to generate a random one (printed once).
        #[arg(long)]
        password: Option<String>,
    },
    Del {
        username: String,
    },
    /// Set or generate a new password; also re-enables the account and signs it out everywhere.
    Passwd {
        username: String,
        #[arg(long)]
        password: Option<String>,
    },
    Role {
        username: String,
        #[arg(value_parser = ["viewer", "admin"])]
        role: String,
    },
    /// Set the user's permission groups (comma-separated names or ids, see `admin group list`);
    /// extra permissions given one by one on the page are kept.
    Groups {
        username: String,
        groups: String,
    },
    Disable {
        username: String,
    },
    Enable {
        username: String,
    },
    /// Sign the user out of every browser and app.
    Logout {
        username: String,
    },
}

#[derive(Subcommand)]
enum TotpCmd {
    Status {
        username: String,
    },
    /// Turn TOTP off for a user who lost their authenticator (they can set it up again in the GUI).
    Reset {
        username: String,
    },
}

#[derive(Subcommand)]
enum FirewallCmd {
    /// Is it on, and which ports are open.
    Status,
    /// Turn it on.
    On {
        /// Keep the change without asking (for scripts; you vouch that you can still connect).
        #[arg(long)]
        yes: bool,
    },
    /// Turn it off: every listening port is reachable again.
    Off {
        #[arg(long)]
        yes: bool,
    },
    /// Open a port of your own: `8080`, `8080/tcp`, `53/udp`.
    Allow {
        port: String,
        /// Only from this address or network (`192.168.1.0/24`).
        #[arg(long, default_value = "")]
        from: String,
        /// What it is for.
        #[arg(long, default_value = "")]
        note: String,
        #[arg(long)]
        yes: bool,
    },
    /// Close a port you opened with `allow`.
    Deny {
        port: String,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum PowerCmd {
    /// Is the source on (by its power LED), and which actions are set up.
    Status,
    /// Send a Wake-on-LAN packet.
    Wake,
    /// Short press of the power button (on, or a clean shutdown).
    Press,
    /// Hold the power button until the source is off. Unsaved work on it is lost.
    ForceOff,
    /// Press the reset button.
    Reset,
}

#[derive(Subcommand)]
enum KvmCmd {
    /// Device in use, port, readiness, and the serial ports present.
    Status,
    /// Ask the adapter who it is and whether the source has recognised it.
    Test,
    /// Saved macros: names, or one macro's lines with a name.
    Macros { name: Option<String> },
    /// Add or replace a macro from a text file (`-` = standard input). Lines:
    /// a key or combination (`Ctrl+Alt+Delete`), `type <text>`, `wait <ms>`.
    MacroSet { name: String, file: String },
    /// Delete a macro.
    MacroRm { name: String },
    /// Virtual media (D74): what is in the drive and the images in the library.
    Media,
    /// Insert an image from the library: `.iso` as a CD-ROM, anything else as
    /// a read-only disk, unless told otherwise.
    MediaInsert {
        name: String,
        /// Insert as a disk even if it is an `.iso` (needed above 2.3 GB).
        #[arg(long)]
        disk: bool,
        /// Let the source write to the image (disks only).
        #[arg(long)]
        writable: bool,
    },
    /// Take the image out of the drive.
    MediaEject,
}

#[derive(Subcommand)]
enum DeviceCmd {
    List,
    Revoke { id: i64 },
}

#[derive(Subcommand)]
enum AuditCmd {
    /// Recompute the hash chain.
    Verify,
    List {
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
}

#[derive(Subcommand)]
enum SettingsCmd {
    List,
    /// e.g. `settings set quality.auto 0`
    Set {
        key: String,
        value: String,
    },
}

#[derive(Subcommand)]
pub enum ToolsCmd {
    /// What this system supports, what is installed, what the daily job keeps.
    Status,
    /// Install and set up the tools this system supports (all four, or the
    /// ones named). The daily "Keep hardening applied" job does the installing
    /// within a few minutes and keeps them from then on; unsupported ones are
    /// reported and skipped.
    Enable {
        /// fail2ban, needrestart, apt-listbugs, libpam-tmpdir (default: all).
        names: Vec<String>,
        /// Do nothing if this device was offered them before (the installer
        /// uses this, so an update never reinstalls what an admin removed).
        #[arg(long)]
        once: bool,
    },
}

#[derive(Subcommand)]
pub enum TerminalCmd {
    /// Show the policy.
    Status,
    /// Allow the web terminal. Without --user: any normal login account
    /// (never root). Repeat --user to allow only those accounts; `--user root`
    /// is needed for a terminal as root.
    Allow {
        #[arg(long = "user")]
        users: Vec<String>,
    },
    /// Forbid the web terminal (open terminals end when their shell exits).
    Deny,
}

/// `admin terminal …` (D113). Edits `[terminal]` in the config file here, as
/// root (the server can't write that file), keeping everything else in it as
/// it was; the running server records the change in the audit trail.
async fn terminal_cli(cfg: &Config, sock: &std::path::Path, offline: bool, json: bool, cmd: TerminalCmd) -> anyhow::Result<()> {
    let path = crate::config::config_path_or_default();
    let show = |p: &crate::config::TerminalCfg| {
        if json {
            println!("{}", serde_json::json!({ "allowed": p.allowed, "users": p.users }));
        } else if !p.allowed {
            println!("web terminal: not allowed");
        } else if p.users.is_empty() {
            println!("web terminal: allowed, as any normal login account (not root)");
        } else {
            println!("web terminal: allowed, as {}", p.users.join(", "));
        }
    };
    let (allowed, users) = match cmd {
        TerminalCmd::Status => {
            show(&crate::config::terminal_policy_from(&path, crate::config::euid()));
            return Ok(());
        }
        TerminalCmd::Allow { users } => (true, users),
        TerminalCmd::Deny => (false, vec![]),
    };
    anyhow::ensure!(crate::config::is_root(), "the terminal policy is root's decision: run with sudo");
    for u in &users {
        anyhow::ensure!(crate::netd_term::valid_name(u), "not a valid Linux user name: {u}");
    }
    let text = std::fs::read_to_string(&path)?;
    let new = crate::config::with_terminal_policy(&text, allowed, &users)?;
    crate::config::write_root_file(&path, &new)?;
    let p = crate::config::terminal_policy_from(&path, 0);
    show(&p);
    let what = if !p.allowed {
        "not allowed".to_string()
    } else if p.users.is_empty() {
        "allowed (normal accounts)".into()
    } else {
        format!("allowed as {}", p.users.join(", "))
    };
    let note = Ctl::AuditNote { action: "terminal.policy".into(), target: what, result: "ok".into() };
    if exec(cfg, sock, offline, true, note).await.is_err() {
        eprintln!("(the server isn't running: the change is in {}, but not in the audit trail)", path.display());
    }
    Ok(())
}

fn to_ctl(c: AdminCmd) -> Ctl {
    match c {
        AdminCmd::Status => Ctl::Status,
        AdminCmd::User { cmd } => match cmd {
            UserCmd::List => Ctl::UserList,
            UserCmd::Add { username, role, password } => Ctl::UserAdd { name: username, role, password },
            UserCmd::Del { username } => Ctl::UserDel { name: username },
            UserCmd::Passwd { username, password } => Ctl::UserPasswd { name: username, password },
            UserCmd::Role { username, role } => Ctl::UserRole { name: username, role },
            UserCmd::Groups { username, groups } => Ctl::UserGroups {
                name: username,
                groups: groups.split(',').map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).collect(),
            },
            UserCmd::Disable { username } => Ctl::UserEnable { name: username, enabled: false },
            UserCmd::Enable { username } => Ctl::UserEnable { name: username, enabled: true },
            UserCmd::Logout { username } => Ctl::SessionsRevoke { name: username },
        },
        AdminCmd::Totp { cmd } => match cmd {
            TotpCmd::Status { username } => Ctl::TotpStatus { name: username },
            TotpCmd::Reset { username } => Ctl::TotpReset { name: username },
        },
        AdminCmd::Device { cmd } => match cmd {
            DeviceCmd::List => Ctl::DeviceList,
            DeviceCmd::Revoke { id } => Ctl::DeviceRevoke { id },
        },
        AdminCmd::Firewall { cmd } => {
            let f = |action: &str, port: Option<String>, from: String, note: String| Ctl::Firewall {
                action: Some(action.into()),
                port,
                from,
                note,
            };
            match cmd {
                FirewallCmd::Status => Ctl::Firewall { action: None, port: None, from: String::new(), note: String::new() },
                FirewallCmd::On { .. } => f("on", None, String::new(), String::new()),
                FirewallCmd::Off { .. } => f("off", None, String::new(), String::new()),
                FirewallCmd::Allow { port, from, note, .. } => f("allow", Some(port), from, note),
                FirewallCmd::Deny { port, .. } => f("deny", Some(port), String::new(), String::new()),
            }
        }
        AdminCmd::Power { cmd } => Ctl::Power {
            action: match cmd {
                PowerCmd::Status => None,
                PowerCmd::Wake => Some("wake".into()),
                PowerCmd::Press => Some("press".into()),
                PowerCmd::ForceOff => Some("force_off".into()),
                PowerCmd::Reset => Some("reset".into()),
            },
        },
        AdminCmd::Kvm { cmd } => match cmd {
            KvmCmd::Status => Ctl::Kvm { test: false },
            KvmCmd::Test => Ctl::Kvm { test: true },
            KvmCmd::Macros { name } => Ctl::KvmMacros { name },
            KvmCmd::MacroSet { name, file } => {
                // Read here, on the caller's side: the server may not see the file.
                let read = if file == "-" { std::io::read_to_string(std::io::stdin()) } else { std::fs::read_to_string(&file) };
                let script = read.unwrap_or_else(|e| {
                    eprintln!("error: {file}: {e}");
                    std::process::exit(2)
                });
                Ctl::KvmMacroSet { name, script }
            }
            KvmCmd::MacroRm { name } => Ctl::KvmMacroRm { name },
            KvmCmd::Media => Ctl::KvmMedia { insert: None, eject: false, cdrom: false, read_only: true },
            KvmCmd::MediaInsert { name, disk, writable } => {
                let cdrom = !disk && crate::kvm::media::is_iso(&name);
                Ctl::KvmMedia { insert: Some(name), eject: false, cdrom, read_only: cdrom || !writable }
            }
            KvmCmd::MediaEject => Ctl::KvmMedia { insert: None, eject: true, cdrom: false, read_only: true },
        },
        AdminCmd::Pair { username } => Ctl::Pair { name: username },
        AdminCmd::LoginCode { username } => Ctl::LoginCode { name: username.unwrap_or_default() },
        AdminCmd::Audit { cmd } => match cmd {
            AuditCmd::Verify => Ctl::AuditVerify,
            AuditCmd::List { limit } => Ctl::AuditList { limit },
        },
        AdminCmd::Logs { level, limit, grep } => Ctl::Logs { level, limit, q: grep },
        AdminCmd::Flush => Ctl::Flush,
        AdminCmd::Tools { cmd: ToolsCmd::Status } => Ctl::Tools { enable: None, once: false },
        AdminCmd::Tools { cmd: ToolsCmd::Enable { names, once } } => Ctl::Tools { enable: Some(names), once },
        AdminCmd::Config { .. } => unreachable!("handled in run()"),
        AdminCmd::Update { .. } => unreachable!("handled in run()"),
        AdminCmd::Terminal { .. } => unreachable!("handled in run()"),
        AdminCmd::Settings { cmd } => match cmd {
            None | Some(SettingsCmd::List) => Ctl::SettingsList,
            Some(SettingsCmd::Set { key, value }) => Ctl::SettingSet { key, value },
        },
    }
}

pub async fn run(cfg: Config, args: AdminArgs) -> anyhow::Result<()> {
    let sock = args.socket.clone().unwrap_or_else(control::socket_path);
    if let AdminCmd::Config { cmd } = args.cmd {
        return config_cli(&cfg, sock, args.offline, args.json, cmd).await;
    }
    if let AdminCmd::Terminal { cmd } = args.cmd {
        return terminal_cli(&cfg, &sock, args.offline, args.json, cmd).await;
    }
    if let AdminCmd::Update { cmd } = args.cmd {
        return update_cli(&cfg, &sock, args.offline, args.json, cmd).await;
    }
    // A firewall change is kept only once confirmed (D84).
    let fw_yes = match &args.cmd {
        AdminCmd::Firewall { cmd } => match cmd {
            FirewallCmd::Status => None,
            FirewallCmd::On { yes } | FirewallCmd::Off { yes } | FirewallCmd::Allow { yes, .. } | FirewallCmd::Deny { yes, .. } => {
                Some(*yes)
            }
        },
        _ => None,
    };
    let ctl = to_ctl(args.cmd);
    let (mut data, live) = exec(&cfg, &sock, args.offline, args.json, ctl.clone()).await?;
    if let Some(yes) = fw_yes {
        if !yes {
            eprintln!(
                "Applied. If you can read this over the network, you can still connect.\nPress Enter within {} seconds to keep the change (Ctrl+C, or waiting, undoes it).",
                crate::firewall::CONFIRM_SECS
            );
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
        }
        let confirm = Ctl::Firewall { action: Some("confirm".into()), port: None, from: String::new(), note: String::new() };
        data = exec(&cfg, &sock, args.offline, args.json, confirm).await?.0;
    }
    if args.json {
        println!("{}", serde_json::to_string_pretty(&data)?);
        return Ok(());
    }
    print_human(&ctl, &data, live);
    Ok(())
}

/// `admin update …` (D89). Runs here, as root, with the same code the helper
/// uses for the admin page; the server is only asked to save its database
/// first and to record the action in the audit trail.
async fn update_cli(cfg: &Config, sock: &std::path::Path, offline: bool, json: bool, cmd: UpdateCmd) -> anyhow::Result<()> {
    #[cfg(unix)]
    anyhow::ensure!(unsafe { libc::geteuid() } == 0, "updates change the system: run with sudo");
    let note = |action: &str, target: String, result: String| Ctl::AuditNote { action: action.into(), target, result };
    let show = |v: &Value| -> anyhow::Result<()> {
        if json {
            println!("{}", serde_json::to_string_pretty(v)?);
        } else {
            let st = &v["state"];
            println!("running:  TapKVM {}", s(&v["running_version"]));
            for k in ["current", "previous"] {
                if v[k].is_object() {
                    println!(
                        "{k:9} {} (TapKVM {}{})",
                        s(&v[k]["name"]),
                        s(&v[k]["version"]),
                        if v[k]["db_copy"] == true { ", database copy kept" } else { "" }
                    );
                }
            }
            if st.is_object() {
                println!("last:     {} — {} ({} → {})", s(&st["status"]), s(&st["message"]), s(&st["from"]), s(&st["to"]));
                println!("log:      {}", s(&st["log"]));
            }
            println!("keys:     {}", v["keys"].as_array().map(|a| a.iter().map(s).collect::<Vec<_>>().join(", ")).unwrap_or_default());
        }
        Ok(())
    };
    match cmd {
        UpdateCmd::Status => show(&crate::update::status())?,
        UpdateCmd::Keys => {
            for k in crate::update::trusted_keys() {
                println!("{}  {}", tapkvm_pkg::key_id(&k), hex::encode(&k));
            }
        }
        UpdateCmd::Apply { file, allow_downgrade } => {
            // Save the database now, then keep a copy of it with the release we leave.
            let _ = exec(cfg, sock, offline, true, Ctl::Flush).await;
            let copy = crate::app::runtime_dir().join("update-cli.db");
            std::fs::copy(cfg.db_path(), &copy)?;
            let db = cfg.db_path();
            let r = tokio::task::spawn_blocking(move || {
                let to = crate::update::stage(&file, allow_downgrade)?;
                crate::update::begin(&to, &copy, &db)
            })
            .await?;
            let _ = std::fs::remove_file(crate::app::runtime_dir().join("update-cli.db"));
            let (target, result) = match &r {
                Ok(st) => (format!("from {} to {}", env!("CARGO_PKG_VERSION"), st.to), "started".to_string()),
                Err(e) => (format!("from {}", env!("CARGO_PKG_VERSION")), format!("{e:#}")),
            };
            let _ = exec(cfg, sock, offline, true, note("update.apply", target, result)).await;
            let st = r?;
            println!(
                "update to {} started; TapKVM restarts in a moment.
Follow it with: sudo tapkvm-server admin update status   (log: {})",
                st.to, st.log
            );
        }
        UpdateCmd::Rollback { yes } => {
            if !yes {
                eprintln!(
                    "Go back to the previous release? The database goes back to how it was before the update: changes made since are lost.
Type yes to continue:"
                );
                let mut line = String::new();
                std::io::stdin().read_line(&mut line)?;
                anyhow::ensure!(line.trim() == "yes", "cancelled");
            }
            let db = cfg.db_path();
            let r = tokio::task::spawn_blocking(move || crate::update::rollback(&db)).await?;
            let (target, result) = match &r {
                Ok(st) => (st.to.clone(), "started".to_string()),
                Err(e) => (String::new(), format!("{e:#}")),
            };
            let _ = exec(cfg, sock, offline, true, note("update.rollback", target, result)).await;
            let st = r?;
            println!("going back to {}; TapKVM restarts in a moment. Follow it with: sudo tapkvm-server admin update status", st.to);
        }
    }
    Ok(())
}

/// Run `ctl` on the live server, or on the database file when it's stopped.
async fn exec(cfg: &Config, sock: &std::path::Path, offline: bool, json: bool, ctl: Ctl) -> anyhow::Result<(Value, bool)> {
    let (data, live) = if offline {
        (None, false)
    } else {
        match control::send(&ctl, sock).await? {
            Some(v) => (Some(v), true),
            None => (None, false),
        }
    };
    let data = match data {
        Some(d) => d,
        None => {
            if control::needs_server(&ctl) {
                // The socket is root-only (0700 folder), so a normal user can't even see it.
                #[cfg(unix)]
                if unsafe { libc::geteuid() } != 0 {
                    anyhow::bail!("can't reach the server: this command needs root, run it with sudo");
                }
                anyhow::bail!("the server is not running (no control socket at {})", sock.display());
            }
            let path = cfg.db_path();
            let _lock = crate::db::DataLock::try_acquire(&cfg.server.data_dir)?.ok_or_else(|| {
                anyhow::anyhow!(
                    "the server is running but its control socket {} is unreachable; refusing to edit the database underneath it (run as root, or set TAPKVM_RUNTIME_DIR / --socket to the server's runtime dir)",
                    sock.display()
                )
            })?;
            if !json {
                eprintln!("(server not running — editing {} directly)", path.display());
            }
            let db = crate::db::Db::open(&path)?;
            let mutating = !matches!(
                ctl,
                Ctl::Status
                    | Ctl::UserList
                    | Ctl::TotpStatus { .. }
                    | Ctl::DeviceList
                    | Ctl::AuditVerify
                    | Ctl::AuditList { .. }
                    | Ctl::Logs { .. }
                    | Ctl::SettingsList
                    | Ctl::ConfigShow
            );
            let v = control::execute(&db, None, ctl.clone()).await?;
            if mutating {
                db.flush()?;
            }
            v
        }
    };
    Ok((data, live))
}

fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Null => "-".into(),
        other => other.to_string(),
    }
}

fn date(unix: &Value) -> String {
    unix.as_i64().map(|t| crate::events::fmt_ts(t * 1000)[..19].replace('T', " ")).unwrap_or_else(|| "-".into())
}

fn print_human(ctl: &Ctl, d: &Value, live: bool) {
    match ctl {
        Ctl::Status => {
            println!("server      {}", if live { "running" } else { "stopped" });
            if live {
                println!("name        {}  (v{})", s(&d["name"]), s(&d["version"]));
                println!("uptime      {} s", s(&d["uptime_s"]));
                println!("input       {}", s(&d["stream"]["input"]));
                if d["video"].is_object() {
                    println!(
                        "video       {}x{} @ {} fps, {} kbps",
                        s(&d["video"]["width"]),
                        s(&d["video"]["height"]),
                        s(&d["video"]["fps"]),
                        s(&d["video"]["bitrate_kbps"])
                    );
                }
                println!("audio       {}", s(&d["stream"]["audio"]));
                println!("viewers     {}", s(&d["viewers"]));
                println!("last flush  {}  ({} flushes)", date(&d["storage"]["last_flush"]), s(&d["storage"]["flushes"]));
                println!("tls         {}", s(&d["fingerprint"]));
            }
            println!("users       {} ({} admins), {} devices", s(&d["users"]), s(&d["admins"]), s(&d["devices"]));
            println!("audit chain {} ({} rows)", if d["audit"]["ok"] == true { "VERIFIED" } else { "BROKEN" }, s(&d["audit"]["rows"]));
        }
        Ctl::UserList => {
            println!("{:>4}  {:<24} {:<7} {:<5} STATE", "ID", "USERNAME", "ROLE", "TOTP");
            for u in d.as_array().into_iter().flatten() {
                println!(
                    "{:>4}  {:<24} {:<7} {:<5} {}",
                    s(&u["id"]),
                    s(&u["username"]),
                    s(&u["role"]),
                    if u["totp_enabled"] == true { "on" } else { "off" },
                    if u["disabled"] == true { "disabled" } else { "active" }
                );
            }
        }
        Ctl::UserAdd { .. } | Ctl::UserPasswd { .. } => {
            println!("user:     {}", s(&d["username"]));
            println!("password: {}", s(&d["password"]));
            println!("(shown once — store it safely)");
        }
        Ctl::DeviceList => {
            println!("{:>4}  {:<16} {:<24} {:<8} {:<19} STATE", "ID", "USER", "DEVICE", "PLATFORM", "LAST SEEN");
            for x in d.as_array().into_iter().flatten() {
                println!(
                    "{:>4}  {:<16} {:<24} {:<8} {:<19} {}",
                    s(&x["id"]),
                    s(&x["username"]),
                    s(&x["name"]),
                    s(&x["platform"]),
                    date(&x["last_seen"]),
                    if x["revoked"] == true { "revoked" } else { "active" }
                );
            }
        }
        Ctl::Firewall { .. } => {
            if let Some(m) = d["done"].as_str() {
                println!("{m}");
            }
            if d["available"] != true {
                println!("firewall: the root helper is not running");
                return;
            }
            let state = match (d["enabled"] == true, d["active"] == true) {
                (true, true) => "on",
                (true, false) => "on in the settings, but not in force yet",
                (false, true) => "off in the settings, still in force",
                (false, false) => "off",
            };
            println!("firewall: {state} ({})", d["backend"].as_str().unwrap_or("no firewall tool installed"));
            if let Some(p) = d["ssh_port"].as_u64().filter(|p| *p != 0) {
                println!("  {:<10} {:<18} SSH (always open)", format!("{p}/tcp"), "anyone");
            }
            for (list, kind) in [("auto", "follows the feature"), ("custom", "your rule")] {
                for r in d[list].as_array().into_iter().flatten() {
                    let from = r["from"].as_str().filter(|f| !f.is_empty()).unwrap_or("anyone");
                    println!("  {:<10} {:<18} {} ({kind})", format!("{}/{}", r["port"], s(&r["proto"])), from, s(&r["note"]));
                }
            }
            for o in d["other"].as_array().into_iter().flatten() {
                println!("note: {} is also running; its rules apply as well", s(o));
            }
        }
        Ctl::Power { .. } => {
            if let Some(m) = d["done"].as_str() {
                println!("{m}");
            }
            println!("source: {}", s(&d["state"]));
            for a in d["actions"].as_array().into_iter().flatten() {
                println!("  {:<10} {:<24} {}", s(&a["id"]), s(&a["label"]), if a["available"] == true { "ready" } else { "not set up" });
            }
        }
        Ctl::KvmMedia { .. } => {
            match &d["inserted"] {
                Value::Null => println!("drive:  empty"),
                i => println!(
                    "drive:  {} ({}, {})",
                    s(&i["name"]),
                    if i["cdrom"] == true { "CD-ROM" } else { "disk" },
                    if i["read_only"] == true { "read-only" } else { "writable" }
                ),
            }
            if let Some(n) = d["note"].as_str() {
                println!("note:   {n}");
            }
            println!("folder: {} ({} MB free)", s(&d["dir"]), d["free_bytes"].as_u64().unwrap_or(0) / 1_000_000);
            for i in d["images"].as_array().into_iter().flatten() {
                println!("  {:>8} MB  {}", i["size"].as_u64().unwrap_or(0) / 1_000_000, s(&i["name"]));
            }
        }
        Ctl::KvmMacros { .. } => {
            if let Some(script) = d["script"].as_str() {
                print!("{script}{}", if script.ends_with('\n') { "" } else { "\n" });
            } else {
                let names: Vec<String> = d["macros"].as_array().map(|a| a.iter().map(s).collect()).unwrap_or_default();
                println!(
                    "{}",
                    if names.is_empty() { "no macros (add one: admin kvm macro-set NAME FILE)".into() } else { names.join("\n") }
                );
            }
        }
        Ctl::KvmMacroSet { name, .. } => println!("macro \"{name}\" saved"),
        Ctl::KvmMacroRm { name } => println!("macro \"{name}\" deleted"),
        Ctl::Kvm { test } => {
            println!("remote keyboard/mouse: {}", if d["enabled"] == true { "on" } else { "off (admin config set kvm.enabled=1)" });
            println!("device:  {}", s(&d["adapter_label"]));
            if d["adapter"] != "gadget" {
                let port = s(&d["serial_port"]);
                println!(
                    "port:    {} at {} baud",
                    if port.is_empty() { "(not chosen: admin config set kvm.serial_port=/dev/…)".into() } else { port },
                    d["serial_baud"]
                );
            }
            println!("mouse:   {}", s(&d["mouse_mode"]));
            println!(
                "ready:   {}{}",
                if d["available"] == true { "yes" } else { "no" },
                d["note"].as_str().map(|n| format!(" ({n})")).unwrap_or_default()
            );
            let info = &d["adapter_info"];
            if info["ok"] == true {
                println!(
                    "adapter: {}; the source {} it",
                    s(&info["description"]),
                    if info["usb_connected"] == true { "has recognised" } else { "has not recognised" }
                );
            } else if let Some(e) = info["error"].as_str() {
                println!("adapter: {e}");
            } else if *test && d["adapter"] == "gadget" {
                println!("USB:     {}", d["usb_state"].as_str().unwrap_or("no USB device-mode port"));
            }
            let ports: Vec<String> = d["ports"].as_array().map(|a| a.iter().map(s).collect()).unwrap_or_default();
            println!("serial ports here: {}", if ports.is_empty() { "none".into() } else { ports.join(", ") });
        }
        Ctl::Pair { .. } => {
            let code = s(&d["code"]);
            println!("pairing code for {}: {}  (valid 10 minutes, single use)", s(&d["username"]), code);
            if let Ok(q) = qrcode::QrCode::new(s(&d["uri"]).as_bytes()) {
                let img = q.render::<qrcode::render::unicode::Dense1x2>().quiet_zone(true).build();
                println!("{img}");
            }
        }
        Ctl::AuditVerify => {
            if d["ok"] == true {
                println!("audit chain VERIFIED ({} rows)", s(&d["rows"]));
            } else {
                println!("audit chain BROKEN at row {} — the trail was modified!", s(&d["first_bad_id"]));
            }
        }
        Ctl::AuditList { .. } => {
            for r in d.as_array().into_iter().flatten().rev() {
                println!(
                    "{}  {:<14} {:<15} {:<22} {} -> {}",
                    crate::events::fmt_ts(r["ts"].as_i64().unwrap_or(0)),
                    s(&r["actor"]),
                    s(&r["ip"]),
                    s(&r["action"]),
                    s(&r["target"]),
                    s(&r["result"])
                );
            }
        }
        Ctl::Logs { .. } => {
            for e in d.as_array().into_iter().flatten().rev() {
                println!(
                    "{}  {:<5} {:<10} {}",
                    crate::events::fmt_ts(e["ts"].as_i64().unwrap_or(0)),
                    s(&e["level"]),
                    s(&e["source"]),
                    s(&e["message"])
                );
            }
        }
        Ctl::SettingsList => {
            for (k, v) in d.as_object().into_iter().flatten() {
                println!("{k:<24} {}", s(v));
            }
        }
        Ctl::Tools { .. } => {
            for (name, t) in d["tools"].as_object().into_iter().flatten() {
                let state = if t["supported"] != true {
                    "not available on this system"
                } else if t["installed"] == true {
                    "installed"
                } else {
                    "not installed"
                };
                println!("{name:<14} {state}");
            }
            if let Some(why) = d["skipped"].as_str() {
                println!("nothing scheduled: {why}");
            } else if let Some(on) = d["enabled"].as_array() {
                let list = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
                if on.is_empty() {
                    println!("nothing to install on this system");
                } else {
                    println!("scheduled: {} (installed in the background within a few minutes; see Security checks)", list(&d["enabled"]));
                }
                if d["unsupported"].as_array().is_some_and(|u| !u.is_empty()) {
                    println!("not available on this system: {}", list(&d["unsupported"]));
                }
            }
        }
        Ctl::Flush => match d {
            Value::String(x) if x == "Unchanged" => println!("database unchanged — nothing written"),
            Value::String(x) if x == "NoFile" => println!("in-memory database (no file)"),
            other => println!("flushed and verified: {} bytes, sha256 {}", s(&other["Written"]["bytes"]), s(&other["Written"]["sha256"])),
        },
        _ => println!("ok: {}", d),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn assignments_are_validated_against_the_schema() {
        assert_eq!(parse_assignment("session.idle_minutes=45").unwrap(), ("session.idle_minutes".into(), "45".into()));
        assert_eq!(parse_assignment(" session.idle_minutes = '45' ").unwrap().1, "45", "spaces and quotes are tolerated");
        assert!(parse_assignment("session.idle_minutes").unwrap_err().to_string().contains("key=value"));
        assert!(parse_assignment("session.idle_minutes=9999").is_err(), "out of range");
        assert!(parse_assignment("session.idle_minutes=soon").is_err(), "not a number");
        assert!(parse_assignment("no.such.key=1").is_err(), "unknown key");
    }

    #[test]
    fn staging_replaces_an_earlier_change_of_the_same_key() {
        let mut v = vec![];
        stage(&mut v, "a", Some("1".into()));
        stage(&mut v, "b", Some("2".into()));
        stage(&mut v, "a", None); // `config delete a`: back to the default
        assert_eq!(v, vec![("b".to_string(), Some("2".to_string())), ("a".to_string(), None)]);
    }

    /// Staged changes sit in a root-only file next to the control socket until
    /// `commit`; an empty list removes the file.
    #[test]
    fn staged_changes_round_trip_and_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::testtmp::dir("cli-test");
        std::fs::create_dir_all(&d).unwrap();
        let p = staged_path(&d.join("control.sock"));
        assert_eq!(p, d.join("config-staged.json"));
        assert!(load_staged(&p).is_empty(), "no file = nothing staged");
        let v = vec![("audio.enabled".to_string(), Some("0".to_string())), ("kvm.rel_step".to_string(), None)];
        save_staged(&p, &v).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(load_staged(&p), v);
        std::fs::write(&p, "not json").unwrap();
        assert!(load_staged(&p).is_empty(), "a damaged file is treated as empty, not fatal");
        save_staged(&p, &[]).unwrap();
        assert!(!p.exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn table_cells() {
        assert_eq!(s(&json!("x")), "x");
        assert_eq!(s(&json!(null)), "-");
        assert_eq!(s(&json!(12)), "12");
        assert_eq!(date(&json!(0)), "1970-01-01 00:00:00");
        assert_eq!(date(&json!(null)), "-");
    }

    /// The command line is an interface people script against.
    #[test]
    fn command_line_shapes() {
        use clap::Parser;
        #[derive(Parser)]
        struct T {
            #[command(flatten)]
            a: AdminArgs,
        }
        let ok = |args: &[&str]| T::try_parse_from(std::iter::once("admin").chain(args.iter().copied())).is_ok();
        assert!(ok(&["status"]));
        assert!(ok(&["--json", "user", "list"]));
        assert!(
            ok(&["kvm", "media"])
                && ok(&["kvm", "media-insert", "a.iso", "--disk", "--writable"])
                && ok(&["kvm", "media-eject"])
                && !ok(&["kvm", "media-insert"])
        );
        assert!(ok(&["power", "status"]) && ok(&["power", "wake"]) && ok(&["power", "force-off"]) && !ok(&["power", "explode"]));
        assert!(ok(&["kvm", "status"]) && ok(&["kvm", "test"]) && !ok(&["kvm"]));
        assert!(
            ok(&["kvm", "macros"])
                && ok(&["kvm", "macros", "Login"])
                && ok(&["kvm", "macro-rm", "Login"])
                && !ok(&["kvm", "macro-set", "Login"])
        );
        assert!(ok(&["config", "set", "audio.enabled=0", "kvm.rel_step=4"]));
        assert!(ok(&["config", "get", "audio.enabled"]));
        assert!(ok(&["config", "commit"]));
        assert!(ok(&["audit", "verify"]));
        assert!(ok(&["totp", "reset", "admin"]));
        assert!(!ok(&["config", "get"]), "get needs a key");
        assert!(!ok(&["config", "get", "a", "b"]), "get takes one key");
        assert!(!ok(&["no-such-command"]));
    }
}
