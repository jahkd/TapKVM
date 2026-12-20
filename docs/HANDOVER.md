# Handover: current state of TapKVM

**Read this first when taking over.** Keep it current: whoever changes the state, priorities or known issues updates it in the same commit.

*Last updated: 2026-12-20 (D1–D164, release 1.1.0 tagged, built by GitHub as a draft (D160); the 1.0.18 release and tag are deleted once 1.1.0 is published).*

## Now (state in one screen)

**Built and verified in software:**
- **Server:** capture supervisor with recovery ladder and software fallback, quality ladder, HDMI-in mode picker (default 720p at the source's rate, D45, D94), audio, RAM database with verified flush, hash-chained audit trail, root helper `netd`.
- **Accounts and security:** argon2id passwords, TOTP with downloadable recovery codes, elevation, granular permissions with seeded groups and no privilege escalation (D49, D60), one-time sign-in codes in development builds only (feature `login-code`), Security checks page with Lynis (D53), crawler and AI-agent blocking (D63), stream cipher choice (D59), optional unencrypted LAN video (D62).
- **Admin web page** (Tailwind 4, offline): dashboard, live preview with remote keyboard/mouse/touch/gamepad, users and groups, Wi-Fi and hotspot, SSH keys and key generator, Linux users and sudoers, file manager, network shares (D55), connected devices (D54), session times (D56), web terminal (D66), kernel modules and packages (D67), backup/restore, self-update.
- **Other ways in:** native Rust client (a window program; D144 removed the headless client and its TV box service), RTSP and MQTT for Home Assistant (D43), Remote Desktop server, TLS only (D65, D127), VNC server, VeNCrypt only (D128), uci-style settings command line (D64).
- **Remote keyboard and mouse** through the USB gadget (D44): relative or absolute mouse, mouse capture, USB speed and current options.
- **Boards and GPUs:** Pi Zero W/Zero 2 W/3/4/5, Rockchip, Jetson, i.MX, RISC-V, x86 with NVENC/VA-API (D47, D48); one installer for apt, dnf/yum and pacman (D91; openSUSE dropped in 1.0.15, D145).
- **Operations (D39–D41):** systemd and hardware watchdogs, clock fixing with NTP from the internet or the local network (D40), alerts, scheduled backups, recording, metrics, remote syslog, Wi-Fi self-repair (D61), `.deb`/`.rpm` (production and development) and desktop packaging, SBOM (D90, D104).
- **Audit and access hygiene (1.0.0):** the web terminal needs root's permission, checked by the root helper (D113); every audit entry can be forwarded off the device over syslog UDP/TCP/TLS or an HTTPS webhook (D114); Access Review export and 90-day app sign-ins (D115); desktop app icons (D116); third-party notices (D117).
- **Platforms (1.0.5, D126):** `build-all.sh` also makes the ARM Linux clients and Windows on ARM; `scripts/build-macos.sh` makes the Apple Silicon set on a Mac (D147: no Intel or universal set from 1.0.15). The cross image is `tapkvm-cross:1.100.1-2`.
- **Client window (1.0.5, D124):** menu bar, toolbar, status bar, dialogs; a profile per saved server and app preferences in `client.toml`; encryption and mouse type always shown; relative-mouse pointer capture; Send keys. Mouse type (while controlling) and stream quality (with `settings.manage`) can be changed from the client over the stream (`tune`, D125). Otherwise it only watches and controls: the box is managed in its admin page. Not yet tried by hand against a real box on Windows or macOS.
- **Hardware inventory (1.0.3, D122):** System → Hardware (board, processor, interfaces, Bluetooth, disks, PCI, USB, sensors; Download as JSON) and dashboard cards for interfaces and disks, from the kernel's tables only; memory modules from the root helper (SMBIOS); audited download; job *Watch for hardware changes*; `hardware.json` in the diagnostics bundle.
- **Security tools (1.0.1, D119):** fail2ban (Security checks → Fail2ban, dashboard widget), needrestart (System → Restarts, dashboard widget, daily job), apt-listbugs (Packages card), libpam-tmpdir (Web terminal card); each installed by a Security checks Fix and managed on its page, with the conflicts handled in code.

- **1.0.11 (D133):** pictures stretched by default (viewer, kiosk, admin page); full-screen bars with Take/Release control, Exit and Quit (hide after 10 s); a full-screen screen watches until control is taken and gives it back on leaving; the kiosk restarts only after a failure; the hardware player restarts on a picture-size change (the half-picture bug); menu sections toggle on tap; board `max_bitrate_kbps` (Pi Zero W 2500); seven computer/DVR HDMI-in modes; every version change recorded at start; updates from GitHub releases (off until a repository is set); daily/weekly device restart jobs (off); restore takes only `.tapkvmbak`; program icons (Windows `.exe` resources via zig, Linux menu icon, a server icon).
- **Also in 1.0.11 (D132):** dead viewer connections give their place back within seconds.
- **Also in 1.0.11 (D134):** board-, OS- and CPU-agnostic work: 19 more board profiles (from mainline device trees; untested, UNVERIFIED values marked); capture device and Wi-Fi interface `auto`; raw-video USB grabbers and their sound cards; Pi-only V4L2 encoder tuning; board `max_fps_1080` honoured; GPIO chip per line by label, LED pull, line picker, board `[gpio]`/`[serial]` suggestions; adaptive sound buffering (viewer, browser, GStreamer); sound controls follow the box; installer: `install.env`, firewalld/ufw, Arch/MicroOS/chrony/wicked, SD-card checks, watchdog, `scripts/uninstall.sh`; packages: ARMv6 guard, openSUSE deps, upgrade refresh; updates: exact CPU, channel, lock, no retry of failed releases.
- **1.0.12 (D135–D140):** everything after the 1.0.11 tag. D135: SOC 2 hardening: TOTP secrets encrypted at rest (device key, sealed in a TPM 2.0 when present, fail-closed with a factory reset when that TPM disappears), required authenticators and password rules (Settings → Security → Sign-in rules), hardware clock binding and write-back, a thin systemd sandbox for `tapkvm-netd`, pinned CI actions with CodeQL/gitleaks/provenance and a signed `SHA256SUMS-desktop`, `SECURITY.md`, and the generated `docs/SOC2-EVIDENCE.md`. Real TPM sealing and a real hardware clock are not yet tried on hardware.
- **1.0.14 (D142):** the installer no longer lets the hardware watchdog reset a board during updates; a power cut during a save keeps the save; everything is saved before any reboot or restart job; actions that can do harm ask with the reason and an "I understand the risk" box instead of refusing (recordings on a wearing disk, remembered per folder and resettable under Settings → Security → Accepted risks); the hardware is probed instead of trusted from the board profile (`missing_hardware`, "Not available on this hardware"); a network share that stops answering no longer stalls the server, and folders the service can't write are refused at once; files and recordings can be viewed in the page; the admin page audit (permissions per control, confirms before deletes and restarts, escaped values, polls that don't keep a session alive); the viewer draws with OpenGL where wgpu finds no graphics chip and always leaves full screen with Esc; development switches only in development builds; the `dist/prod|dev/` layout; every supported distribution in containers (`scripts/test-distros.sh`); a docs check (`scripts/lib/check-docs.sh`); builds and checks at about 90% of the machine (`--jobs`, `--max-load`).
- **1.0.15 (D143–D147, never published; released as 1.0.16, D148):** two products. The server is released for Linux only. The client is one window program (`tapkvm-client`) for Linux x64/ARM64/ARMv7 (Debian 12 or newer), Windows and macOS; it takes the place of 1.0.14's desktop viewer and has no command line (Add server, Record, Install update and Full screen at login are in the window). The headless client, its GStreamer hardware player and the `tapkvm-client-tv` service are gone; ARMv6 (Pi Zero W, Pi 1) and RISC-V get no client. The tests use `tapkvm-test-client` (feature `test-tools`, never released). `packaging/test-client-upgrade.sh` checks the upgrade from a 1.0.14 viewer and from the 1.0.14 headless client.
- **1.1.0 (D159–D164):** remote access through the owner's own Cloudflare tunnel, end to end encrypted, for every app (D159), tested on the Pi Zero W and the Android emulator in both directions; the bell with tasks and alerts by permission (D161); the Android app keeps its boxes with the token sealed in the Android Keystore, shows their status, retries a lost stream and has a dev build with samples (D162); reinstalling the running release from GitHub (D163); CodeQL on the PC (D164).

