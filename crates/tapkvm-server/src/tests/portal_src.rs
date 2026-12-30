//! The sources of the admin page (`portal/src`, Vue) for the guards that compare the page
//! with the server and the documents: the texts that a person reads, and the names of the
//! pages, cards and buttons.

use super::help_text::{Tab, Text, js_strings, js_texts, line_of};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Each source file but the tests: the path from `portal/src/`, and the text.
pub(crate) fn files() -> &'static [(String, String)] {
    static ALL: OnceLock<Vec<(String, String)>> = OnceLock::new();
    ALL.get_or_init(|| {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                if e.path().is_dir() { walk(&e.path(), out) } else { out.push(e.path()) }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../portal/src");
        let mut v = vec![];
        walk(&root, &mut v);
        v.sort();
        let name = |p: &Path| p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        v.iter()
            .map(|p| (name(p), p))
            .filter(|(n, _)| {
                [".vue", ".ts", ".js"].iter().any(|e| n.ends_with(e))
                    && !n.ends_with(".test.ts")
                    && !n.starts_with("test/")
                    && !n.starts_with("guards/")
            })
            .map(|(n, p)| (n, std::fs::read_to_string(p).unwrap()))
            .collect()
    })
}

pub(crate) fn file(name: &str) -> &'static str {
    &files().iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("portal/src/{name}")).1
}

/// All sources in one text.
pub(crate) fn all() -> String {
    files().iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>().join("\n")
}

/// One piece of a template.
enum Piece<'a> {
    /// Text between tags.
    Text(&'a str),
    /// The expression in `{{ … }}`.
    Hole(&'a str),
    /// A tag: its name (`/b` for an end), and the names and values of its attributes.
    Tag(&'a str, Vec<(&'a str, &'a str)>),
}

/// The pieces of a Vue template with their offsets. A ">" in an attribute does not end a tag.
fn pieces(s: &str) -> Vec<(usize, Piece<'_>)> {
    let (mut out, mut i) = (vec![], 0);
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").map_or(rest.len(), |e| e + 3);
        } else if let Some(hole) = rest.strip_prefix("{{") {
            let e = hole.find("}}").unwrap_or(hole.len());
            out.push((i + 2, Piece::Hole(&hole[..e])));
            i += (e + 4).min(rest.len());
        } else if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/') {
            let name = &rest[1..1 + rest[1..].find(|c: char| c.is_whitespace() || c == '>').unwrap_or(rest.len() - 1)];
            let (mut j, mut attrs) = (1 + name.len(), vec![]);
            while j < rest.len() && !rest[j..].starts_with('>') {
                let a = &rest[j..];
                let len = a.find(|c: char| c.is_whitespace() || matches!(c, '=' | '>')).unwrap_or(a.len());
                if len == 0 {
                    j += 1;
                } else if let Some(v) = a[len..].strip_prefix("=\"") {
                    let e = v.find('"').unwrap_or(v.len());
                    attrs.push((&a[..len], &v[..e]));
                    j += len + 2 + e + 1;
                } else {
                    j += len;
                }
            }
            out.push((i, Piece::Tag(name, attrs)));
            i += j + 1;
        } else {
            let e = rest
                .char_indices()
                .skip(1)
                .find(|(k, _)| rest[*k..].starts_with('<') || rest[*k..].starts_with("{{"))
                .map_or(rest.len(), |(k, _)| k);
            out.push((i, Piece::Text(&rest[..e])));
            i += e;
        }
    }
    out
}

/// The template of a page or card, with its offset in the file.
fn template(src: &str) -> (usize, &str) {
    src.find("\n<template>").map_or((src.len(), ""), |i| (i + 1, &src[i + 1..]))
}

fn decoded(s: &str) -> String {
    super::consistency::visible_text(s)
}

/// Every text of the portal that a person can read. A text ends where a block ends.
pub(crate) fn texts() -> Vec<Text> {
    const INLINE: [&str; 11] = ["b", "/b", "i", "/i", "code", "/code", "span", "/span", "a", "/a", "br"];
    let mut out = vec![];
    for (name, src) in files() {
        let file = format!("portal/{name}");
        let (base, tpl) = if name.ends_with(".vue") { template(src) } else { (src.len(), "") };
        out.extend(js_texts(&file, &src[..base]));
        let mut add = |at: usize, text: String| {
            let text = decoded(&text);
            if !text.is_empty() {
                out.push(Text { file: file.clone(), line: line_of(src, base + at), text });
            }
        };
        let (mut run, mut from) = (String::new(), 0);
        for (at, p) in pieces(tpl) {
            match p {
                Piece::Text(t) => {
                    if run.trim().is_empty() {
                        from = at;
                    }
                    run.push_str(t);
                }
                Piece::Hole(e) => {
                    run.push('…');
                    js_strings(e, 0, &mut |_, s| add(at, s));
                }
                Piece::Tag(t, attrs) => {
                    if !INLINE.contains(&t) {
                        add(from, std::mem::take(&mut run));
                    }
                    for (k, v) in attrs {
                        if k.starts_with([':', '@', '#']) || k.starts_with("v-") {
                            js_strings(v, 0, &mut |_, s| add(at, s));
                        } else if ["title", "placeholder", "aria-label", "label", "action"].contains(&k) {
                            add(at, v.to_string());
                        }
                    }
                }
            }
        }
        add(from, run);
    }
    out
}

