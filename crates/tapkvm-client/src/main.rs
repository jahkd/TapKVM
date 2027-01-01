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
use tapkvm_proto::audio_out;
#[cfg(any(feature = "gui", test))]
mod avsync;
#[cfg(feature = "gui")]
mod computer;
mod config;
#[cfg(feature = "gui")]
mod decode;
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
// The Mac app replaced as a whole from its disk image (D198).
mod local_time;
mod mac_bundle;
#[cfg(test)]
mod moved_tests;
mod net;
// The update of a .deb or .rpm by the root service of the package (D198).
#[cfg(all(target_os = "linux", feature = "gui"))]
mod package_update;
// Pairing links, with the tunnel of the box (D176).
#[cfg(any(feature = "gui", test))]
mod pairing;
#[cfg(feature = "gui")]
mod png;
mod tls;
// The colours of the clients (android/DESIGN.md), tested here on the host.
#[cfg(feature = "gui")]
mod touch_theme;
mod update;
// When the window client checks for updates and installs them by itself (D170).
#[cfg(feature = "gui")]
mod auto_update;
mod touch;
#[cfg(all(windows, feature = "gui"))]
mod winconsole;
#[cfg(windows)]
mod wininstall;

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
    /// The look of the window that a restart replaces (`gui::Resume`, D198; not listed).
    #[arg(long, hide = true)]
    resume_window: Option<String>,
    /// How entries written by 1.0.14 and before, and the services, start it (not listed).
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
    /// What the update service of a .deb or .rpm runs (D198).
    #[command(hide = true)]
    PackageUpdate { what: Vec<String> },
    /// The graphics chip in a process of its own (`decode::worker`).
    #[command(hide = true)]
    VideoDecoder { pass_over: usize },
}

/// What to start.
#[derive(Debug, PartialEq)]
enum Start {
    Window { server: Option<String>, fullscreen: bool },
    Kiosk { action: String, server: Option<String> },
    PackageUpdate(Vec<String>),
    VideoDecoder(usize),
}

fn start_of(cli: Cli) -> Start {
    match cli.old {
        Some(Old::Play { server, fullscreen }) => Start::Window { server: server.or(cli.server), fullscreen: fullscreen || cli.fullscreen },
        Some(Old::Kiosk { action, server }) => Start::Kiosk { action, server },
        Some(Old::PackageUpdate { what }) => Start::PackageUpdate(what),
        Some(Old::VideoDecoder { pass_over }) => Start::VideoDecoder(pass_over),
        None => Start::Window { server: cli.server, fullscreen: cli.fullscreen },
    }
}

