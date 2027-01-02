//! `tapkvm-server admin …`: management CLI for the device's shell (DECISIONS.md D34).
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
use crate::kvm::firmware::Job;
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
    /// Bring the record of apt or dnf to the installed version. Each update does this
    /// by itself. It is for an install from a .deb or .rpm.
    SyncPackage {
        /// A folder with SHA256SUMS, SHA256SUMS.sig and the package, for a device
        /// that cannot reach GitHub.
        #[arg(long, value_name = "FOLDER")]
        from: Option<std::path::PathBuf>,
    },
    /// The keys packages must be signed with (/etc/tapkvm/update-keys).
    Keys,
}

#[derive(Subcommand)]
enum UpdatesCmd {
    /// The schedule, the last run with its packages, and a waiting restart.
    Status,
    /// Change when the updates run and what happens after them. Only the given values change.
    #[command(arg_required_else_help = true)]
    Schedule {
        /// Turn the job on (`monthly`) or off.
        #[arg(value_parser = ["monthly", "off"])]
        every: Option<String>,
        /// `first-sunday` to `last-saturday`, or a day of the month: `1` to `31`.
        #[arg(long)]
        day: Option<String>,
        /// Start of the window, local time: `03:00`.
        #[arg(long)]
        from: Option<String>,
        /// End of the window, local time: `05:00`.
        #[arg(long)]
        to: Option<String>,
        /// When the updates need a restart: ask a person, restart in the window, or never.
        #[arg(long, value_parser = ["ask", "needed", "never"])]
        restart: Option<String>,
    },
    /// Install the updates now, also outside the window. The safety checks apply.
    Run,
    /// The log of the last run, or of the run with this number (`runs` in the answer of `--json`).
    Log { id: Option<i64> },
    /// Restart the device now, for the updates that wait for it.
    Restart {
        /// Also when someone controls, records or watches.
        #[arg(long)]
        force: bool,
    },
    /// Postpone the restart by one hour, at most three times in a window.
    Postpone {
        /// To the next window.
        #[arg(long)]
        window: bool,
    },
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
    /// Create a 6-digit pairing code (10 min) for a user's app. Root only. Needs the running server.
    Pair { username: String },
    /// Remote access through Cloudflare (D159): is it on, or turn it off.
    /// `off` is root only. Needs the running server. Turn it on in the admin page.
    Tunnel {
        #[command(subcommand)]
        cmd: TunnelCmd,
    },
    /// Wi-Fi and Bluetooth (D220): are they on, or change one of them (root). Needs the running server.
    Radio {
        #[command(subcommand)]
        cmd: RadioCmd,
    },
    /// One-time sign-in link for the admin page (10 min, single use, signs in
    /// elevated). Root over SSH only: for a lost password/authenticator, or to
    /// let a helper test without your password. Needs the running server.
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
    /// Updates of the operating system (D197), not of TapKVM (that is `update`): the
    /// monthly job, its last run, and the restart after it. Needs the running server.
    /// Changes are root only.
    Updates {
        #[command(subcommand)]
        cmd: UpdatesCmd,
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
        .map_err(|e| anyhow::anyhow!("cannot write {}: {e} (run with sudo)", p.display()))?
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

/// `key=value` changes, checked.
type Changes = Vec<(String, String)>;

/// The lines of an exported settings file: the changes, and the settings an older
/// version had and this one does not (D186).
fn parse_export(text: &str) -> anyhow::Result<(Changes, Vec<String>)> {
    let (mut changes, mut skipped) = (vec![], vec![]);
    for (i, l) in text.lines().enumerate() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some((k, _)) = l.split_once('=')
            && crate::config_schema::RETIRED.contains(&k.trim())
        {
            skipped.push(k.trim().to_string());
            continue;
        }
        changes.push(parse_assignment(l).map_err(|e| anyhow::anyhow!("line {}: {e}", i + 1))?);
    }
    Ok((changes, skipped))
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
            print!("{}", config_show_text(&d, prefix.as_deref(), verbose, &staged));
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
            println!("staged {} change(s). `tapkvm-server admin config commit` applies them", assignments.len());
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
            print!("{}", config_export_text(&d, prefix.as_deref(), all));
        }
        ConfigCmd::Import { file } => {
            let text = if file == "-" { std::io::read_to_string(std::io::stdin())? } else { std::fs::read_to_string(&file)? };
            let (changes, skipped) = parse_export(&text)?;
            let n = changes.len();
            for (k, v) in changes {
                stage(&mut staged, &k, Some(v));
            }
            if !skipped.is_empty() {
                println!("left out, this version does not have them: {}", skipped.join(", "));
            }
            save_staged(&sp, &staged)?;
            println!("staged {n} change(s) from {file}. Review them with `config changes` and apply them with `config commit`");
        }
    }
    Ok(())
}

/// `config show`: `key='value'` lines, marked default, read-only or staged;
/// `verbose` adds type, default and help.
fn config_show_text(d: &Value, prefix: Option<&str>, verbose: bool, staged: &[(String, Option<String>)]) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    macro_rules! p {
        ($($t:tt)*) => {{
            let _ = writeln!(o, $($t)*);
        }};
    }
    for e in d.as_array().into_iter().flatten() {
        let key = e["key"].as_str().unwrap_or("");
        if prefix.is_some_and(|p| !key.starts_with(p)) {
            continue;
        }
        let internal = e["internal"].as_bool() == Some(true);
        let val = e["value"].as_str().map(String::from).unwrap_or_else(|| e["default"].as_str().unwrap_or("").to_string());
        let set = !e["value"].is_null();
        let mark = staged.iter().find(|(k, _)| k == key).map(|(_, v)| match v {
            Some(v) => format!("   # staged: {v}"),
            None => "   # staged: reset to default".into(),
        });
        p!(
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
            p!(
                "    {}: {t}{}{}",
                s(&e["help"]),
                e["default"].as_str().filter(|x| !x.is_empty()).map(|x| format!(", default {x}")).unwrap_or_default(),
                if e["security"].as_bool() == Some(true) { ", security: root only" } else { "" }
            );
        }
    }
    o
}

/// `config export`: `key=value` lines of what differs from the default
/// (`all`: every setting), never secrets or internal keys.
fn config_export_text(d: &Value, prefix: Option<&str>, all: bool) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    macro_rules! p {
        ($($t:tt)*) => {{
            let _ = writeln!(o, $($t)*);
        }};
    }
    p!("# tapkvm-server admin config import <this file>");
    for e in d.as_array().into_iter().flatten() {
        let key = e["key"].as_str().unwrap_or("");
        let secret = e["value"] == "(set)";
        if e["internal"].as_bool() == Some(true) || secret || prefix.is_some_and(|p| !key.starts_with(p)) {
            continue;
        }
        match e["value"].as_str() {
            Some(v) => p!("{key}={v}"),
            None if all => p!("{key}={}", e["default"].as_str().unwrap_or("")),
            None => {}
        }
    }
    o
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
    /// Set the user's permission groups: comma-separated names (case does not matter) or ids, as listed
    /// on the admin page under Clients & users → Permission groups (built in: Viewer, Operator, Auditor,
    /// Administrator, Security officer, User manager, System administrator, App operator).
    /// Extra permissions given one by one on the page are kept.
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
enum TunnelCmd {
    /// Is remote access on, its hostname, and the state of cloudflared.
    Status,
    /// Turn remote access off (cloudflared stops).
    Off,
    /// Close the admin page to the internet now, and lock it (root): no administrator can
    /// open it again until `page-on`. The apps' own remote access goes on.
    PageOff,
    /// Unlock the admin page over the internet and turn it on (root).
    PageOn,
}

