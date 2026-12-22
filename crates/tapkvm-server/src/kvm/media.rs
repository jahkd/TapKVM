//! Virtual media (DECISIONS.md D74): show a disk image or an ISO file to the
//! HDMI source as a USB drive or CD-ROM, so it can be booted, installed or
//! updated from it without anyone walking over with a USB stick.
//!
//! How it works: the USB gadget that is the keyboard and mouse (D44) gets a
//! third function, mass storage, with a removable drive that starts empty.
//! *Insert* puts an image file behind it, *Eject* takes it out; the source
//! sees a medium appear and disappear, like a card reader.
//!
//! * Needs the board's own USB device port (Pi Zero data port, an OTG port).
//!   An external keyboard/mouse adapter (D72) can't do it.
//! * Images live in one directory (`[kvm] media_dir`, default
//!   `<data dir>/media`), owned by the server. The root helper refuses any
//!   file outside it, a symlink, a file with a second name (hard link), or
//!   anything that isn't a regular file: the source must never be handed the
//!   SD card or a system file.
//! * The server could point the folder in its data folder at a folder of the
//!   system. So the helper opens an image with the rights of the service
//!   account, and shows only a file that the server could supply itself: see
//!   [`may_show`].
//! * A CD-ROM is always read-only. A disk can be writable: the source then
//!   changes the image file itself.
//!
//! This file is the image library and the rules; `netd_kvm.rs` adds the
//! function to the gadget and writes the drive's attributes.

use super::*;
use std::path::Path;

/// Name of the mass-storage function inside the gadget.
pub const FUNCTION: &str = "mass_storage.usb0";
/// Linux's CD-ROM emulation addresses at most 256 × 60 × 75 sectors of 2048 bytes.
pub const CDROM_MAX: u64 = 256 * 60 * 75 * 2048;
/// Space left free on the disk when an image is uploaded.
pub const KEEP_FREE: u64 = 200 * 1024 * 1024;

/// Where images are kept.
pub fn dir(cfg: &crate::config::Config) -> PathBuf {
    if cfg.kvm.media_dir.is_empty() { cfg.server.data_dir.join("media") } else { PathBuf::from(&cfg.kvm.media_dir) }
}

/// An image file name: 1–100 characters from letters, digits, space and
/// `. _ - + ( )`, not starting with a dot, ending in `.iso` or `.img`.
pub fn valid_name(n: &str) -> bool {
    let lower = n.to_ascii_lowercase();
    (5..=100).contains(&n.len())
        && !n.starts_with('.')
        && n.trim() == n
        && n.bytes().all(|b| b.is_ascii_alphanumeric() || b" ._-+()".contains(&b))
        && (lower.ends_with(".iso") || lower.ends_with(".img"))
}

/// `.iso` files are CD-ROMs unless the caller says otherwise.
pub fn is_iso(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".iso")
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Image {
    pub name: String,
    pub size: u64,
    /// Unix seconds.
    pub modified: i64,
}

/// Image files in the library, by name. Symlinks and odd names are left out.
pub fn list(dir: &Path) -> Vec<Image> {
    let mut v: Vec<Image> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let m = e.path().symlink_metadata().ok()?;
            (valid_name(&name) && m.is_file()).then(|| Image {
                name,
                size: m.len(),
                modified: m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0),
            })
        })
        .collect();
    v.sort_by_key(|i| i.name.to_lowercase());
    v
}

/// What the root helper knows about an image it opened.
#[cfg(unix)]
struct Opened {
    /// The file belongs to the service account.
    own_file: bool,
    /// The folder that was opened belongs to the service account.
    own_folder: bool,
    /// The file is on a disk or a share of its own, not on a system disk.
    mounted: bool,
    /// No folder on the way to the media folder belongs to the service
    /// account: only root can say where it leads (`[kvm] media_dir`).
    roots_choice: bool,
}

