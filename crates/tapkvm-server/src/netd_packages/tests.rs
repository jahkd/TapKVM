//! The system updates (D197) against a scripted machine: no package manager
//! and no systemd runs here. `scripts/test-system-updates.sh` does the real one.

use super::run::{Runner, Waits};
use super::*;
use crate::netd_tools::host::script::{Script, get, machine, put};
use crate::netd_tools::host::{Fake, with};
use crate::system_updates::*;
use serde_json::json;
use std::path::Path;

const RECORDS: &str = "/var/lib/tapkvm-updates/records";

fn state(root: &Path) -> Run {
    serde_json::from_str(&get(root, &format!("{RECORDS}/state.json"))).unwrap_or_default()
}

fn put_state(root: &Path, r: &Run) {
    put(root, &format!("{RECORDS}/state.json"), &serde_json::to_string(r).unwrap());
}

fn running(id: i64, step: Step, since: i64) -> Run {
    Run { id, step, step_since: since, pm: "apt".into(), boot_id: "boot-1".into(), ..Default::default() }
}

/// The data folder of the server (only a name here).
fn data() -> &'static Path {
    Path::new("/var/lib/tapkvm")
}

fn now() -> i64 {
    crate::db::unix_now()
}

/// A Debian machine that is ready for a run.
fn ready(name: &str, s: Script) -> (Fake, std::sync::Arc<Script>, std::path::PathBuf) {
    let (fk, s, root) = machine(name, s);
    put(&root, "/proc/sys/kernel/random/boot_id", "boot-1\n");
    put(&root, "/etc/os-release", "ID=debian\nVERSION_ID=\"13\"\nVERSION_CODENAME=trixie\n");
    put(&root, "/usr/bin/systemd-run", "");
    (fk, s, root)
}

// ------------------------------------------------------------------ the start

#[tokio::test]
async fn a_run_is_its_own_quiet_unit_that_nothing_kills() {
    let root_in = std::sync::Arc::new(std::sync::Mutex::new(std::path::PathBuf::new()));
    let seen = root_in.clone();
    let s = Script::new().on_fn("systemd-run", move |_| {
        let r = state(&seen.lock().unwrap());
        assert_eq!((r.status, r.step), (RunStatus::Running, Step::Start), "on the disk before the unit starts");
        Ok(String::new())
    });
    let (fk, s, root) = ready("su-start", s);
    *root_in.lock().unwrap() = root.clone();
    let r = with(fk, start(data())).await.unwrap();
    assert_eq!(r.refused, None);
    let id = r.id.unwrap();
    let line = s.calls().into_iter().find(|c| c.starts_with("systemd-run")).unwrap();
    for p in [
        "--unit=tapkvm-system-updates",
        "--collect",
        "--property=Nice=15",
        "--property=IOSchedulingClass=idle",
        "--property=CPUWeight=20",
        "--property=KillMode=process",
        "--property=TimeoutStopSec=30min",
        "--setenv=DEBIAN_FRONTEND=noninteractive",
        "--setenv=APT_LISTBUGS_FRONTEND=none",
        "--setenv=NEEDRESTART_SUSPEND=1",
        "--setenv=TMPDIR=/var/lib/tapkvm-updates/tmp",
    ] {
        assert!(line.contains(p), "{p}: {line}");
    }
    assert!(!line.contains("RuntimeMaxSec"), "no time limit may end it: {line}");
    assert!(line.ends_with(" system-updates-run"), "a fixed command: {line}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &str| std::fs::metadata(root.join(p.trim_start_matches('/'))).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode(RECORDS), 0o750);
        assert_eq!(mode(&format!("{RECORDS}/state.json")), 0o640);
        assert_eq!(mode(&format!("{RECORDS}/run-{id}.log")), 0o640);
        assert_eq!(mode("/var/lib/tapkvm-updates/tmp"), 0o1777);
    }
}

#[tokio::test]
async fn a_unit_that_does_not_start_is_a_failed_run() {
    let (fk, _, root) = ready("su-nostart", Script::new().on("systemd-run", Err("Failed to start transient service")));
    let e = with(fk, start(data())).await.unwrap_err().to_string();
    assert!(e.contains("Failed to start transient service"), "{e}");
    assert_eq!(state(&root).status, RunStatus::Failed);
}

/// mkinitramfs and dracut unpack hundreds of MB there, and a power cut leaves them.
#[tokio::test]
async fn what_an_interrupted_run_left_in_its_temporary_folder_goes() {
    const LEFT: &str = "/var/lib/tapkvm-updates/tmp/mkinitramfs_x/usr/lib/big.ko";
    let fill = |root: &Path| {
        put(root, LEFT, "x");
        put(root, "/var/lib/tapkvm-updates/tmp/file", "x");
        put(root, "/srv/keep", "x");
        std::os::unix::fs::symlink(root.join("srv"), root.join("var/lib/tapkvm-updates/tmp/link")).unwrap();
    };
    let left = |root: &Path| std::fs::read_dir(root.join("var/lib/tapkvm-updates/tmp")).unwrap().count();
    let (fk, _, root) = ready("su-tmp", Script::new().on("systemd-run", Ok("")));
    fill(&root);
    assert_eq!(with(fk, start(data())).await.unwrap().refused, None);
    assert_eq!((left(&root), get(&root, "/srv/keep").as_str()), (0, "x"), "a link is not followed");
    // Before the free space is measured: they can be the reason that it is too little.
    let (fk, s, root) = ready("su-tmp-full", Script::new());
    fill(&root);
    put(&root, "/.free", "/ 209715200\n");
    refused(&fk, &s, &root, "space").await;
    assert_eq!(left(&root), 0);
    // A run that works uses the folder.
    let (fk, s, root) = ready("su-tmp-run", Script::new().on("systemctl is-active", Ok("active\n")));
    fill(&root);
    put_state(&root, &running(5, Step::Install, now()));
    refused(&fk, &s, &root, "running").await;
    assert_eq!(left(&root), 3);
    // And a run leaves nothing behind.
    let (fk, _, root) = ready("run-tmp", apt_answers("", ""));
    fill(&root);
    assert_eq!(work(&fk, &root, "apt").await.status, RunStatus::Done);
    assert_eq!((left(&root), get(&root, "/srv/keep").as_str()), (0, "x"));
}

