//! Root side of USB drives as storage (DECISIONS.md D97), inside
//! `tapkvm-server netd`: lists USB block devices, writes and removes the mount
//! units [`crate::usb_storage`] builds, and creates storage folders
//! ([`crate::storage_locations`]) owned by the TapKVM service account.

use crate::netd_admin::{Res, user};
use crate::netd_tools::host::{self, run};
use crate::usb_storage::{MOUNT_ROOT, UNIT_DIR, UsbVolume, id_for, mount_point, mounts, unit_file, unit_name, valid_id};
use serde_json::json;
use std::path::{Path, PathBuf};

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// Is this block device on USB? (`/sys/block/sda` links into `…/usb…/`.)
fn on_usb(sys_block: &Path, name: &str) -> bool {
    std::fs::canonicalize(sys_block.join(name)).map(|p| p.to_string_lossy().contains("/usb")).unwrap_or(false)
}

/// `UUID`, `TYPE`, `LABEL` of a filesystem (`blkid -o export`).
async fn blkid(dev: &str) -> (String, String, String) {
    let out = run("blkid", &["-o", "export", &format!("/dev/{dev}")], 10).await.unwrap_or_default();
    let get = |k: &str| out.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap_or("").to_string();
    (get("UUID"), get("TYPE"), get("LABEL"))
}

/// Every filesystem on a USB drive, plus drives added earlier that are
/// unplugged now (`dev` empty), so they can be removed.
pub async fn list() -> Res {
    let sys = &host::path("/sys/block");
    let mi = crate::usb_storage::mounts(&read(host::path("/proc/self/mountinfo")));
    let mut vols: Vec<UsbVolume> = vec![];
    let mut names: Vec<String> =
        std::fs::read_dir(sys).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for disk in names.iter().filter(|n| n.starts_with("sd") && on_usb(sys, n)) {
        let model =
            format!("{} {}", read(sys.join(disk).join("device/vendor")), read(sys.join(disk).join("device/model"))).trim().to_string();
        let mut parts: Vec<String> = std::fs::read_dir(sys.join(disk))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|p| p.starts_with(disk.as_str()) && sys.join(disk).join(p).join("partition").exists())
            .collect();
        parts.sort();
        if parts.is_empty() {
            parts.push(disk.clone()); // a filesystem on the whole disk
        }
        for p in parts {
            let (uuid, fs, label) = blkid(&p).await;
            if fs.is_empty() {
                continue; // no filesystem (empty or unknown partition)
            }
            let size =
                read(sys.join(disk).join(if &p == disk { "size".to_string() } else { format!("{p}/size") })).parse::<u64>().unwrap_or(0)
                    * 512;
            let added = id_for(&uuid).is_ok_and(|id| host::path(UNIT_DIR).join(unit_name(&id)).exists());
            let mounted_at = mi.iter().find(|(src, _)| src == &format!("/dev/{p}")).map(|(_, at)| at.clone());
            let free_bytes = mounted_at.as_deref().and_then(|m| crate::storage_locations::space(m).0);
            vols.push(UsbVolume { dev: p, uuid, fs, label, model: model.clone(), size_bytes: size, added, mounted_at, free_bytes });
        }
    }
    // Added drives that aren't plugged in.
    for e in std::fs::read_dir(host::path(UNIT_DIR)).into_iter().flatten().flatten() {
        let f = e.file_name().to_string_lossy().into_owned();
        let Some(id) = f.strip_prefix("mnt-tapkvmusb-").and_then(|n| n.strip_suffix(".mount")) else { continue };
        if !valid_id(id) || vols.iter().any(|v| id_for(&v.uuid).ok().as_deref() == Some(id)) {
            continue;
        }
        let unit = read(e.path());
        let (uuid, label) = unit_names(&unit);
        let (uuid, label) = (uuid.unwrap_or(id).to_string(), label.unwrap_or("").to_string());
        vols.push(UsbVolume {
            dev: String::new(),
            uuid,
            fs: String::new(),
            label,
            model: String::new(),
            size_bytes: 0,
            added: true,
            mounted_at: None,
            free_bytes: None,
        });
    }
    Ok(json!({ "volumes": vols }))
}

