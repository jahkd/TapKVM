//! The admin page's helpers that need no page (`portal/src/lib/pure.js`), run in a
//! JavaScript engine written in Rust (boa, a dev-dependency only). `cargo test` compares
//! them with the server's own rules without Node (docs/DECISIONS.md D68, D225). The pages
//! themselves have their tests in `portal/src`.

use boa_engine::{Context, Source};

/// The file is a module: the engine gets it as a plain script.
pub(super) fn pure_js() -> String {
    include_str!("../../../../portal/src/lib/pure.js")
        .lines()
        .map(|l| l.strip_prefix("export ").unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A context with pure.js loaded.
pub(super) fn page() -> Context {
    let mut ctx = Context::default();
    ctx.eval(Source::from_bytes(&pure_js())).unwrap_or_else(|e| panic!("pure.js does not load: {e}"));
    ctx
}

/// Evaluate `expr` and return it as JSON text.
pub(super) fn js(ctx: &mut Context, expr: &str) -> String {
    let v = ctx.eval(Source::from_bytes(&format!("JSON.stringify({expr})"))).unwrap_or_else(|e| panic!("{expr}: {e}"));
    v.to_string(ctx).unwrap().to_std_string_escaped()
}

#[test]
fn pure_js_uses_nothing_from_the_browser() {
    // The engine has no document/window/fetch: loading proves the file's promise.
    page();
    for banned in ["document.", "window.", "fetch(", "location.", "setTimeout", "Date.now"] {
        let code: String = pure_js().lines().filter(|l| !l.trim_start().starts_with("//") && !l.trim_start().starts_with('*')).collect();
        assert!(!code.contains(banned), "pure.js must not use {banned}");
    }
}

#[test]
fn video_encoders_show_their_state_the_reason_and_the_sizes() {
    let mut c = page();
    c.eval(Source::from_bytes(
        r#"var V = { encoders: [
            { name: "NVENC <b>", element: "nvh264enc", device: null, hardware: true, state: "works", reason: null, selected: true },
            { name: "VA", element: "vah264enc", device: "/dev/dri/renderD128", hardware: true, state: "failed", reason: "<i>crashed", selected: false },
            { name: "x264", element: "x264enc", hardware: false, state: "untested", selected: false }],
          missing: [{ name: "AMD graphics", reason: "Install mesa & more" }],
          limit: { auto: { p720: 60, p1080: 60, p1200: 0, p1440: 0, p2160: 0 }, on_request: { p720: 60, p1080: 60, p1200: 60, p1440: 60, p2160: 30 }, reason: "measured" } };"#,
    ))
    .unwrap();
    assert_eq!(
        js(&mut c, "encoderLimitText(V)"),
        r#""The encoder in use can do these sizes (frames a second): 1080p at 60, 720p at 60. If you select it: 4K at 30, 1440p at 60, 1200p at 60, 1080p at 60, 720p at 60. Reason: measured.""#
    );
}

