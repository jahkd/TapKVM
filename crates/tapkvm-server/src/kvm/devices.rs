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
    /// A relative movement straight from a person's mouse. Two of them make one longer movement.
    /// (A [`Report::Mouse`] step has its size for a reason: the pointer acceleration of the source.)
    Moved([u8; 4]),
    /// A media key by its usage on the consumer page, 0 = released.
    Media(u16),
    /// Store another line speed in a CH9329.
    Speed(u32, Sender<Result<SpeedChange, String>>),
    /// The firmware of a Pico (D248).
    Firmware(Job, Image, Sender<Result<Programs, String>>),
    /// Which other kind of adapter or speed answers on this port?
    Find(Sender<Option<(Adapter, u32)>>),
    /// "Are you there?" for a serial adapter. The answer (what it is, and
    /// whether the HDMI source has recognised it) comes back on the channel.
    Probe(Sender<ProbeResult>),
}

/// Why an adapter gave no answer about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoAnswer {
    /// The port works, but nothing came back. That is normal with one-way
    /// wiring (board TX → adapter RX), so it is a note and not a fault (D201).
    Silent(String),
    /// The writer still works on something else. Its answer comes later.
    Busy,
    /// Something is wrong: no port, a failed write, an answer from another kind of adapter.
    Fault(String),
}

impl NoAnswer {
    pub fn text(&self) -> &str {
        match self {
            Self::Silent(t) | Self::Fault(t) => t,
            Self::Busy => "the keyboard/mouse writer is busy. Try again",
        }
    }
}

/// What an adapter said about itself, or why it did not.
pub type ProbeResult = Result<(String, bool), NoAnswer>;

/// What came of [`Report::Speed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeedChange {
    /// The module answers at the new speed.
    Done,
    /// The module stored it, and uses it after its next power-on.
    AfterPowerOn,
}

/// Where the writer sends reports. Shared with the writer thread and replaced
/// when the settings change, so a new adapter or port needs no restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Gadget { keyboard: PathBuf, mouse: PathBuf, shape: Shape },
    Serial { adapter: Adapter, port: PathBuf, baud: u32, shape: Shape },
}

/// How long to drop reports after the host stopped reading (cable unplugged,
/// source off), so they don't pile up and replay late.
pub(crate) const HOST_GONE_PAUSE: Duration = Duration::from_secs(2);
/// How long an adapter gets to answer a probe.
pub(crate) const PROBE_WAIT: Duration = Duration::from_millis(400);

/// The shortest time a mouse button stays down, and up again. A tap on a phone sends both at
/// once, and a source that looks at its mouse some ten times a second never sees it (D238).
pub(crate) const CLICK: Duration = Duration::from_millis(40);

/// The mouse buttons on the source now, and since when.
#[derive(Default)]
struct Buttons(u8, Option<Instant>);

impl Buttons {
    /// How long a report with these buttons waits, so that each change lasts at least [`CLICK`].
    /// Movement never waits.
    fn wait(&mut self, buttons: u8, now: Instant) -> Duration {
        if buttons == self.0 {
            return Duration::ZERO;
        }
        let wait = self.1.map_or(Duration::ZERO, |t| (t + CLICK).saturating_duration_since(now));
        *self = Self(buttons, Some(now + wait));
        wait
    }
}

/// The reports that wait for the device, oldest first. A slow device gets the newest place of the
/// pointer and not each place on the way (D245). Only movement without a button gives way: a
/// drawn pattern needs each point, and a press or a release stays where it was made.
#[derive(Default)]
struct Waiting {
    /// With each report: does it only move the pointer, with no button down?
    list: VecDeque<(Report, bool)>,
    /// The buttons after the last report in the list.
    buttons: u8,
}

impl Waiting {
    fn push(&mut self, r: Report) {
        let bytes: &[u8] = match &r {
            Report::Mouse(b) => b,
            Report::Moved(b) => b,
            Report::Keyboard(_) | Report::Media(_) | Report::Speed(..) | Report::Firmware(..) | Report::Find(_) | Report::Probe(_) => &[],
        };
        let (Some(&buttons), Some(&wheel)) = (bytes.first(), bytes.last()) else {
            return self.list.push_back((r, false));
        };
        let moves = buttons == 0 && self.buttons == 0 && wheel == 0;
        self.buttons = buttons;
        if moves && let Some((last, true)) = self.list.back_mut() {
            match (last, &r) {
                (Report::Mouse(old), Report::Mouse(new)) if old.len() == 6 && new.len() == 6 => {
                    old.clone_from(new);
                    return;
                }
                (Report::Moved(old), Report::Moved(new)) => {
                    let sum = |i: usize| (old[i] as i8).checked_add(new[i] as i8).filter(|v| *v != i8::MIN);
                    if let (Some(dx), Some(dy)) = (sum(1), sum(2)) {
                        (old[1], old[2]) = (dx as u8, dy as u8);
                        return;
                    }
                }
                _ => {}
            }
        }
        self.list.push_back((r, moves));
    }
    fn pop(&mut self) -> Option<Report> {
        self.list.pop_front().map(|(r, _)| r)
    }
}

/// How long a serial adapter needs for a frame: the time on the wire, and for a bridge at least
/// the 1 ms between two reports on USB. Its chip has room for 32 bytes only.
fn frame_time(adapter: Adapter, baud: u32, bytes: usize) -> Duration {
    let wire = Duration::from_micros(bytes as u64 * 10_000_000 / u64::from(baud.max(1)));
    if adapter == Adapter::Bridge { wire.max(Duration::from_millis(1)) } else { wire }
}

