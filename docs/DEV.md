# Developer guide

For humans. Agents read `AGENTS.md` first (same rules, shorter). To take over the project, read `docs/HANDOVER.md`.

## 1. Set up your machine (once)

| OS | Command |
|---|---|
| Linux (Debian/Ubuntu/Raspberry Pi OS, Fedora, Arch) | `scripts/bootstrap.sh` |
| macOS (Apple Silicon to build the macOS release, D147, needs Homebrew) | `scripts/bootstrap.sh` |
| Windows 10/11 (x64 / ARM64) | `powershell -ExecutionPolicy Bypass -File scripts\bootstrap.ps1` |

**What bootstrap does:**
1. Installs system packages. It asks before it uses `sudo` (`--yes` for unattended runs, `--skip-system` to leave the system alone).
2. Installs **Rust 1.100.1** pinned by `rust-toolchain.toml` into `~/.cache/tapkvm/rust` (like a Python venv, outside the project), plus rust-analyzer.
3. Installs the packages of the admin page (if Node.js is there) and gitleaks, the secret scanner that CI runs (`scripts/fetch-gitleaks.sh`, same version and checksum as CI). Thus `scripts/check.sh` scans for committed secrets before every commit. The pre-push hook installs gitleaks if it is not there, and stops the push if it cannot. Code scanning is optional. `scripts/fetch-codeql.sh` installs the CodeQL CLI that the pinned CI action uses (about 530 MB, checksum-checked). Then the pre-push hook runs `scripts/check.sh --codeql` (CodeQL for Rust, JavaScript and the workflows, about 8 minutes). A result that is not listed with its reason in `.codeql-accepted` fails.
4. Activates the git hooks.
5. **Builds and tests** everything.
6. Prints an environment report.

The full transcript goes to `~/.cache/tapkvm/logs/bootstrap-<host>-<time>.log`. You can run it again at any time.

**Verified from scratch** on clean Ubuntu 24.04 and Fedora 43 (about 5 minutes including the first build). The state for macOS and Windows is in docs/HANDOVER.md, "Known issues / risks". On a Mac, the same scripts are for all work (`check.sh`, `build-all.sh`, `release.sh`, deploy to a device). `scripts/build-macos.sh` makes the macOS apps (docs/BUILD.md).

**Check a machine later:** `scripts/doctor.sh` prints OK/FAIL per tool with the exact fix, and writes `~/.cache/tapkvm/logs/doctor-<host>.log`.

**Docker only (nothing installed on the host):**
- `scripts/dev.sh cargo test --workspace` (pinned dev image)
- `docker compose -f docker/compose.test.yml up --build …` for e2e.

## 2. Every shell

```bash
source scripts/rust-env.sh       # activates the project Rust (prompt shows (tapkvm-rust)); tapkvm_deactivate to leave
```
Windows: `. scripts\rust-env.ps1`.

**Editors:**
- Point rust-analyzer at the project toolchain. Open the folder *from a shell where the env is active*. Or, in the environment of the editor, set `RUSTUP_HOME`/`CARGO_HOME`/`CARGO_TARGET_DIR` to `~/.cache/tapkvm/rust/rustup`, `~/.cache/tapkvm/rust/cargo` and `~/.cache/tapkvm/target`.
- VS Code: start it with `code .` from an activated shell.

## 3. Daily loop

```bash
scripts/dev-server.sh                          # server on test pattern; creds in ~/.cache/tapkvm/dev/admin-credentials.txt
#   https://localhost:8443   (accept self-signed cert)   or   http://127.0.0.1:8081 (dev, loopback)
cargo run -p tapkvm-client                        # the client window (Add by address: 127.0.0.1:8443)
scripts/check.sh --quick                       # while iterating
scripts/check.sh                               # before every commit (pre-push hook runs it too)
scripts/check.sh --coverage                    # unit tests with coverage; fails below the gate in check.sh
scripts/check.sh --e2e --distros --codeql      # before a release: Docker end-to-end, every distribution, code scanning
```

