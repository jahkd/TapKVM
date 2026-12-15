# tapkvm-client — the native viewer

One Rust program for Windows (x64 and ARM), macOS (Apple Silicon, Intel, or one universal app), Linux (x64, arm64, armhf and riscv64 packages; the desktop viewer for x64, arm64 and armv7) and Raspberry Pis. docs/BUILD.md has the table of what is built for which platform. These are native apps, not web pages (D27). iOS and Android apps will implement the same protocol (docs/PROTOCOL.md).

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
  - On Windows the program is a window program: no console window opens with the viewer. Commands still print to the terminal they are run from, but the terminal does not wait for them; use `start /wait tapkvm-client …` in scripts.
- The file has mode 0600 on Unix. Override the location with `TAPKVM_CLIENT_CONFIG`.

## Watching

```bash
tapkvm-client                         # GUI: pick a server
tapkvm-client play [server] --fullscreen
tapkvm-client play --backend gst --video-sink kmssink        # Pi → TV, no desktop
tapkvm-client play --backend gst --no-audio
```

**The window (D124):**

- **Menu bar** (File, View, Control, Sound, Help), a **toolbar** with the things used most, and a **status bar** that always says: connected or not, how the link is protected (🔒 *Encrypted (TLS, certificate pinned)* or 🔓 *Unencrypted video on the local network*), the picture's size and rate, who has remote control and which mouse type the box presents, the volume and the number of viewers. Toolbar and status bar can be hidden (View). In full screen one bar stays at the top: the menu, the toolbar (shown even if hidden in View) with *Take control* / *Release control*, *Exit full screen* in place of *Full screen*, and *Quit*, then the status line (D142; the status bar at the bottom goes, nothing is shown twice). A full-screen screen starts watching only; leaving full screen gives back control taken in full screen (D133), while control taken in the window stays (D142).
- **Menu ticks:** entries that are on or in use (View → Full screen, Picture size, Smooth when resized, Statistics, Stream quality, Toolbar, Status bar; Control → Mouse type; Sound → Mute) show a check mark in a column of their own, empty when off, so the labels line up. A selected row is a darker shade of the accent with white text, readable in the light and the dark theme (D142).
- **Server list:** every saved server with *Connect*, *Settings…* and a menu (make it the default, sign in again, forget). Boxes found on the network that you don't have yet are listed below, then *Add by address*.

| Key / action | Effect |
|---|---|
| **F**, **F11** or double-click | Full screen |
| **Esc** | Leave full screen, while controlling too (D142; in a window, while controlling, Esc goes to the source). The hardware player on a Pi opens the viewer window (`play --backend gst --leave-on-esc`); the web preview leaves full screen on one press |
| **M** | Mute / unmute |
| **+** / **−** | Volume ±10 % |
| **S** | Statistics overlay: stream format, received fps/bitrate, decode errors and skipped frames, audio queue, A/V offset, and how the link is protected |
| **P** | Save a PNG snapshot of the picture (`tapkvm-YYYY-MM-DD_HH-MM-SS-mmm.png`, UTC) to the snapshots folder: Pictures unless Preferences name another |
| **Ctrl+I** | Connection details: server, version, who you are signed in as, encryption, the certificate's fingerprint (with *Copy*), picture, quality level, mouse type, who controls |
| **Ctrl+,** | Preferences |
| **Ctrl+W** / **Ctrl+Q** | Back to the server list / quit. While you control the source, Quit (and closing the window) first asks *Quit while controlling the source?*; Preferences → *ask before closing while controlling a source* (on by default) turns that off |
| **F1** | The list of shortcuts |
| **Ctrl+Alt+C** / **Ctrl+Alt+R** | Take / release remote control (on a Mac: Control+Option+C / Control+Option+R) |

While the window controls the source, every key goes to the source; only Ctrl+Alt+R and, in full screen, Esc stay with the viewer. The other shortcuts work again after you release control.

