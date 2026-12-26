//! The root service of the client packages with stand-ins for the package managers (D198).
//! With the real ones under systemd: `scripts/test-client-update-unit.sh`.

use super::*;
use crate::github_update::package_file;
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

fn sha(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

fn key() -> tapkvm_pkg::Key {
    tapkvm_pkg::Key::from_pkcs8(&tapkvm_pkg::Key::generate().unwrap()).unwrap()
}

fn package(manager: &'static str, version: &str) -> Package {
    let arch = if manager == "apt" { "amd64" } else { "x86_64" };
    Package { manager, name: "tapkvm-client".into(), version: version.into(), arch: arch.into() }
}

/// A computer with a package manager, and what GitHub gives.
struct Fake {
    installed: RefCell<Package>,
    /// The status that dpkg has for it.
    status: RefCell<&'static str>,
    /// What stands inside the package file: name, version, architecture.
    inside: String,
    files: Option<[Vec<u8>; 3]>,
    /// How many times the lock is taken by another program.
    busy: Cell<u32>,
    /// The package manager refuses with this text.
    refuses: Option<&'static str>,
    ran: RefCell<Vec<String>>,
    pauses: Cell<u32>,
    /// How many times the lock of rpm is seen taken.
    rpm_lock: Cell<u32>,
    /// The folder, to see it as the package manager does.
    folder: PathBuf,
}

impl Fake {
    /// `version` is released, signed by `k`, with the right package.
    fn new(manager: &'static str, has: &str, version: &str, k: &tapkvm_pkg::Key) -> Self {
        let p = package(manager, has);
        let file = b"a package".to_vec();
        let sums = format!(
            "{}  tapkvm-server_{version}_amd64.deb\n{}  {}\n",
            "ab".repeat(32),
            sha(&file),
            package_file(manager, &p.name, version, &p.arch)
        );
        let sig = hex::encode(k.sign(sums.as_bytes()));
        let rel = if manager == "dnf" { "-1" } else { "" };
        let folder = crate::fake_server::tmp(&format!("package-update-{}", rand_name()));
        Self {
            inside: format!("tapkvm-client {version}{rel} {}", p.arch),
            installed: RefCell::new(p),
            status: RefCell::new("installed"),
            files: Some([sums.into_bytes(), sig.into_bytes(), file]),
            busy: Cell::new(0),
            refuses: None,
            ran: Default::default(),
            pauses: Cell::new(0),
            rpm_lock: Cell::new(0),
            folder: folder.join("private"),
        }
    }

    fn update(&self, k: &tapkvm_pkg::Key) -> Result<Option<String>> {
        update(self, &self.folder, "tapkvm-client", &[k.public().to_vec()])
    }

    fn installs(&self) -> Vec<String> {
        self.ran.borrow().iter().filter(|c| c.contains("install ") || c.contains("upgrade ") || c.contains("dpkg -i")).cloned().collect()
    }
}

fn rand_name() -> u32 {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl System for Fake {
    fn run(&self, program: &str, args: &[&str]) -> Result<Ran> {
        let line = format!("{program} {}", args.join(" "));
        self.ran.borrow_mut().push(line.clone());
        let said = |ok, out: String, err: &str| Ok(Ran { ok, out, err: err.into() });
        let p = self.installed.borrow().clone();
        let deb = p.manager == "apt";
        match program {
            "dpkg-query" | "rpm" if !args.contains(&"-qp") && args[0] != "-U" => {
                if deb != (program == "dpkg-query") {
                    return said(false, String::new(), "no such package");
                }
                let v = p.version.replace("-rc", "~rc");
                if *self.status.borrow() == "two entries" {
                    return said(true, format!("{v} 1 {0}\n1.5.0 1 {0}\n", p.arch), "");
                }
                said(true, if deb { format!("{} {v} {}\n", self.status.borrow(), p.arch) } else { format!("{v} 1 {}\n", p.arch) }, "")
            }
            "dpkg-deb" | "rpm" if args[0] != "-U" => said(true, self.inside.clone(), ""),
            "dpkg" if args == ["--configure", "-a"] => {
                if *self.status.borrow() == "half-configured" {
                    *self.status.borrow_mut() = "installed";
                }
                said(true, String::new(), "")
            }
            "apt-get" | "dnf" | "dpkg" | "rpm" => {
                if self.busy.get() > 0 {
                    self.busy.set(self.busy.get() - 1);
                    return said(false, String::new(), "E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 7 (apt)");
                }
                // While it works: the file is whole, only for root, and the mark for a power cut is there.
                let file = Path::new(args.last().unwrap());
                assert_eq!(file.parent(), Some(self.folder.as_path()));
                assert_eq!(std::fs::read(file).unwrap(), b"a package");
                assert_eq!(std::fs::metadata(file).unwrap().permissions().mode() & 0o7777, 0o600);
                assert_eq!(std::fs::metadata(&self.folder).unwrap().permissions().mode() & 0o7777, 0o700);
                assert_eq!(std::fs::read_to_string(self.folder.join(MARKER)).unwrap(), file.file_name().unwrap().to_string_lossy());
                if self.rpm_lock.get() > 0 {
                    return said(
                        false,
                        "Transaction Summary:\n Upgrading: 1 package\n".into(),
                        "Transaction failed: Rpm transaction failed.",
                    );
                }
                if let Some(e) = self.refuses {
                    return said(false, String::new(), e);
                }
                let v = self.inside.split(' ').nth(1).unwrap().trim_end_matches("-1").to_string();
                self.installed.borrow_mut().version = v;
                *self.status.borrow_mut() = "installed";
                said(true, String::new(), "")
            }
            _ => panic!("unexpected: {line}"),
        }
    }
    fn has(&self, _: &str) -> bool {
        true
    }
    fn rpm_locked(&self) -> bool {
        let n = self.rpm_lock.get();
        self.rpm_lock.set(n.saturating_sub(1));
        n > 0
    }
    fn fetch(&self, _: &Package) -> Result<Option<[Vec<u8>; 3]>> {
        Ok(self.files.clone())
    }
    fn pause(&self, _: Duration) {
        self.pauses.set(self.pauses.get() + 1);
    }
}

fn left_in(f: &Fake) -> Vec<String> {
    std::fs::read_dir(&f.folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
}

#[test]
fn a_higher_signed_version_of_this_package_is_installed_as_an_upgrade_only() {
    let k = key();
    for (manager, command) in [("apt", "apt-get install"), ("dnf", "dnf -y upgrade")] {
        let f = Fake::new(manager, "1.4.0", "1.5.0", &k);
        assert_eq!(f.update(&k).unwrap().as_deref(), Some("1.5.0"), "{manager}");
        let ran = f.installs();
        assert_eq!(ran.len(), 1, "{ran:?}");
        assert!(ran[0].starts_with(command), "{ran:?}");
        if manager == "apt" {
            for o in ["--only-upgrade", "--no-remove", "-y"] {
                assert!(ran[0].contains(o), "{o}: {ran:?}");
            }
        }
        assert!(!ran[0].contains("downgrade") && !ran[0].contains("held"), "{ran:?}");
        assert!(left_in(&f).is_empty(), "{:?}", left_in(&f));
    }
}

/// An old release has a good signature too: only a higher version counts.
#[test]
fn an_old_signed_package_is_never_installed() {
    let k = key();
    for (has, offered) in [("1.5.0", "1.4.0"), ("1.5.0", "1.5.0"), ("2.0.0", "1.9.9")] {
        let f = Fake::new("apt", has, offered, &k);
        assert!(f.update(&k).is_err(), "{has} -> {offered}");
        assert!(f.installs().is_empty());
    }
    // A release candidate gets its release.
    let f = Fake::new("apt", "1.5.0-rc.1", "1.5.0", &k);
    assert_eq!(f.update(&k).unwrap().as_deref(), Some("1.5.0"));
}

#[test]
fn a_file_that_the_release_keys_do_not_vouch_for_is_never_written_or_installed() {
    let (k, other) = (key(), key());
    let bad = |change: &dyn Fn(&mut Fake), keys: &[Vec<u8>]| {
        let mut f = Fake::new("apt", "1.4.0", "1.5.0", &k);
        change(&mut f);
        let e = update(&f, &f.folder, "tapkvm-client", keys).unwrap_err().to_string();
        assert!(f.installs().is_empty(), "{e}");
        assert!(left_in(&f).is_empty(), "{e}: {:?}", left_in(&f));
        e
    };
    let good = [k.public().to_vec()];
    assert!(bad(&|_| {}, &[other.public().to_vec()]).contains("not signed"));
    assert!(bad(&|_| {}, &[]).contains("no release keys"));
    assert!(bad(&|f| f.files.as_mut().unwrap()[2] = b"another file".to_vec(), &good).contains("does not match"));
    let raise = |f: &mut Fake| {
        let s = &mut f.files.as_mut().unwrap()[0];
        *s = String::from_utf8(s.clone()).unwrap().replace("1.5.0", "1.6.0").into_bytes();
    };
    assert!(bad(&raise, &good).contains("not signed"));
}

/// The file name is right and signed, and another package is inside.
#[test]
fn another_package_inside_the_right_file_is_not_installed() {
    let k = key();
    for (manager, inside) in [
        ("apt", "tapkvm-server 1.5.0 amd64"),
        ("apt", "tapkvm-client 1.3.0 amd64"),
        ("apt", "tapkvm-client 1.5.0 arm64"),
        ("apt", "tapkvm-client-compat 1.5.0 amd64"),
        ("dnf", "tapkvm-server 1.5.0-1 x86_64"),
        ("dnf", "tapkvm-client 1.5.0-2 x86_64"),
    ] {
        let mut f = Fake::new(manager, "1.4.0", "1.5.0", &k);
        f.inside = inside.into();
        let e = f.update(&k).unwrap_err().to_string();
        assert!(e.contains("inside"), "{e}");
        assert!(f.installs().is_empty(), "{inside}");
        assert!(left_in(&f).is_empty());
    }
}

/// The list also has the server, the other kinds of the client and other processors.
#[test]
fn only_this_package_is_taken_from_the_list() {
    let h = "ab".repeat(32);
    let list = |names: &[&str]| names.iter().map(|n| format!("{h}  {n}\n")).collect::<String>().into_bytes();
    let all = list(&[
        "tapkvm-server_9.0.0_amd64.deb",
        "tapkvm-client_1.5.0_amd64.deb",
        "tapkvm-client-compat_1.5.0_amd64.deb",
        "tapkvm-client_1.5.0_arm64.deb",
        "tapkvm-client-1.5.0-1.x86_64.rpm",
        "tapkvm-client-compat-1.5.0-1.x86_64.rpm",
    ]);
    let compat = |mut p: Package| {
        p.name = "tapkvm-client-compat".into();
        p
    };
    for (p, want) in [
        (package("apt", "1.4.0"), "tapkvm-client_1.5.0_amd64.deb"),
        (compat(package("apt", "1.4.0")), "tapkvm-client-compat_1.5.0_amd64.deb"),
        (package("dnf", "1.4.0"), "tapkvm-client-1.5.0-1.x86_64.rpm"),
        (compat(package("dnf", "1.4.0")), "tapkvm-client-compat-1.5.0-1.x86_64.rpm"),
    ] {
        assert_eq!(choose(&p, &all).unwrap(), ("1.5.0".to_string(), want.to_string()));
    }
    for bad in [
        "tapkvm-server_9.0.0_amd64.deb",
        "tapkvm-client_../x_1.5.0_amd64.deb",
        "tapkvm-client_1.5.0-rc.1_amd64.deb",
        "x/tapkvm-client_1.5.0_amd64.deb",
    ] {
        assert!(choose(&package("apt", "1.4.0"), &list(&[bad])).is_err(), "{bad}");
    }
}

#[test]
fn it_waits_for_another_package_manager_and_then_gives_up() {
    let k = key();
    let f = Fake::new("apt", "1.4.0", "1.5.0", &k);
    f.busy.set(3);
    assert_eq!(f.update(&k).unwrap().as_deref(), Some("1.5.0"));
    assert_eq!(f.pauses.get(), 3);
    let f = Fake::new("apt", "1.4.0", "1.5.0", &k);
    f.busy.set(u32::MAX);
    let e = f.update(&k).unwrap_err().to_string();
    assert!(e.contains("busy"), "{e}");
    assert_eq!(f.pauses.get(), TRIES);
    assert!(left_in(&f).is_empty(), "no mark: nothing was started");
    // Any other refusal, such as an admin's hold, is not tried again.
    let mut f = Fake::new("apt", "1.4.0", "1.5.0", &k);
    f.refuses = Some("E: Held packages were changed and -y was used without --allow-change-held-packages.");
    let e = f.update(&k).unwrap_err().to_string();
    assert!(e.contains("Held packages"), "{e}");
    assert_eq!((f.pauses.get(), f.installs().len()), (0, 1));
}

/// dnf 5 does not say why, when another program has the lock of rpm.
#[test]
fn the_lock_of_rpm_is_seen_also_when_dnf_does_not_tell_it() {
    let k = key();
    let f = Fake::new("dnf", "1.4.0", "1.5.0", &k);
    f.rpm_lock.set(4);
    assert_eq!(f.update(&k).unwrap().as_deref(), Some("1.5.0"));
    assert!(f.pauses.get() > 0);
    // Nobody has the lock: a real failure, told once.
    let mut f = Fake::new("dnf", "1.4.0", "1.5.0", &k);
    f.refuses = Some("Transaction failed: Rpm transaction failed.");
    let e = f.update(&k).unwrap_err().to_string();
    assert!(e.contains("Rpm transaction failed"), "{e}");
    assert_eq!((f.pauses.get(), f.installs().len()), (0, 1));
    // A line of /proc/locks: the file is its last number before the range.
    let locks = "1: FLOCK  ADVISORY  WRITE 712 00:1b:1041 0 EOF\n2: POSIX  ADVISORY  WRITE 9001 fd:01:77 0 EOF\n2: -> POSIX  ADVISORY  WRITE 9002 fd:01:78 0 EOF\n";
    assert!(lock_on(locks, 77) && lock_on(locks, 1041));
    assert!(!lock_on(locks, 7) && !lock_on(locks, 9001));
}

/// The power went away in the middle of an install.
#[test]
fn an_interrupted_install_is_finished_and_nothing_new_is_started() {
    let k = key();
    let file = "tapkvm-client_1.5.0_amd64.deb";
    for (status, installs) in [("half-configured", 0), ("half-installed", 1), ("installed", 0)] {
        let mut f = Fake::new("apt", "1.4.0", "1.5.0", &k);
        f.files = None;
        *f.status.borrow_mut() = status;
        std::fs::DirBuilder::new().mode(0o700).recursive(true).create(&f.folder).unwrap();
        write_new(&f.folder.join(file), b"a package").unwrap();
        std::fs::write(f.folder.join(MARKER), file).unwrap();
        assert_eq!(f.update(&k).unwrap(), None, "{status}: only the repair");
        assert!(f.ran.borrow().iter().any(|c| c == "dpkg --configure -a"), "{status}");
        assert_eq!(f.installs().len(), installs, "{status}: {:?}", f.installs());
        assert_eq!(*f.status.borrow(), "installed");
        assert!(left_in(&f).is_empty(), "no mark is left, or the service would start for ever");
    }
    // A mark that names something else is not followed.
    let f = Fake::new("apt", "1.4.0", "1.5.0", &k);
    *f.status.borrow_mut() = "half-installed";
    std::fs::DirBuilder::new().mode(0o700).recursive(true).create(&f.folder).unwrap();
    std::fs::write(f.folder.join(MARKER), "../../../tmp/x.deb").unwrap();
    assert!(f.update(&k).is_err());
    assert!(f.installs().is_empty());
    assert!(left_in(&f).is_empty());
}

/// rpm writes the entry of the new package before it erases the old one.
#[test]
fn an_rpm_that_a_power_cut_left_with_two_entries_is_repaired() {
    let k = key();
    let file = "tapkvm-client-1.5.0-1.x86_64.rpm";
    for (status, installs) in [("two entries", 1), ("installed", 0)] {
        let mut f = Fake::new("dnf", "1.4.0", "1.5.0", &k);
        f.files = None;
        f.busy.set(installs);
        *f.status.borrow_mut() = status;
        private(&f.folder).unwrap();
        write_new(&f.folder.join(file), b"a package").unwrap();
        std::fs::write(f.folder.join(MARKER), file).unwrap();
        assert_eq!(f.update(&k).unwrap(), None, "{status}: only the repair");
        let ran: Vec<String> = f.ran.borrow().iter().filter(|c| c.starts_with("rpm -U")).cloned().collect();
        let command = format!("rpm -U --replacepkgs {}", f.folder.join(file).display());
        // The first try finds the lock of rpm taken.
        assert_eq!(ran, vec![command; 2 * installs as usize], "{status}");
        assert_eq!(installed(&f, "tapkvm-client").unwrap().version, if installs > 0 { "1.5.0" } else { "1.4.0" });
        assert!(left_in(&f).is_empty());
    }
}

/// A folder that is a link, or that others can open, is refused.
#[test]
fn the_folder_must_be_a_real_folder_of_the_service() {
    let k = key();
    let f = Fake::new("apt", "1.4.0", "1.5.0", &k);
    let real = f.folder.with_file_name("elsewhere");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("kept"), b"x").unwrap();
    std::os::unix::fs::symlink(&real, &f.folder).unwrap();
    assert!(f.update(&k).is_err());
    assert!(f.installs().is_empty());
    assert!(real.join("kept").exists(), "nothing is deleted behind a link");
    std::fs::remove_file(&f.folder).unwrap();
    std::fs::create_dir(&f.folder).unwrap();
    std::fs::set_permissions(&f.folder, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(f.update(&k).is_err(), "others can write there");
}

#[test]
fn the_installed_package_is_read_from_the_package_manager() {
    let k = key();
    let f = Fake::new("apt", "1.5.0-rc.1", "1.5.0", &k);
    assert_eq!(installed(&f, "tapkvm-client").unwrap(), package("apt", "1.5.0-rc.1"));
    let f = Fake::new("dnf", "1.4.0", "1.5.0", &k);
    assert_eq!(installed(&f, "tapkvm-client").unwrap(), package("dnf", "1.4.0"));
    *f.installed.borrow_mut() = package("apt", "1.4.0");
    *f.status.borrow_mut() = "deinstall";
    assert!(installed(&f, "tapkvm-client").is_err(), "removed: nothing to update");
}

/// The bytes of the child that talks to the network are never taken without a limit.
#[test]
fn what_the_child_gives_has_a_limit() {
    let frame = |b: &[u8]| [&(b.len() as u32).to_be_bytes()[..], b].concat();
    let good = [frame(b"list"), frame(b"sig"), frame(b"file")].concat();
    assert_eq!(read_files(&mut &good[..]).unwrap(), Some([b"list".to_vec(), b"sig".to_vec(), b"file".to_vec()]));
    assert_eq!(read_files(&mut &frame(b"")[..]).unwrap(), None, "nothing newer");
    let big = [frame(b"list"), 5000u32.to_be_bytes().to_vec(), vec![0; 5000]].concat();
    assert!(read_files(&mut &big[..]).unwrap_err().to_string().contains("too large"));
    assert!(read_files(&mut &good[..good.len() - 1]).is_err(), "cut off");
    assert!(read_files(&mut &b""[..]).is_err(), "the child ended with an error");
}

/// The client's side: a pipe, and a state to read.
struct Service {
    dir: PathBuf,
}

impl Service {
    fn new(name: &str) -> Self {
        let dir = crate::fake_server::tmp(name);
        let st = Command::new("mkfifo").arg(dir.join(ASK)).status().unwrap();
        assert!(st.success());
        Self { dir }
    }
    /// With short limits, for the cases that must end at a limit.
    fn ask(&self, active: bool, disk: &dyn Fn() -> Option<String>) -> Result<String, Refused> {
        self.ask_for(active, disk, Duration::from_millis(400), Duration::from_millis(900))
    }
    fn ask_for(&self, active: bool, disk: &dyn Fn() -> Option<String>, start: Duration, end: Duration) -> Result<String, Refused> {
        ask_in(&self.dir, &Wait { active: &|| active, on_disk: disk, running: "1.4.0", start, end })
    }
}

/// Wait until somebody has opened and closed the pipe. The kernel says so
/// (POLLHUP) also when that was before this call, and never before it happened.
fn opened_by_somebody(pipe: &std::fs::File) -> bool {
    #[repr(C)]
    struct PollFd {
        fd: std::ffi::c_int,
        events: std::ffi::c_short,
        revents: std::ffi::c_short,
    }
    unsafe extern "C" {
        fn poll(fds: *mut PollFd, n: std::ffi::c_ulong, ms: std::ffi::c_int) -> std::ffi::c_int;
    }
    const POLLHUP: std::ffi::c_short = 0x10;
    let mut p = PollFd { fd: std::os::fd::AsRawFd::as_raw_fd(pipe), events: 0, revents: 0 };
    // SAFETY: one valid entry, and the file is open during the call.
    unsafe { poll(&mut p, 1, 10_000) == 1 && p.revents & POLLHUP != 0 }
}

#[test]
fn the_client_asks_and_starts_what_the_service_installed() {
    use std::os::unix::fs::OpenOptionsExt;
    const O_NONBLOCK: i32 = 0o4000;
    let s = Service::new("ask-good");
    set_state(&s.dir, true, "an old answer").unwrap();
    let disk = Mutex::new("1.4.0");
    // The service listens before the client asks, as systemd does.
    let mut pipe = std::fs::OpenOptions::new().read(true).custom_flags(O_NONBLOCK).open(s.dir.join(ASK)).unwrap();
    std::thread::scope(|t| {
        t.spawn(|| {
            assert!(opened_by_somebody(&pipe), "nobody asked");
            assert_eq!(pipe.read(&mut [0; 8]).unwrap(), 0, "the wish carries nothing");
            set_state(&s.dir, false, "").unwrap();
            std::thread::sleep(Duration::from_millis(300));
            *disk.lock().unwrap() = "1.5.0";
            set_state(&s.dir, true, "installed").unwrap();
        });
        // The limits of the program: a busy computer is not a service that is silent.
        let (start, end) = (Duration::from_secs(10), Duration::from_secs(60));
        assert_eq!(s.ask_for(true, &|| Some(disk.lock().unwrap().to_string()), start, end), Ok("1.5.0".into()));
    });
}

#[test]
fn without_the_service_the_person_gets_the_last_step() {
    let s = Service::new("ask-none");
    let old = || Some("1.4.0".to_string());
    // Turned off by the admin; not there; no answer.
    assert!(matches!(s.ask(false, &old), Err(Refused::NotThere(_))));
    assert!(matches!(s.ask(true, &old), Err(Refused::NotThere(_))));
    std::fs::remove_file(s.dir.join(ASK)).unwrap();
    assert!(matches!(s.ask(true, &old), Err(Refused::NotThere(_))));
    assert!(!s.dir.join(ASK).exists(), "asking makes no file");
    // The admin installed a newer version already: nobody is asked.
    assert_eq!(s.ask(false, &|| Some("1.5.0".into())), Ok("1.5.0".into()));
}

#[test]
fn a_service_that_refuses_or_takes_long_is_told_apart() {
    let s = Service::new("ask-refused");
    let old = || Some("1.4.0".to_string());
    let answer = |done| {
        std::thread::scope(|t| {
            t.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                set_state(&s.dir, done, "Held packages").unwrap();
            });
            // The start has the time of the program, for a busy computer. The end is short.
            s.ask_for(true, &old, Duration::from_secs(10), Duration::from_millis(900))
        })
    };
    assert_eq!(answer(true), Err(Refused::NotThere("Held packages".into())));
    assert_eq!(answer(false), Err(Refused::Busy));
}
