# Raspberry Pi Zero W — what we learned on the real board

The reference board (with a C790 / TC358743 HDMI-to-CSI bridge).

- **One core, 512 MB.** 1080p30 capture works but leaves little headroom. The
  default HDMI-in mode that the box offers to the source is 720p30 (D45).
  Encryption runs in software. This CPU has no AES instructions, so ChaCha20 is
  the first choice.
- **Encoder (`v4l2h264enc`, VideoCore):** the maximum is 1080p30. In
  constant-bitrate mode, the encoder does not start on Raspberry Pi OS Trixie.
  The pipeline sets the level and keeps the default rate control (see the golden
  snapshot).
- **Wi-Fi (`brcmfmac` over SDIO):** can hang while the rest of the board runs.
  Power saving is off. The self-repair loads the driver again, and as a last
  step it restarts the board (D61).
- **USB:** only the port marked `USB` is a data port. With the `dwc2` overlay in
  peripheral mode, it is device-only (remote keyboard/mouse, D44). With some
  hosts, full speed is more reliable than high speed. `PWR IN` is power only.
- **Power:** the two micro-USB ports share 5 V. If only the data port of a hub
  supplies power, the voltage can drop when Wi-Fi transmits.
  `vcgencmd get_throttled` shows these drops.
- **CSI:** 2 lanes: 1080p60 does not fit. The box asks the source for 1080p at
  30 Hz at most, or for 60 Hz up to 1600×900. The fastest mode tested is
  1280×1024 at 60 Hz.
- **Swap/logs:** Raspberry Pi OS Trixie includes `rpi-swap` (zram). The
  installer does not change it.
- **CPU load and heat (D133):** at 6 Mbit/s the board ran at about 75 % CPU and
  64 °C, mostly for encryption and the Wi-Fi driver. The Wi-Fi drops occurred
  with the heat. The board profile sets the maximum bitrate to 2.5 Mbit/s
  (`max_bitrate_kbps`), and the quality levels scale to it.
