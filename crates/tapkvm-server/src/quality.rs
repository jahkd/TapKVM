//! Automatic quality controller (DECISIONS.md D17).
//!
//! There is one main encode, shared by its viewers, so the only cost of an extra
//! viewer is Wi-Fi uplink. The controller picks a level from a small ladder:
//!
//! | level | mode                                        | bitrate |
//! |-------|---------------------------------------------|---------|
//! | 0     | native (≤1080p30 or ≤720p60)                | 6 Mbps  |
//! | 1     | native                                      | 4 Mbps  |
//! | 2     | 720p (60 if source is 720p60, else ≤30)     | 3 Mbps  |
//! | 3     | 720p30                                      | 2 Mbps  |
//!
//! With an encoder that can do more ([`Rates`], 1.6.0), level 0 is the picture of the
//! source within that limit, at up to 20 Mbps, and level 1 is the old level 0. Then
//! level 0 is used only while each viewer said that it can play it. After one minute
//! without such a viewer and without a recording, level 1 saves work and power. If viewers
//! end this level 0 again and again, it comes back later each time.
//!
//! Rules (all automatic unless an admin pins a level):
//! * **Client joins:** if `bitrate × viewers` no longer fits the uplink budget,
//!   jump straight to the best level that fits (no waiting, so we never lag first).
//! * **Sustained trouble** (any viewer lagging, or measured send rate above the
//!   budget) for `down_after` (3 s): step down one level and *learn* a lower
//!   budget from the throughput we actually achieved.
//! * **Client leaves:** re-evaluate at once; step **up** to the next better level
//!   that fits for the remaining viewers.
//! * **Stable** for `up_after` (30 s): the same step up.
//! * A learned budget slowly relaxes back to the configured one so we probe
//!   upward again after Wi-Fi conditions improve.
//!
//! With a second, lighter stream ([`crate::viewer_stream`]) these rules are only for the
//! viewers of the main stream. The uplink budget counts both streams. More viewers can use
//! the light stream next to level 0 than next to level 1, so level 0 can fit where level 1
//! does not.
//!
//! With such a stream, or above 1080p30, the server also knows the bitrate that was too much for
//! each viewer ([`Sample::slow`]). Then one rule replaces the one for a viewer that lags: the level
//! is the best one where each viewer has a stream that it can follow, and all streams fit.
//!
//! This module is pure logic (no I/O, time is passed in) so it is unit-tested.

use crate::pipeline::limit::{MAX_SIZE, Rates};
use std::time::{Duration, Instant};

/// Resolution/frame rate delivered by the HDMI source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceMode {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// How many levels there are.
pub const LEVELS: usize = 4;

/// One rung of the ladder: what the encoder is asked to produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
}

impl Level {
    /// At most 1080p30 or 720p60: every viewer plays this, also one that says nothing.
    pub fn is_basic(&self) -> bool {
        self.width <= 1920 && self.height <= 1080 && self.fps <= if self.height > 720 { 30 } else { 60 }
    }

    /// Pixels a second.
    fn rate(&self) -> u64 {
        crate::diagnose::pixel_rate(self.width, self.height, self.fps)
    }
}

/// What a viewer says about its decoder (`decoder_info`), within [`Decoder::new`]'s limits.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Decoder {
    pub name: String,
    pub hardware: bool,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

impl Decoder {
    /// The message comes from the network: a short plain name, and sizes that exist.
    pub fn new(name: &str, hardware: bool, width: u32, height: u32, fps: u32) -> Self {
        let name = name.chars().filter(|c| !c.is_control()).take(32).collect::<String>().trim().to_string();
        Self { name, hardware, width: width.min(8192), height: height.min(8192), fps: fps.min(240) }
    }

    /// The picture must fit, and its pixels a second. So 4K at 30 is also enough for
    /// 1440p at 60, but 1080p at 240 is not enough for 4K.
    pub fn plays(&self, l: &Level) -> bool {
        l.is_basic()
            || (l.width <= self.width
                && l.height <= self.height
                && l.rate() <= crate::diagnose::pixel_rate(self.width, self.height, self.fps))
    }
}

/// Hard caps from the project brief: 1080p at most 30 fps, 720p at most 60 fps.
/// [`with_top`] goes above them for an encoder that can do more.
pub fn fps_cap_for_height(height: u32, cap_1080: u32) -> u32 {
    if height > 720 { cap_1080.min(30) } else { 60 }
}

/// Largest size that fits in `max_w`×`max_h` with the source's aspect ratio,
/// never upscaled, rounded to even numbers (H.264 needs even dimensions).
pub fn fit(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    if w <= max_w && h <= max_h {
        return (even(w as f64), even(h as f64));
    }
    let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
    (even(w as f64 * scale), even(h as f64 * scale))
}

/// Build the ladder for a source. `cap_1080` is 30, or 25 after the D3 fallback.
pub fn ladder(src: SourceMode, cap_1080: u32) -> Vec<Level> {
    // Native: at most 1920×1080, aspect preserved, never upscaled.
    let (nw, nh) = fit(src.width.max(2), src.height.max(2), 1920, 1080);
    let native_fps = src.fps.min(fps_cap_for_height(nh, cap_1080)).max(1);
    // Reduced: at most 1280×720, aspect preserved.
    let (sw, sh) = fit(nw, nh, 1280, 720);
    let scaled_fps = native_fps.min(fps_cap_for_height(sh, cap_1080));
    vec![
        Level { width: nw, height: nh, fps: native_fps, bitrate_kbps: 6000 },
        Level { width: nw, height: nh, fps: native_fps, bitrate_kbps: 4000 },
        Level { width: sw, height: sh, fps: scaled_fps, bitrate_kbps: 3000 },
        Level { width: sw, height: sh, fps: scaled_fps.min(30), bitrate_kbps: 2000 },
    ]
}

/// The board's recommended limits applied to a ladder (D133): bitrates scaled
/// so the top one is at most `max_kbps` (never below 500 kbit/s, rounded to
/// 100), frame rates at most `max_fps`. 0 means no limit.
pub fn capped(mut l: Vec<Level>, max_kbps: u32, max_fps: u32) -> Vec<Level> {
    let top = l.iter().map(|x| x.bitrate_kbps).max().unwrap_or(0);
    if max_kbps > 0 && top > max_kbps {
        for x in &mut l {
            let b = x.bitrate_kbps as u64 * max_kbps as u64 / top as u64;
            // The nearest 100 kbit/s, but never over the limit (the top level
            // rounded up past a limit that is not a round hundred).
            x.bitrate_kbps = (((b + 50) / 100 * 100) as u32).min(max_kbps).max(500);
        }
    }
    if max_fps > 0 {
        for x in &mut l {
            x.fps = x.fps.min(max_fps).max(1);
        }
    }
    l
}

/// The bitrate for a level above the old limit, by its pixels a second: 1080p60 12,
/// 1200p60 14, 1440p60 18 and 4K30 20 Mbit/s, and a line between these points.
fn top_bitrate(l: &Level) -> u32 {
    const POINTS: [(u64, u64); 5] =
        [(62_208_000, 6000), (124_416_000, 12_000), (138_240_000, 14_000), (221_184_000, 18_000), (248_832_000, 20_000)];
    let r = l.rate();
    let kbps = POINTS.windows(2).find(|w| r <= w[1].0).map_or(20_000, |w| {
        let ((r0, k0), (r1, k1)) = (w[0], w[1]);
        k0 + (k1 - k0) * r.saturating_sub(r0) / (r1 - r0)
    });
    (kbps as u32 + 50) / 100 * 100
}

/// `base`, the ladder within the old limit, with a better level 0 where the encoder can
/// do more than that. The old level 0 is then level 1, and levels 2 and 3 stay as they
/// are, so a saved level keeps its meaning. `v`: the board's limits, `None` if lifted.
pub fn with_top(base: Vec<Level>, src: SourceMode, r: &Rates, v: Option<&crate::board::Video>) -> Vec<Level> {
    if *r == Rates::BASIC {
        return base;
    }
    let mut top = [MAX_SIZE, (2560, 1440), (1920, 1200), (1920, 1080)]
        .into_iter()
        .find_map(|(w, h)| {
            let (width, height) = fit(src.width.max(2), src.height.max(2), w, h);
            let fps = r.fps(width, height);
            (fps > 0).then(|| Level { width, height, fps: src.fps.min(fps).max(1), bitrate_kbps: 0 })
        })
        .unwrap_or(base[0]);
    if let Some(v) = v {
        for cap in [v.max_fps, if top.height > 720 { v.max_fps_1080 } else { 0 }] {
            top.fps = if cap > 0 { top.fps.min(cap) } else { top.fps };
        }
    }
    top.bitrate_kbps = top_bitrate(&top);
    if let Some(max) = v.map(|v| v.max_bitrate_kbps).filter(|m| *m > 0) {
        top.bitrate_kbps = top.bitrate_kbps.min(max);
    }
    if top.is_basic() {
        return base;
    }
    vec![top, base[0], base[2], base[3]]
}

