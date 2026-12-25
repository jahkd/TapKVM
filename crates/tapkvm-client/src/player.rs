//! The picture-only player (D194): one saved box, full screen on HDMI, with no
//! desktop. GStreamer takes the H.264 stream on its standard input; the video
//! chip decodes it, and `kmssink` shows each frame with no copy. The
//! connection is the one of the other apps (`net.rs`, `tapkvm-reach`).

use crate::config::{ClientConfig, ServerEntry};
use crate::net::{self, StreamEvent};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tapkvm_proto::{Control, InputState};
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, watch};

/// Frames that wait for the video program, about 3 s. More: skip to a keyframe.
const WAITING: usize = 90;

/// A reason to stop that a new start does not change: a person must act.
#[derive(Debug)]
pub struct Refused(pub String);
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Refused {}

#[derive(Clone)]
pub struct Options {
    pub config: PathBuf,
    pub gst_launch: PathBuf,
    /// The pipeline after `fdsrc fd=0 !`.
    pub pipeline: String,
    /// The video program takes nothing for this long: start it again.
    pub stalled: Duration,
    /// The first wait before the video program starts again (doubles, 10 s at most).
    pub again: Duration,
    /// The wait after the box ended the connection on purpose.
    pub kicked: Duration,
}

impl Options {
    pub fn new(config: PathBuf) -> Self {
        Self {
            config,
            gst_launch: "gst-launch-1.0".into(),
            // skip-vsync: the display driver already waits for the screen. With a second
            // wait in the sink, the rate falls to half.
            pipeline: "h264parse ! v4l2h264dec ! kmssink skip-vsync=true sync=false".into(),
            stalled: Duration::from_secs(20),
            again: Duration::from_secs(1),
            kicked: Duration::from_secs(60),
        }
    }
}

/// The box to show: the only one that is saved.
pub fn saved_box(config: &Path) -> anyhow::Result<ServerEntry> {
    let cfg = ClientConfig::load_from(config)?;
    cfg.find(None).cloned().ok_or_else(|| Refused("No box is paired. Run: sudo tapkvm-player pair".into()).into())
}

/// Pair with the box of this pairing link and save it as the only one. The link has the
/// certificate of the box, so there is no first contact to trust. An error keeps the box
/// that was saved before.
pub async fn pair(config: &Path, link: &str) -> anyhow::Result<ServerEntry> {
    let l = crate::pairing::parse(link).map_err(|e| anyhow::anyhow!(e))?;
    let mut cfg = ClientConfig::load_from(config)?;
    let e = net::pair_link(&l.host, &l.fp, l.tunnel.as_deref(), &l.code, net::device_info(&cfg.device_name())).await?;
    cfg.servers.clear();
    cfg.default = None;
    cfg.upsert(e.clone());
    cfg.save_to(config)?;
    Ok(e)
}

/// Which frames go to the video program: none before a keyframe, and after a frame was
/// dropped none until the next keyframe.
#[derive(Default)]
struct Gate {
    open: bool,
}

impl Gate {
    /// `true`: give this frame to the video program.
    fn pass(&mut self, keyframe: bool, discontinuity: bool) -> bool {
        self.open = keyframe || (self.open && !discontinuity);
        self.open
    }
    fn close(&mut self) {
        self.open = false;
    }
}

/// The running video program and the frames that wait for it.
struct Screen {
    child: tokio::process::Child,
    frames: mpsc::Sender<Vec<u8>>,
    /// Frames that the program took.
    taken: Arc<AtomicU64>,
    started: Instant,
    /// The number of frames taken when that last changed or nothing waited, and when.
    progress: (u64, Instant),
}

impl Screen {
    fn start(o: &Options) -> anyhow::Result<Self> {
        let mut child = tokio::process::Command::new(&o.gst_launch)
            .args(["-q", "fdsrc", "fd=0", "!"])
            .args(o.pipeline.split_whitespace())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| anyhow::anyhow!("cannot start {}: {e}", o.gst_launch.display()))?;
        let mut stdin = child.stdin.take().ok_or_else(|| anyhow::anyhow!("the video program has no input"))?;
        let (frames, mut rx) = mpsc::channel::<Vec<u8>>(WAITING);
        let taken = Arc::new(AtomicU64::new(0));
        let count = taken.clone();
        tokio::spawn(async move {
            while let Some(f) = rx.recv().await {
                if stdin.write_all(&f).await.is_err() {
                    return;
                }
                count.fetch_add(1, Ordering::Relaxed);
            }
        });
        let now = Instant::now();
        Ok(Self { child, frames, taken, started: now, progress: (0, now) })
    }

    /// Frames wait, and the program took none for `limit`.
    fn stalled(&mut self, limit: Duration) -> bool {
        let taken = self.taken.load(Ordering::Relaxed);
        if taken != self.progress.0 || self.frames.capacity() == WAITING {
            self.progress = (taken, Instant::now());
        }
        self.progress.1.elapsed() > limit
    }
}

