//! The quality levels and the two streams for whole households, with a simulated clock.
//!
//! The hub, the controller and the memory of each viewer are the real ones. The network, the
//! viewers and the video program are a model: one step is one second.

use crate::hub::{DECODER_WAIT, Hub, Two, ViewerHandle};
use crate::quality::{Decoder, Level, QualityConfig, QualityController};
use crate::viewer_stream::{Facts, Follow, StreamId, Why};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tapkvm_proto::VideoConfig;

const fn level(width: u32, height: u32, fps: u32, bitrate_kbps: u32) -> Level {
    Level { width, height, fps, bitrate_kbps }
}
const P60: Level = level(1920, 1080, 60, 12_000);
const P50: Level = level(1920, 1080, 50, 10_000);
const Q60: Level = level(2560, 1440, 60, 18_000);
const LIGHT: u32 = 2000;
/// A connection that is never the limit.
const FAST: u32 = 1_000_000;

fn levels(top: Level) -> Vec<Level> {
    vec![top, level(1920, 1080, 30, 6000), level(1280, 720, 30, 3000), level(1280, 720, 30, LIGHT)]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// It plays each level.
    Pc,
    /// It plays 1080p30, and says nothing.
    Old,
    /// Home Assistant: 1080p30, and always the main stream.
    Camera,
}
use Kind::*;

struct Viewer {
    h: ViewerHandle,
    kind: Kind,
    /// What its connection carries (kbit/s).
    link: u32,
    /// Its connection was ever too slow for a stream.
    was_slow: bool,
    joined: u64,
    follow: Follow,
    need: Option<Why>,
    light: bool,
    behind: Option<Instant>,
    calm: u32,
}

struct House {
    hub: Arc<Hub>,
    q: QualityController,
    t0: Instant,
    now: u64,
    /// The encoder has room for the light stream.
    room: bool,
    recording: bool,
    /// The light stream runs.
    running: bool,
    followed: Option<Instant>,
    viewers: Vec<Viewer>,
    /// Each start of the video.
    starts: Vec<u64>,
    changes: Vec<(u64, usize, usize)>,
}

impl House {
    fn new(top: Level, budget_kbps: u32, room: bool) -> Self {
        let t0 = Instant::now();
        let q = QualityController::new(QualityConfig { budget_kbps, ..Default::default() }, levels(top), t0);
        let hub = Hub::new(None);
        let mut h = Self {
            hub,
            q,
            t0,
            now: 0,
            room,
            recording: false,
            running: false,
            followed: None,
            viewers: vec![],
            starts: vec![],
            changes: vec![],
        };
        *h.hub.pretend_now.lock().unwrap() = Some(t0);
        h.start();
        h
    }

    fn time(&self) -> Instant {
        self.t0 + Duration::from_secs(self.now)
    }

    fn join(&mut self, kind: Kind, link: u32) {
        let wait = (kind != Camera).then_some(DECODER_WAIT);
        let h = self.hub.register_as("v".into(), None, "d".into(), "x".into(), "10.0.0.1".into(), wait);
        if kind == Pc {
            self.hub.note_decoder(h.id, &Decoder::new("d", true, 3840, 2160, 60));
        }
        let (was_slow, joined, follow) = (false, self.now, Follow::default());
        self.viewers.push(Viewer { h, kind, link, was_slow, joined, follow, need: None, light: false, behind: None, calm: 0 });
    }

    fn leave(&mut self, i: usize) {
        let v = self.viewers.remove(i);
        self.hub.unregister(v.h.id);
    }

