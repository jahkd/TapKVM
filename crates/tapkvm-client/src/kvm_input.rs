//! Remote keyboard/mouse from the desktop app (D44): turns egui input on the
//! video picture into the same `kvm_*` messages the web preview sends.
//!
//! * Pointer positions are fractions of the picture (letterbox bars clamp to
//!   the nearest edge), so they don't depend on the window size.
//! * Every move while a button is held is sent (drags and drawn unlock
//!   patterns keep their shape; the server fills in the path between samples);
//!   hover moves are sent at most once per frame.
//! * Keys are sent by physical position (US layout names, like the browser's
//!   `KeyboardEvent.code`). Modifiers are synced from each event's flags, since
//!   egui has no separate Shift/Ctrl key events.
//! * egui turns Ctrl+C/X/V into copy/cut/paste events; they are sent as the
//!   keys again, because the remote side (the DVR) should see the key press.

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect};
use std::collections::BTreeSet;
use tapkvm_proto::Control;

/// Physical key → `KeyboardEvent.code` name understood by the server.
pub fn dom_code(k: Key) -> Option<&'static str> {
    use Key::*;
    Some(match k {
        A => "KeyA",
        B => "KeyB",
        C => "KeyC",
        D => "KeyD",
        E => "KeyE",
        F => "KeyF",
        G => "KeyG",
        H => "KeyH",
        I => "KeyI",
        J => "KeyJ",
        K => "KeyK",
        L => "KeyL",
        M => "KeyM",
        N => "KeyN",
        O => "KeyO",
        P => "KeyP",
        Q => "KeyQ",
        R => "KeyR",
        S => "KeyS",
        T => "KeyT",
        U => "KeyU",
        V => "KeyV",
        W => "KeyW",
        X => "KeyX",
        Y => "KeyY",
        Z => "KeyZ",
        Num0 => "Digit0",
        Num1 => "Digit1",
        Num2 => "Digit2",
        Num3 => "Digit3",
        Num4 => "Digit4",
        Num5 => "Digit5",
        Num6 => "Digit6",
        Num7 => "Digit7",
        Num8 => "Digit8",
        Num9 => "Digit9",
        F1 => "F1",
        F2 => "F2",
        F3 => "F3",
        F4 => "F4",
        F5 => "F5",
        F6 => "F6",
        F7 => "F7",
        F8 => "F8",
        F9 => "F9",
        F10 => "F10",
        F11 => "F11",
        F12 => "F12",
        F13 => "F13",
        F14 => "F14",
        F15 => "F15",
        F16 => "F16",
        F17 => "F17",
        F18 => "F18",
        F19 => "F19",
        F20 => "F20",
        F21 => "F21",
        F22 => "F22",
        F23 => "F23",
        F24 => "F24",
        Enter => "Enter",
        Escape => "Escape",
        Backspace => "Backspace",
        Tab => "Tab",
        Space => "Space",
        Minus => "Minus",
        Equals | Plus => "Equal",
        OpenBracket | OpenCurlyBracket => "BracketLeft",
        CloseBracket | CloseCurlyBracket => "BracketRight",
        Backslash | Pipe => "Backslash",
        IntlBackslash => "IntlBackslash",
        Semicolon | Colon => "Semicolon",
        Quote => "Quote",
        Backtick => "Backquote",
        Comma => "Comma",
        Period => "Period",
        Slash | Questionmark => "Slash",
        Insert => "Insert",
        Delete => "Delete",
        Home => "Home",
        End => "End",
        PageUp => "PageUp",
        PageDown => "PageDown",
        ArrowUp => "ArrowUp",
        ArrowDown => "ArrowDown",
        ArrowLeft => "ArrowLeft",
        ArrowRight => "ArrowRight",
        _ => return None,
    })
}

