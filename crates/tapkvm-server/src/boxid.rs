//! Notices when the card runs in another board, and when this device gets another
//! hostname (D193).
//!
//! * **Another board** ([`check_board`]): an audit entry, an event and an alert in the bell
//!   that says what to check. The power pins stay off until an administrator confirms them:
//!   `power.rs` compares [`this_board`] with the board that they were set for.
//! * **Another hostname** ([`Names`]): the new name goes into the links, mDNS and Home
//!   Assistant without a restart. The certificate stays, because the apps know this device
//!   by it.

use crate::app::App;
use crate::board::Facts;
use crate::perm::Perm;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tracing::{info, warn};

const KEY_BOARD: &str = "hw.last_board";
const KEY_NAME: &str = "network.last_hostname";
/// The board that the power pins were set for.
pub const KEY_PINS_BOARD: &str = "power.pins_board";
const POLL: Duration = Duration::from_secs(5);

/// The name of the board or PC, without its revision: a later revision of the same model
/// has the same pins. A system that does not say is "an unknown board", so that a move from
/// or to it counts too.
pub fn label(f: &Facts) -> String {
    let name = if f.model.is_empty() { f.dmi.as_deref().unwrap_or_default() } else { &f.model };
    let name = name.split(" Rev ").next().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() { "an unknown board".into() } else { name }
}

/// The board that this process runs on.
pub fn this_board() -> &'static str {
    static NOW: OnceLock<String> = OnceLock::new();
    NOW.get_or_init(|| label(&Facts::read()))
}

