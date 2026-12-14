# TapKVM: HDMI over Wi-Fi

TapKVM turns a **Raspberry Pi (or another supported board)** with an HDMI input into an HDMI streaming box: on a Pi, a C790 (TC358743) HDMI-to-CSI board; on other boards (Pi 5, Rockchip with HDMI input, RISC-V, x86), a USB HDMI grabber or the board's own HDMI input. See [docs/HARDWARE.md](docs/HARDWARE.md). Native **Rust clients** for Windows, macOS (Apple Silicon and Intel), Linux and Pis watch the stream over LAN, Wi-Fi or a VPN, with low latency.

- **Stable video first:** one hardware H.264 encode shared by all viewers (1080p30 / 720p60 on a Pi; up to 1080p60 with an NVIDIA, AMD or Intel GPU or a Rockchip board: docs/HARDWARE.md).
  - Automatic quality that adapts when viewers join or leave, within each board's recommended bitrate (the Pi Zero W stays cool).
  - HDMI-in modes for TVs, computers and DVRs (16:9, 16:10, 5:4, 4:3), pictures stretched to the screen by default.
  - Viewers keep the last frame (with a message) on input or network trouble, never a black flash.
  - Self-healing capture: pipeline restart → HDMI rescan → driver reload.
- **Remote control of the HDMI source:** a USB port of the Raspberry Pi (or another supported board) that can act as a USB device becomes a keyboard and mouse (KVM); boards without one use a small external adapter (CH9329 or a Pico bridge). Driven from the admin page (mouse, touch, gamepad) or the desktop client.
- **Other ways to watch:** RTSP + MQTT for Home Assistant and phone video players, a Remote Desktop (RDP) server and a VNC server (TLS, TapKVM sign-in).
- **Audio** from the C790's I2S pins, hot-plugged: "No audio" without the wires, starts by itself when they're connected.
- **Admin web GUI** (Tailwind CSS 4, plain JS, fully offline):
  - dashboard and live preview;
  - clients with pairing codes / QR;
  - complete logs and a hash-chained audit trail;
  - Wi-Fi with a setup hotspot;
  - SSH keys (and a key generator), Linux users and sudoers, a file manager, network shares;
  - a web terminal and kernel modules / packages, like Proxmox (off by default);
  - a hardware inventory (interfaces, disks, PCI and USB devices, sensors) read from the kernel, the same on every board;
  - backup/restore, and updates from signed packages that go back by themselves if TapKVM doesn't come back.
- **Security:**
  - pinned TLS;
  - argon2id passwords;
  - optional **TOTP** with recovery codes, plus a configurable **elevated mode** for root-level actions;
  - granular permissions with ready-made groups, and a generated access matrix (docs/ACCESS.md);
  - SOC 2-style audit trail;
  - least-privilege split (web process unprivileged, root helper separate).
- **Operations:** alerts (webhook / ntfy / e-mail), remote syslog, Prometheus `/metrics`, scheduled backups to USB, recording to Matroska (USB drive or network share recommended; SD card or eMMC only after confirming the wear risk), plain-language "no picture / probably HDCP" diagnosis, systemd watchdog, clock check, client self-update, signed updates by upload or from GitHub releases, optional scheduled restarts, `.deb` packages.
- **Gentle on SD cards:** the database lives in RAM and is flushed with read-back hash verification; journald, `/tmp` and swap are in RAM.
- **Built to last:** Rust 1.100.1 (pinned, edition 2024), latest stable crates, committed lockfile, vendoring script, pinned Docker build images, no Node.

## Quick start

| I want to… | Read |
|---|---|
| **Take over / start developing** | **[docs/HANDOVER.md](docs/HANDOVER.md)** then **[docs/DEV.md](docs/DEV.md)**: `scripts/bootstrap.sh` sets up any machine |
| Work on it as a coding agent | [AGENTS.md](AGENTS.md) |
| Contribute (workflow, gate, records) | [CONTRIBUTING.md](CONTRIBUTING.md) · [CHANGELOG.md](CHANGELOG.md) · [docs/devlog/](docs/devlog/) |
| Set up a Pi | **[docs/SETUP.md](docs/SETUP.md)**: flash Pi OS Lite, then `sudo ./scripts/setup-pi.sh` |
| Use the viewer app | [docs/CLIENT.md](docs/CLIENT.md) |
| Use the admin page (step by step) | [docs/USER-GUIDE.md](docs/USER-GUIDE.md) |
| Operate / troubleshoot / use the CLI | [docs/OPERATIONS.md](docs/OPERATIONS.md) |
| Understand the security model | [docs/SECURITY.md](docs/SECURITY.md) · who may do what: [docs/ACCESS.md](docs/ACCESS.md) · the pre-release audit: [docs/EXTERNAL-AUDIT.md](docs/EXTERNAL-AUDIT.md) |
| Build from source / cross-compile | [docs/BUILD.md](docs/BUILD.md) |
| Make a release (versions, packages, signing) | [docs/RELEASING.md](docs/RELEASING.md) |
| Run everything in Docker | [docs/DOCKER.md](docs/DOCKER.md) |
| Run the tests | [docs/TESTING.md](docs/TESTING.md) |
| Test a release, feature by feature | [docs/TEST-PLAN.md](docs/TEST-PLAN.md) |
| Write an iOS/Android client | [docs/PROTOCOL.md](docs/PROTOCOL.md) |
| See how it works inside | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| Know *why* it's built this way | [docs/DECISIONS.md](docs/DECISIONS.md) (every decision, with all options) |
| See the original plan | [docs/PLAN.md](docs/PLAN.md) |

