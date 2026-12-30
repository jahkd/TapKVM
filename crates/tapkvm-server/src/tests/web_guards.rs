//! Class-wide guards for the admin page (portal audit, section 14 of the
//! 1.0.14 work): one implementation each, covering every page.
//!
//! * [`html_templates_escape_what_they_insert`] (GA1/GB2/GC1): text put into
//!   the page as HTML passes through `esc()` or a formatter.
//! * [`timers_are_named_and_cleared`] (GA3/GB3/GC4): no stray intervals and
//!   no self-rescheduling poll without a handle that is cleared first.
//! * [`destructive_actions_ask_first`] (GB4): deleting, removing, rolling
//!   back, rebooting, resetting a password, disabling a user and new recovery
//!   codes all go through the page's own confirm dialog.
//! * [`elevated_downloads_unlock_first`] (GB1, P-C1): a download of a route
//!   that needs elevation asks for the code before the browser navigates.
//! * [`static_handlers_are_added_once`] (GC2): no handler on an element of
//!   index.html is added inside a load or render function.
//! * [`row_builders_escape_what_they_insert`] (GC3): the pure.js row
//!   builders pass the HTML rule, so their result may go into the page.
//! * [`controls_carry_the_permission_their_route_needs`] (GA4/GC7 static
//!   half): every entry of pure.js `ACTION_PERMS` names a control that exists
//!   and is marked with that permission; perms.rs runs the role matrix.
//!
//! The allowlists hold today's known exceptions, each with a reason. An
//! entry that no longer matches anything fails the test, so they only shrink.

const APP_JS: &str = include_str!("../../web/app.js");
const PREVIEW_JS: &str = include_str!("../../web/preview.js");
const SETUP_JS: &str = include_str!("../../web/setup.js");
const PURE_JS: &str = include_str!("../../web/pure.js");
const UI_JS: &str = include_str!("../../web/ui.js");
const INDEX_HTML: &str = include_str!("../../web/index.html");

const FILES: &[(&str, &str)] =
    &[("app.js", APP_JS), ("preview.js", PREVIEW_JS), ("setup.js", SETUP_JS), ("pure.js", PURE_JS), ("ui.js", UI_JS)];

// ------------------------------------------------------------ JS scanning

/// The end (exclusive) of the bracket, string or template that opens at `i`.
fn skip(s: &[u8], i: usize) -> usize {
    let close = match s[i] {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'"' | b'\'' => {
            let q = s[i];
            let mut j = i + 1;
            while j < s.len() && s[j] != q {
                if s[j] == b'\\' {
                    j += 1;
                }
                j += 1;
            }
            return (j + 1).min(s.len());
        }
        b'`' => return template_end(s, i),
        _ => return i + 1,
    };
    let mut j = i + 1;
    while j < s.len() && s[j] != close {
        j = match s[j] {
            b'(' | b'[' | b'{' | b'"' | b'\'' | b'`' => skip(s, j),
            b'/' if s.get(j + 1) == Some(&b'/') => s[j..].iter().position(|c| *c == b'\n').map_or(s.len(), |p| j + p),
            _ => j + 1,
        };
    }
    (j + 1).min(s.len())
}

fn template_end(s: &[u8], i: usize) -> usize {
    let mut j = i + 1;
    while j < s.len() && s[j] != b'`' {
        if s[j] == b'\\' {
            j += 2;
        } else if s[j] == b'$' && s.get(j + 1) == Some(&b'{') {
            j = skip(s, j + 1);
        } else {
            j += 1;
        }
    }
    (j + 1).min(s.len())
}

/// The `${…}` expressions at the top level of the template starting at `i`.
fn holes(s: &str, i: usize) -> Vec<&str> {
    let b = s.as_bytes();
    let end = template_end(b, i);
    let mut out = vec![];
    let mut j = i + 1;
    while j < end - 1 {
        if b[j] == b'\\' {
            j += 2;
        } else if b[j] == b'$' && b.get(j + 1) == Some(&b'{') {
            let e = skip(b, j + 1);
            out.push(&s[j + 2..e - 1]);
            j = e;
        } else {
            j += 1;
        }
    }
    out
}

/// Split `e` on a top-level operator (outside brackets, strings, templates).
fn split_top<'a>(e: &'a str, op: &str) -> Vec<&'a str> {
    let b = e.as_bytes();
    let mut parts = vec![];
    let (mut start, mut j) = (0, 0);
    while j < b.len() {
        match b[j] {
            b'(' | b'[' | b'{' | b'"' | b'\'' | b'`' => j = skip(b, j),
            _ if e[j..].starts_with(op) => {
                parts.push(&e[start..j]);
                j += op.len();
                start = j;
            }
            _ => j += 1,
        }
    }
    parts.push(&e[start..]);
    parts
}

/// The top-level `?` of a ternary (not `?.` or `??`).
fn ternary_q(e: &str) -> Option<usize> {
    let b = e.as_bytes();
    let mut j = 0;
    while j < b.len() {
        match b[j] {
            b'(' | b'[' | b'{' | b'"' | b'\'' | b'`' => j = skip(b, j),
            b'?' if b.get(j + 1) == Some(&b'?') => j += 2,
            b'?' if b.get(j + 1) == Some(&b'.') => j += 2,
            b'?' => return Some(j),
            _ => j += 1,
        }
    }
    None
}

/// Expressions whose value may go into HTML as it is.
const SAFE_CALLS: &[&str] = &[
    "esc(",
    "fmtBytes(",
    "fmtTime(",
    "fmtDur(",
    "Number(",
    "bars(",
    "meter(",
    "chipHtml(",
    "String(Number(",
    "encodeURIComponent(",
    // GA2: pure.js table builders; js.rs renders each with markup in every field.
    "usersRows(",
    "devicesRows(",
    "groupsRows(",
    "viewerRows(",
    "usbRows(",
    "permPicker(",
];

/// Row builders in pure.js (GB6, GC3): a call to one may go into HTML,
/// because every template inside them is checked by the same rule
/// ([`row_builders_escape_what_they_insert`]) and js.rs renders each twice.
const ROW_BUILDERS: &[&str] = &[
    "sessionRows",
    "fileRows",
    "auditRows",
    "fwRows",
    "lynisScanRows",
    "lynisRows", // part C
    "lynisHandledRows",
    "jobRow",
    "automationRow",
    "shareRow",
    "usbRow",
    "backupRow",
    "recordingRow", // part B
    "suChanges",    // D197
];

/// Named exceptions to the HTML rule: (expression, why it is safe).
const HTML_SAFE_EXPRS: &[(&str, &str)] = &[
    ("r.qr_svg", "an SVG the server draws from the login URL; no user text"),
    ("html", "dialog()/ask() take HTML: their callers' templates are checked as sinks here"),
];

