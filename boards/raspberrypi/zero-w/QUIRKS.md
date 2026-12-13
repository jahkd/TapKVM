# Raspberry Pi Zero W — what we learned on the real board

The reference board (with a C790 / TC358743 HDMI-to-CSI bridge).

- **One core, 512 MB.** 1080p30 capture works but leaves little headroom; the
  default HDMI-in mode offered to the source is 720p30 (D45). Encryption in
  software: ChaCha20 is preferred over AES, which this CPU has no instructions for.
- **Encoder (`v4l2h264enc`, VideoCore):** tops out at 1080p30. Constant-bitrate
  mode makes it refuse to start on Raspberry Pi OS Trixie; the pipeline pins the
  level and leaves rate control at the default (see the golden snapshot).
- **Wi-Fi (`brcmfmac` over SDIO):** can hang while the rest of the board runs.
  Power saving is turned off, and the self-repair reloads the driver, then
  reboots as a last resort (D61).
- **USB:** only the port marked `USB` is a data port; with the `dwc2` overlay in
  peripheral mode it becomes device-only (remote keyboard/mouse, D44). Full
  speed is more reliable than high speed with some hosts. `PWR IN` is power only.
- **Power:** the two micro-USB ports share 5 V. Powering from a hub's data
  port alone can brown out when Wi-Fi transmits; `vcgencmd get_throttled` shows it.
- **CSI:** 2 lanes: 1080p30 or 720p60 at most from the TC358743.
- **Swap/logs:** Raspberry Pi OS Trixie ships `rpi-swap` (zram); the installer
  leaves it alone.
- **CPU load and heat (D133):** at 6 Mbit/s the board ran at about 75 % CPU and
  64 °C, mostly encryption and the Wi-Fi driver, and the heat went with Wi-Fi
  drops. Its profile caps the bitrate at 2.5 Mbit/s (`max_bitrate_kbps`); the
  quality levels scale to it.