/// The sources that a page shows: itself and what it imports, at any depth.
fn shown_by(page: &str, seen: &mut Vec<String>) {
    if seen.iter().any(|s| s == page) || !files().iter().any(|(n, _)| n == page) {
        return;
    }
    seen.push(page.to_string());
    for part in file(page).split("from '").skip(1) {
        let from = part.split('\'').next().unwrap();
        let to = match from.strip_prefix("@/") {
            Some(t) => t.to_string(),
            None => match from.strip_prefix("./") {
                Some(t) => format!("{}/{t}", page.rsplit_once('/').map_or("", |p| p.0)),
                None => continue,
            },
        };
        if to.ends_with(".vue") {
            shown_by(&to, seen);
        }
    }
}

/// Where a name in a `{{ … }}` gets its text: a line of the page's script, or a helper
/// of pure.js.
fn definition<'a>(src: &'a str, name: &str) -> &'a str {
    if name.is_empty() {
        return "";
    }
    if let Some(i) = src.find(&format!("\nconst {name} = ")) {
        return src[i + 1..].lines().next().unwrap();
    }
    let pure = file("lib/pure.js");
    let Some(i) = pure.find(&format!("\nexport function {name}(")) else { return "" };
    &pure[i..i + pure[i..].find("\n}").unwrap()]
}

/// The headings, and the names of buttons and fields, of a page and its cards.
fn names(page: &str) -> Vec<String> {
    const NAMED: [&str; 9] = ["h2", "h3", "h4", "button", "label", "legend", "summary", "a", "b"];
    let mut sources = vec![];
    shown_by(page, &mut sources);
    assert!(!sources.is_empty(), "portal/src/{page}");
    let mut out = vec![];
    for src in sources.iter().map(|s| file(s)) {
        let (base, tpl) = template(src);
        let mut open: Vec<(&str, String)> = vec![];
        for (_, p) in pieces(tpl) {
            match p {
                Piece::Text(t) => open.iter_mut().for_each(|o| o.1.push_str(t)),
                // One of several names: `{{ on ? 'Turn off' : 'Turn on' }}`.
                Piece::Hole(e) => {
                    js_strings(e, 0, &mut |_, s| out.push(s));
                    for word in e.split(|c: char| !c.is_alphanumeric()) {
                        js_strings(definition(src, word), 0, &mut |_, s| out.push(s));
                    }
                }
                Piece::Tag(t, attrs) => {
                    if let Some(end) = t.strip_prefix('/') {
                        if let Some(o) = open.pop_if(|o| o.0 == end) {
                            out.push(o.1);
                        }
                    } else if NAMED.contains(&t) {
                        open.push((t, String::new()));
                    }
                    out.extend(attrs.iter().filter(|(k, _)| ["label", "aria-label", "action"].contains(k)).map(|(_, v)| v.to_string()));
                }
            }
        }
        // The dialogs and lists that a script describes.
        for key in ["title: ", "label: ", "action: "] {
            for part in src[..base].split(key).skip(1) {
                if let Some(s) = part.strip_prefix('\'') {
                    out.push(s.split('\'').next().unwrap().to_string());
                }
            }
        }
    }
    out.iter().map(|t| decoded(t).trim_end_matches('…').trim().to_string()).filter(|t| !t.is_empty()).collect()
}

/// The menu of the admin page: its tabs, their pages, and what each page shows.
pub(crate) fn places() -> Vec<Tab> {
    let menu = file("lib/pages.ts");
    let menu = &menu[menu.find("pages: Page[] = [").unwrap()..];
    let menu = &menu[..menu.find("\n]").unwrap()];
    let mut tabs: Vec<(String, Tab)> = vec![];
    for line in menu.split("name: '").skip(1) {
        let name = line.split('\'').next().unwrap();
        let title = line.split("title: '").nth(1).unwrap().split('\'').next().unwrap().to_string();
        // A page of a tab has a short text about it.
        if line.contains("about: ") {
            let (tab_name, tab) = tabs.last_mut().unwrap();
            tab.items.extend(names(&format!("pages/{tab_name}/{name}.vue")).into_iter().map(|t| (title.clone(), t)));
            tab.subs.push(title);
        } else {
            tabs.push((name.to_string(), Tab { label: title, subs: vec![], items: vec![] }));
        }
    }
    for (name, tab) in tabs.iter_mut().filter(|(_, t)| t.subs.is_empty()) {
        tab.items = names(&format!("pages/{name}.vue")).into_iter().map(|t| (String::new(), t)).collect();
    }
    tabs.into_iter().map(|(_, t)| t).collect()
}
