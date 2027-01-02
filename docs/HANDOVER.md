# Handover: current state of TapKVM

**Read this first when you take over.** Keep it current. A person who changes the state, priorities or known issues updates this file in the same commit.

*Last updated: 2027-01-02 (D1–D276, server release 1.8.0, client release 1.8.0: each program finds the releases of its own part (D179). The admin page (D180) and the Android app (D183) fit more screens, and the desktop client has a new look (D182). GitHub builds production only (D181). The admin page opens over the internet from the apps (D185), and Remote Desktop and VNC are gone (D186). Each part has its own version, changelog, tag and release (D190), and a joint release can have the files of both (D199).)*

## Now (state in one screen)

**Built and verified in software:**
- **Server:** capture supervisor with recovery ladder and software fallback, quality ladder, HDMI-in mode picker (default 720p at the rate of the source, D45, D94). Also audio, RAM database with verified flush, hash-chained audit trail, root helper `netd`.
- **Accounts and security:** argon2id passwords, TOTP with downloadable recovery codes, elevation, granular permissions with seeded groups and no privilege escalation (D49, D60). One-time sign-in link for root in each build (D188). Security checks page with Lynis (D53), crawler and AI-agent blocking (D63), stream cipher choice (D59), optional unencrypted LAN video (D62).
- **Admin web page** (Vue and Tailwind 4 in `portal/`, offline): dashboard, live preview with remote keyboard/mouse/touch/gamepad, users and groups, Wi-Fi and hotspot, SSH keys and key generator. Also Linux users and sudoers, file manager, network shares (D55), connected devices (D54), session times (D56), web terminal (D66). Also kernel modules and packages (D67), backup/restore, self-update.
- **Other ways in:** native Rust client, a window program (D144 removed the headless client and its TV box service). RTSP and MQTT for Home Assistant (D43). Also a uci-style settings command line (D64).
- **Remote keyboard and mouse** through the USB gadget (D44): relative or absolute mouse, mouse capture, USB speed and current options.
- **Boards and GPUs:** Pi Zero 2 W/3/4/5, Rockchip, Jetson, i.MX, RISC-V, x86 with NVENC/VA-API (D47, D48). One installer for apt, dnf/yum and pacman (D91, openSUSE dropped in 1.0.15, D145).
- **Operations (D39–D41):** systemd and hardware watchdogs, clock correction with NTP from the internet or the local network (D40), alerts, scheduled backups, recording, metrics, remote syslog. Also Wi-Fi self-repair (D61), `.deb`/`.rpm` (production and development) and desktop packaging, SBOM (D90, D104).
- **Audit and access hygiene (1.0.0):** the web terminal needs the permission of root, which the root helper checks (D113). Every audit entry can go off the device over syslog UDP/TCP/TLS or an HTTPS webhook (D114). Access Review export and 90-day app sign-ins (D115). Desktop app icons (D116). Third-party notices (D117).
- **Platforms (1.0.5, D126):** `build-all.sh` also makes the ARM Linux clients and Windows on ARM. `scripts/build-macos.sh` makes the Apple Silicon set on a Mac (D147: no Intel or universal set from 1.0.15). The cross image is `tapkvm-cross:1.100.1-7`.
- **Client window (1.0.5, D124):** menu bar, toolbar, status bar, dialogs. A profile per saved server, and app preferences in `client.toml`. Encryption and mouse type always shown, relative-mouse pointer capture, Send keys. From the client, over the stream, a user can change the mouse type (while in control) and the stream quality (with `settings.manage`) (`tune`, D125). Apart from this, the client only watches and controls. The box is managed in its admin page.
- **Hardware inventory (1.0.3, D122):** System → Hardware (board, processor, interfaces, Bluetooth, disks, PCI, USB, sensors, Download as JSON). Dashboard cards for interfaces and disks, from the kernel tables only. Memory modules from the root helper (SMBIOS). Audited download, job *Watch for hardware changes*, and `hardware.json` in the diagnostics bundle.
- **Security tools (1.0.1, D119):** fail2ban (Security checks → Fail2ban, dashboard widget), needrestart (System → Restarts, dashboard widget, daily job), apt-listbugs (Packages card), libpam-tmpdir (Web terminal card). A Security checks Fix installs each tool, and its page manages it. The code handles the conflicts.