**Verification so far:**
- **1445 Rust tests** on 2026-12-15 (1240 server, 164 client, 8 protocol, 4 keyboard-bridge protocol, 15 update packages, 14 tooling; none skipped): unit tests plus in-process API, WebSocket, supervisor, permission, terminal and feature-interaction suites, property tests, upgrade fixtures of 1.0.0 and 1.0.10, and robustness tests; 12 fuzz targets (`fuzz/`, run by hand). Shell tests: update apply/roll-back, uninstall, attribution check. clippy `-D warnings` and cargo-deny pass with no advisory exceptions.
- **Drift tests** keep the docs honest: every route has a guard and is in `docs/PROTOCOL.md` and `docs/ACCESS.md`; every changing route is audited; every decision cited in code exists.
- **Docker e2e suite 411/411** (full gate on 2026-12-15 for 1.0.15), including encrypted backups and restore preparation (D107, D108), the newer features, a real shell through the web terminal under root's policy (D113), audit entries arriving at a TCP syslog collector (D114), the access review (D115) and the RTSP, MQTT and RDP off-switches.
- **Every supported distribution** in clean containers, 9 images (`scripts/test-distros.sh`, list in `scripts/lib/distro-images.txt`): unit tests, our packages, the upgrade from the previous release and the installer's package step.
- **GPU encoders** on a PC: NVENC and AMD VA-API, 300/300 frames.

