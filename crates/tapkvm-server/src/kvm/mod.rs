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
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapkvm_proto::Control;
use tapkvm_proto::mouse::MainPixels;
use tracing::{info, warn};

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

// One file per area (ROADMAP 3.8); everything is re-exported under the old names.
pub mod adapter;
pub(crate) mod devices;
pub mod firmware;
pub mod firmware_github;
mod keyboard;
pub mod layout;
pub mod media;
mod mouse;
pub mod typing;

pub use adapter::{Adapter, Shape};
pub(crate) use devices::*;
use firmware::{Image, Job, Programs, Talk};
pub(crate) use keyboard::*;
pub(crate) use mouse::*;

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
    /// The media key that is down (usage), or 0.
    media: u16,
    buttons: u8,
    rel: RelMouse,
    /// Last absolute position (absolute mode), so "buttons up" doesn't jump.
    abs_pos: (f32, f32),
    /// A movement of a viewer, in pixels of the main stream.
    moved: MainPixels,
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
        let now = buttons & ALL_BUTTONS;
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
        let (prev, now) = (self.buttons, buttons & ALL_BUTTONS);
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
    /// How far an update of a Pico's firmware is.
    percent: Arc<AtomicU8>,
    /// What runs now about the firmware of a Pico. Set only with `inner` locked and no controller,
    /// so nobody can have control at the same time.
    firmware: Mutex<Option<Job>>,
    /// Which firmware is on the Pico, asked one time after it answered. `Some(None)`: it does not
    /// say (older firmware, or an Arduino). `None`: not asked yet, as with one-way wiring.
    pico: Mutex<Option<Option<Programs>>>,
    /// The adapter gave an answer since these settings are in use, so both data wires are there.
    answered: std::sync::atomic::AtomicBool,
    /// Where the writer thread sends reports now (gadget files or a serial adapter, D72).
    output: Arc<Mutex<Output>>,
    /// What the serial adapter last said about itself (`None` = not asked yet).
    adapter_info: Mutex<Option<ProbeResult>>,
    /// Where the answer of a busy writer arrives later: it replaces "busy" (D201).
    late: Mutex<Option<std::sync::mpsc::Receiver<ProbeResult>>>,
    /// Number of the text/macro playback that may run; a newer playback or
    /// the end of a control session changes it, which stops the old one.
    playback: std::sync::atomic::AtomicU64,
}

impl Default for Kvm {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Inner {
                controller: None,
                keyboard: Keyboard::default(),
                media: 0,
                buttons: 0,
                rel: RelMouse::new(8, 1.0),
                abs_pos: (0.5, 0.5),
                moved: MainPixels::default(),
                last_input: Instant::now(),
            }),
            tx: Mutex::new(None),
            last_error: Arc::new(Mutex::new(None)),
            percent: Arc::default(),
            firmware: Mutex::new(None),
            pico: Mutex::new(None),
            answered: Default::default(),
            output: Arc::new(Mutex::new(Output::Gadget {
                keyboard: "/dev/hidg0".into(),
                mouse: "/dev/hidg1".into(),
                shape: Shape::default(),
            })),
            adapter_info: Mutex::new(None),
            late: Mutex::new(None),
            playback: std::sync::atomic::AtomicU64::new(0),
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
    /// What plays keyboard and mouse for the source (`kvm.adapter`, D72): the
    /// board's own USB port, or a serial adapter on `serial_port`.
    pub adapter: Adapter,
    /// `kvm.serial_port`: empty = not chosen yet.
    pub serial_port: String,
    /// `kvm.serial_baud`: unset = the adapter's usual speed.
    pub serial_baud: u32,
    /// `kvm.usb_layout` and `kvm.split_clicks` (D246).
    pub shape: Shape,
    /// `kvm.media`: the gadget also has a virtual USB drive (D74).
    pub media: bool,
}

/// `kvm.mouse_mode` alone: read for each movement of the mouse. Relative by default (D240):
/// each source takes it, and many DVRs take only the clicks of an absolute mouse.
fn mouse_mode(app: &App) -> MouseMode {
    app.db.setting("kvm.mouse_mode").ok().flatten().as_deref().and_then(MouseMode::parse).unwrap_or(MouseMode::Relative)
}

impl KvmSettings {
    pub fn load(app: &App) -> Self {
        let bus_powered = app.db.setting("kvm.usb_power").ok().flatten().as_deref() == Some("bus");
        let adapter = app.db.setting("kvm.adapter").ok().flatten().as_deref().and_then(Adapter::parse).unwrap_or_default();
        Self {
            enabled: app.setting_bool("kvm.enabled", false),
            mode: mouse_mode(app),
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
            adapter,
            shape: Shape {
                computer: app.db.setting("kvm.usb_layout").ok().flatten().as_deref() == Some("computer"),
                split: app.setting_bool("kvm.split_clicks", false),
                relative: mouse_mode(app) == MouseMode::Relative,
            },
            media: app.setting_bool("kvm.media", false),
            serial_port: app.db.setting("kvm.serial_port").ok().flatten().filter(|p| adapter::valid_port(p)).unwrap_or_default(),
            serial_baud: Some(app.setting_u32("kvm.serial_baud", 0))
                .filter(|b| adapter::BAUDS.contains(b))
                .unwrap_or(adapter.default_baud()),
        }
    }

    /// Where reports go with these settings.
    pub fn output(&self, app: &App) -> Output {
        if self.adapter.is_serial() {
            Output::Serial { adapter: self.adapter, port: self.serial_port.clone().into(), baud: self.serial_baud, shape: self.shape }
        } else {
            Output::Gadget {
                keyboard: app.cfg.kvm.keyboard_dev.clone().into(),
                mouse: app.cfg.kvm.mouse_dev.clone().into(),
                shape: self.shape,
            }
        }
    }
}

/// UDC state of the gadget: `configured` once the host has enumerated us.
pub fn usb_state() -> Option<String> {
    usb_state_in(std::path::Path::new("/sys/class/udc"))
}

/// The first controller's state under `udc_dir` (a temporary tree in tests).
pub fn usb_state_in(udc_dir: &std::path::Path) -> Option<String> {
    let dir = std::fs::read_dir(udc_dir).ok()?;
    let e = dir.flatten().next()?;
    std::fs::read_to_string(e.path().join("state")).ok().map(|s| s.trim().to_string())
}

impl Kvm {
    fn sender(&self, app: &App) -> Option<Sender<Report>> {
        let mut g = self.tx.lock().unwrap();
        if g.is_none() {
            let (tx, rx) = channel();
            self.refresh_output(app);
            let (out, err) = (self.output.clone(), self.last_error.clone());
            let percent = self.percent.clone();
            std::thread::Builder::new().name("tapkvm-kvm".into()).spawn(move || writer(out, rx, err, percent)).ok()?;
            *g = Some(tx);
        }
        g.clone()
    }

    /// Point the writer at what the settings say now (another adapter, port
    /// or speed). Cheap; called at start, every few seconds and on changes.
    pub fn refresh_output(&self, app: &App) {
        let want = KvmSettings::load(app).output(app);
        let mut cur = self.output.lock().unwrap();
        if *cur != want {
            *cur = want;
            *self.pico.lock().unwrap() = None;
            self.answered.store(false, Ordering::Relaxed);
            *self.late.lock().unwrap() = None;
            *self.adapter_info.lock().unwrap() = None;
            *self.last_error.lock().unwrap() = None;
        }
    }

    /// Ask the serial adapter whether it is there. Blocks for up to a few
    /// seconds: call it from a blocking task.
    pub fn probe(&self, app: &App) -> ProbeResult {
        self.probe_with(app, false)
    }

