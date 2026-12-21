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
             tapkvm-client (window)                                                  browser (admins)
             egui · openh264 · opus · cpal                                           WebCodecs preview
```

## Processes

| Process | User | Role | Source |
|---|---|---|---|
| `tapkvm-server serve` | `tapkvm` | Streaming, API, GUI, DB | `crates/tapkvm-server/src/lib.rs` (`serve`, and `main.rs` only calls the library, D137) |
| `tapkvm-server netd` | root | Privileged operations only (D10) | `netd/`, `netd_admin/` |
| `gst-launch-1.0` (×2) | `tapkvm` | Capture + encode (D5), supervised children | `pipeline/` |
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
| `pipeline/` | Capture backend and encoder detection (`detect_backend`, `detect_encoder`, docs/HARDWARE.md), GStreamer command lines per backend/encoder, ALSA card detection |
| `annexb.rs`, `ogg.rs` | Turn subprocess byte streams into access units / Opus packets |
| `hub.rs` | Broadcast to viewers, GOP cache, viewer registry, throughput sampling, simulated uplink |
| `quality.rs` | Auto-quality ladder (pure logic, unit-tested, D17) |
| `audio.rs` | Audio supervisor (hot-detect of I2S wires, pause on input loss, D1) |
| `stream.rs` | One viewer WebSocket: auth, GOP, lag/skip control, ping |
| `api/`, `web.rs`, `portal.rs` | REST API, embedded GUI, port-80 portal |
| `auth.rs`, `totp.rs` | Passwords (argon2id), sessions, elevation, pairing, TOTP (D29/D30) |
| `db/` | RAM SQLite, verified flushes, audit hash chain, data-dir lock (D31–D33) |
| `events.rs` | `tracing` → log stream → RAM DB |
| `control.rs`, `cli.rs` | Admin CLI and its socket |
| `netd/`, `netd_admin/`, `netctl.rs` | Root helper and its protocol |
| `v4l2.rs`, `edid.rs` | TC358743 control, generated EDID |
| `tls.rs`, `mdns.rs`, `sysinfo.rs`, `config.rs` | Support (`tls.rs` also installs/reverts an admin-provided certificate, G10) |
| `diagnose.rs` | Plain-language "no picture" hints: no signal, unsupported mode, probable HDCP (G6) → `Status.hint` |
| `timefix.rs`, `netd_time.rs` | Automatic clock correction (D40): HTTPS time, never-backwards floor, browser time. The root side sets the clock and the NTP server list |
| `clock.rs`, `sdnotify.rs`, `monitor.rs` | Clock sanity (G2), systemd ready/watchdog (G1), monitors: clock, power/throttling, scheduled backups (G9) |
| `alerts.rs`, `syslog.rs` | Outgoing alerts through `curl` (webhook/ntfy/SMTP, G8). RFC 5424 UDP syslog (G18). Both subscribe to the event log |
| `recording.rs`, `mkv.rs` | Server-side recording: hub subscriber → Matroska writer (G13) |
| `ha.rs`, `rtsp.rs`, `mqtt.rs`, `ha_mqtt.rs` | Home Assistant (D43): RTSP camera (hub subscriber → RTP over TCP, Digest auth against `ha_logins`) and MQTT discovery status card |
| `kvm/`, `netd_kvm.rs` | Remote keyboard/mouse (D44): `kvm_*` stream messages from admins → HID reports on `/dev/hidg0`/`hidg1`. Or the reports go to the serial port of an external adapter (D72) that netd grants (writer thread, one controller, auto release). netd creates the USB gadget in configfs |
| `perm.rs` | Permissions and groups (D49, D60): the catalogue, built-in groups, what counts as admin-page access. `docs/ACCESS.md` is generated from the route table |
| `compliance.rs`, `netd_compliance.rs` | Security checks page (D53): `evaluate(Facts)` is pure and unit-tested. The root side probes sshd, sudoers, firewall, updates, Lynis and applies the allow-listed fixes |
| `config_schema.rs`, `sessions_cfg.rs`, `storage.rs` | One schema for every setting, used by the uci-style `admin config` (D64). Session, idle and elevation times (D56). SD-card write intervals (D52) |
| `rdp.rs` | Remote Desktop server (D65, cargo feature `rdp`): IronRDP on its own thread, TLS only, TapKVM's own sign-in, H.264 passed through as EGFX, input to `kvm/` |
| `hwinfo.rs` | Hardware inventory (D122): network interfaces, Bluetooth, disks, PCI, sensors, CPU clock and firmware, read from `/sys` and `/proc` by pure functions (paths are parameters). The API handler is `api/hardware.rs::hardware_get` |
| `netd_tools.rs`, `api/tools.rs` | fail2ban, needrestart, apt-listbugs, libpam-tmpdir (D119): status, limits, bans, restarts, bug checks, removal. Installs go through the hardening items in `netd_hardening.rs` |
| `terminal.rs`, `netd_term.rs` | Web terminal (D66): WebSocket bridge with the session rules. The root helper opens the pseudo-terminal and starts the login shell |
| `modules.rs` | Kernel modules and packages (D67): protected-module list, `/proc/modules` parsing, package-manager detection |
| `plain.rs`, `tls_server.rs` | Optional unencrypted LAN video (D62). TLS configuration and cipher order (D59) |
| `update.rs`, `update_github.rs`, `api/update.rs` | Signed update packages (D89): staging, the update job, rollback. The package for this target from the newest GitHub release (D133). The record of every version change |
| `shares.rs`, `netd_shares.rs`, `devices.rs` | Network shares as systemd mount units (D55). Connected-devices card (D54) |
| `netd_repair.rs` | Wi-Fi self-repair (D61): gateway ping, driver reload, rate-limited reboot, all audited as `system` |
| `api/ops.rs` | Child module of `api`: recording, `/metrics` (G14), TLS upload, client-update downloads (G12) |
| `tests/` (test-only) | In-process integration suites: `api`, `stream`, `supervisor`, `perms`, `ops`, `ha`, `kvm`, `plain`, `terminal`, plus the drift tests `access` and `consistency` (docs/TESTING.md) |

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
5. **No signal** (cable unplugged or source off) is waited out instead: poll every second, rescan every 30 s, reload drivers after 5 minutes.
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
| System journal | RAM (volatile), unless Settings → Device → Storage keeps it on disk | No, except a copy of this boot's journal made by the root helper before every reboot or shutdown: `<data_dir>/system-log/before-reboot-<time>.log` (or `before-shutdown-…`), newest three kept (D142) |

## Client (`crates/tapkvm-client/src`)

| Module | Responsibility |
|---|---|
| `net.rs` | `/api/info`, login, pairing, and `run_stream` with reconnect/backoff |
| `tls.rs` | Pinning verifier (TOFU) |
| `config.rs` | Saved servers (`~/.config/tapkvm/client.toml`, 0600) |
| `gui.rs` | egui app, openh264 decode thread, Opus (pure Rust) → cpal, the picture screen and its overlays that keep the last frame |
| `gui/actions.rs`, `gui/chrome.rs`, `gui/dialogs.rs` | The window around the picture (D124). It has the one list of actions and shortcuts, the menu bar, toolbar, status bar and server list. It also has the dialog boxes (preferences, a server's settings, connection details, questions) |
| `gui/ui_tests.rs`, `gui/fixtures.rs`, `gui/shots.rs` | Tests draw every screen without a display and read its text back. Fixtures put the app in known states. Debug builds save a PNG of every screen (`TAPKVM_UI_SHOTS`) |
| `gui/gui_sys.rs`, `gui/shots_sys.rs` | The only parts that need a real screen or sound device: the native window, the audio stream, the screenshot window (not counted in coverage, D142) |
| `config.rs` | `client.toml`: saved servers with their profile, app preferences. `kvm_input.rs`: egui input → `kvm_*` messages (absolute positions, relative movement, key combinations) |
| `record.rs` | File → Start recording: the stream to H.264 and Ogg/Opus files. `tapkvm-test-client record` also uses it (files + JSON summary). That is the stream client of the tests (`bin/tapkvm-test-client.rs`, feature `test-tools`, never released, D144) |
| `discover.rs` | mDNS browse |
| `avsync.rs` | Audio slaved to the shown video pts (G7) |
| `png.rs` | Dependency-free PNG encoder for snapshots (G5) |
| `update.rs`, `github_update.rs` | Help → Check for a newer version and Help → Install update: from the box over the pinned connection, or from GitHub releases (signed `SHA256SUMS`). Then verify and swap (G12) |
| `ogg.rs` | Ogg/Opus writer |
| `audio_out.rs` | Smooth sound over a jittery link: an adaptive buffer between the network and the sound device (D134) |
| `kiosk.rs` | Preferences → Full screen at login: a screen that only shows the box (D131, D144). It works on Windows (a "Run" entry), macOS (a LaunchAgent) and Linux (it hands over to `tapkvm-client-kiosk`, a user service) |
| `winconsole.rs` | Windows: the client is a window program, yet borrows the terminal it was started from for its messages (D130) |

**Other crates:**

- `tapkvm-proto`: frame header and JSON control messages shared by server and clients, future mobile apps included.
- `tapkvm-pkg`: the signed update package format (manifest, signing, checks, unpacking). The server and `cargo xtask bundle` use it.
- `tapkvm-hid-proto` (`no_std`): the keyboard/mouse bridge protocol and HID descriptors, shared with `firmware/tapkvm-hid-bridge`.
