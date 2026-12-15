//! # tapkvm-client — native viewer for TapKVM servers
//!
//! ```text
//! tapkvm-client                                 # desktop window (feature "gui", default)
//! tapkvm-client add pi.local                    # trust + sign in from the terminal
//! tapkvm-client add 10.0.0.5:8443 --pair 123456 # sign in with an admin's pairing code
//! tapkvm-client servers                         # list saved servers
//! tapkvm-client discover                        # find servers on the LAN (mDNS)
//! tapkvm-client play [SERVER]                   # window (gui) or --backend gst (headless / Pi)
//! tapkvm-client record [SERVER] --video out.h264 --audio out.opus --duration 60
//! tapkvm-client update [SERVER] [--check]       # self-update from the server
//! tapkvm-client kiosk enable [SERVER]           # a screen that only shows the box (gui)
//! ```
//!
//! Builds:
//! * default (`gui`): egui window, openh264 + pure-Rust Opus decoding, cpal audio;
//!   Windows/macOS (Intel + Apple Silicon)/Linux, x86_64 + arm64.
//! * `--no-default-features`: headless (CLI + GStreamer playback). Small, no GPU
//!   needed — for Raspberry Pi Zero W / Pi 3 driving a TV over HDMI.
//!
//! Docs: docs/CLIENT.md, protocol in docs/PROTOCOL.md.

// Windows: the viewer is a window program, so no console window opens with it
// (D130). Started from a terminal, it borrows that terminal: `winconsole`.
#![cfg_attr(all(windows, feature = "gui"), windows_subsystem = "windows")]

#[cfg(feature = "gui")]
mod audio_out;
#[cfg(any(feature = "gui", test))]
mod avsync;
mod config;
mod discover;
#[cfg(test)]
#[path = "tests/fake_server.rs"]
mod fake_server;
mod github_update;
#[cfg(feature = "gui")]
mod gui;
mod headless;
#[cfg(feature = "gui")]
mod kiosk;
#[cfg(feature = "gui")]
mod kvm_input;
mod net;
mod ogg;
#[cfg(feature = "gui")]
mod png;
mod record;
mod tls;
mod update;
#[cfg(all(windows, feature = "gui"))]
mod winconsole;