/// Mount a USB filesystem for TapKVM, now and whenever it's plugged in.
pub async fn add(uuid: &str) -> Res {
    let id = id_for(uuid).map_err(anyhow::Error::msg)?;
    let listed = list().await?;
    let vols: Vec<UsbVolume> = serde_json::from_value(listed["volumes"].clone())?;
    let v = vols
        .into_iter()
        .find(|v| v.uuid == uuid && !v.dev.is_empty())
        .ok_or_else(|| anyhow::anyhow!("no USB drive with that filesystem is plugged in"))?;
    if let Some(at) = v.mounted_at.as_deref().filter(|at| !at.starts_with(MOUNT_ROOT)) {
        anyhow::bail!("this drive is already mounted at {at} by the system. Unmount it there first.");
    }
    let tapkvm = user(crate::config::SERVICE_USER).ok();
    let (uid, gid) = tapkvm.map(|u| (u.uid, u.gid)).unwrap_or((0, 0));
    let text = unit_file(&v, uid, gid).map_err(anyhow::Error::msg)?;
    let mp = host::path(&mount_point(&id));
    std::fs::create_dir_all(&mp)?;
    let unit = unit_name(&id);
    let _ = run("systemctl", &["stop", &unit], 60).await;
    crate::netd_shares::write_private(&host::path_str(&format!("{UNIT_DIR}/{unit}")), &text, 0o644)?;
    run("systemctl", &["daemon-reload"], 30).await?;
    run("systemctl", &["enable", &unit], 30).await?;
    if let Err(e) = run("systemctl", &["start", &unit], 60).await {
        let why = run("journalctl", &["-u", &unit, "-n", "5", "--no-pager", "-o", "cat"], 10).await.unwrap_or_default();
        anyhow::bail!("added, but mounting failed: {e} {}", why.trim());
    }
    // Owner-aware filesystems (ext4, …): TapKVM gets its own top folder to write in.
    let top = mp.join("tapkvm");
    if !matches!(v.fs.as_str(), "vfat" | "exfat" | "ntfs") {
        make_dir(&mp, &top)?;
    }
    Ok(json!({ "id": id, "mount_point": mount_point(&id), "mounted": true }))
}

/// The UUID and the label in a drive's mount unit.
fn unit_names(unit: &str) -> (Option<&str>, Option<&str>) {
    let of = |p: &str| unit.lines().find_map(|l| l.strip_prefix(p));
    (of("What=/dev/disk/by-uuid/"), of("Description=TapKVM USB drive "))
}

/// Stop using a USB drive: unmount it and forget it (files stay on the drive).
pub async fn remove(id: &str) -> Res {
    anyhow::ensure!(valid_id(id), "invalid drive id");
    let unit = unit_name(id);
    let file = host::path(&format!("{UNIT_DIR}/{unit}"));
    let text = read(&file);
    let (uuid, label) = unit_names(&text);
    // The page then says that the drive can be unplugged. So a drive that did
    // not unmount keeps its unit, as a share does (P-B7).
    if let Err(e) = run("systemctl", &["disable", "--now", &unit], 60).await
        && file.exists()
    {
        let _ = run("systemctl", &["enable", &unit], 30).await;
        anyhow::bail!("the drive could not be unmounted ({}), so it stays. Close what uses it and try again.", e.to_string().trim());
    }
    let mp = mount_point(id);
    let mountinfo = std::fs::read_to_string(host::path("/proc/self/mountinfo")).unwrap_or_default();
    if mounts(&mountinfo).iter().any(|(_, at)| *at == mp) {
        if file.exists() {
            let _ = run("systemctl", &["enable", &unit], 30).await;
        }
        anyhow::bail!("the drive is still mounted at {mp}, so it stays. Close what uses it and try again.");
    }
    let _ = std::fs::remove_file(&file);
    let _ = run("systemctl", &["daemon-reload"], 30).await;
    // Only removes the folder when it's empty (nothing mounted there).
    let _ = std::fs::remove_dir(host::path(&mp));
    Ok(json!({ "removed": id, "label": label.unwrap_or(""), "uuid": uuid.unwrap_or("") }))
}

