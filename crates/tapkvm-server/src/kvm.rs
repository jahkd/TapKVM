//! Remote keyboard/mouse for the HDMI source (KVM, D44).
//!
//! A USB device-mode port (the Pi Zero's data port, or another board's OTG
//! port) runs as a USB **gadget** (set up by tapkvm-netd, `netd_kvm.rs`): the HDMI source (e.g. a DVR) sees a USB keyboard and mouse.
//! This module turns `kvm_*` messages from admin viewers into HID reports and
//! writes them to `/dev/hidg0` (keyboard) and `/dev/hidg1` (mouse).
//!
//! * **One controller at a time**; another admin's `kvm_take` takes over.
//!   Take / release / take-over are audited, single key presses are not.
//! * **Mouse modes:** `relative` (default: a standard boot mouse, like the
//!   receiver of a wireless keyboard/mouse set, so it works with nearly every
//!   host; we park the pointer in the top-left corner, then move in small steps
//!   of 8 counts to stay below any pointer acceleration) or `absolute`
//!   (tablet-style, clicks land exactly where you point, if the host supports it).
//! * **No stuck keys:** releasing control, disconnecting, the window losing
//!   focus and 10 min without input all send an all-keys-up report.
//! * **Never stalls the server:** a writer thread owns the devices; reports
//!   are dropped (moves) or retried briefly (keys) when the host isn't reading.

use crate::app::App;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::{info, warn};
use tapkvm_proto::Control;

/// Absolute pointer range in the HID report descriptor (0..=32767).
pub const ABS_MAX: u16 = 32767;
/// Release control after this long without input.
pub const IDLE_RELEASE: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseMode {
    Absolute,
    Relative,
}

impl MouseMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "absolute" => Some(Self::Absolute),
            "relative" => Some(Self::Relative),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Absolute => "absolute",
            Self::Relative => "relative",
        }
    }
}

// ------------------------------------------------------------------ keyboard

/// HID modifier bit for a DOM `code`, if it is a modifier.
pub fn modifier_bit(code: &str) -> Option<u8> {
    Some(match code {
        "ControlLeft" => 0x01,
        "ShiftLeft" => 0x02,
        "AltLeft" => 0x04,
        "MetaLeft" | "OSLeft" => 0x08,
        "ControlRight" => 0x10,
        "ShiftRight" => 0x20,
        "AltRight" => 0x40,
        "MetaRight" | "OSRight" => 0x80,
        _ => return None,
    })
}

/// HID keyboard usage (page 0x07) for a DOM `KeyboardEvent.code`.
pub fn usage(code: &str) -> Option<u8> {
    if let Some(c) = code.strip_prefix("Key")
        && c.len() == 1
        && c.as_bytes()[0].is_ascii_uppercase()
    {
        return Some(4 + (c.as_bytes()[0] - b'A'));
    }
    if let Some(d) = code.strip_prefix("Digit")
        && d.len() == 1
        && d.as_bytes()[0].is_ascii_digit()
    {
        let n = d.as_bytes()[0] - b'0';
        return Some(if n == 0 { 39 } else { 29 + n });
    }
    if let Some(f) = code.strip_prefix('F')
        && let Ok(n) = f.parse::<u8>()
        && (1..=12).contains(&n)
    {
        return Some(57 + n);
    }
    if let Some(d) = code.strip_prefix("Numpad")
        && d.len() == 1
        && d.as_bytes()[0].is_ascii_digit()
    {
        let n = d.as_bytes()[0] - b'0';
        return Some(if n == 0 { 98 } else { 88 + n });
    }
    Some(match code {
        "Enter" => 40,
        "Escape" => 41,
        "Backspace" => 42,
        "Tab" => 43,
        "Space" => 44,
        "Minus" => 45,
        "Equal" => 46,
        "BracketLeft" => 47,
        "BracketRight" => 48,
        "Backslash" => 49,
        "Semicolon" => 51,
        "Quote" => 52,
        "Backquote" => 53,
        "Comma" => 54,
        "Period" => 55,
        "Slash" => 56,
        "CapsLock" => 57,
        "PrintScreen" => 70,
        "ScrollLock" => 71,
        "Pause" => 72,
        "Insert" => 73,
        "Home" => 74,
        "PageUp" => 75,
        "Delete" => 76,
        "End" => 77,
        "PageDown" => 78,
        "ArrowRight" => 79,
        "ArrowLeft" => 80,
        "ArrowDown" => 81,
        "ArrowUp" => 82,
        "NumLock" => 83,
        "NumpadDivide" => 84,
        "NumpadMultiply" => 85,
        "NumpadSubtract" => 86,
        "NumpadAdd" => 87,
        "NumpadEnter" => 88,
        "NumpadDecimal" => 99,
        "IntlBackslash" => 100,
        "ContextMenu" => 101,
        _ => return None,
    })
}

