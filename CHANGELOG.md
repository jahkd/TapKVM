# Changelog

All notable changes to TapKVM. Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versioning: [SemVer](https://semver.org/).
- Add entries under **[Unreleased]** in the same change that makes them.
- Sections: Added / Changed / Fixed / Security / Removed.
- Design rationale lives in `docs/DECISIONS.md` (D-numbers); session detail lives in `docs/devlog/`.

## [Unreleased]

### Added
- **GPU and video-engine encoders (D48):** NVIDIA NVENC (`nvh264enc`), AMD/Intel VA-API (`vah264enc`, `vah264lpenc`), Intel Quick Sync (`qsvh264enc`), NVIDIA Jetson (`nvv4l2h264enc`), NXP i.MX 8M Plus (`vpuenc_h264`), and Vulkan Video (`vulkanh264enc`, experimental, only when configured). Picked automatically after the SoC encoders; 1080p60 on all of them. NVENC and AMD VA-API verified with TapKVM's pipeline on real hardware. The installer adds VA-API drivers on x86; `pi-check.sh` lists every encoder it finds.
- **Other boards (D47, docs/HARDWARE.md):** built-in HDMI inputs with DV timings (`hdmirx` backend, e.g. Rockchip RK3588: board EDID kept, pixel format read from the device); Rockchip MPP encoder (`mpph264enc`); RISC-V 64 builds (`riscv64gc-unknown-linux-musl`); automatic switch to software x264 when a hardware encoder fails 8 times in a row (until restart); 1080p60 with Rockchip MPP. The installer skips Pi-only steps on other boards and leaves existing zram (Armbian) alone; `pi-check.sh` lists capture devices and the chosen encoder there; `deploy-pi.sh` handles RISC-V and x86-64. Untested on those boards.
- **Full remote control, including drag and touch (D44):** dragging works like a real mouse (presses land where you touch, every move while a button is held is sent and the path between samples is filled in, so drawing the DVR's unlock pattern works); touch on phones (tap = click, touch and move = drag, hold = right-click; no page scrolling while in control); a "type text" box and Enter/Esc/Backspace/Tab/arrow buttons for phones; the **desktop app** can take control too (toolbar button, Ctrl+Alt+R releases). `tapkvm-server admin settings set` accepts `kvm.*` and `video.edid_profile` (validated like the GUI).
- **HDMI input mode picker (D45):** Settings → HDMI input mode chooses what the C790 offers the source: 1080p 30/25/24 Hz (24 also covers 23.976 film rate) or 720p 60/50 Hz, or automatic. Saving re-sends the EDID so the source switches right away. 1080p 50/60 is not offered (beyond the Pi Zero's capture link and encoder).
- **Remote keyboard/mouse for the HDMI source (D44):** on a Pi Zero the USB data port becomes a USB keyboard + mouse (USB gadget, created by tapkvm-netd; `setup-pi.sh` enables `dwc2` peripheral mode, `--no-usb-gadget` to opt out). Admins click and type on the Live preview ("Take control"): absolute or relative mouse, one controller at a time with take-over, keys released on release/disconnect/blur/10 min idle, audited. Settings → Remote control. New stream messages `kvm_*` (older clients ignore them).
- **Phone RTSP players (D43):** the camera now also serves RTP over **UDP** (what VLC and ExoPlayer-based apps try first), so free players like VLC for iOS/Android work with default settings; creating a login shows a **QR code** with the full stream address. Verified with ffmpeg and GStreamer over UDP and TCP.
- **Home Assistant (D43):** optional RTSP camera (`rtsp://<box>:8554/stream`, H.264 + Opus repackaged without re-encoding, Digest login, TCP only, home network/VPN only) for Home Assistant's Generic Camera and players like VLC; stream-only **Home Assistant logins** (created by an elevated admin, revocable, not TapKVM users); optional MQTT status card via discovery (HDMI input/signal, resolution, viewers, audio, recording, temperature, power, Wi-Fi) with an opt-in recording switch and HDMI-rescan button. Settings → Home Assistant. Tested with ffmpeg and a real Mosquitto broker.
- **`scripts/pi-check.sh`:** read-only hardware check on the Pi: overlay and its config.txt section, TC358743 probe, capture mode (classic or media-controller), HDMI mode, hardware encoder, CMA, swap, power/throttling, clock, network; `--capture` grabs 30 test frames. Writes a report to `/tmp/tapkvm-pi-check.txt`.
- **`scripts/deploy-pi.sh`:** install or update a Pi from the PC in one command (detects the Pi's CPU, builds, copies, runs the installer; `--check` runs the hardware check).
- **Media-controller capture kernels (D42):** EDID, DV timings and HDMI controls go to the TC358743 subdevice when `/dev/video0` is media-controller based, and the pad formats are set with `media-ctl` after each timing lock. Classic kernels are unchanged.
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

### Changed
- **Remote mouse defaults to relative (D44):** a standard USB mouse, like a wireless keyboard/mouse receiver (which works on the owner's DVR), is the most compatible; it moves in steps of 8 to stay below pointer acceleration. Absolute stays available in Settings → Remote control.
- **Project tooling is Rust now:** `scripts/sbom.py` and `scripts/upgrade-deps.py` are replaced by `cargo xtask sbom` (same SBOM content) and `cargo xtask upgrade-deps`; the Windows package zip is written by `cargo xtask zip` (reproducible). Python is no longer needed to build, test or package TapKVM. `.cargo/config.toml` (the alias) is now tracked; `scripts/vendor.sh` keeps it.

### Fixed
- **No video on Raspberry Pi OS Trixie (D46):** the hardware encoder refused to start (`Failed enabling i/p port, ret -3`) because of CBR rate control and duplicate profile/level settings; now VBR with the bitrate target and profile/level only in the caps. The capture caps now carry the colorimetry the device reports (fixes "Device wants bt601 colorimetry"). Verified on a Pi Zero W: 720p60 capture → hardware H.264.
- **HDMI input on Raspberry Pi OS Trixie:** the EDID was never written, so sources sent no picture: `v4l2-ctl` 1.30 dropped `--fix-edid-checksums` (TapKVM computes the checksums itself). Found on the first real Pi Zero W install.
- **Re-running the installer reset the setup-hotspot password** to the default (or to `HOTSPOT_PASSWORD`) even if it had been changed in the web GUI. It is now written only on a first install or when a new one is given.
- The installer no longer prints the hotspot password, and passes it to `tapkvm-server init` through the environment (`TAPKVM_HOTSPOT_PASSWORD`) instead of the command line. `deploy-pi.sh` asks for it on a first install (hidden, twice) and sends it as SSH input.
- Pi (32-bit musl) build warning: setting the clock no longer uses the deprecated `libc::time_t`; a time that doesn't fit is an error instead of wrapping.
- `pi-check.sh` falsely warned "TC358743 not in the running device tree" on the Zero W.
- **Remote keyboard (D44), found in a browser test:** Shift/Ctrl/Alt/Cmd are now taken from every key event too, so Shift+A arrives as a capital A even when the browser sends no separate Shift press (e.g. Shift held before the page had focus); keys whose code the browser leaves empty (on-screen/phone keyboards, some remote tools) are mapped from the key name.
- **EDID conformity:** the generated EDID failed `edid-decode`'s conformity check (no sRGB flag, no Video Capability Data Block, overscan flags). Fixed for every profile; sources can now signal RGB/YCbCr full or limited range (fewer washed-out pictures) and DVR menus are marked underscanned (not cropped).
- **Wi-Fi watchdog with a direct Ethernet cable:** any connected Ethernet used to count as "online", so with the Pi wired only to a DVR (no gateway) a Wi-Fi drop never brought up the setup hotspot. Ethernet now counts only when it has a default gateway; the status also reports `ethernet_link`.
- **Installer:** boot overlays are added under an `[all]` section; appended after a model filter such as `[cm4]` they would have applied to that model only.
- **Installer on Raspberry Pi OS Trixie:** keeps Trixie's own zram swap (`rpi-swap`) instead of adding a second zram device; setup guide notes the slow first boot and cloud-init.
- **Security:** wrong authenticator/recovery codes are now limited per user (5 per 10 min) at sign-in, elevation and TOTP-off; before, a known password reset the limiter and elevation had no limit.
- **Clock (D40):** browser-time corrections at sign-in could move the clock anywhere (incl. backwards); now forward-only, bounded, never below the last trusted time, and skipped when TOTP proves the server clock. Age-based pruning pauses while the clock is untrusted (a wrong clock could delete sessions/logs/audit); backward moves clamp TOTP steps; backups stay due if the last one is dated in the future. Unverified HTTPS time is capped and not trusted; the unverified fallback also covers stale-but-plausible clocks.
- Turning the authenticator off always failed when the session was not yet elevated (the code was consumed by the elevation prompt).
- Database flush could drop the "security change" flag for a write that arrived during the snapshot, or after a failed write (no 10 s retry).
- HDCP / unsupported-mode hint flickered and alternated between diagnoses.
- Signing out an app session didn't disconnect its live stream; a viewer's session no longer needs elevation to sign out.
- Recording did disk I/O on the async workers (a stuck USB drive could stall streaming); it now runs on its own thread with a bounded queue.
- Alerts: failed retries used up the hourly cap and dedup suppressed undelivered messages.
- Scheduled backup: the server could delete the DB snapshot while netd was still archiving it (timeouts aligned; netd refuses a missing snapshot).
- Server compared pre-release versions as text (rc.9 > rc.10), unlike the client.
- "Wi-Fi management is disabled" was shown for any missing system helper (files, SSH, backups…); clearer message.
- Test harness ignored the configured netd socket.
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

### Security
- **Dependencies:** `serde_json` 1.0.157 (RUSTSEC-2026-0649, -0650, -0659: RawValue validation bypass, nesting-limit bypass via crafted input, bool map keys); `serde` 1.0.230 and `pin-project-lite` 0.2.19 (previous versions yanked).
