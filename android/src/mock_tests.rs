//! The screens without a phone: drawn at phone and tablet sizes, tapped by
//! their labels, read back from what was drawn (as the desktop's ui_tests.rs).

use super::*;
use std::sync::{Arc, Mutex};
use tapkvm_proto::Control;

/// Text drawn in the last frame: what it says, where, and the area it may show in.
struct Txt {
    text: String,
    rect: Rect,
    clip: Rect,
}

impl Txt {
    fn visible(&self) -> bool {
        self.clip.intersects(self.rect)
    }
}

fn collect(shape: &egui::Shape, clip: Rect, out: &mut Vec<Txt>) {
    match shape {
        egui::Shape::Text(t) => out.push(Txt { text: t.galley.text().to_string(), rect: t.visual_bounding_rect(), clip }),
        egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, clip, out)),
        _ => {}
    }
}

/// A phone (or tablet) of `w`×`h` dp, with its own clock.
struct Phone {
    ctx: egui::Context,
    t: f64,
    size: Vec2,
    dark: bool,
    /// Text that the app put on the clipboard (Copy, Cut).
    copied: Vec<String>,
}

impl Phone {
    fn new(w: f32, h: f32) -> Self {
        Self { ctx: egui::Context::default(), t: 1.0, size: Vec2::new(w, h), dark: false, copied: Vec::new() }
    }

    fn frame(&mut self, m: &mut Mock, events: Vec<egui::Event>) -> Vec<Txt> {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: 1.0 / 60.0,
            focused: true,
            events,
            ..Default::default()
        };
        let dark = self.dark;
        let mut out = self.ctx.run_ui(input, |ui| {
            let p = touch_theme::apply(ui, dark);
            let full = ui.max_rect();
            m.ui(ui, &p, dark, full, full);
        });
        self.t += 1.0 / 60.0;
        for c in &out.platform_output.commands {
            if let egui::OutputCommand::CopyText(t) = c {
                self.copied.push(t.clone());
            }
        }
        // Nothing paints these frames; the font textures are not needed.
        out.textures_delta.clear();
        let mut v = Vec::new();
        out.shapes.iter().for_each(|c| collect(&c.shape, c.clip_rect, &mut v));
        v
    }

    /// Frames until the animations are over (0.6 s).
    fn settle(&mut self, m: &mut Mock) -> Vec<Txt> {
        let mut v = Vec::new();
        for _ in 0..36 {
            v = self.frame(m, vec![]);
        }
        v
    }

    /// Nobody touches the phone for `secs`.
    fn wait(&mut self, m: &mut Mock, secs: f64) -> Vec<Txt> {
        self.t += secs;
        self.settle(m)
    }

    /// Frames until `ok` holds, for work on other threads (a real box answering): at most 15 s.
    fn until(&mut self, m: &mut Mock, what: &str, ok: impl Fn(&Mock, &[Txt]) -> bool) -> Vec<Txt> {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            let v = self.settle(m);
            if ok(m, &v) {
                return v;
            }
            assert!(std::time::Instant::now() < end, "timed out waiting for {what}: {:?}", texts(&v));
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Type on the phone's keyboard into the field that has it.
    fn type_text(&mut self, m: &mut Mock, s: &str) -> Vec<Txt> {
        self.frame(m, vec![egui::Event::Text(s.into())]);
        self.settle(m)
    }

    fn tap_at(&mut self, m: &mut Mock, pos: Pos2) -> Vec<Txt> {
        let button =
            |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        self.frame(m, vec![egui::Event::PointerMoved(pos), button(true)]);
        self.frame(m, vec![button(false)]);
        self.frame(m, vec![egui::Event::PointerGone]);
        self.settle(m)
    }

    /// Hold the topmost visible text that reads `label` (egui reads a long touch as a
    /// right-click).
    fn hold(&mut self, m: &mut Mock, label: &str) -> Vec<Txt> {
        let seen = self.settle(m);
        let Some(t) = seen.iter().rev().find(|t| t.text == label && t.visible()) else {
            panic!("no {label:?} on the screen: {:?}", texts(&seen));
        };
        let pos = t.rect.intersect(t.clip).center();
        let button =
            |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
        self.frame(m, vec![egui::Event::PointerMoved(pos), button(true)]);
        self.frame(m, vec![button(false)]);
        self.frame(m, vec![egui::Event::PointerGone]);
        self.settle(m)
    }

    /// Tap the topmost visible text that reads `label`.
    fn tap(&mut self, m: &mut Mock, label: &str) -> Vec<Txt> {
        let seen = self.settle(m);
        let Some(t) = seen.iter().rev().find(|t| t.text == label && t.visible()) else {
            panic!("no {label:?} on the screen: {:?}", texts(&seen));
        };
        let at = t.rect.intersect(t.clip).center();
        self.tap_at(m, at)
    }

    /// Swipe at `at` (content moves by `delta`) until `label` shows; it must be reachable.
    fn reach(&mut self, m: &mut Mock, label: &str, at: Pos2, delta: Vec2) -> Vec<Txt> {
        for _ in 0..40 {
            let v = self.settle(m);
            if shows(&v, label) {
                return v;
            }
            let wheel = egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Default::default(),
            };
            self.frame(m, vec![egui::Event::PointerMoved(at), wheel]);
        }
        panic!("{label:?} can't be reached by scrolling at {at:?}: {:?}", texts(&self.settle(m)));
    }

    /// Android's back gesture (winit gives it as BrowserBack).
    fn back(&mut self, m: &mut Mock) -> Vec<Txt> {
        self.key(m, egui::Key::BrowserBack)
    }

    fn key(&mut self, m: &mut Mock, key: egui::Key) -> Vec<Txt> {
        let ev = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        self.frame(m, vec![ev(true)]);
        self.frame(m, vec![ev(false)]);
        self.settle(m)
    }
}

fn texts(v: &[Txt]) -> Vec<&str> {
    v.iter().filter(|t| t.visible()).map(|t| t.text.as_str()).collect()
}

fn shows(v: &[Txt], s: &str) -> bool {
    v.iter().any(|t| t.visible() && t.text == s)
}

/// Text that runs past the edge of the area it is drawn in (cut off), or past the screen.
fn cut_off(v: &[Txt], screen: Vec2) -> Vec<String> {
    v.iter()
        .filter(|t| t.visible() && !t.text.trim().is_empty())
        .filter(|t| t.rect.left() < t.clip.left() - 1.0 || t.rect.right() > t.clip.right() + 1.0 || t.rect.right() > screen.x + 1.0)
        .map(|t| format!("{:?} at {:.0}–{:.0} (room {:.0}–{:.0})", t.text, t.rect.left(), t.rect.right(), t.clip.left(), t.clip.right()))
        .collect()
}

/// A box that is real for the app, with the stream replaced by a channel the test reads.
fn with_real_box(m: &mut Mock) -> (Arc<Mutex<live::Stats>>, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let (send, rx) = tokio::sync::mpsc::unbounded_channel();
    let stats = Arc::new(Mutex::new(live::Stats { state: "Connected".into(), role: "admin".into(), ..Default::default() }));
    let frame = Arc::new(Mutex::new(Some(live::Frame { w: 4, h: 2, rgba: vec![128; 4 * 2 * 4], seq: 1 })));
    m.boxes.push(("Pi".into(), "pi.lan".into(), Status::Online, None));
    let idx = m.boxes.len() - 1;
    m.real = Some(Real {
        idx,
        addr: "pi.lan".into(),
        fp: "ab".repeat(32),
        user: String::new(),
        pass: String::new(),
        totp: String::new(),
        signing: None,
        token: Some("tok".into()),
        live: Some(live::Live { frame, stats: stats.clone(), send }),
        tex: None,
        tex_seq: 0,
        tunnel: None,
    });
    m.screen = Screen::Box(idx);
    (stats, rx)
}

fn sent(rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>) -> Vec<Control> {
    let mut v = Vec::new();
    while let Ok(s) = rx.try_recv() {
        v.push(serde_json::from_str(&s).unwrap_or_else(|e| panic!("{s} is not a protocol message: {e}")));
    }
    v
}

fn kvm(stats: &Arc<Mutex<live::Stats>>, available: bool, you: bool) {
    let mut s = stats.lock().unwrap();
    s.kvm_available = available;
    s.you = you;
}

const SIZES: [(f32, f32); 6] = [(360.0, 640.0), (412.0, 915.0), (915.0, 412.0), (600.0, 960.0), (800.0, 1280.0), (1280.0, 800.0)];

/// Every screen, on small and large phones and tablets, upright and on their
/// side, light and dark: nothing is cut off or runs off the screen.
#[test]
fn every_screen_fits_phones_and_tablets_in_both_themes() {
    for (w, h) in SIZES {
        for dark in [false, true] {
            let at = format!("{w}×{h} {}", if dark { "dark" } else { "light" });
            let mut m = Mock::new(vec![]);
            let mut ph = Phone::new(w, h);
            ph.dark = dark;
            let v = ph.settle(&mut m);
            for want in ["Your boxes", "Rack DVR", "Office PC", "Add a box"] {
                assert!(shows(&v, want), "{at}: list without {want:?}: {:?}", texts(&v));
            }
            let mut bad = cut_off(&v, ph.size);
            m.drawer = true;
            // Every entry can be reached, by scrolling on a phone held sideways.
            let v = ph.reach(&mut m, "About TapKVM client", Pos2::new(60.0, h / 2.0), Vec2::new(0.0, -120.0));
            assert!(shows(&v, "Theme") || shows(&v, "Preferences…"), "{at}: drawer: {:?}", texts(&v));
            bad.extend(cut_off(&v, ph.size).into_iter().map(|s| format!("drawer: {s}")));
            m.drawer = false;
            m.screen = Screen::Box(0);
            let v = ph.settle(&mut m);
            assert!(shows(&v, "Take control"), "{at}: box screen: {:?}", texts(&v));
            bad.extend(cut_off(&v, ph.size).into_iter().map(|s| format!("box: {s}")));
            m.open(Sheet::More);
            let v = ph.settle(&mut m);
            assert!(shows(&v, "VIEW") && shows(&v, "Full screen"), "{at}: More: {:?}", texts(&v));
            bad.extend(cut_off(&v, ph.size).into_iter().map(|s| format!("More: {s}")));
            assert!(bad.is_empty(), "{at}: cut off:\n{}", bad.join("\n"));
        }
    }
}

