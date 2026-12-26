//! Backup, restore and the diagnostics bundle.
//!
//! Part of the root helper's admin operations (`netd_admin/mod.rs` has the shared helpers).

use super::*;

// ======================================================== backup / restore

/// What a backup contains (relative to /).
pub const BACKUP_PATHS: &[&str] = &[
    "etc/tapkvm",
    "etc/hostname",
    "etc/NetworkManager/system-connections",
    "etc/ssh/sshd_config.d/10-tapkvm.conf",
    // Kernel modules chosen on System → Terminal & packages (G6).
    "etc/modules-load.d/tapkvm-admin.conf",
];

/// G6: a restored SSH drop-in must not turn password login off on a system
/// where nobody can sign in with an SSH key yet (a new SD card): that locks everyone out at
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
                    format!("# {l}  # not restored: no SSH key lets anyone in on this system yet (G6). Add a key, then turn password login off again")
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
    let data_file = |prefix: &str| e.strip_prefix(prefix).is_some_and(|f| super::restore::DATA_FILES.contains(&f));
    !e.contains("..")
        && (data_file("tapkvm-data/")
            || data_file("var/lib/tapkvm/")
            || e == "tapkvm-data/"
            || e == "tapkvm-manifest/"
            || e == "tapkvm-manifest/accounts.json"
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

/// `tar` arguments for a backup written to `out` (`-` = stdout). Files from
/// the data folder are stored as `tapkvm-data/<name>` wherever that folder is
/// (BKP-7); `manifest` is a folder holding `tapkvm-manifest/` (D108).
pub(crate) fn backup_args(db_snapshot: &str, out: &str, data_dir: &Path, manifest: Option<&Path>) -> Vec<String> {
    let snap = db_snapshot.trim_start_matches('/').to_string();
    let data = data_dir.to_string_lossy().trim_start_matches('/').trim_end_matches('/').to_string();
    let mut args: Vec<String> = vec!["-C".into(), "/".into(), "-czf".into(), out.into(), "--ignore-failed-read".into()];
    args.push(format!("--transform=s|^{}$|tapkvm-data/tapkvm.db|", regex_escape(&snap)));
    args.push(format!("--transform=s|^{}/|tapkvm-data/|", regex_escape(&data)));
    for p in BACKUP_PATHS {
        if Path::new("/").join(p).exists() {
            args.push((*p).into());
        }
    }
    for f in super::restore::DATA_FILES.iter().filter(|f| **f != "tapkvm.db") {
        if data_dir.join(f).is_file() {
            args.push(format!("{data}/{f}"));
        }
    }
    if Path::new("/").join(&snap).exists() {
        args.push(snap);
    }
    if let Some(m) = manifest {
        args.extend(["-C".into(), m.to_string_lossy().into_owned(), "tapkvm-manifest".into()]);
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

/// Scheduled backups older than this are deleted; backups made by hand never
/// are (owner, 2026-12-12; D107).
pub const SCHEDULED_MAX_AGE_DAYS: i64 = 90;

/// A name the backup list will handle: `tapkvm-backup-…` with safe characters,
/// no path, ending in `.tapkvmbak` (encrypted) or `.tar.gz` (older, plain).
pub fn backup_name_ok(n: &str) -> bool {
    n.len() <= 200
        && n.starts_with("tapkvm-backup-")
        && (n.ends_with(crate::backup_crypt::EXT) || n.ends_with(".tar.gz"))
        && !n.contains("..")
        && n.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

/// What a backup's name says: (created, kind, version). New names are
/// `tapkvm-backup-<host>-v<version>-<unix time>-<kind>.tapkvmbak`; older plain ones
/// `tapkvm-backup-<host>[-v<version>]-<unix time>.tar.gz` came only from the
/// schedule, so they count as scheduled.
pub fn parse_backup_name(n: &str) -> Option<(i64, String, Option<String>)> {
    if !backup_name_ok(n) {
        return None;
    }
    let (stem, legacy) = match n.strip_suffix(crate::backup_crypt::EXT) {
        Some(s) => (s, false),
        None => (n.strip_suffix(".tar.gz")?, true),
    };
    let parts: Vec<&str> = stem.split('-').collect();
    let (ts_at, kind) = if legacy {
        (parts.len() - 1, "scheduled".to_string())
    } else {
        let k = *parts.last()?;
        // "uploaded": put into the list from a file (D112); like "manual",
        // never deleted automatically.
        if !["manual", "scheduled", "uploaded"].contains(&k) {
            return None;
        }
        (parts.len().checked_sub(2)?, k.to_string())
    };
    let ts = parts.get(ts_at)?.parse::<i64>().ok()?;
    let ver = parts[..ts_at]
        .iter()
        .rev()
        .find(|p| p.len() > 1 && p.starts_with('v') && p.as_bytes()[1].is_ascii_digit())
        .map(|p| p[1..].to_string());
    Some((ts, kind, ver))
}

/// Scheduled backups to delete in a folder: beyond the newest `keep`, or older
/// than [`SCHEDULED_MAX_AGE_DAYS`] (the newest one always stays). Backups made
/// by hand are never chosen.
pub fn backups_to_prune(names: &[String], keep: usize, now: i64) -> Vec<String> {
    let mut sched: Vec<(i64, &String)> =
        names.iter().filter_map(|n| parse_backup_name(n).filter(|(_, k, _)| k == "scheduled").map(|(t, _, _)| (t, n))).collect();
    sched.sort();
    let excess = sched.len().saturating_sub(keep.max(1));
    let newest = sched.len().saturating_sub(1);
    sched
        .iter()
        .enumerate()
        .filter(|(i, (t, _))| *i < excess || (*i < newest && now - t > SCHEDULED_MAX_AGE_DAYS * 86_400))
        .map(|(_, (_, n))| (*n).clone())
        .collect()
}

/// A backup folder the helper will use: allowed, inside a storage location
/// (D97, audit BKP-6), present, and really the drive meant to be there.
fn backup_folder(dir: &str, data_dir: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(backup_dir_allowed(dir), "backup directory not allowed: {dir}");
    crate::storage_locations::root_of(Path::new(dir), data_dir).map_err(anyhow::Error::msg)?;
    anyhow::ensure!(Path::new(dir).is_dir(), "backup directory does not exist: {dir} (is the USB drive mounted?)");
    use std::os::unix::fs::MetadataExt;
    let (d, r) = (std::fs::metadata(dir)?.dev(), std::fs::metadata("/")?.dev());
    anyhow::ensure!(
        !unmounted_target(dir, d, r),
        "{dir} is on the system disk because its USB drive or network share is not mounted. The backup is not written."
    );
    Ok(())
}

/// A backup in a backup folder, by name (no paths).
fn backup_file(dir: &str, name: &str, data_dir: &Path) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(backup_name_ok(name), "not a backup's name: {name}");
    backup_folder(dir, data_dir)?;
    let p = Path::new(dir).join(name);
    let m = std::fs::symlink_metadata(&p).map_err(|_| anyhow::anyhow!("no backup named {name}"))?;
    anyhow::ensure!(m.file_type().is_file(), "{name} is not a regular file");
    Ok(p)
}

/// Open a checked backup path without following a symlink and only if it is
/// a regular file. Backup folders may be on a USB drive or a network share
/// that others can write to: the file could be swapped for a symlink (to
/// /etc/shadow, say) after [`backup_file`] looked at it, and root would then
/// read the target. Non-blocking, so a planted FIFO can't hang the helper.
fn open_nofollow(p: &Path, name: &str) -> anyhow::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(p)
        .map_err(|e| anyhow::anyhow!("{name} cannot be opened ({e}). Was it replaced by a link?"))?;
    anyhow::ensure!(f.metadata()?.file_type().is_file(), "{name} is not a regular file");
    Ok(f)
}

/// This device's backup keys (the device key is created on first use).
pub(crate) fn backup_keys() -> anyhow::Result<crate::backup_crypt::Keys> {
    let (d, r) = crate::backup_crypt::key_paths();
    keys_at(&d, &r)
}

/// The keys at these paths, one caller at a time: the first use creates the
/// device key, and two jobs at once must not each make (and use) their own.
fn keys_at(device: &Path, recovery: &Path) -> anyhow::Result<crate::backup_crypt::Keys> {
    static FIRST_USE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = FIRST_USE.lock().unwrap_or_else(|e| e.into_inner());
    crate::backup_crypt::load_keys(device, recovery)
}

fn new_header(kind: &str) -> crate::backup_crypt::Header {
    crate::backup_crypt::Header {
        tapkvm_version: env!("CARGO_PKG_VERSION").into(),
        created: crate::db::unix_now(),
        host: crate::config::hostname(),
        board: crate::board::current().id.clone(),
        target: env!("TAPKVM_BUILD_TARGET").into(),
        os: crate::distro::current().map(|o| o.id.clone()).unwrap_or_default(),
        kind: kind.into(),
        ..Default::default()
    }
}

/// Make an encrypted backup (D107) in `dir`: `manual` (kept until deleted)
/// or `scheduled` (then old scheduled ones are pruned). `tar` streams straight
/// into the encryption, so no plain copy is ever written.
/// Run `cmd`, hand its standard output to `consume`, and reap it without ever
/// hanging (external audit BKP-6).
///
/// The trap this avoids: if `consume` stops reading early (the backup drive is
/// full or was pulled out), `tar` blocks writing to the full pipe, and
/// `wait()` on it while the pipe is still open never returns. So the pipe is
/// closed first, the child is killed when `consume` failed, and only then is
/// it waited for. Its standard error is read on its own thread (a chatty
/// child can't fill that pipe either) and the last part of it is included in
/// the error, so "tar failed" says why.
pub(crate) fn pipe_from_child<T>(
    mut cmd: std::process::Command,
    consume: impl FnOnce(&mut std::process::ChildStdout) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    use std::io::Read;
    use std::process::Stdio;
    let prog = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut stdout = child.stdout.take().ok_or_else(|| anyhow::anyhow!("{prog} has no output"))?;
    let mut stderr = child.stderr.take().ok_or_else(|| anyhow::anyhow!("{prog} has no error output"))?;
    let errors = std::thread::spawn(move || {
        let mut buf = vec![];
        let _ = stderr.read_to_end(&mut buf);
        let text = String::from_utf8_lossy(&buf);
        let text = text.trim();
        // The end of it is what explains a failure; keep it short for the log.
        let start = text.char_indices().rev().nth(1999).map_or(0, |(i, _)| i);
        text[start..].to_string()
    });
    let result = consume(&mut stdout);
    drop(stdout); // a child still writing gets EPIPE instead of blocking
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let errors = errors.join().unwrap_or_default();
    match result {
        Err(e) if errors.is_empty() => Err(e),
        Err(e) => Err(e.context(format!("{prog} said: {errors}"))),
        Ok(v) => {
            anyhow::ensure!(
                status.success(),
                "{prog} failed ({status}){}",
                if errors.is_empty() { String::new() } else { format!(": {errors}") }
            );
            Ok(v)
        }
    }
}

/// The backups that are made now, by data folder: the system updates wait for them (D197).
static MAKING: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(vec![]);

pub struct Making(PathBuf);

impl Making {
    pub fn new(data_dir: &Path) -> Self {
        MAKING.lock().unwrap_or_else(|e| e.into_inner()).push(data_dir.into());
        Making(data_dir.into())
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        let mut v = MAKING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = v.iter().position(|p| *p == self.0) {
            v.swap_remove(i);
        }
    }
}

/// Is a backup made now?
pub fn making(data_dir: &Path) -> bool {
    MAKING.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p == data_dir)
}

pub async fn create_backup(db_snapshot: &str, dir: &str, kind: &str, keep: usize, data_dir: &Path) -> Res {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    anyhow::ensure!(["manual", "scheduled"].contains(&kind), "unknown backup kind {kind}");
    backup_folder(dir, data_dir)?;
    let _making = Making::new(data_dir);
    // Never a "backup" without the database: tar --ignore-failed-read would
    // quietly skip a missing snapshot (and rotation could then delete a good one).
    let snap_file = handed_over(db_snapshot, ".db")?;
    let keys = backup_keys()?;
    let name = format!(
        "tapkvm-backup-{}-v{}-{}-{kind}{}",
        crate::config::hostname(),
        env!("CARGO_PKG_VERSION"),
        crate::db::unix_now(),
        crate::backup_crypt::EXT
    );
    let tmp = Path::new(dir).join(format!(".{name}.part"));
    let fin = Path::new(dir).join(&name);
    // D108: the Linux accounts (names, sudo, public keys; never a password hash).
    // In a folder only root can enter, never beside the snapshot: that is the
    // server's run folder (1.2.0 re-audit).
    let work = super::safe::WorkDir::new("backup")?;
    let mdir = work.path();
    std::fs::create_dir_all(mdir.join("tapkvm-manifest"))?;
    std::fs::write(mdir.join("tapkvm-manifest/accounts.json"), serde_json::to_vec_pretty(&super::restore::accounts_now().await)?)?;
    // tar reads the copy made from the open file (1.2.0 audit), not the path the server named.
    let snap = mdir.join("snapshot.db");
    copy_handed_over(snap_file, &snap)?;
    let mut args = backup_args(&snap.to_string_lossy(), "-", data_dir, Some(mdir));
    // D135: a TPM-sealed device key goes into the (encrypted) backup as a key
    // file, so a restore works on new hardware and seals it to that TPM.
    let mut warning = None;
    match crate::hwtrust::key_for_backup(data_dir) {
        Ok(Some(k)) => {
            std::fs::create_dir_all(mdir.join("tapkvm-data"))?;
            let kf = mdir.join("tapkvm-data").join(crate::secretbox::KEY_FILE);
            std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&kf)?.write_all(k.as_bytes())?;
            args.extend(["-C".into(), mdir.to_string_lossy().into_owned(), format!("tapkvm-data/{}", crate::secretbox::KEY_FILE)]);
        }
        Ok(None) => {}
        Err(e) => {
            warning = Some(format!(
                "the device key could not be unsealed for the backup ({e:#}): authenticator secrets in it cannot be read after a restore"
            ))
        }
    }
    let header = new_header(kind);
    let t = tmp.clone();
    let res = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        let f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&t)?;
        let mut out = std::io::BufWriter::new(f);
        let mut tar = std::process::Command::new("tar");
        tar.args(&args);
        pipe_from_child(tar, |stdout| {
            crate::backup_crypt::encrypt(header, &keys, stdout, &mut out)?;
            // On the medium before we call it done (USB sticks get pulled).
            out.into_inner().map_err(|e| anyhow::anyhow!("{e}"))?.sync_all()?;
            Ok(())
        })
    })
    .await?;
    drop(work);
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, &fin)?;
    let size = std::fs::metadata(&fin)?.len();
    let (mut removed, mut not_removed) = (vec![], vec![]);
    if kind == "scheduled" {
        let names: Vec<String> =
            std::fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        for old in backups_to_prune(&names, keep, crate::db::unix_now()) {
            match std::fs::remove_file(Path::new(dir).join(&old)) {
                Ok(()) => removed.push(old),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::warn!("the old backup {old} in {dir} could not be deleted: {e}");
                    not_removed.push(old);
                }
            }
        }
    }
    Ok(json!({
        "name": name, "path": fin.to_string_lossy(), "size": size, "kind": kind,
        "removed": removed, "not_removed": not_removed, "warning": warning,
    }))
}