#[derive(Subcommand)]
enum RadioCmd {
    /// The choice for Wi-Fi, and if Bluetooth is on.
    Status,
    /// `on`, `hotspot` (only for the setup hotspot) or `off`. The last two need a network cable that works.
    Wifi { choice: RadioChoice },
    /// `on` or `off`.
    Bluetooth { state: OnOff },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum RadioChoice {
    On,
    Hotspot,
    Off,
}

#[derive(Clone, Copy, PartialEq, clap::ValueEnum)]
enum OnOff {
    On,
    Off,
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
    /// The power pins are right for this board. After the card moves to another board, the
    /// buttons stay off until you say so.
    ConfirmPins,
}

#[derive(Subcommand)]
enum KvmCmd {
    /// Device in use, port, readiness, and the serial ports present.
    Status,
    /// Ask the adapter who it is and whether the source has recognised it.
    Test,
    /// The firmware of a Pico on the serial line: which version is on it. With
    /// `--update`, install the one that comes with TapKVM. Needs both data wires.
    Firmware {
        #[arg(long)]
        update: bool,
        /// Download the firmware of the newest release at GitHub, check it, and install it.
        #[arg(long, conflicts_with_all = ["update", "bootsel"])]
        github: bool,
        /// Open the USB drive of a Pico that is plugged into a USB port of this board.
        #[arg(long, conflicts_with = "update")]
        bootsel: bool,
    },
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
    Revoke {
        id: i64,
    },
    /// How the stream played on a device in its last connections (D263). Root only, and the audit
    /// trail records it. Only if the person at the device allows it in the app.
    Reports {
        id: i64,
    },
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

/// The web terminal policy, as `admin terminal` shows it.
fn terminal_text(p: &crate::config::TerminalCfg, json: bool) -> String {
    if json {
        serde_json::json!({ "allowed": p.allowed, "users": p.users }).to_string()
    } else if !p.allowed {
        "web terminal: not allowed".into()
    } else if p.users.is_empty() {
        "web terminal: allowed, as any normal login account (not root)".into()
    } else {
        format!("web terminal: allowed, as {}", p.users.join(", "))
    }
}

/// `admin terminal …` (D113). Edits `[terminal]` in the config file here, as
/// root (the server can't write that file), keeping everything else in it as
/// it was; the running server records the change in the audit trail.
async fn terminal_cli(cfg: &Config, sock: &std::path::Path, offline: bool, json: bool, cmd: TerminalCmd) -> anyhow::Result<()> {
    let path = crate::config::config_path_or_default();
    let show = |p: &crate::config::TerminalCfg| println!("{}", terminal_text(p, json));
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
        eprintln!("(the server is not running: the change is in {}, but not in the audit trail)", path.display());
    }
    Ok(())
}

/// Does this command need root? Those that `run` handles itself check it there.
#[cfg(test)]
pub(crate) fn root_command(a: AdminArgs) -> bool {
    match a.cmd {
        AdminCmd::Update { cmd } => matches!(cmd, UpdateCmd::Apply { .. } | UpdateCmd::Rollback { .. } | UpdateCmd::SyncPackage { .. }),
        AdminCmd::Terminal { cmd } => !matches!(cmd, TerminalCmd::Status),
        AdminCmd::Config { cmd } => matches!(cmd, Some(ConfigCmd::Commit)) && control::root_only(&Ctl::ConfigCommit { changes: vec![] }),
        c => control::root_only(&to_ctl(c)),
    }
}

#[cfg(test)]
pub(crate) fn ctl_of(a: AdminArgs) -> Ctl {
    to_ctl(a.cmd)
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
            DeviceCmd::Reports { id } => Ctl::DeviceReports { id },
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
                PowerCmd::ConfirmPins => Some("confirm_pins".into()),
            },
        },
        AdminCmd::Kvm { cmd } => match cmd {
            KvmCmd::Status => Ctl::Kvm { test: false },
            KvmCmd::Test => Ctl::Kvm { test: true },
            KvmCmd::Firmware { update, github, bootsel } => Ctl::KvmFirmware {
                action: match (update, github, bootsel) {
                    (true, ..) => Job::Update,
                    (_, true, _) => Job::Newest,
                    (.., true) => Job::Bootsel,
                    _ => Job::Check,
                },
            },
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
        AdminCmd::Tunnel { cmd } => match cmd {
            TunnelCmd::PageOff => Ctl::Page { on: false },
            TunnelCmd::PageOn => Ctl::Page { on: true },
            c => Ctl::Tunnel { off: matches!(c, TunnelCmd::Off) },
        },
        AdminCmd::Radio { cmd } => {
            use crate::netd_compliance::WifiChoice;
            let (wifi, bluetooth) = match cmd {
                RadioCmd::Status => (None, None),
                RadioCmd::Wifi { choice: RadioChoice::On } => (Some(WifiChoice::On), None),
                RadioCmd::Wifi { choice: RadioChoice::Hotspot } => (Some(WifiChoice::Hotspot), None),
                RadioCmd::Wifi { choice: RadioChoice::Off } => (Some(WifiChoice::Off), None),
                RadioCmd::Bluetooth { state } => (None, Some(state == OnOff::On)),
            };
            Ctl::Radio { wifi, bluetooth }
        }
        AdminCmd::Updates { cmd } => match cmd {
            UpdatesCmd::Status => Ctl::UpdatesStatus,
            UpdatesCmd::Schedule { every, day, from, to, restart } => {
                Ctl::UpdatesSchedule { set: crate::api::UpdatesSet { every, day, from, to, restart } }
            }
            UpdatesCmd::Run => Ctl::UpdatesRun,
            UpdatesCmd::Log { id } => Ctl::UpdatesLog { id },
            UpdatesCmd::Restart { force } => Ctl::UpdatesRestart { force },
            UpdatesCmd::Postpone { window } => Ctl::UpdatesPostpone { window },
        },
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

/// Set the lock of the admin page over the internet, then do `then`.
pub(crate) async fn with_page_lock<T>(
    file: &std::path::Path,
    on: bool,
    then: impl Future<Output = anyhow::Result<T>>,
) -> anyhow::Result<T> {
    // First the file: the page is closed even when the server does not answer.
    let was = file.exists();
    crate::tunnel::set_page_lock(file, !on)?;
    let r = then.await;
    if on && was && r.is_err() {
        crate::tunnel::set_page_lock(file, true)?;
    }
    r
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
    if let Ctl::Page { .. } = ctl {
        anyhow::ensure!(crate::config::is_root(), "this is root's decision: run it with sudo");
    }
    let work = exec(&cfg, &sock, args.offline, args.json, ctl.clone());
    let (mut data, live) = if let Ctl::Page { on } = ctl {
        let file = crate::config::config_path_or_default().with_file_name(crate::tunnel::LOCK);
        with_page_lock(&file, on, work).await?
    } else {
        work.await?
    };
    if let Some(yes) = fw_yes {
        if !yes {
            eprintln!(
                "Applied. If you can read this over the network, you can still connect.\nPress Enter within {} seconds to keep the change (Ctrl+C, or waiting, undoes it).",
                crate::firewall::CONFIRM_SECS
            );
            let mut line = String::new();
            if !confirmed(std::io::stdin().read_line(&mut line)) {
                anyhow::bail!(
                    "not confirmed (no input): the change is undone in {} seconds. Without a terminal, use --yes",
                    crate::firewall::CONFIRM_SECS
                );
            }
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

/// Did the admin confirm a firewall change? `read`: the answer of reading a line.
/// The end of input (0 bytes, e.g. no terminal) or an error is no confirmation (D175).
pub(crate) fn confirmed(read: std::io::Result<usize>) -> bool {
    matches!(read, Ok(n) if n > 0)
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
            print!("{}", update_status_text(v));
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
                "update to {} started. TapKVM restarts in a moment.
Follow it with: sudo tapkvm-server admin update status   (log: {})",
                st.to, st.log
            );
        }
        UpdateCmd::SyncPackage { from } => {
            let setting = crate::db::setting_in_file(&cfg.db_path(), "update.github_repo").ok().flatten().unwrap_or_default();
            let repo = crate::api::effective_repo(&setting, crate::update_github::BUILT_IN_REPO);
            let r = crate::update_package::sync(&repo, from.as_deref()).await;
            let (target, result) = match &r {
                Ok(None) => {
                    println!("the package record is right: nothing to do");
                    return Ok(());
                }
                Ok(Some((old, new))) => (format!("from {old} to {new}"), "ok".to_string()),
                Err(e) => (format!("to {}", env!("CARGO_PKG_VERSION")), format!("{e:#}")),
            };
            let _ = exec(cfg, sock, offline, true, note("update.package_record", target.clone(), result)).await;
            r?;
            println!("the package manager now has the installed version on record ({target})");
        }
        UpdateCmd::Rollback { yes } => {
            if !yes {
                eprintln!(
                    "Go back to the previous release? The database goes back to how it was when TapKVM left that release: changes made since are lost.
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
            println!("going back to {}. TapKVM restarts in a moment. Follow it with: sudo tapkvm-server admin update status", st.to);
        }
    }
    Ok(())
}

/// `admin update status` for people: the running, current and previous
/// release, the last update and the trusted keys.
fn update_status_text(v: &Value) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    macro_rules! p {
        ($($t:tt)*) => {{
            let _ = writeln!(o, $($t)*);
        }};
    }
    let st = &v["state"];
    p!("running:  TapKVM {}", s(&v["running_version"]));
    for k in ["current", "previous"] {
        if v[k].is_object() {
            p!(
                "{k:9} {} (TapKVM {}{})",
                s(&v[k]["name"]),
                s(&v[k]["version"]),
                if v[k]["db_copy"] == true { ", database copy kept" } else { "" }
            );
        }
    }
    let pk = &v["package"];
    if pk.is_object() {
        let why = pk["note"].as_str().filter(|n| !n.is_empty()).map(|n| format!(" ({n})")).unwrap_or_default();
        let state = if pk["in_step"] == true { "up to date".to_string() } else { format!("not up to date{why}") };
        p!("package:  {} has {} on record, {state}", s(&pk["manager"]), s(&pk["version"]));
    }
    if st.is_object() {
        p!("last:     {}: {} ({} → {})", s(&st["status"]), s(&st["message"]), s(&st["from"]), s(&st["to"]));
        p!("log:      {}", s(&st["log"]));
    }
    p!("keys:     {}", v["keys"].as_array().map(|a| a.iter().map(s).collect::<Vec<_>>().join(", ")).unwrap_or_default());
    o
}

/// `admin updates status` for people.
fn system_updates_text(d: &Value) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    macro_rules! p {
        ($($t:tt)*) => {{
            let _ = writeln!(o, $($t)*);
        }};
    }
    let (helper, job, restart) = (&d["helper"], &d["job"], &d["restart"]);
    if let Some(why) = helper["unsupported"].as_str().or(helper["error"].as_str()) {
        p!("note:      {why}");
    }
    p!("schedule:  {} ({})", s(&job["schedule"]), s(&d["when"]));
    if d["next"].is_i64() {
        p!("next:      {} UTC", date(&d["next"]));
    }
    p!("restart:   {}", s(&restart["mode"]));
    let run = &helper["run"];
    if helper["running"] == true {
        p!("now:       {}", helper["still_running"].as_str().map_or_else(|| format!("runs, step {}", s(&run["step"])), String::from));
    } else if run.is_object() {
        p!("last run:  {} UTC, {}: {}", date(&run["id"]), s(&run["status"]), s(&run["message"]));
        for c in run["changes"].as_array().into_iter().flatten() {
            p!("           {} {} -> {}", s(&c["name"]), s(&c["old"]), s(&c["new"]));
        }
    } else {
        p!("last run:  never");
    }
    if d["refused"].is_object() {
        p!("no start:  {} UTC, {}", date(&d["refused"]["at"]), s(&d["refused"]["text"]));
    }
    let wait = &restart["pending"];
    if wait.is_object() {
        p!("waiting:   the device needs a restart: {}", s(&wait["reason"]));
        if let Some(left) = restart["countdown"].as_u64() {
            p!("           it restarts in {left} s");
        } else if wait["after"].is_i64() {
            p!("           postponed to {} UTC", date(&wait["after"]));
        }
        if !wait["after"].is_i64()
            && let Some(why) = wait["blocked"].as_str()
        {
            p!("           not so far: {why}");
        }
    }
    if restart["checked"].is_object() {
        p!("checked:   {} UTC, after the restart: {}", date(&restart["checked"]["at"]), s(&restart["checked"]["text"]));
    }
    o
}

/// Record a change that a command made itself. Before the first `init` there is no trail.
pub async fn record(cfg: &Config, action: &str, target: &str) {
    let sock = control::socket_path();
    if !cfg.db_path().exists() {
        return;
    }
    let note = Ctl::AuditNote { action: action.into(), target: target.into(), result: "ok".into() };
    if let Err(e) = exec(cfg, &sock, false, true, note).await {
        eprintln!("(the change is made, but it is not in the audit trail: {e})");
    }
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
                    anyhow::bail!("cannot reach the server: this command needs root, run it with sudo");
                }
                anyhow::bail!("the server is not running (no control socket at {})", sock.display());
            }
            anyhow::ensure!(
                crate::config::is_root() || !control::root_only(&ctl) || cfg!(debug_assertions),
                "this command changes the box: run it with sudo"
            );
            let path = cfg.db_path();
            let _lock = crate::db::DataLock::try_acquire(&cfg.server.data_dir)?.ok_or_else(|| {
                anyhow::anyhow!(
                    "the server is running but its control socket {} is unreachable. The command does not edit the database while the server runs (run as root, or set TAPKVM_RUNTIME_DIR / --socket to the server's runtime dir)",
                    sock.display()
                )
            })?;
            if !json {
                eprintln!("(server not running: editing {} directly)", path.display());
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
            let v = control::as_person(control::person().as_deref(), control::execute(&db, None, ctl.clone())).await;
            // Also after a refusal: it can have an entry in the audit trail.
            if mutating {
                db.flush()?;
            }
            v?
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
    print!("{}", human(ctl, d, live));
}

