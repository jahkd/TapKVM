//! tapkvm-test-client: a stream client for TapKVM's own tests, never released
//! (D144: the client people use is the window program). The end-to-end test's
//! clients (tests/e2e/e2e.sh, docker/compose.test.yml) sign in with it and
//! record what the box sends, with a summary to check.
//!
//! ```text
//! tapkvm-test-client add HOST[:PORT] (--trust | --fingerprint FP) (--user U --password P | --pair CODE) [--device-name N]
//! tapkvm-test-client record [--duration S] [--video F.h264] [--audio F.ogg] [--summary-json] [--quiet]
//! tapkvm-test-client control
//! ```
//! `scripts/test-compat.sh` also builds this file with the client code of the
//! last release, so it uses only what that code has.
//! Settings: `TAPKVM_CLIENT_CONFIG` (as the client's). Built only with the
//! `test-tools` feature.

// The client's own modules, of which this uses a part.
#![allow(dead_code)]

#[path = "../config.rs"]
mod config;
#[cfg(test)]
#[path = "../tests/fake_server.rs"]
mod fake_server;
#[path = "../net.rs"]
mod net;
#[path = "../ogg.rs"]
mod ogg;
#[path = "../record.rs"]
mod record;
#[path = "../tls.rs"]
mod tls;

use clap::{Parser, Subcommand};
use config::{ClientConfig, ServerEntry};
use net::StreamEvent;
use std::time::{Duration, Instant};
use tapkvm_proto::Control;
use tokio::sync::{mpsc, watch};

#[derive(Parser)]
#[command(name = "tapkvm-test-client", version, about = "TapKVM's test stream client (not released)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Trust the box and sign in; saved in the settings file.
    Add {
        address: String,
        #[arg(long)]
        user: Option<String>,
        #[arg(long, env = "TAPKVM_PASSWORD", hide_env_values = true)]
        password: Option<String>,
        #[arg(long)]
        pair: Option<String>,
        #[arg(long)]
        fingerprint: Option<String>,
        /// Accept the certificate the box presents.
        #[arg(long)]
        trust: bool,
        #[arg(long)]
        device_name: Option<String>,
    },
    /// Watch the saved box, writing what comes to files if asked.
    Record {
        /// Stop after this many seconds (default: until the box ends it).
        #[arg(long)]
        duration: Option<u64>,
        #[arg(long)]
        video: Option<std::path::PathBuf>,
        #[arg(long)]
        audio: Option<std::path::PathBuf>,
        /// Print a JSON summary at the end.
        #[arg(long)]
        summary_json: bool,
        #[arg(long)]
        quiet: bool,
    },
    /// Take control of the saved box, press A, move the pointer and release (scripts/test-compat.sh).
    Control,
}

/// What a recording saw, for the end-to-end test.
#[derive(Debug, Default, serde::Serialize)]
struct Summary {
    connected: bool,
    seconds: f64,
    video_frames: u64,
    keyframes: u64,
    video_bytes: u64,
    audio_packets: u64,
    generations: Vec<u16>,
    resolutions: Vec<String>,
    input_states: Vec<String>,
    audio_states: Vec<String>,
    disconnects: u32,
    fatal: Option<String>,
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let _ = tapkvm_reach::tls::provider().install_default();
    if let Err(e) = run(Cli::parse().cmd).await {
        eprintln!("Error: {e:#}");
        std::process::exit(1);
    }
}

async fn run(cmd: Cmd) -> anyhow::Result<()> {
    match cmd {
        Cmd::Add { address, user, password, pair, fingerprint, trust, device_name } => {
            let mut cfg = ClientConfig::load()?;
            if let Some(d) = device_name {
                cfg.device_name = Some(d);
            }
            let info = net::info(&address, None).await?;
            let fp = match fingerprint.map(|f| tls::normalize_fp(&f)) {
                Some(f) if f == info.fingerprint => f,
                Some(f) => anyhow::bail!("certificate mismatch: expected {f}, the box presented {}", info.fingerprint),
                None if trust => info.fingerprint.clone(),
                None => anyhow::bail!("give --trust or --fingerprint"),
            };
            let device = net::device_info(&cfg.device_name());
            let resp = match (pair, user, password) {
                (Some(code), _, _) => net::pair(&address, &fp, &code, device).await?,
                (None, Some(u), Some(p)) => net::login(&address, &fp, &u, &p, None, device).await?,
                _ => anyhow::bail!("give --pair, or --user and --password"),
            };
            // --trust or --fingerprint accepts the certificate, also a changed one.
            cfg.accept_certificate(&address, &fp);
            cfg.signed_in(ServerEntry {
                name: info.name.clone(),
                address: config::normalize_address(&address),
                fingerprint: fp,
                username: resp.user.clone(),
                token: resp.token,
                device_id: resp.device_id,
                profile: Default::default(),
                tunnel: info.tunnel.clone(),
                ..Default::default()
            });
            cfg.save()?;
            eprintln!("signed in to \"{}\" as {}", info.name, resp.user);
            Ok(())
        }
        Cmd::Control => {
            let cfg = ClientConfig::load()?;
            let server = cfg.find(None).cloned().ok_or_else(|| anyhow::anyhow!("no box saved: add one first"))?;
            control(server).await
        }
        Cmd::Record { duration, video, audio, summary_json, quiet } => {
            let cfg = ClientConfig::load()?;
            let server = cfg.find(None).cloned().ok_or_else(|| anyhow::anyhow!("no box saved: add one first"))?;
            let s = watch_box(server, duration.map(Duration::from_secs), video, audio, quiet).await?;
            if summary_json {
                println!("{}", serde_json::to_string_pretty(&s)?);
            }
            match s.fatal {
                Some(f) => anyhow::bail!(f),
                None => Ok(()),
            }
        }
    }
}

