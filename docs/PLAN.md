# TapKVM — HDMI-over-Wi-Fi streamer (Pi server + web admin + Rust desktop client)

> **Scope update 2026-12-01** (details and options in DECISIONS.md D19–D28):
> - The Pi runs **Raspberry Pi OS Lite** (headless). `setup-pi.sh` installs every dependency, including NetworkManager, zram and sshd. The Pi's only job is TapKVM.
> - **Admin GUI = root on the Pi** (login is enough; every action audited):
>   - SSH authorized_keys for root and all users, keypair generation, Linux user management, sshd settings
>   - whole-filesystem file manager (upload/download)
>   - backup/restore, log and diagnostics export
>   - server-binary update with auto-rollback
>   All privileged work runs in the root helper `netd`.
> - **Minimal SD writes:** RAM-first logs (only warn/error flushed every 10 min), RAM-only web sessions/codes, throttled `last_seen`, journald volatile, tmpfs, zram, noatime.
> - **Web GUI:** Tailwind CSS 4, compiled at build time into embedded CSS, with plain JavaScript (Alpine.js was dropped for CSP reasons, D25). No CDN; works air-gapped. Admins only; viewers use the native apps.
> - **Network:** LAN, router-level VPN (Tailscale) or offline. No internet dependency. Clients support manual host/IP plus remembered servers, since mDNS is LAN-only.
> - **Native desktop client:** Rust (egui + openh264 + pure-Rust Opus decoder + cpal). Headless GStreamer build for Pis.
>
> **Later additions (D29–D37):**
> - TOTP and 20-minute elevation for very serious actions;
> - the whole DB in RAM with verified flushes;
> - complete logs plus a hash-chained audit trail (SOC 2-style);
> - the `tapkvm-server admin` CLI over a root-only socket;
> - Docker for everything, with per-component compose files and an e2e suite;
> - Rust 1.100.1 pinned with the latest stable crates, plus a project-local toolchain (`scripts/rust-env.sh`);
> - documentation as part of done.
>
> Updated implementation order:
> 1. SD-wear changes
> 2. netd privileged features (SSH, users, files, backup, update) + API
> 3. Tailwind/Alpine GUI rebuild with the new pages
> 4. Native client
> 5. Setup script (full install, RAM/zram/journald tuning), builds, docs
> 6. End-to-end verification


## Context
The user is building an HDMI → Wi-Fi streaming box. Hardware: **Pi Zero W gen 1 (ARMv6, 512 MB, 2.4 GHz)** + **C790 (TC358743) HDMI→CSI-2** board. It must also run on the Zero 2 W, Pi 3, Pi 4, Pi 5, PCs and Macs. Deliverables go in **`~/projects/tapkvm`** (new directory):
- `scripts/setup-pi.sh` (run as root),
- **`tapkvm-server`** (Rust): auth (SQLite), web admin GUI, multi-client streaming with automatic quality, audio, input fault recovery, Wi-Fi management with a setup hotspot,
- **`tapkvm-client`** (Rust desktop): Linux/Windows/macOS, x64 + arm64, Apple Silicon + Intel, and Pis,
- a protocol and pairing flow ready for later iOS/Android apps (not built now).

**Stable video is the top priority.** Maximum modes: **1080p30** and **720p60**.

Host: distro `rustc 1.93` (no rustup, cross or zig), Docker available, GStreamer installed.

**First implementation step:** write this plan to `~/projects/tapkvm/docs/PLAN.md`, and write the decisions below to `~/projects/tapkvm/docs/DECISIONS.md`. Each entry lists the question, all the options, and the selected answer, marked "user" or "default, open to change". Keep both files updated as work continues.