#[test]
fn sizes_and_durations() {
    let mut c = page();
    assert_eq!(
        js(&mut c, "[fmtDisk(null), fmtDisk(15931539456), fmtDisk(500107862016), fmtDisk(2000398934016), fmtDisk(8192)]"),
        r#"["–","15.9 GB","500.1 GB","2.00 TB","8 kB"]"#
    );
    assert_eq!(js(&mut c, "[fmtMemMb(null), fmtMemMb(512), fmtMemMb(16384), fmtMemMb(1536)]"), r#"["–","512 MB","16 GB","1.5 GB"]"#);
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
    assert_eq!(k(&mut c, r#"{ key: "F13" }"#), r#""F13""#);
    assert_eq!(k(&mut c, r#"{ key: "F24" }"#), r#""F24""#);
    assert_eq!(k(&mut c, r#"{ key: "MediaPlayPause" }"#), r#""MediaPlayPause""#);
    assert_eq!(k(&mut c, r#"{ key: "F25" }"#), r#""""#);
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
    let codes = js(
        &mut c,
        r#"Array.from({ length: 95 }, (_, i) => String.fromCharCode(32 + i)).map((ch) => tapkvmKeys.charKey(ch)?.code ?? null)"#,
    );
    let codes: Vec<Option<String>> = serde_json::from_str(&codes).unwrap();
    assert_eq!(codes.len(), 95);
    for (i, code) in codes.iter().enumerate() {
        let ch = (32 + i as u8) as char;
        let code = code.as_deref().unwrap_or_else(|| panic!("{ch:?} can't be typed"));
        assert!(crate::kvm::usage(code).is_some(), "{ch:?} → {code}: the server has no USB key for it");
    }
}

/// Dashboard graphs and meters (D78, D79).
#[test]
fn graph_helpers() {
    let mut c = page();
    assert_eq!(js(&mut c, r#"[fmtRate(null), fmtRate(0), fmtRate(1500), fmtRate(2500000.4)]"#), r#"["–","0 B/s","2 kB/s","2.5 MB/s"]"#);
    assert_eq!(js(&mut c, "[pct(1, 4), pct(5, 4), pct(-1, 4), pct(1, 0)]"), "[25,100,0,0]");
    assert_eq!(
        js(&mut c, "[niceMax(0), niceMax(1), niceMax(1.2), niceMax(37), niceMax(500), niceMax(501), niceMax(3, 1000)]"),
        "[1,1,2,50,500,1000,1000]"
    );
    // A full history spans the box; the newest value is at the right edge.
    assert_eq!(js(&mut c, "sparkPoints([0, 50, 100], 300, 60, 100)"), r#""0.0,60.0 150.0,30.0 300.0,0.0""#);
    // A short history starts part-way in instead of being stretched.
    assert_eq!(js(&mut c, "sparkPoints([100, 0], 300, 60, 100, 4)"), r#""200.0,0.0 300.0,60.0""#);
    // Gaps are skipped, values are clamped to the box, a zero top doesn't divide by zero.
    assert_eq!(js(&mut c, "sparkPoints([null, 250, -5], 300, 60, 100)"), r#""150.0,0.0 300.0,60.0""#);
    assert_eq!(js(&mut c, "sparkPoints([0, 0], 10, 10, 0)"), r#""0.0,10.0 10.0,10.0""#);
    assert_eq!(js(&mut c, "sparkPoints([], 10, 10, 1)"), r#""""#);
}

/// D133: the preview is stretched by default; clicks follow the picture in
/// every mode (stretched: the whole element; filled: the visible part).
#[test]
fn the_preview_is_stretched_by_default_and_clicks_follow_every_mode() {
    let mut c = page();
    assert_eq!(js(&mut c, "pictureMode(null)"), serde_json::to_string("stretch").unwrap());
    assert_eq!(js(&mut c, "pictureMode('fit')"), serde_json::to_string("fit").unwrap());
    assert_eq!(js(&mut c, "pictureMode('bogus')"), serde_json::to_string("stretch").unwrap());
    // Stretched: the picture is the element; its corners are the screen's corners.
    assert_eq!(
        js(&mut c, "JSON.stringify(pictureBox({left:0,top:0,width:800,height:600},1280,1024,'stretch'))"),
        serde_json::to_string(r#"{"left":0,"top":0,"width":800,"height":600}"#).unwrap()
    );
    assert_eq!(
        js(&mut c, "JSON.stringify(pointOnPicture({left:0,top:0,width:800,height:600},1280,1024,800,600,'stretch'))"),
        serde_json::to_string(r#"{"x":1,"y":1}"#).unwrap()
    );
    assert_eq!(
        js(&mut c, "JSON.stringify(pointOnPicture({left:0,top:0,width:800,height:600},1280,1024,200,150,'stretch'))"),
        serde_json::to_string(r#"{"x":0.25,"y":0.25}"#).unwrap()
    );
    // Filled: a 5:4 picture covering a 16:9 element is cut top and bottom.
    assert_eq!(
        js(&mut c, "JSON.stringify(pictureBox({left:0,top:0,width:1600,height:900},1280,1024,'fill'))"),
        serde_json::to_string(r#"{"left":0,"top":-190,"width":1600,"height":1280}"#).unwrap()
    );
    assert_eq!(
        js(&mut c, "JSON.stringify(pointOnPicture({left:0,top:0,width:1600,height:900},1280,1024,800,450,'fill'))"),
        serde_json::to_string(r#"{"x":0.5,"y":0.5}"#).unwrap()
    );
    // Fit is the letterboxed picture, as before.
    assert_eq!(
        js(&mut c, "JSON.stringify(pictureBox({left:0,top:0,width:800,height:600},1280,720,'fit'))"),
        serde_json::to_string(r#"{"left":0,"top":75,"width":800,"height":450}"#).unwrap()
    );
}

/// D98: clicks land on the source's screen where they are on the picture,
/// whatever the shape of the element around it.
#[test]
fn pointer_positions_follow_the_letterboxed_picture() {
    let mut c = page();
    // 16:9 picture in a 4:3 element (phone or full screen): bars top and bottom.
    assert_eq!(
        js(&mut c, "JSON.stringify(pictureBox({left:0,top:0,width:800,height:600},1280,720))"),
        serde_json::to_string(r#"{"left":0,"top":75,"width":800,"height":450}"#).unwrap()
    );
    // The picture's top-left and bottom-right corners are the screen's corners.
    assert_eq!(
        js(&mut c, "JSON.stringify(pointOnPicture({left:0,top:0,width:800,height:600},1280,720,0,75))"),
        serde_json::to_string(r#"{"x":0,"y":0}"#).unwrap()
    );
    assert_eq!(
        js(&mut c, "JSON.stringify(pointOnPicture({left:0,top:0,width:800,height:600},1280,720,800,525))"),
        serde_json::to_string(r#"{"x":1,"y":1}"#).unwrap()
    );
    // The centre is the centre; a click in the bar reaches the edge (menu bar, taskbar).
    assert_eq!(
        js(&mut c, "JSON.stringify(pointOnPicture({left:0,top:0,width:800,height:600},1280,720,400,300))"),
        serde_json::to_string(r#"{"x":0.5,"y":0.5}"#).unwrap()
    );
    assert_eq!(
        js(&mut c, "JSON.stringify(pointOnPicture({left:0,top:0,width:800,height:600},1280,720,400,10))"),
        serde_json::to_string(r#"{"x":0.5,"y":0}"#).unwrap()
    );
    // 4:3 picture in a wide element: bars left and right.
    assert_eq!(
        js(&mut c, "JSON.stringify(pictureBox({left:10,top:20,width:1600,height:600},800,600))"),
        serde_json::to_string(r#"{"left":410,"top":20,"width":800,"height":600}"#).unwrap()
    );
    // Before the first frame: the element itself.
    assert_eq!(
        js(&mut c, "JSON.stringify(pictureBox({left:1,top:2,width:3,height:4},0,0))"),
        serde_json::to_string(r#"{"left":1,"top":2,"width":3,"height":4}"#).unwrap()
    );
}

/// D134: the browser preview's audio jitter buffer starts at 60 ms, grows by
/// 40 ms after each dropout (up to 300 ms) with a fade-in, shrinks again on a
/// calm link, and chunks that arrive in time follow each other without a gap.
#[test]
fn browser_audio_buffers_more_after_a_dropout_and_less_on_a_calm_link() {
    let mut c = page();
    // First chunk: 60 ms ahead, fading in.
    js(&mut c, "globalThis.p = audioSchedule(null, 1.0, 0.02)");
    assert_eq!(js(&mut c, "[p.at.toFixed(3), p.fade, p.st.target]"), r#"["1.060",true,0.06]"#);
    // The next one, in time: right after it, no fade.
    js(&mut c, "globalThis.q = audioSchedule(p.st, 1.01, 0.02)");
    assert_eq!(js(&mut c, "[q.at.toFixed(3), q.fade]"), r#"["1.080",false]"#);
    // A 200 ms gap (a keyframe on Wi-Fi): the buffer grows to 100 ms, fade-in.
    js(&mut c, "globalThis.d = audioSchedule(q.st, 1.3, 0.02)");
    assert_eq!(js(&mut c, "[d.at.toFixed(3), d.fade, d.st.target.toFixed(2)]"), r#"["1.400",true,"0.10"]"#);
    // Many dropouts: never more than 300 ms.
    js(
        &mut c,
        "globalThis.s = (() => { let s = d.st, t = 2; for (let i = 0; i < 20; i++) { t += 1; s = audioSchedule(s, t, 0.02).st; } s.t = t; return s; })()",
    );
    assert_eq!(js(&mut c, "s.target.toFixed(2)"), r#""0.30""#);
    // A calm minute of chunks in time: back down, never under 40 ms, no fades.
    js(
        &mut c,
        "globalThis.calm = (() => { let st = s, now = s.t + 0.001, fades = 0; st.next = now + st.target; for (let i = 0; i < 3000; i++) { const x = audioSchedule(st, now, 0.02); if (x.fade) fades++; st = x.st; now += 0.02; } return { target: st.target, fades }; })()",
    );
    assert_eq!(js(&mut c, "calm.target < 0.3 && calm.target >= 0.04"), "true");
    assert_eq!(js(&mut c, "calm.fades"), "0");
}

/// D134: the preview's audio checkbox shows unchecked and can't be used
/// while the box sends no sound; the viewer's choice comes back with it.
#[test]
fn the_audio_checkbox_follows_the_box_sound() {
    let mut c = page();
    assert_eq!(js(&mut c, "audioBox('active', true)"), r#"{"checked":true,"disabled":false,"title":""}"#);
    assert_eq!(js(&mut c, "audioBox('active', false).checked"), "false");
    assert_eq!(js(&mut c, "audioBox('paused', true).checked"), "true");
    assert_eq!(js(&mut c, "[audioBox('disabled', true).checked, audioBox('disabled', true).disabled]"), "[false,true]");
    assert_eq!(js(&mut c, "[audioBox('unavailable', true).checked, audioBox('unavailable', true).disabled]"), "[false,true]");
    assert!(js(&mut c, "audioBox('disabled', true).title").contains("Settings"));
}

/// Picture placement and pointer mapping (D98, D133) over thousands of
/// random element boxes, source sizes (5:4 included) and modes, in the page's
/// own code: "fit" lies inside the element, "fill" covers it, both keep the
/// source's shape; a pointer position is always a number in 0..1, also for
/// an element with no size yet (full screen opening); the picture's centre
/// maps to the source's centre (test plan group 7).
#[test]
fn picture_and_pointer_properties_for_random_layouts() {
    let mut c = page();
    let bad = js(
        &mut c,
        r#"(() => {
  let s = 12345; const r = (n) => { s = (s * 1103515245 + 12345) % 2147483648; return s % n; };
  const bad = [];
  const sizes = [[1280, 1024], [1920, 1080], [1280, 720], [800, 600], [1024, 768], [0, 0], [3, 2]];
  for (let i = 0; i < 4000 && bad.length < 5; i++) {
    const box = { left: r(500) - 100, top: r(500) - 100, width: r(5) === 0 ? 0 : 1 + r(2500), height: r(5) === 0 ? 0 : 1 + r(1500) };
    const [w, h] = sizes[r(sizes.length)];
    const mode = ["stretch", "fit", "fill", "junk"][r(4)];
    const p = pictureBox(box, w, h, pictureMode(mode));
    const m = pictureMode(mode);
    if (m === "fit" && w && h && box.width && box.height) {
      if (p.width > box.width + 1e-6 || p.height > box.height + 1e-6) bad.push(["fit overflows", box, w, h, p]);
      if (Math.abs(p.width / p.height - w / h) > 1e-6) bad.push(["fit aspect", box, w, h, p]);
    }
    if (m === "fill" && w && h && box.width && box.height) {
      if (p.width < box.width - 1e-6 || p.height < box.height - 1e-6) bad.push(["fill leaves bars", box, w, h, p]);
    }
    for (let k = 0; k < 5; k++) {
      const q = pointOnPicture(box, w, h, box.left + r(3000) - 500, box.top + r(2000) - 500, m);
      if (!(q.x >= 0 && q.x <= 1 && q.y >= 0 && q.y <= 1)) bad.push(["pointer out of range", box, w, h, m, q]);
    }
    if (p.width > 0 && p.height > 0) {
      const c = pointOnPicture(box, w, h, p.left + p.width / 2, p.top + p.height / 2, m);
      if (Math.abs(c.x - 0.5) > 1e-9 || Math.abs(c.y - 0.5) > 1e-9) bad.push(["centre", box, w, h, m, c]);
    }
  }
  return bad;
})()"#,
    );
    assert_eq!(bad, "[]", "{bad}");
    // Exactly on the corner of an element with no size (0/0): still a number.
    assert_eq!(js(&mut c, "pointOnPicture({left:5,top:5,width:0,height:0},1280,1024,5,5,'stretch')"), r#"{"x":0,"y":0}"#);
}

/// The browser's audio jitter buffer (D134) over random arrival patterns:
/// its target stays within 40–300 ms, a chunk is never scheduled in the past
/// and never overlaps the one before it.
#[test]
fn audio_jitter_buffer_properties_for_random_arrivals() {
    let mut c = page();
    let bad = js(
        &mut c,
        r#"(() => {
  let s = 777; const r = (n) => { s = (s * 1103515245 + 12345) % 2147483648; return s % n; };
  const bad = [];
  for (let run = 0; run < 200 && bad.length < 5; run++) {
    let st = null, now = 100, prevEnd = 0;
    for (let i = 0; i < 300; i++) {
      now += [0.02, 0.02, 0.019, 0.021, 0.0, 0.15, 0.6, 30][r(8)];
      const d = 0.02;
      const o = audioSchedule(st, now, d);
      if (o.at < now - 1e-9) bad.push(["in the past", run, i, now, o.at]);
      if (o.at < prevEnd - 1e-9) bad.push(["overlap", run, i, prevEnd, o.at]);
      if (o.st.target < 0.04 - 1e-9 || o.st.target > 0.3 + 1e-9) bad.push(["target", run, i, o.st.target]);
      prevEnd = o.at + d; st = o.st;
    }
  }
  return bad;
})()"#,
    );
    assert_eq!(bad, "[]", "{bad}");
}

/// D142: in full screen with control, the page locks every key a source needs
/// except Esc, so one Esc press always leaves full screen.
#[test]
fn full_screen_locks_every_key_but_esc() {
    let mut c = page();
    assert_eq!(js(&mut c, r#"LOCKED_KEYS.includes("Escape")"#), "false");
    for code in ["KeyW", "KeyT", "Tab", "AltLeft", "MetaLeft", "ControlLeft", "F4", "F12", "Digit0", "Numpad9", "ArrowUp", "Backquote"] {
        assert_eq!(js(&mut c, &format!("LOCKED_KEYS.includes({code:?})")), "true", "{code}");
    }
    assert_eq!(js(&mut c, "new Set(LOCKED_KEYS).size === LOCKED_KEYS.length"), "true", "no duplicates");
    assert_eq!(js(&mut c, "LOCKED_KEYS.length"), "104", "26 letters, 20 digits, 12 F-keys, 46 others");
}

/// D142: the keyboard lock follows control while in full screen, whichever
/// comes first: control taken from the full-screen bar locks too (before, only
/// control held when full screen opened did, and Ctrl+W closed the tab).
#[test]
fn the_full_screen_key_lock_follows_control() {
    let mut c = page();
    js(
        &mut c,
        r#"(() => {
            globalThis.calls = [];
            globalThis.kb = { lock(keys) { calls.push("lock:" + keys.length + ":" + keys.includes("Escape")); return Promise.resolve(); },
                              unlock() { calls.push("unlock"); } };
            globalThis.k = fullScreenKeys(kb);
            return 0;
        })()"#,
    );
    let step = |c: &mut Context, fs: bool, you: bool| js(c, &format!("(k.update({fs}, {you}), [calls.splice(0), k.locked])"));
    assert_eq!(step(&mut c, true, false), r#"[[],false]"#, "full screen, watching: nothing locked");
    assert_eq!(step(&mut c, true, true), r#"[["lock:104:false"],true]"#, "control taken from the full-screen bar: locked, Esc free");
    assert_eq!(step(&mut c, true, true), r#"[[],true]"#, "no second lock for the same state");
    assert_eq!(step(&mut c, true, false), r#"[["unlock"],false]"#, "control released in full screen: unlocked");
    assert_eq!(step(&mut c, false, true), r#"[[],false]"#, "control in a window: nothing locked");
    assert_eq!(step(&mut c, true, true), r#"[["lock:104:false"],true]"#, "full screen opened while in control");
    assert_eq!(step(&mut c, false, true), r#"[["unlock"],false]"#, "full screen left: unlocked");

    // A refused lock is tried again at the next change; no Keyboard Lock at all is fine.
    js(
        &mut c,
        r#"(globalThis.k = fullScreenKeys({ lock() { calls.push("refused"); return Promise.reject(new Error("no")); }, unlock() {} }), 0)"#,
    );
    assert_eq!(step(&mut c, true, true), r#"[["refused"],true]"#, "asked");
    c.run_jobs().unwrap();
    assert_eq!(js(&mut c, "k.locked"), "false", "refused: not counted as locked");
    assert_eq!(step(&mut c, true, true), r#"[["refused"],true]"#);
    js(&mut c, "(globalThis.k = fullScreenKeys(undefined), 0)");
    assert_eq!(step(&mut c, true, true), r#"[[],false]"#);
}

/// D133, D142: leaving the admin page's full screen gives back control taken
/// in full screen, and only that: control taken in the page stays.
#[test]
fn leaving_full_screen_releases_only_control_taken_there() {
    let mut c = page();
    js(&mut c, "(globalThis.released = 0, globalThis.f = fullScreenControl(() => released++), 0)");
    let step = |c: &mut Context, fs: bool, you: bool| js(c, &format!("(f.update({fs}, {you}), released)"));
    // Taken in the page, full screen opened and left: kept.
    assert_eq!(step(&mut c, false, true), "0");
    assert_eq!(step(&mut c, true, true), "0");
    assert_eq!(step(&mut c, false, true), "0", "control taken in the page stays");
    // Released, full screen, taken from the full-screen bar, left: given back once.
    assert_eq!(step(&mut c, false, false), "0");
    assert_eq!(step(&mut c, true, false), "0");
    assert_eq!(step(&mut c, true, true), "0");
    assert_eq!(step(&mut c, false, true), "1", "control taken in full screen goes back");
    assert_eq!(step(&mut c, false, true), "1", "once");
    // Taken in full screen, released there, full screen left: nothing to give back.
    assert_eq!(step(&mut c, true, false), "1");
    assert_eq!(step(&mut c, true, true), "1");
    assert_eq!(step(&mut c, true, false), "1");
    assert_eq!(step(&mut c, false, false), "1");
}

/// D142: Remove (device) and Delete (group) ask first like every other
/// delete, name what goes, and send nothing unless confirmed.
#[test]
fn device_removal_and_group_deletion_ask_before_any_request() {
    let mut c = page();
    js(
        &mut c,
        r#"(() => {
            globalThis.log = [];
            globalThis.deps = (answer) => ({
                ask: (msg, o) => { log.push(["ask", msg, o.title, o.action, o.danger]); return Promise.resolve(answer); },
                request: (url, o) => { log.push(["send", url, o.method]); return Promise.resolve({}); },
            });
            globalThis.run = (p) => { p.then((r) => log.push(["done", r])); return 0; };
            return 0;
        })()"#,
    );
    let mut go = |expr: &str| {
        js(&mut c, &format!("(log.length = 0, run({expr}))"));
        c.run_jobs().unwrap();
        js(&mut c, "log")
    };
    let dev = r#"{ id: 7, name: "Lobby TV", username: "tv" }"#;
    let no = go(&format!("removeDevice({dev}, deps(false))"));
    assert_eq!(
        no,
        r#"[["ask","Remove the device \"Lobby TV\" (tv)? It is disconnected now and has to sign in again to connect.","Remove device","Remove",true],["done",false]]"#
    );
    let yes = go(&format!("removeDevice({dev}, deps(true))"));
    assert!(yes.contains(r#"["send","/api/devices/7","DELETE"],["done",true]"#), "{yes}");

    let grp = r#"{ id: 12, name: "Night shift" }"#;
    let no = go(&format!("deleteGroup({grp}, deps(false))"));
    assert!(
        !no.contains("send") && no.contains(r#"Delete the group \"Night shift\"? Its members lose the permissions it gives them."#),
        "{no}"
    );
    assert!(no.contains(r#""Delete group","Delete group",true"#), "danger styling: {no}");
    let yes = go(&format!("deleteGroup({grp}, deps(true))"));
    assert!(yes.contains(r#"["send","/api/groups/12","DELETE"],["done",true]"#), "{yes}");
}

/// D142 accepted risks in the page: a 409 risk_required shows the reason in the
/// page's own dialog with an "I understand the risk" box; Confirm resends the
/// same request once with risk_ack; Cancel sends nothing more; any other error
/// passes through untouched.
#[test]
fn a_risk_question_is_asked_once_and_the_request_resent_with_the_ack() {
    let mut c = page();
    js(
        &mut c,
        r#"(() => {
            globalThis.log = [];
            globalThis.mkErr = (o) => Object.assign(new Error(o.error), o);
            globalThis.deps = (answer, errs) => ({
                ask: (msg, o) => { log.push(["ask", msg, o.check, o.checkLabel, o.danger]); return Promise.resolve(answer); },
                request: (url, o) => {
                    log.push(["send", url, o.method, JSON.stringify(o.body)]);
                    const e = errs.shift();
                    return e ? Promise.reject(e) : Promise.resolve({ ok: true });
                },
            });
            globalThis.run = (p) => { p.then((r) => log.push(["done", r]), (e) => log.push(["error", e.message, !!e.cancelled])); return 0; };
            return 0;
        })()"#,
    );
    let mut go = |expr: &str| {
        js(&mut c, &format!("(log.length = 0, run({expr}))"));
        c.run_jobs().unwrap();
        js(&mut c, "log")
    };
    let risk =
        r#"mkErr({ error: "On the SD card.", code: "risk_required", risk: "recording.wear", reason: "On the SD card. It wears out." })"#;
    let yes = go(&format!(r#"withRisk("/api/recording/start", {{ dir: "/x", max_minutes: 5 }}, deps(true, [{risk}]))"#));
    assert_eq!(
        yes,
        r#"[["send","/api/recording/start","POST","{\"dir\":\"/x\",\"max_minutes\":5}"],["ask","On the SD card. It wears out.",true,"I understand the risk",true],["send","/api/recording/start","POST","{\"dir\":\"/x\",\"max_minutes\":5,\"risk_ack\":\"recording.wear\"}"],["done",{"ok":true}]]"#
    );
    let no = go(&format!(r#"withRisk("/api/recording/start", {{ dir: "/x" }}, deps(false, [{risk}]))"#));
    assert_eq!(no.matches("\"send\"").count(), 1, "cancel sends nothing more: {no}");
    assert!(no.ends_with(r#"["error","cancelled",true]]"#), "{no}");
    let other = go(r#"withRisk("/api/x", {}, deps(true, [mkErr({ error: "disk full", code: "nope" })]))"#);
    assert_eq!(other, r#"[["send","/api/x","POST","{}"],["error","disk full",false]]"#, "other errors pass through");
    // A second question after the first answer is not looped: the error comes back.
    let twice = go(&format!(r#"withRisk("/api/x", {{}}, deps(true, [{risk}, {risk}]))"#));
    assert_eq!(twice.matches("\"send\"").count(), 2, "{twice}");
    assert!(twice.contains(r#"["error","On the SD card.",false]"#), "{twice}");
    // Another question after it is asked too, and the last request has both answers.
    let next = r#"mkErr({ error: "Updates run.", code: "risk_required", risk: "reboot.updates", reason: "Updates run." })"#;
    let two = go(&format!(r#"withRisk("/api/x", {{}}, deps(true, [{risk}, {next}]))"#));
    assert!(two.contains(r#"["ask","Updates run."#) && two.contains(r#"\"risk_ack\":\"recording.wear,reboot.updates\""#), "{two}");
    assert!(two.ends_with(r#"["done",{"ok":true}]]"#), "{two}");
    // A request that isn't a JSON post (an upload): the same flow through a sender.
    let up = go(&format!(
        r#"((d) => riskRetry((extra) => d.request("/api/update" + (extra.risk_ack ? "?risk_ack=" + extra.risk_ack : ""), {{ method: "POST", body: null }}), d))(deps(true, [{risk}]))"#
    ));
    assert!(up.contains(r#""/api/update?risk_ack=recording.wear""#), "{up}");
}

/// D142: a feature this machine lacks gets a note with the probe's reason, not a
/// hidden card; a present one gets no note.
#[test]
fn missing_hardware_is_a_note_with_the_reason() {
    let mut c = page();
    assert_eq!(js(&mut c, r#"capabilityNote({ present: true, reason: "GStreamer x264enc" })"#), "\"\"");
    assert_eq!(
        js(&mut c, r#"capabilityNote({ present: false, reason: "no sound card (ALSA)" })"#),
        "\"Not available on this hardware: no sound card (ALSA)\""
    );
    assert_eq!(js(&mut c, r#"capabilityNote(undefined)"#), "\"\"", "not probed: no claim either way");
}

/// Item 3: the recordings card shows the folder being chosen as it is typed,
/// built the same way as the backups card, and a note when it is on the
/// system disk (which wears).
#[test]
fn folder_lines_are_built_from_the_location_and_sub_folder() {
    let mut c = page();
    let locs = r#"[{ path: "/mnt/usb", label: "USB" }, { path: "/var/lib/tapkvm/storage", label: "This device", kind: "internal", wears: true }, { path: "/mnt/usb/deep", label: "Nested" }]"#;
    assert_eq!(js(&mut c, r#"joinDirPath("/mnt/usb", "tapkvm/rec/")"#), "\"/mnt/usb/tapkvm/rec\"");
    assert_eq!(js(&mut c, r#"joinDirPath("/mnt/usb", " a // b ")"#), "\"/mnt/usb/a/b\"");
    assert_eq!(js(&mut c, r#"joinDirPath("/mnt/usb", "")"#), "\"/mnt/usb\"");
    assert_eq!(
        js(&mut c, &format!(r#"splitDirPath({locs}, "/mnt/usb/deep/x")"#)),
        r#"{"loc":"/mnt/usb/deep","sub":"x"}"#,
        "the longest location wins"
    );
    assert_eq!(js(&mut c, &format!(r#"splitDirPath({locs}, "/mnt/usbx")"#)), "null", "a prefix of a name is not inside it");
    assert_eq!(js(&mut c, &format!(r#"recFolderLine({locs}, "/mnt/usb", "tapkvm/rec/")"#)), "\"Folder: /mnt/usb/tapkvm/rec\"");
    assert_eq!(js(&mut c, &format!(r#"recFolderLine({locs}, "/mnt/usb", "")"#)), "\"Folder: /mnt/usb\"");
    for bad in ["/abs", "a/../b", ".."] {
        let line = js(&mut c, &format!(r#"recFolderLine({locs}, "/mnt/usb", "{bad}")"#));
        assert!(line.contains("not allowed"), "{bad}: {line}");
    }
    assert_eq!(
        js(&mut c, &format!(r#"wearNote({locs}[1])"#)),
        "\"On the system disk: recording wears it out, and starting asks you to confirm.\""
    );
    assert_eq!(js(&mut c, &format!(r#"wearNote({locs}[0])"#)), "\"\"");
    assert_eq!(js(&mut c, "wearNote(undefined)"), "\"\"");
}

/// Item 9: what the Files viewer shows a file as, and the parts of a long
/// text it loads.
#[test]
fn the_viewer_picks_how_to_show_a_file() {
    let mut c = page();
    let k = |c: &mut Context, n: &str, size: u64| js(c, &format!(r#"JSON.stringify(viewerKind("{n}", {size}))"#));
    assert_eq!(k(&mut c, "syslog.LOG", 10), r#""{\"kind\":\"text\",\"tooBig\":false}""#);
    for (n, kind) in [
        ("a.txt", "text"),
        ("x.json", "text"),
        ("a.png", "image"),
        ("b.JPG", "image"),
        ("m.pdf", "pdf"),
        ("r.MKV", "video"),
        ("c.webm", "video"),
        ("d.mp4", "video"),
    ] {
        assert!(k(&mut c, n, 1000).contains(&format!(r#"\"kind\":\"{kind}\""#)), "{n}");
    }
    for n in ["a.tar.gz", "noext", "page.html", "logo.svg", ".bashrc"] {
        assert!(k(&mut c, n, 10).contains(r#"\"kind\":\"none\""#), "{n}: download only");
    }
    assert!(k(&mut c, "big.png", 20 * 1024 * 1024 + 1).contains(r#"\"tooBig\":true"#));
    assert!(k(&mut c, "ok.png", 20 * 1024 * 1024).contains(r#"\"tooBig\":false"#));
    assert!(k(&mut c, "big.pdf", 50 * 1024 * 1024 + 1).contains(r#"\"tooBig\":true"#));
    assert!(k(&mut c, "huge.mkv", 40 << 30).contains(r#"\"tooBig\":false"#), "video is streamed");
    assert!(k(&mut c, "huge.log", 40 << 30).contains(r#"\"tooBig\":false"#), "text comes in parts");
    // Text: the first MiB, then "load more" from where it stopped.
    let mib = 1024 * 1024;
    assert_eq!(
        js(&mut c, &format!("JSON.stringify(nextTextRange(0, {}))", 3 * mib)),
        format!(r#""{{\"start\":0,\"end\":{},\"more\":true}}""#, mib - 1)
    );
    assert_eq!(
        js(&mut c, &format!("JSON.stringify(nextTextRange({mib}, {}))", mib + 10)),
        format!(r#""{{\"start\":{mib},\"end\":{},\"more\":false}}""#, mib + 9)
    );
    assert_eq!(js(&mut c, "JSON.stringify(nextTextRange(0, 0))"), "\"null\"", "an empty file: nothing to ask for");
    assert_eq!(js(&mut c, "JSON.stringify(nextTextRange(10, 10))"), "\"null\"");
}

/// Item 12: the "NTP servers" line of Sync now lists each server once, in the
/// order the device uses them.
#[test]
fn ntp_server_line_lists_each_once() {
    let mut c = page();
    let line = js(&mut c, r#"ntpServerLine({ dhcp: ["192.168.1.1"], extra: [], gateway: "192.168.1.1" })"#);
    assert_eq!(line.matches("192.168.1.1").count(), 1, "{line}");
    let line = js(&mut c, r#"ntpServerLine({ servers: ["ntp.lan", "0.pool.ntp.org", "192.168.1.1"] })"#);
    assert_eq!(line, "\"ntp.lan, 0.pool.ntp.org, 192.168.1.1\"");
    assert!(js(&mut c, r#"ntpServerLine({ error: "no helper" })"#).contains("no helper"));
    assert_eq!(
        js(&mut c, r#"JSON.stringify(uniqueList(["https://a", "https://A/", "https://b", "https://a"]))"#),
        r#""[\"https://a\",\"https://b\"]""#
    );
}

/// Item 13: Home Assistant and audit-forwarding status is looked at again
/// while it is still starting or connecting, for a bounded time.
#[test]
fn integration_status_is_polled_while_it_settles() {
    let mut c = page();
    let mut t = |e: &str| js(&mut c, e);
    let ha = r#"{ rtsp_enabled: true, rtsp_status: {}, mqtt_enabled: false, mqtt_status: {} }"#;
    assert_eq!(t(&format!("haPollNeeded({ha}, 0)")), "true", "camera starting");
    assert_eq!(t(&format!("haPollNeeded({ha}, 2000)")), "true");
    assert_eq!(t(&format!("haPollNeeded({ha}, POLL_FOR_MS)")), "false", "bounded");
    assert_eq!(
        t(r#"haPollNeeded({ rtsp_enabled: true, rtsp_status: { listening: 8554 }, mqtt_enabled: false, mqtt_status: {} }, 0)"#),
        "false"
    );
    assert_eq!(
        t(r#"haPollNeeded({ rtsp_enabled: false, rtsp_status: {}, mqtt_enabled: true, mqtt_status: {} }, 0)"#),
        "true",
        "MQTT connecting"
    );
    assert_eq!(
        t(r#"haPollNeeded({ rtsp_enabled: false, rtsp_status: {}, mqtt_enabled: true, mqtt_status: { connected: true } }, 0)"#),
        "false"
    );
    assert_eq!(t(r#"haPollNeeded({ rtsp_enabled: false, mqtt_enabled: false }, 0)"#), "false", "off");
    assert_eq!(t(r#"afPollNeeded({ target: "tcp://x:1", status: { sent: 0, queued: 3 } }, 0)"#), "true");
    assert_eq!(t(r#"afPollNeeded({ target: "tcp://x:1", status: { sent: 4, queued: 0 } }, 0)"#), "false");
    assert_eq!(t(r#"afPollNeeded({ target: "tcp://x:1", status: { sent: 0, queued: 0 } }, 0)"#), "true", "nothing sent yet");
    assert_eq!(t(r#"afPollNeeded({ target: "tcp://x:1", status: { sent: 0, queued: 3 } }, POLL_FOR_MS)"#), "false");
    assert_eq!(t(r#"afPollNeeded({ target: "", status: { sent: 0, queued: 0 } }, 0)"#), "false");
}

/// Item 16 F1/F2: a dialog's values are read like a form submits them (one
/// radio per group, checkbox groups as lists), the hidden username partner of
/// a password box is never sent, and the first box a person can type in gets
/// the focus.
#[test]
fn dialog_values_follow_the_form_rules() {
    let mut c = page();
    let mut t = |e: &str| js(&mut c, e);
    let radios = |keep: bool, backup: bool| {
        format!(
            r#"formValues([{{ name: "identity", type: "radio", value: "keep", checked: {keep} }}, {{ name: "identity", type: "radio", value: "backup", checked: {backup} }}])"#
        )
    };
    assert_eq!(t(&radios(true, false)), r#"{"identity":"keep"}"#, "the restore choice the admin made");
    assert_eq!(t(&radios(false, true)), r#"{"identity":"backup"}"#);
    assert_eq!(t(&radios(false, false)), "{}", "no choice, no value");
    assert_eq!(
        t(
            r#"formValues([{ name: "pw", type: "password", value: " a b " }, { name: "on", type: "checkbox", checked: true }, { name: "username", type: "text", value: "me", noValue: true }, { name: "x", type: "text", value: "y", disabled: true }, { name: "", type: "text", value: "z" }])"#
        ),
        r#"{"pw":" a b ","on":true}"#,
        "passwords as typed, partners and disabled fields left out"
    );
    assert_eq!(
        t(
            r#"formValues([{ name: "m", type: "checkbox", value: "a", checked: true }, { name: "m", type: "checkbox", value: "b", checked: false }, { name: "m", type: "checkbox", value: "c", checked: true }])"#
        ),
        r#"{"m":["a","c"]}"#,
        "several boxes with one name: the ticked values"
    );
    assert_eq!(t(r#"formValues([{ name: "s", type: "select-multiple", selected: ["1", "3"] }])"#), r#"{"s":["1","3"]}"#);
    assert_eq!(
        t(
            r#"firstFocusable([{ type: "text", hidden: true }, { type: "hidden" }, { type: "text", readOnly: true }, { type: "password", disabled: true }, { type: "password" }, { type: "text" }])"#
        ),
        "4"
    );
    assert_eq!(t("firstFocusable([{ type: \"hidden\" }])"), "-1");
}

/// Item 16 F8: Wi-Fi names and passwords are limited in bytes (UTF-8), as the
/// root helper counts them; one case table runs against both (netd side:
/// `netd::handle` tests), so the page and the helper cannot drift.
pub(crate) const WIFI_CASES: &[(&str, &str, bool)] = &[
    // (kind, value, accepted)
    ("ssid", "", false),
    ("ssid", "Home", true),
    ("ssid", "abcdefghijklmnopqrstuvwxyz012345", true),   // 32 bytes
    ("ssid", "abcdefghijklmnopqrstuvwxyz0123456", false), // 33
    ("ssid", "éééééééééééééééé", true),                   // 16 × 2 = 32 bytes
    ("ssid", "ééééééééééééééééé", false),                 // 34 bytes
    ("ssid", "🙂🙂🙂🙂🙂🙂🙂🙂", true),                   // 8 × 4 = 32 bytes
    ("ssid", "🙂🙂🙂🙂🙂🙂🙂🙂a", false),
    ("psk", "", true), // open network
    ("psk", "1234567", false),
    ("psk", "12345678", true),
    ("psk", "123456789012345678901234567890123456789012345678901234567890123", true), // 63
    ("psk", "1234567890123456789012345678901234567890123456789012345678901234", false), // 64
    ("psk", "ééééééééééééééééééééééééééééééé", true),                                 // 31 chars = 62 bytes
    ("psk", "éééééééééééééééééééééééééééééééé", false),                               // 32 chars = 64 bytes
    ("hotspot_psk", "", false),
    ("hotspot_psk", "12345678", true),
];

#[test]
fn wifi_limits_count_bytes() {
    let mut c = page();
    assert_eq!(js(&mut c, r#"[utf8Len("a"), utf8Len("é"), utf8Len("🙂"), utf8Len("")]"#), "[1,2,4,0]");
    for (kind, v, ok) in WIFI_CASES {
        let f = match *kind {
            "ssid" => format!("ssidProblem({})", serde_json::to_string(v).unwrap()),
            "psk" => format!("wifiPskProblem({}, true)", serde_json::to_string(v).unwrap()),
            _ => format!("wifiPskProblem({}, false)", serde_json::to_string(v).unwrap()),
        };
        let r = js(&mut c, &f);
        assert_eq!(r == "\"\"", *ok, "{f} -> {r}");
    }
}

/// Item 16 F3: the password rule text and limits come from the server's rules.
#[test]
fn password_rules_follow_the_server() {
    let mut c = page();
    assert_eq!(
        js(&mut c, "passwordRules({ min: 12, max: 128 })"),
        r#"{"label":"at least 12 characters, not your user name, not a common password","minlength":12,"maxlength":128}"#
    );
    assert_eq!(js(&mut c, "passwordRules(null).minlength"), "8", "the server's default before it answered");
}

/// Item 16 F9: a firewall note is refused with the characters that can't be
/// kept, never rewritten; one case table for the page and the server
/// (firewall.rs tests use it too).
pub(crate) const FW_NOTE_CASES: &[(&str, bool)] = &[
    ("", true),
    ("Plex", true),
    ("NVR 10.0.0.5:8000/cam-1_a", true),
    ("Plex (media)", false),
    ("Café", false),
    ("x\" accept", false),
    ("tab\there", false),
    ("123456789012345678901234567890123456789012345678", true),   // 48
    ("1234567890123456789012345678901234567890123456789", false), // 49
];

#[test]
fn firewall_notes_are_checked_not_rewritten() {
    let mut c = page();
    for (note, ok) in FW_NOTE_CASES {
        let r = js(&mut c, &format!("fwNoteProblem({})", serde_json::to_string(note).unwrap()));
        assert_eq!(r == "\"\"", *ok, "{note:?} -> {r}");
    }
    assert!(js(&mut c, r#"fwNoteProblem("Plex (media)")"#).contains("( )"), "names what can't be kept");
}

/// Item 16 F7: the user name an "Add client" name becomes, shown as it is
/// typed; one case table for the page and the server (api/users.rs).
pub(crate) const CLIENT_NAME_CASES: &[(&str, &str)] = &[
    // (typed, user name or "" when refused)
    ("Living room TV", "Living-room-TV"),
    ("  kiosk.1  ", "kiosk.1"),
    ("a", ""),
    ("   ", ""),
    ("Café (2)", "Caf---2-"),
    ("abcdefghijklmnopqrstuvwxyz0123456789", "abcdefghijklmnopqrstuvwxyz012345"),
];

#[test]
fn client_names_become_the_shown_user_name() {
    let mut c = page();
    for (typed, want) in CLIENT_NAME_CASES {
        let r = js(&mut c, &format!("clientUsername({})", serde_json::to_string(typed).unwrap()));
        assert_eq!(r, serde_json::to_string(want).unwrap(), "{typed:?}");
    }
}

/// 1.0.15: the top bar always offers the elevation step that fits: "Elevate"
/// while serious actions are locked, the time left and "Lock" while unlocked.
#[test]
fn the_top_bar_offers_elevate_or_lock() {
    let mut c = page();
    assert_eq!(js(&mut c, "elevationView(0)"), r#"{"badge":"","lock":false,"elevate":true}"#);
    assert_eq!(js(&mut c, "elevationView(-3)"), r#"{"badge":"","lock":false,"elevate":true}"#);
    assert_eq!(js(&mut c, "elevationView(605)"), r#"{"badge":"elevated 10:05","lock":true,"elevate":false}"#);
    assert_eq!(js(&mut c, "elevationView(9)"), r#"{"badge":"elevated 0:09","lock":true,"elevate":false}"#);
}

/// 1.0.15: Logs → live says when it is not live: reconnecting by itself
/// (EventSource CONNECTING), or stopped for good (CLOSED, e.g. after a
/// sign-out or a restart of the box), with what to do. Live: nothing.
#[test]
fn the_live_log_says_when_it_is_not_live() {
    let mut c = page();
    assert_eq!(js(&mut c, "liveLogNote(1)"), r#""""#);
    assert!(js(&mut c, "liveLogNote(0)").contains("reconnecting"));
    let closed = js(&mut c, "liveLogNote(2)");
    assert!(closed.contains("stopped") && closed.contains("Tick"), "{closed}");
}

/// 1.0.15: Live preview on a link gone one way (Wi-Fi) froze with no message
/// until TCP gave up, minutes later; "Connecting…" could stay for ever. After
/// 20 s with nothing from the box it ends with a reason (the box pings every
/// 5 s, so a working link is never that quiet).
#[test]
fn the_preview_ends_when_the_box_goes_quiet() {
    let mut c = page();
    assert_eq!(js(&mut c, "previewSilent(19999, true)"), r#""""#);
    let r = js(&mut c, "previewSilent(20000, true)");
    assert!(r.contains("20 s") && r.contains("Start"), "{r}");
    assert!(js(&mut c, "previewSilent(20000, false)").contains("Could not connect"), "still connecting");
}

/// P-A3: Add user offers "admin" only to someone holding every permission
/// (the server refuses anyone else, perms.rs).
#[test]
fn add_user_offers_admin_only_to_full_holders() {
    let mut c = page();
    let cat = r#"{ perms: [{ key: "a" }, { key: "b" }] }"#;
    let roles = |c: &mut boa_engine::Context, perms: &str, cat: &str| js(c, &format!("addUserRoles({perms}, {cat}).map((r) => r.value)"));
    assert_eq!(roles(&mut c, r#"["a", "b"]"#, cat), r#"["viewer","admin"]"#);
    assert_eq!(roles(&mut c, r#"["a"]"#, cat), r#"["viewer"]"#);
    assert_eq!(roles(&mut c, r#"["a", "b"]"#, "null"), r#"["viewer"]"#, "catalogue not loaded yet");
    assert_eq!(roles(&mut c, "null", cat), r#"["viewer"]"#);
}

/// P-A4: when the preview's connection ends (closed by the server, the
/// network or Stop) it is idle again: not in control, so keys like F5 and
/// Tab are the browser's again, and the buttons say it can be started.
#[test]
fn a_closed_preview_is_idle_and_lets_keys_go() {
    let mut c = page();
    let t = |c: &mut boa_engine::Context, e: &str| js(c, e);
    assert_eq!(t(&mut c, r#"shouldForwardKey({ you: true }, false, "CANVAS")"#), "true");
    assert_eq!(t(&mut c, r#"shouldForwardKey({ you: true }, false, "BODY")"#), "true");
    assert_eq!(t(&mut c, r#"shouldForwardKey({ you: true }, true, "BODY")"#), "false", "preview page hidden");
    for tag in ["INPUT", "TEXTAREA", "SELECT"] {
        assert_eq!(t(&mut c, &format!(r#"shouldForwardKey({{ you: true }}, false, "{tag}")"#)), "false", "{tag}");
    }
    assert_eq!(t(&mut c, r#"shouldForwardKey(null, false, "BODY")"#), "false");
    // A question over the picture, such as the one of a power button.
    assert_eq!(t(&mut c, r#"shouldForwardKey({ you: true }, false, "BUTTON", true)"#), "false", "a dialog is open");
}

/// P-A5: a status reply older than the one already shown is dropped (a slow
/// /api/status, up to 2 s on a small board, can finish after a newer one).
#[test]
fn an_older_status_reply_is_dropped() {
    let mut c = page();
    assert_eq!(js(&mut c, "[acceptReply(0, 1), acceptReply(1, 2), acceptReply(3, 2), acceptReply(2, 2)]"), "[true,true,false,false]");
    // Replies arriving out of order: 1, 3, 2 → 2 is dropped.
    let r = js(
        &mut c,
        "(() => { let shown = 0; const out = []; for (const s of [1, 3, 2]) { if (acceptReply(shown, s)) { shown = s; out.push(s); } } return out; })()",
    );
    assert_eq!(r, "[1,3]");
}

/// P-A8: the dashboard's recording button: what a click does from the state
/// the button shows, and the label from the answer.
#[test]
fn the_recording_button_follows_the_answer() {
    let mut c = page();
    assert_eq!(js(&mut c, "recToggleNext(false)"), r#"{"route":"/api/recording/start","busy":"Starting…"}"#);
    assert_eq!(js(&mut c, "recToggleNext(true)"), r#"{"route":"/api/recording/stop","busy":"Stopping…"}"#);
    assert_eq!(
        js(&mut c, "[recLabel(true), recLabel(false), recLabel(undefined)]"),
        r#"[{"text":"Stop recording","danger":true},{"text":"Start recording","danger":false},{"text":"Start recording","danger":false}]"#
    );
}

/// P-A9: the dashboard names the disk the database is saved to as detected,
/// never a hard-coded "SD card".
#[test]
fn the_save_button_names_the_detected_disk() {
    let mut c = page();
    assert_eq!(js(&mut c, r#"diskWords("SD card")"#), r#"{"button":"Save to SD card now","db":"in RAM, verified saves to the SD card"}"#);
    assert_eq!(js(&mut c, r#"diskWords("SSD").button"#), r#""Save to SSD now""#);
    for unknown in ["null", "undefined", r#""""#] {
        assert_eq!(
            js(&mut c, &format!("diskWords({unknown})")),
            r#"{"button":"Save to disk now","db":"in RAM, verified saves to the system disk"}"#
        );
    }
}

// ------------------------------------------------- portal audit, part C

/// P-C2: "Sign out" only where the server lets you, and the storage form
/// knows when saving moves the system log (system.manage).
#[test]
fn sign_out_and_storage_follow_the_permissions() {
    let mut c = page();
    let mut t = |e: &str| js(&mut c, e);
    assert_eq!(
        t(r#"[canSignOut({ user_id: 7 }, 7, []), canSignOut({ user_id: 7, current: true }, 7, ["users.manage"]),
              canSignOut({ user_id: 8 }, 7, ["users.view"]), canSignOut({ user_id: 8 }, 7, ["devices.manage"]),
              canSignOut({ user_id: 8 }, 7, ["users.manage"])]"#),
        "[true,false,false,true,true]"
    );
    let old = r#"{ flush_minutes: 10, security_flush_seconds: 10, journal_on_sd: false, journal_sync_minutes: 15, journal_max_mb: 64 }"#;
    assert_eq!(
        t(&format!("storageMovesJournal({old}, false, {{ ...{old}, flush_minutes: 30 }}, false)")),
        "false",
        "database interval only"
    );
    assert_eq!(t(&format!("storageMovesJournal({old}, false, {{ ...{old}, journal_on_sd: true }}, false)")), "true");
    assert_eq!(t(&format!("storageMovesJournal({old}, false, {{ ...{old}, journal_max_mb: 128 }}, false)")), "true");
    assert_eq!(t(&format!("storageMovesJournal({old}, false, {old}, true)")), "true", "automatic on or off");
}

/// P-C3: adding a firewall rule keeps the rules for the same port from other
/// sources and replaces only the exact same port, protocol and source.
#[test]
fn firewall_rules_merge_by_port_protocol_and_source() {
    let mut c = page();
    let mut t = |e: &str| js(&mut c, e);
    let rules = r#"[{ port: 8080, proto: "tcp", from: "10.0.0.0/8", note: "lab" }, { port: 22, proto: "tcp", from: "", note: "" }]"#;
    let r = t(&format!(r#"fwMerge({rules}, {{ port: 8080, proto: "tcp", from: "192.168.1.0/24", note: "office" }})"#));
    assert_eq!(
        r,
        r#"{"rules":[{"port":8080,"proto":"tcp","from":"10.0.0.0/8","note":"lab"},{"port":22,"proto":"tcp","from":"","note":""},{"port":8080,"proto":"tcp","from":"192.168.1.0/24","note":"office"}],"replaced":false}"#
    );
    let r = t(&format!(r#"fwMerge({rules}, {{ port: 8080, proto: "tcp", from: "10.0.0.0/8", note: "new" }})"#));
    assert_eq!(
        r,
        r#"{"rules":[{"port":22,"proto":"tcp","from":"","note":""},{"port":8080,"proto":"tcp","from":"10.0.0.0/8","note":"new"}],"replaced":true}"#
    );
    assert_eq!(
        t(&format!(r#"fwMerge({rules}, {{ port: 8080, proto: "udp", from: "10.0.0.0/8", note: "" }}).replaced"#)),
        "false",
        "another protocol"
    );
    assert_eq!(
        t(r#"fwMerge([{ port: 53, proto: "udp", note: "" }], { port: 53, proto: "udp", from: "", note: "dns" }).replaced"#),
        "true",
        "no source = anyone"
    );
}

/// P-C8: the accept-risk reason, as the page checks it before sending.
#[test]
fn accept_risk_reasons_are_one_line_counted_in_characters() {
    let mut c = page();
    let mut t = |e: &str| js(&mut c, e);
    assert_eq!(t(r#"lynisNote("  LAN only,\nkeys\tonly ")"#), r#"{"note":"LAN only, keys only","error":""}"#);
    assert_eq!(t(r#"lynisNote("é".repeat(300)).error"#), r#""""#);
    assert!(t(r#"lynisNote("é".repeat(301)).error"#).contains("300"));
    assert!(t(r#"lynisNote("😀".repeat(300)).error"#) == r#""""#, "characters, not UTF-16 units");
    assert!(t(r#"lynisNote("abcd").error"#).contains("5"));
    assert_eq!(t("[LYNIS_NOTE.min, LYNIS_NOTE.max]"), "[5,300]");
}

/// P-C11: the new hotspot password is typed twice and checked like the
/// helper does (8 to 63 bytes) before anything is sent.
#[test]
fn hotspot_password_is_repeated_and_checked() {
    let mut c = page();
    let mut t = |e: &str| js(&mut c, e);
    assert_eq!(t(r#"[samePassword("abc", "abc"), samePassword("abc", "abd"), samePassword("", "")]"#), "[true,false,true]");
    assert_eq!(t(r#"hotspotPassError("", "")"#), r#""""#, "empty keeps the saved password");
    assert_eq!(t(r#"hotspotPassError("good password", "good password")"#), r#""""#);
    assert!(t(r#"hotspotPassError("good password", "good passwort")"#).contains("match"));
    assert!(t(r#"hotspotPassError("short", "short")"#).contains("8"));
    assert!(t(r#"hotspotPassError("x".repeat(64), "x".repeat(64))"#).contains("63"));
    assert_eq!(t(r#"hotspotPassError("x".repeat(63), "x".repeat(63))"#), r#""""#);
    assert!(t(r#"hotspotPassError("é".repeat(32), "é".repeat(32))"#).contains("63"), "64 bytes, as the helper counts");
    assert_eq!(t("[HOTSPOT_PASS.min, HOTSPOT_PASS.max]"), "[8,63]");
}

/// P-C13/P-C14: which uploads would land on a name the folder already has
/// (from the listing the page shows), so it asks before sending anything.
#[test]
fn the_upload_plan_knows_which_names_exist() {
    let mut c = page();
    let r = js(
        &mut c,
        r#"uploadPlan([{ name: "a.txt", kind: "file" }, { name: "docs", kind: "dir" }], [{ name: "a.txt" }, { name: "b.txt" }, { name: "docs" }], "/srv")"#,
    );
    assert_eq!(
        r,
        r#"[{"name":"a.txt","dest":"/srv/a.txt","exists":true,"dir":false},{"name":"b.txt","dest":"/srv/b.txt","exists":false,"dir":false},{"name":"docs","dest":"/srv/docs","exists":true,"dir":true}]"#
    );
    assert_eq!(js(&mut c, r#"uploadPlan(null, [{ name: "x" }], "/")[0].dest"#), r#""/x""#, "the root folder, no listing yet");
}

/// The Lynis page names each check as Security checks does.
#[test]
fn lynis_names_are_titles_of_the_checks() {
    let mut c = page();
    let titles: Vec<String> = serde_json::from_str(&js(&mut c, "Object.values(LYNIS_CHECKS)")).unwrap();
    let checks = include_str!("../compliance.rs");
    assert!(titles.len() > 8);
    for t in titles {
        assert!(checks.contains(&format!("\"{t}\"")), "no check has the title {t:?}");
    }
}

/// GC9: the fail2ban limits are checked on the page with the server's numbers.
#[test]
fn fail2ban_limits_are_checked_before_sending() {
    let mut c = page();
    let mut t = |e: &str| js(&mut c, e);
    assert_eq!(t(r#"f2bError({ maxretry: 5, findtime_min: 10, bantime_min: 60, ignoreip: [] })"#), r#""""#);
    assert!(t(r#"f2bError({ maxretry: 1, findtime_min: 10, bantime_min: 60, ignoreip: [] })"#).contains("2 to 20"));
    assert!(t(r#"f2bError({ maxretry: 5, findtime_min: 1441, bantime_min: 60, ignoreip: [] })"#).contains("1440"));
    assert!(t(r#"f2bError({ maxretry: 5, findtime_min: 10, bantime_min: 0, ignoreip: [] })"#).contains("10080"));
    assert!(t(r#"f2bError({ maxretry: 5.5, findtime_min: 10, bantime_min: 60, ignoreip: [] })"#).contains("Failed logins"));
    assert!(t(r#"f2bError({ maxretry: 5, findtime_min: 10, bantime_min: 60, ignoreip: Array(21).fill("10.0.0.1") })"#).contains("20"));
}

/// Item 16 F15: forms are checked by the page, never by the browser's own
/// bubbles. `validateForm` reads the same attributes the HTML carries and
/// gives fixed, human messages in field order; hidden, disabled and
/// partner fields are skipped, blank optional fields pass.
#[test]
fn forms_are_checked_by_the_page_with_fixed_messages() {
    let mut c = page();
    let mut one = |f: &str| -> String {
        let r = js(&mut c, &format!("validateForm([{f}]).map((e) => e.message).join('|')"));
        serde_json::from_str(&r).unwrap()
    };
    let cases: &[(&str, &str)] = &[
        // required
        (r#"{ type: "text", value: "", required: true }"#, "Required"),
        (r#"{ type: "text", value: "   ", required: true }"#, "Required"),
        (r#"{ type: "text", value: "" }"#, ""),
        (r#"{ type: "checkbox", checked: false, required: true }"#, "Tick this box to go on"),
        (r#"{ type: "checkbox", checked: true, required: true }"#, ""),
        // numbers: whole by default, min/max edges, steps
        (r#"{ type: "number", value: "45", min: "0", max: "3600", step: "1" }"#, ""),
        (r#"{ type: "number", value: "0", min: "0", max: "3600" }"#, ""),
        (r#"{ type: "number", value: "3600", min: "0", max: "3600" }"#, ""),
        (r#"{ type: "number", value: "-1", min: "0", max: "3600" }"#, "At least 0"),
        (r#"{ type: "number", value: "3601", min: "0", max: "3600" }"#, "At most 3600"),
        (r#"{ type: "number", value: "4.5", min: "0", max: "3600" }"#, "Enter a whole number"),
        (r#"{ type: "number", value: "abc" }"#, "Enter a number"),
        (r#"{ type: "number", value: "1e3" }"#, "Enter a number"),
        (r#"{ type: "number", value: "0.15", min: "0.1", max: "10", step: "any" }"#, ""),
        (r#"{ type: "number", value: "0.05", min: "0.1", max: "10", step: "any" }"#, "At least 0.1"),
        (r#"{ type: "number", value: "15", min: "0", step: "10" }"#, "Use steps of 10 from 0"),
        (r#"{ type: "number", value: "", min: "1", required: false }"#, ""),
        // lengths: characters (as the browser counts) and bytes
        (r#"{ type: "password", value: "1234567", minlength: "8" }"#, "At least 8 characters"),
        (r#"{ type: "text", value: "abcd", maxlength: "3" }"#, "At most 3 characters"),
        (r#"{ type: "text", value: "éé", maxbytes: "3" }"#, "At most 3 bytes (this is 4, accented letters and emoji count 2–4)"),
        // patterns say the hint, never the expression
        (
            r#"{ type: "text", value: "a b", pattern: "[a-z0-9]{1,16}", hint: "Lowercase letters and digits, up to 16" }"#,
            "Lowercase letters and digits, up to 16",
        ),
        (r#"{ type: "text", value: "ab", pattern: "[a-z0-9]{1,16}", hint: "x" }"#, ""),
        (r#"{ type: "text", value: "a b", pattern: "[a-z]+" }"#, "Use the form the label shows"),
        // skipped
        (r#"{ type: "text", value: "", required: true, disabled: true }"#, ""),
        (r#"{ type: "text", value: "", required: true, hidden: true }"#, ""),
        (r#"{ type: "text", value: "", required: true, noValue: true }"#, ""),
        (r#"{ type: "hidden", value: "", required: true }"#, ""),
    ];
    for (f, want) in cases {
        assert_eq!(one(f), *want, "{f}");
    }
    let mut c = page();
    // Field order and the index of each bad field (the page focuses the first).
    assert_eq!(
        js(
            &mut c,
            r#"validateForm([{ id: "a", type: "text", value: "ok" }, { id: "b", type: "text", value: "", required: true }, { name: "c", type: "number", value: "x" }])"#
        ),
        r#"[{"index":1,"id":"b","message":"Required"},{"index":2,"id":"c","message":"Enter a number"}]"#
    );
    // A named check (data-check) runs the shared helper.
    let got = one(r#"{ type: "text", value: "ééééééééééééééééé", check: "ssid" }"#);
    assert_eq!(got, js_str(&mut page(), r#"ssidProblem("ééééééééééééééééé")"#));
    assert!(got.starts_with("At most 32 bytes"), "{got}");
}

fn js_str(c: &mut Context, e: &str) -> String {
    serde_json::from_str(&js(c, e)).unwrap()
}

/// Item 16 F5, GF8: how the page cleans what it sends is how the server
/// stores it: user names trimmed, Wi-Fi names and secrets as typed.
#[test]
fn fields_are_cleaned_like_the_server_stores_them() {
    let mut c = page();
    assert_eq!(js(&mut c, r#"cleanUsername("  admin ")"#), r#""admin""#);
    assert_eq!(js(&mut c, r#"cleanUsername("ad min")"#), r#""ad min""#, "only the ends");
    assert_eq!(
        js(&mut c, r#"[cleanField("ssid", " Home "), cleanField("secret", " p w "), cleanField("url", " https://x ")]"#),
        r#"[" Home "," p w ","https://x"]"#
    );
    // The server: the sign-in trims the name (public.rs), Wi-Fi names are bytes as typed (netd).
    assert_eq!(" admin ".trim(), serde_json::from_str::<String>(&js(&mut c, r#"cleanUsername(" admin ")"#)).unwrap());
}

/// Item 16 F7: a new folder is one name.
#[test]
fn new_folder_names_are_one_name() {
    let mut c = page();
    for (v, ok) in
        [("photos", true), (" photos ", true), ("a b", true), ("a/b", false), (".", false), ("..", false), ("  ", false), ("", false)]
    {
        let r = js(&mut c, &format!("folderNameProblem({})", serde_json::to_string(v).unwrap()));
        assert_eq!(r == "\"\"", ok, "{v:?} -> {r}");
    }
}

/// Item 16 F14 f: ports that clash are named before anything is sent, as
/// the server's config_schema::validate_together does.
#[test]
fn listening_ports_may_not_clash() {
    let mut c = page();
    let base = r#"{ "ha.rtsp_port": 8554, "stream.plain_port": 8090 }"#;
    assert_eq!(js(&mut c, &format!("portsClash({base}, [443])")), "null");
    assert_eq!(
        js(&mut c, r#"portsClash({ "ha.rtsp_port": 8554, "stream.plain_port": 8554 }, [443])"#),
        r#"{"keys":["ha.rtsp_port","stream.plain_port"],"message":"The camera stream and unencrypted video cannot both use port 8554"}"#
    );
    assert_eq!(js(&mut c, r#"portsClash({ "stream.plain_port": 8443 }, [8443]).keys"#), r#"["stream.plain_port"]"#);
    // The server says the same about the same values.
    let vals = |k: &str| match k {
        "ha.rtsp_port" | "stream.plain_port" => Some("8554".to_string()),
        _ => None,
    };
    let e = crate::config_schema::validate_together(&vals, &[443]).unwrap_err();
    assert!(e.starts_with("ha.rtsp_port and stream.plain_port:"), "{e}");
}

/// Item 16 F14: the rules a field states (its pattern or named check) are the
/// server's, case by case: each table runs through the page's check and the
/// server's function.
#[test]
fn field_rules_match_the_server() {
    let mut c = page();
    let html = super::portal_src::all();
    let attr = |marker: &str, a: &str| -> String {
        let at = html.find(marker).unwrap_or_else(|| panic!("{marker}"));
        let tag = &html[html[..at].rfind('<').unwrap()..at + html[at..].find('>').unwrap()];
        if tag.contains("v-bind=\"FOLDER\"") {
            // The shared rule of the folder fields (pages/system/storage.vue), written in a script.
            let rule = html.split("FOLDER = {").nth(1).and_then(|x| x.split(&format!("'{a}': '")).nth(1)).unwrap();
            return rule.split('\'').next().unwrap().replace("\\\\", "\\");
        }
        tag.split(&format!(" {a}=\""))
            .nth(1)
            .and_then(|x| x.split('"').next())
            .unwrap_or_else(|| panic!("{marker} {a}"))
            .replace("&quot;", "\"")
    };
    let mut page_ok = |f: String| -> bool { js(&mut c, &format!("validateForm([{f}]).length")) == "0" };
    // Macro names (kvm/typing.rs valid_name).
    let pat = attr("name=\"macro_name\"", "pattern");
    for n in ["Login", "Café 2", "a-b_c.d+e", "x", &"a".repeat(40), "", "semi;colon", "tab\there", &"a".repeat(41), "quote\"s"] {
        let page = page_ok(format!(
            r#"{{ type: "text", value: {}, pattern: {} }}"#,
            serde_json::to_string(n).unwrap(),
            serde_json::to_string(&pat).unwrap()
        ));
        let server = crate::kvm::typing::valid_name(n) || n.is_empty();
        assert_eq!(page, server, "macro name {n:?}");
    }
    // Wake-on-LAN addresses (power.rs parse_mac).
    for m in [
        "00:1a:2b:3c:4d:5e",
        "00-1A-2B-3C-4D-5E",
        "001a2b3c4d5e",
        " 00:1a:2b:3c:4d:5e ",
        "",
        "01:00:5e:00:00:01",
        "ff:ff:ff:ff:ff:ff",
        "00:00:00:00:00:00",
        "00:1a:2b:3c:4d",
        "00:1a:2b:3c:4d:5g",
        "0:1a:2b:3c:4d:5e:",
    ] {
        let page = page_ok(format!(r#"{{ type: "text", value: {}, check: "mac" }}"#, serde_json::to_string(m).unwrap()));
        assert_eq!(page, m.trim().is_empty() || crate::power::parse_mac(m).is_some(), "MAC {m:?}");
    }
    // The broadcast address (an IPv4 address, as the settings schema reads it).
    let pat = attr("name=\"wol_broadcast\"", "pattern");
    for b in ["255.255.255.255", "192.168.1.255", "10.0.0.0", "256.1.1.1", "1.2.3", "01.2.3.4", "a.b.c.d", "1.2.3.4.5"] {
        let page = page_ok(format!(
            r#"{{ type: "text", value: {}, pattern: {} }}"#,
            serde_json::to_string(b).unwrap(),
            serde_json::to_string(&pat).unwrap()
        ));
        assert_eq!(page, b.parse::<std::net::Ipv4Addr>().is_ok(), "broadcast {b:?}");
    }
    // Backup and recording sub-folders (config_schema "dir": absolute, no "..").
    for id in ["bk-sub", "rec-sub"] {
        let pat = attr(&format!("id=\"{id}\""), "pattern");
        for sub in ["tapkvm/backups", "a b/c", "x..y", "../etc", "a/../b", "."] {
            let page = page_ok(format!(
                r#"{{ type: "text", value: {}, pattern: {} }}"#,
                serde_json::to_string(sub).unwrap(),
                serde_json::to_string(&pat).unwrap()
            ));
            let server = crate::config_schema::validate("backup.dir", &format!("/mnt/usb/{sub}")).is_ok();
            assert_eq!(page, server, "{id} {sub:?}");
        }
    }
    // The update repository (update_github::valid_repo, or "off").
    let pat = attr("id=\"upd-gh-repo\"", "pattern");
    for r in ["owner/name", "a.b/c-d_e", "off", "owner", "a/b/c", "./x", "own er/x", ""] {
        let page = page_ok(format!(
            r#"{{ type: "text", value: {}, pattern: {} }}"#,
            serde_json::to_string(r).unwrap(),
            serde_json::to_string(&pat).unwrap()
        ));
        assert_eq!(page, r.is_empty() || r == "off" || crate::update_github::valid_repo(r), "repo {r:?}");
    }
}

/// Item 16 F14 b: network share fields: one case table for the page's
/// shareProblem and the server's shares.rs validate.
/// (name, kind, server, path, user, domain, version, encrypt, accepted)
type ShareCase = (&'static str, &'static str, &'static str, &'static str, &'static str, &'static str, &'static str, bool, bool);
pub(crate) const SHARE_CASES: &[ShareCase] = &[
    // (name, kind, server, path, user, domain, version, encrypt, accepted)
    ("nas", "smb", "nas.lan", "backups", "", "", "", false, true),
    ("nas", "smb", "192.168.1.5", "media/tapkvm", "me@home", "WORK", "3.1.1", true, true),
    ("nas", "nfs", "nas.lan", "/export/tapkvm", "", "", "4.2", false, true),
    ("NAS", "smb", "nas.lan", "backups", "", "", "", false, false),
    ("nas", "smb", "-nas", "backups", "", "", "", false, false),
    ("nas", "smb", "nas lan", "backups", "", "", "", false, false),
    ("nas", "nfs", "nas.lan", "export", "", "", "", false, false),
    ("nas", "nfs", "nas.lan", "/a/../b", "", "", "", false, false),
    ("nas", "smb", "nas.lan", "a..b", "", "", "", false, false),
    ("nas", "smb", "nas.lan", "backups", "DOMAIN\\me", "", "", false, false),
    ("nas", "smb", "nas.lan", "backups", "", "WORK GROUP", "", false, false),
    ("nas", "smb", "nas.lan", "backups", "", "", "4", false, false),
    ("nas", "nfs", "nas.lan", "/x", "", "", "3.0", false, false),
    ("nas", "smb", "nas.lan", "backups", "", "", "2.1", true, false),
    ("nas", "nfs", "nas.lan", "/x", "", "", "", true, false),
];

#[test]
fn share_fields_are_checked_like_the_server() {
    let mut c = page();
    for (name, kind, server, path, user, domain, version, encrypt, ok) in SHARE_CASES {
        let v = serde_json::json!({ "share_name": name, "kind": kind, "server": server, "path": path, "share_login": user, "domain": domain, "version": version, "encrypt": encrypt });
        let r = js(&mut c, &format!("shareProblem({v})"));
        assert_eq!(r == "null", *ok, "page: {v} -> {r}");
        let s = crate::shares::Share {
            name: name.to_string(),
            kind: if *kind == "nfs" { crate::shares::Kind::Nfs } else { crate::shares::Kind::Smb },
            server: server.to_string(),
            path: path.to_string(),
            username: user.to_string(),
            domain: domain.to_string(),
            version: version.to_string(),
            read_only: false,
            encrypt: *encrypt,
        };
        assert_eq!(s.validate().is_ok(), *ok, "server: {v} -> {:?}", s.validate());
    }
}

/// D163: the update card offers either an update or, when the release that runs
/// is the newest and has a package here, a reinstall; neither while busy. The
/// reinstall button needs system.manage and asks before it starts.
#[test]
fn the_update_card_offers_an_update_or_a_reinstall() {
    let mut c = page();
    assert_eq!(
        js(&mut c, "JSON.stringify(ghButtons({ installable: true, reinstallable: false }, false))"),
        r#""{\"install\":true,\"reinstall\":false}""#
    );
    assert_eq!(
        js(&mut c, "JSON.stringify(ghButtons({ installable: false, reinstallable: true }, false))"),
        r#""{\"install\":false,\"reinstall\":true}""#
    );
    assert_eq!(
        js(&mut c, "JSON.stringify(ghButtons({ installable: false, reinstallable: true }, true))"),
        r#""{\"install\":false,\"reinstall\":false}""#
    );
    assert_eq!(js(&mut c, "JSON.stringify(ghButtons(undefined, false))"), r#""{\"install\":false,\"reinstall\":false}""#);
}

/// D224: what the Update card says about the record of apt or dnf.
#[test]
fn the_package_record_is_said_in_one_calm_line() {
    let mut c = page();
    let mut say = |p: &str| js(&mut c, &format!("packageRecord({p}, '1.7.0')"));
    assert_eq!(say("{ manager: 'apt', version: '1.7.0', in_step: true }"), r#""apt has 1.7.0 on record: up to date""#);
    let behind = say("{ manager: 'dnf', version: '1.6.1', in_step: false, note: 'curl: no network' }");
    assert!(behind.contains("dnf has 1.6.1 on record") && behind.contains("daily look") && behind.contains("curl: no network"), "{behind}");
    assert!(say("{ manager: 'apt', version: '1.6.1', in_step: false, running: true }").contains("on its way"));
    assert!(say("{ manager: 'apt', version: '1.6.1', in_step: false, held: true }").contains("on hold"));
}

/// D185: the switch for the admin page over the internet: only with remote access on,
/// a button only for who may change it.
#[test]
fn the_admin_page_switch_follows_its_state() {
    let mut c = page();
    let sw = |c: &mut _, a: &str| js(c, &format!("pageSwitch({a})"));
    assert!(sw(&mut c, "{ remote: true }, false, true").contains(r#""show":false"#));
    assert!(sw(&mut c, "null, true, true").contains(r#""show":false"#));
    let on = sw(&mut c, "{ remote: true }, true, true");
    assert!(on.contains(r#""show":true,"button":"Turn off""#) && on.contains("On. Administrators"), "{on}");
    let off = sw(&mut c, "{ remote: false }, true, true");
    assert!(off.contains(r#""button":"Turn on""#) && off.contains("only on the local network"), "{off}");
    assert!(sw(&mut c, "{ remote: true }, true, false").contains(r#""show":true,"button":"""#));
    let locked = sw(&mut c, "{ remote: false, locked: true }, true, true");
    assert!(locked.contains(r#""button":"""#) && locked.contains("page-on"), "{locked}");
}

/// D185: a page that came through an app has no sign-in form of its own.
#[test]
fn a_page_from_the_app_asks_for_the_app_again() {
    let mut c = page();
    for (cookies, want) in [
        (r#""tapkvm_from_app=1""#, "true"),
        (r#""a=b; tapkvm_from_app=1; c=d""#, "true"),
        (r#""x_tapkvm_from_app=1""#, "false"),
        (r#""tapkvm_from_app=11""#, "false"),
        (r#""""#, "false"),
    ] {
        assert_eq!(js(&mut c, &format!("fromApp({cookies})")), want, "{cookies}");
    }
}

/// D159: the remote access form. Off, it turns remote access on; on, the same
/// form replaces the token (a refreshed one from Cloudflare), so its button never
/// says "Turn on" while remote access is on. Without the helper, or on a CPU
/// cloudflared doesn't support, there is no form. The tunnel's log wraps inside
/// the card instead of widening the page.
#[test]
fn the_remote_access_form_follows_its_state() {
    let mut c = page();
    let form = |c: &mut _, r: &str| js(c, &format!("JSON.stringify(tunnelForm({r}))"));
    assert_eq!(
        form(&mut c, "{ enabled: false, helper: { available: true } }"),
        r#""{\"show\":true,\"button\":\"Turn on\",\"token\":\"The tunnel's token from Cloudflare\"}""#
    );
    assert_eq!(
        form(&mut c, "{ enabled: true, helper: { available: true, connected: true } }"),
        r#""{\"show\":true,\"button\":\"Replace token\",\"token\":\"A new token from Cloudflare, to replace the current one\"}""#
    );
    assert!(form(&mut c, "{ enabled: false, helper: { available: false } }").contains(r#"\"show\":false"#));
    assert!(form(&mut c, "{ enabled: true, helper: null }").contains(r#"\"show\":false"#));
    // The state. A token that is left while the setting is off (a reset, a restore) shows,
    // and "Turn remote access off" is there for it.
    for (r, want) in [
        ("{ enabled: false, helper: null }", "|root helper not running|false"),
        ("{ enabled: true, helper: null }", "|root helper not running|true"),
        ("{ enabled: false, helper: { available: false } }", "|not available on this CPU|false"),
        ("{ enabled: false, helper: { configured: false, running: false } }", "|off|false"),
        (
            "{ enabled: false, helper: { configured: true, running: true, connected: true } }",
            "warn|off, but the tunnel still has a token|true",
        ),
        // While a first "on" runs, the token is there before the setting: no left-over token.
        ("{ enabled: false, task: 7, helper: { configured: true, running: true, connected: false } }", "|turning on|false"),
        ("{ enabled: false, task: 7, helper: { configured: false, running: false } }", "|turning on|false"),
        ("{ enabled: false, task: null, helper: { configured: true } }", "warn|off, but the tunnel still has a token|true"),
        ("{ enabled: true, task: 7, helper: { configured: true, running: true, connected: true } }", "ok|connected|true"),
        ("{ enabled: true, helper: { configured: true, running: true, connected: true } }", "ok|connected|true"),
        // D270: a route from Cloudflare that is not from TapKVM comes before "connected".
        (
            "{ enabled: true, helper: { configured: true, running: true, connected: true, foreign_routes: ['ssh://localhost:22'] } }",
            "err|unknown route from Cloudflare|true",
        ),
        ("{ enabled: true, helper: { configured: true, running: true, connected: true, foreign_routes: [] } }", "ok|connected|true"),
        ("{ enabled: true, helper: { configured: true, running: true, connected: true, foreign_routes: null } }", "ok|connected|true"),
        ("{ enabled: true, helper: { configured: true, running: true, connected: false } }", "warn|connecting|true"),
        ("{ enabled: true, helper: { configured: true, running: true, connected: null } }", "|running|true"),
        ("{ enabled: true, helper: { configured: true, running: false, connected: false } }", "warn|not running|true"),
    ] {
        let got = js(&mut c, &format!("(() => {{ const s = tunnelState({r}); return [s.cls, s.text, s.off].join('|'); }})()"));
        assert_eq!(got, format!("{want:?}"), "{r}");
    }
}

/// D161: the bell's count, and how a task or alert reads: a running task shows
/// its step and progress, a finished one its result; an alert seen several times
/// says so. A followed button shows the task's step while it runs.
#[test]
fn the_bell_shows_tasks_and_alerts() {
    let mut c = page();
    assert_eq!(js(&mut c, r#"[bellCount(0), bellCount(3), bellCount(120)].join("|")"#), r#""|3|99+""#);
    let run = r#"{ kind: "task", state: "running", title: "Remote access: turning on", step: "Downloading cloudflared 2026.12.2", progress: 25, result: "", count: 1, actor: "admin", updated: 1000, created: 1000 }"#;
    assert_eq!(
        js(&mut c, &format!("JSON.stringify(noticeView({run}, 61000))")),
        r#""{\"state\":\"Running\",\"tone\":\"busy\",\"detail\":\"Downloading cloudflared 2026.12.2\",\"progress\":25,\"meta\":\"admin · 1 min ago\"}""#
    );
    let done = r#"{ kind: "task", state: "failed", title: "x", step: "", progress: null, result: "That is not a tunnel token", count: 1, actor: "admin", updated: 1000, created: 1000 }"#;
    assert_eq!(js(&mut c, &format!("noticeView({done}, 5000).detail")), r#""That is not a tunnel token""#);
    assert_eq!(js(&mut c, &format!("noticeView({done}, 5000).tone")), r#""bad""#);
    let alert = r#"{ kind: "alert", state: "warn", title: "Storage nearly full", step: "", progress: null, result: "", count: 3, actor: "", updated: 0, created: 0 }"#;
    assert_eq!(
        js(&mut c, &format!("JSON.stringify(noticeView({alert}, 7200000))")),
        r#""{\"state\":\"Warning\",\"tone\":\"warn\",\"detail\":\"\",\"progress\":null,\"meta\":\"3 times · 2 h ago\"}""#
    );
    assert_eq!(js(&mut c, &format!("taskButton({run}, \"Turn on\")")), r#""Downloading cloudflared 2026.12.2 (25%)""#);
    assert_eq!(js(&mut c, r#"taskButton({ state: "running", step: "", progress: null }, "Turn on")"#), r#""Turn on: working…""#);
}

/// D175: a control the page's state hides stays hidden when permissions are
/// marked again (the 2 s poll); a permission still hides a control the state shows.
#[test]
fn state_hidden_controls_stay_hidden_when_permissions_are_marked() {
    let mut c = page();
    assert_eq!(
        js(
            &mut c,
            r#"[visible("security.manage", false, ["security.manage"]), visible("security.manage", true, ["security.manage"]),
                visible("security.manage", true, []), visible("a|b", true, ["b"]), visible(undefined, true, []), visible("", false, [])]"#
        ),
        "[false,true,false,true,true,false]"
    );
}

/// The page says that the box does not answer after more than 10 s of silence and a
/// failed status request, not after an answer with an error.
#[test]
fn a_silent_box_is_said() {
    let mut c = page();
    assert_eq!(
        js(
            &mut c,
            "[boxSilent(true, 1000, 12000), boxSilent(true, 1000, 11000), boxSilent(false, 1000, 99000), boxSilent(undefined, 0, 99000)]"
        ),
        "[true,false,false,false]"
    );
}

/// After an update the page loads again, once, and only for another version.
#[test]
fn another_server_version_loads_the_page_again() {
    let mut c = page();
    assert_eq!(
        js(
            &mut c,
            r#"[versionChanged(undefined, "1.1.4"), versionChanged("1.1.4", "1.1.4"), versionChanged("1.1.4", "1.1.5"), versionChanged("1.1.4", undefined)]"#
        ),
        "[false,false,true,false]"
    );
}

/// Settings holds your own authenticator and sign-ins, so each account with the admin
/// page has the tab. The other tabs follow the permissions.
#[test]
fn every_account_has_the_settings_tab() {
    let mut c = page();
    for (group, want) in
        [(crate::perm::OPERATOR.id, r#"["dashboard","preview","system","logs","settings"]"#), (6, r#"["dashboard","clients","settings"]"#)]
    {
        let perms: Vec<&str> = crate::perm::builtin_perms(group).iter().map(|p| p.key()).collect();
        let perms = serde_json::to_string(&perms).unwrap();
        assert_eq!(js(&mut c, &format!("Object.keys(TAB_PERMS).filter((t) => tabShown(t, {perms}))")), want, "group {group}");
    }
    assert_eq!(js(&mut c, r#"[tabShown("toString", []), tabShown("none", [])]"#), "[false,false]");
}

/// D212: the list of capture card modes. A saved mode that the card does not have stays visible.
#[test]
fn capture_card_modes_in_the_list() {
    let mut c = page();
    assert_eq!(
        js(&mut c, "cardOptions({ mode: 'auto', modes: ['1920x1080@30', '1280x720@60'] })"),
        r#"[["auto","Automatic (recommended)"],["1920x1080@30","1920×1080, 30 Hz"],["1280x720@60","1280×720, 60 Hz"]]"#
    );
    assert_eq!(
        js(&mut c, "cardOptions({ mode: '1920x1080@60', modes: ['1280x720@60'] })"),
        r#"[["auto","Automatic (recommended)"],["1920x1080@60","1920×1080, 60 Hz (this card does not have it)"],["1280x720@60","1280×720, 60 Hz"]]"#
    );
}

/// The decoder is behind, so the preview leaves a frame out: every frame after it needs
/// that one, and a broken picture stayed until the next keyframe (before 1.6.0).
#[test]
fn after_a_frame_that_is_left_out_the_preview_waits_for_a_keyframe() {
    let mut c = page();
    js(
        &mut c,
        "globalThis.play = (frames) => { let st = {}, out = ''; for (const [key, queue, gen, restart] of frames) { st = frameGate(st, { key, queue, gen: gen ?? 1, restart }); out += st.decode ? 'D' : '-'; } return out; }",
    );
    let mut play = |frames: &str| js(&mut c, &format!("play([{frames}])"));
    assert_eq!(play("[false,0],[true,0],[false,0],[false,10]"), r#""-DDD""#, "starts with a keyframe");
    assert_eq!(play("[true,0],[false,11],[false,3],[false,0],[true,0],[false,0]"), r#""D---DD""#);
    assert_eq!(play("[true,0],[true,50],[false,0]"), r#""DDD""#, "a keyframe is never left out");
    assert_eq!(play("[true,0],[false,0,2],[false,0,2],[true,0,2],[false,0,2,true],[false,0,2],[true,0,2]"), r#""D--D--D""#, "a new video");
}

#[test]
fn the_browser_says_what_it_can_play() {
    let mut c = page();
    js(&mut c, "globalThis.info = (a, sw) => { const m = decoderInfo(a, sw); return [m.type, m.hardware, m.width, m.height, m.fps]; }");
    js(&mut c, "globalThis.yes = { supported: true, smooth: true, powerEfficient: true }");
    js(&mut c, "globalThis.hw = { hardware: true, any: true, media: yes }");
    let mut info = |a: &str| js(&mut c, &format!("info({a})"));
    let old = r#"["decoder_info",false,1920,1080,30]"#;
    assert_eq!(info("[hw, hw, hw, hw], false"), r#"["decoder_info",true,3840,2160,30]"#);
    assert_eq!(info("[{ ...hw, media: { supported: true, smooth: false } }, hw, hw, hw], false"), r#"["decoder_info",true,2560,1440,60]"#);
    assert_eq!(
        info("[{}, {}, {}, { hardware: false, any: true, media: yes }], false"),
        r#"["decoder_info",false,1920,1080,60]"#,
        "a fast processor"
    );
    // An old browser without mediaCapabilities: only hardware is a clear yes.
    assert_eq!(info("[{}, {}, {}, { hardware: true, any: true, media: null }], false"), r#"["decoder_info",true,1920,1080,60]"#);
    assert_eq!(info("[{}, {}, {}, { hardware: false, any: true, media: null }], false"), old);
    assert_eq!(info("[{ hardware: false, any: false, media: yes }], false"), old, "WebCodecs says no");
    for nothing in ["[], false", "[null, undefined], false", "[hw, hw, hw, hw], true", "[], true"] {
        assert_eq!(info(nothing), old, "{nothing}");
    }
    // The server's rule and the message agree, field by field.
    let m: tapkvm_proto::Control = serde_json::from_str(&js(&mut c, "decoderInfo([hw], false)")).unwrap();
    assert_eq!(m, tapkvm_proto::Control::DecoderInfo { decoder: "WebCodecs".into(), hardware: true, width: 3840, height: 2160, fps: 30 });
    // The size goes to the browser too: without it, 1080p30 and 4K get the same answer.
    let v = "{ codec: 'avc1.640033', width: 3840, height: 2160 }";
    assert_eq!(
        js(&mut c, &format!("decoderConfigs({v}, false).map((x) => [x.codec, x.codedWidth, x.codedHeight, x.hardwareAcceleration])")),
        r#"[["avc1.640033",3840,2160,"prefer-hardware"],["avc1.640033",3840,2160,"no-preference"]]"#
    );
    assert_eq!(js(&mut c, &format!("decoderConfigs({v}, true).map((x) => x.hardwareAcceleration)")), r#"["prefer-software"]"#);
    // The apps take a stream without colour data as BT.601. A browser guesses BT.709 for HD, so
    // the preview tells it. Data in the stream itself wins over this.
    for software in [false, true] {
        assert_eq!(
            js(&mut c, &format!("decoderConfigs({v}, {software})[0].colorSpace")),
            r#"{"primaries":"smpte170m","transfer":"smpte170m","matrix":"smpte170m","fullRange":false}"#
        );
    }
}

#[test]
fn the_video_settings_say_what_is_possible() {
    let mut c = page();
    let mut text = |e: &str| js(&mut c, e);
    assert_eq!(text("decoderText(null)"), r#""not known: at most 1080p at 30""#);
    assert_eq!(
        text("decoderText({ name: 'VAAPI', hardware: true, width: 3840, height: 2160, fps: 30 })"),
        r#""3840×2160 at 30, hardware (VAAPI)""#
    );
    assert_eq!(text("decoderText({ name: '', hardware: false, width: 0, height: 8192, fps: 240 })"), r#""at most 1080p at 30, software""#);
    assert_eq!(
        text("maxModeOptions({ on_request: { p1080: 60, p1440: 0, p2160: 0 } }).map(([v, t]) => v + (t.includes('cannot') ? '-' : '+'))"),
        r#"["auto+","1080p30+","1080p60+","1440p60-","2160p30-"]"#
    );
    assert_eq!(text("maxModeOptions(undefined).length"), "5");
    let choices = "encoder_choices: [{ value: 'nvh264enc', label: 'NVENC' }, { value: 'x264enc', label: 'x264enc' }]";
    assert_eq!(
        text(&format!("encoderOptions({{ encoder_mode: 'auto', {choices} }}).map((o) => o[1])")),
        r#"["Automatic (recommended)","Software only (processor)","NVENC (nvh264enc)","x264enc"]"#
    );
    assert_eq!(
        text(&format!("encoderOptions({{ encoder_mode: '', encoder_config: 'va', {choices} }})[0]")),
        r#"["","As in the config file (va)"]"#
    );
    assert_eq!(
        text(&format!("encoderOptions({{ encoder_mode: 'qsvh264enc', {choices} }}).at(-1)")),
        r#"["qsvh264enc","qsvh264enc (does not work now)"]"#
    );
    assert_eq!(
        text(&format!("encoderOptions({{ encoder_mode: 'qsvh264enc', encoder_testing: true, {choices} }}).at(-1)")),
        r#"["qsvh264enc","qsvh264enc (TapKVM tests it now)"]"#
    );
    let ladder = "[{ width: 2560, height: 1440, fps: 60, bitrate_kbps: 18000 }]";
    assert_eq!(
        text(&format!("budgetText({ladder}, 16000)")),
        r#""The best level, 2560×1440 at 60, needs 21200 kbit/s for each viewer. The saved budget is too low for it, so viewers get a lower level.""#
    );
    assert!(text(&format!("budgetText({ladder}, 21200)")).contains("enough for 1 viewer."));
    assert!(text(&format!("budgetText({ladder}, 200000)")).contains("enough for 9 viewers."));
    assert_eq!(text("budgetText([], 16000)"), r#""""#);
    assert_eq!(text("[levelNote({ held: null }, {}), levelNote({ held: 'viewer' }, { slow: 'slow' })]"), r#"[null,"slow"]"#);
    assert!(text("levelNote({ held: 'viewer', held_s: 5 }, {})").contains("A viewer cannot play"));
    for (s, time) in [(1, "1 second."), (59, "59 seconds."), (60, "1 minute."), (61, "2 minutes."), (600, "10 minutes.")] {
        let note = text(&format!("levelNote({{ held: 'wait', held_s: {s} }}, {{}})"));
        assert!(note.contains("ended the best level a short time ago") && note.ends_with(&format!("in {time}\"")), "{note}");
    }
    assert!(text("levelNote({ held: 'rest', held_s: 0 }, {})").contains("Nobody watches the best level"));
}

/// Who gets which stream, and what the second stream does now.
#[test]
fn the_second_stream_in_words() {
    let mut c = page();
    let mut text = |e: &str| js(&mut c, e);
    for (v, want) in [
        ("{ stream: 'main' }", "main"),
        ("{ stream: 'light', stream_reason: 'decoder' }", "light (cannot play the main one)"),
        ("{ stream: 'light', stream_reason: 'silent' }", "light (did not say what it can play)"),
        ("{ stream: 'light', stream_reason: 'slow' }", "light (slow connection)"),
        ("{ stream: 'light', stream_reason: null }", "light"),
        ("{ stream: 'light', stream_reason: 'constructor' }", "light"),
        ("{ stream: 'main', stream_reason: 'slow' }", "main"),
        ("{}", "main"),
    ] {
        assert_eq!(text(&format!("streamText({v})")), format!("{want:?}"), "{v}");
    }
    let on = "{ light: [1280, 720, 30, 2000], light_fps: 29.6, second_ready: true }";
    assert_eq!(text(&format!("secondText({on})")), r#""1280×720 at 30, 2.0 Mbps""#);
    assert_eq!(text("secondText({ second_ready: true })"), r#""ready, starts when a viewer needs it""#);
    assert_eq!(text("secondText({ second_ready: false, second_note: 'no room' })"), r#""not possible: no room""#);
    assert_eq!(text("[secondText({ second_ready: false }), secondText(undefined)]"), "[null,null]", "off, or an older server");
}

// ------------------------------------------------------------------ system updates (D197)

/// The page as it is while an answer of `GET /api/jobs/system_updates` is shown.
const SU: &str = r#"var SU = { job: { schedule: "monthly" }, day: "first-sunday", from: "03:00", to: "05:00",
    when: "the first Sunday of the month, 03:00 to 05:00", next: 99, clock_trusted: true, refused: null,
    helper: { pm: "apt", running: false, run: { id: 5, status: "done", step: "finish", message: "2 packages updated", notes: [],
      changes: [{ name: "openssl", old: "3.5.1", new: "3.5.2" }, { name: "new", new: "1" }, { name: "gone", old: "2" }] } },
    restart: { mode: "ask", countdown: null, pending: null, checked: null } };
  var W = { run: 5, reason: "a new kernel is installed", automatic: false, after: null, postpones_left: 3, blocked: null, requested: false };
  var su = (o) => ({ ...SU, ...o }); var T = (t) => "t" + t;
  var wait = (p, r) => su({ restart: { ...SU.restart, ...r, pending: { ...W, ...p } } });"#;

fn su_page() -> Context {
    let mut c = page();
    c.eval(Source::from_bytes(SU)).unwrap();
    c
}

#[test]
fn the_day_of_the_system_updates_fits_the_form() {
    let mut c = su_page();
    assert_eq!(js(&mut c, r#"suDay("last-friday")"#), r#"{"nth":"last","weekday":"friday","date":1}"#);
    assert_eq!(js(&mut c, r#"suDay("15")"#), r#"{"nth":"date","weekday":"sunday","date":15}"#);
    for d in ["first-sunday", "fourth-monday", "1", "31"] {
        assert_eq!(js(&mut c, &format!("suDayKey(suDay('{d}'))")), format!("\"{d}\""));
        assert!(crate::os_updates::window::Day::parse(d).is_some());
    }
}

#[test]
fn the_system_updates_card_says_how_it_stands() {
    let mut c = su_page();
    let mut t = |e: &str| js(&mut c, e);
    assert_eq!(t("suChip(SU)"), r#"["monthly","ok"]"#);
    assert_eq!(t("suChip(su({ job: { schedule: 'off' } }))"), r#"["off",""]"#);
    assert_eq!(t("suChip(wait({}))"), r#"["restart needed","warn"]"#);
    assert_eq!(t("suChip(su({ helper: { unsupported: 'no package manager' } }))"), r#"["not available",""]"#);
    assert_eq!(t("suChip(su({ helper: { error: 'no answer' } }))"), r#"["unknown","warn"]"#);
    assert_eq!(t("suChip(su({ helper: { running: true, run: { step: 'install' } } }))"), r#"["running…",""]"#);
    assert_eq!(t("suChip(su({ helper: { running: false, run: { status: 'failed' } } }))"), r#"["last run failed","err"]"#);
    let rows = t("suRows(SU, T)");
    assert!(rows.contains("t99") && rows.contains("t5: done. 2 packages updated"), "{rows}");
    assert!(t("suRows(su({ helper: { running: true, run: { step: 'install' } } }), T)").contains("installing the updates"));
    assert!(t("suRows(su({ refused: { at: 7, text: 'a recording runs' } }), T)").contains("t7: a recording runs"));
    assert!(!t("suRows(su({ job: { schedule: 'off' }, next: null }), T)").contains("\"Next\",\"t"));
    // Without an answer of the helper, the card says only what the server recorded.
    let r = t("suRows(su({ helper: { error: 'no answer' } }), T)");
    assert!(!r.contains("never") && r.contains("no answer"), "{r}");
    let r = t("suRows(su({ helper: { error: 'no answer' }, job: { schedule: 'monthly', last: 6, result: '2 packages updated' } }), T)");
    assert!(r.contains(r#"["Last run","t6: 2 packages updated"]"#), "{r}");
    assert!(t("suRows(su({ helper: { running: false } }), T)").contains(r#"["Last run","never"]"#));
    // The page and the program use the same words for a step.
    for s in ["start", "lock", "repair", "lists", "install", "autoremove", "clean", "finish"] {
        let step: crate::system_updates::Step = serde_json::from_value(serde_json::json!(s)).unwrap();
        assert_eq!(t(&format!("SU_STEPS.{s}")), format!("\"{}\"", step.text()));
    }
}

#[test]
fn a_waiting_restart_offers_now_and_later() {
    let mut c = su_page();
    let mut t = |e: &str| js(&mut c, e);
    assert_eq!(t("suWaiting(SU, T)"), "null");
    let w = t("suWaiting(wait({}), T)");
    assert!(w.contains("a new kernel is installed") && w.contains(r#""now":true,"later":true"#), "{w}");
    let w = t("suWaiting(wait({ after: 50, blocked: 'postponed by anna' }), T)");
    assert!(w.contains("Postponed to t50") && w.contains(r#""later":false"#) && !w.contains("by anna"), "{w}");
    let w = t("suWaiting(wait({ automatic: true, blocked: 'anna watches' }, { mode: 'needed' }), T)");
    assert!(w.contains("In the window, the device restarts by itself") && w.contains("anna watches"), "{w}");
    assert!(t("suWaiting(wait({}, { countdown: 125 }), T)").contains("in 2:05"));
    let w = t("suWaiting(wait({}, { mode: 'never' }), T)");
    assert!(w.contains(r#""now":true,"later":false"#), "nothing to postpone: {w}");
    let w = t("suWaiting(wait({ requested: true }), T)");
    assert!(w.contains(r#""now":false,"later":false"#), "{w}");
}

#[test]
fn the_restart_banner_counts_down_and_offers_an_hour() {
    let mut c = su_page();
    let mut t = |e: &str| js(&mut c, e);
    assert_eq!(t("restartNote(null)"), "null");
    assert_eq!(t("restartNote({ reason: 'x', can_postpone: false })"), "null", "called off");
    let n = t("restartNote({ seconds: 299, reason: 'a new kernel is installed', can_postpone: true })");
    assert!(n.contains("4:59") && n.contains("a new kernel is installed") && n.contains(r#""hour":true"#), "{n}");
    assert!(t("restartNote({ seconds: 0, reason: 'x', can_postpone: false })").contains("0:00"));
}
