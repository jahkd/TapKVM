//! TapKVM HID bridge for the Raspberry Pi Pico and Pico 2 (DECISIONS.md D72, D202).
//!
//! The Pico's USB port plugs into the HDMI source (a DVR, a PC…) and shows up
//! there as a keyboard, an absolute pointer and a relative mouse. TapKVM tells it
//! what to press over a serial line on two pins, the same on both boards:
//!
//! ```text
//!   TapKVM board                      Pico, Pico 2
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
//! The chip's watchdog starts the program again when it hangs, and also for another USB
//! layout: the source then sees a new device. The layout is in a register that keeps its
//! value in such a restart, and that is 0 after power-on.
//!
//! The starter program (`firmware/tapkvm-hid-starter`, D248) checks the signature of this firmware
//! and runs it from the RAM. The ways back to the starter and to the boot ROM are in
//! [`tapkvm_hid_bridge::Leave`].
//!
//! This file is the setup of the chip only. What the bridge does is in
//! `lib.rs`, the same for every chip.
//!
//! The on-board LED is on while the source has the USB device configured. On a
//! Pico W and a Pico 2 W, GPIO25 is not the LED but the chip select of the
//! wireless chip, which this firmware does not switch on.
#![no_std]
#![no_main]

use panic_halt as _;
#[cfg(chip = "rp2350")]
use rp235x_hal as hal;
#[cfg(chip = "rp2040")]
use rp2040_hal as hal;

use embedded_hal::digital::OutputPin;
use hal::Clock;
use hal::fugit::{ExtU32, RateExtU32};
use hal::gpio::{FunctionUart, PullUp};
use hal::pac;
use hal::rosc::{Enabled, RingOscillator};
use hal::uart::{DataBits, StopBits, UartConfig, UartPeripheral};
use hal::usb::UsbBus;
use hal::watchdog::ScratchRegister;
use sha2::{Digest, Sha256};
use tapkvm_hid_bridge::{BAUD, Bridge, Leave, Setup};
use tapkvm_hid_proto::update;
use usb_device::class_prelude::UsbBusAllocator;

#[cfg(all(chip = "rp2350", feature = "nano-rp2040-connect"))]
compile_error!("the Arduino Nano RP2040 Connect has an RP2040: build it for thumbv6m-none-eabi");

#[cfg(chip = "rp2040")]
const CHIP: u8 = update::CHIP_RP2040;
#[cfg(chip = "rp2350")]
const CHIP: u8 = update::CHIP_RP2350;
/// The version in the signed header is the same (`cargo xtask firmware`).
const VERSION: u32 = update::version_number(env!("CARGO_PKG_VERSION")).unwrap();

/// Crystal on both Pico boards.
const XTAL_HZ: u32 = 12_000_000;
/// A program that hangs for this long starts again.
const HANG_MS: u32 = 1_000;