/// The ladder for this board: [`ladder`] within the board profile's limits,
/// unless the admin accepted going beyond them (`lifted`, D142 accepted risk
/// `video.board_limit`; the encoder's own 1080p limit still applies).
///
/// `rates`: what the encoder can do. It counts also when the board's limits are lifted.
pub fn board_ladder(src: SourceMode, cap_1080: u32, lifted: bool, rates: &Rates) -> Vec<Level> {
    board_ladder_for(&crate::board::current().video, src, cap_1080, lifted, rates)
}

pub fn board_ladder_for(v: &crate::board::Video, src: SourceMode, cap_1080: u32, lifted: bool, rates: &Rates) -> Vec<Level> {
    if lifted {
        return with_top(ladder(src, cap_1080), src, rates, None);
    }
    let base = capped(ladder(src, board_cap_1080(cap_1080, v.max_fps_1080)), v.max_bitrate_kbps, v.max_fps);
    with_top(base, src, rates, Some(v))
}

/// Does this board's profile limit the video at all?
pub fn board_limits(v: &crate::board::Video) -> bool {
    v.max_bitrate_kbps > 0 || v.max_fps > 0 || v.max_fps_1080 > 0
}

/// See [`QualityController::room_for_one`].
pub fn room_for_one(budget_kbps: u32, headroom: f32, pinned: Option<usize>) -> Option<u32> {
    (pinned != Some(0)).then_some((budget_kbps as f32 * headroom) as u32)
}

/// The uplink budget (kbit/s), and the pinned level if the automatic quality is off.
pub fn settings(cfg: &crate::config::Config, db: &crate::db::Db) -> (u32, Option<usize>) {
    let q = &cfg.quality;
    let pinned = db.setting_u32("quality.pinned_level", q.pinned_level as u32) as usize;
    let auto = db.setting_bool("quality.auto", q.auto);
    (db.setting_u32("quality.budget_kbps", q.budget_kbps).max(1000), (!auto).then_some(pinned))
}

/// Has the admin accepted video beyond the limits of this board? The answer is
/// for one board: the card in another board asks again.
pub fn board_limit_lifted(db: &crate::db::Db) -> bool {
    use crate::risk::{VIDEO_BOARD_LIMIT, key};
    let get = |k: &str| db.setting(k).ok().flatten().filter(|v| !v.is_empty());
    let here = crate::boxid::this_board();
    // An answer from before 1.5.0 names no board: it is of the board of the
    // last run. The first call is at the start, before this board is noted.
    let old = key(VIDEO_BOARD_LIMIT, None);
    if let Some(v) = get(&old) {
        let board = get(crate::boxid::KEY_BOARD).unwrap_or_else(|| here.into());
        if db.set_setting(&key(VIDEO_BOARD_LIMIT, Some(&board)), &v).is_ok() {
            let _ = db.delete_setting(&old);
        }
    }
    get(&key(VIDEO_BOARD_LIMIT, Some(here))).is_some()
}

/// The board profile's own 1080p frame-rate limit lowers the encoder's
/// (D134): a 1-core board with software x264 can't do 1080p30. 0 = no limit.
pub fn board_cap_1080(encoder_cap: u32, board_cap: u32) -> u32 {
    if board_cap == 0 { encoder_cap } else { encoder_cap.min(board_cap).max(1) }
}

#[derive(Debug, Clone)]
pub struct QualityConfig {
    /// Configured uplink budget for all viewers together (kbit/s).
    pub budget_kbps: u32,
    /// Use at most this fraction of the budget when planning.
    pub headroom: f32,
    /// The same for the main stream and the light one together, in percent. A little more: the
    /// light stream is small and seldom has a peak at the same time.
    pub both_percent: u32,
    pub down_after: Duration,
    pub up_after: Duration,
    /// Minimum time between two *upward* changes or periodic down-steps.
    pub min_gap: Duration,
    /// How long a learned (lower) budget is kept before relaxing upward.
    pub learn_hold: Duration,
    /// Nobody needs level 0 for this long: the encoder rests on level 1. A page that loads
    /// again must not start the video again.
    pub idle_after: Duration,
}

impl Default for QualityConfig {
    fn default() -> Self {
        Self {
            budget_kbps: 16_000,
            headroom: 0.85,
            both_percent: 90,
            down_after: Duration::from_secs(3),
            up_after: Duration::from_secs(30),
            min_gap: Duration::from_secs(5),
            learn_hold: Duration::from_secs(120),
            idle_after: Duration::from_secs(60),
        }
    }
}

/// What the hub measured since the last evaluation.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sample {
    pub viewers: u32,
    /// Viewers whose send queue is backing up (frames being skipped).
    pub lagging: u32,
    /// Measured total send rate to all viewers (kbit/s).
    pub sent_kbps: u32,
    /// Viewers that cannot play level 0, or did not say that they can. With a second
    /// stream only those that cannot use it.
    pub weak: u32,
    /// Viewers that use the light stream, or will use it, while level 0 runs. All others
    /// use the main stream. 0 without a second stream.
    pub light_top: u32,
    /// The same for level 1. The main stream of the levels below it is small, so there is no
    /// light one next to it.
    pub light: u32,
    /// The bitrate of the light stream (kbit/s).
    pub light_kbps: u32,
    /// Nobody needs level 0: no viewer said that it can play it, and there is no recording.
    pub idle: bool,
    /// New viewers that did not say yet what they can play, where they could get the light
    /// stream. Until then they get no picture of level 0, so they need no room for it.
    pub undecided: u32,
    /// For each level: the viewers whose connection is too slow for its main stream, and that
    /// cannot get the light one next to it. `None`: the levels of 1.5.1 and one stream, where
    /// only `lagging` counts.
    pub slow: Option<[u32; LEVELS]>,
}

impl Sample {
    /// How many viewers use the light stream with this level.
    fn light_at(&self, idx: usize) -> u32 {
        [self.light_top, self.light].get(idx).map_or(0, |n| (*n).min(self.viewers))
    }

    /// Can each viewer follow one of the streams of this level, as far as its connection is known?
    fn followed_at(&self, idx: usize) -> bool {
        self.slow.is_none_or(|n| n.get(idx).is_none_or(|n| *n == 0))
    }

    /// How many use the main stream with this level.
    fn main_at(&self, idx: usize) -> u32 {
        (self.viewers - self.light_at(idx)).saturating_sub(if idx == 0 { self.undecided } else { 0 })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    ViewerJoined,
    ViewerLeft,
    Congestion,
    Stable,
    Pinned,
    /// A viewer cannot play level 0, or the last such viewer is gone.
    Decoder,
    /// Nobody needs level 0.
    Idle,
    /// The end of the rest: somebody needs level 0 again.
    Needed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub from: usize,
    pub to: usize,
    pub reason: Reason,
}

/// Why a level above 1080p30 is not in use, for the dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Held {
    /// A viewer that is there cannot play it, or did not say that it can.
    Viewer,
    /// It ended because of a viewer a short time ago, see [`QualityController::wait`].
    Wait,
    /// Nobody needs it.
    Rest,
}

/// Level 0 stayed for this long: the next wait for it is short again.
const QUIET: Duration = Duration::from_secs(300);
/// The longest wait for level 0.
const WAIT_MAX: Duration = Duration::from_secs(600);
/// The only viewer that can play level 0 left. After this time, that was a usual visit.
const VISIT: Duration = Duration::from_secs(60);

pub struct QualityController {
    pub cfg: QualityConfig,
    ladder: Vec<Level>,
    level: usize,
    pinned: Option<usize>,
    over_since: Option<Instant>,
    stable_since: Instant,
    last_change: Instant,
    /// The viewers of the main stream and of the light one.
    last_viewers: (u32, u32),
    learned: Option<(u32, Instant)>,
    /// `Decoder` or `Idle`: level 0 is not in use only because of that. The network was not slow.
    held: Option<Reason>,
    /// Is a viewer weak now, and when was the last time?
    weak: bool,
    weak_until: Option<Instant>,
    /// When a viewer ended level 0 ([`Self::wait`] counts from then).
    ended: Option<Instant>,
    /// When level 0 last began or ended. `None`: it did not end yet.
    moved: Option<Instant>,
    /// How often in a row a viewer ended level 0 before it stayed for [`QUIET`].
    repeats: u32,
    /// Level 0 is not in use because nobody needs it.
    rests: bool,
    /// Since when nobody needs level 0.
    idle_since: Option<Instant>,
}

impl QualityController {
    pub fn new(cfg: QualityConfig, ladder: Vec<Level>, now: Instant) -> Self {
        Self {
            cfg,
            ladder,
            level: 0,
            pinned: None,
            over_since: None,
            stable_since: now,
            last_change: now,
            last_viewers: (0, 0),
            learned: None,
            held: None,
            weak: false,
            weak_until: None,
            ended: None,
            moved: None,
            repeats: 0,
            rests: false,
            idle_since: None,
        }
    }

