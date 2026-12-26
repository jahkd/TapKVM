//! Notices when the card runs in another board, and when this device gets another
//! hostname (D193).
//!
//! * **Another board** ([`check_board`]): an audit entry, an event and an alert in the bell
//!   that says what to check. The power pins stay off until an administrator confirms them:
//!   `power.rs` compares [`this_board`] with the board that they were set for.
//!   The same model with another serial number is a copied card ([`serial`]): a warning, and
//!   everything continues to work.
//! * **Another hostname** ([`Names`]): the new name goes into the links, mDNS and Home
//!   Assistant without a restart. The certificate stays, because the apps know this device
//!   by it.

use crate::app::App;
use crate::board::Facts;
use crate::perm::Perm;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tracing::{info, warn};

pub const KEY_BOARD: &str = "hw.last_board";
/// A digest of the serial number of the last device: the number itself is nobody's business.
const KEY_DEVICE: &str = "hw.last_device";
const KEY_NAME: &str = "network.last_hostname";
/// The board that the power pins were set for.
pub const KEY_PINS_BOARD: &str = "power.pins_board";
const POLL: Duration = Duration::from_secs(5);
/// How many polls wait for the root helper before the board is compared without its answer.
const HELPER_POLLS: u8 = 12;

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

/// The serial number of this device below `root` (`/`): the device tree of a board, or the
/// firmware of a PC. `None` when there is none, when only root can read it, or when the maker
/// left the same filler in every device: then two devices cannot be told apart.
pub fn serial(root: &std::path::Path) -> Option<String> {
    let real = |s: String| {
        let s = s.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_lowercase();
        let id: String = s.chars().filter(char::is_ascii_alphanumeric).collect();
        let filler = ["default", "filled", "none", "unknown", "serial", "123456789", "0123456", "03000200040005000006000700080009"];
        let same = id.chars().all(|c| id.starts_with(c));
        (id.len() >= 6 && !same && !filler.iter().any(|f| id.contains(f))).then_some(s)
    };
    ["proc/device-tree/serial-number", "sys/class/dmi/id/product_uuid", "sys/class/dmi/id/product_serial"]
        .iter()
        .find_map(|p| std::fs::read_to_string(root.join(p)).ok().and_then(real))
}

/// What the database keeps of a serial number.
fn digest_of(serial: &str) -> String {
    crate::auth::token_hash(&format!("tapkvm device {serial}"))[..16].to_string()
}

/// The digest of [`serial`] below `root`. The root helper runs this too: on a PC, only root
/// can read the number.
pub fn digest(root: &std::path::Path) -> Option<String> {
    serial(root).map(|s| digest_of(&s))
}

/// The digest of this device: read here, else from the root helper. `None`: the helper does
/// not answer now, so ask again. An older helper refuses the request: then there is no digest.
async fn device(app: &App, root: &std::path::Path) -> Option<Option<String>> {
    if let Some(d) = digest(root) {
        return Some(Some(d));
    }
    if !app.netd.enabled() {
        return Some(None);
    }
    let r = tokio::time::timeout(POLL, app.netd.request(&crate::netctl::NetdRequest::DeviceDigest)).await.ok()?.ok()?;
    let real = |d: &&str| d.len() == 16 && d.bytes().all(|c| c.is_ascii_hexdigit());
    Some(r.data["digest"].as_str().filter(|_| r.ok).filter(real).map(Into::into))
}

/// One poll of the check at start. `left`: the polls that can still wait for the root helper,
/// 0 when the check is done.
async fn check_step(app: &App, root: &std::path::Path, left: &mut u8) {
    if *left == 0 {
        return;
    }
    *left -= 1;
    let Some(digest) = device(app, root).await.or((*left == 0).then_some(None)) else { return };
    *left = 0;
    let (board, by) = crate::board::current_with_source();
    check_board(app, this_board(), digest.as_deref(), wrong_fixed(board, by, &Facts::read()));
}

