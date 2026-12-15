//! Client self-update from the TapKVM server (`tapkvm-client update`, GUI notice).
//!
//! The server hosts client builds per platform (docs/PROTOCOL.md):
//! * `GET /api/client/update?platform=<key>&version=<semver>` →
//!   `{"available": true, "version", "size", "sha256", "url"}` or `{"available": false}`;
//! * `GET /api/client/download/<key>` → the raw binary.
//!
//! Both need the device token (Bearer) and go over the pinned TLS connection
//! of the saved server (`tls.rs`, D4) — the download is trusted because it
//! comes from the pinned server, and is then checked against the announced
//! size and SHA-256 before it replaces the running executable.
//!
//! Replacement (works on Unix and on Windows, where a running exe may be
//! renamed but not overwritten): write `<exe>.new`, make it executable,
//! rename `<exe>` → `<exe>.old`, rename `<exe>.new` → `<exe>`. The `.old`
//! file is deleted on the next start ([`cleanup_old`]).

use crate::config::ServerEntry;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Largest client binary we accept.
const MAX_SIZE: u64 = 512 << 20;

// ===================================================================== semver

/// `MAJOR.MINOR.PATCH[-PRERELEASE][+BUILD]` (a leading `v` is accepted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// Dot-separated pre-release identifiers (empty for a release).
    pub pre: Vec<String>,
}

impl Version {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let s = s.strip_prefix('v').unwrap_or(s);
        let s = s.split_once('+').map_or(s, |(v, _build)| v); // build metadata is ignored
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (s, None),
        };
        let mut it = core.split('.');
        let num = |p: Option<&str>| -> Option<u64> {
            let p = p?;
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || (p.len() > 1 && p.starts_with('0')) {
                return None;
            }
            p.parse().ok()
        };
        let (major, minor, patch) = (num(it.next())?, num(it.next())?, num(it.next())?);
        if it.next().is_some() {
            return None;
        }
        let pre = match pre {
            None => vec![],
            Some(p) => {
                let ids: Vec<String> = p.split('.').map(str::to_string).collect();
                if ids.iter().any(|i| i.is_empty() || !i.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
                    return None;
                }
                ids
            }
        };
        Some(Self { major, minor, patch, pre })
    }
}

fn cmp_pre_id(a: &str, b: &str) -> Ordering {
    let num = |s: &str| if s.bytes().all(|c| c.is_ascii_digit()) { s.parse::<u64>().ok() } else { None };
    match (num(a), num(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => Ordering::Less, // numeric identifiers sort before alphanumeric ones
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.cmp(b),
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(o.major, o.minor, o.patch)).then_with(|| match (self.pre.is_empty(), o.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater, // 1.0.0 > 1.0.0-rc.1
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.pre.iter().zip(&o.pre) {
                    let c = cmp_pre_id(a, b);
                    if c != Ordering::Equal {
                        return c;
                    }
                }
                self.pre.len().cmp(&o.pre.len())
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// `true` if `candidate` is a strictly newer version than `current`
/// (unparseable versions are never newer).
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (Version::parse(candidate), Version::parse(current)) {
        (Some(c), Some(cur)) => c > cur,
        _ => false,
    }
}

// ============================================================== platform key

/// `<os>-<arch>[-headless]` for given build parameters; `None` if the server
/// doesn't publish builds for that OS/architecture.
pub fn platform_key_for(os: &str, arch: &str, gui: bool) -> Option<String> {
    let os = match os {
        "linux" | "macos" | "windows" => os,
        _ => return None,
    };
    let arch = match arch {
        // "arm" is what clients before PORT-2 send; the server answers it with
        // the ARMv6 build, which runs on every 32-bit ARM.
        "x86_64" | "aarch64" | "armv6" | "armv7" | "riscv64" | "arm" => arch,
        _ => return None,
    };
    Some(format!("{os}-{arch}{}", if gui { "" } else { "-headless" }))
}

/// The platform key of this build.
pub fn platform_key() -> Option<String> {
    let os = if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "other"
    };
    platform_key_for(os, arch_of_target(env!("TAPKVM_BUILD_TARGET")), cfg!(feature = "gui"))
}

/// The architecture part of the key, from the full build target (build.rs):
/// `arm-â¦` is ARMv6, `armv7-â¦` ARMv7-A (rustc's naming), `riscv64gc-â¦` RISC-V.
pub fn arch_of_target(target: &str) -> &'static str {
    let first = target.split('-').next().unwrap_or("");
    match first {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        "arm" | "armv6" => "armv6",
        a if a.starts_with("armv7") || a.starts_with("thumbv7") => "armv7",
        a if a.starts_with("riscv64") => "riscv64",
        _ => "other",
    }
}

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

// =================================================================== checking

/// Server answer of `/api/client/update`.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct UpdateInfo {
    pub available: bool,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub url: String,
    /// Not available yet: the box is getting its own version's viewer from
    /// its release, and offers it on the next check (1.0.15).
    #[serde(default)]
    pub fetching: bool,
}

impl UpdateInfo {
    /// Reject answers we would not act on: not newer, bad hash, odd size, or a
    /// download URL that is not a path on the same (pinned) server.
    pub fn validate(&self, current: &str, key: &str) -> anyhow::Result<()> {
        anyhow::ensure!(self.available, "no update available");
        anyhow::ensure!(Version::parse(&self.version).is_some(), "server announced an invalid version '{}'", self.version);
        anyhow::ensure!(is_newer(&self.version, current), "server version {} is not newer than {current}", self.version);
        anyhow::ensure!(self.sha256.len() == 64 && self.sha256.bytes().all(|b| b.is_ascii_hexdigit()), "invalid sha256 from server");
        anyhow::ensure!(self.size > 0 && self.size <= MAX_SIZE, "implausible download size {}", self.size);
        let expected = format!("/api/client/download/{key}");
        anyhow::ensure!(self.url == expected, "unexpected download url '{}' (expected {expected})", self.url);
        Ok(())
    }
}

