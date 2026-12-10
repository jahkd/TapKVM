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
| Pi 1 / 2 / 3 / 3B+ / 4 | ARMv6–ARM64 | C790 or USB grabber | Pi hardware | no (no device-mode port) | Same path as the Zero W; untested |
| Pi 5 | ARM64 | C790 (on cam0/cam1; media-controller capture, D42) or USB grabber | **software** x264 (the Pi 5 has no H.264 encoder) | no | Untested |
| Rockchip RK3588 / RK3568 / RK3566 (Radxa Rock 5B, Orange Pi 5 / 5 Plus, …) | ARM64 · `aarch64-unknown-linux-musl` | **built-in HDMI input** (`hdmirx`, RK3588 boards that have one) or USB grabber | Rockchip MPP (`mpph264enc`, vendor images with gstreamer-rockchip), else a V4L2 encoder, else software | only if the board has a USB OTG/device port | Untested |
| RISC-V (VisionFive 2, Milk-V, …) | RISC-V 64 · `riscv64gc-unknown-linux-musl` | USB grabber | V4L2 hardware encoder if the kernel exposes one, else software | only with a device-mode port | Untested |
| x86-64 Linux PCs, mini PCs | `x86_64-unknown-linux-musl` | USB grabber | software x264 (VA-API not wired up yet) | no | Server runs in Docker CI with a test pattern |

**Frame rate limits** (`input.rs`, `fps_cap_1080`): with the C790, 1080p is
capped at 30 fps (its two CSI lanes; D3/D45). With Rockchip MPP, 1080p60 is
allowed. Everything else stays at 1080p30, safe for a Pi-class CPU and Wi-Fi.
720p and below can always run at the source's rate up to 60 fps.

## How TapKVM picks the hardware

At every start the video supervisor (`input.rs`) asks `pipeline.rs`:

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
   (Rockchip) → `x264enc` → `openh264enc`. GStreamer only registers the V4L2
   and MPP elements when the hardware exists, so "installed" means "this board
   has one". Force one with `[video] encoder = "v4l2" | "mpp" | "x264" | "openh264"`.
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

## Adding a board

1. Run `scripts/pi-check.sh` on it: does it find the capture device and an
   encoder?
2. If the capture device isn't recognised: add its `v4l2-ctl --info` driver
   name to `detect_backend` (`pipeline.rs`), with a unit test using the real
   output. HDMI receivers with DV timings belong in `Backend::HdmiRx`.
3. If it has a hardware encoder GStreamer exposes under another element name:
   add an `Encoder` variant (`element()`, `parse`, `as_str`, a branch in
   `video_args`, its place in `detect_encoder`), keeping the encoder options to
   the essentials — properties differ between plugin versions and an unknown
   one makes `gst-launch-1.0` fail.
4. Test the exact pipeline by hand first. The command line is logged at debug
   level: set `[logging] filter = "info,tapkvm_server::input=debug"` in
   `/etc/tapkvm/config.toml`, restart, and read `journalctl -u tapkvm-server`.
5. Add a row to the table above, a CHANGELOG entry and, for anything
   surprising, a line in D47.
