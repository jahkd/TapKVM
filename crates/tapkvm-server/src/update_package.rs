//! The package record after an update package (D224). Root only.
//!
//! On a device installed from a `.deb` or `.rpm`, an update package replaces the program,
//! and the package manager does not know it. So after each update and each way back, the
//! same job gets the `.deb` or `.rpm` of the version that now runs, checks it, and installs
//! it with apt or dnf. Then the record, the files in `/usr` and the program are one version.
//!
//! 1. The version comes from the installed program, never from the network.
//! 2. `SHA256SUMS` of that release must have a signature of a key in `/etc/tapkvm/update-keys`,
//!    and the package must have its checksum. Its name, version and architecture inside must
//!    be right too.
//! 3. The package manager installs it. A hold of the administrator stays.
//! 4. `/usr/local/bin/tapkvm-server` is a link to the program of the package again.
//!
//! TapKVM runs during all of this. If GitHub cannot be reached, the update still counts, and
//! the job *Look for updates on GitHub* tries again. Pacman has no package of TapKVM.

use crate::netd_tools::host;
use crate::update::{base, channel, now, run_sync, sys_path, trusted_keys, update_job};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const NAME: &str = "tapkvm-server";
/// The program that the services and the command line use.
const PROGRAM: &str = "/usr/local/bin/tapkvm-server";
/// The program of the package.
const PACKAGED: &str = "/usr/bin/tapkvm-server";
const SUMS: &str = "SHA256SUMS";
const SIG: &str = "SHA256SUMS.sig";
const MAX_SUMS: u64 = 1 << 20;
const DOWNLOAD_SECS: u32 = 1800;

/// What the package manager has on record.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// "deb" or "rpm".
    pub kind: &'static str,
    /// SemVer: `1.7.0~rc.1` of a .deb is `1.7.0-rc.1`.
    pub version: String,
    pub arch: String,
    /// False: an installation stopped in the middle.
    pub complete: bool,
    /// The administrator told apt to keep the installed version.
    pub held: bool,
}

/// The end of the last run.
#[derive(Serialize, Deserialize, Default, Debug)]
struct Last {
    /// running, done or failed
    status: String,
    #[serde(default)]
    message: String,
    at: u64,
}

fn last_path() -> PathBuf {
    base().join("package-record.json")
}

fn last() -> Option<Last> {
    serde_json::from_slice(&fs::read(last_path()).ok()?).ok()
}

fn note(status: &str, message: &str) {
    let l = Last { status: status.into(), message: message.into(), at: now() };
    let tmp = last_path().with_extension("tmp");
    if let Err(e) = fs::write(&tmp, serde_json::to_vec(&l).unwrap_or_default()).and_then(|()| fs::rename(&tmp, last_path())) {
        tracing::warn!("the state of the package record could not be written: {e}");
    }
}

pub fn record() -> Option<Record> {
    match channel() {
        "deb" => {
            let format = "--showformat=${db:Status-Want} ${db:Status-Status} ${Version} ${Architecture}";
            let (_, out) = run_sync("dpkg-query", &["-W", format, NAME]).filter(|r| r.0)?;
            let [want, state, version, arch] = out.split_whitespace().collect::<Vec<_>>()[..] else { return None };
            Some(Record {
                kind: "deb",
                version: version.replace('~', "-"),
                arch: arch.into(),
                complete: state == "installed",
                held: want == "hold",
            })
        }
        "rpm" => {
            let (_, out) = run_sync("rpm", &["-q", "--qf", "%{VERSION} %{RELEASE} %{ARCH}\n", NAME]).filter(|r| r.0)?;
            // After an installation that stopped, the old and the new one are both there.
            let [version, release, arch] = out.lines().next_back()?.split_whitespace().collect::<Vec<_>>()[..] else { return None };
            // `0.rc.1` is the release number of 1.7.0-rc.1 (scripts/package.sh).
            let version = release.strip_prefix("0.").map_or(version.to_string(), |pre| format!("{version}-{pre}"));
            Some(Record { kind: "rpm", version, arch: arch.into(), complete: out.lines().count() == 1, held: false })
        }
        _ => None,
    }
}

fn version_of(program: &str) -> Option<String> {
    let (ok, out) = run_sync(program, &["--version"])?;
    out.trim().strip_prefix("tapkvm-server ").filter(|_| ok).map(String::from)
}

/// Does a run of this module work now?
pub fn running() -> bool {
    last().is_some_and(|l| l.status == "running") && update_job() == Some(true)
}

