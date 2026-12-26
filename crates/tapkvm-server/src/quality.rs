//! Automatic quality controller (DECISIONS.md D17).
//!
//! There is one encode, shared by every viewer, so the only cost of an extra
//! viewer is Wi-Fi uplink. The controller picks a level from a small ladder:
//!
//! | level | mode                                        | bitrate |
//! |-------|---------------------------------------------|---------|
//! | 0     | native (≤1080p30 or ≤720p60)                | 6 Mbps  |
//! | 1     | native                                      | 4 Mbps  |
//! | 2     | 720p (60 if source is 720p60, else ≤30)     | 3 Mbps  |
//! | 3     | 720p30                                      | 2 Mbps  |
//!
//! Rules (all automatic unless an admin pins a level):
//! * **Client joins:** if `bitrate × viewers` no longer fits the uplink budget,
//!   jump straight to the best level that fits (no waiting, so we never lag first).
//! * **Sustained trouble** (any viewer lagging, or measured send rate above the
//!   budget) for `down_after` (3 s): step down one level and *learn* a lower
//!   budget from the throughput we actually achieved.
//! * **Client leaves:** re-evaluate at once; step **up** one level if the better
//!   level fits for the remaining viewers.
//! * **Stable** for `up_after` (30 s) and the better level fits: step up one level.
//! * A learned budget slowly relaxes back to the configured one so we probe
//!   upward again after Wi-Fi conditions improve.
//!
//! This module is pure logic (no I/O, time is passed in) so it is unit-tested.

use std::time::{Duration, Instant};

/// Resolution/frame rate delivered by the HDMI source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceMode {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// One rung of the ladder: what the encoder is asked to produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
}

/// Hard caps from the project brief: 1080p at most 30 fps, 720p at most 60 fps.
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

/// The ladder for this board: [`ladder`] within the board profile's limits,
/// unless the admin accepted going beyond them (`lifted`, D142 accepted risk
/// `video.board_limit`; the encoder's own 1080p limit still applies).
pub fn board_ladder(src: SourceMode, cap_1080: u32, lifted: bool) -> Vec<Level> {
    board_ladder_for(&crate::board::current().video, src, cap_1080, lifted)
}

pub fn board_ladder_for(v: &crate::board::Video, src: SourceMode, cap_1080: u32, lifted: bool) -> Vec<Level> {
    if lifted {
        return ladder(src, cap_1080);
    }
    capped(ladder(src, board_cap_1080(cap_1080, v.max_fps_1080)), v.max_bitrate_kbps, v.max_fps)
}

/// Does this board's profile limit the video at all?
pub fn board_limits(v: &crate::board::Video) -> bool {
    v.max_bitrate_kbps > 0 || v.max_fps > 0 || v.max_fps_1080 > 0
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
    pub down_after: Duration,
    pub up_after: Duration,
    /// Minimum time between two *upward* changes or periodic down-steps.
    pub min_gap: Duration,
    /// How long a learned (lower) budget is kept before relaxing upward.
    pub learn_hold: Duration,
}