fn base(server: &ServerEntry) -> anyhow::Result<String> {
    // Never fall back to trust-on-first-use for updates: require the pin.
    anyhow::ensure!(!server.fingerprint.is_empty(), "server '{}' has no pinned certificate; re-add it", server.name);
    anyhow::ensure!(!server.token.is_empty(), "not signed in to '{}'", server.name);
    Ok(format!("https://{}", server.host_port()))
}

/// Ask the server whether a newer client exists for this build.
/// Returns `Ok(None)` when up to date.
pub async fn check(server: &ServerEntry) -> anyhow::Result<Option<UpdateInfo>> {
    let key = platform_key().ok_or_else(|| anyhow::anyhow!("no published client builds for this platform"))?;
    let base = base(server)?;
    let c = crate::net::http_client_timeout(Some(&server.fingerprint), Duration::from_secs(20))?;
    let r = c
        .get(format!("{base}/api/client/update?platform={}&version={}", query_escape(&key), query_escape(CURRENT_VERSION)))
        .bearer_auth(&server.token)
        .send()
        .await?;
    if !r.status().is_success() {
        return Err(crate::net::api_error(r).await);
    }
    let info: UpdateInfo = r.json().await?;
    if !info.available {
        // Not available: `Some` only to say the box is getting it.
        return Ok(info.fetching.then_some(info));
    }
    info.validate(CURRENT_VERSION, &key)?;
    Ok(Some(info))
}

/// Percent-encode everything but RFC 3986 unreserved characters
/// (notably `+` in semver build metadata, which would read as a space).
fn query_escape(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

// ============================================================ install

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    exe.with_file_name(name)
}

/// Download the announced binary to `<exe>.new`, verifying size and SHA-256.
pub async fn download(server: &ServerEntry, info: &UpdateInfo, exe: &Path, progress: impl Fn(u64, u64)) -> anyhow::Result<PathBuf> {
    let base = base(server)?;
    let new = sibling(exe, ".new");
    let c = crate::net::http_client_timeout(Some(&server.fingerprint), Duration::from_secs(30 * 60))?;
    let mut r = c.get(format!("{base}{}", info.url)).bearer_auth(&server.token).send().await?;
    if !r.status().is_success() {
        return Err(crate::net::api_error(r).await);
    }
    let result = async {
        let mut f = std::fs::File::create(&new)?;
        let mut hasher = Sha256::new();
        let mut got = 0u64;
        while let Some(chunk) =
            tokio::time::timeout(Duration::from_secs(60), r.chunk()).await.map_err(|_| anyhow::anyhow!("download stalled"))??
        {
            got += chunk.len() as u64;
            anyhow::ensure!(got <= info.size, "download is larger than announced ({} bytes)", info.size);
            hasher.update(&chunk);
            f.write_all(&chunk)?;
            progress(got, info.size);
        }
        anyhow::ensure!(got == info.size, "download incomplete: {got} of {} bytes", info.size);
        let digest = hex::encode(hasher.finalize());
        anyhow::ensure!(digest.eq_ignore_ascii_case(&info.sha256), "checksum mismatch: got {digest}, expected {}", info.sha256);
        f.sync_all()?;
        Ok(())
    }
    .await;
    if let Err(e) = result {
        let _ = std::fs::remove_file(&new);
        return Err(e);
    }
    Ok(new)
}

/// Swap `new` into place of `exe`, keeping the previous binary as `<exe>.old`.
pub fn replace_exe(exe: &Path, new: &Path) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(new, std::fs::Permissions::from_mode(0o755))?;
    }
    let old = sibling(exe, ".old");
    match std::fs::remove_file(&old) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => anyhow::bail!("cannot remove {}: {e}", old.display()),
    }
    std::fs::rename(exe, &old).map_err(|e| anyhow::anyhow!("cannot move {} aside: {e}", exe.display()))?;
    if let Err(e) = std::fs::rename(new, exe) {
        // Put the old binary back so the client still starts.
        let _ = std::fs::rename(&old, exe);
        anyhow::bail!("cannot install {}: {e}", exe.display());
    }
    Ok(())
}

/// The package manager that owns `exe`, if any (D134): a program from a
/// .deb or .rpm lives under /usr/bin and is listed in dpkg's or rpm's
/// database; replacing it by hand would leave files apt or dnf don't know,
/// and their next upgrade would overwrite the update anyway.
pub fn package_manager_of(exe: &Path, root: &Path) -> Option<&'static str> {
    let exe = exe.to_string_lossy();
    if !exe.starts_with("/usr/bin/") && !exe.starts_with("/usr/sbin/") {
        return None;
    }
    let name = exe.rsplit('/').next().unwrap_or("");
    for pkg in ["tapkvm-viewer", "tapkvm-client"] {
        let list = root.join(format!("var/lib/dpkg/info/{pkg}.list"));
        if std::fs::read_to_string(&list).is_ok_and(|l| l.lines().any(|f| f.ends_with(&format!("/{name}")))) {
            return Some("apt");
        }
    }
    if root.join("var/lib/rpm").is_dir() || root.join("usr/lib/sysimage/rpm").is_dir() {
        return Some("dnf");
    }
    None
}