    /// `sure`: ask a silent adapter a second time. The question that TapKVM asks by itself does
    /// that only after an earlier answer: with one-way wiring it would only hold up the keys.
    fn probe_with(&self, app: &App, sure: bool) -> ProbeResult {
        self.refresh_output(app);
        let asked = self.output.lock().unwrap().clone();
        let mut late = None;
        let mut question = || {
            let (tx, rx) = channel();
            match self.sender(app) {
                Some(s) if s.send(Report::Probe(tx)).is_ok() => rx.recv_timeout(Duration::from_secs(3)).unwrap_or_else(|_| {
                    late = Some(rx);
                    Err(NoAnswer::Busy)
                }),
                _ => Err(NoAnswer::Fault("the keyboard/mouse writer is not running".into())),
            }
        };
        let mut res = question();
        if matches!(res, Err(NoAnswer::Silent(_))) && (sure || self.answered.load(Ordering::Relaxed)) {
            res = question(); // one lost byte is no silence
        }
        match &res {
            Ok(_) => self.answered.store(true, Ordering::Relaxed),
            Err(NoAnswer::Silent(_)) if self.answered.load(Ordering::Relaxed) => res = Err(NoAnswer::Fault(NOW_SILENT.into())),
            _ => {}
        }
        if res.is_err() {
            *self.pico.lock().unwrap() = None; // the next one that answers can be another Pico
        } else if matches!(asked, Output::Serial { adapter: Adapter::Bridge, .. }) && self.pico.lock().unwrap().is_none() {
            let programs = self.ask_firmware(app, Job::Check, None).ok();
            *self.pico.lock().unwrap() = Some(programs);
        }
        // Another port was chosen in the meantime: this says nothing about it.
        let now = self.output.lock().unwrap();
        if *now == asked {
            *self.late.lock().unwrap() = late;
            *self.adapter_info.lock().unwrap() = Some(res.clone());
        }
        res
    }

    /// The test that a person starts: [`Self::probe`], and without a good answer also the other
    /// kinds of adapter and speeds. Blocks for some seconds.
    pub fn test(&self, app: &App) -> serde_json::Value {
        let r = self.probe_with(app, true);
        let mut out = self.adapter_info();
        if matches!(r, Err(NoAnswer::Silent(_) | NoAnswer::Fault(_))) && self.controller().is_none() {
            let (tx, rx) = channel();
            let found = self
                .sender(app)
                .filter(|s| s.send(Report::Find(tx)).is_ok())
                .and_then(|_| rx.recv_timeout(Duration::from_secs(10)).ok()?);
            if let Some((kind, baud)) = found {
                out = serde_json::json!({
                    "ok": false, "found": { "adapter": kind.as_str(), "baud": baud },
                    "error": format!("A {} answers here at {baud} baud. Select this adapter and speed, and save.", kind.label()),
                });
            }
        }
        out
    }

    /// Store another line speed in a CH9329 module. Blocks for some seconds.
    pub fn set_speed(&self, app: &App, baud: u32) -> Result<SpeedChange, String> {
        self.refresh_output(app);
        let (tx, rx) = channel();
        match self.sender(app) {
            Some(s) if s.send(Report::Speed(baud, tx)).is_ok() => {
                rx.recv_timeout(Duration::from_secs(10)).map_err(|_| NoAnswer::Busy.text().to_string())?
            }
            _ => Err("the keyboard/mouse writer is not running".into()),
        }
    }

    /// Speak with a Pico about its firmware (D248). Refused while somebody has control, and nobody
    /// gets control before it ends. Blocks for up to a minute or two.
    pub fn firmware(&self, app: &App, job: Job, image: Image) -> Result<Programs, String> {
        let s = KvmSettings::load(app);
        if s.adapter != Adapter::Bridge {
            return Err("Only the TapKVM HID bridge on a Pico has firmware that TapKVM can update. Select it and save first.".into());
        }
        if !s.enabled || s.serial_port.is_empty() {
            return Err("Turn remote keyboard and mouse on, select the serial port, and save first.".into());
        }
        {
            let g = self.inner.lock().unwrap();
            if let Some(c) = &g.controller {
                return Err(format!("{} has control now. Release control first.", c.user));
            }
            let mut now = self.firmware.lock().unwrap();
            if now.is_some() {
                return Err(FIRMWARE_BUSY.into());
            }
            *now = Some(job);
        }
        self.percent.store(0, Ordering::Relaxed);
        self.broadcast(app);
        self.refresh_output(app);
        let r = self.ask_firmware(app, job, image);
        if job != Job::Bootsel {
            *self.pico.lock().unwrap() = r.as_ref().ok().cloned().map(Some);
        }
        *self.firmware.lock().unwrap() = None;
        self.broadcast(app);
        r
    }

    fn ask_firmware(&self, app: &App, job: Job, image: Image) -> Result<Programs, String> {
        let (tx, rx) = channel();
        match self.sender(app) {
            Some(w) if w.send(Report::Firmware(job, image, tx)).is_ok() => {
                // The writer always answers: each step of the conversation has its own limit.
                rx.recv().unwrap_or_else(|_| Err("the keyboard/mouse writer stopped".into()))
            }
            _ => Err("the keyboard/mouse writer is not running".into()),
        }
    }

    /// For the admin page: the packaged firmware, the one on the Pico, and how far an update is.
    pub fn firmware_json(&self) -> serde_json::Value {
        let pico = self.pico.lock().unwrap().clone();
        let known = pico.is_some();
        let on = pico.flatten().map(|p| firmware_answer(Job::Check, &p));
        let job = *self.firmware.lock().unwrap();
        let percent = matches!(job, Some(Job::Update | Job::Newest)).then(|| self.percent.load(Ordering::Relaxed));
        serde_json::json!({ "packaged": firmware::packaged(), "busy": job.is_some(), "percent": percent, "asked": known, "pico": on })
    }

    /// The last probe result. "Busy" gives way to the answer when it arrives.
    fn probed(&self) -> Option<ProbeResult> {
        let mut late = self.late.lock().unwrap();
        let mut info = self.adapter_info.lock().unwrap();
        if let Some(Ok(answer)) = late.as_ref().map(|rx| rx.try_recv()) {
            *late = None;
            *info = Some(answer);
        }
        info.clone()
    }

    /// The last probe result for the admin page and the command line.
    pub fn adapter_info(&self) -> serde_json::Value {
        match self.probed() {
            None => serde_json::Value::Null,
            Some(Ok((what, usb))) => serde_json::json!({ "ok": true, "description": what, "usb_connected": usb }),
            Some(Err(NoAnswer::Silent(note))) => serde_json::json!({ "ok": false, "silent": true, "note": note }),
            Some(Err(e @ NoAnswer::Busy)) => serde_json::json!({ "ok": false, "busy": true, "error": e.text() }),
            Some(Err(NoAnswer::Fault(e))) => serde_json::json!({ "ok": false, "error": e }),
        }
    }

    /// Queue a report. Unbounded and ordered: the writer drops reports itself
    /// while the host is not reading, so this never grows without limit for long.
    fn send(&self, app: &App, r: Report) {
        if self.firmware.lock().unwrap().is_some() {
            return; // nothing for the source may come after the update
        }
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
        if self.firmware.lock().unwrap().is_some() {
            return (false, Some(FIRMWARE_BUSY.into()));
        }
        if s.adapter.is_serial() {
            if s.serial_port.is_empty() {
                return (false, Some(format!("choose the serial port of the {} (Settings → Remote control)", s.adapter.label())));
            }
            if !std::path::Path::new(&s.serial_port).exists() {
                return (false, Some(format!("keyboard/mouse adapter not found on {} (unplugged?)", s.serial_port)));
            }
            return (true, self.adapter_note());
        }
        if !std::path::Path::new(&app.cfg.kvm.keyboard_dev).exists() || !std::path::Path::new(&app.cfg.kvm.mouse_dev).exists() {
            return (false, Some(NO_GADGET.into()));
        }
        let note = match usb_state().as_deref() {
            Some("configured") | None => self.last_error.lock().unwrap().clone(),
            Some(s) => Some(usb_note(s)),
        };
        (true, note)
    }

