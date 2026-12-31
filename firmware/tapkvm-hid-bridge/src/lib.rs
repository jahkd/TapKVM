//! What the TapKVM HID bridge does, the same on every chip: serial frame in,
//! USB report out. `main.rs` sets up the chip and calls [`Bridge::poll`] in a loop.
//!
//! The wire format is in the `tapkvm-hid-proto` crate, which the server uses too.
//! Nothing in here waits (D246): the serial line has room for 32 bytes only, so each round
//! reads it, and a report that the source does not take yet stays in [`Queue`].
//!
//! The tests run on a PC: `scripts/build-firmware.sh --check --quick`.
#![cfg_attr(not(test), no_std)]

use tapkvm_hid_proto as proto;
use tapkvm_hid_proto::update::{self, Nonce};
use usb_device::UsbError;
use usb_device::bus::{UsbBus, UsbBusAllocator};
use usb_device::device::{StringDescriptors, UsbDevice, UsbDeviceBuilder, UsbDeviceState, UsbVidPid};
use usbd_hid::hid_class::{HIDClass, HidClassSettings, HidCountryCode, HidProtocol, HidSubClass, ProtocolModeConfig};

pub use proto::BAUD;

/// pid.codes test ID: fine for a device you build yourself, not for selling.
const VID_PID: UsbVidPid = UsbVidPid(0x1209, 0x0001);
/// How often the source asks each HID endpoint for a report, ms.
const POLL_MS: u8 = 1;
/// The version of the USB side, for each layout. Another number makes a source read the
/// descriptors again.
const USB_RELEASE: [u16; 3] = [0x0200, 0x0300, 0x0400];
/// The longest report: its number and the data of the keyboard.
const MAX_REPORT: usize = 1 + 8;
/// Reports that can wait for the source. A long movement of the mouse is some hundred.
const WAITING: usize = 256;
/// When the source takes no report for this long, the ones that wait are too old.
pub const STALLED_MS: u32 = 500;
/// `alive` comes each second. After this time without any frame, the server or the wire is gone.
pub const LINK_MS: u32 = 3_000;

/// The last reports have this long to arrive before the chip leaves the firmware.
const GOODBYE_MS: u32 = 20;
/// The random value on USB counts for this long.
pub const SHOWN_MS: u32 = 30_000;

/// What the firmware is, for this start of the chip.
pub struct Setup<'a> {
    /// [`proto::LAYOUT_RELATIVE`] after power-on, or what [`Leave::Restart`] said.
    pub layout: u8,
    pub chip: u8,
    /// [`update::version_number`] of this firmware.
    pub version: u32,
    /// The USB serial number.
    pub serial: &'a str,
    /// The random value that the serial number shows, if it shows one.
    pub shown: Option<Nonce>,
}

/// Why the chip leaves the firmware. Only frames from the serial line lead to it, never the USB
/// side (D248): the source must not have a way to change what this chip runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    /// Start again with this USB layout.
    Restart(u8),
    /// Start again, and show this value as the USB serial number.
    Show(Nonce),
    /// Go to the starter program, which receives new firmware.
    Starter,
    /// Go to the USB drive of the boot ROM.
    Bootsel,
}

/// What to do with a frame from the serial line.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Nothing: an unknown type, or a report of the wrong length.
    Ignore,
    /// Send the data as a report of this type.
    Report(u8),
    /// The server is there, and wants this USB layout.
    Alive(u8),
    /// Say who this is.
    Answer,
    /// About the firmware itself.
    Update,
}

/// Decide about one valid frame.
pub fn action(kind: u8, data: &[u8], layout: u8) -> Action {
    match kind {
        proto::T_PING => Action::Answer,
        update::T_ASK | update::T_GO | update::T_SHOW | update::T_BOOTSEL => Action::Update,
        proto::T_ALIVE => Action::Alive(data.first().copied().unwrap_or(layout)),
        proto::T_MEDIA if layout != proto::LAYOUT_COMPUTER => Action::Ignore,
        _ if proto::report_len(kind) == Some(data.len()) => Action::Report(kind),
        _ => Action::Ignore,
    }
}

