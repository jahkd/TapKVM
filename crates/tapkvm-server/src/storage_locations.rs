//! Storage locations (DECISIONS.md D97): the places recordings and backups
//! can go, chosen in the admin page as a location plus a sub-folder.
//!
//! | Location | Folder |
//! |---|---|
//! | This device | `<data_dir>/storage` |
//! | Memory (recordings only, lost at restart) | `<runtime dir>/recordings` |
//! | A network share (D55) | `/mnt/tapkvm/<name>` |
//! | A USB drive added in TapKVM | `/mnt/tapkvmusb/<id>` |
//! | A drive the OS mounted itself | its mount point under `/media` or `/run/media` |
//!
//! A folder outside these is refused, so a setting can never point the root
//! helper at system folders (`/etc`, `/root`, …).

use serde::Serialize;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Location {
    /// `internal`, `ram`, `share:<name>`, `usb:<id>` or `media:<path>`.
    pub id: String,
    pub kind: &'static str,
    pub label: String,
    pub path: String,
    /// Mounted and present now.
    pub available: bool,
    pub free_bytes: Option<u64>,
    /// On the system disk and that disk wears (SD card, eMMC, unknown):
    /// recording there asks first (D142).
    pub wears: bool,
}

/// Free and total bytes of the filesystem holding `path`.
#[cfg(unix)]
pub fn space(path: &str) -> (Option<u64>, Option<u64>) {
    let Ok(c) = std::ffi::CString::new(path) else { return (None, None) };
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: valid C string and out-pointer.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0 {
        let bs = s.f_frsize as u64;
        (Some(s.f_bavail as u64 * bs), Some(s.f_blocks as u64 * bs))
    } else {
        (None, None)
    }
}
#[cfg(not(unix))]
pub fn space(_path: &str) -> (Option<u64>, Option<u64>) {
    (None, None)
}

/// Where TapKVM mounts network shares and USB drives itself: a folder below
/// one of these (`<base>/<name>/…`) is meant to be on that share or drive.
pub const MOUNT_BASES: [&str; 2] = [crate::shares::MOUNT_ROOT, crate::usb_storage::MOUNT_ROOT];

/// Is `p` a mount point: listed in the mount table (`/proc/self/mountinfo`
/// text), or on another file system than the folder that holds it?
pub fn is_mount_point(p: &Path, mountinfo: &str) -> bool {
    if crate::usb_storage::mounts(mountinfo).iter().any(|(_, at)| Path::new(at) == p) {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(a), Some(Ok(b))) = (std::fs::metadata(p), p.parent().map(std::fs::metadata)) {
            return a.dev() != b.dev();
        }
    }
    false
}

/// P-B6: a folder under one of `bases` can only be used while its share or
/// drive (`<base>/<name>`) is mounted; otherwise the mount point is an empty
/// folder on the system disk, which would quietly fill up instead. Why not,
/// or None (also for folders outside `bases`).
pub fn not_mounted(dir: &Path, bases: &[&Path], mountinfo: &str) -> Option<String> {
    let base = bases.iter().find(|b| dir.starts_with(b))?;
    let name = dir.strip_prefix(base).ok()?.components().next()?;
    let root = base.join(name);
    (!is_mount_point(&root, mountinfo)).then(|| format!("{} is not mounted", name.as_os_str().to_string_lossy()))
}

/// [`not_mounted`] with this machine's mount roots and mount table.
pub fn check_mounted(dir: &Path) -> Result<(), String> {
    let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let bases = MOUNT_BASES.map(Path::new);
    not_mounted(dir, &bases, &mountinfo).map_or(Ok(()), Err)
}
pub fn internal_root(data_dir: &Path) -> PathBuf {
    data_dir.join("storage")
}

pub fn ram_root() -> PathBuf {
    crate::app::runtime_dir().join("recordings")
}

/// Check one sub-folder name: letters, digits, `.`, `_`, `-` and spaces; not
/// `.`/`..`, not hidden, at most 64 characters.
fn ok_part(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && !s.starts_with('.')
        && !s.starts_with(' ')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' '))
}

/// The location root a folder belongs to, or why it can't be used.
pub fn root_of(path: &Path, data_dir: &Path) -> Result<PathBuf, String> {
    let s = path.to_string_lossy();
    if !path.is_absolute() || s.chars().any(|c| c.is_control()) {
        return Err("choose a storage location and a sub-folder".into());
    }
    if path.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return Err("a folder cannot contain . or ..".into());
    }
    let fixed: [PathBuf; 2] = [internal_root(data_dir), ram_root()];
    for r in fixed {
        if path.starts_with(&r) {
            return check_rest(path, &r);
        }
    }
    // One level below these is the mount point of a share or drive.
    for base in [crate::shares::MOUNT_ROOT, crate::usb_storage::MOUNT_ROOT] {
        if let Ok(rest) = path.strip_prefix(base) {
            let name = rest.components().next().ok_or("choose a share or drive, not the folder that holds them")?;
            let r = Path::new(base).join(name);
            return check_rest(path, &r);
        }
    }
    // Drives the OS mounted: their own mount point.
    for base in ["/media", "/run/media"] {
        if path.starts_with(base) {
            let mi = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
            let r = crate::usb_storage::mounts(&mi)
                .into_iter()
                .map(|(_, at)| PathBuf::from(at))
                .filter(|at| at.starts_with(base) && path.starts_with(at))
                .max_by_key(|at| at.components().count())
                .ok_or("that folder is not on a mounted drive")?;
            return check_rest(path, &r);
        }
    }
    Err("choose one of the storage locations (this device, a network share or a USB drive)".into())
}

