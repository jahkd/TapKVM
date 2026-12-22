//! Viewer builds from the box's own release (1.0.15).
//!
//! A viewer asks the box it is signed in to for a newer build of itself
//! (`/api/client/update`); the box answers from `<data>/clients/<platform>/`.
//! Before 1.0.15 only builds an admin uploaded were there, so viewers never
//! heard of an update the box itself had taken from GitHub. Now, when a
//! viewer asks that is older than the newest client release (D179: the clients
//! have their own versions), the box fetches that release's build from GitHub,
//! in the background, and offers it on the viewer's next check. It looks for
//! the newest release at most every 6 hours, only when a viewer asks.
//!
//! Only platforms a viewer asked for are fetched (a Pi Zero keeps one or two
//! builds, not all of them). Nothing runs on the box: the archive is checked
//! against the release's `SHA256SUMS`, whose signature must be made by a key
//! the box trusts for its own updates, before the program is taken out of it.
//! An uploaded build that is as new or newer is never replaced.

use anyhow::{Result, anyhow, ensure};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Largest archive fetched (the Windows viewer zip is about 9 MB).
const MAX_ARCHIVE: u64 = 64 << 20;
/// After a failed fetch, the same platform is not tried again for this long.
const RETRY_AFTER: Duration = Duration::from_secs(3600);
/// How long the newest client release found counts before GitHub is asked again.
const LOOK_EVERY: Duration = Duration::from_secs(6 * 3600);

/// The last release with the server and the clients together (D179).
const LAST_JOINT: &str = "1.3.0";

/// A client release on GitHub.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    version: String,
    tag: String,
}

/// The lookups of the newest client release: the last one, and what it found.
#[derive(Default)]
struct Look {
    found: Option<Found>,
    ok_at: Option<Instant>,
    failed_at: Option<Instant>,
}

impl Look {
    fn due(&self, now: Instant) -> bool {
        let within = |t: Option<Instant>, d: Duration| t.is_some_and(|t| now.saturating_duration_since(t) < d);
        !within(self.failed_at, RETRY_AFTER) && !within(self.ok_at, LOOK_EVERY)
    }

    fn worked(&mut self, f: Found, now: Instant) {
        *self = Look { found: Some(f), ok_at: Some(now), failed_at: None };
    }

    fn failed(&mut self, now: Instant) {
        self.failed_at = Some(now);
    }

    /// The newest client version known. Until a lookup worked, that is `own`, the box's version, but
    /// not more than the last release that had a client of the same version: after it, the box's
    /// version says nothing about the clients.
    fn newest(&self, own: &str) -> String {
        let key = crate::api::ops::version_key;
        let own = if key(own) > key(LAST_JOINT) { LAST_JOINT } else { own };
        self.found.as_ref().map_or(own, |f| &f.version).to_string()
    }
}

/// Per database (the tests have several) and repository.
static LOOKS: Mutex<Option<HashMap<String, Look>>> = Mutex::new(None);

fn with_look<T>(app: &crate::App, f: impl FnOnce(&mut Look) -> T) -> T {
    let key = format!("{} {}", crate::api::github_repo(app), app.cfg.server.data_dir.display());
    f(LOOKS.lock().unwrap().get_or_insert_with(HashMap::new).entry(key).or_default())
}

/// The newest client version this box knows of.
pub fn newest_known(app: &crate::App) -> String {
    with_look(app, |l| l.newest(env!("CARGO_PKG_VERSION")))
}

#[cfg(test)]
pub fn is_fetching(platform: &str) -> bool {
    TRIES.lock().unwrap().as_ref().and_then(|m| m.get(platform)).is_some_and(|e| e.0)
}

#[cfg(test)]
pub fn remember(app: &crate::App, version: &str, tag: &str) {
    with_look(app, |l| l.worked(Found { version: version.into(), tag: tag.into() }, Instant::now()));
}

