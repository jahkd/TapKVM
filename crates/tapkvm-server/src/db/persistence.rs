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
            tracing::error!("database flush verification failed (read-back hash mismatch); retrying");
        }
        if !ok {
            let _ = std::fs::remove_file(&tmp);
            anyhow::bail!("database flush verification failed twice; previous file kept");
        }
        // 4. Rotate generations, 5. install, 6. sidecar, 7. fsync dir.
        if path.exists() {
            std::fs::rename(&path, with_suffix(&path, ".prev"))?;
            let _ = std::fs::rename(sidecar(&path), sidecar(&with_suffix(&path, ".prev")));
        }
        std::fs::rename(&tmp, &path)?;
        let side_tmp = with_suffix(&sidecar(&path), ".tmp");
        std::fs::write(&side_tmp, format!("{hash}  tapkvm.db\n"))?;
        std::fs::rename(&side_tmp, sidecar(&path))?;
        if let Some(dir) = path.parent()
            && let Ok(d) = std::fs::File::open(dir)
        {
            let _ = d.sync_all();
        }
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