    /// As `Sup::two` in `input.rs`.
    fn two(&mut self, l: Level) -> Two {
        let now = self.time();
        if self.recording || self.hub.followed(&l) {
            self.followed = Some(now);
        }
        let ladder = self.q.ladder().to_vec();
        let helps = |m: Level| self.room && crate::pipeline::second::helps(m, crate::pipeline::second::light_of(&ladder));
        let lately = self.followed.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(10));
        Two {
            top: helps(ladder[0]),
            next: helps(ladder[1]),
            now: helps(l),
            other: self.recording,
            lately: self.running && lately,
            light_kbps: LIGHT,
            levels: ladder[..].try_into().ok(),
        }
    }

    /// The video starts with the level in use, as in the loop of `input::run`.
    fn start(&mut self) {
        let l = self.q.current();
        self.running = self.wants_light(l);
        self.hub.set_video_config(Some(VideoConfig {
            codec: "avc1.640028".into(),
            width: l.width,
            height: l.height,
            fps: l.fps,
            bitrate_kbps: l.bitrate_kbps,
            level: self.q.level() as u8,
        }));
        self.starts.push(self.now);
    }

    fn wants_light(&mut self, l: Level) -> bool {
        let two = self.two(l);
        two.now && (two.other || two.lately || self.hub.followed(&l)) && self.hub.light_needed(&l)
    }

    fn step(&mut self) {
        self.now += 1;
        let now = self.time();
        *self.hub.pretend_now.lock().unwrap() = Some(now);
        let l = self.q.current();
        self.traffic(now, l);
        for i in 0..self.viewers.len() {
            self.choose(i, now, l);
        }
        // Another level, or a start or an end of the light stream.
        for _ in 0..4 {
            let l = self.q.current();
            let two = self.two(l);
            let s = self.hub.sample_two(&self.q.ladder()[0], &l, &two, now);
            let change = self.q.evaluate(now, s);
            self.changes.extend(change.map(|c| (self.now, c.from, c.to)));
            let light = if self.running { !two.now } else { self.wants_light(l) };
            if change.is_none() && !light {
                break;
            }
            self.start();
        }
    }

    /// A viewer is behind while its stream needs more than its connection carries.
    fn traffic(&mut self, now: Instant, l: Level) {
        for v in &mut self.viewers {
            let plays = l.is_basic() || v.kind == Pc;
            let rate = if v.light { LIGHT } else { l.bitrate_kbps * u32::from(plays) };
            self.hub.add_sent(u64::from(rate.min(v.link)) * 125);
            if rate > v.link {
                (v.calm, v.was_slow) = (0, true);
                v.behind.get_or_insert(now);
                v.h.lagging.store(true, Ordering::Relaxed);
            } else {
                v.calm += 1;
                if v.calm > 2 {
                    v.behind = None;
                    v.h.lagging.store(false, Ordering::Relaxed);
                }
            }
        }
    }

    /// The stream of one viewer, as in `stream.rs`.
    fn choose(&mut self, i: usize, now: Instant, l: Level) {
        let v = &mut self.viewers[i];
        if v.kind == Camera {
            return;
        }
        let silent = !l.is_basic() && v.kind == Old && self.now - v.joined >= DECODER_WAIT.as_secs();
        let facts = Facts {
            cannot_play: silent.then_some(Why::Silent),
            behind_since: v.behind,
            tunnel: false,
            on_light: v.light,
            main_kbps: Some(l.bitrate_kbps),
            levels: self.q.bitrates(),
        };
        let (hub, q, id, was) = (&self.hub, &self.q, v.h.id, v.follow.slow_at());
        let room = || hub.may_try(id, &l, q, now);
        let need = v.follow.decide(now, &facts, room);
        if (need, v.follow.slow_at()) != (v.need, was) {
            hub.note_follow(id, need, v.follow.slow_at());
        }
        v.need = need;
        let light = match need {
            Some(why) => self.running && (v.light || why != Why::Slow || self.recording || hub.others_follow(id, &l)),
            None => false,
        };
        if light != v.light {
            (v.light, v.behind, v.calm) = (light, None, 0);
            v.h.lagging.store(false, Ordering::Relaxed);
            hub.note_stream(id, if light { StreamId::Light } else { StreamId::Main });
        }
    }

    fn run(&mut self, secs: u64) {
        (0..secs).for_each(|_| self.step());
    }

    /// The level, and who has the light stream.
    fn state(&self) -> State {
        (self.q.level(), self.viewers.iter().map(|v| v.light).collect())
    }

    fn who(&self) -> String {
        let of = |v: &Viewer| format!("{:?}/{}{}", v.kind, v.link, if v.light { " light" } else { "" });
        let last = &self.changes[self.changes.len().saturating_sub(12)..];
        let (top, budget) = (self.q.ladder()[0], self.q.cfg.budget_kbps);
        let viewers = self.viewers.iter().map(of).collect::<Vec<_>>().join(", ");
        format!(
            "{top:?}, budget {budget}, second stream {}, recording {}, at {} s: level {}, {viewers}; {last:?}",
            self.room,
            self.recording,
            self.now,
            self.q.level()
        )
    }

    /// The best state, calculated without the code of the server: from the best level down, the
    /// first one where each viewer has a stream that it can follow, and all fit the budget.
    /// `slow[i]`: the smallest bitrate that is known to be too much for viewer `i`. The server
    /// can only learn that when a viewer gets such a stream, so the calculation does the same.
    fn best(&self, mut slow: Vec<u32>) -> State {
        let budget = u64::from(self.q.cfg.budget_kbps);
        let rates: Vec<u32> = self.q.ladder().iter().map(|l| l.bitrate_kbps).collect();
        loop {
            let at = |i: usize| -> Option<State> {
                let follows = |k: usize| (i > 0 || self.viewers[k].kind == Pc) && slow[k] > rates[i];
                let light: Vec<bool> = (0..slow.len()).map(|k| !follows(k)).collect();
                let small = light.iter().filter(|l| **l).count() as u64;
                let main = light.len() as u64 - small;
                let two = self.room && rates[i] >= 2 * LIGHT && (main > 0 || self.recording);
                let camera = self.viewers.iter().zip(&light).any(|(v, l)| v.kind == Camera && *l);
                let need = main.max(1) * u64::from(rates[i]);
                let fits = need * 100 <= budget * 85 && (small == 0 || (need + small * u64::from(LIGHT)) * 100 <= budget * 90);
                ((small == 0 || (two && !camera)) && fits).then_some((i, light))
            };
            let (i, light) = (0..3).find_map(at).unwrap_or((3, vec![false; slow.len()]));
            let known = slow.clone();
            for (k, v) in self.viewers.iter().enumerate().filter(|(k, _)| !light[*k]) {
                if v.link < rates[i] {
                    slow[k] = slow[k].min(rates[i]);
                }
            }
            if slow == known {
                return (i, light);
            }
        }
    }

    /// Is this the best state for these viewers? One that depends on the past is right too: a
    /// viewer whose connection was too slow stays on the light stream while the uplink budget has
    /// no room for it on the main one. Its return would make the picture of the others smaller.
    fn is_best(&self, state: &State) -> bool {
        let none = vec![u32::MAX; self.viewers.len()];
        if self.best(none.clone()) == *state {
            return true;
        }
        let rate = self.q.ladder()[state.0].bitrate_kbps;
        let mut slow = none;
        for (k, v) in self.viewers.iter().enumerate().filter(|(k, _)| state.1[*k]) {
            if state.0 > 0 || v.kind == Pc {
                slow[k] = rate;
                let small = state.1.iter().filter(|l| **l).count() as u32;
                let main = (state.1.len() as u32 - small + 1) * rate;
                let budget = self.q.cfg.budget_kbps;
                let full = main * 100 > budget * 85 || (small > 1 && (main + (small - 1) * LIGHT) * 100 > budget * 90);
                if v.link >= rate && !(v.was_slow && full) {
                    return false;
                }
            }
        }
        self.best(slow) == *state
    }
}