/// The interface for a report.
#[derive(Clone, Copy, PartialEq, Eq)]
enum To {
    Hid,
    Keyboard,
    Relative,
}

/// One report as the source gets it.
#[derive(Clone, Copy)]
struct Report {
    to: To,
    len: u8,
    bytes: [u8; MAX_REPORT],
}

/// The reports that wait for the source, oldest first.
struct Queue {
    list: [Report; WAITING],
    first: usize,
    len: usize,
}

impl Queue {
    const fn new() -> Self {
        Self { list: [Report { to: To::Hid, len: 0, bytes: [0; MAX_REPORT] }; WAITING], first: 0, len: 0 }
    }
    fn push(&mut self, r: Report) -> bool {
        let room = self.len < WAITING;
        if room {
            self.list[(self.first + self.len) % WAITING] = r;
            self.len += 1;
        }
        room
    }
    fn front(&self) -> Option<&Report> {
        (self.len > 0).then(|| &self.list[self.first])
    }
    fn pop(&mut self) {
        self.first = (self.first + 1) % WAITING;
        self.len -= 1;
    }
}

/// What is held down now, as the server sees it. After a lost report, the source gets this again.
#[derive(Default)]
struct Held {
    keys: [u8; 8],
    /// Type and data of the last mouse report, with no movement in it.
    mouse: Option<(u8, [u8; 6])>,
    media: [u8; 2],
}

impl Held {
    fn note(&mut self, kind: u8, data: &[u8]) {
        match kind {
            proto::T_KEYBOARD => self.keys.copy_from_slice(data),
            proto::T_MEDIA => self.media.copy_from_slice(data),
            proto::T_MOUSE_ABS => {
                let mut at = [0; 6];
                at[..5].copy_from_slice(&data[..5]); // the place, but not the wheel
                self.mouse = Some((kind, at));
            }
            _ => self.mouse = Some((kind, [data[0], 0, 0, 0, 0, 0])),
        }
    }
    fn release(&mut self) {
        self.keys = [0; 8];
        self.media = [0; 2];
        if let Some((_, data)) = &mut self.mouse {
            data[0] = 0;
        }
    }
    fn anything(&self) -> bool {
        self.keys != [0; 8] || self.media != [0; 2] || self.mouse.is_some_and(|(_, d)| d[0] != 0)
    }
}

/// What the chip has to do after a round.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// The source has set up the USB device.
    pub configured: bool,
    /// The source sleeps, and a person pressed something: wake it.
    pub wake: bool,
    /// Leave the firmware now. The source got the release of all keys and buttons.
    pub leave: Option<Leave>,
}

/// The USB device, and the parser of the serial line.
///
/// With [`proto::LAYOUT_DEVICE`], the keyboard and both mice are on one HID interface, as on the
/// Arduino: some DVRs ignore the movement of an absolute mouse that has its own (D241). With
/// [`proto::LAYOUT_RELATIVE`], each has its own: some DVRs ignore the clicks of the second mouse of
/// an interface (D254).
pub struct Bridge<'a, B: UsbBus> {
    dev: UsbDevice<'a, B>,
    /// The keyboard, if it has its own interface.
    keyboard: Option<HIDClass<'a, B>>,
    /// All reports that have no interface of their own.
    hid: HIDClass<'a, B>,
    /// The relative mouse of [`proto::LAYOUT_RELATIVE`].
    relative: Option<HIDClass<'a, B>>,
    layout: u8,
    parser: proto::Parser,
    queue: Queue,
    held: Held,
    /// The source did not get all reports: tell it what is held down.
    repeat: bool,
    /// When the source last took a report, or when the queue was empty.
    moved_ms: u32,
    /// When the last frame came. `None`: this server sends no `alive`, or the link is gone.
    link_ms: Option<u32>,
    lights: u8,
    lost: u8,
    setup: Setup<'a>,
    /// The random value of the last question. It counts for one command.
    nonce: Option<Nonce>,
    /// When the chip started, for `Setup::shown`.
    since: Option<u32>,
    /// The firmware ends: why, since when, and since when nothing waits for the source.
    leaving: Option<(Leave, u32, Option<u32>)>,
}