/// Create `path` (and missing parents below `root`) for the TapKVM service
/// account. Refuses to follow a symbolic link anywhere below `root`.
fn make_dir(root: &Path, path: &Path) -> anyhow::Result<()> {
    // Only root can give folders away; elsewhere (tests, a manual run) the
    // folders stay the caller's, as before.
    let tapkvm = if crate::config::is_root() { user(crate::config::SERVICE_USER).ok().map(|u| (u.uid, u.gid)) } else { None };
    let mountinfo = std::fs::read_to_string(host::path("/proc/self/mountinfo")).unwrap_or_default();
    let fs = crate::usb_storage::fs_type_of(&mountinfo, path).unwrap_or_default();
    make_dir_with(root, path, tapkvm, &fs, &|p, uid, gid| std::os::unix::fs::chown(p, Some(uid), Some(gid)))
}

type Chown<'a> = &'a dyn Fn(&Path, u32, u32) -> std::io::Result<()>;

/// [`make_dir`] with the service account (`None`: there is none, as in a
/// container), the filesystem type and the `chown` given. Folders it makes
/// get the account as owner; folders named `tapkvm` and below that exist
/// already (made by an earlier TapKVM) are given to it too; other existing
/// folders are left as they are. In the end the account must be able to
/// write `path`, or the error says what to change.
fn make_dir_with(root: &Path, path: &Path, svc: Option<(u32, u32)>, fs: &str, chown: Chown) -> anyhow::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let rel = path.strip_prefix(root).map_err(|_| anyhow::anyhow!("{} is not inside {}", path.display(), root.display()))?;
    let mut cur = root.to_path_buf();
    let mut ours = false;
    let mut refused: Option<(PathBuf, std::io::Error)> = None;
    for c in rel.components() {
        cur.push(c);
        ours |= c.as_os_str() == "tapkvm";
        match std::fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() => anyhow::bail!("{} is a symbolic link", cur.display()),
            Ok(m) if !m.is_dir() => anyhow::bail!("{} exists and is not a folder", cur.display()),
            Ok(m) => {
                // An earlier TapKVM's folder that isn't the account's yet.
                if !(ours && svc.is_some_and(|(u, _)| m.uid() != u)) {
                    continue;
                }
            }
            Err(_) => {
                std::fs::create_dir(&cur)?;
                std::fs::set_permissions(&cur, std::fs::Permissions::from_mode(0o750))?;
            }
        }
        if let Some((uid, gid)) = svc
            && let Err(e) = chown(&cur, uid, gid)
        {
            // Ownerless filesystems (FAT) refuse chown; their mount already
            // gives TapKVM the files, which the check below sees.
            refused.get_or_insert((cur.clone(), e));
        }
    }
    let Some((uid, gid)) = svc else { return Ok(()) };
    let m = std::fs::metadata(path)?;
    if crate::writable::writable_for(m.mode(), m.uid(), m.gid(), uid, &[gid]) {
        return Ok(());
    }
    let user = crate::config::SERVICE_USER;
    let mut why = format!("{} is not writable by the {user} user (uid {uid})", path.display());
    if let Some((p, e)) = refused {
        why.push_str(&format!(": giving {} to it failed ({e})", p.display()));
    }
    if fs.starts_with("nfs") {
        why.push_str(&format!(
            ". The NFS server maps root to nobody (root_squash). Export the folder with all_squash,anonuid={uid},anongid={gid}, or make it writable for uid {uid}"
        ));
    } else if fs == "cifs" || fs == "smb3" {
        why.push_str(&format!(". Mount the share with uid={uid},gid={gid}."));
    } else {
        why.push_str(&format!(". Make it writable for uid {uid}, or choose another sub-folder."));
    }
    anyhow::bail!(why)
}

