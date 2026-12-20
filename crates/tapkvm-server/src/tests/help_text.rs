//! What the help text says (item 17 of the 1.0.14 work): one scanner for
//! every text a person reads (the pages, the scripts' strings, the server's
//! messages and the settings' help), and the guards over it.
//!
//! * [`help_text_has_no_filler`] (G-H1): no filler words, no em dashes.
//! * [`page_references_name_real_places`] (G-H2): every "Tab → Sub-page →
//!   Card" names a tab, a sub-page and a card or control that exist.
//! * [`docs_name_real_places`]: the same check over docs/*.md, with the
//!   same parser.
//! * [`help_length_and_duplicates`] (G-H3): the "?" details are short and
//!   say something the line above them doesn't.
//! * [`storage_wording_follows_hardware`] (G-H4): no "SD card" for a system
//!   disk that may be anything.
//! * [`config_help_has_no_decision_numbers`] (G-H5).
//!
//! The allowlists hold the known exceptions, each with a reason; an entry
//! that matches nothing fails, so they only shrink.

use super::consistency::visible_text;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const INDEX_HTML: &str = include_str!("../../web/index.html");
const SETUP_HTML: &str = include_str!("../../web/setup.html");
const ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// One text a person may read, and where it is.
#[derive(Debug, Clone)]
pub(crate) struct Text {
    pub file: String,
    pub line: usize,
    pub text: String,
}

impl Text {
    fn at(&self) -> String {
        format!("{}:{}", self.file, self.line)
    }
}

fn line_of(src: &str, at: usize) -> usize {
    src[..at].matches('\n').count() + 1
}

// ------------------------------------------------------------- scanners

/// The visible text of an HTML page, line by line (tags and comments left
/// out, entities decoded), plus the attributes a person reads.
pub(crate) fn html_texts(file: &str, src: &str) -> Vec<Text> {
    let mut out = vec![];
    let (mut in_tag, mut in_comment) = (false, false);
    for (n, line) in src.lines().enumerate() {
        let mut text = String::new();
        let mut i = 0;
        let b = line.as_bytes();
        while i < b.len() {
            if in_comment {
                if line[i..].starts_with("-->") {
                    in_comment = false;
                    i += 3;
                } else {
                    i += line[i..].chars().next().unwrap().len_utf8();
                }
                continue;
            }
            if line[i..].starts_with("<!--") {
                in_comment = true;
                i += 4;
                continue;
            }
            let c = line[i..].chars().next().unwrap();
            match c {
                '<' if !in_tag => {
                    in_tag = true;
                    text.push(' ');
                }
                '>' if in_tag => in_tag = false,
                c if !in_tag => text.push(c),
                _ => {}
            }
            i += c.len_utf8();
        }
        let t = visible_text(&text);
        if !t.is_empty() {
            out.push(Text { file: file.into(), line: n + 1, text: t });
        }
    }
    for t in super::web_guards::form_fields().into_iter().filter(|t| t.file == file) {
        for a in ["title", "placeholder", "aria-label", "data-desc", "data-empty"] {
            if let Some(v) = t.attr(a).filter(|v| !v.is_empty()) {
                out.push(Text { file: file.into(), line: t.line, text: visible_text(v) });
            }
        }
    }
    out
}

/// The string literals of a script (strings and templates; a template's
/// `${…}` holes become "…" and their own strings are listed too). Comments
/// and regular expressions are skipped. Text with HTML in it is given as
/// what the page shows.
pub(crate) fn js_texts(file: &str, src: &str) -> Vec<Text> {
    let mut out = vec![];
    js_strings(src, 0, &mut |at, s| {
        let text = if s.contains('<') { visible_text(&s) } else { s };
        out.push(Text { file: file.into(), line: line_of(src, at), text });
    });
    out
}

fn js_strings(src: &str, base: usize, f: &mut dyn FnMut(usize, String)) {
    let b = src.as_bytes();
    let mut i = 0;
    let mut prev = b'\n';
    while i < b.len() {
        let c = b[i];
        match c {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                i = src[i..].find('\n').map_or(b.len(), |e| i + e);
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = src[i + 2..].find("*/").map_or(b.len(), |e| i + e + 4);
                continue;
            }
            b'/' if b"(,=:[!&|?{};\n".contains(&prev) || src[..i].trim_end().ends_with("return") => {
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
            b'"' | b'\'' => {
                let mut j = i + 1;
                let mut s = String::new();
                while j < b.len() && b[j] != c && b[j] != b'\n' {
                    if b[j] == b'\\' && j + 1 < b.len() {
                        j += 1;
                    }
                    let ch = src[j..].chars().next().unwrap();
                    s.push(ch);
                    j += ch.len_utf8();
                }
                f(base + i, s);
                i = j + 1;
                prev = c;
                continue;
            }
            b'`' => {
                let mut j = i + 1;
                let mut s = String::new();
                while j < b.len() && b[j] != b'`' {
                    if b[j] == b'\\' && j + 1 < b.len() {
                        j += 1;
                    } else if b[j] == b'$' && b.get(j + 1) == Some(&b'{') {
                        // The hole: its own strings, and "…" in this one.
                        let mut depth = 0;
                        let start = j + 2;
                        let mut k = start;
                        while k < b.len() {
                            match b[k] {
                                b'{' => depth += 1,
                                b'}' if depth == 0 => break,
                                b'}' => depth -= 1,
                                b'"' | b'\'' | b'`' => {
                                    // Skip a nested string so its braces don't count.
                                    let q = b[k];
                                    k += 1;
                                    while k < b.len() && b[k] != q {
                                        if b[k] == b'\\' {
                                            k += 1;
                                        } else if q == b'`' && b[k] == b'$' && b.get(k + 1) == Some(&b'{') {
                                            let mut d = 0;
                                            k += 2;
                                            while k < b.len() && !(b[k] == b'}' && d == 0) {
                                                d += (b[k] == b'{') as i32 - (b[k] == b'}') as i32;
                                                k += 1;
                                            }
                                        }
                                        k += 1;
                                    }
                                }
                                _ => {}
                            }
                            k += 1;
                        }
                        js_strings(&src[start..k.min(b.len())], base + start, f);
                        s.push('…');
                        j = k + 1;
                        continue;
                    }
                    let ch = src[j..].chars().next().unwrap();
                    s.push(ch);
                    j += ch.len_utf8();
                }
                f(base + i, s);
                i = j + 1;
                prev = b'`';
                continue;
            }
            _ => {}
        }
        if !c.is_ascii_whitespace() {
            prev = c;
        }
        i += 1;
    }
}

