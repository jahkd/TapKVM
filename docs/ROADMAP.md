# Roadmap — getting TapKVM ready to open-source

*Written 2026-12-11 from a three-part review (code organisation and board support; security, controls, tests and publishing; admin page). Update it in the same commit as the work: tick items, add findings.*

Order matters: each phase leaves the tree releasable, and later phases move files that earlier phases fix. Every item ends with `scripts/check.sh` (and `--e2e` where routes or the installer change), docs in the same commit, and a `pi-smoke.sh` run when the video path, the root helper or the installer is touched.

## Phase 1 — Security fixes before anything is published

| # | Item | State |
|---|---|---|
| 1.1 | **Web terminal, root side:** the helper refuses accounts that don't exist, system accounts and expired accounts, and writes its own audit line. *Changed from the review:* `root` stays allowed (owner's choice, D66), and the helper does not keep a second copy of the on/off switch: the file manager and user management already give the server root-equivalent requests, so SECURITY.md now says plainly what the split protects | ✅ |
| 1.2 | **Web terminal, server side:** ends when elevation ends or is locked; at most 2 open terminals; bad or reused tokens are audited and rate-limited. *Lock* ends it; elevation merely running out does not (it would cut an upgrade in half) | ✅ |
| 1.3 | Kernel modules: refuse names starting with `-`; pass `--` to `modprobe` | ✅ |
| 1.4 | RDP: honour `server.bind`, local/VPN addresses only by default (like RTSP), time limit on the sign-in handshake, same timing for every rejected sign-in, all of them counted by the limiter | ✅ (not yet tried on the Pi) |
| 1.5 | Port clash: the unencrypted-video port can't be set to the RDP port | ✅ |
| 1.6 | Hotspot and Wi-Fi passwords off the `nmcli` command line (N2) — needs a Pi to test | ☐ |
| 1.7 | File manager vs. separation of duties: exclude TapKVM's data directory (password hashes, authenticator secrets, audit database) or document the exception | ☐ decision needed |
| 1.8 | `.gitignore` (`memory.md`, `*.pem`, `.env`); CI branch name | ✅ |

## Phase 2 — Controls, checks and tests

