//! The update of a client from a .deb or .rpm, by a small root service of the package (D198).
//!
//! A person's client can only ask: it opens and closes the pipe [`ASK`], which systemd
//! watches (`tapkvm-client-update.path`). Nothing is read from that pipe, and nothing else
//! comes from the person: no name, no version, no file. The service then gets the newest
//! release itself:
//!
//! 1. A child of the service that runs as `nobody` talks to GitHub. It gives back three
//!    blocks of bytes: the checksum list, its signature and the package.
//! 2. The service, as root, trusts none of them. A release key built into this program must
//!    have signed the list. The list must name a higher version of exactly the installed
//!    package, and the checksum must match ([`choose`]).
//! 3. Only then the package is written, into a folder that only root can open. The name,
//!    version and architecture inside it must be right too.
//! 4. The package manager of the system installs it, as an upgrade only, when it is free.
//!
//! What a person can see is [`STATE`]: at work, or the end of the last run.

use crate::update::{Version, is_newer};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The files that everybody can see (packaging/client/tapkvm-client-update.conf).
const PUBLIC: &str = "/run/tapkvm-client";
/// Opening and closing this pipe is the wish. A pipe keeps nothing that is written to it.
const ASK: &str = "ask";
const STATE: &str = "state";
/// Only root can open it. The scripts of the packages make it too.
const FOLDER: &str = "/var/lib/tapkvm-client-update";
/// In [`FOLDER`] while the package manager works: the name of the package file. A timer
/// starts the service for it when the computer starts, so an install that a power cut
/// stopped is finished.
const MARKER: &str = "installing";
const UNIT: &str = "tapkvm-client-update.path";

/// The account and group `nobody`, for the child that talks to the network.
const NOBODY: u32 = 65534;
/// The largest list, signature and package.
const LIMITS: [u64; 3] = [1 << 20, 4096, 128 << 20];
const FETCH: Duration = Duration::from_secs(30 * 60);
/// Another package manager can run: 60 tries, 15 s apart (15 minutes).
const TRIES: u32 = 60;
const GAP: Duration = Duration::from_secs(15);
/// The service stays this long after its work. So a person who asks all the time starts it
/// once a minute, and not until systemd gives up on the unit.
const LINGER: Duration = Duration::from_secs(60);

/// The package of this program, as the package manager has it.
#[derive(Debug, Clone, PartialEq)]
struct Package {
    /// "apt" or "dnf", as in `update::package_manager_of`.
    manager: &'static str,
    name: String,
    /// SemVer: `1.5.0~rc.1` of a .deb is `1.5.0-rc.1`.
    version: String,
    arch: String,
}

/// What a tool of the system said.
struct Ran {
    ok: bool,
    out: String,
    err: String,
}

/// The system, with stand-ins in the tests.
trait System {
    /// `Err`: the program cannot be started.
    fn run(&self, program: &str, args: &[&str]) -> Result<Ran>;
    fn has(&self, program: &str) -> bool;
    /// Does a program have the lock of rpm now?
    fn rpm_locked(&self) -> bool;
    /// The list, the signature and the package of the newest release. `None`: nothing newer.
    fn fetch(&self, p: &Package) -> Result<Option<[Vec<u8>; 3]>>;
    fn pause(&self, d: Duration);
}

/// The package manager works, or its result is not told yet: a stop of the service waits for
/// that ([`end_when_asked`]).
static INSTALLING: Mutex<bool> = Mutex::new(false);

/// The version in `file`, if it is a release (`x.y.z`) of exactly this package.
fn version_in<'a>(p: &Package, file: &'a str) -> Option<&'a str> {
    let (sep, end) = if p.manager == "apt" { ("_", format!("_{}.deb", p.arch)) } else { ("-", format!("-1.{}.rpm", p.arch)) };
    let v = file.strip_prefix(&p.name)?.strip_prefix(sep)?.strip_suffix(&end)?;
    (Version::parse(v).is_some() && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')).then_some(v)
}

/// The version and the file for `p` from a checksum list. Only a higher version: an old list
/// has a good signature too.
fn choose(p: &Package, sums: &[u8]) -> Result<(String, String)> {
    let list = tapkvm_pkg::release::parse_sums(std::str::from_utf8(sums).context("the checksum list is not text")?);
    let (version, file) = list
        .keys()
        .filter_map(|f| Some((version_in(p, f)?, f)))
        .max_by(|a, b| Version::parse(a.0).partial_cmp(&Version::parse(b.0)).unwrap_or(std::cmp::Ordering::Equal))
        .ok_or_else(|| anyhow!("the release has no file for {} ({})", p.name, p.arch))?;
    ensure!(is_newer(version, &p.version), "{} {} is installed, and the release has {version}", p.name, p.version);
    Ok((version.to_string(), file.clone()))
}

