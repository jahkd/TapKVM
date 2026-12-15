# Roadmap: getting TapKVM ready to open-source

*Written 2026-12-11 from a three-part review (code organisation and board support; security, controls, tests and publishing; admin page). Update it in the same commit as the work: tick items, add findings.*

## How the work is organised: two stages (owner, 2026-12-11)

> "Complete all the developments first, then do the testing later: anything code should be done first, unit tests, e2e etc. all completely written, the design too. Then we do testing and bug fixing function by function, feature by feature."

**Stage A — Development.** Everything gets *written*: code, design, unit tests, end-to-end test scripts, docs. During this stage a change must compile, pass lint and pass the fast unit tests (`cargo fmt`, `cargo clippy`, `cargo test`: about a minute), because code that doesn't build can't be built upon. What is **not** done per change any more: the Docker end-to-end suite, the installer container matrix, coverage runs, browser walk-throughs, and anything on a device. Tests for those are written and left to run in Stage B. Each item's state says so: ◐ = written, not yet verified.

**Stage B — Test and fix loop.** After Stage A is complete: go through the product function by function, feature by feature (the list at the end of this file), run what was written, try it by hand where a person is needed, fix what breaks, re-run. One feature is finished before the next starts. Nothing new is added in Stage B except fixes and the tests that pin them.

The phases below are the Stage A backlog, in this order:

| Order | Work | Where |
|---|---|---|
| A1 | Finish what is in flight: preflight utilities, clock/certificate/key repair, installer tool check | 3.7e–3.7g |
| A2 | Split the largest source files | 3.8, 3.9 |
| A3 | Full KVM: external keyboard/mouse adapters, virtual media, power control, macros and layouts, serial console, helpers | 3.7h, 3.7i |
| A4 | System dashboard and the new admin page | Phase 4 |
| A5 | Remaining security items that are code | 1.6 and 1.7, written (D81) |
| A6 | Publishing preparation that is code or text | Phase 5 (licence, contact and history need the owner) |
| A7 | Write the Stage B test plan in full: one end-to-end section and one hands-on checklist per feature | written: [TEST-PLAN.md](TEST-PLAN.md) |

## Phase 1 — Security fixes before anything is published

| # | Item | State |
|---|---|---|
| 1.1 | **Web terminal, root side:** the helper refuses accounts that don't exist, system accounts and expired accounts, and writes its own audit line. *Changed from the review:* `root` stays allowed (owner's choice, D66), and the helper does not keep a second copy of the on/off switch: the file manager and user management already give the server root-equivalent requests, so SECURITY.md now says plainly what the split protects | ✅ |
| 1.2 | **Web terminal, server side:** ends when elevation ends or is locked; at most 2 open terminals; bad or reused tokens are audited and rate-limited. *Lock* ends it; elevation merely running out does not (it would cut an upgrade in half) | ✅ |
| 1.3 | Kernel modules: refuse names starting with `-`; pass `--` to `modprobe` | ✅ |
| 1.4 | RDP: honour `server.bind`, local/VPN addresses only by default (like RTSP), time limit on the sign-in handshake, same timing for every rejected sign-in, all of them counted by the limiter | ✅ (not yet tried on the Pi) |
| 1.5 | Port clash: the unencrypted-video port can't be set to the RDP port | ✅ |
| 1.6 | Hotspot and Wi-Fi passwords off the `nmcli` command line (N2) — needs a Pi to test | ◐ **written** (D81): keyfile instead of the command line; not yet tried on a device |
| 1.7 | File manager vs. separation of duties: exclude TapKVM's data directory (password hashes, authenticator secrets, audit database) or document the exception | ◐ **written** (D81): excluded, enforced in the root helper |
| 1.8 | `.gitignore` (`memory.md`, `*.pem`, `.env`); CI branch name | ✅ |

## Phase 2 — Controls, checks and tests

