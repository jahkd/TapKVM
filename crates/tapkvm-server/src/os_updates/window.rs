//! When the system updates may start (D197): a window of the local time on one
//! day of each month. Pure functions. `offset(t)` is the local time minus UTC,
//! in seconds, at the UTC time `t`, so the tests bring their own time zones.

use serde::{Deserialize, Serialize};

pub type Offset<'a> = &'a dyn Fn(i64) -> i64;

const DAY: i64 = 86_400;
const WEEKDAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
const NTH: [&str; 5] = ["first", "second", "third", "fourth", "last"];

/// The day of the month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Day {
    /// `nth`: 0 to 3 for the first to the fourth, 4 for the last. `weekday`: 0 is Monday.
    Weekday { nth: u8, weekday: u8 },
    /// 1 to 31. In a shorter month, its last day.
    Date(u8),
}

impl Day {
    /// `first-sunday`, `last-friday` or `15`.
    pub fn parse(s: &str) -> Option<Day> {
        if let Some((n, w)) = s.split_once('-') {
            let at = |list: &[&str], x: &str| list.iter().position(|y| *y == x).map(|i| i as u8);
            return Some(Day::Weekday { nth: at(&NTH, n)?, weekday: at(&WEEKDAYS, w)? });
        }
        let d: u8 = s.parse().ok()?;
        (1..=31).contains(&d).then_some(Day::Date(d))
    }

    pub fn key(self) -> String {
        match self {
            Day::Weekday { nth, weekday } => format!("{}-{}", NTH[nth as usize], WEEKDAYS[weekday as usize]),
            Day::Date(d) => d.to_string(),
        }
    }

    pub fn text(self) -> String {
        match self {
            Day::Weekday { nth, weekday } => {
                let w = WEEKDAYS[weekday as usize];
                format!("the {} {}{} of the month", NTH[nth as usize], w[..1].to_uppercase(), &w[1..])
            }
            Day::Date(d) if d > 28 => format!("day {d} of the month (or its last day)"),
            Day::Date(d) => format!("day {d} of the month"),
        }
    }

    /// The day in this month, as days since 1970-01-01.
    pub(crate) fn in_month(self, year: i64, month: i64) -> i64 {
        let first = days_from_civil(year, month, 1);
        let next = if month == 12 { days_from_civil(year + 1, 1, 1) } else { days_from_civil(year, month + 1, 1) };
        match self {
            Day::Date(d) => (first + d as i64 - 1).min(next - 1),
            Day::Weekday { nth: 4, weekday } => next - 1 - (weekday_of(next - 1) - weekday as i64).rem_euclid(7),
            Day::Weekday { nth, weekday } => first + (weekday as i64 - weekday_of(first)).rem_euclid(7) + 7 * nth as i64,
        }
    }
}

