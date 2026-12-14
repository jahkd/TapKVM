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
const INDEX_HTML: &str = include_str!("../../web/index.html");

const FILES: &[(&str, &str)] = &[("app.js", APP_JS), ("preview.js", PREVIEW_JS), ("setup.js", SETUP_JS), ("pure.js", PURE_JS)];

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

/// Row builders in pure.js (GC3): their result may go into HTML because
/// every template inside them is checked by the same rule
/// ([`row_builders_escape_what_they_insert`]).
const ROW_BUILDERS: &[&str] = &["sessionRows", "fileRows", "auditRows", "fwRows", "lynisScanRows", "lynisRows"];

/// Named exceptions to the HTML rule: (expression, why it is safe).
const HTML_SAFE_EXPRS: &[(&str, &str)] = &[
    ("r.qr_svg", "an SVG the server draws from the login URL; no user text"),
    ("html", "dialog()/ask() take HTML: their callers' templates are checked as sinks here"),
];

/// Today's places that put unchecked text into HTML: (file, expression).
/// Section 14 works this list down; each part removes its pages' entries.
const HTML_TODO: &[(&str, &str)] = &[
    ("app.js", r#"c"#),
    ("app.js", r#"gb(s.status.free_bytes)"#),
    ("app.js", r#"gb(s.status.total_bytes)"#),
    ("app.js", r#"Math.round(m.size / 1024)"#),
    ("app.js", r#"m.used_by"#),
    ("app.js", r#"hist"#),
    ("app.js", r#"sched"#),
    ("app.js", r#"last"#),
    ("app.js", r#"gb(l.free_bytes)"#),
    ("app.js", r#"{ manual: "by hand", scheduled: "scheduled", uploaded: "uploaded" }[b.kind]"#),
    ("app.js", r#"f.size"#),
    ("app.js", r#"rows.join("")"#),
    ("app.js", r#"failed"#),
    ("app.js", r#"list"#),
    ("app.js", r#"blob"#),
    ("app.js", r#"rows"#),
    ("app.js", r#"warn"#),
    ("app.js", r#"kept"#),
];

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
        || ROW_BUILDERS.iter().any(|f| t.starts_with(&format!("{f}(")))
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
const POLL_TODO: &[(&str, &str)] = &[
    ("app.js", "loadJobs"),     // P-B (jobs follow-up)
    ("app.js", "loadListbugs"), // P-B10
];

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
const CONFIRM_TODO: &[&str] = &[
    "/api/recording/delete", // P-B9
];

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
