//! When the window client looks for a newer version, and what it does with
//! one by itself (D170). Pure decisions only: `gui.rs` asks these functions,
//! and runs the checks and installs of `update.rs` and `github_update.rs`.
//!
//! * Checks: at start (GitHub only), once after the first connection (the box
//!   first, then GitHub), every 24 hours, and when Help → Check for a newer
//!   version is chosen. Never two at a time.
//! * Found: with Preferences → Updates → Install updates automatically on, a
//!   copy that can replace itself does so; a copy from a .deb, an .rpm or a
//!   Mac disk image gets the checked package in Downloads and the one step left.

use std::path::Path;
use std::time::{Duration, Instant};

/// The time between two checks while the client runs.
pub const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// Why a check starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The client started.
    Start,
    /// The first connection of this run is up.
    Connected,
    /// 24 hours since the last check.
    Timer,
    /// Help → Check for a newer version.
    Asked,
}

/// Where a check asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sources {
    /// The box the client is connected to.
    pub on_box: bool,
    /// The GitHub repository of Preferences → Updates.
    pub github: bool,
}

impl Sources {
    pub fn any(self) -> bool {
        self.on_box || self.github
    }
}

/// Where a check for `t` asks. `check_updates`: Preferences → Updates, ask
/// the box after connecting; `github`: a repository to ask (Preferences and
/// `TAPKVM_UPDATE_FROM_GITHUB`, see `github_update::repo_for`).
pub fn sources(t: Trigger, check_updates: bool, connected: bool, github: bool) -> Sources {
    match t {
        Trigger::Start => Sources { on_box: false, github },
        Trigger::Connected if !check_updates => Sources::default(),
        Trigger::Connected => Sources { on_box: connected, github },
        Trigger::Timer => Sources { on_box: check_updates && connected, github },
        Trigger::Asked => Sources { on_box: connected, github },
    }
}

/// The checks of one run: which are done, and the one in progress.
#[derive(Debug, Clone)]
pub struct Schedule {
    start_done: bool,
    connected_done: bool,
    checking: bool,
    last: Instant,
}

impl Schedule {
    /// A run that started at `now`: the check at start is to do.
    pub fn new(now: Instant) -> Self {
        Self { start_done: false, connected_done: false, checking: false, last: now }
    }

    /// A run with no check at start (the window tests).
    pub fn without_start(now: Instant) -> Self {
        Self { start_done: true, ..Self::new(now) }
    }

    /// The automatic check to start now, if any. Nothing while a check runs.
    pub fn next(&self, now: Instant, connected: bool) -> Option<Trigger> {
        if self.checking {
            return None;
        }
        if !self.start_done {
            return Some(Trigger::Start);
        }
        if connected && !self.connected_done {
            return Some(Trigger::Connected);
        }
        (now.saturating_duration_since(self.last) >= CHECK_EVERY).then_some(Trigger::Timer)
    }

    /// A check for `t` starts at `now` (Asked included). `false`: one runs already.
    pub fn begin(&mut self, t: Trigger, now: Instant) -> bool {
        if self.checking {
            return false;
        }
        match t {
            Trigger::Start => self.start_done = true,
            Trigger::Connected => self.connected_done = true,
            Trigger::Timer | Trigger::Asked => {}
        }
        self.checking = true;
        self.last = now;
        true
    }

    /// The check in progress ended (with or without an answer).
    pub fn end(&mut self) {
        self.checking = false;
    }

    /// The time until the timer check is due (to wake the window).
    pub fn wait(&self, now: Instant) -> Duration {
        CHECK_EVERY.saturating_sub(now.saturating_duration_since(self.last))
    }
}

/// How this copy of the program can be updated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallKind {
    /// The program can write a new copy beside itself and swap it in.
    InPlace,
    /// Installed by a package manager ("apt" or "dnf").
    Package(&'static str),
    /// Inside a Mac app bundle: updated from the signed disk image.
    DiskImage,
    /// The program's folder is not writable for this user (an admin install).
    ReadOnly,
}

impl InstallKind {
    /// From `update::package_manager_of` and a write test of the program's folder.
    pub fn of(manager: Option<&'static str>, folder_writable: bool) -> Self {
        match manager {
            Some("disk-image") => Self::DiskImage,
            Some(m) => Self::Package(m),
            None if folder_writable => Self::InPlace,
            None => Self::ReadOnly,
        }
    }

    /// A package or a disk image: the box's program does not fit it.
    pub fn packaged(self) -> bool {
        matches!(self, Self::Package(_) | Self::DiskImage)
    }
}

/// Can this user make a file in `dir`? (A file is made and removed.)
pub fn folder_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".tapkvm-write-test-{}", std::process::id()));
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// The kind of the program at `exe` (on the system under `root`).
pub fn install_kind_of(exe: &Path, root: &Path) -> InstallKind {
    let manager = crate::update::package_manager_of(exe, root);
    let writable = manager.is_none() && exe.parent().is_some_and(folder_writable);
    InstallKind::of(manager, writable)
}

