# AGENTS.md: start here (coding agents and new developers)

TapKVM shows an HDMI source over the network and controls it (KVM over IP). There are two products, and each has its own version:

- **Server (the box):** `tapkvm-server`, Rust, Linux only. It captures and encodes through `gst-launch-1.0`, and has the accounts, the database in RAM, the admin page and the API. `tapkvm-server netd` is the root helper.
- **Clients:** `tapkvm-client` (a window program for Windows, macOS and Linux), the Android app, and the app for iPhone and iPad. The tests use `tapkvm-test-client`.

At the start of a session, read "Now" and "Priorities" in `docs/HANDOVER.md`. Open the other documents only when the task needs them.

## Map

| Folder | What |
|---|---|
| `crates/tapkvm-server/` | server, root helper, admin command line. `web/` is the built admin page |
| `portal/` | admin page: Vue and TypeScript. `scripts/build-portal.sh` builds it into the server |
| `crates/tapkvm-client/` | desktop client, and the test client in `src/bin/` |
| `crates/tapkvm-mobile/` | engine of the apps for phones and tablets |
| `android/` | Android app: Kotlin screens (`app/`), the calls of Android (`src/`) |
| `ios/` | iPhone and iPad app: SwiftUI screens (`app/`), the C functions for Swift (`src/`) |
| `crates/tapkvm-proto/`, `tapkvm-reach/`, `tapkvm-pkg/`, `tapkvm-hid-proto/` | shared: wire protocol, way to a box (address or tunnel), signed update packages, keyboard adapter protocol |
| `boards/`, `distros/` | one directory for each board and each operating system |
| `firmware/` | keyboard and mouse adapter (Pico, Arduino), not in the workspace |
| `scripts/`, `xtask/` | setup, checks, builds, releases. `scripts/lib/` has the shared parts and their tests |
| `deploy/`, `packaging/`, `docker/` | systemd units and configuration, packages, containers |
| `tests/e2e/`, `fuzz/` | end-to-end suite in Docker, fuzz targets |

`docs/ARCHITECTURE.md` lists each module with its work. The usual places, with paths from `crates/tapkvm-server/src/` if no other folder is given:

| Task | Go to |
|---|---|
| Video: supervisor, recovery, software fallback | `input.rs`, `quality.rs` (quality levels), `hub.rs`, `stream.rs`, `viewer_stream.rs` (who gets the main or the light stream) |
| Capture devices, encoders, pipelines | `pipeline/`, `encoders.rs` (tests and speed of each encoder), docs/HARDWARE.md. `tests/golden/` pins each command. The text for a Raspberry Pi must not change without a test on one |
| H.264 parser, colours, mouse steps of all apps | `crates/tapkvm-proto/src/`: `h264.rs`, `yuv.rs`, `mouse.rs`. The queue before a decoder: `crates/tapkvm-reach/src/video_queue.rs` |
| Sound | `audio.rs`, `pipeline/audio.rs` |
| Sign-in, authenticator, permissions | `auth.rs`, `totp.rs`, `perm.rs`, and the guards `need()` and `need_elev()` in `api/` |
| API and WebSocket protocol | `api/`, docs/PROTOCOL.md, `crates/tapkvm-proto/src/` |
| Database, flush, audit chain | `db/`. Each change of the tables is a new step in `db/migrate.rs` (D260) |
| Root work | `netctl.rs` (requests), `netd/`, `netd_admin/`, `netd_*.rs` |
| Admin command line and settings | `cli.rs`, `control.rs`, `config_schema.rs` |
| Remote keyboard and mouse, adapters, typed text, virtual media | `kvm/`, `netd_kvm.rs`, `firmware/`, `portal/src/pages/preview.vue` |
| Power control, serial console | `power.rs`, `netd_gpio.rs`, `console.rs` |
| Web terminal, kernel modules, packages | `terminal.rs`, `netd_term.rs`, `modules.rs`, `netd_packages/` |
| Wi-Fi and hotspot | `netd/nm.rs`, `netd/wifi.rs`, `netd/radio.rs` (Wi-Fi and Bluetooth on or off), `netd_repair.rs` |
| Dashboard and hardware inventory | `stats.rs`, `hwinfo.rs`, `api/status.rs`, `api/hardware.rs` |
| Security checks | `compliance.rs`, `netd_compliance.rs`, `netd_hardening.rs` |
| Recording, alerts, clock, metrics | `recording.rs`, `alerts.rs`, `timefix.rs`, `api/ops.rs` |
| Home Assistant | `ha.rs`, `rtsp.rs`, `mqtt.rs`, `ha_mqtt.rs` |
| Remote access | `tunnel.rs`, `netd_tunnel.rs`, `crates/tapkvm-reach/`, docs/REMOTE-ACCESS.md |
| Tasks and alerts in the bell | `bell.rs`, `db/notices.rs`, `progress.rs` |
| Updates of the box, the apps and the system | `update.rs`, `auto_update.rs`, `os_updates/`, `crates/tapkvm-client/src/auto_update.rs` |
| Admin page | `portal/src/`: `pages/` (one file for each address), `cards/`, `components/`, `lib/` (`pure.js`: helpers without a page), `guards/` (rules for all pages), docs/DEV.md |
| Desktop client | `crates/tapkvm-client/src/`: `net.rs`, `gui.rs`, `gui/`, `decode.rs` and `decode/` (video hardware), `config.rs`, docs/CLIENT.md |
| Android app | `android/`, docs/ANDROID.md, android/DESIGN.md |
| iPhone and iPad app | `ios/`, docs/IOS.md. Both phone apps: `crates/tapkvm-mobile` |
| Installer | `scripts/setup-pi.sh` with the steps in `scripts/install/` and `scripts/preflight/`. It asks the binary (`board env`, `os env`) |
| Tools for a device | `scripts/device/`. `scripts/pi-check.sh`, `pi-smoke.sh`, `deploy-pi.sh` and `encoder-test.sh` start them |
| A release: server, clients or both | docs/RELEASING.md has the commands for each kind, and how to get each secret. `scripts/release.sh`, `release-check.sh`, `release-github.sh`, `release-macos.sh`, `release-here.sh`, `update-device.sh`, with `scripts/lib/release-lib.sh`. After a release: `scripts/clean-stale.sh --after-release` |
| A new board or operating system | `boards/README.md`, `distros/README.md` |
| Steps for a new setting, route, card, message or client command | docs/DEV.md §8 |
| The reason for a design | `docs/DECISIONS.md` (D1–D276). Search for the D-number in the code |