| # | Item | State |
|---|---|---|
| 2.1 | Security checks page: new checks for RDP on, web terminal on (and its account being root or passwordless-sudo), remote keyboard/mouse on, plain-text syslog/MQTT, session limits at their maximum, age of the last good backup, OS update automation on every package manager, database flush health, number of admins | ✅ (remote keyboard/mouse: no separate check, it is covered by the authenticator check and the audit trail; TapKVM-version freshness and stale accounts need data TapKVM doesn't keep yet: last sign-in per user) |
| 2.2 | Docs that lag the code: permission and group counts, `security.manage` label, TESTING.md suite table and counts, ARCHITECTURE.md module tables, USER-GUIDE section for unencrypted video, D65/D66 "not yet on the Pi" notes, PLAN.md status table | ✅ |
| 2.3 | `scripts/check.sh --coverage`: `cargo-llvm-cov`, HTML report in `logs/coverage/`, summary printed; opt-in (heavy). First run: 66 % of lines from the unit and in-process suites; 1.0.14: 93.5 %, and CI's `coverage` job fails below the gate in docs/TESTING.md (D142) | ✅ |
| 2.4 | End-to-end sections for D59–D67: cipher order, groups and no-escalation, unencrypted video, crawler blocking, `admin config`, terminal, modules, RDP sign-in with FreeRDP, security checks, shares, session times | ✅ 61 new checks, 183 in all (RDP is checked up to protocol negotiation; a full FreeRDP sign-in in the suite is still open) |
| 2.5 | Unit tests where they are thin: `cli.rs`, `netctl.rs`, `netd.rs`, RDP sign-in, `netd_shares.rs`, `audio.rs` | ✅ (`input.rs` and `recording.rs` were already at 69 % and 77 % through the supervisor and ops suites; left as they are) |
| 2.6 | JavaScript tests without Node: pure helpers in one file, run from `cargo test` with a Rust JS engine (dev-dependency only) | ✅ `web/pure.js` + `src/tests/js.rs` (D68) |

## Phase 3 — Boards as first-class, one directory each

Goal: adding a board **or an operating system** is "copy a template directory, fill in a manifest, add fixtures". A device is a board plus an OS; the two are described separately so that any pair works. Design in the review; summary:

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
| 3.2 | `pipeline.rs` → `pipeline/` (pure move; golden tests unchanged) | ✅ |
| 3.3 | `board/` with `BoardProfile`; Wi-Fi driver, capture modules, protected modules, power monitor, frame-rate caps and gadget hints read from it | ✅ Wi-Fi driver, capture modules, protected modules, power monitor. Frame-rate caps: the encoder's, lowered by the profile's `max_fps_1080` (D134); gadget hints are used by the installer and the admin page |
| 3.4 | `boards/**/board.toml` + fixtures for the Zero W; fixture and manifest drift tests | ✅ (model fixture only; module/sound-card fixtures from the real Zero W still to copy) |
| 3.5 | `tapkvm-server board env` (the installer asks the binary, never parses TOML); installer split into `scripts/install/*` and `distros/*.pkgs`; verified in the four distro containers and by a re-run on the Pi | ✅ containers · ☐ re-run on the Pi (it was off the network) |
| 3.6 | Device scripts under `scripts/device/` with wrappers; one shared arch→target function | ✅ (`scripts/lib/target.sh`) |
| 3.7 | Directories for Zero 2 W, Pi 3/4/5, RK3588, generic x86, marked `untested` | ✅ (+ `raspberrypi/other`, `generic/linux`) |
| 3.7a | **Operating systems as first-class, one directory each** (owner: "everything doesn't run on Raspberry Pi OS"): `distros/<id>/` with a manifest (detected from `/etc/os-release` `ID`/`ID_LIKE`), package names, and hooks. Each OS declares four things the installer and the server must not assume: **package manager** (apt, dnf, pacman today; add zypper and apk), **network stack** (NetworkManager today; detect and support or clearly refuse systemd-networkd/netplan, iwd, ConnMan), **boot configuration** (Pi `config.txt`, Armbian `armbianEnv.txt`, extlinux/U-Boot overlays, none on x86), **memory/swap and log tooling** (rpi-swap, Armbian zram, zram-generator). Targets: Raspberry Pi OS, Debian, Ubuntu, Armbian, DietPi, Fedora, Arch Linux ARM/Manjaro, openSUSE, Alpine (musl + OpenRC: needs service files that are not systemd units). The installer prints a clear "not supported yet, here is what's missing" for anything else instead of half-installing. Server side: `sysinfo`, the Security checks page (automatic updates, firewall), Packages, and Wi-Fi self-repair read the OS profile rather than assuming Debian. Tests: installer container run per OS in `scripts/test-installer.sh`, `os-release` fixtures for detection, and an "add an OS" checklist next to "add a board" | ✅ manifests for 11 systems (D69), the installer refuses unsupported ones (Alpine/OpenRC tested in containers); at run time `distro::runtime` checks what the system really provides (systemd, NetworkManager, GNU tar, SELinux/AppArmor with restorecon), the root helper refuses a job whose tool is missing in one sentence, and the page and a security check show it (D136). zypper installs work; apk installs and OpenRC services: not yet |
| 3.7b | **Name from the router** (owner): links, QR codes, first-run output, Home Assistant and new certificates use `<host>.<the domain the router hands out>`; `.local` only as the fallback (D70) | ✅ |
| 3.7c | **Hotspot only where the hardware can do it** (owner): probe for a Wi-Fi interface and access-point mode; refuse with the reason, say it once, show it on the Wi-Fi page, in the Security checks and in the installer (D70) | ✅ · ☐ try on a device without Wi-Fi |
| 3.7d | **Debian 13 and Ubuntu 26.04 supported** (owner): both in the default installer container test | ✅ package step · ☐ full install on a device |
| 3.7e | **Installer preflight** (owner): check the tools the installer itself needs and install missing ones with the system package manager (apt, dnf, pacman; not Homebrew on devices). PC-side scripts check their tools and print the install command (apt, dnf, pacman, or brew on a Mac) | ◐ written (tool check ran on Arch in a container: installed `cmp` and `hostname`); full matrix in Stage B1 |
| 3.7f | **Old images** (owner): before packages, get a sane clock (NTP, then two agreeing web servers if the date is plainly wrong), current CA certificates, and repair package sources with expired keys or expired lists — without ever turning signature checking off | ◐ written; never run against a stale image (Stage B1) |
| 3.7g | **Preflight utilities** (owner): `scripts/preflight/{clock,tools,sources,wifi}.sh`, each runnable alone (report, or `--fix`), one `scripts/preflight.sh` for all; the installer's first steps call the same code | ◐ written; report mode run on the development PC only |
| 3.7h | **External keyboard/mouse adapters** (owner: "some SBCs might not have that kb/mouse emulation… like a rubber ducky, used for good… there are many which do this, support most"). Boards whose USB ports are host-only (Pi 3, Pi 5, most PCs) can't emulate a keyboard themselves. TapKVM then drives a small adapter that *is* a USB keyboard/mouse for the HDMI source, over a serial line; the admin says where it is connected. Plan: (1) remote-control output becomes one of several back ends behind the same key/pointer interface: built-in USB gadget (today), **CH9329** UART-to-HID modules (documented serial protocol; the most common ready-made part), and a **serial HID bridge** for microcontroller boards with native USB (Pi Pico/RP2040, Arduino Leonardo/Pro Micro/ATmega32U4, ESP32-S2/S3) with a small open firmware kept in `firmware/`; (2) Settings → Remote control: adapter type, serial port picked from `/dev/serial/by-id`, speed, a *Test* button (types nothing: asks the adapter for its status); (3) the root helper grants the server that one port; (4) board profiles say when to suggest it (`usb_gadget.supported = false`); (5) tests with a fake serial device per protocol; docs with wiring. Same permissions, elevation and audit trail as today (D44).  | ◐ **written, not tried on hardware** (D72): CH9329 and the Pico bridge (firmware compiles), settings, page, API, `admin kvm`, root-helper port grant, tests with pretend adapters. Also: Arduino sketch for 32U4/SAMD/ESP32-S2/S3 (**not compiled**), Nano RP2040 Connect build. Left: board profiles suggesting an adapter; Stage B7 with real parts |
| 3.7i | **Full KVM** (owner: "we need full KVM functionality"). What a KVM-over-IP box does, and where TapKVM stands. **Have:** live picture and sound; keyboard, mouse (absolute and relative), touch, gamepad; paste-as-typing; sticky modifiers and special keys; one controller at a time with take-over; permissions, elevation, audit; HDMI-in mode choice (EDID); RDP. **Missing:** (a) external keyboard/mouse adapters for boards without a device-capable USB port (3.7h); (b) **virtual media**: present a disk image or ISO to the source as a USB drive (USB mass-storage gadget; needs a device-capable port) to boot or install it; (c) **power control**: press the source's power and reset buttons and read its power LED (GPIO through an opto-isolator or relay; pins named in the board profile), plus Wake-on-LAN; (d) **key macros and shortcuts** as buttons (Ctrl+Alt+Del, Alt+F4, saved sequences) and keyboard layouts other than US for pasted text; (e) **serial console** of the source in the web terminal; (f) **screenshot and clipboard** helpers; (g) mouse jiggler / keep-awake. Each is its own decision entry with its own permission and audit actions; (b), (c) and (e) need hardware to test | ◐ (a) to (g) **written** (D72–D77; not tried on hardware beyond unit tests). ☐ (e) serial console, (f), (g) |
| 3.8 | Split the largest files along their section banners: `api.rs`, `netd.rs`, `netd_admin.rs`, `db.rs`, `kvm.rs` (mechanical, one per commit) | ✅ `api/` (10 files), `db/` (6), `netd/` (4), `netd_admin/` (6), `kvm/` (4); access matrix and golden snapshots unchanged |
| 3.9 | AGENTS.md, ARCHITECTURE.md, HARDWARE.md "Adding a board", a DECISIONS entry for the layout | ✅ `boards/README.md` "Adding a board" and "Verifying a board" (D136), tested/untested and UNVERIFIED counts on the page, a test that a tested profile has nothing UNVERIFIED |

## Phase 4 — System dashboard and the new admin page

Layout idea in the spirit of NAS dashboards (dark top bar, grouped left navigation, a grid of widgets), with TapKVM's own styling, colours and logo. Constraints stay: no framework, no Node, no CDN, strict script CSP, works on phones.

| # | Step | State |
|---|---|---|
| 4.1 | Server: one background sampler (3 s ticks only while someone is looking, 60-point RAM history, no SD writes) and `GET /api/system/stats`: board, SoC, cores, arch, kernel, OS, uptime; CPU total and per core, load; memory and swap; every thermal zone; storage per mount; network interfaces with rates and Wi-Fi signal; power flags; services. Portable sources only (`/proc`, `/sys`), Pi tools as extras. Fixes the shared CPU counter and the `vcgencmd` spawn every 2 s | ◐ **written** (D78: 5 s ticks, 144 points; not yet compared against a real board) |
| 4.2 | CSS: semantic colour tokens, light/dark switch; no markup change | ◐ light/dark/automatic switch **written** (D80); the colours themselves are unchanged |
| 4.3 | Shell: top bar and left navigation (drawer on phones), same pages and ids | ◐ **written**, looked at in a browser at desktop and phone width (D79) |
| 4.4 | `app.js` → ES modules per page, shared render helpers; consistency tests and Tailwind sources extended | ☐ deferred to the browser test pass (B15), see D80 |
| 4.5 | Dashboard widgets with hand-drawn SVG sparklines and meters | ◐ **written**, looked at against the local test server (D79) |
| 4.6 | Settings and System broken into sub-pages per navigation group | ◐ **written**, looked at in a browser at three widths (D80) |
| 4.7 | No inline styles; `style-src` without `'unsafe-inline'`; ETag for assets | ◐ our inline styles removed; the policy change waits for the terminal component, see D80 |
| 4.8 | USER-GUIDE screenshots and text, CHANGELOG, a DECISIONS entry superseding the D25 layout | ◐ text and decisions done (D79, D80); screenshots after Stage B |

## Phase 5 — Publishing

| # | Item | State |
|---|---|---|
| 5.1 | **Licence: MIT** (owner, 2026-12-11). `LICENSE` added; manifests already MIT. Left: third-party notices, SBOM generator, package copyright text | ◐ |
| 5.2 | Third-party notices file (vendored IronRDP crates, xterm.js, fonts, SQLite, openh264, opus…), shipped in packages | ✅ `THIRD_PARTY_NOTICES.md` (generated, `cargo xtask notices`, checked by check.sh) and `LICENSE` in every package: .deb, .rpm, tarballs, zips, the macOS app, update packages; `scripts/lib/check-versions.sh --release` checks each one (D142) |
| 5.3 | Private details out of the tree: device and account names, the DVR's exact model, address-like test fixtures, the development PC's hardware, quoted conversations in devlogs. **Publish from a fresh history** (the current one carries a private author address and the removed text) | ☐ |
| 5.4 | Root `SECURITY.md` (how to report, supported versions) with every known limitation in one list; CODE_OF_CONDUCT; fuller CONTRIBUTING (sign-off, review, branches); issue and PR templates, including "report a board" | ☐ contact address needed |
| 5.5 | Manifests: `repository`, `description`; SPDX headers; development-only switches (`--dev-http-port`, `--simulate-*`, test backend) behind a feature | ◐ `description` in every crate and `repository` from the workspace; `--dev-http-port` and `--simulate-*` only with the `dev-tools` feature, refused by production builds (D142). The test backend stays in production builds on purpose: it is the Docker demo's source (`compose.server.yml`) and captures nothing. SPDX headers not added |
| 5.6 | Release process: versioning, tags, changelog cut, signed artefacts and SBOM; CI on the published branch with actions pinned by hash; dependency update bot | ◐ `scripts/release.sh bump/build/verify` (D90): SemVer tags, changelog cut, signed `SHA256SUMS`, SBOM, one-version and licence checks; CI with every action pinned to a commit, time limits, a coverage gate and a matrix over every supported distribution (`scripts/test-distros.sh`, D142), run locally only. Left for the owner: publish the branch with branch protection; a dependency update bot |
| 5.7 | FAQ and a short threat-model page for newcomers | ☐ |

## Stage A2 — Gaps between features (system review, 2026-12-11)

A read-only review of how the features fit together (admin page, command line, server, root helper, apps, installer) after they were built one by one. Every item was checked against the code. **Fix button** means the Security checks page gets an automated, plain-code fix (no AI). Done items are marked ✅.

### High

| # | Gap | Fix | Fix button |
|---|---|---|---|
| G1 | ✅ Turning virtual media on/off on the page doesn't rebuild the USB device: an image stays bootable after "off" (`api/ops.rs` `kvm_set` compares a tuple without `media`) | add `media` to the tuple; eject first when turned off; test that toggles media alone | exists (`media_off`) |
| G2 | ✅ Restoring a backup or going back after an update dropped audit entries made since | done in D89: the replaced database is kept and its later entries carried over at start | — |
| G2b | ✅ A backup restore didn't restore the database at all (checksum file of the replaced database) | done in D89 (`db::forget_generations`, test) | — |
| G3 | ✅ Update database copies readable through the file manager; `--reset` left them | done in D89 (sealed, removed by reset) | — |
| G3b | ✅ Scheduled backups in `backup.dir` (full database) are readable through the file manager | seal `backup.dir` too (it's a setting: read it when sealing) | — |
| G4 | ✅ The authenticator check ignores accounts that can control the source without the admin page (Remote desktop user group, app sign-ins with `kvm.control`) | check "authenticator for everyone who can control the source"; fails while Remote Desktop or remote control is on | no (enrolment is personal) |
| G5 | ✅ `--reset` leaves TapKVM's system files: journald drop-in, kernel-module list, sshd drop-in, share mount units; nothing re-applies the journal setting at start, and the check reads the database instead of the system | reset removes them (and unmounts shares); the server re-applies the journal setting at start; the probe reads the real drop-in | yes: "journal setting differs from the system" → re-apply |

### Medium

| # | Gap | Fix | Fix button |
|---|---|---|---|
| G6 | ✅ Restore on a new SD card can lock SSH out at the next reboot (sshd drop-in restored, keys not) and leaves shares, journal setting and modules undone | restore the drop-in only if a key exists; re-create shares, re-apply journal setting, restart the helper; document what isn't in a backup | no |
| G7 | ✅ Scheduled backups land on the SD card when the share or USB stick isn't mounted | refuse the system disk unless allowed; the check warns | no |
| G8 | ✅ Backups/recordings to NFS or SMB without encryption cross the network in the clear, unflagged | add those shares to the *unencrypted links* check | no |
| G9 | ✅ The firewall never notices a new SSH port or hotspot interface until the helper restarts | re-complete the plan on the 5-minute recheck; test | no |
| G10 | ✅ With firewalld or ufw running, TapKVM's feature ports are blocked by them while the check passes | probe each port against the other manager and warn | yes: open the port with that tool |
| G11 | ✅ Read-only roles can't see firewall, SSH keys, update or power settings (reads guarded by write permissions) | move reads to `settings.view`, keep writes elevated | — |
| G12 | ✅ The access test skipped `module::handler` routes and the firewall/update files | done (all API files checked; a test fails if one is missing) | — |
| G13 | ✅ Home Assistant keys, `firewall.rules` and `kvm.macros` are not in the settings schema: `admin config` can't reach them and `config export` leaves them out; the schema test misses subfolders and `format!` keys | add the keys; make the scan recursive | — |
| G14 | ✅ Port clashes (RDP/RTSP/unencrypted video/HTTPS) and adapter-vs-console serial clashes are checked only in the page's handlers; the command line can create them | move the rules into `validate_together`, used by both | — |
| G15 | ✅ The command line knows only admin/viewer, not the 8 built-in groups | `admin user groups USER G,…` (names or ids; the groups are listed on the admin page, Clients & users → Permission groups; there is no `admin group list`), audited | — |
| G16 | ✅ The *admins* check counts only security/users managers, not root-equivalent permissions (system, terminal, files, SSH) | count them | no |
| G17 | ✅ The desktop app can't run macros (no way for an app token to list them) | macro names in the `kvm_state` message | — |
| G18 | ✅ Checks without a Fix button where a plain fix exists: hotspot password, passwordless sudo, default passwords, unsaved database | random hotspot password shown once; `SetSudoNopasswd` with guards; lock the account (guarded); "Save now" | yes (each) |
| G19 | ✅ Automatic-update check and fix differ per distribution (apt timers, pacman sync, zypper/apk offered fixes they can't run) | probe/enable `apt-daily*.timer`; offer install fixes only where an install command exists | yes (per package manager) |
| G20 | ✅ Docs out of date: `uid=tapkvm` in OPERATIONS/SETUP (now `tapkvm`), group lists | fix the docs | — |

### Low

| # | Gap | Fix |
|---|---|---|
| G21 | ✅ An unconfirmed firewall change that is undone leaves no audit entry; changes record only a rule count | audit the undo and the differences |
| G22 | ✅ CLI "save now" and dropping elevation aren't audited | audit them |
| G23 | ✅ `admin config set firewall.enabled=1` skips the confirmation window | route it through the pending/confirm path |
| G24 | ✅ The `firewall_on` fix needs `compliance.fix`, confirming needs `security.manage`: a custom group's change is always undone | same permission for both |
| G25 | ✅ App token lifetime is config-file only and not checked | setting + `session_limits` check |
| G26 | ✅ Home Assistant: no power state or wake; *allow control* over unencrypted MQTT isn't flagged | add both; Fix button: "control from Home Assistant off" |
| G27 | ✅ Several Fix buttons write settings directly instead of calling the page's code (how G1 happened) | shared setter functions; a test that fix and page produce the same helper requests |

Tests that come with these fixes (each catches a realistic regression): media toggle alone (G1); firewall recheck after an SSH port change (G9); recursive schema scan (G13); fix-vs-page parity (G27); reset leaves nothing behind, in the installer container test (G5).

## Stage B — Test and fix, feature by feature

Run after Stage A. For each feature: (1) its unit tests, (2) its end-to-end section in the Docker suite, (3) the hands-on check on a device or in a browser, (4) fix, (5) re-run 1–3, (6) tick. "Device" means the Pi Zero W unless another board is named.

| # | Feature | Automated (written in Stage A) | Hands-on |
|---|---|---|---|
| B1 | Installer and preflight | container matrix of 11 images (`scripts/test-distros.sh`, list in `scripts/lib/distro-images.txt`: Debian 13/12, Ubuntu 26.04/24.04, Fedora 44, Rocky 9, Alma 9/10, openSUSE Leap/Tumbleweed, Arch; D91, D142); preflight report and `--fix` | fresh install and re-run on the device; an old image with a wrong clock and stale keys; a board without Wi-Fi |
| B2 | Board and OS profiles | manifest, fixture and golden tests | `board show` / `os show` on the device; real fixtures copied from it |
| B3 | Video and audio pipeline | golden pipelines, supervisor suite | smoke test: 720p30 and 1080p30, sound, HDMI unplug/replug, mode picker |
| B4 | Sign-in, sessions, authenticator, recovery codes | API suite, e2e | browser: sign-in, lock, elevation, session limits |
| B5 | Users, groups, permissions | perms suite, access matrix, e2e | browser: create users in each built-in group, try what they may not do |
| B6 | Apps: pairing, self-signed certificate warning, streaming | stream suite, client tests | desktop app against the device |
| B7 | Remote control: built-in USB, external adapters, macros, layouts | kvm suite, adapter protocol tests with fake serial devices | DVR and a PC as the source; mouse capture; each adapter owned |
| B8 | Virtual media, power control, serial console | unit tests with fake gadget/GPIO/serial | on hardware, with the wiring in the docs |
| B9 | Remote Desktop | unit, e2e negotiation, a scripted client session | Windows/Mac/Remmina session by hand |
| B10 | Home Assistant and RTSP | ha suite, e2e with ffmpeg and mosquitto | a Home Assistant instance; an RTSP app on a phone |
| B11 | Wi-Fi, hotspot, name from the router, clock | helper tests, e2e | hotspot fallback and return; a router with and without a domain; Wi-Fi self-repair |
| B12 | Web terminal, modules, packages, file manager, SSH keys | terminal and ops suites, e2e | browser on the device |
| B13 | Storage, shares, backups, updates, recording | ops suite, e2e | NFS and SMB shares; backup and restore; an update |
| B14 | Security checks page, audit trail, alerts, log forwarding | compliance tests, e2e | every check's fix button; audit verify; a syslog receiver |
| B15 | Dashboard and the new admin page | consistency and JavaScript tests | every page on a phone, a tablet and a desktop, light and dark |
| B16 | Other boards and architectures | cross-builds for every target | whichever boards are available |
| B17 | Packaging and publishing | deb install/purge test, SBOM, licence check | a clean clone builds from the README alone |

## Stage C — External audit fixes, then the TapKVM release (owner, 2026-12-12)

An external code audit ([docs/EXTERNAL-AUDIT.md](EXTERNAL-AUDIT.md), 2026-12-12, against `40d7f20`) found 2 High, 8 Medium and 12 Low issues, mostly in backup and restore, the root helper's boundary, and portability across boards and OSes. The owner also chose a new name, **TapKVM**. This stage comes before the release builds and the Pi; Stage B's Pi tests then run on TapKVM. Every design choice below gets a `DECISIONS.md` entry listing the options.

Owner decisions (2026-12-12):
- **Backups are encrypted with AES-256-GCM** on every target (hardware AES where the CPU has it, a pure-Rust implementation elsewhere; a backup is a few MB, so software speed on ARMv6 is fine).
- **Backups run in the background** and are kept in a backup list on the device, from which they can be downloaded.
- **No AI attribution** anywhere in the repository or its history.
- **The git history rewrite and the folder rename happen before the builds**, after a verified zip backup.

| # | Work | Audit items | Notes |
|---|---|---|---|
| C1 | ✅ Docker suite's backup test; storage folder on a fresh install | BKP-1 | Done in D105's commit; the audit's root cause plus a server bug it uncovered |
| C2 | ✅ Small fixes | SEC-2, BKP-2, BKP-6, OS-2, OS-3, PORT-4, PORT-7 | With tests. BKP-7, BKP-9 and LOG-1 (restore paths, bare `etc/` entries, the restore marker) are rewritten by C6 |
| C3 | ✅ Root helper boundary | SEC-1 | Peer-credential check (root, service account or its group, looked up at run time), 1 MiB request cap; policy inside the helper rejected (D106) |
| C4 | ✅ Portability | PORT-2, PORT-3, PORT-5, PORT-6 (startup self-check), OS-1 | Precise client update keys (`linux-armv6`, `linux-armv7`, `linux-riscv64`; old `linux-arm` serves ARMv6); TapKVM's own sudoers rule and sudo rights read with `sudo -l`; restore staging on disk on small boards |
| C5 | ✅ Backup format and backup list | BKP-4, BKP-5, Fork 1, Fork 5 | Archive with a manifest (version, board, target, OS), portable and host sections, logical account list (no hashes, no UIDs); AES-256-GCM in chunks, key from Argon2; machine key for scheduled backups plus a recovery passphrase; old plain backups still restore; backups made in the background and kept in a backup list with Download, Restore and Delete; scheduled backups deleted automatically after 90 days, backups made by hand never; every action audited and permission-checked (SOC 2) |
| C6 | ✅ Restore | BKP-3, BKP-8, PORT-1, Forks 2–4 | Staged, verified, atomic swap with rollback; preflight compares board, target and OS and shows a dry run; host-bound settings kept; Wi-Fi profiles no longer pinned to an interface (old ones remapped); sessions and app tokens always revoked; the admin chooses "keep current accounts" (default) or "restore accounts"; accounts replayed from the manifest |
| C7 | ✅ Not yet audited | §7 | SELinux (Fedora/EL) and AppArmor (openSUSE/Ubuntu) effects; 32-bit `time_t` on the ARM targets |
| C8 | ✅ Full check and Docker suite | | Gate before the rename |
| C9 | ✅ Rename the project to TapKVM (D110) | §8 | Verified zip backup first; crates, binaries, paths (`/etc/tapkvm`, `/var/lib/tapkvm`, `/run/tapkvm`), units, service account, `TAPKVM_*`, cache folder, USB/RTSP/MQTT names, new logo and icons; old installs and old backups migrate |
| C10 | ✅ History rewrite and folder rename | §8 | the new name in old messages and files, private details out, AI trailers stripped; folder becomes `~/projects/tapkvm`; check and Docker suite again |
| C11 | ✅ Release builds | | Every target, production and development, .deb/.rpm, viewers; signed release folder `dist/release/1.0.0`, tag `v1.0.0` (2026-12-12) |
| C12 | ✅ Pi testing (video pending an HDMI source) | | Remove the pre-rename install completely, deploy the TapKVM **development** build, then Stage B test-and-fix |
| C13 | ✅ **Very last step:** production on the Pi (2026-12-12) | | After everything else is done: wipe the Pi again and deploy the TapKVM **production** build (owner, 2026-12-12) |

## Stage D: the 1.0.14 release (2026-12-14, D142)

| # | Work | State |
|---|---|---|
| D1 | Updates no longer reset a board through the hardware watchdog; a power cut during a save keeps the save; everything saved before any reboot or restart job | ✅ |
| D2 | Accepted risks: harmful actions ask with the reason instead of refusing, audited and resettable (recordings on a wearing disk per folder) | ✅ |
| D3 | Hardware from real probes (`capabilities.rs`, `missing_hardware`, notes on the cards) | ✅ |
| D4 | Network shares that stop answering, folders the service account can't write, unmounted shares and drives | ✅ in-process tests and e2e; a share whose server goes away is checked by hand only (docs/TESTING.md) |
| D5 | Files and recordings viewed in the page | ✅ |
| D6 | Viewer: one bar in full screen, Esc always leaves it, Quit asks while controlling, OpenGL where wgpu finds no graphics chip, menu check marks; kiosk Esc from keyboards plugged in later | ✅ |
| D7 | Admin page audit: permissions per control, confirms before deletes and restarts, escaped values, polls that don't keep a session alive, form limits shared with the server, help text one line each | ✅ |
| D8 | Development switches only in development builds; the `dist/prod/` and `dist/dev/` layout; every supported distribution in containers; release bump without a tag until the distributions pass | ✅ |
| D9 | Coverage 93.5 % (from 74 %), gate in CI; no test passes by skipping; docs check (`scripts/lib/check-docs.sh`); builds and checks at about 90 % of the machine (`scripts/lib/load.sh`) | ✅ |

**After 1.0.14:**
- The full-screen exit button reads "Exit fullscreen" in the admin page and "Exit full screen" in the client: pick one wording.
- The View menu's check marks while in full screen.
- A Mac as the HDMI source can show a black screen: an EDID that looks like a real monitor, once it can be tested with a Mac (docs/HANDOVER.md).
- What needs the owner or hardware: docs/HANDOVER.md § Pending.

## Not in this roadmap
Hardware checks that need the owner's hands are tracked in `docs/HANDOVER.md` → Priorities (Wi-Fi drops, a full RDP session, the DVR, other boards). iOS/Android apps and RDP for phones stay "later".
