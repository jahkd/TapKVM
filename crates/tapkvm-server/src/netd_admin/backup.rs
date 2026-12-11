//! Backup, restore and the diagnostics bundle.
//!
//! Part of the root helper's admin operations (`netd_admin/mod.rs` has the shared helpers).

use super::*;

// ======================================================== backup / restore

/// What a backup contains (relative to /).
pub const BACKUP_PATHS: &[&str] = &[
    "etc/tapkvm",
    "var/lib/tapkvm/cert.pem",
    "var/lib/tapkvm/key.pem",
    "etc/NetworkManager/system-connections",
    "etc/ssh/sshd_config.d/10-tapkvm.conf",
    // Kernel modules chosen on System → Terminal & packages (G6).
    "etc/modules-load.d/tapkvm-admin.conf",
];

/// G6: a restored SSH drop-in must not turn password login off on a system
/// where nobody has an SSH key yet (a new SD card): that locks everyone out at
/// the next restart of sshd. Returns the drop-in with that line disabled, or
/// `None` when nothing needs to change.
pub fn sshd_dropin_safe(text: &str, any_key: bool) -> Option<String> {
    if any_key {
        return None;
    }
    let off = |l: &str| {
        let mut w = l.split_whitespace();
        w.next().is_some_and(|k| k.eq_ignore_ascii_case("PasswordAuthentication")) && w.next().is_some_and(|v| v.eq_ignore_ascii_case("no"))
    };
    if !text.lines().any(off) {
        return None;
    }
    Some(
        text.lines()
            .map(|l| {
                if off(l) {
                    format!("# {l}  # not restored: no SSH key on this system yet (G6); add a key, then turn password login off again")
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
}

/// Every entry of a backup must be a regular file or a folder (security review
/// R3: a hard or symbolic link in a crafted archive could make the restore
/// overwrite any file on the system). `verbose` is the output of `tar -tvzf`,
/// whose first character per line is the entry type (`-` file, `d` folder,
/// `l` symlink, `h` hard link, `c`/`b`/`p` devices and FIFOs).
pub fn restore_types_ok(verbose: &str) -> Result<(), String> {
    match verbose.lines().find(|l| !matches!(l.chars().next(), Some('-' | 'd'))) {
        Some(bad) => Err(format!("backup contains a link or special file: {}", bad.chars().take(120).collect::<String>())),
        None => Ok(()),
    }
}

pub fn restore_entry_allowed(e: &str) -> bool {
    let e = e.trim_start_matches("./");
    !e.contains("..")
        && (e == "var/lib/tapkvm/tapkvm.db"
            || e == "var/lib/tapkvm/"
            || e == "var/lib/"
            || e == "var/"
            || e == "etc/"
            || e == "etc/ssh/"
            || e == "etc/ssh/sshd_config.d/"
            || e == "etc/modules-load.d/"
            || e == "etc/NetworkManager/"
            || BACKUP_PATHS.iter().any(|p| e == *p || e.starts_with(&format!("{p}/")) || e == format!("{p}/")))
}

/// `tar` arguments for a backup written to `out` (`-` = stdout).
pub(crate) fn backup_args(db_snapshot: &str, out: &str) -> Vec<String> {
    let snap = db_snapshot.trim_start_matches('/').to_string();
    let mut args: Vec<String> = vec!["-C".into(), "/".into(), "-czf".into(), out.into(), "--ignore-failed-read".into()];
    args.push(format!("--transform=s|^{}$|var/lib/tapkvm/tapkvm.db|", regex_escape(&snap)));
    for p in BACKUP_PATHS {
        if Path::new("/").join(p).exists() {
            args.push((*p).into());
        }
    }
    if Path::new("/").join(&snap).exists() {
        args.push(snap);
    }
    args
}

/// Directories scheduled backups may never go to.
pub(crate) fn backup_dir_allowed(dir: &str) -> bool {
    let p = Path::new(dir);
    p.is_absolute()
        && !dir.contains("..")
        && !["/proc", "/sys", "/dev", "/run", "/boot", "/etc", "/usr", "/bin", "/sbin", "/lib"]
            .iter()
            .any(|b| dir == *b || dir.starts_with(&format!("{b}/")))
        && dir != "/"
}

/// A folder under /mnt or /media is meant to be a USB stick or a network
/// share. If it is on the same filesystem as `/`, that drive isn't mounted and
/// the backup would quietly fill the SD card instead (gap G7).
pub(crate) fn unmounted_target(dir: &str, dir_dev: u64, root_dev: u64) -> bool {
    (dir.starts_with("/mnt/") || dir.starts_with("/media/")) && dir_dev == root_dev
}

/// Names of existing scheduled backups in `dir` that exceed `keep` (oldest first).
pub fn backups_to_prune(names: &[String], keep: usize) -> Vec<String> {
    let mut b: Vec<&String> = names.iter().filter(|n| n.starts_with("tapkvm-backup-") && n.ends_with(".tar.gz")).collect();
    // Names end in "-<unix time>.tar.gz": sort by that number, not by text.
    let ts = |n: &str| n.trim_end_matches(".tar.gz").rsplit('-').next().and_then(|t| t.parse::<u64>().ok()).unwrap_or(0);
    b.sort_by_key(|n| ts(n));
    let excess = b.len().saturating_sub(keep.max(1));
    b.into_iter().take(excess).cloned().collect()
}

/// Scheduled backup (G9): write a .tar.gz into `dir`, keep the newest `keep`.
pub async fn backup_to_dir(db_snapshot: &str, dir: &str, keep: usize, data_dir: &Path) -> Res {
    use std::os::unix::fs::PermissionsExt;
    anyhow::ensure!(backup_dir_allowed(dir), "backup directory not allowed: {dir}");
    // The same rules as the API (external audit BKP-6): the folder lies in a
    // storage location (D97), and the snapshot is one the server handed over,
    // so a compromised server can't make root pack or write other files.
    crate::storage_locations::root_of(Path::new(dir), data_dir).map_err(anyhow::Error::msg)?;
    let db_snapshot = handed_over(db_snapshot, ".db")?;
    let db_snapshot = db_snapshot.to_str().unwrap_or_default();
    anyhow::ensure!(Path::new(dir).is_dir(), "backup directory does not exist: {dir} (is the USB drive mounted?)");
    {
        use std::os::unix::fs::MetadataExt;
        let (d, r) = (std::fs::metadata(dir)?.dev(), std::fs::metadata("/")?.dev());
        anyhow::ensure!(
            !unmounted_target(dir, d, r),
            "{dir} is on the system disk: the USB drive or network share meant to be there isn't mounted; backup not written"
        );
    }
    // Never write a "backup" without the database (tar --ignore-failed-read
    // would silently skip a missing snapshot and rotation could then delete a
    // good older archive).
    // The version in the name (D92): which TapKVM can restore it is visible at a glance.
    let name = format!("tapkvm-backup-{}-v{}-{}.tar.gz", crate::config::hostname(), env!("CARGO_PKG_VERSION"), crate::db::unix_now());
    let tmp = Path::new(dir).join(format!(".{name}.part"));
    let fin = Path::new(dir).join(&name);
    let args = backup_args(db_snapshot, tmp.to_str().unwrap_or_default());
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    if let Err(e) = run("tar", &a, 300).await {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    // Make sure it is on the medium before we call it done (USB sticks get pulled).
    std::fs::File::open(&tmp)?.sync_all()?;
    std::fs::rename(&tmp, &fin)?;
    let size = std::fs::metadata(&fin)?.len();
    std::fs::set_permissions(&fin, std::fs::Permissions::from_mode(0o600))?;
    let names: Vec<String> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let mut removed = vec![];
    for old in backups_to_prune(&names, keep) {
        if std::fs::remove_file(Path::new(dir).join(&old)).is_ok() {
            removed.push(old);
        }
    }
    Ok(json!({ "path": fin.to_string_lossy(), "size": size, "removed": removed }))
}

/// A file the server hands the helper for a backup or diagnostics: only a
/// plain file directly in the server's own runtime folder, with the expected
/// ending. Without this the server could name any path and have root pack it
/// into a download.
pub fn handed_over(path: &str, ending: &str) -> std::io::Result<PathBuf> {
    let refuse = |why: &str| std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("{path}: {why}"));
    let p = Path::new(path);
    if p.parent() != Some(crate::app::runtime_dir().as_path()) {
        return Err(refuse("not in the server's runtime folder"));
    }
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if !name.ends_with(ending) || name.starts_with('.') {
        return Err(refuse("not a file the helper takes"));
    }
    // Not a link to something else (and not a folder).
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.file_type().is_file() => Ok(p.to_path_buf()),
        Ok(_) => Err(refuse("not a regular file")),
        Err(e) => Err(e),
    }
}

pub async fn backup<W: AsyncWrite + Unpin>(db_snapshot: &str, w: &mut W) -> std::io::Result<()> {
    let db_snapshot = handed_over(db_snapshot, ".db")?;
    let db_snapshot = db_snapshot.to_string_lossy();
    let snap = db_snapshot.trim_start_matches('/').to_string();
    let mut args: Vec<String> = vec!["-C".into(), "/".into(), "-czf".into(), "-".into(), "--ignore-failed-read".into()];
    args.push(format!("--transform=s|^{}$|var/lib/tapkvm/tapkvm.db|", regex_escape(&snap)));
    for p in BACKUP_PATHS {
        if Path::new("/").join(p).exists() {
            args.push((*p).into());
        }
    }
    if Path::new("/").join(&snap).exists() {
        args.push(snap);
    }
    // The version in the name (D92): which TapKVM can restore it is visible at a glance.
    let name = format!("tapkvm-backup-{}-v{}-{}.tar.gz", crate::config::hostname(), env!("CARGO_PKG_VERSION"), crate::db::unix_now());
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    stream_cmd(w, json!({ "name": name, "size": null }), "tar", &a).await
}

pub(crate) fn regex_escape(s: &str) -> String {
    s.chars().flat_map(|c| if ".[]*^$\\|".contains(c) { vec!['\\', c] } else { vec![c] }).collect()
}

/// The TapKVM version that last used a database file (`None`: before D92).
pub(crate) fn backup_version(db: &Path) -> Option<String> {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    c.query_row("SELECT value FROM settings WHERE key=?1", [crate::restore_sync::KEY_VERSION], |r| r.get(0)).ok()
}

pub async fn restore<R: AsyncBufRead + Unpin>(r: &mut R, size: u64) -> Res {
    if size > MAX_RESTORE {
        drain(r, size).await;
        anyhow::bail!("backup too large");
    }
    std::fs::create_dir_all(RUN_DIR)?;
    let file = Path::new(RUN_DIR).join("restore.tar.gz");
    receive(r, size, &file).await?;
    let list = run("tar", &["-tzf", file.to_str().unwrap()], 60).await;
    let list = match list {
        Ok(l) => l,
        Err(e) => {
            let _ = std::fs::remove_file(&file);
            anyhow::bail!("not a valid backup archive: {e}");
        }
    };
    if let Some(bad) = list.lines().find(|e| !restore_entry_allowed(e)) {
        let _ = std::fs::remove_file(&file);
        anyhow::bail!("backup contains an unexpected path: {bad}");
    }
    let types = match run("tar", &["-tvzf", file.to_str().unwrap()], 60).await {
        Ok(v) => restore_types_ok(&v),
        Err(e) => Err(format!("could not list the backup: {e}")),
    };
    if let Err(e) = types {
        let _ = std::fs::remove_file(&file);
        anyhow::bail!(e);
    }
    // D92: a backup made by a newer TapKVM is refused before anything changes.
    if list.lines().any(|e| e == "var/lib/tapkvm/tapkvm.db") {
        let dir = Path::new(RUN_DIR).join("restore-check");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let v = match run("tar", &["-C", dir.to_str().unwrap_or_default(), "-xzf", file.to_str().unwrap(), "var/lib/tapkvm/tapkvm.db"], 60).await
        {
            Ok(_) => backup_version(&dir.join("var/lib/tapkvm/tapkvm.db")),
            Err(_) => None,
        };
        let _ = std::fs::remove_dir_all(&dir);
        if let Some(v) = v
            && crate::restore_sync::is_newer(&v)
        {
            let _ = std::fs::remove_file(&file);
            anyhow::bail!(
                "this backup was made by TapKVM {v}, newer than this TapKVM {}: update TapKVM first (System → Update), then restore it",
                env!("CARGO_PKG_VERSION")
            );
        }
    }
    let n = list.lines().count();
    // Apply after replying: the server is restarted in the process.
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        tracing::warn!("restoring backup ({n} entries)");
        let _ = run("systemctl", &["stop", "tapkvm-server"], 30).await;
        // Keep the database being replaced: the server carries its later audit
        // entries over at start (db::Db::carry_over_audit).
        let _ = run("sh", &["-c", "[ -f /var/lib/tapkvm/tapkvm.db ] && cp -p /var/lib/tapkvm/tapkvm.db /var/lib/tapkvm/tapkvm.db.before-restore"], 30).await;
        let res = run("tar", &["-C", "/", "-xzf", file.to_str().unwrap()], 120).await;
        if res.is_ok() {
            crate::db::forget_generations(Path::new("/var/lib/tapkvm/tapkvm.db"));
        }
        let _ = run("sh", &["-c", "chmod 600 /etc/NetworkManager/system-connections/* 2>/dev/null; chown -R tapkvm:tapkvm /var/lib/tapkvm; chmod 600 /var/lib/tapkvm/key.pem"], 30).await;
        let _ = run("nmcli", &["connection", "reload"], 30).await;
        // G6: never lock SSH out with a restored "password login off".
        if let Ok(t) = std::fs::read_to_string(SSHD_DROPIN) {
            let any_key = passwd().iter().filter(|p| is_login_user(p)).any(|p| read_keys(p).map(|k| !k.is_empty()).unwrap_or(false));
            if let Some(safe) = sshd_dropin_safe(&t, any_key) {
                let _ = std::fs::write(SSHD_DROPIN, safe);
                tracing::warn!(
                    "restore: SSH password login kept on: the backup turns it off, but no account on this system has an SSH key yet"
                );
            }
            if let Err(e) = super::ssh::reload_sshd().await {
                tracing::warn!("restore: {e}");
            }
        }
        let _ = run("systemctl", &["start", "tapkvm-server"], 30).await;
        let _ = std::fs::remove_file(&file);
        match res {
            Ok(_) => tracing::warn!("backup restored; tapkvm-server restarted"),
            Err(e) => tracing::error!("restore failed: {e}"),
        }
    });
    Ok(json!({ "entries": n, "restarting": true }))
}

// ============================================================== diagnostics

pub async fn diagnostics<W: AsyncWrite + Unpin>(extra: Option<&str>, video_dev: &str, w: &mut W) -> std::io::Result<()> {
    let dir = Path::new(RUN_DIR).join(format!("diag-{}", crate::db::unix_now()));
    let _ = std::fs::create_dir_all(&dir);
    for (f, c) in diagnostic_commands(crate::board::current(), video_dev) {
        let out = Command::new("sh").args(["-c", &format!("({c}) 2>&1")]).output().await;
        let _ = std::fs::write(dir.join(f), out.map(|o| o.stdout).unwrap_or_default());
    }
    if let Some(x) = extra
        && let Ok(p) = handed_over(x, ".txt")
    {
        let _ = std::fs::copy(&p, dir.join("events.txt"));
    }
    let name = format!("tapkvm-diagnostics-{}-{}.tar.gz", crate::config::hostname(), crate::db::unix_now());
    let d = dir.to_string_lossy().into_owned();
    let r = stream_cmd(w, json!({ "name": name, "size": null }), "tar", &["-C", &d, "-czf", "-", "."]).await;
    let _ = std::fs::remove_dir_all(&dir);
    r
}

/// A path that may appear in a shell line: absolute and plain characters only.
fn plain_path(p: &str) -> bool {
    p.starts_with('/') && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"/_-.".contains(&c))
}

