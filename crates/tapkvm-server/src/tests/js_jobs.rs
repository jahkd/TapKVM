//! System → Jobs in app.js, run against a small stand-in for the page (js.rs
//! runs pure.js alone): the follow-up of a run, the form, the log.

use super::js::{js, page};
use boa_engine::{Context, Source};

/// The page: elements by selector, answers by address, timers that the test fires.
const STAND_IN: &str = r##"
var state = { tab: "system", perms: [], devBuild: false }, log = [], timers = [], handlers = {}, els = {}, answers = {};
var active = null;
function el(sel) {
  const e = { sel, value: "", textContent: "", innerHTML: "", disabled: false, open: false, dataset: {}, files: [],
    classList: { toggle() {}, add() {}, remove() {} }, querySelector: () => null };
  if (sel === "#jb-table") {
    // A table as rows of HTML text. `held`: a person uses this row.
    e.rows = []; e.writes = 0;
    const row = (html) => ({ html, held: false, querySelector() { return this.held ? {} : null; },
      set outerHTML(h) { e.rows[e.rows.indexOf(this)] = row(h); e.writes++; } });
    Object.defineProperty(e, "innerHTML", { set(h) { e.whole = (e.whole || 0) + 1; e.rows = h.split(/(?=<tr>)/).map(row); } });
  }
  return e;
}
var $ = (sel) => els[sel] ||= el(sel);
var $$ = () => [];
var on = (sel, ev, fn) => { handlers[sel + " " + ev] = fn; };
var bindForm = (sel, fn) => { handlers[sel + " submit"] = fn; };
var guard = (fn) => async (...a) => { try { await fn(...a); } catch (e) { log.push("toast " + e.message); } };
var BACKGROUND = { background: true }, RISK = {};
var api = async (path, o) => {
  log.push((o && o.background ? "background " : "") + path);
  const a = answers[path];
  if (a instanceof Error) throw a;
  return JSON.parse(JSON.stringify(a));
};
var post = async (path, body) => { log.push("post " + path); return { task: 1 }; };
var followTask = () => new Promise(() => {});
var confirmDialog = async () => true;
var toast = () => {}, applyPerms = () => {}, can = () => true;
var fmtTime = (t) => "t" + t;
var chip = (e, text) => { e.textContent = text; }, showIf = () => {};
var kv = (e, rows) => { e.rows = rows; };
var setTimeout = (fn, ms) => { timers.push({ fn, ms, id: timers.length + 1 }); return timers.length; };
var clearTimeout = (id) => { if (id && timers[id - 1]) timers[id - 1].off = true; };
var due = () => timers.filter((t) => !t.off);
var fire = () => { const t = due(); t.forEach((x) => { x.off = true; }); t.forEach((x) => x.fn()); return t.length; };
var fault = (message, status) => Object.assign(new Error(message), { status });
var JOB = (id, o) => ({ id, title: id, what: "", choices: ["off", "daily"], schedule: "off", set_perm: "x", run_perm: "x", can_run: true, running: false, last: null, next: null, history: [], ...o });
var CARD = "/api/jobs/system_updates", LOG = CARD + "/log";
var card = (helper, o) => ({ job: { schedule: "off" }, day: "first-sunday", from: "03:00", to: "05:00", when: "", next: null, refused: null,
  helper, restart: { mode: "ask", countdown: null, pending: null, checked: null }, ...o });
var run = (id, status) => ({ id, status, step: "install", message: "", notes: [], changes: [] });
0"##;

fn jobs_page() -> Context {
    let mut c = page();
    let app = include_str!("../../web/app.js");
    let from = app.find("let jbPoll = null;").unwrap();
    let to = app.find("/** The countdown of the restart, on every page. */").unwrap();
    for part in [STAND_IN, &app[from..to]] {
        c.eval(Source::from_bytes(part)).unwrap_or_else(|e| panic!("{e}"));
    }
    c
}

/// Run `expr`, let everything that waits on an answer go on, and say what was asked.
fn go(c: &mut Context, expr: &str) -> String {
    js(c, &format!("(log.length = 0, ({expr}), 0)"));
    c.run_jobs().unwrap();
    js(c, "log")
}