    /// What there is to say about a serial adapter whose port is there.
    fn adapter_note(&self) -> Option<String> {
        self.last_error.lock().unwrap().clone().or_else(|| match self.probed() {
            Some(Ok((_, false))) => {
                Some("the adapter answers, but the HDMI source has not recognised it (USB cable from the adapter to the source?)".into())
            }
            Some(Err(NoAnswer::Silent(_))) => Some(NOT_CONFIRMED.into()),
            Some(Err(e)) => Some(e.text().to_string()),
            _ => None,
        })
    }

    /// The only thing to say is that the adapter gave no answer: a plain note.
    /// A failed write or a missing port comes first and is a fault.
    pub fn unconfirmed(&self, app: &App) -> bool {
        let port = KvmSettings::load(app).serial_port;
        (port.is_empty() || std::path::Path::new(&port).exists())
            && self.last_error.lock().unwrap().is_none()
            && matches!(self.probed(), Some(Err(NoAnswer::Silent(_))))
    }

    /// What to do when [`Self::availability`] has a note about the USB link or the adapter.
    pub fn help(&self, app: &App) -> Option<&'static str> {
        let s = KvmSettings::load(app);
        if !s.enabled {
            return None;
        }
        if s.adapter.is_serial() {
            return self.unconfirmed(app).then_some(ANSWER_WIRE);
        }
        if !std::path::Path::new(&app.cfg.kvm.keyboard_dev).exists() || !std::path::Path::new(&app.cfg.kvm.mouse_dev).exists() {
            return Some(NO_GADGET_HELP);
        }
        usb_help(usb_state()?.as_str())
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
            macros: typing::macros_of(&app.db).into_iter().map(|m| m.name).collect(),
        }
    }

    pub fn controller(&self) -> Option<Controller> {
        self.inner.lock().unwrap().controller.clone()
    }

    /// Take control (admins only: checked by the caller). Returns the
    /// previous controller's user name on a take-over.
    pub fn take(&self, app: &App, viewer: u64, user: &str, ip: &str) -> Result<Option<String>, String> {
        let (ok, note) = self.availability(app);
        if !ok {
            return Err(note.unwrap_or_default());
        }
        let prev = {
            let mut g = self.inner.lock().unwrap();
            if self.firmware.lock().unwrap().is_some() {
                return Err(FIRMWARE_BUSY.into()); // it started after the look above
            }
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
        self.next_playback(); // stops a text or macro that is still being typed
        self.all_up(app);
        crate::api::audit(app, &c.user, &c.ip, "kvm.release", why, "ok");
        info!("remote keyboard/mouse released by {} ({why}) after {}s", c.user, c.since.elapsed().as_secs());
        self.broadcast(app);
        true
    }

    /// Start a new text/macro playback (stopping any other); returns its number.
    pub fn next_playback(&self) -> u64 {
        self.playback.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    }

    /// The playback that may run now.
    pub fn playback(&self) -> u64 {
        self.playback.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Does this viewer hold control? (Counts as activity.)
    pub fn controls(&self, viewer: u64) -> bool {
        self.is_controller(viewer)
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
        let (pos, media) = {
            let mut g = self.inner.lock().unwrap();
            g.keyboard.release_all();
            g.buttons = 0;
            (g.abs_pos, std::mem::take(&mut g.media))
        };
        self.send(app, Report::Keyboard([0; 8]));
        if media != 0 {
            self.send(app, Report::Media(0));
        }
        let m = match mouse_mode(app) {
            MouseMode::Absolute => abs_report(pos.0, pos.1, 0, 0).to_vec(),
            MouseMode::Relative => rel_report(0, 0, 0, 0).to_vec(),
        };
        self.send(app, Report::Mouse(m));
    }

    pub fn key(&self, app: &App, viewer: u64, code: &str, down: bool) {
        if !self.is_controller(viewer) {
            return;
        }
        if let Some(usage) = media_usage(code) {
            let usage = if down { usage } else { 0 };
            if std::mem::replace(&mut self.inner.lock().unwrap().media, usage) != usage {
                self.send(app, Report::Media(usage));
            }
            return;
        }
        let r = self.inner.lock().unwrap().keyboard.key(code, down);
        if let Some(r) = r {
            self.send(app, Report::Keyboard(r));
        }
    }

    /// A key step of text/macro playback `playback`. `false` = it may not run any
    /// more. Checked under the same lock as the keys, so that a playback that was
    /// just stopped cannot leave a key down.
    pub fn play_key(&self, app: &App, viewer: u64, playback: u64, code: &str, down: bool) -> bool {
        let mut g = self.inner.lock().unwrap();
        if self.playback() != playback || !g.controller.as_ref().is_some_and(|c| c.viewer == viewer) {
            return false;
        }
        g.last_input = Instant::now();
        if let Some(r) = g.keyboard.key(code, down) {
            self.send(app, Report::Keyboard(r));
        }
        true
    }

    /// Release the keys that are down, if there are any.
    pub fn held_keys_up(&self, app: &App, viewer: u64) {
        let held = {
            let g = self.inner.lock().unwrap();
            g.keyboard.any_down() || g.media != 0
        };
        if held {
            self.keys_up(app, viewer);
        }
    }

    pub fn pointer(&self, app: &App, viewer: u64, x: f32, y: f32, buttons: u8, wheel: i8) {
        if !self.is_controller(viewer) || !x.is_finite() || !y.is_finite() {
            return;
        }
        let mode = mouse_mode(app);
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
        let mode = mouse_mode(app);
        let screen = app.hub.video_config().map(|v| (v.width as f64, v.height as f64)).unwrap_or((1920.0, 1080.0));
        let seen = app.hub.picture_of(viewer);
        let mut inner = self.inner.lock().unwrap();
        let (dx, dy) = inner.moved.of(screen, seen, dx, dy);
        let reports = inner.move_reports(mode, screen, dx, dy, buttons, wheel);
        drop(inner);
        for r in reports {
            self.send(app, <[u8; 4]>::try_from(&r[..]).map_or_else(|_| Report::Mouse(r), Report::Moved));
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
    /// Keep-awake (D77): the smallest mouse movement and back, so the source
    /// doesn't blank its screen or lock. Only while nobody is controlling:
    /// it must never interfere with a person. Returns whether it moved.
    pub fn jiggle(&self, app: &App) -> bool {
        let pos = {
            let g = self.inner.lock().unwrap();
            if g.controller.is_some() {
                return false;
            }
            g.abs_pos
        };
        let (there, back) = match mouse_mode(app) {
            // One count right, one count left: the pointer ends where it was.
            MouseMode::Relative => (rel_report(0, 1, 0, 0).to_vec(), rel_report(0, -1, 0, 0).to_vec()),
            // A thousandth of the screen width and back to the last known position.
            MouseMode::Absolute => {
                let x = if pos.0 > 0.5 { pos.0 - 0.001 } else { pos.0 + 0.001 };
                (abs_report(x, pos.1, 0, 0).to_vec(), abs_report(pos.0, pos.1, 0, 0).to_vec())
            }
        };
        self.send(app, Report::Mouse(there));
        self.send(app, Report::Mouse(back));
        true
    }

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
    app.kvm.refresh_output(app);
    let s = KvmSettings::load(app);
    if !app.netd.enabled() {
        // A serial adapter needs the helper only to hand over the port's
        // device node; it may be usable already.
        return if s.adapter.is_serial() {
            Ok(serde_json::Value::Null)
        } else {
            Err("the system helper (tapkvm-netd) is not running, so the USB gadget cannot be set up".into())
        };
    }
    let r = app
        .netd
        .request(&crate::netctl::NetdRequest::HidGadget {
            // With an external adapter the board's own gadget is removed.
            enable: s.enabled && s.adapter == Adapter::Gadget,
            media: s.media,
            mouse: s.mode.as_str().into(),
            speed: s.usb_speed,
            bus_powered: s.bus_powered,
            max_ma: s.usb_ma,
            computer: s.shape.computer,
        })
        .await
        .map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_default());
    }
    if s.enabled && s.adapter.is_serial() && !s.serial_port.is_empty() {
        // The server runs unprivileged: the helper gives it this one port.
        let g =
            app.netd.request(&crate::netctl::NetdRequest::SerialGrant { port: s.serial_port.clone() }).await.map_err(|e| e.to_string())?;
        if !g.ok {
            return Err(g.error.unwrap_or_default());
        }
    }
    Ok(r.data)
}

/// Virtual media (D74): insert the image called `image` from the media
/// folder, or eject (`None`). The root helper checks the name again.
pub async fn media_set(app: &App, image: Option<String>, cdrom: bool, read_only: bool) -> Result<(), String> {
    let s = KvmSettings::load(app);
    if !s.media {
        return Err("virtual media is turned off (Settings → Remote control)".into());
    }
    if !app.netd.enabled() {
        return Err("the system helper (tapkvm-netd) is not running".into());
    }
    let r = app.netd.request(&crate::netctl::NetdRequest::MediaSet { image, cdrom, read_only }).await.map_err(|e| e.to_string())?;
    if r.ok { Ok(()) } else { Err(r.error.unwrap_or_default()) }
}

/// Virtual media as the admin page and the command line show it.
pub fn media_json(app: &App) -> serde_json::Value {
    let s = KvmSettings::load(app);
    let dir = media::dir(&app.cfg);
    let gadget = std::path::Path::new(crate::netd_kvm::GADGET_ROOT).join(crate::netd_kvm::GADGET);
    let (drive, inserted) = media::status(&gadget);
    let note = if !s.media {
        Some("virtual media is turned off (Settings → Remote control)")
    } else if s.adapter.is_serial() {
        Some("virtual media needs this board's own USB device port. An external keyboard/mouse adapter cannot do it")
    } else if !s.enabled {
        Some("remote keyboard/mouse is off: the virtual drive is part of the same USB device")
    } else if !drive {
        Some("the USB device has no drive (no USB device port on this board, or the system helper is not running)")
    } else {
        None
    };
    serde_json::json!({
        "enabled": s.media, "available": note.is_none(), "note": note, "inserted": inserted,
        "images": media::list(&dir), "free_bytes": media::free_bytes(&dir), "dir": dir.display().to_string(),
        "cdrom_max_bytes": media::CDROM_MAX,
    })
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
    let mut jiggled = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        app.kvm.tick(&app);
        let every = app.setting_u32("kvm.jiggle_secs", 0);
        if every > 0 && jiggled.elapsed() >= Duration::from_secs(every as u64) && app.kvm.availability(&app).0 {
            app.kvm.jiggle(&app);
            jiggled = Instant::now();
        }
        app.kvm.refresh_output(&app);
        // Serial adapter: ask it now and then whether it is there, but never
        // while somebody is controlling (a silent adapter costs 0.4 s).
        let s = KvmSettings::load(&app);
        let there = std::path::Path::new(&s.serial_port).exists();
        if s.adapter.is_serial() && !there {
            // Unplugged: what the adapter said before is no longer true.
            *app.kvm.late.lock().unwrap() = None;
            *app.kvm.pico.lock().unwrap() = None;
            *app.kvm.adapter_info.lock().unwrap() = None;
        }
        if s.enabled && s.adapter.is_serial() && there && app.kvm.controller().is_none() {
            let a2 = app.clone();
            let res = tokio::task::spawn_blocking(move || a2.kvm.probe(&a2)).await;
            // Re-plugged adapters come back owned by root: ask the helper again.
            if matches!(&res, Ok(Err(e)) if e.text().contains("ermission denied")) {
                let _ = apply_gadget(&app).await;
            }
        }
        let a = app.kvm.availability(&app);
        if last.as_ref() != Some(&a) {
            if last.is_some() {
                app.kvm.broadcast(&app);
            }
            last = Some(a);
        }
    }
}