**Remote control** (with the *remote control* permission, when it is on; D44, D49):

- *Take control* on the toolbar or in the Control menu. Mouse, drag, scroll wheel and keyboard on the picture then go to the source.
- **Control → Send keys** sends what your own system would keep: Ctrl+Alt+Del, Alt+Tab, Alt+F4, the Windows key, Print Screen, Ctrl+Alt+F1… **Type the clipboard** and **Type text…** have the box type text key by key (passwords, commands). **Macros** lists the box's saved ones. **Power** wakes the source or presses its power button.
- **Mouse type.** The box presents either an *absolute* mouse (the default: the pointer lands exactly where you point) or a *relative* one (for sources that ignore absolute pointers). It is the box's setting, shown in the status bar. While you hold remote control you can change it in **Control → Mouse type** (D125): the viewer asks first, because the source sees keyboard and mouse unplugged and plugged in again and it changes the box for everyone; then take control again. It can also be set in the admin page (Settings → Remote control → Remote control (keyboard/mouse)). With a relative mouse the window holds the pointer while you are in control and sends movement like a plugged-in mouse; Ctrl+Alt+R gives it back. *Control → Reset the pointer position* moves it to a known corner again.
- On the unencrypted local-network video link, keyboard, mouse and power are not available (they never travel unencrypted); the Control menu says so. Untick *Use unencrypted video* in the server's settings to always use the encrypted connection.

**Stream quality** (View → Stream quality, D125): *Automatic* (the box adapts to the viewers and the Wi-Fi) or one fixed level, each listed with its size, frame rate and Mbit/s, for example "1280×720 at 60 fps, 4 Mbit/s". The box has one encoder, so the choice applies to everyone watching; your account needs the permission to change settings (admins have it), otherwise the menu shows the level in use. The levels come from what the source sends and what the board can encode; the size of the HDMI signal itself is set on the source.

**Settings for each server** (*Settings…* in the list, or File → Server settings; saved per server in `client.toml`):

| Page | What |
|---|---|
| Server | Name (yours to choose), notes, address, account and certificate; *Forget this server* |
| Connection | Reconnect by itself; use the unencrypted local-network video when the box offers it (off = always TLS). That link carries video only: *Take control* reconnects encrypted for the session first (D133) |
| Picture | (How this window shows it; what the box sends is **View → Stream quality**.) Stretch to window (default, D133), fit to window, fill (crop) or actual size (1:1); smooth or sharp when resized; start in fullscreen; statistics |
| Sound | Play this server's sound; its own volume and mute instead of the app's. While the box sends no sound (HDMI sound off, or nothing connected) this, the volume and mute show off and can't be used; your choice comes back with the sound (D134) |
| Keyboard and mouse | Take control as soon as the picture is there; the pointer shown over the picture (small cross, arrow, hidden); scroll speed and direction; ask before a power action or Ctrl+Alt+Del |

**Preferences** (File → Preferences; for the app on this computer): light, dark or as the system; size of text and buttons; toolbar and status bar; the default server and whether to connect to it at start; ask before closing while controlling a source; this device's name as the box shows it; the snapshots folder; whether to ask the box for a newer version after connecting.