- **1.0.11 (D133):**
  - Pictures stretched by default (viewer, kiosk, admin page).
  - Full-screen bars with Take/Release control, Exit and Quit (hide after 10 s).
  - A full-screen screen watches until a user takes control, and gives control back when the user leaves.
  - The kiosk restarts only after a failure. The hardware player restarts on a picture-size change (the half-picture bug).
  - Menu sections open and close on tap. Board `max_bitrate_kbps` (Pi Zero W 2500). Seven computer/DVR HDMI-in modes.
  - Every version change recorded at start. Updates from GitHub releases (off until a repository is set). Daily/weekly device restart jobs (off).
  - Restore accepts only `.tapkvmbak`. Program icons (Windows `.exe` resources through zig, Linux menu icon, a server icon).
- **Also in 1.0.11 (D132):** dead viewer connections give their place back within seconds.
- **Also in 1.0.11 (D134):** work that is not specific to a board, OS or CPU:
  - 19 more board profiles (from mainline device trees).
  - Capture device and Wi-Fi interface `auto`. Raw-video USB grabbers and their sound cards. Pi-only V4L2 encoder tuning. Board `max_fps_1080` honoured.
  - GPIO chip per line by label, LED pull, line picker, board `[gpio]`/`[serial]` suggestions.
  - Adaptive sound buffering (viewer, browser, GStreamer). Sound controls follow the box.
  - Installer: `install.env`, firewalld/ufw, Arch/MicroOS/chrony/wicked, SD-card checks, watchdog, `scripts/uninstall.sh`.
  - Packages: ARMv6 guard, openSUSE deps, upgrade refresh.
  - Updates: exact CPU, channel, lock, no retry of failed releases.
- **1.0.12 (D135–D140):** everything after the 1.0.11 tag. D135 is the SOC 2 hardening:
  - TOTP secrets encrypted at rest with the device key. If a TPM 2.0 is present, it seals the key. If that TPM disappears, the box fails closed with a factory reset.
  - Required authenticators and password rules (Settings → Security → Sign-in rules).
  - Hardware clock binding and write-back, and a thin systemd sandbox for `tapkvm-netd`.
  - Pinned CI actions with CodeQL/gitleaks/provenance, and a signed `SHA256SUMS-desktop`.
  - `SECURITY.md`, and the generated `docs/SOC2-EVIDENCE.md`.

  The checks with a real TPM and a real hardware clock are in the list of open hardware checks below.
- **1.0.14 (D142):**
  - The installer no longer lets the hardware watchdog reset a board during updates. A power cut during a save keeps the save. Everything is saved before any reboot or restart job.
  - Actions that can cause harm ask with the reason and an "I understand the risk" box. They do not refuse. An example is recordings on a wearing disk, remembered per folder and resettable under Settings → Security → Accepted risks.
  - The server probes the hardware and does not trust the board profile (`missing_hardware`, "Not available on this hardware").
  - A network share that stops answering no longer stalls the server. The server refuses at once folders that the service cannot write.
  - The page can show files and recordings.
  - The admin page audit: permissions per control, confirmation before deletes and restarts, escaped values, and polls that do not keep a session alive.
  - Where wgpu finds no graphics chip, the viewer draws with OpenGL. It always leaves full screen with Esc.
  - Development switches only in development builds, and the `dist/prod|dev/` layout.
  - Every supported distribution in containers (`scripts/test-distros.sh`), and a docs check (`scripts/lib/check-docs.sh`).
  - Builds and checks at about 90% of the machine (`--jobs`, `--max-load`).
- **1.0.15 (D143–D147, never published, released as 1.0.16, D148):** two products. The server is released for Linux only. The client is one window program (`tapkvm-client`) for Linux x64/ARM64/ARMv7 (Debian 12 or newer), Windows and macOS. It replaces the desktop viewer of 1.0.14 and has no command line. Add server, Record, Install update and Full screen at login are in the window. The headless client, its GStreamer hardware player and the `tapkvm-client-tv` service are gone. ARMv6 (Pi Zero W, Pi 1) and RISC-V get no client.

  The tests use `tapkvm-test-client` (feature `test-tools`, never released). `packaging/test-client-upgrade.sh` checks the upgrade from a 1.0.14 viewer and from the 1.0.14 headless client.
- **1.1.0 (D159–D164):**
  - Remote access through the own Cloudflare tunnel of the owner, end to end encrypted, for every app (D159). Tested on the Pi Zero W and the Android emulator in both directions.
  - The bell with tasks and alerts by permission (D161).
  - The Android app keeps its boxes with the token sealed in the Android Keystore. It shows their status, tries a lost stream again and has a dev build with samples (D162).
  - Installation of the running release again from GitHub (D163). CodeQL on the PC (D164).