/// Run a [`Job`] to its end and write the audit entry, also when the browser that asked goes away.
pub async fn firmware_job(app: &Arc<App>, job: Job, user: &str, ip: &str) -> Result<serde_json::Value, String> {
    let (app, user, ip) = (app.clone(), user.to_string(), ip.to_string());
    if job == Job::Newest {
        return tokio::spawn(async move { firmware_newest(&app, &user, &ip).await }).await.unwrap_or_else(|e| Err(e.to_string()));
    }
    tokio::task::spawn_blocking(move || firmware_job_now(&app, job, &user, &ip)).await.unwrap_or_else(|e| Err(e.to_string()))
}

/// Download the firmware of the newest release at GitHub for the Pico that is there, check it, and
/// install it (D275). The Pico says first which board it is, so nobody selects a file.
pub async fn firmware_newest(app: &App, user: &str, ip: &str) -> Result<serde_json::Value, String> {
    let repo = crate::api::github_repo(app);
    let work = app.cfg.server.data_dir.join(format!(".firmware-{:016x}", rand::random::<u64>()));
    let r =
        firmware_from(app, user, ip, async |board: &str| firmware_github::fetch(&repo, board, &work).await.map_err(|e| format!("{e:#}")))
            .await;
    let _ = std::fs::remove_dir_all(&work);
    r
}

/// [`firmware_newest`] with the download as a part that a test can give.
pub(crate) async fn firmware_from(
    app: &App,
    user: &str,
    ip: &str,
    fetch: impl AsyncFnOnce(&str) -> Result<firmware_github::Ready, String>,
) -> Result<serde_json::Value, String> {
    let mut target = "the newest at GitHub".to_string();
    let r = async {
        let here = tokio::task::block_in_place(|| app.kvm.firmware(app, Job::Check, None))?;
        let ready = fetch(here.board).await?;
        target = format!("{} from GitHub", ready.version);
        tokio::task::block_in_place(|| app.kvm.firmware(app, Job::Newest, Some(ready.image.into())))
    }
    .await;
    crate::api::audit(app, user, ip, "kvm.firmware_update", &target, r.as_ref().err().map_or("ok", String::as_str));
    match &r {
        Ok(p) => tracing::info!("firmware {target} is on the {} now", p.board),
        Err(e) => warn!("firmware of the Pico, {target}: {e}"),
    }
    r.map(|p| firmware_answer(Job::Newest, &p))
}

/// The same for a thread that may wait.
pub fn firmware_job_now(app: &App, job: Job, user: &str, ip: &str) -> Result<serde_json::Value, String> {
    let r = app.kvm.firmware(app, job, None);
    let entry = match job {
        // The newest one has its own way: `firmware_newest`.
        Job::Check | Job::Newest => None,
        Job::Update => Some(("kvm.firmware_update", firmware::packaged())),
        Job::Bootsel => Some(("kvm.firmware_bootsel", String::new())),
    };
    if let Some((what, target)) = entry {
        crate::api::audit(app, user, ip, what, &target, r.as_ref().err().map_or("ok", String::as_str));
    }
    r.map(|p| firmware_answer(job, &p))
}