/// The backups in `dir` for the backup list, newest first, with what each
/// file's readable manifest says; plus this device's key status.
pub async fn list_backups(dir: &str, data_dir: &Path) -> Res {
    use crate::backup_crypt::{WrappedKey, key_id, read_header};
    let keys = backup_keys().ok();
    let mine = keys.as_ref().map(|k| key_id(&k.device));
    let mut items = vec![];
    if !dir.is_empty() && Path::new(dir).is_dir() {
        crate::storage_locations::root_of(Path::new(dir), data_dir).map_err(anyhow::Error::msg)?;
        for e in std::fs::read_dir(dir)?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let Some((ts, kind, ver)) = parse_backup_name(&n) else { continue };
            if !e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            let mut item = json!({ "name": n, "size": size, "created": ts, "kind": kind, "version": ver,
                                   "encrypted": false, "recovery": false, "this_device": true });
            if n.ends_with(crate::backup_crypt::EXT) {
                let h =
                    std::fs::File::open(e.path()).map_err(anyhow::Error::from).and_then(|f| read_header(&mut std::io::BufReader::new(f)));
                match h {
                    Ok(Some((h, _))) => {
                        item["encrypted"] = json!(true);
                        item["version"] = json!(h.tapkvm_version);
                        item["created"] = json!(h.created);
                        item["board"] = json!(h.board);
                        item["host"] = json!(h.host);
                        item["recovery"] = json!(h.keys.iter().any(|k| matches!(k, WrappedKey::Recovery { .. })));
                        item["this_device"] =
                            json!(h.keys.iter().any(|k| matches!(k, WrappedKey::Device { id, .. } if Some(id) == mine.as_ref())));
                    }
                    _ => item["damaged"] = json!(true),
                }
            }
            items.push(item);
        }
    }
    items.sort_by_key(|i| std::cmp::Reverse(i["created"].as_i64().unwrap_or(0)));
    Ok(json!({
        "dir": dir, "backups": items,
        "recovery_set": keys.as_ref().is_some_and(|k| k.recovery.is_some()),
        "cipher": "AES-256-GCM", "aes_hw": crate::backup_crypt::aes_in_hardware(),
    }))
}