fn check_rest(path: &Path, root: &Path) -> Result<PathBuf, String> {
    let rest = path.strip_prefix(root).map_err(|e| e.to_string())?;
    for c in rest.components() {
        let Component::Normal(n) = c else { return Err("invalid sub-folder".into()) };
        if !ok_part(&n.to_string_lossy()) {
            return Err(format!("sub-folder names may use letters, digits, spaces, . _ - (not \"{}\")", n.to_string_lossy()));
        }
    }
    if rest.components().count() > 8 {
        return Err("sub-folder is nested too deep".into());
    }
    Ok(root.to_path_buf())
}

/// Every location, for the page. Shares and USB drives come from the root
/// helper's status; without it only this device and memory are listed.
pub async fn list(app: &crate::app::App) -> Vec<Location> {
    let free = |p: &Path| space(&p.to_string_lossy()).0;
    let internal = internal_root(&app.cfg.server.data_dir);
    let mut out = vec![
        Location {
            id: "internal".into(),
            kind: "internal",
            label: "This device".into(),
            path: internal.to_string_lossy().into(),
            available: true,
            free_bytes: free(&app.cfg.server.data_dir),
            wears: crate::recording::wear_risk(&internal).is_some(),
        },
        Location {
            id: "ram".into(),
            kind: "ram",
            label: "Memory (recordings only, lost at restart)".into(),
            path: ram_root().to_string_lossy().into(),
            available: true,
            free_bytes: free(&crate::app::runtime_dir()),
            wears: false,
        },
    ];
    let shares = crate::api::hardware::shares_list(app);
    let names: Vec<String> = shares.iter().map(|s| s.name.clone()).collect();
    let status = if app.netd.enabled() && !names.is_empty() {
        app.netd.request(&crate::netctl::NetdRequest::ShareStatus { names }).await.ok().filter(|r| r.ok).map(|r| r.data).unwrap_or_default()
    } else {
        serde_json::Value::Null
    };
    for s in &shares {
        let st = &status[&s.name];
        out.push(Location {
            id: format!("share:{}", s.name),
            kind: "share",
            label: format!("Network share {} ({})", s.name, s.what().replace("\\x20", " ")),
            path: s.mount_point(),
            available: st["mounted"].as_bool().unwrap_or(false),
            free_bytes: st["free_bytes"].as_u64(),
            wears: false,
        });
    }
    if app.netd.enabled()
        && let Ok(r) = app.netd.request(&crate::netctl::NetdRequest::UsbList).await
        && r.ok
    {
        let vols: Vec<crate::usb_storage::UsbVolume> = serde_json::from_value(r.data["volumes"].clone()).unwrap_or_default();
        for v in vols {
            let Ok(id) = crate::usb_storage::id_for(&v.uuid) else { continue };
            let mp = crate::usb_storage::mount_point(&id);
            if v.added {
                let name = if v.label.is_empty() { v.model.clone() } else { v.label.clone() };
                out.push(Location {
                    id: format!("usb:{id}"),
                    kind: "usb",
                    label: format!("USB drive {}", if name.is_empty() { id.clone() } else { name }),
                    available: v.mounted_at.as_deref() == Some(mp.as_str()),
                    path: mp,
                    free_bytes: v.free_bytes,
                    wears: false,
                });
            } else if let Some(at) = v.mounted_at.filter(|at| at.starts_with("/media") || at.starts_with("/run/media")) {
                out.push(Location {
                    id: format!("media:{at}"),
                    kind: "media",
                    label: format!("Drive mounted by the system ({at})"),
                    path: at,
                    available: true,
                    free_bytes: v.free_bytes,
                    wears: false,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_folders_inside_a_location_are_accepted() {
        let data = Path::new("/var/lib/tapkvm");
        assert_eq!(root_of(Path::new("/var/lib/tapkvm/storage/backups"), data).unwrap(), Path::new("/var/lib/tapkvm/storage"));
        assert_eq!(root_of(Path::new("/mnt/tapkvm/nas/tapkvm/recordings"), data).unwrap(), Path::new("/mnt/tapkvm/nas"));
        assert_eq!(root_of(Path::new("/mnt/tapkvmusb/abcd1234/backups"), data).unwrap(), Path::new("/mnt/tapkvmusb/abcd1234"));
        for bad in [
            "/etc/cron.d",
            "/root",
            "/var/lib/tapkvm/tapkvm.db",
            "/var/lib/tapkvm/storage/../tapkvm.db",
            "relative/dir",
            "/mnt/tapkvm",
            "/mnt/tapkvm/nas/.ssh",
            "/mnt/tapkvm/nas/a\nb",
        ] {
            assert!(root_of(Path::new(bad), data).is_err(), "{bad}");
        }
    }
}
