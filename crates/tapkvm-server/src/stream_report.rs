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
/// The first one comes after 6 seconds (D263).
const LEAST_FIRST: Duration = Duration::from_secs(4);
const KEEP: usize = 60;
/// How many stay after the viewer left.
const KEEP_LAST: usize = 12;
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

/// Some reports together.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
struct Sum {
    count: u32,
    seconds: f64,
    received: u64,
    shown: u64,
    dropped: u64,
    errors: u64,
    sound_gaps: u64,
    longest_gap_ms: u32,
    /// Of all pictures, in ms.
    decode_ms: f64,
}

impl Sum {
    fn add(&mut self, r: &StreamReport) {
        let (was, now) = (self.received as f64, f64::from(r.received));
        if was + now > 0.0 {
            self.decode_ms = (self.decode_ms * was + f64::from(r.decode_ms) * now) / (was + now);
        }
        self.count += 1;
        self.seconds += f64::from(r.seconds);
        self.received += u64::from(r.received);
        self.shown += u64::from(r.shown);
        self.dropped += u64::from(r.dropped);
        self.errors += u64::from(r.errors);
        self.sound_gaps += u64::from(r.sound_gaps);
        self.longest_gap_ms = self.longest_gap_ms.max(r.longest_gap_ms);
    }

    /// The faults in `time` (words), the worst first. One line if all is well.
    fn judge(&self, time: &str, refused: u32, hardware: bool) -> Vec<Finding> {
        let mut out = vec![];
        let mut warn = |text: String| out.push(Finding { level: "warn", text });
        if refused > 0 {
            warn(format!("{refused} reports had numbers that cannot be right. Do not trust this viewer's report."));
        }
        if self.count == 0 {
            return out;
        }
        if self.received == 0 {
            warn(format!("No pictures came in {time}. Look at the HDMI input and at the network."));
        } else if self.shown == 0 {
            warn("Pictures came, but the device showed none. Try software decoding in the app.".into());
        }
        if self.received > 0 && self.longest_gap_ms >= 1000 {
            warn(format!(
                "The video stopped for {:.1} seconds. Look at the network of the device.",
                f64::from(self.longest_gap_ms) / 1000.0
            ));
        }
        if self.received > 0 && self.dropped * 20 > self.received {
            let how =
                if hardware { "Select a lower quality level." } else { "Use hardware decoding in the app, or a lower quality level." };
            warn(format!("The device is too slow: it left out {} % of the pictures. {how}", (self.dropped * 100 / self.received).min(100)));
        } else if self.received > 0 && self.decode_ms * self.received as f64 / self.seconds > 900.0 && !hardware {
            warn(format!(
                "Decoding needs almost all of the time of the processor ({:.0} ms for each picture). Use hardware decoding in the app.",
                self.decode_ms
            ));
        }
        if self.errors > 0 {
            warn(format!("The decoder refused {} pictures. Packets can be lost, or the decoder has a fault.", self.errors));
        }
        // Three in a minute. In a long connection, one each minute.
        if self.sound_gaps >= 3 && self.sound_gaps as f64 * 60.0 >= self.seconds {
            warn(format!("The sound stopped {} times. Look at the network of the device.", self.sound_gaps));
        }
        if out.is_empty() {
            out.push(Finding { level: "ok", text: "The stream plays well.".into() });
        }
        out
    }
}

#[derive(Debug)]
pub struct Reports {
    list: VecDeque<Snapshot>,
    /// Each report that passed the checks.
    all: Sum,
    /// Reports with numbers that cannot be.
    refused: u32,
    last: Instant,
    sent: u64,
}

impl Reports {
    /// For a viewer that got `sent` bytes up to now.
    pub fn new(now: Instant, sent: u64) -> Self {
        Self { list: VecDeque::new(), all: Sum::default(), refused: 0, last: now, sent }
    }

    /// Check and keep a report. `sent`: the bytes that the box sent to this viewer since the start.
    pub fn add(&mut self, r: &StreamReport, now: Instant, at: i64, sent: u64, hardware: bool) -> bool {
        let time = now.saturating_duration_since(self.last);
        if time < if self.all.count + self.refused == 0 { LEAST_FIRST } else { LEAST } {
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
        self.all.add(r);
        self.list.push_back(Snapshot { at, report: *r, sent_kbps, hardware });
        true
    }

    /// What the last minute says, the worst first. One line if all is well.
    pub fn findings(&self) -> Vec<Finding> {
        let mut last = Sum::default();
        self.list.iter().rev().take(LOOK_AT).for_each(|s| last.add(&s.report));
        last.judge("the last minute", self.refused, self.list.back().is_some_and(|s| s.hardware))
    }

    /// The whole connection, to keep it (D263): the sums with what they say, and the last two minutes.
    pub fn summary(&self) -> serde_json::Value {
        let hardware = self.list.back().is_some_and(|s| s.hardware);
        serde_json::json!({
            "findings": self.all.judge("this connection", self.refused, hardware),
            "total": self.all,
            "snapshots": self.list.iter().rev().take(KEEP_LAST).collect::<Vec<_>>(),
            "refused": self.refused,
        })
    }

    pub fn count(&self) -> u32 {
        self.all.count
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

    /// The first one comes after six seconds, the next ones each ten.
    #[test]
    fn the_first_report_comes_sooner() {
        let t = Instant::now();
        let mut r = Reports::new(t, 0);
        let first = StreamReport { seconds: 6.0, received: 180, shown: 180, ..GOOD };
        assert!(!r.add(&first, t + Duration::from_secs(3), 0, EACH, true));
        assert!(r.add(&first, t + Duration::from_secs(6), 0, EACH, true));
        assert!(!r.add(&GOOD, t + Duration::from_secs(12), 0, EACH * 2, true));
        assert!(r.add(&GOOD, t + Duration::from_secs(16), 0, EACH * 2, true));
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

    /// A fault at the start of a long connection is not in the last minute, but it is in the summary.
    #[test]
    fn the_summary_is_about_the_whole_connection() {
        let mut list = vec![StreamReport { longest_gap_ms: 4000, ..GOOD }];
        list.extend([GOOD; 99]);
        let r = with(&list, true);
        assert_eq!(r.findings()[0].text, "The stream plays well.");
        let s = r.summary();
        assert_eq!(s["findings"][0]["text"], "The video stopped for 4.0 seconds. Look at the network of the device.", "{s}");
        assert_eq!((&s["total"]["count"], &s["total"]["received"], &s["total"]["seconds"]), (&100.into(), &30_000.into(), &1000.0.into()));
        assert!((s["total"]["decode_ms"].as_f64().unwrap() - 6.0).abs() < 0.01);
        assert_eq!(s["snapshots"].as_array().unwrap().len(), KEEP_LAST);
        assert_eq!(s["snapshots"][0]["at"], 100, "the newest first");
        assert!(s.to_string().len() < 6000, "{}", s.to_string().len());
        // Three sound gaps in an hour are not a fault. One each minute is.
        let gaps = |n: u32| {
            let list: Vec<_> = (0..360).map(|i| StreamReport { sound_gaps: (i < n).into(), ..GOOD }).collect();
            with(&list, true).summary()["findings"][0]["level"] == "warn"
        };
        assert!(!gaps(3) && gaps(60));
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
        assert_eq!((kept, r.refused), (12, 1), "100 seconds, a thousand each second. The first says 10 s after 4");
        let many = with(&[GOOD; 500], true);
        assert_eq!(many.list.len(), KEEP);
        assert_eq!(many.list.back().unwrap().at, 500, "the newest stay");
    }
}