/// Today's places that put unchecked text into HTML: (file, expression).
/// Section 14 works this list down; each part removes its pages' entries.
const HTML_TODO: &[(&str, &str)] = &[("app.js", r#"rows.join("")"#)];

/// Is `e`, inserted into HTML, safe by the rule? Collects what is not.
fn check_expr<'a>(e: &'a str, bad: &mut Vec<&'a str>) {
    let mut t = e.trim();
    if t.is_empty() {
        return;
    }
    // `( … )` around the whole expression.
    while t.starts_with('(') && skip(t.as_bytes(), 0) == t.len() {
        t = t[1..t.len() - 1].trim();
    }
    // The ternary's condition is not shown; its branches are.
    if let Some(q) = ternary_q(t) {
        let rest = &t[q + 1..];
        match split_top(rest, ":").as_slice() {
            [a, _, ..] => {
                check_expr(a, bad);
                check_expr(&rest[a.len() + 1..], bad);
            }
            _ => bad.push(t),
        }
        return;
    }
    for op in ["||", "??", " + "] {
        let p = split_top(t, op);
        if p.len() > 1 {
            for x in p {
                check_expr(x, bad);
            }
            return;
        }
    }
    let t = t.trim_start_matches('(').trim_end_matches(')').trim();
    if t.starts_with('"') || t.starts_with('\'') || t.parse::<f64>().is_ok() || t == "null" || t == "undefined" {
        return;
    }
    if t.starts_with('`') {
        let start = e.find('`').unwrap();
        for h in holes(e, start) {
            check_expr(h, bad);
        }
        return;
    }
    if SAFE_CALLS.iter().any(|c| t.starts_with(c))
        || ROW_BUILDERS.iter().any(|f| t.starts_with(&format!("{f}(")) || t.contains(&format!(".map({f}).join(")))
        || HTML_SAFE_EXPRS.iter().any(|(x, _)| *x == t)
    {
        return;
    }
    // Numbers: `.length`, `.toFixed(n)`, and arithmetic on them.
    if t.ends_with(".length") || (t.contains(".toFixed(") && t.ends_with(')')) {
        return;
    }
    // `list.map((x) => …).join("")`: what the arrow returns is checked.
    if let Some(m) = t.find(".map(") {
        let inner = &t[m + 5..];
        if let Some(arrow) = inner.find("=>") {
            let body_and_rest = &inner[arrow + 2..];
            let b = body_and_rest.as_bytes();
            // The body ends at the `)` that closes `.map(`.
            let mut j = 0;
            let mut end = b.len();
            while j < b.len() {
                match b[j] {
                    b'(' | b'[' | b'{' | b'"' | b'\'' | b'`' => j = skip(b, j),
                    b')' => {
                        end = j;
                        break;
                    }
                    _ => j += 1,
                }
            }
            let body = body_and_rest[..end].trim();
            // A block body: what its last `return` gives.
            let body = match body.strip_prefix('{').and_then(|x| x.strip_suffix('}')) {
                Some(block) => block.rfind("return ").map_or(block, |r| &block[r + 7..]).trim().trim_end_matches(';'),
                None => body,
            };
            check_expr(body, bad);
            return;
        }
    }
    bad.push(e.trim());
}

/// Every HTML template (`.innerHTML = …`, `insertAdjacentHTML(…)`) in `src`:
/// the unchecked expressions in it.
fn html_violations(src: &str) -> Vec<(usize, String)> {
    let b = src.as_bytes();
    let mut out = vec![];
    for pat in ["innerHTML = ", "innerHTML=", "insertAdjacentHTML(", "dialog(`", "ask(`"] {
        let mut from = 0;
        while let Some(p) = src[from..].find(pat) {
            // `dialog(` and `ask(` take HTML: their template argument counts.
            let at = from + p + pat.len() - usize::from(pat.ends_with('`'));
            from = at + 1;
            // The assigned expression: up to the statement's end at depth 0.
            // A line break ends it unless the next line goes on (`:`, `?`, `+`, `.`, `|`).
            let mut j = at;
            while j < b.len() && b[j] != b';' {
                if b[j] == b'\n' {
                    let next = src[j + 1..].trim_start();
                    if !next.starts_with([':', '?', '+', '.', '|']) {
                        break;
                    }
                }
                j = match b[j] {
                    b'(' | b'[' | b'{' | b'"' | b'\'' | b'`' => skip(b, j),
                    _ => j + 1,
                };
            }
            let expr = &src[at..j];
            let expr =
                if pat == "insertAdjacentHTML(" { expr.split_once(',').map_or(expr, |(_, x)| x).trim_end_matches(')') } else { expr };
            let mut bad = vec![];
            check_expr(expr, &mut bad);
            let line = src[..at].matches('\n').count() + 1;
            out.extend(bad.into_iter().map(|x| (line, x.to_string())));
        }
    }
    out
}

#[test]
fn html_templates_escape_what_they_insert() {
    // The scanner itself.
    let mut bad = vec![];
    check_expr("`<b>${esc(x)}</b>${n ? `<i>${fmtTime(t)}</i>` : \"\"}${list.map((r) => `<td>${esc(r.a)}</td>`).join(\"\")}`", &mut bad);
    assert!(bad.is_empty(), "{bad:?}");
    check_expr("`<b>${x}</b>${n ? `<i>${y}</i>` : \"\"}${list.map((r) => `<td>${r.a}</td>`).join(\"\")}`", &mut bad);
    assert_eq!(bad, ["x", "y", "r.a"]);

    let mut found = vec![];
    for (name, src) in FILES {
        assert!(!src.contains("innerHTML +="), "{name}: `innerHTML +=` re-parses the whole element; build the HTML first");
        for (line, e) in html_violations(src) {
            if !HTML_TODO.iter().any(|(f, x)| f == name && *x == e) {
                found.push(format!("{name}:{line}: ${{{e}}}"));
            }
        }
    }
    assert!(found.is_empty(), "text put into HTML without esc() or a formatter:\n{}", found.join("\n"));
    let all: Vec<(&str, String)> = FILES.iter().flat_map(|(n, s)| html_violations(s).into_iter().map(move |(_, e)| (*n, e))).collect();
    for (f, e) in HTML_TODO {
        assert!(all.iter().any(|(n, x)| n == f && x == e), "HTML_TODO entry {f}: {e} is fixed: remove it");
    }
    let todo = HTML_TODO.iter().any(|(f, e)| *f == "preview.js" && e.contains(".replace(/</g"));
    assert!(todo || !PREVIEW_JS.contains(".replace(/</g"), "preview.js: use esc() (GA1)");
}

/// Every template literal in each pure.js row builder passes the HTML rule,
/// so what they return may be put into the page as it is.
#[test]
fn row_builders_escape_what_they_insert() {
    let mut found = vec![];
    for f in ROW_BUILDERS {
        assert!(PURE_JS.contains(&format!("function {f}(")), "{f} is not in pure.js");
        assert!(APP_JS.contains(f), "{f} is not used by the page");
        let body = super::consistency::js_fn_body(PURE_JS, f);
        let b = body.as_bytes();
        let mut j = 0;
        while j < b.len() {
            match b[j] {
                b'`' => {
                    let end = template_end(b, j);
                    let mut bad = vec![];
                    check_expr(&body[j..end], &mut bad);
                    found.extend(bad.into_iter().map(|x| format!("{f}: ${{{x}}}")));
                    j = end;
                }
                b'"' | b'\'' => j = skip(b, j),
                _ => j += 1,
            }
        }
    }
    assert!(found.is_empty(), "row builders put unchecked text into HTML:\n{}", found.join("\n"));
    // The scanner sees a bad hole in a builder.
    let mut bad = vec![];
    check_expr("`<td>${x.name}</td>`", &mut bad);
    assert_eq!(bad, ["x.name"]);
}

// ------------------------------------------------------------------ timers

/// Intervals the page keeps, each cleared on its stop path.
const INTERVALS: &[(&str, &str)] = &[
    ("state.timer", "the status poll; cleared on sign-out"),
    ("statsTimer", "preview statistics; cleared when the preview stops"),
    ("gpTimer", "gamepad polling; cleared when no gamepad is used"),
];

/// Self-rescheduling polls not yet on a cleared handle: (file, function).
const POLL_TODO: &[(&str, &str)] = &[];

/// The name of the function whose body contains byte `at` (the nearest
/// `function NAME(` before it whose body reaches past `at`).
fn enclosing_fn(src: &str, at: usize) -> Option<&str> {
    let mut best = None;
    let mut from = 0;
    while let Some(p) = src[from..].find("function ") {
        let start = from + p;
        from = start + 9;
        if start > at {
            break;
        }
        let name: String = src[start + 9..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if name.is_empty() {
            continue;
        }
        let body = super::consistency::js_fn_body(&src[start..], &name);
        let body_start = start + src[start..].find(body).unwrap_or(0);
        if body_start + body.len() > at {
            best = Some(&src[start + 9..start + 9 + name.len()]);
        }
    }
    best
}

#[test]
fn timers_are_named_and_cleared() {
    for (name, src) in FILES {
        let mut from = 0;
        while let Some(p) = src[from..].find("setInterval(") {
            let at = from + p;
            from = at + 1;
            let line_start = src[..at].rfind('\n').map_or(0, |i| i + 1);
            let lhs = src[line_start..at].trim().trim_end_matches('=').trim();
            let var = lhs.rsplit([' ', '(', '{', ';']).next().unwrap_or("");
            assert!(INTERVALS.iter().any(|(v, _)| *v == var), "{name}: setInterval not on a known handle: {}", &src[line_start..at + 20]);
            assert!(src.contains(&format!("clearInterval({var})")), "{name}: {var} is never cleared");
        }
        // A load function that schedules itself again must keep the handle
        // and clear it first (or use a pollSlot).
        let mut from = 0;
        let mut found = vec![];
        while let Some(p) = src[from..].find("setTimeout(") {
            let at = from + p;
            from = at + 1;
            let Some(f) = enclosing_fn(src, at) else { continue };
            let call = &src[at..(at + 80).min(src.len())];
            if !f.starts_with("load") || !call.contains(f) {
                continue;
            }
            let body = super::consistency::js_fn_body(src, f);
            let line_start = src[..at].rfind('\n').map_or(0, |i| i + 1);
            let assigned = src[line_start..at].trim_end().ends_with('=');
            let var = src[line_start..at].trim().trim_end_matches('=').trim().rsplit([' ', '(', '{', ';']).next().unwrap_or("").to_string();
            let cleared = assigned && body.contains(&format!("clearTimeout({var})"));
            if !cleared && !body.contains(".schedule(") && !POLL_TODO.iter().any(|(n, x)| n == name && *x == f) {
                found.push(format!("{name}: {f} reschedules itself without a cleared handle"));
            }
        }
        assert!(found.is_empty(), "{}", found.join("\n"));
    }
    for (n, f) in POLL_TODO {
        let src = FILES.iter().find(|(x, _)| x == n).unwrap().1;
        let body = super::consistency::js_fn_body(src, f);
        assert!(body.contains("setTimeout(") && !body.contains(".schedule("), "POLL_TODO {n}: {f} is fixed: remove it");
    }
}

// ------------------------------------------------- destructive actions

/// Route endings and routes that destroy something or lock someone out.
fn destructive(route: &str) -> bool {
    let r = route.split(['?', '`', '"', '$']).next().unwrap_or(route);
    ["delete", "remove", "rollback", "reboot", "regenerate", "recovery-codes"].iter().any(|w| r.ends_with(w))
}

/// Known handlers that act without asking (route as written): section 14 removes them.
const CONFIRM_TODO: &[&str] = &[];

/// The handler around byte `at`: from the nearest `on(`, `addEventListener(`
/// or `guard(async` before it.
fn handler_before(src: &str, at: usize) -> &str {
    let start = ["on(\"", "addEventListener(", "guard(async", "async function ", "function "]
        .iter()
        .filter_map(|p| src[..at].rfind(p))
        .max()
        .unwrap_or(0);
    &src[start..at]
}

#[test]
fn destructive_actions_ask_first() {
    let mut found = vec![];
    for (pat, method) in [("post(\"", "POST"), ("post(`", "POST"), ("method: \"DELETE\"", "DELETE")] {
        let mut from = 0;
        while let Some(p) = APP_JS[from..].find(pat) {
            let at = from + p;
            from = at + 1;
            let route: String = if method == "DELETE" {
                // api(`/api/x/${id}`, { method: "DELETE" }): the path is before.
                let open = APP_JS[..at].rfind("api(").unwrap_or(at);
                APP_JS[open + 4..at].chars().filter(|c| !"`\"(".contains(*c)).take_while(|c| *c != ',').collect()
            } else {
                APP_JS[at + pat.len()..].chars().take_while(|c| *c != '"' && *c != '`').collect()
            };
            // A password reset or a disabled account is a flag in the body.
            let call = &APP_JS[at..(at + 160).min(APP_JS.len())];
            let call = call.split(';').next().unwrap_or(call);
            let destroys = method == "DELETE"
                || destructive(&route)
                || (route.starts_with("/api/users/") && (call.contains("reset_password: true") || call.contains("disabled:")));
            if !destroys {
                continue;
            }
            let h = handler_before(APP_JS, at);
            if !(h.contains("confirmDialog(") || h.contains("ask(")) && !CONFIRM_TODO.contains(&route.as_str()) {
                found.push(format!("{method} {route}"));
            }
        }
    }
    assert!(found.is_empty(), "destructive actions without the page's confirm dialog:\n{}", found.join("\n"));
    for r in CONFIRM_TODO {
        assert!(APP_JS.contains(r), "CONFIRM_TODO {r} no longer exists: remove it");
    }
}

// ------------------------------------------------- elevated downloads

/// Downloads of elevated routes not yet unlocking first: (route).
const DOWNLOAD_TODO: &[&str] = &[];

#[test]
fn elevated_downloads_unlock_first() {
    let elevated: Vec<String> = super::access::elevated_get_routes();
    assert!(!elevated.is_empty());
    let mut found = vec![];
    let mut from = 0;
    while let Some(p) = APP_JS[from..].find("download(") {
        let at = from + p;
        from = at + 1;
        if APP_JS[..at].ends_with("function ") {
            continue;
        }
        let path: String = APP_JS[at + 9..].chars().skip_while(|c| *c == '`' || *c == '"').take_while(|c| !"`\"?$".contains(*c)).collect();
        if !path.starts_with("/api/") || !elevated.contains(&path) {
            continue;
        }
        if !handler_before(APP_JS, at).contains("ensureElevated(") && !DOWNLOAD_TODO.contains(&path.as_str()) {
            found.push(path);
        }
    }
    assert!(found.is_empty(), "downloads of elevated routes without ensureElevated() first: {found:?}");
    for r in DOWNLOAD_TODO {
        assert!(APP_JS.contains(r), "DOWNLOAD_TODO {r} no longer exists: remove it");
    }
}

// ------------------------------------------------- one permission table

/// pure.js `ACTION_PERMS`, read through the JavaScript engine.
pub(super) struct Action {
    pub sel: String,
    pub route: String,
    pub perm: String,
    /// A body the route accepts (so a refusal is the permission, not the shape).
    pub body: Option<serde_json::Value>,
    /// The rows take their data-perm from this field of the server's list
    /// (`set_perm`, `run_perm`); `perm` is what the example route needs.
    pub server: Option<String>,
}

pub(super) fn action_perms() -> Vec<Action> {
    let mut c = super::js::page();
    let t = super::js::js(&mut c, "ACTION_PERMS");
    let v: Vec<serde_json::Value> = serde_json::from_str(&t).unwrap();
    v.into_iter()
        .map(|x| Action {
            sel: x["sel"].as_str().unwrap_or_default().into(),
            route: x["route"].as_str().unwrap_or_default().into(),
            perm: x["perm"].as_str().unwrap_or_default().into(),
            body: x.get("body").cloned(),
            server: x["server"].as_str().map(String::from),
        })
        .collect()
}

#[test]
fn controls_carry_the_permission_their_route_needs() {
    let table = action_perms();
    assert!(!table.is_empty());
    for Action { sel, route, perm, server, .. } in &table {
        for p in perm.split('|') {
            assert!(crate::perm::Perm::parse(p).is_some(), "{sel}: unknown permission {p}");
        }
        let (method, path) = route.split_once(' ').unwrap_or_else(|| panic!("{sel}: route must be \"METHOD /path\""));
        assert!(["GET", "POST", "DELETE", "PUT"].contains(&method) && path.starts_with("/api/"), "{sel}: {route}");
        let mark = format!("data-perm=\"{perm}\"");
        if let Some(id) = sel.strip_prefix('#') {
            // A static control: the element with that id carries the mark
            // (app.js marks it from this table at start, too).
            let tag_at = INDEX_HTML.find(&format!("id=\"{id}\"")).unwrap_or_else(|| panic!("{sel}: no such element in index.html"));
            let open = INDEX_HTML[..tag_at].rfind('<').unwrap();
            let close = tag_at + INDEX_HTML[tag_at..].find('>').unwrap();
            let tag = &INDEX_HTML[open..close];
            assert!(tag.contains(&mark) || APP_JS.contains("for (const a of ACTION_PERMS)"), "{sel}: {tag} lacks {mark}");
        } else if let Some(attr) = sel.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
            // A control on rows the page builds: every tag with the attribute carries the mark.
            let mut seen = false;
            for (name, src) in FILES {
                let mut from = 0;
                while let Some(p) = src[from..].find(&format!("{attr}=")) {
                    let at = from + p;
                    from = at + 1;
                    let open = src[..at].rfind('<').unwrap_or(0);
                    let close = at + src[at..].find('>').unwrap_or(0);
                    let tag = &src[open..close];
                    match server {
                        // `data-perm="${esc(x.set_perm)}"`: what the server says this row needs.
                        Some(f) => assert!(
                            tag.contains("data-perm=\"${esc(") && tag.contains(&format!(".{f})}}\"")),
                            "{name}: {tag} lacks data-perm from the server's {f}"
                        ),
                        None => assert!(tag.contains(&mark), "{name}: {tag} lacks {mark}"),
                    }
                    seen = true;
                }
            }
            assert!(seen, "{sel}: no control with that attribute");
        } else {
            panic!("{sel}: use #id or [data-attribute]");
        }
    }
}

// ------------------------------------------------- listeners (GC2)

/// Handlers on static elements (in index.html) added inside a load or
/// render function: a second visit adds a second handler. (function, element, why).
const LISTENER_OK: &[(&str, &str, &str)] = &[];

/// `(function, element id)` for each `on("#id", …)` or
/// `$("#id").addEventListener(` on an element of index.html inside a
/// function named load* or render* in `src`.
fn listeners_in_loaders(src: &str, html: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut from = 0;
    while let Some(p) = src[from..].find("function ") {
        let start = from + p;
        from = start + 9;
        let name: String = src[start + 9..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if !(name.starts_with("load") || name.starts_with("render")) {
            continue;
        }
        let body = super::consistency::js_fn_body(&src[start..], &name);
        for pat in ["on(\"#", "$(\"#"] {
            let mut f = 0;
            while let Some(q) = body[f..].find(pat) {
                let at = f + q;
                f = at + 1;
                if pat == "on(\"#" && body[..at].ends_with(|c: char| c.is_alphanumeric() || c == '.' || c == '_') {
                    continue; // e.g. `x.on("#…")` or `ton("`
                }
                let id: String = body[at + pat.len()..].chars().take_while(|c| *c != '"').collect();
                let after = &body[at + pat.len() + id.len()..];
                let adds = pat == "on(\"#" || after.starts_with("\").addEventListener(");
                if adds && html.contains(&format!("id=\"{id}\"")) {
                    out.push((name.clone(), id));
                }
            }
        }
    }
    out
}

#[test]
fn static_handlers_are_added_once() {
    // The scanner itself.
    let sample = "async function loadX() { on(\"#a\", \"click\", f); $(\"#b\").addEventListener(\"click\", f); $(\"#c\").value = 1; }\nfunction other() { on(\"#a\", \"x\", f); }";
    assert_eq!(
        listeners_in_loaders(sample, "id=\"a\" id=\"b\" id=\"c\""),
        [("loadX".to_string(), "a".to_string()), ("loadX".into(), "b".into())]
    );
    let found: Vec<String> = listeners_in_loaders(APP_JS, INDEX_HTML)
        .into_iter()
        .filter(|(f, id)| !LISTENER_OK.iter().any(|(lf, lid, _)| lf == f && lid == id))
        .map(|(f, id)| format!("{f}: #{id}"))
        .collect();
    assert!(
        found.is_empty(),
        "handlers on static elements added inside a loader (each visit adds another); add them once at top level:\n{}",
        found.join("\n")
    );
}

// ------------------------------------------------------------ form fields
//
// Item 15 and item 16 (F-guards GF1-GF9): one scanner over index.html,
// setup.html and every HTML template in app.js and pure.js. Each guard
// below is a question about its result, not a second parser.

const SETUP_HTML: &str = include_str!("../../web/setup.html");

/// One tag of a page or template: `<input …>`, `<label …>`, `</form>`…
#[derive(Debug, Clone)]
pub(crate) struct Tag {
    pub file: &'static str,
    pub line: usize,
    /// Lower case, `/form` for a closing tag.
    pub tag: String,
    pub attrs: Attrs,
    /// The page (index.html, setup.html) or template it is in: one per unit.
    pub unit: usize,
    /// The id of the `<form>` around it; `ask-form` for a template given to ask().
    pub form_id: Option<String>,
    pub in_template: bool,
    /// Inside a `<label>…</label>`.
    pub in_label: bool,
    /// Inside a `<fieldset>` that has a `<legend>`.
    pub in_legend_fieldset: bool,
    /// The text of the unit (page or template) it is in.
    pub unit_text: &'static str,
}

impl Tag {
    pub fn attr(&self, n: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_deref().unwrap_or(""))
    }
    pub fn has(&self, n: &str) -> bool {
        self.attrs.iter().any(|(k, _)| k == n)
    }
    /// `type`, lower case; an input without one is text.
    pub fn kind(&self) -> String {
        match self.tag.as_str() {
            "input" => self.attr("type").unwrap_or("text").to_ascii_lowercase(),
            t => t.to_string(),
        }
    }
    pub fn is_control(&self) -> bool {
        matches!(self.tag.as_str(), "input" | "select" | "textarea")
    }
    /// The id or the name, for messages and allowlists.
    pub fn key(&self) -> String {
        self.attr("id").or(self.attr("name")).unwrap_or("?").to_string()
    }
    pub fn at(&self) -> String {
        format!("{}:{} <{} {}>", self.file, self.line, self.tag, self.key())
    }
}

/// The tags in `s` (HTML, or a template's text with `${…}` holes kept): name,
/// attributes and offset. A hole in attribute position is skipped; one inside
/// a value stays part of the value.
/// Attributes in the order written: name, and the value when one is given.
type Attrs = Vec<(String, Option<String>)>;

fn raw_tags(s: &str) -> Vec<(usize, String, Attrs)> {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'$' && b.get(i + 1) == Some(&b'{') {
            // A hole's own templates are scanned as part of this unit's text.
            i += 2;
            continue;
        }
        if b[i] == b'<' && s[i..].starts_with("<!--") {
            i = s[i..].find("-->").map_or(b.len(), |e| i + e + 3);
            continue;
        }
        if b[i] != b'<' || !b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'/') {
            i += 1;
            continue;
        }
        let start = i;
        let mut j = i + 1;
        let close = b[j] == b'/';
        if close {
            j += 1;
        }
        let ns = j;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'-') {
            j += 1;
        }
        let name = s[ns..j].to_ascii_lowercase();
        let name = if close { format!("/{name}") } else { name };
        let mut attrs = vec![];
        while j < b.len() && b[j] != b'>' {
            if b[j].is_ascii_whitespace() || b[j] == b'/' {
                j += 1;
            } else if b[j] == b'$' && b.get(j + 1) == Some(&b'{') {
                j = skip(b, j + 1);
            } else {
                let ks = j;
                while j < b.len() && !b[j].is_ascii_whitespace() && !matches!(b[j], b'=' | b'>') {
                    j += 1;
                }
                let k = s[ks..j].to_ascii_lowercase();
                let mut v = None;
                if b.get(j) == Some(&b'=') {
                    j += 1;
                    if let Some(&q) = b.get(j).filter(|c| matches!(**c, b'"' | b'\'')) {
                        let vs = j + 1;
                        j = vs;
                        while j < b.len() && b[j] != q {
                            j = if b[j] == b'$' && b.get(j + 1) == Some(&b'{') { skip(b, j + 1) } else { j + 1 };
                        }
                        v = Some(s[vs..j.min(b.len())].to_string());
                        j += 1;
                    } else {
                        let vs = j;
                        while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' {
                            j += 1;
                        }
                        v = Some(s[vs..j].to_string());
                    }
                }
                attrs.push((k, v));
            }
        }
        out.push((start, name, attrs));
        i = j + 1;
    }
    out
}