/// The installed package `name`. An error also when an install is not complete.
fn installed(sys: &dyn System, name: &str) -> Result<Package> {
    let ask = |program: &str, args: &[&str]| sys.run(program, args).ok().filter(|r| r.ok).map(|r| r.out);
    let deb = ask("dpkg-query", &["-W", "--showformat=${db:Status-Status} ${Version} ${Architecture}\n", name]);
    let deb = deb.filter(|o| !o.starts_with("not-installed") && !o.starts_with("config-files"));
    let (manager, out) = match deb {
        Some(o) => ("apt", o),
        None => {
            let o = ask("rpm", &["-q", "--qf", "%{VERSION} %{RELEASE} %{ARCH}\n", name]);
            ("dnf", o.ok_or_else(|| anyhow!("{name} is not installed as a package"))?)
        }
    };
    let words: Vec<&str> = out.split_whitespace().collect();
    let [a, b, arch] = words[..] else { bail!("more than one {name} is installed: repair this with the package manager") };
    let version = if manager == "apt" {
        ensure!(a == "installed", "the install of {name} is not complete ({a}): repair this with the package manager");
        b.replace('~', "-")
    } else {
        // `0.rc.1` is the release number of 1.5.0-rc.1 (scripts/package.sh).
        b.strip_prefix("0.").map_or(a.to_string(), |pre| format!("{a}-{pre}"))
    };
    Ok(Package { manager, name: name.into(), version, arch: arch.into() })
}

/// This account.
fn me() -> Result<u32> {
    Ok(std::fs::metadata("/proc/self")?.uid())
}

/// The folder of the service: made if it is not there, and only for this account.
fn private(folder: &Path) -> Result<()> {
    match std::fs::DirBuilder::new().mode(0o700).create(folder) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e).with_context(|| folder.display().to_string())?,
        _ => {}
    }
    let m = std::fs::symlink_metadata(folder)?;
    ensure!(m.is_dir() && m.uid() == me()? && m.mode() & 0o077 == 0, "{} is not a private folder of this service", folder.display());
    Ok(())
}

/// Write `file` whole to the disk. It must not be there before.
fn write_new(file: &Path, bytes: &[u8]) -> Result<()> {
    let r = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(file).and_then(|mut f| {
        std::io::Write::write_all(&mut f, bytes)?;
        f.sync_all()?;
        std::fs::File::open(file.parent().unwrap_or(file))?.sync_all()
    });
    r.with_context(|| format!("cannot write {}", file.display()))
}

/// The mark goes last: after a power cut, it says that there is something to repair.
fn empty(folder: &Path) {
    for e in std::fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| e.file_name() != MARKER) {
        let _ = std::fs::remove_file(e.path());
    }
    let _ = std::fs::remove_file(folder.join(MARKER));
}

/// What a tool says first about an error, in one short line.
fn reason(r: &Ran) -> String {
    let lines = || r.err.lines().chain(r.out.lines()).map(str::trim).filter(|l| !l.is_empty());
    let l = lines()
        .find(|l| l.starts_with("E: ") || l.starts_with("Error") || l.contains("error:") || l.contains("ailed"))
        .or_else(|| lines().next_back());
    l.unwrap_or("no reason given").chars().take(300).collect()
}

/// Does another package manager work now?
fn locked(r: &Ran) -> bool {
    let said = format!("{}\n{}", r.err, r.out).to_lowercase();
    ["could not get lock", "unable to lock", "unable to acquire", "another process", "transaction lock"].iter().any(|t| said.contains(t))
}

/// Is there a lock on the file with this inode in the text of /proc/locks?
fn lock_on(locks: &str, inode: u64) -> bool {
    let end = format!(":{inode}");
    locks.lines().any(|l| l.split_whitespace().any(|w| w.ends_with(&end) && w.matches(':').count() == 2))
}

/// Run a program that changes packages, when no other one works. `mark`: the file [`MARKER`]
/// and what goes in it, only while the program runs.
fn when_free(sys: &dyn System, program: &str, args: &[&str], mark: Option<(&Path, &str)>) -> Result<()> {
    for n in 0..=TRIES {
        *INSTALLING.lock().unwrap() = true;
        if let Some((marker, file)) = mark {
            write_new(marker, file.as_bytes())?;
        }
        // dnf 5 only says that the transaction failed.
        let before = sys.rpm_locked();
        let r = sys.run(program, args)?;
        if r.ok {
            return Ok(());
        }
        ensure!(before || locked(&r) || sys.rpm_locked(), "{program}: {}", reason(&r));
        if let Some((marker, _)) = mark {
            std::fs::remove_file(marker)?;
        }
        *INSTALLING.lock().unwrap() = false;
        if n < TRIES {
            sys.pause(GAP);
        }
    }
    bail!("the package manager is busy")
}

