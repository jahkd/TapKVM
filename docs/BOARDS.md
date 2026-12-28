# Supported boards

TapKVM has a profile for each of these 74 boards. It finds the board by itself. The
values come from the device trees of Linux and from vendor documentation. Another Linux
board or a PC uses a general profile and works in the same way.

- **HDMI capture:** *CSI* is a C790 board on the camera connector. *HDMI input* is a
  connector on the board. All boards with USB can use a USB capture card.
- **Keyboard and mouse:** a USB port that can act as a keyboard, or *adapter*: a small
  extra board ([HARDWARE.md](HARDWARE.md)).
- **1080p:** the most frames a second that TapKVM sends in 1080p. A board with
  60 needs the encoder of its vendor kernel for it, else it has 30.

This file is made from [boards/](../boards/README.md). To update it, run
`TAPKVM_REGEN_GOLDEN=1 cargo test -p tapkvm-server golden`.

| Board | HDMI capture | Keyboard and mouse | 1080p | Notes |
|---|---|---|---|---|
| BeagleBone Black | USB card | mini-USB, or micro-USB on the Black Wireless (USB0, also a power input) | 5 | One Cortex-A8 core and no encoder: low resolution and frame rate only. BeagleBoard images run bb-usb-gadgets on the USB client port. Disable it before turning on remote keyboard/mouse. |
| BeaglePlay (AM625) | USB card | USB-C (also the power input: use a power/data splitter) | 15 | Four Cortex-A53 cores and no video encoder: software x264. BeagleBoard images run their own USB gadget on the USB-C port. Disable it before turning on remote keyboard/mouse. |
| BeagleY-AI (AM67A) | USB card | adapter | 30 | Raspberry Pi style header. Its video encoder needs TI's kernel. Expect software x264. USB grabber. |
| CM3588 NAS Kit (RK3588) | **HDMI input** or USB card | adapter | 60 | The HDMI input is on the NAS carrier board. MPP encoder on vendor kernels. |
| Khadas Edge2 (RK3588S) | USB card | adapter | 60 | No HDMI input: USB grabber. MPP encoder on vendor kernels. |
| Khadas VIM3 (A311D) | USB card | USB-C (also the power input) | 30 | USB grabber, software x264. Mainline sets the USB-C port to device mode: remote keyboard/mouse without overlays. |
| Khadas VIM3L (S905D3) | USB card | USB-C (also the power input) | 15 | USB grabber, software x264 on four small cores, slower than the VIM3. Mainline sets the USB-C port to device mode. |
| Khadas VIM4 (A311D2) | USB card | adapter | 30 | TapKVM does not support the HDMI input or the encoder of the vendor kernel. Use a USB grabber with that kernel: the mainline device tree has no USB yet. |
| Libre Computer Le Potato / Sweet Potato (AML-S905X-CC) | USB card | adapter | 15 | USB grabber, software x264 (no encoder in mainline). Libre Computer ships 64-bit and 32-bit images. |
| Libre Computer Renegade (ROC-RK3328-CC) | USB card | adapter | 15 | USB grabber, software x264 (no H.264 encoder in mainline). All USB controllers are set to host. |
| NanoPC-T4 (RK3399) | USB card | adapter | 30 | USB grabber, software x264 (no H.264 encoder in mainline). The mainline device tree has no role switch for the USB-C port. |
| NanoPC-T6, T6 LTS and T6 Plus (RK3588) | **HDMI input** or USB card | USB-C (OTG) | 60 | Built-in HDMI input, on in the mainline and vendor device trees. MPP encoder on vendor kernels. |
| NanoPi M4 / M4V2 / M4B (RK3399) | USB card | adapter | 30 | USB grabber, software x264 (no H.264 encoder in mainline). The mainline device tree has no role switch for the USB-C port. |
| NanoPi M5 (RK3576) | USB card | adapter | 60 | No HDMI input: USB grabber. MPP encoder on vendor kernels. |
| NanoPi M6 (RK3588S) | USB card | adapter | 60 | No HDMI input: USB grabber. MPP encoder on vendor kernels. |
| NanoPi R4S (RK3399) | USB card | adapter | 30 | Router board without HDMI output. USB grabber, software x264 (no H.264 encoder in mainline). |
| NanoPi R5S / R5C (RK3568) | USB card | adapter | 30 | Router board with USB 3.0 ports for a USB grabber. MPP encoder on FriendlyElec kernels. |
| NanoPi R6C (RK3588S) | USB card | adapter | 60 | Like the NanoPi R6S, with an M.2 slot. USB grabber. MPP encoder on vendor kernels. |
| NanoPi R6S (RK3588S) | USB card | adapter | 60 | Router board: no GPIO header, no Wi-Fi, no USB device port. A streamer with a USB grabber. MPP encoder on FriendlyElec images. |
| NanoPi R76S (RK3576) | USB card | adapter | 60 | No HDMI input: USB grabber on the only USB data port. A USB keyboard/mouse adapter also needs a hub. MPP encoder on vendor kernels. |
| NVIDIA Jetson AGX Orin Developer Kit | USB card | adapter | 60 | Hardware encoder with NVIDIA's JetPack only: a mainline kernel uses software x264. USB grabber. |
| NVIDIA Jetson Orin Nano (Super) Developer Kit | USB card | adapter | 30 | The Orin Nano has no hardware video encoder (the Orin NX and AGX do): software x264 on six cores. USB grabber. Some Super kits report themselves as Orin NX: set TAPKVM_BOARD=nvidia/jetson-orin-nano there. |
| NVIDIA Jetson Orin NX | USB card | adapter | 60 | Hardware encoder with NVIDIA's JetPack only. Some Orin Nano kits report this name but have no encoder: set TAPKVM_BOARD=nvidia/jetson-orin-nano there. |
| ODROID-C4 (S905X3) | USB card | micro-USB (OTG, not the power input) | 15 | USB grabber, software x264 (no encoder in mainline). |
| ODROID-HC4 (S905X3) | USB card | adapter | 15 | USB grabber, software x264 (no encoder in mainline). The only USB port is a USB 2.0 host port: the grabber uses it. |
| ODROID-M1 (RK3568) | USB card | adapter | 30 | USB grabber. MPP encoder on Hardkernel kernels. The micro-USB port shares its data lines with the lower USB 3.0 port. |
| ODROID-M1S (RK3566) | USB card | adapter | 30 | USB grabber. MPP encoder on Hardkernel kernels. The micro-USB OTG port is separate from the USB-C power input. |
| ODROID-M2 (RK3588S) | USB card | USB-C (OTG) | 60 | No HDMI input: USB grabber. MPP encoder on vendor kernels. |
| ODROID-N2 / N2+ (S922X) | USB card | micro-USB (OTG, not the power input) | 30 | USB grabber, software x264 on six cores (no encoder in mainline). |
| ODROID-N2L (S922X) | USB card | adapter | 30 | USB grabber, software x264 on six cores. It has no Ethernet: connect a USB network adapter to the USB 2.0 port (the USB 3.0 port is unreliable with some adapters). |
| Orange Pi 3 / 3 LTS (H6) | USB card | adapter | 15 | USB grabber, software x264. The kernel keeps USB0 in host mode, because the board cannot switch its 5 V: remote keyboard/mouse needs an adapter. |
| Orange Pi 3B (RK3566) | USB card | adapter | 30 | USB grabber. MPP encoder on vendor kernels. |
| Orange Pi 4 LTS (RK3399) | USB card | USB-C (OTG) | 30 | USB grabber, software x264 (no H.264 encoder in mainline). The device tree comes from Armbian or Xunlong, not from mainline. |
| Orange Pi 4 Pro (A733) | USB card | adapter | 30 | USB grabber, software x264. Orange Pi images do not give the board name: use Armbian or select the board by hand. |
| Orange Pi 4A (T527) | USB card | adapter | 15 | USB grabber, software x264 on eight cores. The OTG controller is on a USB-A port in host mode: remote keyboard/mouse needs an adapter. |
| Orange Pi 5 (RK3588S) | USB card | USB-C data port (not the power port) | 60 | No HDMI input: USB grabber. MPP encoder (mpph264enc) on Orange Pi OS / vendor kernels. Software x264 on mainline. |
| Orange Pi 5 Max (RK3588) | USB card | adapter | 60 | No HDMI input (two HDMI outputs): USB grabber. MPP encoder on vendor kernels. |
| Orange Pi 5 Plus (RK3588) | **HDMI input** or USB card | USB-C data port (not the power port) | 60 | Built-in HDMI input (RK3588 hdmirx): on by default in mainline kernels. On vendor 6.1 kernels enable the rk3588-hdmirx overlay (orangepi-config / armbian-config). MPP encoder on vendor kernels. |
| Orange Pi 5 Pro (RK3588S) | USB card | adapter | 60 | Like the Orange Pi 5, with on-board Wi-Fi (AP6256). USB grabber. MPP encoder on vendor kernels. |
| Orange Pi 5 Ultra (RK3588) | **HDMI input** or USB card | adapter | 60 | Built-in HDMI input in place of the second HDMI output of the 5 Max. MPP encoder on vendor kernels. |
| Orange Pi 5B (RK3588S) | USB card | USB-C data port (not the power port) | 60 | Like the Orange Pi 5, with eMMC and on-board Wi-Fi. USB grabber. MPP encoder on vendor kernels. |
| Orange Pi Zero 2W (H618) | USB card | USB-C (USB0, also the power input) | 15 | USB grabber, software x264 (no hardware encoder): 720p is the realistic mode. One USB-C port is power and USB device at once. Connect the grabber to the other port. |
| Orange Pi Zero 3 (H618) | USB card | USB-C (also the power input) | 15 | USB grabber, software x264 (no hardware encoder): 720p is the realistic mode. The USB-C port is power and USB device at once, like a Pi Zero. |
| Orange Pi Zero 3W (A733) | USB card | adapter | 30 | USB grabber, software x264. No Ethernet port. Orange Pi images do not give the board name: use Armbian or select the board by hand. |
| Orange Pi Zero 3W Pro (RK3576) | USB card | adapter | 60 | USB grabber. MPP encoder on vendor kernels. Remote keyboard/mouse needs an adapter. |
| Pine64 ROCK64 (RK3328) | USB card | adapter | 15 | USB grabber, software x264 (no H.264 encoder in mainline). All USB controllers are set to host. |
| Pine64 ROCKPro64 (RK3399) | USB card | adapter | 30 | USB grabber, software x264 (no H.264 encoder in mainline). The mainline device tree sets the USB-C port to host. |
| Radxa Cubie A5E (A527) | USB card | USB-C (also the power input) | 15 | USB grabber, software x264 on eight cores. The USB-C port is power and USB device at once. |
| Radxa Cubie A7A (A733) | USB card | USB-C (also the power input) | 30 | USB grabber, software x264. The USB-C port is power and USB device at once. Mainline Linux has no USB for it yet. |
| Radxa Cubie A7S (A733) | USB card | USB-C 1 (also the power input) | 30 | USB grabber, software x264. The USB-C 1 port is power and USB device at once. Mainline Linux has no USB for it yet. |
| Radxa Cubie A7Z (A733) | USB card | adapter | 30 | USB grabber, software x264. No Ethernet port. Mainline Linux has no USB for it yet. |
| Radxa Dragon Q6A (QCS6490) | USB card | adapter | 30 | No HDMI input: USB grabber. Set Hypervisor Override to Enabled in the UEFI setup before you use the hardware encoder, or the board can restart. |
| Radxa Dragon Q8B (SC8280XP) | USB card | adapter | 30 | No HDMI input: USB grabber. Use the Radxa or Armbian image, because the mainline kernel has no device tree for this board. |
| Radxa ROCK 3A (RK3568) | USB card | adapter | 30 | USB grabber. MPP encoder on vendor kernels. Remote keyboard/mouse needs an adapter. |
| Radxa ROCK 3B (RK3568) | USB card | adapter | 30 | USB grabber. MPP encoder on vendor kernels. Remote keyboard/mouse needs an adapter. |
| Radxa ROCK 3C (RK3566) | USB card | adapter | 30 | USB grabber. MPP encoder on vendor kernels. The mainline device tree sets the OTG controller to host. |
| Radxa ROCK 4 family: ROCK Pi 4A / 4B / 4C, 4SE, 4C+ (RK3399) | USB card | adapter | 30 | USB grabber, software x264 (no H.264 encoder in mainline). The mainline device tree sets the USB 3.0 OTG port to host. |
| Radxa ROCK 4D (RK3576) | USB card | adapter | 60 | No HDMI input: USB grabber. MPP encoder on vendor kernels. |
| Radxa ROCK 5 ITX (RK3588) | **HDMI input** or USB card | adapter | 60 | Mini-ITX board. Built-in HDMI input, on in the mainline and vendor device trees. MPP encoder on vendor kernels. |
| Radxa ROCK 5A (RK3588S) | USB card | adapter | 60 | No HDMI input: USB grabber. MPP encoder on Radxa OS. |
| Radxa ROCK 5B (RK3588) | **HDMI input** or USB card | USB-C (also the power input: use a power/data splitter) | 60 | Built-in HDMI input, on in the mainline and vendor device trees. MPP encoder on vendor kernels. |
| Radxa ROCK 5B+ (RK3588) | **HDMI input** or USB card | front USB-C (OTG, the back USB-C is the power input) | 60 | Built-in HDMI input, on in the mainline and vendor device trees. MPP encoder on vendor kernels. |
| Radxa ROCK 5C (RK3588S) | USB card | adapter | 60 | No HDMI input: USB grabber. MPP encoder on Radxa OS. |
| Radxa ROCK 5T (RK3588) | **HDMI input** or USB card | adapter | 60 | Built-in HDMI input, on in the mainline and vendor device trees. MPP encoder on vendor kernels. |
| Radxa ZERO 3W / 3E (RK3566) | USB card | adapter | 30 | Pi Zero size. USB grabber. MPP encoder on Radxa OS. The OTG USB-C port needs Radxa's rk3568-dwc3-peripheral overlay (rsetup) for remote keyboard/mouse. |
| Raspberry Pi (other models) | CSI or USB card | adapter | 30 | Any Raspberry Pi without its own directory (2, CM0, CM3, CM4S, future models): the common Pi settings, no USB gadget. |
| Raspberry Pi 3 (B, B+, A+) | CSI or USB card | adapter | 30 | The B and B+ have Ethernet, the A+ has only Wi-Fi. Remote keyboard/mouse needs an adapter on the serial pins. |
| Raspberry Pi 4 / CM4 | CSI or USB card | USB-C (also the power input: use a power/data splitter), micro-USB on the CM4 IO Board | 30 | 4-lane CSI on the CM4 only. The Pi 4's camera port is 2-lane (1080p30). |
| Raspberry Pi 400 | USB card | adapter | 30 | A Pi 4 in a keyboard: no camera connector, so a USB grabber, with the Pi 4 hardware encoder. |
| Raspberry Pi 5 / CM5 | CSI or USB card | adapter | 30 | No hardware H.264 encoder: software x264 (four fast cores). Pick the CSI port with PI5_PORT=cam0/cam1. |
| Raspberry Pi 500 / 500+ | USB card | adapter | 30 | A Pi 5 in a keyboard: no camera connector, so a USB grabber. No hardware encoder. |
| Raspberry Pi Zero 2 W | CSI or USB card | micro-USB marked USB (not PWR IN) | 30 | 512 MB RAM, four cores. The C790 connects to its 22-pin camera connector. |
| StarFive VisionFive 2 (JH7110) | USB card | USB-C (also the power input: use a power/data splitter) | 5 | No usable hardware encoder and x264 has no RISC-V vector code yet: keep the resolution and bitrate low. The USB-C port is a USB device port and the power input. |
| StarFive VisionFive 2 Lite (JH7110S) | USB card | adapter | 5 | Like the VisionFive 2, but its USB controller is in host mode. No usable hardware encoder: keep the resolution and bitrate low. |
