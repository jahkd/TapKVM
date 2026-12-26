//! Updating TapKVM from a signed package (`.tapkvmpkg`, D89). Root only: the helper
//! (for the admin page) and `tapkvm-server admin update` (the command line, as
//! root) both call these functions.
//!
//! Layout on the device:
//!
//! ```text
//! /opt/tapkvm/releases/<version>-<created>-<n>/   one folder per release
//!     bin/tapkvm-server, src/ (installer, scripts, profiles), manifest.json,
//!     db-before-update.db (the database as it was when we updated away from it)
//! /opt/tapkvm/current, previous                   links to release folders
//! /opt/tapkvm/update-state.json                   what the last update did
//! /var/log/tapkvm-update/<time>.log                      its installer output
//! /etc/tapkvm/update-keys/*.pub                         keys packages must be signed with (tapkvm-release-<id>.pub)
//! ```
//!
//! Steps: the package is checked (signature, every file's checksum, paths,
//! CPU type, version) and unpacked into a new release folder; a copy of the
//! database is kept in the release we leave; then `scripts/update-apply.sh`
//! *from the new release* runs as its own systemd job (so it survives the
//! services restarting): it runs that release's installer, waits up to two
//! minutes for TapKVM to answer, and if it doesn't, restores the database copy
//! and reinstalls the previous release.

use std::fs;
use std::io::BufReader;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const BASE: &str = "/opt/tapkvm";
pub const KEYS_DIR: &str = "/etc/tapkvm/update-keys";
const LOG_DIR: &str = "/var/log/tapkvm-update";
/// An update still "running" after this long is treated as dead (power cut), when
/// nobody can say whether its job runs.
const STALE_SECS: u64 = 20 * 60;
/// So long after the start, a job that systemd does not know has ended.
const JOB_STARTS_SECS: u64 = 60;
/// The job ended without a result: a power cut, or somebody stopped it ([`settle`]).
pub const INTERRUPTED: &str = "interrupted";

fn base() -> PathBuf {
    #[cfg(unix)]
    if let Some(p) = crate::netd_tools::host::fake_path(BASE) {
        return p;
    }
    PathBuf::from(std::env::var_os("TAPKVM_UPDATE_BASE").unwrap_or_else(|| BASE.into()))
}

/// A system path, under a test's root (`netd_tools::host`) when there is one.
fn sys_path(p: &str) -> PathBuf {
    #[cfg(unix)]
    return crate::netd_tools::host::path(p);
    #[cfg(not(unix))]
    PathBuf::from(p)
}

/// Run a program and wait: did it succeed, and its standard output.
fn run_sync(prog: &str, args: &[&str]) -> Option<(bool, String)> {
    #[cfg(unix)]
    return crate::netd_tools::host::output_sync(prog, args).map(|o| (o.ok, o.stdout));
    #[cfg(not(unix))]
    std::process::Command::new(prog).args(args).output().ok().map(|o| (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned()))
}
fn releases() -> PathBuf {
    base().join("releases")
}
fn state_path() -> PathBuf {
    base().join("update-state.json")
}
fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// What the last update did. Written by [`begin`] and by update-apply.sh.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub struct State {
    /// applying, done, rolling-back, failed-rolled-back, rolled-back, rollback-failed,
    /// interrupted
    pub status: String,
    pub from: String,
    pub to: String,
    pub started: u64,
    #[serde(default)]
    pub finished: u64,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub log: String,
}

impl State {
    /// The job did not write its result yet.
    pub fn unfinished(&self) -> bool {
        matches!(self.status.as_str(), "applying" | "rolling-back")
    }
    pub fn running(&self) -> bool {
        self.unfinished() && now().saturating_sub(self.started) < STALE_SECS
    }
    /// Does the job still run? `job`: what systemd says, if it answered.
    fn alive(&self, job: Option<bool>) -> bool {
        self.unfinished()
            && match job {
                Some(true) => true,
                // Also when the clock went back at the power cut.
                Some(false) => now().abs_diff(self.started) < JOB_STARTS_SECS,
                None => self.running(),
            }
    }
}

pub fn read_state() -> Option<State> {
    serde_json::from_slice(&fs::read(state_path()).ok()?).ok()
}

