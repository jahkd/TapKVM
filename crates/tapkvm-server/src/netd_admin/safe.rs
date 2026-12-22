//! Work folders and file writes of the root helper that the server cannot
//! redirect (1.2.0 re-audit).
//!
//! The server owns its data folder and its run folder. In both it can replace
//! a name with a link at any moment. So root keeps its own work files in a
//! folder that only root can enter ([`WorkDir`], [`private_dir`]). Root writes
//! into a folder of the server only through [`replace`]: a new file, made
//! exclusively, gets its owner and mode while it is open, then takes the name.

use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The helper's run folder (`RuntimeDirectory=tapkvm`, owned by root). Tests
/// have one of their own.
pub(crate) fn run_dir() -> PathBuf {
    #[cfg(test)]
    return crate::testtmp::dir("helper-run");
    #[cfg(not(test))]
    PathBuf::from(super::RUN_DIR)
}

/// A folder for one task, 0700, below [`run_dir`]. It goes away with the
/// value, on every way out of the task.
pub(crate) struct WorkDir(PathBuf);

impl WorkDir {
    pub fn new(what: &str) -> io::Result<WorkDir> {
        let base = run_dir();
        std::fs::create_dir_all(&base)?;
        let d = base.join(format!("{what}-{:016x}", rand::random::<u64>()));
        std::fs::DirBuilder::new().mode(0o700).create(&d)?;
        Ok(WorkDir(d))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Is `d` a real folder of this process's own user that no one else can enter?
pub(crate) fn is_private_dir(d: &Path) -> bool {
    // SAFETY: geteuid(2) cannot fail.
    let me = unsafe { libc::geteuid() };
    std::fs::symlink_metadata(d).is_ok_and(|m| m.is_dir() && m.uid() == me && m.mode() & 0o077 == 0)
}

/// Remove what is at `p`: a link itself (never its target), a file or a tree.
pub(crate) fn remove_any(p: &Path) -> io::Result<()> {
    let r = match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
        Err(e) => Err(e),
    };
    match r {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// Make `d` new and empty, 0700. What was there before is removed first.
pub(crate) fn private_dir(d: &Path) -> io::Result<()> {
    remove_any(d)?;
    if let Some(p) = d.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::DirBuilder::new().mode(0o700).create(d)?;
    if is_private_dir(d) { Ok(()) } else { Err(io::Error::other(format!("{} is not private", d.display()))) }
}

/// Open the regular file `p` for reading. A link, a FIFO or a device is refused.
pub(crate) fn open_regular(p: &Path) -> io::Result<std::fs::File> {
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(p)?;
    if !f.metadata()?.is_file() {
        return Err(io::Error::other(format!("{} is not a regular file", p.display())));
    }
    Ok(f)
}

/// Owner, group and permission bits of a file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Access {
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
}

impl Access {
    pub fn of(m: &std::fs::Metadata) -> Access {
        Access { uid: m.uid(), gid: m.gid(), mode: m.mode() & 0o777 }
    }
}

/// What the file at `p` gets when root writes it. In a folder of the service
/// account it belongs to that account. Elsewhere a file that exists keeps its
/// owner, and a new one belongs to the owner of the folder. A file that exists
/// keeps its permission bits; a new one, or one in place of a link, gets `mode`.
pub(crate) fn access_for(p: &Path, mode: u32) -> io::Result<Access> {
    let dir = std::fs::metadata(p.parent().unwrap_or(Path::new("/")))?;
    let old = std::fs::symlink_metadata(p).ok().filter(|m| m.is_file()).map(|m| Access::of(&m));
    let mode = old.map_or(mode, |o| o.mode);
    Ok(match old {
        Some(o) if dir.uid() == 0 => o,
        _ => Access { uid: dir.uid(), gid: dir.gid(), mode },
    })
}

/// Give `p` the content of `from`, whatever is at that name now: no link is
/// followed, and no file that exists is opened for writing.
pub(crate) fn replace(p: &Path, from: &mut dyn io::Read, a: Access) -> io::Result<()> {
    let dir = p.parent().ok_or_else(|| io::Error::other("no folder"))?;
    let tmp = dir.join(format!(".{:016x}.restore-tmp", rand::random::<u64>()));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(&tmp)?;
    let r = (|| {
        io::copy(from, &mut f)?;
        if let Err(e) = std::os::unix::fs::fchown(&f, Some(a.uid), Some(a.gid)) {
            // A disk without owners (vfat) refuses, but reports the right one.
            let m = f.metadata()?;
            if (m.uid(), m.gid()) != (a.uid, a.gid) {
                return Err(e);
            }
        }
        f.set_permissions(std::fs::Permissions::from_mode(a.mode))?;
        f.sync_all()?;
        std::fs::rename(&tmp, p)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_work_folder_is_private_and_goes_away() {
        let w = WorkDir::new("t").unwrap();
        let p = w.path().to_path_buf();
        assert!(p.starts_with(run_dir()) && is_private_dir(&p));
        std::fs::write(p.join("x"), "x").unwrap();
        drop(w);
        assert!(!p.exists());
    }

    #[test]
    fn a_private_folder_replaces_a_link_and_keeps_its_target() {
        let d = crate::testtmp::dir("safe-private");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("target")).unwrap();
        std::fs::write(d.join("target/keep"), "x").unwrap();
        symlink(d.join("target"), d.join("st")).unwrap();
        assert!(!is_private_dir(&d.join("st")));
        private_dir(&d.join("st")).unwrap();
        assert!(is_private_dir(&d.join("st")) && d.join("target/keep").exists());
        std::fs::set_permissions(d.join("st"), std::fs::Permissions::from_mode(0o750)).unwrap();
        assert!(!is_private_dir(&d.join("st")), "the group can enter");
    }

    #[test]
    fn a_write_replaces_the_name_and_leaves_nothing_behind() {
        let d = crate::testtmp::dir("safe-replace");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("victim"), "root").unwrap();
        for plant in ["sym", "hard"] {
            let t = d.join(plant);
            if plant == "sym" {
                symlink(d.join("victim"), &t).unwrap()
            } else {
                std::fs::hard_link(d.join("victim"), &t).unwrap()
            }
            replace(&t, &mut &b"new"[..], access_for(&t, 0o640).unwrap()).unwrap();
            assert_eq!(std::fs::read(&t).unwrap(), b"new");
            assert_eq!(std::fs::read(d.join("victim")).unwrap(), b"root", "{plant}");
        }
        assert_eq!(std::fs::symlink_metadata(d.join("sym")).unwrap().mode() & 0o777, 0o640);
        // The name is a folder: an error, and no work file stays.
        std::fs::create_dir_all(d.join("dir/in")).unwrap();
        let a = access_for(&d.join("dir"), 0o600).unwrap();
        assert!(replace(&d.join("dir"), &mut &b"new"[..], a).is_err());
        assert!(!std::fs::read_dir(&d).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with("restore-tmp")));
        assert!(open_regular(&d.join("dir")).is_err());
        symlink(d.join("victim"), d.join("l")).unwrap();
        assert!(open_regular(&d.join("l")).is_err());
    }
}
