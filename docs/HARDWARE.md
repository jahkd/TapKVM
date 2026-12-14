# Hardware support

Which boards and capture devices TapKVM runs on, what has actually been tested,
and how to add a new board. Design rationale: `DECISIONS.md` D46 (what the
Pi Zero W on Raspberry Pi OS Trixie needed) and D47 (other boards).

## Compatibility

"Tested" means TapKVM captured and encoded video on that hardware. Everything
else follows the same code paths and was checked against the drivers' and
GStreamer elements' documented names, but has **not** run on the board yet.
Reports (pass or fail, with `scripts/pi-check.sh` output) are welcome.

| Board | CPU / build target | HDMI capture | H.264 encoder | Remote keyboard/mouse (D44) | Status |
|---|---|---|---|---|---|
| **Pi Zero W** | ARMv6 · `arm-unknown-linux-musleabihf` | C790 (TC358743, CSI) or USB grabber | Pi hardware (`v4l2h264enc`) | yes (USB data port) | **Tested** on Raspberry Pi OS Trixie (32-bit): 720p60 capture → hardware encode |
| Pi Zero 2 W | ARMv7 / ARM64 · `armv7-…` on 32-bit OS, `aarch64-…` on 64-bit | C790 or USB grabber | Pi hardware | yes (USB data port) | Same encoder and capture path as the Zero W / Pi 3; untested |
| Pi 1 / 2 / 3 / 3B+ | ARMv6–ARM64 | C790 or USB grabber | Pi hardware | no (no device-mode port) | Same path as the Zero W; untested |
| Pi 4 | ARM64 / ARMv7 | C790 or USB grabber | Pi hardware | yes, on the USB-C power port (needs a USB-C power/data splitter) | Untested |
| Pi 5 | ARM64 | C790 (on cam0/cam1; media-controller capture, D42) or USB grabber | **software** x264 (the Pi 5 has no H.264 encoder) | no | Untested |
| Rockchip RK3588 / RK3568 / RK3566 (Radxa Rock 5B, Orange Pi 5 / 5 Plus, …) | ARM64 · `aarch64-unknown-linux-musl` | **built-in HDMI input** (`hdmirx`, RK3588 boards that have one) or USB grabber | Rockchip MPP (`mpph264enc`, vendor images with gstreamer-rockchip), else a V4L2 encoder, else software | yes on its USB OTG port once that is in peripheral/OTG mode (board device tree) | Untested |
| RISC-V (VisionFive 2, Milk-V, …) | RISC-V 64 · `riscv64gc-unknown-linux-musl` | USB grabber | V4L2 hardware encoder if the kernel exposes one, else software | only with a USB OTG/device port in peripheral mode | Untested |
| x86-64 PC with **NVIDIA** GPU | `x86_64-unknown-linux-musl` | USB grabber | **NVENC** (`nvh264enc`) | no | **Tested** (RTX 4070 SUPER, GStreamer 1.28): TapKVM's pipeline, 1080p30, every frame decodes |
| x86-64 PC with **AMD** GPU / Ryzen graphics | same | USB grabber | **VA-API** (`vah264enc`, Mesa radeonsi) | no | **Tested** (Ryzen 7600 graphics, Mesa 26.2): TapKVM's pipeline, 1080p30, every frame decodes |
| x86-64 PC with **Intel** graphics | same | USB grabber | VA-API (`vah264enc`, or `vah264lpenc` on newer chips), else Quick Sync (`qsvh264enc`) | no | Untested |
| x86-64 without a usable GPU | same | USB grabber | software x264 | no | Tested (Docker CI, and on the PC above) |
| NVIDIA Jetson (ARM) | ARM64 | USB grabber or CSI bridge | `nvv4l2h264enc` (NVMM memory via `nvvidconv`) | depends on the carrier board | Untested |
| NXP i.MX 8M Plus boards | ARM64 | USB grabber | NXP VPU (`vpuenc_h264`) | depends on the board | Untested |

**Board profiles added in 1.0.11 (D134).** Written from the mainline device trees,
vendor kernels and vendor documentation; untested until someone reports. The
profile in `boards/` marks every value that could not be confirmed (UNVERIFIED).