`check.sh` runs its stages in parallel by default (about 90% of this machine,
`scripts/lib/load.sh`). `--jobs N` and `--max-load F` change that. `--jobs 1`
runs everything one after another. It also runs `scripts/lib/check-docs.sh`
(links, anchors, paths, script options named in the docs, versions in prose).

| Shortcut (`make …`) | Does |
|---|---|
| `setup` | `scripts/bootstrap.sh` |
| `doctor` | `scripts/doctor.sh` |
| `check` | `scripts/check.sh` |
| `quick` | `scripts/check.sh --quick` |
| `e2e` | `scripts/check.sh --e2e` |
| `run` | `scripts/dev-server.sh` |
| `portal` | `scripts/build-portal.sh` |
| `cross` | `scripts/build-all.sh` |
| `vendor` | `scripts/vendor.sh` |
| `test`, `fmt`, `package`, `sbom`, `deny`, `fuzz` | unit tests, formatting, .deb/.rpm packages, SBOM, supply-chain check, fuzzing (see `make help`) |
| `clean-stale` | `scripts/clean-stale.sh`: sweep build folders over 20 GB (incremental caches, build files unused for 7 days) and keep the last 30 check logs. `check` and `cross` (`build-all.sh`) run it first |
| `clean` | `scripts/clean-stale.sh --purge`: remove all build output and `dist/` (keeps the toolchain and crate caches) |

**Where things live (D105).** The project folder holds only the project: sources, docs, scripts, packaging and the finished builds and packages in `dist/` (layout: docs/BUILD.md, D142). Everything generated or downloaded goes to one cache folder, `$TAPKVM_CACHE` (default `~/.cache/tapkvm`, Windows `%LOCALAPPDATA%\tapkvm`), set by `scripts/paths.sh` (Windows: `scripts/rust-env.ps1`):

| In the cache folder | What |
|---|---|
| `rust/rustup`, `rust/cargo` | pinned toolchain, crate download cache, cargo tools |
| `target/`, `target-cross/`, `target-docker/`, `target-fuzz/` | build output (host, cross builds, dev container, fuzzing) |
| `cargo-docker/` | the build containers' crate cache |
| `tools/` | downloaded tools (gitleaks, CodeQL). The checksums are in `scripts/fetch-*.sh` |
| `android/`, `gradle/`, `target-android/` | the Android SDK and test key, the files of Gradle, and the build of the Rust engine (`scripts/build-android.sh`) |
| `ios-build/` (on a Mac) | the iPhone and iPad app, its engine and the files of Xcode (`scripts/build-ios.sh`) |
| `dev/` | the local dev server's database and test sign-in |
| `logs/` | bootstrap, doctor and check logs, coverage report |

You can always remove it safely. Older versions kept some folders in the project. `scripts/cache-migrate.sh` moves them to the cache folder (bootstrap runs it, and `rust-env.sh` runs it when it finds them).

**Disk use.** Cargo never removes old build output by itself. A debug build folder became 68 GB in ten days. `scripts/clean-stale.sh` keeps it below a limit. `make clean` starts from zero.
**Useful knobs:**
- **Fault injection:** `scripts/dev-server.sh --simulate-input-drop 60:5 --simulate-audio-toggle 30 --simulate-uplink-kbps 8000`. These switches and `--dev-http-port` exist only with the `dev-tools` feature (`cargo build -p tapkvm-server --features dev-tools`). dev-server.sh and `build-all.sh --variant dev` turn it on. Production builds refuse them (D142).
- **Admin CLI against the dev server:**
  ```bash
  TAPKVM_DATA_DIR=$TAPKVM_DEV/data TAPKVM_RUNTIME_DIR=/tmp/tapkvm-dev-$USER $CARGO_TARGET_DIR/debug/tapkvm-server admin status   # after source scripts/rust-env.sh
  ```