/// A shutdown ends a step that takes longer. The question says so.
#[test]
fn the_question_names_how_long_a_restart_waits() {
    let r = crate::risk::ALL.iter().find(|r| r.code == crate::risk::REBOOT_UPDATES).unwrap();
    assert!(unit_args("x").contains(&"--property=TimeoutStopSec=30min".to_string()));
    assert!(r.reason.contains("30 minutes"), "{}", r.reason);
}

/// `start` is refused with `code`, and that is not a run: nothing is written or started.
async fn refused(fk: &Fake, s: &Script, root: &Path, code: &str) -> String {
    let before = get(root, &format!("{RECORDS}/state.json"));
    let r = with(fk.clone(), start(data())).await.unwrap();
    let why = r.refused.unwrap_or_else(|| panic!("{code}: it started"));
    assert_eq!(why.code, code, "{}", why.text);
    assert_eq!(r.id, None);
    assert_eq!(with(fk.clone(), check(data())).await.refused.map(|r| r.code).as_deref(), Some(code), "the check says the same");
    assert_eq!(get(root, &format!("{RECORDS}/state.json")), before, "{code}: not a run");
    assert!(!s.ran("systemd-run"), "{code}: nothing started");
    why.text
}

#[tokio::test]
async fn too_little_space_is_refused_and_named() {
    let (fk, s, root) = ready("su-space", Script::new().on("systemd-run", Ok("")));
    put(&root, "/.free", "/ 209715200\n");
    let t = refused(&fk, &s, &root, "space").await;
    assert!(t.contains("200 MB") && t.contains("500 MB"), "{t}");
    // The kernel's own partition of a Raspberry Pi.
    put(&root, "/.free", "/boot/firmware 20971520\n");
    std::fs::create_dir_all(root.join("boot/firmware")).unwrap();
    assert!(refused(&fk, &s, &root, "space").await.contains("/boot/firmware"));
    // A package cache on its own small disk.
    put(&root, "/.free", "/var/cache/apt/archives 1000000\n");
    std::fs::create_dir_all(root.join("var/cache/apt/archives")).unwrap();
    assert!(refused(&fk, &s, &root, "space").await.contains("/var/cache/apt/archives"));
}

/// A lock as another program holds it (an open-file lock: this process may hold it too).
#[cfg(target_os = "linux")]
fn lock(root: &Path, p: &str) -> std::fs::File {
    put(root, p, "");
    let f = std::fs::OpenOptions::new().write(true).open(root.join(p.trim_start_matches('/'))).unwrap();
    set_lock(&f, libc::F_WRLCK);
    f
}

