//! # tapkvm-server
//!
//! HDMI → Wi-Fi streaming server. One binary, several sub-commands:
//!
//! | command        | what it does                                                         |
//! |----------------|----------------------------------------------------------------------|
//! | `serve`        | streaming server + web GUI (runs as the unprivileged `tapkvm` user)|
//! | `netd`         | root helper: Wi-Fi watchdog, hotspot, SSH/users/files, backup, update |
//! | `init`         | create DB, TLS cert and the admin account (writes credentials file)  |
//! | `admin …`      | management CLI (users, TOTP reset, devices, audit, logs, flush, …)   |
//! | `edid`         | print the generated EDID (hex)                                       |
//! | `pipeline`     | print the GStreamer command lines this machine would use             |
//! | `fingerprint`  | print the TLS certificate fingerprint                                |
//!
//! Architecture overview: `docs/ARCHITECTURE.md`.

mod addrwatch;
mod alerts;
mod annexb;
mod api;
mod app;
mod audio;
mod audit_forward;
mod auth;
mod auto_update;
mod automations;
mod backup_crypt;
/// Tasks and alerts for the admin page's bell (D161).
pub mod bell;
mod board;
mod bounded_json;
mod boxid;
mod capabilities;
mod capabilities_sys;
mod cli;
mod clock;
mod compliance;
mod config;
mod config_schema;
mod console;
mod control;
mod db;
mod devices;
mod diagnose;
mod distro;
mod edid;
mod encoders;
mod events;
mod firewall;
mod fsprobe;
#[cfg(any(fuzzing, test))]
pub mod fuzz;
mod gpu;
mod ha;
mod ha_mqtt;
mod health;
mod httprange;
mod hub;
mod hwinfo;
mod hwprofile;
mod hwtrust;
mod input;
mod jobs;
#[cfg(unix)]
mod kernels;
mod kvm;
mod lists;
mod localname;
#[cfg(unix)]
mod localtime;
mod mdns;
mod mkv;
mod modules;
mod monitor;
mod mqtt;
mod netctl;
#[cfg(unix)]
mod netd;
#[cfg(unix)]
mod netd_admin;
#[cfg(unix)]
mod netd_compliance;
#[cfg(unix)]
mod netd_firewall;
mod netd_gpio;
#[cfg(unix)]
mod netd_hardening;
#[cfg(unix)]
mod netd_health;
mod netd_kvm;
#[cfg(unix)]
mod netd_lynis;
#[cfg(unix)]
mod netd_packages;
#[cfg(unix)]
mod netd_repair;
#[cfg(unix)]
mod netd_shares;
mod netd_term;
mod netd_time;
mod netd_tools;
#[cfg(unix)]
mod netd_tunnel;
#[cfg(unix)]
mod netd_usb;
mod ogg;
mod os_updates;
mod perm;
mod pipeline;
mod plain;
mod portal;
mod power;
/// What the root helper is doing in a long action, for the bell (D161).
mod progress;
mod quality;
mod recording;
mod restore_start;
mod restore_sync;
mod risk;
mod rtsp;
mod sdnotify;
mod secretbox;
mod selinux;
mod sessions_cfg;
mod settings_apply;
mod shares;
mod stats;
mod storage;
mod storage_locations;
mod stream;
mod sysinfo;
mod syslog;
#[cfg_attr(not(unix), allow(dead_code))]
mod system_updates;
mod terminal;
mod thermal;
mod timefix;
mod tls;
mod tls_server;
mod totp;
mod tune;
mod tunnel;
mod update;
mod update_github;
mod usb_storage;
mod v4l2;
mod viewer_builds;
mod viewer_stream;
mod web;
mod wifi_cap;
mod writable;
mod ws_send;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod testtmp;

use anyhow::Context;
use app::{App, Simulation};
use clap::{Parser, Subcommand};
use config::Config;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::{error, info, warn};
use tracing_subscriber::prelude::*;

#[derive(Parser)]
#[command(name = "tapkvm-server", version, about = "TapKVM HDMI-over-Wi-Fi streaming server", propagate_version = true)]
struct Cli {
    /// Configuration file.
    #[arg(short, long, global = true, env = "TAPKVM_CONFIG", default_value = "/etc/tapkvm/config.toml")]
    config: PathBuf,
    /// Override `server.data_dir`.
    #[arg(long, global = true, env = "TAPKVM_DATA_DIR")]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the streaming server and web GUI.
    Serve(ServeArgs),
    /// Root helper (Wi-Fi, hotspot, SSH keys, Linux users, files, backup, update).
    Netd,
    /// Update the system's packages. The root helper starts this as a unit (D197).
    #[command(hide = true)]
    SystemUpdatesRun,
    /// Initialise: database, TLS certificate, admin account.
    Init {
        /// Name of the admin account. Default: the one an earlier init created,
        /// else an existing admin, else a random six-character name (D83).
        #[arg(long)]
        admin_user: Option<String>,
        /// Where to write the generated admin credentials (mode 0600).
        #[arg(long, default_value = "/root/tapkvm-admin-credentials.txt")]
        credentials_file: PathBuf,
        /// Also write the hotspot password file. Prefer the environment variable:
        /// a command-line argument is visible in the process list.
        #[arg(long, env = "TAPKVM_HOTSPOT_PASSWORD", hide_env_values = true)]
        hotspot_password: Option<String>,
        /// Generate a new admin password even if the admin already exists.
        #[arg(long)]
        reset_admin: bool,
    },
    /// Management CLI: users, TOTP reset, devices, pairing, audit, logs, flush, settings.
    Admin(cli::AdminArgs),
    /// Print the TC358743 EDID as hex.
    Edid {
        #[arg(long, default_value = "1080p30")]
        profile: String,
    },
    /// Print the GStreamer pipelines this machine would run.
    Pipeline {
        #[arg(long)]
        backend: Option<String>,
        /// With the second, lighter stream, for each level where it helps.
        #[arg(long)]
        second_stream: bool,
    },
    /// Print the TLS certificate fingerprint (creating the certificate if needed).
    Fingerprint,
    /// The folders the server writes; `--install` (root) writes the systemd
    /// drop-in that lets the sandboxed service write them (D106).
    WritablePaths {
        #[arg(long)]
        install: bool,
    },
    /// Print `on` or `off`: is remote access (the Cloudflare tunnel) turned on in the saved
    /// settings? For the installer and the packages. It changes nothing (D159).
    RemoteAccess,
    /// Print the name to reach this box by: `<hostname>.<the router's domain>`,
    /// or `<hostname>.local` when the router advertises no domain.
    Name,
    /// Operating-system profiles (distros/ in the source tree): this system,
    /// all known ones, or shell variables for the installer.
    Os {
        /// `show` (default), `list`, `env`, or `runtime` (what this system provides: systemd, NetworkManager, GNU tar, SELinux/AppArmor).
        #[arg(default_value = "show")]
        what: String,
    },
    /// The hardware TapKVM detected (memory, CPU cores, system disk) and the
    /// storage settings recommended for it (D93); TPM, hardware clock and
    /// crypto instructions (D135). `forget rtc` clears the hardware clock's
    /// binding after it was removed on purpose (root).
    Hardware {
        /// `show` (default) or `forget`.
        #[arg(default_value = "show")]
        what: String,
        /// For `forget`: `rtc`.
        item: Option<String>,
    },
    /// Wipe the database, the secrets and the hardware bindings (TPM, clock)
    /// so the device starts again for the hardware it has now (D135). Root,
    /// with the server stopped; then run `init`. Backups are kept.
    FactoryReset {
        #[arg(long)]
        yes: bool,
    },
    /// Board profiles (boards/ in the source tree): which one this machine is,
    /// all known ones, shell variables for the installer, or the board saved
    /// in config.toml.
    Board {
        /// `show` (this machine, default), `list` (all), `env` (KEY=value for
        /// scripts), `set` (save a board in config.toml; root), or
        /// `boot-config` (the profile's overlays in the boot loader's file:
        /// what would change, or with --apply write it; root).
        #[arg(default_value = "show")]
        what: String,
        /// For `set`: `vendor/board`, or `auto` to detect again.
        value: Option<String>,
        /// Use this profile instead of the one in use (`vendor/board`).
        #[arg(long)]
        id: Option<String>,
        /// For `boot-config`: write the file (a copy is kept as <file>.tapkvm-bak).
        #[arg(long)]
        apply: bool,
        /// For `boot-config`: the file (default: where the board's boot loader keeps it).
        #[arg(long)]
        file: Option<std::path::PathBuf>,
        /// For `boot-config` on a Raspberry Pi 5: the HDMI bridge's CSI connector.
        #[arg(long, default_value = "cam1")]
        csi_port: String,
        /// For `boot-config`: leave the USB data port a host port (no gadget overlay).
        #[arg(long)]
        no_usb_gadget: bool,
        /// For `boot-config`: give the header's serial port to a keyboard/mouse adapter
        /// (the serial console and, on a Pi, Bluetooth go off).
        #[arg(long)]
        serial_adapter: bool,
    },
}

