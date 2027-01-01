//! What the client can be told to do (D124): one list for the menu bar, the
//! toolbar and the keyboard, so all three always agree.

use crate::config::{Scaling, VideoDecoding};
use eframe::egui::{Key, Modifiers};

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    // ---- connection
    Disconnect,
    Reconnect,
    Quit,
    // ---- view
    Fullscreen,
    LeaveFullscreen,
    Stats,
    Toolbar,
    StatusBar,
    Scale(Scaling),
    /// What decodes the video on this computer, for each box (D267).
    Decoding(VideoDecoding),
    Smooth,
    Keyframe,
    // ---- snapshots and recordings
    Snapshot,
    OpenSnapshots,
    /// Start or stop recording the picture and sound (D144).
    Record,
    // ---- sound
    Mute,
    VolumeUp,
    VolumeDown,
    // ---- remote control
    TakeControl,
    ReleaseControl,
    /// Relative mouse: the pointer comes back for the menus, and control stays (D237).
    FreePointer,
    TypeClipboard,
    TypeText,
    /// An entry of `kvm_input::SPECIAL_KEYS`.
    Keys(usize),
    Macro(String),
    /// Relative mouse: move the pointer to a known corner again.
    Rehome,
    /// `wake` or `press`.
    Power(&'static str),
    /// Have the box present an `absolute` or a `relative` mouse (D125).
    MouseMode(&'static str),
    /// Picture quality for everyone watching: a level, or `None` = the box chooses (D125).
    Quality(Option<u8>),
    // ---- windows
    Preferences,
    ServerSettings,
    ConnectionDetails,
    Shortcuts,
    About,
    AdminPage,
    /// The switch: the admin page over the internet (D185).
    AdminPageRemote,
    CheckUpdate,
    /// Install the update found by Check for a newer version (D144).
    InstallUpdate,
}

/// A keyboard shortcut of the client itself.
pub struct Shortcut {
    pub mods: Modifiers,
    pub key: Key,
    pub action: Action,
    /// As shown in menus and the shortcut list.
    pub keys: &'static str,
    pub what: &'static str,
    /// Works while this window controls the source. Everything else is then
    /// a key press for the source, not for the client.
    pub in_control: bool,
    /// Only one of several keys for the same action is listed.
    pub listed: bool,
}

/// The physical Ctrl and Alt (Control and Option on a Mac) on every system:
/// egui's `command` is Cmd on a Mac, so it is not part of these.
const CTRL_ALT: Modifiers = Modifiers { alt: true, ctrl: true, shift: false, mac_cmd: false, command: false };

/// Every shortcut. Plain letters only act while the client is not typing
/// into the source or into one of its own text fields.
pub fn shortcuts() -> Vec<Shortcut> {
    let s = |mods, key, action, keys, what| Shortcut { mods, key, action, keys, what, in_control: false, listed: true };
    let n = Modifiers::NONE;
    let c = Modifiers::COMMAND;
    vec![
        s(n, Key::F, Action::Fullscreen, "F", "Full screen on or off (also double-click the picture)"),
        Shortcut { listed: false, ..s(n, Key::F11, Action::Fullscreen, "F11", "Full screen on or off") },
        s(n, Key::Escape, Action::LeaveFullscreen, "Esc", "Leave full screen"),
        s(n, Key::M, Action::Mute, "M", "Mute or unmute"),
        s(n, Key::Plus, Action::VolumeUp, "+", "Volume up"),
        Shortcut { listed: false, ..s(n, Key::Equals, Action::VolumeUp, "=", "Volume up") },
        s(n, Key::Minus, Action::VolumeDown, "−", "Volume down"),
        s(n, Key::S, Action::Stats, "S", "Statistics over the picture"),
        s(n, Key::P, Action::Snapshot, "P", "Save a snapshot of the picture"),
        s(n, Key::R, Action::Record, "R", "Start or stop recording the picture and sound"),
        s(n, Key::F1, Action::Shortcuts, "F1", "This list"),
        s(c, Key::I, Action::ConnectionDetails, "Ctrl+I", "Connection details"),
        s(c, Key::Comma, Action::Preferences, "Ctrl+,", "Preferences"),
        s(c, Key::W, Action::Disconnect, "Ctrl+W", "Disconnect and go back to the server list"),
        s(c, Key::Q, Action::Quit, "Ctrl+Q", "Quit"),
        s(CTRL_ALT, Key::C, Action::TakeControl, "Ctrl+Alt+C", "Take control of the source's keyboard and mouse"),
        Shortcut {
            in_control: true,
            ..s(CTRL_ALT, Key::R, Action::ReleaseControl, "Ctrl+Alt+R", "Give control back (works while controlling)")
        },
        Shortcut {
            in_control: true,
            ..s(CTRL_ALT, Key::M, Action::FreePointer, "Ctrl+Alt+M", "Relative mouse: free the pointer for the menus, or hold it again")
        },
    ]
}

/// This client runs on a Mac: its labels name the Mac's keys.
const MAC: bool = cfg!(target_os = "macos");

#[cfg(test)]
thread_local! {
    /// For the tests: show this thread's labels as on a Mac (true) or a PC (false),
    /// so a Linux run checks what a Mac shows (as_mac).
    static AS_MAC: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the labels name a Mac's keys: this computer's, or a test's choice.
fn mac() -> bool {
    #[cfg(test)]
    if let Some(m) = AS_MAC.with(|c| c.get()) {
        return m;
    }
    MAC
}

/// For the tests: runs `f` with this thread's labels as on a Mac or a PC.
#[cfg(test)]
pub fn as_mac(on: bool, f: impl FnOnce()) {
    struct Reset(Option<bool>);
    impl Drop for Reset {
        fn drop(&mut self) {
            AS_MAC.with(|c| c.set(self.0));
        }
    }
    let _reset = Reset(AS_MAC.with(|c| c.replace(Some(on))));
    f();
}

/// `keys` (written as on Windows and Linux) as this computer's keyboard names
/// them: on a Mac, Ctrl+Alt is Control+Option and the Ctrl of the other
/// shortcuts is Cmd (egui's `command`).
pub fn shown(keys: &str, mods: Modifiers, mac: bool) -> String {
    if !mac {
        return keys.to_string();
    }
    if mods.ctrl
        && mods.alt
        && let Some(rest) = keys.strip_prefix("Ctrl+Alt+")
    {
        return format!("Control+Option+{rest}");
    }
    if mods.command
        && !mods.ctrl
        && let Some(rest) = keys.strip_prefix("Ctrl+")
    {
        return format!("Cmd+{rest}");
    }
    keys.to_string()
}

impl Shortcut {
    /// The keys as this computer names them.
    pub fn label(&self) -> String {
        shown(self.keys, self.mods, mac())
    }
}

/// For the tests: a shortcut written as on Windows and Linux ("Ctrl+Q") as this
/// computer shows it ("Cmd+Q" on a Mac).
#[cfg(test)]
pub fn here(keys: &str) -> String {
    shortcuts().into_iter().find(|s| s.keys == keys).map(|s| s.label()).unwrap_or_else(|| keys.to_string())
}

/// The keys of `a` for a tip or message ("" if it has none).
pub fn keys(a: &Action) -> String {
    keys_for(a).unwrap_or_default()
}

/// The keys shown next to a menu entry or in a tip, if it has a shortcut.
pub fn keys_for(a: &Action) -> Option<String> {
    shortcuts().into_iter().find(|s| s.listed && s.action == *a).map(|s| s.label())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_shortcuts_share_a_key_and_only_ctrl_alt_ones_work_in_control() {
        let all = shortcuts();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!(!(a.key == b.key && a.mods == b.mods), "{} is bound twice", a.keys);
            }
            // While controlling, a plain key or Ctrl+key belongs to the source.
            assert!(!a.in_control || (a.mods.ctrl && a.mods.alt), "{} would be stolen from the source", a.keys);
            assert!(!a.keys.is_empty() && !a.what.is_empty());
        }
        assert!(all.iter().any(|s| s.in_control && s.action == Action::ReleaseControl), "there is always a way out of control");
        assert_eq!(keys_for(&Action::Fullscreen).as_deref(), Some("F"), "the listed key, not its alias");
        assert_eq!(keys_for(&Action::About), None);
        assert_eq!(keys_for(&Action::Quit), Some(shown("Ctrl+Q", Modifiers::COMMAND, mac())));
    }

    /// On a Mac the labels name the Mac's keys (1.0.15: the shortcut list,
    /// menus and tips said Ctrl+Alt+R where the keys are Control+Option+R,
    /// and Ctrl+Q where it is Cmd+Q).
    #[test]
    fn labels_name_this_computers_keys() {
        let label =
            |a: Action, mac| shortcuts().into_iter().find(|s| s.listed && s.action == a).map(|s| shown(s.keys, s.mods, mac)).unwrap();
        assert_eq!(label(Action::ReleaseControl, true), "Control+Option+R");
        assert_eq!(label(Action::TakeControl, true), "Control+Option+C");
        assert_eq!(label(Action::Quit, true), "Cmd+Q");
        assert_eq!(label(Action::Preferences, true), "Cmd+,");
        assert_eq!(label(Action::Fullscreen, true), "F");
        assert_eq!(label(Action::ReleaseControl, false), "Ctrl+Alt+R");
        assert_eq!(label(Action::Quit, false), "Ctrl+Q");
        for s in shortcuts() {
            let mac = shown(s.keys, s.mods, true);
            assert!(!mac.contains("Ctrl") && !mac.contains("Alt"), "{} on a Mac: {mac}", s.keys);
        }
    }

    /// Ctrl+Alt+C and Ctrl+Alt+R are the physical Ctrl key on every system:
    /// egui's `command` is Cmd on a Mac, and the pattern asked for it too, so
    /// on a Mac control couldn't be released with Ctrl+Option+R (1.0.15).
    #[test]
    fn ctrl_alt_shortcuts_match_ctrl_and_alt_on_every_system() {
        let pressed = [
            ("Windows, Linux", Modifiers { alt: true, ctrl: true, shift: false, mac_cmd: false, command: true }),
            ("macOS (Control+Option)", Modifiers { alt: true, ctrl: true, shift: false, mac_cmd: false, command: false }),
        ];
        let ctrl_alt: Vec<_> = shortcuts().into_iter().filter(|s| s.mods.ctrl && s.mods.alt).collect();
        assert!(ctrl_alt.iter().any(|s| s.action == Action::ReleaseControl));
        for s in &ctrl_alt {
            for (system, mods) in pressed {
                assert!(mods.matches_logically(s.mods), "{} doesn't work on {system}", s.keys);
            }
            // Ctrl+Alt without its letter's Cmd: Cmd+Option+R is not it on a Mac.
            let cmd_alt = Modifiers { alt: true, ctrl: false, shift: false, mac_cmd: true, command: true };
            assert!(!cmd_alt.matches_logically(s.mods), "{} taken by Cmd+Option on a Mac", s.keys);
        }
    }
}