/// Back closes what is open, one thing at a time, then goes up to the list.
#[test]
fn back_closes_what_is_open_then_goes_up() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    ph.tap(&mut m, "Open");
    assert!(m.screen == Screen::Box(0));
    ph.tap(&mut m, "Take control");
    m.full = true;
    m.open(Sheet::Text);
    // The text field has the keyboard: Back closes the keyboard first.
    ph.tap(&mut m, "Text or password");
    assert!(ph.ctx.memory(|mem| mem.focused()).is_some(), "the field has the keyboard");
    ph.back(&mut m);
    assert!(ph.ctx.memory(|mem| mem.focused()).is_none() && m.sheet == Some(Sheet::Text), "keyboard closed, sheet still open");
    // Escape on a hardware keyboard does the same (egui drops the focus on it before the app looks).
    ph.tap(&mut m, "Text or password");
    ph.key(&mut m, egui::Key::Escape);
    assert!(ph.ctx.memory(|mem| mem.focused()).is_none() && m.sheet == Some(Sheet::Text), "Escape: keyboard closed, sheet still open");
    ph.back(&mut m);
    assert!(m.sheet.is_none(), "then the sheet");
    ph.back(&mut m);
    assert!(!m.full && m.control, "then full screen");
    ph.back(&mut m);
    assert!(!m.control && m.screen == Screen::Box(0), "then control");
    ph.back(&mut m);
    assert!(m.screen == Screen::List, "then up to the list");
}

/// The phone turns sideways while a box's picture is open, unless that is turned off.
#[test]
fn landscape_while_a_box_is_open_unless_turned_off() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    assert!(!m.wants_landscape());
    ph.tap(&mut m, "Open");
    assert!(m.wants_landscape(), "watching a box");
    ph.back(&mut m);
    assert!(!m.wants_landscape(), "back on the list");
    ph.tap(&mut m, "Open");
    m.open(Sheet::More);
    ph.tap(&mut m, "Landscape when watching");
    assert!(!m.wants_landscape(), "turned off in More › View");
}

/// Ctrl, Alt, Shift and Win stay on until a key uses them (as the web preview):
/// Ctrl, then Alt, then Del is Ctrl+Alt+Del.
#[test]
fn sticky_modifiers_stay_on_until_a_key_uses_them() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    m.screen = Screen::Box(0);
    m.control = true;
    m.keyboard = true;
    ph.tap(&mut m, "Ctrl");
    assert!(m.sticky.contains("ControlLeft"), "Ctrl stays on: {:?}", m.sticky);
    ph.tap(&mut m, "Alt");
    assert_eq!(m.sticky.iter().copied().collect::<Vec<_>>(), ["AltLeft", "ControlLeft"]);
    ph.tap(&mut m, "Ctrl");
    assert_eq!(m.sticky.iter().copied().collect::<Vec<_>>(), ["AltLeft"], "a second tap turns it off");
    // Del is further along the bar, which scrolls sideways.
    let bar = ph.settle(&mut m).into_iter().find(|t| t.text == "Esc").unwrap().rect.center();
    ph.reach(&mut m, "Del", Pos2::new(200.0, bar.y), Vec2::new(-120.0, 0.0));
    assert_eq!(m.sticky.len(), 1, "scrolling the bar presses nothing");
    ph.tap(&mut m, "Del");
    assert!(m.sticky.is_empty(), "used by Del: {:?}", m.sticky);
}

/// In full screen the one bar hides after 4 s without a touch, and a tap on the picture brings it back.
#[test]
fn the_full_screen_bar_hides_and_a_tap_brings_it_back() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(915.0, 412.0);
    m.screen = Screen::Box(0);
    m.open(Sheet::More);
    let v = ph.tap(&mut m, "Full screen");
    assert!(m.full && shows(&v, "Exit full screen"), "{:?}", texts(&v));
    let v = ph.wait(&mut m, 5.0);
    assert!(!shows(&v, "Exit full screen"), "hidden after 5 s: {:?}", texts(&v));
    let v = ph.tap_at(&mut m, Pos2::new(457.0, 150.0));
    assert!(shows(&v, "Exit full screen"), "back after a tap: {:?}", texts(&v));
    ph.tap(&mut m, "Exit full screen");
    assert!(!m.full);
}

/// On a real box the buttons follow the box (`kvm_state`), as on the desktop:
/// an account that may not take control is told so and nothing is sent; when
/// it may, Take control asks the box, and "You control" shows once the box agrees.
#[test]
fn control_of_a_real_box_follows_the_box() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    let (stats, mut rx) = with_real_box(&mut m);
    let v = ph.tap(&mut m, "Take control");
    assert!(sent(&mut rx).is_empty(), "nothing asked of a box that refuses");
    assert!(!m.control && v.iter().any(|t| t.text.contains("may not use it")), "says why, in the chip: {:?}", texts(&v));
    let v = ph.wait(&mut m, 5.0);
    assert!(shows(&v, "Watching"), "then the chip says who controls: {:?}", texts(&v));
    kvm(&stats, true, false);
    let v = ph.tap(&mut m, "Take control");
    assert_eq!(sent(&mut rx), [Control::KvmTake]);
    assert!(!m.control && shows(&v, "Asking the box for control…"), "not until the box agrees: {:?}", texts(&v));
    kvm(&stats, true, true);
    let v = ph.settle(&mut m);
    assert!(m.control && shows(&v, "You control") && shows(&v, "Release"), "{:?}", texts(&v));
    ph.tap(&mut m, "Release");
    assert_eq!(sent(&mut rx), [Control::KvmRelease]);
    // Another device took over: the phone is watching again.
    kvm(&stats, true, false);
    let v = ph.settle(&mut m);
    assert!(!m.control && shows(&v, "Watching"), "{:?}", texts(&v));
}

/// Leaving a real box gives control back and ends its stream (as Disconnect on the desktop).
#[test]
fn leaving_a_real_box_gives_control_back_and_ends_the_stream() {
    for how in ["Servers (disconnect)", "Back"] {
        let mut m = Mock::new(vec![]);
        let mut ph = Phone::new(412.0, 915.0);
        let (stats, mut rx) = with_real_box(&mut m);
        kvm(&stats, true, true);
        ph.settle(&mut m);
        assert!(m.control);
        if how == "Back" {
            ph.back(&mut m);
            assert_eq!(sent(&mut rx), [Control::KvmRelease], "{how}: control given back first");
            // The box agrees in the same frame as the next Back: that Back leaves, it takes nothing.
            kvm(&stats, true, false);
            ph.back(&mut m);
            assert!(sent(&mut rx).is_empty(), "{how}: no kvm_take on the way out");
        } else {
            m.open(Sheet::More);
            ph.reach(&mut m, how, Pos2::new(206.0, 700.0), Vec2::new(0.0, -120.0));
            ph.tap(&mut m, how);
            assert_eq!(sent(&mut rx), [Control::KvmRelease], "{how}");
        }
        assert!(m.screen == Screen::List, "{how}");
        assert!(
            matches!(rx.try_recv(), Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)),
            "{how}: the stream is closed, not left running"
        );
    }
}

/// A tap on the picture in control is a left click where it was tapped.
#[test]
fn a_tap_on_the_picture_is_a_click_there() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(915.0, 412.0);
    let (stats, mut rx) = with_real_box(&mut m);
    m.landscape = false;
    // Stretch: the picture fills the area, so a quarter across is x 0.25.
    m.scaling = 0;
    kvm(&stats, true, true);
    let v = ph.settle(&mut m);
    assert!(m.control, "{:?}", texts(&v));
    sent(&mut rx);
    // The picture is left of the 200 dp rail.
    ph.tap_at(&mut m, Pos2::new((915.0 - 200.0) / 4.0, 412.0 * 0.75));
    let got = sent(&mut rx);
    let buttons: Vec<u8> = got
        .iter()
        .map(|c| match c {
            Control::KvmPointer { x, y, buttons, .. } => {
                assert!((x - 0.25).abs() < 0.02 && (y - 0.75).abs() < 0.02, "{c:?}");
                *buttons
            }
            _ => panic!("{c:?}"),
        })
        .collect();
    assert_eq!(buttons, [0, 1, 0], "move, press, release");
}

/// The password is not kept: closing the sign-in sheet forgets it, however it is closed.
#[test]
fn the_password_is_forgotten_when_the_sign_in_sheet_closes() {
    for how in ["Later", "Back"] {
        let mut m = Mock::new(vec![]);
        let mut ph = Phone::new(412.0, 915.0);
        with_real_box(&mut m);
        m.screen = Screen::List;
        let r = m.real.as_mut().unwrap();
        r.token = None;
        r.live = None;
        r.pass = "secret".into();
        m.open(Sheet::SignIn);
        if how == "Back" {
            ph.back(&mut m);
        } else {
            ph.tap(&mut m, how);
        }
        assert!(m.sheet.is_none(), "{how}");
        assert_eq!(m.real.as_ref().unwrap().pass, "", "{how}: the password is gone");
    }
}

/// At first contact, a box that reports another fingerprint than the one it
/// presented can't be accepted: something in between answered for it.
#[test]
fn a_different_fingerprint_cannot_be_accepted() {
    for (said, accepted) in [("cd".repeat(32), false), (tls::pretty(&"ab".repeat(32)), true), (String::new(), true)] {
        let mut m = Mock::new(vec![]);
        let mut ph = Phone::new(412.0, 915.0);
        let slot: Contact = Arc::new(Mutex::new(Some(Ok(("Pi".into(), 1, "ab".repeat(32), said.clone())))));
        m.contact = Some(("pi.lan".into(), slot));
        m.open(Sheet::Trust);
        let v = ph.settle(&mut m);
        assert!(shows(&v, "Accept"), "{:?}", texts(&v));
        ph.tap(&mut m, "Accept");
        assert_eq!(m.real.is_some(), accepted, "reported {said:?}");
        assert_eq!(m.boxes.len(), if accepted { 3 } else { 2 }, "reported {said:?}");
    }
}

