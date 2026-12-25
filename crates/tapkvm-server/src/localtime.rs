//! The local time of the system, also after a change of its time zone.
//!
//! The C library of the release builds (musl) reads `/etc/localtime` one time
//! for each process, so a new zone counted only after a restart of TapKVM. The
//! schedules (jobs, system updates, the updates at night) need it at once.
//! This reads the zone file itself (RFC 9636), and again when it is another one.

use crate::os_updates::window::{Day, days_from_civil, month_of};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Mutex;

const DAY: i64 = 86_400;

/// Seconds east of UTC of the local time at `t`.
pub fn offset(t: i64) -> i64 {
    // `TZ` is fixed for the process.
    if std::env::var_os("TZ").is_some() {
        return from_libc(t);
    }
    static ZONE: Mutex<Option<Known>> = Mutex::new(None);
    offset_in(&ZONE, Path::new("/etc/localtime"), t)
}

/// The file as it was read: device, inode, size, time of the change. And its zone,
/// or `None` for a file that this cannot read.
type Known = ((u64, u64, u64, i64, i64), Option<Zone>);

fn offset_in(known: &Mutex<Option<Known>>, file: &Path, t: i64) -> i64 {
    // Without the file, the local time is UTC.
    let Ok(m) = std::fs::metadata(file) else { return 0 };
    let id = (m.dev(), m.ino(), m.size(), m.mtime(), m.mtime_nsec());
    let mut known = known.lock().unwrap_or_else(|e| e.into_inner());
    if known.as_ref().is_none_or(|(k, _)| *k != id) {
        *known = Some((id, std::fs::read(file).ok().and_then(|b| Zone::parse(&b))));
    }
    match known.as_ref().and_then(|(_, z)| z.as_ref()) {
        Some(z) => z.offset(t),
        None => from_libc(t),
    }
}

fn from_libc(t: i64) -> i64 {
    // SAFETY: localtime_r writes only into `tm`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let tt = t as libc::time_t;
    if unsafe { libc::localtime_r(&tt, &mut tm) }.is_null() { 0 } else { tm.tm_gmtoff as i64 }
}

struct Zone {
    /// Each change: its time, and the offset from then on.
    changes: Vec<(i64, i64)>,
    /// Before the first change.
    first: i64,
    /// After the last change.
    rule: Option<Rule>,
}

impl Zone {
    fn parse(file: &[u8]) -> Option<Zone> {
        // The first block has 32-bit times. All systems of today write the second one.
        let old = Block::at(file, 4)?;
        let b = Block::at(file.get(old.len..)?, 8)?;
        let data = file.get(old.len + 44..old.len + b.len)?;
        let (times, rest) = data.split_at_checked(b.times * 8)?;
        let (kinds, types) = rest.split_at_checked(b.times)?;
        let east = |i: usize| Some(i64::from(i32::from_be_bytes(types.get(i * 6..i * 6 + 4)?.try_into().ok()?)));
        let mut changes = vec![];
        for (t, kind) in times.as_chunks().0.iter().zip(kinds) {
            changes.push((i64::from_be_bytes(*t), east(usize::from(*kind))?));
        }
        let footer = std::str::from_utf8(file.get(old.len + b.len..)?).ok()?.strip_prefix('\n')?.strip_suffix('\n')?;
        // Empty: the last offset stays.
        let rule = if footer.is_empty() { None } else { Some(Rule::parse(footer)?) };
        Some(Zone { changes, first: east(0)?, rule })
    }

    fn offset(&self, t: i64) -> i64 {
        let n = self.changes.partition_point(|(at, _)| *at <= t);
        match &self.rule {
            Some(r) if n == self.changes.len() => r.offset(t),
            _ if n == 0 => self.first,
            _ => self.changes[n - 1].1,
        }
    }
}

/// The size of one data block, with its header.
struct Block {
    len: usize,
    times: usize,
}

impl Block {
    fn at(b: &[u8], time_size: usize) -> Option<Block> {
        if !b.starts_with(b"TZif") || *b.get(4)? < b'2' {
            return None;
        }
        let n = |i: usize| Some(u32::from_be_bytes(b.get(20 + 4 * i..24 + 4 * i)?.try_into().ok()?) as usize);
        let (ut, std, leaps, times, types, chars) = (n(0)?, n(1)?, n(2)?, n(3)?, n(4)?, n(5)?);
        let len = 44 + times * (time_size + 1) + types * 6 + chars + leaps * (time_size + 4) + std + ut;
        (len <= b.len()).then_some(Block { len, times })
    }
}

/// The end of the file: `EST5EDT,M3.2.0,M11.1.0`, the rule for the years after the last change.
struct Rule {
    std: i64,
    /// The offset in summer, and when it starts and ends.
    summer: Option<(i64, Change, Change)>,
}