- **A second server on one computer:** each server needs its own data folder, its own `TAPKVM_RUNTIME_DIR` and other ports. Use `--no-netd` for the second one. With the same runtime folder it does not start. It would take the sockets of the first one and change the settings of its root helper.
- **Fresh dev database:** `TAPKVM_DEV_RESET=1 scripts/dev-server.sh`.
- **Verbose logs:** `RUST_LOG=tapkvm_server=debug scripts/dev-server.sh`.
- **Admin page:** `TAPKVM_BOX=http://127.0.0.1:8081 npm run dev` in `portal/` shows each change immediately, with the data of this server. Before a commit, run `scripts/build-portal.sh` (docs/BUILD.md, "Admin page").

## 4. Workflow and records

**Branches:** short-lived feature branches off the default branch (`main`). One topic per branch.

**Before you push:** `scripts/check.sh` (the pre-push hook enforces it). CI runs the same gate plus e2e, the distributions, fuzzing, and the cross, desktop, macOS, iOS and Android builds.

**Record keeping** (this is how anyone can take over):

| What | Where | When |
|---|---|---|
| User-visible change | `CHANGELOG-server.md` or `CHANGELOG-client.md` → `[Unreleased]` | Every PR that changes behaviour |
| Design choice (with *all* options) | `docs/DECISIONS.md` (next D-number) | Whenever you choose between alternatives |
| What you did, found, verified, left open | `docs/devlog/YYYY-MM-DD.md` | Every work session |
| Current state, priorities, known issues | `docs/HANDOVER.md` | When any of those change |
| Machine logs (bootstrap, doctor, check) | `~/.cache/tapkvm/logs/` | Automatic |

**Docs are part of done** (D37): touch code, update the doc that describes it.

**Commits:** imperative subject (`server: retry EDID write on EBUSY`), with a body explaining *why*. Reference D-numbers when relevant.

**Releases** (docs/RELEASING.md has the details):
A release is of the server, of the clients, or of both. `docs/RELEASING.md` has a
list of commands for each kind, and a table that tells how to get each secret.
- `scripts/release.sh`: the version, the changelog, the tag, the joint release, publish.
- `scripts/release-check.sh`: the checks of CI on this PC, before the tag.
- `scripts/release-github.sh`: push `main` and the tag, wait for the builds, check the draft.
- `scripts/release-macos.sh`: the tests of the clients on a Mac, and the disk image.
- `scripts/release-here.sh`: all steps of a release that this PC and a Mac build.
- `scripts/update-device.sh`: the public server on a box, and the firmware of its Pico.

## 5. Coding agents

- **`AGENTS.md`** is the agent entry point: compact map, commands, rules, gotchas.
- Agents follow the same gate (`scripts/check.sh`) and record-keeping as humans.
- `~/.cache/tapkvm/dev/` holds only local test credentials. It is outside the repository by design.

## 6. Problems with the dev setup

| Problem | Fix |
|---|---|
| `rustc` is the system one | `source scripts/rust-env.sh` (prompt shows `(tapkvm-rust)`) |
| Linker / `cc` not found | `scripts/bootstrap.sh` (installs build-essential / Xcode CLT / MSVC) |
| GUI client fails to link (`-lasound`, X11) | Install the headers listed by `scripts/doctor.sh` |
| `control socket unavailable … SUN_LEN` | `TAPKVM_RUNTIME_DIR` too long. Use `/tmp/tapkvm-dev-$USER` |
| `another tapkvm-server is already using …` | A dev server is running on that data dir (`~/.cache/tapkvm/dev/`). Stop it |
| Builds fail after you moved the project folder | The old builds contain the old path. Run `cargo clean -p xtask -p tapkvm-server -p tapkvm-client -p tapkvm-proto -p tapkvm-hid-proto -p tapkvm-pkg -p tapkvm-reach -p tapkvm-mobile` one time |
| `--coverage` or `--e2e` uses too much memory | Set a limit: `systemd-run --user --scope -p MemoryMax=12G scripts/check.sh --e2e` |
| Docker permission denied | Add your user to the `docker` group, or use Docker Desktop |
| Cross build `Permission denied` in the cargo cache | Fixed: the containers' cache is `~/.cache/tapkvm/cargo-docker` (owned by you) |

