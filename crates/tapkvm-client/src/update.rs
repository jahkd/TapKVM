//! Client self-update from the TapKVM server: a notice, then Help → Install update
//! and a question that names the box. Nothing here runs by itself.
//!
//! The server hosts client builds per platform (docs/PROTOCOL.md):
//! * `GET /api/client/update?platform=<key>&version=<semver>` →
//!   `{"available": true, "version", "size", "sha256", "url"}` or `{"available": false}`;
//! * `GET /api/client/download/<key>` → the raw binary.
//!
//! Both need the device token (Bearer) and go over the pinned TLS connection
//! of the saved server (`tls.rs`, D4). The download is checked against the size
//! and SHA-256 that the same server announced: that finds a broken download, not
//! a bad server. There is no release signature here, so only a person starts it;
//! what installs by itself is GitHub's signed release (`github_update.rs`).
//!
//! Replacement (works on Unix and on Windows, where a running exe may be
//! renamed but not overwritten): write `<exe>.new`, make it executable,
//! rename `<exe>` → `<exe>.old`, rename `<exe>.new` → `<exe>`. The new program must
//! start ([`check_new`]). The `.old` file is deleted when it ran for a minute
//! ([`settled`]); until then the old one can come back ([`go_back`], D198). A Mac app is
//! replaced as a whole (`mac_bundle.rs`).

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
    // D147: macOS builds are for Apple Silicon only.
    if os == "macos" && arch != "aarch64" {
        return None;
    }
    Some(format!("{os}-{arch}{}", if gui { "" } else { "-headless" }))
}

/// What a check for updates says when this build has no platform key: an
/// Intel Mac is told why (D147), anything else that there are no builds.
pub fn no_builds_reason(os: &str, arch: &str) -> &'static str {
    if os == "macos" && arch == "x86_64" {
        "TapKVM runs on Macs with Apple Silicon only from 1.0.15 (D147): there are no updates for a Mac with an Intel processor"
    } else {
        "no published client builds for this platform"
    }
}

/// `no_builds_reason` for this build.
pub fn no_builds() -> anyhow::Error {
    anyhow::anyhow!(no_builds_reason(std::env::consts::OS, arch_of_target(env!("TAPKVM_BUILD_TARGET"))))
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
    platform_key_for(os, arch_of_target(env!("TAPKVM_BUILD_TARGET")), cfg!(feature = "gui")).and_then(|k| with_compat(k, is_compat_build()))
}

/// "1" in the build for older systems (build.rs, D153), "" otherwise.
const COMPAT_BUILD: &str = env!("TAPKVM_CLIENT_COMPAT");

/// This is the Linux client linked for glibc 2.17, for older systems (D153:
/// `TAPKVM_CLIENT_COMPAT=1` when built, by scripts/build-all.sh).
pub fn is_compat_build() -> bool {
    COMPAT_BUILD == "1"
}

/// `key` for a compat build: `<key>-compat`, so it updates to the same kind of
/// build from the box and from GitHub (D153). Only Linux window builds have one.
pub fn with_compat(key: String, compat: bool) -> Option<String> {
    if !compat {
        return Some(key);
    }
    let linux_window = key.starts_with("linux-") && !key.ends_with("-headless");
    linux_window.then(|| format!("{key}-compat"))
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
    /// Not available yet: the box is getting its own version's client from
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
    anyhow::ensure!(!server.fingerprint.is_empty(), "server '{}' has no pinned certificate. Remove it and add it again", server.name);
    anyhow::ensure!(!server.token.is_empty(), "not signed in to '{}'", server.name);
    Ok(format!("https://{}", server.host_port()))
}

/// [`base`], through the box's tunnel when it does not answer on its own address (D159).
async fn reach_base(server: &ServerEntry) -> anyhow::Result<String> {
    base(server)?;
    Ok(format!("https://{}", crate::net::reach(server).await.0))
}

/// Ask the server whether a newer client exists for this build.
/// Returns `Ok(None)` when up to date.
pub async fn check(server: &ServerEntry) -> anyhow::Result<Option<UpdateInfo>> {
    let key = platform_key().ok_or_else(no_builds)?;
    let base = reach_base(server).await?;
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
    let base = reach_base(server).await?;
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

/// A new version is on trial this long: the old one is kept, so that it can come back.
pub const TRIAL: Duration = Duration::from_secs(60);

/// Swap `new` into place of `exe`, keeping the previous binary as `<exe>.old`.
pub fn replace_exe(exe: &Path, new: &Path) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(new, std::fs::Permissions::from_mode(0o755))?;
    }
    let old = sibling(exe, ".old");
    clear_old(&old, |p| std::fs::remove_file(p))?;
    swap(exe, new, &old)
}

