//! Viewing files in the browser (item 9): HTTP byte ranges and the content
//! type a file is shown as. Shared by the file manager's viewer (through the
//! root helper) and the recordings' viewer.

use serde::{Deserialize, Serialize};

/// The most an open-ended range (`bytes=5-`, what players ask for) gets in
/// one answer; the player asks again for the rest.
pub const OPEN_CHUNK: u64 = 8 << 20;

/// What to send for a `Range` header against a file of `total` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Plan {
    /// The whole file, 200 (no `Range`, or one that isn't a single valid range).
    Full,
    /// 206: `len` bytes from `offset`.
    Part { offset: u64, len: u64 },
    /// 416: nothing of the file is in the range.
    Unsatisfiable,
}

/// One `bytes=` range against `total` bytes (RFC 9110 §14). Several ranges,
/// other units and malformed ones are ignored: the whole file is sent.
pub fn parse_range(header: Option<&str>, total: u64) -> Plan {
    let Some(spec) = header.map(str::trim).and_then(|h| h.strip_prefix("bytes=")) else { return Plan::Full };
    if spec.contains(',') {
        return Plan::Full;
    }
    let Some((a, b)) = spec.trim().split_once('-') else { return Plan::Full };
    let num = |s: &str| if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) { None } else { s.parse::<u64>().ok() };
    match (a.trim(), b.trim()) {
        ("", n) => match num(n) {
            None => Plan::Full,
            Some(0) => Plan::Unsatisfiable,
            Some(_) if total == 0 => Plan::Unsatisfiable,
            Some(n) => {
                let len = n.min(total);
                Plan::Part { offset: total - len, len }
            }
        },
        (s, "") => match num(s) {
            None => Plan::Full,
            Some(s) if s >= total => Plan::Unsatisfiable,
            Some(s) => Plan::Part { offset: s, len: (total - s).min(OPEN_CHUNK) },
        },
        (s, e) => match (num(s), num(e)) {
            (Some(s), Some(e)) if s <= e => {
                if s >= total {
                    Plan::Unsatisfiable
                } else {
                    Plan::Part { offset: s, len: e.min(total - 1) - s + 1 }
                }
            }
            _ => Plan::Full,
        },
    }
}

/// The content type a file is shown as, and whether it may be shown inline.
/// Web pages and SVG (which can run scripts) are only ever shown as text.
pub fn view_type(name: &str) -> (&'static str, bool) {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "txt" | "log" | "md" | "json" | "conf" | "cfg" | "ini" | "toml" | "yaml" | "yml" | "csv" | "sh" | "service" | "html" | "htm"
        | "svg" | "xml" | "js" | "css" => ("text/plain; charset=utf-8", true),
        "png" => ("image/png", true),
        "jpg" | "jpeg" => ("image/jpeg", true),
        "gif" => ("image/gif", true),
        "webp" => ("image/webp", true),
        "pdf" => ("application/pdf", true),
        "mkv" => ("video/x-matroska", true),
        "webm" => ("video/webm", true),
        "mp4" => ("video/mp4", true),
        _ => ("application/octet-stream", false),
    }
}

