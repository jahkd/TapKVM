//! Keys for the box from the viewer's keyboard bar (D166): a key with the
//! sticky modifiers held, and text from the phone's keyboard.

use crate::kvm_keys as kvm_input;
use tapkvm_proto::Control;

/// A key from the keyboard bar, pressed with the modifiers that are on.
pub fn key_press(sticky: &[String], code: &str) -> Vec<Control> {
    let codes: Vec<&str> = sticky.iter().map(String::as_str).chain([code]).collect();
    kvm_input::combo(&codes)
}

/// What the phone's keyboard typed, for the box: the text as it is. With a
/// modifier on, one letter or digit becomes that key combination (Ctrl, then
/// "c", is Ctrl+C).
pub fn typed_events(text: &str, sticky: &[String]) -> Vec<Control> {
    if text.is_empty() {
        return vec![];
    }
    let mut chars = text.chars();
    if let (Some(c), None, false) = (chars.next(), chars.next(), sticky.is_empty()) {
        let code = match c.to_ascii_lowercase() {
            l @ 'a'..='z' => Some(format!("Key{}", l.to_ascii_uppercase())),
            d @ '0'..='9' => Some(format!("Digit{d}")),
            _ => None,
        };
        if let Some(code) = code {
            return key_press(sticky, &code);
        }
    }
    vec![Control::KvmText { text: text.to_string() }]
}

/// The combinations a phone has no keys for (the desktop's Send keys menu).
pub fn special_labels() -> Vec<&'static str> {
    kvm_input::SPECIAL_KEYS.iter().map(|(l, _)| *l).collect()
}

/// Combination `i` of [`special_labels`], or nothing for another number.
pub fn special(i: usize) -> Vec<Control> {
    kvm_input::SPECIAL_KEYS.get(i).map(|(_, codes)| kvm_input::combo(codes)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn down(c: &Control) -> Option<(String, bool)> {
        match c {
            Control::KvmKey { code, down } => Some((code.clone(), *down)),
            _ => None,
        }
    }

    #[test]
    fn a_key_goes_with_the_sticky_modifiers() {
        let keys: Vec<_> = key_press(&["ControlLeft".into()], "KeyC").iter().filter_map(down).collect();
        assert_eq!(keys, [("ControlLeft".into(), true), ("KeyC".into(), true), ("KeyC".into(), false), ("ControlLeft".into(), false)]);
        let alone: Vec<_> = key_press(&[], "Enter").iter().filter_map(down).collect();
        assert_eq!(alone, [("Enter".into(), true), ("Enter".into(), false)]);
    }

    #[test]
    fn typed_text_is_text_unless_a_modifier_is_on() {
        assert_eq!(typed_events("héllo", &[]), [Control::KvmText { text: "héllo".into() }]);
        assert!(typed_events("", &[]).is_empty());
        let ctrl_c: Vec<_> = typed_events("c", &["ControlLeft".into()]).iter().filter_map(down).collect();
        assert_eq!(ctrl_c[1], ("KeyC".into(), true), "Ctrl then c is Ctrl+C");
        let digit: Vec<_> = typed_events("5", &["AltLeft".into()]).iter().filter_map(down).collect();
        assert_eq!(digit[1], ("Digit5".into(), true));
        assert_eq!(typed_events("ab", &["ShiftLeft".into()]), [Control::KvmText { text: "ab".into() }], "more than one letter stays text");
    }

    #[test]
    fn the_special_keys_are_the_desktop_ones() {
        let labels = special_labels();
        assert_eq!(labels.len(), kvm_input::SPECIAL_KEYS.len());
        assert!(labels.iter().any(|l| l.contains("Ctrl+Alt+Del")), "{labels:?}");
        assert!(!special(0).is_empty());
        assert!(special(9999).is_empty(), "no combination for a number out of range");
    }
}
