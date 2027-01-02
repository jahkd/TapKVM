# Roadmap: getting TapKVM ready to open-source

*Written 2026-12-11 from a review in three parts (code organisation and board support, then security, controls, tests and publishing, then the admin page). Update it in the same commit as the work: tick items, add findings.*

The work of these stages is done, except the checks on a device that have the mark ☐. This document now shows how the work went. The current state and the next work are in [HANDOVER.md](HANDOVER.md).

## How the work is organised: two stages (owner, 2026-12-11)

**Stage A: Development.** All parts are *written* in this stage: code, design, unit tests, end-to-end test scripts, docs. Each change must compile, pass lint and pass the fast unit tests (`cargo fmt`, `cargo clippy`, `cargo test`: about a minute). The reason: no work can continue on code that does not build. These are **not** done for each change: the Docker end-to-end suite, the installer container matrix, coverage runs, browser walk-throughs, work on a device. The tests for them are written now and run in Stage B (◐ = written, Stage B checks it).

**Stage B: Test and fix loop.** After Stage A is complete, go through the product function by function, feature by feature (the list at the end of this file). Run what was written, and do manual tests where a person is necessary. Fix what breaks, and run the tests again. One feature is complete before the next starts. Stage B adds only fixes and the tests that pin them.

The phases below are the Stage A backlog, in this order:

| Order | Work | Where |
|---|---|---|
| A1 | Finish what is in progress: preflight utilities, clock/certificate/key repair, installer tool check | 3.7e–3.7g |
| A2 | Split the largest source files | 3.8, 3.9 |
| A3 | Full KVM: external keyboard/mouse adapters, virtual media, power control, macros and layouts, serial console, helpers | 3.7h, 3.7i |
| A4 | System dashboard and the new admin page | Phase 4 |
| A5 | Remaining security items that are code | 1.6 and 1.7, written (D81) |
| A6 | Publishing preparation that is code or text | Phase 5 (licence, contact and history need the owner) |
| A7 | Write the Stage B test plan in full: one end-to-end section and one hands-on checklist for each feature | written: [TEST-PLAN.md](TEST-PLAN.md) |

## Phase 1 — Security fixes before anything is published

| # | Item | State |
|---|---|---|
| 1.1 | **Web terminal, root side:** the helper refuses accounts that do not exist, system accounts and expired accounts. It writes its own audit line. *Changed from the review:* `root` stays permitted (the choice of the owner, D66). The helper does not keep a second copy of the on/off switch. The reason: the file manager and user management already give the server root-equivalent requests. SECURITY.md now tells clearly what the split protects | ✅ |
| 1.2 | **Web terminal, server side:** ends when elevation ends or is locked. At most 2 open terminals. Bad or reused tokens are audited and rate-limited. *Lock* ends the terminal. Elevation that only runs out does not end it (that would stop an upgrade half-way) | ✅ |
| 1.3 | Kernel modules: refuse names that start with `-`. Pass `--` to `modprobe` | ✅ |
| 1.4 | RDP: obey `server.bind`, local/VPN addresses only by default (like RTSP). A time limit on the sign-in handshake. The same timing for every refused sign-in, all of them counted by the limiter | ✅ |
| 1.5 | Port clash: the unencrypted-video port cannot be set to the RDP port | ✅ |
| 1.6 | Hotspot and Wi-Fi passwords off the `nmcli` command line (N2): needs a Pi to test | ◐ **written** (D81): keyfile instead of the command line |
| 1.7 | File manager vs. separation of duties: exclude the data directory of TapKVM (password hashes, authenticator secrets, audit database) or document the exception | ◐ **written** (D81): excluded, enforced in the root helper |
| 1.8 | `.gitignore` (`memory.md`, `*.pem`, `.env`), CI branch name | ✅ |

## Phase 2 — Controls, checks and tests

