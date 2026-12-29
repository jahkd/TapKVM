//! Saving the in-RAM database to the SD card: when, how, and checking what was written (D16, D52).
//!
//! Part of [`Db`] (`db/mod.rs` has the types, the schema and opening).

use super::*;

impl Db {
    // ------------------------------------------------------------ persistence

    /// Security-relevant data changed: flush within ~10 s.
    pub fn mark_critical(&self) {
        let mut c = self.critical_since.lock().unwrap();
        if c.is_none() {
            *c = Some(Instant::now());
        }
    }

    /// True if a critical change has waited at least `after`.
    pub fn critical_due(&self, after: Duration) -> bool {
        self.critical_since.lock().unwrap().is_some_and(|t| t.elapsed() >= after)
    }

    /// Serialise the RAM DB and write it to disk with verification (see module docs).
    pub fn flush(&self) -> Result<FlushResult> {
        let Some(path) = self.path.clone() else { return Ok(FlushResult::NoFile) };
        let _only_one = self.flush_lock.lock().unwrap();
        // 1. Consistent snapshot. Writers wait on the DB lock for these few ms.
        //    The "security change pending" flag is taken while the DB lock is
        //    held: a writer blocked on the lock marks it again afterwards, so
        //    its change (not in this snapshot) still gets its 10 s flush.
        let (bytes, changes, was_critical) = {
            let mut c = self.c();
            let d = c.serialize(MAIN_DB)?;
            let was = self.critical_since.lock().unwrap().take().is_some();
            (d.to_vec(), c.total_changes(), was)
        };
        let r = self.write_snapshot(&path, bytes, changes);
        if r.is_err() && was_critical {
            // Failed: keep it pending, with the wait from now, so the next
            // attempt is in 10 s and not at once.
            self.critical_since.lock().unwrap().get_or_insert_with(Instant::now);
        }
        r
    }

    pub(super) fn write_snapshot(&self, path: &Path, bytes: Vec<u8>, changes: u64) -> Result<FlushResult> {
        let path = path.to_path_buf();
        if changes == self.flushed_changes.load(Ordering::Relaxed) && path.exists() {
            return Ok(FlushResult::Unchanged);
        }
        let hash = sha256_hex(&bytes);
        let tmp = with_suffix(&path, ".tmp");
        // 2. Write + fsync, 3. read back + verify (retry once on mismatch).
        let mut ok = false;
        for _ in 0..2 {
            {
                use std::io::Write;
                let mut f = create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
                f.write_all(&bytes)?;
                f.sync_all()?;
            }
            if sha256_hex(&read_from_disk(&tmp)?) == hash {
                ok = true;
                break;
            }
            tracing::error!("database flush verification failed (read-back hash mismatch). Trying again");
        }
        if !ok {
            let _ = std::fs::remove_file(&tmp);
            anyhow::bail!("database flush verification failed twice. The previous file is kept");
        }
        crash_point(1)?;
        // 4. The new file's checksum, durable before anything is renamed (D142:
        //    the sidecar used to be written after the rotation without an
        //    fsync, so a power cut could leave it empty next to a complete
        //    database, which was then set aside as damaged).
        let side_tmp = with_suffix(&sidecar(&path), ".tmp");
        write_synced(&side_tmp, format!("{hash}  tapkvm.db\n").as_bytes())?;
        crash_point(2)?;
        // 5. Rotate generations, then make the rotation durable.
        if path.exists() {
            std::fs::rename(&path, with_suffix(&path, ".prev"))?;
            crash_point(3)?;
            if sidecar(&path).exists() {
                std::fs::rename(sidecar(&path), sidecar(&with_suffix(&path, ".prev")))?;
            }
            sync_dir(&path)?;
        }
        crash_point(4)?;
        // 6. Install the new file and its checksum, then make that durable.
        std::fs::rename(&tmp, &path)?;
        crash_point(5)?;
        std::fs::rename(&side_tmp, sidecar(&path))?;
        crash_point(6)?;
        sync_dir(&path)?;
        self.flushed_changes.store(changes, Ordering::Relaxed);
        Ok(FlushResult::Written { bytes: bytes.len(), sha256: hash })
    }

    /// Compare both saves with their checksums while the server runs, read from the disk and
    /// not from memory. The database in RAM is the good one: a save that changed on the disk
    /// is written again, so that the next start does not find the damage.
    pub fn check_saved(&self) -> Result<Vec<String>> {
        let Some(path) = self.path.clone() else { return Ok(vec![]) };
        let prev = with_suffix(&path, ".prev");
        let mut found = vec![];
        {
            let _no_save_now = self.flush_lock.lock().unwrap();
            let saved_before = self.flushed_changes.load(Ordering::Relaxed) != u64::MAX;
            for p in [&path, &prev] {
                let bad = if p.exists() { !verify_file(p).unwrap_or(false) } else { p == &path && saved_before };
                if bad {
                    found.push(p.file_name().unwrap_or_default().to_string_lossy().into_owned());
                    // Not kept: RAM has the good data, and a bad card must not fill up.
                    let _ = std::fs::remove_file(p);
                }
            }
        }
        if found.is_empty() {
            return Ok(found);
        }
        let names = found.join(", ");
        tracing::error!(
            "the saved database no longer matched its checksum ({names}). TapKVM writes it again. The storage of this device can be failing: make a backup to another drive"
        );
        self.audit("system", "", "db.repaired", &format!("did not match the checksum: {names}"), "ok")?;
        // Twice: the first save becomes the older one.
        for _ in 0..2 {
            self.flushed_changes.store(u64::MAX, Ordering::Relaxed);
            self.flush()?;
        }
        for p in [&path, &prev] {
            anyhow::ensure!(verify_file(p).unwrap_or(false), "{} is damaged again after a new save", p.display());
        }
        Ok(found)
    }

