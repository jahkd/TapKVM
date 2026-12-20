//! How long admin-page sign-ins last (DECISIONS.md D56).
//!
//! Three times the admin can set, each within limits that keep the SOC 2
//! session controls meaningful (an idle session always ends; elevation always
//! expires within an hour):
//!
//! * **session length**: the longest a browser sign-in lasts (new sign-ins);
//! * **idle sign-out**: ends a browser session after this much inactivity
//!   (applies at once, also to open sessions);
//! * **elevated time**: how long "serious" actions stay unlocked after
//!   re-entering the password or a code (applies at once; running elevations
//!   are shortened, never lengthened).

use crate::app::App;
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const MAX_HOURS_RANGE: (u32, u32) = (1, 24);
pub const IDLE_MINUTES_RANGE: (u32, u32) = (5, 120);
pub const ELEVATED_MINUTES_RANGE: (u32, u32) = (5, 60);
pub const IDLE_DEFAULT: u32 = 30;
pub const ELEVATED_DEFAULT: u32 = 20;
/// Desktop and TV app sign-ins (device tokens), in days (G25, D115): at
/// most a year, so a lost TV or laptop doesn't stay signed in forever, and
/// 90 days unless the config file or the admin says otherwise.
pub const APP_TOKEN_DAYS_RANGE: (u32, u32) = (1, 365);
pub const APP_TOKEN_DAYS_DEFAULT: u32 = 90;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTimes {
    pub max_hours: u32,
    pub idle_minutes: u32,
    pub elevated_minutes: u32,
    /// How long a desktop/TV app stays signed in (G25). Absent (0) from older
    /// clients: the current value is kept.
    #[serde(default)]
    pub app_token_days: u32,
}

impl SessionTimes {
    /// The defaults: session length from the config file (`server.web_session_hours`).
    pub fn defaults(app: &App) -> Self {
        Self {
            max_hours: app.cfg.server.web_session_hours.clamp(MAX_HOURS_RANGE.0, MAX_HOURS_RANGE.1),
            idle_minutes: IDLE_DEFAULT,
            elevated_minutes: ELEVATED_DEFAULT,
            app_token_days: app.cfg.server.device_token_days.clamp(APP_TOKEN_DAYS_RANGE.0, APP_TOKEN_DAYS_RANGE.1),
        }
    }

    pub fn load(app: &App) -> Self {
        let d = Self::defaults(app);
        let c = |v: u32, (lo, hi): (u32, u32)| v.clamp(lo, hi);
        Self {
            max_hours: c(app.setting_u32("session.max_hours", d.max_hours), MAX_HOURS_RANGE),
            idle_minutes: c(app.setting_u32("session.idle_minutes", d.idle_minutes), IDLE_MINUTES_RANGE),
            elevated_minutes: c(app.setting_u32("session.elevated_minutes", d.elevated_minutes), ELEVATED_MINUTES_RANGE),
            app_token_days: c(app.setting_u32("session.app_token_days", d.app_token_days), APP_TOKEN_DAYS_RANGE),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let chk = |v: u32, (lo, hi): (u32, u32), what: &str, unit: &str| {
            if (lo..=hi).contains(&v) { Ok(()) } else { Err(format!("{what} must be {lo}–{hi} {unit}")) }
        };
        chk(self.max_hours, MAX_HOURS_RANGE, "Session length", "hours")?;
        chk(self.idle_minutes, IDLE_MINUTES_RANGE, "Idle sign-out", "minutes")?;
        chk(self.elevated_minutes, ELEVATED_MINUTES_RANGE, "Elevated time", "minutes")?;
        chk(self.app_token_days, APP_TOKEN_DAYS_RANGE, "App sign-ins", "days")?;
        if self.idle_minutes > self.max_hours * 60 {
            return Err("Idle sign-out cannot be longer than the session".into());
        }
        Ok(())
    }

    pub fn save(&self, app: &App) -> anyhow::Result<()> {
        app.db.set_setting("session.max_hours", &self.max_hours.to_string())?;
        app.db.set_setting("session.idle_minutes", &self.idle_minutes.to_string())?;
        app.db.set_setting("session.elevated_minutes", &self.elevated_minutes.to_string())?;
        app.db.set_setting("session.app_token_days", &self.app_token_days.to_string())?;
        Ok(())
    }

    /// Push the idle and elevation times into the session store.
    pub fn apply(&self, app: &App) {
        app.sessions
            .set_timings(Duration::from_secs(self.idle_minutes as u64 * 60), Duration::from_secs(self.elevated_minutes as u64 * 60));
    }

    pub fn ttl_secs(&self) -> i64 {
        self.max_hours as i64 * 3600
    }

    /// Lifetime of a new desktop/TV app sign-in; tokens already issued keep theirs.
    pub fn app_token_secs(&self) -> i64 {
        self.app_token_days as i64 * 86_400
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits() {
        let ok = SessionTimes { max_hours: 12, idle_minutes: 30, elevated_minutes: 20, app_token_days: 365 };
        assert!(ok.validate().is_ok());
        for bad in [
            SessionTimes { max_hours: 0, ..ok.clone() },
            SessionTimes { max_hours: 48, ..ok.clone() },
            SessionTimes { idle_minutes: 1, ..ok.clone() },
            SessionTimes { idle_minutes: 600, ..ok.clone() },
            SessionTimes { elevated_minutes: 120, ..ok.clone() },
            SessionTimes { app_token_days: 0, ..ok.clone() },
            SessionTimes { app_token_days: 1000, ..ok.clone() },
            SessionTimes { max_hours: 1, idle_minutes: 90, ..ok.clone() },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }
}