#[derive(clap::Args)]
struct ServeArgs {
    /// Override video.backend (auto|tc358743|uvc|avf|mf|test).
    #[arg(long, env = "TAPKVM_BACKEND")]
    backend: Option<String>,
    #[arg(long, env = "TAPKVM_HTTPS_PORT")]
    https_port: Option<u16>,
    /// 0 disables the HTTP listener.
    #[arg(long, env = "TAPKVM_HTTP_PORT")]
    http_port: Option<u16>,
    /// Disable the netd helper (no Wi-Fi/system management).
    #[arg(long)]
    no_netd: bool,
    /// Fault injection: "PERIOD:DURATION" seconds of simulated HDMI signal loss.
    #[cfg(feature = "dev-tools")]
    #[arg(long, value_name = "PERIOD:DUR")]
    simulate_input_drop: Option<String>,
    /// Fault injection: "PERIOD:DURATION" seconds where frames stop but the pipeline lives.
    #[cfg(feature = "dev-tools")]
    #[arg(long, value_name = "PERIOD:DUR")]
    simulate_stall: Option<String>,
    /// Fault injection: toggle audio availability every N seconds (I2S plug/unplug).
    #[cfg(feature = "dev-tools")]
    #[arg(long, value_name = "SECS")]
    simulate_audio_toggle: Option<u64>,
    /// Fault injection: limit total send rate (kbit/s) to emulate a weak Wi-Fi uplink.
    #[cfg(feature = "dev-tools")]
    #[arg(long, value_name = "KBPS")]
    simulate_uplink_kbps: Option<u32>,
    /// DEVELOPMENT ONLY: also serve the GUI/API over plain HTTP on 127.0.0.1:<PORT>.
    #[cfg(feature = "dev-tools")]
    #[arg(long, value_name = "PORT")]
    dev_http_port: Option<u16>,
    /// Fault injection: every folder outside memory counts as on a system disk
    /// that wears out (the accepted-risk question for recordings, D142).
    #[cfg(feature = "dev-tools")]
    #[arg(long)]
    simulate_disk_wear: bool,
}

#[cfg(feature = "dev-tools")]
fn parse_window(s: &Option<String>) -> anyhow::Result<Option<(Duration, Duration)>> {
    let Some(s) = s else { return Ok(None) };
    let (p, d) = s.split_once(':').context("expected PERIOD:DURATION")?;
    let (p, d): (f64, f64) = (p.parse()?, d.parse()?);
    anyhow::ensure!(p > d && d > 0.0, "need PERIOD > DURATION > 0");
    Ok(Some((Duration::from_secs_f64(p), Duration::from_secs_f64(d))))
}

/// Does this setting say "find it yourself"?
fn is_auto(setting: &str) -> bool {
    matches!(setting.trim(), "" | "auto")
}

fn load_config(cli: &Cli) -> anyhow::Result<Config> {
    let mut cfg = Config::load(&cli.config)?;
    if let Some(d) = &cli.data_dir {
        cfg.server.data_dir = d.clone();
    }
    if let Ok(s) = std::env::var("TAPKVM_NETD_SOCKET") {
        cfg.network.netd_socket = s;
    }
    // D134: the Wi-Fi interface this machine really has.
    let iface = config::resolve_wifi_iface(&cfg.network.wifi_iface, std::path::Path::new("/sys/class/net"));
    if iface != cfg.network.wifi_iface {
        // "auto" is a search and no fault: each command would show it.
        if !is_auto(&cfg.network.wifi_iface) {
            eprintln!("tapkvm: Wi-Fi interface {:?} not found, using {iface}", cfg.network.wifi_iface);
        }
        cfg.network.wifi_iface = iface;
    }
    // D134: the capture node this machine really has ("auto", or a codec node).
    #[cfg(target_os = "linux")]
    {
        let dev = crate::v4l2::resolve_device(&cfg.video.device, std::path::Path::new("/sys/class/video4linux"));
        if dev != cfg.video.device {
            if !is_auto(&cfg.video.device) {
                eprintln!("tapkvm: capture device {:?} -> {dev}", cfg.video.device);
            }
            cfg.video.device = dev;
        }
    }
    Ok(cfg)
}

/// The program (`src/main.rs` only calls this). The server is a library so
/// the fuzz targets (fuzz/) can reach its parsers.
pub fn main_entry() -> anyhow::Result<()> {
    let cli = Cli::parse();
    config::set_config_path(&cli.config);
    let _ = tapkvm_reach::tls::provider().install_default();
    // Two workers are plenty, and keep memory low on a 512 MB Pi Zero W.
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    rt.block_on(async_main(cli))
}

async fn async_main(cli: Cli) -> anyhow::Result<()> {
    let cfg = load_config(&cli)?;
    if needs_root(&cli.cmd) {
        root_check(config::is_root(), cfg!(debug_assertions) || cfg!(feature = "dev-tools"))?;
    }
    let made = change_made(&cli.cmd);
    let trail = made.is_some().then(|| cfg.clone());
    let r = run_command(cfg, cli.cmd).await;
    if let (Some(cfg), Some((action, mut target))) = (trail, made) {
        if r.is_ok() {
            cli::record(&cfg, action, &target).await;
        } else if r.as_ref().is_err_and(|e| e.downcast_ref::<PartlyWritten>().is_some()) {
            target.push_str(" (not completed)");
            cli::record(&cfg, action, target.trim_start()).await;
        }
    }
    r
}

/// The audit entry of a command that changes the box without the database (D188).
fn change_made(c: &Cmd) -> Option<(&'static str, String)> {
    match c {
        Cmd::Hardware { what, item } if what == "forget" => Some(("hardware.forgotten", item.clone().unwrap_or_default())),
        Cmd::Board { what, value, .. } if what == "set" => Some(("system.board", value.clone().unwrap_or_default())),
        Cmd::Board { apply: true, id, serial_adapter, .. } => {
            let adapter = serial_adapter.then(|| "serial adapter (serial console and Bluetooth off)".to_string());
            Some(("system.boot_config", id.iter().cloned().chain(adapter).collect::<Vec<_>>().join(": ")))
        }
        Cmd::WritablePaths { install: true } => Some(("system.writable_paths", String::new())),
        _ => None,
    }
}

