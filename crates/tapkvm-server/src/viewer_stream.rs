//! Which of the two streams a viewer gets: the main one, or the light one (720p30).
//!
//! The light stream is for a viewer that
//! * cannot play the main stream (`decoder_info`), or did not say that it can, or
//! * is behind for [`SLOW_FOR`]. Through the Cloudflare tunnel at once: each byte of that
//!   way costs more time, and a short delay there seldom goes away by itself.
//!
//! It goes back to the main stream after a stable time. When that was too early, the next
//! wait is twice as long, so a weak link does not change the stream again and again. One that
//! was slow also waits until the uplink has room for it, so it lowers the picture of nobody.
//!
//! This module is pure logic (no I/O, time is passed in). `stream.rs` does the change.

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

/// What `stream.rs` knows about its viewer now.
#[derive(Debug, Clone, Copy, Default)]
pub struct Facts {
    /// It cannot play the main stream that runs now.
    pub cannot_play: Option<Why>,
    /// Since when it is behind.
    pub behind_since: Option<Instant>,
    pub tunnel: bool,
}

/// The memory of one viewer.
#[derive(Debug, Default)]
pub struct Follow {
    /// It needs the light stream, and when it last had trouble.
    need: Option<(Why, Instant)>,
    /// When it last went back to the main stream.
    back: Option<Instant>,
    /// How long it must have no trouble before it goes back.
    wait: Duration,
}

impl Follow {
    /// `Some`: this viewer needs the light stream. `room`: may a viewer that was slow go back
    /// to the main stream now, without a smaller picture for the others?
    pub fn decide(&mut self, now: Instant, f: &Facts, room: impl FnOnce() -> bool) -> Option<Why> {
        let slow_for = if f.tunnel { Duration::ZERO } else { SLOW_FOR };
        let slow = f.behind_since.is_some_and(|t| now.saturating_duration_since(t) >= slow_for);
        if let Some(why) = f.cannot_play.or(slow.then_some(Why::Slow)) {
            if self.need.is_none() {
                let soon = self.back.is_some_and(|t| now.saturating_duration_since(t) < GOOD_FOR);
                self.wait = if soon { (self.wait * 2).min(WAIT_MAX) } else { Duration::ZERO };
            }
            self.wait = self.wait.max(if why == Why::Slow { WAIT_SLOW } else { WAIT_DECODER });
            self.need = Some((why, now));
            return Some(why);
        }
        let (why, trouble) = self.need.as_mut()?;
        if f.behind_since.is_some() {
            *trouble = now;
        }
        if now.saturating_duration_since(*trouble) >= self.wait && (*why != Why::Slow || room()) {
            (self.need, self.back) = (None, Some(now));
            return None;
        }
        Some(*why)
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
            let f = Facts { behind_since: Some(self.at(since)), tunnel, ..Default::default() };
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

    /// The first reason that is there counts: a viewer that is slow and cannot play it.
    #[test]
    fn the_longer_wait_of_two_reasons_counts() {
        let mut t = T::new();
        t.slow(10.0, 7.0, false);
        assert_eq!(t.cannot(11.0, Why::Decoder), Some(Why::Decoder));
        assert_eq!(t.back_after(11), 30);
    }
}
