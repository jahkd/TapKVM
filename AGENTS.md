# AGENTS.md: start here (coding agents and new developers)

TapKVM = HDMI → Wi-Fi streamer.
- **Pi box:** Raspberry Pi with a C790/TC358743 capture board runs `tapkvm-server` (Rust): capture via `gst-launch` subprocesses, auth, RAM SQLite, web admin GUI, root helper `netd`.
- **Client:** native Rust `tapkvm-client`, a window program only (D144). Tests use `tapkvm-test-client` (feature `test-tools`, never released).

This file is the compact map; follow links only when a task needs them.

## Setup and commands
```bash
scripts/bootstrap.sh --yes          # once per machine (Windows: scripts\bootstrap.ps1 -Yes). Logs to ~/.cache/tapkvm/logs/
source scripts/rust-env.sh          # every new shell: pinned Rust 1.100.1 (in ~/.cache/tapkvm/rust)
scripts/check.sh                    # THE gate before any commit: fmt, clippy -D warnings, tests, scripts, CSS
scripts/check.sh --quick            # fmt + tests (fast inner loop)
scripts/check.sh --e2e              # + Docker end-to-end suite (~10 min)
scripts/check.sh --distros          # + every supported distribution in containers (scripts/test-distros.sh)
scripts/check.sh --coverage         # unit tests with coverage (slow; needs bootstrap.sh --with-coverage)
scripts/check.sh --jobs 2           # cap the parallel work (default: about 90% of the machine)
scripts/dev-server.sh               # local server: https://localhost:8443, http://127.0.0.1:8081 (dev), creds in ~/.cache/tapkvm/dev/
scripts/doctor.sh                   # what's missing on this machine
```
**Run a single test:** `cargo test -p tapkvm-server quality::` (name filter).

**Where tests live:**
- unit tests are next to the code (`#[cfg(test)] mod tests`);
- server integration suites are in `crates/tapkvm-server/src/tests/`:
  - `api.rs`: router + `Http` helper;
  - `stream.rs`: real WebSocket;
  - `supervisor.rs`: fake `gst-launch-1.0`;
  - `perms.rs`, `terminal.rs`, `kvm.rs`, `ha.rs`, `plain.rs`, `ops.rs`: feature suites;
  - `access.rs`: every route has a guard and is audited (regenerate `docs/ACCESS.md` with `TAPKVM_REGEN_ACCESS=1 cargo test -p tapkvm-server access_matrix`);
  - `consistency.rs`: every route is in `docs/PROTOCOL.md`, every cited decision exists.

Every bug fix gets a regression test there.

**Release builds:**
- `scripts/build-all.sh` → `dist/prod/bin/<platform>/` (`--variant dev`: `dist/dev/`; layout in `scripts/lib/dist.sh`, docs/BUILD.md)
- Pi Zero W target: `arm-unknown-linux-musleabihf`; all targets per board: `docs/HARDWARE.md`