async fn run_command(cfg: Config, cmd: Cmd) -> anyhow::Result<()> {
    match cmd {
        Cmd::Serve(a) => {
            // Only the service seals the device key to the TPM (D140).
            crate::hwtrust::allow_binding();
            let mut cfg = cfg;
            if let Some(b) = a.backend {
                cfg.video.backend = b;
            }
            if let Some(p) = a.https_port {
                cfg.server.https_port = p;
            }
            if let Some(p) = a.http_port {
                cfg.server.http_port = p;
            }
            if a.no_netd {
                cfg.network.netd_socket.clear();
            }
            #[cfg(feature = "dev-tools")]
            if a.simulate_disk_wear {
                warn!("SIMULATION: every folder outside memory counts as on a disk that wears out");
                recording::simulate_disk_wear();
            }
            #[cfg(feature = "dev-tools")]
            let (sim, uplink, dev_http) = (
                Simulation {
                    input_drop: parse_window(&a.simulate_input_drop)?,
                    stall: parse_window(&a.simulate_stall)?,
                    audio_toggle: a.simulate_audio_toggle.map(Duration::from_secs),
                    started: Some(Instant::now()),
                },
                a.simulate_uplink_kbps,
                a.dev_http_port,
            );
            // D142: production builds have no fault injection and no plain HTTP.
            #[cfg(not(feature = "dev-tools"))]
            let (sim, uplink, dev_http) = (Simulation::default(), None, None);
            serve(cfg, sim, uplink, dev_http).await
        }
        Cmd::Netd => {
            init_plain_logging(&cfg);
            // The root helper manages a Linux system (Wi-Fi, mounts, users, …).
            #[cfg(unix)]
            {
                netd::run(cfg).await
            }
            #[cfg(not(unix))]
            {
                drop(cfg);
                anyhow::bail!("the system helper (netd) runs on Linux only")
            }
        }
        Cmd::SystemUpdatesRun => {
            #[cfg(unix)]
            {
                netd_packages::main().await
            }
            #[cfg(not(unix))]
            {
                anyhow::bail!("system updates run on Linux only")
            }
        }
        Cmd::Init { admin_user, credentials_file, hotspot_password, reset_admin } => {
            init(cfg, admin_user.as_deref(), &credentials_file, hotspot_password, reset_admin).await
        }
        Cmd::Admin(a) => cli::run(cfg, a).await,
        Cmd::Edid { profile } => {
            let p = edid::EdidProfile::parse(&profile).context("profile must be 1080p30, 1080p25, 1080p24, 720p60 or 720p50")?;
            print!("{}", edid::to_hex(&edid::generate(p)));
            Ok(())
        }
        Cmd::Pipeline { backend, second_stream } => print_pipelines(cfg, backend, second_stream).await,
        Cmd::WritablePaths { install } => writable::command(&cfg, install),
        Cmd::Fingerprint => {
            let t = tls::ensure(&cfg.server.data_dir, &config::hostname())?;
            println!("{}", tls::pretty(&t.fingerprint));
            Ok(())
        }
        Cmd::Os { what } => {
            let f = distro::Facts::read();
            let os = distro::detect(&f);
            match what.as_str() {
                "list" => {
                    for x in distro::all() {
                        println!(
                            "{:<10} {:<16} {:<13} {}",
                            x.id,
                            x.status,
                            if x.supported { "supported" } else { "not supported" },
                            x.name
                        );
                    }
                }
                "env" => print!("{}", distro::env(&f, os)),
                "runtime" => {
                    let r = distro::runtime::here();
                    let yn = |b: bool| if b { "yes" } else { "no" };
                    println!(
                        "systemd={} network_manager={} gnu_tar={} mac={} restorecon={}",
                        yn(r.systemd),
                        yn(r.network_manager),
                        yn(r.gnu_tar),
                        r.mac,
                        yn(r.restorecon)
                    );
                    for p in distro::runtime::problems(&r) {
                        println!("- {p}");
                    }
                }
                "show" => match os {
                    Some(o) => print!("{}", toml::to_string_pretty(o)?),
                    None => anyhow::bail!("{} (ID={}) has no profile in distros/", f.pretty_name, f.id),
                },
                other => anyhow::bail!("os {other}: use show, list, env or runtime"),
            }
            Ok(())
        }
        Cmd::Hardware { what, item } if what == "forget" => {
            println!("{}", hwtrust::forget(&cfg.server.data_dir, item.as_deref().unwrap_or(""))?);
            Ok(())
        }
        Cmd::FactoryReset { yes } => {
            anyhow::ensure!(
                yes,
                "this deletes every account, setting, authenticator, the TPM/clock bindings and the TLS certificate of this device. Add --yes to continue"
            );
            let _lock = db::DataLock::try_acquire(&cfg.server.data_dir)?
                .ok_or_else(|| anyhow::anyhow!("tapkvm-server is running. Stop it first: sudo systemctl stop tapkvm-server"))?;
            // The tunnel of the last owner goes too (D159). First: a reset that cannot stop it changes nothing.
            if let Some(line) = netd_tunnel::remove().await? {
                println!("{line}");
            }
            // D140: recorded, exported and forwarded before anything goes.
            let path = cfg.db_path();
            let record = hwtrust::record_factory_reset(&path, &cfg.server.data_dir, db::unix_now());
            for line in control::as_person(control::person().as_deref(), record).await {
                println!("{line}");
            }
            let removed = hwtrust::factory_reset(&cfg.server.data_dir)?;
            println!(
                "removed from {}: {}",
                cfg.server.data_dir.display(),
                if removed.is_empty() { "nothing".into() } else { removed.join(", ") }
            );
            println!(
                "The certificate is new at the next start. Each app and browser shows a warning once: compare the fingerprint, then accept it"
            );
            println!("next: sudo tapkvm-server init   (new admin account and credentials), then sudo systemctl start tapkvm-server");
            Ok(())
        }
        Cmd::Hardware { .. } => {
            let t = hwtrust::tpm::detect_here();
            println!(
                "TPM: {}",
                t.map(|t| format!("{} {} (TPM {}.x)", t.name, t.device.display(), t.version_major)).unwrap_or_else(|| "none".into())
            );
            for r in hwtrust::rtc::list_here() {
                println!(
                    "hardware clock: {} {} {}",
                    r.device,
                    r.name,
                    r.since_epoch.map(|t| t.to_string()).unwrap_or_else(|| "unreadable".into())
                );
            }
            let c = hwtrust::hw_crypto();
            println!("crypto instructions ({}): AES {}, SHA {}, carry-less multiply {}", c.arch, c.aes, c.sha, c.pmull);
            let hw = hwprofile::current();
            println!("{}", hw.summary());
            println!("recommended storage settings:\n{}", toml::to_string_pretty(&hwprofile::recommend(hw))?);
            for r in hwprofile::reasons(hw) {
                println!("- {r}");
            }
            Ok(())
        }
        Cmd::RemoteAccess => {
            let v = db::setting_in_file(&cfg.db_path(), tunnel::KEY_ENABLED)?;
            println!("{}", if matches!(v.as_deref(), Some("1" | "true")) { "on" } else { "off" });
            Ok(())
        }
        Cmd::Name => {
            println!("{}", localname::fqdn(&config::hostname()));
            Ok(())
        }
        Cmd::Board { what, value, id, apply, file, csi_port, no_usb_gadget, serial_adapter } => {
            if what == "set" {
                // Audit C1: the installer and every service read the same choice.
                let v = value.context("board set: name a profile (`vendor/board`) or `auto`")?;
                let path = config::config_path_or_default();
                let text = match std::fs::read_to_string(&path) {
                    Ok(t) => t,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
                };
                config::write_root_file(&path, &board::with_board_id(&text, &v)?)?;
                println!("board: {v} saved in {} ([board] id). Restart tapkvm and tapkvm-netd to use it", path.display());
                return Ok(());
            }
            let (b, how) = match &id {
                Some(i) => (
                    board::by_id(i).with_context(|| format!("no board profile {i}. See `tapkvm-server board list`"))?,
                    board::Chosen::Environment,
                ),
                None => board::current_with_source(),
            };
            if what == "boot-config" {
                anyhow::ensure!(
                    !serial_adapter || !b.serial.boot.is_empty(),
                    "{}: TapKVM cannot set up the serial port of this board. {}",
                    b.name,
                    b.serial.note
                );
                let serial = if serial_adapter { b.serial.boot.clone() } else { vec![] };
                let o = board::bootcfg::Options { csi_port, usb_gadget: !no_usb_gadget, serial };
                println!("{}", board_boot_config(b, apply, file, o)?);
                return Ok(());
            }
            match what.as_str() {
                "list" => {
                    for x in board::all() {
                        println!("{:<24} {:<9} {}", x.id, x.status, x.name);
                    }
                }
                "env" => println!("{}TAPKVM_BOARD_CHOSEN='{}'", board::env(b), how.as_str()),
                "show" => print!(
                    "# chosen by: {} (TAPKVM_BOARD, then [board] id in config.toml, then detection)\n{}",
                    how.as_str(),
                    toml::to_string_pretty(b)?
                ),
                other => anyhow::bail!("board {other}: use show, list, env, set or boot-config"),
            }
            Ok(())
        }
    }
}