- **1.1.2 (D165, D166):** the screens of the Android app are Kotlin and Jetpack Compose over the Rust engine. The docs and the app text follow ASD-STE100, and `scripts/lib/check-ste.sh` checks them.
- **1.1.6 (D167, D168):** the Android app works with the *Nearby devices* permission of Android 17 and stays on Wi-Fi. CI builds the disk image on macOS 26 if macOS 27 gives no runner. GitHub gave no macOS runner for this release, so its disk image was built on a MacBook.
- **1.2.0 (D169–D178):** the summary is in `CHANGELOG.md`. GitHub gave no macOS runner in two tries, so the disk image was built on a MacBook from the commit of the tag. The other files are from CI.
- **1.3.0 (D179–D189):** the summary is at the top of this file. It was "Latest" on GitHub until 1.4.0. The owner tried the draft on the devices before the publication. GitHub gave no macOS runner, so the disk image was built on a MacBook from the tag.
- **1.4.0 (D191–D199), 2026-12-26:** the server, the clients and the first joint release. The two changelogs have the summary. GitHub gave no macOS runner in two tries, so the disk image was built on a MacBook from the tag. The other files are from CI.
- **1.5.0 (D200–D209), 2026-12-27:** the server, the clients and the joint release. The two changelogs have the summary. GitHub gave no macOS runner in two tries, so the disk image was built on a MacBook from the commit of the tag. The other files are from CI.
- **1.5.1 (D210–D213), 2026-12-27:** the server, the clients and the joint release. Capture cards get only a mode that they have, and have a setting for it. The keyboard adapter fits the voltage of the board. 74 boards have a profile (`docs/BOARDS.md`). Only the Linux client has a change: a corrected copy of `zbus` (D213). GitHub gave no macOS runner in two tries, so the disk image was built on a MacBook from the commit of the tag. No capture card, Pico or new board was here for a test. The capture card test used the kernel module `vivid`.
- **1.8.0 (D269–D275), 2027-01-02:** the server, the clients and the joint release. The client for computers uses the video hardware of many more graphics chips, with Direct3D 11 on Windows and VA-API on Linux. The admin page names the graphics chips of the box, and installs Pico firmware from GitHub.
- **1.7.3 (D264–D268), 2027-01-02:** the server, the clients and the joint release. The admin page sets how many can watch. In the Android app, a drag with a touchpad works on FydeOS, and the video hardware of more devices starts. The desktop client has *Video decoding* in its *View* menu. Each app tests that its texts and icons stand out. The files were built as for 1.7.2.
- **1.7.2 (D263), 2027-01-01:** the server, the clients and the joint release. The box keeps the diagnostics of a device that allows it, and each box has its own switch. The first report comes sooner, and so does the change to software on phones. The files were built on the PC and the Mac of the owner. Only the Android app and the setup programs for Windows are from GitHub. Thus the files have no build provenance, and the signed lists give the proof.
- **1.7.1 (D245–D262), 2027-01-01:** the server, the clients and the joint release. The box updates a Pico over the serial wires, and a Pico runs only signed firmware. The remote mouse, the sound and the setup hotspot work with more sources and phones. The apps find boxes and use the video hardware on FydeOS.
- **1.7.0 (D224–D244), 2027-01-01:** the server, the clients and the joint release. The admin page is a Vue project now, and apt and dnf follow each update package. The Android app plays the sound of the box. It takes snapshots and records, and a page shows its permissions. It has the functions of the desktop client. A recording of the apps is one video file. An app for iPhone and iPad uses the same engine, and it builds from the source. The clients keep their layout with large text. The Android app corrects wrong colours of the video hardware (D244). GitHub gave no macOS runner, so a MacBook built the disk image from the tag. The two changelogs have the summary.
- **1.6.1 (D214–D223), 2026-12-30:** the server, the clients and the joint release. The two changelogs have the summary. The tags of 1.6.0 never had a public release, so 1.6.1 has all its changes. GitHub gave no macOS runner in two tries, so the disk image was built on a MacBook from the commit of the tag.
- **Published on GitHub:** 1.8.0 as `v1.8.0` ("Latest"), `server-v1.8.0` and `client-v1.8.0`. The owner removed the older releases and tags. Those before 1.4.0 went in December 2026, 1.4.0 to 1.6.1 on 2027-01-01, and 1.7.0 to 1.7.3 on 2027-01-02. Their commits are in `main`. Their changes are in the section 1.8.0 of each changelog.

