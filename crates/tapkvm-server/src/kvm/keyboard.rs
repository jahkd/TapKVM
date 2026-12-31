//! Keyboard: key codes to USB usages, and the 8-byte report of what is held down.
//!
//! Part of remote keyboard/mouse (`kvm/mod.rs` has the controller and settings; D44).

// ------------------------------------------------------------------ keyboard

/// HID modifier bit for a DOM `code`, if it is a modifier.
pub fn modifier_bit(code: &str) -> Option<u8> {
    Some(match code {
        "ControlLeft" => 0x01,
        "ShiftLeft" => 0x02,
        "AltLeft" => 0x04,
        "MetaLeft" | "OSLeft" => 0x08,
        "ControlRight" => 0x10,
        "ShiftRight" => 0x20,
        "AltRight" => 0x40,
        "MetaRight" | "OSRight" => 0x80,
        _ => return None,
    })
}

/// HID keyboard usage (page 0x07) for a DOM `KeyboardEvent.code`.
pub fn usage(code: &str) -> Option<u8> {
    if let Some(c) = code.strip_prefix("Key")
        && c.len() == 1
        && c.as_bytes()[0].is_ascii_uppercase()
    {
        return Some(4 + (c.as_bytes()[0] - b'A'));
    }
    if let Some(d) = code.strip_prefix("Digit")
        && d.len() == 1
        && d.as_bytes()[0].is_ascii_digit()
    {
        let n = d.as_bytes()[0] - b'0';
        return Some(if n == 0 { 39 } else { 29 + n });
    }
    if let Some(f) = code.strip_prefix('F')
        && let Ok(n) = f.parse::<u8>()
        && (1..=24).contains(&n)
    {
        return Some(if n <= 12 { 57 + n } else { 91 + n });
    }
    if let Some(d) = code.strip_prefix("Numpad")
        && d.len() == 1
        && d.as_bytes()[0].is_ascii_digit()
    {
        let n = d.as_bytes()[0] - b'0';
        return Some(if n == 0 { 98 } else { 88 + n });
    }
    Some(match code {
        "Enter" => 40,
        "Escape" => 41,
        "Backspace" => 42,
        "Tab" => 43,
        "Space" => 44,
        "Minus" => 45,
        "Equal" => 46,
        "BracketLeft" => 47,
        "BracketRight" => 48,
        "Backslash" => 49,
        "Semicolon" => 51,
        "Quote" => 52,
        "Backquote" => 53,
        "Comma" => 54,
        "Period" => 55,
        "Slash" => 56,
        "CapsLock" => 57,
        "PrintScreen" => 70,
        "ScrollLock" => 71,
        "Pause" => 72,
        "Insert" => 73,
        "Home" => 74,
        "PageUp" => 75,
        "Delete" => 76,
        "End" => 77,
        "PageDown" => 78,
        "ArrowRight" => 79,
        "ArrowLeft" => 80,
        "ArrowDown" => 81,
        "ArrowUp" => 82,
        "NumLock" => 83,
        "NumpadDivide" => 84,
        "NumpadMultiply" => 85,
        "NumpadSubtract" => 86,
        "NumpadAdd" => 87,
        "NumpadEnter" => 88,
        "NumpadDecimal" => 99,
        "IntlBackslash" => 100,
        "ContextMenu" => 101,
        "NumpadEqual" => 103,
        "NumpadComma" => 133,
        // Japanese and Korean keyboards.
        "IntlRo" => 135,
        "KanaMode" => 136,
        "IntlYen" => 137,
        "Convert" => 138,
        "NonConvert" => 139,
        "Lang1" => 144,
        "Lang2" => 145,
        _ => return None,
    })
}

/// HID consumer usage (page 0x0C) for the DOM `code` of a media key.
pub fn media_usage(code: &str) -> Option<u16> {
    Some(match code {
        "AudioVolumeUp" => 0xE9,
        "AudioVolumeDown" => 0xEA,
        "AudioVolumeMute" => 0xE2,
        "MediaPlayPause" => 0xCD,
        "MediaTrackNext" => 0xB5,
        "MediaTrackPrevious" => 0xB6,
        "MediaStop" => 0xB7,
        _ => return None,
    })
}

/// Pressed keys → 8-byte boot keyboard report. More than 6 keys: the newest
/// 6 are reported (simple and good enough for menus).
#[derive(Debug, Default, Clone)]
pub struct Keyboard {
    mods: u8,
    keys: Vec<u8>,
}

impl Keyboard {
    /// Apply a key event; returns the new report if anything changed.
    pub fn key(&mut self, code: &str, down: bool) -> Option<[u8; 8]> {
        let before = self.report();
        if let Some(b) = modifier_bit(code) {
            if down { self.mods |= b } else { self.mods &= !b }
        } else {
            let u = usage(code)?;
            self.keys.retain(|k| *k != u);
            if down {
                self.keys.push(u);
            }
        }
        let r = self.report();
        (r != before).then_some(r)
    }

    pub fn report(&self) -> [u8; 8] {
        let mut r = [0u8; 8];
        r[0] = self.mods;
        for (i, k) in self.keys.iter().rev().take(6).enumerate() {
            r[2 + i] = *k;
        }
        r
    }

    pub fn release_all(&mut self) {
        self.mods = 0;
        self.keys.clear();
    }

    pub fn any_down(&self) -> bool {
        self.mods != 0 || !self.keys.is_empty()
    }
}
