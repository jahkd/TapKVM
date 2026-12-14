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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// Stop with [`LeftFullscreen`] when Esc is pressed on a keyboard (the
    /// full-screen player has no window of its own to take keys, D142).
    pub leave_on_esc: bool,
    /// Where the keyboards are (`/dev/input`).
    pub input_dir: std::path::PathBuf,
}

/// The full-screen player stopped because Esc was pressed (`--leave-on-esc`):
/// the caller opens the viewer window instead.
#[derive(Debug)]
pub struct LeftFullscreen;
impl std::fmt::Display for LeftFullscreen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Esc pressed: leaving full screen")
    }
}
impl std::error::Error for LeftFullscreen {}

/// The hardware player (`gst-launch-1.0`) could not start or stopped by
/// itself. `play` exits with code 3 for it, and only that counts towards the
/// kiosk's software viewer: a refused sign-in or a kick is not a hardware
/// failure (1.0.15).
#[derive(Debug)]
pub struct PlayerFailed(pub String);
impl std::fmt::Display for PlayerFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for PlayerFailed {}
fn player_failed(e: anyhow::Error) -> anyhow::Error {
    anyhow::Error::new(PlayerFailed(format!("{e:#}")))
}

/// Stream events queued for the hardware player before it counts as behind
/// (about two seconds of video and sound).
const BEHIND: usize = 120;

/// What to do with one video frame for the hardware player.
#[derive(Debug, PartialEq)]
enum Pass {
    Write,
    Drop,
    /// Drop it, and ask the box for a keyframe (once per catch-up).
    DropAndAskKey,
}

/// Keyframe gate of the hardware player: nothing before a keyframe, and when
/// the player falls behind, a skip to the next keyframe instead of a queue
/// without limit.
#[derive(Default)]
struct VideoGate {
    have_key: bool,
    asked: bool,
}

impl VideoGate {
    fn pass(&mut self, keyframe: bool, discontinuity: bool, backlog: usize) -> Pass {
        if discontinuity {
            self.have_key = false;
        }
        if keyframe {
            self.have_key = true;
            self.asked = false;
            return Pass::Write;
        }
        if self.have_key && backlog > BEHIND {
            self.have_key = false;
            self.asked = true;
            return Pass::DropAndAskKey;
        }
        if self.have_key { Pass::Write } else { Pass::Drop }
    }
}

/// Esc presses from Linux input events (`struct input_event`): its type, code
/// and value follow the time stamp, which is 16 bytes on 64-bit systems and 8
/// on 32-bit ones. Every other key is ignored and nothing is kept.
pub(crate) fn esc_pressed(event: &[u8]) -> bool {
    const EV_KEY: u16 = 1;
    const KEY_ESC: u16 = 1;
    let t = if cfg!(target_pointer_width = "64") { 16 } else { 8 };
    if event.len() < t + 8 {
        return false;
    }
    let ty = u16::from_ne_bytes([event[t], event[t + 1]]);
    let code = u16::from_ne_bytes([event[t + 2], event[t + 3]]);
    let value = i32::from_ne_bytes([event[t + 4], event[t + 5], event[t + 6], event[t + 7]]);
    ty == EV_KEY && code == KEY_ESC && value == 1
}

/// Watches every keyboard the user may read (/dev/input/event*: the `input`
/// group on Raspberry Pi OS) for Esc, without taking the keys from anyone.
/// Said when no keyboard can be read: Esc then can't leave full screen (D142).
fn no_keyboard_note(dir: &std::path::Path) -> String {
    format!(
        "--leave-on-esc: no keyboard can be read in {} here, so Esc can't leave full screen (Alt+F4 still closes the player). \
         Add the user to the input group (sudo usermod -aG input $USER, then log in again), or use the viewer window \
         (the kiosk's default: no TAPKVM_KIOSK_PLAYER=hardware in ~/.config/tapkvm/viewer-kiosk.env)",
        dir.display()
    )
}

/// Esc presses from the keyboards in an input folder, and how many are read now.
struct EscWatch {
    rx: mpsc::UnboundedReceiver<()>,
    readers: Arc<std::sync::Mutex<Readers>>,
}

#[derive(Default)]
struct Readers {
    /// Devices a reader thread was started for (by name).
    claimed: std::collections::HashSet<std::path::PathBuf>,
    /// Of those, the ones that opened and are being read.
    open: std::collections::HashSet<std::path::PathBuf>,
    /// Devices whose reading ended (unplugged), by name and identity, so the
    /// same one isn't read again; a new device at that name is.
    ended: std::collections::HashSet<(std::path::PathBuf, String)>,
}