/// Pressed keys → 8-byte boot keyboard report. More than 6 keys: the newest
/// 6 are reported (simple and good enough for menus).
#[derive(Debug, Default, Clone)]
pub struct Keyboard {
    mods: u8,
    keys: Vec<u8>,
}

impl Keyboard {
    /// Apply a key event; returns the new report if anything changed.
    pub fn key(&mut self, code: &str, down: bool) -> Option<[u8; 8]> {
        let before = self.report();
        if let Some(b) = modifier_bit(code) {
            if down { self.mods |= b } else { self.mods &= !b }
        } else {
            let u = usage(code)?;
            self.keys.retain(|k| *k != u);
            if down {
                self.keys.push(u);
            }
        }
        let r = self.report();
        (r != before).then_some(r)
    }

    pub fn report(&self) -> [u8; 8] {
        let mut r = [0u8; 8];
        r[0] = self.mods;
        for (i, k) in self.keys.iter().rev().take(6).enumerate() {
            r[2 + i] = *k;
        }
        r
    }

    pub fn release_all(&mut self) {
        self.mods = 0;
        self.keys.clear();
    }

    #[cfg(test)]
    pub fn any_down(&self) -> bool {
        self.mods != 0 || !self.keys.is_empty()
    }
}

// --------------------------------------------------------------------- mouse

/// Absolute report: buttons, X (u16 LE), Y (u16 LE), wheel.
pub fn abs_report(x: f32, y: f32, buttons: u8, wheel: i8) -> [u8; 6] {
    let s = |v: f32| ((v.clamp(0.0, 1.0) * ABS_MAX as f32).round() as u16).to_le_bytes();
    let (xb, yb) = (s(x), s(y));
    [buttons & 7, xb[0], xb[1], yb[0], yb[1], wheel as u8]
}

/// Relative report: buttons, dx, dy, wheel.
pub fn rel_report(buttons: u8, dx: i8, dy: i8, wheel: i8) -> [u8; 4] {
    [buttons & 7, dx as u8, dy as u8, wheel as u8]
}

/// Pointer tracking for relative mode. Positions are in screen pixels of the
/// HDMI picture. Small steps keep the host's pointer acceleration out of the
/// way; `scale` corrects hosts that move more/less than one pixel per count.
#[derive(Debug, Clone)]
pub struct RelMouse {
    pos: Option<(f64, f64)>,
    pub step: i8,
    pub scale: f64,
}

impl RelMouse {
    pub fn new(step: i8, scale: f64) -> Self {
        Self { pos: None, step: step.clamp(1, 127), scale: if scale > 0.05 { scale } else { 1.0 } }
    }

    pub fn rehome(&mut self) {
        self.pos = None;
    }

    /// Moves (dx, dy) to bring the pointer to `target` (pixels) on a `screen`
    /// of the given size. The first call parks the pointer top-left.
    pub fn moves_to(&mut self, target: (f64, f64), screen: (f64, f64)) -> Vec<(i8, i8)> {
        let mut out = vec![];
        let step = self.step as f64;
        let (cx, cy) = match self.pos {
            Some(p) => p,
            None => {
                // Overshoot into the corner: the host clamps at its edge.
                let n = ((screen.0.max(screen.1) * 1.5) / (127.0 * self.scale)).ceil() as usize + 2;
                out.extend(std::iter::repeat_n((-127i8, -127i8), n));
                (0.0, 0.0)
            }
        };
        let mut dx = ((target.0 - cx) / self.scale).round();
        let mut dy = ((target.1 - cy) / self.scale).round();
        let (mut nx, mut ny) = (cx, cy);
        while dx != 0.0 || dy != 0.0 {
            let sx = dx.clamp(-step, step);
            let sy = dy.clamp(-step, step);
            out.push((sx as i8, sy as i8));
            dx -= sx;
            dy -= sy;
            nx += sx * self.scale;
            ny += sy * self.scale;
        }
        self.pos = Some((nx.clamp(0.0, screen.0), ny.clamp(0.0, screen.1)));
        out
    }
}

// ---------------------------------------------------------------- devices

enum Report {
    Keyboard([u8; 8]),
    Mouse(Vec<u8>),
}

/// How long to drop reports after the host stopped reading (cable unplugged,
/// source off), so they don't pile up and replay late.
const HOST_GONE_PAUSE: Duration = Duration::from_secs(2);

/// Writer thread: owns the HID device files and writes every report **in
/// order, none skipped** — a lost relative move would leave the pointer in the
/// wrong place, and a drawn unlock pattern needs every point. Files are reopened
/// after an error, so a re-created gadget (mode change, replug) is picked up.
fn writer(kb: PathBuf, mouse: PathBuf, rx: std::sync::mpsc::Receiver<Report>, last_error: Arc<Mutex<Option<String>>>) {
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

fn write_report(files: &mut HashMap<PathBuf, std::fs::File>, path: &PathBuf, bytes: &[u8]) -> std::io::Result<()> {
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

fn open_nonblocking(path: &PathBuf) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NONBLOCK);
    }
    o.open(path)
}