/// Commands that change the box: root only (D188). `admin` has its own rule (`control::root_only`).
fn needs_root(c: &Cmd) -> bool {
    match c {
        Cmd::Init { .. } | Cmd::FactoryReset { .. } | Cmd::SystemUpdatesRun => true,
        Cmd::Hardware { what, .. } => what == "forget",
        Cmd::Board { what, apply, .. } => what == "set" || *apply,
        Cmd::WritablePaths { install } => *install,
        _ => false,
    }
}

/// Does `c` need root, by the rule of its kind?
#[cfg(test)]
pub(crate) fn root_command(c: Cmd) -> bool {
    match c {
        Cmd::Admin(a) => cli::root_command(a),
        c => needs_root(&c),
    }
}

/// `board boot-config` changed one of its two files, then failed.
#[derive(Debug)]
struct PartlyWritten;
impl std::fmt::Display for PartlyWritten {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the boot settings changed only in part")
    }
}

fn root_check(root: bool, dev: bool) -> anyhow::Result<()> {
    anyhow::ensure!(root || dev, "this command changes the box: run it with sudo");
    Ok(())
}

/// `board boot-config` (audit C2): the board's boot settings, as a dry run
/// or written. The last line is `reboot: yes|no` for the installer.
fn board_boot_config(
    b: &board::Board,
    apply: bool,
    file: Option<std::path::PathBuf>,
    o: board::bootcfg::Options,
) -> anyhow::Result<String> {
    let m = b.install.boot_config.as_str();
    if m == "none" {
        return Ok(format!("{}: no boot settings TapKVM manages (boot_config = none)\nreboot: no", b.name));
    }
    let path = match file {
        Some(f) => f,
        None => board::bootcfg::default_paths(m)
            .iter()
            .map(std::path::PathBuf::from)
            .find(|p| p.is_file())
            .with_context(|| format!("no boot file for {m} found (looked in {})", board::bootcfg::default_paths(m).join(", ")))?,
    };
    let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
    let out = board::bootcfg::apply(&b.install, &o, &text)?;
    let mut said: Vec<String> = out.notes.iter().map(|n| format!("{}: {n}", path.display())).collect();
    // The adapter's port: the console of the kernel leaves it.
    let cmdline = path.with_file_name(board::bootcfg::cmdline_file(&text));
    let console = match (!o.serial.is_empty()).then(|| std::fs::read_to_string(&cmdline)) {
        Some(Ok(t)) => board::bootcfg::without_serial_console(&t),
        Some(Err(e)) => {
            said.push(format!("{}: could not be read ({e}). Remove a console= on the serial port by hand", cmdline.display()));
            None
        }
        None => None,
    };
    if out.changes.is_empty() && console.is_none() {
        said.push(format!("{}: up to date\nreboot: no", path.display()));
        return Ok(said.join("\n"));
    }
    let dry = if apply { "" } else { "(dry run) " };
    said.extend(out.changes.iter().map(|c| format!("{}: {dry}{c}", path.display())));
    if console.is_some() {
        said.push(format!("{}: {dry}removed the serial console", cmdline.display()));
    }
    if apply {
        if !out.changes.is_empty() {
            write_boot_file(&path, &out.text)?;
        }
        if let Some(c) = console {
            let r = write_boot_file(&cmdline, &c);
            if out.changes.is_empty() { r? } else { r.context(PartlyWritten)? }
        }
        said.push("reboot: yes".into());
    } else {
        said.push("reboot: no (dry run, --apply writes it)".into());
    }
    Ok(said.join("\n"))
}

/// Write a boot file in one step. The first time, a copy is kept as `<file>.tapkvm-bak`.
/// All of it is on the card before the name changes: with an empty file the board does not start.
fn write_boot_file(path: &std::path::Path, text: &str) -> anyhow::Result<()> {
    let bak = std::path::PathBuf::from(format!("{}.tapkvm-bak", path.display()));
    if !bak.exists() {
        // Under another name until it is complete: a later run takes a file with this name for good.
        let new = bak.with_extension("tapkvm-new");
        std::fs::copy(path, &new)
            .and_then(|_| std::fs::File::open(&new)?.sync_all())
            .and_then(|()| std::fs::rename(&new, &bak))
            .inspect_err(|_| drop(std::fs::remove_file(&new)))
            .with_context(|| format!("cannot keep a copy as {}", bak.display()))?;
        println!("backup: {}", bak.display());
    }
    let tmp = path.with_extension(format!("tapkvm-tmp{}", std::process::id()));
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        std::io::Write::write_all(&mut f, text.as_bytes())?;
        f.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("cannot write {}", path.display()));
    }
    if let Ok(meta) = std::fs::metadata(path) {
        std::fs::set_permissions(&tmp, meta.permissions())?;
    }
    std::fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
    if let Some(folder) = path.parent() {
        let _ = std::fs::File::open(folder).and_then(|f| f.sync_all());
    }
    Ok(())
}

async fn print_pipelines(mut cfg: Config, backend: Option<String>, second_stream: bool) -> anyhow::Result<()> {
    if let Some(b) = backend {
        cfg.video.backend = b;
    }
    let b = pipeline::detect_backend(&cfg).await;
    let encoders = encoders::Encoders::real();
    let chosen = encoders.choose(&cfg).await;
    let e = chosen.encoder;
    println!("# backend {}, encoder {}", b.as_str(), e.as_str());
    match &chosen.va_driver {
        Some(d) => println!("# with {}={d}", pipeline::VA_DRIVER_VAR),
        None if std::env::var_os(pipeline::VA_DRIVER_VAR).is_some() => println!("# without {}", pipeline::VA_DRIVER_VAR),
        None => {}
    }
    if pipeline::no_device(&cfg, b) {
        println!("# no capture device ({}): the server waits for one", cfg.video.device);
        return Ok(());
    }
    // As the supervisor does it (input.rs), but with the mode of the config file: the
    // choice of the admin page (`video.card_mode`) is in the database.
    let v = &cfg.video;
    let card = if b == pipeline::Backend::Uvc { v4l2::read_card_mode(&v.device, v.width, v.height, v.fps).await } else { None };
    let timings = if b.uses_dv_timings() { v4l2::query_dv_timings(&v.device).await.ok().flatten() } else { None };
    let src = match timings {
        Some(t) => quality::SourceMode { width: t.width, height: t.height, fps: t.fps },
        None => input::card_source((v.width, v.height, v.fps), card),
    };
    let (pixel_format, colorimetry) = input::capture_formats(b, &v.device, card).await;
    let profile = edid::EdidProfile::parse(&v.edid_profile).unwrap_or(edid::EdidProfile::P1080p30);
    // The speed that the server measured on a PC is in the database too.
    let rates = encoders.limit(b).auto;
    let ladder = quality::board_ladder(src, input::fps_cap_1080(b, e, profile), false, &rates);
    let light = pipeline::second::light_of(&ladder);
    for (i, l) in ladder.iter().enumerate() {
        let p = pipeline::VideoParams {
            backend: b,
            encoder: e,
            element: Some(chosen.element.clone()),
            va_rate: chosen.va_rate,
            device: cfg.video.device.clone(),
            src,
            level: *l,
            keyframe_interval_s: cfg.video.keyframe_interval_s,
            zero_copy: cfg.video.zero_copy && e == pipeline::Encoder::V4l2 && crate::v4l2::pi_codec(),
            pixel_format,
            colorimetry,
            test_overlay: pipeline::element_exists(&cfg, "timeoverlay").await,
            pi_codec: crate::v4l2::pi_codec(),
            milli: card.and_then(|m| m.milli),
            light: Some(light).filter(|light| second_stream && pipeline::second::helps(*l, *light)),
            pc: encoders.is_pc(),
        };
        println!(
            "\n# level {i}: {}x{}@{} {} kbps\n{}",
            l.width,
            l.height,
            l.fps,
            l.bitrate_kbps,
            pipeline::command_line(&cfg, &pipeline::video_args(&p))
        );
    }
    let a = audio::resolve_source(&cfg, b, &cfg.video.device);
    match a {
        Some(a) => println!("\n# audio\n{}", pipeline::command_line(&cfg, &pipeline::audio_args(&a, cfg.audio.bitrate))),
        None => println!("\n# audio: no sound card of the capture device found"),
    }
    Ok(())
}