## Commands

```bash
scripts/bootstrap.sh --yes          # once for each computer (Windows: scripts\bootstrap.ps1 -Yes)
source scripts/rust-env.sh          # in every new shell: the pinned Rust 1.100.1
scripts/doctor.sh                   # what is missing on this computer
scripts/dev-server.sh               # test pattern: http://127.0.0.1:8081 or https://localhost:8443
cargo test -p tapkvm-server quality::   # one test or module, by name
scripts/check.sh --quick            # format and tests, while you work
scripts/check.sh                    # THE gate, before each commit
scripts/check.sh --e2e              # also the end-to-end suite in Docker (about 10 minutes)
scripts/check.sh --distros          # also each supported distribution, and the ARM packages
scripts/check.sh --codeql           # also code scanning, as on GitHub (about 8 minutes)
scripts/check.sh --coverage         # tests with coverage (bootstrap.sh --with-coverage first)
scripts/build-all.sh                # release builds in dist/prod/bin/<platform>/ (docs/BUILD.md)
```

- `scripts/check.sh --jobs 2` limits the parallel work. Without it, the script uses about 90 % of the computer.
- Start long jobs (`--e2e`, `--distros`, `build-all.sh`, Docker builds) in the background.
- The sign-in of the development server is in `~/.cache/tapkvm/dev/admin-credentials.txt`.
- After an intended change, make the generated files again: `TAPKVM_REGEN_GOLDEN=1 cargo test -p tapkvm-server golden` and `TAPKVM_REGEN_ACCESS=1 cargo test -p tapkvm-server access_matrix`. Read the difference before you commit it.

## Tests

- Unit tests are next to the code. The server suites are in `crates/tapkvm-server/src/tests/` (list: docs/TESTING.md §1).
- **Each bug fix gets a regression test.** See it fail first.
- `access.rs` and `consistency.rs` fail when a route has no guard, no audit entry or no line in docs/PROTOCOL.md. They also fail when the code cites a decision that does not exist.
- Code that needs a real screen, device or ioctl goes in a `*_sys.rs` file without logic (D142).

## Rules (non-negotiable)

1. **`scripts/check.sh` must pass** before you say that you are done. Never make a lint or a test weaker to pass. `scripts/lib/check-tests.sh` compares them with the last release.
2. **Never block the video path.** Capture and encoding stay in `gst-launch` processes (D5). New I/O needs a time limit.
3. **Security:**
   - Root work is only in `netd`, and `netd` checks each request again.
   - Serious actions use `need_elev()` and write `audit(...)`.
   - Escape all text on the page (`esc()` or `textContent`). No inline JavaScript (strict CSP).
   - Clients pin the certificate of the box. `--trust` of `tapkvm-test-client` is only for tests.
   - Never turn off a check of a signature or a certificate (D71).
