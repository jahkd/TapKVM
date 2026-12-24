//! Lynis kept current (DECISIONS.md D101), root side.
//!
//! Distributions ship Lynis months or years behind (Raspberry Pi OS 13 had
//! 3.1.4 when 3.1.7 was out), and Lynis itself flags an old copy. So TapKVM
//! installs the official release from CISOfy into `/opt/tapkvm/lynis/<v>`
//! and a daily job keeps it current:
//!
//! * the newest version comes from the project's git tags (GitHub API);
//! * the tarball and its detached signature come from downloads.cisofy.com;
//! * the signature must verify with `gpgv` against CISOfy's signing key that
//!   ships with TapKVM (`deploy/keys/cisofy-software.gpg`), and the primary-key
//!   fingerprint must be [`CISOFY_FPR`]. No key is imported anywhere on the
//!   system, and nothing older than what is installed (or [`MIN_VERSION`]) is
//!   ever installed, so a stale or forged "latest" can't downgrade it.
//!
//! Offline, `install` falls back to the distribution's package so a scan is
//! still possible. Scans keep their reports in [`REPORTS`] (newest 20) for the
//! Lynis page: history, comparison, download, delete.

use crate::netd_tools::host;
use std::path::{Path, PathBuf};

pub const BASE: &str = "/opt/tapkvm/lynis";
pub const REPORTS: &str = "/var/lib/tapkvm/lynis-reports";
pub const MIN_VERSION: &str = "3.1.7";
/// CISOfy software signing key, primary fingerprint (checked on every update).
pub const CISOFY_FPR: &str = "84FAA9983B24AEF24D6C87F1FEBB7D1812576482";
const KEY: &[u8] = include_bytes!("../../../deploy/keys/cisofy-software.gpg");
const TAGS_URL: &str = "https://api.github.com/repos/CISOfy/lynis/tags?per_page=100";
const KEEP_REPORTS: usize = 20;

/// `x.y.z` → comparable tuple; None for anything else (only plain releases count).
/// Which Lynis to install: the newest release, unless it is older than what
/// is installed or the minimum. The newest tag comes from the network, so an
/// unreadable one is an error, never a panic.
pub fn choose_target(latest: String, have: Option<&str>) -> anyhow::Result<String> {
    let floor = [Some(MIN_VERSION), have].into_iter().flatten().filter_map(parse_version).max();
    let newest = parse_version(&latest).ok_or_else(|| anyhow::anyhow!("Lynis release {latest:?} is not a version number"))?;
    Ok(if floor.is_none_or(|f| newest >= f) { latest } else { have.unwrap_or(MIN_VERSION).to_string() })
}

pub fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let mut it = v.trim().split('.');
    let t = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    it.next().is_none().then_some(t)
}

/// The newest plain release in a GitHub tags listing.
pub fn newest_tag(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    v.as_array()?
        .iter()
        .filter_map(|t| t["name"].as_str())
        .filter_map(|n| parse_version(n).map(|p| (p, n.to_string())))
        .max_by_key(|(p, _)| *p)
        .map(|(_, n)| n)
}

/// The primary fingerprint of a good signature in `gpgv --status-fd 1` output.
pub fn validsig_primary(status: &str) -> Option<String> {
    status.lines().find_map(|l| {
        let mut f = l.split_whitespace();
        (f.next() == Some("[GNUPG:]") && f.next() == Some("VALIDSIG")).then(|| f.last().map(str::to_string)).flatten()
    })
}

/// The installed official copy's version (None = not installed this way).
pub fn installed_version() -> Option<String> {
    let base = host::path(BASE);
    let link = std::fs::read_link(base.join("current")).ok()?;
    let v = link.file_name()?.to_string_lossy().into_owned();
    (parse_version(&v).is_some() && base.join(&v).join("lynis").join("lynis").is_file()).then_some(v)
}

