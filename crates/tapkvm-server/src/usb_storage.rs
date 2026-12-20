//! USB drives as storage (DECISIONS.md D97): the pure part, with no root
//! access. The root helper ([`crate::netd_usb`]) lists USB block devices and
//! writes the systemd mount units this module builds; the server lists them
//! as storage locations next to network shares.
//!
//! A drive is mounted by its filesystem UUID at `/mnt/tapkvmusb/<id>`, where
//! `<id>` is the UUID lowercased without dashes, so the mount unit name needs
//! no systemd escaping. Options always include `nosuid,nodev,noexec` (nothing
//! on the drive can run or act as a device) and `nofail` (an unplugged drive
//! never blocks booting). A drive that was added is mounted again whenever it
//! is plugged in, also after a restart.

use serde::{Deserialize, Serialize};

/// Where USB drives are mounted.
pub const MOUNT_ROOT: &str = "/mnt/tapkvmusb";
#[cfg(unix)]
/// Where the mount units go.
pub const UNIT_DIR: &str = "/etc/systemd/system";

#[cfg(unix)]
/// Filesystems TapKVM mounts, and the mount type for each. Others (swap, LVM,
/// encrypted volumes, ISO images) are listed but can't be added.
pub const FILESYSTEMS: &[(&str, &str)] = &[
    ("vfat", "vfat"),
    ("exfat", "exfat"),
    ("ntfs", "ntfs3"),
    ("ext4", "ext4"),
    ("ext3", "ext3"),
    ("ext2", "ext2"),
    ("btrfs", "btrfs"),
    ("xfs", "xfs"),
];

#[cfg(unix)]
/// Filesystems without Unix owners: files are given to the TapKVM service account.
fn ownerless(fs: &str) -> bool {
    matches!(fs, "vfat" | "exfat" | "ntfs")
}

/// One filesystem on a USB drive, as the root helper reports it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsbVolume {
    /// Kernel name (`sda1`).
    pub dev: String,
    pub uuid: String,
    /// Filesystem type as `blkid` reports it (`vfat`, `ext4`, …).
    pub fs: String,
    #[serde(default)]
    pub label: String,
    /// Drive maker and model, if the kernel knows them.
    #[serde(default)]
    pub model: String,
    pub size_bytes: u64,
    /// Added in TapKVM (has a mount unit).
    #[serde(default)]
    pub added: bool,
    /// Where it is mounted now, if anywhere.
    #[serde(default)]
    pub mounted_at: Option<String>,
    #[serde(default)]
    pub free_bytes: Option<u64>,
}

/// Mount point of each mounted block device, from `/proc/self/mountinfo`
/// (`… <mount point> … - <type> <source> …`; spaces are written `\040`).
pub fn mounts(mountinfo: &str) -> Vec<(String, String)> {
    mountinfo
        .lines()
        .filter_map(|l| {
            let (left, right) = l.split_once(" - ")?;
            let at = left.split(' ').nth(4)?;
            let src = right.split(' ').nth(1)?;
            Some((src.to_string(), at.replace("\\040", " ")))
        })
        .collect()
}

#[cfg(unix)]
/// The filesystem type of the mount holding `path` (the longest mount point
/// above it), from `/proc/self/mountinfo` text: `nfs4`, `cifs`, `vfat`, …
pub fn fs_type_of(mountinfo: &str, path: &std::path::Path) -> Option<String> {
    mountinfo
        .lines()
        .filter_map(|l| {
            let (left, right) = l.split_once(" - ")?;
            let at = left.split(' ').nth(4)?.replace("\\040", " ");
            let fs = right.split(' ').next()?;
            path.starts_with(&at).then(|| (at.len(), fs.to_string()))
        })
        .max_by_key(|(n, _)| *n)
        .map(|(_, fs)| fs)
}

/// The mount id for a filesystem UUID: lowercase letters and digits only.
pub fn id_for(uuid: &str) -> Result<String, String> {
    let id: String = uuid.chars().filter(|c| *c != '-').collect::<String>().to_ascii_lowercase();
    if (4..=40).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(id)
    } else {
        Err(format!("not a filesystem UUID TapKVM can use: {uuid}"))
    }
}

/// Is `id` one TapKVM could have made (used before touching files named after it)?
pub fn valid_id(id: &str) -> bool {
    (4..=40).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

pub fn mount_point(id: &str) -> String {
    format!("{MOUNT_ROOT}/{id}")
}

#[cfg(unix)]
pub fn unit_name(id: &str) -> String {
    format!("mnt-tapkvmusb-{id}.mount")
}

#[cfg(unix)]
/// The mount type for a filesystem, if TapKVM mounts it.
pub fn mount_type(fs: &str) -> Option<&'static str> {
    FILESYSTEMS.iter().find(|(f, _)| *f == fs).map(|(_, t)| *t)
}