/// The string literals of a Rust file, its test module left out.
pub(crate) fn rs_texts(file: &str, src: &str) -> Vec<Text> {
    // The first inline test module (`mod tests;` declares a file: keep going).
    let end = src
        .match_indices("#[cfg(test)]\nmod ")
        .map(|(i, _)| i)
        .find(|i| src[*i..].lines().nth(1).is_some_and(|l| l.trim_end().ends_with('{')))
        .unwrap_or(src.len());
    let src = &src[..end];
    let b = src.as_bytes();
    let mut out = vec![];
    let ident = |k: usize| k > 0 && (b[k - 1].is_ascii_alphanumeric() || b[k - 1] == b'_');
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'/' && b.get(i + 1) == Some(&b'/') {
            i = src[i..].find('\n').map_or(b.len(), |e| i + e);
            continue;
        }
        if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i = src[i + 2..].find("*/").map_or(b.len(), |e| i + e + 4);
            continue;
        }
        // Raw strings: r"…", r#"…"#, br"…".
        let raw_at = if c == b'r' && !ident(i) {
            Some(i + 1)
        } else if c == b'b' && b.get(i + 1) == Some(&b'r') && !ident(i) {
            Some(i + 2)
        } else {
            None
        };
        if let Some(mut j) = raw_at {
            let hashes = b[j..].iter().take_while(|x| **x == b'#').count();
            j += hashes;
            if b.get(j) == Some(&b'"') {
                let close = format!("\"{}", "#".repeat(hashes));
                let e = src[j + 1..].find(&close).map_or(b.len(), |e| j + 1 + e);
                out.push(Text { file: file.into(), line: line_of(src, i), text: src[j + 1..e].to_string() });
                i = e + close.len();
                continue;
            }
        }
        if c == b'\'' {
            // A character literal, or a lifetime.
            let rest = &src[i + 1..];
            if rest.starts_with('\\') {
                i += 1 + rest[2..].find('\'').map_or(rest.len(), |e| e + 3);
                continue;
            }
            let ch = rest.chars().next().map_or(1, char::len_utf8);
            if rest[ch..].starts_with('\'') {
                i += ch + 2;
                continue;
            }
            i += 1;
            continue;
        }
        if c == b'"' {
            let mut j = i + 1;
            let mut s = String::new();
            while j < b.len() && b[j] != b'"' {
                if b[j] == b'\\' && j + 1 < b.len() {
                    j += 1;
                    match b[j] {
                        b'\n' => {
                            while j + 1 < b.len() && b[j + 1].is_ascii_whitespace() {
                                j += 1;
                            }
                        }
                        b'n' => s.push('\n'),
                        b't' => s.push('\t'),
                        x => s.push(x as char),
                    }
                    j += 1;
                    continue;
                }
                let ch = src[j..].chars().next().unwrap();
                s.push(ch);
                j += ch.len_utf8();
            }
            out.push(Text { file: file.into(), line: line_of(src, i), text: s });
            i = j + 1;
            continue;
        }
        i += 1;
    }
    out
}

/// The server's source files that hold text a person reads: everything in
/// src/ but the tests.
fn rs_files() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if p.is_dir() {
                if name != "tests" {
                    walk(&p, out);
                }
            } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") && name != "fuzz.rs" && name != "testtmp.rs" {
                out.push(p);
            }
        }
    }
    let mut v = vec![];
    walk(&Path::new(ROOT).join("src"), &mut v);
    v.sort();
    v
}

/// Every text a person may read: the pages, the scripts, the server's
/// strings (file names relative to the crate, `web/…` and `src/…`).
pub(crate) fn all_texts() -> Vec<Text> {
    let mut v = html_texts("index.html", INDEX_HTML);
    v.extend(html_texts("setup.html", SETUP_HTML));
    for name in ["app.js", "preview.js", "setup.js", "pure.js", "ui.js"] {
        let src = std::fs::read_to_string(Path::new(ROOT).join("web").join(name)).unwrap();
        v.extend(js_texts(name, &src));
    }
    for p in rs_files() {
        let rel = p.strip_prefix(ROOT).unwrap().to_string_lossy().replace('\\', "/");
        v.extend(rs_texts(&rel, &std::fs::read_to_string(&p).unwrap()));
    }
    v
}