/// Translates egui input into `kvm_*` messages while this app is in control.
#[derive(Default)]
pub struct KvmInput {
    /// Keys we told the server are down.
    held: BTreeSet<&'static str>,
    buttons: u8,
    /// Last position sent (fractions), and a hover move not yet sent.
    last: Option<(f32, f32)>,
    hover: Option<(f32, f32)>,
    /// Scroll not yet sent, in wheel clicks (touchpads scroll in small steps).
    wheel: f32,
    /// The next paste is typed out as text by the server (`kvm_text`, D73)
    /// instead of being forwarded as Ctrl+V. Set by the "Type clipboard" button.
    pub type_next_paste: bool,
    /// Frames that `type_next_paste` has waited for its text.
    waited: u8,
    /// The clipboard had no text for `type_next_paste`: the window says so.
    pub no_text: bool,
    /// How input is sent for this server (its profile, and the box's mouse type).
    pub opts: InputOptions,
    /// Relative mouse: movement not yet sent, in source pixels.
    rel: (f32, f32),
    /// The fingers on a touchscreen (D239).
    pub touch: crate::touch::Touch,
}

/// What the profile and the box's mouse type say about sending input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputOptions {
    pub invert_scroll: bool,
    /// Wheel speed factor (0.25–4).
    pub scroll_speed: f32,
    /// The box presents a relative mouse: send movement (`kvm_move`), like a
    /// plugged-in mouse, instead of positions. The window holds the pointer.
    pub relative: bool,
    /// Source pixels per point of the picture on screen (relative movement
    /// is sent in source pixels).
    pub source_px_per_point: f32,
}

impl Default for InputOptions {
    fn default() -> Self {
        Self { invert_scroll: false, scroll_speed: 1.0, relative: false, source_px_per_point: 1.0 }
    }
}

pub use crate::kvm_keys::{SPECIAL_KEYS, combo};

/// The window gets the clipboard's text one frame after it asks. An empty
/// clipboard gives no event, so after this many frames there is no text.
const PASTE_FRAMES: u8 = 4;

type ModFlag = fn(&Modifiers) -> bool;
const MODS: [(&str, ModFlag); 4] =
    [("ShiftLeft", |m| m.shift), ("ControlLeft", |m| m.ctrl), ("AltLeft", |m| m.alt), ("MetaLeft", |m| m.mac_cmd)];

fn frac(p: Pos2, pic: Rect) -> (f32, f32) {
    (((p.x - pic.left()) / pic.width()).clamp(0.0, 1.0), ((p.y - pic.top()) / pic.height()).clamp(0.0, 1.0))
}

fn bit(b: PointerButton) -> u8 {
    match b {
        PointerButton::Primary => 1,
        PointerButton::Secondary => 2,
        PointerButton::Middle => 4,
        PointerButton::Extra1 => 8,
        PointerButton::Extra2 => 16,
    }
}

impl KvmInput {
    fn key(&mut self, out: &mut Vec<Control>, code: &'static str, down: bool) {
        if down {
            self.held.insert(code);
        } else {
            self.held.remove(code);
        }
        out.push(Control::KvmKey { code: code.into(), down });
    }

    fn sync_mods(&mut self, out: &mut Vec<Control>, m: &Modifiers) {
        for (code, on) in MODS {
            let want = on(m);
            if want != self.held.contains(code) {
                self.key(out, code, want);
            }
        }
    }

    fn ptr(&mut self, out: &mut Vec<Control>, at: (f32, f32), wheel: i8) {
        self.hover = None;
        self.last = Some(at);
        out.push(Control::KvmPointer { x: at.0, y: at.1, buttons: self.buttons, wheel });
    }

    /// The fingers of a frame. The window makes a mouse of the first finger: these events of the
    /// pointer leave `events`, or a tap with two fingers is a left click too.
    pub fn touches(&mut self, events: &mut Vec<Event>, pic: Rect, on_picture: bool, now: f64) -> Vec<Control> {
        use crate::touch::Act;
        let any = events.iter().any(|e| matches!(e, Event::Touch { .. }));
        if !any && !self.touch.active() {
            return vec![];
        }
        let acts = self.touch.frame(events, pic, on_picture, self.opts.relative, now);
        events.retain(|e| !matches!(e, Event::Touch { .. } | Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone));
        let mut out = vec![];
        for a in acts {
            let (at, buttons, wheel) = match a {
                Act::Click(p, b) => {
                    for buttons in [b, 0] {
                        self.buttons = buttons;
                        self.put(&mut out, frac(p, pic), 0);
                    }
                    continue;
                }
                Act::By(d, held) => {
                    let k = self.opts.source_px_per_point.clamp(0.05, 20.0);
                    self.rel.0 += d.x * k;
                    self.rel.1 += d.y * k;
                    let held = held as u8;
                    if held != self.buttons {
                        self.buttons = held;
                        out.push(Control::KvmMove { dx: 0, dy: 0, buttons: held, wheel: 0 });
                    }
                    self.flush_rel(&mut out, 0);
                    continue;
                }
                Act::Drag(p, held) => (p, held as u8, 0),
                Act::Wheel(p, steps) => (p, 0, if self.opts.invert_scroll { -steps } else { steps }),
            };
            self.buttons = buttons;
            self.put(&mut out, frac(at, pic), wheel);
        }
        out
    }

