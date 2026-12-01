//! Wall-clock sanity (G2). The Pi has no battery-backed clock: after an
//! offline boot it starts from the last `fake-hwclock` save. TOTP codes,
//! certificate validity, audit timestamps and log retention all depend on the
//! time being right, so the dashboard warns while it is not synchronised.
//!
//! "Synchronised" is the kernel's NTP status (`adjtimex`, the same source
//! `timedatectl` uses) — it is set by systemd-timesyncd, chrony or ntpd.

use serde::Serialize;

/// No legitimate TapKVM clock is earlier than this (2026-01-01 00:00:00 UTC).
pub const EARLIEST_SANE: i64 = 1_767_225_600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClockStatus {
    pub now: i64,
    /// Kernel says an NTP client keeps the clock in sync (`None` = unknown, e.g. not Linux).
    pub synced: Option<bool>,
    /// Clock is before [`EARLIEST_SANE`]: certainly wrong.
    pub implausible: bool,
    /// Text for the dashboard banner, or `None` when all is well.
    pub warning: Option<String>,
}

pub fn assess(now: i64, synced: Option<bool>) -> ClockStatus {
    let implausible = now < EARLIEST_SANE;
    let warning = if implausible {
        Some(
            "The system clock is wrong (it is earlier than 2026). Authenticator codes, certificates and log times \
             will be wrong until the box reaches a time server (NTP, UDP port 123)."
                .into(),
        )
    } else if synced == Some(false) {
        Some(
            "The clock is not synchronised with a time server yet. Authenticator (TOTP) codes may be rejected \
             and log times may be off. It fixes itself once the box can reach NTP (UDP port 123)."
                .into(),
        )
    } else {
        None
    };
    ClockStatus { now, synced, implausible, warning }
}

/// Kernel NTP-sync flag via `adjtimex(2)` (read-only call: `modes = 0`).
#[cfg(target_os = "linux")]
pub fn kernel_synced() -> Option<bool> {
    // SAFETY: adjtimex with modes = 0 only reads the kernel's time status into `tx`.
    let mut tx: libc::timex = unsafe { std::mem::zeroed() };
    let state = unsafe { libc::adjtimex(&mut tx) };
    if state < 0 {
        return None;
    }
    Some(state != libc::TIME_ERROR && tx.status & libc::STA_UNSYNC == 0)
}

#[cfg(not(target_os = "linux"))]
pub fn kernel_synced() -> Option<bool> {
    None
}

pub fn status() -> ClockStatus {
    assess(crate::db::unix_now(), kernel_synced())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warnings() {
        let ok = assess(EARLIEST_SANE + 100, Some(true));
        assert!(ok.warning.is_none() && !ok.implausible);
        assert!(assess(EARLIEST_SANE + 100, None).warning.is_none(), "unknown sync state does not nag");
        assert!(assess(EARLIEST_SANE + 100, Some(false)).warning.unwrap().contains("not synchronised"));
        let old = assess(1_600_000_000, Some(true));
        assert!(old.implausible && old.warning.unwrap().contains("earlier than 2026"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kernel_query_works() {
        assert!(kernel_synced().is_some());
    }
}