## Decisions (to go into DECISIONS.md)
| # | Question | Options | Selected |
|---|---|---|---|
| D1 | Audio in v1? | Phase 2 / **v1** | **v1, user.** Works on every Pi. When the I2S header isn't connected, clients show "No audio"; when it's connected, audio starts automatically (hot-detect). |
| D2 | Browser live preview in the admin GUI? | **WebCodecs** / none | **WebCodecs, user** |
| D3 | 1080p frame rate | **Auto 30 → fall back to 25** / fixed 25 | **Auto, user** |
| D4 | Transport security | **HTTPS self-signed + pinning** / plain HTTP | **HTTPS, user** |
| D5 | Encoder integration | **GStreamer subprocess** / linked gstreamer-rs | Subprocess (default). Keeps the server pure Rust and allows static musl builds for ARMv6. |
| D6 | Stream protocol | **Custom WSS (length-prefixed AUs)** / RTSP / WebRTC | WSS (default). One port and one auth system; easy for mobile and WebCodecs. |
| D7 | Quality-change mechanism | **Restart pipeline with new params** / dynamic encoder controls | Restart (default), with clients holding the last frame during the gap. Hysteresis keeps switches rare. |
| D8 | Input loss behavior | **Clients hold last frame + "buffering" overlay, audio pauses, event logged** / server re-encodes a frozen frame | Clients hold (default). Matches "fill with previous frame" without using the encoder. |
| D9 | Wi-Fi stack | **NetworkManager (nmcli)** / hostapd+wpa_supplicant | NM (default). It's the Pi OS default, and its hotspot mode is built in. |
| D10 | Privilege split | **Root `tapkvm-netd` helper + unprivileged `tapkvm-server`** / single root daemon | Split (default). Wi-Fi changes, module reload and reboot go through a Unix socket to the root helper. |
| D11 | Hotspot | SSID `TapKVM-Setup-<MAC4>`, password **`pi-jaCk3r`** (set in the script, changeable in the GUI; replaced by a random one per device in D141), captive-portal redirect | user + default |
| D12 | Admin credentials | **Random password written to `/root/tapkvm-admin-credentials.txt` (0600)** | user |
| D13 | Client onboarding | **Admin creates the user, plus a 6-digit pairing code / QR (10 min) for apps** / username+password only | Both (default) |
| D14 | Web GUI tech | **Vanilla HTML/JS embedded in the binary, no build step** / WASM SPA | Vanilla (default). Light enough for the Zero W. |
| D15 | Audio codec and transport | **Opus 48 kHz stereo via gst `opusenc ! oggmux` → Rust Ogg parser**; client decodes with bundled libopus | default |
| D16 | Read-only root filesystem | Optional, **off by default** | default. It conflicts with SQLite and Wi-Fi config writes. |

## Architecture
```
HDMI → C790 ─CSI→ /dev/video0 ──► gst video subprocess (H.264 Annex-B → stdout)
            └I2S→ ALSA tc358743 ─► gst audio subprocess (Opus/Ogg → stdout)
                                    │
tapkvm-server (unprivileged, tokio) ◄──┘
 ├─ input supervisor: state machine Locked/Unstable/Lost, recovery ladder
 ├─ annexb/ogg parsers → Hub (broadcast + GOP cache + per-client lag control)
 ├─ quality controller (auto ladder, re-evaluated on join/leave + every 10 s)
 ├─ axum HTTPS :443 (web GUI, REST, WSS /api/stream), HTTP :80 → redirect / captive portal
 ├─ SQLite: users, devices, sessions, pairing codes, events (logs), settings
 └─ Unix socket ──► tapkvm-netd (root): nmcli Wi-Fi/hotspot watchdog, modprobe, reboot
```

## Server details

### Video modes and the auto-quality ladder
The ladder, from best to lowest:
- **L0:** 1080p30 at 6 Mbps (1080p25 if D3 fell back to 25)
- **L1:** 1080p at 4 Mbps
- **L2:** 720p60 at 4 Mbps (720p30 at 3 Mbps if the source is 1080p and is being scaled down)
- **L3:** 720p30 at 2 Mbps

How it works:
- 720p from a 1080p source is scaled in hardware with `v4l2convert` (the ISP).
- There's one encode for everyone. Extra clients cost Wi-Fi bandwidth only, not encoder work. The Zero W's encoder can't run two encodes at once, so all clients share one level.
- **Re-evaluation happens on every client join and leave and every 10 s.** Inputs are the measured send throughput, per-client queue lag (RTT from Ping/Pong) and a configurable uplink budget (default 16 Mbps, learned from the peak achieved).
- It **moves down** after 3 s of sustained lag or over-budget, and **moves back up** only after 30 s stable *and* when the projected bitrate × clients fits the budget. When clients leave, it re-evaluates straight away and steps up one level at a time.
- Everything is automatic. Admins can pin a level in settings, but auto is the default.

### Hub
- Uses `broadcast<Arc<Frame>>`. It caches SPS, PPS and the latest group of frames starting at a keyframe, so new viewers start from a keyframe at once.
- A client that falls behind skips ahead to the next keyframe. The queue is bounded, so memory can't grow.
- Encoder settings: a keyframe every 1 s, and the sequence headers repeated with every keyframe.

### Input fault detection and recovery (stability core)
- **Signals watched:**
  - frame-arrival watchdog: no access unit for 700 ms means *Unstable*, 3 s means *Lost*
  - the gst process exiting or stalling
  - `v4l2-ctl --query-dv-timings` polled every 1 s while not locked
  - timing changes
  - capture link errors, which feed the 30→25 fps fallback