/// Keeps a video program running: a new one after it stopped or stalled.
struct Player {
    o: Options,
    screen: Option<Screen>,
    /// Starts in a row that did not last, and when the next one is due.
    short: u32,
    due: Instant,
    gate: Gate,
    size: Option<(u32, u32)>,
    /// Frames given to all programs so far, and frames left out.
    shown: u64,
    skipped: u64,
}

/// A video program that ran this long was good.
const LASTED: Duration = Duration::from_secs(60);
/// So many starts in a row that did not last: the player stops with an error.
const TRIES: u32 = 6;

impl Player {
    fn new(o: Options) -> anyhow::Result<Self> {
        let screen = Some(Screen::start(&o)?);
        Ok(Self { o, screen, short: 0, due: Instant::now(), gate: Gate::default(), size: None, shown: 0, skipped: 0 })
    }

    async fn stop(&mut self) {
        if let Some(mut s) = self.screen.take() {
            let _ = s.child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(5), s.child.wait()).await;
        }
        self.gate.close();
    }

    /// Give one frame; `true` when the box must send a keyframe.
    fn frame(&mut self, keyframe: bool, discontinuity: bool, data: Vec<u8>) -> bool {
        let Some(s) = &self.screen else {
            self.skipped += 1;
            return false;
        };
        if !self.gate.pass(keyframe, discontinuity) {
            self.skipped += 1;
            return false;
        }
        match s.frames.try_send(data) {
            Ok(()) => {
                self.shown += 1;
                false
            }
            Err(_) => {
                self.skipped += 1;
                self.gate.close();
                true
            }
        }
    }

    /// The box sends a picture of this size. The decoder keeps its first size (D133), so
    /// another size needs a new program.
    async fn picture(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 {
            return;
        }
        if self.size.replace((w, h)).is_some_and(|old| old != (w, h)) {
            tracing::info!("the picture is now {w}x{h}: the video program starts again");
            self.stop().await;
            self.due = Instant::now();
        }
    }

    /// Once a second: look at the video program. `true` when a new one started, which
    /// needs a keyframe.
    async fn look(&mut self) -> anyhow::Result<bool> {
        if let Some(s) = &mut self.screen {
            let why = match s.child.try_wait()? {
                Some(st) => format!("stopped ({st})"),
                None if s.stalled(self.o.stalled) => format!("took no picture for {} s", self.o.stalled.as_secs()),
                None => return Ok(false),
            };
            self.short = if s.started.elapsed() >= LASTED { 1 } else { self.short + 1 };
            anyhow::ensure!(self.short < TRIES, "the video program {why}, {TRIES} times in a row");
            let wait = (self.o.again * (1 << (self.short - 1).min(4))).min(Duration::from_secs(10));
            tracing::warn!("the video program {why}. It starts again in {} s", wait.as_secs());
            self.stop().await;
            self.due = Instant::now() + wait;
        }
        if self.screen.is_none() && Instant::now() >= self.due {
            self.screen = Some(Screen::start(&self.o)?);
            return Ok(true);
        }
        Ok(false)
    }
}

/// Save what the box said about itself, and its new address (D192).
struct Keeper {
    config: PathBuf,
    /// The address the stream started with, and the one that is saved now.
    first: String,
    saved: String,
    fingerprint: String,
}

impl Keeper {
    fn new(config: &Path, s: &ServerEntry) -> Self {
        Self { config: config.into(), first: s.host_port(), saved: s.host_port(), fingerprint: s.fingerprint.clone() }
    }

    fn change(&self, f: impl FnOnce(&mut ClientConfig) -> bool) {
        let r = ClientConfig::load_from(&self.config).and_then(|mut c| if f(&mut c) { c.save_to(&self.config) } else { Ok(()) });
        if let Err(e) = r {
            tracing::warn!("could not save what the box said: {e:#}");
        }
    }

    fn address(&mut self) {
        if let Some(new) = tapkvm_reach::route::moved(&self.first, &self.fingerprint).filter(|n| *n != self.saved) {
            self.change(|c| c.relocate(&self.saved, &new));
            tracing::info!("the box has a new address, which is saved");
            self.saved = new;
        }
    }
}

/// What the log says about the video: after the first minute, then each 10 minutes.
struct Report {
    at: Instant,
    every: Duration,
    shown: u64,
    skipped: u64,
}

impl Report {
    fn line(&mut self, shown: u64, skipped: u64) -> String {
        let took = self.at.elapsed().as_secs_f64().max(0.001);
        let l =
            format!("{:.1} pictures per second, {} left out, in {:.0} s", (shown - self.shown) as f64 / took, skipped - self.skipped, took);
        *self = Self { at: Instant::now(), every: Duration::from_secs(600), shown, skipped };
        l
    }
}