/// The outermost template literals of a script (offset, text without the
/// backticks), skipping strings, comments and regular expressions.
fn templates(src: &str) -> Vec<(usize, &str)> {
    let b = src.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    let mut prev = b'\n'; // the last character that isn't white space
    while i < b.len() {
        let c = b[i];
        match c {
            b'`' => {
                let e = template_end(b, i);
                out.push((i + 1, &src[i + 1..e.saturating_sub(1).max(i + 1)]));
                i = e;
                prev = b'`';
                continue;
            }
            b'"' | b'\'' => {
                i = skip(b, i);
                prev = c;
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                i = src[i..].find('\n').map_or(b.len(), |e| i + e);
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = src[i + 2..].find("*/").map_or(b.len(), |e| i + e + 4);
                continue;
            }
            b'/' if b"(,=:[!&|?{};\n".contains(&prev) || src[..i].trim_end().ends_with("return") => {
                // A regular expression literal.
                let mut j = i + 1;
                let mut class = false;
                while j < b.len() && b[j] != b'\n' {
                    match b[j] {
                        b'\\' => j += 1,
                        b'[' => class = true,
                        b']' => class = false,
                        b'/' if !class => break,
                        _ => {}
                    }
                    j += 1;
                }
                i = j + 1;
                prev = b'/';
                continue;
            }
            _ => {}
        }
        if !c.is_ascii_whitespace() {
            prev = c;
        }
        i += 1;
    }
    out
}

