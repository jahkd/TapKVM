# Stage B test plan

This plan tells how to test and fix every feature before a release, one feature at a time.
[ROADMAP.md](ROADMAP.md) lists the features (B1–B17) and records their state.
There is no B9: it was Remote Desktop, which 1.3.0 removed (D186).
This file tells **what to run and what to examine** for each feature. [TESTING.md](TESTING.md)
tells how the test suites themselves work.

## How to work through it

For each feature, in order:

1. Run its **automated** tests. All tests must pass.
2. Do its **hands-on** checks, each one as written. Write down what you saw.
3. If a check fails, first write a failing test for it where possible.
   Then fix the problem, and do steps 1–2 for that feature again.
4. Tick the feature in ROADMAP.md with the date and the build (`git rev-parse
   --short HEAD`). If you could not do a check (missing hardware), write it
   down as *not checked*. Never tick it.

Rules for all features:

- **Never weaken a control to make a test pass** (authenticator, elevation,
  audit, signature checks). A test that needs a signed-in admin on a device
  uses `sudo tapkvm-server admin login-code USER`. The
  command prints a link that works one time, for 10 minutes. Keep it out of notes and logs.
- **A device** below means a supported Raspberry Pi with the C790, unless another board is
  named. `USER@DEVICE` is its SSH login.
- **A browser** means the admin page at three widths (phone 375, tablet 768,
  desktop 1280) and in both themes, unless the check says otherwise.
- Record results in `docs/devlog/<date>.md`.

## Before starting (once, on the development PC)

| Step | Command | Pass |
|---|---|---|
| Everything fast | `scripts/check.sh` | format, lint (both build variants), all unit tests, dependency audit |
| End to end | `scripts/check.sh --e2e` | every check of the Docker suite |
| Code scanning | `scripts/check.sh --codeql` | no result outside `.codeql-accepted` (D164) |
| Coverage report | `scripts/check.sh --coverage` | report in `~/.cache/tapkvm/logs/coverage/`. Write down the percentage |
| Distribution matrix | `scripts/test-distros.sh` (or `scripts/check.sh --distros`) | Unit tests, packages, upgrade and the package step of the installer pass on every image in `scripts/lib/distro-images.txt`. The images: Debian 13 and 12, Ubuntu 26.04 and 24.04, Fedora 44, Rocky Linux 9, AlmaLinux 9 and 10, Arch (D91, D142) |
| Cross-builds | `scripts/build-all.sh` | a binary for every target |

Then deploy a **development** build to the device:
`scripts/device/deploy.sh USER@DEVICE --dev`, and
`scripts/device/deploy.sh USER@DEVICE --check`.

---

## B1 — Installer and preflight

**Automated:** `scripts/test-distros.sh` (its installer step is `scripts/test-installer.sh`). Also `bash -n` on every file in `scripts/install/` and `scripts/preflight/`.

**Hands-on:**
- [ ] A freshly flashed card: `scripts/preflight.sh` reports clock, package sources, tools and Wi-Fi. `--fix` repairs what it reports as fixable. A second run reports nothing to fix.
- [ ] A full install on the fresh card completes without warnings. A second run changes nothing and keeps the hotspot password.
- [ ] `--reset`: asks for RESET, removes the data of TapKVM, and installs as new with a new admin password. Saved Wi-Fi networks stay.
- [ ] An image with the clock set a year back: preflight sets the clock before it changes packages. The log shows that signature checks were never turned off.
- [ ] An unsupported system (for example Alpine or openSUSE in a container): refused in the first step, with the reason, nothing installed.
- [ ] A board without Wi-Fi (or with the adapter removed): the installer says that there will be no hotspot, and continues.

## B2 — Board and OS profiles

**Automated:** `cargo test -p tapkvm-server -- board distro pipeline`.

**Hands-on:**
- [ ] On the device: `tapkvm-server board` names the right profile and lists what it found (capture device, encoder, USB device port).
- [ ] Copy `/proc/device-tree/model`, `/proc/cpuinfo` and `/etc/os-release` from the device into the fixture folder of the board. The detection test still passes with the real files.

## B3 — Video and audio

**Automated:** `cargo test -p tapkvm-server -- pipeline input quality`. Also the stream section of the Docker suite.

