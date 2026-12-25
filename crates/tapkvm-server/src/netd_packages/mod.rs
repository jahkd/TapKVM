//! System updates as root (D197): may a run start now, start it, how it
//! stands, its log, and the rule that TapKVM does one package action at a time.
//!
//! ```text
//! /var/lib/tapkvm-updates/records/  0750, on the disk (never a RAM disk)
//!     state.json                    the run (system_updates::Run), written before each step
//!     run-<id>.log                  what the package manager printed, the newest KEEP_LOGS
//!     packages-before               the packages before the run, until its end is recorded
//!     apt-preferences               the admin's own, and "leave out TapKVM" for this run
//! /var/lib/tapkvm-updates/tmp/      TMPDIR of the run: /tmp and /var/tmp can be small RAM disks
//! ```
//!
//! The run is a systemd unit of its own ([`UNIT`], `run.rs`), as an update of
//! TapKVM is (`update.rs`): a restart of the helper or the server does not end
//! it. Nothing here stops it. Over a limit it is reported as still running.

mod run;
mod security;
#[cfg(test)]
mod tests;

pub use run::main;
pub use security::security_status;

use crate::netd_tools::host;
use crate::system_updates::{Log, Refusal, Run, RunStatus, Start, Status, Step};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// A fixed name: systemd itself refuses a second one.
pub const UNIT: &str = "tapkvm-system-updates";
pub const RECORDS: &str = "/var/lib/tapkvm-updates/records";
const TMP: &str = "/var/lib/tapkvm-updates/tmp";
const KEEP_LOGS: usize = 12;
/// The unit is there this long after the file at the latest: `systemd-run` has 60 s.
const STARTING_SECS: i64 = 90;
/// At most this many lines of a log in one answer.
const LOG_LINES: usize = 5000;
const MB: u64 = 1024 * 1024;

// ------------------------------------------------------------------ one at a time

/// The package work inside this helper, by the machine it works on (a test's folder).
static CLAIMS: Mutex<Vec<(PathBuf, String)>> = Mutex::new(vec![]);

/// Holds the right to use the package manager until it is dropped.
#[derive(Debug)]
pub struct Claim(PathBuf);

impl Drop for Claim {
    fn drop(&mut self) {
        CLAIMS.lock().unwrap_or_else(|e| e.into_inner()).retain(|(p, _)| p != &self.0);
    }
}

/// The machine of a claim. A test without a scripted one is a machine of its own.
fn machine() -> PathBuf {
    #[cfg(test)]
    if host::fake_path("/").is_none() {
        return format!("{:?}", std::thread::current().id()).into();
    }
    host::path("/")
}

fn claimed() -> Option<String> {
    let machine = machine();
    CLAIMS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(p, _)| *p == machine).map(|(_, w)| w.clone())
}

fn take_claim(what: &str) -> Result<Claim, Refusal> {
    let machine = machine();
    let mut v = CLAIMS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, other)) = v.iter().find(|(p, _)| *p == machine) {
        return Err(Refusal::new("package_work", format!("{other} is running. Try again when it ends")));
    }
    v.push((machine.clone(), what.to_string()));
    Ok(Claim(machine))
}

fn run_in_the_way() -> Option<Refusal> {
    running().then(|| Refusal::new("running", "the system updates are running. Try again when they end"))
}

fn update_in_the_way() -> Option<Refusal> {
    crate::update::busy().then(|| Refusal::new("tapkvm_update", "an update of TapKVM is running. Try again when it ends"))
}

/// Take the package manager for `what` ("a package check"), or say who has it.
pub fn claim(what: &str) -> Result<Claim, Refusal> {
    let c = take_claim(what)?;
    match run_in_the_way().or_else(update_in_the_way) {
        Some(r) => Err(r),
        None => Ok(c),
    }
}

/// [`claim`] for an installation: it waits for other short work and an update of
/// TapKVM, as it waited for apt's lock before, but not for a whole run of updates.
pub async fn claim_waiting(what: &str) -> anyhow::Result<Claim> {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(300);
    loop {
        match claim(what) {
            Ok(c) => return Ok(c),
            Err(r) if r.code != "running" && std::time::Instant::now() < end => tokio::time::sleep(std::time::Duration::from_secs(1)).await,
            Err(r) => anyhow::bail!(r.text),
        }
    }
}

