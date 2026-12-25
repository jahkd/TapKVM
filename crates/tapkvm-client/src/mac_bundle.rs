//! A Mac's TapKVM.app replaced as a whole by the one in the checked disk image (D198).
//!
//! The app is a signed whole, so nothing is ever written into it. The image is mounted
//! read-only, its app is copied beside the installed one, and two renames swap them. The
//! old app stays there under a hidden name until the new one ran for a minute. Only when
//! this user can write to the folder of the app, and the app does not run from the image.
//! Anything that fails leaves the app as it was: the person then gets the last step of a
//! download (`gui::step_dialog`).
//!
//! The Mac's tools are behind [`Tools`], so the steps are tested on every system.

use anyhow::{Context, Result, bail, ensure};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Runs a tool of the system to its end.
pub trait Tools {
    fn run(&self, program: &str, args: &[&OsStr]) -> Result<()>;
}

/// The real thing. A tool that takes longer than `limit` is ended.
pub struct System {
    pub limit: Duration,
}

impl Tools for System {
    fn run(&self, program: &str, args: &[&OsStr]) -> Result<()> {
        let mut c = Command::new(program);
        c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = c.spawn().with_context(|| format!("cannot start {program}"))?;
        // Read beside the wait: a tool that says much would stop at a full pipe.
        let mut err = child.stderr.take().context("no error output")?;
        let said = std::thread::spawn(move || {
            let mut s = Vec::new();
            let _ = std::io::Read::read_to_end(&mut err, &mut s);
            String::from_utf8_lossy(&s).trim().to_string()
        });
        match crate::update::wait_for(&mut child, self.limit)? {
            Some(st) if st.success() => Ok(()),
            Some(st) => bail!("{program}: {st}: {}", said.join().unwrap_or_default()),
            None => bail!("{program}: no answer in {} s", self.limit.as_secs()),
        }
    }
}

/// The app that the program at `exe` is in.
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let app = exe.parent()?.parent()?.parent()?;
    (app.extension()? == "app" && exe.starts_with(app.join("Contents/MacOS"))).then(|| app.to_path_buf())
}

/// Not on a disk image, and not at the random read-only path where macOS runs a downloaded
/// app that nobody moved yet ("translocation").
fn right_place(app: &Path) -> bool {
    !app.starts_with("/Volumes") && !app.components().any(|c| c.as_os_str() == "AppTranslocation")
}

/// The app of `exe`, if this program may replace it.
pub fn replaceable(exe: &Path) -> Option<PathBuf> {
    bundle_of(exe).filter(|app| right_place(app) && app.parent().is_some_and(crate::auto_update::folder_writable))
}

/// A hidden name in the folder of `app`: a rename never crosses disks.
fn beside(app: &Path, what: &str) -> PathBuf {
    app.with_file_name(format!(".{}-{what}.app", app.file_stem().unwrap_or_default().to_string_lossy()))
}

/// Where the app before an update stays.
pub fn old_of(app: &Path) -> PathBuf {
    beside(app, "old")
}

/// Put the app of the checked image `dmg` in the place of `app`. `mount`: a folder that is
/// not there yet, to mount the image on.
pub fn replace(dmg: &Path, app: &Path, mount: &Path, sys: &dyn Tools) -> Result<()> {
    let s = OsStr::new;
    let new = beside(app, "new");
    // Left by an update that was stopped.
    crate::update::remove_any(&new)?;
    std::fs::create_dir_all(mount)?;
    sys.run(
        "hdiutil",
        &[s("attach"), s("-readonly"), s("-nobrowse"), s("-noautoopen"), s("-mountpoint"), mount.as_os_str(), dmg.as_os_str()],
    )?;
    let copied = copy_checked(&mount.join("TapKVM.app"), &new, sys);
    if sys.run("hdiutil", &[s("detach"), mount.as_os_str()]).is_err() {
        // Something looks at it (Spotlight). A read-only image loses nothing.
        let _ = sys.run("hdiutil", &[s("detach"), s("-force"), mount.as_os_str()]);
    }
    let r = copied.and_then(|()| crate::update::swap(app, &new, &old_of(app)));
    if r.is_err() {
        let _ = crate::update::remove_any(&new);
    }
    r
}

