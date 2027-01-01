//! Smooth audio over a jittery link (D134).
//!
//! Audio shares the stream's TCP connection with video, so on Wi-Fi it comes
//! in bursts: a keyframe (every second) or a retransmission holds the next
//! packets back for 100–300 ms. The player used to start playing at once,
//! output hard silence when its queue ran dry and start again with nothing
//! queued, so every hiccup clicked ("crackles"). Here:
//!
//! * [`Jitter`] waits until `target` audio is queued before playing; when the
//!   queue runs dry it fades out, raises `target` (up to 300 ms) and waits to
//!   fill again; 10 s without a dropout lowers it again (down to 40 ms, but
//!   for five minutes not to a length that ran dry before, D256).
//!   Every jump (start, dropout, a sync splice) is a 5 ms crossfade from the
//!   last sample played, never a step.
//! * [`Resampler`] keeps its position and last frame between packets, so
//!   packet boundaries leave no seam at 44.1 kHz or any other device rate,
//!   and its speed can be nudged (±0.5 %) to keep the queue near `target`
//!   instead of cutting samples out when the clocks drift.

use std::collections::VecDeque;

pub const START_MS: usize = 60;
pub const MIN_MS: usize = 40;
pub const MAX_MS: usize = 300;
/// How much `target` grows after a dropout.
pub const STEP_MS: usize = 40;
/// Crossfade length for every discontinuity.
pub const RAMP_MS: usize = 5;
/// Without a dropout for this long, `target` shrinks by `DECAY_MS`.
pub const CALM_S: usize = 10;
pub const DECAY_MS: usize = 10;
/// A queue length that ran dry is tried again only after this long without a dropout (D256).
pub const RETRY_S: usize = 300;
/// Largest speed change used to follow the queue level.
pub const MAX_SPEED_DELTA: f64 = 0.005;

fn ms_to_frames(ms: usize, rate: u32) -> usize {
    ms * rate as usize / 1000
}

/// The queue between the network and the sound card (interleaved f32).
pub struct Jitter {
    q: VecDeque<f32>,
    ch: usize,
    rate: u32,
    playing: bool,
    target: usize,
    /// `target` does not shrink below this: a shorter queue ran dry (D256).
    floor: usize,
    /// Frames played since the last dropout, or since `floor` became lower.
    steady: usize,
    hold: usize,
    last: Vec<f32>,
    ramp_from: Vec<f32>,
    ramp_left: usize,
    calm: usize,
    pub underruns: u64,
}

