//! Input supervisor: owns the video pipeline and keeps the stream alive.
//!
//! ```text
//!            ┌────────── source mode (query HDMI timings / config) ◄─────────────┐
//!            ▼                                                                   │
//!   build ladder → spawn gst (generation N) → read AUs → Hub                     │
//!            │                                                                   │
//!            ├─ quality change / settings / restart ............ Reconfigure ───►┤
//!            ├─ source timing changed .......................... SourceChanged ─►┤
//!            ├─ 1080p30 can't be sustained (D3) ................ EdidFallback ──►┤
//!            ├─ no signal (timings gone) ....................... NoSignal ──────►┤ (wait + periodic rescan)
//!            └─ exited / stalled / no frames ................... Failed ────────►┘ (recovery ladder)
//! ```
//!
//! **Input states** sent to clients (DECISIONS.md D8): `Locked` while frames
//! flow; `Unstable` after a 700 ms gap (clients keep showing the last frame with
//! a "buffering" overlay, audio pauses); `Lost` after 3 s or when the signal is
//! gone. Every transition is logged.
//!
//! **Recovery ladder** on consecutive failures:
//! 1–2: restart the pipeline (1 s, 2 s backoff) · 3: force an HDMI rescan
//! (clear + re-apply EDID, the source re-handshakes) · 4: disable zero-copy if it
//! was on · 5: reload the capture kernel modules via `tapkvm-netd` · then cycle
//! 3→5 with backoff capped at 30 s, logging an error.
//!
//! **No signal** (cable unplugged / source off) is not a failure: we poll every
//! second, rescan after 30 s, then less often (up to 10 minutes apart), and
//! reload the drivers once after 5 minutes.

use crate::app::{App, SupervisorCmd};
use crate::config::Config;
use crate::db::Db;
use crate::edid::{self, EdidProfile};
use crate::hub::Two;
use crate::netctl::NetdRequest;
use crate::pipeline::limit::{EncoderLimit, MaxMode, Rates};
use crate::pipeline::second::{self, SecondStream};
use crate::pipeline::{self, Backend, Candidate, Encoder, VideoParams};
use crate::quality::{self, Level, Reason, SourceMode};
use crate::v4l2;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapkvm_proto::{InputState, VideoConfig, avc_codec_string};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

enum Outcome {
    Reconfigure,
    SourceChanged,
    EdidFallback,
    Rescan,
    NoSignal,
    Failed(String),
    /// Only the light stream fails: go on without it.
    LightFailed(String),
    Shutdown,
}

/// How often, and for how long at most, the mode is read until it stays the same.
const STEADY_EVERY: Duration = Duration::from_millis(500);
const STEADY_LIMIT: Duration = Duration::from_secs(5);
/// Readings in a row that agree.
const STEADY_READS: u32 = 3;
/// Mode changes at the start of the video before they count as a failure.
const RENEGOTIATIONS: u32 = 3;
/// Video that runs this long ends that count.
const PICTURE_STAYS: Duration = Duration::from_secs(5);

/// The source's mode once it stays the same.
async fn steady_mode<F>(mut read: impl FnMut() -> F) -> anyhow::Result<Option<v4l2::Timings>>
where
    F: Future<Output = anyhow::Result<Option<v4l2::Timings>>>,
{
    let end = tokio::time::Instant::now() + STEADY_LIMIT;
    let (mut last, mut same) = (read().await?, 1);
    while same < STEADY_READS && tokio::time::Instant::now() < end {
        tokio::time::sleep(STEADY_EVERY).await;
        let now = read().await?;
        same = if now == last { same + 1 } else { 1 };
        last = now;
    }
    Ok(last)
}

/// The state of the second stream.
#[derive(Default)]
struct Second {
    /// It runs with this level.
    running: Option<Level>,
    block: Option<Block>,
    /// When somebody last followed the main stream.
    followed: Option<Instant>,
    /// When somebody last watched at all.
    watched: Option<Instant>,
    /// The encoder is fast enough for this main stream when it runs alone.
    kept_up: Option<Level>,
    /// The first and the last picture of the light stream since it was last off or failed.
    sent: Option<(Instant, Instant)>,
    /// When both streams last had one more try after the end of the program.
    tried_again: Option<Instant>,
}

impl Second {
    /// The light stream ends or starts again. A long good time makes the next wait after a
    /// failure short again.
    fn end_run(&mut self) {
        if self.ran() >= LIGHT_GOOD {
            self.block = None;
        }
        self.sent = None;
    }

    /// How long the light stream ran well.
    fn ran(&self) -> Duration {
        self.sent.map_or(Duration::ZERO, |(from, to)| to.saturating_duration_since(from))
    }
}

/// The light stream failed: not again for a while.
struct Block {
    setup: (Setup, SecondStream),
    why: String,
    /// The error names the light stream. Else the main stream can be the reason too.
    sure: bool,
    since: Instant,
    wait: Duration,
}

/// Without a new start of the video, this long after the last viewer of the main stream (or
/// the last viewer at all) left.
const SECOND_KEEP: Duration = Duration::from_secs(10);
/// The main stream sends pictures and the light one does not.
const LIGHT_SILENT: Duration = Duration::from_secs(5);
/// A light stream that sent pictures for this long works. If the whole program then ends, the
/// light stream is not the first suspect.
const LIGHT_WORKED: Duration = Duration::from_secs(10);
/// A light stream that ran for this long before it failed: the waits start again.
const LIGHT_GOOD: Duration = Duration::from_secs(600);
/// The first wait after the light stream failed. The next one is twice as long.
const BLOCK_FIRST: Duration = Duration::from_secs(600);
const BLOCK_MAX: Duration = Duration::from_secs(24 * 3600);

/// The better mode of the capture card on Automatic ([`auto_card`]) can fail where the plain
/// one works: no USB bandwidth for it, or a card that lists more than it can do.
#[derive(Default)]
struct BestMode {
    /// Failures in a row of the mode in use.
    fails: u32,
    /// `Sup::slow` is set because the better mode failed.
    failed: bool,
    /// The plain mode failed too, so perhaps the mode is not the reason.
    doubt: bool,
    /// The plain mode worked where the better one failed.
    sure: bool,
    /// Since when the card is not connected.
    gone: Option<Instant>,
}

/// So many failures in a row of one mode, then the other mode has its turn.
const MODE_FAILS: u32 = 2;
/// A mode with pictures for this long works.
const MODE_GOOD: Duration = Duration::from_secs(60);
/// A card that is away for this long can be in another USB port after that. A card that
/// starts again by itself is faster.
const CARD_GONE: Duration = Duration::from_secs(5);

struct Sup {
    app: Arc<App>,
    backend: Backend,
    /// The capture device in use now: a USB card can come back under another name (D211).
    device: String,
    /// The device of that card (`v4l2::current_card`).
    card_seen: Option<v4l2::VideoNode>,
    /// The mode of the card that was chosen at this start.
    card: Option<v4l2::CardMode>,
    /// What the card lists (`v4l2-ctl --list-formats-ext`).
    card_list: String,
    /// The best mode of the card on Automatic, if it is not the one of the config file.
    card_best: Option<SourceMode>,
    encoder: Encoder,
    /// `encoder` with its GStreamer element (`encoders.rs`). Changed only by [`Sup::use_encoder`].
    chosen: Candidate,
    profile: EdidProfile,
    auto_edid: bool,
    /// D94: "720p-auto": find the 720p rate this source sends.
    rate_search: bool,
    /// Rates tried since the source was plugged in (cleared when it's unplugged or locks).
    rates_tried: Vec<EdidProfile>,
    zero_copy: bool,
    /// The V4L2 encoder is the one of the Raspberry Pi.
    pi_codec: bool,
    /// The hardware encoder was given up on for this run (see `on_failure`).
    sw_fallback: bool,
    /// Failures before this encoder was in use: each one gets its own rounds.
    fails_before: u32,
    test_overlay: bool,
    edid_applied: bool,
    generation: u16,
    fails: u32,
    /// Those of `fails` that the capture device caused.
    capture_fails: u32,
    lost_since: Option<Instant>,
    lost_error_logged: bool,
    last_rescan: Instant,
    /// Hot-plug rescans since the signal was lost (backoff, see [`rescan_after`]).
    rescans: u32,
    last_reload: Instant,
    /// Consecutive "signal present, no frames" failures (HDCP heuristic, G6).
    no_picture: u32,
    /// The question of `ask_protection` that waits.
    asking: Option<tokio::task::JoinHandle<()>>,
    /// The mode the HDMI receiver last reported (width, height, frames a second).
    source: Option<(u32, u32, u32)>,
    /// The mode may still change: read it until it stays the same.
    unsteady: bool,
    /// Mode changes at the start of the video since the last picture.
    renegotiated: u32,
    /// The encoder was too slow for more than 1080p30 with this, or the better mode of the
    /// capture card failed (`mode`).
    slow: Option<Setup>,
    mode: BestMode,
    second: Second,
}

/// What decides how fast the video can be. Another one is worth a new try.
type Setup = (SourceMode, Candidate, MaxMode);

/// The largest video that the admin wants (`video.max_mode`).
pub fn max_mode(db: &Db) -> MaxMode {
    db.setting("video.max_mode").ok().flatten().map_or(MaxMode::Auto, |v| MaxMode::parse(&v))
}

/// The setting for the second, lighter stream (`video.second_stream`).
pub fn second_mode(db: &Db) -> SecondStream {
    db.setting(SecondStream::KEY).ok().flatten().map_or(SecondStream::Auto, |v| SecondStream::parse(&v))
}

/// Why the level changed, for the log.
fn level_reason(ch: &quality::Change, recording: bool) -> &'static str {
    match ch.reason {
        Reason::ViewerJoined => "viewer joined",
        Reason::ViewerLeft => "viewer left",
        Reason::Congestion => "network congestion",
        Reason::Stable => "network stable",
        Reason::Pinned => "admin setting",
        Reason::Decoder if ch.to > ch.from => "a viewer cannot play more",
        Reason::Decoder => "each viewer of the main stream can play it",
        Reason::Idle => "nobody needs more",
        Reason::Needed if recording => "a recording needs it",
        Reason::Needed => "a viewer can play more",
    }
}

/// What GStreamer said last, and its first error, which names the cause.
fn error_text(lines: &VecDeque<String>) -> String {
    let from = lines.len().saturating_sub(3);
    let first = lines.iter().take(from).find(|l| l.starts_with("ERROR: from element"));
    first.into_iter().chain(lines.iter().skip(from)).cloned().collect::<Vec<_>>().join(" | ")
}

fn edid_path(app: &App) -> std::path::PathBuf {
    app.cfg.server.data_dir.join("edid.txt")
}

/// What the receiver says about the protection of the source, kept for the dashboard (D258).
pub(crate) async fn read_protection(app: &App, device: &str) -> Option<bool> {
    let p = v4l2::protected(device).await;
    app.input.lock().unwrap().protected = p;
    p
}

impl Sup {
    fn set_input(&self, s: InputState) {
        self.app.hub.update_status(|st| st.input = s);
    }

    /// Explanation shown on the dashboard and sent to clients (G6).
    fn set_hint(&self, hint: Option<String>) {
        let changed = self.app.input.lock().unwrap().hint != hint;
        if changed {
            if let Some(h) = &hint {
                warn!("input diagnosis: {h}");
            }
            self.app.input.lock().unwrap().hint = hint.clone();
            self.app.hub.update_status(|s| s.hint = hint);
        }
    }

    fn hint_is_mode(&self) -> bool {
        self.app.input.lock().unwrap().hint.as_deref().is_some_and(crate::diagnose::is_mode_hint)
    }

    fn input_state(&self) -> InputState {
        self.app.hub.status().input
    }

    /// Apply quality settings from the DB to the controller.
    fn apply_quality_settings(&self) {
        let (budget, pinned) = quality::settings(&self.app.cfg, &self.app.db);
        let mut q = self.app.quality.lock().unwrap();
        q.cfg.budget_kbps = budget;
        q.pin(pinned);
        drop(q);
        self.app.hub.update_status(|s| s.auto_quality = pinned.is_none());
    }

    async fn write_edid(&mut self) {
        let path = edid_path(&self.app);
        let rgb_only = self.app.db.setting("video.edid_color").ok().flatten().as_deref() == Some("rgb");
        let force = self.app.setting_bool("video.edid_force", false);
        let hex = edid::to_hex(&edid::generate_full(self.profile, rgb_only, force));
        if let Err(e) = std::fs::write(&path, hex) {
            error!("cannot write EDID file {}: {e}", path.display());
            return;
        }
        let dev = self.device.clone();
        let _ = v4l2::clear_edid(&dev).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        match v4l2::set_edid(&dev, &path).await {
            Ok(()) => info!("EDID {} written to the HDMI receiver. Waiting for the source to re-negotiate", self.profile.as_str()),
            Err(e) => warn!("could not write EDID: {e}"),
        }
        self.edid_applied = true;
        self.unsteady = true;
        self.last_rescan = Instant::now();
        self.app.input.lock().unwrap().edid_profile = self.profile.as_str().into();
        // Sources need a moment after a hot-plug before timings are stable.
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }

    async fn reload_modules(&mut self) {
        self.last_reload = Instant::now();
        if !self.app.netd.enabled() {
            return;
        }
        warn!("reloading capture drivers (last-resort input recovery)");
        match self.app.netd.request(&NetdRequest::ReloadCaptureModules).await {
            Ok(r) if r.ok => {
                v4l2::forget_nodes();
                self.edid_applied = false;
            }
            Ok(r) => warn!("driver reload failed: {}", r.error.unwrap_or_default()),
            Err(e) => warn!("driver reload unavailable: {e}"),
        }
    }