/// Every tag of the admin page, the setup page and the HTML templates of
/// app.js and pure.js (item 16 F-guards: the one scanner).
pub(crate) fn form_fields() -> Vec<Tag> {
    let mut units: Vec<(&'static str, usize, &'static str, bool, Option<String>)> =
        vec![("index.html", 0, INDEX_HTML, false, None), ("setup.html", 0, SETUP_HTML, false, None)];
    for (file, src) in [("app.js", APP_JS), ("pure.js", PURE_JS), ("ui.js", UI_JS)] {
        for (at, t) in templates(src) {
            if !["<input", "<select", "<textarea", "<label", "<form", "<button", "<fieldset", "<dialog"].iter().any(|x| t.contains(x)) {
                continue;
            }
            let before = src[..at - 1].trim_end();
            let form = (before.ends_with("ask(") || before.ends_with("ask(\n")).then(|| "ask-form".to_string());
            units.push((file, at, t, true, form));
        }
    }
    let mut out = vec![];
    for (n, (file, base, text, in_template, form)) in units.into_iter().enumerate() {
        let src_line = |off: usize| -> usize {
            let whole = match file {
                "index.html" => INDEX_HTML,
                "setup.html" => SETUP_HTML,
                "app.js" => APP_JS,
                "pure.js" => PURE_JS,
                _ => UI_JS,
            };
            whole[..base + off].matches('\n').count() + 1
        };
        let (mut forms, mut labels, mut sets): (Vec<Option<String>>, usize, Vec<bool>) = (vec![], 0, vec![]);
        // A fieldset counts as labelled when a legend follows its start.
        let tags = raw_tags(text);
        for (k, (off, name, attrs)) in tags.iter().enumerate() {
            match name.as_str() {
                "form" => forms.push(Some(
                    attrs.iter().find(|(a, _)| a == "id").and_then(|(_, v)| v.clone()).unwrap_or_else(|| format!("(form at {off})")),
                )),
                "/form" => {
                    forms.pop();
                }
                "label" => labels += 1,
                "/label" => labels = labels.saturating_sub(1),
                "fieldset" => sets.push(tags.get(k + 1).is_some_and(|t| t.1 == "legend")),
                "/fieldset" => {
                    sets.pop();
                }
                _ => {}
            }
            out.push(Tag {
                file,
                line: src_line(*off),
                tag: name.clone(),
                attrs: attrs.clone(),
                unit: n,
                form_id: forms.last().cloned().flatten().filter(|f| !f.is_empty()).or_else(|| form.clone()),
                in_template,
                in_label: labels > 0 && name != "label",
                in_legend_fieldset: sets.last().copied().unwrap_or(false),
                unit_text: text,
            });
        }
    }
    out
}

