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
| Pi Zero 2 W | ARMv7 / ARM64 · `armv7-…` on 32-bit OS, `aarch64-…` on 64-bit | C790 or USB grabber | Pi hardware | yes (USB data port) | Same encoder and capture path as the Pi 3 |
| Pi 2 / 3 / 3B+ | ARMv7 / ARM64 | C790 or USB grabber | Pi hardware | no (no device-mode port) | C790 capture and hardware encoding, as on the Zero 2 W |
| Pi 4 | ARM64 / ARMv7 | C790 or USB grabber | Pi hardware | yes, on the USB-C power port (needs a USB-C power/data splitter) | From documentation |
| Pi 5 | ARM64 | C790 (on cam0/cam1, media-controller capture, D42) or USB grabber | **software** x264 (the Pi 5 has no H.264 encoder) | no | From documentation |
| Rockchip RK3588 / RK3568 / RK3566 (Radxa Rock 5B, Orange Pi 5 / 5 Plus, …) | ARM64 · `aarch64-unknown-linux-musl` | **built-in HDMI input** (`hdmirx`, RK3588 boards that have one) or USB grabber | Rockchip MPP (`mpph264enc`, vendor images with gstreamer-rockchip), else a V4L2 encoder, else software | yes on its USB OTG port once that is in peripheral/OTG mode (board device tree) | From documentation |
| RISC-V (VisionFive 2, Milk-V, …) | RISC-V 64 · `riscv64gc-unknown-linux-musl` | USB grabber | V4L2 hardware encoder if the kernel exposes one, else software | only with a USB OTG/device port in peripheral mode | From documentation |
| x86-64 PC with **NVIDIA** GPU | `x86_64-unknown-linux-musl` | USB grabber | **NVENC** (`nvh264enc`) | no | **Tested** (RTX 4070 SUPER, GStreamer 1.28): TapKVM's pipeline, 1080p30, every frame decodes |
| x86-64 PC with **AMD** GPU / Ryzen graphics | same | USB grabber | **VA-API** (`vah264enc`, Mesa radeonsi) | no | **Tested** (Ryzen 7600 graphics, Mesa 26.2): TapKVM's pipeline, 1080p30. The stream has the Constrained Baseline profile, and OpenH264 decodes every frame |
| x86-64 PC with **Intel** graphics | same | USB grabber | VA-API (`vah264enc`, or `vah264lpenc` on newer chips), else Quick Sync (`qsvh264enc`) | no | From documentation |
| x86-64 without a usable GPU | same | USB grabber | software x264 | no | Tested (Docker CI, and on the PC above) |
| NVIDIA Jetson (ARM) | ARM64 | USB grabber or CSI bridge | `nvv4l2h264enc` (NVMM memory through `nvvidconv`) | depends on the carrier board | From documentation |
| NXP i.MX 8M Plus boards | ARM64 | USB grabber | NXP VPU (`vpuenc_h264`) | depends on the board | From documentation |

**All boards with a profile are in [BOARDS.md](BOARDS.md)** (D210). The list shows the
HDMI capture, the keyboard and mouse, and the limits of each board. Boards with an ARMv6
processor (Pi Zero, Zero W, Pi 1) are not supported.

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

**Graphics chips of PCs, mini PCs and thin clients (D269).** Each of these has an H.264 encoder. The list is from the documents of the makers and of the Linux drivers. The list for the apps is in [CLIENT.md](CLIENT.md). It also names each generation, and which ones are only expected.

