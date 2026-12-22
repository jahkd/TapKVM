# Handover: current state of TapKVM

**Read this first when you take over.** Keep it current. A person who changes the state, priorities or known issues updates this file in the same commit.

*Last updated: 2026-12-22 (D1–D177, release 1.1.7: the Android viewer is landscape (D169) and its full-screen controls are back (D177). The desktop client and the Android app install updates by themselves (D170, D171). A box is added over the internet only with its pairing code (D176), and the tunnel serves only the apps' API (D174). It also has the fixes from a full audit of the root helper, the server, the admin page, the command line and the clients (D172, D173, D175, D177).)*

## Now (state in one screen)

**Built and verified in software:**
- **Server:** capture supervisor with recovery ladder and software fallback, quality ladder, HDMI-in mode picker (default 720p at the rate of the source, D45, D94). Also audio, RAM database with verified flush, hash-chained audit trail, root helper `netd`.
- **Accounts and security:** argon2id passwords, TOTP with downloadable recovery codes, elevation, granular permissions with seeded groups and no privilege escalation (D49, D60). One-time sign-in codes in development builds only (feature `login-code`). Security checks page with Lynis (D53), crawler and AI-agent blocking (D63), stream cipher choice (D59), optional unencrypted LAN video (D62).
- **Admin web page** (Tailwind 4, offline): dashboard, live preview with remote keyboard/mouse/touch/gamepad, users and groups, Wi-Fi and hotspot, SSH keys and key generator. Also Linux users and sudoers, file manager, network shares (D55), connected devices (D54), session times (D56), web terminal (D66). Also kernel modules and packages (D67), backup/restore, self-update.
- **Other ways in:** native Rust client, a window program (D144 removed the headless client and its TV box service). RTSP and MQTT for Home Assistant (D43). Also a Remote Desktop server, TLS only (D65, D127), a VNC server, VeNCrypt only (D128), and a uci-style settings command line (D64).
- **Remote keyboard and mouse** through the USB gadget (D44): relative or absolute mouse, mouse capture, USB speed and current options.
- **Boards and GPUs:** Pi Zero W/Zero 2 W/3/4/5, Rockchip, Jetson, i.MX, RISC-V, x86 with NVENC/VA-API (D47, D48). One installer for apt, dnf/yum and pacman (D91, openSUSE dropped in 1.0.15, D145).
- **Operations (D39–D41):** systemd and hardware watchdogs, clock correction with NTP from the internet or the local network (D40), alerts, scheduled backups, recording, metrics, remote syslog. Also Wi-Fi self-repair (D61), `.deb`/`.rpm` (production and development) and desktop packaging, SBOM (D90, D104).
- **Audit and access hygiene (1.0.0):** the web terminal needs the permission of root, which the root helper checks (D113). Every audit entry can go off the device over syslog UDP/TCP/TLS or an HTTPS webhook (D114). Access Review export and 90-day app sign-ins (D115). Desktop app icons (D116). Third-party notices (D117).
- **Platforms (1.0.5, D126):** `build-all.sh` also makes the ARM Linux clients and Windows on ARM. `scripts/build-macos.sh` makes the Apple Silicon set on a Mac (D147: no Intel or universal set from 1.0.15). The cross image is `tapkvm-cross:1.100.1-2`.
- **Client window (1.0.5, D124):** menu bar, toolbar, status bar, dialogs. A profile per saved server, and app preferences in `client.toml`. Encryption and mouse type always shown, relative-mouse pointer capture, Send keys. From the client, over the stream, a user can change the mouse type (while in control) and the stream quality (with `settings.manage`) (`tune`, D125). Apart from this, the client only watches and controls. The box is managed in its admin page. Not yet tried by hand against a real box on Windows or macOS.
- **Hardware inventory (1.0.3, D122):** System → Hardware (board, processor, interfaces, Bluetooth, disks, PCI, USB, sensors, Download as JSON). Dashboard cards for interfaces and disks, from the kernel tables only. Memory modules from the root helper (SMBIOS). Audited download, job *Watch for hardware changes*, and `hardware.json` in the diagnostics bundle.
- **Security tools (1.0.1, D119):** fail2ban (Security checks → Fail2ban, dashboard widget), needrestart (System → Restarts, dashboard widget, daily job), apt-listbugs (Packages card), libpam-tmpdir (Web terminal card). A Security checks Fix installs each tool, and its page manages it. The code handles the conflicts.

- **1.0.11 (D133):**
  - Pictures stretched by default (viewer, kiosk, admin page).
  - Full-screen bars with Take/Release control, Exit and Quit (hide after 10 s).
  - A full-screen screen watches until a user takes control, and gives control back when the user leaves.
  - The kiosk restarts only after a failure. The hardware player restarts on a picture-size change (the half-picture bug).
  - Menu sections open and close on tap. Board `max_bitrate_kbps` (Pi Zero W 2500). Seven computer/DVR HDMI-in modes.
  - Every version change recorded at start. Updates from GitHub releases (off until a repository is set). Daily/weekly device restart jobs (off).
  - Restore accepts only `.tapkvmbak`. Program icons (Windows `.exe` resources through zig, Linux menu icon, a server icon).
- **Also in 1.0.11 (D132):** dead viewer connections give their place back within seconds.
- **Also in 1.0.11 (D134):** work that is not specific to a board, OS or CPU:
  - 19 more board profiles (from mainline device trees, untested, UNVERIFIED values marked).
  - Capture device and Wi-Fi interface `auto`. Raw-video USB grabbers and their sound cards. Pi-only V4L2 encoder tuning. Board `max_fps_1080` honoured.
  - GPIO chip per line by label, LED pull, line picker, board `[gpio]`/`[serial]` suggestions.
  - Adaptive sound buffering (viewer, browser, GStreamer). Sound controls follow the box.
  - Installer: `install.env`, firewalld/ufw, Arch/MicroOS/chrony/wicked, SD-card checks, watchdog, `scripts/uninstall.sh`.
  - Packages: ARMv6 guard, openSUSE deps, upgrade refresh.
  - Updates: exact CPU, channel, lock, no retry of failed releases.
- **1.0.12 (D135–D140):** everything after the 1.0.11 tag. D135 is the SOC 2 hardening:
  - TOTP secrets encrypted at rest with the device key. If a TPM 2.0 is present, it seals the key. If that TPM disappears, the box fails closed with a factory reset.
  - Required authenticators and password rules (Settings → Security → Sign-in rules).
  - Hardware clock binding and write-back, and a thin systemd sandbox for `tapkvm-netd`.
  - Pinned CI actions with CodeQL/gitleaks/provenance, and a signed `SHA256SUMS-desktop`.
  - `SECURITY.md`, and the generated `docs/SOC2-EVIDENCE.md`.

  Real TPM sealing and a real hardware clock are not yet tried on hardware.
- **1.0.14 (D142):**
  - The installer no longer lets the hardware watchdog reset a board during updates. A power cut during a save keeps the save. Everything is saved before any reboot or restart job.
  - Actions that can cause harm ask with the reason and an "I understand the risk" box. They do not refuse. An example is recordings on a wearing disk, remembered per folder and resettable under Settings → Security → Accepted risks.
  - The server probes the hardware and does not trust the board profile (`missing_hardware`, "Not available on this hardware").
  - A network share that stops answering no longer stalls the server. The server refuses at once folders that the service cannot write.
  - The page can show files and recordings.
  - The admin page audit: permissions per control, confirmation before deletes and restarts, escaped values, and polls that do not keep a session alive.
  - Where wgpu finds no graphics chip, the viewer draws with OpenGL. It always leaves full screen with Esc.
  - Development switches only in development builds, and the `dist/prod|dev/` layout.
  - Every supported distribution in containers (`scripts/test-distros.sh`), and a docs check (`scripts/lib/check-docs.sh`).
  - Builds and checks at about 90% of the machine (`--jobs`, `--max-load`).
- **1.0.15 (D143–D147, never published, released as 1.0.16, D148):** two products. The server is released for Linux only. The client is one window program (`tapkvm-client`) for Linux x64/ARM64/ARMv7 (Debian 12 or newer), Windows and macOS. It replaces the desktop viewer of 1.0.14 and has no command line. Add server, Record, Install update and Full screen at login are in the window. The headless client, its GStreamer hardware player and the `tapkvm-client-tv` service are gone. ARMv6 (Pi Zero W, Pi 1) and RISC-V get no client.

  The tests use `tapkvm-test-client` (feature `test-tools`, never released). `packaging/test-client-upgrade.sh` checks the upgrade from a 1.0.14 viewer and from the 1.0.14 headless client.
- **1.1.0 (D159–D164):**
  - Remote access through the own Cloudflare tunnel of the owner, end to end encrypted, for every app (D159). Tested on the Pi Zero W and the Android emulator in both directions.
  - The bell with tasks and alerts by permission (D161).
  - The Android app keeps its boxes with the token sealed in the Android Keystore. It shows their status, tries a lost stream again and has a dev build with samples (D162).
  - Installation of the running release again from GitHub (D163). CodeQL on the PC (D164).

**Verification so far:**
- **1445 Rust tests** on 2026-12-15 (1240 server, 164 client, 8 protocol, 4 keyboard-bridge protocol, 15 update packages, 14 tooling, none skipped). These are unit tests plus in-process API, WebSocket, supervisor, permission, terminal and feature-interaction suites. Also property tests, upgrade fixtures of 1.0.0 and 1.0.10, and robustness tests. 12 fuzz targets (`fuzz/`, run by hand). Shell tests: update apply/roll-back, uninstall, attribution check. clippy `-D warnings` and cargo-deny pass with no advisory exceptions.
- **Drift tests** keep the docs correct. Every route has a guard and is in `docs/PROTOCOL.md` and `docs/ACCESS.md`. Every changing route is audited. Every decision cited in code exists.
- **Docker e2e suite 411/411** (full gate on 2026-12-15 for 1.0.15). It includes encrypted backups and restore preparation (D107, D108) and the newer features. It also includes a real shell through the web terminal under the policy of root (D113), and audit entries at a TCP syslog collector (D114). Also the access review (D115) and the RTSP, MQTT and RDP off-switches.
- **Every supported distribution** in clean containers, 9 images (`scripts/test-distros.sh`, list in `scripts/lib/distro-images.txt`). This covers unit tests, our packages, the upgrade from the previous release and the package step of the installer.
- **GPU encoders** on a PC: NVENC and AMD VA-API, 300/300 frames.

**On the Pi Zero W (Raspberry Pi OS Trixie, C790): production builds, updated in place from 1.0.0 to 1.0.13.** `pi-smoke.sh` ran after each update. The board was wiped and installed with 1.0.0 on 2026-12-12 (ROADMAP C13) and updated to 1.0.13 on 2026-12-13.

During the 1.0.12 update, the board reset by itself while services restarted. The journal shows no shutdown. The most likely cause is the 1-minute hardware watchdog, while `systemctl daemon-reload` took 14 s at a time on 363 MB. The board came back by itself. The database written during the reset failed verification, and the previous generation replaced it as designed (D31).

Before the reinstall, the 1.0.0 development build passed 21 feature checks on the device. These were one-time sign-in, terminal policy, audit forwarding that refuses plain HTTP, and access review JSON/CSV. Also every admin API page, encrypted backup → download → upload → restore applied, and audit chain verified. The production install passed `smoke.sh --no-stream`. Video on 1.0.0 was not checked, because no HDMI source sent a signal. Earlier builds:
- `scripts/pi-smoke.sh` passes: 720p30 capture → hardware H.264 → a real viewer session decoded with ffprobe. No power, heat or encoder problems.
- Remote keyboard/mouse worked against a MacBook as the HDMI source (absolute mode, full-speed USB fixed the disconnects).
- Checked on the device: web terminal (real shell through `netd`), kernel modules and packages, the settings command line, audit entries for all of them. RDP answers on port 3389 and picks TLS even when the client asks for NLA.
- **Since 1.0.10:** a DVR is the source (1280×1024@60, relative mouse). A Pi 3B with a desktop is a full-screen screen (`tapkvm-viewer-kiosk` up to 1.0.14, `tapkvm-client-kiosk` from 1.0.15).
- **Not yet on the device:** a full RDP session, mouse capture, 1080p sources, sound end to end over I2S, Home Assistant, real alert destinations.

## Priorities (in order)
0. **Publish and deploy 1.0.16** (with the OK of the owner) to the test Pi Zero W and the Pi 3B screen. Restart them, and run `scripts/pi-smoke.sh` (with streaming) against the production install. 1.0.15 was tagged, but its release job was skipped (D148). Its changes are in 1.0.16.
1. **Watch the Wi-Fi drops of the Pi.** The Pi often disappears from the LAN for long periods. On 2026-12-11 its log showed that it was *not* frozen (it renewed DHCP and synced NTP the whole time). Thus the cause is possibly the router/access point (ARP, client isolation, band steering) or power through the USB hub. Self-repair (D61) and the SD-card system log are now on. After the next drop, examine `journalctl -b -1`.
2. **Hand checks on the Pi:** a full RDP session (Remmina or Windows App), mouse capture, the new admin page on phone and PC.
3. **The DVR as the source:** which HDMI modes it sends, relative vs absolute mouse and its scale, the pattern-lock drag.
4. **Visual check of the desktop GUI client** on Linux/macOS/Windows (`cargo run -p tapkvm-client`), including the certificate warning screens.
5. **First CI run:** needs a git remote. Then fix the problems that `.github/workflows/ci.yml` finds (the macOS/Windows builds have never run).
6. **Other boards** on real hardware (Zero 2 W, Pi 4/5, Rockchip, x86 with a USB grabber).
7. **Licence:** MIT (decision of the owner, 2026-12-11). `LICENSE` is in the repo root. The manifests and the firmware crate say MIT. `THIRD_PARTY_NOTICES.md` (generated, D117) is in every package.
8. **The Android app (D157, D162, D166, docs/ANDROID.md):** published with each release since 1.0.18, as the app and a dev build. Since 1.1.1 the screens are Kotlin and Jetpack Compose over the Rust engine in `android/src`. `scripts/build-android.sh` and CI (job `android`) build it with Gradle.

   The engine's tests run with the workspace tests. The app's JVM tests run in `--lint`, its screen tests on an emulator (`--ui-tests`). It pairs from the QR code of the box (D158). It keeps its tokens sealed with the Android Keystore. Away from home it uses the tunnel of the box (D159).

   Next: sound, the other desktop actions, and a test with the camera of a real phone. iOS: not planned. RDP for phone apps.

## Owner decisions before publication

Open, and only the owner can make them:
- **Where the repository is hosted**, which also selects the CI. `.github/workflows/` is ready for GitHub. Codeberg (Forgejo Actions) or GitLab would need a port.
- **The GitHub repository (D138).** Before the first public release, set `PROJECT_REPO="owner/name"` in `packaging/project.env`. Local builds compile it in as the default update source (CI uses its own repository through `TAPKVM_REPO`). The package URL follows it.
- **The project URL and the package maintainer address (D135).** Both are in `packaging/project.env`. The repository is `jahkd/TapKVM` (D138), and the package URL follows it. The maintainer is the project contact. Vulnerability reports go through the private reporting of GitHub (`SECURITY.md`). When the repository is published, turn it on, with secret scanning and push protection, under Settings → Code security of the repository.
- **The application id and release key of the Android app (D157):** an agent picked `org.tapkvm.android`. Android updates an installed app only under the same id and signing key. Thus both must be final before its first public release. If `TAPKVM_ANDROID_KEYSTORE` is set, the build signs with it. If not, it signs with a local test key.
- **The release signing key:** made 2026-12-12 (`260d2e28c178dc3c`, D118) on this PC at `~/.config/tapkvm/release-key.pk8`. **Make an offline backup.** A person who has it can push updates to every device. For CI, add it as the secret `TAPKVM_RELEASE_KEY_B64` (docs/RELEASING.md).
- **Git history:** done on 2026-12-12 (D110). Every commit uses the name TapKVM and the author identity that the owner chose. Private details and tool attribution are gone. A verified zip of the folder was made before the rename, but it is no longer kept. Thus the history from before the rewrite no longer exists.

## Open items (need the owner or hardware)

What 1.0.14 could not finish without the owner or a device (D142):
- **Publication on GitHub:** push the repository and turn on branch protection (CI checks required). Turn on private vulnerability reporting, secret scanning and push protection. Add the release key as the secret `TAPKVM_RELEASE_KEY_B64`. CI has never run on a remote. It was checked locally (YAML, shellcheck of every step and script, actionlint and act were not installed).
- **macOS:** `scripts/build-macos.sh` has never run. Signing and notarization need an Apple Developer account.
- **Windows:** the `.exe` files are not Authenticode-signed (needs a code-signing certificate).
- **Real hardware not yet tried:** TPM 2.0 sealing and a real hardware clock (D135). Also boards other than the Pi Zero W and Pi 3B, and sound end to end over the I2S of the C790.
- **The DVR as the source:** keyboard and mouse (relative mode and its scale, the pattern-lock drag) not yet checked by hand.
- **Home Assistant:** RTSP and MQTT are tested against local servers, not against a real Home Assistant.
- **A Mac as the HDMI source:** the EDID that looks like a real monitor (B9) waits for a test with a Mac. Until then, "Force this mode" (Settings → Video & audio → HDMI input mode) offers one mode only.

## Known issues / risks
| Area | Note |
|---|---|
| Docker e2e: one lost response | Two times on 2026-12-12, one request (a different one each time) got an empty reply after the server handled it. Three later runs were clean. The e2e helper `c()` now prints the exit code of curl. If the fault occurs again, examine the HTTPS accept path under load |
| Pi Wi-Fi reachability | Long drops seen many times (Priority 1). Power save is off (`iw` and the NetworkManager drop-in). Not a crash: watchdogs do not fire and the Pi continues to talk to the router |
| Earlier freeze with a MacBook source | One time, the Pi stopped answering for 5 minutes, immediately after audio from a new source started. The kernel log was lost (RAM journal). While this issue is open, the system log goes to the SD card |
| RDP (D65) | TLS mode only: clients warn "no NLA". The Microsoft phone apps do not accept H.264 from a server, so phones would need a slow fallback (not built). No sound yet |
| Web terminal (D66) | Runs as the chosen Linux account. With an account that has passwordless sudo, it is effectively root. Off by default, needs elevation, audited (not keystrokes) |
| Pi 5 | No hardware H.264 encoder: x264 software encode. The C790 port/overlay param (`cam0/cam1`) is unverified |
| 1080p30 on 2-lane CSI | D3 auto-fallback to 25 fps is implemented but not measured |
| I2S audio | The pin mapping in docs/SETUP.md §5 must be checked against the board revision. Sound end to end not confirmed |
| Remote keyboard/mouse (D44) | Used against a MacBook and the DVR. A source can switch its USB port off after this device restarts (seen with the DVR after the 1.0.12/1.0.13 update resets). The page then tells the user to connect the cable again or restart the source (D142). Then the USB port of the Zero is not available for a USB stick or Ethernet adapter |
| HDMI input mode picker (D45) | All EDIDs pass `edid-decode -c`. Used with the DVR (720p and 1600x900 EDIDs, 1280x1024 input) |
| Mac as the HDMI source | A Mac can show a black screen on the HDMI input. The planned fix is an EDID that looks like a real monitor (as dummy plugs do). It waits for a test with a Mac, so that the modes of the DVR are not put at risk (D142) |
| MC-centric capture (D42) | Unit-tested only. On the Zero W, the Unicam of Trixie is classic, so this path is for the Pi 5 and possibly future kernels |
| GPU encoders (D48) | Intel VA/Quick Sync, Jetson, i.MX untested. Vulkan Video is experimental and never chosen automatically, only when set as the encoder. It crashes at end of stream, and core dumps are off (D136) |
| Other boards (D47) | Detection and pipelines unit-tested. None run on the board yet |
| Windows bootstrap | `scripts/bootstrap.ps1` written but not yet run on Windows (Linux: Ubuntu + Fedora verified from scratch, macOS not yet) |
| GOP cache | Limited to 300 frames. Keyframes are forced every 1 s, so late joiners always get a full GOP with the shipped pipelines |
| Client A/V sync | pts-based (G7), unit-tested. Never listened to on real speakers |
| HDCP hint (G6) | Heuristic. Unverified on a real HDCP source |
| Own certificate (G10) | Clients pin: after a new certificate, every app shows a "certificate changed" warning (D41). A CA-validation mode would remove that step |
| Installs from .deb or .rpm (D89, D134) | On these installs, the admin page refuses signed-package and GitHub updates (`update::refuse_if_package_managed`). It tells the user to update with apt or dnf, so the two channels no longer mix. For a device moved between channels by hand, run `/usr/share/tapkvm/setup-pi.sh` one time |
| Packaging | amd64/armhf debs verified in containers. arm64 deb, macOS `.dmg`/codesign and Windows `install.ps1` never run on their platforms |
| Recording (G13) | Files have no Cues index (seeking scans clusters) |
| Home Assistant (D43) | RTSP and MQTT verified in Docker e2e. **Not yet tried with a real Home Assistant**. RTSP/MQTT are plain on the LAN |
| Clock correction (D40) | NTP sync on boot and every hour runs on the Pi. `clock_settime` itself is untested there (Docker has no CAP_SYS_TIME) |
| Alerts (G8) | Delivery verified to a local webhook only. ntfy/SMTP not sent to real services |
| Agent allowlist | not created (owner decision) |

## Feature gaps (reviewed 2026-12-02, all built except G17, see D39)
**Built with tests:**
- G1 watchdog · G2 clock check · G3 recovery codes · G4 sessions view · G5 client volume/stats · G6 HDCP message
- G7 A/V sync · G8 alerts · G9 scheduled backups · G10 own certificate · G11 packaging · G12 client self-update
- G13 recording · G14 metrics · G15 supply-chain checks · G16 fuzzing · G18 remote syslog

**G17 iOS / Android apps:** Android started as a preview (D157, docs/ANDROID.md). iOS not planned.

Not gaps, by design: per-client simulcast (one encoder on the Zero W, D7), web clients for viewers (D27), read-only root by default (D16).

## How to verify everything still works
```bash
scripts/bootstrap.sh --yes      # new machine
scripts/check.sh --e2e          # full gate incl. Docker end-to-end
scripts/check.sh --distros      # every supported distribution in containers (before a release)
scripts/check.sh --coverage     # coverage report; CI's gate is in docs/TESTING.md
scripts/release.sh bump X.Y.Z --no-tag   # a release: then build --snapshot, test-distros, tag, build (docs/RELEASING.md)
scripts/deploy-pi.sh <user>@<host> -- --yes   # update a Pi (add --dev-login-code only for test devices)
scripts/pi-smoke.sh <user>@<host>             # health + a real viewer session on the device
```

## Where the knowledge is
- Why: `docs/DECISIONS.md` (D1–D177).
- Who can do what: `docs/ACCESS.md` (generated, checked by a test).
- Use: `docs/USER-GUIDE.md`. Setup: `docs/SETUP.md`. Boards: `docs/HARDWARE.md`.
- What changed: `CHANGELOG.md`. History per session: `docs/devlog/`.
- The pre-release audit and its options per finding: `docs/EXTERNAL-AUDIT.md` (outcomes in ROADMAP Stage C).
- Agent map: `AGENTS.md`. Everything else: the docs table in README.

## Ownership / access
- Repository: local git at `~/projects/tapkvm`, branch `main`. No remote configured yet, nothing pushed.
- The repo contains no secrets. Each machine generates its test credentials into `~/.cache/tapkvm/dev/`, outside the repository.