| # | Item | State |
|---|---|---|
| 2.1 | Security checks page: new checks for RDP on, web terminal on (and its account being root or passwordless-sudo), remote keyboard/mouse on, plain-text syslog/MQTT, session limits at their maximum, age of the last good backup, OS update automation on every package manager, database flush health, number of admins | ✅ (remote keyboard/mouse: no separate check, it is covered by the authenticator check and the audit trail; TapKVM-version freshness and stale accounts need data TapKVM doesn't keep yet: last sign-in per user) |
| 2.2 | Docs that lag the code: permission and group counts, `security.manage` label, TESTING.md suite table and counts, ARCHITECTURE.md module tables, USER-GUIDE section for unencrypted video, D65/D66 "not yet on the Pi" notes, PLAN.md status table | ✅ |
| 2.3 | `scripts/check.sh --coverage`: `cargo-llvm-cov`, HTML report in `logs/coverage/`, summary printed; opt-in (heavy). First run: 66 % of lines from the unit and in-process suites | ✅ |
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
| 3.3 | `board/` with `BoardProfile`; Wi-Fi driver, capture modules, protected modules, power monitor, frame-rate caps and gadget hints read from it | ✅ Wi-Fi driver, capture modules, protected modules, power monitor. Frame-rate caps still come from the encoder (profile field `max_fps_1080` exists, unused); gadget hints are used by the installer only |
| 3.4 | `boards/**/board.toml` + fixtures for the Zero W; fixture and manifest drift tests | ✅ (model fixture only; module/sound-card fixtures from the real Zero W still to copy) |
| 3.5 | `tapkvm-server board env` (the installer asks the binary, never parses TOML); installer split into `scripts/install/*` and `distros/*.pkgs`; verified in the four distro containers and by a re-run on the Pi | ✅ containers · ☐ re-run on the Pi (it was off the network) |
| 3.6 | Device scripts under `scripts/device/` with wrappers; one shared arch→target function | ✅ (`scripts/lib/target.sh`) |
| 3.7 | Directories for Zero 2 W, Pi 3/4/5, RK3588, generic x86, marked `untested` | ✅ (+ `raspberrypi/other`, `generic/linux`) |
| 3.7a | **Operating systems as first-class, one directory each** (owner: "everything doesn't run on Raspberry Pi OS"): `distros/<id>/` with a manifest (detected from `/etc/os-release` `ID`/`ID_LIKE`), package names, and hooks. Each OS declares four things the installer and the server must not assume: **package manager** (apt, dnf, pacman today; add zypper and apk), **network stack** (NetworkManager today; detect and support or clearly refuse systemd-networkd/netplan, iwd, ConnMan), **boot configuration** (Pi `config.txt`, Armbian `armbianEnv.txt`, extlinux/U-Boot overlays, none on x86), **memory/swap and log tooling** (rpi-swap, Armbian zram, zram-generator). Targets: Raspberry Pi OS, Debian, Ubuntu, Armbian, DietPi, Fedora, Arch Linux ARM/Manjaro, openSUSE, Alpine (musl + OpenRC: needs service files that are not systemd units). The installer prints a clear "not supported yet, here is what's missing" for anything else instead of half-installing. Server side: `sysinfo`, the Security checks page (automatic updates, firewall), Packages, and Wi-Fi self-repair read the OS profile rather than assuming Debian. Tests: installer container run per OS in `scripts/test-installer.sh`, `os-release` fixtures for detection, and an "add an OS" checklist next to "add a board" | ☐ |
| 3.7b | Owner requests during Phase 3 (D70): name from the router's DHCP domain instead of always `.local`; Wi-Fi presence and access-point capability probed, hotspot offered only where possible; Debian 13 and Ubuntu 26.04 in the installer container test | ✅ |
| 3.8 | Split the largest files along their section banners: `api.rs`, `netd.rs`, `netd_admin.rs`, `db.rs`, `kvm.rs` (mechanical, one per commit) | ☐ |
| 3.9 | AGENTS.md, ARCHITECTURE.md, HARDWARE.md "Adding a board", a DECISIONS entry for the layout | ☐ |

## Phase 4 — System dashboard and the new admin page

Layout idea in the spirit of NAS dashboards (dark top bar, grouped left navigation, a grid of widgets), with TapKVM's own styling, colours and logo. Constraints stay: no framework, no Node, no CDN, strict script CSP, works on phones.

| # | Step | State |
|---|---|---|
| 4.1 | Server: one background sampler (3 s ticks only while someone is looking, 60-point RAM history, no SD writes) and `GET /api/system/stats`: board, SoC, cores, arch, kernel, OS, uptime; CPU total and per core, load; memory and swap; every thermal zone; storage per mount; network interfaces with rates and Wi-Fi signal; power flags; services. Portable sources only (`/proc`, `/sys`), Pi tools as extras. Fixes the shared CPU counter and the `vcgencmd` spawn every 2 s | ☐ |
| 4.2 | CSS: semantic colour tokens, light/dark switch; no markup change | ☐ |
| 4.3 | Shell: top bar and left navigation (drawer on phones), same pages and ids | ☐ |
| 4.4 | `app.js` → ES modules per page, shared render helpers; consistency tests and Tailwind sources extended | ☐ |
| 4.5 | Dashboard widgets with hand-drawn SVG sparklines and meters | ☐ |
| 4.6 | Settings and System broken into sub-pages per navigation group | ☐ |
| 4.7 | No inline styles; `style-src` without `'unsafe-inline'`; ETag for assets | ☐ |
| 4.8 | USER-GUIDE screenshots and text, CHANGELOG, a DECISIONS entry superseding the D25 layout | ☐ |

## Phase 5 — Publishing

| # | Item | State |
|---|---|---|
| 5.1 | **Licence** (owner: GPL-3.0 or MIT). Then LICENSE, manifests, SBOM generator, package copyright text, `deny.toml` | ☐ decision needed |
| 5.2 | Third-party notices file (vendored IronRDP crates, xterm.js, fonts, SQLite, openh264, opus…), shipped in packages | ☐ |
| 5.3 | Private details out of the tree: device and account names, the DVR's exact model, address-like test fixtures, the development PC's hardware, quoted conversations in devlogs. **Publish from a fresh history** (the current one carries a private author address and the removed text) | ☐ |
| 5.4 | Root `SECURITY.md` (how to report, supported versions) with every known limitation in one list; CODE_OF_CONDUCT; fuller CONTRIBUTING (sign-off, review, branches); issue and PR templates, including "report a board" | ☐ contact address needed |
| 5.5 | Manifests: `repository`, `description`; SPDX headers; development-only switches (`--dev-http-port`, `--simulate-*`, test backend) behind a feature | ☐ |
| 5.6 | Release process: versioning, tags, changelog cut, signed artefacts and SBOM; CI on the published branch with actions pinned by hash; dependency update bot | ☐ |
| 5.7 | FAQ and a short threat-model page for newcomers | ☐ |

## Not in this roadmap
Hardware checks that need the owner's hands are tracked in `docs/HANDOVER.md` → Priorities (Wi-Fi drops, a full RDP session, the DVR, other boards). iOS/Android apps and RDP for phones stay "later".