/// The keyboard request is kept while the same field has focus: egui drops it
/// on some frames, and Android then hides and shows the keyboard many times a second.
#[test]
fn the_keyboard_request_stays_while_the_same_field_has_focus() {
    let ime = egui::output::IMEOutput {
        purpose: Default::default(),
        rect: Rect::from_min_size(Pos2::ZERO, Vec2::splat(10.0)),
        cursor_rect: Rect::NOTHING,
        should_interrupt_composition: false,
    };
    let (a, b) = (Id::unique("a"), Id::unique("b"));
    let mut kept = None;
    assert_eq!(steady_ime(&mut kept, Some(a), Some(ime), 1.0), Some(ime));
    assert_eq!(steady_ime(&mut kept, Some(a), None, 1.1), Some(ime), "dropped for a frame: kept");
    assert_eq!(steady_ime(&mut kept, Some(b), None, 1.2), Some(ime), "moving to another field: kept");
    assert_eq!(steady_ime(&mut kept, Some(b), Some(ime), 1.25), Some(ime), "the new field asks");
    assert_eq!(steady_ime(&mut kept, Some(a), None, 1.3), Some(ime), "and back: still kept");
    let c = Id::unique("c");
    assert_eq!(steady_ime(&mut kept, Some(c), None, 1.31 + IME_GRACE), None, "a field that never asks: closes");
    assert_eq!(steady_ime(&mut kept, Some(a), Some(ime), 2.0), Some(ime));
    // A tap on a button beside the field: no focus while the finger is down, then back.
    assert_eq!(steady_ime(&mut kept, None, None, 2.1), Some(ime), "finger down on Show: kept");
    assert_eq!(steady_ime(&mut kept, None, None, 2.2), Some(ime));
    assert_eq!(steady_ime(&mut kept, Some(a), None, 2.3), Some(ime), "focus back: the keyboard never closed");
    assert_eq!(steady_ime(&mut kept, None, None, 3.0), Some(ime), "focus gone: a moment's grace");
    assert_eq!(steady_ime(&mut kept, None, None, 3.01 + IME_GRACE), None, "then the keyboard closes");
    assert_eq!(steady_ime(&mut kept, Some(a), None, 3.5), None, "and stays closed");
}

/// The picture sizes: stretch fills the area, fit shows it all, fill covers the area; all keep the centre.
#[test]
fn picture_sizes_fit_fill_and_stretch() {
    let r = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(400.0, 300.0));
    let pic = Vec2::new(160.0, 90.0);
    assert_eq!(fit(r, pic, 0), r);
    let f = fit(r, pic, 1);
    assert!(r.expand(0.01).contains_rect(f) && (f.width() - 400.0).abs() < 0.01, "fit: {f:?}");
    let c = fit(r, pic, 2);
    assert!(c.expand(0.01).contains_rect(r) && (c.height() - 300.0).abs() < 0.01, "fill: {c:?}");
    for x in [f, c] {
        assert!((x.width() / x.height() - 16.0 / 9.0).abs() < 0.01 && (x.center() - r.center()).length() < 0.01, "{x:?}");
    }
    // Actual size: the picture's own size, one source pixel per screen pixel (1.0.18: a fixed 244 dp box).
    let a = fit(r, pic, 3);
    assert_eq!((a.size(), a.center()), (pic, r.center()));
}

/// Picture size opens the four choices with the current one marked (1.0.18
/// changed it on each tap, so reaching one meant cycling through the others);
/// the released app starts at Fit, which keeps the picture's shape.
#[test]
fn picture_size_is_a_choice_that_starts_at_fit() {
    let mut m = Mock::real(vec![]);
    let (_stats, _rx) = with_real_box(&mut m);
    assert_eq!(m.scaling, 1, "Fit to window");
    let mut ph = Phone::new(412.0, 915.0);
    m.open(Sheet::More);
    ph.tap(&mut m, "Picture size");
    assert_eq!(m.sheet, Some(Sheet::PictureSize), "a list, not a cycle");
    let v = ph.settle(&mut m);
    for o in ["Stretch to window", "Fit to window", "Fill window (crop)", "Actual size (1:1)"] {
        assert!(shows(&v, o), "{o}: {:?}", texts(&v));
    }
    assert!(shows(&v, "Selected"), "the current one is marked: {:?}", texts(&v));
    ph.tap(&mut m, "Fill window (crop)");
    assert_eq!((m.scaling, m.sheet), (2, None), "chosen, and the sheet closed");
}

fn toast(m: &Mock) -> String {
    m.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default()
}

/// Adding a box, as a person does it against a stand-in box: type its address,
/// check the certificate (the box reports the same), accept, sign in, open it:
/// the stream signs in with the token the box gave.
#[test]
fn adding_a_box_checks_its_certificate_signs_in_and_opens_it() {
    use crate::fake_server::{Reply, Server, greet, until_closed};
    let fp = Arc::new(Mutex::new(String::new()));
    let f2 = fp.clone();
    let s = Server::start(move |r| {
        if r.is("GET", "/api/info") {
            Reply::json(200, serde_json::json!({"name": "Pi", "protocol": 1, "fingerprint": f2.lock().unwrap().clone()}))
        } else if r.is("POST", "/api/login") && r.json()["password"] == "pw" {
            Reply::json(200, serde_json::json!({"token": "dev-token", "user": "ann", "role": "admin"}))
        } else if r.is("POST", "/api/login") {
            Reply::json(401, serde_json::json!({"error": "wrong username or password"}))
        } else if r.is("GET", "/api/stream") {
            Reply::ws(|ws| {
                assert_eq!(greet(ws, "1.0.17"), "dev-token", "the stream signs in with the box's token");
                until_closed(ws);
            })
        } else {
            Reply::json(404, serde_json::json!({}))
        }
    });
    *fp.lock().unwrap() = s.fingerprint.clone();
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    ph.tap(&mut m, "Address, e.g. tapkvm.lan or host:8443");
    ph.type_text(&mut m, &format!("https://{}/", s.addr));
    ph.tap(&mut m, "Add");
    let v = ph.until(&mut m, "the certificate", |_, v| shows(v, "The box reports the same fingerprint."));
    assert!(shows(&v, "Pi · protocol 1") && shows(&v, &tls::pretty(&s.fingerprint)), "{:?}", texts(&v));
    ph.tap(&mut m, "Accept");
    assert_eq!(m.boxes.len(), 3);
    assert!(m.address.is_empty(), "the field is emptied");
    let v = ph.settle(&mut m);
    assert!(shows(&v, "Sign in to Pi"), "{:?}", texts(&v));
    ph.tap(&mut m, "Username");
    ph.type_text(&mut m, "ann");
    ph.tap(&mut m, "Password");
    ph.type_text(&mut m, "wrong");
    ph.tap(&mut m, "Sign in");
    ph.until(&mut m, "the refusal", |_, v| v.iter().any(|t| t.text.contains("wrong username or password")));
    // Retyped: the field still holds the wrong one; select all of it first.
    m.real.as_mut().unwrap().pass = "pw".into();
    ph.tap(&mut m, "Sign in");
    ph.until(&mut m, "the token", |m, _| m.sheet.is_none());
    let r = m.real.as_ref().unwrap();
    assert_eq!((r.token.as_deref(), r.pass.as_str()), (Some("dev-token"), ""), "token kept in memory, password gone");
    assert!(m.boxes[2].2 == Status::Online && toast(&m) == "Signed in to Pi", "{}", toast(&m));
    m.screen = Screen::Box(2);
    ph.until(&mut m, "the stream", |m, _| m.real_live().is_some_and(|lv| lv.stats.lock().unwrap().state == "Connected"));
    let v = ph.settle(&mut m);
    assert!(v.iter().any(|t| t.text.contains("box 1.0.17 · Connected")), "the overlay while no picture came: {:?}", texts(&v));
    ph.back(&mut m);
    assert!(m.real.as_ref().unwrap().live.is_none(), "left: the stream ends");
}

/// An address where no box answers says so, and the sheet closes.
#[test]
fn an_address_where_nobody_answers_says_so() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    ph.tap(&mut m, "Address, e.g. tapkvm.lan or host:8443");
    ph.type_text(&mut m, &format!("127.0.0.1:{port}"));
    ph.tap(&mut m, "Add");
    ph.until(&mut m, "the error", |_, v| v.iter().any(|t| t.text.starts_with("Could not reach 127.0.0.1:")));
    ph.tap(&mut m, "Close");
    assert!(m.sheet.is_none() && m.real.is_none() && m.boxes.len() == 2);
}

/// Every entry of More does what it says (the desktop's View, Control, Sound and File menus).
#[test]
fn every_entry_of_more_does_what_it_says() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(800.0, 1280.0);
    m.screen = Screen::Box(0);
    let more = |ph: &mut Phone, m: &mut Mock, label: &str| {
        m.open(Sheet::More);
        ph.reach(m, label, Pos2::new(400.0, 900.0), Vec2::new(0.0, -120.0));
        ph.tap(m, label)
    };
    let v = more(&mut ph, &mut m, "Picture size");
    assert!(m.scaling == 1 && shows(&v, "Fit to window"), "{:?}", texts(&v));
    more(&mut ph, &mut m, "Smooth when resized");
    assert!(!m.smooth);
    more(&mut ph, &mut m, "Statistics");
    let v = ph.settle(&mut m);
    assert!(m.stats && v.iter().any(|t| t.text.starts_with("H.264 1920×1080")), "{:?}", texts(&v));
    more(&mut ph, &mut m, "Stream quality");
    assert_eq!(m.quality, 1);
    for (row, says) in [
        ("Refresh the picture", "Asked the box for a new keyframe"),
        ("Type the clipboard", "The box types the clipboard on the source"),
        ("Macros", "Macros: the box's saved ones"),
        ("Reset the pointer position", "Pointer moved to the corner"),
        ("Wake over the network", "Wake-on-LAN sent"),
        ("Press the power button…", "Asks before pressing (Server settings)"),
        ("Save snapshot", "Saved to Pictures/TapKVM"),
        ("Connection details…", "Server, version, encryption, fingerprint"),
        ("Server settings…", "Connection, Picture, Sound, Keyboard and mouse"),
        ("Open the box's admin page", "Opens the browser"),
    ] {
        more(&mut ph, &mut m, row);
        assert_eq!(toast(&m), says, "{row}");
    }
    more(&mut ph, &mut m, "Mouse type");
    assert!(m.relative);
    more(&mut ph, &mut m, "Mute");
    assert!(m.muted);
    more(&mut ph, &mut m, "Start recording");
    m.sheet = None;
    let v = ph.settle(&mut m);
    assert!(m.recording && shows(&v, "● REC"), "{:?}", texts(&v));
    more(&mut ph, &mut m, "Stop recording");
    assert!(!m.recording && toast(&m) == "Saved to Movies/TapKVM");
    // "Take control" is also on the bar under the sheet: scroll to the row after it first.
    m.open(Sheet::More);
    // The sheet is still scrolled down from the last entry: up.
    ph.reach(&mut m, "Send keys", Pos2::new(400.0, 900.0), Vec2::new(0.0, 120.0));
    ph.tap(&mut m, "Take control");
    assert!(m.control && m.sheet.is_none());
    more(&mut ph, &mut m, "Send keys");
    assert!(m.sheet == Some(Sheet::Keys));
    more(&mut ph, &mut m, "Type text…");
    assert!(m.sheet == Some(Sheet::Text));
}