**On the Pi Zero W (Raspberry Pi OS Trixie, C790): production builds, updated in place from 1.0.0 (wiped and installed 2026-12-12, ROADMAP C13) to 1.0.13 (2026-12-13), each update followed by `pi-smoke.sh`.** During the 1.0.12 update the board reset by itself while services restarted (no shutdown in the journal; most likely the 1-minute hardware watchdog while `systemctl daemon-reload` took 14 s at a time on 363 MB); it came back by itself, and the database written during the reset failed verification and was replaced by the previous generation as designed (D31). Before the reinstall, the 1.0.0 development build passed 21 feature checks on the device (one-time sign-in, terminal policy, audit forwarding refusing plain HTTP, access review JSON/CSV, every admin API page, encrypted backup → download → upload → restore applied, audit chain verified). The production install passed `smoke.sh --no-stream`; video on 1.0.0 was not checked because no HDMI source was sending a signal. Earlier builds:
- `scripts/pi-smoke.sh` passes: 720p30 capture → hardware H.264 → a real viewer session decoded with ffprobe; no power, heat or encoder problems.
- Remote keyboard/mouse worked against a MacBook as the HDMI source (absolute mode; full-speed USB fixed the disconnects).
- Checked on the device: web terminal (real shell through `netd`), kernel modules and packages, the settings command line, audit entries for all of them. RDP answers on port 3389 and picks TLS even when NLA is asked for.
- **Since 1.0.10:** a DVR is the source (1280×1024@60, relative mouse), a Pi 3B with a desktop is a full-screen screen (`tapkvm-viewer-kiosk` up to 1.0.14, `tapkvm-client-kiosk` from 1.0.15).
- **Not yet on the device:** a full RDP session, mouse capture, 1080p sources, sound end to end over I2S, Home Assistant, real alert destinations.

## Priorities (in order)
0. **Publish and deploy 1.0.16** (1.0.15 was tagged but its release job was skipped, D148; its changes are in 1.0.16) (owner's OK) to the test Pi Zero W and the Pi 3B screen, reboot, and run `scripts/pi-smoke.sh` (with streaming) against the production install.
1. **Watch the Pi's Wi-Fi drops.** The Pi keeps disappearing from the LAN for long stretches. On 2026-12-11 its log showed it was *not* frozen (it renewed DHCP and synced NTP the whole time), so suspect the router/access point (ARP, client isolation, band steering) or power through the USB hub. Self-repair (D61) and the SD-card system log are now on; check `journalctl -b -1` after the next drop.
2. **Hand checks on the Pi:** a full RDP session (Remmina or Windows App), mouse capture, the new admin page look on phone and PC.
3. **The DVR as the source:** which HDMI modes it sends, relative vs absolute mouse and its scale, the pattern-lock drag.
4. **Visual check of the desktop GUI client** on Linux/macOS/Windows (`cargo run -p tapkvm-client`), including the certificate warning screens.
5. **First CI run:** needs a git remote; then fix whatever `.github/workflows/ci.yml` finds (macOS/Windows builds have never run).
6. **Other boards** on real hardware (Zero 2 W, Pi 4/5, Rockchip, x86 with a USB grabber).
7. **Licence:** MIT (owner's decision, 2026-12-11). `LICENSE` is in the repo root; manifests and the firmware crate say MIT; `THIRD_PARTY_NOTICES.md` (generated, D117) ships in every package.
8. **The Android app (D157, docs/ANDROID.md):** a preview in `android/`, built by `scripts/build-android.sh` and CI (job `android`), not published; its screens and stream are tested on the PC with the workspace's tests (73, end to end against the client's stand-in box). It pairs from the box's QR code (D158: the phone's camera app, its own scanner, a picture, a pasted link); a code read by a real phone's camera is not yet tried. Next: the real client in it instead of sample boxes (saved boxes, the desktop's actions, sound, updates through Android's installer), the activity-restart hang, and the owner's choices of application id and release key. iOS: not planned; RDP for phone apps.