/// For an update of TapKVM or the way back: its installer uses the package
/// manager too. Also right on the command line, where only the helper's marker
/// files show its work.
pub fn claim_for_tapkvm_update() -> anyhow::Result<Claim> {
    let c = take_claim("an update of TapKVM").map_err(|r| anyhow::anyhow!(r.text))?;
    if let Some(r) = run_in_the_way() {
        anyhow::bail!(r.text);
    }
    let installs = ["hardening", "updates_on", "firewall_install", "lynis_install"];
    if let Some(w) = crate::netd_compliance::work_now().iter().find(|w| installs.contains(&w.as_str())) {
        anyhow::bail!("an installation is running ({w}). Try again when it ends");
    }
    Ok(c)
}

/// What an automatic restart of the device waits for: work on packages or on
/// TapKVM's own files, which a restart would leave half done.
pub fn restart_blocked(data_dir: &Path) -> Option<String> {
    if running() {
        return Some("the system updates are running".into());
    }
    if crate::update::busy() {
        return Some("an update of TapKVM is running".into());
    }
    if crate::netd_admin::restore::running(data_dir) {
        return Some("a restore is running".into());
    }
    claimed().map(|w| format!("{w} is running"))
}

// ------------------------------------------------------------------ the state

fn state_file() -> PathBuf {
    host::path(RECORDS).join("state.json")
}

fn log_file(id: i64) -> PathBuf {
    host::path(RECORDS).join(format!("run-{id}.log"))
}

fn read_state() -> Option<Run> {
    serde_json::from_slice(&std::fs::read(state_file()).ok()?).ok()
}

fn write_state(r: &Run) -> std::io::Result<()> {
    write_record(&state_file(), &serde_json::to_vec(r)?)
}

/// Written aside, synced and renamed: after a power cut there is a whole file.
fn write_record(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = file.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o640).open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    std::fs::rename(&tmp, file)?;
    std::fs::File::open(host::path(RECORDS))?.sync_all()
}

fn boot_id() -> String {
    std::fs::read_to_string(host::path("/proc/sys/kernel/random/boot_id")).unwrap_or_default().trim().to_string()
}

/// Does the unit still work? Without an answer from systemd (it is being
/// updated itself, say) the run counts as working: nothing may start beside it.
fn unit_active() -> bool {
    let Some(o) = host::output_sync("systemctl", &["is-active", &format!("{UNIT}.service")]) else { return true };
    let said = format!("{}\n{}", o.stdout, o.stderr);
    !said.lines().any(|l| matches!(l.trim(), "inactive" | "failed" | "unknown"))
}

/// The last run as it really stands, and whether it works now.
fn current() -> (Option<Run>, bool) {
    let Some(r) = read_state() else { return (None, false) };
    if r.status != RunStatus::Running {
        return (Some(r), false);
    }
    // `start` writes the file first, and systemd has the unit a moment later.
    let starting = r.step == Step::Start && (0..STARTING_SECS).contains(&(crate::db::unix_now() - r.step_since));
    if r.boot_id == boot_id() && (starting || unit_active()) {
        return (Some(r), true);
    }
    // It can have ended between the two looks.
    let mut r = read_state().unwrap_or(r);
    if r.status == RunStatus::Running {
        r.status = RunStatus::Interrupted;
        r.message = format!("cut off while {} (a restart, or the power). The next run repairs it", r.step.text());
    }
    (Some(r), false)
}

/// Do the system updates run now?
pub fn running() -> bool {
    current().1
}

pub async fn status() -> Status {
    let (run, running) = current();
    let still_running = run.as_ref().filter(|_| running).and_then(|r| {
        let secs = crate::db::unix_now() - r.step_since;
        (secs > r.step.limit_secs()).then(|| format!("still running: {} for {} minutes. TapKVM does not stop it", r.step.text(), secs / 60))
    });
    Status { pm: host::package_manager().into(), unsupported: unsupported(), running, still_running, run }
}