/// The version of the build kept for `platform`, if any.
pub fn local_version(root: &Path, platform: &str) -> Option<String> {
    std::fs::read_to_string(root.join(platform).join("VERSION")).ok().map(|v| v.trim().to_string())
}

/// Should the box fetch the newest client for this one? Only when the client
/// is older than it and nothing as new is kept already.
pub fn wants_fetch(local: Option<&str>, newest_client: &str, client_version: &str) -> bool {
    let key = crate::api::ops::version_key;
    let Some(b) = key(newest_client) else { return false };
    key(client_version).is_some_and(|c| c < b) && local.and_then(key).is_none_or(|l| l < b)
}

/// Put `program` in place for `platform` (written aside, then renamed), with
/// its VERSION. A build kept there that is as new or newer stays.
pub fn install(root: &Path, platform: &str, version: &str, exe: &str, program: &[u8]) -> Result<bool> {
    let key = crate::api::ops::version_key;
    if local_version(root, platform).as_deref().and_then(key).is_some_and(|l| Some(l) >= key(version)) {
        return Ok(false);
    }
    let dir = root.join(platform);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!(".{exe}.new"));
    std::fs::write(&tmp, program)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    // The other program name of a platform (an uploaded .exe next to a plain one) goes.
    for other in ["tapkvm-client", "tapkvm-client.exe"] {
        if other != exe {
            let _ = std::fs::remove_file(dir.join(other));
        }
    }
    std::fs::rename(&tmp, dir.join(exe))?;
    std::fs::write(dir.join("VERSION"), format!("{version}\n"))?;
    Ok(true)
}

/// Per platform: is a fetch running, and when one last failed.
type Tries = HashMap<String, (bool, Option<Instant>)>;
static TRIES: Mutex<Option<Tries>> = Mutex::new(None);

/// For a client of `client_version` that asks: looks for the newest client
/// release when the last look is old, and fetches its build for `platform`
/// when the client can use it (`local`: the build kept here). All of it in the
/// background, unless one runs or one failed within the hour.
/// True while a newer build is on its way (started now or earlier).
pub fn fetch_later(app: &std::sync::Arc<crate::App>, root: &Path, platform: &str, local: Option<&str>, client_version: &str) -> bool {
    // From the repository the box updates from (System → Maintenance → Update
    // TapKVM); none while GitHub is turned off there.
    let repo = crate::api::github_repo(app);
    if repo.is_empty() || tapkvm_pkg::release::viewer_asset(platform, env!("CARGO_PKG_VERSION")).is_none() {
        return false;
    }
    let wanted = wants_fetch(local, &newest_known(app), client_version);
    // Tests never reach GitHub: a look has no result there.
    if !wanted && (cfg!(test) || !with_look(app, |l| l.due(Instant::now()))) {
        return false;
    }
    {
        let mut g = TRIES.lock().unwrap();
        let m = g.get_or_insert_with(HashMap::new);
        let e = m.entry(platform.to_string()).or_insert((false, None));
        if e.0 {
            return wanted;
        }
        if e.1.is_some_and(|t| t.elapsed() < RETRY_AFTER) {
            return false;
        }
        e.0 = true;
    }
    // Tests never reach GitHub: the fetch is only marked as running.
    if cfg!(test) {
        return true;
    }
    let (app, root, platform) = (app.clone(), root.to_path_buf(), platform.to_string());
    let (local, client) = (local.map(String::from), client_version.to_string());
    tokio::spawn(async move {
        let r = async {
            let newest = newest_release(&app, &repo, &root, &client).await?;
            if !wants_fetch(local.as_deref(), &newest.version, &client) {
                return Ok(None);
            }
            fetch(&repo, &root, &platform, &newest).await.map(Some)
        }
        .await;
        {
            let mut g = TRIES.lock().unwrap();
            let e = g.get_or_insert_with(HashMap::new).entry(platform.clone()).or_insert((false, None));
            e.0 = false;
            e.1 = if r.is_ok() { None } else { Some(Instant::now()) };
        }
        match r {
            Ok(Some(v)) => finished(&app, &platform, &Ok(v)),
            Ok(None) => {}
            Err(e) if wanted => finished(&app, &platform, &Err(e)),
            // Nobody waits for a build: only the look failed (no internet, say).
            Err(e) => tracing::debug!("newest client release: {e:#} (tried again in an hour)"),
        }
    });
    wanted
}

