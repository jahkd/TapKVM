//! What a viewer tells the box about its stream: numbers only, each ten seconds, and only with the
//! consent of the person at the device (D262). The apps share the counting.

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// The time of one report.
pub const EACH: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamReport {
    /// The time that the numbers are for.
    pub seconds: f32,
    pub kbps: u32,
    /// Pictures that came, that showed, and that the app left out because it was behind.
    pub received: u32,
    pub shown: u32,
    pub dropped: u32,
    /// Pictures that the decoder refused.
    pub errors: u32,
    /// From a packet to its picture, in the mean. 0: not known.
    pub decode_ms: f32,
    pub width: u32,
    pub height: u32,
    /// The longest time without a packet of the video.
    pub longest_gap_ms: u32,
    /// How often the sound stopped because nothing was there to play.
    pub sound_gaps: u32,
    pub sound_buffer_ms: u32,
}

/// The counters of an app. They only go up while a connection lasts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    pub bytes: u64,
    pub received: u64,
    pub shown: u64,
    pub dropped: u64,
    pub errors: u64,
    pub sound_gaps: u64,
}

/// Makes the reports of one connection.
#[derive(Debug, Default)]
pub struct Meter {
    from: Option<(Instant, Counters)>,
    last_packet: Option<Instant>,
    longest: Duration,
}

impl Meter {
    /// A packet of the video came.
    pub fn packet(&mut self, now: Instant) {
        if let Some(t) = self.last_packet.replace(now) {
            self.longest = self.longest.max(now.saturating_duration_since(t));
        }
    }

    /// The report that is due, if the person allows it. `c`: the counters now. The caller adds
    /// the size, the decoding time and the buffer. A time before the consent is in no report.
    pub fn report(&mut self, now: Instant, share: bool, c: Counters) -> Option<StreamReport> {
        if !share {
            (self.from, self.longest) = (None, Duration::ZERO);
            return None;
        }
        let Some((t, was)) = self.from else {
            (self.from, self.longest) = (Some((now, c)), Duration::ZERO);
            return None;
        };
        let time = now.saturating_duration_since(t);
        if time < EACH {
            return None;
        }
        // Nothing came until now: this gap has no end yet.
        let open = self.last_packet.map_or(time, |p| now.saturating_duration_since(p)).min(time);
        let gap = self.longest.max(open);
        (self.from, self.longest) = (Some((now, c)), Duration::ZERO);
        let n = |now: u64, was: u64| now.saturating_sub(was).min(u32::MAX.into()) as u32;
        let seconds = time.as_secs_f32();
        Some(StreamReport {
            seconds,
            kbps: (c.bytes.saturating_sub(was.bytes) as f32 * 8.0 / 1000.0 / seconds) as u32,
            received: n(c.received, was.received),
            shown: n(c.shown, was.shown),
            dropped: n(c.dropped, was.dropped),
            errors: n(c.errors, was.errors),
            sound_gaps: n(c.sound_gaps, was.sound_gaps),
            longest_gap_ms: gap.as_millis().min(u32::MAX.into()) as u32,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_has_the_numbers_of_its_ten_seconds_only() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let c = |n: u64| Counters { bytes: n * 10_000, received: n, shown: n, dropped: n / 10, errors: 0, sound_gaps: 2 };
        let mut m = Meter::default();
        m.packet(at(0));
        m.packet(at(3000)); // before the consent
        assert_eq!(m.report(at(3000), false, c(100)), None);
        assert_eq!(m.report(at(3000), true, c(100)), None, "the start");
        for i in 1..=50 {
            m.packet(at(3000 + i * 100));
            assert_eq!(m.report(at(3000 + i * 100), true, c(100 + i)), None);
        }
        m.packet(at(8700));
        m.packet(at(12_990));
        let r = m.report(at(13_000), true, c(400)).unwrap();
        assert_eq!((r.seconds, r.received, r.shown, r.dropped, r.sound_gaps), (10.0, 300, 300, 30, 0));
        assert_eq!((r.kbps, r.longest_gap_ms), (2400, 4290));
        assert_eq!(m.report(at(13_001), true, c(400)), None, "one each ten seconds");
        let r = m.report(at(23_000), true, c(400)).unwrap();
        assert_eq!((r.kbps, r.received, r.longest_gap_ms), (0, 0, 10_000), "nothing came");
        assert_eq!(m.report(at(40_000), false, c(900)), None);
        assert_eq!(m.report(at(50_000), true, c(950)), None, "after a pause it starts again");
    }

    /// A phone that connects again can start its counters at 0.
    #[test]
    fn counters_that_start_again_give_no_wild_numbers() {
        let t = Instant::now();
        let mut m = Meter::default();
        m.report(t, true, Counters { bytes: 9_000, received: 900, ..Default::default() });
        let r = m.report(t + EACH, true, Counters { bytes: 10, received: 1, ..Default::default() }).unwrap();
        assert_eq!((r.kbps, r.received), (0, 0));
    }
}