use clap::{Parser, Subcommand};
use config::{ClientConfig, ServerEntry};
use std::io::Write;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "tapkvm-client", version, about = "TapKVM native viewer", propagate_version = true)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Trust a server (certificate pinning) and sign in; saves it for later.
    Add {
        /// host, host:port or IP (default port 443).
        address: String,
        #[arg(long, short)]
        user: Option<String>,
        /// Password (prompted if omitted). Prefer the prompt or TAPKVM_PASSWORD.
        #[arg(long, env = "TAPKVM_PASSWORD", hide_env_values = true)]
        password: Option<String>,
        /// Authenticator code, if the account has two-factor enabled.
        #[arg(long)]
        totp: Option<String>,
        /// Sign in with a 6-digit pairing code instead of a password.
        #[arg(long)]
        pair: Option<String>,
        /// Expected certificate fingerprint (skips the interactive confirmation).
        #[arg(long)]
        fingerprint: Option<String>,
        /// Accept whatever certificate the server presents (testing only!).
        #[arg(long)]
        trust: bool,
        /// Name for this device as shown to the admin.
        #[arg(long)]
        device_name: Option<String>,
    },
    /// Review a server's certificate and accept or reject it — e.g. after it
    /// changed (reinstall, restored backup, admin's own certificate).
    Trust {
        /// Saved server name or address (default: the default/only one).
        server: Option<String>,
        /// Accept only this fingerprint (non-interactive).
        #[arg(long)]
        fingerprint: Option<String>,
        /// Accept whatever the server presents now, without asking (testing only!).
        #[arg(long)]
        yes: bool,
    },
    /// List saved servers.
    Servers,
    /// Forget a saved server.
    Forget { server: String },
    /// Find servers on the local network (mDNS).
    Discover {
        #[arg(long, default_value_t = 3)]
        seconds: u64,
    },
    /// Watch a stream.
    Play {
        /// Saved server name or address (default: the default/only one).
        server: Option<String>,
        /// `gui` (window, software decode) or `gst` (GStreamer, hardware decode on Pis, no desktop needed).
        #[arg(long, default_value = if cfg!(feature = "gui") { "gui" } else { "gst" })]
        backend: String,
        #[arg(long)]
        fullscreen: bool,
        #[arg(long)]
        no_audio: bool,
        /// GStreamer decoder for --backend gst (decodebin picks hardware on the Pi).
        #[arg(long, default_value = "decodebin")]
        video_decoder: String,
        /// GStreamer video sink for --backend gst (`kmssink` on a Pi console, `autovideosink` on a desktop).
        #[arg(long, default_value = "autovideosink")]
        video_sink: String,
        #[arg(long, default_value = "autoaudiosink")]
        audio_sink: String,
        #[arg(long, default_value = "gst-launch-1.0")]
        gst_launch: String,
        /// --backend gst: Esc on a keyboard leaves full screen for the viewer
        /// window, with its menus (the full-screen launcher uses it, D142).
        #[arg(long)]
        leave_on_esc: bool,
    },
    /// A screen that only shows the box: full-screen at login, restarted if it stops.
    #[cfg(feature = "gui")]
    Kiosk {
        /// enable, disable, status, or run (what the system starts).
        action: String,
        /// Saved server name or address (needed only when several are saved).
        server: Option<String>,
    },
    /// Record to files and/or print live statistics (also used by automated tests).
    Record {
        server: Option<String>,
        /// Raw H.264 Annex-B output (play with ffplay/mpv/VLC, or remux with ffmpeg).
        #[arg(long)]
        video: Option<std::path::PathBuf>,
        /// Ogg/Opus audio output.
        #[arg(long)]
        audio: Option<std::path::PathBuf>,
        /// Stop after N seconds.
        #[arg(long)]
        duration: Option<u64>,
        /// Print a JSON summary at the end (for scripts/tests).
        #[arg(long)]
        summary_json: bool,
        #[arg(long)]
        quiet: bool,
    },
    /// Update this program from the server (verified download; replaces the executable).
    Update {
        /// Saved server name or address (default: the default/only one).
        server: Option<String>,
        /// Only report whether a newer version is available.
        #[arg(long)]
        check: bool,
    },
}

fn prompt(q: &str) -> anyhow::Result<String> {
    prompt_from(q, &mut std::io::stdin().lock())
}

/// Ask `q` on stderr and read one answer line from `input`.
fn prompt_from(q: &str, input: &mut dyn std::io::BufRead) -> anyhow::Result<String> {
    eprint!("{q}");
    std::io::stderr().flush()?;
    let mut s = String::new();
    input.read_line(&mut s)?;
    Ok(s.trim().to_string())
}

/// Show the certificate warning and ask Accept / Reject (D41).
/// `expected` (from --fingerprint) or `yes` answer without asking.
fn accept_certificate(name: &str, pinned: Option<&str>, presented: &str, expected: Option<&str>, yes: bool) -> anyhow::Result<bool> {
    use std::io::IsTerminal;
    let stdin = std::io::stdin();
    let terminal = stdin.is_terminal();
    accept_certificate_from(name, pinned, presented, expected, yes, terminal, &mut stdin.lock())
}

/// [`accept_certificate`] with the answers read from `input` (`terminal`:
/// whether there is a person to ask).
fn accept_certificate_from(
    name: &str,
    pinned: Option<&str>,
    presented: &str,
    expected: Option<&str>,
    yes: bool,
    terminal: bool,
    input: &mut dyn std::io::BufRead,
) -> anyhow::Result<bool> {
    if let Some(e) = expected {
        let e = tls::normalize_fp(e);
        anyhow::ensure!(
            e == presented,
            "certificate mismatch: expected {} but the server presented {}",
            tls::pretty(&e),
            tls::pretty(presented)
        );
        return Ok(true);
    }
    if yes {
        return Ok(true);
    }
    eprintln!("{}", net::cert_warning(name, pinned, presented));
    if !terminal {
        anyhow::bail!("not accepted (no terminal to ask): run `tapkvm-client trust {name}` interactively, or pass --fingerprint");
    }
    loop {
        match prompt_from("[a]ccept / [r]eject: ", input)?.to_lowercase().as_str() {
            "a" | "accept" | "y" | "yes" => return Ok(true),
            "r" | "reject" | "n" | "no" | "" => return Ok(false),
            _ => {}
        }
    }
}