fn firmware_answer(job: Job, p: &Programs) -> serde_json::Value {
    let packaged = firmware::packaged();
    let version = p.version.as_deref();
    let key = crate::update::version_key;
    // A Pico can have firmware of a newer release: then there is nothing to update here.
    let current = version.is_some_and(|v| key(v) >= key(&packaged));
    let note = match (job, version) {
        (Job::Bootsel, _) => format!("The USB drive of the {} opens on this board now.", p.board),
        (Job::Update | Job::Newest, _) => format!("The {} now runs firmware {}.", p.board, version.unwrap_or(&packaged)),
        (Job::Check, Some(v)) if v == packaged => format!("The {} has firmware {v}. This is the newest one that TapKVM has.", p.board),
        (Job::Check, Some(v)) if current => format!("The {} has firmware {v}. This is newer than the {packaged} that TapKVM has.", p.board),
        (Job::Check, Some(v)) => format!("The {} has firmware {v}. TapKVM has {packaged}.", p.board),
        (Job::Check, None) => format!("The {} has no firmware that it can run. Update it.", p.board),
    };
    serde_json::json!({ "board": p.board, "version": version, "packaged": packaged, "current": current, "note": note })
}

/// The state for a connection without the remote-control permission.
pub fn not_allowed(app: &App) -> Control {
    Control::KvmState {
        available: false,
        note: Some("you do not have the remote-control permission".into()),
        controller: None,
        you: false,
        mode: mouse_mode(app).as_str().into(),
        macros: vec![],
    }
}