## 7. How a request flows through the code

Most changes need only these three paths.

**Admin page → server.** a page in `portal/src/pages/` calls `api('/api/…')` (`portal/src/lib/api.ts`). This adds the CSRF
header. On `403 elevation_required`, it asks for the authenticator code, calls
`/api/elevate` and tries again. `api/` routes the call (`router()`), and the handler first
calls a guard (`need()` for a permission, `need_elev()` for root-level actions).
It does the work through `App` (`app.rs`: database, hub, settings, netd client)
and records `audit(app, actor, ip, action, target, result)`. Root work goes
through `app.netd` (`netctl.rs`, a JSON line over a Unix socket) to the root
helper `netd/` / `netd_admin/`, which validates every request again.

**Video.** `input.rs` (the supervisor) detects the board (`pipeline/`:
`backend.rs::detect_backend`, `encoders.rs::Encoders::choose`), sets the HDMI receiver up (`v4l2.rs`,
`edid.rs`), and runs `gst-launch-1.0` as a child process whose stdout is H.264.
`input.rs` splits it into access units and `hub.rs` fans them out to every viewer
(`stream.rs` WebSocket, `rtsp.rs`, `recording.rs`). Failures go up the recovery
ladder (restart → rescan → driver reload → software encoder). Nothing in this
path may block: no disk I/O, no locks held across awaits.

**Apps.** `tapkvm-client` (`net.rs`) opens `wss://…/stream` with the pinned
certificate, sends `auth`, waits for `auth_ok`, then receives binary frames
(`tapkvm-proto` `FrameHeader` + payload) and JSON control messages (`Control`
enum). Changing the protocol means changing `tapkvm-proto` (both sides compile
against it) and `docs/PROTOCOL.md`.

**Settings** are in the RAM database (`db.setting` / `set_setting`, read with
`app.setting_bool` / `setting_u32`). They override the `config.toml` defaults. In the
background, the database is written to the SD card and verified (`db/`).
`db.mark_critical()` writes security-relevant changes within 10 s.

## 8. Recipes for common changes

Every recipe ends the same way: tests, `scripts/check.sh`, and the records in
§4. These records are the CHANGELOG, a DECISIONS entry if you chose between
options, the devlog and the doc of what you changed. `src/tests/consistency.rs` fails the build when the
docs do not agree with the code. Examples: undocumented API routes, and config keys missing from
`deploy/config.example.toml`. Also D-numbers
cited in code but not in DECISIONS.md.

**A runtime setting (admin page + CLI)**
1. Read it where it is used: `app.setting_bool("area.key", default)`.
2. API: add the field to `get_settings` / `set_settings` in `api/` (validate,
   `set_setting`, `audit`), or a dedicated endpoint for a group of settings.
3. Admin page: a control in the right card of `portal/src/`, with a test for what it
   sends. Then run `scripts/build-portal.sh`.
4. CLI: add the key to `SCHEMA` in `config_schema.rs`, with its type, limits,
   default and help (`tapkvm-server admin config set area.key=value`).
5. Tests: an API test in `src/tests/api.rs` (`Http` helper: `login_web`, `get`,
   `post`). The tests in `config_schema.rs` fail if a key is not in the schema.
6. Docs: `docs/PROTOCOL.md` (API), the user guide section of that card
   (`docs/USER-GUIDE.md`), OPERATIONS.md if admins need to know.

**A config-file option**: field with a `#[serde(default)]` in `config.rs`,
documented in `deploy/config.example.toml` (the consistency test checks it).

**An API endpoint**: route in `router()` (`api/`, or `api/ops.rs` for
operations), guard first, `audit` on changes, errors as `ApiErr` with a
message a person can act on. Document it in `docs/PROTOCOL.md`. Test both the
allowed and the refused cases (viewer, not elevated, bad input).

**A root-level action**: a variant in `NetdRequest` (`netctl.rs`) and its
handler in `netd_admin/` (validate paths/names again: netd trusts nothing),
a `need_elev()` endpoint that calls it, an audit entry. Tests use `FakeNetd`
(`src/tests/mod.rs`: `test_app_netd`). `netd_protocol_round_trips` keeps the two
sides in agreement.