/// May the helper show this file to the source? The file was opened with the
/// rights of the service account, so the server can read it (and write it,
/// for a writable disk). That alone lets in world-readable system files, so
/// one of these must hold too:
/// * the service account owns the file (an upload);
/// * it owns the folder (a file that someone put there by hand);
/// * the file is on a mounted disk or share. vfat, exFAT and NFS report other
///   owners there, so the owner says nothing;
/// * root chose the folder in `config.toml`, outside the data folder.
#[cfg(unix)]
fn may_show(o: &Opened) -> bool {
    o.own_file || o.own_folder || o.mounted || o.roots_choice
}

/// Folders whose disks belong to the system, also when they are mounts.
#[cfg(unix)]
const SYSTEM_DISKS: &[&str] = &[
    "/",
    "/boot",
    "/boot/firmware",
    "/boot/efi",
    "/efi",
    "/usr",
    "/var",
    "/var/log",
    "/var/tmp",
    "/etc",
    "/opt",
    "/home",
    "/root",
    "/run",
    "/tmp",
    "/dev",
    "/dev/shm",
    "/proc",
    "/sys",
];

/// Does account `uid` own a folder above `dir` (as given, or with its links
/// followed)?
#[cfg(unix)]
fn owned_above(dir: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    let real = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    [dir, &real].iter().any(|d| d.ancestors().skip(1).any(|p| std::fs::metadata(p).is_ok_and(|m| m.uid() == uid)))
}

/// Run `f` with the file rights of the service account when this is root, and
/// as this process otherwise. `f` gets the account's user id. The change is
/// for one thread only, which ends after `f`: the kernel keeps file system ids
/// and groups per thread, and drops root's right to open any file with them.
#[cfg(unix)]
fn as_service<T: Send>(f: impl FnOnce(u32) -> Result<T, String> + Send) -> Result<T, String> {
    // SAFETY: geteuid(2) cannot fail.
    let me = unsafe { libc::geteuid() };
    if me != 0 {
        return f(me);
    }
    let name = crate::config::SERVICE_USER;
    // Tests run as root in containers that have no such account.
    #[cfg(test)]
    if crate::netd_admin::user(name).is_err() {
        return f(me);
    }
    as_account(name, f)
}

/// [`as_service`] on Linux, the only system with file rights for each thread.
#[cfg(target_os = "linux")]
fn as_account<T: Send>(name: &str, f: impl FnOnce(u32) -> Result<T, String> + Send) -> Result<T, String> {
    let acc = crate::netd_admin::user(name).map_err(|e| format!("{name}: {e}"))?;
    let groups = crate::netd_term::groups_of(name, acc.gid as _).map_err(|e| e.to_string())?;
    std::thread::scope(|s| {
        s.spawn(move || {
            #[cfg(any(target_arch = "arm", target_arch = "x86"))]
            const SETGROUPS: libc::c_long = libc::SYS_setgroups32;
            #[cfg(not(any(target_arch = "arm", target_arch = "x86")))]
            const SETGROUPS: libc::c_long = libc::SYS_setgroups;
            // SAFETY: the raw system calls change this thread only (libc's
            // setgroups changes all of them); `groups` outlives the call. An
            // invalid id (-1) changes nothing and returns the id in use.
            let ok = unsafe {
                libc::syscall(SETGROUPS, groups.len(), groups.as_ptr()) == 0 && {
                    libc::setfsgid(acc.gid as _);
                    libc::setfsuid(acc.uid as _);
                    libc::setfsgid(u32::MAX as _) as u32 == acc.gid && libc::setfsuid(u32::MAX as _) as u32 == acc.uid
                }
            };
            if ok { f(acc.uid) } else { Err(format!("the helper cannot use the rights of {name}")) }
        })
        .join()
        .unwrap_or_else(|_| Err("the check of the image stopped".into()))
    })
}

/// The root helper runs on Linux only: elsewhere root opens no image.
#[cfg(all(unix, not(target_os = "linux")))]
fn as_account<T: Send>(name: &str, _f: impl FnOnce(u32) -> Result<T, String> + Send) -> Result<T, String> {
    Err(format!("the helper cannot use the rights of {name} on this system"))
}