/// What `print_human` prints for `ctl`'s answer `d` (`live`: from the running server).
fn human(ctl: &Ctl, d: &Value, live: bool) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    macro_rules! p {
        ($($t:tt)*) => {{
            let _ = writeln!(o, $($t)*);
        }};
    }
    macro_rules! w {
        ($($t:tt)*) => {{
            let _ = write!(o, $($t)*);
        }};
    }
    match ctl {
        Ctl::Status => {
            p!("server      {}", if live { "running" } else { "stopped" });
            if live {
                p!("name        {}  (v{})", s(&d["name"]), s(&d["version"]));
                p!("uptime      {} s", s(&d["uptime_s"]));
                p!("input       {}", s(&d["stream"]["input"]));
                if d["video"].is_object() {
                    p!(
                        "video       {}x{} @ {} fps, {} kbps",
                        s(&d["video"]["width"]),
                        s(&d["video"]["height"]),
                        s(&d["video"]["fps"]),
                        s(&d["video"]["bitrate_kbps"])
                    );
                }
                p!("audio       {}", s(&d["stream"]["audio"]));
                p!("viewers     {}", s(&d["viewers"]));
                p!("last flush  {}  ({} flushes)", date(&d["storage"]["last_flush"]), s(&d["storage"]["flushes"]));
                p!("tls         {}", s(&d["fingerprint"]));
            }
            p!("users       {} ({} admins), {} devices", s(&d["users"]), s(&d["admins"]), s(&d["devices"]));
            p!("audit chain {} ({} rows)", if d["audit"]["ok"] == true { "VERIFIED" } else { "BROKEN" }, s(&d["audit"]["rows"]));
        }
        Ctl::UserList => {
            p!("{:>4}  {:<24} {:<7} {:<5} STATE", "ID", "USERNAME", "ROLE", "TOTP");
            for u in d.as_array().into_iter().flatten() {
                p!(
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
            p!("user:     {}", s(&d["username"]));
            p!("password: {}", s(&d["password"]));
            p!("(shown once: store it safely)");
        }
        Ctl::DeviceList => {
            p!("{:>4}  {:<16} {:<24} {:<8} {:<19} STATE", "ID", "USER", "DEVICE", "PLATFORM", "LAST SEEN");
            for x in d.as_array().into_iter().flatten() {
                p!(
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
        Ctl::DeviceReports { .. } => {
            p!("{} of {}", s(&d["device_name"]), s(&d["user"]));
            let list = d["connections"].as_array().map_or(&[][..], |v| v);
            if list.is_empty() {
                p!("no reports: the person there did not allow it, or the device did not connect since then");
            }
            for c in list {
                let at = |k: &str| date(&(c[k].as_i64().unwrap_or(0) / 1000).into());
                p!("\n{} to {}  ({} reports)", at("started"), at("ended"), s(&c["reports"]));
                for (name, k) in [("app", "app"), ("system", "system"), ("decodes", "playing"), ("hardware", "hardware")] {
                    p!("  {name:<9} {}", s(&c["about"][k]));
                }
                for f in c["findings"].as_array().into_iter().flatten() {
                    p!("  {:<9} {}", if f["level"] == "ok" { "ok" } else { "CHECK" }, s(&f["text"]));
                }
                let t = &c["total"];
                if t["count"].as_u64().unwrap_or(0) > 0 {
                    p!(
                        "  {:<9} {} pictures came, {} showed, {} left out, {} refused. Decoding {}, longest wait {} ms, {} sound gaps",
                        "total",
                        s(&t["received"]),
                        s(&t["shown"]),
                        s(&t["dropped"]),
                        s(&t["errors"]),
                        t["decode_ms"].as_f64().filter(|ms| *ms > 0.0).map_or("time not known".into(), |ms| format!("{ms:.1} ms")),
                        s(&t["longest_gap_ms"]),
                        s(&t["sound_gaps"])
                    );
                }
            }
        }
        Ctl::Firewall { .. } => {
            if let Some(m) = d["done"].as_str() {
                p!("{m}");
            }
            if d["available"] != true {
                p!("firewall: the root helper is not running");
                return o;
            }
            let state = match (d["enabled"] == true, d["active"] == true) {
                (true, true) => "on",
                (true, false) => "on in the settings, but not in force yet",
                (false, true) => "off in the settings, still in force",
                (false, false) => "off",
            };
            p!("firewall: {state} ({})", d["backend"].as_str().unwrap_or("no firewall tool installed"));
            if let Some(p) = d["ssh_port"].as_u64().filter(|p| *p != 0) {
                p!("  {:<10} {:<18} SSH (always open)", format!("{p}/tcp"), "anyone");
            }
            for (list, kind) in [("auto", "follows the feature"), ("custom", "your rule")] {
                for r in d[list].as_array().into_iter().flatten() {
                    let from = r["from"].as_str().filter(|f| !f.is_empty()).unwrap_or("anyone");
                    p!("  {:<10} {:<18} {} ({kind})", format!("{}/{}", r["port"], s(&r["proto"])), from, s(&r["note"]));
                }
            }
            for o in d["other"].as_array().into_iter().flatten() {
                p!("note: {} is also running, and its rules also apply", s(o));
            }
        }
        Ctl::Power { .. } => {
            if let Some(m) = d["done"].as_str() {
                p!("{m}");
            }
            p!("source: {}", s(&d["state"]));
            if let Some(was) = d["pins_paused"]["was"].as_str() {
                p!("buttons off: the pins were set for {was}. Check the wiring, then run `admin power confirm-pins`");
            }
            for a in d["actions"].as_array().into_iter().flatten() {
                p!("  {:<10} {:<24} {}", s(&a["id"]), s(&a["label"]), if a["available"] == true { "ready" } else { "not set up" });
            }
        }
        Ctl::KvmMedia { .. } => {
            match &d["inserted"] {
                Value::Null => p!("drive:  empty"),
                i => p!(
                    "drive:  {} ({}, {})",
                    s(&i["name"]),
                    if i["cdrom"] == true { "CD-ROM" } else { "disk" },
                    if i["read_only"] == true { "read-only" } else { "writable" }
                ),
            }
            if let Some(n) = d["note"].as_str() {
                p!("note:   {n}");
            }
            p!("folder: {} ({} MB free)", s(&d["dir"]), d["free_bytes"].as_u64().unwrap_or(0) / 1_000_000);
            for i in d["images"].as_array().into_iter().flatten() {
                p!("  {:>8} MB  {}", i["size"].as_u64().unwrap_or(0) / 1_000_000, s(&i["name"]));
            }
        }
        Ctl::KvmMacros { .. } => {
            if let Some(script) = d["script"].as_str() {
                w!("{script}{}", if script.ends_with('\n') { "" } else { "\n" });
            } else {
                let names: Vec<String> = d["macros"].as_array().map(|a| a.iter().map(s).collect()).unwrap_or_default();
                p!("{}", if names.is_empty() { "no macros (add one: admin kvm macro-set NAME FILE)".into() } else { names.join("\n") });
            }
        }
        Ctl::KvmMacroSet { name, .. } => p!("macro \"{name}\" saved"),
        Ctl::KvmMacroRm { name } => p!("macro \"{name}\" deleted"),
        Ctl::KvmFirmware { .. } => p!("{}", s(&d["note"])),
        Ctl::Kvm { test } => {
            p!("remote keyboard/mouse: {}", if d["enabled"] == true { "on" } else { "off (admin config set kvm.enabled=1)" });
            p!("device:  {}", s(&d["adapter_label"]));
            if d["adapter"] != "gadget" {
                let port = s(&d["serial_port"]);
                p!(
                    "port:    {} at {} baud",
                    if port.is_empty() { "(not chosen: admin config set kvm.serial_port=/dev/…)".into() } else { port },
                    d["serial_baud"]
                );
            }
            p!("mouse:   {}", s(&d["mouse_mode"]));
            p!(
                "ready:   {}{}",
                if d["available"] == true { "yes" } else { "no" },
                d["note"].as_str().map(|n| format!(" ({n})")).unwrap_or_default()
            );
            if let Some(h) = d["help"].as_str() {
                p!("         {h}");
            }
            let info = &d["adapter_info"];
            if info["ok"] == true {
                p!(
                    "adapter: {}. The source {} it",
                    s(&info["description"]),
                    if info["usb_connected"] == true { "has recognised" } else { "has not recognised" }
                );
            } else if let Some(e) = info["note"].as_str().or(info["error"].as_str()) {
                p!("adapter: {e}");
            } else if *test && d["adapter"] == "gadget" {
                p!("USB:     {}", d["usb_state"].as_str().unwrap_or("no USB device-mode port"));
            }
            if let Some(n) = d["firmware"]["pico"]["note"].as_str() {
                p!("firmware: {n}");
                if d["firmware"]["pico"]["current"] == false {
                    p!("         Install it with: admin kvm firmware --update");
                }
            }
            if let Some(w) = d["port_warning"].as_str() {
                p!("warning: {w}");
            }
            if d["adapter_needed"] == true
                && info["ok"] != true
                && let Some(t) = d["adapter_advice"].as_str()
            {
                p!("adapters: {t}");
            }
            let ports: Vec<String> = d["ports"].as_array().map(|a| a.iter().map(s).collect()).unwrap_or_default();
            p!("serial ports here: {}", if ports.is_empty() { "none".into() } else { ports.join(", ") });
        }
        Ctl::Pair { .. } => {
            let code = s(&d["code"]);
            p!("pairing code for {}: {}  (valid 10 minutes, single use)", s(&d["username"]), code);
            if let Ok(q) = qrcode::QrCode::new(s(&d["uri"]).as_bytes()) {
                let img = q.render::<qrcode::render::unicode::Dense1x2>().quiet_zone(true).build();
                p!("{img}");
            }
        }
        Ctl::Page { on } => {
            let state = match (*on, d["on"] == true) {
                (true, true) => "on",
                (true, false) => "unlocked, and off because remote access is off",
                (false, _) => "off, and locked until `admin tunnel page-on`",
            };
            p!("the admin page over the internet: {state}");
        }
        Ctl::Tunnel { .. } => {
            let on = d["enabled"] == true;
            p!("remote access: {}", if on { "on" } else { "off" });
            if !s(&d["host"]).is_empty() {
                p!("hostname:      {}", s(&d["host"]));
            }
            match d["helper"].as_object() {
                Some(h) => p!(
                    "cloudflared:   {}{}",
                    if h.get("running").and_then(Value::as_bool) == Some(true) { "running" } else { "stopped" },
                    if h.get("connected").and_then(Value::as_bool) == Some(true) { ", connected to Cloudflare" } else { "" }
                ),
                None => p!("cloudflared:   unknown (the system helper did not answer)"),
            }
        }
        Ctl::Radio { .. } => {
            let wifi = match d["wifi"].as_str() {
                _ if d["wifi_present"] == false => "this device has none",
                Some("on") => "on",
                Some("hotspot") => "only for the setup hotspot",
                Some("off") => "off",
                _ => "unknown",
            };
            p!("Wi-Fi:         {wifi}{}", if d["hotspot"] == true { " (the setup hotspot runs now)" } else { "" });
            match (d["bluetooth"].as_bool(), d["bluetooth_unavailable"].as_str()) {
                (Some(on), _) => p!("Bluetooth:     {}", if on { "on" } else { "off" }),
                (None, why) => p!("Bluetooth:     not available: {}", why.unwrap_or("no radio")),
            }
        }
        Ctl::UpdatesStatus | Ctl::UpdatesSchedule { .. } => w!("{}", system_updates_text(d)),
        Ctl::UpdatesRun => p!("the system updates started. See: tapkvm-server admin updates status"),
        Ctl::UpdatesRestart { .. } => p!("the device restarts now"),
        Ctl::UpdatesPostpone { .. } => p!("no restart before {} UTC", date(&d["after"])),
        Ctl::UpdatesLog { .. } => {
            if d["truncated"] == true {
                p!("(only the last lines)");
            }
            for l in d["lines"].as_array().into_iter().flatten() {
                p!("{}", s(l));
            }
        }
        Ctl::AuditVerify => {
            if d["ok"] == true {
                p!("audit chain VERIFIED ({} rows)", s(&d["rows"]));
            } else {
                p!("audit chain BROKEN at row {}: the trail was modified!", s(&d["first_bad_id"]));
            }
        }
        Ctl::AuditList { .. } => {
            for r in d.as_array().into_iter().flatten().rev() {
                p!(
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
                p!(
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
                p!("{k:<24} {}", s(v));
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
                p!("{name:<14} {state}");
            }
            if let Some(why) = d["skipped"].as_str() {
                p!("nothing scheduled: {why}");
            } else if let Some(on) = d["enabled"].as_array() {
                let list = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
                let missing = |n: &&str| d["tools"][*n]["installed"] != true;
                let coming = on.iter().filter_map(Value::as_str).filter(missing).collect::<Vec<_>>().join(", ");
                if on.is_empty() {
                    p!("nothing to install on this system");
                } else if coming.is_empty() {
                    p!("nothing to install: all of them are there");
                } else {
                    p!("scheduled: {coming} (installed in the background within a few minutes, see Security checks)");
                }
                if d["unsupported"].as_array().is_some_and(|u| !u.is_empty()) {
                    p!("not available on this system: {}", list(&d["unsupported"]));
                }
            }
        }
        Ctl::Flush => match d {
            Value::String(x) if x == "Unchanged" => p!("database unchanged: nothing written"),
            Value::String(x) if x == "NoFile" => p!("in-memory database (no file)"),
            other => p!("flushed and verified: {} bytes, sha256 {}", s(&other["Written"]["bytes"]), s(&other["Written"]["sha256"])),
        },
        _ => p!("ok: {}", d),
    }
    o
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

    /// A file exported by 1.2.0 still imports: only the settings that are gone are left out.
    #[test]
    fn an_older_export_imports_without_the_retired_settings() {
        let (c, skipped) = parse_export("# TapKVM\nrdp.enabled=1\nrdp.port=3389\nsession.idle_minutes=45\n\nvnc.port=5900\n").unwrap();
        assert_eq!(c, [("session.idle_minutes".to_string(), "45".to_string())]);
        assert_eq!(skipped, ["rdp.enabled", "rdp.port", "vnc.port"]);
        assert!(parse_export("a=1\n").unwrap_err().to_string().starts_with("line 1:"), "a real mistake still stops it");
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
        assert!(ok(&["kvm", "firmware"]) && ok(&["kvm", "firmware", "--update"]) && ok(&["kvm", "firmware", "--bootsel"]));
        assert!(!ok(&["kvm", "firmware", "--update", "--bootsel"]) && !ok(&["kvm", "firmware", "--update", "/tmp/a.uf2"]), "no file");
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

    fn parse(args: &[&str]) -> AdminArgs {
        use clap::Parser;
        #[derive(Parser)]
        struct T {
            #[command(flatten)]
            a: AdminArgs,
        }
        T::try_parse_from(std::iter::once("admin").chain(args.iter().copied())).unwrap().a
    }

    /// The command line maps one to one onto the control commands the server
    /// (or the database file) runs.
    #[test]
    fn every_subcommand_becomes_its_control_command() {
        let ctl = |args: &[&str]| serde_json::to_value(to_ctl(parse(args).cmd)).unwrap();
        assert_eq!(ctl(&["status"]), json!({ "cmd": "status" }));
        assert_eq!(ctl(&["user", "list"]), json!({ "cmd": "user_list" }));
        assert_eq!(
            ctl(&["user", "add", "alice", "--role", "admin", "--password", "pw-pw-pw-pw"]),
            json!({ "cmd": "user_add", "name": "alice", "role": "admin", "password": "pw-pw-pw-pw" })
        );
        assert_eq!(ctl(&["user", "add", "bob"])["role"], "viewer", "viewer unless told otherwise");
        assert!(parse_err(&["user", "add", "bob", "--role", "root"]), "only viewer or admin");
        assert_eq!(ctl(&["user", "del", "bob"]), json!({ "cmd": "user_del", "name": "bob" }));
        assert_eq!(ctl(&["user", "passwd", "bob"]), json!({ "cmd": "user_passwd", "name": "bob", "password": null }));
        assert_eq!(ctl(&["user", "role", "bob", "admin"]), json!({ "cmd": "user_role", "name": "bob", "role": "admin" }));
        assert_eq!(
            ctl(&["user", "groups", "bob", " Operators, ,Viewers "]),
            json!({ "cmd": "user_groups", "name": "bob", "groups": ["Operators", "Viewers"] }),
            "comma-separated, blanks dropped"
        );
        assert_eq!(ctl(&["user", "disable", "bob"]), json!({ "cmd": "user_enable", "name": "bob", "enabled": false }));
        assert_eq!(ctl(&["user", "enable", "bob"]), json!({ "cmd": "user_enable", "name": "bob", "enabled": true }));
        assert_eq!(ctl(&["user", "logout", "bob"]), json!({ "cmd": "sessions_revoke", "name": "bob" }));
        assert_eq!(ctl(&["totp", "status", "bob"]), json!({ "cmd": "totp_status", "name": "bob" }));
        assert_eq!(ctl(&["totp", "reset", "bob"]), json!({ "cmd": "totp_reset", "name": "bob" }));
        assert_eq!(ctl(&["device", "list"]), json!({ "cmd": "device_list" }));
        assert_eq!(ctl(&["device", "revoke", "7"]), json!({ "cmd": "device_revoke", "id": 7 }));
        let fw = |action: Value, port: Value, from: &str, note: &str| json!({ "cmd": "firewall", "action": action, "port": port, "from": from, "note": note });
        assert_eq!(ctl(&["firewall", "status"]), fw(json!(null), json!(null), "", ""));
        assert_eq!(ctl(&["firewall", "on", "--yes"]), fw(json!("on"), json!(null), "", ""));
        assert_eq!(ctl(&["firewall", "off"]), fw(json!("off"), json!(null), "", ""));
        assert_eq!(
            ctl(&["firewall", "allow", "8080/tcp", "--from", "10.0.0.0/8", "--note", "dev"]),
            fw(json!("allow"), json!("8080/tcp"), "10.0.0.0/8", "dev")
        );
        assert_eq!(ctl(&["firewall", "deny", "53/udp"]), fw(json!("deny"), json!("53/udp"), "", ""));
        for (sub, action) in [
            ("status", json!(null)),
            ("wake", json!("wake")),
            ("press", json!("press")),
            ("force-off", json!("force_off")),
            ("reset", json!("reset")),
            ("confirm-pins", json!("confirm_pins")),
        ] {
            assert_eq!(ctl(&["power", sub]), json!({ "cmd": "power", "action": action }), "power {sub}");
        }
        let radio = |wifi: Value, bluetooth: Value| json!({ "cmd": "radio", "wifi": wifi, "bluetooth": bluetooth });
        assert_eq!(ctl(&["radio", "status"]), radio(json!(null), json!(null)));
        for w in ["on", "hotspot", "off"] {
            assert_eq!(ctl(&["radio", "wifi", w]), radio(json!(w), json!(null)));
        }
        assert_eq!(ctl(&["radio", "bluetooth", "on"]), radio(json!(null), json!(true)));
        assert_eq!(ctl(&["radio", "bluetooth", "off"]), radio(json!(null), json!(false)));
        assert_eq!(ctl(&["kvm", "status"]), json!({ "cmd": "kvm", "test": false }));
        assert_eq!(ctl(&["kvm", "test"]), json!({ "cmd": "kvm", "test": true }));
        assert_eq!(ctl(&["kvm", "macros"]), json!({ "cmd": "kvm_macros", "name": null }));
        assert_eq!(ctl(&["kvm", "macros", "Login"]), json!({ "cmd": "kvm_macros", "name": "Login" }));
        assert_eq!(ctl(&["kvm", "macro-rm", "Login"]), json!({ "cmd": "kvm_macro_rm", "name": "Login" }));
        let d = crate::testtmp::dir("cli-macro");
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("login.txt");
        std::fs::write(&f, "Ctrl+Alt+Delete\nwait 500\ntype hello\n").unwrap();
        assert_eq!(
            ctl(&["kvm", "macro-set", "Login", f.to_str().unwrap()]),
            json!({ "cmd": "kvm_macro_set", "name": "Login", "script": "Ctrl+Alt+Delete\nwait 500\ntype hello\n" }),
            "the file is read on the caller's side"
        );
        let media = |insert: Value, eject: bool, cdrom: bool, ro: bool| json!({ "cmd": "kvm_media", "insert": insert, "eject": eject, "cdrom": cdrom, "read_only": ro });
        assert_eq!(ctl(&["kvm", "media"]), media(json!(null), false, false, true));
        assert_eq!(ctl(&["kvm", "media-eject"]), media(json!(null), true, false, true));
        assert_eq!(ctl(&["kvm", "media-insert", "Debian.ISO"]), media(json!("Debian.ISO"), false, true, true), "an .iso is a CD-ROM");
        assert_eq!(
            ctl(&["kvm", "media-insert", "big.iso", "--disk", "--writable"]),
            media(json!("big.iso"), false, false, false),
            "--disk overrides, and a disk may be writable"
        );
        assert_eq!(ctl(&["kvm", "media-insert", "a.img"]), media(json!("a.img"), false, false, true), "read-only unless asked");
        assert_eq!(ctl(&["kvm", "media-insert", "a.iso", "--writable"])["read_only"], true, "a CD-ROM is never writable");
        assert_eq!(ctl(&["pair", "bob"]), json!({ "cmd": "pair", "name": "bob" }));
        assert_eq!(ctl(&["login-code"]), json!({ "cmd": "login_code", "name": "" }));
        assert_eq!(ctl(&["login-code", "bob"]), json!({ "cmd": "login_code", "name": "bob" }));
        assert_eq!(ctl(&["audit", "verify"]), json!({ "cmd": "audit_verify" }));
        assert_eq!(ctl(&["audit", "list"]), json!({ "cmd": "audit_list", "limit": 50 }));
        assert_eq!(ctl(&["audit", "list", "--limit", "5"]), json!({ "cmd": "audit_list", "limit": 5 }));
        assert_eq!(ctl(&["logs"]), json!({ "cmd": "logs", "level": "info", "limit": 100, "q": "" }));
        assert_eq!(
            ctl(&["logs", "--level", "warn", "--limit", "3", "--grep", "wifi"]),
            json!({ "cmd": "logs", "level": "warn", "limit": 3, "q": "wifi" })
        );
        assert_eq!(ctl(&["flush"]), json!({ "cmd": "flush" }));
        assert_eq!(ctl(&["tools", "status"]), json!({ "cmd": "tools", "enable": null, "once": false }));
        assert_eq!(ctl(&["tools", "enable"]), json!({ "cmd": "tools", "enable": [], "once": false }));
        assert_eq!(ctl(&["tools", "enable", "fail2ban", "--once"]), json!({ "cmd": "tools", "enable": ["fail2ban"], "once": true }));
        assert_eq!(ctl(&["settings"]), json!({ "cmd": "settings_list" }));
        assert_eq!(ctl(&["settings", "list"]), json!({ "cmd": "settings_list" }));
        assert_eq!(ctl(&["settings", "set", "quality.auto", "0"]), json!({ "cmd": "setting_set", "key": "quality.auto", "value": "0" }));
        let _ = std::fs::remove_dir_all(d);
    }

    fn parse_err(args: &[&str]) -> bool {
        use clap::Parser;
        #[derive(Parser)]
        struct T {
            #[command(flatten)]
            a: AdminArgs,
        }
        T::try_parse_from(std::iter::once("admin").chain(args.iter().copied())).is_err()
    }

    #[test]
    fn the_radios_for_people() {
        let st = Ctl::Radio { wifi: None, bluetooth: None };
        let t = human(&st, &json!({ "wifi": "hotspot", "wifi_present": true, "bluetooth": false, "hotspot": true }), true);
        assert_eq!(t, "Wi-Fi:         only for the setup hotspot (the setup hotspot runs now)\nBluetooth:     off\n");
        let none = human(
            &st,
            &json!({ "wifi": "on", "wifi_present": false, "bluetooth": null,
            "bluetooth_unavailable": "this device has no Bluetooth", "hotspot": false }),
            true,
        );
        assert_eq!(none, "Wi-Fi:         this device has none\nBluetooth:     not available: this device has no Bluetooth\n");
    }

    #[test]
    fn status_for_people_running_and_stopped() {
        let d = json!({
            "name": "desk", "version": "1.0.14", "uptime_s": 90, "stream": { "input": "Streaming", "audio": "Off" },
            "video": { "width": 1280, "height": 720, "fps": 30, "bitrate_kbps": 2500 }, "viewers": 2,
            "storage": { "last_flush": 0, "flushes": 4 }, "fingerprint": "AB:CD",
            "users": 3, "admins": 1, "devices": 2, "audit": { "ok": true, "rows": 12 },
        });
        let t = human(&Ctl::Status, &d, true);
        for want in [
            "server      running",
            "name        desk  (v1.0.14)",
            "uptime      90 s",
            "input       Streaming",
            "video       1280x720 @ 30 fps, 2500 kbps",
            "audio       Off",
            "viewers     2",
            "last flush  1970-01-01 00:00:00  (4 flushes)",
            "tls         AB:CD",
            "users       3 (1 admins), 2 devices",
            "audit chain VERIFIED (12 rows)",
        ] {
            assert!(t.contains(want), "{want:?} missing in:\n{t}");
        }
        let stopped = human(&Ctl::Status, &json!({ "users": 1, "admins": 1, "devices": 0, "audit": { "ok": false, "rows": 3 } }), false);
        assert!(stopped.starts_with("server      stopped\nusers       1 (1 admins), 0 devices\n"), "{stopped}");
        assert!(stopped.contains("audit chain BROKEN (3 rows)"));
        assert!(!stopped.contains("uptime"), "only the running server knows that");
    }

    #[test]
    fn tables_of_users_devices_audit_and_logs() {
        let users = json!([
            { "id": 1, "username": "admin", "role": "admin", "totp_enabled": true, "disabled": false },
            { "id": 2, "username": "tv", "role": "viewer", "totp_enabled": false, "disabled": true },
        ]);
        let t = human(&Ctl::UserList, &users, false);
        let lines: Vec<&str> = t.lines().collect();
        assert!(lines[0].starts_with("  ID  USERNAME"), "{t}");
        assert!(lines[1].contains("admin") && lines[1].contains(" on ") && lines[1].ends_with("active"), "{t}");
        assert!(lines[2].contains("tv") && lines[2].contains(" off ") && lines[2].ends_with("disabled"), "{t}");
        let pw = human(
            &Ctl::UserAdd { name: "a".into(), role: "viewer".into(), password: None },
            &json!({ "username": "a", "password": "s3cret" }),
            false,
        );
        assert_eq!(pw, "user:     a\npassword: s3cret\n(shown once: store it safely)\n");
        let pw2 = human(&Ctl::UserPasswd { name: "a".into(), password: None }, &json!({ "username": "a", "password": "x" }), true);
        assert!(pw2.contains("password: x"));
        let devs = json!([
            { "id": 4, "username": "tv", "name": "living room", "platform": "linux", "last_seen": 0, "revoked": false },
            { "id": 5, "username": "tv", "name": "old phone", "platform": "android", "last_seen": null, "revoked": true },
        ]);
        let t = human(&Ctl::DeviceList, &devs, false);
        assert!(t.lines().nth(1).unwrap().contains("living room") && t.lines().nth(1).unwrap().contains("1970-01-01 00:00:00"), "{t}");
        assert!(t.lines().nth(2).unwrap().ends_with("revoked") && t.lines().nth(2).unwrap().contains(" - "), "{t}");
        // Audit rows and log lines come newest first and are printed oldest first.
        let audit = json!([
            { "ts": 2000, "actor": "cli(root)", "ip": "local", "action": "user.create", "target": "b", "result": "ok" },
            { "ts": 1000, "actor": "admin", "ip": "10.0.0.2", "action": "login", "target": "admin", "result": "ok" },
        ]);
        let t = human(&Ctl::AuditList { limit: 2 }, &audit, false);
        assert!(t.lines().next().unwrap().contains("login") && t.lines().next().unwrap().ends_with("admin -> ok"), "{t}");
        assert!(t.lines().nth(1).unwrap().contains("user.create") && t.lines().nth(1).unwrap().ends_with("b -> ok"), "{t}");
        let logs = json!([
            { "ts": 2000, "level": "warn", "source": "wifi", "message": "second" },
            { "ts": 1000, "level": "info", "source": "netd", "message": "first" },
        ]);
        let t = human(&Ctl::Logs { level: "info".into(), limit: 2, q: String::new() }, &logs, false);
        assert!(t.lines().next().unwrap().ends_with("first") && t.lines().nth(1).unwrap().ends_with("second"), "{t}");
        assert!(t.contains("warn  wifi"), "{t}");
        let set = human(&Ctl::SettingsList, &json!({ "audio.enabled": "0", "kvm.layout": null }), false);
        assert!(set.contains("audio.enabled            0\n") && set.contains("kvm.layout               -\n"), "{set}");
    }

    #[test]
    fn audit_verify_and_flush_results() {
        assert_eq!(human(&Ctl::AuditVerify, &json!({ "ok": true, "rows": 9 }), false), "audit chain VERIFIED (9 rows)\n");
        assert_eq!(
            human(&Ctl::AuditVerify, &json!({ "ok": false, "first_bad_id": 4 }), false),
            "audit chain BROKEN at row 4: the trail was modified!\n"
        );
        assert_eq!(human(&Ctl::Flush, &json!("Unchanged"), true), "database unchanged: nothing written\n");
        assert_eq!(human(&Ctl::Flush, &json!("NoFile"), true), "in-memory database (no file)\n");
        assert_eq!(
            human(&Ctl::Flush, &json!({ "Written": { "bytes": 4096, "sha256": "abc" } }), true),
            "flushed and verified: 4096 bytes, sha256 abc\n"
        );
        // Anything without a table of its own.
        assert_eq!(human(&Ctl::TotpReset { name: "a".into() }, &json!({ "totp_enabled": false }), false), "ok: {\"totp_enabled\":false}\n");
    }

    #[test]
    fn firewall_status_for_people() {
        let fw = Ctl::Firewall { action: None, port: None, from: String::new(), note: String::new() };
        assert_eq!(
            human(&fw, &json!({ "available": false, "done": null }), true),
            "firewall: the root helper is not running\n",
            "nothing else to say without the helper"
        );
        let d = json!({
            "done": "applied: undone in 60 s unless confirmed", "available": true, "enabled": true, "active": true,
            "backend": "nftables", "ssh_port": 22,
            "auto": [{ "port": 443, "proto": "tcp", "from": "", "note": "admin page" }],
            "custom": [{ "port": 53, "proto": "udp", "from": "192.168.1.0/24", "note": "dns" }],
            "other": ["ufw"],
        });
        let t = human(&fw, &d, true);
        assert!(t.starts_with("applied: undone in 60 s unless confirmed\nfirewall: on (nftables)\n"), "{t}");
        assert!(t.contains("22/tcp") && t.contains("SSH (always open)"), "{t}");
        assert!(t.contains("443/tcp") && t.contains("anyone") && t.contains("admin page (follows the feature)"), "{t}");
        assert!(t.contains("53/udp") && t.contains("192.168.1.0/24") && t.contains("dns (your rule)"), "{t}");
        assert!(t.ends_with("note: ufw is also running, and its rules also apply\n"), "{t}");
        for (enabled, active, want) in [
            (true, false, "on in the settings, but not in force yet"),
            (false, true, "off in the settings, still in force"),
            (false, false, "off"),
        ] {
            let t = human(&fw, &json!({ "available": true, "enabled": enabled, "active": active, "ssh_port": 0 }), true);
            assert_eq!(t, format!("firewall: {want} (no firewall tool installed)\n"));
        }
    }

    #[test]
    fn power_media_and_macros_for_people() {
        let d = json!({ "done": "pressed", "state": "on", "actions": [
            { "id": "wake", "label": "Wake-on-LAN", "available": true },
            { "id": "reset", "label": "Reset button", "available": false },
        ]});
        let t = human(&Ctl::Power { action: Some("press".into()) }, &d, true);
        assert!(t.starts_with("pressed\nsource: on\n"), "{t}");
        assert!(t.contains("wake") && t.contains("ready") && t.lines().last().unwrap().ends_with("not set up"), "{t}");
        assert_eq!(human(&Ctl::Power { action: None }, &json!({ "state": null }), true), "source: -\n");
        let t = human(
            &Ctl::Power { action: None },
            &json!({ "state": "unknown", "pins_paused": { "was": "Board A", "now": "Board B" } }),
            true,
        );
        assert!(t.contains("Board A") && t.contains("admin power confirm-pins"), "{t}");
        let media = Ctl::KvmMedia { insert: None, eject: false, cdrom: false, read_only: true };
        let t = human(
            &media,
            &json!({ "inserted": null, "dir": "/var/lib/tapkvm/media", "free_bytes": 5_000_000_000u64,
                     "images": [{ "name": "debian.iso", "size": 650_000_000 }] }),
            true,
        );
        assert!(t.starts_with("drive:  empty\nfolder: /var/lib/tapkvm/media (5000 MB free)\n"), "{t}");
        assert!(t.contains("650 MB  debian.iso"), "{t}");
        let t = human(
            &media,
            &json!({ "inserted": { "name": "a.iso", "cdrom": true, "read_only": true }, "note": "eject first", "dir": "/m" }),
            true,
        );
        assert!(t.starts_with("drive:  a.iso (CD-ROM, read-only)\nnote:   eject first\nfolder: /m (0 MB free)\n"), "{t}");
        let t = human(&media, &json!({ "inserted": { "name": "d.img", "cdrom": false, "read_only": false }, "dir": "/m" }), true);
        assert!(t.starts_with("drive:  d.img (disk, writable)"), "{t}");
        let m = Ctl::KvmMacros { name: None };
        assert_eq!(human(&m, &json!({ "macros": [] }), false), "no macros (add one: admin kvm macro-set NAME FILE)\n");
        assert_eq!(human(&m, &json!({ "macros": ["Login", "Reboot"] }), false), "Login\nReboot\n");
        let one = Ctl::KvmMacros { name: Some("Login".into()) };
        assert_eq!(human(&one, &json!({ "script": "type a" }), false), "type a\n", "a newline is added");
        assert_eq!(human(&one, &json!({ "script": "type a\n" }), false), "type a\n", "but not twice");
        assert_eq!(human(&Ctl::KvmMacroSet { name: "L".into(), script: String::new() }, &json!({}), false), "macro \"L\" saved\n");
        assert_eq!(human(&Ctl::KvmMacroRm { name: "L".into() }, &json!({}), false), "macro \"L\" deleted\n");
    }

    #[test]
    fn keyboard_and_mouse_status_for_people() {
        let serial = json!({
            "enabled": true, "adapter": "ch9329", "adapter_label": "CH9329 serial adapter", "serial_port": "/dev/ttyUSB0",
            "serial_baud": 9600, "mouse_mode": "absolute", "available": false, "note": "no answer",
            "adapter_info": { "ok": true, "description": "CH9329 v1.2", "usb_connected": false }, "ports": ["/dev/ttyUSB0", "/dev/ttyAMA0"],
        });
        let t = human(&Ctl::Kvm { test: true }, &serial, true);
        for want in [
            "remote keyboard/mouse: on\n",
            "device:  CH9329 serial adapter\n",
            "port:    /dev/ttyUSB0 at 9600 baud\n",
            "mouse:   absolute\n",
            "ready:   no (no answer)\n",
            "adapter: CH9329 v1.2. The source has not recognised it\n",
            "serial ports here: /dev/ttyUSB0, /dev/ttyAMA0\n",
        ] {
            assert!(t.contains(want), "{want:?} missing in:\n{t}");
        }
        // One-way wiring: ready, a note and what to do, and no word of an error (D201).
        let mut silent = serial.clone();
        silent["available"] = json!(true);
        silent["note"] = json!("Keyboard/mouse adapter not confirmed");
        silent["help"] = json!("Check two wires.");
        silent["adapter_info"] = json!({ "ok": false, "silent": true, "note": "No answer on /dev/ttyUSB0." });
        silent["port_warning"] = json!("/dev/ttyUSB0 is the USB port of a board.");
        let t = human(&Ctl::Kvm { test: true }, &silent, true);
        for want in [
            "ready:   yes (Keyboard/mouse adapter not confirmed)\n         Check two wires.\n",
            "adapter: No answer on /dev/ttyUSB0.\n",
            "warning: /dev/ttyUSB0 is the USB port of a board.\n",
        ] {
            assert!(t.contains(want), "{want:?} missing in:\n{t}");
        }
        // Which adapter fits, only where the board needs one and none answers.
        let mut advice = silent.clone();
        advice["adapter_advice"] = json!("Use a Pico.");
        advice["adapter_needed"] = json!(true);
        assert!(human(&Ctl::Kvm { test: true }, &advice, true).contains("adapters: Use a Pico.\n"));
        advice["adapter_info"] = json!({ "ok": true, "description": "TapKVM HID bridge", "usb_connected": true });
        assert!(!human(&Ctl::Kvm { test: true }, &advice, true).contains("adapters:"), "it answers: nothing to buy");
        advice["adapter_info"] = json!(null);
        advice["adapter_needed"] = json!(false);
        assert!(!human(&Ctl::Kvm { test: true }, &advice, true).contains("adapters:"), "the board has its own USB port");
        let mut no_port = serial.clone();
        no_port["serial_port"] = json!("");
        no_port["adapter_info"] = json!({ "ok": false, "error": "port busy" });
        no_port["ports"] = json!([]);
        let t = human(&Ctl::Kvm { test: false }, &no_port, true);
        assert!(t.contains("port:    (not chosen: admin config set kvm.serial_port=/dev/…) at 9600 baud"), "{t}");
        assert!(t.contains("adapter: port busy\n") && t.ends_with("serial ports here: none\n"), "{t}");
        let gadget = json!({ "enabled": false, "adapter": "gadget", "adapter_label": "USB gadget", "mouse_mode": "absolute",
                             "available": true, "adapter_info": {}, "usb_state": "configured" });
        let t = human(&Ctl::Kvm { test: true }, &gadget, true);
        assert!(t.contains("off (admin config set kvm.enabled=1)") && !t.contains("port:"), "{t}");
        assert!(t.contains("ready:   yes\n") && t.contains("USB:     configured\n"), "{t}");
        let t = human(&Ctl::Kvm { test: false }, &gadget, true);
        assert!(!t.contains("USB:"), "the USB state only with `test`");
        let mut recognised = serial;
        recognised["adapter_info"]["usb_connected"] = json!(true);
        assert!(human(&Ctl::Kvm { test: false }, &recognised, true).contains("The source has recognised it"));
    }

    #[test]
    fn pairing_code_and_tools_for_people() {
        let t = human(
            &Ctl::Pair { name: "tv".into() },
            &json!({ "username": "tv", "code": "123456", "uri": "tapkvm://pair?host=x&code=123456&fp=ab" }),
            true,
        );
        assert!(t.starts_with("pairing code for tv: 123456  (valid 10 minutes, single use)\n"), "{t}");
        assert!(t.lines().count() > 10 && t.contains('█'), "a QR code follows:\n{t}");
        let tools = Ctl::Tools { enable: None, once: false };
        let st = json!({ "tools": {
            "fail2ban": { "supported": true, "installed": true },
            "needrestart": { "supported": true, "installed": false },
            "apt-listbugs": { "supported": false },
        }});
        let t = human(&tools, &st, true);
        assert!(t.contains("fail2ban       installed\n"), "{t}");
        assert!(t.contains("needrestart    not installed\n"), "{t}");
        assert!(t.contains("apt-listbugs   not available on this system\n"), "{t}");
        let mut skipped = st.clone();
        skipped["skipped"] = json!("offered before");
        assert!(human(&tools, &skipped, true).ends_with("nothing scheduled: offered before\n"));
        let mut on = st.clone();
        on["enabled"] = json!(["needrestart", "libpam-tmpdir"]);
        on["unsupported"] = json!(["apt-listbugs"]);
        let t = human(&tools, &on, true);
        assert!(t.contains("scheduled: needrestart, libpam-tmpdir (installed in the background"), "{t}");
        assert!(t.ends_with("not available on this system: apt-listbugs\n"), "{t}");
        // What is already there is not announced as if it still had to come.
        let mut both = st.clone();
        both["enabled"] = json!(["fail2ban", "needrestart"]);
        let t = human(&tools, &both, true);
        assert!(t.contains("scheduled: needrestart (installed in the background"), "{t}");
        let mut there = st.clone();
        there["enabled"] = json!(["fail2ban"]);
        let t = human(&tools, &there, true);
        assert!(t.ends_with("nothing to install: all of them are there\n"), "{t}");
        let mut none = st;
        none["enabled"] = json!([]);
        none["unsupported"] = json!([]);
        assert!(human(&tools, &none, true).ends_with("nothing to install on this system\n"));
    }

    fn schema_rows() -> Value {
        json!([
            { "key": "audio.enabled", "value": "0", "default": "1", "kind": { "type": "bool" }, "help": "Sound", "security": false, "internal": false },
            { "key": "kvm.rel_step", "value": null, "default": "8", "kind": { "type": "int", "min": 1, "max": 127 }, "help": "Step", "security": false, "internal": false },
            { "key": "kvm.rel_scale", "value": null, "default": "", "kind": { "type": "float", "min": 0.1, "max": 10 }, "help": "Scale", "security": false, "internal": false },
            { "key": "kvm.mouse_mode", "value": "absolute", "default": "relative", "kind": { "type": "enum", "values": ["absolute", "relative"] }, "help": "Mouse", "security": false, "internal": false },
            { "key": "tls.cipher_order", "value": null, "default": "auto", "kind": { "type": "text" }, "help": "Ciphers", "security": true, "internal": false },
            { "key": "alerts.smtp_password", "value": "(set)", "default": "", "kind": { "type": "text" }, "help": "Password", "security": false, "internal": false },
            { "key": "clock.last_good", "value": "1700000000", "help": "Last trusted time", "internal": true },
        ])
    }

    #[test]
    fn config_show_marks_defaults_staged_and_read_only() {
        let staged = vec![("kvm.rel_step".to_string(), Some("4".to_string())), ("kvm.mouse_mode".to_string(), None)];
        let t = config_show_text(&schema_rows(), None, false, &staged);
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines[0], "audio.enabled='0'");
        assert_eq!(lines[1], "kvm.rel_step='8'   # default   # staged: 4");
        assert_eq!(lines[3], "kvm.mouse_mode='absolute'   # staged: reset to default");
        assert_eq!(lines[6], "clock.last_good='1700000000'   # read-only");
        assert_eq!(config_show_text(&schema_rows(), Some("kvm."), false, &[]).lines().count(), 3, "a prefix filters");
        let v = config_show_text(&schema_rows(), None, true, &[]);
        for want in [
            "    Sound: 1/0, default 1\n",
            "    Step: integer 1–127, default 8\n",
            "    Scale: number 0.1–10\n",
            "    Mouse: one of absolute|relative, default relative\n",
            "    Ciphers: text, default auto, security: root only\n",
            "    Last trusted time: kept by TapKVM\n",
        ] {
            assert!(v.contains(want), "{want:?} missing in:\n{v}");
        }
    }

    #[test]
    fn config_export_leaves_out_secrets_internal_keys_and_defaults() {
        let t = config_export_text(&schema_rows(), None, false);
        assert_eq!(t, "# tapkvm-server admin config import <this file>\naudio.enabled=0\nkvm.mouse_mode=absolute\n");
        let all = config_export_text(&schema_rows(), None, true);
        assert!(all.contains("kvm.rel_step=8\n") && all.contains("kvm.rel_scale=\n") && all.contains("tls.cipher_order=auto\n"), "{all}");
        assert!(!all.contains("smtp_password") && !all.contains("clock.last_good"), "{all}");
        assert_eq!(config_export_text(&schema_rows(), Some("audio."), true).lines().count(), 2);
    }

    #[test]
    fn system_updates_for_people() {
        let mut d = json!({
            "job": { "schedule": "monthly" }, "when": "the first Sunday of the month, 03:00 to 05:00", "next": 1_800_000_000,
            "refused": { "at": 1_800_000_000, "text": "a recording runs" },
            "helper": { "running": false, "run": { "id": 1_700_000_000, "status": "done", "step": "finish", "message": "2 packages updated",
                "changes": [{ "name": "openssl", "old": "3.5.1", "new": "3.5.2" }, { "name": "libx", "old": "1" }] } },
            "restart": { "mode": "ask", "countdown": null, "pending": { "reason": "a new kernel is installed", "blocked": "anna watches" },
                "checked": { "at": 1_700_000_000, "text": "all works" } },
        });
        let t = human(&Ctl::UpdatesStatus, &d, true);
        for want in [
            "schedule:  monthly (the first Sunday of the month, 03:00 to 05:00)\n",
            "next:      2027-01-15 08:00:00 UTC\n",
            "last run:  2023-11-14 22:13:20 UTC, done: 2 packages updated\n",
            "           openssl 3.5.1 -> 3.5.2\n           libx 1 -> -\n",
            "UTC, a recording runs\n",
            "waiting:   the device needs a restart: a new kernel is installed\n           not so far: anna watches\n",
            "after the restart: all works\n",
        ] {
            assert!(t.contains(want), "{want:?} missing in:\n{t}");
        }
        d["helper"] = json!({ "running": true, "run": { "id": 1, "step": "install" } });
        d["restart"]["countdown"] = json!(120);
        let t = human(&Ctl::UpdatesStatus, &d, true);
        assert!(t.contains("now:       runs, step install\n") && t.contains("it restarts in 120 s\n"), "{t}");
        d["helper"] = json!({ "unsupported": "no package manager", "running": false, "run": null });
        let t = human(&Ctl::UpdatesStatus, &d, true);
        assert!(t.starts_with("note:      no package manager\n") && t.contains("last run:  never\n"), "{t}");
        let log = human(&Ctl::UpdatesLog { id: None }, &json!({ "lines": ["a", "b"], "truncated": true }), true);
        assert_eq!(log, "(only the last lines)\na\nb\n");
    }

    #[test]
    fn update_status_and_terminal_policy_for_people() {
        let v = json!({
            "running_version": "1.0.14",
            "current": { "name": "1.0.14-a", "version": "1.0.14", "db_copy": true },
            "previous": { "name": "1.0.13-b", "version": "1.0.13" },
            "state": { "status": "done", "message": "updated", "from": "1.0.13", "to": "1.0.14", "log": "/var/log/u.log" },
            "keys": ["k1", "k2"],
        });
        let t = update_status_text(&v);
        assert_eq!(
            t,
            "running:  TapKVM 1.0.14\ncurrent   1.0.14-a (TapKVM 1.0.14, database copy kept)\nprevious  1.0.13-b (TapKVM 1.0.13)\n\
             last:     done: updated (1.0.13 → 1.0.14)\nlog:      /var/log/u.log\nkeys:     k1, k2\n"
        );
        assert_eq!(update_status_text(&json!({ "running_version": "1.0.14" })), "running:  TapKVM 1.0.14\nkeys:     \n");
        use crate::config::TerminalCfg;
        let off = TerminalCfg::default();
        assert_eq!(terminal_text(&off, false), "web terminal: not allowed");
        assert_eq!(terminal_text(&off, true), r#"{"allowed":false,"users":[]}"#);
        let any = TerminalCfg { allowed: true, users: vec![] };
        assert_eq!(terminal_text(&any, false), "web terminal: allowed, as any normal login account (not root)");
        let some = TerminalCfg { allowed: true, users: vec!["pi".into(), "root".into()] };
        assert_eq!(terminal_text(&some, false), "web terminal: allowed, as pi, root");
    }
}
