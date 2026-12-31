//! The starter program of the TapKVM HID bridge: the setup of the chip (DECISIONS.md D248).
//! What it does is in `lib.rs`, the same for every chip.
//!
//! It has the first 128 kB of the flash, and no update writes there: `Chip` adds the offset of a
//! place for firmware to each address. The start of the flash thus stays valid. Without a valid
//! start, the boot ROM would show its USB drive to the source.
//!
//! The USB controller stays in reset here. Only the firmware switches it on.
#![no_std]
#![no_main]

use panic_halt as _;
#[cfg(chip = "rp2350")]
use rp235x_hal as hal;
#[cfg(chip = "rp2040")]
use rp2040_hal as hal;

use hal::Clock;
use hal::fugit::{ExtU32, RateExtU32};
use hal::gpio::{FunctionUart, PullUp};
use hal::pac;
use hal::rosc::{Enabled, RingOscillator};
use hal::uart::{DataBits, StopBits, UartConfig, UartPeripheral};
use hal::watchdog::ScratchRegister;
use sha2::{Digest, Sha256};
use tapkvm_hid_proto::{BAUD, update};
use tapkvm_hid_starter::{Flash, IMAGE_AT, KEYS, PAGE, Receiver, SLOT_LEN, Slot, load};

#[cfg(all(chip = "rp2350", feature = "nano-rp2040-connect"))]
compile_error!("the Arduino Nano RP2040 Connect has an RP2040: build it for thumbv6m-none-eabi");

/// Second-stage bootloader for the board's flash chip.
#[cfg(all(chip = "rp2040", not(feature = "nano-rp2040-connect")))]
#[unsafe(link_section = ".boot2")]
#[used]
pub static BOOT2_FIRMWARE: [u8; 256] = rp2040_boot2::BOOT_LOADER_W25Q080;
/// Arduino Nano RP2040 Connect: the generic loader works with its flash chip.
#[cfg(all(chip = "rp2040", feature = "nano-rp2040-connect"))]
#[unsafe(link_section = ".boot2")]
#[used]
pub static BOOT2_FIRMWARE: [u8; 256] = rp2040_boot2::BOOT_LOADER_GENERIC_03H;
/// The RP2350 has no second-stage bootloader. Its boot ROM reads this block.
#[cfg(chip = "rp2350")]
#[unsafe(link_section = ".start_block")]
#[used]
pub static IMAGE_DEF: hal::block::ImageDef = hal::block::ImageDef::secure_exe();

#[cfg(chip = "rp2040")]
const CHIP: u8 = update::CHIP_RP2040;
#[cfg(chip = "rp2350")]
const CHIP: u8 = update::CHIP_RP2350;
const XTAL_HZ: u32 = 12_000_000;
/// The flash as the processor reads it.
const FLASH_AT: usize = 0x1000_0000;
const SECTOR: usize = 4096;
/// A server that waits for the starter speaks in this time after the start, ms.
const LISTEN_MS: u32 = 100;
/// A starter that hangs for this long starts again. The longest work without a pause is the
/// write of one place for firmware, and `Chip` feeds the watchdog in it.
const HANG_MS: u32 = 8_000;

struct Chip;

impl Flash for Chip {
    fn read(&self, slot: Slot, out: &mut [u8]) {
        let len = out.len().min(SLOT_LEN);
        // SAFETY: the place is in the flash, which the processor reads as memory. `work` below
        // ends before this runs again.
        let from = unsafe { core::slice::from_raw_parts((FLASH_AT + slot.offset()) as *const u8, len) };
        out[..len].copy_from_slice(from);
    }

    fn erase(&mut self, slot: Slot) {
        for at in (0..SLOT_LEN).step_by(SECTOR) {
            feed();
            work((slot.offset() + at) as u32, None);
        }
    }

    fn write(&mut self, slot: Slot, at: usize, data: &[u8]) {
        for (n, page) in data.as_chunks::<PAGE>().0.iter().enumerate() {
            let at = at + n * PAGE;
            if at + PAGE > SLOT_LEN {
                return;
            }
            feed();
            work((slot.offset() + at) as u32, Some(page));
        }
    }
}

/// Give the watchdog its full time again.
fn feed() {
    // SAFETY: one write to a register. The RP2040 counts down by 2 each microsecond (RP2040-E1).
    unsafe { (*pac::WATCHDOG::ptr()).load().write(|w| w.bits(HANG_MS * if cfg!(chip = "rp2040") { 2_000 } else { 1_000 })) };
}

/// Erase one sector, or write one page.
fn work(at: u32, page: Option<&[u8; PAGE]>) {
    let rom = Rom {
        connect: hal::rom_data::connect_internal_flash::ptr(),
        exit_xip: hal::rom_data::flash_exit_xip::ptr(),
        erase: hal::rom_data::flash_range_erase::ptr(),
        program: hal::rom_data::flash_range_program::ptr(),
        flush: hal::rom_data::flash_flush_cache::ptr(),
        enter_xip: hal::rom_data::flash_enter_cmd_xip::ptr(),
    };
    let data = page.map_or(core::ptr::null(), |p| p.as_ptr());
    // SAFETY: `at` is in a place for firmware and whole, `data` is null or a page in the RAM.
    // No interrupt and no other core runs.
    cortex_m::interrupt::free(|_| unsafe { in_ram(&rom, at, data) });
}