/// To close the file is not enough: a program that another test starts at this moment has a
/// copy of it for an instant, and so the lock.
#[cfg(target_os = "linux")]
fn set_lock(f: &std::fs::File, kind: libc::c_int) {
    use std::os::fd::AsRawFd;
    // SAFETY: a zeroed flock is valid, and the descriptor is open.
    let r = unsafe {
        let mut l: libc::flock = std::mem::zeroed();
        l.l_type = kind as _;
        libc::fcntl(f.as_raw_fd(), libc::F_OFD_SETLK, &l)
    };
    assert_eq!(r, 0, "{}", std::io::Error::last_os_error());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_busy_package_manager_is_refused() {
    for (pm, p) in [
        ("apt", "/var/lib/dpkg/lock-frontend"),
        ("apt", "/var/lib/apt/lists/lock"),
        ("apt", "/run/unattended-upgrades.lock"),
        ("dnf", "/usr/lib/sysimage/rpm/.rpm.lock"),
    ] {
        let (mut fk, s, root) = ready("su-lock", Script::new().on("systemd-run", Ok("")));
        fk.pm = pm;
        put(&root, "/usr/bin/dnf", "");
        let held = lock(&root, p);
        refused(&fk, &s, &root, "pm_busy").await;
        set_lock(&held, libc::F_UNLCK);
        assert_eq!(with(fk, check(data())).await.refused, None, "{p}: free again");
    }
    // dnf reads its lists without a lock that another program can see: its process counts.
    let (mut fk, s, root) = ready("su-lock-dnf", Script::new().on("systemd-run", Ok("")));
    fk.pm = "dnf";
    put(&root, "/usr/bin/dnf", "");
    put(&root, "/proc/4242/comm", "dnf5\n");
    refused(&fk, &s, &root, "pm_busy").await;
    // pacman's lock is a file. It is never deleted here.
    let (mut fk, s, root) = ready("su-lock-pac", Script::new().on("systemd-run", Ok("")));
    fk.pm = "pacman";
    put(&root, "/var/lib/pacman/db.lck", "");
    refused(&fk, &s, &root, "pm_busy").await;
    assert!(root.join("var/lib/pacman/db.lck").exists());
}

#[tokio::test]
async fn other_work_of_tapkvm_comes_first() {
    let s = || Script::new().on("systemd-run", Ok("")).on("systemctl is-active", Ok("active\n"));
    let (fk, s1, root) = ready("su-upd", s());
    let applying = json!({ "status": "applying", "from": "a", "to": "b", "started": now() });
    put(&root, "/opt/tapkvm/update-state.json", &applying.to_string());
    refused(&fk, &s1, &root, "tapkvm_update").await;

    let (fk, s1, root) = ready("su-fix", s());
    put(&root, "/run/tapkvm-netd/busy/hardening", "fail2ban_on");
    refused(&fk, &s1, &root, "helper_work").await;
    let (fk, s1, root) = ready("su-lynis", s());
    put(&root, "/run/tapkvm-netd/lynis.running", "1");
    refused(&fk, &s1, &root, "helper_work").await;

    let d = crate::testtmp::dir("su-restore");
    let (fk, _, _) = ready("su-restoring", s());
    let held = crate::netd_admin::restore::claim(&d).unwrap();
    assert_eq!(with(fk.clone(), start(&d)).await.unwrap().refused.map(|r| r.code).as_deref(), Some("restore"));
    drop(held);
    let held = crate::netd_admin::Making::new(&d);
    assert_eq!(with(fk.clone(), start(&d)).await.unwrap().refused.map(|r| r.code).as_deref(), Some("backup"));
    drop(held);
    assert_eq!(with(fk, check(&d)).await.refused, None);

    let (fk, s1, root) = ready("su-twice", s());
    put_state(&root, &running(5, Step::Install, now()));
    refused(&fk, &s1, &root, "running").await;

    let (fk, s1, root) = ready("su-claimed", s());
    let held = with(fk.clone(), async { claim("a package check").unwrap() }).await;
    assert!(refused(&fk, &s1, &root, "package_work").await.contains("a package check"));
    drop(held);
    assert_eq!(with(fk, start(data())).await.unwrap().refused, None);
}

#[tokio::test]
async fn a_system_without_a_way_to_update_says_so() {
    let (mut fk, s, root) = ready("su-nopm", Script::new());
    fk.pm = "";
    assert!(refused(&fk, &s, &root, "unsupported").await.contains("package manager"));
    assert!(with(fk, status()).await.unsupported.is_some());
    let (mut fk, s, root) = ready("su-ostree", Script::new());
    fk.pm = "dnf";
    put(&root, "/usr/bin/dnf", "");
    put(&root, "/run/ostree-booted", "");
    assert!(refused(&fk, &s, &root, "unsupported").await.contains("image"));
    let (fk, _, _) = ready("su-ok", Script::new());
    assert_eq!(with(fk, status()).await, Status { pm: "apt".into(), ..Default::default() });
}

/// A source that names "stable" follows Debian to its next release.
#[tokio::test]
async fn updates_never_change_the_distribution_release() {
    let (fk, _, root) = ready("su-release", Script::new().on("systemd-run", Ok("")));
    let rel = |f: &str, origin: &str, codename: &str| {
        put(&root, &format!("/var/lib/apt/lists/{f}"), &format!("Origin: {origin}\nSuite: x\nCodename: {codename}\n"))
    };
    rel("deb.debian.org_debian_dists_trixie_InRelease", "Debian", "trixie");
    rel("security.debian.org_dists_trixie-security_InRelease", "Debian", "trixie-security");
    rel("archive.raspberrypi.com_debian_dists_trixie_InRelease", "Raspberry Pi Foundation", "trixie");
    // Other people's repositories name their releases as they like.
    rel("download.example.com_dists_stable_InRelease", "Example", "stable");
    assert_eq!(with(fk.clone(), check(data())).await.refused, None);
    // The old lists do not stop a start: only the run reads the sources again.
    rel("deb.debian.org_debian_dists_stable_InRelease", "Debian", "forky");
    assert_eq!(with(fk, check(data())).await.refused, None);
    let real = |s: &Script, what: &str| s.calls().iter().any(|c| c.contains(what) && !c.contains(" -s ") && !c.contains("--assume-no"));

    const STABLE: &str = "/var/lib/apt/lists/deb.debian.org_debian_dists_stable_InRelease";
    let forky = "Origin: Debian\nCodename: forky\n";
    let (fk, s1, root) = ready("run-release", apt_answers("", ""));
    put(&root, STABLE, forky);
    let r = work(&fk, &root, "apt").await;
    assert_eq!(r.status, RunStatus::Refused, "{r:?}");
    assert!(r.message.contains("forky") && r.message.contains("trixie"), "{}", r.message);
    assert!(!real(&s1, " install") && !real(&s1, "full-upgrade"), "nothing comes from there, also no repair: {:?}", s1.calls());
    // The administrator corrected the sources: the run removes the old list.
    let at = std::sync::Arc::new(std::sync::Mutex::new(std::path::PathBuf::new()));
    let list = at.clone();
    let (fk, _, root) = ready(
        "run-release-ok",
        apt().on_fn("apt-get", move |a| {
            if a.contains(&"update") {
                let _ = std::fs::remove_file(list.lock().unwrap().join(STABLE.trim_start_matches('/')));
            }
            Ok(String::new())
        }),
    );
    *at.lock().unwrap() = root.clone();
    put(&root, STABLE, forky);
    let r = work(&fk, &root, "apt").await;
    assert_eq!(r.status, RunStatus::Done, "{r:?}");

    let (mut fk, s, root) = ready("su-releasever", Script::new());
    fk.pm = "dnf";
    put(&root, "/usr/bin/dnf", "");
    put(&root, "/etc/os-release", "ID=fedora\nVERSION_ID=44\n");
    put(&root, "/etc/dnf/vars/releasever", "44\n");
    assert_eq!(with(fk.clone(), check(data())).await.refused, None);
    put(&root, "/etc/dnf/vars/releasever", "45\n");
    refused(&fk, &s, &root, "release").await;
}

// ------------------------------------------------------------------ one at a time

#[tokio::test]
async fn nothing_else_touches_packages_or_restarts_during_a_run() {
    let s = Script::new().on("systemctl is-active", Ok("active\n")).on("apt-get", Ok("")).on("systemd-run", Ok(""));
    let (fk, s, root) = ready("su-one", s);
    put_state(&root, &running(5, Step::Install, now()));
    with(fk.clone(), async {
        let e = crate::netd_compliance::install_packages(&["nftables"]).await.unwrap_err().to_string();
        assert!(e.contains("system updates"), "{e}");
        assert!(crate::netd_compliance::remove_packages(&["nftables"]).await.is_err());
        let e = crate::update::rollback(Path::new("/db")).unwrap_err().to_string();
        assert!(e.contains("system updates"), "{e}");
        let e = crate::update::begin(Path::new("/x"), Path::new("/y"), Path::new("/db")).unwrap_err().to_string();
        assert!(e.contains("system updates"), "{e}");
        assert!(restart_blocked(data()).unwrap().contains("system updates"));
        assert!(crate::netd_compliance::work_now().contains(&"system_updates".to_string()), "the scheduled restart sees it");
    })
    .await;
    assert!(!s.ran("apt-get") && !s.ran("systemd-run"), "{:?}", s.calls());
    // After it, all of them may.
    let mut r = state(&root);
    r.status = RunStatus::Done;
    put_state(&root, &r);
    with(fk, async {
        assert!(crate::netd_compliance::install_packages(&["nftables"]).await.is_ok());
        assert_eq!(restart_blocked(data()), None);
    })
    .await;
}

// ------------------------------------------------------------------ the state

#[tokio::test]
async fn a_run_cut_off_by_a_restart_is_interrupted() {
    let (fk, _, root) = ready("su-cut", Script::new().on("systemctl is-active", Err("inactive")));
    put_state(&root, &Run { boot_id: "boot-0".into(), ..running(5, Step::Install, now() - 60) });
    let st = with(fk.clone(), status()).await;
    let r = st.run.unwrap();
    assert!(!st.running && r.status == RunStatus::Interrupted, "{r:?}");
    assert!(r.message.contains("installing the updates"), "{}", r.message);
    // The same start of the system, but the unit is gone.
    put_state(&root, &running(5, Step::Lists, now() - 60));
    assert_eq!(with(fk, status()).await.run.unwrap().status, RunStatus::Interrupted);
    // systemd does not answer (its own update): the run may still work.
    let (fk, _, root) = ready("su-mute", Script::new().on("systemctl is-active", Err("Failed to connect to bus")));
    put_state(&root, &running(5, Step::Install, now()));
    assert!(with(fk, status()).await.running);
}

/// The file says "running" before systemd has the unit.
#[tokio::test]
async fn a_look_while_the_unit_starts_sees_a_run() {
    let (fk, _, root) = ready("su-starting", Script::new().on("systemctl is-active", Err("inactive")));
    put_state(&root, &running(5, Step::Start, now()));
    let st = with(fk.clone(), status()).await;
    assert!(st.running && st.run.unwrap().status == RunStatus::Running);
    // The start did not get as far as the unit.
    put_state(&root, &running(5, Step::Start, now() - 120));
    assert_eq!(with(fk.clone(), status()).await.run.unwrap().status, RunStatus::Interrupted);
    put_state(&root, &Run { boot_id: "boot-0".into(), ..running(5, Step::Start, now()) });
    assert_eq!(with(fk, status()).await.run.unwrap().status, RunStatus::Interrupted);
}

#[tokio::test]
async fn a_step_over_its_limit_is_reported_and_left_alone() {
    let (fk, s, root) = ready("su-long", Script::new().on("systemctl is-active", Ok("active\n")));
    for (step, limit) in [(Step::Lists, 1800), (Step::Install, 10_800)] {
        put_state(&root, &running(5, step, now() - limit + 60));
        assert_eq!(with(fk.clone(), status()).await.still_running, None);
        put_state(&root, &running(5, step, now() - limit - 60));
        let st = with(fk.clone(), status()).await;
        assert!(st.running && st.still_running.as_deref().unwrap().contains(step.text()), "{st:?}");
    }
    assert!(s.calls().iter().all(|c| c.starts_with("systemctl is-active")), "never stopped: {:?}", s.calls());
}

#[tokio::test]
async fn the_log_hides_what_is_secret_and_is_kept_for_some_runs() {
    let (fk, _, root) = ready("su-log", Script::new().on("systemd-run", Ok("")));
    put(&root, &format!("{RECORDS}/run-5.log"), "Get:1 https://me:secret1@repo.example.com/deb x\nenter password secret2\nok\n");
    put_state(&root, &Run { id: 5, status: RunStatus::Done, pm: "apt".into(), ..Default::default() });
    let l = with(fk.clone(), async { log(None) }).await.unwrap();
    assert_eq!((l.id, l.lines.len(), l.runs), (5, 3, vec![5]));
    assert!(!l.lines.concat().contains("secret"), "{:?}", l.lines);
    assert!(l.lines[0].contains("repo.example.com"));
    assert!(with(fk.clone(), async { log(Some(6)) }).await.is_err());
    for i in 10..40 {
        put(&root, &format!("{RECORDS}/run-{i}.log"), "x");
    }
    with(fk.clone(), start(data())).await.unwrap();
    let l = with(fk, async { log(Some(39)) }).await.unwrap();
    assert_eq!(l.runs.len(), 12, "the newest stay: {:?}", l.runs);
}

// ------------------------------------------------------------------ the run

const WAITS: Waits = Waits { poll: std::time::Duration::ZERO, lock: std::time::Duration::from_millis(50) };

async fn work(fk: &Fake, root: &Path, pm: &str) -> Run {
    work_with(fk, root, pm, WAITS).await
}

async fn work_with(fk: &Fake, root: &Path, pm: &str, waits: Waits) -> Run {
    put_state(root, &Run { pm: pm.into(), ..running(5, Step::Start, now()) });
    put(root, &format!("{RECORDS}/run-5.log"), "");
    with(fk.clone(), async { Runner::take(waits).unwrap().work().await }).await;
    state(root)
}

const LISTS_OK: &str = "Hit:1 http://deb.debian.org/debian trixie InRelease\nReading package lists...\n";

/// Answers of apt for a run that changes something.
fn apt() -> Script {
    let n = std::sync::atomic::AtomicUsize::new(0);
    Script::new()
        .on_fn("dpkg-query -W", move |_| {
            Ok(match n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                0 => "ii \tcurl\t8.14.1-2\nii \tlibold\t1\nrc \tgone\t1\nii \ttapkvm-server\t1.4.0\n",
                _ => "ii \tcurl\t8.14.1-3\nii \tlibnew\t2\nii \ttapkvm-server\t1.4.0\n",
            }
            .into())
        })
        .on("dpkg --force-confdef", Ok(""))
}