/// The newest client release: the one known, or GitHub's when that is old.
async fn newest_release(app: &crate::App, repo: &str, root: &Path, client_version: &str) -> Result<Found> {
    if let Some(f) = with_look(app, |l| if l.due(Instant::now()) { None } else { l.found.clone() }) {
        return Ok(f);
    }
    let work = root.join(format!(".fetch-{:016x}", rand::random::<u64>()));
    let r = crate::update_github::newest(repo, tapkvm_pkg::release::Part::Client, client_version, &work).await.and_then(|v| found_in(&v));
    let _ = std::fs::remove_dir_all(&work);
    with_look(app, |l| match &r {
        Ok(f) => l.worked(f.clone(), Instant::now()),
        Err(_) => l.failed(Instant::now()),
    });
    r
}

/// The client release in GitHub's JSON.
fn found_in(release: &serde_json::Value) -> Result<Found> {
    let tag = release["tag_name"].as_str().unwrap_or("");
    let version = tapkvm_pkg::release::tag_version(tag, tapkvm_pkg::release::Part::Client)
        .ok_or_else(|| anyhow!("the newest release ({tag}) is not a client release"))?;
    Ok(Found { version: version.into(), tag: tag.into() })
}

fn download_base(repo: &str, tag: &str) -> String {
    format!("https://github.com/{repo}/releases/download/{tag}")
}

/// The last fetch outcome per database and platform: a failure repeated every
/// hour goes into the audit trail once.
type Outcomes = HashMap<(String, String), String>;
static OUTCOMES: Mutex<Option<Outcomes>> = Mutex::new(None);

/// The end of a fetch, in the audit trail (1.0.15; once per change of
/// outcome) and the log.
pub fn finished(app: &crate::App, platform: &str, r: &Result<String>) {
    let now = match r {
        Ok(v) => format!("ok {v}"),
        // Without the numbers: curl gives the milliseconds, which differ each time.
        Err(e) => format!("failed: {e:#}").replace(|c: char| c.is_ascii_digit(), ""),
    };
    let key = (app.cfg.server.data_dir.to_string_lossy().into_owned(), platform.to_string());
    let changed = OUTCOMES.lock().unwrap().get_or_insert_with(HashMap::new).insert(key, now.clone()).as_deref() != Some(now.as_str());
    if !changed {
        if let Err(e) = r {
            tracing::warn!("viewer build for {platform}: {e:#} (as before, TapKVM tries again in an hour)");
        }
        return;
    }
    match r {
        Ok(v) => {
            tracing::info!("viewer build {v} for {platform} taken from the release, offered to viewers");
            crate::api::audit(app, "system", "-", "update.viewer_fetch", &format!("{v} ({platform})"), "ok");
        }
        Err(err) => {
            tracing::warn!("viewer build for {platform}: {err:#} (tried again in an hour)");
            crate::api::audit(app, "system", "-", "update.viewer_fetch", platform, &format!("failed: {err:#}"));
        }
    }
}

