//! The stream reports of a viewer: checks each one, keeps the last ten minutes and says what is
//! wrong with the stream (D262).
//!
//! A viewer can send anything. So a report has only numbers, the box accepts few of them, and it
//! compares them with what it sent to this viewer. They are for a person to read: no stream, no
//! quality level and no permission depends on them.

use serde::Serialize;
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use tapkvm_proto::StreamReport;

/// The apps send one each 10 seconds. What comes faster does not count.
const LEAST: Duration = Duration::from_secs(8);
const KEEP: usize = 60;
/// The findings are about the last minute.
const LOOK_AT: usize = 6;

/// One report that passed the checks.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Snapshot {
    /// When it came, ms since 1970.
    pub at: i64,
    #[serde(flatten)]
    pub report: StreamReport,
    /// What the box sent to this viewer in that time.
    pub sent_kbps: u32,
    /// The viewer decoded with its video hardware.
    pub hardware: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// `ok` or `warn`.
    pub level: &'static str,
    pub text: String,
}

#[derive(Debug)]
pub struct Reports {
    list: VecDeque<Snapshot>,
    /// Reports with numbers that cannot be.
    refused: u32,
    last: Instant,
    sent: u64,
}

impl Reports {
    /// For a viewer that got `sent` bytes up to now.
    pub fn new(now: Instant, sent: u64) -> Self {
        Self { list: VecDeque::new(), refused: 0, last: now, sent }
    }

    /// Check and keep a report. `sent`: the bytes that the box sent to this viewer since the start.
    pub fn add(&mut self, r: &StreamReport, now: Instant, at: i64, sent: u64, hardware: bool) -> bool {
        let time = now.saturating_duration_since(self.last);
        if time < LEAST {
            return false;
        }
        let bytes = sent.saturating_sub(self.sent);
        (self.last, self.sent) = (now, sent);
        if !possible(r, bytes) {
            self.refused = self.refused.saturating_add(1);
            return false;
        }
        if self.list.len() == KEEP {
            self.list.pop_front();
        }
        let sent_kbps = (bytes as f64 * 8.0 / 1000.0 / time.as_secs_f64()).min(u32::MAX.into()) as u32;
        self.list.push_back(Snapshot { at, report: *r, sent_kbps, hardware });
        true
    }

    /// What the last minute says, the worst first. One line if all is well.
    pub fn findings(&self) -> Vec<Finding> {
        let last: Vec<&Snapshot> = self.list.iter().rev().take(LOOK_AT).collect();
        let mut out = vec![];
        let mut warn = |text: String| out.push(Finding { level: "warn", text });
        if self.refused > 0 {
            warn(format!("{} reports had numbers that cannot be right. Do not trust this viewer's report.", self.refused));
        }
        let Some(newest) = last.first() else {
            return out;
        };
        let sum = |f: fn(&StreamReport) -> u32| last.iter().map(|s| u64::from(f(&s.report))).sum::<u64>();
        let seconds: f32 = last.iter().map(|s| s.report.seconds).sum();
        let (received, shown, dropped) = (sum(|r| r.received), sum(|r| r.shown), sum(|r| r.dropped));
        if received == 0 {
            warn("No pictures came in the last minute. Look at the HDMI input and at the network.".into());
        } else if shown == 0 {
            warn("Pictures came, but the device showed none. Try software decoding in the app.".into());
        }
        let gap = last.iter().map(|s| s.report.longest_gap_ms).max().unwrap_or(0);
        if received > 0 && gap >= 1000 {
            warn(format!("The video stopped for {:.1} seconds. Look at the network of the device.", gap as f32 / 1000.0));
        }
        if received > 0 && dropped * 20 > received {
            let how = if newest.hardware {
                "Select a lower quality level."
            } else {
                "Use hardware decoding in the app, or a lower quality level."
            };
            warn(format!("The device is too slow: it left out {} % of the pictures. {how}", (dropped * 100 / received).min(100)));
        } else if received > 0 && newest.report.decode_ms * received as f32 / seconds > 900.0 && !newest.hardware {
            warn(format!(
                "Decoding needs almost all of the time of the processor ({:.0} ms for each picture). Use hardware decoding in the app.",
                newest.report.decode_ms
            ));
        }
        let errors = sum(|r| r.errors);
        if errors > 0 {
            warn(format!("The decoder refused {errors} pictures. Packets can be lost, or the decoder has a fault."));
        }
        let gaps = sum(|r| r.sound_gaps);
        if gaps >= 3 {
            warn(format!("The sound stopped {gaps} times. Look at the network of the device."));
        }
        if out.is_empty() {
            out.push(Finding { level: "ok", text: "The stream plays well.".into() });
        }
        out
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({ "findings": self.findings(), "snapshots": self.list.iter().rev().collect::<Vec<_>>(), "refused": self.refused })
    }
}

