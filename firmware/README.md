# Firmware: a small board as the keyboard and mouse of the HDMI source

Some TapKVM boxes have no USB port that can act as a keyboard (Pi 3, Pi 5, PCs). They use a
small helper board (D72). Its USB port goes into the HDMI source, and its serial pins go to
the box. You do not need this folder to build or run TapKVM itself.

| Your board | Use |
|---|---|
| Raspberry Pi Pico, Pico W, and other RP2040 boards with the pins of a Pico | the file `tapkvm-hid-bridge-<version>-pico.uf2` |
| Raspberry Pi Pico 2, Pico 2 W | the file `tapkvm-hid-bridge-<version>-pico2.uf2` |
| Arduino Leonardo, Micro, Pro Micro (ATmega32U4), Zero, MKR, Nano 33 IoT (SAMD21), ESP32-S2 and ESP32-S3 | [the Arduino sketch](#arduino-boards) |
| Arduino Nano RP2040 Connect | [your own build](#arduino-nano-rp2040-connect) |
| Arduino Uno, Mega, classic Nano, Nano Every, NodeMCU or Wemos (ESP8266), plain ESP32 | not possible: their USB socket goes to a serial chip |

- Wires and pins: [docs/WIRING.md](../docs/WIRING.md#raspberry-pi-pico-or-pico-2-instead-of-the-micro).
- Settings, and all adapters: [docs/HARDWARE.md](../docs/HARDWARE.md#boards-without-a-usb-device-port-an-external-keyboardmouse-adapter-d72).

## Pico and Pico 2

The UF2 files are in each [server release](https://github.com/jahkd/TapKVM/releases) from 1.5.0.

1. Hold **BOOTSEL** while you connect the board to your computer. A USB drive shows.
2. Copy the UF2 file to that drive. The board starts again by itself.

Do the same steps to install a newer version. A board does not accept the file of the other chip.
`SHA256SUMS` of the release has the checksum of each file.

The LED is on while the source recognises the board as a keyboard and mouse. On a Pico W and a
Pico 2 W, the LED is on the wireless chip, which the firmware does not use. Thus it stays off.

## Arduino boards

1. Open `firmware/arduino/tapkvm_hid_bridge/tapkvm_hid_bridge.ino` in the Arduino IDE.
2. Select the board. On ESP32-S2 and ESP32-S3, set *Tools → USB Mode → USB-OTG (TinyUSB)*.
3. Upload.

## The serial port of the box

Use a free 3.3 V serial port on the header of the box, or a USB-serial cable (D134).
*Settings → Remote control* suggests the port of the board. Examples:

| Box | Port |
|---|---|
| Raspberry Pi | `/dev/serial0` |
| Orange Pi 5 Plus | `/dev/ttyS6` |
| Orange Pi Zero 3 | `/dev/ttyS5` |
| Jetson Orin Nano | `/dev/ttyTHS1` |

A box that is a USB device itself (Zero 2 W, Pi 4, Orange Pi Zero 3, BeagleBone Black, Khadas VIM3)
needs no adapter.

## Build the Pico firmware

```bash
scripts/build-firmware.sh            # the UF2 files, in dist/prod/firmware/
scripts/build-firmware.sh --check    # format, tests and lint
```

The script adds the Rust targets to the toolchain of the project. `cargo xtask uf2` makes each file
and checks the family of the chip, the size and the start code. The firmware is not in the Cargo
workspace and has its own lockfile. The licence texts of its parts are in
`tapkvm-hid-bridge-<version>-licenses.txt` in the release.

### Arduino Nano RP2040 Connect

This board has another flash chip and LED pin (GPIO6). Build its file from the project folder:

```bash
source scripts/rust-env.sh
rustup target add thumbv6m-none-eabi
(cd firmware/tapkvm-hid-bridge && cargo build --release --target thumbv6m-none-eabi --features nano-rp2040-connect)
cargo xtask uf2 make pico "$CARGO_TARGET_DIR/thumbv6m-none-eabi/release/tapkvm-hid-bridge" bridge.uf2
```

## Change the code, or add a board

- [`crates/tapkvm-hid-proto`](../crates/tapkvm-hid-proto/src/lib.rs) has the wire protocol. The server uses it too.
- `tapkvm-hid-bridge/src/lib.rs` has the work of the bridge, the same for each chip. `src/main.rs`
  has only the setup of the chip.
- The Arduino sketch is C++, because the tools of these boards build C++. It has the protocol a
  second time, and its frame parser follows `tapkvm-hid-proto` line by line. Change both together.
- Another chip with native USB (STM32, nRF52) needs its own chip setup: a serial port, a USB bus
  for the `usb-device` crate, and an LED.
- The USB ID `1209:0001` is the test ID of pid.codes. It is correct for a device that you build for yourself.