**Hands-on (device):**
- [ ] `scripts/device/smoke.sh USER@DEVICE --frame FILE`: frames decode, the saved frame shows the picture of the source, no restarts.
- [ ] Each HDMI input mode in *Settings → Video & audio → HDMI input mode*, including the computer and DVR modes (D133). The source switches, and the picture comes back within a few seconds in that size.
- [ ] Zero 2 W at its 4 Mbit/s cap (D133): `top` shows much less than 75 % CPU while streaming. `vcgencmd measure_temp` stays lower than at 6 Mbit/s.
- [ ] Unplug and replug HDMI, then switch to a different source. The picture comes back without a restart of TapKVM, and the device stays reachable.
- [ ] A source with sound: the desktop app plays the audio, and the audio stays in sync for 10 minutes.
- [ ] A copy-protected source: the dashboard says *probably HDCP*.
- [ ] Recording: start, stop, download, play.

## B4 — Sign-in, sessions, authenticator

**Automated:** `cargo test -p tapkvm-server -- tests::api tests::perms auth`. Also the sign-in section of the Docker suite.

**Hands-on (browser):**
- [ ] Wrong password: one generic message, and the button is busy meanwhile. A lockout comes after the configured number of tries, and the audit trail shows it.
- [ ] Set up the authenticator and download the recovery codes. Sign in with a code from the app, and once with a recovery code (it works once only).
- [ ] *Lock*, then an action that needs elevation: asks for the code again.
- [ ] Session length, idle and elevated minutes set to small values: each ends when it should.
- [ ] *Sign out everywhere else* ends the session of another browser. A password change also does this.
- [ ] The sign-in page shows no version, hostname or help that an outsider could use.

## B5 — Users, groups, permissions

**Automated:** `cargo test -p tapkvm-server -- perm tests::perms tests::access`.

**Hands-on (browser):**
- [ ] One user in each built-in group: the sidebar shows only what the group can open. A direct link to another page shows nothing, and the API answers 403.
- [ ] A custom group with two permissions works as defined.
- [ ] A user who can manage users cannot give a permission that they do not have, and cannot edit an administrator.
- [ ] `docs/ACCESS.md` matches the routes (`TAPKVM_REGEN_ACCESS=1` makes no change).

## B6 — Apps

**Automated:** `cargo test -p tapkvm-client -p tapkvm-proto -p tapkvm-reach -p tapkvm-mobile`, and `scripts/build-android.sh --lint`. On a Mac, `scripts/build-ios.sh --test`. Also `cargo test -p tapkvm-server -- tests::stream tests::plain`.

**Hands-on:**
- [ ] Desktop app, first connection: the warning for the self-signed certificate shows the fingerprint. *Reject* connects nothing. *Accept* remembers it. A changed certificate gives the warning again.
- [ ] Pair with a code, then revoke the device in the admin page. The app disconnects within seconds.
- [ ] Unencrypted video on the local network on and off: the app follows, and the security check shows it while on.
- [ ] Screenshot and the Power menu work. The app connects again after the device restarts.
- [ ] Full screen (D133): the bar with the status stays at the top in the client and the web preview (D142). Take control works from the bar.
  Leaving full screen releases only control taken in full screen (control taken in the window stays). Quit while controlling asks first, then ends the app.
  The picture is stretched by default. Fit and Fill keep clicks on target.
- [ ] Full-screen screen on a Pi 3B (Preferences → Full screen at login → *Turn on*, or `tapkvm-client-kiosk enable`). The client window shows with its toolbar and status bar, stretched to the screen.
  A quality change (picture size change) never leaves a half picture. Quit quits and the client stays closed.
  `systemctl --user restart tapkvm-client` brings it back. If you kill the client, it comes back.
  A screen set up by 1.0.14 (`tapkvm-viewer.service`) still starts after the upgrade. `tapkvm-client-kiosk enable` moves it to `tapkvm-client.service`.
- [ ] If you take control while on the unencrypted link, the app first connects again over TLS.
- [ ] On a Pi 3B with a desktop, the client window draws with OpenGL (`journalctl --user -u tapkvm-client` or the terminal says "drawing with OpenGL"). The processor stays mostly idle.
- [ ] Android app: pair with the QR code of the box, watch, take control and type. The viewer is landscape (D169).
  A double tap turns full screen on and off, and the dock comes back with a tap (D177).