/// Can these numbers be true? `bytes`: what the box sent since the report before. Packets on their
/// way, and a clock that is a little different, are normal: the limit is twice as high.
fn possible(r: &StreamReport, bytes: u64) -> bool {
    let most = (r.seconds * 250.0) as u32;
    let got = f64::from(r.kbps) * f64::from(r.seconds) * 125.0;
    (5.0..=60.0).contains(&r.seconds)
        && (0.0..=10_000.0).contains(&r.decode_ms)
        && [r.received, r.shown, r.dropped, r.errors].iter().all(|n| *n <= most)
        && r.width <= 8192
        && r.height <= 8192
        && r.longest_gap_ms <= 120_000
        && r.sound_gaps <= 10_000
        && r.sound_buffer_ms <= 60_000
        && got <= bytes as f64 * 2.0 + 500_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: StreamReport = StreamReport {
        seconds: 10.0,
        kbps: 4000,
        received: 300,
        shown: 299,
        dropped: 0,
        errors: 0,
        decode_ms: 6.0,
        width: 1920,
        height: 1080,
        longest_gap_ms: 60,
        sound_gaps: 0,
        sound_buffer_ms: 80,
    };
    /// 5 MB each ten seconds: 4000 kbit/s.
    const EACH: u64 = 5_000_000;

    fn with(list: &[StreamReport], hardware: bool) -> Reports {
        let t = Instant::now();
        let mut r = Reports::new(t, 0);
        for (i, x) in (1..).zip(list) {
            r.add(x, t + Duration::from_secs(10 * i), i as i64, EACH * i, hardware);
        }
        r
    }
    fn says(list: &[StreamReport], hardware: bool) -> String {
        with(list, hardware).findings().iter().map(|f| format!("{}: {}", f.level, f.text)).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn a_good_stream_has_one_line() {
        assert_eq!(says(&[GOOD; 6], true), "ok: The stream plays well.");
        assert_eq!(with(&[GOOD], true).list[0].sent_kbps, 4000);
        assert!(with(&[], true).findings().is_empty(), "no report yet");
    }

    #[test]
    fn each_fault_has_its_own_advice() {
        for (bad, hardware, want) in [
            (StreamReport { dropped: 60, ..GOOD }, false, "20 % of the pictures. Use hardware decoding"),
            (StreamReport { dropped: 60, ..GOOD }, true, "20 % of the pictures. Select a lower quality"),
            (StreamReport { decode_ms: 32.0, ..GOOD }, false, "32 ms for each picture"),
            (StreamReport { longest_gap_ms: 2500, ..GOOD }, true, "stopped for 2.5 seconds"),
            (StreamReport { errors: 2, ..GOOD }, true, "refused 12 pictures"),
            (StreamReport { sound_gaps: 1, ..GOOD }, true, "sound stopped 6 times"),
            (StreamReport { shown: 0, ..GOOD }, true, "showed none"),
            (StreamReport { received: 0, shown: 0, kbps: 0, longest_gap_ms: 10_000, ..GOOD }, true, "No pictures came"),
        ] {
            let text = says(&[bad; 6], hardware);
            assert!(text.contains(want) && text.lines().count() == 1 && text.starts_with("warn"), "{want}: {text}");
        }
        let mut old = vec![StreamReport { dropped: 60, ..GOOD }; 6];
        old.extend([GOOD; 6]);
        assert_eq!(says(&old, false), "ok: The stream plays well.", "only the last minute counts");
    }

    /// A viewer that lies, or that sends as fast as it can.
    #[test]
    fn false_and_fast_reports_do_not_count() {
        for bad in [
            StreamReport { kbps: 50_000, ..GOOD }, // more than the box sent
            StreamReport { seconds: 0.0, ..GOOD },
            StreamReport { seconds: -10.0, ..GOOD },
            StreamReport { seconds: f32::NAN, ..GOOD },
            StreamReport { seconds: 1e9, ..GOOD },
            StreamReport { decode_ms: f32::INFINITY, ..GOOD },
            StreamReport { received: u32::MAX, ..GOOD },
            StreamReport { shown: 2501, ..GOOD },
            StreamReport { width: 100_000, ..GOOD },
            StreamReport { longest_gap_ms: u32::MAX, ..GOOD },
            StreamReport { sound_gaps: u32::MAX, ..GOOD },
            StreamReport { sound_buffer_ms: u32::MAX, ..GOOD },
        ] {
            let r = with(&[bad], true);
            assert_eq!((r.list.len(), r.refused), (0, 1), "{bad:?}");
            assert!(r.findings()[0].text.contains("Do not trust"));
        }
        let t = Instant::now();
        let mut r = Reports::new(t, 0);
        let kept = (1..=100_000u64).filter(|i| r.add(&GOOD, t + Duration::from_millis(*i), 0, i * 500, true)).count();
        assert_eq!((kept, r.refused), (12, 0), "100 seconds, a thousand each second");
        let many = with(&[GOOD; 500], true);
        assert_eq!(many.list.len(), KEEP);
        assert_eq!(many.list.back().unwrap().at, 500, "the newest stay");
    }
}
