# AGENTS.md — start here (coding agents and new developers)

TapKVM = HDMI → Wi-Fi streamer.
- **Pi box:** Raspberry Pi with a C790/TC358743 capture board runs `tapkvm-server` (Rust): capture via `gst-launch` subprocesses, auth, RAM SQLite, web admin GUI, root helper `netd`.
- **Viewers:** native Rust `tapkvm-client`.

This file is the compact map; follow links only when a task needs them.

## Setup and commands
```bash
scripts/bootstrap.sh --yes          # once per machine (Windows: scripts\bootstrap.ps1 -Yes). Logs to logs/
source scripts/rust-env.sh          # every new shell: project-local Rust 1.100.1 (.rust/)
scripts/check.sh                    # THE gate before any commit: fmt, clippy -D warnings, tests, scripts, CSS
scripts/check.sh --quick            # fmt + tests (fast inner loop)
scripts/check.sh --e2e              # + Docker end-to-end suite (121 checks, ~4 min)
scripts/dev-server.sh               # local server: https://localhost:8443, http://127.0.0.1:8081 (dev), creds in .dev/
scripts/doctor.sh                   # what's missing on this machine
```
**Run a single test:** `cargo test -p tapkvm-server quality::` (name filter).

**Where tests live:**
- unit tests are next to the code (`#[cfg(test)] mod tests`);
- server integration suites are in `crates/tapkvm-server/src/tests/`:
  - `api.rs`: router + `Http` helper;
  - `stream.rs`: real WebSocket;
  - `supervisor.rs`: fake `gst-launch-1.0`.

Every bug fix gets a regression test there.

**Release builds:**
- `scripts/build-all.sh` → `dist/<target>/`
- Pi Zero W target: `arm-unknown-linux-musleabihf`; all targets per board: `docs/HARDWARE.md`

## Map (where things are)
| Need | Go to |
|---|---|
| Why something is the way it is | `docs/DECISIONS.md` (D1–D48, every option + choice) |
| Wire protocol / REST API | `docs/PROTOCOL.md`, types in `crates/tapkvm-proto/src/` |
| Module responsibilities | `docs/ARCHITECTURE.md` (module tables) |
| Video stability logic | `crates/tapkvm-server/src/input.rs` (supervisor, recovery ladder, software fallback) |
| Boards, capture devices, encoders | `docs/HARDWARE.md`; detection in `pipeline.rs` (`detect_backend`, `detect_encoder`); test any encoder with `scripts/encoder-test.sh` |
| Is the deployed device OK? | `scripts/pi-smoke.sh <user>@<host>` (health + real viewer session), `scripts/pi-check.sh` on the device (hardware) |
| Quality ladder | `crates/tapkvm-server/src/quality.rs` (pure, unit-tested) |
| Auth / TOTP / elevation | `auth.rs`, `totp.rs`, `api.rs` (`admin()` / `elevated()` guards) |
| DB, flush, audit chain | `db.rs` (RAM SQLite → verified file) |
| Root operations | `netd.rs` (Wi-Fi), `netd_admin.rs` (SSH/users/files/backup/update) via `netctl.rs` |
| Admin CLI | `cli.rs` (clap) → `control.rs` (socket + shared `execute`) |
| Web GUI | `crates/tapkvm-server/web/` (plain JS, Tailwind source `web/src/app.css` → `web/app.css`) |
| Ops features (G-list, D39) | `alerts.rs`, `syslog.rs`, `monitor.rs` (clock/power/backups), `recording.rs`+`mkv.rs`, `api_ops.rs` (recording, `/metrics`, TLS upload, client updates), `diagnose.rs` (HDCP hint), `sdnotify.rs`, `timefix.rs`+`netd_time.rs` (clock, D40) |
| Home Assistant (D43) | `ha.rs` (settings, logins, LAN check), `rtsp.rs` (RTSP/RTP server, Digest), `mqtt.rs` (minimal MQTT client), `ha_mqtt.rs` (discovery, state, commands); tests in `src/tests/ha.rs`, e2e §4c |
| Client | `crates/tapkvm-client/src/` (`net.rs`, `gui.rs`, `headless.rs`, `avsync.rs`, `update.rs`, `png.rs`) |
| Pi install | `scripts/setup-pi.sh`, `deploy/` |
| Docker / e2e | `docker/`, `tests/e2e/e2e.sh` |
| Current state, open work | `docs/HANDOVER.md` |