| Board | CPU | HDMI capture | H.264 encoder | Remote keyboard/mouse | Suggested GPIO pins / UART |
|---|---|---|---|---|---|
| Orange Pi 5 / 5 Pro | RK3588S, ARM64 | USB grabber | MPP on vendor kernels, else x264 | adapter | 5: header pins 7/22/26, UART `/dev/ttyS0` |
| Orange Pi 5 Plus | RK3588, ARM64 | **built-in HDMI input** (mainline; vendor kernels need the `rk3588-hdmirx` overlay) | MPP on vendor kernels | adapter | pins 11/13/15, `/dev/ttyS6` |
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
| Raspberry Pi 400 / 500 | Pi 4 / Pi 5 in a keyboard | **USB grabber only** (no camera connector) | Pi 400: Pi hardware; Pi 500: x264 | adapter | pins 11/13/15, `/dev/serial0` |
| N100-class mini PCs | x86-64 | USB grabber | VA-API / Quick Sync | adapter | — |

**Capture device `auto` (D134).** TapKVM picks the capture node itself: a CSI or
HDMI receiver first (unicam, rp1-cfe, hdmirx, rkcif, Jetson, i.MX, Allwinner),
then a USB grabber; codec, ISP and metadata nodes are skipped. A USB grabber may
send MJPEG or raw YUYV/NV12, and its own sound card is used for sound.

**GPUs vs. video engines.** On PCs the H.264 encoder is part of the graphics
card (NVIDIA NVENC, AMD VCN, Intel Quick Sync). On ARM boards the GPU (Mali,
Adreno, PowerVR…) can't encode video at all: a separate video engine (VPU) does,
which is what `mpph264enc`, `v4l2h264enc`, `nvv4l2h264enc` and `vpuenc_h264`
drive. **Vulkan Video** (`vulkanh264enc`) is supported only when chosen with
`[video] encoder = "vulkan"`: with GStreamer 1.28 on an RTX 4070 it ignored the
bitrate and crashed at end of stream (D48).

**Frame rate limits** (`input.rs`, `fps_cap_1080`): with the C790, 1080p is
capped at 30 fps (its two CSI lanes; D3/D45). With any hardware encoder except
the Pi's (`Encoder::does_1080p60`: Rockchip MPP, NVENC, VA-API, Quick Sync,
Jetson, i.MX) 1080p60 is allowed. Software encoding and the Pi encoder stay at
1080p30, safe for a Pi-class CPU and Wi-Fi.
720p and below can always run at the source's rate up to 60 fps.

## How TapKVM picks the hardware

At every start the video supervisor (`input.rs`) asks `pipeline/` (`backend.rs`, `encoder.rs`):

1. **Capture backend** (`detect_backend`), from `v4l2-ctl --info` of
   `[video] device` (default `/dev/video0`):
   - `unicam`, `rp1-cfe` or `tc358743` → **`tc358743`**: TapKVM writes its own
     EDID (D45), queries and sets the DV timings, captures UYVY.
   - `hdmirx` (Rockchip `snps_hdmirx` mainline, `rk_hdmirx` vendor) →
     **`hdmirx`**: DV timings like the C790, but the board's own EDID is kept
     and the pixel format is read from the device (`NV12`/`NV16`/`NV24`/`BGR`…).
   - anything else → **`uvc`** (USB grabber, MJPEG).
   - no device → `test` pattern.
   Force one with `[video] backend = "tc358743" | "hdmirx" | "uvc" | "test"`.
2. **Encoder** (`detect_encoder`), first one whose GStreamer element exists:
   `v4l2h264enc` (Pi and other V4L2 stateful encoders) → `mpph264enc`
   (Rockchip) → `nvv4l2h264enc` (Jetson) → `vpuenc_h264` (i.MX) →
   `nvh264enc` (NVIDIA) → `vah264enc` / `vah264lpenc` (AMD, Intel) →
   `qsvh264enc` (Intel) → `x264enc` → `openh264enc`. Vulkan only on request. GStreamer only registers the V4L2
   and GPU elements when the hardware (and its driver) exists, so "installed"
   means "this machine has one". Force one with `[video] encoder =` `"v4l2"`,
   `"mpp"`, `"jetson"`, `"imx"`, `"nvenc"`, `"va"`, `"valp"`, `"qsv"`,
   `"vulkan"`, `"x264"` or `"openh264"`.
   - VA-API hidden? If `LIBVA_DRIVER_NAME=nvidia` is set (NVIDIA's VA *decode*
     driver), GStreamer can't see the AMD/Intel encoder. TapKVM's service doesn't
     set it; check `vainfo` as the `tapkvm` user.
   - NVIDIA: install the proprietary driver (it provides `libnvidia-encode`);
     nothing else is needed.