/// The system updates run for hours: the table is not built again under an open
/// list, and an unattended page still signs out.
#[test]
fn a_long_run_leaves_the_jobs_table_alone() {
    let mut c = jobs_page();
    js(&mut c, r#"answers["/api/jobs"] = { clock_trusted: true, jobs: [JOB("a"), JOB("b"), JOB("system_updates", { running: true })] }"#);
    assert_eq!(go(&mut c, "loadJobs()"), r#"["/api/jobs"]"#);
    assert_eq!(js(&mut c, "[$('#jb-table').rows.length, $('#jb-table').whole]"), "[4,1]");
    assert_eq!(js(&mut c, "due().map((t) => t.ms)"), "[10000]", "slower than for a job of some seconds");
    assert_eq!(go(&mut c, "fire()"), r#"["background /api/jobs"]"#);
    assert_eq!(js(&mut c, "[$('#jb-table').whole, $('#jb-table').writes]"), "[1,0]", "nothing changed: nothing is written");
    // A person has a list of row b open while a and b change, and the run ends.
    js(
        &mut c,
        r#"($('#jb-table').rows[2].held = true,
            answers["/api/jobs"].jobs = [JOB("a", { last: 5 }), JOB("b", { last: 6 }), JOB("system_updates", { last: 7 })], 0)"#,
    );
    go(&mut c, "fire()");
    assert_eq!(js(&mut c, "$('#jb-table').rows.map((r) => /t[567]/.test(r.html))"), "[false,true,false,true]", "row b waits");
    assert_eq!(js(&mut c, "due().length"), "1", "and is looked at again");
    js(&mut c, r#"($('#jb-table').rows[2].held = false, 0)"#);
    go(&mut c, "fire()");
    assert_eq!(js(&mut c, "[$('#jb-table').rows[2].html.includes('t6'), $('#jb-table').whole, due().length]"), "[true,1,0]");
    // A short job is followed as before.
    js(&mut c, r#"(answers["/api/jobs"].jobs[0].running = true, 0)"#);
    go(&mut c, "loadJobs()");
    assert_eq!(js(&mut c, "due().map((t) => t.ms)"), "[2500]");
}

/// An answer that does not come (TapKVM restarts, the helper is busy) does not
/// end the follow-up of a run.
#[test]
fn a_failed_look_at_a_run_is_tried_again() {
    let mut c = jobs_page();
    js(&mut c, "(answers[CARD] = card({ running: true, run: run(5) }), 0)");
    go(&mut c, "loadSysUpdates()");
    assert_eq!(js(&mut c, "[$('#su-run').disabled, due().length]"), "[true,1]");
    // The helper does not answer: the state is unknown, so no Run now.
    js(&mut c, "(answers[CARD] = card({ error: 'the system helper did not answer' }), 0)");
    go(&mut c, "fire()");
    assert_eq!(js(&mut c, "[$('#su-run').disabled, due().length]"), "[true,1]");
    // TapKVM does not answer: quiet, and again.
    for e in ["fault('Failed to fetch')", "fault('unavailable', 503)"] {
        js(&mut c, &format!("(answers[CARD] = {e}, 0)"));
        assert_eq!(go(&mut c, "fire()"), r#"["background /api/jobs/system_updates"]"#, "no message each time");
        assert_eq!(js(&mut c, "[$('#su-chip').textContent, due().length]"), r#"["no answer",1]"#);
    }
    js(&mut c, "(answers[CARD] = card({ running: false, run: run(5, 'done') }), 0)");
    go(&mut c, "fire()");
    assert_eq!(js(&mut c, "[$('#su-run').disabled, due().length]"), "[false,0]");
    // Signed out, or the right is gone: the end.
    js(&mut c, "(answers[CARD] = card({ running: true, run: run(6) }), 0)");
    go(&mut c, "loadSysUpdates()");
    js(&mut c, "(answers[CARD] = fault('forbidden', 403), 0)");
    assert!(go(&mut c, "fire()").contains("toast forbidden"));
    assert_eq!(js(&mut c, "due().length"), "0");
    // The table follows in the same way.
    js(&mut c, r#"(answers["/api/jobs"] = { clock_trusted: true, jobs: [JOB("system_updates", { running: true })] }, 0)"#);
    go(&mut c, "loadJobs()");
    js(&mut c, r#"(answers["/api/jobs"] = fault("Failed to fetch"), 0)"#);
    assert_eq!(go(&mut c, "fire()"), r#"["background /api/jobs"]"#);
    assert_eq!(js(&mut c, "due().length"), "1");
}

#[test]
fn the_package_list_says_why_it_is_empty() {
    let mut c = jobs_page();
    let mut note = |helper: &str| {
        js(&mut c, &format!("(answers[CARD] = card({helper}), 0)"));
        go(&mut c, "loadSysUpdates()");
        js(&mut c, "$('#su-changes').dataset.empty")
    };
    assert!(note("{ error: 'no answer' }").contains("Not known"));
    assert!(note("{ running: false }").contains("No run yet"));
    assert!(note("{ running: true, run: run(5) }").contains("so far"));
    assert!(note("{ running: false, run: run(5, 'done') }").contains("The last run changed no packages"));
}

/// Before the first run there is no log, and that is no fault.
#[test]
fn the_log_before_the_first_run_says_so() {
    let mut c = jobs_page();
    js(&mut c, "(answers[CARD] = card({ running: false }), answers[LOG] = fault('no system updates have run yet', 400), 0)");
    go(&mut c, "loadSysUpdates()");
    js(&mut c, "($('#su-log-box').open = true, 0)");
    assert_eq!(go(&mut c, "handlers['#su-log-box toggle']()"), "[]");
    assert_eq!(js(&mut c, "$('#su-log').textContent"), r#""No log yet.""#);
}

/// An open log is read again when a run starts and when it ends, and only then.
#[test]
fn an_open_log_follows_the_runs() {
    let mut c = jobs_page();
    let shown = |c: &mut Context, helper: &str, id: u32| {
        js(
            c,
            &format!(
                "(answers[CARD] = card({helper}), answers[LOG] = {{ id: {id}, lines: ['log of {id}'], truncated: false, runs: [{id}] }}, 0)"
            ),
        );
    };
    shown(&mut c, "{ running: false, run: run(5, 'done') }", 5);
    go(&mut c, "loadSysUpdates()");
    js(&mut c, "($('#su-log-box').open = true, 0)");
    go(&mut c, "handlers['#su-log-box toggle']()");
    assert_eq!(js(&mut c, "$('#su-log').textContent"), r#""log of 5""#);
    shown(&mut c, "{ running: true, run: run(6) }", 6);
    let both = r#"["background /api/jobs/system_updates","background /api/jobs/system_updates/log"]"#;
    assert_eq!(go(&mut c, "loadSysUpdates(true)"), both);
    assert_eq!(js(&mut c, "$('#su-log').textContent"), r#""log of 6""#);
    assert_eq!(go(&mut c, "fire()"), r#"["background /api/jobs/system_updates"]"#, "nothing new");
    shown(&mut c, "{ running: false, run: run(6, 'failed') }", 6);
    assert_eq!(go(&mut c, "fire()"), both, "the end");
    // Closed: not read.
    js(&mut c, "($('#su-log-box').open = false, 0)");
    shown(&mut c, "{ running: true, run: run(7) }", 7);
    assert_eq!(go(&mut c, "loadSysUpdates(true)"), r#"["background /api/jobs/system_updates"]"#);
}

/// What a person typed in the form stays until it is saved.
#[test]
fn unsaved_entries_of_the_schedule_stay() {
    let mut c = jobs_page();
    js(&mut c, r#"(answers[CARD] = card({ running: false }), answers["/api/jobs"] = { clock_trusted: true, jobs: [] }, 0)"#);
    go(&mut c, "loadSysUpdates()");
    assert_eq!(js(&mut c, "$('#su-from').value"), r#""03:00""#);
    js(&mut c, "($('#su-from').value = '01:30', handlers['#su-form input']?.(), 0)");
    go(&mut c, "handlers['#jb-refresh click']()");
    go(&mut c, "loadSysUpdates(true)");
    assert_eq!(js(&mut c, "$('#su-from').value"), r#""01:30""#);
    js(&mut c, "(answers[CARD].from = '01:30', 0)");
    go(&mut c, "handlers['#su-form submit']()");
    js(&mut c, "(answers[CARD].from = '02:00', 0)");
    go(&mut c, "handlers['#jb-refresh click']()");
    assert_eq!(js(&mut c, "$('#su-from').value"), r#""02:00""#, "saved: the stored values again");
}

/// The button in the table starts its job, and the two dangerous ones ask first.
#[test]
fn run_now_in_the_table_starts_the_job() {
    let mut c = jobs_page();
    js(
        &mut c,
        r##"(answers[CARD] = card({ running: false }),
        answers["/api/jobs"] = { clock_trusted: true, jobs: [JOB("clock"), JOB("system_updates"), JOB("restart", { reboot: true })] },
        buttons = ["clock", "system_updates", "restart"].map((id) => ({ dataset: { jbrun: id }, addEventListener(ev, fn) { this.click = fn; } })),
        $$ = (sel) => sel === "[data-jbrun]" ? buttons : [],
        RISK.request = post, asked = 0, answer = true, confirmDialog = async () => { asked++; return answer; }, 0)"##,
    );
    go(&mut c, "loadJobs()");
    for (i, id, asks) in [(0, "clock", 0), (1, "system_updates", 1), (2, "restart", 1)] {
        js(&mut c, "(asked = 0, answer = true, 0)");
        let log = go(&mut c, &format!("buttons[{i}].click()"));
        assert!(log.contains(&format!("post /api/jobs/{id}/run")), "{id}: {log}");
        assert!(!log.contains("toast "), "{id}: {log}");
        assert_eq!(js(&mut c, "asked"), asks.to_string(), "{id}");
    }
    js(&mut c, "(answer = false, 0)");
    for i in [1, 2] {
        assert_eq!(go(&mut c, &format!("buttons[{i}].click()")), "[]", "a refusal starts nothing");
    }
}

/// A card that could not load must not store its empty fields.
#[test]
fn the_update_source_is_locked_until_it_is_loaded() {
    let html = include_str!("../../web/index.html");
    for id in ["upd-gh-repo", "upd-gh-auto", "upd-gh-save"] {
        let at = html.find(&format!("id=\"{id}\"")).unwrap();
        let tag = &html[html[..at].rfind('<').unwrap()..at + html[at..].find('>').unwrap()];
        assert!(tag.ends_with(" disabled") && !tag.contains(" checked"), "{tag}");
    }
    let show = super::consistency::js_fn_body(include_str!("../../web/app.js"), "ghShow");
    assert!(show.contains(r##"$$("#upd-gh-repo, #upd-gh-auto, #upd-gh-save").forEach((e) => { e.disabled = false; })"##), "{show}");
}
