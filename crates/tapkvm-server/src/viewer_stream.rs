//! Which of the two streams a viewer gets: the main one, or the light one (720p30).
//!
//! The light stream is for a viewer that
//! * cannot play the main stream (`decoder_info`), or did not say that it can, or
//! * is behind for [`SLOW_FOR`]. Through the Cloudflare tunnel at once: each byte of that
//!   way costs more time, and a short delay there seldom goes away by itself.
//!
//! One rule keeps the memory of a slow connection: the server notes the smallest bitrate of the
//! main stream that was too much for the viewer ([`Limit`]). A smaller main stream is right for
//! it, so it gets that one at once. The levels use the same number (`quality.rs`), but not the one
//! of a short delay: that is only a reason for the light stream.
//!
//! After a stable time, the viewer may try the next better level. When that was too early, the
//! next wait is twice as long, so a weak link does not change the stream again and again. After a
//! try that did not fail, the next level needs only the short wait. A viewer that was slow also
//! waits until the uplink has room for it, so it lowers the picture of nobody.
//!
//! This module is pure logic (no I/O, time is passed in). `stream.rs` does the change, and
//! `hub.rs` keeps the memory of a viewer that always gets the main stream.

use crate::quality::LEVELS;
use serde::Serialize;
use std::time::{Duration, Instant};

/// A viewer that is behind for this long gets the light stream.
pub const SLOW_FOR: Duration = Duration::from_secs(3);
/// Back to the main stream after this, when the decoder was the reason.
const WAIT_DECODER: Duration = Duration::from_secs(5);
/// Back to the main stream after this, when the network was the reason.
const WAIT_SLOW: Duration = Duration::from_secs(30);
/// The longest wait.
const WAIT_MAX: Duration = Duration::from_secs(600);
/// This long on the main stream with no trouble: the next wait is the short one again.
const GOOD_FOR: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamId {
    #[default]
    Main,
    Light,
}

/// Why a viewer needs the light stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Why {
    /// It said that it cannot play the main stream.
    Decoder,
    /// It did not say what it can play.
    Silent,
    /// Its connection is too slow for the main stream.
    Slow,
}

/// The bitrates of the main stream that are too much for the connection of a viewer: each
/// number is the smallest one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Limit {
    /// It was behind for [`SLOW_FOR`]. The level respects this one.
    pub slow: Option<u32>,
    /// Through the tunnel, for the first delay. It only selects the light stream.
    pub late: Option<u32>,
}

impl Limit {
    pub fn lowest(&self) -> Option<u32> {
        self.slow.into_iter().chain(self.late).min()
    }

    /// The limit for a try of the next better level.
    pub fn raised(&self, levels: [u32; LEVELS]) -> Self {
        let Some(k) = self.lowest() else { return *self };
        let next = levels.into_iter().filter(|l| *l > k).min();
        Self { slow: if self.slow == Some(k) { next } else { self.slow }, late: None }
    }
}

/// What `stream.rs` knows about its viewer now.
#[derive(Debug, Clone, Copy, Default)]
pub struct Facts {
    /// It cannot play the main stream that runs now.
    pub cannot_play: Option<Why>,
    /// Since when it is behind.
    pub behind_since: Option<Instant>,
    pub tunnel: bool,
    /// It has the light stream, so a delay says nothing about the main one.
    pub on_light: bool,
    /// There can be a light stream for it next to the main one ([`crate::hub::Hub::light_helps`]).
    pub light: bool,
    /// The bitrate of the main stream. `None`: it starts now.
    pub main_kbps: Option<u32>,
    /// The bitrates of the levels.
    pub levels: [u32; LEVELS],
}

/// One reason, and the memory of it.
#[derive(Debug, Default)]
struct Trouble {
    /// When it was last there.
    last: Option<Instant>,
    /// When the viewer last tried more after it.
    tried: Option<Instant>,
    /// How long there must be no trouble before that.
    wait: Duration,
}