    /// Ask a C790 if the source protects its picture (D258). One time for each lock: every question
    /// puts a report into the kernel log. A lock that lasts less than 3 s is not worth one.
    fn ask_protection(&mut self) {
        self.stop_asking();
        if self.backend == Backend::Tc358743 {
            let (app, device) = (self.app.clone(), self.device.clone());
            self.asking = Some(tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(3)).await;
                read_protection(&app, &device).await;
            }));
        }
    }

    fn stop_asking(&mut self) {
        if let Some(t) = self.asking.take() {
            t.abort();
        }
    }

    fn mark_lost(&mut self, why: &str) {
        if self.lost_since.is_none() {
            self.lost_since = Some(Instant::now());
            self.lost_error_logged = false;
            warn!("HDMI input lost: {why}");
            let mut i = self.app.input.lock().unwrap();
            i.lost_since = Some(crate::db::unix_now());
            // The next source can be another one.
            i.protected = None;
        }
        self.stop_asking();
        self.set_input(InputState::Lost);
        self.app.hub.clear_gop();
        if let Some(t) = self.lost_since
            && t.elapsed() > Duration::from_secs(60)
            && !self.lost_error_logged
        {
            self.lost_error_logged = true;
            let check = match self.backend {
                Backend::Tc358743 => "the cable, the source and the C790 ribbon",
                Backend::Uvc => "the capture card, its USB port and the source",
                _ => "the cable and the source",
            };
            error!("video input still unavailable after 60 s ({why}). Check {check}");
        }
    }

    fn mark_recovered(&mut self) {
        if let Some(t) = self.lost_since.take() {
            info!("HDMI input recovered after {:.1} s", t.elapsed().as_secs_f32());
        }
        // D94: the rate this source sends; tried first at the next plug-in.
        if self.rate_search && self.backend == Backend::Tc358743 {
            self.rates_tried.clear();
            let before = learned_rate(&self.app);
            if before != Some(self.profile) {
                let _ = self.app.db.set_setting("video.edid_learned", self.profile.as_str());
                let what = format!("{} (was {})", self.profile.as_str(), before.map(|p| p.as_str()).unwrap_or("not known"));
                crate::api::audit(&self.app, "system", "", "hdmi.rate", &what, "ok");
                info!("HDMI source locks at {}: remembered for the next plug-in", self.profile.as_str());
            }
        }
        self.fails = 0;
        self.capture_fails = 0;
        self.fails_before = 0;
        self.no_picture = 0;
        self.renegotiated = 0;
        self.rescans = 0;
        self.set_hint(None);
        let mut i = self.app.input.lock().unwrap();
        i.lost_since = None;
        i.failures = 0;
    }

    /// Wait up to `d`, returning early on a supervisor command.
    async fn wait(&mut self, d: Duration, cmds: &mut mpsc::Receiver<SupervisorCmd>) -> Option<Outcome> {
        tokio::select! {
            _ = tokio::time::sleep(d) => None,
            c = cmds.recv() => match c {
                None => Some(Outcome::Shutdown),
                Some(SupervisorCmd::ApplyQuality) => { self.apply_quality_settings(); None }
                Some(SupervisorCmd::Encoder) => { tokio::spawn(crate::encoders::follow_mode(self.app.clone())); None }
                Some(SupervisorCmd::Restart) => Some(Outcome::Reconfigure),
                Some(SupervisorCmd::Rescan) => Some(Outcome::Rescan),
            }
        }
    }

    fn use_encoder(&mut self, c: Candidate) {
        self.encoder = c.encoder;
        self.chosen = c;
        self.fails_before = self.fails - self.capture_fails;
    }

    /// The encoders were tested again and another one is the best now.
    fn follow_selection(&mut self) {
        if let Some(c) = self.app.encoders.selected().filter(|c| *c != self.chosen) {
            info!("video encoder {} instead of {}", c.element, self.chosen.element);
            self.app.input.lock().unwrap().encoder = c.encoder.as_str().into();
            self.use_encoder(c);
            self.zero_copy = zero_copy(&self.app.cfg, self.backend, self.encoder, self.pi_codec);
            self.sw_fallback = false;
        }
    }

    /// The key for "this was too slow". A card on Automatic: its best mode, also while a
    /// smaller one is in use for that reason.
    fn setup(&self, src: SourceMode) -> Setup {
        (self.card_best.unwrap_or(src), self.chosen.clone(), max_mode(&self.app.db))
    }

    /// The mode of the capture card for the settings, the encoder and the uplink of now.
    fn pick_card(&mut self) -> (SourceMode, Option<v4l2::CardMode>) {
        let app = self.app.clone();
        let limit = app.encoders.limit_of(self.backend, &self.chosen);
        let room = app.quality.lock().unwrap().room_for_one();
        let cap = fps_cap_1080(self.backend, self.encoder, self.profile);
        let (plain, better) = card_modes(&app.cfg, &app.db, &self.card_list, &limit, cap, room);
        self.card_best = better.map(|b| b.0);
        better.filter(|b| self.slow != Some(self.setup(b.0))).unwrap_or(plain)
    }

    /// The mode of the card runs for `ran`, with pictures. True: start again with the better mode.
    fn settled(&mut self, ran: Duration) -> bool {
        if ran < MODE_GOOD {
            return false;
        }
        if self.mode.failed && !self.mode.doubt {
            (self.mode.sure, self.mode.fails) = (true, 0);
            return false;
        }
        let again = self.mode.failed;
        if again {
            info!("the capture card works again: one more try of its better mode");
            self.forget_slow();
        }
        self.mode = BestMode::default();
        again
    }

    fn forget_slow(&mut self) {
        self.slow = None;
        self.app.input.lock().unwrap().slow = None;
    }

    /// The capture card failed. After [`MODE_FAILS`] times with its better mode, the plain one
    /// is used. If that fails as often, the mode was not the reason.
    fn mode_failed(&mut self, reason: &str) {
        let Some(best) = self.card_best else { return };
        let on_best = self.slow != Some(self.setup(best));
        if !(on_best || self.mode.failed && !self.mode.sure)
            || !v4l2::device_exists(&self.device)
            || crate::diagnose::is_unavailable(reason)
        {
            return;
        }
        self.mode.fails += 1;
        if self.mode.fails < MODE_FAILS {
            return;
        }
        (self.mode.fails, self.mode.failed, self.mode.sure) = (0, on_best, false);
        if on_best {
            let text = crate::diagnose::card_mode_failed(best);
            warn!("{text}");
            self.slow = Some(self.setup(best));
            self.app.input.lock().unwrap().slow = Some(text);
        } else {
            self.mode.doubt = true;
            self.forget_slow();
        }
    }

    /// The levels for this source, encoder and settings.
    fn ladder(&mut self, src: SourceMode) -> Vec<Level> {
        let app = self.app.clone();
        let setup = self.setup(src);
        if self.slow.as_ref().is_some_and(|s| *s != setup) {
            self.forget_slow();
            self.mode = BestMode::default();
        }
        let rates = if self.slow.is_some() { Rates::BASIC } else { setup.2.rates(&app.encoders.limit_of(self.backend, &self.chosen)) };
        quality::board_ladder(src, fps_cap_1080(self.backend, self.encoder, self.profile), quality::board_limit_lifted(&app.db), &rates)
    }

    /// Is there room for the light stream next to this main one? `Err`: why not.
    fn second_room(&mut self, src: SourceMode, main: Level, light: Level) -> Result<(), String> {
        let mode = second_mode(&self.app.db);
        let setup = ((src, self.chosen.clone(), max_mode(&self.app.db)), mode);
        if self.second.block.as_ref().is_some_and(|b| b.setup != setup) {
            self.second.block = None;
        }
        if let Some(b) = self.second.block.as_ref().filter(|b| b.since.elapsed() < b.wait) {
            return Err(b.why.clone());
        }
        if !second::helps(main, light) {
            return Err("the main stream is small already".into());
        }
        self.app.encoders.second_room(&self.chosen, mode, main, light)
    }

    /// What the second stream can do now, next to level 0 and next to `level`.
    fn two(&mut self, src: SourceMode, ladder: &[Level], level: Level) -> Two {
        let now = Instant::now();
        let light = second::light_of(ladder);
        let here = self.second_room(src, level, light);
        let recording = self.app.recorder.status.lock().unwrap().active;
        if recording || self.app.hub.followed(&level) {
            self.second.followed = Some(now);
        }
        if recording || self.app.hub.viewer_count() > 0 {
            self.second.watched = Some(now);
        }
        let lately = |t: Option<Instant>| t.is_some_and(|t| now.saturating_duration_since(t) < SECOND_KEEP);
        {
            let mut i = self.app.input.lock().unwrap();
            i.second_ready = here.is_ok();
            i.second_note = here.as_ref().err().filter(|_| second_mode(&self.app.db) != SecondStream::Off).cloned();
        }
        let top = self.second_room(src, ladder[0], light).is_ok();
        let next = ladder.get(1).is_some_and(|l| self.second_room(src, *l, light).is_ok());
        Two {
            top,
            next,
            now: here.is_ok(),
            // The levels of 1.5.1 with one stream keep the rules of 1.5.1.
            levels: ladder.try_into().ok().filter(|_| top || next || !ladder[0].is_basic()),
            other: recording,
            lately: self.second.running.is_some() && lately(self.second.followed),
            light_kbps: light.bitrate_kbps,
        }
    }

    /// The light stream for a start with this level. `None`: nobody needs it, or no room.
    /// It starts only then, because an encoder that nobody watches costs power all the time.
    fn light_for(&mut self, two: &Two, ladder: &[Level], level: Level) -> Option<Level> {
        let hub = &self.app.hub;
        (two.now && (two.other || two.lately || hub.followed(&level)) && hub.light_needed(&level)).then(|| second::light_of(ladder))
    }

    /// Does the second stream need another start of the video?
    fn second_changes(&mut self, two: &Two, ladder: &[Level], level: Level) -> bool {
        if self.second.running.is_some() {
            let idle = self.second.watched.is_none_or(|t| t.elapsed() >= SECOND_KEEP);
            if idle || !two.now {
                info!("the light stream ends: {}", if idle { "nobody watches" } else { "there is no room for it any more" });
                return true;
            }
            return false;
        }
        let start = self.light_for(two, ladder, level).is_some();
        if start {
            info!("a viewer needs the light stream: the video starts again with both");
        }
        start
    }

    /// The light stream failed. The main one goes on without it.
    fn block_light(&mut self, src: SourceMode, why: String, sure: bool) {
        let setup = ((src, self.chosen.clone(), max_mode(&self.app.db)), second_mode(&self.app.db));
        self.second.end_run();
        let before = self.second.block.take().filter(|b| b.setup == setup).map(|b| b.wait * 2);
        let wait = before.unwrap_or(BLOCK_FIRST).min(BLOCK_MAX);
        warn!(
            "the light stream failed: {why}. The main stream goes on alone, the next try is in {} min at the earliest",
            wait.as_secs() / 60
        );
        self.second.running = None;
        self.second.block = Some(Block { setup, why, sure, since: Instant::now(), wait });
    }

    /// The program with both streams ended, and the error does not name the light stream. If that
    /// one had worked, both get one more try before it has to wait ([`BLOCK_FIRST`]).
    fn both_again(&mut self, why: &str) -> bool {
        let again = self.second.ran() >= LIGHT_WORKED
            && !pipeline::is_light_failure(why)
            && self.second.tried_again.is_none_or(|t| t.elapsed() >= BLOCK_FIRST);
        if again {
            warn!("the video with both streams ended: {why}. Both start again");
            self.second.end_run();
            self.second.tried_again = Some(Instant::now());
        }
        again
    }

    async fn source_mode(&mut self) -> Result<SourceMode, String> {
        let app = self.app.clone();
        let c = &app.cfg.video;
        match self.backend {
            Backend::Tc358743 | Backend::HdmiRx => {
                // The driver was late: "auto" is still a search.
                if self.device == "auto" {
                    self.device = v4l2::resolve_now(&self.device);
                    if self.device == "auto" {
                        return Err("no capture device".into());
                    }
                    info!("capture device {}", self.device);
                    self.app.input.lock().unwrap().device = self.device.clone();
                }
                // Only the TC358743 gets TapKVM's EDID (D45); other receivers keep
                // the board's own, which already lists their capabilities.
                if self.backend == Backend::Tc358743 && !self.edid_applied {
                    self.write_edid().await;
                }
                let device = self.device.clone();
                let read = || v4l2::query_dv_timings(&device);
                let mode = if std::mem::take(&mut self.unsteady) { steady_mode(read).await } else { read().await };
                match mode {
                    Ok(Some(t)) => {
                        self.source = Some((t.width, t.height, t.fps));
                        // Set (or, once the source changed to a supported mode, clear)
                        // only the mode hint; other hints clear when frames arrive.
                        // The limits are the TC358743's two lanes; other receivers have their own.
                        let refused = (self.backend == Backend::Tc358743).then_some(());
                        match refused.and_then(|_| crate::diagnose::unsupported_mode(t.width, t.height, t.fps)) {
                            Some(h) => self.set_hint(Some(h)),
                            None if self.hint_is_mode() => self.set_hint(None),
                            None => {}
                        }
                        v4l2::set_dv_timings_from_query(&device).await.map_err(|e| e.to_string())?;
                        v4l2::configure_media(&device, t.width, t.height).await;
                        Ok(SourceMode { width: t.width, height: t.height, fps: t.fps })
                    }
                    Ok(None) => Err("no HDMI signal".into()),
                    Err(e) => Err(format!("cannot query HDMI timings: {e}")),
                }
            }
            Backend::Test if self.app.sim.input_dropped() => Err("simulated signal loss".into()),
            Backend::Uvc => {
                let Some(dev) = v4l2::current_card(&self.device, &mut self.card_seen) else {
                    // No sound either: another device can have this name now.
                    self.app.input.lock().unwrap().device.clear();
                    let gone = *self.mode.gone.get_or_insert_with(Instant::now);
                    if self.mode.failed && gone.elapsed() >= CARD_GONE {
                        self.forget_slow();
                        self.mode = BestMode { gone: Some(gone), ..Default::default() };
                    }
                    return Err(format!("no capture device ({})", self.device));
                };
                self.mode.gone = None;
                if dev != self.device {
                    info!("capture device {} is now {dev}", self.device);
                    self.device = dev;
                }
                self.app.input.lock().unwrap().device = self.device.clone();
                let list = v4l2::read_card_list(&self.device).await.unwrap_or_default();
                let hint = self.app.input.lock().unwrap().hint.clone();
                if hint.is_some_and(|h| crate::diagnose::is_no_device(&h)) {
                    self.set_hint(None);
                }
                self.app.input.lock().unwrap().card_choices = v4l2::card_choices(&list);
                self.card_list = list;
                let (src, card) = self.pick_card();
                if let Some(m) = card.filter(|_| card != self.card) {
                    info!("capture card mode: {} {}x{}@{}", m.format, m.width, m.height, m.fps);
                }
                self.card = card;
                Ok(src)
            }
            _ => Ok(SourceMode { width: c.width, height: c.height, fps: c.fps }),
        }
    }

    /// Another level, or a start or an end of the light stream: true, and the video starts again.
    fn evaluate(&mut self, src: SourceMode, now: Instant) -> bool {
        let (ladder, level) = {
            let q = self.app.quality.lock().unwrap();
            (q.ladder().to_vec(), q.current())
        };
        let two = self.two(src, &ladder, level);
        self.evaluate_quality(now, &two) || self.second_changes(&two, &ladder, level)
    }

    fn evaluate_quality(&self, now: Instant, two: &Two) -> bool {
        let mut q = self.app.quality.lock().unwrap();
        let sample = self.app.hub.sample_two(&q.ladder()[0], &q.current(), two, now);
        if let Some(ch) = q.evaluate(now, sample) {
            let l = q.ladder()[ch.to];
            let why = level_reason(&ch, self.app.recorder.status.lock().unwrap().active);
            info!(
                "quality level {} -> {}: {}x{}@{} {} kbps ({why}, {} viewers, {} lagging, {} kbps sent, budget {} kbps)",
                ch.from,
                ch.to,
                l.width,
                l.height,
                l.fps,
                l.bitrate_kbps,
                sample.viewers,
                sample.lagging,
                sample.sent_kbps,
                q.effective_budget(now)
            );
            drop(q);
            self.app.hub.update_status(|s| s.level = ch.to as u8);
            return true;
        }
        false
    }

    async fn run_pipeline(
        &mut self,
        src: SourceMode,
        level: Level,
        level_idx: usize,
        light: Option<Level>,
        cmds: &mut mpsc::Receiver<SupervisorCmd>,
    ) -> Outcome {
        let app = self.app.clone();
        let (pixel_format, colorimetry) = capture_formats(self.backend, &self.device, self.card).await;
        let params = VideoParams {
            backend: self.backend,
            encoder: self.encoder,
            element: Some(self.chosen.element.clone()),
            va_rate: self.chosen.va_rate,
            va_baseline: self.chosen.va_baseline,
            device: self.device.clone(),
            src,
            level,
            keyframe_interval_s: app.cfg.video.keyframe_interval_s,
            zero_copy: self.zero_copy,
            pixel_format,
            colorimetry,
            test_overlay: self.test_overlay,
            pi_codec: self.pi_codec,
            milli: self.card.and_then(|m| m.milli),
            light,
            pc: app.encoders.is_pc(),
        };
        let args = pipeline::video_args(&params);
        let cmdline = pipeline::command_line(&app.cfg, &args);
        debug!("video pipeline: {cmdline}");
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        {
            let mut i = app.input.lock().unwrap();
            i.pipeline = cmdline;
            i.va_driver = self.chosen.va_driver.as_ref().map(|d| format!("{}={d}", pipeline::VA_DRIVER_VAR));
            i.generation = generation;
            i.restarts += 1;
            i.source = Some((src.width, src.height, src.fps));
            i.output = Some((level.width, level.height, level.fps, level.bitrate_kbps));
            i.zero_copy = self.zero_copy;
            i.light = light.map(|l| (l.width, l.height, l.fps, l.bitrate_kbps));
            i.light_fps = 0.0;
        }
        self.second.running = light;
        if light.is_none() {
            self.second.end_run();
        }
        if self.backend == Backend::Uvc && v4l2::is_replaced(&self.device, self.card_seen.as_ref()) {
            return Outcome::NoSignal;
        }
        let va_driver = self.chosen.va_driver.as_deref();
        let spawned = match light {
            Some(_) => pipeline::spawn_two(&app.cfg, &args, va_driver).map(|(c, l)| (c, Some(l))),
            None => pipeline::spawn_with(&app.cfg, &args, va_driver, false).map(|c| (c, None)),
        };
        let (mut child, mut light_out) = match spawned {
            Ok(c) => c,
            Err(e) => return Outcome::Failed(format!("cannot start {}: {e}", app.cfg.video.gst_launch)),
        };
        let mut stdout = child.stdout.take().expect("piped stdout");
        let stderr_tail: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
        if let Some(err) = child.stderr.take() {
            let tail = stderr_tail.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    debug!(target: "gst", "{l}");
                    let mut t = tail.lock().unwrap();
                    if t.len() == 20 {
                        t.pop_front();
                    }
                    t.push_back(l);
                }
            });
        }
        let tail_text = |t: &Arc<Mutex<VecDeque<String>>>| error_text(&t.lock().unwrap());

        app.hub.clear_gop();
        if light.is_none() {
            app.hub.stop_light();
        }
        let colours = pipeline::colours(&params);
        let mut light_parser = crate::annexb::AnnexBParser::naming(colours);
        let mut light_buf = vec![0u8; if light.is_some() { 64 * 1024 } else { 0 }];
        let mut last_light: Option<Instant> = None;
        let mut light_prev = app.hub.light_frames.load(Ordering::Relaxed);
        let mut two_slow = 0u32;
        let mut parser = crate::annexb::AnnexBParser::naming(colours);
        let started = Instant::now();
        let mut last_frame: Option<Instant> = None;
        let mut got_key = false;
        let mut first = true;
        let mut buf = vec![0u8; 256 * 1024];
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        let mut qtick = tokio::time::interval(Duration::from_secs(1));
        let mut ttick = tokio::time::interval(Duration::from_secs(2));
        let mut frames_prev = app.hub.frames.load(Ordering::Relaxed);
        let mut bytes_prev = app.hub.video_bytes.load(Ordering::Relaxed);
        let mut flat_secs = 0u32;
        let mut flat_key = false;
        let mut fps_low_secs = 0u32;
        let mut slow_secs = 0u32;
        let mut unstable_logged = false;
        let is_native = (level.width, level.height, level.fps) == (src.width, src.height, src.fps);

        loop {
            tokio::select! {
                r = stdout.read(&mut buf) => {
                    let n = match r {
                        Ok(0) | Err(_) => {
                            let status = child.wait().await.map(|s| pipeline::describe_exit(&s)).unwrap_or_else(|e| e.to_string());
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            let said = tail_text(&stderr_tail);
                            // The driver saw another mode than the one the video started with.
                            if self.backend.uses_dv_timings() && said.contains("not-negotiated") && self.renegotiated < RENEGOTIATIONS {
                                self.renegotiated += 1;
                                self.unsteady = true;
                                info!("the HDMI source changed its mode: the video starts again");
                                return Outcome::SourceChanged;
                            }
                            return Outcome::Failed(format!("video pipeline exited ({status}): {said}"));
                        }
                        Ok(n) => n,
                    };
                    if app.sim.stalled() {
                        continue; // fault injection: pipeline alive, frames vanish
                    }
                    for au in parser.push(&buf[..n]) {
                        if !got_key {
                            if !au.keyframe {
                                continue;
                            }
                            got_key = true;
                        }
                        if let Some(sps) = &au.sps
                            && let Some(codec) = avc_codec_string(sps) {
                                app.hub.set_video_config(Some(VideoConfig {
                                    codec,
                                    width: level.width,
                                    height: level.height,
                                    fps: level.fps,
                                    bitrate_kbps: level.bitrate_kbps,
                                    level: level_idx as u8,
                                }));
                            }
                        if au.keyframe && self.encoder != Encoder::V4l2 {
                            flat_key = crate::diagnose::is_flat(&au.data);
                        }
                        app.hub.publish_video(&au.data, au.keyframe, au.has_config, generation, first);
                        first = false;
                        last_frame = Some(Instant::now());
                    }
                    if last_frame.is_some() && self.input_state() != InputState::Locked {
                        if self.input_state() == InputState::Unstable {
                            info!("input stable again");
                        }
                        self.set_input(InputState::Locked);
                        self.mark_recovered();
                        self.ask_protection();
                        unstable_logged = false;
                    }
                }
                r = async { light_out.as_mut()?.read(&mut light_buf).await.ok() }, if light_out.is_some() => {
                    // At the end of the program, the main stream says why.
                    let Some(n) = r.filter(|n| *n > 0) else {
                        light_out = None;
                        continue;
                    };
                    for au in light_parser.push(&light_buf[..n]) {
                        if last_light.is_none() && !au.keyframe {
                            continue;
                        }
                        if let Some(l) = light
                            && let Some(codec) = au.sps.as_ref().and_then(|s| avc_codec_string(s))
                        {
                            let (width, height, fps, bitrate_kbps) = (l.width, l.height, l.fps, l.bitrate_kbps);
                            let level = (app.quality.lock().unwrap().ladder().len() - 1) as u8;
                            app.hub.set_light_config(VideoConfig { codec, width, height, fps, bitrate_kbps, level });
                        }
                        app.hub.publish_light(&au.data, au.keyframe, au.has_config, generation, last_light.is_none());
                        let now = Instant::now();
                        last_light = Some(now);
                        self.second.sent = Some((self.second.sent.map_or(now, |s| s.0), now));
                    }
                }
                _ = tick.tick() => {
                    let main_runs = last_frame.is_some_and(|t| t.elapsed() < Duration::from_secs(1));
                    let quiet = match last_light {
                        Some(t) => t.elapsed() > LIGHT_SILENT,
                        None => started.elapsed() > Duration::from_secs(8),
                    };
                    if light.is_some() && main_runs && quiet {
                        return Outcome::LightFailed("its encoder sends no picture".into());
                    }
                    match last_frame {
                        None if started.elapsed() > Duration::from_secs(8) => {
                            return Outcome::Failed(format!("no video frames within 8 s of start: {}", tail_text(&stderr_tail)));
                        }
                        None => {}
                        Some(t) => {
                            let gap = t.elapsed();
                            if started.elapsed() > PICTURE_STAYS {
                                self.renegotiated = 0;
                            }
                            if gap > Duration::from_secs(3) {
                                return Outcome::Failed(format!("video stalled: no frames for {:.1} s", gap.as_secs_f32()));
                            }
                            if gap > Duration::from_millis(700) && self.input_state() == InputState::Locked {
                                self.set_input(InputState::Unstable);
                                if !unstable_logged {
                                    unstable_logged = true;
                                    warn!("input unstable: no frame for {} ms. Clients hold the last frame", gap.as_millis());
                                }
                            }
                        }
                    }
                }
                _ = qtick.tick() => {
                    let frames = app.hub.frames.load(Ordering::Relaxed);
                    let fps = (frames - frames_prev) as f32;
                    frames_prev = frames;
                    let light_frames = app.hub.light_frames.load(Ordering::Relaxed);
                    {
                        let mut i = app.input.lock().unwrap();
                        i.delivered_fps = fps;
                        i.light_fps = (light_frames - light_prev) as f32;
                    }
                    light_prev = light_frames;
                    // D95: a locked input whose video is almost free to encode
                    // for 20 s is a flat picture (all black): say so, the
                    // source is the place to look, not TapKVM.
                    let bytes = app.hub.video_bytes.load(Ordering::Relaxed);
                    let kbps = (bytes.saturating_sub(bytes_prev) * 8 / 1000) as u32;
                    bytes_prev = bytes;
                    // Switchable on System → Automations (D100).
                    let watch = self.app.setting_bool("auto.black_picture", true);
                    let flat = looks_flat(self.encoder, kbps, flat_key);
                    flat_secs = if watch && self.input_state() == InputState::Locked && fps > 0.0 && flat { flat_secs + 1 } else { 0 };
                    let flat_hint = crate::diagnose::FLAT_PICTURE.to_string();
                    if flat_secs == FLAT_AFTER {
                        info!("the source sends a flat (black) picture: {kbps} kbit/s for {FLAT_AFTER} s");
                        self.set_hint(Some(flat_hint));
                        // Some sources go black when the protection starts.
                        self.ask_protection();
                    } else if flat_secs == 0 && self.app.input.lock().unwrap().hint.as_deref() == Some(flat_hint.as_str()) {
                        self.set_hint(None);
                    }
                    if self.evaluate(src, Instant::now()) {
                        return Outcome::Reconfigure;
                    }
                    if fps > 0.0 && self.settled(started.elapsed()) {
                        return Outcome::Reconfigure;
                    }
                    // Not while a test takes a part of the encoder.
                    let sure = self.input_state() == InputState::Locked && !app.encoders.testing();
                    let few = sure && fps < level.fps as f32 * KEEPS_UP;
                    // Too few pictures with two streams. A source that sends less than it says does
                    // that also with one, so a small main stream must have been fast enough alone.
                    let two = light.is_some() && few && (!level.is_basic() || self.second.kept_up == Some(level));
                    two_slow = if two { two_slow + 1 } else { 0 };
                    if two_slow >= SLOW_AFTER {
                        return Outcome::LightFailed(crate::diagnose::too_slow_for_two(&self.chosen.element, level, fps));
                    }
                    if light.is_none() && sure && !few {
                        self.second.kept_up = Some(level);
                    }
                    // More than 1080p30, and the encoder or the capture device is too slow for it.
                    // Once: the ladder keeps it in mind.
                    let low = !level.is_basic() && few && light.is_none();
                    slow_secs = if low { slow_secs + 1 } else { 0 };
                    if slow_secs >= SLOW_AFTER {
                        let text = crate::diagnose::too_slow(&self.chosen.element, level, fps);
                        warn!("{text}");
                        self.slow = Some(self.setup(src));
                        app.input.lock().unwrap().slow = Some(text);
                        return Outcome::Reconfigure;
                    }
                    // D3: 1080p30 over a 2-lane CSI link may not keep up -> settle on 25.
                    if self.auto_edid && self.backend == Backend::Tc358743 && self.profile == EdidProfile::P1080p30
                        && src.height == 1080 && src.fps >= 29 && is_native && self.input_state() == InputState::Locked
                    {
                        fps_low_secs = if fps < level.fps as f32 * 0.85 { fps_low_secs + 1 } else { 0 };
                        if fps_low_secs >= 10 {
                            warn!("1080p30 capture only reaches {fps:.0} fps: switching EDID to 1080p25 (D3 fallback)");
                            return Outcome::EdidFallback;
                        }
                    }
                }
                _ = app.hub.membership.notified() => {
                    if self.evaluate(src, Instant::now()) {
                        return Outcome::Reconfigure;
                    }
                }
                _ = ttick.tick() => {
                    match self.backend {
                        Backend::Tc358743 | Backend::HdmiRx => match v4l2::query_dv_timings(&self.device).await {
                            Ok(Some(t)) if (t.width, t.height, t.fps) != (src.width, src.height, src.fps) => {
                                info!("HDMI source mode changed: {}x{}@{} -> {}x{}@{}", src.width, src.height, src.fps, t.width, t.height, t.fps);
                                return Outcome::SourceChanged;
                            }
                            Ok(Some(_)) => {}
                            Ok(None) => return Outcome::NoSignal,
                            Err(e) => debug!("timing poll failed: {e}"),
                        },
                        Backend::Test if app.sim.input_dropped() => return Outcome::NoSignal,
                        Backend::Uvc if v4l2::is_replaced(&self.device, self.card_seen.as_ref()) => return Outcome::NoSignal,
                        _ => {}
                    }
                }
                c = cmds.recv() => match c {
                    None => return Outcome::Shutdown,
                    Some(SupervisorCmd::Encoder) => {
                        tokio::spawn(crate::encoders::follow_mode(app.clone()));
                    }
                    Some(SupervisorCmd::ApplyQuality) => {
                        self.apply_quality_settings();
                        // The same for the mode of the capture card.
                        if self.backend == Backend::Uvc && self.pick_card().0 != src {
                            return Outcome::Reconfigure;
                        }
                        // Another largest video, or the encoder is measured now.
                        let ladder = self.ladder(src);
                        if app.quality.lock().unwrap().ladder() != ladder {
                            return Outcome::Reconfigure;
                        }
                        if self.evaluate(src, Instant::now()) {
                            return Outcome::Reconfigure;
                        }
                    }
                    Some(SupervisorCmd::Restart) => {
                        info!("video pipeline restart requested");
                        return Outcome::Reconfigure;
                    }
                    Some(SupervisorCmd::Rescan) => {
                        info!("HDMI rescan requested");
                        return Outcome::Rescan;
                    }
                }
            }
        }
    }

    /// Does this failure come from the capture device?
    fn is_capture(&self, reason: &str) -> bool {
        crate::diagnose::is_capture_failure(reason) || (self.backend == Backend::Uvc && !v4l2::device_exists(&self.device))
    }

    async fn on_failure(&mut self, reason: String, cmds: &mut mpsc::Receiver<SupervisorCmd>) -> Option<Outcome> {
        self.fails += 1;
        // D211: a card that is unplugged or does not open says nothing about the encoder.
        let capture = self.is_capture(&reason);
        // The main stream fails alone too, so the light one was not the reason.
        if self.second.block.as_ref().is_some_and(|b| !b.sure && b.since.elapsed() < Duration::from_secs(30)) {
            self.second.block = None;
        }
        self.capture_fails += u32::from(capture);
        self.mode_failed(&reason);
        let n = self.fails;
        {
            let mut i = self.app.input.lock().unwrap();
            i.failures = n;
            i.last_error = Some(reason.clone());
        }
        self.mark_lost(&reason);
        warn!("video input failure #{n}: {reason}");
        if crate::diagnose::is_no_picture_failure(&reason) {
            self.no_picture += 1;
            // An unsupported-mode diagnosis is more specific than the HDCP guess.
            let tc = self.backend == Backend::Tc358743;
            let fast = self.source.filter(|&(w, h, f)| tc && crate::diagnose::near_limit(w, h, f));
            let enough = self.no_picture >= crate::diagnose::NO_PICTURE_THRESHOLD;
            let protected = if tc && enough { read_protection(&self.app, &self.device).await } else { None };
            if let Some((w, h, f)) = fast.filter(|_| enough && protected != Some(true)) {
                // D130: a mode at the board's limit explains a missing picture better than HDCP.
                self.set_hint(Some(crate::diagnose::no_picture_near_limit(w, h, f)));
            } else if !self.hint_is_mode()
                && let Some(h) = crate::diagnose::no_picture(tc, self.no_picture, protected)
            {
                self.set_hint(Some(h));
            }
        } else {
            self.no_picture = 0;
        }
        let tc = self.backend == Backend::Tc358743;
        let step = if n <= 5 { n } else { 3 + (n - 6) % 3 };
        let backoff = match n {
            1 => Duration::from_secs(1),
            2 => Duration::from_secs(2),
            _ => Duration::from_secs((1u64 << (n - 2).min(5)).min(30)),
        };
        match step {
            3 if tc => {
                info!("recovery: forcing an HDMI rescan");
                self.write_edid().await;
            }
            4 if self.zero_copy => {
                warn!("recovery: disabling zero-copy capture");
                self.zero_copy = false;
            }
            5 if tc => self.reload_modules().await,
            _ => {}
        }
        if n == 5 {
            error!("video input keeps failing after {n} attempts. Still trying (last error: {reason})");
        }
        // Last resort on boards nobody has tested: hardware encoders depend on
        // the chip, its firmware and the GStreamer plugin version (on the Zero W
        // the firmware refused CBR, for example). After two recovery rounds,
        // use the next encoder that works: another GPU, or at the end software, which is
        // slower, but a picture. Cleared on restart, so a fixed firmware/plugin is
        // picked up again.
        let own = n - self.capture_fails - self.fails_before;
        if !capture && own == SW_FALLBACK_AFTER && self.encoder.is_hardware() && !self.sw_fallback {
            match self.app.encoders.fall_back(&self.app.cfg, &self.chosen, &reason).await {
                Some(c) => {
                    error!("hardware encoder {} keeps failing. Using {} until the next restart", self.chosen.element, c.element);
                    self.sw_fallback = !c.encoder.is_hardware();
                    self.app.input.lock().unwrap().encoder = format!("{} (fallback)", c.encoder.as_str());
                    self.use_encoder(c);
                    self.zero_copy = false;
                }
                None => self.sw_fallback = true,
            }
        }
        self.wait(backoff, cmds).await
    }

    async fn on_no_signal(&mut self, reason: &str, cmds: &mut mpsc::Receiver<SupervisorCmd>) -> Option<Outcome> {
        self.mark_lost(reason);
        self.no_picture = 0;
        let hint = match self.backend {
            Backend::Uvc if self.card_seen.is_some() && v4l2::resolves("auto") => crate::diagnose::OTHER_DEVICE,
            Backend::Uvc => no_device_hint(&self.app.cfg),
            _ if self.device == "auto" => no_device_hint(&self.app.cfg),
            _ => crate::diagnose::NO_SIGNAL,
        };
        self.set_hint(Some(hint.into()));
        // D94: a source is plugged in (5 V on the cable) but sends nothing:
        // offer the next 720p rate, giving each a few seconds to lock.
        if self.backend == Backend::Tc358743 && self.rate_search {
            let dev = self.device.clone();
            match v4l2::get_ctrl(&dev, "power_present").await {
                Some(0) => self.rates_tried.clear(),
                Some(_) if self.last_rescan.elapsed() > RATE_WAIT => {
                    if let Some(next) = next_rate(learned_rate(&self.app), &self.rates_tried) {
                        self.rates_tried.push(next);
                        self.profile = next;
                        info!("source plugged in but no picture: offering {}", next.as_str());
                        self.write_edid().await;
                        return self.wait(Duration::from_secs(1), cmds).await;
                    }
                }
                _ => {}
            }
        }
        if self.backend == Backend::Tc358743 {
            // Each rescan rewrites the EDID, which pulses hot-plug: the source sees
            // the monitor unplugged and plugged in again. A Mac needs 20-40 s to
            // settle after that, so frequent rescans kept it from ever settling.
            // Back off instead: 30 s, 1, 2, 4, 8 min, then every 10 min.
            if self.last_rescan.elapsed() > rescan_after(self.rescans) {
                self.rescans = self.rescans.saturating_add(1);
                info!("no HDMI signal: rescanning input (attempt {}, next in {} s)", self.rescans, rescan_after(self.rescans).as_secs());
                self.write_edid().await;
            }
            // Once per loss: each reload writes the EDID again.
            if self.lost_since.is_some_and(|t| t.elapsed() > Duration::from_secs(300) && self.last_reload < t) {
                self.reload_modules().await;
            }
        }
        self.wait(Duration::from_secs(1), cmds).await
    }
}