#[test]
fn the_text_scanners_read_strings_not_code() {
    let js = "// \"not this\"\nconst a = \"one → two\"; f(`<b>Hi</b> ${x ? \"in\" : `t${y}`} end`); const r = /\"x\"/g;";
    let got: Vec<String> = js_texts("t.js", js).into_iter().map(|t| t.text).collect();
    assert_eq!(got, ["one → two", "in", "t…", "Hi … end"]);
    let rs = "#[cfg(test)]\nmod core_tests;\n// \"no\"\nfn a<'a>(x: &'a str) { let c = '\"'; f(\"one \\\n    two\"); g(r#\"raw \"q\"\"#); }\n#[cfg(test)]\nmod tests {\n    \"gone\"\n}";
    let got: Vec<String> = rs_texts("t.rs", rs).into_iter().map(|t| t.text).collect();
    assert_eq!(got, ["one two", "raw \"q\""]);
    let html = "<p class=\"muted\">One &amp; <b>two</b></p><!-- \"hidden\"\n still --> <span>three</span>";
    let got: Vec<String> = html_texts("x.html", html).into_iter().map(|t| t.text).collect();
    assert_eq!(got, ["One & two", "three"]);
    let all = all_texts();
    assert!(all.iter().any(|t| t.file == "src/config_schema.rs"), "the settings' help is read");
    assert!(all.iter().any(|t| t.file == "index.html" && t.text.contains("Live preview")), "the page is read");
    assert!(all.len() > 3000, "{}", all.len());
}

// ------------------------------------------------------------- places

/// A tab of the admin page: its label, its sub-pages, and the headings and
/// control labels of its cards (by sub-page; "" for a tab without sub-pages).
/// The part after a tab without sub-pages is one of these too.
#[derive(Debug)]
pub(crate) struct Tab {
    pub label: String,
    pub subs: Vec<String>,
    /// (sub-page or "", headings and the labels of buttons and fields)
    pub items: Vec<(String, String)>,
}