fn apt_answers(sim: &'static str, orphans: &'static str) -> Script {
    apt().on_fn("apt-get", move |a| {
        let has = |x: &str| a.contains(&x);
        Ok(match () {
            _ if has("update") => LISTS_OK,
            _ if has("--assume-no") => {
                return Err(
                    "Need to get 9,485 kB of archives.\nAfter this operation, 45.9 MB of additional disk space will be used.\nAbort."
                        .into(),
                );
            }
            _ if has("-s") && has("autoremove") => orphans,
            _ if has("-s") && has("full-upgrade") => sim,
            _ => "",
        }
        .into())
    })
}

#[tokio::test]
async fn apt_repairs_refreshes_upgrades_and_cleans_without_a_question() {
    let (fk, s, root) = ready("run-apt", apt_answers("Inst curl [8.14.1-2] (8.14.1-3 Debian:13 [arm64])\n", "Remv libold [1]\n"));
    put(&root, "/etc/apt/preferences", "Package: vim\nPin: release *\nPin-Priority: 10\n");
    let r = work(&fk, &root, "apt").await;
    assert_eq!((r.status, r.step), (RunStatus::Done, Step::Finish), "{r:?}");
    assert!(r.finished > 0 && r.notes.is_empty(), "{r:?}");
    // The real steps (not the simulations), in this order.
    let real: Vec<String> = s
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("dpkg --") || c.starts_with("apt-get"))
        .filter(|c| !c.contains(" -s ") && !c.contains("--assume-no"))
        .collect();
    let order = ["dpkg --force-confdef --force-confold --configure -a", " update", " install", " full-upgrade", " autoremove", " clean"];
    assert_eq!(real.len(), order.len(), "{real:?}");
    for (c, o) in real.iter().zip(order) {
        assert!(c.contains(o), "{o}: {real:?}");
    }
    let up = &real[3];
    for o in
        ["-y", "DPkg::Lock::Timeout=900", "Dpkg::Options::=--force-confdef", "Dpkg::Options::=--force-confold", "Dir::Etc::preferences="]
    {
        assert!(up.contains(o), "{o}: {up}");
    }
    let change = |n: &str, o: Option<&str>, w: Option<&str>| Change { name: n.into(), old: o.map(Into::into), new: w.map(Into::into) };
    assert_eq!(
        r.changes,
        [change("curl", Some("8.14.1-2"), Some("8.14.1-3")), change("libnew", None, Some("2")), change("libold", Some("1"), None)]
    );
    assert_eq!(r.message, "1 package updated, 1 installed, 1 removed");
    // TapKVM's own packages are left out of this run only: no hold is set or taken away.
    let pins = get(&root, &format!("{RECORDS}/apt-preferences"));
    assert!(pins.starts_with("Package: tapkvm tapkvm-*\nPin: release *\nPin-Priority: -1\n"), "{pins}");
    assert!(pins.contains("Package: vim"), "the admin's own choices stay: {pins}");
    assert!(!s.ran("apt-mark"));
    assert!(get(&root, &format!("{RECORDS}/run-5.log")).contains("Reading package lists"));
}