| # | Item | State |
|---|---|---|
| 2.1 | Security checks page: new checks for RDP on, web terminal on (and its account being root or passwordless-sudo), remote keyboard/mouse on. Also plain-text syslog/MQTT, session limits at their maximum, the age of the last good backup. Also OS update automation on every package manager, database flush health, number of admins | ✅ Remote keyboard/mouse has no separate check: the authenticator check and the audit trail cover it. The freshness of the TapKVM version and stale accounts need data that TapKVM does not keep yet (last sign-in for each user) |
| 2.2 | Docs that are older than the code: permission and group counts, `security.manage` label, TESTING.md suite table and counts, ARCHITECTURE.md module tables. Also the USER-GUIDE section for unencrypted video, the D65/D66 "not yet on the Pi" notes, the PLAN.md status table | ✅ |
| 2.3 | `scripts/check.sh --coverage`: `cargo-llvm-cov`, HTML report in `logs/coverage/`, summary printed. Opt-in (heavy). First run: 66 % of lines from the unit and in-process suites. 1.0.14: 93.5 %, and the `coverage` job of CI fails below the gate in docs/TESTING.md (D142) | ✅ |
| 2.4 | End-to-end sections for D59–D67: cipher order, groups and no-escalation, unencrypted video, crawler blocking, `admin config`, terminal, modules. Also RDP sign-in with FreeRDP, security checks, shares, session times | ✅ 61 new checks, 183 in all. The RDP checks went away with Remote Desktop in 1.3.0 (D186) |
| 2.5 | Unit tests where there are few: `cli.rs`, `netctl.rs`, `netd.rs`, RDP sign-in, `netd_shares.rs`, `audio.rs` | ✅ (`input.rs` and `recording.rs` were already at 69 % and 77 % through the supervisor and ops suites, and stay as they are) |
| 2.6 | JavaScript tests without Node: pure helpers in one file, run from `cargo test` with a Rust JS engine (dev-dependency only) | ✅ `portal/src/lib/pure.js` + `src/tests/js.rs` (D68) |

## Phase 3 — Boards as first-class, one directory each

Goal: to add a board **or an operating system**, "copy a template directory, fill in a manifest, add fixtures". A device is a board plus an OS. The two are described separately, so that any pair works. The design is in the review. Summary:

```
boards/<vendor>/<board>/{board.toml, QUIRKS.md, fixtures/, install.sh?, check.sh?}
boards/TEMPLATE/   boards/README.md (the checklist)
distros/<id>/{os.toml, packages, hooks/}   (raspios, debian, ubuntu, armbian, fedora, arch, …)
scripts/install/NN-*.sh     (setup-pi.sh stays as a thin driver)
scripts/device/{check,smoke,deploy}.sh   (old names stay as wrappers)
crates/tapkvm-server/src/board/      (profile + detection, manifests embedded)
crates/tapkvm-server/src/pipeline/   (backend, encoder, video, audio)
```