pub async fn delete_backup(dir: &str, name: &str, data_dir: &Path) -> Res {
    let p = backup_file(dir, name, data_dir)?;
    std::fs::remove_file(&p)?;
    Ok(json!({ "deleted": name }))
}

/// Stream one backup from the list to the browser (as stored: encrypted).
pub async fn fetch_backup<W: AsyncWrite + Unpin>(dir: &str, name: &str, data_dir: &Path, w: &mut W) -> std::io::Result<()> {
    let p = match backup_file(dir, name, data_dir) {
        Ok(p) => p,
        Err(e) => return write_header(w, NetdResponse::err(e)).await,
    };
    match open_nofollow(&p, name).map(tokio::fs::File::from_std) {
        Ok(mut f) => {
            let size = f.metadata().await.map(|m| m.len()).unwrap_or(0);
            write_header(w, NetdResponse::ok(json!({ "name": name, "size": size }))).await?;
            tokio::io::copy(&mut f, w).await?;
            w.flush().await
        }
        Err(e) => write_header(w, NetdResponse::err(e)).await,
    }
}

/// Prepare a restore of a backup from the list (D108): checked and unpacked,
/// nothing applied yet.
pub async fn restore_from_list(dir: &str, name: &str, passphrase: Option<String>, data_dir: &Path, wifi_iface: &str) -> Res {
    let p = backup_file(dir, name, data_dir)?;
    let mut f = open_nofollow(&p, name)?;
    let size = f.metadata()?.len();
    anyhow::ensure!(size <= MAX_RESTORE, "backup too large");
    let _one = super::restore::claim(data_dir)?;
    let st = super::restore::make_staging(data_dir, size)?;
    let upload = st.join("upload");
    // From the handle opened above, never the path again; at most the size checked.
    let mut out = std::fs::File::create(&upload)?;
    std::io::copy(&mut std::io::Read::take(&mut f, MAX_RESTORE + 1), &mut out)?;
    anyhow::ensure!(out.metadata()?.len() <= MAX_RESTORE, "backup too large");
    super::restore::prepare(upload, passphrase, data_dir, wifi_iface).await
}