fn init_plain_logging(cfg: &Config) {
    let filter =
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&cfg.logging.filter));
    let _ = tracing_subscriber::registry().with(filter).with(tracing_subscriber::fmt::layer().with_target(false)).try_init();
}

fn write_private(path: &std::path::Path, text: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path).with_context(|| format!("writing {}", path.display()))?.write_all(text.as_bytes())?;
    Ok(())
}

async fn init(
    cfg: Config,
    admin_user: Option<&str>,
    cred_file: &std::path::Path,
    hotspot_pw: Option<String>,
    reset: bool,
) -> anyhow::Result<()> {
    std::fs::create_dir_all(&cfg.server.data_dir)?;
    let _lock = db::DataLock::try_acquire(&cfg.server.data_dir)?.ok_or_else(|| {
        anyhow::anyhow!("tapkvm-server is running. Stop it first (systemctl stop tapkvm-server) or use `tapkvm-server admin`")
    })?;
    let db = db::Db::open(&cfg.db_path())?;
    let who = control::as_person(control::person().as_deref(), async { control::actor() }).await;
    let host = config::hostname();
    let t = tls::ensure(&cfg.server.data_dir, &host)?;
    // Which account: the one named; else the one an earlier init made; else an
    // admin that exists (installs from before D83); else a new random name.
    // Without a user manager a disabled account is no help: it stays disabled.
    let named = admin_user;
    let managers = db.count_admins()? > 0;
    let usable = |u: &db::User| reset || managers || !u.disabled;
    let admin_user: String = match admin_user {
        Some(n) => n.to_string(),
        None => match db.setting(auth::INIT_USER_KEY)?.filter(|n| db.user_by_name(n).ok().flatten().is_some_and(|u| usable(&u))) {
            Some(n) => n,
            None => match db.list_users()?.into_iter().find(|u| u.role == "admin" && usable(u)) {
                Some(u) => u.username,
                None => auth::generate_username(),
            },
        },
    };
    let admin_user = admin_user.as_str();
    // An update runs this too: it does not undo what an administrator changed.
    let untouched = named.is_none() && !reset && managers;
    anyhow::ensure!(auth::valid_username(admin_user), "invalid admin username");
    // Remember which account and password init generated (security check
    // "first admin password was changed").
    let remember = |hash: &str| -> anyhow::Result<()> {
        db.set_setting_quiet(auth::INIT_USER_KEY, admin_user)?;
        db.set_setting_quiet(auth::INIT_PW_KEY, &auth::password_mark(hash))?;
        Ok(())
    };
    let password = match db.user_by_name(admin_user)? {
        u if untouched && u.as_ref().is_none_or(|u| u.role != "admin" || u.disabled) => {
            println!("this device has an administrator: no account was changed (use --reset-admin for a new password)");
            None
        }
        Some(u) if !reset => {
            println!("admin '{admin_user}' already exists (use --reset-admin to generate a new password)");
            if !untouched && u.role != "admin" {
                db.set_role(u.id, "admin")?;
                db.audit(&who, control::IP, "user.role", &format!("{admin_user} -> admin"), "ok")?;
            }
            None
        }
        Some(u) => {
            let pw = auth::generate_password_for(admin_user, 16);
            let hash = auth::hash_password(&pw)?;
            db.set_password(u.id, &hash)?;
            remember(&hash)?;
            db.set_role(u.id, "admin")?;
            db.set_disabled(u.id, false)?;
            db.delete_user_sessions(u.id)?;
            db.audit(&who, control::IP, "init.reset_admin", admin_user, "ok")?;
            Some(pw)
        }
        None => {
            let pw = auth::generate_password_for(admin_user, 16);
            let hash = auth::hash_password(&pw)?;
            db.create_user(admin_user, &hash, "admin", "created by init")?;
            remember(&hash)?;
            db.audit(&who, control::IP, "init.create_admin", admin_user, "ok")?;
            Some(pw)
        }
    };
    db.flush()?;
    let port = localname::port_part(cfg.server.https_port);
    // The router's domain if it advertises one, else mDNS (.local): localname.rs.
    let name = localname::fqdn(&host);
    if let Some(pw) = &password {
        let text = format!(
            "# TapKVM admin credentials (generated by `tapkvm-server init`). Keep this file private.\n\
             url=https://{name}{port}\n\
             username={admin_user}\n\
             password={pw}\n\
             tls_fingerprint={}\n",
            tls::pretty(&t.fingerprint)
        );
        write_private(cred_file, &text)?;
        println!("admin credentials written to {}", cred_file.display());
    }
    if let Some(hp) = hotspot_pw {
        anyhow::ensure!((8..=63).contains(&hp.len()), "hotspot password must be 8–63 bytes (plain letters count 1, accented 2)");
        write_private(std::path::Path::new(&cfg.network.hotspot_password_file), &format!("{hp}\n"))?;
        println!("hotspot password written to {}", cfg.network.hotspot_password_file);
    } else {
        // D141: none chosen and none stored: a random one for this device. It is
        // not printed (output can end up in logs; code scanning alert 77): the
        // installer shows it from the root-only file.
        match ensure_hotspot_password(std::path::Path::new(&cfg.network.hotspot_password_file)) {
            Ok(true) => {
                println!("setup hotspot password: generated for this device, stored in {} (root only)", cfg.network.hotspot_password_file);
                println!("  read it with: sudo cat {}. Change it in Settings → Network → Setup hotspot", cfg.network.hotspot_password_file);
            }
            Ok(false) => {}
            // Not fatal (a development machine without /etc/tapkvm): the root helper makes one when it needs it.
            Err(e) => {
                println!(
                    "setup hotspot password not stored ({e:#}). The root helper makes a random one when the hotspot starts for the first time"
                )
            }
        }
    }
    println!("web GUI:         https://{name}{port}");
    println!("TLS fingerprint: {}", tls::pretty(&t.fingerprint));
    Ok(())
}

/// The setup hotspot's password file: kept when it holds a usable password,
/// else a random one is written (0600) (D141). True when one was written.
fn ensure_hotspot_password(path: &std::path::Path) -> anyhow::Result<bool> {
    let usable = std::fs::read_to_string(path).ok().is_some_and(|s| (8..=63).contains(&s.trim().len()));
    if usable {
        return Ok(false);
    }
    write_private(path, &format!("{}\n", crate::auth::generate_hotspot_password()))?;
    Ok(true)
}

/// Move queued log events + `last_seen` updates into the RAM database.
fn absorb(app: &App) {
    if let Err(e) = app.db.insert_events(&app.events.take_pending()) {
        eprintln!("event log write failed: {e}");
    }
    let seen: Vec<(i64, i64, String)> = app.seen.lock().unwrap().drain().map(|(id, (ts, ip))| (id, ts, ip)).collect();
    if let Err(e) = app.db.flush_last_seen(&seen) {
        eprintln!("last_seen update failed: {e}");
    }
}

/// The hourly deletion of old logs, and its line in the job history.
fn prune_logs(app: &App, trusted: bool, now: i64) {
    let l = &app.cfg.logging;
    let t = Instant::now();
    let r = app.db.prune(l.retention_days, l.max_rows, l.audit_retention_days, trusted, now);
    let ms = t.elapsed().as_millis() as u64;
    match &r {
        Ok(None) => jobs::record(app, "log_prune", true, "done", ms, "schedule"),
        Ok(Some(p)) => {
            let (from, to) = (events::fmt_ts(p.from), events::fmt_ts(p.to));
            let what = format!(
                "{} entries older than {} days (numbers {} to {}, {from} to {to})",
                p.count, l.audit_retention_days, p.first, p.last
            );
            api::audit(app, "system", "-", "audit.pruned", &what, "ok");
            jobs::record(app, "log_prune", true, &format!("done, {} old audit entries deleted", p.count), ms, "schedule");
        }
        Err(e) => jobs::record(app, "log_prune", false, &format!("{e:#}"), ms, "schedule"),
    }
}

