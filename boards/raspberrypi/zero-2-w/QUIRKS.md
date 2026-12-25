# Raspberry Pi Zero 2 W — what to know

The Zero W had the same camera path, Wi-Fi driver and USB port. These facts come from that
board. TapKVM no longer has a version for it (D194).

- **Encoder (`v4l2h264enc`, VideoCore):** the maximum is 1080p30. In
  constant-bitrate mode, the encoder does not start on Raspberry Pi OS Trixie.
  The pipeline sets the level and keeps the default rate control (see the golden
  snapshot).
- **CSI:** 2 lanes: 1080p60 does not fit. The box asks the source for 1080p at
  30 Hz at most, or for 60 Hz up to 1600×900. The fastest mode seen is
  1280×1024 at 60 Hz.
- **Wi-Fi (`brcmfmac` over SDIO):** can hang while the rest of the board runs.
  Power saving is off. The self-repair loads the driver again, and as a last
  step it restarts the board (D61).
- **USB:** only the port marked `USB` is a data port. With the `dwc2` overlay in
  peripheral mode, it is device-only (remote keyboard/mouse, D44). With some
  hosts, full speed is more reliable than high speed. `PWR IN` is power only.
- **Power:** the two micro-USB ports share 5 V. If only the data port of a hub
  supplies power, the voltage can drop when Wi-Fi transmits.
- **Swap/logs:** Raspberry Pi OS Trixie includes `rpi-swap` (zram). The
  installer does not change it.
