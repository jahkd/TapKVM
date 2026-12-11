//! The admin page's DOM-free helpers (`web/pure.js`), run in a JavaScript
//! engine written in Rust (boa, a dev-dependency only): no Node, no browser
//! (docs/DECISIONS.md D25, D35). What needs a page is checked by the static
//! tests in `consistency.rs` and by hand against the test server.

use boa_engine::{Context, Source};

const PURE_JS: &str = include_str!("../../web/pure.js");

/// A context with pure.js loaded.
fn page() -> Context {
    let mut ctx = Context::default();
    ctx.eval(Source::from_bytes(PURE_JS)).unwrap_or_else(|e| panic!("pure.js does not load: {e}"));
    ctx
}

/// Evaluate `expr` and return it as JSON text.
fn js(ctx: &mut Context, expr: &str) -> String {
    let v = ctx.eval(Source::from_bytes(&format!("JSON.stringify({expr})"))).unwrap_or_else(|e| panic!("{expr}: {e}"));
    v.to_string(ctx).unwrap().to_std_string_escaped()
}

#[test]
fn pure_js_uses_nothing_from_the_browser() {
    // The engine has no document/window/fetch: loading proves the file's promise.
    page();
    for banned in ["document.", "window.", "fetch(", "location.", "setTimeout", "Date.now"] {
        let code: String = PURE_JS.lines().filter(|l| !l.trim_start().starts_with("//") && !l.trim_start().starts_with('*')).collect();
        assert!(!code.contains(banned), "pure.js must not use {banned}");
    }
}

#[test]
fn esc_makes_text_safe_for_html() {
    let mut c = page();
    assert_eq!(
        js(&mut c, r#"esc("<img src=x onerror='a(1)'> & \"q\"")"#),
        r#""&lt;img src=x onerror=&#39;a(1)&#39;&gt; &amp; &quot;q&quot;""#
    );
    assert_eq!(js(&mut c, "[esc(null), esc(undefined), esc(0), esc(false)]"), r#"["","","0","false"]"#);
    // Nothing that could open a tag or leave an attribute survives.
    assert_eq!(js(&mut c, r#"/[<>"']/.test(esc("\"><script>alert(1)</script>"))"#), "false");
}

#[test]
fn sizes_and_durations() {
    let mut c = page();
    assert_eq!(
        js(&mut c, "[fmtBytes(null), fmtBytes(0), fmtBytes(999), fmtBytes(1000), fmtBytes(1500000), fmtBytes(2e9)]"),
        r#"["–","0 B","999 B","1 kB","1.5 MB","2.00 GB"]"#
    );
    assert_eq!(js(&mut c, "[fmtDur(0), fmtDur(59), fmtDur(60), fmtDur(3661), fmtDur(90061.9)]"), r#"["0m","0m","1m","1h 1m","1d 1h 1m"]"#);
}

#[test]
fn package_names_cannot_carry_shell_syntax() {
    let mut c = page();
    for ok in ["vim", "libssl3", "g++", "python3.12", "linux-image-rpi-v6", "a"] {
        assert_eq!(js(&mut c, &format!("PKG_RE.test({ok:?})")), "true", "{ok}");
    }
    for bad in ["", "-y", "--force-yes", "vim; reboot", "a b", "$(id)", "`id`", "a|b", "a&&b", "../x", "Vim", "x\ny"] {
        assert_eq!(js(&mut c, &format!("PKG_RE.test({bad:?})")), "false", "{bad:?}");
    }
    assert_eq!(js(&mut c, r#"PKG_RE.test("a".repeat(100)) && !PKG_RE.test("a".repeat(101))"#), "true");
}

#[test]
fn permission_picker_values() {
    let mut c = page();
    let form = r#"{ "g:2": true, "g:104": true, "g:4": false, "p:kvm.control": true, "p:audit.view": false, name: "x" }"#;
    assert_eq!(js(&mut c, &format!("pickedGroups({form})")), "[2,104]");
    assert_eq!(js(&mut c, &format!("pickedPerms({form})")), r#"["kvm.control"]"#);
}

/// Remote control (D44): what the page sends must be the key the server's
/// HID table knows (`kvm::usage`), or the source gets the wrong key.
#[test]
fn keyboard_events_become_physical_key_codes() {
    let mut c = page();
    let k = |c: &mut Context, e: &str| js(c, &format!("tapkvmKeys.codeOf({e})"));
    assert_eq!(k(&mut c, r#"{ code: "KeyQ", key: "a" }"#), r#""KeyQ""#, "the physical key wins (other layouts)");
    assert_eq!(k(&mut c, r#"{ code: "", key: "a" }"#), r#""KeyA""#);
    assert_eq!(k(&mut c, r#"{ key: "Z" }"#), r#""KeyZ""#);
    assert_eq!(k(&mut c, r#"{ key: "7" }"#), r#""Digit7""#);
    assert_eq!(k(&mut c, r#"{ key: " " }"#), r#""Space""#);
    assert_eq!(k(&mut c, r#"{ key: "ArrowLeft" }"#), r#""ArrowLeft""#);
    assert_eq!(k(&mut c, r#"{ key: "F12" }"#), r#""F12""#);
    assert_eq!(k(&mut c, r#"{ key: "F13" }"#), r#""""#);
    assert_eq!(k(&mut c, r#"{ key: "é" }"#), r#""""#, "unknown keys send nothing");
    assert_eq!(k(&mut c, "{}"), r#""""#);
}

#[test]
fn typed_text_becomes_us_layout_keys() {
    let mut c = page();
    let k = |c: &mut Context, ch: &str| js(c, &format!("tapkvmKeys.charKey({ch:?})"));
    assert_eq!(k(&mut c, "a"), r#"{"code":"KeyA","shift":false}"#);
    assert_eq!(k(&mut c, "A"), r#"{"code":"KeyA","shift":true}"#);
    assert_eq!(k(&mut c, "5"), r#"{"code":"Digit5","shift":false}"#);
    assert_eq!(k(&mut c, "%"), r#"{"code":"Digit5","shift":true}"#);
    assert_eq!(k(&mut c, "/"), r#"{"code":"Slash","shift":false}"#);
    assert_eq!(k(&mut c, "?"), r#"{"code":"Slash","shift":true}"#);
    assert_eq!(k(&mut c, "\\"), r#"{"code":"Backslash","shift":false}"#);
    assert_eq!(k(&mut c, "é"), "null", "not on a US keyboard: skipped, not mistyped");
    // Every printable ASCII character can be typed, and every code it maps to
    // is one the server can turn into a USB key.
    let codes =
        js(&mut c, r#"Array.from({ length: 95 }, (_, i) => String.fromCharCode(32 + i)).map((ch) => tapkvmKeys.charKey(ch)?.code ?? null)"#);
    let codes: Vec<Option<String>> = serde_json::from_str(&codes).unwrap();
    assert_eq!(codes.len(), 95);
    for (i, code) in codes.iter().enumerate() {
        let ch = (32 + i as u8) as char;
        let code = code.as_deref().unwrap_or_else(|| panic!("{ch:?} can't be typed"));
        assert!(crate::kvm::usage(code).is_some(), "{ch:?} → {code}: the server has no USB key for it");
    }
}