type State = (usize, Vec<bool>);

/// A slow old app uses the light stream next to 1080p60. A visit of Home Assistant, or of a
/// second PC, brings all to a smaller level, where there is no light stream and the old app is
/// too slow. After the visit, 1080p60 comes back.
#[test]
fn a_visit_does_not_leave_a_small_picture_behind() {
    for budget in [16_000, 18_000, 22_000] {
        for link in [2500, 3500, 5000] {
            for (visitor, stays) in [(Camera, 30), (Pc, 60)] {
                let mut h = House::new(P60, budget, true);
                h.join(Pc, FAST);
                h.join(Old, link);
                h.run(100);
                assert_eq!(h.state(), (0, vec![false, true]), "{}", h.who());
                h.join(visitor, FAST);
                h.run(stays);
                h.leave(2);
                h.run(180);
                assert_eq!(h.state(), (0, vec![false, true]), "{visitor:?}: {}", h.who());
                let before = h.starts.len();
                h.run(7200);
                assert_eq!(h.starts.len(), before, "{visitor:?}: {}", h.who());
            }
        }
    }
}

/// A PC that is too slow only for 1080p60 gets 1080p30, and not the light stream, also if the
/// other viewer cannot play more than 1080p30.
#[test]
fn a_viewer_that_is_too_slow_for_the_best_level_gets_the_next_one() {
    for budget in [16_000, 30_000, 100_000] {
        for room in [true, false] {
            let mut h = House::new(P60, budget, room);
            h.join(Pc, 8000);
            h.join(Old, FAST);
            h.run(3600);
            let (mut good, starts) = (0, h.starts.len());
            for _ in 0..3600 {
                h.step();
                good += u32::from(h.state() == (1, vec![false, false]));
            }
            assert!(good >= 3500, "1080p30 for both, {good} s of an hour: {}", h.who());
            assert!(h.starts.len() - starts <= 14, "{} starts: {}", h.starts.len() - starts, h.who());
        }
    }
}