#[cfg(unix)]
/// The checks the **root helper** makes before it shows a file to the source.
/// Returns the image, open: the helper gives the drive this open file, never
/// the name again (1.1.7 audit), so the server, which owns the media folder,
/// can't swap the name for a link to a root file after the check. The file is
/// opened with the rights of the service account (`read_only`: to read), and
/// [`may_show`] decides on the open file (1.1.7 re-audit).
pub fn check_image(media_dir: &Path, name: &str, cdrom: bool, read_only: bool) -> Result<std::fs::File, String> {
    use std::os::unix::fs::MetadataExt;
    if !valid_name(name) {
        return Err("not an image name (letters, digits, spaces and . _ - + ( ), ending in .iso or .img)".into());
    }
    let (f, folder, uid) = as_service(|uid| open_image(media_dir, name, cdrom || read_only).map(|(f, d)| (f, d, uid)))?;
    let meta = f.metadata().map_err(|e| format!("{name}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("\"{name}\" is not a regular file"));
    }
    if meta.nlink() > 1 {
        return Err(format!("\"{name}\" has a second name (a hard link): copy the file into the folder instead"));
    }
    let on_system_disk = || SYSTEM_DISKS.iter().any(|p| std::fs::metadata(p).is_ok_and(|m| m.dev() == meta.dev()));
    let known = Opened {
        own_file: meta.uid() == uid,
        own_folder: folder.uid() == uid,
        mounted: !on_system_disk(),
        roots_choice: !owned_above(media_dir, uid),
    };
    if !may_show(&known) {
        return Err(format!("\"{name}\" is in a folder of the system: put the file in the media folder of TapKVM instead"));
    }
    if meta.len() == 0 {
        return Err(format!("\"{name}\" is empty"));
    }
    if cdrom && meta.len() >= CDROM_MAX {
        return Err(format!("\"{name}\" is too big for a CD-ROM (limit {} MB): insert it as a disk instead", CDROM_MAX / 1_000_000));
    }
    Ok(f)
}

/// Open image `name` inside `media_dir`; also what the folder is.
#[cfg(unix)]
fn open_image(media_dir: &Path, name: &str, read_only: bool) -> Result<(std::fs::File, std::fs::Metadata), String> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::OpenOptionsExt;
    // The directory itself may be a link (to a mounted disk); the file is
    // opened inside it and may not be a link (no `/` in a valid name).
    let dir = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(media_dir)
        .map_err(|e| format!("{}: {e}", media_dir.display()))?;
    let folder = dir.metadata().map_err(|e| format!("{}: {e}", media_dir.display()))?;
    let cname = std::ffi::CString::new(name).map_err(|_| "not an image name".to_string())?;
    let access = if read_only { libc::O_RDONLY } else { libc::O_RDWR };
    // SAFETY: `dir` is an open directory and `cname` a valid C string; the
    // descriptor returned is new and owned by the File below.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), cname.as_ptr(), access | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC) };
    if fd < 0 {
        let e = std::io::Error::last_os_error();
        return Err(match e.raw_os_error() {
            Some(libc::ENOENT) => format!("no image called \"{name}\""),
            Some(libc::ELOOP | libc::EISDIR) => format!("\"{name}\" is not a regular file"),
            Some(libc::EACCES | libc::EPERM | libc::EROFS) if !read_only => {
                format!("TapKVM cannot write \"{name}\": insert it read-only, or let the account {} write it", crate::config::SERVICE_USER)
            }
            Some(libc::EACCES | libc::EPERM) => {
                format!("TapKVM cannot read \"{name}\": let the account {} read it", crate::config::SERVICE_USER)
            }
            _ => format!("{name}: {e}"),
        });
    }
    // SAFETY: `fd` is a new descriptor that nothing else owns.
    Ok((unsafe { std::fs::File::from_raw_fd(fd) }, folder))
}

/// What is in the drive now.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Inserted {
    pub name: String,
    pub cdrom: bool,
    pub read_only: bool,
}