**Try it now** (no hardware, Docker):
```bash
docker compose -f docker/compose.server.yml up --build -d
docker compose -f docker/compose.server.yml exec server cat /var/lib/tapkvm/admin-credentials.txt
# → https://localhost:8443
```

**Develop** (any machine; Linux, macOS incl. Apple Silicon, Windows x64/ARM64; installs tools with apt/dnf/pacman/zypper, Homebrew or winget, and the pinned Rust; builds, tools and logs go to `~/.cache/tapkvm/`, never into the project):
```bash
scripts/bootstrap.sh            # Windows: scripts\bootstrap.ps1
source scripts/rust-env.sh
scripts/dev-server.sh           # local server; scripts/check.sh before committing
```

## Repository layout

```
crates/tapkvm-proto     wire protocol types (shared with future mobile apps)
crates/tapkvm-hid-proto keyboard/mouse bridge protocol and HID descriptors (no_std, shared with the firmware)
crates/tapkvm-pkg       signed update packages (.tapkvmpkg): format, signing, checks
boards/              one directory per board: board.toml, notes, fixtures (boards/README.md)
distros/             one directory per operating system: os.toml, package list (distros/README.md)
crates/tapkvm-server    server: serve | netd | admin | init | pipeline | edid | fingerprint | board | os
  └─ web/            admin GUI (index.html, pure.js, app.js, preview.js, setup.*; src/app.css → app.css)
crates/tapkvm-client    native viewer: GUI (egui) or headless (GStreamer), record, discover
xtask/               project tooling in Rust: `cargo xtask sbom`, `upgrade-deps`, `bundle`, `zip`, …
firmware/            keyboard/mouse bridge firmware (Pico, Arduino) for boards without a USB device port
packaging/           .deb/.rpm/macOS/Windows packaging, icons, the project's name and contact (project.env)
fuzz/                fuzz targets (cargo-fuzz, run by hand; docs/TESTING.md)
third_party/         vendored, patched crates (third_party/README.md)
scripts/             bootstrap.sh/.ps1, rust-env.sh/.ps1, doctor.sh, check.sh, dev-server.sh, setup-pi.sh (+ install/ steps),
                     build-all.sh, test-distros.sh, release.sh, package.sh, build-css.sh, vendor.sh, dev.sh, install-hooks.sh;
                     lib/ holds shared helpers and the checks (docs, versions, attribution)
.githooks/           pre-commit (fmt), commit-msg (no tool attribution), pre-push (scripts/check.sh)
deploy/              systemd units, config example, NetworkManager/journald/zram drop-ins, update-keys/
docker/              images + compose files (server, client-cli, client-gui, test)
dist/                build output, not committed: dist/prod|dev/bin/<platform>/, packages, dist/release/<version>/ (scripts/lib/dist.sh)
tests/e2e/           end-to-end test run by docker/compose.test.yml
docs/                all documentation (see table above)
```

## Status

| Part | State |
|---|---|
| Server, web GUI, CLI, desktop/headless client, RDP, Home Assistant | Implemented, version **1.0.14**. **1398 Rust tests** (unit + in-process API/WebSocket/supervisor/permissions + robustness, property tests; 8 fuzz targets run by hand), shell tests for the installer, updates, uninstall, the full-screen launcher and the docs check, clippy (`-D warnings`) and cargo-deny pass; a Docker end-to-end suite; every supported distribution tested in containers (`scripts/test-distros.sh`). |
| Developer setup | `scripts/bootstrap.sh` verified from scratch on Ubuntu 24.04 and Fedora 43; the installer's package step tested in containers on Debian, Ubuntu, Fedora, Enterprise Linux, openSUSE and Arch |
| On-device validation on a real Pi Zero W + C790 | **Running 1.0.13 (production build, updated in place)** on Raspberry Pi OS Trixie, with a DVR source at 1280×1024@60 streamed to a Raspberry Pi 3B full-screen screen (`tapkvm-viewer` 1.0.13) and to browsers; remote keyboard/mouse (relative mode for the DVR), web terminal, backups and restore, and updates checked on the device. Still open: 1080p, sound over I2S (wires not connected), a full RDP session (docs/HANDOVER.md). |
| Other boards | 28 board profiles; two are `tested` as servers: the **Pi Zero W** and x86-64 PCs (NVIDIA, AMD encoders). The Pi 3B is tested as a viewer only. Every other profile is `untested`, written from documentation, with unconfirmed values marked UNVERIFIED (docs/HARDWARE.md). |
| iOS / Android apps | Not started (protocol documented). |

License: [MIT](LICENSE).