## Owner decisions before publishing

Open, and only the owner can make them:
- **Where the repository is hosted**, which also picks the CI. `.github/workflows/` is ready for GitHub; Codeberg (Forgejo Actions) or GitLab would need it ported.
- **The GitHub repository (D138).** Set `PROJECT_REPO="owner/name"` in `packaging/project.env` before the first public release: local builds compile it in as the default update source (CI uses its own repository through `TAPKVM_REPO`), and the package URL follows it.
- **The project URL and the package maintainer address (D135).** Both live in `packaging/project.env`: the repository is `jahkd/TapKVM` (D138; the package URL follows it), the maintainer the project contact. Vulnerability reports go through GitHub's private reporting (`SECURITY.md`): turn it on, with secret scanning and push protection, under the repository's Settings → Code security when the repository is published.
- **The Android app's application id and release key (D157):** `org.tapkvm.android` was picked by an agent; Android updates an installed app only under the same id and signing key, so both are settled before its first public release. The build signs with `TAPKVM_ANDROID_KEYSTORE` when set, else a local test key.
- **The release signing key:** made 2026-12-12 (`260d2e28c178dc3c`, D118) on this PC at `~/.config/tapkvm/release-key.pk8`. **Back it up offline**; whoever holds it can push updates to every device. For CI, add it as the secret `TAPKVM_RELEASE_KEY_B64` (docs/RELEASING.md).
- **Git history:** done on 2026-12-12 (D110): every commit uses the name TapKVM and the owner's chosen author identity; private details and tool attribution are gone. A verified zip of the folder was taken before the rename but is no longer kept, so the history from before the rewrite no longer exists anywhere.

## Pending (needs the owner or hardware)