/// The tabs, sub-pages and cards of index.html.
pub(crate) fn places() -> Vec<Tab> {
    let h = INDEX_HTML;
    let mut tabs = vec![];
    for part in h.split("data-tab=\"").skip(1) {
        let id = &part[..part.find('"').unwrap()];
        let span = &part[part.find("<span>").unwrap() + 6..];
        let label = visible_text(&span[..span.find("</span>").unwrap()]);
        let mut subs = vec![];
        if let Some(n) = h.find(&format!("<div class=\"subnav\" data-for=\"{id}\">")) {
            let nav = &h[n..n + h[n..].find("</div>").unwrap()];
            for a in nav.split("data-sub=").skip(1) {
                let t = &a[a.find('>').unwrap() + 1..];
                subs.push(visible_text(&t[..t.find('<').unwrap()]));
            }
        }
        let sec_at = h.find(&format!("<section data-page=\"{id}\"")).unwrap_or_else(|| panic!("section {id}"));
        let sec = &h[sec_at..sec_at + h[sec_at..].find("</section>").unwrap()];
        let sub_ids: Vec<(String, String)> = h
            .find(&format!("<div class=\"subnav\" data-for=\"{id}\">"))
            .map(|n| {
                let nav = &h[n..n + h[n..].find("</div>").unwrap()];
                nav.split("data-sub=\"")
                    .skip(1)
                    .map(|a| {
                        let t = &a[a.find('>').unwrap() + 1..];
                        (a[..a.find('"').unwrap()].to_string(), visible_text(&t[..t.find('<').unwrap()]))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut items = vec![];
        // Which sub-page each piece of the section is on: the last data-sub before it.
        let sub_at = |at: usize| -> String {
            let before = &sec[..at];
            before
                .rfind("data-sub=\"")
                .map(|i| {
                    let s = &before[i + 10..];
                    let sid = &s[..s.find('"').unwrap()];
                    sub_ids.iter().find(|(k, _)| k == sid).map(|(_, l)| l.clone()).unwrap_or_default()
                })
                .unwrap_or_default()
        };
        for tag in ["h2", "h3", "h4", "button", "label", "legend", "summary", "a", "b"] {
            for (at, _) in sec.match_indices(&format!("<{tag}")) {
                let after = &sec[at + 1 + tag.len()..];
                if !after.starts_with([' ', '>']) {
                    continue;
                }
                let close = format!("</{tag}>");
                let Some(end) = sec[at..].find(&close) else { continue };
                let inner = &sec[at..at + end];
                // A "?" and its detail inside the element are not its label.
                let inner = inner.split("<button type=\"button\" class=\"hint-btn\"").next().unwrap();
                // "Add user…" is named "Add user" in a reference.
                let text = visible_text(&format!("{inner}>")).trim_end_matches('…').to_string();
                if text.is_empty() {
                    continue;
                }
                let sub = sub_at(at);
                items.push((sub, text));
            }
        }
        // Other ids may be section-less (the login form): skip a tab with nothing.
        tabs.push(Tab { label, subs, items });
    }
    tabs
}

/// Does `rest` start with `label` as whole words?
fn starts_with_words(rest: &str, label: &str) -> bool {
    rest.starts_with(label) && !rest[label.len()..].chars().next().is_some_and(|c| c.is_alphanumeric())
}

/// The longest of `labels` that `rest` starts with; a heading also counts by
/// the part before its colon ("Storage: what stays in RAM…" → "Storage").
fn longest<'a>(rest: &str, labels: impl Iterator<Item = &'a String>) -> Option<usize> {
    labels
        .flat_map(|l| {
            let short = l.split(':').next().unwrap().trim_end();
            [l.as_str(), short]
        })
        .filter(|l| !l.is_empty() && starts_with_words(rest, l))
        .map(str::len)
        .max()
}

/// One allowlisted reference: other products' menus, and known exceptions.
#[derive(Debug)]
pub(crate) struct Allowed {
    /// The file it is allowed in, or "*".
    pub file: String,
    pub text: String,
    pub reason: String,
}

/// The "Page → Section" references in `text` that don't name a real place:
/// (offset, the reference as written, what is wrong). `used` collects the
/// allowlist entries that matched something.
pub(crate) fn bad_page_refs(
    tabs: &[Tab],
    file: &str,
    text: &str,
    allow: &[Allowed],
    used: &mut BTreeSet<usize>,
) -> Vec<(usize, String, String)> {
    const ARROW: &str = " → ";
    let mut out = vec![];
    // Arrows written as a path, with a space each side ("S→C" is not one).
    let arrows: Vec<usize> = text.match_indices(ARROW).map(|(i, _)| i).collect();
    let mut k = 0;
    while k < arrows.len() {
        let at = arrows[k];
        // The chain: the arrows that follow with a short part between them.
        let mut segs = vec![];
        let mut n = k;
        loop {
            let start = arrows[n] + ARROW.len();
            let end = arrows.get(n + 1).copied().filter(|e| {
                let part = &text[start..*e];
                part.len() <= 40 && !part.contains(['.', ',', ';', '\n', '|', '(', ')'])
            });
            match end {
                Some(e) => {
                    segs.push(&text[start..e]);
                    n += 1;
                }
                None => {
                    segs.push(&text[start..]);
                    break;
                }
            }
        }
        k = n + 1;
        let before = &text[..at];
        let after = &text[at + ARROW.len()..];
        let shown = || {
            let s = before.rfind(['(', '"', '\n', ':', ';', '|']).map_or(0, |i| i + 1);
            let e = (at + 60).min(text.len());
            let e = (e..=text.len()).find(|i| text.is_char_boundary(*i)).unwrap();
            text[s..e].trim().to_string()
        };
        let ends_with =
            |l: &str| before.ends_with(l) && !before[..before.len() - l.len()].chars().next_back().is_some_and(char::is_alphanumeric);
        // Other products' menus and known exceptions, by exact words.
        let hit = allow.iter().position(|a| {
            let (first, more) = a.text.split_once(ARROW).unwrap();
            (a.file == "*" || a.file == file) && ends_with(first) && after.starts_with(more)
        });
        if let Some(n) = hit {
            used.insert(n);
            continue;
        }
        // A reference starts with a capital ("Settings", "System Settings"),
        // or with a tab or sub-page label ("Clients & users", "Remote
        // control"); "{old} → {new}", "flush → verify" are not references.
        let word: String = before.chars().rev().take_while(|c| c.is_alphanumeric()).collect::<Vec<_>>().into_iter().rev().collect();
        let capital = word.chars().next().is_some_and(char::is_uppercase);
        if !capital && !tabs.iter().any(|t| ends_with(&t.label) || t.subs.iter().any(|s| ends_with(s))) {
            continue;
        }
        let Some(tab) = tabs.iter().filter(|t| ends_with(&t.label)).max_by_key(|t| t.label.len()) else {
            out.push((at, shown(), "the first part is not a tab of the admin page".into()));
            continue;
        };
        // Second part: a sub-page; on a tab without sub-pages, a card or control.
        let (second, sub) = if tab.subs.is_empty() {
            (longest(after, tab.items.iter().map(|(_, h)| h)), String::new())
        } else {
            let n = longest(after, tab.subs.iter());
            (n, n.map(|n| after[..n].to_string()).unwrap_or_default())
        };
        let Some(n2) = second else {
            let what = if tab.subs.is_empty() { "a card or control" } else { "a sub-page" };
            out.push((at, shown(), format!("the part after \"{}\" is not {what} of that tab", tab.label)));
            continue;
        };
        // Third part: a heading or a control label on that sub-page. Further
        // parts (a button, a dialog's field) are not checked.
        let Some(next) = after[n2..].strip_prefix(ARROW) else { continue };
        if segs.len() < 2 {
            continue;
        }
        let scope = |s: &String| tab.subs.is_empty() || *s == sub;
        if longest(next, tab.items.iter().filter(|(s, _)| scope(s)).map(|(_, t)| t)).is_none() {
            let place = if sub.is_empty() { tab.label.clone() } else { format!("{} → {sub}", tab.label) };
            out.push((at, shown(), format!("the part after \"{place}\" is not a card or control there")));
        }
    }
    out
}

/// The allowlist of page references (`tests/fixtures/page-refs-allow.txt`):
/// `file<TAB>reference<TAB>reason`, `*` for any file.
pub(crate) fn page_ref_allowlist() -> Vec<Allowed> {
    let text = std::fs::read_to_string(Path::new(ROOT).join("src/tests/fixtures/page-refs-allow.txt")).unwrap();
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let p: Vec<&str> = l.split('\t').collect();
            assert!(p.len() == 3 && p[1].contains(" → ") && !p[2].trim().is_empty(), "page-refs-allow.txt: {l}");
            Allowed { file: p[0].into(), text: p[1].into(), reason: p[2].into() }
        })
        .collect()
}

#[test]
fn the_page_reference_parser_knows_the_page() {
    let tabs = places();
    let names: Vec<&str> = tabs.iter().map(|t| t.label.as_str()).collect();
    assert_eq!(names, ["Dashboard", "Live preview", "Clients & users", "System", "Files", "Logs & audit", "Security checks", "Settings"]);
    let bad = |t: &str| bad_page_refs(&tabs, "t", t, &[], &mut BTreeSet::new());
    for ok in [
        "see System → Storage & backup → Schedule.",
        "(Settings → Device → Storage. Costs",
        "Settings → Remote control → Power",
        "Security checks → Checks",
        "Dashboard → Storage & integrity",
        "System → Storage & backup → Network shares → Edit → Encrypt",
        "Settings → Security → Hardware trust",
        "System → Maintenance → Update TapKVM",
    ] {
        assert!(bad(ok).is_empty(), "{ok}: {:?}", bad(ok));
    }
    for wrong in [
        "use System → Backup",
        "Settings → Setup hotspot",
        "Security checks → Firewall → Fix",
        "Clients & users → Linux users",
        "Remote control → Macros",
        "System → Storage & backup → Hotspot",
    ] {
        assert_eq!(bad(wrong).len(), 1, "{wrong}");
    }
    let allow = [Allowed { file: "*".into(), text: "Settings → Devices & services".into(), reason: "Home Assistant".into() }];
    let mut used = BTreeSet::new();
    assert!(bad_page_refs(&tabs, "t", "in Home Assistant: Settings → Devices & services → MQTT", &allow, &mut used).is_empty());
    assert_eq!(used.len(), 1);
}

/// G-H2 (extends P-A9's check to every text a person reads): every
/// "Tab → Sub-page → Card" names places that exist in index.html.
#[test]
fn page_references_name_real_places() {
    let tabs = places();
    let allow = page_ref_allowlist();
    let mut used = BTreeSet::new();
    let mut bad = vec![];
    for t in all_texts() {
        for (_, r, why) in bad_page_refs(&tabs, &t.file, &t.text, &allow, &mut used) {
            bad.push(format!("{}: {r}  ({why})", t.at()));
        }
    }
    let uninstall = std::fs::read_to_string(Path::new(ROOT).join("../../scripts/uninstall.sh")).unwrap();
    for (n, line) in uninstall.lines().enumerate() {
        for (_, r, why) in bad_page_refs(&tabs, "scripts/uninstall.sh", line, &allow, &mut used) {
            bad.push(format!("scripts/uninstall.sh:{}: {r}  ({why})", n + 1));
        }
    }
    let stale = stale_entries(&allow, &used, |a| !a.file.starts_with("docs/") && !a.file.ends_with(".md"));
    assert!(bad.is_empty() && stale.is_empty(), "page references that don't name a real place:\n{}\n{}", bad.join("\n"), stale.join("\n"));
}

fn stale_entries(allow: &[Allowed], used: &BTreeSet<usize>, mine: impl Fn(&Allowed) -> bool) -> Vec<String> {
    allow
        .iter()
        .enumerate()
        .filter(|(n, a)| mine(a) && a.file != "*" && !used.contains(n))
        .map(|(_, a)| format!("page-refs-allow.txt: \"{}\" in {} matches nothing any more ({}); remove it", a.text, a.file, a.reason))
        .collect()
}

/// The docs (docs/*.md but the history: CHANGELOG, devlog, DECISIONS,
/// EXTERNAL-AUDIT, PLAN) name the admin page's places as they are, checked
/// by the same parser as the page itself.
#[test]
fn docs_name_real_places() {
    let tabs = places();
    let allow = page_ref_allowlist();
    let mut used = BTreeSet::new();
    let mut bad = vec![];
    let dir = Path::new(ROOT).join("../../docs");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
    files.sort();
    let mut seen = 0;
    for p in files {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if !name.ends_with(".md") || ["DECISIONS.md", "EXTERNAL-AUDIT.md", "PLAN.md", "CHANGELOG.md"].contains(&name.as_str()) {
            continue;
        }
        seen += 1;
        let file = format!("docs/{name}");
        let text = std::fs::read_to_string(&p).unwrap();
        // Paragraph by paragraph: a reference may wrap onto the next line.
        let mut fenced = false;
        let mut para: (String, Vec<(usize, usize)>) = Default::default();
        let mut flush = |para: &mut (String, Vec<(usize, usize)>), bad: &mut Vec<String>| {
            for (at, r, why) in bad_page_refs(&tabs, &file, &para.0, &allow, &mut used) {
                let line = para.1.iter().rev().find(|(off, _)| *off <= at).map_or(0, |(_, l)| *l);
                bad.push(format!("{file}:{line}: {r}  ({why})"));
            }
            *para = Default::default();
        };
        for (n, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
                flush(&mut para, &mut bad);
                continue;
            }
            if fenced || line.trim().is_empty() || line.trim_start().starts_with('|') {
                flush(&mut para, &mut bad);
                if fenced || line.trim().is_empty() {
                    continue;
                }
            }
            if !para.0.is_empty() {
                para.0.push(' ');
            }
            para.1.push((para.0.len(), n + 1));
            para.0.push_str(&line.trim().replace(['*', '`'], ""));
        }
        flush(&mut para, &mut bad);
    }
    assert!(seen >= 10, "found the docs");
    let stale = stale_entries(&allow, &used, |a| a.file.starts_with("docs/"));
    assert!(
        bad.is_empty() && stale.is_empty(),
        "docs naming places the admin page doesn't have:\n{}\n{}",
        bad.join("\n"),
        stale.join("\n")
    );
}