impl<'a, B: UsbBus> Bridge<'a, B> {
    pub fn new(bus: &'a UsbBusAllocator<B>, setup: Setup<'a>) -> Self {
        let layout = if setup.layout <= proto::LAYOUT_RELATIVE { setup.layout } else { proto::LAYOUT_RELATIVE };
        let computer = layout == proto::LAYOUT_COMPUTER;
        let alone = layout == proto::LAYOUT_RELATIVE;
        // Always the boot protocol: its report has the same 8 bytes as the normal one.
        let boot = HidClassSettings {
            subclass: HidSubClass::Boot,
            protocol: HidProtocol::Keyboard,
            config: ProtocolModeConfig::ForceBoot,
            locale: HidCountryCode::NotSupported,
        };
        // The order gives the numbers of the interfaces.
        let (keyboard, desc) = match layout {
            proto::LAYOUT_COMPUTER => {
                (Some(HIDClass::new_ep_in_with_settings(bus, proto::BOOT_KEYBOARD_DESC, POLL_MS, boot)), proto::POINTERS_DESC)
            }
            proto::LAYOUT_RELATIVE => (Some(HIDClass::new_ep_in(bus, proto::KEYBOARD_DESC, POLL_MS)), proto::MOUSE_ABS_DESC),
            _ => (None, proto::BRIDGE_DESC),
        };
        let hid = HIDClass::new_ep_in(bus, desc, POLL_MS);
        let relative = alone.then(|| HIDClass::new_ep_in(bus, proto::MOUSE_REL_DESC, POLL_MS));
        let dev = UsbDeviceBuilder::new(bus, VID_PID)
            .strings(&[StringDescriptors::default().manufacturer("TapKVM").product("TapKVM HID bridge").serial_number(setup.serial)])
            .unwrap()
            .device_release(USB_RELEASE[usize::from(layout)])
            .supports_remote_wakeup(computer)
            .max_power(100)
            .unwrap()
            // The default of 8 bytes makes many packets, and each needs an answer within
            // microseconds. Some sources then do not finish the setup (the documentation of
            // rp2040-hal and rp235x-hal, module `usb`).
            .max_packet_size_0(64)
            .unwrap()
            .build();
        Self {
            dev,
            keyboard,
            hid,
            relative,
            layout,
            parser: proto::Parser::new(),
            queue: Queue::new(),
            held: Held::default(),
            repeat: false,
            moved_ms: 0,
            link_ms: None,
            lights: 0,
            lost: 0,
            setup,
            nonce: None,
            since: None,
            leaving: None,
        }
    }

    /// The chip's USB controller, to wake the source.
    pub fn bus(&self) -> &B {
        self.dev.bus()
    }

