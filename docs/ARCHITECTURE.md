# TapKVM architecture

Why things are built this way is in **DECISIONS.md** (D-numbers below). This
file explains **what** runs where and **how** the pieces talk.

## Overview

```
                ┌───────────────── the device (Pi, other SBC or PC; Linux) ──────────────────┐
HDMI source ──► │ C790 (TC358743) ─CSI─► /dev/video0                                          │
                │               └─I2S─► ALSA "tc358743" card                                  │
                │                                                                             │
                │  tapkvm-server serve  (user tapkvm, unprivileged)                          │
                │   ├─ input supervisor ── gst-launch (video: v4l2src→v4l2h264enc→stdout) ──┐ │
                │   ├─ audio supervisor ── gst-launch (alsasrc→opusenc→oggmux→stdout) ──────┤ │
                │   ├─ Annex-B / Ogg parsers ─► Hub (fan-out, GOP cache, lag control) ◄─────┘ │
                │   ├─ quality controller (ladder, join/leave/congestion)                     │
                │   ├─ HTTPS :443  REST API · WSS /api/stream · web GUI (embedded)            │
                │   ├─ HTTP  :80   redirect · hotspot setup portal                            │
                │   ├─ SQLite in RAM ──(verified flush)──► /var/lib/tapkvm/tapkvm.db (+.prev, .sha256)│
                │   ├─ control.sock (root-only admin CLI)  · /metrics · recorder (USB/RAM)    │
                │   ├─ alerts (curl) · syslog (UDP) · systemd watchdog                        │
                │   └─ mDNS _tapkvm._tcp                                                         │
                │                 │ netd.sock (JSON lines, streamed transfers)                │
                │  tapkvm-server netd (root)                                                     │
                │   ├─ Wi-Fi watchdog + setup hotspot (NetworkManager/nmcli)                  │
                │   ├─ SSH keys · keygen · sshd settings · Linux users                        │
                │   ├─ file manager · backup/restore · diagnostics · self-update + rollback   │
                │   └─ capture-driver reload, reboot                                          │
                └────────────────────────────────────┬────────────────────────────────────────┘
                                                     │ Wi-Fi / LAN / VPN — WSS (pinned TLS)
                    ┌────────────────────────────────┼─────────────────────────────────┐
             tapkvm-client (window)             Android app · iPhone and iPad app    browser (admins)
             egui · GPU or openh264 · opus      Compose · SwiftUI, one Rust engine   WebCodecs preview
```

## Processes

| Process | User | Role | Source |
|---|---|---|---|
| `tapkvm-server serve` | `tapkvm` | Streaming, API, GUI, DB | `crates/tapkvm-server/src/lib.rs` (`serve`, and `main.rs` only calls the library, D137) |
| `tapkvm-server netd` | root | Privileged operations only (D10) | `netd/`, `netd_admin/` |
| `gst-launch-1.0` (×2) | `tapkvm` | Capture + encode (D5), supervised children | `pipeline/` |
| `cloudflared` (only with remote access on) | `tapkvm-tunnel` | Cloudflare tunnel to the socket `e2e.sock` of the server (D159) | `tunnel.rs`, `netd_tunnel.rs`, `deploy/tapkvm-tunnel.service` |
| `tapkvm-server admin …` | root (CLI) | Management over `control.sock` (D34) | `cli.rs`, `control.rs` |

## Server modules (`crates/tapkvm-server/src`)

