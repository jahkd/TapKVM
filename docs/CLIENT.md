# tapkvm-client — the native viewer

One Rust program for Windows, macOS (Apple Silicon and Intel), Linux (x64 and arm64) and Raspberry Pis. These are native apps, not web pages (D27). iOS and Android apps will implement the same protocol (docs/PROTOCOL.md).

## Two builds

| Build | Command | Use |
|---|---|---|
| **GUI** (default) | `cargo build --release -p tapkvm-client` | Desktop window. Software H.264 decode (openh264), pure-Rust Opus decode, audio via cpal. |
| **Headless** | `cargo build --release -p tapkvm-client --no-default-features` | No window and no GPU needed. Plays through GStreamer (hardware decode on Pis, straight to HDMI with `kmssink`), records, prints stats. |

## First connection

**In the GUI:**
1. Start `tapkvm-client`. Servers on the LAN appear under *On this network*; over a VPN, enter `host[:port]`.
2. **Trust:** compare the certificate fingerprint with the server's dashboard or `/root/tapkvm-admin-credentials.txt`. It is pinned from then on; a different certificate later is refused (D4).
3. Sign in with username + password (+ authenticator code if enabled), or with the admin's **6-digit pairing code**.

**From a terminal:**
```bash
tapkvm-client add tapkvm.local                          # prompts for trust, username, password
tapkvm-client add 192.168.1.20 --pair 123456         # pairing code
tapkvm-client add 10.0.0.5:8443 --user tv --fingerprint AB:CD:…   # non-interactive
tapkvm-client add fe80::1 --pair 123456              # IPv6 works bare or as [fe80::1]:8443
tapkvm-client servers | discover | forget <server>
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
| *⏴ Servers* | Disconnect |

**Behaviour you'll notice (D8):**
- On *Buffering*, *No HDMI signal* or *Reconnecting…*, the **last picture stays on screen** with a message; audio pauses.
- **"No audio"** appears when the box has no audio connected.
- Reconnection is automatic (1 → 10 s backoff).
- A revoked device or deleted account stops with a message; sign in again.

## Recording and statistics

```bash
tapkvm-client record --video clip.h264 --audio clip.opus --duration 60
tapkvm-client record --duration 30 --summary-json        # JSON report (used by the tests)
ffmpeg -i clip.h264 -i clip.opus -c copy clip.mkv     # optional: one file
```

## Raspberry Pi as a viewer (TV box)

1. Install the headless build for the board's target (docs/BUILD.md) and GStreamer: `apt install gstreamer1.0-tools gstreamer1.0-plugins-{base,good,bad} gstreamer1.0-alsa`.
2. Run `tapkvm-client add <server> --pair <code>`.
3. Run `tapkvm-client play --backend gst --video-sink kmssink`. Add a systemd unit to start it at boot.

`decodebin` selects the Pi's hardware H.264 decoder automatically.