/// The Keys sheet sends a combination; the Text sheet types what was entered and forgets it.
#[test]
fn keys_and_text_sheets_send_and_close() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    m.screen = Screen::Box(0);
    m.control = true;
    m.open(Sheet::Keys);
    ph.tap(&mut m, "Ctrl+Alt+Del");
    assert!(m.sheet.is_none() && toast(&m) == "Sent Ctrl+Alt+Del (6 key events)", "{}", toast(&m));
    m.open(Sheet::Text);
    ph.tap(&mut m, "Text or password");
    ph.type_text(&mut m, "hello");
    ph.tap(&mut m, "Send");
    assert!(m.sheet.is_none() && m.text.is_empty() && toast(&m) == "Typed 5 characters", "{}", toast(&m));
    m.open(Sheet::Text);
    ph.tap(&mut m, "Cancel");
    assert!(m.sheet.is_none());
}

/// The drawer: the theme, the app's entries, the boxes, the diagnostics.
#[test]
fn the_drawer_sets_the_theme_and_opens_boxes() {
    let mut m = Mock::new(vec!["openh264 decoder: ok".into()]);
    let mut ph = Phone::new(412.0, 915.0);
    for (l, c) in [("Dark", Some(true)), ("Light", Some(false)), ("Auto", None)] {
        m.drawer = true;
        ph.tap(&mut m, l);
        assert_eq!(m.choice, c, "{l}");
    }
    for (row, says) in [
        ("Preferences…", "Preferences: the desktop's own settings"),
        ("Check for a newer version", "Asking the box, then GitHub…"),
        ("Keyboard shortcuts", "Shortcuts work with a hardware keyboard"),
        ("About TapKVM client", "TapKVM client for Android (mock)"),
    ] {
        m.drawer = true;
        ph.reach(&mut m, row, Pos2::new(100.0, 600.0), Vec2::new(0.0, -120.0));
        ph.tap(&mut m, row);
        assert!(!m.drawer && toast(&m) == says, "{row}: {}", toast(&m));
    }
    m.drawer = true;
    ph.reach(&mut m, "Diagnostics", Pos2::new(100.0, 600.0), Vec2::new(0.0, -120.0));
    ph.tap(&mut m, "Diagnostics");
    let v = ph.reach(&mut m, "openh264 decoder: ok", Pos2::new(100.0, 600.0), Vec2::new(0.0, -120.0));
    assert!(shows(&v, "openh264 decoder: ok"));
    // The scrim closes it; a box in its list opens that box.
    ph.tap_at(&mut m, Pos2::new(400.0, 400.0));
    assert!(!m.drawer);
    m.drawer = true;
    ph.reach(&mut m, "Rack DVR", Pos2::new(100.0, 300.0), Vec2::new(0.0, 120.0));
    let v = ph.settle(&mut m);
    let row = v.iter().rev().find(|t| t.text == "Rack DVR" && t.visible() && t.rect.left() < 300.0).unwrap().rect.center();
    ph.tap_at(&mut m, row);
    assert!(!m.drawer && m.screen == Screen::Box(0));
}

/// A box that is off: Connect tries, and it comes online; a double tap on the picture is full screen.
#[test]
fn connect_then_a_double_tap_for_full_screen() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    ph.tap(&mut m, "Connect");
    assert!(m.boxes[1].2 == Status::Connecting);
    ph.wait(&mut m, 3.0);
    assert!(m.boxes[1].2 == Status::Online);
    m.screen = Screen::Box(1);
    ph.settle(&mut m);
    let at = Pos2::new(206.0, 300.0);
    let button =
        |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    ph.frame(&mut m, vec![egui::Event::PointerMoved(at), button(true)]);
    ph.frame(&mut m, vec![button(false)]);
    ph.frame(&mut m, vec![button(true)]);
    ph.frame(&mut m, vec![button(false)]);
    ph.settle(&mut m);
    assert!(m.full, "double tap");
}

// ------------------------------------------------------------ pairing codes

const FP: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn pair_link(host: &str, code: &str, fp: &str) -> String {
    format!("tapkvm://pair?host={host}&code={code}&fp={fp}")
}

/// A stand-in box that pairs code 123456; what it was sent is kept.
fn pair_box() -> crate::fake_server::Server {
    use crate::fake_server::{Reply, Server};
    Server::start(|r| {
        if r.is("GET", "/api/info") {
            Reply::json(200, serde_json::json!({"name": "Rack Pi", "protocol": 1, "tunnel": "kvm.example.com"}))
        } else if r.is("POST", "/api/pair") && r.json()["code"] == "123456" {
            Reply::json(200, serde_json::json!({"token": "pair-token", "user": "tv", "role": "viewer"}))
        } else if r.is("POST", "/api/pair") {
            Reply::json(401, serde_json::json!({"error": "invalid or expired pairing code"}))
        } else {
            Reply::json(404, serde_json::json!({}))
        }
    })
}

/// The pairing link pasted into Add a box: the pairing sheet shows the box,
/// its code and the certificate pinned from it; Pair adds the box, signed in.
#[test]
fn a_pasted_pairing_link_pairs_with_the_box() {
    let s = pair_box();
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    ph.tap(&mut m, "Address, e.g. tapkvm.lan or host:8443");
    ph.type_text(&mut m, &pair_link(&s.addr, "123456", &s.fingerprint));
    let v = ph.tap(&mut m, "Add");
    assert!(m.sheet == Some(Sheet::Pair) && m.contact.is_none(), "paired, not added by address");
    assert!(m.address.is_empty(), "the field is emptied");
    for want in ["Pair with this box", "123 456", &s.addr, &tls::pretty(&s.fingerprint)] {
        assert!(shows(&v, want), "{want:?}: {:?}", texts(&v));
    }
    ph.tap(&mut m, "Pair");
    ph.until(&mut m, "the box's answer", |m, _| m.sheet.is_none());
    assert_eq!(toast(&m), "Paired with Rack Pi");
    assert_eq!((m.boxes[2].0.as_str(), m.boxes[2].1.as_str()), ("Rack Pi", s.addr.as_str()));
    assert!(m.boxes[2].2 == Status::Online);
    let r = m.real.as_ref().unwrap();
    assert_eq!((r.idx, r.fp.as_str(), r.token.as_deref()), (2, s.fingerprint.as_str(), Some("pair-token")));
    let sent = s.requests().into_iter().find(|r| r.is("POST", "/api/pair")).unwrap().json();
    assert_eq!(sent["device"], serde_json::json!({"name": DEVICE_NAME, "platform": "android"}));
    // The box opens with its token: no password was asked for.
    assert!(m.pairing.is_none() && m.address.is_empty());
}

/// A refused code says why; the sheet stays for another try, and Cancel closes it.
#[test]
fn a_refused_pairing_says_why() {
    let s = pair_box();
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    m.receive(Inbound::Link(pair_link(&s.addr, "999999", &s.fingerprint)), ph.t);
    ph.tap(&mut m, "Pair");
    ph.until(&mut m, "the refusal", |_, v| v.iter().any(|t| t.text.contains("wrong, used or expired")));
    assert!(m.sheet == Some(Sheet::Pair) && m.real.is_none());
    ph.tap(&mut m, "Cancel");
    assert!(m.sheet.is_none() && m.pairing.is_none() && m.boxes.len() == 2);
}

/// A link opened from another app (the phone's camera app reads the QR code) starts pairing;
/// a broken one says what is wrong and adds nothing.
#[test]
fn a_link_from_another_app_starts_pairing() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    ph.settle(&mut m);
    m.receive(Inbound::Link(pair_link("tapkvm.lan", "12", FP)), ph.t);
    assert!(m.sheet.is_none() && toast(&m).contains("6 digits"), "{}", toast(&m));
    m.receive(Inbound::Link(pair_link("tapkvm.lan", "123456", FP)), ph.t);
    let v = ph.settle(&mut m);
    assert!(m.sheet == Some(Sheet::Pair) && shows(&v, "tapkvm.lan:443"), "{:?}", texts(&v));
    // Pasted, a broken link is reported too, never taken for an address.
    m.sheet = None;
    ph.settle(&mut m);
    ph.tap(&mut m, "Address, e.g. tapkvm.lan or host:8443");
    ph.type_text(&mut m, "tapkvm://pair?host=x");
    ph.tap(&mut m, "Add");
    assert!(m.contact.is_none() && m.sheet.is_none() && toast(&m).contains("6 digits"), "{}", toast(&m));
}