| Module | Responsibility |
|---|---|
| `input.rs` | Video supervisor: source detection, pipeline lifecycle, input state machine, recovery ladder, D3 fps fallback |
| `board/` | Board profiles (D69): `boards/*/*/board.toml` embedded, detection from the device-tree model or DMI, `board env` for the installer, the per-board part of the protected-module list |
| `capabilities.rs` (+ `capabilities_sys.rs`) | What the hardware can do, from probes (D142): USB device controller, capture, encoder, sound, access-point Wi-Fi, each with a reason when missing. Probes run again on kernel device events and on demand. Missing parts are listed in `missing_hardware` |
| `httprange.rs` | Files shown in the browser: `Range` requests (206/416), the content type by extension (web pages only as text), the sandboxed answer headers. `/api/files/view` (through the root helper's `FileView`) and `/api/recording/view` use it |
| `fsprobe.rs` | File-system calls on folders that may be dead network shares: on a blocking thread with a 3 s limit ("folder not answering") |
| `distro/` | Operating-system profiles (D69): `distros/*/os.toml` embedded, detection from `/etc/os-release`, `os env` for the installer |
| `encoders.rs`, `gpu.rs` | Which encoder works (a short real encode), the next one after a failure, the speed on a PC, *Test again*. The GPUs of the machine and what each one lacks |
| `pipeline/` | Capture backend detection (`detect_backend`, docs/HARDWARE.md), the list of encoders, GStreamer command lines, ALSA card detection. The test encode is in `trial.rs`, the limit of an encoder in `limit.rs`, the rules for the second stream in `second.rs` |
| `annexb.rs`, `ogg.rs` | Turn subprocess byte streams into access units / Opus packets |
| `hub.rs` | Broadcast to viewers, one channel and GOP cache for each stream, viewer registry, throughput sampling, simulated uplink |
| `stream_report.rs` | The stream reports of viewers: the check of each one, and what is wrong with the stream (D262) |
| `show_pipelines.rs` | `tapkvm-server pipeline`: the GStreamer commands of this machine |
| `quality.rs` | Auto-quality ladder (pure logic, unit-tested, D17) |
| `viewer_stream.rs` | Which stream a viewer gets, main or light, and when it goes back (pure logic) |
| `audio.rs` | Audio supervisor (hot-detect of I2S wires, pause on input loss, D1) |
| `stream.rs` | One viewer WebSocket: auth, GOP, lag/skip control by the age of the picture (0.75 s and 3 s), ping, and input as activity of the admin-page sign-in |
| `app.rs` | The shared state that each task and HTTP handler gets |
| `api/`, `web.rs`, `portal.rs` | REST API (one file per area, `api/mod.rs` has the router and the permission checks), embedded GUI, port-80 portal |
| `bounded_json.rs`, `ws_send.rs` | Size limits for JSON from outside. A time limit for each send on a WebSocket |
| `tunnel.rs`, `netd_tunnel.rs`, `api/tunnel.rs` | Remote access through Cloudflare (D159, D174): the listener with only the routes of the apps. The root side installs and starts cloudflared |
| `bell.rs`, `db/notices.rs`, `api/notices.rs`, `progress.rs` | The bell (D161): tasks and alerts, and the step that the root helper does now |
| `auth.rs`, `totp.rs` | Passwords (argon2id), sessions, elevation, pairing, TOTP (D29/D30) |
| `secretbox.rs`, `hwtrust/` | Secrets at rest (AES-256-GCM), the TPM that seals the device key, the hardware clock (D135) |
| `risk.rs` | Risks that an admin may accept (D142) |
| `restore_start.rs` | The first start after a restore or a rollback (D89, D108) |
| `update_package.rs` | The record of apt or dnf after an update package (D224) |
| `db/` | RAM SQLite, verified flushes, audit hash chain, data-dir lock (D31–D33) |
| `backup_crypt.rs`, `restore_sync.rs` | Encrypted backups (D107). The merge of settings, accounts and later audit entries after a restore (D92, D108) |
| `events.rs` | `tracing` → log stream → RAM DB |
| `control.rs`, `cli.rs` | Admin CLI and its socket |
| `netd/`, `netd_admin/`, `netd_host.rs`, `netctl.rs` | Root helper and its protocol. `netd/` has Wi-Fi, the hotspot, the switches for Wi-Fi and Bluetooth (`radio.rs`) and shutdown. `netd_admin/` has backup, restore, files, SSH, Linux users and safe file writes (`safe.rs`) |
| `v4l2.rs`, `edid.rs` | TC358743 control, generated EDID |
| `tls.rs`, `mdns.rs`, `localname.rs`, `sysinfo.rs`, `thermal.rs`, `wifi_cap.rs`, `selinux.rs`, `lists.rs`, `config.rs` | Support (`tls.rs` also installs/reverts an admin-provided certificate, G10) |
| `stats.rs` | Dashboard statistics (D78), sampled only while someone looks |
| `jobs.rs`, `automations.rs`, `api/jobs.rs` | System → Jobs and System → Automations (D100) |
| `health.rs`, `netd_health.rs` | Disk and system health (D103): the root side reads, the server judges |
| `diagnose.rs` | Plain-language "no picture" hints: no signal, unsupported mode, probable HDCP (G6) → `Status.hint` |
| `timefix.rs`, `netd_time.rs` | Automatic clock correction (D40): HTTPS time, never-backwards floor, browser time. The root side sets the clock and the NTP server list |
| `clock.rs`, `sdnotify.rs`, `monitor.rs` | Clock sanity (G2), systemd ready/watchdog (G1), monitors: clock, power/throttling, scheduled backups (G9) |
| `alerts.rs`, `syslog.rs` | Outgoing alerts through `curl` (webhook/ntfy/SMTP, G8). RFC 5424 UDP syslog (G18). Both subscribe to the event log |
| `audit_forward.rs` | A copy of each audit entry to a syslog server or webhook (D114) |
| `recording.rs`, `mkv.rs` | Server-side recording: hub subscriber → Matroska writer (G13, in `tapkvm-proto`) |
| `ha.rs`, `rtsp.rs`, `mqtt.rs`, `ha_mqtt.rs` | Home Assistant (D43): RTSP camera (hub subscriber → RTP over TCP or UDP, Digest auth against `ha_logins`) and MQTT discovery status card |
| `kvm/`, `netd_kvm.rs` | Remote keyboard/mouse (D44): `kvm_*` stream messages from connections with `kvm.control` → HID reports on `/dev/hidg0`/`hidg1`. Or the reports go to the serial port of an external adapter (D72) that netd grants (writer thread, one controller, auto release). netd creates the USB gadget in configfs. `kvm/` also has typed text and macros (D73) and virtual media (D74) |
| `console.rs` | Serial console of the source (D76) |
| `power.rs`, `netd_gpio.rs` (+ `netd_gpio_sys.rs`) | Power control of the source (D75): GPIO lines through the root helper, Wake-on-LAN |
| `tune.rs` | Mouse type and quality changes from a viewer (D125) |
| `perm.rs` | Permissions and groups (D49, D60): the catalogue, built-in groups, what counts as admin-page access. `docs/ACCESS.md` is generated from the route table |
| `firewall.rs`, `netd_firewall.rs`, `api/firewall.rs` | The firewall (D84): the server builds the rules, the root helper applies them and undoes them without a confirmation |
| `compliance.rs`, `netd_compliance.rs`, `netd_hardening.rs`, `netd_lynis.rs` | Security checks page (D53): `evaluate(Facts)` is pure and unit-tested. The root side probes sshd, sudoers, firewall, updates, Lynis and applies the allow-listed fixes |
| `config_schema.rs`, `sessions_cfg.rs`, `storage.rs` | One schema for every setting, used by the uci-style `admin config` (D64). Session, idle and elevation times (D56). SD-card write intervals (D52) |
| `addrwatch.rs` | Another network address (D192): tells the apps, connects MQTT, audit forwarding and syslog again, audit entry and alert |
| `boxid.rs` | Another board or another hostname (D193): alert, audit entry, the new name for mDNS and the links |
| `hwprofile.rs`, `settings_apply.rs` | Settings recommended for the hardware (D93). What a running server does after a setting changes |
| `hwinfo.rs` | Hardware inventory (D122): network interfaces, Bluetooth, disks, PCI, sensors, CPU clock and firmware, read from `/sys` and `/proc` by pure functions (paths are parameters). The API handler is `api/hardware.rs::hardware_get` |
| `netd_tools.rs`, `api/tools.rs` | fail2ban, needrestart, apt-listbugs, libpam-tmpdir (D119): status, limits, bans, restarts, bug checks, removal. Installs go through the hardening items in `netd_hardening.rs` |
| `netd_packages/`, `system_updates.rs` | System updates (D197): start and refusals, the run as its own unit, state and log on the disk, the system's own automatic updates. One package action at a time. `system_updates.rs` has the answer types that the server shares |
| `os_updates/` | The job for system updates in the server (D197): `window.rs` finds the next window, `mod.rs` starts the run and records its end, `restart.rs` has the restart, its countdown and the check after the start |
| `localtime.rs` | The local time for the schedules. It reads `/etc/localtime` again when the time zone changes (D197) |
| `kernels.rs` | Is a restart needed? Compares kernels only within the family that runs (D197) |
| `terminal.rs`, `netd_term.rs` | Web terminal (D66): WebSocket bridge with the session rules. The root helper opens the pseudo-terminal and starts the login shell |
| `modules.rs` | Kernel modules and packages (D67): protected-module list, `/proc/modules` parsing, package-manager detection |
| `plain.rs`, `tls_server.rs` | Optional unencrypted LAN video (D62). TLS configuration and cipher order (D59) |
| `update.rs`, `update_github.rs`, `auto_update.rs`, `api/update.rs` | Signed update packages (D89): staging, the update job, rollback. The package for this target from the newest GitHub release (D133). When a release installs by itself (D199). The record of every version change |
| `shares.rs`, `netd_shares.rs`, `devices.rs` | Network shares as systemd mount units (D55). Connected-devices card (D54) |
| `usb_storage.rs`, `netd_usb.rs`, `storage_locations.rs`, `writable.rs` | USB drives as storage and the places for recordings and backups (D97). The folders that the systemd sandbox lets the server write (D106) |
| `netd_repair.rs` | Wi-Fi self-repair (D61): gateway ping, driver reload, rate-limited reboot, all audited as `system` |
| `api/ops.rs`, `viewer_builds.rs` | Recording, `/metrics` (G14), TLS upload, client-update downloads (G12). The client builds that the box gets from its release |
| `fuzz.rs`, `testtmp.rs` | Entry points of the fuzz targets (`fuzz/`). Temporary folders for tests |
| `tests/` (test-only) | In-process integration suites: `api`, `stream`, `supervisor`, `perms`, `ops`, `ha`, `kvm`, `plain`, `terminal`, `tunnel`, `jobs`, `notices`, `upgrade` and others, plus the drift tests `access` and `consistency` (docs/TESTING.md) |

## Video path and stability

1. **Detect the source.** For the TC358743: write the EDID, run `v4l2-ctl --query-dv-timings`, then `--set-dv-bt-timings query`.
2. **Pick a level** from the quality ladder, then spawn `gst-launch-1.0 -q … ! fdsink fd=1`.
3. **Parse.** Stdout bytes go to `AnnexBParser` (split at start codes, grouped into access units), then to `Hub::publish_video` (header added once, broadcast).
4. **Watchdog:**
   - 700 ms without frames → `unstable` (clients hold the last frame and show "buffering").
   - 3 s → `lost`, then the recovery ladder:
     1. restart the pipeline (twice).
     2. force an HDMI rescan (clear and re-write the EDID).
     3. turn zero-copy off.
     4. reload the capture kernel modules through netd.
     5. cycle steps 2–4 with backoff capped at 30 s.
5. **No signal** (cable unplugged or source off) is waited out instead. The server polls every second. It rescans after 30 s, then less often (at most 10 minutes apart). It reloads the drivers once, after 5 minutes.
6. **Quality and source changes** restart the pipeline with a new generation number. Clients reset their decoders on `DISCONTINUITY` (D7).

## Data and persistence (D31)

- The **whole SQLite DB is in RAM**.
- Flush steps:
  1. Serialise it under the lock (a few ms, writers wait in RAM).
  2. Hash the snapshot.
  3. Write `tapkvm.db.tmp` and fsync it.
  4. Read it back and verify the hash.
  5. Rotate the old file to `.prev`, rename the new one into place, write the `.sha256` sidecar, and fsync the directory.
- **Triggers:**
  - 10 s after security-relevant changes
  - every 10 min (logs)
  - on shutdown
  - before a reboot or restart (the admin page or a restart job, D142). A failed save stops the reboot or restart.
  - on `admin flush`.
- At start, the server loads the file only if its hash and `quick_check` pass. If they fail, it loads `.prev`. If that also fails, it starts with an empty DB and keeps the bad file.
- `tapkvm.lock` (flock) keeps offline tools away from a running server's DB.

**What lives where:**

| Data | Where | Survives reboot |
|---|---|---|
| Users, devices, device tokens, settings, TOTP, audit, logs | RAM DB → SD (verified) | Yes (≤10 s / ≤10 min loss) |
| Web sessions, elevation, stream tokens, pairing codes, pending TOTP | RAM only | No (by design) |
| TLS cert/key | `/var/lib/tapkvm/*.pem` | Yes |
| Config | `/etc/tapkvm/config.toml` | Yes |
| Hotspot password / SSID | `/etc/tapkvm/hotspot.psk`, `hotspot.ssid` (root 0600) | Yes |
| Tunnel token (D159) | `/etc/tapkvm-tunnel/token` (root and the cloudflared user) | Yes |
| System journal | RAM (volatile), unless Settings → Device → Storage keeps it on disk | No, except a copy of this boot's journal made by the root helper before every reboot or shutdown: `<data_dir>/system-log/before-reboot-<time>.log` (or `before-shutdown-…`), newest three kept (D142) |

## Client (`crates/tapkvm-client/src`)

| Module | Responsibility |
|---|---|
| `net.rs` | `/api/info`, login, pairing, and `run_display` with reconnect/backoff |
| `tls.rs` | Pinning verifier (TOFU) |
| `decode.rs`, `decode/` | Video decoding: OpenH264, or the graphics chip in a process of its own (`worker.rs`, the same program with `video-decoder N`), the fallback. The ways to the chip: `vulkan_sys.rs` (Linux, Windows), `vaapi_sys.rs` with `slices.rs` (Linux), `v4l2.rs` with `v4l2_sys.rs` (ARM boards with Linux), `d3d11_sys.rs` (Windows), `videotoolbox.rs` and `videotoolbox_sys.rs` (Mac). `load.rs` measures how busy a decoder is, and `rows.rs` reads the rows of a picture |
| `gui.rs` | egui app, the decoder thread, Opus (pure Rust) → cpal, the picture screen and its overlays that keep the last frame |
| `gui/actions.rs`, `gui/chrome.rs`, `gui/dialogs.rs` | The window around the picture (D124). It has the one list of actions and shortcuts, the menu bar, toolbar, status bar and server list. It also has the dialog boxes (preferences, a server's settings, connection details, questions) |
| `gui/ui_tests.rs`, `gui/fixtures.rs`, `gui/shots.rs` | Tests draw every screen without a display and read its text back. Fixtures put the app in known states. Debug builds save a PNG of every screen (`TAPKVM_UI_SHOTS`) |
| `gui/gui_sys.rs`, `gui/shots_sys.rs` | The only parts that need a real screen or sound device: the native window, the audio stream, the screenshot window (not counted in coverage, D142) |
| `config.rs` | `~/.config/tapkvm/client.toml` (0600): saved servers with their profile, app preferences |
| `kvm_input.rs`, `kvm_keys.rs` | egui input → `kvm_*` messages (absolute positions, relative movement). The key combinations of the Send keys menu, also used by the apps for phones |
| `pairing.rs` | Pairing links (`tapkvm://pair?…`) |
| `gui/look.rs` | The look of the window (D182): colours, sizes, cards, the main button |
| `gui/admin_page.rs` | The admin page of the box from this window (D185). It opens the page in the browser through a local proxy (`tapkvm-reach`). It also has the switch for the admin page over the internet |
| `touch_theme.rs` | The colours of all apps (android/DESIGN.md). Tests check their contrast |
| `local_time.rs` | The names of snapshots and recordings, in local time. The recorder is in `tapkvm-proto` |
| `ogg.rs` | The Ogg/Opus files of `tapkvm-test-client record` (files + JSON summary). That is the stream client of the tests (`bin/tapkvm-test-client.rs`, feature `test-tools`, never released, D144) |
| `discover.rs` | mDNS browse |
| `touch.rs` | The fingers on a touchscreen as the mouse of the source (D239) |
| `computer.rs` | What this computer is, for the details that a person shares with the box (D259) |
| `wininstall.rs` | Windows: the version of the setup program in the list of apps (D219) |
| `avsync.rs` | Audio slaved to the shown video pts (G7) |
| `png.rs` | Dependency-free PNG encoder for snapshots (G5) |
| `auto_update.rs`, `update.rs`, `github_update.rs`, `mac_bundle.rs`, `package_update.rs` | Updates (G12, D170). `auto_update.rs` decides when to check and what to install without a question. `github_update.rs` gets a signed release from GitHub. `update.rs` gets a build from the box over the pinned connection, only after a click. `mac_bundle.rs` replaces a Mac app as a whole. `package_update.rs` is the root service of a .deb or .rpm, and the wish that a client gives it (D198) |
| `kiosk.rs` | Preferences → Full screen at login: a screen that only shows the box (D131, D144). It works on Windows (a "Run" entry), macOS (a LaunchAgent) and Linux (it hands over to `tapkvm-client-kiosk`, a user service) |
| `winconsole.rs` | Windows: the client is a window program, yet borrows the terminal it was started from for its messages (D130) |

**Other crates:**

- `tapkvm-proto`: frame header and JSON control messages shared by server and clients, the apps for phones included. For all apps: what a stream says about its pictures (`h264.rs`), and the way from the decoder to the colours of the screen (`yuv.rs`). Also the buffer between the network and the sound device (`audio_out.rs`, D134). The recorder of the apps (`record.rs`, D227) and the Matroska writer that the box uses too (`mkv.rs`). `mouse.rs` has the unit of a mouse movement, and `report.rs` has the numbers of a stream report (D262).
- `tapkvm-pkg`: the signed update package format (manifest, signing, checks, unpacking). It also has the check of the signed checksum list of a release (`release.rs`). The server, the client, the engine of the apps for phones and `cargo xtask bundle` use it.
- `tapkvm-reach`: the way to a box (D159). It has the private network first, then the Cloudflare tunnel (`route.rs`, `schedule.rs`). It also has the end of the tunnel in the app (`forward.rs`, `pipe.rs`) and the rules for a first contact (`first_contact.rs`). `page.rs` is the admin page in the apps: the calls to the box and the proxy on `127.0.0.1` (D185). The server, the client and the apps for phones use it. `restart.rs` is the countdown to a restart of the box, as all apps show it (D198). `video_queue.rs` is the queue between the stream and the video decoder in all apps (D215). `device.rs` makes the name of a device with its short mark.
- `tapkvm-mobile`: the engine of the apps for phones and tablets (D231). It has the connections, pairing, the saved boxes, decoding, sound, recording and updates. `calls.rs` has its calls for Swift, and `setup.rs` and `memory.rs` have the rules for the video hardware of phones (D244, D265).
- `tapkvm-android` (`android/`): the Android app (D166). The screens are Kotlin and Jetpack Compose (`android/app/`). `android/src/` connects them to `tapkvm-mobile` and has the calls of Android: video hardware and sound (docs/ANDROID.md).
- `tapkvm-ios` (`ios/`): the app for iPhone and iPad (D231). The screens are SwiftUI (`ios/app/`). `ios/src/` has the C functions between Swift and `tapkvm-mobile` (docs/IOS.md).
- `tapkvm-hid-proto` (`no_std`): the keyboard/mouse bridge protocol and HID descriptors, shared with `firmware/tapkvm-hid-bridge` and `firmware/tapkvm-hid-starter`. `update.rs` has the frames of a firmware update (D248).