/// The steps of `s` that change something, by their last words.
fn apt_steps(s: &Script) -> Vec<String> {
    let real = |c: &String| (c.starts_with("dpkg --") || c.starts_with("apt-get")) && !c.contains(" -s ") && !c.contains("--assume-no");
    s.calls().into_iter().filter(real).map(|c| c.rsplit(' ').next().unwrap().to_string()).collect()
}

/// The power failed between two packages: the new program is unpacked, and the
/// library of exactly its version is not. dpkg alone cannot repair that.
#[tokio::test]
async fn a_package_that_waits_for_its_dependency_is_repaired() {
    const WAITS_FOR: &str = "dpkg: error processing package demoapp (--configure):\n dependency problems - leaving unconfigured\nErrors were encountered while processing:\n demoapp";
    let machine = |name: &str, failures: usize| {
        let n = std::sync::atomic::AtomicUsize::new(0);
        let s = Script::new().on("dpkg-query -W", Ok("ii \tcurl\t1\n")).on("apt-get", Ok("")).on_fn("dpkg --force-confdef", move |_| {
            if n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < failures { Err(WAITS_FOR.into()) } else { Ok(String::new()) }
        });
        ready(name, s)
    };
    let (fk, s, root) = machine("run-unpacked", 1);
    let r = work(&fk, &root, "apt").await;
    assert_eq!(r.status, RunStatus::Done, "{r:?}");
    assert_eq!(apt_steps(&s)[..5], ["-a", "update", "install", "-a", "full-upgrade"]);
    // What apt could not repair either ends the run, before the updates.
    let (fk, s, root) = machine("run-unpacked-bad", 9);
    let r = work(&fk, &root, "apt").await;
    assert_eq!((r.status, r.step), (RunStatus::Failed, Step::Repair), "{r:?}");
    assert_eq!(apt_steps(&s), ["-a", "update", "install", "-a"]);
}

/// The repair needs the new lists: the old ones name files that the mirror no
/// longer has. But one bad source must not keep the system half installed.
#[tokio::test]
async fn a_source_that_fails_does_not_stop_the_repair() {
    let script = || {
        apt().on_fn("apt-get", |a| {
            if a.contains(&"update") {
                return Err(
                    "Reading package lists...\nE: The repository 'https://repo.example.com stable Release' does not have a Release file."
                        .into(),
                );
            }
            Ok(String::new())
        })
    };
    // apt keeps the list of a source that the administrator removed while another one fails.
    let (fk2, _, root2) = ready("run-badsource-old", script());
    put(&root2, "/var/lib/apt/lists/deb.debian.org_debian_dists_stable_InRelease", "Origin: Debian\nCodename: forky\n");
    let r = work(&fk2, &root2, "apt").await;
    assert!(r.status == RunStatus::Refused && r.message.contains("forky") && r.message.contains("repo.example.com"), "{r:?}");
    let (fk, s, root) = ready("run-badsource", script());
    let r = work(&fk, &root, "apt").await;
    assert_eq!((r.status, r.step), (RunStatus::Failed, Step::Lists), "{r:?}");
    assert!(r.message.contains("reading the package lists") && r.message.contains("repo.example.com"), "{}", r.message);
    assert_eq!(apt_steps(&s), ["-a", "update", "install"]);
}

