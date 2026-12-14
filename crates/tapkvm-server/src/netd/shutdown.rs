//! Before the device reboots or shuts down (D142): what lives only in RAM
//! goes to the SD card first, whoever asked for the reboot (the admin page,
//! a scheduled job, the Wi-Fi self-repair, or `reboot` typed over SSH).
//!
//! TapKVM's own database is saved by the server (on its request, and again
//! when systemd stops it). Here, the root helper's part: the system journal.
//! Kept in RAM (`Storage=volatile`, the default that spares the card, D21),
//! this boot's journal would be gone after the reboot, so a copy of it is
//! written to `<data_dir>/system-log/`; kept on the card already, journald is
//! told to write out what it holds. Then every file system is synced. Only
//! `journalctl` and `sync` are used: the same on every distribution TapKVM
//! installs on (all run systemd).

use super::Netd;
use super::nm::cmd;
use std::io::Write;
use std::path::{Path, PathBuf};
use tracing::{info, warn};

/// How many saved journals are kept (the newest).
pub(super) const KEEP: usize = 3;
/// Seconds each step of the save may take (systemd's stop timeout for the
/// helper, deploy/tapkvm-netd.service, must be above their sum).
pub(crate) const STATE_TIMEOUT: u64 = 10;
pub(crate) const JOURNAL_TIMEOUT: u64 = 30;
pub(crate) const SYNC_TIMEOUT: u64 = 30;
/// A save this recent makes the stop's own save unnecessary; an older one
/// (a reboot that didn't happen) doesn't count.
const SAVED_RECENTLY: std::time::Duration = std::time::Duration::from_secs(600);
/// At most this many lines of the boot's journal (a few MB).
const LINES: &str = "20000";

impl Netd {
    /// Is the system journal kept in RAM only? TapKVM's storage setting
    /// decides (its drop-in); without it, journald keeps it on the card when
    /// `/var/log/journal` exists.
    pub(super) fn journal_in_ram(&self) -> bool {
        match std::fs::read_to_string(&self.host.journal_dropin) {
            Ok(t) => !t.lines().any(|l| l.trim() == "Storage=persistent"),
            Err(_) => !self.host.journal_persistent_dir.is_dir(),
        }
    }

    /// Save what is only in RAM to the card, then sync. `why`: "reboot" or
    /// "shutdown", part of the saved file's name.
    pub(super) async fn save_before_reboot(&self, why: &str) {
        self.save(why).await;
        *self.saved_for_reboot.lock().unwrap() = Some(std::time::Instant::now());
    }

    async fn save(&self, why: &str) {
        if self.journal_in_ram() {
            let dir = self.cfg.server.data_dir.join("system-log");
            match cmd("journalctl", &["-b", "--no-pager", "-o", "short-iso", "-n", LINES], JOURNAL_TIMEOUT).await {
                Ok(text) => match keep_journal(&dir, why, crate::db::unix_now(), &text) {
                    Ok(p) => info!("system log of this boot saved to {} before the {why}", p.display()),
                    Err(e) => warn!("could not save the system log before the {why}: {e:#}"),
                },
                Err(e) => warn!("could not read the system log before the {why}: {e:#}"),
            }
        } else if let Err(e) = cmd("journalctl", &["--sync"], JOURNAL_TIMEOUT).await {
            warn!("journald did not confirm writing its log out: {e:#}");
        }
        if let Err(e) = cmd("sync", &[], SYNC_TIMEOUT).await {
            warn!("sync before the {why} failed: {e:#}");
        }
    }

    /// Stopped by systemd: when the whole system is going down (a reboot or
    /// power-off from anywhere, `reboot` over SSH included), save first.
    pub(super) async fn on_stop(&self) {
        let state = cmd("systemctl", &["is-system-running"], STATE_TIMEOUT).await.unwrap_or_else(|e| e.to_string());
        if state.trim() != "stopping" {
            return;
        }
        // Saved a moment ago for the reboot TapKVM asked for: once is enough.
        let saved = self.saved_for_reboot.lock().unwrap().take();
        if saved.is_some_and(|t| t.elapsed() < SAVED_RECENTLY) {
            info!("system log already saved before this reboot");
            return;
        }
        self.save("shutdown").await;
    }
}

/// Write `text` as `<dir>/before-<why>-<time>.log` durably (synced file,
/// rename, synced folder) and keep only the newest [`KEEP`].
pub(super) fn keep_journal(dir: &Path, why: &str, now: i64, text: &str) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("before-{why}-{now}.log"));
    let tmp = dir.join(format!(".before-{why}-{now}.tmp"));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &path)?;
    let mut saved: Vec<(i64, PathBuf)> = std::fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let stem = name.strip_prefix("before-")?.strip_suffix(".log")?;
            let t = stem.rsplit('-').next()?.parse().ok()?;
            Some((t, e.path()))
        })
        .collect();
    saved.sort();
    while saved.len() > KEEP {
        let (_, old) = saved.remove(0);
        let _ = std::fs::remove_file(old);
    }
    std::fs::File::open(dir)?.sync_all()?;
    Ok(path)
}
