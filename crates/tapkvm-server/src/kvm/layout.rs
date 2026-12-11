//! Keyboard layouts: which key types a character (DECISIONS.md D73).
//!
//! A USB keyboard sends key *positions*, not characters; the HDMI source turns
//! a position into a character with its own layout setting. So to type text
//! (the "Send text" box, paste, a macro's `type` line) the server has to know
//! which layout the **source** is set to (`kvm.layout`). Live typing is not
//! affected: a pressed key is forwarded as the position it has.
//!
//! One layout is four strings over the same 48 key positions ([`KEYS`]): what
//! each key gives alone, with Shift, with AltGr and with Shift+AltGr (`\0` =
//! nothing typeable). Characters that sit on a *dead* key (a key that waits
//! for the next letter to put an accent on it) are in `dead`: they are typed
//! as that key followed by Space, which is how one gets the bare character.
//!
//! The tables follow the standard Windows layouts. Linux and macOS sources
//! differ for a few AltGr and dead-key characters. Only `us` has been tried
//! against a real source so far (ROADMAP B7).

/// The 48 character keys in the order the layout strings use: the number row,
/// then the three letter rows, top to bottom, left to right. `IntlBackslash`
/// is the extra key next to the left Shift on ISO keyboards.
pub const KEYS: [&str; 48] = [
    "Backquote",
    "Digit1",
    "Digit2",
    "Digit3",
    "Digit4",
    "Digit5",
    "Digit6",
    "Digit7",
    "Digit8",
    "Digit9",
    "Digit0",
    "Minus",
    "Equal",
    "KeyQ",
    "KeyW",
    "KeyE",
    "KeyR",
    "KeyT",
    "KeyY",
    "KeyU",
    "KeyI",
    "KeyO",
    "KeyP",
    "BracketLeft",
    "BracketRight",
    "KeyA",
    "KeyS",
    "KeyD",
    "KeyF",
    "KeyG",
    "KeyH",
    "KeyJ",
    "KeyK",
    "KeyL",
    "Semicolon",
    "Quote",
    "Backslash",
    "IntlBackslash",
    "KeyZ",
    "KeyX",
    "KeyC",
    "KeyV",
    "KeyB",
    "KeyN",
    "KeyM",
    "Comma",
    "Period",
    "Slash",
];

/// Modifier bits of a [`Stroke`].
pub const SHIFT: u8 = 1;
pub const ALTGR: u8 = 2;

pub struct Layout {
    pub id: &'static str,
    pub name: &'static str,
    base: &'static str,
    shift: &'static str,
    altgr: &'static str,
    shift_altgr: &'static str,
    /// (character, key, modifiers): on a dead key, typed as key then Space.
    dead: &'static [(char, &'static str, u8)],
}

/// How to type one character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stroke {
    pub code: &'static str,
    pub shift: bool,
    pub altgr: bool,
    /// Follow with Space (the character is on a dead key).
    pub then_space: bool,
}

const NONE: &str = "\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";