fn write_state(s: &State) -> Result<()> {
    let tmp = state_path().with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec(s)?)?;
    #[cfg(unix)]
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644))?;
    fs::rename(&tmp, state_path())?;
    Ok(())
}

/// Public keys (32 bytes) packages may be signed with: `KEYS_DIR/*.pub`, one hex key each.
pub fn trusted_keys() -> Vec<Vec<u8>> {
    #[cfg(unix)]
    let fake = crate::netd_tools::host::fake_path(KEYS_DIR);
    #[cfg(not(unix))]
    let fake: Option<PathBuf> = None;
    let dir = fake.or_else(|| std::env::var_os("TAPKVM_UPDATE_KEYS").map(PathBuf::from)).unwrap_or_else(|| KEYS_DIR.into());
    let mut keys = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().extension().is_some_and(|x| x == "pub")
            && let Ok(text) = fs::read_to_string(e.path())
            && let Ok(k) = hex::decode(text.trim())
            && k.len() == 32
        {
            keys.push(k);
        }
    }
    keys
}

/// "arm-unknown-linux-musleabihf" -> "arm", as `std::env::consts::ARCH` names it.
pub fn target_arch(triple: &str) -> &str {
    match triple.split('-').next().unwrap_or("") {
        a if a.starts_with("armv7") || a.starts_with("armv6") || a == "arm" => "arm",
        "riscv64gc" | "riscv64" => "riscv64",
        a => a,
    }
}

/// Can a package built for `target` run here (D134)? The CPU family must
/// match (`arch`: this program's), and ARMv7 code never goes on an ARMv6
/// CPU (`machine` = `uname -m`, e.g. armv6l on a Pi Zero W or Pi 1), which
/// would crash with an illegal instruction.
pub fn package_fits(target: &str, arch: &str, machine: &str) -> bool {
    target_arch(target) == arch && !(target.starts_with("armv7") && machine.starts_with("armv6"))
}

/// A version in SemVer order (D134): "1.2.3" < "1.2.4"; a pre-release comes
/// before its release ("1.1.0-rc.1" < "1.1.0"); pre-release parts compare
/// numerically when both are numbers ("rc.2" < "rc.10"); build metadata
/// ("+abc") is ignored; anything unreadable counts as 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionKey {
    core: (u64, u64, u64),
    pre: Vec<String>,
}

impl Ord for VersionKey {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        self.core.cmp(&o.core).then_with(|| match (self.pre.is_empty(), o.pre.is_empty()) {
            (true, true) => Equal,
            (true, false) => Greater,
            (false, true) => Less,
            (false, false) => {
                for (a, b) in self.pre.iter().zip(&o.pre) {
                    let c = match (a.parse::<u64>(), b.parse::<u64>()) {
                        (Ok(x), Ok(y)) => x.cmp(&y),
                        (Ok(_), Err(_)) => Less,
                        (Err(_), Ok(_)) => Greater,
                        _ => a.cmp(b),
                    };
                    if c != Equal {
                        return c;
                    }
                }
                self.pre.len().cmp(&o.pre.len())
            }
        })
    }
}
impl PartialOrd for VersionKey {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

pub fn version_key(v: &str) -> VersionKey {
    let v = v.trim().trim_start_matches('v');
    let v = v.split('+').next().unwrap_or("");
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, p.split('.').filter(|x| !x.is_empty()).map(String::from).collect()),
        None => (v, vec![]),
    };
    let mut it = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    VersionKey { core: (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0)), pre }
}

