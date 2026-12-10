//! Remote keyboard/mouse for the HDMI source (KVM, D44).
//!
//! The Pi Zero's USB data port runs as a USB **gadget** (set up by tapkvm-netd,
//! `netd_kvm.rs`): the HDMI source (e.g. a DVR) sees a USB keyboard and mouse.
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
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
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

/// Writer thread: owns the HID device files. Opened per write burst so a
/// gadget that was re-created (mode change, cable replug) is picked up.
fn writer(kb: PathBuf, mouse: PathBuf, rx: std::sync::mpsc::Receiver<Report>, last_error: Arc<Mutex<Option<String>>>) {
    let mut files: HashMap<PathBuf, std::fs::File> = HashMap::new();
    while let Ok(r) = rx.recv() {
        let (path, bytes, must) = match &r {
            Report::Keyboard(b) => (&kb, b.to_vec(), true),
            Report::Mouse(b) => (&mouse, b.clone(), false),
        };
        let res = write_report(&mut files, path, &bytes, must);
        *last_error.lock().unwrap() = res.err().map(|e| format!("{}: {e}", path.display()));
    }
}

fn write_report(files: &mut HashMap<PathBuf, std::fs::File>, path: &PathBuf, bytes: &[u8], must: bool) -> std::io::Result<()> {
    let tries = if must { 20 } else { 2 };
    for attempt in 0..tries {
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

pub struct Kvm {
    inner: Mutex<Inner>,
    tx: Mutex<Option<SyncSender<Report>>>,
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
}

impl KvmSettings {
    pub fn load(app: &App) -> Self {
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
    fn sender(&self, app: &App) -> Option<SyncSender<Report>> {
        let mut g = self.tx.lock().unwrap();
        if g.is_none() {
            let (tx, rx) = sync_channel(256);
            let (kb, mouse, err) = (app.cfg.kvm.keyboard_dev.clone().into(), app.cfg.kvm.mouse_dev.clone().into(), self.last_error.clone());
            std::thread::Builder::new().name("tapkvm-kvm".into()).spawn(move || writer(kb, mouse, rx, err)).ok()?;
            *g = Some(tx);
        }
        g.clone()
    }

    fn send(&self, app: &App, r: Report) {
        let Some(tx) = self.sender(app) else { return };
        match tx.try_send(r) {
            Ok(()) => {}
            Err(TrySendError::Full(Report::Keyboard(b))) => {
                // Key reports must not be lost (stuck keys): wait briefly.
                let tx2 = tx.clone();
                std::thread::spawn(move || {
                    let _ = tx2.send(Report::Keyboard(b));
                });
            }
            Err(_) => {} // a dropped pointer move is harmless
        }
    }

    /// Whether remote control can work now, and why not.
    pub fn availability(&self, app: &App) -> (bool, Option<String>) {
        let s = KvmSettings::load(app);
        if !s.enabled {
            return (false, Some("remote keyboard/mouse is turned off (Settings → Remote control)".into()));
        }
        if !std::path::Path::new(&app.cfg.kvm.keyboard_dev).exists() || !std::path::Path::new(&app.cfg.kvm.mouse_dev).exists() {
            return (false, Some("USB keyboard/mouse gadget not set up (needs a Pi Zero, see docs/SETUP.md)".into()));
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
        let s = KvmSettings::load(app);
        let screen = app.hub.video_config().map(|v| (v.width as f64, v.height as f64)).unwrap_or((1920.0, 1080.0));
        let reports: Vec<Vec<u8>> = {
            let mut g = self.inner.lock().unwrap();
            g.buttons = buttons & 7;
            match s.mode {
                MouseMode::Absolute => {
                    g.abs_pos = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
                    vec![abs_report(x, y, buttons, wheel).to_vec()]
                }
                MouseMode::Relative => {
                    let t = (x.clamp(0.0, 1.0) as f64 * screen.0, y.clamp(0.0, 1.0) as f64 * screen.1);
                    let mut v: Vec<Vec<u8>> =
                        g.rel.moves_to(t, screen).into_iter().map(|(dx, dy)| rel_report(buttons, dx, dy, 0).to_vec()).collect();
                    // Buttons/wheel change without movement still need a report.
                    if v.is_empty() || wheel != 0 {
                        v.push(rel_report(buttons, 0, 0, wheel).to_vec());
                    }
                    v
                }
            }
        };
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
        .request(&crate::netctl::NetdRequest::HidGadget { enable: s.enabled, mouse: s.mode.as_str().into() })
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
pub fn handle(app: &Arc<App>, viewer: u64, user: &str, role: &str, ip: &str, msg: &Control) -> Option<Control> {
    let kvm = &app.kvm;
    if role != "admin" {
        return matches!(msg, Control::KvmTake).then(|| Control::KvmState {
            available: false,
            note: Some("only admins can control the HDMI source".into()),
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

    #[test]
    fn mouse_modes() {
        assert_eq!(MouseMode::parse("absolute"), Some(MouseMode::Absolute));
        assert_eq!(MouseMode::parse("relative").unwrap().as_str(), "relative");
        assert_eq!(MouseMode::parse("x"), None);
    }
}