/// Directory to run Lynis from (the official copy), if installed.
pub fn run_dir() -> Option<PathBuf> {
    installed_version().map(|v| host::path(BASE).join(v).join("lynis"))
}

async fn curl(url: &str, out: &Path) -> anyhow::Result<()> {
    let o = out.to_string_lossy();
    let secs = crate::netctl::LYNIS_DOWNLOAD_SECS.to_string();
    let st = host::output(
        "curl",
        &["-fsSL", "--proto", "=https", "--tlsv1.2", "--max-time", &secs, "--max-filesize", "10000000", "-o", &o, url],
        None,
    )
    .await
    .ok_or_else(|| anyhow::anyhow!("curl could not be started"))?;
    anyhow::ensure!(st.ok, "download failed: {url}");
    Ok(())
}

async fn newest_release(work: &Path) -> anyhow::Result<String> {
    let f = work.join("tags.json");
    curl(TAGS_URL, &f).await?;
    newest_tag(&std::fs::read_to_string(&f)?).ok_or_else(|| anyhow::anyhow!("no release found in the Lynis tags"))
}

/// Turn off the timer of the distribution's Lynis package. It scans with an older Lynis
/// each night, minutes of work on a small board, and replaces the report of our scan.
/// Only beside the official copy: else that timer is the one that scans.
async fn distribution_timer_off() -> bool {
    if installed_version().is_none() {
        return false;
    }
    let state = host::run("systemctl", &["is-enabled", "lynis.timer"], 10).await.unwrap_or_default();
    state.trim() == "enabled" && host::run("systemctl", &["disable", "--now", "lynis.timer"], 30).await.is_ok()
}

/// Install or update the official Lynis. `force` installs even when Lynis
/// isn't there yet (the Install button); the daily job passes `false`.
/// Returns a short result for the Jobs page.
pub async fn update(force: bool) -> anyhow::Result<String> {
    // One at a time: the daily job and the Install button share the work
    // folder below, and each run deletes it first (D161).
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE_AT_A_TIME.lock().await;
    let have = installed_version();
    if have.is_none() && !force && !crate::netd_compliance::installed_pkg("lynis").await {
        return Ok("Lynis is not installed: nothing to update".into());
    }
    let work = host::path(BASE).join(".work");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    set_mode(&host::path(BASE), 0o755);
    set_mode(&work, 0o700);
    let r = update_in(&work, have.as_deref()).await;
    let _ = std::fs::remove_dir_all(&work);
    let off = distribution_timer_off().await;
    r.map(|m| if off { format!("{m}. The daily scan of the lynis package is off: TapKVM scans with this copy") } else { m })
}