/// Set or remove the recovery passphrase (Argon2id takes a few seconds on a Pi Zero).
pub async fn backup_recovery(passphrase: Option<String>) -> Res {
    backup_keys()?; // the device key exists before a recovery key does
    let set =
        tokio::task::spawn_blocking(move || crate::backup_crypt::set_recovery(&crate::backup_crypt::key_paths().1, passphrase.as_deref()))
            .await??;
    Ok(json!({ "recovery_set": set }))
}

/// A file the server hands the helper for a backup, diagnostics or an
/// update: only a plain file directly in the server's own runtime folder,
/// with the expected ending. Without this the server could name any path and
/// have root pack it into a download.
///
/// The file is opened once, without following a link (`O_NOFOLLOW`), and the
/// checks are made on the open file (1.2.0 audit). Callers read from the
/// returned file, never from the path again, so the server can't swap the
/// path between the check and the read. A file with more than one name (a
/// hard link, which could be a root file) is refused, and a FIFO does not
/// block the open (`O_NONBLOCK`).
pub fn handed_over(path: &str, ending: &str) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let refuse = |why: &str| std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("{path}: {why}"));
    let p = Path::new(path);
    if p.parent() != Some(crate::app::runtime_dir().as_path()) {
        return Err(refuse("not in the server's runtime folder"));
    }
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if !name.ends_with(ending) || name.starts_with('.') {
        return Err(refuse("not a file the helper takes"));
    }
    let f = match std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(p) {
        Ok(f) => f,
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(refuse("a link, not a regular file")),
        Err(e) => return Err(e),
    };
    let m = f.metadata()?;
    if !m.file_type().is_file() {
        return Err(refuse("not a regular file"));
    }
    if m.nlink() != 1 {
        return Err(refuse("the file has more than one name (a hard link)"));
    }
    Ok(f)
}

/// Copy a [`handed_over`] file to `to` (a new file, mode 0600), from the open
/// file and not its path.
pub fn copy_handed_over(mut from: std::fs::File, to: &Path) -> std::io::Result<u64> {
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(to);
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(to)?;
    std::io::copy(&mut from, &mut out)
}

pub(crate) fn regex_escape(s: &str) -> String {
    s.chars().flat_map(|c| if ".[]*^$\\|".contains(c) { vec!['\\', c] } else { vec![c] }).collect()
}

/// The TapKVM version that last used a database file (`None`: before D92).
pub(crate) fn backup_version(db: &Path) -> Option<String> {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    c.query_row("SELECT value FROM settings WHERE key=?1", [crate::restore_sync::KEY_VERSION], |r| r.get(0)).ok()
}

