//! Serial console of the HDMI source (DECISIONS.md D76): its text console in
//! the admin page, next to the picture.
//!
//! Many machines (servers, routers, single-board computers, some recorders)
//! have a serial console that works when the screen shows nothing: boot
//! loader, kernel messages, a login prompt. A USB-serial cable, or this
//! board's own UART pins, connects it; this module shows it in the same
//! terminal window as the web terminal (D66).
//!
//! * Off by default (`console.enabled`, `console.port`, `console.baud`;
//!   elevation to change). The port is a serial device only (same rule as the
//!   keyboard/mouse adapters, D72) and must not be the one such an adapter uses.
//! * The server stays unprivileged: the root helper gives it that one port
//!   (`serial_grant`), and the server reads and writes it itself.
//! * Needs `console.use` and an elevated session to open (single-use 60 s
//!   token, like the web terminal). One person at a time: a serial line has
//!   one screen.
//! * Ends with the admin page session, when the permission is removed, when
//!   it is turned off, after 15 minutes without typing, or at the session
//!   limit.
//! * Audited: `console.open` and `console.close` (duration, byte counts).
//!   What is typed and shown is **not** recorded: it contains passwords.
//!
//! WebSocket messages are the web terminal's: binary = bytes both ways, text
//! `{"closed":"reason"}` from the server; plus `{"break":true}` from the
//! browser, which sends a serial BREAK (SysRq on Linux, the boot monitor on
//! some machines). Window-size messages are ignored: a serial line has no size.

use crate::app::App;
use crate::perm::Perm;
use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tracing::info;

pub const IDLE: Duration = Duration::from_secs(15 * 60);
pub const BAUDS: [u32; 5] = crate::kvm::adapter::BAUDS;
static OPEN: AtomicBool = AtomicBool::new(false);

/// Marks the console as in use until dropped.
struct Slot;
impl Slot {
    fn take() -> Option<Slot> {
        OPEN.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).ok().map(|_| Slot)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        OPEN.store(false, Ordering::SeqCst);
    }
}

pub fn in_use() -> bool {
    OPEN.load(Ordering::SeqCst)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cfg {
    pub enabled: bool,
    pub port: String,
    pub baud: u32,
}

impl Cfg {
    pub fn load(app: &App) -> Self {
        Self {
            enabled: app.setting_bool("console.enabled", false),
            port: app.db.setting("console.port").ok().flatten().unwrap_or_default(),
            baud: app.setting_u32("console.baud", 115_200),
        }
    }
}

/// Why the console can't be used with these settings, if it can't.
/// `kvm_port` = the serial port a keyboard/mouse adapter is using, if any.
pub fn problem(c: &Cfg, kvm_port: Option<&str>) -> Option<String> {
    if !c.enabled {
        return Some("the serial console is off (Settings → Serial console)".into());
    }
    if c.port.is_empty() {
        return Some("choose the serial port the source's console is connected to".into());
    }
    if !crate::kvm::adapter::valid_port(&c.port) {
        return Some(format!("not a serial port: {}", c.port));
    }
    if !BAUDS.contains(&c.baud) {
        return Some(format!("unsupported speed: {}", c.baud));
    }
    // Compared as written and as resolved: /dev/serial/by-id/… is a link.
    let same = |a: &str, b: &str| a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y);
    if kvm_port.is_some_and(|k| same(k, &c.port)) {
        return Some("that port is the keyboard/mouse adapter's (Settings → Remote control): the console needs its own".into());
    }
    None
}

/// The serial port a keyboard/mouse adapter (D72) is set to, if one is in use.
pub fn kvm_port(app: &App) -> Option<String> {
    let k = crate::kvm::KvmSettings::load(app);
    (k.enabled && k.adapter.is_serial() && !k.serial_port.is_empty()).then_some(k.serial_port)
}

/// An open serial port for async use (the fd is non-blocking).
#[cfg(unix)]
pub struct Port(tokio::io::unix::AsyncFd<std::fs::File>);

#[cfg(unix)]
impl Port {
    pub fn open(path: &std::path::Path, baud: u32) -> std::io::Result<Port> {
        let f = crate::kvm::devices::open_serial(path, baud)?;
        // SAFETY: the file owns a valid descriptor that is neither replaced nor
        // closed while the `AsyncFd` owns it.
        Ok(Port(unsafe { tokio::io::unix::AsyncFd::register(f) }?))
    }

    /// `Ok(0)` = the port went away (cable unplugged).
    pub async fn read(&self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::io::Read;
        loop {
            let mut g = self.0.readable().await?;
            if let Ok(r) = g.try_io(|f| f.get_ref().read(buf)) {
                return r;
            }
        }
    }

