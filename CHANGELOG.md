# Changelog

All notable changes to TapKVM. Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versioning: [SemVer](https://semver.org/).
- Add entries under **[Unreleased]** in the same change that makes them.
- Sections: Added / Changed / Fixed / Security / Removed.
- Design rationale lives in `docs/DECISIONS.md` (D-numbers); session detail lives in `docs/devlog/`.

## [Unreleased]

### Added
- **Apps: self-signed certificate warnings with Accept / Reject (D41).** First contact shows the fingerprint with Accept / Reject; a **changed** certificate no longer needs removing and re-adding the server — the app stops, shows old and new fingerprints and lets the user accept (re-pin, reconnect) or reject. `tapkvm-client play` asks on a terminal; new `tapkvm-client trust <server> [--fingerprint …]`.
- **Automatic clock correction and time-skew fix (D40):** netd adds DHCP-announced and router NTP servers to timesyncd; HTTPS-`Date` time from several agreeing sources when NTP is blocked; the clock never goes back behind the last trusted time after a power cut; an admin's browser time is used at sign-in (TOTP checked at the browser's time while the server clock is untrusted, then the clock is corrected); Settings → Time card with skew display, "Sync now" and "Set clock from this browser".
- **Server operations (D39, G1–G4, G6, G8–G10, G12–G14, G18):**
  - systemd `Type=notify` + `WatchdogSec=60` with a lock/DB health probe (hangs are restarted, not only crashes);
  - clock check (kernel NTP flag, implausible dates) on the dashboard, in TOTP errors and the log; setup enables `systemd-timesyncd`;
  - 10 one-time TOTP recovery codes (hashed; accepted wherever a TOTP code is; regenerate with elevation);
  - signed-in sessions view: web sessions and app sign-ins, sign out one or "everywhere else";
  - "no picture" diagnosis (no signal / unsupported mode / probably HDCP) on the dashboard and to clients as optional `Status.hint`;
  - alerts by webhook, ntfy or e-mail (via `curl`), batched, de-duplicated, retried while offline; test button;
  - scheduled daily/weekly backups through netd into a folder (USB), rotated; reminder after 30 days without a backup;
  - install your own TLS certificate (validated) and revert to self-signed;
  - client builds published on the server for `tapkvm-client update` (`/api/client/update`, `/api/client/download/{platform}`);
  - server-side recording to Matroska (no re-encoding; refuses the SD card; RAM folder capped at 100 MB);
  - Prometheus `/metrics` with a scrape token;
  - remote syslog (RFC 5424 over UDP);
  - power/throttling monitor ("power problem" warnings).
