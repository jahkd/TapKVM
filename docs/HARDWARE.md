# Hardware support

This page tells which boards and capture devices TapKVM runs on, and what is
tested. It also tells how to add a new board. Design rationale:
`DECISIONS.md` D46 (what the Pi Zero W on Raspberry Pi OS Trixie needed) and
D47 (other boards).

## Compatibility

"Tested" means that TapKVM encoded video on that hardware. The Pi Zero W also
captured it from HDMI. The PC tests used a test source
([GPU encoder test](#gpu-encoder-test-d48)). The
other hardware uses the same code paths, written from the documented names of
the drivers and GStreamer elements. Reports (pass or fail, with the output of
`scripts/pi-check.sh`) are welcome.

| Board | CPU / build target | HDMI capture | H.264 encoder | Remote keyboard/mouse (D44) | Status |
|---|---|---|---|---|---|
| Pi Zero W (to 1.3.2 only, D194) | ARMv6 | C790 (TC358743, CSI) or USB grabber | Pi hardware (`v4l2h264enc`) | yes (USB data port) | **Tested** on Raspberry Pi OS Trixie (32-bit): 720p60 capture → hardware encode |
| Pi Zero 2 W | ARMv7 / ARM64 · `armv7-…` on 32-bit OS, `aarch64-…` on 64-bit | C790 or USB grabber | Pi hardware | yes (USB data port) | Same encoder and capture path as the Zero W / Pi 3 |
| Pi 2 / 3 / 3B+ | ARMv7 / ARM64 | C790 or USB grabber | Pi hardware | no (no device-mode port) | Same path as the Zero W |
| Pi 4 | ARM64 / ARMv7 | C790 or USB grabber | Pi hardware | yes, on the USB-C power port (needs a USB-C power/data splitter) | From documentation |
| Pi 5 | ARM64 | C790 (on cam0/cam1, media-controller capture, D42) or USB grabber | **software** x264 (the Pi 5 has no H.264 encoder) | no | From documentation |
| Rockchip RK3588 / RK3568 / RK3566 (Radxa Rock 5B, Orange Pi 5 / 5 Plus, …) | ARM64 · `aarch64-unknown-linux-musl` | **built-in HDMI input** (`hdmirx`, RK3588 boards that have one) or USB grabber | Rockchip MPP (`mpph264enc`, vendor images with gstreamer-rockchip), else a V4L2 encoder, else software | yes on its USB OTG port once that is in peripheral/OTG mode (board device tree) | From documentation |
| RISC-V (VisionFive 2, Milk-V, …) | RISC-V 64 · `riscv64gc-unknown-linux-musl` | USB grabber | V4L2 hardware encoder if the kernel exposes one, else software | only with a USB OTG/device port in peripheral mode | From documentation |
| x86-64 PC with **NVIDIA** GPU | `x86_64-unknown-linux-musl` | USB grabber | **NVENC** (`nvh264enc`) | no | **Tested** (RTX 4070 SUPER, GStreamer 1.28): TapKVM's pipeline, 1080p30, every frame decodes |
| x86-64 PC with **AMD** GPU / Ryzen graphics | same | USB grabber | **VA-API** (`vah264enc`, Mesa radeonsi) | no | **Tested** (Ryzen 7600 graphics, Mesa 26.2): TapKVM's pipeline, 1080p30, every frame decodes |
| x86-64 PC with **Intel** graphics | same | USB grabber | VA-API (`vah264enc`, or `vah264lpenc` on newer chips), else Quick Sync (`qsvh264enc`) | no | From documentation |
| x86-64 without a usable GPU | same | USB grabber | software x264 | no | Tested (Docker CI, and on the PC above) |
| NVIDIA Jetson (ARM) | ARM64 | USB grabber or CSI bridge | `nvv4l2h264enc` (NVMM memory through `nvvidconv`) | depends on the carrier board | From documentation |
| NXP i.MX 8M Plus boards | ARM64 | USB grabber | NXP VPU (`vpuenc_h264`) | depends on the board | From documentation |

**Board profiles added in 1.0.11 (D134).** We wrote them from the mainline
device trees, vendor kernels and vendor documentation. Reports
are welcome ([boards/README.md](../boards/README.md)).

| Board | CPU | HDMI capture | H.264 encoder | Remote keyboard/mouse | Suggested GPIO pins / UART |
|---|---|---|---|---|---|
| Orange Pi 5 / 5 Pro | RK3588S, ARM64 | USB grabber | MPP on vendor kernels, else x264 | adapter | 5: header pins 7/22/26, UART `/dev/ttyS0` |
| Orange Pi 5 Plus | RK3588, ARM64 | **built-in HDMI input** (mainline, vendor kernels need the `rk3588-hdmirx` overlay) | MPP on vendor kernels | adapter | pins 11/13/15, `/dev/ttyS6` |
| Orange Pi 3B | RK3566, ARM64 | USB grabber | MPP on vendor kernels | adapter | — |
| Orange Pi Zero 3 | H618, ARM64 | USB grabber | x264 (no encoder) | **yes, USB-C** (also power) | pins 16/18/22, `/dev/ttyS5` |
| Radxa ZERO 3W / 3E | RK3566, ARM64 | USB grabber | MPP on Radxa OS | with Radxa's `rk3568-dwc3-peripheral` overlay | pins 16/18/22 |
| Radxa ROCK 5A / 5C | RK3588S, ARM64 | USB grabber | MPP on Radxa OS | adapter | pins 16/18/22 |
| Libre Computer Le Potato / Sweet Potato | S905X, ARM64 or 32-bit | USB grabber | x264 | adapter | pins 16/18/22 |
| NVIDIA Jetson Orin Nano (Super) | Tegra234, ARM64 | USB grabber | **x264: the Orin Nano has no encoder** | USB-C after disabling NVIDIA's own gadget service | pins 29/31/33, `/dev/ttyTHS1` |
| BeagleBone Black | AM3358, ARMv7 (one core) | USB grabber | x264, low limits | **yes, mini-USB** | — |
| BeagleY-AI | AM67A, ARM64 | USB grabber | x264 | adapter | — |
| ODROID-C4 / N2 / N2+ | S905X3 / S922X, ARM64 | USB grabber | x264 | adapter | pins 16/18/22 |
| Khadas VIM3 | A311D, ARM64 | USB grabber | x264 | **yes, USB-C** | — |
| NanoPi R6S | RK3588S, ARM64 | USB grabber | MPP on FriendlyElec images | adapter (no GPIO header) | — |
| StarFive VisionFive 2 | JH7110, RISC-V | USB grabber | x264, low limits | adapter | — |
| Raspberry Pi 400 / 500 | Pi 4 / Pi 5 in a keyboard | **USB grabber only** (no camera connector) | Pi 400: Pi hardware, Pi 500: x264 | adapter | pins 11/13/15, `/dev/serial0` |
| N100-class mini PCs | x86-64 | USB grabber | VA-API / Quick Sync | adapter | — |

**Capture device `auto` (D134).** TapKVM selects the capture node itself. It
tries a CSI or HDMI receiver first (unicam, rp1-cfe, hdmirx, rkcif, Jetson,
i.MX, Allwinner), then a USB grabber. It skips codec, ISP and metadata nodes.
A USB grabber can send MJPEG or raw YUYV/NV12. TapKVM uses the own sound card
of the grabber for sound.

**GPUs vs. video engines.** On PCs, the H.264 encoder is part of the graphics
card (NVIDIA NVENC, AMD VCN, Intel Quick Sync). On ARM boards, the GPU (Mali,
Adreno, PowerVR…) cannot encode video. A separate video engine (VPU) does
this, and `mpph264enc`, `v4l2h264enc`, `nvv4l2h264enc` and `vpuenc_h264`
control it. **Vulkan Video** (`vulkanh264enc`) is supported only when you
select it with `[video] encoder = "vulkan"`. With GStreamer 1.28 on an RTX
4070, it ignored the bitrate and crashed at the end of the stream (D48).

**Frame rate limits** (`input.rs`, `fps_cap_1080`): with the C790, 1080p has
a limit of 30 fps (its two CSI lanes, D3/D45). The stream also
has a fixed limit for all encoders (`fps_cap_for_height` in `quality.rs`).
Pictures higher than 720 lines have at most 30 fps. 720p and below can run at
the rate of the source, up to 60 fps. The board profile can set lower limits
(`max_fps_1080`, `max_fps`).

## How TapKVM picks the hardware

At every start, the video supervisor (`input.rs`) asks `pipeline/` (`backend.rs`, `encoder.rs`) for these items:

1. **Capture backend** (`detect_backend`), from `v4l2-ctl --info` of
   `[video] device` (default `/dev/video0`):
   - `unicam`, `rp1-cfe` or `tc358743` → **`tc358743`**: TapKVM writes its own
     EDID (D45), reads and sets the DV timings, and captures UYVY.
   - `hdmirx` (Rockchip `snps_hdmirx` mainline, `rk_hdmirx` vendor) →
     **`hdmirx`**: DV timings as for the C790. But TapKVM keeps the own EDID
     of the board, and reads the pixel format from the device
     (`NV12`/`NV16`/`NV24`/`BGR`…).
   - a CSI receiver of a different SoC with a TC358743 bridge (`rkcif`, Jetson,
     i.MX, Allwinner) → **`tc358743`**.
   - all other devices → **`uvc`** (USB grabber, MJPEG or raw).
   - no device → TapKVM waits for one, and the dashboard shows this. The `test`
     pattern is only for `backend = "test"`.

   To force one backend, use `[video] backend = "tc358743" | "hdmirx" | "uvc" | "test"`.
2. **Encoder** (`detect_encoder`): the first one whose GStreamer element is
   available.
   - The order: `v4l2h264enc` (Pi and other V4L2 stateful encoders) →
     `mpph264enc` (Rockchip) → `nvv4l2h264enc` (Jetson) → `vpuenc_h264`
     (i.MX) → `nvh264enc` (NVIDIA) → `vah264enc` / `vah264lpenc` (AMD,
     Intel) → `qsvh264enc` (Intel) → `x264enc` → `openh264enc`.
   - Vulkan only on request.
   - GStreamer registers the V4L2 and GPU elements only when the hardware
     (and its driver) is there. Thus "installed" means "this machine has one".
   - To force one encoder, use `[video] encoder =` `"v4l2"`, `"mpp"`,
     `"jetson"`, `"imx"`, `"nvenc"`, `"va"`, `"valp"`, `"qsv"`, `"vulkan"`,
     `"x264"` or `"openh264"`.
   - VA-API hidden? If `LIBVA_DRIVER_NAME=nvidia` is set (the VA *decode*
     driver of NVIDIA), GStreamer cannot see the AMD/Intel encoder. The
     TapKVM service does not set it. Check `vainfo` as the `tapkvm` user.
   - NVIDIA: install the proprietary driver (it supplies
     `libnvidia-encode`). Nothing else is necessary.
3. **Capture format**: for `tc358743`/`hdmirx`, TapKVM reads the colorimetry
   with `v4l2-ctl --get-fmt-video` after it sets the timings. For `hdmirx`,
   it also reads the pixel format. It pins them in the GStreamer caps.
4. **Software fallback**: a *hardware* encoder can make the pipeline fail 8
   times in a row (two full recovery rounds). TapKVM then changes to
   `x264enc` (or `openh264enc`) until the next restart, and logs an error.
   The dashboard shows the encoder as e.g. `x264 (fallback)`. On a Zero 2 W,
   this gives a low frame rate, but a picture instead of none.

`scripts/pi-check.sh` shows the same decisions on all boards. On non-Pi
boards, it lists the capture devices and the encoder that TapKVM would use.

### What this device can do (D142)

The server examines the hardware itself, and does not trust the board
profile (`capabilities.rs`). It looks for these parts:
- a USB device controller for the keyboard/mouse gadget (`/sys/class/udc`)
- a capture device (a video4linux node that captures)
- an H.264 encoder in GStreamer (hardware first)
- a sound card (ALSA)
- Wi-Fi that can be an access point (for the setup hotspot).

It examines them at start-up, and again when a page asks
(`GET /api/capabilities`). It also does this on kernel device events and every
minute. Thus it finds a grabber or adapter that you connect later, without a
restart. It examines the encoder only one time, in the background. The board
profile only selects defaults.

A missing part has a reason. The card that needs the part does not hide the
option. It shows "Not available on this hardware: <reason>". These cards are
in Settings → Remote control → Remote control (keyboard/mouse), and in
Settings → Video & audio → Video quality and Audio. If you turn on the USB
keyboard/mouse without a device controller, TapKVM refuses with
`missing_hardware` and the same reason (docs/PROTOCOL.md). The root helper
also checks the controller itself.

## What Raspberry Pi OS Trixie needed on the Zero W (D46)

Found on the first real install (kernel 6.18, GStreamer 1.26.2,
v4l2-ctl 1.30.1). Each one stopped video completely:

| Symptom | Cause | Fix |
|---|---|---|
| "no HDMI signal" although the source was on | `v4l2-ctl --fix-edid-checksums` no longer exists, so the EDID was never written | dropped the option (`edid.rs` computes the checksums) |
| `Device wants bt601 colorimetry` | the C790 reports SMPTE 170M, but GStreamer negotiated a different value | colorimetry read from the device and pinned in the caps |
| `Failed enabling i/p port, ret -3` (kernel), `Failed to process frame` | the firmware rejects **CBR** (`video_bitrate_mode=1`). Without a level in the caps, GStreamer 1.26 also selects a level that the firmware rejects | VBR (default) with the bitrate target. Profile/level only in the output caps (`level=4, profile=high`) |

How we found the causes (you can use the same method for other boards):
1. Control the encoder directly with `v4l2-ctl --stream-out-mmap`. If this
   works, the hardware is good.
2. Run `gst-launch-1.0 videotestsrc ! v4l2h264enc ! fakesink`, and add one
   setting at a time.
3. Run the real `v4l2src` pipeline.

`docs/devlog/2026-12-10.md` has a one-line reproducer for each finding.

## GPU encoder test (D48)

Run on one PC: Ryzen 5 7600 with Raphael graphics + GeForce RTX 4070 SUPER,
Ubuntu 26.04, GStreamer 1.28.2, Mesa 26.2. The test used **TapKVM's own
pipeline** (`tapkvm-server pipeline` with `[video] encoder` set) and a 1080p30
test source. It wrote 300 frames to a file and decoded each output with
`ffprobe -count_frames`:

| Encoder | Result |
|---|---|
| `nvenc` | 300/300 frames, real time. Selected automatically on this PC |
| `va` (AMD, `LIBVA_DRIVER_NAME=radeonsi`) | 300/300 frames, real time |
| `x264` | 300/300 frames, real time |
| `vulkan` | 300/300 frames written, then **crash at end of stream** (`double free`). In a separate run, it ignored the bitrate (~20 Mbit/s for 6) |

## Remote keyboard/mouse on any board (D44)

The USB keyboard/mouse of TapKVM is a standard Linux USB gadget (configfs
`libcomposite`). Thus it works on every board with a USB **device-mode** (OTG
or peripheral) controller. TapKVM binds to the controller that
`/sys/class/udc` lists.
- **Pi Zero 2 W:** the micro-USB port with the label *USB*.
  The installer adds `dtoverlay=dwc2,dr_mode=peripheral` for this model only
  (below `[pi0]` in `config.txt`), so the card is safe in another model (D193). For a card from an older version,
  run the installer again before you move the card.
- **Pi 4:** the USB-C port (the installer adds the same overlay). It is also
  the power input. Thus, use a USB-C splitter that takes power from a supply
  and data from the source.
- **Other boards:** set the OTG port to peripheral (or OTG) mode in the
  device tree. Usually, a board overlay does this (Armbian: `armbian-config`
  → *System* → *Hardware*. Radxa/Orange Pi images: their `*-otg` /
  `usb-peripheral` overlay).
  - `pi-check.sh` and the installer report whether a device-mode port is
    there. The server also examines it (D142).
  - `GET /api/capabilities` lists the controller, capture device, encoder,
    sound card and access-point Wi-Fi that the server found. It gives each
    missing part with its reason, whatever the board file says.
  - The installer loads `libcomposite` and sets the `/dev/hidg*` permissions
    on every board.
- **Serial console connection** (D76, optional). The easiest method is a
  USB-serial cable from a USB host port of the TapKVM board to the serial port
  of the source.
  - RS-232 equipment needs an RS-232 cable. 3.3 V UART pins need a 3.3 V TTL
    cable. Never connect RS-232 levels to UART pins.
  - The cable shows as `/dev/ttyUSB0`. The page offers the stable
    `/dev/serial/by-id/…` name.
  - The only USB port of a Pi Zero is the keyboard/mouse port. Thus, on a Pi
    Zero, use the UART pins: GPIO 14 (TX) → source RX, GPIO 15 (RX) ← source
    TX, GND ↔ GND, port `/dev/serial0`.
  - Turn off the Linux login console on that UART (`raspi-config` → Interface
    → Serial: login shell *no*, hardware *yes*). That UART cannot also serve a
    keyboard/mouse adapter.
- **Power control connection** (D75, optional). Never connect a GPIO pin
  directly to the front-panel header of a different machine. Use an
  **optocoupler** (PC817 or a ready-made optocoupler module) or a small relay
  module. Then the two machines have no electrical connection.
  - *Power button:* board GPIO → 330 Ω → optocoupler LED → GND. Connect the
    output of the optocoupler across the two **PWR_SW** pins of the source (in
    parallel with its own button). Do the same again on **RESET_SW** for
    reset.
  - *Power LED (input):* connect the **PWR_LED+ / −** of the source to the
    LED side of a second optocoupler. Use the existing series resistor of the
    board or 1 kΩ. Connect the output side between a board GPIO and GND,
    with the pull-up of that GPIO on. Then tick *LED pin is low when the
    source is on*.
  - Select free pins. On a Raspberry Pi with the C790, GPIO 17, 27 and 22 are
    free. Enter the **BCM number**, not the header pin number. The page lists
    the GPIO chips of the board. On most boards, it is `gpiochip0`.
  - TapKVM drives a pin only during a press. Connect the wires so that a low
    or floating pin means *not pressed* (the default). For a relay module that
    switches on low, tick *Buttons press when the pin is low*. Then make sure
    that it stays released while the board boots.
  - A DVR or other appliance without a front-panel header: only Wake-on-LAN
    (if it supports it), or a smart plug outside TapKVM.
- **Virtual media** (D74) uses the same port. The gadget gets a third
  function, a USB drive. At *full speed*, a drive transfers about 1 MB/s.
  Thus, set *USB speed* to **high** when you boot or install from an image,
  and use a short cable.
- **USB speed** (*Settings → Remote control → Remote control
  (keyboard/mouse)*): the default is *full speed* (USB 1.1, 12 Mbit/s), as on
  a real keyboard. The first real test at high speed was from a Zero W to a
  different Linux machine through an ordinary cable. In it, the link reset
  every few seconds to every minute. At full speed, it did not reset. *High speed*
  (USB 2.0) and *super speed* (USB 3, only OTG ports that support it, e.g.
  some RK3588 USB-C) are available.
- **Power from the USB port of the source**: set *Settings → Remote control →
  Power for the board* to *From this USB cable only*. Then the gadget says
  "bus-powered" and asks for *Current to request*. The default is 500 mA. The
  maximum is 500 mA at full/high speed, and 900 mA at super speed.
  - A Zero 2 W with the C790 can need more than a USB 2.0 port supplies. Check
    the dashboard/`pi-smoke.sh` for undervoltage.
  - Boards that need more (Pi 4 and up, most Rockchip boards) cannot run
    from a USB 2.0 port.

## Power control wiring on any board (D75, D134)

*Settings → Remote control → Power*. Each of the three lines (power button,
reset button, power LED) has its own GPIO chip and line.
- TapKVM selects chips by **label** if the board has one. Labels stay the
  same across reboots and kernels, but chip numbers do not. The labels:
  - Pi Zero/3: `pinctrl-bcm2835`
  - Pi 4: `pinctrl-bcm2711`
  - Pi 5: `pinctrl-rp1`
  - Rockchip: `gpio1`, `gpio2` or `gpio3`
  - Allwinner H616/H618: `300b000.pinctrl`
  - Amlogic: `periphs-banks`
  - Jetson: `tegra234-gpio`
- The form shows the name of each line. It gives a warning when a driver or
  a different program already uses the line.
- **Use board defaults** fills in the pins that the board profile suggests
  (`[gpio]` in `boards/…/board.toml`). TapKVM uses nothing until you save.
- **Read the LED now** reads the LED line before you save. If an LED header
  floats when it is off, it needs *pull-down* (or *pull-up* with *LED pin is
  low when the source is on*).

Electrical rules for all boards:
- The header pins are **3.3 V and not 5 V tolerant**.
- Control the front-panel header of the source through an **optocoupler**
  (e.g. PC817) or a relay module rated for 3.3 V logic. Never connect them
  directly.
- The LED input also goes through an optocoupler (the LED header of the
  source is often 5 V).

## Boards without a USB device port: an external keyboard/mouse adapter (D72)

A Pi 3, a Pi 5 and most PCs cannot be a USB keyboard themselves. Put a small
adapter between TapKVM and the source instead. Select *Settings → Remote
control → What plays keyboard and mouse*, then the serial port, then **Test
the adapter**. All other functions (who can control, the audit trail, the
apps) are the same as with a Pi Zero.

The tests of both paths use simulated adapters.

| Adapter | What to buy / build | Connects to TapKVM by | Speed |
|---|---|---|---|
| **CH9329** | a "CH9329 UART to USB HID" module or cable | 3 wires to the serial pins of the board, or a USB-serial cable | 9600 (factory setting) |
| **TapKVM HID bridge** | a Raspberry Pi Pico, Pico 2 or Arduino Nano RP2040 Connect + the firmware in `firmware/tapkvm-hid-bridge`. Or an Arduino board with USB on its main chip + the sketch in `firmware/arduino` | 3 wires to the serial pins of the board, or a 3.3 V USB-serial cable | 115200 |

These small boards can be the bridge. The rule: the **main chip** of the
board must have USB. A USB socket that goes to a USB-to-serial chip is not
enough.

| Board | Firmware |
|---|---|
| **Raspberry Pi Pico** and **Pico 2** (3.3 V, no resistors) | a UF2 file from the server release: copy it to the board. [Wires](WIRING.md#raspberry-pi-pico-or-pico-2-instead-of-the-micro) |
| Other RP2040 boards with the pins of a Pico | the UF2 file for the Pico |
| Arduino Nano RP2040 Connect | `firmware/tapkvm-hid-bridge`, built with `--features nano-rp2040-connect` |
| Arduino Leonardo, Micro, Pro Micro (ATmega32U4) | `firmware/arduino` (C++ sketch for the Arduino IDE) |
| Arduino Zero, MKR boards, Nano 33 IoT (SAMD21) | `firmware/arduino` (C++ sketch for the Arduino IDE) |
| ESP32-**S2** / ESP32-**S3** boards, Arduino Nano ESP32 | `firmware/arduino` (C++ sketch for the Arduino IDE) |

| Cannot work | Why |
|---|---|
| Arduino Uno, Mega, classic Nano, Nano Every | USB goes to a serial chip (CH340, FT232, ATmega16U2) |
| NodeMCU, Wemos D1 (ESP8266) | no USB in the chip |
| ESP32 boards without S2/S3 in the name | no USB in the chip (they could do Bluetooth, but a DVR cannot pair with it) |

5 V Arduinos (Leonardo, Micro, 5 V Pro Micro): the RX pin of the Pi takes
only 3.3 V. Connect only Pi TX → Arduino RX and GND, or put a level shifter or
two resistors on the return wire. [WIRING.md](WIRING.md#one-way-or-two-way-connection-of-the-micro) shows both options.

[WIRING.md](WIRING.md) shows the wires of an Arduino Micro, a Pico and the C790 in large drawings.

The USB cable of the Arduino goes to the HDMI source. Do not put it in the TapKVM device. The loop test in [WIRING.md](WIRING.md#loop-test) is the only exception.
On a Raspberry Pi Zero 2 W, 3 or 4, run `setup-pi.sh --serial-adapter` one time. It gives the serial pins to the
adapter: the serial console and Bluetooth go off (D195).

Connection to the 40-pin header of a Raspberry Pi (3.3 V logic). **Never
connect the 5 V pins of the two boards**: the USB port of the source supplies
power to the adapter.

| TapKVM board | CH9329 module | Pico (bridge) |
|---|---|---|
| TX, GPIO14, pin 8 | RX | GP1, pin 2 |
| RX, GPIO15, pin 10 | TX | GP0, pin 1 |
| GND, pin 6 | GND | GND, pin 3 |

- Other boards: under the adapter selection, the page shows the header UART
  that the board profile suggests (`[serial]` in `boards/…/board.toml`).
  For example, `/dev/ttyS6` on an Orange Pi 5 Plus, after you enable its
  `uart6-m1` overlay. TapKVM accepts the serial names of every SoC (`ttyS`,
  `ttyAMA`, `ttyAML`, `ttyTHS`, `ttymxc`, `ttyLP`, `ttySAC`, `ttyO`). It hides
  the phantom `ttyS` ports of a PC (D134).
- On another Raspberry Pi (2, 400, 5, 500), the serial pins must be free: `sudo raspi-config` → *Interface
  Options* → *Serial Port* → login shell **No**, hardware **Yes**. The port is
  then `/dev/serial0`.
- With a USB-serial cable, the port is under `/dev/serial/by-id/…`. This name
  stays the same when you connect the cable again. The page lists the ports
  that are there.
- For basic operation, only TapKVM's TX → adapter's RX and GND are
  necessary. With the RX wire, TapKVM can ask the adapter whether it is there
  and whether the source recognises it. Without the RX wire, the page
  shows "ready" and the note "adapter not confirmed" (D201). Then a key that
  you type in **Live preview** is the test.
- If the board that is the bridge is connected to TapKVM by USB, its USB port
  is also in the list (for example `/dev/ttyACM0`). The page gives it a mark.
  Do not select it: the bridge reads keys from its RX pin only.
- The mouse type still applies. *Relative* works with all sources.
  *Absolute* (CH9329: 4096 × 4096 steps) goes to the exact point where you
  click, if the source supports an absolute pointer. The bridge always shows
  as both.
- Command line: `sudo tapkvm-server admin kvm status`, `… admin kvm test`, and
  `… admin config set kvm.adapter=ch9329 kvm.serial_port=/dev/serial0` then
  `… admin config commit`.
- Macros from a file: `sudo tapkvm-server admin kvm macro-set "Open menu" menu.txt`,
  list with `… admin kvm macros`, delete with `… admin kvm macro-rm "Open menu"`.

## Add a board or an operating system

Start with the two checklists: [`boards/README.md`](../boards/README.md) (a
directory with `board.toml`, a fixture and notes) and
[`distros/README.md`](../distros/README.md) (a directory with `os.toml` and a
package list). `tapkvm-server board show` and `tapkvm-server os show` show the
profile that a machine matched. A board that only needs a USB HDMI grabber
works without a profile (`generic/linux`). You need code only for a new
capture path or encoder:

1. Run `scripts/pi-check.sh` on the board. Make sure that it finds the
   capture device and an encoder.
2. If TapKVM does not recognise the capture device, add its driver name to
   `from_device_info` (`pipeline/backend.rs`). Get the name from `v4l2-ctl --info`.
   Add a unit test that uses the real output. HDMI receivers with DV timings
   go in `Backend::HdmiRx`.
3. If GStreamer gives its hardware encoder a different element name, add an
   `Encoder` variant. It needs `element()`, `parse`, `as_str`, a branch in
   `video_args`, and its place in `detect_encoder` (files in `pipeline/`).
   Keep the encoder options to the essentials. Properties are different
   between plugin versions, and an unknown property makes `gst-launch-1.0`
   fail.
4. Test the exact pipeline by hand first. TapKVM logs the command line at
   debug level. Set `[logging] filter = "info,tapkvm_server::input=debug"` in
   `/etc/tapkvm/config.toml`. Restart, and read `journalctl -u tapkvm-server`.
5. Make the pipeline snapshot again (`TAPKVM_REGEN_GOLDEN=1 cargo test -p tapkvm-server golden`).
   Read its diff: it is the exact command that every board will run.
6. Add a row to the table above and a CHANGELOG entry. For all surprising
   findings, add a line in the `QUIRKS.md` of the board.