**Verification so far:**
- **2693 Rust tests** in 1.8.0 (1882 server, 404 client, 65 remote access, 209 engine of the phone apps, 1 Android library, 6 iOS library, 59 protocol, 9 keyboard-bridge protocol, 25 update packages, 33 tooling). The admin page has its own 261 tests in `portal/`, and 15 in a real browser. They replace part of the Rust tests of the old page. The Android app has 194 tests on the PC and 60 for Android 13 and 15. The iOS app has 72 tests for the simulator. These are unit tests plus in-process API, WebSocket, supervisor, permission, terminal and feature-interaction suites. Also property tests, upgrade fixtures of seven releases from 1.0.0 to 1.7.0, and robustness tests. 12 fuzz targets (`fuzz/`, 30 s each in CI). Shell tests: update apply/roll-back, uninstall, attribution check. clippy `-D warnings` and cargo-deny pass with no advisory exceptions.
- **Drift tests** keep the docs correct. Every route has a guard and is in `docs/PROTOCOL.md` and `docs/ACCESS.md`. Every changing route is audited. Every decision cited in code exists.
- **Docker e2e suite 405/405** (2027-01-02 for 1.8.0). It includes encrypted backups and restore preparation (D107, D108) and the newer features. It also includes a real shell through the web terminal under the policy of root (D113), and audit entries at a TCP syslog collector (D114). Also the access review (D115) and the RTSP and MQTT off-switches.
- **Every supported distribution** in clean containers, 9 images (`scripts/test-distros.sh`, list in `scripts/lib/distro-images.txt`). This covers unit tests, our packages, the upgrade from the previous release, the package step of the installer and the whole installer with systemd (D156).
- **GPU encoders** on a PC: NVENC and AMD VA-API, 300/300 frames.

**On the Pi Zero W (Raspberry Pi OS Trixie, C790): production builds, updated in place from 1.0.0 to 1.0.13.** `pi-smoke.sh` ran after each update. The board was wiped and installed with 1.0.0 on 2026-12-12 (ROADMAP C13) and updated to 1.0.13 on 2026-12-13. 1.0.18 and 1.1.0 were installed there later.

During the 1.0.12 update, the board reset by itself while services restarted. The journal shows no shutdown. The most likely cause is the 1-minute hardware watchdog, while `systemctl daemon-reload` took 14 s at a time on 363 MB. The board came back by itself. The database written during the reset failed verification, and the previous generation replaced it as designed (D31).

Before the reinstall, the 1.0.0 development build passed 21 feature checks on the device. These were one-time sign-in, terminal policy, audit forwarding that refuses plain HTTP, and access review JSON/CSV. Also every admin API page, encrypted backup → download → upload → restore applied, and audit chain verified. The production install passed `smoke.sh --no-stream`. Video on 1.0.0 was not checked, because no HDMI source sent a signal. Earlier builds:
- `scripts/pi-smoke.sh` passes: 720p30 capture → hardware H.264 → a real viewer session decoded with ffprobe. No power, heat or encoder problems.
- Remote keyboard/mouse worked against a MacBook as the HDMI source (absolute mode, full-speed USB fixed the disconnects).
- Checked on the device: web terminal (real shell through `netd`), kernel modules and packages, the settings command line, audit entries for all of them.
- **Since 1.0.10:** a DVR is the source (1280×1024@60, relative mouse). A Pi 3B with a desktop is a full-screen screen (`tapkvm-viewer-kiosk` up to 1.0.14, `tapkvm-client-kiosk` from 1.0.15).
- **Not yet on a box:** Home Assistant and real alert destinations. docs/TESTING.md §4 has the table of real devices.

- **A box that moves (D192, D193), in 1.4.0:**
  - The apps find a box with a new address by its certificate, and save the address.
  - The server writes a new address, a new hostname and another board to the audit trail. It connects its services again.
  - The power pins wait for a confirmation on another board.

- **In 1.5.1 (D210–D213), with the next step for each:**
  - Capture cards: connect a USB card and a PCIe card. Select a mode, disconnect the card and connect it again.
  - Board profiles: each one needs a person with the board ([boards/README.md](../boards/README.md)).
  - Pico 2: copy the UF2 file and do *Test the adapter*. The Pico passed with 1.7.1.
  - `zbus`: read its security notices before each release, because cargo-deny does not check a copy. Remove the copy when `accesskit_unix` uses `zbus` 6.9.0 or later (`third_party/README.md`).
  - A USB card that is connected but gives no frames for about 2 minutes: the box changes to the software encoder until the next restart. A correction must tell a fault of the card from a fault of the encoder.