impl EscWatch {
    fn readers(&self) -> usize {
        self.readers.lock().unwrap().open.len()
    }
}

/// A device file's identity: a new device at the same name differs.
fn identity(p: &std::path::Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(format!("{}:{}:{}.{}", m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
    }
    #[cfg(not(unix))]
    Some(format!("{:?}", m.modified().ok()))
}

/// Watch every readable keyboard in `dir` for Esc, also ones plugged in later:
/// the folder is looked at again every 2 s; a keyboard that is unplugged is
/// dropped. Only `event*` devices are opened.
fn watch_escape(dir: &std::path::Path) -> EscWatch {
    watch_escape_every(dir, Duration::from_secs(2))
}

fn watch_escape_every(dir: &std::path::Path, every: Duration) -> EscWatch {
    let (tx, rx) = mpsc::unbounded_channel();
    let readers = Arc::new(std::sync::Mutex::new(Readers::default()));
    let w = EscWatch { rx, readers: readers.clone() };
    scan_once(dir, &tx, &readers);
    // Give the devices found a moment to open before saying none could be.
    let t0 = Instant::now();
    while w.readers() < readers.lock().unwrap().claimed.len() && t0.elapsed() < Duration::from_millis(200) {
        std::thread::sleep(Duration::from_millis(5));
    }
    if w.readers() == 0 {
        eprintln!("{}", no_keyboard_note(dir));
    }
    let dir = dir.to_path_buf();
    std::thread::spawn(move || {
        while !tx.is_closed() {
            std::thread::sleep(every);
            scan_once(&dir, &tx, &readers);
        }
    });
    w
}

fn scan_once(dir: &std::path::Path, tx: &mpsc::UnboundedSender<()>, readers: &Arc<std::sync::Mutex<Readers>>) {
    let size = if cfg!(target_pointer_width = "64") { 24 } else { 16 };
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if !e.file_name().to_string_lossy().starts_with("event") {
            continue;
        }
        let path = e.path();
        let Some(id) = identity(&path) else { continue };
        {
            let mut r = readers.lock().unwrap();
            if r.claimed.contains(&path) || r.ended.contains(&(path.clone(), id.clone())) {
                continue;
            }
            r.claimed.insert(path.clone());
        }
        let (tx, readers) = (tx.clone(), readers.clone());
        // Opened in the reader's own thread: a device can take its time.
        std::thread::spawn(move || {
            use std::io::Read;
            let opened = std::fs::File::open(&path);
            if let Ok(mut f) = opened {
                readers.lock().unwrap().open.insert(path.clone());
                let mut buf = vec![0u8; size];
                while f.read_exact(&mut buf).is_ok() {
                    if esc_pressed(&buf) && tx.send(()).is_err() {
                        break;
                    }
                }
                readers.lock().unwrap().ended.insert((path.clone(), id));
            }
            let mut r = readers.lock().unwrap();
            r.open.remove(&path);
            r.claimed.remove(&path);
        });
    }
}

fn spawn_gst(gst: &str, pipeline: &str) -> anyhow::Result<tokio::process::Child> {
    let args: Vec<&str> = std::iter::once("-q").chain(pipeline.split(' ').filter(|s| !s.is_empty())).collect();
    Ok(tokio::process::Command::new(gst).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).kill_on_drop(true).spawn()?)
}

/// The video player, with its messages passed on and watched: GStreamer says
/// "Output window was closed" when someone closed its window (Alt+F4, the
/// desktop's close button). That is a deliberate quit, not a crash (D133).
fn spawn_video(gst: &str, pipeline: &str, closed: &Arc<AtomicBool>) -> anyhow::Result<tokio::process::Child> {
    let args: Vec<&str> = std::iter::once("-q").chain(pipeline.split(' ').filter(|s| !s.is_empty())).collect();
    let mut c = tokio::process::Command::new(gst)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    if let Some(err) = c.stderr.take() {
        let closed = closed.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncBufReadExt;
            let mut lines = tokio::io::BufReader::new(err).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                if window_closed(&l) {
                    closed.store(true, Ordering::Relaxed);
                }
                eprintln!("{l}");
            }
        });
    }
    Ok(c)
}