/// Is the package that was asked for in this file? Its name alone does not say that.
fn check_inside(sys: &dyn System, p: &Package, version: &str, file: &str) -> Result<()> {
    let (r, want) = if p.manager == "apt" {
        let r = sys.run("dpkg-deb", &["-W", "--showformat=${Package} ${Version} ${Architecture}", file])?;
        (r, format!("{} {version} {}", p.name, p.arch))
    } else {
        let r = sys.run("rpm", &["-qp", "--qf", "%{NAME} %{VERSION}-%{RELEASE} %{ARCH}", file])?;
        (r, format!("{} {version}-1 {}", p.name, p.arch))
    };
    ensure!(r.ok, "the package cannot be read: {}", reason(&r));
    ensure!(r.out.trim() == want, "inside the package is {:?}, not {want:?}", r.out.trim().chars().take(100).collect::<String>());
    Ok(())
}

fn install(sys: &dyn System, p: &Package, path: &Path, name: &str) -> Result<()> {
    let marker = path.with_file_name(MARKER);
    let (mark, file) = (Some((marker.as_path(), name)), &*path.to_string_lossy());
    if p.manager == "apt" {
        // Never a new package in place of this one, never another one removed. Without
        // --allow-change-held-packages, a hold of the admin stays.
        const ARGS: [&str; 9] = [
            "install",
            "-y",
            "--only-upgrade",
            "--no-remove",
            "--no-install-recommends",
            "-o",
            "Dpkg::Options::=--force-confdef",
            "-o",
            "Dpkg::Options::=--force-confold",
        ];
        return when_free(sys, "apt-get", &[&ARGS[..], &[file]].concat(), mark);
    }
    if sys.has("dnf") {
        when_free(sys, "dnf", &["-y", "upgrade", file], mark)
    } else {
        when_free(sys, "yum", &["-y", "localupdate", file], mark)
    }
}

/// The power went away during an install of `file`: finish it.
fn repair(sys: &dyn System, folder: &Path, name: &str, file: &str) -> Result<()> {
    let deb = file.ends_with(".deb");
    if deb {
        when_free(sys, "dpkg", &["--configure", "-a"], None)?;
    }
    if installed(sys, name).is_ok() {
        return Ok(());
    }
    // dpkg stopped while it wrote the files, or rpm before it erased the old entry: the same
    // package again puts both right. It was checked, and only root can change it.
    let path = folder.join(file);
    ensure!(!file.contains('/') && path.is_file(), "the package of the interrupted install is not there");
    let path = &*path.to_string_lossy();
    if deb {
        when_free(sys, "dpkg", &["-i", path], None)?;
    } else {
        when_free(sys, "rpm", &["-U", "--replacepkgs", path], None)?;
    }
    installed(sys, name).map(|_| ())
}

fn install_newest(sys: &dyn System, folder: &Path, name: &str, keys: &[Vec<u8>]) -> Result<Option<String>> {
    ensure!(!keys.is_empty(), "this build has no release keys to check a download with");
    let p = installed(sys, name)?;
    let Some([sums, sig, bytes]) = sys.fetch(&p)? else { return Ok(None) };
    let (version, file) = choose(&p, &sums)?;
    tapkvm_pkg::release::verify_listed(&sums, &String::from_utf8_lossy(&sig), keys, &file, &bytes).map_err(|e| anyhow!(e))?;
    let path = folder.join(&file);
    write_new(&path, &bytes)?;
    check_inside(sys, &p, &version, &path.to_string_lossy())?;
    install(sys, &p, &path, &file)?;
    let now = installed(sys, name)?;
    ensure!(now.version == version, "{name} is {} after the install of {version}", now.version);
    Ok(Some(version))
}

/// One run of the service: the new version, or `None` for nothing to do. After a power cut
/// it only repairs, because nobody asked.
fn update(sys: &dyn System, folder: &Path, name: &str, keys: &[Vec<u8>]) -> Result<Option<String>> {
    private(folder)?;
    let r = match std::fs::read(folder.join(MARKER)) {
        Ok(file) => repair(sys, folder, name, &String::from_utf8_lossy(&file)).map(|()| None),
        Err(_) => {
            empty(folder);
            install_newest(sys, folder, name, keys)
        }
    };
    empty(folder);
    r
}