impl Jitter {
    pub fn new(rate: u32, ch: usize) -> Self {
        let ch = ch.max(1);
        Self {
            q: VecDeque::new(),
            ch,
            rate: rate.max(1),
            playing: false,
            target: ms_to_frames(START_MS, rate),
            floor: ms_to_frames(MIN_MS, rate),
            steady: 0,
            hold: 0,
            last: vec![0.0; ch],
            ramp_from: vec![0.0; ch],
            ramp_left: 0,
            calm: 0,
            underruns: 0,
        }
    }
    fn ramp_len(&self) -> usize {
        ms_to_frames(RAMP_MS, self.rate).max(1)
    }
    fn start_ramp(&mut self) {
        self.ramp_from.copy_from_slice(&self.last);
        self.ramp_left = self.ramp_len();
    }
    /// Frames queued.
    pub fn level(&self) -> usize {
        self.q.len() / self.ch
    }
    /// Frames until the newest queued one plays: the queue, and the silence before it.
    pub fn waiting(&self) -> usize {
        self.level() + self.hold
    }
    /// Frames the queue aims to hold.
    pub fn target(&self) -> usize {
        self.target
    }
    pub fn ms(&self, frames: usize) -> u32 {
        (frames as u64 * 1000 / self.rate as u64) as u32
    }
    /// Queue decoded frames (interleaved, `ch` channels). A queue far above
    /// its target (the link caught up after a long stall) is trimmed with a
    /// crossfade so latency stays bounded.
    pub fn push(&mut self, frames: &[f32]) {
        self.q.extend(frames.iter().copied());
        let max = (self.target + ms_to_frames(MAX_MS, self.rate)) * self.ch;
        if self.q.len() > max {
            let excess = self.q.len() - self.target * self.ch;
            let excess = excess - excess % self.ch;
            self.q.drain(..excess);
            if self.playing {
                self.start_ramp();
            }
        }
    }
    /// Skip `n` frames (audio behind the picture): a crossfaded splice.
    pub fn skip(&mut self, n: usize) {
        let k = (n * self.ch).min(self.q.len());
        self.q.drain(..k - k % self.ch);
        if self.playing {
            self.start_ramp();
        }
    }
    /// Play `n` frames of silence first (audio ahead of the picture).
    pub fn delay(&mut self, n: usize) {
        self.hold += n;
        self.start_ramp();
    }
    /// Forget everything queued (stream restarted); fades out.
    pub fn clear(&mut self) {
        self.q.clear();
        self.hold = 0;
        if self.playing {
            self.playing = false;
            self.start_ramp();
        }
    }
    /// Fill the sound card's buffer (interleaved).
    pub fn fill(&mut self, out: &mut [f32]) {
        let ch = self.ch;
        let len = self.ramp_len();
        let mut raw = vec![0f32; ch];
        for frame in out.chunks_mut(ch) {
            raw.iter_mut().for_each(|s| *s = 0.0);
            if self.hold > 0 {
                self.hold -= 1;
                if self.hold == 0 {
                    self.start_ramp();
                }
            } else {
                if !self.playing && self.level() >= self.target {
                    self.playing = true;
                    self.start_ramp();
                }
                if self.playing {
                    if self.q.len() >= ch {
                        for s in raw.iter_mut() {
                            *s = self.q.pop_front().unwrap_or(0.0);
                        }
                    } else {
                        // Ran dry: fade out, wait for more, keep more next time.
                        self.playing = false;
                        self.underruns += 1;
                        self.calm = 0;
                        // One dropout can be chance. After a second one soon, keep all of the longer queue.
                        let more = if self.underruns > 1 && self.steady < RETRY_S * self.rate as usize { STEP_MS } else { DECAY_MS };
                        self.steady = 0;
                        self.floor = (self.target + ms_to_frames(more, self.rate)).min(ms_to_frames(MAX_MS, self.rate));
                        self.target = (self.target + ms_to_frames(STEP_MS, self.rate)).min(ms_to_frames(MAX_MS, self.rate));
                        self.start_ramp();
                    }
                }
            }
            for (c, o) in frame.iter_mut().enumerate() {
                let r = raw.get(c).copied().unwrap_or(0.0);
                *o = if self.ramp_left > 0 {
                    let t = 1.0 - self.ramp_left as f32 / len as f32;
                    self.ramp_from[c] * (1.0 - t) + r * t
                } else {
                    r
                };
            }
            if self.ramp_left > 0 {
                self.ramp_left -= 1;
            }
            self.last.copy_from_slice(&frame[..ch.min(frame.len())]);
            self.steady += 1;
            if self.steady >= RETRY_S * self.rate as usize {
                self.steady = 0;
                self.floor = self.floor.saturating_sub(ms_to_frames(DECAY_MS, self.rate)).max(ms_to_frames(MIN_MS, self.rate));
            }
            self.calm += 1;
            if self.calm >= CALM_S * self.rate as usize {
                self.calm = 0;
                self.target = self.target.saturating_sub(ms_to_frames(DECAY_MS, self.rate)).max(self.floor);
            }
        }
    }
    /// Playback speed that brings the queue back to its target: above it,
    /// play slightly faster; below, slightly slower (inaudible at ±0.5 %).
    pub fn speed(&self) -> f64 {
        if !self.playing || self.target == 0 {
            return 1.0;
        }
        let err = (self.level() as f64 - self.target as f64) / self.target as f64;
        1.0 + err.clamp(-1.0, 1.0) * MAX_SPEED_DELTA
    }
}

/// 48 kHz stereo → the device's rate and channels, continuous across packets.
pub struct Resampler {
    pos: f64,
    prev: [f32; 2],
    started: bool,
}

impl Default for Resampler {
    fn default() -> Self {
        Self { pos: 0.0, prev: [0.0; 2], started: false }
    }
}