- [ ] Android app, first start: the page of the permissions shows one time. *Continue* without an answer opens the list. *Settings*, *Permissions* shows the state (D228).
- [ ] Android app: the sound of the box plays, and a call pauses it. The volume and *Mute* stay with the box (D226).
- [ ] Android app: right click, wheel, drag and double click on the source, then the same with the relative mouse type (D229).
- [ ] Android app: a macro, a text from the clipboard, *Wake over the network* and *Stream quality*. The app shows the answer of the box (D229).
- [ ] Phone or tablet: sign in to a saved box with a typed pairing code (D232).
- [ ] Android app: a default box with *Start after boot*, then with *Kiosk mode*. Start the device again. The box opens in full screen without control (D232).
- [ ] Tablet with a real keyboard and mouse: move, right click, wheel, *Esc*, a held key, Ctrl+Alt+R (D233).
- [ ] Gestures (D239) on a phone, on the touchpad of a Chromebook and on the touchscreen of a computer. Do each one: tap, tap with two fingers, two fingers up and down, tap then drag. Use both mouse types.
- [ ] Desktop client with the relative mouse type: click *Take control*, then click many times. Control stays. Ctrl+Alt+M frees the pointer, and a click on the picture holds it again (D237).
- [ ] Chromebook or FydeOS: change the size of the window while a box is open, then use the mouse, the touchpad and the keyboard. Do the same with the relative mouse type (D236).
- [ ] Android app: a snapshot and a recording are in the gallery. The recording plays with sound (D227).
- [ ] Desktop app: a recording is one `.mkv` file, and opens in VLC with a double-click, with sound (D227).
- [ ] Android 17: without *Nearby devices*, the box list says so and asks for it (D167).
- [ ] iPhone and iPad: pair with the QR code, watch, take control and type. Sound plays, and a call pauses it (D231).
- [ ] iPhone and iPad: a snapshot and a recording are in Photos. The recording plays from the start, with sound (D231).
- [ ] iPhone and iPad: without *Local Network*, the list of boxes says so (D231).
- [ ] iPhone and iPad: a default box opens in full screen without control when the app starts (D232).
- [ ] iPhone and iPad: go to another app and come back. Control ends, and the stream opens again (D231).
- [ ] iPhone and iPad: select each value of *Video decoding*. *Statistics* shows the decoder in use (D231).
- [ ] iPad with a real mouse and keyboard, relative mouse type: a click on the picture captures the mouse. Ctrl+Alt+M frees it, and Ctrl+Alt+R ends control (D274).
- [ ] Limit of viewers: set *Viewers at the same time* to 1 and open two apps. The second one says *server full* (D266).
- [ ] Remote access on (Settings → Network): with the phone on mobile data, a paired box plays through the tunnel (D159).
  On another network, the pairing link adds the box to the desktop client. The address alone does not (D176).
- [ ] Admin page over the internet (D185): off by default. When it is on, an administrator opens the page from a phone app and the desktop client on another network.
  The box asks for the code or the password first. `sudo tapkvm-server admin tunnel page-off` ends the open page and locks the function.
- [ ] Updates (D170, D171): a desktop client and an Android app built from this code with a lower version find the newer release and install it.
  A client from a .deb, an .rpm or the Mac disk image puts the checked file in Downloads and shows the last step.
  With *Install updates automatically* off, they only tell.

## B7 — Remote control

**Automated:** `cargo test -p tapkvm-server -- kvm tests::kvm tests::js`. Also `cargo test -p tapkvm-hid-proto`.

**Hands-on (device plus a source):**
- [ ] Built-in USB: the source lists a keyboard and mouse. Typing, modifier combinations, absolute and relative mouse, drag (a pattern lock), wheel.
- [ ] Touch on a phone: tap, drag, long-press.
- [ ] Mouse capture in the browser and its release key. A gamepad if one is available.
- [ ] Paste as typing and a macro on a source with each keyboard layout that is available. A non-US layout types the right characters.
- [ ] A second admin takes over: the first admin gets a message, and the keys are released.
- [ ] Each external adapter that you have (Pico, Pico 2, an Arduino with native USB, CH9329): *Test the adapter* answers, and the checks above pass through it.
- [ ] USB speed *full* and *high*, and each current setting: the source still accepts the device.
- [ ] Keep-awake: the source does not blank while nobody controls, and nothing moves while somebody does.
- [ ] The DVR as the source, at its real resolution, with its own menus.