| # | Step (each its own commit) | State |
|---|---|---|
| 3.1 | Golden tests for the pipeline text and the protected-module set (no code moves) | ✅ `src/tests/golden.rs` |
| 3.2 | `pipeline.rs` → `pipeline/` (only a move, golden tests unchanged) | ✅ |
| 3.3 | `board/` with `BoardProfile`. Wi-Fi driver, capture modules, protected modules, power monitor, frame-rate caps and gadget hints come from it | ✅ Wi-Fi driver, capture modules, protected modules, power monitor. Frame-rate caps: the caps of the encoder, lowered by the `max_fps_1080` of the profile (D134). The installer and the admin page use the gadget hints |
| 3.4 | `boards/**/board.toml` + fixtures for the Zero W. Tests for fixture and manifest drift | ✅ (model fixture only. The module/sound-card fixtures from the real Zero W are still to copy) |
| 3.5 | `tapkvm-server board env` (the installer asks the binary, and never parses TOML). Installer split into `scripts/install/*` and `distros/*.pkgs`. Verified in the four distro containers and by a second run on the Pi | ✅ containers · ☐ second run on the Pi (it was off the network) |
| 3.6 | Device scripts under `scripts/device/` with wrappers. One shared function from architecture to target | ✅ (`scripts/lib/target.sh`) |
| 3.7 | Directories for Zero 2 W, Pi 3/4/5, RK3588, generic x86 | ✅ (+ `raspberrypi/other`, `generic/linux`) |
| 3.7a | **Operating systems as first-class, one directory each** (owner: not every board runs Raspberry Pi OS). `distros/<id>/` with a manifest (detected from `/etc/os-release` `ID`/`ID_LIKE`), package names, and hooks. Each OS declares four things that the installer and the server must not assume. **Package manager:** apt, dnf, pacman today. Add zypper and apk. **Network stack:** NetworkManager today. Detect and support, or clearly refuse, systemd-networkd/netplan, iwd, ConnMan. **Boot configuration:** Pi `config.txt`, Armbian `armbianEnv.txt`, extlinux/U-Boot overlays, none on x86. **Memory/swap and log tools:** rpi-swap, Armbian zram, zram-generator. Targets: Raspberry Pi OS, Debian, Ubuntu, Armbian, DietPi, Fedora, Arch Linux ARM/Manjaro, openSUSE, Alpine. Alpine (musl + OpenRC) needs service files that are not systemd units. For other systems, the installer prints a clear "not supported yet, here is what's missing", and does not install half. Server side: `sysinfo`, the Security checks page (automatic updates, firewall), Packages and Wi-Fi self-repair read the OS profile. They do not assume Debian. Tests: an installer container run for each OS in `scripts/test-installer.sh`, `os-release` fixtures for detection. Also an "add an OS" checklist next to "add a board" | ✅ Manifests for 10 systems (D69). The installer refuses unsupported ones (Alpine/OpenRC tested in containers). At run time, `distro::runtime` checks what the system really supplies (systemd, NetworkManager, GNU tar, SELinux/AppArmor with restorecon). The root helper refuses a job whose tool is missing, in one sentence. The page and a security check show it (D136). openSUSE is not supported from 1.0.15 (D145). apk installs and OpenRC services: not yet |
| 3.7b | **Name from the router** (owner): links, QR codes, first-run output, Home Assistant and new certificates use `<host>.<the domain the router hands out>`. `.local` only as the fallback (D70) | ✅ |
| 3.7c | **Hotspot only where the hardware can do it** (owner): probe for a Wi-Fi interface and access-point mode. If there is none, refuse with the reason and say it once. Show it on the Wi-Fi page, in the Security checks and in the installer (D70) | ✅ · ☐ try on a device without Wi-Fi |
| 3.7d | **Debian 13 and Ubuntu 26.04 supported** (owner): both in the default installer container test | ✅ package step · ☐ full install on a device |
| 3.7e | **Installer preflight** (owner): check the tools that the installer itself needs. Install the missing ones with the system package manager (apt, dnf, pacman, not Homebrew on devices). PC-side scripts check their tools and print the install command (apt, dnf, pacman, or brew on a Mac) | ◐ written. The tool check ran on Arch in a container and installed `cmp` and `hostname`. The full matrix is in Stage B1 |
| 3.7f | **Old images** (owner): before packages, get a correct clock (NTP, then two web servers that agree if the date is clearly wrong). Get current CA certificates. Repair package sources with expired keys or expired lists, without ever turning signature checks off | ◐ written. Never run against a stale image (Stage B1) |
| 3.7g | **Preflight utilities** (owner): `scripts/preflight/{clock,tools,sources,wifi}.sh`, each one can run alone (report, or `--fix`). One `scripts/preflight.sh` for all. The first steps of the installer call the same code | ◐ written. Report mode run on the development PC only |
| 3.7h | **External keyboard/mouse adapters** (owner: some boards have no keyboard and mouse emulation. Support most of the USB adapters that do it, as a rubber ducky does, for good use). Boards whose USB ports are host-only (Pi 3, Pi 5, most PCs) cannot emulate a keyboard themselves. Then TapKVM drives a small adapter that *is* a USB keyboard/mouse for the HDMI source, over a serial line. The admin tells where it is connected. Plan, step 1: remote-control output becomes one of several back ends behind the same key/pointer interface. The back ends: the built-in USB gadget (today), and **CH9329** UART-to-HID modules (documented serial protocol, the most common ready-made part). Also a **serial HID bridge** for microcontroller boards with native USB (Pi Pico/RP2040, Arduino Leonardo/Pro Micro/ATmega32U4, ESP32-S2/S3). Its small open firmware is kept in `firmware/`. Step 2: Settings → Remote control has the adapter type, a serial port from `/dev/serial/by-id`, the speed and a *Test* button. The *Test* button types nothing: it asks the adapter for its status. Step 3: the root helper gives the server that one port. Step 4: board profiles tell when to suggest an adapter (`usb_gadget.supported = false`). Step 5: tests with a fake serial device for each protocol, and docs with wiring. The same permissions, elevation and audit trail as today (D44). | ◐ **written** (D72). CH9329 and the Pico bridge (firmware compiles), settings, page, API, `admin kvm`, the port grant of the root helper, tests with pretend adapters. Also an Arduino sketch for 32U4/SAMD/ESP32-S2/S3 (**not compiled**), and a Nano RP2040 Connect build. Left: board profiles that suggest an adapter, and Stage B7 with real parts |
| 3.7i | **Full KVM** (owner: full KVM functionality). What a KVM-over-IP box does, and the state of TapKVM. **Have:** live picture and sound. Keyboard, mouse (absolute and relative), touch, gamepad. Paste-as-typing. Sticky modifiers and special keys. One controller at a time with take-over. Permissions, elevation, audit. HDMI-in mode choice (EDID). **Missing:** (a) external keyboard/mouse adapters for boards without a device-capable USB port (3.7h). (b) **Virtual media:** show a disk image or ISO to the source as a USB drive, to boot or install it. This uses the USB mass-storage gadget and needs a device-capable port. (c) **Power control:** press the power and reset buttons of the source and read its power LED. This uses GPIO through an opto-isolator or relay, with the pins named in the board profile. Also Wake-on-LAN. (d) **Key macros and shortcuts** as buttons (Ctrl+Alt+Del, Alt+F4, saved sequences), and keyboard layouts other than US for pasted text. (e) **Serial console** of the source in the web terminal. (f) **Screenshot and clipboard** helpers. (g) Mouse jiggler / keep-awake. Each has its own decision entry, with its own permission and audit actions. (b), (c) and (e) need hardware to test | ◐ (a) to (g) **written** (D72–D77), with unit tests |
| 3.8 | Split the largest files along their section banners: `api.rs`, `netd.rs`, `netd_admin.rs`, `db.rs`, `kvm.rs` (mechanical, one for each commit) | ✅ `api/` (10 files), `db/` (6), `netd/` (4), `netd_admin/` (6), `kvm/` (4). Access matrix and golden snapshots unchanged |
| 3.9 | AGENTS.md, ARCHITECTURE.md, HARDWARE.md "Adding a board", a DECISIONS entry for the layout | ✅ `boards/README.md` "Add a board" and "Board verification" (D136). The page shows the status of the profile, and a test checks it |