/// The camera runs only while the scanner is open; a code it reads opens pairing.
#[test]
fn the_scanner_reads_a_code_with_the_camera() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    let v = ph.tap(&mut m, "Scan pairing code");
    assert_eq!(std::mem::take(&mut m.requests), [Request::Camera(true)]);
    assert!(shows(&v, "Starting the camera…"), "{:?}", texts(&v));
    let view = scan::Gray { w: 48, h: 64, px: vec![90; 48 * 64] };
    m.receive(Inbound::Frame(view.clone(), vec![]), ph.t);
    let v = ph.settle(&mut m);
    assert!(shows(&v, "Point the camera at the code.") && !shows(&v, "Starting the camera…"), "{:?}", texts(&v));
    assert!(m.preview_tex.is_some(), "the camera's view is shown");
    // Another QR code: said under the view, and scanning goes on.
    m.receive(Inbound::Frame(view.clone(), vec!["https://example.com".into()]), ph.t);
    let v = ph.settle(&mut m);
    assert!(shows(&v, "This is not a TapKVM pairing code.") && m.sheet == Some(Sheet::Scan), "{:?}", texts(&v));
    assert!(m.requests.is_empty(), "the camera stays on");
    m.receive(Inbound::Frame(view.clone(), vec!["junk".into(), pair_link("tapkvm.lan", "123456", FP)]), ph.t);
    ph.settle(&mut m);
    assert!(m.sheet == Some(Sheet::Pair) && m.pairing.as_ref().unwrap().0.code == "123456");
    assert_eq!(std::mem::take(&mut m.requests), [Request::Camera(false)], "the camera stops");
    // A frame still on its way after that changes nothing.
    m.receive(Inbound::Frame(view, vec![pair_link("other.lan", "654321", FP)]), ph.t);
    assert_eq!(m.pairing.as_ref().unwrap().0.host, "tapkvm.lan:443");
}

/// Back, Cancel or the drawer's entry: the camera starts and stops with the scanner.
#[test]
fn the_camera_stops_with_the_scanner() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    m.drawer = true;
    ph.reach(&mut m, "Scan pairing code", Pos2::new(100.0, 600.0), Vec2::new(0.0, -120.0));
    let row = ph.settle(&mut m).into_iter().rev().find(|t| t.text == "Scan pairing code" && t.visible()).unwrap().rect.center();
    ph.tap_at(&mut m, row);
    assert!(!m.drawer && m.sheet == Some(Sheet::Scan));
    ph.back(&mut m);
    ph.tap(&mut m, "Scan pairing code");
    ph.tap(&mut m, "Cancel");
    assert_eq!(
        std::mem::take(&mut m.requests),
        [Request::Camera(true), Request::Camera(false), Request::Camera(true), Request::Camera(false)]
    );
}

/// No camera (access refused, or it failed): it says so, and a picture of the code works instead.
#[test]
fn without_the_camera_a_picture_of_the_code_works() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    ph.tap(&mut m, "Scan pairing code");
    m.receive(Inbound::CameraFailed("in use by another app".into()), ph.t);
    let v = ph.settle(&mut m);
    assert!(v.iter().any(|t| t.text.contains("could not start: in use by another app")), "{:?}", texts(&v));
    m.receive(Inbound::CameraDenied, ph.t);
    let v = ph.settle(&mut m);
    assert!(v.iter().any(|t| t.text.starts_with("Camera access is off for TapKVM.")), "{:?}", texts(&v));
    m.requests.clear();
    ph.tap(&mut m, "Choose a picture");
    assert_eq!(m.requests, [Request::PickPicture]);
    m.receive(Inbound::Picture(vec![]), ph.t);
    let v = ph.settle(&mut m);
    assert!(shows(&v, "There is no QR code in that picture."), "{:?}", texts(&v));
    m.receive(Inbound::Picture(vec![pair_link("tapkvm.lan", "123456", FP)]), ph.t);
    ph.settle(&mut m);
    assert!(m.sheet == Some(Sheet::Pair));
    // A picture shared to TapKVM from another app, with no scanner open: a toast.
    m.sheet = None;
    ph.settle(&mut m);
    m.receive(Inbound::Picture(vec![]), ph.t);
    assert_eq!(toast(&m), "There is no QR code in that picture.");
    // One that could not be opened says so, not that it has no code.
    m.receive(Inbound::PictureUnreadable, ph.t);
    assert_eq!(toast(&m), "That picture could not be opened.");
}

/// The scanner and pairing sheets fit every screen, light and dark.
#[test]
fn the_scanner_and_pairing_sheets_fit_every_screen() {
    for (w, h) in SIZES {
        for dark in [false, true] {
            let mut m = Mock::new(vec![]);
            let mut ph = Phone::new(w, h);
            ph.dark = dark;
            m.open(Sheet::Scan);
            m.receive(Inbound::CameraDenied, ph.t);
            let v = ph.settle(&mut m);
            let mut bad = cut_off(&v, ph.size);
            // Its buttons show without scrolling, the camera's view above them.
            assert!(shows(&v, "Choose a picture") && shows(&v, "Cancel"), "{w}×{h}: {:?}", texts(&v));
            m.receive(Inbound::Link(pair_link("[fe80::1]:8443", "123456", FP)), ph.t);
            let v = ph.reach(&mut m, "Pair", Pos2::new(w / 2.0, h * 0.8), Vec2::new(0.0, -120.0));
            bad.extend(cut_off(&v, ph.size));
            assert!(bad.is_empty(), "{w}×{h} dark {dark}: cut off:\n{}", bad.join("\n"));
        }
    }
}

/// A pairing link for a box this phone already trusts, naming another certificate, is
/// refused before the code is sent: a link from any app must not re-pin a box (as the
/// desktop warns when a box's certificate changes).
#[test]
fn a_pairing_link_never_re_pins_a_known_box() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    let (_stats, _rx) = with_real_box(&mut m);
    ph.settle(&mut m);
    for host in ["pi.lan", "pi.lan:443", "PI.LAN"] {
        m.receive(Inbound::Link(pair_link(host, "123456", FP)), ph.t);
        ph.settle(&mut m);
        assert!(m.sheet != Some(Sheet::Pair) && m.pairing.is_none(), "{host}: no pairing started");
        assert!(toast(&m).contains("not the one this phone trusts"), "{host}: {}", toast(&m));
        assert_eq!(m.real.as_ref().unwrap().fp, "ab".repeat(32), "{host}: the pin is kept");
    }
    // The same certificate pairs as before (a new token for the same box).
    m.receive(Inbound::Link(pair_link("pi.lan", "123456", &"ab".repeat(32))), ph.t);
    assert!(m.sheet == Some(Sheet::Pair));
}

/// Pairing with another box while one is open leaves the open one first, as Disconnect:
/// control is given back and its stream ends, never just dropped.
#[test]
fn pairing_another_box_leaves_the_open_one() {
    let s = pair_box();
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    let (stats, mut rx) = with_real_box(&mut m);
    kvm(&stats, true, true);
    ph.settle(&mut m);
    m.receive(Inbound::Link(pair_link(&s.addr, "123456", &s.fingerprint)), ph.t);
    ph.tap(&mut m, "Pair");
    ph.until(&mut m, "the box's answer", |m, _| m.sheet.is_none());
    assert_eq!(sent(&mut rx), [Control::KvmRelease], "control given back to the open box");
    assert!(matches!(rx.try_recv(), Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)), "its stream is closed");
    assert!(m.screen == Screen::List && m.real.as_ref().unwrap().addr == s.addr);
    assert_eq!(m.real.as_ref().unwrap().tunnel.as_deref(), Some("kvm.example.com"), "its tunnel comes with the pairing (D159)");
}

/// The released app starts with an empty list: no sample boxes, and nothing
/// "on this network" that the network did not report (1.0.18 showed "Rack DVR",
/// "Office PC" and "tapkvm-pi" to everyone). The dev build keeps the samples.
#[test]
fn the_released_app_shows_only_real_boxes() {
    let mut m = Mock::real(vec![]);
    let mut ph = Phone::new(411.0, 914.0);
    let v = ph.settle(&mut m);
    for fake in ["Rack DVR", "Office PC", "tapkvm-pi", "found just now"] {
        assert!(!shows(&v, fake), "{fake} on a fresh install: {:?}", texts(&v));
    }
    assert!(shows(&v, "Add a box"), "{:?}", texts(&v));
    assert!(v.iter().any(|t| t.text.starts_with("No boxes yet")), "an empty list says what to do: {:?}", texts(&v));
    assert!(!shows(&v, "On this network"), "no heading while nothing was found: {:?}", texts(&v));
    let samples = Mock::new(vec![]);
    assert!(samples.boxes.iter().any(|b| b.0 == "Rack DVR"), "the dev build's samples are kept");
}

/// Boxes the network reports (mDNS, as the desktop clients find them) are listed
/// with their address; one already in "Your boxes" is not offered again, and
/// "Add" checks its certificate like a typed address.
#[test]
fn boxes_found_on_the_network_can_be_added() {
    let mut m = Mock::real(vec![]);
    let mut ph = Phone::new(411.0, 914.0);
    m.nearby.put(vec![
        crate::nearby::Found { name: "lab-kvm".into(), address: "127.0.0.1:9".into(), fingerprint: "ab".repeat(32) },
        crate::nearby::Found { name: "lab-box".into(), address: "192.0.2.10:443".into(), fingerprint: String::new() },
    ]);
    m.boxes.push(("lab-box".into(), "192.0.2.10:443".into(), Status::Online, None));
    let v = ph.settle(&mut m);
    assert!(shows(&v, "On this network") && shows(&v, "lab-kvm"), "{:?}", texts(&v));
    assert!(shows(&v, "127.0.0.1:9"), "{:?}", texts(&v));
    assert_eq!(v.iter().filter(|t| t.text == "lab-box").count(), 1, "a known box is not offered again: {:?}", texts(&v));
    // The card's "Add" comes first; the last is the "Add a box" button.
    let at = v.iter().find(|t| t.text == "Add" && t.visible()).map(|t| t.rect.center()).expect("the card's Add");
    ph.tap_at(&mut m, at);
    assert!(matches!(m.sheet, Some(Sheet::Trust)), "Add asks to trust the box's certificate");
    assert_eq!(m.contact.as_ref().map(|c| c.0.as_str()), Some("127.0.0.1:9"));
}

