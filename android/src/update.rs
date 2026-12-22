//! The app's own update from GitHub (D171), as the desktop client's
//! (`crates/tapkvm-client/src/github_update.rs`): the newest release of the built-in
//! repository and its APK for this build (release or dev). The APK is used only when
//! the release's `SHA256SUMS-desktop` is signed by a release key built into the app
//! and lists the APK exactly. GitHub's TLS alone is not trusted with what the phone
//! installs. Android then installs it only when the APK has the app's own signature.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tapkvm_pkg::release::Part;

include!(concat!(env!("OUT_DIR"), "/release_keys.rs"));

/// The repository the app updates from (packaging/project.env, D138).
pub const BUILT_IN_REPO: &str = env!("TAPKVM_REPO");

/// The signed checksum list of the release's apps (the APKs are in it).
/// GitHub has no dev build (D181): the check says so, and never "up to date".
pub const NO_DEV_UPDATES: &str = "A development build gets no updates. Install a new one yourself.";
const SUMS: &str = "SHA256SUMS-desktop";
const SIG: &str = "SHA256SUMS-desktop.sig";

/// Largest APK downloaded (the app is about 25 MB).
const MAX_APK: usize = 128 << 20;
/// Largest checksum list, signature or GitHub answer.
const MAX_LIST: usize = 1 << 20;

/// What the newest release offers this app.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub version: String,
    pub repo: String,
    pub tag: String,
    /// The APK in the release.
    pub asset: String,
}

impl Offer {
    pub fn url(&self) -> String {
        file_url(&self.repo, &self.tag, &self.asset)
    }
}

fn file_url(repo: &str, tag: &str, name: &str) -> String {
    format!("https://github.com/{repo}/releases/download/{tag}/{name}")
}

/// The release keys built in.
pub fn trusted() -> Vec<Vec<u8>> {
    RELEASE_KEYS.iter().filter_map(|k| hex::decode(k).ok()).filter(|k| k.len() == 32).collect()
}

fn numbers(v: &str) -> Option<[u64; 3]> {
    let mut it = v.trim().trim_start_matches('v').split('.');
    let n = [it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?];
    it.next().is_none().then_some(n)
}

/// `candidate` is a newer release than `current`. A pre-release or an unreadable
/// version is never newer.
pub fn newer(candidate: &str, current: &str) -> bool {
    match (numbers(candidate), numbers(current.split(['-', '+']).next().unwrap_or(current))) {
        (Some(c), Some(r)) => c > r,
        _ => false,
    }
}

/// From GitHub's answer for the newest release: the APK for this app (`dev`: the dev
/// build's own), or `None` when nothing is newer than `running` or a file is missing.
/// Only this release's own download URLs count.
pub fn pick(release: &Value, repo: &str, running: &str, dev: bool) -> Option<Offer> {
    let tag = release["tag_name"].as_str()?;
    let version = tapkvm_pkg::release::tag_version(tag, Part::Client)?;
    if !newer(version, running) {
        return None;
    }
    let asset = if dev { format!("tapkvm-android-dev-{version}.apk") } else { format!("tapkvm-android-{version}.apk") };
    let listed = |name: &str| {
        release["assets"].as_array().is_some_and(|a| {
            a.iter().any(|x| {
                x["name"].as_str() == Some(name)
                    && x["browser_download_url"].as_str().and_then(|u| tapkvm_pkg::release::release_download_name(u, repo, tag))
                        == Some(name)
            })
        })
    };
    (listed(&asset) && listed(SUMS) && listed(SIG)).then(|| Offer {
        version: version.to_string(),
        repo: repo.to_string(),
        tag: tag.to_string(),
        asset,
    })
}

/// The signed list names exactly these bytes as `asset`.
pub fn check(sums: &[u8], sig: &str, asset: &str, bytes: &[u8], trusted: &[Vec<u8>]) -> Result<(), String> {
    tapkvm_pkg::release::verify_listed(sums, sig, trusted, asset, bytes).map_err(|e| e.to_string())
}

/// A client for github.com, with Mozilla's roots (as the tunnel's, tapkvm-reach).
fn github() -> Result<reqwest::Client, String> {
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let cfg = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    reqwest::Client::builder()
        .tls_backend_preconfigured(cfg)
        .user_agent(concat!("TapKVM-Android/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())
}

/// Is the file there? 404 is "no" (a draft, or a tag without a release); any
/// other status that is not success is a failed request.
fn found(status: u16) -> Result<bool, String> {
    match status {
        200..=299 => Ok(true),
        404 => Ok(false),
        403 | 429 => Err(format!("GitHub refuses the request ({status}). Try again later.")),
        _ => Err(format!("GitHub answers {status}.")),
    }
}

async fn get(c: &reqwest::Client, url: &str, max: usize) -> Result<Vec<u8>, String> {
    get_if_there(c, url, max).await?.ok_or_else(|| "GitHub answers 404.".to_string())
}

/// `None` for 404.
async fn get_if_there(c: &reqwest::Client, url: &str, max: usize) -> Result<Option<Vec<u8>>, String> {
    let mut r = c.get(url).send().await.map_err(|e| format!("GitHub does not answer: {e}"))?;
    if !found(r.status().as_u16())? {
        return Ok(None);
    }
    if r.content_length().is_some_and(|n| n > max as u64) {
        return Err("The file is too large.".into());
    }
    let mut out = Vec::new();
    while let Some(chunk) = r.chunk().await.map_err(|e| e.to_string())? {
        if out.len() + chunk.len() > max {
            return Err("The file is too large.".into());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(Some(out))
}

/// Ask GitHub for the newest client release (network; D179: a tag `client-v…`, or a joint release `v…`): an offer, or `None` when this app is current.
pub fn find(repo: &str, running: &str, dev: bool) -> Result<Option<Offer>, String> {
    crate::live::block_on(async {
        let c = github()?;
        let get = |url: String| {
            let c = &c;
            async move { get_if_there(c, &url, MAX_LIST).await }
        };
        let v = tapkvm_pkg::release::newest_release(repo, Part::Client, running, get).await?;
        Ok(pick(&v, repo, running, dev))
    })
}

/// Download the offer's APK and its signed list (network), check them, and keep the
/// APK in `dir`. Returns its path.
pub fn download(o: &Offer, dir: &Path) -> Result<PathBuf, String> {
    crate::live::block_on(async {
        let c = github()?;
        let sums = get(&c, &file_url(&o.repo, &o.tag, SUMS), MAX_LIST).await?;
        let sig = get(&c, &file_url(&o.repo, &o.tag, SIG), MAX_LIST).await?;
        let apk = get(&c, &o.url(), MAX_APK).await?;
        check(&sums, &String::from_utf8_lossy(&sig), &o.asset, &apk, &trusted())?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let path = dir.join("update.apk");
        let part = dir.join("update.apk.part");
        std::fs::write(&part, &apk).map_err(|e| e.to_string())?;
        std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
        log::info!("tapkvm-android: update {} downloaded and checked", o.version);
        Ok(path)
    })
}

#[cfg(test)]
#[path = "update_tests.rs"]
mod tests;