/// The functions of the boot ROM, found before the flash stops.
struct Rom {
    connect: unsafe extern "C" fn(),
    exit_xip: unsafe extern "C" fn(),
    erase: unsafe extern "C" fn(u32, usize, u32, u8),
    program: unsafe extern "C" fn(u32, *const u8, usize),
    flush: unsafe extern "C" fn(),
    enter_xip: unsafe extern "C" fn(),
}

/// The flash gives no code while it erases or writes: this function is in the RAM, and it calls
/// only the boot ROM.
#[unsafe(link_section = ".data.in_ram")]
#[inline(never)]
unsafe fn in_ram(rom: &Rom, at: u32, data: *const u8) {
    // SAFETY: the order is that of the datasheets (RP2040 2.8.3.1.3, RP2350 5.4.4).
    unsafe {
        (rom.connect)();
        (rom.exit_xip)();
        if data.is_null() {
            (rom.erase)(at, SECTOR, 1 << 16, 0xD8);
        } else {
            (rom.program)(at, data, PAGE);
        }
        (rom.flush)();
        (rom.enter_xip)();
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

#[hal::entry]
fn main() -> ! {
    let mut pac = pac::Peripherals::take().unwrap();
    let mut watchdog = hal::Watchdog::new(pac.WATCHDOG);
    let wanted = watchdog.read_scratch(ScratchRegister::Scratch1) == update::STAY;
    if wanted {
        watchdog.write_scratch(ScratchRegister::Scratch1, 0);
    }
    let clocks = hal::clocks::init_clocks_and_plls(XTAL_HZ, pac.XOSC, pac.CLOCKS, pac.PLL_SYS, pac.PLL_USB, &mut pac.RESETS, &mut watchdog)
        .ok()
        .unwrap();
    watchdog.start(HANG_MS.millis());
    #[cfg(chip = "rp2040")]
    let timer = hal::Timer::new(pac.TIMER, &mut pac.RESETS, &clocks);
    #[cfg(chip = "rp2350")]
    let timer = hal::Timer::new_timer0(pac.TIMER0, &mut pac.RESETS, &clocks);
    let rosc = RingOscillator::new(pac.ROSC).initialize();
    let sio = hal::Sio::new(pac.SIO);
    let pins = hal::gpio::Pins::new(pac.IO_BANK0, pac.PADS_BANK0, sio.gpio_bank0, &mut pac.RESETS);
    // The same pins as the firmware, and the same pull-up first (firmware/tapkvm-hid-bridge/src/main.rs).
    let rx = pins.gpio1.into_pull_type::<PullUp>().into_function::<FunctionUart>();
    let tx = pins.gpio0.into_function::<FunctionUart>();
    let uart = UartPeripheral::new(pac.UART0, (tx, rx), &mut pac.RESETS)
        .enable(UartConfig::new(BAUD.Hz(), DataBits::Eight, None, StopBits::One), clocks.peripheral_clock.freq())
        .unwrap();

    // SAFETY: this RAM is outside of the RAM of this program (memory-*.x), and only this
    // reference uses it.
    let ram = unsafe { core::slice::from_raw_parts_mut(IMAGE_AT as *mut u8, update::MAX_IMAGE) };
    let newest = load(&Chip, CHIP, &KEYS, ram);
    let ms = || (timer.get_counter().ticks() / 1000) as u32;
    let start = ms();
    let mut receiver = Receiver::new(Chip, ram, CHIP, &KEYS, newest, start);
    loop {
        feed();
        let now = ms();
        if !receiver.asked() && !wanted && newest.is_some() && now.wrapping_sub(start) >= LISTEN_MS {
            run();
        }
        if receiver.given_up(now) {
            restart(&mut watchdog);
        }
        let mut buf = [0u8; 32];
        let n = uart.read_raw(&mut buf).unwrap_or(0);
        for b in &buf[..n] {
            let time = timer.get_counter().ticks();
            if receiver.byte(now, *b, || random(&rosc, time), |frame| uart.write_full_blocking(frame)).restart {
                // The answer goes out first.
                while uart.uart_is_busy() {}
                restart(&mut watchdog);
            }
        }
    }
}

/// Run the firmware that [`load`] checked in the RAM. Nothing changed that RAM since then.
fn run() -> ! {
    let vectors = (IMAGE_AT + update::BODY) as *const u32;
    // SAFETY: the signature of the image is good, thus it is a program for this chip that starts
    // with its vector table. No interrupt is on. The firmware sets up the chip again.
    unsafe {
        (*cortex_m::peripheral::SCB::PTR).vtor.write(vectors as u32);
        // The limit of this program's stack is not the limit of the next one.
        #[cfg(chip = "rp2350")]
        cortex_m::register::msplim::write(0);
        cortex_m::asm::bootload(vectors)
    }
}

/// Start the chip again: a clean start for the firmware that is new now.
fn restart(watchdog: &mut hal::Watchdog) -> ! {
    watchdog.start(1.millis());
    loop {
        core::hint::spin_loop();
    }
}