/// The next event that `want` accepts, within 15 s; an end of the stream is an error.
async fn next_event(
    rx: &mut mpsc::UnboundedReceiver<StreamEvent>,
    what: &str,
    want: impl Fn(&StreamEvent) -> bool,
) -> anyhow::Result<StreamEvent> {
    let wait = async {
        while let Some(ev) = rx.recv().await {
            match ev {
                StreamEvent::Fatal(e) => anyhow::bail!("{what}: {e}"),
                StreamEvent::Disconnected { reason, .. } => anyhow::bail!("{what}: disconnected: {reason}"),
                ev if want(&ev) => return Ok(ev),
                _ => {}
            }
        }
        anyhow::bail!("{what}: the stream ended")
    };
    tokio::time::timeout(Duration::from_secs(15), wait).await.map_err(|_| anyhow::anyhow!("{what}: no answer in 15 s"))?
}

async fn control(server: ServerEntry) -> anyhow::Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (out, out_rx) = mpsc::unbounded_channel();
    let (stop, stop_rx) = watch::channel(false);
    tokio::spawn(net::run_stream(server, watch::channel(false).1, tx, out_rx, stop_rx));
    next_event(&mut rx, "video", |e| matches!(e, StreamEvent::Video { keyframe: true, .. })).await?;
    out.send(Control::KvmTake)?;
    next_event(&mut rx, "take control", |e| matches!(e, StreamEvent::Control(Control::KvmState { you: true, .. }))).await?;
    for down in [true, false] {
        out.send(Control::KvmKey { code: "KeyA".into(), down })?;
    }
    out.send(Control::KvmPointer { x: 0.25, y: 0.75, buttons: 0, wheel: 0 })?;
    out.send(Control::KvmRelease)?;
    next_event(&mut rx, "release control", |e| matches!(e, StreamEvent::Control(Control::KvmState { you: false, .. }))).await?;
    let _ = stop.send(true);
    eprintln!("took control, pressed a key, moved the pointer and released");
    Ok(())
}

async fn watch_box(
    server: ServerEntry,
    duration: Option<Duration>,
    video: Option<std::path::PathBuf>,
    audio: Option<std::path::PathBuf>,
    quiet: bool,
) -> anyhow::Result<Summary> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (stop_tx, stop_rx) = watch::channel(false);
    tokio::spawn(net::run_stream(server, watch::channel(false).1, tx, out_rx, stop_rx));
    let mut vfile = video.map(std::fs::File::create).transpose()?.map(std::io::BufWriter::new);
    let mut afile = audio.map(std::fs::File::create).transpose()?.map(|f| ogg::OggOpusWriter::new(std::io::BufWriter::new(f), 2));
    let mut s = Summary::default();
    let start = Instant::now();
    let deadline = duration.map(|d| tokio::time::Instant::now() + d);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut frames = 0u64;
    let mut have_key = false;
    loop {
        let sleep = async {
            match deadline {
                Some(d) => tokio::time::sleep_until(d).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            ev = rx.recv() => {
                let Some(ev) = ev else { break };
                match ev {
                    StreamEvent::Connected { server_name, user, .. } => {
                        s.connected = true;
                        if !quiet { eprintln!("connected to {server_name} as {user}"); }
                    }
                    StreamEvent::Disconnected { reason, .. } => {
                        s.disconnects += 1;
                        if !quiet { eprintln!("disconnected: {reason}"); }
                    }
                    StreamEvent::Fatal(e) => { s.fatal = Some(e); break; }
                    StreamEvent::CertificateChanged { .. } => { s.fatal = Some("the box's certificate changed".into()); break; }
                    StreamEvent::Control(Control::Config { video: Some(v), .. }) => {
                        let r = format!("{}x{}@{}", v.width, v.height, v.fps);
                        if s.resolutions.last() != Some(&r) { s.resolutions.push(r); }
                    }
                    StreamEvent::Control(Control::Status { input, audio, .. }) => {
                        let i = format!("{input:?}").to_lowercase();
                        let a = format!("{audio:?}").to_lowercase();
                        if s.input_states.last() != Some(&i) { s.input_states.push(i); }
                        if s.audio_states.last() != Some(&a) { s.audio_states.push(a); }
                    }
                    StreamEvent::Video { keyframe, discontinuity, generation, data, .. } => {
                        if discontinuity { have_key = false; }
                        if !s.generations.contains(&generation) { s.generations.push(generation); }
                        if !have_key && !keyframe { continue; }
                        have_key = true;
                        s.video_frames += 1;
                        s.keyframes += keyframe as u64;
                        s.video_bytes += data.len() as u64;
                        frames += 1;
                        if let Some(f) = vfile.as_mut() { std::io::Write::write_all(f, &data)?; }
                    }
                    StreamEvent::Audio { data, .. } => {
                        s.audio_packets += 1;
                        if let Some(w) = afile.as_mut() { w.packet(&data)?; }
                    }
                    _ => {}
                }
            }
            _ = tick.tick() => {
                let _ = out_tx.send(Control::ClientStats { fps: frames as f32, dropped: 0, buffer_ms: 0 });
                frames = 0;
            }
            _ = sleep => break,
        }
    }
    let _ = stop_tx.send(true);
    if let Some(mut f) = vfile {
        std::io::Write::flush(&mut f)?;
    }
    if let Some(w) = afile {
        std::io::Write::flush(&mut w.into_inner())?;
    }
    s.seconds = start.elapsed().as_secs_f64();
    Ok(s)
}