/// A release folder's description (its saved manifest, without the file list).
fn release_info(dir: &Path) -> Value {
    let m: Value = fs::read(dir.join("manifest.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
    json!({
        "name": dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        "version": m["version"], "commit": m["commit"], "created": m["created"], "target": m["target"],
        "installer": dir.join("src/scripts/setup-pi.sh").is_file(),
        "db_copy": dir.join("db-before-update.db").is_file(),
    })
}

fn link(name: &str) -> Option<PathBuf> {
    fs::read_link(base().join(name)).ok().filter(|p| p.is_dir())
}

/// Check and unpack a package into a new release folder. Nothing that is
/// installed changes. Returns the folder.
pub fn stage(pkg: &Path, allow_downgrade: bool) -> Result<PathBuf> {
    stage_with(pkg, allow_downgrade, None)
}

/// The oldest release the admin page can go back to (1.2.0 audit). The
/// server only asks (`allow_downgrade` after the `update.downgrade` risk
/// question); the root helper decides, with this floor built into its own
/// root-owned binary. A release older than the floor has the root helper
/// faults that 1.2.0 removes. Root can still go lower on the command line
/// (`sudo tapkvm-server admin update apply --allow-downgrade`). Raise it with a
/// release that removes a security fault in the root helper.
pub const DOWNGRADE_FLOOR: &str = "1.2.0";

/// May a package of version `pkg` replace `running` when the request comes
/// from the server? An update always may; a downgrade only to `floor` or newer.
pub fn may_go_back(pkg: &str, running: &str, floor: &str) -> bool {
    version_key(pkg) >= version_key(running) || version_key(pkg) >= version_key(floor)
}

/// [`stage`] for a request from the server (the root helper): a downgrade
/// stops at [`DOWNGRADE_FLOOR`], whatever the request says.
pub fn stage_for_server(pkg: &Path, allow_downgrade: bool) -> Result<PathBuf> {
    stage_with(pkg, allow_downgrade, Some(DOWNGRADE_FLOOR))
}

fn stage_with(pkg: &Path, allow_downgrade: bool, floor: Option<&str>) -> Result<PathBuf> {
    let keys = trusted_keys();
    let f = fs::File::open(pkg).with_context(|| format!("{}", pkg.display()))?;
    let opened = tapkvm_pkg::open(BufReader::new(f), &keys).map_err(|e| anyhow::anyhow!("{e}"))?;
    let m = opened.manifest.clone();
    ensure!(
        package_fits(&m.target, std::env::consts::ARCH, &crate::board::machine()),
        "this package is for {} ({}), but this device is {} ({})",
        target_arch(&m.target),
        m.target,
        std::env::consts::ARCH,
        crate::board::machine()
    );
    let running = env!("CARGO_PKG_VERSION");
    ensure!(
        allow_downgrade || version_key(&m.version) >= version_key(running),
        "[update.downgrade] this package is TapKVM {}, older than the running {running}",
        m.version
    );
    if let Some(f) = floor {
        ensure!(
            may_go_back(&m.version, running, f),
            "this package is TapKVM {}: the admin page cannot go back further than {f}. Root can: sudo tapkvm-server admin update apply --allow-downgrade",
            m.version
        );
    }
    ensure!(m.files.iter().any(|e| e.path == "bin/tapkvm-server"), "the package has no server binary");
    fs::create_dir_all(releases())?;
    #[cfg(unix)]
    fs::set_permissions(base(), fs::Permissions::from_mode(0o755))?;
    #[cfg(unix)]
    fs::set_permissions(releases(), fs::Permissions::from_mode(0o755))?;
    let name = format!("{}-{}-{}", m.version, m.created, now());
    let partial = releases().join(format!(".{name}.partial"));
    let _ = fs::remove_dir_all(&partial);
    fs::create_dir(&partial)?;
    #[cfg(unix)]
    fs::set_permissions(&partial, fs::Permissions::from_mode(0o755))?;
    if let Err(e) = opened.extract_to(&partial) {
        let _ = fs::remove_dir_all(&partial);
        bail!("{e}");
    }
    let mut saved = serde_json::to_value(&m)?;
    saved.as_object_mut().map(|o| o.remove("files"));
    fs::write(partial.join("manifest.json"), serde_json::to_vec_pretty(&saved)?)?;
    // It must run on this CPU and say what it is.
    let out = std::process::Command::new(partial.join("bin/tapkvm-server")).arg("--version").output();
    match out {
        Ok(o) if o.status.success() && String::from_utf8_lossy(&o.stdout).starts_with("tapkvm-server ") => {}
        Ok(o) => {
            let _ = fs::remove_dir_all(&partial);
            bail!("the package's server binary does not work here: {}", String::from_utf8_lossy(&o.stderr).trim());
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&partial);
            bail!("the package's server binary does not run on this device: {e}");
        }
    }
    let dir = releases().join(&name);
    fs::rename(&partial, &dir)?;
    Ok(dir)
}

/// The release that is installed now. A device installed before D89 has no
/// release folder, and the folder can be damaged: then one is made from what is installed (the binary, and the
/// project copy in /opt/tapkvm/src if there is one), so there is always
/// something to go back to.
fn current_or_adopt() -> Result<PathBuf> {
    if let Some(c) = link("current") {
        if is_installed(&c) != Some(false) {
            return Ok(c);
        }
        tracing::warn!("{} does not hold the installed program: a new release folder is made from what is installed", c.display());
    }
    let dir = releases().join(format!("{}-installed-{}", env!("CARGO_PKG_VERSION"), now()));
    fs::create_dir_all(dir.join("bin"))?;
    #[cfg(unix)]
    fs::copy(sys_path(&crate::netd_admin::bin_path()), dir.join("bin/tapkvm-server"))?;
    if cfg!(not(unix)) {
        anyhow::bail!("updates are applied on Linux only ({})", dir.display());
    }
    let src = base().join("src");
    if src.join("scripts/setup-pi.sh").is_file() {
        let (from, to) = (src.to_string_lossy(), dir.join("src").to_string_lossy().into_owned());
        let ok = run_sync("cp", &["-a", &from, &to]).ok_or_else(|| anyhow::anyhow!("cp could not be run"))?.0;
        ensure!(ok, "could not copy {} for going back", src.display());
    }
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(&json!({ "version": env!("CARGO_PKG_VERSION"), "commit": "", "created": 0 }))?,
    )?;
    set_link("current", &dir)?;
    Ok(dir)
}