/// Writer thread: owns the device files and writes the reports **in order**.
/// It leaves out only what [`Waiting`] says. Files are reopened
/// after an error, so a re-created gadget (mode change, replug) or a
/// re-plugged adapter is picked up.
pub(crate) fn writer(
    output: Arc<Mutex<Output>>,
    rx: std::sync::mpsc::Receiver<Report>,
    last_error: Arc<Mutex<Option<String>>>,
    percent: Arc<AtomicU8>,
) {
    let mut files: HashMap<PathBuf, std::fs::File> = HashMap::new();
    let mut serial: Option<(Output, SerialPort)> = None;
    let mut paused_until: Option<Instant> = None;
    let mut buttons = Buttons::default();
    let mut waiting = Waiting::default();
    let mut ready: Option<Instant> = None;
    // The buttons of the second mouse on the source (`Shape::split`).
    let mut second: Option<u8> = None;
    let mut alive = Instant::now();
    // What a CH9329 answered and is not read yet, and why it refused the last command.
    let (mut answers, mut refused): (Vec<u8>, Option<String>) = (Vec::new(), None);
    loop {
        let bridge = keep_alive(&mut serial, &output, &mut alive);
        if waiting.list.is_empty() {
            let r = if bridge { rx.recv_timeout(ALIVE_EVERY) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
            match r {
                Ok(r) => waiting.push(r),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        // What arrives during this wait can still take the place of an older movement.
        if let Some(t) = ready.take() {
            std::thread::sleep(t.saturating_duration_since(Instant::now()));
        }
        while let Ok(r) = rx.try_recv() {
            waiting.push(r);
        }
        let Some(r) = waiting.pop() else { continue };
        let r = if let Report::Moved(b) = r { Report::Mouse(b.to_vec()) } else { r };
        let out = output.lock().unwrap().clone();
        if let Report::Probe(reply) = r {
            let _ = reply.send(match &out {
                Output::Serial { adapter, .. } => probe(&mut serial, &out, *adapter),
                Output::Gadget { .. } => Err(NoAnswer::Fault("the board's own USB port has nothing to ask".into())),
            });
            continue;
        }
        if let Report::Find(reply) = r {
            let _ = reply.send(find_adapter(&mut serial, &out));
            continue;
        }
        if let Report::Speed(baud, reply) = r {
            let _ = reply.send(set_speed(&mut serial, &out, baud));
            continue;
        }
        if let Report::Firmware(job, image, reply) = r {
            let _ = reply.send(firmware_job(&mut serial, &out, job, image, &percent));
            continue;
        }
        if paused_until.is_some_and(|t| Instant::now() < t) {
            continue;
        }
        if let Report::Mouse(b) = &r {
            std::thread::sleep(buttons.wait(b.first().copied().unwrap_or(0), Instant::now()));
        }
        let res = match &out {
            Output::Gadget { keyboard, mouse, shape } => {
                serial = None;
                shape.fit(Adapter::Gadget, r, &mut second).iter().try_for_each(|r| {
                    let Some((keys, bytes)) = gadget_report(r, shape.computer) else { return Ok(()) };
                    let path = if keys { keyboard } else { mouse };
                    write_report(&mut files, path, &bytes).map_err(|e| format!("{}: {e}", path.display()))
                })
            }
            Output::Serial { adapter, port, baud, shape } => {
                files.clear();
                let frames: Vec<Vec<u8>> =
                    shape.fit(*adapter, r, &mut second).iter().filter_map(|r| adapter::encode(*adapter, r)).collect();
                ready = Some(Instant::now() + frames.iter().map(|f| frame_time(*adapter, *baud, f.len())).sum::<Duration>());
                let sent = if frames.is_empty() { Ok(vec![]) } else { serial_write(&mut serial, &out, &frames.concat()) };
                sent.map(|got| {
                    if *adapter == Adapter::Ch9329 {
                        answers.extend(got);
                        while let Some((cmd, data)) = adapter::ch9329::take_reply(&mut answers) {
                            refused = adapter::ch9329::refused(cmd, &data).map(|why| format!("the CH9329 refused: {why}"));
                        }
                        answers.drain(..answers.len().saturating_sub(64));
                    }
                })
                .map_err(|e| format!("{}: {e}", port.display()))
            }
        };
        if res.is_err() || !matches!(out, Output::Serial { adapter: Adapter::Ch9329, .. }) {
            refused = None;
            answers.clear();
        }
        paused_until = res.is_err().then(|| Instant::now() + HOST_GONE_PAUSE);
        *last_error.lock().unwrap() = res.err().or_else(|| refused.clone());
    }
}

/// The kinds and speeds that adapters have when they come out of the box.
const USUAL: [(Adapter, u32); 3] = [(Adapter::Bridge, 115_200), (Adapter::Ch9329, 9600), (Adapter::Ch9329, 115_200)];

/// Ask on this port as if another adapter was there. A question types nothing.
fn find_adapter(slot: &mut Option<(Output, SerialPort)>, out: &Output) -> Option<(Adapter, u32)> {
    let Output::Serial { adapter, port, baud, shape } = out else { return None };
    let found = USUAL.into_iter().filter(|k| *k != (*adapter, *baud)).find(|(kind, speed)| {
        let other = Output::Serial { adapter: *kind, port: port.clone(), baud: *speed, shape: *shape };
        *slot = None;
        probe(slot, &other, *kind).is_ok()
    });
    *slot = None;
    found
}

/// Speak with a Pico about its firmware (D248).
fn firmware_job(
    slot: &mut Option<(Output, SerialPort)>,
    out: &Output,
    job: Job,
    image: Image,
    percent: &AtomicU8,
) -> Result<Programs, String> {
    let Output::Serial { adapter: Adapter::Bridge, port, .. } = out else {
        return Err("only a Pico with the TapKVM HID bridge has firmware to update".into());
    };
    let f = serial_port(slot, out).map_err(|e| format!("{}: {e}", port.display()))?;
    drain(f);
    let mut talk = Talk::new(f, rand::random);
    let r = match job {
        Job::Check => talk.programs(),
        Job::Update => talk.update(percent),
        Job::Newest => talk.update_to(image.as_deref().unwrap_or_default(), percent),
        Job::Bootsel => talk.bootsel(Path::new("/sys/bus/usb/devices")),
    };
    if r.is_err() {
        *slot = None; // the next question opens the port again
    }
    r
}

/// How often a bridge hears from the server, so that it can release the keys when that stops.
const ALIVE_EVERY: Duration = Duration::from_secs(1);

/// Tell a bridge on the open port that the server is there, and which USB layout it wants (D246).
/// `false`: there is no such port. This never opens one: the question every 5 seconds does that.
fn keep_alive(slot: &mut Option<(Output, SerialPort)>, output: &Mutex<Output>, next: &mut Instant) -> bool {
    let out = output.lock().unwrap().clone();
    let Output::Serial { adapter: Adapter::Bridge, shape, .. } = &out else { return false };
    if slot.as_ref().is_none_or(|(open, _)| *open != out) {
        return false;
    }
    if Instant::now() >= *next {
        *next = Instant::now() + ALIVE_EVERY;
        let layout = match (shape.computer, shape.relative) {
            (true, _) => adapter::bridge::LAYOUT_COMPUTER,
            (_, true) => adapter::bridge::LAYOUT_RELATIVE,
            _ => adapter::bridge::LAYOUT_DEVICE,
        };
        // A failure closes the port, and the next report or question tells about it.
        return serial_write(slot, &out, &adapter::bridge::frame(adapter::bridge::T_ALIVE, &[layout])).is_ok();
    }
    true
}

/// The bytes for the board's own USB port, and if they are for the keyboard. In the computer
/// layout, both mice and the media keys share one device, so each report has its number.
fn gadget_report(r: &Report, computer: bool) -> Option<(bool, Vec<u8>)> {
    use tapkvm_hid_proto::{T_MEDIA, T_MOUSE_ABS, T_MOUSE_REL, report_id};
    let (kind, data) = match r {
        Report::Keyboard(b) => return Some((true, b.to_vec())),
        Report::Mouse(b) => (if b.len() == 6 { T_MOUSE_ABS } else { T_MOUSE_REL }, b.clone()),
        Report::Media(u) => (T_MEDIA, u.to_le_bytes().to_vec()),
        Report::Moved(_) | Report::Speed(..) | Report::Firmware(..) | Report::Find(_) | Report::Probe(_) => return None,
    };
    Some((false, if computer { [vec![report_id(kind)?], data].concat() } else { data }))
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
pub(crate) fn open_serial(path: &Path, baud: u32) -> std::io::Result<SerialPort> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let f = std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(path)?;
    let fd = f.as_raw_fd();
    // SAFETY: an all-zero termios is a valid value to be filled by tcgetattr.
    let mut t: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: fd is open for the whole block and `t` is a valid termios.
    unsafe {
        if libc::tcgetattr(fd, &mut t) != 0 {
            return Ok(SerialPort(Some(f)));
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
    Ok(SerialPort(Some(f)))
}
#[cfg(not(unix))]
pub(crate) fn open_serial(path: &Path, _baud: u32) -> std::io::Result<SerialPort> {
    std::fs::OpenOptions::new().read(true).write(true).open(path).map(|f| SerialPort(Some(f)))
}

/// An open serial port. The kernel holds a close back for up to 30 s while
/// written bytes are not sent (`tty_wait_until_sent`), and an Arduino that
/// ignores its USB port never takes them. So this closes without that wait (D201).
pub(crate) struct SerialPort(Option<std::fs::File>);

impl std::ops::Deref for SerialPort {
    type Target = std::fs::File;
    fn deref(&self) -> &std::fs::File {
        self.0.as_ref().expect("open until dropped")
    }
}
impl std::ops::DerefMut for SerialPort {
    fn deref_mut(&mut self) -> &mut std::fs::File {
        self.0.as_mut().expect("open until dropped")
    }
}
#[cfg(unix)]
impl std::os::fd::AsRawFd for SerialPort {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        std::os::fd::AsRawFd::as_raw_fd(&**self)
    }
}
impl Drop for SerialPort {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            close_port(f, STALLED);
        }
    }
}

/// A closing port that sent nothing for this long never will. USB drivers count
/// the unsent bytes in large steps, so it is not shorter.
const STALLED: Duration = Duration::from_secs(2);
/// The longest wait for a slow port, as in the kernel.
const LAST_BYTES: Duration = Duration::from_secs(30);

/// What closing a serial port needs to know. A trait, so that a test can use a
/// port that never sends.
trait Closing: Send + 'static {
    /// Bytes that are written but not yet sent.
    fn unsent(&self) -> usize;
    fn discard(&self);
}

impl Closing for std::fs::File {
    #[cfg(unix)]
    fn unsent(&self) -> usize {
        let mut n: libc::c_int = 0;
        // SAFETY: the fd is open and the call fills one int.
        let rc = unsafe { libc::ioctl(std::os::fd::AsRawFd::as_raw_fd(self), libc::TIOCOUTQ, &mut n) };
        if rc == 0 { usize::try_from(n).unwrap_or(0) } else { 0 }
    }
    #[cfg(unix)]
    fn discard(&self) {
        // SAFETY: the fd is open.
        unsafe { libc::tcflush(std::os::fd::AsRawFd::as_raw_fd(self), libc::TCOFLUSH) };
    }
    #[cfg(not(unix))]
    fn unsent(&self) -> usize {
        0
    }
    #[cfg(not(unix))]
    fn discard(&self) {}
}

/// Close without holding up the caller. On a thread of its own, the port gets
/// time while it still sends; what does not leave is discarded.
fn close_port<P: Closing>(p: P, stalled: Duration) {
    if p.unsent() == 0 {
        return; // dropped here: nothing to wait for
    }
    let _ = std::thread::Builder::new().name("tapkvm-tty-close".into()).spawn(move || {
        let (begin, mut moved, mut last) = (Instant::now(), Instant::now(), usize::MAX);
        loop {
            match p.unsent() {
                0 => break,
                n if n < last => (last, moved) = (n, Instant::now()),
                _ if moved.elapsed() >= stalled || begin.elapsed() >= LAST_BYTES => {
                    p.discard();
                    break;
                }
                _ => {}
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}

/// The open port for `out`, reopened when the settings changed or after an error.
fn serial_port<'a>(slot: &'a mut Option<(Output, SerialPort)>, out: &Output) -> std::io::Result<&'a mut std::fs::File> {
    if slot.as_ref().is_none_or(|(o, _)| o != out) {
        let Output::Serial { port, baud, .. } = out else {
            return Err(std::io::Error::other("not a serial adapter"));
        };
        *slot = Some((out.clone(), open_serial(port, *baud)?));
    }
    Ok(&mut slot.as_mut().unwrap().1)
}

/// What the adapter sent since the last time (a CH9329 answers every command).
fn drain(f: &mut std::fs::File) -> Vec<u8> {
    let (mut got, mut buf) = (Vec::new(), [0u8; 256]);
    for _ in 0..8 {
        match f.read(&mut buf) {
            Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
            _ => break,
        }
    }
    got
}

/// Send a question and read until `done` finds the answer. `Err`: the bytes that came.
fn ask<T>(f: &mut std::fs::File, request: &[u8], done: impl Fn(&[u8]) -> Option<T>) -> std::io::Result<Result<T, Vec<u8>>> {
    drain(f);
    f.write_all(request)?;
    let (mut got, start) = (Vec::new(), Instant::now());
    while start.elapsed() < PROBE_WAIT {
        let new = drain(f);
        if new.is_empty() {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        got.extend(new);
        if let Some(answer) = done(&got) {
            return Ok(Ok(answer));
        }
    }
    Ok(Err(got))
}

/// Store another line speed in a CH9329. Its notes do not agree on when it uses that: after a
/// reset, or after the next power-on. So this resets it and asks at the new speed.
fn set_speed(slot: &mut Option<(Output, SerialPort)>, out: &Output, baud: u32) -> Result<SpeedChange, String> {
    use adapter::ch9329::*;
    let Output::Serial { adapter: Adapter::Ch9329, port, shape, .. } = out else {
        return Err("only a CH9329 module has a speed to change".into());
    };
    let fault = |e: std::io::Error| format!("{}: {e}", port.display());
    let reply = |want: u8| {
        move |got: &[u8]| {
            let mut got = got.to_vec();
            std::iter::from_fn(|| take_reply(&mut got)).find(|(cmd, _)| cmd & 0x3F == want)
        }
    };
    let f = serial_port(slot, out).map_err(fault)?;
    let config = ask(f, &frame(CMD_GET_CONFIG, &[]), reply(CMD_GET_CONFIG)).map_err(fault)?;
    let Some(new) = config.ok().and_then(|(_, data)| with_speed(&data, baud)) else {
        return Err("The module did not tell its settings, so TapKVM changed nothing. Connect its TX wire to the RX pin of this board, and set the speed that it has now.".into());
    };
    match ask(f, &frame(CMD_SET_CONFIG, &new), reply(CMD_SET_CONFIG)).map_err(fault)? {
        Ok((cmd, data)) => {
            if let Some(why) = refused(cmd, &data) {
                return Err(format!("the CH9329 refused: {why}"));
            }
        }
        Err(_) => {
            return Err("The module did not confirm the new speed. Unplug it for a moment, then test the adapter at both speeds.".into());
        }
    }
    let _ = f.write_all(&frame(CMD_RESET, &[]));
    std::thread::sleep(RESET_WAIT);
    *slot = None;
    let there = Output::Serial { adapter: Adapter::Ch9329, port: port.clone(), baud, shape: *shape };
    let answers = probe(slot, &there, Adapter::Ch9329).is_ok();
    *slot = None;
    Ok(if answers { SpeedChange::Done } else { SpeedChange::AfterPowerOn })
}

/// How long a CH9329 gets to start again.
const RESET_WAIT: Duration = Duration::from_millis(1_000);

fn serial_write(slot: &mut Option<(Output, SerialPort)>, out: &Output, bytes: &[u8]) -> std::io::Result<Vec<u8>> {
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
        None => Ok(drain(f)),
    }
}

/// Ask the adapter who it is and read the answer.
fn probe(slot: &mut Option<(Output, SerialPort)>, out: &Output, adapter: Adapter) -> ProbeResult {
    let Output::Serial { port, baud, .. } = out else {
        return Err(NoAnswer::Fault("not a serial adapter".into()));
    };
    let Some(request) = adapter::probe_request(adapter) else {
        return Err(NoAnswer::Fault("this adapter cannot be asked".into()));
    };
    let f = serial_port(slot, out).map_err(|e| NoAnswer::Fault(format!("{}: {e}", port.display())))?;
    let got = match ask(f, &request, |got| adapter::probe_reply(adapter, got)) {
        Ok(Ok(info)) => return Ok(info),
        Ok(Err(got)) => got,
        Err(e) => {
            *slot = None;
            return Err(NoAnswer::Fault(format!("{}: {e}", port.display())));
        }
    };
    if got.windows(request.len()).any(|w| w == request) {
        return Err(NoAnswer::Fault(format!(
            "{} hears its own question. Do the wires on the TX and RX pins of this board touch each other?",
            port.display()
        )));
    }
    Err(if got.is_empty() {
        NoAnswer::Silent(format!(
            "No answer on {} at {baud} baud. This is normal with one-way wiring: keys can still work, but TapKVM cannot confirm the adapter. To check it, take control in Live preview and type.",
            port.display()
        ))
    } else {
        NoAnswer::Fault(format!("{} answered, but not like a {} (wrong adapter type or speed?)", port.display(), adapter.label()))
    })
}

/// USB vendors of the boards that run the bridge sketch: Arduino (two), SparkFun,
/// Adafruit and Espressif. The USB port of such a board goes to the source, and
/// the sketch reads nothing from it.
const BRIDGE_BOARD_VENDORS: [&str; 5] = ["2341", "2a03", "1b4f", "239a", "303a"];
/// Arduino's own USB-to-serial converter: a good port for an adapter.
const ARDUINO_CONVERTER: (&str, &str) = ("2341", "003b");

/// The ports in `ports` that are the USB port of a board like an Arduino. They
/// stay in the list: USB-to-serial cables and debug probes also have `ttyACM`
/// names, and those are correct for an adapter (D201).
pub fn board_usb_ports(ports: &[String]) -> Vec<String> {
    board_usb_ports_in(ports, Path::new("/dev"), Path::new("/sys/class/tty"))
}

fn board_usb_ports_in(ports: &[String], dev: &Path, sys: &Path) -> Vec<String> {
    let is_board = |port: &String| {
        // A name under by-id is a link to the ttyACM device.
        let real = std::fs::canonicalize(dev.join(port.strip_prefix("/dev/")?)).ok()?;
        let name = real.file_name()?.to_str()?;
        if !name.starts_with("ttyACM") {
            return None;
        }
        let id = |f: &str| std::fs::read_to_string(sys.join(name).join("device/..").join(f)).map(|s| s.trim().to_string()).ok();
        let (vendor, product) = (id("idVendor")?, id("idProduct").unwrap_or_default());
        Some(BRIDGE_BOARD_VENDORS.contains(&vendor.as_str()) && (vendor.as_str(), product.as_str()) != ARDUINO_CONVERTER)
    };
    ports.iter().filter(|p| is_board(p) == Some(true)).cloned().collect()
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
        std::thread::spawn(move || writer(o, rx, e, Arc::default()));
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
        let (tx, _, err) = start(Output::Serial { adapter: Adapter::Ch9329, port, baud: 9600, shape: Shape::default() });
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

    /// D238: a tap in an app is a press and a release at the same moment. On the wire, the press
    /// lasts long enough for a slow source, also in a double tap. Movement does not wait.
    #[test]
    fn a_tap_holds_the_button_long_enough_for_a_slow_source() {
        let (mut far, port) = pty();
        let (tx, _, _err) = start(Output::Serial { adapter: Adapter::Ch9329, port, baud: 9600, shape: Shape::default() });
        for b in [1, 0, 1, 0] {
            tx.send(Report::Mouse(rel_report(b, 0, 0, 0).to_vec())).unwrap();
        }
        let mut at = vec![];
        for b in [1, 0, 1, 0] {
            assert_eq!(read_n(&mut far, 11), adapter::ch9329::mouse_rel(&rel_report(b, 0, 0, 0)));
            at.push(Instant::now());
        }
        for t in at.windows(2) {
            assert!(t[1] - t[0] >= Duration::from_millis(30), "{:?}", t[1] - t[0]);
        }
        let now = Instant::now();
        let mut b = Buttons::default();
        assert_eq!(b.wait(0, now), Duration::ZERO, "movement without a button");
        assert_eq!(b.wait(1, now), Duration::ZERO, "the press goes out at once");
        assert_eq!(b.wait(1, now), Duration::ZERO, "a drag moves without a wait");
        assert_eq!(b.wait(0, now + Duration::from_millis(10)), CLICK - Duration::from_millis(10));
        assert_eq!(b.wait(1, now + Duration::from_secs(1)), Duration::ZERO, "a real click has its own length");
        assert_eq!(b.wait(0, now + Duration::from_secs(2)), Duration::ZERO);
    }

    /// D245: a bridge has room for 32 bytes, and USB takes one report each millisecond. A long
    /// movement comes no faster than that, or the bridge loses a part of it.
    #[test]
    fn a_long_movement_is_no_faster_than_usb() {
        let (mut far, port) = pty();
        let (tx, _, _err) = start(Output::Serial { adapter: Adapter::Bridge, port, baud: 115_200, shape: Shape::default() });
        const N: usize = 100;
        for _ in 0..N {
            tx.send(Report::Mouse(rel_report(0, 8, 0, 0).to_vec())).unwrap();
        }
        let begin = Instant::now();
        read_n(&mut far, 9 * N);
        assert!(begin.elapsed() >= Duration::from_millis(N as u64 - 5), "{:?}", begin.elapsed());
    }

    /// D245: at 9600 baud, a CH9329 takes about 74 movements each second. Older positions that
    /// still wait give way to the newest one, so the pointer does not come after the hand.
    #[test]
    fn a_slow_adapter_gets_the_newest_position() {
        let (mut far, port) = pty();
        let (tx, _, _err) = start(Output::Serial { adapter: Adapter::Ch9329, port, baud: 9600, shape: Shape::default() });
        const N: usize = 200;
        for i in 0..=N {
            tx.send(Report::Mouse(abs_report(i as f32 / N as f32, 0.5, 0, 0).to_vec())).unwrap();
        }
        tx.send(Report::Mouse(abs_report(1.0, 0.5, 1, 0).to_vec())).unwrap();
        let begin = Instant::now();
        let (mut frames, press) = (0, adapter::ch9329::mouse_abs(&abs_report(1.0, 0.5, 1, 0)));
        let mut before = Vec::new();
        loop {
            let f = read_n(&mut far, 13);
            if f == press {
                break;
            }
            (frames, before) = (frames + 1, f);
        }
        assert_eq!(before, adapter::ch9329::mouse_abs(&abs_report(1.0, 0.5, 0, 0)), "the press comes at the last position");
        assert!(frames <= 10 && begin.elapsed() < Duration::from_millis(400), "{frames} frames in {:?}", begin.elapsed());
    }

    /// D246: a bridge hears from the server each second, also when nobody types. The port is opened
    /// by a report or a question, never for this.
    #[test]
    fn a_bridge_gets_a_sign_of_life_and_the_layout() {
        use adapter::bridge::{LAYOUT_COMPUTER, LAYOUT_DEVICE, LAYOUT_RELATIVE};
        let cases =
            [(false, false, LAYOUT_DEVICE), (false, true, LAYOUT_RELATIVE), (true, false, LAYOUT_COMPUTER), (true, true, LAYOUT_COMPUTER)];
        for (computer, relative, layout) in cases {
            let (mut far, port) = pty();
            let shape = Shape { computer, relative, split: false };
            let (tx, _, _) = start(Output::Serial { adapter: Adapter::Bridge, port, baud: 115_200, shape });
            let keys = adapter::bridge::frame(adapter::bridge::T_KEYBOARD, &[0; 8]);
            let alive = adapter::bridge::frame(adapter::bridge::T_ALIVE, &[layout]);
            tx.send(Report::Keyboard([0; 8])).unwrap();
            assert_eq!(read_n(&mut far, keys.len()), keys);
            assert_eq!(read_n(&mut far, alive.len()), alive, "at once after the port is open");
            let begin = Instant::now();
            assert_eq!(read_n(&mut far, 2 * alive.len()), alive.repeat(2));
            let t = begin.elapsed();
            assert!((Duration::from_millis(1500)..Duration::from_millis(2900)).contains(&t), "{t:?}: the bridge waits 3 s");
        }
    }

    #[test]
    fn the_own_usb_port_numbers_the_reports_for_a_computer() {
        let rel = Report::Mouse(vec![0x10, 1, 2, 3]);
        assert_eq!(gadget_report(&rel, true), Some((false, vec![3, 0x10, 1, 2, 3])));
        assert_eq!(gadget_report(&rel, false), Some((false, vec![0x10, 1, 2, 3])));
        assert_eq!(gadget_report(&Report::Mouse(vec![0; 6]), true).unwrap().1, [2, 0, 0, 0, 0, 0, 0]);
        assert_eq!(gadget_report(&Report::Media(0xCD), true), Some((false, vec![4, 0xCD, 0])));
        assert_eq!(gadget_report(&Report::Keyboard([1; 8]), true), Some((true, vec![1; 8])), "a BIOS wants no number");
    }

    #[test]
    fn what_a_ch9329_refuses_is_shown_until_it_takes_a_command() {
        let (mut far, port) = pty();
        let (tx, _, err) = start(Output::Serial { adapter: Adapter::Ch9329, port, baud: 9600, shape: Shape::default() });
        let mut say = |answer: Vec<u8>| {
            far.write_all(&answer).unwrap();
            for _ in 0..2 {
                tx.send(Report::Keyboard([0; 8])).unwrap();
                read_n(&mut far, 14);
                std::thread::sleep(Duration::from_millis(60));
            }
            err.lock().unwrap().clone()
        };
        assert_eq!(say(vec![]), None, "one-way wiring brings no answer, and that is no fault");
        let bad = say(adapter::ch9329::frame(0xC2, &[0xE4]));
        assert!(bad.as_deref().is_some_and(|e| e.contains("refused") && e.contains("damaged")), "{bad:?}");
        assert!(say(vec![]).is_some());
        assert_eq!(say(adapter::ch9329::frame(0x82, &[0])), None);
    }

    /// A pretend module: it stores the speed, and answers after the reset if `at_once`.
    #[test]
    fn a_ch9329_gets_another_speed() {
        for (mute, at_once, want) in
            [(false, true, Ok(SpeedChange::Done)), (false, false, Ok(SpeedChange::AfterPowerOn)), (true, true, Err(()))]
        {
            let (mut far, port) = pty();
            let (tx, _, _) = start(Output::Serial { adapter: Adapter::Ch9329, port, baud: 9600, shape: Shape::default() });
            let (reply, answer) = channel();
            tx.send(Report::Speed(57_600, reply)).unwrap();
            let get = adapter::ch9329::frame(8, &[]);
            assert_eq!(read_n(&mut far, get.len()), get);
            if !mute {
                let mut config = vec![0u8; 50];
                config[3..7].copy_from_slice(&9600u32.to_be_bytes());
                far.write_all(&adapter::ch9329::frame(0x88, &config)).unwrap();
                config[3..7].copy_from_slice(&57_600u32.to_be_bytes());
                assert_eq!(read_n(&mut far, 56), adapter::ch9329::frame(9, &config));
                far.write_all(&adapter::ch9329::frame(0x89, &[0])).unwrap();
                assert_eq!(read_n(&mut far, 6), adapter::ch9329::frame(0x0F, &[]));
                assert_eq!(read_n(&mut far, 6), adapter::ch9329::frame(1, &[]), "it asks again at the new speed");
                if at_once {
                    far.write_all(&adapter::ch9329::frame(0x81, &[0x31, 1, 0, 0, 0, 0, 0, 0])).unwrap();
                }
            }
            let got = answer.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(got.clone().map_err(|_| ()), want, "{got:?}");
        }
        let (_far, port) = pty();
        let bridge = Output::Serial { adapter: Adapter::Bridge, port, baud: 115_200, shape: Shape::default() };
        assert!(set_speed(&mut None, &bridge, 9600).unwrap_err().contains("only a CH9329"));
    }

    /// Only movement with no button gives way. A drag, a press, a release, the wheel and keys stay.
    #[test]
    fn what_waits_loses_only_places_on_the_way() {
        let run = |reports: Vec<Report>| -> Vec<Vec<u8>> {
            let mut w = Waiting::default();
            reports.into_iter().for_each(|r| w.push(r));
            std::iter::from_fn(|| w.pop())
                .map(|r| match r {
                    Report::Mouse(b) => b,
                    Report::Moved(b) => [&[99], &b[..]].concat(),
                    Report::Keyboard(b) => b.to_vec(),
                    _ => unreachable!(),
                })
                .collect()
        };
        let abs = |x: f32, b: u8, w: i8| Report::Mouse(abs_report(x, 0.5, b, w).to_vec());
        let raw = |x: f32, b: u8, w: i8| abs_report(x, 0.5, b, w).to_vec();
        assert_eq!(run(vec![abs(0.1, 0, 0), abs(0.2, 0, 0), abs(0.3, 0, 0)]), [raw(0.3, 0, 0)]);
        let drag = [(0.1, 1, 0), (0.2, 1, 0), (0.3, 1, 0), (0.3, 0, 0), (0.4, 0, 0), (0.5, 0, 0), (0.5, 0, 1), (0.6, 0, 0)];
        let got = run(drag.iter().map(|(x, b, w)| abs(*x, *b, *w)).collect());
        let keep = [0, 1, 2, 3, 5, 6, 7].map(|i| raw(drag[i].0, drag[i].1, drag[i].2));
        assert_eq!(got, keep, "the release stays at 0.3");
        let key = Report::Keyboard([0, 0, 4, 0, 0, 0, 0, 0]);
        assert_eq!(run(vec![abs(0.1, 0, 0), key, abs(0.2, 0, 0)]).len(), 3, "a key goes to the place before it");
        // Relative: a direct movement adds up, and no count is lost. Small steps stay as they are.
        let moved = |dx: i8, dy: i8| Report::Moved(rel_report(0, dx, dy, 0));
        assert_eq!(run(vec![moved(100, -5), moved(20, -5), moved(20, 0)]), [[99, 0, 120, 246, 0], [99, 0, 20, 0, 0]]);
        assert_eq!(run(vec![moved(-100, 0), moved(-28, 0)]).len(), 2, "-128 is no valid count");
        let step = || Report::Mouse(rel_report(0, 8, 0, 0).to_vec());
        assert_eq!(run(vec![step(), step(), step()]).len(), 3);
    }

    /// The next frame that is not the sign of life of each second.
    fn question(far: &mut std::fs::File) -> Vec<u8> {
        loop {
            let f = read_n(far, 5);
            if f[2] != adapter::bridge::T_ALIVE {
                return f;
            }
            read_n(far, 1);
        }
    }

    /// Three wires (power, ground, TX) and the firmware of 1.7.0: keys and the mouse still work.
    /// What is new on the line is a type that this firmware skips, and no longer than it can hold.
    #[test]
    fn one_way_wiring_with_older_firmware_still_types_and_moves() {
        use adapter::bridge::*;
        const OLD_ROOM: usize = 8;
        let (mut far, port) = pty();
        let (tx, _, err) = start(Output::Serial { adapter: Adapter::Bridge, port, baud: 115_200, shape: Shape::default() });
        assert!(matches!(ask(&tx).recv_timeout(Duration::from_secs(3)), Ok(Err(NoAnswer::Silent(_)))));
        let sent = [
            Report::Keyboard([2, 0, 4, 0, 0, 0, 0, 0]),
            Report::Keyboard([0; 8]),
            Report::Moved([0, 5, 251, 0]),
            Report::Mouse(vec![1, 0, 0, 0]),
            Report::Mouse(vec![0, 0, 0, 0]),
        ];
        let want: Vec<(u8, Vec<u8>)> = vec![
            (T_KEYBOARD, vec![2, 0, 4, 0, 0, 0, 0, 0]),
            (T_KEYBOARD, vec![0; 8]),
            (T_MOUSE_REL, vec![0, 5, 251, 0]),
            (T_MOUSE_REL, vec![1, 0, 0, 0]),
            (T_MOUSE_REL, vec![0, 0, 0, 0]),
        ];
        sent.into_iter().for_each(|r| tx.send(r).unwrap());
        let (mut parser, mut reports, mut byte) = (Parser::new(), vec![], [0]);
        while reports.len() < want.len() {
            far.read_exact(&mut byte).unwrap();
            if let Some((kind, data)) = parser.push(byte[0]) {
                assert!(data.len() <= OLD_ROOM, "{kind}: {}", data.len());
                match kind {
                    T_PING | T_ALIVE => {}
                    _ => reports.push((kind, data.to_vec())),
                }
            }
        }
        assert_eq!(reports, want);
        assert_eq!(*err.lock().unwrap(), None, "no fault");
    }

    /// The probe is answered by a pretend bridge; a silent port and a port
    /// that answers nonsense each get their own explanation.
    #[test]
    fn probing_an_adapter() {
        let (mut far, port) = pty();
        let (tx, _, _) = start(Output::Serial { adapter: Adapter::Bridge, port, baud: 115_200, shape: Shape::default() });
        // Silent: normal with one-way wiring, so a note and not a fault.
        let e = ask(&tx).recv_timeout(Duration::from_secs(3)).unwrap().unwrap_err();
        assert!(matches!(e, NoAnswer::Silent(_)), "{e:?}");
        let t = e.text();
        assert!(t.contains("115200") && t.contains("one-way") && t.contains("Live preview"), "{t}");
        assert!(!t.contains("adapter TX"), "a 5 V adapter must not get this advice: {t}");
        assert_eq!(question(&mut far), [0x58, 0x56, 0x10, 0x00, 0xBE]);
        // Answers properly.
        let prx = ask(&tx);
        assert_eq!(question(&mut far), [0x58, 0x56, 0x10, 0x00, 0xBE]);
        far.write_all(&adapter::bridge::frame(adapter::bridge::T_PONG, &[1, 1, 0, 0, 0])).unwrap();
        assert_eq!(prx.recv_timeout(Duration::from_secs(3)).unwrap(), Ok(("TapKVM HID bridge, protocol 1".into(), true)));
        // Answers, but not as a bridge.
        let prx = ask(&tx);
        question(&mut far);
        far.write_all(b"hello").unwrap();
        let e = prx.recv_timeout(Duration::from_secs(3)).unwrap().unwrap_err();
        assert!(matches!(&e, NoAnswer::Fault(t) if t.contains("not like a")), "{e:?}");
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
        let (tx, output, err) = start(Output::Gadget { keyboard: kb.clone(), mouse, shape: Shape::default() });
        tx.send(Report::Keyboard([0, 0, 4, 0, 0, 0, 0, 0])).unwrap();
        assert!(ask(&tx).recv_timeout(Duration::from_secs(3)).unwrap().is_err(), "nothing to probe on the gadget");
        assert_eq!(std::fs::read(&kb).unwrap(), [0, 0, 4, 0, 0, 0, 0, 0], "raw report to the gadget file");

        let (mut far, port) = pty();
        *output.lock().unwrap() = Output::Serial { adapter: Adapter::Bridge, port, baud: 115_200, shape: Shape::default() };
        tx.send(Report::Keyboard([0; 8])).unwrap();
        assert_eq!(read_n(&mut far, 13), adapter::bridge::frame(adapter::bridge::T_KEYBOARD, &[0; 8]));
        assert_eq!(std::fs::read(&kb).unwrap().len(), 8, "nothing more went to the gadget");

        *output.lock().unwrap() =
            Output::Serial { adapter: Adapter::Ch9329, port: dir.join("ttyUSB9"), baud: 9600, shape: Shape::default() };
        tx.send(Report::Keyboard([0; 8])).unwrap();
        let e = ask(&tx).recv_timeout(Duration::from_secs(3)).unwrap().unwrap_err();
        assert!(matches!(&e, NoAnswer::Fault(t) if t.contains("ttyUSB9")), "{e:?}");
        assert!(err.lock().unwrap().as_deref().is_some_and(|e| e.contains("ttyUSB9")), "the missing port is named");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A port that takes no byte: the question cannot be written, and that is a fault.
    #[test]
    fn a_failed_write_is_a_fault() {
        let out = Output::Serial { adapter: Adapter::Bridge, port: "/dev/full".into(), baud: 115_200, shape: Shape::default() };
        let e = probe(&mut None, &out, Adapter::Bridge).unwrap_err();
        assert!(matches!(&e, NoAnswer::Fault(t) if t.contains("/dev/full")), "{e:?}");
    }

    /// A port whose other end never reads. Like the kernel, its close waits for
    /// the bytes that were not sent, unless somebody discarded them.
    struct Stuck {
        unsent: std::sync::atomic::AtomicUsize,
        drains: bool,
        closed: Sender<&'static str>,
    }
    impl Closing for Stuck {
        fn unsent(&self) -> usize {
            use std::sync::atomic::Ordering::SeqCst;
            if self.drains {
                std::thread::sleep(Duration::from_millis(60)); // slower than the test's limit in total
                let _ = self.unsent.try_update(SeqCst, SeqCst, |n| Some(n.saturating_sub(1)));
            }
            self.unsent.load(SeqCst)
        }
        fn discard(&self) {
            self.unsent.store(0, std::sync::atomic::Ordering::SeqCst);
            let _ = self.closed.send("discarded");
        }
    }
    impl Drop for Stuck {
        fn drop(&mut self) {
            if self.unsent.load(std::sync::atomic::Ordering::SeqCst) > 0 {
                std::thread::sleep(Duration::from_secs(3)); // 30 s on a real port
            }
            let _ = self.closed.send("closed");
        }
    }

    /// Closing a port that never sends does not hold up the caller (the writer
    /// thread, the console's worker). A slow port that does send gets the time it
    /// needs: the last keys-up and a pasted command leave completely.
    #[test]
    fn closing_a_port_that_never_drains_does_not_wait() {
        for (drains, want) in [(false, vec!["discarded", "closed"]), (true, vec!["closed"])] {
            let (tx, rx) = channel();
            let t = Instant::now();
            close_port(Stuck { unsent: 8.into(), drains, closed: tx }, Duration::from_millis(200));
            assert!(t.elapsed() < Duration::from_secs(1), "drains={drains}: the caller waited {:?}", t.elapsed());
            assert_eq!(rx.iter().collect::<Vec<_>>(), want, "drains={drains}");
        }
    }

    /// The real kernel behaviour. It needs a UART of this machine with nothing
    /// connected: `TAPKVM_TEST_UART=/dev/ttyS0 cargo test … -- --ignored a_real_uart`.
    #[test]
    #[ignore = "needs a real serial port"]
    fn a_real_uart_that_never_drains_closes_at_once() {
        // The coverage run starts the ignored tests too (scripts/check.sh --coverage).
        let Ok(port) = std::env::var("TAPKVM_TEST_UART") else {
            eprintln!("skipped: TAPKVM_TEST_UART names no serial port");
            return;
        };
        let mut f = open_serial(Path::new(&port), 115_200).unwrap();
        // SAFETY: the fd is open and `t` is a valid termios. Hardware flow
        // control with no cable: nothing is ever sent.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            libc::tcgetattr(f.as_raw_fd(), &mut t);
            t.c_cflag |= libc::CRTSCTS;
            assert_eq!(libc::tcsetattr(f.as_raw_fd(), libc::TCSANOW, &t), 0);
        }
        f.write_all(&[0; 13]).unwrap();
        let t = Instant::now();
        drop(f);
        assert!(t.elapsed() < Duration::from_secs(1), "the close waited {:?}", t.elapsed());
    }

    /// The Micro's own USB port gets a mark. A USB-to-serial cable and a debug
    /// probe have the same kind of name and get none.
    #[test]
    fn the_usb_port_of_an_arduino_is_marked() {
        let dir = crate::testtmp::dir("kvm-ports-own");
        let (dev, sys) = (dir.join("dev"), dir.join("sys"));
        std::fs::create_dir_all(dev.join("serial/by-id")).unwrap();
        for (n, vendor, product) in [
            ("ttyACM0", "2341", "8037"), // Micro
            ("ttyACM1", "1a86", "55d4"), // CH9102 cable
            ("ttyACM2", "2e8a", "000c"), // Pico debug probe
            ("ttyACM3", "2341", "003b"), // Arduino USB-to-serial converter
        ] {
            std::fs::write(dev.join(n), b"").unwrap();
            std::fs::create_dir_all(sys.join(n).join("device")).unwrap();
            std::fs::write(sys.join(n).join("idVendor"), format!("{vendor}\n")).unwrap();
            std::fs::write(sys.join(n).join("idProduct"), format!("{product}\n")).unwrap();
        }
        std::fs::write(dev.join("serial0"), b"").unwrap();
        std::os::unix::fs::symlink("../../ttyACM0", dev.join("serial/by-id/usb-Arduino_LLC_Arduino_Micro-if00")).unwrap();
        let ports = serial_ports_with(&dev, &sys);
        assert_eq!(ports.len(), 6, "none is hidden: {ports:?}");
        assert_eq!(board_usb_ports_in(&ports, &dev, &sys), ["/dev/serial/by-id/usb-Arduino_LLC_Arduino_Micro-if00", "/dev/ttyACM0"]);
        assert_eq!(board_usb_ports_in(&["/dev/ttyACM9".into()], &dev, &sys), Vec::<String>::new(), "unplugged");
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