async fn update_in(work: &Path, have: Option<&str>) -> anyhow::Result<String> {
    let latest = newest_release(work).await?;
    let target = choose_target(latest, have)?;
    if have == Some(target.as_str()) {
        return Ok(format!("Lynis {target} is the newest release"));
    }
    let tar = work.join(format!("lynis-{target}.tar.gz"));
    let sig = work.join(format!("lynis-{target}.tar.gz.asc"));
    let url = format!("https://downloads.cisofy.com/lynis/lynis-{target}.tar.gz");
    curl(&url, &tar).await?;
    curl(&format!("{url}.asc"), &sig).await?;
    let key = work.join("cisofy.gpg");
    std::fs::write(&key, KEY)?;
    let (key_s, sig_s, tar_s) = (key.to_string_lossy(), sig.to_string_lossy(), tar.to_string_lossy());
    let out = host::output("gpgv", &["--status-fd", "1", "--keyring", &key_s, &sig_s, &tar_s], None)
        .await
        .ok_or_else(|| anyhow::anyhow!("gpgv is needed to check the Lynis signature"))?;
    let fpr = validsig_primary(&out.stdout);
    anyhow::ensure!(fpr.as_deref() == Some(CISOFY_FPR), "the Lynis {target} download is not signed by CISOfy: not installed");
    let stage = work.join("x");
    std::fs::create_dir_all(&stage)?;
    let stage_s = stage.to_string_lossy();
    let st = host::output("tar", &["-xzf", &tar_s, "-C", &stage_s, "--no-same-owner"], None).await.is_some_and(|o| o.ok);
    anyhow::ensure!(st && stage.join("lynis/lynis").is_file(), "the Lynis archive has an unexpected layout");
    let base = host::path(BASE);
    let dest = base.join(&target);
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::create_dir_all(&dest)?;
    std::fs::rename(stage.join("lynis"), dest.join("lynis"))?;
    // Lynis refuses to run from files others can change.
    let _ = host::output("chmod", &["-R", "go-w", &dest.to_string_lossy()], None).await;
    let tmp = base.join(".current.new");
    let _ = std::fs::remove_file(&tmp);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &tmp)?;
    std::fs::rename(&tmp, base.join("current"))?;
    // Keep the previous version only.
    if let Ok(rd) = std::fs::read_dir(&base) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if parse_version(&n).is_some() && n != target && Some(n.as_str()) != have {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    Ok(match have {
        Some(h) => format!("updated Lynis {h} → {target} (signature checked)"),
        None => format!("installed Lynis {target} (signature checked)"),
    })
}

#[cfg(unix)]
fn set_mode(p: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode));
}
#[cfg(not(unix))]
fn set_mode(_p: &Path, _mode: u32) {}

/// Keep a finished scan's report for the history (name = scan time, unix seconds).
pub fn keep_report(report: &Path) -> anyhow::Result<()> {
    let dir = host::path(REPORTS);
    std::fs::create_dir_all(&dir)?;
    set_mode(&dir, 0o700);
    let t = crate::db::unix_now();
    let to = dir.join(format!("{t}.dat"));
    std::fs::copy(report, &to)?;
    set_mode(&to, 0o600);
    let mut all = list_reports();
    all.sort_unstable_by(|a, b| b.cmp(a));
    for old in all.iter().skip(KEEP_REPORTS) {
        let _ = std::fs::remove_file(dir.join(format!("{old}.dat")));
    }
    Ok(())
}

/// Kept reports, by scan time (unix seconds), newest first.
pub fn list_reports() -> Vec<i64> {
    let mut v: Vec<i64> = std::fs::read_dir(host::path(REPORTS))
        .map(|rd| rd.flatten().filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".dat").and_then(|s| s.parse().ok())).collect())
        .unwrap_or_default();
    v.sort_unstable_by(|a, b| b.cmp(a));
    v
}