// ------------------------------------------------------------- wording

/// Whole words (or phrases) of `text`, case ignored.
fn has_words(text: &str, phrase: &str) -> bool {
    let t = text.to_lowercase();
    t.match_indices(phrase).any(|(i, _)| {
        let pre = t[..i].chars().next_back();
        let post = t[i + phrase.len()..].chars().next();
        !pre.is_some_and(|c| c.is_alphanumeric()) && !post.is_some_and(|c| c.is_alphanumeric())
    })
}

/// Words that say nothing (or sell), and the decision-speak "very serious".
const FILLER: &[&str] = &[
    "seamlessly",
    "seamless",
    "robust",
    "ensure",
    "ensures",
    "leverage",
    "comprehensive",
    "effortlessly",
    "powerful",
    "simply",
    "easily",
    "streamline",
    "empower",
    "please note",
    "note that",
    "in order to",
    "utilize",
    "state-of-the-art",
    "cutting-edge",
    "very serious",
];

/// Known exceptions: (file, the words, reason). Empty: keep it that way.
const FILLER_ALLOW: &[(&str, &str, &str)] = &[];

/// G-H1: help text says what happens, without filler, em dashes or
/// "an TapKVM". Covers every text of [`all_texts`]: the pages with their
/// "?" details, titles, placeholders and labels, the scripts' strings
/// (toasts, dialogs, setup page, preview messages), the settings' help and
/// the server's messages.
#[test]
fn help_text_has_no_filler() {
    let mut bad = vec![];
    for t in all_texts() {
        let allowed = |w: &str| FILLER_ALLOW.iter().any(|(f, a, _)| *f == t.file && t.text.contains(a) && w == *a);
        for w in FILLER {
            if has_words(&t.text, w) && !allowed(w) {
                bad.push(format!("{}: \"{w}\" in: {}", t.at(), t.text));
            }
        }
        if t.text.contains('—') && !allowed("—") {
            bad.push(format!("{}: an em dash in: {}", t.at(), t.text));
        }
        if t.text.contains("an TapKVM") {
            bad.push(format!("{}: \"an TapKVM\" in: {}", t.at(), t.text));
        }
    }
    assert!(bad.is_empty(), "filler in help text ({} places):\n{}", bad.len(), bad.join("\n"));
}