- **Web GUI:** attention banners, recording controls, backup schedule, TLS certificate, metrics token, client builds, sessions, alerts/syslog form, recovery codes, browser snapshot (PNG).
- **Clients** show the server's diagnosis hint (GUI overlay, headless log).
- **Client (G5, G7, G12):**
  - GUI volume slider and mute (keys **M**, **+**/**−**), remembered in `client.toml`; statistics overlay (**S**); PNG snapshot of the current picture (**P**, built-in encoder);
  - GUI A/V sync: audio follows the displayed video using frame pts (40 ms ahead / 80 ms behind dead band), reset on discontinuity, encoder restart and pause;
  - `tapkvm-client update [server] [--check]`: self-update from the server over the pinned connection, verified by size and SHA-256, atomic executable swap; the GUI shows a notice when a newer client is available.
- docs: feature-gap review (docs/HANDOVER.md § Feature gaps, G1–G18) and D39.
- **Packages (G11):** `scripts/package.sh` (`make package`) builds `.deb`s for `tapkvm-server` and the headless `tapkvm-client` (armhf from the ARMv6 build so it runs on every Pi, arm64, amd64), `TapKVM.app` + `.dmg` (macOS, ad-hoc signed) and a Windows zip with a per-user `install.ps1` (Start menu, Apps entry, `-Uninstall`). Installing the server package never runs the Pi setup; it points to `/usr/share/tapkvm/setup-pi.sh`. The client package ships an optional, disabled `tapkvm-client-tv.service` for Pi TV boxes. `scripts/package.sh verify-deb` installs and purges them in a clean Debian container.
- **Supply chain (G15):** `deny.toml` + `cargo deny check` (licenses allow-list, RustSec advisories, no OpenSSL, crates.io only) in `scripts/check.sh` (when installed; `--deny` to require, `--no-deny` to skip) and CI; `scripts/bootstrap.sh --with-deny` installs the pinned cargo-deny. `scripts/sbom.py` writes a CycloneDX 1.5 SBOM (`dist/sbom.cdx.json`) with purls, SHA-256 checksums and licenses; shipped in packages and releases.
- **Fuzzing (G16):** deterministic robustness tests (random + mutated inputs, round-trip/chunking invariants) for the Annex-B and Ogg parsers, `FrameHeader::decode` and `Control` JSON; a cargo-fuzz crate in `fuzz/` with four targets (docs/TESTING.md §1a).
- **Developer environment system** (D38):
  - `scripts/bootstrap.sh` (Linux: apt/dnf/pacman/zypper; macOS: Homebrew) and `scripts/bootstrap.ps1` (Windows): native, re-runnable setup with full logs in `logs/`;
  - project-local Rust (`scripts/rust-env.sh` / `rust-env.ps1`);
  - `scripts/doctor.sh` environment report;
  - `scripts/check.sh` verification gate (`--quick`, `--e2e`);
  - versioned git hooks (`.githooks`);
  - `scripts/dev-server.sh`;
  - `Makefile` shortcuts.
- **Takeover docs:** `AGENTS.md`, `docs/DEV.md`, `docs/HANDOVER.md`, `CONTRIBUTING.md`, `docs/devlog/`, this changelog.
- **Server `tapkvm-server`:**
  - HDMI capture via GStreamer subprocesses (TC358743 / UVC / macOS / Windows / test pattern);
  - input supervisor with recovery ladder and no-signal handling;
  - auto-quality ladder (1080p30 / 720p60 max);
  - multi-viewer hub with GOP cache and lag control;
  - Opus audio with I2S hot-detect;
  - EDID generator with 30→25 fps fallback.
- **Security:**
  - argon2id accounts, device tokens and pairing codes;
  - optional TOTP with replay protection;
  - 20-minute elevation for very serious actions;
  - CSRF, rate limiting, 30-minute web idle timeout;
  - hash-chained audit trail.
- **Storage:** whole database in RAM with read-back-verified flushes, previous generation kept, corruption fallback, data-dir lock.
- **Root helper `netd`:**
  - Wi-Fi watchdog and setup hotspot with captive portal;
  - SSH authorized_keys / keygen / sshd settings;
  - Linux users;
  - whole-filesystem file manager;
  - backup/restore, diagnostics, self-update with automatic rollback.
- **Admin CLI** `tapkvm-server admin …` over a root-only socket (works offline on the DB file when the server is stopped).
- **Admin web GUI:** Tailwind CSS 4, plain JS, strict CSP. Pages: dashboard, WebCodecs live preview, clients/users/devices, system, files, logs & audit, settings.
- **Native client `tapkvm-client`:**
  - GUI build (egui, openh264, pure-Rust Opus, cpal);
  - headless build (GStreamer hardware playback for Pis, record, stats);
  - certificate pinning, mDNS discovery, reconnect.
- **Deployment:** `scripts/setup-pi.sh` (Pi OS Lite, SD-card protection), systemd units, Docker images and compose files (server, CLI client, GUI client, e2e test), cross builds (static musl, zig), CI workflow, vendoring.
- **Tests:** in-process integration suites for the REST API (15), viewer WebSocket (9) and input supervisor with a fake `gst-launch-1.0` (4), plus new unit tests. 94 tests in total (from 60).

### Fixed
- Annex-B parser: SPS/PPS sent before an AUD were dropped while the access unit was still flagged as carrying config.
- Client Ogg writer: packets of 65 025 bytes or more were written as a corrupt page (now continued on the next page).
- Web self-update and rollback replaced `/usr/local/bin/tapkvm-server` even when another binary was running (e.g. the `.deb` in `/usr/bin`).
- Recordings: audio packets arriving together got duplicate timestamps.
- e2e: stale Docker volumes broke a second run; the HDMI-loss check no longer depends on timing.
- Non-16:9 sources (16:10, 5:4, ultrawide) were squashed into 16:9 by the quality ladder. Scaling now fits within 1920×1080 / 1280×720 while preserving the aspect ratio, with even dimensions.
- Adding or removing an SSH key rewrote `authorized_keys` with only the lines TapKVM could parse, **silently deleting comments, certificate keys and other key types**. Edits now change only the affected line; certificate keys are listed too.
- A bare IPv6 address (`fe80::1`) entered in the client became the unreachable `fe80::1:443`. It's now bracketed (`[fe80::1]:443`).
- The HTTP→HTTPS redirect mangled IPv6 `Host` headers (`[fe80::1]:80` → `https://[fe80/…`). Hosts are now parsed properly, and anything unexpected is rejected.
- The compiled GUI CSS changed whenever unrelated files (Rust code, docs) changed, because Tailwind scanned the whole repository. Scanning is now limited to the GUI files (29.9 KB, down from 31.3 KB).
- Clients sent `client_stats` before `auth`, so concurrent viewers were randomly rejected. The client now waits for `auth_ok`, and the server ignores harmless pre-auth messages.
- Offline database edits could be overwritten by a running server. They are now refused through an exclusive data-dir lock.
- Test-pattern pipeline failed on GStreamer installs without the pango plugin. The clock overlay is now optional.
- Cross-build and dev scripts failed with root-owned Docker cache volumes. The cache now lives in `.cache/cargo`.