- **While unstable or lost:** clients get `Status{input:Lost}`, keep showing the last frame with a "Buffering / no signal" overlay, and audio pauses. An event is logged as a warning, and as an error if it lasts more than 60 s.
- **Recovery ladder, with backoff:**
  1. Re-query the timings and restart the pipeline.
  2. Re-apply the EDID, which forces the source to re-handshake (a hotplug-style rescan).
  3. Reload the `tc358743` and `unicam` kernel modules through `tapkvm-netd`.
  4. Keep cycling 1–3 with a 30 s cap, and raise an error event in the GUI.
- On recovery, the server sends a `Config` message and a keyframe. Clients resume seamlessly and an info event is logged.

### Audio (D1, D15)
- The I2S audio-capture overlay is enabled by the setup script.
- The tc358743 driver reports whether HDMI is carrying audio and at what rate. If the source has audio, the server starts `alsasrc → opusenc → oggmux`, and the Rust side parses the Ogg stream into Opus packets for the Hub.
- **If the header isn't connected:** capture times out with no clock, so status is `audio:Unavailable` and clients show "No audio". The server re-probes every 5 s, and as soon as the wires are connected and a clock appears, audio starts automatically.
- A/V sync is done with timestamps on a shared clock; clients sync audio to video.
- Pi 5 and Zero 2 W audio settings vary by model and get verified on real hardware.

### Auth, users and devices (SQLite, `rusqlite` bundled)
- **Tables:**
  - `users(id, username, pw_hash argon2id, role admin|viewer, disabled, created)`
  - `devices(id, user_id, name, platform, last_seen, revoked)`
  - `sessions(token_hash, user_id, device_id, kind web|client, expires)`
  - `pairing_codes(code_hash, user_id, expires)`
  - `events(ts, level, source, message, data)`
  - `settings(key, value)`
- **Web login** uses an HttpOnly, Secure, SameSite=Strict cookie plus CSRF tokens. **App login** is `POST /api/login` or `POST /api/pair`, which returns a device token. The WSS stream's first message is `Auth{token}`.
- Logins are rate-limited per IP and per user. Max concurrent clients is configurable (default 6).

### Web admin GUI (embedded, D14)
- **Dashboard:** input state, timings, fps, current quality level, viewers, throughput, CPU, temperature, `get_throttled`, Wi-Fi signal.
- **Live preview:** WebCodecs H.264 + Opus over the same WSS.
- **Clients/Devices:** list, kick, revoke, rename. "Add client" creates a viewer user with a generated password, *or* a pairing code shown with a QR code.
- **Users:** create, disable, reset passwords, change the admin password.
- **Logs:** live tail over Server-Sent Events, filter by warn/error/info, search, export. Retention is 7 days or 20k rows, with batched writes to limit SD-card wear.
- **Settings:** Wi-Fi (scan, connect, forget), hotspot SSID and password, quality (auto or pinned level, uplink budget), audio on/off, ports.
- **System:** restart the service, reboot.

