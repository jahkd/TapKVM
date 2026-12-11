//! Installing an uploaded update.
//!
//! Part of the root helper's admin operations (`netd_admin/mod.rs` has the shared helpers).

use super::*;

// =================================================================== update

pub async fn update<R: AsyncBufRead + Unpin>(r: &mut R, size: u64) -> Res {
    use std::os::unix::fs::PermissionsExt;
    if size > MAX_UPDATE {
        drain(r, size).await;
        anyhow::bail!("file too large for an tapkvm-server binary");
    }
    std::fs::create_dir_all(RUN_DIR)?;
    let new = Path::new(RUN_DIR).join("tapkvm-server.new");
    receive(r, size, &new).await?;
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
    // Running it proves it's a binary for this CPU (wrong arch -> exec error).
    let version = match run(new.to_str().unwrap(), &["--version"], 10).await {
        Ok(v) if v.starts_with("tapkvm-server ") => v.trim().to_string(),
        Ok(v) => {
            let _ = std::fs::remove_file(&new);
            anyhow::bail!("uploaded file is not tapkvm-server (said: {})", v.trim());
        }
        Err(e) => {
            let _ = std::fs::remove_file(&new);
            anyhow::bail!("uploaded binary does not run on this device: {e}");
        }
    };
    let bin = bin_path();
    let prev = format!("{bin}.prev");
    std::fs::copy(&bin, &prev)?;
    let tmp = format!("{bin}.tmp");
    std::fs::copy(&new, &tmp)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(&tmp, &bin)?;
    let _ = std::fs::remove_file(&new);
    let ts = crate::db::unix_now();
    // Health check + automatic rollback after 90 s (deploy/update-check.sh).
    let _ =
        run("systemd-run", &["--on-active=90", &format!("--unit=tapkvm-update-check-{ts}"), "/usr/local/lib/tapkvm/update-check.sh", &bin], 20)
            .await;
    // Restart both services via systemd (we are one of them).
    let _ =
        run("systemd-run", &["--on-active=2", &format!("--unit=tapkvm-restart-{ts}"), "systemctl", "restart", "tapkvm-netd", "tapkvm-server"], 20)
            .await;
    tracing::warn!("installed {version}; services restart in 2 s (rollback check in 90 s)");
    Ok(json!({ "version": version, "restarting": true }))
}