The viewer watches and controls. Users, video settings, the mouse type and updates of the box are managed in the box's admin page (Help → Open the box's admin page).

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
- **Where the box gets them (1.0.15):** an admin may upload builds (System → Maintenance → *Monitoring & client updates*); besides, when a viewer older than the box checks and the box keeps nothing as new for its platform, the box downloads its own version's viewer from its release (from the GitHub repository the box updates from; not while that is turned off) and offers it on the next check. The repository's name may be written in any case, as on GitHub. Meanwhile the viewer's *Check for a newer version* (Help menu) says the box is getting it.
- **Audit trail (1.0.15):** the box records each viewer account's reported version when it changes (`update.viewer_version`), each download of an update from it (`update.viewer_download`) and each viewer build it fetched from the release (`update.viewer_fetch`): Logs & audit → Audit trail. A viewer that updates from GitHub shows up there with its new version on its next check.
- **GitHub (1.0.15):** when the box has nothing newer, the viewer may ask GitHub itself. In the viewer's Preferences, under Updates: *If the box has none, ask GitHub* (on by default) and *GitHub repository* (empty: the one built into this viewer, the same as the box's; or `owner/name` of another). `TAPKVM_UPDATE_FROM_GITHUB=0` turns it off whatever Preferences say. A download is used only when the release's `SHA256SUMS` is signed with a TapKVM release key built into the viewer and lists the file exactly; GitHub's TLS alone is not trusted with what runs. A copy installed by hand is replaced like an update from the box. A copy from a .deb or .rpm is left to its package manager: `tapkvm-client update` downloads the checked package to the Downloads folder and prints the `sudo apt install …` or `sudo dnf install …` command. If GitHub can't be reached, the box's "up to date" answer stands and the reason is shown as a note.

## A computer with a desktop as a viewer (Raspberry Pi 3B and up, Linux PC)

**Install.** On Debian, Ubuntu and Raspberry Pi OS: `sudo apt install ./tapkvm-viewer_<version>_<arch>.deb`. On Fedora and similar: `sudo dnf install ./tapkvm-viewer-<version>-1.<arch>.rpm`. The viewer is then in the menu as **TapKVM**, and in a terminal as `tapkvm-viewer` (the same program and commands as `tapkvm-client`). All three need glibc 2.35 or newer: Raspberry Pi OS bookworm, Debian 12, Ubuntu 22.04, Fedora 36 or newer (the package says which C library it needs, and apt or dnf refuses an older system). Enterprise Linux 9 (Rocky, Alma, RHEL 9: glibc 2.34) is too old for the viewer; its headless `tapkvm-client` works there. The armhf package is for ARMv7 and newer (Pi 2, 3, 4, 5 and Zero 2 W on 32-bit Raspberry Pi OS) and refuses to install on a Pi Zero W or Pi 1 (D134). Without a package: the `tapkvm-viewer-<version>-linux-<arch>.tar.gz` holds the program alone.

**From another computer, over SSH:** `scripts/deploy-viewer.sh <user>@<viewer> --box <user>@<box>` installs the viewer and signs it in to the box with a one-time pairing code (no password is typed or stored). `--autostart` opens the window with the desktop, `--as <account>` signs in as another box account (a viewer-only account for a screen that must not control), `--uninstall` removes it. It needs an SSH key and sudo without a password on the viewer.

**A screen that only shows the box.** On the viewer, as the desktop's user:

```bash
tapkvm-viewer-kiosk enable        # or: enable <box address> when several boxes are saved
tapkvm-viewer-kiosk status        # on or off, and which player runs
tapkvm-viewer-kiosk disable
```

Or from another computer: `scripts/deploy-viewer.sh <user>@<viewer> --box <user>@<box> --kiosk`.

