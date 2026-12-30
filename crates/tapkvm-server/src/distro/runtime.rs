//! What the running system actually provides (ROADMAP 3.7a, D136), next to
//! what its OS profile says: the init system, NetworkManager, GNU tar and the
//! mandatory access control. The root helper refuses a job whose tool is
//! missing with one clear sentence instead of failing halfway, and the page,
//! the security checks and `tapkvm-server os runtime` show the same facts.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Runtime {
    /// systemd is the init system (its run folder, or at least `systemctl`).
    pub systemd: bool,
    /// `nmcli` is installed (NetworkManager does Wi-Fi and the hotspot).
    pub network_manager: bool,
    /// `tar` is GNU tar (backups use `--transform`; BusyBox tar has none).
    pub gnu_tar: bool,
    /// `selinux-enforcing`, `selinux-permissive`, `apparmor` or `none`.
    pub mac: String,
    /// `restorecon` is installed (needed only with SELinux).
    pub restorecon: bool,
}

fn on_path(dirs: &[PathBuf], exe: &str) -> bool {
    dirs.iter().any(|d| d.join(exe).is_file())
}

/// Pure: from a root folder (`/` or a test tree), the `PATH` folders and the
/// first line of `tar --version`.
pub fn assess(root: &Path, path: &[PathBuf], tar_version: &str) -> Runtime {
    let r = |p: &str| root.join(p.trim_start_matches('/'));
    let mac = match std::fs::read_to_string(r("/sys/fs/selinux/enforce")).map(|s| s.trim().to_string()) {
        Ok(s) if s == "1" => "selinux-enforcing".to_string(),
        Ok(_) => "selinux-permissive".to_string(),
        Err(_) if std::fs::read_to_string(r("/sys/module/apparmor/parameters/enabled")).is_ok_and(|s| s.trim() == "Y") => {
            "apparmor".to_string()
        }
        Err(_) => "none".to_string(),
    };
    Runtime {
        systemd: r("/run/systemd/system").is_dir() || on_path(path, "systemctl"),
        network_manager: on_path(path, "nmcli"),
        gnu_tar: tar_version.contains("GNU tar"),
        restorecon: on_path(path, "restorecon"),
        mac,
    }
}

/// This machine (Linux; elsewhere everything is reported missing).
pub fn here() -> Runtime {
    let mut path: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    for d in ["/usr/sbin", "/sbin", "/usr/bin", "/bin"] {
        path.push(d.into());
    }
    let tar = std::process::Command::new("tar")
        .arg("--version")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or_default().to_string())
        .unwrap_or_default();
    assess(Path::new("/"), &path, &tar)
}

/// What is missing, in words.
pub fn problems(r: &Runtime) -> Vec<String> {
    let mut v = vec![];
    if !r.systemd {
        v.push(
            "systemd is not the init system (OpenRC, runit…). TapKVM's services, updates and scheduled restarts need it. Not supported yet"
                .into(),
        );
    }
    if !r.network_manager {
        v.push("NetworkManager is not installed: Wi-Fi setup and the setup hotspot are unavailable".into());
    }
    if !r.gnu_tar {
        v.push("tar is not GNU tar: backups, restores and the diagnostics bundle are unavailable (install GNU tar)".into());
    }
    if r.mac.starts_with("selinux") && !r.restorecon {
        v.push(
            "SELinux is on but restorecon is missing (package policycoreutils): SSH keys and settings files TapKVM writes may be ignored"
                .into(),
        );
    }
    v
}