impl Trouble {
    /// The trouble is there now. `new`: this is not only the rest of an earlier one.
    fn note(&mut self, now: Instant, new: bool, first: Duration) {
        if new {
            self.wait = match self.tried.take().map(|t| now.saturating_duration_since(t) < GOOD_FOR) {
                Some(true) => (self.wait * 2).min(WAIT_MAX),
                Some(false) => first,
                None => self.wait.max(first),
            };
        }
        self.last = Some(now);
    }

    /// It is away for long enough. The long wait is only for what failed: a try that did not
    /// fail needs [`WAIT_SLOW`] at most.
    fn over(&self, now: Instant) -> bool {
        let wait = if self.tried.is_some() { self.wait.min(WAIT_SLOW) } else { self.wait };
        self.last.is_some_and(|t| now.saturating_duration_since(t) >= wait)
    }

    /// The last try was good for long enough.
    fn good(&self, now: Instant) -> bool {
        self.tried.is_some_and(|t| now.saturating_duration_since(t) >= GOOD_FOR)
    }
}

/// The memory of one viewer.
#[derive(Debug, Default)]
pub struct Follow {
    /// It cannot play the main stream, and why.
    decoder: Trouble,
    why: Option<Why>,
    /// Its connection was slow.
    slow: Trouble,
    limit: Limit,
    /// The main stream, and since when it runs with this bitrate.
    main: Option<(u32, Instant)>,
}

impl Follow {
    /// `Some`: this viewer needs the light stream. `room`: may a viewer that was slow try
    /// the next better level now, without a smaller picture for the others?
    pub fn decide(&mut self, now: Instant, f: &Facts, room: impl FnOnce() -> bool) -> Option<Why> {
        let kbps = f.main_kbps.or(self.main.map(|m| m.0)).unwrap_or(0);
        let before = self.main;
        let since = self.main.filter(|m| m.0 == kbps).get_or_insert((kbps, now)).1;
        self.main = Some((kbps, since));

        if let Some(why) = f.cannot_play {
            self.decoder.note(now, self.why.is_none(), WAIT_DECODER);
            self.why = Some(why);
        } else if before.is_some_and(|m| m.0 != kbps) {
            // Another main stream, which it can play. Only one that changes its mind waits.
            self.why = None;
        } else if self.decoder.over(now) && self.why.take().is_some() {
            self.decoder.tried = Some(now);
        }

        // Without a light stream, a short delay says nothing.
        if !f.light && self.limit.late.take().is_some() {
            self.slow.tried = Some(now);
        }
        // A delay of the light stream says nothing about the main one, and one from before this
        // main stream is not its fault.
        let behind = f.behind_since.filter(|_| !f.on_light);
        let new = |t: Instant| before.is_none() || t >= since;
        let slow = behind.is_some_and(|t| now.saturating_duration_since(if new(t) { t } else { since }) >= SLOW_FOR);
        let late = f.tunnel && f.light && behind.is_some_and(new);
        let lower = self.limit.lowest().is_none_or(|k| kbps < k);
        if (slow || late) && (lower || self.slow.tried.is_some()) {
            self.slow.note(now, true, WAIT_SLOW);
        }
        if slow {
            self.limit.slow = Some(self.limit.slow.map_or(kbps, |k| k.min(kbps)));
            self.limit.late = self.limit.late.filter(|k| *k < kbps);
        } else if late && lower {
            self.limit.late = Some(kbps);
        }
        if self.limit.lowest().is_some() {
            if f.behind_since.is_some() || f.cannot_play.is_some() {
                self.slow.last = Some(now);
            } else if self.slow.over(now) && room() {
                if self.slow.good(now) {
                    self.slow.wait = WAIT_SLOW;
                }
                self.limit = self.limit.raised(f.levels);
                (self.slow.tried, self.slow.last) = (Some(now), Some(now));
            }
        }
        self.why.or(self.limit.lowest().filter(|k| kbps >= *k).map(|_| Why::Slow))
    }

