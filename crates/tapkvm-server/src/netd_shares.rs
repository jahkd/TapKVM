//! Root side of network shares (DECISIONS.md D55): writes the systemd mount
//! unit and the SMB credentials file that [`crate::shares`] builds, then lets
//! systemd mount it. Runs inside `tapkvm-server netd` (root).

use crate::netd_admin::{Res, run, user};
use crate::shares::{CRED_DIR, Kind, MOUNT_ROOT, Share, UNIT_DIR};
use serde_json::{Value, json};
use std::path::Path;

fn write_private(path: &str, text: &str, mode: u32) -> anyhow::Result<()> {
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
    if Path::new(bin).exists() || Path::new(&bin.replace("/sbin", "/usr/sbin")).exists() {
        Ok(())
    } else {
        Err(format!("{pkg} is not installed (sudo apt install {pkg}, or re-run the installer)"))
    }
}

pub async fn save(s: &Share, password: Option<&str>) -> Res {
    s.validate().map_err(anyhow::Error::msg)?;
    helper_present(s.kind).map_err(anyhow::Error::msg)?;
    let tapkvm = user("tapkvm").ok();
    let (uid, gid) = tapkvm.map(|u| (u.uid, u.gid)).unwrap_or((0, 0));
    if s.kind == Kind::Smb {
        std::fs::create_dir_all(CRED_DIR)?;
        set_mode(CRED_DIR, 0o700)?;
        // Keep the stored password when none is sent (editing other fields).
        let old_pw = std::fs::read_to_string(s.cred_file())
            .ok()
            .and_then(|t| t.lines().find_map(|l| l.strip_prefix("password=").map(String::from)))
            .unwrap_or_default();
        let text = crate::shares::cred_file(&s.username, password.unwrap_or(&old_pw), &s.domain).map_err(anyhow::Error::msg)?;
        write_private(&s.cred_file(), &text, 0o600)?;
    }
    std::fs::create_dir_all(s.mount_point())?;
    let unit = format!("{UNIT_DIR}/{}", s.unit_name());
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
    let _ = run("systemctl", &["disable", "--now", &unit_name], 60).await;
    let _ = std::fs::remove_file(format!("{UNIT_DIR}/{unit_name}"));
    let _ = std::fs::remove_file(format!("{CRED_DIR}/{name}.cred"));
    let _ = run("systemctl", &["daemon-reload"], 30).await;
    // Only removes the folder when it's empty (nothing mounted, nothing left).
    let _ = std::fs::remove_dir(format!("{MOUNT_ROOT}/{name}"));
    Ok(json!({ "removed": name }))
}

pub async fn status(names: &[String]) -> Res {
    let mut out = serde_json::Map::new();
    for n in names.iter().filter(|n| (1..=16).contains(&n.len()) && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())) {
        let unit = format!("mnt-tapkvm-{n}.mount");
        let active = run("systemctl", &["is-active", &unit], 10).await.map(|s| s.trim() == "active").unwrap_or(false);
        let mp = format!("{MOUNT_ROOT}/{n}");
        let (free, total) = if active { space(&mp) } else { (None, None) };
        out.insert(n.clone(), json!({ "mounted": active, "free_bytes": free, "total_bytes": total }));
    }
    Ok(Value::Object(out))
}

fn space(path: &str) -> (Option<u64>, Option<u64>) {
    let c = std::ffi::CString::new(path).unwrap_or_default();
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: valid C string and out-pointer.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0 {
        let bs = s.f_frsize as u64;
        (Some(s.f_bavail as u64 * bs), Some(s.f_blocks as u64 * bs))
    } else {
        (None, None)
    }
}