#[cfg(unix)]
/// The systemd mount unit for a volume. `uid`/`gid`: the TapKVM service account.
pub fn unit_file(v: &UsbVolume, uid: u32, gid: u32) -> Result<String, String> {
    let id = id_for(&v.uuid)?;
    let ty =
        mount_type(&v.fs).ok_or_else(|| format!("{} drives cannot be used (supported: FAT, exFAT, NTFS, ext2/3/4, Btrfs, XFS)", v.fs))?;
    let mut opts = vec!["rw".to_string(), "nosuid".into(), "nodev".into(), "noexec".into(), "noatime".into(), "nofail".into()];
    if ownerless(&v.fs) {
        opts.extend([format!("uid={uid}"), format!("gid={gid}"), "fmask=0117".into(), "dmask=0007".into()]);
    }
    // Wait briefly for the drive at boot instead of the default 90 s.
    opts.push("x-systemd.device-timeout=10s".into());
    Ok(format!(
        "# Written by TapKVM (System → Storage & backup → USB drives, DECISIONS.md D97). Do not edit: the admin page rewrites it.\n\
         [Unit]\nDescription=TapKVM USB drive {label}\n\n\
         [Mount]\nWhat=/dev/disk/by-uuid/{uuid}\nWhere={where_}\nType={ty}\nOptions={opts}\nTimeoutSec=30\n\n\
         [Install]\nWantedBy=multi-user.target\n",
        label = if v.label.is_empty() { &id } else { &v.label }.replace(['\n', '\r'], " "),
        uuid = v.uuid,
        where_ = mount_point(&id),
        opts = opts.join(","),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vol(fs: &str, uuid: &str) -> UsbVolume {
        UsbVolume {
            dev: "sda1".into(),
            uuid: uuid.into(),
            fs: fs.into(),
            label: "STICK".into(),
            model: String::new(),
            size_bytes: 1,
            added: false,
            mounted_at: None,
            free_bytes: None,
        }
    }

    #[test]
    fn ids_are_safe_file_and_unit_names() {
        assert_eq!(id_for("ABCD-1234").unwrap(), "abcd1234");
        assert_eq!(id_for("0b1e7e6c-4c9a-4f0e-9d3a-2f6a1b2c3d4e").unwrap(), "0b1e7e6c4c9a4f0e9d3a2f6a1b2c3d4e");
        for bad in ["", "../etc", "abc", "zzzz-zzzz", "abcd/1234", "abcd 1234"] {
            assert!(id_for(bad).is_err(), "{bad}");
        }
        assert!(valid_id("abcd1234") && !valid_id("ABCD1234") && !valid_id("abcd-1234") && !valid_id(".."));
        assert_eq!(unit_name("abcd1234"), "mnt-tapkvmusb-abcd1234.mount");
    }

    #[test]
    fn mounts_never_allow_programs_devices_or_blocking_boot() {
        let u = unit_file(&vol("ext4", "0b1e7e6c-4c9a-4f0e-9d3a-2f6a1b2c3d4e"), 990, 990).unwrap();
        for o in ["nosuid", "nodev", "noexec", "nofail"] {
            assert!(u.contains(o), "{o}");
        }
        assert!(u.contains("What=/dev/disk/by-uuid/0b1e7e6c-4c9a-4f0e-9d3a-2f6a1b2c3d4e"));
        assert!(u.contains("Where=/mnt/tapkvmusb/0b1e7e6c4c9a4f0e9d3a2f6a1b2c3d4e"));
        assert!(!u.contains("uid="), "ext4 keeps its own owners");
        let f = unit_file(&vol("vfat", "ABCD-1234"), 990, 991).unwrap();
        assert!(f.contains("Type=vfat") && f.contains("uid=990") && f.contains("gid=991"), "FAT files belong to TapKVM");
        assert!(unit_file(&vol("ntfs", "ABCD-1234"), 1, 1).unwrap().contains("Type=ntfs3"));
        assert!(unit_file(&vol("crypto_LUKS", "ABCD-1234"), 1, 1).is_err());
        assert!(unit_file(&vol("swap", "ABCD-1234"), 1, 1).is_err());
    }

    #[test]
    fn a_label_cannot_add_lines_to_the_unit() {
        let mut v = vol("vfat", "ABCD-1234");
        v.label = "X\n[Service]\nExecStart=/bin/sh".into();
        let u = unit_file(&v, 1, 1).unwrap();
        assert!(!u.lines().any(|l| l == "[Service]" || l.starts_with("ExecStart")), "the label added a line to the unit");
    }
}