/// The name an uploaded backup gets in the list (D112), built from its own
/// header, never from the file name the browser sent: `tapkvm-backup-<host>-
/// v<version>-<created>-uploaded.tapkvmbak`. Only letters, digits, `-` and
/// `.` survive, so the result always passes [`backup_name_ok`]. The kind
/// `uploaded` keeps it out of the 90-day pruning of scheduled backups, even if
/// it was a scheduled backup where it was made.
pub fn uploaded_name(h: &crate::backup_crypt::Header) -> String {
    let clean = |s: &str, keep: u8, fallback: &str| {
        let c: String = s
            .bytes()
            .filter(|b| b.is_ascii_alphanumeric() || *b == keep)
            .map(|b| (b as char).to_ascii_lowercase())
            .take(40)
            .collect::<String>()
            .trim_matches(['-', '.'])
            .to_string();
        if c.is_empty() { fallback.to_string() } else { c }
    };
    format!(
        "tapkvm-backup-{}-v{}-{}-uploaded{}",
        clean(&h.host, b'-', "unknown"),
        clean(&h.tapkvm_version, b'.', "0"),
        h.created.max(0),
        crate::backup_crypt::EXT
    )
}

/// Put an uploaded backup file into the backup list (D112): received into the
/// backup folder under a temporary name, accepted only if it is an encrypted
/// TapKVM backup with a readable header, then given its list name. Nothing is
/// decrypted here (a backup from another device may need its passphrase); the
/// whole file is checked when it is restored. An older plain `.tar.gz` is
/// refused: it isn't authenticated, so it can only be restored directly
/// ("Restore from a file"), where its account list is ignored (D111).
pub async fn upload_backup<R: AsyncBufRead + Unpin>(r: &mut R, size: u64, dir: &str, data_dir: &Path) -> Res {
    let pre = (|| -> anyhow::Result<()> {
        anyhow::ensure!(size <= MAX_RESTORE, "backup too large (at most {} MB)", MAX_RESTORE / 1_048_576);
        anyhow::ensure!(size > 12, "this is not a TapKVM backup");
        backup_folder(dir, data_dir)?;
        if let (Some(free), _) = crate::storage_locations::space(dir) {
            anyhow::ensure!(
                free >= size.saturating_add(16 * 1_048_576),
                "not enough free space in the backup folder ({} MB free, {} MB needed)",
                free / 1_048_576,
                size / 1_048_576 + 16
            );
        }
        Ok(())
    })();
    if let Err(e) = pre {
        drain(r, size).await;
        return Err(e);
    }
    let part = Path::new(dir).join(format!(".tapkvm-backup-upload-{:016x}.part", rand::random::<u64>()));
    receive(r, size, &part).await?;
    let placed = (|| -> anyhow::Result<Value> {
        let mut f = std::io::BufReader::new(std::fs::File::open(&part)?);
        let (h, _) = crate::backup_crypt::read_header(&mut f)?
            .ok_or_else(|| anyhow::anyhow!("not an encrypted TapKVM backup: only .tapkvmbak files can be added to the list"))?;
        let name = uploaded_name(&h);
        anyhow::ensure!(parse_backup_name(&name).is_some(), "could not name this backup");
        let fin = Path::new(dir).join(&name);
        anyhow::ensure!(!fin.exists(), "this backup is already in the list ({name})");
        std::fs::rename(&part, &fin)?;
        Ok(json!({ "name": name, "size": size, "kind": "uploaded", "created": h.created, "version": h.tapkvm_version, "host": h.host }))
    })();
    if placed.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    placed
}

/// Prepare a restore of an uploaded backup (D108): checked and unpacked on
/// the data disk, nothing applied yet; `RestoreApply` applies it.
pub async fn restore<R: AsyncBufRead + Unpin>(r: &mut R, size: u64, passphrase: Option<String>, data_dir: &Path, wifi_iface: &str) -> Res {
    if size > MAX_RESTORE {
        drain(r, size).await;
        anyhow::bail!("backup too large");
    }
    let made = super::restore::claim(data_dir).and_then(|c| Ok((c, super::restore::make_staging(data_dir, size)?)));
    let (_one, st) = match made {
        Ok(v) => v,
        Err(e) => {
            drain(r, size).await;
            return Err(e);
        }
    };
    let upload = st.join("upload");
    receive(r, size, &upload).await?;
    super::restore::prepare(upload, passphrase, data_dir, wifi_iface).await
}

// ============================================================== diagnostics

pub async fn diagnostics<W: AsyncWrite + Unpin>(extra: Option<&str>, video_dev: &str, w: &mut W) -> std::io::Result<()> {
    let work = super::safe::WorkDir::new("diag")?;
    let dir = work.path();
    for (f, c) in diagnostic_commands(crate::board::current(), video_dev) {
        let out = Command::new("sh").args(["-c", &format!("({c}) 2>&1")]).output().await;
        let _ = std::fs::write(dir.join(f), out.map(|o| o.stdout).unwrap_or_default());
    }
    // The hardware inventory (D122), with what only root can read.
    let mut inv = crate::hwinfo::collect(true);
    crate::hwinfo::merge_root(&mut inv, crate::hwinfo::root_facts(Path::new("/")), true);
    let _ = std::fs::write(dir.join("hardware.json"), serde_json::to_vec_pretty(&inv).unwrap_or_default());
    if let Some(x) = extra
        && let Ok(f) = handed_over(x, ".txt")
    {
        let _ = copy_handed_over(f, &dir.join("events.txt"));
    }
    let name = format!("tapkvm-diagnostics-{}-{}.tar.gz", crate::config::hostname(), crate::db::unix_now());
    let d = dir.to_string_lossy().into_owned();
    stream_cmd(w, json!({ "name": name, "size": null }), "tar", &["-C", &d, "-czf", "-", "."]).await
}

/// A path that may appear in a shell line: absolute and plain characters only.
fn plain_path(p: &str) -> bool {
    p.starts_with('/') && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"/_-.".contains(&c))
}

