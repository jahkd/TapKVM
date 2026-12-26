//! Root side of network shares (DECISIONS.md D55): writes the systemd mount
//! unit and the SMB credentials file that [`crate::shares`] builds, then lets
//! systemd mount it. Runs inside `tapkvm-server netd` (root).

use crate::netd_admin::{Res, user};
use crate::netd_tools::host::{self, run};
use crate::shares::{CRED_DIR, Kind, MOUNT_ROOT, Share, UNIT_DIR};
use serde_json::{Value, json};

pub(crate) fn write_private(path: &str, text: &str, mode: u32) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = format!("{path}.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).custom_flags(libc::O_NOFOLLOW).open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// The mount helper for each kind comes from an OS package the installer adds.
fn helper_present(kind: Kind) -> Result<(), String> {
    let (bin, pkg) = match kind {
        Kind::Nfs => ("/sbin/mount.nfs", "nfs-common"),
        Kind::Smb => ("/sbin/mount.cifs", "cifs-utils"),
    };
    if host::path(bin).exists() || host::path(&bin.replace("/sbin", "/usr/sbin")).exists() {
        Ok(())
    } else {
        Err(format!("{pkg} is not installed (sudo apt install {pkg}, or re-run the installer)"))
    }
}

pub async fn save(s: &Share, password: Option<&str>) -> Res {
    s.validate().map_err(anyhow::Error::msg)?;
    helper_present(s.kind).map_err(anyhow::Error::msg)?;
    let tapkvm = user(crate::config::SERVICE_USER).ok();
    let (uid, gid) = tapkvm.map(|u| (u.uid, u.gid)).unwrap_or((0, 0));
    if s.kind == Kind::Smb {
        let cred_dir = host::path_str(CRED_DIR);
        std::fs::create_dir_all(&cred_dir)?;
        set_mode(&cred_dir, 0o700)?;
        // Keep the stored password when none is sent (editing other fields).
        let old_pw = std::fs::read_to_string(host::path(&s.cred_file()))
            .ok()
            .and_then(|t| t.lines().find_map(|l| l.strip_prefix("password=").map(String::from)))
            .unwrap_or_default();
        let text = crate::shares::cred_file(&s.username, password.unwrap_or(&old_pw), &s.domain).map_err(anyhow::Error::msg)?;
        write_private(&host::path_str(&s.cred_file()), &text, 0o600)?;
    }
    std::fs::create_dir_all(host::path(&s.mount_point()))?;
    let unit = host::path_str(&format!("{UNIT_DIR}/{}", s.unit_name()));
    // Re-mount with the new settings: stop first (ignore "not loaded").
    let _ = run("systemctl", &["stop", &s.unit_name()], 60).await;
    write_private(&unit, &s.unit_file(uid, gid), 0o644)?;
    run("systemctl", &["daemon-reload"], 30).await?;
    run("systemctl", &["enable", &s.unit_name()], 30).await?;
    if let Err(e) = run("systemctl", &["start", &s.unit_name()], 60).await {
        // Kept enabled so it mounts once the server is reachable; report why it failed now.
        let why = run("journalctl", &["-u", &s.unit_name(), "-n", "5", "--no-pager", "-o", "cat"], 10).await.unwrap_or_default();
        anyhow::bail!("saved, but mounting failed: {e} {}", why.trim());
    }
    Ok(json!({ "name": s.name, "mount_point": s.mount_point(), "mounted": true }))
}

fn set_mode(p: &str, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))
}