/// The name of the board that config.toml fixes, when this device is a different known one.
pub fn wrong_fixed(fixed: &'static crate::board::Board, by: crate::board::Chosen, f: &Facts) -> Option<&'static str> {
    let real = crate::board::detect(f);
    (by == crate::board::Chosen::Config && real.id != crate::board::GENERIC && real.id != fixed.id).then_some(fixed.name.as_str())
}

/// At start: compare the board with the one of the last run.
pub fn check_board(app: &App, now: &str, wrong_fixed: Option<&str>) {
    let saved = |k: &str| app.db.setting(k).ok().flatten().filter(|v| !v.is_empty());
    // Pins without a board come from a version before D193: they were set on this one.
    if saved(KEY_PINS_BOARD).is_none() || !crate::power::has_pins(app) {
        let _ = app.db.set_setting_quiet(KEY_PINS_BOARD, now);
    }
    let before = saved(KEY_BOARD);
    if before.as_deref() == Some(now) {
        return;
    }
    let _ = app.db.set_setting_quiet(KEY_BOARD, now);
    let Some(before) = before else { return };
    crate::api::audit(app, "system", "-", "hardware.board_changed", &format!("{before} -> {now}"), "ok");
    let pins =
        if crate::power::Settings::load(app).paused.is_some() { " The power buttons are off until you confirm their pins." } else { "" };
    let fixed = wrong_fixed.map(|b| format!(" config.toml still says {b}: change id in [board].")).unwrap_or_default();
    let text = format!(
        "This card now runs in {now}. Before, it was in {before}. Check the video input and the USB keyboard and mouse.{pins}{fixed}"
    );
    warn!("{text}");
    let _ = app.db.notice_alert(Perm::SystemManage.key(), "warn", &text, "board changed");
}

/// A name that can go into links and mDNS.
fn usable(name: &str) -> bool {
    name != "localhost" && crate::localname::valid_domain(name)
}

/// Follows the hostname. A name counts when two polls in a row find it.
pub struct Names {
    known: String,
    next: String,
}

impl Names {
    /// `now`: the hostname at the start, which the server already uses. The last run can have
    /// had another one.
    pub fn new(app: &App, now: &str) -> Self {
        let last = app.db.setting(KEY_NAME).ok().flatten().unwrap_or_default();
        if !last.is_empty() && last != now && usable(now) {
            report(app, &last, now);
        }
        let _ = app.db.set_setting_quiet(KEY_NAME, now);
        Self { known: now.into(), next: String::new() }
    }

    /// One poll. True when the name changed: mDNS then needs the new one.
    pub fn step(&mut self, app: &App, now: &str) -> bool {
        if now == self.known || !usable(now) {
            self.next.clear();
            return false;
        }
        if self.next != now {
            self.next = now.into();
            return false;
        }
        let before = std::mem::replace(&mut self.known, now.into());
        app.set_hostname(now);
        let _ = app.db.set_setting_quiet(KEY_NAME, now);
        report(app, &before, now);
        // Home Assistant, the audit collector and syslog get the new name.
        app.addresses.moved.send_modify(|n| *n += 1);
        true
    }
}

fn report(app: &App, before: &str, now: &str) {
    crate::api::audit(app, "system", "-", "system.hostname_changed", &format!("{before} -> {now}"), "ok");
    let text = format!("The hostname changed from {before} to {now}");
    info!("{text}");
    let _ = app.db.notice_alert(Perm::NetworkManage.key(), "warn", &text, "hostname");
}

/// Background task. It owns the mDNS announcement.
pub async fn run(app: Arc<App>, host: String) {
    let mut announced = crate::mdns::Announced::new(&app, &host);
    // After the first pause, so that the alerts task already listens.
    tokio::time::sleep(POLL).await;
    let (board, by) = crate::board::current_with_source();
    check_board(&app, this_board(), wrong_fixed(board, by, &Facts::read()));
    let mut names = Names::new(&app, &host);
    loop {
        let now = crate::config::hostname();
        if names.step(&app, &now) {
            announced.rename(&app, &now);
        }
        tokio::time::sleep(POLL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::test_app;

    fn facts(model: &str, dmi: Option<&str>) -> Facts {
        Facts { model: model.into(), dmi: dmi.map(Into::into), arch: String::new() }
    }

    #[test]
    fn a_later_revision_is_the_same_board() {
        assert_eq!(label(&facts("Raspberry Pi 3 Model B Rev 1.2", None)), "Raspberry Pi 3 Model B");
        assert_eq!(label(&facts("Raspberry Pi 3 Model B Plus Rev 1.3", None)), "Raspberry Pi 3 Model B Plus");
        assert_eq!(label(&facts("", Some("LENOVO  20XW "))), "LENOVO 20XW");
        // A system that does not say is a board too: a move to or from it counts.
        assert_eq!(label(&facts("", None)), "an unknown board");
    }

    /// Entries with this action, as (actor, target).
    fn audited(app: &App, action: &str) -> Vec<(String, String)> {
        app.db.audit_list(50, None, "").unwrap().into_iter().filter(|e| e.action == action).map(|e| (e.actor, e.target)).collect()
    }
    fn alerts(app: &App) -> Vec<(String, String)> {
        app.db.notices_all().unwrap().into_iter().map(|n| (n.perm, n.title)).collect()
    }

    #[test]
    fn a_new_board_is_noticed_once_and_says_what_to_check() {
        let (app, _rx) = test_app();
        let set = |k: &str| app.db.setting(k).unwrap();
        check_board(&app, "Board A", None);
        check_board(&app, "Board A", None);
        assert!(audited(&app, "hardware.board_changed").is_empty() && alerts(&app).is_empty(), "the first board is no change");
        // Without pins there is nothing to confirm on the next board.
        check_board(&app, "Board B", None);
        assert_eq!(set(KEY_PINS_BOARD).as_deref(), Some("Board B"));
        assert!(!alerts(&app)[0].1.contains("pins"));
        app.db.set_setting("power.button_line", "17").unwrap();
        check_board(&app, "Board C", Some("Board A"));
        check_board(&app, "Board C", Some("Board A"));
        assert_eq!(set(KEY_PINS_BOARD).as_deref(), Some("Board B"), "the pins are still those of B");
        assert_eq!(
            audited(&app, "hardware.board_changed"),
            [("system".into(), "Board B -> Board C".into()), ("system".to_string(), "Board A -> Board B".to_string())]
        );
        let a = alerts(&app);
        assert_eq!((a.len(), a[0].0.as_str()), (1, Perm::SystemManage.key()));
        for word in ["Board B", "Board C", "video input", "USB keyboard", "confirm their pins", "config.toml still says Board A"] {
            assert!(a[0].1.contains(word), "{word}: {}", a[0].1);
        }
    }

    /// The board that someone fixed in config.toml is only wrong when the device is another known one.
    #[test]
    fn a_fixed_board_is_compared_with_the_real_one() {
        use crate::board::{Chosen, by_id, detect};
        let three = facts("Raspberry Pi 3 Model B Rev 1.2", None);
        let zero = detect(&facts("Raspberry Pi Zero 2 W Rev 1.0", None));
        assert_eq!(wrong_fixed(zero, Chosen::Config, &three), Some(zero.name.as_str()));
        assert_eq!(wrong_fixed(detect(&three), Chosen::Config, &three), None);
        assert_eq!(wrong_fixed(zero, Chosen::Detected, &three), None);
        assert_eq!(wrong_fixed(zero, Chosen::Config, &facts("Some New Board", None)), None, "unknown: the choice is right");
        assert!(by_id(crate::board::GENERIC).is_some());
    }

    /// A backup from before D193 does not name the board of its pins.
    #[test]
    fn pins_from_an_old_backup_wait() {
        let (app, _rx) = test_app();
        crate::power::restored(&app.db);
        assert_eq!(app.db.setting(KEY_PINS_BOARD).unwrap(), None, "no pins");
        app.db.set_setting("power.led_line", "22").unwrap();
        crate::power::restored(&app.db);
        assert!(crate::power::Settings::load(&app).paused.is_some());
        app.db.set_setting(KEY_PINS_BOARD, this_board()).unwrap();
        crate::power::restored(&app.db);
        assert!(crate::power::Settings::load(&app).paused.is_none(), "a backup that names its board");
    }

    #[test]
    fn a_new_hostname_is_used_without_a_restart() {
        let (app, _rx) = test_app();
        app.set_hostname("oldbox");
        let mut moved = app.addresses.moved.subscribe();
        let mut n = Names::new(&app, "oldbox");
        assert!(!n.step(&app, "oldbox") && !n.step(&app, "newbox"), "one poll can read a half-written file");
        assert_eq!(app.server_name(), "oldbox");
        assert!(n.step(&app, "newbox") && !n.step(&app, "newbox"));
        assert_eq!(app.server_name(), "newbox");
        assert!(moved.has_changed().unwrap(), "Home Assistant and the collectors get the new name");
        moved.mark_unchanged();
        for bad in ["", "localhost", "two words", "a_b", "-x", "a\nb"] {
            assert!(!n.step(&app, bad) && !n.step(&app, bad), "{bad}");
        }
        assert_eq!(audited(&app, "system.hostname_changed"), [("system".to_string(), "oldbox -> newbox".to_string())]);
        assert_eq!(alerts(&app), [(Perm::NetworkManage.key().to_string(), "The hostname changed from oldbox to newbox".to_string())]);
        // Changed while the server was off.
        drop(Names::new(&app, "newbox"));
        assert_eq!(audited(&app, "system.hostname_changed").len(), 1);
        drop(Names::new(&app, "third"));
        assert_eq!(audited(&app, "system.hostname_changed")[0].1, "newbox -> third");
    }

    /// `[server] name` is the choice of an administrator: the hostname does not replace it.
    #[test]
    fn a_fixed_server_name_stays() {
        let mut cfg = crate::config::Config::default();
        cfg.server.name = "Rack 3".into();
        let (app, _rx) = crate::tests::test_app_with(cfg);
        *app.name.write().unwrap() = "Rack 3".into();
        let mut n = Names::new(&app, "oldbox");
        assert!(!n.step(&app, "newbox") && n.step(&app, "newbox"));
        assert_eq!(app.server_name(), "Rack 3");
    }
}
