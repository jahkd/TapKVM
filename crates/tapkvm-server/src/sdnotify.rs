//! Minimal systemd notification protocol (`sd_notify(3)`) for G1.
//!
//! With `Type=notify` + `WatchdogSec=` in the unit, systemd restarts the
//! service if `WATCHDOG=1` stops arriving — catching hangs, not just crashes.
//! We ping only after checking that the important locks and the database
//! answer, so a deadlocked server stops pinging and gets restarted.
//! No dependency: one datagram to `$NOTIFY_SOCKET` (path or `@abstract`).

use std::time::Duration;

/// Send `state` (e.g. `"READY=1"`) to systemd. Returns false when not running
/// under systemd (no `NOTIFY_SOCKET`) or on error; never panics.
pub fn notify(state: &str) -> bool {
    match std::env::var_os("NOTIFY_SOCKET") {
        Some(p) => send_to(&p.to_string_lossy(), state).is_ok(),
        None => false,
    }
}

#[cfg(target_os = "linux")]
fn send_to(path: &str, state: &str) -> std::io::Result<()> {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixDatagram};
    let sock = UnixDatagram::unbound()?;
    let addr = match path.strip_prefix('@') {
        Some(abs) => SocketAddr::from_abstract_name(abs.as_bytes())?,
        None => SocketAddr::from_pathname(path)?,
    };
    // Never wait (D142): a datagram socket whose reader is slow or stuck has
    // a full queue, and a blocking send froze the async workers, the whole
    // server with them (it could no longer even stop). A missed watchdog
    // ping is retried at the next one; systemd decides what a gap means.
    sock.set_nonblocking(true)?;
    sock.send_to_addr(state.as_bytes(), &addr)?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn send_to(_path: &str, _state: &str) -> std::io::Result<()> {
    Err(std::io::Error::other("sd_notify is Linux-only"))
}

/// Ping interval: half of `WATCHDOG_USEC` (systemd's recommendation), if the
/// watchdog is enabled for this process.
pub fn watchdog_interval() -> Option<Duration> {
    let usec: u64 = std::env::var("WATCHDOG_USEC").ok()?.parse().ok()?;
    if let Some(pid) = std::env::var("WATCHDOG_PID").ok().and_then(|p| p.parse::<u32>().ok())
        && pid != std::process::id()
    {
        return None;
    }
    (usec > 0).then(|| Duration::from_micros(usec / 2))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixDatagram;

    /// D142: a reader that stops reading (a full queue) makes a send fail at
    /// once instead of blocking the caller (it froze the server's workers).
    #[test]
    fn a_full_socket_never_blocks_the_sender() {
        let p = crate::testtmp::dir("sdnotify-full.sock");
        let _ = std::fs::remove_file(&p);
        let _rx = UnixDatagram::bind(&p).unwrap(); // never read
        let path = p.display().to_string();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut failed = 0;
            for _ in 0..5000 {
                failed += usize::from(send_to(&path, "WATCHDOG=1").is_err());
            }
            let _ = done_tx.send(failed);
        });
        let failed = done_rx.recv_timeout(std::time::Duration::from_secs(10)).expect("5000 sends to a full socket blocked");
        assert!(failed > 0, "the queue never filled ({failed} failures)");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn sends_to_path_and_abstract_sockets() {
        let dir = crate::testtmp::dir("sdn");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("notify.sock");
        let _ = std::fs::remove_file(&p);
        let rx = UnixDatagram::bind(&p).unwrap();
        send_to(p.to_str().unwrap(), "READY=1").unwrap();
        let mut b = [0u8; 64];
        let n = rx.recv(&mut b).unwrap();
        assert_eq!(&b[..n], b"READY=1");

        use std::os::linux::net::SocketAddrExt;
        let name = format!("tapkvm-sdn-test-{}", std::process::id());
        let a = std::os::unix::net::SocketAddr::from_abstract_name(name.as_bytes()).unwrap();
        let rx2 = UnixDatagram::bind_addr(&a).unwrap();
        send_to(&format!("@{name}"), "WATCHDOG=1").unwrap();
        let n = rx2.recv(&mut b).unwrap();
        assert_eq!(&b[..n], b"WATCHDOG=1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_socket_is_an_error_not_a_panic() {
        assert!(send_to("/nonexistent/tapkvm.sock", "READY=1").is_err());
    }
}