What 1.0.14 could not finish without the owner or a device (D142):
- **Publishing on GitHub:** push the repository, turn on branch protection (CI's checks required), private vulnerability reporting, secret scanning and push protection, and add the release key as the secret `TAPKVM_RELEASE_KEY_B64`. CI has never run on a remote; it was checked locally (YAML, shellcheck of every step and script; actionlint and act were not installed).
- **macOS:** `scripts/build-macos.sh` has never run; signing and notarization need an Apple Developer account.
- **Windows:** the `.exe` files are not Authenticode-signed (needs a code-signing certificate).
- **Real hardware not yet tried:** TPM 2.0 sealing and a real hardware clock (D135), boards other than the Pi Zero W and Pi 3B, sound end to end over the C790's I2S.
- **The DVR as the source:** keyboard and mouse (relative mode and its scale, the pattern-lock drag) not yet checked by hand.
- **Home Assistant:** RTSP and MQTT are tested against local servers, not against a real Home Assistant.
- **A Mac as the HDMI source:** the EDID that looks like a real monitor (B9) waits for a test with a Mac; until then "Force this mode" (Settings → Video & audio → HDMI input mode) offers one mode only.

## Known issues / risks
| Area | Note |
|---|---|
| Docker e2e: one lost response | Twice on 2026-12-12, a single request (a different one each time) got an empty reply after the server had handled it; three later runs were clean. The e2e helper `c()` now prints curl's exit code; if it shows again, look at the HTTPS accept path under load |
| Pi Wi-Fi reachability | Long drops seen repeatedly (Priority 1). Power save is off (`iw` and the NetworkManager drop-in). Not a crash: watchdogs don't fire and the Pi keeps talking to the router |
| Earlier freeze with a MacBook source | Once the Pi stopped answering for 5 minutes right after audio from a new source started; the kernel log was lost (RAM journal). The system log now goes to the SD card while this is open |
| RDP (D65) | TLS mode only: clients warn "no NLA". Microsoft's phone apps don't accept H.264 from a server, so phones would need a slow fallback (not built). No sound yet |
| Web terminal (D66) | Runs as the chosen Linux account; with an account that has passwordless sudo it is effectively root. Off by default, needs elevation, audited (not keystrokes) |
| Pi 5 | No hardware H.264 encoder: x264 software encode; the C790 port/overlay param (`cam0/cam1`) is unverified |
| 1080p30 on 2-lane CSI | D3 auto-fallback to 25 fps is implemented but unmeasured |
| I2S audio | Pin mapping in docs/SETUP.md §5 must be checked against the board revision; sound end to end not confirmed |
| Remote keyboard/mouse (D44) | Used against a MacBook and the DVR. A source may switch its USB port off after this device restarts (seen with the DVR after the 1.0.12/1.0.13 update resets): the page then says to replug the cable or restart the source (D142). The Zero's USB port is then not available for a USB stick or Ethernet adapter |
| HDMI input mode picker (D45) | All EDIDs pass `edid-decode -c`; used with the DVR (720p and 1600x900 EDIDs, 1280x1024 input) |
| Mac as the HDMI source | A Mac can show a black screen on the HDMI input. An EDID that looks like a real monitor (as dummy plugs do) is the planned fix; it waits for a test with a Mac so the DVR's modes are not put at risk (D142) |
| MC-centric capture (D42) | Unit-tested only. On the Zero W, Trixie's Unicam is classic, so this path is for the Pi 5 and possibly future kernels |
| GPU encoders (D48) | Intel VA/Quick Sync, Jetson, i.MX untested; Vulkan Video is experimental and never chosen automatically (only when set as the encoder; it crashes at end of stream, core dumps are off, D136) |
| Other boards (D47) | Detection and pipelines unit-tested; none run on the board yet |
| Windows bootstrap | `scripts/bootstrap.ps1` written but not yet run on Windows (Linux: Ubuntu + Fedora verified from scratch; macOS not yet) |
| GOP cache | Bounded at 300 frames; keyframes are forced every 1 s, so late joiners always get a full GOP with the shipped pipelines |
| Client A/V sync | pts-based (G7), unit-tested; never listened to on real speakers |
| HDCP hint (G6) | Heuristic; unverified on a real HDCP source |
| Own certificate (G10) | Clients pin: after a new certificate every app shows a "certificate changed" warning (D41). A CA-validation mode would remove that step |
| Installs from .deb or .rpm (D89, D134) | The admin page refuses signed-package and GitHub updates on these and says to update with apt or dnf (`update::refuse_if_package_managed`), so the two channels no longer mix. A device moved between channels by hand: run `/usr/share/tapkvm/setup-pi.sh` once |
| Packaging | amd64/armhf debs verified in containers; arm64 deb, macOS `.dmg`/codesign and Windows `install.ps1` never run on their platforms |
| Recording (G13) | Files have no Cues index (seeking scans clusters) |
| Home Assistant (D43) | RTSP and MQTT verified in Docker e2e; **not yet tried with a real Home Assistant**. RTSP/MQTT are plain on the LAN |
| Clock correction (D40) | NTP sync on boot and hourly runs on the Pi; `clock_settime` itself is untested there (Docker has no CAP_SYS_TIME) |
| Alerts (G8) | Delivery verified to a local webhook only; ntfy/SMTP not sent to real services |
| Agent allowlist | not created (owner decision) |

## Feature gaps (reviewed 2026-12-02; all built except G17, see D39)
G1 watchdog · G2 clock check · G3 recovery codes · G4 sessions view · G5 client volume/stats · G6 HDCP message · G7 A/V sync · G8 alerts · G9 scheduled backups · G10 own certificate · G11 packaging · G12 client self-update · G13 recording · G14 metrics · G15 supply-chain checks · G16 fuzzing · G18 remote syslog: **built with tests**.
**G17 iOS / Android apps:** Android started as a preview (D157, docs/ANDROID.md); iOS not planned.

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
- Why: `docs/DECISIONS.md` (D1–D164).
- Who may do what: `docs/ACCESS.md` (generated, checked by a test).
- Using it: `docs/USER-GUIDE.md`; setting it up: `docs/SETUP.md`; boards: `docs/HARDWARE.md`.
- What changed: `CHANGELOG.md`; session-by-session history: `docs/devlog/`.
- The pre-release audit and its options per finding: `docs/EXTERNAL-AUDIT.md` (outcomes in ROADMAP Stage C).
- Agent map: `AGENTS.md`. Everything else: README's docs table.

## Ownership / access
- Repository: local git at `~/projects/tapkvm`, branch `main`; no remote configured yet, nothing pushed.
- No secrets live in the repo. Test credentials are generated per machine into `~/.cache/tapkvm/dev/`, outside the repository.