/// The released app's box menu offers only what works: what the box cannot do
/// from a phone yet is not listed (1.0.18 answered those with a message that
/// pretended it was done, "Wake-on-LAN sent", "Saved to Pictures/TapKVM").
#[test]
fn the_released_menu_offers_only_what_works() {
    let mut m = Mock::real(vec![]);
    let (_stats, _rx) = with_real_box(&mut m);
    let mut ph = Phone::new(412.0, 915.0);
    m.open(Sheet::More);
    let v = ph.reach(&mut m, "Servers (disconnect)", Pos2::new(200.0, 700.0), Vec2::new(0.0, -120.0));
    let mut seen: Vec<String> = texts(&v).into_iter().map(String::from).collect();
    let v = ph.settle(&mut m);
    seen.extend(texts(&v).into_iter().map(String::from));
    for gone in [
        "Type the clipboard",
        "Macros",
        "Reset the pointer position",
        "Mouse type",
        "Wake over the network",
        "Press the power button…",
        "Save snapshot",
        "Start recording",
        "Connection details…",
        "Server settings…",
        "Open the box's admin page",
        "Stream quality",
        "Mute",
    ] {
        assert!(!seen.iter().any(|t| t == gone), "{gone} offered: {seen:?}");
    }
    m.sheet = None;
    m.drawer = true;
    let v = ph.reach(&mut m, "Theme", Pos2::new(60.0, 400.0), Vec2::new(0.0, -120.0));
    for gone in ["Preferences…", "Check for a newer version", "Keyboard shortcuts"] {
        assert!(!shows(&v, gone), "{gone} in the drawer: {:?}", texts(&v));
    }
}

/// Keys and text reach the box (1.0.18 only said they were sent), and the
/// smooth-scaling switch changes how the picture is drawn.
#[test]
fn keys_text_refresh_and_smooth_do_what_they_say() {
    let mut m = Mock::real(vec![]);
    let (stats, mut rx) = with_real_box(&mut m);
    kvm(&stats, true, true);
    let mut ph = Phone::new(412.0, 915.0);
    ph.settle(&mut m);
    sent(&mut rx);
    m.open(Sheet::Keys);
    ph.tap(&mut m, kvm_input::SPECIAL_KEYS[0].0);
    let keys: Vec<Control> = sent(&mut rx).into_iter().filter(|c| matches!(c, Control::KvmKey { .. })).collect();
    assert_eq!(keys, kvm_input::combo(kvm_input::SPECIAL_KEYS[0].1), "the combination reached the box");
    m.open(Sheet::Text);
    ph.settle(&mut m);
    m.text = "hello".into();
    ph.tap(&mut m, "Send");
    assert!(sent(&mut rx).contains(&Control::KvmText { text: "hello".into() }), "the text reached the box");
    m.open(Sheet::More);
    ph.tap(&mut m, "Refresh the picture");
    assert!(sent(&mut rx).contains(&Control::RequestKeyframe), "a new keyframe was asked for");
    assert!(m.smooth);
    assert_eq!(m.texture_options(), egui::TextureOptions::LINEAR);
    m.smooth = false;
    assert_eq!(m.texture_options(), egui::TextureOptions::NEAREST);
}

/// Messages show where they belong, not as a pop-up: a bad pairing link under
/// "Add a box", and a box's answers in its status chip.
#[test]
fn messages_show_in_place() {
    let mut m = Mock::real(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    m.address = "tapkvm://pair?host=x".into();
    ph.settle(&mut m);
    ph.tap(&mut m, "Add");
    let v = ph.settle(&mut m);
    let field = v.iter().find(|t| t.text == "Scan pairing code").expect("the add section").rect;
    let note = v.iter().find(|t| t.text == "The pairing code must be 6 digits.").unwrap_or_else(|| panic!("no note: {:?}", texts(&v)));
    assert!(
        note.rect.top() > field.bottom() && note.rect.top() - field.bottom() < 40.0,
        "the note is right under the add buttons: {:?} vs {:?}",
        note.rect,
        field
    );
    let (stats, _rx) = with_real_box(&mut m);
    kvm(&stats, true, false);
    m.toggle_control(ph.t);
    let v = ph.settle(&mut m);
    let chip = v.iter().find(|t| t.text == "Asking the box for control…").unwrap_or_else(|| panic!("{:?}", texts(&v)));
    assert!(chip.rect.bottom() < 80.0, "in the top bar's status chip, not a pop-up: {:?}", chip.rect);
}

/// Android 13+ hands Back to the app through its back callback (Android 16
/// sends no Back key to apps targeting it: 1.0.18 then closed from any
/// screen). The app takes Back while something can close or go up, and lets
/// Android have it on the list with nothing open, so Back leaves the app there.
#[test]
fn back_comes_from_android_and_the_list_lets_it_go() {
    let mut m = Mock::real(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    ph.settle(&mut m);
    assert!(m.at_root(), "the list with nothing open: Android's Back leaves the app");
    m.drawer = true;
    assert!(!m.at_root());
    m.receive(Inbound::Back, ph.t);
    ph.settle(&mut m);
    assert!(!m.drawer && m.at_root(), "Back closed the drawer");
    assert!(!m.requests.contains(&Request::LeaveApp), "closing the drawer is not leaving");
    // Android 13 to 15 still send Back as a key, which the app's loop receives: on
    // the list with nothing open it asks Android to put the app away (1.0.18 did nothing).
    m.receive(Inbound::Back, ph.t);
    assert!(m.requests.contains(&Request::LeaveApp), "Back on the list leaves the app");
    m.requests.clear();
    let (_stats, _rx) = with_real_box(&mut m);
    m.full = true;
    assert!(!m.at_root());
    m.receive(Inbound::Back, ph.t);
    ph.settle(&mut m);
    assert!(!m.full && matches!(m.screen, Screen::Box(_)), "Back left full screen, not the app");
}

/// A hardware keyboard's Escape goes to the source while you control it; it is
/// not Back there.
#[test]
fn escape_reaches_the_source_in_control() {
    let mut m = Mock::real(vec![]);
    let (stats, _rx) = with_real_box(&mut m);
    kvm(&stats, true, true);
    let mut ph = Phone::new(412.0, 915.0);
    ph.settle(&mut m);
    ph.frame(
        &mut m,
        vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }],
    );
    ph.settle(&mut m);
    assert!(m.control && matches!(m.screen, Screen::Box(_)), "still in control of the box");
}

/// A stream that ends while you control the source (Wi-Fi gone, the box
/// restarted) gives control back, so Back leaves the box (1.0.18 kept "You
/// control" and Back only toggled it).
#[test]
fn a_stream_that_ends_lets_you_leave() {
    let mut m = Mock::real(vec![]);
    let (stats, _rx) = with_real_box(&mut m);
    kvm(&stats, true, true);
    let mut ph = Phone::new(412.0, 915.0);
    ph.settle(&mut m);
    assert!(m.control);
    live::ended(&mut stats.lock().unwrap(), "connection reset".into());
    ph.settle(&mut m);
    assert!(!m.control, "control is gone with the stream");
    m.receive(Inbound::Back, ph.t);
    ph.settle(&mut m);
    assert!(matches!(m.screen, Screen::List), "one Back leaves the box");
}

fn store_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("tapkvm-android-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn pair_with(m: &mut Mock, host: &str, fp: &str, name: &str, token: &str) {
    let l = pairing::PairLink { host: host.into(), code: "123456".into(), fp: fp.into() };
    let done = pairing::Paired { name: name.into(), token: token.into(), role: "admin".into(), tunnel: Some("kvm.example.com".into()) };
    m.paired(&l, done, 1.0);
}

/// Paired boxes survive the app being closed: name, address, pinned certificate,
/// token and tunnel are saved (1.0.18 kept them in memory only, so Android
/// recreating the screen lost them), in a file only the owner may read.
#[test]
fn boxes_and_their_sign_in_are_kept() {
    let d = store_dir("kept");
    let path = d.join("boxes.json");
    let mut m = Mock::real(vec![]).with_store(path.clone(), Box::new(crate::store::TestSealer));
    pair_with(&mut m, "10.0.0.5:443", &"ab".repeat(32), "Lab", "tok-lab");
    let text = std::fs::read_to_string(&path).expect("saved");
    for want in ["10.0.0.5:443", &"ab".repeat(32), "kvm.example.com", "Lab", "token_sealed"] {
        assert!(text.contains(want), "{want} not saved: {text}");
    }
    assert!(!text.contains("tok-lab"), "the token is kept sealed (Android Keystore), never in clear: {text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "owner only");
    }
    let mut again = Mock::real(vec![]).with_store(path.clone(), Box::new(crate::store::TestSealer));
    assert_eq!(again.boxes.len(), 1, "the box is back: {:?}", again.boxes);
    assert_eq!((again.boxes[0].0.as_str(), again.boxes[0].1.as_str()), ("Lab", "10.0.0.5:443"));
    let mut ph = Phone::new(412.0, 915.0);
    ph.settle(&mut again);
    ph.tap(&mut again, "Open");
    let r = again.real.as_ref().expect("opened with what was saved");
    assert_eq!(
        (r.token.as_deref(), r.fp.as_str(), r.tunnel.as_deref()),
        (Some("tok-lab"), "ab".repeat(32).as_str(), Some("kvm.example.com"))
    );
    assert_ne!(again.sheet, Some(Sheet::SignIn), "no sign-in needed");
    again.leave_box();
    let _ = std::fs::remove_dir_all(&d);
}

/// Each saved box opens its own stream (1.0.18 knew one real box at a time: a
/// second one opened the sample picture). Pairing a box again updates it.
#[test]
fn each_box_opens_its_own_and_pairing_again_updates() {
    let d = store_dir("each");
    let mut m = Mock::real(vec![]).with_store(d.join("boxes.json"), Box::new(crate::store::TestSealer));
    pair_with(&mut m, "10.0.0.5:443", &"ab".repeat(32), "Lab", "tok-lab");
    pair_with(&mut m, "10.0.0.6:443", &"cd".repeat(32), "Rack", "tok-rack");
    m.leave_box();
    assert_eq!(m.boxes.len(), 2);
    m.screen = Screen::Box(0);
    m.open_saved(0);
    assert_eq!(m.real.as_ref().map(|r| (r.addr.as_str(), r.token.as_deref())), Some(("10.0.0.5:443", Some("tok-lab"))));
    m.leave_box();
    m.screen = Screen::Box(1);
    m.open_saved(1);
    assert_eq!(m.real.as_ref().map(|r| (r.addr.as_str(), r.token.as_deref())), Some(("10.0.0.6:443", Some("tok-rack"))));
    m.leave_box();
    pair_with(&mut m, "10.0.0.5", &"ab".repeat(32), "Lab", "tok-lab-2");
    assert_eq!(m.boxes.len(), 2, "the same box (host and host:443) is updated, not added: {:?}", m.boxes);
    let again = Mock::real(vec![]).with_store(d.join("boxes.json"), Box::new(crate::store::TestSealer));
    let r = again.saved.iter().find(|b| b.addr == "10.0.0.5:443").and_then(|b| b.token.clone());
    assert_eq!(r.as_deref(), Some("tok-lab-2"), "the newer token was kept");
    assert_eq!(again.boxes.len(), 2);
    let _ = std::fs::remove_dir_all(&d);
}

