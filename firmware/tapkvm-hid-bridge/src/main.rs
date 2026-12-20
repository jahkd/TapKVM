//! TapKVM HID bridge for the Raspberry Pi Pico (DECISIONS.md D72).
//!
//! The Pico's USB port plugs into the HDMI source (a DVR, a PC…) and shows up
//! there as a keyboard, an absolute pointer and a relative mouse. TapKVM tells it
//! what to press over a serial line on two pins:
//!
//! ```text
//!   TapKVM board                      Pico
//!   TX  (Pi: GPIO14, pin 8)   →    GP1  (UART0 RX, pin 2)
//!   RX  (Pi: GPIO15, pin 10)  ←    GP0  (UART0 TX, pin 1)
//!   GND (Pi: pin 6)           to   GND  (pin 3)
//! ```
//!
//! Arduino Nano RP2040 Connect (`--features nano-rp2040-connect`): the same
//! two signals are its pins marked RX and TX.
//!
//! 3.3 V on both sides: no level shifter. Do **not** connect the 5 V pins of
//! the two boards: the Pico is powered by the source's USB port. A USB-serial
//! cable (3.3 V) on the TapKVM board works the same way.
//!
//! The wire format is in the `tapkvm-hid-proto` crate, which the server uses too.
//! This file only moves bytes: serial frame in, USB report out. It keeps no
//! state about keys, so a lost frame can't leave a key stuck for longer than
//! the server's next all-keys-up report.
//!
//! The on-board LED is on while the source has the USB device configured.
#![no_std]
#![no_main]

use panic_halt as _;
use rp2040_hal as hal;

use embedded_hal::digital::OutputPin;
use hal::Clock;
use hal::fugit::RateExtU32;
use hal::pac;
use hal::uart::{DataBits, StopBits, UartConfig, UartPeripheral};
use usb_device::class_prelude::UsbBusAllocator;
use usb_device::device::{StringDescriptors, UsbDeviceBuilder, UsbDeviceState, UsbVidPid};
use usb_device::{UsbError, bus::UsbBus};
use usbd_hid::hid_class::HIDClass;
use tapkvm_hid_proto as proto;

/// Second-stage bootloader for the board's flash chip.
#[unsafe(link_section = ".boot2")]
#[used]
#[cfg(not(feature = "nano-rp2040-connect"))]
pub static BOOT2_FIRMWARE: [u8; 256] = rp2040_boot2::BOOT_LOADER_W25Q080;
/// Arduino Nano RP2040 Connect: the generic loader works with its flash chip.
#[unsafe(link_section = ".boot2")]
#[used]
#[cfg(feature = "nano-rp2040-connect")]
pub static BOOT2_FIRMWARE: [u8; 256] = rp2040_boot2::BOOT_LOADER_GENERIC_03H;

/// Crystal on the Pico board.
const XTAL_HZ: u32 = 12_000_000;
/// pid.codes test ID: fine for a device you build yourself, not for selling.
const VID_PID: UsbVidPid = UsbVidPid(0x1209, 0x0001);
/// How often the source asks each HID endpoint for a report, ms.
const POLL_MS: u8 = 1;

/// Hand one report to the USB stack, waiting (while still servicing USB) for
/// the source to collect the previous one. Gives up after a while so a source
/// that stopped asking can't block the serial line for ever.
fn send<B: UsbBus>(dev: &mut usb_device::device::UsbDevice<'_, B>, classes: &mut [&mut HIDClass<'_, B>; 3], which: usize, report: &[u8]) {
    for _ in 0..20_000 {
        match classes[which].push_raw_input(report) {
            Err(UsbError::WouldBlock) => {
                let [a, b, c] = classes;
                dev.poll(&mut [&mut **a, &mut **b, &mut **c]);
            }
            _ => return,
        }
    }
}

#[hal::entry]
fn main() -> ! {
    let mut pac = pac::Peripherals::take().unwrap();
    let mut watchdog = hal::Watchdog::new(pac.WATCHDOG);
    let clocks = hal::clocks::init_clocks_and_plls(XTAL_HZ, pac.XOSC, pac.CLOCKS, pac.PLL_SYS, pac.PLL_USB, &mut pac.RESETS, &mut watchdog)
        .ok()
        .unwrap();
    let sio = hal::Sio::new(pac.SIO);
    let pins = hal::gpio::Pins::new(pac.IO_BANK0, pac.PADS_BANK0, sio.gpio_bank0, &mut pac.RESETS);

    // On-board LED: GPIO25 on a Pico, GPIO6 on a Nano RP2040 Connect.
    #[cfg(not(feature = "nano-rp2040-connect"))]
    let mut led = pins.gpio25.into_push_pull_output();
    #[cfg(feature = "nano-rp2040-connect")]
    let mut led = pins.gpio6.into_push_pull_output();
    let uart_pins = (pins.gpio0.into_function::<hal::gpio::FunctionUart>(), pins.gpio1.into_function::<hal::gpio::FunctionUart>());
    let uart = UartPeripheral::new(pac.UART0, uart_pins, &mut pac.RESETS)
        .enable(UartConfig::new(proto::BAUD.Hz(), DataBits::Eight, None, StopBits::One), clocks.peripheral_clock.freq())
        .unwrap();

    let bus = UsbBusAllocator::new(hal::usb::UsbBus::new(pac.USBCTRL_REGS, pac.USBCTRL_DPRAM, clocks.usb_clock, true, &mut pac.RESETS));
    let mut keyboard = HIDClass::new(&bus, proto::KEYBOARD_DESC, POLL_MS);
    let mut mouse_abs = HIDClass::new(&bus, proto::MOUSE_ABS_DESC, POLL_MS);
    let mut mouse_rel = HIDClass::new(&bus, proto::MOUSE_REL_DESC, POLL_MS);
    let mut dev = UsbDeviceBuilder::new(&bus, VID_PID)
        .strings(&[StringDescriptors::default().manufacturer("TapKVM").product("TapKVM HID bridge").serial_number("1")])
        .unwrap()
        .max_power(100)
        .unwrap()
        .build();

    let mut parser = proto::Parser::new();
    let mut buf = [0u8; 32];
    loop {
        dev.poll(&mut [&mut keyboard, &mut mouse_abs, &mut mouse_rel]);
        let configured = dev.state() == UsbDeviceState::Configured;
        let _ = led.set_state(configured.into()); // can't fail on this chip

        let n = uart.read_raw(&mut buf).unwrap_or(0);
        for b in &buf[..n] {
            let Some((kind, data)) = parser.push(*b) else { continue };
            if kind == proto::T_PING {
                let mut out = [0u8; proto::MAX_FRAME];
                let len = proto::encode(proto::T_PONG, &[proto::VERSION, configured as u8], &mut out);
                uart.write_full_blocking(&out[..len]);
                continue;
            }
            // A report of the wrong length is not forwarded: the source would
            // read it as something else.
            if proto::report_len(kind) != Some(data.len()) || !configured {
                continue;
            }
            let mut report = [0u8; 8];
            report[..data.len()].copy_from_slice(data);
            let which = match kind {
                proto::T_KEYBOARD => 0,
                proto::T_MOUSE_ABS => 1,
                _ => 2,
            };
            send(&mut dev, &mut [&mut keyboard, &mut mouse_abs, &mut mouse_rel], which, &report[..data.len()]);
        }
    }
}