/// What the diagnostics bundle collects, from this board's file and the
/// configured capture device rather than Pi assumptions (external audit OS-2):
/// the Pi firmware tool only where the board says it has it, the boot config
/// the board's installer uses, the device TapKVM actually captures from.
pub(crate) fn diagnostic_commands(b: &crate::board::Board, video_dev: &str) -> Vec<(&'static str, String)> {
    let dev = if video_dev.starts_with("/dev/") && plain_path(video_dev) { video_dev } else { "/dev/video0" };
    let mut hw = "cat /proc/device-tree/model 2>/dev/null; echo; lscpu 2>/dev/null | head -20; free -m; df -h".to_string();
    if b.power.monitor == "vcgencmd" {
        hw.push_str("; vcgencmd get_throttled; vcgencmd measure_temp; vcgencmd get_mem gpu");
    }
    let mut v = vec![
        (
            "versions.txt",
            "uname -a; cat /etc/os-release; tapkvm-server --version 2>/dev/null || /usr/local/bin/tapkvm-server --version; gst-launch-1.0 --version"
                .to_string(),
        ),
        ("hardware.txt", hw),
        ("video.txt", format!("v4l2-ctl --list-devices; v4l2-ctl -d {dev} --all; v4l2-ctl -d {dev} --query-dv-timings; cat /proc/asound/cards")),
    ];
    let boot = b.install.boot_config.as_str();
    if plain_path(boot) {
        v.push(("boot-config.txt", format!("cat {boot}")));
    }
    v.extend([
        ("network.txt", "ip addr; ip route; nmcli general; nmcli device; nmcli connection show; iw dev".to_string()),
        ("dmesg.txt", "dmesg | tail -n 500".to_string()),
        ("journal.txt", "journalctl -b --no-pager -u tapkvm-server -u tapkvm-netd | tail -n 3000".to_string()),
        ("services.txt", "systemctl status tapkvm-server tapkvm-netd ssh NetworkManager --no-pager".to_string()),
    ]);
    v
}

