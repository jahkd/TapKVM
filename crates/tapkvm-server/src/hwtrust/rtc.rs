//! Battery-backed hardware clocks (D135): built-in ones (Pi 5, PCs, many
//! Rockchip and Allwinner boards with a battery) and I2C modules (DS3231,
//! PCF8523, …) once their overlay is loaded.
//!
//! * **Detection:** `/sys/class/rtc/rtc*` (`name`, `since_epoch`, `hctosys`):
//!   readable by any account, so the server needs no rights for it.
//! * **Binding:** the first time a clock with a sane time is seen, it is
//!   recorded (`rtc-bound.json` in the data folder). From then on a missing,
//!   unreadable or reset clock is a problem shown on the page, in the health
//!   check, the security checks and the audit trail, until it is fixed or the
//!   binding is cleared (`tapkvm-server hardware forget rtc`, or a factory reset).
//! * **Use:** a healthy clock makes the time trusted while NTP can't be
//!   reached (TOTP codes, certificate dates, audit timestamps), and the root
//!   helper writes the NTP time back to it (`RTC_SET_TIME`).

use crate::clock::EARLIEST_SANE;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const MARKER_FILE: &str = "rtc-bound.json";

/// One clock as the kernel shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rtc {
    /// `rtc0`
    pub device: String,
    /// Driver and device: `rtc_cmos PNP0B00:00`, `rtc-ds1307 1-0068`, …
    pub name: String,
    /// The clock's time; `None` when it can't be read (the driver refuses a
    /// clock whose oscillator stopped).
    pub since_epoch: Option<i64>,
    /// The kernel set the system time from this one at boot.
    pub hctosys: bool,
}

pub fn list(sys: &Path) -> Vec<Rtc> {
    let Ok(rd) = std::fs::read_dir(sys) else { return vec![] };
    let mut v: Vec<Rtc> = rd
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("rtc") && n[3..].chars().all(|c| c.is_ascii_digit()) && n.len() > 3)
        .map(|device| {
            let rd = |f: &str| std::fs::read_to_string(sys.join(&device).join(f)).ok().map(|s| s.trim().to_string());
            Rtc {
                name: rd("name").unwrap_or_default(),
                since_epoch: rd("since_epoch").and_then(|s| s.parse().ok()),
                hctosys: rd("hctosys").as_deref() == Some("1"),
                device,
            }
        })
        .collect();
    v.sort_by(|a, b| (!a.hctosys, a.device.len(), &a.device).cmp(&(!b.hctosys, b.device.len(), &b.device)));
    v
}

pub fn list_here() -> Vec<Rtc> {
    if cfg!(target_os = "linux") { list(Path::new("/sys/class/rtc")) } else { vec![] }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub device: String,
    pub name: String,
    pub bound_at: i64,
}

/// How the bound clock is doing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum State {
    /// No clock now and none bound before: nothing to say.
    None,
    /// A clock is there but was never bound (its time isn't sane yet).
    Unbound {
        rtc: Rtc,
        reason: String,
    },
    Ok {
        rtc: Rtc,
        drift_secs: i64,
    },
    /// Bound before, and now missing, unreadable or reset.
    Problem {
        reason: String,
        rtc: Option<Rtc>,
    },
}

impl State {
    pub fn problem(&self) -> Option<&str> {
        match self {
            State::Problem { reason, .. } => Some(reason),
            _ => None,
        }
    }
}

/// Pure: the clock's state, and a marker to record when it binds now.
pub fn assess(found: &[Rtc], marker: Option<&Marker>, now: i64) -> (State, Option<Marker>) {
    let sane = |r: &Rtc| r.since_epoch.is_some_and(|t| t >= EARLIEST_SANE);
    let drift = |r: &Rtc| r.since_epoch.map(|t| t - now).unwrap_or(0);
    match marker {
        None => match found.iter().find(|r| sane(r)) {
            Some(r) => (
                State::Ok { rtc: r.clone(), drift_secs: drift(r) },
                Some(Marker { device: r.device.clone(), name: r.name.clone(), bound_at: now }),
            ),
            None => match found.first() {
                Some(r) => (State::Unbound { rtc: r.clone(), reason: "its time isn't set yet".into() }, None),
                None => (State::None, None),
            },
        },
        Some(m) => {
            // The same chip, wherever the kernel numbered it this boot.
            let Some(r) = found.iter().find(|r| r.name == m.name).or_else(|| found.iter().find(|r| r.device == m.device)) else {
                return (
                    State::Problem {
                        reason: format!("the hardware clock ({}) is gone: reconnect or replace it, or clear its binding", m.name),
                        rtc: None,
                    },
                    None,
                );
            };
            if r.since_epoch.is_none() {
                return (
                    State::Problem {
                        reason: format!(
                            "the hardware clock {} can't be read: its oscillator stopped or the battery is flat; replace the battery, then the time is written back once NTP works",
                            r.device
                        ),
                        rtc: Some(r.clone()),
                    },
                    None,
                );
            }
            if !sane(r) {
                return (
                    State::Problem {
                        reason: format!("the hardware clock {} lost its time (battery flat or removed?)", r.device),
                        rtc: Some(r.clone()),
                    },
                    None,
                );
            }
            (State::Ok { rtc: r.clone(), drift_secs: drift(r) }, None)
        }
    }
}

