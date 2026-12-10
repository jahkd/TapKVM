# Handover — current state of TapKVM

**Read this first when taking over.** Keep it current: whoever changes the state, priorities or known issues updates it in the same commit.

*Last updated: 2026-12-02 (feature-gap round G1–G18 built, D39; 3 more bugs fixed).*

## Now (state in one screen)

**Built and verified in software:**
- server (capture supervisor, quality ladder, auth/TOTP/elevation, RAM DB + verified flush, audit chain, root helper, admin CLI);
- web GUI;
- native client (GUI + headless);
- operations round (D39): systemd watchdog, clock check, TOTP recovery codes, sessions view, HDCP/no-signal diagnosis, alerts (webhook/ntfy/e-mail), scheduled backups, own TLS certificate, client self-update, Matroska recording, Prometheus metrics, remote syslog, client volume/snapshot/A-V sync, .deb/.app/Windows packaging, cargo-deny + SBOM, fuzzing.

**Verification so far:**
- **166 tests** (130 server, 29 GUI client, 7 proto; unit + in-process integration for the API, WebSocket and input supervisor, plus robustness/fuzz-style tests), cargo-deny clean;
- **fresh-machine bootstrap verified** on clean Ubuntu 24.04 and Fedora 43 containers (about 5 minutes, build + tests green);
- clippy `-D warnings`;
- **Docker e2e suite 96/96** (3 concurrent clients under simulated HDMI loss, audio unplug and a weak uplink; root operations; scheduled backups, recording, metrics, alerts, recovery codes; CLI);
- Pi Zero W build checked: static **ARMv6/VFPv2** binary, runs under ARMv6 emulation.

**Never run on real hardware yet.** No Pi + C790, Wi-Fi hotspot, `setup-pi.sh`, update/restore with systemd, or desktop GUI window on a screen.

## Priorities (in order)
1. **Hardware bring-up on a Pi Zero W + C790.**
   - Run `scripts/setup-pi.sh` and work through `docs/TESTING.md` §4.
   - Expect fixes in `input.rs`/`pipeline.rs`: v4l2h264enc controls, dmabuf modes, EDID handling, `tc358743-audio` card name.
2. **Visual check of the desktop GUI client** on Linux/macOS/Windows (`cargo run -p tapkvm-client`).
3. **First CI run:** push to GitHub, fix whatever `.github/workflows/ci.yml` finds (macOS/Windows builds have never run).
4. **Other cross targets:** run `scripts/build-all.sh` (only ARMv6 done so far).
5. **Try the new operations features on the Pi**: USB drive for backups/recordings (docs/SETUP.md §9), a real alert destination, the systemd watchdog (`systemctl show tapkvm-server -p WatchdogUSec`).
6. **iOS / Android apps** against `docs/PROTOCOL.md` (G17, the only open gap).