3. **Capture format**: for `tc358743`/`hdmirx`, the colorimetry (and for
   `hdmirx` the pixel format) is read with `v4l2-ctl --get-fmt-video` after the
   timings are set and pinned in the GStreamer caps.
4. **Software fallback**: if a *hardware* encoder makes the pipeline fail 8
   times in a row (two full recovery rounds), TapKVM switches to `x264enc` (or
   `openh264enc`) until the next restart and logs an error. The dashboard shows
   the encoder as e.g. `x264 (fallback)`. On a Zero W that means a low frame
   rate, but a picture instead of none.

`scripts/pi-check.sh` shows the same decisions on any board (on non-Pi boards
it lists capture devices and the encoder TapKVM would use).

### What this device can do (D142)

The server probes the hardware itself instead of trusting the board profile
(`capabilities.rs`): a USB device controller for the keyboard/mouse gadget
(`/sys/class/udc`), a capture device (a video4linux node that captures), an
H.264 encoder in GStreamer (hardware first), a sound card (ALSA) and Wi-Fi
that can be an access point (for the setup hotspot). It probes at start-up,
again when a page asks (`GET /api/capabilities`), on kernel device events and
every minute, so a grabber or adapter plugged in later is found without a
restart (the encoder is probed once, in the background). The board profile
only chooses defaults.

A missing one carries its reason. The card that needs it says
"Not available on this hardware: <reason>" (Settings → Remote control →
Remote control (keyboard/mouse); Settings → Video & audio → Video quality and
Audio) instead of hiding the option, and turning on the USB keyboard/mouse
without a device controller is refused with `missing_hardware` and the same
reason (docs/PROTOCOL.md). The root helper still checks the controller itself.

## What Raspberry Pi OS Trixie needed on the Zero W (D46)

Found on the first real install (kernel 6.18, GStreamer 1.26.2,
v4l2-ctl 1.30.1). Each one stopped video completely:

| Symptom | Cause | Fix |
|---|---|---|
| "no HDMI signal" although the source was on | `v4l2-ctl --fix-edid-checksums` no longer exists, so the EDID was never written | dropped the option (`edid.rs` computes the checksums) |
| `Device wants bt601 colorimetry` | the C790 reports SMPTE 170M; GStreamer negotiated something else | colorimetry read from the device and pinned in the caps |
| `Failed enabling i/p port, ret -3` (kernel), `Failed to process frame` | the firmware rejects **CBR** (`video_bitrate_mode=1`); without a level in the caps GStreamer 1.26 also picks one it rejects | VBR (default) with the bitrate target; profile/level only in the output caps (`level=4, profile=high`) |

How it was narrowed down (reusable for other boards): drive the encoder
directly with `v4l2-ctl --stream-out-mmap` (works → hardware fine), then
`gst-launch-1.0 videotestsrc ! v4l2h264enc ! fakesink` adding one setting at a
time, then the real `v4l2src` pipeline. A one-line reproducer per finding is in
`docs/devlog/2026-12-10.md`.

## GPU encoder test (D48)

Run on one PC (Ryzen 5 7600 with Raphael graphics + GeForce RTX 4070 SUPER,
Ubuntu 26.04, GStreamer 1.28.2, Mesa 26.2), using **TapKVM's own pipeline**
(`tapkvm-server pipeline` with `[video] encoder` set), 1080p30 test source,
300 frames to a file, each output decoded with `ffprobe -count_frames`:

| Encoder | Result |
|---|---|
| `nvenc` | 300/300 frames, real time; auto-selected on this PC |
| `va` (AMD, `LIBVA_DRIVER_NAME=radeonsi`) | 300/300 frames, real time |
| `x264` | 300/300 frames, real time |
| `vulkan` | 300/300 frames written, then **crash at end of stream** (`double free`); in a separate run it ignored the bitrate (~20 Mbit/s for 6) |

## Remote keyboard/mouse on any board (D44)

TapKVM's USB keyboard/mouse is a standard Linux USB gadget (configfs
`libcomposite`), so it works on every board with a USB **device-mode** (OTG or
peripheral) controller: TapKVM binds to whatever `/sys/class/udc` lists.
- **Pi Zero / Zero W / Zero 2 W:** the micro-USB port marked *USB*; the
  installer adds `dtoverlay=dwc2,dr_mode=peripheral`.
- **Pi 4:** the USB-C port (the installer adds the same overlay). It is also
  the power input, so use a USB-C splitter that takes power from a supply and
  data from the source.
- **Other boards:** set the OTG port to peripheral (or OTG) mode in the device
  tree, usually a board overlay (Armbian: `armbian-config` → *System* →
  *Hardware*; Radxa/Orange Pi images: their `*-otg` / `usb-peripheral`
  overlay). `pi-check.sh` and the installer report whether a device-mode port
  is present, and the server probes it too (D142): `GET /api/capabilities`
  lists the controller, capture device, encoder, sound card and access-point
  Wi-Fi it found, each missing one with its reason, whatever the board file
  says. The installer loads `libcomposite` and sets the `/dev/hidg*`
  permissions on every board.
- **Serial console wiring** (D76; optional). Easiest: a USB-serial cable
  from a USB host port of the TapKVM board to the source's serial port (RS-232
  gear needs an RS-232 cable, 3.3 V UART pins need a 3.3 V TTL cable; never
  connect RS-232 levels to UART pins). It appears as `/dev/ttyUSB0`; the page
  offers the stable `/dev/serial/by-id/…` name. A Pi Zero's only USB port is
  the keyboard/mouse port, so there use the UART pins: GPIO 14 (TX) → source
  RX, GPIO 15 (RX) ← source TX, GND ↔ GND, port `/dev/serial0`, with the
  Linux login console on that UART turned off (`raspi-config` → Interface →
  Serial: login shell *no*, hardware *yes*). That UART can't also serve a
  keyboard/mouse adapter.
- **Power control wiring** (D75; optional). Never connect a GPIO pin
  straight to another machine's front-panel header: use an **optocoupler**
  (PC817 or a ready-made optocoupler module) or a small relay module, so the
  two machines share no electrical connection.
  - *Power button:* board GPIO → 330 Ω → optocoupler LED → GND; the
    optocoupler's output across the source's two **PWR_SW** pins (in parallel
    with its own button). Same again on **RESET_SW** for reset.
  - *Power LED (input):* the source's **PWR_LED+ / −** through a second
    optocoupler (LED side, with the board's existing series resistor or
    1 kΩ); output side between a board GPIO and GND, with that GPIO's pull-up
    on. Then tick *LED pin is low when the source is on*.
  - Pick free pins. On a Raspberry Pi with the C790, GPIO 17, 27 and 22 are
    free; the number to enter is the **BCM number**, not the header pin
    number. The page lists the board's GPIO chips; on most boards it is
    `gpiochip0`.
  - A pin is driven only during a press. Wire so that a low or floating pin
    means *not pressed* (the default); for a relay module that switches on
    low, tick *Buttons press when the pin is low* and check it stays released
    while the board boots.
  - A DVR or other appliance without a front-panel header: only Wake-on-LAN
    (if it supports it), or a smart plug outside TapKVM.
- **Virtual media** (D74) uses the same port: the gadget gets a third
  function, a USB drive. At *full speed* a drive transfers about 1 MB/s, so
  set *USB speed* to **high** when booting or installing from an image, with a
  short cable.
- **USB speed** (*Settings → Remote control → Remote control (keyboard/mouse)*): *full speed* (USB 1.1, 12 Mbit/s,
  default) like a real keyboard. At high speed the first real test (Zero W to
  another Linux machine through an ordinary cable) reset the link every few
  seconds to a minute; at full speed: none. *High speed* (USB 2.0) and *super
  speed* (USB 3, only OTG ports that support it, e.g. some RK3588 USB-C) are
  available.