4. **Nothing writes to the system disk directly.** Use the database in RAM, and `db.mark_critical()` for security data.
5. **Nothing specific to a board or a system** in code or scripts. It goes in `boards/` or `distros/` (D69).
6. **Dependencies:** the latest stable versions, through `cargo xtask upgrade-deps`. No OpenSSL, no Node.js on the box, no CDN, and no new C code if you can avoid it (D35). Project tools are Rust (`xtask/`), not Python.
7. **The project folder has only the project.** Build output, tools, logs and test data go to `~/.cache/tapkvm/` (`scripts/paths.sh`, D105). Do not commit `dist/`.
8. **No tool or assistant attribution** in files, commit messages, authors or tags. No co-author or "generated with" lines, and no tool or model names as credit. `scripts/lib/check-attribution.sh` checks it (D139).
9. **Do not quote the messages of the owner.** Say in plain words what was asked or decided.
10. **Text for people follows ASD-STE100.** `scripts/lib/check-ste.sh` and `scripts/lib/check-docs.sh` check it. The state of tests on real devices has one place, the table in docs/TESTING.md §4.
11. **Before a release tag, GitHub must analyse the commit** (D149). `scripts/release-github.sh push-main` pushes `main` without the tag, waits for CodeQL and lists the open alerts. Correct each alert in code, then tag. Dismiss no alert without the OK of the owner. Steps: docs/RELEASING.md.
12. **The server and the clients have separate releases** (D179, D190), with the tags `server-v…` and `client-v…`. "Latest" on GitHub is always the newest joint release `v…` (D199), or old programs find no update. Keep the older tags and releases.
13. **Each server release proves the database (D260).** Before the release commit, run `crates/tapkvm-server/src/tests/fixtures/make.py` for the release before. Set `LAST_RELEASE` in `tests/upgrade.rs`. Then run `cargo test -p tapkvm-server upgrade`. All steps are in docs/RELEASING.md, *The database*.

## Where to write what

The records are part of the change (D37):

| What | Where |
|---|---|
| A change that users see | `[Unreleased]` in `CHANGELOG-server.md`, `CHANGELOG-client.md`, or both for a shared crate. `CHANGELOG.md` ended with 1.3.0 |
| A design choice | `docs/DECISIONS.md`: all options, the choice, and `Selected by: user`, `default` or `agent`. `agent` means that a coding agent chose, so that the owner can review it |
| How a part works now | the document of that part |
| What you did in this session | `docs/devlog/YYYY-MM-DD.md` (template: `docs/devlog/README.md`) |
| New state, priority or open item | `docs/HANDOVER.md` |

## Gotchas (lessons from failures)

- **Stream handshake:** a client sends nothing before `auth_ok`. The server sends a `ping` directly after it, so clients and test helpers must answer or skip pings.
- **Database changes go in `db/migrate.rs` (D260).** Add a step at the end of `STEPS`, and never change a released step. Add a table, or a column with a default: the version before must still work with the database. Then add the line of the new format in `tests/upgrade.rs`.
- **The admin page is in the binary.** After a change in `portal/`, run `scripts/build-portal.sh` and commit `crates/tapkvm-server/web/` too. Never edit the files in `web/`. Then build the server again.
- **A rule that the server also has goes in `portal/src/lib/pure.js`** and gets a case in `crates/tapkvm-server/src/tests/js.rs`. `cargo test` runs the cases (D68). It must not use `document`, `window`, `fetch`, timers or the clock.
- **`authorized_keys`:** never write it again from parsed keys. Use `add_keys_to_text` and `remove_key_from_text`, which keep unknown lines.
- **A running server owns its database** (`tapkvm.lock`). Change it with `tapkvm-server admin …`, not with `--offline` or `init`.
- **Unix socket paths must be shorter than 108 bytes.** Keep `TAPKVM_RUNTIME_DIR` short (`/tmp/tapkvm-dev-$USER`).
- **`pkill -f "tapkvm-server serve"` also stops your own shell.** Find the PID with `ps`, then use `kill` in a separate step.
- **An authenticator code works one time in each 30 s step.** Tests that need two codes wait for the next step (`elevate_totp` in `tests/e2e/e2e.sh`).
- **A browser tool that refuses the self-signed certificate** can use port 8081 of the development server.
- **Containers have no NetworkManager and no Wi-Fi.** Test Wi-Fi and a restore on a device (docs/TESTING.md §4).
- **Tests on a device:** `scripts/deploy-pi.sh`, then `scripts/pi-smoke.sh`. For API checks, sign in with `sudo tapkvm-server admin login-code <user>` (D188). Never put a real password in a script.