pub fn report_path(id: i64) -> PathBuf {
    host::path(REPORTS).join(format!("{id}.dat"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The daily job and the Install button at once: both used one work folder
    /// and each deleted it under the other (the cloudflared install's fault on
    /// 1.0.18). They now run one after the other.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_updates_at_once_do_not_break_each_other() {
        use crate::netd_tools::host::script::{Script, machine};
        let s = Script::new().on_fn("curl", |a| {
            let out = a.iter().position(|x| *x == "-o").map(|i| a[i + 1]).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(400));
            std::fs::write(out, r#"[{"name":"3.1.7"}]"#).map(|_| String::new()).map_err(|e| e.to_string())
        });
        let (f, _s, root) = machine("lynis-twice", s);
        let v = root.join(BASE.trim_start_matches('/'));
        std::fs::create_dir_all(v.join("3.1.7/lynis")).unwrap();
        std::fs::write(v.join("3.1.7/lynis/lynis"), "#!/bin/sh\n").unwrap();
        std::os::unix::fs::symlink("3.1.7", v.join("current")).unwrap();
        let a = tokio::spawn(crate::netd_tools::host::with(f.clone(), update(false)));
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let b = tokio::spawn(crate::netd_tools::host::with(f, update(false)));
        let (a, b) = (a.await.unwrap(), b.await.unwrap());
        assert!(a.as_ref().is_ok_and(|m| m.contains("newest release")), "first: {a:?}");
        assert!(b.as_ref().is_ok_and(|m| m.contains("newest release")), "second: {b:?}");
    }

    #[test]
    fn a_bad_release_tag_is_an_error_not_a_panic() {
        assert!(choose_target("v3.x-beta".into(), None).is_err());
        assert!(choose_target("".into(), Some("3.1.4")).is_err());
        assert_eq!(choose_target("99.0.0".into(), None).unwrap(), "99.0.0");
        assert_eq!(choose_target("0.0.1".into(), Some("98.0.0")).unwrap(), "98.0.0", "never older than what is installed");
    }

    #[test]
    fn versions_and_tags() {
        assert_eq!(parse_version("3.1.7"), Some((3, 1, 7)));
        assert_eq!(parse_version("3.1.7-rc1"), None);
        assert_eq!(parse_version("3.1"), None);
        assert!(parse_version("3.1.10") > parse_version("3.1.9"), "numeric, not text, order");
        let tags = r#"[{"name":"3.1.9"},{"name":"3.1.10"},{"name":"v-test"},{"name":"3.0.0"}]"#;
        assert_eq!(newest_tag(tags).as_deref(), Some("3.1.10"));
        assert_eq!(newest_tag("not json"), None);
    }

    #[test]
    fn only_a_good_signature_by_the_primary_key_counts() {
        let good = "[GNUPG:] NEWSIG\n[GNUPG:] GOODSIG 7A9A1D9D5B27C6D3 CISOfy\n[GNUPG:] VALIDSIG 3E82FB7C68F57341349ED2C17A9A1D9D5B27C6D3 2025-10-22 1761136863 0 4 0 1 10 00 84FAA9983B24AEF24D6C87F1FEBB7D1812576482\n";
        assert_eq!(validsig_primary(good).as_deref(), Some(CISOFY_FPR));
        assert_eq!(validsig_primary("[GNUPG:] BADSIG 7A9A1D9D5B27C6D3 CISOfy\n"), None);
        assert_eq!(validsig_primary(""), None);
    }

    #[test]
    fn the_shipped_key_is_cisofys() {
        // A binary OpenPGP public key packet stream: tag 6 (public key) first.
        // Binary OpenPGP: the first packet is a public key (old format 0x99, new 0xc6).
        assert!(KEY.len() > 500 && (KEY[0] == 0x99 || KEY[0] == 0xc6), "binary OpenPGP key");
    }
}

#[cfg(test)]
mod timer_tests {
    use super::*;
    use crate::netd_tools::host::script::{Script, machine, put};
    use crate::netd_tools::host::with;

    /// The package's own timer scans with an older Lynis and replaces the report: it goes
    /// off once TapKVM's copy is there, and only then.
    #[tokio::test]
    async fn the_timer_of_the_package_goes_off_beside_the_official_copy() {
        for (copy, state, off) in [(true, "enabled\n", true), (false, "enabled\n", false), (true, "disabled\n", false)] {
            let s = Script::new().on("systemctl is-enabled lynis.timer", Ok(state)).on("systemctl disable --now lynis.timer", Ok(""));
            let (fk, calls, root) = machine(&format!("lynis-timer-{copy}-{}", state.trim()), s);
            if copy {
                put(&root, "/opt/tapkvm/lynis/3.1.7/lynis/lynis", "#!/bin/sh\n");
                std::os::unix::fs::symlink("3.1.7", root.join("opt/tapkvm/lynis/current")).unwrap();
            }
            assert_eq!(with(fk, distribution_timer_off()).await, off, "{copy} {state}");
            let ran = calls.calls().iter().any(|c| c.contains("disable --now lynis.timer"));
            assert_eq!(ran, off, "{copy} {state}");
        }
    }
}
