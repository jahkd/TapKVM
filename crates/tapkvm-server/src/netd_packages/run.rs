//! The run itself (D197): `tapkvm-server system-updates-run`, started by the
//! root helper as its own systemd unit. Fixed steps and no input. No limit
//! kills a package manager: the run waits for each one to end.

use super::*;
use crate::system_updates::{Change, LOCK_SECS};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// TapKVM's own packages: only a signed update of TapKVM changes them (D89).
const OWN: &str = "tapkvm*";
/// Before the admin's own preferences, where the first match counts.
const OWN_PIN: &str = "Package: tapkvm tapkvm-*\nPin: release *\nPin-Priority: -1\n";
/// What stays free beside an upgrade.
const MARGIN: u64 = 200 * MB;

/// How long to wait for a lock, and how often to look.
#[derive(Clone, Copy)]
pub struct Waits {
    pub poll: Duration,
    pub lock: Duration,
}

/// Why the steps ended early.
enum End {
    Failed(String),
    Refused(String),
    Busy,
    Stopped,
}

type Step_<T> = Result<T, End>;

pub struct Runner {
    r: Run,
    waits: Waits,
    /// Set by systemd's stop: no other step starts.
    pub stop: Arc<AtomicBool>,
    /// The lists could not be read in full.
    lists_failed: bool,
}

/// The command. Root only, and only after a start by the helper.
pub async fn main() -> anyhow::Result<()> {
    let r = Runner::take(Waits { poll: Duration::from_secs(5), lock: Duration::from_secs(LOCK_SECS as u64) })?;
    let stop = r.stop.clone();
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::spawn(async move {
        term.recv().await;
        stop.store(true, Ordering::SeqCst);
    });
    let _awake = keep_awake();
    r.work().await;
    Ok(())
}