/// A power cut right after the start of a run can leave an empty file.
#[tokio::test]
async fn an_empty_list_of_packages_is_not_the_state_before() {
    let (fk, _, root) = ready("run-empty", apt_answers("", ""));
    put(&root, &format!("{RECORDS}/packages-before"), "");
    let r = work(&fk, &root, "apt").await;
    assert_eq!(r.message, "1 package updated, 1 installed, 1 removed", "{r:?}");
}

/// What a run that was cut off had already changed is in the list of the next one.
#[tokio::test]
async fn the_next_run_lists_what_an_interrupted_one_changed() {
    let (fk, _, root) = ready("run-next", apt_answers("", ""));
    put(&root, &format!("{RECORDS}/packages-before"), "curl\t8.13\ntapkvm-server\t1.4.0\nlibnew\t2\n");
    let r = work(&fk, &root, "apt").await;
    let curl = r.changes.iter().find(|c| c.name == "curl").unwrap();
    assert_eq!(curl.old.as_deref(), Some("8.13"), "{r:?}");
    assert!(!root.join(format!("{RECORDS}/packages-before").trim_start_matches('/')).exists(), "only until the end is recorded");
}

#[tokio::test]
async fn a_package_that_tapkvm_needs_is_never_removed() {
    // Left over, as apt sees it: only the removal is left out.
    let (fk, s, root) = ready("run-orphan", apt_answers("", "Remv gstreamer1.0-plugins-good [1.26]\nRemv libold [1]\n"));
    let r = work(&fk, &root, "apt").await;
    assert_eq!(r.status, RunStatus::Done, "{r:?}");
    assert!(r.notes.iter().any(|n| n.contains("gstreamer1.0-plugins-good")), "{:?}", r.notes);
    assert!(!s.calls().iter().any(|c| c.contains("autoremove") && !c.contains(" -s ")), "{:?}", s.calls());
    assert!(s.calls().iter().any(|c| c.ends_with(" clean")), "the rest goes on");
    // An upgrade that would remove one is refused as a whole.
    for sim in ["Remv network-manager [1.52]\n", "Inst tapkvm-server [1.4.0] (1.5.0 repo [arm64])\n", "Remv tapkvm-server [1.4.0]\n"] {
        let (fk, s, root) = ready("run-need", apt_answers(sim, ""));
        let r = work(&fk, &root, "apt").await;
        assert_eq!(r.status, RunStatus::Refused, "{sim}");
        assert!(!s.calls().iter().any(|c| c.contains("full-upgrade") && !c.contains(" -s ") && !c.contains("--assume-no")), "{sim}");
    }
}