## Phase 4 — System dashboard and the new admin page

The layout idea follows NAS dashboards (dark top bar, grouped left navigation, a grid of widgets), with the own styling, colours and logo of TapKVM. The constraints stay: no CDN, no Node on the box (since D225 the page is built with Vue), strict script CSP, works on phones.

| # | Step | State |
|---|---|---|
| 4.1 | Server: one background sampler (3 s ticks only while someone is looking, 60-point RAM history, no SD writes). `GET /api/system/stats`: board, SoC, cores, arch, kernel, OS, uptime. CPU total and for each core, load. Memory and swap. Every thermal zone. Storage for each mount. Network interfaces with rates and Wi-Fi signal. Power flags. Services. Portable sources only (`/proc`, `/sys`), Pi tools as extras. Fixes the shared CPU counter and the `vcgencmd` spawn every 2 s | ◐ **written** (D78: 5 s ticks, 144 points). Not yet compared against a real board |
| 4.2 | CSS: semantic colour tokens, light/dark switch. No markup change | ◐ light/dark/automatic switch **written** (D80). The colours themselves are unchanged |
| 4.3 | Shell: top bar and left navigation (drawer on phones), same pages and ids | ◐ **written**, examined in a browser at desktop and phone width (D79) |
| 4.4 | `app.js` → ES modules for each page, shared render helpers. Consistency tests and Tailwind sources extended | ✅ replaced by the Vue project in `portal/` (D225) |
| 4.5 | Dashboard widgets with hand-drawn SVG sparklines and meters | ◐ **written**, examined against the local test server (D79) |
| 4.6 | Settings and System divided into sub-pages for each navigation group | ◐ **written**, examined in a browser at three widths (D80) |
| 4.7 | No inline styles. `style-src` without `'unsafe-inline'`. ETag for assets | ◐ our inline styles removed. The policy change waits for the terminal component, see D80 |
| 4.8 | USER-GUIDE screenshots and text, CHANGELOG, a DECISIONS entry that replaces the D25 layout | ◐ text and decisions done (D79, D80). Screenshots after Stage B |

## Phase 5 — Publishing

