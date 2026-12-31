//! Typing for the user: text as key presses in the source's layout, and
//! macros (saved key sequences). DECISIONS.md D73.
//!
//! Both are played **by the server**, so the web page, the apps and anything
//! else that can send `kvm_text` / `kvm_macro` behave the same, and a macro
//! keeps its timing whatever the viewer's connection does. Playback goes
//! through the same `Kvm::key` as live typing: only the viewer who holds
//! control can start it, and it stops the moment control is released or taken
//! over.
//!
//! A macro is a few lines of text:
//!
//! ```text
//! # log in to the recorder's menu
//! Ctrl+Alt+Delete
//! wait 800
//! type admin
//! Tab
//! type {the password is NOT stored here: type it yourself}
//! Enter
//! ```
//!
//! * a key or a combination: `Enter`, `F2`, `Ctrl+Alt+Delete`, `Win+R`, `Shift+Tab`
//!   (pressed in order, released in reverse);
//! * `type <text>`: the rest of the line, typed in the source's layout;
//! * `wait <milliseconds>` (1–10000);
//! * `#` starts a comment line; empty lines are ignored.

use super::layout::Layout;
use super::*;
use serde::{Deserialize, Serialize};

/// Longest text one `kvm_text` may carry (characters).
pub const MAX_TEXT: usize = 4096;
pub const MAX_MACROS: usize = 50;
/// The most bytes the JSON list of macros may have: every script at its longest
/// (4000 characters of up to 4 bytes) with the names and the escaping.
const MAX_MACROS_JSON: usize = MAX_MACROS * 4000 * 6;
pub const MAX_SCRIPT: usize = 4000;
pub const MAX_LINES: usize = 200;
/// A macro may not wait longer than this in total.
pub const MAX_WAIT_MS: u64 = 60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Key { code: String, down: bool },
    Wait(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Macro {
    pub name: String,
    pub script: String,
}

/// 1–40 characters: letters, digits, space, `-`, `_`, `.`, `+`.
pub fn valid_name(n: &str) -> bool {
    let n2 = n.trim();
    n2 == n && (1..=40).contains(&n.chars().count()) && n.chars().all(|c| c.is_alphanumeric() || " -_.+".contains(c))
}

fn tap(out: &mut Vec<Step>, code: &str) {
    out.push(Step::Key { code: code.into(), down: true });
    out.push(Step::Key { code: code.into(), down: false });
}

/// Append the key presses that type `text` on a source set to `layout`.
/// Returns the characters that have no key there (each once, in order).
pub fn text_steps(layout: &Layout, text: &str, out: &mut Vec<Step>) -> String {
    let mut skipped = String::new();
    for ch in text.replace("\r\n", "\n").replace('\r', "\n").chars() {
        let Some(s) = layout.stroke(ch) else {
            if !skipped.contains(ch) {
                skipped.push(ch);
            }
            continue;
        };
        let mods: Vec<&str> = [(s.shift, "ShiftLeft"), (s.altgr, "AltRight")].into_iter().filter_map(|(on, m)| on.then_some(m)).collect();
        for m in &mods {
            out.push(Step::Key { code: (*m).into(), down: true });
        }
        tap(out, s.code);
        for m in mods.iter().rev() {
            out.push(Step::Key { code: (*m).into(), down: false });
        }
        if s.then_space {
            tap(out, "Space");
        }
    }
    skipped
}

/// A key name as people write it → the key code the keyboard layer knows.
pub fn key_code(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let code = match lower.as_str() {
        "ctrl" | "control" => "ControlLeft",
        "alt" | "option" => "AltLeft",
        "altgr" => "AltRight",
        "shift" => "ShiftLeft",
        "win" | "windows" | "meta" | "super" | "cmd" | "command" => "MetaLeft",
        "enter" | "return" => "Enter",
        "esc" | "escape" => "Escape",
        "tab" => "Tab",
        "space" | "spacebar" => "Space",
        "backspace" | "bksp" => "Backspace",
        "del" | "delete" => "Delete",
        "ins" | "insert" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pgup" | "pageup" => "PageUp",
        "pgdn" | "pagedown" => "PageDown",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "menu" | "apps" => "ContextMenu",
        "prtsc" | "printscreen" => "PrintScreen",
        "capslock" => "CapsLock",
        _ => "",
    };
    let code = if !code.is_empty() {
        code.to_string()
    } else if lower.len() == 1 && lower.as_bytes()[0].is_ascii_lowercase() {
        format!("Key{}", lower.to_ascii_uppercase())
    } else if lower.len() == 1 && lower.as_bytes()[0].is_ascii_digit() {
        format!("Digit{lower}")
    } else if lower.len() >= 2 && lower.starts_with('f') && lower[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) {
        lower.to_ascii_uppercase()
    } else {
        // A key code as the browser names it (`Minus`, `NumpadEnter`, `ControlRight`…).
        name.to_string()
    };
    usage_or_modifier(&code).then_some(code)
}

fn usage_or_modifier(code: &str) -> bool {
    usage(code).is_some() || modifier_bit(code).is_some()
}

/// Turn a macro's text into steps. Errors name the line.
pub fn parse(script: &str, layout: &Layout) -> Result<Vec<Step>, String> {
    if script.len() > MAX_SCRIPT {
        return Err(format!("too long (at most {MAX_SCRIPT} characters)"));
    }
    let (mut out, mut waited, mut lines) = (Vec::new(), 0u64, 0usize);
    for (i, raw) in script.lines().enumerate() {
        let n = i + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        lines += 1;
        if lines > MAX_LINES {
            return Err(format!("too many lines (at most {MAX_LINES})"));
        }
        if let Some(text) = raw.trim_start().strip_prefix("type ") {
            let skipped = text_steps(layout, text, &mut out);
            if !skipped.is_empty() {
                return Err(format!("line {n}: the {} layout has no key for: {skipped}", layout.name));
            }
        } else if let Some(ms) = line.strip_prefix("wait ") {
            let ms: u64 = ms
                .trim()
                .parse()
                .ok()
                .filter(|v| (1..=10_000).contains(v))
                .ok_or(format!("line {n}: wait takes milliseconds, 1 to 10000"))?;
            waited += ms;
            if waited > MAX_WAIT_MS {
                return Err(format!("line {n}: more than {} seconds of waiting in total", MAX_WAIT_MS / 1000));
            }
            out.push(Step::Wait(ms));
        } else {
            let mut codes = vec![];
            for tok in line.split('+').map(str::trim) {
                let code = key_code(tok).ok_or(format!(
                    "line {n}: unknown key \"{tok}\" (examples: Enter, F2, Ctrl+Alt+Delete, Win+R. Text goes after \"type \")"
                ))?;
                if codes.contains(&code) {
                    return Err(format!("line {n}: {tok} is there twice"));
                }
                codes.push(code);
            }
            if codes.len() > 6 {
                return Err(format!("line {n}: at most 6 keys at once"));
            }
            for c in &codes {
                out.push(Step::Key { code: c.clone(), down: true });
            }
            for c in codes.iter().rev() {
                out.push(Step::Key { code: c.clone(), down: false });
            }
        }
    }
    if out.is_empty() {
        return Err("nothing to do: add a key, a \"type …\" line or a \"wait …\" line".into());
    }
    Ok(out)
}

// ------------------------------------------------------------- settings

/// The layout the HDMI source is set to (`kvm.layout`, default US).
pub fn layout(app: &App) -> &'static Layout {
    app.db.setting("kvm.layout").ok().flatten().as_deref().and_then(layout::by_id).unwrap_or_else(layout::default)
}