/// The "?" details of a page: (line, id, visible text, the visible text of
/// the help line right before it, if there is one).
fn hint_details(src: &str) -> Vec<(usize, String, String, Option<String>)> {
    let mut v = vec![];
    for (at, _) in src.match_indices("<div class=\"hint-detail hidden\" id=\"") {
        let id_at = at + "<div class=\"hint-detail hidden\" id=\"".len();
        let id = &src[id_at..id_at + src[id_at..].find('"').unwrap()];
        let body = &src[id_at..];
        let end = body.find("</div>").unwrap();
        let line = src[..at].strip_suffix("</p>").and_then(|b| b.rfind("<p ").map(|p| visible_text(&b[p..])));
        v.push((line_of(src, at), id.to_string(), visible_text(&format!("<{}", &body[..end])), line));
    }
    v
}

/// G-H3 (with item 10's `no_help_paragraph_runs_long` and
/// `help_details_are_wired`): a "?" detail is short, says something the
/// line above it doesn't, and no help is there twice; the setup page's help
/// lines are as short as the admin page's.
#[test]
fn help_length_and_duplicates() {
    let mut bad = vec![];
    let details = hint_details(INDEX_HTML);
    assert!(details.len() >= 40, "found the details");
    let paragraphs = super::consistency::help_paragraphs();
    let mut seen = std::collections::HashMap::new();
    for (line, id, text, help) in &details {
        if text.chars().count() > 400 {
            bad.push(format!("index.html:{line} {id}: {} characters (at most 400: say less, or link the docs)", text.chars().count()));
        }
        if let Some(first) = seen.insert(text.clone(), *line) {
            bad.push(format!("index.html:{line} {id}: the same detail as line {first}"));
        }
        // The help line it belongs to.
        if let Some(p) = help {
            let p = p.trim_end_matches('?').trim();
            for sentence in p.split(['.', ';', ':']).map(str::trim).filter(|s| s.len() > 25) {
                if text.contains(sentence) {
                    bad.push(format!("index.html:{line} {id}: repeats its help line: \"{sentence}\""));
                }
            }
        }
    }
    for (line, t) in &paragraphs {
        if t.len() > 25 && details.iter().any(|(_, _, d, _)| d == t) {
            bad.push(format!("index.html:{line}: a help line that is also a \"?\" detail: {t}"));
        }
    }
    // The setup page's help lines: as short as the admin page's.
    for (at, _) in SETUP_HTML.match_indices("<p class=\"muted") {
        let body = &SETUP_HTML[at..at + SETUP_HTML[at..].find("</p>").unwrap()];
        let t = visible_text(&format!("{body}>"));
        if t.chars().count() > 160 {
            bad.push(format!("setup.html:{}: {} characters: {t}", line_of(SETUP_HTML, at), t.chars().count()));
        }
    }
    assert!(bad.is_empty(), "help length and repeats:\n{}", bad.join("\n"));
}

/// Where "SD card" is the subject, not the system disk: (file, words, reason).
const SD_ALLOW: &[(&str, &str, &str)] = &[
    ("index.html", "SD card errors", "what the Health page reads from SD cards"),
    ("src/jobs.rs", "SD card errors", "what the health job reads from SD cards"),
    ("index.html", "On an SD card or eMMC, or an unknown disk", "the disks a recording asks about first"),
    ("src/risk.rs", "On an SD card, eMMC or a disk of unknown kind", "the disks a recording asks about first"),
    ("src/recording.rs", "simulated SD card", "the development build's simulated disk"),
    ("index.html", "Fewer saves spare flash storage (SD card, eMMC)", "the kinds of disk that wear out"),
];

/// G-H4: the system disk is whatever the device has (an SD card, eMMC, an
/// SSD…): no text calls it "the SD card" or "the card". A string that is
/// only "SD card" is the detected kind, shown as found.
#[test]
fn storage_wording_follows_hardware() {
    let mut bad = vec![];
    let mut used = BTreeSet::new();
    for t in all_texts() {
        if t.text == "SD card" {
            continue;
        }
        let l = t.text.to_lowercase();
        let hits = ["sd card", "sd-card", "the card", "on sd", "to sd", "flushes to sd"]
            .iter()
            .filter(|w| {
                l.match_indices(**w).any(|(i, _)| {
                    let post = l[i + w.len()..].chars().next();
                    let pre = l[..i].chars().next_back();
                    !pre.is_some_and(char::is_alphanumeric) && !post.is_some_and(char::is_alphanumeric)
                })
            })
            .count();
        if hits == 0 {
            continue;
        }
        match SD_ALLOW.iter().position(|(f, w, _)| *f == t.file && t.text.contains(w)) {
            Some(n) => {
                used.insert(n);
            }
            None => bad.push(format!("{}: {}", t.at(), t.text)),
        }
    }
    for (n, (f, w, why)) in SD_ALLOW.iter().enumerate() {
        if !used.contains(&n) {
            bad.push(format!("SD_ALLOW: \"{w}\" in {f} matches nothing any more ({why}); remove it"));
        }
    }
    assert!(
        bad.is_empty(),
        "texts that call the system disk an SD card (say \"system disk\", or use the detected kind):\n{}",
        bad.join("\n")
    );
}