- **In 1.8.0 (D269–D275), with the next step for each:**
  - The Arduino sketch is a file of the server release. If GitHub makes the server release again, add `*.ino` to the files of `release-server` in `ci.yml`.
  - The client on an ARM board with Linux can use the decoder of the board through V4L2. No board ran it yet. Use a board whose driver reads the stream itself, for example a Raspberry Pi 4. Select *Hardware* and open a box. Boards whose driver needs each part of the stream by itself, such as Rockchip with the kernel of kernel.org, decode in software.
  - Direct3D 11 in the client for Windows needs a PC with Windows and a graphics chip. Select *Hardware*, open a box, and read the stream report on the box.
  - On an iPad, the app captures a real mouse (D274). Do the test with an iPad, a mouse and a keyboard: each button, the wheel, Ctrl+Alt+M and Ctrl+Alt+R.
  - Remote access does not start on a kernel that cannot block addresses (D270). A container test shows it. If a board maker's kernel is in this group, name the board in `docs/BOARDS.md`.
  - VA-API of Intel needs a PC with Intel graphics and Linux, for the client and for the server. AMD and NVIDIA passed here.
- **In 1.7.3 (D264–D268), with the next step for each:**
  - Drag with a touchpad in the Android app: do it on a Chromebook with FydeOS.
  - Video hardware of more devices: it works on a tablet with a Spreadtrum chip. Other chips come with the stream reports.
- **In 1.7.2 (D263), with the next step for each:**
  - Kept diagnostics: turn on *Share diagnostics* on a phone, open the box for ten seconds and close it. Then read *Clients & users*, *Devices*, *Diagnostics*.
  - The change to software after about 5 seconds: select *Hardware* on a tablet whose hardware shows no picture.
- **In 1.7.1 (D245–D262), with the next step for each:**
  - The update of a Pico over the serial wires (D248). A Pico in a DVR got four updates, and the DVR takes its movement, clicks and keys (D254). The next step is a Pico 2.
  - The USB device for computers (D246): use it in the setup screen of a PC, and wake a PC that sleeps.
  - The speed of a CH9329 (D247). The next step is a real module.
  - The search for boxes on FydeOS (D250).
  - The setup hotspot (D252): join it with phones of different makers.
  - Sound at the rate of the source (D251). A DVR with 32000 samples a second passed on a C790. A board with its own HDMI input is the next step.
  - The serial pins of a Raspberry Pi 5 (D253).
  - The sound queue (D256): look at the dropouts in the statistics after an hour.
  - *Capture the mouse* (D255): use FydeOS over VNC with the switch off.
- **In 1.7.0 (D224–D244), with the next step for each:**
  - The admin page (`portal/`): open each System page on a real box, with the root helper. The browser tests use a server without it.
  - The package record (D224): update a `.deb` box from its admin page, then run `apt list --installed tapkvm-server`.
  - The Android layout: open the empty list on a phone with large text.
  - The sound on Android (D226) plays on a real phone. Next: call the phone while it plays, and pull out the headphones.
  - The colours of the video hardware (D244): choose *Hardware* on a computer that runs Android apps, and read the decoder in the statistics. "in memory" is the corrected way.
  - The gestures (D229): on a phone, control a source with the absolute and the relative mouse type.
  - The permissions page (D228): open the app the first time on a phone with Android 17.
  - Recording on Android (D227): a recording from a real phone plays from its first picture (D230).
  - Default box, start after boot and kiosk mode (D232): use a real tablet as a kiosk for some days, with one update at night.
  - Real keyboard and mouse (D233), and the green picture (D234): use the app on a computer that runs Android apps. On an iPad, use a keyboard and a trackpad.
  - The app for iPhone and iPad (D231): its tests run in the simulator. There, the app paired with a server, played picture and sound, and made a recording. The next step is a real iPhone: the camera, the search for boxes, Photos, and control of a source. For TestFlight, the account needs the paid developer program of Apple. Register the name `org.tapkvm.ios` only with that account.
  - The Pico and the Pico 2 are first in the wiring guide. The loop test with a Pico, a Raspberry Pi 3B and a C790 passed: keys, mouse, picture and sound. Do the same with a Pico 2, then change the table in docs/TESTING.md §4.
- **In 1.6.1 (D214–D223), with the next step for each:**
  - The restore of a backup, also from another device or with another port (D218). `scripts/test-restore.sh` does it with two real versions in containers.
  - The setup program for Windows (D219). GitHub tests it on Windows. The next step is an update from a published 1.5.1.
  - Wi-Fi only for the setup hotspot, and Bluetooth on or off (D220). The next step is a real box with a network cable.
  - Swap only in memory on Raspberry Pi OS 13, and a low-voltage warning that the owner can turn off (D221). A box gets the swap setting when `setup-pi.sh` runs again.
  - The comparison of the saved database with its checksum each hour (D222). It finds damage, and not a person with root who changes the file and its checksum. The next step is a second copy on a different disk: scheduled backups are off by default.
  - The read test of the disk (D223). It finds places that the disk cannot read, and not a file with incorrect data. The next step is a box with an old SD card.
  - Video above 1080p30 and the second stream. The next step is a real capture card with 1080p60 or 4K, and an RK3588 board.
  - The video hardware in the apps (D215). The next step is a Windows computer and phones from different makers. If the picture is right there, change `HARDWARE_ON_WINDOWS` or `AUTOMATIC_USES_HARDWARE`, and the documents that name the default.
  - The delay from the encoder to the viewer is one picture, because the server hands a picture on when the next one starts. An access unit delimiter can remove this.
  - The release scripts for each kind of release (D214), and one script for a release that the PC and a Mac build (D276). `scripts/release-macos.sh` is for a release without a disk image from GitHub.
