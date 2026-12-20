# Stage B test plan

How every feature is tested and fixed before a release, one feature at a time.
[ROADMAP.md](ROADMAP.md) lists the features (B1–B17) and tracks their state;
this file says **what to run and what to look at** for each. How the test
suites themselves work is in [TESTING.md](TESTING.md).

## How to work through it

For each feature, in order:

1. Run its **automated** tests. All must pass.
2. Do its **hands-on** checks, each one as written. Note what you saw.
3. Something fails: write a failing test for it first where one is possible,
   fix, and run steps 1–2 for that feature again.
4. Tick the feature in ROADMAP.md with the date and the build (`git rev-parse
   --short HEAD`). A check that couldn't be done (missing hardware) is written
   down as *not checked*, never ticked.

Rules that hold throughout:

- **Never weaken a control to make a test pass** (authenticator, elevation,
  audit, signature checks). A test that needs a signed-in admin on a device
  uses `sudo tapkvm-server admin login-code USER` on a development build, written
  to a file, not printed.
- **A device** below means the Pi Zero W with the C790 unless another board is
  named; `USER@DEVICE` is its SSH login.
- **A browser** means the admin page at three widths (phone 375, tablet 768,
  desktop 1280) and in both themes, unless the check says otherwise.
- Record results in `docs/devlog/<date>.md`.

## Before starting (once, on the development PC)

| Step | Command | Pass |
|---|---|---|
| Everything fast | `scripts/check.sh` | format, lint (both build variants), all unit tests, dependency audit |
| End to end | `scripts/check.sh --e2e` | every check of the Docker suite |
| Coverage report | `scripts/check.sh --coverage` | report in `~/.cache/tapkvm/logs/coverage/`; note the percentage |
| Distribution matrix | `scripts/test-distros.sh` (or `scripts/check.sh --distros`) | unit tests, packages, upgrade and the installer's package step pass on every image in `scripts/lib/distro-images.txt`: Debian 13 and 12, Ubuntu 26.04 and 24.04, Fedora 44, Rocky Linux 9, AlmaLinux 9 and 10, Arch (D91, D142) |
| Cross-builds | `scripts/build-all.sh` | a binary for every target |

Then deploy a **development** build to the device:
`scripts/device/deploy.sh USER@DEVICE --dev`, and
`scripts/device/deploy.sh USER@DEVICE --check`.

---

## B1 — Installer and preflight

**Automated:** `scripts/test-distros.sh` (its installer step is `scripts/test-installer.sh`); `bash -n` on every file in `scripts/install/` and `scripts/preflight/`.

**Hands-on:**
- [ ] A freshly flashed card: `scripts/preflight.sh` reports clock, package sources, tools and Wi-Fi; `--fix` repairs what it reports as fixable; a second run reports nothing to fix.
- [ ] Full install on the fresh card completes without warnings; a second run changes nothing and keeps the hotspot password.
- [ ] `--reset`: asks for RESET, removes TapKVM's data, installs as new with a new admin password; saved Wi-Fi networks survive.
- [ ] An image with the clock set a year back: preflight sets the clock before touching packages; signature checking was never turned off (read the log).
- [ ] An unsupported system (for example Alpine or openSUSE in a container): refused in the first step, with the reason, nothing installed.
- [ ] A board without Wi-Fi (or with the adapter removed): the installer says there will be no hotspot and carries on.

## B2 — Board and OS profiles

**Automated:** `cargo test -p tapkvm-server -- board distro pipeline`.

**Hands-on:**
- [ ] On the device: `tapkvm-server board` names the right profile and lists what it found (capture device, encoder, USB device port).
- [ ] Copy `/proc/device-tree/model`, `/proc/cpuinfo` and `/etc/os-release` from the device into the board's fixture folder; the detection test still passes with the real files.

## B3 — Video and audio

**Automated:** `cargo test -p tapkvm-server -- pipeline input quality`; the stream section of the Docker suite.

**Hands-on (device):**
- [ ] `scripts/device/smoke.sh USER@DEVICE --frame FILE`: frames decode, the saved frame shows the source's picture, no restarts.
- [ ] Each HDMI input mode in *Settings → Video & audio → HDMI input mode*, including the computer and DVR modes (D133): the source switches, the picture returns within a few seconds in that size.
- [ ] Pi Zero W at its 2.5 Mbit/s cap (D133): `top` shows well under 75 % CPU while streaming; `vcgencmd measure_temp` stays lower than at 6 Mbit/s.
- [ ] Unplug and replug HDMI; switch to a different source: the picture returns without restarting TapKVM, and the device stays reachable.
- [ ] A source with sound: audio is heard in the desktop app and stays in sync for 10 minutes.
- [ ] A copy-protected source: the dashboard says *probably HDCP*.
- [ ] Recording: start, stop, download, play.