/// Ask systemd not to shut down or sleep meanwhile. Best effort: systemd-logind
/// can be missing. `cat` ends with this program, and the wish with it.
fn keep_awake() -> Option<tokio::process::Child> {
    tokio::process::Command::new("systemd-inhibit")
        .args(["--what=shutdown:sleep", "--mode=block", "--who=TapKVM", "--why=System updates are being installed", "cat"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()
}

impl Runner {
    /// The run that the helper prepared. Anything else is refused, so the
    /// command does nothing by hand and never runs twice.
    pub fn take(waits: Waits) -> anyhow::Result<Runner> {
        let r = read_state().filter(|r| r.status == RunStatus::Running && r.step == Step::Start);
        let r = r.ok_or_else(|| {
            anyhow::anyhow!("the root helper starts this command. Use the admin page, or: tapkvm-server admin updates run")
        })?;
        Ok(Runner { r, waits, stop: Default::default(), lists_failed: false })
    }

    pub async fn work(mut self) {
        let before = self.before().await;
        let end = self.steps().await;
        self.r.changes = match (before, self.installed().await) {
            (Some(b), Some(a)) => changes(&b, &a),
            _ => vec![],
        };
        let _ = std::fs::remove_file(before_file());
        empty_tmp();
        let none = self.r.changes.is_empty();
        let (status, message) = match end {
            Ok(()) if self.lists_failed && none => (RunStatus::Failed, "the package lists could not be read. Check the network".into()),
            Ok(()) => (RunStatus::Done, summary(&self.r.changes)),
            Err(End::Failed(e)) => (RunStatus::Failed, format!("failed while {}: {e}", self.r.step.text())),
            Err(End::Refused(e)) => (RunStatus::Refused, e),
            Err(End::Busy) => (RunStatus::Busy, "another program used the package manager the whole time".into()),
            Err(End::Stopped) => (RunStatus::Interrupted, format!("stopped while {}. The next run goes on", self.r.step.text())),
        };
        if status == RunStatus::Done {
            self.r.step = Step::Finish;
        }
        (self.r.status, self.r.message) = (status, message);
        self.r.restart = crate::kernels::restart_need();
        self.r.finished = crate::db::unix_now();
        self.say(&format!("== {}", self.r.message));
        self.save();
    }

    async fn steps(&mut self) -> Step_<()> {
        match self.r.pm.as_str() {
            "apt" => self.apt().await,
            "dnf" => self.dnf().await,
            _ => self.pacman().await,
        }
    }

    // -------------------------------------------------------------- apt

    async fn apt(&mut self) -> Step_<()> {
        let pins = host::path(RECORDS).join("apt-preferences");
        let own = std::fs::read_to_string(host::path("/etc/apt/preferences")).unwrap_or_default();
        std::fs::write(&pins, format!("{OWN_PIN}\n{own}")).map_err(|e| End::Failed(e.to_string()))?;
        let pins = format!("Dir::Etc::preferences={}", pins.display());
        let opts = [
            "-q",
            "-o",
            "DPkg::Lock::Timeout=900",
            "-o",
            "Dpkg::Options::=--force-confdef",
            "-o",
            "Dpkg::Options::=--force-confold",
            "-o",
            "Dpkg::Use-Pty=0",
            "-o",
            "Acquire::Retries=3",
            "-o",
            &pins,
        ];
        let with = |a: &[&'static str]| -> Vec<&str> { opts.iter().copied().chain(a.iter().copied()).collect() };

        // It fails when a package was unpacked before a dependency of its new
        // version. Then `apt-get -f install` brings the dependency.
        let configure = ["--force-confdef", "--force-confold", "--configure", "-a"];
        let configured = failure(self.command(Step::Repair, "dpkg", &configure).await)?;
        // Before the rest of the repair: old lists can name files that the
        // mirror no longer has, or another release. One bad source does not
        // stop the repair, only the updates after it.
        let lists = failure(self.command(Step::Lists, "apt-get", &with(&["update"])).await)?;
        if let Ok(out) = &lists
            && out.lines().any(|l| l.starts_with("W: Failed to fetch") || l.contains("index files failed to download"))
        {
            self.lists_failed = true;
            self.note("Some package lists could not be read. Their updates come with a later run.");
        }
        if let Some(r) = other_release("apt") {
            // While one source fails, apt keeps the lists of sources that are gone.
            let failed = lists.as_ref().err().map(|e| format!(". A source also failed, and apt then keeps old lists: {e}"));
            return Err(End::Refused(r.text + &failed.unwrap_or_default()));
        }
        self.apt_plan(&with(&["-s", "-f", "install"])).await?;
        self.command(Step::Repair, "apt-get", &with(&["-y", "-f", "install"])).await?;
        if configured.is_err() {
            self.command(Step::Repair, "dpkg", &configure).await?;
        }
        if let Err(e) = lists {
            self.step(Step::Lists);
            return Err(End::Failed(e));
        }
        self.apt_plan(&with(&["-s", "full-upgrade"])).await?;
        if let Some(size) = apt_sizes(&self.look("apt-get", &with(&["--assume-no", "full-upgrade"])).await) {
            let full = ["/", "/usr", "/var"].iter().find_map(|p| space_refusal(p, size + MARGIN));
            if let Some(r) = full {
                return Err(End::Refused(r.text));
            }
        }
        self.command(Step::Install, "apt-get", &with(&["-y", "full-upgrade"])).await?;

        let gone = apt_removed(&self.look("apt-get", &with(&["-s", "autoremove"])).await);
        if !gone.is_empty() && self.may_remove(&gone) {
            self.tidy(Step::Autoremove, "apt-get", &with(&["-y", "autoremove"])).await?;
        }
        self.tidy(Step::Clean, "apt-get", &with(&["clean"])).await
    }

    /// Refuse a plan of apt that removes what TapKVM needs, or touches TapKVM.
    async fn apt_plan(&mut self, simulate: &[&str]) -> Step_<()> {
        let plan = self.look("apt-get", simulate).await;
        let bad = needed_among(&apt_removed(&plan));
        if !bad.is_empty() {
            return Err(End::Refused(format!("the updates would remove packages that TapKVM needs: {}", bad.join(", "))));
        }
        let ours = plan.lines().filter_map(|l| l.strip_prefix("Inst ")?.split_whitespace().next()).find(|p| is_own(p));
        match ours {
            Some(p) => Err(End::Refused(format!("the updates would replace {p}. Only a signed update of TapKVM does that"))),
            None => Ok(()),
        }
    }

    // -------------------------------------------------------------- dnf

    async fn dnf(&mut self) -> Step_<()> {
        let leave = format!("--exclude={OWN}");
        self.command(Step::Lists, "dnf", &["-y", "--refresh", "makecache"]).await?;
        self.command(Step::Install, "dnf", &["-y", "upgrade", &leave]).await?;
        self.dnf_duplicates(&leave).await?;
        let gone = names(&self.look("dnf", &["-q", "repoquery", "--unneeded", "--qf", "%{name}\\n"]).await);
        if !gone.is_empty() && self.may_remove(&gone) {
            self.tidy(Step::Autoremove, "dnf", &["-y", "autoremove"]).await?;
        }
        self.tidy(Step::Clean, "dnf", &["-y", "clean", "packages"]).await
    }

    /// An interrupted transaction leaves the old and the new version of a
    /// package. The upgrade comes first: it completes the transaction. Before
    /// it, dnf 4 fails when the mirror has a still newer version, and dnf 5
    /// removes the programs that need the old version.
    async fn dnf_duplicates(&mut self, leave: &str) -> Step_<()> {
        let twice = names(&self.look("dnf", &["-q", "repoquery", "--duplicates", "--qf", "%{name}\\n"]).await);
        if twice.is_empty() {
            return Ok(());
        }
        let remove = ["remove", "--duplicates", "--noautoremove", leave];
        let with = |first: &'static str| -> Vec<&str> { std::iter::once(first).chain(remove).collect() };
        if self.look("dnf", &with("--assumeno")).await.contains("Removing dependent packages") {
            self.note(&format!("Two versions stay of: {}. Other packages still need the old one.", twice.join(", ")));
            return Ok(());
        }
        self.command(Step::Repair, "dnf", &with("-y")).await.map(drop)
    }

    // -------------------------------------------------------------- pacman

    /// Lists and upgrade in one command: Arch does not support new lists
    /// without the upgrade.
    async fn pacman(&mut self) -> Step_<()> {
        self.command(Step::Install, "pacman", &["-Syu", "--noconfirm", "--ignore", OWN]).await?;
        let orphans = names(&self.look("pacman", &["-Qdtq"]).await);
        if !orphans.is_empty() {
            let mut args = vec!["-Rs", "--print", "--print-format", "%n"];
            args.extend(orphans.iter().map(String::as_str));
            let gone = names(&self.look("pacman", &args).await);
            if !gone.is_empty() && self.may_remove(&gone) {
                let mut args = vec!["-Rs", "--noconfirm"];
                args.extend(orphans.iter().map(String::as_str));
                self.tidy(Step::Autoremove, "pacman", &args).await?;
            }
        }
        self.tidy(Step::Clean, "pacman", &["-Sc", "--noconfirm"]).await
    }

    // -------------------------------------------------------------- one command

    /// Run one command to its end. It waits for the lock before, and again if
    /// another program took it in between.
    async fn command(&mut self, step: Step, prog: &str, args: &[&str]) -> Step_<String> {
        let end = Instant::now() + self.waits.lock;
        loop {
            while pm_busy(&self.r.pm) {
                self.step(Step::Lock);
                if self.stop.load(Ordering::SeqCst) {
                    return Err(End::Stopped);
                }
                if Instant::now() >= end {
                    return Err(End::Busy);
                }
                tokio::time::sleep(self.waits.poll).await;
            }
            if self.stop.load(Ordering::SeqCst) {
                return Err(End::Stopped);
            }
            self.step(step);
            self.say(&format!("$ {prog} {}", args.join(" ")));
            let (ok, out) = host::run_logged(prog, args, &log_file(self.r.id)).await;
            if ok {
                return Ok(out);
            }
            if !lock_error(&out) {
                return Err(End::Failed(last_error(&out)));
            }
            self.step(Step::Lock);
            if Instant::now() >= end {
                return Err(End::Busy);
            }
            tokio::time::sleep(self.waits.poll).await;
        }
    }

    /// A step after the updates: its failure is a note, not a failed run.
    async fn tidy(&mut self, step: Step, prog: &str, args: &[&str]) -> Step_<()> {
        match self.command(step, prog, args).await {
            Err(End::Failed(e)) => self.note(&format!("Not finished: {}. {e}", step.text())),
            Err(End::Busy) => self.note(&format!("Left out: {}. Another program used the package manager.", step.text())),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
        Ok(())
    }

    /// Ask a program something that changes nothing: what it said, also when it failed.
    async fn look(&self, prog: &str, args: &[&str]) -> String {
        let o = host::output(prog, args, None).await.unwrap_or_default();
        format!("{}\n{}", o.stdout, o.stderr)
    }

    /// May these packages that nothing needs go? Not when TapKVM needs one: a
    /// package that came as a dependency can be one of ours too.
    fn may_remove(&mut self, gone: &[String]) -> bool {
        let bad = needed_among(gone);
        if !bad.is_empty() {
            self.note(&format!("No packages were removed: TapKVM needs {}.", bad.join(", ")));
        }
        bad.is_empty()
    }

    /// The packages before the updates. The file of a run that was cut off is
    /// still there: then its changes belong to this run, which completes it.
    async fn before(&self) -> Option<Versions> {
        let kept = versions(&std::fs::read_to_string(before_file()).unwrap_or_default());
        if !kept.is_empty() {
            return Some(kept);
        }
        let v = self.installed().await?;
        let text: String = v.iter().flat_map(|(n, all)| all.iter().map(move |v| format!("{n}\t{v}\n"))).collect();
        let _ = write_record(&before_file(), text.as_bytes());
        Some(v)
    }

    /// The installed packages and their versions.
    async fn installed(&self) -> Option<Versions> {
        let o = match self.r.pm.as_str() {
            "apt" => host::output("dpkg-query", &["-W", "-f=${db:Status-Abbrev}\\t${binary:Package}\\t${Version}\\n"], None).await,
            "dnf" => host::output("rpm", &["-qa", "--qf", "%{NAME}.%{ARCH}\\t%{EPOCHNUM}:%{VERSION}-%{RELEASE}\\n"], None).await,
            _ => host::output("pacman", &["-Q"], None).await,
        }?;
        if !o.ok {
            return None;
        }
        Some(match self.r.pm.as_str() {
            // "rc" and "un" are not installed.
            "apt" => versions(
                &o.stdout
                    .lines()
                    .filter_map(|l| {
                        let (state, rest) = l.split_once('\t')?;
                        (!matches!(state.as_bytes().get(1), Some(b'c' | b'n'))).then(|| format!("{rest}\n"))
                    })
                    .collect::<String>(),
            ),
            "dnf" => versions(&o.stdout.replace("\t0:", "\t")),
            _ => versions(&o.stdout.replace(' ', "\t")),
        })
    }

    // -------------------------------------------------------------- records

    fn step(&mut self, s: Step) {
        if self.r.step != s {
            (self.r.step, self.r.step_since) = (s, crate::db::unix_now());
            self.save();
        }
    }

    fn save(&self) {
        if let Err(e) = write_state(&self.r) {
            self.say(&format!("== the state could not be saved: {e}"));
        }
    }

    fn note(&mut self, n: &str) {
        self.say(&format!("== {n}"));
        self.r.notes.push(n.into());
    }

    fn say(&self, line: &str) {
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(log_file(self.r.id)) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// The reason of a failed command as a value, so the steps can go on.
/// Everything else that ends a run still does.
fn failure(r: Step_<String>) -> Step_<Result<String, String>> {
    match r {
        Ok(out) => Ok(Ok(out)),
        Err(End::Failed(e)) => Ok(Err(e)),
        Err(e) => Err(e),
    }
}

fn before_file() -> PathBuf {
    host::path(RECORDS).join("packages-before")
}

// ------------------------------------------------------------------ reading what they print

fn is_own(p: &str) -> bool {
    p == "tapkvm" || p.starts_with("tapkvm-")
}

/// The packages in `gone` that TapKVM needs here (`distros/*/packages`).
fn needed_among(gone: &[String]) -> Vec<String> {
    let need = crate::distro::packages(host::os_id());
    // "name:arch" (apt) is the same package.
    let plain = |p: &str| p.split(':').next().unwrap_or_default().to_string();
    gone.iter().filter(|p| is_own(p) || need.contains(&plain(p).as_str())).cloned().collect()
}

fn apt_removed(plan: &str) -> Vec<String> {
    let word = |l: &str| l.strip_prefix("Remv ").or(l.strip_prefix("Purg ")).and_then(|r| r.split_whitespace().next()).map(String::from);
    plan.lines().filter_map(word).collect()
}

/// Package names, one a line. dnf 4 prints the `\n` of the format as it is.
fn names(out: &str) -> Vec<String> {
    let mut v: Vec<String> =
        out.replace("\\n", "\n").lines().map(str::trim).filter(|n| crate::netd_compliance::valid_package(n)).map(String::from).collect();
    v.sort();
    v.dedup();
    v
}

/// Bytes that apt will download and then use in addition.
pub fn apt_sizes(out: &str) -> Option<u64> {
    let bytes = |s: &str| -> Option<u64> {
        let mut w = s.split([' ', '/']);
        let n: f64 = w.next()?.replace(',', "").parse().ok()?;
        let unit = match w.next()? {
            "B" => 1.0,
            "kB" => 1e3,
            "MB" => 1e6,
            "GB" => 1e9,
            _ => return None,
        };
        Some((n * unit) as u64)
    };
    let get = out.lines().find_map(|l| bytes(l.strip_prefix("Need to get ")?))?;
    let more = out.lines().filter(|l| l.contains("additional")).find_map(|l| bytes(l.strip_prefix("After this operation, ")?));
    Some(get + more.unwrap_or(0))
}

fn lock_error(out: &str) -> bool {
    ["Could not get lock", "is locked by another process", "Unable to acquire the dpkg", "unable to lock database", "Unable to lock"]
        .iter()
        .any(|t| out.contains(t))
}

/// The line that says what went wrong, for the history.
pub fn last_error(out: &str) -> String {
    let lines: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let error = |l: &&&str| ["E: ", "error: ", "Error: ", "dpkg: error "].iter().any(|p| l.starts_with(p));
    let l = lines.iter().rev().find(error).or(lines.last()).copied().unwrap_or("it gave no reason");
    safe_line(&l.chars().take(300).collect::<String>())
}

/// Package name to its versions (several for kernels).
type Versions = BTreeMap<String, Vec<String>>;

pub fn versions(text: &str) -> Versions {
    let mut m = Versions::new();
    for (n, v) in text.lines().filter_map(|l| l.split_once('\t')) {
        m.entry(n.trim().into()).or_default().push(v.trim().into());
    }
    m
}

pub fn changes(before: &Versions, after: &Versions) -> Vec<Change> {
    let mut all: Vec<&String> = before.keys().chain(after.keys()).collect();
    all.sort();
    all.dedup();
    let none = vec![];
    // The versions that one side has and the other does not.
    let only = |a: &Versions, b: &Versions, n: &String| {
        let (a, b) = (a.get(n).unwrap_or(&none), b.get(n).unwrap_or(&none));
        let v: Vec<&str> = a.iter().filter(|x| !b.contains(x)).map(String::as_str).collect();
        (!v.is_empty()).then(|| v.join(", "))
    };
    let one = |n: &String| {
        let (old, new) = (only(before, after, n), only(after, before, n));
        // The rest of an interrupted update went away: the newer version stays.
        let stays = || after.get(n).filter(|_| old.is_some()).map(|v| v.join(", "));
        Change { name: n.clone(), new: new.or_else(stays), old }
    };
    all.into_iter().map(one).filter(|c| c.old.is_some() || c.new.is_some()).collect()
}

fn summary(c: &[Change]) -> String {
    let count = |old: bool, new: bool| c.iter().filter(|c| c.old.is_some() == old && c.new.is_some() == new).count();
    let mut parts: Vec<String> = vec![];
    for (n, what) in [(count(true, true), "updated"), (count(false, true), "installed"), (count(true, false), "removed")] {
        if n > 0 {
            let word = if !parts.is_empty() {
                ""
            } else if n == 1 {
                " package"
            } else {
                " packages"
            };
            parts.push(format!("{n}{word} {what}"));
        }
    }
    if parts.is_empty() { "everything was up to date".into() } else { parts.join(", ") }
}