## Rules (non-negotiable)
1. **`scripts/check.sh` must pass** before you say you're done. Never weaken lints or tests to pass.
2. **Docs are part of done (D37).** Update the doc a change touches. A new design choice gets a `docs/DECISIONS.md` entry listing *all* options and the selection (`Selected by: user|default|agent`; agent = chosen by a coding agent, so the owner can review it).
3. **Record work:**
   - user-visible changes → `CHANGELOG.md` `[Unreleased]`;
   - each work session → `docs/devlog/YYYY-MM-DD.md` (template in `docs/devlog/README.md`);
   - update `docs/HANDOVER.md` when state or open items change.
4. **Stability first:** never block the video path. Capture/encode stays in `gst-launch` subprocesses (D5). New I/O needs timeouts.
5. **Security model:**
   - root work only in `netd`;
   - very serious actions use `elevated()` in `api.rs` and write `audit(...)`;
   - escape all GUI text (`esc()`/`textContent`);
   - no inline JS (strict CSP).
6. **SD-card writes:** nothing writes to disk directly. Use the RAM DB; `db.mark_critical()` for security data (flushed ≤10 s).
7. **Dependencies:** latest *stable* only, via `cargo xtask upgrade-deps`. Project tooling is Rust (`xtask/`), not Python. No OpenSSL, no Node, no CDN (D35). Avoid new C deps.
8. Don't commit `target*/ .rust/ .dev/ logs/* dist/ tools/tailwindcss-*`.

## Gotchas (learned the hard way)
- **Unix socket paths must be < 108 bytes.** Keep `TAPKVM_RUNTIME_DIR` short (`/tmp/tapkvm-dev-$USER`).
- **Killing processes:** `pkill -f "tapkvm-server serve"` also matches *your own shell's* command line. Find PIDs with `ps` in one step, then `kill` in a separate one.
- **DB file vs running server:**
  - a running server owns the DB (lock `tapkvm.lock`), and offline `admin --offline`/`init` are refused;
  - edit through `tapkvm-server admin …` (control socket) instead.
- **Stream handshake:** clients must not send anything before `auth_ok`. Past bug: stats sent before auth → random auth failures.
- **GUI CSS:**
  - after changing classes in `web/*.html|*.js`, run `scripts/build-css.sh` and commit `web/app.css` (check.sh verifies);
  - Tailwind scans *only* the files listed by `@source` in `web/src/app.css` (`source(none)`), so add new GUI files there.
- **Server keep-alive:** the server sends a `ping` right after `auth_ok`. Test helpers and clients must skip or answer pings.
- **authorized_keys:** never rewrite it from parsed keys. Use `add_keys_to_text`/`remove_key_from_text` (they keep unknown lines).
- **Web assets are embedded at compile time** (rust-embed): rebuild the server to see GUI changes.
- **Self-signed TLS:**
  - the in-app browser refuses it, so use the dev HTTP port 8081;
  - clients pin fingerprints (`tapkvm-client add … --trust` only for tests).
- **TOTP replay protection:** each 30 s step is usable once. Tests needing two codes wait for the next step (see `elevate_totp` in `tests/e2e/e2e.sh`).
- **Containers:** no systemd/NetworkManager, so update/restore/Wi-Fi are tested on a Pi only (docs/TESTING.md §4).
- **Real hardware is untested so far.** Treat C790/Wi-Fi/hotspot code paths as unverified (docs/HANDOVER.md).