/// Verified flush to the SD card (D31); records the outcome for the dashboard.
fn flush(app: &App, why: &str) {
    absorb(app);
    let t = Instant::now();
    let r = app.db.flush();
    // The Jobs page shows the last save (D100).
    let (ok, text) = match &r {
        Ok(db::FlushResult::Written { bytes, .. }) => (true, format!("{why}: saved {bytes} bytes")),
        Ok(_) => (true, format!("{why}: nothing new to save")),
        Err(e) => (false, format!("{why}: {e:#}")),
    };
    jobs::record(app, "save_to_sd", ok, &text, t.elapsed().as_millis() as u64, "schedule");
    match &r {
        // The last save before a stop is said plainly in the system log (D142).
        Ok(db::FlushResult::Written { bytes, .. }) if why == "shutdown" => {
            info!("saved to the system disk before stopping ({bytes} bytes)")
        }
        Ok(db::FlushResult::Written { bytes, .. }) => tracing::debug!("database flushed ({why}, {bytes} bytes)"),
        Ok(_) if why == "shutdown" => info!("nothing new to save before stopping"),
        Ok(_) => {}
        Err(e) => error!("database flush failed ({why}): {e:#}"),
    }
    app.storage.lock().unwrap().record(r.as_ref().map_err(|e| format!("{e:#}")));
}

/// The plain-HTTP listener (redirect and setup page) on `addr`. When the port is not free,
/// it tries again each `retry`: without this page nobody can set up Wi-Fi at the hotspot.
async fn listen_http(app: Arc<App>, addr: SocketAddr, retry: Duration) {
    let first = tokio::net::TcpListener::bind(addr).await;
    if let Err(e) = &first {
        warn!("cannot listen on {addr}: {e} (no setup page and no redirect). TapKVM tries again each {} s", retry.as_secs());
    }
    tokio::spawn(async move {
        let mut bound = first;
        let l = loop {
            match bound {
                Ok(l) => break l,
                Err(_) => tokio::time::sleep(retry).await,
            }
            bound = tokio::net::TcpListener::bind(addr).await;
        };
        info!("HTTP (redirect + setup portal) on {addr}");
        let r = portal::router(app);
        if let Err(e) = axum::serve(l, r.into_make_service_with_connect_info::<SocketAddr>()).await {
            error!("HTTP listener failed: {e}");
        }
    });
}

