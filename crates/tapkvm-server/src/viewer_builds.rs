//! Viewer builds from the box's own release (1.0.15).
//!
//! A viewer asks the box it is signed in to for a newer build of itself
//! (`/api/client/update`); the box answers from `<data>/clients/<platform>/`.
//! Before 1.0.15 only builds an admin uploaded were there, so viewers never
//! heard of an update the box itself had taken from GitHub. Now, when a
//! viewer older than the box asks and the box has no build for it, the box
//! fetches the viewer build of **its own version** from the release on
//! GitHub, in the background, and offers it on the viewer's next check.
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

/// The version of the build kept for `platform`, if any.
pub fn local_version(root: &Path, platform: &str) -> Option<String> {
    std::fs::read_to_string(root.join(platform).join("VERSION")).ok().map(|v| v.trim().to_string())
}

/// Should the box fetch its own version's viewer for this client? Only when
/// the client is older than the box and nothing as new is kept already.
pub fn wants_fetch(local: Option<&str>, box_version: &str, client_version: &str) -> bool {
    let key = crate::api::ops::version_key;
    let Some(b) = key(box_version) else { return false };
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

/// Starts fetching this box's viewer build for `platform` in the background,
/// unless one is running or one failed within the hour.
/// True while a fetch for it runs (started now or earlier).
pub fn fetch_later(app: &std::sync::Arc<crate::App>, root: &Path, platform: &str) -> bool {
    // From the repository the box updates from (System → Maintenance → Update
    // TapKVM); none while GitHub is turned off there.
    let repo = crate::api::github_repo(app);
    if repo.is_empty() || tapkvm_pkg::release::viewer_asset(platform, env!("CARGO_PKG_VERSION")).is_none() {
        return false;
    }
    {
        let mut g = TRIES.lock().unwrap();
        let m = g.get_or_insert_with(HashMap::new);
        let e = m.entry(platform.to_string()).or_insert((false, None));
        if e.0 {
            return true;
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
    tokio::spawn(async move {
        let r = fetch(&repo, &root, &platform).await;
        {
            let mut g = TRIES.lock().unwrap();
            let e = g.get_or_insert_with(HashMap::new).entry(platform.clone()).or_insert((false, None));
            e.0 = false;
            e.1 = if r.is_ok() { None } else { Some(Instant::now()) };
        }
        finished(&app, &platform, &r);
    });
    true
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
        Err(e) => format!("failed: {e:#}"),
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

/// Fetch, check and keep this box's version of the viewer for `platform`.
async fn fetch(repo: &str, root: &Path, platform: &str) -> Result<String> {
    let version = env!("CARGO_PKG_VERSION");
    let (asset, entry, exe) =
        tapkvm_pkg::release::viewer_asset(platform, version).ok_or_else(|| anyhow!("no viewer build for {platform}"))?;
    let base = format!("https://github.com/{repo}/releases/download/v{version}");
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

    #[test]
    fn only_a_client_older_than_the_box_starts_a_fetch() {
        assert!(wants_fetch(None, "1.0.15", "1.0.14"));
        assert!(wants_fetch(Some("1.0.14"), "1.0.15", "1.0.13"), "the kept build is older than the box");
        assert!(!wants_fetch(Some("1.0.15"), "1.0.15", "1.0.14"), "kept already");
        assert!(!wants_fetch(Some("1.0.16"), "1.0.15", "1.0.14"), "an uploaded newer one");
        assert!(!wants_fetch(None, "1.0.15", "1.0.15"), "the client is as new as the box");
        assert!(!wants_fetch(None, "1.0.15", "1.0.16"));
        assert!(!wants_fetch(None, "1.0.15", "junk"));
    }
}