/// The blocks that the child gives: each with its length before it. `None`: nothing newer.
fn read_files(from: &mut dyn Read) -> Result<Option<[Vec<u8>; 3]>> {
    let mut files = [vec![], vec![], vec![]];
    for (n, (file, max)) in files.iter_mut().zip(LIMITS).enumerate() {
        let mut len = [0; 4];
        from.read_exact(&mut len).context("the newest release could not be fetched")?;
        let len = u64::from(u32::from_be_bytes(len));
        if n == 0 && len == 0 {
            return Ok(None);
        }
        ensure!(len <= max, "a file of the release is too large");
        from.take(len).read_to_end(file)?;
        ensure!(file.len() as u64 == len, "the download was cut off");
    }
    Ok(Some(files))
}

/// The child, as `nobody`: get the files and write them to the output.
fn give(args: &[String]) -> Result<()> {
    let [manager, name, arch, version] = args else { bail!("only the update service starts this") };
    let manager = if manager == "apt" { "apt" } else { "dnf" };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let get = crate::github_update::package_files(manager, name, arch, version);
    let files = rt.block_on(async { tokio::time::timeout(FETCH, get).await }).context("the download took too long")??;
    let mut out = std::io::stdout().lock();
    for f in files.map_or(vec![vec![]], Vec::from) {
        std::io::Write::write_all(&mut out, &u32::try_from(f.len())?.to_be_bytes())?;
        std::io::Write::write_all(&mut out, &f)?;
    }
    Ok(std::io::Write::flush(&mut out)?)
}

/// The real system.
struct Real;

impl System for Real {
    fn run(&self, program: &str, args: &[&str]) -> Result<Ran> {
        let mut c = Command::new(program);
        c.args(args).current_dir("/").env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin").env("LC_ALL", "C");
        // No questions, no list of changes, and no restart of other services.
        c.env("DEBIAN_FRONTEND", "noninteractive").env("APT_LISTCHANGES_FRONTEND", "none").env("NEEDRESTART_SUSPEND", "1");
        let mut child =
            c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().with_context(|| program.to_string())?;
        let mut err = child.stderr.take().context("no error output")?;
        let said = std::thread::spawn(move || {
            let mut s = vec![];
            let _ = err.read_to_end(&mut s);
            s
        });
        let mut out = vec![];
        child.stdout.take().context("no output")?.read_to_end(&mut out)?;
        // No limit: a package manager is never stopped in the middle.
        let ok = child.wait()?.success();
        let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
        let r = Ran { ok, out: text(out), err: text(said.join().unwrap_or_default()) };
        println!("{program} {}\n{}{}", args.join(" "), r.out, r.err);
        Ok(r)
    }

    fn has(&self, program: &str) -> bool {
        Path::new("/usr/bin").join(program).exists()
    }

    fn rpm_locked(&self) -> bool {
        let locks = std::fs::read_to_string("/proc/locks").unwrap_or_default();
        let files = ["/usr/lib/sysimage/rpm/.rpm.lock", "/var/lib/rpm/.rpm.lock"];
        files.iter().filter_map(|f| std::fs::metadata(f).ok()).any(|m| lock_on(&locks, m.ino()))
    }

    fn fetch(&self, p: &Package) -> Result<Option<[Vec<u8>; 3]>> {
        let mut c = Command::new(crate::update::program_path()?);
        c.args(["package-update", "fetch", p.manager, &p.name, &p.arch, &p.version]);
        c.uid(NOBODY).gid(NOBODY).current_dir("/").env("HOME", "/").stdin(Stdio::null()).stdout(Stdio::piped());
        let mut child = c.spawn()?;
        let mut out = child.stdout.take().context("no output")?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(read_files(&mut out)));
        let files = rx.recv_timeout(FETCH + Duration::from_secs(60));
        // Nothing more is taken from it.
        let ended = crate::update::wait_for(&mut child, Duration::from_secs(5))?;
        let files = files.map_err(|_| anyhow!("the download took too long"))??;
        ensure!(ended.is_some_and(|s| s.success()), "the download did not end well");
        Ok(files)
    }

    fn pause(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// `tapkvm-client package-update`: what tapkvm-client-update.service starts.
pub fn run(args: &[String]) -> Result<()> {
    if args.first().is_some_and(|a| a == "fetch") {
        return give(&args[1..]);
    }
    ensure!(args.is_empty() && me()? == 0, "only the service tapkvm-client-update starts this");
    end_when_asked()?;
    let public = Path::new(PUBLIC);
    set_state(public, false, "")?;
    let r = update(
        &Real,
        Path::new(FOLDER),
        crate::github_update::package_name(crate::update::is_compat_build()),
        &crate::github_update::trusted(),
    );
    let text = match &r {
        Ok(Some(v)) => format!("version {v} is installed"),
        Ok(None) => "no newer version".into(),
        Err(e) => format!("{e:#}"),
    };
    println!("{text}");
    let told = set_state(public, true, &text);
    *INSTALLING.lock().unwrap() = false;
    told?;
    std::thread::sleep(LINGER);
    r.map(|_| ())
}

/// A stop of the service, or a shutdown, ends this program. During an install, at its end.
fn end_when_asked() -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let mut term = {
        let _in = rt.enter();
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?
    };
    std::thread::spawn(move || {
        rt.block_on(term.recv());
        loop {
            let installing = INSTALLING.lock().unwrap();
            if !*installing {
                std::process::exit(0);
            }
            drop(installing);
            std::thread::sleep(Duration::from_millis(200));
        }
    });
    Ok(())
}

