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
}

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
        _ => 0,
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

    /// Translate one frame's input events. `pic` is the picture's rectangle on
    /// screen; `hovered` says whether the pointer is over the video area (a
    /// drag that started there keeps going outside it).
    pub fn frame(&mut self, events: &[Event], pic: Rect, hovered: bool) -> Vec<Control> {
        let mut out = vec![];
        for ev in events {
            match ev {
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
                    self.wheel = (self.wheel + delta.y / per_click).clamp(-10.0, 10.0);
                    while self.wheel.abs() >= 1.0 {
                        let w: i8 = if self.wheel > 0.0 { 1 } else { -1 };
                        self.wheel -= w as f32;
                        let at = self.hover.or(self.last).unwrap_or((0.5, 0.5));
                        self.ptr(&mut out, at, w);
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
                // egui swallows the key press of Ctrl+C/X/V; send it again.
                Event::Copy | Event::Cut | Event::Paste(_) => {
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
        if let Some(at) = self.hover.take() {
            self.ptr(&mut out, at, 0);
        }
        out
    }

    /// Release everything (focus lost, control ended).
    pub fn all_up(&mut self) -> Vec<Control> {
        let mut out = vec![];
        if self.buttons != 0 {
            self.buttons = 0;
            if let Some(at) = self.last {
                self.ptr(&mut out, at, 0);
            }
        }
        if !self.held.is_empty() {
            self.held.clear();
            out.push(Control::KvmKeysUp);
        }
        out
    }

    pub fn reset(&mut self) {
        *self = Self::default();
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
    fn repeats_are_not_sent_and_unknown_keys_ignored() {
        let mut k = KvmInput::default();
        let rep = Event::Key { key: Key::B, physical_key: Some(Key::B), pressed: true, repeat: true, modifiers: Modifiers::NONE };
        assert!(k.frame(&[rep], pic(), true).is_empty());
        assert!(k.frame(&[key(Key::F20, true, Modifiers::NONE)], pic(), true).is_empty());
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
}
