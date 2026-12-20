# tapkvm-client: the TapKVM client

The client is a window program that shows a TapKVM box's picture and sound and controls its source with your keyboard and mouse. It is built for Windows (x64 and ARM64), macOS (Apple Silicon; Macs with an Intel processor are not supported from 1.0.15, D147) and Linux (x86-64, ARM64 and ARMv7 with a desktop, including a Raspberry Pi 3B and up). [PLATFORMS.md](PLATFORMS.md) says which file is for which computer. These are native apps, not web pages (D27). iOS and Android apps will use the same protocol (docs/PROTOCOL.md).

Since 1.0.15 (D144) there is one client and it has no command-line commands: adding servers, recording, updates and the full-screen screen are all in the window. There is no client for a Pi Zero W, Pi 1 or RISC-V board (too slow to decode the picture in software, or not built); those run the server only.

## Install

**Windows:** unzip `tapkvm-client-<v>-windows-x64.zip` (or `-arm64`) and run `install.ps1` in it (`powershell -ExecutionPolicy Bypass -File .\install.ps1`). It installs for your user, without admin rights, to `%LOCALAPPDATA%\Programs\TapKVM`, and adds a Start-menu shortcut *TapKVM* and an *Apps* entry *TapKVM client*. `-AddToPath` also puts `tapkvm-client` on PATH; `-Uninstall` removes it all.

**macOS:** open `TapKVM-<v>-macos-apple-silicon.dmg` and drag TapKVM to Applications. The app is signed ad hoc, not notarized: the first start needs right-click → Open. There is no build for Macs with an Intel processor (D147); a copy built for one by hand says so when it checks for updates.

**Debian, Ubuntu, Raspberry Pi OS:** `sudo apt install ./tapkvm-client_<v>_<arch>.deb` (`amd64`, `arm64`, or `armhf` for 32-bit ARM). **Fedora and similar:** `sudo dnf install ./tapkvm-client-<v>-1.<arch>.rpm` (`x86_64`, `aarch64`, `armv7hl`). The client is then in the menu as **TapKVM**. The package installs `/usr/bin/tapkvm-client`, the full-screen launcher `/usr/bin/tapkvm-client-kiosk`, the menu entry and icons, and links with the names of 1.0.14 (`tapkvm-viewer`, `tapkvm-viewer-kiosk`). It starts nothing at install.
- It needs Debian 12 (bookworm), Raspberry Pi OS bookworm, Ubuntu 22.04, Fedora 36 or newer (glibc 2.35); apt or dnf refuses an older system. **Older systems** (Rocky Linux and AlmaLinux 8 and 9, Ubuntu 18.04 and 20.04, Debian 10 and 11, Amazon Linux 2) use `tapkvm-client-compat`, the same client linked for glibc 2.17 (D153): `sudo apt install ./tapkvm-client-compat_<v>_<arch>.deb`, `sudo dnf install ./tapkvm-client-compat-<v>-1.<arch>.rpm` (`yum` on Amazon Linux 2), or `tapkvm-client-<v>-linux-<arch>-compat.tar.gz`. It installs the same commands and keeps the settings; the two packages replace each other (dnf: add `--allowerasing` to switch), and each updates to its own kind. It needs the system's sound library (libasound); on very old systems the graphics libraries may be too old for the window.
- The armhf package is for ARMv7 and newer (Pi 2, 3, 4, 5 and Zero 2 W on 32-bit Raspberry Pi OS). It refuses to install on a Pi Zero W or Pi 1 (D134).
- Without a package: `tapkvm-client-<v>-linux-<arch>.tar.gz` (`x86_64`, `aarch64`, `armv7`) holds the folder `tapkvm-client-<v>-linux-<arch>/` with the program `tapkvm-client`.
- For a Raspberry Pi 3B and up, `tapkvm-<v>-raspberry-pi-3b-and-up.tar.gz` holds the client .deb and tarball for 64-bit and 32-bit next to the server.