/// The saved server called `name` in the settings file `p`, and what to say about
/// that file (one that does not read is moved aside, never written over).
fn named_server(p: &std::path::Path, name: &str) -> (Option<ServerEntry>, Option<String>) {
    let (cfg, said) = ClientConfig::load_or_recover(p);
    match cfg.find(Some(name)).cloned() {
        Some(s) => (Some(s), said),
        // The saved servers did not read: the server list, with the message.
        None if said.is_some() => (None, said),
        // An error would only end the program, and a service would start it again for ever.
        None => (None, Some(format!("The box '{name}' is not on the list. Add it, or turn off Full screen at login in Preferences."))),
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

/// The box and the window that this run opens: what the client before it left, else the arguments.
fn opens(kept: bool, left: &std::path::Path, name: Option<String>, resume: Option<gui::Resume>) -> (Option<String>, Option<gui::Resume>) {
    match kept.then(|| gui::Handover::take(left)).flatten() {
        Some(h) => (h.server, Some(h.resume)),
        None => (name, resume),
    }
}

fn run() -> anyhow::Result<()> {
    #[cfg(all(windows, feature = "gui"))]
    winconsole::attach();
    #[cfg(windows)]
    if let Ok(exe) = std::env::current_exe() {
        wininstall::note_version(&exe);
    }
    let _ = tapkvm_reach::tls::provider().install_default();
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    let resume = cli.resume_window.as_deref().and_then(gui::Resume::parse);
    let start = start_of(cli);
    tapkvm_reach::route::set_finder(std::sync::Arc::new(|fp, full| discover::find(fp, full).unwrap_or_default()));
    let (name, display) = match start {
        Start::Kiosk { action, server } => return kiosk::run(&action, server.as_deref()),
        #[cfg(target_os = "linux")]
        Start::PackageUpdate(what) => return package_update::run(&what),
        #[cfg(not(target_os = "linux"))]
        Start::PackageUpdate(_) => anyhow::bail!("only for the packages of Linux"),
        Start::VideoDecoder(pass_over) => return Ok(decode::worker::run(pass_over)?),
        Start::Window { server, fullscreen } => (server, fullscreen),
    };
    let kept = kiosk::kept();
    // The service starts always the same command; the client before this one left the rest (D198).
    let (name, resume) = opens(kept, &gui::Handover::path(), name, resume);
    let (server, said) = match name {
        Some(name) => named_server(&config::path(), &name),
        None => (None, None),
    };
    // Not at start: a new version that does not run for a minute can still go back (D198).
    std::thread::spawn(|| {
        std::thread::sleep(update::TRIAL);
        update::settled();
    });
    let launch = gui::Launch { display, resume, kept, ..Default::default() };
    let restart = launch.restart.clone();
    gui::run(server, said, launch)?;
    if restart.load(std::sync::atomic::Ordering::Relaxed) {
        std::process::exit(kiosk::RESTART_EXIT);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(args: &[&str]) -> Result<Start, clap::Error> {
        Cli::try_parse_from(std::iter::once("tapkvm-client").chain(args.iter().copied())).map(start_of)
    }

    /// D198: under a service, the box and the window that were open win over the service's own
    /// arguments, also when no box was open.
    #[test]
    fn a_service_opens_what_was_open_before_the_update() {
        let p = std::env::temp_dir().join(format!("tapkvm-opens-{}.json", std::process::id()));
        let window = || {
            gui::Resume::parse(r#"{"size":[900.0,600.0],"pos":null,"maximized":false,"fullscreen":false,"playing":true}"#)
                .expect("a window")
        };
        let leave = |server: Option<&str>| {
            let h = gui::Handover { server: server.map(String::from), resume: window() };
            std::fs::write(&p, serde_json::to_string(&h).unwrap()).unwrap();
        };
        let args = || Some("service-box".to_string());
        leave(Some("other-box"));
        let (name, resume) = opens(false, &p, args(), None);
        assert!(name == args() && resume.is_none() && p.exists(), "without a service, the file is not read");
        let (name, resume) = opens(true, &p, args(), None);
        assert!(name.as_deref() == Some("other-box") && resume.is_some() && !p.exists());
        leave(None);
        assert!(opens(true, &p, args(), None).0.is_none(), "the list was open");
        assert_eq!(opens(true, &p, args(), Some(window())).0, args(), "nothing was left");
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

    /// D198: a restart after an update hands the window over, with an argument that is not listed.
    #[test]
    fn a_restart_hands_the_window_over() {
        let c = Cli::try_parse_from(["tapkvm-client", "--fullscreen", "--resume-window", "{}", "192.0.2.7:443"]).unwrap();
        assert_eq!((c.resume_window.as_deref(), c.fullscreen, c.server.as_deref()), (Some("{}"), true, Some("192.0.2.7:443")));
        assert!(!<Cli as clap::CommandFactory>::command().render_help().to_string().contains("resume"));
    }

    /// The process for the graphics chip: the app starts it, and the help does not list it.
    #[test]
    fn the_video_decoder_is_a_hidden_command() {
        assert_eq!(start(&["video-decoder", "1"]).unwrap(), Start::VideoDecoder(1));
        assert!(start(&["video-decoder"]).is_err());
        assert!(!<Cli as clap::CommandFactory>::command().render_help().to_string().contains("video-decoder"));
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

    /// Started with a server name (a shortcut, the full-screen screen) and a settings
    /// file that does not read: the window opens and says so, as with no name. It
    /// ended with one line on the error output, which a window program does not show. The
    /// same for a box that was forgotten since.
    #[test]
    fn a_settings_file_that_does_not_read_opens_the_window_also_for_a_named_server() {
        let d = fake_server::tmp("named-server");
        let p = d.join("client.toml");
        let broken = "[[servers]]\nname = \"pi\"\naddress = 12\n";
        std::fs::write(&p, broken).unwrap();
        let (server, said) = named_server(&p, "pi");
        assert_eq!(server, None, "the server list");
        assert!(said.as_deref().is_some_and(|m| m.contains("could not be read") && m.contains("client.toml.bad-")), "{said:?}");
        let kept = config::damaged_copies(&p);
        assert_eq!(kept.len(), 1, "moved aside: {kept:?}");
        assert_eq!(std::fs::read_to_string(&kept[0]).unwrap(), broken, "as it was");
        // A file that reads: the server, or that it is not saved.
        let mut cfg = ClientConfig::default();
        cfg.upsert(ServerEntry { name: "pi".into(), address: "10.0.0.5".into(), ..Default::default() });
        cfg.save_to(&p).unwrap();
        let (server, said) = named_server(&p, "pi");
        assert_eq!((server.map(|s| s.address), said), (Some("10.0.0.5".into()), None));
        // Not saved any more: the window opens with the list and says so. An error ended the
        // program, and the full-screen service started it again every 3 seconds for ever.
        let (server, said) = named_server(&p, "other");
        assert_eq!(server, None);
        assert!(said.is_some_and(|m| m.contains("'other' is not on the list") && m.contains("Full screen at login")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn help_lists_only_what_people_use() {
        let help = <Cli as clap::CommandFactory>::command().render_help().to_string();
        assert!(help.contains("--fullscreen") && help.contains("[SERVER]"), "{help}");
        for hidden in ["play", "kiosk", "package-update", "video-decoder", "record", "update", "add"] {
            assert!(!help.contains(&format!("  {hidden} ")), "{hidden} listed:\n{help}");
        }
    }
}