/// A decision number ("D44") in `h`.
fn cites_decision(h: &str) -> bool {
    h.match_indices('D')
        .any(|(i, _)| h[i + 1..].starts_with(|c: char| c.is_ascii_digit()) && !h[..i].ends_with(|c: char| c.is_alphanumeric()))
}

/// G-H5: the settings' help (`admin config show`) speaks to an admin: no
/// decision numbers (they stay in the code's comments). The same for what
/// the pages show and the jobs' descriptions (System → Jobs).
#[test]
fn config_help_has_no_decision_numbers() {
    let helps = crate::config_schema::SCHEMA.iter().map(|k| (k.key, k.help)).chain(crate::config_schema::INTERNAL.iter().copied());
    let mut bad: Vec<String> = helps.filter(|(_, h)| cites_decision(h)).map(|(k, h)| format!("{k}: {h}")).collect();
    for t in all_texts() {
        let shown = !t.file.starts_with("src/") || t.file == "src/jobs.rs" && !t.text.starts_with("# ");
        if shown && cites_decision(&t.text) {
            bad.push(format!("{}: {}", t.at(), t.text));
        }
    }
    assert!(bad.is_empty(), "decision numbers in what admins read:\n{}", bad.join("\n"));
}

/// A "?" is its own button next to what it explains: a button inside a
/// button is closed by the browser at the inner one, which left the outer
/// one empty (Full screen, Access review, Send break had no text).
#[test]
fn no_button_inside_a_button() {
    let mut bad = vec![];
    let mut open: Option<String> = None;
    let mut unit = usize::MAX;
    for t in super::web_guards::form_fields() {
        if t.unit != unit {
            unit = t.unit;
            open = None;
        }
        match t.tag.as_str() {
            "button" => {
                if let Some(o) = &open {
                    bad.push(format!("{}:{} a <button> inside <button {o}>", t.file, t.line));
                }
                open = Some(t.key());
            }
            "/button" => open = None,
            _ => {}
        }
    }
    assert!(bad.is_empty(), "buttons inside buttons (put the \"?\" after the button):\n{}", bad.join("\n"));
}