/// (the gadget has the drive, what is in it) read from configfs, which is
/// world-readable: the server needs no helper to look.
pub fn status(gadget_dir: &Path) -> (bool, Option<Inserted>) {
    let lun = gadget_dir.join("functions").join(FUNCTION).join("lun.0");
    let read = |f: &str| std::fs::read_to_string(lun.join(f)).ok().map(|s| s.trim().to_string());
    let Some(file) = read("file") else {
        return (false, None);
    };
    let name = Path::new(&file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let flag = |f: &str| read(f).as_deref() == Some("1");
    (true, (!file.is_empty()).then(|| Inserted { name, cdrom: flag("cdrom"), read_only: flag("ro") }))
}

#[cfg(unix)]
pub fn free_bytes(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs writes into the zeroed struct; c is a valid C string.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    Some(s.f_bavail as u64 * s.f_frsize as u64)
}
#[cfg(not(unix))]
pub fn free_bytes(_dir: &Path) -> Option<u64> {
    None
}

/// Make the library directory (private to the server).
pub fn ensure_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o750));
    }
    Ok(())
}

/// Receive an upload into the library. Written under a temporary name and
/// renamed when complete, so a broken upload never looks like an image.
/// `declared` is the Content-Length; the stream may not exceed it.
pub async fn save_upload<S, E>(dir: &Path, name: &str, declared: u64, overwrite: bool, mut body: S) -> Result<u64, String>
where
    S: futures_util::Stream<Item = Result<axum::body::Bytes, E>> + Unpin,
    E: std::fmt::Display,
{
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    if !valid_name(name) {
        return Err("name: letters, digits, spaces and . _ - + ( ), ending in .iso or .img".into());
    }
    if declared == 0 {
        return Err("the file is empty".into());
    }
    ensure_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let dest = dir.join(name);
    if dest.symlink_metadata().is_ok() && !overwrite {
        return Err(format!("\"{name}\" is already there (delete it first)"));
    }
    if let Some(free) = free_bytes(dir)
        && declared.saturating_add(KEEP_FREE) > free
    {
        return Err(format!(
            "not enough space: the file is {} MB, {} MB are free (and {} MB are kept free)",
            declared / 1_000_000,
            free / 1_000_000,
            KEEP_FREE / 1_000_000
        ));
    }
    let tmp = dir.join(format!(".{name}.part"));
    let res = async {
        let mut f = tokio::fs::File::create(&tmp).await.map_err(|e| e.to_string())?;
        let mut got = 0u64;
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(|e| format!("upload interrupted: {e}"))?;
            got += chunk.len() as u64;
            if got > declared {
                return Err("more data than announced".to_string());
            }
            f.write_all(&chunk).await.map_err(|e| e.to_string())?;
        }
        if got != declared {
            return Err(format!("upload incomplete: {got} of {declared} bytes"));
        }
        f.sync_all().await.map_err(|e| e.to_string())?;
        Ok(got)
    }
    .await;
    match res {
        Ok(n) => {
            tokio::fs::rename(&tmp, &dest).await.map_err(|e| e.to_string())?;
            Ok(n)
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            Err(e)
        }
    }
}