    /// The buttons and the wheel, at this place or, with a relative mouse, where the pointer is.
    fn put(&mut self, out: &mut Vec<Control>, at: (f32, f32), wheel: i8) {
        if self.opts.relative {
            out.push(Control::KvmMove { dx: 0, dy: 0, buttons: self.buttons, wheel });
        } else {
            self.ptr(out, at, wheel);
        }
    }

    /// Translate one frame's input events. `pic` is the picture's rectangle on
    /// screen; `hovered` says whether the pointer is over the video area (a
    /// drag that started there keeps going outside it).
    pub fn frame(&mut self, events: &[Event], pic: Rect, hovered: bool) -> Vec<Control> {
        let mut out = vec![];
        for ev in events {
            match ev {
                // Relative mouse: movement as the mouse reports it, not positions.
                Event::MouseMoved(d) if self.opts.relative && (hovered || self.buttons != 0) => {
                    let k = self.opts.source_px_per_point.clamp(0.05, 20.0);
                    self.rel.0 += d.x * k;
                    self.rel.1 += d.y * k;
                    if self.buttons != 0 {
                        self.flush_rel(&mut out, 0);
                    }
                }
                Event::PointerMoved(_) if self.opts.relative => {}
                Event::PointerButton { button, pressed, modifiers, .. } if self.opts.relative && (hovered || self.buttons != 0) => {
                    let b = bit(*button);
                    if b == 0 {
                        continue;
                    }
                    self.sync_mods(&mut out, modifiers);
                    self.flush_rel(&mut out, 0);
                    if *pressed {
                        self.buttons |= b;
                    } else {
                        self.buttons &= !b;
                    }
                    out.push(Control::KvmMove { dx: 0, dy: 0, buttons: self.buttons, wheel: 0 });
                }
                Event::PointerMoved(p) if hovered || self.buttons != 0 => {
                    let at = frac(*p, pic);
                    if self.buttons != 0 {
                        self.ptr(&mut out, at, 0);
                    } else if self.last != Some(at) {
                        self.hover = Some(at);
                    }
                }
                Event::PointerButton { pos, button, pressed, modifiers } if hovered || self.buttons != 0 => {
                    let b = bit(*button);
                    if b == 0 {
                        continue;
                    }
                    self.sync_mods(&mut out, modifiers); // e.g. Ctrl+click
                    if *pressed {
                        self.buttons |= b;
                    } else {
                        self.buttons &= !b;
                    }
                    self.ptr(&mut out, frac(*pos, pic), 0);
                }
                Event::MouseWheel { unit, delta, modifiers, .. } if hovered => {
                    self.sync_mods(&mut out, modifiers);
                    let per_click = match unit {
                        egui::MouseWheelUnit::Point => 50.0,
                        egui::MouseWheelUnit::Line => 1.0,
                        egui::MouseWheelUnit::Page => 0.1,
                    };
                    let speed = if self.opts.scroll_speed.is_finite() { self.opts.scroll_speed.clamp(0.25, 4.0) } else { 1.0 };
                    let dir = if self.opts.invert_scroll { -1.0 } else { 1.0 };
                    self.wheel = (self.wheel + delta.y / per_click * speed * dir).clamp(-10.0, 10.0);
                    while self.wheel.abs() >= 1.0 {
                        let w: i8 = if self.wheel > 0.0 { 1 } else { -1 };
                        self.wheel -= w as f32;
                        if self.opts.relative {
                            self.flush_rel(&mut out, w);
                        } else {
                            let at = self.hover.or(self.last).unwrap_or((0.5, 0.5));
                            self.ptr(&mut out, at, w);
                        }
                    }
                }
                Event::Key { key, physical_key, pressed, repeat, modifiers } => {
                    self.sync_mods(&mut out, modifiers);
                    if *repeat {
                        continue; // the DVR repeats held keys itself
                    }
                    if let Some(code) = dom_code(physical_key.unwrap_or(*key))
                        && (*pressed || self.held.contains(code))
                    {
                        self.key(&mut out, code, *pressed);
                    }
                }
                Event::ModifiersChanged(m) => self.sync_mods(&mut out, m),
                Event::Paste(text) if self.type_next_paste => {
                    self.type_next_paste = false;
                    // The server takes at most 4096 characters.
                    out.push(Control::KvmText { text: text.chars().take(4096).collect() });
                }
                Event::PasteImage(_) if self.type_next_paste => {
                    self.type_next_paste = false;
                    self.no_text = true;
                }
                Event::Copy | Event::Cut | Event::Paste(_) | Event::PasteImage(_) => {
                    // egui swallows the key press of Ctrl+C/X/V; send it again.
                    let code = match ev {
                        Event::Copy => "KeyC",
                        Event::Cut => "KeyX",
                        _ => "KeyV",
                    };
                    self.key(&mut out, code, true);
                    self.key(&mut out, code, false);
                }
                Event::WindowFocused(false) => out.extend(self.all_up()),
                _ => {}
            }
        }
        self.waited = if self.type_next_paste { self.waited + 1 } else { 0 };
        if self.waited >= PASTE_FRAMES {
            self.type_next_paste = false;
            self.waited = 0;
            self.no_text = true;
        }
        if let Some(at) = self.hover.take() {
            self.ptr(&mut out, at, 0);
        }
        if self.opts.relative {
            self.flush_rel(&mut out, 0);
        }
        out
    }