## B8 — Virtual media, power, serial console

**Automated:** `cargo test -p tapkvm-server -- media power gpio console`.

**Hands-on (device, with the wiring in [HARDWARE.md](HARDWARE.md)):**
- [ ] Upload an ISO and a disk image, and insert each. The source sees a CD-ROM and a drive. Eject. A PC boots from the ISO at *USB speed: high*.
- [ ] A writable disk: the changes from the source are in the image afterwards. Read-only refuses writes.
- [ ] The admin page shows the state of the drive when the server runs sandboxed.
- [ ] Wake-on-LAN wakes a PC on the same network.
- [ ] Power button, force off and reset through an optocoupler. The power LED reads on and off. A line that is already in use is refused with a clear message.
- [ ] Serial console over a USB-serial cable: boot messages, typing, *Send break*. The console closes on sign-out and after the idle time. A second viewer is refused.

## B10 — Home Assistant and RTSP

**Automated:** `cargo test -p tapkvm-server -- tests::ha rtsp`. Also the ffmpeg and mosquitto sections of the Docker suite.

**Hands-on:**
- [ ] A Home Assistant instance: add the camera with the shown address. The picture plays. Revoke the login, and the picture stops.
- [ ] MQTT: the status entities appear and change (HDMI lost, viewers). The recording switch works.
- [ ] An RTSP app on a phone plays the stream on the local network, and is refused from outside it.

## B11 — Wi-Fi, hotspot, name, clock

**Automated:** `cargo test -p tapkvm-server -- netd keyfile timefix`.

**Hands-on (device):**
- [ ] Join a WPA2 network, a WPA2/WPA3 network and, if available, a WPA3-only one from the admin page. While joining, `ps -eo args | grep nmcli` on the device shows **no password**. The events show no "on the command line" warning (D81).
- [ ] A wrong password fails with a message. A profile of the same name that worked before still works afterwards.
- [ ] An SSID with a space, a semicolon and a non-ASCII letter joins.
- [ ] Out of range of every saved network: the hotspot starts (`ps` shows no password), and the setup page opens on a phone. If you join a network there, the device goes back to normal.
- [ ] The next hotspot uses a changed hotspot password.
- [ ] A router that gives a domain: links use `name.domain`. A router that does not: `.local`.
- [ ] Clock: wrong at boot, corrected from the internet. With the internet blocked, corrected from the router. Later, checked again against the internet.
- [ ] Wi-Fi self-repair: if you unload the driver by hand, the device loads it again and logs this.

## B12 — Terminal, modules, packages, files, SSH keys

**Automated:** `cargo test -p tapkvm-server -- terminal modules sealed netd_admin`. Also the terminal section of the Docker suite.

**Hands-on (browser on the device):**
- [ ] Web terminal: a shell opens as the configured account, resizes, copies and pastes. A used link is refused. The terminal closes on sign-out. Opening and closing are audited, and the content is not.
- [ ] Kernel modules: load and unload a harmless one. A protected one is refused.
- [ ] Packages: list, install one, update.
- [ ] Files: browse, upload, download a folder, rename, delete. **View** opens a text file, an image, a PDF and a recording in the page (after the code, audited).
  **No user can open, change, move or delete these: the data folder of TapKVM, `/etc/tapkvm` and the first-run credentials file**.
  A download of `/etc` or `/var/lib` comes without them. The disk-image folder stays reachable (D81).
- [ ] SSH: generate a key of each type with a passphrase, download it once, and sign in with it. Remove it.
- [ ] Linux users: add, set a password, passwordless sudo on and off, delete.

## B13 — Storage, shares, backups, updates

**Automated:** `cargo test -p tapkvm-server -- shares backup update storage`.

**Hands-on (device):**
- [ ] An NFS share and an SMB share mount, stay after a restart, and unmount. A wrong password gives a clear error and is not logged.
- [ ] Backup: download it, then restore it on a freshly installed card. Users, settings and the audit trail are back, and the chain verifies.
- [ ] A scheduled backup to a share runs, and old backups are pruned.
- [ ] Server update from a file: a wrong or unsigned file is refused. A good one installs, and the service comes back.
- [ ] Update from GitHub releases (D133), when the repository is public. *Check now* shows the newest release and the package for this device.
  *Download and install* installs it. A release without a package for the device says so.
  When the newest release runs, *Reinstall this version* installs it again, and the audit trail shows `update.github.reinstall`.
