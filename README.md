# TapKVM: self-hosted IP KVM for Raspberry Pi and other single-board computers

TapKVM is an open-source, self-hosted **IP KVM** (KVM over IP) and HDMI over Wi-Fi. It turns a **Raspberry Pi (or another supported board)** with an HDMI input into an HDMI streaming box with remote USB keyboard and mouse. On a Pi, the picture comes from a C790 (TC358743) HDMI-to-CSI board. Other single-board computers use a USB HDMI grabber or their own HDMI input ([docs/HARDWARE.md](docs/HARDWARE.md)). The native **Rust client** runs on Windows, macOS (Apple Silicon), Linux and Raspberry Pi 3B and up. It shows the picture over the LAN, Wi-Fi or a VPN with low latency.

A browser can also show and control the box from the admin page. An Android app is available as a preview ([docs/ANDROID.md](docs/ANDROID.md)).

Server **1.5.0**, clients **1.5.0**. MIT licensed. No cloud service or account needed, no Node or CDN: everything runs on and is served from the device. Internet access is optional, through your own Cloudflare tunnel, encrypted end to end ([docs/REMOTE-ACCESS.md](docs/REMOTE-ACCESS.md)).

**Downloads:** the server and the clients (desktop and Android) have separate [releases](https://github.com/jahkd/TapKVM/releases), with the tags `server-v…` and `client-v…`. Take the newest of each. The release that GitHub marks "Latest" has the files of both in one place. A box and its clients can have different versions.

## Features

- **Stable video first:** one hardware H.264 encode shared by all viewers. The stream has up to 1080p30 or 720p60. Pictures higher than 720 lines have at most 30 frames a second.
  - Quality adapts when viewers join or leave, within each board's recommended bitrate.
  - HDMI-in modes for TVs, computers and DVRs (16:9, 16:10, 5:4, 4:3). Pictures fill the screen by default.
  - Clients keep the last frame with a message on input or network trouble, never a black flash.
  - Capture repairs itself: pipeline restart, then HDMI rescan, then driver reload.
- **Remote control of the HDMI source (KVM):** a board USB port that can act as a USB device becomes a keyboard and mouse. Boards without one use a small adapter (CH9329 or a Pico bridge). Other controls: mouse, touch, gamepad, typed text in six keyboard layouts, macros, virtual media, power buttons over GPIO or Wake-on-LAN, and the source's serial console.
- **Other ways to watch:** RTSP and MQTT for Home Assistant and phone video players. Both are off by default.
- **Sound** from the C790's I2S pins, started by itself when the wires are connected.
- **Admin page** (plain JavaScript, Tailwind CSS 4, works offline): dashboard and live preview, client pairing with codes or QR, logs and a hash-chained audit trail. It also has Wi-Fi with a setup hotspot, SSH keys and a key generator, Linux accounts and sudoers, and a file manager. Other pages show network shares, a web terminal, kernel modules and packages, and a hardware inventory read from the kernel. Security checks with fixes, Lynis scans, backup and restore, and signed updates that roll back by themselves are also there.
- **Security:** pinned TLS, Argon2id passwords, TOTP with recovery codes, elevated mode for serious actions, and permission groups with a generated access matrix ([docs/ACCESS.md](docs/ACCESS.md)). Risky actions ask first. An unprivileged web process works with a separate root helper. If the device has a TPM, the device secrets are sealed in it. Audit evidence mapped to SOC 2 criteria: [docs/SOC2-EVIDENCE.md](docs/SOC2-EVIDENCE.md) (evidence for an auditor, not a certification).
- **Operations:** alerts (webhook, ntfy, e-mail), remote syslog, Prometheus `/metrics`, scheduled backups, and recording to Matroska. Recording goes to a USB drive or network share, or to the system disk after you accept the wear risk. Also: a plain-language "no picture / probably HDCP" diagnosis, systemd watchdog, clock checks and correction, client self-update, scheduled restarts, `.deb`, `.rpm` and signed update packages.
- **Gentle on the system disk:** the database lives in RAM and is written back with read-back hash checks. The journald logs, `/tmp` and swap are in RAM.
- **Built to last:** Rust 1.100.1 (pinned, edition 2024: the newest Rust edition), latest stable crates, committed lockfile, vendoring script, pinned Docker build images.

## Supported hardware and systems

**What runs where**

| Device | System | Server (the box) | Client (the screen) |
|---|---|---|---|
| **Raspberry Pi 3B, 3B+ and 4** | 64-bit (ARM64) | ✅ `arm64` | ✅ `arm64` |
| **Raspberry Pi 3B, 3B+ and 4** | 32-bit (ARMv7) | ✅ `armhf` | ✅ `armhf` |
| **Raspberry Pi 5** | 64-bit (ARM64) | ✅ `arm64` | ✅ `arm64` |
| **Raspberry Pi Zero 2 W** | 64-bit (ARM64) or 32-bit (ARMv7) | ✅ `arm64`, `armhf` | ✅ `arm64`, `armhf` (slow: it has only 512 MB of memory) |
| Raspberry Pi 2 | 32-bit (ARMv7) | ✅ `armhf` | ✅ `armhf` |
| Other ARM boards (Radxa, Orange Pi and more) | 64-bit Linux | ✅ `arm64` | ✅ `arm64` |
| **PC or server with Linux** (Intel or AMD) | 64-bit (x86-64, x64) | ✅ `amd64` | ✅ `amd64` |
| PC with Windows | x64 or ARM64 | ❌ | ✅ `.zip` |
| Mac with Apple Silicon | macOS | ❌ | ✅ `.dmg` |
| Phone or tablet | Android 13 or newer | ❌ | ✅ `.apk` |
| RISC-V board | 64-bit Linux | ✅ `riscv64` | ❌ |
| Old PC (32-bit x86, i386, i686) | any | ❌ | ❌ |
| Raspberry Pi Zero, Zero W and 1 (ARMv6) | any | ❌ | ❌ |

`arm64`, `armhf`, `amd64` and `riscv64` are the names in the package files. The Linux client needs a desktop. A ✅ means that each release has a package for the device. CI installs the `amd64` build on nine Linux distributions. It also tests the ARM packages on an imitated ARM processor. The file names are in [docs/PLATFORMS.md](docs/PLATFORMS.md).

**Details**

| | Details |
|---|---|
| Boards | 74 boards have a profile: see the [list of boards](docs/BOARDS.md). Raspberry Pi: Zero 2 W, Pi 2 to Pi 5, and Pi 400/500. Also Rockchip (Radxa, Orange Pi, NanoPi), Amlogic (ODROID, Khadas, Libre Computer), BeagleBoard, StarFive VisionFive 2, NVIDIA Jetson, generic x86-64 and generic Linux. Tested on a device: the video encoders of **x86-64 PCs** (NVIDIA, AMD) and the **Pi 3B** as a client. The Pi Zero W was the test device up to 1.3.2 (D194). The other profiles are written from vendor documentation. |
| CPUs | ARMv7, ARM64, x86-64, RISC-V 64 (static musl builds) |
| Server systems | Raspberry Pi OS (tested on a device). Debian 13 and 12, Ubuntu 26.04 and 24.04, Fedora 44, Rocky Linux 9, AlmaLinux 9 and 10, Arch Linux. Each of these is tested in containers for every release. Armbian and other Debian or Ubuntu derivatives are detected. Alpine, DietPi and openSUSE (from 1.0.15) are refused by the installer, which says why. Details: [docs/PLATFORMS.md](docs/PLATFORMS.md), [distros/README.md](distros/README.md). |
| Client | A window program for Windows (x64, ARM64), macOS (Apple Silicon, no Intel Macs from 1.0.15, D147) and Linux (x86-64, ARM64, ARMv7). Linux needs glibc 2.35 or newer. `tapkvm-client-compat` is for older systems such as Rocky Linux 8 and Ubuntu 18.04. A Pi 3B or newer on a TV can show the client full screen at login. No client for RISC-V (server only) ([docs/CLIENT.md](docs/CLIENT.md), [docs/PLATFORMS.md](docs/PLATFORMS.md)) |

## Quick start

**Try it now** (no hardware, Docker):
```bash
docker compose -f docker/compose.server.yml up --build -d
docker compose -f docker/compose.server.yml exec server cat /var/lib/tapkvm/admin-credentials.txt
# then open https://localhost:8443
```

**Set up a Pi:** flash Raspberry Pi OS Lite, then run `sudo ./scripts/setup-pi.sh` ([docs/SETUP.md](docs/SETUP.md)). On other systems, install the `.deb` or `.rpm` and run `sudo /usr/share/tapkvm/setup-pi.sh`.

**Develop** (Linux, macOS including Apple Silicon, Windows x64 and ARM64). Builds, tools and logs go to `~/.cache/tapkvm/`, never into the project:
```bash
scripts/bootstrap.sh            # Windows: scripts\bootstrap.ps1
source scripts/rust-env.sh
scripts/dev-server.sh           # local server; scripts/check.sh before committing
```

| I want to… | Read |
|---|---|
| **Take over / start developing** | **[docs/HANDOVER.md](docs/HANDOVER.md)** then **[docs/DEV.md](docs/DEV.md)** |
| Work on it as a coding agent | [AGENTS.md](AGENTS.md) |
| Contribute (workflow, gate, records) | [CONTRIBUTING.md](CONTRIBUTING.md) · [CHANGELOG-server.md](CHANGELOG-server.md) · [CHANGELOG-client.md](CHANGELOG-client.md) · [docs/devlog/](docs/devlog/) |
| Use the client app | [docs/CLIENT.md](docs/CLIENT.md) · Android: [docs/ANDROID.md](docs/ANDROID.md) |
| Reach the box over the internet (Cloudflare tunnel) | [docs/REMOTE-ACCESS.md](docs/REMOTE-ACCESS.md) |
| Use the admin page (step by step) | [docs/USER-GUIDE.md](docs/USER-GUIDE.md) |
| Operate / troubleshoot / use the CLI | [docs/OPERATIONS.md](docs/OPERATIONS.md) |
| Understand the security model | [docs/SECURITY.md](docs/SECURITY.md) · who may do what: [docs/ACCESS.md](docs/ACCESS.md) · the pre-release audit: [docs/EXTERNAL-AUDIT.md](docs/EXTERNAL-AUDIT.md) |
| Build from source / cross-compile | [docs/BUILD.md](docs/BUILD.md) |
| Make a release (versions, packages, signing) | [docs/RELEASING.md](docs/RELEASING.md) |
| Run everything in Docker | [docs/DOCKER.md](docs/DOCKER.md) |
| Run the tests | [docs/TESTING.md](docs/TESTING.md) |
| Test a release, feature by feature | [docs/TEST-PLAN.md](docs/TEST-PLAN.md) |
| Write your own client, for example for iOS | [docs/PROTOCOL.md](docs/PROTOCOL.md) |
| See how it works inside | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| Know *why* it is built this way | [docs/DECISIONS.md](docs/DECISIONS.md) (D1–D213, every option and the choice) |

## Quality

Measured by CI for the server 1.5.0 on 2026-12-26 ([docs/TESTING.md](docs/TESTING.md)):

| Check | Result |
|---|---|
| Rust tests | **2269 passed, 0 skipped**: server 1697, client 339, Android engine 108, remote access 60, tooling 28, update packages 25, protocol 8, keyboard-bridge protocol 4. Unit tests, in-process API, WebSocket, supervisor and permission suites, property and robustness tests, upgrade fixtures from older releases. |
| Line coverage | **93.6 %** (66 770 lines, 4 300 missed). The gate fails below 93 %. Per crate: server 93.9 %, client 93.0 %, Android engine 85.1 %, remote access 93.5 %, update packages 96.9 %, keyboard-bridge protocol 97.8 %, protocol 91.5 %. Only the thin hardware and display layers (`*_sys.rs`, 0.7 % of the code) are left out. |
| End-to-end | **403 checks** against a real server in Docker: sign-in, TOTP, elevation, permissions, streams, Home Assistant, backups, uploads, the file manager, the setup page |
| Distributions | **9 container images** (Debian 13 and 12, Ubuntu 26.04 and 24.04, Fedora 44, Rocky Linux 9, AlmaLinux 9 and 10, Arch). Each image has the unit tests (1508, none skipped), the package install, the upgrade from the previous release and the installer's package step |
| Static checks | clippy `-D warnings`, rustfmt, cargo-deny (licenses, advisories, bans, sources), shellcheck on every script, a Windows build |
| Guards | Every API route has a permission check and an audit entry. Generated docs are current and help text names real pages. Forms validate in the page. No tool attribution, one version everywhere in each part. Docs name files and options that exist. |
| Fuzzing | 10 cargo-fuzz targets for the parsers that read network or file input (`fuzz/`, 30 s each in CI) |

## Status

| Part | State |
|---|---|
| Server, admin page, CLI, client (window), Home Assistant | Implemented, server **1.5.0** and clients **1.5.0** |
| Real device | To 1.3.2, the device was a Pi Zero W (no longer supported, D194) with a C790 on Raspberry Pi OS Trixie. It captures a DVR at 1280×1024@60. It streams the picture at up to 30 frames a second to a full-screen client on a Pi 3B and to browsers. The owner installs the releases on it through the update page. Remote keyboard and mouse work (relative mode for the DVR). Web terminal, backups, restore and updates are checked on the device. Still open: 1080p, I2S sound (wires not connected) ([docs/HANDOVER.md](docs/HANDOVER.md)). |
| Other boards | Profiles from documentation. See the board table above. |
| Android app | A preview ([docs/ANDROID.md](docs/ANDROID.md)), published with each client release as `tapkvm-android-<version>.apk` |
| iOS app | Not started (protocol documented in [docs/PROTOCOL.md](docs/PROTOCOL.md)) |

## Repository layout

```
crates/tapkvm-server    server: serve | netd | system-updates-run | init | admin | edid | pipeline | fingerprint | writable-paths | remote-access | name | os | hardware | factory-reset | board
  └─ web/               admin page (index.html, ui.js, pure.js, app.js, preview.js, setup.*; src/app.css → app.css)
crates/tapkvm-client    the client: window (egui), record, discover; tapkvm-test-client for tests
crates/tapkvm-proto     wire protocol types (shared by the server and all the apps)
crates/tapkvm-hid-proto keyboard/mouse bridge protocol and HID descriptors (no_std, shared with the firmware)
crates/tapkvm-reach     how the apps reach a box: its own address or the tunnel
crates/tapkvm-pkg       signed update packages (.tapkvmpkg): format, signing, checks
android/                the Android app (Kotlin screens, Rust engine; docs/ANDROID.md)
boards/                 one directory per board: board.toml, notes, fixtures (boards/README.md)
distros/                one directory per operating system: os.toml, package list (distros/README.md)
xtask/                  project tooling in Rust: `cargo xtask sbom`, `upgrade-deps`, `bundle`, `zip`, …
firmware/               keyboard/mouse bridge firmware (Pico, Arduino) for boards without a USB device port
packaging/              .deb/.rpm/macOS/Windows packaging, icons, the project's name and contact (project.env)
fuzz/                   fuzz targets (cargo-fuzz, run by hand; docs/TESTING.md)
scripts/                bootstrap, rust-env, doctor, check, dev-server, setup-pi (+ install/ steps), build-all,
                        test-distros, release, package, build-css, vendor, dev, install-hooks; lib/ holds shared
                        helpers and the checks (docs, versions, attribution)
.githooks/              pre-commit (fmt), commit-msg (no tool attribution), pre-push (scripts/check.sh)
deploy/                 systemd units, config example, NetworkManager/journald/zram drop-ins, update-keys/
docker/                 images and compose files (server, client-cli, client-gui, test)
dist/                   build output, not committed (scripts/lib/dist.sh)
tests/e2e/              end-to-end test run by docker/compose.test.yml
docs/                   all documentation (see the table above)
```

## Security reports

Please report vulnerabilities privately, as described in [SECURITY.md](SECURITY.md), not in a public issue.

## License

TapKVM is released under the [MIT License](LICENSE). It includes third-party crates under their own licenses, listed with their texts in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) (generated and checked by `scripts/check.sh`). Each release ships a CycloneDX software bill of materials (`tapkvm-<part>-<version>-sbom.cdx.json`, made by `cargo xtask sbom`). `cargo deny` checks every dependency's license on each build.

The maintainer's contact address is in [packaging/project.env](packaging/project.env).