| # | Item | State |
|---|---|---|
| 5.1 | **Licence: MIT** (owner, 2026-12-11). `LICENSE` added, manifests already MIT. Third-party notices (5.2), an SBOM in each release (D90) and the licence in every package | ✅ |
| 5.2 | Third-party notices file (vendored IronRDP crates, xterm.js, fonts, SQLite, openh264, opus…), shipped in packages | ✅ `THIRD_PARTY_NOTICES.md` (generated, `cargo xtask notices`, checked by check.sh). `LICENSE` in every package: .deb, .rpm, tarballs, zips, the macOS app, update packages. `scripts/lib/check-versions.sh --release` checks each one (D142) |
| 5.3 | Private details out of the tree: device and account names, the exact model of the DVR, address-like test fixtures. Also the hardware of the development PC, and quoted conversations in devlogs. **Publish from a fresh history** (the current one has a private author address and the removed text) | ✅ The history was rewritten (D110, C10), and the repository is public |
| 5.4 | Root `SECURITY.md` (how to report, supported versions) with every known limitation in one list. CODE_OF_CONDUCT. A fuller CONTRIBUTING (sign-off, review, branches). Issue and PR templates, including "report a board" | ◐ `SECURITY.md` (private reporting on GitHub) and `CONTRIBUTING.md` exist. Left: CODE_OF_CONDUCT, issue and PR templates |
| 5.5 | Manifests: `repository`, `description`. SPDX headers. Development-only switches (`--dev-http-port`, `--simulate-*`, test backend) behind a feature | ◐ `description` in every crate and `repository` from the workspace. `--dev-http-port` and `--simulate-*` only with the `dev-tools` feature, refused by production builds (D142). The test backend stays in production builds on purpose. It is the source of the Docker demo (`compose.server.yml`) and captures nothing. SPDX headers not added |
| 5.6 | Release process: versioning, tags, changelog cut, signed artefacts and SBOM. CI on the published branch with actions pinned by hash. A dependency update bot | ◐ `scripts/release.sh bump/build/verify` (D90): SemVer tags and a changelog for each part (D190), signed `SHA256SUMS`, SBOM, one-version and licence checks. CI with every action pinned to a commit, time limits and a coverage gate. Also a matrix over every supported distribution (`scripts/test-distros.sh`, D142). GitHub builds a signed draft release from the tag (D160). The branch is public, with a ruleset. Left: required CI checks, and a dependency update bot |
| 5.7 | FAQ and a short threat-model page for new users | ◐ [SECURITY.md](SECURITY.md) has the threat model. Left: the FAQ |

## Stage A2 — Gaps between features (system review, 2026-12-11)

A read-only review of how the features fit together (admin page, command line, server, root helper, apps, installer), after they were built one by one. Every item was checked against the code. **Fix button** means that the Security checks page gets an automated fix in plain code (no AI). Done items have the mark ✅.

### High

| # | Gap | Fix | Fix button |
|---|---|---|---|
| G1 | ✅ When the page turns virtual media on/off, the USB device is not built again. An image stays bootable after "off" (`api/ops.rs` `kvm_set` compares a tuple without `media`) | Add `media` to the tuple. Eject first when turned off. A test that toggles media alone | exists (`media_off`) |
| G2 | ✅ A backup restore or a return after an update dropped audit entries made since | done in D89: the replaced database is kept, and its later entries are carried over at start | — |
| G2b | ✅ A backup restore did not restore the database at all (checksum file of the replaced database) | done in D89 (`db::forget_generations`, test) | — |
| G3 | ✅ Update database copies are readable through the file manager. `--reset` left them | done in D89 (sealed, removed by reset) | — |
| G3b | ✅ Scheduled backups in `backup.dir` (full database) are readable through the file manager | Seal `backup.dir` too (it is a setting: read it when sealing) | — |
| G4 | ✅ The authenticator check ignores accounts that can control the source without the admin page (Remote desktop user group, app sign-ins with `kvm.control`) | Check "authenticator for everyone who can control the source". It fails while Remote Desktop or remote control is on | no (enrolment is personal) |
| G5 | ✅ `--reset` leaves the system files of TapKVM: journald drop-in, kernel-module list, sshd drop-in, share mount units. Nothing applies the journal setting again at start. The check reads the database instead of the system | Reset removes them (and unmounts shares). The server applies the journal setting again at start. The probe reads the real drop-in | yes: "journal setting differs from the system" → apply again |

### Medium