## Known issues / risks
| Area | Note |
|---|---|
| Pi 5 | No hardware H.264 encoder: x264 software encode; the C790 port/overlay param (`cam0/cam1`) is unverified |
| 1080p30 on 2-lane CSI | D3 auto-fallback to 25 fps is implemented but unmeasured |
| I2S audio | Pin mapping in docs/SETUP.md §5 must be checked against the board revision |
| Wi-Fi watchdog/hotspot | Logic unit-tested only for parsing; behaviour needs a real NetworkManager |
| Windows bootstrap | `scripts/bootstrap.ps1` written but not yet run on Windows (Linux: Ubuntu + Fedora verified from scratch; macOS not yet) |
| GOP cache | Bounded at 300 frames. If an encoder stopped sending keyframes, late joiners would get an incomplete GOP. Keyframes are forced every 1 s, so this can't happen with the shipped pipelines |
| Client A/V sync | pts-based (G7), unit-tested; never listened to on real speakers. Ignores the audio device's own output latency |
| HDCP hint (G6) | Heuristic (signal locked + repeated "no frames"); unverified on a real HDCP source |
| Own certificate (G10) | Clients pin: after installing a new certificate every app shows a "certificate changed" warning and the user accepts it (D41). A CA-validation mode would remove that step |
| Certificate warnings (D41) | CLI flows verified against a real certificate change; the GUI warning screens compile and use the same logic but were not looked at on screen |
| .deb + web self-update | The update replaces the running `/usr/bin/tapkvm-server`; a later `apt upgrade` overwrites it (fine, but two update channels) |
| Packaging | amd64/armhf debs verified in containers; arm64 deb, macOS `.dmg`/codesign and Windows `install.ps1` never run on their platforms |
| Recording (G13) | ffmpeg decodes all frames; its probe prints one harmless "Error parsing Opus packet header". Files have no Cues index (seeking scans clusters) |
| Ethernet uplink detection | Wired Ethernet counts as "online" for the Wi-Fi watchdog only when it has a default gateway (a direct DVR cable doesn't). Unit-tested parser; not run against NetworkManager on a Pi |
| Home Assistant (D43) | RTSP verified with ffmpeg/ffprobe and MQTT with a real Mosquitto in Docker e2e; **not yet tried with a real Home Assistant** (Generic Camera/go2rtc, MQTT discovery UI). RTSP/MQTT are plain on the LAN |
| Remote keyboard/mouse (D44) | Gamepad mapping tested with a simulated pad only (no real pad in the test browser). HID reports, gadget configfs layout, controller lock and API tested with plain files standing in for `/dev/hidg*`; **not yet tried on a Zero or the DVR** (does the the DVR accept an absolute pointer? relative scale?). The Zero's USB port is then not available for a USB stick or Ethernet adapter |
| HDMI input mode picker (D45) | All five EDIDs pass `edid-decode -c`; picker, API and supervisor tested. **Not yet tried with the DVR:** which modes the the DVR actually outputs (its menu lists resolutions; refresh rates not documented) |
| MC-centric capture (D42) | Detection + subdev control + `media-ctl` pad formats unit-tested only. On the Zero W, Trixie's Unicam is **classic** (video-node centric), so this path is only for the Pi 5 and possibly future kernels |
| First Pi install (D46) | Zero W on Trixie: 720p60 capture → hardware encode verified after the D46 fixes. **Not yet:** 1080p30 source, I2S audio, a viewer end to end on the Pi, the DVR, remote keyboard/mouse on the DVR |
| GPU encoders (D48) | NVENC and AMD VA-API verified with TapKVM's pipeline on a PC (300/300 frames); Intel VA/Quick Sync, Jetson, i.MX untested; Vulkan experimental (crashes at end of stream) |
| Other boards (D47) | Zero 2 W, Pi 3/4/5, Rockchip (`hdmirx`, `mpph264enc`), RISC-V, x86: detection and pipelines unit-tested; **none run on the board yet**. Software fallback after 8 hardware-encoder failures |
| Clock correction (D40) | `clock_settime` and the timesyncd drop-in are untested on a Pi (Docker has no CAP_SYS_TIME); HTTPS time verified against the real sources on a dev machine |
| Alerts (G8) | Delivery verified to a local webhook only; ntfy/SMTP paths unit-tested (config generation), not sent to real services |
| Agent allowlist | not created (owner decision) |

## Feature gaps (reviewed 2026-12-02; **all built the same day except G17**, see D39)
Status ✅ = built with tests (where: D39 and CHANGELOG). Effort: S < 1 day, M 1–3 days, L > 3 days.

| # | Gap | Why it matters | Effort |
|---|---|---|---|
| G1 ✅ | **systemd watchdog** (`WatchdogSec=` + `sd_notify` from the hub loop) | `Restart=always` only catches crashes, not a hung process | S |
| G2 ✅ | **Clock sanity**: check `timedatectl`/NTP sync; warn in the GUI when the clock is unsynced | No RTC on the Pi: TOTP, cert validity, audit timestamps and log retention all depend on the clock (offline boots start at the fake-hwclock time) | S |
| G3 ✅ | **TOTP recovery codes** (10 one-time codes shown at enrolment) | Today a lost phone means SSH + CLI reset; codes avoid that without weakening D30 | S |
| G4 ✅ | **Active sessions view**: list web sessions/devices, "sign out everywhere else" | Standard SOC 2-style control; partly covered by device revoke | S |
| G5 ✅ | **Client volume/mute + stats overlay toggle** in the GUI | Only on/off audio at start today | S |
| G6 ✅ | **HDCP / unsupported-mode message** (detect via `v4l2-ctl` timings + no frames) | HDCP sources show "no signal" with no explanation | S |
| G7 ✅ | **Pts-based A/V sync** in the GUI client | Audio plays on arrival; drift shows on long sessions or over a VPN | M |
| G8 ✅ | **Alerts out**: optional webhook / ntfy / e-mail on input lost > 60 s, Wi-Fi fallback, flush failure, throttling | Admin only sees problems when looking at the GUI | M |
| G9 ✅ | **Scheduled backups** to a path/USB stick and download reminder | Backup exists but is manual | S |
| G10 ✅ | **Custom TLS certificate import** (e.g. Tailscale cert / own CA) | Avoids fingerprint pinning steps for many clients | S |
| G11 ✅ | **Packaging**: `.deb` for the server and headless client, macOS `.app`/dmg, Windows installer, client systemd unit for Pi TV boxes | Install is copy-binary + script today | M |
| G12 ✅ | **Client self-update check** (server hosts matching client binaries) | Keeps clients and server protocol in step | M |
| G13 ✅ | **Server-side recording / snapshot** (to RAM or USB, never SD) | Useful, but costs CPU on the Zero W; opt-in only | M |
| G14 ✅ | **Metrics endpoint** (Prometheus text) for fleet/VPN monitoring | Nice for many boxes; GUI already shows the numbers | S |
| G15 ✅ | **Supply-chain checks**: `cargo deny`/`cargo audit` in `check.sh` and CI, SBOM per release | Fits the 20-year/SOC 2 goals | S |
| G16 ✅ | **Fuzzing** the Annex-B, Ogg, frame-header and netd JSON parsers (`cargo fuzz`) | They parse untrusted/subprocess bytes | S |
| G17 | **iOS / Android apps** (Priority 6) | Planned, not started (owner: later) | L |
| G18 ✅ | **Remote syslog forward** (optional) | Long log retention without SD writes | S |

Not gaps, by design: per-client simulcast (one encoder on the Zero W, D7), web clients for viewers (D27), read-only root by default (D16).

## How to verify everything still works
```bash
scripts/bootstrap.sh --yes      # new machine
scripts/check.sh --e2e          # full gate incl. Docker end-to-end
```

## Where the knowledge is
- Why: `docs/DECISIONS.md` (D1–D48).
- Boards: `docs/HARDWARE.md` (what is tested, how detection works, adding a board).
- What changed: `CHANGELOG.md`.
- Session-by-session history: `docs/devlog/`.
- Agent map: `AGENTS.md`.
- Everything else: README's docs table.

## Ownership / access
- Repository: local at `~/projects/tapkvm`; no remote configured yet, nothing committed.
- No secrets live in the repo. Test credentials are generated per machine into `.dev/` (git-ignored).