/// D95: below this many kbit/s the encoded picture is flat (a black frame
/// at 720p is about 20 kbit/s; a still desktop with a keyframe every second
/// is several hundred).
///
/// Only for the V4L2 encoder. The others need more for a larger black picture (nvh264enc
/// 250 kbit/s in 4K), and less for a login prompt in 720p (openh264enc 50 kbit/s). So
/// their keyframes tell it: `diagnose::is_flat`.
const FLAT_KBPS: u32 = 60;
const FLAT_AFTER: u32 = 20;

fn looks_flat(e: Encoder, kbps: u32, flat_key: bool) -> bool {
    if e == Encoder::V4l2 { kbps < FLAT_KBPS } else { flat_key }
}

/// The part of the frames that must come out. Below it for [`SLOW_AFTER`] seconds, the
/// encoder is too slow.
const KEEPS_UP: f32 = 0.85;
const SLOW_AFTER: u32 = 10;

/// D94: the setting value that searches the 720p rates.
pub const RATE_AUTO: &str = "720p-auto";
/// The order rates are tried in: lightest first (D58), then the most common.
const RATE_ORDER: [EdidProfile; 3] = [EdidProfile::P720p30, EdidProfile::P720p60, EdidProfile::P720p50];
/// How long a source gets to lock on an offered rate before the next one.
const RATE_WAIT: Duration = Duration::from_secs(15);

fn profile_setting(cfg: &Config, db: &Db) -> String {
    db.setting("video.edid_profile").ok().flatten().filter(|s| !s.is_empty()).unwrap_or_else(|| cfg.video.edid_profile.clone())
}

/// Is the 720p rate search on (`video.edid_profile = 720p-auto`)?
pub fn rate_search(app: &App) -> bool {
    profile_setting(&app.cfg, &app.db) == RATE_AUTO
}

/// The 720p rate the last source locked on.
pub fn learned_rate(app: &App) -> Option<EdidProfile> {
    learned(&app.db)
}

fn learned(db: &Db) -> Option<EdidProfile> {
    db.setting("video.edid_learned").ok().flatten().and_then(|s| EdidProfile::parse(&s)).filter(|p| RATE_ORDER.contains(p))
}

/// The next rate to offer: the remembered one first, then the order above,
/// skipping what was tried since the plug-in. `None`: all tried.
pub fn next_rate(learned: Option<EdidProfile>, tried: &[EdidProfile]) -> Option<EdidProfile> {
    learned.into_iter().chain(RATE_ORDER).find(|p| !tried.contains(p))
}

/// Wait before the next hot-plug rescan, after `done` rescans without a signal.
fn rescan_after(done: u32) -> Duration {
    Duration::from_secs((30u64 << done.min(5)).min(600))
}

/// The EDID profile to offer and whether `auto` (1080p30 with the D3 fallback
/// to 1080p25) is on. The default is 720p30 (D58); `auto` is still available. The admin GUI's choice (`video.edid_profile`, D45) wins
/// over the config file.
pub fn chosen_profile(app: &App) -> (EdidProfile, bool) {
    profile_of(&app.cfg, &app.db)
}

pub fn profile_of(cfg: &Config, db: &Db) -> (EdidProfile, bool) {
    let choice = profile_setting(cfg, db);
    if choice == RATE_AUTO {
        return (learned(db).unwrap_or(EdidProfile::P720p30), false);
    }
    match EdidProfile::parse(&choice) {
        Some(p) => (p, false),
        None if db.setting("video.edid_fallback").ok().flatten().as_deref() == Some("1080p25") => (EdidProfile::P1080p25, true),
        None => (EdidProfile::P1080p30, true),
    }
}

/// Failures (two full recovery rounds) before giving up on a hardware encoder.
const SW_FALLBACK_AFTER: u32 = 8;