    pub async fn write_all(&self, mut data: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        while !data.is_empty() {
            let mut g = self.0.writable().await?;
            match g.try_io(|f| f.get_ref().write(data)) {
                Ok(Ok(0)) => return Err(std::io::ErrorKind::WriteZero.into()),
                Ok(Ok(n)) => data = &data[n..],
                Ok(Err(e)) => return Err(e),
                Err(_) => {} // not ready after all: wait again
            }
        }
        Ok(())
    }

    /// A serial BREAK (about a quarter of a second of line-low).
    pub fn send_break(&self) {
        use std::os::fd::AsRawFd;
        // SAFETY: the fd is open for as long as `self` lives.
        unsafe { libc::tcsendbreak(self.0.get_ref().as_raw_fd(), 0) };
    }
}

fn wants_break(t: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(t).is_ok_and(|v| v["break"] == true)
}

#[cfg(unix)]
pub async fn handle(sock: WebSocket, app: Arc<App>, addr: SocketAddr) {
    let ip = addr.ip().to_string();
    let (mut tx, mut rx) = sock.split();
    let closed = |why: &str| Message::Text(serde_json::json!({ "closed": why }).to_string().into());
    let first = tokio::time::timeout(Duration::from_secs(10), rx.next()).await;
    let Ok(Some(Ok(Message::Text(t)))) = first else { return };
    let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
    let token = v["token"].as_str().unwrap_or("").to_string();
    // A wrong or reused token counts against the address like a bad sign-in.
    if !app.login_ip.allowed(&ip) {
        let _ = tx.send(closed("too many attempts; try again later")).await;
        return;
    }
    let Some(s) = app.sessions.lookup(&token).filter(|s| s.kind == "console") else {
        app.login_ip.fail(&ip);
        crate::api::audit(&app, "-", &ip, "console.open", "", "failed: invalid, expired or already used token");
        let _ = tx.send(closed("invalid or expired token")).await;
        return;
    };
    app.sessions.delete(&token); // single use
    let parent = s.parent.clone().unwrap_or_default();
    let cfg = Cfg::load(&app);
    let refuse =
        if !s.perms.contains(&Perm::ConsoleUse) { Some("not allowed".to_string()) } else { problem(&cfg, kvm_port(&app).as_deref()) };
    if let Some(why) = refuse {
        let _ = tx.send(closed(&why)).await;
        return;
    }
    let what = format!("{} at {} baud", cfg.port, cfg.baud);
    let fail = |why: String| {
        crate::api::audit(&app, &s.username, &ip, "console.open", &what, &format!("failed: {why}"));
        closed(&why)
    };
    let Some(_slot) = Slot::take() else {
        let _ = tx.send(fail("someone else has the serial console open".into())).await;
        return;
    };
    // The helper gives the server this one port; then the server opens it.
    let granted = match app.netd.request(&crate::netctl::NetdRequest::SerialGrant { port: cfg.port.clone() }).await {
        Ok(r) if r.ok => Ok(()),
        Ok(r) => Err(r.error.unwrap_or_else(|| "refused".into())),
        Err(e) => Err(e.to_string()),
    };
    let port = match granted.and_then(|_| Port::open(std::path::Path::new(&cfg.port), cfg.baud).map_err(|e| format!("{}: {e}", cfg.port))) {
        Ok(p) => p,
        Err(e) => {
            let _ = tx.send(fail(e)).await;
            return;
        }
    };
    crate::api::audit(&app, &s.username, &ip, "console.open", &what, "ok");
    info!("serial console: {} opened {what}", s.username);
    let started = Instant::now();
    let max = Duration::from_secs(crate::sessions_cfg::SessionTimes::load(&app).max_hours as u64 * 3600);
    let mut buf = vec![0u8; 4096];
    let mut last_input = Instant::now();
    let (mut bytes_in, mut bytes_out) = (0u64, 0u64);
    let mut check = tokio::time::interval(Duration::from_secs(5));
    let why: String = loop {
        tokio::select! {
            n = port.read(&mut buf) => match n {
                Ok(0) | Err(_) => {
                    let w = "the serial port went away (cable unplugged?)";
                    let _ = tx.send(closed(w)).await;
                    break w.into();
                }
                Ok(n) => {
                    bytes_out += n as u64;
                    if tx.send(Message::Binary(buf[..n].to_vec().into())).await.is_err() { break "browser closed".into(); }
                }
            },
            m = rx.next() => match m {
                Some(Ok(Message::Binary(b))) => {
                    last_input = Instant::now();
                    bytes_in += b.len() as u64;
                    // A stuck line (flow control, nothing listening) must not hang the session.
                    match tokio::time::timeout(Duration::from_secs(5), port.write_all(&b)).await {
                        Ok(Ok(())) => {}
                        _ => {
                            let w = "the serial port is not accepting data";
                            let _ = tx.send(closed(w)).await;
                            break w.into();
                        }
                    }
                }
                Some(Ok(Message::Text(t))) => {
                    if wants_break(&t) {
                        last_input = Instant::now();
                        port.send_break();
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break "browser closed".into(),
                Some(Ok(_)) => {}
            },
            _ = check.tick() => {
                if let Some(w) = still_allowed(&app, &s, &parent, &cfg, started, max, last_input) {
                    let _ = tx.send(closed(&w)).await;
                    break w;
                }
            }
        }
    };
    crate::api::audit(
        &app,
        &s.username,
        &ip,
        "console.close",
        &format!("{what}, after {}s, {bytes_in} bytes typed, {bytes_out} bytes shown: {why}", started.elapsed().as_secs()),
        "ok",
    );
    info!("serial console: {} closed ({why})", s.username);
}

#[cfg(not(unix))]
pub async fn handle(_sock: WebSocket, _app: Arc<App>, _addr: SocketAddr) {}

#[allow(clippy::too_many_arguments)]
fn still_allowed(
    app: &App,
    s: &crate::db::Session,
    parent: &str,
    opened: &Cfg,
    started: Instant,
    max: Duration,
    last_input: Instant,
) -> Option<String> {
    // Any change of the settings (off, another port or speed) ends the session.
    if Cfg::load(app) != *opened {
        return Some("the serial console settings were changed".into());
    }
    if !app.sessions.web_alive(parent) {
        return Some("your admin page session ended".into());
    }
    if app.sessions.web_locked(parent) {
        return Some("you locked elevated mode".into());
    }
    match app.db.user_perms(s.user_id) {
        Ok(p) if p.contains(&Perm::ConsoleUse) => {}
        _ => return Some("serial console permission removed".into()),
    }
    if last_input.elapsed() >= IDLE {
        return Some("15 minutes without input".into());
    }
    if started.elapsed() >= max {
        return Some("session time limit reached".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_checked_before_a_port_is_touched() {
        let ok = Cfg { enabled: true, port: "/dev/ttyUSB0".into(), baud: 115_200 };
        assert_eq!(problem(&ok, None), None);
        assert_eq!(problem(&ok, Some("/dev/ttyACM0")), None);
        assert!(problem(&Cfg { enabled: false, ..ok.clone() }, None).unwrap().contains("off"));
        assert!(problem(&Cfg { port: String::new(), ..ok.clone() }, None).unwrap().contains("choose"));
        for bad in ["/dev/sda", "/etc/shadow", "/dev/mem", "ttyUSB0", "/dev/ttyUSB0/../sda"] {
            assert!(problem(&Cfg { port: bad.into(), ..ok.clone() }, None).unwrap().contains("not a serial port"), "{bad}");
        }
        assert!(problem(&Cfg { baud: 1234, ..ok.clone() }, None).unwrap().contains("speed"));
        assert!(problem(&ok, Some("/dev/ttyUSB0")).unwrap().contains("keyboard/mouse adapter"));
    }

    #[test]
    fn one_console_at_a_time() {
        // Serialised with nothing else: this is the only test that takes the slot.
        let a = Slot::take().expect("free");
        assert!(in_use() && Slot::take().is_none());
        drop(a);
        assert!(!in_use());
        assert!(Slot::take().is_some());
        assert!(!in_use(), "dropped at the end of the statement");
    }

    #[test]
    fn break_requests() {
        assert!(wants_break(r#"{"break":true}"#));
        for no in [r#"{"break":false}"#, r#"{"resize":[80,24]}"#, "break", ""] {
            assert!(!wants_break(no), "{no}");
        }
    }

    /// Bytes go both ways through a real terminal device (a pseudo-terminal
    /// standing in for the serial cable).
    #[cfg(unix)]
    #[tokio::test]
    async fn bytes_cross_the_port_both_ways() {
        use std::io::{Read, Write};
        use std::os::fd::FromRawFd;
        let (mut m, mut s) = (0, 0);
        let mut name = [0 as libc::c_char; 128];
        // SAFETY: openpty fills two fds and the name buffer, all valid for the call.
        let rc = unsafe { libc::openpty(&mut m, &mut s, name.as_mut_ptr(), std::ptr::null(), std::ptr::null()) };
        assert_eq!(rc, 0, "openpty");
        // SAFETY: both fds were just returned by openpty and are owned here.
        let (mut master, _slave) = unsafe { (std::fs::File::from_raw_fd(m), std::fs::File::from_raw_fd(s)) };
        // SAFETY: openpty wrote a NUL-terminated path.
        let path = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }.to_str().unwrap().to_string();
        let port = Port::open(std::path::Path::new(&path), 115_200).unwrap();

        master.write_all(b"login: ").unwrap();
        let mut buf = [0u8; 64];
        let n = tokio::time::timeout(Duration::from_secs(2), port.read(&mut buf)).await.expect("data arrives").unwrap();
        assert_eq!(&buf[..n], b"login: ");

        port.write_all(b"root\r").await.unwrap();
        let mut got = [0u8; 5];
        master.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"root\r", "raw mode: bytes are passed through unchanged");
        port.send_break(); // must not fail or block on a device without BREAK
    }
}
