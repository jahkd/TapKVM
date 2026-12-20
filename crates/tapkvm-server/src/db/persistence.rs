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
            let was = self.critical_since.lock().unwrap().take();
            (d.to_vec(), c.total_changes(), was)
        };
        let r = self.write_snapshot(&path, bytes, changes);
        if r.is_err()
            && let Some(t) = was_critical
        {
            // Failed: keep the pending flag so the 10 s retry happens.
            let mut cs = self.critical_since.lock().unwrap();
            if cs.is_none() {
                *cs = Some(t);
            }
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
                let mut f = std::fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
                f.write_all(&bytes)?;
                f.sync_all()?;
            }
            if sha256_hex(&std::fs::read(&tmp)?) == hash {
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

    /// Consistent copy of the RAM DB (for backups).
    pub fn snapshot_to(&self, dest: &Path) -> Result<()> {
        let bytes = self.c().serialize(MAIN_DB)?.to_vec();
        std::fs::write(dest, bytes)?;
        Ok(())
    }
}

/// Write `bytes` to `p` and fsync it.
fn write_synced(p: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(p).with_context(|| format!("creating {}", p.display()))?;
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