pub const LAYOUTS: &[Layout] = &[
    Layout {
        id: "us",
        name: "English (US)",
        base: "`1234567890-=qwertyuiop[]asdfghjkl;'\\\0zxcvbnm,./",
        shift: "~!@#$%^&*()_+QWERTYUIOP{}ASDFGHJKL:\"|\0ZXCVBNM<>?",
        altgr: NONE,
        shift_altgr: NONE,
        dead: &[],
    },
    Layout {
        id: "uk",
        name: "English (UK)",
        base: "`1234567890-=qwertyuiop[]asdfghjkl;'#\\zxcvbnm,./",
        shift: "¬!\"£$%^&*()_+QWERTYUIOP{}ASDFGHJKL:@~|ZXCVBNM<>?",
        altgr: "¦\0\0\0€\0\0\0\0\0\0\0\0\0\0é\0\0\0ú\0ó\0\0\0á\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
        shift_altgr: NONE,
        dead: &[],
    },
    Layout {
        id: "de",
        name: "German",
        base: "\x001234567890ß\0qwertzuiopü+asdfghjklöä#<yxcvbnm,.-",
        shift: "°!\"§$%&/()=?\0QWERTZUIOPÜ*ASDFGHJKLÖÄ'>YXCVBNM;:_",
        altgr: "\0\0²³\0\0\0{[]}\\\0@\0€\0\0\0\0\0\0\0\0~\0\0\0\0\0\0\0\0\0\0\0\0|\0\0\0\0\0\0µ\0\0\0",
        shift_altgr: NONE,
        dead: &[('^', "Backquote", 0), ('´', "Equal", 0), ('`', "Equal", SHIFT)],
    },
    Layout {
        id: "fr",
        name: "French (AZERTY)",
        base: "²&é\"'(-è_çà)=azertyuiop\0$qsdfghjklmù*<wxcvbn,;:!",
        shift: "\x001234567890°+AZERTYUIOP\0£QSDFGHJKLM%µ>WXCVBN?./§",
        altgr: "\0\0\0#{[|\0\\^@]}\0\0€\0\0\0\0\0\0\0\0¤\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
        shift_altgr: NONE,
        dead: &[('~', "Digit2", ALTGR), ('`', "Digit7", ALTGR), ('¨', "BracketLeft", SHIFT)],
    },
    Layout {
        id: "es",
        name: "Spanish",
        base: "º1234567890'¡qwertyuiop\0+asdfghjklñ\0ç<zxcvbnm,.-",
        shift: "ª!\"·$%&/()=?¿QWERTYUIOP\0*ASDFGHJKLÑ\0Ç>ZXCVBNM;:_",
        altgr: "\\|@#\0\0¬\0\0\0\0\0\0\0\0€\0\0\0\0\0\0\0[]\0\0\0\0\0\0\0\0\0\0{}\0\0\0\0\0\0\0\0\0\0\0",
        shift_altgr: NONE,
        dead: &[('`', "BracketLeft", 0), ('^', "BracketLeft", SHIFT), ('´', "Quote", 0), ('¨', "Quote", SHIFT), ('~', "Digit4", ALTGR)],
    },
    Layout {
        id: "it",
        name: "Italian",
        base: "\\1234567890'ìqwertyuiopè+asdfghjklòàù<zxcvbnm,.-",
        shift: "|!\"£$%&/()=?^QWERTYUIOPé*ASDFGHJKLç°§>ZXCVBNM;:_",
        altgr: "\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0€\0\0\0\0\0\0\0[]\0\0\0\0\0\0\0\0\0@#\0\0\0\0\0\0\0\0\0\0\0\0",
        shift_altgr: "\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0{}\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
        dead: &[],
    },
];

pub fn by_id(id: &str) -> Option<&'static Layout> {
    LAYOUTS.iter().find(|l| l.id == id)
}

/// The layout used when nothing is set: what nearly every DVR and BIOS assumes.
pub fn default() -> &'static Layout {
    &LAYOUTS[0]
}

impl Layout {
    /// How to type `ch` on a source set to this layout. `None`: it has no key.
    pub fn stroke(&self, ch: char) -> Option<Stroke> {
        let plain = |code, shift, altgr| Some(Stroke { code, shift, altgr, then_space: false });
        match ch {
            '\n' => return plain("Enter", false, false),
            '\t' => return plain("Tab", false, false),
            ' ' => return plain("Space", false, false),
            '\0' => return None,
            _ => {}
        }
        for (table, shift, altgr) in
            [(self.base, false, false), (self.shift, true, false), (self.altgr, false, true), (self.shift_altgr, true, true)]
        {
            if let Some(i) = table.chars().position(|c| c == ch) {
                return plain(KEYS[i], shift, altgr);
            }
        }
        self.dead.iter().find(|(c, _, _)| *c == ch).map(|(_, code, mods)| Stroke {
            code,
            shift: mods & SHIFT != 0,
            altgr: mods & ALTGR != 0,
            then_space: true,
        })
    }