| Maker | Chips | Encoder | Driver |
|---|---|---|---|
| NVIDIA cards | GTX 10 series and later: GTX 1050 and up, GTX 16, RTX. Quadro P and later, RTX A, RTX Ada, RTX PRO. Tesla P4, P6, P40, P100, V100 and T4, A2, A10, A16, A40, L4, L40, L40S | NVENC | the driver from NVIDIA with its NVENC library |
| AMD cards | RX 400, RX 500, Vega, and RX 5000 to RX 9000 | VA-API | Mesa |
| AMD processors with graphics | Carrizo to Stoney Ridge, all Ryzen and Athlon with graphics, Ryzen Embedded, Ryzen AI | VA-API | Mesa |
| Intel processors | 6th generation (Skylake) and later | VA-API, else Quick Sync | `intel-media-driver` |
| Intel Atom, Celeron, Pentium and N series | Apollo Lake, Goldmont Plus (J4105), Jasper Lake (N5105), Elkhart Lake, Alder Lake-N (N100), Twin Lake | VA-API | `intel-media-driver` |
| Intel Arc | all | VA-API, else Quick Sync | `intel-media-driver` |

- **Decode only:** the Radeon RX 6300, RX 6400, RX 6500 XT, PRO W6300, W6400 and W6500M have no encoder. The GeForce GT 1030 has none either.
- **Decode only, NVIDIA for data centres:** the A30, A100, H100, B200 and B300 have no encoder. For a server with one of them, add another card or let the processor encode. The source is the [support matrix of NVIDIA](https://developer.nvidia.com/video-encode-and-decode-gpu-support-matrix-new).
- **No encoder and no decoder:** the GeForce MX150, MX330, MX350 and MX450. The MX550 has both.
- **No video hardware:** the small Radeon R5 M and R7 M chips of laptops that the Linux driver names Topaz.
- To look up an AMD chip, read the tables `video_codecs_encode` in the source of the kernel driver `amdgpu`. For Intel, read the table in the README of `intel/media-driver`.
- TapKVM then uses the other graphics chip of the computer, or the processor. *System → Hardware → Video encoders* shows the name of each chip and the reason.
- TapKVM has no fixed list of chips. It tests each encoder that GStreamer finds.

**Frame rate limits** (`input.rs`, `fps_cap_1080`): with the C790, 1080p has
a limit of 30 fps (its two CSI lanes, D3/D45). The stream also
has a base limit for all encoders (`fps_cap_for_height` in `quality.rs`).
Pictures higher than 720 lines have at most 30 fps. 720p and below can run at
the rate of the source, up to 60 fps. The board profile can set lower limits
(`max_fps_1080`, `max_fps`). Only an encoder that can do more goes above the
base limit ([Quality levels](#quality-levels-d216)).

## How TapKVM picks the hardware

At every start, the video supervisor (`input.rs`) asks `pipeline/` (`backend.rs`, `encoder.rs`) for these items:

1. **Capture backend** (`detect_backend`), from `v4l2-ctl --info` of
   `[video] device` (default `auto`, the best device that TapKVM finds):
   - `unicam`, `rp1-cfe` or `tc358743` → **`tc358743`**: TapKVM writes its own
     EDID (D45), reads and sets the DV timings, and captures UYVY.
   - `hdmirx` (Rockchip `snps_hdmirx` mainline, `rk_hdmirx` vendor) →
     **`hdmirx`**: DV timings as for the C790. But TapKVM keeps the own EDID
     of the board, and reads the pixel format from the device
     (`NV12`/`NV16`/`NV24`/`BGR`…).
   - a CSI receiver of a different SoC with a TC358743 bridge (`rkcif`, Jetson,
     i.MX, Allwinner) → **`tc358743`**.
   - all other devices → **`uvc`** (USB grabber, MJPEG or raw).
   - a webcam → not used by itself. TapKVM recognizes it by its name and its maker.
     To use one, set `[video] device` to its name in `/dev/v4l/by-id/`.
   - no device → TapKVM waits for one, and the dashboard shows this. The `test`
     pattern is only for `backend = "test"`.

   To force one backend, use `[video] backend = "tc358743" | "hdmirx" | "uvc" | "test"`.
2. **Encoder** (`encoders.rs`): the first one that passes a short real test.
   - The order (`LINUX_ORDER` in `encoder.rs`): `v4l2h264enc` (Pi and other
     V4L2 stateful encoders) → `mpph264enc` (Rockchip) → `nvv4l2h264enc`
     (Jetson) → `vpuenc_h264` (i.MX) → `nvh264enc` (NVIDIA) → `vah264enc` /
     `vah264lpenc` (AMD, Intel) → `qsvh264enc` (Intel) → `x264enc` →
     `openh264enc`. Vulkan only on request.
   - The test encodes 5 frames of 640×360 with the options of TapKVM. A
     crash, an error, no picture, or no end in 15 seconds means that the
     encoder does not work. TapKVM then tests the next one.
   - TapKVM tests one encoder at a time. A hardware encoder that fails at the
     start gets a second test, because its driver can be late.
   - If no encoder passes, TapKVM uses the first one that GStreamer has.
   - More than one GPU: GStreamer gives each other GPU its own element, for
     example `varenderD129h264enc` or `nvh264device1enc`. TapKVM tests these too.
   - VA-API uses a variable bitrate, or a constant bitrate if the driver has
     no other. A driver with only a constant quality (`cqp`) is not used. On
     Intel graphics, the HuC firmware is then probably not loaded.
   - On a PC, TapKVM asks a VA-API encoder for the Constrained Baseline
     profile. The drivers select High, and OpenH264 loses most pictures of
     such a stream. Apps older than 1.6.1 have no cure for that. If the driver
     refuses the profile, TapKVM tests the encoder again without it.
   - To force one encoder, use `[video] encoder =` `"v4l2"`, `"mpp"`,
     `"jetson"`, `"imx"`, `"nvenc"`, `"va"`, `"valp"`, `"qsv"`, `"vulkan"`,
     `"x264"` or `"openh264"`. TapKVM uses it without a test. Only a VA-API
     encoder gets one: it shows the driver and the profile that it needs.
   - The setting `video.encoder_mode` comes before the config file. The admin
     page has it in *Settings → Video & audio → Video encoder*. The values are
     `auto`, `software`, or the element of an encoder that passed its test.
     The change needs no restart of the server.
   - `software` uses `x264enc` or `openh264enc`. If neither is installed,
     TapKVM refuses the change and names the package.
   - If the selected encoder is missing later, TapKVM uses the automatic
     choice, and the page shows why.
   - `LIBVA_DRIVER_NAME` selects one VA-API driver for all GPUs. With
     `nvidia`, GStreamer cannot see an AMD or Intel encoder. Thus TapKVM
     removes this variable from the environment of its encoders. If a VA-API
     encoder is missing or fails its test without the variable, TapKVM tests it
     again with the value. If that works, this encoder uses the value.
   - TapKVM never installs a graphics driver. *System → Hardware → Video
     encoders* shows what is missing ([below](#what-the-encoder-can-do)).
3. **Capture format**: for `tc358743`/`hdmirx`, TapKVM reads the colorimetry
   with `v4l2-ctl --get-fmt-video` after it sets the timings. For `hdmirx`,
   it also reads the pixel format. It pins them in the GStreamer caps.
   - **Colours on a PC**: the SPS of each stream names its colours. They are
     sRGB primaries (1) and transfer (13) with the BT.601 matrix (6). A USB
     capture card reports the same, so its picture needs no conversion.
     Another source is converted before the encoder.
   - The range of the values is 16 to 235. A card with MJPEG has the range 0
     to 255, and the stream says so.
   - `nvh264enc` and `x264enc` write these values from the caps. `vah264enc`,
     `openh264enc` and `vulkanh264enc` write none. Thus the server puts them
     into the SPS (`h264::with_colours`) of the main and the light stream.
   - **Colours on a board**: the pipeline has no such conversion. If the HDMI
     receiver reports Rec. 709, the server writes BT.709 into both streams of
     `mpph264enc`, `openh264enc` and `v4l2h264enc`. The stream of a Raspberry
     Pi stays as its encoder makes it.
   - The apps and the preview take a stream without colour data as BT.601.
     Firefox selects these colours by its own rule, so they can be a little
     different there. It shows each stream of a PC correctly.
4. **Software fallback**: a *hardware* encoder can make the pipeline fail 8
   times in a row (two full recovery rounds). TapKVM then changes to the next
   encoder that works: first other hardware, then `x264enc` (or
   `openh264enc`). This stays until the next restart or *Test again*, and the
   log has an error.
   The dashboard shows the encoder as e.g. `x264 (fallback)`. On a Zero 2 W,
   this gives a low frame rate, but a picture instead of none.

`scripts/pi-check.sh` shows the same decisions on all boards. On non-Pi
boards, it lists the capture devices and the encoder that TapKVM would use.

### What the encoder can do

The type `EncoderLimit` (`pipeline/limit.rs`) holds the limit of the encoder in
use. It has the highest frame rate for each size, and the reason.
`auto` is for the automatic choice. `on_request` is for a size that an admin selects.

| Encoder | `auto` | `on_request` |
|---|---|---|
| Raspberry Pi, C790 capture, unknown boards, x264 on a board | 1080p30, 720p60 | the same |
| Rockchip RK3588 / RK3576, Jetson Orin NX / AGX | 1080p60, 720p60 | also 1200p60, 1440p60, 4K30 |
| PC | as measured | the same |

**The measurement on a PC.** TapKVM encodes a moving test picture in 1080p,
1440p and 4K. It does this one time, in the background, while nobody watches.
A size is possible only if the encoder is 1.5 times as fast as the video.

The database keeps the result. A new GPU, driver or GStreamer version starts a
new measurement. A busy computer can give a low result. *Test again* repeats it
and keeps the better result of each size.

If a viewer is always connected, there is no time for the measurement. *Test again*
also measures while somebody watches. The note about the second stream and the
limit of the encoder say so.

A size whose encode fails has no result, and its old one stays. TapKVM saves the
sizes that worked and tries the others again. The first wait is 10 minutes,
each next one is twice as long, up to one day.
The measurement ends at once when a viewer connects or when the encoder changes.
It goes on later with the sizes that are left.

An ARM board never measures, because the test would stop its own picture.

### Quality levels (D216)

There are always four levels, so a saved level keeps its number. With an
encoder that has the base limit, they are the same as in 1.5.1. A test compares
them for each Raspberry Pi profile.

| Level | Base limit | An encoder that can do more |
|---|---|---|
| 0 | at most 1080p30 or 720p60, 6 Mbit/s | the picture of the source, within the limit of the encoder |
| 1 | the same picture, 4 Mbit/s | at most 1080p30 or 720p60, 6 Mbit/s |
| 2 | at most 720p, 3 Mbit/s | the same |
| 3 | at most 720p30, 2 Mbit/s | the same |

The bitrate of a large level 0 depends on its pixels for each second:

| Picture | Bitrate | Uplink budget for each viewer |
|---|---|---|
| 1080p60 | 12 Mbit/s | 14200 kbit/s |
| 1200p60 | 14 Mbit/s | 16500 kbit/s |
| 1440p60 | 18 Mbit/s | 21200 kbit/s |
| 4K30 | 20 Mbit/s | 23600 kbit/s |

The default budget is 16000 kbit/s. Thus 1440p60 and 4K30 need a higher budget.

**The largest video.** `video.max_mode` is `auto`, `1080p30`, `1080p60`,
`1440p60` or `2160p30`. `auto` uses the column `auto` of the table above. The
other values can use `on_request`. The limit of the encoder always applies.

**Viewers.** More than 1080p30 is in use only while each viewer can play it. A
viewer says so with `decoder_info` ([PROTOCOL.md](PROTOCOL.md)). A viewer that
says nothing for 2 seconds counts as one that cannot. This is also true for
apps older than 1.6.1 and for Home Assistant. Level 0 comes back when no such
viewer was there for 5 seconds.

Each change between level 0 and a lower one starts the video again for all viewers. So a
viewer that comes and goes must not cause this without an end. If a viewer ends
level 0 before it was in use for 5 minutes, the wait until the next return is longer:
5, 5, 10, 20 seconds, to at most 10 minutes. The wait counts from the end of level 0:

- It does not matter if the decoder, the uplink budget or a slow connection was the reason.
- The end of a visit does not count. For example, an old app is always connected, and a
  PC that can play level 0 watches for 1 minute or longer. If it leaves before that, it counts.
- The next wait is 5 seconds again after level 0 was in use for 5 minutes. It is also 5 seconds
  if level 0 did not come back for 5 minutes after the end of the wait.
- An admin who selects another level ends the wait.

This rule is only for a level 0 above 1080p30. The base limit has no such wait.

**Nobody watches.** The encoder works all the time, also without a viewer. Above
1080p30, it then uses level 1 after 60 seconds without a recording and without a
viewer that can play level 0. The first such viewer starts the video again with
level 0, which takes about a second. A recording does the same, and its first file
waits for level 0 for at most 10 seconds. A pinned level stays in use. On a PC with a
source of 1080p60, 1080p60 took two times the processor time of 1080p30:

| Load of the video process, percent of one core | 1080p30 | Best level |
|---|---|---|
| `nvh264enc`, 1080p60 | 31 | 61 |
| `x264enc`, 1080p60 | 43 | 85 |
| `nvh264enc`, 4K30 | 27 | 96 |

Where a second stream is possible, such a viewer gets the light stream instead,
and the level stays. Home Assistant always gets the main stream.

**The mode of a capture card.** `video.card_mode` is `auto`, or a mode that the
admin selected. `auto` starts with the mode of the config file. If that is the
default (1080p30), TapKVM looks for a better one (`auto_card` in `input.rs`):

- It must have the most pixels a second that the encoder and `video.max_mode`
  permit. An encoder with the base limit keeps 1080p30.
- Its bitrate must fit the uplink budget for one viewer. If level 0 is pinned,
  the budget does not count.
- It must have the shape 16:9, because a card stretches the picture to its mode.
- It is never smaller or slower than the mode of the config file.

TapKVM compares the modes again when a setting changes and when the measurement
ends. If the encoder or the card is too slow for the better mode, the card goes
back to the first one.

The better mode can also fail, for example without enough USB bandwidth for it.
After two failures in a row, the card goes back to the first mode, and the
dashboard shows the reason. A card that is unplugged or in use by another program
does not count.

- If the first mode also fails two times, the mode was not the cause. The better
  mode gets its turn again, also after the first mode ran for one minute.
- If not, TapKVM tries the better mode again when the encoder or
  `video.max_mode` changes, or when the server starts. It also does this after
  the card was unplugged for more than 5 seconds.

**An encoder that is too slow.** A picture above 1080p30 can get less than 85 %
of its frames for 10 seconds. TapKVM then uses the levels of the base limit.
This stays until the source, the encoder or `video.max_mode` changes. The
dashboard shows it, and the log has one line.

### The second stream

`video.second_stream` is `auto` (default), `on` or `off`. The second stream is a
light one, for viewers that cannot follow the main stream: at most 720p30 and
2 Mbit/s. Recordings and Home Assistant always use the main stream.

| Encoder | `auto` | `on` |
|---|---|---|
| `v4l2h264enc` (Raspberry Pi and unknown boards), i.MX, Vulkan, Mac, Windows | no | refused, with the reason |
| `x264enc` and `openh264enc` on a board | no | yes |
| Rockchip RK3588 / RK3588S, Jetson Orin NX / AGX (`second_stream` in the board profile) | yes | yes |
| Other Rockchip and Jetson boards | no | yes |
| PC | if the measured speed is 1.5 times what both streams need | if the measured speed is enough for both |

One GStreamer process makes both streams, so the capture device opens one time.
A `tee` after the capture feeds two encoders. The branch of the light stream has a
queue for one picture that drops old pictures. Thus a slow light encoder cannot stop the main stream.

**When it runs.** The light encoder starts when the first viewer needs it. The
process must start again for this, and the picture stops for a moment. On a PC with
an NVIDIA GPU, this is 0.2 to 0.3 seconds. A light encoder that always runs
costs about 10 % of a processor core and 1 to 2 % of that GPU. It stops when the video
starts again for another reason and no viewer needs it, or 10 seconds after the last viewer left.
It also stops when the main stream needs less than two times the bitrate of the light stream.

**Who gets it.** A viewer that:

- cannot play the main stream, as it said with `decoder_info`
- said nothing for 2 seconds, while the main stream is larger than 1080p30
- did not keep up with the main stream for 3 seconds, or at all through the Cloudflare tunnel.
  This applies only while another viewer or a recording uses the main stream. Without one, the
  level goes down, which gives a better picture than the light stream.

**A slow connection.** For each viewer, TapKVM keeps the smallest bitrate of the main stream that was
too much for its connection for 3 seconds. The level is then the best one where each viewer has
a stream that it can follow, and where all streams fit the uplink budget:

- A main stream with a smaller bitrate is correct for this viewer, and it gets it at once. For example,
  a PC that is too slow only for 1080p60 gets 1080p30 at level 1, and not the light stream.
- Levels 2 and 3 have no light stream. If a viewer is too slow for level 2, level 0 or level 1
  with the light stream can be better. TapKVM then selects that one, and not level 3.
- After 30 seconds without a delay, the viewer can try the next higher bitrate. Each try that fails
  doubles the wait, to at most 10 minutes. The wait is 30 seconds again after 5 good minutes.
- It does not try this if the picture of the other viewers becomes smaller. For example, 1080p60 for
  two viewers needs a budget of 28300 kbit/s. With less, a viewer that was slow stays on the
  light stream while another one uses the main stream. This is also true if its connection is fast again.

These rules apply above 1080p30, and where a second stream is possible. All other boxes, and thus each
Raspberry Pi, use the rules of 1.5.1.

A viewer that says that it can play the main stream now gets it after 5 seconds. If it changes this
again and again, the wait doubles in the same way. The level can then go down for all viewers.

**The uplink budget** counts both streams. Each viewer counts with the bitrate of its stream.
A new viewer counts when its stream is known: after `decoder_info`, or after 2 seconds. With the
default budget, 1080p60 for one viewer and the light stream for another one fit. With two viewers of the light stream, the level goes down.

Below level 0, old apps use the main stream, because they can play it. So level 1 can need more
of the budget than level 0. For example, with one PC and two old apps, a source of 1080p50 needs
14 Mbit/s at level 0 and 18 Mbit/s at level 1. With the default budget, TapKVM then uses level 0 or level 2.

**A failure.** If the light encoder fails or gives no picture, the video starts again
without it. TapKVM tries it again after 10 minutes, then after 20, to at most 24 hours. The dashboard
shows the reason. If both streams are too slow for 10 seconds, TapKVM also stops the light one first.
After 10 minutes without a fault, the next wait is 10 minutes again.

If the whole GStreamer process ends and the light stream ran for 10 seconds or longer, both start again
at once. TapKVM does this one time in 10 minutes.

`tapkvm-server pipeline --second-stream` prints the command lines with both streams.

**The command line.** `sudo tapkvm-server pipeline` asks the server and prints the
command that runs now. If the server is stopped, it prints the command for each
level. It uses the config file, the saved settings and the measured speed. With
`--backend <name>`, it prints the levels also while the server runs. In that case it
tests the encoders, and a board with one encoder cannot test it while it is in use.

**The check for a black picture.** On a Raspberry Pi, a picture with less than
60 kbit/s for 20 seconds is black. For the other encoders, that number depends
on the size. Thus TapKVM looks at each keyframe there. A black keyframe repeats
the same bytes, so it becomes very small when it is compressed:

| Keyframe after compression | Black | Console with only a login prompt |
|---|---|---|
| 720p to 4K with `x264enc`, `openh264enc`, `nvh264enc`, `vah264enc` | 76 to 287 bytes (first keyframe of `x264enc`: 774) | 1991 to 6995 bytes |

The limit is 1000 bytes.

**Reasons on the page.** Each encoder shows if it works, or the short error of
GStreamer. Hardware without an encoder shows what it lacks:

| Reason | What to do |
|---|---|
| The driver of the GPU is missing | Install the driver of the maker or of the distribution |
| A GStreamer plugin or VA-API driver is missing | Install the package that the page names |
| No permission for `/dev/dri/renderD…` | Put the account of the service in the group that owns it, usually `render` |
| The driver offers only a constant quality | Install the Intel firmware, and start the kernel with `i915.enable_guc=2` |
| `/dev/mpp_service` or `mpph264enc` is missing (Rockchip) | Use the image of the board maker |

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
restart. It looks for the encoder only one time, in the background. *Test again*
tests it again. The board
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

The same PC with the tests of 1.6.1. `LIBVA_DRIVER_NAME=nvidia` was set, and
other programs used the processor at the same time. The numbers are frames a second:

| Encoder | Short test | 1080p | 1440p | 4K |
|---|---|---|---|---|
| `nvh264enc` (NVIDIA) | works, selected | 293 to 357 | 140 to 216 | 76 to 101 |
| `vah264enc` (AMD) | works | 48 to 52 | 31 | 17 to 18 |
| `x264enc`, `openh264enc` | work | not measured | not measured | not measured |

The levels above 1080p30, with the test picture of TapKVM and a real client for
12 seconds. A decoder (FFmpeg) read each stream without an error:

| Encoder | 1080p60 | 1440p60 | 4K30 |
|---|---|---|---|
| `nvh264enc` (NVIDIA) | in use, 60 fps | in use, 60 fps | in use, 28 to 30 fps |
| `vah264enc` (AMD) | too slow, 48 fps | too slow, 28 fps | too slow, 13 fps |

The measurement gives the AMD encoder 1080p30, so TapKVM does not use the other
sizes with it. For this test, a false measurement was in the database. After
10 seconds, TapKVM went back to 1080p30 each time.

With the NVIDIA card hidden (`CUDA_VISIBLE_DEVICES=-1`), `nvh264enc` failed its
test, and TapKVM used the AMD encoder.

## Video decoding in the desktop client (1.6.1)

Run with the Linux client on the same PC: Ryzen 5 7600 with Raphael graphics + GeForce RTX 4070 SUPER,
Ubuntu 26.04, Mesa 26.2, NVIDIA driver 620.73. The streams came from the
encoders `nvenc`, `va`, `x264` and `openh264`, with 300 frames each. They were
1080p, 1440p and 2160p.

| Decoder | Result |
|---|---|
| Vulkan Video, NVIDIA | 300/300 frames of each stream, no frame of delay |
| Vulkan Video, AMD | 300/300 frames of each stream, no frame of delay |
| OpenH264 (software) | 300/300 frames of each stream, no frame of delay |

Colours differ from OpenH264 by at most 1 of 255, and from the source picture by
at most 6. The decoders also played thousands of frames with many changes of the
size, and the memory did not grow ([TESTING.md](TESTING.md#1c-decoders-with-real-graphics-chips)). Up to 1.5.1, the client lost
most frames of the AMD encoder (`va`) in software: 280 of 300.

The Windows
client uses Vulkan Video too, and the Mac client uses VideoToolbox. On Windows,
select *Hardware* to use it. What a computer needs: [CLIENT.md](CLIENT.md#video-decoding).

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

**Which one to use: look at the voltage of the serial pins or of the USB-serial cable.**

| TapKVM side | Best choice | Other choice |
|---|---|---|
| **3.3 V** (Raspberry Pi and almost all other boards, 3.3 V cables) | **Raspberry Pi Pico or Pico 2**: three wires, no other parts | Arduino Micro with a logic level converter |
| **5 V** (5 V USB-serial cables and modules) | **Arduino Micro**: three wires, no other parts | Pico or Pico 2 with a logic level converter |
| **1.8 V** (for example ODROID-XU4) | Pico or Pico 2 with a logic level converter | Arduino Micro with a logic level converter |

*Settings → Remote control* and `sudo tapkvm-server admin kvm status` show the choice for your board.

These small boards can be the bridge. The rule: the **main chip** of the
board must have USB. A USB socket that goes to a USB-to-serial chip is not
enough.

| Board | Firmware |
|---|---|
| **Raspberry Pi Pico**, **Pico W**, **Pico 2** and **Pico 2 W** (3.3 V, no resistors) | a UF2 file from the server release: copy it to the board one time. After that, [TapKVM updates it](../firmware/README.md#update-from-tapkvm). The LED of a W board stays off, and its radio is not used. [Wires](WIRING.md#raspberry-pi-pico-or-pico-2) |
| Other RP2040 boards with the pins of a Pico | the UF2 file for the Pico |
| Arduino Nano RP2040 Connect | [its own build](../firmware/README.md#arduino-nano-rp2040-connect) |
| Arduino Leonardo, Micro, Pro Micro (ATmega32U4) | `firmware/arduino` (C++ sketch for the Arduino IDE) |
| Arduino Zero, MKR boards, Nano 33 IoT (SAMD21) | `firmware/arduino` (C++ sketch for the Arduino IDE) |
| ESP32-**S2** / ESP32-**S3** boards, Arduino Nano ESP32 | `firmware/arduino` (C++ sketch for the Arduino IDE) |

| Cannot work | Why |
|---|---|
| Arduino Uno, Mega, classic Nano, Nano Every | USB goes to a serial chip (CH340, FT232, ATmega16U2) |
| NodeMCU, Wemos D1 (ESP8266) | no USB in the chip |
| ESP32 boards without S2/S3 in the name | no USB in the chip (they could do Bluetooth, but a DVR cannot pair with it) |

5 V Arduinos (Leonardo, Micro, 5 V Pro Micro): the RX pin of the Pi takes
only 3.3 V. Connect only Pi TX → Arduino RX and GND, or put a logic level converter
in the return wire. [WIRING.md](WIRING.md#one-way-or-two-way-connection-of-the-micro) shows both options.

[WIRING.md](WIRING.md) shows the wires of a Pico, an Arduino Micro and the C790 in large drawings.

The USB cable of the adapter goes to the HDMI source. Do not put it in the TapKVM device. The loop test in [WIRING.md](WIRING.md#loop-test) is the only exception.
On a Raspberry Pi Zero 2 W, 3, 4, 400, 5 or 500, run `setup-pi.sh --serial-adapter` one time. It gives the serial
pins to the adapter. The serial console goes off, and Bluetooth too, except on a Pi 5 or 500 (D195, D253).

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
- On another Raspberry Pi (for example a Pi 2), the serial pins must be free: `sudo raspi-config` → *Interface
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
  click, if the source supports an absolute pointer. An Arduino always shows
  as both, on one USB interface with the keyboard (D241). A Pico does this for
  *Absolute* only. For *Relative*, each mouse has its own interface (D254).
- If the pointer moves and the clicks do nothing: a Pico needs firmware 1.7.1
  or later. With an Arduino, select *Absolute*.
- *The source is*: select *A computer* for a PC. The BIOS then accepts the keyboard. A key wakes a PC
  that sleeps. The back and forward buttons, F13 to F24, media keys, and Japanese and Korean keys also work (D246). A Pico does this, and an Arduino has only the plain keyboard and mouse.
- A CH9329 is slow at 9600 baud. *New speed of the module* stores a faster speed in it (D247).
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
   `video_args`, and its place in `LINUX_ORDER` (files in `pipeline/`).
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