/// Boot settings files of the boards TapKVM knows (D134).
const BOOT_FILES: &[&str] = &[
    "/boot/firmware/config.txt",
    "/boot/config.txt",
    "/boot/firmware/cmdline.txt",
    "/boot/armbianEnv.txt",
    "/boot/orangepiEnv.txt",
    "/boot/extlinux/extlinux.conf",
    "/boot/uEnv.txt",
];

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
    // D134: the boot settings of whatever board this is (board.toml names the
    // method, `rpi-config-txt`, not a file: the old check never matched).
    v.push((
        "boot-config.txt",
        format!("cat /proc/cmdline; for f in {}; do [ -f \"$f\" ] && {{ echo \"== $f\"; cat \"$f\"; }}; done; true", BOOT_FILES.join(" ")),
    ));
    v.extend([
        // ste: code (a list of shell commands)
        ("network.txt", "ip addr; ip route; nmcli general; nmcli device; nmcli connection show; iw dev".to_string()),
        ("dmesg.txt", "dmesg | tail -n 500".to_string()),
        ("journal.txt", "journalctl -b --no-pager -u tapkvm-server -u tapkvm-netd | tail -n 3000".to_string()),
        ("services.txt", "systemctl status tapkvm-server tapkvm-netd ssh NetworkManager --no-pager".to_string()),
    ]);
    v
}

#[cfg(test)]
mod first_key_tests {
    use super::*;