    /// Printable ASCII this layout can't type (shown in the admin page).
    pub fn missing_ascii(&self) -> String {
        (' '..='~').filter(|c| self.stroke(*c).is_none()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_covers_the_48_keys_and_every_key_is_known() {
        for k in KEYS {
            assert!(crate::kvm::usage(k).is_some(), "{k} has no USB usage");
        }
        for l in LAYOUTS {
            for (what, t) in [("base", l.base), ("shift", l.shift), ("altgr", l.altgr), ("shift_altgr", l.shift_altgr)] {
                assert_eq!(t.chars().count(), 48, "{} {what}", l.id);
            }
            for (c, code, _) in l.dead {
                assert!(KEYS.contains(code), "{} dead {c}", l.id);
            }
            assert_eq!(by_id(l.id).map(|x| x.name), Some(l.name));
        }
        assert_eq!(default().id, "us");
        assert!(by_id("klingon").is_none());
    }

    /// The same character is never reachable two ways within one layout's
    /// plain tables (a typo in a table usually shows up as a duplicate).
    #[test]
    fn no_character_is_listed_twice() {
        for l in LAYOUTS {
            let all: Vec<char> = [l.base, l.shift, l.altgr, l.shift_altgr].iter().flat_map(|t| t.chars()).filter(|c| *c != '\0').collect();
            let mut seen = std::collections::BTreeSet::new();
            for c in &all {
                assert!(seen.insert(*c), "{}: {c:?} appears twice", l.id);
            }
            for (c, _, _) in l.dead {
                assert!(!seen.contains(c), "{}: {c:?} is both plain and dead", l.id);
            }
        }
    }

    #[test]
    fn us_types_all_of_ascii() {
        let us = by_id("us").unwrap();
        assert_eq!(us.missing_ascii(), "");
        assert_eq!(us.stroke('a'), Some(Stroke { code: "KeyA", shift: false, altgr: false, then_space: false }));
        assert_eq!(us.stroke('A').map(|s| (s.code, s.shift)), Some(("KeyA", true)));
        assert_eq!(us.stroke('@').map(|s| (s.code, s.shift)), Some(("Digit2", true)));
        assert_eq!(us.stroke('\\').map(|s| s.code), Some("Backslash"));
        assert_eq!(us.stroke('\n').map(|s| s.code), Some("Enter"));
        assert_eq!(us.stroke('é'), None);
    }

    /// The characters people get wrong when the layout is not US.
    #[test]
    fn the_well_known_differences() {
        let s = |id: &str, c: char| {
            let k = by_id(id).unwrap().stroke(c).unwrap_or_else(|| panic!("{id} can't type {c:?}"));
            (k.code, k.shift, k.altgr, k.then_space)
        };
        // German: y and z swapped, @ on AltGr+Q, / on Shift+7, ^ is a dead key.
        assert_eq!(s("de", 'z'), ("KeyY", false, false, false));
        assert_eq!(s("de", 'y'), ("KeyZ", false, false, false));
        assert_eq!(s("de", '@'), ("KeyQ", false, true, false));
        assert_eq!(s("de", '/'), ("Digit7", true, false, false));
        assert_eq!(s("de", '\\'), ("Minus", false, true, false));
        assert_eq!(s("de", '^'), ("Backquote", false, false, true));
        assert_eq!(s("de", '-'), ("Slash", false, false, false));
        // French: a and q swapped, digits need Shift, @ on AltGr+0, . needs Shift.
        assert_eq!(s("fr", 'a'), ("KeyQ", false, false, false));
        assert_eq!(s("fr", 'm'), ("Semicolon", false, false, false));
        assert_eq!(s("fr", '1'), ("Digit1", true, false, false));
        assert_eq!(s("fr", '@'), ("Digit0", false, true, false));
        assert_eq!(s("fr", '.'), ("Comma", true, false, false));
        assert_eq!(s("fr", '~'), ("Digit2", false, true, true));
        // UK: " and @ swapped against US, # has its own key, \ next to left Shift.
        assert_eq!(s("uk", '"'), ("Digit2", true, false, false));
        assert_eq!(s("uk", '@'), ("Quote", true, false, false));
        assert_eq!(s("uk", '#'), ("Backslash", false, false, false));
        assert_eq!(s("uk", '\\'), ("IntlBackslash", false, false, false));
        assert_eq!(s("uk", '£'), ("Digit3", true, false, false));
        // Spanish: @ on AltGr+2, ñ has a key; Italian: { needs Shift+AltGr.
        assert_eq!(s("es", '@'), ("Digit2", false, true, false));
        assert_eq!(s("es", 'ñ'), ("Semicolon", false, false, false));
        assert_eq!(s("it", '@'), ("Semicolon", false, true, false));
        assert_eq!(s("it", '{'), ("BracketLeft", true, true, false));
    }

    /// What each layout can't type from ASCII is known and small (and listed
    /// in docs/USER-GUIDE.md): a wrong table would change these.
    #[test]
    fn ascii_gaps_are_the_documented_ones() {
        let gaps: Vec<(&str, String)> = LAYOUTS.iter().map(|l| (l.id, l.missing_ascii())).collect();
        assert_eq!(
            gaps,
            [("us", "".into()), ("uk", "".into()), ("de", "".into()), ("fr", "".into()), ("es", "".into()), ("it", "`~".into())]
        );
    }
}