## Map (where things are)
| Need | Go to |
|---|---|
| Why something is the way it is | `docs/DECISIONS.md` (D1–D159, every option + choice) |
| Wire protocol / REST API | `docs/PROTOCOL.md`, types in `crates/tapkvm-proto/src/` |
| Module responsibilities | `docs/ARCHITECTURE.md` (module tables) |
| Video stability logic | `crates/tapkvm-server/src/input.rs` (supervisor, recovery ladder, software fallback) |
| **Adding a board** | `boards/README.md`: a directory `boards/<vendor>/<board>/` with `board.toml` and `fixtures/model` (`QUIRKS.md` optional: what real hardware taught). A new capture module also needs its V4L2 driver name in `DRIVERS` (`crates/tapkvm-server/src/pipeline/backend.rs`), so the profile maps to a pipeline (D156). Code: `crates/tapkvm-server/src/board/`. Nothing board-specific goes in other code or scripts (D69) |
| **Adding an operating system** | `distros/README.md`: a directory `distros/<id>/` with `os.toml`, `packages`, `fixtures/os-release`. Code: `crates/tapkvm-server/src/distro/`; package-manager commands in `scripts/install/20-packages.sh` |
| Device scripts | `scripts/device/` (`check.sh` on the device; `smoke.sh`, `deploy.sh` from the PC; `encoder-test.sh`). The old names (`scripts/pi-check.sh`, `pi-smoke.sh`, `deploy-pi.sh`, `encoder-test.sh`) are wrappers and keep working. Architecture → build target: `scripts/lib/target.sh`, one place |
| Preflight | `scripts/preflight.sh` and `scripts/preflight/{clock,tools,sources,wifi}.sh`: report or `--fix`; the installer's step 1b and step 5 call the same functions. They never disable signature or certificate checks (D71) |
| How work is staged | `docs/ROADMAP.md`: Stage A writes everything (compile + fast unit tests only), Stage B tests and fixes feature by feature. Mark unverified work ◐ and say so in commits |
| Installer | `scripts/setup-pi.sh` (options) sources `scripts/install/NN-*.sh` (one step each); it asks the binary (`board env`, `os env`) and never matches on model names. Container tests: `scripts/test-installer.sh` (one image), `scripts/test-distros.sh` (every image in `scripts/lib/distro-images.txt`: unit tests, packages, upgrade, installer) |
| Capture devices, encoders | `docs/HARDWARE.md`; `crates/tapkvm-server/src/pipeline/` (`backend.rs`, `encoder.rs`, `video.rs`, `audio.rs`); the exact command per combination is pinned in `src/tests/golden/` (regenerate: `TAPKVM_REGEN_GOLDEN=1 cargo test -p tapkvm-server golden`); test any encoder with `scripts/encoder-test.sh` |
| Is the deployed device OK? | `scripts/pi-smoke.sh <user>@<host>` (health + a real stream session with `tapkvm-test-client`), `scripts/pi-check.sh` on the device (hardware) |
| Quality ladder | `crates/tapkvm-server/src/quality.rs` (pure, unit-tested) |
| Auth / TOTP / elevation | `auth.rs`, `totp.rs`, `api/` (`need(…, Perm::X)` / `need_elev(…)` guards) |
| Permissions and groups | `perm.rs` (`Perm::ALL`, built-in groups); who may do what: `docs/ACCESS.md` (generated) |
| DB, flush, audit chain | `db/` (RAM SQLite → verified file) |
| Root operations | `netd/` (Wi-Fi, request dispatch), `netd_admin/` (SSH/users/files/backup/update/key generator), `netd_kvm.rs` (USB gadget), `netd_shares.rs`, `netd_term.rs` (terminal pty), `netd_repair.rs` (Wi-Fi self-repair), `netd_compliance.rs`, `netd_time.rs`, all via `netctl.rs` |
| Admin CLI | `cli.rs` (clap) → `control.rs` (socket + shared `execute`, root-only peers); settings schema for `admin config` in `config_schema.rs` (D64) |
| Serial console of the source (D76) | `console.rs` (settings, async serial port, WebSocket session), `api/ops.rs::console_*`, `kvm/devices.rs::open_serial` and `serial_grant` (shared with D72), `web/app.js::openTerminal(run, "console")`, permission `console.use` |
| Admin page layout and dashboard widgets (D79) | `web/index.html` (`.shell`, `#sidebar`, `#tabs`, `#st-row`), `web/src/app.css` (shell, `.spark`, `.meter`), `web/app.js::loadStats` / `spark` / `navOpen`, `web/pure.js` (`sparkPoints`, `niceMax`, `pct`, `fmtRate`; tested in `tests/js.rs`) |
| Sub-pages and theme (D80) | `data-sub` on the cards and `.subnav` in `web/index.html`, `web/app.js::showSub` / `route`, `web/theme.js` (loaded in `<head>`, sets `<html data-theme>`), `@custom-variant dark` in `web/src/app.css`. Adding a card to Settings or System: give it a `data-sub` (test `every_settings_and_system_card_is_on_a_sub_page`) |
| Wi-Fi profiles as keyfiles, sealed paths (D81) | `netd/nm.rs` (`wifi_keyfile`, `hotspot_keyfile`, `load_profile`), `netd/wifi.rs::connect` / `hotspot_up`; `netd_admin/files.rs` (`Sealed`, `not_sealed`, `tar_excludes`). A new place TapKVM keeps secrets: add it to `Sealed::for_config` |
| Default-password checks, reset (D82) | `netd_compliance.rs` (`shadow_accounts`, `weak_accounts`, `WELL_KNOWN_PASSWORDS`), `compliance.rs` (`default_passwords`, `first_run_file`); `scripts/install/12-reset.sh` |
| Hardware inventory (D122) | `hwinfo.rs` (pure readers of `/sys` and `/proc`; a new kind of device = one function + a fixture test), `api/hardware.rs::hardware_get`, `web/app.js::renderHardware` / `loadDashHardware`; never a board- or CPU-specific branch here |
| Dashboard statistics (D78) | `stats.rs` (parsers for `/proc`, on-demand sampler, history), `api/status.rs::system_stats` |
| Power control (D75) | `power.rs` (Wake-on-LAN, actions, settings), `netd_gpio.rs` (GPIO, root helper side; the ioctls in `netd_gpio_sys.rs`), `netd/handle.rs` (`gpio_pulse`, `gpio_read`), `api/ops.rs::power_*`, `stream.rs::power_over_stream`, permission `power.control` |
| Virtual media (D74) | `kvm/media.rs` (image library, name and path rules, upload), `netd_kvm.rs::plan_with` / `media_set` (gadget function, insert/eject), `netd/handle.rs` (`media_set` request: checks again as root), `api/ops.rs::kvm_media_*`, permission `kvm.media` |
| Typed text, layouts, macros (D73) | `kvm/layout.rs` (one table per layout: 4 strings over 48 keys + dead keys), `kvm/typing.rs` (text → steps, macro parser, storage in setting `kvm.macros`, playback task), stream messages `kvm_text`/`kvm_macro`/`kvm_typed`, `api/ops.rs::kvm_macro*`. Add a layout: one `Layout` entry + its line in the tests + `kvm.layout` in `config_schema.rs` |
| External keyboard/mouse adapters (D72) | `kvm/adapter.rs` (CH9329 and bridge wire formats, port-name rule), `kvm/devices.rs` (writer thread, serial port, probe), `crates/tapkvm-hid-proto` (bridge protocol + HID descriptors, `no_std`), `firmware/tapkvm-hid-bridge` (Pico firmware, outside the workspace), `netd/mod.rs::serial_grant` |
| Remote keyboard/mouse | `kvm/` (HID reports, controller lock), `netd_kvm.rs` (gadget), `web/preview.js` (pointer, touch, gamepad) |
| RDP, web terminal, modules | `rdp.rs` (D65, feature `rdp`), `terminal.rs` + `netd_term.rs` (D66), `modules.rs` (D67) |
| Storage, shares, devices, security checks | `storage.rs`, `shares.rs`, `devices.rs`, `compliance.rs` |
| Web GUI | `crates/tapkvm-server/web/` (plain JS: `pure.js` helpers and field checks, `ui.js` toasts, dialogs and the form submit path shared with the setup page, `preview.js` player and remote control, `app.js` pages; Tailwind source `web/src/app.css` → `web/app.css`) |
| What's planned | `docs/ROADMAP.md` (phases to open-source: security, tests, boards and OSes in their own directories, dashboard, publishing) |
| Ops features (G-list, D39) | `alerts.rs`, `syslog.rs`, `monitor.rs` (clock/power/backups), `recording.rs`+`mkv.rs`, `api/ops.rs` (recording, `/metrics`, TLS upload, client updates), `diagnose.rs` (HDCP hint), `sdnotify.rs`, `timefix.rs`+`netd_time.rs` (clock, D40) |
| Home Assistant (D43) | `ha.rs` (settings, logins, LAN check), `rtsp.rs` (RTSP/RTP server, Digest), `mqtt.rs` (minimal MQTT client), `ha_mqtt.rs` (discovery, state, commands); tests in `src/tests/ha.rs`, e2e §4c |
| Client | `crates/tapkvm-client/src/` (`net.rs`, `gui.rs` + `gui/` (actions, menu and bars, dialogs, UI tests without a screen; D124), `config.rs` (servers, profiles, preferences), `kvm_input.rs`, `record.rs`, `kiosk.rs` (full screen at login), `avsync.rs`, `update.rs` + `github_update.rs`, `png.rs`; `bin/` holds `tapkvm-test-client`). Code that needs a real screen, device or ioctl goes in a `*_sys.rs` file, kept free of logic (left out of coverage, listed in docs/TESTING.md, D142). A new command = one `Action` + menu entry; a new per-server setting = a `Profile` field with a default. Look at the screens with `TAPKVM_UI_SHOTS=<folder> cargo run -p tapkvm-client`; `TAPKVM_RENDERER` (`glow` or `wgpu`) forces the drawing back end (default: wgpu with a real graphics chip, else OpenGL) |
| Android app (a preview, D157) | `android/` (crate `tapkvm-android`, built only for Android: `src/lib.rs` entry, `mock.rs` screens, `live.rs` sign-in and stream, `pairing.rs` and `scan.rs` QR pairing, `jni_sys.rs` and `java/` the activity (camera, photo picker, links); their tests `*_tests.rs` run on the PC with the workspace's, against the client's stand-in box; `AndroidManifest.xml`, `res/`, `DESIGN.md`), the touch theme and layout rules in `crates/tapkvm-client/src/touch_theme.rs` (host tests). Build: `scripts/build-android.sh` (`--setup` once, `--lint` in check.sh); docs/ANDROID.md |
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
   - very serious actions use `elevated()` in `api/` and write `audit(...)`;
   - escape all GUI text (`esc()`/`textContent`);
   - no inline JS (strict CSP).