## B4 — Sign-in, sessions, authenticator

**Automated:** `cargo test -p tapkvm-server -- tests::api tests::perms auth`; the sign-in section of the Docker suite.

**Hands-on (browser):**
- [ ] Wrong password: one generic message, the button is busy meanwhile, lockout after the configured number of tries and it is in the audit trail.
- [ ] Set up the authenticator; download the recovery codes; sign in with a code from the app and once with a recovery code (it works once only).
- [ ] *Lock*, then an action that needs elevation: asks for the code again.
- [ ] Session length, idle and elevated minutes set to small values: each ends when it should.
- [ ] *Sign out everywhere else* ends another browser's session; changing the password does too.
- [ ] The sign-in page shows no version, hostname or help that would aid an outsider.

## B5 — Users, groups, permissions

**Automated:** `cargo test -p tapkvm-server -- perm tests::perms tests::access`.

**Hands-on (browser):**
- [ ] One user in each built-in group: the sidebar shows only what the group may open; a direct link to another page shows nothing and the API answers 403.
- [ ] A custom group with two permissions works as defined.
- [ ] A user who may manage users can't give out a permission they don't have, and can't edit an administrator.
- [ ] `docs/ACCESS.md` matches the routes (`TAPKVM_REGEN_ACCESS=1` produces no change).

## B6 — Apps

**Automated:** `cargo test -p tapkvm-client -p tapkvm-proto`; `cargo test -p tapkvm-server -- tests::stream tests::plain`.

**Hands-on:**
- [ ] Desktop app, first connection: the self-signed certificate warning shows the fingerprint; *Reject* connects nothing; *Accept* remembers it; a changed certificate warns again.
- [ ] Pair with a code; revoke the device in the admin page: the app is disconnected within seconds.
- [ ] Unencrypted video on the local network on and off: the app follows, and the security check shows it while on.
- [ ] Screenshot and the Power menu work; reconnect after the device restarts.
- [ ] Full screen (D133): the bar with the status stays at the top in the client and the web preview (D142); Take control works from it; leaving full screen releases only control taken in full screen (control taken in the window stays); Quit while controlling asks first, then ends the app. The picture is stretched by default; Fit and Fill keep clicks on target.
- [ ] Full-screen screen on a Pi 3B (Preferences → Full screen at login → *Turn on*, or `tapkvm-client-kiosk enable`): the client window with its toolbar and status bar; stretched to the screen; a quality change (picture size change) never leaves a half picture; Quit quits and stays quit; `systemctl --user restart tapkvm-client` brings it back; killing the client brings it back. A screen set up by 1.0.14 (`tapkvm-viewer.service`) still starts after the upgrade, and `tapkvm-client-kiosk enable` moves it to `tapkvm-client.service`.
- [ ] Taking control while on the unencrypted link reconnects over TLS first.
- [ ] On a Pi 3B with a desktop, the client window draws with OpenGL (`journalctl --user -u tapkvm-client` or the terminal says "drawing with OpenGL") and leaves the processor mostly idle.

## B7 — Remote control

**Automated:** `cargo test -p tapkvm-server -- kvm tests::kvm tests::js`; `cargo test -p tapkvm-hid-proto`.

**Hands-on (device plus a source):**
- [ ] Built-in USB: the source lists a keyboard and mouse; typing, modifier combinations, absolute and relative mouse, drag (a pattern lock), wheel.
- [ ] Touch on a phone: tap, drag, long-press.
- [ ] Mouse capture in the browser and its release key; a gamepad if one is at hand.
- [ ] Paste as typing and a macro on a source with each keyboard layout that is available; a non-US layout types the right characters.
- [ ] A second admin takes over: the first is told, keys are released.
- [ ] Each external adapter that is owned (CH9329, Pico bridge, an Arduino with native USB): *Test the adapter* answers, and the checks above pass through it.
- [ ] USB speed *full* and *high*, and each current setting: the source still accepts the device.
- [ ] Keep-awake: the source doesn't blank while nobody controls, and nothing moves while somebody does.
- [ ] The DVR as the source, at its real resolution, with its own menus.

## B8 — Virtual media, power, serial console

**Automated:** `cargo test -p tapkvm-server -- media power gpio console`.