fn input_words(i: InputState) -> &'static str {
    match i {
        InputState::Locked => "the source sends a picture",
        InputState::Unstable => "the signal of the source is not stable",
        InputState::Lost => "the source sends no picture",
        InputState::Starting => "the box starts its video",
    }
}

/// So many refused sign-ins in a row mean that the device was removed. One can be a fault of
/// the moment on the box.
const REFUSALS: u32 = 3;

/// `forget` on the command line: the picture leaves the screen too.
fn forgotten(config: &Path) -> Option<anyhow::Error> {
    saved_box(config).err().filter(|e| e.downcast_ref::<Refused>().is_some())
}

/// Show the saved box until `stop` is true. An error that is [`Refused`] needs a person.
pub async fn run(o: Options, mut stop: watch::Receiver<bool>) -> anyhow::Result<()> {
    let mut server = saved_box(&o.config)?;
    // Here "reconnect" is the whole purpose, whatever a copied settings file says.
    server.profile.reconnect = true;
    let mut keeper = Keeper::new(&o.config, &server);
    let kicked = o.kicked;
    let mut player = Player::new(o)?;
    let mut input = None;
    let mut refused = 0;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut report = Report { at: Instant::now(), every: Duration::from_secs(60), shown: 0, skipped: 0 };
    loop {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (out, out_rx) = mpsc::unbounded_channel();
        let (end, end_rx) = watch::channel(false);
        tokio::spawn(net::run_stream(server.clone(), tx, out_rx, end_rx));
        let ended = loop {
            tokio::select! {
                _ = stop.changed() => {
                    let _ = end.send(true);
                    player.stop().await;
                    return Ok(());
                }
                _ = tick.tick() => {
                    if player.look().await? {
                        let _ = out.send(Control::RequestKeyframe);
                    }
                    keeper.address();
                    if let Some(e) = forgotten(&keeper.config) {
                        player.stop().await;
                        return Err(e);
                    }
                    if report.at.elapsed() >= report.every {
                        tracing::info!("{}", report.line(player.shown, player.skipped));
                    }
                }
                ev = rx.recv() => match ev {
                    None => break "the connection ended".to_string(),
                    Some(StreamEvent::Connected { server_name, encrypted, tunnel, .. }) => {
                        refused = 0;
                        let way = match (tunnel, encrypted) {
                            (true, _) => "through its tunnel, encrypted",
                            (_, true) => "encrypted",
                            _ => "unencrypted video, as the box allows on its network",
                        };
                        tracing::info!("connected to {server_name} ({way})");
                    }
                    Some(StreamEvent::Disconnected { reason, retry_in }) => {
                        player.gate.close();
                        tracing::warn!("no connection: {}. Next try in {} s", net::plain_reason(&reason), retry_in.as_secs());
                    }
                    // Not the end: the router can give the address of the box to another device.
                    // The pin refuses it before the token is sent, and the search goes on.
                    Some(StreamEvent::CertificateChanged { presented, .. }) => {
                        break format!(
                            "the device at the address of the box shows another certificate ({}), thus the player does not connect to it. If you installed the box again, pair again: sudo tapkvm-player pair",
                            crate::tls::pretty(&presented)
                        );
                    }
                    Some(StreamEvent::Fatal(e)) => break e,
                    // For the file, and for the next connection of this run.
                    Some(StreamEvent::Tunnel(t)) => {
                        server.tunnel = t.clone();
                        keeper.change(|c| c.set_tunnel(&keeper.saved, t));
                    }
                    Some(StreamEvent::Addresses(a)) => {
                        keeper.change(|c| c.set_also(&keeper.saved, &a));
                        server.also = a;
                    }
                    Some(StreamEvent::Control(Control::Config { video: Some(v), .. })) => player.picture(v.width, v.height).await,
                    Some(StreamEvent::Control(Control::Status { input: i, .. })) if input.replace(i) != Some(i) => tracing::info!("{}", input_words(i)),
                    Some(StreamEvent::Video { keyframe, discontinuity, data, .. }) => {
                        if player.frame(keyframe, discontinuity, data) {
                            let _ = out.send(Control::RequestKeyframe);
                        }
                    }
                    Some(_) => {}
                }
            }
        };
        player.gate.close();
        refused += u32::from(ended.starts_with("sign-in rejected"));
        if refused >= REFUSALS {
            player.stop().await;
            return Err(Refused(format!("{ended}. Pair again: sudo tapkvm-player pair")).into());
        }
        // An administrator ended the connection, or the box restarts: not at once again.
        tracing::warn!("{ended}. Next try in {} s", kicked.as_secs());
        let next = tokio::time::Instant::now() + kicked;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(next) => break,
                _ = stop.changed() => {
                    player.stop().await;
                    return Ok(());
                }
                _ = tick.tick() => {
                    if let Some(e) = forgotten(&keeper.config) {
                        player.stop().await;
                        return Err(e);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/player.rs"]
mod tests;