// --------------------------------------------------------------- controller

#[derive(Debug, Clone)]
pub struct Controller {
    /// Hub viewer id of the controlling connection.
    pub viewer: u64,
    pub user: String,
    pub ip: String,
    pub since: Instant,
}

struct Inner {
    controller: Option<Controller>,
    keyboard: Keyboard,
    buttons: u8,
    rel: RelMouse,
    /// Last absolute position (absolute mode), so "buttons up" doesn't jump.
    abs_pos: (f32, f32),
    last_input: Instant,
}

/// Largest gap (screen pixels) between two absolute positions while a button
/// is held: a fast swipe still passes over every dot of an unlock pattern.
pub const DRAG_STEP_PX: f64 = 8.0;

impl Inner {
    /// Mouse reports for a pointer update, like a real mouse would produce:
    /// the pointer first travels to the new position with the buttons as they
    /// were, then the buttons change (so a press lands exactly where the user
    /// touched, and a release where they let go); while a button is held the
    /// path is filled in so drags and drawn patterns are continuous.
    /// Reports for a direct movement of (`dx`, `dy`) screen pixels. Relative
    /// mode: passed on as-is (split into ±127 steps, `scale` applied), and the
    /// tracked position is forgotten (the host's acceleration moved it by an
    /// unknown amount; the next click on the picture parks it again).
    /// Absolute mode: the position moves by that many pixels.
    fn move_reports(&mut self, mode: MouseMode, screen: (f64, f64), dx: i16, dy: i16, buttons: u8, wheel: i8) -> Vec<Vec<u8>> {
        let now = buttons & 7;
        let mut v = vec![];
        match mode {
            MouseMode::Relative => {
                self.rel.rehome();
                let (mut rx, mut ry) = ((dx as f64 / self.rel.scale).round(), (dy as f64 / self.rel.scale).round());
                while rx != 0.0 || ry != 0.0 {
                    let (sx, sy) = (rx.clamp(-127.0, 127.0), ry.clamp(-127.0, 127.0));
                    v.push(rel_report(now, sx as i8, sy as i8, 0).to_vec());
                    rx -= sx;
                    ry -= sy;
                }
                if now != self.buttons || wheel != 0 || v.is_empty() {
                    v.push(rel_report(now, 0, 0, wheel).to_vec());
                }
            }
            MouseMode::Absolute => {
                let (fx, fy) = self.abs_pos;
                let x = (fx + dx as f32 / screen.0.max(1.0) as f32).clamp(0.0, 1.0);
                let y = (fy + dy as f32 / screen.1.max(1.0) as f32).clamp(0.0, 1.0);
                self.abs_pos = (x, y);
                v.push(abs_report(x, y, now, wheel).to_vec());
            }
        }
        self.buttons = now;
        v
    }

    fn pointer_reports(&mut self, mode: MouseMode, screen: (f64, f64), x: f32, y: f32, buttons: u8, wheel: i8) -> Vec<Vec<u8>> {
        let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        let (prev, now) = (self.buttons, buttons & 7);
        self.buttons = now;
        let mut v: Vec<Vec<u8>> = vec![];
        match mode {
            MouseMode::Absolute => {
                let (fx, fy) = self.abs_pos;
                let dist = (((x - fx) as f64 * screen.0).powi(2) + ((y - fy) as f64 * screen.1).powi(2)).sqrt();
                if dist > 0.0 {
                    let n = if prev != 0 { (dist / DRAG_STEP_PX).ceil() as usize } else { 1 };
                    for i in 1..=n {
                        let t = i as f32 / n as f32;
                        v.push(abs_report(fx + (x - fx) * t, fy + (y - fy) * t, prev, 0).to_vec());
                    }
                }
                if now != prev || wheel != 0 {
                    v.push(abs_report(x, y, now, wheel).to_vec());
                }
                self.abs_pos = (x, y);
            }
            MouseMode::Relative => {
                let t = (x as f64 * screen.0, y as f64 * screen.1);
                v.extend(self.rel.moves_to(t, screen).into_iter().map(|(dx, dy)| rel_report(prev, dx, dy, 0).to_vec()));
                if now != prev || wheel != 0 {
                    v.push(rel_report(now, 0, 0, wheel).to_vec());
                }
            }
        }
        v
    }
}

pub struct Kvm {
    inner: Mutex<Inner>,
    tx: Mutex<Option<Sender<Report>>>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl Default for Kvm {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Inner {
                controller: None,
                keyboard: Keyboard::default(),
                buttons: 0,
                rel: RelMouse::new(8, 1.0),
                abs_pos: (0.5, 0.5),
                last_input: Instant::now(),
            }),
            tx: Mutex::new(None),
            last_error: Arc::new(Mutex::new(None)),
        }
    }
}