/// The controls (input, select, textarea) only.
fn controls() -> Vec<Tag> {
    form_fields().into_iter().filter(Tag::is_control).collect()
}

#[test]
fn the_form_scanner_reads_pages_and_templates() {
    let t = raw_tags(r#"<label class="a" for="x">X</label><input id="x" ${on ? "checked" : ""} value="${esc(a.b)}" required>"#);
    assert_eq!(t.len(), 3);
    assert_eq!(t[2].1, "input");
    assert_eq!(t[2].2, [("id".into(), Some("x".into())), ("value".into(), Some("${esc(a.b)}".into())), ("required".into(), None)]);
    let js = "const r = /`'\"/g; // a `comment`\nconst a = \"`\"; f(`<b>${x ? `<i>` : \"\"}</b>`); g(`two`);";
    let ts: Vec<&str> = templates(js).into_iter().map(|(_, t)| t).collect();
    assert_eq!(ts, ["<b>${x ? `<i>` : \"\"}</b>", "two"]);
    let all = form_fields();
    let lu = all.iter().find(|t| t.attr("id") == Some("lu")).expect("#lu");
    assert_eq!((lu.file, lu.form_id.as_deref()), ("index.html", Some("login-form")));
    let ask = all.iter().find(|t| t.file == "app.js" && t.attr("name") == Some("identity")).expect("restore radios");
    assert_eq!(ask.form_id.as_deref(), Some("ask-form"));
    assert!(ask.in_label && ask.in_legend_fieldset, "{ask:?}");
    assert!(all.iter().filter(|t| t.tag == "form").count() >= 30, "every form found");
    assert!(all.iter().filter(|t| t.is_control() && t.in_template).count() >= 40, "the dialogs' fields found");
}

/// The forms for the signed-in user's own TapKVM password: sign-in,
/// unlock (elevation) and change password. Only these may say
/// `current-password` or `username` to a password manager (item 15).
fn own_account(t: &Tag) -> Option<&'static str> {
    if t.form_id.as_deref() == Some("login-form") {
        Some("sign-in")
    } else if t.in_template && t.unit_text.contains("<h2>Confirm with your password</h2>") {
        Some("unlock")
    } else if t.in_template && t.unit_text.contains("<h2>Change your password</h2>") {
        Some("change password")
    } else {
        None
    }
}

/// Secrets of the device or of another system (Wi-Fi, hotspot, mail, MQTT,
/// a share, backup and key passphrases, text typed to the source): never
/// offered or saved by a password manager as the TapKVM login.
const DEVICE_SECRETS: &[&str] = &[
    "w-pass",
    "h-pass",
    "h-pass2",
    "pw",
    "smtp_password",
    "mqtt_password",
    "share_password",
    "backup_passphrase",
    "recovery_passphrase",
    "recovery_passphrase2",
    "key_passphrase",
    "key_passphrase2",
    "kvm-text",
];

/// Item 15: Chrome offers the user's e-mail or the saved TapKVM login in
/// the wrong fields unless the markup says what each field is.
#[test]
fn passwords_are_marked_for_password_managers() {
    let all = form_fields();
    let ctl: Vec<&Tag> = all.iter().filter(|t| t.is_control()).collect();
    let mut bad = vec![];
    for t in &ctl {
        let ac = t.attr("autocomplete").unwrap_or("");
        if t.kind() == "password" && !["current-password", "new-password", "one-time-code"].contains(&ac) {
            bad.push(format!("{}: password field without current-password/new-password/one-time-code ({ac:?})", t.at()));
        }
        if ac == "current-password" && own_account(t).is_none() {
            bad.push(format!("{}: current-password outside sign-in, unlock and change password", t.at()));
        }
        if ac == "username" && own_account(t).is_none() {
            bad.push(format!("{}: autocomplete=username outside sign-in, unlock and change password", t.at()));
        }
        if t.kind() == "email" || ac.contains("email") {
            bad.push(format!("{}: e-mail type or autocomplete (Chrome fills the profile's address)", t.at()));
        }
        if DEVICE_SECRETS.contains(&t.key().as_str()) || t.attr("name").is_some_and(|n| DEVICE_SECRETS.contains(&n)) {
            if ac != "new-password" || t.attr("data-lpignore") != Some("true") || !t.has("data-1p-ignore") {
                bad.push(format!("{}: a device or third-party secret needs new-password, data-lpignore and data-1p-ignore", t.at()));
            }
            if t.attr("name").is_none_or(|n| ["password", "pass", "pw", "passphrase"].contains(&n)) {
                bad.push(format!("{}: a device secret needs a name of its own (not a login name)", t.at()));
            }
        }
    }
    // Each own-account form: exactly one username field; outside the sign-in
    // form it is a hidden, read-only partner the dialog doesn't send.
    let mut units: std::collections::BTreeMap<usize, Vec<&Tag>> = Default::default();
    for t in &ctl {
        if own_account(t).is_some() {
            units.entry(t.unit).or_default().push(t);
        }
    }
    assert_eq!(units.len(), 3, "sign-in, unlock (password) and change password found: {:?}", units.keys());
    for fields in units.values() {
        let users: Vec<&&Tag> = fields.iter().filter(|t| t.attr("autocomplete") == Some("username")).collect();
        let what = own_account(fields[0]).unwrap();
        if users.len() != 1 {
            bad.push(format!("{what}: {} username fields, want exactly one", users.len()));
            continue;
        }
        let u = users[0];
        if what != "sign-in" && !(u.has("hidden") && u.has("readonly") && u.has("data-no-value") && u.attr("value").is_some()) {
            bad.push(format!("{}: the username partner is hidden, readonly, data-no-value and carries the user name", u.at()));
        }
        // Nothing else a password manager could take for the user name.
        for t in fields.iter().filter(|t| !std::ptr::eq(**t, *u) && ["text", "email", "tel"].contains(&t.kind().as_str())) {
            if t.attr("autocomplete") != Some("one-time-code") {
                bad.push(format!("{}: a text field beside a current password", t.at()));
            }
        }
    }
    // The sign-in fields.
    let by_id = |id: &str| ctl.iter().find(|t| t.attr("id") == Some(id)).copied().unwrap_or_else(|| panic!("#{id}"));
    let lu = by_id("lu");
    for (a, v) in [
        ("name", "username"),
        ("type", "text"),
        ("autocomplete", "username"),
        ("autocapitalize", "none"),
        ("autocorrect", "off"),
        ("spellcheck", "false"),
    ] {
        if lu.attr(a) != Some(v) {
            bad.push(format!("#lu: {a}=\"{v}\""));
        }
    }
    for (id, a, v) in [
        ("lp", "name", "password"),
        ("lp", "autocomplete", "current-password"),
        ("lt", "name", "otp"),
        ("lt", "autocomplete", "one-time-code"),
    ] {
        if by_id(id).attr(a) != Some(v) {
            bad.push(format!("#{id}: {a}=\"{v}\""));
        }
    }
    if !all.iter().any(|t| t.tag == "label" && t.attr("for") == Some("lu")) {
        bad.push("no <label for=\"lu\">".into());
    }
    let form = all.iter().find(|t| t.tag == "form" && t.attr("id") == Some("login-form")).expect("#login-form");
    if form.attr("method") != Some("post") || form.attr("action") != Some("#") {
        bad.push("#login-form: method=\"post\" action=\"#\" (password managers save a login from a real form)".into());
    }
    assert!(bad.is_empty(), "password-manager markup (item 15):\n{}", bad.join("\n"));
}