struct Change {
    on: On,
    /// Seconds after midnight, by the clock before the change.
    at: i64,
}

enum On {
    /// `M3.2.0`: the second Sunday of March.
    Month(i64, Day),
    /// `J60` (without 29 February), or `59` (all days, from 0).
    Year { day: i64, no_leap: bool },
}

impl Rule {
    fn parse(s: &str) -> Option<Rule> {
        let mut parts = s.split(',');
        let (std, rest) = east(name(parts.next()?)?)?;
        if rest.is_empty() {
            return Some(Rule { std, summer: None });
        }
        let rest = name(rest)?;
        let summer = if rest.is_empty() { std + 3600 } else { east(rest)?.0 };
        Some(Rule { std, summer: Some((summer, Change::parse(parts.next()?)?, Change::parse(parts.next()?)?)) })
    }

    fn offset(&self, t: i64) -> i64 {
        let Some((summer, start, end)) = &self.summer else { return self.std };
        let (year, _) = month_of((t + self.std).div_euclid(DAY));
        let (start, end) = (start.in_year(year) - self.std, end.in_year(year) - summer);
        // In the south, summer goes over the new year.
        let is_summer = if start < end { (start..end).contains(&t) } else { !(end..start).contains(&t) };
        if is_summer { *summer } else { self.std }
    }
}

impl Change {
    fn parse(s: &str) -> Option<Change> {
        let (day, at) = s.split_once('/').unwrap_or((s, "2"));
        let on = if let Some(m) = day.strip_prefix('M') {
            let v: Vec<u8> = m.split('.').map(|x| x.parse().ok()).collect::<Option<_>>()?;
            let &[month @ 1..=12, week @ 1..=5, weekday @ 0..=6] = &v[..] else { return None };
            // Here 0 is Sunday, and the fifth week is the last one.
            On::Month(month.into(), Day::Weekday { nth: week - 1, weekday: (weekday + 6) % 7 })
        } else if let Some(n) = day.strip_prefix('J') {
            On::Year { day: n.parse::<u16>().ok()?.checked_sub(1)?.into(), no_leap: true }
        } else {
            On::Year { day: day.parse::<u16>().ok()?.into(), no_leap: false }
        };
        let (at, rest) = seconds(at)?;
        rest.is_empty().then_some(Change { on, at })
    }

    /// The local time of the change, in seconds.
    fn in_year(&self, year: i64) -> i64 {
        let first = days_from_civil(year, 1, 1);
        let day = match self.on {
            On::Month(month, day) => day.in_month(year, month),
            On::Year { day, no_leap } => {
                let leap = days_from_civil(year, 3, 1) - first == 60;
                first + day + i64::from(no_leap && leap && day >= 59)
            }
        };
        day * DAY + self.at
    }
}

/// `s` after the name of a zone: `EST` or `<+0330>`.
fn name(s: &str) -> Option<&str> {
    let rest = match s.strip_prefix('<') {
        Some(r) => r.split_once('>')?.1,
        None => s.trim_start_matches(|c: char| c.is_ascii_alphabetic()),
    };
    (rest.len() < s.len()).then_some(rest)
}

/// An offset at the start of `s`, and the rest. The rule counts to the west.
fn east(s: &str) -> Option<(i64, &str)> {
    seconds(s).map(|(n, rest)| (-n, rest))
}