async fn serve(cfg: Config, sim: Simulation, uplink_kbps: Option<u32>, dev_http_port: Option<u16>) -> anyhow::Result<()> {
    let events = events::EventLog::new();
    let filter =
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&cfg.logging.filter));
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_target(false).with_filter(filter))
        .with(events::EventLayer { log: events.clone() })
        .init();

    let _lock = db::DataLock::try_acquire(&cfg.server.data_dir)?
        .ok_or_else(|| anyhow::anyhow!("another tapkvm-server is already using {}", cfg.server.data_dir.display()))?;
    #[cfg(unix)]
    let _runtime = app::lock_runtime_dir()?;
    let db = Arc::new(db::Db::open(&cfg.db_path()).with_context(|| format!("opening {}", cfg.db_path().display()))?);
    if let Some(v) = db.setting(restore_sync::KEY_VERSION)?
        && restore_sync::is_newer(&v)
    {
        error!(
            "this database was last used by TapKVM {v}, newer than this TapKVM {}: settings it added are kept but unused",
            env!("CARGO_PKG_VERSION")
        );
    }
    let restored = restore_start::finish(&db, &cfg.server.data_dir, &cfg.db_path().with_extension("db.before-restore"));
    // D93: note a new board or more memory; automatic storage settings follow it.
    hwprofile::check_at_start(&db);
    // D106 (audit OS-1): a configured folder the sandbox doesn't allow.
    writable::check_at_start(&cfg, &db);
    if let Err(e) = restore_sync::stamp(&db) {
        warn!("could not stamp the database with this version: {e}");
    }
    if db.list_users()?.is_empty() {
        warn!("no users yet: run `tapkvm-server init` to create the admin account");
    }
    match db.audit_verify() {
        Ok(c) if c.ok => info!("audit trail verified ({} rows)", c.rows),
        Ok(c) => error!("AUDIT TRAIL INTEGRITY FAILURE: hash chain broken at row {:?}", c.first_bad_id),
        Err(e) => error!("audit verification failed: {e}"),
    }
    let host = config::hostname();
    let tlsf = tls::ensure(&cfg.server.data_dir, &host)?;
    let hub = hub::Hub::new(uplink_kbps);
    if let Some(k) = uplink_kbps {
        warn!("SIMULATION: uplink limited to {k} kbit/s");
    }
    if sim.input_drop.is_some() || sim.stall.is_some() || sim.audio_toggle.is_some() {
        warn!("SIMULATION active: input_drop={:?} stall={:?} audio_toggle={:?}", sim.input_drop, sim.stall, sim.audio_toggle);
    }
    let qcfg = quality::QualityConfig { budget_kbps: cfg.quality.budget_kbps, ..Default::default() };
    let src = quality::SourceMode { width: cfg.video.width, height: cfg.video.height, fps: cfg.video.fps };
    let qc = quality::QualityController::new(
        qcfg,
        quality::board_ladder(src, 30, quality::board_limit_lifted(&db), &pipeline::limit::Rates::BASIC),
        Instant::now(),
    );
    let (sup_tx, sup_rx) = tokio::sync::mpsc::channel(16);
    let app = Arc::new(App {
        name: std::sync::RwLock::new(cfg.server_name()),
        netd: netctl::NetdClient::new(&cfg.network.netd_socket),
        sessions: auth::Sessions::new(db.clone()),
        seen: Mutex::new(Default::default()),
        db: db.clone(),
        hub,
        events: events.clone(),
        quality: Mutex::new(qc),
        input: Mutex::new(Default::default()),
        audio: Mutex::new(Default::default()),
        sup_tx,
        login_ip: auth::RateLimiter::new(20, Duration::from_secs(600)),
        login_user: auth::RateLimiter::new(10, Duration::from_secs(600)),
        login_known: Default::default(),
        password_checks: tokio::sync::Semaphore::new(2),
        totp_limit: auth::RateLimiter::new(5, Duration::from_secs(600)),
        tls_fingerprint: tlsf.fingerprint.clone(),
        started: Instant::now(),
        sim,
        netd_seq: Default::default(),
        wifi: Mutex::new(serde_json::Value::Null),
        storage: Mutex::new(Default::default()),
        recorder: Default::default(),
        caps: capabilities::Capabilities::real(&cfg),
        encoders: encoders::Encoders::real(),
        ha: Default::default(),
        kvm: Default::default(),
        clock: Default::default(),
        addresses: Default::default(),
        os_updates: Default::default(),
        cfg,
    });
    info!("tapkvm-server {} starting as '{}'", env!("CARGO_PKG_VERSION"), app.server_name());

    // Log events -> RAM database every 2 s (cheap; no disk I/O).
    {
        let app = app.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                absorb(&app);
            }
        });
    }
    // Verified flushes to the SD card (D31): soon after security changes, periodically
    // otherwise; both intervals are admin settings within safe limits (D52).
    {
        let app = app.clone();
        tokio::spawn(async move {
            let mut last_periodic = Instant::now();
            let mut last_prune = Instant::now() - Duration::from_secs(3600);
            let mut prune_mono: Option<Instant> = None;
            let mut warned_jump = false;
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if last_prune.elapsed() >= Duration::from_secs(3600) {
                    last_prune = Instant::now();
                    // Unknown sync state (not Linux) counts as trusted; see clock.rs.
                    let trusted = app.clock.trusted(crate::db::unix_now()) || app.clock.kernel_synced().is_none();
                    // Pruning clock (security review D1): advances no faster than real time.
                    let wall = crate::db::unix_now();
                    let basis = app.db.setting("prune.basis").ok().flatten().and_then(|v| v.parse().ok());
                    let elapsed = prune_mono.map(|t: Instant| t.elapsed()).unwrap_or(app.started.elapsed()).as_secs() as i64;
                    let now = crate::db::prune_clock(wall, basis, elapsed);
                    if wall - now > 86_400 && !warned_jump {
                        warned_jump = true;
                        tracing::warn!(
                            "clock is {} days ahead of the pruning clock. Old logs and audit rows are pruned at the speed of real time, not all at once",
                            (wall - now) / 86_400
                        );
                    }
                    prune_mono = Some(Instant::now());
                    let _ = app.db.set_setting_quiet("prune.basis", &now.to_string());
                    prune_logs(&app, trusted, now);
                }
                // Intervals from Settings → Storage (D52), within safe limits.
                let st = crate::storage::StorageSettings::load(&app);
                if app.db.critical_due(Duration::from_secs(st.security_flush_seconds as u64)) {
                    let db = app.clone();
                    let _ = tokio::task::spawn_blocking(move || flush(&db, "security change")).await;
                } else if last_periodic.elapsed() >= Duration::from_secs(st.flush_minutes as u64 * 60) {
                    last_periodic = Instant::now();
                    let db = app.clone();
                    let _ = tokio::task::spawn_blocking(move || flush(&db, "periodic")).await;
                }
            }
        });
    }
    // Pull Wi-Fi status + netd events into our log.
    if app.netd.enabled() {
        let app = app.clone();
        tokio::spawn(async move {
            let mut warned = false;
            loop {
                match app.netd.request(&netctl::NetdRequest::Status).await {
                    Ok(r) if r.ok => {
                        warned = false;
                        if let Some(evs) = r.data["events"].as_array() {
                            let last = app.netd_seq.load(Ordering::Relaxed);
                            for e in evs {
                                let seq = e["seq"].as_u64().unwrap_or(0);
                                if seq > last {
                                    app.netd_seq.store(seq, Ordering::Relaxed);
                                    // Automatic actions by the root helper go to the audit trail (D61).
                                    if let Some(action) = e["audit"].as_str() {
                                        api::audit(&app, "system", "-", action, e["message"].as_str().unwrap_or(""), "ok");
                                    }
                                    app.events.push(events::Event {
                                        ts: e["ts"].as_i64().unwrap_or_else(events::now_ms),
                                        level: e["level"].as_str().unwrap_or("info").into(),
                                        source: "netd".into(),
                                        message: e["message"].as_str().unwrap_or("").into(),
                                    });
                                }
                            }
                        }
                        *app.wifi.lock().unwrap() = r.data;
                    }
                    other => {
                        if !warned {
                            warned = true;
                            let msg = match other {
                                Ok(r) => r.error.unwrap_or_default(),
                                Err(e) => e.to_string(),
                            };
                            warn!("system helper (netd) unavailable: {msg}");
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }

    tokio::spawn(monitor::clock(app.clone()));
    // Admin's session timings (D56) into the session store.
    sessions_cfg::SessionTimes::load(&app).apply(&app);
    tokio::spawn(timefix::run(app.clone()));
    tokio::spawn(hwtrust::rtc_loop(app.clone()));
    tokio::spawn(monitor::power(app.clone()));
    tokio::spawn(monitor::backups(app.clone()));
    tokio::spawn(alerts::run(app.clone()));
    bell::start(app.clone());
    tokio::spawn(rtsp::run(app.clone()));
    tokio::spawn(ha_mqtt::run(app.clone()));
    tokio::spawn(kvm::run(app.clone()));
    tokio::spawn(capabilities::run(app.clone()));
    tokio::spawn(encoders::run(app.clone()));
    tokio::spawn(jobs::scheduler(app.clone()));
    if restored {
        os_updates::forget(&app);
    }
    tokio::spawn(os_updates::run(app.clone()));
    tokio::spawn(stats::run(app.clone()));
    tokio::spawn(firewall::run(app.clone()));
    // D92: after a restore, bring the system in line with the restored
    // settings (network-share mounts; journal below, firewall and USB device
    // reconcile by themselves).
    if restored {
        let app = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(8)).await;
            crate::restore_sync::sync_system(&app).await;
        });
    }
    // The system journal setting must match the database: after a reset or a
    // restore the system file can say otherwise (gap G5). No-op when it does.
    {
        let app = app.clone();
        tokio::spawn(async move {
            if !app.netd.enabled() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let s = crate::storage::StorageSettings::load(&app);
            let req = crate::netctl::NetdRequest::SetJournal {
                on_sd: s.journal_on_sd,
                sync_minutes: s.journal_sync_minutes,
                max_mb: s.journal_max_mb,
            };
            if let Err(e) = app.netd.request(&req).await {
                tracing::warn!("could not apply the journal setting: {e}");
            }
        });
    }
    // How an update that restarted us ended (D89), and any version change (D133).
    api::report_finished(&app);
    api::note_version(&app);
    tokio::spawn(plain::run(app.clone()));
    tokio::spawn(tunnel::run(app.clone()));
    tokio::spawn(addrwatch::run(app.clone()));
    tokio::spawn(syslog::run(app.clone()));
    if let Some(rx) = audit_forward::init() {
        tokio::spawn(audit_forward::run(app.clone(), rx));
    }
    tokio::spawn(input::run(app.clone(), sup_rx));
    tokio::spawn(audio::run(app.clone()));
    tokio::spawn(control::serve(app.clone()));

    tokio::spawn(boxid::run(app.clone(), host.clone()));

    // Plain HTTP (redirect + hotspot setup portal).
    if app.cfg.server.http_port != 0 {
        let addr: SocketAddr = format!("{}:{}", app.cfg.server.bind, app.cfg.server.http_port).parse()?;
        listen_http(app.clone(), addr, Duration::from_secs(30)).await;
    }
    if let Some(p) = dev_http_port {
        let addr = SocketAddr::from(([127, 0, 0, 1], p));
        let l = tokio::net::TcpListener::bind(addr).await?;
        let r = api::router(app.clone());
        tokio::spawn(async move {
            let _ = axum::serve(l, r.into_make_service_with_connect_info::<SocketAddr>()).await;
        });
        warn!("DEVELOPMENT: plain-HTTP GUI/API on http://{addr} (loopback only)");
    }

    let addr: SocketAddr = format!("{}:{}", app.cfg.server.bind, app.cfg.server.https_port).parse()?;
    // ChaCha20 first on CPUs without AES hardware unless the admin chose otherwise (D59).
    let order =
        tls_server::CipherOrder::parse(&app.db.setting("tls.cipher_order")?.unwrap_or_default()).unwrap_or(tls_server::CipherOrder::Auto);
    let rustls_cfg = axum_server::tls_rustls::RustlsConfig::from_config(Arc::new(tls_server::server_config(&tlsf.cert, &tlsf.key, order)?));
    tls_server::set_active(rustls_cfg.clone(), &tlsf.cert, &tlsf.key);
    info!("TLS: {} (cipher setting: {})", order.describe(), order.as_str());
    let handle = axum_server::Handle::new();
    {
        let h = handle.clone();
        let app = app.clone();
        let stop = shutdown_signal();
        tokio::spawn(async move {
            stop.await;
            info!("shutting down");
            sdnotify::notify("STOPPING=1");
            // D142: why the server stopped is in the audit trail, and saved with
            // everything else below (a reboot over SSH included).
            api::audit(&app, "system", "-", "server.stop", "", "stopped by the system (SIGTERM or Ctrl-C)");
            app.recorder.stop();
            flush(&app, "shutdown");
            h.graceful_shutdown(Some(Duration::from_secs(3)));
        });
    }
    info!("HTTPS web GUI + API on https://{addr} (fingerprint {})", tls::pretty(&app.tls_fingerprint));
    {
        let h = handle.clone();
        let app = app.clone();
        tokio::spawn(async move {
            if h.listening().await.is_some() {
                systemd_ready_and_watchdog(app).await;
            }
        });
    }
    axum_server::bind_rustls(addr, rustls_cfg)
        .handle(handle)
        .serve(api::router(app.clone()).into_make_service_with_connect_info::<SocketAddr>())
        .await
        .with_context(|| format!("HTTPS listener on {addr}"))?;
    flush(&app, "exit");
    Ok(())
}

/// Tell systemd we are up, then ping its watchdog while the server is healthy
/// (G1). Health = the shared state locks and the RAM database answer within
/// 10 s. A hung server stops pinging and systemd restarts it (`WatchdogSec=`).
async fn systemd_ready_and_watchdog(app: Arc<App>) {
    if sdnotify::notify("READY=1") {
        info!("systemd notified: ready");
    }
    let Some(every) = sdnotify::watchdog_interval() else { return };
    info!("systemd watchdog active: health ping every {} s", every.as_secs());
    let mut misses = 0u32;
    loop {
        tokio::time::sleep(every).await;
        let a = app.clone();
        let probe = tokio::task::spawn_blocking(move || health_probe(&a));
        match tokio::time::timeout(Duration::from_secs(10), probe).await {
            Ok(Ok(Ok(()))) => {
                misses = 0;
                sdnotify::notify("WATCHDOG=1");
            }
            other => {
                misses += 1;
                let why = match other {
                    Ok(Ok(Err(e))) => format!("{e:#}"),
                    Ok(Err(e)) => e.to_string(),
                    Err(_) => "timed out (deadlock?)".into(),
                    Ok(Ok(Ok(()))) => unreachable!("handled above"),
                };
                error!("health check failed ({misses}): {why}. If this continues, systemd restarts the server");
            }
        }
    }
}

/// Lock-and-query probe used by the watchdog.
fn health_probe(app: &App) -> anyhow::Result<()> {
    drop(app.input.lock().map_err(|_| anyhow::anyhow!("input state poisoned"))?);
    drop(app.quality.lock().map_err(|_| anyhow::anyhow!("quality state poisoned"))?);
    drop(app.storage.lock().map_err(|_| anyhow::anyhow!("storage state poisoned"))?);
    let _ = app.hub.status();
    app.db.setting("health.probe")?;
    Ok(())
}

/// SIGTERM or Ctrl-C. Both are registered when this is called, not when the
/// future is first polled: a stop that comes while the listeners start would
/// otherwise end the process with the signal's default action (no flush, no
/// clean exit code).
fn shutdown_signal() -> impl std::future::Future<Output = ()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("signal handler");
        let mut int = signal(SignalKind::interrupt()).expect("signal handler");
        async move {
            tokio::select! {
                _ = int.recv() => {},
                _ = term.recv() => {},
            }
        }
    }
    #[cfg(not(unix))]
    {
        async {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

#[cfg(test)]
mod shutdown_tests {
    /// A SIGTERM between "asked for the signal" and "first waited on it" is
    /// caught, not fatal: the old lazy form let it kill the process here.
    #[tokio::test]
    async fn a_stop_during_startup_is_caught() {
        let stop = super::shutdown_signal();
        assert_eq!(unsafe { libc::kill(libc::getpid(), libc::SIGTERM) }, 0);
        tokio::time::timeout(std::time::Duration::from_secs(10), stop).await.expect("the stop was seen");
    }
}

#[cfg(test)]
mod root_tests {
    use super::*;
    use clap::Parser;

    /// D188: what changes the box needs root, also when the files would let another account do it.
    #[test]
    fn commands_that_change_the_box_need_root() {
        let needs = |a: &str| needs_root(&Cli::try_parse_from(std::iter::once("tapkvm-server").chain(a.split(' '))).unwrap().cmd);
        for a in [
            "init",
            "init --reset-admin",
            "factory-reset --yes",
            "hardware forget rtc",
            "board set auto",
            "board boot-config --apply",
            "writable-paths --install",
        ] {
            assert!(needs(a), "{a}");
        }
        for a in [
            "serve",
            "fingerprint",
            "hardware",
            "board",
            "board list",
            "board boot-config",
            "os show",
            "name",
            "remote-access",
            "writable-paths",
            "admin status",
        ] {
            assert!(!needs(a), "{a}");
        }
        assert!(root_check(true, false).is_ok());
        assert!(root_check(false, true).is_ok(), "a developer's own PC");
        assert!(root_check(false, false).unwrap_err().to_string().contains("sudo"));
    }
}

#[cfg(test)]
mod boot_file_tests {
    use super::*;

    /// The console is still on the pins when its file cannot be read: the person must know.
    #[test]
    fn the_adapters_boot_settings_touch_the_right_files_and_say_what_they_could_not_do() {
        let d = std::env::temp_dir().join(format!("tapkvm-boot-{}", std::process::id()));
        std::fs::create_dir_all(d.join("current")).unwrap();
        let (cfg, line) = (d.join("config.txt"), d.join("current/cmdline.txt"));
        std::fs::write(&cfg, "os_prefix=current/\n").unwrap();
        let b = board::by_id("raspberrypi/pi-3").unwrap();
        let o = || board::bootcfg::Options { csi_port: "cam1".into(), usb_gadget: true, serial: b.serial.boot.clone() };
        let said = board_boot_config(b, true, Some(cfg.clone()), o()).unwrap();
        assert!(said.contains("current/cmdline.txt: could not be read"), "{said}");
        std::fs::write(&line, "console=serial0,115200 root=/dev/x\n").unwrap();
        let said = board_boot_config(b, true, Some(cfg.clone()), o()).unwrap();
        assert!(said.contains("removed the serial console") && said.ends_with("reboot: yes"), "{said}");
        assert_eq!(std::fs::read_to_string(&line).unwrap(), "root=/dev/x\n");
        assert_eq!(std::fs::read_to_string(d.join("current/cmdline.txt.tapkvm-bak")).unwrap(), "console=serial0,115200 root=/dev/x\n");
        assert!(board_boot_config(b, true, Some(cfg), o()).unwrap().ends_with("reboot: no"));
        assert!(!std::fs::read_dir(d.join("current")).unwrap().flatten().any(|f| f.file_name().to_string_lossy().contains("tmp")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The first file changed and the second did not: the audit trail must have it. An error
    /// before the first write changes nothing, and has no entry.
    #[cfg(unix)]
    #[test]
    fn a_half_written_change_is_told_and_leaves_no_broken_backup() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("tapkvm-boot-half-{}", std::process::id()));
        let sub = d.join("current");
        std::fs::create_dir_all(&sub).unwrap();
        let cfg = d.join("config.txt");
        std::fs::write(&cfg, "os_prefix=current/\n").unwrap();
        std::fs::write(sub.join("cmdline.txt"), "console=serial0,115200 root=/dev/x\n").unwrap();
        // The copy cannot get its name: a folder with something in it has that name.
        let bak = sub.join("cmdline.txt.tapkvm-new");
        std::fs::create_dir_all(bak.join("x")).unwrap();
        let b = board::by_id("raspberrypi/pi-3").unwrap();
        let o = || board::bootcfg::Options { csi_port: "cam1".into(), usb_gadget: true, serial: b.serial.boot.clone() };
        let e = board_boot_config(b, true, Some(cfg.clone()), o()).unwrap_err();
        assert!(e.downcast_ref::<PartlyWritten>().is_some(), "{e:#}");
        assert!(!sub.join("cmdline.txt.tapkvm-bak").exists());
        assert!(std::fs::read_to_string(sub.join("cmdline.txt")).unwrap().contains("console=serial0"));
        let e = board_boot_config(b, true, Some(d.join("none.txt")), o()).unwrap_err();
        assert!(e.downcast_ref::<PartlyWritten>().is_none());
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_audit_trail_says_that_the_console_went_off() {
        use clap::Parser;
        let made =
            |a: &[&str]| change_made(&Cli::parse_from([&["tapkvm-server", "board", "boot-config", "--apply"], a].concat()).cmd).unwrap();
        assert_eq!(made(&[]), ("system.boot_config", String::new()));
        assert_eq!(made(&["--serial-adapter"]).1, "serial adapter (serial console and Bluetooth off)");
    }
}