/// After the box answered: ask GitHub too? When the box has nothing newer
/// (as before), and when the box has one but this copy is from a package or
/// a disk image, which only the GitHub release has.
pub fn ask_github_after_box(box_offers: bool, kind: InstallKind, github: bool) -> bool {
    github && (!box_offers || kind.packaged())
}

/// What to do with an update found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnOffer {
    /// Say it is there (Help → Install update installs it).
    Notify,
    /// Install it (or get the package) now.
    Install,
    /// This version is installed or downloaded in this run already.
    AlreadyDone,
}

/// The decision for an update to `version` found by a check. `asked`: Help →
/// Check for a newer version; `auto`: Install updates automatically;
/// `from_box`: the box offers it (a program, never a package); `done`: the
/// version installed or downloaded in this run.
pub fn on_offer(asked: bool, auto: bool, kind: InstallKind, from_box: bool, version: &str, done: Option<&str>) -> OnOffer {
    if done == Some(version) {
        return OnOffer::AlreadyDone;
    }
    if asked {
        return OnOffer::Install;
    }
    if !auto || kind == InstallKind::ReadOnly || (from_box && kind.packaged()) {
        return OnOffer::Notify;
    }
    OnOffer::Install
}

/// What to do when an install ended well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterInstall {
    /// Close the stream, start the new program, quit this one.
    Relaunch,
    /// Say the new version is installed, with a Restart now action.
    RestartNotice,
    /// The package is downloaded: show the step left in a dialog.
    StepDialog,
    /// The package is downloaded: say so (Help → Install update shows the step).
    StepNotice,
}

