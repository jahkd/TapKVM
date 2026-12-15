//! SELinux labels for files TapKVM writes for other programs (DECISIONS.md D109).
//!
//! TapKVM's own service runs unconfined (`unconfined_service_t` on Fedora/EL), so
//! SELinux never blocks TapKVM itself. But some files it writes are read by
//! *confined* programs: sshd reads `authorized_keys` and its drop-in, sudo its
//! drop-ins, NetworkManager its profiles. A file or folder created from TapKVM's
//! domain doesn't always get the type those programs need. The known case is
//! `~/.ssh` made from a service, which ends up `user_home_t` instead of
//! `ssh_home_t`, so sshd ignores the keys. After each such write TapKVM runs
//! `restorecon`, which sets the system's default label for that path.
//!
//! No SELinux (Debian, Ubuntu, Raspberry Pi OS, openSUSE with AppArmor): a
//! no-op. AppArmor needs nothing: it confines only programs that ship a
//! profile, and sshd, sudo and NetworkManager don't on those systems.

#[cfg(unix)]
use std::path::Path;

#[cfg(unix)]
const ENFORCE: &str = "/sys/fs/selinux/enforce";
#[cfg(unix)]
const RESTORECON: &[&str] = &["/usr/sbin/restorecon", "/sbin/restorecon"];

#[cfg(unix)]
/// Is SELinux active on this system (enforcing or permissive)?
pub fn enabled() -> bool {
    Path::new(ENFORCE).exists()
}

#[cfg(unix)]
/// "enforcing", "permissive" or "off".
pub fn mode() -> &'static str {
    match std::fs::read_to_string(ENFORCE).map(|s| s.trim().to_string()) {
        Ok(s) if s == "1" => "enforcing",
        Ok(_) => "permissive",
        Err(_) => "off",
    }
}

#[cfg(unix)]
/// The `restorecon` arguments for these paths (`-F`: the full default
/// context; `-R` for folders such as `~/.ssh`).
pub fn args(paths: &[&Path], recursive: bool) -> Vec<String> {
    let mut a = vec!["-F".to_string()];
    if recursive {
        a.push("-R".into());
    }
    a.push("--".into());
    a.extend(paths.iter().filter(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()));
    a
}

#[cfg(unix)]
/// Give these paths their default SELinux labels. Best effort: logged, never
/// fails the action that wrote them.
pub fn relabel(paths: &[&Path], recursive: bool) {
    if !enabled() {
        return;
    }
    let Some(rc) = RESTORECON.iter().find(|p| Path::new(p).exists()) else {
        tracing::warn!("SELinux is on but restorecon is missing (install policycoreutils): labels of files TapKVM writes are not set");
        return;
    };
    let a = args(paths, recursive);
    if a.len() <= 3 && a.last().map(String::as_str) == Some("--") {
        return;
    }
    match std::process::Command::new(rc).args(&a).status() {
        Ok(s) if s.success() => {}
        Ok(s) => tracing::warn!("restorecon {} exited with {s}", a.join(" ")),
        Err(e) => tracing::warn!("restorecon: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restorecon_gets_only_paths_that_exist() {
        let d = crate::testtmp::dir("selinux");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".ssh")).unwrap();
        let a = args(&[&d.join(".ssh"), &d.join("missing")], true);
        assert_eq!(&a[..3], ["-F", "-R", "--"]);
        assert_eq!(a.len(), 4, "a path that isn't there is left out: {a:?}");
        assert!(a[3].ends_with(".ssh"));
        assert_eq!(args(&[Path::new("/etc/x")], false)[..2], ["-F", "--"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