/// Pause after every key event while typing (`kvm.type_delay_ms`, default 10).
pub fn delay(app: &App) -> Duration {
    Duration::from_millis(app.setting_u32("kvm.type_delay_ms", 10).min(200) as u64)
}

/// Saved macros (DB setting `kvm.macros`, JSON), sorted by name.
pub fn macros_of(db: &crate::db::Db) -> Vec<Macro> {
    let mut v: Vec<Macro> = db.setting("kvm.macros").ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    v.sort_by_key(|m| m.name.to_lowercase());
    v
}

/// The `kvm.macros` setting as given to `admin config set` (G13): a JSON list
/// of `{name, script}` with valid, unique names, at most [`MAX_MACROS`], each
/// script at most 4000 characters. Scripts are parsed against the source's
/// keyboard layout when they run (the layout is a setting of its own).
pub fn validate_macros_json(v: &str) -> Result<String, String> {
    if v.trim().is_empty() {
        return Ok(String::new());
    }
    let list: Vec<Macro> = crate::bounded_json::parse(v.as_bytes(), MAX_MACROS_JSON, "macros")?;
    if list.len() > MAX_MACROS {
        return Err(format!("at most {MAX_MACROS} macros"));
    }
    let mut seen = std::collections::HashSet::new();
    for m in &list {
        if !valid_name(&m.name) {
            return Err(format!("macro name {:?}: 1–40 letters, digits, spaces or - _ . +", m.name));
        }
        if !seen.insert(m.name.to_lowercase()) {
            return Err(format!("macro {:?} appears twice", m.name));
        }
        if m.script.is_empty() || m.script.len() > 4000 {
            return Err(format!("macro {:?}: script of 1–4000 characters", m.name));
        }
    }
    serde_json::to_string(&list).map_err(|e| e.to_string())
}