/// A kept box's chip says what the check found: "Connecting" until the first
/// answer, then Online or Offline (1.0.18 showed a guess).
#[test]
fn a_kept_box_shows_whether_it_answers() {
    let d = store_dir("chip");
    let mut m = Mock::real(vec![]).with_store(d.join("boxes.json"), Box::new(crate::store::TestSealer));
    pair_with(&mut m, "10.0.0.5:443", &"ab".repeat(32), "Lab", "tok-lab");
    m.leave_box();
    let mut ph = Phone::new(412.0, 915.0);
    let v = ph.settle(&mut m);
    assert!(shows(&v, "Connecting"), "being checked: {:?}", texts(&v));
    m.checker.put("10.0.0.5:443", Status::Offline);
    let v = ph.settle(&mut m);
    assert!(shows(&v, "Offline"), "{:?}", texts(&v));
    m.checker.put("10.0.0.5:443", Status::Online);
    let v = ph.settle(&mut m);
    assert!(shows(&v, "Online"), "{:?}", texts(&v));
    let _ = std::fs::remove_dir_all(&d);
}

/// A kept box can be removed, after a confirmation in the desktop's words: its
/// address, certificate and sealed token leave the phone (1.0.18's card had a
/// "Settings" button that did nothing).
#[test]
fn a_box_can_be_removed() {
    let d = store_dir("remove");
    let path = d.join("boxes.json");
    let mut m = Mock::real(vec![]).with_store(path.clone(), Box::new(crate::store::TestSealer));
    pair_with(&mut m, "10.0.0.5:443", &"ab".repeat(32), "Lab", "tok-lab");
    m.leave_box();
    let mut ph = Phone::new(412.0, 915.0);
    let v = ph.settle(&mut m);
    assert!(!shows(&v, "Settings"), "no button that does nothing: {:?}", texts(&v));
    ph.tap(&mut m, "Edit");
    ph.tap(&mut m, "Remove this box");
    assert_eq!(m.sheet, Some(Sheet::Remove), "asks first");
    let v = ph.settle(&mut m);
    assert!(v.iter().any(|t| t.text.contains("stays listed on the box")), "{:?}", texts(&v));
    ph.tap(&mut m, "Cancel");
    assert_eq!(m.boxes.len(), 1, "Cancel keeps it");
    ph.tap(&mut m, "Edit");
    ph.tap(&mut m, "Remove this box");
    ph.tap(&mut m, "Remove");
    assert!(m.boxes.is_empty() && m.saved.is_empty(), "{:?}", m.boxes);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("10.0.0.5") && !text.contains("token_sealed"), "gone from the file: {text}");
    let _ = std::fs::remove_dir_all(&d);
}

/// The keyboard bar: a special key goes to the box with the modifiers that are
/// on (and uses them up); what the phone's keyboard types goes as text, or as a
/// combination when a modifier is on (Ctrl then "c" is Ctrl+C).
#[test]
fn the_keyboard_sends_what_is_typed_and_the_special_keys() {
    use std::collections::BTreeSet;
    use tapkvm_proto::Control;
    let key = |code: &str, down: bool| Control::KvmKey { code: code.into(), down };
    let none = BTreeSet::new();
    assert_eq!(key_press(&none, "Escape"), vec![key("Escape", true), key("Escape", false)]);
    let ctrl: BTreeSet<&'static str> = ["ControlLeft"].into();
    assert_eq!(
        key_press(&ctrl, "Delete"),
        vec![key("ControlLeft", true), key("Delete", true), key("Delete", false), key("ControlLeft", false)]
    );
    assert_eq!(typed_events("", &none), vec![]);
    assert_eq!(typed_events("héllo 1!", &none), vec![Control::KvmText { text: "héllo 1!".into() }]);
    assert_eq!(typed_events("c", &ctrl), vec![key("ControlLeft", true), key("KeyC", true), key("KeyC", false), key("ControlLeft", false)]);
    assert_eq!(typed_events("7", &ctrl)[1], key("Digit7", true));
    // A character with no key of its own goes as text even with a modifier on.
    assert_eq!(typed_events("é", &ctrl), vec![Control::KvmText { text: "é".into() }]);
}

/// The hold menu's action: tapping the menu takes the focus away for a frame; the
/// action goes to the field it was for once that has focus back, and is dropped if
/// it never does.
#[test]
fn a_menu_action_goes_to_the_field_that_was_held() {
    let (a, b) = (egui::Id::NULL.with("a"), egui::Id::NULL.with("b"));
    let mut p = Paster::default();
    assert_eq!(p.frame(Some(a)), (None, None));
    p.act(a, egui::Event::Paste("secret".into())); // the menu was tapped: focus is gone this frame
    assert_eq!(p.frame(None), (Some(a), None), "focus asked back for the field");
    assert_eq!(p.frame(Some(a)), (None, Some(egui::Event::Paste("secret".into()))));
    assert_eq!(p.frame(Some(a)), (None, None), "once");
    p.act(b, egui::Event::Paste(String::new()));
    assert_eq!(p.frame(Some(b)), (None, None), "an empty clipboard pastes nothing");
    p.act(b, egui::Event::Copy);
    for _ in 0..3 {
        assert_eq!(p.frame(None).0, Some(b));
    }
    assert_eq!(p.frame(None), (None, None), "given up when the field never comes back");
    assert_eq!(p.frame(Some(b)), (None, None));
}

/// With the phone's keyboard up there is little height: the keyboard bar shrinks
/// to one row instead of pushing the picture away or drawing outside the screen.
#[test]
fn the_keyboard_bar_fits_the_room_left() {
    assert_eq!(keyboard_bar_fit(600.0), (KEYBOARD_BAR, false), "room for two rows and a picture");
    assert_eq!(keyboard_bar_fit(KEYBOARD_BAR + MIN_PICTURE - 1.0), (KEYBOARD_ROW, true));
    assert_eq!(keyboard_bar_fit(40.0), (40.0, true), "never taller than the room");
    assert_eq!(keyboard_bar_fit(-5.0), (0.0, true));
}

/// Each sheet opens with its password hidden, whatever the last one showed.
#[test]
fn a_password_is_hidden_on_every_sheet() {
    let mut m = Mock::new(vec![]);
    m.show_secret = true;
    m.open(Sheet::Text);
    assert!(!m.show_secret);
}

/// Every text the screens show has glyphs in the app's font: no empty boxes.
/// Walks the main screens and sheets of a real box in light and dark.
#[test]
fn every_shown_character_has_a_glyph() {
    let mut m = Mock::real(vec![]);
    let (_stats, _rx) = with_real_box(&mut m);
    let mut ph = Phone::new(412.0, 915.0);
    let mut missing = std::collections::BTreeSet::new();
    let mut check = |ph: &mut Phone, v: &[Txt]| {
        for t in v {
            for c in t.text.chars().filter(|c| !c.is_whitespace()) {
                let ok = ph.ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(16.0), c));
                if !ok {
                    missing.insert((c, t.text.clone()));
                }
            }
        }
    };
    let v = ph.settle(&mut m);
    check(&mut ph, &v);
    for s in [Sheet::More, Sheet::PictureSize, Sheet::Text, Sheet::SignIn, Sheet::Keys] {
        m.open(s);
        let v = ph.settle(&mut m);
        check(&mut ph, &v);
    }
    assert!(missing.is_empty(), "no glyph for: {missing:?}");
}

/// Show and Hide reveal the password without taking the keyboard away from it.
#[test]
fn show_reveals_the_password_and_keeps_the_keyboard() {
    let mut m = Mock::new(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    ph.tap(&mut m, "Open");
    ph.tap(&mut m, "Take control");
    m.open(Sheet::Text);
    ph.tap(&mut m, "Text or password");
    let field = ph.ctx.memory(|mem| mem.focused());
    assert!(field.is_some(), "the field has the keyboard");
    ph.frame(&mut m, vec![egui::Event::Text("abc".into())]);
    let v = ph.settle(&mut m);
    assert!(!shows(&v, "abc"), "hidden while typing: {:?}", texts(&v));
    let v = ph.tap(&mut m, "Show");
    assert!(shows(&v, "abc") && shows(&v, "Hide"), "shown: {:?}", texts(&v));
    assert_eq!(ph.ctx.memory(|mem| mem.focused()), field, "the field keeps the keyboard");
    ph.tap(&mut m, "Hide");
    assert_eq!(ph.ctx.memory(|mem| mem.focused()), field, "and again on Hide");
}

/// A password shown in clear is still a password to Android's keyboard: changing the
/// kind closes and reopens the keyboard, and the keyboard must not learn it.
#[test]
fn a_shown_password_stays_a_password_to_the_keyboard() {
    let ctx = egui::Context::default();
    let mut text = String::from("abc");
    for shown in [false, true] {
        let mut shown = shown;
        let mut purpose = None;
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let p = touch_theme::apply(ui, false);
                let r = secret_field(ui, &p, &mut text, "Password", &mut shown);
                r.request_focus();
            });
            out.textures_delta.clear();
            purpose = out.platform_output.ime.map(|i| i.purpose);
        }
        assert_eq!(purpose, Some(egui::IMEPurpose::Password), "shown = {shown}");
    }
}