/// Settings (DB `kvm.*`).
#[derive(Debug, Clone, PartialEq)]
pub struct KvmSettings {
    pub enabled: bool,
    pub mode: MouseMode,
    /// Relative mode: max counts per report and pixels per count.
    pub rel_step: i8,
    pub rel_scale: f64,
    /// USB link speed (`kvm.usb_speed`): full (USB 1.1, default, like a real
    /// keyboard), high or super. High speed reset the link every few seconds
    /// through an ordinary cable on the first real test.
    pub usb_speed: crate::netd_kvm::UsbSpeed,
    /// The board is powered through the USB cable to the source
    /// (`kvm.usb_power` = "bus").
    pub bus_powered: bool,
    /// Current requested from the source, mA (`kvm.usb_ma`; default 500 when
    /// bus-powered, 100 otherwise; capped by the speed's USB limit).
    pub usb_ma: u16,
}

impl KvmSettings {
    pub fn load(app: &App) -> Self {
        let bus_powered = app.db.setting("kvm.usb_power").ok().flatten().as_deref() == Some("bus");
        Self {
            enabled: app.setting_bool("kvm.enabled", false),
            mode: app.db.setting("kvm.mouse_mode").ok().flatten().as_deref().and_then(MouseMode::parse).unwrap_or(MouseMode::Relative),
            rel_step: app.setting_u32("kvm.rel_step", 8).clamp(1, 127) as i8,
            rel_scale: app
                .db
                .setting("kvm.rel_scale")
                .ok()
                .flatten()
                .and_then(|v| v.parse().ok())
                .filter(|v: &f64| (0.1..=10.0).contains(v))
                .unwrap_or(1.0),
            usb_speed: app
                .db
                .setting("kvm.usb_speed")
                .ok()
                .flatten()
                .as_deref()
                .and_then(crate::netd_kvm::UsbSpeed::parse)
                .unwrap_or_default(),
            bus_powered,
            usb_ma: app.setting_u32("kvm.usb_ma", if bus_powered { 500 } else { 100 }).clamp(2, 900) as u16,
        }
    }
}

/// UDC state of the gadget: `configured` once the host has enumerated us.
pub fn usb_state() -> Option<String> {
    let dir = std::fs::read_dir("/sys/class/udc").ok()?;
    let e = dir.flatten().next()?;
    std::fs::read_to_string(e.path().join("state")).ok().map(|s| s.trim().to_string())
}

impl Kvm {
    fn sender(&self, app: &App) -> Option<Sender<Report>> {
        let mut g = self.tx.lock().unwrap();
        if g.is_none() {
            let (tx, rx) = channel();
            let (kb, mouse, err) = (app.cfg.kvm.keyboard_dev.clone().into(), app.cfg.kvm.mouse_dev.clone().into(), self.last_error.clone());
            std::thread::Builder::new().name("tapkvm-kvm".into()).spawn(move || writer(kb, mouse, rx, err)).ok()?;
            *g = Some(tx);
        }
        g.clone()
    }

    /// Queue a report. Unbounded and ordered: the writer drops reports itself
    /// while the host is not reading, so this never grows without limit for long.
    fn send(&self, app: &App, r: Report) {
        if let Some(tx) = self.sender(app) {
            let _ = tx.send(r);
        }
    }

    /// Whether remote control can work now, and why not.
    pub fn availability(&self, app: &App) -> (bool, Option<String>) {
        let s = KvmSettings::load(app);
        if !s.enabled {
            return (false, Some("remote keyboard/mouse is turned off (Settings → Remote control)".into()));
        }
        if !std::path::Path::new(&app.cfg.kvm.keyboard_dev).exists() || !std::path::Path::new(&app.cfg.kvm.mouse_dev).exists() {
            return (false, Some("USB keyboard/mouse gadget not set up (needs a USB device-mode port: a Pi Zero's data port or another board's OTG port; see docs/HARDWARE.md)".into()));
        }
        let note = match usb_state().as_deref() {
            Some("configured") | None => self.last_error.lock().unwrap().clone(),
            Some(s) => Some(format!("USB cable to the HDMI source not connected ({s})")),
        };
        (true, note)
    }

    pub fn state_for(&self, app: &App, viewer: u64) -> Control {
        let (available, note) = self.availability(app);
        let c = self.inner.lock().unwrap().controller.clone();
        Control::KvmState {
            available,
            note,
            you: c.as_ref().is_some_and(|c| c.viewer == viewer),
            controller: c.map(|c| c.user),
            mode: KvmSettings::load(app).mode.as_str().into(),
        }
    }

    pub fn controller(&self) -> Option<Controller> {
        self.inner.lock().unwrap().controller.clone()
    }

