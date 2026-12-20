//! The folders the server writes to, and the systemd sandbox that must allow
//! them (external audit OS-1, D106).
//!
//! `tapkvm-server.service` runs with `ProtectSystem=strict`: everything is
//! read-only except its `ReadWritePaths=`. The unit lists the defaults
//! (`/var/lib/tapkvm`, `/media`, `/mnt`, `/run/media`), but `server.data_dir` and
//! `kvm.media_dir` can point elsewhere. The installer therefore runs
//! `tapkvm-server writable-paths --install`, which writes a drop-in from this
//! config; at start the server checks each folder really is writable and
//! records a warning in the audit trail if one isn't.

use crate::config::Config;
use std::path::{Path, PathBuf};

/// Folders the unit always allows (deploy/tapkvm-server.service).
const IN_UNIT: &[&str] = &["/var/lib/tapkvm", "/media", "/mnt", "/run/media"];

/// The drop-in the installer writes.
pub const DROP_IN: &str = "/etc/systemd/system/tapkvm-server.service.d/50-writable-paths.conf";

/// Every folder the server itself writes, from the config.
pub fn folders(cfg: &Config) -> Vec<PathBuf> {
    let mut v = vec![cfg.server.data_dir.clone(), crate::kvm::media::dir(cfg)];
    v.dedup();
    v
}

/// The ones the unit doesn't already allow (not under a folder in [`IN_UNIT`]).
pub fn extra(cfg: &Config) -> Vec<PathBuf> {
    folders(cfg).into_iter().filter(|p| !IN_UNIT.iter().any(|base| p.starts_with(base))).collect()
}

/// The drop-in text; `-` = don't fail if the folder doesn't exist yet.
pub fn drop_in(extra: &[PathBuf]) -> String {
    let mut s = String::from("# Written by `tapkvm-server writable-paths --install` from /etc/tapkvm/config.toml (D106).\n[Service]\n");
    for p in extra {
        s.push_str(&format!("ReadWritePaths=-{}\n", p.display()));
    }
    s
}

/// Can this process create a file in `dir`? (`None` if it doesn't exist.)
pub fn writable(dir: &Path) -> Option<bool> {
    if !dir.is_dir() {
        return None;
    }
    let probe = dir.join(format!(".tapkvm-write-check-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    Some(ok)
}

/// May this process create files in `dir`, by its permissions and mount
/// (read-only filesystems included)? Writes nothing, so it can be asked on
/// every page refresh without wearing the disk.
#[cfg(unix)]
pub fn may_write(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return false };
    // SAFETY: a valid C string; access only reads.
    unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}
#[cfg(not(unix))]
pub fn may_write(dir: &Path) -> bool {
    std::fs::metadata(dir).is_ok_and(|m| !m.permissions().readonly())
}

#[cfg(unix)]
/// May user `uid` (groups `gids`) create files in a folder with permission
/// bits `mode` owned by `owner`:`group`? The root helper asks this for the
/// service account; root itself may always.
pub fn writable_for(mode: u32, owner: u32, group: u32, uid: u32, gids: &[u32]) -> bool {
    let wx = |shift: u32| (mode >> shift) & 0o3 == 0o3;
    if uid == 0 {
        return true;
    }
    if uid == owner {
        return wx(6);
    }
    if gids.contains(&group) {
        return wx(3);
    }
    wx(0)
}

/// At start: warn (log and audit trail) about any configured folder the
/// server can't write, with the command that fixes it.
pub fn check_at_start(cfg: &Config, db: &crate::db::Db) {
    for p in folders(cfg) {
        if writable(&p) == Some(false) {
            let what = format!(
                "{} is not writable by TapKVM (systemd sandbox or permissions). As root, run `tapkvm-server writable-paths --install` and restart",
                p.display()
            );
            tracing::error!("{what}");
            let _ = db.audit("system", "", "system.folder_not_writable", &what, "error");
        }
    }
}

/// `tapkvm-server writable-paths [--install]`.
pub fn command(cfg: &Config, install: bool) -> anyhow::Result<()> {
    let extra = extra(cfg);
    if !install {
        for p in folders(cfg) {
            println!("{}{}", p.display(), if extra.contains(&p) { "  (needs the drop-in)" } else { "" });
        }
        return Ok(());
    }
    anyhow::ensure!(crate::config::is_root(), "--install needs root");
    if extra.is_empty() {
        let _ = std::fs::remove_file(DROP_IN);
        println!("all folders are inside the unit's defaults. No drop-in needed");
    } else {
        std::fs::create_dir_all(Path::new(DROP_IN).parent().unwrap_or(Path::new("/")))?;
        std::fs::write(DROP_IN, drop_in(&extra))?;
        println!("wrote {DROP_IN}");
    }
    let _ = std::process::Command::new("systemctl").arg("daemon-reload").status();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_may_write_a_folder() {
        const SVC: u32 = 990;
        for (mode, owner, group, uid, gids, want, why) in [
            (0o755, 0, 0, SVC, vec![SVC], false, "root's 0755 folder"),
            (0o775, 0, SVC, SVC, vec![SVC], true, "group-writable, service group"),
            (0o775, 0, 4, SVC, vec![SVC], false, "group-writable, another group"),
            (0o777, 0, 0, SVC, vec![], true, "everyone"),
            (0o555, SVC, SVC, SVC, vec![SVC], false, "its own read-only folder"),
            (0o750, SVC, SVC, SVC, vec![SVC], true, "its own folder"),
            (0o750, 65534, 65534, SVC, vec![SVC], false, "made by root on an NFS export that squashes root (nobody)"),
            (0o733, SVC, 0, SVC, vec![], true, "write and enter, no listing"),
            (0o655, SVC, SVC, SVC, vec![SVC], false, "write without enter (x) is no write"),
            (0o500, 0, 0, 0, vec![0], true, "root"),
        ] {
            assert_eq!(writable_for(mode, owner, group, uid, &gids), want, "{why}");
        }
    }

    #[test]
    fn only_folders_outside_the_unit_need_the_drop_in() {
        let mut cfg = Config::default();
        cfg.server.data_dir = "/var/lib/tapkvm".into();
        cfg.kvm.media_dir = String::new();
        assert!(extra(&cfg).is_empty(), "defaults: nothing extra");
        cfg.kvm.media_dir = "/srv/images".into();
        cfg.server.data_dir = "/data/tapkvm".into();
        let e = extra(&cfg);
        assert_eq!(e, vec![PathBuf::from("/data/tapkvm"), PathBuf::from("/srv/images")]);
        let d = drop_in(&e);
        assert!(d.contains("[Service]\nReadWritePaths=-/data/tapkvm\nReadWritePaths=-/srv/images\n"), "{d}");
        cfg.kvm.media_dir = "/media/usb1/images".into();
        assert_eq!(extra(&cfg), vec![PathBuf::from("/data/tapkvm")], "under /media: the unit allows it");
    }

    #[test]
    fn writability_is_tested_for_real() {
        let d = crate::testtmp::dir("writable");
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(writable(&d), None, "missing folder");
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(writable(&d), Some(true));
        assert!(std::fs::read_dir(&d).unwrap().next().is_none(), "the probe file is removed");
    }
}
