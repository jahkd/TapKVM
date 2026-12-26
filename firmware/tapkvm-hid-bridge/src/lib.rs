//! What the TapKVM HID bridge does, the same on every chip: serial frame in,
//! USB report out. `main.rs` sets up the chip and calls [`Bridge::poll`] in a loop.
//!
//! The wire format is in the `tapkvm-hid-proto` crate, which the server uses too.
//! The bridge keeps no state about keys, so a lost frame can't leave a key stuck
//! for longer than the server's next all-keys-up report.
//!
//! The tests run on a PC: `scripts/build-firmware.sh --check --quick`.
#![cfg_attr(not(test), no_std)]

use tapkvm_hid_proto as proto;
use usb_device::UsbError;
use usb_device::bus::{UsbBus, UsbBusAllocator};
use usb_device::device::{StringDescriptors, UsbDevice, UsbDeviceBuilder, UsbDeviceState, UsbVidPid};
use usbd_hid::hid_class::HIDClass;

pub use proto::BAUD;

/// pid.codes test ID: fine for a device you build yourself, not for selling.
const VID_PID: UsbVidPid = UsbVidPid(0x1209, 0x0001);
/// How often the source asks each HID endpoint for a report, ms.
const POLL_MS: u8 = 1;
/// The report descriptor of each USB interface, in the order of [`Action::Report`].
const INTERFACES: [&[u8]; 3] = [proto::KEYBOARD_DESC, proto::MOUSE_ABS_DESC, proto::MOUSE_REL_DESC];

/// What to do with a frame from the serial line.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Nothing: an unknown type, a report of the wrong length, or no source to send it to.
    Ignore,
    /// Send the data as a report on this USB interface.
    Report(usize),
    /// Send this frame back: the first `len` bytes.
    Answer([u8; proto::MAX_FRAME], usize),
}

/// Decide about one valid frame. `configured`: the source has set up the USB device.
pub fn action(kind: u8, data: &[u8], configured: bool) -> Action {
    let which = match kind {
        proto::T_PING => {
            let mut frame = [0u8; proto::MAX_FRAME];
            let len = proto::encode(proto::T_PONG, &[proto::VERSION, configured as u8], &mut frame);
            return Action::Answer(frame, len);
        }
        proto::T_KEYBOARD => 0,
        proto::T_MOUSE_ABS => 1,
        proto::T_MOUSE_REL => 2,
        _ => return Action::Ignore,
    };
    match configured && proto::report_len(kind) == Some(data.len()) {
        true => Action::Report(which),
        false => Action::Ignore,
    }
}

/// The USB device with its three HID interfaces, and the parser of the serial line.
pub struct Bridge<'a, B: UsbBus> {
    dev: UsbDevice<'a, B>,
    classes: [HIDClass<'a, B>; 3],
    parser: proto::Parser,
}

impl<'a, B: UsbBus> Bridge<'a, B> {
    pub fn new(bus: &'a UsbBusAllocator<B>) -> Self {
        let classes = INTERFACES.map(|desc| HIDClass::new(bus, desc, POLL_MS));
        let dev = UsbDeviceBuilder::new(bus, VID_PID)
            .strings(&[StringDescriptors::default().manufacturer("TapKVM").product("TapKVM HID bridge").serial_number("1")])
            .unwrap()
            .max_power(100)
            .unwrap()
            // The default of 8 bytes makes many packets, and each needs an answer within
            // microseconds. Some sources then do not finish the setup (the documentation of
            // rp2040-hal and rp235x-hal, module `usb`).
            .max_packet_size_0(64)
            .unwrap()
            .build();
        Self { dev, classes, parser: proto::Parser::new() }
    }

    /// One round: serve USB, then handle the bytes that came in on the serial line.
    /// `read` fills a buffer and returns the number of bytes, 0 if there are none.
    /// `write` sends a whole frame. Returns true while the source has the device set up.
    pub fn poll(&mut self, read: impl FnOnce(&mut [u8]) -> usize, mut write: impl FnMut(&[u8])) -> bool {
        let Self { dev, classes, parser } = self;
        serve(dev, classes);
        let configured = dev.state() == UsbDeviceState::Configured;
        let mut buf = [0u8; 32];
        let n = read(&mut buf);
        for b in &buf[..n] {
            let Some((kind, data)) = parser.push(*b) else { continue };
            match action(kind, data, configured) {
                Action::Ignore => {}
                Action::Report(which) => send(dev, classes, which, data),
                Action::Answer(frame, len) => write(&frame[..len]),
            }
        }
        configured
    }
}

fn serve<B: UsbBus>(dev: &mut UsbDevice<'_, B>, classes: &mut [HIDClass<'_, B>; 3]) {
    let [a, b, c] = classes;
    dev.poll(&mut [a, b, c]);
}

/// Hand one report to the USB stack, waiting (while still servicing USB) for
/// the source to collect the previous one. Gives up after a while so a source
/// that stopped asking can't block the serial line for ever.
fn send<B: UsbBus>(dev: &mut UsbDevice<'_, B>, classes: &mut [HIDClass<'_, B>; 3], which: usize, report: &[u8]) {
    for _ in 0..20_000 {
        match classes[which].push_raw_input(report) {
            Err(UsbError::WouldBlock) => serve(dev, classes),
            _ => return,
        }
    }
}

#[cfg(test)]
mod tests;