/// Words Chrome's autofill takes for personal data, as a whole field name or
/// id (`name`, `username`), or as a part of one (`email_to`, `wol_address`).
const PERSONAL_EXACT: &[&str] = &["name", "username", "user", "login", "fname", "lname", "full_name", "first_name", "last_name"];
const PERSONAL_PART: &[&str] = &["email", "mail", "phone", "tel", "address", "city", "zip", "postal", "country", "org", "organization"];

/// Prose fields: a phone may correct and capitalise them.
const PROSE: &[&str] = &["ac-note", "description", "note", "comment", "script", "kvm-text", "accept_note"];

/// Item 16 F12/F13 (GF5): technical fields (names, hosts, paths, URLs,
/// keys, addresses, ports) are not capitalised or corrected by a phone and
/// say what they are to autofill; no field outside the sign-in form looks
/// like personal data to Chrome.
#[test]
fn technical_fields_are_left_as_typed() {
    let mut bad = vec![];
    for t in controls() {
        let (kind, key) = (t.kind(), t.key());
        if t.form_id.as_deref() == Some("login-form") || t.attr("autocomplete") == Some("username") {
            continue;
        }
        for n in [t.attr("name"), t.attr("id")].into_iter().flatten() {
            let parts: Vec<&str> = n.split(['-', '_']).collect();
            if PERSONAL_EXACT.contains(&n) || parts.iter().any(|p| PERSONAL_PART.contains(p)) {
                bad.push(format!("{}: \"{n}\" looks like personal data to autofill; use a name of its own", t.at()));
            }
        }
        let text = matches!(kind.as_str(), "text" | "search" | "url" | "textarea");
        if (text || kind == "password" || kind == "number") && t.attr("autocomplete").is_none() {
            bad.push(format!("{}: no autocomplete (off, new-password or a field token)", t.at()));
        }
        if text && !PROSE.contains(&key.as_str()) && !t.has("readonly") {
            for (a, v) in [("autocapitalize", "none"), ("autocorrect", "off"), ("spellcheck", "false")] {
                if t.attr(a) != Some(v) {
                    bad.push(format!("{}: {a}=\"{v}\"", t.at()));
                }
            }
        }
        if kind == "url" {
            bad.push(format!("{}: type=url shows the browser's own check; use type=text inputmode=url", t.at()));
        }
        if kind == "number" && !matches!(t.attr("inputmode"), Some("numeric" | "decimal")) {
            bad.push(format!("{}: number fields say inputmode numeric or decimal", t.at()));
        }
    }
    // The fields whose keyboard matters on a phone.
    let ctl = controls();
    for (key, mode) in [
        ("webhook_url", "url"),
        ("ntfy_url", "url"),
        ("smtp_url", "url"),
        ("target", "url"),
        ("tm-src", "url"),
        ("alert_to", "email"),
        ("alert_from", "email"),
        ("wol_broadcast", "decimal"),
    ] {
        match ctl.iter().find(|t| t.attr("name") == Some(key) || t.attr("id") == Some(key)) {
            Some(t) if t.attr("inputmode") == Some(mode) => {}
            Some(t) => bad.push(format!("{}: inputmode=\"{mode}\"", t.at())),
            None => bad.push(format!("no field {key}")),
        }
    }
    assert!(bad.is_empty(), "technical fields (item 16 F12, F13):\n{}", bad.join("\n"));
}

/// Item 16 F11 (GF1): every field has a name a screen reader can say and a
/// label that focuses it; every label points at a field that exists; radio
/// groups sit in a fieldset with a legend; ids are unique per page and a
/// dialog's ids don't clash with the page's.
#[test]
fn every_field_has_a_label() {
    let all = form_fields();
    let mut bad = vec![];
    for t in all.iter().filter(|t| t.is_control()) {
        let kind = t.kind();
        // Not shown: the hidden user-name partner of a password dialog.
        if ["hidden", "submit", "button", "reset"].contains(&kind.as_str()) || t.has("hidden") {
            continue;
        }
        let id = t.attr("id");
        let labelled = t.in_label
            || t.has("aria-label")
            || t.has("aria-labelledby")
            || id.is_some_and(|id| all.iter().any(|l| l.unit == t.unit && l.tag == "label" && l.attr("for") == Some(id)));
        if !labelled {
            bad.push(format!("{}: no label (label for=, a wrapping label or aria-label)", t.at()));
        }
        if kind == "radio" && !t.in_legend_fieldset {
            bad.push(format!("{}: a radio group needs a fieldset with a legend", t.at()));
        }
    }
    // Every label: a `for` naming a field of the same page or template, or a field inside it.
    for (k, l) in all.iter().enumerate().filter(|(_, t)| t.tag == "label") {
        match l.attr("for") {
            Some(f) => {
                if !all.iter().any(|t| t.unit == l.unit && t.is_control() && t.attr("id") == Some(f)) {
                    bad.push(format!("{}: for=\"{f}\" names no field", l.at()));
                }
            }
            None => {
                let wraps = all[k + 1..].iter().take_while(|t| t.unit == l.unit && t.tag != "/label").any(Tag::is_control);
                if !wraps {
                    bad.push(format!("{}:{} <label> without for= that wraps no field", l.file, l.line));
                }
            }
        }
    }
    // Ids: unique per page and per template; a template's ids don't clash with the page's.
    let mut seen: std::collections::BTreeMap<(usize, String), usize> = Default::default();
    for t in all.iter() {
        if let Some(id) = t.attr("id").filter(|i| !i.contains("${")) {
            *seen.entry((t.unit, id.to_string())).or_default() += 1;
        }
    }
    let page_ids: std::collections::BTreeSet<&str> = all.iter().filter(|t| t.file == "index.html").filter_map(|t| t.attr("id")).collect();
    for ((unit, id), n) in &seen {
        if *n > 1 {
            bad.push(format!("id {id} used {n} times in unit {unit}"));
        }
        let t = all.iter().find(|t| t.unit == *unit).unwrap();
        if t.in_template && page_ids.contains(id.as_str()) {
            bad.push(format!("{}: template id {id} is also an id of index.html", t.file));
        }
    }
    assert!(bad.is_empty(), "labels (item 16 F11):\n{}", bad.join("\n"));
}