/// `struct rtc_time` for `RTC_SET_TIME` from Unix seconds (UTC).
#[cfg(target_os = "linux")]
pub fn rtc_time_of(secs: i64) -> [libc::c_int; 9] {
    let t = secs as libc::time_t;
    // SAFETY: gmtime_r writes into the tm we own.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::gmtime_r(&t, &mut tm) };
    [tm.tm_sec, tm.tm_min, tm.tm_hour, tm.tm_mday, tm.tm_mon, tm.tm_year, 0, 0, 0]
}

/// Root helper: write the system time to `/dev/<device>` (rtcN only).
#[cfg(target_os = "linux")]
pub fn write_system_time(device: &str) -> anyhow::Result<()> {
    use std::os::fd::AsRawFd;
    const RTC_SET_TIME: libc::c_ulong = 0x4024_700a;
    anyhow::ensure!(device.len() > 3 && device.starts_with("rtc") && device[3..].chars().all(|c| c.is_ascii_digit()), "not a clock device");
    let f = std::fs::File::open(Path::new("/dev").join(device))?;
    let tm = rtc_time_of(crate::db::unix_now());
    // SAFETY: valid fd and a struct rtc_time sized buffer.
    let r = unsafe { libc::ioctl(f.as_raw_fd(), RTC_SET_TIME as _, tm.as_ptr()) };
    if r != 0 {
        anyhow::bail!("writing the time to /dev/{device}: {}", std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
#[cfg(not(target_os = "linux"))]
pub fn write_system_time(_device: &str) -> anyhow::Result<()> {
    anyhow::bail!("hardware clocks are only handled on Linux")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(dir: &Path, dev: &str, name: &str, epoch: Option<&str>, hctosys: bool) {
        let d = dir.join(dev);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("name"), format!("{name}\n")).unwrap();
        if let Some(e) = epoch {
            std::fs::write(d.join("since_epoch"), format!("{e}\n")).unwrap();
        }
        std::fs::write(d.join("hctosys"), if hctosys { "1\n" } else { "0\n" }).unwrap();
    }

    const NOW: i64 = EARLIEST_SANE + 1_000_000;

    #[test]
    fn reads_clocks_from_sysfs_boot_clock_first() {
        let d = crate::testtmp::dir("rtc-list");
        assert!(list(&d).is_empty(), "no folder: no clocks");
        fake(&d, "rtc1", "rtc-ds1307 1-0068", Some("1797169073"), true);
        fake(&d, "rtc0", "rk808-rtc", None, false);
        std::fs::create_dir_all(d.join("rtcx")).unwrap();
        let v = list(&d);
        assert_eq!(v.iter().map(|r| r.device.as_str()).collect::<Vec<_>>(), ["rtc1", "rtc0"]);
        assert_eq!((v[0].since_epoch, v[0].hctosys, v[1].since_epoch), (Some(1797169073), true, None));
        let _ = std::fs::remove_dir_all(&d);
    }

    fn rtc(dev: &str, name: &str, t: Option<i64>) -> Rtc {
        Rtc { device: dev.into(), name: name.into(), since_epoch: t, hctosys: true }
    }

    #[test]
    fn never_had_one_is_silent() {
        assert_eq!(assess(&[], None, NOW), (State::None, None));
        let (s, m) = assess(&[rtc("rtc0", "rk808-rtc", Some(0))], None, NOW);
        assert!(matches!(s, State::Unbound { .. }) && m.is_none() && s.problem().is_none(), "a clock that was never set doesn't bind");
    }

    #[test]
    fn a_working_clock_binds_and_stays_ok_when_renumbered() {
        let (s, m) = assess(&[rtc("rtc0", "rtc-ds1307 1-0068", Some(NOW + 3))], None, NOW);
        assert_eq!(s, State::Ok { rtc: rtc("rtc0", "rtc-ds1307 1-0068", Some(NOW + 3)), drift_secs: 3 });
        let m = m.unwrap();
        assert_eq!((m.device.as_str(), m.bound_at), ("rtc0", NOW));
        let (s, again) = assess(&[rtc("rtc1", "rtc-ds1307 1-0068", Some(NOW))], Some(&m), NOW);
        assert!(matches!(s, State::Ok { .. }) && again.is_none());
    }

    #[test]
    fn a_bound_clock_removed_unreadable_or_reset_is_a_problem() {
        let m = Marker { device: "rtc0".into(), name: "rtc-ds1307 1-0068".into(), bound_at: NOW };
        assert!(assess(&[], Some(&m), NOW).0.problem().unwrap().contains("gone"));
        assert!(assess(&[rtc("rtc0", "rtc-ds1307 1-0068", None)], Some(&m), NOW).0.problem().unwrap().contains("battery"));
        assert!(
            assess(&[rtc("rtc0", "rtc-ds1307 1-0068", Some(946_684_800))], Some(&m), NOW).0.problem().unwrap().contains("lost its time")
        );
        // Cleared binding (hardware forget / factory reset): silent again without the clock.
        assert_eq!(assess(&[], None, NOW).0, State::None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rtc_time_fields() {
        // 2026-12-13 12:34:56 UTC
        assert_eq!(rtc_time_of(1_797_165_296), [56, 34, 12, 13, 11, 126, 0, 0, 0]);
        assert!(write_system_time("../sda").is_err() && write_system_time("rtc").is_err());
    }
}
