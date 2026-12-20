//! Where reports go, and the writer thread that owns the device files: the
//! board's own USB gadget (`/dev/hidg*`, D44) or a serial keyboard/mouse
//! adapter (D72, wire formats in `adapter.rs`).
//!
//! Part of remote keyboard/mouse (`kvm/mod.rs` has the controller and settings; D44).

use super::*;
use std::io::Read;
use std::path::Path;

// ---------------------------------------------------------------- devices

pub(crate) enum Report {
    Keyboard([u8; 8]),
    Mouse(Vec<u8>),
    /// "Are you there?" for a serial adapter. The answer (what it is, and
    /// whether the HDMI source has recognised it) comes back on the channel.
    Probe(Sender<ProbeResult>),
}

/// What an adapter said about itself, or why we couldn't ask.
pub type ProbeResult = Result<(String, bool), String>;

/// Where the writer sends reports. Shared with the writer thread and replaced
/// when the settings change, so a new adapter or port needs no restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Gadget { keyboard: PathBuf, mouse: PathBuf },
    Serial { adapter: Adapter, port: PathBuf, baud: u32 },
}

/// How long to drop reports after the host stopped reading (cable unplugged,
/// source off), so they don't pile up and replay late.
pub(crate) const HOST_GONE_PAUSE: Duration = Duration::from_secs(2);
/// How long an adapter gets to answer a probe.
pub(crate) const PROBE_WAIT: Duration = Duration::from_millis(400);

/// Writer thread: owns the device files and writes every report **in order,
/// none skipped**: a lost relative move would leave the pointer in the wrong
/// place, and a drawn unlock pattern needs every point. Files are reopened
/// after an error, so a re-created gadget (mode change, replug) or a
/// re-plugged adapter is picked up.
pub(crate) fn writer(output: Arc<Mutex<Output>>, rx: std::sync::mpsc::Receiver<Report>, last_error: Arc<Mutex<Option<String>>>) {
    let mut files: HashMap<PathBuf, std::fs::File> = HashMap::new();
    let mut serial: Option<(Output, std::fs::File)> = None;
    let mut paused_until: Option<Instant> = None;
    while let Ok(r) = rx.recv() {
        let out = output.lock().unwrap().clone();
        if let Report::Probe(reply) = r {
            let _ = reply.send(match &out {
                Output::Serial { adapter, .. } => probe(&mut serial, &out, *adapter),
                Output::Gadget { .. } => Err("the board's own USB port has nothing to ask".into()),
            });
            continue;
        }
        if paused_until.is_some_and(|t| Instant::now() < t) {
            continue;
        }
        let res = match &out {
            Output::Gadget { keyboard, mouse } => {
                serial = None;
                let (path, bytes) = match &r {
                    Report::Keyboard(b) => (keyboard, b.to_vec()),
                    Report::Mouse(b) => (mouse, b.clone()),
                    Report::Probe(_) => unreachable!("handled above"),
                };
                write_report(&mut files, path, &bytes).map_err(|e| format!("{}: {e}", path.display()))
            }
            Output::Serial { adapter, port, .. } => {
                files.clear();
                match adapter::encode(*adapter, &r) {
                    Some(bytes) => serial_write(&mut serial, &out, &bytes).map_err(|e| format!("{}: {e}", port.display())),
                    None => Ok(()),
                }
            }
        };
        paused_until = res.is_err().then(|| Instant::now() + HOST_GONE_PAUSE);
        *last_error.lock().unwrap() = res.err();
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

// ----------------------------------------------------------------- serial

/// Open a serial port raw (no echo, no line editing, no flow control) at
/// `baud`, 8 data bits, no parity, one stop bit. Something that isn't a
/// terminal (a pipe or file in a test) is used as it is.
#[cfg(unix)]
pub(crate) fn open_serial(path: &Path, baud: u32) -> std::io::Result<std::fs::File> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let f = std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(path)?;
    let fd = f.as_raw_fd();
    // SAFETY: an all-zero termios is a valid value to be filled by tcgetattr.
    let mut t: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: fd is open for the whole block and `t` is a valid termios.
    unsafe {
        if libc::tcgetattr(fd, &mut t) != 0 {
            return Ok(f);
        }
        libc::cfmakeraw(&mut t);
        t.c_cflag |= libc::CLOCAL | libc::CREAD;
        t.c_cflag &= !(libc::CRTSCTS | libc::CSTOPB | libc::PARENB);
        let speed = match baud {
            9600 => libc::B9600,
            19_200 => libc::B19200,
            38_400 => libc::B38400,
            57_600 => libc::B57600,
            _ => libc::B115200,
        };
        libc::cfsetispeed(&mut t, speed);
        libc::cfsetospeed(&mut t, speed);
        if libc::tcsetattr(fd, libc::TCSANOW, &t) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        libc::tcflush(fd, libc::TCIOFLUSH);
    }
    Ok(f)
}
#[cfg(not(unix))]
pub(crate) fn open_serial(path: &Path, _baud: u32) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().read(true).write(true).open(path)
}