/// Highest frame rate offered for 1080p sources.
/// * TC358743: what the EDID profile allows (30, or 25 after the D3 fallback);
///   the C790's two CSI lanes can't carry more anyway.
/// * Rockchip MPP, PC GPUs (NVENC, VA-API, Quick Sync), Jetson, i.MX VPU:
///   1080p60 with room to spare (`Encoder::does_1080p60`).
/// * Anything else (Pi V4L2 encoder with a USB grabber, software x264, unknown
///   V4L2 encoders): 30, safe for a Pi-class CPU and network.
pub fn fps_cap_1080(backend: Backend, encoder: Encoder, profile: EdidProfile) -> u32 {
    match (backend, encoder) {
        (Backend::Tc358743, _) => profile.fps_cap_1080(),
        (_, e) if e.does_1080p60() => 60,
        _ => 30,
    }
}

/// The mode of a capture card, or the wanted one when its list cannot be read.
pub fn card_source(want: v4l2::CardChoice, card: Option<v4l2::CardMode>) -> SourceMode {
    let (width, height, fps) = card.map_or(want, |m| (m.width, m.height, m.fps));
    SourceMode { width, height, fps }
}

/// The mode of a capture card on Automatic: the one with the most pixels a second that the
/// encoder and the settings permit. `config`: the mode of the config file, which stays if it
/// is not the default, or if nothing is better. An encoder with the base limit always has it.
///
/// `top` is level 0 for a source. `room`: the bitrate that the uplink has for one viewer
/// (`None`: it does not matter). A mode whose level 0 does not fit is of no use. The shape
/// must be the same: a card stretches the picture of the source to the mode that it gets.
pub fn auto_card(
    list: &str,
    config: v4l2::CardChoice,
    rates: &Rates,
    top: impl Fn(SourceMode) -> Level,
    room: Option<u32>,
) -> v4l2::CardChoice {
    if config != (1920, 1080, 30) || *rates == Rates::BASIC {
        return config;
    }
    let rate = |l: &Level| crate::diagnose::pixel_rate(l.width, l.height, l.fps);
    let now = top(card_source(config, v4l2::card_mode(list, config.0, config.1, config.2)));
    v4l2::card_choices(list)
        .into_iter()
        .filter(|(w, h, _)| u64::from(*w) * u64::from(config.1) == u64::from(*h) * u64::from(config.0))
        .filter_map(|m @ (width, height, fps)| {
            let l = top(SourceMode { width, height, fps });
            let whole = (l.width, l.height) == (width, height) && width >= now.width && l.fps >= now.fps.min(config.2);
            (whole && rate(&l) > rate(&now) && room.is_none_or(|r| l.bitrate_kbps <= r)).then_some((m, rate(&l)))
        })
        .max_by_key(|(m, rate)| (*rate, std::cmp::Reverse(m.2)))
        .map_or(config, |(m, _)| m)
}

/// A mode of the capture card, as the source of the picture.
pub type CardSource = (SourceMode, Option<v4l2::CardMode>);

/// The mode of the capture card for these settings. Then the better one for Automatic, if
/// there is one ([`auto_card`]). `list`: what the card lists.
pub fn card_modes(
    cfg: &Config,
    db: &Db,
    list: &str,
    limit: &EncoderLimit,
    cap_1080: u32,
    room: Option<u32>,
) -> (CardSource, Option<CardSource>) {
    let (choice, config) = (card_choice(db), (cfg.video.width, cfg.video.height, cfg.video.fps));
    let of = |want: v4l2::CardChoice| {
        let card = v4l2::card_mode(list, want.0, want.1, want.2);
        (card_source(want, card), card)
    };
    let plain = of(choice.unwrap_or(config));
    if choice.is_some() {
        return (plain, None);
    }
    let (rates, lifted) = (max_mode(db).rates(limit), quality::board_limit_lifted(db));
    let best = of(auto_card(list, config, &rates, |src| quality::board_ladder(src, cap_1080, lifted, &rates)[0], room));
    (plain, Some(best).filter(|b| b.0 != plain.0))
}

/// The mode that the admin chose for the capture card (D212). `None`: automatic.
pub fn card_choice(db: &Db) -> Option<v4l2::CardChoice> {
    db.setting("video.card_mode").ok().flatten().and_then(|s| v4l2::parse_choice(&s))
}

/// The pixel format and the colorimetry for the capture caps. HDMI receivers
/// insist on their own colorimetry (and, for HdmiRx, pixel format); pinning them
/// avoids GStreamer negotiating something else and v4l2src failing ("Device wants
/// bt601 colorimetry"). A capture card: the format of the mode it lists (D134).
pub async fn capture_formats(backend: Backend, device: &str, card: Option<v4l2::CardMode>) -> (Option<&'static str>, Option<&'static str>) {
    match backend {
        Backend::Uvc => (card.map(|m| m.format), None),
        Backend::Tc358743 | Backend::HdmiRx => {
            let cap = v4l2::capture_format(device).await;
            (cap.pixel.filter(|_| backend == Backend::HdmiRx), cap.colorimetry)
        }
        _ => (None, None),
    }
}

/// What the dashboard says while there is no capture device (D211).
fn no_device_hint(cfg: &crate::config::Config) -> &'static str {
    let camera_board = crate::board::current().capture.backend == "tc358743" && Backend::parse(&cfg.video.backend) != Some(Backend::Uvc);
    if v4l2::resolves(&cfg.video.device) {
        crate::diagnose::NO_ANSWER
    } else if v4l2::only_a_camera() {
        crate::diagnose::ONLY_CAMERA
    } else if camera_board {
        crate::diagnose::NO_BOARD
    } else {
        crate::diagnose::NO_CARD
    }
}

/// D211: no capture device at the start. Wait until one is there: the backend
/// for it and its name. `None`: the server stops.
async fn wait_for_device(app: &Arc<App>, cmds: &mut mpsc::Receiver<SupervisorCmd>) -> Option<(Backend, String)> {
    warn!("no capture device ({}). Waiting for one", app.cfg.video.device);
    let show = || {
        let hint = Some(no_device_hint(&app.cfg).to_string());
        app.input.lock().unwrap().hint.clone_from(&hint);
        app.hub.update_status(|s| (s.input, s.hint) = (InputState::Lost, hint));
    };
    {
        let mut i = app.input.lock().unwrap();
        i.backend = "none".into();
        i.lost_since = Some(crate::db::unix_now());
    }
    show();
    let mut cfg = app.cfg.clone();
    loop {
        let end = tokio::time::Instant::now() + Duration::from_secs(2);
        while let Ok(c) = tokio::time::timeout_at(end, cmds.recv()).await {
            // The other settings are read when the device is there.
            if matches!(c?, SupervisorCmd::Encoder) {
                tokio::spawn(crate::encoders::follow_mode(app.clone()));
            }
        }
        cfg.video.device = v4l2::resolve_now(&app.cfg.video.device);
        let found = pipeline::detect_backend(&cfg).await;
        if !pipeline::no_device(&cfg, found) {
            let mut i = app.input.lock().unwrap();
            (i.hint, i.lost_since) = (None, None);
            drop(i);
            app.hub.update_status(|s| (s.input, s.hint) = (InputState::Starting, None));
            return Some((found, cfg.video.device));
        }
        show();
    }
}

/// Only the Raspberry Pi passes the picture from the camera connector to its encoder without a copy.
pub fn zero_copy(cfg: &Config, backend: Backend, encoder: Encoder, pi_codec: bool) -> bool {
    cfg.video.zero_copy && backend == Backend::Tc358743 && encoder == Encoder::V4l2 && pi_codec
}