### Wi-Fi and hotspot (`tapkvm-netd`, root)
- **Watchdog:** if Wi-Fi isn't connected for **120 s**, it starts the hotspot (`nmcli` hotspot mode, 10.42.0.1).
  - A captive-portal DNS redirect (NetworkManager's dnsmasq) makes phones open the setup page automatically.
- **Setup page** (HTTP on the hotspot only): shows networks from a scan cached before the hotspot started. Pick one, enter the password, then connect and verify. On failure it goes back to the hotspot and shows the error.
  - The Zero W has one radio, so "Rescan" drops the hotspot for about 5 s. The page warns about this.
- **While in hotspot mode:** if nobody is connected to the hotspot, it retries known Wi-Fi networks every 5 min.
- **Normal operation:** if Wi-Fi drops, NetworkManager reconnects automatically. The watchdog adds stronger steps: reconnect, toggle the interface, and after 120 s fall back to the hotspot. Power saving is disabled on `wlan0`, which matters for stability on the Zero W.
- Each step is logged as an event.

## Client (`tapkvm-client`)
- **GUI:** eframe/egui. Screens: servers found automatically on the network (mDNS) plus manual address entry → login *or* pairing code → video view with a stats overlay (fps, bitrate, latency, resolution, audio state), fullscreen, and a "Buffering / No signal / No audio" overlay that keeps the last frame on screen.
- **Decode:** `openh264` (bundled) → egui texture. Audio uses `audiopus` (bundled libopus) → `cpal`, with a small jitter buffer synced to video.
- **Pi Zero W and Pi 3:** `--backend gst`, a subprocess that decodes in hardware (`v4l2h264dec`) and outputs to the screen (`kmssink`) and ALSA, configured through CLI flags or a config file.
- **`--cli --record out.mkv`:** a headless mode for recording and testing.
- Pins the server certificate on first connect (TOFU), and auto-reconnects with backoff.

## Workspace layout
```
~/projects/tapkvm/
  Cargo.toml                 # workspace
  crates/tapkvm-proto/          # frame header, JSON control/API types, protocol version
  crates/tapkvm-server/src/     # main (clap: serve|netd|init|user|device), config, db, auth, api, web (embedded assets),
                             # input (supervisor + recovery), pipeline (gst templates per platform), annexb, ogg,
                             # hub, quality, audio, netctl (socket client), sysinfo, mdns, tls
  crates/tapkvm-server/web/     # index.html, app.js, preview.js (WebCodecs), app.css
  crates/tapkvm-client/src/     # main, net, decode, audio, discover, ui, gst_backend
  scripts/setup-pi.sh        # root installer (HOTSPOT_PASSWORD from the environment; random per device without one, D141)
  scripts/build-all.sh       # Docker (rust image + rustup + zig + cargo-zigbuild) → dist/prod/bin/<platform>/
  deploy/  tapkvm-server.service, tapkvm-netd.service, edid-1080p30.txt, config.example.toml, nm-dnsmasq-captive.conf
  docs/    PLAN.md, DECISIONS.md, PROTOCOL.md, ARCHITECTURE.md, SETUP.md, OPERATIONS.md (logs/recovery), BUILD.md
  README.md
  .github/workflows/ci.yml   # checks, every build (Linux, Pi, Windows, macOS universal), packages, distribution tests, coverage
```

## Build targets
| Target | Devices |
|---|---|
| `arm-unknown-linux-musleabihf` | Pi Zero W gen 1 (ARMv6), static binary |
| `armv7-unknown-linux-musleabihf` | Zero 2 W, Pi 3 and Pi 4 on a 32-bit OS |
| `aarch64-unknown-linux-musl` | Pi 3, Pi 4 and Pi 5 on a 64-bit OS, ARM Linux PCs |
| `x86_64-unknown-linux-musl` (server), `-gnu` (client) | Linux PCs |
| `x86_64-pc-windows-gnu` locally, `{x86_64,aarch64}-pc-windows-msvc` in CI (later: `aarch64-pc-windows-gnullvm` locally too) | Windows |
| `aarch64-apple-darwin` + `x86_64-apple-darwin` → `lipo` universal binary | Apple Silicon and Intel Macs (CI only) |

All dependencies were chosen to avoid OpenSSL: rustls/rcgen, bundled SQLite, bundled openh264 and libopus, mdns-sd.

On PCs and Macs the server uses the `test` backend, or a USB capture card (`v4l2src`, `avfvideosrc`, `mfvideosrc`), with an encoder picked per platform: `v4l2h264enc` on Pi ≤4; `x264enc` on Pi 5 and PCs; `vtenc_h264` on macOS.

## `scripts/setup-pi.sh` (must run as root; safe to re-run; documented inline)
1. Refuse to run unless root. Detect the Pi model and OS architecture, and pick the binary from `dist/prod/bin/<platform>/` (or the release).
2. Install packages: GStreamer tools and base/good/bad plugins, `gstreamer1.0-alsa`, `v4l-utils`, `alsa-utils`, `network-manager`, `avahi-daemon`, `qrencode` (optional).
3. Edit `config.txt` (backed up, and only adding missing lines): `dtoverlay=tc358743`, the TC358743 audio overlay, `gpu_mem=128` and more CMA memory. Model-specific variations are handled (for example, the Pi 5 camera port).
4. Create the `tapkvm` user (groups: `video`, `audio`), `/etc/tapkvm`, `/var/lib/tapkvm`. Install the EDID file, config, and both systemd units. Allow the server to bind ports 80 and 443 without root (systemd capability). Disable Wi-Fi power saving.
5. Run `tapkvm-server init`: create the DB, generate the TLS cert, and create the admin user with a **random password → `/root/tapkvm-admin-credentials.txt` (0600)**. Also write the hotspot password from the script variable.
6. Enable the services and print the address (`https://tapkvm.local`), the certificate fingerprint and where the credentials file is.
7. Optionally enable a read-only root filesystem (asks, default no). Ask before rebooting.

## Implementation order
0. Create the project directory and write `docs/PLAN.md` and `docs/DECISIONS.md`.
1. Workspace, `tapkvm-proto`, the Annex-B and Ogg parsers, and the quality controller, as pure logic with unit tests.
2. Server core: config, DB/auth/CLI, hub, pipeline and input supervisor (`test` backend plus fault injection), API/WSS/TLS, mDNS.
3. Web GUI (dashboard, preview, clients/pairing, users, logs, settings).
4. Audio path (server and client), with Unavailable/hot-detect handling.
5. `tapkvm-netd`: Wi-Fi watchdog, hotspot, captive portal, setup page.
6. Client: networking, decode, audio, UI, gst backend, CLI/record mode.
7. `setup-pi.sh`, the deploy files, `build-all.sh`, CI, and all the docs.

## Verification
- **`cargo test`:** parsers, GOP cache and lag-skip behavior, quality ladder transitions (join/leave, hysteresis, recovery), input state machine with simulated stalls and timing changes, auth (argon2, token expiry, rate limits, pairing), and protocol round-trips.
- **Local end-to-end on this PC** (server with `--backend test` and fault injection, in builds with the `dev-tools` feature only: `--simulate-input-drop`, `--simulate-uplink-kbps N`):
  - GUI client plus 4× `--cli` clients plus the browser preview all play the stream;
  - with a throttled uplink, the server steps down to 720p, then steps back up after clients leave;
  - a simulated input drop makes clients hold the last frame with the overlay and an event is logged; on recovery they resume from a keyframe;
  - audio Unavailable → available switches automatically (test audio source toggled);
  - a wrong password, a revoked device and an expired pairing code are all rejected;
  - the logs page shows warn/error events.
- **Builds:** `scripts/build-all.sh` builds all Linux and Windows-GNU targets, and `file` shows ARMv6 for the Zero W build. CI builds macOS and Windows-MSVC.
- **On the Pi Zero W** (before the C790 arrives): run `setup-pi.sh`, test hotspot onboarding from a phone, Wi-Fi drop and reconnect (turning the router off and on), and the `test` backend through `v4l2h264enc`.
- **With the C790:** 1080p30 or 1080p25 fallback, cable unplug/replug recovery, source resolution changes, audio with and without the header, `get_throttled` = `0x0`, and latency measurement.


---

## Status (2026-12-01, kept as history)

*This table is the state when the plan was first completed. Current state: `docs/HANDOVER.md`; what's next: `docs/ROADMAP.md`.*

| Item | State | Where |
|---|---|---|
| Protocol crate | ✅ done, tested | `crates/tapkvm-proto` |
| Server: capture supervisor, recovery ladder, quality ladder, hub, WSS | ✅ done, tested (test backend); Pi hardware pending | `crates/tapkvm-server` |
| Auth: argon2, RAM sessions, TOTP, elevation, pairing, CSRF, rate limits | ✅ done, tested | `auth.rs`, `totp.rs`, `api.rs` |
| RAM DB + verified flush + audit chain + data lock | ✅ done, tested | `db.rs` |
| Root helper: Wi-Fi/hotspot, SSH, users, files, backup, diagnostics, update | ✅ done; admin ops e2e-tested in Docker; Wi-Fi/hotspot/update need a Pi | `netd.rs`, `netd_admin.rs` |
| Admin CLI | ✅ done, tested | `cli.rs`, `control.rs` |
| Web GUI (Tailwind 4) incl. live preview | ✅ done, browser-checked | `crates/tapkvm-server/web` |
| Desktop GUI client | ✅ builds; end-to-end stream verified headless; window not yet visually checked | `crates/tapkvm-client/src/gui.rs` |
| Headless client (gst/record) | ✅ done, e2e-tested | `headless.rs` |
| Setup script, systemd, SD-wear tuning | ✅ written, shell-checked; **run on a Pi pending** | `scripts/setup-pi.sh`, `deploy/` |
| Docker images + compose (server, clients, test) | ✅ done; e2e suite 76/76 passing | `docker/` |
| Cross builds, CI, vendoring | ✅ ARMv6 (Pi Zero W) static build verified (runs under ARMv6 emulation); other targets + CI to run | `scripts/build-all.sh`, `.github/workflows/ci.yml` |
| Documentation | ✅ | `README.md`, `docs/` |
| Dev environment + handover system (D38) | ✅ bootstrap verified on fresh Ubuntu 24.04 + Fedora 43 | `scripts/bootstrap.*`, `AGENTS.md`, `docs/DEV.md`, `docs/HANDOVER.md` |
| Test suite | ✅ 94 tests incl. API / WebSocket / supervisor integration; 5 bugs found and fixed | `crates/tapkvm-server/src/tests/` |
| iOS / Android apps | ⏳ not started (protocol documented) | `docs/PROTOCOL.md` |
