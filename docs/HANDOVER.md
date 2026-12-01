# Handover — current state of TapKVM

**Read this first when taking over.** Keep it current: whoever changes the state, priorities or known issues updates it in the same commit.

*Last updated: 2026-12-01 (evening: test expansion, 5 bugs fixed).*

## Now (state in one screen)

**Built and verified in software:**
- server (capture supervisor, quality ladder, auth/TOTP/elevation, RAM DB + verified flush, audit chain, root helper, admin CLI);
- web GUI;
- native client (GUI + headless).

**Verification so far:**
- **94 tests** (unit + in-process integration for the API, WebSocket and input supervisor);
- **fresh-machine bootstrap verified** on clean Ubuntu 24.04 and Fedora 43 containers (about 5 minutes, build + tests green);
- clippy `-D warnings`;
- **Docker e2e suite 76/76** (3 concurrent clients under simulated HDMI loss, audio unplug and a weak uplink; root operations; CLI);
- Pi Zero W build checked: static **ARMv6/VFPv2** binary, runs under ARMv6 emulation.

**Never run on real hardware yet.** No Pi + C790, Wi-Fi hotspot, `setup-pi.sh`, update/restore with systemd, or desktop GUI window on a screen.

## Priorities (in order)
1. **Hardware bring-up on a Pi Zero W + C790.**
   - Run `scripts/setup-pi.sh` and work through `docs/TESTING.md` §4.
   - Expect fixes in `input.rs`/`pipeline.rs`: v4l2h264enc controls, dmabuf modes, EDID handling, `tc358743-audio` card name.
2. **Visual check of the desktop GUI client** on Linux/macOS/Windows (`cargo run -p tapkvm-client`).
3. **First CI run:** push to GitHub, fix whatever `.github/workflows/ci.yml` finds (macOS/Windows builds have never run).
4. **Other cross targets:** run `scripts/build-all.sh` (only ARMv6 done so far).
5. **iOS / Android apps** against `docs/PROTOCOL.md`.

## Known issues / risks
| Area | Note |
|---|---|
| Pi 5 | No hardware H.264 encoder: x264 software encode; the C790 port/overlay param (`cam0/cam1`) is unverified |
| 1080p30 on 2-lane CSI | D3 auto-fallback to 25 fps is implemented but unmeasured |
| I2S audio | Pin mapping in docs/SETUP.md §5 must be checked against the board revision |
| Wi-Fi watchdog/hotspot | Logic unit-tested only for parsing; behaviour needs a real NetworkManager |
| Windows bootstrap | `scripts/bootstrap.ps1` written but not yet run on Windows (Linux: Ubuntu + Fedora verified from scratch; macOS not yet) |
| GOP cache | Bounded at 300 frames. If an encoder stopped sending keyframes, late joiners would get an incomplete GOP. Keyframes are forced every 1 s, so this can't happen with the shipped pipelines |
| Client A/V sync | Audio is played on arrival (fine on a LAN); pts-based sync is possible later |
| Agent allowlist | not created (owner decision) |

## How to verify everything still works
```bash
scripts/bootstrap.sh --yes      # new machine
scripts/check.sh --e2e          # full gate incl. Docker end-to-end
```

## Where the knowledge is
- Why: `docs/DECISIONS.md` (D1–D38).
- What changed: `CHANGELOG.md`.
- Session-by-session history: `docs/devlog/`.
- Agent map: `AGENTS.md`.
- Everything else: README's docs table.

## Ownership / access
- Repository: local at `~/projects/tapkvm`; no remote configured yet, nothing committed.
- No secrets live in the repo. Test credentials are generated per machine into `.dev/` (git-ignored).