/// `[+-]h[:mm[:ss]]` at the start of `s`, in seconds, and the rest.
fn seconds(s: &str) -> Option<(i64, &str)> {
    let end = s.find(|c: char| !(c.is_ascii_digit() || matches!(c, ':' | '+' | '-'))).unwrap_or(s.len());
    let (time, rest) = s.split_at(end);
    let (sign, time) = match time.strip_prefix('-') {
        Some(t) => (-1, t),
        None => (1, time.strip_prefix('+').unwrap_or(time)),
    };
    let (mut total, mut unit) = (0, 3600);
    for part in time.split(':') {
        total += i64::from(part.parse::<u16>().ok()?) * unit;
        unit /= 60;
    }
    Some((sign * total, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: i64 = 3600;
    /// 2027-01-15 08:00 UTC and 2027-07-14 08:00 UTC.
    const WINTER: i64 = 1_800_000_000;
    const SUMMER: i64 = WINTER + 180 * 86_400;

    /// A zone file: `times` are the changes, each to a type of `types` (seconds east of UTC).
    fn file(times: &[(i64, u8)], types: &[i32], rule: &str) -> Vec<u8> {
        let mut out = vec![];
        // The block for old readers is empty but for one type, as `zic -b slim` writes it.
        for (times, types) in [(&[][..], &[0][..]), (times, types)] {
            out.extend(b"TZif2");
            out.extend([0; 15]);
            for n in [0, 0, 0, times.len(), types.len(), 1] {
                out.extend((n as u32).to_be_bytes());
            }
            times.iter().for_each(|(t, _)| out.extend(t.to_be_bytes()));
            out.extend(times.iter().map(|(_, k)| *k));
            for o in types {
                out.extend(o.to_be_bytes());
                out.extend([0, 0]);
            }
            out.push(0);
        }
        out.extend(format!("\n{rule}\n").bytes());
        out
    }

    /// The zone changes while the server runs, as `timedatectl` does it: another
    /// file under the same name.
    #[test]
    fn a_new_time_zone_counts_at_once() {
        let dir = crate::testtmp::dir("localtime");
        std::fs::create_dir_all(&dir).unwrap();
        for (name, rule) in [("utc", "UTC0"), ("ny", "EST5EDT,M3.2.0,M11.1.0"), ("sydney", "AEST-10AEDT,M10.1.0,M4.1.0/3")] {
            std::fs::write(dir.join(name), file(&[], &[0], rule)).unwrap();
        }
        let link = dir.join("localtime");
        let known = Mutex::new(None);
        let set = |name: &str| {
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(name, &link).unwrap();
        };
        for (name, winter, summer) in [("utc", 0, 0), ("ny", -5 * H, -4 * H), ("sydney", 11 * H, 10 * H), ("ny", -5 * H, -4 * H)] {
            set(name);
            assert_eq!((offset_in(&known, &link, WINTER), offset_in(&known, &link, SUMMER)), (winter, summer), "{name}");
        }
        std::fs::remove_file(&link).unwrap();
        assert_eq!(offset_in(&known, &link, WINTER), 0, "no file is UTC");
    }

    #[test]
    fn the_changes_of_the_file_come_before_its_rule() {
        let z = Zone::parse(&file(&[(1000, 1), (2000, 0)], &[-600, 7200], "<+0330>-3:30")).unwrap();
        let at = [999, 1000, 1999, 2000].map(|t| z.offset(t));
        assert_eq!(at, [-600, 7200, 7200, 12_600]);
        let z = Zone::parse(&file(&[(1000, 1)], &[0, 3600], "")).unwrap();
        assert_eq!((z.offset(0), z.offset(SUMMER)), (0, 3600), "without a rule, the last one stays");
    }

    /// The moments of the change, and each form of a rule.
    #[test]
    fn a_rule_changes_at_the_right_second() {
        // Central Europe 2027: 28 March and 31 October, 01:00 UTC.
        let r = Rule::parse("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        for (t, before, after) in [(1_806_195_600, H, 2 * H), (1_824_944_400, 2 * H, H)] {
            assert_eq!((r.offset(t - 1), r.offset(t)), (before, after));
        }
        // Day 60 without 29 February, and day 59 from 0, are both 1 March 2027.
        for rule in ["A0B,J60/0,J300", "A0B,59/0,299", "A0B-1,M3.1.1/0:00:00,M10.4.3"] {
            let r = Rule::parse(rule).unwrap();
            let march = days_from_civil(2027, 3, 1) * DAY;
            assert_eq!((r.offset(march - 1), r.offset(march)), (0, H), "{rule}");
        }
        assert_eq!(Rule::parse("A0B,J60/0,J300").unwrap().offset(days_from_civil(2028, 3, 1) * DAY - 1), 0, "a leap year");
        // A time before midnight or after 24 hours.
        let r = Rule::parse("<-02>2<-01>,M3.5.0/-1,M10.5.0/0").unwrap();
        assert_eq!((r.offset(WINTER), r.offset(SUMMER)), (-2 * H, -H));
        for bad in ["", "5", "EST", "EST5EDT", "EST5EDT,M13.1.0,M1.1.0", "EST5EDT,M3.2.0", "EST5EDT,J0,J1", "EST5EDT,M3.2.0/x,J1"] {
            assert!(Rule::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_broken_file_is_no_zone() {
        let good = file(&[(1000, 1)], &[0, 3600], "UTC0");
        for n in 0..good.len() {
            assert!(Zone::parse(&good[..n]).is_none(), "{n}");
        }
        assert!(Zone::parse(&file(&[(1000, 7)], &[0], "UTC0")).is_none(), "a type that is not there");
    }

    /// The zone of this system, against its C library.
    #[test]
    fn this_system_has_the_same_local_time() {
        for t in (0..4_000_000_000).step_by(40 * 86_400 + 3600) {
            assert_eq!(offset(t), from_libc(t), "{t}");
        }
    }
}