/// `03:00` as minutes.
pub fn parse_time(s: &str) -> Option<u32> {
    let (h, m) = s.split_once(':')?;
    if h.len() != 2 || m.len() != 2 || !(h.bytes().chain(m.bytes())).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn time_text(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// One window, Unix seconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub start: i64,
    pub end: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Times {
    pub day: Day,
    /// Minutes after midnight, local time. An end that is not after the start is on the next day.
    pub from: u32,
    pub to: u32,
}

/// From one time of the day to the next `to`, which can be on the next day.
pub fn minutes(from: u32, to: u32) -> u32 {
    if to > from { to - from } else { to + 24 * 60 - from }
}

impl Times {
    pub fn minutes(&self) -> u32 {
        minutes(self.from, self.to)
    }

    fn in_month(&self, year: i64, month: i64, offset: Offset) -> Window {
        let start = self.day.in_month(year, month) * DAY + self.from as i64 * 60;
        let length = self.minutes() as i64 * 60;
        let (a, b) = (to_utc(start, offset, false), to_utc(start + length, offset, true));
        // A window inside the hour that the clock skips keeps its length.
        Window { start: a, end: if b > a { b } else { a + length } }
    }

    /// The window that is open at `now`, or else the next one.
    pub fn next(&self, now: i64, offset: Offset) -> Window {
        let (year, month) = month_of((now + offset(now)).div_euclid(DAY));
        // From the month before: its window can go over midnight into this month.
        let months = (month - 1..).map(|n| (year + (n - 1).div_euclid(12), (n - 1).rem_euclid(12) + 1));
        months.map(|(y, m)| self.in_month(y, m, offset)).find(|w| w.end > now).unwrap_or_default()
    }

    /// The window that is open at `now`.
    pub fn open(&self, now: i64, offset: Offset) -> Option<Window> {
        Some(self.next(now, offset)).filter(|w| w.start <= now)
    }
}

/// UTC for a local time. When the clock goes back, a local time comes twice:
/// the first one, or the second one with `last`.
fn to_utc(local: i64, offset: Offset, last: bool) -> i64 {
    let (a, b) = (local - offset(local - DAY), local - offset(local + DAY));
    let real = |t: i64| t + offset(t) == local;
    match (real(a), real(b)) {
        (true, true) if last => a.max(b),
        (true, true) => a.min(b),
        (false, true) => b,
        // Also a time that the clock skips: the same moment by the clock from before.
        _ => a,
    }
}

/// 0 is Monday.
fn weekday_of(days: i64) -> i64 {
    (days + 3).rem_euclid(7)
}

/// Days since 1970-01-01 of a date in the Gregorian calendar.
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// The year and month of a day since 1970-01-01.
pub(crate) fn month_of(days: i64) -> (i64, i64) {
    let z = days + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mp = (5 * (doe - (365 * yoe + yoe / 4 - yoe / 100)) + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + z.div_euclid(146_097) * 400 + i64::from(month <= 2), month)
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: i64 = 3600;
    fn utc(_: i64) -> i64 {
        0
    }
    fn at(y: i64, m: i64, d: i64, h: i64, min: i64) -> i64 {
        days_from_civil(y, m, d) * DAY + h * H + min * 60
    }
    /// Central Europe: summer time from the last Sunday of March to that of October, 01:00 UTC.
    fn berlin(t: i64) -> i64 {
        let (y, _) = month_of(t.div_euclid(DAY));
        let turn = |m| Day::parse("last-sunday").unwrap().in_month(y, m) * DAY + H;
        if (turn(3)..turn(10)).contains(&t) { 2 * H } else { H }
    }
    fn times(day: &str, from: &str, to: &str) -> Times {
        Times { day: Day::parse(day).unwrap(), from: parse_time(from).unwrap(), to: parse_time(to).unwrap() }
    }

    #[test]
    fn days_and_times_are_read_strictly() {
        for d in ["first-sunday", "last-friday", "1", "31"] {
            assert_eq!(Day::parse(d).unwrap().key(), d);
        }
        for d in ["", "0", "32", "fifth-sunday", "first", "first-", "Sunday", "first-sunday "] {
            assert_eq!(Day::parse(d), None, "{d}");
        }
        assert_eq!((parse_time("03:00"), parse_time("23:59"), parse_time("00:00")), (Some(180), Some(1439), Some(0)));
        for t in ["3:00", "24:00", "03:60", "0300", "+3:00", "03:0x", ""] {
            assert_eq!(parse_time(t), None, "{t}");
        }
        assert_eq!(Day::parse("first-sunday").unwrap().text(), "the first Sunday of the month");
    }

    /// Each month for 60 years, against a count of days one by one.
    #[test]
    fn the_day_of_each_month() {
        let (mut y, mut m, mut day) = (1999, 12, days_from_civil(1999, 12, 1));
        while y < 2060 {
            let len = (28..=31).find(|n| month_of(day + n) != (y, m)).unwrap();
            let days: Vec<i64> = (day..day + len).collect();
            for (w, name) in WEEKDAYS.iter().enumerate() {
                let hits: Vec<i64> = days.iter().copied().filter(|d| weekday_of(*d) == w as i64).collect();
                for (n, word) in NTH.iter().enumerate() {
                    let want = if n == 4 { *hits.last().unwrap() } else { hits[n] };
                    assert_eq!(Day::parse(&format!("{word}-{name}")).unwrap().in_month(y, m), want, "{word} {name} {y}-{m}");
                }
            }
            assert_eq!(Day::Date(31).in_month(y, m), day + len - 1, "a month without that day: its last day");
            day += len;
            (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        }
        assert_eq!(weekday_of(days_from_civil(2026, 12, 26)), 5, "a Saturday");
    }

    #[test]
    fn the_next_window() {
        let t = times("first-sunday", "03:00", "05:00");
        let jan = Window { start: at(2027, 1, 3, 3, 0), end: at(2027, 1, 3, 5, 0) };
        assert_eq!(t.next(at(2026, 12, 26, 12, 0), &utc), jan);
        assert_eq!(t.open(jan.start - 1, &utc), None);
        assert_eq!(t.open(jan.start, &utc), Some(jan));
        assert_eq!(t.open(jan.end - 1, &utc), Some(jan));
        assert_eq!(t.open(jan.end, &utc), None);
        // Missed while the box was off: the next month.
        assert_eq!(t.next(jan.end, &utc).start, at(2027, 2, 7, 3, 0));
        assert_eq!(times("31", "03:00", "05:00").next(at(2027, 2, 1, 0, 0), &utc).start, at(2027, 2, 28, 3, 0));
        assert_eq!(times("31", "03:00", "05:00").next(at(2028, 2, 1, 0, 0), &utc).start, at(2028, 2, 29, 3, 0));
    }

    #[test]
    fn a_window_over_midnight_and_over_the_end_of_the_month() {
        let t = times("31", "23:00", "02:00");
        let w = Window { start: at(2026, 12, 31, 23, 0), end: at(2027, 1, 1, 2, 0) };
        assert_eq!(t.open(at(2026, 12, 31, 23, 30), &utc), Some(w));
        assert_eq!(t.open(at(2027, 1, 1, 1, 59), &utc), Some(w), "still open in the new year");
        assert_eq!(t.next(at(2027, 1, 1, 2, 0), &utc).start, at(2027, 1, 31, 23, 0));
        assert_eq!(times("1", "04:00", "04:00").minutes(), 24 * 60);
        // West and east of UTC, the local day decides.
        let west = |_: i64| -8 * H;
        assert_eq!(times("1", "20:00", "22:00").next(at(2027, 1, 2, 0, 0), &west).start, at(2027, 1, 2, 4, 0));
    }

    #[test]
    fn daylight_saving_moves_the_window_with_the_local_clock() {
        // 28 March 2027: 02:00 becomes 03:00. 31 October 2027: 03:00 becomes 02:00.
        let t = times("last-sunday", "03:00", "05:00");
        assert_eq!(t.next(at(2027, 2, 1, 0, 0), &berlin).start, at(2027, 2, 28, 2, 0));
        assert_eq!(t.next(at(2027, 3, 1, 0, 0), &berlin), Window { start: at(2027, 3, 28, 1, 0), end: at(2027, 3, 28, 3, 0) });
        assert_eq!(t.next(at(2027, 10, 1, 0, 0), &berlin), Window { start: at(2027, 10, 31, 2, 0), end: at(2027, 10, 31, 4, 0) });
        // Inside the hour that does not exist, and inside the one that comes twice.
        let gap = times("last-sunday", "02:15", "02:45").next(at(2027, 3, 1, 0, 0), &berlin);
        assert_eq!((gap.start, gap.end - gap.start), (at(2027, 3, 28, 1, 15), 1800));
        let from_gap = times("last-sunday", "02:30", "03:00").next(at(2027, 3, 1, 0, 0), &berlin);
        assert_eq!(from_gap.end - from_gap.start, 1800);
        let twice = times("last-sunday", "02:15", "02:45").next(at(2027, 10, 1, 0, 0), &berlin);
        assert_eq!((twice.start, twice.end), (at(2027, 10, 31, 0, 15), at(2027, 10, 31, 1, 45)), "open from the first to the last");
    }

    /// Two years, minute by minute: one window in each month, none twice.
    #[test]
    fn one_window_a_month_through_the_year() {
        for t in [times("first-sunday", "03:00", "05:00"), times("last-sunday", "01:30", "02:30"), times("31", "23:30", "00:30")] {
            let mut starts = vec![];
            let (from, to) = (at(2027, 1, 1, 12, 0), at(2029, 1, 1, 12, 0));
            for now in (from..to).step_by(600) {
                if let Some(w) = t.open(now, &berlin)
                    && starts.last() != Some(&w.start)
                {
                    starts.push(w.start);
                }
            }
            assert_eq!(starts.len(), 24, "{t:?}");
            assert!(starts.windows(2).all(|w| (27 * DAY..=36 * DAY).contains(&(w[1] - w[0]))), "{t:?}");
        }
    }
}