/// Random households: viewers that come and go, with connections that are fast, slow or change.
/// Then nothing happens for some hours. Each viewer has the best stream that it can have,
/// whatever was before, and the video does not start again and again.
#[test]
fn after_a_quiet_time_each_viewer_has_the_best_stream() {
    let rounds = std::env::var("TAPKVM_HOUSEHOLDS").ok().and_then(|n| n.parse().ok()).unwrap_or(120);
    let mut x: u64 = 0x5851_F42D_4C95_7F2D;
    let mut r = |n: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 11) % n
    };
    let mut bad = vec![];
    for round in 0..rounds {
        let top = [P60, P50, Q60][r(3) as usize];
        let budget = [8000, 16_000, 18_000, 20_000, 22_000, 25_000, 30_000, 40_000, 100_000][r(9) as usize];
        let mut h = House::new(top, budget, r(4) > 0);
        // No viewer is slow in each third household.
        let slow = round % 3 > 0;
        for _ in 0..12 {
            for _ in 0..1 + r(3) {
                let link = if slow && r(3) == 0 { [1500, 2500, 3500, 5000, 8000, 11_000][r(6) as usize] } else { FAST };
                match r(7) {
                    6 => h.recording = !h.recording,
                    0..=2 if h.viewers.len() < 6 => h.join([Pc, Pc, Old, Old, Camera][r(5) as usize], link),
                    3 if !h.viewers.is_empty() => h.leave(r(h.viewers.len() as u64) as usize),
                    4 | 5 if !h.viewers.is_empty() => {
                        let i = r(h.viewers.len() as u64) as usize;
                        h.viewers[i].link = link;
                    }
                    _ => {}
                }
            }
            h.run([1, 4, 15, 70, 300][r(5) as usize]);
        }
        h.recording = r(5) == 0;
        if h.viewers.iter().all(|v| v.kind != Pc) {
            h.join(Pc, FAST);
        }
        h.run(3600);
        let (mut good, starts) = (0, h.starts.len());
        for _ in 0..3600 {
            h.step();
            good += u32::from(h.is_best(&h.state()));
        }
        // A slow viewer tries a better stream at most each 10 minutes.
        let slow = h.viewers.iter().filter(|v| v.link < top.bitrate_kbps).count();
        let (starts, most) = (h.starts.len() - starts, 14 * slow);
        if starts > most || good < if slow > 0 { 3300 } else { 3600 } {
            let want = h.best(vec![u32::MAX; h.viewers.len()]);
            bad.push(format!("round {round}: {good} s right, {starts} starts, best {want:?}: {}", h.who()));
        }
    }
    assert!(bad.is_empty(), "{} of {rounds} households:\n{}", bad.len(), bad[..bad.len().min(12)].join("\n"));
}