pub async fn remove(name: &str) -> Res {
    // Same rules as creating: only names TapKVM could have made.
    anyhow::ensure!((1..=16).contains(&name.len()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "invalid name");
    let unit_name = format!("mnt-tapkvm-{name}.mount");
    let unit = host::path(&format!("{UNIT_DIR}/{unit_name}"));
    let mp = format!("{MOUNT_ROOT}/{name}");
    // P-B7: a share that didn't unmount keeps its unit and password file, so
    // it is never left mounted with nothing describing it. Without a unit
    // there is nothing to stop.
    if let Err(e) = run("systemctl", &["disable", "--now", &unit_name], 60).await
        && unit.exists()
    {
        // `disable` can work when the stop does not: mounted again at the next start.
        let _ = run("systemctl", &["enable", &unit_name], 30).await;
        anyhow::bail!("{name} could not be unmounted ({}), so it stays. Close what uses it and try again.", e.to_string().trim());
    }
    let mountinfo = std::fs::read_to_string(host::path("/proc/self/mountinfo")).unwrap_or_default();
    if crate::usb_storage::mounts(&mountinfo).iter().any(|(_, at)| *at == mp) {
        if unit.exists() {
            let _ = run("systemctl", &["enable", &unit_name], 30).await;
        }
        anyhow::bail!("{name} is still mounted at {mp}, so it stays. Close what uses it and try again.");
    }
    let _ = std::fs::remove_file(&unit);
    let _ = std::fs::remove_file(host::path(&format!("{CRED_DIR}/{name}.cred")));
    let _ = run("systemctl", &["daemon-reload"], 30).await;
    // Only removes the folder when it's empty (nothing mounted, nothing left).
    let _ = std::fs::remove_dir(host::path(&format!("{MOUNT_ROOT}/{name}")));
    Ok(json!({ "removed": name }))
}

/// Remove the TapKVM shares (mount units `mnt-tapkvm-<name>.mount`) not in `keep`.
pub async fn keep_only(keep: &[String]) -> Res {
    let mut removed = vec![];
    for e in std::fs::read_dir(host::path(UNIT_DIR)).into_iter().flatten().flatten() {
        let f = e.file_name().to_string_lossy().into_owned();
        let Some(name) = f.strip_prefix("mnt-tapkvm-").and_then(|n| n.strip_suffix(".mount")) else { continue };
        if !keep.iter().any(|k| k == name) {
            remove(name).await?;
            removed.push(name.to_string());
        }
    }
    Ok(json!({ "removed": removed }))
}

pub async fn status(names: &[String]) -> Res {
    let mut out = serde_json::Map::new();
    for n in names.iter().filter(|n| (1..=16).contains(&n.len()) && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())) {
        let unit = format!("mnt-tapkvm-{n}.mount");
        let active = run("systemctl", &["is-active", &unit], 10).await.map(|s| s.trim() == "active").unwrap_or(false);
        let mp = format!("{MOUNT_ROOT}/{n}");
        let (free, total) = if active { crate::storage_locations::space(&host::path_str(&mp)) } else { (None, None) };
        out.insert(n.clone(), json!({ "mounted": active, "free_bytes": free, "total_bytes": total }));
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn dir() -> std::path::PathBuf {
        let d = crate::testtmp::dir(&format!("shares-test-{:?}", std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The SMB password file must never be readable by others, not even for
    /// the moment between creating and renaming it.
    #[test]
    fn private_files_are_private_and_replace_atomically() {
        let d = dir();
        let p = d.join("cred");
        let p = p.to_str().unwrap();
        write_private(p, "username=a\npassword=one\n", 0o600).unwrap();
        assert_eq!(std::fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600);
        write_private(p, "username=a\npassword=two\n", 0o600).unwrap();
        assert!(std::fs::read_to_string(p).unwrap().contains("two"));
        assert!(!std::path::Path::new(&format!("{p}.tmp")).exists(), "no temp file left behind");
        std::fs::remove_dir_all(d).unwrap();
    }

    /// A link planted where the temp file goes must not be written through.
    #[test]
    fn a_planted_link_is_not_followed() {
        let d = dir();
        let victim = d.join("victim");
        std::fs::write(&victim, "untouched").unwrap();
        let p = d.join("cred");
        // write_private removes a stale temp file first, so the write succeeds
        // and the victim keeps its contents.
        std::os::unix::fs::symlink(&victim, format!("{}.tmp", p.display())).unwrap();
        write_private(p.to_str().unwrap(), "secret", 0o600).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "untouched");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "secret");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn free_space_of_a_real_and_a_missing_path() {
        let (free, total) = crate::storage_locations::space("/");
        assert!(total.unwrap() > 0 && free.unwrap() <= total.unwrap());
        assert_eq!(crate::storage_locations::space("/nonexistent/tapkvm-share"), (None, None));
    }

    /// Share names become unit and directory names: anything but a short
    /// lowercase name is skipped, never passed to systemctl.
    #[tokio::test]
    async fn status_ignores_names_that_are_not_share_names() {
        let names: Vec<String> = ["../etc", "A", "", "x y", "toolongnameforashare1", "-h"].iter().map(|s| s.to_string()).collect();
        let v = status(&names).await.unwrap();
        assert_eq!(v, serde_json::json!({}), "{v}");
    }

    #[tokio::test]
    async fn a_bad_share_is_refused_before_anything_is_written() {
        let bad: Share =
            serde_json::from_value(serde_json::json!({ "name": "../x", "kind": "nfs", "server": "nas", "path": "/a" })).unwrap();
        assert!(save(&bad, None).await.is_err());
        assert!(remove("../x").await.is_err());
    }
}