/// Item 17, H1-H58: each text that was wrong, vague or filler says what the
/// code does now: (file, the old words that must be gone, the new words).
/// The class-wide guards above keep them from coming back in new places.
const REWRITTEN: &[(&str, &str, &str)] = &[
    // H1: the unlock lasts session.elevated_minutes (5-60, default 20), not always 20.
    ("web/app.js", "unlock these actions for 20 minutes", "to unlock serious actions for ${esc(state.elevatedMinutes)} minutes"),
    ("web/index.html", "very serious actions are unlocked", "Elevated: serious actions are unlocked for now"),
    ("src/api/sessions.rs", "", "\"elevated_minutes\": crate::sessions_cfg::SessionTimes::load(&app).elevated_minutes"),
    // H5, H6
    (
        "web/index.html",
        "plugged into this box or talked to it",
        "USB devices plugged into this device, and other devices seen on the network recently.",
    ),
    ("web/index.html", "Keys your browser or computer keeps for itself", "Your browser and computer keep some keys for themselves"),
    // H12, H13: nosuid/nodev in plain words.
    ("web/index.html", "without program or device files", "Nothing on it can run as a program"),
    ("web/index.html", "Mounted without program", "Nothing on them can run as a program."),
    // H14, H16
    ("web/index.html", "on a new SD card or another device", "on a new system disk or another device"),
    ("web/index.html", "Add public key(s)", "Add public keys: paste them or choose a .pub file"),
    // H18
    ("src/jobs.rs", "Save logs and settings to the SD card", "Save logs and settings to disk"),
    // H19: System → Maintenance → Update TapKVM.
    ("src/jobs.rs", "System → Update)", "(System → Maintenance → Update TapKVM)"),
    ("src/api/update.rs", "System → Update", "(System → Maintenance → Update TapKVM)"),
    ("src/netd_admin/restore.rs", "System → Update)", "update TapKVM first (System → Maintenance → Update TapKVM)"),
    // H20: the job's schedule can be off, daily or weekly.
    ("web/index.html", "checks daily.", "checks on its schedule, daily by default."),
    // H21
    ("web/index.html", "", "View shows text, images, PDF and recordings."),
    // H22
    ("web/app.js", "Security checks → Firewall", "(Security checks → Checks) installs nftables."),
    ("src/netd_firewall.rs", "Security checks → Firewall", "Security checks → Checks, installs nftables"),
    // H23-H32: compliance advice names real places.
    ("src/compliance.rs", "Clients & users → Linux users", "under System → Linux users & SSH"),
    ("src/compliance.rs", "under Settings → Setup hotspot", "under Settings → Network → Setup hotspot"),
    ("src/lib.rs", "in Settings → Setup hotspot", "in Settings → Network → Setup hotspot"),
    ("src/netd/mod.rs", "in Settings → Setup hotspot", "in Settings → Network → Setup hotspot"),
    ("src/compliance.rs", "under System → TLS certificate", "under System → Maintenance → TLS certificate"),
    ("src/compliance.rs", "under Settings → Alerts ", "under Settings → Integrations → Alerts & log forwarding"),
    ("src/compliance.rs", "SD-card writes", "Settings → Device → Storage. Costs a few writes an hour to the system disk."),
    ("src/compliance.rs", "System → Packages", "System → Terminal & packages shows what is waiting."),
    ("src/compliance.rs", "System → Scheduled backups", "System → Storage & backup → Schedule, to a USB drive or network share."),
    ("src/compliance.rs", "its SD card is lost", "its system disk is lost. Set one under System → Storage & backup → Recovery passphrase"),
    ("src/compliance.rs", "check the SD card", "check the system disk (Dashboard → Storage & integrity)."),
    ("src/compliance.rs", "encrypted: Storage & backup", "System → Storage & backup → Network shares → Edit → Encrypt."),
    // H34, H35: the system disk, whatever it is.
    ("web/index.html", "saves them to the card", "saves them to the system disk with a check"),
    ("web/index.html", "spare the card", "Fewer saves spare flash storage (SD card, eMMC)"),
    ("web/index.html", "system log on the SD card", "Keep the Linux system log on the system disk (survives reboots)"),
    ("src/config_schema.rs", "system log on the SD card", "keep the system log on the system disk (survives reboots)"),
    // H36: the budget's range, default and effect (and no "measured" that never was).
    ("web/index.html", "", "Upload speed shared by all viewers, 1000 to 200000 kbit/s"),
    ("src/config_schema.rs", "(empty = measured)", "16000 by default"),
    // H37, H38, H39
    ("web/index.html", "", "Defaults: 12 hours, 30 minutes, 20 minutes and 90 days."),
    ("web/index.html", "", "0 or empty records until you press Stop. The maximum is 1440 min (24 h)."),
    ("web/index.html", "drops to 720p only if Wi-Fi", "the bitrate drops first, then the picture goes to 720p"),
    // H43-H53: server messages name the sub-page.
    ("src/power.rs", "(Settings → Power)", "(Settings → Remote control → Power)"),
    ("src/console.rs", "(Settings → Serial console)", "(Settings → Remote control → Serial console)"),
    ("src/api/settings.rs", "(Settings → Web terminal)", "(System → Terminal & packages → Web terminal)"),
    ("src/api/settings.rs", "(Security page)", "(Security checks → Checks). Undo that fix first"),
    ("src/diagnose.rs", "(Settings → HDMI input mode", "(Settings → Video & audio → HDMI input mode"),
    ("web/pure.js", "on this box (Settings → Video & audio)", "off on this device (Settings → Video & audio → Audio)"),
    ("src/api/public.rs", "use Settings → Time", "use Settings → Device → Time"),
    ("src/api/public.rs", "see Status for", "see Settings → Security → Hardware trust for the recovery steps"),
    ("src/hwtrust/mod.rs", "(Settings → Backups", "(System → Storage & backup → Backups, or the root command line)"),
    ("src/netd_admin/files.rs", "System → Backup ", "Use System → Storage & backup → Backups to copy it"),
    ("../../scripts/uninstall.sh", "(System → Backup)", "(System → Storage & backup → Backups)"),
    ("src/config_schema.rs", "(Remote control → Macros)", "(Settings → Remote control → Macros)"),
    ("src/config_schema.rs", "change on System → Network shares", "change on System → Storage & backup → Network shares"),
    ("src/ha_mqtt.rs", "(Settings → Home Assistant)", "(Settings → Integrations → Home Assistant)"),
    // H54, H57
    ("src/config_schema.rs", "an TapKVM", "or a TapKVM HID bridge"),
    ("web/app.js", "Authenticator enabled —", "Authenticator enabled. You need a code at sign-in."),
    // One wording for the full-screen button, as in the viewer and the docs.
    ("web/index.html", "Exit fullscreen", "<button class=\"btn btn-sm\" id=\"fs-exit\">Exit full screen</button>"),
    ("web/preview.js", "\"Exit fullscreen\"", "\"Exit full screen\" : \"Full screen\""),
];

#[test]
fn item_17_texts_say_what_the_code_does() {
    let mut bad = vec![];
    for (file, old, new) in REWRITTEN {
        let text = std::fs::read_to_string(Path::new(ROOT).join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        if !old.is_empty() && text.contains(old) {
            bad.push(format!("{file}: still says \"{old}\""));
        }
        if !text.contains(new) {
            bad.push(format!("{file}: doesn't say \"{new}\""));
        }
    }
    assert!(bad.is_empty(), "item 17 texts:\n{}", bad.join("\n"));
}

/// The security checks' words as the page gets them (GET /api/compliance):
/// every title, detail and advice names real places and no SD card.
#[tokio::test]
async fn security_check_texts_name_real_places() {
    let (app, _rx) = super::test_app();
    let mut h = super::Http::new(&app);
    assert_eq!(h.login_web("admin", super::ADMIN_PW.as_str(), None).await.status, axum::http::StatusCode::OK);
    let r = h.get("/api/compliance").await.json;
    let checks = r["checks"].as_array().expect("checks");
    assert!(checks.len() >= 15, "{}", checks.len());
    let tabs = places();
    let allow = page_ref_allowlist();
    let mut bad = vec![];
    for c in checks {
        for f in ["title", "detail", "advice"] {
            let t = c[f].as_str().unwrap_or("");
            for (_, r, why) in bad_page_refs(&tabs, "src/compliance.rs", t, &allow, &mut BTreeSet::new()) {
                bad.push(format!("{} {f}: {r} ({why})", c["id"]));
            }
            if t.contains("SD card") || t.contains("the card") {
                bad.push(format!("{} {f}: {t}", c["id"]));
            }
        }
    }
    assert!(bad.is_empty(), "security check texts:\n{}", bad.join("\n"));
}
