//! tapkvm-player: shows one TapKVM box full screen on HDMI, with no desktop
//! (D194). For the Raspberry Pi Zero W, where the window client cannot run.
//! Picture only: no sound, no keyboard, no mouse.

// The client's own modules, of which this uses a part.
#![allow(dead_code)]

#[path = "../config.rs"]
mod config;
#[path = "../discover.rs"]
mod discover;
#[cfg(test)]
#[path = "../tests/fake_server.rs"]
mod fake_server;
#[path = "../github_update.rs"]
mod github_update;
#[path = "../net.rs"]
mod net;
#[path = "../pairing.rs"]
mod pairing;
#[path = "../player.rs"]
mod player;
#[path = "../tls.rs"]
mod tls;
#[path = "../update.rs"]
mod update;

use clap::{Parser, Subcommand};
use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

/// The account of the service, which owns the saved box.
const ACCOUNT: &str = "tapkvm-player";
const SETTINGS: &str = "/var/lib/tapkvm-player/client.toml";
/// The exit code after which the service does not start again (EX_CONFIG).
const NEEDS_A_PERSON: u8 = 78;

#[derive(Parser)]
#[command(name = "tapkvm-player", version, about = "Shows one TapKVM box full screen, with no desktop")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Clone, Copy, PartialEq, Debug)]
enum Cmd {
    /// Pair with a box. Asks for the pairing link of its admin page.
    Pair,
    /// Show the paired box (the service runs this).
    Run,
    /// Say which box is paired.
    Status,
    /// Forget the paired box.
    Forget,
    /// Install the newest version from GitHub, after a check of its signature.
    Update,
}

fn settings() -> PathBuf {
    std::env::var_os("TAPKVM_CLIENT_CONFIG").map_or_else(|| SETTINGS.into(), PathBuf::from)
}

fn is_root() -> bool {
    std::fs::metadata("/proc/self").is_ok_and(|m| std::os::unix::fs::MetadataExt::uid(&m) == 0)
}

/// Root must not make files that the service cannot read: these commands run as its account.
fn as_the_service(cmd: Cmd) -> Option<std::process::Command> {
    if !is_root() || cmd == Cmd::Update || std::env::var_os("TAPKVM_CLIENT_CONFIG").is_some() {
        return None;
    }
    let mut c = std::process::Command::new("runuser");
    c.args(["-u", ACCOUNT, "--", "/usr/bin/tapkvm-player"]).arg(format!("{cmd:?}").to_lowercase());
    Some(c)
}

fn main() -> std::process::ExitCode {
    let cmd = Cli::parse().cmd;
    if let Some(mut c) = as_the_service(cmd) {
        let e = std::os::unix::process::CommandExt::exec(&mut c);
        eprintln!("Error: cannot change to the account {ACCOUNT}: {e}");
        return 1.into();
    }
    let level = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,mdns_sd=error".into());
    // The journal adds the time.
    tracing_subscriber::fmt().with_env_filter(level).with_writer(std::io::stderr).without_time().with_target(false).with_ansi(false).init();
    let _ = tapkvm_reach::tls::provider().install_default();
    tapkvm_reach::route::set_finder(std::sync::Arc::new(|fp, full| discover::find(fp, full).unwrap_or_default()));
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build();
    match rt.map_err(anyhow::Error::from).and_then(|rt| rt.block_on(run(cmd))) {
        Ok(()) => 0.into(),
        Err(e) => {
            eprintln!("Error: {e:#}");
            if e.downcast_ref::<player::Refused>().is_some() { NEEDS_A_PERSON.into() } else { 1.into() }
        }
    }
}

async fn run(cmd: Cmd) -> anyhow::Result<()> {
    let file = settings();
    match cmd {
        Cmd::Run => {
            let (stop, stop_rx) = tokio::sync::watch::channel(false);
            tokio::spawn(async move {
                use tokio::signal::unix::{SignalKind, signal};
                let (Ok(mut term), Ok(mut int)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else { return };
                tokio::select! { _ = term.recv() => {} _ = int.recv() => {} }
                let _ = stop.send(true);
            });
            player::run(player::Options::new(file), stop_rx).await
        }
        Cmd::Pair => {
            if std::io::stdin().is_terminal() {
                eprintln!("On the admin page of the box: Clients & users, Add a client. Copy the pairing link.");
                eprint!("Pairing link: ");
                let _ = std::io::stderr().flush();
            }
            let mut link = String::new();
            std::io::stdin().lock().read_line(&mut link)?;
            let b = player::pair(&file, &link).await?;
            println!("Paired with {} as {}.", b.name, b.username);
            println!("Start the player, also after each restart: sudo systemctl enable --now tapkvm-player");
            println!("If it runs already: sudo systemctl restart tapkvm-player");
            Ok(())
        }
        Cmd::Status => {
            let b = player::saved_box(&file)?;
            println!("Box: {}\nAddress: {}\nCertificate: {}", b.name, b.address, tls::pretty(&b.fingerprint));
            println!("The service: systemctl status tapkvm-player");
            Ok(())
        }
        Cmd::Update => {
            anyhow::ensure!(is_root(), "the update needs root: sudo tapkvm-player update");
            let repo =
                github_update::repo_for(&config::AppPrefs::default()).ok_or_else(|| anyhow::anyhow!("updates from GitHub are off"))?;
            let exe = std::env::current_exe()?;
            let Some(offer) = github_update::check(&repo, &exe).await? else {
                println!("Version {} is the newest.", update::CURRENT_VERSION);
                return Ok(());
            };
            // Only root can write here, so nobody can change the package between the check and the install.
            let folder = std::path::Path::new("/var/cache/tapkvm-player");
            let github_update::Installed::Downloaded { path, .. } = github_update::install_to(&offer, &exe, folder).await? else {
                anyhow::bail!("this copy is not from a package: install the package of the new version");
            };
            println!("Version {}: the signature is good. Installing it.", offer.version);
            let ok = tokio::process::Command::new("apt-get").args(["install", "-y"]).arg(&path).status().await?.success();
            let _ = std::fs::remove_file(&path);
            anyhow::ensure!(ok, "apt could not install {}", path.display());
            Ok(())
        }
        Cmd::Forget => {
            let mut c = config::ClientConfig::load_from(&file)?;
            c.servers.clear();
            c.default = None;
            c.save_to(&file)?;
            println!("The box is forgotten here. The player leaves the screen. Remove this device on the admin page of the box too.");
            Ok(())
        }
    }
}