/// Delete `<exe>.old` left by a previous update (best effort).
pub fn cleanup_old() {
    if let Ok(exe) = std::env::current_exe() {
        cleanup_old_at(&exe);
    }
}

/// [`cleanup_old`] for the program at `exe`.
fn cleanup_old_at(exe: &Path) {
    let _ = std::fs::remove_file(sibling(exe, ".old"));
}

/// What installing an update did (D144: the window shows it).
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// This program was replaced: restart it to use `version`.
    Restart { version: String },
    /// Installed by a package manager, which updates it: `version` is offered.
    UsePackageManager { manager: &'static str, version: String },
    /// The release's package is downloaded and checked: `command` installs it.
    Package { path: PathBuf, command: String, version: String },
}

/// Install what the box offers over the program at `exe` (on the system under
/// `root`): replaced in place, unless a package manager installed it.
pub async fn install_from_box(server: &ServerEntry, info: &UpdateInfo, exe: &Path, root: &Path) -> anyhow::Result<Outcome> {
    if let Some(manager) = package_manager_of(exe, root) {
        return Ok(Outcome::UsePackageManager { manager, version: info.version.clone() });
    }
    let new = download(server, info, exe, |_, _| {}).await?;
    replace_exe(exe, &new)?;
    Ok(Outcome::Restart { version: info.version.clone() })
}

/// Install what GitHub's newest release offers (its signature checked).
pub async fn install_from_github(o: &crate::github_update::Offer, exe: &Path) -> anyhow::Result<Outcome> {
    Ok(match crate::github_update::install(o, exe).await? {
        crate::github_update::Installed::Replaced { version } => Outcome::Restart { version },
        crate::github_update::Installed::Downloaded { path, command } => Outcome::Package { path, command, version: o.version.clone() },
    })
}

/// `tapkvm-client update [server] [--check]`.
/// `repo`: the GitHub repository to ask when the box has nothing newer (1.0.15).
pub async fn run_cli(server: &ServerEntry, check_only: bool, repo: Option<String>) -> anyhow::Result<()> {
    let key = platform_key().unwrap_or_else(|| "unsupported".into());
    if let (Some(repo), Ok(None)) = (repo.as_deref(), check(server).await.as_ref().map(|i| i.as_ref().filter(|i| i.available))) {
        let exe = std::env::current_exe()?;
        let o = match crate::github_update::check(repo, &exe).await {
            Ok(Some(o)) => o,
            Ok(None) => {
                println!("tapkvm-client {CURRENT_VERSION} ({key}) is up to date (the box and GitHub {repo} have nothing newer)");
                return Ok(());
            }
            // The box answered; GitHub not being reachable is a note, not a failure.
            Err(e) => {
                println!("tapkvm-client {CURRENT_VERSION} ({key}) is up to date on the box; GitHub {repo} could not be asked: {e:#}");
                return Ok(());
            }
        };
        println!("update available on GitHub ({repo}): tapkvm-client {CURRENT_VERSION} → {} ({})", o.version, o.asset);
        if check_only {
            println!("run `tapkvm-client update` to install it");
            return Ok(());
        }
        match crate::github_update::install(&o, &exe).await? {
            crate::github_update::Installed::Replaced { version } => {
                println!(
                    "installed tapkvm-client {version} at {} (release signature and checksum verified); restart running viewers",
                    exe.display()
                )
            }
            crate::github_update::Installed::Downloaded { path, command } => {
                println!("downloaded {} (release signature and checksum verified); install it with:\n  {command}", path.display())
            }
        }
        return Ok(());
    }
    run_cli_at(server, check_only, std::env::current_exe, Path::new("/")).await
}

