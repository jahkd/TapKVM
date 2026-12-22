//! # tapkvm-client: the TapKVM client
//!
//! A window program (D144): it shows the box's picture and sound, controls
//! its keyboard and mouse, takes snapshots, records, and updates itself; all
//! from its window. The box's own command line is `tapkvm-server`.
//!
//! ```text
//! tapkvm-client                  # the window, with the saved servers
//! tapkvm-client SERVER           # straight to a saved server
//! tapkvm-client --fullscreen SERVER
//! ```
//!
//! Older entries that start it at login (a Mac's LaunchAgent, a Windows
//! "Run" entry, written by 1.0.14 and before) run `play --fullscreen SERVER`
//! and `kiosk run SERVER`; both still work, unlisted.
//!
//! Docs: docs/CLIENT.md, protocol in docs/PROTOCOL.md.

// Windows: a window program, so no console window opens with it (D130).
// Started from a terminal, it borrows that terminal for --help, --version and
// errors: `winconsole`.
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
#[cfg(feature = "gui")]
mod kiosk;
#[cfg(feature = "gui")]
mod kvm_input;
/// Key combinations with no window system (shared with the Android engine).
mod kvm_keys;
mod net;
mod ogg;
// Pairing links, with the tunnel of the box (D176).
#[cfg(any(feature = "gui", test))]
mod pairing;
#[cfg(feature = "gui")]
mod png;
mod record;
mod tls;
// The Android client's look (android/DESIGN.md); tested here on the host.
#[cfg(all(feature = "gui", any(test, target_os = "android")))]
mod touch_theme;
mod update;
// When the window client checks for updates and installs them by itself (D170).
#[cfg(feature = "gui")]
mod auto_update;
#[cfg(all(windows, feature = "gui"))]
mod winconsole;

use clap::Parser;
use config::{ClientConfig, ServerEntry};

#[derive(Parser, Debug, PartialEq)]
#[command(
    name = "tapkvm-client",
    version,
    about = "TapKVM client: watch and control a TapKVM box in a window",
    after_help = "Servers are added, trusted and signed in to in the window. Settings: File → Preferences."
)]
struct Cli {
    /// A saved server's name or address to open (default: the server list).
    server: Option<String>,
    /// Open it full screen.
    #[arg(long)]
    fullscreen: bool,
    /// How entries written by 1.0.14 and before start it (not listed).
    #[command(subcommand)]
    old: Option<Old>,
}

#[derive(clap::Subcommand, Debug, PartialEq)]
enum Old {
    /// `play [--fullscreen] [SERVER]` (a Mac's LaunchAgent of 1.0.14).
    #[command(hide = true)]
    Play {
        server: Option<String>,
        #[arg(long)]
        fullscreen: bool,
    },
    /// `kiosk run|enable|disable|status [SERVER]` (a Windows "Run" entry of 1.0.14, and the full-screen launcher).
    #[command(hide = true)]
    Kiosk { action: String, server: Option<String> },
}

/// What to start.
#[derive(Debug, PartialEq)]
enum Start {
    Window { server: Option<String>, fullscreen: bool },
    Kiosk { action: String, server: Option<String> },
}

fn start_of(cli: Cli) -> Start {
    match cli.old {
        Some(Old::Play { server, fullscreen }) => Start::Window { server: server.or(cli.server), fullscreen: fullscreen || cli.fullscreen },
        Some(Old::Kiosk { action, server }) => Start::Kiosk { action, server },
        None => Start::Window { server: cli.server, fullscreen: cli.fullscreen },
    }
}

fn main() {
    // Before anything can update the program file (audit B1).
    let _ = update::program_path();
    if let Err(e) = run() {
        eprintln!("Error: {e:#}");
        std::process::exit(1);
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
    let start = start_of(Cli::parse());
    update::cleanup_old();
    match start {
        Start::Kiosk { action, server } => kiosk::run(&action, server.as_deref()),
        Start::Window { server: None, fullscreen } => gui::run(None, fullscreen),
        Start::Window { server: Some(name), fullscreen } => {
            let cfg = ClientConfig::load()?;
            let s: ServerEntry = cfg
                .find(Some(&name))
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("no saved server '{name}': add it in the window (Add server)"))?;
            gui::run(Some(s), fullscreen)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(args: &[&str]) -> Result<Start, clap::Error> {
        Cli::try_parse_from(std::iter::once("tapkvm-client").chain(args.iter().copied())).map(start_of)
    }

    /// D144: a window program: a server and full screen are all it is
    /// started with; the commands of the old command-line client are gone.
    #[test]
    fn it_starts_the_window_with_a_server_and_full_screen() {
        let w = |server: Option<&str>, fullscreen| Start::Window { server: server.map(String::from), fullscreen };
        assert_eq!(start(&[]).unwrap(), w(None, false));
        assert_eq!(start(&["box.local"]).unwrap(), w(Some("box.local"), false));
        assert_eq!(start(&["--fullscreen", "Rack DVR"]).unwrap(), w(Some("Rack DVR"), true));
        for gone in [&["add", "box.local"][..], &["record", "--duration", "5"], &["update"], &["servers", "x"], &["discover", "x"]] {
            let s = start(gone);
            assert!(!matches!(s, Ok(Start::Kiosk { .. })), "{gone:?}");
            assert!(s.is_err() || matches!(s, Ok(Start::Window { .. })), "{gone:?}");
        }
        assert!(start(&["record", "--duration", "5"]).is_err(), "no recording from the command line");
    }

    /// Entries written by 1.0.14 and before keep working after an update:
    /// a Mac's LaunchAgent runs `play --fullscreen SERVER`, a Windows "Run"
    /// entry `kiosk run SERVER`.
    #[test]
    fn entries_of_older_versions_still_start_it() {
        assert_eq!(
            start(&["play", "--fullscreen", "box.local"]).unwrap(),
            Start::Window { server: Some("box.local".into()), fullscreen: true }
        );
        assert_eq!(start(&["kiosk", "run", "box.local"]).unwrap(), Start::Kiosk { action: "run".into(), server: Some("box.local".into()) });
    }

    #[test]
    fn help_lists_only_what_people_use() {
        let help = <Cli as clap::CommandFactory>::command().render_help().to_string();
        assert!(help.contains("--fullscreen") && help.contains("[SERVER]"), "{help}");
        for hidden in ["play", "kiosk", "record", "update", "add"] {
            assert!(!help.contains(&format!("  {hidden} ")), "{hidden} listed:\n{help}");
        }
    }
}