/// The name of the board that config.toml fixes, when this device is a different known one.
pub fn wrong_fixed(fixed: &'static crate::board::Board, by: crate::board::Chosen, f: &Facts) -> Option<&'static str> {
    let real = crate::board::detect(f);
    (by == crate::board::Chosen::Config && real.id != crate::board::GENERIC && real.id != fixed.id).then_some(fixed.name.as_str())
}

/// At start: compare the board with the one of the last run. `digest`: [`digest`] of this device.
pub fn check_board(app: &App, now: &str, digest: Option<&str>, wrong_fixed: Option<&str>) {
    let saved = |k: &str| app.db.setting(k).ok().flatten().filter(|v| !v.is_empty());
    // Pins without a board come from a version before D193: they were set on this one.
    if saved(KEY_PINS_BOARD).is_none() || !crate::power::has_pins(app) {
        let _ = app.db.set_setting_quiet(KEY_PINS_BOARD, now);
    }
    let before = saved(KEY_BOARD);
    // A copied card: the same model, another device. Without a number to compare nothing is said.
    let other = digest.is_some_and(|d| saved(KEY_DEVICE).is_some_and(|b| b != d));
    if let Some(d) = digest.filter(|d| saved(KEY_DEVICE).as_deref() != Some(*d)) {
        let _ = app.db.set_setting_quiet(KEY_DEVICE, d);
    }
    if before.as_deref() == Some(now) {
        if other {
            crate::api::audit(app, "system", "-", "hardware.board_changed", &format!("{now} -> another {now}"), "ok");
            warn_of_a_copy(app, now);
        }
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
    warn_of_a_copy(app, now);
}

/// Two devices with the same data have the same certificate, sign-ins and tunnel.
/// Only a warning: after a moved card or a restore on a new device everything is right.
fn warn_of_a_copy(app: &App, now: &str) {
    let text = format!(
        "The data of this device was in another device before. Never run the old device or a copy of this card at the same time: the apps cannot tell them apart. For a second device, run setup-pi.sh --reset on one of them. This device: {now}"
    );
    warn!("{text}");
    let _ = app.db.notice_alert(Perm::SystemManage.key(), "warn", &text, "device copy");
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
    let mut left = HELPER_POLLS;
    let mut names = Names::new(&app, &host);
    loop {
        check_step(&app, std::path::Path::new("/"), &mut left).await;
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
        let about = |app: &App| alerts(app).into_iter().filter(|(_, t)| t.starts_with("This card now runs in")).collect::<Vec<_>>();
        check_board(&app, "Board A", None, None);
        check_board(&app, "Board A", None, None);
        assert!(audited(&app, "hardware.board_changed").is_empty() && alerts(&app).is_empty(), "the first board is no change");
        // Without pins there is nothing to confirm on the next board.
        check_board(&app, "Board B", None, None);
        assert_eq!(set(KEY_PINS_BOARD).as_deref(), Some("Board B"));
        assert!(!about(&app)[0].1.contains("pins"));
        app.db.set_setting("power.button_line", "17").unwrap();
        check_board(&app, "Board C", None, Some("Board A"));
        check_board(&app, "Board C", None, Some("Board A"));
        assert_eq!(set(KEY_PINS_BOARD).as_deref(), Some("Board B"), "the pins are still those of B");
        assert_eq!(
            audited(&app, "hardware.board_changed"),
            [("system".into(), "Board B -> Board C".into()), ("system".to_string(), "Board A -> Board B".to_string())]
        );
        let a = about(&app);
        assert_eq!((a.len(), a[0].0.as_str()), (1, Perm::SystemManage.key()));
        for word in ["Board B", "Board C", "video input", "USB keyboard", "confirm their pins", "config.toml still says Board A"] {
            assert!(a[0].1.contains(word), "{word}: {}", a[0].1);
        }
    }

    /// A copied card in a second device of the same model (D193 covers another model).
    #[test]
    fn a_copied_card_is_noticed_once_and_locks_nothing() {
        let (app, _rx) = test_app();
        let copies = |app: &App| alerts(app).into_iter().filter(|(_, t)| t.contains("copy of this card")).count();
        check_board(&app, "Board A", Some(&digest_of("1000aaaa")), None);
        check_board(&app, "Board A", Some(&digest_of("1000aaaa")), None);
        // A start that cannot read the number is no other device.
        check_board(&app, "Board A", None, None);
        assert_eq!((copies(&app), audited(&app, "hardware.board_changed").len()), (0, 0));
        app.db.set_setting(crate::tunnel::KEY_ENABLED, "1").unwrap();
        check_board(&app, "Board A", Some(&digest_of("1000bbbb")), None);
        check_board(&app, "Board A", Some(&digest_of("1000bbbb")), None);
        assert_eq!(audited(&app, "hardware.board_changed"), [("system".to_string(), "Board A -> another Board A".to_string())]);
        assert_eq!(copies(&app), 1);
        let (perm, text) = alerts(&app).remove(0);
        assert_eq!(perm, Perm::SystemManage.key());
        assert!(text.contains("--reset") && text.chars().count() <= 300, "the bell cuts the text: {text}");
        assert!(crate::tunnel::enabled(&app), "remote access stays on");
        let kept: String = app.db.all_settings().unwrap().into_iter().map(|(_, v)| v).collect();
        assert!(!kept.contains("1000bbbb"), "the serial number itself is not stored");
        // Another model says it too, also when no number can be read.
        let (app, _rx) = test_app();
        check_board(&app, "Board A", None, None);
        check_board(&app, "Board B", None, None);
        assert_eq!(copies(&app), 1);
        assert_eq!(audited(&app, "hardware.board_changed").len(), 1, "one entry for one change");
    }

    /// On a PC only root can read the number: the digest comes from the root helper, which can
    /// start later than the server. An older helper refuses the request.
    #[tokio::test]
    async fn a_copied_disk_of_a_pc_is_noticed_with_the_root_helper() {
        use crate::netctl::NetdResponse;
        use crate::tests::FakeNetd;
        let root = crate::testtmp::dir("boxid-pc");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let sock = |name: &str| crate::testtmp::dir(&format!("fn-{name}")).join("n.sock");
        let app_with = |name: &str| {
            let mut cfg = crate::config::Config::default();
            cfg.network.netd_socket = sock(name).to_string_lossy().into_owned();
            crate::tests::test_app_with(cfg).0
        };
        let copies = |app: &App| alerts(app).into_iter().filter(|(_, t)| t.contains("copy of this card")).count();
        let app = app_with("boxid-late");
        app.db.set_setting(KEY_BOARD, this_board()).unwrap();
        app.db.set_setting(KEY_DEVICE, &digest_of("pc-one")).unwrap();
        let mut left = HELPER_POLLS;
        check_step(&app, &root, &mut left).await;
        assert_eq!((left, copies(&app)), (HELPER_POLLS - 1, 0), "the helper is not there yet");
        let n = FakeNetd::start("boxid-late", |_| NetdResponse::ok(serde_json::json!({ "digest": digest_of("pc-two") })));
        assert_eq!(n.path, sock("boxid-late"));
        check_step(&app, &root, &mut left).await;
        check_step(&app, &root, &mut left).await;
        assert_eq!((left, copies(&app), n.sent("device_digest").len()), (0, 1, 1));
        assert_eq!(app.db.setting(KEY_DEVICE).unwrap(), Some(digest_of("pc-two")));
        // Nothing to compare: no warning, no wait, and the last digest stays.
        let refusal = r#"bad request: unknown variant `device_digest`"#;
        for (name, answer) in [
            ("boxid-old", NetdResponse::err(refusal)),
            ("boxid-none", NetdResponse::ok(serde_json::json!({ "digest": null }))),
            ("boxid-odd", NetdResponse::ok(serde_json::json!({ "digest": "PF2ABCDE" }))),
        ] {
            let _n = FakeNetd::start(name, move |_| answer.clone());
            let app = app_with(name);
            app.db.set_setting(KEY_BOARD, this_board()).unwrap();
            app.db.set_setting(KEY_DEVICE, &digest_of("pc-one")).unwrap();
            let mut left = HELPER_POLLS;
            check_step(&app, &root, &mut left).await;
            assert_eq!((left, copies(&app)), (0, 0), "{name}");
            assert_eq!(app.db.setting(KEY_DEVICE).unwrap(), Some(digest_of("pc-one")), "{name}");
        }
        // A helper that never answers does not hold the check of the board.
        let app = app_with("boxid-never");
        app.db.set_setting(KEY_BOARD, "Another board").unwrap();
        let mut left = HELPER_POLLS;
        for _ in 0..HELPER_POLLS {
            check_step(&app, &root, &mut left).await;
        }
        assert_eq!((left, copies(&app)), (0, 1));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The helper reads the number and says only the digest.
    #[test]
    fn the_digest_does_not_have_the_serial_number() {
        let root = crate::testtmp::dir("boxid-digest");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(digest(&root), None);
        let dmi = root.join("sys/class/dmi/id");
        std::fs::create_dir_all(&dmi).unwrap();
        std::fs::write(dmi.join("product_serial"), "PF2ABCDE\n").unwrap();
        let d = digest(&root).unwrap();
        assert!(d.len() == 16 && d == digest_of("pf2abcde") && !d.contains("pf2abcde"), "{d}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_serial_number_comes_from_the_board_or_the_firmware() {
        let root = crate::testtmp::dir("boxid-serial");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(serial(&root), None, "a system that has none");
        let put = |p: &str, t: &str| {
            let p = root.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        for filler in ["", "To Be Filled By O.E.M.", "Default string", "0000000000000000", "FFFFFFFF", "System Serial Number"] {
            put("sys/class/dmi/id/product_serial", filler);
            assert_eq!(serial(&root), None, "{filler:?}");
        }
        put("sys/class/dmi/id/product_uuid", "03000200-0400-0500-0006-000700080009\n");
        assert_eq!(serial(&root), None, "the same in many PCs");
        put("sys/class/dmi/id/product_serial", "PF2ABCDE\n");
        assert_eq!(serial(&root).as_deref(), Some("pf2abcde"));
        put("proc/device-tree/serial-number", "10000000a1b2c3d4\0");
        assert_eq!(serial(&root).as_deref(), Some("10000000a1b2c3d4"));
        let _ = std::fs::remove_dir_all(&root);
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