/// Fetch, check and keep the client of `release` for `platform`.
async fn fetch(repo: &str, root: &Path, platform: &str, release: &Found) -> Result<String> {
    let version = release.version.as_str();
    let (asset, entry, exe) =
        tapkvm_pkg::release::viewer_asset(platform, version).ok_or_else(|| anyhow!("no viewer build for {platform}"))?;
    let base = download_base(repo, &release.tag);
    let work = root.join(format!(".fetch-{:016x}", rand::random::<u64>()));
    std::fs::create_dir_all(&work)?;
    let r = async {
        let get = |name: &str, max: u64| {
            let (url, out) = (format!("{base}/{name}"), work.join(name));
            async move {
                crate::update_github::curl(&url, &out, max, 600).await?;
                Ok::<_, anyhow::Error>(std::fs::read(&out)?)
            }
        };
        let sums = get("SHA256SUMS", 1 << 20).await?;
        let sig = get("SHA256SUMS.sig", 4096).await?;
        let archive = get(&asset, MAX_ARCHIVE).await?;
        let trusted = crate::update::trusted_keys();
        ensure!(!trusted.is_empty(), "this box has no release keys to check the download with");
        let program = tapkvm_pkg::release::verify_and_extract(&sums, &String::from_utf8_lossy(&sig), &trusted, &asset, &archive, &entry)
            .map_err(|e| anyhow!(e))?;
        install(root, platform, version, exe, &program)?;
        Ok(version.to_string())
    }
    .await;
    let _ = std::fs::remove_dir_all(&work);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D144: one client, `tapkvm-client-<version>-<platform>`; the headless
    /// builds of 1.0.14 and before are not released any more, so a 1.0.14
    /// headless client is offered nothing (and the box fetches nothing for it).
    #[test]
    fn each_viewer_platform_has_its_release_file() {
        let a = |p: &str| tapkvm_pkg::release::viewer_asset(p, "1.0.15").map(|(a, e, x)| format!("{a} {e} {x}"));
        assert_eq!(
            a("linux-aarch64").unwrap(),
            "tapkvm-client-1.0.15-linux-aarch64.tar.gz tapkvm-client-1.0.15-linux-aarch64/tapkvm-client tapkvm-client"
        );
        assert_eq!(
            a("linux-x86_64").unwrap(),
            "tapkvm-client-1.0.15-linux-x86_64.tar.gz tapkvm-client-1.0.15-linux-x86_64/tapkvm-client tapkvm-client"
        );
        assert_eq!(
            a("linux-armv7").unwrap(),
            "tapkvm-client-1.0.15-linux-armv7.tar.gz tapkvm-client-1.0.15-linux-armv7/tapkvm-client tapkvm-client"
        );
        assert_eq!(
            a("windows-x86_64").unwrap(),
            "tapkvm-client-1.0.15-windows-x64.zip tapkvm-client-1.0.15-windows-x64/tapkvm-client.exe tapkvm-client.exe"
        );
        assert_eq!(
            a("windows-aarch64").unwrap(),
            "tapkvm-client-1.0.15-windows-arm64.zip tapkvm-client-1.0.15-windows-arm64/tapkvm-client.exe tapkvm-client.exe"
        );
        for gone in
            ["linux-armv6-headless", "linux-arm-headless", "linux-riscv64-headless", "linux-x86_64-headless", "linux-aarch64-headless"]
        {
            assert_eq!(a(gone), None, "{gone}: no headless build is released any more");
        }
        // No windowed viewer for 32-bit ARMv6 or RISC-V, none for macOS in the release, junk.
        for none in ["linux-armv6", "linux-riscv64", "macos-aarch64", "macos-x86_64", "", "../x", "linux-x86_64/../../x"] {
            assert!(a(none).is_none(), "{none}");
        }
    }

    #[test]
    fn a_kept_build_is_never_replaced_by_an_older_or_equal_one() {
        let d = crate::testtmp::dir("viewer-builds-install");
        let _ = std::fs::remove_dir_all(&d);
        assert!(install(&d, "linux-aarch64", "1.0.15", "tapkvm-client", b"new").unwrap());
        assert_eq!(std::fs::read(d.join("linux-aarch64/tapkvm-client")).unwrap(), b"new");
        assert_eq!(local_version(&d, "linux-aarch64").as_deref(), Some("1.0.15"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(d.join("linux-aarch64/tapkvm-client")).unwrap().permissions().mode() & 0o777, 0o755);
        }
        // An uploaded 1.0.16 stays; the same version is not written again.
        std::fs::write(d.join("linux-aarch64/VERSION"), "1.0.16\n").unwrap();
        assert!(!install(&d, "linux-aarch64", "1.0.15", "tapkvm-client", b"older").unwrap());
        std::fs::write(d.join("linux-aarch64/VERSION"), "1.0.15\n").unwrap();
        assert!(!install(&d, "linux-aarch64", "1.0.15", "tapkvm-client", b"same").unwrap());
        assert_eq!(std::fs::read(d.join("linux-aarch64/tapkvm-client")).unwrap(), b"new");
        // An older one is replaced, and the other program name goes.
        std::fs::write(d.join("windows-x86_64/../windows-x86_64.keep"), "").ok();
        std::fs::create_dir_all(d.join("windows-x86_64")).unwrap();
        std::fs::write(d.join("windows-x86_64/tapkvm-client"), b"wrong name").unwrap();
        std::fs::write(d.join("windows-x86_64/VERSION"), "1.0.14\n").unwrap();
        assert!(install(&d, "windows-x86_64", "1.0.15", "tapkvm-client.exe", b"exe").unwrap());
        assert!(!d.join("windows-x86_64/tapkvm-client").exists());
        assert_eq!(std::fs::read(d.join("windows-x86_64/tapkvm-client.exe")).unwrap(), b"exe");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// D179: the newest client release counts, not the version of the box.
    #[test]
    fn only_a_client_older_than_the_newest_one_starts_a_fetch() {
        assert!(wants_fetch(None, "1.4.0", "1.3.0"));
        assert!(wants_fetch(Some("1.3.0"), "1.4.0", "1.2.0"), "the kept build is older than the newest one");
        assert!(!wants_fetch(Some("1.4.0"), "1.4.0", "1.3.0"), "kept already");
        assert!(!wants_fetch(Some("1.5.0"), "1.4.0", "1.3.0"), "an uploaded newer one");
        assert!(!wants_fetch(None, "1.4.0", "1.4.0"), "the client is the newest one");
        assert!(!wants_fetch(None, "1.4.0", "1.5.0"));
        assert!(!wants_fetch(None, "1.4.0", "junk"));
    }

    /// The version of the box only stands in until a lookup worked: a client
    /// release with the number of the box may not exist.
    #[test]
    fn the_newest_client_release_is_the_one_found() {
        let mut l = Look::default();
        // A guess never goes over the last joint release: server 1.3.5 has no client 1.3.5.
        assert_eq!((l.newest("1.2.0"), l.newest("1.3.5")), ("1.2.0".into(), "1.3.0".into()));
        l.worked(Found { version: "1.3.0".into(), tag: "v1.3.0".into() }, Instant::now());
        assert_eq!(l.newest("1.3.5"), "1.3.0");
    }

    #[test]
    fn github_is_asked_every_six_hours_and_an_hour_after_a_failure() {
        let t = Instant::now();
        let h = |n: u64| t + Duration::from_secs(n * 3600);
        let mut l = Look::default();
        assert!(l.due(t));
        l.worked(Found { version: "1.4.0".into(), tag: "client-v1.4.0".into() }, t);
        assert!(!l.due(h(5)) && l.due(h(6)));
        l.failed(h(6));
        assert!(!l.due(h(6)) && l.due(h(7)));
        assert_eq!(l.newest("1.3.0"), "1.4.0", "what was found before stays");
    }

    #[test]
    fn the_download_comes_from_the_release_that_was_found() {
        assert_eq!(download_base("o/tapkvm", "client-v1.4.0"), "https://github.com/o/tapkvm/releases/download/client-v1.4.0");
        let r = |t: &str| found_in(&serde_json::json!({ "tag_name": t }));
        assert_eq!(r("client-v1.4.0").unwrap(), Found { version: "1.4.0".into(), tag: "client-v1.4.0".into() });
        assert_eq!(r("v1.3.0").unwrap().tag, "v1.3.0");
        assert!(r("server-v1.4.0").is_err() && r("nightly").is_err());
    }
}
