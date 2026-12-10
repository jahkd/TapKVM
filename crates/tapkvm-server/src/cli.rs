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
    /// Create a 6-digit pairing code (10 min) for a user's app. Needs the running server.
    Pair { username: String },
    /// One-time sign-in link for the admin page (10 min, single use, signs in
    /// elevated). Root over SSH only: for a lost password/authenticator, or to
    /// let a helper test without your password. Needs the running server.
    /// Development builds only (cargo feature `login-code`, off in production).
    LoginCode {
        #[arg(default_value = "admin")]
        username: String,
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
    /// Runtime settings stored in the database.
    Settings {
        #[command(subcommand)]
        cmd: Option<SettingsCmd>,
    },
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

fn to_ctl(c: AdminCmd) -> Ctl {
    match c {
        AdminCmd::Status => Ctl::Status,
        AdminCmd::User { cmd } => match cmd {
            UserCmd::List => Ctl::UserList,
            UserCmd::Add { username, role, password } => Ctl::UserAdd { name: username, role, password },
            UserCmd::Del { username } => Ctl::UserDel { name: username },
            UserCmd::Passwd { username, password } => Ctl::UserPasswd { name: username, password },
            UserCmd::Role { username, role } => Ctl::UserRole { name: username, role },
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
        AdminCmd::Pair { username } => Ctl::Pair { name: username },
        AdminCmd::LoginCode { username } => Ctl::LoginCode { name: username },
        AdminCmd::Audit { cmd } => match cmd {
            AuditCmd::Verify => Ctl::AuditVerify,
            AuditCmd::List { limit } => Ctl::AuditList { limit },
        },
        AdminCmd::Logs { level, limit, grep } => Ctl::Logs { level, limit, q: grep },
        AdminCmd::Flush => Ctl::Flush,
        AdminCmd::Settings { cmd } => match cmd {
            None | Some(SettingsCmd::List) => Ctl::SettingsList,
            Some(SettingsCmd::Set { key, value }) => Ctl::SettingSet { key, value },
        },
    }
}

pub async fn run(cfg: Config, args: AdminArgs) -> anyhow::Result<()> {
    let ctl = to_ctl(args.cmd);
    let sock = args.socket.unwrap_or_else(control::socket_path);
    let (data, live) = if args.offline {
        (None, false)
    } else {
        match control::send(&ctl, &sock).await? {
            Some(v) => (Some(v), true),
            None => (None, false),
        }
    };
    let data = match data {
        Some(d) => d,
        None => {
            if control::needs_server(&ctl) {
                // The socket is root-only (0700 folder), so a normal user can't even see it.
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
            if !args.json {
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
            );
            let v = control::execute(&db, None, ctl.clone()).await?;
            if mutating {
                db.flush()?;
            }
            v
        }
    };
    if args.json {
        println!("{}", serde_json::to_string_pretty(&data)?);
        return Ok(());
    }
    print_human(&ctl, &data, live);
    Ok(())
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
        Ctl::Flush => match d {
            Value::String(x) if x == "Unchanged" => println!("database unchanged — nothing written"),
            Value::String(x) if x == "NoFile" => println!("in-memory database (no file)"),
            other => println!("flushed and verified: {} bytes, sha256 {}", s(&other["Written"]["bytes"]), s(&other["Written"]["sha256"])),
        },
        _ => println!("ok: {}", d),
    }
}
