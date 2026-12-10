# TapKVM — HDMI over Wi-Fi

TapKVM turns a **Raspberry Pi + C790 (TC358743) HDMI-to-CSI board** into an HDMI streaming box. Other boards (Pi 5, Rockchip with HDMI input, RISC-V, x86) work with a USB HDMI grabber or their own HDMI input: see [docs/HARDWARE.md](docs/HARDWARE.md). Native **Rust clients** for Windows, macOS (Apple Silicon and Intel), Linux and Pis watch the stream over LAN, Wi-Fi or a VPN, with low latency.

- **Stable video first:** one hardware H.264 encode shared by all viewers (1080p30 / 720p60 on a Pi; up to 1080p60 with an NVIDIA, AMD or Intel GPU or a Rockchip board: docs/HARDWARE.md).
  - Automatic quality that adapts when viewers join or leave.
  - Viewers keep the last frame (with a message) on input or network trouble, never a black flash.
  - Self-healing capture: pipeline restart → HDMI rescan → driver reload.
- **Audio** from the C790's I2S pins, hot-plugged: "No audio" without the wires, starts by itself when they're connected.
- **Admin web GUI** (Tailwind CSS 4, plain JS, fully offline):
  - dashboard and live preview;
  - clients with pairing codes / QR;
  - complete logs and a hash-chained audit trail;
  - Wi-Fi with a setup hotspot;
  - SSH keys, Linux users and a file manager;
  - backup/restore and self-update with rollback.
- **Security:**
  - pinned TLS;
  - argon2id passwords;
  - optional **TOTP**, plus a 20-minute **elevated mode** for root-level actions;
  - SOC 2-style audit trail;
  - least-privilege split (web process unprivileged, root helper separate).
- **Operations:** alerts (webhook / ntfy / e-mail), remote syslog, Prometheus `/metrics`, scheduled backups to USB, recording to Matroska (never on the SD card), plain-language "no picture / probably HDCP" diagnosis, systemd watchdog, clock check, client self-update, `.deb` packages.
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
| Operate / troubleshoot / use the CLI | [docs/OPERATIONS.md](docs/OPERATIONS.md) |
| Understand the security model | [docs/SECURITY.md](docs/SECURITY.md) |
| Build from source / cross-compile | [docs/BUILD.md](docs/BUILD.md) |
| Run everything in Docker | [docs/DOCKER.md](docs/DOCKER.md) |
| Run the tests | [docs/TESTING.md](docs/TESTING.md) |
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

**Develop** (any machine; installs everything incl. a project-local Rust, logs to `logs/`):
```bash
scripts/bootstrap.sh            # Windows: scripts\bootstrap.ps1
source scripts/rust-env.sh
scripts/dev-server.sh           # local server; scripts/check.sh before committing
```

## Repository layout

```
crates/tapkvm-proto     wire protocol types (shared with future mobile apps)
crates/tapkvm-server    server: serve | netd | admin | init | pipeline | edid | fingerprint
  └─ web/            admin GUI (index.html, app.js, preview.js, setup.*; src/app.css → app.css)
crates/tapkvm-client    native viewer: GUI (egui) or headless (GStreamer), record, discover
scripts/             bootstrap.sh/.ps1, rust-env.sh/.ps1, doctor.sh, check.sh, dev-server.sh, setup-pi.sh,
                     build-all.sh, build-css.sh, vendor.sh, dev.sh, install-hooks.sh (tooling in Rust: `cargo xtask sbom`, `cargo xtask upgrade-deps`)
.githooks/           pre-commit (fmt), pre-push (scripts/check.sh)
logs/                machine-local script logs (git-ignored)
deploy/              systemd units, config example, NetworkManager/journald/zram drop-ins, update-check.sh
docker/              images + compose files (server, client-cli, client-gui, test)
tests/e2e/           end-to-end test run by docker/compose.test.yml
docs/                all documentation (see table above)
```

## Status

| Part | State |
|---|---|
| Server, web GUI, CLI, desktop/headless client | Implemented. **272 tests** (unit + in-process API/WebSocket/supervisor + robustness), clippy (`-D warnings`) and cargo-deny pass; Docker e2e **121/121**. |
| Developer setup | `scripts/bootstrap.sh` verified from scratch on Ubuntu 24.04 and Fedora 43 |
| On-device validation on a real Pi Zero W + C790 | **Started:** installed on Raspberry Pi OS Trixie, 720p60 HDMI capture → hardware H.264 verified (D46). Audio, 1080p and viewers on the Pi: docs/TESTING.md §4. |
| Other boards | Detection and pipelines for Pi 5, Rockchip, RISC-V, x86 written and unit-tested, not run on those boards (docs/HARDWARE.md). |
| iOS / Android apps | Not started (protocol documented). |

License: MIT.