/// Add or replace a macro after checking its name and that it parses.
pub fn save_macro(db: &crate::db::Db, layout: &Layout, name: &str, script: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err("name: 1–40 letters, digits, spaces or - _ . +".into());
    }
    parse(script, layout)?;
    let mut v = macros_of(db);
    v.retain(|m| !m.name.eq_ignore_ascii_case(name));
    if v.len() >= MAX_MACROS {
        return Err(format!("at most {MAX_MACROS} macros"));
    }
    v.push(Macro { name: name.into(), script: script.into() });
    db.set_setting("kvm.macros", &serde_json::to_string(&v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Remove a macro; `false` if there was none of that name.
pub fn delete_macro(db: &crate::db::Db, name: &str) -> Result<bool, String> {
    let mut v = macros_of(db);
    let before = v.len();
    v.retain(|m| m.name != name);
    if v.len() == before {
        return Ok(false);
    }
    db.set_setting("kvm.macros", &serde_json::to_string(&v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(true)
}

// ------------------------------------------------------------- playback

fn typed(n: usize, skipped: String, error: Option<String>) -> Control {
    Control::KvmTyped { typed: n as u32, skipped, error }
}

/// `kvm_text`: type what the viewer sent. The answer says how many characters
/// were queued and which have no key in the source's layout.
pub fn type_text(app: &Arc<App>, viewer: u64, text: &str) -> Control {
    if !app.kvm.controls(viewer) {
        return typed(0, String::new(), Some("take control first".into()));
    }
    let count = text.chars().count();
    if count > MAX_TEXT {
        return typed(0, String::new(), Some(format!("too long: {count} characters (at most {MAX_TEXT})")));
    }
    let mut steps = vec![];
    let skipped = text_steps(layout(app), text, &mut steps);
    let n = count - text.chars().filter(|c| skipped.contains(*c)).count();
    play(app.clone(), viewer, steps, delay(app));
    typed(n, skipped, None)
}

/// `kvm_macro`: play a saved macro by name. Audited by name, never by content.
pub fn run_macro(app: &Arc<App>, viewer: u64, user: &str, ip: &str, name: &str) -> Control {
    if !app.kvm.controls(viewer) {
        return typed(0, String::new(), Some("take control first".into()));
    }
    let Some(m) = macros_of(&app.db).into_iter().find(|m| m.name == name) else {
        return typed(0, String::new(), Some(format!("no macro called \"{name}\"")));
    };
    match parse(&m.script, layout(app)) {
        Ok(steps) => {
            crate::api::audit(app, user, ip, "kvm.macro_run", &m.name, "ok");
            let n = steps.len();
            play(app.clone(), viewer, steps, delay(app));
            typed(n, String::new(), None)
        }
        // Saved under another layout, which had keys this one lacks.
        Err(e) => typed(0, String::new(), Some(format!("macro \"{name}\": {e}"))),
    }
}

/// Play steps in the background. A newer playback, releasing control or a
/// take-over stops it, and releases whatever it held.
pub fn play(app: Arc<App>, viewer: u64, steps: Vec<Step>, delay: Duration) {
    let my = app.kvm.next_playback();
    app.kvm.held_keys_up(&app, viewer);
    tokio::spawn(async move {
        for s in steps {
            if app.kvm.playback() != my || !app.kvm.controls(viewer) {
                return;
            }
            match s {
                Step::Key { code, down } => {
                    if !app.kvm.play_key(&app, viewer, my, &code, down) {
                        return;
                    }
                    tokio::time::sleep(delay).await;
                }
                Step::Wait(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn macros_json_longer_than_the_limit_is_refused_before_parsing() {
        let list = |n: usize| format!("[{}]", " ".repeat(n - 2));
        assert_eq!(super::validate_macros_json(&list(super::MAX_MACROS_JSON)), Ok("[]".into()), "at the limit");
        assert_eq!(
            super::validate_macros_json(&list(super::MAX_MACROS_JSON + 1)),
            Err(format!("macros: more than {} bytes", super::MAX_MACROS_JSON))
        );
        // The longest list the rules allow still fits: every macro with a 4000-character script.
        let longest: Vec<serde_json::Value> =
            (0..super::MAX_MACROS).map(|i| serde_json::json!({ "name": format!("m{i}"), "script": "é".repeat(4000) })).collect();
        assert!(serde_json::to_string(&longest).unwrap().len() < super::MAX_MACROS_JSON);
    }

    use super::*;

    fn keys(steps: &[Step]) -> String {
        steps
            .iter()
            .map(|s| match s {
                Step::Key { code, down } => format!("{}{code}", if *down { '+' } else { '-' }),
                Step::Wait(ms) => format!("~{ms}"),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn text_becomes_key_presses_in_the_sources_layout() {
        let mut s = vec![];
        assert_eq!(text_steps(layout::by_id("us").unwrap(), "aB\n", &mut s), "");
        assert_eq!(keys(&s), "+KeyA -KeyA +ShiftLeft +KeyB -KeyB -ShiftLeft +Enter -Enter");
        // German: @ is AltGr+Q; ^ is a dead key followed by Space.
        let mut s = vec![];
        assert_eq!(text_steps(layout::by_id("de").unwrap(), "@^", &mut s), "");
        assert_eq!(keys(&s), "+AltRight +KeyQ -KeyQ -AltRight +Backquote -Backquote +Space -Space");
        // Italian: { needs Shift and AltGr, released in reverse order.
        let mut s = vec![];
        text_steps(layout::by_id("it").unwrap(), "{", &mut s);
        assert_eq!(keys(&s), "+ShiftLeft +AltRight +BracketLeft -BracketLeft -AltRight -ShiftLeft");
        // What has no key is reported once and skipped; Windows line ends are one Enter.
        let mut s = vec![];
        assert_eq!(text_steps(layout::by_id("us").unwrap(), "é1é\r\n€", &mut s), "é€");
        assert_eq!(keys(&s), "+Digit1 -Digit1 +Enter -Enter");
        // Every step uses a key the keyboard layer knows.
        let mut s = vec![];
        for l in layout::LAYOUTS {
            text_steps(l, &(' '..='~').collect::<String>(), &mut s);
        }
        for st in &s {
            let Step::Key { code, .. } = st else { continue };
            assert!(usage_or_modifier(code), "{code}");
        }
    }

    #[test]
    fn macro_lines() {
        let us = layout::by_id("us").unwrap();
        let m = parse("# open the run box\nWin+R\n  wait 300\ntype cmd\nEnter\n\nctrl+alt+del\nShift+F10", us).unwrap();
        assert_eq!(
            keys(&m),
            "+MetaLeft +KeyR -KeyR -MetaLeft ~300 +KeyC -KeyC +KeyM -KeyM +KeyD -KeyD +Enter -Enter \
             +ControlLeft +AltLeft +Delete -Delete -AltLeft -ControlLeft +ShiftLeft +F10 -F10 -ShiftLeft"
        );
        // "type" keeps the text as written, spaces and # included.
        assert_eq!(keys(&parse("type a #", us).unwrap()), "+KeyA -KeyA +Space -Space +ShiftLeft +Digit3 -Digit3 -ShiftLeft");
        // Browser key codes work too.
        assert!(parse("ControlRight+NumpadEnter", us).is_ok());
        for (bad, why) in [
            ("", "nothing to do"),
            ("# only a comment", "nothing to do"),
            ("Ctrl+Banana", "line 1: unknown key \"Banana\""),
            ("Enter\nhello world", "line 2: unknown key"),
            ("wait 0", "line 1: wait"),
            ("wait 10001", "line 1: wait"),
            ("wait soon", "line 1: wait"),
            ("Ctrl+Ctrl", "twice"),
            ("a+b+c+d+e+f+g", "at most 6"),
            ("type é", "no key for: é"),
        ] {
            let e = parse(bad, us).unwrap_err();
            assert!(e.contains(why), "{bad:?}: {e}");
        }
        assert!(parse(&"wait 10000\n".repeat(7), us).unwrap_err().contains("60 seconds"));
        assert!(parse(&"Enter\n".repeat(MAX_LINES + 1), us).unwrap_err().contains("too many lines"));
        assert!(parse(&format!("type {}", "a".repeat(MAX_SCRIPT)), us).unwrap_err().contains("too long"));
    }

    #[test]
    fn key_names() {
        for (name, code) in [
            ("ctrl", "ControlLeft"),
            ("Win", "MetaLeft"),
            ("AltGr", "AltRight"),
            ("a", "KeyA"),
            ("Z", "KeyZ"),
            ("7", "Digit7"),
            ("f12", "F12"),
            ("F13", "F13"),
            ("f24", "F24"),
            ("PgDn", "PageDown"),
            ("Esc", "Escape"),
            ("Minus", "Minus"),
        ] {
            assert_eq!(key_code(name).as_deref(), Some(code), "{name}");
        }
        for bad in ["", "F25", "f0", "ab", "é", "type", "Ctrl+"] {
            assert_eq!(key_code(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn macro_names() {
        for ok in ["Login", "ctrl-alt-del", "Menu 2", "a", "Größe", "x".repeat(40).as_str()] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in ["", " x", "x ", "a/b", "a\"b", "<b>", "x".repeat(41).as_str(), "a\nb"] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn macros_are_saved_sorted_replaced_and_capped() {
        let db = crate::db::Db::open_in_memory().unwrap();
        let us = layout::by_id("us").unwrap();
        assert!(macros_of(&db).is_empty());
        save_macro(&db, us, "b menu", "F2").unwrap();
        save_macro(&db, us, "A login", "type admin\nEnter").unwrap();
        save_macro(&db, us, "B MENU", "F3").unwrap();
        let v = macros_of(&db);
        assert_eq!(
            v.iter().map(|m| (m.name.as_str(), m.script.as_str())).collect::<Vec<_>>(),
            [("A login", "type admin\nEnter"), ("B MENU", "F3")],
            "same name in another case replaces"
        );
        assert!(save_macro(&db, us, "bad/name", "F2").is_err());
        assert!(save_macro(&db, us, "x", "Ctrl+Nope").unwrap_err().contains("line 1"));
        assert_eq!(delete_macro(&db, "nope"), Ok(false));
        assert_eq!(delete_macro(&db, "B MENU"), Ok(true));
        assert_eq!(macros_of(&db).len(), 1);
        for i in 0..MAX_MACROS - 1 {
            save_macro(&db, us, &format!("m{i}"), "Enter").unwrap();
        }
        assert!(save_macro(&db, us, "one too many", "Enter").unwrap_err().contains("at most"));
        save_macro(&db, us, "m0", "Tab").unwrap();
    }
}
