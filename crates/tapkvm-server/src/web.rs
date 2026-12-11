//! Embedded web GUI (DECISIONS.md D14): the files in `crates/tapkvm-server/web/`
//! are compiled into the binary — no separate install step, no Node toolchain.

use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "web/"]
#[exclude = "src/*"]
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

pub fn serve(path: &str) -> Response {
    match Assets::get(path) {
        Some(f) => (
            [
                (header::CONTENT_TYPE, mime(path)),
                (header::CACHE_CONTROL, "no-cache"),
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
    h.insert("x-robots-tag", axum::http::HeaderValue::from_static(ROBOTS_TAG));
    h.insert("tdm-reservation", axum::http::HeaderValue::from_static("1"));
    res
}

pub async fn static_handler(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, axum::Json(serde_json::json!({"error": "not found"}))).into_response();
    }
    if path == "favicon.ico" {
        return serve("favicon-32.png");
    }
    if path.is_empty() || path == "setup.html" || Assets::get(path).is_none() {
        return serve("index.html");
    }
    serve(path)
}