- **In 1.5.0 (D200–D209), with the next step for each:**
  - Each delete, reset and restore was examined, and two copies of a server, a window, a box and a disk (D203–D207). The next step is a real copied card in a second box, and a real tunnel after a reset.
  - An update or a step back that stops before its end (D208). The next step is a real power cut on a spare card.
  - The bridge firmware for the Pico and the Pico 2 (D202). The Pico works on a real box (1.7.0). The next step is a real Pico 2.
  - One-way and two-way wiring of an adapter (D201). The next step is the third wire with its two resistors.
  - The gate compares the tests with those of the last release, and each stage has a time limit (D209).
- **In 1.4.0, with the next step for each:**
  - ARMv6 is gone (D194): no server and no client for the Pi Zero, Zero W and Pi 1. A 32-bit Pi 2, 3, 4 or Zero 2 W with an older `.deb` needs one install by hand.
  - `setup-pi.sh --serial-adapter` for a Raspberry Pi 3B+ with an adapter (D195). The next step is the real board: 1080p30 and 720p60, sound, and the adapter.
  - In the desktop client, errors and updates are dialogs. In the client and the Android app, the admin page is in the menu of the box.
  - The tunnel program reaches Cloudflare only (D196).
  - System updates in System → Jobs, with a restart that waits for people (D197). The next step is a real box: a restart after a new kernel, and the check after it.
  - The clients install an update and start again by themselves, also in full screen (D198). The next step is a real Mac and a real Windows computer.
  - The server installs its updates at night, on by default (D199).
- **Two streams on a Raspberry Pi:** the second stream (D217) is off there, because the encoder has no room for a second picture at 1080p30.

## Priorities (in order)
0. **After 1.8.0:**
   - The next step of each part of 1.8.0 and of the versions before it is in the lists above. Each one needs real hardware.
   - The update from 1.4.0 on the devices: a box at night, a desktop client and the phone.
   - The update that installs by itself, on the Pi 3B screen and on the phone. Only a published release can show it. A full-screen client that comes from 1.3.2 can stay off one time, until the next sign-in on that computer (D198).
   - A box that restarts after system updates (D197), and a client that starts again by itself on a real Mac and on Windows (D198).
   - The video restarts with "not-negotiated" (D189). None occurred in the first 14 hours with 1.3.0. Look in the log again after some days.
   - The separate releases (D179, D190) reach the devices. On 2026-12-24 the box found its own server update on the admin page and installed it. On 2026-12-25 the Pi 3B screen and a Windows client had the client release 1.3.2. The server release 1.3.2 has the correction for the tunnel (D191). Install it on a box with the tunnel on, and make sure that the apps connect from the internet. <!-- history -->
1. **Watch the Wi-Fi drops of the Pi.** The Pi often disappears from the LAN for long periods. On 2026-12-11 its log showed that it was *not* frozen (it renewed DHCP and synced NTP the whole time). Thus the cause is possibly the router/access point (ARP, client isolation, band steering) or power through the USB hub. Self-repair (D61) and the SD-card system log are now on. After the next drop, examine `journalctl -b -1`.
2. **Hand checks on the Pi:** the admin page on a phone and a PC.
3. **The DVR as the source:** the HDMI modes that it sends, and the pattern-lock drag. It takes the relative mouse type (D254).
4. **Visual check of the desktop GUI client** on Linux/macOS/Windows (`cargo run -p tapkvm-client`), including the certificate warning screens.
5. **Other boards** on real hardware (Zero 2 W, Pi 4/5, Rockchip, x86 with a USB grabber).
6. **The Android app (D157, D162, D166, docs/ANDROID.md):** part of each release. The dev build with samples is for local tests only (D181). The screens are Kotlin and Jetpack Compose over the Rust engine in `android/src`. `scripts/build-android.sh` and CI (job `android`) build it with Gradle.

   The engine's tests run with the workspace tests. The app's JVM tests run in `--lint`, its screen tests on an emulator (`--ui-tests`). It pairs from the QR code of the box (D158). It keeps its tokens sealed with the Android Keystore. Away from home it uses the tunnel of the box (D159). It installs its updates from GitHub (D171).

   It plays the sound of the box, with a volume and a mute for each box (D226). It saves snapshots and recordings in the gallery of the phone (D227).

   It has the functions of the desktop client under the same names (D229). Next: a test with the camera of a real phone.