    /// Take control (admins only — checked by the caller). Returns the
    /// previous controller's user name on a take-over.
    pub fn take(&self, app: &App, viewer: u64, user: &str, ip: &str) -> Result<Option<String>, String> {
        let (ok, note) = self.availability(app);
        if !ok {
            return Err(note.unwrap_or_default());
        }
        let prev = {
            let mut g = self.inner.lock().unwrap();
            let prev = g.controller.take().filter(|c| c.viewer != viewer);
            g.controller = Some(Controller { viewer, user: user.into(), ip: ip.into(), since: Instant::now() });
            g.last_input = Instant::now();
            let s = KvmSettings::load(app);
            g.rel = RelMouse::new(s.rel_step, s.rel_scale);
            prev
        };
        self.all_up(app);
        let target = match &prev {
            Some(p) => format!("took over from {}", p.user),
            None => String::new(),
        };
        crate::api::audit(app, user, ip, "kvm.take", &target, "ok");
        info!("remote keyboard/mouse: {user} took control{}", if target.is_empty() { String::new() } else { format!(" ({target})") });
        self.broadcast(app);
        Ok(prev.map(|p| p.user))
    }

    /// Release if `viewer` controls (or always with `None`). Keys go up first.
    pub fn release(&self, app: &App, viewer: Option<u64>, why: &str) -> bool {
        let c = {
            let mut g = self.inner.lock().unwrap();
            match &g.controller {
                Some(c) if viewer.is_none_or(|v| v == c.viewer) => g.controller.take(),
                _ => None,
            }
        };
        let Some(c) = c else { return false };
        self.all_up(app);
        crate::api::audit(app, &c.user, &c.ip, "kvm.release", why, "ok");
        info!("remote keyboard/mouse released by {} ({why}) after {}s", c.user, c.since.elapsed().as_secs());
        self.broadcast(app);
        true
    }

    fn is_controller(&self, viewer: u64) -> bool {
        let mut g = self.inner.lock().unwrap();
        let ok = g.controller.as_ref().is_some_and(|c| c.viewer == viewer);
        if ok {
            g.last_input = Instant::now();
        }
        ok
    }

    pub fn all_up(&self, app: &App) {
        // Always sent, even if nothing is down here: the host may still hold
        // a key from before a restart or a lost report.
        let pos = {
            let mut g = self.inner.lock().unwrap();
            g.keyboard.release_all();
            g.buttons = 0;
            g.abs_pos
        };
        self.send(app, Report::Keyboard([0; 8]));
        let m = match KvmSettings::load(app).mode {
            MouseMode::Absolute => abs_report(pos.0, pos.1, 0, 0).to_vec(),
            MouseMode::Relative => rel_report(0, 0, 0, 0).to_vec(),
        };
        self.send(app, Report::Mouse(m));
    }

    pub fn key(&self, app: &App, viewer: u64, code: &str, down: bool) {
        if !self.is_controller(viewer) {
            return;
        }
        let r = self.inner.lock().unwrap().keyboard.key(code, down);
        if let Some(r) = r {
            self.send(app, Report::Keyboard(r));
        }
    }

    pub fn pointer(&self, app: &App, viewer: u64, x: f32, y: f32, buttons: u8, wheel: i8) {
        if !self.is_controller(viewer) || !x.is_finite() || !y.is_finite() {
            return;
        }
        let mode = KvmSettings::load(app).mode;
        let screen = app.hub.video_config().map(|v| (v.width as f64, v.height as f64)).unwrap_or((1920.0, 1080.0));
        let reports = self.inner.lock().unwrap().pointer_reports(mode, screen, x, y, buttons, wheel);
        for r in reports {
            self.send(app, Report::Mouse(r));
        }
    }

    /// Direct movement (see [`Control::KvmMove`]).
    pub fn move_by(&self, app: &App, viewer: u64, dx: i16, dy: i16, buttons: u8, wheel: i8) {
        if !self.is_controller(viewer) {
            return;
        }
        let mode = KvmSettings::load(app).mode;
        let screen = app.hub.video_config().map(|v| (v.width as f64, v.height as f64)).unwrap_or((1920.0, 1080.0));
        let reports = self.inner.lock().unwrap().move_reports(mode, screen, dx, dy, buttons, wheel);
        for r in reports {
            self.send(app, Report::Mouse(r));
        }
    }

    pub fn keys_up(&self, app: &App, viewer: u64) {
        if self.is_controller(viewer) {
            self.all_up(app);
        }
    }

    pub fn rehome(&self, viewer: u64) {
        if self.is_controller(viewer) {
            self.inner.lock().unwrap().rel.rehome();
        }
    }

    /// Release after [`IDLE_RELEASE`] without input. Called periodically.
    pub fn tick(&self, app: &App) {
        let idle = {
            let g = self.inner.lock().unwrap();
            g.controller.is_some() && g.last_input.elapsed() > IDLE_RELEASE
        };
        if idle {
            self.release(app, None, "idle for 10 min");
        }
    }

    /// Tell every connection the new state (stream.rs filters by role).
    pub fn broadcast(&self, app: &App) {
        app.hub.notify_kvm();
    }
}