    pub fn level(&self) -> usize {
        self.level
    }
    pub fn current(&self) -> Level {
        self.ladder[self.level]
    }
    pub fn ladder(&self) -> &[Level] {
        &self.ladder
    }
    /// The bitrate of each level (kbit/s).
    pub fn bitrates(&self) -> [u32; LEVELS] {
        std::array::from_fn(|i| self.ladder.get(i).map_or(0, |l| l.bitrate_kbps))
    }
    pub fn pinned(&self) -> Option<usize> {
        self.pinned
    }

    /// Replace the ladder (source mode changed). Keeps the level index.
    pub fn set_ladder(&mut self, ladder: Vec<Level>) {
        self.level = self.level.min(ladder.len() - 1);
        if ladder[0] != self.ladder[0] {
            (self.ended, self.moved, self.repeats) = (None, None, 0);
        }
        if !ladder[0].is_basic() && ladder != self.ladder {
            // The viewers that are there need other bitrates now, so they count as new.
            self.last_viewers = (0, 0);
        }
        self.ladder = ladder;
    }

    /// Pin a level (admin), or `None` for automatic.
    pub fn pin(&mut self, level: Option<usize>) {
        let level = level.map(|l| l.min(self.ladder.len() - 1));
        if level != self.pinned {
            // The admin decides again, so the waits do not count any more.
            (self.pinned, self.ended, self.repeats) = (level, None, 0);
        }
    }

    /// The bitrate that fits for one viewer (kbit/s), with the configured budget. `None`:
    /// level 0 is pinned, so the budget does not count.
    pub fn room_for_one(&self) -> Option<u32> {
        room_for_one(self.cfg.budget_kbps, self.cfg.headroom, self.pinned)
    }

    /// The budget currently planned against (configured, or learned if lower).
    pub fn effective_budget(&self, now: Instant) -> u32 {
        let cfg = self.cfg.budget_kbps;
        match self.learned {
            None => cfg,
            Some((b, at)) => {
                let held = now.saturating_duration_since(at);
                if held <= self.cfg.learn_hold {
                    b.min(cfg)
                } else {
                    // Relax by 10 % of the configured budget per extra minute.
                    let minutes = (held - self.cfg.learn_hold).as_secs_f32() / 60.0;
                    let relaxed = b as f32 + cfg as f32 * 0.10 * minutes;
                    (relaxed as u32).min(cfg)
                }
            }
        }
    }

    /// Can one more viewer follow the main stream, and the level stays?
    /// `main` and `light`: the other viewers of each stream.
    pub fn room_for_more(&self, now: Instant, main: u32, light: u32) -> bool {
        let light_kbps = crate::pipeline::second::light_of(&self.ladder).bitrate_kbps;
        let s = Sample { viewers: main + light + 1, light_top: light, light, light_kbps, ..Default::default() };
        self.pinned.is_some() || self.fits(self.level, &s, self.effective_budget(now))
    }

    fn fits(&self, idx: usize, s: &Sample, budget: u32) -> bool {
        let light = s.light_at(idx);
        let main = u64::from(self.ladder[idx].bitrate_kbps) * u64::from(s.main_at(idx).max(1));
        let both = main + u64::from(light) * u64::from(s.light_kbps);
        main as f64 <= budget as f64 * self.cfg.headroom as f64
            && (light == 0 || both * 100 <= u64::from(budget) * u64::from(self.cfg.both_percent))
    }

    /// The time from the end of level 0 to its return: `min_gap`, and twice as long each time
    /// that a viewer ended it before it stayed for [`QUIET`].
    ///
    /// Each change starts the video again for everybody. A viewer that comes and goes, or that
    /// changes its mind all the time, can do that only some times. It does not matter whether
    /// its decoder, the uplink budget or a slow connection was the reason. The state is here
    /// and not in the viewer, so a new connection changes nothing.
    fn wait(&self) -> Duration {
        self.cfg.min_gap.saturating_mul(1 << self.repeats.saturating_sub(1).min(16)).min(WAIT_MAX)
    }

    /// The rest of that time. After a weak viewer it is at least `min_gap`.
    fn waits(&self, now: Instant) -> Option<Duration> {
        let end = self.ended.map(|t| t + self.wait()).max(self.weak_until.map(|t| t + self.cfg.min_gap))?;
        Some(end.saturating_duration_since(now)).filter(|d| !d.is_zero())
    }

    /// The best level that is of use: level 1 while a viewer is weak, for a time after that
    /// ([`Self::wait`]), and while nobody needs more.
    fn floor(&mut self, now: Instant, s: &Sample) -> usize {
        self.weak = s.weak > 0;
        if self.weak {
            self.weak_until = Some(now);
        }
        // It stayed for a long time, or it did not come back when it could.
        let calm = if self.level == 0 { QUIET } else { QUIET + self.wait() };
        if self.moved.is_some_and(|t| now.saturating_duration_since(t) >= calm) {
            self.repeats = 0;
        }
        let since = if s.idle { *self.idle_since.get_or_insert(now) } else { now };
        self.idle_since = s.idle.then_some(since);
        let large = !self.ladder[0].is_basic();
        // A level that the admin selected has no rest.
        self.rests = large && self.pinned.is_none() && s.idle && now.saturating_duration_since(since) >= self.cfg.idle_after;
        if self.held.is_some() && (self.weak || self.rests) {
            self.held = Some(self.why_not());
        }
        usize::from(large && (self.weak || self.rests || self.waits(now).is_some()))
    }

    /// The reason for level 1 after [`Self::floor`].
    fn why_not(&self) -> Reason {
        if self.rests && !self.weak { Reason::Idle } else { Reason::Decoder }
    }

    /// Before the video starts with a new ladder: not level 0 while a viewer is weak, or while
    /// nobody needs it. A ladder with more than 1080p30 starts with a level that fits the
    /// viewers, so the video does not start two times.
    pub fn hold(&mut self, now: Instant, s: &Sample) {
        let floor = self.floor(now, s);
        let from = floor.max(self.level);
        let fits = self.pinned.is_some() || self.ladder[0].is_basic();
        let to = if fits { from } else { self.best_fit(from, s, self.effective_budget(now)) };
        if floor > self.level {
            self.held = Some(self.why_not());
            self.change(to, self.why_not(), now, s);
        } else {
            self.change(to, Reason::ViewerJoined, now, s);
        }
    }

    /// Why is level 0 not in use, and for how long at least? `None`: it is, or the network or
    /// the admin is the reason.
    pub fn held(&self, now: Instant) -> Option<(Held, Duration)> {
        if self.level == 0 || self.ladder[0].is_basic() || self.pinned.is_some_and(|p| p > 0) {
            return None;
        }
        let wait = self.waits(now).unwrap_or_default();
        if self.weak {
            Some((Held::Viewer, wait))
        } else if self.rests {
            Some((Held::Rest, wait))
        } else {
            (!wait.is_zero()).then_some((Held::Wait, wait))
        }
    }

    /// The best level from level `from` down where each viewer has a stream that it can follow,
    /// and all of them fit. The worst level if there is none.
    fn best_fit(&self, from: usize, s: &Sample, budget: u32) -> usize {
        (from..self.ladder.len()).find(|&i| s.followed_at(i) && self.fits(i, s, budget)).unwrap_or(self.ladder.len() - 1)
    }

    /// The best level for these viewers, without the waits.
    pub fn best_for(&self, now: Instant, s: &Sample) -> usize {
        self.best_fit(usize::from(s.weak > 0 && !self.ladder[0].is_basic()), s, self.effective_budget(now))
    }

    /// Level 0 ends. Does the next return have to wait longer?
    fn count_end(&mut self, reason: Reason, now: Instant, s: &Sample) {
        let ran = self.moved.map(|t| now.saturating_duration_since(t));
        // The last one that needs it left. That is no trouble, except in a very short time:
        // each start is also one for the viewers that stay.
        let visit = s.idle && (s.viewers == 0 || ran.is_none_or(|r| r >= VISIT));
        if !matches!(reason, Reason::Pinned | Reason::Idle) && !visit {
            self.repeats += u32::from(ran.is_some_and(|r| r < QUIET));
            self.ended = Some(now);
        }
    }

    fn change(&mut self, to: usize, reason: Reason, now: Instant, s: &Sample) -> Option<Change> {
        if to == self.level {
            return None;
        }
        if !self.ladder[0].is_basic() && (to == 0 || self.level == 0) {
            if to == 0 {
                self.ended = None;
            } else {
                self.count_end(reason, now, s);
            }
            self.moved = Some(now);
        }
        // Fewer viewers can be on the main stream with the new level. If one of the others comes
        // back to it, that is one more.
        self.last_viewers.0 = self.last_viewers.0.min(s.main_at(to));
        let c = Change { from: self.level, to, reason };
        self.level = to;
        self.last_change = now;
        self.stable_since = now;
        self.over_since = None;
        self.held = self.held.filter(|_| to > 0 && reason != Reason::Congestion);
        Some(c)
    }