/// The answer's status and headers for `name` (`total` bytes) under `plan`
/// (the body is added by the caller).
pub fn head(name: &str, total: u64, plan: Plan) -> axum::http::response::Builder {
    use axum::http::{StatusCode, header};
    let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).collect();
    let (ctype, inline) = view_type(name);
    let b = axum::http::Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, "sandbox; default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'self'")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONTENT_DISPOSITION, format!("{}; filename=\"{safe}\"", if inline { "inline" } else { "attachment" }));
    match plan {
        Plan::Full => b.status(StatusCode::OK).header(header::CONTENT_TYPE, ctype).header(header::CONTENT_LENGTH, total),
        Plan::Part { offset, len } => b
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, ctype)
            .header(header::CONTENT_LENGTH, len)
            .header(header::CONTENT_RANGE, format!("bytes {offset}-{}/{total}", offset + len - 1)),
        Plan::Unsatisfiable => b
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{total}"))
            .header(header::CONTENT_LENGTH, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        let p = |h: &str, t: u64| parse_range(Some(h), t);
        assert_eq!(p("bytes=0-99", 1000), Plan::Part { offset: 0, len: 100 });
        assert_eq!(p("bytes=0-99", 7), Plan::Part { offset: 0, len: 7 }, "an end past the file is cut");
        assert_eq!(p("bytes=2-4", 7), Plan::Part { offset: 2, len: 3 });
        assert_eq!(p("bytes=5-", 7), Plan::Part { offset: 5, len: 2 });
        assert_eq!(p("bytes=0-", 100 << 20), Plan::Part { offset: 0, len: OPEN_CHUNK }, "open ranges come in chunks");
        assert_eq!(p("bytes=-5", 7), Plan::Part { offset: 2, len: 5 });
        assert_eq!(p("bytes=-50", 7), Plan::Part { offset: 0, len: 7 });
        assert_eq!(p("bytes=-0", 7), Plan::Unsatisfiable);
        assert_eq!(p("bytes=9-3", 7), Plan::Full, "backwards: ignored, the whole file");
        assert_eq!(p("bytes=7-", 7), Plan::Unsatisfiable);
        assert_eq!(p("bytes=100-200", 7), Plan::Unsatisfiable);
        assert_eq!(p("bytes=0-", 0), Plan::Unsatisfiable, "an empty file has no bytes to give");
        assert_eq!(p("bytes=-1", 0), Plan::Unsatisfiable);
        assert_eq!(p("bytes=0-1,4-5", 7), Plan::Full, "several ranges: the whole file");
        assert_eq!(p("items=0-1", 7), Plan::Full);
        assert_eq!(p("bytes=x-1", 7), Plan::Full);
        assert_eq!(p("bytes=+1-2", 7), Plan::Full);
        assert_eq!(parse_range(None, 7), Plan::Full);
    }

    #[test]
    fn view_types() {
        for (n, t, inline) in [
            ("a.txt", "text/plain; charset=utf-8", true),
            ("syslog.LOG", "text/plain; charset=utf-8", true),
            ("README.md", "text/plain; charset=utf-8", true),
            ("x.json", "text/plain; charset=utf-8", true),
            ("nginx.conf", "text/plain; charset=utf-8", true),
            ("page.html", "text/plain; charset=utf-8", true),
            ("page.HTM", "text/plain; charset=utf-8", true),
            ("logo.svg", "text/plain; charset=utf-8", true),
            ("feed.xml", "text/plain; charset=utf-8", true),
            ("a.png", "image/png", true),
            ("a.JPG", "image/jpeg", true),
            ("a.jpeg", "image/jpeg", true),
            ("a.gif", "image/gif", true),
            ("a.webp", "image/webp", true),
            ("manual.pdf", "application/pdf", true),
            ("tapkvm-x.mkv", "video/x-matroska", true),
            ("a.webm", "video/webm", true),
            ("a.MP4", "video/mp4", true),
            ("a.tar.gz", "application/octet-stream", false),
            ("noext", "application/octet-stream", false),
        ] {
            assert_eq!(view_type(n), (t, inline), "{n}");
        }
    }

    #[test]
    fn heads() {
        let h = head("a b<script>.html", 7, Plan::Part { offset: 2, len: 3 }).body(()).unwrap();
        let g = |k: &str| h.headers()[k].to_str().unwrap().to_string();
        assert_eq!(h.status(), 206);
        assert_eq!((g("content-range"), g("content-length"), g("accept-ranges")), ("bytes 2-4/7".into(), "3".into(), "bytes".into()));
        assert_eq!(g("content-type"), "text/plain; charset=utf-8");
        assert_eq!(g("content-disposition"), "inline; filename=\"abscript.html\"");
        assert!(g("content-security-policy").contains("sandbox") && g("content-security-policy").contains("default-src 'none'"));
        let u = head("a", 7, Plan::Unsatisfiable).body(()).unwrap();
        assert_eq!((u.status().as_u16(), u.headers()["content-range"].to_str().unwrap()), (416, "bytes */7"));
        assert!(
            head("a.bin", 7, Plan::Full).body(()).unwrap().headers()["content-disposition"].to_str().unwrap().starts_with("attachment")
        );
    }
}