/// Item 16 GF2: inside a form every button says what it is; one submit
/// button per form, so Enter in a field sends exactly the form it is in.
#[test]
fn buttons_in_forms_say_their_type() {
    let all = form_fields();
    let mut bad = vec![];
    let mut submits: std::collections::BTreeMap<(usize, String), usize> = Default::default();
    for t in all.iter().filter(|t| t.tag == "button") {
        let class = t.attr("class").unwrap_or("");
        if class.split_whitespace().any(|c| c == "primary") {
            bad.push(format!("{}: class \"primary\" has no style; use btn-primary", t.at()));
        }
        let Some(form) = &t.form_id else { continue };
        match t.attr("type") {
            Some("submit") => *submits.entry((t.unit, form.clone())).or_default() += 1,
            Some("button") => {}
            other => bad.push(format!("{}: a button in a form says type=\"submit\" or \"button\" (has {other:?})", t.at())),
        }
    }
    // ask() adds the dialog's one submit button itself.
    for ((unit, form), n) in submits {
        let first = all.iter().find(|t| t.unit == unit).unwrap();
        // The confirm dialog's form (method=dialog) has two: Cancel and OK, each with its value.
        let confirm =
            n == 2 && all.iter().any(|t| t.unit == unit && t.form_id.as_ref() == Some(&form) && t.attr("id") == Some("confirm-ok"));
        if n != 1 && !confirm && !(form == "ask-form" && first.file == "ui.js") {
            bad.push(format!("{}: form {form} has {n} submit buttons", first.file));
        }
    }
    assert!(bad.is_empty(), "buttons (item 16 GF2):\n{}", bad.join("\n"));
}

/// Item 16 F15, F17 (GF6): no browser UI the page doesn't style: every
/// form is novalidate and goes through bindForm (or ask), no validation
/// bubbles, no native pickers the rule forbids, only the page's dialogs.
#[test]
fn forms_use_the_page_own_ui() {
    let all = form_fields();
    let mut bad = vec![];
    for t in all.iter().filter(|t| t.tag == "form") {
        if t.attr("method") != Some("dialog") && !t.has("novalidate") {
            bad.push(format!("{}: <form> without novalidate", t.at()));
        }
    }
    for t in all.iter().filter(|t| t.tag == "input") {
        let k = t.kind();
        if ["date", "time", "datetime-local", "color", "range", "month", "week", "email", "url", "tel"].contains(&k.as_str()) {
            bad.push(format!("{}: input type {k} brings the browser's own picker or check", t.at()));
        }
    }
    for t in all.iter().filter(|t| t.tag == "dialog") {
        if !matches!(t.attr("id"), Some("dlg" | "confirm" | "term-dlg" | "view-dlg" | "bell-dlg")) {
            bad.push(format!("{}: a <dialog> that is not the page's #dlg, #confirm, #term-dlg, #view-dlg or #bell-dlg (D161)", t.at()));
        }
    }
    for (name, src) in FILES.iter().chain([("index.html", INDEX_HTML), ("setup.html", SETUP_HTML)].iter()) {
        for word in
            ["reportValidity(", "setCustomValidity(", "checkValidity(", "window.print(", "beforeunload", "showPopover(", "popover=\""]
        {
            if src.contains(word) {
                bad.push(format!("{name}: {word}"));
            }
        }
    }
    // One submit path: no bare submit listener left on a page form.
    for (name, src) in [("app.js", APP_JS), ("setup.js", SETUP_JS)] {
        for (i, _) in src.match_indices("\"submit\"") {
            let line = &src[src[..i].rfind('\n').map_or(0, |p| p + 1)..];
            let line = &line[..line.find('\n').unwrap_or(line.len())];
            bad.push(format!("{name}: a submit listener outside bindForm: {}", line.trim()));
        }
    }
    assert!(bad.is_empty(), "browser UI (item 16 F15, F17):\n{}", bad.join("\n"));
}

/// Where a template ends in its script: the text right after it (the
/// handler that reads its values), up to `n` bytes.
fn after_unit(t: &Tag, n: usize) -> &'static str {
    let src = match t.file {
        "app.js" => APP_JS,
        "pure.js" => PURE_JS,
        _ => UI_JS,
    };
    let start = t.unit_text.as_ptr() as usize - src.as_ptr() as usize + t.unit_text.len();
    &src[start..(start + n).min(src.len())]
}

/// Item 16 F3, F4 (GF4): a web-account password dialog states the server's
/// rule (pure.js passwordRules, not a fixed 8); every new password can be
/// checked before it is sent: typed twice (compared with samePassword) or
/// shown with a "Show" box. Stored secrets of another system, where a typo
/// shows up as a failed test or join, have the Show box only.
#[test]
fn new_passwords_are_checked_before_they_are_sent() {
    let all = form_fields();
    let mut bad = vec![];
    if APP_JS.contains("8+ characters") {
        bad.push("app.js: a fixed \"8+ characters\" rule; the server's minimum comes from /api/session (passwordRules)".to_string());
    }
    // Groups: a page form, or a template.
    let mut groups: std::collections::BTreeMap<(usize, Option<String>), Vec<&Tag>> = Default::default();
    for t in all.iter().filter(|t| t.is_control() || t.tag == "label") {
        groups.entry((t.unit, if t.in_template { None } else { t.form_id.clone() })).or_default().push(t);
    }
    for fields in groups.values() {
        let news: Vec<&&Tag> = fields.iter().filter(|t| t.attr("autocomplete") == Some("new-password")).collect();
        let Some(first) = news.first() else { continue };
        let web = first.in_template
            && (first.unit_text.contains("<h2>Change your password</h2>") || first.unit_text.contains("<h2>Add user</h2>"));
        if web && !(first.attr("minlength").is_some_and(|m| m.contains("${")) && first.attr("maxlength").is_some_and(|m| m.contains("${")))
        {
            bad.push(format!("{}: a web-account password takes minlength and maxlength from passwordRules", first.at()));
        }
        let repeat =
            news.len() >= 2 && news.iter().skip(1).any(|t| t.has("data-no-value") || t.attr("name").is_some_and(|n| n.ends_with('2')));
        let show = fields.iter().any(|t| t.has("data-show"));
        // Show box only: stored secrets of another system, the Wi-Fi joins (a
        // typo shows as a failed join), a secret typed to open a backup, and
        // text sent to the source.
        let stored = ["smtp_password", "mqtt_password", "share_password", "wifi_psk", "backup_passphrase", "kvm_text"]
            .iter()
            .any(|k| news.iter().any(|t| t.attr("name") == Some(k)));
        if stored {
            if !show {
                bad.push(format!("{}: a stored secret of another system gets a Show box", first.at()));
            }
        } else if !repeat {
            bad.push(format!("{}: a new password is typed twice (a repeat field)", first.at()));
        } else if !show {
            bad.push(format!("{}: a new password typed twice also gets a Show box", first.at()));
        }
        if repeat && first.in_template && !after_unit(first, 600).contains("samePassword(") {
            bad.push(format!("{}: the two passwords are compared with pure.js samePassword", first.at()));
        }
    }
    if !UI_JS.contains("[data-show]") {
        bad.push("ui.js turns Show boxes on ([data-show])".into());
    }
    assert!(bad.is_empty(), "new passwords (item 16 F3, F4):\n{}", bad.join("\n"));
}

/// Item 16 F10: number fields step like the server (any whole number, or any
/// decimal for the mouse speed), and a blank number is sent as "default"
/// (null), never coerced to 0 or 1 with `|| 0`.
#[test]
fn number_fields_step_like_the_server() {
    let mut bad = vec![];
    for t in controls().iter().filter(|t| t.kind() == "number") {
        if let Some(s) = t.attr("step").filter(|s| !["1", "any"].contains(s)) {
            bad.push(format!("{}: step=\"{s}\" refuses values the server takes", t.at()));
        }
    }
    for (n, line) in APP_JS.lines().enumerate() {
        for c in [".value) || 0", ".value) || 1", ".value) || (", ".value || 0", ".value || 1"] {
            if line.contains(c) {
                bad.push(format!("app.js:{}: a form value coerced with `{c}`: {}", n + 1, line.trim()));
            }
        }
    }
    if !APP_JS.contains("function kvmFormBody(") || !js_fn_body_of(APP_JS, "kvmFormBody").contains("numField(") {
        bad.push("app.js: the KVM form reads its numbers with pure.js numField (kvmFormBody)".into());
    }
    assert!(bad.is_empty(), "number fields (item 16 F10):\n{}", bad.join("\n"));
}

