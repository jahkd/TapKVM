//! Headless modes (no window, work in any build incl. `--no-default-features`):
//!
//! * [`play_gst`] — play through GStreamer subprocesses. Used on Raspberry Pis,
//!   where `decodebin` picks the hardware H.264 decoder and `kmssink` draws
//!   straight to the HDMI output (no desktop needed). Audio goes through
//!   `oggdemux ! opusdec` to the default sound device.
//! * [`record`] — save the stream to `.h264` / `.opus` files and/or print
//!   statistics. Also the workhorse of the automated tests (`--summary-json`).

use crate::config::ServerEntry;
use crate::net::{self, StreamEvent};
use crate::ogg::OggOpusWriter;
use serde::Serialize;
use std::io::Write;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tapkvm_proto::{AudioState, Control, InputState};
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, watch};

pub struct GstOptions {
    pub gst_launch: String,
    pub video_decoder: String,
    pub video_sink: String,
    pub audio_sink: String,
    pub audio: bool,
}

fn spawn_gst(gst: &str, pipeline: &str) -> anyhow::Result<tokio::process::Child> {
    let args: Vec<&str> = std::iter::once("-q").chain(pipeline.split(' ').filter(|s| !s.is_empty())).collect();
    Ok(tokio::process::Command::new(gst).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).kill_on_drop(true).spawn()?)
}

fn describe_status(input: InputState, audio: AudioState) -> String {
    let i = match input {
        InputState::Locked => "playing",
        InputState::Unstable => "buffering (holding last frame)",
        InputState::Lost => "no HDMI signal at the source (holding last frame)",
        InputState::Starting => "starting",
    };
    let a = match audio {
        AudioState::Active => "",
        AudioState::Paused => ", audio paused",
        AudioState::Unavailable => ", no audio",
        AudioState::Disabled => ", audio disabled",
    };
    format!("{i}{a}")
}