- **Power from the source's USB port** (*Settings → Remote control → Power for the board*: *From this USB
  cable only*): the gadget says "bus-powered" and asks for *Current to request*
  (default 500 mA; up to 500 mA at full/high speed, 900 mA at super speed). A Zero W with the
  C790, encoding and Wi-Fi needs roughly 300–450 mA: fine on most ports, but
  check the dashboard/`pi-smoke.sh` for undervoltage. Boards that need more
  (Pi 4 and up, most Rockchip boards) can't run from a USB 2.0 port.

## Power control wiring on any board (D75, D134)

*Settings → Remote control → Power*. Each of the three lines (power button,
reset button, power LED) has its own GPIO chip and line. Chips are chosen by
**label** where the board has one (`pinctrl-bcm2835` on a Pi Zero/3,
`pinctrl-bcm2711` on a Pi 4, `pinctrl-rp1` on a Pi 5, `gpio1` on Rockchip,
`300b000.pinctrl` on Allwinner H616/H618, `periphs-banks` on Amlogic,
`tegra234-gpio` on Jetson): labels stay the same across reboots and kernels,
chip numbers don't. The form shows each line's name and warns when a driver or
another program already uses it. **Use board defaults** fills in the pins the
board's profile suggests (`[gpio]` in `boards/…/board.toml`; nothing is used
until you save). **Read the LED now** reads the LED line before saving; an LED
header that floats when off needs *pull-down* (or *pull-up* with *LED pin is
low when the source is on*).

Electrical rules, on every board: the header pins are **3.3 V and not 5 V
tolerant**; drive the source's front-panel header through an **optocoupler**
(e.g. PC817) or a relay module rated for 3.3 V logic, never directly; the LED
input goes through an optocoupler too (the source's LED header is often 5 V).

## Boards without a USB device port: an external keyboard/mouse adapter (D72)

A Pi 3, a Pi 5 and most PCs can't be a USB keyboard themselves. Put a small
adapter between TapKVM and the source instead. *Settings → Remote control → What
plays keyboard and mouse*, then the serial port, then **Test the adapter**.
Everything else (who may control, the audit trail, apps, Remote Desktop) is the
same as with a Pi Zero.

**Not tried on hardware yet.** Both paths are written and tested against
pretend adapters only.

| Adapter | What to buy / build | Connects to TapKVM by | Speed |
|---|---|---|---|
| **CH9329** | a "CH9329 UART to USB HID" module or cable | 3 wires to the board's serial pins, or a USB-serial cable | 9600 (factory setting) |
| **TapKVM HID bridge** | a Raspberry Pi Pico or Arduino Nano RP2040 Connect + the firmware in `firmware/tapkvm-hid-bridge`; or an Arduino board with USB on its main chip + the sketch in `firmware/arduino` | 3 wires to the board's serial pins, or a 3.3 V USB-serial cable | 115200 |

Which small boards can be the bridge (the rule: the board's **main chip** must
have USB; a USB socket that leads to a USB-to-serial chip is not enough):

| Works | Firmware |
|---|---|
| Raspberry Pi Pico and other RP2040 boards | `firmware/tapkvm-hid-bridge` (Rust; builds) |
| Arduino Nano RP2040 Connect | the same, `--features nano-rp2040-connect` (builds) |
| Arduino Leonardo, Micro, Pro Micro (ATmega32U4) | `firmware/arduino` sketch (not compiled by us yet) |
| Arduino Zero, MKR boards, Nano 33 IoT (SAMD21) | `firmware/arduino` sketch (not compiled by us yet) |
| ESP32-**S2** / ESP32-**S3** boards, Arduino Nano ESP32 | `firmware/arduino` sketch (not compiled by us yet) |

| Can't work | Why |
|---|---|
| Arduino Uno, Mega, classic Nano, Nano Every | USB goes to a serial chip (CH340, FT232, ATmega16U2) |
| NodeMCU, Wemos D1 (ESP8266) | no USB in the chip |
| ESP32 boards without S2/S3 in the name | no USB in the chip (they could do Bluetooth, which a DVR can't pair with) |

5 V Arduinos (Leonardo, Micro, 5 V Pro Micro): the Pi's RX pin takes 3.3 V
only. Connect just Pi TX → Arduino RX and GND, or put a level shifter on the
wire back.

Wiring to a Raspberry Pi's 40-pin header (3.3 V logic; **never connect the two
boards' 5 V pins**: the adapter is powered by the source's USB port):

| TapKVM board | CH9329 module | Pico (bridge) |
|---|---|---|
| TX, GPIO14, pin 8 | RX | GP1, pin 2 |
| RX, GPIO15, pin 10 | TX | GP0, pin 1 |
| GND, pin 6 | GND | GND, pin 3 |

- Other boards: the header UART their profile suggests is shown under the
  adapter choice (`[serial]` in `boards/…/board.toml`, e.g. `/dev/ttyS6` on an
  Orange Pi 5 Plus after enabling its `uart6-m1` overlay). TapKVM accepts every
  SoC's serial names (`ttyS`, `ttyAMA`, `ttyAML`, `ttyTHS`, `ttymxc`, `ttyLP`,
  `ttySAC`, `ttyO`); a PC's phantom `ttyS` ports are hidden (D134).
