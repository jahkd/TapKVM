//! The local time of this computer, for the names of snapshots and recordings.

use std::time::{SystemTime, UNIX_EPOCH};

/// `tapkvm-YYYY-MM-DD_HH-MM-SS-mmm`, in local time, for a file made now.
pub fn file_name() -> String {
    let now = SystemTime::now();
    let secs = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    name_at(now, offset(secs))
}

/// The name at `t`, `offset` seconds east of UTC.
fn name_at(t: SystemTime, offset: i64) -> String {
    let d = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs() as i64 + offset;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("tapkvm-{year:04}-{month:02}-{day:02}_{:02}-{:02}-{:02}-{:03}", rem / 3600, rem / 60 % 60, rem % 60, d.subsec_millis())
}

/// Seconds east of UTC at `t`.
#[cfg(unix)]
fn offset(t: i64) -> i64 {
    // SAFETY: localtime_r writes only into `tm`, for which all zeros is a valid value.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&(t as libc::time_t), &mut tm).is_null() { 0 } else { tm.tm_gmtoff as i64 }
    }
}

/// Seconds east of UTC now.
#[cfg(windows)]
fn offset(_: i64) -> i64 {
    /// `TIME_ZONE_INFORMATION`. The names and the dates of the change are not used.
    #[repr(C)]
    struct Zone {
        bias: i32,
        standard: [u16; 40],
        standard_bias: i32,
        daylight: [u16; 40],
        daylight_bias: i32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTimeZoneInformation(zone: *mut Zone) -> u32;
    }
    let mut z = Zone { bias: 0, standard: [0; 40], standard_bias: 0, daylight: [0; 40], daylight_bias: 0 };
    // SAFETY: the call writes one TIME_ZONE_INFORMATION, which `Zone` has the layout of.
    let season = match unsafe { GetTimeZoneInformation(&mut z) } {
        1 => z.standard_bias,
        2 => z.daylight_bias,
        0 => 0,
        _ => return 0,
    };
    -i64::from(z.bias + season) * 60
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn snapshot_names_are_dates() {
        let at = |s, offset| name_at(UNIX_EPOCH + Duration::from_secs(s), offset);
        assert_eq!(at(0, 0), "tapkvm-1970-01-01_00-00-00-000");
        assert_eq!(at(951_782_400, 0), "tapkvm-2000-02-29_00-00-00-000");
        assert_eq!(at(1_796_212_983, 0), "tapkvm-2026-12-02_12-03-03-000");
        // In the evening in London it is the next day in Karachi, and not yet noon in New York.
        assert_eq!(at(1_798_657_774, 5 * 3600), "tapkvm-2026-12-31_00-09-34-000");
        assert_eq!(at(1_798_657_774, -5 * 3600), "tapkvm-2026-12-30_14-09-34-000");
        assert_eq!(at(3600, -2 * 3600), "tapkvm-1969-12-31_23-00-00-000");
    }

    /// The same hour as `date` of this system.
    #[cfg(unix)]
    #[test]
    fn the_offset_is_that_of_this_system() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let out = std::process::Command::new("date").arg("+%z").output().unwrap();
        let z: i64 = String::from_utf8(out.stdout).unwrap().trim().parse().unwrap(); // +0530
        assert_eq!(offset(now), (z / 100 * 60 + z % 100) * 60);
    }
}