/// Handle one `kvm_*` message from a stream connection. Returns a reply for
/// this connection (state or refusal), if any.
/// `allowed`: the connection's user holds `kvm.control` (D49), re-checked by
/// stream.rs every 5 s.
pub fn handle(app: &Arc<App>, viewer: u64, user: &str, allowed: bool, ip: &str, msg: &Control) -> Option<Control> {
    let kvm = &app.kvm;
    if !allowed {
        return matches!(msg, Control::KvmTake).then(|| not_allowed(app));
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
        Control::KvmText { text } => Some(typing::type_text(app, viewer, text)),
        Control::KvmMacro { name } => Some(typing::run_macro(app, viewer, user, ip, name)),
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

/// The state of the USB link in a few words: every client shows it beside its
/// buttons, also on a phone. What to do about it is in [`usb_help`].
pub fn usb_note(state: &str) -> String {
    match state {
        "not attached" => "USB not connected to the source".into(),
        "suspended" => "The source's USB port is asleep".into(),
        s => format!("USB is starting ({s})"),
    }
}

/// What to do about the USB state, for the admin page and the command line.
/// "not attached" with the cable in place is usually a source that switched
/// its port off after the device dropped off the bus (a reboot or an update
/// of this device); only a replug or a restart of the source brings it back.
pub fn usb_help(state: &str) -> Option<&'static str> {
    match state {
        "not attached" => Some(
            "Connect the USB cable from the source to the data port of this device (USB, not PWR), and turn on the source. \
             If it is connected, unplug and replug it, or restart the source.",
        ),
        "suspended" => Some("The port wakes when the source does."),
        _ => None,
    }
}

/// Stands beside the buttons of a phone, so it is short.
const FIRMWARE_BUSY: &str = "TapKVM works on the firmware of the keyboard/mouse adapter now. Wait until it is done";
/// Keys can still arrive, so control stays available.
const NOW_SILENT: &str = "The keyboard/mouse adapter gave answers before, and is silent now. Keys can still work. Check its power, its USB cable and the wire from its TX pin to the RX pin of this board";
const NOT_CONFIRMED: &str = "Keyboard/mouse adapter not confirmed";
/// Safe for every adapter: the TX of a 5 V one must never go directly to the board.
const ANSWER_WIRE: &str = "If the keys do not arrive, check the port, the speed and two wires: board TX to adapter RX, and GND to GND. \
     TapKVM can confirm the adapter only with a third wire, from adapter TX to board RX. The board takes only 3.3 V there. \
     An adapter with 5 V signals, such as an Arduino Micro, needs a logic level converter in that wire (docs/WIRING.md).";

/// For the page and the command line, when the chosen port is the USB port of
/// the adapter itself. Only the bridge firmware runs on such boards.
pub fn port_warning(s: &KvmSettings, board_usb: &[String], ports: &[String]) -> Option<String> {
    if s.adapter != Adapter::Bridge || !board_usb.contains(&s.serial_port) {
        return None;
    }
    let pins = ports.iter().find(|p| **p == crate::board::current().serial.uart).or_else(|| ports.iter().find(|p| *p == "/dev/serial0"));
    let header = pins.map_or_else(|| "Select the serial port of the pins".to_string(), |p| format!("Select {p}"));
    Some(format!(
        "{} is the USB port of an Arduino or a similar board. The bridge sketch reads keys from its RX pin and not from this port. {header}.",
        s.serial_port
    ))
}

/// Which adapter fits this board, for the page, the command line and the installer.
pub fn adapter_advice(b: &crate::board::Board) -> String {
    match (b.serial.uart.is_empty(), b.serial.level.as_str()) {
        (false, "") => {
            "Best for this board: a Raspberry Pi Pico or Pico 2. Its signals are 3.3 V, the same as the serial pins of the board, \
             so three wires connect it directly. An Arduino Micro has 5 V signals: put a logic level converter in the wire from its TX."
                .into()
        }
        (false, level) => format!(
            "The serial pins of this board are {level}. Put a logic level converter in each signal wire, \
             for a Raspberry Pi Pico or Pico 2 (3.3 V) and for an Arduino Micro (5 V)."
        ),
        (true, _) => "The voltage of the serial pins or of the USB-serial cable decides. For 3.3 V: a Raspberry Pi Pico or Pico 2. \
             For 5 V: an Arduino Micro. With a logic level converter, you can use either one."
            .into(),
    }
}

const NO_GADGET: &str = "USB keyboard/mouse not set up on this device";
const NO_GADGET_HELP: &str = "It needs a USB device-mode port (the data port of a Pi Zero or the OTG port of another board). \
     Without one, use an external adapter (Settings → Remote control, docs/HARDWARE.md).";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_state_comes_from_the_controller_found() {
        let d = crate::testtmp::dir("usb-state");
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(usb_state_in(&d), None, "no folder");
        std::fs::create_dir_all(d.join("20980000.usb")).unwrap();
        assert_eq!(usb_state_in(&d), None, "no state file");
        std::fs::write(d.join("20980000.usb/state"), "configured\n").unwrap();
        assert_eq!(usb_state_in(&d).as_deref(), Some("configured"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// D142: "not attached" says what to do, not just the kernel's word.
    #[test]
    fn usb_states_say_what_to_do() {
        let n = usb_help("not attached").unwrap();
        assert!(n.contains("data port of this device (USB, not PWR)") && n.contains("replug"), "{n}");
        assert!(usb_note("suspended").contains("asleep"));
        assert!(usb_note("addressed").contains("(addressed)"));
    }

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
        assert_eq!((usage("F13"), usage("F24"), usage("F25")), (Some(0x68), Some(0x73), None));
        assert_eq!((usage("IntlRo"), usage("IntlYen"), usage("Lang1")), (Some(0x87), Some(0x89), Some(0x90)));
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
        assert_eq!(abs_report(2.0, -1.0, 0xff, -1), [31, 0xff, 0x7f, 0, 0, 0xff], "clamped; only 5 buttons");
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
            media: 0,
            controller: None,
            keyboard: Keyboard::default(),
            buttons: 0,
            rel: RelMouse::new(8, 1.0),
            abs_pos: (0.5, 0.5),
            moved: MainPixels::default(),
            last_input: Instant::now(),
        }
    }
    const SCREEN: (f64, f64) = (1920.0, 1080.0);

    /// Direct movement (pointer lock): passed on as-is in relative mode,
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

#[cfg(test)]
mod helper_tests {
    use super::*;
    use crate::tests::{FakeNetd, test_app_netd};
    use serde_json::json;

    /// An app with the HID gadget standing in as plain files (in `dir`).
    fn gadget_app(name: &str) -> (Arc<App>, PathBuf) {
        let dir = crate::testtmp::dir(&format!("kvmh-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = crate::config::Config::default();
        cfg.network.netd_socket.clear();
        cfg.server.data_dir = dir.clone();
        cfg.kvm.keyboard_dev = dir.join("hidg0").to_string_lossy().into_owned();
        cfg.kvm.mouse_dev = dir.join("hidg1").to_string_lossy().into_owned();
        std::fs::write(&cfg.kvm.keyboard_dev, b"").unwrap();
        std::fs::write(&cfg.kvm.mouse_dev, b"").unwrap();
        let (app, _rx) = crate::tests::test_app_with(cfg);
        app.db.set_setting("kvm.enabled", "1").unwrap();
        (app, dir)
    }

    fn len(p: PathBuf) -> usize {
        std::fs::read(p).map(|b| b.len()).unwrap_or(0)
    }

    /// The gadget and the serial adapter's port go through the root helper;
    /// its refusals come back as they are.
    #[tokio::test]
    async fn gadget_setup_through_the_root_helper() {
        let (app, _dir) = gadget_app("nonetd");
        assert!(apply_gadget(&app).await.unwrap_err().contains("not running"), "the board's own port needs the helper");
        app.db.set_setting("kvm.adapter", "ch9329").unwrap();
        assert_eq!(apply_gadget(&app).await, Ok(serde_json::Value::Null), "a serial adapter may work without it");

        let ok = FakeNetd::start("kvm-gadget", |_| crate::netctl::NetdResponse::ok(json!({ "udc": "fe980000.usb" })));
        let (app, _rx, _dir) = test_app_netd("kvm-gadget", &ok);
        app.db.set_setting("kvm.enabled", "1").unwrap();
        app.db.set_setting("kvm.mouse_mode", "relative").unwrap();
        app.db.set_setting("kvm.usb_power", "bus").unwrap();
        assert_eq!(apply_gadget(&app).await.unwrap()["udc"], "fe980000.usb");
        let r = ok.sent("hid_gadget").remove(0);
        assert_eq!((r["enable"].as_bool(), r["mouse"].as_str(), r["bus_powered"].as_bool()), (Some(true), Some("relative"), Some(true)));
        assert_eq!(r["max_ma"], 500);
        // An external adapter: the board's gadget goes, the adapter's port is granted.
        app.db.set_setting("kvm.adapter", "ch9329").unwrap();
        app.db.set_setting("kvm.serial_port", "/dev/ttyUSB5").unwrap();
        apply_gadget(&app).await.unwrap();
        assert_eq!(ok.sent("hid_gadget")[1]["enable"], false);
        assert_eq!(ok.sent("serial_grant")[0]["port"], "/dev/ttyUSB5");

        let no_grant = FakeNetd::start("kvm-nogrant", |r| match r["cmd"].as_str() {
            Some("serial_grant") => {
                crate::netctl::NetdResponse { ok: false, error: Some("not a serial port".into()), ..Default::default() }
            }
            _ => crate::netctl::NetdResponse::ok(serde_json::Value::Null),
        });
        let (app, _rx, _dir) = test_app_netd("kvm-nogrant", &no_grant);
        for (k, v) in [("kvm.enabled", "1"), ("kvm.adapter", "bridge"), ("kvm.serial_port", "/dev/ttyACM0")] {
            app.db.set_setting(k, v).unwrap();
        }
        assert_eq!(apply_gadget(&app).await.unwrap_err(), "not a serial port");

        let refusing = FakeNetd::start("kvm-refuse", |_| crate::netctl::NetdResponse {
            ok: false,
            error: Some("no UDC".into()),
            ..Default::default()
        });
        let (app, _rx, _dir) = test_app_netd("kvm-refuse", &refusing);
        assert_eq!(apply_gadget(&app).await.unwrap_err(), "no UDC");
    }

    /// Virtual media (D74): the switch, the helper, and the page's notes.
    #[tokio::test]
    async fn virtual_media_rules_and_notes() {
        let (app, _dir) = gadget_app("media");
        assert!(media_set(&app, None, false, true).await.unwrap_err().contains("turned off"));
        assert_eq!(media_json(&app)["note"], "virtual media is turned off (Settings → Remote control)");
        app.db.set_setting("kvm.media", "1").unwrap();
        assert!(media_set(&app, None, false, true).await.unwrap_err().contains("not running"));
        let j = media_json(&app);
        assert_eq!(j["available"], false, "{j}");
        assert!(j["images"].is_array() && j["dir"].as_str().unwrap().ends_with("media"));
        app.db.set_setting("kvm.enabled", "0").unwrap();
        assert!(media_json(&app)["note"].as_str().unwrap().contains("remote keyboard/mouse is off"));
        app.db.set_setting("kvm.adapter", "ch9329").unwrap();
        assert!(media_json(&app)["note"].as_str().unwrap().contains("external keyboard/mouse adapter"));

        let netd = FakeNetd::start("kvm-media", |r| {
            if r["image"] == "bad.iso" {
                crate::netctl::NetdResponse { ok: false, error: Some("no such image".into()), ..Default::default() }
            } else {
                crate::netctl::NetdResponse::ok(serde_json::Value::Null)
            }
        });
        let (app, _rx, _dir) = test_app_netd("kvm-media", &netd);
        app.db.set_setting("kvm.media", "1").unwrap();
        assert_eq!(media_set(&app, Some("debian.iso".into()), true, true).await, Ok(()));
        let r = netd.sent("media_set").remove(0);
        assert_eq!((r["image"].as_str(), r["cdrom"].as_bool(), r["read_only"].as_bool()), (Some("debian.iso"), Some(true), Some(true)));
        assert_eq!(media_set(&app, Some("bad.iso".into()), false, false).await.unwrap_err(), "no such image");
    }

    /// Stream messages: refused without the permission, every kind with it.
    #[tokio::test]
    async fn stream_messages() {
        let (app, dir) = gadget_app("handle");
        let refused = handle(&app, 1, "op", false, "10.0.0.1", &Control::KvmTake).unwrap();
        assert!(matches!(refused, Control::KvmState { available: false, note: Some(ref n), .. } if n.contains("permission")));
        assert!(handle(&app, 1, "op", false, "10.0.0.1", &Control::KvmKeysUp).is_none());
        // Releasing what one doesn't hold: the state, unchanged.
        assert!(matches!(handle(&app, 1, "admin", true, "10.0.0.1", &Control::KvmRelease), Some(Control::KvmState { you: false, .. })));
        assert!(handle(&app, 1, "admin", true, "10.0.0.1", &Control::KvmTake).is_none(), "the broadcast carries the new state");
        assert!(app.kvm.controls(1));
        let before = len(dir.join("hidg1"));
        assert!(handle(&app, 1, "admin", true, "10.0.0.1", &Control::KvmMove { dx: 10, dy: -4, buttons: 0, wheel: 0 }).is_none());
        assert!(handle(&app, 1, "admin", true, "10.0.0.1", &Control::KvmRehome).is_none());
        assert!(handle(&app, 1, "admin", true, "10.0.0.1", &Control::KvmKeysUp).is_none());
        assert!(handle(&app, 1, "admin", true, "10.0.0.1", &Control::Ping { t: 0 }).is_none(), "not a kvm message");
        crate::tests::eventually("mouse reports", 5, || len(dir.join("hidg1")) > before).await;
        assert!(handle(&app, 1, "admin", true, "10.0.0.1", &Control::KvmRelease).is_none());
        // Turned off: a take is refused with the reason.
        app.db.set_setting("kvm.enabled", "0").unwrap();
        let s = handle(&app, 1, "admin", true, "10.0.0.1", &Control::KvmTake).unwrap();
        assert!(matches!(s, Control::KvmState { available: false, note: Some(ref n), .. } if n.contains("turned off")));
    }

    /// The same movement of a hand gives the same mouse reports on both streams: positions
    /// are parts of the picture, and a direct movement counts pixels of the picture that the
    /// viewer sees.
    #[tokio::test]
    async fn the_mouse_goes_to_the_same_place_on_both_streams() {
        use crate::viewer_stream::StreamId;
        let size = |width, height| tapkvm_proto::VideoConfig { codec: "avc1".into(), width, height, fps: 30, bitrate_kbps: 2000, level: 0 };
        for mode in ["absolute", "relative"] {
            let mut results = vec![];
            for stream in [StreamId::Main, StreamId::Light] {
                let (app, dir) = gadget_app(&format!("two-{mode}-{stream:?}"));
                app.db.set_setting("kvm.mouse_mode", mode).unwrap();
                app.hub.set_video_config(Some(size(1920, 1080)));
                app.hub.set_light_config(size(1280, 720));
                let v = app.hub.register("admin".into(), None, "pc".into(), "test".into(), "10.0.0.1".into());
                app.hub.note_stream(v.id, stream);
                let say = |c: Control| {
                    let _ = handle(&app, v.id, "admin", true, "10.0.0.1", &c);
                };
                say(Control::KvmTake);
                for (x, y) in [(0.25, 0.5), (0.5, 0.25), (1.0, 1.0), (0.1, 0.9)] {
                    say(Control::KvmPointer { x, y, buttons: 0, wheel: 0 });
                }
                // 60 pixels of the main picture are 40 of the light one. In single steps too:
                // the parts of a pixel are not lost.
                let (big, small) = if stream == StreamId::Main { (60, vec![3; 20]) } else { (40, vec![1; 40]) };
                say(Control::KvmMove { dx: big, dy: -big, buttons: 0, wheel: 0 });
                for d in small {
                    say(Control::KvmMove { dx: d, dy: -d, buttons: 0, wheel: 0 });
                }
                say(Control::KvmMove { dx: 0, dy: 0, buttons: 1, wheel: 0 });
                let file = dir.join("hidg1");
                let click = |b: &[u8]| b.chunks_exact(if mode == "absolute" { 6 } else { 4 }).last().is_some_and(|c| c[0] == 1);
                crate::tests::eventually("the click", 5, || click(&std::fs::read(&file).unwrap())).await;
                let b = std::fs::read(&file).unwrap();
                results.push(if mode == "absolute" {
                    let last = b.as_chunks::<6>().0.iter().last().unwrap();
                    (i32::from(u16::from_le_bytes([last[1], last[2]])), i32::from(u16::from_le_bytes([last[3], last[4]])))
                } else {
                    b.as_chunks::<4>().0.iter().fold((0, 0), |a, c| (a.0 + i32::from(c[1] as i8), a.1 + i32::from(c[2] as i8)))
                });
            }
            let (main, light) = (results[0], results[1]);
            // In absolute mode a report has 32767 steps, 17 for each pixel.
            let near = if mode == "absolute" { 18 } else { 1 };
            assert!((main.0 - light.0).abs() <= near && (main.1 - light.1).abs() <= near, "{mode}: {main:?} {light:?}");
        }
    }

    /// Keep-awake moves only while nobody controls; idle control is released.
    #[tokio::test]
    async fn keep_awake_idle_release_and_probe() {
        let (app, dir) = gadget_app("jiggle");
        for mode in ["absolute", "relative"] {
            app.db.set_setting("kvm.mouse_mode", mode).unwrap();
            let before = len(dir.join("hidg1"));
            assert!(app.kvm.jiggle(&app), "{mode}");
            crate::tests::eventually("two mouse reports", 5, || len(dir.join("hidg1")) > before).await;
        }
        app.kvm.take(&app, 7, "admin", "10.0.0.1").unwrap();
        assert!(!app.kvm.jiggle(&app), "never while somebody controls");
        app.kvm.tick(&app);
        assert!(app.kvm.controls(7), "not idle yet");
        app.kvm.inner.lock().unwrap().last_input = Instant::now() - IDLE_RELEASE - Duration::from_secs(1);
        app.kvm.tick(&app);
        assert!(app.kvm.controller().is_none(), "released after 10 minutes without input");
        assert!(app.db.audit_list(0, None, "").unwrap().iter().any(|e| e.action == "kvm.release" && e.target == "idle for 10 min"));

        assert_eq!(app.kvm.adapter_info(), serde_json::Value::Null, "not asked yet");
        let r = tokio::task::spawn_blocking({
            let app = app.clone();
            move || app.kvm.probe(&app)
        })
        .await
        .unwrap();
        assert!(r.unwrap_err().text().contains("nothing to ask"));
        assert_eq!(app.kvm.adapter_info()["ok"], false);
        *app.kvm.adapter_info.lock().unwrap() = Some(Ok(("CH9329".into(), true)));
        assert_eq!(app.kvm.adapter_info(), json!({ "ok": true, "description": "CH9329", "usb_connected": true }));
        // Another adapter: what was learned about the old one is forgotten.
        app.db.set_setting("kvm.adapter", "ch9329").unwrap();
        app.kvm.refresh_output(&app);
        assert_eq!(app.kvm.adapter_info(), serde_json::Value::Null);
    }

    /// The adapter that fits the voltage of the board comes first. A 5 V signal never goes to
    /// a 3.3 V or a 1.8 V pin without a level converter, on any board.
    #[test]
    fn the_adapter_that_fits_the_board_is_suggested() {
        let at = |t: &str, w: &str| t.find(w).unwrap_or_else(|| panic!("{w}: {t}"));
        let pi3 = adapter_advice(crate::board::by_id("raspberrypi/pi-3").unwrap());
        assert!(
            at(&pi3, "Pico or Pico 2") < at(&pi3, "Arduino Micro") && at(&pi3, "Arduino Micro") < at(&pi3, "logic level converter"),
            "{pi3}"
        );
        // Pins at 1.8 V: no adapter connects directly.
        let mut low = crate::board::by_id("raspberrypi/pi-3").unwrap().clone();
        low.serial.level = "1.8 V".into();
        let t = adapter_advice(&low);
        assert!(at(&t, "1.8 V") < at(&t, "logic level converter") && !t.contains("directly"), "{t}");
        // A PC has no such pins: the voltage of the cable decides.
        let pc = adapter_advice(crate::board::by_id("generic/x86-64").unwrap());
        assert!(
            at(&pc, "3.3 V") < at(&pc, "Pico or Pico 2")
                && at(&pc, "Pico or Pico 2") < at(&pc, "5 V")
                && at(&pc, "5 V") < at(&pc, "Arduino Micro"),
            "{pc}"
        );
        for b in crate::board::all() {
            let t = adapter_advice(b);
            assert!(t.contains("logic level converter") && t.contains("Pico") && t.contains("Arduino Micro"), "{}: {t}", b.id);
            assert!(
                !t.contains(['\'', '"', '$', '`', '\\']) && t.len() < 420,
                "{}: it goes through a shell and stands on a phone: {t}",
                b.id
            );
            // Where the pins are 3.3 V, the words 5 V never stand without the converter.
            assert_eq!(t.contains("directly"), !b.serial.uart.is_empty() && b.serial.level.is_empty(), "{}: {t}", b.id);
        }
    }

    /// D201: what each result of a probe looks like to the page, the command
    /// line and the apps. No answer is a note; the wiring advice is safe for a 5 V adapter.
    #[tokio::test]
    async fn no_answer_is_a_note_and_a_fault_stays_a_fault() {
        let (app, _dir) = gadget_app("silent");
        app.db.set_setting("kvm.adapter", "bridge").unwrap();
        let set = |r: ProbeResult| *app.kvm.adapter_info.lock().unwrap() = Some(r);
        set(Err(NoAnswer::Silent("No answer.".into())));
        let note = app.kvm.adapter_note().expect("a note");
        assert!(note.chars().count() <= 40, "short: it stands beside the buttons of a phone: {note}");
        assert_eq!(app.kvm.adapter_info(), json!({ "ok": false, "silent": true, "note": "No answer." }));
        let help = app.kvm.help(&app).expect("what to do");
        for want in ["3.3 V", "5 V", "logic level converter", "docs/WIRING.md"] {
            assert!(help.contains(want), "{want}: {help}");
        }
        assert!(app.kvm.unconfirmed(&app));
        // A key that could not be written stays a fault, also when a later probe finds a silent port.
        *app.kvm.last_error.lock().unwrap() = Some("write failed".into());
        assert_eq!((app.kvm.adapter_note().as_deref(), app.kvm.help(&app), app.kvm.unconfirmed(&app)), (Some("write failed"), None, false));
        *app.kvm.last_error.lock().unwrap() = None;
        // Unplugged: only "not found", and no advice about wires.
        app.db.set_setting("kvm.serial_port", "/dev/ttyUSB250").unwrap();
        assert_eq!((app.kvm.help(&app), app.kvm.unconfirmed(&app)), (None, false));
        app.db.set_setting("kvm.serial_port", "").unwrap();
        set(Ok(("TapKVM HID bridge".into(), true)));
        assert_eq!((app.kvm.adapter_note(), app.kvm.help(&app)), (None, None), "detected: nothing to say");
        // Every port that is there is ready, with or without an answer.
        app.db.set_setting("kvm.serial_port", "/dev/ttyS0").unwrap();
        assert_eq!(app.kvm.availability(&app).0, std::path::Path::new("/dev/ttyS0").exists());
        set(Err(NoAnswer::Fault("port broken".into())));
        assert_eq!(app.kvm.adapter_info(), json!({ "ok": false, "error": "port broken" }));
        assert_eq!(app.kvm.adapter_info()["silent"], serde_json::Value::Null);
        app.db.set_setting("kvm.serial_port", "/dev/ttyUSB250").unwrap();
        let (ok, note) = app.kvm.availability(&app);
        assert!(!ok && note.unwrap().contains("ttyUSB250"), "a missing port is still an error");
    }

    /// The wrong port is named, with the right one. Other kinds of adapter and other ports get no warning.
    #[test]
    fn the_adapters_own_usb_port_gets_a_warning() {
        let (app, _dir) = gadget_app("ownport");
        app.db.set_setting("kvm.serial_port", "/dev/ttyACM0").unwrap();
        let (own, ports) = (vec!["/dev/ttyACM0".to_string()], vec!["/dev/serial0".to_string(), "/dev/ttyACM0".to_string()]);
        app.db.set_setting("kvm.adapter", "ch9329").unwrap();
        assert_eq!(port_warning(&KvmSettings::load(&app), &own, &ports), None);
        app.db.set_setting("kvm.adapter", "bridge").unwrap();
        let w = port_warning(&KvmSettings::load(&app), &own, &ports).unwrap();
        assert!(w.contains("/dev/ttyACM0") && w.contains("Select /dev/serial0"), "{w}");
        assert!(!port_warning(&KvmSettings::load(&app), &own, &own).unwrap().contains("serial0"), "only a port that is there");
        app.db.set_setting("kvm.serial_port", "/dev/serial0").unwrap();
        assert_eq!(port_warning(&KvmSettings::load(&app), &own, &ports), None);
    }

    /// The writer was busy when it was asked. Its answer comes later, and it
    /// replaces "busy" without another test.
    #[tokio::test]
    async fn a_busy_result_clears_when_the_writer_goes_on() {
        let (app, _dir) = gadget_app("busy");
        app.db.set_setting("kvm.adapter", "bridge").unwrap();
        let (tx, rx) = channel();
        *app.kvm.tx.lock().unwrap() = Some(tx);
        let a = app.clone();
        let r = tokio::task::spawn_blocking(move || a.kvm.probe(&a)).await.unwrap();
        assert_eq!(r, Err(NoAnswer::Busy));
        assert_eq!(app.kvm.adapter_info()["busy"], true);
        let Ok(Report::Probe(reply)) = rx.recv() else { panic!("the question is still in the queue") };
        let _ = reply.send(Ok(("TapKVM HID bridge, protocol 1".into(), true)));
        assert_eq!(app.kvm.adapter_info()["ok"], true, "{}", app.kvm.adapter_info());
    }

    /// The port is changed while the old one is still asked: its answer does not
    /// become the state of the new port.
    #[tokio::test]
    async fn the_answer_of_an_old_port_is_not_kept_for_the_new_one() {
        let (app, _dir) = gadget_app("oldport");
        app.db.set_setting("kvm.adapter", "bridge").unwrap();
        app.db.set_setting("kvm.serial_port", "/dev/ttyACM0").unwrap();
        let (tx, rx) = channel();
        *app.kvm.tx.lock().unwrap() = Some(tx);
        let a = app.clone();
        let asked = tokio::task::spawn_blocking(move || a.kvm.probe(&a));
        let Ok(Report::Probe(reply)) = tokio::task::spawn_blocking(move || rx.recv()).await.unwrap() else { panic!("asked") };
        app.db.set_setting("kvm.serial_port", "/dev/serial0").unwrap();
        app.kvm.refresh_output(&app);
        reply.send(Err(NoAnswer::Silent("No answer on /dev/ttyACM0".into()))).unwrap();
        assert!(asked.await.unwrap().is_err());
        assert_eq!(app.kvm.adapter_info(), serde_json::Value::Null);
    }

    /// The background task: keep-awake on its schedule, and admins are told
    /// when availability changes (the gadget went away).
    #[tokio::test]
    async fn the_background_task_jiggles_and_reports_changes() {
        let (app, dir) = gadget_app("run");
        app.db.set_setting("kvm.jiggle_secs", "1").unwrap();
        let mut changes = app.hub.subscribe_kvm();
        let task = tokio::spawn(run(app.clone()));
        crate::tests::eventually("a keep-awake movement", 10, || len(dir.join("hidg1")) > 0).await;
        std::fs::remove_file(dir.join("hidg1")).unwrap();
        tokio::time::timeout(Duration::from_secs(12), changes.recv()).await.expect("admins are told").unwrap();
        assert!(!app.kvm.availability(&app).0);
        task.abort();
    }

    #[test]
    fn usb_notes() {
        // Beside the buttons of a phone there is room for a few words (1.3.0).
        for state in ["not attached", "suspended", "addressed", "powered", "default", "attached"] {
            assert!(usb_note(state).chars().count() <= 40, "{}", usb_note(state));
        }
        assert!(NO_GADGET.len() <= 50);
        assert!(usb_note("suspended").contains("asleep"));
        assert!(usb_note("powered").contains("(powered)"));
    }
}
