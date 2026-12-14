//! File-system calls on folders that may be network shares, kept off the
//! async workers and given a deadline (item 4).
//!
//! A share whose server went away (NFS hard mounts above all) can leave a
//! `stat` or `readdir` waiting for minutes. Run directly in a request
//! handler, that wait holds one of the server's two worker threads; two such
//! requests stall every page and the video. [`run`] does the call on a
//! blocking thread and answers "folder not answering" after [`TIMEOUT`]; the
//! thread finishes (or stays stuck) on its own without holding anything else.

use std::path::Path;
use std::time::Duration;

/// How long a folder may take to answer one call.
pub const TIMEOUT: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(3) };

/// The words every "the share doesn't answer" message carries.
pub const NOT_ANSWERING: &str = "folder not answering";

#[derive(Debug, PartialEq, Eq)]
pub struct Timeout;

/// `f` on a blocking thread, or [`Timeout`] after `limit`.
pub async fn within<T: Send + 'static>(limit: Duration, f: impl FnOnce() -> T + Send + 'static) -> Result<T, Timeout> {
    match tokio::time::timeout(limit, tokio::task::spawn_blocking(f)).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => std::panic::resume_unwind(e.into_panic()),
        Err(_) => Err(Timeout),
    }
}

/// `f` (which touches `dir`) within [`TIMEOUT`]; a late answer becomes
/// "<dir>: folder not answering (…)".
pub async fn run<T: Send + 'static>(dir: &Path, f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    within(TIMEOUT, f).await.map_err(|_| not_answering(dir))
}

/// [`run`] for a change (creating a folder): `f` gets a "too late?" check to
/// call after the waiting part and before it changes anything, so a share
/// that answers only after the caller gave up gets nothing written.
pub async fn run_change<T: Send + 'static>(dir: &Path, f: impl FnOnce(&dyn Fn() -> bool) -> T + Send + 'static) -> Result<T, String> {
    let late = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let l = late.clone();
    let r = within(TIMEOUT, move || f(&|| l.load(std::sync::atomic::Ordering::SeqCst))).await;
    if r.is_err() {
        late.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    r.map_err(|_| not_answering(dir))
}

pub fn not_answering(dir: &Path) -> String {
    format!("{}: {NOT_ANSWERING} (a network share whose server is off or unreachable?)", dir.display())
}

/// Tests: file-system helpers call this first; a folder under a prefix given
/// to [`hang`] then waits like a dead share until the guard is dropped.
#[inline]
pub fn test_hang(_dir: &Path) {
    #[cfg(test)]
    while HUNG.lock().unwrap().iter().any(|p| _dir.starts_with(p)) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
static HUNG: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Folders under `prefix` stop answering until the guard is dropped.
#[cfg(test)]
pub fn hang(prefix: &Path) -> Hung {
    HUNG.lock().unwrap().push(prefix.to_path_buf());
    Hung(prefix.to_path_buf())
}
#[cfg(test)]
pub struct Hung(std::path::PathBuf);
#[cfg(test)]
impl Drop for Hung {
    fn drop(&mut self) {
        HUNG.lock().unwrap().retain(|p| p != &self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Like the server: two workers. Three calls that hang (more than the
    /// workers) time out, and other work goes on meanwhile.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_hung_call_times_out_and_never_holds_a_worker() {
        let t0 = Instant::now();
        let hung: Vec<_> =
            (0..3).map(|_| tokio::spawn(within(Duration::from_millis(200), || std::thread::sleep(Duration::from_secs(5))))).collect();
        let other = tokio::spawn(async { tokio::time::sleep(Duration::from_millis(10)).await });
        tokio::time::timeout(Duration::from_millis(150), other).await.expect("other work runs while three calls hang").unwrap();
        for h in hung {
            assert_eq!(h.await.unwrap(), Err(Timeout));
        }
        assert!(t0.elapsed() < Duration::from_secs(1), "{:?}", t0.elapsed());
        assert_eq!(within(Duration::from_secs(1), || 7).await, Ok(7), "a fast call returns its value");
    }

    #[tokio::test]
    async fn the_hang_hook_holds_only_its_folders_and_lets_go() {
        let d = crate::testtmp::dir("fsprobe-hang");
        let g = hang(&d);
        let inside = d.join("share/rec");
        let e = run(&inside, {
            let p = inside.clone();
            move || test_hang(&p)
        })
        .await
        .unwrap_err();
        assert!(e.contains(NOT_ANSWERING) && e.contains("share/rec"), "{e}");
        assert_eq!(run(Path::new("/elsewhere"), || test_hang(Path::new("/elsewhere"))).await, Ok(()));
        drop(g);
        let p = inside.clone();
        assert_eq!(run(&inside, move || test_hang(&p)).await, Ok(()), "answers again");
    }
}