fn set_link(name: &str, to: &Path) -> Result<()> {
    let tmp = base().join(format!(".{name}.new"));
    let _ = fs::remove_file(&tmp);
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, &tmp)?;
    if cfg!(not(unix)) {
        anyhow::bail!("updates are applied on Linux only ({})", to.display());
    }
    fs::rename(&tmp, base().join(name))?;
    Ok(())
}

fn start_job(mode: &str, new: &Path, old: &Path, db: &Path) -> Result<State> {
    let t = now();
    let log_dir = sys_path(LOG_DIR);
    fs::create_dir_all(&log_dir)?;
    #[cfg(unix)]
    fs::set_permissions(&log_dir, fs::Permissions::from_mode(0o750))?;
    let log = log_dir.join(format!("{t}-{mode}.log"));
    fs::write(&log, "")?;
    #[cfg(unix)]
    fs::set_permissions(&log, fs::Permissions::from_mode(0o640))?;
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let s = State {
        status: if mode == "apply" { "applying" } else { "rolling-back" }.into(),
        from: name(old),
        to: name(new),
        started: t,
        finished: 0,
        message: String::new(),
        log: log.to_string_lossy().into_owned(),
    };
    write_state(&s)?;
    // The script of the newer release drives both directions.
    let driver = if mode == "apply" { new } else { old };
    let script = driver.join("src/scripts/update-apply.sh");
    let script = if script.is_file() { script } else { new.join("src/scripts/update-apply.sh") };
    ensure!(script.is_file(), "no update-apply.sh in {} (packages before D89 cannot be applied this way)", driver.display());
    let s_ = |p: &Path| p.to_string_lossy().into_owned();
    let (unit, script, new_s, old_s, log_s, db_s, st) =
        (format!("--unit=tapkvm-update-{t}"), s_(&script), s_(new), s_(old), s_(&log), s_(db), s_(&state_path()));
    // When the job ends in any way, also by a kill, the services run again.
    let after = "--property=ExecStopPost=-/bin/systemctl --no-block start tapkvm-netd tapkvm-server";
    let ok =
        run_sync("systemd-run", &[&unit, "--collect", "--quiet", after, "/bin/bash", &script, mode, &new_s, &old_s, &log_s, &db_s, &st])
            .ok_or_else(|| anyhow::anyhow!("systemd-run could not be run"))?
            .0;
    if !ok {
        let failed = State {
            status: "rollback-failed".into(),
            message: "could not start the update job (systemd-run)".into(),
            finished: now(),
            ..s
        };
        write_state(&failed)?;
        bail!("could not start the update job (systemd-run)");
    }
    Ok(s)
}

/// Is an update job unit still active (D134)? `None`: systemd did not answer.
fn update_job() -> Option<bool> {
    run_sync("systemctl", &["list-units", "--no-legend", "--plain", "--state=active,activating,deactivating", "tapkvm-update-*"])
        .and_then(|(ok, out)| ok.then(|| out.lines().any(|l| l.trim_start().starts_with("tapkvm-update-"))))
}