/// For the page and `admin update status`. Null on a device without a package of TapKVM.
pub fn status(running_version: &str) -> Value {
    let Some(r) = record() else { return Value::Null };
    let l = last().unwrap_or_default();
    let works = running();
    let note = match l.status.as_str() {
        "running" if !works => "the last try stopped before its end".to_string(),
        "failed" => l.message,
        _ => String::new(),
    };
    json!({
        "manager": if r.kind == "deb" { "apt" } else { "dnf" },
        "version": r.version,
        "in_step": r.complete && r.version == running_version,
        "held": r.held,
        "running": works,
        "note": note,
    })
}

/// The package of `version` in a release. `None`: a test version, which has no release.
fn file_name(r: &Record, version: &str) -> Option<String> {
    let mut parts = version.split('.');
    let digits = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let plain = digits(parts.next()) && digits(parts.next()) && digits(parts.next()) && parts.next().is_none();
    plain.then(|| match r.kind {
        "deb" => format!("{NAME}_{version}_{}.deb", r.arch),
        _ => format!("{NAME}-{version}-1.{}.rpm", r.arch),
    })
}

/// A folder that only root can open, and empty.
fn private_folder() -> Result<PathBuf> {
    let dir = base().join("package-record");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(base())?;
    fs::DirBuilder::new().mode(0o700).create(&dir).with_context(|| dir.display().to_string())?;
    Ok(dir)
}

/// The three files of the release `version`, from GitHub into `to`.
async fn download(repo: &str, version: &str, file: &str, to: &Path) -> Result<()> {
    ensure!(!repo.is_empty(), "no GitHub repository is set, so the package cannot be downloaded");
    ensure!(crate::update_github::valid_repo(repo), "the GitHub repository must look like owner/name");
    // A release of the server, or a joint one (D179).
    for tag in [format!("server-v{version}"), format!("v{version}")] {
        let url = |f: &str| format!("https://github.com/{repo}/releases/download/{tag}/{f}");
        if crate::update_github::curl_status(&url(SUMS), &to.join(SUMS), MAX_SUMS, 60).await? == 404 {
            continue;
        }
        crate::update_github::curl(&url(SUMS), &to.join(SUMS), MAX_SUMS, 60).await?;
        crate::update_github::curl(&url(SIG), &to.join(SIG), 4096, 60).await?;
        return crate::update_github::curl(&url(file), &to.join(file), tapkvm_pkg::MAX_TOTAL, DOWNLOAD_SECS).await;
    }
    bail!("GitHub has no release {version}")
}

/// The package file, checked, as a new file that only root can change.
fn checked(r: &Record, version: &str, file: &str, from: &Path, work: &Path) -> Result<String> {
    let read = |f: &str| fs::read(from.join(f)).with_context(|| format!("{f} cannot be read"));
    let bytes = read(file)?;
    tapkvm_pkg::release::verify_listed(&read(SUMS)?, &String::from_utf8_lossy(&read(SIG)?), &trusted_keys(), file, &bytes)
        .map_err(|e| anyhow::anyhow!(e))?;
    let path = work.join(format!("checked-{file}"));
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, &bytes))
        .with_context(|| format!("{} cannot be written", path.display()))?;
    let path = path.to_string_lossy().into_owned();
    let (inside, want) = if r.kind == "deb" {
        let format = "--showformat=${Package} ${Version} ${Architecture}";
        (run_sync("dpkg-deb", &["-W", format, &path]), format!("{NAME} {version} {}", r.arch))
    } else {
        (run_sync("rpm", &["-qp", "--qf", "%{NAME} %{VERSION}-%{RELEASE} %{ARCH}", &path]), format!("{NAME} {version}-1 {}", r.arch))
    };
    let inside = inside.filter(|i| i.0).context("the package cannot be read")?.1;
    ensure!(inside.trim() == want, "the package is not {want}");
    Ok(path)
}

/// Run a program that changes packages, with no questions. What it says goes to the log.
fn change(program: &str, args: &[&str]) -> Result<()> {
    // needrestart would restart other services.
    let env = ["DEBIAN_FRONTEND=noninteractive", "APT_LISTCHANGES_FRONTEND=none", "NEEDRESTART_SUSPEND=1", "LC_ALL=C", program];
    let o = host::output_sync("env", &[&env[..], args].concat()).with_context(|| format!("{program} could not be started"))?;
    println!("{}{}", o.stdout, o.stderr);
    let lines = || o.stderr.lines().chain(o.stdout.lines()).map(str::trim).filter(|l| !l.is_empty());
    let why = lines().find(|l| l.starts_with("E: ") || l.to_lowercase().contains("error")).or_else(|| lines().next_back());
    ensure!(o.ok, "{program}: {}", why.unwrap_or("no reason given").chars().take(300).collect::<String>());
    Ok(())
}