/// [`run_cli`] for the program at `exe()` on the system under `root`.
async fn run_cli_at(
    server: &ServerEntry,
    check_only: bool,
    exe: impl FnOnce() -> std::io::Result<PathBuf>,
    root: &Path,
) -> anyhow::Result<()> {
    let key = platform_key().unwrap_or_else(|| "unsupported".into());
    let Some(info) = check(server).await? else {
        println!("tapkvm-client {CURRENT_VERSION} ({key}) is up to date");
        return Ok(());
    };
    println!("update available: tapkvm-client {} → {} ({:.1} MB, {key})", CURRENT_VERSION, info.version, info.size as f64 / 1e6);
    if check_only {
        println!("run `tapkvm-client update` to install it");
        return Ok(());
    }
    let exe = exe()?;
    if let Some(pm) = package_manager_of(&exe, root) {
        anyhow::bail!(
            "{} was installed by {pm}: update it with {pm} (the release's package), not `tapkvm-client update`, so {pm} keeps track of its files",
            exe.display()
        );
    }
    let last = std::sync::atomic::AtomicU64::new(0);
    let new = download(server, &info, &exe, |got, total| {
        let pct = got * 100 / total.max(1);
        if pct >= last.load(std::sync::atomic::Ordering::Relaxed) + 10 || got == total {
            last.store(pct, std::sync::atomic::Ordering::Relaxed);
            eprint!("\rdownloading… {pct:>3}%");
        }
    })
    .await;
    eprintln!();
    let new = new?;
    replace_exe(&exe, &new)?;
    println!("installed tapkvm-client {} at {} (checksum verified); restart running viewers", info.version, exe.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_from_packages_are_left_to_the_package_manager() {
        let d = std::env::temp_dir().join(format!("tapkvm-pm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("var/lib/dpkg/info")).unwrap();
        assert_eq!(package_manager_of(Path::new("/usr/bin/tapkvm-viewer"), &d), None, "no package lists it");
        std::fs::write(d.join("var/lib/dpkg/info/tapkvm-viewer.list"), "/usr\n/usr/bin\n/usr/bin/tapkvm-viewer\n").unwrap();
        assert_eq!(package_manager_of(Path::new("/usr/bin/tapkvm-viewer"), &d), Some("apt"));
        assert_eq!(package_manager_of(Path::new("/usr/local/bin/tapkvm-client"), &d), None, "a hand-installed copy updates itself");
        assert_eq!(package_manager_of(Path::new("/home/u/tapkvm-client"), &d), None);
        std::fs::create_dir_all(d.join("var/lib/rpm")).unwrap();
        assert_eq!(package_manager_of(Path::new("/usr/bin/tapkvm-client"), &d), Some("dnf"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn semver_parse() {
        let v = Version::parse("v1.2.3-rc.1+build.5").unwrap();
        assert_eq!((v.major, v.minor, v.patch), (1, 2, 3));
        assert_eq!(v.pre, vec!["rc", "1"]);
        assert_eq!(Version::parse("0.1.0").unwrap().pre.len(), 0);
        for bad in ["", "1", "1.2", "1.2.3.4", "01.2.3", "1.x.3", "1.2.3-", "1.2.3-a..b", "1.2.3-ä", "-1.2.3"] {
            assert!(Version::parse(bad).is_none(), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn semver_order() {
        // Precedence example from semver.org §11.
        let chain =
            ["1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta", "1.0.0-beta.2", "1.0.0-beta.11", "1.0.0-rc.1", "1.0.0"];
        for w in chain.windows(2) {
            assert!(Version::parse(w[0]).unwrap() < Version::parse(w[1]).unwrap(), "{} < {}", w[0], w[1]);
        }
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("0.10.0", "0.9.0"), "numeric, not lexical");
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0+other", "0.1.0"), "build metadata is ignored");
        assert!(!is_newer("0.1.0-rc.1", "0.1.0"));
        assert!(!is_newer("garbage", "0.1.0"));
        assert!(Version::parse(CURRENT_VERSION).is_some(), "our own version parses");
    }

    #[test]
    fn platform_keys() {
        assert_eq!(platform_key_for("linux", "x86_64", true).as_deref(), Some("linux-x86_64"));
        assert_eq!(platform_key_for("linux", "arm", false).as_deref(), Some("linux-arm-headless"));
        assert_eq!(platform_key_for("macos", "aarch64", true).as_deref(), Some("macos-aarch64"));
        assert_eq!(platform_key_for("windows", "x86_64", false).as_deref(), Some("windows-x86_64-headless"));
        assert_eq!(platform_key_for("freebsd", "x86_64", true), None);
        // PORT-2: precise keys from the build target.
        assert_eq!(arch_of_target("arm-unknown-linux-musleabihf"), "armv6");
        assert_eq!(arch_of_target("armv7-unknown-linux-musleabihf"), "armv7");
        assert_eq!(arch_of_target("riscv64gc-unknown-linux-musl"), "riscv64");
        assert_eq!(arch_of_target("aarch64-apple-darwin"), "aarch64");
        assert_eq!(arch_of_target("x86_64-pc-windows-msvc"), "x86_64");
        assert_eq!(platform_key_for("linux", "riscv64", false).as_deref(), Some("linux-riscv64-headless"));
        assert!(platform_key().is_some(), "this build has a key");
        assert_eq!(platform_key_for("linux", "riscv64", true).as_deref(), Some("linux-riscv64"), "RISC-V clients update too");
        // On 32-bit ARM, std says "arm" for both v6 and v7; the build target is exact.
        let me = platform_key_for(std::env::consts::OS, arch_of_target(env!("TAPKVM_BUILD_TARGET")), cfg!(feature = "gui"));
        assert_eq!(platform_key(), me);
        if let Some(k) = platform_key() {
            assert_eq!(k.ends_with("-headless"), !cfg!(feature = "gui"));
        }
    }

    /// Every target the build script makes has an update key, the release
    /// script packages every viewer folder the build script fills, and the
    /// build guide lists each target (D126): a platform can't be added in one
    /// place and forgotten in another.
    #[test]
    fn every_built_platform_is_known_everywhere() {
        let build = include_str!("../../../scripts/build-all.sh");
        let release = include_str!("../../../scripts/release.sh");
        let guide = include_str!("../../../docs/BUILD.md");
        let line = build.lines().find(|l| l.contains("|| TARGETS=(")).expect("the default target list");
        let list = &line[line.find("TARGETS=(").unwrap() + 9..line.rfind(')').unwrap()];
        let mut targets: Vec<&str> = list.split_whitespace().collect();
        assert!(targets.len() >= 7, "{targets:?}");
        for must in ["arm-unknown-linux-musleabihf", "x86_64-pc-windows-gnu", "aarch64-pc-windows-gnullvm"] {
            assert!(targets.contains(&must), "{must} is no longer built");
        }
        // The cross-built Linux viewers: `GUI_TARGETS=(<target>:<lib folder> …)`.
        let gui = build.lines().find(|l| l.trim_start().starts_with("GUI_TARGETS=(x86_64")).expect("the viewer list");
        let gui: Vec<&str> = gui
            .trim()
            .trim_start_matches("GUI_TARGETS=(")
            .trim_end_matches(')')
            .split_whitespace()
            .map(|g| g.split(':').next().unwrap())
            .collect();
        assert_eq!(gui, ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "armv7-unknown-linux-gnueabihf"]);
        // Each viewer lands next to its platform's server (scripts/lib/dist.sh), and a whole release needs it.
        let dist = include_str!("../../../scripts/lib/dist.sh");
        for (g, plat) in gui.iter().zip(["linux-x86_64", "linux-aarch64", "linux-armv7"]) {
            assert!(dist.contains(&format!("{g}) echo {plat}")) || dist.contains(&format!("| {g}) echo {plat}")), "dist.sh: {g} -> {plat}");
            assert!(release.contains(&format!("\"$P/{plat}/tapkvm-viewer\"")), "release.sh does not require the {plat} viewer");
        }
        assert!(release.contains("for wa in x64 arm64") && dist.contains("x86_64-pc-windows-gnu) echo windows-x64"));
        targets.extend(gui);
        for t in targets {
            let arch = arch_of_target(t);
            assert_ne!(arch, "other", "{t}");
            let os = if t.contains("windows") { "windows" } else { "linux" };
            assert!(platform_key_for(os, arch, true).is_some() && platform_key_for(os, arch, false).is_some(), "{t}");
            assert!(guide.contains(&format!("`{t}`")) || guide.contains(&format!("`{t}-gui`")), "docs/BUILD.md does not list {t}");
        }
        assert_eq!(arch_of_target("aarch64-pc-windows-gnullvm"), "aarch64");
        assert_eq!(arch_of_target("armv7-unknown-linux-gnueabihf"), "armv7");
        assert_eq!(platform_key_for("windows", "aarch64", true).as_deref(), Some("windows-aarch64"));
        assert_eq!(platform_key_for("macos", "x86_64", true).as_deref(), Some("macos-x86_64"));
        // The Mac script makes the three sets the release script collects.
        let mac = include_str!("../../../scripts/build-macos.sh");
        for set in ["apple-silicon", "intel", "universal"] {
            assert!(mac.contains(&format!("make_set {set} ")), "{set}");
        }
        assert!(release.contains("\"$P\"/macos-*/") && mac.contains("OUT=dist/prod/bin") && mac.contains("target-cpu=apple-m1"));
    }

    /// D130: every desktop viewer package is called "viewer", a Raspberry Pi 3B
    /// and up can be built and downloaded by that name, and the device guide
    /// lists every build folder.
    #[test]
    fn platforms_have_names_people_look_for() {
        let build = include_str!("../../../scripts/build-all.sh");
        let release = include_str!("../../../scripts/release.sh");
        let package = include_str!("../../../scripts/package.sh");
        let guide = include_str!("../../../docs/PLATFORMS.md");
        assert!(package.contains("tapkvm-viewer-$VERSION-windows-$WINARCH") && !package.contains("tapkvm-client-$VERSION-windows"));
        assert!(release.contains("tapkvm-viewer-*-windows-x64.zip) kind=viewer") && !release.contains("tapkvm-client-*-windows"));
        // The platform name expands to both ARM builds and turns the ARM viewers on.
        let alias = build.lines().find(|l| l.trim_start().starts_with("pi-3|")).expect("the pi-3 platform name");
        for must in ["pi-3b-and-up", "aarch64-unknown-linux-musl", "armv7-unknown-linux-musleabihf", "ARM_GUI=1"] {
            assert!(alias.contains(must), "{must}: {alias}");
        }
        assert!(build.contains("[ \"$ARM_GUI\" = 1 ]") && build.contains("docs/PLATFORMS.md"));
        // One download for the platform, holding both systems and the viewer.
        assert!(release.contains("raspberry-pi-3b-and-up") && release.contains("kind=bundle"));
        for f in [
            "_arm64.deb",
            "_armhf.deb",
            "viewer-$v-linux-aarch64.tar.gz",
            "viewer-$v-linux-armv7.tar.gz",
            "packaging/raspberry-pi-3b-and-up.txt",
        ] {
            assert!(release.contains(f), "{f}");
        }
        let line = build.lines().find(|l| l.contains("|| TARGETS=(")).unwrap();
        let list = &line[line.find("TARGETS=(").unwrap() + 9..line.rfind(')').unwrap()];
        // Every target the build makes has a platform folder (scripts/lib/dist.sh,
        // D142), and the device guide lists each folder.
        let dist = include_str!("../../../scripts/lib/dist.sh");
        let platform_of = |t: &str| -> String {
            let line = dist
                .lines()
                .find(|l| l.contains(&format!("{t})")) || l.contains(&format!("{t} |")))
                .unwrap_or_else(|| panic!("dist.sh has no folder for {t}"));
            line[line.find("echo ").unwrap() + 5..line.find(" ;;").unwrap()].to_string()
        };
        for t in list.split_whitespace().chain(["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "armv7-unknown-linux-gnueabihf"]) {
            let plat = platform_of(t);
            assert!(guide.contains(&format!("`{plat}`")), "docs/PLATFORMS.md does not list {plat} (for {t})");
        }
        assert!(guide.contains("Raspberry Pi 3B, 3B+, 4, 5, Zero 2 W") && guide.contains("tapkvm-viewer-<v>-windows-x64.zip"));
        // The Windows viewer opens no console window, and the build refuses one that would.
        let main = include_str!("main.rs");
        assert!(
            main.contains("#![cfg_attr(all(windows, feature = \"gui\"), windows_subsystem = \"windows\")]")
                && main.contains("winconsole::attach();")
        );
        assert!(build.contains("grep -q \"(GUI)\""));
    }

    /// D131: the viewer package, the full-screen launcher and the deploy
    /// script stay one thing: one launcher file, the same build folders as
    /// the build script, and options the client really has.
    #[test]
    fn the_viewer_package_and_the_full_screen_launcher_stay_in_step() {
        let build = include_str!("../../../scripts/build-all.sh");
        let package = include_str!("../../../scripts/package.sh");
        let deploy = include_str!("../../../scripts/deploy-viewer.sh");
        let kiosk = include_str!("../../../packaging/viewer/tapkvm-viewer-kiosk");
        let control = include_str!("../../../packaging/deb/tapkvm-viewer/control.in");
        let spec = include_str!("../../../packaging/rpm/tapkvm-viewer.spec.in");
        let main = include_str!("main.rs");
        // Every viewer the scripts take is one the build makes, in the same
        // platform folder (dist/<variant>/bin/<platform>/tapkvm-viewer, D142).
        assert!(
            build.contains("cp \"$TDIR/by-target/$T/$T/release/tapkvm-client\" \"$G/tapkvm-viewer\""),
            "build-all.sh names the viewer tapkvm-viewer"
        );
        assert!(deploy.contains("dist/prod/bin/linux-$REL/tapkvm-viewer"), "deploy-viewer.sh takes the built viewer");
        for (t, plat) in [
            ("aarch64-unknown-linux-gnu", "linux-aarch64"),
            ("armv7-unknown-linux-gnueabihf", "linux-armv7"),
            ("x86_64-unknown-linux-gnu", "linux-x86_64"),
        ] {
            assert!(package.contains(&format!("dist_bin \"$VARIANT\" {plat}")), "package.sh does not take the {plat} viewer");
            assert!(build.contains(&format!("{t}:")), "build-all.sh does not build {t}");
        }
        // One launcher: the script installs the file, and carries no copy of it.
        assert!(deploy.contains("packaging/viewer/tapkvm-viewer-kiosk") && package.contains("$P/tapkvm-viewer-kiosk"));
        assert!(!deploy.contains("v4l2h264dec") && kiosk.contains("v4l2h264dec ! v4l2convert"), "the player lives in the launcher only");
        assert!(deploy.contains("\"$K\" enable") && deploy.contains("\"$K\" disable") && deploy.contains("\"$K\" status"));
        for sub in ["  enable)", "  disable)", "  status)"] {
            assert!(kiosk.contains(sub), "{sub}");
        }
        // The launcher finds the program under both names and only uses options the client has.
        assert!(kiosk.contains("/usr/bin/tapkvm-viewer /usr/local/bin/tapkvm-client"));
        // Its behaviour test runs in the standard check.
        assert!(include_str!("../../../scripts/check.sh").contains("packaging/viewer/test-kiosk.sh"));
        assert!(package.contains("\"$R/usr/bin/tapkvm-viewer\""));
        for opt in ["--backend", "--video-decoder", "--video-sink", "--fullscreen"] {
            assert!(kiosk.contains(opt), "{opt}");
            let field = opt.trim_start_matches("--").replace('-', "_");
            assert!(main.contains(&format!("{field}:")) || main.contains(&format!("{field},")), "the client has no {opt}");
        }
        // A server name reaches a shell and a unit file: both places refuse anything but an address.
        assert!(kiosk.contains("*[!A-Za-z0-9.:_-]*") && deploy.contains("*[!A-Za-z0-9.:_-]*"));
        // Packages: the C library version is read from the program, nothing runs at install.
        assert!(control.contains("libc6 (>= @GLIBC@)") && spec.contains("glibc >= @GLIBC@") && package.contains("viewer_glibc"));
        assert!(!control.contains("Pre-Depends") && !spec.contains("%post"));
        // The Mac script checks before it builds and starts what it built.
        let mac = include_str!("../../../scripts/build-macos.sh");
        for must in ["--check) CHECK=1", "codesign --verify --deep --strict", "hdiutil verify", "runs_here"] {
            assert!(mac.contains(must), "{must}");
        }
        // No plain "${list[@]}" of a list that can be empty (bash 3.2 on macOS calls it unset).
        assert!(build.contains("${TARGETS[@]+\"${TARGETS[@]}\"}") && !build.contains("TARGETS_ASKED=(\"${TARGETS[@]}\")"));
    }

    fn info() -> UpdateInfo {
        UpdateInfo {
            available: true,
            version: "0.2.0".into(),
            size: 1000,
            sha256: "ab".repeat(32),
            url: "/api/client/download/linux-x86_64".into(),
            fetching: false,
        }
    }

    #[test]
    fn update_info_parsing_and_validation() {
        let none: UpdateInfo = serde_json::from_str(r#"{"available": false}"#).unwrap();
        assert!(!none.available);
        let some: UpdateInfo = serde_json::from_str(
            r#"{"available":true,"version":"0.2.0","size":1000,"sha256":"ABABABABABABABABABABABABABABABABABABABABABABABABABABABABABABABAB","url":"/api/client/download/linux-x86_64"}"#,
        )
        .unwrap();
        some.validate("0.1.0", "linux-x86_64").unwrap();
        assert!(info().validate("0.2.0", "linux-x86_64").is_err(), "not newer");
        assert!(UpdateInfo { url: "https://evil.example/x".into(), ..info() }.validate("0.1.0", "linux-x86_64").is_err());
        assert!(UpdateInfo { url: "/api/client/download/linux-arm".into(), ..info() }.validate("0.1.0", "linux-x86_64").is_err());
        assert!(UpdateInfo { sha256: "xyz".into(), ..info() }.validate("0.1.0", "linux-x86_64").is_err());
        assert!(UpdateInfo { size: 0, ..info() }.validate("0.1.0", "linux-x86_64").is_err());
        assert!(UpdateInfo { size: MAX_SIZE + 1, ..info() }.validate("0.1.0", "linux-x86_64").is_err());
        assert!(UpdateInfo { version: "latest".into(), ..info() }.validate("0.1.0", "linux-x86_64").is_err());
    }

    #[test]
    fn query_values_are_escaped() {
        assert_eq!(query_escape("linux-x86_64"), "linux-x86_64");
        assert_eq!(query_escape("1.0.0-rc.1+b 2"), "1.0.0-rc.1%2Bb%202");
    }

    #[test]
    fn unpinned_server_is_refused() {
        let s = ServerEntry { name: "pi".into(), address: "pi.local".into(), token: "t".into(), ..Default::default() };
        assert!(base(&s).is_err(), "no fingerprint → no update");
        let s = ServerEntry { fingerprint: "aa".repeat(32), ..s };
        assert_eq!(base(&s).unwrap(), "https://pi.local:443");
    }

    #[test]
    fn replace_swaps_files_and_keeps_old() {
        let dir = std::env::temp_dir().join(format!("tapkvm-update-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("tapkvm-client");
        let new = sibling(&exe, ".new");
        std::fs::write(&exe, b"old binary").unwrap();
        std::fs::write(&new, b"new binary").unwrap();
        std::fs::write(sibling(&exe, ".old"), b"stale").unwrap(); // left over from an earlier update
        replace_exe(&exe, &new).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new binary");
        assert_eq!(std::fs::read(sibling(&exe, ".old")).unwrap(), b"old binary");
        assert!(!new.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&exe).unwrap().permissions().mode() & 0o777, 0o755);
        }
        // A missing .new leaves the current binary in place.
        assert!(replace_exe(&exe, &new).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"new binary");
        assert_eq!(sibling(&exe, ".new").file_name().unwrap(), "tapkvm-client.new");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Checking, downloading and installing against a stand-in box.
#[cfg(test)]
mod server_tests {
    use super::*;
    use crate::fake_server::{self as fake, Reply, Server};

    /// A box that announces `answer` and serves `body` as the download.
    fn update_box(answer: serde_json::Value, body: Vec<u8>) -> Server {
        Server::start(move |r| {
            if r.header("authorization") != Some("Bearer tok") {
                return Reply::json(401, serde_json::json!({"error": "not signed in", "code": "auth"}));
            }
            if r.is("GET", "/api/client/update") {
                Reply::json(200, answer.clone())
            } else if r.path.starts_with("/api/client/download/") {
                Reply::Http(200, body.clone())
            } else {
                Reply::json(404, serde_json::json!({"error": "no such build"}))
            }
        })
    }

    fn entry(s: &Server) -> ServerEntry {
        ServerEntry {
            name: "box".into(),
            address: s.addr.clone(),
            fingerprint: s.fingerprint.clone(),
            token: "tok".into(),
            ..Default::default()
        }
    }

    fn offer(key: &str, body: &[u8]) -> serde_json::Value {
        serde_json::json!({
            "available": true,
            "version": "99.0.0",
            "size": body.len(),
            "sha256": hex::encode(Sha256::digest(body)),
            "url": format!("/api/client/download/{key}"),
        })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_box_is_asked_with_the_platform_and_version_and_its_answer_checked() {
        let Some(key) = platform_key() else { return };
        let s = update_box(serde_json::json!({"available": false}), vec![]);
        assert_eq!(check(&entry(&s)).await.unwrap(), None, "up to date");
        let q = s.log()[0].clone();
        // 1.0.15: the box is getting its own version's viewer from its release:
        // said so, not "up to date".
        let f = update_box(serde_json::json!({"available": false, "fetching": true}), vec![]);
        let got = check(&entry(&f)).await.unwrap().expect("the box says it is fetching");
        assert!(got.fetching && !got.available);
        assert_eq!(q, format!("GET /api/client/update?platform={}&version={}", query_escape(&key), query_escape(CURRENT_VERSION)));
        let body = b"new client".to_vec();
        let s = update_box(offer(&key, &body), body.clone());
        let got = check(&entry(&s)).await.unwrap().expect("offered");
        assert_eq!((got.version.as_str(), got.size), ("99.0.0", body.len() as u64));
        // An answer that points elsewhere is refused.
        let mut bad = offer(&key, &body);
        bad["url"] = "/api/client/download/other-os".into();
        let s = update_box(bad, body.clone());
        assert!(check(&entry(&s)).await.unwrap_err().to_string().contains("unexpected download url"));
        // A refusal from the box comes back in its words.
        let mut e = entry(&s);
        e.token = "old".into();
        assert_eq!(check(&e).await.unwrap_err().to_string(), "not signed in [auth]");
        e.fingerprint.clear();
        assert!(check(&e).await.unwrap_err().to_string().contains("no pinned certificate"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_download_is_kept_only_when_its_size_and_checksum_match() {
        let dir = fake::tmp("update-download");
        let exe = dir.join("tapkvm-client");
        let body: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let info = UpdateInfo {
            available: true,
            version: "99.0.0".into(),
            size: body.len() as u64,
            sha256: hex::encode(Sha256::digest(&body)),
            url: "/api/client/download/linux-x86_64".into(),
            fetching: false,
        };
        let s = update_box(serde_json::json!({}), body.clone());
        let last = std::sync::Mutex::new((0, 0));
        let new = download(&entry(&s), &info, &exe, |got, total| *last.lock().unwrap() = (got, total)).await.unwrap();
        assert_eq!(new, dir.join("tapkvm-client.new"));
        assert_eq!(std::fs::read(&new).unwrap(), body);
        assert_eq!(*last.lock().unwrap(), (body.len() as u64, body.len() as u64), "progress reaches 100 %");
        // Wrong checksum, more or fewer bytes than announced: nothing is left behind.
        for (what, info) in [
            ("checksum mismatch", UpdateInfo { sha256: "00".repeat(32), ..info.clone() }),
            ("larger than announced", UpdateInfo { size: 1000, ..info.clone() }),
            ("download incomplete", UpdateInfo { size: body.len() as u64 + 1, ..info.clone() }),
        ] {
            let _ = std::fs::remove_file(&new);
            let e = download(&entry(&s), &info, &exe, |_, _| {}).await.unwrap_err();
            assert!(e.to_string().contains(what), "{what}: {e}");
            assert!(!new.exists(), "{what}: the partial file is removed");
        }
        let missing = UpdateInfo { url: "/api/client/nothing".into(), ..info };
        assert_eq!(download(&entry(&s), &missing, &exe, |_, _| {}).await.unwrap_err().to_string(), "no such build");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_command_reports_installs_and_leaves_packages_to_their_manager() {
        let Some(key) = platform_key() else { return };
        let dir = fake::tmp("update-cli");
        let exe = dir.join("tapkvm-client");
        std::fs::write(&exe, b"old client").unwrap();
        let s = update_box(serde_json::json!({"available": false}), vec![]);
        run_cli_at(&entry(&s), false, || Ok(exe.clone()), &dir).await.unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"old client", "up to date: nothing changes");
        let body = b"new client".to_vec();
        let s = update_box(offer(&key, &body), body.clone());
        run_cli_at(&entry(&s), true, || panic!("--check never looks at the program"), &dir).await.unwrap();
        assert!(!s.log().iter().any(|l| l.contains("/download/")), "--check downloads nothing");
        // A copy from a package is the package manager's to update.
        std::fs::create_dir_all(dir.join("var/lib/rpm")).unwrap();
        let e = run_cli_at(&entry(&s), false, || Ok("/usr/bin/tapkvm-client".into()), &dir).await.unwrap_err();
        assert!(e.to_string().contains("installed by dnf"), "{e}");
        // Installed: the new program in place, the old one kept beside it.
        run_cli_at(&entry(&s), false, || Ok(exe.clone()), &dir).await.unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), body);
        assert_eq!(std::fs::read(dir.join("tapkvm-client.old")).unwrap(), b"old client");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// D144: the client is a window program; Help → Install update installs
    /// what the box offers. A copy installed by hand is replaced (restart to
    /// use it); a copy from a package is left to its package manager, and the
    /// answer says which and the version to install.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_window_installs_from_the_box_and_leaves_packages_to_their_manager() {
        let Some(key) = platform_key() else { return };
        let dir = fake::tmp("update-window");
        let exe = dir.join("tapkvm-client");
        std::fs::write(&exe, b"old client").unwrap();
        let body = b"new client".to_vec();
        let s = update_box(offer(&key, &body), body.clone());
        let info = check(&entry(&s)).await.unwrap().expect("offered");
        // From a package: nothing downloaded, the manager named.
        std::fs::create_dir_all(dir.join("var/lib/rpm")).unwrap();
        let got = install_from_box(&entry(&s), &info, Path::new("/usr/bin/tapkvm-client"), &dir).await.unwrap();
        assert_eq!(got, Outcome::UsePackageManager { manager: "dnf", version: "99.0.0".into() });
        assert!(!s.log().iter().any(|l| l.contains("/download/")), "a package's program is not downloaded");
        // By hand: replaced, the old one kept beside it.
        let got = install_from_box(&entry(&s), &info, &exe, &dir).await.unwrap();
        assert_eq!(got, Outcome::Restart { version: "99.0.0".into() });
        assert_eq!(std::fs::read(&exe).unwrap(), body);
        assert_eq!(std::fs::read(dir.join("tapkvm-client.old")).unwrap(), b"old client");
        // A bad download changes nothing.
        let bad = UpdateInfo { sha256: "00".repeat(32), ..info };
        std::fs::write(&exe, b"old client").unwrap();
        assert!(install_from_box(&entry(&s), &bad, &exe, &dir).await.unwrap_err().to_string().contains("checksum mismatch"));
        assert_eq!(std::fs::read(&exe).unwrap(), b"old client");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_swap_that_cannot_be_done_says_why_and_keeps_the_program() {
        let dir = fake::tmp("update-swap");
        let exe = dir.join("tapkvm-client");
        let new = sibling(&exe, ".new");
        std::fs::write(&new, b"new").unwrap();
        // No program where it should be.
        assert!(replace_exe(&exe, &new).unwrap_err().to_string().contains("cannot move"));
        // Something that is not a file in the way of the old copy.
        std::fs::create_dir_all(sibling(&exe, ".old").join("x")).unwrap();
        std::fs::write(&exe, b"current").unwrap();
        assert!(replace_exe(&exe, &new).unwrap_err().to_string().contains("cannot remove"));
        assert_eq!(std::fs::read(&exe).unwrap(), b"current");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_previous_program_is_cleaned_up_at_start() {
        // Next to a stand-in program in a temporary folder: the test program's
        // own folder may be read-only (a container) and isn't ours to change.
        let dir = std::env::temp_dir().join(format!("tapkvm-cleanup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("tapkvm-client");
        std::fs::write(&exe, b"current").unwrap();
        let old = sibling(&exe, ".old");
        std::fs::write(&old, b"previous").unwrap();
        cleanup_old_at(&exe);
        assert!(!old.exists());
        assert!(exe.exists(), "the program itself stays");
        cleanup_old_at(&exe); // nothing there: no error
        cleanup_old(); // the real one never fails either
        let _ = std::fs::remove_dir_all(&dir);
    }
}