/// Does an update of TapKVM, or the way back, run now?
pub fn busy() -> bool {
    read_state().is_some_and(|s| s.unfinished() && s.alive(update_job()))
}

/// The state of the last update, and the end of one whose job is dead (a power cut, a
/// kill): such a state would stay "applying" for ever, and the links could name a release
/// that is not installed. Only root can write the result; for others it is the answer only.
pub fn settle() -> Option<State> {
    if !read_state()?.unfinished() {
        return read_state();
    }
    // The job first: it writes its result before it ends, so the state read after is right.
    let job = update_job();
    let mut s = read_state()?;
    if !s.unfinished() || s.alive(job) {
        return Some(s);
    }
    let dir = |name: &str| Some(releases().join(name)).filter(|d| !name.is_empty() && !name.contains('/') && d.is_dir());
    let (from, to) = (dir(&s.from), dir(&s.to));
    let now_in = [&to, &from].into_iter().flatten().find(|d| is_installed(d) == Some(true));
    let has = match now_in {
        Some(d) => format!("TapKVM {} is installed", release_info(d)["version"].as_str().unwrap_or("?")),
        None => "TapKVM did not find which version is installed".into(),
    };
    if let (Some(t), Some(f)) = (&to, &from)
        && now_in == Some(t)
        && let Err(e) = set_link("current", t).and_then(|()| set_link("previous", f))
    {
        tracing::warn!("the installed release could not be recorded: {e:#}");
    }
    s.message = format!("the job stopped before its end. {has}. Install the update again, or go back");
    s.status = INTERRUPTED.into();
    s.finished = now();
    if let Err(e) = write_state(&s) {
        tracing::warn!("the end of the update could not be recorded: {e:#}");
    }
    Some(s)
}

/// Is the program of this release folder the installed one? `None`: it cannot be read.
#[cfg(unix)]
fn is_installed(dir: &Path) -> Option<bool> {
    let (a, b) = (dir.join("bin/tapkvm-server"), sys_path(&crate::netd_admin::bin_path()));
    let size = |p: &Path| fs::metadata(p).ok().map(|m| m.len());
    let there = size(&b)?;
    if size(&a) != Some(there) {
        return Some(false);
    }
    Some(fs::read(&b).ok()? == fs::read(&a).ok()?)
}
/// Updates are applied on Linux only.
#[cfg(not(unix))]
fn is_installed(_: &Path) -> Option<bool> {
    None
}

/// Apply a staged release. `db_copy` is a fresh copy of the database (from the
/// server), kept in the release we leave so a failed update can restore it.
pub fn begin(to: &Path, db_copy: &Path, db: &Path) -> Result<State> {
    begin_from(to, || fs::File::open(db_copy), db)
}

/// [`begin`] with the database copy from a file already open: the root helper
/// passes the file it checked (`handed_over`), never the path again (1.2.0
/// audit). `open` runs only after the checks pass.
pub fn begin_from(to: &Path, open: impl FnOnce() -> std::io::Result<fs::File>, db: &Path) -> Result<State> {
    if let Some(s) = settle() {
        ensure!(!s.unfinished(), "an update is already running (started {} s ago)", now().saturating_sub(s.started));
    }
    // D134: also a job that wrote no state.
    ensure!(update_job() != Some(true), "an update job (tapkvm-update-*) is still running");
    // Its installer uses the package manager too (D197). Held until the job runs.
    #[cfg(unix)]
    let _one = crate::netd_packages::claim_for_tapkvm_update()?;
    let from = current_or_adopt()?;
    ensure!(from != to, "that release is already installed");
    let keep = from.join("db-before-update.db");
    let mut src = open().context("keeping a copy of the database")?;
    let _ = fs::remove_file(&keep);
    let mut out = fs::File::create(&keep).context("keeping a copy of the database")?;
    #[cfg(unix)]
    fs::set_permissions(&keep, fs::Permissions::from_mode(0o600))?;
    std::io::copy(&mut src, &mut out).context("keeping a copy of the database")?;
    start_job("apply", to, &from, db)
}