| # | Gap | Fix | Fix button |
|---|---|---|---|
| G6 | ✅ A restore on a new SD card can lock SSH out at the next reboot (sshd drop-in restored, keys not). It also leaves shares, journal setting and modules undone | Restore the drop-in only if a key exists. Create the shares again, apply the journal setting again, restart the helper. Document what is not in a backup | no |
| G7 | ✅ Scheduled backups go to the SD card when the share or USB stick is not mounted | Refuse the system disk unless permitted. The check warns | no |
| G8 | ✅ Backups/recordings to NFS or SMB without encryption go across the network in the clear, with no flag | Add those shares to the *unencrypted links* check | no |
| G9 | ✅ The firewall does not see a new SSH port or hotspot interface until the helper restarts | Complete the plan again on the 5-minute recheck. Test | no |
| G10 | ✅ With firewalld or ufw running, they block the feature ports of TapKVM while the check passes | Probe each port against the other manager and warn | yes: open the port with that tool |
| G11 | ✅ Read-only roles cannot see firewall, SSH keys, update or power settings (reads guarded by write permissions) | Move reads to `settings.view`, keep writes elevated | — |
| G12 | ✅ The access test skipped `module::handler` routes and the firewall/update files | done (all API files checked, a test fails if one is missing) | — |
| G13 | ✅ Home Assistant keys, `firewall.rules` and `kvm.macros` are not in the settings schema. `admin config` cannot get to them, and `config export` leaves them out. The schema test misses subfolders and `format!` keys | Add the keys. Make the scan recursive | — |
| G14 | ✅ Port clashes (RDP/RTSP/unencrypted video/HTTPS) and adapter-vs-console serial clashes are checked only in the handlers of the page. The command line can create them | Move the rules into `validate_together`, used by both | — |
| G15 | ✅ The command line knows only admin/viewer, not the 8 built-in groups | `admin user groups USER G,…` (names or ids), audited. The admin page lists the groups (Clients & users → Permission groups). There is no `admin group list` | — |
| G16 | ✅ The *admins* check counts only security/users managers, not root-equivalent permissions (system, terminal, files, SSH) | Count them | no |
| G17 | ✅ The desktop app cannot run macros (an app token has no way to list them) | Macro names in the `kvm_state` message | — |
| G18 | ✅ Checks without a Fix button where a plain fix exists: hotspot password, passwordless sudo, default passwords, unsaved database | A random hotspot password shown once. `SetSudoNopasswd` with guards. Lock the account (guarded). "Save now" | yes (each) |
| G19 | ✅ The automatic-update check and fix are different for each distribution (apt timers, pacman sync). zypper/apk offered fixes that they cannot run | Probe/enable `apt-daily*.timer`. Offer install fixes only where an install command exists | yes (for each package manager) |
| G20 | ✅ Docs out of date: `uid=tapkvm` in OPERATIONS/SETUP (now `tapkvm`), group lists | Fix the docs | — |

### Low

| # | Gap | Fix |
|---|---|---|
| G21 | ✅ An unconfirmed firewall change that is undone leaves no audit entry. Changes record only a rule count | Audit the undo and the differences |
| G22 | ✅ CLI "save now" and dropping elevation are not audited | Audit them |
| G23 | ✅ `admin config set firewall.enabled=1` skips the confirmation window | Send it through the pending/confirm path |
| G24 | ✅ The `firewall_on` fix needs `compliance.fix`, and the confirmation needs `security.manage`. Thus the system always undoes the change of a custom group | The same permission for both |
| G25 | ✅ App token lifetime is in the config file only, and is not checked | setting + `session_limits` check |
| G26 | ✅ Home Assistant: no power state or wake. *allow control* over unencrypted MQTT is not flagged | Add both. Fix button: "control from Home Assistant off" |
| G27 | ✅ Several Fix buttons write settings directly, and do not call the code of the page (the cause of G1) | Shared setter functions. A test that the fix and the page make the same helper requests |

The tests that come with these fixes each catch a realistic regression. Media toggle alone (G1). Firewall recheck after an SSH port change (G9). Recursive schema scan (G13). Fix-vs-page parity (G27). Reset leaves nothing behind, in the installer container test (G5).

## Stage B — Test and fix, feature by feature

Run after Stage A. For each feature, in this order:

1. Its unit tests.
2. Its end-to-end section in the Docker suite.
3. The hands-on check on a device or in a browser.
4. Fix.
5. Run 1–3 again.
6. Tick.

"Device" means the Pi Zero W of the versions to 1.3.2 (D194), unless another board is named.