/// Play via GStreamer until Ctrl-C or a fatal error.
pub async fn play_gst(server: ServerEntry, o: GstOptions) -> anyhow::Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_out_tx, out_rx) = mpsc::unbounded_channel();
    let (stop_tx, stop_rx) = watch::channel(false);
    tokio::spawn(net::run_stream(server, tx, out_rx, stop_rx));

    let video_pipe = format!("fdsrc fd=0 ! h264parse ! {} ! {} sync=false", o.video_decoder, o.video_sink);
    let audio_pipe = format!("fdsrc fd=0 ! oggdemux ! opusdec ! audioconvert ! audioresample ! {} sync=false", o.audio_sink);
    let mut video = spawn_gst(&o.gst_launch, &video_pipe)?;
    let mut vin = video.stdin.take().unwrap();
    let mut audio = if o.audio { Some(spawn_gst(&o.gst_launch, &audio_pipe)?) } else { None };
    let mut ain = audio.as_mut().and_then(|a| a.stdin.take());
    let mut ogg = OggOpusWriter::new(Vec::new(), 2);
    let mut have_key = false;
    let mut status = (InputState::Starting, AudioState::Unavailable);
    let mut last_hint: Option<String> = None;

    loop {
        tokio::select! {
            ev = rx.recv() => {
                let Some(ev) = ev else { break };
                match ev {
                    StreamEvent::Connecting { attempt } if attempt > 1 => eprintln!("reconnecting (attempt {attempt})…"),
                    StreamEvent::Connected { server_name, user, .. } => eprintln!("connected to {server_name} as {user}"),
                    StreamEvent::Disconnected { reason, retry_in } => eprintln!("disconnected: {reason}; retrying in {} s (last frame stays on screen)", retry_in.as_secs()),
                    StreamEvent::Fatal(e) => { let _ = stop_tx.send(true); anyhow::bail!(e) }
                    StreamEvent::CertificateChanged { pinned, presented } => {
                        let _ = stop_tx.send(true);
                        return Err(anyhow::Error::new(crate::net::CertChanged { pinned, presented }));
                    }
                    StreamEvent::Control(Control::Status { input, audio, hint, .. }) => {
                        if (input, audio) != status {
                            status = (input, audio);
                            eprintln!("status: {}", describe_status(input, audio));
                        }
                        if hint != last_hint {
                            if let Some(h) = &hint {
                                eprintln!("server diagnosis: {h}");
                            }
                            last_hint = hint;
                        }
                    }
                    StreamEvent::Control(Control::Config { video: Some(v), .. }) => {
                        eprintln!("stream: {}x{} @ {} fps, {} kbps ({})", v.width, v.height, v.fps, v.bitrate_kbps, v.codec);
                    }
                    StreamEvent::Video { keyframe, discontinuity, data, .. } => {
                        if discontinuity { have_key = false; }
                        if !have_key && !keyframe { continue; }
                        have_key = true;
                        if vin.write_all(&data).await.is_err() {
                            anyhow::bail!("video player (gst-launch) exited — check --video-sink / --video-decoder");
                        }
                    }
                    StreamEvent::Audio { data, .. } => {
                        if let Some(a) = ain.as_mut() {
                            ogg.packet(&data)?;
                            let bytes = std::mem::take(ogg.buffer_mut());
                            if a.write_all(&bytes).await.is_err() {
                                eprintln!("audio player exited; continuing without audio");
                                ain = None;
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    let _ = stop_tx.send(true);
    drop(vin);
    let _ = tokio::time::timeout(Duration::from_secs(2), video.wait()).await;
    Ok(())
}

/// Final report of [`record`] (printed as JSON with `--summary-json`).
#[derive(Debug, Default, Serialize)]
pub struct Summary {
    pub connected: bool,
    pub seconds: f64,
    pub video_frames: u64,
    pub keyframes: u64,
    pub video_bytes: u64,
    pub audio_packets: u64,
    pub generations: Vec<u16>,
    pub resolutions: Vec<String>,
    pub input_states: Vec<String>,
    pub audio_states: Vec<String>,
    pub disconnects: u32,
    pub fatal: Option<String>,
}

pub struct RecordOptions {
    pub video_out: Option<std::path::PathBuf>,
    pub audio_out: Option<std::path::PathBuf>,
    pub duration: Option<Duration>,
    pub quiet: bool,
}

/// Record and/or print stats until `duration`, Ctrl-C or a fatal error.
pub async fn record(server: ServerEntry, o: RecordOptions) -> anyhow::Result<Summary> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (stop_tx, stop_rx) = watch::channel(false);
    tokio::spawn(net::run_stream(server, tx, out_rx, stop_rx));

    let mut vfile = o.video_out.as_ref().map(std::fs::File::create).transpose()?.map(std::io::BufWriter::new);
    let mut afile = o.audio_out.as_ref().map(std::fs::File::create).transpose()?.map(|f| OggOpusWriter::new(std::io::BufWriter::new(f), 2));
    let mut s = Summary::default();
    let start = Instant::now();
    let deadline = o.duration.map(|d| tokio::time::Instant::now() + d);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let (mut win_frames, mut win_bytes) = (0u64, 0u64);
    let mut have_key = false;
    let mut status_line = String::new();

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
                        if !o.quiet { eprintln!("connected to {server_name} as {user}"); }
                    }
                    StreamEvent::Disconnected { reason, retry_in } => {
                        s.disconnects += 1;
                        if !o.quiet { eprintln!("disconnected: {reason}; retrying in {} s", retry_in.as_secs()); }
                    }
                    StreamEvent::Fatal(e) => { s.fatal = Some(e); break; }
                    StreamEvent::CertificateChanged { pinned, presented } => {
                        s.fatal = Some(format!("{} — review it with `tapkvm-client trust`", crate::net::CertChanged { pinned, presented }));
                        break;
                    }
                    StreamEvent::Control(Control::Config { video: Some(v), .. }) => {
                        let r = format!("{}x{}@{}", v.width, v.height, v.fps);
                        if s.resolutions.last() != Some(&r) { s.resolutions.push(r); }
                    }
                    StreamEvent::Control(Control::Status { input, audio, viewers, level, .. }) => {
                        let i = format!("{input:?}").to_lowercase();
                        let a = format!("{audio:?}").to_lowercase();
                        if s.input_states.last() != Some(&i) { s.input_states.push(i); }
                        if s.audio_states.last() != Some(&a) { s.audio_states.push(a); }
                        status_line = format!("{} · level {level} · {viewers} viewer(s)", describe_status(input, audio));
                    }
                    StreamEvent::Video { keyframe, discontinuity, generation, data, .. } => {
                        if discontinuity { have_key = false; }
                        if !s.generations.contains(&generation) { s.generations.push(generation); }
                        if !have_key && !keyframe { continue; }
                        have_key = true;
                        s.video_frames += 1;
                        s.keyframes += keyframe as u64;
                        s.video_bytes += data.len() as u64;
                        win_frames += 1;
                        win_bytes += data.len() as u64;
                        if let Some(f) = vfile.as_mut() { f.write_all(&data)?; }
                    }
                    StreamEvent::Audio { data, .. } => {
                        s.audio_packets += 1;
                        if let Some(w) = afile.as_mut() { w.packet(&data)?; }
                    }
                    _ => {}
                }
            }
            _ = tick.tick() => {
                if !o.quiet && s.connected {
                    eprintln!("{:>3} fps  {:>6.2} Mbps  {status_line}", win_frames, win_bytes as f64 * 8.0 / 1e6);
                }
                let _ = out_tx.send(Control::ClientStats { fps: win_frames as f32, dropped: 0, buffer_ms: 0 });
                win_frames = 0;
                win_bytes = 0;
            }
            _ = sleep => break,
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    let _ = stop_tx.send(true);
    if let Some(mut f) = vfile {
        f.flush()?;
    }
    if let Some(w) = afile {
        w.into_inner().flush()?;
    }
    s.seconds = start.elapsed().as_secs_f64();
    Ok(s)
}