/// Ask tapkvm-netd (root) to create or remove the USB gadget per the settings.
pub async fn apply_gadget(app: &App) -> Result<serde_json::Value, String> {
    if !app.netd.enabled() {
        return Err("the system helper (tapkvm-netd) is not running, so the USB gadget can't be set up".into());
    }
    let s = KvmSettings::load(app);
    let r = app
        .netd
        .request(&crate::netctl::NetdRequest::HidGadget {
            enable: s.enabled,
            mouse: s.mode.as_str().into(),
            speed: s.usb_speed,
            bus_powered: s.bus_powered,
            max_ma: s.usb_ma,
        })
        .await
        .map_err(|e| e.to_string())?;
    if r.ok { Ok(r.data) } else { Err(r.error.unwrap_or_default()) }
}

/// Background task: set the gadget up at start, release idle control, and
/// tell admin clients when availability changes (cable plugged/unplugged).
pub async fn run(app: Arc<App>) {
    if KvmSettings::load(&app).enabled
        && let Err(e) = apply_gadget(&app).await
    {
        warn!("remote keyboard/mouse: {e}");
    }
    let mut last = None;
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        app.kvm.tick(&app);
        let a = app.kvm.availability(&app);
        if last.as_ref() != Some(&a) {
            if last.is_some() {
                app.kvm.broadcast(&app);
            }
            last = Some(a);
        }
    }
}