/// Save a newly accepted fingerprint for a saved server.
fn repin(server: &ServerEntry, presented: &str) -> anyhow::Result<ServerEntry> {
    let mut cfg = ClientConfig::load()?;
    let mut s = server.clone();
    s.fingerprint = presented.to_string();
    cfg.upsert(s.clone());
    cfg.save()?;
    eprintln!("accepted: {} is now trusted for {}", tls::pretty(presented), s.name);
    Ok(s)
}

fn pick(cfg: &ClientConfig, which: Option<&str>) -> anyhow::Result<ServerEntry> {
    cfg.find(which).cloned().ok_or_else(|| match which {
        Some(w) => anyhow::anyhow!("no saved server '{w}' — add it with `tapkvm-client add {w}`"),
        None if cfg.servers.is_empty() => anyhow::anyhow!("no servers saved — add one with `tapkvm-client add <address>`"),
        None => anyhow::anyhow!("several servers saved; name one (see `tapkvm-client servers`)"),
    })
}

/// The process exit code for an error: 3 when the hardware player failed
/// (the kiosk counts only those, D134), else 1.
pub fn exit_code(e: &anyhow::Error) -> i32 {
    if e.downcast_ref::<headless::PlayerFailed>().is_some() { 3 } else { 1 }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("Error: {e:?}");
        std::process::exit(exit_code(&e));
    }
}

fn run() -> anyhow::Result<()> {
    #[cfg(all(windows, feature = "gui"))]
    winconsole::attach();
    let _ = rustls::crypto::ring::default_provider().install_default();
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    update::cleanup_old();
    match cli.cmd {
        None => run_gui(None, false),
        #[cfg(feature = "gui")]
        Some(Cmd::Kiosk { action, server }) => kiosk::run(&action, server.as_deref()),
        Some(Cmd::Play { server, backend, fullscreen, no_audio, video_decoder, video_sink, audio_sink, gst_launch, leave_on_esc }) => {
            let cfg = ClientConfig::load()?;
            let s = pick(&cfg, server.as_deref())?;
            match backend.as_str() {
                "gui" => run_gui(Some(s), fullscreen),
                "gst" => {
                    let mut s = s;
                    loop {
                        let o = headless::GstOptions {
                            gst_launch: gst_launch.clone(),
                            video_decoder: video_decoder.clone(),
                            video_sink: video_sink.clone(),
                            audio_sink: audio_sink.clone(),
                            audio: !no_audio,
                            leave_on_esc,
                            input_dir: "/dev/input".into(),
                        };
                        match rt()?.block_on(headless::play_gst(s.clone(), o)) {
                            Err(e) if e.downcast_ref::<net::CertChanged>().is_some() => {
                                let c = e.downcast_ref::<net::CertChanged>().unwrap();
                                if !accept_certificate(&s.name, Some(&c.pinned), &c.presented, None, false)? {
                                    anyhow::bail!("certificate rejected; not connecting");
                                }
                                s = repin(&s, &c.presented)?;
                            }
                            Err(e) if e.downcast_ref::<headless::LeftFullscreen>().is_some() => {
                                if cfg!(feature = "gui") {
                                    return run_gui(Some(s), false);
                                }
                                return Ok(());
                            }
                            other => return other,
                        }
                    }
                }
                other => anyhow::bail!("unknown backend '{other}' (gui or gst)"),
            }
        }
        Some(cmd) => rt()?.block_on(async_cmd(cmd)),
    }
}