| # | Feature | Automated (written in Stage A) | Hands-on |
|---|---|---|---|
| B1 | Installer and preflight | Container matrix of 9 images (`scripts/test-distros.sh`, list in `scripts/lib/distro-images.txt`, D91, D142). The images: Debian 13/12, Ubuntu 26.04/24.04, Fedora 44, Rocky 9, Alma 9/10, Arch. Preflight report and `--fix` | Fresh install and a second run on the device. An old image with a wrong clock and stale keys. A board without Wi-Fi |
| B2 | Board and OS profiles | manifest, fixture and golden tests | `board show` / `os show` on the device. Real fixtures copied from it |
| B3 | Video and audio pipeline | golden pipelines, supervisor suite | Smoke test: 720p30 and 1080p30, sound, HDMI unplug/replug, mode picker |
| B4 | Sign-in, sessions, authenticator, recovery codes | API suite, e2e | browser: sign-in, lock, elevation, session limits |
| B5 | Users, groups, permissions | perms suite, access matrix, e2e | browser: create users in each built-in group, try what they must not do |
| B6 | Apps: pairing, self-signed certificate warning, streaming | stream suite, client tests | desktop app against the device |
| B7 | Remote control: built-in USB, external adapters, macros, layouts | kvm suite, adapter protocol tests with fake serial devices | DVR and a PC as the source. Mouse capture. Each adapter that you have |
| B8 | Virtual media, power control, serial console | unit tests with fake gadget/GPIO/serial | on hardware, with the wiring in the docs |
| B10 | Home Assistant and RTSP | ha suite, e2e with ffmpeg and mosquitto | A Home Assistant instance. An RTSP app on a phone |
| B11 | Wi-Fi, hotspot, name from the router, clock | helper tests, e2e | Hotspot fallback and return. A router with and without a domain. Wi-Fi self-repair |
| B12 | Web terminal, modules, packages, file manager, SSH keys | terminal and ops suites, e2e | browser on the device |
| B13 | Storage, shares, backups, updates, recording | ops suite, e2e | NFS and SMB shares. Backup and restore. An update |
| B14 | Security checks page, audit trail, alerts, log forwarding | compliance tests, e2e | The fix button of every check. Audit verify. A syslog receiver |
| B15 | Dashboard and the new admin page | consistency and JavaScript tests | every page on a phone, a tablet and a desktop, light and dark |
| B16 | Other boards and architectures | cross-builds for every target | the boards that are available |
| B17 | Packaging and publishing | deb install/purge test, SBOM, licence check | a clean clone builds from the README alone |

## Stage C — External audit fixes, then the TapKVM release (owner, 2026-12-12)

An external code audit ([docs/EXTERNAL-AUDIT.md](EXTERNAL-AUDIT.md), 2026-12-12, against `40d7f20`) found 2 High, 8 Medium and 12 Low issues. Most were in backup and restore, the boundary of the root helper, and portability across boards and OSes. The owner also chose a new name, **TapKVM**. This stage comes before the release builds and the Pi. The Pi tests of Stage B then run on TapKVM. Every design choice below gets a `DECISIONS.md` entry that lists the options.

Owner decisions (2026-12-12):
- **Backups are encrypted with AES-256-GCM** on every target. This uses hardware AES where the CPU has it, and a pure-Rust implementation elsewhere. A backup is a few MB, so software speed on ARMv6 is enough.
- **Backups run in the background** and are kept in a backup list on the device. Users can download them from the list.
- **No AI attribution** anywhere in the repository or its history.
- **The git history rewrite and the folder rename happen before the builds**, after a verified zip backup.

