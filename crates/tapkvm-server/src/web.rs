//! Embedded web GUI (DECISIONS.md D14, D225): the files in `crates/tapkvm-server/web/`
//! are compiled into the binary, so there is no separate install step. They are
//! the build of `portal/` (scripts/build-portal.sh), and they are in the repository:
//! a build of the server needs no Node.

use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Mutex;

#[derive(RustEmbed)]
#[folder = "web/"]
pub struct Assets;

const CSP: &str = "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'";

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// The folder of the built scripts, styles and fonts. Each name has a hash of the contents.
const BUILT: &str = "assets/";

pub fn serve(path: &str) -> Response {
    // Another content has another name, so the browser never has to ask again.
    let cache = if path.starts_with(BUILT) { "public, max-age=31536000, immutable" } else { "no-cache" };
    match Assets::get(path) {
        Some(f) => (
            [
                (header::CONTENT_TYPE, mime(path)),
                (header::CACHE_CONTROL, cache),
                (header::CONTENT_SECURITY_POLICY, CSP),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::REFERRER_POLICY, "no-referrer"),
            ],
            f.data.into_owned(),
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

// ------------------------------------------------ crawlers and scanners (D63)

/// Sent on every response: no search index, archive, snippet, translation or
/// AI training/use (`noai`/`noimageai` and the TDM reservation are the
/// emerging opt-out signals). Well-behaved crawlers obey; the rest is handled
/// by [`no_crawlers`] and, above all, by not exposing the device to the internet.
pub const ROBOTS_TAG: &str = "noindex, nofollow, noarchive, nosnippet, noimageindex, notranslate, noai, noimageai";

/// User-Agent fragments (lowercase) refused with 403 before anything else
/// runs: AI crawlers and assistants' fetchers, Common Crawl, web archives,
/// search engines and internet-wide scanners that identify themselves.
/// Scanners that hide their identity (Shodan uses generic agents) are not
/// stopped by this; the real defence is keeping TapKVM on the LAN/VPN (SECURITY.md).
pub const BLOCKED_AGENTS: &[&str] = &[
    // AI crawlers and fetchers
    "gptbot",
    "chatgpt-user",
    "oai-searchbot",
    "claudebot",
    "claude-web",
    "claude-user",
    "claude-searchbot",
    "anthropic-ai",
    "google-extended",
    "googleother",
    "perplexitybot",
    "perplexity-user",
    "bytespider",
    "amazonbot",
    "applebot",
    "meta-externalagent",
    "meta-externalfetcher",
    "facebookbot",
    "diffbot",
    "cohere-ai",
    "cohere-training",
    "youbot",
    "ai2bot",
    "omgili",
    "imagesiftbot",
    "timpibot",
    "petalbot",
    "mistralai-user",
    "duckassistbot",
    "firecrawl",
    // Common Crawl and archives
    "ccbot",
    "ia_archiver",
    "archive.org_bot",
    "heritrix",
    "wayback",
    // Search engines and SEO crawlers
    "googlebot",
    "bingbot",
    "yandex",
    "baiduspider",
    "duckduckbot",
    "slurp",
    "semrush",
    "ahrefs",
    "mj12bot",
    "dotbot",
    // Internet-wide scanners that say who they are
    "shodan",
    "censys",
    "zgrab",
    "masscan",
    "nmap",
    "expanse",
    "internet-measurement",
    "netcraft",
    "leakix",
    "onyphe",
    "binaryedge",
    "criminalip",
];

pub fn blocked_agent(ua: &str) -> bool {
    let ua = ua.to_ascii_lowercase();
    BLOCKED_AGENTS.iter().any(|b| ua.contains(b))
}

/// Middleware for every listener: refuse known crawlers/scanners, and label
/// every response as not-for-indexing/archiving/AI.
pub async fn no_crawlers(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let ua = req.headers().get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    let mut res = if blocked_agent(ua) { (StatusCode::FORBIDDEN, "forbidden").into_response() } else { next.run(req).await };
    let h = res.headers_mut();
    h.insert("x-robots-tag", HeaderValue::from_static(ROBOTS_TAG));
    h.insert("tdm-reservation", HeaderValue::from_static("1"));
    res
}

/// Does the client take gzip (`Accept-Encoding`)?
fn takes_gzip(h: &HeaderMap) -> bool {
    h.get_all(header::ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|e| {
        let mut p = e.split(';').map(str::trim);
        p.next().is_some_and(|n| n.eq_ignore_ascii_case("gzip"))
            && !p.any(|q| q.strip_prefix("q=").and_then(|q| q.parse::<f32>().ok()) == Some(0.0))
    })
}

/// A page file compressed, made once and kept.
async fn gzipped(path: &str) -> Option<Bytes> {
    static MADE: Mutex<BTreeMap<String, Bytes>> = Mutex::new(BTreeMap::new());
    if let Some(b) = MADE.lock().unwrap().get(path) {
        return Some(b.clone());
    }
    let raw = Assets::get(path)?.data;
    // Some tenths of a second on a small board: not on a thread that the stream uses.
    let made = tokio::task::spawn_blocking(move || {
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&raw).and_then(|()| z.finish())
    });
    let b = Bytes::from(made.await.ok()?.ok()?);
    MADE.lock().unwrap().insert(path.to_string(), b.clone());
    Some(b)
}

/// [`serve`], with the text files compressed for a browser that takes it: the
/// page crosses the same radio as the video.
pub async fn serve_page(path: &str, h: &HeaderMap) -> Response {
    let mut r = serve(path);
    if r.status() != StatusCode::OK || !matches!(path.rsplit('.').next(), Some("html" | "js" | "css")) {
        return r;
    }
    r.headers_mut().insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    if takes_gzip(h)
        && let Some(b) = gzipped(path).await
    {
        r.headers_mut().insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        *r.body_mut() = b.into();
    }
    r
}

pub async fn static_handler(uri: Uri, h: HeaderMap) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, axum::Json(serde_json::json!({"error": "not found"}))).into_response();
    }
    if path == "favicon.ico" {
        return serve("favicon-32.png");
    }
    if path.starts_with(BUILT) {
        return serve_page(path, &h).await;
    }
    if path.is_empty() || path == "setup.html" || Assets::get(path).is_none() {
        return serve_page("index.html", &h).await;
    }
    serve_page(path, &h).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Http, test_app};

    fn unzip(b: &[u8]) -> Vec<u8> {
        use std::io::Read;
        let mut v = vec![];
        flate2::read::GzDecoder::new(b).read_to_end(&mut v).unwrap();
        v
    }

    /// After an update, an open page can ask for a file of the old version. The
    /// answer is 404 and never the page itself, which a browser cannot run as a script.
    #[tokio::test]
    async fn a_missing_page_file_is_not_answered_with_the_page() {
        let (app, _rx) = test_app();
        let h = Http::new(&app);
        for path in ["/assets/jobs-0ld.js", "/assets/", "/assets/none.css"] {
            let r = h.get(path).await;
            assert_eq!(r.status, 404, "{path}");
            assert!(!String::from_utf8_lossy(&r.body).contains("<html"), "{path}");
        }
        // An address of the page itself still opens the page, and is asked for each time.
        for path in ["/", "/system/jobs", "/settings/video"] {
            let r = h.get(path).await;
            assert_eq!((r.status.as_u16(), r.header("cache-control")), (200, "no-cache"), "{path}");
            assert!(String::from_utf8_lossy(&r.body).contains("<html"), "{path}");
        }
    }

    /// The page crosses the same radio as the video: text goes compressed to a
    /// browser that takes it, and as it is to any other client.
    #[tokio::test]
    async fn page_text_is_compressed_when_the_browser_takes_it() {
        let (app, _rx) = test_app();
        let h = Http::new(&app);
        let built = |end: &str| {
            let f = Assets::iter()
                .find(|f| f.starts_with("assets/index") && f.ends_with(end) || f.starts_with("assets/app") && f.ends_with(end))
                .unwrap();
            (format!("/{f}"), f.to_string())
        };
        for (path, file) in [("/".to_string(), "index.html".to_string()), built(".js"), built(".css")] {
            let raw = Assets::get(&file).unwrap().data;
            let plain = h.get(&path).await;
            assert_eq!((plain.header("content-encoding"), plain.header("vary")), ("", "Accept-Encoding"), "{path}");
            assert!(plain.body == *raw, "{path}");
            for _ in 0..2 {
                let r = h.get_with(&path, &[("accept-encoding", "br;q=1.0, gzip, deflate")]).await;
                assert_eq!((r.header("content-encoding"), r.header("vary")), ("gzip", "Accept-Encoding"), "{path}");
                assert_eq!(r.header("content-type"), plain.header("content-type"));
                assert_eq!(r.header("content-security-policy"), CSP);
                assert!(r.body.len() < raw.len() / 2, "{path}: {} of {}", r.body.len(), raw.len());
                assert!(unzip(&r.body) == *raw, "{path}");
            }
            let refused = h.get_with(&path, &[("accept-encoding", "gzip;q=0, identity")]).await;
            assert_eq!(refused.header("content-encoding"), "", "{path}");
        }
        // Pictures and API answers stay as they are.
        for path in ["/favicon-32.png", "/api/info", "/api/none"] {
            let r = h.get_with(path, &[("accept-encoding", "gzip")]).await;
            assert_eq!((r.header("content-encoding"), r.header("vary")), ("", ""), "{path}");
        }
    }
}