/// A tunnel the stream learns at home is saved with the box, so the app still
/// knows it after a restart away from home (D159).
#[test]
fn a_learned_tunnel_is_saved_with_the_box() {
    let dir = std::env::temp_dir().join(format!("tapkvm-tunnel-save-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("boxes.json");
    let mut m = Mock::real(vec![]).with_store(path.clone(), Box::new(crate::store::TestSealer));
    let (stats, _rx) = with_real_box(&mut m);
    m.keep(crate::store::Saved { name: "Pi".into(), addr: "pi.lan".into(), fp: "ab".repeat(32), token: Some("tok".into()), tunnel: None });
    stats.lock().unwrap().tunnel_learned = Some(Some("kvm.example.com".into()));
    let mut ph = Phone::new(412.0, 915.0);
    ph.settle(&mut m);
    let kept = crate::store::load(&path, &crate::store::TestSealer);
    assert_eq!(kept.iter().map(|b| b.tunnel.clone()).collect::<Vec<_>>(), vec![Some("kvm.example.com".to_string())]);
    assert!(stats.lock().unwrap().tunnel_learned.is_none(), "taken once");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Pulling the list down from its top looks for boxes again and re-checks the
/// saved ones at once; a short pull, or one that does not start on the list, does not.
#[test]
fn pulling_the_list_down_refreshes_it() {
    let mut m = Mock::real(vec![]);
    let mut ph = Phone::new(412.0, 915.0);
    ph.settle(&mut m);
    let drag = |ph: &mut Phone, m: &mut Mock, from: Pos2, dy: f32| {
        let button =
            |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        ph.frame(m, vec![egui::Event::PointerMoved(from), button(from, true)]);
        let mut seen = Vec::new();
        for k in 1..=10 {
            let at = from + Vec2::new(0.0, dy * k as f32 / 10.0);
            seen = ph.frame(m, vec![egui::Event::PointerMoved(at)]);
        }
        let to = from + Vec2::new(0.0, dy);
        ph.frame(m, vec![button(to, false)]);
        ph.frame(m, vec![egui::Event::PointerGone]);
        seen
    };
    let seen = drag(&mut ph, &mut m, Pos2::new(200.0, 300.0), 40.0);
    assert!(shows(&seen, "Pull to refresh"), "a short pull says what it does: {:?}", texts(&seen));
    assert!(!m.checker.kicked() && !m.nearby.kicked(), "a short pull does nothing");
    let seen = drag(&mut ph, &mut m, Pos2::new(200.0, 300.0), 200.0);
    assert!(shows(&seen, "Release to refresh"), "{:?}", texts(&seen));
    assert!(m.checker.kicked() && m.nearby.kicked(), "a long pull refreshes both");
}

/// Edit a box: the internet address (for away from home) is typed in there; a name that
/// is not a host name is refused, and the host name is never shown again.
#[test]
fn a_box_internet_address_can_be_set_by_hand() {
    let dir = std::env::temp_dir().join(format!("tapkvm-tunnel-hand-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("boxes.json");
    let b = crate::store::Saved {
        name: "Pi".into(),
        addr: "10.0.0.9:443".into(),
        fp: "ab".repeat(32),
        token: Some("tok".into()),
        tunnel: None,
    };
    crate::store::save(&path, &[b], &crate::store::TestSealer).unwrap();
    let mut m = Mock::real(vec![]).with_store(path.clone(), Box::new(crate::store::TestSealer));
    let mut ph = Phone::new(412.0, 915.0);
    let v = ph.settle(&mut m);
    assert!(!v.iter().any(|t| t.text.to_lowercase().contains("internet")), "the list says nothing of it: {:?}", texts(&v));
    ph.tap(&mut m, "Edit");
    assert_eq!(m.sheet, Some(Sheet::Tunnel));
    ph.tap(&mut m, "Show");
    ph.tap(&mut m, "Optional, e.g. kvm.example.com");
    ph.frame(&mut m, vec![egui::Event::Text("kvm".into())]);
    let v = ph.tap(&mut m, "Save");
    assert!(v.iter().any(|t| t.text.contains("host name")), "refused: {:?}", texts(&v));
    assert_eq!(crate::store::load(&path, &crate::store::TestSealer)[0].tunnel, None);
    ph.tap(&mut m, "kvm");
    ph.key(&mut m, egui::Key::End);
    ph.frame(&mut m, vec![egui::Event::Text(".example.com".into())]);
    ph.tap(&mut m, "Save");
    assert_eq!(m.sheet, None, "saved and closed");
    assert_eq!(crate::store::load(&path, &crate::store::TestSealer)[0].tunnel.as_deref(), Some("kvm.example.com"));
    let v = ph.settle(&mut m);
    assert!(!v.iter().any(|t| t.text.contains("example.com")), "no host name on the list: {:?}", texts(&v));
    // Edit again: the saved one is not shown, and Save with the field empty keeps it.
    ph.tap(&mut m, "Edit");
    let v = ph.tap(&mut m, "Show");
    assert!(shows(&v, "Saved. Type a new one to replace it.") && !v.iter().any(|t| t.text.contains("kvm.example.com")), "{:?}", texts(&v));
    ph.tap(&mut m, "Save");
    assert_eq!(crate::store::load(&path, &crate::store::TestSealer)[0].tunnel.as_deref(), Some("kvm.example.com"), "kept");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A box with no internet address, kept in a throwaway store; its Edit sheet is open.
fn edit_sheet(tag: &str) -> (Mock, Phone, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("tapkvm-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("boxes.json");
    let b = crate::store::Saved {
        name: "Pi".into(),
        addr: "10.0.0.9:443".into(),
        fp: "ab".repeat(32),
        token: Some("tok".into()),
        tunnel: None,
    };
    crate::store::save(&path, &[b], &crate::store::TestSealer).unwrap();
    let mut m = Mock::real(vec![]).with_store(path.clone(), Box::new(crate::store::TestSealer));
    let mut ph = Phone::new(412.0, 915.0);
    ph.tap(&mut m, "Edit");
    ph.tap(&mut m, "Show");
    (m, ph, path)
}

/// Text that the keyboard sends in one piece (its clipboard key, a suggestion, voice
/// typing) goes into the focused field. With no field focused, it is dropped.
#[test]
fn text_from_the_keyboard_goes_into_the_focused_field() {
    let (mut m, mut ph, path) = edit_sheet("kbd-text");
    m.receive(Inbound::Text("lost".into()), ph.t);
    ph.settle(&mut m);
    ph.tap(&mut m, "Optional, e.g. kvm.example.com");
    m.receive(Inbound::Text("kvm.example.com".into()), ph.t);
    let v = ph.settle(&mut m);
    assert!(shows(&v, "kvm.example.com"), "in the field: {:?}", texts(&v));
    assert!(!v.iter().any(|t| t.text.contains("lost")), "text with no field focused is dropped: {:?}", texts(&v));
    ph.tap(&mut m, "Save");
    assert_eq!(crate::store::load(&path, &crate::store::TestSealer)[0].tunnel.as_deref(), Some("kvm.example.com"));
}

/// Holding a field opens the hold menu, as in other Android apps: Select all, Paste
/// while the clipboard has text, Cut and Copy while text is selected (not in a
/// password). There is no Paste button otherwise, and a tap elsewhere closes it.
#[test]
fn holding_a_field_opens_the_text_menu() {
    let (mut m, mut ph, path) = edit_sheet("hold-menu");
    let v = ph.tap(&mut m, "Optional, e.g. kvm.example.com");
    assert!(!shows(&v, "Paste"), "no Paste button on a focused field: {:?}", texts(&v));
    let v = ph.hold(&mut m, "Optional, e.g. kvm.example.com");
    assert!(shows(&v, "Select all") && !shows(&v, "Paste") && !shows(&v, "Copy"), "nothing to paste or copy: {:?}", texts(&v));
    let v = ph.tap(&mut m, "Edit Pi");
    assert!(!shows(&v, "Select all"), "a tap elsewhere closes it: {:?}", texts(&v));
    m.clip = Some(Box::new(|| Some("kvm.example.com".into())));
    ph.hold(&mut m, "Optional, e.g. kvm.example.com");
    let v = ph.tap(&mut m, "Paste");
    assert!(!shows(&v, "Paste"), "closed after Paste: {:?}", texts(&v));
    assert!(shows(&v, "kvm.example.com"), "pasted into the field: {:?}", texts(&v));
    ph.hold(&mut m, "kvm.example.com");
    let v = ph.tap(&mut m, "Select all");
    assert!(shows(&v, "Cut") && shows(&v, "Copy"), "the menu stays, with Cut and Copy: {:?}", texts(&v));
    ph.tap(&mut m, "Copy");
    assert_eq!(ph.copied, vec!["kvm.example.com".to_string()], "copied to the clipboard");
    ph.tap(&mut m, "Save");
    assert_eq!(crate::store::load(&path, &crate::store::TestSealer)[0].tunnel.as_deref(), Some("kvm.example.com"));
}

/// A hidden field (dots) never offers Cut or Copy, even with its text selected.
#[test]
fn hidden_text_is_never_copied() {
    let dir = std::env::temp_dir().join(format!("tapkvm-hidden-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("boxes.json");
    let b = crate::store::Saved {
        name: "Pi".into(),
        addr: "10.0.0.9:443".into(),
        fp: "ab".repeat(32),
        token: Some("tok".into()),
        tunnel: None,
    };
    crate::store::save(&path, &[b], &crate::store::TestSealer).unwrap();
    let mut m = Mock::real(vec![]).with_store(path, Box::new(crate::store::TestSealer));
    m.clip = Some(Box::new(|| Some("kvm.example.com".into())));
    let mut ph = Phone::new(412.0, 915.0);
    ph.tap(&mut m, "Edit");
    ph.hold(&mut m, "Optional, e.g. kvm.example.com");
    ph.tap(&mut m, "Paste");
    let v = ph.settle(&mut m);
    assert!(!shows(&v, "kvm.example.com"), "hidden: {:?}", texts(&v));
    let at = v.iter().find(|t| t.text.starts_with('•')).map(|t| t.text.clone()).expect("dots");
    ph.hold(&mut m, &at);
    let v = ph.tap(&mut m, "Select all");
    assert!(shows(&v, "Paste") && !shows(&v, "Copy") && !shows(&v, "Cut"), "no Copy or Cut: {:?}", texts(&v));
    assert!(ph.copied.is_empty());
}