/// Written beside and renamed, so a client never reads a part of it.
fn set_state(public: &Path, done: bool, text: &str) -> Result<()> {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    let new = public.join(".state");
    std::fs::write(&new, serde_json::to_vec(&State { at, done, text: text.into() })?)?;
    Ok(std::fs::rename(new, public.join(STATE))?)
}

fn state(public: &Path) -> Option<State> {
    serde_json::from_slice(&std::fs::read(public.join(STATE)).ok()?).ok()
}

/// Ask the service of the package for the newest version, and wait for it. The version that
/// is on the disk after that.
pub fn ask() -> Result<String, Refused> {
    let exe = crate::update::program_path().map_err(|e| Refused::NotThere(e.to_string()))?;
    let quiet = |c: &mut Command, limit: u64| {
        let mut child = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()?;
        crate::update::wait_for(&mut child, Duration::from_secs(limit)).ok()?
    };
    ask_in(
        Path::new(PUBLIC),
        &Wait {
            active: &|| quiet(Command::new("systemctl").args(["is-active", "--quiet", UNIT]), 10).is_some_and(|s| s.success()),
            on_disk: &|| {
                let out = Command::new(&exe).arg("--version").stdin(Stdio::null()).output().ok()?;
                Some(String::from_utf8_lossy(&out.stdout).split_whitespace().last()?.to_string())
            },
            running: crate::update::CURRENT_VERSION,
            start: Duration::from_secs(30),
            end: Duration::from_secs(60 * 60),
        },
    )
}

fn ask_in(public: &Path, w: &Wait) -> Result<String, Refused> {
    let not_there = |t: &str| Err(Refused::NotThere(t.to_string()));
    let newer = || (w.on_disk)().filter(|v| is_newer(v, w.running));
    // An admin or another person's client was first.
    if let Some(v) = newer() {
        return Ok(v);
    }
    let pipe = public.join(ASK);
    let is_pipe = std::fs::symlink_metadata(&pipe).is_ok_and(|m| std::os::unix::fs::FileTypeExt::is_fifo(&m.file_type()));
    if !is_pipe || !(w.active)() {
        return not_there("the update service is not there, or an administrator turned it off");
    }
    let before = state(public).map(|s| s.at);
    // For reading too: then the open does not wait for a reader.
    if let Err(e) = std::fs::OpenOptions::new().read(true).write(true).open(&pipe) {
        return not_there(&e.to_string());
    }
    let begin = Instant::now();
    let step = (w.start / 20).min(Duration::from_secs(1));
    loop {
        std::thread::sleep(step);
        match state(public).filter(|s| Some(s.at) != before) {
            Some(s) if s.done => return newer().map_or_else(|| not_there(&s.text), Ok),
            Some(_) if begin.elapsed() >= w.end => return Err(Refused::Busy),
            None if begin.elapsed() >= w.start => return not_there("the update service did not answer"),
            _ => {}
        }
    }
}

/// How long the client waits, and what it asks the system.
struct Wait<'a> {
    /// Does systemd watch the pipe? An admin can turn it off.
    active: &'a dyn Fn() -> bool,
    /// The version of the program on the disk now.
    on_disk: &'a dyn Fn() -> Option<String>,
    running: &'a str,
    start: Duration,
    end: Duration,
}

/// Why the service gave no newer version.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// No service, or it could not: the person gets the last step by hand.
    NotThere(String),
    /// It still works. A second install beside it would only wait for it.
    Busy,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct State {
    /// Milliseconds since 1970, only to see a new answer.
    at: u64,
    done: bool,
    text: String,
}

#[cfg(test)]
#[path = "tests/package_update.rs"]
mod tests;