impl Resampler {
    /// Resample `n` stereo frames from `pcm` (interleaved) with `step` input
    /// frames per output frame (48000 / device rate × speed), appending
    /// `ch_out`-channel frames to `out`.
    pub fn process(&mut self, pcm: &[f32], n: usize, step: f64, ch_out: usize, out: &mut Vec<f32>) {
        if n == 0 || step <= 0.0 {
            return;
        }
        if !self.started {
            self.prev = [pcm[0], pcm[1]];
            self.started = true;
        }
        // Frame -1 is the previous packet's last frame.
        let at =
            |i: isize| -> (f32, f32) { if i < 0 { (self.prev[0], self.prev[1]) } else { (pcm[i as usize * 2], pcm[i as usize * 2 + 1]) } };
        while self.pos < (n - 1) as f64 {
            let i0 = self.pos.floor() as isize;
            let t = (self.pos - i0 as f64) as f32;
            let (l0, r0) = at(i0);
            let (l1, r1) = at(i0 + 1);
            let (l, r) = (l0 + (l1 - l0) * t, r0 + (r1 - r0) * t);
            for c in 0..ch_out.max(1) {
                out.push(match c {
                    0 => l,
                    1 => r,
                    _ => 0.0,
                });
            }
            self.pos += step;
        }
        self.pos -= n as f64;
        self.prev = [pcm[(n - 1) * 2], pcm[(n - 1) * 2 + 1]];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(frames: usize, start: usize, hz: f32, rate: f32) -> Vec<f32> {
        (start..start + frames)
            .flat_map(|i| {
                let s = (i as f32 * hz * std::f32::consts::TAU / rate).sin() * 0.5;
                [s, s]
            })
            .collect()
    }
    fn max_step(x: &[f32], ch: usize) -> f32 {
        x.chunks(ch).collect::<Vec<_>>().windows(2).map(|w| (w[1][0] - w[0][0]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn nothing_plays_until_the_target_is_queued_and_then_it_fades_in() {
        let mut j = Jitter::new(48_000, 2);
        let mut out = vec![1.0; 480 * 2];
        j.push(&sine(960, 0, 440.0, 48_000.0)); // 20 ms < 60 ms
        j.fill(&mut out);
        assert!(out.iter().all(|s| *s == 0.0), "waits for 60 ms");
        j.push(&sine(48 * 60, 960, 440.0, 48_000.0));
        let mut out = vec![0.0; 48 * 20 * 2];
        j.fill(&mut out);
        assert!(out.iter().any(|s| *s != 0.0));
        assert!(max_step(&out, 2) < 0.05, "fades in: {}", max_step(&out, 2));
    }

    #[test]
    fn a_dropout_fades_out_raises_the_target_and_never_steps() {
        let mut j = Jitter::new(48_000, 2);
        j.push(&sine(48 * 80, 0, 440.0, 48_000.0));
        let mut out = vec![0.0; 48 * 120 * 2]; // asks for more than queued
        j.fill(&mut out);
        assert_eq!(j.underruns, 1);
        assert_eq!(j.target(), 48 * (START_MS + STEP_MS));
        assert!(max_step(&out, 2) < 0.05, "no click at the dropout: {}", max_step(&out, 2));
        // Repeated dropouts stop at the most.
        for _ in 0..20 {
            j.push(&sine(j.target(), 0, 440.0, 48_000.0));
            j.fill(&mut vec![0.0; (j.target() + 4800) * 2]);
        }
        assert_eq!(j.target(), 48 * MAX_MS);
    }

    #[test]
    fn a_calm_link_lowers_the_target_again() {
        let mut j = Jitter::new(1000, 1); // 1 kHz keeps the test small
        j.target = MAX_MS;
        j.push(&vec![0.1; MAX_MS]);
        // 30 s of 20 ms packets arriving on time.
        for _ in 0..(CALM_S * 3 * 50) {
            j.push(&[0.1; 20]);
            j.fill(&mut [0.0; 20]);
        }
        assert_eq!(j.underruns, 0);
        assert!(j.target() < MAX_MS && j.target() >= MIN_MS, "{}", j.target());
    }

    #[test]
    fn sync_splices_are_crossfaded() {
        let mut j = Jitter::new(48_000, 2);
        j.push(&sine(48 * 200, 0, 440.0, 48_000.0));
        j.fill(&mut vec![0.0; 48 * 70 * 2]);
        j.skip(48 * 37 + 11); // lands mid-cycle
        let mut out = vec![0.0; 48 * 10 * 2];
        j.fill(&mut out);
        assert!(max_step(&out, 2) < 0.05, "skip: {}", max_step(&out, 2));
        j.delay(480);
        let mut out = vec![0.0; 48 * 30 * 2];
        j.fill(&mut out);
        assert!(max_step(&out, 2) < 0.05, "delay: {}", max_step(&out, 2));
    }

    #[test]
    fn packet_boundaries_leave_no_seam_at_44_1_khz() {
        let mut r = Resampler::default();
        let mut out = vec![];
        for p in 0..50 {
            r.process(&sine(960, p * 960, 440.0, 48_000.0), 960, 48_000.0 / 44_100.0, 2, &mut out);
        }
        // 50 packets of 20 ms = 1 s at 44.1 kHz, within one frame.
        assert!((out.len() / 2).abs_diff(44_100) <= 2, "{}", out.len() / 2);
        // A 440 Hz sine at 44.1 kHz never jumps more than its slope allows.
        let slope = 0.5 * 440.0 * std::f32::consts::TAU / 44_100.0;
        assert!(max_step(&out, 2) < slope * 1.1, "{} vs {slope}", max_step(&out, 2));
    }

    /// A minute of Wi-Fi-like delivery: 20 ms packets, but every second a
    /// keyframe holds the next 200 ms back and they arrive in one burst. The
    /// buffer adapts within the first seconds and then never runs dry, and
    /// the sound never jumps.
    #[test]
    fn keyframe_bursts_on_wi_fi_stop_dropping_out_after_the_first_seconds() {
        let rate = 48_000;
        let mut j = Jitter::new(rate, 2);
        let mut rs = Resampler::default();
        let mut sent = 0usize; // packets delivered
        let mut worst = 0f32;
        let mut late_underruns = 0;
        // 10 ms device callbacks; packet k is due at k*20 ms, but packets in
        // the first 200 ms of each second arrive only at 200 ms.
        for tick in 0..6000 {
            let now_ms = tick * 10;
            loop {
                let due = sent * 20;
                let in_second = due % 1000;
                let arrive = if in_second < 200 { due - in_second + 200 } else { due };
                if arrive > now_ms {
                    break;
                }
                let mut out = vec![];
                rs.process(&sine(960, sent * 960, 440.0, 48_000.0), 960, j.speed(), 2, &mut out);
                j.push(&out);
                sent += 1;
            }
            let before = j.underruns;
            let mut buf = vec![0f32; 480 * 2];
            j.fill(&mut buf);
            worst = worst.max(max_step(&buf, 2));
            if now_ms > 5_000 && j.underruns > before {
                late_underruns += 1;
            }
        }
        assert!(j.underruns <= 5, "adapts quickly: {} dropouts", j.underruns);
        assert_eq!(late_underruns, 0, "no dropouts once adapted (target {} ms)", j.ms(j.target()));
        assert!(j.ms(j.target()) <= MAX_MS as u32);
        assert!(worst < 0.07, "no clicks: {worst}");
    }

    /// Ten minutes: a packet can come `late` ms late, one time in `every` ms. Returns the dropouts
    /// of the last eight minutes, and the longest queue that the sound waited for, ms.
    fn ten_minutes(late: usize, every: usize) -> (u64, u32) {
        let mut j = Jitter::new(1000, 1); // 1 kHz keeps the test small
        let (mut sent, mut early, mut most, mut rest) = (0, 0, 0, 0.0);
        for now in (0..600_000).step_by(10) {
            loop {
                let due = sent * 20;
                let held = due % every < late;
                if (if held { due - due % every + late } else { due }) > now {
                    break;
                }
                // The player brings the queue to its target with the speed.
                rest += 20.0 / j.speed();
                j.push(&vec![0.1; rest as usize]);
                rest = rest.fract();
                sent += 1;
            }
            j.fill(&mut [0.0; 10]);
            if now == 120_000 {
                early = j.underruns;
            }
            if now > 120_000 {
                most = most.max(j.ms(j.target()));
            }
        }
        (j.underruns - early, most)
    }

    /// The queue became shorter every 10 s until it ran dry, and then again: the sound broke about
    /// once a minute on a good link (D256).
    #[test]
    fn a_queue_that_ran_dry_does_not_become_that_short_again_soon() {
        for (late, every) in [(60, 1000), (90, 7000), (150, 1000), (120, 45_000)] {
            let (dropouts, most) = ten_minutes(late, every);
            eprintln!("{late}/{every}: {dropouts} dropouts, {most} ms");
            assert!(dropouts <= 2, "{late} ms late each {every} ms: {dropouts} dropouts in 8 minutes");
            assert!(most <= late as u32 + 80, "{late} ms late each {every} ms: a queue of {most} ms is too long");
        }
        assert_eq!(ten_minutes(0, 1000), (0, MIN_MS as u32), "a calm link keeps the short queue");
    }

    #[test]
    fn the_speed_follows_the_queue_level_within_half_a_percent() {
        let mut j = Jitter::new(48_000, 2);
        j.push(&sine(48 * 200, 0, 440.0, 48_000.0));
        j.fill(&mut [0.0; 2]);
        assert!(j.speed() > 1.0 && j.speed() <= 1.0 + MAX_SPEED_DELTA);
        j.skip(48 * 170);
        assert!(j.speed() < 1.0 && j.speed() >= 1.0 - MAX_SPEED_DELTA);
    }
}