**A protocol message**: variant in `Control` (`crates/tapkvm-proto/src/lib.rs`)
plus the round-trip test there. Handle it in `stream.rs` (server) and `net.rs`
(client). Document it in `docs/PROTOCOL.md`. Old clients ignore unknown
messages, so add messages and do not change them.

**A database column or table**: new tables go in the schema string in `db/`
(`CREATE TABLE IF NOT EXISTS`). New columns of existing tables go in
`MIGRATIONS` (applied once, idempotent). Never rename or drop: old backups must
still restore. `src/tests/upgrade.rs` opens the databases of 1.0.0 and 1.0.10.

**A board, capture device or encoder**: see the section about a new board in `docs/HARDWARE.md`.
Test it with `scripts/encoder-test.sh` and `scripts/pi-check.sh` on the
hardware.

**A card of the admin page:** a page is `portal/src/pages/<tab>/<page>.vue`, and `lib/pages.ts` has
the menu. A long card is a component in `cards/`. Write the test first
(`*.test.ts`, next to the file). It mounts the page and looks at what a person sees and at what the page sends.

- **Load** with `useLoad()`. It asks for the permission and shows a failure in the list.
- **Actions** go through `guard()`, which shows the error. Use `can()` for the permission.
- **Questions** go through `confirmDialog()` or `ask()`, never through the dialogs of the browser.
- **Forms** are a `PageForm`. It checks each field with the rules in `lib/pure.js` (`validateForm`, `FORM_LIMITS`, the same limits that the server uses). The message is under the field.
- **Lists** are a `DataTable` with a text for an empty list.
- **An address for the card:** `data-section="name"` gives `/system/jobs#name`.
- **Never** use `v-html`, an inline script or a style from another server. The content policy blocks them.

The guards in `portal/src/guards/` look at the source of all pages for these rules. Add a new
action to `guards/permissions.json`. The server tests use the same table to try each action with each group.
Add a line in `docs/USER-GUIDE.md`.

**A secret in a new place on the disk**: add the path to `Sealed::for_config`
(`netd_admin/files.rs`). The file manager then refuses it (D81).

**A keyboard layout for typed text**: one `Layout` in `kvm/layout.rs`, its line in the
tests, and the name in `kvm.layout` of `config_schema.rs` (D73).

**A new kind of device in the hardware inventory**: one function in `hwinfo.rs` that
reads `/sys` or `/proc`, with a fixture test. Never a branch for one board or CPU (D122).

**A command of the desktop client**: one `Action` in `gui/actions.rs` and its menu
entry. **A setting for each server**: a field with a default in `Profile` (`config.rs`).
To see all screens, run `TAPKVM_UI_SHOTS=<folder> cargo run -p tapkvm-client`.
`TAPKVM_RENDERER` (`glow` or `wgpu`) selects how the window is drawn.

**Help text**: a label, one visible help line (`HintText`, at
most 160 characters) and the detail behind a "?" (its `more` slot, never
inside a button). Say what occurs
when the setting changes, with the default, the unit and what can go wrong.
Check the numbers in the code (`config_schema.rs`, the limits of the API). Name
places by tab, sub-page and card with the labels in `portal/src/lib/pages.ts` (*Settings →
Network → Setup hotspot*). Call the system disk "the system disk" (or use the
detected kind). Do not use filler ("simply", "ensure", "robust"…), em dashes
or decision numbers.

The docs follow the same rule. `scripts/lib/check-docs.sh` (rule 7) refuses filler
and em dashes in running text of every current Markdown file. History is not
checked. In the changelogs, only [Unreleased] is checked. Rule 8 does the same for
comments and string literals in the files of the server, the clients and the
scripts. These are Rust, JavaScript, Kotlin, shell and HTML files.

Rule 9 refuses remarks about the state of tests ("untested", "not tested") in Markdown.
Emphasis, brackets and up to two words between do not hide them, and `>` lines count too.
That information has one place, the table "What was tested on real devices" in
docs/TESTING.md. The records and the released changelog sections stay as they are.