6. **SD-card writes:** nothing writes to disk directly. Use the RAM DB; `db.mark_critical()` for security data (flushed ≤10 s).
7. **Dependencies:** latest *stable* only, via `cargo xtask upgrade-deps`. Project tooling is Rust (`xtask/`), not Python. No OpenSSL, no Node, no CDN (D35). Avoid new C deps.
8. The project folder holds only the project. Build output, the toolchain, downloaded tools, the dev server's data and logs live in `~/.cache/tapkvm/` (`scripts/paths.sh`, D105); never put them back in the repo, and don't commit `dist/`.
9. **No tool or assistant attribution** in files, commit messages, trailers, authors or tags: no co-author lines for tools, no "generated with" lines, no tool or model names as credit. `scripts/lib/check-attribution.sh` enforces it in `check.sh`, CI and the `commit-msg` hook (D139).
10. **Don't quote the owner's messages** in files or commit messages (decisions, devlogs, comments, changelog): say in plain words what was asked or decided, without quotation marks.
11. **Before tagging a release, GitHub must have analysed the commit (D149):** push `main` without the tag, wait for CodeQL and Dependabot, fix the open alerts in code, then tag. Dismiss no alert without the owner's OK. Steps: `docs/RELEASING.md`, "Before tagging".
12. **After a release is published and verified, delete the older tags and GitHub releases** so only the latest remains (a temporary policy, D149). Steps: `docs/RELEASING.md`, "Cleaning up older releases".