## Publication: what is decided

- **The GitHub repository (D138):** `jahkd/TapKVM`, public. `PROJECT_REPO` in `packaging/project.env` names it. Local builds compile it in as the default update source (CI uses its own repository through `TAPKVM_REPO`). The package URL follows it.
- **The package maintainer address (D135)** is in `packaging/project.env`. The maintainer is the project contact. Vulnerability reports go through the private reporting of GitHub (`SECURITY.md`). It is on, with secret scanning and push protection.
- **The application id and release key of the Android app (D157):** `org.tapkvm.android`. Android updates an installed app only under the same id and signing key. The app is published, so both are final. If `TAPKVM_ANDROID_KEYSTORE` is set, the build signs with it. If not, it signs with a local test key.
- **The release signing key:** made 2026-12-12 (`260d2e28c178dc3c`, D118) on this PC at `~/.config/tapkvm/release-key.pk8`. **Make an offline backup.** A person who has it can push updates to every device. CI reads it from the secret `TAPKVM_RELEASE_KEY_B64` (docs/RELEASING.md).
- **Git history:** done on 2026-12-12 (D110). Every commit uses the name TapKVM and the author identity that the owner chose. Private details and tool attribution are gone. A verified zip of the folder was made before the rename, but it is no longer kept. Thus the history from before the rewrite no longer exists.

## Open items (need the owner or hardware)

- **GitHub:** the ruleset of `main` accepts only signed commits and a linear history. It has no rule for the CI checks yet.
- **macOS:** the app is signed ad hoc only, and nothing is notarized (needs an Apple Developer account).
- **Windows:** the `.exe` files are not Authenticode-signed (needs a code-signing certificate).
- **Open hardware checks:**
  - TPM 2.0 sealing and a real hardware clock (D135)
  - boards other than the Pi 3B, and the C790 port of the Pi 5 (`cam0/cam1`)
  - a keyboard and mouse adapter, power control, the serial console
  - the encoders of Intel, Jetson and i.MX
  - a source with HDCP, and a real Home Assistant
  - the client window on Windows and macOS, by hand with a real box.
- **The DVR as the source:** clicks and movement work with a Pico and the relative mouse type. With the absolute type, the DVR takes only the clicks. The next steps are the scale and the pattern-lock drag.
- **Home Assistant:** RTSP and MQTT are tested against local servers, not against a real Home Assistant.
- **A Mac as the HDMI source:** the EDID that looks like a real monitor (D142) waits for a test with a Mac. Until then, "Force this mode" (Settings → Video & audio → HDMI input mode) offers one mode only.

