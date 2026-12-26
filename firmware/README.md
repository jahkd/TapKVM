# Firmware

Small programs for helper microcontrollers. They are not part of the Cargo
workspace (another target, their own lockfile). You do not need them to build
or run TapKVM itself.

## `tapkvm-hid-bridge`: a Raspberry Pi Pico as TapKVM's keyboard and mouse (D72)

For TapKVM boards whose USB ports cannot act as a keyboard (Pi 3, Pi 5, PCs). The
USB port of the Pico goes into the HDMI source, and three wires go to the TapKVM board.

- The drawing and the pins: [docs/WIRING.md](../docs/WIRING.md#raspberry-pi-pico-or-pico-2-instead-of-the-micro).
- Settings: [docs/HARDWARE.md](../docs/HARDWARE.md).
- Wire protocol: [`crates/tapkvm-hid-proto`](../crates/tapkvm-hid-proto/src/lib.rs), shared with the server

### Put it on a Pico or a Pico 2

You do not need to build it. Each [server release](https://github.com/jahkd/TapKVM/releases)
after 1.4.0 has one UF2 file for each board:

| Board | File |
|---|---|
| Raspberry Pi Pico, Pico W, and other RP2040 boards with the pins of a Pico | `tapkvm-hid-bridge-<version>-pico.uf2` |
| Raspberry Pi Pico 2, Pico 2 W | `tapkvm-hid-bridge-<version>-pico2.uf2` |

1. Hold **BOOTSEL** while you connect the board to your computer. A USB drive shows.
2. Copy the UF2 file to that drive. The board starts again by itself.

Do the same steps to install a newer version. A board does not accept the file of the other chip.
`SHA256SUMS` of the release has the checksum of each file.

The LED is on while the source recognises the Pico as a keyboard and mouse.

**Pico W and Pico 2 W:** their LED is on the wireless chip, so it stays off. The bridge
does not use the wireless chip. The pins, the USB port and the size of the flash that it
uses are the same as on the boards without wireless.

The firmware has only passed tests on a computer. It was not tested on these boards.

### Build it

```bash
scripts/build-firmware.sh
```

The files go to `dist/prod/firmware/`. The script adds the two Rust targets to the
toolchain of the project. `cargo xtask uf2` makes each file and checks it: the family of the chip, the
size, and the start code. `scripts/build-firmware.sh --check` also runs the tests and the lint checks.

`src/lib.rs` has the work of the bridge, the same for each chip. `src/main.rs` has only the setup of the chip.

Arduino Nano RP2040 Connect: the same firmware with another flash chip and LED pin (GPIO6).
There is no release file for it. Build the program and make the UF2 file:

```bash
source scripts/rust-env.sh
```

```bash
rustup target add thumbv6m-none-eabi
```

```bash
(cd firmware/tapkvm-hid-bridge && cargo build --release --target thumbv6m-none-eabi --features nano-rp2040-connect)
```

```bash
cargo xtask uf2 make pico "$CARGO_TARGET_DIR/thumbv6m-none-eabi/release/tapkvm-hid-bridge" bridge.uf2
```

The licence texts of its parts are in `tapkvm-hid-bridge-<version>-licenses.txt`, in the same release as the UF2 files.

## `arduino/tapkvm_hid_bridge`: the same bridge for Arduino boards

One sketch for boards whose main chip has USB: ATmega32U4 (Leonardo, Micro,
Pro Micro), SAMD21 (Zero, MKR, Nano 33 IoT) and ESP32-S2/S3. Open
`firmware/arduino/tapkvm_hid_bridge/tapkvm_hid_bridge.ino` in the Arduino IDE, pick
the board, upload. On ESP32-S2/S3 set *Tools → USB Mode → USB-OTG (TinyUSB)*.

The sketch is C++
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

A board that is a USB device
itself (Zero 2 W, Pi 4, Orange Pi Zero 3, BeagleBone Black, Khadas VIM3) needs no adapter.

### Other boards

A port to another chip with native USB (STM32, nRF52) keeps `src/lib.rs` and
`tapkvm-hid-proto`. It needs a chip setup such as the one in `src/main.rs`: a serial port, a USB bus
for the `usb-device` crate, and an LED.
The USB ID `1209:0001` is the pid.codes test ID. It is correct for a device
that you build for yourself.