fn install(r: &Record, version: &str, path: &str) -> Result<()> {
    let older = crate::update::version_key(version) < crate::update::version_key(&r.version);
    if r.kind == "deb" {
        if !r.complete {
            let _ = change("dpkg", &["--configure", "-a"]);
        }
        let mut args = vec!["install", "-y", "--no-remove", "--no-install-recommends", "-o", "DPkg::Lock::Timeout=900"];
        args.extend(["-o", "Dpkg::Options::=--force-confdef", "-o", "Dpkg::Options::=--force-confold"]);
        if older {
            args.push("--allow-downgrades");
        }
        if version == r.version {
            args.push("--reinstall");
        }
        args.push(path);
        return change("apt-get", &args);
    }
    if version == r.version || !r.complete {
        return change("rpm", &["-U", "--replacepkgs", "--oldpackage", path]);
    }
    let dnf = sys_path("/usr/bin/dnf").exists();
    // Without the internet, dnf stops when its lists of the repositories are old or missing.
    // The package is a file, so a repository that does not answer is no reason to stop.
    let offline = "--setopt=*.skip_if_unavailable=1";
    match (dnf, older) {
        (true, false) => change("dnf", &["-y", offline, "upgrade", path]),
        (true, true) => change("dnf", &["-y", offline, "downgrade", path]),
        (false, false) => change("yum", &["-y", offline, "localupdate", path]),
        (false, true) => change("yum", &["-y", offline, "downgrade", path]),
    }
}

/// The program that the services use is the one of the package again, thus the next upgrade
/// by the package manager has effect. Only when both are the same version.
fn relink(version: &str) -> Result<()> {
    let program = sys_path(PROGRAM);
    let copy = fs::symlink_metadata(&program).is_ok_and(|m| m.is_file());
    if !copy || version_of(PACKAGED).as_deref() != Some(version) {
        return Ok(());
    }
    // A new name that takes the place: there is a program at each moment.
    let new = sys_path("/usr/local/bin/.tapkvm-server.link");
    let _ = fs::remove_file(&new);
    std::os::unix::fs::symlink(PACKAGED, &new)?;
    fs::rename(&new, &program)?;
    Ok(())
}

async fn follow(repo: &str, from: Option<&Path>) -> Result<Option<(String, String)>> {
    let Some(r) = record() else { return Ok(None) };
    let version = version_of(PROGRAM).context("the installed program does not say its version")?;
    if r.complete && r.version == version {
        relink(&version)?;
        return Ok(None);
    }
    ensure!(!r.held, "apt keeps {NAME} {} because of a hold (apt-mark)", r.version);
    let file = file_name(&r, &version).with_context(|| format!("{version} is a test version without a package"))?;
    let work = private_folder()?;
    let done = async {
        if from.is_none() {
            download(repo, &version, &file, &work).await?;
        }
        let path = checked(&r, &version, &file, from.unwrap_or(&work), &work)?;
        install(&r, &version, &path)
    }
    .await;
    let _ = fs::remove_dir_all(&work);
    done?;
    let now = record().context("the package manager does not know TapKVM after the installation")?;
    ensure!(
        now.complete && now.version == version,
        "the package manager has {} on record after the installation of {version}",
        now.version
    );
    relink(&version)?;
    Ok(Some((r.version, version)))
}

/// Bring the package record to the version that is installed. `from`: a folder with the
/// files of the release, in place of GitHub. The old and the new version, or `None` when
/// there was nothing to do.
pub async fn sync(repo: &str, from: Option<&Path>) -> Result<Option<(String, String)>> {
    if record().is_none() {
        return Ok(None);
    }
    // What a run that was killed left must not stop this one.
    let _ = fs::remove_file(last_path());
    let r = match crate::netd_packages::claim_for_tapkvm_update() {
        Ok(_one) => {
            note("running", "");
            follow(repo, from).await
        }
        Err(e) => Err(e),
    };
    match &r {
        Ok(_) => note("done", ""),
        Err(e) => note("failed", &format!("{e:#}")),
    }
    r
}

/// Start [`sync`] in its own job, for the server's daily look at GitHub.
pub fn start() -> Result<Value> {
    ensure!(record().is_some(), "TapKVM is not installed from a package here");
    ensure!(!crate::update::busy() && update_job() != Some(true), "an update of TapKVM is running");
    let unit = format!("--unit=tapkvm-update-package-{}", now());
    let ok = run_sync("systemd-run", &[&unit, "--collect", "--quiet", PROGRAM, "admin", "update", "sync-package"]).is_some_and(|r| r.0);
    ensure!(ok, "the job could not be started (systemd-run)");
    Ok(json!({ "started": true }))
}

#[cfg(test)]
#[path = "tests/update_package.rs"]
mod tests;