    /// Evaluate. Call on every viewer join/leave **and** periodically (~1 s).
    pub fn evaluate(&mut self, now: Instant, s: Sample) -> Option<Change> {
        // The viewers of the main stream. One that changes the stream joins or leaves it.
        // One that gets the light stream needs room too.
        let (main, light) = (s.main_at(self.level), s.light_at(self.level));
        let joined = main > self.last_viewers.0 || light > self.last_viewers.1;
        let left = main < self.last_viewers.0;
        self.last_viewers = (main, light);

        if let Some((_, _)) = self.learned
            && self.effective_budget(now) >= self.cfg.budget_kbps
        {
            self.learned = None;
        }

        let floor = self.floor(now, &s);
        if let Some(p) = self.pinned {
            let decoder = p < floor || (self.held == Some(Reason::Decoder) && p == 0);
            self.held = (p < floor).then_some(Reason::Decoder);
            return self.change(p.max(floor), if decoder { Reason::Decoder } else { Reason::Pinned }, now, &s);
        }
        let budget = self.effective_budget(now);
        if self.level < floor {
            self.held = Some(self.why_not());
            return self.change(self.best_fit(floor, &s, budget), self.why_not(), now, &s);
        }
        let last = self.ladder.len() - 1;

        // 1. A viewer joined: drop immediately if we no longer fit. Level 0 can need less than
        // the level in use, but it is not the answer here: new viewers do not count for it yet.
        if joined {
            let fit = self.best_fit(self.level, &s, budget);
            if fit > self.level {
                return self.change(fit, Reason::ViewerJoined, now, &s);
            }
        }

        // A viewer is too slow for this level. Another one can be better: next to level 0 it can
        // have the light stream, and next to a small main stream it cannot.
        let from = if floor == 0 && s.undecided > 0 { 1 } else { floor };
        if !s.followed_at(self.level) {
            return self.change(self.best_fit(from, &s, budget), Reason::Congestion, now, &s);
        }

        // 2. Congestion handling. With `slow`, the server knows which viewer is behind, and at
        // which bitrate. So it does not lower the budget of all for it.
        let lagging = if s.slow.is_some() { 0 } else { s.lagging };
        let over = lagging > 0 || (s.viewers > 0 && s.sent_kbps > budget);
        if over {
            self.stable_since = now;
            let since = *self.over_since.get_or_insert(now);
            if now.duration_since(since) >= self.cfg.down_after && self.level < last {
                if lagging > 0 && s.sent_kbps > 500 {
                    // Learn what the link actually managed.
                    let learned = (s.sent_kbps as f32 * 0.9) as u32;
                    self.learned = Some((learned.min(budget), now));
                }
                return self.change(self.level + 1, Reason::Congestion, now, &s);
            }
            return None;
        }
        self.over_since = None;

        if self.level == 0 {
            return None;
        }
        // Not to level 0 while a new viewer can still need room for it.
        let known = s.undecided == 0;
        let fits = |i: usize| (i > 0 || known) && s.followed_at(i) && self.fits(i, &s, budget);
        // The next better level that fits. With a second stream, level 1 can need more than
        // level 0, because only level 0 has viewers on the light stream. Then it is level 0.
        let up = (floor..self.level).rev().find(|&i| fits(i));

        // The last weak viewer is gone, or somebody needs level 0. The network was not the reason, so no long wait.
        let back = fits(0);
        if floor == 0
            && known
            && let Some(why) = self.held.take()
            && back
        {
            return self.change(0, if why == Reason::Idle { Reason::Needed } else { why }, now, &s);
        }
        let up = up?;

        // 3. A viewer left: step up right away if it fits.
        if left && now.duration_since(self.last_change) >= self.cfg.min_gap {
            return self.change(up, Reason::ViewerLeft, now, &s);
        }

        // 4. Long-term stability: probe the next level.
        if now.duration_since(self.stable_since) >= self.cfg.up_after && now.duration_since(self.last_change) >= self.cfg.up_after {
            return self.change(up, Reason::Stable, now, &s);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Properties of the quality ladder over thousands of random sources and
    /// board limits: never upscaled or above 1920×1080, even sizes, aspect
    /// kept, frame rates within the source and the limits, bitrates falling
    /// level by level and never above the board's limit (or the 500 kbit/s floor).
    #[test]
    fn ladder_properties_for_random_sources_and_limits() {
        let mut x: u64 = 0x2545_F491_4F6C_DD1D;
        let mut r = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        for _ in 0..20_000 {
            let src = SourceMode { width: 1 + r(4000) as u32, height: 1 + r(2500) as u32, fps: r(121) as u32 };
            let (cap, max_kbps, max_fps) = (r(61) as u32, [0, r(9000) as u32][r(2) as usize], [0, r(61) as u32][r(2) as usize]);
            let l = capped(ladder(src, cap), max_kbps, max_fps);
            assert_eq!(l.len(), 4);
            for v in &l {
                assert!(v.width % 2 == 0 && v.height % 2 == 0 && v.width >= 2 && v.height >= 2, "{src:?} {v:?}");
                assert!(v.width <= 1920 && v.height <= 1080, "{src:?} {v:?}");
                assert!(v.width <= src.width.max(2) + 1 && v.height <= src.height.max(2) + 1, "upscaled: {src:?} {v:?}");
                assert!(v.fps >= 1 && v.fps <= src.fps.max(1), "{src:?} {v:?}");
                if max_fps > 0 {
                    assert!(v.fps <= max_fps, "{src:?} {v:?} max_fps {max_fps}");
                }
                if max_kbps > 0 {
                    assert!(v.bitrate_kbps <= max_kbps.max(500), "{src:?} {v:?} over the board limit {max_kbps}");
                }
                // Aspect within rounding (even sizes) when scaled.
                let a = src.width.max(2) as f64 / src.height.max(2) as f64;
                let b = v.width as f64 / v.height as f64;
                if v.width > 16 && v.height > 16 {
                    assert!((a - b).abs() / a < 0.15, "aspect {a} vs {b}: {src:?} {v:?}");
                }
            }
            for w in l.windows(2) {
                assert!(w[1].bitrate_kbps <= w[0].bitrate_kbps, "{l:?}");
                assert!(w[1].width * w[1].height <= w[0].width * w[0].height, "{l:?}");
            }
        }
    }

    #[test]
    fn a_board_cap_scales_the_ladder_down_and_never_up() {
        let src = SourceMode { width: 1280, height: 1024, fps: 60 };
        let full = ladder(src, 30);
        assert_eq!(full.iter().map(|l| l.bitrate_kbps).collect::<Vec<_>>(), [6000, 4000, 3000, 2000]);
        // A slow board: top 2500.
        let z = capped(full.clone(), 2500, 0);
        assert_eq!(z.iter().map(|l| l.bitrate_kbps).collect::<Vec<_>>(), [2500, 1700, 1300, 800]);
        assert_eq!(
            z.iter().map(|l| (l.width, l.height, l.fps)).collect::<Vec<_>>(),
            full.iter().map(|l| (l.width, l.height, l.fps)).collect::<Vec<_>>()
        );
        // No cap, or a cap above the top: unchanged.
        assert_eq!(capped(full.clone(), 0, 0), full);
        assert_eq!(capped(full.clone(), 8000, 0), full);
        // A very low cap keeps every level usable.
        assert!(capped(full.clone(), 600, 0).iter().all(|l| l.bitrate_kbps >= 500));
        // A frame-rate cap.
        assert!(capped(full.clone(), 0, 20).iter().all(|l| l.fps <= 20));
        // D142: accepted beyond the board's limits, the ladder reaches the full
        // levels; without that it is capped exactly as before.
        let zero = crate::board::by_id("raspberrypi/zero-2-w").unwrap().video.clone();
        assert!(board_limits(&zero));
        let src = SourceMode { width: 1920, height: 1080, fps: 30 };
        let capped_z = board_ladder_for(&zero, src, 30, false, &Rates::BASIC);
        assert_eq!(capped_z, capped(ladder(src, board_cap_1080(30, zero.max_fps_1080)), zero.max_bitrate_kbps, zero.max_fps));
        assert!(capped_z[0].bitrate_kbps <= zero.max_bitrate_kbps);
        assert_eq!(board_ladder_for(&zero, src, 30, true, &Rates::BASIC), ladder(src, 30));
        assert_eq!(board_ladder_for(&zero, src, 30, true, &Rates::BASIC)[0].bitrate_kbps, 6000);
    }

    #[test]
    fn every_board_profile_s_limits_are_sane() {
        for b in crate::board::all() {
            let v = &b.video;
            assert!(v.max_bitrate_kbps == 0 || (1000..=20_000).contains(&v.max_bitrate_kbps), "{}: {}", b.id, v.max_bitrate_kbps);
            assert!(v.max_fps == 0 || (15..=60).contains(&v.max_fps), "{}: {}", b.id, v.max_fps);
        }
        let z = crate::board::all().iter().find(|b| b.id == "raspberrypi/zero-2-w").unwrap();
        assert!(z.video.max_bitrate_kbps > 0 && z.video.max_bitrate_kbps <= 4000, "the Zero 2 W sends less (D133)");
        // D134: the board's 1080p limit only ever lowers the encoder's.
        assert_eq!(board_cap_1080(60, 0), 60);
        assert_eq!(board_cap_1080(60, 30), 30);
        assert_eq!(board_cap_1080(30, 60), 30);
        assert_eq!(board_cap_1080(30, 5), 5);
    }

    const S1080: SourceMode = SourceMode { width: 1920, height: 1080, fps: 60 };

    fn ctl(now: Instant) -> QualityController {
        QualityController::new(QualityConfig::default(), ladder(S1080, 30), now)
    }

    fn at(base: Instant, secs: f32) -> Instant {
        base + Duration::from_secs_f32(secs)
    }

    #[test]
    fn ladder_respects_caps() {
        let l = ladder(S1080, 30);
        assert_eq!((l[0].width, l[0].height, l[0].fps), (1920, 1080, 30));
        assert_eq!((l[2].width, l[2].height, l[2].fps), (1280, 720, 30));
        let l25 = ladder(SourceMode { width: 1920, height: 1080, fps: 30 }, 25);
        assert_eq!(l25[0].fps, 25);
        let l720 = ladder(SourceMode { width: 1280, height: 720, fps: 60 }, 30);
        assert_eq!((l720[0].height, l720[0].fps), (720, 60));
        assert_eq!(l720[2].fps, 60);
        assert_eq!(l720[3].fps, 30);
        let l4k = ladder(SourceMode { width: 3840, height: 2160, fps: 30 }, 30);
        assert_eq!((l4k[0].width, l4k[0].height), (1920, 1080));
    }

    #[test]
    fn scaling_preserves_aspect_ratio() {
        // 16:10 and 5:4 sources must not be squashed into 16:9.
        for (w, h, fps) in [(1920u32, 1200u32, 60u32), (1280, 1024, 60), (1680, 1050, 60), (3840, 2160, 30), (2560, 1440, 60)] {
            for l in ladder(SourceMode { width: w, height: h, fps }, 30) {
                let src_ar = w as f64 / h as f64;
                let out_ar = l.width as f64 / l.height as f64;
                assert!((src_ar - out_ar).abs() < 0.02, "{w}x{h} -> {}x{} distorts the picture", l.width, l.height);
                assert!(l.width % 2 == 0 && l.height % 2 == 0, "H.264 needs even sizes: {}x{}", l.width, l.height);
                assert!(l.height <= 1080 && l.width <= 1920, "{}x{} exceeds 1080p", l.width, l.height);
            }
        }
        // Small sources are never upscaled.
        let l = ladder(SourceMode { width: 640, height: 480, fps: 60 }, 30);
        assert!(l.iter().all(|x| (x.width, x.height) == (640, 480)));
    }

    #[test]
    fn few_viewers_stay_at_1080p() {
        let t0 = Instant::now();
        let mut c = ctl(t0);
        for v in 1..=2 {
            assert_eq!(c.evaluate(at(t0, v as f32), Sample { viewers: v, lagging: 0, sent_kbps: 6000 * v, ..Default::default() }), None);
        }
        assert_eq!(c.level(), 0);
    }

    #[test]
    fn join_drops_immediately_and_leave_recovers() {
        let t0 = Instant::now();
        let mut c = ctl(t0);
        c.evaluate(t0, Sample { viewers: 2, ..Default::default() });
        // 3 viewers * 6 Mbps = 18 > 16*0.85 -> best fit is 4 Mbps (12 <= 13.6)
        let ch = c.evaluate(at(t0, 1.0), Sample { viewers: 3, ..Default::default() }).unwrap();
        assert_eq!((ch.to, ch.reason), (1, Reason::ViewerJoined));
        // 5 viewers: 3 Mbps*5 = 15 > 13.6 -> 2 Mbps (10)
        let ch = c.evaluate(at(t0, 2.0), Sample { viewers: 5, ..Default::default() }).unwrap();
        assert_eq!(ch.to, 3);
        // Viewers leave: one step up at a time, respecting min_gap
        assert_eq!(c.evaluate(at(t0, 3.0), Sample { viewers: 2, ..Default::default() }), None, "min gap");
        let ch = c.evaluate(at(t0, 8.0), Sample { viewers: 1, ..Default::default() }).unwrap();
        assert_eq!((ch.to, ch.reason), (2, Reason::ViewerLeft));
        // Then stability brings it the rest of the way up.
        let ch = c.evaluate(at(t0, 40.0), Sample { viewers: 1, ..Default::default() }).unwrap();
        assert_eq!((ch.to, ch.reason), (1, Reason::Stable));
        let ch = c.evaluate(at(t0, 71.0), Sample { viewers: 1, ..Default::default() }).unwrap();
        assert_eq!(ch.to, 0);
    }

    #[test]
    fn congestion_steps_down_after_sustained_lag_and_learns() {
        let t0 = Instant::now();
        let mut c = ctl(t0);
        c.evaluate(t0, Sample { viewers: 2, ..Default::default() });
        let lag = Sample { viewers: 2, lagging: 1, sent_kbps: 8000, ..Default::default() };
        assert_eq!(c.evaluate(at(t0, 1.0), lag), None);
        assert_eq!(c.evaluate(at(t0, 2.0), lag), None);
        let ch = c.evaluate(at(t0, 4.1), lag).unwrap();
        assert_eq!((ch.to, ch.reason), (1, Reason::Congestion));
        assert_eq!(c.effective_budget(at(t0, 5.0)), 7200);
        // Budget stays learned: 4 Mbps * 2 = 8 > 7.2*0.85 -> no upward probe while held
        assert_eq!(c.evaluate(at(t0, 40.0), Sample { viewers: 2, lagging: 0, sent_kbps: 7000, ..Default::default() }), None);
        // Much later the learned budget relaxes back to the configured one.
        assert_eq!(c.effective_budget(at(t0, 4.1 + 120.0 + 600.0)), 16_000);
    }

    #[test]
    fn short_blip_does_not_change() {
        let t0 = Instant::now();
        let mut c = ctl(t0);
        c.evaluate(t0, Sample { viewers: 1, ..Default::default() });
        c.evaluate(at(t0, 1.0), Sample { viewers: 1, lagging: 1, sent_kbps: 3000, ..Default::default() });
        assert_eq!(c.evaluate(at(t0, 2.0), Sample { viewers: 1, lagging: 0, sent_kbps: 6000, ..Default::default() }), None);
        assert_eq!(c.evaluate(at(t0, 4.5), Sample { viewers: 1, lagging: 1, sent_kbps: 3000, ..Default::default() }), None);
        assert_eq!(c.level(), 0);
    }

    #[test]
    fn pinned_overrides_auto() {
        let t0 = Instant::now();
        let mut c = ctl(t0);
        c.pin(Some(2));
        let ch = c.evaluate(t0, Sample { viewers: 1, ..Default::default() }).unwrap();
        assert_eq!((ch.to, ch.reason), (2, Reason::Pinned));
        assert_eq!(c.evaluate(at(t0, 100.0), Sample { viewers: 1, ..Default::default() }), None);
        c.pin(None);
        assert_eq!(c.evaluate(at(t0, 101.0), Sample { viewers: 0, ..Default::default() }).map(|c| c.to), Some(1));
    }

    use crate::pipeline::limit::{EncoderLimit, MaxMode};

    const FULL: Rates = Rates { p720: 60, p1080: 60, p1200: 60, p1440: 60, p2160: 30 };

    fn full(width: u32, height: u32, fps: u32, r: &Rates) -> Vec<(u32, u32, u32, u32)> {
        let src = SourceMode { width, height, fps };
        with_top(ladder(src, 30), src, r, None).iter().map(|l| (l.width, l.height, l.fps, l.bitrate_kbps)).collect()
    }

    /// The fixed rule of 1.6.0: a Raspberry Pi gets exactly the levels of 1.5.1, whatever
    /// the encoder, the source and `video.max_mode` are, also with the board's limits lifted.
    #[test]
    fn every_raspberry_pi_keeps_the_levels_of_1_5_1() {
        use crate::pipeline::limit::{Machine, Speed, encoder_limit};
        use crate::pipeline::{Backend, LINUX_ORDER};
        let fast = Speed { p1080: 900, p1440: 900, p2160: 900, ..Default::default() };
        let mut seen = 0;
        for b in crate::board::all().iter().filter(|b| b.id.starts_with("raspberrypi/")) {
            seen += 1;
            let v = &b.video;
            for (width, height, fps) in [
                (1280, 720, 60),
                (1920, 1080, 30),
                (1920, 1080, 50),
                (1920, 1080, 60),
                (1920, 1200, 60),
                (2560, 1440, 60),
                (3840, 2160, 30),
                (720, 400, 70),
            ] {
                let src = SourceMode { width, height, fps };
                for backend in [Backend::Tc358743, Backend::Uvc, Backend::Test] {
                    for e in LINUX_ORDER {
                        let limit = encoder_limit(backend, e, &Machine { pc: false, board_fps_1080: v.max_fps_1080, speed: Some(&fast) });
                        for m in MaxMode::NAMES {
                            let r = MaxMode::parse(m).rates(&limit);
                            for cap in [25, 30, 60] {
                                let old = capped(ladder(src, board_cap_1080(cap, v.max_fps_1080)), v.max_bitrate_kbps, v.max_fps);
                                assert_eq!(board_ladder_for(v, src, cap, false, &r), old, "{} {e:?} {m} {src:?}", b.id);
                                assert_eq!(board_ladder_for(v, src, cap, true, &r), ladder(src, cap), "lifted: {} {e:?} {m} {src:?}", b.id);
                                assert!(old.iter().all(Level::is_basic));
                            }
                        }
                    }
                }
            }
        }
        assert!(seen >= 5, "only {seen} Raspberry Pi profiles");
    }

    #[test]
    fn a_fast_encoder_gets_a_better_level_0_and_the_old_one_is_level_1() {
        let rest = [(1920, 1080, 30, 6000), (1280, 720, 30, 3000), (1280, 720, 30, 2000)];
        for (w, h, fps, kbps) in [(1920, 1080, 60, 12_000), (2560, 1440, 60, 18_000), (3840, 2160, 30, 20_000)] {
            let l = full(w, h, fps, &FULL);
            assert_eq!(l[0], (w, h, fps, kbps));
            assert_eq!(l[1..], rest, "{w}x{h}@{fps}");
        }
        assert_eq!(full(1920, 1200, 60, &FULL)[0], (1920, 1200, 60, 14_000));
        assert_eq!(full(1920, 1200, 60, &FULL)[1], (1728, 1080, 30, 6000));
        assert_eq!(full(1920, 1080, 50, &FULL)[0], (1920, 1080, 50, 10_000));
        // Not more than the source and the encoder.
        assert_eq!(full(3840, 2160, 60, &FULL)[0], (3840, 2160, 30, 20_000));
        assert_eq!(full(3840, 2160, 60, &Rates { p2160: 0, ..FULL })[0], (2560, 1440, 60, 18_000));
        assert_eq!(full(2560, 1440, 60, &Rates { p2160: 0, p1440: 0, p1200: 0, ..FULL })[0], (1920, 1080, 60, 12_000));
        // Within the old limit, and with an encoder that can do no more: the old levels.
        for (w, h, fps) in [(1920, 1080, 30), (1280, 720, 60), (640, 480, 60), (1, 1, 0)] {
            let src = SourceMode { width: w, height: h, fps };
            assert_eq!(with_top(ladder(src, 30), src, &FULL, None), ladder(src, 30));
        }
        assert_eq!(full(3840, 2160, 60, &Rates::BASIC)[0], (1920, 1080, 30, 6000));
        // The width limit of H.264.
        assert_eq!(full(4096, 2160, 30, &FULL)[0].0, 4096);
        assert!(full(4098, 2160, 30, &FULL)[0].0 <= 4096);
        assert!(full(u32::MAX, 2160, 240, &FULL).iter().all(|l| l.0 <= 4096 && l.3 <= 20_000));
    }

    #[test]
    fn a_board_limit_holds_for_level_0_and_does_not_scale_the_others_from_it() {
        let mut v = crate::board::Video { max_bitrate_kbps: 8000, max_fps_1080: 60, ..Default::default() };
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let of = |v: &crate::board::Video, lifted| {
            board_ladder_for(v, src, 60, lifted, &FULL).iter().map(|l| (l.fps, l.bitrate_kbps)).collect::<Vec<_>>()
        };
        assert_eq!(of(&v, false), [(60, 8000), (30, 6000), (30, 3000), (30, 2000)]);
        assert_eq!(of(&v, true)[0], (60, 12_000));
        v.max_fps = 50;
        assert_eq!(of(&v, false)[0], (50, 8000));
        v.max_fps_1080 = 30;
        assert_eq!(of(&v, false), [(30, 6000), (30, 4000), (30, 3000), (30, 2000)], "the old levels");
    }

    #[test]
    fn the_largest_video_never_goes_above_the_encoder() {
        let limit = EncoderLimit { auto: Rates { p1080: 60, ..Rates::BASIC }, on_request: FULL, reason: String::new() };
        let top = |m: &str, l: &EncoderLimit| full(3840, 2160, 60, &MaxMode::parse(m).rates(l))[0];
        assert_eq!(top("auto", &limit), (1920, 1080, 60, 12_000));
        assert_eq!(top("1080p30", &limit), (1920, 1080, 30, 6000));
        assert_eq!(top("1080p60", &limit), (1920, 1080, 60, 12_000));
        assert_eq!(top("1440p60", &limit), (2560, 1440, 60, 18_000));
        assert_eq!(top("2160p30", &limit), (3840, 2160, 30, 20_000));
        for m in MaxMode::NAMES.iter().chain(&["", "8k"]) {
            assert_eq!(MaxMode::parse(m).rates(&EncoderLimit::basic("")), Rates::BASIC, "{m}");
        }
    }

    #[test]
    fn a_decoder_counts_only_for_what_it_says() {
        let l = |width, height, fps| Level { width, height, fps, bitrate_kbps: 0 };
        let d = |w, h, fps| Decoder::new("x", true, w, h, fps);
        for old in [l(1920, 1080, 30), l(1280, 720, 60), l(640, 480, 60)] {
            assert!(d(0, 0, 0).plays(&old), "each viewer plays {old:?}");
        }
        for (w, h, fps) in [(0, 0, 0), (1920, 1080, 0), (1920, 1080, 59), (1918, 1080, 60), (1920, 1078, 60)] {
            assert!(!d(w, h, fps).plays(&l(1920, 1080, 60)), "{w}x{h}@{fps}");
        }
        assert!(d(1920, 1080, 60).plays(&l(1920, 1080, 60)));
        assert!(d(3840, 2160, 30).plays(&l(2560, 1440, 60)), "enough pixels a second");
        assert!(!d(1920, 1080, 240).plays(&l(3840, 2160, 30)), "the picture does not fit");
        // From the network: huge numbers and a long name with control characters.
        let huge = Decoder::new(&format!("a\n\u{1b}[31m{}", "b".repeat(500)), true, u32::MAX, u32::MAX, u32::MAX);
        assert_eq!((huge.width, huge.height, huge.fps), (8192, 8192, 240));
        assert_eq!(huge.name.len(), 32);
        assert!(!huge.name.chars().any(char::is_control));
        assert!(huge.plays(&l(4096, 2304, 60)));
    }

    /// With a second stream, both count for the uplink. The light one has a small reserve
    /// of its own, so 1080p60 with one weak viewer fits into the usual 16 Mbit/s.
    #[test]
    fn the_budget_counts_both_streams() {
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let t0 = Instant::now();
        let new = |budget_kbps| {
            let cfg = QualityConfig { budget_kbps, ..Default::default() };
            QualityController::new(cfg, with_top(ladder(src, 30), src, &FULL, None), t0)
        };
        let s = |viewers, light| Sample { viewers, light_top: light, light, light_kbps: 2000, ..Default::default() };
        assert_eq!(new(16_000).evaluate(t0, s(2, 1)), None, "12 + 2 Mbit/s");
        let to = |c: Option<Change>| c.map(|c| (c.to, c.reason));
        assert_eq!(to(new(15_500).evaluate(t0, s(2, 1))), Some((1, Reason::ViewerJoined)), "14 of 15.5: not enough reserve");
        assert_eq!(to(new(16_000).evaluate(t0, s(3, 2))), Some((1, Reason::ViewerJoined)), "12 + 2 x 2");
        assert_eq!(to(new(16_000).evaluate(t0, s(2, 0))), Some((1, Reason::ViewerJoined)), "two on the main stream");
        assert_eq!(new(14_200).evaluate(t0, s(1, 0)), None, "one viewer: as before");
        assert_eq!(new(20_000).evaluate(t0, s(4, 3)), None, "18 of 20 Mbit/s: exactly 90 %");
        assert_eq!(to(new(19_999).evaluate(t0, s(4, 3))).map(|c| c.1), Some(Reason::ViewerJoined), "one kbit/s less");
        // Nobody on the main stream: it still runs for the next one.
        assert_eq!(new(16_000).evaluate(t0, s(1, 1)), None);
        // More on the light stream than there are viewers: a wrong number does no harm.
        assert_eq!(new(16_000).evaluate(t0, Sample { light_top: u32::MAX, light: u32::MAX, ..s(1, 1) }), None);
    }

    /// A viewer that comes back from the light stream is one more on the main stream.
    #[test]
    fn a_viewer_that_comes_back_counts_at_once() {
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let t0 = Instant::now();
        let mut c = QualityController::new(QualityConfig::default(), with_top(ladder(src, 30), src, &FULL, None), t0);
        let s = |light| Sample { viewers: 2, light_top: light, light, light_kbps: 2000, ..Default::default() };
        assert_eq!(c.evaluate(t0, s(1)), None);
        assert_eq!(c.evaluate(at(t0, 1.0), s(0)).map(|c| (c.to, c.reason)), Some((1, Reason::ViewerJoined)));
        assert_eq!(c.evaluate(at(t0, 7.0), s(1)).map(|c| (c.to, c.reason)), Some((0, Reason::ViewerLeft)));
    }

    /// A new viewer counts for level 0 when the server knows which stream it gets.
    #[test]
    fn a_new_viewer_counts_when_its_stream_is_known() {
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let t0 = Instant::now();
        let new = || QualityController::new(QualityConfig::default(), with_top(ladder(src, 30), src, &FULL, None), t0);
        let s = |viewers, light, undecided| Sample { viewers, light_top: light, light_kbps: 2000, undecided, ..Default::default() };
        let to = |c: Option<Change>| c.map(|c| (c.to, c.reason));
        // It gets the light stream, or it can play all: then there is no room for level 0.
        for (known, want) in [(s(2, 1, 0), None), (s(2, 0, 0), Some((1, Reason::ViewerJoined)))] {
            let mut c = new();
            assert_eq!(c.evaluate(t0, s(1, 0, 0)), None);
            assert_eq!(c.evaluate(at(t0, 1.0), s(2, 0, 1)), None);
            assert_eq!(to(c.evaluate(at(t0, 1.1), known)), want);
        }
        // Each viewer of the light stream needs room too: 12 + 2 x 2 Mbit/s do not fit.
        let mut c = new();
        assert_eq!(c.evaluate(t0, s(2, 1, 0)), None);
        assert_eq!(c.evaluate(at(t0, 1.0), s(3, 1, 1)), None);
        // With 1080p30 all three use the main stream, and 3 x 6 Mbit/s do not fit either.
        assert_eq!(to(c.evaluate(at(t0, 3.0), s(3, 2, 0))), Some((2, Reason::ViewerJoined)));
        // Never up while one is new, and then at once if a decoder was the reason.
        let mut c = new();
        let weak = Sample { weak: 1, ..s(1, 0, 0) };
        assert_eq!(to(c.evaluate(t0, weak)), Some((1, Reason::Decoder)));
        assert_eq!(c.evaluate(at(t0, 40.0), s(2, 1, 1)), None);
        assert_eq!(c.evaluate(at(t0, 80.0), s(2, 1, 1)), None);
        assert_eq!(to(c.evaluate(at(t0, 81.0), s(2, 1, 0))), Some((0, Reason::Decoder)));
        // More than there are viewers: a wrong number does no harm.
        assert_eq!(new().evaluate(t0, s(1, 1, u32::MAX)), None);
    }

    /// May a viewer come back from the light stream?
    #[test]
    fn one_more_viewer_of_the_main_stream_must_fit() {
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let t0 = Instant::now();
        let new = |budget_kbps| {
            let cfg = QualityConfig { budget_kbps, ..Default::default() };
            QualityController::new(cfg, with_top(ladder(src, 30), src, &FULL, None), t0)
        };
        assert!(new(16_000).room_for_more(t0, 0, 0), "alone");
        assert!(!new(16_000).room_for_more(t0, 1, 0), "2 x 12 Mbit/s");
        assert!(new(28_300).room_for_more(t0, 1, 0) && !new(28_200).room_for_more(t0, 1, 0), "the reserve of 15 %");
        assert!(new(29_000).room_for_more(t0, 1, 1) && !new(28_800).room_for_more(t0, 1, 1), "26 Mbit/s with the light stream");
        let mut c = new(16_000);
        c.level = 1;
        assert!(c.room_for_more(t0, 1, 0) && !c.room_for_more(t0, 2, 0), "the level in use: 6 Mbit/s");
        c.level = 0;
        c.pin(Some(0));
        assert!(c.room_for_more(t0, 5, 0), "a pinned level never goes down");
        // What the network really did counts more than the setting.
        let mut c = new(30_000);
        c.learned = Some((20_000, t0));
        assert!(!c.room_for_more(t0, 1, 0));
    }

    #[test]
    fn a_weak_viewer_keeps_level_1_and_level_0_comes_back_after_it() {
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let t0 = Instant::now();
        let mut c = QualityController::new(QualityConfig::default(), with_top(ladder(src, 30), src, &FULL, None), t0);
        let s = |weak| Sample { viewers: 1, weak, ..Default::default() };
        assert_eq!(c.evaluate(t0, s(0)), None);
        let ch = c.evaluate(at(t0, 1.0), s(1)).unwrap();
        assert_eq!((ch.to, ch.reason), (1, Reason::Decoder), "at once");
        assert_eq!(c.held(at(t0, 1.0)).map(|h| h.0), Some(Held::Viewer));
        // Not up while it is there, however long that is.
        for i in 2..200 {
            assert_eq!(c.evaluate(at(t0, i as f32), s(1)), None);
        }
        // It comes and goes each second: no change.
        for i in 200..240 {
            assert_eq!(c.evaluate(at(t0, i as f32), s(i % 2)), None);
        }
        assert_eq!(c.evaluate(at(t0, 243.0), s(0)), None);
        let ch = c.evaluate(at(t0, 244.1), s(0)).unwrap();
        assert_eq!((ch.to, ch.reason), (0, Reason::Decoder));
        assert_eq!(c.held(at(t0, 244.1)), None);
        // Also a pinned level 0, and before the video starts.
        c.pin(Some(0));
        assert_eq!(c.evaluate(at(t0, 250.0), s(1)).map(|c| (c.to, c.reason)), Some((1, Reason::Decoder)));
        assert_eq!(c.evaluate(at(t0, 256.0), s(0)).map(|c| (c.to, c.reason)), Some((0, Reason::Decoder)));
        c.hold(at(t0, 260.0), &s(1));
        assert_eq!(c.level(), 1);
        // A pinned lower level stays.
        c.pin(Some(3));
        assert_eq!(c.evaluate(at(t0, 261.0), s(1)).map(|c| (c.to, c.reason)), Some((3, Reason::Pinned)));
        assert_eq!(c.evaluate(at(t0, 270.0), s(0)), None);
    }

    /// One viewer that says "weak", then "good", all the time: the video of the others starts
    /// again some times, and then not more than two times in ten minutes. A new connection
    /// is no way around it, because the controller counts and not the viewer.
    #[test]
    fn a_viewer_that_changes_its_mind_does_not_start_the_video_again_and_again() {
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        for pinned in [None, Some(0)] {
            let t0 = Instant::now();
            let cfg = QualityConfig { budget_kbps: 100_000, ..Default::default() };
            let mut c = QualityController::new(cfg, with_top(ladder(src, 30), src, &FULL, None), t0);
            c.pin(pinned);
            let mut changes = vec![];
            // As soon as level 0 runs, it says "weak", and one step later "good" again.
            for i in 0..3600 {
                let s = Sample { viewers: 2, weak: u32::from(c.level() == 0), ..Default::default() };
                changes.extend(c.evaluate(at(t0, i as f32), s).map(|c| (i, c.to)));
            }
            let within = |from, to| changes.iter().filter(|(i, _)| (from..to).contains(i)).count();
            assert!(within(0, 60) >= 4, "a mistake costs only some seconds: {changes:?}");
            assert!(within(0, 600) <= 16 && within(1800, 3600) <= 8, "{changes:?}");
            // Five good minutes, and the next weak viewer costs only the short wait.
            c.evaluate(at(t0, 5000.0), Sample { viewers: 1, ..Default::default() });
            assert_eq!(c.level(), 0);
            c.evaluate(at(t0, 5400.0), Sample { viewers: 2, weak: 1, ..Default::default() });
            assert_eq!(c.level(), 1);
            c.evaluate(at(t0, 5405.0), Sample { viewers: 1, ..Default::default() });
            assert_eq!(c.level(), 0, "{pinned:?}");
        }
    }

    /// Nobody watches: the encoder makes the picture of 1080p30, which costs a half or less of
    /// the work. A viewer that can play more brings level 0 at once.
    #[test]
    fn level_0_rests_while_nobody_needs_it() {
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let t0 = Instant::now();
        let new = |top: bool| {
            let base = ladder(src, 30);
            QualityController::new(QualityConfig::default(), if top { with_top(base, src, &FULL, None) } else { base }, t0)
        };
        let idle = Sample { idle: true, ..Default::default() };
        let watched = Sample { viewers: 1, ..Default::default() };
        let to = |c: Option<Change>| c.map(|c| (c.to, c.reason));
        let mut c = new(true);
        for i in 0..60 {
            assert_eq!(c.evaluate(at(t0, i as f32), idle), None, "a page that loads again changes nothing");
        }
        assert_eq!(to(c.evaluate(at(t0, 60.0), idle)), Some((1, Reason::Idle)));
        assert_eq!(c.held(at(t0, 60.0)).map(|h| h.0), Some(Held::Rest), "no viewer is the reason");
        for i in 61..200 {
            assert_eq!(c.evaluate(at(t0, i as f32), idle), None);
        }
        // An old app watches 1080p30, and nothing starts again when it comes or goes.
        for (from, weak) in [(200, 1), (300, 0)] {
            for i in from..from + 100 {
                assert_eq!(c.evaluate(at(t0, i as f32), Sample { viewers: weak, weak, ..idle }), None, "{i}");
            }
        }
        assert_eq!(to(c.evaluate(at(t0, 400.0), watched)), Some((0, Reason::Needed)), "at once");
        // A short break does not count.
        for i in 401..900 {
            assert_eq!(c.evaluate(at(t0, i as f32), if i % 50 == 0 { watched } else { idle }), None);
        }
        // The encoder is measured while nobody watches: the video starts with the right level.
        let mut c = new(false);
        for i in 0..100 {
            assert_eq!(c.evaluate(at(t0, i as f32), idle), None, "1080p30 is level 0");
        }
        c.set_ladder(new(true).ladder().to_vec());
        c.hold(at(t0, 100.0), &idle);
        assert_eq!(c.level(), 1);
        // A level that the admin selected stays.
        let mut c = new(true);
        c.pin(Some(0));
        assert!((0..200).all(|i| c.evaluate(at(t0, i as f32), idle).is_none()));
    }

    /// What the dashboard says while level 0 is not in use, and for how long at least.
    #[test]
    fn the_reason_for_level_1_and_the_rest_of_the_wait() {
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let t0 = Instant::now();
        let mut c = QualityController::new(QualityConfig::default(), with_top(ladder(src, 30), src, &FULL, None), t0);
        let s = |viewers, weak| Sample { viewers, weak, ..Default::default() };
        let mut see = |t: f32, s: Sample| {
            c.evaluate(at(t0, t), s);
            (c.level(), c.held(at(t0, t)).map(|(h, d)| (h, d.as_secs())))
        };
        assert_eq!(see(0.0, s(1, 0)), (0, None));
        assert_eq!(see(1.0, s(2, 1)), (1, Some((Held::Viewer, 5))));
        assert_eq!(see(3.0, s(1, 0)), (1, Some((Held::Wait, 3))));
        assert_eq!(see(6.0, s(1, 0)), (0, None));
        // Two viewers of 1080p60 are too much for the budget. Now the wait is longer.
        assert_eq!(see(7.0, s(2, 0)), (1, Some((Held::Wait, 5))));
        assert_eq!(see(12.0, s(1, 0)), (0, None));
        assert_eq!(see(13.0, s(2, 0)), (1, Some((Held::Wait, 10))));
        assert_eq!(see(22.0, s(1, 0)), (1, Some((Held::Wait, 1))));
        // No wait any more, but the network has its 30 seconds.
        assert_eq!(see(23.0, s(1, 0)), (1, None));
        assert_eq!(see(43.0, s(1, 0)), (0, None));
        let idle = Sample { idle: true, ..Default::default() };
        assert_eq!(see(44.0, idle), (0, None));
        assert_eq!(see(104.0, idle), (1, Some((Held::Rest, 0))));
        assert_eq!(see(105.0, Sample { weak: 1, viewers: 1, ..idle }), (1, Some((Held::Viewer, 5))), "an old app");
    }

    /// An admin who selects level 0 gets it at once, also after many changes by a viewer.
    /// An admin who selects another one sees no reason from a viewer.
    #[test]
    fn a_new_choice_of_the_admin_does_not_wait() {
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let t0 = Instant::now();
        let mut c = QualityController::new(QualityConfig::default(), with_top(ladder(src, 30), src, &FULL, None), t0);
        let mut t = 0;
        while c.repeats < 8 {
            c.evaluate(at(t0, t as f32), Sample { viewers: if c.level() == 0 { 2 } else { 1 }, ..Default::default() });
            t += 1;
        }
        let one = Sample { viewers: 1, ..Default::default() };
        assert_eq!(c.evaluate(at(t0, t as f32 + 40.0), one), None);
        assert!(c.held(at(t0, t as f32 + 40.0)).is_some_and(|h| h.0 == Held::Wait));
        c.pin(Some(2));
        assert_eq!(c.evaluate(at(t0, t as f32 + 41.0), one).map(|c| (c.to, c.reason)), Some((2, Reason::Pinned)));
        assert_eq!(c.held(at(t0, t as f32 + 41.0)), None);
        c.pin(Some(0));
        assert_eq!(c.evaluate(at(t0, t as f32 + 42.0), one).map(|c| (c.to, c.reason)), Some((0, Reason::Pinned)));
    }

    /// The old levels, as on each Raspberry Pi: the times of 1.5.1, however often viewers come
    /// and go.
    #[test]
    fn the_old_levels_keep_their_times() {
        let t0 = Instant::now();
        let mut c = ctl(t0);
        let mut changes = vec![];
        for i in 0..70 {
            let viewers = if i % 7 < 6 { 3 } else { 1 };
            changes.extend(c.evaluate(at(t0, i as f32), Sample { viewers, idle: true, ..Default::default() }).map(|c| (i, c.to)));
        }
        let want: Vec<_> = (0..10).flat_map(|n| [(7 * n, 1), (7 * n + 6, 0)]).collect();
        assert_eq!(changes, want);
        assert_eq!((c.repeats, c.held(at(t0, 70.0))), (0, None));
    }

    /// A weak viewer and a slow network at the same time. When the viewer leaves, the network
    /// still has its 30 seconds.
    #[test]
    fn a_slow_network_keeps_its_wait_when_the_weak_viewer_leaves() {
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let t0 = Instant::now();
        let cfg = QualityConfig { budget_kbps: 100_000, ..Default::default() };
        let mut c = QualityController::new(cfg, with_top(ladder(src, 30), src, &FULL, None), t0);
        let s = |weak, lagging| Sample { viewers: 2, weak, lagging, ..Default::default() };
        let mut changes = vec![];
        for i in 0..100 {
            let sample = match i {
                0 => s(1, 0),
                1..=4 => s(1, 1),
                5..=35 => s(1, 0),
                _ => s(0, 0),
            };
            changes.extend(c.evaluate(at(t0, i as f32), sample).map(|c| (i, c.to, c.reason)));
        }
        use Reason::*;
        let want = [(0, 1, Decoder), (4, 2, Congestion), (34, 1, Stable), (64, 0, Stable)];
        assert_eq!(changes, want, "level 0 waits 30 s after level 1, and not only 5 s");
    }

    /// Another source or another largest video, and the same viewers: the new bitrates must fit.
    #[test]
    fn a_new_ladder_must_fit_the_viewers_that_are_there() {
        let t0 = Instant::now();
        let src = SourceMode { width: 1920, height: 1080, fps: 60 };
        let top = with_top(ladder(src, 30), src, &FULL, None);
        for (viewers, before, after) in [(2, 0, 1), (3, 1, 2)] {
            let s = Sample { viewers, ..Default::default() };
            let mut c = ctl(t0);
            c.evaluate(t0, s);
            assert_eq!(c.level(), before);
            c.set_ladder(top.clone());
            c.hold(at(t0, 1.0), &s);
            assert_eq!(c.level(), after, "{viewers} viewers: before the video starts");
            c.evaluate(at(t0, 2.0), s);
            assert_eq!(c.level(), after, "{viewers} viewers");
        }
    }

    /// The bitrate of level 0 counts for the uplink like the others.
    #[test]
    fn the_budget_decides_for_level_0_too() {
        let src = SourceMode { width: 2560, height: 1440, fps: 60 };
        let t0 = Instant::now();
        let mut c = QualityController::new(QualityConfig::default(), with_top(ladder(src, 30), src, &FULL, None), t0);
        let ch = c.evaluate(t0, Sample { viewers: 1, ..Default::default() }).unwrap();
        assert_eq!((ch.to, ch.reason), (1, Reason::ViewerJoined), "18 Mbit/s do not fit in 16");
    }
}