- The Pi's serial pins must be free: `sudo raspi-config` → *Interface Options* →
  *Serial Port* → login shell **No**, hardware **Yes**. The port is then
  `/dev/serial0`.
- With a USB-serial cable the port is under `/dev/serial/by-id/…` (a name that
  stays the same across re-plugs); the page lists what is present.
- Only TapKVM's TX → adapter's RX and GND are needed for it to work. The RX wire
  lets TapKVM ask the adapter whether it is there and whether the source has
  recognised it; without it the page shows "no answer" as a note.
- The mouse type still applies: *relative* works with everything; *absolute*
  (CH9329: 4096 × 4096 steps) lands exactly where you click if the source
  supports an absolute pointer. The bridge always shows up as both.
- Command line: `sudo tapkvm-server admin kvm status`, `… admin kvm test`, and
  `… admin config set kvm.adapter=ch9329 kvm.serial_port=/dev/serial0` then
  `… admin config commit`.
- Macros from a file: `sudo tapkvm-server admin kvm macro-set "Open menu" menu.txt`,
  list with `… admin kvm macros`, delete with `… admin kvm macro-rm "Open menu"`.

## Adding a board or an operating system

Start with the two checklists: [`boards/README.md`](../boards/README.md) (a
directory with `board.toml`, a fixture and notes) and
[`distros/README.md`](../distros/README.md) (a directory with `os.toml` and a
package list). `tapkvm-server board show` and `tapkvm-server os show` print what a
machine matched. A board that only needs a USB HDMI grabber works without a
profile (`generic/linux`). Code is needed only for a new capture path or encoder:

1. Run `scripts/pi-check.sh` on it: does it find the capture device and an
   encoder?
2. If the capture device isn't recognised: add its `v4l2-ctl --info` driver
   name to `detect_backend` (`pipeline/backend.rs`), with a unit test using the real
   output. HDMI receivers with DV timings belong in `Backend::HdmiRx`.
3. If it has a hardware encoder GStreamer exposes under another element name:
   add an `Encoder` variant (`element()`, `parse`, `as_str`, a branch in
   `video_args`, its place in `detect_encoder`; files in `pipeline/`), keeping the encoder options to
   the essentials — properties differ between plugin versions and an unknown
   one makes `gst-launch-1.0` fail.
4. Test the exact pipeline by hand first. The command line is logged at debug
   level: set `[logging] filter = "info,tapkvm_server::input=debug"` in
   `/etc/tapkvm/config.toml`, restart, and read `journalctl -u tapkvm-server`.
5. Regenerate the pipeline snapshot (`TAPKVM_REGEN_GOLDEN=1 cargo test -p tapkvm-server golden`)
   and read its diff: it is the exact command every board will run.
6. Add a row to the table above, a CHANGELOG entry and, for anything
   surprising, a line in the board's `QUIRKS.md`.