- It plays full-screen whenever the desktop runs, so at boot when the desktop logs in by itself, and starts again within 3 seconds if the player crashes.
- **Which player**: the viewer window, full-screen, with its toolbar and status bar (1.0.15; before, the hardware player). On a Pi 3B it shows 26 of 30 frames a second of a 1280×1024 picture on about 1.6 of its 4 cores. `TAPKVM_KIOSK_PLAYER=hardware` in `~/.config/tapkvm/viewer-kiosk.env` runs the bare hardware player instead, for boards too slow for the window (a Pi Zero 2 W); it has no bars.
- **Leaving the hardware player** (it has no bar of its own): **Esc** opens the viewer window with its menu and toolbar. Esc is read from the keyboards (`/dev/input`), so the desktop's user must be in the `input` group (`sudo usermod -aG input <user>`, then log in again); `enable` and `status` warn when it isn't. **Alt+F4** closes the player. For a touch screen, use the viewer window (the default) instead.
- **Quitting** (Quit on the viewer's toolbar, Alt+F4 on the hardware player, or closing the viewer window that Esc opened) stops it until `systemctl --user restart tapkvm-viewer` or the next login; a quit doesn't count as a failure (D133).
- Settings for the screen live in `~/.config/tapkvm/viewer-kiosk.env` (one `NAME=value` per line); `enable <box>` sets the box there and keeps the other lines.
- The viewer window takes its Picture setting (View menu, stretched by default). With the hardware player the picture is **stretched to the screen** when the board has the `v4l2convert` scaler and `wlr-randr` reports the screen's size; otherwise the picture keeps the source's shape. `TAPKVM_KIOSK_PICTURE=fit` in that file keeps the shape anyway. The player restarts by itself when the box changes the picture size (a quality change), so the picture never shows only in part.
- The hardware player watches only. The viewer window (the default, or after three short failures of the hardware player) shows the full toolbar with *Take control*, *Exit full screen* and *Quit*. Where wgpu finds no real graphics chip (only a software renderer, as on a Pi 3B), it draws with OpenGL (D142); `TAPKVM_RENDERER=glow` or `wgpu` forces one (`gl` and `opengl` also mean OpenGL).
- The hardware player decodes with the board's hardware decoder through GStreamer (`gst-launch-1.0`; on a Raspberry Pi the `v4l2h264dec` decoder; on other boards Rockchip's `mppvideodec`, the stateless `v4l2slh264dec`, Jetson's `nvv4l2decoder` or VA-API's `vah264dec`, whichever the system has, D134). That needs a Wayland desktop and the GStreamer packages the viewer package recommends.
- If the hardware player itself fails (`gst-launch-1.0` missing, or stopping by itself; the viewer then exits with code 3) within 30 seconds three times in a row, it plays with the viewer window instead. A refused sign-in, a kick or an unreachable box (exit code 1) doesn't count. It tries hardware again after the desktop restarts, or once the viewer window has run for ten minutes.
- **Wi-Fi power saving** makes the radio sleep between packets; on small boards (seen on a Pi 3B) the picture then stalls for seconds and the box drops the screen as silent. `status` warns when it is on for the Wi-Fi in use. `deploy-viewer.sh --kiosk` turns it off (`/etc/NetworkManager/conf.d/tapkvm-viewer-wifi-powersave.conf`, from the next reconnect or restart; `--uninstall` removes it). By hand: `sudo nmcli connection modify <Wi-Fi name> 802-11-wireless.powersave 2`, then reconnect.
- `journalctl --user -u tapkvm-viewer` on the viewer shows which player runs and why.
- On a Pi 3B the hardware player takes about a fifth of one processor core (decoding and converting are both done by the board).
- This is for a computer with a desktop. A board without one (a Pi with Raspberry Pi OS Lite) uses the TV box service below.

**On Windows and macOS** the same thing is `tapkvm-client kiosk enable [box address]` (`disable`, `status`): the viewer plays full-screen whenever you are signed in and is started again if it stops. Windows keeps it running with a start entry for your user; macOS with a LaunchAgent. Decoding is in software there. On Linux, `tapkvm-viewer kiosk …` hands over to `tapkvm-viewer-kiosk`.

## Raspberry Pi as a viewer (TV box)

1. Install the `tapkvm-client` package (`.deb` or `.rpm`, docs/RELEASING.md); it pulls in GStreamer. Without a package: the headless build (docs/BUILD.md) plus GStreamer from the distribution.
2. Run `tapkvm-client add <server> --pair <code>`.
3. Try `tapkvm-client play --backend gst --video-sink kmssink`. To start it at boot, set the options in `/etc/default/tapkvm-client-tv` and `systemctl enable --now tapkvm-client-tv` (the package ships the unit, off by default).

`decodebin` selects the Pi's hardware H.264 decoder automatically.