/// The open port for `out`, reopened when the settings changed or after an error.
fn serial_port<'a>(slot: &'a mut Option<(Output, std::fs::File)>, out: &Output) -> std::io::Result<&'a mut std::fs::File> {
    if slot.as_ref().is_none_or(|(o, _)| o != out) {
        let Output::Serial { port, baud, .. } = out else {
            return Err(std::io::Error::other("not a serial adapter"));
        };
        *slot = Some((out.clone(), open_serial(port, *baud)?));
    }
    Ok(&mut slot.as_mut().unwrap().1)
}

/// Throw away what the adapter sent (a CH9329 acknowledges every command).
fn drain(f: &mut std::fs::File) {
    let mut buf = [0u8; 256];
    for _ in 0..8 {
        match f.read(&mut buf) {
            Ok(n) if n > 0 => {}
            _ => break,
        }
    }
}

fn serial_write(slot: &mut Option<(Output, std::fs::File)>, out: &Output, bytes: &[u8]) -> std::io::Result<()> {
    let f = serial_port(slot, out)?;
    let (mut sent, mut waits) = (0, 0);
    let mut failed = None;
    while sent < bytes.len() {
        match f.write(&bytes[sent..]) {
            Ok(0) => {
                failed = Some(std::io::Error::new(std::io::ErrorKind::WriteZero, "the adapter's port closed"));
                break;
            }
            Ok(n) => sent += n,
            // The line is slower than we write (9600 baud ≈ 1 byte/ms): wait up to ~0.5 s.
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && waits < 100 => {
                waits += 1;
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => {
                failed = Some(e);
                break;
            }
        }
    }
    match failed {
        Some(e) => {
            *slot = None;
            Err(e)
        }
        None => {
            drain(f);
            Ok(())
        }
    }
}

/// Ask the adapter who it is and read the answer.
fn probe(slot: &mut Option<(Output, std::fs::File)>, out: &Output, adapter: Adapter) -> ProbeResult {
    let Output::Serial { port, baud, .. } = out else {
        return Err("not a serial adapter".into());
    };
    let Some(request) = adapter::probe_request(adapter) else {
        return Err("this adapter cannot be asked".into());
    };
    match serial_port(slot, out) {
        Ok(f) => drain(f),
        Err(e) => return Err(format!("{}: {e}", port.display())),
    }
    // Not through serial_write: its drain would swallow a quick answer.
    let f = &mut slot.as_mut().ok_or("port closed")?.1;
    if let Err(e) = f.write_all(&request) {
        *slot = None;
        return Err(format!("{}: {e}", port.display()));
    }
    let (mut got, mut buf, start) = (Vec::new(), [0u8; 256], Instant::now());
    while start.elapsed() < PROBE_WAIT {
        match f.read(&mut buf) {
            Ok(n) if n > 0 => {
                got.extend_from_slice(&buf[..n]);
                if let Some(info) = adapter::probe_reply(adapter, &got) {
                    return Ok(info);
                }
            }
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    Err(if got.is_empty() {
        format!(
            "no answer on {} at {baud} baud (check the wiring: adapter TX → board RX, RX → TX, GND → GND. Check the speed too)",
            port.display()
        )
    } else {
        format!("{} answered, but not like a {} (wrong adapter type or speed?)", port.display(), adapter.label())
    })
}

/// Serial ports present on this machine, stable names first.
pub fn serial_ports() -> Vec<String> {
    serial_ports_with(Path::new("/dev"), Path::new("/sys/class/tty"))
}

#[cfg(test)]
pub(crate) fn serial_ports_in(dev: &Path) -> Vec<String> {
    serial_ports_with(dev, &dev.join("no-sys"))
}

/// A `ttyS*` port that is a real UART: PCs have 4 to 32 phantom 8250 ports
/// whose `type` is 0 (unknown); real ones (and every on-board UART of an
/// ARM or RISC-V board) report another type (D134).
fn real_tty_s(sys: &Path, name: &str) -> bool {
    std::fs::read_to_string(sys.join(name).join("type")).ok().is_some_and(|t| !matches!(t.trim(), "" | "0"))
}

pub(crate) fn serial_ports_with(dev: &Path, sys: &Path) -> Vec<String> {
    let names = |dir: &Path| -> Vec<String> {
        let mut v: Vec<String> =
            std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
        v.sort();
        v
    };
    let mut out: Vec<String> = names(&dev.join("serial/by-id")).into_iter().map(|n| format!("/dev/serial/by-id/{n}")).collect();
    out.extend(
        names(dev)
            .into_iter()
            .filter(|n| {
                n != "serial"
                    && adapter::UART_PREFIXES.iter().any(|p| n.starts_with(p))
                    && (!n.starts_with("ttyS") || n.starts_with("ttySAC") || real_tty_s(sys, n))
            })
            .map(|n| format!("/dev/{n}")),
    );
    out.retain(|p| adapter::valid_port(p));
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    /// A pseudo-terminal pair: (the "adapter" end, path of the port TapKVM opens).
    fn pty() -> (std::fs::File, PathBuf) {
        let (mut m, mut s) = (0, 0);
        let mut name = [0 as libc::c_char; 128];
        // SAFETY: openpty fills two fds and the name buffer, all valid for the call.
        let rc = unsafe { libc::openpty(&mut m, &mut s, name.as_mut_ptr(), std::ptr::null(), std::ptr::null()) };
        assert_eq!(rc, 0, "openpty");
        // SAFETY: both fds were just returned by openpty and are owned here.
        let (m, s) = unsafe { (OwnedFd::from_raw_fd(m), OwnedFd::from_raw_fd(s)) };
        // SAFETY: valid fd and termios; raw so the tty layer rewrites no byte
        // the pretend adapter sends.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            libc::tcgetattr(s.as_raw_fd(), &mut t);
            libc::cfmakeraw(&mut t);
            libc::tcsetattr(s.as_raw_fd(), libc::TCSANOW, &t);
        }
        // SAFETY: openpty wrote a NUL-terminated path.
        let path = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }.to_string_lossy().into_owned();
        std::mem::forget(s); // keep the port side open for the test's lifetime
        (std::fs::File::from(m), PathBuf::from(path))
    }

    fn read_n(f: &mut std::fs::File, n: usize) -> Vec<u8> {
        let mut got = vec![0u8; n];
        f.read_exact(&mut got).unwrap();
        got
    }

    type Started = (Sender<Report>, Arc<Mutex<Output>>, Arc<Mutex<Option<String>>>);

    fn start(out: Output) -> Started {
        let (tx, rx) = channel();
        let (output, err) = (Arc::new(Mutex::new(out)), Arc::new(Mutex::new(None)));
        let (o, e) = (output.clone(), err.clone());
        std::thread::spawn(move || writer(o, rx, e));
        (tx, output, err)
    }

    fn ask(tx: &Sender<Report>) -> std::sync::mpsc::Receiver<ProbeResult> {
        let (ptx, prx) = channel();
        tx.send(Report::Probe(ptx)).unwrap();
        prx
    }

    /// Reports reach a serial adapter as CH9329 frames, in order, through a
    /// real terminal device set to raw mode (no byte is rewritten on the way).
    #[test]
    fn ch9329_frames_arrive_in_order_over_a_tty() {
        let (mut far, port) = pty();
        let (tx, _, err) = start(Output::Serial { adapter: Adapter::Ch9329, port, baud: 9600 });
        tx.send(Report::Keyboard([0, 0, 0x04, 0, 0, 0, 0, 0])).unwrap();
        tx.send(Report::Mouse(rel_report(1, 3, -2, 0).to_vec())).unwrap();
        // 0x0A/0x0D/0x11/0x13 would be changed or swallowed by a non-raw tty.
        tx.send(Report::Keyboard([0, 0, 0x0A, 0x0D, 0x11, 0x13, 0, 0])).unwrap();
        assert_eq!(read_n(&mut far, 14), adapter::ch9329::keyboard(&[0, 0, 0x04, 0, 0, 0, 0, 0]));
        assert_eq!(read_n(&mut far, 11), adapter::ch9329::mouse_rel(&rel_report(1, 3, -2, 0)));
        assert_eq!(read_n(&mut far, 14), adapter::ch9329::keyboard(&[0, 0, 0x0A, 0x0D, 0x11, 0x13, 0, 0]));
        assert!(ask(&tx).recv_timeout(Duration::from_secs(3)).is_ok(), "the writer got through all three");
        assert_eq!(*err.lock().unwrap(), None);
    }

    /// The probe is answered by a pretend bridge; a silent port and a port
    /// that answers nonsense each get their own explanation.
    #[test]
    fn probing_an_adapter() {
        let (mut far, port) = pty();
        let (tx, _, _) = start(Output::Serial { adapter: Adapter::Bridge, port, baud: 115_200 });
        // Silent.
        let e = ask(&tx).recv_timeout(Duration::from_secs(3)).unwrap().unwrap_err();
        assert!(e.contains("no answer") && e.contains("115200"), "{e}");
        assert_eq!(read_n(&mut far, 5), [0x58, 0x56, 0x10, 0x00, 0xBE]);
        // Answers properly.
        let prx = ask(&tx);
        assert_eq!(read_n(&mut far, 5), [0x58, 0x56, 0x10, 0x00, 0xBE]);
        far.write_all(&adapter::bridge::frame(adapter::bridge::T_PONG, &[1, 1])).unwrap();
        assert_eq!(prx.recv_timeout(Duration::from_secs(3)).unwrap(), Ok(("TapKVM HID bridge, protocol 1".into(), true)));
        // Answers, but not as a bridge.
        let prx = ask(&tx);
        read_n(&mut far, 5);
        far.write_all(b"hello").unwrap();
        let e = prx.recv_timeout(Duration::from_secs(3)).unwrap().unwrap_err();
        assert!(e.contains("not like a"), "{e}");
    }

    /// Changing the settings moves the writer to the new place without a restart,
    /// and a missing port is reported instead of stalling.
    #[test]
    fn the_output_can_change_while_running() {
        let dir = crate::testtmp::dir("kvm-out");
        std::fs::create_dir_all(&dir).unwrap();
        let (kb, mouse) = (dir.join("hidg0"), dir.join("hidg1"));
        std::fs::write(&kb, b"").unwrap();
        std::fs::write(&mouse, b"").unwrap();
        let (tx, output, err) = start(Output::Gadget { keyboard: kb.clone(), mouse });
        tx.send(Report::Keyboard([0, 0, 4, 0, 0, 0, 0, 0])).unwrap();
        assert!(ask(&tx).recv_timeout(Duration::from_secs(3)).unwrap().is_err(), "nothing to probe on the gadget");
        assert_eq!(std::fs::read(&kb).unwrap(), [0, 0, 4, 0, 0, 0, 0, 0], "raw report to the gadget file");

        let (mut far, port) = pty();
        *output.lock().unwrap() = Output::Serial { adapter: Adapter::Bridge, port, baud: 115_200 };
        tx.send(Report::Keyboard([0; 8])).unwrap();
        assert_eq!(read_n(&mut far, 13), adapter::bridge::frame(adapter::bridge::T_KEYBOARD, &[0; 8]));
        assert_eq!(std::fs::read(&kb).unwrap().len(), 8, "nothing more went to the gadget");

        *output.lock().unwrap() = Output::Serial { adapter: Adapter::Ch9329, port: dir.join("ttyUSB9"), baud: 9600 };
        tx.send(Report::Keyboard([0; 8])).unwrap();
        assert!(ask(&tx).recv_timeout(Duration::from_secs(3)).unwrap().is_err());
        assert!(err.lock().unwrap().as_deref().is_some_and(|e| e.contains("ttyUSB9")), "the missing port is named");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn serial_ports_are_listed_stable_names_first() {
        let dir = crate::testtmp::dir("kvm-ports");
        std::fs::create_dir_all(dir.join("serial/by-id")).unwrap();
        for f in ["ttyUSB0", "ttyACM0", "tty0", "sda", "hidg0", "serial0", "ttyS0", "serial/by-id/usb-1a86_USB_Serial-if00-port0"] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        assert_eq!(
            serial_ports_in(&dir),
            ["/dev/serial/by-id/usb-1a86_USB_Serial-if00-port0", "/dev/serial0", "/dev/ttyACM0", "/dev/ttyUSB0"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// D134: on-board UARTs of other boards are offered; a PC's phantom
    /// ttyS ports (type 0) are not.
    #[test]
    fn real_on_board_uarts_are_listed_and_phantom_ones_are_not() {
        let dir = crate::testtmp::dir("kvm-ports-soc");
        let (dev, sys) = (dir.join("dev"), dir.join("sys"));
        std::fs::create_dir_all(&dev).unwrap();
        for f in ["ttyS0", "ttyS1", "ttyS2", "ttyAML0", "ttyTHS1", "ttymxc1"] {
            std::fs::write(dev.join(f), b"").unwrap();
        }
        for (n, t) in [("ttyS0", "0"), ("ttyS1", "4"), ("ttyS2", "0")] {
            std::fs::create_dir_all(sys.join(n)).unwrap();
            std::fs::write(sys.join(n).join("type"), t).unwrap();
        }
        assert_eq!(serial_ports_with(&dev, &sys), ["/dev/ttyAML0", "/dev/ttyS1", "/dev/ttyTHS1", "/dev/ttymxc1"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
