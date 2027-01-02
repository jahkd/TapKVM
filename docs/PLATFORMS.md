# Which build is for which device

Pick by device and operating system. `<v>` is the version of the part.

- **The box (server):** the newest release with the tag `server-v…`.
- **The clients (computers and Android):** the newest release with the tag `client-v…`.

- **iPhone and iPad:** no file. Build the app on a Mac (below).

Both are on the [releases page](https://github.com/jahkd/TapKVM/releases). A
box and its clients can have different versions. The release that GitHub marks
"Latest" has the files of both parts.

The column "Build folder" is for people who build TapKVM. A build on your
computer has both parts: `dist/prod/bin/` for production and `dist/dev/bin/`
for development ([BUILD.md](https://github.com/jahkd/TapKVM/blob/main/docs/BUILD.md#the-dist-folder-d142)).

Names such as `scripts/…`, `distros/` and `docs/…` are files in the
[TapKVM repository](https://github.com/jahkd/TapKVM). Numbers such as D143 are
entries in [DECISIONS.md](https://github.com/jahkd/TapKVM/blob/main/docs/DECISIONS.md).

## What runs where

| Device | System | Server (the box) | Client (the screen) |
|---|---|---|---|
| **Raspberry Pi 3B, 3B+ and 4** | 64-bit (ARM64) | ✅ `arm64` | ✅ `arm64` |
| **Raspberry Pi 3B, 3B+ and 4** | 32-bit (ARMv7) | ✅ `armhf` | ✅ `armhf` |
| **Raspberry Pi 5** | 64-bit (ARM64) | ✅ `arm64` | ✅ `arm64` |
| **Raspberry Pi Zero 2 W** | 64-bit (ARM64) or 32-bit (ARMv7) | ✅ `arm64`, `armhf` | ✅ `arm64`, `armhf` (slow: it has only 512 MB of memory) |
| Raspberry Pi 2 | 32-bit (ARMv7) | ✅ `armhf` | ✅ `armhf` |
| Other ARM boards (Radxa, Orange Pi and more) | 64-bit Linux | ✅ `arm64` | ✅ `arm64` |
| **PC or server with Linux** (Intel or AMD) | 64-bit (x86-64, x64) | ✅ `amd64` | ✅ `amd64` |
| PC with Windows | x64 or ARM64 | ❌ | ✅ setup program (`.exe`) or `.zip` |
| Mac with Apple Silicon | macOS | ❌ | ✅ `.dmg` |
| Phone or tablet | Android 13 or newer | ❌ | ✅ `.apk` |
| Chromebook, or a PC with FydeOS | ChromeOS or FydeOS with Android apps (Android 13 or newer) | ❌ | ✅ `.apk` |
| iPhone or iPad | iOS or iPadOS 18 or newer | ❌ | ✅ built on a Mac ([IOS.md](https://github.com/jahkd/TapKVM/blob/main/docs/IOS.md)) |
| RISC-V board | 64-bit Linux | ✅ `riscv64` | ❌ |
| Old PC (32-bit x86, i386, i686) | any | ❌ | ❌ |
| Raspberry Pi Zero, Zero W and 1 (ARMv6) | any | ❌ | ❌ |

`arm64`, `armhf`, `amd64` and `riscv64` are the names in the package files. The Linux client needs a desktop. A ✅ means that each release has a package for the device. CI installs the `amd64` build in nine container images of six Linux distributions. It also tests the ARM packages on an imitated ARM processor.

## The box (server)

These files are in the server releases (`server-v…`).

| Device | Operating system | Build folder (`dist/prod/bin/…`) | Release files |
|---|---|---|---|
| **Raspberry Pi 3B, 3B+, 4, 5, Zero 2 W** | 64-bit (recommended) | `linux-aarch64` | `tapkvm-server_<v>_arm64.deb`, `tapkvm-<v>-aarch64-unknown-linux-musl.tapkvmpkg` |
| **Raspberry Pi 3B, 3B+, 4, Zero 2 W**, Pi 2 | 32-bit | `linux-armv7` | `tapkvm-server_<v>_armhf.deb`, `tapkvm-<v>-armv7-unknown-linux-musleabihf.tapkvmpkg` |
| Radxa, Orange Pi and other 64-bit ARM boards | any 64-bit Linux | `linux-aarch64` | as for the Pi 3B and up, 64-bit |
| RISC-V boards | any Linux | `linux-riscv64` | `tapkvm-server_<v>_riscv64.deb`, `…-riscv64gc-unknown-linux-musl.tapkvmpkg` |
| PC or server | Linux x86-64 | `linux-x86_64` | `tapkvm-server_<v>_amd64.deb`, `…-x86_64-unknown-linux-musl.tapkvmpkg` |

For Fedora and Enterprise Linux, the release also has the server as
`tapkvm-server-<v>-1.<arch>.rpm` (`x86_64`, `aarch64`, `armv7hl`, `riscv64`).

The server is released for Linux only (D143). There is no client for RISC-V
boards (D144).

**32-bit systems need an ARMv7 processor or newer** (Pi 2, 3, 4, Zero 2 W). The
Raspberry Pi Zero, Zero W and Pi 1 have an ARMv6 processor. From 1.4.0, the
packages and the installer refuse these boards (D194). The last version for them
is 1.3.2. GitHub has no files of it now. Its source is the commit `f5f29bb`.

**A 32-bit Pi 2, 3, 4 or Zero 2 W with the `.deb` of 1.3.2 or older** does not find
1.4.0 by itself. Install `tapkvm-server_<v>_armhf.deb` by hand one time. After
that, updates work as before.

**Raspberry Pi 3B and up:** the server files are in the newest server release,
and the client files are in the newest client release. To build both for this
board: `scripts/build-all.sh pi-3` (add `--variant dev` for a development build).

`scripts/deploy-pi.sh <user>@<address>` picks the right build for the device by itself.

## Linux distributions for the box

The installer supports these distributions (`distros/`). The list that the
tests use is `scripts/lib/distro-images.txt`. CI and `scripts/check.sh --distros`
(`scripts/test-distros.sh`, D142) run these tests on each distribution, in a
plain container:

- the unit tests (no systemd, NetworkManager or Wi-Fi)
- our package installed with its dependencies, `--version` checked and the
  package removed
- the upgrade from the previous release with settings and data kept (.deb and
  .rpm)
- the installer's OS detection and package step
- the whole installer with systemd running: both services active, the admin page
  answers, and an update package installs
  (`scripts/test-systemd-install.sh`).

Wi-Fi, video capture and the USB keyboard/mouse are tested on real hardware only.

| Distribution | Container image | Package | Tested in CI |
|---|---|---|---|
| Raspberry Pi OS (32- and 64-bit) | — | `.deb`, update package | the ARM packages under qemu |
| Debian 13 | `debian:13` | `.deb` | unit tests, package, upgrade, installer, services |
| Debian 12 | `debian:12` | `.deb` | unit tests, package, upgrade, installer, services |
| Ubuntu 26.04 | `ubuntu:26.04` | `.deb` | unit tests, package, upgrade, installer, services |
| Ubuntu 24.04 | `ubuntu:24.04` | `.deb` | unit tests, package, upgrade, installer, services |
| Fedora 44 | `fedora:44` | `.rpm` | unit tests, package, upgrade, installer, services |
| Rocky Linux 9 | `rockylinux:9` | `.rpm` | unit tests, package, upgrade, installer, services |
| AlmaLinux 9 | `almalinux:9` | `.rpm` | unit tests, package, upgrade, installer, services |
| AlmaLinux 10 | `almalinux:10` | `.rpm` | unit tests, package, upgrade, installer, services |
| Arch Linux | `archlinux:latest` | update package (`.tapkvmpkg`) and client tarball | unit tests, package (unpacked as on a device), installer, services |
| Armbian, other Debian or Ubuntu derivatives | — | `.deb` | no (detected through `ID_LIKE`) |
| Alpine, DietPi, openSUSE | `alpine:3.21` | — | no: refused by the installer, which says why (`scripts/test-installer.sh` without arguments checks Alpine) |

## The client (a window)

These files are in the client releases (`client-v…`).

| Computer | Build folder (`dist/prod/bin/…`) | Release file |
|---|---|---|
| Windows x64 | `windows-x64` (`tapkvm-client.exe`) | `tapkvm-client-<v>-windows-x64-setup.exe`, `tapkvm-client-<v>-windows-x64.zip` |
| Windows on ARM | `windows-arm64` (`tapkvm-client.exe`) | `tapkvm-client-<v>-windows-arm64-setup.exe`, `tapkvm-client-<v>-windows-arm64.zip` |
| Linux PC | `linux-x86_64` (`tapkvm-client`) | `tapkvm-client_<v>_amd64.deb`, `tapkvm-client-<v>-1.x86_64.rpm`, `tapkvm-client-<v>-linux-x86_64.tar.gz` |
| **Raspberry Pi 3B and up**, other ARM, 64-bit desktop | `linux-aarch64` (`tapkvm-client`) | `tapkvm-client_<v>_arm64.deb`, `tapkvm-client-<v>-1.aarch64.rpm`, `tapkvm-client-<v>-linux-aarch64.tar.gz` |
| **Raspberry Pi 3B and up**, Pi 2, 32-bit desktop | `linux-armv7` (`tapkvm-client`) | `tapkvm-client_<v>_armhf.deb`, `tapkvm-client-<v>-1.armv7hl.rpm`, `tapkvm-client-<v>-linux-armv7.tar.gz` |
| Older Linux (glibc 2.17 to 2.34: Rocky Linux and AlmaLinux 8 and 9, Ubuntu 18.04 and 20.04, Debian 10 and 11, Amazon Linux 2) | `linux-<arch>` (`tapkvm-client-compat`) | `tapkvm-client-compat_<v>_<arch>.deb`, `tapkvm-client-compat-<v>-1.<arch>.rpm`, `tapkvm-client-<v>-linux-<arch>-compat.tar.gz` (D153) |
| Mac with Apple Silicon (M series) | `macos-apple-silicon`, built on a Mac with `scripts/build-macos.sh` | `TapKVM-<v>-macos-apple-silicon.dmg` |
| Mac with an Intel processor | not supported from 1.0.15 (D147: macOS itself is dropping Intel Macs) | none |
| Android 13 and newer (phones and tablets) | `android` (`tapkvm-android.apk`), built with `scripts/build-android.sh` (D157, [ANDROID.md](https://github.com/jahkd/TapKVM/blob/main/docs/ANDROID.md)) | `tapkvm-android-<v>.apk`, signed with the project's Android key (D160) |
| iPhone and iPad, iOS or iPadOS 18 and newer | not in `dist/`. `scripts/build-ios.sh` on a Mac makes it (D231, [IOS.md](https://github.com/jahkd/TapKVM/blob/main/docs/IOS.md)) | none: Apple lets only signed apps start |

The Linux client needs glibc 2.35 or newer. Examples are Debian 12 (bookworm),
Raspberry Pi OS bookworm, Ubuntu 22.04, Fedora 36 and newer versions of these. Older systems use `tapkvm-client-compat` (D153). There is no client for
ARMv6 (Pi Zero W, Pi 1) or RISC-V.

The program is called `tapkvm-client` everywhere. It is a window program with
no command-line commands: `tapkvm-client [SERVER] [--fullscreen]` opens the
window, optionally connected to a saved server and full screen. The Linux
package also installs `tapkvm-viewer` (the name up to 1.0.14) as a link to it.

**What each desktop has**

| | Windows | macOS | Linux PC | Raspberry Pi 3B and up |
|---|---|---|---|---|
| Client window: picture, sound, remote keyboard and mouse, recording, per-server settings | yes | yes | yes | yes |
| Installer | setup program, or a zip without installation | disk image | `.deb`, `.rpm` | `.deb`, or `scripts/deploy-client.sh` over SSH |
| Screen that only shows the box (Preferences → Full screen at login) | yes | yes | yes | yes |
| Built on the release machine | yes | no: on a Mac, `scripts/build-macos.sh` | yes | yes |

**What the Android app has:** picture, sound, remote keyboard and mouse, snapshots
and recording. It also has macros and power actions, and a volume and a picture size
for each box ([ANDROID.md](https://github.com/jahkd/TapKVM/blob/main/docs/ANDROID.md)).
The app for iPhone and iPad has the same functions, except start after boot, kiosk mode
and its own updates.

## The keyboard and mouse adapter (firmware)

These files are in the server releases (`server-v…`) and in the release "Latest". They
have the version of the server. The
[firmware guide](https://github.com/jahkd/TapKVM/blob/main/firmware/README.md) has the steps.

| Board | Release file |
|---|---|
| Raspberry Pi Pico, Pico W, and other RP2040 boards with the pins of a Pico | `tapkvm-hid-bridge-<v>-pico.uf2` |
| Raspberry Pi Pico 2, Pico 2 W | `tapkvm-hid-bridge-<v>-pico2.uf2` |
| Arduino boards with USB on the main chip, ESP32-S2 and ESP32-S3 | `tapkvm-hid-bridge-<v>-arduino.ino`, a sketch for the Arduino IDE |

A CH9329 module needs no firmware. `tapkvm-hid-bridge-<v>-licenses.txt` has the licences.

## What a Raspberry Pi 3B and up changes for the box

- The HDMI capture board plugs into the camera connector, which has two lanes
  on every Pi except the Compute Modules and the Pi 5. Thus the board can take
  in the same video as on a Pi Zero. This is up to 1920×1080 at 50 Hz, and
  1600×900 or smaller at 60 Hz, never 1080p at 60 Hz. At 1080p, the box asks
  the source for at most 30 Hz. The fastest mode tested is 1280×1024 at 60 Hz.
- The faster processor mostly helps the admin page, still pictures, and
  several people who watch at the same time.
- A Pi 3B and 3B+ cannot act as a USB keyboard and mouse: their USB ports
  only work as hosts. Remote control there needs a serial adapter,
  for example a Raspberry Pi Pico ([WIRING.md](WIRING.md)). A Pi 5 also needs the adapter. The
  Zero 2 W, and the Pi 4 through its USB-C port, can do it themselves.