**Hands-on (device, with the wiring in [HARDWARE.md](HARDWARE.md)):**
- [ ] Upload an ISO and a disk image; insert each; the source sees a CD-ROM and a drive; eject. A PC boots from the ISO at *USB speed: high*.
- [ ] A writable disk: the source's changes are in the image afterwards; read-only refuses writes.
- [ ] The drive's state shows in the admin page when the server runs sandboxed.
- [ ] Wake-on-LAN wakes a PC on the same network.
- [ ] Power button, force off and reset through an optocoupler; the power LED reads on and off; a line already in use is refused with a clear message.
- [ ] Serial console over a USB-serial cable: boot messages, typing, *Send break*; it closes on sign-out and after the idle time; a second viewer is refused.

## B9 — Remote Desktop

**Automated:** `cargo test -p tapkvm-server --features rdp -- rdp`; the negotiation check in the Docker suite.

**Hands-on:**
- [ ] Windows Remote Desktop, the Mac's Windows App and Remmina each: sign in with an TapKVM account, see the picture, control with keyboard and mouse.
- [ ] An account with an authenticator is asked for its code; a Remote-Desktop-only account can't open the admin page; a watch-only account can't control.
- [ ] The certificate fingerprint the client shows matches *Settings → Remote control → Remote Desktop*.
- [ ] Sign-ins and failures are in the audit trail; the security check shows Remote Desktop is on.
- [ ] An app without H.264 (Ubuntu's Remmina) shows a still picture within a few seconds, about one a second; `rdp.stills` is in the audit trail.

## B9b — VNC

**Automated:** `cargo test -p tapkvm-server -- vnc` (sign-in over real TLS, both kinds of picture through a session, settings, firewall, security check); the banner and security-type checks in the Docker suite.

**Hands-on:**
- [ ] TigerVNC and Remmina each: sign in with a TapKVM account, see the picture, control with keyboard and mouse.
- [ ] An app set to the classic VNC password can't connect.
- [ ] The certificate fingerprint the app shows matches the VNC card.

## B10 — Home Assistant and RTSP

**Automated:** `cargo test -p tapkvm-server -- tests::ha rtsp`; the ffmpeg and mosquitto sections of the Docker suite.

**Hands-on:**
- [ ] A Home Assistant instance: add the camera with the shown address; the picture plays; revoke the login and it stops.
- [ ] MQTT: the status entities appear and change (HDMI lost, viewers); the recording switch works.
- [ ] An RTSP app on a phone plays the stream on the local network and is refused from outside it.

## B11 — Wi-Fi, hotspot, name, clock

**Automated:** `cargo test -p tapkvm-server -- netd keyfile timefix`.

**Hands-on (device):**
- [ ] Join a WPA2 network, a WPA2/WPA3 network and, if available, a WPA3-only one from the admin page. While joining, `ps -eo args | grep nmcli` on the device shows **no password**; the events show no "on the command line" warning (D81).
- [ ] A wrong password fails with a message, and a previously working profile of the same name still works afterwards.
- [ ] An SSID with a space, a semicolon and a non-ASCII letter joins.
- [ ] Out of range of every saved network: the hotspot starts (`ps` shows no password), the setup page opens on a phone, joining a network there returns to normal.
- [ ] A changed hotspot password is used by the next hotspot.
- [ ] A router that hands out a domain: links use `name.domain`; one that doesn't: `.local`.
- [ ] Clock: wrong at boot, corrected from the internet; with the internet blocked, from the router; later re-checked against the internet.
- [ ] Wi-Fi self-repair: with the driver unloaded by hand, it is reloaded and logged.

## B12 — Terminal, modules, packages, files, SSH keys

**Automated:** `cargo test -p tapkvm-server -- terminal modules sealed netd_admin`; the terminal section of the Docker suite.

**Hands-on (browser on the device):**
- [ ] Web terminal: a shell opens as the configured account, resizes, copies and pastes; a used link is refused; it closes on sign-out; opening and closing are audited and the content is not.
- [ ] Kernel modules: load and unload a harmless one; a protected one is refused.
- [ ] Packages: list, install one, update.
- [ ] Files: browse, upload, download a folder, rename, delete; **View** opens a text file, an image, a PDF and a recording in the page (after the code, audited). **TapKVM's data folder, `/etc/tapkvm` and the first-run credentials file can't be opened, changed, moved or deleted**; a download of `/etc` or `/var/lib` comes without them; the disk-image folder stays reachable (D81).
- [ ] SSH: generate a key of each type with a passphrase, download it once, sign in with it; remove it.
- [ ] Linux users: add, set a password, passwordless sudo on and off, delete.

## B13 — Storage, shares, backups, updates

**Automated:** `cargo test -p tapkvm-server -- shares backup update storage`.

**Hands-on (device):**
- [ ] An NFS share and an SMB share mount, survive a restart, and unmount; a wrong password gives a clear error and is not logged.
- [ ] Backup: download; restore on a freshly installed card; users, settings and the audit trail are back, and the chain verifies.
- [ ] Scheduled backup to a share runs and old ones are pruned.
- [ ] Server update from a file: a wrong or unsigned file is refused; a good one installs and the service comes back.
- [ ] Update from GitHub releases (D133), once the repository is public: *Check now* shows the newest release and the package for this device; *Download and install* installs it; a release without a package for the device says so. When the newest release runs, *Reinstall this version* installs it again and the audit trail shows `update.github.reinstall`.
- [ ] After an install over SSH or from a `.deb`, the Update card shows the version change and how it was installed.
- [ ] A plain `.tar.gz` backup is refused with a clear message (D133).
- [ ] The daily and weekly restart jobs: off by default; when on, the device restarts between 03:00 and 05:00 and not again the same night.
- [ ] SD-card write intervals: the values are kept within their limits; *Save to disk now* works; pulling power loses no more than the configured interval.
- [ ] *Reboot device* right after a settings change: the change and the reboot's audit entry are there after the restart (saved first, D142); with the data disk read-only, the page says why the save failed and restarts only after you accept restarting unsaved.
- [ ] A share whose server is switched off: System → Storage & backup answers within a few seconds with "folder not answering"; an NFS export with `root_squash` is refused for recordings with the `all_squash,anonuid=` hint.

## B14 — Security checks, audit, alerts

**Automated:** `cargo test -p tapkvm-server -- compliance alerts db`.

**Hands-on:**
- [ ] Every check on the page: its state is right for the device, and each *Fix* button does what it says and is audited.
- [ ] Default passwords: a Linux account given the password `raspberry` (and one whose password is its own name) is named within a minute and the check fails; after changing it the check passes. The first-run file warning goes when the file is deleted.
- [ ] The external scanner (Lynis) installs, runs and its findings show.
- [ ] `sudo tapkvm-server admin audit verify` passes; after editing a row by hand on a copy, it fails and names the row.
- [ ] An alert by each configured channel arrives; log forwarding reaches a syslog receiver.

## B15 — Dashboard and the admin page

**Automated:** `cargo test -p tapkvm-server -- tests::consistency tests::js stats`.

**Hands-on (browser):**
- [ ] The dashboard widgets show the device's real numbers (compare with `top`, `free -m`, `df -h`, `vcgencmd measure_temp`).
- [ ] Every page and sub-page at the three widths, in both themes: no overlap, no sideways scrolling, every button reachable.
- [ ] Menu sections with sub-pages open and close with a tap, on a phone and a desktop (D133).
- [ ] Live preview: picture modes, full screen without control, the full-screen bar (pointer and touch).
- [ ] The slide-in menu by touch and by keyboard (Tab, Enter, Escape).
- [ ] The hotspot setup page on a phone, in both themes.
- [ ] No errors in the browser console on any page.
- [ ] Then: split `app.js` into modules page by page (ROADMAP 4.4), re-checking each page; tighten the style policy with the terminal open (4.7).

## B16 — Other boards and architectures

**Automated:** `scripts/build-all.sh`; the board profile tests.

**Hands-on:** for each board that is available, B1–B3 and the dashboard, and whether its profile's *untested* note can go. Also (D134):
- [ ] The capture device is found by itself (`device = "auto"`; the log names it), with a CSI board and with a USB grabber (MJPEG and raw).
- [ ] A USB grabber's own sound plays.
- [ ] *Use board defaults* fills in pins that match the board's header; *Read the LED now* follows the source's LED; the power and reset presses work on the wired lines.
- [ ] The suggested header UART talks to an adapter (*Test the adapter*).
- [ ] The full-screen screen (`tapkvm-client-kiosk status`) keeps up with the picture on the board's desktop.
- [ ] Sound over Wi-Fi: no crackle or clicks for 10 minutes with the box on Wi-Fi; the statistics show few dropouts.
- [ ] With HDMI sound switched off, every sound control (preview, client bar, server settings) shows off; switched on again, they come back.

## B17 — Packaging and publishing

**Automated:** `scripts/package.sh`; `cargo deny check`.

**Hands-on:**
- [ ] The package installs and purges cleanly on a fresh system.
- [ ] (D134) A `.deb` upgrade of a set-up box brings new update keys; the Update card says "a .deb package"; the armhf client package refuses a Pi Zero W.
- [ ] (D144) A 1.0.14 viewer on a 1.0.15 box: *Help → Check for a newer version* offers the 1.0.15 client; a hand-installed copy updates itself, a package install says to run `sudo apt install ./tapkvm-client_<version>_<arch>.deb`; after it, the saved servers and full screen at login still work.
- [ ] (D134) `scripts/uninstall.sh` leaves nothing that starts at boot; `--purge` removes the data.
- [ ] (D134) A fresh Fedora install is reachable through firewalld; a re-run with `--yes` keeps `--no-usb-gadget`.
- [ ] A clean clone builds and passes `scripts/check.sh` following only the README.
- [ ] `git grep` finds no private detail (addresses, hostnames, account names, the owner's e-mail, device models that identify the owner).
- [ ] LICENSE, third-party notices and SECURITY.md are present and current.

---

## Automated test plan (D137, done 2026-12-13)

What could be tested without hardware, added before 1.0.12. Each group was committed on its own after a full `scripts/check.sh --e2e`; each bug found has its own fix commit and CHANGELOG entry.

| Group | Added | Bugs found and fixed |
|---|---|---|
| 0 Panic safety, fuzzing | 12 fuzz targets (`fuzz/`: VNC, RTSP, RDP, backups, update packages, CH9329, the client's Ogg writer → server reader, Ogg, API JSON, control-socket JSON, H.264 Annex B, stream frame headers), their seeds as unit tests; update apply/roll-back with a mocked systemctl (21); uninstall in a container (18) | RDP fast-path length underflow (vendored fix); uninstall without systemd stopped half-way |
| 1 Security | malformed tokens, cookies and CSRF; idle sessions and elevation through the router; parallel guesses; one code sent many times at once; moved, damaged and half-migrated secrets; root helper arguments refused first; restore path components | Required authenticator outside the admin page; parallel wrong passwords passed the limit; TOTP replay race; open RDP/VNC sessions kept after the rule changed; backup symlink and FIFO race; encrypted backups in the file manager |
| 2 Data, backups, migrations | 1.0.0 and 1.0.10 database fixtures; damaged files; a kill at every flush step; every byte of a backup flipped and cut; interrupted restore retried; the audit chain across prune/restore/roll-back and concurrent appends | An empty database file beat a good previous one |
| 3 Updates, lifecycle | restart schedule over two weeks with a mocked clock; exact GitHub download URLs; verify-deb upgrade from 1.0.10 | Restarts stopped after the clock had been ahead; GitHub URLs could leave the repository; saving the update source always failed |
| 4–5 Streaming, boards, protocols | property tests for the quality ladder and the hub's reconnect sweeps; each board fixture won outright by its own profile; VNC partial messages and oversized lengths | Board bitrate limits exceeded by rounding |
| 6–7 Interactions, page behaviour | `tests/interactions.rs`; JS property tests for picture placement, pointer mapping and the audio jitter buffer | NaN pointer positions on an unsized picture |
| Audit (D140) | TPM record damaged or deleted; binder and opener differ; factory reset recorded; TPM timeout; recovery codes with a locked key | All five (see D140) |

**Still needs hardware or a real install** (not faked): a real TPM (binding, swap, clear, the udev rule), a battery-backed clock, sound over the C790's I2S, boards other than the Pi Zero W and Pi 3B, firewalld and the hardware watchdog on a real install, a real Home Assistant, a real kill -9 of the server under load (covered at unit level by the flush crash states). Not done in this round: an e2e "combinations" section (the in-process interaction tests cover the same pairs), the installer steps in every distribution container for this release (run with the release build).

## Production install (after B1–B17)

1. Build **without** the sign-in-code feature (a plain `scripts/device/deploy.sh USER@DEVICE`).
2. Install on a freshly flashed card; the owner types the hotspot password themself.
3. Turn off what was on only for testing: web terminal, Remote Desktop and unencrypted video unless wanted, passwordless sudo for the login account.
4. Set up the authenticator and download the recovery codes; work the security checks page down to no failures.
5. Take a backup and store it off the device.
6. Soak for 24–48 hours with a source connected and a viewer open now and then; watch temperature, memory, power flags and Wi-Fi drops. Only then rely on it.