## Known issues / risks
| Area | Note |
|---|---|
| Docker e2e: one lost response | Two times on 2026-12-12, one request (a different one each time) got an empty reply after the server handled it. Three later runs were clean. The e2e helper `c()` now prints the exit code of curl. If the fault occurs again, examine the HTTPS accept path under load |
| Pi Wi-Fi reachability | Long drops seen many times (Priority 1). Power save is off (`iw` and the NetworkManager drop-in). Not a crash: watchdogs do not fire and the Pi continues to talk to the router |
| Earlier freeze with a MacBook source | One time, the Pi stopped answering for 5 minutes, immediately after audio from a new source started. The kernel log was lost (RAM journal). While this issue is open, the system log goes to the SD card |
| Web terminal (D66) | Runs as the chosen Linux account. With an account that has passwordless sudo, it is effectively root. Off by default, needs elevation, audited (not keystrokes) |
| Pi 5 | No hardware H.264 encoder: x264 software encode. |
| 1080p30 on 2-lane CSI | If the capture cannot keep 30 fps, the box goes to 25 fps by itself (D3) |
| I2S audio | The pin mapping in docs/SETUP.md §5 must be checked against the board revision |
| Remote keyboard/mouse (D44) | Used against a MacBook and the DVR. A source can switch its USB port off after this device restarts (seen with the DVR after the 1.0.12/1.0.13 update resets). The page then tells the user to connect the cable again or restart the source (D142). Then the USB port of the Zero is not available for a USB stick or Ethernet adapter |
| HDMI input mode picker (D45) | All EDIDs pass `edid-decode -c`. Used with the DVR (720p and 1600x900 EDIDs, 1280x1024 input) |
| Mac as the HDMI source | A Mac can show a black screen on the HDMI input. The planned fix is an EDID that looks like a real monitor (as dummy plugs do). It waits for a test with a Mac, so that the modes of the DVR are not put at risk (D142) |
| MC-centric capture (D42) | For the Pi 5 and kernels that have the media controller |
| GPU encoders (D48) | Vulkan Video runs only when it is set as the encoder, because its GStreamer element ends with a crash. Core dumps are off (D136) |
| Other boards (D47) | Detection and pipelines have tests for each profile. The table in docs/TESTING.md names the real devices |
| Windows bootstrap | `scripts/bootstrap.ps1` sets up a Windows computer for development. Linux uses `scripts/bootstrap.sh` |
| GOP cache | Limited to 300 frames. Keyframes are forced every 1 s, so late joiners always get a full GOP with the shipped pipelines |
| Client A/V sync | The player follows the time stamps of the stream (G7) |
| HDCP hint (G6) | Heuristic |
| Own certificate (G10) | Clients pin: after a new certificate, every app shows a "certificate changed" warning (D41). A CA-validation mode would remove that step |
| Installs from .deb or .rpm (D89, D224) | They update like all others. After the update, `update_package.rs` gives apt or dnf the package of the same version. `tapkvm-server admin update sync-package` does this by hand |
| Packaging | amd64/armhf debs verified in containers. The arm64 deb is verified under qemu (`scripts/test-arm-packages.sh`). The macOS app in the `.dmg` is signed ad hoc only |
| Recording (G13) | Files have no Cues index (seeking scans clusters) |
| Home Assistant (D43) | RTSP and MQTT verified in Docker e2e. RTSP/MQTT are plain on the LAN |
| Clock correction (D40) | NTP sync on boot and every hour runs on the Pi. The tests in Docker do not set the clock (no CAP_SYS_TIME) |
| Alerts (G8) | Delivery verified to a local webhook only. ntfy/SMTP not sent to real services |
| Agent allowlist | not created (owner decision) |

## Feature gaps (reviewed 2026-12-02, all built, see D39)
**Built with tests:**
- G1 watchdog · G2 clock check · G3 recovery codes · G4 sessions view · G5 client volume/stats · G6 HDCP message
- G7 A/V sync · G8 alerts · G9 scheduled backups · G10 own certificate · G11 packaging · G12 client self-update
- G13 recording · G14 metrics · G15 supply-chain checks · G16 fuzzing · G18 remote syslog

**G17 iOS / Android apps:** the Android app is published (D157, docs/ANDROID.md). The app for iPhone and iPad builds from the source (D231, docs/IOS.md). Next: an account of the paid developer program signs it for TestFlight.

Not gaps, by design: per-client simulcast (one encoder on the Zero W, D7), web clients for viewers (D27), read-only root by default (D16).

## How to verify everything still works
```bash
scripts/bootstrap.sh --yes      # new machine
scripts/check.sh --e2e          # full gate incl. Docker end-to-end
scripts/check.sh --distros --codeql   # every supported distribution in containers, code scanning (before a release)
scripts/check.sh --coverage     # coverage report; CI's gate is in docs/TESTING.md
scripts/release.sh bump server|client X.Y.Z --no-tag   # a release of one part: then the checks, tag, push the tag (docs/RELEASING.md)
scripts/deploy-pi.sh <user>@<host> -- --yes   # update a Pi (add --dev only for test devices)
scripts/pi-smoke.sh <user>@<host>             # health + a real viewer session on the device
```

## Where the knowledge is
- Why: `docs/DECISIONS.md` (D1–D276).
- Who can do what: `docs/ACCESS.md` (generated, checked by a test).
- Use: `docs/USER-GUIDE.md`. Setup: `docs/SETUP.md`. Boards: `docs/HARDWARE.md`.
- What changed: `CHANGELOG-server.md`, `CHANGELOG-client.md`, and `CHANGELOG.md` up to 1.3.0. History per session: `docs/devlog/`.
- The pre-release audit and its options per finding: `docs/EXTERNAL-AUDIT.md` (outcomes in ROADMAP Stage C).
- Agent map: `AGENTS.md`. Everything else: the docs table in README.

## Ownership / access
- Repository: local git at `~/projects/tapkvm`, branch `main`. The remote `origin` is `https://github.com/jahkd/TapKVM`.
- The repo contains no secrets. Each machine generates its test credentials into `~/.cache/tapkvm/dev/`, outside the repository.