    /// One round: serve USB, handle the bytes that came in on the serial line, and give the
    /// source the next reports. `now` is a clock in ms that may start again at 0.
    /// `read` fills a buffer and returns the number of bytes, 0 if there are none.
    /// `write` sends a whole frame. `random` gives a new random value.
    pub fn poll(
        &mut self,
        now: u32,
        read: impl FnOnce(&mut [u8]) -> usize,
        mut write: impl FnMut(&[u8]),
        mut random: impl FnMut() -> Nonce,
    ) -> Status {
        match (&mut self.keyboard, &mut self.relative) {
            (Some(k), Some(r)) => self.dev.poll(&mut [k, &mut self.hid, r]),
            (Some(k), None) => self.dev.poll(&mut [k, &mut self.hid]),
            _ => self.dev.poll(&mut [&mut self.hid]),
        };
        let mut status = Status { configured: self.dev.state() == UsbDeviceState::Configured, ..Status::default() };
        let asleep = self.dev.state() == UsbDeviceState::Suspend;
        if asleep && self.queue.len > 0 {
            // Old reports are not for a source that wakes up later. What is held down then, is.
            (self.queue.len, self.repeat) = (0, true);
        } else if !status.configured && !asleep {
            (self.queue.len, self.repeat, self.held, self.lights) = (0, false, Held::default(), 0);
        }
        self.read_lights();
        let mut buf = [0u8; 32];
        let n = read(&mut buf);
        for b in &buf[..n] {
            let Some((kind, data)) = self.parser.push(*b) else { continue };
            let mut copy = [0; proto::MAX_DATA];
            copy[..data.len()].copy_from_slice(data);
            let data = &copy[..data.len()];
            self.link_ms = self.link_ms.map(|_| now);
            match action(kind, data, self.layout) {
                Action::Ignore => {}
                Action::Update => self.update(now, kind, data, &mut write, &mut random),
                // The end is near, and everything is released: nothing is pressed again.
                Action::Report(_) if self.leaving.is_some() => {}
                Action::Alive(layout) => {
                    self.link_ms = Some(now);
                    if layout != self.layout && layout <= proto::LAYOUT_RELATIVE {
                        self.go(Leave::Restart(layout), now);
                    }
                }
                Action::Answer => {
                    let pong = [proto::VERSION, status.configured as u8, self.lights, self.layout, self.lost];
                    let mut frame = [0u8; proto::MAX_FRAME];
                    let len = proto::encode(proto::T_PONG, &pong, &mut frame);
                    write(&frame[..len]);
                }
                Action::Report(kind) if status.configured => {
                    self.held.note(kind, data);
                    if !self.queue.push(report(self.layout, kind, data)) {
                        (self.lost, self.repeat) = (self.lost.saturating_add(1), true);
                    }
                }
                Action::Report(kind) if asleep => {
                    // The key that wakes a source is not typed. What is still down then, is.
                    self.held.note(kind, data);
                    self.repeat = true;
                    status.wake |= self.dev.remote_wakeup_enabled() && self.held.anything();
                }
                Action::Report(_) => {}
            }
        }
        if self.link_ms.is_some_and(|t| now.wrapping_sub(t) >= LINK_MS) {
            self.link_ms = None;
            if self.held.anything() {
                self.held.release();
                self.repeat = true;
            }
        }
        if status.configured {
            self.send(now);
        }
        if self.setup.shown.is_some() && now.wrapping_sub(*self.since.get_or_insert(now)) >= SHOWN_MS {
            self.go(Leave::Restart(self.layout), now);
        }
        status.leave = self.left(now, status.configured);
        status
    }

    /// A question or a command about the firmware itself (`tapkvm_hid_proto::update`).
    fn update(&mut self, now: u32, kind: u8, data: &[u8], write: &mut impl FnMut(&[u8]), random: &mut impl FnMut() -> Nonce) {
        let Ok(value) = Nonce::try_from(data) else { return };
        let mut frame = [0u8; proto::MAX_FRAME];
        let len = if kind == update::T_ASK {
            let mine = random();
            self.nonce = Some(mine);
            let (chip, version) = (self.setup.chip, self.setup.version);
            let here = update::Here { yours: value, mine, who: update::WHO_FIRMWARE, chip, version };
            proto::encode(update::T_HERE, &here.write(), &mut frame)
        } else {
            // Each value counts one time, right or wrong.
            let wanted = if kind == update::T_BOOTSEL { self.setup.shown.take() } else { self.nonce.take() };
            let good = wanted == Some(value) && self.leaving.is_none();
            let leave = match kind {
                update::T_GO => Leave::Starter,
                update::T_SHOW => Leave::Show(random()),
                _ => Leave::Bootsel,
            };
            if good {
                self.go(leave, now);
            } else if kind == update::T_BOOTSEL && wanted.is_some() {
                self.go(Leave::Restart(self.layout), now);
            }
            let status = if good { update::OK } else { update::E_NONCE };
            proto::encode(update::T_RESULT, &[kind, status, 0, 0, 0, 0], &mut frame)
        };
        write(&frame[..len]);
    }