## Working notes
- Start each session by reading `docs/HANDOVER.md` § "Now"; end it by updating the devlog, `CHANGELOG.md` and `docs/HANDOVER.md` (rule 3).
- Run commands inside the project environment: `source scripts/rust-env.sh >/dev/null && …`.
- Long jobs (`scripts/check.sh --e2e`, `scripts/build-all.sh`, Docker builds) take minutes: run them in the background.
- To see the admin page in a browser without TLS, run `scripts/dev-server.sh` and open `http://127.0.0.1:8081`; its test credentials are in `~/.cache/tapkvm/dev/admin-credentials.txt` (local development only).

## Gotchas (learned the hard way)
- **Unix socket paths must be < 108 bytes.** Keep `TAPKVM_RUNTIME_DIR` short (`/tmp/tapkvm-dev-$USER`).
- **Moving the project folder:** cargo keeps our crates' builds (they bake the folder path in, e.g. `xtask`'s `root()`). After a move, run `cargo clean -p xtask -p tapkvm-server -p tapkvm-client -p tapkvm-proto -p tapkvm-hid-proto -p tapkvm-pkg` once.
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
- **JavaScript that doesn't need a page goes in `web/pure.js`** and gets a case in `src/tests/js.rs` (run by `cargo test` in a Rust JavaScript engine; no Node, D68). `pure.js` loads before `preview.js` and `app.js`; it must not use `document`, `window`, `fetch`, timers or the clock.
- **Heavy jobs on a small PC:** `scripts/check.sh --coverage` and `--e2e` need several GB of RAM. If other heavy work is running, cap them: `systemd-run --user --scope -p MemoryMax=12G scripts/check.sh --e2e`.
- **Self-signed TLS:**
  - the in-app browser refuses it, so use the dev HTTP port 8081;
  - clients pin fingerprints (`tapkvm-test-client add … --trust` only for tests).
- **TOTP replay protection:** each 30 s step is usable once. Tests needing two codes wait for the next step (see `elevate_totp` in `tests/e2e/e2e.sh`).
- **Containers:** no systemd/NetworkManager, so update/restore/Wi-Fi are tested on a Pi only (docs/TESTING.md §4).
- **Real hardware:** the Pi Zero W + C790 runs the latest build (capture, encode, streaming to clients, gadget, terminal). Other boards, the DVR, I2S sound and the hotspot are still unverified: see docs/HANDOVER.md before trusting those paths.
- **Testing on the Pi:** `scripts/deploy-pi.sh` then `scripts/pi-smoke.sh`. For API checks, deploy a development build (`--dev`, D104) and sign in with `sudo tapkvm-server admin login-code <user>`; never put a real password in a script. Production builds have no login codes.