/// Go back to the previous release, with the database as it was when we left it.
pub fn rollback(db: &Path) -> Result<State> {
    if let Some(s) = settle() {
        ensure!(!s.unfinished(), "an update is running. Wait for it to finish");
    }
    #[cfg(unix)]
    let _one = crate::netd_packages::claim_for_tapkvm_update()?;
    let cur = link("current").context("no release is recorded as installed")?;
    let prev = link("previous").context("there is no previous release to go back to")?;
    start_job("rollback", &prev, &cur, db)
}

/// [`rollback`] for a request from the server (the root helper): it stops at
/// [`DOWNGRADE_FLOOR`] too (1.2.0 re-audit). The version is the one in the
/// manifest root saved with the release; without a readable one the answer is
/// no. Root's own command and the way back from a failed update have no floor.
pub fn rollback_for_server(db: &Path) -> Result<State> {
    let prev = link("previous").context("there is no previous release to go back to")?;
    let name = prev.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    const ROOT: &str = "Root can go back: sudo tapkvm-server admin update rollback";
    let info = release_info(&prev);
    let version = info["version"].as_str().filter(|v| v.starts_with(|c: char| c.is_ascii_digit()));
    let Some(v) = version else { bail!("the version of the previous release ({name}) cannot be read. {ROOT}") };
    ensure!(
        may_go_back(v, env!("CARGO_PKG_VERSION"), DOWNGRADE_FLOOR),
        "the previous release is TapKVM {v}: the admin page cannot go back further than {DOWNGRADE_FLOOR}. {ROOT}"
    );
    rollback(db)
}

/// Last `n` lines of a log, without lines that could carry a password.
fn tail(path: &str, n: usize) -> Vec<String> {
    let text = fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..]
        .iter()
        .map(|l| if l.to_ascii_lowercase().contains("password") { "(line hidden: mentions a password)".to_string() } else { l.to_string() })
        .collect()
}

/// How TapKVM was installed (D134): "deb" or "rpm" (a package manager owns
/// the program, so it must update it too: a signed package or a GitHub
/// download would replace files apt/dnf then believe are theirs, and their
/// next upgrade would silently do nothing), or "installer" (the installer
/// script; signed packages are the update path).
pub fn channel() -> &'static str {
    channel_in(&sys_path("/"), |c| run_sync(c[0], &c[1..]).is_some_and(|(ok, _)| ok))
}

pub fn channel_in(root: &Path, run: impl Fn(&[&str]) -> bool) -> &'static str {
    if root.join("var/lib/dpkg/info/tapkvm-server.list").is_file() {
        return "deb";
    }
    if root.join("usr/bin/tapkvm-server").exists() && root.join("var/lib/rpm").is_dir() && run(&["rpm", "-q", "--quiet", "tapkvm-server"]) {
        return "rpm";
    }
    "installer"
}

#[cfg(unix)]
/// Refuse a signed-package or GitHub update from the admin page on a device
/// a package manager looks after (D134), unless the admin accepted that risk
/// (`allow`; D142). The refusal starts with the risk's code in brackets, so
/// the server turns it into the question (`risk::from_helper`).
pub fn refuse_if_package_managed(allow: bool) -> Result<()> {
    if allow {
        return Ok(());
    }
    match channel() {
        "deb" => bail!(
            "[update.package_managed] TapKVM was installed from a .deb here: update it with apt (sudo apt install ./tapkvm-server_<version>_<arch>.deb), not a TapKVM update package"
        ),
        "rpm" => bail!(
            "[update.package_managed] TapKVM was installed from an .rpm here: update it with dnf (sudo dnf install ./tapkvm-server-<version>.rpm), not a TapKVM update package"
        ),
        _ => Ok(()),
    }
}

