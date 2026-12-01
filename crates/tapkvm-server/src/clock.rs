//! Wall-clock sanity (G2). The Pi has no battery-backed clock: after an
//! offline boot it starts from the last `fake-hwclock` save. TOTP codes,
//! certificate validity, audit timestamps and log retention all depend on the
//! time being right, so the dashboard warns while it is not synchronised.
//!
//! "Synchronised" is the kernel's NTP status (`adjtimex`, the same source
//! `timedatectl` uses) — it is set by systemd-timesyncd, chrony or ntpd.

use serde::Serialize;
use std::sync::Mutex;

/// No legitimate TapKVM clock is earlier than this (2026-01-01 00:00:00 UTC).
pub const EARLIEST_SANE: i64 = 1_767_225_600;

/// A correction TapKVM applied itself (D40).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fix {
    /// Unix seconds (after the correction).
    pub at: i64,
    /// `https (2 sources)`, `last known time`, `admin browser (alice)` …
    pub source: String,
    pub delta_ms: i64,
    /// HTTPS / browser fixes are trusted for a while; the floor is not.
    pub trusted: bool,
}

/// How long a non-NTP correction counts as "trusted" (NTP may stay unreachable).
pub const FIX_TRUST_SECS: i64 = 6 * 3600;

/// Runtime clock state shared through `App` (RAM only).
#[derive(Default)]
pub struct ClockState {
    pub last_fix: Mutex<Option<Fix>>,
    /// Tests: pretend the kernel says synced / not synced.
    pub synced_override: Mutex<Option<Option<bool>>>,
}

impl ClockState {
    pub fn kernel_synced(&self) -> Option<bool> {
        match *self.synced_override.lock().unwrap() {
            Some(v) => v,
            None => kernel_synced(),
        }
    }

    /// Trusted = NTP-synchronised, or recently corrected from a trusted source.
    pub fn trusted(&self, now: i64) -> bool {
        self.kernel_synced() == Some(true)
            || self.last_fix.lock().unwrap().as_ref().is_some_and(|f| f.trusted && now - f.at < FIX_TRUST_SECS && now >= f.at)
    }

    pub fn record(&self, f: Fix) {
        *self.last_fix.lock().unwrap() = Some(f);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClockStatus {
    pub now: i64,
    /// Milliseconds, for measuring the skew against a browser.
    pub now_ms: i64,
    /// Kernel says an NTP client keeps the clock in sync (`None` = unknown, e.g. not Linux).
    pub synced: Option<bool>,
    /// NTP-synced or recently corrected from a trusted source (D40).
    pub trusted: bool,
    /// Clock is before [`EARLIEST_SANE`]: certainly wrong.
    pub implausible: bool,
    pub last_fix: Option<Fix>,
    /// Text for the dashboard banner, or `None` when all is well.
    pub warning: Option<String>,
}

pub fn assess(now_ms: i64, synced: Option<bool>, last_fix: Option<Fix>) -> ClockStatus {
    let now = now_ms.div_euclid(1000);
    let implausible = now < EARLIEST_SANE;
    let fix_trusted = last_fix.as_ref().is_some_and(|f| f.trusted && now - f.at < FIX_TRUST_SECS && now >= f.at);
    let trusted = synced == Some(true) || fix_trusted;
    let warning = if implausible {
        Some(
            "The system clock is wrong (it is earlier than 2026). TapKVM corrects it automatically from NTP, HTTPS time              or an admin's browser; until then authenticator codes, certificates and log times are affected."
                .into(),
        )
    } else if synced == Some(false) && !fix_trusted {
        Some(
            "The clock is not synchronised with a time server yet. TapKVM keeps trying (local/DHCP NTP servers, NTP pool,              HTTPS time) and corrects it from your browser when you sign in; until then authenticator codes may be rejected."
                .into(),
        )
    } else {
        None
    };
    ClockStatus { now, now_ms, synced, trusted, implausible, last_fix, warning }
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

/// Status including TapKVM's own corrections.
pub fn status_for(c: &ClockState) -> ClockStatus {
    assess(crate::events::now_ms(), c.kernel_synced(), c.last_fix.lock().unwrap().clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warnings() {
        let ms = |s: i64| s * 1000;
        let ok = assess(ms(EARLIEST_SANE + 100), Some(true), None);
        assert!(ok.warning.is_none() && !ok.implausible && ok.trusted);
        assert!(assess(ms(EARLIEST_SANE + 100), None, None).warning.is_none(), "unknown sync state does not nag");
        let un = assess(ms(EARLIEST_SANE + 100), Some(false), None);
        assert!(un.warning.unwrap().contains("not synchronised") && !un.trusted);
        let old = assess(1_600_000_000_000, Some(true), None);
        assert!(old.implausible && old.warning.unwrap().contains("earlier than 2026"));
        // A trusted correction (HTTPS/browser) silences the warning for a while; the floor does not.
        let t = EARLIEST_SANE + 100;
        let fix = |trusted, at| Some(Fix { at, source: "https".into(), delta_ms: 5000, trusted });
        let f = assess(ms(t), Some(false), fix(true, t - 60));
        assert!(f.trusted && f.warning.is_none());
        assert!(assess(ms(t), Some(false), fix(false, t - 60)).warning.is_some(), "floor is not trusted");
        assert!(assess(ms(t + FIX_TRUST_SECS + 1), Some(false), fix(true, t)).warning.is_some(), "trust expires");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kernel_query_works() {
        assert!(kernel_synced().is_some());
    }
}