/// Handle one `kvm_*` message from a stream connection. Returns a reply for
/// this connection (state or refusal), if any.
/// `allowed`: the connection's user holds `kvm.control` (D49), re-checked by
/// stream.rs every 5 s.
pub fn handle(app: &Arc<App>, viewer: u64, user: &str, allowed: bool, ip: &str, msg: &Control) -> Option<Control> {
    let kvm = &app.kvm;
    if !allowed {
        return matches!(msg, Control::KvmTake).then(|| Control::KvmState {
            available: false,
            note: Some("you don't have the remote-control permission".into()),
            controller: None,
            you: false,
            mode: KvmSettings::load(app).mode.as_str().into(),
        });
    }
    match msg {
        // On success every admin connection (this one included) gets the new
        // state through the broadcast; reply directly only when nothing changed.
        Control::KvmTake => match kvm.take(app, viewer, user, ip) {
            Ok(_) => None,
            Err(e) => {
                warn!("remote keyboard/mouse refused for {user}: {e}");
                Some(kvm.state_for(app, viewer))
            }
        },
        Control::KvmRelease => (!kvm.release(app, Some(viewer), "released")).then(|| kvm.state_for(app, viewer)),
        Control::KvmPointer { x, y, buttons, wheel } => {
            kvm.pointer(app, viewer, *x, *y, *buttons, *wheel);
            None
        }
        Control::KvmKey { code, down } => {
            kvm.key(app, viewer, code, *down);
            None
        }
        Control::KvmKeysUp => {
            kvm.keys_up(app, viewer);
            None
        }
        Control::KvmRehome => {
            kvm.rehome(viewer);
            None
        }
        Control::KvmMove { dx, dy, buttons, wheel } => {
            kvm.move_by(app, viewer, *dx, *dy, *buttons, *wheel);
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_usages() {
        assert_eq!(usage("KeyA"), Some(4));
        assert_eq!(usage("KeyZ"), Some(29));
        assert_eq!(usage("Digit1"), Some(30));
        assert_eq!(usage("Digit0"), Some(39));
        assert_eq!(usage("F1"), Some(58));
        assert_eq!(usage("F12"), Some(69));
        assert_eq!(usage("Enter"), Some(40));
        assert_eq!(usage("ArrowUp"), Some(82));
        assert_eq!(usage("Numpad0"), Some(98));
        assert_eq!(usage("Numpad9"), Some(97));
        assert_eq!(usage("Keya"), None);
        assert_eq!(usage("F13"), None);
        assert_eq!(usage("Nonsense"), None);
        assert_eq!(modifier_bit("ShiftRight"), Some(0x20));
    }

    #[test]
    fn keyboard_reports_track_pressed_keys() {
        let mut k = Keyboard::default();
        assert_eq!(k.key("ShiftLeft", true), Some([2, 0, 0, 0, 0, 0, 0, 0]));
        assert_eq!(k.key("KeyA", true), Some([2, 0, 4, 0, 0, 0, 0, 0]));
        assert_eq!(k.key("KeyA", true), None, "key repeat changes nothing");
        assert_eq!(k.key("KeyB", true).unwrap()[2..4], [5, 4], "newest first");
        assert_eq!(k.key("KeyA", false).unwrap()[2..4], [5, 0]);
        assert_eq!(k.key("Unknown", true), None);
        for c in ["KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH"] {
            k.key(c, true);
        }
        assert_eq!(k.report()[2], 11, "7 keys held: the newest 6 are reported");
        assert!(k.any_down());
        k.release_all();
        assert_eq!(k.report(), [0; 8]);
    }

    #[test]
    fn absolute_and_relative_reports() {
        assert_eq!(abs_report(0.0, 0.0, 1, 0), [1, 0, 0, 0, 0, 0]);
        assert_eq!(abs_report(1.0, 1.0, 0, 0), [0, 0xff, 0x7f, 0xff, 0x7f, 0]);
        assert_eq!(abs_report(2.0, -1.0, 0xff, -1), [7, 0xff, 0x7f, 0, 0, 0xff], "clamped; only 3 buttons");
        assert_eq!(rel_report(2, -5, 7, 1), [2, 0xfb, 7, 1]);
    }

    #[test]
    fn relative_mouse_homes_then_moves_in_small_steps() {
        let mut m = RelMouse::new(16, 1.0);
        let v = m.moves_to((100.0, 40.0), (1920.0, 1080.0));
        let homing = v.iter().take_while(|s| **s == (-127, -127)).count();
        assert!(homing as f64 * 127.0 >= 1920.0, "parks top-left first ({homing} steps)");
        let rest = &v[homing..];
        assert!(rest.iter().all(|(x, y)| x.abs() <= 16 && y.abs() <= 16));
        let (sx, sy) = rest.iter().fold((0i32, 0i32), |a, (x, y)| (a.0 + *x as i32, a.1 + *y as i32));
        assert_eq!((sx, sy), (100, 40));
        // Next move is relative to the tracked position, no homing.
        let v = m.moves_to((90.0, 50.0), (1920.0, 1080.0));
        assert!(v.iter().all(|s| *s != (-127, -127)));
        assert_eq!(v.iter().fold((0i32, 0i32), |a, (x, y)| (a.0 + *x as i32, a.1 + *y as i32)), (-10, 10));
        assert!(m.moves_to((90.0, 50.0), (1920.0, 1080.0)).is_empty(), "no movement, no reports");
        // A host that moves 2 px per count needs half the counts.
        let mut m2 = RelMouse::new(127, 2.0);
        let v = m2.moves_to((200.0, 0.0), (1920.0, 1080.0));
        let n = v.iter().take_while(|s| **s == (-127, -127)).count();
        assert_eq!(v[n..].iter().map(|s| s.0 as i32).sum::<i32>(), 100);
        m2.rehome();
        assert_eq!(m2.moves_to((0.0, 0.0), (1920.0, 1080.0)).first(), Some(&(-127, -127)));
    }

    fn inner() -> Inner {
        Inner {
            controller: None,
            keyboard: Keyboard::default(),
            buttons: 0,
            rel: RelMouse::new(8, 1.0),
            abs_pos: (0.5, 0.5),
            last_input: Instant::now(),
        }
    }
    const SCREEN: (f64, f64) = (1920.0, 1080.0);

    /// Direct movement (pointer lock, RDP): passed on as-is in relative mode,
    /// split into ±127 steps; moves the position in absolute mode.
    #[test]
    fn direct_moves() {
        let mut i = inner();
        let r = i.move_reports(MouseMode::Relative, SCREEN, 300, -20, 0, 0);
        let steps: Vec<(i8, i8)> = r.iter().map(|r| (r[1] as i8, r[2] as i8)).collect();
        assert_eq!(steps, vec![(127, -20), (127, 0), (46, 0)]);
        // A press with no movement still goes out; the button is held in later moves.
        let r = i.move_reports(MouseMode::Relative, SCREEN, 0, 0, 1, 0);
        assert_eq!(r, vec![vec![1, 0, 0, 0]]);
        assert_eq!(i.move_reports(MouseMode::Relative, SCREEN, 5, 5, 1, 0), vec![vec![1, 5, 5, 0]]);
        // Scale applies.
        i.rel.scale = 2.0;
        assert_eq!(i.move_reports(MouseMode::Relative, SCREEN, 10, 0, 0, 0)[0][1], 5);
        // Absolute: 192 px right on a 1920 px screen = +0.1.
        let mut i = inner();
        let r = i.move_reports(MouseMode::Absolute, SCREEN, 192, 0, 0, 0);
        let (_, x, y) = abs_px(&r[0]);
        assert!((x - 1152.0).abs() < 2.0 && (y - 540.0).abs() < 2.0, "{x},{y}");
        // Clamped at the edge.
        i.move_reports(MouseMode::Absolute, SCREEN, 30000, 30000, 0, 0);
        assert_eq!(i.abs_pos, (1.0, 1.0));
    }
    /// Absolute report → (buttons, x px, y px).
    fn abs_px(r: &[u8]) -> (u8, f64, f64) {
        let v = |lo: u8, hi: u8| u16::from_le_bytes([lo, hi]) as f64 / ABS_MAX as f64;
        (r[0], v(r[1], r[2]) * SCREEN.0, v(r[3], r[4]) * SCREEN.1)
    }

    #[test]
    fn absolute_press_lands_at_the_destination_and_drags_are_filled_in() {
        let mut g = inner();
        // Touch down somewhere else: move there with the button up, then press.
        let v = g.pointer_reports(MouseMode::Absolute, SCREEN, 0.1, 0.1, 1, 0);
        assert_eq!(v.len(), 2);
        assert_eq!(abs_px(&v[0]).0, 0, "travel with the button up");
        assert_eq!(abs_px(&v[1]), abs_px(&abs_report(0.1, 0.1, 1, 0)), "press at the touch point");
        // Fast drag across the screen in one sample: filled in, button held throughout.
        let v = g.pointer_reports(MouseMode::Absolute, SCREEN, 0.9, 0.1, 1, 0);
        assert!(v.len() >= 190, "{} points", v.len());
        let pts: Vec<_> = v.iter().map(|r| abs_px(r)).collect();
        assert!(pts.iter().all(|p| p.0 == 1));
        for w in pts.windows(2) {
            assert!((w[1].1 - w[0].1).hypot(w[1].2 - w[0].2) <= DRAG_STEP_PX + 0.5, "gap {:?}", w);
        }
        // Let go in place: exactly one report, button up.
        let v = g.pointer_reports(MouseMode::Absolute, SCREEN, 0.9, 0.1, 0, 0);
        assert_eq!(v.len(), 1);
        assert_eq!(abs_px(&v[0]).0, 0);
        // Hovering adds no fill-in and no report when nothing changed.
        assert_eq!(g.pointer_reports(MouseMode::Absolute, SCREEN, 0.2, 0.2, 0, 0).len(), 1);
        assert!(g.pointer_reports(MouseMode::Absolute, SCREEN, 0.2, 0.2, 0, 0).is_empty());
    }

    /// An "L" pattern on a 3×3 unlock grid drawn with only three samples (start,
    /// corner, end) still passes over the dots in between.
    #[test]
    fn a_sparse_pattern_draw_passes_every_dot_on_the_way() {
        let dot = |c: f64, r: f64| (0.35 + 0.15 * c, 0.3 + 0.2 * r); // fractions of the picture
        let mut g = inner();
        let mut path = vec![];
        for (i, (c, r)) in [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0)].into_iter().enumerate() {
            let (x, y) = dot(c, r);
            path.extend(g.pointer_reports(MouseMode::Absolute, SCREEN, x as f32, y as f32, 1, 0).iter().map(|r| abs_px(r)));
            if i == 0 {
                path.retain(|p| p.0 == 1); // the travel to the first dot is not part of the pattern
            }
        }
        path.extend(
            g.pointer_reports(MouseMode::Absolute, SCREEN, dot(2.0, 2.0).0 as f32, dot(2.0, 2.0).1 as f32, 0, 0).iter().map(|r| abs_px(r)),
        );
        assert!(path[..path.len() - 1].iter().all(|p| p.0 == 1), "button held for the whole pattern");
        assert_eq!(path.last().unwrap().0, 0, "released at the end");
        for (c, r) in [(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (2.0, 1.0), (2.0, 2.0)] {
            let (dx, dy) = (dot(c, r).0 * SCREEN.0, dot(c, r).1 * SCREEN.1);
            let near = path.iter().map(|p| (p.1 - dx).hypot(p.2 - dy)).fold(f64::MAX, f64::min);
            assert!(near < 5.0, "dot ({c},{r}) missed by {near:.1} px");
        }
    }

    #[test]
    fn relative_press_after_travel_and_drag_keeps_the_button() {
        let mut g = inner();
        let v = g.pointer_reports(MouseMode::Relative, SCREEN, 0.25, 0.25, 1, 0);
        let (last, travel) = v.split_last().unwrap();
        assert!(travel.iter().all(|r| r[0] == 0), "homing and travel with the button up");
        assert_eq!(last, &rel_report(1, 0, 0, 0).to_vec(), "then press in place");
        let v = g.pointer_reports(MouseMode::Relative, SCREEN, 0.5, 0.25, 1, 0);
        assert!(v.iter().all(|r| r[0] == 1 && (r[1] as i8).abs() <= 8));
        assert_eq!(v.iter().map(|r| r[1] as i8 as i32).sum::<i32>(), 480, "dragged a quarter of 1920 px");
        let v = g.pointer_reports(MouseMode::Relative, SCREEN, 0.5, 0.25, 0, 0);
        assert_eq!(v, vec![rel_report(0, 0, 0, 0).to_vec()], "release in place");
    }

    #[test]
    fn mouse_modes() {
        assert_eq!(MouseMode::parse("absolute"), Some(MouseMode::Absolute));
        assert_eq!(MouseMode::parse("relative").unwrap().as_str(), "relative");
        assert_eq!(MouseMode::parse("x"), None);
    }
}