- [ ] *install by itself at night* (D199): on after a new installation. With a newer release, the job says that the version waits.
  In the night the box installs it. While an app watches, it does not.
- [ ] After an install over SSH or from a `.deb`, the Update card shows the version change and how it was installed.
- [ ] A plain `.tar.gz` backup is refused with a clear message (D133).
- [ ] The daily and weekly restart jobs: off by default. When on, the device restarts between 03:00 and 05:00, and not again the same night.
- [ ] SD-card write intervals: the values stay within their limits. *Save to disk now* works. If you pull the power, the loss is not more than the configured interval.
- [ ] *Reboot device* immediately after a settings change: after the restart, the change and the audit entry of the reboot are there (saved first, D142).
  With the data disk read-only, the page tells why the save failed. It restarts only after you accept a restart without a save.
- [ ] A share whose server is off: System → Storage & backup answers within a few seconds with "folder not answering". An NFS export with `root_squash` is refused for recordings, with the `all_squash,anonuid=` hint.

## B14 — Security checks, audit, alerts

**Automated:** `cargo test -p tapkvm-server -- compliance alerts db`.

**Hands-on:**
- [ ] Every check on the page: its state is right for the device. Each *Fix* button does what it says and is audited.
- [ ] Default passwords: give a Linux account the password `raspberry` (and give one account its own name as password). The page names it within a minute, and the check fails. After a password change, the check passes. The first-run file warning goes away when the file is deleted.
- [ ] The external scanner (Lynis) installs and runs, and its findings show.
- [ ] `sudo tapkvm-server admin audit verify` passes. After you edit a row by hand on a copy, it fails and names the row.
- [ ] An alert arrives through each configured channel. Log forwarding gets to a syslog receiver.

## B15 — Dashboard and the admin page

**Automated:** `cargo test -p tapkvm-server -- tests::consistency tests::js stats`.

**Hands-on (browser):**
- [ ] The dashboard widgets show the real numbers of the device (compare with `top`, `free -m`, `df -h`, `vcgencmd measure_temp`).
- [ ] Every page and sub-page at the three widths, in both themes: no overlap, no sideways scrolling, every button reachable.
- [ ] Menu sections with sub-pages open and close with a tap, on a phone and a desktop (D133).
- [ ] Live preview: picture modes, full screen without control, the full-screen bar (pointer and touch).
- [ ] The slide-in menu by touch and by keyboard (Tab, Enter, Escape).
- [ ] The hotspot setup page on a phone, in both themes.
- [ ] No errors in the browser console on any page.
- [ ] Make the style policy stricter with the terminal open (4.7).

## B16 — Other boards and architectures

**Automated:** `scripts/build-all.sh`. Also the board profile tests.

**Hands-on:** for each board that is available, do B1–B3 and the dashboard. Also decide if the `status` of its profile can change to `tested`. Also (D134):
- [ ] The server finds the capture device by itself (`device = "auto"`, the log names it), with a CSI board and with a USB grabber (MJPEG and raw).
- [ ] The sound of a USB grabber plays.
- [ ] *Use board defaults* fills in pins that match the header of the board. *Read the LED now* follows the LED of the source. The power and reset presses work on the wired lines.
- [ ] The suggested header UART talks to an adapter (*Test the adapter*).
- [ ] The full-screen screen (`tapkvm-client-kiosk status`) keeps up with the picture on the desktop of the board.
- [ ] Sound over Wi-Fi: no crackle or clicks for 10 minutes with the box on Wi-Fi. The statistics show few dropouts.
- [ ] With HDMI sound off, every sound control (preview, client bar, server settings) shows off. When the sound is on again, the controls come back.

## B17 — Packaging and publishing

**Automated:** `scripts/package.sh`. Also `cargo deny check`.

**Hands-on:**
- [ ] The package installs and purges cleanly on a fresh system.
- [ ] (D134) A `.deb` upgrade of a box that is set up brings new update keys. The Update card says "a .deb package". The armhf client package refuses a Pi Zero W.
- [ ] (D144) A 1.0.14 viewer on a 1.0.15 box: *Help → Check for a newer version* offers the 1.0.15 client. A copy installed by hand updates itself.
  A package install tells you to run `sudo apt install ./tapkvm-client_<version>_<arch>.deb`. After that, the saved servers and full screen at login still work.
