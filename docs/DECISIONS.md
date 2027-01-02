# TapKVM — Design decisions

Every non-trivial choice is recorded here with the question, **all** options that
were considered, and the selected answer.

- **Selected by: user**: you chose it explicitly.
- **Selected by: default**: chosen during planning; open to change. Tell the agent
  "change D7 to …" and it will be updated here and in the code.

Status legend: ✅ selected · ◻️ not selected

---

## D1 — Audio in v1?
The C790 delivers HDMI audio over I2S wires to the Pi GPIO header. A gen-1 Pi Zero W
ships without a header soldered.

| | Option | Notes |
|---|---|---|
| ◻️ | Phase 2 | Video first, add audio later |
| ✅ | **v1, hot-plugged** | Audio works whenever the I2S wires are connected. Without them, clients show "No audio". When you attach them, audio starts by itself without a restart. Must work on every Pi from the Zero W gen 1 upward. |

**Selected by: user.**

## D2 — Live preview in the admin web GUI?
| | Option | Notes |
|---|---|---|
| ✅ | **Yes, WebCodecs** | The browser decodes the same H.264 + Opus stream over the same WSS. No extra load on the Pi. |
| ◻️ | No preview | Admin pages only |

**Selected by: user.**

## D3 — 1080p frame rate (2-lane CSI limit on Zero/Pi 3)
| | Option | Notes |
|---|---|---|
| ✅ | **Auto: 1080p30, fall back to 1080p25** | The EDID advertises 1080p30 and 720p60. If the capture link drops frames or errors, it settles on 25 fps and logs it. |
| ◻️ | Fixed 1080p25 / 720p50 | Most conservative |

**Selected by: user.** Hard caps: **1080p at 30 fps max, 720p at 60 fps max.**

## D4 — Transport security
| | Option | Notes |
|---|---|---|
| ✅ | **HTTPS/WSS with a self-signed cert** | Generated on first run. Browsers warn once; apps pin the fingerprint (TOFU). |
| ◻️ | Plain HTTP | Passwords and video unencrypted on Wi-Fi |

**Selected by: user.**

## D5 — How the server drives capture/encode
| | Option | Notes |
|---|---|---|
| ✅ | **`gst-launch-1.0` subprocess** | The server stays pure Rust and builds as a static musl binary for ARMv6. The pipeline is a text template per platform. |
| ◻️ | Link GStreamer (gstreamer-rs) | Needs a Raspbian sysroot to cross-compile for ARMv6, which is painful |
| ◻️ | Raw V4L2 + encoder ioctls in Rust | Most control, most code, highest risk |

**Selected by: default.**

## D6 — Stream protocol
| | Option | Notes |
|---|---|---|
| ✅ | **Custom binary frames over WSS** | One port, one auth system, low latency. Trivial for WebCodecs, iOS (URLSession) and Android (OkHttp). Spec in `PROTOCOL.md`. |
| ◻️ | RTSP | Works in VLC, but auth is weaker and it needs a second port (later added as an optional, separate endpoint for Home Assistant: D43) |
| ◻️ | WebRTC | Best NAT handling, but heavy for a Zero W and complex |

**Selected by: default.**

## D7 — How quality changes are applied
| | Option | Notes |
|---|---|---|
| ✅ | **Restart the encoder pipeline with new parameters** | About 0.5–1 s gap; clients hold the last frame. Hysteresis keeps switches rare. |
| ◻️ | Change encoder controls live | Not possible through a gst-launch subprocess (see D5) |

**Selected by: default.**

## D8 — Behavior when HDMI input is unstable or lost
| | Option | Notes |
|---|---|---|
| ✅ | **Clients hold the last frame with a "Buffering / No signal" overlay; audio pauses; event logged** | No encoder work while the input is bad |
| ◻️ | Server re-encodes a frozen frame | Burns encoder and Wi-Fi for nothing |

**Selected by: default** (implements the request to repeat the previous frame until new frames arrive).

## D9 — Wi-Fi management stack
| | Option | Notes |
|---|---|---|
| ✅ | **NetworkManager (`nmcli`)** | Default on Raspberry Pi OS Bookworm and later. Hotspot mode and shared-mode dnsmasq are built in. |
| ◻️ | hostapd + dnsmasq + wpa_supplicant | More parts to configure by hand |

**Selected by: default.**

## D10 — Privileges
| | Option | Notes |
|---|---|---|
| ✅ | **Root helper `tapkvm-server netd` + unprivileged `tapkvm-server serve`** | They talk over the Unix socket `/run/tapkvm/netd.sock`. The helper does Wi-Fi changes, kernel-module reloads and reboots. |
| ◻️ | Single daemon running as root | Simpler, but any web bug becomes a root bug |

**Selected by: default.**

## D11 — Setup hotspot
| | Option | Notes |
|---|---|---|
| ✅ | **SSID `TapKVM-Setup-<last 4 hex of MAC>`, WPA2 password `pi-jaCk3r`** (until 1.0.12; since D141 a random password per device, no default) | The password is set by `HOTSPOT_PASSWORD` at the top of `setup-pi.sh` and can be changed later in the web GUI. A captive-portal redirect opens the setup page. Starts if Wi-Fi isn't connected for 2 minutes. |

**Selected by: user** (password, 2-minute rule); SSID format by default.

## D12 — Admin credentials
| | Option | Notes |
|---|---|---|
| ✅ | **A random admin password is generated at setup and written to `/root/tapkvm-admin-credentials.txt` (mode 0600)** | The setup script must run as root. The password can be changed in the GUI. |

**Selected by: user.**

## D13 — Onboarding clients
| | Option | Notes |
|---|---|---|
| ✅ | **Both: admin creates a viewer user (generated password) *and/or* a 6-digit pairing code (valid 10 min, shown with a QR code)** | Pairing is easiest for the future iOS/Android apps |
| ◻️ | Username + password only | |

**Selected by: default.**

## D14 — Web GUI technology
| | Option | Notes |
|---|---|---|
| ✅ | **Vanilla HTML/CSS/JS embedded in the binary, no build step** | Tiny, fast on a Zero W, no Node toolchain |
| ◻️ | WASM SPA (Leptos/Yew) | Heavier, slower builds |

**Selected by: default.**

## D15 — Audio codec and transport
| | Option | Notes |
|---|---|---|
| ✅ | **Opus 48 kHz stereo, 96 kbps.** gst `opusenc ! oggmux` → Rust Ogg parser → the same WSS. Desktop client decodes with bundled libopus; the browser uses the WebCodecs AudioDecoder. | |
| ◻️ | AAC | Licensing, and weaker browser/desktop decoder support |
| ◻️ | Raw PCM | About 1.5 Mbps of wasted Wi-Fi |

**Selected by: default.**

## D16 — Read-only root filesystem (protection against power cuts)
| | Option | Notes |
|---|---|---|
| ✅ | **Optional, off by default** | The setup script offers it. When on, the DB, settings and Wi-Fi changes don't persist across reboots unless a separate writable partition is added. |

**Selected by: default.**

## D17 — Auto-quality ladder (all automatic)
| Level | Mode | Bitrate |
|---|---|---|
| L0 | Native, fitted into 1920×1080: 1080p30 (or 25 per D3), or the source's native 720p60 | 6 Mbps |
| L1 | same resolution | 4 Mbps |
| L2 | Fitted into 1280×720 (60 fps if the source is ≤720p, else ≤30), hardware-scaled | 3 Mbps |
| L3 | 720p30 | 2 Mbps |

- Re-evaluated on **every client join and leave** and every 10 s.
- Steps down after 3 s of sustained lag or going over the uplink budget.
- Steps up one level only after 30 s stable *and* when the projected bitrate × clients fits the budget.
- Admins can pin a level; the default is **auto**.

| | Option | Notes |
|---|---|---|
| ✅ | **Single shared encode, ladder above** | The Zero W's encoder can't run two encodes at once |
| ◻️ | Per-client quality (simulcast) | Needs about 1.5× the encoder capacity; not possible on Zero W / Pi 3 |

**Selected by: default** (from the user's request: re-evaluate when viewers join and leave, fully automatic).

Scaling always **preserves the aspect ratio** (16:10, 5:4 and ultrawide sources aren't squashed), never upscales, and uses even dimensions. A test found and fixed this.

## D18 — TLS crypto provider
| | Option | Notes |
|---|---|---|
| ✅ | **rustls + ring** | Builds for ARMv6 musl with just a C compiler |
| ◻️ | rustls + aws-lc-rs | Needs cmake/clang per target; ARMv6 support is shaky |
| ◻️ | OpenSSL | Must cross-build OpenSSL for every target |

**Selected by: default.**

---

# Scope update — 2026-12-01

## D19 — Target OS on the Pi
| | Option | Notes |
|---|---|---|
| ✅ | **Raspberry Pi OS Lite (headless "server" image); `setup-pi.sh` installs everything** | GStreamer, v4l-utils, NetworkManager (migrated from dhcpcd on older images), iw, avahi, openssh-server, zram, plus all config. Nothing is assumed to be preinstalled. |

**Selected by: user.** The Pi's only job is running TapKVM.

## D20 — SSH and Linux account management from the admin GUI
| | Option | Notes |
|---|---|---|
| ✅ | **Manage authorized_keys** | List, add (paste or upload .pub), remove and download, for root and any login user |
| ✅ | **Generate keypairs on the Pi** | ed25519; the private key can be downloaded once and is then deleted from the Pi |
| ✅ | **Manage Linux users** | Create and delete login users, set passwords |
| ✅ | **SSH server settings** | Password login and root login on/off; the sshd config is validated (`sshd -t`) before reloading so the current session keeps working |

**Selected by: user.** Implemented in the root helper (`netd`), never in the web process.

## D21 — Minimise SD-card writes (use RAM as much as possible)
| | Option | Notes |
|---|---|---|
| ✅ | **Event log in RAM; only warn/error flushed to SD every 10 min and on shutdown** | Info lines are lost on reboot |
| ◻️ | RAM only | Nothing persisted |
| ◻️ | RAM, flush everything hourly | |

Also, selected by default:
- Web sessions, stream tokens and pairing codes live **in RAM only**. Rebooting signs browsers out; app device tokens persist.
- `devices.last_seen` is updated in RAM and written at most every 10 min.
- journald runs `Storage=volatile`; `/tmp` and `/var/tmp` are tmpfs; filesystems are mounted `noatime`.
- **zram** replaces SD swap. `fake-hwclock` saves only at shutdown (no hourly writes).
- The SQLite DB holds only rarely-changing data (users, devices, settings, warn/error log).

**Selected by: user** (log) **+ default** (rest).

## D22 — Download / upload in the admin GUI
| | Option | Notes |
|---|---|---|
| ✅ | **Backup & restore** | One archive: DB (users, devices, settings), TLS cert/key, config, hotspot settings, NetworkManager Wi-Fi profiles |
| ✅ | **Log export + diagnostics bundle** | Logs, pipeline commands, `dmesg` tail, throttling, versions |
| ✅ | **Server update upload** | Upload a new `tapkvm-server` binary. It is checked by running `--version` (catches a wrong CPU architecture), the old one is kept as `.prev`, and it rolls back automatically if the new one doesn't come up healthy within 60 s. |
| ✅ | **General file manager** | Browse, upload, download, mkdir, rename, delete. Streamed to disk, never buffered in RAM. |

**Selected by: user.**

## D23 — Protection for root-level actions
| | Option | Notes |
|---|---|---|
| ◻️ | Re-enter the password (5 min) | |
| ◻️ | Password + TOTP | |
| ✅ | **Login is enough** | Every root-level action is still written to the log with user and IP (and flushed to SD as a warning-level audit event) |

**Selected by: user.** ⚠️ An admin login is equivalent to root on the Pi. Use a strong admin password, and only expose the GUI on LAN or VPN.

## D24 — File manager scope
| | Option | Notes |
|---|---|---|
| ◻️ | Safe folder set | |
| ✅ | **Whole filesystem (as root, via netd)** | |
| ◻️ | One share folder | |

**Selected by: user.**

## D25 — Web GUI stack (replaces D14's styling approach)
| | Option | Notes |
|---|---|---|
| ✅ | **Tailwind CSS 4 compiled at build time with the standalone CLI → one CSS file embedded in the binary; plain JavaScript (see update below)** | Works fully air-gapped; nothing is fetched from a CDN, ever |
| ◻️ | @tailwindcss/browser runtime | |

**Selected by: user** (Tailwind build-time). The compiled CSS (`web/app.css`) is committed, so `cargo build` needs no network or Node. `scripts/build-css.sh` regenerates it. <!-- history -->

**Update (default, revisable):** Alpine.js was evaluated and **not used**. Its standard build evaluates expressions with `new Function`, which our Content-Security-Policy forbids. Allowing it would need `'unsafe-eval'` on a page that has root powers (D23/D24). The GUI uses plain JavaScript instead: no framework, strict CSP, nothing to break over the years (D35). `scripts/build-css.sh --fetch-alpine` remains if this is ever revisited. <!-- history -->

**Update (2026-12-30):** D225 replaces the parts about plain JavaScript and `web/app.css`. The CSS is still made at build time, and nothing comes from a CDN.

**Build hygiene (default):** Tailwind runs with `source(none)` and explicit `@source` lines, so only the GUI's own files are scanned. With automatic detection, words in Rust code or docs leaked into the CSS and made the build depend on unrelated files.

## D26 — Network model: LAN / VPN / air-gapped
**Selected by: user.** Internet is usually available, but nothing may depend on it:
- No CDNs, telemetry or update checks. All assets are embedded.
- Clients may be offline or reach the Pi only through a router-level VPN (e.g. Tailscale subnet route). mDNS works only on the local LAN, so **clients also take a manual host/IP and remember servers**. Certificate pinning (D4) doesn't depend on hostname or IP.
- The Pi may have no clock source (no RTC, no NTP): TLS validity is set wide (2024–2124), and short-lived codes are tracked in RAM with a monotonic clock.

## D27 — Who uses the browser
**Selected by: user.** The **native Rust clients are the viewer apps**. The browser is for **admins only**: management plus the live preview. Viewer accounts get "use the TapKVM app" if they try the web GUI.

## D28 — Opus decoding in the native desktop client
| | Option | Notes |
|---|---|---|
| ✅ | **`opus-decoder`: pure-Rust Opus decoder** | No `unsafe`, no C/FFI. Passes all 12 RFC 8251 conformance vectors, with packet-loss concealment. Builds for every target without a C toolchain, which is best for D35. |
| ◻️ | Vendored libopus compiled with `cc` | The fallback if the pure-Rust decoder ever misbehaves |
| ◻️ | `audiopus` (autotools/pkg-config) | Fails on Windows and in cross builds |

**Selected by: default** (re-evaluated after the Rust/lib upgrade). In the headless Pi client build (`--no-default-features`), GStreamer decodes audio instead.

---|---|---|
| ✅ | **Vendored libopus compiled with the C compiler (no autotools or cmake)** | Builds for every target, including cross builds with zig |
| ◻️ | `audiopus` (autotools/pkg-config) | Fails on Windows and in cross builds |
| ◻️ | Pure-Rust Opus decoder | Young crates; the fallback if the vendored build gives trouble |

**Selected by: default.** In the headless Pi client build (`--no-default-features`), GStreamer decodes audio instead.

---

# Security & storage update — 2026-12-01 (later)

## D29 — TOTP two-factor for admins
**Selected by: user.**
- Optional per admin. Set it up in the GUI (QR code / secret, then confirm with a code). RFC 6238: SHA-1, 30 s steps, 6 digits, ±1 step tolerance, replay protection (a code can't be reused).
- When enabled, **sign-in requires the TOTP code** (web and apps).
- **Turning it off requires a valid TOTP code** (and an elevated session, D30).
- **Forgot the device?** Reset only from the Pi's shell: `sudo tapkvm-server admin totp-reset <user>` (over SSH). It talks to the running server through a root-only local socket.
- **Lost both the TOTP device and SSH access → locked out by design.** Recovery means re-flashing, or restoring a backup with a known admin.

## D30 — Elevated ("sudo") mode for serious actions
**Selected by: user.**

| Covered actions (all ✅) |
|---|
| SSH keys, keypair generation, Linux users, sshd settings |
| File manager (any upload/delete/rename/mkdir/download) and backup download |
| Restore, server update, reboot, service restart |
| Admin accounts: create/delete admins, role changes, other users' password resets, turning TOTP off |

- A fresh TOTP code grants a **20-minute elevated session**.
- **Admins without TOTP re-enter their password instead** (the GUI nudges them to set up TOTP).
- This supersedes D23 for the actions listed. Everything else still only needs the login.

## D31 — Whole database in RAM, verified flushes to SD
**Selected by: user** (cadence: smart).
- SQLite runs **in memory**. At start it is loaded from `/var/lib/tapkvm/tapkvm.db` after checking its SHA-256 sidecar (`tapkvm.db.sha256`) and SQLite's `quick_check`. If that fails it uses the previous generation (`tapkvm.db.prev`), and otherwise starts fresh, keeping the bad files as `*.corrupt-<time>` and logging an error.
- **Flush steps:**
  1. Serialise the RAM DB under the DB lock. New writes wait in RAM for these few milliseconds, so the snapshot is consistent.
  2. Hash the snapshot.
  3. Write `tapkvm.db.tmp` and fsync it.
  4. **Read it back and verify the hash.**
  5. Rotate `tapkvm.db → tapkvm.db.prev`, rename the temp file into place and write the sidecar atomically.
  6. Fsync the directory.
- **Cadence:**
  - 10 s after any security-relevant change (users, devices, tokens, TOTP, settings, audit);
  - every 10 min for logs;
  - at shutdown;
  - skipped if nothing changed.
- A power cut loses at most ~10 s of account changes or ~10 min of log lines.
- Supersedes the log part of D21. Web sessions, elevation and pairing codes stay RAM-only.

## D32 — Logs: complete, retained 90 days
**Selected by: user.**
- **All levels** (info, warn, error) are stored and shown in the GUI in full, and **downloads contain the full log**.
- Operational logs are kept 90 days, capped at 100,000 events (about 20 MB of RAM).
- The audit trail (D33) is kept 1 year.

## D33 — SOC 2 Type II-style controls (not certified)
**Selected by: user.**
- **Audit trail:** every security-relevant action records time, actor, source IP, action, target and result in a **hash-chained** table (each row includes the previous row's SHA-256). The chain is verified at startup and on demand in the GUI, and included in exports. Pruning past 1 year keeps an anchor hash so the remaining chain stays verifiable.
- **Access control:** admin vs viewer roles, plus TOTP (D29) and elevation (D30).
- **Sessions:** web sessions expire after 12 h, with a **30-minute idle timeout**. Rate-limited logins; failed logins are audited.
- **Change management:** server updates, restores, config and settings changes are audited with versions.
- **Integrity:** DB flushes are hash-verified (D31); backups include the audit chain.

## D34 — Admin CLI on the Pi
**Selected by: default.**
- `sudo tapkvm-server admin …` (totp-reset, passwd, user/device management, flush, audit-verify) talks to the running server over `/run/tapkvm-server/control.sock`, which accepts **only uid 0** (checked via SO_PEERCRED).
- If the server is stopped, the CLI loads, edits and flushes the on-disk DB with the same verification.

---

# Engineering policy — 2026-12-01

## D35 — Long-term buildability (must still compile in 20 years)
**Selected by: user** (latest stable Rust and libs; must keep building) **+ default** (mechanism).
- **Latest stable at creation:** Rust **1.100.1**, **edition 2024**, latest stable crate versions (no pre-releases).
- **Toolchain pinned** in `rust-toolchain.toml` (exact release). Rust's stability promise means newer compilers also keep building edition-2024 code, and rustup can always install the pinned one.
- **`Cargo.lock` committed**, so exact dependency versions are reproducible.
- **Vendored sources:** `scripts/vendor.sh` runs `cargo vendor` into `vendor/`, and `.cargo/config.toml` can point Cargo there. Builds then need neither crates.io nor the internet. Keep a vendored archive with each release.
- **Pinned build image:** `docker/dev.Dockerfile` (`rust:1.100.1-bookworm`). Saving it with `docker save` gives a fully offline build environment.
- **Web assets have no npm/node dependency at runtime or build time.** The Tailwind CSS 4 standalone CLI is downloaded once into `tools/` (checksum pinned in `tools/tailwind.sha256`), and the compiled CSS is committed. No JS framework (D25).
- **Few, mainstream, pure-Rust dependencies.** C code only where unavoidable (SQLite, openh264, libopus), and all of it vendored/bundled. No OpenSSL.

## D36 — Docker for everything (development, tests, demos)
**Selected by: user.** Separate compose files:

| File | What runs |
|---|---|
| `docker/compose.server.yml` | `tapkvm-server serve` (test-pattern backend) + `tapkvm-server netd` (root helper, `manage_wifi=false`) sharing the netd socket |
| `docker/compose.client-cli.yml` | Headless native client(s): record/stats against a server |
| `docker/compose.client-gui.yml` | Desktop GUI client in a container (X11/Wayland socket passthrough) |
| `docker/compose.test.yml` | Full end-to-end test run: server + netd + N clients + API/CLI test script; exits non-zero on failure |

Real Pi hardware (C790, Wi-Fi hotspot, NetworkManager) can't be containerised and is tested on the device (docs/TESTING.md).

## D37 — Documentation is part of "done"
**Selected by: user** (everything documented; it matters).
- Every module has a header comment explaining what it does and why.
- Every decision is in this file.
- User-facing docs: `README.md`, `docs/SETUP.md` (Pi install), `docs/OPERATIONS.md` (daily use, recovery, CLI), `docs/SECURITY.md` (TOTP, elevation, audit, threat model), `docs/PROTOCOL.md` (for app writers), `docs/ARCHITECTURE.md`, `docs/BUILD.md` (toolchain, cross builds, vendoring, Docker), `docs/TESTING.md`.
- A change isn't finished until the docs it touches are updated.

## D38 — Developer environment and handover system
**Selected by: user** (a dev environment set up on the machine, scripts, docs for humans and agents, everything logged, a changelog, easy takeover) **+ default** (mechanism).

| Piece | Choice |
|---|---|
| Machine setup | Native, re-runnable `scripts/bootstrap.sh` (apt/dnf/pacman/zypper/brew) and `scripts/bootstrap.ps1` (winget + MSVC). Rust is installed **project-locally** (`.rust/`). Asks before `sudo`; `--yes` for unattended runs. |
| Alternatives considered | ◻️ Nix flake (reproducible but a steep learning curve); ◻️ devcontainer-only (hides the host, poor for GUI and hardware work). The Docker dev image remains as an option (`scripts/dev.sh`). |
| One gate | `scripts/check.sh` (fmt, clippy `-D warnings`, tests, shell syntax, CSS freshness; `--e2e`). Same in CI and hooks. |
| Logging | Every script writes `logs/<script>-<host|time>.log` (git-ignored); `scripts/doctor.sh` writes an environment report. |
| Project memory | `CHANGELOG.md` (Keep a Changelog), `docs/devlog/YYYY-MM-DD.md` (sessions), `docs/DECISIONS.md` (why), `docs/HANDOVER.md` (state + priorities). |
| Agent docs | `AGENTS.md`: one compact, context-optimised entry point (map, commands, rules, gotchas, links instead of copies). |
| Agent permissions | **Not pre-configured.** The owner decides; a suggested allowlist is in docs/DEV.md §5. |

---

## D39 — Feature-gap round (G1–G18, built 2026-12-02)
**Selected by: user** (build all of it with tests, after the gap review in HANDOVER.md) **+ default** (each mechanism below). iOS/Android (G17) stays out of scope (user, D27/plan). *Later:* Android is in scope from D157; iOS still is not.

| Gap | Options considered | Selected |
|---|---|---|
| G1 hang detection | ◻️ `Restart=always` only (misses hangs) · ◻️ external watchdog script · ✅ **`Type=notify` + `WatchdogSec=60`**, ping only after a lock + DB health probe (netd: executor liveness, since Wi-Fi work can hold locks for long) | ✅ |
| G2 clock | ◻️ compare with HTTP `Date` headers (needs internet) · ◻️ RTC hat · ✅ **kernel NTP flag (`adjtimex`) + "earlier than 2026" sanity**; warn on dashboard, in TOTP errors and the log; setup enables `systemd-timesyncd` unless chrony/ntp run | ✅ |
| G3 TOTP recovery | ◻️ none (SSH reset only) · ◻️ e-mail reset (needs mail, weaker) · ✅ **10 one-time recovery codes** (~49 bits, hashed), accepted wherever a TOTP code is; new set needs elevation; deleted with TOTP | ✅ |
| G4 sessions | ✅ list web sessions (IP, browser, idle) + app sign-ins; sign out one (another user's needs elevation) or "everywhere else". IDs are 16-hex prefixes of the token hash, never tokens | ✅ |
| G5 client controls | ✅ volume/mute (persisted), stats overlay (S), PNG snapshot (P) with a dependency-free encoder | ✅ |
| G6 no-picture diagnosis | ◻️ read HDCP status from the driver (tc358743 exposes none) · ✅ **heuristic**: signal locked but ≥ 2 consecutive "no frames" failures ⇒ "probably HDCP"; unsupported-mode and no-signal texts; sent as optional `Status.hint` (no protocol bump) | ✅ |
| G7 A/V sync | ◻️ keep "play on arrival" · ✅ **audio slaved to the shown video pts**, dead band +40/−80 ms, max 250 ms silence per correction, reset on discontinuity | ✅ |
| G8 alerts | ◻️ add an HTTP/SMTP client stack to the server (size, TLS roots) · ✅ **`curl` subprocess** (HTTPS, proxies, SMTP(S)); secrets in a 0600 RAM config file, never argv; errors + hotspot/power/clock warnings; batch 10 s, same message ≤ 1/30 min, ≤ 20 batches/h, retried while offline | ✅ |
| G9 scheduled backups | ✅ daily/weekly via netd into a directory (USB recommended), atomic `.part` + fsync + rename, keep newest N; reminder after 30 days without any backup | ✅ |
| G10 own certificate | ✅ upload chain + key (validated, key must match), self-signed pair kept for one-click revert, restart to apply. Clients still **pin** (they must trust again): a CA-validation mode in clients is a possible later step | ✅ |
| G11 packaging | see the tooling entry in CHANGELOG/BUILD.md (.deb for server and headless client, macOS .app/.dmg script, Windows zip + install.ps1) | ✅ |
| G12 client updates | ◻️ signed releases + key management · ✅ **server hosts builds** in `<data_dir>/clients/<platform>/`; client downloads only over its **pinned** TLS connection with its device token, verifies size + SHA-256 from the same server, swaps atomically, keeps `.old`. GUI only notifies | ✅ |
| G13 recording | ◻️ raw `.h264` + `.ogg` (no sync) · ◻️ MPEG-TS · ✅ **Matroska writer** (copy, no re-encode, server timestamps); a folder on an SD card, eMMC or unknown system disk asks first (D142 accepted risk; it used to be refused), RAM folder capped at 100 MB unless a larger cap is accepted; snapshots are made by the viewer (browser canvas, client P key), not by the Pi | ✅ |
| G14 metrics | ✅ Prometheus text at `/metrics`; scrape token (hash stored) or admin session | ✅ |
| G15 supply chain | `cargo deny` (licenses, advisories, sources) in check/CI; CycloneDX SBOM from Cargo.lock | ✅ |
| G16 fuzzing | deterministic robustness tests on stable + optional `cargo fuzz` targets (nightly) | ✅ |
| G18 syslog | ◻️ TCP/TLS syslog · ✅ **RFC 5424 over UDP** (fire-and-forget, never blocks; the RAM log keeps everything) | ✅ |

---

## D40 — Automatic clock correction and time skew
**Selected by: user** (fix the clock automatically, including time skew) **+ default** (mechanism).

The Pi has no battery-backed clock. TOTP, certificates, audit times and log retention need the right time. NTP is sometimes blocked (UDP 123), and some sites are LAN/VPN-only.

| Question | Options | Selected |
|---|---|---|
| Who may set the clock? | ◻️ the web process (needs CAP_SYS_TIME) · ✅ **netd (root)**, on request, refused while the kernel reports NTP sync | ✅ |
| When to sync (owner: at boot and hourly) | ◻️ leave it to timesyncd's own polling · ✅ **forced sync at boot and hourly** (and *Sync now*): refresh servers, restart timesyncd, wait ≤ 20 s for kernel sync, log it; HTTPS time right away if NTP fails | ✅ |
| Internet or local NTP first? (owner: internet servers preferred, local routers and the network when they fail, and a re-check from the internet once it is back) | ◻️ local first (earlier default) · ✅ **internet first**, then a 15 s local-only attempt (DHCP-announced servers, router); after a local sync, re-sync from the internet within 10 min once it's reachable | ✅ |
| NTP on LAN-only / VPN sites | ◻️ public pool only · ✅ **DHCP-announced NTP servers + admin's servers + pool + router**, written to a timesyncd drop-in only when the list changes | ✅ |
| NTP blocked but HTTPS works | ◻️ none · ◻️ `htpdate` package · ✅ **built-in HTTPS `Date`** from several sources via `curl`; applied only if ≥ 2 agree within 3 s (or the single configured one); with an implausible clock (TLS can't verify) unverified sources must agree **and** may only move the clock forward; corrections < 2 s left to NTP | ✅ |
| Power cut without a clean shutdown | ◻️ hourly fake-hwclock writes (SD wear) · ✅ **last trusted time in the RAM DB**, saved with the normal periodic flush; at start the clock is moved forward to it (never backwards) | ✅ |
| No network time at all | ◻️ admin types the time · ✅ **the admin's browser clock**: sent at web sign-in and used while the server clock is untrusted; button "Set clock from this browser" (elevated) | ✅ |
| TOTP rejected because of skew | ◻️ widen the TOTP window permanently (weaker) · ◻️ per-user drift learning (RFC 6238 §6) · ✅ **while the clock is untrusted**, after a correct password, check the code at the **browser's** time (±1 step, replay-protected), then correct the clock. Only admins' web sign-ins; apps never send time | ✅ |
| Which NTP client gets the list (item 12: works on any distribution) | ◻️ always timesyncd · ✅ **the one that runs**: chrony (`/etc/chrony/sources.d/tapkvm.sources`, `chronyc reload sources`) or systemd-timesyncd (drop-in); ntpd/ntpsec or none: a note on Settings → Time, HTTPS time still works. Each server once (case-insensitive, IPv6 brackets ignored); saved lists with repeats are cleaned once and audited | ✅ |
| Trust after a correction | ✅ HTTPS/browser corrections count as "trusted" for 6 h (NTP may stay unreachable); the floor never does | ✅ |

**Bounds (added after review):** automatic browser corrections are forward-only, never below the last trusted time, ≤ ~1 year without TOTP proof, skipped when a TOTP code proves the server clock; unverified-TLS HTTPS time ≤ 5 years forward and not "trusted"; age-based pruning pauses while the clock is untrusted; backward moves clamp stored TOTP steps; a "last backup" in the future makes a backup due.

Every correction is logged, audited (`clock.set`, actor `system` or the admin) and shown on the dashboard. Settings: Settings → Time.

---

## D41 — Self-signed certificates in the apps: warn, then Accept / Reject
**Selected by: user** (apps work with a self-signed certificate, showing a warning to accept or reject).

| Situation | Options | Selected |
|---|---|---|
| First contact | ◻️ CA validation (impossible with self-signed boxes) · ✅ **warning with fingerprint + Accept / Reject**, then pin (D4) | ✅ |
| Certificate changed later | ◻️ refuse until the server is removed and re-added (previous behaviour) · ◻️ accept silently (defeats pinning) · ✅ **stop the stream, show old + new fingerprints with Accept (re-pin, reconnect) / Reject** | ✅ |
| Terminal / scripts | ✅ `play` asks `[a]ccept / [r]eject` on a TTY; without a TTY it refuses and points to `tapkvm-client trust <server>`; `--fingerprint` accepts only an exact match; `--yes` for tests | ✅ |

The device token is kept when a new certificate is accepted; if the server was reinstalled the token is unknown there and the app asks to sign in again.

---

## D42 — HDMI receiver control on media-controller kernels
**Selected by: agent** (hardware bring-up on Raspberry Pi OS Trixie; the owner left the changes to the agent).

Older Pi kernels expose the TC358743 through `/dev/video0` alone (EDID, DV timings and controls on the capture node). Media-controller ("MC-centric") kernels (the Pi 5's rp1-cfe always, newer Unicam kernels possibly) reject those calls on the video node: they go to the bridge's `/dev/v4l-subdevN`, and pad formats are set with `media-ctl`.

| Question | Options | Selected |
|---|---|---|
| Which node | ◻️ always `/dev/video0` (breaks on MC kernels) · ◻️ new config key the user must set · ✅ **detect**: the node's own Device Caps contain `I/O MC` and a `tc358743*` subdev exists → use the subdev; otherwise `/dev/video0` | ✅ |
| Pad formats on MC kernels | ◻️ require a hand-written `media-ctl` script · ✅ **best effort after each timing lock**: `UYVY8_1X16/WxH` on the bridge pad 0 and the receiver subdev (`unicam`/`csi2`) pad 0; failures are logged, not fatal | ✅ |
| Pixel format | ✅ **UYVY** (unchanged). Also avoids the kernel 6.12.53+ RGB888→BGR change reported for rp1-cfe | ✅ |

Detection is cached and forgotten after a driver reload (subdev numbers can change). `scripts/pi-check.sh` reports which mode the Pi is in and shows the media graph. The MC path is unit-tested on recorded `v4l2-ctl` output and a fake sysfs tree, not yet on hardware.

---

## D43 — Home Assistant: RTSP camera + MQTT status card
**Selected by: user** (server and client work with Home Assistant; one shared login; yes to the status card). Details chosen by the agent.

| Question | Options | Selected |
|---|---|---|
| Picture in Home Assistant | ◻️ custom HA integration (Python, HACS) speaking our WSS protocol · ◻️ JPEG snapshots only · ◻️ WebRTC (heavy for a Zero W) · ✅ **RTSP endpoint** repackaging the existing H.264 + Opus (Generic Camera / go2rtc, also VLC) | ✅ |
| Who may read it | ◻️ TapKVM user accounts · ◻️ one built-in account seeded at install · ✅ **Home Assistant logins**: stream-only credentials an elevated admin creates, not TapKVM users (no web/API), revocable; none exist after install | ✅ |
| How many | ✅ **one shared login** by default (owner's choice); more can be created, e.g. one per phone/VLC | ✅ |
| RTSP auth | ◻️ Basic (password in clear on the LAN) · ✅ **Digest MD5** (only HA1 stored; stateless 5-min nonces; per-IP rate limit) · ◻️ RTSPS (go2rtc/ffmpeg support it poorly with self-signed certificates) | ✅ |
| RTP transport | ✅ **TCP interleaved** (one port, no loss; recommended) **and UDP unicast** (added so phone players that try UDP first (VLC, ExoPlayer-based apps) work with default settings; packets only to the RTSP peer, never a `destination=`) · ◻️ multicast | ✅ |
| Phones | ✅ any RTSP player (VLC for iOS/Android recommended) or the Home Assistant app; the admin GUI shows a **QR code** with the full address (login included) when a login is created | ✅ |
| Exposure | ✅ **off by default**, port 8554, home network/VPN addresses only unless explicitly allowed, max 4 connections, each counts as a viewer | ✅ |
| Status card | ◻️ REST sensors polling our API (needs an TapKVM admin token in HA) · ✅ **MQTT discovery** (standard, push, no TapKVM credentials in HA) | ✅ |
| MQTT client | ◻️ full crate (bigger binary) · ✅ **minimal MQTT 3.1.1 client** in `mqtt.rs` (QoS 0, last will), tested against real Mosquitto | ✅ |
| Control from HA | ✅ **opt-in** "Allow control": recording switch + HDMI-rescan button; commands audited as `homeassistant`, refused ones too | ✅ |

**Limits:** Home Assistant shows every camera to every HA account (no per-camera permissions), and TapKVM sees one HA connection, not which person watches. RTSP and MQTT are unencrypted on the LAN (the RTSP password itself is not sent). Supersedes the "RTSP: rejected" note in D6 for this optional, separate endpoint; native apps keep using WSS.

---

## D44 — Remote keyboard/mouse for the HDMI source (KVM)
**Selected by: user** (emulate the mouse and keyboard like a KVM; use the Zero's USB data port; stick to the Zero W; no Ethernet link to the DVR). Details chosen by the agent.

| Question | Options | Selected |
|---|---|---|
| How to control the source | ◻️ the DVR's own web UI / network protocol (proprietary, vendor-specific) · ◻️ CH9329 UART→USB HID module (works on any Pi, extra part) · ✅ **the Pi Zero's own USB data port as a USB gadget** (keyboard + mouse), plugged into the source's USB port | ✅ |
| Boards | ✅ **Pi Zero / Zero W / Zero 2 W only** (the only Pis with a device-mode USB port). Other models: feature shows "not available" | ✅ |
| Gadget setup | ✅ configfs/libcomposite by the root helper (tapkvm-netd), `dtoverlay=dwc2,dr_mode=peripheral` by setup-pi.sh; `/dev/hidg*` owned by group `tapkvm` | ✅ |
| Mouse | ✅ **relative, default** (standard boot mouse in a composite keyboard + mouse device: the same shape as the receiver of a wireless keyboard/mouse set, which the owner's DVR already accepts; most compatible): parks top-left, then steps of 8 counts (below typical pointer acceleration), adjustable pixels-per-step, Re-home button · ✅ **absolute** (tablet-style, clicks land exactly where you point) as an option for hosts that support it. *Changed after the owner confirmed a wireless combo keyboard/mouse works on the DVR: absolute was the first default.* | ✅ both, relative default |
| Who may control | ◻️ every viewer · ✅ **admins only** (it opens the source's own admin menus) | ✅ |
| Concurrency | ✅ **one controller at a time**, another admin can take over; the other admins see who controls | ✅ |
| Safety | ✅ all keys/buttons released on take, release, take-over, disconnect, window blur, and after 10 min idle · ✅ settings change needs elevation · ✅ take, release, take-over and admin "end session" are audited (single keystrokes are not logged) | ✅ |
| Where | ✅ the admin GUI's **Live preview** ("Take control"), on a computer or a phone · ✅ the **desktop app** ("Take control" in its toolbar, Ctrl+Alt+R releases) | ✅ |
| Drag and touch (full remote control, e.g. drawing the DVR's unlock pattern) | ✅ like a real mouse: the pointer travels to a point with the buttons as they were, then the button changes, so presses land where you touch and releases where you let go · ✅ every move while a button is held is sent (hover moves at most once per frame), and the server fills in the path between samples (absolute: points ≤ 8 px apart; relative: steps of `rel_step`), so a fast swipe still crosses every dot · ✅ mouse reports are queued unbounded and in order (dropped only while the USB host isn't reading) · ✅ touch: **tap = click, touch and move = drag, hold still 0.6 s = right-click** (the DVR's menu); the page doesn't scroll under the finger while in control · ✅ phones: a text box that types into the source (US layout) plus Enter/Esc/Backspace/Tab/arrow buttons, since on-screen keyboards give no usable key events | ✅ |
| Protocol | ✅ new `kvm_*` messages on the existing stream WebSocket, positions as fractions of the picture; `kvm_state` only to admin connections (older clients ignore unknown types) | ✅ |
| Gamepads (owner: keyboard, mouse and joystick) | ◻️ a USB gamepad gadget on the Pi (DVRs don't use gamepads) · ✅ **the browser's Gamepad API mapped onto the same mouse and keyboard messages** (stick = pointer, A/B = left/right button, D-pad = arrows, X/Start = Enter, Y/Back = Esc, shoulders/right stick = wheel), polled with a 60 Hz timer while controlling · ◻️ polling with requestAnimationFrame: tested, browsers pause it when the page isn't painted, which lost a drag and a button release · ◻️ desktop app gamepads (needs a gamepad library with C dependencies; later) | ✅ |
| USB speed (owner: high and full speed, configurable) | ◻️ high speed only (Zero default: on the first real test the host reset the link every few seconds to a minute, "End Point Request ERROR: -108") · ✅ **full speed (USB 1.1) by default**, like real keyboards; no reset since · ✅ high speed and super speed (USB 3 OTG ports) as settings (`kvm.usb_speed`) | ✅ |
| Power over the data cable (owner: run the board from the USB data port alone, with a configurable current) | ✅ `kvm.usb_power`: *self* (self-powered, default) or *bus* (bus-powered) · ✅ `kvm.usb_ma`: current requested, default 100 / 500 mA, capped at the USB limit (500 mA USB 2.0, 900 mA USB 3) · undervoltage is already monitored (dashboard, alerts, pi-smoke) | ✅ |
| Other boards (owner: other single-board computers too) | ✅ the gadget is plain configfs bound to any `/sys/class/udc`: Pi Zero family, Pi 4 (USB-C), boards with an OTG port in peripheral mode; installer loads `libcomposite` and the `/dev/hidg*` rule everywhere | ✅ |
| Keys the browser/OS keep (owner: Ctrl+C, Ctrl+V and the like reach the source directly) | ✅ every key/combination pressed goes through already · ✅ *Send keys* list (Ctrl+Alt+Del, Alt+Tab, Win, Ctrl+Alt+F1…, F-keys) · ✅ sticky Ctrl/Alt/Shift/Win buttons (phones) · ✅ *Paste my clipboard* (typed, US layout) · ✅ fullscreen with Keyboard Lock (Chrome/Edge) · ◻️ copying text from the source (it's video; OCR not planned) | ✅ |
| WebAssembly (owner: where performance needs it) | ◻️ input handling in WASM: the work per event is tiny, the cost is the network · ◻️ a WASM H.264 decoder for the preview: slower than the browser's hardware decoder (WebCodecs) and a large download; only useful for browsers without WebCodecs · ✅ **not used for now**: decoding already runs in the browser's native (hardware) decoder | ✅ |

**Limits:** the USB data port can't take other USB devices while it is the keyboard/mouse (`--no-usb-gadget` keeps it a host port), so the Zero W has no USB Ethernet adapter in this setup: it uses Wi-Fi. The data port carries 5 V both ways: power the Zero from **PWR IN** and use a plain data cable to the DVR: if the DVR back-powers the Pi or the other way round, use a cable/adapter without the 5 V line. Some DVRs only accept a relative mouse; untested on the owner's DVR. Drawing speed is set by the USB host's polling: a full-speed host (most DVRs) reads about 100 reports a second, so a long relative drag (one report per 8 counts) takes a moment to catch up; it still arrives complete and in order.

---

## D45 — HDMI input mode picker (EDID profiles)
**Selected by: user** (the C790 HDMI input should also offer 720p and 1080p at 25, 30 and 60 Hz, and about 23.98 Hz for movies; a picker in the Rust admin server). Details chosen by the agent.

| Question | Options | Selected |
|---|---|---|
| Modes | ✅ **1080p 30/25/24 Hz** (24 Hz also covers 23.976 Hz, the same CEA mode) · ✅ **720p 60/50 Hz** · ◻️ 1080p 50/60 Hz: **not offered**, because 148.5 MHz needs more than the Zero's 2-lane CSI link and its H.264 encoder (1080p30 max) can carry (D3 hard caps unchanged) · ◻️ 720p 24/25/30 Hz: their CEA timings can't be written as EDID detailed timings (front porch > 1023) and sources rarely offer them | ✅ |
| Profile shape | ✅ **preferred mode + compatible fallbacks** (e.g. 1080p24 also offers 720p60/50 and 640×480), so a source that can't do the preferred mode still shows a picture | ✅ |
| Where | ✅ **Settings → HDMI input mode** (admin): stored as `video.edid_profile`, overrides `[video] edid_profile` in the config; `auto` keeps the D3 behaviour (1080p30, falls back to 1080p25) | ✅ |
| Applying | ✅ **re-send the EDID immediately** (HDMI rescan: the source re-reads it, a few seconds without picture); a new choice clears the remembered D3 fallback | ✅ |
| Validation | ✅ unit tests decode every profile back, **and `edid-decode -c` (the Linux reference checker) passes all five with no warnings** | ✅ |

**Fixed while validating** (affected the existing profiles too): `edid-decode` reported conformity failures. The EDID now signals sRGB (its colour values already were sRGB), adds a Video Capability Data Block (source may choose and signal RGB/YCbCr full or limited range: avoids washed-out or crushed blacks; IT/CE content underscanned so DVR menus aren't cropped), marks the underscan bit in the CEA header and lists the preferred DTD as the single native mode.

**Limits:** the source decides; some DVRs only output what their own menu is set to (set the resolution there too). Not yet tried with the owner's DVR.

---

## D46 — Pi Zero W on Raspberry Pi OS Trixie: what the hardware needed
**Selected by: agent**, from the first real install (owner: fix every other issue found). Kernel 6.18.65, GStreamer 1.26.2, v4l2-ctl 1.30.1. Each finding stopped video completely; all were found and verified on the Pi (docs/HARDWARE.md has the table and the method).

| Question | Options | Selected |
|---|---|---|
| EDID write | ◻️ keep `--fix-edid-checksums` (gone in v4l2-ctl 1.30) · ✅ **no option**: `edid.rs` already computes and tests every checksum | ✅ |
| Capture caps | ◻️ leave colorimetry to GStreamer (fails: "Device wants bt601 colorimetry") · ◻️ hard-code bt601 (wrong for receivers that report Rec. 709) · ✅ **read it from the device** (`--get-fmt-video`) at each start and pin it; unknown → leave open | ✅ |
| Rate control | ◻️ CBR (`video_bitrate_mode=1`, chosen originally for steady Wi-Fi load: the firmware refuses to start, `Failed enabling i/p port, ret -3`) · ✅ **VBR (driver default) with the bitrate target**; the quality ladder still adapts the target to the network | ✅ |
| Profile/level | ◻️ as V4L2 controls *and* caps (rejected together with CBR) · ◻️ controls only (GStreamer 1.26 then picks a level from the caps the firmware rejects) · ✅ **only in the output caps** (`level=4, profile=high`): GStreamer sets the controls from there | ✅ |
| Hotspot password on re-install | ◻️ always write it (an update reset a password changed in the GUI) · ✅ **only on a first install or when given**; passed via a read-and-deleted file and the environment, never on a command line or in output | ✅ |

**Limits:** verified with a 720p60 test source only; 1080p30, audio over I2S and the DVR are next.

---

## D47 — Boards beyond the Raspberry Pi
**Selected by: user** (compatible with other Pis, newer ones and other SBCs such as Radxa, Orange Pi and RISC-V boards; the Zero 2 W too). Details chosen by the agent; none of these boards were available for testing.

| Question | Options | Selected |
|---|---|---|
| Built-in HDMI inputs | ◻️ USB grabbers only · ✅ **`hdmirx` backend** for SoC HDMI receivers with V4L2 DV timings (Rockchip RK3588 `snps_hdmirx`/`rk_hdmirx`): same timing logic as the C790, the board's own EDID kept, pixel format read from the device | ✅ |
| Encoders | ✅ **`v4l2h264enc`** (Pi and other stateful V4L2 encoders) · ✅ **`mpph264enc`** (Rockchip MPP, vendor images) with only `bps`/`gop` set (properties differ between plugin versions) · ✅ software `x264enc`/`openh264enc` · ◻️ VA-API on x86 (later) | ✅ |
| Unknown hardware | ✅ **automatic software fallback**: a hardware encoder that fails 8 times in a row is replaced by x264 until restart (logged, shown on the dashboard); the installer now always installs x264 for this | ✅ |
| 1080p frame rate | ✅ C790: EDID profile (30/25) · ✅ Rockchip MPP: 60 · ✅ others: 30 (Pi-class CPU and Wi-Fi) | ✅ |
| CPU targets | ✅ ARMv6, ARMv7, ARM64, **RISC-V 64** (`riscv64gc-unknown-linux-musl`), x86-64; static musl binaries, so no per-distro builds | ✅ |
| Installer and checks | ✅ Pi-only steps (config.txt overlays, GPU memory, USB gadget) skipped on other boards; existing zram (rpi-swap, Armbian) left alone; `pi-check.sh` lists capture devices and the encoder TapKVM would use | ✅ |
| Pi Zero 2 W | ✅ same as Zero W (Pi encoder, C790, USB gadget), ARMv7/ARM64 build | ✅ |

**Limits:** everything except the Zero W is untested; the compatibility table in docs/HARDWARE.md says so per board and explains how to add one.

---

## D48 — GPU encoders on PCs and video engines on ARM boards
**Selected by: user** (Intel, AMD and NVIDIA GPU support, Vulkan and similar, and other ARM SBC GPUs too). Details chosen by the agent and **tested on a PC with an RTX 4070 SUPER and AMD Ryzen graphics** (docs/HARDWARE.md, "GPU encoder test").

| Question | Options | Selected |
|---|---|---|
| NVIDIA | ✅ **NVENC** `nvh264enc` (GStreamer nvcodec, needs only the proprietary driver): `bitrate`, `gop-size`, `zerolatency=true`: verified · ◻️ preset/tune names (changed between GStreamer versions) | ✅ |
| AMD / Intel | ✅ **VA-API** `vah264enc` (and `vah264lpenc`, the only one on some newer Intel chips): `bitrate`, `key-int-max`, `b-frames=0`, `rate-control=vbr`: verified on AMD · ✅ **Quick Sync** `qsvh264enc` after VA-API (bitrate, gop-size; untested) · ◻️ legacy `vaapih264enc` (gstreamer-vaapi, deprecated) | ✅ |
| Vulkan Video | ◻️ auto-select · ✅ **only when configured** (`encoder = "vulkan"`), marked experimental: in tests it ignored the bitrate and crashed at end of stream | ✅ |
| ARM "GPUs" | Mali/Adreno/PowerVR don't encode video; the boards' **video engines** do: ✅ Rockchip MPP (D47), ✅ **NVIDIA Jetson** `nvv4l2h264enc` (via `nvvidconv` into NVMM memory), ✅ **NXP i.MX 8M Plus** `vpuenc_h264`, ✅ V4L2 stateful encoders (`v4l2h264enc`) · ◻️ vendor OpenMAX (`omxh264enc`, differs per vendor) | ✅ |
| Order | ✅ SoC engines (only present on their boards) → NVENC → VA-API → Quick Sync → x264 → OpenH264 | ✅ |
| Input format | ✅ `videoconvert` to NV12 in front of PC GPU encoders (cheap next to the encode; works for UYVY, I420 and MJPEG-decoded input) · ◻️ GPU-side conversion (`vapostproc`, `cudaconvert`): faster but more moving parts | ✅ |
| 1080p60 | ✅ every hardware encoder except the Pi's VideoCore (`Encoder::does_1080p60`) | ✅ |
| Installer | ✅ x86: `mesa-va-drivers`, `intel-media-va-driver`, `vainfo` when the distribution has them; NVIDIA driver left to the distribution; the service already runs in the `video` and `render` groups | ✅ |

**Limits:** Intel, Quick Sync, Jetson and i.MX untested; the software fallback (D47) covers a misconfigured hardware encoder. The desktop viewer still decodes in software (fine for 1080p on any PC).

## D49 — Granular permissions with permission groups
**Selected by: user** (granular permissions for users, plus permission groups so the admin need not pick every feature by hand) **+ agent** (model and catalogue).

Until now there were two fixed roles (admin, viewer). The security review also found that admin *app* tokens (365 days) could use the whole admin API, and that live connections weren't cut off when access was withdrawn.

| Question | Options | Selected |
|---|---|---|
| Model | ◻️ more fixed roles · ◻️ per-user checkboxes only · ✅ **21 permissions + groups** (23 since D65/D66): a user's permissions = their groups' + extra ones granted directly; no "deny" entries (take something away by changing groups) | ✅ |
| Groups | ✅ **4 built-in** (Viewer, Operator, Auditor, Administrator; fixed, can't be edited) + **custom** groups (ids ≥ 100) | ✅ |
| Existing users | ✅ migrated once: admin → Administrator, viewer → Viewer. The old `role` field is kept in step (admin = in Administrator) for older tools and the CLI | ✅ |
| Who may use the admin page | ✅ anyone with a permission beyond `stream.view` | ✅ |
| App (device) tokens | ◻️ full rights of the user (before) · ✅ **watch only** (`stream.view`; remote control if the user has `kvm.control`); everything else needs a signed-in web session | ✅ |
| Elevation (D30) | ✅ kept: permissions marked *serious* need it (network, system, files, SSH, security, compliance fixes); `users.manage` is elevated whenever the change touches admin-page access or someone who has it, so managing watch-only accounts stays routine | ✅ |
| When changes apply | ✅ **at once**: permissions are read on every request; live streams, the browser preview, remote control and the live log re-check every 5–10 s and end when the sign-in ends or the permission is gone | ✅ |
| Lock-out | ✅ refused: removing the last user who can manage users, or your own `users.manage` | ✅ |

Catalogue and groups: `crates/tapkvm-server/src/perm.rs`. Guards: `api::need` / `need_elev` / `need_users` / `own`.

## D50 — Break-glass one-time sign-in codes (development builds only)
**Selected by: user** (admin actions through a CLI helper over SSH that generates an override code; a build-time flag turned off for production; root actions require root checks).

| Question | Options | Selected |
|---|---|---|
| Mechanism | ✅ `sudo tapkvm-server admin login-code [user]` prints a link `https://<box>/#login-code=…`: 32 random characters, **single use, 10 minutes**, signs in **elevated**, audited (`login_code.create`, `login.code`) | ✅ |
| Who can make one | ✅ **root only** (kernel peer credentials on the control socket); the server's own account isn't enough (debug builds on a developer PC excepted) | ✅ |
| Production | ✅ **not compiled in**: cargo feature `login-code`, off by default; the endpoint answers 404 and the command refuses. Development deploys: `scripts/deploy-pi.sh … --dev-login-code`. A build with it shows a yellow "Development build" banner and is flagged on the compliance page | ✅ |
| Code in URL | ✅ after `#` (never sent to the server or its logs; removed from the address bar at once); watch-only accounts can't use one | ✅ |

## D51 — Security review of 2026-12-10: fixes, function by function
**Selected by: user** (a security pass: find loopholes, list them per function and fix them, especially in what is exposed, such as streaming) **+ agent** (fixes). An independent reviewer read the code; every finding was checked against the code before fixing. Each fix has a test named after it.

| # | Where (function) | Problem | Fix |
|---|---|---|---|
| A1 | `api::login`, `api::audit`, `ha_mqtt::execute` | Unbounded usernames and one audit row per throttled attempt: a flood could fill memory and the year-long audit trail | Username ≤ 64 chars, password ≤ 1024 bytes; audit fields truncated; a throttled key is audited once per window (`RateLimiter::first_refusal`) |
| A2 | `stream::serve`, `api::events_live` | Signing out / revoking didn't end the browser preview, remote control or live log | Re-checked every 5–10 s (`stream::recheck`); stream tokens die with their web sign-in |
| A3 | `api::totp_setup/enable` | Authenticator could be enrolled without re-entering the password | Elevation required; enrol attempts rate-limited |
| A4 | `api::new_pairing`, admin API | Pairing codes for other admins without elevation; app tokens could use the admin API | `users.manage` + elevation; app tokens watch only (D49) |
| A5 | `api::pair` | No global limit on wrong pairing codes | 50 wrong codes in 10 min cancel all open codes |
| A6 | `api::login` | Anyone could keep an admin locked out (per-username limit) | Addresses the user signed in from before (30 days) are exempt from the username lock; the per-address limit still applies |
| A7 | `stream` hello | Version sent before sign-in | Removed (also from `/api/info`) |
| A8 | file and SSH lists | Readable without elevation | Elevation (`files.read`, `ssh.manage`) |
| A9 | `api::web_session` | CSRF token compared with `!=` | Constant-time comparison |
| P1 | `portal::guard`, `portal::fallback` | Setup page trusted the 10.42.0.x address alone | Also requires the hotspot to be running (root helper's status) |
| N1 | `netd` forget / failed connect | Deleted connections by name (could hit a wired/VPN profile of the same name) | Deleted by UUID, Wi-Fi profiles only, never the hotspot |
| N2 | `netd::cmd` | Timeout errors printed all arguments, including a Wi-Fi password | Only the sub-command is printed. **Known limitation:** while `nmcli` runs (≤ 45 s) the password is in its command line, visible to other *local accounts*; moving it to a file is planned once it can be tested on a Pi with a spare network |
| R1 | `netd_admin::read/write_keys_text` | Root followed links in a user's `~/.ssh` (could overwrite system files) | Done **as that user** (uid/gid, no extra groups); size-limited; non-regular files refused |
| R2 | `netd_admin::receive` (uploads) | Fixed temporary name in a user-writable folder | Random name, `O_CREAT\|O_EXCL\|O_NOFOLLOW`, mode 600 |
| R3 | `netd_admin::restore` | Backups could contain hard or symbolic links | Only regular files and folders (`restore_types_ok`); listing failure refuses the restore |
| T1 | `rtsp::run/session` | 4 unauthenticated connections could block Home Assistant | 16 connections total, 4 per address, sign-in within 10 s; the 4 slots count signed-in sessions only |
| T2 | `rtsp::authenticate` | Captured sign-ins replayable from another machine; signature not tied to the URI | Nonce bound to the client address; signed URI must match the request |
| D1 | `db::prune` | A clock pushed far ahead (rogue NTP) could delete a year of audit trail at once | Pruning clock advances no faster than real time (`db::prune_clock`) |
| W1 | `web::CSP` | `connect-src` allowed WebSockets to any host | `connect-src 'self'` |
| C1 | `tapkvm-client tls::client_config` | An empty saved fingerprint meant "accept any certificate" | Fails closed (`pin_of`) |

---

## D52 — How often TapKVM writes to the SD card (admin setting with limits)
**Selected by: user** (SD-card sync intervals for logs and similar data configurable, but never too frequent; all actions meet SOC 2 controls) **+ agent** (limits).

| Question | Options | Selected |
|---|---|---|
| Database (event log, audit trail, settings) periodic save | fixed 10 min (before) · ✅ **5–60 min**, default 10 | ✅ |
| Save after a security change | fixed 10 s (before) · ✅ **10–120 s**, default 10. The upper limit is short on purpose: audit records must survive a power cut soon after the action | ✅ |
| Linux system log (journald) | RAM only (D21, before) · ✅ **RAM by default; optionally on the SD card**, written every **5–60 min** (default 15), at most **16–256 MB** (default 64) | ✅ |
| Who may change it | ✅ intervals: `settings.manage`; system-log location: `system.manage` + elevation (root helper writes `/etc/systemd/journald.conf.d/tapkvm-zz-storage.conf`, which sorts after the installer's file and wins). Every change audited (`storage.change`) | ✅ |
| Out-of-range values | ✅ refused by the API (the page shows the limit); an old or hand-edited database is clamped back into the limits on load | ✅ |

The Storage card shows the database size and the estimated saves and megabytes written per day. Code: `crates/tapkvm-server/src/storage.rs`.

---

## D53 — Security checks page (SOC 2 evidence), Lynis, passwordless sudo
**Selected by: user** (a SOC 2 status page with common issues and fixes, integrating an external tool on the Pi if one exists, with fixes in the admin portal; passwordless sudoers adjustable in the UI too; all actions meet SOC 2 controls) **+ agent** (checks, tool, limits).

| Question | Options | Selected |
|---|---|---|
| External scanner | OpenSCAP (heavy, few Debian-on-ARM profiles) · ✅ **Lynis** (CISOfy, GPL-3, in Debian/Raspberry Pi OS repositories, shell only, runs on a Zero W) | ✅ |
| How it runs | ✅ installed from the OS repository on request; `lynis audit system --quick --cronjob` under `nice` in the background; the page shows the hardening index, warnings and suggestions from `/var/log/lynis-report.dat` | ✅ |
| Own checks | ✅ authenticator for everyone with admin-page access · SSH keys only · root SSH login · passwordless sudo · production build · camera stream local only · hotspot password changed · firewall · certificate · audit chain · alerts · clock · system log kept · Lynis · automatic security updates · scheduled backups · Wi-Fi not blocked | ✅ |
| Wording | ✅ each check names the SOC 2 Trust Services Criteria it supports; the page says it's **evidence for an audit, not a certification**. The repo never claims TapKVM is "SOC 2 compliant" | ✅ |
| Fixes | ✅ an **allow-list** of one-click fixes (`compliance::FIXES`): SSH passwords off (refused without a key), root SSH keys only, camera local only, clock sync, system log on SD, install Lynis, run Lynis, automatic updates on, unblock Wi-Fi. Others link to the right page (authenticators can only be set up by each person). `compliance.fix` + elevation; every fix audited (`compliance.fix`). Package installs run in the background | ✅ |
| Passwordless sudo | ✅ per Linux account on System → Linux users (`ssh.manage` + elevation, audited `linux.user.sudo`). On: TapKVM's own `/etc/sudoers.d/zz-tapkvm-<user>` holds the passwordless rule (D111), checked with `visudo -cf` before use and confirmed by asking sudo. Off: that file goes back to the rule with a password, and TapKVM comments out the user's own `NOPASSWD` lines in other `/etc/sudoers.d` files (e.g. Raspberry Pi Imager's `010_pi-nopasswd`), checked with `visudo -c` and rolled back if rejected. Rules in `/etc/sudoers` itself or for groups are reported, not edited | ✅ |
| Who sees it | ✅ `compliance.view` (Auditor and Administrator groups) | ✅ |

Code: `compliance.rs` (rules, unit-tested), `netd_compliance.rs` (root facts and fixes).

---

## D54 — Connected devices card
**Selected by: user** (also show the devices connected to the KVM board) **+ agent** (sources).

| Question | Options | Selected |
|---|---|---|
| What is shown | ✅ USB devices (sysfs: port, maker, product, ID, speed) · the USB keyboard/mouse link to the HDMI source (device controller state: connected / no host / asleep) · the HDMI source mode · network neighbours (the kernel's ARP table: e.g. the router and the recorder) · number of viewers | ✅ |
| Where | ✅ Dashboard, refreshed on opening and every 30 s while open; `dashboard.view` | ✅ |
| Privacy | ✅ hardware (MAC) addresses only for people with `network.manage` | ✅ |
| Root needed? | ✅ no: everything is read from files any account can read | ✅ |

Code: `devices.rs`.

## D55 — Network shares (NFS, SMB) as storage
**Selected by: user** (NFS or SMB shares attachable for storage, with configurable mount points) **+ agent** (mechanism, limits).

| Question | Options | Selected |
|---|---|---|
| Mechanism | ◻️ `mount` on demand · ◻️ `/etc/fstab` lines · ✅ **systemd mount units** written by the root helper (`/etc/systemd/system/mnt-tapkvm-<name>.mount`): survive reboots, never block booting (`nofail`, `_netdev`, 30 s timeout) | ✅ |
| Mount points | ✅ `/mnt/tapkvm/<name>`, name `[a-z0-9]{1,16}` (no escaping, no paths), at most 8 shares | ✅ |
| Safety | ✅ every field matched against a strict pattern; mount options from a fixed list (no free text): always `nosuid,nodev,noexec`; NFS `soft` with timeouts so a vanished server returns errors instead of hanging | ✅ |
| SMB password | ✅ only in `/etc/tapkvm/shares/<name>.cred` (root, 600), referenced by `credentials=`; never in the database, the unit file, a command line or the audit trail | ✅ |
| rpcbind | ✅ `nfs-common` pulls in `rpcbind` (port 111 on every interface): the installer disables and masks it; NFS 3 shares use `nolock`, NFS 4 never needs it | ✅ |
| Use | ✅ choose `/mnt/tapkvm/<name>/…` as the scheduled-backup or recording folder | ✅ |
| Who | ✅ list: `settings.view`; add/edit/remove: `system.manage` + elevation; audited (`share.save`, `share.remove`) | ✅ |

Code: `shares.rs` (validation, unit and credentials text, tested), `netd_shares.rs` (root side).

---

## D56 — Adjustable session, idle and elevation times
**Selected by: user** (configurable session time and configurable elevated session time) **+ agent** (limits).

| Question | Options | Selected |
|---|---|---|
| Session length (browser sign-in) | fixed by the config file, 12 h (before) · ✅ **1–24 h**, default from `server.web_session_hours` (12); applies to new sign-ins | ✅ |
| Idle sign-out | fixed 30 min (D33, before) · ✅ **5–120 min**, default 30; never longer than the session; applies at once | ✅ |
| Elevated time | fixed 20 min (D30, before) · ✅ **5–60 min**, default 20; applies at once: running elevations are shortened to the new limit, never lengthened | ✅ |
| Who | ✅ `security.manage` + elevation; audited (`session.times`, old → new) | ✅ |
| Why limits | ✅ SOC 2 session management: an idle session must always end and elevation must stay short; the limits make it impossible to turn either off | ✅ |

Code: `sessions_cfg.rs`; the session store reads the times on every request (`Sessions::idle`, `Sessions::elevation`).

---

## D57 — TapKVM runs below the system's own services on the CPU
**Selected by: agent** (from a field failure: the Pi Zero W dropped off Wi-Fi twice with a MacBook at 1080p30 with sound; the monitor showed load 4–7, SSH answers taking over 12 s, then Wi-Fi gone; memory, swap, temperature and power were fine).

| Question | Options | Selected |
|---|---|---|
| Who wins when the single core is full | everyone equal (before) · ✅ **the system's own services**: Wi-Fi (wpa_supplicant, NetworkManager), SSH and tapkvm-netd keep their share; the stream drops frames | ✅ |
| How | ◻️ real-time priority for Wi-Fi (fragile) · ✅ **`Nice=5` and `CPUWeight=40` on `tapkvm-server.service`** (GStreamer pipelines inherit both) | ✅ |
| Still open | why an idle 1080p30 stream with sound costs so much on the Zero W: to be measured on the device | — |

---

## D58 — 720p 30 Hz is the default HDMI-in mode
**Selected by: user** (default HDMI input resolution 720p at 30 Hz) **+ agent** (timing details).

| Question | Options | Selected |
|---|---|---|
| Default HDMI-in mode (EDID) | Automatic = 1080p30 (D3, before) · ✅ **720p30** (CEA VIC 62): under half the pixels per second of 1080p30, the lightest load for a Pi Zero; the others stay selectable | ✅ |
| Fallback for sources without 720p30 | ✅ 720p60 as the second timing, plus 720p50 and 640×480 | ✅ |
| Descriptor | VIC 62's standard front porch (1760 px) doesn't fit the EDID descriptor's 10-bit field (max 1023): ✅ the descriptor moves it to the back porch (110 + 40 + 1870, same 3300 × 750 total, same 30 Hz). `edid-decode`: conformity PASS, one unavoidable warning ("similar but not identical to VIC 62"). The generator now refuses any timing that doesn't fit instead of silently cutting it | ✅ |
| Existing installs | ✅ unchanged until the admin picks a mode (the config file keeps its value; the admin page's choice wins) | ✅ |

---

## D59 — ChaCha20 first on CPUs without AES hardware
**Selected by: agent** (measured on the Pi Zero W, from the overload investigation).

Measured with `ring` on the Pi Zero W (ARMv6, 1 GHz, no AES instructions), 4 MiB per cipher:

| Cipher | Speed |
|---|---|
| AES-128-GCM | 8.9 Mbit/s |
| AES-256-GCM | 7.9 Mbit/s |
| ChaCha20-Poly1305 | 129 Mbit/s |

| Question | Options | Selected |
|---|---|---|
| Cipher order on the HTTPS server | the client's (browsers on PCs put AES first: a 6 Mbit/s stream then costs most of a Pi Zero's CPU in encryption alone) · ✅ **the server's, ChaCha20-Poly1305 first, when the CPU has no AES hardware** (32-bit ARM, RISC-V; x86-64 without AES-NI, ARMv8 without crypto extensions); the client's order on CPUs with AES hardware, where AES-GCM is faster | ✅ |
| Still offered | ✅ all of `ring`'s TLS 1.3 and 1.2 suites, so a client without ChaCha20 still connects | ✅ |
| Strength | ✅ unchanged: ChaCha20-Poly1305 is an AEAD of the same security level, the standard choice for CPUs without AES instructions (RFC 8439) | ✅ |

Code: `tls_server.rs` (unit test and a real in-memory handshake test with a client that lists AES first). The server logs which order it uses at start-up.

---

## D60 — Separation of duties, no privilege escalation, an access matrix
**Selected by: user** (seed permission groups with good defaults, keep them and individual permissions up to date with new features, with tests and SOC 2 controls) **+ agent** (rules, from a sweep that found the gaps below).

| Question | Options | Selected |
|---|---|---|
| Default groups | 4 (Viewer, Operator, Auditor, Administrator) · ✅ **7**: adds **Security officer** (security checks and fixes, certificates, encryption, sign-in rules; reads audit and logs; no users, no system), **User manager** (watch-only users and devices; onboarding), **System administrator** (network, settings, updates, backups, files, SSH; no users, no audit trail) | ✅ |
| Separation of duties | ✅ only Administrator both manages users and changes security/system settings; whoever runs the system doesn't also read the audit trail; the Auditor only reads. Pinned by tests | ✅ |
| Privilege escalation (found in the sweep) | before: anyone with `users.manage` could put any permission in a group and join it · ✅ **nobody can grant a permission they don't hold** (groups, user access, admin accounts), and **nobody can act on an account with more permissions** (access, password, disable, delete, pairing code, devices, sessions) | ✅ |
| Password changes (found in the sweep) | before: other sessions stayed signed in · ✅ changing your password ends your other admin-page sessions; an admin's reset ends all of that person's. App devices keep their own revocable credential | ✅ |
| Audit gaps (found in the sweep) | ✅ device rename now audited, device delete names the device and owner, "Sync now" audited, browser clock corrections record the address, setup-hotspot Wi-Fi changes audited with the result | ✅ |
| Keeping it current | ✅ tests fail when: a permission isn't placed in a non-admin built-in group (or listed as admin-only); a built-in group's contents change without updating the pinned list; a route has no permission check; a changing route writes no audit entry (or isn't listed as exempt with a reason); a permission guards nothing; `docs/ACCESS.md` (generated route → permission table) is out of date | ✅ |

Code: `perm.rs` (groups, tests), `api.rs` (`within`, `not_above`), `tests/access.rs` (matrix, audit coverage), `docs/ACCESS.md` (generated).

---

## D61 — Wi-Fi self-repair, and automatic actions are audited
**Selected by: agent** (from the Pi's logs: `brcmf_sdio` timeouts, Pi alive but off the network) **+ user** (log it too whenever it happens).

| Question | Options | Selected |
|---|---|---|
| Detecting a hung chip | NetworkManager state only (misses it: still "connected") · ✅ **ping the router every 30 s**, judged only after it has answered once this boot (networks that block ping never trigger); plus "chip doesn't answer `iw`" | ✅ |
| Repair ladder | ✅ reload `brcmfmac` after 90 s (or 30 s if the chip is silent) → reboot after 5 min | ✅ |
| Boot-loop guard | ✅ **at most 3 automatic reboots in 24 h** (`/var/lib/tapkvm/netd-reboots`); then one audited "refused" entry and it waits for a power-cycle | ✅ |
| Recording | ✅ every automatic step (reconnect, radio restart, driver reload, reboot, refused reboot) is an event **and an audit entry with actor `system`** | ✅ |

The hardware watchdog (D2) still covers a frozen system. Code: `netd_repair.rs`, `netd.rs`.

---

## D62 — Optional unencrypted video on the local network
**Selected by: user** (yes to unencrypted, also flagged as an issue in the SOC 2 page's test suite) **+ agent** (how to keep everything else encrypted).

| Question | Options | Selected |
|---|---|---|
| Default | ✅ **off**; on = `security.manage` + elevation, audited (`stream.plain_lan`) | ✅ |
| What goes unencrypted | the whole stream connection · ✅ **video and audio only**: sign-in, the app's device token, all REST calls and remote control stay on TLS; plain connections are **view-only** | ✅ |
| Credentials on the plain connection | the device token (long-lived, sniffable) · ✅ a **single-use 60 s plain token** fetched over HTTPS; works only on the plain listener, and HTTPS refuses it | ✅ |
| Who can use it | ✅ apps (device sign-ins) on **local addresses only** (private, link-local, loopback, ULA); not VPN/CGNAT ranges; browsers can't (https pages can't open ws://) | ✅ |
| Revocation | ✅ re-checked every 5 s against the app's device sign-in and the setting: revoking the device or turning it off ends the stream | ✅ |
| SOC 2 visibility | ✅ Security checks shows **"Video is encrypted in transit" failed** (CC6.7) while on, with a one-click fix | ✅ |
| Port | ✅ 8090 by default, configurable (1024+, not TapKVM's other ports) | ✅ |

Board-independent: any board/architecture can use it; try the ChaCha20 cipher setting (D59) first. Code: `plain.rs`, `stream.rs`, `tapkvm-client/src/net.rs`.

---

## D63 — Logo, icons, and keeping crawlers, AI agents and archives out
**Selected by: user** (a logo and favicon; block AI agents and crawlers, Shodan, Common Crawl, web archives and search indexing from reading the page) **+ agent** (layers and honest limits).

| Question | Options | Selected |
|---|---|---|
| Logo | ✅ one SVG source (`web/logo.svg`: screen + signal, brand blue); PNGs (32, 180, 192, 512) rendered by `cargo xtask icons` (resvg, no image editor needed) | ✅ |
| Signals to well-behaved bots | ✅ `robots.txt` (named AI, archive, search and SEO agents + `*`: Disallow all), `ai.txt`, `<meta name="robots" … noai, noimageai>`, `X-Robots-Tag` and `tdm-reservation: 1` on **every** response incl. the API | ✅ |
| Enforcement | ✅ middleware on every listener (HTTPS, setup portal, LAN plain stream) returns **403** to known AI crawlers/fetchers, Common Crawl, archive bots, search engines and self-identifying scanners (Censys, zgrab, masscan, nmap, LeakIX…) | ✅ |
| Shodan and disguised scanners | they don't identify themselves, so no header or UA check stops them · ✅ stated plainly: the defence is **not exposing TapKVM to the internet** (LAN/VPN only, SECURITY.md); pre-sign-in pages reveal no version (A7) | ✅ |
| Metadata | ✅ neutral description ("Device administration."), theme colour, icons, web manifest (installable), `referrer: no-referrer` | ✅ |

Code: `web.rs` (`no_crawlers`, `BLOCKED_AGENTS`), `xtask/src/icons.rs`. Test: `crawlers_and_ai_agents_are_refused`.

---

## D64 — Settings schema and a uci-style command line
**Selected by: user** (a CLI as useful as UCI in OpenWrt) **+ agent** (one schema, shared rules).

| Question | Options | Selected |
|---|---|---|
| Source of truth | per-command lists (the old CLI covered 13 settings with its own checks) · ✅ **one schema** (`config_schema.rs`): every setting's type, range, default, description, security flag; read-only internal keys listed separately | ✅ |
| Rules | ✅ the admin page's validators reused (session, storage, syslog, clock, alerts); tests pin the ranges to the owning modules | ✅ |
| Workflow | ✅ uci's: `show`/`get`, `set` (staged, validated at once), `delete` (back to default), `changes`, `revert`, `commit` (atomic, cross-key rules), `export`/`import`; `--now` for one-shot | ✅ |
| Security | ✅ security-relevant keys need root (control-socket peer check); every change audited old → new; secrets masked in show, export and audit | ✅ |
| Drift | ✅ test fails if any `setting("…")` key in the code is missing from the schema (mutation-checked) | ✅ |

---

## D65 — Remote Desktop server
**Selected by: user** (an RDP proxy server; TLS mode is fine) **+ agent** (library, picture path, sign-in rules).

| Question | Options | Selected |
|---|---|---|
| Library | FreeRDP server (C, large) · xrdp (separate daemon, X11 session) · ✅ **IronRDP** (Rust, in-process, MIT/Apache) | ✅ |
| Security | NLA/CredSSP (needs Windows-style NTLM/Kerberos) · ✅ **TLS mode**: TapKVM checks the credentials itself with the admin page's rules; clients warn "no NLA" | ✅ (user) |
| MFA | skip for RDP (an MFA bypass) · ✅ **code typed after the password** for accounts with an authenticator | ✅ |
| Picture | re-encode bitmaps (heavy on a Pi) · ✅ **pass the encoder's H.264 through** as EGFX AVC420 (no extra CPU); clients without H.264 graphics see none | ✅ |
| Who | ✅ new permission `rdp.connect`; built-in group *Remote desktop user* (stream.view, kvm.control, rdp.connect; no admin page); Operator and Administrator also get it | ✅ |
| Connections | ✅ one at a time (IronRDP serves in turn; one encoder); session length = `session.max_hours`; rechecked every 5 s | ✅ |
| C code | aws-lc and smart-card libraries come with IronRDP's defaults · ✅ two crates **vendored with feature changes only** (`third_party/README.md`), ring everywhere | ✅ | <!-- history -->
| Build | ✅ Cargo feature `rdp`, on by default; `--no-default-features` builds without it | ✅ |

Tested with FreeRDP 3 in a container: sign-in audited, H.264 graphics negotiated, live picture shown, remote control taken; wrong password and an account without the permission refused and audited. Not yet tested with Microsoft's clients. On the Pi (2026-12-11): listens when switched on and chooses TLS when a client asks for NLA; a full session there is still to do. Hardened the same day (local/VPN addresses only, `server.bind`, 30 s sign-in limit, equal timing; docs/SECURITY.md).

---

## D66 — Web terminal
**Selected by: user** (an admin terminal, like Proxmox) **+ agent** (how it runs, rules).

| Question | Options | Selected |
|---|---|---|
| Who runs the shell | the server (runs unprivileged, so the shell would be the server's account) · ✅ **the root helper** starts a login shell as a configured Linux account on a pseudo-terminal and passes bytes over the request socket; the server never gains root | ✅ |
| Account | always root (Proxmox's choice) · ✅ **configured** (`terminal.user`, e.g. the admin's `rpi`), root allowed if chosen; system accounts and no-shell accounts refused | ✅ |
| Access | ✅ new permission `terminal.use` (needs elevation), held by Administrator and System administrator; **off by default**, switch root-only on the CLI | ✅ |
| Session | ✅ single-use 60 s token tied to the admin-page session; ends with that session, after 15 min idle, at `session.max_hours`; rechecked every 5 s | ✅ |
| Audit | record keystrokes (captures passwords) · ✅ **open/close, duration, byte counts**; shell history and sudo logs as usual | ✅ |
| Terminal emulator | write one · ✅ **xterm.js** (MIT, used by Proxmox and VS Code), served from the device, version and npm integrity hash pinned in `web/lib/xterm/README.md`, loaded only when a terminal opens | ✅ |

Tested: a real login shell on a real pseudo-terminal (command output, window size, hang-up; fails if input is dropped), and the opening rules through the API. On the Pi (2026-12-11): a real shell through the helper, window size, used token refused, audit entries. Hardened the same day: *Lock* closes it, two at most, bad tokens audited and rate-limited, the account checked when saved, the helper's own audit line (docs/SECURITY.md). Not yet tried by a person typing in a browser on the device.

---

## D67 — Kernel modules and packages on the System page
**Selected by: user** (enabling modules and installing software, like Proxmox) **+ agent** (how).

| Question | Options | Selected |
|---|---|---|
| Modules | ✅ list from `/proc/modules` (no root needed); load/unload via the root helper (`modprobe`), optional boot list in its own file `/etc/modules-load.d/tapkvm-admin.conf`; elevation, audited | ✅ |
| Safety | ✅ modules TapKVM depends on (capture, encoder, USB gadget, Wi-Fi, audio) can't be unloaded from the page; names validated before the helper | ✅ |
| Packages | a second privileged install path with its own progress/prompt handling · ✅ **Proxmox's way**: list updates read-only; install/upgrade **in the web terminal** with the command pre-typed, so the person sees the output and answers prompts; package names checked before typing | ✅ |

## D68 — Testing the admin page's JavaScript without Node, and the security work before publishing
**Selected by: agent** (owner asked for tests, coverage and security work before open-sourcing; details in docs/ROADMAP.md).

| Question | Options | Selected |
|---|---|---|
| JavaScript tests | none (static checks only) · Node + a test runner (breaks "no Node", D25/D35) · a headless browser in Docker only · ✅ **DOM-free helpers in one file (`web/pure.js`), run from `cargo test` in a JavaScript engine written in Rust** (boa, dev-dependency only, never in the shipped binary) | ✅ |
| What goes in `pure.js` | ✅ only functions of their arguments: HTML escaping, formatters, the package-name rule, permission-picker values, the keyboard mapping for remote control. A test checks every typeable ASCII character maps to a key the server's USB table knows | ✅ |
| What stays untested by code | everything that needs a page (rendering, dialogs, the player): checked by the static id/route tests and by hand against the test server; a browser test in the Docker suite can come with the page redesign (ROADMAP Phase 4) | ✅ |
| Coverage | ✅ opt-in `scripts/check.sh --coverage` (cargo-llvm-cov, pinned); no minimum percentage enforced: the number is for finding untested code, not a gate | ✅ |
| Web terminal and elevation | close when elevation runs out · ✅ **close on *Lock*, sign-out, idle and the session limit**; a normal elevation time-out does not cut a running upgrade | ✅ |
| Web terminal account | refuse `root` · ✅ keep D66 (root allowed if chosen) and **show it as a failed security check** while the terminal runs as root or as a passwordless-sudo account | ✅ |
| Root helper as a boundary | a second copy of each on/off switch inside the helper · ✅ **say plainly what the split protects** (docs/SECURITY.md → Least privilege): the file manager, user management and the terminal are root-equivalent requests by design; the helper validates arguments, keeps its own audit line for shells, and the server's permission, elevation and audit rules guard *when* they run | ✅ |
| Remote Desktop exposure | any address (as built) · a setting · ✅ **home-network and VPN addresses only**, like RTSP; 30 s to sign in | ✅ |

## D69 — Boards and operating systems as directories
**Selected by: user** (easy for any human or agent to add more SBCs, with board-specific fixes in their own folders; other OSes may come too) **+ agent** (how).

| Question | Options | Selected |
|---|---|---|
| Where board knowledge lives | `if model.contains("Pi")` in code and scripts (as built) · a Rust trait per board · ✅ **data: `boards/<vendor>/<board>/board.toml`** (+ `QUIRKS.md`, `fixtures/`), embedded in the binary | ✅ |
| Where OS knowledge lives | `case $PM` in the installer (as built) · ✅ **`distros/<id>/os.toml` + `packages`**, matched against `/etc/os-release` (marker file > `ID` > `ID_LIKE`) | ✅ |
| Device = | one profile per board+OS pair · ✅ **board × OS, described separately**, so any pair works | ✅ |
| Who parses the files | the shell installer (needs a TOML parser in shell) · ✅ **the binary**: `tapkvm-server board env` / `os env` print `KEY='value'` lines the installer evals; tests restrict what a value may contain | ✅ |
| Profile vs probing | profile decides everything · ✅ **probe first** (capture device, encoder, the Wi-Fi interface's driver); the profile holds what can't be probed: overlays, which USB port is device-capable, modules to reload | ✅ |
| Unknown board | refuse · ✅ **`generic/linux`**: USB grabber, detected encoder, no boot changes. Unlisted Raspberry Pis get `raspberrypi/other` | ✅ |
| Unknown or unsuitable OS | best effort (half an install) · ✅ **refuse in step 1 with what is missing** (DietPi, openSUSE, Alpine today); `--force-os` for people porting | ✅ |
| Protected kernel modules | the current board's only · ✅ **common list + the union over every board profile**: a wrong detection can't shorten the list | ✅ |
| Installer layout | one 430-line script · ✅ **`scripts/install/NN-step.sh`**, sourced in order by `setup-pi.sh` (same options, same output) | ✅ |
| Guard against drift | review · ✅ tests: every manifest valid (`deny_unknown_fields`), every fixture detects its own directory, golden snapshots of pipeline text and protected modules, installer run in distro containers | ✅ |

Not done yet: boot configuration for non-Pi boards (`armbian-env`, `extlinux` are named in the schema but not automated), zypper/apk, non-systemd service files.

## D70 — The box's name comes from the router; the hotspot only where the hardware can do it
**Selected by: user** (use the domain the router advertises instead of .local; check for the hotspot feature if the SBC has any Wi-Fi) **+ agent** (how).

| Question | Options | Selected |
|---|---|---|
| Name in links, QR codes, first-run output, Home Assistant, the certificate | always `<host>.local` (as built) · a setting · ✅ **`<host>.<domain the router hands out with DHCP>`** (`lan`, `home.arpa`, …), read from the resolver configuration the network stack writes | ✅ |
| Router advertises no domain | no name · ✅ **fall back to `<host>.local`** (mDNS). mDNS keeps being answered either way: `.local` is a protocol, not a setting, and the apps discover the box with it | ✅ |
| What counts as a domain | anything on the `search` line · ✅ plain host-name labels only, never `local`, never the root placeholder; it ends up in links | ✅ |
| Existing certificates | regenerate with the new name (changes the fingerprint every paired app pinned) · ✅ **leave them**; new installs include the router name. Apps pin the fingerprint, not the name | ✅ |
| Is there a hotspot? | assume yes (as built; fails every 2 minutes on a PC or an Ethernet-only board) · from the board profile · ✅ **probe**: a Wi-Fi interface exists (sysfs) and lists `AP` among its supported modes (`iw`) | ✅ |
| No Wi-Fi / no AP mode | error each time · ✅ **said once** in the log; *Start hotspot* refused with the reason; the Wi-Fi page shows it and disables the form; Security checks: *Setup hotspot* (pass / warn: no way back in over Wi-Fi), and the hotspot-password check is skipped; the installer says it in step 5 | ✅ |
| `iw` missing | block the hotspot · ✅ don't block: unknown is treated as possible | ✅ |

## D71 — Installer preflight: clock, package sources, its own tools; and how the work is staged
**Selected by: user** (the installer checks for the utilities it needs and installs them with brew or apt, whichever is more dependable; NTP sync comes first, since certificates and apt or yum keys may be old or expired; small preflight utilities; all development first, then testing, in two phases) **+ agent** (how).

| Question | Options | Selected |
|---|---|---|
| Tools the installer needs (awk, cmp, hostname, useradd…) | assume they exist (as built; fails half-way on minimal images) · ✅ **check first, install the missing ones** | ✅ |
| With what | Homebrew · ✅ **the system's package manager** (apt, dnf, pacman): signed, updated with the OS, on every architecture. Homebrew has no ARMv6 builds, lives in its own prefix and isn't meant for root. On the *PC* the deploy and smoke scripts only check their tools and print the command (apt/dnf/pacman, `brew` on a Mac): nothing is installed on the owner's computer for them | ✅ |
| Wrong clock on first boot | leave it to the user · ✅ **NTP first** (wait half a minute); if still unsynchronised and more than 10 minutes off, set it from **two web servers that agree** (plain-HTTP `Date:`), never earlier than the build time. Rough and unauthenticated on purpose: it only has to make NTP and HTTPS work again; the server's own time check (D40) takes over | ✅ |
| Expired lists / expired or missing signing keys / old certificates | turn checks off to get through (`--allow-unauthenticated`, `trusted=yes`, `SigLevel = Never`, `--nogpgcheck`) · ✅ **only repairs that keep verification on**: accept signed lists past their age limit, update the distribution's key packages from sources that still verify, re-initialise pacman's keyring, install current CA certificates; otherwise say what failed and how to fix it by hand | ✅ |
| Where the code lives | inside the installer · ✅ **`scripts/preflight/{clock,tools,sources,wifi}.sh`**, each a program of its own (report, or `--fix`) and sourced by the installer; `scripts/preflight.sh` runs all four | ✅ |
| How the remaining work is staged | verify every change fully as it lands (as done until now) · ✅ **Stage A: write everything** (code, tests, design, docs; must compile and pass the fast unit tests) · **Stage B: test and fix feature by feature** (Docker suite, container matrix, devices, browsers). See docs/ROADMAP.md | ✅ |

Written, not yet verified (Stage B, B1): the repairs for a wrong clock and for expired keys have not met a really stale image; the installer was last run through the container matrix before this step existed.

## D72 — External keyboard/mouse adapters for boards without a USB device port
**Selected by: user** (some SBCs lack keyboard and mouse emulation, so support most external adapters, like a Rubber Ducky used for good; keep the RDP proxy in mind; update the server, all clients and the CLI) **+ agent** (which, how).

A Pi 3, a Pi 5 and most PCs can only *host* USB devices, so they can't be the HDMI source's keyboard (D44). A small adapter can: it plugs into the source's USB port and takes orders from TapKVM over a serial line.

| Question | Options | Selected |
|---|---|---|
| Where it fits | a second input path beside D44 · ✅ **under** the existing controller: web page, apps and Remote Desktop all produce the same HID reports; only the last step (where the bytes go) differs. Nothing changes in the clients, the stream protocol, permissions, elevation or the audit trail | ✅ |
| Which adapters first | ✅ **CH9329** UART-to-USB-HID modules/cables (ready-made, a few dollars, documented protocol) · ✅ **TapKVM HID bridge**: a Raspberry Pi Pico with firmware from `firmware/tapkvm-hid-bridge` · ◻️ Arduino Leonardo/Pro Micro, ESP32-S2/S3 (same protocol; firmware not written) · ◻️ Bluetooth HID (pairing with a DVR is rarely possible) | ✅ ×2 |
| Bridge protocol | reuse CH9329's · ✅ own 5-byte-overhead frame whose data is the HID report unchanged (`tapkvm-hid-proto`, `no_std`, used by server *and* firmware, so they can't drift); the bridge shows up as keyboard + absolute pointer + relative mouse with the same report descriptors as the gadget | ✅ |
| Firmware language | Arduino C++ (widest hardware) · ✅ **Rust** (project rule; `rp2040-hal` + `usb-device`), own lockfile outside the workspace | ✅ |
| Serial port access for the unprivileged server | add `tapkvm` to `dialout` (every serial device, group differs per distro) · udev rule (all USB serial devices) · ✅ the root helper hands over **the one chosen port** (`serial_grant`: tty names under `/dev` only, re-checked after following `by-id` links, must be a character device) and again after a re-plug | ✅ |
| Is it there? | nothing · ✅ **probe**: CH9329 `GET_INFO`, bridge ping → what it is and whether the source has configured it; every 5 s while nobody controls, on *Test the adapter*, and `admin kvm test`. No answer is a note, not a failure: one-way wiring (board TX → adapter RX) still works | ✅ |
| Settings | `kvm.adapter` (`gadget` default, `ch9329`, `bridge`), `kvm.serial_port`, `kvm.serial_baud` (empty = 9600 for CH9329, 115200 for the bridge); admin page, `POST /api/kvm`, `admin config set`. Choosing an adapter removes the board's own USB gadget | ✅ |

Written, not tried on hardware (Stage B, B7): no CH9329 module and no Pico have been connected. Verified so far: frame bytes against WCH's protocol document for the keyboard examples, a fake adapter on a pseudo-terminal for both protocols, the firmware compiles for `thumbv6m-none-eabi`.

## D73 — Keyboard layouts for typed text, and macros
**Selected by: user** (full KVM functionality; macros and layouts chosen as the next piece) **+ agent** (how).

| Question | Options | Selected |
|---|---|---|
| Who turns text into key presses | each client (as built: the web page, US layout only) · ✅ **the server**: new stream messages `kvm_text` and `kvm_macro`, answered with `kvm_typed`. One implementation for the web page, the desktop app (*Type clipboard*) and anything later; timing no longer depends on the viewer's connection | ✅ |
| Layouts | US only · ✅ `kvm.layout` = the layout the **source** is set to: `us`, `uk`, `de`, `fr`, `es`, `it` (Windows tables; AltGr, Shift+AltGr and dead keys handled). Live typing is untouched: a pressed key is passed on as its position | ✅ |
| Characters with no key | fail the whole text · ✅ skip them and say which (`kvm_typed.skipped`); in a macro it is an error when saving | ✅ |
| Macro format | JSON steps · recorded key events · ✅ a few lines of text: a key or combination (`Ctrl+Alt+Delete`), `type <text>`, `wait <ms>`, `#` comments. Limits: 50 macros, 200 lines, 4000 characters, 60 s of waiting | ✅ |
| Who may do what | ✅ run: whoever holds control (`kvm.control`), by name · save/delete/read the steps: `security.manage`, elevated · audit: `kvm.macro_save`, `kvm.macro_delete`, `kvm.macro_run` with the **name only** | ✅ |
| Passwords in macros | encrypt them · ✅ **don't store them**: said in the page and the guide; a macro is readable by everyone who may edit settings, and is in backups | ✅ |
| Stopping | ✅ playback checks before every key that the viewer still holds control and that no newer playback started; releasing control or a take-over stops it and releases all keys | ✅ |
| Pace | fixed · ✅ `kvm.type_delay_ms` (0–200, default 10) after every key event | ✅ |
| Command line | ✅ `admin kvm macros [NAME]`, `admin kvm macro-set NAME FILE`, `admin kvm macro-rm NAME`; `admin config set kvm.layout=de` | ✅ |

Written, partly verified (Stage B, B7): unit tests cover the tables' shape, the well-known differences per layout, and typing end to end into the stand-in keyboard device. Only the US table has ever met a real source; the others follow the published Windows layouts and may differ on Linux/macOS sources for a few AltGr and dead-key characters.

**D72 addendum (owner: more Arduino boards than the Nano, and NodeMCU).** A board can be the keyboard only if its main chip has USB. Added: an Arduino sketch (`firmware/arduino/tapkvm_hid_bridge`) for ATmega32U4 (Leonardo, Micro, Pro Micro), SAMD21 (Zero, MKR, Nano 33 IoT) and ESP32-S2/S3 boards, and a `nano-rp2040-connect` build of the Rust firmware. **Cannot work**, and said so in the docs: Uno, Mega, classic Nano, Nano Every, NodeMCU/Wemos (ESP8266) and plain ESP32 boards: their USB socket is wired to a USB-to-serial chip. The sketch is C++ because that is what those boards' toolchain builds; it is the one exception to "Rust only" and has not been compiled here (no Arduino toolchain on the build machine).

## D74 — Virtual media: disk images as a USB drive for the source
**Selected by: user** (full KVM functionality; virtual media chosen as the next piece) **+ agent** (how).

| Question | Options | Selected |
|---|---|---|
| How | a second USB gadget · ✅ a third **function of the same gadget** (keyboard, mouse, mass storage): an empty *removable* drive, so inserting and ejecting never re-plugs the keyboard and mouse. Only with the board's own USB device port; an external adapter (D72) can't | ✅ |
| On by default | ✅ **off** (`kvm.media`, root-only on the command line, elevated in the page): turning it on rebuilds the gadget once | ✅ |
| Which files | any path · ✅ only **regular files in one folder** (`[kvm] media_dir`, default `<data dir>/media`), names ending `.iso`/`.img` from a small character set. The **root helper** checks again (no symlinks, must resolve inside the folder, not empty): the source must never be handed the SD card, a system file or TapKVM's database | ✅ |
| CD-ROM or disk | ✅ `.iso` → CD-ROM by default, anything else → disk; either can be chosen. CD-ROM is always read-only; Linux's CD emulation stops at 2.3 GB, so bigger ISOs go in as a disk | ✅ |
| Writable | never · ✅ only when asked for, with a confirmation: the source then changes the image file | ✅ |
| Getting images there | scp only · ✅ **upload in the page** (streamed to a `.part` file, renamed when complete, exact length required, 200 MB kept free) · also any other way of putting files in the folder | ✅ |
| Permission | part of `kvm.control` · ✅ new **`kvm.media`** (Administrator, System administrator): a machine can be booted from what is inserted. Insert, upload and delete need elevation; looking and ejecting don't | ✅ |
| Audit | ✅ `kvm.media_insert` (name, CD-ROM/disk, read-only/writable; failed attempts too), `kvm.media_eject`, `kvm.media_upload`, `kvm.media_delete` | ✅ |
| Security check | ✅ *Virtual media is off* (warns while on, names the image in the drive) | ✅ |
| Command line | ✅ `admin kvm media`, `admin kvm media-insert NAME [--disk] [--writable]`, `admin kvm media-eject` | ✅ |

Written, not tried on hardware (Stage B, B7): the configfs steps are tested against a directory standing in for configfs; no source has ever seen the drive. Open: whether the service sandbox lets the server read the drive's state from configfs on a real device; behaviour when the gadget is rebuilt with an image inserted (it comes back empty).

## D75 — Power control of the source: Wake-on-LAN, power and reset buttons, power LED
**Selected by: user** (full KVM functionality; power control chosen next; other KVM projects can serve as inspiration) **+ agent** (how).

The feature set follows what IP-KVM projects call ATX control (short press, long press, reset, power LED) plus Wake-on-LAN. Design only: no code was taken from them.

| Question | Options | Selected |
|---|---|---|
| Without wiring | ✅ **Wake-on-LAN** from the server itself (a UDP broadcast needs no privilege): MAC address in `power.wol_mac`, sent three times to port 9 | ✅ |
| Buttons | relay board with its own protocol · USB relay · ✅ a **GPIO line** of this board through an optocoupler or relay across the source's power-switch / reset header. Short press (300 ms), long press = forced off (6 s), reset press; lengths are settings | ✅ |
| Is it on | ✅ a GPIO **input** from the source's power-LED header (optional; without it the state is "unknown") | ✅ |
| How pins are driven | sysfs GPIO (removed from newer kernels) · calling `gpioset` (extra package, two incompatible versions) · ✅ the kernel's **GPIO character device** (uAPI v2, Linux 5.10+) directly: same on every board, no extra program or library | ✅ |
| Who drives them | the server (would need the gpio group, which differs per OS) · ✅ the **root helper**, one request per press or read; it checks chip name (`gpiochipN`, never a path), line number and press length (20 ms–15 s) again. A line is requested only for the press and released; a line in use by anything else is refused by the kernel | ✅ |
| Permission | part of `kvm.control` · ✅ new **`power.control`** (Operator, System administrator, Administrator). *Force off* and *Reset* need elevation; wiring settings need `security.manage` and elevation | ✅ |
| Apps | ✅ stream messages `power` / `power_result`: wake and short press only, never on an unencrypted link; the desktop app has a *Power* menu. Forced off and reset stay in the admin page and command line | ✅ |
| Audit | ✅ `power.wake`, `power.press`, `power.force_off`, `power.reset` (failed attempts too), `power.settings` | ✅ |
| Automatic actions | ✅ **none**: TapKVM never presses a button on its own | ✅ |
| Command line | ✅ `admin power status|wake|press|force-off|reset` (root only, needs the running server) | ✅ |

Written, not tried on hardware (Stage B, B7). Unit-tested: the magic packet and that it is sent, MAC parsing, the kernel struct sizes and ioctl numbers, the helper's refusals, the API with a pretend helper. Open: the level of a released pin between presses differs per board (wire so that floating or low means "not pressed"; docs/HARDWARE.md); Pi 5 GPIO chip numbering changed between kernels (the page lists the chips it finds); the phone apps have no power buttons yet.

## D76 — Serial console of the source in the admin page
**Selected by: user** (full KVM functionality; the serial console chosen next) **+ agent** (how).

| Question | Options | Selected |
|---|---|---|
| What | ✅ the source's **serial text console** (boot loader, kernel messages, login prompt) in the web terminal's window (D66); works when HDMI shows nothing | ✅ |
| Connection | ✅ any serial device on this board: a USB-serial cable or the board's UART pins. Same path rule as the keyboard/mouse adapters (D72): a tty under `/dev`, checked again after resolving links. Must not be the port such an adapter is using | ✅ |
| Who opens the port | the root helper streaming it (like the web terminal's shell) · ✅ **the unprivileged server**, after the helper grants it that one port (`serial_grant`, already there for D72). No new helper code, no extra process | ✅ |
| On by default | ✅ **off** (`console.enabled`, `console.port`, `console.baud` 9600–115200, 8N1); changing them needs `security.manage` and elevation | ✅ |
| Permission | `kvm.control` · `terminal.use` · ✅ new **`console.use`** (System administrator, Administrator), always elevated. Not Operator: a serial console can reach the boot loader | ✅ |
| Opening | ✅ like the web terminal: single-use 60 s token for an elevated session, WebSocket authenticates with it first; a wrong token counts against the address | ✅ |
| How many | ✅ **one at a time**: a serial line has one screen | ✅ |
| Ends | ✅ with the admin-page session, permission removed, settings changed or turned off, 15 minutes without typing, session limit, cable unplugged | ✅ |
| Audit | ✅ `console.settings`, `console.open` (failed too), `console.close` (duration, byte counts). **Content is not recorded**: it contains passwords | ✅ |
| Extras | ✅ *Send break* (SysRq on Linux, boot monitor on some machines) | ✅ |
| Security check | ✅ *Serial console is off* (warns while on) | ✅ |
| Command line | an `admin console` session · ✅ settings only (`admin config set console.…`): someone with a root shell on the device can use any serial program directly | ✅ |

Written, not tried on hardware (Stage B, B7). Unit-tested with a pseudo-terminal in place of the cable (bytes both ways, raw mode), the settings rules, the API. Open: hardware flow control is off and not configurable; speeds above 115200 are not offered; no scrollback is kept between sessions (what the source printed while nobody was connected is lost).

## D77 — Small remote-control helpers: keep-awake, screenshot, clipboard; licence
**Selected by: user** (full KVM; MIT license) **+ agent** (how).

| Question | Options | Selected |
|---|---|---|
| Keep the source awake | ✅ `kvm.jiggle_secs` (0 = off, default): every N seconds the server moves the mouse by the smallest step and back, **only while nobody is controlling**. Relative mode: one count right, one left. Absolute mode: a thousandth of the width and back to the last known position | ✅ |
| Screenshot | decode on the server (a decoder on the device, against the small-footprint rule) · ✅ **where the picture already is decoded**: the admin page's *Snapshot (PNG)* (already there) and a new **Screenshot** button in the desktop app (saved to Pictures/TapKVM) | ✅ |
| Clipboard | ✅ your clipboard → the source is *paste as typing* (D73: paste in the page, *Type clipboard* in the app). The source's clipboard → you is not possible over HDMI and USB keyboard; nothing is pretended | ✅ |
| Licence | GPL-3.0 · ✅ **MIT** (`LICENSE` in the repo root, "The TapKVM authors") | ✅ |

Written, not tried on hardware (Stage B, B7): whether a one-count movement is enough to keep a given source awake varies; the interval is a setting for that reason.

## D78 — Dashboard statistics: sampled only while somebody looks
**Selected by: user** (an info screen with board stats like the TrueNAS dashboard; keep the running footprint small) **+ agent** (how).

| Question | Options | Selected |
|---|---|---|
| Source | a metrics daemon or library · ✅ `/proc` and `/sys` read by the server itself: no extra process, no new dependency, same on every board | ✅ |
| What | ✅ CPU total and per core, load, memory and swap, temperature, network bytes per second per interface, storage (system, and the data directory when it is on another filesystem), the server's own memory, viewers; plus model, board profile, OS, kernel, architecture, CPU name | ✅ |
| History | none · a database table (SD-card writes) · ✅ **in memory**: one sample every 5 s, 12 minutes kept | ✅ |
| Cost when nobody looks | always sampling · ✅ **nothing**: a request to `GET /api/system/stats` keeps the sampler awake for 90 s; after 15 minutes without one the history is dropped | ✅ |
| Permission | ✅ `dashboard.view` | ✅ |

The page that draws this (and the TrueNAS-inspired layout) is ROADMAP 4.2 onwards; this entry is the data side (4.1). Written; the numbers have not been compared against a real board's tools yet (Stage B, B15).

## D79 — Admin page layout: sidebar, top bar, system widgets on the dashboard
**Selected by: user** (a TrueNAS-inspired design; a somewhat better GUI without a generic AI look; an info screen with board stats like the TrueNAS dashboard) **+ agent** (how). Supersedes the tab row of D25 (the pages and their ids are unchanged).

| Question | Options | Selected |
|---|---|---|
| Navigation | tab row under the header (before) · ✅ a **dark sidebar** with an icon and a label per section, the current one marked; on phones it is a drawer opened from a menu button, closed by picking a section, tapping outside or Escape | ✅ |
| Top bar | ✅ slim: menu button (phones), the page's title, elevated-mode badge and *Lock*, user, *Password* (in the drawer on phones), *Sign out* | ✅ |
| Dashboard | ✅ a first row of **system widgets** fed by `/api/system/stats` (D78): *System* (name, model, processor, OS, kernel, TapKVM version and board profile), *CPU* (percent, load, temperature, graph, a meter per core), *Memory* (percent, graph, swap, TapKVM's own use), *Network traffic* (a graph per interface that carries traffic, in and out on one scale), *Storage* (a meter per filesystem), *Health* (power flags, uptimes, TLS fingerprint, clock). The existing cards follow | ✅ |
| Graphs | a chart library · canvas · ✅ **hand-written SVG**: one polyline and one filled polygon per graph, points computed by a tested helper in `web/pure.js`. No dependency, nothing to load, works with the strict CSP | ✅ |
| Look | ✅ the existing cards, colours and type; flat, no gradients or decoration. One accent colour, amber and red only for meters at 75 % and 90 % | ✅ |
| Icons | an icon font or set · ✅ eight small inline SVG outlines drawn for this page | ✅ |
| Cost | ✅ the widgets ask every 5 s only while the dashboard is the open page; the server samples only while asked (D78) | ✅ |

Looked at in a browser against the local test server at 1280 px and at phone width: no console errors from the page, no sideways overflow, drawer opens and closes. **Not done yet** (ROADMAP 4.2, 4.4, 4.6, 4.7): a light/dark switch, splitting `app.js` into modules, breaking *Settings* and *System* into sub-pages, removing `'unsafe-inline'` from the style policy. Not checked: the other pages one by one at phone width, a tablet, a real board's numbers, keyboard-only use of the drawer.

## D80 — Admin page: sub-pages for Settings and System, light/dark switch
**Selected by: user** (finish the redesign) **+ agent** (how). Continues D79.

| Question | Options | Selected |
|---|---|---|
| Long pages | leave *Settings* (18 cards) and *System* (13) as one scroll · tabs inside the page · ✅ **sub-pages listed under the section in the sidebar** while it is open, as TrueNAS does. *Settings*: Security, Video & audio, Remote control, Network, Integrations, Device. *System*: Terminal & packages, Linux users & SSH, Storage & backup, Maintenance | ✅ |
| How | separate HTML per sub-page · ✅ each card carries `data-sub`; the address is `#settings/remote`; a bare `#settings` is its first sub-page, so old links keep working. Switching sub-pages only shows other cards: nothing is fetched again. A test checks every card has a sub-page and every sub-page has cards | ✅ |
| Theme | follow the device only (before) · ✅ **Automatic / Light / Dark**, a button at the bottom of the sidebar, remembered in that browser. A small script in the page head applies it before the first paint | ✅ |
| Our own inline styles | ✅ removed (signal bars, two spots in the Home Assistant help) | ✅ |
| Style policy without `'unsafe-inline'` (ROADMAP 4.7) | now · ✅ **not yet**: the terminal component (xterm.js) adds a style element at run time, which a strict policy would block; it needs a nonce or a hash and a test in a browser with the terminal open | ◻️ open |
| `app.js` as modules per page (ROADMAP 4.4) | now · ✅ **not yet**: a mechanical split of 1,900 lines that the unit tests can't check; better done during the browser test pass (Stage B, B15), page by page | ◻️ open |

Looked at in a browser against the local test server at 1280 px, 768 px and 375 px: sub-pages show the right cards, titles follow, the drawer closes on picking one, the theme button cycles and is remembered, no sideways overflow. Not checked: every sub-page at every width, the setup (hotspot) page in dark mode, keyboard-only use.

## D81 — Wi-Fi passwords off the command line; TapKVM's own data out of the file manager
**Selected by: agent** (security review items N2 and the separation-of-duties note; the owner said to write the remaining security items). The file-manager half takes the stricter of the two options that were open; say so if the other is wanted.

| Question | Options | Selected |
|---|---|---|
| Wi-Fi and hotspot passwords | `nmcli … password <psk>` (before: readable in the process list for up to 45 s) · a D-Bus client (a new dependency) · ✅ **a NetworkManager keyfile**: the root helper writes the profile to `/etc/NetworkManager/system-connections/tapkvm-<uuid>.nmconnection` (root, 0600), then `nmcli connection load <file>` and `connection up uuid <uuid>`. nmcli sees a path and a UUID only | ✅ |
| Kind of network | ✅ from the scan: WPA3-only → `sae`, everything else with a password → `wpa-psk` (covers WPA2 and WPA2/WPA3); a network the scan didn't see is taken as WPA2. WEP and enterprise networks are left to nmcli's own command | ✅ |
| If NetworkManager won't take the file | fail · ✅ **fall back to the old command and log a warning** ("handed … on the command line"). On a headless device Wi-Fi setup is the lifeline; the warning makes the weaker path visible | ✅ |
| A failed join | (before) delete the profile of that name, which could be an older working one · ✅ delete only the profile this join created; after a successful join, older profiles of the same name go | ✅ |
| Hotspot | ✅ same keyfile route; WPA2 with AES only (`proto=rsn`, `pairwise=ccmp`) | ✅ |
| File manager and TapKVM's own data | document the exception · ✅ **out of reach**: the data folder (database with password hashes, authenticator secrets and the audit trail; TLS keys), `/etc/tapkvm`, the hotspot password file and the first-run credentials file can't be listed, read, written, renamed or deleted, also not through a symlink. Folders that hold them (`/etc`, `/var/lib`) can't be moved or deleted, and are archived without them. The disk-image folder and app downloads stay reachable. Backups remain the way to copy the data | ✅ |
| Where it is enforced | in the web server · ✅ **in the root helper**, which is what touches the files | ✅ |
| Limits, stated | the web terminal runs a real shell and is not covered (it is its own permission and security check); a person with a root shell is not held back by this | ✅ |

Checked: unit tests (keyfile text, escaping, key management, private file mode; sealed paths, symlinks, archives with the real `tar`), and the keyfile format against NetworkManager 1.54's own parser (`nmcli --offline`). **Not checked:** a real join or hotspot on a device (TEST-PLAN B11), WPA3-only networks, NetworkManager with netplan.

## D82 — Default-password checks; a reset option in the installer
**Selected by: user** (a check for default passwords in the SOC 2 suite; reset everything on the Pi too, with a clean redeploy) **+ agent** (how).

| Question | Options | Selected |
|---|---|---|
| Which default passwords | ✅ three checks on the Security checks page: the **setup hotspot's** (existed, D53), **Linux accounts** (new), the **first admin password file** (new) | ✅ |
| Linux accounts | compare hashes against a table · ✅ the root helper reads `/etc/shadow` and tries a short list of passwords that images ship with (raspberry, orangepi, 1234, …) plus each account's own name, using **the system's own `crypt`** (through perl), so every hash format the system uses works, yescrypt included. An account with no password at all fails outright. Locked accounts are skipped | ✅ |
| What is reported | ✅ account names only, never the password that matched. Hashes and candidates go to the helper process on standard input, never a command line | ✅ |
| Cost | ✅ the answer is kept until `/etc/shadow` changes; the first look after a change can take some seconds on a small board | ✅ |
| No perl on the system | ✅ accounts without a password are still found; the rest shows as *unknown*, not as passed | ✅ |
| First admin password | ✅ a warning while `/root/tapkvm-admin-credentials.txt` still exists, with what to do (change the password, delete the file). No fix button: removing it before the password is noted would lock the owner out of the page | ✅ |
| Reset | reflash the card · ✅ **`setup-pi.sh --reset`** (`scripts/install/12-reset.sh`): removes TapKVM's data folder, `/etc/tapkvm`, the first-run file and the hotspot profile, then installs as new. Asks to type RESET; without a terminal it needs `--yes --reset-confirmed`. Refuses if something is mounted inside the data folder. Keeps the OS, packages, boot configuration, Linux accounts and the saved Wi-Fi networks | ✅ |
| Found on the way | the deploy script copied build trees and caches (about 4 GB) to the device on every run; it now copies only what the installer needs | ✅ fixed |

Checked: unit tests (shadow parsing; real `crypt` with SHA-512 hashes; the three states of each check). **Not checked yet:** yescrypt hashes on a device, the time the first look takes on a Pi Zero.

## D83 — The first admin account: random name, and a check that its password was changed
**Selected by: user** (a random initial user too, 6 lowercase letters and digits, since admin is easy to guess; a check for the initial password).

| Question | Options | Selected |
|---|---|---|
| Name of the first admin | `admin` (before) · ✅ **random per install: six lowercase letters and digits, starting with a letter**, written to the first-run credentials file next to the password. `--admin-user NAME` still names it explicitly | ✅ |
| Existing installs | rename `admin` · ✅ left as they are: an update never renames or creates accounts. The new check below points the name out | ✅ |
| Was the generated password changed? | ask the owner · ✅ `init` stores which account it made and a **mark** of the generated password (a hash of the stored password hash: reveals nothing, differs after any change). Check *First admin password was changed* fails while the account's current hash still matches | ✅ |
| Obvious names | ✅ check *Administrator names aren't the obvious ones*: a warning for admin, administrator, root, user, tapkvm, pi, test, guest among the accounts that can change security or users | ✅ |
| `admin login-code` without a name (development builds) | default `admin` (before) · ✅ the account `init` created | ✅ |

Security checks are 31 with these two. Checked: unit tests (name shape, the mark before and after a password change, both checks). Not checked yet: a fresh install on a device.

---

## D84 — Firewall: only what is switched on is reachable; more Fix buttons
**Selected by: user** (install a firewall that blocks other ports, with easy rule management; ports open and close automatically with what is enabled; the SOC 2 suite checks them too, with as many Fix buttons as possible; pick the best firewall for the distribution and architecture).

| Question | Options | Selected |
|---|---|---|
| Which firewall | ufw · firewalld · ✅ **our own nftables table** (`inet tapkvm`, input chain, drop by default), written by the root helper. The same ruleset on every distribution and architecture, no extra daemon, and nothing of the distribution's own firewall is edited | ✅ |
| Kernel without nftables (some vendor kernels) | none · ✅ **iptables fallback**: the same rules as our own chain `TapKVM-INPUT`, IPv4 and IPv6. The helper picks by what answers, not by distribution name | ✅ |
| Neither tool present | ✅ the check fails with a Fix that installs `nftables` through the system's package manager (apt, dnf, pacman); the installer's package lists now include it | ✅ |
| What is open | ✅ always: replies, loopback, ping/ICMPv6, DHCP, mDNS, **SSH on sshd's real port**, the admin page (and its redirect port). While enabled only: Remote Desktop, the camera stream (RTSP), unencrypted video. On the Wi-Fi interface: DNS, DHCP and the setup page for the hotspot. Plus the owner's rules | ✅ |
| Follows the features | ✅ a background task compares the settings with what is applied every 10 s and re-applies on a difference; every 5 minutes it also checks the table still exists | ✅ |
| Owner's rules | ✅ port, tcp/udp, optional source address or network, a note. At most 64. Page: *Settings → Network → Firewall*; command line: `admin firewall status|on|off|allow|deny` | ✅ |
| Lock-out | ✅ SSH and the admin page are not rules and can't be removed. A change made by a person is **undone by the helper after 60 s** unless the page (or the person at the command line) confirms over the network; the settings are stored at that confirmation | ✅ |
| After a reboot | distribution persistence (differs per distribution) · ✅ the helper saves what is applied in `/etc/tapkvm/firewall.json` and restores it when it starts, before the server asks | ✅ |
| Default | on · ✅ **off** until the owner turns it on (page, Fix button or command line); the check *Firewall filters incoming connections* now **fails** while no input filter is in force | ✅ |
| Another firewall manager running (ufw, firewalld) | ✅ left alone; the page says its rules apply as well | ✅ |
| Permission and audit | ✅ `security.manage`, elevated to change; `firewall.change` and `firewall.confirm` in the audit trail; command-line changes are root-only | ✅ |
| Injection | ✅ every value in the ruleset is typed (port number, parsed address) or filtered (the note: letters, digits and ` ._-:/`); the helper validates again; the text reaches `nft`/`iptables-restore` on standard input | ✅ |

**Fix buttons.** New: turn the firewall on, install nftables, turn off Remote Desktop / virtual media / the serial console / the web terminal, put sign-in limits back to the defaults, remove the first-run password file (only once that password was changed). Automatic updates can now be turned on from the page on Fedora too (dnf-automatic timer). Package installs behind Fix buttons go through one function that knows apt, dnf and pacman. A new test keeps the fixes the page offers and the ones the API accepts identical; it found that *turn off unencrypted video* was offered but refused.

**Deliberately without a Fix button:** default Linux passwords, the first admin password, obvious admin names, authenticators, the hotspot password (each needs a secret only the owner can choose); passwordless sudo (could lock the owner out of root; *Linux users* has the switch); backups and alerts (need a destination).

Checked: unit tests (ruleset text for both tools, validation, the checks and their fixes), and the generated nftables ruleset with `nft --check`. **Not checked yet:** applying on a device, the undo timer on a real network, the iptables path on a kernel without nftables, Fedora's automatic updates.

---

## D85 — Service account `tapkvm`; the deployed copy is not in the login account's home
**Selected by: user** (a tapkvm user with a random unused UID and GID to deploy under, separate from the login user and with login disabled; what needs root keeps running as root, as before).

| Question | Options | Selected |
|---|---|---|
| Name | `tapkvm` (before) · ✅ **`tapkvm`**, user and group. One constant in the server (`config::SERVICE_USER`), one variable in the installer (`TAPKVM_USER`), and a test that they and the systemd unit agree | ✅ |
| Ids | first free system id (before) · ✅ **a random free id from the system range** (`SYS_UID_MIN`–`SYS_UID_MAX`), the same number for user and group | ✅ |
| Login | ✅ none: no password (locked), shell `nologin`, home `/var/lib/tapkvm` (its data folder), no SSH keys. The installer re-applies the lock and the shell on every run | ✅ |
| Existing installs | delete and recreate · ✅ **renamed in place** (`usermod -l`, `groupmod -n`): same ids, so every file keeps its owner | ✅ |
| What runs as it | ✅ the server. Everything that needs root still goes through the root helper, unchanged | ✅ |
| Where the deploy script puts the project | the login account's home (before) · the service account's home · ✅ **`/opt/tapkvm/src`, owned by root**, copied with `sudo rsync`. Root runs the installer from that copy, so neither the login account nor the service account may be able to change it. Without passwordless sudo over SSH the old place is used, and the script says so | ✅ |

Checked: unit tests (the name is the same in the server, the unit, the installer and the udev rule); the id picker and shell lookup on the development PC. **Not checked yet:** the rename on the Pi, a fresh install on each distribution, the `/opt` copy.

---

## D86 — Homebrew as a second source for installer tools; systems where NetworkManager isn't in charge
**Selected by: user** (if utilities fail to install, fall back to Homebrew, with locked versions so a wrong version is not installed, and a routine to update Homebrew; tools such as nmcli may be missing too, so cover those).

| Question | Options | Selected |
|---|---|---|
| Order | Homebrew first · ✅ **the system's package manager first, always**; Homebrew only for a tool it could not provide | ✅ |
| Consent | automatic · ✅ **opt-in**: `setup-pi.sh --allow-brew` (or `TAPKVM_ALLOW_BREW=1`). It downloads software the distribution did not vet, so the owner says yes once | ✅ |
| Where it can work | ✅ x86-64 and 64-bit ARM with glibc, with git and curl present. **Not** 32-bit ARM (Pi Zero W, 32-bit Pi OS) or RISC-V: Homebrew has no builds there, and the script says so instead of trying | ✅ |
| Running it | as root (Homebrew refuses) · ✅ its own account `linuxbrew`: no password, no login shell | ✅ |
| Homebrew's own version | pinned · ✅ **newest release** (1.0.15, selected by: user, always the latest): the highest x.y.z release tag, looked up on every setup and update; never the development branch or a pre-release. Before 1.0.15 a pinned tag and commit, which also held updates back | ✅ |
| Tool versions | exact pins (Homebrew serves only the current version of a formula) · ✅ **`brew.lock`: formula and the oldest version TapKVM works with**, checked after installing; older is refused | ✅ |
| Which tools | anything · ✅ only those in `brew.lock` (awk, cmp, tar, ip, nft, jq, curl, rsync, ffmpeg). Not getent, useradd, systemd, NetworkManager: a second copy of those would manage nothing | ✅ |
| How a tool is used | Homebrew's bin on PATH · ✅ one link per tool in `/usr/local/bin`, never over a tool of the system's own | ✅ |
| Update routine | `brew update` (moves to whatever is newest) · ✅ `sudo scripts/preflight/brew.sh --update`: Homebrew moves only to the release TapKVM pins, then the formulas TapKVM took are upgraded and checked against their floors again | ✅ |
| NetworkManager missing or not running the network | install and switch (can cut the device off) · ✅ **leave the network alone**: the root helper turns Wi-Fi setup, the hotspot and repairs off with a warning event; everything else works. The installer switches only from dhcpcd (older Raspberry Pi OS), as before, and explains itself where systemd-networkd, ifupdown or connman is in charge | ✅ |

Checked: in an Ubuntu 24.04 container: refusal without permission, setup at the pinned commit, the locked account, a tool installed and linked (jq 1.8.2), a tool not in the lock refused, the update routine. **Not checked:** 64-bit ARM, a floor actually refusing a too-old formula on a real system (unit-level only), the installer on a system run by systemd-networkd or ifupdown.

---

## D87 — Review against the bugs IP-KVMs and BMCs are known for
**Selected by: user** (research the bugs a project of this kind tends to have, especially security ones, and make sure we have none of them).

A read-only review of the server, root helper, admin page, client and installer against the classes found in products of this kind (missing sign-in on stream or WebSocket routes, cross-site requests, default credentials, command injection from settings, path traversal in file and image handling, XSS from network-supplied names, unsigned updates, secrets in logs or process lists, what the root helper will do for a compromised server, clock trust, denial of service). **No missing sign-in, injection, traversal or XSS was found.** What was found, and what was done:

| # | Finding | Decision |
|---|---|---|
| 1 | The HTTPS clock check asked again **without** certificate checking after any certificate error, so someone on the network path could move the clock forward with a self-signed certificate | ✅ fixed: only the two errors a wrong clock causes (not yet valid, expired) allow it |
| 2 | Remote Desktop: a connection dropped before sign-in left a task that became an extra viewer (and took remote control) at the next real sign-in; enough of them filled the viewer limit | ✅ fixed: the wait for a sign-in ends after 120 s or when a newer connection starts |
| 3 | Desktop app on the unencrypted video link believed "you have control" from the network and would then have sent keys in clear | ✅ fixed: over that link the app never sends keys, mouse, text, macros or power, and ignores what it is told about them |
| 4 | Remote Desktop kept remote control after the permission was removed | ✅ fixed: re-checked every 5 s, like the apps |
| 5 | The root helper packed **any path** the server named into a backup or diagnostics download | ✅ fixed: only a plain `.db`/`.txt` file directly in the server's runtime folder; links refused |
| 6 | That runtime folder (database snapshots, the alert mailer's settings) was readable through the file manager | ✅ fixed: sealed like the data folder |
| 7 | Home Assistant: turning *allow control* off could be missed until the MQTT session reconnected | ✅ fixed: read when each command arrives |
| 8 | Fixed file names in `/tmp` used by the installer and the hardware check as root | ✅ fixed: `mktemp` |
| 9 | The hotspot password file kept wider permissions if it already existed; the app's token file was readable for an instant while being saved | ✅ fixed: 0600 before anything is written |
| 10 | An update is an uploaded binary, run and installed by root without a signature | recorded as a known limitation (needs a signing key the project doesn't have yet; an elevated admin with the update permission is required) |
| 11 | The root helper's systemd unit has no sandboxing | recorded; to be done with testing on a device, since a wrong directive breaks Wi-Fi setup or the firewall |
| 12 | Old images: `--fix` accepts package lists past their validity date (signatures still checked) and can set the clock from plain HTTP | kept, as asked for old images; only in `--fix`, said on screen; recorded |
| 13 | One address can hold the single Remote Desktop pre-sign-in slot; a few addresses the camera stream's | recorded (local network only, both off by default) |
| 14 | App: `--password` on the command line is visible to other accounts; the password prompt shows what is typed | recorded; prefer pairing codes |

Checked: unit tests for 1, 3 and 5; the others by reading and the existing suites. **Not checked:** any of it against a live attack, or on a device.

---

## D88 — The same shell on every device: bash, zsh, Oh My Zsh
**Selected by: user** (install zsh as the default shell for all users, with Oh My Zsh and common plugins; install bash too if missing; install the shells and Oh My Zsh in the preflight scripts at deploy time; keep the environment as similar as possible everywhere, the way Docker does, since we run on many architectures, OSes, distributions and SBCs)

- **Where:** `scripts/preflight/shells.sh`. It runs on its own (report, or `--fix`), from `scripts/preflight.sh`, and as installer step 6b (`scripts/install/65-shell.sh`) on every install and update. `--no-zsh` leaves shells alone.
- **bash and zsh** (and git, to fetch the rest) come from the system's package manager. The deploy script also installs bash first, in plain `sh`, on a device without it, because the installer is a bash script.
- **Oh My Zsh and the two plugins** (zsh-autosuggestions, zsh-syntax-highlighting) are fetched with git, the newest commit of each default branch, on every install and update, into `/usr/share/oh-my-zsh`, owned by root and read-only for everyone else. Never `curl … | sh`, and Oh My Zsh's own auto-update is off (it can't write there). Changed in 1.0.15 (selected by: user, no pinning of Oh My Zsh, its plugins or zsh versions; always the latest): they were pinned to commits before. With no network, what is installed stays.
- **Same everywhere:** the plugins are not taken from the distributions, whose versions and file locations differ. Every device gets the newest versions in the same place and the same `~/.zshrc` (theme robbyrussell; plugins git, sudo, history, colored-man-pages, command-not-found, extract, z, zsh-autosuggestions, zsh-syntax-highlighting).
- **Who:** root and every person's account (uid 1000 and up with a real shell) get zsh as login shell, and a `~/.zshrc` if they don't have one; an existing one is never overwritten. New accounts get zsh and the same file through `/etc/default/useradd`, `/etc/adduser.conf` and `/etc/skel`; accounts created in the admin page too. TapKVM's service account and other system accounts keep their no-login shell.
- **Principle** (applies beyond shells): every TapKVM device should look the same whatever the board, architecture or distribution. Pin versions, use the same paths, and don't depend on where one distribution puts things.

Checked: in containers (Debian 13, Ubuntu 26.04 and 24.04, Fedora 41, Arch): packages, Oh My Zsh and plugins installed, root and a test account switched to zsh, and a login shell loading Oh My Zsh with all nine plugins. **Not checked:** on a device, and with no network (it warns and leaves zsh without Oh My Zsh).

---

## D89 — Updates: one signed package with everything, applied with a way back
**Selected by: user** (on the old *Server update* card: a way to update the project is needed; that card alone is not enough)

Uploading a bare `tapkvm-server` binary updated only the server: not the installer, the service files, the board and OS profiles or the shell setup that come with a new version, and it was unsigned (D87 #10).

- **The package** (`.tapkvmpkg`, crate `crates/tapkvm-pkg`): gzip of a header, a JSON manifest (version, target, time, commit, key id, and each file's path, size, SHA-256, mode), an Ed25519 signature over header + manifest, then the files. One signature covers every byte. Made by `cargo xtask bundle --target TRIPLE`; it holds `bin/tapkvm-server` and `src/` (scripts, deploy, boards, distros, docs, README, LICENSE, CHANGELOG).
- **Keys:** `cargo xtask release-key` writes the private key to `~/.config/tapkvm/release-key.pk8` (0600, never in the repository) and the public key to `deploy/update-keys/tapkvm-release-<id>.pub`. The installer copies those to `/etc/tapkvm/update-keys/`; a device accepts only packages signed by one of them. Anyone building TapKVM themselves makes their own key the same way.
- **Checks before anything is used:** signature (before the manifest is even parsed), format, paths (relative; letters, digits, `._-+@` only; no `..`), modes 644/755 only, sizes, every file's SHA-256 while it is written, nothing after the last file, the CPU type, and not older than the running version unless `--allow-downgrade` is given on the command line.
- **Applying:**
  1. The package is unpacked into `/opt/tapkvm/releases/<version>-<created>-<n>/`.
  2. A copy of the database is kept in the release being left.
  3. That release's own `scripts/update-apply.sh` runs as a separate systemd job, so it survives the services restarting. It runs the new release's installer and waits up to 2 minutes for TapKVM to answer.
  4. On success the new release becomes `current` and the one left becomes `previous`. Older releases are removed.
  5. On failure the database copy is put back and the previous release is reinstalled.
- **Going back by hand** (page or `admin update rollback`): the previous release and the database as it was when we left it. Changes made since are lost, except audit entries.
- **No audit entry is lost:** whoever replaces the database (going back, or a backup restore) keeps the replaced file as `tapkvm.db.before-restore`. At start the server appends its later audit entries again, marked with their original time, plus a `db.restored` entry, so the hash chain stays valid.
- **Found and fixed on the way:** a database put back from a copy was rejected at start, because its checksum file and previous generation still described the newer database. TapKVM then quietly loaded a recent generation of the newer database, so **backup restores did not restore the database**. Restores now drop those files first (`db::forget_generations`), with a test.
- **Where:** `crates/tapkvm-pkg` (format, 8 tests: tampering, wrong key, unsafe paths, setuid, truncated, extra data, not a package); `src/update.rs` (stage, begin, rollback, status; root only); `src/api/update.rs`; `scripts/update-apply.sh`; `admin update status|apply|rollback|keys`; *System → Maintenance → Update TapKVM*. The bare-binary upload (`/api/system/update`) and the old update-check script in `deploy/` are gone.
- **Security:** release folders (database copies) and update logs are sealed from the file manager (D81). `--reset` removes them. The applying job's log hides lines mentioning a password.

Checked: unit tests (package format; target and version rules; stale-update detection; log redaction; restore loads the copy; audit carry-over keeps the chain valid); build. **Not checked yet:** a real update and rollback on a device.

---

## D90 — Versioned releases: one command, one version, every package kind
**Selected by: user** (a build and release system for different platforms and formats, such as .deb and .rpm, across OSes and architectures; the build and release system is versioned)

- **One version:** SemVer in `Cargo.toml`. Binaries, packages, file names, the tag `v<version>` and the CHANGELOG section all follow it. Pre-releases sort first in every format (`~rc.1` for deb, `Release: 0.rc.1` for rpm). Rules for MAJOR, MINOR and PATCH are in docs/RELEASING.md.
- **The release is versioned too:** `RELEASE.json` has `release_format` (1), and update packages have their own format number, so tools can refuse what they don't know.
- **`scripts/release.sh`:**
  - `status`;
  - `bump X.Y.Z`: version, lock file and CHANGELOG section; local commit and tag;
  - `build [--snapshot]`: every target, then per target an update package, .deb, .rpm and the headless client. Once per release: SBOM, notes, `RELEASE.json`, `SHA256SUMS` signed with the D89 key;
  - `verify DIR`.
- **A real release is only built from a clean tree whose HEAD is the tag,** so it can be rebuilt from the tag. File times come from the commit.
- **Same files in every package:** `cargo xtask release-tree` writes the installer tree that update packages carry, and the .deb and .rpm install it into `/usr/share/tapkvm`.
  - **Found on the way:** the .deb still shipped only the top-level `setup-pi.sh`. Since the installer was split into steps with board and OS profiles (D83), installing from a .deb would have failed.
  - Both install tests now check the complete tree. The deb test's `--help` check also matched an old heading and is fixed.
- **.rpm** (new): `packaging/rpm/*.spec.in`, `package.sh rpm` / `verify-rpm`. rpmbuild runs from a reusable pinned builder image (`docker/rpm.Dockerfile`) with time limits: a stalled Fedora mirror once hung a build for 20 minutes.
- **Detached signatures:** `tapkvm-pkg` gained `Key::sign` / `verify_detached` (test: changed text and another key are refused); `cargo xtask sign` / `verify-sig`.
- **CI:** the `cross` job builds .deb and .rpm and runs both install tests. On a tag it builds the signed folder, with the key from the `TAPKVM_RELEASE_KEY_B64` secret, and publishes it with its notes. CI has never run: no remote yet.

Checked: tapkvm-pkg tests (9); `release-tree`, `sign`, `verify-sig` (good and changed file); `release.sh status`; .deb and .rpm build for amd64 and their install tests (see CHANGELOG for results). **Not checked yet:** a full `release.sh build` over every target, and CI.

---

## D91 — rpm distributions: Enterprise Linux, openSUSE, yum
**Selected by: user** (support RPM distributions if not yet supported, with installers using yum or dnf as needed; AlmaLinux 9 and 10 too)

- **Enterprise Linux profile** (`distros/el`): Rocky, AlmaLinux, RHEL, CentOS Stream and Oracle Linux by ID, other RHEL rebuilds by ID_LIKE. Until now they fell into Fedora's profile through `ID_LIKE=rhel`, whose package list doesn't fit them. Fedora's profile now matches Fedora and its derivatives only.
- **EPEL:** GStreamer's extra plugins, v4l-utils and lynis come from EPEL. A new profile field `extra_repos = ["epel"]` makes the installer enable it from the distribution's own extras repository (`dnf install epel-release`, key already trusted), plus CRB/PowerTools, which EPEL needs. On RHEL, where EPEL isn't offered, it says how to enable it and skips what is missing.
- **yum:** where `dnf` doesn't exist (Enterprise Linux 7, Amazon Linux 2) every place that runs dnf uses `yum` with the same commands: installer, preflight, web terminal hints, updates list, Fix buttons (`modules::dnf_program`).
- **zypper (openSUSE Leap and Tumbleweed):** the installer, preflight (package lists, CA certificates, tools, shells), the deploy script, the Packages page, updates list and Fix buttons all drive it. openSUSE is supported now. Repository keys are never imported automatically (`--gpg-auto-import-keys` is not used); a changed key is reported for the owner to check. No automatic-updates switch on openSUSE yet; the Security check says so.
- **BSD:** not for the device. Capture, the USB gadget, systemd, NetworkManager and nftables are Linux-only. The viewer app could be built later.
- **Packages:** the release's `.rpm` is built and install-tested on Rocky Linux 9 (supported to 2032) instead of Fedora 41, which has been out of support since late 2025 and whose mirrors stalled builds. The container test runs Debian 13, Ubuntu 26.04/24.04, Fedora 44, Rocky 9, AlmaLinux 9 and 10, openSUSE Leap 15.6 and Tumbleweed, and Arch, and checks that Alpine is refused.

Checked: profile detection tests (Rocky, EuroLinux, Nobara, Tumbleweed), package-command and update-list parsing tests (zypper table, yum fallback). Container results are recorded in the CHANGELOG. **Not checked:** a full install on a real Enterprise Linux or openSUSE machine; yum on a real EL7 system (its repositories are archived).

## D92 — Restoring backups made by another TapKVM version

**Problem.** A backup holds the database, `/etc/tapkvm`, the certificate, the
Wi-Fi profiles and the SSH drop-in. Restoring one made by a different TapKVM
version had no rules:
- an older backup silently reset every feature added since it was made;
- a newer backup could hand the running TapKVM a database it doesn't understand;
- the system kept state the restored settings no longer described, for
  example mounts of network shares the backup doesn't know.

**Options considered.**
1. Restore as is, and let missing settings fall back to defaults. Simple, but
   the owner loses everything configured for features newer than the backup.
2. Refuse every backup from another version. Safe, but it makes moving to a
   new card after an upgrade impossible.
3. **Chosen:** stamp each database with its version and the settings it knows.
   Refuse newer backups, merge older ones by feature, then sync the system.

**Decision.**
- **Stamp:** every start writes `meta.version` (the running TapKVM) and
  `meta.known_keys` (the settings that version knows) into the database, so
  every backup carries both. Scheduled and downloaded backup files also carry
  the version in their name (`tapkvm-backup-<host>-v<version>-<time>.tar.gz`).
- **Cases:**

| Backup made by | Running TapKVM | What happens |
|---|---|---|
| a newer version | any | **Refused** by the root helper before anything changes: "update TapKVM first, then restore" |
| the same version | same | Restored as is; nothing to carry over |
| an older version | an upgraded or newer install | Restored. Settings the backup's version knew keep the backup's value, including "not set" (= default), because restoring means going back. Settings of features added since keep their current values, taken from the database being replaced. A carried value that no longer validates stays at its default. |
| an older version | a fresh install | As above. A fresh database holds hardly any settings, so the newer features start at their defaults. |
| before this stamp existed | any | Restored. Nothing is carried over, because there is no list to say which features are newer. The audit trail names every setting that differs from before. |

- **Database schema:** column additions are idempotent migrations, so an older
  database opens on a newer TapKVM. A newer one is never accepted (see above). If
  a newer database is found at start anyway (a manual copy), TapKVM logs an error
  and keeps the settings it doesn't know, unused.
- **Clock:** the later of the two "never go back" floors is kept (D40).
- **System sync:** after a restore the server removes network-share mounts the
  restored settings don't list and mounts the listed ones again. The journal
  setting is re-applied at every start (G5). The firewall and the USB device
  reconcile with the settings by themselves.
- **Audit:**
  - `restore.merge` says which version made the backup, what was carried over
    and what stayed at default;
  - `restore.sync` says what changed on the system;
  - `db.restored` and the carried-over audit entries stay as in D89.

**Not covered.**
- Linux users, sudo rules and installed packages: they live in the operating
  system, not in TapKVM's backup.
- Wi-Fi profiles and the SSH drop-in are restored as files, exactly as in the
  backup.

## D93 — Settings recommended for the hardware

**Problem.** One default for what lives in RAM and how often TapKVM writes can't
fit both a 512 MB Pi Zero on an SD card and a PC with an SSD:
- on little memory, RAM disks and a RAM system log take memory the video
  pipeline needs;
- on an SSD or eMMC, sparing the disk only means losing more at a power cut.

**Decision.**
- **Detection, at every start:** memory (`/proc/meminfo`), CPU cores, and the
  disk `/` is on:
  - SD card vs eMMC from `/sys/block/mmcblkN/device/type`;
  - SSD vs hard disk from `queue/rotational`;
  - anything else counts as unknown and is treated like an SD card.
- **Recommendation:**

| Hardware | Database saved every | System log | Log size |
|---|---|---|---|
| under 1 GB memory, SD card | 10 min | on disk, every 15 min | 32 MB |
| under 1 GB memory, SSD/eMMC | 5 min | on disk, every 5 min | 32 MB |
| 1 GB or more, SD card | 10 min | in RAM | — |
| 1 GB or more, SSD/eMMC/hard disk | 5 min | on disk, every 5 min | 128 MB |

- **Installer RAM disks:** the installer sizes them on every install and
  update:
  - under 1 GB: `/tmp` 32 MB in RAM, `/var/tmp` on disk;
  - under 4 GB: 64 MB and 32 MB;
  - otherwise: 128 MB and 32 MB.

  It changes only lines it wrote itself.
- **Automatic mode** (`storage.auto`, on by default): the storage settings
  *are* the recommendation, so a new install, an upgrade, more memory or a
  move to another board all take effect at the next start. A hardware change
  is recorded in the audit trail (`hardware.detected`).
- **Manual mode:** turning automatic off on Settings → Device → Storage keeps
  the values set there (within the D52 limits). Switching modes can move the
  system log, so it needs elevation like any journal change. The hand-set
  values are kept while automatic is on.
- The Security checks page's *system log on the card* fix sets a fixed choice,
  so it turns automatic off.
- `tapkvm-server hardware` prints what was detected and recommended, and why.

## D94 — 720p at the rate the source sends

**Problem.** The receiver offers one mode (D58: 720p at 30 Hz). Some sources
don't output that rate. A MacBook through a USB-C HDMI adapter detected the
display but sent no video at all, and switching to 720p60 fixed it at once.
Asking every owner to find the right rate by hand is poor.

**Decision.**
- A new mode, `720p-auto`, is the default. When the cable carries 5 V but no
  video arrives, TapKVM offers the next 720p rate and gives the source 15 seconds
  to lock on it.
- The order is the rate that worked last time, then 30 Hz (lightest for a
  Pi Zero, D58), then 60 Hz (the most common) and 50 Hz.
- The rate the source locks on is remembered (`video.edid_learned`) and
  offered first at the next plug-in. A change of rate is recorded in the audit
  trail (`hdmi.rate`).
- When all three have been tried without a picture, TapKVM goes back to the
  normal rescans with their back-off (a source that is off). Unplugging
  starts the search again from the top.
- HDMI doesn't reliably say which device is sending, so TapKVM remembers one
  rate, the last that worked, not one per source.
- Fixed modes (`720p30`, `1080p30`, …) and the 1080p `auto` with its 25 Hz
  fallback stay as they were. An install that set a fixed mode keeps it.

## D95 — Colour format offered to the source, and spotting a black picture

**Problem.** A MacBook through a USB-C adapter locked at 720p60, and TapKVM
streamed every frame, but every pixel was video black (16/255). The page
looked as if TapKVM were broken. A test with RGB-only display information
changed nothing: that adapter sent YCbCr anyway. So the colour format wasn't
the cause there, but on other sources it can be.

**Decision.**
- **Option** `video.edid_color` (Settings → Video & audio → HDMI input mode):
  - `auto` (default) offers RGB and YCbCr, as before;
  - `rgb` leaves YCbCr out of the display information, so a source that
    follows it sends RGB.

  Changing it re-sends the display information, like a mode change.
- **Detection:** while the input is locked, TapKVM measures the encoded video
  rate. Under 60 kbit/s for 20 seconds means a flat picture: black at 720p is
  about 20 kbit/s, while a still desktop with a keyframe every second is
  several hundred. The page then shows what to check on the source, and the
  hint goes away as soon as the picture has content.
- **No automatic format switching:** a black picture can be legitimate (a
  screensaver, a dark menu), and a source may ignore the offer anyway. TapKVM
  says what it sees; the owner chooses.

## D96 — TrueNAS-inspired admin page

**Problem.** The admin page looked unfinished:
- the sidebar stayed dark in the light theme;
- cards of very different heights left gaps in a three-column grid, and some text ran out of its card;
- many texts said "Pi" where any board applies;
- the system font varied by device.

**Decision.**
- **Typeface:** Inter (SIL OFL 1.1), one variable woff2 of 352 KB with its licence in `web/fonts/`. It is served by the device itself, so the page still loads nothing from the internet. Weights and sizes are tuned for it: 14 px body, 15 px card titles.
- **Colours:** a cyan-blue accent and a neutral grey family instead of zinc. Logo, icons (`cargo xtask icons`) and the theme colour follow.
- **Sidebar:** white with dark text in the light theme, dark in the dark theme; the active section is marked with the accent.
- **Cards:** flat, with a 6 px radius and a title band.
- **Settings and System:** each sub-page opens with a header saying what that group is for. Its cards sit in two balanced columns (CSS columns), so tall and short forms pack without gaps; tables still span both columns.
- **Overflow:** long values break inside their card; status text in card headers wraps on phones. Checked on all 16 pages at 375, 768 and 1440 px, light and dark.
- **Wording:** board-neutral ("the box", "small boards"). Raspberry Pi is named only where the fact is Pi-specific, such as BCM pin numbering.

## D97 — Storage locations and USB drives

**Problem.** Recordings and scheduled backups took a typed absolute path:
- the owner had to know mount points;
- USB drives weren't mounted by TapKVM at all;
- the root helper would write a backup to any folder typed there, `/etc` included.

**Decision.**
- **USB drives:** System → Storage lists the USB drives plugged in (`UsbList`, read from sysfs and `blkid`).
  - **Use** writes a systemd mount unit for the filesystem's UUID at `/mnt/tapkvmusb/<id>`, with the options `nosuid,nodev,noexec,noatime,nofail`. The drive is mounted now and whenever it is plugged in, so it survives restarts and never blocks boot.
  - FAT, exFAT and NTFS files belong to the TapKVM service account. Drives with Unix owners get an `tapkvm` folder for it.
  - **Stop using** unmounts and forgets the drive; its files stay.
  - Supported filesystems: FAT, exFAT, NTFS (ntfs3), ext2/3/4, Btrfs and XFS. Encrypted, swap and unknown filesystems are listed but can't be used.
- **Locations:** recordings and backups each choose a location plus a sub-folder (default `tapkvm/recordings`, `tapkvm/backups`). The locations are:
  - this device (`<data_dir>/storage`);
  - memory (recordings only);
  - a network share (D55);
  - a USB drive;
  - a drive the OS mounted under `/media` or `/run/media`.
- **Folder rules:** the server accepts only folders inside a location (`storage_locations::root_of`). Sub-folder names are letters, digits, spaces and `. _ -`; nothing hidden, no `..`, at most 8 levels deep.
- **Creating folders:** the root helper creates a missing folder for the service account and refuses to follow a symbolic link on the way (`StorageDir`), so a link planted on a drive can't redirect writes.
- **Recordings on this device:** allowed when the system disk is an SSD or hard disk (D93's detection). On an SD card, eMMC or an unknown disk the admin is asked to accept the wear risk first, once per folder (D142).
- **Removing a drive or share:** a drive can't be removed while recordings or backups are set to go there.
- **Audit trail:** adding and removing drives is recorded (`usb.add`, `usb.remove`).

## D98 — Pointer accuracy; absolute mouse by default

**Problem.** In the live preview, clicks landed off target, and the top bar, start menu and screen corners couldn't be reached. The picture is drawn letterboxed inside its element (scaled to fit, centred, with bars), but positions were measured against the whole element. Whenever the element's shape differed from the source's (full screen, phones, 16:10 screens), every click was shifted. Separately, relative mouse mode felt slow: it sends movement steps that the source then accelerates.

**Decision.**
- **Pointer mapping:** positions are measured on the picture itself (`pictureBox`, `pointOnPicture` in `web/pure.js`, unit-tested). A click in the bars clamps to the nearest edge, so menu bars and taskbars are always reachable. The desktop app already measured against the picture.
- **Default mouse type:** absolute, an exact "pointer here", for new installs and for installs that never chose one. Relative stays available for sources that ignore absolute pointers. An install where someone chose relative keeps it.

## D99 — Lynis scan results page

**Problem.** The Lynis scan (D53) showed only a summary line on the Security checks page (index, number of warnings and suggestions). There was nowhere to read the findings, act on them, or record a decision not to.

**Decision.**
- **Layout:** a *Lynis scan results* card under the security checks.
  - **Header:** hardening index, finish time, Lynis version, system, number of tests run, and open warnings and suggestions.
  - **Buttons:** *Run scan* (or *Install Lynis*) and *Download report*, which saves the raw `lynis-report.dat` for an auditor.
  - **Filters:** Warnings, Suggestions and Accepted risks. Each finding shows its test ID, finding, details and suggested solution. The ID links to Lynis's public explanation of that test (an ordinary link the admin chooses to open; the page itself loads nothing from outside).
- **Accepted risks:** a finding can be accepted as a known risk. That needs the `compliance.fix` permission, elevation, and a written reason of 5 to 300 characters. Who, when and why are stored (`lynis.accepted`) and recorded in the audit trail (`lynis.accept`, `lynis.unaccept`). An accepted risk can be withdrawn, and it no longer counts as open. This is the documented risk acceptance a SOC 2 review looks for; nothing is hidden, accepted findings stay listed under their own filter.
- **Source:** the root helper reads the whole report (`LynisReport`; the raw file only up to 2 MB). Parsing is unit-tested on a sample report.

## D100 — Jobs and automations

**Decided (2026-12-11).** Everything TapKVM does by itself is listed in two places.

- **Jobs** (*System → Jobs*): work on a timer (`jobs.rs`).
  - **Run by the scheduler, with a schedule you choose** (`job.<id>.every`):
    - the package-update check (daily; refreshes the lists, installs nothing);
    - Lynis updates (daily, D101);
    - the Lynis scan (weekly).
  - **Run by their own loops, timing set on their own page:** scheduled backups, the hourly clock sync, log pruning (hourly), saving to the SD card (every few minutes), and the firewall check (every 10 s).
  - **Shown for each job:** schedule, last run and result, next run, and the last 20 runs. Backups, clock sync and the package and Lynis jobs have *Run now* (audited); schedule changes are audited.
  - **Clock safety:** nothing scheduled runs while the clock isn't trusted. A box that boots in 1970 must not think a week has passed.
- **Package check:** *System → Terminal & packages* shows the daily job's saved result. Opening the page no longer runs a check as root; *Check again* runs the job.
- **Automations** (*System → Automations*): things done when something happens (`automations.rs`).
  - **Switchable:** adapting video quality, spotting a black picture (`auto.black_picture`), correcting the clock from an admin's browser. Switching is audited.
  - **Configured on their own page** (state and a link): the HDMI rate search, keep-awake, firewall ports, USB mounting, alerts, log forwarding.
  - **Always on:** the Wi-Fi watchdog, and warnings about power, heat and the clock. They feed alerts and the audit trail, so switching them off would hide problems.
- **Tests:** each switch must be a boolean setting in the schema with the same default, and each owned job's schedule must be a schema setting. Both are unit-tested.

## D101 — Lynis kept current, signed; scan history

**Decided (2026-12-11).** Distributions ship old Lynis versions: Raspberry Pi OS 13 had 3.1.4 when 3.1.7 was out, and Lynis flags itself as outdated. TapKVM now installs the official release.

- **Where:** `/opt/tapkvm/lynis/<version>`, with a `current` link (`netd_lynis.rs`).
- **Daily update job:**
  - reads the newest release from the project's git tags;
  - downloads the archive and its signature from downloads.cisofy.com;
  - installs it only if `gpgv` verifies the signature against CISOfy's signing key, which ships with TapKVM (`deploy/keys/cisofy-software.gpg`), and the primary-key fingerprint is `84FA A998 3B24 AEF2 4D6C 87F1 FEBB 7D18 1257 6482`.
- **Supply chain:** no key is imported into the system. Nothing older than the installed version (or 3.1.7) is installed, so a stale or forged "latest" can't downgrade it.
- **Offline:** *Install Lynis* falls back to the distribution's package; the job upgrades it once the internet is back.
- **History:** each finished scan's report is kept in `/var/lib/tapkvm/lynis-reports` (root-only, newest 20).
- **Lynis page** (*Security checks → Lynis*, its own sub-page):
  - the version, the update job's last result, and the scan schedule;
  - every kept scan with its hardening index and counts;
  - any report opened, downloaded or deleted (deleting is elevated and audited);
  - what changed since the scan before: new and resolved findings;
  - accepted risks (D99).

## D102 — Hardening from Lynis findings, kept in place

**Decided (2026-12-11).** A Lynis scan of a Pi Zero W (hardening index 61) showed fixes that suit an appliance. Each is a security check with a Fix button (`netd_hardening.rs`). Each fix writes one file TapKVM owns, starting "Managed by TapKVM", so applying it is idempotent, checking it is exact, and undoing it means deleting that file.

| Check | Lynis | Fix |
|---|---|---|
| SSH server hardened | SSH-7408 | `sshd_config.d/11-tapkvm-hardening.conf`: no X11, agent or TCP forwarding; `MaxAuthTries 3`; `LogLevel VERBOSE`; idle clients dropped. `sshd -t` must accept it and `sshd -T` must show it, or the file is removed again. |
| Kernel protections | KRNL-6000 | `sysctl.d/90-tapkvm-hardening.conf`: kernel pointers and log hidden, no redirects or source routing, syncookies. |
| Unused protocols blocked | NETW-3200, STRG-1846 | `modprobe.d/tapkvm-hardening.conf`: dccp, sctp, rds, tipc and FireWire storage. |
| Login banner | BANN-7126/7130 | `/etc/issue`, `/etc/issue.net` (originals kept as `.tapkvm-orig`). |
| New files private | AUTH-9328 | `UMASK 027` in `/etc/login.defs`. |
| SSH brute-force protection | DEB-0880 | fail2ban, SSH jail (5 failures in 10 min, 1 h ban; nftables backend when present). Lynis also asks for `/etc/fail2ban/jail.local`: TapKVM writes a comment-only one if there is none (not a copy of jail.conf, which would freeze the defaults) and never replaces the admin's; the item counts as on only with it, so the daily hardening job restores it. |
| Security audit log | ACCT-9628 | auditd, watching accounts, sudo, SSH and TapKVM's config. |
| Running the newest kernel | KRNL-5830 | Check only: restart from *Maintenance*. |

- **Kept in place:** the server remembers applied items (`hardening.applied`). The daily job *Keep hardening applied* (D100) re-applies any that changed back, for example after a package upgrade replaced `/etc/issue`. Each re-apply is audited as `hardening.reapply`.
- **Deliberately not done:**
  - **USB storage** stays loadable, for USB drives (D97).
  - **IP forwarding** is untouched, for the setup hotspot.
  - **No password ageing:** NIST 800-63B advises against forced periodic changes. TapKVM has MFA and key-only SSH instead.
  - **No `MaxSessions 2`:** it breaks SSH multiplexing, as used by VS Code and similar.
  - **AIDE and rkhunter** are left out: a full file-integrity database is heavy on an SD-card board.
  - **The rest of the report**, such as separate partitions or `debsums`, can be recorded as accepted risks on the Lynis page (D99).
- **Distributions:** the same paths work on Debian, Ubuntu, Fedora, Arch and openSUSE. The package names differ: `auditd` on Debian and Ubuntu, `audit` elsewhere. Where sshd doesn't read `sshd_config.d`, the fix says so and changes nothing.

## D103 — System health: disks, file systems, memory

**Decided (2026-12-11).** TapKVM checks the health of its storage and system every hour. The check is a job (D100) with Check now on *System → Health*. It warns, and alerts if alerts are set up, only when an item gets **worse**, not every hour while a problem lasts.

| Medium | What can be known | How |
|---|---|---|
| SD card | no wear reporting at all | kernel I/O errors for the card (`journalctl -k -b` or `dmesg`), and a root file system remounted read-only: the usual way a card dies |
| eMMC | wear estimate and end-of-life state | sysfs `device/life_time` (10 % steps) and `device/pre_eol_info`; no extra tool |
| SSD, HDD, NVMe (SATA, USB, PCIe) | SMART verdict, wear (NVMe "percentage used", or the vendor's life-left attribute), temperature, hours, reallocated, pending and uncorrectable sectors, media errors | `smartctl --json` from **smartmontools**, which the installer adds on every distribution (same package name everywhere, about 1 MB). Many USB adapters hide SMART: that is shown as "not available", not as a problem. |
| Whole system | read-only mounts, ext4 error counts, OOM kills since boot | `/proc/mounts`, `/sys/fs/ext4/*/errors_count`, `/proc/vmstat` |

- **Thresholds:**
  - **Failing:** wear of 90 % or more; eMMC end-of-life "urgent"; SMART failed; 50 or more I/O errors; a root or data file system turned read-only.
  - **Warning:** wear of 80 % or more; eMMC end-of-life "warning"; any reallocated, pending or uncorrectable sectors or media errors; any I/O error; ext4 errors; OOM kills.
- **Security checks:** the result is also the security check *Storage and system health* (A1.2, availability). There's no Fix button, because worn hardware is replaced, not fixed.
- **Not included:**
  - **mmc-utils:** sysfs already gives eMMC wear.
  - **Continuous disk polling:** SMART wakes sleeping disks, so hourly is the default; it can be set to daily or off.
  - **Temperature, power and CPU:** already on the dashboard (D78) and in the power warnings.

## D104 — Production and development builds

**Decided (2026-12-11).** Every build is one of two variants, chosen explicitly:

| | `scripts/build-all.sh --variant prod` (default) | `--variant dev` |
|---|---|---|
| Server features | default (Remote Desktop) | + development-only features: one-time sign-in codes (`login-code`, D50) |
| Output | `dist/prod/bin/<platform>/` (D142; `dist/<target>/` before) | `dist/dev/bin/<platform>/` (D142; `dist/dev/<target>/` before) |
| Packages (`scripts/package.sh … --variant`) | `tapkvm-server`, `tapkvm-client` in `dist/prod/packages/` (D142) | `tapkvm-server-dev` in `dist/dev/packages/` (D142): conflicts with, replaces and provides `tapkvm-server`; its description starts "DEVELOPMENT BUILD, not for production" |
| Deploy (`scripts/device/deploy.sh`) | default | `--dev` (old spelling `--dev-login-code` still works) |

- **Guards:**
  - A production build refuses a development-only feature, even through `TAPKVM_SERVER_FEATURES`.
  - Each output folder has a `VARIANT` file. `package.sh` and `deploy.sh` refuse binaries of the other variant.
  - A running development server already shows a "development build" banner on every admin page and fails the security check *Production build*.
- **The client and command line:** the client has no development-only features, so both variants build it the same way. The command line is part of the server binary and follows its variant.
- **Install tests:** `verify-deb` and `verify-rpm` test the production packages.

---

## Open questions
None at the moment. New questions will be added here with their options before
anything is decided.

## D105 — The project folder holds only the project

**Decided (2026-12-12), owner's request.** Build output, the pinned toolchain, crate caches, downloaded tools, the dev server's data and machine logs had all lived inside the project folder, which reached 88 GB. Now one cache folder outside it holds everything generated or downloaded:

| | Where |
|---|---|
| Linux, macOS | `$TAPKVM_CACHE`, default `${XDG_CACHE_HOME:-~/.cache}/tapkvm` (`scripts/paths.sh`) |
| Windows | `$env:TAPKVM_CACHE`, default `%LOCALAPPDATA%\tapkvm` (`scripts/rust-env.ps1`) |
| CI | a target dir set on purpose wins: the workflow keeps `CARGO_TARGET_DIR=target` |

Inside: `rust/` (RUSTUP_HOME, CARGO_HOME), `target/` (CARGO_TARGET_DIR), `target-cross/` (both build variants), `target-docker/`, `target-fuzz/`, `cargo-docker/` (the build containers' crate cache, mounted at `/cache`), `tools/` (Tailwind binary; its checksum stays in the repo), `dev/` (dev server data and test sign-in), `logs/`. The project keeps sources, docs, scripts, packaging and the finished packages in `dist/`.

Every script sources `scripts/paths.sh`, so humans, agents and CI get the same layout. `scripts/cache-migrate.sh` moves folders older versions made inside the project (a rename on the same disk); bootstrap runs it, and `rust-env.sh` runs it when it finds the old toolchain folder. `scripts/doctor.sh` reports any that remain.

Options considered: keep everything in the project and only sweep it (rejected: still 17 GB, and backups and copies of the project would carry it); a Cargo `build.target-dir` in `.cargo/config.toml` (rejected: it can't expand `~` or variables, so it would not work on every machine).

The dev setup itself works the same way on every platform: `scripts/bootstrap.sh` on Linux (apt, dnf, pacman, zypper; x86_64, arm64, armhf, riscv64) and macOS (Homebrew, offered when missing; Intel and Apple Silicon), `scripts/bootstrap.ps1` on Windows x64 and ARM64 (winget: build tools, Git, jq; GStreamer and Docker Desktop optional).

## D106 — External audit fixes: elevation, the root helper's boundary, board data

**Decided (2026-12-12).** An external code audit ([EXTERNAL-AUDIT.md](EXTERNAL-AUDIT.md), ROADMAP Stage C) offered options per finding; the choices:

| Finding | Options | Chosen | Why |
|---|---|---|---|
| SEC-2: reading an elevated page renewed elevation | renew only on non-GET/HEAD; mark background requests; absolute cap | **renew only on actions** | Matches what D30's text already promised; a page left open no longer keeps elevation alive. An absolute cap was not added: the session's own idle and maximum times already end it |
| SEC-1: the helper trusted every peer | A: peer credentials + size cap; B: A plus policy files inside the helper; C: B plus separate accounts or per-action confirmation | **A** (root, the service account or its group; 1 MiB request line) | B was rejected: the server would change the helper's policy through the same socket, so a compromised server could switch it back; the real protection is that the helper itself records every shell it starts (already true) and refuses everyone else. Root stays a valid terminal account when the admin chooses it (D66). C is out of proportion for a single-purpose device |
| BKP-6: scheduled backups trusted the server's paths | apply the API's rules in the helper; helper picks the snapshot itself | **apply the rules** (storage location, handed-over snapshot) | Reuses tested code; the database lives in RAM, so the server must hand over a snapshot anyway |
| BKP-2 | — | validate, then create the folder | No design choice |
| PORT-7: SSH reloads differed | — | one `reload_sshd()` | No design choice |
| OS-2: Pi-only diagnostics | board file + configured device; also OS-profile commands | **board file + configured device** | OS-profile commands wait for a runtime OS interface (PORT-6) |
| PORT-4: gadget text and controller choice | board `udc` field; prefer the UDC whose driver matches `udc_module` | **board field** (`[usb_gadget] udc`, optional) | Explicit and visible in the board file; driver matching guesses |
| OS-3: Modules page vs blocked protocols | refuse with a pointer to the fix; also offer to undo it | **refuse with a pointer** | Undoing a security fix stays on the Security page, where it is audited as such |
| PORT-2: ARMv6 and ARMv7 shared one update key | exact target from `build.rs`; run-time CPU detection | **build target** | The binary can only run what it was built for; detecting the CPU would offer builds the running binary wasn't. ARMv7 falls back to ARMv6 (which runs there), never the reverse |
| PORT-3: "sudo" meant group membership | edit the distribution's sudoers; own drop-in per account | **own drop-in** (one per account, `zz-tapkvm-<user>` since D111, checked by `visudo`), rights read from `sudo -l -U` | Never edits files the distribution owns; works where `%wheel` is commented out (Arch) or `targetpw` is set (openSUSE) |
| PORT-5: restore staging in RAM | free-space check; stage on the data disk on small-RAM boards | **both, in C6** | The staged restore (C6) chooses its staging folder in one place |
| PORT-6: unsupported OS fails feature by feature | start-up self-check; runtime service/log/network interfaces | **self-check** (a security check with the profile's `missing` text) | Runtime interfaces are a refactor across ten modules; no supported OS needs them yet |
| OS-1: sandbox vs configured folders | installer drop-in; plus a start-up writability check | **both** (`tapkvm-server writable-paths --install`, start-up check in the audit trail) | The drop-in is generated from the same config the server reads, so they can't disagree |

## D107 — Encrypted backups and the backup list

**Decided (2026-12-12; owner: AES-256; backups made in the background, kept and downloadable from the backup list, with restore, download and delete there; automatic ones deleted after 90 days, manual ones never; external audit BKP-5).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Cipher | ChaCha20-Poly1305; AES-256-GCM; `age` | **AES-256-GCM** (RustCrypto `aes-gcm`) | The owner's preference. Pure Rust (nothing to install anywhere, no OpenSSL); uses AES-NI / ARMv8 crypto instructions when present and a constant-time software path otherwise (the Pi Zero's ARMv6 has none; a backup there is slower, equally safe). Already in `Cargo.lock` (no new crate) |
| File layout | one AEAD blob; chunked "STREAM" | **chunks of 1 MiB**, nonce = random prefix + chunk number + last-chunk flag, readable header as associated data | Bounded memory on 512 MB boards; reordering, dropping or cutting chunks fails; the header (kind, version, board, OS, target) is readable for the list and can't be changed |
| Keys | password only; device key only; both | **a random data key per backup, wrapped by the device key and by the recovery key** | Scheduled backups need no one present (device key); a new SD card restores with the passphrase. The recovery key is derived with Argon2id (19 MiB, 2 passes: fits a Pi Zero) and kept root-only in `/etc/tapkvm`, never the passphrase. Both key files are inside every backup, so a restored device opens its earlier backups too |
| Where backups live | browser download only; a folder on the device | **the backup folder** (the schedule's, or this device's storage), listed with Download / Restore / Delete | The owner's request; one place for scheduled and hand-made backups |
| Rotation | count only; count + age | **scheduled: keep N and delete those older than 90 days (newest always kept); by hand: never** | The owner's rule |
| Old plain backups | refuse; accept | **still restore**, listed as "not encrypted (older)" | Nobody loses an existing backup |
| Permissions | — | list `settings.view` (names only); make, download, restore, delete `system.manage` (always elevated); recovery passphrase `security.manage` + elevation; every action in the audit trail, never the passphrase | Same split as other system actions (SOC 2 CC6.1, CC7.2) |

A security check warns while no recovery passphrase is set ("backups open only on this device").

## D108 — Staged restore: check first, keep this device's identity, roll back

**Decided (2026-12-12; external audit BKP-3, BKP-4, BKP-7, BKP-8, BKP-9, PORT-1, PORT-5, LOG-1; owner: refuse a backup newer than the running version; keep the SOC 2 controls).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Flow | one step (upload = replace); **prepare, then apply** | **prepare, then apply** with a one-hour token | Nothing changes before the admin has seen what the backup holds; a damaged or newer backup is refused with nothing touched (BKP-8) |
| Revoked access (BKP-3) | A: revoke sessions and apps; B: carry this device's accounts over; C: admin chooses | **C, default B ("keep") except on a fresh install, plus A always** | The audit's own leaning. A removed admin, a reset second factor or a revoked laptop never comes back by accident; disaster recovery onto a new card still gets the backup's accounts. The choice is audited |
| OS state (BKP-4) | A: more files; **B: a logical manifest**; C: copy `/etc/shadow` | **B**: `tapkvm-manifest/accounts.json` (name, sudo, passwordless sudo, SSH public keys) plus `/etc/hostname`, the self-signed certificate and `edid.txt` | Portable across distributions (no numeric ids, no group names, no password hashes). Replayed only with identity "backup", additively (nothing on this device is removed). Media images and client builds stay out (size) |
| Paths (BKP-7) | absolute paths; normalised names | data files stored as `tapkvm-data/<name>` and installed into this device's `data_dir` | A backup moves between devices whatever their data folder; older backups (`var/lib/tapkvm/…`) still restore |
| Hardware settings | overwrite; keep the target's | **keep the target's** `config.toml` keys that describe its hardware and installation (data folder, capture, encoder, audio device, Wi-Fi interface, netd socket, HID and media paths), merged with `toml_edit` so comments stay | A Pi's `/dev/video0` or `wlan0` mustn't break an x86 box (BKP-8, PORT-1). The page lists every kept key |
| Wi-Fi profiles (PORT-1) | A: rewrite to the target's interface; **B: no interface pin**; C: ask | **B for client networks, A for the hotspot** | NetworkManager attaches an unpinned profile to any Wi-Fi interface (its manual); the hotspot must stay on the configured radio |
| Installing files (BKP-9) | `tar -x` onto `/`; **install from Rust** | unpack into staging only, then write each known file with an explicit mode (an existing file keeps its owner and mode; new ones root, 0600 for secrets) | A tampered archive can't set owners, modes or other paths |
| Rollback | none; **copy aside, restore on failure** | every replaced file is copied first; if the service isn't answering within 90 s they go back and `backup.restore_failed` is audited | The audit's "fire-and-forget" finding |
| Staging (PORT-5) | RAM (`/run`); **data disk** | `<data_dir>/.restore`, 0700, free space checked first (4× the backup + 64 MB) | A 512 MB board can't hold a large backup in RAM |
| After-restore work (LOG-1) | repeat until it works; **once** | the helper writes `restore-result.json`; the server reads it once (renames it), and a database copy that can't be merged is set aside under a dated name | Nothing repeats at every start |
| SSH (gap G6) | — | a restored "password login off" is kept on while no account here has an SSH key | Never lock the admin out |

Not done here: restoring onto a different CPU architecture is the same as any other restore (the backup holds no binaries); the apply step needs systemd, so it is tested on a device rather than in the Docker suite (which covers the preparation).

## D109 — SELinux labels, AppArmor, and 64-bit time on 32-bit ARM

**Decided (2026-12-12; external audit §7 "not yet audited").** Checked, not assumed:

| Question | Finding | Chosen |
|---|---|---|
| Does SELinux (Fedora, EL) block TapKVM? | Units started by systemd from an unlabelled program (`bin_t` in `/usr/local/bin`) run as `unconfined_service_t`: SELinux doesn't restrict TapKVM's own access, ports or socket | Nothing to change for TapKVM itself |
| Files TapKVM writes for *confined* programs | sshd (`sshd_t`) reads `authorized_keys` and `sshd_config.d/10-tapkvm.conf`, sudo its drop-ins, NetworkManager its profiles. A `~/.ssh` folder created from a service misses the policy's named-type rule and becomes `user_home_t`, so sshd ignores the keys (the well-known Fedora pitfall); a systemd unit with a wrong label is refused | **`restorecon -F` after each such write** (`selinux.rs`): SSH keys (recursive on `~/.ssh`), sshd drop-in, sudoers drop-ins, Wi-Fi profiles, every file a restore installs; and in the installer for the program, `/etc/tapkvm`, the units and the data folder. A no-op without SELinux. netd logs the mode at start |
| Switch SELinux to permissive? | — | **Never.** TapKVM works with SELinux enforcing |
| AppArmor (Ubuntu, Debian, openSUSE) | AppArmor confines only programs that ship a profile; sshd, sudo and NetworkManager have none there, and TapKVM has none | Nothing to change; no profile shipped (a confined TapKVM would need broad rules for netd anyway) |
| 32-bit time on ARMv6/ARMv7 musl | Traced the ARMv6 build under `qemu-arm -strace`: Rust's standard library and musl already call `clock_gettime64` and `statx` (64-bit). Only the `libc` crate's own `time_t` is 32-bit by default there, used by our clock setting (`clock_settime`) and sync check (`adjtimex`) | **`--cfg libc_unstable_musl_v1_2`** for both 32-bit ARM targets in `.cargo/config.toml`, and a compile-time assertion in `netd_time.rs` that a 32-bit musl build has a 64-bit `time_t`. 64-bit targets were never affected |

Not verified here: a real SELinux-enforcing host (containers run without SELinux). The relabelling is best effort and logged; it never fails the action.

## D110 — The project is TapKVM

**Decided (2026-12-12; owner chose the name; external audit §8).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Name | keep the earlier working name; TapKVM | **TapKVM** | The earlier name was also a DVR product category, so it was confusing and a trademark risk. The owner checked TapKVM was free (code hosting, crate registry, domains) |
| Scope | display name only; **everything** | everything: crates (`tapkvm-server`, `tapkvm-client`, `tapkvm-proto`, `tapkvm-hid-proto`, `tapkvm-pkg`), binaries, units, paths (`/etc/tapkvm`, `/var/lib/tapkvm`, `/run/tapkvm`), the service account `tapkvm`, environment variables `TAPKVM_*`, the hotspot name, the cache folder `~/.cache/tapkvm`, file formats | One name everywhere is easier to support and to search for |
| Old installs and backups | migrate; **none** | no compatibility code for the earlier name | Never released; the only install is the test device, which is wiped and set up again. A backup from before is refused as "not a TapKVM backup" |
| File magics | keep; **new, same length** | backups `TKVBAK01`, update packages `TKVPKG1\n` (8 bytes each) | Fixed-size fields; the format version stays in the header |
| Logo | keep the screen-and-signal mark; **new mark** | a screen with a pointer over a keyboard bar (keyboard, video, mouse), same brand blue; every icon is rendered from `web/logo.svg` by `cargo xtask icons` | Says what the product is, board-agnostic, readable at 16–32 px |
| Fixed-width strings | — | the USB drive's SCSI INQUIRY string keeps its 8/16/4 layout (`TapKVM  Virtual media   0001`); the GPIO consumer label is checked at compile time | Both broke when the name grew (caught by a test and by a scan) |

The project history was rewritten at the same time (old commit messages and files use the new name; private details and tool attribution removed), after a verified zip backup of the folder.

## D111 — Fixes from the review of the audit changes

Three bugs found in the code written for the external audit (PORT-3, BKP-6, BKP-5), and one gap in restoring unencrypted archives. Selected by: user (the review asked for each fix and its test); the details by: agent.

| Problem | Options | Selected | Why |
|---|---|---|---|
| Passwordless sudo silently didn't work. Two drop-ins per account (`tapkvm-sudo-<user>` with a password, `tapkvm-nopasswd-<user>` without); sudo reads `/etc/sudoers.d/` in byte order and the **last** matching rule wins, so "sudo" (after "nopasswd") won, and it also overrode Raspberry Pi Imager's `010_pi-nopasswd`. The check afterwards only looked for a `NOPASSWD` line, so the page said it worked | A: rename to sort right (`zz-tapkvm-nopasswd-…`); **B: one drop-in per account** that holds one rule or the other; C: edit `/etc/sudoers` | **B**, named `zz-tapkvm-<user>` so it is read after the usual names (`010_…`, `90-cloud-init-users`, `README`) | With one rule per file, nothing of ours can override it; `zz-` puts it after other tools' files. Earlier names are removed whenever the rule is written |
| openSUSE asks for root's password (`Defaults targetpw`) even with a rule for the account | leave it; **`Defaults:<user> !targetpw, !rootpw`** in that file | per-user Defaults | They take precedence over global Defaults wherever they sit |
| How the change is confirmed | grep for `NOPASSWD` (what failed); `sudo -l -U`; **ask sudo as the user**: `runuser -u <user> -- sudo -n -k true` | **ask sudo**; the rule text only if sudo can't be asked (no `runuser`, `requiretty`) | It is the effective result of every rule, file order and Defaults line. The reply says which was used (`checked: sudo` or `rules`) |
| A backup onto a full or pulled USB drive hung forever: the writer failed, but `tar` was waited for with its pipe still open, so it stayed blocked writing; its error output was thrown away | **close the pipe, kill the child if writing failed, then wait; read stderr on a thread** | `pipe_from_child` in `netd_admin/backup.rs` | Fails at once with the real error ("No space left on device") plus what `tar` said |
| A backup header could ask Argon2 for up to 1 GiB (also 10 passes, 16 lanes), enough to kill the root helper on a 512 MB board | lower limits; **64 MiB, 4 passes, 4 lanes, checked before hashing** | `kdf_params_ok` | Over three times our own 19 MiB; fits beside the server on a Pi Zero or Pi 3. The salt must also be 8–64 bytes |
| A plain `.tar.gz` (not encrypted, so not authenticated) could carry an account list; "identity = backup" would create those accounts with sudo and SSH keys | accept; ask for confirmation; **ignore the account list of unencrypted archives** | ignore it, with a warning in the restore report | Plain archives date from before encrypted backups (D107) and never had that list, so only a hand-made archive would; settings and files from them still restore as before |

## D112 — Adding a backup file back to the list

Backups could be made, downloaded, restored and deleted, and a file could be restored directly, but a downloaded backup couldn't be put back into the list to keep. Selected by: user (asked for upload into the list); the details by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| What can be added | any file; **encrypted TapKVM backups only** | `.tapkvmbak` with a readable header | A plain `.tar.gz` isn't authenticated (D111); it can still be restored directly with "Restore from a file" |
| Checked when | decrypt the whole file on upload; **header now, everything on restore** | header | A backup from another device may need its recovery passphrase, which an upload doesn't ask for; restore checks every part before anything changes (D108) |
| Its name | the file name the browser sent; **built from its header** | `tapkvm-backup-<host>-v<version>-<created>-uploaded.tapkvmbak`, only letters, digits, `-` and `.` | Never a path or a name chosen by whoever made the file; the same backup uploaded twice gets the same name and is refused as "already in the list" |
| Kept how long | as its original kind; **like a manual backup** | kind `uploaded`, never deleted automatically | An old scheduled backup uploaded on purpose would otherwise be deleted by the 90-day rule at the next scheduled run |
| Access | **elevated `system.manage`, audited `backup.upload`** with the stored name | | The same as downloading, restoring and deleting backups |
| Where it goes | **the configured backup folder**, received under a temporary name first | | Same checks as making a backup there (storage location, drive really mounted, free space); a failed or cut-short upload leaves nothing behind |

## D113 — Web terminal allowed by root, checked by the root helper

The web terminal (D66) gives a shell, possibly as root. Until now the server decided whether it was on (a setting in its own database) and the root helper started a shell for whatever account the server asked for. A compromised server could therefore turn it on and get root. External audit finding SEC-1. Selected by: user (the audit's fix); the details by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| Where the decision lives | the server's database; a file the helper owns; **`[terminal]` in `/etc/tapkvm/config.toml`** | config file (root-owned, 0644) | Only root can write it; the server can read it (to explain a refusal), and it is already the device's root-owned configuration |
| Who checks | the server only; **the root helper, for every terminal**, plus the server for clear messages | helper re-reads the file each time | The helper doesn't trust the request; a change applies to the next terminal without a restart |
| Default | allowed; **not allowed** | off until `sudo tapkvm-server admin terminal allow` | A fresh install has no remote root shell |
| Root | allowed with the rest; **only when named** (`--user root`) | named | "Any normal account" (uid ≥ 1000) never includes root by accident |
| A doubtful file | fall back to the old behaviour; **treat as not allowed** | not allowed | Missing, unparsable, not owned by root, or writable by group/others: it isn't root's decision |
| Changing it | edit the file by hand; **`admin terminal allow|deny|status`** (root only), keeping the rest of the file | CLI, `toml_edit` | Comments and other settings stay; written atomically; the change is in the audit trail (`terminal.policy` via the control socket) |
| Audit | open only; **refused, opened and closed** | `terminal.refused`, `terminal.shell`, `terminal.closed` (with duration), from the helper | The record doesn't depend on the server reporting it |

## D114 — Off-box audit forwarding

The audit trail is hash-chained on the device (D21), but a device that is lost or tampered with takes its record with it. Auditors expect a copy elsewhere. Selected by: user (asked for syslog UDP/TCP/TLS and a webhook); the details by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| What is sent | everything in the event log (that is `syslog.target`, G18); **every audit entry** | each entry once, after it is written | Separate from the event log: different receivers, different guarantees |
| Format | plain text; JSON; **RFC 5424 with structured data** | `[tapkvm-audit@32473 id actor ip action target result hash]` + a readable message; facility local4, notice for success, warning otherwise | Any syslog server or SIEM parses it; the chain hash lets the receiver verify its copy. 32473 is the enterprise number RFC 5612 reserves for documentation (no registration needed) |
| Transports | UDP; TCP; TLS; **all three plus an HTTPS webhook** | `udp://`, `tcp://` (RFC 6587 octet counting), `tls://` (RFC 5425), `https://` (JSON batches of up to 100, through curl like the alerts) | UDP for simple setups, TLS for anything leaving the LAN, webhooks for log services. Plain `http://` is refused: entries must not cross the network in clear text |
| TLS trust | none; **system CA bundle**, or **a pinned certificate** | pin optional (SHA-256) | A home SIEM often has a self-signed certificate; pinning is safer than "accept anything" |
| Blocking | wait for the receiver; **bounded queue, never wait** | 1,000 entries; when full, drop and count | Logging must never stall a request or the video (AGENTS rule 4); dropped entries are still in the local trail, and the count is shown |
| While unreachable | drop at once; **keep and retry stream targets** with a growing pause (≤ 1 min) | | A collector restart loses nothing up to the queue size |
| Who may change it | `settings.manage`; **`security.manage`, elevated, audited** | | Turning it off removes a control an auditor relies on; the change is itself the first entry the new target receives. A webhook's path and query (often a token) are not written to the trail |

## D115 — Access Review export and shorter app sign-ins

Two access-hygiene items from the audit: a periodic access review needs one list of who can do what, and app sign-ins lasted a year by default. Selected by: user (the audit's items); the details by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| Review contents | TapKVM users only; **every way in** | users (role, groups, effective and direct permissions, authenticator, disabled), groups, live admin-page sessions, app sign-ins (with expiry), camera logins, Linux accounts (sudo, passwordless sudo, SSH keys) from the root helper | A reviewer signs off on access, not on one table. If the helper can't be reached, the file says so instead of silently leaving the section out |
| Format | **JSON and CSV** | `GET /api/access-review`, `?format=csv` | JSON for tools, CSV for a spreadsheet; CSV fields starting with `= + - @` are prefixed with `'` (no formula injection) |
| Who | `users.view`; **`audit.view` + `users.view`, elevated** | | It lists everyone's rights; each export is audited (`access.review`) |
| App sign-in lifetime | 365 days (G25); **90 days by default, 365 at most** | `session.app_token_days` 1–365, default 90 (`server.device_token_days` in the config file) | A lost TV or laptop is signed out within a quarter unless the owner chooses longer |
| Lowering it | only new sign-ins; **also sign-ins already issued** | each ends at most N days after it was issued | Otherwise "lost devices are out within N days" isn't true for the devices that matter. Raising it never lengthens existing ones |
| Off-switches (also asked) | | RTSP: listener stops, port closed; MQTT: connection ends, availability goes `offline`; RDP: listener stops, port closed | Already so; now each is checked in the end-to-end suite |

## D116 — Icons for the desktop app

The admin page's icons come from `logo.svg` (D63); the desktop app had none. Selected by: user (asked for the new assets everywhere); the details by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| Source | separate artwork; **the same `logo.svg`** | `cargo xtask icons` renders everything | One source; a test fails if a committed icon no longer matches the logo |
| Window and task bar | toolkit default; **the 192 px icon embedded** | decoded with the `png` crate already used | No new dependency |
| macOS | none; **`tapkvm.icns`** (16–1024 px, PNG entries) in `TapKVM.app` | written by xtask, no `iconutil` needed | Builds on any OS |
| Windows | icon resource in the .exe (needs a resource compiler); **`tapkvm.ico` next to it** for the Start menu shortcut and the Apps list | `.ico` | No C toolchain or resource compiler |
| Linux packages | desktop launcher; **none** | | The packaged Linux client is the headless TV build (no window) |

## D117 — Third-party notices

Before publishing, every component others wrote should be listed with its licence in a file people read, not only in the machine-readable SBOM. Selected by: user (asked for `THIRD_PARTY_NOTICES.md`); the details by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| How it is made | by hand; **generated from `cargo metadata`** (`cargo xtask notices`) plus a short hand list of non-crate parts | generated | 800+ crates change with every dependency update; `scripts/check.sh` fails when the file is stale (`--check`) |
| Which crates | the server binary's only; **every crate in `Cargo.lock`** | all, grouped by licence | Same rule as the SBOM: a superset of any one binary (the desktop app's macOS/Windows crates too) |
| Not crates | **xterm.js, its fit add-on, Inter, Tailwind's generated CSS** | | These ship in the admin page; the patched IronRDP crates are marked as copies in `third_party/` |
| Where it ships | repo only; **repo and every package** | `.deb`/`.rpm` doc folder, `TapKVM.app` Resources, the Windows zip (`.txt`, CRLF) | Whoever installs a package gets the notices with it |

## D118 — Release signing key made automatically, a new key for TapKVM

The release key (D89) had to be made by hand before the first signed release, and the one that existed came from before the rename. Selected by: user (create the keys and automate that in the build when they are missing; new keys with the TapKVM name); the details by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| The earlier key (`ec760ce87d39cd4e`) | keep it; **retire it** | retired: its public key removed from `deploy/update-keys/`, its private key moved to `~/.config/tapkvm/retired/` (not deleted) | Owner's choice: a clean key for the TapKVM release. No device in use trusts it (the test device was wiped), so nothing breaks |
| Naming | `<id>.pub`; **`tapkvm-release-<id>.pub`** | | The key itself is only hex (no room for a name); the file says whose key it is. Devices trust every `*.pub` in `/etc/tapkvm/update-keys/`, whatever the name |
| When a key is missing | stop and tell the owner; **make one** in `release.sh bump`/`build` | make one, except in CI | One command makes a release; a key made on a CI runner would exist nowhere else, so CI must get it from the secret |
| Wrong key | sign anyway; **refuse** unless it verifies against a committed public key | refuse | A release signed with a key devices don't trust can't be installed |
| A key made during `build` | leave it uncommitted; **commit the `.pub` and move the local tag** to that commit | | The public key belongs in the release it signs; refused if the tag was already pushed |

## D119 — fail2ban, needrestart, apt-listbugs and libpam-tmpdir in the admin page

Four Lynis suggestions (DEB-0880, DEB-0831, DEB-0810, DEB-0280) should be shown where they matter, managed from the page, checked by the Security checks with a Fix, and must not conflict with TapKVM or the rest of the system. Selected by: user (show them in the portal and allow managing them; a dashboard widget; new SOC 2 suite checks with Fix buttons where needed; handle all conflicts, logical or in code); the details by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| Where each one shows | one "tools" page; **next to what it affects** | fail2ban: Security checks → Fail2ban + a dashboard widget; needrestart: System → Restarts + a dashboard widget; apt-listbugs: the Packages card (pending updates); libpam-tmpdir: the Web terminal card | The owner asked for each where it is used |
| Installing | a separate install path; **the Security checks Fix** (hardening items `fail2ban_on`, `needrestart_on`, `listbugs_on`, `pam_tmpdir_on`, D102) | | One way in; the daily "Keep hardening applied" job keeps an installed tool installed |
| Removing | leave the hardening list alone; **remove the item from it** | | Otherwise the daily job would reinstall what the admin removed |
| Other OSes | try anyway; **report unsupported** | fail2ban everywhere; needrestart on apt and dnf; apt-listbugs and libpam-tmpdir on the Debian family only | The Security checks skip what this OS can't have instead of warning forever |
| needrestart mode | its default (interactive/automatic); **list only**, with automatic as an option | list only | Restarting services is the admin's call |
| needrestart and TapKVM | trust its defaults; **never restart `tapkvm-*`, NetworkManager, wpa_supplicant, systemd-networkd, hostapd, dnsmasq, logind, getty, user@** in either mode, from the page or the Fix; kernel and microcode pop-ups off | | A restart of `tapkvm-server` during an update cuts the web terminal the update runs in; the network ones drop the Wi-Fi the page is reached over |
| Package runs TapKVM starts | as they are; **`NEEDRESTART_MODE=l`, `APT_LISTBUGS_FRONTEND=none`, `DEBIAN_FRONTEND=noninteractive`, apt lock wait 300 s** (root helper, installer, deploy script) | | Nothing may stop to ask a question no one can answer; a running daily check no longer fails an install |
| Upgrades in the web terminal | quiet; **interactive** | | That is where apt-listbugs' warning is meant to be seen and answered |
| fail2ban limits | fixed; **editable**: 2–20 tries, 1 min–24 h window, 1 min–7 days ban, up to 20 never-banned addresses (validated as IP/CIDR) | | Values outside these ban no one or lock the admin out; loopback is always exempt and "Add my address" adds the admin's own |
| fail2ban vs the firewall | share TapKVM's table; **fail2ban's own table** | | TapKVM's firewall only ever replaces `inet tapkvm`, so neither wipes the other's rules |
| Re-applying fail2ban | rewrite defaults; **keep the admin's limits** | | The daily job must not undo settings |
| Removal | `apt autoremove` too; **only the named package** | | Nothing else the system relies on may go with it |
| New security checks | **`needrestart_on`, `listbugs_on`, `pam_tmpdir_on`** (Fix installs), **`services_current`** (services still running replaced libraries; Fix restarts the unprotected ones) | | From needrestart's last check (page, dashboard or the new daily "Check services needing a restart" job); a fresh scan takes up to 2 minutes on a Pi Zero, too slow for the checks page |
| Permissions | **viewing:** `dashboard.view` (tools, needrestart), `compliance.view` (fail2ban), `settings.view` (bug check result); **changing:** `security.manage` (fail2ban, libpam-tmpdir), `system.manage` (needrestart, apt-listbugs); every change elevated and audited | | Same split as the rest of the page |

## D120 — Web terminal for several Linux accounts, chosen from a list

The web terminal ran as one Linux account, typed as text. Selected by: user (a dropdown of all accounts; the web terminal enabled or disabled per user, for several users); the details by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| Choosing the account | typed name; **a list of the accounts a terminal may run as** | tick boxes: login accounts (uid ≥ 1000 with a login shell), root only when root's policy (D113) names it | No typos; the list shows what root's policy permits |
| How many | one; **several (up to 8)** | several | Different admins use different Linux accounts |
| Opening | always the same account; **"Open as" picker when more than one is on** | picker; without a choice the first account is used (the package buttons use it) | One click when there is one account |
| An account that is not on | fall back to the first; **refuse and audit** | refuse | A request for another account must never become a shell as someone else |
| Storage | a new setting; **the existing `terminal.user`, names separated by spaces** | existing key | Backups, the settings command line and older values keep working: one name is a list of one |
| Root's policy (D113) | checked once; **checked for every account when saving, and by the root helper for every terminal** | unchanged | The server is still not trusted with this |
| Security check "Web terminal is off" | first account only; **the riskiest account decides** | fails if any account is root or has passwordless sudo | One risky account is enough to be root |
| Who may open it | per Linux account; **unchanged: the Web terminal permission** | | Anyone with the permission may use any account that is on; per-person accounts would need a mapping nobody asked for |

## D121 — The installer installs the security tools, once per device

The four tools of D119 were only installed from the admin page. Selected by: user (the installers for fail2ban and the others did not install anything; multi-OS, multi-architecture and multi-SBC; look at how the bundler and installer work first); the details by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| Where the package names live | shell `if apt …` branches; a second list in the binary only; **`distros/<os>/packages`**, like every other package, with a new condition `@security-tools` | the existing lists | One mechanism for every OS: a package a distribution doesn't have is skipped with a note, never an error; nothing depends on the CPU type or the board |
| Which OS gets what | all four everywhere; **what each distribution packages** | Debian, Raspberry Pi OS, Armbian: all four; Ubuntu: all but apt-listbugs (it asks Debian's bug tracker and does not install cleanly there; found by the container test); Fedora and Enterprise Linux (EPEL): fail2ban, needrestart; openSUSE and Arch: fail2ban | A test fails if a list and the server's support table (`netd_tools::supported`) disagree |
| Default | opt-in; **installed by default**, `--no-security-tools` skips | default on | The owner expected the installer to do it; they close Lynis findings on a fresh device |
| How often | at every installer run; **once per device** (marker `/etc/tapkvm/security-tools.offered`, also written when declined; removed by `--reset`) | once | An update must not reinstall a tool an admin removed in the page, nor install what was declined |
| TapKVM's settings for them | written by shell; **by the server**: `tapkvm-server admin tools enable --once` adds the hardening items and makes the "Keep hardening applied" job due | the server | The jail file, needrestart's protected services and the PAM profile are written by the same code as the Fix buttons |
| Waiting | the installer waits for the server to finish; **it doesn't** | background, a few minutes after start | The package step already installed them; only the settings remain, and a slow board must not hold up the installer |
| Other ways in | each its own handling; **all through `scripts/setup-pi.sh`** | `scripts/deploy-pi.sh`, the `.deb`/`.rpm` wrapper `/usr/share/tapkvm/setup-pi.sh` and the signed update (`scripts/update-apply.sh`) all run the same package step, so an existing device gets the tools once at its next update; the Docker server image is left alone (no systemd or SSH daemon in a container); `scripts/pi-smoke.sh` reports them | One code path to keep right |
| `.deb`/`.rpm` packages | Depends; Recommends; **Suggests** | Suggests | A package install must not pull in a ban daemon by itself; the admin page offers them with Fix |
| Command line | none; **`admin tools status` / `admin tools enable [NAME…] [--once]`** (enable: root only, audited `tools.enable`) | | The same thing by hand over SSH |
| Daily job's time limit | 90 s; **30 minutes** for putting hardening back | | Reinstalling a package on a Pi Zero takes many minutes; the job timed out while the root helper was still working |

## D122 — Hardware inventory: System → Hardware and two dashboard cards

The page showed the model, processor and usage, but not what the device is made of: its network interfaces, disks, PCI and USB devices, sensors. Selected by: user (full system information: network interfaces such as Bluetooth, Wi-Fi, Ethernet and USB, MAC addresses, device IDs, PCIe cards, and storage such as SSDs, HDDs, SD cards, eMMC and M.2; multi-architecture, multi-platform and multi-OS); the details by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| Where the data comes from | tools (`lshw`, `lspci`, `lsblk`, `ip`, `sensors`); **the kernel's own tables** (`/sys/class/net`, `/sys/class/bluetooth`, `/sys/block`, `/sys/bus/pci/devices`, `/sys/bus/usb/devices`, `/sys/class/hwmon`, cpufreq, DMI, the device tree, `getifaddrs`) | kernel tables, in `hwinfo.rs` | No extra packages, no root helper, no output formats that differ between distributions; the same code on ARMv6, ARM64, RISC-V and x86 |
| A table a system lacks | an error; **an empty list** | empty | A Pi Zero has no PCI bus, a PC no device tree; the page says so instead of failing |
| PCI device names | bundle the list (1.3 MB); **the system's `pci.ids`** (packages hwdata or pciutils) when present, numbers otherwise | system's list | Kept current by the distribution; the page says why names are missing |
| Storage kinds | a new classifier; **the one the Health page uses** (SD card, eMMC, NVMe SSD, SSD, hard disk, USB drive) moved into `hwinfo.rs` and shared | shared | One answer on both pages; "M.2" is shown as NVMe (PCIe) because the slot shape is not knowable from software |
| Hardware addresses and serial numbers | everyone; nobody; **people who manage the network or the system** | `network.manage` or `system.manage` | They identify the device; the same rule as the neighbour list (D54). The page says when they are hidden |
| Where it shows | the dashboard only; **System → Hardware** (everything, with Download as JSON) plus dashboard cards *Network interfaces* and *Disks* | both | The dashboard stays a glance; the full list is one click away |
| Root-only facts | leave out; **ask the root helper for the two that matter** | `HardwareRoot` | Memory modules (slot, size, kind, speed, maker, part, serial) and a PC's serial number are in the SMBIOS table only root can read; `hwinfo::memory_modules` parses the raw table (no `dmidecode` package). Boards without SMBIOS answer with nothing. Disk condition stays on Health (D103) |
| Video, sound, power | leave to the Video and Audio pages; **list them too** | listed | The capture board and bridge chip are the heart of this device; `/sys/class/video4linux`, `/proc/asound/cards`, `/sys/class/power_supply` |
| Taking the list away | built in the browser; **a server download, audited** | `GET /api/system/hardware/download`, audit `hardware.download` ("with identifiers" / "without identifiers") | The file can hold MAC addresses and serial numbers; who took it is evidence |
| Noticing changes | none; on every page load; **a job, "Watch for hardware changes"** (hourly by default; off / hourly / daily) | job `hardware` | Compares interfaces, Bluetooth, disks, PCI, video and sound devices with the last run; each part that appeared or went is audited (`hardware.added`, `hardware.removed`) and logged as a warning, which reaches alerts. The first run only records |
| What the watch leaves out | everything is watched; **not virtual interfaces and bridges, plain USB devices, sensors, power** | left out | Containers create interfaces all day and keyboards come and go: noise would bury the disk that was swapped |
| What a change is recorded as | with addresses and serial numbers; **words without identifiers** (the stored comparison key has them) | words | A swapped disk of the same model is still noticed; the audit trail and alerts don't spread serial numbers |
| Diagnostics bundle | unchanged; **add `hardware.json`** | added | One file answers "what is this box" in a support request |
| Permission to view | `settings.view`; **`dashboard.view`** | dashboard.view | It is what the dashboard cards need |

## D123 — A release builds its own Windows and viewer binaries, and refuses left-over ones

Found while building 1.0.3: `scripts/release.sh build` built the five Linux targets and then packaged whatever Windows and Linux viewer binaries lay in `dist/`. Releases 1.0.1 and 1.0.2 therefore carried the viewers built for 1.0.0 (same code, since the viewer had not changed, but reporting 1.0.0), and nobody noticed that the Windows build of the server had stopped compiling when `netd_tools.rs` (D119) used Unix-only modules. Selected by: agent; the user asked for every build, the viewers included, and for tests so that nothing fails unnoticed.

| Question | Options | Selected | Why |
|---|---|---|---|
| What a whole release builds | five Linux targets; **every target `build-all.sh` knows, with the Windows server and viewer and the Linux viewer** | everything (when no target list is given) | A broken Windows build now stops the release |
| Left-over binaries | trust the folder; compare file dates; **each build folder records the version it was built from** (`version=` in `VARIANT`) and the release refuses another version | recorded and checked | Dates lie after a checkout; the version is what matters |
| Windows code in the server | let it break; **Unix-only functions are marked `#[cfg(unix)]`** in `netd_tools.rs` | marked | The server builds on Windows again (as a development aid; it is not a supported device OS) |
| The earlier releases | rebuild 1.0.1 and 1.0.2; **leave them, say so here** | left | Local, never published; 1.0.3 is the first with matching viewers |

## D124 — The desktop viewer as a finished app: menu bar, dialogs, a profile per server

The viewer was one toolbar over the picture and a plain list: no menus, no dialogs, no settings beyond the volume, nothing that said whether the link was encrypted or which mouse the box presents. Selected by: user (a settings page per server connection profile; a menu bar and dialog boxes, which were missing; a polished desktop app; a viewer only, not a server management platform; absolute mouse by default); the details by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| Scope | add server management (users, video settings) to the app; **viewer only** | viewer only | The user's line. Everything the box does stays in its admin page; the app links to it (Help → Open the box's admin page) and says where a setting lives |
| Where commands live | toolbar only; **one list of actions** (`gui/actions.rs`) behind the menu bar, the toolbar and the keyboard | one list | The three can't disagree; a test checks no key is bound twice and that only Ctrl+Alt shortcuts work while controlling |
| Settings per server | app-wide only; **a profile in each saved server** (`[servers.profile]` in `client.toml`): reconnect, unencrypted LAN video allowed, picture size and smoothing, fullscreen at start, statistics, sound on, own volume, take control at connect, pointer shown, scroll speed and direction, ask before power, notes | profile | A DVR on a rack and a PC on a desk want different things. Default profiles are not written, so old files stay as they were and behave as before |
| App-wide settings | none; **Preferences**: theme, size, toolbar, status bar, default server, connect at start, ask before closing while controlling, device name, snapshots folder, update check | Preferences | What belongs to the computer, not to a server |
| Encryption shown | nowhere; **always in the status bar**, in Connection details with the certificate fingerprint, and in the statistics | shown | The box may offer unencrypted LAN video (D62); the user must be able to see which link they are on, and refuse it per server ("always TLS") |
| Mouse type | a viewer setting; **the box's setting, shown in the viewer** | shown | It is which USB device the box presents to the source: one value for all viewers. Absolute is and stays the default (D98); the web preview assumed "relative" until the box answered, now "absolute" |
| Relative mouse in the viewer | positions, as before (the box converts them); **the window holds the pointer and sends movement** (`kvm_move`), like the browser's pointer lock | movement | It then feels like a plugged-in mouse; the pointer is given back for dialogs, the fullscreen menu and when control ends |
| Keys the local system keeps | not sendable; **Control → Send keys** (Ctrl+Alt+Del, Alt+Tab, Alt+F4, Windows key, Print Screen, Linux consoles…) | menu | A KVM without Ctrl+Alt+Del is not one |
| Dangerous clicks | send at once; **ask first** for the power button and Ctrl+Alt+Del (a profile can switch the question off); ask before closing the window while controlling; ask before forgetting a server | ask | One wrong click must not restart a machine |
| Dialog boxes | separate windows; **modal boxes in the window** (egui `Modal`) | modal | Works the same on Windows, macOS, Linux and under Wayland; no second window to lose |
| Folder for snapshots | a file dialog (a new dependency); **a text field with the default shown** | text field | No new crate for one path |
| Fullscreen | bars stay; **everything hidden, back at the top edge** | hidden | The picture is the point |
| Tests without a screen | none; a screenshot-diff crate; **draw every screen and dialog with egui headless and read the text back** (`gui/ui_tests.rs`), plus pure tests for profiles, input and actions | headless text | No new dependency, runs in CI, catches a screen that panics or loses a control |
| Seeing it | only by hand; **a debug build saves a PNG of every screen** (`TAPKVM_UI_SHOTS=<folder>`, `gui/shots.rs`) | debug-only | The look was checked from these pictures; compiled out of release builds |

## D125 — Mouse type and stream quality from the viewer

The viewer showed which mouse the box presents and which quality level it sends, but both could only be changed in the admin page. Selected by: user (choosing absolute or relative mouse, and stream bitrate, resolution and similar, from the viewer too, since they concern the viewer); the rules by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| How an app changes them | let app sign-ins call the admin API; **two fields on a new stream message** (`tune`), answered with `tune_result`, with `tune_options` saying what this connection may change and the choices | stream message | App tokens last a year and can otherwise only watch; the admin API stays closed to them. Remote control and power already travel this way. Older servers and viewers skip messages they don't know |
| Who may change the mouse type | anyone with `kvm.control`; `security.manage` as in the admin page; **only the connection that holds remote control** | the controller | It is the one using the mouse, and it already holds the keyboard of the source. Somebody who is not controlling can't pull the mouse away from the person who is |
| Who may change the quality | anyone watching; **`settings.manage`**, the permission the admin page asks for the same setting | `settings.manage` | One encoder: the picture is the same for every viewer, so it is a setting of the box, not of a viewer |
| What "quality" offers | free width, height, fps and bitrate; **Automatic, or one level of the box's ladder**, each shown as size, rate and Mbit/s | the ladder | The levels are what the board's encoder can do for this source (D5); free values would let a viewer ask for what the hardware can't deliver. The size of the HDMI signal itself is the source's setting |
| Unencrypted LAN video link | allowed; **refused** | refused | Like control and power: nothing that changes the box travels unencrypted |
| Changing the mouse type | silently; **always a question first, control ends, the USB device is set up again** | question | The source sees keyboard and mouse unplugged and plugged in again, for everyone |
| Record | none; **audit trail** (`kvm.change`, `settings.change`, marked "from a viewer") | audited | Same actions as from the admin page |

## D126 — Every program for every platform we can build; macOS from a script on a Mac

The release had the desktop viewer for Windows x64 and Linux x64 only, and no macOS files. Selected by: user (viewers for Windows and macOS on Apple silicon, and ARM releases of the viewer; the same for server, client and CLI; never remove a platform, only add; for macOS both a universal or Intel build and one optimized for Apple silicon; everything that works on the owner's Linux PC works there too); how by: agent.

| Question | Options | Selected | Why |
|---|---|---|---|
| Linux viewer for ARM | build on an ARM machine; emulate (slow); **cross-build in the existing image with zig**, Debian's ARM sound library beside the x64 one | cross-build | The viewer links only the C library and the sound library; windows and graphics are loaded at start. Tried: both build in under two minutes |
| C library version for them | the newest; **glibc 2.36** | 2.36 | Debian 12, Raspberry Pi OS bookworm, Ubuntu 24.04 and newer, and it matches the sound library taken from Debian 12 |
| Windows on ARM | leave to x64 emulation; **`aarch64-pc-windows-gnullvm`**, viewer and server | native | Same zig toolchain. The server needed the unwind library named at link time (the viewer gets it through its C++ code) |
| ARMv6 and RISC-V desktop viewers | add; **not now** | not now | ARMv6 is too slow for software decoding; RISC-V has no Debian 12 sound library in the image. The command-line client with GStreamer stays for both |
| macOS | cross-build with a copied SDK; **`scripts/build-macos.sh`, run on a Mac** | on a Mac | Apple's frameworks come with the macOS SDK, licensed for Apple hardware only |
| Which Mac builds | universal only; **three sets**: `apple-silicon` (`target-cpu=apple-m1`, which every Apple Silicon Mac runs), `intel`, `universal` (the two joined) | three (replaced by D147: Apple Silicon only) | The user asked for both. The universal app's ARM half is the same optimized code |
| macOS in the release | required; **added when `dist/macos/` holds this version** | when present | A release made on the Linux PC can't make them; one made on a Mac, or after copying the folder over, has them |
| Server on Windows and macOS | leave out; **ship as it is, labelled "for trying things out"** | ship | The user asked for the same platforms for every program. Capture, the USB gadget and the installer are Linux-only and the docs say so |
| Scripts on macOS | a second set; **one set without GNU-only tools** (perl for in-place edits, `shasum` fallback, no `mapfile`, `timeout` only when present) | one set | The version-bump edits were run old and new on copies of the real files: identical output |
| Keeping it true | by hand; **a test** reads the build script's target lists and checks each has an update key, is packaged by the release script and is listed in BUILD.md | test | A platform can't be added in one place and forgotten in another |
| CI | leave; **the same scripts in GitHub Actions**: the cross job makes the new targets, the macOS job runs `build-macos.sh`, a `coverage` job publishes the unit-test coverage report | same scripts | CI and a developer's machine can't drift apart. Not run yet: the repository has never been pushed |

Not run on a Mac yet: the Mac script and the scripts' macOS paths are checked for syntax and for unchanged behaviour on Linux only.

## D127 — Remote Desktop: name a monitor in "reset graphics"

Remmina 1.4.43 with FreeRDP 3.33 (Ubuntu 26.04) signed in and showed a blank white window. Its log said `rdpgfx_recv_reset_graphics_pdu: … monitorCount[0] is 0`: the client refused the server's "reset graphics" message because it listed no monitor, closed its graphics channel, and never acknowledged a frame, so the server stopped sending after three. The FreeRDP used when D65 was tested accepted an empty list. Selected by: agent (fix for a reported bug).

| Question | Options | Selected | Why |
|---|---|---|---|
| The reset message | the library's own (no monitor); **our own with one primary monitor covering the picture**, sent before each surface is created | one monitor | What Windows servers send; old and new clients accept it |
| An app that can't show H.264 (Ubuntu's FreeRDP is built without it and doesn't say so) | a notice only; **still pictures**: decode each keyframe on the box (`openh264`) and send it through the library's classic bitmap path, which sends only what changed | still pictures | Remote Desktop with control from any app; about one picture a second is enough for a BIOS or DVR menu |
| When to switch | never; on a capability flag (not sent); **no H.264 graphics 4 s after sign-in, or no acknowledgement for 3 s after the first H.264 frame**; logged and audited once (`rdp.stills`) | by behaviour | The only signal such apps give |
| Cost | decode every frame; **keyframes only**, one at a time, dropped when the decoder is busy | keyframes | A Pi Zero can't decode 720p at full rate next to the encoder |
| Test | by hand only; **a unit test** that drives the graphics server and reads the queued bytes: one monitor, right size, before "create surface", again after a size change | unit test | The exact bytes are what the client judges |

## D128 — VNC server

The owner asked for VNC next to Remote Desktop, with the same integrations. RFB 3.8 is spoken directly in `vnc.rs` (no library; no new dependency: `flate2` and `openh264` were already in the lockfile).

| Question | Options | Selected | Why |
|---|---|---|---|
| Sign-in | classic VNC password (one shared password, 8 characters, DES); none + rely on the network; **VeNCrypt X509Plain only** (TLS with the box's certificate, then TapKVM username and password) | X509Plain only | The classic password would be a way around accounts, rate limits, MFA and the audit trail. TigerVNC and Remmina know VeNCrypt |
| Authenticator | no MFA over VNC; **the code typed after the password**, as for Remote Desktop (D65) | after the password | VNC must not be a way around MFA |
| Permission | reuse `rdp.connect`; **a new `vnc.connect`** (in *Operator*, *Remote desktop user*, *Administrator*) | new | Each way in can be granted and removed alone |
| Picture for apps with "Open H.264" (encoding 50) | decode and re-encode; **the encoder's stream unchanged**, one frame per request, starting at a keyframe | unchanged | No CPU on the box |
| Picture for every other app | refuse; **still pictures**: keyframes decoded on the box, compared in 64-pixel tiles, changed tiles sent as ZRLE (raw tiles through zlib) or Raw, in the app's pixel format (8, 16 or 32 bits, true colour) | still pictures | Same fallback as Remote Desktop (D127); most VNC apps have no H.264 |
| Connections | one, like Remote Desktop; **up to 3** (each is a viewer; remote control still has one holder) | 3 | Nothing in RFB needs a single slot; the cap bounds decoder threads |
| Where it answers | anywhere; **home-network and VPN addresses only**, after the per-address limiter | local only | Same rule as Remote Desktop and RTSP |
| Integrations | settings `vnc.enabled`/`vnc.port` (security settings), `/api/vnc`, firewall rule while on (firewalld service `vnc-server` on 5900), port-clash check, security check `vnc` with fix `vnc_off`, "control without MFA" check, audit `vnc.settings`/`vnc.login`/`vnc.end`, *Who's watching* | all, as Remote Desktop | The owner's request |
| Installers and build scripts | add packages; **nothing to add** | nothing | Pure Rust in the server binary, a default feature (`vnc`) on every target; no OS package, service or port file on any distribution |
| Clipboard | pass on; **read and discard** | discard | Typing into the source from a clipboard is the Type text feature, with its own rules |

Not done: Tight/JPEG encodings (more CPU than ZRLE for no gain at one picture a second), the classic password (see above), a cursor shape.

## D129 — "No HDMI signal" in Remote Desktop and VNC

Found when the owner's Remote Desktop window was white although the session was fine: the source had stopped sending, and with no frames the server sent nothing. The admin page and the viewer say "no signal"; these apps showed a blank window.

| Question | Options | Selected | Why |
|---|---|---|---|
| What the app sees with no source | nothing (blank); the last picture; **a notice** ("NO HDMI SIGNAL / CHECK THE SOURCE AND ITS CABLE") after 3 s without video | notice | A blank window looks like a broken server; a stale picture looks like a frozen source |
| How it reaches the app | a bitmap path per protocol; **one H.264 keyframe**, drawn and encoded once per size (`notice.rs`, `openh264`), handed to the session as if it came from the encoder | one keyframe | It takes the paths that already exist: unchanged to apps with H.264, decoded to a still picture for the others (D127, D128). No second code path to keep right |
| Text | a font file; **a built-in 5×7 capital-letter font** | built-in | Two lines of text; no dependency, no file to ship |
| Coming back | keep sending deltas; **start again at a keyframe** (VNC: with "reset the decoder") | keyframe | The notice is another stream; deltas on top of it would be garbage |
| Other outputs (browser, viewer, RTSP) | also inject; **unchanged** | unchanged | They already show the state themselves; RTSP players time out, which Home Assistant handles |

## D130 — More HDMI modes in, a relative mouse for DVRs, platform names

Found with the owner's DVR connected for the first time. It sent 1280×1024 at 60 Hz whatever the box offered. The box captured it (encoded at 30 fps, scaled to 900×720) while the admin page said the board "cannot take" that mode. The picture looked almost square because that mode is 5:4. The DVR's pointer did not move in remote control. Measured on the device: with an absolute mouse the pointer never left its place; with a relative mouse it moved exactly one pixel per count at every step size tried (1 to 48 counts).

| Question | Options | Selected | Why |
|---|---|---|---|
| Which modes the TC358743 path accepts | the old rule (no more pixels a second than 1080p30); **what its two CSI-2 lanes carry** (972 Mbit/s a lane at 16 bits a pixel: 121.5 million pixels a second), up to 1920×1200 | the lanes | The old rule mixed up capturing and encoding. The encoder's limit is handled by dropping frames (the quality ladder), which is what already happened with the DVR. 1080p60 still does not fit and is still refused |
| Modes faster than any seen working (above 1280×1024 at 60 Hz, such as 1080p50) | refuse; **try them**, and if no picture arrives say the mode is at the board's limit before guessing HDCP | try | They fit on paper and other projects use them on the same chip, but nothing here has tested them |
| What the box offers the source (EDID) | only the profile's TV modes; **also the common computer modes at 60 Hz** (800×600, 1024×768, 1280×800, 1280×960, 1280×1024, 1440×900, 1600×900) and the small TV modes (480p60, 576p50, 720p24, 720p25), in every profile | also | Sources that do not use the 720p/1080p TV modes then see what they can send. They come after the preferred mode, so a source that follows it gets the same mode as before |
| 1080p at 50/60 Hz in the EDID | offer 50; **neither** | neither | 60 cannot be captured; 50 is untested and would be encoded at 25 |
| A 5:4 or 4:3 picture | stretch to 16:9; **keep the source's shape** | keep | Stretching distorts it. For 16:9 the source has to send a 16:9 mode (1280×720 on a DVR) |
| The mode limit on other receivers (RK3588 HDMI in) | same limit; **none from TapKVM** | none | The limit is the TC358743's lanes |
| A source that ignores an absolute mouse | detect it from the picture; switch by itself; **say so where the user is looking**: a line under the picture while controlling with an absolute mouse, and "DVRs" named in the mouse type texts of the page and the viewer | say so | Detection needs picture analysis and a pointer to find; the setting already exists and one sentence gets the user there. Absolute stays the default (the owner's choice, D125) |
| Windows viewer package name | `tapkvm-client-<v>-windows-…zip`; **`tapkvm-viewer-<v>-windows-…zip`** | viewer | The Linux ones are called viewer; the owner looked for the Windows viewer and did not find it |
| Windows viewer and its console window | two programs (a window one and a command-line one); hide the console after start (it flashes); **one window program that borrows the terminal it was started from** (`winconsole.rs`: attach to the parent console, point unset standard handles at it) | one program | The owner saw a PowerShell window open with every start. One program keeps updates and packaging as they are. The cost: a terminal does not wait for a window program, so its prompt returns before a command's output ends; `start /wait tapkvm-client …` waits. The build fails if the Windows viewer comes out as a console program |
| Raspberry Pi 3B and up | its own compiler target tuned for the Cortex-A53; **the existing ARM64 and ARMv7 builds under a platform name**: `scripts/build-all.sh pi-3`, one release download `tapkvm-<v>-raspberry-pi-3b-and-up.tar.gz` (server, client and viewer for 64-bit and 32-bit), and `PLATFORMS.md` in every build and release folder | name | The builds were already there but only under compiler names. A tuned target would need its own update channel for a gain too small to measure here; the generic builds run on every such board |

Not changed: the box cannot make a DVR send another mode; that is set in the DVR's own display menu. Not tested: any mode above 1280×1024 at 60 Hz; the server on a Pi 3B.

## D131 — The desktop viewer as a package, and a full-screen screen

The owner set up a Raspberry Pi 3B as a viewer and asked for a screen that only shows the box: full-screen, hardware decoding, started at boot, restarted after a crash. The first version lived inside the viewer deploy script (scripts/deploy-viewer.sh, `scripts/deploy-client.sh` since D144). The Linux desktop viewer itself shipped only as a `.tar.gz`.

| Question | Options | Selected | Why |
|---|---|---|---|
| Where the full-screen launcher lives | inline in the deploy script; **one file, packaging/viewer/tapkvm-viewer-kiosk** (`packaging/client/tapkvm-client-kiosk` since D144), installed by the package and by the script | one file | Two copies drift. The script, the `.deb` and the `.rpm` now install the same launcher |
| How it is turned on | the script writes a service and an autostart entry; **the launcher does it itself**: `tapkvm-viewer-kiosk enable [server]`, `disable`, `status` | the launcher | A package cannot know the user or the server; the person at the viewer can now turn it on without the script |
| What keeps it running | an autostart entry alone; a system service; **a service of the login user, started by the desktop's autostart**, which hands over the display; restarts after 3 s, never gives up | user service | It needs the user's display, so it belongs to the user's session; systemd does the restarting |
| Player | the viewer window full-screen (software decoding); **GStreamer with the board's decoder first** (`v4l2h264dec` on a Raspberry Pi), the software viewer after three short runs in a row | hardware first | A Pi 3B decodes 720p in hardware with room to spare and in software barely. The fallback keeps a picture on boards without a usable decoder. Hardware is tried again after the desktop restarts 
| Player, 1.0.15 | hardware first (above); the viewer window decoding in hardware (GStreamer into the window, software if that fails); **the viewer window by default, the hardware player when chosen** (`TAPKVM_KIOSK_PLAYER=hardware`, selected by: user: kiosk mode still lacked the viewer's top bars from normal mode) | viewer window | Measured on a Pi 3B with the 1.0.14 viewer (OpenGL drawing): the window shows 26 of 30 frames a second of the box's 1280×1024 picture on about 1.6 of its 4 cores. Reading the hardware decoder's frames back into a program reached 22 frames a second at most before any colour conversion (the board's video buffers are slow for the processor to read), so decoding in hardware into the window would be slower than software there. The hardware player (about half a core) stays for boards too slow for the window |
| Linux viewer packages | `.tar.gz` only; **`tapkvm-viewer` as `.deb` and `.rpm`** for x64, ARM64 and ARMv7 | packages | apt and dnf bring the sound library and recommend GStreamer; one command installs and removes it |
| Program name in the package | `/usr/bin/tapkvm-client` (conflicts with the headless package); **`/usr/bin/tapkvm-viewer`** | `tapkvm-viewer` | Both packages can be installed on one machine. It is the same program as `tapkvm-client` built with the window |
| Which C library the package asks for | a fixed number; **read from the program** (the newest `GLIBC_` version it uses) | read | The ARM viewers are built against an old one (2.35 symbols); the x64 viewer is built on the release machine and needs that machine's (2.43 on this one). The package says so honestly; apt then refuses where it would not start |
| Scripts in the package | create a user, enable the service; **none** | none | Nothing runs at install. The full-screen screen is off until someone turns it on |
| `deploy-viewer.sh` | always copy the program; **install the `.deb` with apt where there is one**, copy the program and the shared files elsewhere | package first | The package path is the one other people will use, so the owner's own viewer runs it |
| The x64 viewer for older systems | build it on the release machine (it then needs that machine's C library, 2.43); **cross-build it in the container against glibc 2.36, like the ARM ones** (image `tapkvm-cross:1.100.1-3`, with Debian's x64 sound library; the owner approved the download) | cross-build | One way of building all three; the x64 viewer and its package now run on Debian 12, Ubuntu 22.04 and newer |
| Converting the decoded picture on a Pi | `videoconvert` (software: a whole core of a Pi 3B, measured); nothing (the screen stayed empty); **`v4l2convert`**, the board's own, where GStreamer has it | `v4l2convert` | Measured on the owner's Pi 3B: 19% of one core against 101%, same full-screen picture |
| A full-screen screen on Windows and macOS | none (use the window's full screen); **`tapkvm-client kiosk enable/disable/status`** in the viewer itself: a LaunchAgent on macOS (kept alive by launchd), a "Run" entry for the user on Windows that starts a small supervisor loop (`kiosk run`); on Linux the command hands over to `tapkvm-viewer-kiosk` | in the viewer | The same feature on every desktop. No administrator rights anywhere. Everything that builds a file or a command line is a plain function tested on every system; only `launchctl` and `reg` run on their own system. Software decoding there. Not run on Windows or macOS yet |

Also in this round, for the Mac builds (never run yet): the build scripts no longer trip over the old bash that macOS ships (an empty list counted as unset there); `scripts/build-macos.sh --check` says whether a Mac has everything before an hour of compiling; after building, every set the Mac can run is started as the app and as both command-line programs, and the signature and the disk image are verified. The launcher script and the packages are Linux-only; Windows and macOS get the full-screen screen through `tapkvm-client kiosk`.

## D132 — Dead viewer connections give their place back

A viewer whose network dropped stayed counted for 3 to 14 minutes on the owner's Pi Zero. Every reconnect added another, and after a few Wi-Fi drops the Pi 3B screen was refused with "server full (6 viewers)", by five of its own dead connections. The 30-second silence check was there but never ran: control messages (the box's ping every 5 s, status) were sent with no time limit, so the connection's loop waited on a full send buffer until the kernel gave up on the TCP connection.

| Question | Options | Choice | Why |
|---|---|---|---|
| Sending to a viewer that stopped reading | wait for the kernel; **give up after 10 s, for every message**, as video already did | 10 s for all | A dead connection now ends within about 10 to 30 s, whatever the box was sending |
| A device reconnecting while its old connection is still counted | refuse it; replace every older connection of that device (two windows of one app would push each other out in turns); **remove only its connections silent for 20 s** | silent ones | A live app answers the ping every 5 s, so 20 s of silence is a dead connection. Applies always to the same device (or, without a device, the same user from the same address), so a reconnect never counts twice in Who's watching or in the quality controller |
| The box full, and some viewers silent | refuse; **remove every silent one first** | remove | Live viewers are never pushed out; RTSP, VNC and Remote Desktop have no heartbeat here and are never judged silent |
| How a removed connection ends | send "disconnected by admin"; **close it without that message** and log "silent, replaced by a new connection" | close | Nobody disconnected it, and the peer is gone anyway |

Tested over real stream connections (two silent connections of one device, full box, the same device gets back in, a live viewer of another device still refused) and in the hub (same device, same user and address, full box, no-heartbeat kinds). Not tested: the 10-second send limit against a real dropped network; it is the same limit video sends have had since D1.


## D133 — Stretched pictures, full-screen bars, board limits, more HDMI modes, updates from GitHub

The 1.0.11 round, from a day of use with a Pi Zero W box (DVR source at 1280×1024@60) and a Pi 3B screen: the hardware player sometimes showed only the top half of the picture until restarted over SSH; nobody could leave a full-screen screen; the Pi Zero ran at 80–100 % CPU and got hot enough for Wi-Fi drops; a 5:4 source showed with bars; installs over SSH or a `.deb` left the Update card saying "none yet".

| Question | Options | Choice | Why |
|---|---|---|---|
| Half picture in the full-screen hardware player | lower quality without changing size; **restart the player when the stream's picture size changes** | restart | A quality level changes the size (1280×1024 ↔ 900×720); a running GStreamer player kept the old buffers and showed part of the new frame. A restart costs about a second, only on a size change |
| Default picture mode (viewer, kiosk, admin page) | fit with bars; **stretch to the window**; fill (crop) | stretch | A KVM screen should use the whole screen; 5:4 and 4:3 sources on 16:9/16:10 screens looked small. Fit and fill stay one click away; the mouse follows whichever mode is on, separately per axis |
| Leaving a full-screen screen | keyboard only; **a bar that appears at the top (pointer at the top edge, or a touch at the top) and hides after 10 s**, with Take/Release control, Exit full screen, Quit | bar | Works with a mouse, a touch screen or nothing but a trackpad; the same in the viewer and the admin page |
| Control on a full-screen screen | taken at start; **watch only, take control from the bar; leaving full screen gives it back** (D142: only control taken in full screen; control taken in the window stays) | watch first | A screen that starts on boot should not hold the source's keyboard and mouse |
| The kiosk service after Quit | restart always; **restart only after a failure** (systemd `Restart=on-failure`, launchd `SuccessfulExit=false`, Windows supervisor) | on failure | Quit means quit; a crash or `systemctl restart` still brings it back, and quits don't count towards the crash limit |
| Admin page full screen | only while in control; **always**, with the same bar | always | Watching full screen is the common case |
| Wide tables on phones (23 tables on 13 pages were 1.1 to 7 times the screen's width) | scroll sideways inside the card; **each row a small card, each cell under its column's heading** (labels set from the heading row; `tbl-scroll` keeps the old way) | cards | Every button and value reachable without sideways scrolling; checked on every page at 375 and 768 px |
| Menu sections with sub-pages (phones and desktop) | open the first sub-page; **tap toggles the list, only sub-pages navigate** | toggle | Tapping a section jumped away on phones |
| Lowering the Pi Zero's load | lower the default for every board; **board profiles say a recommended top bitrate** (`max_bitrate_kbps`, also `max_fps`) and the quality levels scale to it | per board | Zero W 2500 kbit/s, Zero 2 W 4000, Pi 3 5000, faster boards unchanged. On the Zero W the CPU is mostly TLS and the Wi-Fi driver, both proportional to the bitrate |
| Encryption on weak boards | always on; **the unencrypted local video link (D62) stays opt-in**, and taking control on it reconnects encrypted for that session | as D62 | Control never goes over the plain link; it stays a failed security check while on |
| HDMI-in modes | the TV modes only; **add 1600×900, 1440×900, 1280×1024, 1280×960, 1280×800, 1024×768, 800×600 at 60 Hz as preferred modes**, labelled with their shape (16:9, 16:10, 5:4, 4:3) | add | Computers and DVRs pick their native size when it is preferred; every mode stays within the TC358743's two CSI-2 lanes (D130), streamed at up to 30 fps |
| Installs from outside the admin page | not recorded; **note every version change at start** (audit `version.installed`, last 10 kept, shown on the Update card with how it was installed) | note | The installer, a `.deb`/`.rpm` and an update package all show up now |
| Scheduled restarts of the device | none; **daily and weekly jobs, off by default**, 03:00–05:00 local time, never within an hour of starting, the first a full period after turning on | jobs | Some sources and Wi-Fi drivers do better with a regular restart; the guards prevent restart loops and surprise restarts |
| Restoring the old plain `.tar.gz` backups | keep accepting them (without accounts, D111); **refuse them** | refuse | Encrypted backups (D107) have been the only kind made for a while; an unauthenticated archive is an attack surface with no remaining use |
| Updates from the project's GitHub releases | upload only; **a configurable repository (off until set), a daily check job, install on request or automatically** | GitHub | The project will publish there. The package is checked exactly like an upload (signature against the device's keys, checksums, CPU, version); GitHub is only the transport. Downloads come only from `https://github.com/<repo>/releases/download/`, HTTPS only, size-limited, in the root helper; the exact build target is preferred and an armv6 board never gets armv7 code |
| Icons | none; **one icon per program** (the viewer keeps the logo, the server gets its own), in the Windows executables (zig compiles the resource at link time) and the Linux menu entry | icons | Programs were hard to find in menus and the taskbar |

Tested: unit tests for the player restart, the quit detection, the full-screen bar and control hand-back (viewer UI tests), the stretch maths and click mapping in every mode (JS), the bitrate scaling and every board's limits, every EDID mode (checksums, preferred timing, the capture chip's limit, the label's shape), the version-change record, the restart jobs' timing, the refused plain archive, the GitHub repository check and package choice; the kiosk launcher's stretch caps, restart policy and quit handling (packaging/viewer/test-kiosk.sh (`packaging/client/test-kiosk.sh` since D144)). Not tested: real browser full screen (the test browser can't enter it), Windows and macOS kiosk supervisors, and a download from a real GitHub release (the repository is not public yet).

## D134 — Board-, OS- and CPU-agnostic, Wi-Fi sound, GPIO per board, production installs

The rest of the 1.0.11 round: TapKVM must work the same on the common single-board computers (not only Raspberry Pis), on every supported distribution and CPU type; sound must not crackle over Wi-Fi; the GPIO power wiring and the keyboard/mouse adapters must be configurable per board with sensible defaults; installs, packages and updates must hold up in production. The board list comes from research into the boards most used in the US and worldwide (mainline device trees, vendor kernels, vendor documentation); values that could not be confirmed are marked UNVERIFIED in the profiles, and every new profile starts `untested`.

| Question | Options | Choice | Why |
|---|---|---|---|
| Sound dropouts and crackle over Wi-Fi | a fixed bigger queue; **an adaptive jitter buffer** (viewer: 60 ms, +40 ms after each dropout up to 300 ms, back down after 10 calm seconds; every gap and restart fades over 5 ms; ±0.5 % playback speed keeps it on target; the resampler keeps its position across packets) | adaptive | A fixed queue is either too short for Wi-Fi bursts or adds delay on a good link. The browser preview gets the same schedule; the GStreamer players buffer 150 ms with Opus gap concealment |
| Which board profile on a machine | model text only; **model text and CPU type** (`arch`; armv8l counts as armv7l) | both | ARM boards with UEFI report DMI and matched the PC profile |
| Capture device | `/dev/video0`; **`auto`: the capture node found among codec and ISP nodes** (CSI/HDMI receivers first, then USB grabbers; their metadata nodes and Pi 5's other rp1-cfe nodes skipped); a configured codec node or a missing node is replaced | auto | On Rockchip, Allwinner and Amlogic `/dev/video0` is often a decoder. A TC358743 on another SoC's receiver is recognised by its subdevice |
| USB grabbers | MJPEG only; **MJPEG or raw YUYV/NV12, as the grabber offers the mode** (MJPEG first) | both | Raw-only grabbers didn't work. Hardware JPEG decoding is left out: nothing here can test it, and a wrong element stops the stream |
| Sound from USB grabbers | none in `auto`; **the grabber's own sound card** (the same USB device in sysfs) | own card | Most USB HDMI grabbers carry their sound on the same USB device |
| The V4L2 encoder on other SoCs | the Pi's settings everywhere; **Pi tuning (ISP scaler, caps, zero-copy) only with bcm2835-codec**; other V4L2 encoders get standard controls and software scaling | Pi only | `v4l2convert` does not exist without the Pi's ISP; the Pi's caps were refused elsewhere |
| A board's 1080p limit | ignored; **`max_fps_1080` lowers the encoder's limit** | honoured | A one-core board with software x264 can't do 1080p30 |
| Board profiles | Pis, Rock 5B, PCs; **plus 19**: Orange Pi 5 / 5 Plus / 5 Pro / 3B / Zero 3, Radxa ZERO 3 / ROCK 5A / 5C, Le Potato, Jetson Orin Nano, BeagleBone Black, BeagleY-AI, ODROID-C4 / N2, Khadas VIM3, NanoPi R6S, VisionFive 2, Pi 400 / 500 | 19 more | USB device mode is claimed only where the mainline device tree already sets it (Orange Pi Zero 3, BeagleBone Black, Khadas VIM3); the Rock 5B's HDMI-in module name is fixed (`synopsys_hdmirx`) |
| GPIO power wiring per board | one chip number for all lines; **a chip per line, chips by label** (`pinctrl-bcm2835`, `gpio1`, `300b000.pinctrl`; the old `gpiochipN` still works), pull-up/down for the LED, a picker with line names and lines in use, an LED test, and **suggested pins in the board profile** (`[gpio]`, used only after the admin saves them) | per line, by label | Rockchip, Allwinner and Jetson headers span several chips, and chip numbers move between kernels (Pi 5). Old settings keep working: the per-line chips fall back to `power.gpio_chip`, so older backups restore unchanged |
| Keyboard/mouse adapters on other boards | `ttyUSB`/`ttyACM`/`ttyAMA`/`ttyS`; **every SoC's UART names** (ttyAML, ttyTHS, ttymxc, ttyLP, ttySAC, ttyO), on-board `ttyS` only if real, and the profile names the header UART (`[serial]`) | all | ESP8266 boards (NodeMCU) and the classic ESP32 have no USB device and can't be adapters; Pico, CH9329, ESP32-S3 and 32U4/SAMD21 boards can |
| CPU temperature | first thermal zone; **the CPU's own zone by type, then coretemp/k10temp** | by type | The first zone was a battery or the chipset on some boards |
| Wi-Fi interface | `wlan0`; **`auto`** (the first wireless interface; a configured name that doesn't exist follows the only one) | auto | PCs and some images name it wlp…/wlx… |
| Updates on package-managed installs | allowed; **refused for .deb/.rpm installs** (apt/dnf own the files), shown on the Update card | refused | Replacing files a package manager owns breaks its next upgrade |
| Update safety | as before; **exact CPU check** (no ARMv7 package on ARMv6), **lock on the running update job**, the health check on the configured address, a failed GitHub release never retried automatically, SemVer pre-release order | stricter | Each was a way an unattended update could fail or loop |
| Install choices on later runs | forgotten (updates re-run the installer with `--yes`); **kept in `/etc/tapkvm/install.env`** (USB gadget, Pi 5 port, zsh, the network answer), read as data and never executed; the command line wins | kept | An update undid `--no-usb-gadget` |
| Distribution differences | Debian-first; **Arch full upgrades, MicroOS refused (read-only root), chronyd/ntpd recognised, wicked recognised, systemd must be running, armv8l, the network never switched unattended, SD-card protections only on SD/eMMC, an existing tmpfs `/tmp` kept, zsh once per account and local accounts only** | per distro | Each was a way the installer misbehaved off Raspberry Pi OS |
| The distribution's firewall | left alone; **open the admin page port in firewalld/ufw when one is running** | open | Fedora, EL and openSUSE run firewalld by default: a fresh install was unreachable. TapKVM's own firewall (D84) is unchanged |
| Hardware watchdog | off; **on for boards that have one** (systemd, 15 s), never on PCs, an existing setting kept | on | An appliance that hangs should restart by itself |
| Removing TapKVM | by hand; **`scripts/uninstall.sh`** (data kept unless `--purge`), package removal disables the services | script | Leftover units started at boot without their program |
| Sound controls when the box sends none | on as chosen; **shown off and unusable while HDMI sound is off or not connected** (portal preview, viewer bar, server settings); the choice comes back with the sound | follow | The owner asked for it: a ticked box with no sound looked broken |

Tested: unit tests for the jitter buffer (a simulated minute of Wi-Fi keyframe bursts), the browser schedule and the audio checkbox (JS), board matching by CPU, the capture node choice on Pi, Rockchip, RK3588 and Pi 5 node lists, raw and MJPEG grabbers, the grabber's sound card, the non-Pi V4L2 pipeline (golden), the 1080p limit, UART names and real `ttyS`, thermal zones, the Wi-Fi interface, update channel and CPU checks, failed releases, package-owned viewers, GPIO chip/line info layouts against the kernel uAPI, chip labels and pull settings, per-line chips, every profile's suggested pins; shell tests for install choices and the SD-card check, the kiosk decoder ladder; the viewer package's ARMv6 guard and the server package's upgrade and purge in containers. Checked on hardware: the Pi Zero W's GPIO chip label. Not tested: the new boards on real hardware, sound over the C790 wires, firewalld/ufw and the watchdog on a real install, MicroOS.

## D135 — Secrets at rest, enforced authenticators, password rules, hardware trust (TPM, RTC)

**Decided (2026-12-13; owner: SOC 2 Type II hardening before 1.0.11, TPM 2.0 and later with a fail-closed removal flow, hardware RTC detection).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Authenticator secrets in the database | plain; hashed (impossible: TOTP needs the secret); **encrypted with a device key** | AES-256-GCM, key `secrets.key` next to the database (0600), user id as associated data; older plain values encrypted at the next start (`security.secrets_encrypted` in the audit trail) | A copy of the database file alone no longer reveals them; the key travels inside the encrypted backup so restores keep working |
| Requiring an authenticator | per person only; **a device rule** `auth.require_totp` | accounts with a permission that needs elevation can sign in and elevate by password, but that elevation only unlocks setting up their own authenticator; serious actions answer `totp_enrol_required`; turning it off is refused | Enforced MFA (CC6.1) without a lock-out: enrolment stays possible, and root can still reset |
| Passwords | composition rules; **length floor + refused list** (NIST SP 800-63B) | `auth.password_min_length` 8–64 (8 by default, a security check asks for 12), never a common or board-default password, never containing the user name, never one repeated character or a straight run; web, API and root CLI alike, refusals audited | Composition rules make passwords worse; the list catches what attackers try first |
| Device key protection | file only; **TPM 2.0 when present**; TPM required | sealed by the TPM when there is one (ECC P-256 storage key derived from the owner seed each time, nothing persistent; sealed object `fixedTPM` `fixedParent` `noDA`), spoken directly over `/dev/tpmrm0` (no tpm2-tools or TSS library to install); a new key mixes in the TPM's random generator | Anti-cloning where the hardware allows, nothing to install, and every board without a TPM keeps working exactly as before |
| A bound TPM that is gone, different, cleared or refuses | fall back to software; **fail closed** | the key stays locked (no new key, no plain text), audit `security.tpm_mismatch`, a dashboard banner, health and security check fail, every secret use names the recovery | The owner's rule: never a silent downgrade, never a panic |
| Recovery | TPM only; **TPM, encrypted backup or factory reset** | the root helper unseals the key into the encrypted backup; a restore seals it to the TPM present then (`security.tpm_rebound`) or unbinds openly without one (`security.tpm_unbound`); `tapkvm-server factory-reset --yes` (root, server stopped) removes the database, keys and both bindings | Every path the owner named; the binding can't be dropped alone because the secrets depend on it |
| Hardware clock | ignore; **bind the first sane one** | `rtc-bound.json`; while healthy and NTP is away the time counts as trusted (D40); with NTP the root helper writes the time back at ≥ 2 s drift; a bound clock gone, unreadable or reset is reported (dashboard, health, security check, audit `hardware.rtc_problem`, once per change); `hardware forget rtc` clears it | Offline boxes keep valid TOTP and certificate dates; a dead battery is said, not hidden |
| Where hardware is read | root helper; **the server, from sysfs** | `/sys/class/tpm`, `/sys/class/rtc` (readable by any account); only writing the clock goes through the root helper (`RtcWrite`) | Least privilege |
| Root helper sandbox | none; full; **what no job needs** | personality, realtime, cgroups, socket families, obsolete system calls, unused capabilities; `ProtectSystem`, `ProtectHome`, `NoNewPrivileges` and the rest stay off because its jobs and the web terminal's root shell (its child) need them; listed in the unit | Tight without breaking root tasks; verified on the Pi Zero W (smoke test, driver reload, package check, probes) |
| CI | tags; **full commit SHAs** | read-only token by default, CodeQL (Rust, JavaScript, Actions), gitleaks checked against its published checksum, `SHA256SUMS-desktop.sig` from the release key, build provenance (`actions/attest-build-provenance`) | Supply-chain controls (CC8.1) |
| Vulnerability reports | a mail address; **GitHub private reporting** | `SECURITY.md` with response times; package URL and maintainer in `packaging/project.env` | No personal address in the repository; one place to set the project's own |
| SOC 2 evidence | hand-written; **generated** | `docs/SOC2-EVIDENCE.md` from `tests/soc2.rs`: criteria, code, tests (checked to exist), security checks (from `compliance.rs`), audit events (every event must belong to a criterion), access matrix numbers | Stays true as the code changes |

Tested: unit tests for the at-rest encryption (account binding, tampering, migration of plain values), the password rules, required authenticators through the real router (sign-in, elevation, serious actions, turning off, audit), the TPM commands' byte layout and a fake TPM (seal, unseal, flush on every path, another TPM refused), every binding path (never had one, bind, removed, swapped, refusing, unopenable, restore with and without a TPM, factory reset), the hardware clock (sysfs, binding, renumbering, removed, unreadable, reset, forget), the security checks and the SOC 2 map; the sandboxed root helper on the Pi Zero W. **Not tested on hardware:** sealing with a real TPM (the development PC's TPM needs root, the Pi has none) and a real hardware clock (no test device has one); both are described as such in SECURITY.md.

## D136 — What the running system provides, Vulkan crash guard, board status on the page

**Decided (2026-12-13; owner: no hard-coded systemd, NetworkManager or GNU tar assumptions, or else a clean refusal; SELinux and AppArmor handling verified; the Vulkan encoder's end-of-stream crash guarded; tested and UNVERIFIED board profiles told apart clearly).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Systems without systemd, NetworkManager or GNU tar | port each job now; fail halfway; **refuse the job in one sentence** | `distro::runtime` checks at run time (`/run/systemd/system` or `systemctl`, `nmcli`, `tar --version`); the root helper refuses Wi-Fi/hotspot, backup/restore/diagnostics and reboot/update jobs whose tool is missing; `tapkvm-server os runtime`, the Hardware trust card and a security check (`os_runtime`) name what is missing | Porting OpenRC services and BusyBox tar is real work for later; a clear refusal is honest now, and the installer already refuses Alpine |
| SELinux labels on Fedora, EL, openSUSE | rely on a preinstalled `restorecon`; **install `policycoreutils`** | added to the three package lists; the container test checks `restorecon` is there and `os runtime` reports GNU tar; SELinux on without `restorecon` is a named problem | Minimal images and current openSUSE (SELinux by default) may lack it, and then sshd ignores keys TapKVM writes |
| Vulkan encoder crash at end of stream | leave; **no core dumps, name the signal** | every GStreamer child runs with `RLIMIT_CORE` 0; a death by signal is logged as "crashed: SIGABRT …" and counts as one failure towards the software fallback (D48) | A core dump would hold the picture and fill a small SD card; the fallback already handles a crashing encoder |
| Board status | in the files only; **on the page** | dashboard "Board profile": tested, or untested with the number of UNVERIFIED values; a test refuses a `tested` profile that still has an UNVERIFIED value; "Verifying a board" in boards/README | 26 of 28 profiles come from documentation; nobody should mistake them for tested |

Tested: unit tests for the runtime checks (full system, Alpine-like, SELinux without restorecon) and the refusals, the core limit and crash naming with a stand-in process, the board status rule over every profile. The installer container test now also checks `os runtime` and `restorecon`.

## D137 — Fuzzing every parser that reads outside input; required authenticators on every way in

**Decided (2026-12-13; owner: an audit for panics on attacker-controlled input; cargo-fuzz targets, each run for 60 s locally with every finding fixed; required 2FA across web, RDP, VNC, RTSP, pairing and device tokens).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| How the fuzz targets reach the server's parsers | copy each file in with `#[path]` (as for the std-only ones); **make the server a library** | `src/lib.rs` holds everything, `src/main.rs` calls `main_entry()`; `src/fuzz.rs` (only with `--cfg fuzzing` or in tests) has one entry point per target; the same entry points run in `cargo test` with seeded random and mutated inputs | The VNC, RTSP, RDP, backup, package, adapter and API parsers use the crate's own types; `#[path]` would pull half the crate. The seeded run keeps the targets working on stable Rust between nightly runs |
| RTSP framing | inside the connection loop; **a pure `next_input`** | `rtsp::next_input(&mut buf)` returns a request, an interleaved packet, "more bytes" or an error; the loop only reads | Testable without a socket: the fuzz target checks that any split of the bytes gives the same requests |
| IronRDP fast-path input underflow (found by the new test) | report upstream and wait; **patch the vendored copy** | `third_party/ironrdp-pdu` 0.9.0 with one change: the data length uses `checked_sub` and a short length is a decode error | A panic in release builds aborts the whole server (`panic = "abort"`); with overflow checks off it wrapped and was rejected later, but that is luck, not a check. Listed in `third_party/README.md` | <!-- history -->
| RDP pointer positions | divide by the size; **`rdp::normalise`, clamped to 0–1** | `x / (width − 1)`, clamped; a size of 0 counts as 1 | The last pixel now reaches the edge, and a position past the desktop (apps send them after a resize) can't leave the picture |
| `auth.require_totp` outside the admin page | admin page only (D135); **every way in** | Remote Desktop and VNC refuse an account it blocks after the password (audited "refused: authenticator required"); the app sign-in and pairing issue it no device token (`totp_enrol_required`); a viewer connection loses remote control within 5 s of the rule (it may still watch); an open Remote Desktop or VNC session ends at its next check. Watch-only accounts, the root console and the Home Assistant camera login (its own watch-only machine login, not a person) are not affected | Otherwise an administrator without an authenticator could still take control through RDP or VNC, or get a long-lived app token, which is exactly what the rule is meant to stop (CC6.1) |
| Parallel wrong passwords (found by the new concurrency test) | a global lock around sign-in; **ask the limits again inside the password-check slot** | `check_password` checks the per-address and per-name limits before queueing (cheap refusal) and again once it holds one of the two slots; failures are counted while the slot is held | Before, all of a burst passed the first check at count 0 and were checked one by one: 60 of 60 guesses instead of 10. With two slots, at most one over the limit |
| The same authenticator code in parallel (found by the new concurrency test) | a lock per user; **compare-and-swap in SQL** | `claim_totp_step(uid, seen, step)`: `UPDATE … WHERE totp_last_step = seen`; only one request wins, the others count as wrong codes | Read-then-write let 5 of 16 parallel copies through; recovery codes were already claimed in one statement |
| Open RDP/VNC sessions when the rule is turned on (found by the new live-check test) | keep them; **end them at the next check** | `still_allowed` also asks `mfa_blocked` | An admin-page session already stops serious actions at once; a remote-control session is one long serious action |
| Backups swapped for a link (found reading `backup_file` for the traversal tests) | trust the earlier check; **open with `O_NOFOLLOW` and check the handle** | `open_nofollow` (non-blocking, so a FIFO can't hang the helper) for download and restore-from-list; the restore copies from the handle, not the path | Backup folders can be on shares or drives others write to; between the check and the open, root would follow a planted link |
| Encrypted backups in the file manager (a clash between D107 and G3b, found by the traversal tests) | — ; **recognise `.tapkvmbak`** | `is_backup_file` matches plain and encrypted archives and their `.part` files; the folder download already left both out | The backup page decides who may fetch or delete a backup and audits it; the file manager must not be a side door |
| An empty database file (found by the damaged-file tests) | — ; **a TapKVM database has a `users` table** | a candidate also needs that table; an empty or foreign SQLite file is set aside like a damaged one | Empty SQLite files pass `quick_check`; with no checksum, one beat a good `.prev`, which the next flush overwrote |
| A restart recorded under a clock that was ahead (found by the two-week scheduler simulation) | — ; **as `due`: a last run in the future counts as due** | `reboot_due` runs in the next quiet hours | Otherwise the job silently stopped for as long as the clock had been ahead |
| GitHub package URLs (found by the update edge-case tests) | a prefix; **the exact URL GitHub uses** | `…/releases/download/<tag>/<name>`, the name without `/ ? # %` | curl collapses `..`, so a prefix check could be walked out of the repository; signatures still guard, but the rule should hold by itself |
| Board bitrate limit not a round hundred (found by the ladder property test) | — ; **clamp each level to the limit** | `capped` keeps nearest-100 rounding and then `min(limit)` | A limit of 3957 gave a 4000 kbit/s top level |
| Pointer mapping on an element with no size (found by the JS property test) | — ; **0, never NaN** | `pointOnPicture`'s clamp maps NaN to 0 | 0/0 gave NaN, which JSON sends as `null` |
| `update-apply.sh` | tested only on a device; **a mocked test in `check.sh`** | `TAPKVM_UPDATE_CONFIG`, `_BINDIR`, `_HEALTH_TRIES`, `_HEALTH_SLEEP` (tests only); `scripts/lib/test-update-apply.sh` runs a good update, a failed one rolled back with the database copy, a rollback that fails too, a manual rollback and an IPv6 listener with stand-ins for `systemctl` and `curl` | The script decides whether a device comes back after an update; it should not first run on a device |
| `uninstall.sh` without systemd | needs systemd; **finishes without it** | skips `systemctl` when it isn't there (found by the new container test: `set -e` stopped it after the first step) | A chroot or container install must be removable too |

Tested: 60 parallel wrong passwords (at most 11 checked) and 16 parallel copies of one code (one accepted, the rest throttled); the eight fuzz targets for 60 s each (numbers in `docs/TESTING.md` §1a) and their seeded run in `cargo test`; the required authenticator through the RDP validator, the VNC sign-in and the app sign-in/pairing API (refusals, audit rows, success once set up, watch-only accounts unaffected); `update-apply.sh` with mocks (21 checks); `uninstall.sh` in a Debian container (18 checks, part of `check.sh --e2e`).

## D138 — The GitHub repository is named at build time

**Decided (2026-12-13; owner: a repository link set at build time, so updates and CI work once released).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Where the repository comes from | each admin types it (D133); **the build names it** | `PROJECT_REPO` in `packaging/project.env`, or `TAPKVM_REPO` in the environment (CI sets `${{ github.repository }}`); `build.rs` checks it (owner/name, else the build stops) and compiles it in as `update_github::BUILT_IN_REPO`. `build-all.sh` passes `TAPKVM_REPO` into its container; `package.sh` uses it for the package URL when none is given | Devices from an official build find their updates with no setup, and a fork's CI builds point at the fork by themselves |
| The admin's setting | replace it; **keep it on top** | `update.github_repo`: empty = the build's repository, `off` = none, `owner/name` = that one. The Update card shows the built-in one as the hint | An owner can follow a fork or turn GitHub off; nothing about an existing install's choice changes |
| Outgoing check by default | stays off until set; **daily when the build names a repository** | the existing job "Look for updates on GitHub" (daily); installing by itself stays off; SECURITY.md lists it | The point of naming the repository; the check sends nothing about the device beyond a normal HTTPS request |
| Saving the update source (found by the new test) | — | `config_schema` had no `github_repo` rule, so every save was refused ("no validation rule"); the rule now accepts empty, `off` and `owner/name` | Untested since D133 |

Tested: the setting saved, turned off, refused for junk and falling back to the build's repository through the API; `effective_repo` for each case.

## D139 — No tool or assistant attribution, checked automatically

**Decided (2026-12-13; owner: scan the working tree and the whole history, and add a check to scripts/check.sh and CI that fails on a co-author trailer or AI or model attribution in any tracked file or commit message).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| The scan | — | every tracked file, all 216 commits (messages, trailers, authors, committers) and both tags: no attribution anywhere; the only names are the AI crawler user agents of the crawler block list (D63) | History was already cleaned in D110; nothing to rewrite |
| What the check matches | a word list; **attribution lines everywhere, tool and model names outside the crawler list** | `scripts/lib/check-attribution.sh`: co-author trailers, "generated/written/assisted with/by" a tool, the vendors' no-reply addresses and links, assisted-by trailers; tool, model and vendor names. The crawler list files (`web.rs`, `robots.txt`, their API test) may name crawlers, never carry attribution lines; vendored `third_party/` is upstream's | Removing the crawler names would switch off D63; the codec "Opus" is not a model name, so only the vendor-prefixed form is matched |
| Where it runs | check.sh only; **check.sh, CI and a `commit-msg` hook** | first step of every `check.sh` mode; a CI job with the full history and tags; `.githooks/commit-msg` refuses a message before it becomes a commit (`--message FILE`) | So it can't come back by any route: a file, a squash message, or a tag |
| The rule's wording | name the tools; **generic** | AGENTS.md rule 9 names no tool or model | The rule must pass its own check |

Tested: the check passes on the tree and history, and fails on a planted trailer in a staged file and on a "generated with" commit in a scratch repository; a message about the Opus codec passes.

## D140 — Pre-release audit: TPM fails closed on a damaged record, only the service binds, factory resets are recorded

**Decided (2026-12-13; owner: fix the last issues of a pre-release audit: a damaged or deleted TPM binding record must give `KeyMode::Mismatch` and never a new key; the service must be able to open the TPM wherever root can bind it; a final factory-reset audit event; a TPM read timeout; the recovery path when required 2FA meets a locked device key; a wider attribution check; stale docs). Selected by: user (what), agent (how).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| `tpm-bound.json` damaged, or gone while `secrets.key.tpm` exists | treat as never bound (made a new random key and overwrote the sealed one: the old secrets were lost for good); **fail closed** | `load_device_key` returns Mismatch before anything else; neither file is touched | The sealed key may be the only copy; recovery is the same as for a swapped TPM |
| Root binds a TPM the service can't open | only fix permissions; only bind from `serve`; **both** | `hwtrust::allow_binding()` is called by `serve` alone; other commands use a sealed key but never seal, re-seal or unbind. `deploy/60-tapkvm-tpm.rules` gives `/dev/tpmrm*` to group `tss`; `scripts/lib/tpm-access.sh` (installer step 60 and the .deb/.rpm upgrade) creates `tss` when missing, adds the account and applies the rule; uninstall removes it. No `SupplementaryGroups=tss` in the unit: a missing group would stop the service from starting, and membership already applies | Either alone leaves a gap: permissions can drift (a TPM stack removed), and a root-only bind locks the service out |
| Factory reset and the audit trail | nothing (the trail went with the database); **record, export, forward first** | a last entry `system.factory_reset` (target "by root on the command line"); the whole trail with its chain check saved to `factory-reset-<unix time>.audit.jsonl` (0600, kept by the reset); the entry sent to the collector (D114) and waited for, up to 15 s; an unreadable database is reported, not a reason to refuse the reset | The reset is the most destructive action there is; its record has to outlive it |
| TPM commands that never return | none; **a limit per command** | 20 s on a helper thread (blocking reads of a character device can't be interrupted); a TPM that timed out isn't used again by that process | A stuck TPM must not hang the server's start (watchdog restarts in a loop) |
| Required authenticator with the device key locked | 500 with the key error; **recovery codes, and say so** | Authenticator secrets can't be opened, so sign-in accepts a recovery code (checked against its hash, once) and otherwise answers `503 device_key_locked` with the recovery steps; the form shows the code box with "recovery code". A damaged secret: `503 totp_unreadable`, the same way in. The second factor is never skipped. SECURITY.md "Locked device key and required authenticators" | Administrators must be able to reach the recovery steps without weakening MFA |
| Attribution check | **also file names (tree and history), more tools** | adds file names (`--names` for tests), the capitalised editor name on its own (not lower-case "cursor", the mouse cursor, nor Rust's I/O cursor type), and further assistant names; tests in `scripts/lib/test-attribution.sh`, run by check.sh | The tree has many mouse cursors; only the capitalised stand-alone word is the product |

Tested: corrupt and deleted records with and without a key file and a TPM (all eight combinations); the binder and opener differing (root opens, the service can't, then can); the unit/installer/package/uninstall files; the reset recorded, exported, forwarded to a TCP collector and reported when the collector is down; a TPM that never answers; sign-in by recovery code with an unreadable secret, used once.

## D141 — 1.0.13 polish: no default hotspot password, interrupted TPM bindings, build output checked

**Decided (2026-12-13; owner: a random per-device setup hotspot password instead of the fixed default; the power-cut case closed by binding again and replacing the stale blob instead of returning KeyMode::Mismatch; more assistant names in the attribution check, tests for the remaining low-coverage non-hardware paths, the dev build rebuilding the desktop viewers). Selected by: user (what), agent (how).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Hotspot password when none is chosen | the published default (D11); **random per device** | 16 characters from the unambiguous alphabet (≈ 90 bits); `init` writes it (0600) and says where it is (after 1.0.17 it no longer prints it, code scanning alert 77: output can end up in logs), the installer's summary shows it from that file; the root helper makes one if the file is ever missing; Docker's entrypoint lets `init` make it. The old value stays in code only for the security check (`auth::OLD_HOTSPOT_DEFAULT`) | No credential anyone can look up; the person installing sees it once, root can read it later |
| Sealed key without its record, key file present | fail closed (D140); **finish the binding** | Only when the record is missing (not damaged) and the key file parses: the service with its TPM moves the stale blob aside (`.stale-<time>`) and binds the key file; root commands and a service without its TPM use the key file and touch nothing; a stale blob that unseals to a different key still fails closed | The bind removes the key file only after both files are written, so a key file next to a blob without a record is a cut mid-bind; a differing blob means two candidate keys, which only a person can settle |
| More assistant names | a plain word list; **word list with context for people's names** | whole-word names; the two that are also first names count only next to a vendor name or a word such as "assistant" or "agent", or on an attribution line (the patterns are in the script) | People with those names may appear in docs or credits |
| Stale desktop viewers | trust folder dates; **check every output** | `build-all.sh` records what it built and fails unless each binary is from this run and `VARIANT` names this version. The 1.0.12 viewers turned out current (overwriting files leaves a folder's date unchanged, which looked stale) | A check instead of a look at dates |

Tested: the interrupted binding (root, no TPM, service with TPM, differing blob); `init` making, keeping and replacing the hotspot password, `factory-reset` refusals and run; signed-package staging and the install channel; the update and firewall pages through the router; 52 attribution cases.

## D142 — 1.0.14: final release

**Decided (2026-12-14; owner: 1.0.14 as the final release: fix bugs B1–B7 each with a test that fails before the fix, coverage of at least 90 % lines with a gate, CI fixed and checked locally, readiness checks, shellcheck clean and gating; later, no picture or a black screen from a Mac fixed with an EDID that behaves like a dummy plug, without regressions). Selected by: user (what), agent (how).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| B1: the Pi Zero reset during updates | re-execute systemd after writing the watchdog setting (as before: with a 15 s hardware watchdog the board reset mid-update, and the setting was lost); **write it, reboot later** | `scripts/lib/watchdog.sh`: read the value systemd uses (`systemctl show`, then `systemd-analyze cat-config`); leave an active watchdog alone; otherwise write a 60 s drop-in (`RebootWatchdogSec=2min`) through a synced temp file and rename, never re-execute systemd, and set `NEED_REBOOT=1` for the installer's reboot prompt. An unreadable value warns and counts as off. `test-watchdog.sh` with a mocked `systemctl` | Changing the watchdog under a running system is what reset it |
| B2: a power cut during a database save | **checksum first, sync every rename** | the new checksum is written and fsynced before anything is renamed; the folder is synced after the rotation and after the install, and its errors fail the save; an empty or cut-off checksum counts as none (contents decide; a complete wrong one still sets the file aside); a save cut after the rotation is finished from its durable `.tmp` at the next start. Test hook: a numbered crash point per step (tests only) | The 1.0.12 reset left a complete database with an empty checksum, which was set aside and the older `.prev` loaded |
| B3: refused VNC / Remote Desktop connections | one audit row each (as before); **once per address and window, with a count** | `api::audit_refusal`; outside addresses also count as failed attempts for the address limiter. VNC: 2 connections per address out of 3 (the brief's "a 4th from one address" can't hold with 3 slots, so 2) | A scan filled the audit trail |
| B4: backup search in big folders | "no backup" after 20 000 entries (as before); **too big = refused** | found / not found / too big; too big refuses the move or delete ("this folder is too large to check for TapKVM backups; remove it from SSH"); symlinked folders are not followed | The guard failed open |
| B5: Wi-Fi requests on hosts without NetworkManager | **arguments first, then "no Wi-Fi", then the missing tool** | the root helper checks a request's own arguments before anything about the machine, so the answer is the same everywhere and nothing runs for a bad request; one seam (`netd::nm::CommandRunner`, swapped per test task with `with_runner`) runs nmcli, iw, systemctl and the rest | Tests failed on hosts without NetworkManager; they now pass in plain Debian 13 |
| B6: development switches | in every build (as before); **feature `dev-tools`** | `serve --simulate-*` and `--dev-http-port` exist only with `dev-tools`; `build-all.sh` refuses it in production; the end-to-end image (`compose.test.yml`, tag `tapkvm:e2e`) and `dev-server.sh` build with it; a test runs the real binary and checks a production build refuses them | Fault injection and plain HTTP have no place on a device |
| Shell scripts | **shellcheck -x clean, gated** | every script under `scripts/` passes shellcheck 0.11 with `.shellcheckrc`; `a && b \|\| c` became if/else; deliberate cases carry a one-line reason; check.sh runs it when installed and fails in CI without it | `a && b \|\| c` runs `c` when `b` fails |
| B8: "USB cable not connected" with the cable in | **say what to do** | the note for "not attached" names the data port and says to replug or restart the source; a software disconnect/reconnect was tried on the Pi Zero and didn't bring the host back, so nothing automatic is attempted | Sources switch a port off after the device drops off the bus; only a replug or a restart wakes it |
| Mac black screen on the HDMI input | change the default EDID now; **wait for a Mac test** | listed in HANDOVER; the EDID change (look like a real monitor, the way dummy plugs do) waits for a test with a Mac, with a test pinning the DVR's current modes | The logs hold no Mac session to diagnose, and an untested EDID change could cost the DVR its picture |
| Coverage | **at least 93 % of lines, gated** (90 % when first set; raised once the release reached it) | `check.sh --coverage` fails under 93 %; measured over our crates without vendored code, fuzz targets, xtask and the test suites (`src/tests/`, `crates/*/tests/`); hardware and display layers moved into `*_sys.rs` files are left out, listed in TESTING.md, under 3 % of lines | A number that can't slip, with the left-out code named |
| Versions and licences | **one check for both** | `scripts/lib/check-versions.sh` (in check.sh; with `--release DIR` in `release.sh verify`): workspace version in the manifests, firmware and templates, `/api/info`, binaries, .deb/.rpm metadata, signed update manifests (`cargo xtask pkg-info`), file names, RELEASE.json; LICENSE and THIRD_PARTY_NOTICES in every package. check.sh also refuses `dbg!`, `todo!`, `unimplemented!` | A release can't ship mixed versions or a package without its licence |
| CI | **fixed and checked locally (nothing pushed)** | coverage gate; release waits for every check (test, distros, attribution, coverage, e2e, supply-chain, fuzz, cross, desktop, macOS); mingw-w64 and the windows-gnu target in the test job; a container matrix over every supported distribution (row below); fuzzing on a dated nightly that fails on any crash artifact; the dev build checked for 7 targets and 3 viewers; a cargo cache pinned to a commit; time limits; superseded branch runs cancelled, never tags; gitleaks checked against a pinned SHA-256 (and run by check.sh when installed) | The workflow ran on no remote yet; local checks are YAML parsing, shellcheck of every run step and the scripts it calls |
| Already in place, confirmed for the release | — | authenticator secrets encrypted before storage (`secretbox`, D135); the root helper's unit sandbox (`deploy/tapkvm-netd.service`: address families, system-call filter, capability limits); every GitHub action pinned to a full commit; password rules (length 8–128, not the user name, not common, not a run or one repeated character; D135); GStreamer children can't write core dumps (`RLIMIT_CORE` 0, D136) | Checked in the code for 1.0.14 |
| Secure defaults | **one table** | `docs/SECURITY.md` § Secure defaults | One place to see what a fresh install allows |
| Supported distributions in CI | one Debian 13 job (as before); **every distribution the installer supports, as a container matrix** | `scripts/lib/distro-images.txt` is the one list (Debian 13 and 12, Ubuntu 26.04 and 24.04, Fedora 44, Rocky 9, AlmaLinux 9 and 10, openSUSE Leap 15.6 and Tumbleweed, Arch), checked against the OS profiles and PLATFORMS.md by a test; `scripts/test-distros.sh` (CI's `distros` matrix, `check.sh --distros`): unit tests, our .deb/.rpm/update package installed with `--version` checked and removed, the upgrade from the previous release with settings and data kept, the installer's package step; run once on the release build before its tag (`release.sh bump --no-tag`, `tag`). ARM stays on the real Pis | A distribution we claim is one we test; systemd images aren't needed because no step needs running services |
| Unit tests on a distribution | on the bare image; **on the image as the installer leaves it** | the installer's own checks and package step make the image (cached until the lists change), plus iptables and util-linux for the tests; no network; their own network namespaces allowed | openSUSE Leap's bare image has no tar: four backup tests failed there for a tool every box has |
| Skipped tests | a note and a pass (as before); **a missing tool fails the test; only missing hardware may skip, and the full run fails then** | `testtmp::need_tool` names what to install; `testtmp::skip_hardware` records to `TAPKVM_TEST_SKIPS`; `check.sh` (not `--quick`) also runs ignored tests and fails on any skip; the Matroska check uses GStreamer (on every box) instead of ffprobe | A test that passes by not running hides the distribution it would fail on |
| Full screen | a bar that hides after 10 s; Esc to the source while controlling; nothing on the Pi's hardware player (as before); **the bar always stays, Esc always leaves** | viewer: one bar stays: menu, toolbar (Exit full screen in place of Fullscreen, Quit; shown even when hidden in View) and status line, nothing twice; web preview: the bar stays above the picture with the status, Keyboard Lock takes every key but Esc; Pi hardware player: `--leave-on-esc` reads Esc from the keyboards (`/dev/input`, nothing grabbed) and opens the viewer window with its menus; in a window, while controlling, Esc still goes to the source | People were stuck in full screen with no visible way out; sending Esc to the source is still possible from the window |
| Forcing the HDMI input mode | other modes always listed so a source finds one (D130); **a "Force this mode" switch, off by default** | `video.edid_force`: the EDID then has the chosen mode only (no second timing, no established or standard timings, at most its own TV code); Settings → Video says whether other modes are offered | A source picked 1280×1024 from the list while 1600×900 was preferred; a box can only offer, never force, so the switch offers one mode, and says what to do if the source then sends nothing |
| Viewer drawing on boards without Vulkan | wgpu everywhere (as before: on a Pi 3B it fell back to llvmpipe, drawing on the processor, ~350 % CPU with sound underruns); **OpenGL (glow) when wgpu finds only a software renderer or nothing** | `pick_drawing`: `TAPKVM_RENDERER` wins; otherwise wgpu's adapters are listed once at start and a real GPU keeps wgpu. Measured on the Pi 3B in full screen: ~158 % CPU, 22 fps of 30 (software H.264 decoding is the rest) | The kiosk's software fallback and the viewer window must be usable on the boards we ship for |
| The dist/ folder | a folder per Rust target at the top of `dist/` with `dist/dev/` and `dist/packages/dev/` mixed in, files added and never cleared (old packages stayed: development packages still named 1.0.0 next to 1.0.14 builds) | **`dist/prod/` and `dist/dev/`, each with `bin/<platform>/` (release names: `linux-armv6`, `linux-aarch64`, `windows-x64`, …; the Linux viewer as `tapkvm-viewer` beside the server), `packages/`, one `PLATFORMS.md` and one SBOM; `dist/release/<version>/` with only its signed files** | `scripts/lib/dist.sh` is the one place that knows it (build, package, release, deploy, installer, tests); a build clears its own folders first and fails if a target leaves out any binary; `package.sh all` starts from an empty folder; `dist_check` fails the build, the packaging and `check.sh` on anything outside the layout, a binaries folder without its binaries, a package of another version, a release file not in its `SHA256SUMS`. `cargo xtask bundle` has no default paths any more | One look tells what is a production build, a development build or a release, and nothing old is ever packaged or shipped by mistake |
| Saving before a reboot | flush, then reboot, relying on the stop to save the rest (as before: the reboot's own audit row was saved only by the shutdown save; the RAM journal was lost); **audit, save, then reboot; if the save fails, ask (accepted risk `reboot.unsaved`, below)** | `saved_then` (admin page reboot/restart); `server.stop` audited at SIGTERM; the root helper's `save_before_reboot` before every reboot it starts and when systemd stops it during a shutdown (`systemctl is-system-running` = stopping): this boot's journal copied to `<data_dir>/system-log/` when kept in RAM (newest three), otherwise `journalctl --sync`; then `sync`. Only journalctl, systemctl and sync: the same on every supported distribution | A reboot must not lose what happened just before it, whoever asks for it |
| Who checks form fields (item 16 F15, F16) | the browser's own pop-ups (before); **the page: pure.js `validateForm` reads each field's own attributes (required, min, max, step, lengths, `data-maxbytes`, `pattern` with its `data-rule` text, `data-check`), web/ui.js shows the problems under the fields** | every form is `novalidate` and goes through `bindForm` (dialogs through `ask`); a server error naming a setting (`kvm.jiggle_secs: …`) goes under the field marked `data-key`; the setup page loads the same ui.js and pure.js (the hotspot serves them) | The owner's rule: no browser UI that the page can't style; one check for both pages, tested in the JS engine (agent) |
| Password managers (item 15) | `autocomplete` only (before); **real names and partners** | only the sign-in form, the unlock dialog and Change password say `username` / `current-password`; the two dialogs carry a hidden, read-only partner with the signed-in user's name (`data-no-value`, never sent); every other password field is `new-password` with `data-lpignore`/`data-1p-ignore`; no field is `type=email`, and fields Chrome took for personal data got names of their own (`alert_to`, `smtp_login`, `share_login`, `new_username`, `macro_name`…; `data-api` names the API key where they differ). Change password's "Current" box is `current-password` (the spec allowed only sign-in and unlock): it is the signed-in account's own password, which is what that token means (agent) | Chrome filled the user's e-mail into the sign-in name and the saved login into Wi-Fi and mail fields |
| New passwords (item 16 F4) | typed once (before); a repeat field everywhere; **repeat and Show for accounts, Show only for secrets of another system** | account and passphrase dialogs have a repeat field compared with `samePassword` plus a Show box (`data-show`); Wi-Fi, SMTP, MQTT, share passwords and a backup's passphrase have a Show box (a typo shows as a failed join or test) | A typo in one's own password locks one out; a repeat field for a Wi-Fi password adds work for a mistake that shows at once (agent) |
| Suggestion lists of the serial port and GPIO lines (item 16 F17 b) | replace with a select plus "Other…" revealing a text field; **keep the browser's `<datalist>`** | the lists only suggest: any value can still be typed, and a select plus "Other…" would add a second control and a state to keep in step for each of the four fields | The owner's rule allows browser-owned pickers; a datalist is a suggestion under a text field, and it works with touch and keyboards (agent) |
| Long tooltips (item 16 F17 a) | `title` only (before); **a "?" detail as well** | a `title` over 60 characters points (aria-describedby) at a "?" detail with the same text; the audio box's reason is shown beside it | Touch screens never show a `title` |
| Firewall note with other characters (item 16 F9) | drop them silently (before) · **refuse with the characters named** | `note: letters, digits, space and . _ - : / only (not ( ))`; the same check in the page (pure.js `fwNoteProblem`) and the server (`firewall::note_problem`), one case table for both; stored notes are still made safe when read | A note saved different from what was typed is a surprise, and nothing tells the admin |
| Accepted risks | refuse outright (as before: recordings on an SD card, a weak password, a downgrade from the admin page, updating a package-managed install, a reboot after a failed save, more than 100 MB of recordings in memory, video beyond the board's limits); **ask: 409 `risk_required` with the reason, an "I understand the risk" box, the request resent with `risk_ack`** | `risk.rs` has the codes; each acceptance is audited (`risk.accepted`); `recording.wear` (per folder), `recording.ram_cap`, `update.package_managed` and `video.board_limit` are kept in `risk.<code>[.<target>]` until reset (Settings → Security → Accepted risks, `POST /api/risk/reset`, audited `risk.reset`); `reboot.unsaved`, `update.downgrade`, `password.weak` and `forward.cleartext` ask every time (`forward.cleartext`: when an alert, syslog or audit-forwarding destination changes to an unencrypted one, item 13; asked rather than refused because many home syslog receivers only speak UDP). The 8–128 password length, SSH and sudo lock-out guards, the last admin and system accounts, protected kernel modules, plain video outside the LAN, the web terminal as root, sealed paths, the virtual-media free-space guard, a restore from a newer version and the WPA lengths stay hard refusals. One wear rule (`Disk::wears`: SD card, eMMC, unknown) sets both the save interval and the recording question; eMMC now counts as wearing (it was "SSD-like" for the save interval); the environment switch that used to allow recordings on the root filesystem is gone. A Stop right after a Start no longer gets lost (found by the new tests) | The owner decides what risks to take on their own hardware; the page says what can go wrong and keeps a record |
| Hardware capabilities | the board profile decides (as before: a board file without a gadget port hid the option, one with it let a missing controller fail inside the root helper); probe once at start-up; **probe, keep the result, probe again on demand** | `capabilities.rs`: the USB device controller (`/sys/class/udc`), a capture node (video4linux), an H.264 encoder (`gst-inspect-1.0 --exists`, hardware first), a sound card (`/proc/asound/cards`) and access-point Wi-Fi (`iw phy`), each with its own reason when missing; the file-system probes run again on `GET /api/capabilities`, on kernel device events (netlink, `capabilities_sys.rs`) and every minute (containers have no events), the encoder once in the background so start-up isn't slowed; the board profile only seeds defaults. Actions that need a missing feature answer `missing_hardware`; the page shows a note with the reason on the card instead of hiding it; the root helper still checks the controller itself | Works the same on any board, distribution or architecture, and a grabber or adapter plugged in later is seen without a restart |
| Viewing files in the page | download only (as before); open the file directly in a new tab; **a viewer dialog fed by byte ranges** | `GET /api/files/view` (root helper `FileView`, the download's path rules, a link resolved before the sealed-data check and opened with `O_NOFOLLOW`) and `GET /api/recording/view`: one `Range` → 206/416, open-ended ranges in parts of 8 MiB; the type by extension, web pages and SVG only as `text/plain`, unknown types as an attachment; every answer `nosniff` and `CSP: sandbox; default-src 'none'`. The page shows text through `textContent` in 1 MiB parts, pictures up to 20 MB, PDFs up to 50 MB in a frame with an empty `sandbox` (runs nothing; some browsers then show their own "blocked" page instead of the PDF: download still works), video with the browser's player | Looking at a log or a recording no longer means downloading it first; nothing in a file can run in the admin page's origin |
| Control when leaving full screen | released whenever control was held (D133 as built); **released only if taken in full screen** | the viewer and the admin page remember whether control was taken while in full screen (`kvm_taken_in_fullscreen`, `fullScreenControl` in `pure.js`); Exit full screen and Esc release only then | Someone controlling in the window who went full screen to see better lost control on the way back |
| Pi hardware player stretch | **square pixels in the scaler's caps** | `pixel-aspect-ratio=1/1` with the screen's size; without it v4l2convert kept the shape with non-square pixels and waylandsink letterboxed again | The picture looked unstretched after every start on the Pi 3B |
| Docs check | links, anchors and paths only (before); **also script flags and prose versions** | a `--flag` written after a `scripts/<name>.sh` command in docs/*.md, README or AGENTS must be parsed by that script (or one it sources or execs) and appear in its `--help`; "version X.Y.Z" in README and "release X.Y.Z" in HANDOVER must equal the workspace version unless the line is marked as history. It found 8 scripts without a `--help` (`build-all.sh --help` started a build) and a stale version in README | Running each script's `--help` would start a build where there is no handler, so a script is only run when it has one; flags passed through to another program (`dev.sh`, `dev-server.sh`) are left out |
| Found by the new tests | **fixed** | systemd notifications sent blocking froze the server when the socket's queue was full (now non-blocking; found in a distribution container); two backup jobs at first use made two device keys (a lock now); applying a hardening item twice saved TapKVM's own text as the "original" (kept only when the file holds someone else's text) ; a SIGTERM while the server started (before its handler was first waited on) killed it with no flush (handlers now registered at once; found under load in a container); Arch's image had no perl for the default-password check (perl now in the Arch and openSUSE lists, with a test that every non-apt list has it); `release.sh build --snapshot` in a clean tree ended at once with no message (a failing `$( … && … )` under `set -e`; `test-release.sh`) | Each failed its new test first |

## D143 — 1.0.15: what each platform gets, and keeping Windows and macOS building

**Decided (2026-12-15; owner: on macOS only the clients; Windows x64 and the boards with GPIO kept where they make sense; the macOS files first planned on the owner's Mac for this release, then from GitHub CI too; every warning fixed without regressions; later, the server for Linux only, on every architecture). Selected by: user (what), agent (how).**

The first runs on GitHub and on a Mac found what Linux-only checks had missed: the server didn't compile for macOS, Control+Option did nothing in the Mac viewer, and the Windows and macOS builds printed about 200 and 24 warnings, all of them Linux-only code compiled where its callers are left out.

| Question | Options | Chosen | Why |
|---|---|---|---|
| Server on macOS | ship it "for trying things out" (D126); **not released** | not released; `scripts/build-macos.sh --with-server` still builds it, and `scripts/lib/check-macos.sh` compiles it for macOS on every gate | A Mac watches a box, it isn't one: capture, the USB keyboard/mouse and the installer are Linux-only. The code stays so it can be tried and doesn't rot |
| Server on Windows (x64 and ARM) | keep, as D126; **not released** | not released (first kept, then dropped before 1.0.15 shipped): `scripts/build-all.sh` builds only the viewer for Windows, `scripts/release.sh` refuses a `tapkvm-server.exe`; `scripts/check.sh` still compiles the server for Windows | The server is Linux-only in what it does (capture, USB gadget, installer, updates); every architecture it runs on is a Linux one, so it is released for Linux on all of them. The code stays compiling so it doesn't rot |
| Command-line client and viewer on macOS | **both** | both, in the three sets (replaced by D144: one client, the app) | The viewer is what people use; the command-line client records and scripts |
| Checking macOS without a Mac | only on a Mac (CI's macOS runner); **`cargo check` for `aarch64-apple-darwin` in the build image**, zig compiling the C and C++ parts | the image | Nothing links, so Apple's SDK isn't needed. GitHub gave no macOS runner twice; a Linux check runs every time |
| Warnings on Windows and macOS | leave them; allow `dead_code` there; **mark the Linux-only code with `cfg`** and fail those checks on any warning (`-D warnings`, as on Linux) | `cfg` | An allowance hides the next real warning. On Linux the program is unchanged: the same functions are compiled (compared before and after). One field set stays parsed everywhere and read only on Unix (`netd_term::Account`), with the reason beside its allowance |
| macOS files of 1.0.15 | **GitHub's macOS runner**; built on the owner's Mac | GitHub (first planned on the Mac, then reversed by the owner) | The release is built in one place. The repository variable `MACOS_BUILT_LOCALLY=1` remains as a fallback the owner can set when GitHub gives no macOS runner: it skips the macOS job, and the files made on a Mac are added with `SHA256SUMS-desktop` signed again (RELEASING.md) |
| macOS jobs in CI | three (two build checks and the full build); **one** | one | The two build checks repeated what the full build does, each waiting for a scarce macOS runner |

## D144 — 1.0.15: one server, one client

**Decided (2026-12-15; owner: one client combining the viewer and the command-line client, for a plain server and client model; the server for Linux only; the need for a headless client questioned before deciding; the server keeps its command line and the client is a window program only; the merge on every platform at once; a 1.0.14 Pi screen offered the update by its box and installed with apt). Selected by: user (what), agent (how).**

Up to 1.0.14 there were three programs: the server, a desktop viewer (`tapkvm-viewer`) and a command-line client (`tapkvm-client`, also a headless build with a GStreamer player and a TV box service). The viewer was what people used; the command-line client recorded, updated and set up the full-screen screen, things the viewer window could not do.

| Question | Options | Chosen | Why |
|---|---|---|---|
| How many client programs | viewer and command-line client; **one** | one, `tapkvm-client`, a window program | The owner wants a server and a client. Every command-line task now has a place in the window: *Record*, Help → *Install update*, Preferences → *Full screen at login*. Adding a box was already there |
| A command line for the client | keep the commands; **none** | none: `tapkvm-client [SERVER] [--fullscreen]` opens the window. Hidden: `play` and `kiosk` as 1.0.14 wrote them into a Mac LaunchAgent, a Windows Run entry and the Linux launcher, so those screens keep starting | The server has its own command line for administration (`tapkvm-server admin`); the client is for watching and controlling |
| Headless build, TV box service, hardware player | keep for small boards; **drop** | dropped | The question was asked: what needs a client without a window? A TV box (now the full-screen screen of the window client on a Pi 3B and up) and the Pi Zero W (too slow to decode in a window). The full-screen window plays 26 of 30 frames a second on a Pi 3B, so the hardware player is not needed; a Pi Zero W is a box, not a screen |
| Platforms | as before; **where a window runs** | Linux x64, ARM64, ARMv7 (glibc, Debian 12 and newer), Windows x64 and ARM64, macOS; none for ARMv6 and RISC-V | The window program needs a desktop; the armhf package refuses ARMv6 at install with that reason |
| Name | `tapkvm-viewer`; **`tapkvm-client`** | `tapkvm-client` | Server and client. The packages provide the old name: `tapkvm-viewer` and `tapkvm-viewer-kiosk` link to the new programs, the .deb replaces `tapkvm-viewer` (Conflicts, Replaces, Provides), the .rpm obsoletes it |
| A 1.0.14 viewer (Pi screen, apt) | the box offers 1.0.15 and the viewer installs it; **the box offers it, apt installs it** | apt | 1.0.14 has no GitHub updater and refuses to replace a package's files; it says to update with apt. Installed by hand it updates itself from the box. Either way the saved boxes, trusted certificates and the full-screen screen stay (tested: packaging/test-client-upgrade.sh in scripts/test-distros.sh, deb and rpm) |
| A 1.0.14 headless client package | leave its service; **retire it** | the new package stops and removes `tapkvm-client-tv` and the `tapkvm-tv` account (deb postinst, rpm %posttrans), and drops its settings file | A service for a program that no longer exists would fail at every boot |
| Tests that needed the command-line client | **a test-only client** | `tapkvm-test-client` (`--features test-tools`), never released: the end-to-end test, the Docker load tests and the device smoke test sign in and record with it | The tests stream from a real box without a screen; that tool is ours, not a product |
| Release files | as before; **one name** | `tapkvm-client-<v>-linux-<arch>.tar.gz`, `-windows-<arch>.zip`, `tapkvm-client_<v>_<arch>.deb`, `tapkvm-client-<v>-1.<arch>.rpm`, `TapKVM-<v>-macos-<set>.dmg`; no per-target command-line tarballs, no macOS tarball | One product, one name. A box running 1.0.15 fetches the client builds of its version by these names (`tapkvm_pkg::release::viewer_asset`) |

Tested first, then made to pass: the upgrade test above (it failed with no 1.0.15 client to install), the launcher test (packaging/client/test-kiosk.sh, against the 1.0.14 launcher), the release name tests (tapkvm-pkg, the server's client builds, the client's GitHub updater), the window's Record, Install update and Full screen at login (ui tests), the release and CI checks (scripts/lib/test-release.sh case e, scripts/lib/test-ci.sh case n).


## D145 — 1.0.15: openSUSE is no longer supported

**Decided (2026-12-15; owner: openSUSE support removed, after the 1.0.15 gate's openSUSE Leap containers hung for over 20 minutes on a mirror sending about 25 KB/s, three runs in a row). Selected by: user (what), agent (how).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| What goes | the test images only; **the support**: test images, the installer's zypper paths, the root helper's zypper commands, the rpm alternatives for openSUSE names | the support | A system that isn't tested every release isn't supported. Leaving zypper code without a test is code nobody checks |
| An openSUSE system at install | detected as nothing; **a profile that refuses it with the reason** | refused: `distros/opensuse` matches Leap, Tumbleweed, MicroOS, SL Micro and `ID_LIKE` suse/opensuse, with `supported = false` and what to use instead | A clear refusal names the systems that work; no guessing from `ID_LIKE` |
| A box already on openSUSE | keep zypper in the root helper; **drop it** | dropped: it keeps running and updating through TapKVM's own update packages, but the package list, the update count and the automatic-updates Fix no longer drive zypper (they report no supported package manager) | Same reason; the server's own update does not use the package manager |
| Staying removed | **a test**: nothing in the code, scripts, packaging or CI names zypper, openSUSE or Tumbleweed except the refusing profile and the detection tests | `opensuse_is_gone_except_its_refusal` | So a half-removal or a copy-paste of old code fails the build |

The distributions tested every release are now 9: Debian 13 and 12, Ubuntu 26.04 and 24.04, Fedora 44, Rocky Linux 9, AlmaLinux 9 and 10, Arch.

## D146 — 1.0.15: the gate's distribution tests build their own packages

**Decided (2026-12-15; the 1.0.15 gate on 5b31980 tested the published 1.0.14 packages instead of the commit under test and failed every distribution's client upgrade step). Selected by: agent.**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Which packages `scripts/check.sh --distros` tests | the newest `dist/release/<version>` folder (as before); a snapshot made by hand first (`release.sh build --snapshot`); **this commit's build, made by the stage** | made by the stage: `scripts/test-distros.sh --pkgs build` | The gate checks the commit it runs on. Before a version bump `dist/release/<version>` is the published release of that version, and `dist/prod/bin` may hold a build of another commit (the installer step used one from hours earlier). A snapshot by hand is a step to forget, and it builds every platform |
| What the stage builds | every platform; **the x86-64 server and client** | `scripts/build-all.sh linux-x86_64`, then `package.sh deb` and `rpm` for amd64 into a temporary folder | The containers are x86-64; ARM is tested on the real Pis, and CI builds every platform. A build already made from this clean commit is used again |
| How to ask build-all for the PC's binaries | a target name (`x86_64-unknown-linux-musl`: the server only); **a platform name**, as `pi-3` | `linux-x86_64`, also `pc`: the server and the client | The client is its own glibc build (D144); a target name keeps meaning that server only |
| Arch's update package | a signed update package; **the static server, as in a CI branch build** | the static server | An update package needs the release key, which the gate does not hold |
| `test-distros.sh` without `--pkgs` | **unchanged** (newest release folder of this version, else `dist/prod/packages`); build by default | unchanged | Run by hand after `release.sh build` it tests the release folder; the docs say to name the folder or use `--pkgs build` |

Guard: `scripts/lib/test-dist.sh` checks what each build-all name builds (`TAPKVM_BUILD_PLAN_ONLY=1`) and that the gate's distros stage passes `--pkgs build`.

## D147 — 1.0.15: macOS builds are for Apple Silicon only

**Decided (2026-12-15; owner: the Intel and universal macOS builds dropped, as macOS 28 no longer supports Intel Macs). Selected by: user (what), agent (how).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Which Mac builds (D126 made three) | apple-silicon, intel, universal; universal only; **apple-silicon only** | `macos-apple-silicon` (`aarch64-apple-darwin`, `target-cpu=apple-m1`): one `TapKVM-<v>-macos-apple-silicon.dmg` | Apple is ending Intel support in macOS. Each extra set doubled the macOS build on the scarce macOS runners and needed a second standard library, `lipo` and Rosetta to start the Intel set |
| CI | keep the `macos-universal` job name; **one job named for what it builds** | `macos-arm64` (`macos-15`, an Apple Silicon runner; `macos-26` from D152) runs `build-macos.sh` and uploads the one disk image; the job `macos` and `MACOS_BUILT_LOCALLY` are unchanged | The name said "universal" for three sets already; the release waits for `macos` as before |
| An Intel Mac building | build an arm64 set anyway; **stop with the reason** | `build-macos.sh` stops on an Intel Mac and says to build on an M-series Mac | It could compile the set but not start it, and every set is started before it counts |
| An Intel Mac running a hand-built client | "no published client builds"; **say why** | the client has no platform key for `macos-x86_64`; *Check for a newer version* says TapKVM runs on Apple Silicon Macs only from 1.0.15 | A copy someone built themselves should hear the reason, not look broken |
| The box's uploaded builds | keep the `macos-universal` fallback; **`macos-aarch64` only** | `find_build` no longer falls back to `macos-universal` and the platform name `universal` is no longer accepted | No release ever had a universal file on GitHub, and a universal folder would hand an Intel build to no one |
| An Intel or universal set left in `dist/prod/bin/` | released; **refused** | `release.sh build` and `macos-release-files.sh` stop and name the folder | A stale set from an older build must not be published |
| Staying removed | **a guard test** | `scripts/lib/test-dist.sh`: nothing in the scripts, CI, packaging, crates or `deny.toml` names `x86_64-apple-darwin`, a `macos-intel`/`macos-universal` set, `lipo` or an `-intel`/`-universal` disk image (lines that check the refusal name D147); `test-ci.sh` case n: the only macOS job is `macos-arm64` and the release takes the Apple Silicon disk image only; the client's tests check `build-macos.sh` builds `aarch64-apple-darwin` alone | So a half-removal or an old copy comes back as a failed check |

**The macOS CI failure on `e5dbe0c` is not explained by this:** the `macos-universal` job was never started ("The job was not acquired by Runner of type hosted even after multiple attempts"), so the Intel target never ran; the `macos` job failed because that build did not succeed. Dropping Intel halves the macOS job's work once a runner is given; a run without a runner still fails the job `macos`, and `MACOS_BUILT_LOCALLY` (docs/RELEASING.md) remains the way to release with macOS files built on a Mac.

## D148 — 1.0.16: the release job runs when the macOS build is skipped on purpose

**Decided (2026-12-16; the tag 1.0.15 built every job and published nothing, because the release job was skipped). Selected by: user (release as 1.0.16 with the Mac's disk image), agent (the condition).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Why the release job was skipped | a failed job; a missing secret; **a skipped ancestor** | with MACOS_BUILT_LOCALLY=1 the job macos-arm64 is skipped, the job macos behind it passes, and GitHub skips a job whose condition has no status function when any job before it was skipped | The fallback in docs/RELEASING.md was written but never run |
| The release job's condition | **always() with the results of the jobs it needs**; drop macos-arm64 from the chain; an extra job that republishes | always() && !cancelled() && the tag check && none of the needed jobs failed, was cancelled or was skipped | A real failure, a cancelled run or a job skipped because one before it failed must still publish nothing; the macOS build is not among the direct needs, the job macos stands for it and fails when the build fails without the variable |
| What to do with the tag 1.0.15 | move it to a new commit; **delete it and release 1.0.16** | deleted (GitHub and local; no release was ever made from it) | A moved tag would give two different commits the same name |
| The 1.0.15 changelog entries | keep a 1.0.15 section that nobody can download; **move them into 1.0.16** | into 1.0.16, with a line saying so | Release notes come from the version's own section |

Guard: scripts/lib/test-ci.sh case o evaluates the condition for a tag with every job passing, a branch, and a tag with a failed, a cancelled and a skipped job, and requires always() whenever a job the release waits for can be skipped; the macos job's own script is run for MACOS_BUILT_LOCALLY=1 with a cancelled build too.

## D149 — 1.0.16: GitHub's analysis before the tag, and only the latest release kept

**Decided (2026-12-16; the owner asked for both as part of the release process). Selected by: user (what), agent (wording and where it is written).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| When GitHub's code scanning and Dependabot alerts are looked at | after the release; **before the tag, on the pushed `main`** | push `main` without the tag, wait for CodeQL and Dependabot, fix the open alerts in code, then bump and tag | A tag and a release cannot be taken back cleanly; a fix after them is another release |
| Alerts that cannot be fixed in code | dismiss them; **list them with the reason for the owner** | listed; none dismissed without the owner's OK | The owner decides what a false positive is |
| Older tags and releases | keep all; **keep only the latest** | after a release is published and verified, delete the older releases and tags (GitHub and local) | The project is stabilising; temporary, until the owner says otherwise |
| Where it is written | the devlog only; **docs/RELEASING.md steps and two short rules in AGENTS.md** | RELEASING.md "Before tagging" and "Cleaning up older releases", AGENTS.md rules 11 and 12 | Any coding agent reads AGENTS.md first and follows the link |

## D150 — 1.0.16: JSON from outside is size-limited and typed before it is parsed

**Decided (2026-12-16; GitHub's code scanning reported six places that parsed request bodies or typed settings without validation). Selected by: agent.**

| Question | Options | Chosen | Why |
|---|---|---|---|
| How such JSON is read | as before (serde straight from the bytes, the router's 2 MB body limit); **one helper with a limit per caller** | `bounded_json::parse`: refused above the caller's limit before parsing, always into a named type; serde_json's 128-level nesting limit stays | One place to read, test and review; a setting or a body can neither be huge nor of an unknown shape |
| The limits | one for all; **per kind** | 8 KiB for a body with an accepted risk; 64 KiB for the custom firewall rules (64 rules); 50 × 4000 × 6 bytes for the macros (every script at its longest, escaped) | Each fits the longest valid value with room; tests check both sides of each limit |
| An oversized optional body | an error; **accepts nothing** | treated like no body: the risk is asked for again | Older pages and scripts send no body; a huge one is not a valid acknowledgement |
| What the scan still reports | dismiss; **list for the owner** | the one call of serde_json inside the helper stays a finding (CodeQL has no model for a length check), listed with the other findings that cannot be fixed in code | No finding is dismissed without the owner's OK (D149) |

## D151 — The macOS gate and the release job when GitHub gives the macOS build no runner

**Decided (2026-12-17; the v1.0.17 tag run failed in the job `macos` with "the macOS build ended: abandoned"). Selected by: agent.**

| Question | Options | Chosen | Why |
|---|---|---|---|
| What `abandoned` is | a failure of the build; a cancellation by a newer run; **GitHub never gave the job a runner** | GitHub's result for a job it queued and never assigned a runner: `macos-arm64` of run 49782130578 has conclusion `cancelled`, no runner, no steps, 15m 1s, and the annotation "The job was not acquired by Runner of type hosted even after multiple attempts"; the `macos` job then read `needs.macos-arm64.result` as `abandoned`. GitHub's contexts reference lists only success, failure, cancelled and skipped; ClickHouse (PR 116648) and Jetpack (commit 5140f16) describe the same undocumented value | The build never started, so nothing in the code failed; the disk image is still missing |
| The job `macos` on `abandoned` | pass, as if built on a Mac; **fail, with a message that says why** | fails (as before), and says that GitHub gave the macOS build no runner, that the failed jobs can be re-run later, and that a release with macOS files built on a Mac follows docs/RELEASING.md (`MACOS_BUILT_LOCALLY=1`) | D147: a run without a runner still fails the job `macos`, and the variable is the way to release with macOS files from a Mac. Passing would make a branch run green without the macOS build |
| Setting `MACOS_BUILT_LOCALLY=1` and re-running the failed jobs of the same tag | allowed by the gate; **not a way to publish** | not offered as a fix | With the variable set, `macos-arm64` is skipped, and the release job does not run when a job it needs was skipped (D148). The variable is set before the tag (docs/RELEASING.md) |
| The release job's condition | unchanged; **also refuse `abandoned`** | `!contains(needs.*.result, 'abandoned')` added | Before, a tag with a needed job ending `abandoned` and the others successful would have run the release job (case o evaluates it: True on the old condition). Today the job `macos` turns an abandoned macOS build into a failure first, so nothing was published, but the condition should refuse every result that is not success |

Guard: scripts/lib/test-ci.sh case p runs the `macos` script with an abandoned build (with and without the variable) and requires a failure that says GitHub gave it no runner; case o requires the release condition to be false for a tag with an abandoned job. Both fail on the workflow before this change.

## D152 — The upgrade test's previous release, the client upgrade from 1.0.15 on, and the macOS runner

**Decided (2026-12-19; CI runs 49968669595 and 50253808135 on main failed in 8 distribution jobs and in the macOS build). Selected by: owner (make the proposed fixes), details by agent.**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Which release the upgrade test starts from | the newest tag (`git describe`); **the newest release lower than the build's version** | `scripts/lib/prev-release.sh VERSION` reads tags or `dist/release` folder names and prints the newest X.Y.Z below VERSION, or nothing; CI and `scripts/test-distros.sh` both use it | After 1.0.17 was published and the older releases deleted (D149), the newest tag was the build's own version: both runs upgraded 1.0.17 to 1.0.17 and failed "version did not go up". The local script already took only an older release; now one rule for both. With none (main between a release and the next bump), the upgrade is skipped with a note, as before 1.0.17. A tag run gets the release before it, as `HEAD^` did |
| The client upgrade from a release without a viewer | skip it; **upgrade the previous `tapkvm-client` package** | from a release with a `tapkvm-client` package (1.0.15 and later): its client set up as a Pi screen (a saved box written as the window writes it, `tapkvm-client-kiosk enable`), upgraded by apt or dnf; the version must go up and the settings, start at login, saved box, old names and removal are checked. A previous client that is not older fails with a message naming prev-release.sh | 1.0.17 ships `tapkvm-client`, not `tapkvm-viewer`, so the test stopped with "no previous tapkvm-viewer package". The viewer path stays for a 1.0.14 release folder. Since 1.0.15 the client's updater is in the window, so there is no headless self-update to test |
| The macOS runner | stay on `macos-15` and fall back to `hdiutil create -volname`; **`macos-26`** | `runs-on: macos-26`; `diskutil image create from --format UDZO --volumeName` kept | Run 49968669595 got `macos-15-arm64` and stopped with "Unknown option '--volumeName'" (exit 64); its usage text lists only --encrypt, --verbose, --stdinpassphrase, --plist, --format. The published 1.0.17 image, made on the owner's Mac with the same command, holds an APFS volume named "TapKVM 1.0.17", so newer macOS takes it. `macos-26` is GitHub's generally available Apple Silicon image (Feb 2026). hdiutil would undo be2928c (diskutil only) |
| Finding it before the build | read `--help`; **try it** | `scripts/lib/macos-dmg.sh`: `dmg_check` makes an image of a small folder with `--volumeName` (build-macos.sh, before compiling, and package.sh), `dmg_make` makes the real one | The help text check passed on macOS 15 and the build failed an hour later; the man page lists `--volumeName` only for `create blank`, so the help text is no proof either way |

Guard: scripts/lib/test-ci.sh case q (prev-release.sh on 8 tag sets, and CI and test-distros.sh use it; failed first: no such script); scripts/lib/test-release.sh case f (a fake diskutil like macOS 15 is refused before the build with --volumeName named, a newer one accepted and the volume named; failed first: no such script). The client upgrade path was run in containers on Debian 13 and 12, Ubuntu 26.04 and 24.04, Fedora 44 and AlmaLinux 10 (1.0.16-labelled copies of the 1.0.17 packages to the real 1.0.17 packages: passed), Rocky 9 and AlmaLinux 9 (glibc 2.34: both refused, as they must be), and from 1.0.17 to 1.0.17 (fails with the prev-release.sh message). Not yet proven: `macos-26` making the image (needs a CI run).

Docs (the same day): the README said edition 2026; rustc 1.100.1 refuses `--edition 2026` ("must be one of: <2015|2018|2021|2024|future>") and its help says the stable edition is 2024, so the README was wrong and Cargo.toml right. `scripts/lib/check-docs.sh` check 6 now compares the docs' edition, Rust version, D1–Dn ranges and the README's server commands with Cargo.toml, rust-toolchain.toml, docs/DECISIONS.md and enum Cmd (scripts/lib/test-docs.sh: 5 new cases, failed first; on the repository it found the 8 mismatches fixed with it).

## D153 — The Linux client on older systems: a second build, tapkvm-client-compat, linked for glibc 2.17

**Decided (2026-12-19). Selected by: owner (two builds, the second a fallback for older systems; first one build was proposed and made, then the owner chose two).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Why 1.0.17 needed glibc 2.35 | the code; **the glibc it was linked for (2.36)** | linking against 2.36 picks the newest versions of plain functions: `hypot` (2.35), `dlopen`, `pthread_create` (2.34), `stat64` (2.33), `exp`, `log`, `pow` (2.29). Older glibc has every one of them under an older version | `objdump -T` of the 1.0.17 x86-64 client |
| Older systems | refuse them (as before); one build linked for 2.17 for everyone; **a second build for older systems** | `tapkvm-client` stays linked for glibc 2.36 (`CLIENT_GLIBC`); `tapkvm-client-compat` is the same client linked for **glibc 2.17** (`CLIENT_COMPAT_GLIBC`, `cargo zigbuild --target <triple>.2.17`), for x86-64, ARM64 and ARMv7 | The owner's choice: the main build keeps the newer, faster versions of `exp`, `log` and `pow` (glibc 2.29) on current systems, and older systems get a fallback. One build was made and tested first; it worked on glibc 2.26 to 2.41 |
| Its files | a variant inside the same package; **its own names** | `tapkvm-client-compat_<v>_<arch>.deb`, `tapkvm-client-compat-<v>-<rel>.<arch>.rpm`, `tapkvm-client-<v>-linux-<arch>-compat.tar.gz` (folder `tapkvm-client-<v>-linux-<arch>-compat/`, program `tapkvm-client`); in `dist/<variant>/bin/linux-<arch>/` as `tapkvm-client-compat` | apt and dnf can't hold two builds of one package name. The packages install the same files (`/usr/bin/tapkvm-client`, the launcher, the old names) and conflict with and replace each other, so moving between them keeps the settings. The Raspberry Pi bundle keeps the main build (Raspberry Pi OS bookworm and newer) |
| Updates | the client picks by the system's glibc; **each build updates to its own kind** | the compat build is built with `TAPKVM_CLIENT_COMPAT=1`; its platform key is `linux-<arch>-compat`, which the box (`valid_platform`, its client store, the GitHub fetch) and the GitHub updater (`viewer_asset`) know | No guessing at run time: a build that runs keeps getting the kind that runs. A main build never starts on an old system, so it never asks |
| The sound library at link time | an older libasound in the image; **let the linker skip that library's own needs (compat build)** | `-C link-arg=-Wl,--allow-shlib-undefined` for the compat build only | The image's libasound (Debian 12) needs glibc 2.34 itself, and the linker refused it (dlopen@GLIBC_2.34 and 19 more, all from libasound.so). At run time the client loads the system's own libasound. Our binary's own needs are checked after every build |
| Guards | none; **refuse a build that needs a newer glibc than it is linked for** | `client_glibc_check BIN LIMIT` in scripts/lib/dist.sh, run by build-all.sh on both builds | A dependency that starts using a newer function would raise a floor silently otherwise |
| The compat rpm's compression | zstd (the default); **xz** | `_binary_payload w9.xzdio` in the client spec (both builds) | Amazon Linux 2's rpm 4.11 cannot read zstd (rpmlib(PayloadIsZstd)); xz is read by old and new rpm (installed on Amazon Linux 2, Rocky Linux 8, Fedora 44, AlmaLinux 10) |
| qemu | by hand; **set up and checked by the scripts** | `scripts/lib/qemu.sh` (`qemu_check`: the binfmt entry exists, is enabled and has the F flag, which containers need; else the fix is named), used by `scripts/test-client-floor.sh` and `package.sh verify-deb`/`verify-rpm`; `scripts/bootstrap.sh` installs qemu (apt `qemu-user-binfmt`, dnf `qemu-user-static`, pacman `qemu-user-static` and `qemu-user-static-binfmt`); CI uses Docker's setup-qemu-action (pinned) | The owner asked that anything needing qemu be set up and automated |

Tests: Rust: `compat_builds_keep_their_track` (client), `compat_clients_have_their_own_files` (tapkvm-pkg), `compat_clients_have_their_own_platform` (server); scripts: test-dist.sh (both limits, both builds built and checked, both packaged, both released), test-ci.sh case r (CI counts and lists the compat builds, the client-floor job with qemu, the release waits for it), test-qemu.sh. All failed first. `scripts/test-client-floor.sh` (scripts/lib/client-floor-images.txt) in `scripts/check.sh --distros` and CI's `client-floor` job: on Amazon Linux 2 (2.26), Ubuntu 18.04 (2.27), Rocky Linux 8 x86-64 and ARM64 (2.28), Ubuntu 20.04 (2.31) and Debian 10 ARM64 and ARMv7 (2.28) under qemu, the main package is refused and tapkvm-client-compat installs, runs under both names and is removed.

Proof of the glibc 2.17 build (2026-12-19, before the split): it needs at most GLIBC_2.17 (x86-64, ARM64, ARMv7); the 1.0.17 client does not start on Amazon Linux 2, Ubuntu 18.04, Rocky Linux 8, Ubuntu 20.04 or Rocky Linux 9, the 2.17 build starts on all, and its 164 client tests pass on Amazon Linux 2, Ubuntu 18.04, Rocky Linux 8 and 9 and Debian 13.

## D154 — The board choice in config.toml, and one tested writer for boot settings

**Decided (2026-12-19; the distribution, platform and board audit found the board override only in an environment variable, and two of three boot-config methods only warning). Selected by: agent (the owner approved the plan).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Where a chosen board is kept | `TAPKVM_BOARD` only (before); a systemd drop-in; **`[board] id` in config.toml** | `[board] id` (`auto` = detect); `tapkvm-server board set vendor/board|auto` writes it with toml_edit, keeping every other line; the installer saves `TAPKVM_BOARD` there | The installer and the services read the same file; before, an override at install time was lost for the running services (gadget, modules, power monitor) |
| Precedence | config first; **the environment first** | `TAPKVM_BOARD`, then config.toml, then detection; an id with no profile is skipped with a warning | An environment variable is set for one process on purpose (tests, a one-off); config is the lasting choice |
| Seeing the source | not shown; **shown** | `board show` prints `# chosen by: environment|config|detected`; `board env` exports `TAPKVM_BOARD_CHOSEN` | A wrong board is the first thing to rule out |
| How boot settings are written | sed in the installer per method; **one Rust writer per method, pure text in and out** | `board::bootcfg::apply` for `rpi-config-txt`, `armbian-env` (merged into `overlays=`) and `extlinux` (`fdtoverlays` in every entry, after its `fdt`/`fdtdir` line); `tapkvm-server board boot-config [--apply]` | Each method is golden-tested, idempotent and keeps unknown lines; the config.txt test reproduces what the shell step wrote. Armbian and extlinux boards only warned before |
| Overlays for those boards | write values now; **none until tested on the board** | the 23 armbian-env and extlinux profiles keep `overlays = []` | No overlay is listed for them today, and an untested overlay can stop a board from booting; the writer is there when one is |

Tests: `the_board_choice_comes_from_the_environment_the_config_or_detection`; `bootcfg_tests.rs` (each method, twice; the Pi 5 port and `--no-usb-gadget`; refused values; every profile applies to a sample file). All failed first.

## D155 — A Mac is updated from its signed disk image

**Decided (2026-12-19; audit B3). Selected by: agent (the owner approved the plan).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| How a Mac gets an update | none (before: no macOS file for GitHub updates, and a box update wrote into the app); replace the program inside TapKVM.app; **download the signed disk image** | a copy inside an `.app` bundle counts as installed by the `disk-image` "package manager": Help → Install update downloads `TapKVM-<v>-macos-apple-silicon.dmg`, checks it against the signed `SHA256SUMS`, keeps it in Downloads and says to open it; a box update tells the same | Writing into the bundle breaks its signature; the disk image is the signed whole |

Tests: `a_mac_gets_the_signed_disk_image_never_an_in_place_replace` (failed first).


## D156 — Test reach: the installer with systemd, ARM packages, Windows and macOS client tests, boards to pipelines

**Decided (2026-12-19; audit A4, A5, A11, B2, C12, step 2 of the plan). Selected by: agent (the owner approved the plan).**

| Question | Options | Chosen | Why |
|---|---|---|---|
| Where the whole installer runs before a release | its package step only (before); a VM per distribution; **a container with systemd as PID 1** | `scripts/test-systemd-install.sh`, the `systemd` step of `scripts/test-distros.sh`: `setup.sh --yes`, both services enabled and active, the admin page answering with the certificate `tapkvm-server fingerprint` names, firewalld's port open where it runs, and the same after a second run | The unit's user, groups and sandbox only fail when systemd starts it. The first run found one: a minimal Debian 13 has no `render` group, so systemd refused to start `tapkvm-server` (216/GROUP); the installer now creates `video`, `audio` and `render` when missing (A11) |
| How that container runs | `--privileged`; **unprivileged: its own cgroup namespace made writable for systemd, `SYS_ADMIN` inside it** | unprivileged; `/proc/sys` must be read-only or the test refuses to run; the image masks `systemd-binfmt`, the binfmt mounts and `systemd-sysctl` | A privileged container shares the machine's kernel: its `systemd-binfmt` unregistered every binfmt handler when it stopped, which took qemu away from the host (found during this work, handlers restored) |
| Images for one CPU type | bare names (`debian:13`) everywhere; **per-CPU repositories for ARM (`arm64v8/…`, `arm32v7/…`), x86-64 asked for by name** | `test-arm-packages.sh` never uses a bare name; `test-systemd-install.sh` runs `linux/amd64` and refuses anything else; `test-distros.sh` pulls an image again when its tag holds another CPU's | Docker keeps one CPU type per tag: pulling `debian:13` for armhf made the next x86-64 run test Debian under qemu |
| The ARM packages | built and installed on x86-64 only (before); **installed under qemu** | `scripts/test-arm-packages.sh` (in `scripts/check.sh --distros`): the server and client `.deb` on Debian 13 arm64 and armhf, the `.rpm` on Fedora 44 arm64, and Raspberry Pi OS as the installer sees it (armhf with `/etc/rpi-issue`, `os show` must say `raspios`) | The boxes are ARM; nothing installed an ARM package before a release |
| The client packages in the distribution gate | CI only (`verify-deb`); **every deb and rpm image** | `packaging/deb/test-client.sh` and a new `packaging/rpm/test-client.sh` (contents, Conflicts/Replaces or Obsoletes, the ARMv6 guard, install, removal) run in the packages step and in `verify-rpm` | CI found a stale Conflicts check the local gate never ran (e5d9af9); the rpm had no such test at all |
| The client on Windows and macOS | built only; **its tests run there** | CI runs `cargo test -p tapkvm-client -p tapkvm-proto -p tapkvm-pkg` on windows-2022, windows-11-arm and macos-26; the local gate compiles the client for Windows (never the server, for any Windows CPU: the owner's choice on 2026-12-20, `test-ci.sh` rule m) and the server and client for macOS, and builds or checks those tests (`scripts/lib/check-windows.sh`, `check-macos.sh`, the cross-build image when mingw is missing) instead of skipping | A `tapkvm-pkg` test read Unix file modes and did not compile for Windows; nothing had noticed |
| Board profile to pipeline | fixtures detect the board (before); **and each capture module maps to the profile's backend** | `pipeline::backend::from_device_info` (pure) decides the backend from `v4l2-ctl --info`; `every_board_profile_maps_to_a_pipeline` checks each profile's capture modules against a table of V4L2 driver names and that the backend has golden pipelines | A profile naming a driver detection doesn't know would silently capture as UVC |
| A box's own update path (A9: the only one on Arch) | the mocked-systemctl test of `update-apply.sh` only (before); **the real path in the systemd container** | the systemd test signs this build as a `.tapkvmpkg` with a throwaway key (`cargo xtask release-key --pub-dir`, `bundle --keys`: its public half never goes to `deploy/update-keys`), trusts it only in the container, runs `admin update apply` and `rollback --yes`, and checks each ends `done` / `rolled-back` with both services active and a user made before still there | Every box updates this way from the admin page; Arch has no other. The key options keep a test key out of the folder every device trusts (the first try at the test put one there, removed) |

Tests: `rpm/test-client.sh` against the 1.0.17 rpm (no D153 Conflicts), the systemd install on Debian 13 before the group fix, test-ci case s, the Windows test compile, and the board-to-pipeline test with a driver left out, each failed first (`_temp/failruns-20261219/`).

## D157 — An Android app in this repository

**Decided (2026-12-19). Selected by: user** (an Android client in its own folder of this repository, built and checked by the same scripts and CI; Android 13 and newer; light and dark themes and a modern touch interface; the desktop client's options, updates and features) **+ agent** (how, below). It reverses D27/G17's "no mobile app" for Android only.

| Question | Options | Chosen | Why |
|---|---|---|---|
| Where it lives | a separate repository; a folder in this one | **`android/`, a workspace crate (`tapkvm-android`)** | One version, one lock file, and the same supply-chain, notices and version checks as the rest (`deny.toml` lists the Android targets) |
| How it is built | Android Studio and Gradle; **cargo-ndk, aapt2, zipalign and apksigner from a script** | `scripts/build-android.sh` (`scripts/build-all.sh android`), output in `dist/<variant>/bin/android/` | No Gradle or Kotlin to keep up yet (the app has no Java code); the script runs the same locally and in CI |
| The interface | a Kotlin/Compose app over a Rust library; **the client's egui, in a touch theme** | egui in a NativeActivity; the theme in `crates/tapkvm-client/src/touch_theme.rs` (tested on the host), its look in `android/DESIGN.md` | Most code is shared with the desktop client; a Kotlin shell can come later for what only Java offers (QR scanning, the key store, the package installer) |
| Which phones | ARMv7 too; **arm64-v8a and x86_64**; arm64 only | arm64-v8a (phones, tablets) and x86_64 (emulators, Chromebooks); minimum Android 13 (user) | Android 13 phones are 64-bit; 32-bit Android TV boxes would need armeabi-v7a later |
| Application id | `io.github.<owner>.tapkvm` (ties it to one GitHub owner, D138); **`org.tapkvm.android`** | `org.tapkvm.android` | Android updates an app only under the same id and key: settle it before the first public release |
| Signing | **a release key from the environment, else a local test key**; always the test key | `TAPKVM_ANDROID_KEYSTORE` (+ `_PASS`, `_KEY_ALIAS`), else `$TAPKVM_CACHE/android/debug.keystore`; `VARIANT` says `signed=release` or `signed=test` | Who keeps the release key is the owner's decision; until then every build is a test build |
| In the release | **not yet**; attached to every release now | CI builds, lints and keeps the APK as an artifact (job `android`, which the release waits for); the release does not publish it (changed by D160: published from 1.0.18) | The app is a preview: the box list still holds sample boxes and several menu entries only say what they will do |
| Checks | none; lint the Android build only; **also build the app on the PC and test it there** | `scripts/build-android.sh --lint` in `check.sh`'s Rust stage (skipped without the tools); everything but the entry point, the phone's settings and JNI builds on the PC, so `cargo test --workspace` (check.sh, CI) runs its tests (`android/src/live_tests.rs`, `mock_tests.rs`, against the client's stand-in box); `scripts/lib/test-dist.sh` and `scripts/lib/test-ci.sh` (rule t) guard the build name and the CI job | A test that needs a phone runs nowhere; the screens and the stream need none (first: Android-only, tests added the same day) |

Tests: `scripts/lib/test-dist.sh` (the `android` folder and build name), `scripts/lib/test-ci.sh` rule t, `touch_theme` tests in the client, `committed_icons_match_the_logo` (the launcher icons): each failed first. Found on a phone emulator and a real box: docs/ANDROID.md.

## D158 — Pairing the Android app from the box's QR code

**Decided (2026-12-20). Selected by: user** (every way of pairing by the box's QR code: a link from the phone's camera app, pasting the link, a scanner inside the app with the camera permission, and a picture of the code) **+ agent** (how, below). It amends D157's "no Java code".

| Question | Options | Chosen | Why |
|---|---|---|---|
| Which ways in | the link only (the phone's camera app reads the code; no permission); the link and pasting; **the link, pasting, an in-app scanner and a picture** | all four (user) | The link needs nothing from the app; the scanner and the picture cover phones whose camera app does not open links, and a code seen on another screen |
| The certificate | compare the fingerprint by eye as for an address; **pin it from the code** | the `fp` of `tapkvm://pair?...` is pinned before anything is sent; a box with another certificate gets no code (`pairing_tests.rs`) | The code is single-use and short-lived; the fingerprint comes with it from the admin page, so there is nothing to compare |
| Reading QR codes | Google's ML Kit or ZXing (Java; ML Kit needs Play services); **`rqrr` in Rust** | `rqrr` 0.11 (MIT or Apache-2.0, with ISC parts), read at a few sizes (`scan.rs`) | Runs on the PC for the tests, no Play services, nothing sent anywhere; one size can miss a code whose modules fall between pixels |
| The camera | NDK camera (`ACameraManager`) from Rust; CameraX (AndroidX, Gradle); **Camera2 from a small Java activity** | `TapKvmActivity.java` (extends NativeActivity): Camera2 with an `ImageReader`, the luma plane of the newest frame at about 1280×720 to Rust over JNI; the camera runs only while the scanner is open and stops when the app is paused | Camera2 is Android's own API, with no AndroidX or Gradle; the permission dialog and the photo picker need an activity anyway |
| The permission | ask at start; **ask when the scanner first opens**; no camera | `CAMERA` asked for on first use; refused, the scanner says how to allow it and offers a picture; `uses-feature camera.any` not required, so phones without a camera install it | Asked when its use is plain; no camera is never a dead end |
| Pictures | storage permission and a file chooser; **Android's photo picker** (`ACTION_PICK_IMAGES`) and *Share to TapKVM* | both; no storage permission | The picker hands over only the picture chosen |
| Java in the build | Gradle; **`javac` and `d8` from build-tools in `scripts/build-android.sh`** | `javac --release 17 -Xlint:all -Werror` (also in `--lint`), then `d8` into `classes.dex`; `javac` from `JAVA_HOME`, the PATH or Android Studio's own JDK | One file of Java needs no Gradle; warnings fail it as clippy's do |

Tests (each failed first): `android/src/pairing_tests.rs` (links read and refused with the reason, pairing against the stand-in box, the code sent only to the pinned certificate), `android/src/scan_tests.rs` (codes on a screen, turned, with row padding, in colour, in large photos, none), the screens in `mock_tests.rs` (pasted and opened links, the scanner following the camera, refused camera, pictures, every screen size) and `inbox.rs`. Tried on the Android 13 emulator: a link from another app, the permission refused, the photo picker, the camera's view; not yet a code read by a real camera.

## D159 — Remote access through a Cloudflare tunnel, end to end encrypted

**Decided (2026-12-20). Selected by: user** (Cloudflare tunnel; the apps' channel encrypted end to end inside it; apps only, the admin pages stay on the private network; a named tunnel on the owner's domain; the private network first, the tunnel as failover, the private network checked again quietly in the background and taken back as soon as it answers; every app: Windows, macOS, Linux, the kiosk, Android) **+ agent** (how, below).

| Question | Options | Chosen | Why |
|---|---|---|---|
| What Cloudflare can read | Cloudflare ends TLS and sees the picture, keys and sign-in; cloudflared on every app; **the box's own TLS inside a WebSocket** | the app's TLS runs inside a WebSocket at `wss://<host>/e2e` and ends on the box, pinned to its certificate as on the private network; Cloudflare ends only the outer HTTPS | Privacy first: nothing readable passes Cloudflare (`forward_tests.rs`: the request, the answer and a token are not in what the relay carried); a box with another certificate behind the tunnel fails the pin |
| The box's end | cloudflared to the HTTPS port; a loopback port for the tunnel; **a Unix socket for the tunnel** | `tunnel.rs`: `/run/tapkvm-server/e2e/e2e.sock`, `/e2e` only, refused unless remote access is on; inside, the box's own TLS settings (`tls_server::active_config`) and only `/api/…` | cloudflared proxies WebSockets to a Unix-socket origin as to any HTTP origin (its `proxy.go`), so its unit can be denied every loopback and private address: the socket is all it can reach, whatever the tunnel's ingress at Cloudflare says; the admin pages are not served there |
| Who a tunnelled client is | 127.0.0.1 (what the box sees); **the address Cloudflare reports** | `CF-Connecting-IP`, required; missing, unreadable or private is refused (400) | A loopback or private address would count as local: the unencrypted stream (D62) and the per-address limits must see the real one (`tests/tunnel.rs`) |
| The apps' end | a new transport in every app; **a loopback port per box that carries each connection through one WebSocket** | `tapkvm-reach`: `Forwarder` on 127.0.0.1:random, at most 16 connections; the apps' HTTPS, stream and pin code runs unchanged against it | One small crate for every app, Android included; the pinned TLS is the same code on both paths |
| Cloudflare's certificate (outer TLS) | the system's store (Android needs a Java part for it); **Mozilla's roots (`webpki-roots`)** | `webpki-roots` 1.0 (CDLA-Permissive-2.0, allowed in `deny.toml`) | The same on every system; the inner channel is pinned anyway, the outer one only hides which box from the local network |
| Choosing the way | the tunnel always; race both; **the private network first** | `route::address`: the box's pinned certificate on its private address within 2 s, else the tunnel; another device on the same private address (another network) leads to the tunnel, never to a certificate warning | An open port is not the box: a hotel's 192.168.1.10 must not raise a certificate alarm |
| Using the tunnel | as soon as the private address fails; **only once the box answers through it** | `route::address`: the box's pinned certificate must complete a handshake through the tunnel within 8 s (`TUNNEL_PROBE_TIMEOUT`); a tunnel that is down or leads to another certificate is not used and nothing is kept, so the next attempt looks at both again | The owner asked that the tunnel be checked before falling back to it; an app that switched to a dead tunnel would replace a clear "cannot reach" with a slower one (`the_tunnel_is_checked_before_it_is_used`, failed first) |
| Where the apps learn the hostname | typed into every app; **from the box** | `/api/info` `tunnel`, read on the private network (when adding or pairing, and once per connection there) and saved with the box | Nothing to type or keep in step; a hostname is accepted only when it is a plain hostname |
| Moving back | on the next reconnect; **in the background while on the tunnel** | `schedule.rs`: tries after 3, 5, 10, 20 s, then every 30 s; two answers in a row (1 s apart) move back | Quick when a phone joins Wi-Fi, quiet otherwise (one TLS handshake every 30 s); one lucky answer does not flap the stream |

| cloudflared's identity | DynamicUser with the token as a systemd credential; **a static system user `tapkvm-tunnel`** | `deploy/tapkvm-tunnel.service`: its own user, the token in `/etc/tapkvm-tunnel/token` (root:tapkvm-tunnel 0640), started only when that file and the binary exist | systemd credentials did not reach the service in the systemd test container (they did on a desktop); a plain file readable only by root and that user works everywhere and is as private |
| What cloudflared can reach | trust its ingress rules; nftables rules per user; **systemd's address filter on the unit** | `IPAddressDeny=` for loopback and every private, link-local and reserved range; `InaccessiblePaths=` for TapKVM's settings, data and sockets; the tunnel socket bound read-only at `/run/tapkvm-e2e`; Cloudflare's resolvers bound over `/etc/resolv.conf` (no router DNS, which is a private address); no capabilities, `ProtectSystem=strict`, a system-call filter | The kernel enforces it whatever Cloudflare's dashboard routes to; `scripts/test-tunnel-unit.sh` proves it in a systemd container: each private address is reachable outside the unit and blocked inside it, a public one is not, the socket answers, the settings are unreadable, and the real cloudflared starts there (`_temp/failruns-20261219/tunnel-unit-no-ipdeny.txt`: without the filter all four addresses were reachable) |
| Which cloudflared, and keeping it current | Debian's or Cloudflare's apt repository; **Cloudflare's GitHub release, fetched by the root helper** | `netd_tunnel.rs`: the file for the CPU (`arm` is GOARM=5 for ARMv6, `armhf` is GOARM=7); installed only when GitHub's digest, the checksum in the release notes and the downloaded file agree; daily job `tunnel_update`; a version that does not connect within a minute is replaced by the previous one | One way on every distribution, the ARMv6 build apt would get wrong, and two independent checksums; `--no-autoupdate`, so only the root helper changes the binary |
| Where the token goes | the server's database; **the root helper only** | `POST /api/tunnel` (elevated security.manage) hands it to the helper, which checks its form and writes the file; the server keeps the hostname and on/off, never the token; it is not in the audit trail, the API's answers or any command line | A database backup or the audit export must not carry a credential for the tunnel |

Tests (each failed first or checked by breaking the rule they guard, runs in `_temp/failruns-20261219/`): `tapkvm-reach` and `tapkvm-server` `tests/netd_tunnel.rs` (the file per CPU, the checksums that must agree, install, up to date, the job skipped while off, a bad checksum refused, rollback when it does not connect, on and off with the token on no command line) and `tests/api_tunnel.rs` (elevation and permission, the hostname checked, the token never kept or logged) (the pipe both ways and on errors, only ciphertext at the relay, the pin through the tunnel, hostnames, the connection limit, private first and back, an impostor on the private address, the schedule) and `tapkvm-server` `tests/tunnel.rs` (off by default, the API end to end, no admin pages, Cloudflare's address required and never local, logged with the real address, the hostname shown only when on).

## D160 — Releases built by GitHub as a draft, the Android app included

**Decided (2026-12-20). Selected by: user** (publish the APK with 1.0.18 and every release after it; the owner makes the release key and keeps its password; the application id stays `org.tapkvm.android`) **+ agent** (how, below). It changes D157's "in the release: not yet".

| Question | Options | Chosen | Why |
|---|---|---|---|
| Who makes the key | the agent, with a random password stored next to the update key; **the owner, in their own terminal** | `keytool` with the owner's password (docs/RELEASING.md); the agent never sees the password | The key is the app's identity for good and its password a secret; the owner keeps both |
| Who signs | the PC at release time; **CI on the tag, from two secrets** | job `android`: on `refs/tags/v*` the keystore and password come from `TAPKVM_ANDROID_KEYSTORE_B64` and `TAPKVM_ANDROID_KEYSTORE_PASS`; missing, the tag fails; the keystore file is deleted after the build | Like the update key (`TAPKVM_RELEASE_KEY_B64`): the release is built and published in one place, and a test-signed APK can never be published |
| Its name and list | `tapkvm-android.apk`; **`tapkvm-android-<version>.apk` in `SHA256SUMS-desktop`** | the release job checks `signed=release` and the version in `VARIANT`, lists the APK with the desktop files and signs the list; build provenance covers it | One name per version, checked like the Windows and macOS files |
| The Windows icon on GitHub's builds | zig on the Windows runner; **the Windows SDK's rc.exe** | build.rs compiles `icon.rc` with rc.exe when the target is MSVC and links the `.res`; the desktop job checks the `.exe` with `scripts/lib/pe-icon.py` (rule x) | The release's Windows builds use Microsoft's linker, which takes no resource script; rc.exe ships with every Windows SDK, so nothing is installed |
| Where a release is built | the PC, then uploaded; **GitHub, as a draft** | the release job publishes a draft; the files are installed on the devices from the draft, then `gh release edit --draft=false` makes it public (docs/RELEASING.md) | The owner prefers GitHub to build the release, APK included, and wants it tested on the devices and over the real tunnel before anyone can download it; devices never see a draft |
| Preview | hold it back until the app is finished; **publish it as a preview** | the release notes and docs/ANDROID.md say what is not done yet | The owner asked for it in this release |

Tests: `scripts/lib/test-ci.sh` rule u (the key from the secrets, the name, the list) and rule v (a draft), each of which failed first (`_temp/failruns-20261219/ci-release-apk.txt`, `ci-draft.txt`).

## D161 — The bell: tasks and alerts by permission; long helper actions one at a time

**Decided (2026-12-20). Selected by: user** (a bell with tasks and alerts like a cloud console's; who sees an item: its starter and anyone holding the permission it needs; 30 days or 200 items, read and dismissed per user; the next release is 1.1.0) **+ agent** (how, below).

| Question | Options | Chosen | Why |
|---|---|---|---|
| Two presses of one action | refuse the second; **run one at a time and hand back the running task** | the helper's cloudflared and Lynis installers each hold a lock; the page's second press gets the running task | 1.0.18's remote-access switch on a Pi Zero W: the button showed no progress, was pressed again during the 37 MB download, and both runs deleted the shared work folder under each other ("os error 2") |
| A failure's reason | "failed"; **the helper's message, the token replaced** | the audit result of `tunnel.on` / `tunnel.off` is the error text, as `netd_audited` already does elsewhere | The trail alone could not explain the Pi's failure |
| What the bell shows | tasks only; **tasks and alerts** | long actions as tasks with a step and progress; important warnings and errors, and failed scheduled jobs, as alerts | The owner asked for both |
| Who sees an item | own only; admins see all; **its starter, and anyone holding the permission it needs** | each item stores the permission key; every read filters by the caller's current permissions; marking an item one may not see is a 404 | Two admins see each other's work, nobody sees what they could not do, and a lost permission hides the items at once |
| needrestart's kernel on Raspberry Pi | leave it; turn kernel checks off on Pi; **count only a new version number** | `parse_needrestart` treats the same version in another flavour (`6.18.65+rpt-rpi-v6` running, `…-rpi-v8` expected) as current; our drop-in sets `kernelhints = -1` only where no distribution file set 0 | Raspberry Pi OS installs v6, v7 and v8 kernels on every board and needrestart expects the highest; the Pi Zero W showed a restart pending forever, and our drop-in (read after `rpi-kernel.conf`) undid Raspberry Pi OS's own fix. A version comparison works on every distribution: Debian, Ubuntu and Fedora updates always change it |
| Retention | 7 days; until dismissed; **30 days or the newest 200** | pruned hourly with the logs; running tasks are kept; read and dismissed are per user | The audit trail keeps its own longer record |
| Progress | a spinner; **the helper's own step** | the installers set a step and a rough percentage (`progress.rs`); while a task runs the server asks the helper (`NetdRequest::Progress`) every second; the button that started it shows the step | A Pi Zero W downloads cloudflared for minutes; the owner saw no progress and pressed again |
| Which events alert | every warning; **those the people with a permission act on** | `bell::alert_for`: remote access and security sources to security.manage, health (storage, temperature) to dashboard.view, updates, backups and jobs to system.manage, other errors to system.manage; an unstable input or a viewer leaving stays in the event log; the same problem with other numbers counts up | The bell stays a list of things to act on |

Tests (each failed first or was checked by breaking the code it guards): `tests/notices.rs` (a task seen by who may see it, the helper's step, the token in neither the bell nor the trail; a second press hands back the task; read and dismiss per user and a 404 for what one may not see; alerts by permission and counted; failed scheduled jobs; retention and restarts), `bell.rs` (which events alert), `progress.rs`, `tests/js.rs` `the_bell_shows_tasks_and_alerts`, and `tests/api_tunnel.rs` following the task. Breaking the permission filter or the hand-back fails five of the six.

## D162 — The Android app: two builds, kept boxes, Android's own Back and restarts

**Decided (2026-12-20). Selected by: user** (releases publish a normal app and a dev build with samples; the app must not show sample boxes or pretend to do things; Back must not close it; messages in place, not pop-ups; light and dark must work; no leaks; security as for the other clients) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| Sample boxes and unwired entries | in every build; **only in a dev build** | the `samples` feature; `build-android.sh --variant dev` gives it the app id `org.tapkvm.android.dev` and the name "TapKVM dev"; CI checks both APKs and the release publishes both | 1.0.18 showed every person "Rack DVR", "Office PC" and answers such as "Wake-on-LAN sent" for things it did not do. A separate app id lets both install side by side |
| Entries not wired yet | answer with a message; **not listed in the app** | the released menu has only what works; *Send keys*, *Type text…* and *Refresh the picture* now reach the box | A message saying something was done when it was not misleads |
| Messages | pop-up (snackbar); **in place** | under *Add a box* on the list; in the status chip of a box's screen | The owner found the pop-ups intrusive |
| Activity restarts | a Kotlin shell; **end the loop on Destroy** | vendored `winit` (Destroy ends the loop; a new loop may start in the same process) and `eframe` (no lookup of a window that is gone), `third_party/README.md` | Fixes the "isn't responding" hang, Back seeming to close the app and the splash screen on reopening, with two small patches instead of a second app shell | <!-- history -->
| Back | the Back key; **Android's back callback, and the key** | `enableOnBackInvokedCallback`; the callback is registered while something can close or go up; on the list with nothing open Android has Back, and Back as a key (Android 13 to 15) puts the app away | Android 16 sends apps targeting it no Back key, so Back left the app from every screen |
| Kept boxes | in memory; **a file in the app's private storage** | `boxes.json`: name, address, pinned certificate, tunnel, and the device token sealed with AES-GCM under a key in Android's Keystore; owner-only, written to a temporary file and renamed; a token that cannot be sealed is not written | The desktop clients keep the same fields; the token is a credential, so a copy of the file must sign nobody in |
| Status on the list | a guess; **checked** | a pinned TLS handshake to the box (and through its tunnel when it has one), every 20 s while the list shows | The chip must say what is true |
| Boxes on this network | sample entry; **mDNS** as the desktop clients, with Android's multicast lock | `nearby.rs` reuses the desktop's `discover.rs` | |
| Where the screens draw | NativeActivity's content rect; **the smaller of it and the system insets** | the activity reports insets (`nativeInsets`) and night mode (`nativeNight`); `setDark` gives the window behind the bars and their icons the theme on screen | Android 15 draws apps targeting SDK 35+ edge to edge, and the content rect then included the status bar; android-activity's copy of the configuration went stale, so dark mode never applied |

Tests (each failed first or was checked by breaking the code it guards): `android/src/mock_tests.rs` (`the_released_app_shows_only_real_boxes`, `boxes_found_on_the_network_can_be_added`, `the_released_menu_offers_only_what_works`, `keys_text_refresh_and_smooth_do_what_they_say`, `messages_show_in_place`, `back_comes_from_android_and_the_list_lets_it_go`, `escape_reaches_the_source_in_control`, `a_stream_that_ends_lets_you_leave`, `picture_size_is_a_choice_that_starts_at_fit`, `boxes_and_their_sign_in_are_kept`, `each_box_opens_its_own_and_pairing_again_updates`, `a_kept_box_shows_whether_it_answers`, `a_box_can_be_removed`), `store.rs`, `status.rs`, `safe_area.rs`, `inbox.rs` (a new loop is the one woken; night mode; the activity's colours are the palette's), and CI's self-test rule y. On the Android 13 emulator against a real box: restarts while streaming, a new activity in the same process three times, Back from full screen to the home screen, dark mode, a kept box streaming after the app was stopped, and memory over 3 minutes of streaming and 8 open-and-leave rounds (about 63 MB while streaming, 39 MB back on the list, no growth).

## D163 — Reinstall the running release from GitHub

**Decided (2026-12-20). Selected by: user** (a reinstall from the latest release in the update section) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| What it installs | any release; **the newest release, only when it is the one running** | `may_download`: a reinstall is refused when a newer release is out (update instead) and never fetches an older one | No downgrade path by a side door; an older version stays an upload that asks `update.downgrade` (D142) |
| How | a separate installer; **the update path with a flag** | `POST /api/update/github {reinstall: true}` → helper `reinstall` flag → the same download, signature check, staging, database copy and two-minute rollback | One checked path; a reinstall that fails comes back like a failed update |
| Who and record | any admin; **system.manage with a fresh password**, its own audit action | `update.github.reinstall`, with the risk prompts of an update (a package-managed install asks first) | Reinstalling replaces the program files: the same control as an update, and the trail tells the two apart |

Tests (each failed first): `update_github.rs` `the_running_release_can_be_reinstalled`; `tests/api_settings.rs` `reinstall_the_running_release_from_github` (the flag reaches the helper, the audit action, an auditor refused, elevation required); `tests/js.rs` `the_update_card_offers_an_update_or_a_reinstall` (`ghButtons` in `pure.js`, the button's permission, the confirmation before the request).

## D164 — Code scanning on this machine before a push

**Decided (2026-12-20). Selected by: user** (run CI checks locally where possible, CodeQL included; download approved) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| Where code scanning runs | GitHub only; **here too, before a push** | `scripts/fetch-codeql.sh` installs the CodeQL bundle that the codeql-action commit pinned in `codeql.yml` ships (2.27.7, SHA-256 pinned); `scripts/lib/codeql-local.sh` runs the same default code-scanning suites for Rust, JavaScript and the workflows, without a build | An alert found on GitHub costs a push and a CI run; GitHub Actions minutes are free for this public repository, but each run takes an hour and the cache is near its 10 GB limit |
| Accepted results | dismiss on GitHub only; **a reviewed file in the repository** | `.codeql-accepted`: one rule and file per line under a comment with the reason, the same as the alerts dismissed on GitHub (tests, vendored IronRDP, RTSP Digest, the bounded JSON helper); any other result fails | A dismissal kept on GitHub is invisible to a local run; the file is reviewed in commits like `.gitleaksignore` |
| When | every commit; **every push** (and before a release) | `scripts/check.sh --codeql`; the pre-push hook adds it when the CLI is installed | About 8 minutes; once per push catches what GitHub would |

Tests: CI self-test rule z (the fetch script pins the action commit `codeql.yml` uses; failed with another commit). The first local run with an empty accepted list failed on 12 results, each one an alert already dismissed on GitHub; with the list it passes.


## D165 — The text people read follows ASD-STE100

**Decided (2026-12-21). Selected by: user** (all text in the apps, the admin page and the docs in ASD-STE100 Simplified Technical English, released as 1.1.1; the records stay as written) **and agent** (which rules a program checks).

| Question | Options | Chosen | Why |
|---|---|---|---|
| Which text | everything; **what people read** | The docs, the unreleased part of the CHANGELOG, and the strings of the programs: the admin page, the desktop and Android clients, the server's messages and logs | These are what a user or an operator reads. Code comments are for the developers and keep the house style of check-docs.sh |
| The records | rewrite; **leave as written** | `docs/DECISIONS.md`, `docs/EXTERNAL-AUDIT.md`, `docs/PLAN.md`, `docs/devlog/`, `docs/plans/` and the released CHANGELOG entries are not changed | They say what was decided and when; a rewrite could change what they say | <!-- history -->
| The dictionary | the official word list; **the writing rules** | `scripts/lib/check-ste.sh` checks the rules that a program can check: 25 words for a sentence, 20 for a numbered step, 6 sentences for a paragraph, no semicolons, no contractions, no -ing word at the start of a heading, and a short list of words with an STE word ("start", not "begin"). A person checks the other rules: one word for one meaning, the active voice, the condition before the instruction | The ASD-STE100 dictionary is copyright ASD and is given on request; the writing rules are public. The rules came from the asd-ste100 skill of the Writing Skills plugin |

Tests: `scripts/lib/test-ste.sh` (13 cases in a throwaway repository: clean text passes, each rule is named, records, code blocks, quoted text, SQL, CSS and test files are not checked). The first run of the check on the repository found 2,346 problems (`_temp/failruns-20261219/ste-before-rewrite.txt`).

## D166 — The Android app: native screens in Kotlin and Jetpack Compose over the Rust engine

**Decided (2026-12-21). Selected by: user** (screens in Kotlin with Jetpack Compose, Rust kept for the work behind them; a modern design that fits every phone, tablet and orientation; text fields that work with any keyboard, Gboard first, with Android's own paste and long-press menu and no paste buttons of the app's own; part of 1.1.1) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| The screens | egui in a NativeActivity, with more patches; **Kotlin and Compose (Material 3)** | `android/app`: one `ComponentActivity` (`TapKvmActivity`, the old name, so home screen shortcuts stay), the list, the viewer, Settings and bottom sheets | NativeActivity takes the window's input: Android's text features (the input connection, the selection handles, the Cut/Copy/Paste menu, autofill, the clipboard of the keyboard) did not reach egui, and each one rebuilt by hand broke again. The keyboard closed and opened on each tap of a field. Compose text fields have all of it |
| What stays in Rust | nothing; **the engine** | `android/src`: `engine.rs` (the saved boxes, first contact, sign-in, pairing, the stream, the keys), `live.rs`, `status.rs`, `nearby.rs`, `store.rs`, `pairing.rs`, `scan.rs`, `keys.rs`; `jni_sys.rs` is the only JNI code | The pinned TLS, the tunnel failover, the H.264 decoder and the token sealing are tested Rust shared with the desktop client; a second copy in Kotlin would drift |
| The calls between them | callbacks from Rust threads; **calls from Kotlin, answers in JSON** | The screens poll `boxes`, `nearby` and `stream` (1 s, 250 ms in the viewer); calls that wait for the network run on a background thread | No JNI calls into Kotlin from Rust threads except the Keystore sealer; the Kotlin side is tested on the JVM with a fake engine |
| The picture | to Kotlin as a bitmap; **straight into the surface** | the decoder thread copies each RGBA frame into the `SurfaceView`'s `ANativeWindow` (`window.rs`, the `ndk` crate); Compose sizes the view for the picture size chosen | No copy per frame through the JVM |
| The design | the old look in Compose; **Material 3 with the TapKVM colours** | a collapsing title, a list that becomes a grid on wide windows (cards at least 320 dp wide), an *Add box* button, a menu on each card, pull to refresh, bottom sheets; the viewer uses the whole screen in landscape with its bar over the picture; full screen hides the system bars; Settings in place of the drawer | One layout for every phone, tablet and orientation |
| Secrets in fields | a text field with a mask; **Android's secure field** | `OutlinedSecureTextField` with an eye: the keyboard learns nothing from it and its text cannot be copied out; TalkBack says whether the text shows | Passwords and the internet address |
| The build | javac, d8 and aapt2 by hand; **Gradle** | Gradle 9.9.4 (wrapper pinned by SHA-256), the Android Gradle plugin 9.5.3, Kotlin 2.5.0, Compose BOM 2026.12.00; `android/gradle/verification-metadata.xml` holds the SHA-256 of each file Gradle uses; `build-android.sh` runs it offline after `--setup`; output in `$TAPKVM_CACHE/android-build` (D105); R8 shrinks the app and keeps the JNI names | Compose needs the Kotlin compiler plugin; dependency verification keeps the downloads checked as cargo's lock file does |
| Backups | Android's default; **none** | `allowBackup=false` and data extraction rules that exclude everything | The device tokens are sealed with a key that never leaves the phone; a backup restored elsewhere could not open them anyway |
| The vendored eframe and winit | keep; **drop** | the vendored eframe and winit copies removed: their patches were for the egui Android app only (D162); the desktop client uses the published crates again | Less vendored code to keep up to date |

Tests (each failed first or was checked by breaking the code it guards): Rust `engine_tests.rs` (boxes kept between runs, the token never in the file in the clear, the internet address never given to the screens, edits, removal, one entry for each box, opening needs a sign-in, pairing links, diagnostics without addresses, no samples in the release), `keys.rs`, `window.rs` (rows at the stride, no overflow), `live_tests.rs` (each picture reaches the screen's sink; failed with the call removed); Kotlin JVM `AppModelTest` (13 cases: adding a box, a changed certificate refused, sign-in errors, Back, keys and sticky modifiers, typing, pairing, the theme and the picture size kept; found that a scanned code skipped the engine, and that the list stopped checking boxes after the viewer) and `PictureSizeTest`; Compose screen tests on the emulator `ScreensTest` (the eye, paste from the clipboard, sign-in, the empty list, the theme; the eye test failed with the button broken); `test-ste.sh` (Kotlin strings); CI self-test rule z (the Gradle wrapper is checked before Gradle runs). On the Android 17 emulator with Gboard: the box saved by 1.1.0 was kept, no keyboard hide when moving between fields, Android's Cut/Copy/Paste menu on a long press.

## D167 — Android 17 local network permission, and a safer scanner

**Decided (2026-12-21). Selected by: user** (a phone that could not find or reach boxes while an older phone could; the app asks for each permission when it needs it, and for *Nearby devices* always; the scanner picture was stretched; a check of the whole app against Google's Android skills before 1.1.3) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| Local network on Android 17 | target API 36 again; the picker of `NsdManager`; **ask for `ACCESS_LOCAL_NETWORK`** | The manifest declares `android.permission.ACCESS_LOCAL_NETWORK`. The app asks at the first start and again from the card on the list. A quick "no" (under 300 ms, Android showed no question) opens the settings page of the app | Android 17 blocks traffic to the local network for apps that target it: TCP connections time out, UDP and multicast get EPERM, `.local` names do not resolve. The app connects to boxes on the local network all the time, so a picker does not do it. Android 16 and older give the access without a question |
| Wi-Fi with mobile data as the main network | let the phone choose; **use the Wi-Fi while mobile data is main** | `WifiRoute.kt`: while Wi-Fi is connected and the main network is mobile data, `bindProcessToNetwork(wifi)` (the sockets of the Rust engine and DNS too). Not when a VPN is the main network. `ACCESS_NETWORK_STATE` (a normal permission) | Samsung's *Switch to mobile data* makes mobile data the main network for a weak Wi-Fi or one without internet, on Android 13 to 17 (One UI 5 to 9). The boxes on the Wi-Fi are then out of reach. A VPN that is gone around would leak traffic |
| When the permission is off | silent failures; **say so** | A card on the list (*Nearby devices is off*, *Allow*). An error for a box on the local network (private and link-local addresses, `.local`, `.lan`, `.home.arpa`, names with no dot) gets one sentence that says why. Internet addresses do not | The failure looks like a box that is off. A sentence on every error (a wrong password, the tunnel) would point to the wrong cause |
| The scanner picture | stretch to the place; **keep the shape** | A 4:3 camera size; a transform that undoes the stretch, turns the picture against the screen and covers the place (`Preview.kt`, tested on the JVM); again on a turn of 180° (a display listener) | The 16:9 picture was stretched into a 4:3 place |
| The scanner camera | CameraX; **Camera2 with the gaps closed** | The camera closes in the background and opens again; a camera that opens after Cancel closes at once; each Camera2 call that can fail is caught; codes are read on their own thread | CameraX adds libraries before a release. The fixes are small and each is a known Camera2 rule |
| Panics in the engine | abort; **unwind** | `profile.release-android` (as release, `panic = "unwind"`) for the Android library only. The JNI layer turns a panic into a Java exception; the background runner shows it | With `panic = "abort"`, one panic ended the app. The server and desktop builds keep abort |

Tests (each failed first or was checked by breaking the code it guards): `WifiRouteTest` (Wi-Fi only when mobile data is main, never around a VPN), `LocalNetworkTest` (only API 37 and newer, the quick no, the manifest, the hint only for local addresses, the address list, diagnostics, a search again when allowed), `PreviewFitTest` (portrait, landscape, 180°, front and tablet cameras, the 4:3 size), `AppModelTest` (a failed background task), `ScreensTest` (the card and *Allow*), and a Rust test that the Android build unwinds.

## D168 — The macOS build falls over from macOS 27 to macOS 26

**Decided (2026-12-22). Selected by: user** (when the macOS 27 build fails, build on macOS 26, and release that as 1.1.6) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| A macOS build with no runner | wait and run it again; build on a Mac (D148); **a second runner** | The job `macos-arm64-fallback` runs the steps of `macos-arm64` (one YAML anchor) on `macos-26`. It runs only when the `xcode-27` build did not succeed: no runner (abandoned) or a failure. It is skipped when that build succeeded, and both are skipped with `MACOS_BUILT_LOCALLY=1` | 1.1.4 and 1.1.5 got no `xcode-27` runner in any try over about 11 hours. 1.1.3 got no `macos-26` runner three times. Two labels make a release less likely to wait. macOS 15 stays out (D152) |
| In order or at the same time | both at the same time; **in order** | The fallback needs `macos-arm64` | At the same time, each release takes two macOS runners and makes two disk images. In order, the fallback starts only after GitHub gives up on the first (about 15 minutes) |
| What the release waits for | **the job `macos`, as before** | `macos` needs both builds. `MACOS_BUILD` is `success` when one of them succeeded, else how the fallback ended. The script of `macos` and the release condition do not change. The artifact name has the job name, so the release takes the one disk image that was built | The checks of D148 and D151 stay as they are |

Tests: `scripts/lib/test-ci.sh` check aa): the two labels, the fallback's `needs` and condition, the same steps in both jobs, `macos` waits for both, and the `MACOS_BUILD` expression for seven pairs of outcomes. It failed first (saved in `_temp/failruns-20261221/ci-macos-fallback.txt`).

## D169 — The Android viewer is always landscape

**Decided (2026-12-22). Selected by: user** (the viewer opens in landscape without a turn of the phone, also with the rotation lock on) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| The orientation of the viewer | follow the phone and its lock (`FULL_USER`, as before); landscape that obeys the lock (`USER_LANDSCAPE`); **landscape by the sensor (`SENSOR_LANDSCAPE`)** ; a setting | `SENSOR_LANDSCAPE` while the viewer shows. The box list and Settings follow the phone (`UNSPECIFIED`) | With `FULL_USER` a phone locked upright kept the viewer upright, and the user had to turn off the lock. `SENSOR_LANDSCAPE` is landscape with the lock on, and the sensor still turns the picture when the phone is held the other side up. The picture of a computer is wide, so upright gave no use that a setting must keep |
| The list after the viewer, with the lock on | follow the phone (`UNSPECIFIED`); **the side it had before** | `USER_PORTRAIT` or `USER_LANDSCAPE`, from the side of the screen when the viewer opened. With auto-rotate on, `UNSPECIFIED` | While the viewer shows, Android moves the locked rotation to landscape. With `UNSPECIFIED`, Back left the list in landscape (found on the emulator) |
| Where the choice is | in the screen code; **one function** | `orientationFor(screen)` in `AppModel.kt`, which the activity calls | A JVM test can check it without a phone |

Android 16 and later can ignore a fixed orientation on large screens (600 dp and wider) for apps that target API 36 or later. There the viewer follows the window, as before.

Tests: `OrientationTest`: the viewer asks for `SENSOR_LANDSCAPE`; the other screens for `UNSPECIFIED`, or with the lock on for the side they had before; and no code other than `orientationFor` sets the orientation (no other `requestedOrientation`, no `SCREEN_ORIENTATION_` outside `AppModel.kt`, none in the manifest). The first case failed first, and the last failed on the activity of 1.1.6 (saved in `_temp/failruns-20261222/android-orientation.txt`). On the Android 13 emulator with the lock on, upright: the viewer turned to landscape, and Back turned the list upright again, two times in a row. With auto-rotate on, the same.

## D170 — The desktop client installs its updates by itself

**Decided (2026-12-22). Selected by: user** (all clients update by themselves: a check, then the download, the install and a new start) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| Install without a click | only a notice (as before); **install by itself**; a setting | Install by itself, with the preference "Install updates automatically" (Preferences → Updates), on by default | The person must not have to remember to update. The preference lets an administrator keep a version |
| When to check | at start only; **at start, after connecting, every 24 hours and on Check**; all the time | At start, on the first connection, every 24 hours and on Help → Check for a newer version. One check at a time. GitHub is asked first, then the box if GitHub has nothing newer or does not answer | A client that stays open for days still gets the update |
| Help → Check for a newer version | show the version only; **install and start the new version** | Installs and starts the new version, after it closes the stream | The person asked for it, so the person expects it to happen now |
| An update found in the background while a stream is open | install and restart at once; **install, then a notice with Restart now** | The new version starts only when no stream is open, or when the person selects Restart now | A restart in the middle of a session loses the person's work on the remote computer |
| A program that the box offers | install it by itself as well; **only a notice** | A notice. It installs only after a button in a question that names the box and says that the release signature is not checked | The box gives only its own checksum. With an install by itself, a box that somebody controls runs a program on each PC that connects (found in the second audit, before the release) |
| A .deb, .rpm or Mac copy | run the package manager; **download, check and show the one step left** | The checked file goes to Downloads, with the command or the step to do. A file that is already checked is used again | apt, dnf and the Applications folder need the person's password; the client never asks for it |

The update is the release file named for this platform. It must be in the release's signed checksum list (`SHA256SUMS` for Windows and Linux, `SHA256SUMS-desktop` for the Mac disk image), and the signature must match a key that is built into the client (`deploy/update-keys/`). A file that does not match is deleted and never runs.

Tests in `auto_update.rs`: `checks_come_at_start_after_connecting_and_every_day_never_two_at_once`, `each_check_asks_the_right_places`, `an_update_found_is_installed_by_itself_where_the_client_can`, `the_button_relaunches_a_background_install_never_closes_a_stream`, `the_install_kind_follows_the_package_manager_and_the_folder`, `github_is_asked_first_and_a_box_never_hides_its_release`, `a_program_from_a_box_is_never_installed_by_itself`, `a_box_offer_never_replaces_the_signed_release` and `a_box_program_is_downloaded_only_after_the_click_that_names_the_box`. They failed first (`_temp/failruns-20261222/desktop-auto-update-decisions.txt`). The signature and checksum check is the one the earlier update notice used, with its tests in `github_update.rs`.

## D171 — The Android app installs its updates by itself

**Decided (2026-12-22). Selected by: user** (the same as D170 on Android: a check, then the download and the install) **and agent** (how, and what Android permits).

| Question | Options | Chosen | Why |
|---|---|---|---|
| Where the update comes from | Google Play; F-Droid; **the GitHub release** | The release APK on GitHub (`tapkvm-android-<v>.apk`, or `-dev-` for the dev app) | The app is not in a store. The release already has the APK and a signed checksum list |
| How the APK is checked | Android's signature check only; **the release's signed checksum list, then Android's check** | The engine (Rust) downloads the APK and checks it against `SHA256SUMS-desktop` and its signature with the keys built into the app (`android/build.rs`). Then Android checks that the APK has the same signature as the app | Two checks: a changed file on GitHub or on the way is never given to the installer |
| How it installs | open the APK in a browser; **Android's `PackageInstaller`** | A `PackageInstaller` session. From Android 12, `USER_ACTION_NOT_REQUIRED` with the permission `UPDATE_PACKAGES_WITHOUT_USER_ACTION` | Android lets an app update itself without a question after the first update it installed. The first time, Android asks once ("Install unknown apps", then Update) |
| A new start after the install | start the app again; **a notification** | Android closes the app while it installs. A `MY_PACKAGE_REPLACED` receiver shows "TapKVM <v> is installed. Tap to open TapKVM." | Android does not let an app start itself after its own update |
| When to check | at start; **once a day, and on Check for updates** | When the app comes to the front, at most once in 24 hours, and again after an hour when GitHub gave no answer. With "Install updates automatically" off (Settings → Updates, on by default), the app only tells | The phone does not ask GitHub on each start |
| An update that is ready while the viewer or a form is open | install at once; **wait** | The checked APK waits until no viewer and no form is open, also when the person opens a box during the download | Android closes the app while it installs |
| Android's question while the app is in the background | open it from the receiver; **a notification** | "An update of TapKVM is ready. Tap to install it." | Android does not let an app open a screen from the background |

The receivers are not exported. The installer's answer comes only to this app's own receiver (an explicit intent). Permissions: `REQUEST_INSTALL_PACKAGES`, `UPDATE_PACKAGES_WITHOUT_USER_ACTION` and `POST_NOTIFICATIONS` (asked at the first Check for updates, or when the first automatic update is about to install).

Tests: `android/src/update_tests.rs` (the release, the checksum list and the signature; a release with no APK, an older version or a bad signature gives no update) and `UpdateModelTest` (the button checks, downloads and installs; an error shows only when asked; with the switch off, a check only tells; no install while the viewer or a form is open, also after a download; one automatic check a day; a failed check is tried again; a failure of the engine does not block the next check). Each failed first. On the Android 13 emulator against the real GitHub release (a test build that said it was 1.1.5): the app found 1.1.6, downloaded and checked it, and Android's installer opened. Android then refused the APK because the test build has the test key, and the app showed Android's reason. A new install of the app showed the notification.

## D172 — The root helper: fixes from the audit

**Decided (2026-12-22). Selected by: user** (a full audit, with the fixes in 1.2.0) **and agent** (the options and how each fix works).

| Question | Options | Chosen | Why |
|---|---|---|---|
| The root policy in a restored configuration | take the backup's; **keep this device's `[terminal]`** | This device's `[terminal]` table stays | Only root on this device decides who gets a shell (D113) |
| Update keys and the SSH settings in a backup | restore them; **skip the keys, keep only the known SSH settings** | `etc/tapkvm/update-keys/` is never restored. The SSH drop-in keeps only the three settings that TapKVM writes | A backup must not add a trusted key, or an SSH setting that runs a command as root |
| Files that the server gives to the helper | check the path, then copy; **open once, check the open file, copy from it** | `O_NOFOLLOW`, a regular file with one name, then the copy from the same open file | No time between the check and the use for a link to change |
| The virtual-media image | give the drive the path; **give it `/proc/self/fd/N`** | The image is opened in the media folder with `openat` and `O_NOFOLLOW` | The drive gets the file that was checked |
| Which images the drive can get | each file in the media folder; **only what the service account can supply** | The helper opens the image with the rights of the service account. It has one name, and one of these is true. The account owns the file or its folder, the file is on a mounted disk or share, or root chose the folder | The server owns its data folder and could point the media folder at a folder of the system |
| Where a restore is prepared | `<data_dir>/.restore` (D108); **a folder of root** | `/var/lib/tapkvm-restore`, 0700, for one restore at a time. A backup with two entries for one file is refused | The server owns the data folder and could replace the checked files |
| Root's files in the server's folders | write in place; **a new file that then takes the name** | `netd_admin/safe.rs`: made exclusively, with its owner set while it is open. The work folder of a backup is in `/run/tapkvm` | A link that the server puts there leads root nowhere |
| `cloudflared --version` | as root; **as `tapkvm-tunnel` with no privileges** | `setpriv` with no other groups, no new privileges and no capabilities. An older cloudflared never replaces a newer one | A downloaded program never runs as root |
| A downgrade that the server asks for | trust the server; command line only; **a floor in the helper** | The helper refuses a server request for a version older than 1.2.0, for a package and for *Go back*. Root has no floor (`--allow-downgrade`, `admin update rollback`), and the way back after a failed update has none | The admin page cannot put back a version with these faults |
| Update keys at install | add only; **exactly the keys that the release ships** | The installer, the .deb and the .rpm (`scripts/install/update-keys.sh`) remove a key that the release does not ship. If the release ships no keys, they remove nothing | A retired key stops being trusted |
| The scheduler | one job after another; **one task for each job that is due** | A restart job starts only when no other job, update, backup, Lynis scan or fix runs. A guard frees a job's claim if it panics | A long job does not stop the others, and a restart never cuts a job off |
| The security check | **also DES hashes and `User_Alias` rules** | DES password hashes, sudo rules through `User_Alias` (also nested and in other sudoers files), user lists and joined lines | They gave a passwordless sudo rule or a weak hash that the check did not see |
| The terminal helper | read the groups after the fork; **before the fork** | `getgrouplist` before the fork. The child calls only `setgroups`, `setgid` and `setuid` | After a fork in a program with threads, only async-signal-safe calls are safe |

Tests: `a_restore_keeps_the_device_terminal_policy`, `update_keys_are_never_restored`, `a_restored_sshd_dropin_keeps_only_known_directives`, `a_handed_over_file_is_opened_once_and_has_one_name`, `the_drive_gets_the_checked_file_not_its_name`, `cloudflared_never_runs_as_root`, `an_older_cloudflared_is_never_installed`, `the_tunnel_token_is_sealed`, `staging_signed_packages_and_the_update_status` (the floor), `the_installer_keeps_only_the_shipped_update_keys`, `a_slow_job_does_not_delay_another_due_job`, `des_hashes_are_checked_too`, `nopasswd_through_user_aliases_and_lists` and `groups_are_resolved_before_the_fork`. Each failed first (`_temp/failruns-20261222/server-*.txt`). Not yet tried on a Pi: the `/proc/self/fd` image and `setpriv`.

## D173 — Desktop client: fixes from the audit

**Decided (2026-12-22). Selected by: user** (a full audit, with the fixes in 1.2.0) **and agent** (the options and how each fix works).

| Question | Options | Chosen | Why |
|---|---|---|---|
| A saved box shows another certificate when the client checks it | the first-contact screen; **the certificate warning**; refuse | The red warning (`CertChanged`). After Accept, the sign-in opens | Only the warning can change a pinned certificate (D41), never the first-contact screen |
| The sign-in answer has another certificate | replace the saved one; **keep the saved one**; fail | Keep the saved one, and log a warning | Only the warning changes a pin |
| The settings file cannot be read | start empty and write over it; stop; **move it aside** | It becomes `client.toml.bad-<time>`, the client says so, and it never writes over a file that it cannot read. A save goes to the disk before the rename. The same applies when the client starts with a box name. No automatic restart while the message shows | No box is lost without a word |
| "Sign-in refused" on the unencrypted link | stop; try the plain link again; **connect again with TLS** | The session ends, and the next try uses TLS only. The box repeats a real disconnect once over TLS (D175) | Anyone on the network can send this message on the plain link |
| The tunnel shows another certificate | the same as no answer; **the certificate warning** | `CertificateChanged`, with the certificate that came | The host name is the box's own, so another certificate is a warning, not an outage |
| Passwords and codes typed in | keep them; **clear them** | Cleared on Back, on Reject, on each new check and after a sign-in | They do not stay in memory longer than needed |
| The admin page through the tunnel | open the private address; open it through the forwarder; **say it is not available** | Help → Open the box's admin page is off through the tunnel, with "The admin page opens on the box's own network only." | The private address does not answer, and the tunnel serves only the apps' API (D174) |
| Remove a saved internet address | an empty field; **a Remove button** | Server settings → Remove | An empty field already means "keep" |
| Errors when the forwarder accepts | try again at once; **wait 100 ms** | `ACCEPT_RETRY` | With no file handles left, the loop used all of a CPU core |
| The log | addresses; **no addresses at Info and Warn** | Addresses and host names are at Debug only | Fault reports do not carry them |

Tests: `a_saved_box_with_another_certificate_is_never_trusted_silently`, `signing_in_again_never_changes_a_saved_certificate`, `accepting_a_changed_certificate_before_signing_in_again_goes_to_the_sign_in`, `a_settings_file_that_does_not_read_is_kept_and_said`, `a_settings_file_that_does_not_read_is_moved_aside_never_overwritten`, `a_refusal_on_the_unencrypted_link_is_tried_again_over_tls`, `through_the_tunnel_a_changed_certificate_is_said`, `a_tunnel_to_another_certificate_is_told_apart_from_no_answer`, `typed_secrets_go_on_back_reject_and_a_new_probe`, `the_admin_page_is_not_offered_through_the_tunnel` and `a_saved_internet_address_can_be_removed`. Each failed first (`_temp/failruns-20261222/desktop-*.txt`). The forwarder's wait has no test: a test would need a limit on file handles for the whole process.

## D174 — The tunnel serves only the apps' API

**Decided (2026-12-22). Selected by: user** (a full audit, with the fixes in 1.2.0) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| What the tunnel serves | all of `/api/` (as before); **a fixed list of the apps' routes** | `GET /api/info`, `POST /api/login` (with `device` only), `POST /api/pair`, `GET /api/stream`, `GET /api/client/update` and `GET /api/client/download/{platform}`. All other paths answer 404 | The admin API is for the private network. Before, a sign-in of the admin page worked through the tunnel, with all of the admin API after it |
| Admin page sign-ins and cookies | let them through; **remove the cookie, refuse a sign-in without `device`** | The tunnel removes `Cookie`. A sign-in without `device` gets 403, and it counts for the address's limit | A cookie from the private network, or a new web session, opens nothing |
| The stream through the tunnel | the same tokens as on HTTPS; **app tokens only** | `device` tokens only | The other tokens are for the private network |
| How a handler knows a request came through the tunnel | a header; **a mark that only the tunnel's code sets** | A request extension, and a task-local flag (`tunnel::tunnelled()`) | Anyone can send a header |

Tests in `tests/tunnel.rs`: `the_tunnel_serves_only_the_routes_the_apps_use`, `a_web_sign_in_is_refused_through_the_tunnel` and `a_cookie_from_the_private_network_is_refused_through_the_tunnel`. Each failed first. `a_tunnelled_client_is_never_local` now signs in with `device`.

## D175 — Server, admin page and command line: fixes from the audit

**Decided (2026-12-22). Selected by: user** (a full audit with the fixes in 1.2.0, and security first: user permissions and groups) **and agent** (the options and how each fix works).

| Question | Options | Chosen | Why |
|---|---|---|---|
| A pairing or sign-in code after its account is deleted | AUTOINCREMENT ids; **clear the codes and bind them to the user name** | Deleting or disabling an account, or changing its password, groups, permissions or role, ends its codes. So does a change of the permissions of its group. A code checks the user name again when it is used | SQLite can give the id of a deleted account to a new one. An existing table cannot get AUTOINCREMENT without a rebuild |
| Audit pruning | by time; **the first entries by id** | Only entries from the start of the chain go. A time more than a day ahead does not stop the pruning. An entry with an uncertain time stays until a later entry is old | The chain is in id order. With a clock that was wrong for a time, pruning by time made a false tamper alarm |
| Limits for IPv6 | each address; **each /64** | `auth::limit_key` for failures at the sign-in, the pairing, the console, the terminal, RDP and VNC. An address where the user signed in before counts exactly | A client can use any address of its /64 |
| Guessing through the tunnel | per address only; **also one budget for all tunnel clients** | 100 wrong sign-ins and 30 wrong pairing codes in 10 minutes. Wrong codes through the tunnel do not cancel the codes on the private network. The locks for a user name and for authenticator codes are separate for the tunnel | Cloudflare gives each client its own address. A person can use up the tunnel's budget for 10 minutes, but not the private network's |
| The tokens that open the stream | a deny list; **an allow list for each link** | HTTPS: `device` or `stream`. The tunnel: `device`. The plain link: `plain` | Before, a serial-console token opened the stream |
| Ending another user's viewer | `kvm.manage` only; **also not above that user** | `not_above`, and the audit names the account | A lower role must not end a higher one's session |
| User notes | no limit; **200 characters, audited** | Control characters are removed, and a change writes `user.note` | A change to an account is in the audit trail |
| The last user manager | check, then write; **one transaction** | `Db::keeping_a_manager` (IMMEDIATE), for delete, disable, access, role and groups, on the admin page and the command line. The command line checks the permission, not the role name. A disabled manager does not count and can be deleted | Two requests at the same time cannot remove the last one |
| Audit entries through the tunnel | change the address; **add to the target** | " (through the tunnel)" | The address stays real, and the chain does not change |
| Audit entries after a restore | those with a later time; **those after the last entry that both logs have** | `carry_over_audit` compares the hashes. Before, the start wrote its own entry first, so no later entry came back | The restore promises that no entry is lost |
| A disconnect on the unencrypted link | the client believes it; nothing; **the box repeats it once over TLS** | For 10 seconds, for that app sign-in only (`Hub::remember_kick`) | Anyone on the network can send this message on the unencrypted link, so the client asks again (D173) |
| Apps after a password change | always signed out; never; **a choice** | *Also sign out apps*, for a reset by an admin and for one's own change | A password that leaked can have signed in an app |
| Jobs that change the device | a view permission; **a manage permission** | *Check for package updates* and *Clock sync* need `settings.manage` to run now. Only the read-only checks run with a view permission | The clock changes authenticator codes and audit times |
| Remote access off when the helper fails | off in the settings anyway; **stays on, with an error** | Only a stop that worked turns it off | The admin page showed off while the tunnel ran |
| The command line | — | `admin pair` is for root only and refuses disabled accounts. `admin user passwd` writes `user.enable` when it enables. No input is not a confirmation (`--yes` without a terminal). The control socket checks the caller first and reads at most 64 KiB. New: `admin tunnel status` and `admin tunnel off` | Least privilege, and each change in the audit trail |
| The admin page | — | Buttons that a state hides stay hidden after the permission poll (`visible()`). A 401 without a code shows the sign-in, and a 401 with a code (a wrong password) shows its message. A sign-out stops the polls. `required` on the tunnel fields. `data-perm` on the Home Assistant and virtual-media buttons. The pairing card shows the link as text with *Copy* (D176) | — |

Tests: `a_pairing_code_dies_with_its_user`, `a_pairing_code_is_bound_to_the_user_name`, `disabling_an_account_ends_its_open_codes`, `audit_pruning_keeps_the_chain_whole`, `ipv6_addresses_share_the_limit_of_their_64_network`, `connections_from_outside_are_refused_and_ends_are_audited` (RDP, the /64), `tunnelled_sign_ins_share_one_failure_budget`, `tunnelled_wrong_pairing_codes_do_not_cancel_the_codes_of_the_private_network`, `only_app_and_preview_tokens_open_the_stream`, `kicking_a_viewer_needs_the_same_rank_and_names_whose`, `user_notes_are_capped_and_audited`, `the_last_user_manager_is_kept_in_one_step`, `parallel_changes_leave_a_user_manager` (a guard), `audit_entries_made_through_the_tunnel_say_so`, `a_password_change_can_also_sign_out_apps`, `only_read_only_jobs_run_with_a_view_permission`, `remote_access_stays_on_when_the_helper_cannot_stop_it`, `the_command_line_keeps_a_user_manager_by_permission`, `a_new_password_from_the_command_line_records_the_enable`, `pairing_from_the_command_line_is_for_root_and_enabled_accounts`, `a_firewall_change_is_not_confirmed_by_the_end_of_input`, `the_control_socket_reads_a_limited_request`, `the_command_line_shows_and_turns_off_remote_access`, `state_hidden_controls_stay_hidden_when_permissions_are_marked` and `the_pairing_link_is_shown_escaped_with_a_copy_button`. Each failed first, apart from the last two (written with the new helper) and the guard. The runs are in `_temp/failruns-20261222/server-*.txt`.

## D176 — A box is added over the internet only with its pairing code

**Decided (2026-12-22). Selected by: user** (add a box over the internet through its tunnel, on all clients, with the box's support, and Cloudflare must not be able to add a box itself) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| What adds a box over the internet | its internet name, with the certificate shown to check (as on the own network); **only the pairing code**; both | Only the pairing code: on Android the QR code, on the desktop the pairing link pasted in *Add by address*. The admin page shows the link as text with *Copy* | Through the tunnel, Cloudflare ends the outer TLS and can put any server in the box's place. With the name only, the first certificate would come through Cloudflare, and a person cannot tell a false one from the true one. The pairing code holds the box's certificate fingerprint, from the box's own screen |
| How the app knows the tunnel | the person types it; **the pairing link names it** | The box adds `&tunnel=<hostname>` to the link while its remote access is on (`tunnel::pairing_link`). Only a plain hostname is used | Nothing more to type, and the same QR code works at home and away |
| How the code goes through the tunnel | plain HTTPS to the hostname; **the box's own TLS inside the tunnel's WebSocket, pinned to the fingerprint in the link** | `route::register` with the link's fingerprint, then `route::address`: the own network first, the tunnel when the box does not answer there | Cloudflare sees only encrypted bytes. A server that does not have the box's key cannot finish the handshake, so the code never goes to it |
| A box typed by its internet name | try it; **refuse, and point to the pairing code** | `tapkvm_reach::first_contact`: the name is looked up once, and the connection goes only to its private or VPN addresses. With none, the app refuses before it sends a request | The certificate must not come through Cloudflare |
| A wrong code through the tunnel | the box's limits as for the own network; **the same limits, logged with the real address** | The box counts wrong codes as before and writes the address from `CF-Connecting-IP` in the audit log | Each try is in the log. Wrong codes through the tunnel have their own budget (D175) |

A pairing code is for one device, for 10 minutes, and for one person's account. Cloudflare can stop the tunnel, but it cannot read the code or pair a device.

Tests: Android `pairing_tests.rs` (`a_pairing_link_reads_the_tunnel`, `pairing_goes_through_the_tunnel_when_the_box_is_not_on_this_network`, `the_code_never_goes_through_the_tunnel_to_another_certificate`); `ViewerModelTest` (the hint for an internet name); the server's `tests/tunnel.rs` (`a_pairing_link_names_the_tunnel_while_remote_access_is_on`, `pairing_works_through_the_tunnel_and_is_logged_with_the_real_address`); the desktop client's `pairing::tests`, `a_pairing_link_pairs_through_the_tunnel`, `a_pairing_link_pairs_on_the_own_network_first`, `a_pairing_code_is_never_sent_to_another_certificate`, `a_pairing_link_typed_in_add_by_address_pairs_and_saves_the_tunnel`, `a_pairing_link_never_changes_the_certificate_of_a_saved_box` and `an_internet_address_typed_alone_points_to_the_pairing_link`. Each new behaviour failed first.

## D177 — Android: the viewer's controls come back, and fixes from the audit

**Decided (2026-12-22). Selected by: user** (look for other things lost like the landscape fix, and a full security audit with fixes in 1.2.0) **and agent** (each fix).

The rewrite in Compose (D166) lost some of the viewer's controls. A sweep against 1.1.0 found them, and an audit of the app found the other items.

| Question | Options | Chosen | Why |
|---|---|---|---|
| Full screen | Back only (1.1.6); **a floating bar** | A tap shows a bar with Take/Release control, the keys, Statistics, Exit full screen and More. It hides 4 seconds after the last touch, but not while a sheet is open. A double tap goes in and out of full screen | 1.1.0 had them; in 1.1.6 the only way out was Back, and the person could not release control |
| The Keyboard button | show the bar only; **show the bar and the phone keyboard** | The typing field gets the focus, and the phone keyboard opens | A second tap was necessary (a 1.1.0 fix, lost) |
| The keyboard bar in landscape | two rows; **one row when the room is small** | One row when less than 252 dp is left above the phone keyboard | The picture stays large enough to use |
| Typing without control | drop it; **say so** | "Take control first." | The person knows why nothing happens |
| A pairing link for a box on the list, with another certificate | replace the certificate (1.1.6); **refuse** | Refused before the network: "The certificate in this pairing code is not the one this phone trusts for <box>." | Only the red certificate warning can change a trusted certificate (D41). The test of 1.1.0 for this was lost in the rewrite |
| Add for a box on the list, with another certificate (`https://` or a `/` at the end) | replace it; **refuse** | "<box> is on the list with another certificate. Remove the box first to trust this certificate." | The same as above |
| Input before the box accepts the sign-in | send it; **drop it** | Nothing goes to the box before AuthOk, apart from the sign-in and the answers to its pings | The box ended the stream when input came first |
| The app in the background | keep the stream; **release control and stop the stream** | `onStop` releases control and closes the stream; `onStart` opens it again | Control must not stay with a phone in a pocket |
| The tunnel that the app keeps for a box | what the last question gave; **only what the box answers** | An error or no answer does not change it | Away from home with no network, the app deleted the tunnel, and remote access was lost |
| Recents | a picture of the app; **no picture of the viewer or the sign-in** | `setRecentsScreenshotEnabled(false)` there | The remote screen and the password field do not go into Recents |
| The phone keyboard's dictionary | learn what is typed; **no learning** | `IME_FLAG_NO_PERSONALIZED_LEARNING` on the field that types to the box | Passwords typed to the remote computer do not go into the keyboard's suggestions |
| A pairing link from another app or a web page | the same sheet; **a warning** | "This code comes from another app. Pair only if your box's admin page shows this code now." | A link can come from anyone |
| Wi-Fi with a sign-in page (a hotel) | use it for the boxes; **use mobile data** | The app does not bind to a Wi-Fi that Android marks as a captive portal | The tunnel needs the internet |
| The log | names and addresses; **no identifiers** | The user name, the box's name and its address are not in logcat at Info and Warn level | Other apps with log access, and fault reports, do not get them |
| A pairing link with a very long host | take it; **refuse** | More than 253 characters is refused | A link from anyone must not grow without a limit |
| A failure in the scanner or in a picture | the app stops; **the frame is skipped** | The reader catches each error | A bad picture must not close the app |

Tests: `ViewerModelTest`, `UpdateModelTest`, `TrustRefusedTest`, `WifiRouteTest`, and in the engine `a_pairing_link_never_re_pins_a_box_this_phone_trusts`, `add_never_re_pins_a_saved_box`, `nothing_goes_to_the_box_before_auth_ok`, `the_log_names_no_account`, `the_pairing_log_names_no_box`, `the_log_names_no_address` and `a_pairing_link_with_a_too_long_host_is_refused`. Each failed first, apart from the taps and pull to refresh, which are guards for behaviour that still worked. On the Android 13 emulator: a double tap, the bar, its timer and Exit full screen; the Keyboard button opened the phone keyboard with the no-learning flag (`imeOptions=0x3000004`); Home stopped the stream, and the app opened it again.

## D178 — Fixes from a review of each feature

**Decided (2026-12-22). Selected by: user** (go through each feature of the server, the admin page and the clients, also for small boards, and build only what makes sense) **and agent** (which items, and each fix).

Four readers went through the features, and a second reader tried to refute each item. An item was built only with a real situation in which it harms somebody, and with a small fix. No setting and no feature was added for its own sake.

| Question | Options | Chosen | Why |
|---|---|---|---|
| The Wi-Fi status on an idle box | ask NetworkManager each 5 s, as before; ask less often; **keep the slow part for 30 s** | `Netd::status` keeps the signal, the address and the saved networks until an event or 30 s. The mode and the errors stay live | Five `nmcli` starts in 5 s, day and night, for data that almost nobody reads. Now about one third |
| A viewer that falls behind | count messages; **the age of the picture** | Over 0.75 s is late, over 3 s goes to the next fresh keyframe | Without sound, the same number of messages is 8 s of video |
| What counts as activity of an admin-page session | requests only; **also input to the source, the terminal and the console** | Watching, output and polls (also of the bell) do not count. The maximum time stays | The idle sign-out stopped people in the middle of their work, or the bell kept an unused session open |
| An action when the browser goes away | stops with the connection; **ends in its own task** | `finish_actions` in `api/mod.rs`, with the tunnel mark kept. An upload still stops | The action ran, but the audit trail had no entry |
| A failed scheduled backup | the next period; **try again** | After 10 minutes, then about every 70 minutes, with one alert for each failure reason | A box could be without a backup for a week |
| Recording to memory | 200 MB free; **20 MB** | For the memory folder only | On a board with 512 MB or 1 GB, the recording stopped at once |
| Drivers while the source is off | reload each 5 minutes; **once for each loss** | A reload that works is no alert | A source that is off is no fault |
| A dead connection on Android | wait for the system; **20 s, as the desktop** | Also while the app sends. The desktop client got the same limit for a send | A frozen picture said "Connected" |
| The screen of the phone | the system's time; **on while a stream is open** | `keepScreenOn` on the picture | The lock stopped the stream while a person watched |
| Own sign-in security for limited roles | needs the permission to see settings; **each account** | *Settings → Security* shows the own authenticator and sessions. The other cards need the permission | A rule can require an authenticator, and the account had no place to set it up |
| Size of the admin page | plain; **gzip** | Pages, scripts and styles, compressed once | About a quarter of the data on the same radio as the video |

Not built: a box that gets another address is still a new box in the clients (a match needs its own design). Remote Desktop and VNC viewers do not count for automatic quality. A search in a full log can still hold up the video for a moment. On Windows, Shift+Insert and the like still send V, X and C.

The other fixes are in the CHANGELOG. Tests: each fix has a test that failed first, apart from the two that only make work faster and from places that only a real device shows. The runs are in `_temp/failruns-20261222/improve-*.txt`. Not measured on a Pi: the processor time of the idle box.

## D179 — The server and the clients get their own releases

**Decided (2026-12-23). Selected by: user** (separate versions, one repository) **and agent** (the lookup and the order).

| Question | Options | Chosen | Why |
|---|---|---|---|
| Repositories | two; **one** | `jahkd/TapKVM` for both | They share the protocol and the signature checks, and one commit can change and test both sides |
| Parts | server, desktop and Android each; **server and client** | The desktop client and the Android app have one version | They change together, and two release lines are less work than three |
| Tags | one tag for all; **a tag for each part** | `server-vX.Y.Z` and `client-vX.Y.Z` after the last joint tag `v1.3.0` | A server fix does not wait for the macOS or Android build |
| How a program finds its release | GitHub's "Latest"; a list of all releases; **the tags of its part, then that release** | `git/matching-refs/tags/<part>-v`, the 5 highest versions, then `releases/tags/<tag>`. A tag with no published release is passed over | A list of 100 releases is about 7.7 MB, too much for a Pi Zero W. The tags are less than 1 kB, one release is 77 kB |
| Programs from before 1.3.0 | a second update server; **"Latest" stays on v1.3.0** | They look only at "Latest". Thus they update to 1.3.0 first, and then find the releases of their part | No installed copy is left behind |
| A fault in the new lookup | nothing; **"Latest" is asked too** | When the part has nothing newer, or its lookup fails, a newer joint release counts | One more joint release can reach every copy |
| The client that a box offers | the version of the box; **the newest client release** | Looked up at most each 6 hours, when a client asks | After the split, no client has the version number of the box |

A program never takes a release of the other part. The signature checks did not change. Tests: `release_lookup_tests.rs`, and `tests/e2e/split-updates.sh` with a stand-in for GitHub: the published 1.2.0 server is offered 1.3.0, and this server and its box find the newest release of each part. Not tested against real split releases: there are none yet.

## D180 — The admin page follows the width of its cards

**Decided (2026-12-23). Selected by: user** (all pages must work on phones and tablets, the bell at the far right, the desktop stays as it is) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| What the layout follows | the width of the window; **the width of the card** | Container queries on `.card` and `dialog` | Beside the sidebar, a card on a tablet is 300 px narrower than the window. The table of users was cut off there |
| Tables with many columns or buttons | scroll sideways; **a list of small cards** | `tbl-mid` and `tbl-wide` do this below 38 rem and 54 rem. `tbl-small` stays a table except on a phone | Every button is in view |
| Buttons | 26 px; **32 px, and 40 px or more on a touch screen** | In line, and sharing the row on a phone | A finger needs the room |
| The account buttons | in the top bar from 640 px; **from 1024 px** | Below that they are in the menu | The title of the page was cut off |

Compared with 1.2.0 at 1440 px on 19 pages: the same columns and the same rows of fields. Test: `the_width_classes_of_the_page_exist_and_follow_the_card`.

## D181 — GitHub builds production only

**Decided (2026-12-23). Selected by: user.** Development builds of the server, the clients and the Android app are for local tests. CI has no job for them, and no release has them. The check that a build is complete moved from the development job to the production job. Test: `scripts/lib/test-ci.sh` (e).

## D182 — The look of the desktop client

**Decided (2026-12-23). Selected by: user** (modernize the clients, not Android) **and agent** (how).

`gui/look.rs` has the look: the colours of the Android app, cards, one main button for each screen or dialog, and a page of at most 880 points in the middle of a large window. The labels, the menus and the shortcuts did not change. The client brings its symbol fonts along (egui 0.38 took them from the computer, and Windows has other ones). Tests: the contrast of each text in both themes, a page in windows of 420 to 3840 points, and `every_symbol_in_the_texts_has_a_glyph`.

## D183 — Android on more screens, and boxes already saved

**Decided (2026-12-23). Selected by: user** (stretch by default, small phones and tablets, the scanner, no saved boxes in the list of the network) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| The same box in the list of the network | the same address; **the same certificate** | The fingerprint that the box announces, in one function for all clients | A box has a name, a Wi-Fi address and a cable address |
| A saved address of this network that the box no longer has | hide the box; **show it** | It can be added again, unless it has an internet address. An address of another network (a VPN, a cable) changes nothing | The saved entry cannot reach it (the router gave the box another address). A box announces only its addresses of the network it is asked on |
| When the scanner opens the camera | when the sheet opens; **when the app is in front** | One opening for each scan, then up to five more tries in 6 seconds | Android repeats its start events to a new observer, so the camera opened two times at once |
| Screen sizes | by hand; **a test** | `ScreenSizesTest`: five screens at nine sizes, from 320 dp with large text to 1280 dp | A button that is cut off or covered fails the test |

The announced fingerprint only hides a box in a list. Nothing is trusted because of it: the certificate is still checked on each connection.

## D184 — GitHub builds a release once

**Decided (2026-12-23). Selected by: user** (the checks of CI on the computer first, no second build on GitHub) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| What starts CI | each push to `main` and each tag; **a tag, a pull request, or a person** | `ci.yml` has no branch trigger. `gh workflow run ci` starts it by hand | The push of a release commit and its tag built the same commit two times, about 90 minutes each |
| What guards `main` | CI after the push; **the full gate before the push** | `scripts/check.sh --codeql` in the pre-push hook. CodeQL and the secret scan still run on GitHub | The gate has the same checks, and it stops the push |
| The checks that only CI had | find a fault on GitHub; **run them before the tag** | The list is in docs/RELEASING.md, "Before you tag" | A tag that fails costs a full build |

Test: `scripts/lib/test-ci.sh` (e2).

## D185 — The admin page over the internet, from the apps

**Decided (2026-12-23). Selected by: user** (a switch for the whole box, the page in the Android app, a one-time link, the check of Elevate when away, all functions) **and agent** (how). It changes D174: the tunnel serves the admin page to this one kind of session.

| Question | Options | Chosen | Why |
|---|---|---|---|
| How the page gets out | the page on the Cloudflare address; **the encrypted channel of the apps** | A proxy on 127.0.0.1 in the app, with the certificate of the box pinned | Cloudflare could read a page on its own address, with the password in it |
| Who may open it | each web sign-in; **an app where an administrator is signed in** | `POST /api/admin-page/open` with the sign-in of the app | A leaked password alone opens nothing from the internet: a signed-in app is necessary too |
| The check when away | none; an authenticator only; **the check of Elevate** | The authenticator code, or the password of an account without an authenticator | One rule for both. `auth.require_totp` makes the authenticator necessary |
| What the browser holds | the session of the box; **a cookie for the local port** | The session of the box stays in the proxy | Another program on the device cannot take it |
| When it ends | with its own time limit; **with the app too** | The switch, a removed device, a sign-out of the app, a new password and the idle limit all end it | An administrator can stop a lost phone from one place |

A page that was opened at home does not work through the tunnel: it was opened without the check. The switch is off by default. Tests: `tests/tunnel.rs` (D185), `page_tests.rs`.

## D186 — Remote Desktop and VNC are removed

**Decided (2026-12-23). Selected by: user** (remove both) **and agent** (how). It ends D65, D127, D128 and D129, and the parts of D137 and D142 about them.

| Question | Options | Chosen | Why |
|---|---|---|---|
| How to remove them | off in the build, with the code kept; **delete the code** | The servers, their tests, two fuzz targets and the four patched IronRDP crates are gone | Code that nobody uses still needs updates and security work |
| What an older box stored | ignore it; **delete it at the first start** | The four settings and the two permissions are deleted from the database, also from groups | An older version that starts again must not open the ports |
| The group for them | delete it; **keep it with a new name** | *Remote desktop user* is *App operator* (group 8): watch and control in the apps | A deleted group takes the rights in the apps away from its members |
| An exported settings file | an error; **skip the old settings and name them** | `config_schema::RETIRED` | A file from 1.2.0 must still import |

RTSP stays: Home Assistant and video players use it. Tests: `what_remote_desktop_and_vnc_stored_is_removed`, `an_older_export_imports_without_the_retired_settings`.

## D187 — Remote access in the Security checks, and one TLS setup

**Decided (2026-12-23). Selected by: user** (the scanner must know the new functions) **and agent** (how).

| Question | Options | Chosen | Why |
|---|---|---|---|
| What the Security checks say about remote access | nothing; a warning while it is on; **a failure only without authenticators** | *Remote access needs an authenticator*, with a *Fix* that turns off the admin page over the internet | A warning that never goes away is ignored. A password alone from the internet is the real risk |
| The `ring` library, which rustls 0.23.48 marks as deprecated | aws-lc-rs; the old rustls; **ring** | ring, in one place (`tapkvm-reach`, `tls.rs`) | aws-lc-rs needs cmake for each target, and its ARMv6 support is weak. The new rustls has fixes. ring has no post-quantum key exchange: look at this again when it has one |
| The key exchange | the new default of rustls (P-384 first); **X25519 first** | X25519, then P-256. The box does not offer P-384 | On an emulated ARMv6, P-384 takes 7.3 ms and X25519 0.5 ms. All browsers and apps have X25519 |

Tests: `compliance.rs` (`the_admin_page_over_the_internet_needs_authenticators`), `tls_server.rs` (`the_key_exchange_is_the_fast_one`).

## D188 — Root's commands: the lock of the admin page, the sign-in link, and who did it

**Decided (2026-12-23). Selected by: user** (a switch on the box for the page only, commands for root only, the sign-in link in production, complete evidence) **and agent** (how). It extends D50 and D185.

| Question | Options | Chosen | Why |
|---|---|---|---|
| How root closes the admin page over the internet | the same setting; `tunnel off`; **a lock file of root** | `/etc/tapkvm/admin-page.lock`, with `admin tunnel page-off` and `page-on` | A stolen administrator sign-in can change a setting, but not this file. `tunnel off` also stops the apps |
| If the server does not see the lock file | say "locked"; **an error, with the page off** | `Ctl::Page` asks the server | Containers can have different `/etc/tapkvm` folders |
| If the server does not run | an error; **write the lock first** | The file is written before the server is told | The lock must work when the server does not answer |
| Which commands need root | a list of those that do; **a list of those that do not** | Only commands that read are on the list | A new command is safe before somebody thinks about it |
| The one-time sign-in link (D50) | development builds only; **each build** | `admin login-code`, root only, one use, 10 minutes, audited | Root on the box can already set a new password. The link changes no password |
| Who did it | `cli(root)`; **with the person** | `cli(root, jk)`, from `SUDO_USER` | Evidence must name a person. A person with full root rights can change that value, so SSH keys and sudo rights are the real control |
| Custom groups when a restore keeps the accounts | by number; **carry the groups too** | The groups of this box come with its accounts | A number can be another group in the backup |
| The page over the internet after a restore | as in the backup; **closed, unless it was open** | `after_restore`. It is also closed if the replaced database cannot be read | An old backup must not open the box |
| The key of the authenticators when a restore keeps the accounts | from the backup; **of this box** | `secrets.key` is installed only with the accounts of the backup | The secrets of the accounts are encrypted with it |
| Files that root saves while the server is stopped | of root; **of the owner of the folder** | A new file, never through a link | The server must read them, and the folder belongs to an account with fewer rights |

A root terminal on the admin page can remove the lock file. To close that way too, turn the web terminal off or allow only accounts without sudo.

Tests: `tests/tunnel.rs`, `tests/admin_cli.rs`, `every_command_that_changes_the_box_is_roots_and_audited`, `accounts_kept_in_a_restore_keep_their_own_groups`, `a_restore_never_opens_the_admin_page_to_the_internet`.

## D189 — Security checks after a scan of a real box, and the start of the video

**Decided (2026-12-23). Selected by: user** (use the Lynis suggestions that make sense, correct the restarts) **and agent** (which, and how). It changes parts of D53 and D102.

| Question | Options | Chosen | Why |
|---|---|---|---|
| The nightly scan of the Lynis package | keep it; **turn it off beside the official copy** | `lynis.timer` off after an install or update of the official copy | It used 8 minutes of processor time each day on a Pi Zero W, and replaced the newer report |
| KRNL-5830, restart necessary | show it; **handled while the newest kernel runs** | The version numbers of the installed kernels are compared | A Raspberry Pi has one version for each kind of processor. Lynis takes another kind for a newer version |
| More kernel settings | none; all of KRNL-6000; **three** | `dev.tty.ldisc_autoload`, `kernel.sysrq`, `net.ipv4.conf.default.log_martians` | A strict `rp_filter` can stop the hotspot and a VPN. `modules_disabled` stops USB devices |
| Left out | | Another SSH port, `MaxSessions` 2, password ageing, separate partitions, no USB storage, a malware scanner, file integrity tools, process accounting | Little protection on this kind of box, or they stop functions of TapKVM, or they are too slow for a small board |
| *Fix* for sudo without a password | remove the rule; **the same rule with a password** | The old line stays as a comment | It can be the only rule of the account |
| *Fix* for the password of root over SSH, and *Root login: no* | always; **only with another way in** | A key of root (not for *no*), or an account that can sign in and use sudo for all commands | *Fix* must not lock the owner out |
| The picture mode changes when the video starts | a failure and a restart; **wait, then start again without a failure** | Three equal readings in 5 seconds at most. After that, 3 new starts at most | The source changes its mode after it reads the new EDID |

Tests: `netd_lynis.rs`, `netd_hardening.rs`, `netd_compliance.rs`, `the_mode_that_stays_is_used`, `a_mode_change_at_the_start_is_no_failure`.

## D190 — How the separate releases are made

**Decided (2026-12-23). Selected by: user** (separate releases, D179) **and agent** (how). It replaces the one version and the one tag of D90.

| Question | Options | Chosen | Why |
|---|---|---|---|
| Where a version is set | a file for each part; **the `Cargo.toml` of the program** | `scripts/lib/version.sh` reads it for all scripts | Cargo puts it in the program, so no second copy can be different |
| The shared crates | a version for each; **1.3.0 for good** | No file name and no program shows it | A new number would have no reader |
| The keyboard-bridge firmware | its own release; **with the server** | The version of the server | The server talks to it, and it has no release files |
| Changelogs | one with two parts; **one for each part** | `CHANGELOG.md` ends with 1.3.0 | The notes of a release are one section of one file |
| The download for the Raspberry Pi 3B and up (D130) | in both releases; **removed** | The same files are in the two releases | It held the server and the client together |
| CI on a server tag | all jobs; **without the client jobs** | Windows, macOS, Android and the older systems do not run | A server release does not wait for a macOS runner |
| CI on a client tag | without the server; **all jobs** | The server is built and tested too | The tests of the clients use it, and the client changes with shared code |
| "Latest" | set it by hand; **never set, and checked** | `make_latest: false`, `--latest=false`, then `publish` reads it back | GitHub marks a new release "Latest" by itself. Programs from before 1.3.0 would then find a release with no file for them |
| Pre-release marks | a "-" in the tag; **a "-" in the version** | A step in each release job, and the workflow test runs it | Each tag has a "-" now, and no program takes a pre-release |
| Does an old program work with a new one | the protocol number only; **a test with the last release** | `scripts/test-compat.sh`, in each run of `scripts/check.sh` | The two sides now have different versions in normal use |

Tests: `scripts/lib/test-version.sh`, `scripts/lib/test-release.sh` (c, d, g–j), `scripts/lib/test-ci.sh` (o, q, bb), `scripts/test-compat.sh`. The compatibility test fails if one side has another protocol number. All Rust tests also passed with server 1.3.1 and clients 1.4.0.

## D191 — The tunnel closes silent connections, and one address cannot take each place

**Decided (2026-12-25). Selected by: user** (correct the fault) **and agent** (how).

The tunnel has 32 places (D159). After the TLS handshake, nothing closed a connection that sent no request. Thus 32 silent connections blocked remote access, and no sign-in was necessary.

| Question | Options | Chosen | Why |
|---|---|---|---|
| A silent connection | a timer in hyper only; **a timer, and HTTP/1.1 only** | 30 seconds for each request head | With HTTP/2 as a choice, hyper waits for the version with no limit. The apps use HTTP/1.1 only |
| The value | 10 seconds; **30 seconds** | 30 seconds | The admin page uses an idle connection again for 15 seconds |
| A slow body | no limit; for all requests; **for the requests of the apps** | 15 seconds and 64 KiB | These routes answer before a sign-in. An upload on the admin page needs a sign-in and can be slow |
| Places for one address | 8; **16**; no limit | 16 | One app opens 16 connections at most. Two apps at one address use fewer in normal use |
| IPv6 | the address; **the /64 network** | The same key as for the sign-in limits (D175) | A client can change its address in its network |
| An open stream | no place (before); **one place** | The connection itself holds the place | Before, a stream gave its place back when it started, so the limit did not count it |

**What stays possible:** a person with many addresses can still use all places with new connections. Only a rule at Cloudflare can stop that (rate limit or WAF for the hostname).

Tests: `silent_connections_do_not_lock_the_apps_out`, `a_slow_request_body_does_not_keep_a_place`, `one_address_cannot_take_every_place`, `an_open_stream_keeps_its_place_and_is_not_cut`, `the_limits_leave_room_for_the_apps`.

---

## D192 — A box with a new address: the apps find it by its certificate

**Decided (2026-12-25). Selected by: user** (the feature) **and agent** (how).

The router can give the box another address. The apps saved only the address, so the box was then offline for them. They already have the certificate of the box, and its mDNS record has the same fingerprint.

| Question | Options | Chosen | Why |
|---|---|---|---|
| How an app finds the box | scan the network; ask a server on the internet; **mDNS with the fingerprint** | The search starts only when the saved address does not answer | No new service, and no traffic while the box is at its address |
| Is it the box? | believe the record; **the pinned TLS handshake** | The token goes out only after it | Any device can send the record, but only the box has the key |
| Where a claim can lead | everywhere; **private addresses, 64 at most, not to the computer of the app itself** | 8 at the same time | A false record must not send the app to the internet or to a local program, or hide the box |
| A box that is off | search at each try; **a pause of 5 to 40 seconds** | The pause doubles | A search each second loads the network and the battery |
| VPN and other networks | nothing; **the box tells its addresses** | The message `addresses`, 8 at most | mDNS does not go through a VPN or a router |
| Who gets the addresses | each caller; **only a signed-in app on TLS** | Not `/api/info`, not the browser preview, not the unencrypted link | They show how the private network is built |
| The unencrypted video (D62) | at each address; **only where the person saved the box, or where the box says it is** | Else TLS | A relay can pass the pinned handshake on, and would then see the video |
| When the app saves the address | at once; **when no dialog is open** | The name, sign-in, tunnel and settings stay | An open dialog belongs to the old address |
| A public address or a name that works | replace it; **keep it** | The app only connects to the found address | The person typed it for use from other places |
| The server after a change | wait for a time-out; **connect again at once** | MQTT, audit forwarding and syslog | The old connection is dead, but TCP can need 15 minutes to see it |
| Outgoing alert | always; **a switch, off** | The bell and the audit entry are always there | Some routers change addresses each day |

**What stays possible:** a person with a sign-in can read the private addresses of the box. A device on the network can send false records, which costs an app some connection tries.

Tests: `route_tests.rs`, `a_stream_finds_the_box_at_its_new_address`, `a_running_stream_uses_the_addresses_the_box_just_said`, `a_box_found_at_a_new_address_is_saved_there` and `addrwatch.rs`.

---

## D193 — The card in another board, and a new hostname

**Decided (2026-12-25). Selected by: user** (the feature) **and agent** (how).

A card can move to another board of the same family. The certificate, the accounts and the settings are on the card, so it is still the same box for the apps. But some settings belong to the old board.

| Question | Options | Chosen | Why |
|---|---|---|---|
| The USB setting in `config.txt` | for each board; **below the filter of its model** | `[pi0]` or `[pi4]`, then `[all]` | On a Raspberry Pi 3B, the same line turns off the Ethernet adapter |
| How the server sees another board | the serial number; **the model without its revision** | Compared at each start | The same model has the same pins |
| Power pins on another board | use them; delete them; **pause them until an administrator confirms** | No pin is driven or read. Wake-on-LAN still works | The same pin can do something else there. The numbers stay as a start for the check |
| Who confirms | the operator; **a person who can change the pins** | `security.manage` with the password or code, or root on the command line | It is the same decision as the choice of a pin |
| An older `config.txt` in another board | delete the line; **report it** | The installer says what the line does there | The owner can have added the same line for this board |
| Back in the first board | confirm again; **nothing to do** | The pins have the name of their board | They are correct there |
| Pins from a backup without a board name | use them; **pause them** | One confirmation | The backup can come from another board |
| A board fixed in `config.toml` | change it; **say it in the alert** | The administrator changes it | Someone selected it on purpose |
| A new hostname | after a restart; **in 10 seconds** | mDNS, links and Home Assistant get it | `hostnamectl` does not restart the server |
| The certificate after a new hostname | a new one; **the same one** | The name in it can be old | The apps know the box by it. A new one gives a warning in each app |
| A box that an app saved by name | keep the name; **save the address when the name is gone** | Only when the name does not resolve | A name that works can be right for other places |

**What stays possible:** the server sees another board at its start, not another wiring on the same model. A board of another family does not start from the card: install it again and restore a backup.

Tests: `power_pins_wait_for_a_confirmation_on_another_board`, `boxid.rs`, `bootcfg_tests.rs` and `a_name_that_is_gone_is_replaced_by_the_address`.

---

## D194 — No ARMv6: the Raspberry Pi Zero, Zero W and Pi 1 are not supported

**Decided (2026-12-25). Selected by: user** (no server and no client for ARMv6) **and agent** (how).

This changes D134 and D144. A player for these boards was built for 1.4.0 and removed before a release. 32-bit systems stay supported on ARMv7 and newer: Pi 2, 3, 4 and Zero 2 W.

| Question | Options | Chosen | Why |
|---|---|---|---|
| The boards | server only; **neither server nor client** | Zero, Zero W and Pi 1 end with 1.3.2 | One slow core for capture, encryption and the admin page. The test board also has a hardware fault |
| The 32-bit `.deb` of the server | the ARMv6 build for all; **the ARMv7 build** | `armv7-unknown-linux-musleabihf` | It runs on each 32-bit board that stays |
| An ARMv6 board | let the program crash; **refuse with a reason** | The `.deb`, the `.rpm`, the installer and `deploy-client.sh` refuse it | An installed older version stays and works. ARMv7 code stops there with "Illegal instruction" |
| A 32-bit Pi 2, 3, 4 or Zero 2 W with the old `.deb` | an ARMv6 update package for one more release; **one install by hand** | The person installs the new `.deb` one time | Version 1.3.2 and older do not take an ARMv7 package on an ARMv6 build. Updates work again after that |
| The cipher of a client | AES first; **ChaCha20 first on a processor without AES** | All clients do this | AES in software costs the most processor time on a 32-bit board or a Pi 3 |

Tests: `packaging/deb/test-install.sh` and `packaging/deb/test-client.sh` (the refusal), `scripts/lib/test-dist.sh` and `scripts/lib/test-ci.sh` (nothing is built for ARMv6), `without_aes_hardware_a_client_asks_for_chacha20_first`.

---

## D195 — The serial pins for a keyboard and mouse adapter

**Decided (2026-12-25). Selected by: user** (a Raspberry Pi 3B+ with an Arduino Micro) **and agent** (how).

A Raspberry Pi 3 has no USB port that can act as a keyboard. An adapter on the serial pins does that work (D72). The person had to change the boot settings by hand.

| Question | Options | Chosen | Why |
|---|---|---|---|
| When | always; when an adapter is found; **only with `--serial-adapter`** | The choice is kept for updates (D134) | It turns off Bluetooth and the serial console, and some people use these |
| Which UART | the small one; **the full one, with `disable-bt`** | `enable_uart=1` and `dtoverlay=disable-bt` | With the small one, `enable_uart=1` holds the video core at a low clock, and the encoder is in that core |
| The console | leave it; **remove it from `cmdline.txt`** | A copy of the file stays | The console sends text to the adapter |
| Where the lines come from | the installer script; **the board profile** (`serial.boot`) | Other boards can get their own lines | The script stays free of board names |
| `--no-serial-adapter` | remove the lines; **do not add them again** | The person deletes them | The owner can have written the same lines |

Tests: `the_serial_port_goes_to_the_adapter_only_when_asked`, `the_console_leaves_the_serial_port` and `test-install-env.sh`.

---

## D196 — The tunnel program reaches Cloudflare's tunnel servers and nothing else

**Decided (2026-12-26). Selected by: user** (Cloudflare must not reach SSH or anything else on the box) **and agent** (how).

This changes one row of D159. Its rule was a list of private networks to refuse. A public address of the box was not on that list, thus each port of the box was in reach there. The same was true for the rest of the internet.

| Question | Options | Chosen | Why |
|---|---|---|---|
| The rule | add the box's own addresses to the list; nftables; **refuse all, allow Cloudflare's tunnel servers** | `IPAddressDeny=any` and `IPAddressAllow=` in the unit | The addresses of a box change. The list of Cloudflare is short and the same for each box |
| How wide | each address; **the /24 and /48 networks of the published addresses** | Global, US and FedRAMP regions, and the three resolvers | Cloudflare can add a server in its network, and remote access still works |
| Other sockets on the box | trust their file rights; **an empty `/run` for the unit** | `TemporaryFileSystem=/run:ro`, then the tunnel socket | A route can also name a Unix socket |
| Diagnosis from the dashboard | leave it on; **off** | `--management-diagnostics=false` | TapKVM does not use it |
| Boxes with remote access on | at the next *Turn on*; **with the update** | The installer, the `.deb` and the `.rpm` write the unit again | The rule is a security fix |

What stays: if Cloudflare moves its tunnel servers to other networks, remote access stops until an update of TapKVM. The private network is not affected. The rule needs a kernel with cgroup BPF, as before.

Tests: `the_tunnel_reaches_cloudflare_and_nothing_else`, `scripts/test-tunnel-unit.sh` (each address, the sockets, and the real cloudflared as far as the answer of Cloudflare, with http2 and quic) and the package tests.

---

## D197 — System updates and restarts

**Decided (2026-12-26). Selected by: user** (the behaviour) **and agent** (how).

TapKVM showed the available updates but did not install them. The automatic updates of the system install only a part. The first table is about the root helper: how a run works, and when a restart is needed.

| Question | Options | Chosen | Why |
|---|---|---|---|
| Where a run works | a child of the root helper; **a systemd unit of its own** | `systemd-run --unit=tapkvm-system-updates`, as an update of TapKVM (D89) | A restart of the helper must not end an installation. The fixed name permits only one run |
| Priority | normal; **low** | `Nice=15`, idle disk class, `CPUWeight=20` | The video comes first on a small board |
| A step that takes too long | stop it; **report it and wait** | Limits of 15 minutes (lock), 30 minutes (lists) and 3 hours (install). No `RuntimeMaxSec`. `KillMode=process` | A package manager that is stopped in its work leaves a broken system |
| The records | the database of the server; **files of root on the disk** | `/var/lib/tapkvm-updates/records/`, written before each step | The database is in RAM. After a power cut, the file shows the step |
| Interrupted run | repair by hand; **the next run repairs** | apt: `dpkg --configure -a`, new lists, `apt-get -f install`. dnf: the upgrade, then `dnf remove --duplicates` | dpkg alone fails if a dependency was not unpacked. Old lists name files that the mirror no longer has. Before the upgrade, dnf can remove the programs that need the old version |
| Restart by a person during a run | wait without a limit; **wait 30 minutes at most** | `TimeoutStopSec=30min`. The question says it | A package script that hangs must not stop the restart for good. `reboot.target` of systemd has the same limit |
| TapKVM's own packages | update them too; hold them for good; **leave them out of this run** | An apt pin in a file for this run, `--exclude`, `--ignore` | Only a signed update has *Go back*. A hold can stay behind after a crash. A pin also wins over a pin of the administrator |
| Packages that nothing needs | keep them; remove them; **simulate, then remove** | No removal if the list has a package from `distros/*/packages` | Such a package can be there as a dependency only, and TapKVM needs it |
| A new release of the distribution | follow the sources; **refuse** | The code name in the package lists is compared with `/etc/os-release` | A source with the name `stable` changes the release on its own |
| Lock of the lists | the timeout of apt; **an own wait** | The helper looks at the locks and tries again | apt uses its timeout only for the lock of dpkg |
| Old lock file of pacman | delete it; **leave it** | The refusal names the file | TapKVM cannot know that no pacman runs |
| Who uses the package manager | each for itself; **one at a time** | One claim in the helper for runs, fixes, the package check and updates of TapKVM | Two of them together fail or wait for each other |
| Restart during a run | allow it; refuse it; **ask** | Accepted risk `reboot.updates`. The automatic Wi-Fi restart waits | A person can have a reason. A program does not |
| Is a restart needed | the highest kernel version; **the family of the kernel that runs** | One rule in `kernels.rs` for needrestart, the marker of Debian and the Lynis check | Raspberry Pi OS installs `-rpi-v6`, `-v7`, `-v8` and `-2712` together. A board can start only one of them |
| Security updates | a second job; **show the job of the system** | The helper reads the settings that apply and says what they install | On Debian, unattended-upgrades also installs updates that are not security updates |

The server decides when a run starts, and what comes after it:

| Question | Options | Chosen | Why |
|---|---|---|---|
| Default | on; **off** | *All other system updates* is off | An update of the whole system can change more than TapKVM |
| When | the timer of the other jobs; **a window on one day of the month** | First Sunday, 03:00 to 05:00 local time | The owner knows when nobody needs the picture |
| Local time | the C library; **an own reader of the zone file** | `localtime.rs` reads `/etc/localtime` again when it is another file | musl reads the zone one time for each process. After a change of the zone, the window opened at the old time until TapKVM restarted |
| Turned on in its window, or missed while off | start at once; **wait for the next window** | The state has the time of the change | A switch must not start an installation |
| A reason against a start | a failed run; **no run, and try again** | Each minute in the window. A window without a run is an alert | Low space or a recording can end in time |
| The end of a run | the server waits; **the server asks the helper** | The state on the disk has the last run that was recorded | The server can restart during the run |
| Restart | always; never; **ask** | `ask`, `needed` or `never` | A person knows who uses the source |
| Who holds a restart back | each connection; **a person** | Control, a recording and viewers do. Home Assistant and `?display=1` get the notice only | A screen on a wall is always connected |
| Who may postpone | administrators; **who may take control** | `kvm.control` or `system.manage`, three hours in a window | They lose the connection |
| A restart that does not help | try again; **one for each run** | The attempt is on the disk before the restart | A kernel that does not start must not cause a loop |
| Where the settings are | more columns in the jobs table; a page of its own; **a card under the table** | *All other system updates* in System → Jobs has the form, the packages and the log. A waiting restart is a card above the table | The table has one schedule field for each job. The bell opens this page, and the restart must be the first thing there |
| The countdown on the admin page | only in System → Jobs; **on every page** | A banner with both postpones, from `GET /api/status` | The person can be on another page |
| Command line | only settings; **the whole job** | `admin updates status`, `schedule`, `run`, `log`, `restart`, `postpone`. The commands call the functions of the page. `restart` needs `--force` while someone uses the device | A box without a browser near it needs the same functions |
| After the start | nothing; **a check** | Admin page, helper, network and tunnel, up to 5 minutes | Nobody looks at 03:00 |

Tests: `tests::system_updates`, `os_updates::window::tests`, `netd_packages::tests`, `kernels::tests`, `the_wifi_repair_does_not_restart_during_system_updates`, `a_restart_by_hand_asks_first_during_system_updates` and `scripts/test-system-updates.sh` (Debian 13 and Fedora 44 with systemd).

---

## D198 — The desktop client starts its updates in every mode

**Decided (2026-12-26). Selected by: user** (clients update and start again without a click, also full screen) **and agent** (how).

This changes D155 (a Mac app is never replaced by the client) and D170 (an update never closes a stream by itself).

| Question | Options | Chosen | Why |
|---|---|---|---|
| The full-screen service | the client starts its new version; `KillMode=process` in the unit; **an exit code for the launcher** | Exit code 86 | systemd stops all of a service when its main process ends, so the screen stayed off. An older launcher passes the code on, and its unit starts a failed service again. No unit must change |
| Who sees that a service is there | a new option in the unit; **a variable from the launcher, else the control group** | `TAPKVM_KIOSK=1`, or `tapkvm-client.service` in `/proc/self/cgroup`. On a Mac, the name of the launchd job | Screens set up before 1.4.0 work too |
| When a stream is open | never; at night; **when nobody uses the window** | A display: after 10 seconds. A window: after 10 minutes without use | A display has nobody who clicks. Control, a recording, a dialog and typed text always stop it |
| A bad version | trust the release; **a trial** | The new program must answer `--version`. The old one stays until the new one ran for a minute | The launcher and `kiosk run` go back after three quick failures. A broken program cannot do that itself |
| The same bad version again | each day; **only after a click** | `update.tried` has the version that the update started | Else the screen would change between two versions |
| A Mac app | the last step by hand; Sparkle; **replace the bundle from the signed image** | Mount, copy beside, check the signature, two renames | No new dependency, and nothing is written into a signed app. Not possible: the last step by hand stays |
| The window after the start | the arguments of the first start; **the window as it was** | `--resume-window`, not listed in the help. Where a service starts the client, `restart.json` beside the settings, for one start within a minute | The person can have opened another box since the start. A service always starts the same command |
| A .deb or .rpm | the last step by hand; a polkit rule for the package manager; a repository for apt and dnf; **a small root service in the package** | `tapkvm-client-update.path`, `.timer` and `.service`, on at the first install | A polkit rule lets a user install any package. A repository needs a second signing key and a server |
| What a user gives to that service | the downloaded package; the version; **only the wish** | Opening a pipe that nobody reads. The service gets the release itself | No path, link or old package from a user can reach root. A socket was not chosen, because it accepts data |
| Who talks to the network | root; a second unit with its own user; **a child as `nobody`** | Root takes three blocks of bytes with a size limit, and checks them in memory | `DynamicUser=` is not in the systemd of the older systems (compat package) |
| A display and the restart of the box | ask the person; **the client says it in the address** | `?display=1`, only in full screen. After a change of full screen, the client connects again | An older box ignores a parameter that it does not know. A person who left full screen uses the window |
| The notice of a restart of the box | a dialog; a short message; **a card with the countdown** | Desktop: a bar between the toolbar and the picture. Android: a card under the top bar | A dialog stops the work, and a short message goes away before the restart. In a low window on Android, the keys go before the card, and the top bar shows the time |
| *Postpone* on the unencrypted link | send it; **leave it out** | The countdown shows, without the button | Nothing that changes the box goes unencrypted (D62) |

Nothing is installed when no client asks. A timer only repairs an install that a power cut stopped. A path unit cannot do that: the package reloads systemd during its install, and `PathExists=` then starts the service again. An admin turns it off with `systemctl disable`, and an upgrade does not turn it on again. A failure or a service that is off gives the last step by hand, as before. The service uses only the repository built into the client.

What stays: a Mac with full screen at login gets no old version back after a program that starts and then fails, because launchd starts the program directly.

Tests: `packaging/client/test-kiosk.sh`, `packaging/client/test-kiosk-unit.sh` (the real systemd), `a_restart_by_itself_waits_for_the_right_moment`, `the_supervisor_starts_the_new_version_and_goes_back_from_a_bad_one`, `a_new_version_that_does_not_start_is_taken_back` and `mac_bundle.rs`. The notice of a restart: `restart.rs` of `tapkvm-reach`, which both apps use, `the_card_of_a_restart_covers_no_control_and_no_picture`, `a_restart_of_the_box_shows_and_can_be_postponed` and `ScreenSizesTest`. The service of the packages: `package_update.rs` with stand-ins, and `scripts/test-client-update-unit.sh` with the real systemd, apt and dnf.

---

## D199 — One joint release beside the two parts, and the server installs its updates at night

**Decided (2026-12-26). Selected by: user** (one combined release and the separate ones; automatic updates on by default) **and agent** (how).

This changes three rows. "Latest" no longer stays on `v1.3.0` for good (D179, D190). The automatic installation is no longer off by default (D133, D138).

| Question | Options | Chosen | Why |
|---|---|---|---|
| The combined release | build it on GitHub; **put it together from the two parts** | `scripts/release.sh joint X.Y.Z` takes the two releases from GitHub, checks them and copies the files | The files are the ones that were tested. A second build takes hours and gives other files |
| When there is one | for each release; **when both parts have the same version** | A release of one part alone stays possible | A joint version number must be true for both parts |
| Its tag | the commit of the server; **the newer commit of the two** | `vX.Y.Z`, made by `scripts/release.sh tag joint` | Both parts are in the history of that commit. The tag starts no workflow |
| Files with the same name | rename them; **write four of them new** | The notes, `RELEASE.json`, `SHA256SUMS` and its signature. `PLATFORMS.md` comes from the newer commit. Another difference stops the script | Programs look for these names |
| `SHA256SUMS-desktop` | one list only; **keep it too** | It is copied with its signature, and `SHA256SUMS` lists all files | The Mac client and the Android app look only in that list |
| "Latest" on GitHub | keep `v1.3.0`; **the newest public joint release** | `publish joint` moves it. It first compares the draft with the two parts, because a part can be made again after it. `publish server` and `publish client` read "Latest" back and must find it in the same place | Programs from before 1.3.0 look only there, and they can now go to the new version in one step |
| When the server installs by itself | when the check finds a release; **03:00 to 05:00 local time, while the box is free** | `auto_update.rs`: nobody controls, records, watches or has a terminal open, and no other job, backup or update runs | An installation restarts TapKVM. By day it would stop the picture |
| A version found by day | look again at night only; **remember it** | The scheduler starts the job again in the night, at most each 15 minutes | The daily check can be at any hour |
| *Run now* on the job | install at once; **the same rules** | It checks, and the version waits for the night | *Download and install* on the Update card is the button that installs at once |
| A box that is busy each night | install after some days; **only a warning** | After two days, the log and the alerts say it | The picture is more important |
| Installs from a `.deb` or `.rpm` | install too; **only say it** | Also when an administrator accepted that risk for the button | The package manager owns the files |
| Boxes that never saved the choice | leave them off; **on** | An unset value is on. A stored 0 stays off | The rule must be the same for old and new boxes |

**What this costs:** a Raspberry Pi Zero W with a version from before 1.3.0 finds a joint release that has no package for it (D194). It can no longer go to 1.3.0 by itself. Install 1.3.2 there by hand. The same is true for a Pi Zero and a Pi 1. A 32-bit Pi 2, 3, 4 or Zero 2 W with the old server `.deb` finds no package either. It needs the new armhf `.deb` one time by hand (D194).

**Limit:** the box looks who uses it directly before the download. A person who connects during the download sees one restart.

Tests: `scripts/lib/test-release.sh` (h, i, l), `scripts/lib/test-ci.sh` (q, dd), `every_copy_finds_its_update_with_all_three_releases_present`, `tests/e2e/split-updates.sh`, `src/tests/auto_update.rs` and `automatic_updates_show_as_on_until_an_administrator_turns_them_off`.

## D200 — The installer respects a choice about Wi-Fi, and `smartd` starts only with a disk (2026-12-26)

An installation on a box with a network cable showed two faults. The installer turned Wi-Fi on again after an administrator had turned it off, and it did this again at each start. It also installed `smartmontools` on a box that has only an SD card. There, `smartd` stops with an error, thus the box always showed a failed service.

| Question | Options | Chosen | Why |
|---|---|---|---|
| How to know that Wi-Fi must stay off | see that it is off now; **an option of the installer, and the state of the service** | `--no-wifi` is kept in `install.env` (D134). A disabled `tapkvm-rfkill-unblock.service` counts as the same choice. `--wifi` cancels both | New images of Raspberry Pi OS also have Wi-Fi off. That is not a choice, and those boxes need it on |
| The Wi-Fi repair and the security check | no change; **the same choice** | The repair does nothing, and the check passes and says why | If not, the repair turns Wi-Fi on again. If Wi-Fi is on in spite of the choice, the repair connects again but does not switch the radio off for that |
| `smartd` without a disk | do not install it; disable it; **a start condition** | `ExecCondition` asks `smartd` itself. Only its exit code 17 ("no disk") stops the start | A disk that is added later gets its monitor at the next start. A wrong configuration still shows as a failure |

**What this costs:** the condition asks the disks one more time at each start.

Tests: `scripts/lib/test-install-services.sh`, `scripts/lib/test-install-env.sh`, `the_watchdog_leaves_wifi_off_that_the_owner_turned_off`. The start condition was also tried with the real systemd in a container.

## D201 — One-way and two-way wiring of a serial keyboard and mouse adapter (2026-12-26)

The first installation with an Arduino Micro used one-way wiring: TX and GND of the box only. The keys arrived, but the page showed "no answer" as a fault. Its advice was to connect the TX of the adapter to the box. The TX of a Micro has 5 V, and the pins of the box take only 3.3 V.

| Question | Options | Chosen | Why |
|---|---|---|---|
| How the box knows the wiring | a setting; **the answer** | An adapter that answers is "detected". No answer on a good port is a plain note, and the state stays "ready" | The person who connects the wires has nothing more to set. A missing port, a failed write and a wrong answer are still errors |
| The advice about the third wire | name the two pins; **name the voltage first** | The text says 3.3 V, and a level shifter or two resistors for 5 V. The drawings are in WIRING.md | Wrong advice can damage the box |
| The USB port of the Arduino in the port list | hide it; **mark it** | The USB vendor identifies it. A warning comes when it is chosen for the bridge | USB-to-serial cables and debug probes have the same kind of name (`ttyACM`), and they are correct ports |
| Closing a port | wait as the kernel does; **discard what does not leave** | A thread of its own waits while the port still sends. After 2 s without progress, the box discards the rest and closes the port | With 13 bytes that no device read, the close took 30 s. During that time no key could go out. The last bytes are the keys-up or a pasted command, so a slow port gets its time |
| A "busy" result | keep it until the next test; **take the late answer** | The answer of the writer replaces it, and the page asks again for half a minute | "Busy" is true only for a moment |

**Limits:** the resistor values in WIRING.md are calculated. The two-way wiring and the absolute mouse of the sketch have no test on the hardware.

Tests: `probing_an_adapter`, `a_failed_write_is_a_fault`, `closing_a_port_that_never_drains_does_not_wait`, `the_usb_port_of_an_arduino_is_marked`, `no_answer_is_a_note_and_a_fault_stays_a_fault`, `a_busy_result_clears_when_the_writer_goes_on` and `src/tests/js_kvm.rs`. `a_real_uart_that_never_drains_closes_at_once` needs a serial port and runs by hand.

## D202 — Bridge firmware for the Pico and the Pico 2, as files in the server release (2026-12-26)

The bridge of D72 was for the RP2040 only. A user had to build it and to make the UF2 file. No check built it either.

| Question | Options | Chosen | Why |
|---|---|---|---|
| The code for two chips | a program for each; **one program, the target selects the chip** | `src/lib.rs` does the work and has tests on a PC with a pretend USB bus. `src/main.rs` sets up the chip | A fix goes to both chips, and most of the code has tests |
| Cores of the RP2350 | RISC-V; **Arm** | `thumbv8m.main-none-eabihf`, Secure | The same library family as for the RP2040 |
| The tool for UF2 files | `elf2uf2-rs`, `picotool`; **`cargo xtask uf2`** | A small converter and a strict check, with tests on wrong files | No new tool to pin and trust. For the first version, `picotool` made the same bytes |
| Where the files go | a release of their own; **the server release** | `tapkvm-hid-bridge-<v>-pico.uf2` and `-pico2.uf2`, in the signed checksums and with provenance. The release stops if one is missing | The firmware and the server share the protocol and the version |
| Licence texts | only the list in `THIRD_PARTY_NOTICES.md`; **a text file in the release** | `tapkvm-hid-bridge-<v>-licenses.txt`, made by `cargo xtask notices --firmware` | The BSD parts require their text with each copy, and a UF2 file cannot hold it |
| Arduino Nano RP2040 Connect | a third file; **build check only** | Each check builds it | It has another flash chip and few users |
| The receive pin | the default pull-down; **pull-up** | On both chips | An idle line is high. A pin with no wire then receives nothing |

**Chip errata that change the code:**
- **RP2350-E9** (inputs of revision A2): the pull-down cannot hold an input low. The pull-up is set before the pin becomes an input.
- **RP2350-E10** (UF2 files on revision A2): the Pico 2 file starts with the extra block that the Pico SDK also adds. The last 4 kB of the flash stay free for it.
- **RP2040-E5** (USB reset behind a busy hub): the workaround of the library is on. It uses GPIO15 for about 1 ms.
- **USB fixes of the RP2350:** `rp235x-hal` 0.4.0 clears the register `LINESTATE_TUNING`, which turns these fixes on. The firmware writes the reset value back, as the datasheet asks.

The control endpoint now uses packets of 64 bytes and not 8, because the documentation of the library warns about small packets on Windows.

A vendored source tree (D35) has the crates of the firmware too, because Cargo uses the same settings there.

**Limits:** all tests ran on a computer. There is no test on a Pico or a Pico 2 yet. The SBOM does not list the crates of the firmware, but `THIRD_PARTY_NOTICES.md` does.

Tests: `firmware/tapkvm-hid-bridge/src/tests.rs`, the tests in `xtask/src/uf2.rs`, `test-release.sh`, `test-dist.sh` and `test-ci.sh`.

## D203 — Accounts and the audit trail after an update, a restore and a reset (2026-12-26)

An audit read each delete and each reset in the server and the apps. It asked what stays behind, who can still get in, and what the audit trail says.

| Question | Options | Chosen | Why |
|---|---|---|---|
| The first administrator account at an update | repair it each time; **repair only without a user manager** | While one enabled account can manage users, the installer changes no account. It never enables a disabled account | An owner can take rights from that account on purpose. The update gave them back |
| The token for metrics in a backup | restore it; **treat it as a sign-in** | It is the token of this box, or it is off | A token that somebody revoked must not work again |
| Tasks from a backup when the accounts of this box stay | match the name; **mark all of them** | The actor gets the mark "(from a backup)" | The backup can be of another box. The same name is no proof of the same person |
| Deletion of old audit entries | each hour without an entry; **at most once a day with an entry** | `audit.pruned` has the count, the numbers and the times | A gap in the trail needs a reason. An entry can stay one day longer |
| The TLS certificate at a factory reset | keep it; **delete it** | The box is a new one for the apps | The last owner has a copy of the pinned certificate, and perhaps of the key |
| Files that root makes in the data folder | leave them; **give them to the owner of the folder** | Only regular files with one name, never through a link | `init` runs as root, and the server must read the key. The service account controls that folder |
| Repeated refusals in the audit trail | one for each target; **one for each kind of refusal too** | A new kind gives a new entry in the same time window | A harmless mistake must not hide an attempt to get more rights |

Tests: `src/tests/deletes.rs`, `src/restore_start.rs`, `a_restore_keeps_this_devices_accounts_and_signs_everyone_out`, `refused_changes_to_other_accounts_are_in_the_trail`, `test-reset-record.sh` and the package tests, which run `init` as root.

## D204 — What a delete leaves behind (2026-12-26)

| Question | Options | Chosen | Why |
|---|---|---|---|
| Later deletes | a rule in a document; **a test that has a list** | `src/tests/deletes.rs` fails for a route or a command that deletes and is not on its list. The list has the permission, the audit entry and the effects | A rule that nothing checks is forgotten |
| The last SSH key while password login is off | an accepted risk; **a refusal** | The same rule as for turning password login off. sshd says which root sign-in applies, also after the change is written | A person far from the box cannot repair a lockout. An earlier file of sshd can win over the file of TapKVM |
| `userdel` deletes the account and then reports an error | a failure; **done, with a warning** | TapKVM completes the delete and names the home folder that stays | The account is gone. A failure kept its sudo rule and its place in the terminal list |
| Deleted old backups | an entry for each file; **one entry for each run** | The names are in the entry of the new backup. After 20 names, it gives the number and the last name | An entry for each file fills the trail |
| An old backup that cannot be deleted | the job fails; **the job is good and names it** | It shows in the job, the log and the audit trail | The new backup was made |
| Addresses in the audit trail | in full; **scheme, host and port** | One list has the keys of all address settings. A test compares it with the schema | Webhook services put the key in the path |
| The accepted video limit | one for the box; **one for each board** | `risk.video.board_limit.<board>` | The card can move to a weaker board |
| `POST /api/backup/run` | `settings.manage`; **`system.manage` and an unlock** | As `POST /api/backups` | Both write and delete backups |

## D205 — Two servers on one computer, and one disk in two boxes (2026-12-26)

| Question | Options | Chosen | Why |
|---|---|---|---|
| A second server with another data folder | let the ports decide; **a lock on the runtime folder** | It stops before it touches a socket, the database or the firewall. If the file system has no locks, the server warns and starts | The second server replaced the sockets of the first one before it found the port in use |
| Port 80 in use at the start | off until a restart; **try again each 30 seconds** | The server runs without the redirect until then | The other program can end |
| A copied disk | refuse to start; make a new certificate; **warn** | An alert, and nothing is locked | A swapped board and a restored card are good reasons for the same data |
| How the box knows the device | the serial number; **a digest of it** | 16 characters in `hw.last_device`. On a PC, only root can read the number, so the helper answers `device_digest` | The number identifies the owner's device. An older helper refuses the request, and then only another model gives the warning |

**Limit:** the apps cannot tell two running copies apart, because both have the same certificate. The alert says what to do.

## D206 — The life of the tunnel token (2026-12-26)

This adds to D159.

| Question | Options | Chosen | Why |
|---|---|---|---|
| The token at a removal | delete it always; **keep it with the data, and name it**; keep it always | `--purge`, `apt purge`, `--reset` and a factory reset delete it. An `.rpm` has no purge, so it shows the command | Remote access must work again after a removal and a new install |
| What says that remote access is on | a token on the disk; a marker file; **the setting in the database** | The packages read it with `tapkvm-server remote-access`. The command only reads | A purge by 1.4.0 leaves a token without a database. That token must turn nothing on |
| A factory reset when cloudflared does not stop | continue; **stop the reset** | It ends before it deletes anything | Else the last owner still has a way in |
| The state "lost" | no news is bad news; **proof** | The start of the log of this run, or a loss as the last event of all four connections. Else the state is unknown, and no alert comes | A long log loses its start, and a false alert is soon ignored |
| *Turn remote access off* | disable, then stop; **stop, then disable** | It waits up to 100 s, because systemd stops a service by force after 90 s | "Off" must be true |

**Limit:** two boxes with one token get the same connections from Cloudflare. TapKVM cannot see that. The apps refuse the wrong box.

## D207 — Settings that two windows share, and two boxes that look alike (2026-12-26)

| Question | Options | Chosen | Why |
|---|---|---|---|
| Two windows and one settings file | the last one wins; one window only; **a lock, and each save applies only its change** | `client.toml.lock` with a lock of the system. The client reads the file again before each save | The system frees the lock when a program dies. A wall of screens needs more than one window |
| A save that fails | drop it; **keep the change** | The changes stay in order and run again on the next read | A comparison of two copies cannot tell a rename from a removed and an added box |
| Two devices with one name | a new field in the protocol; **a random mark in the default name** | "office-pc (7f3a)". Existing names stay | Older boxes and existing sign-ins work as before |
| The certificate of another saved box | let the person decide; **refuse it through the tunnel** | On the private address, the warning names the other box and the person decides | One box can be on the list two times. Through the tunnel, a wrong token is the probable reason |
| A pairing that ends late | keep the box; **a number for each pairing** | A closed sheet makes the number invalid. The app signs out on the box | The person decided against that box |
| A choice of a later version in the settings | set the file aside; **the default for that choice** | The saved boxes stay | A step back to an older version must not lose the sign-ins |

## D208 — An update or a step back that does not end (2026-12-26)

This adds to D89 and D137.

| Question | Options | Chosen | Why |
|---|---|---|---|
| A job that was killed | wait 20 minutes; **a state of its own** | The root helper writes "interrupted" when systemd does not know the job. The 20 minutes count only without an answer of systemd | The page showed "installing" and refused the next update |
| When a result is good | the program runs; **the program and the database are right** | Else the state is "rollback-failed", with the reason | A success with the wrong database hides a loss |
| A damaged copy in a step back | go back with the database of now; **change nothing** | A checksum is written with each copy. A copy without one must be an SQLite file | Root can still choose the other way. The log says how |
| The order in a step back | database, then program; **program, then database** | After a stop at any step, the newer version never runs on the older database | Else the next job replaced the only copy of the newer database |
| The database of the version that is left | none; one for both; **a copy with each release** | A step forward gets the data back | A later version can change the database in a way that an older one cannot read |
| The next automatic update | install it again; **not by itself** | A version that somebody went back from, or that was interrupted, needs a person | Else the box stops again each night |

At each release, the version that is public goes into `tests/fixtures/make.py` and `LAST_RELEASE` in `tests/upgrade.rs`.

**Limits:** the tests kill the job at each step, but they do not cut the power. A step back to 1.4.0 gives an audit entry and no alert, because the server 1.4.0 reports it.

Tests: `test-update-apply.sh`, `tests/upgrade.rs` and the tests of `src/update.rs`.

## D209 — Guards for the tests, and time limits for the checks (2026-12-26)

| Question | Options | Chosen | Why |
|---|---|---|---|
| A test that disappears | trust the review; **compare with the last release** | `scripts/lib/check-tests.sh` compares names, skipped tests and limits with the last tag. A reason in `test-exceptions.txt` permits a change | A weaker test looks the same as a good result |
| A check that hangs | wait; **a limit for each stage** | The gate stops the stage with its children and names it. `TAPKVM_LIMIT_FACTOR` makes the limits longer on a slow computer | A gate without an end is stopped by hand, and then nobody knows the result |
| Ctrl-C | end the script; **end the children too** | The gate sends the signal to each stage | They continued and used the computer |
| Mutation tests by a tool | add it to the gate; **by hand for important fixes** | Break the fix, see the test fail, put it back | A tool makes each run much longer |

## D210 — Board profiles only for boards with good support (2026-12-27)

| Question | Options | Chosen | Why |
|---|---|---|---|
| Which boards get a new profile | every board that has a device tree; **boards that Armbian or the brand supports now** | A current system image and kernel, and a processor that can send a stream | A profile makes a promise. An old image or a slow board breaks it |
| Boards that already had a profile | remove the weak ones; **keep them** | They stay | Installed boxes use them |
| A board without a profile | refuse it; **the general profile** | It works in the same way, without suggestions for pins | The profile only gives better defaults |
| The list for users | written by hand; **made from the profiles** | `docs/BOARDS.md`, and a test compares it | A list written by hand becomes wrong |
| A USB port that possibly gives 5 V as a device | offer it; **suggest an adapter** | `supported = false` until a source shows that it is safe | Two power supplies against each other can damage both devices |
| Which adapter | one for all; **by the voltage of the serial pins** | 3.3 V: a Pico or Pico 2. 5 V: an Arduino Micro. A logic level converter makes each one possible | A wrong voltage damages the pins of the board |

## D211 — Capture cards: only what the card lists, and no guess when it is missing (2026-12-27)

| Question | Options | Chosen | Why |
|---|---|---|---|
| The mode | the configured size and rate; **a mode from the list of the card** | The nearest listed size, then the rate or a multiple of it | GStreamer stops with an error for a mode that the card does not have |
| The card is unplugged | count it as a failure of the encoder; **a missing device** | TapKVM waits. The hardware encoder stays | After some failures, TapKVM used the software encoder until the next restart |
| The card has another number after that | the first number for ever; **find it again** | The same device, or a known capture card | A webcam must never take the place of the card |
| No card at the start | the test pattern; **wait for one** | A message on the dashboard. The test pattern is only for `backend = "test"` | The test pattern stayed until a restart, and looked like a working box |
| Card or webcam | the first device; a card before a camera; **no device that is recognized as a camera** | Receivers, PCIe cards, known USB cards, other devices. A camera only by its stable name in the config file | Viewers must not see a room by accident |
| Sound after a card is gone | the same sound source; **only from the device of the picture** | The sound stops at once when the device changes | A webcam with the old number has a microphone |
| A rate like 59.94 or 7.5 | the nearest whole number; `1000/1001`; **a narrow range** | GStreamer takes the fraction of the driver | Drivers write 59.94 in more than one way |
| Sound of a PCIe card | the first sound card; **only the same slot** | No sound if the slot has none | The other sound card is the microphone of the PC |

## D212 — The mode of a capture card is a setting (2026-12-27)

| Question | Options | Chosen | Why |
|---|---|---|---|
| Where | only the config file; **the admin page and `admin config`** | `video.card_mode`: `auto` or a mode like `1280x720@60` | The HDMI input mode has no effect on these cards |
| The choices | a fixed list; **the list of the connected card** | Each size and rate once | A fixed list offers modes that give no picture |
| The card does not have the saved mode | no picture; **the nearest mode** | The page shows that the card does not have it | Another card must work without a visit to the settings |
| Who | each user; **the permission `settings.manage`** | The change is in the audit trail | It changes the picture of all viewers |

## D213 — A patched copy of zbus 5 (2026-12-27)

RUSTSEC-2026-0724: one D-Bus message with an unknown header field or flag stops the connection of a program. In TapKVM only the Linux desktop client has this library, for screen readers. The server and its root helper do not use it.

| Question | Options | Chosen | Why |
|---|---|---|---|
| The correction | an exception in `deny.toml`; no screen reader support; zbus 6.9; **a patched copy** | `third_party/zbus`: version 5.19.0 with small changes, listed in `third_party/README.md` | egui needs zbus 5, and only 6.9 has the correction. An exception leaves the fault, and a person who uses a screen reader needs the support |
| The check | trust the copy; **a test on real message bytes** | `crates/tapkvm-client/tests/dbus.rs` | It fails with the published version |
| The end | keep it; **remove it when egui uses zbus 6.9 or later** | `third_party/README.md` has the steps | `cargo deny` does not check a copy |

## D214 — Each step of a release has a script, for each kind of release (2026-12-28)

For 1.5.1, many steps were done with scripts that were not in the project. A new maintainer could not repeat them.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Where the steps are | text only; one large script; **few scripts with subcommands** | `release.sh` (version, tag, joint release, publish), `release-check.sh`, `release-github.sh`, `release-macos.sh`, with shared functions in `lib/release-lib.sh` | Each step can be done again alone, and nothing is public before `publish` |
| Kinds of release | full only; **server, clients, full** | One list of commands for each. Only the joint release moves "Latest" (D199) | The parts have separate releases (D190) |
| Checks before the tag | a list in the document; **a script, compared with ci.yml by a test** | A new CI job without a step fails the gate | The list in the document could become old (D184) |
| No disk image from GitHub | `MACOS_BUILT_LOCALLY=1`; add the file after the draft; **make the draft from the files of CI and the disk image of a Mac** | Only if the macOS build of GitHub ended without an image, and all other jobs are good | GitHub gets its try each time. The draft is complete when it is made |
| Provenance of such a release | none is checked; **the two signed lists** | `release-client` did not run, so there is no provenance. `check-draft` says it | Only that job writes it |
| Provenance of a file that CI built | trust the draft; **read the record at GitHub: workflow, tag, commit** | The signature of the record is not checked, because gh 2.46 has no `attestation` command | A newer gh can check it by hand |
| Secrets | explain by word of mouth; **one table, and a command that shows no value** | A test puts false secrets in each place and looks for them in the output, the logs and the arguments | A new maintainer can start, and nothing leaks |
| Free space after a release | `docker prune`; **a list of named things of TapKVM** | `clean-stale.sh --after-release`, and `--delete` | Prune also takes the images of other projects |

## D215 — The apps decode with the video hardware, and software stays as the fallback (2026-12-28)

**Android**

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| How the app gets the hardware | **MediaCodec through the `ndk` crate, straight to the surface**; MediaCodec in Kotlin | OpenH264 stays as the fallback, and starts at the next keyframe | No copy of a picture, and the stream stays in the Rust engine |
| When software takes over | by size; by delay in milliseconds; **by size and measured rate** | After an error, no picture for 1 second, a wrong size, or two or more pictures kept back for 3 seconds. The last rule applies only up to 1080p30 or 720p60 | OpenH264 drops pictures in a faster stream |
| Who may wait for the hardware | one lock for surface and codec; short calls with the lock; **no codec call with the lock** | To open has a limit of 1 second, to close 500 ms. Only the call that takes the surface away waits | A codec call can hang, and the app must not stop with it |
| Delay with encoders that do not name the order of pictures | accept it; **write it into the SPS for MediaCodec** | The engine reads the SPS with limits on each value. A fuzz target covers it | TapKVM never sends B-frames |
| Colours | always BT.601; **the colour data of the stream** | BT.601 stays for a stream without this data | 1080p of some encoders is BT.709 |

**All apps**

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| The setting | none; Automatic or Software; **Automatic, Hardware or Software** | It takes effect at once and is kept for each device | A driver can have a fault that the app cannot see |
| What Automatic does | hardware on each system; **hardware on Linux and macOS, software on Windows and Android** | One constant for each: `HARDWARE_ON_WINDOWS` and `AUTOMATIC_USES_HARDWARE` | The drivers of Windows PCs and phones differ most. A person selects *Hardware* there |
| Code for the parser and the colours | one for each app; **one in `tapkvm-proto`** | `h264.rs` and `yuv.rs`. Streams of real encoders with known colours test each decoder | The apps showed the same stream in different colours |
| A keyframe that gives an error in OpenH264 | wait for the next one; **open a new decoder one time for the same keyframe** | The picture comes back at once | Damaged data can leave the decoder in a bad state |
| Pictures that wait for the decoder | always 30, as in 1.5.1; always 120; **120 at a start, then 30** | A start is a new connection or a break in the stream. Both apps use `video_queue.rs` of `tapkvm-reach` | The box sends one second of pictures at once to a viewer that joins, so 60 at 60 a second. With 30, the picture stopped until the next keyframe. With 120 always, a slow decoder shows a picture that is 4 seconds old |

**Windows, macOS and Linux**

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Linux and Windows | VA-API and NVDEC; Media Foundation; **Vulkan Video with the crate `gpu-video`** | 64-bit systems use it if the graphics driver has Vulkan Video for H.264. The library is loaded at runtime | One code path for NVIDIA, AMD and Intel. It was as fast as VA-API and NVDEC in the test |
| macOS | `gpu-video`; the `objc2` crates; **a small interface of our own to VideoToolbox, looked up at runtime** | Only the hardware decoder is accepted | The others link functions that macOS 11 does not have |
| Where the driver runs | in the app; **in a second process of the same program** | A crash or a hang ends only that process | The video comes from the network, and a driver can stop without a limit |
| When the hardware is used | always; **after test pictures that equal those of OpenH264** | A chip that is clearly slower than software is not used in Automatic | A wrong or slow picture is worse than software |
| After a fault | software until the app starts again; **a new try at the next connection, with growing waits** | The app says it one time | A driver can recover, for example after a restart of the graphics |
| x64 builds of OpenH264 | as before; **with its assembly code, and a check that stops the build** | Software decoding needs less processor time | The build was without it when `nasm` was missing |

## D216 — The server tests each video encoder, and sends more than 1080p30 when all can use it (2026-12-28)

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| How to know that an encoder works | the GStreamer element exists; a list of graphics cards; **a short real encode** | An encoder that crashes, hangs or fails is skipped, and the page shows the reason | An element can exist while its driver does not work |
| No encoder passes | no video; software; **the first encoder that exists** | As in 1.5.1 | The test can be wrong on an unusual system |
| `LIBVA_DRIVER_NAME` | always use it; never use it; **test without it, then with it** | Each graphics card gets its own driver | The variable hides the other cards |
| Speed on a PC | a table; at each start; **one time, kept for this hardware and these versions** | With a margin of 1.5, and only while nobody watches | An ARM board has one video engine, so it does not measure |
| Levels | scale all levels up; **one better level on top** | The other levels and all levels of a Raspberry Pi stay the same. A test compares them | A box that works must not change |
| Who gets more than 1080p30 | each viewer; **viewers that said with `decoder_info` that they can play it** | An older app never gets a picture that it cannot play | Apps before 1.6.0 decode 1080p30 |
| Encoder too slow | try again; **the levels of 1080p30 until the source, the encoder or the setting changes** | Less than 85 % of the frames for 10 seconds | Each try stops the picture |
| The encoder that a person selects | each one; **one that passed its test, or software** | `video.encoder_mode`. If it is missing later, Automatic is used | A box must not stay without a picture |
| Hint about a black picture | a fixed bitrate; **how small the keyframe becomes when it is compressed** | The hardware encoder of the Raspberry Pi keeps the rule of 60 kbit/s | The bitrate of a black picture depends on its size |
| NPU, H.265, Vulkan encoding | use them automatically; **do not** | They are not in the automatic choice | An NPU does not encode video. Some viewers cannot play H.265. The Vulkan element crashes at the end of the stream (D48) |
| Permission for *Test again* | `input.control`; `system.manage`; **`settings.manage`** | Each test is in the audit trail | It changes no setting |
| Colours of a stream on a PC | leave them to each encoder; **one conversion, and the server writes the colours into the SPS** | Matrix BT.601, primaries BT.709, transfer sRGB. An MJPEG card stays full range | Some encoders write no colours, and each viewer then guesses |
| Colours of a stream on a board | convert; **name BT.709 if the HDMI receiver reports it and the encoder writes nothing** | The pipeline text of a board stays the same | A conversion costs too much there |
| Capture card on *Automatic* | always 1080p30; the largest mode; **the 16:9 mode with the most pixels a second that the encoder, the largest video and the budget permit** | After two failures in a row, the card uses its usual mode | A USB port can have no bandwidth for a mode that the card lists |
| A speed measurement that failed | save it as 0; **save nothing and try again later** | It also stops when a viewer connects | One failure kept the video small for ever |
| What `tapkvm-server pipeline` prints | a calculation from the config file; **what the running server uses** | A stopped server uses the saved settings | The old text could differ from the real command |
| Profile of the VA encoder on a PC | High, as the driver selects it; **Constrained Baseline if the driver offers it** | A driver that refuses it two times gets the text of before, and the log has a warning. Boards keep their text | OpenH264 in the apps of 1.5.1 loses most pictures of the High stream. The price is somewhat more data for the same quality |
| Level while nobody watches | the best level; **1080p30 after 60 seconds** | The first viewer that can play more starts the video again one time. A level that a person selected does not rest | The best level needed 2 to 3.5 times the processor time of 1.5.1 with nobody there |
| What makes the wait before the best level longer | only viewers that cannot play it; **each end that a viewer caused** | The wait doubles from 5 seconds to 10 minutes. It is short again after 5 good minutes | One viewer can also use the uplink budget, and could restart the video for everybody without end |
| The level after a viewer ended the best one | always level 1; **the first level from level 1 down that fits** | The same check runs after a new source or another largest video | One new start of the video, not two. Level 1 can need more than the uplink budget |
| What does not count for this wait | nothing; **a visit of a minute or longer, a weak viewer while the level rests, a choice of the administrator** | Only above 1080p30. Each Raspberry Pi keeps the times of 1.5.1 | A PC next to an old app that is always connected waited longer with each visit |
| A recording that starts while nobody watches | a short first file; **wait for the best level, 10 seconds at most** | Only for the end of the rest. If an old app holds the level down, the recording starts at once | A lost picture is worse than a second file |
| *Test again* gives a lower speed | save it; **keep the higher value of each size** | Only for the same encoder and driver | Another program can only make a measurement too low |

## D217 — A second, lighter stream for viewers that cannot follow the main one (2026-12-28)

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| How to make two streams | two processes; **one process with a `tee` after the capture and two encoders** | The capture device opens one time | Most capture devices give their picture to one program only |
| Size of the light stream | the admin selects it; **at most 720p30 and 2 Mbit/s** | It is level 3 of the quality levels | Each app since 1.0 can play it |
| When the light encoder runs | always; **from the first viewer that needs it, until 10 seconds after the last viewer left** | The picture stops for 0.2 to 0.3 seconds on a PC with NVIDIA graphics when it starts | Always on costs about 10 % of a processor core and 1 to 2 % of the encoder. The old change of the level stopped the picture too |
| Where Automatic uses it | each encoder; **a PC with 1.5 times the measured speed for both, and boards with `second_stream` in the profile** | RK3588, RK3588S, Orin NX and AGX Orin. Never on a Raspberry Pi | Its encoder has no room for two, and its pipeline text must not change |
| On, but the encoder cannot do it | try it; **refuse it with the reason** | The check uses 1080p30. For a larger picture, the light stream stays off and the page shows why | The size of the source can change later |
| When a viewer changes the stream | at once; **at a keyframe, after its `config`, with DISCONTINUITY** | Apps of 1.5.1 need no update | They already start a new decoder there |
| Who gets the light stream | the viewer selects it; **the server decides: no decoder for the main stream, nothing said, or slow for 3 seconds (through the tunnel at the first lag)** | The list of viewers shows the reason | Older apps cannot select |
| What the server keeps about a slow viewer | only that it is slow; a smaller uplink budget for all; **the smallest bitrate of the main stream that was too much for it** | Each level is judged by its bitrate, for this viewer only. One slow viewer alone gets 1080p30 first | The connection has a limit, and not the size of the picture |
| When a slow viewer tries more | everything at once; **the next higher bitrate, after 30 seconds, doubled after each failed try, at most 10 minutes** | No try while a viewer is behind at the last level | A try that fails is visible for all who use the main stream |
| Where this rule applies | everywhere; **above 1080p30, and where a second stream is possible** | A Raspberry Pi keeps the rule of 1.5.1 | It was correct there |
| A short delay through the tunnel | a smaller main stream; **only the light stream for this viewer** | The others keep their picture | A tunnel has such delays without a slow connection |
| The best state in each case | search all combinations at each change; **one step at a time** | In 1 of 1200 random simulated households, the main stream stayed at a lower level than possible. The video did not restart, and every viewer had a picture | A search would start the video more often |
| The way back | at once; **after 5 or 30 seconds, doubled after each failed try, at most 10 minutes** | A bad connection does not change the stream all the time | Each change needs a new decoder |
| Recording and Home Assistant | the light stream; **always the main stream** | Home Assistant still brings the main stream to 1080p30 | A recording must have the best picture |
| Uplink budget | only the main stream; **both streams: at most 90 % for all, 85 % for the main stream** | 1080p60 for one viewer and one light viewer fit the default budget | The connection carries both |
| The light encoder fails | stop the video; **start again without it, next try after 10 minutes, doubled to 24 hours** | The dashboard shows the reason | The main stream is more important |
| Mouse movement in pixels | of the source; **of the picture that the viewer gets** | The server converts it and keeps the rest | The pointer must move the same way in both streams |
| When a new viewer counts for the uplink budget | when it joins; **when its stream is known** | After `decoder_info`, or after 2 seconds | A viewer of the light stream must not lower the main one |
| When a slow viewer goes back | after its wait; **after its wait, and only if the budget has room** | Without room it stays on the light stream while another viewer uses the main one | Each try lowered the picture of the others |
| The next better level, if level 1 does not fit | wait for level 1; **the next better level that fits** | With a second stream this can be level 0 | Old apps use the light stream only next to level 0, so level 1 can need more of the uplink than level 0 |
| When the whole video program ends | block the light stream at once; **start both one more time if the light one worked for 10 seconds** | The wait is short again after 10 good minutes | The end of the program does not show that the light stream is the cause |
| The cached pictures for a viewer that changes its stream | each time; **one time for each keyframe** | After that, the viewer waits for the next keyframe, about one second | One viewer could cause 48 times the usual traffic |

## D218 — What a restore takes from the backup, and how it checks the service (2026-12-29)

A restore with real services, from a box with another port and another board setting, showed these
faults. The tests before it always used one port.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Where the helper expects the service | the port that it read at its start; **the address and the port of the restored configuration** | A backup with another HTTPS port, or a server on one address, is not put back | The service was correct, and only the check was wrong |
| The HTTPS port | of this device; **of the backup, as before** | The check names the new port. TapKVM opens it in firewalld or ufw if it is blocked there | The addresses saved in the apps have the port of the backup |
| The board setting and `install.env` | of the backup; **of this device** | They are not restored | They describe the hardware |
| A damaged certificate or configuration in the backup | put everything back; refuse the backup; **leave out only this file** | The page shows a warning | The database is good, and a card that lost data must not make a backup useless |
| The certificate, if this device keeps its accounts | of this device; **of the backup, as before, and the check says so** | Apps that know this device ask the user to accept it | The usual backup is of the same device, and has the same certificate |
| The key for backups | of the backup; **of this device, and the one of the backup is kept beside it** (`backup-device.older`, only for root) | The backups of both devices open | Before, the earlier backups of this device needed a passphrase |

Tests: `the_service_is_expected_where_the_restored_configuration_puts_it`, `the_board_and_the_choices_of_the_installer_stay`, `damaged_files_in_a_backup_do_not_stop_the_restore`, `the_backups_of_both_devices_open_after_a_restore` and `scripts/test-restore.sh`.

## D219 — A setup program for the Windows client (2026-12-29)

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| How the app is installed on Windows | a PowerShell script in the zip; an MSI; **a setup program made with Inno Setup 6** | One file to start, with an entry in *Settings → Apps* | Windows blocks a script by default. An MSI for one user gives nothing more here |
| For whom | all users; **the current user** | No administrator rights | The app can replace its own program file only where its user can write |
| How an installed app updates itself | run the new setup program; **replace the program file, as before (D198)** | The previous version stays for a minute and comes back if the new one does not start | A setup program has no such way back |
| The version in *Settings → Apps* | that of the setup program; **the app corrects it at its start** (`wininstall.rs`) | It is correct after each update | Only the setup program wrote it |
| The folder | a new one; **that of `install.ps1`** | One app, one shortcut, one entry | An installation of `install.ps1` is taken over |
| What it is made from | a separate build; **the signed zip of the release** | Both files have the same program | A person and an update get the same file |

`packaging/windows/test/test-setup.ps1` tests it on Windows (x64 and ARM64): over an installation of `install.ps1`, over itself while a client runs, after an update of the app, and the uninstall. The release waits for it.

## D220 — Wi-Fi only for the setup hotspot, and Bluetooth off (2026-12-29)

With `--no-wifi` (D200), a box with a bad cable had no way in. The hotspot could not start, because
the radio was off.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Wi-Fi of a box with a network cable | on or off; **a third choice: only for the setup hotspot** | The radio is off while the cable has a network | *Off* stays off in each case, because some owners do not want a radio at all |
| Where the choice is | a new setting in the database; **`WIFI` in `install.env`: `1`, `hotspot` or `0`** | The page and the installer change the same value | An update runs the installer, which must not undo the choice |
| When the hotspot starts | at once; **after 2 minutes without a network, as before** | A short fault of the network starts nothing | The hotspot is a way in, and must be rare |
| When it ends | with the cable; **if the cable works, nobody uses the hotspot, and 10 minutes have passed** | A person who sets up the box is not cut off | The hotspot can also be started by hand while the cable works |
| Turn Wi-Fi off without a cable | with a warning; **refused** | The page says to connect a cable first | Nobody could reach the box again |
| Joining a network from the hotspot | keep the choice; **Wi-Fi is then on** | It is also on after a restart | Who joins a network wants to use it |
| Bluetooth | leave it; **on or off, kept by the system** (`systemd-rfkill`) | TapKVM does not use Bluetooth. The hotspot does not need it | One radio less that others can see |

On a Raspberry Pi with a serial adapter, `config.txt` turns Bluetooth off, because the adapter needs its port (D195). The page says so.

The command line has the same switches: `admin radio status`, `wifi` and `bluetooth`. A change needs root and gets an audit entry. It is the way back over SSH if the admin page does not open.

## D221 — Swap only in memory, and a low-voltage warning that the owner can turn off (2026-12-29)

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Swap on Raspberry Pi OS 13 | leave `rpi-swap` as it is; **`Mechanism=zram` in a drop-in** | No swap file on the card. Only on an SD card or eMMC | The default, `zram+file`, writes the swap in memory to `/var/swap`. This is not the card protection that the installer promises (D21) |
| A swap that the owner selected | change it; **leave it** | A `Mechanism` line in `/etc/rpi` stays | The owner decides |
| A Raspberry Pi whose sensor reports a low voltage without a cause | a TapKVM setting; **`avoid_warnings=2` in `config.txt`** | No alert, no refusal of the system updates. The dashboard says *low voltage ignored* | The firmware has this switch already, and one switch is enough |
| Heat | ignore it too; **still warn** | Only the low voltage, and the slower clock because of it, are ignored | The switch is about the voltage |

## D222 — Damaged files at the start are repaired and reported (2026-12-30)

A failing SD card left files with only zeros on a device. The database had its older save, but
only the log said so. A damaged certificate stopped the server at each start.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Who learns that an older save is in use | the log; **the bell, the alert channels and the audit trail** (`db.recovered`, `db.lost`) | An administrator checks the storage in time | Accounts or settings can be missing, and nobody changed them |
| Errors from before the bell listens | an alert at each place; **all errors of the start go to the bell and the channels** | A broken audit trail is an alert too | The next check at the start needs no extra code |
| A save that changes on the disk while the server runs | find it at the next start; **compare it each hour, and write it again from RAM** (`db.repaired`) | The next start finds two good saves | A card that loses data does so at rest, and RAM still has the good data |
| Where the check after a save reads | as before, maybe from memory; **from the disk** (`posix_fadvise`) | A bad write is found at once | Linux keeps the written data in memory and answers from there |
| Damaged certificate or key | stop; **the kept self-signed pair, else a new one** (`tls.replaced`) | The admin page opens. Each app asks once to accept the certificate | An app never trusts it without the user. A stopped server needs SSH or a new installation |
| Certificate file that cannot be read | replace it; **stop, as before** | Nothing is replaced | Wrong rights are no damage |
| `config.toml` with only zeros | stop; **the defaults, with an error** | The same as an empty file, which already gave the defaults | A mistake in the text still stops the server, because the owner must correct it |
| Damaged device key | a new key; **stop, as before** (D135) | Restore a backup | A new key cannot read the authenticator secrets |

## D223 — Watching the disk on each distribution (2026-12-30)

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| How to find damage on the system disk | compare the files with the packages; **errors of the file systems each hour, and a read test of the disk each month** (`disk_read`) | One check for all distributions, processors and file systems | Package checks differ for each distribution. They also report files that the owner changed |
| Load of the read test | full speed; **lowest priority, a pause after each part, one hour at most** | The next test goes on from there | The video must not stop |
| Repair | `fsck` from the page; **only say that it is needed** | The guide has the steps | A file system in use cannot be repaired |

## D224 — The package manager follows each update (2026-12-30)

An update package (D89) replaces the program of an install from a .deb or .rpm. The package manager
kept the old version on record, and its next upgrade had no effect. The page asked the user to accept
that risk (D134, D142), and such installs did not update at night (D199). This decision replaces those parts.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| How to keep the record right | the warning; only apt or dnf for these installs; edit the package database; **install the package of the same version after the update** | The update package still does the health check and the way back. Then apt or dnf gets the same version | Two safe steps with known tools. A package manager alone has no health check and no way back |
| When | before the restart; **after the new version answers, in the same job** | TapKVM runs during the installation. A failure there never undoes a good update | The update is what the user asked for |
| Which file to trust | the package manager's own check; **the signed `SHA256SUMS` of the release, then name, version and CPU in the package** | Root installs only what a key in `/etc/tapkvm/update-keys` signed | The same trust as for each other update |
| A second restart by the package | always, as before; **only if the program that runs is not the one of the package** | The video stops one time | The two files are the same |
| No connection to GitHub | fail the update; **try again each day** | The page shows the state in one line | A device in a closed network can use `--from <folder>` |
| An upgrade by hand over a program from an update package | leave the program; **take over, but never with an older version** | `apt install ./file.deb` has effect | A user expects it |
| A hold (`apt-mark hold`) | ignore it; **keep it** | No update at night. The record stays | The owner set it |
| Pacman | - | Nothing to do | There is no package of TapKVM for it |

## D225 — The admin page is a Vue project (2026-12-30)

The page was one HTML file and four scripts without a build (D14, D25, D35). It had about 5,000 lines of
script. A name that hid another name stopped *Run now*, and no test opened that page. This decision
replaces the parts of D14 and D25 about no framework and no build step. The rest stays: one program, no CDN, a strict content policy.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Framework | none, as before; **Vue 3 with TypeScript** | Components with their own tests | Types and tests find such errors before a release |
| Where the page is made | on the box (server-side rendering); **a static build in the server program** | Node.js is a tool for developers only | A box with 512 MB must not run Node.js |
| The output of the build | make it in each build; **commit it and compare it in `scripts/check.sh`** | `cargo build` works offline and without Node.js | As before with the Tailwind output |
| Addresses | `#system/jobs`; **`/system/jobs#updates`** | Each card has an address. It follows the scroll position | A link in a document or a message opens the right card. Old addresses still work |
| Size | one file; **one file for each page, and the terminal only when it opens** | The first page loads less than before | A slow Wi-Fi or tunnel |
| Cache | ask each time; **files with a hash in the name stay in the browser** | A visit loads only what changed | The name changes with the contents |
| More packages (state, UI kit) | Pinia, a component library; **neither** | Four packages in the page | Less to update and to trust |
| The rules that the server has too | write them again; **keep `pure.js`** | `cargo test` still compares it with the server (D68) | One rule in two places must stay equal |
| Tests | the source as text; **components, rules for all pages, and Chrome with a real server** | Three levels (docs/TESTING.md) | Each level finds other errors |
| Animations | none; **short, and off when the user asks for less motion** | Pages and dialogs appear smoothly | They show what changed |

## D226 — The Android app plays the sound of the box (2026-12-31)

The Android app counted the sound packets and played none. The desktop client had the buffer and the rules for sound (D134).

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Buffer and resampler | write them again; **move `audio_out.rs` to `tapkvm-proto`** | The desktop client and the app use the same code | One place for its rules and tests |
| Opus decoder | the Rust library of the desktop client; **the decoder of Android (MediaCodec)** | 0.24 ms for a packet of 20 ms in the emulator. The library needs 5.2 ms on the same PC | A phone is slower than a PC. Each Android from 13 has this decoder |
| Output | a library for all systems; **AAudio directly** | One small file with calls | The `ndk` crate is already in the app |
| When the device is open | for the whole stream; **only while sound comes and the box is not muted** | It closes 5 s after the last packet | The battery, and the music of the phone |
| Calls and other apps | play over them; **follow the audio focus of Android** | A call pauses the sound. Another app or pulled headphones mute the box for this stream | An app that plays from the speaker in a quiet room is a fault |
| Volume and mute | one value for all boxes; **a value for each box, only while its stream is open** | *More → Sound*, and a speaker button where the window is wide | A server room and a media player need different volumes |
| Picture and sound together | the correction of the desktop client; **none** | The sound is late by the time in its buffer | The app shows each picture when it is decoded. The desktop client permits the same delay |

## D227 — A recording of the apps is one Matroska file (2026-12-31)

The desktop client saved the picture as raw H.264 (`.h264`) and the sound as a second file (`.ogg`) (D144). Raw H.264 has no times and no type that a system knows. VLC 3.0.23 took such a file for an MPEG program stream and showed nothing. The Android app had no recording and no snapshots.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| File | raw streams; MP4; **Matroska (`.mkv`)** | One file with picture and sound, without a new encoding. VLC, FFmpeg and Android play it | The box records the same format (G13). A Matroska file that was cut off still plays. An MP4 file without its end does not |
| Code | a writer for each app; **`mkv.rs` and `record.rs` in `tapkvm-proto`** | The box, the desktop client and the Android app use one writer | One place for its rules and tests |
| Times | the time of arrival; **the times of the box** | Picture and sound stay together. After a restart of the box, whose clock starts again, the recording goes on | The network changes the time of arrival |
| A picture of another size | the same file; **a new file (`-2`)** | Each file has one size | Players read the size at the start |
| Names | UTC; **local time** | `tapkvm-2026-12-31_00-09-34-446.mkv` | The person looks for the time on the clock |
| Place on Android | write to the gallery directly; **a folder of the app first, then Movies/TapKVM** | A recording that Android cut off goes to the gallery at the next start of the app | The recorder needs normal files. The gallery shows only complete files. No permission is necessary |
| Snapshot on Android | the picture of the decoder; **a copy of the surface (PixelCopy)** | A PNG in the size of the stream | The video hardware gives its pictures only to the surface |

## D228 — The Android app says what its permissions are for (2026-12-31)

The app asked for *Nearby devices* at the first start without a word of its own (D167), and for notifications before the first update (D171). Snapshots and recordings (D227) brought the question of access to the gallery.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Access to photos and videos | the media permissions; **none** | The app adds files through MediaStore. It cannot read files of other apps | Android 10 and newer need no permission for the files of an app. A test on the emulator checks that the app has none |
| First start | the questions of Android only; **a page with the reasons first** | The page shows one time. It lists only what this Android has a question for and what is still off | A person who knows the reason can decide |
| *Continue* without an answer | not possible; **possible** | The app opens | Only the boxes on this network need *Nearby devices*. Nothing needs notifications |
| Camera | on the first page; **when the scanner opens** | As before (D158) | Many people type the address or choose a box from the list |
| Later starts | the page again; **a quiet check** | *Settings → Permissions* shows the state. The list of boxes shows a card only while *Nearby devices* is off | A refusal is an answer |
| A permission refused two times | nothing; **the settings of Android** | *Allow* opens them | Android shows no question then (D167) |

## D229 — The Android app has the functions of the desktop client (2026-12-31)

The app could click and drag, but not right-click, scroll or double-click. A double tap was always full screen (D177). Macros, power, the mouse type and the quality were only in the desktop client and on the admin page.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Names and rules | those of a phone app; **those of the desktop client** | The same names, questions and answers. `QualityLevel::words` in `tapkvm-proto` gives the same text in both | A person who knows one app knows the other |
| Right click | a button for the next click; **a long press, and a tap with two fingers** | No mode to forget | The admin page has the long press too |
| Double tap in control | full screen (D177); **a double click** | Full screen has its button | Many sources open things only with a double click. The desktop client gives its double-click to the source too |
| Relative mouse type | a tap moves the pointer there; **the picture is a touchpad** | One finger moves the pointer, a long press and a move drags | The source changes the length of each step. After some steps, the box cannot know the place of the pointer |
| Forced power-off and reset | in the app; **only on the admin page** | The engine sends only `wake` and `press` | As on the desktop (D75) |
| Picture size | one for the app; **one for each box** | The old choice stays the default | As the profiles of the desktop client |

## D230 — The sound track of a recording has no holes (2026-12-31)

The box sends no sound while its source is silent. In a recording, the sound track then started at the first sound. Players take the time from the sound. The MediaPlayer of Android 15 went to the first sound at once: with sound from 12 seconds on, its position after one second was 12.9 seconds. The pictures before that did not show.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Fix | a player with its own clock; sound that the box always sends; **silence in the file where no sound comes** | The same file plays from its first picture (0.9 seconds after one second) | The person selects the player. Constant sound costs the network and the processor of the box |
| Place | the recorder of the apps; **the writer (`mkv.rs`)** | The Android app, the desktop client and the recordings of the box have it | All three use one writer (D227) |
| Silence | sound made by an encoder; **the Opus packet without data (3 bytes)** | 9 bytes in the file for 20 ms, 1.6 MB for one hour | No encoder is necessary |
| Sound that comes late | silence at once; **silence after one second** | Sound can be one second later than its picture and keeps its time | Packets of sound come in groups |
| A very long hole | fill all of it; **no silence for a hole of more than one hour** | A time that makes no sense does not fill the disk | A box can send any time |

## D231 — An app for iPhone and iPad, with the engine of the Android app (2026-12-31)

The Android app had its engine and the Java interface in one crate. An iOS app needs the same rules for boxes, certificates, the stream and the fingers.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Engine | a copy; a new one in Swift; **one crate for both** | `crates/tapkvm-mobile`. `android/` and `ios/` have only the way to the system | A correction comes to both apps, and the tests run on each computer |
| Screens | one toolkit for all; **SwiftUI** | The names, the order and the functions of the Android app (D229) | Text fields, sheets and VoiceOver come from iOS (as D166 for Android) |
| From Swift to Rust | a generated interface; **five C functions** | One of them takes the name of a call and JSON | No generator in the build. A test compares the header with the code |
| Systems | the newest only; **iOS and iPadOS 18 and later** | iPhone and iPad in one app | No upper limit: a later iOS runs it too |
| Search for boxes | the search of the engine; **Bonjour of iOS** | Swift gives the results to the engine | Multicast in an app needs a permission from Apple |
| Recordings in Photos | Matroska; **MP4 with a copy of the picture and AAC sound** | The app deletes its own file only when Photos has the movie | Photos and the players of iOS do not take Matroska |
| Video | software only; **VideoToolbox, then software** | *Automatic* uses the hardware, as the desktop client on a Mac. The same switch in the settings (D215) | Less heat, and the battery lasts longer |
| Release | an unsigned file on GitHub; **only the source and the build** | docs/IOS.md tells how to build, sign and send the app to Apple | No iPhone starts an app without a signature |
| CI | a job of its own; **steps in the job of the macOS app** | GitHub tests the app in the simulator and builds it for devices | One Mac from GitHub is sufficient. The release waits for that job already |

## D232 — The apps open a box at the start, and a tablet can be a kiosk (2026-12-31)

A phone or tablet beside a rack often shows only one box. Before, the person opened the app and tapped the box after each start. The app also asked for a name and a password where a pairing code is sufficient.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Which box is the default | the last one that was open; **one that the person selects** | *Open at start* in its menu, or *Settings*, *Default box* | A start always does the same |
| How the app knows the box | by its address; **by its certificate** | A new address changes nothing | Routers give new addresses (D192) |
| Control at the start | take it; **only show the box** | *Take control* is one tap | A touch by accident does nothing on the source, and no other person loses control |
| Start after boot on Android | a service that is always on; **a start after the boot message** | It needs *Display over other apps*, which the person allows | Without that permission, Android does not let an app open its window from the background |
| Kiosk mode on Android | device owner with a set-up by cable; **TapKVM as the Home app** | A second switch. Android asks the person. The entry in the manifest is off until then | It needs no cable and no reset, and the person can change it back |
| A stream that ended on a kiosk | wait for *Reconnect*; **open it again after 30 seconds** | Only in kiosk mode | Nobody is there to tap |
| Updates on a kiosk | when no box is open; **at night, between 3 and 5** | Not during a recording | A kiosk always has a box open |
| iPhone and iPad | **the default box when the app opens** | No start after boot | iOS lets no app start by itself. *Guided Access* of iOS keeps one app open |
| Sign-in to a saved box | name and password first; **the pairing code first** | The sixth digit signs in. *Use a password* has the old form | Six digits, and no password on the phone. The code goes only to the certificate that the person accepted |

## D233 — A real keyboard and mouse in the apps (2026-12-31)

A tablet, or a computer that runs Android apps, can have a real keyboard and mouse. The app used the mouse as a finger: no pointer movement without a button, and a right click was a left click. *Esc* closed the viewer. Other keys did nothing without the typing field.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Keys | the letters that Android reads; **the places of the keys, down and up** | The keyboard layout of the source applies. A held key stays down | As the desktop client. A French keyboard has other letters in the same places |
| Which keys | all; **all but volume, Back, Home and media keys** | *Esc*, *Tab* and *Enter* go to the source | The person must be able to leave the app |
| Shortcuts | new ones; **Ctrl+Alt+C and Ctrl+Alt+R of the desktop client** | The first takes control, the second gives it back | One set of shortcuts for all clients |
| Mouse | with the rules for fingers (D229); **as a mouse** | Movement, three buttons, drag and wheel | The rules for fingers stay for fingers |
| Lost focus | wait for the key to come up; **no key stays down** | The app tells the box when a sheet opens or another window has the keyboard | A held *Ctrl* on the source changes each next click |

## D234 — A green picture of the video hardware changes to software (2026-12-31)

On a computer that runs Android apps, the video hardware reported no error and showed only green. A picture of zeros in YUV is this green. The change to software (D215) needs an error, so it did not come.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| How to know it | a list of devices; the first pictures; **what the screen shows** | In the first seconds, the app looks at a copy of 32 × 18 pixels | A list is never complete. The decoder itself says that all is well |
| When to change | at the first look; **after two looks one second apart, when all pixels have this one green** | The app says it, and keeps *Software* | A real green picture has other pixels too, or another green |
| Privacy | keep the copy; **only compare it** | The copy stays in memory for that moment | The picture belongs to the source |

## D235 — In the apps, typed text goes out with *Send* (2026-12-31)

The typing field sent each letter while the person typed (D162). On a slow connection, the picture showed the letters late, and the person could not see or correct the text. Suggestions of the phone keyboard change whole words, which made many Backspace keys.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| When the text goes out | each letter at once; **the whole text with *Send*** | One message to the box | The person sees and corrects the text on the phone first |
| *Send* in an empty field | nothing; **Enter** | The usual second step after a text | A console and a sign-in need it |
| Without control | clear the field; **keep the text** | The app says "Take control first." | Nothing must be typed again |
| Backspace on the source | from the empty field; **a key in the bar** | *Backspace* and *Enter* are beside *Tab* | The field is a usual text field now |
| A real keyboard while the field is open | to the source; **into the field** | *Esc* still goes to the source | The person opened the field to type there |

## D236 — The Android app on Chromebooks and computers with Android apps (2026-12-31)

ChromeOS and FydeOS run Android apps in windows, with a keyboard and a mouse or a touchpad. The app was made for phones and tablets.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| The mouse | as ChromeOS changes it; **as it is** | `android.hardware.type.pc` in the manifest, not required | Without it, ChromeOS makes a finger of the mouse and the touchpad before the app gets them |
| Hardware that is missing | the defaults of Android; **no hardware is required** | The camera with autofocus, the touchscreen and Wi-Fi are optional | The camera permission alone means that a camera is required, and the app does not install |
| Side of the viewer | always landscape (D169); **in a window, the shape of the window** | On a phone or tablet in full size, nothing changes | A new side changes the size of the window |
| Relative mouse type with a real mouse | the pointer stops at the edge; **the app captures the mouse** | A click on the picture starts it. Ctrl+Alt+R ends it | A pointer that moves by steps needs movements without an end |
| When it captures | always; **only with a real keyboard** | A tablet with only a mouse keeps the pointer of Android | The shortcut must be there to get the mouse back |
| A touchpad while the app has the mouse | calculate movements from the places of the fingers; **give the capture back** | The pointer of the system moves it | Then its speed and its gestures are those of the system |

## D237 — A held mouse belongs to the source only (2026-12-31)

With the relative mouse type, the window of the desktop client holds the pointer and hides it. The pointer stays where it was, and that is often the button that took control. This button is then *Release control*. A click for the source was a click on this button too, and control ended.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Clicks while the window holds the pointer | to the window and the source; **to the source only** | `hold_input` takes the pointer events before egui gets them | No button of the window can react to a pointer that nobody sees |
| The menus in control | release control first; **keys that free the pointer** | Ctrl+Alt+M frees the pointer, and control stays. A click on the picture holds it again | *Mouse type*, *Macros* and *Power* need control |
| The same keys with an absolute mouse | the client takes them; **they go to the source** | Nothing changes with the absolute type | There is no pointer to free |
| The end of the connection | the pointer stays held; **it is free** | The message needs a click | The window must not ignore this click |

## D238 — The box gives each click a length (2026-12-31)

A tap in the phone apps sends the press and the release of the button at the same moment. On the wire, the press lasts about 1 ms. A source that looks at its mouse less frequently can miss the click.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Where the length comes from | each app; **the box, before the USB port or the adapter** | `Buttons` in the writer thread | It works for each app and for the admin page, also for older apps |
| The length | 10 ms; **40 ms**; 100 ms | A press and a release last 40 ms or more | It is shorter than a click of a hand, and two taps are still a double click |
| What waits | each report; **only a change of the buttons** | Movement and drags have no delay | A drawn pattern must stay smooth |

## D239 — The same gestures in each app (2026-12-31)

The phone apps have gestures for the mouse of the source (D229). A touchpad and the touchscreen of a computer did not have all of them.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Drag with the relative type | after a long press; **also directly after a tap** | Tap, touch again and move | The touchpads of laptops work like this |
| Two fingers on a touchpad, from Android 14 | ignore them; **turn the wheel** | The app reads the movement that Android reports | Android does not report it as a wheel |
| A click of a touchpad that asks for the capture | the capture takes the release; **the release goes to the source** | No button stays down | The touchpad reports places of fingers while it is captured |
| Touchscreens in the desktop client | the first finger is the left button; **the gestures of the phone apps** | `touch.rs`, with the same rules | A tap with two fingers was a left click, and the relative type did not move |
| A touch while the window holds the pointer | to the source only; **to what is under the finger** | *Release control* works with a finger | A screen on a wall can have no keyboard |
| Touchpads in the desktop client | own gestures; **those of the system** | No change | macOS, Windows and Linux make the right button and the wheel of them |

## D240 — The relative mouse type is the default (2026-12-31)

D98 made the absolute type the default. After a new installation, the pointer of a DVR did not move, and only the clicks had an effect. Nothing on the screen gave the reason. This decision replaces the default of D98.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| The default | absolute; **relative**; a question at the setup | A new box works with almost every source | A pointer that does not move looks like a fault. A pointer with acceleration does not |
| Where it is set | the board profile; **the server** | One value for all boards | The type depends on the source, not on the board |
| A box on which nobody selected a type | keeps absolute; **gets relative** | The same rule for old and new boxes | The settings store only what a person selected |
| A type that a person selected | **stays** | No change | It is known to work there |

## D241 — One USB interface for the Pico, as on the Arduino (2026-12-31)

With the absolute mouse type, a DVR took the movement from an Arduino Micro. From a Pico, it took only the clicks. The bytes of the reports were the same. The difference was the USB side: the Arduino has one HID interface with three report IDs, and the Pico had three interfaces.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| The USB side of the Pico | three interfaces; **one interface with report IDs** | `BRIDGE_DESC` in `tapkvm-hid-proto` | It is the layout that the DVR accepted |
| How the two stay equal | a comment; **a test that reads the Arduino sketch** | The test compares each byte | A difference is not visible on a computer, which accepts both |
| The serial protocol | a new version; **no change** | An old Pico works with a new server, and the opposite | Only the USB side is different |
| The USB release number | the same; **2.00** | The source reads the descriptors again | Some systems keep the descriptors of a device that they know |

The own USB port of a board (D44) keeps its two interfaces.

## D242 — The Wi-Fi repair restarts only a box that needs Wi-Fi (2026-12-31)

The self-repair (D61) restarted the device when the Wi-Fi chip gave no answer for 5 minutes. It did this also on a box that has no Wi-Fi, and on a box that works through a cable. Such a box could restart three times a day.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| A box without Wi-Fi | repair it; **leave it alone** | The repair starts only after the chip answered one time on this box | There is nothing to repair |
| How the box knows it | the board profile; **a mark on the disk** (`netd-wifi-seen`) | It stays after a restart | A chip that is dead after a start is repaired too |
| The chip is dead, but another network works | restart; **no restart** | One message in the log | A restart cuts off the persons who use the box |
| Which networks count | the cables of NetworkManager; **each default route that is not on the Wi-Fi interface** | IPv4 and IPv6, also from other programs | Some systems set up the cable without NetworkManager |

The same check decides if the setup hotspot starts. Before, a cable that another program managed did not count.

## D243 — The Android app asks to install its updates before it needs to (2026-12-31)

Android lets an app install an APK only when a person turned on *Install unknown apps* for it. The app opened that page only from *Check for updates* (D171), and the person then had to select the button again. The permissions page (D228) did not show it, and automatic updates did not start.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Where to ask | only at an update; **on the permissions page too** | *Install updates* is on the page of the first start and in *Settings → Permissions* | Automatic updates are on by default, and they need it |
| After the answer | the person selects *Check for updates* again; **the update continues** | The downloaded APK stays until then | A second press looks like a fault |
| An update that the app found by itself | open the page of Android; **only a message** | It says where to allow the installs | A page that opens by itself looks like an attack |

## D244 — The Android app sees wrong colours and keeps the video hardware (2026-12-31)

On a computer with FydeOS, the picture of the video hardware was sharp, but green and magenta. The brightness was right. The colours came from the start of the picture, where the brightness is: the system did not use the place that the decoder gave. D234 looked for one green on the full screen, thus it did not see this. This decision replaces D234.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| How to know it | a list of decoders; **compare the screen with the stream** | The app decodes a keyframe in software and compares its colours with 32 × 18 pixels of the screen | It works for each decoder, graphics chip and version of Android, also for later ones |
| When it counts | one look; **two looks, each with a new keyframe** | One new scene between the two changes nothing | The picture moves on while the app looks |
| What then | software; **the picture from the memory of the decoder** | Android says where each part of the picture is (`image-data`). The app converts and draws it. If the colours stay wrong, software | The video hardware does the most work still |
| Other devices | memory for all; **only where the colours are wrong** | All others keep the direct way to the screen | It costs no copy. A wrong answer of the check costs only one copy of each picture |
| Later starts | check each time; **remember it for this version of Android** | The setting has the build of Android | An update can repair the decoder |
| The known decoder | wait for the check; **start in memory** | `c2.mojo-legacy.avc.decoder` | No green in the first seconds |
| iPhone, iPad and Mac | the same check; **none** | VideoToolbox gives finished colours, or the address of each part | The fault cannot occur there |

## D245 — The remote mouse goes no faster than the source takes it (2027-01-01)

A Pico has room for 32 bytes from the serial line, and USB takes one report each millisecond. The server sent a long movement faster, thus a part of it was lost. A CH9329 at 9600 baud takes about 74 movements each second. The older ones waited in a line, and the pointer came after the hand.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Speed to a bridge | as fast as the line; **one report each millisecond** | The server waits between the reports | The firmware of 1.7.0 and before also gets each movement |
| Speed in the bridge | wait in the loop; **a queue of 256 reports** | The program reads the serial line in each round | Nothing gets lost while the source is busy |
| A slow adapter | all positions; **the newest one** | A movement that waits gives way to the next one. Direct movements add up | The pointer stays with the hand |
| Drags and clicks | the same; **each report stays** | A pressed button, a release, the wheel and keys are never left out | A drawn pattern needs each point |

## D246 — A bridge that knows the server, and a USB device for computers (2027-01-01)

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| A broken link | the key stays down; **the bridge releases it** | The server says each second that it is there (`0x11`). After 3 seconds without a frame, the bridge releases all keys and buttons | A key that stays down can do harm on a DVR |
| Older parts | protocol version 2; **version 1** | An older bridge ignores the new frame. A new bridge without that frame waits as before | Each side can be updated alone |
| One-way wiring | ask for an answer; **no answer necessary** | The server only sends | Many adapters have no wire back |
| The keyboard for a BIOS | for all; **a setting, off by default** (`kvm.usb_layout`) | *Computer* has a boot keyboard, 5 mouse buttons, all keys and media keys. *Device* has the same bytes as before | Some DVRs ignore the movement of a mouse on its own interface (D241) |
| Where the setting is | in the bridge; **in the server** | The bridge starts again with the layout that the server wants | One place, and one firmware file for each board |
| A source that sleeps | nothing; **a key or a button wakes it** (*Computer*) | The source must permit it. The key that wakes it is not typed | A person expects that from a keyboard |
| A program that hangs | nothing; **the watchdog of the chip** | The board starts again after 1 second | Nobody is there to unplug it |
| Clicks that a Linux computer ignores | another adapter; **a setting** (`kvm.split_clicks`) | With an absolute mouse, the buttons and the wheel come from the relative one | The movement stays exact |

## D247 — TapKVM listens to a CH9329 (2027-01-01)

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| The answers of the module | thrown away; **read** | A refused command shows its reason, until the module takes the next one | A wrong speed or a bad wire is easy to see |
| The speed | a tool of the manufacturer; **TapKVM changes it** | It reads the 50 bytes of settings, changes only the speed, and starts the module again | 57600 baud is six times as fast as 9600 |
| When the speed counts | after the reset; **ask the module** | TapKVM asks at the new speed. With no answer, it says to unplug the module | The documents do not agree on this |
| 115200 baud | hide it; **a warning** | The page says that the module needs 5 V for it | The data sheet does not permit it at 3.3 V |

## D248 — A Pico gets its firmware from the box, and only signed firmware (2027-01-01)

The Pico is in the USB port of the HDMI source, which nobody has to trust. An update must not need the BOOTSEL button. The source must never be able to change the program of the Pico.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Way of the update | USB; **the serial wires** | The Pico takes no update, reset or BOOTSEL command from USB. The tests send wrong and unknown USB requests | The source has the USB port |
| Who checks the firmware | the server; **a starter program on the Pico** | The first 128 kB of the flash have the starter. It runs only firmware with a signature of the release key, for its chip. No update writes to this part | Without a valid start of the flash, the chip shows its USB drive to the source |
| USB in an update | stays on; **off** | The firmware releases all keys and buttons, then the board starts again. The starter never switches USB on | The source sees only a device that goes away |
| Older firmware | allowed; **refused** | The starter compares the versions | An old signature must not bring back an old fault |
| A power cut or a broken transfer | write over the old firmware; **two places** | The new firmware goes to the free place. The old one goes only after the new one is read back and checked | One of the two always runs |
| The transfer | as it comes; **a handshake with random values, and numbered blocks** | The board confirms each block. A recording of an earlier update does nothing | Wires can have faults |
| One-way wiring | send without an answer; **refuse** | A message names the wire that is necessary | Without an answer, nobody knows if it works |
| Where the firmware comes from | upload; **the server package** | No file, path or address. It needs `security.manage` and a confirmed session, and it goes to the audit trail | One source that the release signs |
| When it starts | by itself; **only after a click** | Not while somebody has control | The keyboard of the source goes away for some seconds |
| The version on the Pico | ask each time; **one time after the board answers** | The page then says if an update is there | The question does nothing to the source |
| The end of an update | ask for the version at once; **a ping until the firmware answers** | After a start, the starter listens for 0.1 seconds, and a question holds it for 30 seconds. It ignores a ping | Found on a real Pico: the update was complete, and the server reported a failure |
| BOOTSEL without the button | a fixed USB ID; **a new random value** | The Pico shows a random value on its USB port. The server reads the value from its own USB port and sends it over the serial wires, in 30 seconds | A Pico in the source shows the value to the source, and not to the box |

**The limit of the BOOTSEL proof:** it proves that this box sees the value. A second device that reads the value from the Pico, and shows it to the box at the same time, can copy it. This needs hands on both devices, and a person there can also press the button.

The fuses of the Pico 2 are not used. They are permanent, and a person with the board can always load another program with the button.

## D249 — A second way for the pictures of the video hardware (2027-01-01)

On a computer that runs Android apps, the video hardware worked with its pictures in memory, and gave none to the surface. The app changed to software after 1 second.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| No picture on the surface | software; **the pictures from memory first** | Software comes only after both ways fail. The app remembers the way that works | The hardware is not the fault |
| What the user sees | only the choice; **also the decoder in use** | *Video decoding* has the line *In use now*, with the reason, in each app | After a fault, *Hardware* stays selected |

## D250 — The apps also ask for an answer to themselves (2027-01-01)

Some systems do not give the apps the answers that go to the whole network (multicast). FydeOS is one of them. The list *On this network* stayed empty.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| The question | a different protocol; **mDNS with an answer to one device** | The app sends the same question from a normal port. A box then answers to that port (RFC 6762, section 6.7) | Each box already answers so, also an older one |
| The search as before | replace it; **keep it, and add this one** | Both lists become one | No change where the search works |

## D251 — Sound at the rate of the source (2027-01-01)

A DVR sent sound with 32000 samples a second. The box recorded it as 48000. A third of the sound was missing, and the rest was too high.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| The rate | always 48000; **ask the HDMI receiver** | The box records at 32000 to 192000 and converts to 48000. It follows a change of the source | The sound card of the receiver cannot know it |
| A rate that the sound card refuses | no sound; **continue without the rate** | It works as before this decision, until the source has another rate | A wrong answer of a driver must not cost the sound |
| Silence | "active"; **say it** | The dashboard tells sound from silence after 5 seconds, and shows the rate | "Active" does not tell why it is quiet |
| Protected video (HDCP) | a guess; **the answer of the receiver** | A C790 says if the video is protected. TapKVM shows the reason and does not remove the protection | The capture boards do not have the keys, and a copy protection is not ours to open |

## D252 — The setup hotspot opens its page on each phone (2027-01-01)

A phone asks known addresses to find out if a network has a sign-in page. The name service of the hotspot refused some of these questions (IPv6 and HTTPS records), and some phones then stopped.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Questions that are not for an IPv4 address | refuse; **an empty answer** | Each question gets an answer at once, without a name server behind it | A phone takes "no such record" and goes on |
| The redirect to the page | permanent; **temporary** | The phone does not remember it after the setup | The same address must work on the internet later |
| The address in the texts | an IP address; **`http://tapkvm.setup`** | A person reads a name if the page does not open by itself | Nobody remembers an IP address |

`scripts/lib/test-captive.sh` asks a real dnsmasq the questions of phones and computers.

## D253 — The test of the adapter names the fault (2027-01-01)

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| No answer | "no answer"; **look for the cause** | The test asks two times. It also tries the other adapter and the usual speeds, and says which one answers | Most faults are a wrong choice on the page |
| The own question comes back | noise; **a fault** | The message says that the two signal wires touch each other | The page can name this fault for sure |
| An adapter that answered before | one-way wiring; **a fault** | The page says that the adapter was there and is silent now | A wire came off |
| Control without an answer | refuse; **permit** | Keys and mouse still go out | One-way wiring is a correct setup (D201) |
| The serial pins of a Raspberry Pi 5 and 500 | by hand; **`setup-pi.sh --serial-adapter`** | It switches on the port on pins 8 and 10. Bluetooth stays on | These models have a different port |

## D254 — The relative mouse of a Pico has its own USB interface (2027-01-01)

With the one interface of D241, a DVR took the movement of the relative mouse and ignored its clicks. Linux before 4.18 makes one input device of each interface. Two mice on it have the left button two times, and the second one gets another number (`BTN_SIDE`). The relative mouse is the second one.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| The USB side for *Relative* | the relative mouse first in the list; **three interfaces, as before D241** | `LAYOUT_RELATIVE` | The clicks and the movement worked with it on that DVR |
| The USB side for *Absolute* | the same; **one interface (D241)** | `LAYOUT_DEVICE`, no change | A DVR took the absolute movement only like this |
| Who selects it | a setting; **the mouse type** | The server says the layout each second (D246). After a change, the Pico starts again | Nobody has to know what an interface is |
| After power-on | the layout for *Absolute*; **for *Relative*** | No second start with the default type | D240 |
| The Arduino | the same change; **no change** | With such a DVR, select *Absolute* | Its USB side is fixed when it starts |

## D255 — The Android app can leave the mouse free (2027-01-01)

With the relative type, a click on the picture captures a real mouse (D236). Over VNC, the person sees the pointer of VNC, and this one moves on. It is not at the place of the pointer of the source, and it cannot select *Release*.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| How the app knows of VNC | a guess from the mouse events; **a switch**, *Capture the mouse* | On by default, stored on the device | Android does not say it, and a wrong guess harms a real mouse |
| A free mouse with the relative type | movements; **places** | The box moves the pointer to the place, as for the admin page | The two pointers stay together |
| The keyboard | Ctrl+Alt+R only; **Ctrl+Alt+M too** | It changes the switch, and control stays | The desktop client uses the same keys |
| iPhone and iPad | the same switch; **no change** | | The app does not capture the mouse there |

## D256 — Sound stays whole on a link that is late now and then (2027-01-01)

The queue between the network and the sound card became 10 ms shorter each 10 seconds until it ran dry (D134). Then it became longer, and the same started again. On a link with short delays, the sound broke about one time in a minute. The desktop client also cut the sound or added silence for each late packet, although the next packets were in step again.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| The length of the queue | a fixed longer queue; **remember the length that ran dry** | For 5 minutes, the queue does not become that short again. After a second dropout soon, it keeps the longer length | A good link keeps its short delay |
| When to correct the sound | each packet; **after 25 packets in a row (half a second)** | The smallest gap of these packets counts. A gap of more than 1 second is corrected at once | A late packet is not a fault of the clocks |
| Silence that waits to play | not counted; **counted** | One correction for one gap | Before, the next packet asked for the same silence again |

The queue is in `tapkvm-proto`, thus all apps have the change. Simulations of 5 and 10 minutes guard it.

## D257 — The menu of an open box fits on one screen (2027-01-01)

On a phone, *More* was a list of 20 rows, about 1600 dp high. The screen of a phone has about 800 dp.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| The form | pages with tabs; shorter rows; **tiles for actions, rows for settings** | *Control*, *Picture and connection*, *Settings of this box* | Each function stays one tap away |
| The value of a setting | under its name; **at the end of the row** | It goes under the name if the row has no room | One line for each setting |
| Large text and small windows | the same grid; **fewer tiles in a row** | 2 to 8 in a row, and the menu scrolls | A name is never cut |
| The names | new short names; **the names of the desktop client** | No change | The apps stay the same |

A test on each screen size checks that all functions are there and that the menu stays low.

## D258 — The dashboard shows the copy protection, without a switch (2027-01-01)

The question was if a setting can ask the source to send no HDCP. There is nothing to switch. The Linux driver of the C790 (TC358743) never offers HDCP, and no program can change that. The driver of the RK3588 input keeps it off. In a USB capture card, its own firmware decides.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| A setting | a switch that does nothing; **a line on the dashboard** | *Copy protection* in the card *HDMI input* | The person sees if the source is the cause, and where to change it |
| When to ask the receiver | each second; **3 seconds after the signal locks**, and when the picture becomes black | One question for each lock | Each answer puts a report of about 40 lines into the kernel log |
| Devices that do not tell | hide the line; **say so** | *The capture device does not tell* | An empty place looks like "not protected" |

TapKVM does not remove a protection.

## D259 — The device of a viewer, with consent (2027-01-01)

An admin could not see why a tablet decoded in software. The reason was only on the tablet itself.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Who decides | the admin; **the person at the device** | *Share device details with the box* is off until the person turns it on | It is information about the device of a person |
| What goes out | all that the app knows; **four texts** | The app and its version, the system with model and chip, the decoder in use with the reason, and the limits of the video hardware | It answers the question. Names, addresses and files do not help |
| Who can look | each account that sees the viewers; **the same accounts, after a confirmation** | `users.view` and elevation. The list of viewers only says that there are details | A page that stays open shows no personal data |
| The record | none; **one audit entry for each look** | `viewer.details` has the admin, the account and the name of the device, and no part of the details | Evidence for SOC 2, without a second copy of the data |
| How long | a table in the database; **only in memory** | The box forgets the details when the viewer disconnects, or when the person turns the switch off | Nothing to delete later, and nothing in a backup |

## D260 — The database has a format number, and steps lead from each older one (2027-01-01)

Before, a start made the tables and columns that were missing, without a record of it. Nothing told which version wrote a file, and a change that failed in the middle had no clear end.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Who knows where to start | the server guesses from the tables; **the file itself** | `PRAGMA user_version`. All releases up to 1.7.0 have 0 | The number travels with each copy and each backup |
| The change | one statement after the other; **all steps in one transaction, in RAM** | `db/migrate.rs`, `STEPS`. TapKVM also checks that no row lost the row that it references | A step that fails changes nothing. The file on the disk changes only with the first save |
| A failure | start with an empty database; **do not start** | The updater goes back to the version and the database from before | An empty box has no accounts |
| The old database | only the two saves; **one more copy** | `tapkvm.db.before-update`, only for TapKVM, removed after 30 days | After two saves, the old data was gone. The copy has the accounts of that time, so it does not stay |
| A database of a later version | refuse it; **use it and keep its number** | A step back works without a copy | Each new format must work with the version before. A test proves it |
| The proof | tests with two old versions; **each release that has a different start** | A database of each of 1.0.0, 1.0.10, 1.4.0, 1.5.0, 1.5.1, 1.6.1 and 1.7.0 gets the same tables as a new one | A release without its database in the tests fails the gate |

A released step never changes. A test has the checksum of the tables for each number, so a change without a new step fails.

## D261 — A SOC 2 page, and a test for lost styles (2027-01-01)

The checks named their SOC 2 criteria only in small text in a long list. The evidence was on three pages.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Where | a card on the dashboard; **the first page of *Security checks*** | *SOC 2*: the share of checks that are OK, what needs attention, each criterion, the audit trail and the downloads | The person who does the review finds all in one place |
| A check with two criteria | count it for the first; **count it for both** | The sum of the criteria is higher than the number of checks | Each criterion is complete |
| Who sees what | one permission for the page; **the permission of each part** | The audit trail needs `audit.view`. The access review also needs `users.view` and a confirmation | The page opens no new way to the data |

On *Logs & audit*, the two tabs had no space between them: the style was for links, and the page has buttons. Two tests now compare the style sheet with all templates. Each rule about a tag must fit an element, and each button must have a style. They found the same mistake in *Lynis*, in *Files* and in the QR codes.

## D262 — A stream report each ten seconds, checked on the box (2027-01-01)

The details of D259 say what decodes. They do not say if the stream plays well.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| The consent | a second switch; **the switch of D259** | *Share device details with the box*. The text next to it names the report | One question for one purpose |
| What goes out | the log of the app; **numbers only** | `stream_report`: the speed, the pictures that came, showed and were left out, the decoding time, the longest wait and the sound gaps. No picture and no text | Numbers are easy to check, and they say nothing about the content |
| Where it goes | a service on the internet; **the box only** | Nothing goes to the project or to another server | The box belongs to the owner |
| False numbers | trust the app; **check each report** | The box refuses values that cannot be. It compares the data with what it sent to this viewer. It says how many reports it refused | A viewer can send anything |
| Too many messages | no limit; **one report each 8 seconds, 60 in memory, and 10 changes of the details at once** | More does not count. A message has 64 KB at most, as before | A viewer must not fill the memory |
| What the box does with it | change the quality level; **only show it** | The last minute in words with advice, and the last two minutes in a table | False numbers then harm nobody |
| The way | each connection; **only encrypted ones** | The private network with TLS, and remote access: there, the TLS of the app is inside the tunnel. On the unencrypted link (D62) the apps send nothing, and the box ignores it | It is about the device of a person |

## D263 — The box keeps the diagnostics of a device, and each box has its own switch (2027-01-01)

Most visits to a box are short. The details of D259 and the reports of D262 were only in memory, so nothing was left when an admin looked later. The first report came after ten seconds, and many visits ended before it.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Where the switch is | one for the app; **one for each box** | *Share diagnostics* in the settings of the box, off by default | A person can trust one box and not another |
| The choice of 1.7.1 | use it for all boxes; **ask again** | The old choice does not count | Its text said that the box forgets the details |
| How long (replaces D259 and D262) | only in memory; **the last 10 connections of each device, 30 days at most** | The table `device_reports`, about 5 KB for a connection | A fault of yesterday stays visible, and the table stays small |
| A short connection | keep each one; **keep only the newest one without a report** | Many short visits do not push out the connections that say something | The ten places are for data |
| What stays | each report; **the sums, the faults in words and the last 12 reports** | No picture, no address and no keystrokes | It answers what was wrong |
| The end of the consent | only stop; **stop and delete** | The box deletes the connections when the person turns the switch off. Without a connection, it deletes them at the next one: each stream says if sharing is off | The person decides, also later |
| Apps of 1.7.1 | keep their details too; **only show them live** | `client_info` has the field `keep`, which only newer apps send | Their text promised it |
| Who can look | `users.view`; **`users.view` and a confirmation** | *Clients & users*, *Devices*, *Diagnostics*. The audit trail has `device.reports` for each look, and `device.reports_deleted` | As D259 |
| The first report | after ten seconds; **after six** | Then one each ten seconds | It includes the change to software, which comes sooner now |

**The video hardware has about 5 seconds.** A phone with two ways through memory needed about 7 seconds until software started: one second for the first decoder to open, two seconds for each way, and the waits for a keyframe. Now all ways together have 4 seconds for the first picture, and software starts with the next keyframe. The first way keeps its two seconds, so hardware that only starts slowly is still used.

The live preview of the admin page has no device, so its details are never kept.

## D264 — A drag with a touchpad keeps its button (2027-01-01)

On a Chromebook with FydeOS, a click with the touchpad worked in the Android app, and a drag did not. A drag with a finger on a touchscreen worked. The app read the button from each event of Android, and one without a button was a release, or a scroll with two fingers (D239).

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| A movement that does not say its button | a release; **the button stays down until Android says that the press ended** | The drag goes on | Android sends a separate event for the release |
| A press without a button, and then a movement with one | a scroll, as before; **a drag from the place of the press** | The wheel does not turn | Two fingers that scroll never have a button |
| When the app captures the mouse (D236) | at the press; **after the release** | The first drag moves the pointer as a free mouse | A new owner of the mouse ends the press in the middle |

## D265 — The app asks the video hardware for less if it refuses (2027-01-01)

The diagnostics of a tablet with a Spreadtrum T618 (D263) said that its decoder failed in `configure`, before the first picture. The app used software. The decoders of Samsung, MediaTek and FydeOS took the same setup.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| What to ask for | nothing extra for anyone; a list of chips; **three setups, each with fewer values** | First all values, then without the low delay and the priority, then the size alone | A good decoder keeps the low delay, and no list has all chips |
| Between two tries | the same decoder; **a new one** | It is closed and opened again | After an error, Android permits no second setup |
| What the person sees | nothing; **the number of the setup in *Statistics* and in the diagnostics** | For example "setup 2 of 3" | It shows which value was the cause |
| A device with more than one video hardware | the first one only; **each one in turn** | The ones with a low delay come first. Software plays after the last one, or after about 4 seconds of tries | A second decoder of the maker can work where the first one fails |
| A decoder that Android cannot describe | no hardware at all; **leave out that one** | The others stay | One fault of a maker does not decide for the device |
| A size that 16 does not divide | not supported; **ask again with the next size that it divides** | 1080 lines become 1088 for the question only | Some decoders answer no to 1080 and play it |
| A slow measurement of the maker | no hardware; **720p at 30 stays possible** | The engine sees if the pictures come late | The number is often from another task |

## D266 — The admin page sets the number of viewers (2027-01-01)

The limit of six was only in the config file, and a change needed a restart. A seventh device read "server full".

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Where | the config file only; **Settings → Video, below the uplink budget** | `server.max_viewers`, 1 to 100. The config file counts until the page sets it | More viewers need more budget, so the two are together |
| When it counts | after a restart; **from the next viewer on** | Nobody loses the picture for it | A restart stops the stream for all |
| A lower number than now | send viewers away; **they stay** | The next one is refused | The person did not ask to disconnect anyone |
| The default | more than six; **six** | As before | A small board on Wi-Fi has no room for more |

## D267 — *Video decoding* is beside the picture in each app (2027-01-01)

The phone apps had it in *More*, while the stream shows. The desktop client had it only in the preferences.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Where in the desktop client | the preferences only; **View → Video decoding too** | The same three values, and the line *In use now* | A person changes it when the picture is wrong, and sees the result at once |
| One value for all boxes or one for each box | for each box; **for this computer** | As in the phone apps | It depends on the graphics chip, not on the box |

## D268 — Each app tests that its texts and icons stand out (2027-01-01)

In full screen, the bar of the Android app had black icons on a dark bar. The bar is a little see-through, and Android finds the colour of the icons only for a colour of the theme. No test looked at colours.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| What to test | this bar; **each screen in the dark and the light theme** | A contrast of 3 or more, as WCAG counts it, for each text and icon that is on | The next mistake is in another place |
| How | by eye; **the pixels on Android, the painted colours in the desktop client, the palette on iOS** | The desktop client had pale colours in the light theme too, in the status bar | A person looks at one theme |
| Colours with a fixed value | keep them; **the colours of the theme** | Only what is on the black of the picture stays fixed | They do not follow the theme |

## D269 — A second way to the video hardware of a PC (2027-01-02)

A laptop with Windows 11 decoded in software, with *Hardware* selected. Its driver has no Vulkan Video, and that was the only way of the desktop client. Most chips from before about 2020 have a decoder and no Vulkan Video.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| The second way on Windows | the libraries of each maker. **the H.264 decoder of Windows with Direct3D 11** | Each driver of the makers gives its decoder to Windows | One interface for Intel, AMD, NVIDIA and ARM |
| The second way on Linux | the libraries of each maker. **VA-API** | Intel and AMD have it since long before 2015 | It is the interface that the server uses too |
| How the client gets the libraries | link them. **look for them when the decoder opens** | The app starts on a system without them | As for Vulkan and VideoToolbox |
| Who knows the earlier pictures | a library for it. **a file of our own (`slices.rs`)** | It reads whole pictures with I and P slices, which the encoders of a box make. All else is software | The library in use does not give this part to others. FFmpeg is large, and its license is different |
| ARM boards with Linux | software only. **V4L2 as the third way** | The driver of the board reads the stream itself, and one picture comes for each access unit. `v4l2.rs` has the steps and `v4l2_sys.rs` the calls of the kernel | Many boards have a decoder there, and no Vulkan Video or VA-API |
| Which way is first | the older one. **Vulkan Video** | No change for a computer where it works | It had months of use |
| A list of good chips | in the code. **only in the guide** | The test with real pictures decides | A list is wrong with each new chip |
| *Automatic* on Windows | hardware. **software, as before** | A person selects *Hardware* | The decoder of Windows needs use on more computers first |
| The server | a new encoder. **no change of the encoders** | NVENC, VA-API and Quick Sync serve the same chips | A Radeon with no encoder now says so, and the page shows the name of each chip |
| The report (D262) | as before. **the graphics chips and the time to decode too** | The report of the laptop did not say which chip it has | Without the name, the cause needed a person at the device |

The list of chips has these sources:

- For Intel, the README of `intel/media-driver`.
- For AMD, the tables of the Linux kernel: `apu-asic-info`, `dgpu-asic-info`, and the codec tables of the driver `amdgpu`. The notes for Adrenalin 22.11.2 name the drivers for Windows.
- For NVIDIA, its [support matrix](https://developer.nvidia.com/video-encode-and-decode-gpu-support-matrix-new) for encoders and decoders.

## D270 — The tunnel starts only if the kernel blocks the network (2027-01-02)

Cloudflare sets the routes of a tunnel. Thus somebody who takes over Cloudflare, or the account of the owner, can tell `cloudflared` to connect to each address. The unit of the tunnel refuses this: the kernel blocks each address that is not a tunnel server or resolver of Cloudflare (D196). An audit of all guards of the tunnel found one gap. The block needs cgroup BPF in the kernel. Without it, systemd writes one warning and starts the unit with no block.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| A kernel without the block | a warning. **the tunnel does not start** | `ExecStartPre` runs `tapkvm-server tunnel-guard` before `cloudflared` | The devices on the network of the owner are more important than remote access |
| How it checks | read the version or the settings of the kernel. **send one packet to the device itself** | The same sandbox must refuse it | It tests the block, not a sign of it |
| When remote access is turned on | keep it on and show the log. **an error, and no token stays** | The admin page shows the reason | "On" must mean that it can work |
| An older program after a rollback | stop the tunnel. **start it as before** | The program does not know the command, and its exit code is 2 | A person away from home must not lose the access |
| Who sees what Cloudflare tells the tunnel | nobody. **the server looks at the routes every 3 minutes** | A route that is not from TapKVM gives an alert, a line in the log and an entry in the audit trail (`tunnel.foreign_route`), also when the route goes away. The database keeps the routes, so a restart does not tell them again | It can be the first sign that somebody else uses the account. The kernel blocks the route in any case |
| A network of its own for `cloudflared` | a virtual network with address translation. **no** | The unit has namespaces, a filter for system calls, and limits for memory and processes, as a container has | The translation can disturb the setup hotspot and the firewall of the owner. It blocks no more addresses |

What stays: a service can listen on a Unix socket with an abstract name, which has no file. The sandbox cannot hide such a socket. `cloudflared` speaks only HTTP or a plain stream to it, as a user with no rights. TapKVM has no such socket.

The rest of the audit found no gap. In the tunnel, the box serves only the routes of the apps (D174). The admin page needs the switch and a session from an app (D185). Cloudflare carries only encrypted bytes, and the apps pin the certificate of the box. The video details and the stream reports of the apps (D259, D262) go through the same encrypted connection.

**Logs.** The server writes each graphics chip with its driver, and why a chip does not encode. It also writes why the listener of the unencrypted stream ended. The desktop client writes each connection and why it ended, with `RUST_LOG=info`. Details of a viewer's device are not in the log: an admin must confirm to see them (D259).

## D271 — Two protections are on from the start on a new device (2027-01-02)

A Lynis scan of a real box showed protections that TapKVM offers only with *Fix* (D102). Two of them stop no function of TapKVM or of the system. The installer now turns them on, one time, with the security tools (D121).

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Which are on from the start | none, all. **Kernel protections and unused network protocols** | `sysctl_harden` and `protocols_off` | They close old ways into the kernel, and nothing in TapKVM uses them |
| The SSH settings | on. **a choice of the admin** | *Fix* stays | They stop port forwarding, which people use to reach another device |
| The banner, the file mask and auditd | on. **a choice of the admin** | *Fix* stays | They change the system for all its users. auditd writes to the SD card all the time |
| A device that has TapKVM already | change it too. **no change** | *Security checks* offers them | An update must not change a setting that an admin knows |
| Who does not want it | no way. **`--no-security-tools`** | The same option as for the tools | One option for all that the installer adds for security |

The other suggestions of the scan stay as D189 decided.

## D272 — Long lists of the admin page have pages (2027-01-02)

The log and the audit trail grew with each *Load older* into one long list. The list of system updates stopped at 200 rows and did not say so. A folder with thousands of files made the page slow.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| How a person goes through a long list | one list that grows. **pages** | *Newer* and *Older* for the log and the audit trail, *Previous* and *Next* for the others | The page stays fast, and the position is clear ("101–200 of 300") |
| Where the rows come from | the browser for all. **the server for each list without a natural limit** | The log, the audit trail, folders and recordings come one page at a time (`offset`, `limit`, and the `total`). The server gives 200 rows, or at most 1000 | A folder can have a hundred thousand files. Accounts, devices, packages and backups are short enough to come whole |
| Which lists | each table. **each list that can grow** | The log, the audit trail, files, accounts, devices, sessions, viewers, packages, backups, alerts, banned addresses and more. A test asks for pages, or for a reason, for each new table | A short table needs no bar, and the bar does not show for it |
| Live events on an older page | move the rows. **keep them still** | New events wait on the first page | A person who reads must not lose the line |

## D273 — The dashboard shows the state of the other pages (2027-01-02)

The dashboard showed the picture, the sound and the hardware. The security checks, updates, backups, jobs and the tunnel came later, each on its own page. A person had to open eight pages to see that all is well.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Where the data comes from | a new route with all of it. **the routes of the pages** | No new route, and each keeps its permission | One more route is one more place for a mistake in the permissions |
| What an account sees | empty cards. **only the cards of its permissions** | The browser does not ask for the others | The server refuses them in any case |
| How often | every 5 seconds as the graphs. **each minute, and the security checks once for each visit** | Little work for a small board | The checks ask the whole system |
| An idle sign-in | each load keeps it. **the loads do not count** | The sign-in still ends | An open dashboard must not keep an admin signed in |

## D274 — The iPad app captures a real mouse (2027-01-02)

With the relative mouse type, the pointer of an iPad stopped at the edge of the screen. The Android app and the desktop app capture the mouse. All apps must have the same functions.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Where the movements come from | the pointer of iPadOS. **Game Controller, while iPadOS locks the pointer** | Each movement goes out, also at the edge | It is the interface of Apple for this |
| How the app asks for the lock | a new first view controller. **an answer in the class of the one from SwiftUI** | No change in the views | SwiftUI has no setting for it |
| When | with control. **after a click on the picture, and only with a real keyboard** | As on Android (D236) | Without a keyboard, a person cannot get the mouse back |
| iPadOS refuses the lock | an error. **the pointer moves as before** | Works in a small window | iPadOS locks it only for an app that fills the screen |

## D275 — The firmware of a Pico from the newest release (2027-01-02)

TapKVM could install only the firmware that its own package has (D248). A person with a new firmware release had to update the server first. A damaged installation had no *Reinstall*.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Where the file comes from | an upload. an address. **the newest release in the repository of the server updates** | One setting for both | Each free field is a way for a wrong file |
| Who selects the file | a list of boards. **the Pico says which chip it has** | No wrong choice. A W model takes the same file | The chip is in the answer of the Pico (D248) |
| What TapKVM checks | only the checksum. **the signed list, the chip, the version, and the signature of the firmware** | A wrong file never goes to the Pico | The Pico checks the signature too, but only after the transfer |
| An older version | allow it with a question. **refuse it** | As before | The starter program refuses it in any case |
| When | by itself at night. **only after a click and a confirmation** | The keyboard does not stop by surprise | The source sees it go away for a moment |
| Who downloads | the root helper. **the server itself, as for the client downloads** | No new right for the root helper | The file goes only to the serial port |

## D276 — One script for a release that the PC builds (2027-01-02)

The releases 1.7.2 to 1.8.0 came from the PC and the Mac of the owner, because the builds at GitHub need hours. The scripts for this were outside the repository, each with one version in it. Nobody else could use them, and no test covered them.

| Question | Options (chosen in bold) | Result | Reason |
|---|---|---|---|
| Where the steps are | notes. **`scripts/release-here.sh`, on top of the scripts of D214** | One command for the release | The checks of the drafts and the tags exist only once |
| After a fault | start again. **go on at the step that failed** | A late fault costs minutes | The long steps have their result already |
| The tests on macOS | with the disk image, after the tag. **before something goes to GitHub** | A fault of macOS only needs no new version | In 1.8.0, a test failed there after the tag was public |
| What is public | all at the end. **only with `--publish`** | The script stops at the good drafts | A person can test the files first |
| The files that only GitHub makes | build them here. **take three files, then stop the build** | No change in the workflow | The owner wants the setup programs and the signature of the Android app from GitHub |
| A device | commands by hand. **`scripts/update-device.sh`, only for a public release** | The server and the Pico in one step | It checks the signature, and the Pico waits until the server runs |