    pub fn limit(&self) -> Limit {
        self.limit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct T(Instant, Follow);
    impl T {
        fn new() -> Self {
            Self(Instant::now(), Follow::default())
        }
        fn at(&self, s: f64) -> Instant {
            self.0 + Duration::from_secs_f64(s)
        }
        fn slow(&mut self, now: f64, since: f64, tunnel: bool) -> Option<Why> {
            let f = Facts { behind_since: Some(self.at(since)), tunnel, light: tunnel, ..Default::default() };
            self.1.decide(self.at(now), &f, || true)
        }
        fn fine(&mut self, now: f64) -> Option<Why> {
            self.1.decide(self.at(now), &Facts::default(), || true)
        }
        fn cannot(&mut self, now: f64, why: Why) -> Option<Why> {
            self.1.decide(self.at(now), &Facts { cannot_play: Some(why), ..Default::default() }, || true)
        }
        /// The second in which it goes back, when nothing happens from `from` on.
        fn back_after(&mut self, from: u32) -> u32 {
            (1..4000).find(|s| self.fine(f64::from(from + s)).is_none()).unwrap()
        }
    }

    #[test]
    fn a_viewer_that_is_behind_for_three_seconds_gets_the_light_stream() {
        let mut t = T::new();
        assert_eq!(t.fine(0.0), None);
        assert_eq!(t.slow(12.9, 10.0, false), None);
        assert_eq!(t.slow(13.0, 10.0, false), Some(Why::Slow));
        assert_eq!(t.fine(14.0), Some(Why::Slow), "it stays for a while");
    }

    #[test]
    fn a_short_delay_is_no_reason() {
        let mut t = T::new();
        assert_eq!(t.slow(12.0, 10.0, false), None);
        assert_eq!(t.fine(12.5), None);
        assert_eq!(t.slow(13.5, 12.6, false), None, "the time starts again");
    }

    #[test]
    fn through_the_tunnel_at_once() {
        let mut t = T::new();
        assert_eq!(t.slow(10.0, 10.0, true), Some(Why::Slow));
    }

    /// Only the tunnel moves a viewer at once. On the local network, a short delay is
    /// no reason, also when there is a light stream.
    #[test]
    fn on_the_local_network_a_light_stream_changes_nothing_for_a_short_delay() {
        let mut t = T::new();
        let f =
            |t: &T, tunnel| Facts { behind_since: Some(t.at(10.0)), light: true, tunnel, main_kbps: Some(12_000), ..Default::default() };
        let (near, far) = (f(&t, false), f(&t, true));
        // It watches the main stream for some time before the delay.
        let fine = Facts { behind_since: None, ..f(&t, false) };
        assert_eq!(t.1.decide(t.at(0.0), &fine, || true), None);
        assert_eq!((t.1.decide(t.at(12.9), &near, || true), t.1.limit()), (None, Limit::default()));
        assert_eq!(t.1.decide(t.at(12.9), &far, || true), Some(Why::Slow));
    }

    #[test]
    fn a_viewer_that_cannot_play_it_goes_back_soon_after_it_can() {
        for why in [Why::Decoder, Why::Silent] {
            let mut t = T::new();
            assert_eq!(t.cannot(0.0, why), Some(why));
            assert_eq!(t.cannot(1000.0, why), Some(why), "for as long as it cannot");
            assert_eq!(t.back_after(1000), 5);
        }
    }

    #[test]
    fn the_wait_grows_with_each_try_that_fails_and_is_short_again_after_a_good_time() {
        let mut t = T::new();
        let mut now = 100;
        for want in [30, 60, 120, 240, 480, 600, 600] {
            assert_eq!(t.slow(f64::from(now), f64::from(now) - 3.0, false), Some(Why::Slow));
            assert_eq!(t.back_after(now), want);
            now += want + 20;
        }
        // 20 s on the main stream were not enough, five minutes are.
        t.fine(f64::from(now));
        now += 300;
        assert_eq!(t.slow(f64::from(now), f64::from(now) - 3.0, false), Some(Why::Slow));
        assert_eq!(t.back_after(now), 30);
    }

    /// Trouble on the light stream too: the link is still bad, so the wait starts again.
    #[test]
    fn no_way_back_while_the_link_is_bad() {
        let mut t = T::new();
        t.slow(10.0, 7.0, false);
        assert_eq!(t.slow(35.0, 34.0, false), Some(Why::Slow));
        assert_eq!(t.fine(41.0), Some(Why::Slow));
        assert_eq!(t.back_after(41), 24, "30 s after the last trouble");
    }

    /// A viewer that changes its mind all the time gets the same growing waits.
    #[test]
    fn a_viewer_that_changes_its_mind_waits_longer() {
        let mut t = T::new();
        let mut now = 0;
        for want in [5, 10, 20, 40, 80, 160, 320, 600, 600] {
            assert_eq!(t.cannot(f64::from(now), Why::Decoder), Some(Why::Decoder));
            assert_eq!(t.back_after(now), want);
            now += want + 1;
        }
    }

    /// After its wait, a slow viewer stays until there is room for it. It is not asked before,
    /// and a viewer whose decoder was the reason does not wait for room.
    #[test]
    fn a_slow_viewer_waits_for_room() {
        let mut t = T::new();
        let full = |t: &mut T, now: f64| t.1.decide(t.at(now), &Facts::default(), || false);
        t.slow(10.0, 7.0, false);
        assert_eq!(t.1.decide(t.at(39.0), &Facts::default(), || panic!("too early")), Some(Why::Slow));
        for s in [40.0, 41.0, 5000.0] {
            assert_eq!(full(&mut t, s), Some(Why::Slow));
        }
        assert_eq!(t.fine(5000.5), None, "at once when there is room");
        // That was no try that failed: the next wait counts from the way back.
        assert_eq!(t.slow(5010.0, 5007.0, false), Some(Why::Slow));
        assert_eq!(t.back_after(5010), 60);
        t.cannot(6000.0, Why::Decoder);
        assert_eq!(full(&mut t, 7000.0), None);
    }

    /// Too slow for 12 Mbit/s says nothing about 6 Mbit/s. And a delay from before the change is
    /// not the fault of the new stream.
    #[test]
    fn a_smaller_main_stream_is_right_for_a_slow_viewer_at_once() {
        const LEVELS: [u32; 4] = [12_000, 6000, 3000, 2000];
        for tunnel in [false, true] {
            let mut t = T::new();
            let mut see = |now: f64, main_kbps: u32, behind: Option<f64>| {
                let behind_since = behind.map(|b| t.at(b));
                let f = Facts { main_kbps: Some(main_kbps), levels: LEVELS, behind_since, tunnel, light: tunnel, ..Default::default() };
                let at = t.at(now);
                (t.1.decide(at, &f, || true), t.1.limit().slow)
            };
            assert_eq!(see(0.0, 12_000, None), (None, None));
            assert_eq!(see(13.0, 12_000, Some(10.0)), (Some(Why::Slow), Some(12_000)));
            assert_eq!(see(13.5, 6000, Some(10.0)), (None, Some(12_000)));
            assert_eq!(see(16.4, 6000, Some(10.0)), (None, Some(12_000)), "2.9 s with the new stream");
            assert_eq!(see(16.5, 6000, Some(10.0)), (Some(Why::Slow), Some(6000)));
            assert_eq!(see(17.0, 3000, None), (None, Some(6000)));
            // Then it tries one level more at a time.
            assert_eq!(see(46.4, 3000, None), (None, Some(6000)));
            assert_eq!(see(46.5, 3000, None), (None, Some(12_000)));
            assert_eq!(see(47.0, 6000, None), (None, Some(12_000)));
            assert_eq!(see(60.0, 6000, Some(57.0)), (Some(Why::Slow), Some(6000)), "that try failed");
            assert_eq!(see(119.9, 3000, None), (None, Some(6000)), "60 s now");
            assert_eq!(see(120.0, 3000, None), (None, Some(12_000)));
            assert_eq!(see(180.0, 6000, None), (None, None));
        }
    }

    /// The first delay through the tunnel is only a reason for the light stream, and only while
    /// there is one. The level hears of it after three seconds.
    #[test]
    fn a_short_delay_through_the_tunnel_says_nothing_about_the_level() {
        let mut t = T::new();
        let mut see = |now: f64, light: bool, behind: Option<f64>| {
            let behind_since = behind.map(|b| t.at(b));
            let f = Facts {
                main_kbps: Some(6000),
                levels: [12_000, 6000, 3000, 2000],
                behind_since,
                tunnel: true,
                light,
                ..Default::default()
            };
            let at = t.at(now);
            (t.1.decide(at, &f, || true), t.1.limit())
        };
        let limit = |slow, late| Limit { slow, late };
        assert_eq!(see(1.0, false, Some(0.5)), (None, limit(None, None)));
        assert_eq!(see(10.0, true, Some(9.5)), (Some(Why::Slow), limit(None, Some(6000))));
        assert_eq!(see(11.0, false, None), (None, limit(None, None)), "the other viewer left");
        assert_eq!(see(20.0, true, Some(19.5)), (Some(Why::Slow), limit(None, Some(6000))));
        assert_eq!(see(22.5, true, Some(19.5)), (Some(Why::Slow), limit(Some(6000), None)), "three seconds");
        assert_eq!(see(23.0, false, None), (Some(Why::Slow), limit(Some(6000), None)));
    }

    /// The long wait is for the bitrate that failed. After a try that did not fail, the next one
    /// comes soon.
    #[test]
    fn the_next_level_after_a_good_try_needs_the_short_wait() {
        let mut t = T::new();
        let mut now = 0.0;
        let mut see = |now: f64, main_kbps: u32, slow: bool| {
            let behind_since = slow.then(|| t.at(now - 3.0));
            let f = Facts { main_kbps: Some(main_kbps), levels: [12_000, 6000, 3000, 2000], behind_since, ..Default::default() };
            let at = t.at(now);
            t.1.decide(at, &f, || true);
            t.1.limit().slow
        };
        for wait in [30.0, 60.0, 120.0, 240.0, 480.0, 600.0, 600.0] {
            see(now + 10.0, 3000, false);
            now += 20.0;
            assert_eq!(see(now, 3000, true), Some(3000));
            assert_eq!(see(now + wait - 1.0, 2000, false), Some(3000), "{wait}");
            now += wait;
            assert_eq!(see(now, 2000, false), Some(6000), "{wait}");
        }
        assert_eq!(see(now + 29.0, 3000, false), Some(6000));
        assert_eq!(see(now + 30.0, 3000, false), Some(12_000));
        assert_eq!(see(now + 60.0, 6000, false), None);
    }

    /// A delay of the light stream is no measurement of the main one.
    #[test]
    fn a_delay_on_the_light_stream_makes_no_new_limit() {
        let mut t = T::new();
        let f = Facts { behind_since: Some(t.at(0.0)), on_light: true, main_kbps: Some(12_000), ..Default::default() };
        assert_eq!((t.1.decide(t.at(9.0), &f, || true), t.1.limit()), (None, Limit::default()));
    }

    /// The first reason that is there counts: a viewer that is slow and cannot play it.
    #[test]
    fn the_longer_wait_of_two_reasons_counts() {
        let mut t = T::new();
        t.slow(10.0, 7.0, false);
        assert_eq!(t.cannot(11.0, Why::Decoder), Some(Why::Decoder));
        assert_eq!(t.back_after(11), 30);
    }
}