#[hal::entry]
fn main() -> ! {
    let mut pac = pac::Peripherals::take().unwrap();
    let mut watchdog = hal::Watchdog::new(pac.WATCHDOG);
    // The system clock is 125 MHz (RP2040) or 150 MHz (RP2350). Errata RP2040-E16 and
    // RP2350-E12: it must be at least 10 % faster than the 48 MHz USB clock.
    let clocks = hal::clocks::init_clocks_and_plls(XTAL_HZ, pac.XOSC, pac.CLOCKS, pac.PLL_SYS, pac.PLL_USB, &mut pac.RESETS, &mut watchdog)
        .ok()
        .unwrap();
    #[cfg(chip = "rp2040")]
    let timer = hal::Timer::new(pac.TIMER, &mut pac.RESETS, &clocks);
    #[cfg(chip = "rp2350")]
    let timer = hal::Timer::new_timer0(pac.TIMER0, &mut pac.RESETS, &clocks);
    let sio = hal::Sio::new(pac.SIO);
    let pins = hal::gpio::Pins::new(pac.IO_BANK0, pac.PADS_BANK0, sio.gpio_bank0, &mut pac.RESETS);

    // On-board LED: GPIO25 on a Pico and a Pico 2, GPIO6 on a Nano RP2040 Connect.
    #[cfg(not(feature = "nano-rp2040-connect"))]
    let mut led = pins.gpio25.into_push_pull_output();
    #[cfg(feature = "nano-rp2040-connect")]
    let mut led = pins.gpio6.into_push_pull_output();

    // The receive pin has a pull-up, because an idle serial line is high. With no wire
    // connected, it then receives nothing. Never use the pull-down there: with erratum
    // RP2350-E9 (chip A2) it cannot hold an input low. The pull-up is set first, before the
    // pin becomes an input.
    let rx = pins.gpio1.into_pull_type::<PullUp>().into_function::<FunctionUart>();
    let tx = pins.gpio0.into_function::<FunctionUart>();
    let uart = UartPeripheral::new(pac.UART0, (tx, rx), &mut pac.RESETS)
        .enable(UartConfig::new(BAUD.Hz(), DataBits::Eight, None, StopBits::One), clocks.peripheral_clock.freq())
        .unwrap();

    #[cfg(chip = "rp2040")]
    let usb = UsbBus::new(pac.USBCTRL_REGS, pac.USBCTRL_DPRAM, clocks.usb_clock, true, &mut pac.RESETS);
    #[cfg(chip = "rp2350")]
    let usb = {
        let usb = UsbBus::new(pac.USB, pac.USB_DPRAM, clocks.usb_clock, true, &mut pac.RESETS);
        // rp235x-hal 0.4.0 writes 0 to all USB registers. In LINESTATE_TUNING, that switches
        // off the fixes of the chip for the USB errata of the RP2040, RP2040-E15 too. The
        // datasheet (12.7.2) says to keep its reset value, so put that value back.
        // SAFETY: the USB controller is out of reset, and it is not connected before
        // `Bridge::new`. Nothing else uses this register.
        unsafe { (*pac::USB::ptr()).linestate_tuning().reset() };
        usb
    };
    let bus = UsbBusAllocator::new(usb);
    // 0 after power-on: the layout for the default mouse type.
    let layout = (watchdog.read_scratch(ScratchRegister::Scratch0) as u8).checked_sub(1).unwrap_or(tapkvm_hid_proto::LAYOUT_RELATIVE);
    let shown = (watchdog.read_scratch(ScratchRegister::Scratch1) == update::SHOW).then(|| {
        // One time only: the next start is a normal one.
        watchdog.write_scratch(ScratchRegister::Scratch1, 0);
        let (a, b) = (watchdog.read_scratch(ScratchRegister::Scratch2), watchdog.read_scratch(ScratchRegister::Scratch3));
        (u64::from(a) | u64::from(b) << 32).to_le_bytes()
    });
    let text = shown.as_ref().map(update::shown_serial);
    let serial = text.as_ref().and_then(|t| core::str::from_utf8(t).ok()).unwrap_or("1");
    let mut bridge = Bridge::new(&bus, Setup { layout, chip: CHIP, version: VERSION, serial, shown });
    let rosc = RingOscillator::new(pac.ROSC).initialize();
    watchdog.start(HANG_MS.millis());
    loop {
        watchdog.feed();
        let now = (timer.get_counter().ticks() / 1000) as u32;
        let time = timer.get_counter().ticks();
        let status =
            bridge.poll(now, |buf| uart.read_raw(buf).unwrap_or(0), |frame| uart.write_full_blocking(frame), || random(&rosc, time));
        let _ = led.set_state(status.configured.into()); // can't fail on these chips
        if status.wake {
            bridge.bus().remote_wakeup();
        }
        let Some(leave) = status.leave else { continue };
        let (sign, value) = match leave {
            Leave::Restart(layout) => {
                watchdog.write_scratch(ScratchRegister::Scratch0, u32::from(layout) + 1);
                (0, 0)
            }
            Leave::Show(value) => (update::SHOW, u64::from_le_bytes(value)),
            Leave::Starter => (update::STAY, 0),
            Leave::Bootsel => {
                #[cfg(chip = "rp2040")]
                hal::rom_data::reset_to_usb_boot(0, 0);
                // To BOOTSEL, and do not return (datasheet of the RP2350, 5.4.8.24).
                #[cfg(chip = "rp2350")]
                hal::rom_data::reboot(0x0102, 10, 0, 0);
                #[cfg(chip = "rp2350")]
                (0, 0)
            }
        };
        watchdog.write_scratch(ScratchRegister::Scratch1, sign);
        watchdog.write_scratch(ScratchRegister::Scratch2, value as u32);
        watchdog.write_scratch(ScratchRegister::Scratch3, (value >> 32) as u32);
        // The restart switches the USB controller off: the source sees that the device is gone.
        watchdog.start(1.millis());
        loop {
            core::hint::spin_loop();
        }
    }
}

/// A random value: many bits of an oscillator that runs free, and the time, mixed.
fn random(rosc: &RingOscillator<Enabled>, time: u64) -> update::Nonce {
    let mut mix = Sha256::new();
    mix.update(time.to_le_bytes());
    for _ in 0..64 {
        let mut byte = 0u8;
        for _ in 0..8 {
            cortex_m::asm::delay(40);
            byte = byte << 1 | u8::from(rosc.get_random_bit());
        }
        mix.update([byte]);
    }
    let all = mix.finalize();
    core::array::from_fn(|i| all[i])
}
