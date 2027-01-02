//! Updates from the project's GitHub releases (D133).
//!
//! The device asks `api.github.com` for the newest server release of the configured
//! repository (`update.github_repo`, "owner/name"; empty = off; D179: tags
//! `server-v…`, or a joint release `v…`), finds the
//! signed package built for its own CPU (`tapkvm-<version>-<target>.tapkvmpkg`)
//! and, when asked (or at night by itself, `auto_update.rs`), downloads it and
//! installs it exactly like an uploaded package (D89): the signature against
//! the keys in `/etc/tapkvm/update-keys`, every file's checksum, the CPU type
//! and the version are checked before anything changes, and a failed update
//! goes back by itself. GitHub is only where the file comes from; it is never
//! trusted for what the file contains.
//!
//! Downloads run in the root helper with `curl`, HTTPS only (redirects too),
//! from `https://github.com/<repo>/releases/download/` only, and no larger
//! than a package may be.

#[cfg(unix)]
use anyhow::bail;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
#[cfg(unix)]
use serde_json::json;
use std::path::Path;
use tapkvm_pkg::release::Part;

/// "owner/name", GitHub's own character set. Anything else is refused, so the
/// value can't steer the request anywhere else.
pub fn valid_repo(r: &str) -> bool {
    let ok = |p: &str| {
        !p.is_empty() && p.len() <= 100 && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    matches!(r.split_once('/'), Some((o, n)) if ok(o) && ok(n) && !n.contains('/'))
}

/// The repository this build updates from unless the admin chose another or
/// turned it off (D138; set at build time, empty = none).
pub const BUILT_IN_REPO: &str = env!("TAPKVM_REPO");

#[cfg(unix)]
/// The build target of this binary, e.g. "armv7-unknown-linux-musleabihf".
pub fn this_target() -> &'static str {
    env!("TAPKVM_BUILD_TARGET")
}

#[cfg(unix)]
/// The version of a server release's tag: "server-v1.4.0" -> "1.4.0", and of a
/// joint one: "v1.3.0" -> "1.3.0". Empty for a client release's tag.
pub(crate) fn server_version(tag: &str) -> &str {
    tapkvm_pkg::release::tag_version(tag, Part::Server).or_else(|| tag.strip_prefix('v')).unwrap_or("")
}

#[cfg(unix)]
/// The package for `target` in a release (GitHub's JSON): exact target first,
/// then any package for the same CPU family. Only this release's own download
/// URL counts, exactly `https://github.com/<repo>/releases/download/<tag>/<name>`
/// (`tapkvm_pkg::release::release_download_name`; the repository in any case).
pub fn pick_asset(release: &Value, repo: &str, target: &str) -> Option<(String, String, u64)> {
    let tag = release["tag_name"].as_str()?;
    let version = server_version(tag);
    let assets: Vec<(String, String, u64)> = release["assets"]
        .as_array()?
        .iter()
        .filter_map(|a| {
            let name = a["name"].as_str()?.to_string();
            let url = a["browser_download_url"].as_str()?.to_string();
            let exact = tapkvm_pkg::release::release_download_name(&url, repo, tag) == Some(name.as_str());
            (name.ends_with(".tapkvmpkg") && exact).then(|| (name, url, a["size"].as_u64().unwrap_or(0)))
        })
        .collect();
    let exact = format!("tapkvm-{version}-{target}.tapkvmpkg");
    if let Some(a) = assets.iter().find(|a| a.0 == exact) {
        return Some(a.clone());
    }
    // A package for the same CPU family. This build runs, thus the CPU is ARMv7 at least (D194).
    let arch = crate::update::target_arch(target);
    assets.into_iter().find(|(n, _, _)| {
        let t = n.strip_prefix(&format!("tapkvm-{version}-")).and_then(|x| x.strip_suffix(".tapkvmpkg")).unwrap_or("");
        !t.is_empty() && crate::update::target_arch(t) == arch
    })
}

