//! The HID device files and the writer thread that owns them.
//!
//! Part of remote keyboard/mouse (`kvm/mod.rs` has the controller and settings; D44).

use super::*;

// ---------------------------------------------------------------- devices

pub(crate) enum Report {
    Keyboard([u8; 8]),
    Mouse(Vec<u8>),
}

/// How long to drop reports after the host stopped reading (cable unplugged,
/// source off), so they don't pile up and replay late.
pub(crate) const HOST_GONE_PAUSE: Duration = Duration::from_secs(2);

/// Writer thread: owns the HID device files and writes every report **in
/// order, none skipped** — a lost relative move would leave the pointer in the
/// wrong place, and a drawn unlock pattern needs every point. Files are reopened
/// after an error, so a re-created gadget (mode change, replug) is picked up.
pub(crate) fn writer(kb: PathBuf, mouse: PathBuf, rx: std::sync::mpsc::Receiver<Report>, last_error: Arc<Mutex<Option<String>>>) {
    let mut files: HashMap<PathBuf, std::fs::File> = HashMap::new();
    let mut paused_until: Option<Instant> = None;
    while let Ok(r) = rx.recv() {
        if paused_until.is_some_and(|t| Instant::now() < t) {
            continue;
        }
        let (path, bytes) = match &r {
            Report::Keyboard(b) => (&kb, b.to_vec()),
            Report::Mouse(b) => (&mouse, b.clone()),
        };
        let res = write_report(&mut files, path, &bytes);
        paused_until = res.is_err().then(|| Instant::now() + HOST_GONE_PAUSE);
        *last_error.lock().unwrap() = res.err().map(|e| format!("{}: {e}", path.display()));
    }
}

pub(crate) fn write_report(files: &mut HashMap<PathBuf, std::fs::File>, path: &PathBuf, bytes: &[u8]) -> std::io::Result<()> {
    // The host polls every 1 ms (high speed) or 10 ms (full speed); wait up to ~0.8 s.
    for attempt in 0..20 {
        if !files.contains_key(path) {
            let f = open_nonblocking(path)?;
            files.insert(path.clone(), f);
        }
        let f = files.get_mut(path).unwrap();
        match f.write(bytes) {
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                // The host hasn't read the previous report yet (or isn't connected).
                std::thread::sleep(Duration::from_millis(if attempt < 5 { 5 } else { 50 }));
            }
            Err(e) => {
                files.remove(path);
                return Err(e);
            }
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "USB host is not reading (cable unplugged or host off?)"))
}

pub(crate) fn open_nonblocking(path: &PathBuf) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NONBLOCK);
    }
    o.open(path)
}
