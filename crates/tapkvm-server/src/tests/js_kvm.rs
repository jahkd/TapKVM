//! The adapter's part of Settings → Remote control in app.js, run against a
//! small stand-in for the page (D201).

use super::consistency::js_fn_body;
use super::js::{js, page};
use boa_engine::{Context, Source};

const APP_JS: &str = include_str!("../../web/app.js");

const STAND_IN: &str = r##"
var els = {}, timers = [], asked = [], answers = [], handlers = {};
var form = { adapter: { value: "bridge" }, serial_port: { value: "", options: [] }, serial_baud: {}, querySelectorAll: () => [] };
var $ = (s) => s === "#kvm-form" ? form : els[s] ||= { textContent: "", innerHTML: "", disabled: false, hidden: false, classList: { toggle(c, on) { els[s][c] = on; } } };
var on = (s, ev, fn) => { handlers[s + " " + ev] = fn; };
var guard = (fn) => fn;
var BACKGROUND = { background: true };
var api = async (p, o) => { asked.push((o && o.background ? "background " : "") + p); const a = answers.shift(); if (!a) throw Object.assign(new Error("login required"), { status: 401 }); if (a === "gone") throw new Error("no connection"); return a; };
var post = api;
var setTimeout = (fn) => timers.push(fn), clearTimeout = (id) => { if (id) timers[id - 1] = null; };
var fire = () => { const t = timers.filter(Boolean); timers = timers.map(() => null); t.forEach((f) => f()); return t.length; };
var shown = () => els["#kvm-test-result"].innerHTML;
var status = () => els["#kvm-card-status"].innerHTML;
"##;

fn kvm_page() -> Context {
    let mut c = page();
    let from = APP_JS.find("let kvmAdapters = [],").unwrap();
    let to = APP_JS.find("/** The KVM form as the API takes it").unwrap();
    let status = format!("function kvmShowStatus(r) {}", js_fn_body(APP_JS, "kvmShowStatus"));
    for part in [STAND_IN, &APP_JS[from..to], &status] {
        c.eval(Source::from_bytes(part)).unwrap_or_else(|e| panic!("{e}"));
    }
    c
}

/// One-way wiring is a plain note, an adapter that answers is shown as found,
/// and a real fault keeps its warning.
#[test]
fn an_adapter_without_an_answer_is_a_note_and_not_a_warning() {
    let mut c = kvm_page();
    js(&mut c, r#"(kvmShowInfo({ ok: false, silent: true, note: "No answer <b>." }), 0)"#);
    let t = js(&mut c, "shown()");
    assert!(t.contains("No answer &lt;b&gt;.") && !t.contains("warn"), "{t}");
    js(
        &mut c,
        r#"(kvmShowStatus({ enabled: true, available: true, note: "not confirmed", help: "Two wires.", unconfirmed: true, adapter_info: { silent: true } }), 0)"#,
    );
    let t = js(&mut c, "status()");
    assert!(t.contains("ready") && t.contains("not confirmed") && !t.contains("warn"), "{t}");
    assert_eq!(js(&mut c, r##"els["#kvm-help"].textContent"##), r#""Two wires.""#);

    js(&mut c, r#"(kvmShowInfo({ ok: true, description: "TapKVM HID bridge", usb_connected: true }), 0)"#);
    let t = js(&mut c, "shown()");
    assert!(t.contains("chip ok") && t.contains("TapKVM HID bridge"), "{t}");
    js(&mut c, r#"(kvmShowInfo({ ok: false, error: "port broken" }), 0)"#);
    assert!(js(&mut c, "shown()").contains("chip warn"));
    js(
        &mut c,
        r#"(kvmShowStatus({ enabled: true, available: true, note: "port broken", unconfirmed: false, adapter_info: { silent: true } }), 0)"#,
    );
    assert!(js(&mut c, "status()").contains("chip warn"));
}

/// "Busy" goes away by itself: the page asks again, and stops when it has the
/// answer, when the session ends, or after half a minute.
#[test]
fn a_busy_adapter_is_asked_again() {
    let mut c = kvm_page();
    let busy = r#"{ enabled: true, available: true, adapter_info: { ok: false, busy: true, error: "busy" } }"#;
    js(
        &mut c,
        &format!(
            r#"(answers = [{busy}, "gone", {{ enabled: true, available: true, adapter_info: {{ ok: false, silent: true, note: "No answer." }} }}], kvmShowInfo({busy}.adapter_info), 0)"#
        ),
    );
    assert!(js(&mut c, "shown()").contains("busy"));
    for left in [1, 1, 0] {
        assert_eq!(js(&mut c, "fire()"), "1");
        c.run_jobs().unwrap();
        assert_eq!(js(&mut c, "timers.filter(Boolean).length"), left.to_string());
    }
    let t = js(&mut c, "shown()");
    assert!(t.contains("No answer.") && !t.contains("busy"), "{t}");
    assert_eq!(
        js(&mut c, "asked"),
        r#"["background /api/kvm","background /api/kvm","background /api/kvm"]"#,
        "an unattended page still signs out"
    );
    // Signed out: no more questions.
    js(&mut c, &format!("(kvmShowInfo({busy}.adapter_info), fire())"));
    c.run_jobs().unwrap();
    assert_eq!(js(&mut c, "timers.filter(Boolean).length"), "0");
    // Busy for ever: it gives up.
    js(&mut c, &format!("(answers = Array(40).fill({busy}), asked = [], kvmShowInfo({busy}.adapter_info), 0)"));
    for _ in 0..40 {
        js(&mut c, "fire()");
        c.run_jobs().unwrap();
    }
    assert_eq!(js(&mut c, "asked.length"), "15");
}

/// "This port cannot act as a keyboard" is about the board's own USB port: with
/// an external adapter chosen, it has nothing to say.
#[test]
fn the_note_about_the_own_usb_port_goes_with_an_adapter() {
    let mut c = kvm_page();
    js(&mut c, r#"(kvmAdapters = [{ id: "gadget", serial: false }, { id: "bridge", serial: true, default_baud: 115200 }], 0)"#);
    for (adapter, hidden) in [("bridge", "true"), ("gadget", "false")] {
        js(&mut c, &format!(r##"(form.adapter.value = "{adapter}", handlers["#kvm-form [name=adapter] change"](), 0)"##));
        assert_eq!(js(&mut c, r##"$("#kvm-usb-cap").hidden"##), hidden, "{adapter}");
    }
}

/// The USB port of the Arduino itself: a warning with the right port, before
/// anything is saved. It goes when another port or kind of adapter is chosen.
#[test]
fn the_wrong_port_is_named_when_it_is_chosen() {
    let mut c = kvm_page();
    js(&mut c, r#"(kvmBoardUsb = ["/dev/ttyACM0"], form.serial_port.options = [{ value: "/dev/serial0" }, { value: "/dev/ttyACM0" }], 0)"#);
    let mut say = |port: &str, adapter: &str| {
        js(
            &mut c,
            &format!(
                r##"(form.serial_port.value = "{port}", form.adapter.value = "{adapter}", handlers['#kvm-form [name=serial_port] change'](), 0)"##
            ),
        );
        js(&mut c, r##"els["#kvm-port-warning"].textContent"##)
    };
    let w = say("/dev/ttyACM0", "bridge");
    assert!(w.contains("RX pin") && w.contains("Select /dev/serial0."), "{w}");
    assert_eq!(say("/dev/serial0", "bridge"), r#""""#);
    assert_eq!(say("/dev/ttyACM0", "ch9329"), r#""""#);
}