/// Item 16 GF3: pure.js FORM_LIMITS.schema is the one table of number
/// limits; every field marked with one of its keys (data-key) carries the
/// same min and max, and every number field with a data-key is in it.
#[test]
fn number_fields_carry_the_table_limits() {
    let mut c = super::js::page();
    let table: serde_json::Value = serde_json::from_str(&super::js::js(&mut c, "FORM_LIMITS.schema || {}")).unwrap();
    let table = table.as_object().unwrap();
    let mut bad = vec![];
    let ctl = controls();
    for t in ctl.iter().filter(|t| t.kind() == "number") {
        let Some(key) = t.attr("data-key") else {
            // Limits the API sends at load time (session times, storage) are set there.
            if t.attr("data-limits") == Some("api") {
                if !APP_JS.contains(&format!("lim($(\"#{}\")", t.key())) {
                    bad.push(format!("{}: data-limits=\"api\" but no lim() sets its limits", t.at()));
                }
                continue;
            }
            bad.push(format!("{}: a number field names its setting (data-key)", t.at()));
            continue;
        };
        let Some(lim) = table.get(key) else {
            bad.push(format!("{}: {key} is not in FORM_LIMITS.schema", t.at()));
            continue;
        };
        let num = |a: &str| t.attr(a).and_then(|v| v.parse::<f64>().ok());
        if num("min") != lim[0].as_f64() || num("max") != lim[1].as_f64() {
            bad.push(format!("{}: min/max {:?}/{:?}, the table says {lim}", t.at(), t.attr("min"), t.attr("max")));
        }
    }
    for key in table.keys() {
        if !ctl.iter().any(|t| t.attr("data-key") == Some(key.as_str())) {
            bad.push(format!("FORM_LIMITS.schema {key}: no field carries it"));
        }
    }
    assert!(bad.is_empty(), "number limits (item 16 GF3):\n{}", bad.join("\n"));
}

/// The body of `function name(…) { … }` in `src`.
fn js_fn_body_of<'a>(src: &'a str, name: &str) -> &'a str {
    super::consistency::js_fn_body(src, name)
}

/// Item 16 F17 a: a tooltip (`title`) never shows on a touch screen, so a
/// long one is not the only place its text lives: the element points at a
/// detail you can open (aria-describedby, the "?" pattern). The audio box's
/// reason is shown beside it as text too.
#[test]
fn long_tooltips_have_a_visible_twin() {
    let all = form_fields();
    let mut bad = vec![];
    for t in all.iter().filter(|t| t.file == "index.html") {
        let Some(title) = t.attr("title") else { continue };
        if title.chars().count() <= 60 {
            continue;
        }
        let twin = t.attr("aria-describedby").and_then(|id| all.iter().find(|x| x.file == "index.html" && x.attr("id") == Some(id)));
        match twin {
            Some(d) if d.attr("class").is_some_and(|c| c.contains("hint-detail")) => {}
            _ => bad.push(format!(
                "{}:{} title of {} characters with no detail to open (aria-describedby → a hint-detail)",
                t.file,
                t.line,
                title.chars().count()
            )),
        }
    }
    let audio = super::consistency::js_fn_body(APP_JS, "syncPvAudio");
    if !audio.contains("#pv-audio-why") {
        bad.push("app.js syncPvAudio: the reason the audio box is off is shown as text (#pv-audio-why), not only as its title".into());
    }
    assert!(bad.is_empty(), "tooltips (item 16 F17):\n{}", bad.join("\n"));
}

/// Item 16 F8: Wi-Fi names and passwords are limited in bytes, as the root
/// helper counts them: no field limits them in characters only (maxlength
/// 32 or 63) without the byte check (data-check ssid/psk or data-maxbytes),
/// and each says so under the field.
#[test]
fn wifi_fields_count_bytes() {
    let mut bad = vec![];
    for t in controls() {
        let bytes = t.has("data-maxbytes") || matches!(t.attr("data-check"), Some("ssid" | "psk"));
        if matches!(t.attr("maxlength"), Some("32" | "63")) && !bytes {
            bad.push(format!("{}: maxlength counts characters; the limit is in bytes (data-maxbytes or data-check)", t.at()));
        }
        let wifi = ["w-ssid", "w-pass", "h-ssid", "h-pass", "ssid", "pw"].contains(&t.key().as_str());
        if wifi && !bytes {
            bad.push(format!("{}: a Wi-Fi name or password without the byte check", t.at()));
        }
        if wifi
            && !t.attr("aria-describedby").is_some_and(|d| t.unit_text.contains(&format!("id=\"{d}\"")) && t.unit_text.contains("bytes"))
        {
            bad.push(format!("{}: the byte rule is said under the field (aria-describedby)", t.at()));
        }
    }
    if SETUP_JS.contains(".length < 8") || SETUP_JS.contains("pw.length") {
        bad.push("setup.js counts characters; the shared checks count bytes".into());
    }
    assert!(bad.is_empty(), "Wi-Fi limits (item 16 F8):\n{}", bad.join("\n"));
}

// ------------------------------------------------------------ names used before their declaration

/// The code at the top level of a block: nested blocks, strings and comments
/// are blank, the expressions in templates stay.
fn top_level(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut j) = (String::new(), 0);
    while j < b.len() {
        let end = match b[j] {
            b'{' | b'"' | b'\'' => skip(b, j),
            b'`' => {
                holes(s, j).into_iter().for_each(|h| out.push_str(&format!(" ({}) ", top_level(h))));
                skip(b, j)
            }
            b'/' if b.get(j + 1) == Some(&b'/') => s[j..].find('\n').map_or(b.len(), |p| j + p),
            b'/' if b.get(j + 1) == Some(&b'*') => s[j..].find("*/").map_or(b.len(), |p| j + p + 2),
            c => {
                out.push(if c.is_ascii() { c as char } else { ' ' });
                j += 1;
                continue;
            }
        };
        out.push(' ');
        j = end;
    }
    out
}

/// Names that a block reads before its own `const` or `let` declares them. The
/// browser throws "Cannot access 'x' before initialization" there, also if an
/// outer block has the same name.
fn used_before_declared(src: &str) -> Vec<(usize, String)> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
    let mut bad = vec![];
    for (at, _) in src.match_indices('{') {
        let end = skip(src.as_bytes(), at);
        let Some(body) = src.get(at + 1..end - 1) else { continue };
        let code = top_level(body);
        for (d, kw) in code.match_indices("const ").chain(code.match_indices("let ")) {
            if code[..d].ends_with(word) || code[..d].trim_end().ends_with('(') {
                continue; // a part of a longer word, or the variable of a loop
            }
            let name: String = code[d + kw.len()..].trim_start().chars().take_while(|c| word(*c)).collect();
            let before = &code[..d];
            let used = !name.is_empty()
                && before.match_indices(&name).any(|(u, _)| {
                    let (l, r) = (&before[..u], &before[u + name.len()..]);
                    // In a small function (`() => name(…)`) it runs later.
                    let later = l.rsplit(';').next().is_some_and(|statement| statement.contains("=>"));
                    !later && !l.ends_with(|c| word(c) || c == '.' || c == '\\') && !r.starts_with(word) && !r.trim_start().starts_with(':')
                });
            // The parameter of a small function has the same name: another variable.
            let param = before.split("=>").any(|p| {
                let p = p.trim_end();
                let list =
                    p.strip_suffix(')').map_or_else(|| p.rsplit(|c| !word(c)).next().unwrap_or(""), |p| p.rsplit('(').next().unwrap_or(""));
                list.split(',').any(|x| x.trim() == name)
            });
            if used && !param {
                bad.push((src[..at].lines().count(), name));
            }
        }
    }
    bad
}

#[test]
fn no_block_uses_a_name_before_it_declares_it() {
    let bad = "on(async () => {\n  const j = r.jobs.find((x) => x.id) || {};\n  const r = await post(`/x/${j.id}`);\n});";
    assert_eq!(used_before_declared(bad), [(1, "r".to_string())]);
    let good = "f(() => { const v = `${a.map((r) => `${r.x}`)}`; const later = () => { r.y; }; const short = f(() => r.z); const s = \"r\"; const line = /[\\r]/; const r = 1; });";
    assert_eq!(used_before_declared(good), []);
    for (file, src) in FILES {
        assert_eq!(used_before_declared(src), [], "{file}: (line of the block, name)");
    }
}
