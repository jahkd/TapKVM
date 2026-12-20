//! What Android's threads (the Java activity: links, camera frames, pictures)
//! hand the screens, which take it every frame. A camera frame with no code
//! replaces the one before it, so a slow frame never queues the camera's.

use crate::mock::Inbound;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

#[derive(Default)]
pub struct Inbox {
    events: Mutex<Vec<Inbound>>,
}

impl Inbox {
    pub const fn new() -> Self {
        Inbox { events: Mutex::new(Vec::new()) }
    }

    pub fn post(&self, ev: Inbound) {
        let mut v = self.events.lock().unwrap();
        let plain = |e: &Inbound| matches!(e, Inbound::Frame(_, c) if c.is_empty());
        if plain(&ev) {
            v.retain(|e| !plain(e));
        }
        v.push(ev);
    }

    pub fn take(&self) -> Vec<Inbound> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}

/// The app's inbox, and the screens to wake when something arrives.
pub static INBOX: Inbox = Inbox::new();
/// The running loop's context. Android starts the activity again after some
/// changes (navigation mode, a system overlay), with a new loop in the same
/// process (D161); the new one replaces the old.
static REPAINT: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);

pub fn post(ev: Inbound) {
    INBOX.post(ev);
    repaint();
}

/// Draw again (something the screens read has changed).
pub fn repaint() {
    if let Some(c) = REPAINT.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        c.request_repaint();
    }
}

/// A loop starts (android_main): wake its screens when something arrives.
pub fn start(ctx: &eframe::egui::Context) {
    *REPAINT.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx.clone());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::scan::Gray;

    /// Android restarts the activity after some changes, and android_main runs
    /// again with a new loop (D161). Links and camera frames must wake the new
    /// loop: 1.0.18 kept the first loop's context for good.
    #[test]
    fn a_new_loop_is_the_one_woken() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (old, new) = (eframe::egui::Context::default(), eframe::egui::Context::default());
        start(&old);
        start(&new);
        let woken = std::sync::Arc::new(AtomicBool::new(false));
        let w = woken.clone();
        new.set_request_repaint_callback(move |_| w.store(true, Ordering::SeqCst));
        post(Inbound::Link("tapkvm://pair?x".into()));
        assert!(woken.load(Ordering::SeqCst), "the new loop is woken");
        INBOX.take();
    }

    /// Frames without a code are not queued: only the newest is kept; everything else arrives in order.
    #[test]
    fn only_the_newest_plain_frame_waits() {
        let g = |v| Gray { w: 1, h: 1, px: vec![v] };
        let b = Inbox::new();
        b.post(Inbound::Frame(g(1), vec![]));
        b.post(Inbound::Link("tapkvm://a".into()));
        b.post(Inbound::Frame(g(2), vec!["code".into()]));
        b.post(Inbound::Frame(g(3), vec![]));
        b.post(Inbound::Frame(g(4), vec![]));
        b.post(Inbound::CameraDenied);
        assert_eq!(
            b.take(),
            [
                Inbound::Link("tapkvm://a".into()),
                Inbound::Frame(g(2), vec!["code".into()]),
                Inbound::Frame(g(4), vec![]),
                Inbound::CameraDenied
            ]
        );
        assert!(b.take().is_empty());
        post(Inbound::Picture(vec![]));
        assert_eq!(INBOX.take(), [Inbound::Picture(vec![])]);
    }
}

/// The phone's night mode, as the activity reports it (`nativeNight`). The
/// configuration android-activity hands the app was not updated when night mode
/// changed (seen on Android 13): the app stayed light. 0 unknown, 1 no, 2 yes.
static NIGHT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_night(yes: bool) {
    NIGHT.store(if yes { 2 } else { 1 }, Ordering::Relaxed);
    repaint();
}

/// Night mode as the activity last said, if it has.
pub fn night() -> Option<bool> {
    match NIGHT.load(Ordering::Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod night_tests {
    use super::*;

    /// The activity's word wins, and it follows each change.
    #[test]
    fn night_follows_the_activity() {
        set_night(true);
        assert_eq!(night(), Some(true));
        set_night(false);
        assert_eq!(night(), Some(false));
    }
}

#[cfg(test)]
mod palette_tests {
    /// The colours the activity paints behind the system bars are the app's own
    /// backgrounds, in both themes, in the Java code and in the start-up themes.
    #[test]
    fn the_activity_paints_the_app_s_backgrounds() {
        let java = include_str!("../java/org/tapkvm/android/TapKvmActivity.java");
        let day = include_str!("../res/values/themes.xml");
        let night = include_str!("../res/values-night/themes.xml");
        for (dark, xml) in [(false, day), (true, night)] {
            let c = if dark { crate::touch_theme::DARK } else { crate::touch_theme::LIGHT }.background;
            let hex = format!("{:02X}{:02X}{:02X}", c.r(), c.g(), c.b());
            let name = if dark { "DARK_BACKGROUND" } else { "LIGHT_BACKGROUND" };
            assert!(java.contains(&format!("{name} = 0xFF{hex};")), "{name} is not #{hex} in TapKvmActivity.java");
            assert!(xml.contains(&format!("#{hex}")), "the {} theme's background is not #{hex}", if dark { "night" } else { "day" });
        }
    }
}