/// `replaced`: the program was swapped in place (else a package was
/// downloaded). `asked`: the user chose Check or Install update. `idle`: no
/// stream is open and the user does nothing in the window (no dialog, no
/// sign-in, nothing typed). A background install never closes a stream.
pub fn after_install(replaced: bool, asked: bool, idle: bool) -> AfterInstall {
    match (replaced, asked) {
        (true, true) => AfterInstall::Relaunch,
        (true, false) if idle => AfterInstall::Relaunch,
        (true, false) => AfterInstall::RestartNotice,
        (false, true) => AfterInstall::StepDialog,
        (false, false) => AfterInstall::StepNotice,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_check_asks_the_right_places() {
        // At start there is no box yet: GitHub only, if allowed.
        assert_eq!(sources(Trigger::Start, true, false, true), Sources { on_box: false, github: true });
        assert!(!sources(Trigger::Start, true, false, false).any(), "GitHub off: no check at start");
        // After connecting: the box, then GitHub; nothing if Preferences say no.
        assert_eq!(sources(Trigger::Connected, true, true, true), Sources { on_box: true, github: true });
        assert!(!sources(Trigger::Connected, false, true, true).any());
        // Every 24 hours: the box only while connected.
        assert_eq!(sources(Trigger::Timer, true, false, true), Sources { on_box: false, github: true });
        assert_eq!(sources(Trigger::Timer, true, true, false), Sources { on_box: true, github: false });
        assert_eq!(sources(Trigger::Timer, false, true, true), Sources { on_box: false, github: true });
        // The button asks whatever it can, even with automatic checks off.
        assert_eq!(sources(Trigger::Asked, false, true, true), Sources { on_box: true, github: true });
        assert_eq!(sources(Trigger::Asked, false, false, true), Sources { on_box: false, github: true });
    }

    #[test]
    fn checks_come_at_start_after_connecting_and_every_day_never_two_at_once() {
        let t0 = Instant::now();
        let mut s = Schedule::new(t0);
        assert_eq!(s.next(t0, false), Some(Trigger::Start));
        assert!(s.begin(Trigger::Start, t0));
        assert_eq!(s.next(t0, true), None, "one check at a time");
        assert!(!s.begin(Trigger::Asked, t0), "the button does not start a second one");
        s.end();
        assert_eq!(s.next(t0, false), None, "nothing more until connected");
        assert_eq!(s.next(t0, true), Some(Trigger::Connected));
        assert!(s.begin(Trigger::Connected, t0 + Duration::from_secs(5)));
        s.end();
        assert_eq!(s.next(t0 + Duration::from_secs(60), true), None, "once per run after connecting");
        let day = t0 + Duration::from_secs(5) + CHECK_EVERY;
        assert_eq!(s.next(day - Duration::from_secs(1), true), None);
        assert_eq!(s.wait(day - Duration::from_secs(1)), Duration::from_secs(1));
        assert_eq!(s.next(day, false), Some(Trigger::Timer));
        assert!(s.begin(Trigger::Timer, day));
        assert_eq!(s.next(day, true), None, "the timer check runs");
        s.end();
        assert_eq!(s.next(day + Duration::from_secs(1), true), None, "the next one 24 hours later");
        // The button moves the timer too.
        assert!(s.begin(Trigger::Asked, day + CHECK_EVERY - Duration::from_secs(10)));
        s.end();
        assert_eq!(s.next(day + CHECK_EVERY, true), None);
        // The window tests start with no check at start.
        assert_eq!(Schedule::without_start(t0).next(t0, false), None);
    }

    #[test]
    fn the_install_kind_follows_the_package_manager_and_the_folder() {
        assert_eq!(InstallKind::of(None, true), InstallKind::InPlace);
        assert_eq!(InstallKind::of(None, false), InstallKind::ReadOnly);
        assert_eq!(InstallKind::of(Some("apt"), true), InstallKind::Package("apt"));
        assert_eq!(InstallKind::of(Some("dnf"), false), InstallKind::Package("dnf"));
        assert_eq!(InstallKind::of(Some("disk-image"), true), InstallKind::DiskImage, "never written inside a Mac app");
        let d = std::env::temp_dir().join(format!("tapkvm-auto-kind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert!(folder_writable(&d));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0, "the test file is removed");
        assert!(!folder_writable(&d.join("missing")));
        assert_eq!(install_kind_of(&d.join("tapkvm-client"), &d), InstallKind::InPlace);
        assert_eq!(install_kind_of(Path::new("/Applications/TapKVM.app/Contents/MacOS/tapkvm-client"), &d), InstallKind::DiskImage);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_packaged_copy_asks_github_for_its_package_after_the_box() {
        assert!(ask_github_after_box(false, InstallKind::InPlace, true), "nothing on the box: GitHub");
        assert!(!ask_github_after_box(true, InstallKind::InPlace, true), "the box's program does");
        assert!(ask_github_after_box(true, InstallKind::Package("apt"), true), "a .deb comes from the release");
        assert!(ask_github_after_box(true, InstallKind::DiskImage, true));
        assert!(!ask_github_after_box(false, InstallKind::Package("dnf"), false), "GitHub turned off");
    }

    #[test]
    fn an_update_found_is_installed_by_itself_where_the_client_can() {
        use InstallKind::*;
        // On by default: a copy that can replace itself does, from the box or GitHub.
        assert_eq!(on_offer(false, true, InPlace, true, "9.0.0", None), OnOffer::Install);
        assert_eq!(on_offer(false, true, InPlace, false, "9.0.0", None), OnOffer::Install);
        // Packages and disk images: GitHub's file is downloaded; the box has none.
        assert_eq!(on_offer(false, true, Package("apt"), false, "9.0.0", None), OnOffer::Install);
        assert_eq!(on_offer(false, true, DiskImage, false, "9.0.0", None), OnOffer::Install);
        assert_eq!(on_offer(false, true, Package("dnf"), true, "9.0.0", None), OnOffer::Notify);
        // An admin install: said only; Help → Install update says why it cannot.
        assert_eq!(on_offer(false, true, ReadOnly, false, "9.0.0", None), OnOffer::Notify);
        // Turned off: as before 1.1.7.
        assert_eq!(on_offer(false, false, InPlace, false, "9.0.0", None), OnOffer::Notify);
        // The button installs whatever the preference says.
        assert_eq!(on_offer(true, false, InPlace, true, "9.0.0", None), OnOffer::Install);
        assert_eq!(on_offer(true, false, ReadOnly, true, "9.0.0", None), OnOffer::Install);
        // Never the same version twice in one run.
        assert_eq!(on_offer(false, true, InPlace, false, "9.0.0", Some("9.0.0")), OnOffer::AlreadyDone);
        assert_eq!(on_offer(true, true, Package("apt"), false, "9.0.0", Some("9.0.0")), OnOffer::AlreadyDone);
        assert_eq!(on_offer(false, true, InPlace, false, "9.0.1", Some("9.0.0")), OnOffer::Install);
    }

    #[test]
    fn the_button_relaunches_a_background_install_never_closes_a_stream() {
        use AfterInstall::*;
        // Check or Install update: the new version starts at once (the stream is closed first).
        assert_eq!(after_install(true, true, false), Relaunch);
        assert_eq!(after_install(true, true, true), Relaunch);
        // In the background: a restart only when nothing is going on.
        assert_eq!(after_install(true, false, true), Relaunch);
        assert_eq!(after_install(true, false, false), RestartNotice, "a stream or a dialog is open");
        // A package or a disk image: the step left.
        assert_eq!(after_install(false, true, false), StepDialog);
        assert_eq!(after_install(false, false, true), StepNotice);
        assert_eq!(after_install(false, false, false), StepNotice);
    }
}
