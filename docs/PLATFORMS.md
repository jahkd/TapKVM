# Which build is for which device

Every release and every build (`dist/prod/bin/` for production, `dist/dev/bin/`
for development builds; [BUILD.md](BUILD.md#the-dist-folder-d142)) has the same
set. Pick by device and operating system.

## The box (server) and the command-line client

| Device | Operating system | Build folder (`dist/prod/bin/…`) | Release files |
|---|---|---|---|
| Raspberry Pi Zero W, Pi 1 | Raspberry Pi OS (32-bit) | `linux-armv6` | `tapkvm-server_<v>_armhf.deb`, `tapkvm-<v>-arm-unknown-linux-musleabihf.tapkvmpkg` |
| **Raspberry Pi 3B, 3B+, 4, 5, Zero 2 W** | 64-bit (recommended) | `linux-aarch64` | `tapkvm-server_<v>_arm64.deb`, `tapkvm-<v>-aarch64-unknown-linux-musl.tapkvmpkg` |
| **Raspberry Pi 3B, 3B+, 4, Zero 2 W**, Pi 2 | 32-bit | `linux-armv7` | `tapkvm-server_<v>_armhf.deb`, `tapkvm-<v>-armv7-unknown-linux-musleabihf.tapkvmpkg` |
| Radxa, Orange Pi and other 64-bit ARM boards | any 64-bit Linux | `linux-aarch64` | as for the Pi 3B and up, 64-bit |
| RISC-V boards | any Linux | `linux-riscv64` | `tapkvm-server_<v>_riscv64.deb`, `…-riscv64gc-unknown-linux-musl.tapkvmpkg` |
| PC or server | Linux x86-64 | `linux-x86_64` | `tapkvm-server_<v>_amd64.deb`, `…-x86_64-unknown-linux-musl.tapkvmpkg` |
| PC | Windows x64 / Windows on ARM | `windows-x64` / `windows-arm64` | `tapkvm-server-<v>-windows-x64.zip` / `…-arm64.zip` (to try things out: no capture on Windows) |

The command-line client (`tapkvm-client`) is in the same folders and in the
`tapkvm-client…` release files of the same name.

**Raspberry Pi 3B and up in one download:** `tapkvm-<v>-raspberry-pi-3b-and-up.tar.gz`
holds the server, the command-line client and the desktop viewer for both the
64-bit and the 32-bit system, with a short README. To build just that set:
`scripts/build-all.sh pi-3` (add `--variant dev` for a development build).

`scripts/deploy-pi.sh <user>@<address>` picks the right build for the device by itself.

## Linux distributions for the box

The installer supports these (`distros/`; the list the tests use is
`scripts/lib/distro-images.txt`). On each, in a plain container, CI and
`scripts/check.sh --distros` (`scripts/test-distros.sh`, D142) run: the unit
tests (no systemd, NetworkManager or Wi-Fi), our package installed with its
dependencies, `--version` checked and the package removed, the upgrade from the
previous release with settings and data kept (.deb and .rpm), and the
installer's OS detection and package step. A full install with services
running is tested on a Raspberry Pi with Raspberry Pi OS only.

| Distribution | Container image | Package | Tested in CI |
|---|---|---|---|
| Raspberry Pi OS (32- and 64-bit) | — | `.deb`, update package | no: on a real Pi Zero W and Pi 3B before each release |
| Debian 13 | `debian:13` | `.deb` | unit tests, package, upgrade, installer |
| Debian 12 | `debian:12` | `.deb` | unit tests, package, upgrade, installer |
| Ubuntu 26.04 | `ubuntu:26.04` | `.deb` | unit tests, package, upgrade, installer |
| Ubuntu 24.04 | `ubuntu:24.04` | `.deb` | unit tests, package, upgrade, installer |
| Fedora 44 | `fedora:44` | `.rpm` | unit tests, package, upgrade, installer |
| Rocky Linux 9 | `rockylinux:9` | `.rpm` | unit tests, package, upgrade, installer |
| AlmaLinux 9 | `almalinux:9` | `.rpm` | unit tests, package, upgrade, installer |
| AlmaLinux 10 | `almalinux:10` | `.rpm` | unit tests, package, upgrade, installer |
| openSUSE Leap 15.6 | `opensuse/leap:15.6` | `.rpm` | unit tests, package, upgrade, installer |
| openSUSE Tumbleweed | `opensuse/tumbleweed` | `.rpm` | unit tests, package, upgrade, installer |
| Arch Linux | `archlinux:latest` | update package (`.tapkvmpkg`) and client tarball | unit tests, package (unpacked as on a device), installer |
| Armbian, other Debian or Ubuntu derivatives | — | `.deb` | no (detected through `ID_LIKE`) |
| Alpine, DietPi | `alpine:3.21` | — | refused by the installer, which says why (checked in CI) |

## The desktop viewer (a window)

| Computer | Build folder (`dist/prod/bin/…`) | Release file |
|---|---|---|
| Windows x64 | `windows-x64` (`tapkvm-client.exe`) | `tapkvm-viewer-<v>-windows-x64.zip` |
| Windows on ARM | `windows-arm64` (`tapkvm-client.exe`) | `tapkvm-viewer-<v>-windows-arm64.zip` |
| Linux PC | `linux-x86_64` (`tapkvm-viewer`) | `tapkvm-viewer_<v>_amd64.deb`, `tapkvm-viewer-<v>-1.x86_64.rpm`, `tapkvm-viewer-<v>-linux-x86_64.tar.gz` |
| **Raspberry Pi 3B and up**, other ARM, 64-bit desktop | `linux-aarch64` (`tapkvm-viewer`) | `tapkvm-viewer_<v>_arm64.deb`, `tapkvm-viewer-<v>-1.aarch64.rpm`, `tapkvm-viewer-<v>-linux-aarch64.tar.gz` |
| **Raspberry Pi 3B and up**, Pi 2, 32-bit desktop | `linux-armv7` (`tapkvm-viewer`) | `tapkvm-viewer_<v>_armhf.deb`, `tapkvm-viewer-<v>-1.armv7hl.rpm`, `tapkvm-viewer-<v>-linux-armv7.tar.gz` |
| Mac (M series, Intel, universal) | `macos-apple-silicon`, `macos-intel`, `macos-universal`, built on a Mac with `scripts/build-macos.sh` | `TapKVM-<v>-macos-….dmg` |

There is no desktop viewer for a Pi Zero W or Pi 1 (too slow to decode video
in software) or for RISC-V; use the command-line client there.

The program is called `tapkvm-client` everywhere (`tapkvm-viewer` when it
comes from the Linux viewer package, and in the Linux build folders, beside the
headless `tapkvm-client`): started normally it opens the viewer window, started
with a command it works in the terminal.

**What each desktop has**

| | Windows | macOS | Linux PC | Raspberry Pi 3B and up |
|---|---|---|---|---|
| Viewer window: picture, sound, remote keyboard and mouse, per-server settings | yes | yes | yes | yes |
| Command-line client | in the viewer | yes | yes | yes |
| Installer | `install.ps1` in the zip | disk image | `.deb`, `.rpm` | `.deb`, or `scripts/deploy-viewer.sh` over SSH |
| Screen that only shows the box (`kiosk enable`) | yes | yes | yes | yes, with hardware decoding |
| Built on the release machine | yes | no: on a Mac, `scripts/build-macos.sh` | yes | yes |

## What a Raspberry Pi 3B and up changes for the box

- The HDMI capture board plugs into the camera connector, which has two lanes
  on every Pi except the Compute Modules and the Pi 5. So what the board can
  take in is the same as on a Pi Zero: up to 1920×1080 at 50 Hz, 1280×1024 or
  smaller at 60 Hz, never 1080p at 60 Hz.
- The faster processor mostly helps the admin page, Remote Desktop and VNC
  still pictures, and several viewers at once.
- A Pi 3B and 3B+ cannot act as a USB keyboard and mouse: their USB ports
  only work as hosts. Remote control there needs a serial adapter
  (Settings → Remote control). The Zero, Zero 2 W, and the Pi 4 and 5 through
  their USB-C port, can do it themselves.