    /// Two backup jobs at the first use (a scheduled and a manual one, or a
    /// backup and the backup list) must end up with one device key: both
    /// used to create one, through the same temporary file, so one failed
    /// ("No such file or directory") or encrypted with a key that was then
    /// replaced, and its backup could never be opened.
    #[test]
    fn jobs_at_the_first_use_share_one_device_key() {
        for round in 0..20 {
            let d = crate::testtmp::dir(&format!("first-key-{round}"));
            let _ = std::fs::remove_dir_all(&d);
            let (dev, rec) = (d.join("device.key"), d.join("recovery.json"));
            let gate = std::sync::Arc::new(std::sync::Barrier::new(8));
            let got: Vec<_> = (0..8)
                .map(|_| {
                    let (dev, rec, gate) = (dev.clone(), rec.clone(), gate.clone());
                    std::thread::spawn(move || {
                        gate.wait();
                        keys_at(&dev, &rec).map(|k| k.device)
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|t| t.join().unwrap())
                .collect();
            let first = got[0].as_ref().map_err(|e| e.to_string()).unwrap().to_owned();
            for k in &got {
                assert_eq!(k.as_ref().map_err(|e| e.to_string()), Ok(&first), "round {round}");
            }
            let stored = std::fs::read_to_string(&dev).unwrap();
            assert_eq!(stored.trim(), hex::encode(first), "the key in use is the one stored");
        }
    }
}

#[cfg(test)]
mod open_tests {
    use super::*;

    /// A backup swapped for a link or a FIFO after its name was checked is
    /// refused at the open (and the FIFO doesn't hang); a real file opens.
    #[test]
    fn links_and_fifos_are_not_followed() {
        let d = crate::testtmp::dir("backup-open");
        std::fs::create_dir_all(&d).unwrap();
        let secret = d.join("secret");
        std::fs::write(&secret, "root only").unwrap();
        let real = d.join("tapkvm-backup-real.tapkvmbak");
        std::fs::write(&real, "data").unwrap();
        let link = d.join("tapkvm-backup-link.tapkvmbak");
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        let fifo = d.join("tapkvm-backup-fifo.tapkvmbak");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: valid C string.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert_eq!(std::io::read_to_string(open_nofollow(&real, "real").unwrap()).unwrap(), "data");
        let e = open_nofollow(&link, "link").unwrap_err().to_string();
        assert!(e.contains("replaced by a link"), "{e}");
        let e = open_nofollow(&fifo, "fifo").unwrap_err().to_string();
        assert!(e.contains("not a regular file"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod handed_over_tests {
    /// BKP-6: the backup drive fills up (or is pulled out) part-way. The
    /// writer fails, and the call must fail at once with that error instead
    /// of waiting forever for a `tar` blocked on a full pipe.
    #[test]
    fn a_write_failure_mid_stream_fails_cleanly_instead_of_hanging() {
        struct FullDisk(usize);
        impl std::io::Write for FullDisk {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                if self.0 >= 256 * 1024 {
                    return Err(std::io::Error::new(std::io::ErrorKind::StorageFull, "No space left on device"));
                }
                self.0 += b.len();
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Far more than a pipe buffer: the child would block on a full pipe.
            let mut cmd = std::process::Command::new("sh");
            cmd.args(["-c", "head -c 200000000 /dev/zero"]);
            let r = pipe_from_child(cmd, |out| {
                std::io::copy(out, &mut FullDisk(0))?;
                Ok(())
            });
            let _ = tx.send(r.map_err(|e| format!("{e:#}")));
        });
        let r = rx.recv_timeout(std::time::Duration::from_secs(20)).expect("hung: the child was waited for with its pipe still open");
        assert!(r.as_ref().is_err_and(|e| e.contains("No space left")), "{r:?}");
    }

    /// A failing child's own words reach the error (tar's stderr used to be
    /// thrown away, leaving only "tar failed (exit status: 2)").
    #[test]
    fn the_childs_error_output_is_part_of_the_error() {
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", "echo partial; echo 'tar: tapkvm.db: Cannot stat: No such file' >&2; exit 2"]);
        let r = pipe_from_child(cmd, |out| {
            let mut s = String::new();
            std::io::Read::read_to_string(out, &mut s)?;
            Ok(s)
        });
        let e = format!("{:#}", r.unwrap_err());
        assert!(e.contains("Cannot stat") && e.contains("exit status: 2"), "{e}");
        // And a child that succeeds hands its output through unchanged.
        let mut ok = std::process::Command::new("sh");
        ok.args(["-c", "printf data"]);
        assert_eq!(
            pipe_from_child(ok, |out| {
                let mut s = String::new();
                std::io::Read::read_to_string(out, &mut s)?;
                Ok(s)
            })
            .unwrap(),
            "data"
        );
    }

    #[test]
    fn diagnostics_follow_the_board_and_config() {
        let mut b = crate::board::Board::default();
        let joined = |v: &[(&str, String)]| v.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        let other = joined(&diagnostic_commands(&b, "/dev/video2"));
        assert!(!other.contains("vcgencmd"), "no Pi tools on another board");
        assert!(other.contains("armbianEnv.txt") && other.contains("extlinux.conf"), "boot settings of any board (D134)");
        assert!(other.contains("-d /dev/video2") && !other.contains("/dev/video0"), "the configured device");
        b.power.monitor = "vcgencmd".into();
        b.install.boot_config = "rpi-config-txt".into();
        let pi = joined(&diagnostic_commands(&b, "/dev/video0; rm -rf /"));
        assert!(pi.contains("vcgencmd get_throttled") && pi.contains("/boot/firmware/config.txt"));
        assert!(!pi.contains("rm -rf") && pi.contains("-d /dev/video0"), "nothing unsafe reaches the shell");
    }
    use super::*;

    #[test]
    fn rotation_mixes_names_with_and_without_the_version() {
        let n: Vec<String> = ["tapkvm-backup-box-v0.2.0-300.tar.gz", "tapkvm-backup-box-100.tar.gz", "tapkvm-backup-box-v0.1.0-200.tar.gz"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(backups_to_prune(&n, 2, 400), vec!["tapkvm-backup-box-100.tar.gz".to_string()], "oldest by time, whatever the name");
    }

    #[test]
    fn scheduled_backups_age_out_but_manual_ones_stay() {
        let day = 86_400;
        let now = 1000 * day;
        let n = |t: i64, k: &str| format!("tapkvm-backup-box-v0.2.0-{t}-{k}.tapkvmbak");
        let names =
            vec![n(now - 200 * day, "manual"), n(now - 120 * day, "scheduled"), n(now - 95 * day, "scheduled"), n(now - day, "scheduled")];
        let p = backups_to_prune(&names, 30, now);
        assert_eq!(p, vec![names[1].clone(), names[2].clone()], "older than 90 days; the manual one stays");
        // Only one scheduled backup left and it is old: it stays (never none).
        let lone = vec![n(now - 300 * day, "scheduled")];
        assert!(backups_to_prune(&lone, 30, now).is_empty());
        // Names parse; anything else (paths, odd kinds) is not a backup.
        assert_eq!(parse_backup_name(&n(77, "manual")), Some((77, "manual".into(), Some("0.2.0".into()))));
        assert_eq!(parse_backup_name("tapkvm-backup-pi-v0.1.0-55.tar.gz"), Some((55, "scheduled".into(), Some("0.1.0".into()))));
        for bad in [
            "tapkvm-backup-x-1-weekly.tapkvmbak",
            "../tapkvm-backup-x-1-manual.tapkvmbak",
            "tapkvm-backup-x/1-manual.tapkvmbak",
            "notes.txt",
        ] {
            assert!(parse_backup_name(bad).is_none(), "{bad}");
        }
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

    /// 1.2.0 audit: the helper reads the file it checked, not a path the
    /// server can change between the check and the copy. A second name for
    /// the file (a hard link, which can point at a root file) is refused, and
    /// a FIFO does not block the helper.
    #[test]
    fn a_handed_over_file_is_opened_once_and_has_one_name() {
        let run = crate::app::runtime_dir();
        std::fs::create_dir_all(&run).unwrap();
        let pid = std::process::id();
        let good = run.join(format!("t{pid}-once.db"));
        std::fs::write(&good, b"snapshot").unwrap();
        let mut f = handed_over(good.to_str().unwrap(), ".db").unwrap();
        // The open file stays the checked file after the path changes.
        std::fs::remove_file(&good).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", &good).unwrap();
        let mut got = String::new();
        std::io::Read::read_to_string(&mut f, &mut got).unwrap();
        assert_eq!(got, "snapshot");
        let _ = std::fs::remove_file(&good);
        // A hard link: two names for one file.
        let a = run.join(format!("t{pid}-a.txt"));
        let b = run.join(format!("t{pid}-b.txt"));
        std::fs::write(&a, b"x").unwrap();
        let _ = std::fs::remove_file(&b);
        std::fs::hard_link(&a, &b).unwrap();
        assert!(handed_over(b.to_str().unwrap(), ".txt").is_err(), "a hard link is refused");
        let _ = std::fs::remove_file(&b);
        assert!(handed_over(a.to_str().unwrap(), ".txt").is_ok(), "one name again");
        let _ = std::fs::remove_file(&a);
        // A FIFO: refused at once (no writer would block the open).
        let fifo = run.join(format!("t{pid}-fifo.txt"));
        let _ = std::fs::remove_file(&fifo);
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(handed_over(fifo.to_str().unwrap(), ".txt").is_err());
        let _ = std::fs::remove_file(&fifo);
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

/// Fetching, listing and restoring backups from a backup folder of the
/// test's own (D97: a storage location inside the test's data folder).
#[cfg(test)]
mod list_tests {
    use super::*;

    async fn one_backup(tag: &str) -> (PathBuf, PathBuf, String) {
        let d = crate::testtmp::dir(&format!("bk-list-{tag}"));
        let _ = std::fs::remove_dir_all(&d);
        let out = crate::storage_locations::internal_root(&d).join("backups");
        std::fs::create_dir_all(&out).unwrap();
        let rt = crate::app::runtime_dir();
        std::fs::create_dir_all(&rt).unwrap();
        let snap = rt.join(format!("bk-list-{tag}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&snap);
        rusqlite::Connection::open(&snap).unwrap().execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT);").unwrap();
        let made = create_backup(snap.to_str().unwrap(), out.to_str().unwrap(), "manual", 5, &d).await.unwrap();
        let _ = std::fs::remove_file(&snap);
        (d, out, made["name"].as_str().unwrap().to_string())
    }

    #[tokio::test]
    async fn a_backup_is_fetched_as_stored_and_never_through_a_link() {
        let (d, out, name) = one_backup("fetch").await;
        let dir = out.to_str().unwrap();
        let mut w: Vec<u8> = vec![];
        fetch_backup(dir, &name, &d, &mut w).await.unwrap();
        let end = w.iter().position(|b| *b == b'\n').unwrap();
        let h: NetdResponse = serde_json::from_slice(&w[..end]).unwrap();
        let stored = std::fs::read(out.join(&name)).unwrap();
        assert_eq!(h.data["size"].as_u64(), Some(stored.len() as u64));
        assert_eq!(&w[end + 1..], &stored[..], "byte for byte, still encrypted");
        // A name that isn't a backup's, a missing one, a link in its place: an error header.
        let link = "tapkvm-backup-x-v1-1700000000-manual.tapkvmbak";
        std::os::unix::fs::symlink("/etc/passwd", out.join(link)).unwrap();
        for (n, want) in
            [("../../etc/passwd", "not a backup's name"), ("tapkvm-backup-gone-1.tar.gz", "no backup named"), (link, "not a regular file")]
        {
            let mut w: Vec<u8> = vec![];
            fetch_backup(dir, n, &d, &mut w).await.unwrap();
            let h: NetdResponse = serde_json::from_slice(&w[..w.len() - 1]).unwrap();
            assert!(h.error.unwrap().contains(want), "{n}");
        }
        // Opened without following links, only as a regular file.
        assert!(open_nofollow(&out.join(link), link).unwrap_err().to_string().contains("Was it replaced by a link?"));
        assert!(open_nofollow(&out, "folder").unwrap_err().to_string().contains("not a regular file"));
        assert!(open_nofollow(&out.join(&name), &name).is_ok());
    }

    /// Re-audit: root's work files for a backup are never in the server's run
    /// folder, where the server can rename or replace them while tar reads.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_backup_never_puts_root_files_in_the_server_run_folder() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        let watch = std::thread::spawn(move || {
            let mut seen = vec![];
            while !s2.load(Relaxed) && seen.is_empty() {
                for e in std::fs::read_dir(crate::app::runtime_dir()).into_iter().flatten().flatten() {
                    let n = e.file_name().to_string_lossy().into_owned();
                    if n.starts_with("manifest-") {
                        seen.push(n);
                    }
                }
            }
            seen
        });
        for i in 0..3 {
            one_backup(&format!("work-{i}")).await;
        }
        stop.store(true, Relaxed);
        assert_eq!(watch.join().unwrap(), Vec::<String>::new(), "root's work folder was in the server's run folder");
    }

    #[tokio::test]
    async fn the_list_marks_damaged_backups_and_refuses_folders_elsewhere() {
        let (d, out, name) = one_backup("damaged").await;
        let bad = "tapkvm-backup-x-v1-1700000001-manual.tapkvmbak";
        std::fs::write(out.join(bad), b"TAPKVMBK garbage").unwrap();
        std::fs::create_dir_all(out.join("tapkvm-backup-dir-v1-1700000002-manual.tapkvmbak")).unwrap();
        std::fs::write(out.join("notes.txt"), b"x").unwrap();
        let l = list_backups(out.to_str().unwrap(), &d).await.unwrap();
        let items = l["backups"].as_array().unwrap();
        assert_eq!(items.len(), 2, "folders and other files are not backups: {l}");
        let get = |n: &str| items.iter().find(|i| i["name"] == n).unwrap().clone();
        assert_eq!(get(bad)["damaged"], true);
        assert_eq!((get(&name)["encrypted"].as_bool(), get(&name)["this_device"].as_bool()), (Some(true), Some(true)));
        let elsewhere = d.join("not-a-location");
        std::fs::create_dir_all(&elsewhere).unwrap();
        assert!(list_backups(elsewhere.to_str().unwrap(), &d).await.is_err());
        let none = list_backups(d.join("missing").to_str().unwrap(), &d).await.unwrap();
        assert_eq!(none["backups"], json!([]));
    }

    #[tokio::test]
    async fn a_backup_sent_by_the_browser_is_prepared_for_restoring() {
        let (d, out, name) = one_backup("upload").await;
        let bytes = std::fs::read(out.join(&name)).unwrap();
        let v = restore(&mut &bytes[..], bytes.len() as u64, None, &d, "wlan0").await.unwrap();
        assert_eq!(v["report"]["encrypted"], true, "{v}");
        assert!(v["token"].as_str().is_some_and(|t| t.len() == 32));
        // Too large: refused, and the upload read to the end.
        let mut r: &[u8] = b"whatever was sent";
        assert_eq!(restore(&mut r, MAX_RESTORE + 1, None, &d, "").await.unwrap_err().to_string(), "backup too large");
        assert!(r.is_empty());
        // Cut short on the way.
        assert!(restore(&mut &bytes[..10], bytes.len() as u64, None, &d, "").await.is_err());
        // From the list, by name.
        let v = restore_from_list(out.to_str().unwrap(), &name, None, &d, "").await.unwrap();
        assert_eq!(v["report"]["kind"], "manual");
    }
}
