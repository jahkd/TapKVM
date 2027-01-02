# TapKVM: self-hosted IP KVM for Raspberry Pi, other boards and Linux PCs

**TapKVM is an open-source KVM over IP: see and control a computer, server or DVR through the network**. It takes the HDMI picture of the source and shows it on your other devices. It is also the keyboard and mouse of the source. The box is a Raspberry Pi, another single-board computer or a Linux PC with an HDMI input. The HDMI source needs no software, so the box also works with its BIOS and its installer screens.

Server **1.8.0**, clients **1.8.0** · [Download](https://github.com/jahkd/TapKVM/releases/latest) · [Set up a box](docs/SETUP.md) · [User guide](docs/USER-GUIDE.md) · MIT licence

You need no cloud service and no online account: the box serves everything itself. Only the optional access over the internet uses Cloudflare. The server and the desktop app are native Rust programs.

## What it does

- **See the screen from anywhere in your network.** Watch in the app for Windows, macOS, Linux, Android, iPhone and iPad, or in a browser. The stream has up to 1080p at 30 frames a second on a Raspberry Pi. A PC with a fast graphics card sends 1080p or 1440p at 60, or 4K at 30. TapKVM tests each H.264 hardware encoder with a short video and uses the first one that works.
- **Several people can watch at the same time.** The quality adapts to the network. If the encoder has room for two streams, a slow or weak viewer gets a lighter one, and the others keep the full picture.
- **Control the source as if you were there.** Use the keyboard, the mouse, touch or a gamepad. You can also send text in six keyboard layouts, macros and special keys.
- **Repair a computer that does not start.** Push its power button through GPIO, start it with Wake-on-LAN, or open its serial console. A box with a USB device port can also show it a disk image as a USB drive.
- **The picture comes back by itself.** The box restarts the capture, scans the HDMI input again and reloads the driver when a fault occurs. The apps keep the last picture with a message during that time.
- **Reach it over the internet, if you want.** Your own Cloudflare tunnel carries the connection, encrypted from the app to the box.
- **Record and connect.** Record to a USB drive or a network share, or in the apps to your computer or phone. Send alerts to a webhook, ntfy or e-mail. Use the picture and the status in Home Assistant through RTSP and MQTT.
- **Manage all of it on one admin page.** It has users, Wi-Fi, backups, signed updates with rollback, logs, files, a terminal and security checks.

![Example: a Raspberry Pi 3B with a C790 capture board and a Raspberry Pi Pico controls an HDMI source](docs/images/wiring/system-normal.svg)

*An example with a Raspberry Pi 3B. [docs/WIRING.md](docs/WIRING.md) shows each wire.*

## What you need

| Part | Which one |
|---|---|
| **The box** | A Raspberry Pi: Zero 2 W, 2, 3, 4, 5, 400 or 500. Or another board: [74 boards have a profile](docs/BOARDS.md). Or an x86-64 PC with Linux |
| **An HDMI input** | A C790 (TC358743) board on the camera connector, a USB HDMI capture card, or the HDMI input that some RK3588 boards have |
| **Keyboard and mouse for the source** | A USB data cable on a Zero 2 W. A Pi 4 also needs a USB-C power/data splitter, because its device port is the power port. [Some other boards](docs/BOARDS.md) also have a device port. The Pi 2, 3, 5, 400 and 500, and PCs, use a small adapter. It is a Raspberry Pi Pico or Pico 2, an Arduino Micro or a CH9329. The W models of the Pico work too |
| **Power and storage** | The power supply for your board, and a microSD card of 8 GB or more for a Raspberry Pi. A Pi 3 and a Zero 2 W need 5 V and 2.5 A, and a Pi 5 needs 5 V and 5 A |
| **For sound with a C790** | Four wires from the C790 to the pins of the Pi |

The box runs on Raspberry Pi OS, Debian, Ubuntu, Fedora, Rocky Linux, AlmaLinux and Arch Linux. It needs a processor with ARMv7, ARM64, x86-64 or RISC-V 64. The Raspberry Pi 1, Zero and Zero W (ARMv6) are not supported.

More: [capture boards, encoders and adapters](docs/HARDWARE.md) · [systems and files for each device](docs/PLATFORMS.md) · [what was tested on real devices](docs/TESTING.md#what-was-tested-on-real-devices)

## Quick start

### Try it without hardware

This shows a test pattern in place of an HDMI source. You need Docker and a copy of this repository.

```bash
git clone https://github.com/jahkd/TapKVM && cd TapKVM
docker compose -f docker/compose.server.yml up --build -d
docker compose -f docker/compose.server.yml exec server cat /var/lib/tapkvm/admin-credentials.txt
```

Open `https://localhost:8443` and sign in with the name and the password from the last command.

### Set up a box

1. Install Raspberry Pi OS Lite (64-bit) and connect the HDMI input.
2. Download `tapkvm-server_<version>_arm64.deb` from the [newest release](https://github.com/jahkd/TapKVM/releases/latest) to the box. A 32-bit system uses the `armhf` file, a PC the `amd64` file and a RISC-V board the `riscv64` file.
   Fedora, Rocky Linux and AlmaLinux use the `.rpm` file. For Arch Linux, see [docs/PLATFORMS.md](docs/PLATFORMS.md).
3. Install it, and run the setup:

   ```bash
   sudo apt install ./tapkvm-server_*_arm64.deb
   sudo /usr/share/tapkvm/setup-pi.sh
   ```

   With an `.rpm` file, the first command is `sudo dnf install ./<file>`.
4. Restart the box when the setup asks for it. Then read the address and the password of the admin page:

   ```bash
   sudo cat /root/tapkvm-admin-credentials.txt
   ```
5. Open the address in a browser. The box makes its own certificate, so the browser shows a warning one time. Compare the fingerprint with the one in the file.

[docs/SETUP.md](docs/SETUP.md) has each step in detail, with Fedora, Arch, other boards, the wiring for sound and the Wi-Fi hotspot for the first setup.

### Get an app

On the admin page, open *Clients & users*, then *Add a client*. It gives a pairing code and a QR code for the app.

| Device | File in the release |
|---|---|
| Windows (x64, ARM64) | `tapkvm-client-<version>-windows-x64-setup.exe` or `-windows-arm64-setup.exe` |
| macOS (Apple Silicon) | `TapKVM-<version>-macos-apple-silicon.dmg` |
| Linux (x86-64, ARM64, ARMv7), and a Raspberry Pi 3B or newer with a desktop | `.deb`, `.rpm` or `.tar.gz` |
| Android 13 or newer | `tapkvm-android-<version>.apk` |
| iPhone or iPad, iOS 18 or newer | No file: Apple lets only signed apps start. [Build it on a Mac](docs/IOS.md) |

Linux systems with a glibc older than 2.35, for example Rocky Linux 9, use the `tapkvm-client-compat` files ([list](docs/PLATFORMS.md#the-client-a-window)).

The apps can use the video hardware of your device to decode the picture, and software takes over after a fault. *Video decoding* in the settings of each app selects it.

The desktop app can also start full screen at login, for a TV or a wall screen. More: [docs/CLIENT.md](docs/CLIENT.md), [docs/ANDROID.md](docs/ANDROID.md) and [docs/IOS.md](docs/IOS.md).

The server and the apps also have separate [releases](https://github.com/jahkd/TapKVM/releases), with the tags `server-v…` and `client-v…`. A box and its apps can have different versions.

## Remote access and security

- **Private by default.** The box is for your own network or VPN. [Remote access](docs/REMOTE-ACCESS.md) through your Cloudflare tunnel is off until you turn it on. Cloudflare carries only encrypted data, because the encryption ends on the box.
- **Encrypted and pinned.** The apps accept only the certificate of your box.
- **Accounts.** Passwords use Argon2id. Authenticator codes (TOTP), recovery codes and permission groups are available. Serious actions ask for the code or the password again.
- **Small attack surface.** The web process has no root rights. A separate helper does the root work and checks each request. If the box has a TPM, the TPM seals the key that protects the secrets.
- **Traceable.** A hash-chained audit trail records who did what. Updates are signed.

Read the [security model](docs/SECURITY.md). Report a vulnerability privately, as [SECURITY.md](SECURITY.md) describes.

## Documents

| I want to… | Read |
|---|---|
| Set up a box | [docs/SETUP.md](docs/SETUP.md) · wires: [docs/WIRING.md](docs/WIRING.md) |
| Select hardware | [docs/HARDWARE.md](docs/HARDWARE.md) · [docs/BOARDS.md](docs/BOARDS.md) · [docs/PLATFORMS.md](docs/PLATFORMS.md) |
| Use the admin page | [docs/USER-GUIDE.md](docs/USER-GUIDE.md) |
| Use the apps | computers: [docs/CLIENT.md](docs/CLIENT.md) · Android: [docs/ANDROID.md](docs/ANDROID.md) · iPhone and iPad: [docs/IOS.md](docs/IOS.md) |
| Reach the box over the internet | [docs/REMOTE-ACCESS.md](docs/REMOTE-ACCESS.md) |
| Operate it, use the command line, find a fault | [docs/OPERATIONS.md](docs/OPERATIONS.md) |
| Examine its security | [docs/SECURITY.md](docs/SECURITY.md) · who may do what: [docs/ACCESS.md](docs/ACCESS.md) · evidence for a SOC 2 auditor: [docs/SOC2-EVIDENCE.md](docs/SOC2-EVIDENCE.md) · the audit: [docs/EXTERNAL-AUDIT.md](docs/EXTERNAL-AUDIT.md) |
| See what changed | [CHANGELOG-server.md](CHANGELOG-server.md) · [CHANGELOG-client.md](CHANGELOG-client.md) · up to 1.3.0: [CHANGELOG.md](CHANGELOG.md) |
| Change the code | [CONTRIBUTING.md](CONTRIBUTING.md) · [docs/DEV.md](docs/DEV.md) · coding agents: [AGENTS.md](AGENTS.md) |
| Build it, or run it in Docker | [docs/BUILD.md](docs/BUILD.md) · [docs/DOCKER.md](docs/DOCKER.md) |
| Test it | [docs/TESTING.md](docs/TESTING.md) · by hand: [docs/TEST-PLAN.md](docs/TEST-PLAN.md) |
| Add a board, a system or an adapter | [boards/README.md](boards/README.md) · [distros/README.md](distros/README.md) · [firmware/README.md](firmware/README.md) |
| Know how it works, and why | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) · [docs/DECISIONS.md](docs/DECISIONS.md) (D1–D276) · how the work went: [docs/ROADMAP.md](docs/ROADMAP.md) |
| Write a client | [docs/PROTOCOL.md](docs/PROTOCOL.md) |
| Know who makes it | [docs/MAINTAINER.md](docs/MAINTAINER.md) |
| Take over the project, make a release | [docs/HANDOVER.md](docs/HANDOVER.md) · [docs/RELEASING.md](docs/RELEASING.md) |

## Quality

Each release passes these checks ([docs/TESTING.md](docs/TESTING.md)):

- More than 2600 Rust tests, with at least 93 % of the lines covered. The build fails below that value.
- More than 250 tests of the admin page, and a run through each of its pages in a real browser.
- The tests of the Android app, and of the iPhone and iPad app in the simulator.
- An end-to-end suite of about 400 checks against a real server in containers.
- The unit tests, the package and the full installer in nine container images of six Linux distributions. The upgrade from the last release runs on all of them except Arch Linux.
- Twelve fuzz targets for the code that reads data from the network or from files.
- Checks of code style, licences and known vulnerabilities of each dependency.

## Repository layout

```
crates/tapkvm-server    server: serve | netd | system-updates-run | init | admin | edid | pipeline | fingerprint | writable-paths | remote-access | tunnel-guard | name | os | hardware | factory-reset | board
crates/tapkvm-client    the desktop app (Windows, macOS, Linux)
crates/tapkvm-*         shared parts: protocol, remote access, update packages, keyboard adapter
android/                the Android app (Kotlin screens, Rust engine)
ios/                    the iPhone and iPad app (SwiftUI screens, the same engine)
boards/, distros/       one directory for each board and each operating system
firmware/               keyboard and mouse adapter for the Pico and Arduino boards
scripts/, xtask/        setup, checks, builds and releases
deploy/, packaging/     systemd units, packages, icons
docker/, tests/, fuzz/  containers, end-to-end tests, fuzz targets
docs/                   the documents in the table above
```

## Maintainer

[Jahanzaib Durrani](docs/MAINTAINER.md) plans and maintains TapKVM. Jahanzaib is co-founder of a stealth startup, and head of planning and development there. The work covers system architecture, forward deployed engineering, security, embedded systems, and the direction of coding agents. [The page about the maintainer](docs/MAINTAINER.md) has the evidence for each role.

Website: [jahanzaibdurrani.com](https://jahanzaibdurrani.com). Email: [me@jahanzaibdurrani.com](mailto:me@jahanzaibdurrani.com).

## Licence

TapKVM has the [MIT License](LICENSE). [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) lists the licences of the third-party parts. Each release has a software bill of materials (`tapkvm-<part>-<version>-sbom.cdx.json`).