#[cfg(unix)]
/// What the newest release offers this device.
pub fn offer(release: &Value, repo: &str, running: &str, target: &str) -> Value {
    let tag = release["tag_name"].as_str().unwrap_or("");
    let latest = server_version(tag);
    let newer = !latest.is_empty() && crate::update::version_key(latest) > crate::update::version_key(running);
    let asset = pick_asset(release, repo, target);
    json!({
        "repo": repo,
        "latest": latest,
        "running": running,
        "newer": newer,
        "published": release["published_at"],
        "notes_url": release["html_url"],
        "package": asset.as_ref().map(|a| json!({ "name": a.0, "size": a.2 })),
        "installable": newer && asset.is_some(),
        // D275: the firmware files for a Pico in the same release.
        "firmware": crate::kvm::firmware_github::files(release, repo, latest),
        // D163: the release that runs, installed again from its own package.
        "reinstallable": !latest.is_empty() && latest == running && asset.is_some(),
    })
}

/// What an earlier check found, for the version that runs now: after an update, the release
/// it found is no longer newer.
pub fn as_of(mut found: Value, running: &str) -> Value {
    let latest = found["latest"].as_str().unwrap_or("").to_string();
    let package = !found["package"].is_null();
    let newer = !latest.is_empty() && crate::update::version_key(&latest) > crate::update::version_key(running);
    found["running"] = running.into();
    found["newer"] = newer.into();
    found["installable"] = (newer && package).into();
    found["reinstallable"] = (!latest.is_empty() && latest == running && package).into();
    found
}

/// May `download` fetch what `offer` found: a newer release, or with
/// `reinstall` the very release that runs (never an older one).
pub fn may_download(o: &Value, reinstall: bool) -> Result<()> {
    let latest = o["latest"].as_str().unwrap_or("?");
    let running = o["running"].as_str().unwrap_or("?");
    match (reinstall, o["newer"].as_bool().unwrap_or(false)) {
        (false, true) => Ok(()),
        (false, false) => bail!("already up to date (newest release {latest}, running {running})"),
        (true, true) => bail!("a newer release ({latest}) is out: update to it instead of reinstalling {running}"),
        (true, false) => {
            ensure!(o["reinstallable"].as_bool().unwrap_or(false), "release {latest} cannot be reinstalled here (running {running})");
            Ok(())
        }
    }
}

/// Download `url` to `out`; an answer other than success is an error.
pub(crate) async fn curl(url: &str, out: &Path, max: u64, secs: u32) -> Result<()> {
    let status = curl_status(url, out, max, secs).await?;
    ensure!((200..300).contains(&status), "download failed ({url}: {status})");
    Ok(())
}

/// The last line of what curl said: the name was not found, the certificate, the size…
fn why(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("no reason given")
        .trim()
        .chars()
        .take(200)
        .collect()
}

/// [`curl`] that gives the HTTP status; `out` then holds the answer's body.
pub(crate) async fn curl_status(url: &str, out: &Path, max: u64, secs: u32) -> Result<u16> {
    let o = out.to_string_lossy();
    let (max, secs) = (max.to_string(), secs.to_string());
    let r = tokio::process::Command::new("curl")
        .args(["-sSL", "--proto", "=https", "--proto-redir", "=https", "--tlsv1.2", "--max-time", &secs, "--max-filesize", &max])
        .args(["-H", "Accept: application/vnd.github+json", "-A", concat!("tapkvm/", env!("CARGO_PKG_VERSION")), "-o", &o])
        .args(["-w", "%{http_code}", url])
        .output()
        .await
        .context("curl is not installed")?;
    ensure!(r.status.success(), "download failed ({url}): {}", why(&r.stderr));
    String::from_utf8_lossy(&r.stdout).trim().parse().context("curl gave no HTTP status")
}

/// What GitHub's answer means for the lookup: a body, nothing there (404: a
/// draft, or a tag without a release), or a failure.
fn answer(url: &str, status: u16, body: Vec<u8>) -> Result<Option<Vec<u8>>, String> {
    match status {
        200..=299 => Ok(Some(body)),
        404 => Ok(None),
        403 | 429 => Err(format!("GitHub refuses the request ({status}), possibly its limit of requests per hour: try again later")),
        _ => Err(format!("GitHub answers {status} ({url})")),
    }
}