pub fn status() -> Value {
    let st = settle();
    json!({
        "running_version": env!("CARGO_PKG_VERSION"),
        "channel": channel(),
        "state": st,
        "busy": busy(),
        "log": st.as_ref().map(|s| tail(&s.log, 200)).unwrap_or_default(),
        "current": link("current").map(|d| release_info(&d)),
        "previous": link("previous").map(|d| release_info(&d)),
        "keys": trusted_keys().iter().map(|k| tapkvm_pkg::key_id(k)).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_targets_map_to_this_machines_arch_names() {
        assert_eq!(target_arch("arm-unknown-linux-musleabihf"), "arm");
        assert_eq!(target_arch("armv7-unknown-linux-musleabihf"), "arm");
        assert_eq!(target_arch("aarch64-unknown-linux-musl"), "aarch64");
        assert_eq!(target_arch("x86_64-unknown-linux-musl"), "x86_64");
        assert_eq!(target_arch("riscv64gc-unknown-linux-musl"), "riscv64");
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(version_key("0.10.0") > version_key("0.9.9"));
        assert!(version_key("1.0.0") > version_key("0.99.0"));
        assert_eq!(version_key("0.1.0"), version_key("0.1.0"));
        assert!(version_key("0.1.1-rc1") > version_key("0.1.0"));
        // D134: pre-releases sort before their release.
        // D134: how TapKVM was installed.
        let d = crate::testtmp::dir("update-channel");
        assert_eq!(channel_in(&d, |_| true), "installer");
        std::fs::create_dir_all(d.join("usr/bin")).unwrap();
        std::fs::write(d.join("usr/bin/tapkvm-server"), b"").unwrap();
        std::fs::create_dir_all(d.join("var/lib/rpm")).unwrap();
        assert_eq!(channel_in(&d, |_| false), "installer", "rpm database but not our package");
        assert_eq!(channel_in(&d, |c| c == ["rpm", "-q", "--quiet", "tapkvm-server"]), "rpm");
        std::fs::create_dir_all(d.join("var/lib/dpkg/info")).unwrap();
        std::fs::write(d.join("var/lib/dpkg/info/tapkvm-server.list"), b"/usr/bin/tapkvm-server\n").unwrap();
        assert_eq!(channel_in(&d, |_| false), "deb");
        let _ = std::fs::remove_dir_all(&d);
        // D134: exact CPU checks for uploaded packages.
        assert!(package_fits("arm-unknown-linux-musleabihf", "arm", "armv6l"));
        assert!(!package_fits("armv7-unknown-linux-musleabihf", "arm", "armv6l"), "no ARMv7 code on a Pi Zero W");
        assert!(package_fits("armv7-unknown-linux-musleabihf", "arm", "armv7l"));
        assert!(package_fits("arm-unknown-linux-musleabihf", "arm", "armv7l"), "ARMv6 code runs on ARMv7");
        assert!(package_fits("aarch64-unknown-linux-musl", "aarch64", "aarch64"));
        assert!(!package_fits("aarch64-unknown-linux-musl", "x86_64", "x86_64"));
        assert!(package_fits("riscv64gc-unknown-linux-musl", "riscv64", "riscv64"));
        assert!(version_key("1.1.0-rc.1") < version_key("1.1.0"));
        assert!(version_key("1.1.0-rc.2") < version_key("1.1.0-rc.10"));
        assert!(version_key("1.1.0-alpha") < version_key("1.1.0-beta"));
        assert!(version_key("1.1.0-rc.1") > version_key("1.0.11"));
        assert_eq!(version_key("v1.0.11+abc"), version_key("1.0.11"));
    }

    #[test]
    fn an_update_older_than_the_stale_limit_no_longer_blocks_a_new_one() {
        let s = State { status: "applying".into(), started: now(), ..Default::default() };
        assert!(s.running());
        let old = State { started: now() - STALE_SECS - 1, ..s.clone() };
        assert!(!old.running(), "a power cut mid-update must not block updates forever");
        assert!(!State { status: "done".into(), ..s }.running());
    }

    #[test]
    fn log_lines_mentioning_a_password_are_hidden() {
        let p = crate::testtmp::dir("update-log");
        fs::write(&p, "step 1\nSetup hotspot password: secret123\nstep 2\n").unwrap();
        let t = tail(p.to_str().unwrap(), 10);
        assert_eq!(t, vec!["step 1", "(line hidden: mentions a password)", "step 2"]);
        let _ = fs::remove_file(p);
    }

    /// Re-audit: an upgrade of the .deb or the .rpm keeps the same rule for
    /// the update keys as the installer: exactly the shipped keys, and nothing
    /// removed when the package ships none. The scriptlets run under `sh`, with
    /// their paths moved into a test folder.
    #[cfg(unix)]
    #[test]
    fn a_package_upgrade_keeps_only_the_shipped_update_keys() {
        let repo = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let read = |p: &str| fs::read_to_string(repo.join(p)).unwrap();
        let spec = read("packaging/rpm/tapkvm-server.spec.in");
        let post = spec.split("\n%post\n").nth(1).unwrap().split("\n%preun\n").next().unwrap().to_string();
        for (what, script, args) in
            [("deb", read("packaging/deb/tapkvm-server/postinst"), &["configure", "1.1.6"][..]), ("rpm", post, &["2"][..])]
        {
            let d = crate::testtmp::dir(&format!("update-keys-{what}"));
            let _ = fs::remove_dir_all(&d);
            let (share, keys) = (d.join("usr/share/tapkvm"), d.join("etc/tapkvm/update-keys"));
            fs::create_dir_all(share.join("deploy/update-keys")).unwrap();
            fs::create_dir_all(share.join("scripts/install")).unwrap();
            fs::create_dir_all(&keys).unwrap();
            for e in fs::read_dir(repo.join("scripts/install")).unwrap().flatten() {
                fs::copy(e.path(), share.join("scripts/install").join(e.file_name())).unwrap();
            }
            fs::write(d.join("etc/tapkvm/config.toml"), "").unwrap();
            for (k, v) in [("new.pub", "aa\n"), ("kept.pub", "bb\n")] {
                fs::write(share.join("deploy/update-keys").join(k), v).unwrap();
            }
            fs::write(keys.join("kept.pub"), "old\n").unwrap();
            fs::write(keys.join("retired.pub"), "cc\n").unwrap();
            let root = d.to_string_lossy();
            let moved = script
                .replace("/etc/", &format!("{root}/etc/"))
                .replace("/usr/share/", &format!("{root}/usr/share/"))
                .replace("/run/systemd/", &format!("{root}/run/systemd/"));
            fs::write(d.join("script"), moved).unwrap();
            let run = || {
                let o = std::process::Command::new("sh").arg(d.join("script")).args(args).output().unwrap();
                assert!(o.status.success(), "{what}: {}", String::from_utf8_lossy(&o.stderr));
                let mut n: Vec<String> =
                    fs::read_dir(&keys).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
                n.sort();
                n
            };
            assert_eq!(run(), ["kept.pub", "new.pub"], "{what}");
            assert_eq!(fs::read_to_string(keys.join("kept.pub")).unwrap(), "bb\n", "{what}");
            fs::remove_dir_all(share.join("deploy/update-keys")).unwrap();
            assert_eq!(run(), ["kept.pub", "new.pub"], "{what}: no key shipped, nothing removed");
            let _ = fs::remove_dir_all(&d);
        }
    }

    /// 1.2.0 audit: the installer leaves exactly the update keys the release
    /// ships. A key a release no longer ships (a retired or leaked key) is
    /// removed; a release folder without keys removes nothing.
    #[cfg(unix)]
    #[test]
    fn the_installer_keeps_only_the_shipped_update_keys() {
        let d = crate::testtmp::dir("update-keys-sync");
        let _ = fs::remove_dir_all(&d);
        let (src, dest, empty) = (d.join("src"), d.join("dest"), d.join("empty"));
        for p in [&src, &dest, &empty] {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(src.join("new.pub"), "aa\n").unwrap();
        fs::write(src.join("kept.pub"), "bb\n").unwrap();
        fs::write(dest.join("kept.pub"), "old\n").unwrap();
        fs::write(dest.join("retired.pub"), "cc\n").unwrap();
        fs::write(dest.join("notes.txt"), "x\n").unwrap();
        let repo = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let run = |from: &Path| {
            let st = std::process::Command::new("bash")
                .env("REPO", repo)
                .args(["-c", "source \"$REPO/scripts/install/lib.sh\"; install_update_keys \"$1\" \"$2\"", "-"])
                .arg(from)
                .arg(&dest)
                .output()
                .unwrap();
            assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        };
        run(&src);
        let mut names: Vec<String> = fs::read_dir(&dest).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["kept.pub", "new.pub"]);
        assert_eq!(fs::read_to_string(dest.join("kept.pub")).unwrap(), "bb\n");
        // No keys shipped (a broken copy): the keys stay, so updates still work.
        run(&empty);
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 2);
        let _ = fs::remove_dir_all(&d);
    }
}