/// Move `current` to `old` and `new` to `current` (files, or folders of a Mac app).
pub(crate) fn swap(current: &Path, new: &Path, old: &Path) -> anyhow::Result<()> {
    if current.is_dir() {
        remove_any(old)?;
    }
    std::fs::rename(current, old).map_err(|e| anyhow::anyhow!("cannot move {} aside: {e}", current.display()))?;
    if let Err(e) = std::fs::rename(new, current) {
        // Put the old one back so the client still starts.
        let _ = std::fs::rename(old, current);
        anyhow::bail!("cannot install {}: {e}", current.display());
    }
    UPDATED.store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

/// Take the program of the last update away. On Windows it can still run (`kiosk run` keeps
/// the screen of a whole day running, D198), and a running program cannot be deleted, only
/// renamed: it goes aside, and is not the way back any more ([`has_old`]).
fn clear_old(old: &Path, remove: impl Fn(&Path) -> std::io::Result<()>) -> anyhow::Result<()> {
    match remove(old) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && old.is_file() => {
            let free = aside(old).find(|p| !p.exists());
            let aside = free.ok_or_else(|| anyhow::anyhow!("cannot remove {}: {e}", old.display()))?;
            std::fs::rename(old, aside).map_err(|e| anyhow::anyhow!("cannot remove {}: {e}", old.display()))
        }
        Err(e) => anyhow::bail!("cannot remove {}: {e}", old.display()),
    }
}

/// Remove a file or a folder; nothing there is fine.
pub(crate) fn remove_any(p: &Path) -> std::io::Result<()> {
    let r = match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
        Err(e) => Err(e),
    };
    r.or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
}

/// What an update of the program at `exe` replaces, and where the old one stays: the
/// file, or the whole Mac app.
fn places(exe: &Path) -> (PathBuf, PathBuf) {
    match crate::mac_bundle::bundle_of(exe) {
        Some(app) => (app.clone(), crate::mac_bundle::old_of(&app)),
        None => (exe.to_path_buf(), sibling(exe, ".old")),
    }
}

/// Is the program from before the update still there? Then the new one is on trial.
pub fn has_old(exe: &Path) -> bool {
    places(exe).1.exists()
}

/// Put the program from before the update back.
pub fn go_back(exe: &Path) -> anyhow::Result<()> {
    let (current, old) = places(exe);
    anyhow::ensure!(old.exists(), "there is no older version beside {}", current.display());
    let failed = current.with_file_name(format!(".tapkvm-failed-{}", std::process::id()));
    match std::fs::rename(&current, &failed) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => anyhow::bail!("cannot move {} aside: {e}", current.display()),
        _ => {}
    }
    if let Err(e) = std::fs::rename(&old, &current) {
        let _ = std::fs::rename(&failed, &current);
        anyhow::bail!("cannot put the older version back: {e}");
    }
    let _ = remove_any(&failed);
    Ok(())
}