    /// Consistent copy of the RAM DB (for backups).
    pub fn snapshot_to(&self, dest: &Path) -> Result<()> {
        let bytes = self.c().serialize(MAIN_DB)?.to_vec();
        std::fs::write(dest, bytes)?;
        Ok(())
    }
}

/// What the disk has. Without this, Linux answers from its memory, and a bad write or a
/// cell that changed stays unseen. Best effort: data that is not on the disk yet stays in memory.
pub(super) fn read_from_disk(p: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open(p)?;
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: a valid open file. The call only drops clean pages of this file.
        unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    }
    let mut b = vec![];
    f.read_to_end(&mut b)?;
    Ok(b)
}

/// Who gets a new file at `p` when the user `euid` makes it.
#[cfg(unix)]
pub(crate) fn owner_for(p: &Path, euid: u32) -> Option<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(p.parent()?).ok()?;
    (euid == 0).then(|| (m.uid(), m.gid()))
}

/// Give the open file `f` to `owner` ([`owner_for`]) when it belongs to another account. True
/// when it did. Only a regular file with one name: the service account can put a second name of
/// a file of the system in its folder.
#[cfg(unix)]
pub(crate) fn give_to(
    f: &std::fs::File,
    owner: Option<(u32, u32)>,
    chown: &dyn Fn(&std::fs::File, u32, u32) -> std::io::Result<()>,
) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let Some((uid, gid)) = owner else { return Ok(false) };
    let m = f.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.uid() == uid {
        return Ok(false);
    }
    chown(f, uid, gid)?;
    Ok(true)
}

/// A new file at `p`, never through a link that waits there. Root makes it for the owner of
/// the folder: a command on the box may save while the server is stopped (D188).
fn create(p: &Path) -> Result<std::fs::File> {
    create_with(p, 0o666)
}

/// The same with the rights `mode` from the first moment (the umask applies).
pub(crate) fn create_with(p: &Path, mode: u32) -> Result<std::fs::File> {
    match std::fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, mode);
    #[cfg(not(unix))]
    let _ = mode;
    let f = o.open(p)?;
    #[cfg(unix)]
    if let Some((uid, gid)) = owner_for(p, crate::config::euid()) {
        std::os::unix::fs::fchown(&f, Some(uid), Some(gid))?;
    }
    Ok(f)
}

/// Write `bytes` to `p` and fsync it.
fn write_synced(p: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut f = create(p).with_context(|| format!("creating {}", p.display()))?;
    f.write_all(bytes)?;
    f.sync_all().with_context(|| format!("syncing {}", p.display()))?;
    Ok(())
}

/// fsync the folder holding `p`, so renames in it survive a power cut. Errors
/// are reported: a flush whose renames may not be durable is not a success.
fn sync_dir(p: &Path) -> Result<()> {
    let dir = p.parent().unwrap_or(Path::new("."));
    std::fs::File::open(dir).and_then(|d| d.sync_all()).with_context(|| format!("syncing folder {}", dir.display()))
}

#[cfg(test)]
thread_local! {
    /// Tests: the flush step at which to "lose power" (D142).
    pub(super) static CRASH_AT: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// A numbered point in a flush where a test can cut it short, leaving the
/// files exactly as a power cut there would.
fn crash_point(_n: u8) -> Result<()> {
    #[cfg(test)]
    if CRASH_AT.with(|c| c.get()) == _n {
        anyhow::bail!("simulated power cut at step {_n}");
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod owner_tests {
    use super::*;

    #[test]
    fn root_gives_the_files_to_the_owner_of_the_folder() {
        use std::os::unix::fs::MetadataExt;
        let dir = crate::testtmp::dir("persist-owner");
        std::fs::create_dir_all(&dir).unwrap();
        let m = std::fs::metadata(&dir).unwrap();
        assert_eq!(owner_for(&dir.join("tapkvm.db.tmp"), 0), Some((m.uid(), m.gid())));
        assert_eq!(owner_for(&dir.join("tapkvm.db.tmp"), 1000), None, "only root can give a file away");
    }

    /// `init` can come before the first start: the service must be able to open the lock.
    #[test]
    fn the_lock_never_follows_a_link() {
        let dir = crate::testtmp::dir("persist-lock-link");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let other = dir.join("other");
        std::os::unix::fs::symlink(&other, dir.join("tapkvm.lock")).unwrap();
        assert!(crate::db::DataLock::try_acquire(&dir).is_err());
        assert!(!other.exists(), "root made a file outside the folder");
        std::fs::remove_file(dir.join("tapkvm.lock")).unwrap();
        assert!(crate::db::DataLock::try_acquire(&dir).unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The folder belongs to the service account, and root saves there too.
    #[test]
    fn a_save_never_follows_a_link() {
        let dir = crate::testtmp::dir("persist-link");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let other = dir.join("other");
        std::fs::write(&other, "mine").unwrap();
        let p = dir.join("tapkvm.db");
        for f in [with_suffix(&p, ".tmp"), with_suffix(&sidecar(&p), ".tmp")] {
            std::os::unix::fs::symlink(&other, f).unwrap();
        }
        Db::open(&p).unwrap().flush().unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "mine");
        assert!(p.is_file() && !std::fs::symlink_metadata(&p).unwrap().is_symlink());
    }
}