    /// Send the relative movement gathered so far (whole source pixels; the
    /// rest is kept for the next frame so slow movement is not lost), in
    /// steps the message can hold.
    fn flush_rel(&mut self, out: &mut Vec<Control>, wheel: i8) {
        let (mut dx, mut dy) = (self.rel.0.trunc(), self.rel.1.trunc());
        self.rel.0 -= dx;
        self.rel.1 -= dy;
        let mut wheel = wheel;
        while dx != 0.0 || dy != 0.0 || wheel != 0 {
            let (sx, sy) = (dx.clamp(-2000.0, 2000.0), dy.clamp(-2000.0, 2000.0));
            out.push(Control::KvmMove { dx: sx as i16, dy: sy as i16, buttons: self.buttons, wheel });
            dx -= sx;
            dy -= sy;
            wheel = 0;
        }
    }

    /// Release everything (focus lost, control ended).
    pub fn all_up(&mut self) -> Vec<Control> {
        let mut out = vec![];
        self.touch = Default::default();
        if self.buttons != 0 {
            self.buttons = 0;
            if self.opts.relative {
                out.push(Control::KvmMove { dx: 0, dy: 0, buttons: 0, wheel: 0 });
            } else if let Some(at) = self.last {
                self.ptr(&mut out, at, 0);
            }
        }
        if !self.held.is_empty() {
            self.held.clear();
            out.push(Control::KvmKeysUp);
        }
        out
    }