pub async fn run(app: Arc<App>, mut cmds: mpsc::Receiver<SupervisorCmd>) {
    let mut device = app.cfg.video.device.clone();
    let mut backend = pipeline::detect_backend(&app.cfg).await;
    app.encoders.load(&app.db);
    // At the same time as the wait for a device: the tests of the encoders can take a while.
    let choice = {
        let app = app.clone();
        tokio::spawn(async move {
            let c = app.encoders.choose(&app.cfg).await;
            app.input.lock().unwrap().encoder = c.encoder.as_str().into();
            c
        })
    };
    if pipeline::no_device(&app.cfg, backend) {
        match wait_for_device(&app, &mut cmds).await {
            Some((b, d)) => (backend, device) = (b, d),
            None => return,
        }
    }
    let chosen = match choice.await {
        Ok(c) => c,
        Err(e) => {
            error!("the test of the encoders stopped: {e}");
            Encoder::X264.into()
        }
    };
    let encoder = chosen.encoder;
    let (profile, auto_edid) = chosen_profile(&app);
    let pi_codec = v4l2::pi_codec();
    let zero_copy = zero_copy(&app.cfg, backend, encoder, pi_codec);
    info!("video backend {}, encoder {}, device {}", backend.as_str(), encoder.as_str(), device);
    {
        let mut i = app.input.lock().unwrap();
        i.backend = backend.as_str().into();
        i.encoder = encoder.as_str().into();
        i.device = device.clone();
        i.edid_profile = if backend == Backend::Tc358743 { profile.as_str().into() } else { "n/a".into() };
    }
    let long_ago = Instant::now() - Duration::from_secs(3600);
    let mut s = Sup {
        app: app.clone(),
        backend,
        device,
        card_seen: None,
        card: None,
        card_list: String::new(),
        card_best: None,
        encoder,
        chosen,
        profile,
        auto_edid,
        rate_search: rate_search(&app),
        rates_tried: vec![],
        zero_copy,
        pi_codec,
        sw_fallback: false,
        fails_before: 0,
        test_overlay: backend == Backend::Test && pipeline::element_exists(&app.cfg, "timeoverlay").await,
        edid_applied: false,
        generation: 0,
        fails: 0,
        capture_fails: 0,
        lost_since: None,
        lost_error_logged: false,
        last_rescan: long_ago,
        rescans: 0,
        last_reload: Instant::now(),
        no_picture: 0,
        asking: None,
        source: None,
        unsteady: false,
        renegotiated: 0,
        slow: None,
        mode: BestMode::default(),
        second: Second::default(),
    };
    s.apply_quality_settings();

    loop {
        s.follow_selection();
        let src = match s.source_mode().await {
            Ok(m) => m,
            Err(why) => match s.on_no_signal(&why, &mut cmds).await {
                Some(Outcome::Shutdown) => return,
                Some(Outcome::Rescan) => {
                    (s.profile, s.auto_edid) = chosen_profile(&app);
                    s.rate_search = rate_search(&app);
                    s.rates_tried.clear();
                    s.edid_applied = false;
                    continue;
                }
                _ => continue,
            },
        };
        let ladder = s.ladder(src);
        let two = s.two(src, &ladder, ladder[0]);
        let (level, idx) = {
            let mut q = app.quality.lock().unwrap();
            let now = Instant::now();
            let sample = app.hub.sample_two(&ladder[0], &ladder[0], &two, now);
            q.set_ladder(ladder.clone());
            q.hold(now, &sample);
            (q.current(), q.level())
        };
        let two = s.two(src, &ladder, level);
        let light = s.light_for(&two, &ladder, level);
        app.hub.update_status(|st| st.level = idx as u8);
        if s.input_state() != InputState::Locked && s.lost_since.is_none() {
            s.set_input(InputState::Starting);
        }
        let mut out = s.run_pipeline(src, level, idx, light, &mut cmds).await;
        // With two streams in one program, a failure of the light one ends both. Without it
        // the main stream shows at once whether it was the reason.
        if let Outcome::Failed(why) = &out
            && light.is_some()
            && !s.is_capture(why)
        {
            out = if s.both_again(why) { Outcome::Reconfigure } else { Outcome::LightFailed(why.clone()) };
        }
        let follow = match out {
            Outcome::Reconfigure | Outcome::SourceChanged => None,
            Outcome::LightFailed(why) => {
                let sure = !why.starts_with("video ") && !why.starts_with("no video ") || pipeline::is_light_failure(&why);
                s.block_light(src, why, sure);
                None
            }
            Outcome::EdidFallback => {
                s.profile = EdidProfile::P1080p25;
                let _ = app.db.set_setting("video.edid_fallback", "1080p25");
                s.edid_applied = false;
                None
            }
            Outcome::Rescan => {
                (s.profile, s.auto_edid) = chosen_profile(&app);
                s.rate_search = rate_search(&app);
                s.rates_tried.clear();
                s.edid_applied = false;
                None
            }
            Outcome::NoSignal => s.on_no_signal("HDMI signal lost", &mut cmds).await,
            Outcome::Failed(reason) => s.on_failure(reason, &mut cmds).await,
            Outcome::Shutdown => return,
        };
        match follow {
            Some(Outcome::Shutdown) => return,
            Some(Outcome::Rescan) => {
                (s.profile, s.auto_edid) = chosen_profile(&app);
                s.rate_search = rate_search(&app);
                s.rates_tried.clear();
                s.edid_applied = false;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod board_tests {
    use super::*;

    #[test]
    fn rates_are_tried_remembered_first_then_lightest() {
        use EdidProfile::*;
        assert_eq!(next_rate(None, &[]), Some(P720p30));
        assert_eq!(next_rate(None, &[P720p30]), Some(P720p60));
        assert_eq!(next_rate(Some(P720p60), &[]), Some(P720p60), "the rate that worked last time first");
        assert_eq!(next_rate(Some(P720p60), &[P720p60]), Some(P720p30));
        assert_eq!(next_rate(None, &[P720p30, P720p60, P720p50]), None, "all tried: back to normal rescans");
    }

    #[test]
    fn hot_plug_rescans_back_off() {
        let s: Vec<u64> = (0..8).map(|n| rescan_after(n).as_secs()).collect();
        assert_eq!(s, [30, 60, 120, 240, 480, 600, 600, 600]);
    }

    #[test]
    fn frame_rate_cap_per_board() {
        // C790 on any Pi: the EDID profile decides (30, or 25 after the fallback).
        assert_eq!(fps_cap_1080(Backend::Tc358743, Encoder::V4l2, EdidProfile::P1080p30), 30);
        assert_eq!(fps_cap_1080(Backend::Tc358743, Encoder::X264, EdidProfile::P1080p25), 25);
        // Rockchip MPP encodes 1080p60 with room to spare.
        assert_eq!(fps_cap_1080(Backend::HdmiRx, Encoder::Mpp, EdidProfile::P1080p30), 60);
        assert_eq!(fps_cap_1080(Backend::Uvc, Encoder::Mpp, EdidProfile::P1080p30), 60);
        // Everything else stays at a Pi-safe 30.
        assert_eq!(fps_cap_1080(Backend::HdmiRx, Encoder::X264, EdidProfile::P1080p30), 30);
        assert_eq!(fps_cap_1080(Backend::Uvc, Encoder::V4l2, EdidProfile::P1080p30), 30);
    }

    #[test]
    fn only_hardware_encoders_get_the_software_fallback() {
        assert!(Encoder::V4l2.is_hardware() && Encoder::Mpp.is_hardware());
        assert!(!Encoder::X264.is_hardware() && !Encoder::OpenH264.is_hardware());
        assert_eq!(Encoder::Mpp.element(), "mpph264enc");
    }
}

#[cfg(test)]
mod sup_tests {
    use super::*;
    use std::path::PathBuf;

    /// A private data dir with a fake `gst-launch-1.0` (prints `au.bin`, a
    /// line on stderr, then waits or exits) and a `gst-inspect-1.0` that
    /// finds every element.
    fn rig(name: &str, script: &str) -> (Arc<App>, mpsc::Sender<SupervisorCmd>, mpsc::Receiver<SupervisorCmd>, PathBuf) {
        let dir = crate::testtmp::dir(&format!("input-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        let launch = dir.join("gst-launch-1.0");
        // Like the real one, a fake that sends pictures ends the short test of an encoder.
        let short = if script.contains("au.bin") { "case \"$*\" in *num-buffers=5*) cat \"$D/au.bin\"; exit 0 ;; esac" } else { "" };
        std::fs::write(&launch, format!("#!/bin/sh\nD='{}'\n{short}\n{script}\n", dir.display())).unwrap();
        std::fs::write(dir.join("gst-inspect-1.0"), "#!/bin/sh\nexit 0\n").unwrap();
        for f in ["gst-launch-1.0", "gst-inspect-1.0"] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.join(f), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut au = Vec::new();
        for (t, body) in [(9u8, &[0xf0u8][..]), (7, &[0x64, 0x00, 0x28, 0xac]), (8, &[0xee, 0x3c, 0x80]), (5, &[0x88, 0x84, 0x00])] {
            au.extend_from_slice(&[0, 0, 0, 1, 0x60 | t]);
            au.extend_from_slice(body);
        }
        // Two P-frames after the keyframe: the parser hands on an access unit when the next one starts.
        for i in 0..2u8 {
            au.extend_from_slice(&[0, 0, 0, 1, 0x69, 0xf0, 0, 0, 0, 1, 0x61, 0x9a, 0x01, i]);
        }
        std::fs::write(dir.join("au.bin"), au).unwrap();
        let mut cfg = Config::default();
        cfg.network.netd_socket.clear();
        cfg.video.gst_launch = launch.to_string_lossy().into_owned();
        cfg.video.device = dir.join("video0").to_string_lossy().into_owned();
        cfg.server.data_dir = dir.join("data");
        let (app, _old) = crate::tests::test_app_with(cfg);
        let (tx, rx) = mpsc::channel(16);
        (app, tx, rx, dir)
    }

    fn sup(app: &Arc<App>, backend: Backend, encoder: Encoder) -> Sup {
        Sup {
            app: app.clone(),
            backend,
            device: app.cfg.video.device.clone(),
            card_seen: None,
            card: None,
            encoder,
            chosen: encoder.into(),
            profile: EdidProfile::P720p60,
            auto_edid: false,
            rate_search: false,
            rates_tried: vec![],
            zero_copy: false,
            pi_codec: false,
            sw_fallback: false,
            fails_before: 0,
            test_overlay: false,
            edid_applied: false,
            generation: 0,
            fails: 0,
            capture_fails: 0,
            lost_since: None,
            lost_error_logged: false,
            last_rescan: Instant::now(),
            rescans: 0,
            last_reload: Instant::now(),
            no_picture: 0,
            asking: None,
            source: None,
            unsteady: false,
            renegotiated: 0,
            slow: None,
            mode: BestMode::default(),
            second: Second::default(),
            card_list: String::new(),
            card_best: None,
        }
    }

    fn hint(app: &App) -> Option<String> {
        app.input.lock().unwrap().hint.clone()
    }

    fn ago(s: u64) -> Instant {
        Instant::now() - Duration::from_secs(s)
    }

    /// The recovery ladder (module docs): restarts, a forced HDMI rescan,
    /// zero-copy off, a driver reload, and after two rounds the software
    /// encoder: every step recorded for the dashboard.
    #[tokio::test]
    async fn the_recovery_ladder_ends_in_the_software_encoder() {
        let (app, tx, mut rx, dir) = rig("ladder", "exit 1");
        let mut s = sup(&app, Backend::Tc358743, Encoder::V4l2);
        s.zero_copy = true;
        for n in 1..=9u32 {
            // A queued command ends each back-off at once.
            tx.send(SupervisorCmd::Restart).await.unwrap();
            let out = s.on_failure(format!("video pipeline exited (status 1): failure {n}"), &mut rx).await;
            assert!(matches!(out, Some(Outcome::Reconfigure)), "failure {n}");
            let i = app.input.lock().unwrap().clone();
            assert_eq!(i.failures, n);
            assert_eq!(i.last_error.as_deref(), Some(format!("video pipeline exited (status 1): failure {n}").as_str()));
            assert!(i.lost_since.is_some());
            match n {
                1 | 2 => assert!(!s.edid_applied),
                3 => {
                    assert!(s.edid_applied, "a forced rescan rewrites the EDID");
                    assert!(std::fs::read_to_string(dir.join("data/edid.txt")).unwrap().len() > 100);
                    assert_eq!(i.edid_profile, "720p60");
                    assert!(s.zero_copy);
                }
                4 => assert!(!s.zero_copy, "zero-copy capture is given up"),
                8 => {
                    assert_eq!(s.encoder, Encoder::X264, "the software encoder after two rounds");
                    assert_eq!(i.encoder, "x264 (fallback)");
                    assert!(s.sw_fallback);
                }
                _ => {}
            }
        }
        assert_eq!(app.hub.status().input, InputState::Lost);
        assert_eq!(s.no_picture, 0, "a crash is not a missing picture");
        // A software encoder has no fallback of its own.
        let mut s = sup(&app, Backend::Test, Encoder::X264);
        s.fails = SW_FALLBACK_AFTER - 1;
        tx.send(SupervisorCmd::Restart).await.unwrap();
        s.on_failure("video pipeline exited (status 1)".into(), &mut rx).await;
        assert!(!s.sw_fallback && s.encoder == Encoder::X264);
    }

    /// A second GPU takes over before the processor does, and it gets its own rounds.
    #[tokio::test]
    async fn another_hardware_encoder_takes_over_before_software() {
        let (app, tx, mut rx, dir) = rig("next-gpu", "case \"$*\" in *qsvh264enc*|*x264enc*) cat \"$D/au.bin\"; exit 0 ;; esac; exit 1");
        // The first line of the rig answers each short test: only these two work here.
        let launch = dir.join("gst-launch-1.0");
        let text = std::fs::read_to_string(&launch).unwrap();
        std::fs::write(&launch, text.lines().filter(|l| !l.contains("num-buffers=5")).collect::<Vec<_>>().join("\n")).unwrap();
        let mut s = sup(&app, Backend::Uvc, Encoder::Nvenc);
        std::fs::write(dir.join("video0"), "").unwrap();
        let mut seen = vec![];
        for _ in 0..2 * SW_FALLBACK_AFTER {
            tx.send(SupervisorCmd::Restart).await.unwrap();
            s.on_failure("video pipeline exited (status 1): ERROR: from element enc".into(), &mut rx).await;
            seen.push(s.encoder);
        }
        let n = SW_FALLBACK_AFTER as usize;
        assert!(seen[..n - 1].iter().all(|e| *e == Encoder::Nvenc), "{seen:?}");
        assert!(seen[n - 1..2 * n - 1].iter().all(|e| *e == Encoder::Qsv), "{seen:?}");
        assert_eq!((s.encoder, s.sw_fallback), (Encoder::X264, true));
        assert_eq!(app.input.lock().unwrap().encoder, "x264 (fallback)");
        // The admin repairs the driver and tests again: the supervisor follows the new choice.
        s.follow_selection();
        assert_eq!(s.encoder, Encoder::X264, "nothing new");
    }

    /// No other encoder works: the one in use goes on, and it is not looked for again.
    #[tokio::test]
    async fn without_another_encoder_the_one_in_use_goes_on() {
        let (app, tx, mut rx, dir) = rig("no-other", "exit 1");
        std::fs::write(dir.join("gst-inspect-1.0"), "#!/bin/sh\necho x >> \"${0%/*}/asked\"\nexit 1\n").unwrap();
        std::fs::write(dir.join("video0"), "").unwrap();
        let mut s = sup(&app, Backend::Uvc, Encoder::Nvenc);
        let mut asked = vec![];
        for _ in 0..2 * SW_FALLBACK_AFTER {
            tx.send(SupervisorCmd::Restart).await.unwrap();
            s.on_failure("video pipeline exited (status 1): ERROR: from element enc".into(), &mut rx).await;
            asked.push(std::fs::read_to_string(dir.join("asked")).map_or(0, |t| t.lines().count()));
        }
        assert_eq!((s.encoder, s.sw_fallback), (Encoder::Nvenc, true));
        let n = SW_FALLBACK_AFTER as usize;
        assert!(asked[n - 2] == 0 && asked[n - 1] > 0 && asked.last() == Some(&asked[n - 1]), "{asked:?}");
    }

    /// A failure of the light stream after a long good time is not the next one in a row.
    #[tokio::test]
    async fn a_good_time_makes_the_wait_of_the_light_stream_short_again() {
        let (app, _tx, _rx, _dir) = rig("block", "exit 1");
        let mut s = sup(&app, Backend::Test, Encoder::X264);
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let mut fail = |ran: u64| {
            s.second.sent = Some((ago(ran), Instant::now()));
            s.block_light(src, "its encoder sends no picture".into(), true);
            s.second.block.as_ref().unwrap().wait.as_secs() / 60
        };
        assert_eq!([0, 0, 90, 599].map(&mut fail), [10, 20, 40, 80]);
        assert_eq!([601, 0, 86_400, 5].map(&mut fail), [10, 20, 10, 20]);
    }

    /// The same when both streams ran well for a long time, and the second try after the end of
    /// the program then fails. Also when the light stream ended before because nobody watched.
    #[tokio::test]
    async fn a_good_time_before_the_second_try_counts_too() {
        let (app, _tx, mut rx, _dir) = rig("block-again", "exit 1");
        let mut s = sup(&app, Backend::Test, Encoder::X264);
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let mut wait = vec![];
        for (ran, ends) in [(7200, "killed"), (7200, "nobody"), (60, "killed"), (60, "nobody")] {
            s.second = Second::default();
            for _ in 0..3 {
                s.block_light(src, "its encoder sends no picture".into(), true);
            }
            s.second.sent = Some((ago(ran), Instant::now()));
            if ends == "killed" {
                assert!(s.both_again("video pipeline exited (SIGKILL): "));
            } else {
                let (l, i) = level(&app);
                s.run_pipeline(src, l, i, None, &mut rx).await;
            }
            s.second.sent = Some((ago(5), Instant::now()));
            s.block_light(src, "video pipeline exited (SIGKILL): ".into(), false);
            wait.push(s.second.block.as_ref().unwrap().wait.as_secs() / 60);
        }
        assert_eq!(wait, [10, 10, 80, 80]);
    }

    /// The log is the only place that explains a new start of the video.
    #[test]
    fn the_log_says_why_the_level_changed() {
        let text = |from, to, reason, rec| level_reason(&quality::Change { from, to, reason }, rec);
        assert_eq!(text(1, 0, Reason::Needed, true), "a recording needs it");
        assert_eq!(text(1, 0, Reason::Needed, false), "a viewer can play more");
        assert_eq!(text(1, 0, Reason::Decoder, true), "each viewer of the main stream can play it");
        assert_eq!(text(0, 1, Reason::Decoder, false), "a viewer cannot play more");
    }

    /// The whole program ended. Only a light stream that has worked gets one more try, and
    /// only one in a while.
    #[tokio::test]
    async fn both_streams_get_one_more_try_when_the_program_ends() {
        let (app, _tx, _rx, _dir) = rig("again", "exit 1");
        let mut s = sup(&app, Backend::Test, Encoder::X264);
        let mut again = |ran: u64, last: Option<u64>, why: &str| {
            s.second.sent = Some((ago(ran), Instant::now()));
            s.second.tried_again = last.map(ago);
            s.both_again(why)
        };
        let killed = "video pipeline exited (SIGKILL): ";
        assert!(again(60, None, killed));
        assert!(again(60, Some(700), killed), "the last try is long ago");
        assert!(!again(60, Some(500), killed));
        assert!(!again(3, None, killed), "it did not work yet");
        let light = "video pipeline exited (1): ERROR: from element /GstPipeline:pipeline0/GstX264Enc:light: No memory";
        assert!(!again(60, None, light), "the light stream is the reason");
    }

    /// Zero-copy capture is for the encoder of the Pi only: it ends with a change to
    /// software (x264enc cannot read these buffers) and comes back with the Pi's encoder.
    #[tokio::test]
    async fn zero_copy_follows_the_encoder() {
        let (mut app, _tx, mut rx, _dir) = rig("zero-copy", "exit 1");
        Arc::get_mut(&mut app).unwrap().cfg.video.zero_copy = true;
        let mut s = sup(&app, Backend::Tc358743, Encoder::V4l2);
        (s.pi_codec, s.zero_copy) = (true, true);
        let (l, i) = level(&app);
        for (e, io) in [(Encoder::X264, "io-mode=auto"), (Encoder::V4l2, "io-mode=dmabuf"), (Encoder::OpenH264, "io-mode=auto")] {
            app.encoders.select(e.into());
            s.follow_selection();
            s.run_pipeline(src(&app), l, i, None, &mut rx).await;
            let line = app.input.lock().unwrap().pipeline.clone();
            assert!(line.contains(io) && line.contains(e.element()), "{line}");
        }
        // Another board has no such encoder, also with the same names.
        s.pi_codec = false;
        app.encoders.select(Encoder::V4l2.into());
        s.follow_selection();
        assert!(!s.zero_copy);
    }

    /// G6 and D130: repeated "no frames" failures explain themselves: a mode
    /// at the board's limit first, else HDCP; a mode hint is never replaced.
    #[tokio::test]
    async fn missing_pictures_get_the_most_specific_hint() {
        let (app, tx, mut rx, _dir) = rig("nopic", "exit 1");
        let mut s = sup(&app, Backend::Tc358743, Encoder::V4l2);
        s.source = Some((1920, 1080, 50));
        for _ in 0..2 {
            tx.send(SupervisorCmd::Restart).await.unwrap();
            s.on_failure("no video frames within 8 s of start: ".into(), &mut rx).await;
        }
        assert_eq!(hint(&app), Some(crate::diagnose::no_picture_near_limit(1920, 1080, 50)));

        let mut s = sup(&app, Backend::Uvc, Encoder::X264);
        s.set_hint(None);
        for n in 1..=2 {
            tx.send(SupervisorCmd::Restart).await.unwrap();
            s.on_failure("video stalled: no frames for 3.2 s".into(), &mut rx).await;
            assert_eq!(s.no_picture, n);
        }
        assert_eq!(hint(&app), crate::diagnose::no_picture(false, 2, None));
        tx.send(SupervisorCmd::Restart).await.unwrap();
        s.on_failure("video pipeline exited (status 3)".into(), &mut rx).await;
        assert_eq!(s.no_picture, 0);

        let mode = crate::diagnose::unsupported_mode(3840, 2160, 30).unwrap();
        s.set_hint(Some(mode.clone()));
        for _ in 0..3 {
            tx.send(SupervisorCmd::Restart).await.unwrap();
            s.on_failure("no video frames within 8 s of start: ".into(), &mut rx).await;
        }
        assert_eq!(hint(&app), Some(mode), "the mode hint stays");
    }

    /// Commands end a wait early; a closed channel is the shutdown.
    #[tokio::test]
    async fn waits_end_on_commands() {
        let (app, tx, mut rx, _dir) = rig("wait", "exit 1");
        let mut s = sup(&app, Backend::Test, Encoder::X264);
        assert!(s.wait(Duration::from_millis(10), &mut rx).await.is_none(), "the time is up");
        app.db.set_setting("quality.auto", "0").unwrap();
        tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
        assert!(s.wait(Duration::from_secs(10), &mut rx).await.is_none());
        assert!(!app.hub.status().auto_quality, "quality settings applied");
        tx.send(SupervisorCmd::Rescan).await.unwrap();
        assert!(matches!(s.wait(Duration::from_secs(10), &mut rx).await, Some(Outcome::Rescan)));
        drop(tx);
        assert!(matches!(s.wait(Duration::from_secs(10), &mut rx).await, Some(Outcome::Shutdown)));
    }

    /// No signal: the hint, then hot-plug rescans with back-off and, after
    /// five minutes, a driver reload.
    #[tokio::test]
    async fn no_signal_rescans_and_reloads() {
        let (app, tx, mut rx, dir) = rig("nosig", "exit 1");
        let mut s = sup(&app, Backend::Tc358743, Encoder::V4l2);
        s.rate_search = true;
        s.last_rescan = ago(3600);
        tx.send(SupervisorCmd::Restart).await.unwrap();
        assert!(matches!(s.on_no_signal("no HDMI signal", &mut rx).await, Some(Outcome::Reconfigure)));
        assert_eq!(hint(&app).as_deref(), Some(crate::diagnose::NO_SIGNAL));
        assert_eq!(app.hub.status().input, InputState::Lost);
        assert_eq!(s.rescans, 1);
        assert!(dir.join("data/edid.txt").exists());
        // Rescanned just now: not again; lost for more than five minutes: reload.
        s.lost_since = Some(ago(400));
        s.last_reload = ago(500);
        let reloaded = s.last_reload;
        tx.send(SupervisorCmd::Restart).await.unwrap();
        s.on_no_signal("no HDMI signal", &mut rx).await;
        assert_eq!(s.rescans, 1);
        assert!(s.last_reload > reloaded, "a driver reload was tried");
        // Once per loss: a source that is off all night is no driver problem.
        s.lost_since = Some(ago(800));
        s.last_reload = ago(400);
        let reloaded = s.last_reload;
        tx.send(SupervisorCmd::Restart).await.unwrap();
        s.on_no_signal("no HDMI signal", &mut rx).await;
        assert_eq!(s.last_reload, reloaded, "reloaded again in the same loss");
        // The next loss can have one more.
        s.lost_since = Some(ago(301));
        tx.send(SupervisorCmd::Restart).await.unwrap();
        s.on_no_signal("no HDMI signal", &mut rx).await;
        assert!(s.last_reload > reloaded, "a new loss");
        // Other receivers keep their own EDID and are only watched.
        let mut s = sup(&app, Backend::HdmiRx, Encoder::Mpp);
        s.last_rescan = ago(3600);
        tx.send(SupervisorCmd::Restart).await.unwrap();
        s.on_no_signal("no HDMI signal", &mut rx).await;
        assert_eq!(s.rescans, 0);
    }

    /// An HDMI mode saved while the picture fails is the one that the source
    /// gets next (the save asks for a rescan, which ends the wait).
    #[tokio::test]
    async fn a_mode_saved_between_attempts_is_used() {
        use crate::netd::nm::script::Script;
        let (app, _tx, _rx, dir) = rig("mode-wait", "exit 1");
        let mut cfg = app.cfg.clone();
        cfg.video.backend = "tc358743".into();
        let dev = cfg.video.device.clone();
        let (app, _old) = crate::tests::test_app_with(cfg);
        let (tx, rx) = mpsc::channel(16);
        let s = Script::new(&[
            (
                format!("v4l2-ctl -d {dev} --query-dv-timings").as_str(),
                Ok("Active width: 1280\nActive height: 720\nPixelclock: 74250000 Hz (60.00 frames per second)\n"),
            ),
            ("v4l2-ctl", Ok("")),
        ]);
        let fake = crate::netd_tools::host::Fake { root: dir.join("root"), runner: s, pm: "", os: "" };
        let task = tokio::spawn(crate::netd_tools::host::with(fake, run(app.clone(), rx)));
        crate::tests::eventually("two failures", 20, || app.input.lock().unwrap().failures == 2).await;
        assert_eq!(app.input.lock().unwrap().edid_profile, "720p30");
        app.db.set_setting("video.edid_profile", "720p50").unwrap();
        tx.send(SupervisorCmd::Rescan).await.unwrap();
        crate::tests::eventually("the saved mode is written", 10, || app.input.lock().unwrap().edid_profile == "720p50").await;
        task.abort();
    }

    /// Lost for a minute: logged once as an error; recovered: the rate the
    /// source locked on is remembered and audited (D94).
    #[tokio::test]
    async fn lost_then_recovered_remembers_the_rate() {
        let (app, _tx, _rx, _dir) = rig("recover", "exit 1");
        let mut s = sup(&app, Backend::Tc358743, Encoder::V4l2);
        s.mark_lost("cable");
        assert!(!s.lost_error_logged);
        s.lost_since = Some(ago(61));
        s.mark_lost("cable");
        assert!(s.lost_error_logged);
        s.rate_search = true;
        s.rates_tried = vec![EdidProfile::P720p30];
        s.fails = 4;
        s.set_hint(Some("x".into()));
        s.mark_recovered();
        assert!(s.lost_since.is_none() && s.rates_tried.is_empty());
        assert_eq!((s.fails, hint(&app)), (0, None));
        assert_eq!(learned_rate(&app), Some(EdidProfile::P720p60));
        let rates = || app.db.audit_list(0, None, "").unwrap().into_iter().filter(|e| e.action == "hdmi.rate").count();
        assert_eq!(rates(), 1);
        let e = app.db.audit_list(0, None, "").unwrap().into_iter().find(|e| e.action == "hdmi.rate").unwrap();
        assert_eq!(e.target, "720p60 (was not known)");
        s.mark_recovered();
        assert_eq!(rates(), 1, "the same rate again is not news");
        app.db.set_setting("video.edid_profile", RATE_AUTO).unwrap();
        assert!(rate_search(&app));
        assert_eq!(chosen_profile(&app), (EdidProfile::P720p60, false), "the remembered rate");
        app.db.set_setting("video.edid_profile", "auto").unwrap();
        assert!(!rate_search(&app));
        assert_eq!(chosen_profile(&app), (EdidProfile::P1080p30, true), "1080p30 with the D3 fallback");
    }

    #[tokio::test]
    async fn chosen_profiles() {
        let (app, _tx, _rx, _dir) = rig("profile", "exit 1");
        app.db.set_setting("video.edid_profile", "nonsense").unwrap();
        app.db.set_setting("video.edid_fallback", "1080p25").unwrap();
        assert_eq!(chosen_profile(&app), (EdidProfile::P1080p25, true), "the D3 fallback is remembered");
        app.db.set_setting("video.edid_profile", "720p50").unwrap();
        assert_eq!(chosen_profile(&app), (EdidProfile::P720p50, false));
        app.db.set_setting("video.edid_profile", RATE_AUTO).unwrap();
        app.db.set_setting("video.edid_learned", "1080p30").unwrap();
        assert_eq!(learned_rate(&app), None, "only 720p rates are searched");
        assert_eq!(chosen_profile(&app), (EdidProfile::P720p30, false));
    }

    /// Where the source mode comes from per backend.
    #[tokio::test]
    async fn source_modes_per_backend() {
        let (app, _tx, _rx, dir) = rig("mode", "exit 1");
        // The C790 gets TapKVM's EDID first; no receiver here, so no timings.
        let mut s = sup(&app, Backend::Tc358743, Encoder::V4l2);
        assert!(s.source_mode().await.is_err());
        assert!(s.edid_applied && dir.join("data/edid.txt").exists());
        std::fs::remove_file(dir.join("data/edid.txt")).unwrap();
        let mut s = sup(&app, Backend::HdmiRx, Encoder::Mpp);
        assert!(s.source_mode().await.is_err());
        assert!(!dir.join("data/edid.txt").exists(), "other receivers keep their own EDID");
        let c = &app.cfg.video;
        std::fs::write(&c.device, "").unwrap();
        let m = sup(&app, Backend::Uvc, Encoder::X264).source_mode().await.unwrap();
        assert_eq!((m.width, m.height, m.fps), (c.width, c.height, c.fps), "the configured mode");

        let (mut app, _tx, _rx, _dir) = rig("mode-sim", "exit 1");
        Arc::get_mut(&mut app).unwrap().sim = crate::app::Simulation {
            input_drop: Some((Duration::from_secs(60), Duration::from_secs(60))),
            started: Some(Instant::now()),
            ..Default::default()
        };
        assert_eq!(sup(&app, Backend::Test, Encoder::X264).source_mode().await.err().as_deref(), Some("simulated signal loss"));
    }

    /// D211: a capture card that is unplugged is a missing device. The hardware encoder
    /// stays, and the picture comes back when the card does.
    #[tokio::test]
    async fn an_unplugged_capture_card_does_not_cost_the_encoder() {
        let (app, tx, mut rx, dir) = rig("unplug", "exit 1");
        let mut s = sup(&app, Backend::Uvc, Encoder::V4l2);
        let why = s.source_mode().await.expect_err("no device");
        tx.send(SupervisorCmd::Restart).await.unwrap();
        s.on_no_signal(&why, &mut rx).await;
        assert_eq!(hint(&app).as_deref(), Some(crate::diagnose::NO_CARD), "not a word about an HDMI cable");
        assert_eq!(app.input.lock().unwrap().failures, 0);
        // The card disappears between the check and the start, again and again.
        for _ in 0..SW_FALLBACK_AFTER + 2 {
            tx.send(SupervisorCmd::Restart).await.unwrap();
            s.on_failure("video pipeline exited (exit status: 1): ERROR: pipeline doesn't want to preroll.".into(), &mut rx).await;
        }
        assert_eq!((s.encoder, s.sw_fallback), (Encoder::V4l2, false));
        std::fs::write(dir.join("video0"), "").unwrap();
        assert!(s.source_mode().await.is_ok());
        for _ in 0..SW_FALLBACK_AFTER + 2 {
            tx.send(SupervisorCmd::Restart).await.unwrap();
            s.on_failure(
                "video pipeline exited: ERROR: from element /GstPipeline:pipeline0/GstV4l2Src:v4l2src0: Could not read from resource."
                    .into(),
                &mut rx,
            )
            .await;
        }
        assert_eq!((s.encoder, s.sw_fallback), (Encoder::V4l2, false));
        // A failure of the encoder still ends in the software encoder.
        for _ in 0..SW_FALLBACK_AFTER {
            tx.send(SupervisorCmd::Restart).await.unwrap();
            s.on_failure("video pipeline exited: ERROR: from element v4l2h264enc0".into(), &mut rx).await;
        }
        assert_eq!((s.encoder, s.sw_fallback), (Encoder::X264, true));
    }

    /// A folder with the video devices of a machine: (node, name, driver, bus).
    fn machine_with(root: &std::path::Path, nodes: &[(&str, &str, &str, &str)]) {
        let class = root.join("sys/class/video4linux");
        let _ = std::fs::remove_dir_all(&class);
        let _ = std::fs::remove_dir_all(root.join("dev"));
        std::fs::create_dir_all(root.join("dev")).unwrap();
        for (n, name, driver, bus) in nodes {
            let dev = class.join(n).join("device");
            std::fs::create_dir_all(&dev).unwrap();
            std::fs::write(class.join(n).join("name"), name).unwrap();
            std::os::unix::fs::symlink(format!("/x/{driver}"), dev.join("driver")).unwrap();
            std::os::unix::fs::symlink(format!("/x/{bus}"), dev.join("subsystem")).unwrap();
            std::fs::write(root.join("dev").join(n), "").unwrap();
        }
    }

    const CARD: &str =
        "\t[0]: 'MJPG' (Motion-JPEG, compressed)\n\t\tSize: Discrete 1280x720\n\t\t\tInterval: Discrete 0.017s (59.940 fps)\n";

    /// D211: the card comes back as another /dev/videoN, and a camera has its old name.
    #[tokio::test]
    async fn a_capture_card_is_found_again_under_another_name() {
        use crate::netd::nm::script::Script;
        let (app, _tx, _rx, dir) = rig("renumber", "exit 1");
        let root = dir.join("root");
        let card = ("USB3.0 HD Video Capture", "uvcvideo", "usb");
        let camera = ("video0", "Integrated Camera", "uvcvideo", "usb");
        let runner = Script::new(&[("v4l2-ctl", Ok(CARD))]);
        let fake = crate::netd_tools::host::Fake { root: root.clone(), runner, pm: "", os: "" };
        let mut cfg = app.cfg.clone();
        cfg.video.device = "/dev/video0".into();
        let (app, _old) = crate::tests::test_app_with(cfg);
        let mut s = sup(&app, Backend::Uvc, Encoder::X264);
        crate::netd_tools::host::with(fake, async {
            machine_with(&root, &[("video0", card.0, card.1, card.2)]);
            let m = s.source_mode().await.unwrap();
            assert_eq!((m.width, m.height, m.fps), (1280, 720, 60), "the mode that the card lists, not the configured one");
            machine_with(&root, &[camera]);
            assert!(s.source_mode().await.is_err(), "the camera never takes the place of the card");
            machine_with(&root, &[camera, ("video2", card.0, card.1, card.2)]);
            assert!(s.source_mode().await.is_ok());
            assert_eq!(app.input.lock().unwrap().device, "/dev/video2", "sound and the page use it too");
        })
        .await;
    }

    /// D211: a card without a telling name ("USB Video") has the same rank as many webcams.
    /// After it is unplugged, only the same card or a known capture card takes its place.
    #[tokio::test]
    async fn another_device_never_takes_the_place_of_the_card() {
        use crate::netd::nm::script::Script;
        let (app, _tx, _rx, dir) = rig("identity", "exit 1");
        let root = dir.join("root");
        let fake = crate::netd_tools::host::Fake { root: root.clone(), runner: Script::new(&[("v4l2-ctl", Ok(CARD))]), pm: "", os: "" };
        let mut cfg = app.cfg.clone();
        cfg.video.device = "/dev/video0".into();
        let (app, _old) = crate::tests::test_app_with(cfg);
        let mut s = sup(&app, Backend::Uvc, Encoder::X264);
        crate::netd_tools::host::with(fake, async {
            machine_with(&root, &[("video0", "USB Video", "uvcvideo", "usb")]);
            assert!(s.source_mode().await.is_ok());
            machine_with(&root, &[("video0", "HD Device", "uvcvideo", "usb")]);
            assert!(s.source_mode().await.is_err(), "another device under the old name");
            assert_eq!(app.input.lock().unwrap().device, "", "no sound from it either");
            let (tx, mut cmds) = mpsc::channel(1);
            tx.send(SupervisorCmd::Restart).await.unwrap();
            s.on_no_signal("no capture device", &mut cmds).await;
            assert_eq!(hint(&app).as_deref(), Some(crate::diagnose::OTHER_DEVICE), "and what to do if it is the new card");
            machine_with(&root, &[("video0", "HD Device", "uvcvideo", "usb"), ("video2", "USB Video", "uvcvideo", "usb")]);
            assert!(s.source_mode().await.is_ok());
            assert_eq!(app.input.lock().unwrap().device, "/dev/video2");
            machine_with(&root, &[("video1", "USB3.0 HDMI Capture", "uvcvideo", "usb")]);
            assert!(s.source_mode().await.is_ok(), "a new capture card");
        })
        .await;
    }

    /// D211: "auto" stays a search. The first device of a hub is not the card by its number.
    #[tokio::test]
    async fn a_camera_is_not_streamed_while_the_card_is_missing() {
        use crate::netd::nm::script::Script;
        // The last one: a configured number that the camera has now.
        for (i, (backend, device)) in [("auto", "auto"), ("uvc", "auto"), ("auto", "/dev/video0")].into_iter().enumerate() {
            let (app, _tx, _rx, dir) = rig(&format!("camera-{i}"), STREAM);
            let root = dir.join("root");
            let camera = ("video0", "HD Webcam", "uvcvideo", "usb");
            machine_with(&root, &[camera]);
            let mut cfg = app.cfg.clone();
            (cfg.video.device, cfg.video.backend) = (device.into(), backend.into());
            let (app, _old) = crate::tests::test_app_with(cfg);
            let (_tx, rx) = mpsc::channel(16);
            let runner = Script::new(&[("v4l2-ctl", Ok(CARD))]);
            let fake = crate::netd_tools::host::Fake { root: root.clone(), runner, pm: "", os: "" };
            let task = tokio::spawn(crate::netd_tools::host::with(fake, run(app.clone(), rx)));
            crate::tests::eventually("the hint", 10, || hint(&app).is_some_and(|h| h.contains("camera"))).await;
            tokio::time::sleep(Duration::from_millis(2500)).await;
            assert!(app.input.lock().unwrap().pipeline.is_empty(), "{backend}: nothing is started");
            assert_eq!(app.input.lock().unwrap().backend, if backend == "auto" { "none" } else { "uvc" }, "a camera is no backend");
            machine_with(&root, &[camera, ("video2", "USB Video", "uvcvideo", "usb")]);
            locked(&app).await;
            assert_eq!(app.input.lock().unwrap().device, "/dev/video2", "{backend}");
            task.abort();
        }
    }

    /// An admin selects "Software only" before the capture card is connected.
    #[tokio::test]
    async fn an_encoder_selected_without_a_card_is_used_with_it() {
        use crate::netd::nm::script::Script;
        let (app, _tx, _rx, dir) = rig("mode-no-card", STREAM);
        let root = dir.join("root");
        machine_with(&root, &[]);
        let mut cfg = app.cfg.clone();
        (cfg.video.device, cfg.video.backend, cfg.video.encoder) = ("auto".into(), "auto".into(), "auto".into());
        let (app, _old) = crate::tests::test_app_with(cfg);
        let (tx, rx) = mpsc::channel(16);
        let runner = Script::new(&[("v4l2-ctl", Ok(CARD))]);
        let fake = crate::netd_tools::host::Fake { root: root.clone(), runner, pm: "", os: "" };
        let task = tokio::spawn(crate::netd_tools::host::with(fake, run(app.clone(), rx)));
        let encoder = || app.encoders.selected().map(|c| c.encoder);
        crate::tests::eventually("the automatic choice", 10, || hint(&app).is_some() && encoder() == Some(Encoder::V4l2)).await;
        app.db.set_setting("video.encoder_mode", "software").unwrap();
        tx.send(SupervisorCmd::Encoder).await.unwrap();
        crate::tests::eventually("the encoder of the admin", 10, || encoder() == Some(Encoder::X264)).await;
        machine_with(&root, &[("video0", "USB Video", "uvcvideo", "usb")]);
        locked(&app).await;
        let line = app.input.lock().unwrap().pipeline.clone();
        assert!(line.contains(" x264enc ") && !line.contains("v4l2h264enc"), "{line}");
        task.abort();
    }

    /// D211: a USB hub starts again while the picture runs, and a webcam gets the number of
    /// the card. The picture ends, also when the pipeline does not notice.
    #[tokio::test]
    async fn the_picture_ends_when_another_device_has_the_number_of_the_card() {
        use crate::netd::nm::script::Script;
        let (app, _tx, _rx, dir) = rig("swap", "while cat \"$D/au.bin\"; do sleep 0.2; done");
        let root = dir.join("root");
        machine_with(&root, &[("video0", "USB Video", "uvcvideo", "usb")]);
        let mut cfg = app.cfg.clone();
        cfg.video.device = "auto".into();
        let (app, _old) = crate::tests::test_app_with(cfg);
        let (_tx, rx) = mpsc::channel(16);
        let fake = crate::netd_tools::host::Fake { root: root.clone(), runner: Script::new(&[("v4l2-ctl", Ok(CARD))]), pm: "", os: "" };
        let task = tokio::spawn(crate::netd_tools::host::with(fake, run(app.clone(), rx)));
        locked(&app).await;
        machine_with(&root, &[("video0", "HD Webcam", "uvcvideo", "usb")]);
        crate::tests::eventually("the picture ends", 5, || app.hub.status().input == InputState::Lost).await;
        crate::tests::eventually("no device", 5, || app.input.lock().unwrap().device.is_empty()).await;
        task.abort();
    }

    /// A forced HDMI receiver whose driver is late: it is found when it is there.
    #[tokio::test]
    async fn a_forced_receiver_is_found_when_its_driver_is_late() {
        use crate::netd::nm::script::Script;
        let (app, _tx, _rx, dir) = rig("late-csi", "exit 1");
        let root = dir.join("root");
        machine_with(&root, &[]);
        let fake = crate::netd_tools::host::Fake { root: root.clone(), runner: Script::new(&[]), pm: "", os: "" };
        let mut cfg = app.cfg.clone();
        (cfg.video.device, cfg.video.backend) = ("auto".into(), "tc358743".into());
        let (app, _old) = crate::tests::test_app_with(cfg);
        let mut s = sup(&app, Backend::Tc358743, Encoder::X264);
        crate::netd_tools::host::with(fake, async {
            let why = s.source_mode().await.expect_err("no driver yet");
            let (tx, mut cmds) = mpsc::channel(1);
            tx.send(SupervisorCmd::Restart).await.unwrap();
            s.on_no_signal(&why, &mut cmds).await;
            assert!(hint(&app).is_some_and(|h| crate::diagnose::is_no_device(&h)), "not a word about the HDMI cable: {:?}", hint(&app));
            machine_with(&root, &[("video0", "unicam-image", "unicam", "platform")]);
            let _ = s.source_mode().await;
            assert_eq!((s.device.as_str(), app.input.lock().unwrap().device.as_str()), ("/dev/video0", "/dev/video0"));
        })
        .await;
    }

    /// The message about a missing card goes away when the card is there, also without a picture.
    #[tokio::test]
    async fn the_missing_card_message_ends_with_the_card() {
        let (app, tx, mut rx, dir) = rig("card-hint", "exit 1");
        let mut s = sup(&app, Backend::Uvc, Encoder::X264);
        let why = s.source_mode().await.expect_err("no device");
        tx.send(SupervisorCmd::Restart).await.unwrap();
        s.on_no_signal(&why, &mut rx).await;
        assert_eq!(hint(&app).as_deref(), Some(crate::diagnose::NO_CARD));
        std::fs::write(dir.join("video0"), "").unwrap();
        app.db.set_setting("video.card_mode", "1280x720@60").unwrap();
        let m = s.source_mode().await.unwrap();
        assert_eq!(hint(&app), None);
        assert_eq!((m.width, m.height, m.fps), (1280, 720, 60), "the list cannot be read: the chosen mode, not the configured one");
    }

    /// D212: the mode that the admin chose, and the nearest one when the card has no such mode.
    #[tokio::test]
    async fn the_chosen_mode_of_a_capture_card() {
        use crate::netd::nm::script::Script;
        let (app, _tx, _rx, dir) = rig("choice", "exit 1");
        let root = dir.join("root");
        machine_with(&root, &[("video0", "USB3.0 HD Video Capture", "uvcvideo", "usb")]);
        let list = "[0]: 'MJPG' (Motion-JPEG, compressed)\n\tSize: Discrete 1920x1080\n\t\tInterval: Discrete 0.017s (60.000 fps)\n\t\tInterval: Discrete 0.033s (30.000 fps)\n\tSize: Discrete 1280x720\n\t\tInterval: Discrete 0.017s (60.000 fps)\n";
        let fake = crate::netd_tools::host::Fake { root, runner: Script::new(&[("v4l2-ctl", Ok(list))]), pm: "", os: "" };
        let mut cfg = app.cfg.clone();
        cfg.video.device = "/dev/video0".into();
        let (app, _old) = crate::tests::test_app_with(cfg);
        let mut s = sup(&app, Backend::Uvc, Encoder::X264);
        crate::netd_tools::host::with(fake, async {
            for (set, want) in [
                (None, (1920, 1080, 30)),
                (Some("1920x1080@60"), (1920, 1080, 60)),
                (Some("1280x720@60"), (1280, 720, 60)),
                (Some("1280x720@25"), (1280, 720, 60)),
                (Some("nonsense"), (1920, 1080, 30)),
                (Some("auto"), (1920, 1080, 30)),
            ] {
                if let Some(v) = set {
                    app.db.set_setting("video.card_mode", v).unwrap();
                }
                let m = s.source_mode().await.unwrap();
                assert_eq!((m.width, m.height, m.fps), want, "{set:?}");
            }
        })
        .await;
        assert_eq!(app.input.lock().unwrap().card_choices, [(1920, 1080, 60), (1920, 1080, 30), (1280, 720, 60)], "for the page");
    }

    const MJPG: &str = "[0]: 'MJPG' (Motion-JPEG, compressed)\n";
    fn sizes(modes: &[(u32, u32, &[u32])]) -> String {
        let mut t = MJPG.to_string();
        for (w, h, rates) in modes {
            t += &format!("\tSize: Discrete {w}x{h}\n");
            for r in *rates {
                t += &format!("\t\tInterval: Discrete 0.017s ({r}.000 fps)\n");
            }
        }
        t
    }

    /// Automatic takes the best mode of the card for the encoder, the settings and the
    /// uplink. With the base limit it is the mode of 1.5.1.
    #[test]
    fn automatic_takes_the_best_mode_that_the_encoder_can_use() {
        let all = sizes(&[
            (3840, 2160, &[30, 60]),
            (2560, 1440, &[60, 30]),
            (1920, 1200, &[60]),
            (1920, 1080, &[120, 60, 50, 30, 25]),
            (1600, 1200, &[60]),
            (1280, 720, &[60, 30]),
        ]);
        let no = Rates::BASIC;
        let fhd = Rates { p1080: 60, ..no };
        let qhd = Rates { p1200: 60, p1440: 60, ..fhd };
        let uhd = Rates { p2160: 30, ..qhd };
        let plenty = Some(100_000);
        let config = (1920, 1080, 30);
        let pick = |list: &str, want, rates: &Rates, room| {
            let none = crate::board::Video::default();
            auto_card(list, want, rates, |src| quality::board_ladder_for(&none, src, 60, false, rates)[0], room)
        };
        for (list, rates, room, want, why) in [
            (&all, no, plenty, config, "the base limit: as in 1.5.1"),
            (&all, fhd, plenty, (1920, 1080, 60), "not 120: only 60 of them are sent"),
            (&all, qhd, plenty, (2560, 1440, 60), "not 1200 lines: a card would change the shape of the picture"),
            (&all, uhd, plenty, (3840, 2160, 30), "the most pixels a second"),
            (&all, uhd, None, (3840, 2160, 30), "a pinned level 0 does not look at the uplink"),
            (&all, uhd, Some(13_600), (1920, 1080, 60), "18 and 20 Mbit/s do not fit, 12 do"),
            (&all, uhd, Some(11_999), (2560, 1440, 30), "10.7 Mbit/s fit"),
            (&all, uhd, Some(5000), config, "nothing fits: no change"),
            (&sizes(&[(1920, 1080, &[30]), (1280, 720, &[60])]), uhd, plenty, config, "720p60 has fewer pixels"),
            (&sizes(&[(1920, 1080, &[30]), (3840, 2160, &[15])]), uhd, plenty, config, "never slower than now"),
            (&sizes(&[(1920, 1080, &[50, 30])]), fhd, plenty, (1920, 1080, 50), "50"),
            (&sizes(&[(1280, 720, &[30, 60])]), fhd, plenty, (1280, 720, 60), "a small card: its higher rate"),
            (&String::new(), uhd, plenty, config, "the list cannot be read"),
        ] {
            assert_eq!(pick(list, config, &rates, room), want, "{why}");
        }
        assert_eq!(pick(&all, (1280, 720, 30), &uhd, plenty), (1280, 720, 30), "the config file has another mode: it stays");
    }

    /// The fixed rule of 1.6.0: a Raspberry Pi and each board without a source for more keep
    /// the mode of 1.5.1.
    #[test]
    fn automatic_does_not_change_on_a_pi_or_an_unknown_board() {
        use crate::pipeline::limit::{Machine, encoder_limit};
        let all = sizes(&[(3840, 2160, &[30]), (1920, 1080, &[60, 30]), (1280, 720, &[60])]);
        let mut better = 0;
        for b in crate::board::all() {
            for e in pipeline::LINUX_ORDER {
                let m = Machine { pc: false, board_fps_1080: b.video.max_fps_1080, speed: None };
                let rates = MaxMode::Auto.rates(&encoder_limit(Backend::Uvc, e, &m));
                let top =
                    |src| quality::board_ladder_for(&b.video, src, fps_cap_1080(Backend::Uvc, e, EdidProfile::P1080p30), false, &rates)[0];
                let got = auto_card(&all, (1920, 1080, 30), &rates, top, Some(100_000));
                if b.id.starts_with("raspberrypi/") || b.video.max_fps_1080 < 60 {
                    assert_eq!(got, (1920, 1080, 30), "{} {e:?}", b.id);
                }
                better += u32::from(got == (1920, 1080, 60));
            }
        }
        assert!(better > 20, "RK3588 and Orin NX use 1080p60: {better}");
    }

    /// The settings and the measured speed decide, and an encoder that was too slow for the
    /// better mode gets the old one until something changes. It does not go up and down.
    #[tokio::test]
    async fn the_automatic_mode_follows_the_settings_and_the_speed() {
        use crate::netd::nm::script::Script;
        let (app, _tx, _rx, dir) = rig("auto-card", "exit 1");
        let root = dir.join("root");
        machine_with(&root, &[("video0", "USB3.0 HD Video Capture", "uvcvideo", "usb")]);
        let list = sizes(&[(3840, 2160, &[30]), (1920, 1080, &[60, 30])]);
        let fake = crate::netd_tools::host::Fake { root, runner: Script::new(&[("v4l2-ctl", Ok(list.as_str()))]), pm: "", os: "" };
        let mut cfg = app.cfg.clone();
        cfg.video.device = "/dev/video0".into();
        let (app, _old) = crate::tests::test_app_with(cfg);
        let mut s = sup(&app, Backend::Uvc, Encoder::Nvenc);
        crate::netd_tools::host::with(fake, async {
            let set = |k: &str, v: &str| app.db.set_setting(k, v).unwrap();
            let mode = async |s: &mut Sup| {
                s.apply_quality_settings();
                let m = s.source_mode().await.unwrap();
                let top = s.ladder(m)[0];
                ((m.width, m.height, m.fps), (top.height, top.fps))
            };
            let (basic, better) = (((1920, 1080, 30), (1080, 30)), ((1920, 1080, 60), (1080, 60)));
            assert_eq!(mode(&mut s).await, basic, "the speed is not known yet");
            app.encoders.pretend_speed(500);
            assert_eq!(mode(&mut s).await, better, "4K needs more than the default uplink");
            set("quality.budget_kbps", "30000");
            assert_eq!(mode(&mut s).await, ((3840, 2160, 30), (2160, 30)));
            set("video.max_mode", "1080p60");
            assert_eq!(mode(&mut s).await, better);
            set("video.max_mode", "1080p30");
            assert_eq!(mode(&mut s).await, basic);
            set("video.max_mode", "auto");
            set("quality.budget_kbps", "16000");
            let (src, _) = mode(&mut s).await;
            assert_eq!(src, better.0);

            // It was too slow: the old mode, also after the next starts.
            s.slow = Some(s.setup(SourceMode { width: src.0, height: src.1, fps: src.2 }));
            for _ in 0..3 {
                assert_eq!(mode(&mut s).await, basic);
                assert!(s.slow.is_some());
            }
            s.use_encoder(Encoder::Va.into());
            assert_eq!((mode(&mut s).await, s.slow.is_none()), (better, true), "another encoder is a new try");

            // A mode that the admin selected stays, also a small one.
            set("video.card_mode", "1920x1080@30");
            assert_eq!(mode(&mut s).await, basic);
        })
        .await;
    }

    /// The measurement ends, or somebody saves the settings: the card changes its mode at once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_card_changes_its_mode_when_the_speed_is_known() {
        use crate::netd::nm::script::Script;
        let (app, _tx, _rx, dir) = rig("card-live", "while true; do cat \"$D/au.bin\"; sleep 0.01; done");
        let root = dir.join("root");
        machine_with(&root, &[("video0", "USB3.0 HD Video Capture", "uvcvideo", "usb")]);
        let list = sizes(&[(1920, 1080, &[60, 30])]);
        let fake = crate::netd_tools::host::Fake { root, runner: Script::new(&[("v4l2-ctl", Ok(list.as_str()))]), pm: "", os: "" };
        let mut cfg = app.cfg.clone();
        (cfg.video.device, cfg.video.backend, cfg.video.encoder) = ("/dev/video0".into(), "uvc".into(), "nvenc".into());
        let (app, _old) = crate::tests::test_app_with(cfg);
        let (tx, rx) = mpsc::channel(16);
        let task = tokio::spawn(crate::netd_tools::host::with(fake, run(app.clone(), rx)));
        let runs = |fps: u32| {
            let i = app.input.lock().unwrap();
            i.source == Some((1920, 1080, fps)) && i.pipeline.contains(&format!("image/jpeg,width=1920,height=1080,framerate={fps}/1"))
        };
        crate::tests::eventually("1080p30", 20, || runs(30) && app.hub.status().input == InputState::Locked).await;
        app.encoders.pretend_speed(500);
        tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
        crate::tests::eventually("1080p60", 20, || runs(60) && app.hub.status().input == InputState::Locked).await;
        let starts = app.input.lock().unwrap().restarts;
        // The settings again, with no change: the picture goes on.
        for auto in ["0", "1"] {
            app.db.set_setting("quality.auto", auto).unwrap();
            tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
            crate::tests::eventually("the settings are read", 5, || app.hub.status().auto_quality == (auto == "1")).await;
        }
        assert!(runs(60));
        assert_eq!(app.input.lock().unwrap().restarts, starts);
        app.db.set_setting("video.max_mode", "1080p30").unwrap();
        tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
        crate::tests::eventually("1080p30 again", 20, || runs(30)).await;
        task.abort();
    }

    /// A capture card whose list has 1080p60 and 1080p30, on a fast PC. `script`: what the
    /// video program does with 1080p60. Each start of it is a line in `sixty`.
    fn two_modes(name: &str, script: &str) -> (Arc<App>, crate::netd_tools::host::Fake, PathBuf) {
        use crate::netd::nm::script::Script;
        let good = "while true; do cat \"$D/au.bin\"; sleep 0.01; done";
        let text = format!("case \"$*\" in *framerate=60/1*) echo x >> \"$D/sixty\"\n{script} ;; esac\n{good}");
        let (app, _tx, _rx, dir) = rig(name, &text);
        let root = dir.join("root");
        machine_with(&root, &[("video0", "USB3.0 HD Video Capture", "uvcvideo", "usb")]);
        let list = sizes(&[(1920, 1080, &[60, 30])]);
        let fake = crate::netd_tools::host::Fake { root, runner: Script::new(&[("v4l2-ctl", Ok(list.as_str()))]), pm: "", os: "" };
        let mut cfg = app.cfg.clone();
        (cfg.video.device, cfg.video.backend, cfg.video.encoder) = ("/dev/video0".into(), "uvc".into(), "nvenc".into());
        (crate::tests::test_app_with(cfg).0, fake, dir)
    }

    const NO_BANDWIDTH: &str = "video pipeline exited (exit status: 1): ERROR: from element /GstPipeline:pipeline0/GstV4l2Src:v4l2src0: Failed to allocate required memory.";

    /// The port has no bandwidth for the better mode, the card sends no picture in it, or it
    /// stops after a moment: after two tries the mode of 1.5.1, and it stays.
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn a_better_card_mode_that_fails_gives_way_to_the_plain_one() {
        let refused = format!("echo '{}' >&2; exit 1", NO_BANDWIDTH.split_once(": ").unwrap().1);
        let stalls = "for i in 1 2 3 4 5 6 7 8 9 10; do cat \"$D/au.bin\"; sleep 0.1; done; exec sleep 60";
        let one = async |name: &str, script: &str| {
            let (app, fake, dir) = two_modes(name, script);
            let (tx, rx) = mpsc::channel(16);
            let task = tokio::spawn(crate::netd_tools::host::with(fake, run(app.clone(), rx)));
            let plain = || app.input.lock().unwrap().source == Some((1920, 1080, 30)) && app.hub.status().input == InputState::Locked;
            let sixty = || std::fs::read_to_string(dir.join("sixty")).unwrap_or_default().lines().count();
            crate::tests::eventually("1080p30", 20, plain).await;
            app.encoders.pretend_speed(500);
            tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
            crate::tests::eventually(&format!("{name}: 1080p30 again"), 60, || sixty() > 0 && plain()).await;
            assert_eq!(sixty(), 2, "{name}");
            let why = app.input.lock().unwrap().slow.clone().expect("the dashboard says why");
            assert!(why.contains("1920x1080 at 60") && why.contains("USB port"), "{why}");
            // Not again by itself.
            let starts = app.input.lock().unwrap().restarts;
            tx.send(SupervisorCmd::Restart).await.unwrap();
            crate::tests::eventually("the restart", 20, || app.input.lock().unwrap().restarts > starts && plain()).await;
            assert_eq!(sixty(), 2, "{name}");
            // Another setting is a new try.
            app.db.set_setting("video.max_mode", "1080p60").unwrap();
            tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
            crate::tests::eventually("a new try", 20, || sixty() == 3 && app.input.lock().unwrap().slow.is_none()).await;
            task.abort();
        };
        tokio::join!(one("mode-refused", &refused), one("mode-silent", "exec sleep 60"), one("mode-stalls", stalls));
    }

    /// What counts as a failure of the better mode, and what takes the result back.
    #[tokio::test]
    async fn only_the_mode_itself_costs_the_better_mode() {
        let (app, fake, dir) = two_modes("mode-rules", "exit 1");
        app.encoders.pretend_speed(500);
        let mut s = sup(&app, Backend::Uvc, Encoder::Nvenc);
        let (tx, mut rx) = mpsc::channel(4);
        crate::netd_tools::host::with(fake, async {
            // The rate of the card at the next start.
            let fps = async |s: &mut Sup| {
                let m = s.source_mode().await.unwrap();
                s.ladder(m);
                m.fps
            };
            let mut fail = async |s: &mut Sup, why: &str| {
                tx.send(SupervisorCmd::Restart).await.unwrap();
                s.on_failure(why.into(), &mut rx).await;
            };
            // Pictures for that time. The first one ends the count for the encoder.
            let works = |s: &mut Sup, ran: Duration| {
                s.mark_recovered();
                s.settled(ran)
            };
            let slow = || app.input.lock().unwrap().slow.is_some();
            let stall = "video stalled: no frames for 3.1 s";
            let busy =
                "video pipeline exited: ERROR: from element /GstPipeline:pipeline0/GstV4l2Src:v4l2src0: Device '/dev/video0' is busy";
            assert_eq!(fps(&mut s).await, 60);

            // Another program has the card, or it is unplugged.
            let node = dir.join("root/dev/video0");
            for _ in 0..4 {
                fail(&mut s, busy).await;
                std::fs::remove_file(&node).unwrap();
                fail(&mut s, "video pipeline exited: Could not read from resource.").await;
                std::fs::write(&node, "").unwrap();
                assert_eq!(fps(&mut s).await, 60);
            }
            // Two failures with a long good time between them.
            fail(&mut s, stall).await;
            assert!(!works(&mut s, MODE_GOOD));
            fail(&mut s, stall).await;
            assert_eq!((fps(&mut s).await, slow()), (60, false));
            // Two in a row, and a moment with a picture is no good time.
            assert!(!works(&mut s, Duration::from_secs(5)));
            fail(&mut s, NO_BANDWIDTH).await;
            assert_eq!((fps(&mut s).await, slow()), (30, true));

            // The plain mode fails too, so the source or the card was the reason.
            fail(&mut s, stall).await;
            assert_eq!(fps(&mut s).await, 30, "one failure can come from the try before");
            fail(&mut s, stall).await;
            assert_eq!((fps(&mut s).await, slow()), (60, false));
            fail(&mut s, stall).await;
            fail(&mut s, stall).await;
            assert_eq!(fps(&mut s).await, 30);
            // Now the plain mode works. That can be because the source is back: one more try.
            assert!(!works(&mut s, Duration::from_secs(59)));
            assert!(works(&mut s, MODE_GOOD), "the video starts again");
            assert_eq!((fps(&mut s).await, slow()), (60, false));
            fail(&mut s, stall).await;
            fail(&mut s, stall).await;
            assert_eq!(fps(&mut s).await, 30);
            assert!(!works(&mut s, MODE_GOOD), "sure now");
            // Later failures of the plain mode change nothing.
            for _ in 0..4 {
                works(&mut s, Duration::from_secs(1));
                fail(&mut s, stall).await;
                assert_eq!((fps(&mut s).await, slow()), (30, true));
            }

            // The card goes to another port. A short break is a card that starts again by itself.
            std::fs::remove_file(&node).unwrap();
            assert!(s.source_mode().await.is_err());
            std::fs::write(&node, "").unwrap();
            assert_eq!(fps(&mut s).await, 30);
            std::fs::remove_file(&node).unwrap();
            assert!(s.source_mode().await.is_err());
            s.mode.gone = Some(ago(CARD_GONE.as_secs() + 1));
            assert!(s.source_mode().await.is_err());
            std::fs::write(&node, "").unwrap();
            assert_eq!((fps(&mut s).await, slow()), (60, false));

            // Too slow is another reason: failures of the plain mode say nothing about it.
            s.slow = Some(s.setup(SourceMode { width: 1920, height: 1080, fps: 60 }));
            for _ in 0..4 {
                works(&mut s, Duration::from_secs(1));
                fail(&mut s, stall).await;
                assert_eq!(fps(&mut s).await, 30);
            }
            // A mode that a person selected stays, whatever happens.
            app.db.set_setting("video.card_mode", "1920x1080@60").unwrap();
            for _ in 0..4 {
                works(&mut s, Duration::from_secs(1));
                assert_eq!(fps(&mut s).await, 60);
                fail(&mut s, stall).await;
            }
        })
        .await;
    }

    /// D211: a start without a capture device waits for one. It never shows the test pattern.
    #[tokio::test]
    async fn a_start_without_a_capture_card_waits_for_it() {
        use crate::netd::nm::script::Script;
        let (app, _tx, _rx, dir) = rig("late", STREAM);
        let root = dir.join("root");
        machine_with(&root, &[]);
        let mut cfg = app.cfg.clone();
        cfg.video.device = "/dev/video0".into();
        let (app, _old) = crate::tests::test_app_with(cfg);
        let (tx, rx) = mpsc::channel(16);
        let runner = Script::new(&[("v4l2-ctl", Ok(CARD))]);
        let fake = crate::netd_tools::host::Fake { root: root.clone(), runner, pm: "", os: "" };
        let task = tokio::spawn(crate::netd_tools::host::with(fake, run(app.clone(), rx)));
        crate::tests::eventually("the hint", 10, || hint(&app).as_deref() == Some(crate::diagnose::NO_CARD)).await;
        assert_eq!(app.hub.status().input, InputState::Lost);
        assert!(app.input.lock().unwrap().pipeline.is_empty(), "nothing is started");
        machine_with(&root, &[("video1", "USB Video", "uvcvideo", "usb")]);
        locked(&app).await;
        let i = app.input.lock().unwrap().clone();
        assert_eq!((i.backend.as_str(), i.device.as_str(), i.hint, i.lost_since), ("uvc", "/dev/video1", None, None));
        assert!(i.pipeline.contains("device=/dev/video1") && i.pipeline.contains("framerate=[59930/1000,59950/1000]"), "{}", i.pipeline);
        drop(tx);
        task.abort();
    }

    /// The first error names the cause; GStreamer writes more lines after it.
    #[test]
    fn the_first_error_stays_in_the_text() {
        let first = "ERROR: from element /GstPipeline:pipeline0/GstV4l2Src:v4l2src0: Cannot identify device '/dev/video7'.";
        let lines = [
            "Setting pipeline to PAUSED",
            first,
            "Additional debug info:",
            "system error: No such file",
            "ERROR: pipeline doesn't want to preroll.",
            "Failed to set pipeline to PAUSED.",
        ];
        let t = error_text(&lines.map(String::from).into_iter().collect());
        assert!(t.starts_with(first) && t.ends_with("PAUSED."), "{t}");
        assert_eq!(
            error_text(&["a", "ERROR: from element x", "b"].map(String::from).into_iter().collect()),
            "a | ERROR: from element x | b",
            "once"
        );
    }

    /// Driver reloads go through the root helper; its answer decides
    /// whether the EDID must be written again.
    #[tokio::test]
    async fn driver_reloads_through_the_root_helper() {
        use crate::tests::{FakeNetd, test_app_netd};
        let ok = FakeNetd::start("input-reload", |_| crate::netctl::NetdResponse::ok(serde_json::Value::Null));
        let (app, _rx, _dir) = test_app_netd("input-reload", &ok);
        let mut s = sup(&app, Backend::Tc358743, Encoder::V4l2);
        s.edid_applied = true;
        s.reload_modules().await;
        assert_eq!(ok.sent("reload_capture_modules").len(), 1);
        assert!(!s.edid_applied, "fresh drivers need the EDID again");

        let refused = FakeNetd::start("input-reload-no", |_| crate::netctl::NetdResponse {
            ok: false,
            error: Some("busy".into()),
            ..Default::default()
        });
        let (app, _rx, _dir) = test_app_netd("input-reload-no", &refused);
        let mut s = sup(&app, Backend::Tc358743, Encoder::V4l2);
        s.edid_applied = true;
        s.reload_modules().await;
        assert_eq!(refused.sent("reload_capture_modules").len(), 1);
        assert!(s.edid_applied);

        let mut cfg = Config::default();
        cfg.network.netd_socket = "/nonexistent/tapkvm-netd.sock".into();
        let (app, _rx) = crate::tests::test_app_with(cfg);
        let mut s = sup(&app, Backend::Tc358743, Encoder::V4l2);
        s.edid_applied = true;
        s.reload_modules().await;
        assert!(s.edid_applied, "no root helper: nothing changes");
    }

    fn level(app: &App) -> (Level, usize) {
        let q = app.quality.lock().unwrap();
        (q.current(), q.level())
    }

    fn src(app: &App) -> SourceMode {
        SourceMode { width: app.cfg.video.width, height: app.cfg.video.height, fps: app.cfg.video.fps }
    }

    async fn locked(app: &App) {
        crate::tests::eventually("frames flow", 10, || app.hub.status().input == InputState::Locked).await;
    }

    const STREAM: &str = "cat \"$D/au.bin\"\necho 'gst: running' >&2\nexec sleep 30";

    /// A running pipeline ends on the admin's commands: rescan, restart,
    /// shutdown; a new quality setting is applied without a restart.
    #[tokio::test]
    async fn a_running_pipeline_follows_commands() {
        let (app, tx, mut rx, _dir) = rig("cmds", STREAM);
        let mut s = sup(&app, Backend::Uvc, Encoder::X264);
        let (l, i) = level(&app);
        let run = async {
            let out = s.run_pipeline(src(&app), l, i, None, &mut rx).await;
            (out, s, rx)
        };
        let send = async {
            locked(&app).await;
            assert!(app.hub.video_config().is_some(), "the SPS gives the codec");
            assert_eq!(app.input.lock().unwrap().generation, 1);
            tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
            tx.send(SupervisorCmd::Rescan).await.unwrap();
        };
        let ((out, mut s, mut rx), ()) = tokio::join!(run, send);
        assert!(matches!(out, Outcome::Rescan));
        assert!(app.input.lock().unwrap().pipeline.contains("gst-launch-1.0"));
        let run = s.run_pipeline(src(&app), l, i, None, &mut rx);
        let send = async {
            locked(&app).await;
            tx.send(SupervisorCmd::Restart).await.unwrap();
        };
        let (out, ()) = tokio::join!(run, send);
        assert!(matches!(out, Outcome::Reconfigure));
        drop(tx);
        assert!(matches!(s.run_pipeline(src(&app), l, i, None, &mut rx).await, Outcome::Shutdown));
        assert_eq!(app.input.lock().unwrap().generation, 3);
    }

    /// A pipeline that exits is a failure carrying its last stderr lines; one
    /// that can't start says which program.
    #[tokio::test]
    async fn pipeline_exits_and_start_failures() {
        let (app, _tx, mut rx, _dir) = rig("exit", "echo 'ERROR: no such element' >&2\nexit 3");
        // A USB grabber: it doesn't ask v4l2-ctl for the HDMI signal, which on
        // a machine without a receiver answers "no signal" and could win the
        // race against the exit this test is about.
        let mut s = sup(&app, Backend::Uvc, Encoder::Mpp);
        let (l, i) = level(&app);
        let Outcome::Failed(why) = s.run_pipeline(src(&app), l, i, None, &mut rx).await else { panic!("a failure") };
        assert!(why.starts_with("video pipeline exited"), "{why}");
        assert!(why.contains("no such element"), "{why}");

        let mut cfg = app.cfg.clone();
        cfg.video.gst_launch = "/nonexistent/gst-launch-1.0".into();
        let (app, _old) = crate::tests::test_app_with(cfg);
        let mut s = sup(&app, Backend::Test, Encoder::X264);
        let Outcome::Failed(why) = s.run_pipeline(src(&app), l, i, None, &mut rx).await else { panic!("a failure") };
        assert!(why.starts_with("cannot start /nonexistent/gst-launch-1.0"), "{why}");
    }

    /// D95: a picture that costs almost nothing to encode for 20 s is flat
    /// (black): the hint says to look at the source, and goes when the
    /// check is switched off (D100).
    #[tokio::test]
    async fn a_flat_picture_is_explained() {
        let (app, tx, mut rx, _dir) = rig("flat", "while true; do cat \"$D/au.bin\"; sleep 0.03; done");
        let mut s = sup(&app, Backend::Uvc, Encoder::X264);
        let (l, i) = level(&app);
        let run = s.run_pipeline(src(&app), l, i, None, &mut rx);
        let watch = async {
            locked(&app).await;
            crate::tests::eventually("the flat-picture hint", 30, || hint(&app).as_deref() == Some(crate::diagnose::FLAT_PICTURE)).await;
            app.db.set_setting("auto.black_picture", "0").unwrap();
            crate::tests::eventually("the hint goes", 5, || hint(&app).is_none()).await;
            tx.send(SupervisorCmd::Restart).await.unwrap();
        };
        let (out, ()) = tokio::join!(run, watch);
        assert!(matches!(out, Outcome::Reconfigure));
    }

    /// The Pi keeps the limit of 1.5.1. The others need more for a black 4K picture, and
    /// less for a login prompt.
    #[test]
    fn only_the_pi_looks_at_the_bitrate_for_a_black_picture() {
        for flat_key in [false, true] {
            assert!(looks_flat(Encoder::V4l2, 59, flat_key) && !looks_flat(Encoder::V4l2, 60, flat_key));
            for e in [Encoder::X264, Encoder::Nvenc, Encoder::Va] {
                assert_eq!((looks_flat(e, 13, flat_key), looks_flat(e, 250, flat_key)), (flat_key, flat_key));
            }
        }
    }

    /// A simulated signal loss during the stream ends it as "no signal".
    #[tokio::test]
    async fn signal_loss_while_streaming() {
        let (mut app, _tx, mut rx, _dir) = rig("simloss", STREAM);
        Arc::get_mut(&mut app).unwrap().sim = crate::app::Simulation {
            input_drop: Some((Duration::from_secs(600), Duration::from_secs(600))),
            started: Some(Instant::now()),
            ..Default::default()
        };
        let mut s = sup(&app, Backend::Test, Encoder::X264);
        let (l, i) = level(&app);
        let out = tokio::time::timeout(Duration::from_secs(10), s.run_pipeline(src(&app), l, i, None, &mut rx)).await.unwrap();
        assert!(matches!(out, Outcome::NoSignal));
    }

    /// After the display data is written the source changes its mode, some of them
    /// seconds later: the mode that stays is the one to start with.
    #[tokio::test]
    async fn the_mode_that_stays_is_used() {
        let t = |width, height| Ok(Some(v4l2::Timings { width, height, fps: 60 }));
        let read = |list: Vec<anyhow::Result<Option<v4l2::Timings>>>| {
            let (mut list, mut last) = (VecDeque::from(list), None);
            move || {
                if let Some(Ok(x)) = list.pop_front() {
                    last = x;
                }
                std::future::ready(anyhow::Ok(last))
            }
        };
        // A source that never settles does not hold the picture back for good.
        let begin = Instant::now();
        let mut n = 0;
        let flips = || {
            n += 1;
            std::future::ready(anyhow::Ok(Some(v4l2::Timings { width: 1280, height: 720 + n % 2, fps: 60 })))
        };
        let late = read(vec![t(1280, 720), t(1280, 720), Ok(None), t(1280, 1024)]);
        let (late, none, flips) = tokio::join!(steady_mode(late), steady_mode(read(vec![Ok(None)])), steady_mode(flips));
        assert_eq!(late.unwrap().map(|m| (m.width, m.height)), Some((1280, 1024)));
        assert!(none.unwrap().is_none(), "no signal is an answer too");
        assert!(flips.unwrap().is_some());
        assert!(begin.elapsed() <= STEADY_LIMIT + STEADY_EVERY * 4);
    }

    /// The source changed its mode while the video program started: it starts again at
    /// once, with no "input lost". When it keeps happening it is a failure.
    #[tokio::test]
    async fn a_mode_change_at_the_start_is_no_failure() {
        use crate::netd::nm::script::Script;
        let (app, _tx, mut rx, dir) = rig("renegotiate", "echo 'streaming stopped, reason not-negotiated (-4)' >&2\nexit 1");
        let mode = "Active width: 1920\nActive height: 1080\nPixelclock: 148500000 Hz (60.00 frames per second)\n";
        let s =
            Script::new(&[(format!("v4l2-ctl -d {} --query-dv-timings", app.cfg.video.device).as_str(), Ok(mode)), ("v4l2-ctl", Ok(""))]);
        let fake = crate::netd_tools::host::Fake { root: dir.join("root"), runner: s, pm: "", os: "" };
        crate::netd_tools::host::with(fake, async {
            let mut s = sup(&app, Backend::HdmiRx, Encoder::X264);
            let (l, i) = level(&app);
            let from = SourceMode { width: 1920, height: 1080, fps: 60 };
            for _ in 0..RENEGOTIATIONS {
                assert!(matches!(s.run_pipeline(from, l, i, None, &mut rx).await, Outcome::SourceChanged));
            }
            assert!(s.lost_since.is_none());
            assert!(matches!(s.run_pipeline(from, l, i, None, &mut rx).await, Outcome::Failed(w) if w.contains("not-negotiated")));
            s.mark_recovered();
            assert!(matches!(s.run_pipeline(from, l, i, None, &mut rx).await, Outcome::SourceChanged), "counted again after a picture");
        })
        .await;
    }

    /// The HDMI receiver reports BT.709 and the encoder writes no colour data: the viewers
    /// read BT.709 in both streams. With BT.601, the streams stay as the encoder made them.
    #[tokio::test]
    async fn the_viewers_read_the_colours_of_the_receiver() {
        use crate::netd::nm::script::Script;
        use crate::viewer_stream::StreamId;
        for (reported, bt709) in [("Rec. 709", true), ("SMPTE 170M", false)] {
            let (app, _tx, mut rx, dir) = rig(
                &format!("colours-{bt709}"),
                "while true; do cat \"$D/hd.bin\"; case \"$*\" in *fd=0*) cat \"$D/hd.bin\" >&0 ;; esac; sleep 0.03; done",
            );
            // Two pictures with an SPS of 1920x1080 without a VUI.
            let sps = [0x67, 0x64, 0x00, 0x28, 0xac, 0xb4, 0x03, 0xc0, 0x11, 0x3f, 0x2a];
            let au = [&[0, 0, 0, 1][..], &sps, &[0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80, 0, 0, 0, 1, 0x65, 0x88, 1, 2]].concat();
            std::fs::write(dir.join("hd.bin"), au.repeat(2)).unwrap();
            let format = format!("\tPixel Format      : 'NV12' (Y/UV 4:2:0)\n\tColorspace        : {reported}\n");
            let mode = "Active width: 1920\nActive height: 1080\nPixelclock: 148500000 Hz (60.00 frames per second)\n";
            let v = Script::new(&[
                (format!("v4l2-ctl -d {} --get-fmt-video", app.cfg.video.device).as_str(), Ok(&format)),
                ("v4l2-ctl", Ok(mode)),
            ]);
            let fake = crate::netd_tools::host::Fake { root: dir.join("root"), runner: v, pm: "", os: "" };
            let mut s = sup(&app, Backend::HdmiRx, Encoder::Mpp);
            let (l, i) = level(&app);
            let from = SourceMode { width: 1920, height: 1080, fps: 60 };
            let light = Some(second::LIGHT_MAX);
            // Somebody watches, and the encoder has room for both.
            let _viewer = app.hub.register("a".into(), None, "d".into(), "linux".into(), "1.1.1.1".into());
            app.encoders.pretend_speed(500);
            app.db.set_setting_quiet(SecondStream::KEY, "on").unwrap();
            let first = |s| app.hub.subscribe_to(s).0.first().map(|m| m.msg.clone());
            let both = crate::tests::eventually("a picture of both streams", 20, || {
                first(StreamId::Main).is_some() && first(StreamId::Light).is_some()
            });
            tokio::select! {
                out = crate::netd_tools::host::with(fake, s.run_pipeline(from, l, i, light, &mut rx)) => {
                    panic!("the program goes on: {}", if let Outcome::Failed(e) = out { e } else { String::new() })
                }
                () = both => {}
            }
            for stream in [StreamId::Main, StreamId::Light] {
                let read = tapkvm_proto::h264::info(&first(stream).unwrap()).expect("its SPS");
                assert_eq!((read.width, read.height, read.colours.bt709), (1920, 1080, bt709), "{reported} {stream:?}");
            }
        }
    }

    /// Mode changes hours apart are not one fault: some seconds of video end the count,
    /// also when the input was never lost between them.
    #[tokio::test]
    async fn good_video_ends_the_count_of_mode_changes() {
        let script =
            "i=0\nwhile [ $i -lt 70 ]; do cat \"$D/au.bin\"; sleep 0.1; i=$((i+1)); done\necho 'reason not-negotiated (-4)' >&2\nexit 1";
        let (app, _tx, mut rx, dir) = rig("renegotiate-later", script);
        // The mode of the source stays the same: the machine of the test may have the real tool.
        let mode = "Active width: 1920\nActive height: 1080\nPixelclock: 148500000 Hz (60.00 frames per second)\n";
        let v = crate::netd::nm::script::Script::new(&[
            (format!("v4l2-ctl -d {} --query-dv-timings", app.cfg.video.device).as_str(), Ok(mode)),
            ("v4l2-ctl", Ok("")),
        ]);
        let fake = crate::netd_tools::host::Fake { root: dir.join("root"), runner: v, pm: "", os: "" };
        let mut s = sup(&app, Backend::HdmiRx, Encoder::X264);
        let (l, i) = level(&app);
        s.set_input(InputState::Locked);
        s.renegotiated = RENEGOTIATIONS;
        let from = SourceMode { width: 1920, height: 1080, fps: 60 };
        let r = crate::netd_tools::host::with(fake, s.run_pipeline(from, l, i, None, &mut rx)).await;
        let why = if let Outcome::Failed(w) = &r { w.as_str() } else { "another outcome" };
        assert!(matches!(r, Outcome::SourceChanged), "{why}");
        assert_eq!(s.renegotiated, 1);
    }
}