/// The log of a run (`None`: the last one), without secrets.
pub fn log(id: Option<i64>) -> anyhow::Result<Log> {
    let runs = kept_logs();
    let id = id.or(runs.first().copied()).ok_or_else(|| anyhow::anyhow!("no system updates have run yet"))?;
    let text = std::fs::read(log_file(id)).map_err(|_| anyhow::anyhow!("the log of this run is not kept"))?;
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<&str> = text.lines().collect();
    let from = lines.len().saturating_sub(LOG_LINES);
    Ok(Log { id, lines: lines[from..].iter().map(|l| safe_line(l)).collect(), truncated: from > 0, runs })
}

/// A log line without a password, also in the address of a repository.
fn safe_line(l: &str) -> String {
    if l.to_ascii_lowercase().contains("password") {
        return "(line hidden: mentions a password)".into();
    }
    l.split(' ')
        .map(|w| match w.split_once("://").and_then(|(scheme, rest)| Some((scheme, rest.split('/').next()?.rfind('@')?, rest))) {
            Some((scheme, at, rest)) => format!("{scheme}://[hidden]{}", &rest[at..]),
            None => w.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The runs with a log, newest first.
fn kept_logs() -> Vec<i64> {
    let files = std::fs::read_dir(host::path(RECORDS)).into_iter().flatten().flatten();
    let mut v: Vec<i64> = files.filter_map(|e| e.file_name().to_str()?.strip_prefix("run-")?.strip_suffix(".log")?.parse().ok()).collect();
    v.sort_unstable_by(|a, b| b.cmp(a));
    v
}

// ------------------------------------------------------------------ may it start?

/// Why this system can never have the job.
fn unsupported() -> Option<String> {
    let pm = host::package_manager();
    let missing = |p: &str| !host::path(p).exists();
    if !matches!(pm, "apt" | "dnf" | "pacman") {
        return Some("this system has no package manager that TapKVM knows (apt, dnf or pacman)".into());
    }
    if !missing("/run/ostree-booted") {
        return Some("this system is updated as a whole image, not package by package".into());
    }
    if pm == "dnf" && missing("/usr/bin/dnf") {
        return Some("this system has yum only. System updates need dnf".into());
    }
    if missing("/usr/bin/systemd-run") {
        return Some("systemd is not the init system here".into());
    }
    None
}

/// Free space that a run needs before it starts, by folder. A folder can be on
/// its own partition: the kernels in `/boot`, a package cache on a RAM disk.
fn too_full() -> Option<Refusal> {
    let system = ["/", "/usr", "/var", "/var/cache/apt/archives", "/var/cache/dnf", "/var/cache/libdnf5", "/var/cache/pacman/pkg", "/opt"];
    let boot = ["/boot", "/boot/firmware", "/boot/efi"];
    // The EFI partition can be small, and holds only the boot loader.
    let need = |p: &str| if p == "/boot/efi" { 8 * MB } else { 64 * MB };
    system.iter().map(|p| (*p, 500 * MB)).chain(boot.iter().map(|p| (*p, need(p)))).find_map(|(p, need)| space_refusal(p, need))
}

fn space_refusal(p: &str, need: u64) -> Option<Refusal> {
    let free = host::path(p).exists().then(|| host::free_space(p)).flatten()?;
    (free < need).then(|| {
        Refusal::new("space", format!("only {} MB are free in {p}. System updates need {} MB there", free / MB, need.div_ceil(MB)))
    })
}

fn os_release(key: &str) -> Option<String> {
    let t = std::fs::read_to_string(host::path("/etc/os-release")).unwrap_or_default();
    let v = t.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='))?.trim_matches(['"', '\'']).to_string();
    (!v.is_empty()).then_some(v)
}

/// Would an upgrade go to another release of the distribution? On apt, a source
/// that names "stable" does so on the day of the next release; on dnf, a
/// release fixed by hand. Arch has no releases.
fn other_release(pm: &str) -> Option<Refusal> {
    let refuse = |found: &str, here: &str| {
        Some(Refusal::new(
            "release",
            format!("the package sources lead to another release of the system ({found}, this is {here}). Change the sources first"),
        ))
    };
    if pm == "dnf" {
        let major = |v: &str| v.trim().split('.').next().unwrap_or_default().to_string();
        let here = major(&os_release("VERSION_ID")?);
        let fixed =
            ["/etc/dnf/vars/releasever", "/etc/yum/vars/releasever"].iter().find_map(|p| std::fs::read_to_string(host::path(p)).ok())?;
        return if major(&fixed) == here { None } else { refuse(fixed.trim(), &here) };
    }
    if pm != "apt" {
        return None;
    }
    let here: Vec<String> = ["VERSION_CODENAME", "UBUNTU_CODENAME", "DEBIAN_CODENAME"].iter().filter_map(|k| os_release(k)).collect();
    let first = here.first()?;
    let rolling = os_release("PRETTY_NAME").is_some_and(|n| n.contains("/sid"));
    for e in std::fs::read_dir(host::path("/var/lib/apt/lists")).into_iter().flatten().flatten() {
        if !e.file_name().to_string_lossy().ends_with("Release") {
            continue;
        }
        let head = std::fs::read(e.path()).map(|b| String::from_utf8_lossy(&b[..b.len().min(4096)]).into_owned()).unwrap_or_default();
        let get = |k: &str| head.lines().find_map(|l| l.strip_prefix(k)).unwrap_or_default().trim().to_string();
        // Only the distribution itself: other repositories name theirs as they like.
        if !["Debian", "Ubuntu", "Raspbian", "Raspberry Pi Foundation"].contains(&get("Origin:").as_str()) {
            continue;
        }
        let codename = get("Codename:");
        let base = codename.split('-').next().unwrap_or_default();
        if !base.is_empty() && !here.iter().any(|h| h == base) && !(rolling && base == "sid") {
            return refuse(base, first);
        }
    }
    None
}

/// Is `path` locked by another program (the record locks of apt, dpkg and rpm)?
fn locked(path: &Path) -> bool {
    use std::os::fd::AsRawFd;
    let Ok(f) = std::fs::File::open(path) else { return false };
    // SAFETY: a zeroed flock is valid; the descriptor stays open during the call.
    unsafe {
        let mut l: libc::flock = std::mem::zeroed();
        l.l_type = libc::F_WRLCK as _;
        libc::fcntl(f.as_raw_fd(), libc::F_GETLK, &mut l) == 0 && l.l_type != libc::F_UNLCK as libc::c_short
    }
}

/// Does another program use the package manager now?
fn pm_busy(pm: &str) -> bool {
    let any = |files: &[&str]| files.iter().any(|p| locked(&host::path(p)));
    match pm {
        "apt" => any(&[
            "/var/lib/dpkg/lock-frontend",
            "/var/lib/dpkg/lock",
            "/var/lib/apt/lists/lock",
            "/var/cache/apt/archives/lock",
            // Held for its whole run; it gives the others back between packages.
            "/run/unattended-upgrades.lock",
        ]),
        "dnf" => {
            // rpm's lock is held only during a transaction: a running dnf counts too.
            any(&["/usr/lib/sysimage/rpm/.rpm.lock", "/var/lib/rpm/.rpm.lock"])
                || std::fs::read_dir(host::path("/proc")).into_iter().flatten().flatten().any(|e| {
                    let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
                    matches!(comm.trim(), "dnf" | "dnf5" | "dnf-3" | "yum" | "dnf-automatic")
                })
        }
        // A file that exists is the lock. An old one stays for a person to delete.
        _ => host::path("/var/lib/pacman/db.lck").exists(),
    }
}

/// What speaks against a run now, apart from other package work in this helper.
fn refusal(data_dir: &Path) -> Option<Refusal> {
    busy(data_dir).or_else(too_full).or_else(|| match host::package_manager() {
        // The lists on the disk can be older than the sources. The run reads
        // them again, and looks before it installs anything.
        "apt" => None,
        pm => other_release(pm),
    })
}

/// Work that runs now, or a system that can never have the job.
fn busy(data_dir: &Path) -> Option<Refusal> {
    let pm = host::package_manager();
    if let Some(why) = unsupported() {
        return Some(Refusal::new("unsupported", why));
    }
    if let Some(r) = run_in_the_way().or_else(update_in_the_way) {
        return Some(r);
    }
    if crate::netd_admin::restore::running(data_dir) {
        return Some(Refusal::new("restore", "a restore is running"));
    }
    if crate::netd_admin::making(data_dir) {
        return Some(Refusal::new("backup", "a backup is being made"));
    }
    if let Some(w) = crate::netd_compliance::work_now().first() {
        return Some(Refusal::new("helper_work", format!("the system helper is busy ({w})")));
    }
    if pm_busy(pm) {
        let old = if pm == "pacman" { " If none runs, delete /var/lib/pacman/db.lck by hand" } else { "" };
        return Some(Refusal::new("pm_busy", format!("another program uses the package manager.{old}")));
    }
    None
}

/// Could a run start now? Changes nothing.
pub async fn check(data_dir: &Path) -> Start {
    let busy = claimed().map(|w| Refusal::new("package_work", format!("{w} is running. Try again when it ends")));
    Start { id: None, refused: busy.or_else(|| refusal(data_dir)) }
}

/// Start a run as its own unit, or say why not.
pub async fn start(data_dir: &Path) -> anyhow::Result<Start> {
    // Held until the unit runs: nothing starts in between.
    let _claim = match take_claim("the start of the system updates") {
        Ok(c) => c,
        Err(r) => return Ok(Start { id: None, refused: Some(r) }),
    };
    // The files of a run that was cut off can be what fills the disk.
    if busy(data_dir).is_none() {
        empty_tmp();
    }
    if let Some(r) = refusal(data_dir) {
        return Ok(Start { id: None, refused: Some(r) });
    }
    let now = crate::db::unix_now();
    let mut r = Run {
        // Never the number of an earlier run, also after the clock went back.
        id: kept_logs().first().map_or(now, |last| now.max(last + 1)),
        step_since: now,
        pm: host::package_manager().into(),
        boot_id: boot_id(),
        ..Default::default()
    };
    folders()?;
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o640).open(log_file(r.id))?;
    for old in kept_logs().into_iter().skip(KEEP_LOGS) {
        let _ = std::fs::remove_file(log_file(old));
    }
    write_state(&r)?;
    let args = unit_args(&crate::netd_admin::bin_path());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Err(e) = host::run("systemd-run", &args, 60).await {
        r.status = RunStatus::Failed;
        r.finished = crate::db::unix_now();
        r.message = format!("the updates could not start: {e:#}");
        write_state(&r)?;
        anyhow::bail!(r.message);
    }
    Ok(Start { id: Some(r.id), refused: None })
}

fn folders() -> std::io::Result<()> {
    let mode = |p: &str, m: u32| {
        std::fs::create_dir_all(host::path(p))?;
        std::fs::set_permissions(host::path(p), std::fs::Permissions::from_mode(m))
    };
    mode("/var/lib/tapkvm-updates", 0o755)?;
    mode(RECORDS, 0o750)?;
    // As /tmp: package scripts also run as other users.
    mode(TMP, 0o1777)
}

/// Delete what is in [`TMP`]. An initramfs that was cut off leaves hundreds of MB
/// there, and nothing else cleans it. Only while no run works. Links are not followed.
fn empty_tmp() {
    for e in std::fs::read_dir(host::path(TMP)).into_iter().flatten().flatten() {
        let folder = e.file_type().is_ok_and(|t| t.is_dir());
        let _ = if folder { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
    }
}

/// The unit: quiet enough for the video, and nothing ends it. `KillMode=process`
/// leaves the package manager alone when the unit is stopped; the run then ends
/// after its step (`run.rs`). A shutdown waits for that, but 30 minutes at most,
/// as `reboot.target` of systemd does: a package script that hangs must not keep
/// a box without a screen from its restart. The next run repairs the packages.
fn unit_args(program: &str) -> Vec<String> {
    let mut a: Vec<String> = vec![format!("--unit={UNIT}"), "--collect".into(), "--quiet".into()];
    for p in [
        "Description=TapKVM: system updates",
        "Nice=15",
        "IOSchedulingClass=idle",
        "CPUWeight=20",
        "KillMode=process",
        "TimeoutStopSec=30min",
        "OOMScoreAdjust=-500",
        // At a shutdown it ends before the network and D-Bus do.
        "After=network.target dbus.socket",
    ] {
        a.push(format!("--property={p}"));
    }
    let more = [("LC_ALL", "C.UTF-8"), ("HOME", "/root"), ("TMPDIR", TMP)];
    for (k, v) in crate::netd_compliance::QUIET_PKG_ENV.iter().chain(&more) {
        a.push(format!("--setenv={k}={v}"));
    }
    a.push(program.into());
    a.push("system-updates-run".into());
    a
}