/// Largest answer of GitHub's API.
const MAX_ANSWER: u64 = 2_000_000;

/// GitHub's JSON for the newest release of `part` (D179), for a program that
/// runs `running`. The answers go through short-lived files in `work`.
pub(crate) async fn newest(repo: &str, part: Part, running: &str, work: &Path) -> Result<Value> {
    ensure!(valid_repo(repo), "the GitHub repository must look like owner/name");
    std::fs::create_dir_all(work)?;
    let get = |url: String| async move {
        let f = work.join(format!(".github-answer-{:016x}.json", rand::random::<u64>()));
        let status = curl_status(&url, &f, MAX_ANSWER, 30).await;
        let body = std::fs::read(&f);
        let _ = std::fs::remove_file(&f);
        answer(&url, status.map_err(|e| format!("{e:#}"))?, body.unwrap_or_default())
    };
    tapkvm_pkg::release::newest_release(repo, part, running, get).await.map_err(|e| anyhow::anyhow!(e))
}

#[cfg(unix)]
/// Ask GitHub for the newest server release (root helper).
pub async fn latest(repo: &str, work: &Path) -> Result<Value> {
    let running = env!("CARGO_PKG_VERSION");
    Ok(offer(&newest(repo, Part::Server, running, work).await?, repo, running, this_target()))
}