**From another computer, over SSH:** `scripts/deploy-client.sh <user>@<computer>` installs the client on a Raspberry Pi 3B and up with a desktop or any Linux PC: the .deb with apt where the release has one, else the program in `/usr/local/bin` with the same menu entry and launcher. Options:
- `--kiosk [SERVER]`: a screen that only shows the box (see [Full screen at login](#full-screen-at-login-kiosk)). Also turns Wi-Fi power saving off.
- `--autostart`: open the window when the desktop starts; with `--fullscreen`, open it full screen, playing.
- `--release <dir>`: take the client from this release folder (default: the newest in `dist/release/`, else the build in `dist/prod/bin/`).
- `--uninstall`: remove the client, its menu entry and its start at login. Saved servers stay.

It needs key-based SSH and sudo on that computer. It does not sign in to the box: add the box in the window afterwards. Its `--help` has the details.

**Starting it:** from the menu, or `tapkvm-client [SERVER] [--fullscreen]`: the window opens with the server list, or connected to the saved server `SERVER` (its name or address), full screen with `--fullscreen`. On Windows no console window opens.

## Add a server

1. Start the client. Boxes on the local network appear under *On this network*: click *Add…*. Over a VPN, type `host[:port]` under *Add by address* and click *Add…* (IPv6 works bare or as `[fe80::1]:8443`).
2. **Certificate check:** TapKVM boxes use their own certificate. The client shows its fingerprint with **Accept** and **Reject**. Accept only if it matches the box's dashboard or `/root/tapkvm-admin-credentials.txt`. It is remembered (pinned, D4).
   - **If it changes later** (reinstall, a backup with a new certificate, the admin's own certificate), the client stops and shows a second warning with the old and new fingerprints. **Accept new certificate** pins the new one and reconnects; **Reject** goes back to the server list (D41).
3. **Sign in** with username and password (and the authenticator code if the account has one), or tick *Use a 6-digit pairing code from the admin* and enter a code. An admin makes the code on the box's admin page: Clients & users → Add a client. The password is not kept: the box gives this computer a device token.

The server list then has *Connect*, *Settings…* and a menu (*Make it the default*, *Sign in again…*, *Forget…*). *Forget…* removes the address, certificate and sign-in from this computer; the device stays listed on the box until an admin removes it there (Clients & users, Devices).

## Watching and control

### The window (D124)

- **Menu bar** (File, View, Control, Sound, Help), a **toolbar** with the things used most, and a **status bar** that always says: connected or not, how the link is protected (🔒 *Encrypted (TLS, certificate pinned)* or 🔓 *Unencrypted video on the local network*), the picture's size and rate, who has remote control and which mouse type the box presents, the volume and the number of viewers. Toolbar and status bar can be hidden (View). In full screen one bar stays at the top: the menu, the toolbar (shown even if hidden in View) with *Take control* / *Release control*, *Exit full screen* in place of *Full screen*, and *Quit*, then the status line (D142; the status bar at the bottom goes, nothing is shown twice). A full-screen screen starts watching only; leaving full screen gives back control taken in full screen (D133), while control taken in the window stays (D142).
- **Menu ticks:** entries that are on or in use (View → Full screen, Picture size, Smooth when resized, Statistics, Stream quality, Toolbar, Status bar; Control → Mouse type; Sound → Mute) show a check mark in a column of their own, empty when off, so the labels line up. A selected row is a darker shade of the accent with white text, readable in the light and the dark theme (D142).
- **Over the internet (D159):** a box with remote access on (its admin page, Settings → Network → *Remote access*; [REMOTE-ACCESS.md](REMOTE-ACCESS.md)) tells the client its tunnel's hostname, which is saved with the box; it can also be typed as the box's *Internet address* in Server settings, for a box this computer has not reached at home. When the box does not answer on its own address within 2 seconds, the client checks that the tunnel reaches the box, with the box's own pinned certificate, and connects through it; the status line then ends in *over the internet*. While on the tunnel it checks the box's own address in the background and moves back as soon as it answers twice in a row, without a lost-connection message. The unencrypted local-network video (D62) is never used through the tunnel. The Pi kiosk does the same (it runs this client).
- **Server list:** every saved server with *Connect*, *Settings…* and a menu (make it the default, sign in again, forget). Boxes found on the network that you don't have yet are listed below, then *Add by address*.

| Key / action | Effect |
|---|---|
| **F**, **F11** or double-click | Full screen |
| **Esc** | Leave full screen, while controlling too (D142; in a window, while controlling, Esc goes to the source). The web preview leaves full screen on one press |
| **M** | Mute / unmute |
| **+** / **−** | Volume ±10 % |
| **S** | Statistics overlay: stream format, received fps/bitrate, decode errors and skipped frames, audio queue, A/V offset, and how the link is protected |
| **R** | Start or stop recording (File → Start recording; see [Recording](#recording)) |
| **P** | Save a PNG snapshot of the picture (`tapkvm-YYYY-MM-DD_HH-MM-SS-mmm.png`, UTC) to the snapshots folder: Pictures unless Preferences name another |
| **Ctrl+I** | Connection details: server, version, who you are signed in as, encryption, the route (this network, or over the internet through the box's tunnel) and the tunnel's hostname, the certificate's fingerprint (with *Copy*), picture, quality level, mouse type, who controls |
| **Ctrl+,** | Preferences |
| **Ctrl+W** / **Ctrl+Q** | Back to the server list / quit. While you control the source, Quit (and closing the window) first asks *Quit while controlling the source?*; Preferences → *ask before closing while controlling a source* (on by default) turns that off |
| **F1** | The list of shortcuts |
| **Ctrl+Alt+C** / **Ctrl+Alt+R** | Take / release remote control (on a Mac: Control+Option+C / Control+Option+R) |

While the window controls the source, every key goes to the source; only Ctrl+Alt+R and, in full screen, Esc stay with the client. The other shortcuts work again after you release control.

### Remote control

With the *remote control* permission, when it is on (D44, D49):

- *Take control* on the toolbar or in the Control menu. Mouse, drag, scroll wheel and keyboard on the picture then go to the source.
- **Control → Send keys** sends what your own system would keep: Ctrl+Alt+Del, Alt+Tab, Alt+F4, the Windows key, Print Screen, Ctrl+Alt+F1… **Type the clipboard** and **Type text…** have the box type text key by key (passwords, commands). **Macros** lists the box's saved ones. **Power** wakes the source or presses its power button.
- **Mouse type.** The box presents either an *absolute* mouse (the default: the pointer lands exactly where you point) or a *relative* one (for sources that ignore absolute pointers). It is the box's setting, shown in the status bar. While you hold remote control you can change it in **Control → Mouse type** (D125): the client asks first, because the source sees keyboard and mouse unplugged and plugged in again and it changes the box for everyone; then take control again. It can also be set in the admin page (Settings → Remote control → Remote control (keyboard/mouse)). With a relative mouse the window holds the pointer while you are in control and sends movement like a plugged-in mouse; Ctrl+Alt+R gives it back. *Control → Reset the pointer position* moves it to a known corner again.
- On the unencrypted local-network video link, keyboard, mouse and power are not available (they never travel unencrypted); the Control menu says so. Untick *Use unencrypted video* in the server's settings to always use the encrypted connection.

### Stream quality

View → Stream quality (D125): *Automatic* (the box adapts to the viewers and the Wi-Fi) or one fixed level, each listed with its size, frame rate and Mbit/s, for example "1280×720 at 60 fps, 4 Mbit/s". The box has one encoder, so the choice applies to everyone watching; your account needs the permission to change settings (admins have it), otherwise the menu shows the level in use. The levels come from what the source sends and what the board can encode; the size of the HDMI signal itself is set on the source.

### Settings for each server

*Settings…* in the list, or File → Server settings; saved per server in `client.toml`:

| Page | What |
|---|---|
| Server | Name (yours to choose), notes, address, account and certificate; *Forget this server* |
| Connection | Reconnect by itself; use the unencrypted local-network video when the box offers it (off = always TLS). That link carries video only: *Take control* reconnects encrypted for the session first (D133) |
| Picture | (How this window shows it; what the box sends is **View → Stream quality**.) Stretch to window (default, D133), fit to window, fill (crop) or actual size (1:1); smooth or sharp when resized; start in fullscreen; statistics |
| Sound | Play this server's sound; its own volume and mute instead of the app's. While the box sends no sound (HDMI sound off, or nothing connected) this, the volume and mute show off and can't be used; your choice comes back with the sound (D134) |
| Keyboard and mouse | Take control as soon as the picture is there; the pointer shown over the picture (small cross, arrow, hidden); scroll speed and direction; ask before a power action or Ctrl+Alt+Del |

### Preferences

File → Preferences, for the app on this computer: light, dark or as the system; size of text and buttons; toolbar and status bar; the default server and whether to connect to it at start; ask before closing while controlling a source; full screen at login (*Turn on* / *Turn off*, see [Full screen at login](#full-screen-at-login-kiosk)); this device's name as the box shows it; the snapshots folder (when set, recordings go there too); updates (see [Updates](#updates)).

The client watches and controls. Users, video settings, the mouse type and updates of the box are managed in the box's admin page (Help → Open the box's admin page).

### Behaviour you'll notice (D8)

- On *Buffering*, *No HDMI signal* or *Reconnecting…*, the **last picture stays on screen** with a message; audio pauses.
- **"No audio"** appears when the box has no audio connected.
- Reconnection is automatic (1 → 10 s backoff).
- A revoked device or deleted account stops with a message; sign in again.
- **A/V sync:** the picture is shown as soon as it is decoded; audio follows it using the frame timestamps (both use the server's clock). Audio more than 40 ms ahead of the picture gets a little silence inserted, more than 80 ms behind gets trimmed; inside that band nothing changes. Sync restarts after a stream discontinuity, encoder restart or pause, and audio plays on arrival while the picture is frozen. The audio queue is capped at 500 ms.

## Recording

File → Start recording, the *Record* button on the toolbar, or **R** records what the window shows: the picture as H.264 (`.h264`) and the sound as Ogg/Opus (`.ogg`). File → Stop recording (or **R** again) stops and saves. The files go to `Videos/TapKVM` in your home folder, or to the snapshots folder if Preferences name one. To join them into one file: `ffmpeg -i clip.h264 -i clip.ogg -c copy clip.mkv`.

The box itself can also record to Matroska on a USB drive or network share (docs/OPERATIONS.md).

## Updates

**Check:** after connecting, the client asks the box once for a newer version (Preferences → Updates: *After connecting, ask the box for a newer version of this app*, on by default). Help → Check for a newer version asks now. When there is one, Help → Install update appears.

**Install:** Help → Install update downloads it, checks it and replaces the program. Restart the client to use it.
- **From the box:** an admin may upload builds (System → Maintenance → *Monitoring & client updates*). When a client older than the box checks and the box keeps nothing newer for it, the box downloads its own version's client from its release (from the GitHub repository the box updates from; not while that is turned off) and offers it on the next check. Meanwhile *Check for a newer version* says the box is getting it.
- **From GitHub:** when the box has nothing newer, the client may ask GitHub itself. Preferences → Updates: *If the box has none, ask GitHub* (on by default) and *GitHub repository* (empty: the one built into this client, the same as the box's; or `owner/name` of another). `TAPKVM_UPDATE_FROM_GITHUB=0` turns it off whatever Preferences say. A download is used only when the release's `SHA256SUMS` is signed with a TapKVM release key built into the client and lists the file exactly. If GitHub can't be reached, the box's "up to date" answer stands and the reason is shown as a note.
- **A Mac** (D155) is updated from its signed disk image: Help → Install update downloads `TapKVM-<v>-macos-apple-silicon.dmg`, checks it and keeps it in Downloads; open it and drag TapKVM to Applications. The program inside TapKVM.app is never replaced (that would break the app's signature).
- **A package install** (.deb or .rpm) is left to its package manager: Help → Install update downloads the checked package to the Downloads folder and shows the command, for example `sudo apt install ./tapkvm-client_<v>_<arch>.deb` or `sudo dnf install …`.
- **Safety:** only over the box's pinned certificate (never trust-on-first-use); the version must be newer, the download must come from that box's `/api/client/download/<key>`, and the file must match the announced size and SHA-256 before anything is replaced.
- **Replacement:** the new file is written to `<exe>.new`, the running program is renamed to `<exe>.old` and the new one is renamed into place (this works on Windows too). `<exe>.old` is deleted on the next start, and Restart starts the program from the path it was started from (on Linux the running program's own path moves to `.old`). The program's folder must be writable by you.
- **Platform key** `<os>-<arch>`: os `linux`, `macos` or `windows`; arch `x86_64`, `aarch64` or `armv7` (from the build target). The box picks the build by this key (API: `GET /api/client/update?platform=&version=`, `GET /api/client/download/<key>`, device token as Bearer; docs/PROTOCOL.md).
- **Audit trail:** the box records each client account's reported version when it changes (`update.viewer_version`), each download of an update (`update.viewer_download`) and each client build it fetched from the release (`update.viewer_fetch`): Logs & audit → Audit trail.

## Full screen at login (kiosk)

A screen that only shows the box: the client plays the default server full screen whenever you are logged in (so at boot, with automatic login), and starts again within 3 seconds if it stops.

**Turn it on:** add and sign in to the box in the window first. Then Preferences → Full screen at login → *Turn on* (it plays the default server; with one saved server, that one). *Turn off* stops it.
- **Windows** keeps it running with a start entry for your user; **macOS** with a LaunchAgent; **Linux** with the launcher below.
- The window fills the screen with one bar at the top: *Take control*, *Exit full screen* and *Quit*, then the status line. It starts watching only (D133).
- **Quitting** (Quit on the toolbar) is respected: it ends the screen until the next login (on Linux, or `systemctl --user restart tapkvm-client`). A crash is started again.
- Where wgpu finds no real graphics chip (only a software renderer, as on a Pi 3B), the client draws with OpenGL (D142). `TAPKVM_RENDERER=glow` or `wgpu` forces one (`gl` and `opengl` also mean OpenGL).
- On a Pi 3B the client shows about 26 of 30 frames a second of a 1280×1024 picture, on about 1.6 of its 4 cores.

**On Linux, the launcher** `tapkvm-client-kiosk` (from the package, or `packaging/client/` when installed by `scripts/deploy-client.sh`), as the desktop's user:

```bash
tapkvm-client-kiosk enable          # or: enable <server> when several boxes are saved
tapkvm-client-kiosk status          # is it on, and is the client playing
tapkvm-client-kiosk disable
```

- It runs as a systemd user service, `tapkvm-client.service`. `journalctl --user -u tapkvm-client` shows what it did.
- Its settings are in `~/.config/tapkvm/kiosk.env`, one `NAME=value` per line. `enable <server>` sets `TAPKVM_KIOSK_SERVER=` there and keeps the other lines.
- A screen set up by 1.0.14 (`tapkvm-viewer.service`, `viewer-kiosk.env`) keeps working; `enable` moves it to the names above.
- `TAPKVM_KIOSK_PLAYER=hardware` (1.0.14's GStreamer hardware player) is ignored: the launcher prints a note to remove the line. 1.0.15 removed the hardware player.
- From another computer: `scripts/deploy-client.sh <user>@<computer> --kiosk [SERVER]` installs the client and turns this on.
- This is for a computer with a desktop. A board without one (Raspberry Pi OS Lite) needs a desktop installed first; 1.0.15 removed the TV box service that played without one.

## Settings files

- **Saved servers** (addresses, pinned fingerprints, device tokens, per-server settings and Preferences):
  - Linux: `~/.config/tapkvm/client.toml`
  - macOS: `~/Library/Application Support/tapkvm/client.toml`
  - Windows: `%APPDATA%\tapkvm\client.toml`
  
  The file has mode 0600 on Unix. `TAPKVM_CLIENT_CONFIG` names another file.
- **Full screen at login on Linux:** `~/.config/tapkvm/kiosk.env` and the user service `~/.config/systemd/user/tapkvm-client.service`.
- **macOS LaunchAgent:** `~/Library/LaunchAgents/org.tapkvm.viewer-kiosk.plist` (the name of 1.0.14, kept so a Mac set up then is found).
- **Windows start entry:** `TapKVMKiosk` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

## Upgrading from 1.0.14

1.0.14 had two programs: the desktop viewer (`tapkvm-viewer`) and the command-line client (`tapkvm-client`, also the TV box service). 1.0.15's `tapkvm-client` takes the place of both.

- **A 1.0.14 viewer** has no GitHub updater: it updates from its box. Once the box runs 1.0.15, Help → Check for a newer version in the 1.0.14 viewer offers the 1.0.15 client.
  - Installed by hand: it updates itself from the box and keeps its settings.
  - Installed from a package: it says to update with the package manager, for example `sudo apt install ./tapkvm-client_<v>_<arch>.deb` or `sudo dnf install ./tapkvm-client-<v>-1.<arch>.rpm`. The new package replaces `tapkvm-viewer` and keeps the settings, trusted servers and full screen at login.
- **A 1.0.14 headless `tapkvm-client` package:** installing the 1.0.15 package removes the TV box service (`tapkvm-client-tv`) and the `tapkvm-tv` account. Its saved server is not moved: add the box in the window. On a Pi Zero W or Pi 1 the 1.0.15 client can't be installed; remove the old package there.
- Older entries keep starting the client: a menu or script that runs `tapkvm-viewer`, `tapkvm-viewer-kiosk`, or the 1.0.14 Windows and macOS start-at-login entries.

## Troubleshooting

- **The picture stalls for seconds on Wi-Fi** (seen on a Pi 3B): Wi-Fi power saving makes the radio sleep between packets, and the box may drop the screen as silent. `tapkvm-client-kiosk status` warns when it is on for the Wi-Fi in use. `scripts/deploy-client.sh --kiosk` turns it off (`/etc/NetworkManager/conf.d/tapkvm-viewer-wifi-powersave.conf`, from the next reconnect or restart; `--uninstall` removes it). By hand: `sudo nmcli connection modify <Wi-Fi name> 802-11-wireless.powersave 2`, then reconnect.
- **"The device was removed" or a refused sign-in:** the device or account was revoked on the box. Use *Sign in again…* in the server list.
- **The certificate changed:** see [Add a server](#add-a-server). Compare the new fingerprint with the box's dashboard before you accept it.
- **No box under *On this network*:** normal over a VPN or another subnet. Add it by address.
- **The armhf package refuses to install:** the board is ARMv6 (Pi Zero W, Pi 1). There is no client for it.
- **apt or dnf refuses the package:** the system's C library is too old (see [Install](#install)).
- **The full-screen screen does not start on Linux:** `tapkvm-client-kiosk status`, then `journalctl --user -u tapkvm-client`. Check that the box is added and signed in in the window, and that the desktop logs in by itself.
- **Logs:** start the client from a terminal with `RUST_LOG=info tapkvm-client` to see what it does.