/// Delete an image from the library (never the one in the drive: the caller checks).
pub fn delete(dir: &Path, name: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err("not an image name".into());
    }
    let p = dir.join(name);
    match p.symlink_metadata() {
        Ok(m) if m.is_file() => std::fs::remove_file(&p).map_err(|e| e.to_string()),
        _ => Err(format!("no image called \"{name}\"")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = crate::testtmp::dir(&format!("media-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn image_names() {
        for ok in ["a.iso", "debian-13.1 (amd64).ISO", "rescue_disk+tools.img", "x.Img"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "",
            ".iso",
            ".hidden.iso",
            "a.txt",
            "iso",
            "../a.iso",
            "a/b.iso",
            "a\\b.iso",
            " a.iso",
            "a.iso ",
            "a\n.iso",
            "é.iso",
            "a.iso.part",
            &format!("{}.iso", "x".repeat(100)),
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
        assert!(is_iso("A.ISO") && !is_iso("a.img"));
    }

    #[test]
    fn the_library_lists_only_real_image_files() {
        let d = tmp("list");
        std::fs::write(d.join("b.img"), b"12345").unwrap();
        std::fs::write(d.join("A.iso"), b"1").unwrap();
        std::fs::write(d.join("notes.txt"), b"x").unwrap();
        std::fs::write(d.join(".upload.iso.part"), b"x").unwrap();
        std::fs::create_dir(d.join("dir.iso")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/passwd", d.join("link.iso")).unwrap();
        let l = list(&d);
        assert_eq!(l.iter().map(|i| (i.name.as_str(), i.size)).collect::<Vec<_>>(), [("A.iso", 1), ("b.img", 5)]);
        assert!(l[0].modified > 1_600_000_000);
        assert!(list(&d.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// What the root helper will and won't put behind the drive.
    #[cfg(unix)]
    #[test]
    fn only_regular_files_inside_the_media_folder_are_shown_to_the_source() {
        let d = tmp("check");
        std::fs::write(d.join("ok.iso"), b"data").unwrap();
        std::fs::write(d.join("empty.img"), b"").unwrap();
        std::fs::create_dir(d.join("dir.img")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", d.join("passwd.img")).unwrap();
        let outside = tmp("check-outside");
        std::fs::write(outside.join("secret.img"), b"s").unwrap();
        std::os::unix::fs::symlink(outside.join("secret.img"), d.join("secret.img")).unwrap();

        let mut ok = String::new();
        std::io::Read::read_to_string(&mut check_image(&d, "ok.iso", true, true).unwrap(), &mut ok).unwrap();
        assert_eq!(ok, "data");
        for (name, why) in [
            ("../etc/passwd", "not an image name"),
            ("/etc/passwd", "not an image name"),
            ("missing.iso", "no image called"),
            ("empty.img", "is empty"),
            ("dir.img", "not a regular file"),
            ("passwd.img", "not a regular file"),
            ("secret.img", "not a regular file"),
        ] {
            let e = check_image(&d, name, false, true).unwrap_err();
            assert!(e.contains(why), "{name}: {e}");
        }
        // The folder itself may be a link (a mounted disk), the files may not.
        let link = crate::testtmp::dir("media-dirlink");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&d, &link).unwrap();
        assert!(check_image(&link, "ok.iso", false, true).is_ok());
        let _ = std::fs::remove_file(&link);
        // CD-ROM size limit (a sparse file, no disk space used).
        let big = std::fs::File::create(d.join("big.iso")).unwrap();
        big.set_len(CDROM_MAX).unwrap();
        assert!(check_image(&d, "big.iso", true, true).unwrap_err().contains("too big for a CD-ROM"));
        assert!(check_image(&d, "big.iso", false, true).is_ok(), "fine as a disk");
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&outside);
    }

    /// Re-audit: a second name for a file (a hard link to a root file) is
    /// refused, whatever the folder.
    #[cfg(unix)]
    #[test]
    fn a_hard_link_is_never_shown_to_the_source() {
        let d = tmp("hardlink");
        std::fs::write(d.join("other.bin"), b"root's file").unwrap();
        std::fs::hard_link(d.join("other.bin"), d.join("a.img")).unwrap();
        let r = check_image(&d, "a.img", false, true);
        assert!(r.as_ref().is_err_and(|e| e.contains("hard link")), "{r:?}");
        std::fs::remove_file(d.join("other.bin")).unwrap();
        assert!(check_image(&d, "a.img", false, true).is_ok(), "one name");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Re-audit: a link from the server's data folder to a folder of the system
    /// shows nothing. Files that people put there, disks and shares, and a
    /// folder that root chose continue to work.
    #[cfg(unix)]
    #[test]
    fn only_files_the_server_could_supply_are_shown() {
        let o = |own_file, own_folder, mounted, roots_choice| may_show(&Opened { own_file, own_folder, mounted, roots_choice });
        assert!(!o(false, false, false, false), "a link to a folder of the system");
        assert!(o(true, false, false, false), "an upload");
        assert!(o(false, true, false, false), "a file put in the media folder by hand");
        assert!(o(false, false, true, false), "a USB disk or a share");
        assert!(o(false, false, false, true), "media_dir outside the data folder");
        // SAFETY: geteuid(2) cannot fail.
        let me = unsafe { libc::geteuid() };
        let d = tmp("above");
        assert!(owned_above(&d.join("media"), me), "below a folder of the account");
        assert!(!owned_above(Path::new("/usr/share"), 4_000_000), "a folder of root");
        std::os::unix::fs::symlink("/usr/share", d.join("media")).unwrap();
        assert!(owned_above(&d.join("media"), me), "a link in a folder of the account");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Re-audit: a writable disk needs a file that the service account can write.
    #[cfg(unix)]
    #[test]
    fn a_writable_disk_needs_a_file_the_account_can_write() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("writable");
        std::fs::write(d.join("a.img"), b"x").unwrap();
        std::fs::set_permissions(d.join("a.img"), std::fs::Permissions::from_mode(0o444)).unwrap();
        assert!(check_image(&d, "a.img", false, true).is_ok(), "read-only");
        // SAFETY: geteuid(2) cannot fail.
        if unsafe { libc::geteuid() } != 0 {
            let e = check_image(&d, "a.img", false, false).unwrap_err();
            assert!(e.contains("cannot write") && e.contains("read-only"), "{e}");
            std::fs::set_permissions(d.join("a.img"), std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(check_image(&d, "a.img", false, false).is_ok());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn drive_state_is_read_from_the_gadget() {
        let g = tmp("status");
        assert_eq!(status(&g), (false, None), "no drive in the gadget");
        let lun = g.join("functions").join(FUNCTION).join("lun.0");
        std::fs::create_dir_all(&lun).unwrap();
        std::fs::write(lun.join("file"), "\n").unwrap();
        assert_eq!(status(&g), (true, None), "drive present, empty");
        std::fs::write(lun.join("file"), "/var/lib/tapkvm/media/debian.iso\n").unwrap();
        std::fs::write(lun.join("cdrom"), "1\n").unwrap();
        std::fs::write(lun.join("ro"), "1\n").unwrap();
        assert_eq!(status(&g), (true, Some(Inserted { name: "debian.iso".into(), cdrom: true, read_only: true })));
        let _ = std::fs::remove_dir_all(&g);
    }

    #[tokio::test]
    async fn uploads_are_complete_or_not_there() {
        let d = tmp("upload");
        let body = |chunks: &[&'static [u8]]| {
            futures_util::stream::iter(
                chunks.iter().map(|c| Ok::<_, std::io::Error>(axum::body::Bytes::from_static(c))).collect::<Vec<_>>(),
            )
        };
        assert_eq!(save_upload(&d, "a.img", 6, false, body(&[b"abc", b"def"])).await, Ok(6));
        assert_eq!(std::fs::read(d.join("a.img")).unwrap(), b"abcdef");
        assert!(save_upload(&d, "a.img", 3, false, body(&[b"xyz"])).await.unwrap_err().contains("already there"));
        assert_eq!(save_upload(&d, "a.img", 3, true, body(&[b"xyz"])).await, Ok(3));
        assert!(save_upload(&d, "short.img", 10, false, body(&[b"abc"])).await.unwrap_err().contains("incomplete"));
        assert!(save_upload(&d, "long.img", 2, false, body(&[b"abc"])).await.unwrap_err().contains("more data"));
        assert!(save_upload(&d, "evil/../x.img", 1, false, body(&[b"a"])).await.is_err());
        assert!(save_upload(&d, "zero.img", 0, false, body(&[])).await.unwrap_err().contains("empty"));
        assert!(save_upload(&d, "huge.img", u64::MAX / 2, false, body(&[b"a"])).await.unwrap_err().contains("not enough space"));
        // Nothing half-written is left, and nothing but a.img exists.
        assert_eq!(list(&d).iter().map(|i| i.name.clone()).collect::<Vec<_>>(), ["a.img"]);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        assert!(delete(&d, "a.img").is_ok() && delete(&d, "a.img").is_err() && delete(&d, "../a.img").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