/// Create a storage folder (recordings, backups) inside one of the storage
/// locations, owned by the TapKVM service account.
pub async fn storage_dir(path: &str, data_dir: &Path) -> Res {
    storage_dir_in(path, data_dir, &crate::storage_locations::MOUNT_BASES.map(Path::new)).await
}

/// [`storage_dir`] with the mount roots given (tests). Nothing is made under
/// a share or drive that isn't mounted (P-B6): its mount point would be an
/// empty folder on the system disk.
pub async fn storage_dir_in(path: &str, data_dir: &Path, bases: &[&Path]) -> Res {
    let p = PathBuf::from(path);
    let mountinfo = std::fs::read_to_string(host::path("/proc/self/mountinfo")).unwrap_or_default();
    if let Some(why) = crate::storage_locations::not_mounted(&p, bases, &mountinfo) {
        anyhow::bail!(why);
    }
    let root = crate::storage_locations::root_of(&p, data_dir).map_err(anyhow::Error::msg)?;
    // This device's own location is a folder in TapKVM's data directory: a fresh
    // install doesn't have it yet, so make it (a drive or share must be there).
    let internal = crate::storage_locations::internal_root(data_dir);
    if root == internal && !root.exists() {
        make_dir(data_dir, &root)?;
    }
    anyhow::ensure!(root.is_dir(), "{} is not available (is the drive or share connected?)", root.display());
    make_dir(&root, &p)?;
    Ok(json!({ "path": path }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mountinfo_maps_devices_to_mount_points() {
        let mi = "36 25 8:1 / /mnt/tapkvmusb/abcd1234 rw,nosuid,nodev,noexec shared:1 - vfat /dev/sda1 rw,uid=990\n\
                  40 25 8:17 / /media/my\\040stick rw - exfat /dev/sdb1 rw\n\
                  22 1 179:2 / / rw - ext4 /dev/mmcblk0p2 rw\n";
        let m = crate::usb_storage::mounts(mi);
        assert!(m.contains(&("/dev/sda1".into(), "/mnt/tapkvmusb/abcd1234".into())));
        assert!(m.contains(&("/dev/sdb1".into(), "/media/my stick".into())), "spaces in mount points");
    }

    #[tokio::test]
    async fn this_devices_location_is_created_on_first_use() {
        let d = crate::testtmp::dir("usb-internal");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let want = crate::storage_locations::internal_root(&d).join("tapkvm/backups");
        storage_dir(&want.to_string_lossy(), &d).await.expect("fresh install: the folder is made");
        assert!(want.is_dir());
        // A drive that isn't there is still refused, not created.
        assert!(storage_dir("/mnt/tapkvmusb/not-plugged-in/tapkvm", &d).await.is_err());
    }

    /// A fake chown that records the call and, to stand for the new owner,
    /// opens the folder up (the test can't really give it to another uid).
    fn recording_chown(calls: &std::sync::Mutex<Vec<String>>, root: &Path) -> impl Fn(&Path, u32, u32) -> std::io::Result<()> {
        move |p, uid, _| {
            use std::os::unix::fs::PermissionsExt;
            calls.lock().unwrap().push(format!("{} {uid}", p.strip_prefix(root).unwrap().display()));
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o777))
        }
    }

    /// Item 5: the folders TapKVM makes belong to its service account, an
    /// earlier TapKVM's folders are fixed, others are left alone, and a share
    /// that refuses (NFS squashing root) gets a message saying what to change.
    #[test]
    fn storage_folders_belong_to_the_service_account() {
        let d = crate::testtmp::dir("usb-owner");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("drive/existing")).unwrap();
        let drive = d.join("drive");
        let calls = std::sync::Mutex::new(vec![]);
        // (1) Made now: one chown per folder made, none for the one that was there.
        make_dir_with(&drive, &drive.join("existing/tapkvm/rec"), Some((990, 990)), "ext4", &recording_chown(&calls, &drive)).unwrap();
        assert_eq!(*calls.lock().unwrap(), ["existing/tapkvm 990", "existing/tapkvm/rec 990"]);
        // (3) An earlier TapKVM's folder not owned by the account is fixed; a
        // folder of someone else's (not under "tapkvm") is not.
        calls.lock().unwrap().clear();
        std::fs::create_dir_all(drive.join("tapkvm/backups")).unwrap();
        std::fs::create_dir_all(drive.join("mine")).unwrap();
        make_dir_with(&drive, &drive.join("tapkvm/backups/new"), Some((990, 990)), "ext4", &recording_chown(&calls, &drive)).unwrap();
        assert_eq!(*calls.lock().unwrap(), ["tapkvm 990", "tapkvm/backups 990", "tapkvm/backups/new 990"]);
        calls.lock().unwrap().clear();
        make_dir_with(&drive, &drive.join("mine/rec"), Some((990, 990)), "ext4", &recording_chown(&calls, &drive)).unwrap();
        assert_eq!(*calls.lock().unwrap(), ["mine/rec 990"], "the user's own folder is left alone");
        // (2) The share refuses: what failed, and for NFS the export option.
        let eperm = |_: &Path, _: u32, _: u32| Err(std::io::Error::from_raw_os_error(libc::EPERM));
        let e = make_dir_with(&drive, &drive.join("nfs/tapkvm/rec"), Some((990, 990)), "nfs4", &eperm).unwrap_err().to_string();
        assert!(
            e.contains("not writable by the tapkvm user (uid 990)") && e.contains("giving") && e.contains("all_squash,anonuid=990"),
            "{e}"
        );
        let e = make_dir_with(&drive, &drive.join("smb/tapkvm"), Some((990, 990)), "cifs", &eperm).unwrap_err().to_string();
        assert!(e.contains("uid=990,gid=990") && !e.contains("all_squash"), "{e}");
        // FAT: chown refused, but the mount already gives the account the files.
        let fat = |p: &Path, _: u32, _: u32| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o777))?;
            Err(std::io::Error::from_raw_os_error(libc::EPERM))
        };
        make_dir_with(&drive, &drive.join("fat/tapkvm"), Some((990, 990)), "vfat", &fat).expect("writable all the same");
        // No service account (a container): made, nothing given.
        make_dir_with(&drive, &drive.join("plain/tapkvm"), None, "overlay", &eperm).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_filesystem_type_of_a_folder() {
        let mi = "22 1 179:2 / / rw - ext4 /dev/mmcblk0p2 rw\n\
                  50 22 0:44 / /mnt/tapkvmshare/nas rw - nfs4 nas:/export rw\n\
                  51 22 0:45 / /mnt/tapkvmshare/my\\040smb rw - cifs //pc/x rw\n";
        let t = |p: &str| crate::usb_storage::fs_type_of(mi, Path::new(p));
        assert_eq!(t("/mnt/tapkvmshare/nas/tapkvm/rec").as_deref(), Some("nfs4"));
        assert_eq!(t("/mnt/tapkvmshare/my smb/x").as_deref(), Some("cifs"));
        assert_eq!(t("/var/lib/tapkvm").as_deref(), Some("ext4"));
        assert_eq!(crate::usb_storage::fs_type_of("", Path::new("/x")), None);
    }

    #[test]
    fn storage_folders_never_follow_links() {
        let d = crate::testtmp::dir("usb-test");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("drive")).unwrap();
        std::os::unix::fs::symlink("/etc", d.join("drive/evil")).unwrap();
        assert!(make_dir(&d.join("drive"), &d.join("drive/evil/cron.d")).is_err(), "a link on the drive can't redirect the folder");
        make_dir(&d.join("drive"), &d.join("drive/tapkvm/recordings")).unwrap();
        assert!(d.join("drive/tapkvm/recordings").is_dir());
        assert!(make_dir(&d.join("drive"), Path::new("/etc/x")).is_err(), "only inside the drive");
        let _ = std::fs::remove_dir_all(&d);
    }
}