impl Default for QualityConfig {
    fn default() -> Self {
        Self {
            budget_kbps: 16_000,
            headroom: 0.85,
            down_after: Duration::from_secs(3),
            up_after: Duration::from_secs(30),
            min_gap: Duration::from_secs(5),
            learn_hold: Duration::from_secs(120),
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    ViewerJoined,
    ViewerLeft,
    Congestion,
    Stable,
    Pinned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub from: usize,
    pub to: usize,
    pub reason: Reason,
}

pub struct QualityController {
    pub cfg: QualityConfig,
    ladder: Vec<Level>,
    level: usize,
    pinned: Option<usize>,
    over_since: Option<Instant>,
    stable_since: Instant,
    last_change: Instant,
    last_viewers: u32,
    learned: Option<(u32, Instant)>,
}

impl QualityController {
    pub fn new(cfg: QualityConfig, ladder: Vec<Level>, now: Instant) -> Self {
        Self { cfg, ladder, level: 0, pinned: None, over_since: None, stable_since: now, last_change: now, last_viewers: 0, learned: None }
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
    pub fn pinned(&self) -> Option<usize> {
        self.pinned
    }

    /// Replace the ladder (source mode changed). Keeps the level index.
    pub fn set_ladder(&mut self, ladder: Vec<Level>) {
        self.level = self.level.min(ladder.len() - 1);
        self.ladder = ladder;
    }

    /// Pin a level (admin), or `None` for automatic.
    pub fn pin(&mut self, level: Option<usize>) {
        self.pinned = level.map(|l| l.min(self.ladder.len() - 1));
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

    fn fits(&self, idx: usize, viewers: u32, budget: u32) -> bool {
        let need = self.ladder[idx].bitrate_kbps as u64 * viewers.max(1) as u64;
        need as f64 <= budget as f64 * self.cfg.headroom as f64
    }

    /// Best (lowest index) level that fits; the worst level if nothing fits.
    fn best_fit(&self, viewers: u32, budget: u32) -> usize {
        (0..self.ladder.len()).find(|&i| self.fits(i, viewers, budget)).unwrap_or(self.ladder.len() - 1)
    }

    fn change(&mut self, to: usize, reason: Reason, now: Instant) -> Option<Change> {
        if to == self.level {
            return None;
        }
        let c = Change { from: self.level, to, reason };
        self.level = to;
        self.last_change = now;
        self.stable_since = now;
        self.over_since = None;
        Some(c)
    }

    /// Evaluate. Call on every viewer join/leave **and** periodically (~1 s).
    pub fn evaluate(&mut self, now: Instant, s: Sample) -> Option<Change> {
        let joined = s.viewers > self.last_viewers;
        let left = s.viewers < self.last_viewers;
        self.last_viewers = s.viewers;

        if let Some((_, _)) = self.learned
            && self.effective_budget(now) >= self.cfg.budget_kbps
        {
            self.learned = None;
        }

        if let Some(p) = self.pinned {
            return self.change(p, Reason::Pinned, now);
        }
        let budget = self.effective_budget(now);
        let last = self.ladder.len() - 1;

        // 1. A viewer joined: drop immediately if we no longer fit.
        if joined {
            let fit = self.best_fit(s.viewers, budget);
            if fit > self.level {
                return self.change(fit, Reason::ViewerJoined, now);
            }
        }

        // 2. Congestion handling.
        let over = s.lagging > 0 || (s.viewers > 0 && s.sent_kbps > budget);
        if over {
            self.stable_since = now;
            let since = *self.over_since.get_or_insert(now);
            if now.duration_since(since) >= self.cfg.down_after && self.level < last {
                if s.lagging > 0 && s.sent_kbps > 500 {
                    // Learn what the link actually managed.
                    let learned = (s.sent_kbps as f32 * 0.9) as u32;
                    self.learned = Some((learned.min(budget), now));
                }
                return self.change(self.level + 1, Reason::Congestion, now);
            }
            return None;
        }
        self.over_since = None;

        if self.level == 0 {
            return None;
        }
        let better_fits = self.fits(self.level - 1, s.viewers, budget);

        // 3. A viewer left: step up one level right away if it fits.
        if left && better_fits && now.duration_since(self.last_change) >= self.cfg.min_gap {
            return self.change(self.level - 1, Reason::ViewerLeft, now);
        }

        // 4. Long-term stability: probe one level up.
        if better_fits
            && now.duration_since(self.stable_since) >= self.cfg.up_after
            && now.duration_since(self.last_change) >= self.cfg.up_after
        {
            return self.change(self.level - 1, Reason::Stable, now);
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
        let capped_z = board_ladder_for(&zero, src, 30, false);
        assert_eq!(capped_z, capped(ladder(src, board_cap_1080(30, zero.max_fps_1080)), zero.max_bitrate_kbps, zero.max_fps));
        assert!(capped_z[0].bitrate_kbps <= zero.max_bitrate_kbps);
        assert_eq!(board_ladder_for(&zero, src, 30, true), ladder(src, 30));
        assert_eq!(board_ladder_for(&zero, src, 30, true)[0].bitrate_kbps, 6000);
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
            assert_eq!(c.evaluate(at(t0, v as f32), Sample { viewers: v, lagging: 0, sent_kbps: 6000 * v }), None);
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
        let lag = Sample { viewers: 2, lagging: 1, sent_kbps: 8000 };
        assert_eq!(c.evaluate(at(t0, 1.0), lag), None);
        assert_eq!(c.evaluate(at(t0, 2.0), lag), None);
        let ch = c.evaluate(at(t0, 4.1), lag).unwrap();
        assert_eq!((ch.to, ch.reason), (1, Reason::Congestion));
        assert_eq!(c.effective_budget(at(t0, 5.0)), 7200);
        // Budget stays learned: 4 Mbps * 2 = 8 > 7.2*0.85 -> no upward probe while held
        assert_eq!(c.evaluate(at(t0, 40.0), Sample { viewers: 2, lagging: 0, sent_kbps: 7000 }), None);
        // Much later the learned budget relaxes back to the configured one.
        assert_eq!(c.effective_budget(at(t0, 4.1 + 120.0 + 600.0)), 16_000);
    }

    #[test]
    fn short_blip_does_not_change() {
        let t0 = Instant::now();
        let mut c = ctl(t0);
        c.evaluate(t0, Sample { viewers: 1, ..Default::default() });
        c.evaluate(at(t0, 1.0), Sample { viewers: 1, lagging: 1, sent_kbps: 3000 });
        assert_eq!(c.evaluate(at(t0, 2.0), Sample { viewers: 1, lagging: 0, sent_kbps: 6000 }), None);
        assert_eq!(c.evaluate(at(t0, 4.5), Sample { viewers: 1, lagging: 1, sent_kbps: 3000 }), None);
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
}