/// Copy the app and check the signature of the copy: nothing is missing or changed.
fn copy_checked(from: &Path, to: &Path, sys: &dyn Tools) -> Result<()> {
    let is_app = std::fs::symlink_metadata(from).is_ok_and(|m| m.is_dir());
    ensure!(is_app, "no TapKVM.app in the disk image");
    sys.run("ditto", &[from.as_os_str(), to.as_os_str()])?;
    sys.run("codesign", &["--verify", "--deep", "--strict"].map(OsStr::new).into_iter().chain([to.as_os_str()]).collect::<Vec<_>>())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Stands in for the Mac's tools: "mounts" by making an app in the mount folder,
    /// copies with `cp`. `fail`: this tool does not work.
    struct Fake {
        calls: RefCell<Vec<String>>,
        fail: &'static str,
        image: fn(&Path),
    }

    fn good_image(mount: &Path) {
        let bin = mount.join("TapKVM.app/Contents/MacOS");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("tapkvm-client"), "new").unwrap();
    }

    impl Tools for Fake {
        fn run(&self, program: &str, args: &[&OsStr]) -> Result<()> {
            let a: Vec<_> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
            self.calls.borrow_mut().push(format!("{program} {}", a.join(" ")));
            if self.calls.borrow().last().unwrap().contains(self.fail) {
                bail!("{program} failed");
            }
            match (program, a[0].as_str()) {
                ("hdiutil", "attach") => (self.image)(Path::new(&a[5])),
                ("hdiutil", _) => std::fs::remove_dir_all(a.last().unwrap()).unwrap(),
                ("ditto", _) => assert!(std::process::Command::new("cp").arg("-R").args(args).status().unwrap().success()),
                _ => {}
            }
            Ok(())
        }
    }

    fn fake(fail: &'static str) -> Fake {
        Fake { calls: RefCell::default(), fail, image: good_image }
    }

    /// An installed app (version "old") in a folder of its own.
    fn installed(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let d = crate::fake_server::tmp(&format!("mac-{name}"));
        let exe = d.join("Applications/TapKVM.app/Contents/MacOS/tapkvm-client");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "old").unwrap();
        (d.clone(), d.join("Applications/TapKVM.app"), exe)
    }

    fn names(d: &Path) -> Vec<String> {
        let mut v: Vec<_> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn only_an_app_in_a_folder_of_the_user_is_replaced() {
        let (d, app, exe) = installed("where");
        assert_eq!(replaceable(&exe), Some(app.clone()));
        assert_eq!(bundle_of(Path::new("/opt/tapkvm/tapkvm-client")), None);
        // On the disk image, or at the random path where macOS runs an app that was not moved yet.
        for not in ["/Volumes/TapKVM 1.4.0/TapKVM.app", "/private/var/folders/x/AppTranslocation/1-2/d/TapKVM.app"] {
            let exe = Path::new(not).join("Contents/MacOS/tapkvm-client");
            assert_eq!(bundle_of(&exe).as_deref(), Some(Path::new(not)));
            assert!(!right_place(Path::new(not)), "{not}");
            assert_eq!(replaceable(&exe), None, "{not}");
        }
        assert_eq!(replaceable(&d.join("missing/TapKVM.app/Contents/MacOS/tapkvm-client")), None, "a folder that cannot be written to");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_whole_app_is_replaced_from_the_image_and_the_old_one_kept() {
        let (d, app, exe) = installed("swap");
        // What a stopped update left.
        std::fs::create_dir_all(beside(&app, "new").join("Contents")).unwrap();
        std::fs::create_dir_all(old_of(&app).join("Contents")).unwrap();
        let f = fake("nothing fails");
        replace(Path::new("/dl/T.dmg"), &app, &d.join("mount"), &f).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(old_of(&app).join("Contents/MacOS/tapkvm-client")).unwrap(), "old");
        assert_eq!(names(app.parent().unwrap()), [".TapKVM-old.app", "TapKVM.app"], "nothing else is left");
        let (m, new) = (d.join("mount"), beside(&app, "new"));
        assert_eq!(
            *f.calls.borrow(),
            [
                format!("hdiutil attach -readonly -nobrowse -noautoopen -mountpoint {} /dl/T.dmg", m.display()),
                format!("ditto {} {}", m.join("TapKVM.app").display(), new.display()),
                format!("codesign --verify --deep --strict {}", new.display()),
                format!("hdiutil detach {}", m.display()),
            ]
        );
        // Back to the old one, as when the new one does not start.
        crate::update::go_back(&exe).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "old");
        assert_eq!(names(app.parent().unwrap()), ["TapKVM.app"]);
        assert!(crate::update::go_back(&exe).is_err(), "no older one");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_step_that_fails_leaves_the_app_as_it_was_and_no_image_mounted() {
        for fail in ["attach", "ditto", "codesign"] {
            let (d, app, exe) = installed("step");
            let f = fake(fail);
            assert!(replace(Path::new("/dl/T.dmg"), &app, &d.join("mount"), &f).is_err(), "{fail}");
            assert_eq!(std::fs::read_to_string(&exe).unwrap(), "old", "{fail}");
            assert_eq!(names(app.parent().unwrap()), ["TapKVM.app"], "{fail}");
            assert_eq!(f.calls.borrow().iter().any(|c| c.contains("detach")), fail != "attach", "{fail}");
            let _ = std::fs::remove_dir_all(&d);
        }
        // An image with a link in place of the app, or no app: refused.
        for image in [
            |m: &Path| {
                std::fs::create_dir_all(m).unwrap();
                std::os::unix::fs::symlink("/tmp", m.join("TapKVM.app")).unwrap();
            },
            |m: &Path| std::fs::create_dir_all(m).unwrap(),
        ] {
            let (d, app, exe) = installed("link");
            let f = Fake { image, ..fake("nothing fails") };
            assert!(replace(Path::new("/dl/T.dmg"), &app, &d.join("mount"), &f).unwrap_err().to_string().contains("no TapKVM.app"));
            assert_eq!(std::fs::read_to_string(&exe).unwrap(), "old");
            let _ = std::fs::remove_dir_all(&d);
        }
        // An image that does not detach is forced, and the update is still good.
        let (d, app, exe) = installed("busy");
        let f = fake("hdiutil detach /");
        replace(Path::new("/dl/T.dmg"), &app, &d.join("mount"), &f).unwrap();
        assert!(f.calls.borrow().last().unwrap().starts_with("hdiutil detach -force "));
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_app_that_cannot_be_replaced_leaves_the_last_step_to_the_person() {
        use crate::update::{Outcome, from_image};
        for (fail, theirs, left) in [("nothing fails", false, false), ("nothing fails", true, true), ("codesign", false, true)] {
            let (d, app, _) = installed("image");
            let dmg = d.join("T.dmg");
            std::fs::write(&dmg, "image").unwrap();
            let got = from_image(dmg.clone(), "open it".into(), "1.4.1".into(), &app, theirs, &fake(fail));
            let version = "1.4.1".to_string();
            if fail == "codesign" {
                assert_eq!(got, Outcome::Package { path: dmg.clone(), command: "open it".into(), version });
            } else {
                assert_eq!(got, Outcome::Restart { version });
            }
            assert_eq!(dmg.exists(), left, "{fail}: only our own download is deleted, and only when it is used");
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn a_tool_that_hangs_or_fails_is_an_error() {
        let a = |s: &'static str| [OsStr::new("-c"), OsStr::new(s)];
        assert!(System { limit: Duration::from_secs(20) }.run("sh", &a("exit 0")).is_ok());
        let e = System { limit: Duration::from_secs(20) }.run("sh", &a("echo no space >&2; exit 3")).unwrap_err().to_string();
        assert!(e.contains("sh") && e.contains("no space"), "{e}");
        let e = System { limit: Duration::from_millis(200) }.run("sh", &a("exec sleep 30")).unwrap_err().to_string();
        assert!(e.contains("no answer"), "{e}");
        assert!(System { limit: Duration::from_secs(1) }.run("/nonexistent/tool", &[]).is_err());
    }
}