#[tokio::test]
async fn an_upgrade_that_does_not_fit_is_refused_after_the_lists() {
    let (fk, s, root) = ready("run-space", apt_answers("Inst curl [1] (2 Debian:13 [arm64])\n", ""));
    put(&root, "/.free", "/ 200000000\n");
    let r = work(&fk, &root, "apt").await;
    assert_eq!(r.status, RunStatus::Refused);
    assert!(r.message.contains("free"), "{}", r.message);
    assert!(!s.calls().iter().any(|c| c.contains("full-upgrade") && !c.contains(" -s ") && !c.contains("--assume-no")));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_lock_held_for_the_whole_wait_ends_as_busy() {
    let (fk, s, root) = ready("run-busy", apt_answers("", ""));
    let _held = lock(&root, "/var/lib/dpkg/lock-frontend");
    let r = work(&fk, &root, "apt").await;
    assert_eq!((r.status, r.step), (RunStatus::Busy, Step::Lock));
    assert!(!s.ran("apt-get") && !s.ran("dpkg --"), "{:?}", s.calls());
}

/// apt gives no time to the lock of the package lists: it fails at once.
#[tokio::test]
async fn a_lock_taken_in_between_is_waited_for() {
    let n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c = n.clone();
    let s = apt().on_fn("apt-get", move |a| {
        if a.contains(&"update") && c.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            return Err("E: Could not get lock /var/lib/apt/lists/lock. It is held by process 908 (apt-get)".into());
        }
        Ok(String::new())
    });
    let (fk, _, root) = ready("run-lock2", s);
    // Time that a busy computer does not use up: only the second try ends the wait.
    let waits = Waits { lock: std::time::Duration::from_secs(60), ..WAITS };
    assert_eq!(work_with(&fk, &root, "apt", waits).await.status, RunStatus::Done);
    assert_eq!(n.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_failed_install_ends_the_run_with_its_reason() {
    let s = apt().on_fn("apt-get", |a| {
        let real = a.contains(&"full-upgrade") && !a.contains(&"-s") && !a.contains(&"--assume-no");
        if real { Err("Setting up curl\nE: Sub-process /usr/bin/dpkg returned an error code (1)".into()) } else { Ok(String::new()) }
    });
    let (fk, s, root) = ready("run-fail", s);
    let r = work(&fk, &root, "apt").await;
    assert_eq!((r.status, r.step), (RunStatus::Failed, Step::Install));
    assert!(r.message.contains("Sub-process /usr/bin/dpkg returned an error code (1)"), "{}", r.message);
    assert!(!s.calls().iter().any(|c| c.contains("autoremove")), "nothing is removed after a failure");
    assert_eq!(r.changes.len(), 3, "what did change is listed");
}

#[tokio::test]
async fn lists_that_could_not_be_read_are_not_up_to_date() {
    let s = Script::new().on("dpkg-query -W", Ok("ii \tcurl\t1\n")).on("dpkg", Ok("")).on_fn("apt-get", |a| {
        let lists = "Err:1 http://deb.debian.org/debian trixie InRelease\nW: Failed to fetch http://deb.debian.org/debian/dists/trixie/InRelease\nW: Some index files failed to download. They have been ignored, or old ones used instead.\n";
        Ok(if a.contains(&"update") { lists } else { "" }.into())
    });
    let (fk, _, root) = ready("run-offline", s);
    let r = work(&fk, &root, "apt").await;
    assert_eq!(r.status, RunStatus::Failed);
    assert!(r.message.contains("package lists"), "{}", r.message);
}

/// `systemctl stop` or a shutdown: the step that runs ends, and no other one starts.
#[tokio::test]
async fn a_stop_waits_for_the_step_and_starts_no_other() {
    let (fk, s, root) = ready("run-stop", apt_answers("", ""));
    put_state(&root, &running(5, Step::Start, now()));
    with(fk, async {
        let r = Runner::take(WAITS).unwrap();
        r.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        r.work().await;
    })
    .await;
    assert_eq!(state(&root).status, RunStatus::Interrupted);
    assert!(!s.ran("apt-get"), "{:?}", s.calls());
}

#[tokio::test]
async fn the_command_runs_only_for_a_start_of_the_helper() {
    let (fk, _, root) = ready("run-hand", Script::new());
    assert!(with(fk.clone(), async { Runner::take(WAITS).is_err() }).await, "no start");
    put_state(&root, &running(5, Step::Install, now()));
    assert!(with(fk.clone(), async { Runner::take(WAITS).is_err() }).await, "a second one beside a run");
    put_state(&root, &running(5, Step::Start, now()));
    assert!(with(fk, async { Runner::take(WAITS).is_ok() }).await);
}

#[tokio::test]
async fn dnf_and_pacman_do_the_same_steps() {
    let s = Script::new()
        .on("rpm -qa", Ok("curl.x86_64\t0:8.9.1-3.fc44\nkernel-core.x86_64\t0:6.12.0-1.fc44\n"))
        .on("dnf -q repoquery --duplicates", Ok("curl.x86_64\n"))
        .on("dnf -q repoquery --unneeded", Ok("libold\\ntree\n"))
        .on("dnf", Ok(""));
    let (mut fk, s, root) = ready("run-dnf", s);
    (fk.pm, fk.os) = ("dnf", "fedora");
    let r = work(&fk, &root, "dnf").await;
    assert_eq!((r.status, r.message.as_str()), (RunStatus::Done, "everything was up to date"), "{r:?}");
    let real: Vec<String> = s.calls().into_iter().filter(|c| c.starts_with("dnf") && !c.contains("repoquery")).collect();
    assert_eq!(
        real,
        [
            "dnf -y --refresh makecache",
            "dnf -y upgrade --exclude=tapkvm*",
            "dnf --assumeno remove --duplicates --noautoremove --exclude=tapkvm*",
            "dnf -y remove --duplicates --noautoremove --exclude=tapkvm*",
            "dnf -y autoremove",
            "dnf -y clean packages"
        ]
    );
    // The old version of a library goes only without the programs that still need it.
    let s = Script::new()
        .on("rpm -qa", Ok(""))
        .on("dnf -q repoquery --duplicates", Ok("demolib\n"))
        .on("dnf --assumeno", Ok("Removing:\n demolib noarch 0:1-1 t 2.0 B\nRemoving dependent packages:\n demoapp noarch 0:1-1 t 2.0 B\n"))
        .on("dnf", Ok(""));
    let (mut fk, s, root) = ready("run-dnf-dup", s);
    (fk.pm, fk.os) = ("dnf", "fedora");
    let r = work(&fk, &root, "dnf").await;
    assert!(r.status == RunStatus::Done && r.notes.iter().any(|n| n.contains("demolib")), "{r:?}");
    assert!(!s.ran("dnf -y remove"), "{:?}", s.calls());
    // A repair that fails is not a good run: the history and the alert need it.
    let s = Script::new()
        .on("rpm -qa", Ok(""))
        .on("dnf -q repoquery --duplicates", Ok("demolib\n"))
        .on("dnf -y remove --duplicates", Err("Error: Problem: package demoapp-1-1 requires demolib = 1"))
        .on("dnf", Ok(""));
    let (mut fk, _, root) = ready("run-dnf-dupfail", s);
    (fk.pm, fk.os) = ("dnf", "fedora");
    let r = work(&fk, &root, "dnf").await;
    assert!(r.status == RunStatus::Failed && r.message.contains("demoapp-1-1 requires"), "{r:?}");
    // An orphan that TapKVM needs.
    let s = Script::new().on("rpm -qa", Ok("")).on("dnf -q repoquery --unneeded", Ok("dnsmasq\n")).on("dnf", Ok(""));
    let (mut fk, s, root) = ready("run-dnf-need", s);
    (fk.pm, fk.os) = ("dnf", "fedora");
    assert!(work(&fk, &root, "dnf").await.notes[0].contains("dnsmasq"));
    assert!(!s.ran("dnf -y autoremove"));

    let s = Script::new()
        .on("pacman -Qdtq", Ok("libold\n"))
        .on("pacman -Rs --print", Ok("libold\nlibolder\n"))
        .on("pacman -Q", Ok("curl 8.9.1-1\n"))
        .on("pacman", Ok(""));
    let (mut fk, s, root) = ready("run-pac", s);
    (fk.pm, fk.os) = ("pacman", "arch");
    assert_eq!(work(&fk, &root, "pacman").await.status, RunStatus::Done);
    let real: Vec<String> = s.calls().into_iter().filter(|c| c.contains("--noconfirm")).collect();
    assert_eq!(real, ["pacman -Syu --noconfirm --ignore tapkvm*", "pacman -Rs --noconfirm libold", "pacman -Sc --noconfirm"]);
}

// ------------------------------------------------------------------ the system's own automatic updates

const NEXT: &str = "busctl get-property org.freedesktop.systemd1 /org/freedesktop/systemd1/unit/apt_2ddaily_2dupgrade_2etimer org.freedesktop.systemd1.Timer NextElapseUSecRealtime";

fn apt_auto(origins: &'static str) -> Script {
    Script::new()
        .on("dpkg-query", Ok("install ok installed"))
        .on("systemctl is-enabled", Ok("enabled\n"))
        .on("apt-config dump", Ok(origins))
        .on(NEXT, Ok("t 1767000000121685\n"))
}

#[tokio::test]
async fn the_security_row_says_what_the_system_really_installs() {
    let all = "Unattended-Upgrade::Origins-Pattern:: \"origin=Debian,codename=${distro_codename},label=Debian\";\nUnattended-Upgrade::Origins-Pattern:: \"origin=Debian,codename=${distro_codename}-security,label=Debian-Security\";\n";
    let only = "Unattended-Upgrade::Allowed-Origins:: \"${distro_id}:${distro_codename}-security\";\nUnattended-Upgrade::Allowed-Origins:: \"${distro_id}ESM:${distro_codename}-infra-security\";\n";
    for (name, dump, scope, n) in
        [("sec-more", all, Scope::More, 2), ("sec-only", only, Scope::Security, 2), ("sec-none", "", Scope::Unknown, 0)]
    {
        let (fk, _, root) = ready(name, apt_auto(dump));
        put(&root, "/etc/apt/apt.conf.d/20auto-upgrades", "APT::Periodic::Unattended-Upgrade \"1\";\n");
        put(
            &root,
            "/var/log/unattended-upgrades/unattended-upgrades.log",
            "2026-12-24 06:10:00,1 ERROR old trouble\n2026-12-25 06:10:01,123 INFO Starting unattended upgrades script\n2026-12-25 06:12:01,123 INFO All upgrades installed\n",
        );
        let v = with(fk, security_status()).await;
        assert!(v.available && v.on, "{v:?}");
        assert_eq!((v.program.as_str(), v.scope, v.origins.len()), ("unattended-upgrades", scope, n));
        assert_eq!((v.last_ok, v.last_result.as_str(), v.next_run), (Some(true), "All upgrades installed", Some(1_767_000_000)));
        assert!(v.last_run.is_some());
    }
    // An error in the last run counts, whatever came after it.
    let (fk, _, root) = ready("sec-err", apt_auto(only));
    put(
        &root,
        "/var/log/unattended-upgrades/unattended-upgrades.log",
        "2026-12-25 06:10:01,123 INFO Starting unattended upgrades script\n2026-12-25 06:12:01,123 ERROR Installing the upgrades failed!\n2026-12-25 06:12:02,123 INFO Packages that were kept back: x\n",
    );
    let v = with(fk, security_status()).await;
    assert_eq!((v.on, v.last_ok, v.last_result.as_str()), (false, Some(false), "Installing the upgrades failed!"));
}

#[tokio::test]
async fn dnf_automatic_is_read_with_the_settings_that_count() {
    let s = || {
        Script::new()
            .on("systemctl is-enabled dnf5-automatic.timer", Ok("enabled\n"))
            .on("busctl", Ok("t 1767000000121685\n"))
            .on("systemctl show dnf5-automatic.service", Ok("ExecMainExitTimestamp=@1766900060\nExecMainStatus=1\n"))
            .on("systemctl", Err("disabled"))
    };
    for (name, ours, scope) in [
        ("dnf-all", "[commands]\napply_updates = yes\n", Scope::All),
        ("dnf-sec", "[commands]\napply_updates = yes\nupgrade_type = security\n", Scope::Security),
        ("dnf-down", "[commands]\nupgrade_type = security\n", Scope::NotInstalled),
    ] {
        let (mut fk, _, root) = ready(name, s());
        fk.pm = "dnf";
        put(&root, "/usr/share/dnf5/dnf5-plugins/automatic.conf", "[commands]\napply_updates = no\nupgrade_type = default\n");
        put(&root, "/etc/dnf/dnf5-plugins/automatic.conf", ours);
        let v = with(fk, security_status()).await;
        assert_eq!((v.on, v.scope), (true, scope), "{name}");
        assert_eq!((v.last_run, v.last_ok, v.next_run), (Some(1_766_900_060), Some(false), Some(1_767_000_000)));
    }
    let (mut fk, _, _) = ready("sec-arch", Script::new());
    fk.pm = "pacman";
    assert!(!with(fk, security_status()).await.available, "Arch has none");
}

#[test]
fn sizes_and_differences_are_read() {
    use super::run::{apt_sizes, changes, last_error};
    let t = "Need to get 636 B/2,000 kB of archives.\nAfter this operation, 1.5 GB of additional disk space will be used.\n";
    assert_eq!(apt_sizes(t), Some(636 + 1_500_000_000));
    assert_eq!(apt_sizes("Need to get 5 MB of archives.\nAfter this operation, 20 MB disk space will be freed.\n"), Some(5_000_000));
    assert_eq!(apt_sizes("nothing\n"), None);
    let v = |s: &str| super::run::versions(s);
    let c = changes(&v("kernel\t6.12.0\nsame\t1\n"), &v("kernel\t6.12.0\nkernel\t6.12.5\nsame\t1\n"));
    assert_eq!(c, [Change { name: "kernel".into(), old: None, new: Some("6.12.5".into()) }], "a second kernel is new, not an update");
    let c = changes(&v("x\t1\nx\t2\n"), &v("x\t2\n"));
    assert_eq!(c, [Change { name: "x".into(), old: Some("1".into()), new: Some("2".into()) }], "a half update was completed");
    assert_eq!(last_error("a\nE: one\nE: two\nb\n"), "E: two");
    assert_eq!(last_error("a\nlast line\n\n"), "last line");
}