fn rt() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?)
}

#[cfg(feature = "gui")]
fn run_gui(s: Option<ServerEntry>, fullscreen: bool) -> anyhow::Result<()> {
    gui::run(s, fullscreen)
}

#[cfg(not(feature = "gui"))]
fn run_gui(_s: Option<ServerEntry>, _fullscreen: bool) -> anyhow::Result<()> {
    anyhow::bail!("this build has no GUI (built with --no-default-features); use `tapkvm-client play --backend gst`")
}

async fn async_cmd(cmd: Cmd) -> anyhow::Result<()> {
    match cmd {
        Cmd::Add { address, user, password, totp, pair, fingerprint, trust, device_name } => {
            let mut cfg = ClientConfig::load()?;
            if let Some(d) = device_name {
                cfg.device_name = Some(d);
            }
            let info = net::info(&address, None).await?;
            let fp = match fingerprint.map(|f| tls::normalize_fp(&f)) {
                Some(f) if f == info.fingerprint => f,
                Some(f) => anyhow::bail!(
                    "certificate mismatch: expected {} but the server presented {}",
                    tls::pretty(&f),
                    tls::pretty(&info.fingerprint)
                ),
                None if trust => info.fingerprint.clone(),
                None => {
                    if !accept_certificate(
                        &if info.version.is_empty() { info.name.clone() } else { format!("{} (v{})", info.name, info.version) },
                        None,
                        &info.fingerprint,
                        None,
                        false,
                    )? {
                        anyhow::bail!("certificate rejected");
                    }
                    info.fingerprint.clone()
                }
            };
            let device = net::device_info(&cfg.device_name());
            let resp = match pair {
                Some(code) => net::pair(&address, &fp, &code, device).await?,
                None => {
                    let user = match user {
                        Some(u) => u,
                        None => prompt("Username: ")?,
                    };
                    let password = match password {
                        Some(p) => p,
                        None => prompt("Password (shown while typing): ")?,
                    };
                    match net::login(&address, &fp, &user, &password, totp.clone(), device.clone()).await {
                        Err(e) if e.to_string().contains("totp_required") && totp.is_none() => {
                            let code = prompt("Authenticator code: ")?;
                            net::login(&address, &fp, &user, &password, Some(code), device).await?
                        }
                        r => r?,
                    }
                }
            };
            cfg.signed_in(ServerEntry {
                name: info.name.clone(),
                address: config::normalize_address(&address),
                fingerprint: fp,
                username: resp.user.clone(),
                token: resp.token,
                device_id: resp.device_id,
                profile: Default::default(),
            });
            cfg.save()?;
            eprintln!("signed in to \"{}\" as {} — saved in {}", info.name, resp.user, config::path().display());
            Ok(())
        }
        Cmd::Servers => {
            let cfg = ClientConfig::load()?;
            if cfg.servers.is_empty() {
                println!("no servers saved");
            }
            for s in &cfg.servers {
                let def = if cfg.default.as_deref() == Some(&s.name) { " (default)" } else { "" };
                println!("{:<20} {:<28} {:<16} {}{def}", s.name, s.address, s.username, &tls::pretty(&s.fingerprint)[..23]);
            }
            Ok(())
        }
        Cmd::Trust { server, fingerprint, yes } => {
            let cfg = ClientConfig::load()?;
            let s = pick(&cfg, server.as_deref())?;
            let info = net::info(&s.address, None).await?;
            if info.fingerprint == tls::normalize_fp(&s.fingerprint) {
                println!("{}: certificate unchanged ({})", s.name, tls::pretty(&info.fingerprint));
                return Ok(());
            }
            if !accept_certificate(&s.name, Some(&tls::normalize_fp(&s.fingerprint)), &info.fingerprint, fingerprint.as_deref(), yes)? {
                anyhow::bail!("certificate rejected; nothing changed");
            }
            repin(&s, &info.fingerprint)?;
            Ok(())
        }
        Cmd::Forget { server } => {
            let mut cfg = ClientConfig::load()?;
            anyhow::ensure!(cfg.remove(&server), "no saved server '{server}'");
            cfg.save()?;
            println!("forgot {server}");
            Ok(())
        }
        Cmd::Discover { seconds } => {
            let found = tokio::task::spawn_blocking(move || discover::browse(Duration::from_secs(seconds))).await??;
            if found.is_empty() {
                println!("no TapKVM servers found on this network (over a VPN, use the address)");
            }
            for f in found {
                println!(
                    "{:<24} {:<24} {}",
                    f.name,
                    f.address,
                    if f.fingerprint.is_empty() { String::new() } else { tls::pretty(&f.fingerprint)[..23].to_string() + "…" }
                );
            }
            Ok(())
        }
        Cmd::Record { server, video, audio, duration, summary_json, quiet } => {
            let cfg = ClientConfig::load()?;
            let s = pick(&cfg, server.as_deref())?;
            let summary = headless::record(
                s,
                headless::RecordOptions { video_out: video, audio_out: audio, duration: duration.map(Duration::from_secs), quiet },
            )
            .await?;
            if summary_json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                eprintln!(
                    "{} video frames ({} keyframes, {:.1} MB), {} audio packets in {:.0} s",
                    summary.video_frames,
                    summary.keyframes,
                    summary.video_bytes as f64 / 1e6,
                    summary.audio_packets,
                    summary.seconds
                );
            }
            if let Some(f) = summary.fatal {
                anyhow::bail!(f);
            }
            Ok(())
        }
        Cmd::Update { server, check } => {
            let cfg = ClientConfig::load()?;
            let s = pick(&cfg, server.as_deref())?;
            update::run_cli(&s, check, github_update::repo_for(&cfg.app)).await
        }
        Cmd::Play { .. } => unreachable!("handled in main"),
        #[cfg(feature = "gui")]
        Cmd::Kiosk { .. } => unreachable!("handled in main"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_certificate_non_interactive() {
        let fp = "ab".repeat(32);
        assert!(accept_certificate("box", None, &fp, Some(&tls::pretty(&fp)), false).unwrap(), "matching --fingerprint accepts");
        assert!(accept_certificate("box", None, &fp, Some(&"cd".repeat(32)), false).is_err(), "mismatching --fingerprint refuses");
        assert!(accept_certificate("box", Some(&"cd".repeat(32)), &fp, None, true).unwrap(), "--yes accepts");
    }

    #[test]
    fn a_person_at_a_terminal_accepts_or_rejects() {
        let fp = "ab".repeat(32);
        let ask = |answers: &str, terminal: bool| {
            accept_certificate_from("box", None, &fp, None, false, terminal, &mut std::io::Cursor::new(answers.as_bytes().to_vec()))
        };
        assert!(ask("what?\nA\n", true).unwrap(), "asked again until the answer is clear");
        assert!(ask("yes\n", true).unwrap());
        assert!(!ask("r\n", true).unwrap());
        assert!(!ask("", true).unwrap(), "no answer (end of input) rejects");
        let e = ask("a\n", false).unwrap_err().to_string();
        assert!(e.contains("no terminal to ask") && e.contains("tapkvm-client trust box"), "{e}");
        assert_eq!(prompt_from("Username: ", &mut std::io::Cursor::new(b"  alice \n".to_vec())).unwrap(), "alice");
    }

    #[test]
    fn picking_a_server_explains_what_is_missing() {
        let mut cfg = ClientConfig::default();
        assert!(pick(&cfg, None).unwrap_err().to_string().contains("no servers saved"));
        assert!(pick(&cfg, Some("lab")).unwrap_err().to_string().contains("no saved server 'lab'"));
        let s = |n: &str, a: &str| ServerEntry { name: n.into(), address: a.into(), ..Default::default() };
        cfg.servers = vec![s("a", "a.local"), s("b", "b.local")];
        assert!(pick(&cfg, None).unwrap_err().to_string().contains("several servers saved"));
        assert_eq!(pick(&cfg, Some("b")).unwrap().name, "b");
    }
}
