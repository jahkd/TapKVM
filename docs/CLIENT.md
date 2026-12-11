# tapkvm-client — the native viewer

One Rust program for Windows, macOS (Apple Silicon and Intel), Linux (x64, arm64, armhf and riscv64 packages) and Raspberry Pis. These are native apps, not web pages (D27). iOS and Android apps will implement the same protocol (docs/PROTOCOL.md).

## Two builds

| Build | Command | Use |
|---|---|---|
| **GUI** (default) | `cargo build --release -p tapkvm-client` | Desktop window. Software H.264 decode (openh264), pure-Rust Opus decode, audio via cpal. |
| **Headless** | `cargo build --release -p tapkvm-client --no-default-features` | No window and no GPU needed. Plays through GStreamer (hardware decode on Pis, straight to HDMI with `kmssink`), records, prints stats. |

## First connection

**In the GUI:**
1. Start `tapkvm-client`. Servers on the LAN appear under *On this network*; over a VPN, enter `host[:port]`.
2. **Self-signed certificate warning:** TapKVM boxes use their own certificate. The app shows a warning with its fingerprint and **Accept** / **Reject**. Accept only if it matches the server's dashboard or `/root/tapkvm-admin-credentials.txt`. It is remembered (pinned, D4).
   - **If it changes later** (reinstall, a backup with a new certificate, the admin's own certificate), the app stops and shows a second warning with the old and new fingerprints: **Accept new certificate** re-pins it and reconnects, **Reject** goes back to the server list (D41).
   - From a terminal: `tapkvm-client play` asks `[a]ccept / [r]eject`; scripts use `tapkvm-client trust <server> --fingerprint <new>`.
3. Sign in with username + password (+ authenticator code if enabled), or with the admin's **6-digit pairing code**.

**From a terminal:**
```bash
tapkvm-client add tapkvm.local                          # prompts for trust, username, password
tapkvm-client add 192.168.1.20 --pair 123456         # pairing code
tapkvm-client add 10.0.0.5:8443 --user tv --fingerprint AB:CD:…   # non-interactive
tapkvm-client add fe80::1 --pair 123456              # IPv6 works bare or as [fe80::1]:8443
tapkvm-client servers | discover | forget <server>
tapkvm-client trust <server>                         # review a changed certificate: accept / reject
tapkvm-client trust <server> --fingerprint AB:CD:…   # non-interactive: accept only this one
```
- Saved servers, pinned fingerprints and device tokens are kept in:
  - Linux: `~/.config/tapkvm/client.toml`
  - macOS: `~/Library/Application Support/tapkvm/client.toml`
  - Windows: `%APPDATA%\tapkvm\client.toml`
- The file has mode 0600 on Unix. Override the location with `TAPKVM_CLIENT_CONFIG`.

## Watching

```bash
tapkvm-client                         # GUI: pick a server
tapkvm-client play [server] --fullscreen
tapkvm-client play --backend gst --video-sink kmssink        # Pi → TV, no desktop
tapkvm-client play --backend gst --no-audio
```

**GUI controls:**

| Key / action | Effect |
|---|---|
| **F** or double-click | Fullscreen |
| **Esc** | Leave fullscreen |
| **M** or 🔊 button | Mute / unmute |
| **+** / **−** or volume slider | Volume ±10 % (0–100 %, perceptual curve) |
| **S** | Statistics overlay: stream format, received fps/bitrate, decode errors and skipped frames, audio queue, A/V offset and sync corrections |
| **P** | Save a PNG snapshot of the current picture to your Pictures folder (else the working directory), named `tapkvm-YYYY-MM-DD_HH-MM-SS-mmm.png` (UTC). Uncompressed, ~6 MB at 1080p |
| **🖱 Take control** (with the *remote control* permission, when remote control is on; D49) | Mouse, drag, scroll wheel and keyboard on the picture go to the HDMI source (D44). The shortcuts above are off meanwhile. **Ctrl+Alt+R** or *Release control* gives control back |
| *⏴ Servers* | Disconnect |

Volume and mute are remembered in `client.toml` (`volume = 0.0–1.0`, `muted`); older files load with full volume.

**Behaviour you'll notice (D8):**
- On *Buffering*, *No HDMI signal* or *Reconnecting…*, the **last picture stays on screen** with a message; audio pauses.
- **"No audio"** appears when the box has no audio connected.
- Reconnection is automatic (1 → 10 s backoff).
- A revoked device or deleted account stops with a message; sign in again.
- **A/V sync:** the picture is shown as soon as it is decoded; audio follows it using the frame timestamps (both use the server's clock). Audio more than 40 ms ahead of the picture gets a little silence inserted, more than 80 ms behind gets trimmed; inside that band nothing changes. Sync restarts after a stream discontinuity, encoder restart or pause, and audio plays on arrival while the picture is frozen. The audio queue is capped at 500 ms.

## Recording and statistics

```bash
tapkvm-client record --video clip.h264 --audio clip.opus --duration 60
tapkvm-client record --duration 30 --summary-json        # JSON report (used by the tests)
ffmpeg -i clip.h264 -i clip.opus -c copy clip.mkv     # optional: one file
```

## Updates

The server can host client builds; the client fetches them from a saved (pinned, signed-in) server:

```bash
tapkvm-client update --check          # "up to date" or "update available: 0.1.0 → 0.2.0 (8.4 MB, linux-x86_64)"
tapkvm-client update                  # download, verify, replace this executable
tapkvm-client update lab              # use a specific saved server
```
- **Platform key** `<os>-<arch>[-headless]`: os `linux` | `macos` | `windows`, arch `x86_64` | `aarch64` | `armv6` | `armv7` | `riscv64`, taken from the exact build target (an ARMv7 client falls back to the ARMv6 build, which runs there; clients older than this send `arm` and always get the ARMv6 build, D107); `-headless` for `--no-default-features` builds. The server picks the binary by this key (API: `GET /api/client/update?platform=&version=`, `GET /api/client/download/<key>`, device token as Bearer).
- **Safety:** only over the server's pinned certificate (never trust-on-first-use); the announced version must be newer (semver), the download URL must be that server's `/api/client/download/<key>`, and the file must match the announced size and SHA-256 before anything is replaced.
- **Replacement:** written to `<exe>.new` (mode 755 on Unix), the running program is renamed to `<exe>.old`, the new file is renamed into place (also works on Windows). `<exe>.old` is deleted on the next start. Running viewers keep the old version until restarted. The executable's directory must be writable by you (system installs: run with `sudo`).
- **GUI:** after connecting, the viewer checks once in the background and shows *Update x.y.z available — run `tapkvm-client update`* in the top bar. It never replaces itself.

## Raspberry Pi as a viewer (TV box)

1. Install the `tapkvm-client` package (`.deb` or `.rpm`, docs/RELEASING.md); it pulls in GStreamer. Without a package: the headless build (docs/BUILD.md) plus GStreamer from the distribution.
2. Run `tapkvm-client add <server> --pair <code>`.
3. Try `tapkvm-client play --backend gst --video-sink kmssink`. To start it at boot, set the options in `/etc/default/tapkvm-client-tv` and `systemctl enable --now tapkvm-client-tv` (the package ships the unit, off by default).

`decodebin` selects the Pi's hardware H.264 decoder automatically.