#[cfg(test)]
mod handed_over_tests {

    #[test]
    fn diagnostics_follow_the_board_and_config() {
        let mut b = crate::board::Board::default();
        let joined = |v: &[(&str, String)]| v.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        let other = joined(&diagnostic_commands(&b, "/dev/video2"));
        assert!(!other.contains("vcgencmd") && !other.contains("boot-config"), "no Pi tools on another board");
        assert!(other.contains("-d /dev/video2") && !other.contains("/dev/video0"), "the configured device");
        b.power.monitor = "vcgencmd".into();
        b.install.boot_config = "/boot/firmware/config.txt".into();
        let pi = joined(&diagnostic_commands(&b, "/dev/video0; rm -rf /"));
        assert!(pi.contains("vcgencmd get_throttled") && pi.contains("cat /boot/firmware/config.txt"));
        assert!(!pi.contains("rm -rf") && pi.contains("-d /dev/video0"), "nothing unsafe reaches the shell");
    }
    use super::*;

    #[test]
    fn rotation_mixes_names_with_and_without_the_version() {
        let n: Vec<String> = ["tapkvm-backup-box-v0.2.0-300.tar.gz", "tapkvm-backup-box-100.tar.gz", "tapkvm-backup-box-v0.1.0-200.tar.gz"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(backups_to_prune(&n, 2), vec!["tapkvm-backup-box-100.tar.gz".to_string()], "oldest by time, whatever the name");
    }

    #[test]
    fn a_backup_never_lands_on_the_sd_card_by_accident() {
        assert!(unmounted_target("/mnt/usb", 1, 1), "stick not mounted");
        assert!(unmounted_target("/media/pi/stick/tapkvm", 7, 7));
        assert!(!unmounted_target("/mnt/usb", 2, 1), "stick mounted");
        assert!(!unmounted_target("/var/backups/tapkvm", 1, 1), "an SD-card folder chosen on purpose");
    }

    /// The helper packs only what lies directly in the server's runtime
    /// folder, with the expected ending, and never follows a link out of it.
    #[test]
    fn only_plain_files_from_the_runtime_folder() {
        let run = crate::app::runtime_dir();
        std::fs::create_dir_all(&run).unwrap();
        let good = run.join(format!("t{}-backup.db", std::process::id()));
        std::fs::write(&good, b"x").unwrap();
        assert!(handed_over(good.to_str().unwrap(), ".db").is_ok());
        assert!(handed_over(good.to_str().unwrap(), ".txt").is_err(), "wrong ending");
        for outside in ["/etc/shadow", "/etc/tapkvm/shares/nas.cred", "/root/tapkvm-admin-credentials.txt", "/var/lib/tapkvm/tapkvm.db"] {
            assert!(handed_over(outside, ".db").is_err(), "{outside}");
            assert!(handed_over(outside, ".txt").is_err(), "{outside}");
        }
        // Climbing out, a sub-folder, a link to something else.
        let name = good.file_name().unwrap().to_str().unwrap();
        assert!(handed_over(&format!("{}/../{}/{name}", run.display(), run.file_name().unwrap().to_str().unwrap()), ".db").is_err());
        let link = run.join(format!("t{}-link.db", std::process::id()));
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink("/etc/passwd", &link).unwrap();
        assert!(handed_over(link.to_str().unwrap(), ".db").is_err(), "a link is not followed");
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_file(&good);
    }

    #[test]
    fn a_restore_never_turns_ssh_password_login_off_without_a_key() {
        let t = "PermitRootLogin prohibit-password\npasswordauthentication  no\n";
        let safe = sshd_dropin_safe(t, false).expect("changed");
        assert!(safe.contains("PermitRootLogin prohibit-password"), "other lines kept");
        assert!(safe.lines().all(|l| !l.to_ascii_lowercase().starts_with("passwordauthentication")), "{safe}");
        assert_eq!(sshd_dropin_safe(t, true), None, "with a key it is restored as is");
        assert_eq!(sshd_dropin_safe("PasswordAuthentication yes\n", false), None);
    }
}
