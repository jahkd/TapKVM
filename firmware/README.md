# Firmware

Small programs for helper microcontrollers. They are not part of the Cargo
workspace (another target, their own lockfile). You do not need them to build
or run TapKVM itself.

## `tapkvm-hid-bridge`: a Raspberry Pi Pico as TapKVM's keyboard and mouse (D72)

For TapKVM boards whose USB ports cannot act as a keyboard (Pi 3, Pi 5, PCs). The
USB port of the Pico goes into the HDMI source, and three wires go to the TapKVM board.
Wiring and settings: [docs/HARDWARE.md](../docs/HARDWARE.md). Wire protocol:
[`crates/tapkvm-hid-proto`](../crates/tapkvm-hid-proto/src/lib.rs), shared with the
server.

**Status: compiles. Not run on a Pico yet.**

Build (this uses the toolchain of the project and adds the microcontroller target to it):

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
To put it on a Pico, hold **BOOTSEL** while you connect the Pico to your PC.
The Pico shows as a USB drive. Then do one of these steps:
copy a UF2 file onto that drive, made with `elf2uf2-rs`
(`cargo install elf2uf2-rs`, then `elf2uf2-rs <the ELF> bridge.uf2`),
or run `picotool load -x <the ELF>`.

The LED is on while the source recognises the Pico as a keyboard/mouse.

Arduino Nano RP2040 Connect: the same firmware, built with
`cargo build --release --features nano-rp2040-connect` (its pins marked RX and
TX, LED on GPIO6).

## `arduino/tapkvm_hid_bridge`: the same bridge for Arduino boards

One sketch for boards whose main chip has USB: ATmega32U4 (Leonardo, Micro,
Pro Micro), SAMD21 (Zero, MKR, Nano 33 IoT) and ESP32-S2/S3. Open
`firmware/arduino/tapkvm_hid_bridge/tapkvm_hid_bridge.ino` in the Arduino IDE, pick
the board, upload. On ESP32-S2/S3 set *Tools → USB Mode → USB-OTG (TinyUSB)*.

**Status: not compiled or run by the TapKVM project yet.** The sketch is C++
because the toolchain of these boards builds C++. It implements the protocol a
second time. The frame parser follows `tapkvm-hid-proto` line by line.

The sketch cannot work on an Uno, Mega, classic Nano, Nano Every, NodeMCU/Wemos
(ESP8266) or a plain ESP32 board. On these boards, the USB socket goes to a
USB-to-serial chip, so the board cannot show as a keyboard. The full table is in
[docs/HARDWARE.md](../docs/HARDWARE.md).

### Which TapKVM boards they work with (D134)

Any TapKVM board with a free 3.3 V serial port on its header, or a USB port for a
USB-serial cable. The board profiles suggest the header port, and *Settings → Remote
control* shows it:

- `/dev/serial0` on a Pi
- `/dev/ttyS6` on an Orange Pi 5 Plus
- `/dev/ttyS5` on an Orange Pi Zero 3
- `/dev/ttyTHS1` on a Jetson Orin Nano

The Rust firmware does not support the RP2350 (Pico 2) yet. The Arduino sketch can
possibly work there with the Earle Philhower core (not tested). A board that is a USB device
itself (Pi Zero W, Zero 2 W, Pi 4, Orange Pi Zero 3, BeagleBone Black, Khadas VIM3) needs no adapter.

### Other boards

The Rust firmware is about 100 lines. It has three parts: a serial port, three
USB HID interfaces with the descriptors from `tapkvm-hid-proto`, and the frame
parser from that crate. A port to another chip with native USB (STM32,
nRF52) keeps `tapkvm-hid-proto` and replaces the chip-specific setup.
The USB ID `1209:0001` is the pid.codes test ID. It is correct for a device
that you build for yourself.