`src/tests/help_text.rs` checks every text that a person reads. This includes
pages, scripts, server messages, the help of the settings and the page references in the docs (allowlist:
`src/tests/fixtures/page-refs-allow.txt`, for the menus of other products).

**An alert**: alerts come from the log. A `tracing::warn!` or `error!`
event becomes an alert (`alerts::important` decides which, by level and the
user's *Send* choice). Messages are de-duplicated by their text with numbers
removed (`alerts::dedup_key`), so keep the wording stable. Mention new alerts in
USER-GUIDE.md §11. The bell of the admin page has its own rule:
`bell::alert_for` decides which events it shows, and to whom (D161).

## 9. Work on real hardware

```bash
scripts/deploy-pi.sh <user>@<host> -- --yes    # build for the board's CPU, copy, install (keeps settings)
scripts/pi-smoke.sh <user>@<host>              # services, input, encoder, power + a real stream session
scripts/deploy-pi.sh <user>@<host> --check     # hardware check (C790, encoder, CMA, power, clock)
ssh <user>@<host> sudo journalctl -u tapkvm-server -f
```

- **See the exact pipeline:** `sudo tapkvm-server pipeline` prints what the
  server runs now, or what it would run if it is stopped. *Dashboard* (or `admin status --json` → `.input.pipeline`) shows
  the running one, and `.input.last_error` shows the last failure.
- **Debug a pipeline by hand:** stop the service (`sudo systemctl stop
  tapkvm-server`) and run the `gst-launch-1.0` line yourself. Add or remove one
  element/option at a time, and watch `sudo dmesg -w` for driver errors. Then start the
  service again. Never `dmesg -C` (it erases evidence).
- **More logging:** `[logging] filter = "info,tapkvm_server::input=debug"` in
  `/etc/tapkvm/config.toml`, restart.
- **Ask before you use a device of another person**, and leave it as you found it.
  For example, pi-smoke revokes its temporary device, and hand tests restart the service.
- Write what you found on hardware into `docs/devlog/` with a one-line
  reproducer, and into DECISIONS.md if it changed a design (D46 is an example).

## 10. Fault finding

| Symptom | Where to look |
|---|---|
| Server does not start | `journalctl -u tapkvm-server -b`: config errors name the file, key and line |
| Admin page action fails | Browser devtools → Network: the JSON `error` message. Also *Logs & audit* |
| Test hangs | A missing timeout on new I/O. Run with `-- --nocapture` and `RUST_LOG=debug` |
| Flaky e2e | Leftover state from a previous step, or a TOTP code reused within 30 s (see Gotchas in AGENTS.md) |
| Video stalls only on the Pi | `delivered_fps` in status, `dmesg` for the encoder/receiver, `vcgencmd get_throttled` |

## 11. Code that others (and agents) can pick up

The project is open source. The next reader has possibly never seen
it, and can be a coding agent with only the file in front of it.

- **Every module starts with `//!`**: what it does, why it exists (D-number),
  what it must never do (e.g. "never blocks the video path").
- **Comment the why, not the what.** Hardware quirks, protocol details, limits
  and lessons from failures get a comment where the code depends on
  them. Give the evidence (kernel message, version, D-number). Example:
  `pipeline/video.rs` explains why the Pi encoder must not get CBR.
- **Public items get `///` docs.** Constants that are not obvious tell where the value
  comes from.
- **Errors are for people:** say what failed and what to do
  (`"refusing to demote the last admin"`, not `"invalid state"`).
- **Keep functions testable:** keep pure logic (parsing, quality ladder, EDID,
  HID reports) separate from I/O. Write its unit tests with real captured
  output (e.g. `PI_FMT` in `v4l2.rs` is real `v4l2-ctl` output from a Pi).
- **One source of truth:** if two places must agree, add a consistency test,
  not a comment that asks people to remember. Examples: server and netd, JS and
  HTML, config and docs.