    /// Forget what is held (control started or ended); the options stay.
    pub fn reset(&mut self) {
        *self = Self { opts: self.opts, ..Self::default() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pic() -> Rect {
        Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(800.0, 450.0))
    }
    fn mv(x: f32, y: f32) -> Event {
        Event::PointerMoved(egui::pos2(x, y))
    }
    fn btn(x: f32, y: f32, pressed: bool) -> Event {
        Event::PointerButton { pos: egui::pos2(x, y), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }
    fn key(k: Key, pressed: bool, modifiers: Modifiers) -> Event {
        Event::Key { key: k, physical_key: Some(k), pressed, repeat: false, modifiers }
    }
    fn ptrs(v: &[Control]) -> Vec<(f32, f32, u8)> {
        v.iter()
            .filter_map(|c| match c {
                Control::KvmPointer { x, y, buttons, .. } => Some((*x, *y, *buttons)),
                _ => None,
            })
            .collect()
    }
    fn keys(v: &[Control]) -> Vec<(String, bool)> {
        v.iter()
            .filter_map(|c| match c {
                Control::KvmKey { code, down } => Some((code.clone(), *down)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn hover_is_one_message_per_frame_but_drags_send_every_move() {
        let mut k = KvmInput::default();
        let v = k.frame(&[mv(200.0, 100.0), mv(300.0, 100.0), mv(500.0, 275.0)], pic(), true);
        assert_eq!(ptrs(&v), vec![(0.5, 0.5, 0)], "only the last hover position");
        let v = k.frame(&[btn(500.0, 275.0, true), mv(600.0, 275.0), mv(700.0, 275.0)], pic(), true);
        assert_eq!(ptrs(&v), vec![(0.5, 0.5, 1), (0.625, 0.5, 1), (0.75, 0.5, 1)]);
        // The drag leaves the picture (and the video area): clamped, still sent.
        let v = k.frame(&[mv(2000.0, 275.0), btn(2000.0, 275.0, false)], pic(), false);
        assert_eq!(ptrs(&v), vec![(1.0, 0.5, 1), (1.0, 0.5, 0)]);
        // Outside the video area with no button held: ignored.
        assert!(k.frame(&[mv(10.0, 10.0), btn(10.0, 10.0, true)], pic(), false).is_empty());
    }

    #[test]
    fn keys_modifiers_and_clipboard_shortcuts() {
        let mut k = KvmInput::default();
        let shift = Modifiers { shift: true, ..Modifiers::NONE };
        let v = k.frame(&[key(Key::A, true, shift), key(Key::A, false, shift), key(Key::Enter, true, Modifiers::NONE)], pic(), true);
        assert_eq!(
            keys(&v),
            vec![
                ("ShiftLeft".into(), true),
                ("KeyA".into(), true),
                ("KeyA".into(), false),
                ("ShiftLeft".into(), false),
                ("Enter".into(), true)
            ]
        );
        let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        let v = k.frame(&[Event::ModifiersChanged(ctrl), Event::Copy, key(Key::C, false, ctrl)], pic(), true);
        assert_eq!(keys(&v), vec![("ControlLeft".into(), true), ("KeyC".into(), true), ("KeyC".into(), false)]);
        // "Type clipboard": the next paste goes out as text, once.
        k.type_next_paste = true;
        let v = k.frame(&[Event::Paste("pa$$".into())], pic(), true);
        assert!(matches!(&v[..], [Control::KvmText { text }] if text == "pa$$"));
        let v = k.frame(&[Event::Paste("x".into())], pic(), true);
        assert_eq!(keys(&v), vec![("KeyV".into(), true), ("KeyV".into(), false)], "back to forwarding Ctrl+V");
        // Focus lost: everything released.
        let v = k.frame(&[Event::WindowFocused(false)], pic(), true);
        assert!(v.iter().any(|c| matches!(c, Control::KvmKeysUp)));
    }

    #[test]
    fn the_extra_key_of_iso_keyboards_is_sent() {
        let mut k = KvmInput::default();
        let v = k.frame(&[key(Key::IntlBackslash, true, Modifiers::NONE), key(Key::IntlBackslash, false, Modifiers::NONE)], pic(), true);
        assert_eq!(keys(&v), vec![("IntlBackslash".into(), true), ("IntlBackslash".into(), false)]);
    }

    fn paste_image() -> Event {
        Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::RED)))
    }

    #[test]
    fn ctrl_v_with_an_image_on_the_clipboard_reaches_the_source() {
        let mut k = KvmInput::default();
        let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        let v = k.frame(&[Event::ModifiersChanged(ctrl), paste_image(), key(Key::V, false, ctrl)], pic(), true);
        assert_eq!(keys(&v), vec![("ControlLeft".into(), true), ("KeyV".into(), true), ("KeyV".into(), false)]);
    }

    #[test]
    fn type_the_clipboard_without_text_does_not_type_a_later_paste() {
        // An empty clipboard gives no event at all.
        let mut k = KvmInput { type_next_paste: true, ..Default::default() };
        for _ in 0..5 {
            assert!(k.frame(&[], pic(), true).is_empty());
        }
        let v = k.frame(&[Event::Paste("secret".into())], pic(), true);
        assert_eq!(keys(&v), vec![("KeyV".into(), true), ("KeyV".into(), false)], "{v:?}");
        // An image ends it at once, and is not a Ctrl+V of the person.
        let mut k = KvmInput { type_next_paste: true, ..Default::default() };
        assert!(k.frame(&[paste_image()], pic(), true).is_empty());
        let v = k.frame(&[Event::Paste("secret".into())], pic(), true);
        assert_eq!(keys(&v), vec![("KeyV".into(), true), ("KeyV".into(), false)], "{v:?}");
        // The text arrives one frame after the request: typed.
        let mut k = KvmInput { type_next_paste: true, ..Default::default() };
        k.frame(&[], pic(), true);
        assert!(matches!(&k.frame(&[Event::Paste("x".into())], pic(), true)[..], [Control::KvmText { .. }]));
    }

    fn moves(v: &[Control]) -> Vec<(i16, i16, u8, i8)> {
        v.iter()
            .filter_map(|c| match c {
                Control::KvmMove { dx, dy, buttons, wheel } => Some((*dx, *dy, *buttons, *wheel)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_relative_mouse_sends_movement_not_positions() {
        let mut k =
            KvmInput { opts: InputOptions { relative: true, source_px_per_point: 2.0, ..Default::default() }, ..Default::default() };
        let d = |x: f32, y: f32| Event::MouseMoved(egui::vec2(x, y));
        // Hover: one message per frame, in source pixels; positions are ignored.
        let v = k.frame(&[d(3.0, 1.0), mv(500.0, 275.0), d(2.0, -1.0)], pic(), true);
        assert_eq!(moves(&v), vec![(10, 0, 0, 0)]);
        assert!(ptrs(&v).is_empty(), "no absolute positions in relative mode");
        // Slow movement adds up instead of being lost.
        k.opts.source_px_per_point = 0.4;
        assert!(moves(&k.frame(&[d(1.0, 0.0)], pic(), true)).is_empty());
        assert!(moves(&k.frame(&[d(1.0, 0.0)], pic(), true)).is_empty());
        assert_eq!(moves(&k.frame(&[d(1.0, 0.0)], pic(), true)), vec![(1, 0, 0, 0)]);
        // A drag: button down, every move, button up.
        k.opts.source_px_per_point = 1.0;
        let v = k.frame(&[btn(0.0, 0.0, true), d(5.0, 0.0), d(0.0, 7.0), btn(0.0, 0.0, false)], pic(), true);
        assert_eq!(moves(&v), vec![(0, 0, 1, 0), (5, 0, 1, 0), (0, 7, 1, 0), (0, 0, 0, 0)]);
        // A jump larger than a message holds is split, not cut off.
        let v = k.frame(&[d(4500.0, 0.0)], pic(), true);
        assert_eq!(moves(&v).iter().map(|m| m.0 as i32).sum::<i32>(), 4500);
        // Nothing is sent when the pointer is not over the picture.
        assert!(k.frame(&[d(50.0, 50.0)], pic(), false).is_empty());
        // Focus lost while a button is held: released.
        k.frame(&[btn(0.0, 0.0, true)], pic(), true);
        assert_eq!(moves(&k.frame(&[Event::WindowFocused(false)], pic(), true)), vec![(0, 0, 0, 0)]);
    }

    fn wheel_ev(y: f32) -> Event {
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        }
    }

    #[test]
    fn scroll_direction_and_speed_follow_the_profile() {
        let wheels = |v: &[Control]| -> i32 {
            v.iter()
                .map(|c| match c {
                    Control::KvmPointer { wheel, .. } | Control::KvmMove { wheel, .. } => *wheel as i32,
                    _ => 0,
                })
                .sum()
        };
        let mut k = KvmInput::default();
        assert_eq!(wheels(&k.frame(&[wheel_ev(1.0)], pic(), true)), 1);
        k.opts.invert_scroll = true;
        assert_eq!(wheels(&k.frame(&[wheel_ev(1.0)], pic(), true)), -1);
        k.opts = InputOptions { scroll_speed: 3.0, ..Default::default() };
        assert_eq!(wheels(&k.frame(&[wheel_ev(1.0)], pic(), true)), 3);
        k.opts = InputOptions { scroll_speed: f32::NAN, relative: true, ..Default::default() };
        assert_eq!(wheels(&k.frame(&[wheel_ev(-1.0)], pic(), true)), -1, "a bad speed is 1; the wheel also works with a relative mouse");
        k.reset();
        assert!(k.opts.relative, "reset keeps the options");
    }

    #[test]
    fn special_keys_press_in_order_and_release_in_reverse() {
        let v = combo(&["ControlLeft", "AltLeft", "Delete"]);
        assert_eq!(
            keys(&v),
            vec![
                ("ControlLeft".into(), true),
                ("AltLeft".into(), true),
                ("Delete".into(), true),
                ("Delete".into(), false),
                ("AltLeft".into(), false),
                ("ControlLeft".into(), false)
            ]
        );
        assert!(combo(&[]).is_empty());
        let mut names: Vec<&str> = SPECIAL_KEYS.iter().map(|(n, _)| *n).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), SPECIAL_KEYS.len(), "menu entries are unique");
        assert!(SPECIAL_KEYS.iter().all(|(_, c)| !c.is_empty() && c.len() <= 4));
    }

    #[test]
    fn repeats_are_not_sent_and_unknown_keys_ignored() {
        let mut k = KvmInput::default();
        let rep = Event::Key { key: Key::B, physical_key: Some(Key::B), pressed: true, repeat: true, modifiers: Modifiers::NONE };
        assert!(k.frame(&[rep], pic(), true).is_empty());
        assert!(k.frame(&[key(Key::F25, true, Modifiers::NONE)], pic(), true).is_empty());
        assert_eq!(dom_code(Key::Num7), Some("Digit7"));
    }

    #[test]
    fn wheel_and_release_while_dragging_on_focus_loss() {
        let mut k = KvmInput::default();
        let v = k.frame(
            &[
                mv(500.0, 275.0),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -30.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                    source: egui::MouseWheelSource::Unknown,
                },
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -30.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                    source: egui::MouseWheelSource::Unknown,
                },
            ],
            pic(),
            true,
        );
        assert!(matches!(v.last(), Some(Control::KvmPointer { wheel: -1, .. })));
        k.frame(&[btn(500.0, 275.0, true)], pic(), true);
        let v = k.frame(&[Event::WindowFocused(false)], pic(), true);
        assert_eq!(ptrs(&v), vec![(0.5, 0.5, 0)], "button released where it was");
    }

    /// Every key we send is a real `KeyboardEvent.code` name: egui reads it
    /// back as a key that maps to the same code (so the server, which uses the
    /// browser's names, gets the key the user pressed).
    #[test]
    fn every_mapped_key_has_a_browser_code_name() {
        let mut mapped = 0;
        for &k in Key::ALL {
            let Some(code) = dom_code(k) else { continue };
            mapped += 1;
            let back = Key::from_name(code).unwrap_or_else(|| panic!("{code} is not a code name egui knows ({k:?})"));
            assert_eq!(dom_code(back), Some(code), "{k:?} → {code} → {back:?}");
        }
        assert_eq!(
            mapped,
            26 + 10 + 24 + 5 + 18 + 6 + 4,
            "letters, digits, F1–F24, Enter/Esc/Backspace/Tab/Space, punctuation, editing, arrows"
        );
        // Shifted symbols are the same physical key as their plain one.
        for (a, b) in [(Key::Plus, Key::Equals), (Key::Colon, Key::Semicolon), (Key::Pipe, Key::Backslash), (Key::Questionmark, Key::Slash)]
        {
            assert_eq!(dom_code(a), dom_code(b));
        }
        assert_eq!(dom_code(Key::OpenCurlyBracket), Some("BracketLeft"));
        assert_eq!(dom_code(Key::CloseCurlyBracket), Some("BracketRight"));
        for unmapped in [Key::F25, Key::Copy, Key::Exclamationmark] {
            assert_eq!(dom_code(unmapped), None, "{unmapped:?}");
        }
    }

    #[test]
    fn odd_buttons_page_scrolling_and_logical_keys() {
        let mut k = KvmInput::default();
        // Each button has its own bit, also back and forward.
        let b = |button, pressed| Event::PointerButton { pos: egui::pos2(500.0, 275.0), button, pressed, modifiers: Modifiers::NONE };
        let v = k.frame(&[b(PointerButton::Secondary, true), b(PointerButton::Middle, true)], pic(), true);
        assert_eq!(ptrs(&v), vec![(0.5, 0.5, 2), (0.5, 0.5, 6)]);
        k.frame(&[b(PointerButton::Secondary, false), b(PointerButton::Middle, false)], pic(), true);
        let v = k.frame(&[b(PointerButton::Extra1, true), b(PointerButton::Extra2, true), b(PointerButton::Extra1, false)], pic(), true);
        assert_eq!(ptrs(&v), vec![(0.5, 0.5, 8), (0.5, 0.5, 24), (0.5, 0.5, 16)]);
        k.frame(&[b(PointerButton::Extra2, false)], pic(), true);
        // A page of scrolling is ten wheel clicks; the sum is capped.
        let page = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Page,
            delta: egui::vec2(0.0, 0.1),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        };
        let v = k.frame(&[page], pic(), true);
        assert_eq!(v.iter().filter(|c| matches!(c, Control::KvmPointer { wheel: 1, .. })).count(), 1);
        // No wheel outside the picture.
        assert!(k.frame(&[wheel_ev(3.0)], pic(), false).is_empty());
        // Without a physical key the logical one is used; releasing a key
        // that was never sent as down sends nothing.
        let logical = Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        assert_eq!(keys(&k.frame(&[logical], pic(), true)), vec![("KeyZ".into(), true)]);
        assert!(keys(&k.frame(&[key(Key::Q, false, Modifiers::NONE)], pic(), true)).is_empty());
        // Cut is sent as Ctrl+X's key again; focus loss lets go of the held Z.
        assert_eq!(keys(&k.frame(&[Event::Cut], pic(), true)), vec![("KeyX".into(), true), ("KeyX".into(), false)]);
        assert_eq!(k.frame(&[Event::WindowFocused(false)], pic(), true), vec![Control::KvmKeysUp]);
        assert!(k.all_up().is_empty(), "nothing held: nothing to release");
        // Long pasted text is cut to what the server takes.
        k.type_next_paste = true;
        let v = k.frame(&[Event::Paste("x".repeat(5000))], pic(), true);
        assert!(matches!(&v[..], [Control::KvmText { text }] if text.len() == 4096));
    }

    #[test]
    fn a_relative_mouse_sends_each_button_and_releases_without_a_position() {
        let mut k = KvmInput { opts: InputOptions { relative: true, ..Default::default() }, ..Default::default() };
        let b = |button, pressed| Event::PointerButton { pos: egui::pos2(0.0, 0.0), button, pressed, modifiers: Modifiers::NONE };
        let v = k.frame(&[b(PointerButton::Extra2, true), b(PointerButton::Extra2, false)], pic(), true);
        assert_eq!(v, [16, 0].map(|buttons| Control::KvmMove { dx: 0, dy: 0, buttons, wheel: 0 }));
        // Not over the picture and no button held: buttons are not sent either.
        assert!(k.frame(&[b(PointerButton::Primary, true)], pic(), false).is_empty());
        k.frame(&[b(PointerButton::Secondary, true)], pic(), true);
        assert_eq!(k.all_up(), vec![Control::KvmMove { dx: 0, dy: 0, buttons: 0, wheel: 0 }]);
        // An absolute mouse that never moved has no place to release at: only the state is cleared.
        let mut k = KvmInput { buttons: 1, ..Default::default() };
        assert!(k.all_up().is_empty());
    }
}
