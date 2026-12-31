//! Wi-Fi self-repair (DECISIONS.md D61), run by the root helper (netd).
//!
//! The Pi Zero W's Wi-Fi chip (brcmfmac over SDIO) can hang while the rest of
//! the Pi keeps running, typically on unsteady 5 V. NetworkManager may then
//! still report "connected" while nothing gets through, so the normal
//! reconnect ladder in `netd.rs` never starts. This module adds:
//!
//! 1. **Link check:** every 30 s ping the default gateway. Only counts once a
//!    ping has succeeded this boot (networks that block ping never trigger).
//! 2. **Driver reload** after 90 s without an answer, or when the chip stops
//!    answering `iw` at all: `modprobe -r brcmfmac; modprobe brcmfmac`.
//! 3. **Reboot** after 5 minutes still broken, at most [`MAX_REBOOTS_PER_DAY`]
//!    times in 24 h (recorded in [`REBOOT_LOG`]) so a dead chip can't cause a
//!    boot loop. It waits while packages are installed (D197). It does not restart a box
//!    that another network reaches, and a box that never had Wi-Fi is left alone (D242). The hardware watchdog (D2) covers a frozen system separately.
//!
//! Every automatic step is logged and written to the audit trail as actor
//! "system" (the event carries `audit`; `main.rs` turns it into an entry):
//! the owner asked that anything done without asking is recorded.

use std::time::{Duration, Instant};

pub const LINK_CHECK_EVERY: Duration = Duration::from_secs(30);
pub const RELOAD_AFTER: Duration = Duration::from_secs(90);
pub const REBOOT_AFTER: Duration = Duration::from_secs(300);
pub const MAX_REBOOTS_PER_DAY: usize = 3;
pub const REBOOT_LOG: &str = "/var/lib/tapkvm/netd-reboots";

/// What the repair logic wants done this tick.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    None,
    ReloadDriver,
    Reboot,
    /// Would reboot, but the daily limit is reached.
    RebootRefused,
}

#[derive(Debug, Default)]
pub struct Repair {
    /// A gateway ping has succeeded this boot.
    pub link_seen: bool,
    pub broken_since: Option<Instant>,
    pub reloaded: bool,
    pub reboot_refused: bool,
    /// A reboot waits for the system updates or an update of TapKVM (said once).
    pub reboot_waits: bool,
    pub last_check: Option<Instant>,
}

impl Repair {
    pub fn due(&self, now: Instant) -> bool {
        self.last_check.is_none_or(|t| now.duration_since(t) >= LINK_CHECK_EVERY)
    }

    /// Feed one observation; returns what to do. `link_ok`: the gateway
    /// answered (None = no gateway / not connected, so not judged by ping).
    /// `chip_ok`: the chip answers `iw`.
    pub fn observe(&mut self, now: Instant, link_ok: Option<bool>, chip_ok: bool, reboots_last_day: usize) -> Action {
        self.last_check = Some(now);
        if link_ok == Some(true) {
            self.link_seen = true;
        }
        let broken = !chip_ok || (self.link_seen && link_ok == Some(false));
        if !broken {
            *self = Repair { link_seen: self.link_seen, last_check: self.last_check, ..Default::default() };
            return Action::None;
        }
        let since = *self.broken_since.get_or_insert(now);
        let for_ = now.duration_since(since);
        if for_ >= REBOOT_AFTER {
            if reboots_last_day >= MAX_REBOOTS_PER_DAY {
                if self.reboot_refused {
                    return Action::None;
                }
                self.reboot_refused = true;
                return Action::RebootRefused;
            }
            return Action::Reboot;
        }
        if !self.reloaded && (for_ >= RELOAD_AFTER || !chip_ok && for_ >= LINK_CHECK_EVERY) {
            self.reloaded = true;
            return Action::ReloadDriver;
        }
        Action::None
    }
}

/// Reboot timestamps (unix seconds) within the last 24 h, from the log text.
pub fn recent_reboots(log: &str, now_s: i64) -> Vec<i64> {
    log.lines().filter_map(|l| l.trim().parse::<i64>().ok()).filter(|t| now_s - t < 86_400 && *t <= now_s).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn healthy_link_does_nothing() {
        let mut r = Repair::default();
        let t = Instant::now();
        assert_eq!(r.observe(t, Some(true), true, 0), Action::None);
        assert_eq!(r.observe(t + Duration::from_secs(400), Some(true), true, 0), Action::None);
    }

    #[test]
    fn networks_that_block_ping_never_trigger() {
        let mut r = Repair::default();
        let t = Instant::now();
        for i in 0..20 {
            assert_eq!(r.observe(t + Duration::from_secs(30 * i), Some(false), true, 0), Action::None);
        }
    }

    #[test]
    fn lost_link_reloads_then_reboots() {
        let mut r = Repair::default();
        let t = Instant::now();
        r.observe(t, Some(true), true, 0);
        let s = |n| t + Duration::from_secs(n);
        assert_eq!(r.observe(s(30), Some(false), true, 0), Action::None);
        assert_eq!(r.observe(s(90), Some(false), true, 0), Action::None);
        assert_eq!(r.observe(s(120), Some(false), true, 0), Action::ReloadDriver);
        assert_eq!(r.observe(s(150), Some(false), true, 0), Action::None, "reload only once");
        assert_eq!(r.observe(s(330), Some(false), true, 0), Action::Reboot);
    }

    #[test]
    fn recovery_resets_the_ladder() {
        let mut r = Repair::default();
        let t = Instant::now();
        let s = |n| t + Duration::from_secs(n);
        r.observe(t, Some(true), true, 0);
        r.observe(s(30), Some(false), true, 0);
        assert_eq!(r.observe(s(120), Some(false), true, 0), Action::ReloadDriver);
        assert_eq!(r.observe(s(150), Some(true), true, 0), Action::None);
        assert!(r.broken_since.is_none() && !r.reloaded);
        assert_eq!(r.observe(s(1000), Some(false), true, 0), Action::None, "a new episode starts its own clock");
    }

    #[test]
    fn dead_chip_reloads_quickly_even_without_a_link_history() {
        let mut r = Repair::default();
        let t = Instant::now();
        assert_eq!(r.observe(t, None, false, 0), Action::None);
        assert_eq!(r.observe(t + Duration::from_secs(30), None, false, 0), Action::ReloadDriver);
    }

    #[test]
    fn reboots_are_rate_limited() {
        let mut r = Repair::default();
        let t = Instant::now();
        r.observe(t, None, false, 3);
        assert_eq!(r.observe(t + Duration::from_secs(301), None, false, 3), Action::RebootRefused);
        assert_eq!(r.observe(t + Duration::from_secs(331), None, false, 3), Action::None, "refusal logged once");
    }

    #[test]
    fn reboot_log_window() {
        let now = 1_000_000;
        assert_eq!(recent_reboots("999000\n900000\njunk\n1000500\n", now), vec![999000]);
    }
}