#[cfg(unix)]
/// Download the newest release's package for this device into `dir` (root
/// helper). Returns its path; the caller stages it (signature etc.).
pub async fn download(repo: &str, dir: &Path, reinstall: bool) -> Result<(std::path::PathBuf, String)> {
    let running = env!("CARGO_PKG_VERSION");
    let v = newest(repo, Part::Server, running, dir).await?;
    let o = offer(&v, repo, running, this_target());
    may_download(&o, reinstall)?;
    let Some((name, url, _)) = pick_asset(&v, repo, this_target()) else {
        bail!("release {} has no package for this device ({})", o["latest"].as_str().unwrap_or("?"), this_target());
    };
    let pkg = dir.join(format!(".github-{:016x}.tapkvmpkg", rand::random::<u64>()));
    if let Err(e) = curl(&url, &pkg, tapkvm_pkg::MAX_TOTAL, 1800).await {
        let _ = std::fs::remove_file(&pkg);
        return Err(e);
    }
    Ok((pkg, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release() -> Value {
        let a = |n: &str| json!({ "name": n, "size": 100, "browser_download_url": format!("https://github.com/o/tapkvm/releases/download/v1.0.12/{n}") });
        json!({
            "tag_name": "v1.0.12",
            "html_url": "https://github.com/o/tapkvm/releases/tag/v1.0.12",
            "assets": [
                // The keyboard-bridge firmware (D202) is never an update of the server.
                a("tapkvm-hid-bridge-1.0.12-pico.uf2"),
                a("tapkvm-hid-bridge-1.0.12-pico2.uf2"),
                a("tapkvm-1.0.12-armv7-unknown-linux-musleabihf.tapkvmpkg"),
                a("tapkvm-1.0.12-arm-unknown-linux-musleabihf.tapkvmpkg"),
                a("tapkvm-1.0.12-x86_64-unknown-linux-musl.tapkvmpkg"),
                a("tapkvm-server_1.0.12_amd64.deb"),
                { "name": "tapkvm-1.0.12-aarch64-unknown-linux-musl.tapkvmpkg", "size": 1, "browser_download_url": "https://evil.example/x.tapkvmpkg" },
            ]
        })
    }

    #[test]
    fn only_owner_slash_name_is_a_repository() {
        for ok in ["o/tapkvm", "my-org/tap.kvm", "a_b/c-d"] {
            assert!(valid_repo(ok), "{ok}");
        }
        for bad in ["", "tapkvm", "o/", "/x", "o/t/x", "o/..", "o/t?x=1", "o t/x", "https://github.com/o/t", "o/t#a"] {
            assert!(!valid_repo(bad), "{bad}");
        }
    }

    #[test]
    fn the_package_for_this_cpu_is_picked_and_nothing_from_elsewhere() {
        let r = release();
        assert_eq!(
            pick_asset(&r, "o/tapkvm", "armv7-unknown-linux-musleabihf").unwrap().0,
            "tapkvm-1.0.12-armv7-unknown-linux-musleabihf.tapkvmpkg"
        );
        assert_eq!(pick_asset(&r, "o/tapkvm", "x86_64-unknown-linux-musl").unwrap().0, "tapkvm-1.0.12-x86_64-unknown-linux-musl.tapkvmpkg");
        // The aarch64 one points outside the repository's downloads: ignored.
        assert!(pick_asset(&r, "o/tapkvm", "aarch64-unknown-linux-musl").is_none());
        // Another repository's name in the setting: none of these URLs count.
        assert!(pick_asset(&r, "x/tapkvm", "x86_64-unknown-linux-musl").is_none());
        // 1.0.15: the setting in another case is the same repository on GitHub.
        assert_eq!(pick_asset(&r, "O/TapKVM", "x86_64-unknown-linux-musl").unwrap().0, "tapkvm-1.0.12-x86_64-unknown-linux-musl.tapkvmpkg");
    }

    /// GitHub's download URL is exactly `…/releases/download/<tag>/<name>`.
    /// Anything else is ignored: curl collapses `..`, so a URL that only
    /// starts right could fetch another repository's package; a query, a
    /// fragment or another tag's folder could serve something else.
    #[test]
    fn only_the_exact_download_url_of_this_release_counts() {
        let pkg = "tapkvm-1.0.12-x86_64-unknown-linux-musl.tapkvmpkg";
        let base = "https://github.com/o/tapkvm/releases/download";
        let with = |url: String| json!({ "tag_name": "v1.0.12", "assets": [{ "name": pkg, "size": 1, "browser_download_url": url }] });
        assert!(pick_asset(&with(format!("{base}/v1.0.12/{pkg}")), "o/tapkvm", "x86_64-unknown-linux-musl").is_some());
        for bad in [
            format!("{base}/../../../x/evil/releases/download/v1.0.12/{pkg}"),
            format!("{base}/v1.0.12/../../../../x/evil/releases/download/v1.0.12/{pkg}"),
            format!("{base}/v1.0.12/./{pkg}"),
            format!("{base}/v1.0.11/{pkg}"),
            format!("{base}/v1.0.12/{pkg}?x=1"),
            format!("{base}/v1.0.12/{pkg}#x"),
            format!("{base}/v1.0.12/sub/{pkg}"),
            format!("{base}/v1.0.12/other.tapkvmpkg"),
        ] {
            assert!(pick_asset(&with(bad.clone()), "o/tapkvm", "x86_64-unknown-linux-musl").is_none(), "{bad}");
        }
        // Junk in the release JSON: no package, no panic.
        for junk in [
            json!({}),
            json!({ "tag_name": 5 }),
            json!({ "tag_name": "v1", "assets": "x" }),
            json!({ "tag_name": "v1", "assets": [1, null, {}] }),
        ] {
            assert!(pick_asset(&junk, "o/tapkvm", "x86_64-unknown-linux-musl").is_none());
            assert_eq!(offer(&junk, "o/tapkvm", "1.0.11", "x86_64-unknown-linux-musl")["installable"], false);
        }
        // Odd tags never count as newer by accident.
        for tag in ["v", "", "latest", "v1.0.11-rc1", "v99999999999999999999999.0.0"] {
            let r = json!({ "tag_name": tag, "assets": [] });
            assert_eq!(offer(&r, "o/tapkvm", "1.0.11", "x86_64-unknown-linux-musl")["newer"], false, "{tag}");
        }
    }

    /// D163: the release that runs can be installed again (same version and a
    /// package for this device); never an older one, and not when a newer is out.
    #[test]
    fn the_running_release_can_be_reinstalled() {
        let t = "x86_64-unknown-linux-musl";
        let o = offer(&release(), "o/tapkvm", "1.0.12", t);
        assert_eq!((o["newer"].as_bool(), o["reinstallable"].as_bool()), (Some(false), Some(true)));
        assert!(may_download(&o, true).is_ok());
        assert!(may_download(&o, false).unwrap_err().to_string().contains("already up to date"));
        let newer = offer(&release(), "o/tapkvm", "1.0.11", t);
        assert_eq!(newer["reinstallable"], false);
        assert!(may_download(&newer, true).unwrap_err().to_string().contains("newer release"), "update instead");
        let older = offer(&release(), "o/tapkvm", "1.0.13", t);
        assert_eq!(older["reinstallable"], false);
        assert!(may_download(&older, true).is_err(), "never an older one");
        let none = offer(&release(), "o/tapkvm", "1.0.12", "riscv64gc-unknown-linux-musl");
        assert_eq!(none["reinstallable"], false, "no package for this device");
    }

    /// D179: the server's own releases have the tag `server-v<version>`.
    #[test]
    fn offer_reads_a_server_tag() {
        let t = "x86_64-unknown-linux-musl";
        let pkg = format!("tapkvm-1.4.0-{t}.tapkvmpkg");
        let r = |tag: &str| {
            json!({ "tag_name": tag, "assets": [{ "name": pkg, "size": 7,
                "browser_download_url": format!("https://github.com/o/tapkvm/releases/download/{tag}/{pkg}") }] })
        };
        let o = offer(&r("server-v1.4.0"), "o/tapkvm", "1.3.0", t);
        assert_eq!(
            (o["latest"].as_str(), o["newer"].as_bool(), o["installable"].as_bool()),
            (Some("1.4.0"), Some(true), Some(true)),
            "{o}"
        );
        assert_eq!(offer(&r("server-v1.4.0"), "o/tapkvm", "1.4.0", t)["reinstallable"], true);
        assert!(pick_asset(&r("server-v1.4.0"), "o/tapkvm", t).unwrap().1.contains("/download/server-v1.4.0/"));
    }

    #[test]
    fn a_client_release_is_never_offered() {
        let r = json!({ "tag_name": "client-v1.9.0", "assets": [] });
        let o = offer(&r, "o/tapkvm", "1.3.0", "x86_64-unknown-linux-musl");
        assert_eq!((o["latest"].as_str(), o["newer"].as_bool(), o["installable"].as_bool()), (Some(""), Some(false), Some(false)), "{o}");
    }

    /// A tag without a release is a 404. GitHub's request limit (403, 429) is a
    /// failed check, never "up to date".
    #[test]
    fn http_404_is_not_found_and_403_is_an_error() {
        let b = || b"{}".to_vec();
        assert_eq!(answer("u", 200, b()), Ok(Some(b())));
        assert_eq!(answer("u", 404, b()), Ok(None));
        for bad in [0, 301, 403, 429, 500, 503] {
            assert!(answer("u", bad, b()).is_err(), "{bad}");
        }
        assert!(answer("u", 403, b()).unwrap_err().contains("limit"));
    }

    #[test]
    fn a_newer_release_with_a_package_is_installable() {
        let r = release();
        let o = offer(&r, "o/tapkvm", "1.0.11", "x86_64-unknown-linux-musl");
        assert_eq!((o["latest"].as_str(), o["newer"].as_bool(), o["installable"].as_bool()), (Some("1.0.12"), Some(true), Some(true)));
        let same = offer(&r, "o/tapkvm", "1.0.12", "x86_64-unknown-linux-musl");
        assert_eq!(same["installable"], false);
        let none = offer(&r, "o/tapkvm", "1.0.11", "riscv64gc-unknown-linux-musl");
        assert_eq!((none["newer"].as_bool(), none["installable"].as_bool()), (Some(true), Some(false)));
    }

    /// 1.3.0 review: a failed download says why (no network, a wrong clock, too large).
    #[test]
    fn a_failed_download_gives_the_reason_of_curl() {
        assert_eq!(why(b"\ncurl: (6) Could not resolve host: api.github.com\n\n"), "curl: (6) Could not resolve host: api.github.com");
        assert_eq!(why(b""), "no reason given");
        assert_eq!(why("ä".repeat(999).as_bytes()).chars().count(), 200);
    }
}