fn window_closed(gst_message: &str) -> bool {
    gst_message.contains("Output window was closed")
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
/// The GStreamer sound pipeline (D134). Audio comes in bursts on Wi-Fi (it
/// waits behind video keyframes on the same connection), so a queue holds
/// 150 ms before the sink: the sink is fed steadily instead of running dry
/// and clicking after every burst. `opusdec plc=true` conceals a gap.
pub fn audio_pipeline(sink: &str) -> String {
    format!(
        "fdsrc fd=0 ! oggdemux ! opusdec plc=true ! audioconvert ! audioresample \
         ! queue max-size-buffers=0 max-size-bytes=0 max-size-time=1000000000 min-threshold-time=150000000 \
         ! {sink} sync=false"
    )
}

pub async fn play_gst(server: ServerEntry, o: GstOptions) -> anyhow::Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (stop_tx, stop_rx) = watch::channel(false);
    tokio::spawn(net::run_stream(server, tx, out_rx, stop_rx));

    let video_pipe = format!("fdsrc fd=0 ! h264parse ! {} ! {} sync=false", o.video_decoder, o.video_sink);
    let audio_pipe = audio_pipeline(&o.audio_sink);
    let closed = Arc::new(AtomicBool::new(false));
    let mut video = spawn_video(&o.gst_launch, &video_pipe, &closed).map_err(player_failed)?;
    let mut vin = video.stdin.take().unwrap();
    let mut audio = if o.audio { Some(spawn_gst(&o.gst_launch, &audio_pipe).map_err(player_failed)?) } else { None };
    let mut ain = audio.as_mut().and_then(|a| a.stdin.take());
    let mut ogg = OggOpusWriter::new(Vec::new(), 2);
    let mut gate = VideoGate::default();
    let mut status = (InputState::Starting, AudioState::Unavailable);
    let mut last_hint: Option<String> = None;
    // The picture size the running player was given. The box changes it with
    // the quality level and with the source; a hardware player (v4l2h264dec)
    // kept drawing into the old size, half the picture cut off, until it was
    // restarted by hand. So the player is started afresh when it changes (D133).
    let mut size: Option<(u32, u32)> = None;
    let mut esc = if o.leave_on_esc { Some(watch_escape(&o.input_dir)) } else { None };

    loop {
        tokio::select! {
            Some(()) = async { match esc.as_mut() { Some(w) => w.rx.recv().await, None => std::future::pending().await } } => {
                eprintln!("Esc: leaving full screen");
                let _ = stop_tx.send(true);
                drop(vin);
                let _ = video.start_kill();
                let _ = tokio::time::timeout(Duration::from_secs(2), video.wait()).await;
                return Err(anyhow::Error::new(LeftFullscreen));
            }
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
                        if restart_for(&mut size, v.width, v.height) {
                            eprintln!("picture size changed: starting the video player again");
                            drop(vin);
                            let _ = video.start_kill();
                            let _ = tokio::time::timeout(Duration::from_secs(2), video.wait()).await;
                            video = spawn_video(&o.gst_launch, &video_pipe, &closed).map_err(player_failed)?;
                            vin = video.stdin.take().unwrap();
                            gate = VideoGate::default();
                        }
                    }
                    StreamEvent::Video { keyframe, discontinuity, data, .. } => {
                        match gate.pass(keyframe, discontinuity, rx.len()) {
                            Pass::Write => {}
                            Pass::Drop => continue,
                            Pass::DropAndAskKey => {
                                eprintln!("the player fell behind: skipping to the next keyframe");
                                let _ = out_tx.send(Control::RequestKeyframe);
                                continue;
                            }
                        }
                        if vin.write_all(&data).await.is_err() {
                            let _ = tokio::time::timeout(Duration::from_secs(2), video.wait()).await;
                            tokio::time::sleep(Duration::from_millis(200)).await; // its last messages
                            if closed.load(Ordering::Relaxed) {
                                eprintln!("the player window was closed: quitting");
                                break;
                            }
                            return Err(player_failed(anyhow::anyhow!("video player (gst-launch) exited — check --video-sink / --video-decoder")));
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
            st = video.wait() => {
                tokio::time::sleep(Duration::from_millis(200)).await; // its last messages
                if closed.load(Ordering::Relaxed) {
                    eprintln!("the player window was closed: quitting");
                    let _ = stop_tx.send(true);
                    return Ok(());
                }
                let _ = stop_tx.send(true);
                return Err(player_failed(anyhow::anyhow!("video player (gst-launch) exited ({}) — check --video-sink / --video-decoder", st.map(|s| s.to_string()).unwrap_or_default())));
            }
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    let _ = stop_tx.send(true);
    drop(vin);
    let _ = tokio::time::timeout(Duration::from_secs(2), video.wait()).await;
    Ok(())
}

/// Does the running player need starting again for a stream of `w`×`h`?
/// The first size is just noted; a 0×0 (no picture yet) changes nothing.
fn restart_for(size: &mut Option<(u32, u32)>, w: u32, h: u32) -> bool {
    if w == 0 || h == 0 {
        return false;
    }
    let changed = size.is_some_and(|s| s != (w, h));
    *size = Some((w, h));
    changed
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

#[cfg(test)]
mod tests {
    /// 1.0.15: when the player falls behind (more than `BEHIND` stream
    /// events queued), frames are dropped up to the next keyframe instead of
    /// queueing without limit (delay and memory grew on a 1 GB Pi), and a
    /// keyframe is asked for once.
    #[test]
    fn a_player_that_falls_behind_skips_to_the_next_keyframe() {
        let mut g = VideoGate::default();
        assert_eq!(g.pass(false, false, 0), Pass::Drop, "nothing before the first keyframe");
        assert_eq!(g.pass(true, false, 0), Pass::Write);
        assert_eq!(g.pass(false, false, 5), Pass::Write);
        assert_eq!(g.pass(false, false, BEHIND + 1), Pass::DropAndAskKey, "behind: ask once");
        assert_eq!(g.pass(false, false, 0), Pass::Drop, "still waiting for a keyframe");
        assert_eq!(g.pass(false, false, BEHIND + 1), Pass::Drop, "asked already");
        assert_eq!(g.pass(true, false, BEHIND + 1), Pass::Write, "a keyframe is written even with a backlog");
        assert_eq!(g.pass(false, true, 0), Pass::Drop, "a discontinuity waits for a keyframe");
    }

    use super::*;

    pub(super) fn event(ty: u16, code: u16, value: i32) -> Vec<u8> {
        let mut e = vec![0u8; if cfg!(target_pointer_width = "64") { 16 } else { 8 }];
        e.extend(ty.to_ne_bytes());
        e.extend(code.to_ne_bytes());
        e.extend(value.to_ne_bytes());
        e
    }

    /// D142: only a press of Esc counts; its release, repeats, other keys,
    /// other event types and short reads don't.
    #[test]
    fn only_an_esc_press_leaves_full_screen() {
        assert!(esc_pressed(&event(1, 1, 1)));
        assert!(!esc_pressed(&event(1, 1, 0)), "release");
        assert!(!esc_pressed(&event(1, 1, 2)), "auto-repeat");
        assert!(!esc_pressed(&event(1, 30, 1)), "the A key");
        assert!(!esc_pressed(&event(2, 1, 1)), "a mouse movement");
        assert!(!esc_pressed(&event(1, 1, 1)[..10]));
    }

    fn esc_bytes() -> Vec<u8> {
        let mut bytes = event(1, 30, 1);
        bytes.extend(event(1, 1, 1));
        bytes
    }

    async fn next(w: &mut EscWatch, within: Duration) -> Option<()> {
        tokio::time::timeout(within, w.rx.recv()).await.ok().flatten()
    }

    async fn readers_become(w: &EscWatch, n: usize) {
        let t0 = Instant::now();
        while w.readers() != n {
            assert!(t0.elapsed() < Duration::from_secs(5), "readers {} (want {n})", w.readers());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Esc on a readable input device reaches the watcher; `mice` and other
    /// names are never opened; a device that can't be opened counts as none.
    #[tokio::test]
    async fn the_watcher_reads_input_devices() {
        let d = std::env::temp_dir().join(format!("tapkvm-esc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("mice"), event(1, 1, 1)).unwrap();
        std::fs::write(d.join("event0"), esc_bytes()).unwrap();
        let mut w = watch_escape_every(&d, Duration::from_millis(20));
        assert_eq!(next(&mut w, Duration::from_secs(5)).await, Some(()));
        // The one Esc only, however often the folder is looked at again.
        assert_eq!(next(&mut w, Duration::from_millis(300)).await, None, "mice is never read, event0 not twice");
        // D142: an event device that can't be opened (no input group) counts as none.
        std::fs::remove_file(d.join("event0")).unwrap();
        std::os::unix::fs::symlink(d.join("gone"), d.join("event1")).unwrap();
        let w = watch_escape_every(&d, Duration::from_millis(20));
        assert_eq!(w.readers(), 0);
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(watch_escape_every(&d, Duration::from_millis(20)).readers(), 0);
    }

    /// Item 6: a keyboard plugged in after the player started is read; a
    /// device is read once, an unplugged one is dropped, and a new one at the
    /// same name is read again.
    #[cfg(unix)]
    #[tokio::test]
    async fn keyboards_plugged_in_later_are_read() {
        let d = std::env::temp_dir().join(format!("tapkvm-esc-late-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut w = watch_escape_every(&d, Duration::from_millis(20));
        assert_eq!(w.readers(), 0, "nothing to read yet");
        // Plugged in later: a fifo stays open like a real device.
        assert!(std::process::Command::new("mkfifo").arg(d.join("event1")).status().unwrap().success());
        let p = d.join("event1");
        // Opening the writing end waits for a reader: in a thread of its own,
        // so a watcher that never looks again fails below instead of hanging.
        let (kb_tx, kb_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || kb_tx.send(std::fs::OpenOptions::new().write(true).open(p).unwrap()));
        readers_become(&w, 1).await;
        let mut kb = kb_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        kb.write_all(&esc_bytes()).unwrap();
        assert_eq!(next(&mut w, Duration::from_secs(5)).await, Some(()), "Esc from the late keyboard");
        // Rescans don't start a second reader for it.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(w.readers(), 1);
        // A second keyboard.
        std::fs::write(d.join("event2"), esc_bytes()).unwrap();
        assert_eq!(next(&mut w, Duration::from_secs(5)).await, Some(()), "Esc from a second keyboard");
        // Unplugged: its reader is dropped.
        drop(kb);
        readers_become(&w, 0).await;
        // A new device at the same name is read again.
        std::fs::remove_file(d.join("event1")).unwrap();
        std::fs::write(d.join("event1"), esc_bytes()).unwrap();
        assert_eq!(next(&mut w, Duration::from_secs(5)).await, Some(()), "the new event1");
        assert_eq!(next(&mut w, Duration::from_millis(200)).await, None, "each device once");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// D142: without a readable keyboard the player says why Esc won't work and how to fix it.
    #[test]
    fn no_readable_keyboard_says_the_way_out() {
        let n = no_keyboard_note(std::path::Path::new("/dev/input"));
        for want in ["/dev/input", "Esc can't leave full screen", "Alt+F4", "usermod -aG input", "TAPKVM_KIOSK_PLAYER=hardware"] {
            assert!(n.contains(want), "{want:?} missing: {n}");
        }
    }

    #[test]
    fn a_closed_player_window_is_a_quit_and_other_errors_are_not() {
        assert!(window_closed("ERROR: from element /GstPipeline:pipeline0/GstWaylandSink:waylandsink0: Output window was closed"));
        assert!(!window_closed("ERROR: from element /GstPipeline:pipeline0/v4l2h264dec0: Could not allocate memory"));
    }

    #[test]
    fn the_sound_pipeline_buffers_before_the_sink() {
        let p = audio_pipeline("alsasink");
        assert!(p.contains("min-threshold-time=150000000"), "{p}");
        assert!(p.contains("opusdec plc=true"), "{p}");
        let q = p.find("queue").unwrap();
        assert!(q < p.find("alsasink sync=false").unwrap(), "the queue sits before the sink: {p}");
        assert!(!p.contains("  "), "one line for gst-launch: {p}");
    }

    #[test]
    fn the_player_starts_again_only_when_the_picture_size_changes() {
        let mut s = None;
        assert!(!restart_for(&mut s, 1280, 1024), "the first size is just noted");
        assert!(!restart_for(&mut s, 1280, 1024), "the same size again (reconnect, new bitrate)");
        assert!(!restart_for(&mut s, 0, 0), "no picture yet");
        assert!(restart_for(&mut s, 900, 720), "quality level with a smaller picture");
        assert!(!restart_for(&mut s, 900, 720));
        assert!(restart_for(&mut s, 1280, 1024), "and back");
    }
}

/// Recording and GStreamer playback against a stand-in box.
#[cfg(test)]
mod server_tests {
    use super::*;
    use crate::fake_server::{self as fake, Reply, Server, Ws};
    use tapkvm_proto::{MediaKind, VideoConfig, flags};

    fn entry(s: &Server) -> ServerEntry {
        let mut e = ServerEntry {
            name: "box".into(),
            address: s.addr.clone(),
            fingerprint: s.fingerprint.clone(),
            username: "viewer".into(),
            token: "tok".into(),
            ..Default::default()
        };
        e.profile.allow_unencrypted_video = false;
        e
    }

    fn stream_box(script: fn(&mut Ws)) -> Server {
        Server::start(move |r| if r.is("GET", "/api/stream") { Reply::ws(script) } else { Reply::json(404, serde_json::json!({})) })
    }

    fn config(w: u32, h: u32) -> Control {
        Control::Config {
            video: Some(VideoConfig { codec: "avc1.640028".into(), width: w, height: h, fps: 30, bitrate_kbps: 3000, level: 0 }),
            audio: None,
        }
    }

    fn status(input: InputState, hint: Option<&str>) -> Control {
        Control::Status { input, audio: AudioState::Active, viewers: 1, level: 0, auto_quality: true, hint: hint.map(Into::into) }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_recording_starts_at_a_keyframe_and_counts_what_came() {
        let s = stream_box(|ws| {
            fake::greet(ws, "1.0.14");
            fake::send(ws, &config(1280, 720));
            fake::send(ws, &status(InputState::Locked, None));
            fake::frame(ws, MediaKind::Video, 0, 1, 0, b"XX"); // no keyframe yet: not saved
            fake::frame(ws, MediaKind::Video, flags::KEYFRAME, 1, 1, b"AAAA");
            fake::frame(ws, MediaKind::Video, 0, 1, 2, b"BB");
            fake::frame(ws, MediaKind::Video, flags::DISCONTINUITY, 2, 3, b"CC"); // a cut: wait for the next keyframe
            fake::frame(ws, MediaKind::Video, flags::KEYFRAME, 2, 4, b"DDDD");
            fake::frame(ws, MediaKind::Audio, 0, 1, 0, &[0xfc, 1, 2]);
            fake::frame(ws, MediaKind::Audio, 0, 1, 20_000, &[0xfc, 3, 4]);
            fake::send(ws, &config(1280, 720));
            fake::send(ws, &status(InputState::Lost, Some("no signal")));
            fake::until_closed(ws);
        });
        let dir = fake::tmp("record");
        let o = RecordOptions {
            video_out: Some(dir.join("v.h264")),
            audio_out: Some(dir.join("a.opus")),
            duration: Some(Duration::from_millis(1500)),
            quiet: false,
        };
        let sum = record(entry(&s), o).await.unwrap();
        assert!(sum.connected && sum.fatal.is_none(), "{sum:?}");
        assert_eq!((sum.video_frames, sum.keyframes, sum.video_bytes, sum.audio_packets), (3, 2, 10, 2), "{sum:?}");
        assert_eq!(sum.generations, vec![1, 2]);
        assert_eq!(sum.resolutions, vec!["1280x720@30".to_string()], "the same size twice is listed once");
        assert_eq!(sum.input_states, vec!["locked".to_string(), "lost".into()]);
        assert_eq!(sum.audio_states, vec!["active".to_string()]);
        assert!(sum.seconds >= 1.4, "{}", sum.seconds);
        assert_eq!(std::fs::read(dir.join("v.h264")).unwrap(), b"AAAABBDDDD");
        assert!(std::fs::read(dir.join("a.opus")).unwrap().starts_with(b"OggS"));
        let json = serde_json::to_value(&sum).unwrap();
        assert_eq!(json["video_frames"], 3, "--summary-json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_recording_ends_on_a_fatal_error_and_counts_disconnects() {
        let s = stream_box(|ws| {
            fake::send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1".into() });
            fake::recv(ws);
            fake::send(ws, &Control::AuthError { reason: "device revoked".into() });
            fake::until_closed(ws);
        });
        let o = RecordOptions { video_out: None, audio_out: None, duration: Some(Duration::from_secs(10)), quiet: true };
        let sum = record(entry(&s), o).await.unwrap();
        assert!(!sum.connected);
        assert_eq!(sum.fatal.as_deref(), Some("sign-in rejected: device revoked (sign in again)"));
        // A full box: tried again, and each loss counted.
        let s = stream_box(|ws| {
            fake::greet(ws, "1");
            fake::send(ws, &Control::Kicked { reason: "server full".into() });
            fake::until_closed(ws);
        });
        let o = RecordOptions { video_out: None, audio_out: None, duration: Some(Duration::from_millis(600)), quiet: false };
        let sum = record(entry(&s), o).await.unwrap();
        assert!(sum.connected && sum.disconnects >= 1 && sum.fatal.is_none(), "{sum:?}");
        // A changed certificate: stopped, and the way to review it named.
        let mut e = entry(&s);
        e.fingerprint = "ab".repeat(32);
        let o = RecordOptions { video_out: None, audio_out: None, duration: Some(Duration::from_secs(10)), quiet: true };
        let sum = record(e, o).await.unwrap();
        assert!(sum.fatal.as_deref().is_some_and(|f| f.contains("certificate changed") && f.contains("tapkvm-client trust")), "{sum:?}");
    }

    /// A stand-in `gst-launch-1.0`: notes its arguments, keeps what it is fed.
    #[cfg(unix)]
    fn fake_gst(dir: &std::path::Path, video: &str, audio: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let d = dir.display();
        let script = format!("#!/bin/sh\necho \"$*\" >> {d}/args\ncase \"$*\" in\n  *oggdemux*) {audio} ;;\n  *) {video} ;;\nesac\n");
        let p = dir.join("gst-launch");
        std::fs::write(&p, script).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.display().to_string()
    }

    fn options(gst: String, audio: bool) -> GstOptions {
        GstOptions {
            gst_launch: gst,
            video_decoder: "decodebin".into(),
            video_sink: "fakesink".into(),
            audio_sink: "fakesink".into(),
            audio,
            leave_on_esc: false,
            input_dir: "/nonexistent".into(),
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn the_player_gets_the_stream_from_a_keyframe_restarts_for_a_new_size_and_a_closed_window_quits() {
        let dir = fake::tmp("gst-play");
        let d = dir.display().to_string();
        // The second video player takes 8 bytes, then its window is closed.
        let video = format!(
            "n=$(cat {d}/args | grep -c h264parse); if [ \"$n\" = 1 ]; then cat > {d}/video1; else head -c 8 > {d}/video2; echo 'ERROR: from element /GstPipeline:pipeline0/GstXImageSink:sink: Output window was closed' >&2; fi"
        );
        let gst = fake_gst(&dir, &video, &format!("cat > {d}/audio"));
        let s = stream_box(|ws| {
            fake::greet(ws, "1.0.14");
            fake::send(ws, &config(0, 0)); // no picture yet: nothing to restart for
            fake::send(ws, &config(1280, 720));
            fake::send(ws, &status(InputState::Locked, None));
            fake::send(ws, &status(InputState::Lost, Some("HDCP")));
            fake::frame(ws, MediaKind::Video, 0, 1, 0, b"XX");
            fake::frame(ws, MediaKind::Video, flags::KEYFRAME, 1, 1, b"AAAA");
            fake::frame(ws, MediaKind::Audio, 0, 1, 0, &[0xfc, 1, 2]);
            std::thread::sleep(Duration::from_millis(300));
            fake::send(ws, &config(1920, 1080));
            fake::frame(ws, MediaKind::Video, flags::KEYFRAME, 1, 2, b"BBBBBBBB");
            fake::until_closed(ws);
        });
        tokio::time::timeout(Duration::from_secs(20), play_gst(entry(&s), options(gst, true))).await.unwrap().unwrap();
        assert_eq!(std::fs::read(dir.join("video1")).unwrap(), b"AAAA", "from the first keyframe");
        assert_eq!(std::fs::read(dir.join("video2")).unwrap(), b"BBBBBBBB", "a new player for the new size");
        let args = std::fs::read_to_string(dir.join("args")).unwrap();
        assert_eq!(args.matches("h264parse").count(), 2, "{args}");
        assert!(args.contains("-q fdsrc fd=0 ! h264parse ! decodebin ! fakesink sync=false"), "{args}");
        assert_eq!(args.matches("oggdemux").count(), 1, "the sound player runs on: {args}");
        assert!(std::fs::read(dir.join("audio")).unwrap().starts_with(b"OggS"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// D142: with --leave-on-esc an Esc press on a keyboard stops the player
    /// (killed, not left running) with LeftFullscreen, which opens the window;
    /// without it Esc is ignored.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn esc_on_a_keyboard_stops_the_full_screen_player() {
        let dir = fake::tmp("gst-esc");
        let d = dir.display().to_string();
        let gst = fake_gst(&dir, &format!("echo $$ > {d}/pid; cat > /dev/null"), "cat > /dev/null");
        let keys = dir.join("input");
        std::fs::create_dir_all(&keys).unwrap();
        let s = stream_box(|ws| {
            fake::greet(ws, "1.0.14");
            fake::send(ws, &config(1280, 720));
            fake::until_closed(ws);
        });
        let mut o = options(gst.clone(), false);
        o.leave_on_esc = true;
        o.input_dir = keys.clone();
        // A fifo stands in for the keyboard: Esc is pressed once the player runs.
        assert!(std::process::Command::new("mkfifo").arg(keys.join("event3")).status().unwrap().success());
        let fifo = keys.join("event3");
        let presser = std::thread::spawn(move || {
            let mut f = std::fs::OpenOptions::new().write(true).open(&fifo).unwrap();
            std::thread::sleep(Duration::from_millis(500));
            use std::io::Write;
            f.write_all(&super::tests::event(1, 30, 1)).unwrap();
            f.write_all(&super::tests::event(1, 1, 1)).unwrap();
            std::thread::sleep(Duration::from_secs(2));
        });
        let e = tokio::time::timeout(Duration::from_secs(20), play_gst(entry(&s), o)).await.unwrap().unwrap_err();
        assert!(e.downcast_ref::<LeftFullscreen>().is_some(), "{e}");
        presser.join().unwrap();
        let pid = std::fs::read_to_string(dir.join("pid")).unwrap();
        assert!(!std::path::Path::new(&format!("/proc/{}", pid.trim())).exists(), "the player was stopped");
        // Without the switch, keyboards aren't read: the player's own end decides.
        let gst = fake_gst(&dir, "exit 3", "exit 0");
        let s = stream_box(|ws| {
            fake::greet(ws, "1");
            fake::until_closed(ws);
        });
        let mut o = options(gst, false);
        o.input_dir = keys;
        let e = tokio::time::timeout(Duration::from_secs(20), play_gst(entry(&s), o)).await.unwrap().unwrap_err();
        assert!(e.downcast_ref::<LeftFullscreen>().is_none(), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_player_that_fails_or_a_box_that_refuses_ends_playback_with_the_reason() {
        let dir = fake::tmp("gst-fail");
        // The player stops by itself without a closed window: an error.
        let gst = fake_gst(&dir, "exit 3", "exit 0");
        let s = stream_box(|ws| {
            fake::greet(ws, "1");
            fake::until_closed(ws);
        });
        let e = tokio::time::timeout(Duration::from_secs(20), play_gst(entry(&s), options(gst, false))).await.unwrap().unwrap_err();
        assert!(e.to_string().contains("video player (gst-launch) exited"), "{e}");
        // 1.0.15: the kiosk counts only this kind of end towards the viewer window.
        assert!(e.downcast_ref::<PlayerFailed>().is_some(), "a failed player is marked as such: {e}");
        assert_eq!(crate::exit_code(&e), 3);
        // The box refuses the token, or shows another certificate.
        let gst = fake_gst(&dir, "cat > /dev/null", "cat > /dev/null");
        let s = stream_box(|ws| {
            fake::send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1".into() });
            fake::recv(ws);
            fake::send(ws, &Control::Kicked { reason: "removed".into() });
            fake::until_closed(ws);
        });
        let e = play_gst(entry(&s), options(gst.clone(), true)).await.unwrap_err();
        assert_eq!(e.to_string(), "disconnected by server: removed");
        assert!(e.downcast_ref::<PlayerFailed>().is_none(), "a kick is not the player failing");
        assert_eq!(crate::exit_code(&e), 1);
        let mut en = entry(&s);
        en.fingerprint = "cd".repeat(32);
        let e = play_gst(en, options(gst, true)).await.unwrap_err();
        assert!(e.downcast_ref::<crate::net::CertChanged>().is_some(), "the CLI asks about it: {e}");
        // No player program at all: the hardware player is unavailable.
        let e = play_gst(entry(&s), options(dir.join("missing").display().to_string(), false)).await.unwrap_err();
        assert!(e.downcast_ref::<PlayerFailed>().is_some(), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn status_in_words() {
        assert_eq!(describe_status(InputState::Locked, AudioState::Active), "playing");
        assert_eq!(describe_status(InputState::Unstable, AudioState::Paused), "buffering (holding last frame), audio paused");
        assert_eq!(
            describe_status(InputState::Lost, AudioState::Unavailable),
            "no HDMI signal at the source (holding last frame), no audio"
        );
        assert_eq!(describe_status(InputState::Starting, AudioState::Disabled), "starting, audio disabled");
    }
}
