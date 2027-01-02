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

- Wires and pins: [docs/WIRING.md](../docs/WIRING.md#raspberry-pi-pico-or-pico-2).
- Settings, and all adapters: [docs/HARDWARE.md](../docs/HARDWARE.md#boards-without-a-usb-device-port-an-external-keyboardmouse-adapter-d72).

## Pico and Pico 2

The UF2 files are in each [server release](https://github.com/jahkd/TapKVM/releases) from 1.5.0.

1. Hold **BOOTSEL** while you connect the board to your computer. A USB drive shows.
2. Copy the UF2 file to that drive. The board starts again by itself.

A board does not accept the file of the other chip. `SHA256SUMS` of the release has the checksum of
each file.

### Update from TapKVM

From firmware 1.7.1, the button is necessary only for the first installation. The file has two
programs: a starter program that stays, and the firmware (D248). TapKVM sends new firmware over the
serial wires, and the Pico stays in the USB port of the source.

1. Connect all three wires. The wire from GP0 (pin 1) to the RX pin of the box is necessary.
2. Open *Settings → Remote control*. The line *Firmware of the Pico* shows the version on the board.
3. Select *Update*. It takes less than a minute, and the source sees the keyboard and the mouse go away
   and come back.

The command line does the same: `sudo tapkvm-server admin kvm firmware --update`.

To get the newest firmware from GitHub, or to install the same version again (D275):

1. Open *System → Maintenance → Pico firmware*.
2. Select *Check now*. The card shows the version on the board, the one of TapKVM, and the newest one.
3. Select *Install* or *Reinstall*. TapKVM takes the file for the connected board and checks its signature.

On the command line, use `sudo tapkvm-server admin kvm firmware --github`. The card also has links to the
files for the first installation with the button.

- A power cut does no harm: the old firmware stays until the new one is checked.
- The Pico runs only firmware with the signature of a TapKVM release, and it refuses an older version.
- Firmware from before 1.7.1 needs the button one more time.
- To open the USB drive without the button, connect the Pico to a USB port of the box. Then select
  *Open its USB drive*, or use `--bootsel`. This does not work while the Pico is in the source.

The LED is on while the source recognises the board as a keyboard and mouse. On a Pico W and a
Pico 2 W, the LED is on the wireless chip, which the firmware does not use. Thus it stays off.

## Arduino boards

1. Open `tapkvm-hid-bridge-<version>-arduino.ino` of the [server release](https://github.com/jahkd/TapKVM/releases) in the Arduino IDE. The IDE asks to put it into a folder of the same name. In the source, the file is `firmware/arduino/tapkvm_hid_bridge/tapkvm_hid_bridge.ino`.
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
and checks the family of the chip, the size and the start code. The two programs are not in the Cargo
workspace, and each has its own lockfile. `firmware/signed/` has the signed firmware of the release.
`--sign` makes it again with the release key, and is a step of the maintainer. The licence texts of its parts are in
`tapkvm-hid-bridge-<version>-licenses.txt` in the release.

### Arduino Nano RP2040 Connect

This board has another flash chip, thus it needs its own starter program. The signed firmware is the
one of the Pico. Its LED stays off. Build the file from the project folder:

```bash
source scripts/rust-env.sh
rustup target add thumbv6m-none-eabi
(cd firmware/tapkvm-hid-starter && cargo build --release --target thumbv6m-none-eabi --features nano-rp2040-connect)
cargo xtask uf2 make pico "$CARGO_TARGET_DIR/thumbv6m-none-eabi/release/tapkvm-hid-starter" bridge.uf2
```

## Change the code, or add a board

- [`crates/tapkvm-hid-proto`](../crates/tapkvm-hid-proto/src/lib.rs) has the wire protocol. The server uses it too.
- `tapkvm-hid-bridge/src/lib.rs` has the work of the bridge, the same for each chip. `src/main.rs`
  has only the setup of the chip.
- `tapkvm-hid-starter` runs only firmware with a signature of a key in `deploy/update-keys/`. To try a
  change on your own board, make a key with `cargo xtask release-key` and put its public part there.
  Then sign with `scripts/build-firmware.sh --sign`, and install the new file with the button.
- The Arduino sketch is C++, because the tools of these boards build C++. It has the protocol a
  second time, and its frame parser follows `tapkvm-hid-proto` line by line. Change both together. `arduino/test/run.sh` tests
  the sketch on a PC with a pretend board.
- Another chip with native USB (STM32, nRF52) needs its own chip setup: a serial port, a USB bus
  for the `usb-device` crate, and an LED.
- The USB ID `1209:0001` is the test ID of pid.codes. It is correct for a device that you build for yourself.