- [ ] (D134) `scripts/uninstall.sh` leaves nothing that starts at boot. `--purge` removes the data.
- [ ] (D134) A fresh Fedora install is reachable through firewalld. A second run with `--yes` keeps `--no-usb-gadget`.
- [ ] A clean clone builds and passes `scripts/check.sh` with only the README as a guide.
- [ ] `git grep` finds no private detail (addresses, hostnames, account names, the e-mail of the owner, device models that identify the owner).
- [ ] LICENSE, third-party notices and SECURITY.md are present and current.

---

## Automated test plan (D137, done 2026-12-13)

These are the tests that were possible without hardware, added before 1.0.12. Each group was committed on its own after a full `scripts/check.sh --e2e`. Each bug found has its own fix commit and CHANGELOG entry.

| Group | Added | Bugs found and fixed |
|---|---|---|
| 0 Panic safety, fuzzing | 12 fuzz targets in `fuzz/` (10 since D186), with their seeds as unit tests. The targets: VNC, RTSP, RDP, backups, update packages, CH9329, Ogg, API JSON, control-socket JSON. Also the Ogg writer of the client → the reader of the server, H.264 Annex B, stream frame headers. Update apply/roll-back with a mocked systemctl (21). Uninstall in a container (18) | RDP fast-path length underflow (vendored fix). Uninstall without systemd stopped half-way |
| 1 Security | Malformed tokens, cookies and CSRF. Idle sessions and elevation through the router. Parallel guesses. One code sent many times at once. Moved, damaged and half-migrated secrets. Root helper arguments refused first. Restore path components | The required authenticator outside the admin page. Parallel wrong passwords passed the limit. TOTP replay race. Open RDP/VNC sessions kept after the rule changed. Backup symlink and FIFO race. Encrypted backups in the file manager |
| 2 Data, backups, migrations | 1.0.0 and 1.0.10 database fixtures. Damaged files. A kill at every flush step. Every byte of a backup flipped and cut. An interrupted restore tried again. The audit chain across prune/restore/roll-back and concurrent appends | An empty database file won over a good previous one |
| 3 Updates, lifecycle | Restart schedule over two weeks with a mocked clock. Exact GitHub download URLs. verify-deb upgrade from 1.0.10 | Restarts stopped after the clock was ahead. GitHub URLs could go outside the repository. A save of the update source always failed |
| 4–5 Streaming, boards, protocols | Property tests for the quality ladder and the reconnect sweeps of the hub. Each board fixture won outright by its own profile. VNC partial messages and oversized lengths | Rounding made board bitrates go above their limits |
| 6–7 Interactions, page behaviour | `tests/interactions.rs`. JS property tests for picture placement, pointer mapping and the audio jitter buffer | NaN pointer positions on an unsized picture |
| Audit (D140) | TPM record damaged or deleted. Binder and opener differ. Factory reset recorded. TPM timeout. Recovery codes with a locked key | All five (see D140) |

**Still needs hardware or a real install** (not faked):
- a real TPM (binding, swap, clear, the udev rule)
- a battery-backed clock
- sound over the I2S of the C790
- boards other than the Pi 3B
- firewalld and the hardware watchdog on a real install
- a real Home Assistant
- a real kill -9 of the server under load (the flush crash states cover it at unit level).

Not done in this round: an e2e "combinations" section (the in-process interaction tests cover the same pairs). Also not done: the installer steps in every distribution container for this release (run with the release build).

## Production install (after B1–B17)

1. Install a **production** build (a plain `scripts/device/deploy.sh USER@DEVICE`, without `--dev`).
2. Install on a freshly flashed card. The owner types the hotspot password themself.
3. Turn off what was on only for tests. This is the web terminal and passwordless sudo for the login account.
   Also turn off unencrypted video, unless it is necessary.
4. Set up the authenticator and download the recovery codes. Fix the items on the security checks page until no check fails.
5. Make a backup and keep it off the device.
6. Let the device run for 24–48 hours with a source connected, and open a viewer from time to time.
   Monitor temperature, memory, power flags and Wi-Fi drops. Only then trust the device.