#[cfg(unix)]
/// Which tool a root-helper request needs: `None` = nothing special.
pub fn needs(req: &crate::netctl::NetdRequest) -> Option<&'static str> {
    use crate::netctl::NetdRequest as N;
    match req {
        N::Scan | N::Connect { .. } | N::Forget { .. } | N::SetHotspot { .. } | N::SetRadio { .. } | N::StartHotspot | N::StopHotspot => {
            Some("network_manager")
        }
        N::BackupToDir { .. } | N::Restore { .. } | N::RestoreApply { .. } | N::BackupRestoreFile { .. } | N::Diagnostics { .. } => {
            Some("gnu_tar")
        }
        N::Reboot
        | N::RebootDuringUpdates
        | N::RestartServer
        | N::UpdateApply { .. }
        | N::UpdatePackageRecord
        | N::UpdateRollback
        | N::UpdateGithubInstall { .. } => Some("systemd"),
        _ => None,
    }
}

#[cfg(unix)]
/// The refusal for `req` on a system that lacks its tool.
pub fn refusal(r: &Runtime, req: &crate::netctl::NetdRequest) -> Option<String> {
    let missing = match needs(req)? {
        "network_manager" => !r.network_manager,
        "gnu_tar" => !r.gnu_tar,
        "systemd" => !r.systemd,
        _ => false,
    };
    if !missing {
        return None;
    }
    let key = needs(req)?;
    problems(r).into_iter().find(|p| match key {
        "network_manager" => p.starts_with("NetworkManager"),
        "gnu_tar" => p.starts_with("tar"),
        _ => p.starts_with("systemd"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netctl::NetdRequest as N;

    fn tree(name: &str) -> PathBuf {
        let d = crate::testtmp::dir(name);
        std::fs::create_dir_all(d.join("bin")).unwrap();
        d
    }

    #[test]
    fn a_full_system_has_no_problems() {
        let d = tree("rt-full");
        for f in ["systemctl", "nmcli", "restorecon"] {
            std::fs::write(d.join("bin").join(f), "").unwrap();
        }
        std::fs::create_dir_all(d.join("sys/fs/selinux")).unwrap();
        std::fs::write(d.join("sys/fs/selinux/enforce"), "1\n").unwrap();
        let r = assess(&d, &[d.join("bin")], "tar (GNU tar) 1.35");
        assert_eq!((r.systemd, r.network_manager, r.gnu_tar, r.mac.as_str(), r.restorecon), (true, true, true, "selinux-enforcing", true));
        assert!(problems(&r).is_empty());
        assert_eq!(refusal(&r, &N::Scan), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn alpine_like_systems_get_one_clear_refusal_per_job() {
        let d = tree("rt-alpine");
        std::fs::create_dir_all(d.join("sys/module/apparmor/parameters")).unwrap();
        std::fs::write(d.join("sys/module/apparmor/parameters/enabled"), "Y\n").unwrap();
        let r = assess(&d, &[d.join("bin")], "tar (busybox) 1.36.1");
        assert_eq!((r.systemd, r.network_manager, r.gnu_tar, r.mac.as_str()), (false, false, false, "apparmor"));
        assert_eq!(problems(&r).len(), 3, "AppArmor needs no restorecon");
        assert!(refusal(&r, &N::Scan).unwrap().contains("NetworkManager"));
        assert!(refusal(&r, &N::Reboot).unwrap().contains("systemd"));
        assert!(refusal(&r, &N::UpdateRollback).unwrap().contains("systemd"));
        assert_eq!(refusal(&r, &N::Status), None, "status always answers");
        assert_eq!(refusal(&r, &N::HealthProbe), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn selinux_without_restorecon_is_named() {
        let d = tree("rt-selinux");
        std::fs::create_dir_all(d.join("sys/fs/selinux")).unwrap();
        std::fs::write(d.join("sys/fs/selinux/enforce"), "0\n").unwrap();
        std::fs::create_dir_all(d.join("run/systemd/system")).unwrap();
        std::fs::write(d.join("bin/nmcli"), "").unwrap();
        let r = assess(&d, &[d.join("bin")], "tar (GNU tar) 1.34");
        assert_eq!(r.mac, "selinux-permissive");
        assert_eq!(problems(&r), vec!["SELinux is on but restorecon is missing (package policycoreutils): SSH keys and settings files TapKVM writes may be ignored".to_string()]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
