# Firmware

Small programs for helper microcontrollers. They are not part of the Cargo
workspace (another target, their own lockfile); nothing here is needed to build
or run TapKVM itself.

## `tapkvm-hid-bridge`: a Raspberry Pi Pico as TapKVM's keyboard and mouse (D72)

For TapKVM boards whose USB ports can't act as a keyboard (Pi 3, Pi 5, PCs). The
Pico's USB port goes into the HDMI source; three wires go to the TapKVM board.
Wiring and settings: [docs/HARDWARE.md](../docs/HARDWARE.md). Wire protocol:
[`crates/tapkvm-hid-proto`](../crates/tapkvm-hid-proto/src/lib.rs), shared with the
server.

**Status: compiles; never run on a Pico.**

Build (uses the project's own toolchain; adds the microcontroller target to it):

```bash
source scripts/rust-env.sh
```

```bash
rustup target add thumbv6m-none-eabi
```

```bash
cd firmware/tapkvm-hid-bridge && cargo build --release
```

The result is `$CARGO_TARGET_DIR/thumbv6m-none-eabi/release/tapkvm-hid-bridge` (`~/.cache/tapkvm/target/…` after `source scripts/rust-env.sh`) (an ELF file).
To put it on a Pico, hold **BOOTSEL** while plugging the Pico into your PC (it
appears as a USB drive), then either copy a UF2 file onto that drive, made with
`elf2uf2-rs` (`cargo install elf2uf2-rs`, then `elf2uf2-rs <the ELF> bridge.uf2`),
or run `picotool load -x <the ELF>`.

The LED is on while the source has recognised the Pico as a keyboard/mouse.

Arduino Nano RP2040 Connect: the same firmware, built with
`cargo build --release --features nano-rp2040-connect` (its pins marked RX and
TX; LED on GPIO6).

## `arduino/tapkvm_hid_bridge`: the same bridge for Arduino boards

One sketch for boards whose main chip has USB: ATmega32U4 (Leonardo, Micro,
Pro Micro), SAMD21 (Zero, MKR, Nano 33 IoT) and ESP32-S2/S3. Open
`firmware/arduino/tapkvm_hid_bridge/tapkvm_hid_bridge.ino` in the Arduino IDE, pick
the board, upload. On ESP32-S2/S3 set *Tools → USB Mode → USB-OTG (TinyUSB)*.

**Status: not compiled or run by the TapKVM project yet.** It is C++ because that
is what these boards' toolchain builds, and it implements the protocol a second
time; the frame parser follows `tapkvm-hid-proto` line by line.

It can't work on an Uno, Mega, classic Nano, Nano Every, NodeMCU/Wemos
(ESP8266) or a plain ESP32 board: their USB socket goes to a USB-to-serial
chip, so the board can never appear as a keyboard. The full table is in
[docs/HARDWARE.md](../docs/HARDWARE.md).

### Other boards

The Rust firmware is about 100 lines around three things: a serial port, three
USB HID interfaces with the descriptors from `tapkvm-hid-proto`, and the frame
parser from the same crate. A port to another chip with native USB (STM32,
nRF52) keeps `tapkvm-hid-proto` and replaces the chip-specific setup.
The USB ID `1209:0001` is the pid.codes test ID: fine for a device you build
for yourself.