/// Wait for `child`, at most `limit` (`None`: it was ended then).
pub(crate) fn wait_for(child: &mut std::process::Child, limit: Duration) -> std::io::Result<Option<std::process::ExitStatus>> {
    let until = std::time::Instant::now() + limit;
    loop {
        if let Some(st) = child.try_wait()? {
            return Ok(Some(st));
        }
        if std::time::Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Does the program at `exe` start on this computer? It says its version and ends.
fn starts(exe: &Path) -> anyhow::Result<()> {
    use std::process::{Command, Stdio};
    let mut tries = 0;
    let mut child = loop {
        let r = Command::new(exe).arg("--version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        match r {
            // A process that another thread starts now holds the new file open for a moment.
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            r => break r?,
        }
    };
    match wait_for(&mut child, Duration::from_secs(60))? {
        Some(st) if st.success() => Ok(()),
        Some(st) => anyhow::bail!("{st}"),
        None => anyhow::bail!("no answer"),
    }
}

/// After an install: the new program must start, else the old one comes back (D198).
pub fn check_new(exe: &Path) -> anyhow::Result<()> {
    let Err(e) = starts(exe) else { return Ok(()) };
    // A package leaves no older program.
    anyhow::ensure!(has_old(exe), "the new version does not start on this computer ({e})");
    go_back(exe)?;
    anyhow::bail!("the new version does not start on this computer, so the version from before stays ({e})")
}

/// Where the version that an update starts is written down.
pub fn tried_path() -> PathBuf {
    crate::config::path().with_file_name("update.tried")
}

/// An update is about to start `version`.
pub fn mark_tried(p: &Path, version: &str) {
    let r = p.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(p, version));
    if let Err(e) = r {
        tracing::warn!("cannot write {}: {e}", p.display());
    }
}

/// The version that an update started and that does not run now: this is the older one
/// again, or the release had a wrong file. `running`: this version.
pub fn failed_version(p: &Path, running: &str) -> Option<String> {
    let v = std::fs::read_to_string(p).ok()?.trim().to_string();
    is_newer(&v, running).then_some(v)
}

/// `running` ran for a minute: an update to it is done.
fn forget_tried(p: &Path, running: &str) {
    if failed_version(p, running).is_none() {
        let _ = std::fs::remove_file(p);
    }
}

/// An update was installed in this run: the old program is then this version, and what
/// ran for a minute is not the new one.
static UPDATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// This version ran for [`TRIAL`]: the one before it is not needed any more.
pub fn settled() {
    if let Ok(exe) = program_path() {
        settled_at(&exe, &tried_path(), UPDATED.load(std::sync::atomic::Ordering::Relaxed));
    }
}

fn settled_at(exe: &Path, tried: &Path, updated: bool) {
    settled_with(exe, tried, updated, version_at);
}

/// `version` tells which version is on the disk. When it is another one, another window
/// installed an update: that version is on trial, and the program beside it is its way back.
fn settled_with(exe: &Path, tried: &Path, updated: bool, version: impl Fn(&Path) -> Option<String>) {
    if !updated && has_left(exe) {
        // The lock of an install ([`one_window`]): no other window replaces the program between
        // the question and the delete. One that installs now needs what is there.
        let lock = crate::config::try_lock(&lock_of(exe));
        if !matches!(lock, Ok(None)) && version(exe).as_deref() == Some(CURRENT_VERSION) {
            cleanup_old_at(exe);
        }
    }
    forget_tried(tried, CURRENT_VERSION);
}

/// The package manager that owns `exe`, if any (D134): a program from a
/// .deb or .rpm lives under /usr/bin and is listed in dpkg's or rpm's
/// database; replacing it by hand would leave files apt or dnf don't know,
/// and their next upgrade would overwrite the update anyway.
pub fn package_manager_of(exe: &Path, root: &Path) -> Option<&'static str> {
    let exe = exe.to_string_lossy();
    // Audit B3: inside a macOS app bundle the program is part of a signed
    // whole; writing a new one into it breaks the signature. It is updated
    // from its disk image, like a package, or replaced as a whole (D198).
    if exe.contains(".app/Contents/MacOS/") {
        return Some("disk-image");
    }
    if !exe.starts_with("/usr/bin/") && !exe.starts_with("/usr/sbin/") {
        return None;
    }
    let name = exe.rsplit('/').next().unwrap_or("");
    for pkg in ["tapkvm-viewer", "tapkvm-client", "tapkvm-client-compat"] {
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

/// A program path recorded once (audit B1). On Linux the running program's
/// path follows a rename, so after [`replace_exe`] has moved it to `.old`,
/// `current_exe()` names the old version: the update and "Restart" use the
/// path recorded at start, where the new version is written.
#[derive(Default)]
pub struct ProgramPath(std::sync::OnceLock<PathBuf>);

impl ProgramPath {
    /// Keep `p` unless a path is already recorded.
    pub fn record(&self, p: PathBuf) {
        let _ = self.0.set(p);
    }
    pub fn get(&self) -> Option<PathBuf> {
        self.0.get().cloned()
    }
}

static PROGRAM: ProgramPath = ProgramPath(std::sync::OnceLock::new());

/// This program's path as it was when it started ([`ProgramPath`]). `main`
/// calls it first thing, before any update can move the file.
pub fn program_path() -> std::io::Result<PathBuf> {
    if let Some(p) = PROGRAM.get() {
        return Ok(p);
    }
    PROGRAM.record(std::env::current_exe()?);
    Ok(PROGRAM.get().expect("just recorded"))
}

/// Delete what updates of the program at `exe` left (best effort).
fn cleanup_old_at(exe: &Path) {
    cleanup_old_with(exe, remove_any);
}

/// The programs that an update put aside because they still ran ([`clear_old`]).
fn aside(old: &Path) -> impl Iterator<Item = PathBuf> {
    (1..100).map(|n| sibling(old, &format!("-{n}")))
}

/// Is there a program from before an update beside `exe`?
fn has_left(exe: &Path) -> bool {
    has_old(exe) || aside(&places(exe).1).any(|p| p.exists())
}

fn cleanup_old_with(exe: &Path, remove: impl Fn(&Path) -> std::io::Result<()>) {
    let (_, old) = places(exe);
    for p in aside(&old) {
        let _ = remove(&p);
    }
    let _ = clear_old(&old, remove);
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

/// Only after the user confirmed the question that names the box
/// (`gui::question_for_box`): install what the box offers over the program at `exe` (on the system under
/// `root`): replaced in place, unless a package manager installed it.
pub async fn install_from_box(server: &ServerEntry, info: &UpdateInfo, exe: &Path, root: &Path) -> anyhow::Result<Outcome> {
    if let Some(manager) = package_manager_of(exe, root) {
        return Ok(Outcome::UsePackageManager { manager, version: info.version.clone() });
    }
    let new = download(server, info, exe, |_, _| {}).await?;
    replace_exe(exe, &new)?;
    Ok(Outcome::Restart { version: info.version.clone() })
}

/// The lock for an install over the program at `exe`: beside what is replaced, not in a Mac app,
/// where a new file breaks the signature.
fn lock_of(exe: &Path) -> PathBuf {
    let (current, _) = places(exe);
    current.with_file_name(format!(".{}.lock", current.file_name().unwrap_or_default().to_string_lossy()))
}

/// The version of the program at `exe`, as it says itself.
fn version_at(exe: &Path) -> Option<String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(exe).arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let st = wait_for(&mut child, Duration::from_secs(20)).ok()??;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut text).ok()?;
    let v = text.strip_prefix("tapkvm-client ")?.trim().to_string();
    (st.success() && Version::parse(&v).is_some()).then_some(v)
}

/// Install `offered` with `work`, which gets the path of the program: one window at a time.
/// If another window installed it meanwhile, this one only has to start again: a second
/// install would lose the older program, which is the way back ([`go_back`]).
pub async fn one_window(offered: &str, work: impl AsyncFnOnce(PathBuf) -> anyhow::Result<Outcome>) -> anyhow::Result<Outcome> {
    one_window_at(program_path()?, offered, work).await
}

async fn one_window_at(exe: PathBuf, offered: &str, work: impl AsyncFnOnce(PathBuf) -> anyhow::Result<Outcome>) -> anyhow::Result<Outcome> {
    // Longer than the longest download.
    let until = std::time::Instant::now() + Duration::from_secs(40 * 60);
    let lock = loop {
        match crate::config::try_lock(&lock_of(&exe)) {
            Ok(Some(f)) => break Some(f),
            Ok(None) => {
                anyhow::ensure!(std::time::Instant::now() < until, "another TapKVM window still installs an update");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            // A folder that is not ours: a package, which its own service or the person installs.
            Err(_) => break None,
        }
    };
    if lock.is_some() {
        let exe = exe.clone();
        let there = tokio::task::spawn_blocking(move || version_at(&exe)).await?;
        if let Some(version) = there.filter(|v| !is_newer(offered, v)) {
            // The older program beside it is the way back of that install: it stays ([`settled`]).
            UPDATED.store(true, std::sync::atomic::Ordering::Relaxed);
            return Ok(Outcome::Restart { version });
        }
    }
    work(exe).await
}

/// Install what GitHub's newest release offers (its signature checked).
pub async fn install_from_github(o: &crate::github_update::Offer, exe: &Path) -> anyhow::Result<Outcome> {
    use crate::github_update::{Installed, Kind, install};
    #[cfg(all(target_os = "linux", feature = "gui"))]
    if matches!(o.kind, Kind::Package { .. }) && o.repo.eq_ignore_ascii_case(crate::github_update::BUILT_IN_REPO) {
        use crate::package_update::Refused;
        // The service of the package gets and checks the release itself, only from the built-in repository (D198).
        match tokio::task::spawn_blocking(crate::package_update::ask).await? {
            Ok(version) => return Ok(Outcome::Restart { version }),
            Err(Refused::Busy) => anyhow::bail!("the update service of this computer still works on it"),
            // Then the package is downloaded for the last step by hand.
            Err(Refused::NotThere(why)) => tracing::warn!("the update service did not install version {}: {why}", o.version),
        }
    }
    let app = crate::mac_bundle::replaceable(exe).filter(|_| o.kind == Kind::Package { manager: "disk-image" });
    // A disk image that the person downloaded is theirs: only our own is deleted.
    let theirs = crate::github_update::downloads().is_some_and(|d| d.join(&o.asset).exists());
    let (path, command) = match install(o, exe).await? {
        Installed::Replaced { version } => return Ok(Outcome::Restart { version }),
        Installed::Downloaded { path, command } => (path, command),
    };
    let version = o.version.clone();
    let Some(app) = app else { return Ok(Outcome::Package { path, command, version }) };
    let tools = crate::mac_bundle::System { limit: Duration::from_secs(300) };
    tokio::task::spawn_blocking(move || from_image(path, command, version, &app, theirs, &tools)).await.map_err(Into::into)
}

/// The Mac app from the checked image at `path`. If that does not work, the last step is
/// left to the person, as with a package.
pub(crate) fn from_image(
    path: PathBuf,
    command: String,
    version: String,
    app: &Path,
    theirs: bool,
    sys: &dyn crate::mac_bundle::Tools,
) -> Outcome {
    let mount = std::env::temp_dir().join(format!("tapkvm-update-{}", std::process::id()));
    let r = crate::mac_bundle::replace(&path, app, &mount, sys);
    // Only an empty folder: never what is still mounted there.
    let _ = std::fs::remove_dir(&mount);
    if let Err(e) = r {
        tracing::warn!("{} is not replaced: {e:#}", app.display());
        return Outcome::Package { path, command, version };
    }
    if !theirs {
        let _ = std::fs::remove_file(&path);
    }
    Outcome::Restart { version }
}

#[cfg(test)]
mod tests {

    /// Audit B1: on Linux the running program's path (/proc/self/exe) follows
    /// a rename, so after `replace_exe` moved it to `.old`, `current_exe()`
    /// names the old version and "Restart" started it again. The path
    /// recorded at start is the one the update was written to.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_recorded_program_path_survives_the_update() {
        let d = std::env::temp_dir().join(format!("tapkvm-restart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("tapkvm-client");
        // A shell waiting on its input stands in for the running client.
        std::fs::copy("/bin/sh", &exe).unwrap();
        let mut child = std::process::Command::new(&exe).args(["-c", "read x"]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        let recorded = ProgramPath::default();
        recorded.record(std::fs::read_link(format!("/proc/{}/exe", child.id())).unwrap());
        let new = d.join("tapkvm-client.new");
        std::fs::copy("/bin/sh", &new).unwrap();
        replace_exe(&exe, &new).unwrap();
        // What current_exe() would say in that process now: the old file.
        let live = std::fs::read_link(format!("/proc/{}/exe", child.id())).unwrap();
        assert_eq!(live, d.join("tapkvm-client.old"));
        // What the client restarts: the path it started from, now the new version.
        assert_eq!(recorded.get().unwrap(), exe);
        child.kill().unwrap();
        child.wait().unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        // The GUI never asks the system again after start.
        let gui = include_str!("gui.rs");
        assert!(!gui.contains("std::env::current_exe()"), "gui.rs must use update::program_path(), not current_exe() (B1)");
    }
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

    /// D153, D198: the packages have the names of `scripts/package.sh`, and dpkg names its list
    /// after the package. The program in the package for older systems is `tapkvm-client` too.
    #[test]
    fn both_client_packages_are_known_by_the_list_of_dpkg() {
        let list = include_str!("tests/tapkvm-client.list");
        for pkg in ["tapkvm-client", "tapkvm-client-compat"] {
            let d = crate::fake_server::tmp(&format!("pm-{pkg}"));
            std::fs::create_dir_all(d.join("var/lib/dpkg/info")).unwrap();
            std::fs::create_dir_all(d.join("var/lib/rpm")).unwrap();
            std::fs::write(d.join(format!("var/lib/dpkg/info/{pkg}.list")), list).unwrap();
            for program in ["/usr/bin/tapkvm-client", "/usr/bin/tapkvm-viewer"] {
                assert_eq!(package_manager_of(Path::new(program), &d), Some("apt"), "{program} of {pkg}");
            }
            #[cfg(feature = "gui")]
            assert_eq!(
                crate::auto_update::install_kind_of(Path::new("/usr/bin/tapkvm-client"), &d),
                crate::auto_update::InstallKind::Package("apt"),
                "{pkg} asks its update service"
            );
            let _ = std::fs::remove_dir_all(&d);
        }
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
    fn compat_builds_keep_their_track() {
        // D153: the build linked for glibc 2.17 updates to the same kind of build.
        assert_eq!(with_compat("linux-x86_64".into(), true).as_deref(), Some("linux-x86_64-compat"));
        assert_eq!(with_compat("linux-armv7".into(), true).as_deref(), Some("linux-armv7-compat"));
        assert_eq!(with_compat("linux-x86_64".into(), false).as_deref(), Some("linux-x86_64"));
        assert_eq!(with_compat("windows-x86_64".into(), true), None, "only Linux has a compat build");
        assert_eq!(with_compat("linux-x86_64-headless".into(), true), None);
        assert_eq!(platform_key().is_some_and(|k| k.ends_with("-compat")), is_compat_build());
    }

    #[test]
    fn platform_keys() {
        assert_eq!(platform_key_for("linux", "x86_64", true).as_deref(), Some("linux-x86_64"));
        assert_eq!(platform_key_for("linux", "arm", false).as_deref(), Some("linux-arm-headless"));
        assert_eq!(platform_key_for("macos", "aarch64", true).as_deref(), Some("macos-aarch64"));
        assert_eq!(platform_key_for("windows", "x86_64", false).as_deref(), Some("windows-x86_64-headless"));
        assert_eq!(platform_key_for("freebsd", "x86_64", true), None);
        // D147: no Intel Mac builds, and an Intel Mac is told so.
        assert_eq!(platform_key_for("macos", "x86_64", true), None);
        assert!(no_builds_reason("macos", "x86_64").contains("Apple Silicon only"));
        assert_eq!(no_builds_reason("freebsd", "x86_64"), "no published client builds for this platform");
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
    /// script packages every client folder the build script fills, and the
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
        assert!(targets.len() >= 6, "{targets:?}");
        // D194: nothing for ARMv6.
        assert!(!targets.iter().any(|t| t.starts_with("arm-")), "{targets:?}");
        for must in ["armv7-unknown-linux-musleabihf", "x86_64-pc-windows-gnu", "aarch64-pc-windows-gnullvm"] {
            assert!(targets.contains(&must), "{must} is no longer built");
        }
        // The cross-built Linux clients: `GUI_TARGETS=(<target>:<lib folder> …)`.
        let gui = build.lines().find(|l| l.trim_start().starts_with("GUI_TARGETS=(x86_64")).expect("the client list");
        let gui: Vec<&str> = gui
            .trim()
            .trim_start_matches("GUI_TARGETS=(")
            .trim_end_matches(')')
            .split_whitespace()
            .map(|g| g.split(':').next().unwrap())
            .collect();
        assert_eq!(gui, ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "armv7-unknown-linux-gnueabihf"]);
        // Each client lands next to its platform's server (scripts/lib/dist.sh), and a whole release needs it.
        let dist = include_str!("../../../scripts/lib/dist.sh");
        for (g, plat) in gui.iter().zip(["linux-x86_64", "linux-aarch64", "linux-armv7"]) {
            assert!(dist.contains(&format!("{g}) echo {plat}")) || dist.contains(&format!("| {g}) echo {plat}")), "dist.sh: {g} -> {plat}");
            assert!(release.contains(&format!("\"$P/{plat}/tapkvm-client\"")), "release.sh does not require the {plat} client");
            // D153: and the build for older systems beside it.
            assert!(
                release.contains(&format!("\"$P/{plat}/tapkvm-client-compat\"")),
                "release.sh does not require the {plat} compat client"
            );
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
        assert_eq!(platform_key_for("macos", "aarch64", true).as_deref(), Some("macos-aarch64"));
        // The Mac script makes the one set the release script collects: Apple Silicon (D147).
        let mac = include_str!("../../../scripts/build-macos.sh");
        assert!(mac.contains("T=aarch64-apple-darwin SET=apple-silicon"));
        assert!(!mac.contains("x86_64-apple-darwin") && !mac.contains("lipo "), "no Intel or universal set (D147)");
        assert!(release.contains("\"$P\"/macos-*/") && mac.contains("OUT=dist/prod/bin") && mac.contains("target-cpu=apple-m1"));
    }

    /// D130, D144: every client download is called "client", a Raspberry Pi
    /// 3B and up can be built and downloaded by that name, and the device
    /// guide lists every build folder.
    #[test]
    fn platforms_have_names_people_look_for() {
        let build = include_str!("../../../scripts/build-all.sh");
        let release = include_str!("../../../scripts/release.sh");
        let package = include_str!("../../../scripts/package.sh");
        let guide = include_str!("../../../docs/PLATFORMS.md");
        assert!(package.contains("tapkvm-client-$VERSION-windows-$WINARCH") && !package.contains("tapkvm-viewer-$VERSION"));
        assert!(
            release.contains("tapkvm-client-*-windows-x64.zip) kind=client")
                && release.contains("tapkvm-client-*-windows-arm64.zip) kind=client")
        );
        // One program and one name: nothing is built or released as "viewer"
        // any more (the packages keep the old name only as a link, D144).
        for (file, text) in [("build-all.sh", build), ("release.sh", release)] {
            assert!(!text.contains("tapkvm-viewer"), "scripts/{file} still names tapkvm-viewer");
        }
        // No headless client and no command-line client downloads (D144).
        assert!(!release.contains("tapkvm-client-headless") && !release.contains("-czf \"$OUT/tapkvm-client-$v-$t.tar.gz\""));
        // The platform name expands to both ARM builds and asks for the ARM clients
        // (its case runs to the next ";;"); a Linux PC's name does the same for x86-64 (D146).
        let entry = |name: &str| -> String {
            let at = build.find(&format!("    {name}|")).unwrap_or_else(|| panic!("the {name} platform name"));
            build[at..].split(";;").next().unwrap_or_default().to_string()
        };
        let alias = entry("pi-3");
        for must in [
            "pi-3b-and-up",
            "aarch64-unknown-linux-musl",
            "armv7-unknown-linux-musleabihf",
            "GUI_ASKED+=(aarch64-unknown-linux-gnu",
            "armv7-unknown-linux-gnueabihf",
        ] {
            assert!(alias.contains(must), "{must}: {alias}");
        }
        let pc = entry("linux-x86_64");
        assert!(pc.contains("x86_64-unknown-linux-musl") && pc.contains("GUI_ASKED+=(x86_64-unknown-linux-gnu"), "{pc}");
        assert!(build.contains("GUI_TARGETS=(${GUI_ASKED[@]+") && build.contains("docs/PLATFORMS.md"));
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
        assert!(guide.contains("Raspberry Pi 3B, 3B+, 4, 5, Zero 2 W") && guide.contains("tapkvm-client-<v>-windows-x64.zip"));
        // The Windows client opens no console window, and the build refuses one that would.
        let main = include_str!("main.rs");
        assert!(
            main.contains("#![cfg_attr(all(windows, feature = \"gui\"), windows_subsystem = \"windows\")]")
                && main.contains("winconsole::attach();")
        );
        assert!(build.contains("grep -q \"(GUI)\""));
    }

    /// D131, D144: the client package, the full-screen launcher and the
    /// deploy script stay one thing: one launcher file, the same build
    /// folders as the build script, and options the client really has.
    #[test]
    fn the_client_package_and_the_full_screen_launcher_stay_in_step() {
        let build = include_str!("../../../scripts/build-all.sh");
        let package = include_str!("../../../scripts/package.sh");
        let deploy = include_str!("../../../scripts/deploy-client.sh");
        let kiosk = include_str!("../../../packaging/client/tapkvm-client-kiosk");
        let control = include_str!("../../../packaging/deb/tapkvm-client/control.in");
        let postinst = include_str!("../../../packaging/deb/tapkvm-client/postinst");
        let spec = include_str!("../../../packaging/rpm/tapkvm-client.spec.in");
        let main = include_str!("main.rs");
        // Every client the scripts take is one the build makes, in the same
        // platform folder (dist/<variant>/bin/<platform>/tapkvm-client, D142).
        assert!(
            build.contains("cp \"$TDIR/by-target/$T/$T/release/tapkvm-client\" \"$G/tapkvm-client\""),
            "build-all.sh puts the client at <platform>/tapkvm-client"
        );
        assert!(deploy.contains("dist/prod/bin/linux-$REL/tapkvm-client"), "deploy-client.sh takes the built client");
        for (t, plat) in [
            ("aarch64-unknown-linux-gnu", "linux-aarch64"),
            ("armv7-unknown-linux-gnueabihf", "linux-armv7"),
            ("x86_64-unknown-linux-gnu", "linux-x86_64"),
        ] {
            assert!(package.contains(&format!("dist_bin \"$VARIANT\" {plat}")), "package.sh does not take the {plat} client");
            assert!(build.contains(&format!("{t}:")), "build-all.sh does not build {t}");
        }
        // One launcher: the script installs the file, and carries no copy of it.
        assert!(deploy.contains("packaging/client/tapkvm-client-kiosk") && package.contains("$P/tapkvm-client-kiosk"));
        // No second player: the screen at login is the client, full screen.
        for player in ["gst-launch", "v4l2h264dec", "--backend"] {
            assert!(!kiosk.contains(player) && !deploy.contains(player), "{player}");
        }
        assert!(deploy.contains("\"$K\" enable") && deploy.contains("\"$K\" disable") && deploy.contains("\"$K\" status"));
        for sub in ["  enable)", "  disable)", "  status)"] {
            assert!(kiosk.contains(sub), "{sub}");
        }
        // The launcher finds the program where the package and a hand install put it.
        assert!(kiosk.contains("/usr/bin/tapkvm-client /usr/local/bin/tapkvm-client"));
        assert!(kiosk.contains("\"$BIN\" --fullscreen") && main.contains("fullscreen: bool"));
        // Its behaviour test runs in the standard check.
        assert!(include_str!("../../../scripts/check.sh").contains("packaging/client/test-kiosk.sh"));
        // The 1.0.14 names still start it: menus, the screen's unit, scripts.
        assert!(package.contains("\"$R/usr/bin/tapkvm-client\"") && package.contains("\"$R/usr/bin/tapkvm-viewer\""));
        assert!(package.contains("\"$R/usr/bin/tapkvm-viewer-kiosk\""));
        // A server name reaches a shell and a unit file: both places refuse anything but an address.
        assert!(kiosk.contains("*[!A-Za-z0-9.:_-]*") && deploy.contains("*[!A-Za-z0-9.:_-]*"));
        // Packages: the C library version is read from the program; the
        // package takes over the old viewer's; nothing is started at install.
        assert!(control.contains("libc6 (>= @GLIBC@)") && spec.contains("glibc >= @GLIBC@") && package.contains("client_glibc"));
        assert!(control.contains("Replaces: tapkvm-viewer") && control.contains("Conflicts: tapkvm-viewer"));
        assert!(spec.lines().any(|l| l.starts_with("Obsoletes:") && l.ends_with(" tapkvm-viewer < 1.0.15")));
        assert!(!control.contains("Pre-Depends") && !postinst.contains("enable --now") && !spec.contains("enable --now"));
        // The Mac script checks before it builds and starts what it built.
        let mac = include_str!("../../../scripts/build-macos.sh");
        for must in ["--check) CHECK=1", "codesign --verify --deep --strict", "hdiutil verify", "--version) || die"] {
            assert!(mac.contains(must), "{must}");
        }
        assert!(!mac.contains("tapkvm-client-headless"), "no headless client on macOS (D144)");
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
        // 1.0.15: the box is getting its own version's client from its release:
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

    /// Two windows of one program install the same update: only the first one replaces the
    /// program, so the version from before stays the way back.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn two_windows_install_an_update_one_time() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static INSTALLS: AtomicU32 = AtomicU32::new(0);
        let dir = fake::tmp("update-windows");
        let exe = dir.join("tapkvm-client");
        let says = |v: &str| format!("#!/bin/sh\necho tapkvm-client {v}\n");
        std::fs::write(&exe, says("1.4.0")).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let window = |offered: &'static str| {
            let (exe, new) = (exe.clone(), says(offered));
            tokio::spawn(one_window_at(exe, offered, async move |exe: PathBuf| {
                INSTALLS.fetch_add(1, Ordering::Relaxed);
                let n = sibling(&exe, ".new");
                std::fs::write(&n, new)?;
                tokio::time::sleep(Duration::from_millis(300)).await;
                replace_exe(&exe, &n)?;
                Ok(Outcome::Restart { version: offered.into() })
            }))
        };
        let (a, b) = (window("1.4.1"), window("1.4.1"));
        for r in [a, b] {
            assert_eq!(r.await.unwrap().unwrap(), Outcome::Restart { version: "1.4.1".into() });
        }
        assert_eq!(INSTALLS.load(Ordering::Relaxed), 1);
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), says("1.4.1"));
        assert_eq!(std::fs::read_to_string(sibling(&exe, ".old")).unwrap(), says("1.4.0"), "the way back");
        // An older offer does not replace it; a newer one does.
        assert_eq!(window("1.4.0").await.unwrap().unwrap(), Outcome::Restart { version: "1.4.1".into() });
        window("1.4.2").await.unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), says("1.4.2"));
        // The lock of a Mac app is not in the app.
        let app = Path::new("/Applications/TapKVM.app/Contents/MacOS/tapkvm-client");
        assert_eq!(lock_of(app), Path::new("/Applications/.TapKVM.app.lock"));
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
    fn the_previous_program_is_cleaned_up() {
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
        // An update in the first minute: the old program is this version, and stays.
        let tried = dir.join("update.tried");
        std::fs::write(&old, b"this version").unwrap();
        let runs = |v: &'static str| move |_: &Path| Some(v.to_string());
        settled_with(&exe, &tried, true, runs(CURRENT_VERSION));
        assert!(old.exists());
        // Another window installed another version, or installs one now: also then.
        settled_with(&exe, &tried, false, runs("99.0.0"));
        assert!(old.exists());
        let installs = crate::config::try_lock(&lock_of(&exe)).unwrap().unwrap();
        settled_with(&exe, &tried, false, runs(CURRENT_VERSION));
        assert!(old.exists());
        drop(installs);
        settled_with(&exe, &tried, false, runs(CURRENT_VERSION));
        assert!(!old.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// This window did not install the update: another window did, and the new version is on
    /// trial. Its way back stays.
    #[cfg(unix)]
    #[test]
    fn a_window_of_the_version_before_leaves_the_way_back() {
        let dir = fake::tmp("update-other-window");
        let exe = dir.join("tapkvm-client");
        let (old, tried) = (sibling(&exe, ".old"), dir.join("update.tried"));
        std::fs::write(&old, b"this version").unwrap();
        let put = |v: &str| {
            std::fs::write(&exe, format!("#!/bin/sh\necho tapkvm-client {v}\n")).unwrap();
            std::fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        };
        put("99.0.0");
        settled_at(&exe, &tried, false);
        assert!(old.exists(), "the new version can still go back");
        put(CURRENT_VERSION);
        settled_at(&exe, &tried, false);
        assert!(!old.exists(), "this version is the new one, and ran for a minute");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// D198: the new version must start before the old one is given up.
    #[cfg(unix)]
    #[test]
    fn a_new_version_that_does_not_start_is_taken_back() {
        let dir = fake::tmp("update-prove");
        let exe = dir.join("tapkvm-client");
        let put = |new: &str| {
            std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
            let n = sibling(&exe, ".new");
            std::fs::write(&n, new).unwrap();
            replace_exe(&exe, &n).unwrap();
        };
        put("#!/bin/sh\n[ \"$*\" = --version ]\n");
        check_new(&exe).unwrap();
        assert!(has_old(&exe), "kept until the new one ran for a minute");
        for bad in ["#!/bin/sh\nexit 1\n", "#!/nonexistent/sh\n", "\x7fELF not a program"] {
            put(bad);
            let e = check_new(&exe).unwrap_err().to_string();
            assert!(e.contains("does not start") && e.contains("stays"), "{e}");
            assert_eq!(std::fs::read_to_string(&exe).unwrap(), "#!/bin/sh\nexit 0\n", "{bad}");
            assert!(!has_old(&exe));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows: the program that keeps the full-screen screen running is the old file
    /// itself, and cannot be deleted. The next update moves it aside.
    #[test]
    fn an_old_program_that_still_runs_does_not_stop_the_next_update() {
        let dir = fake::tmp("update-busy");
        let exe = dir.join("tapkvm-client");
        let old = sibling(&exe, ".old");
        let busy = |_: &Path| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        for n in 0..2 {
            std::fs::write(&old, format!("running {n}")).unwrap();
            clear_old(&old, busy).unwrap();
            assert!(!old.exists());
        }
        std::fs::write(&exe, "current").unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3, "both are aside");
        cleanup_old_at(&exe);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "deleted when they no longer run");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows, full screen at login: the old program is the one that keeps the screen running.
    /// After a minute of the new version, it is not the way back any more.
    #[test]
    fn the_trial_ends_also_when_the_old_program_still_runs() {
        let dir = fake::tmp("update-trial");
        let exe = dir.join("tapkvm-client");
        std::fs::write(&exe, "new").unwrap();
        std::fs::write(sibling(&exe, ".old"), "still runs").unwrap();
        for _ in 0..2 {
            cleanup_old_with(&exe, |_| Err(std::io::ErrorKind::PermissionDenied.into()));
            assert!(!has_old(&exe), "on trial for ever");
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "aside, and only one time");
        }
        cleanup_old_at(&exe);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "deleted when it no longer runs");
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The version that an update started is written down: if another version runs
    /// afterwards, that update failed and is not installed by itself again.
    #[test]
    fn a_version_that_did_not_stay_is_remembered() {
        let dir = fake::tmp("update-tried");
        let p = dir.join("sub/update.tried");
        assert_eq!(failed_version(&p, "1.4.0"), None);
        mark_tried(&p, "1.4.1");
        assert_eq!(failed_version(&p, "1.4.0").as_deref(), Some("1.4.1"));
        assert_eq!(failed_version(&p, "1.4.1"), None, "it runs");
        forget_tried(&p, "1.4.0");
        assert!(p.exists(), "the old version ran for a minute: still remembered");
        forget_tried(&p, "1.4.1");
        assert!(!p.exists());
        std::fs::write(&p, "rubbish").unwrap();
        assert_eq!(failed_version(&p, "1.4.0"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