| # | Work | Audit items | Notes |
|---|---|---|---|
| C1 | ✅ The backup test of the Docker suite. Storage folder on a fresh install | BKP-1 | Done in the commit of D105. The root cause from the audit, plus a server bug that it showed |
| C2 | ✅ Small fixes | SEC-2, BKP-2, BKP-6, OS-2, OS-3, PORT-4, PORT-7 | With tests. C6 rewrites BKP-7, BKP-9 and LOG-1 (restore paths, bare `etc/` entries, the restore marker) |
| C3 | ✅ Root helper boundary | SEC-1 | Peer-credential check (root, service account or its group, looked up at run time), 1 MiB request cap. Policy inside the helper rejected (D106) |
| C4 | ✅ Portability | PORT-2, PORT-3, PORT-5, PORT-6 (startup self-check), OS-1 | Precise client update keys (`linux-armv6`, `linux-armv7`, `linux-riscv64`, the old `linux-arm` serves ARMv6). The own sudoers rule of TapKVM, and sudo rights read with `sudo -l`. Restore staging on disk on small boards |
| C5 | ✅ Backup format and backup list | BKP-4, BKP-5, Fork 1, Fork 5 | Archive with a manifest (version, board, target, OS), portable and host sections, logical account list (no hashes, no UIDs). AES-256-GCM in chunks, key from Argon2. Machine key for scheduled backups, plus a recovery passphrase. Old plain backups still restore. Backups are made in the background and kept in a backup list with Download, Restore and Delete. Scheduled backups are deleted automatically after 90 days, backups made by hand never. Every action is audited and permission-checked (SOC 2) |
| C6 | ✅ Restore | BKP-3, BKP-8, PORT-1, Forks 2–4 | Staged, verified, atomic swap with rollback. Preflight compares board, target and OS and shows a dry run. Host-bound settings kept. Wi-Fi profiles no longer pinned to an interface (old ones remapped). Sessions and app tokens always revoked. The admin chooses "keep current accounts" (default) or "restore accounts". Accounts replayed from the manifest |
| C7 | ✅ Not yet audited | §7 | SELinux (Fedora/EL) and AppArmor (openSUSE/Ubuntu) effects. 32-bit `time_t` on the ARM targets |
| C8 | ✅ Full check and Docker suite | | Gate before the rename |
| C9 | ✅ Rename the project to TapKVM (D110) | §8 | Verified zip backup first. Crates, binaries, paths (`/etc/tapkvm`, `/var/lib/tapkvm`, `/run/tapkvm`), units, service account, `TAPKVM_*`, cache folder. Also USB/RTSP/MQTT names, new logo and icons. Old installs and old backups migrate |
| C10 | ✅ History rewrite and folder rename | §8 | The new name in old messages and files, private details out, AI trailers removed. The folder becomes `~/projects/tapkvm`. Check and Docker suite again |
| C11 | ✅ Release builds | | Every target, production and development, .deb/.rpm, viewers. Signed release folder `dist/release/1.0.0`, tag `v1.0.0` (2026-12-12) |
| C12 | ✅ Pi testing (video pending an HDMI source) | | Remove the pre-rename install completely, and deploy the TapKVM **development** build. Then Stage B test-and-fix |
| C13 | ✅ **Very last step:** production on the Pi (2026-12-12) | | After all other work is done, wipe the Pi again and deploy the TapKVM **production** build (owner, 2026-12-12) |

## Stage D: the 1.0.14 release (2026-12-14, D142)

| # | Work | State |
|---|---|---|
| D1 | Updates no longer reset a board through the hardware watchdog. A power cut during a save keeps the save. All data is saved before any reboot or restart job | ✅ |
| D2 | Accepted risks: harmful actions ask with the reason instead of refusing. They are audited and can be reset (recordings on a wearing disk, for each folder) | ✅ |
| D3 | Hardware from real probes (`capabilities.rs`, `missing_hardware`, notes on the cards) | ✅ |
| D4 | Network shares that stop answering, folders that the service account cannot write, unmounted shares and drives | ✅ in-process tests and e2e. A share whose server goes away is checked by hand only (docs/TESTING.md) |
| D5 | Files and recordings viewed in the page | ✅ |
| D6 | Viewer: one bar in full screen, Esc always leaves it, Quit asks while controlling. OpenGL where wgpu finds no graphics chip, menu check marks. Kiosk Esc from keyboards plugged in later | ✅ |
| D7 | Admin page audit: permissions for each control, confirmation before deletes and restarts, escaped values. Polls that do not keep a session alive, form limits shared with the server, help text one line each | ✅ |
| D8 | Development switches only in development builds. The `dist/prod/` and `dist/dev/` layout. Every supported distribution in containers. Release bump without a tag until the distributions pass | ✅ |
| D9 | Coverage 93.5 % (from 74 %), gate in CI. No test passes because it skips. Docs check (`scripts/lib/check-docs.sh`). Builds and checks at about 90 % of the machine (`scripts/lib/load.sh`) | ✅ |

**After 1.0.14:**
- The check marks of the View menu while in full screen.
- A Mac as the HDMI source can show a black screen. The fix is an EDID that looks like a real monitor, when a test with a Mac is possible (docs/HANDOVER.md).
- What needs the owner or hardware: docs/HANDOVER.md § Open items.

## Not in this roadmap
Hardware checks that need the hands of the owner are in `docs/HANDOVER.md` → Priorities (Wi-Fi drops, the DVR, other boards). The Android app is published ([ANDROID.md](ANDROID.md)). The app for iPhone and iPad builds from the source ([IOS.md](IOS.md)). Remote Desktop and VNC were removed in 1.3.0 (D186).
