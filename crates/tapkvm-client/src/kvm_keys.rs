//! Key combinations for the box that need no window system: the desktop's
//! Send keys menu and the Android app's (crates/tapkvm-mobile/src/keys.rs). Kept apart from
//! kvm_input.rs so the Android engine builds without egui.

use tapkvm_proto::Control;

/// Key combinations a window can't type itself, because this computer's own
/// system takes them first: (menu text, keys held together, in order).
pub const SPECIAL_KEYS: &[(&str, &[&str])] = &[
    ("Ctrl+Alt+Del", &["ControlLeft", "AltLeft", "Delete"]),
    ("Alt+Tab", &["AltLeft", "Tab"]),
    ("Alt+F4", &["AltLeft", "F4"]),
    ("Windows / Super key", &["MetaLeft"]),
    ("Ctrl+Esc", &["ControlLeft", "Escape"]),
    ("Ctrl+Shift+Esc", &["ControlLeft", "ShiftLeft", "Escape"]),
    ("Windows+L (lock)", &["MetaLeft", "KeyL"]),
    ("Windows+D (desktop)", &["MetaLeft", "KeyD"]),
    ("Print Screen", &["PrintScreen"]),
    ("Alt+Print Screen", &["AltLeft", "PrintScreen"]),
    ("Menu key", &["ContextMenu"]),
    ("Escape", &["Escape"]),
    ("Ctrl+Alt+F1 (Linux console 1)", &["ControlLeft", "AltLeft", "F1"]),
    ("Ctrl+Alt+F2 (Linux console 2)", &["ControlLeft", "AltLeft", "F2"]),
    ("Ctrl+Alt+F7 (Linux desktop)", &["ControlLeft", "AltLeft", "F7"]),
];

/// The messages for a key combination: every key down in order, then up in
/// reverse, as a person would press it.
pub fn combo(codes: &[&str]) -> Vec<Control> {
    codes
        .iter()
        .map(|c| Control::KvmKey { code: (*c).into(), down: true })
        .chain(codes.iter().rev().map(|c| Control::KvmKey { code: (*c).into(), down: false }))
        .collect()
}