    /// Release everything, and then leave the firmware.
    fn go(&mut self, why: Leave, now: u32) {
        if self.leaving.is_none() {
            self.leaving = Some((why, now, None));
            self.held.release();
            (self.queue.len, self.repeat) = (0, true);
        }
    }

    /// Is it time to leave? The source gets the releases first, if it still takes reports.
    fn left(&mut self, now: u32, configured: bool) -> Option<Leave> {
        let empty = !configured || (self.queue.len == 0 && !self.repeat);
        let (why, since, done) = self.leaving.as_mut()?;
        if empty {
            done.get_or_insert(now);
        } else {
            *done = None;
        }
        let over = done.is_some_and(|t| now.wrapping_sub(t) >= GOODBYE_MS) || now.wrapping_sub(*since) >= STALLED_MS;
        over.then_some(*why)
    }

    /// The lock lights that the source set.
    fn read_lights(&mut self) {
        let mut buf = [0u8; 64];
        // With a report number, the lights are the second byte.
        let (class, at) = match &mut self.keyboard {
            Some(k) => (k, 0),
            None => (&mut self.hid, 1),
        };
        if let Ok(info) = class.pull_raw_report(&mut buf)
            && info.len > at
        {
            self.lights = buf[at] & 0x1F;
        }
    }

    /// Give the source what waits, as much as it takes now.
    fn send(&mut self, now: u32) {
        if self.queue.len == 0 && self.repeat {
            self.repeat = false;
            self.queue.push(report(self.layout, proto::T_KEYBOARD, &self.held.keys));
            if let Some((kind, data)) = self.held.mouse {
                let len = proto::report_len(kind).unwrap_or(0);
                self.queue.push(report(self.layout, kind, &data[..len]));
            }
            if self.layout == proto::LAYOUT_COMPUTER {
                self.queue.push(report(self.layout, proto::T_MEDIA, &self.held.media));
            }
        }
        if self.queue.len == 0 {
            self.moved_ms = now;
        }
        while let Some(r) = self.queue.front() {
            let own = match r.to {
                To::Hid => None,
                To::Keyboard => self.keyboard.as_ref(),
                To::Relative => self.relative.as_ref(),
            };
            let class = own.unwrap_or(&self.hid);
            if let Err(UsbError::WouldBlock) = class.push_raw_input(&r.bytes[..r.len as usize]) {
                if now.wrapping_sub(self.moved_ms) >= STALLED_MS {
                    self.lost = self.lost.saturating_add(self.queue.len.min(255) as u8);
                    (self.queue.len, self.repeat, self.moved_ms) = (0, true, now);
                }
                return;
            }
            self.queue.pop();
            self.moved_ms = now;
        }
    }
}

/// The report for the data of a frame.
fn report(layout: u8, kind: u8, data: &[u8]) -> Report {
    let to = match (layout, kind) {
        (proto::LAYOUT_COMPUTER | proto::LAYOUT_RELATIVE, proto::T_KEYBOARD) => To::Keyboard,
        (proto::LAYOUT_RELATIVE, proto::T_MOUSE_REL) => To::Relative,
        _ => To::Hid,
    };
    let mut r = Report { to, len: 0, bytes: [0; MAX_REPORT] };
    // An interface with one kind of report has no numbers.
    let numbered = to == To::Hid && layout != proto::LAYOUT_RELATIVE;
    let at = if let (true, Some(id)) = (numbered, proto::report_id(kind)) {
        r.bytes[0] = id;
        1
    } else {
        0
    };
    r.bytes[at..at + data.len()].copy_from_slice(data);
    r.len = (at + data.len()) as u8;
    r
}

#[cfg(test)]
mod tests;
