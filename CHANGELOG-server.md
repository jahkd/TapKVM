# Changelog of the server

All notable changes to the TapKVM server: the box, the admin page, the command line and the keyboard-bridge firmware. Its releases have the tag `server-v<version>`. The changes up to 1.3.0 are in [CHANGELOG.md](CHANGELOG.md).

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versioning: [SemVer](https://semver.org/).
- Add entries under **[Unreleased]** in the same change that makes them.
- Sections: Added / Changed / Fixed / Security / Removed.
- The reasons are in `docs/DECISIONS.md` (D-numbers).

## [Unreleased]

## [1.8.0] - 2027-01-02

### Added

- **The admin page installs the newest Pico firmware from GitHub (D275).** *System → Maintenance → Pico firmware* shows the version on the board, the one of TapKVM and the newest one. It installs a version, or installs the same one again. It works for the Pico, the Pico 2 and their W models. TapKVM checks the signature, the chip and the version before it sends the file. `admin kvm firmware --github` does the same.
- **The list of video encoders shows the name of each graphics chip (D269).** Before, it showed only numbers for a chip without an encoder. A Radeon that can only decode says so, and no longer asks you to install a package.
- **The dashboard shows the state of the other pages (D273).** New cards: security checks, network protection, system health, keyboard and mouse, updates, backup, jobs, alerts, and the last changes. Each account sees only the cards of its permissions.
- **Long lists of the admin page have pages (D272).** Examples are the log, the audit trail, files, accounts, devices, sessions, packages, backups, recordings, alerts and banned addresses. Short lists look as before. Folders and recordings also come from the server one page at a time, and the recordings no longer stop at 200.
- **The texts of the permissions name the newer functions:** the firewall, remote access, the adapter firmware, network shares and stream reports. The rights did not change. [ACCESS.md](docs/ACCESS.md) has a table of the built-in groups. A live event does not move the rows of an older page.
- **The sketch for Arduino boards is a file of the release.** It is `tapkvm-hid-bridge-1.8.0-arduino.ino`, with its version in the first line. Its rules did not change.
- The log names each graphics chip with its driver, and says why a chip does not encode video. It also says why the listener of the unencrypted stream ended.
- [A list of graphics chips](docs/HARDWARE.md) that encode for the server: cards, processors with graphics, mini PCs and thin clients.

### Fixed

- `tapkvm-server admin device reports` prints "time not known" if an app did not measure the decoding. It printed 0.0 ms.
- **If the system refuses the rules of the firewall, TapKVM warns you.** Before, the firewall showed as on, and only a debug line in the log had the reason. The page *Jobs* now shows how the last change of the rules ended.
- The list of system updates stopped at 200 rows and did not say so.
- The admin page said that it knows no video encoder in a graphics chip of another maker, also if its encoder worked.

### Security

- **TapKVM warns you if Cloudflare gives the tunnel a route that is not from TapKVM (D270).** The admin page shows the route, and the bell and the audit trail have it. The device blocks it in any case.
- **On a new device, two protections from the security checks are on from the start (D271).** They are the kernel protections and the block of unused network protocols. `--no-security-tools` leaves them out. An update changes nothing on a device that has TapKVM already.
- **Remote access starts only if the kernel blocks the tunnel from your network (D270).** The block existed before, but a kernel without the function for it (cgroup BPF) ignored it. The tunnel now checks the block before each start. Thus the tunnel cannot reach another device on your network, also if somebody takes over Cloudflare. The systems of Raspberry Pi, Debian, Ubuntu and Fedora have the function. On a kernel without it, remote access stops with this update, and the page says why.

## [1.7.3] - 2027-01-01

### Added

- **The admin page sets how many can watch at the same time (D266).** *Settings → Video → Viewers at the same time* takes 1 to 100. It counts from the next viewer on, without a restart. Until you set it, the config file counts, with 6 as the default. All viewers share the uplink budget, so increase it too.

## [1.7.2] - 2027-01-01

### Added

- **The diagnostics of a device stay after it left (D263).** Select *Diagnostics* in *Clients & users*, *Devices*. It shows the last 10 connections of each device, for 30 days at most. It needs a confirmation, and each look is in the audit trail. The box keeps them only if the person at the device allows it, and deletes them when the person turns that off. Apps of 1.7.1 send their details as before, and the box does not keep those.
- `tapkvm-server admin device reports <id>` shows the same on the command line.

### Changed

- **The first report of a stream comes after six seconds (D263).** Before, a visit of less than ten seconds left no numbers.

## [1.7.1] - 2027-01-01

### Added

- **TapKVM updates a Pico over the serial wires (D248).** The Pico stays in the source, and nobody presses a button. *Settings → Remote control* shows the version on the board. A power cut does no harm, because the old firmware stays until the new one is checked. The first installation of 1.7.1 on a Pico needs the button one more time ([firmware](firmware/README.md)).
- **A setting for a source that is a computer (D246).** *The source is: A computer* gives a Pico a keyboard that a BIOS accepts, and five mouse buttons. It also has F13 to F24, media keys, and Japanese and Korean keys. A key wakes a computer that sleeps.
- **TapKVM changes the speed of a CH9329 (D247)**, and it says why the module refused a command.
- **Pico W and Pico 2 W** use the files of the Pico and the Pico 2.
- **`setup-pi.sh --serial-adapter` sets up a Raspberry Pi 5, 400 and 500 (D253).**
- **The dashboard shows the device of a viewer, if the person there allows it (D259).** *Details* in *Connected viewers* has the app, the system, the decoder in use and the reason. It needs a confirmation, and each look is in the audit trail.
- **The box reads the stream of a viewer (D262).** With the same switch, an app sends numbers about its stream each ten seconds. *Details* says in words what is wrong, and what to do. The box checks each report.
- **A SOC 2 page (D261).** *Security checks → SOC 2* shows the state of each criterion, what needs attention, the audit trail and the files for an auditor.
- **The dashboard shows the sound rate of the source, and silence (D251).** With a C790, *Copy protection* says if the source protects its video with HDCP (D258).

### Changed

- **A safer change of the database at an update (D260).** The database knows its format. TapKVM changes a database of each older version completely or not at all, and keeps a copy for 30 days.
- **The test of the adapter names the fault (D253).** It finds wires that touch each other, a wrong speed and the other kind of adapter. It also finds an adapter that answered before and is silent now. One-way wiring works as before.

### Fixed

- **The tabs *Events* and *Audit trail* have space between them (D261).** The same style was missing in *Lynis* and *Files*.
- **Sound had a wrong pitch and gaps with some sources (D251).** A DVR with 32000 samples a second was recorded as 48000. Now the box records at the rate of the source and converts it.
- **The setup hotspot opens its page on phones that did not show it (D252).** If it does not open, `http://tapkvm.setup` is the address.
- **Clicks of the relative mouse work on a DVR with an old Linux (D254).** With the Pico firmware of 1.7.0, the pointer moved and the clicks did nothing. Copy the new firmware to the Pico.
- **Fast movements of the relative mouse arrive completely (D245).** A Pico lost a part of them. With a CH9329, the pointer no longer comes after the hand.
- **No key stays down when an adapter loses its connection (D246).** With the new firmware, a Pico or Arduino releases all keys after 3 seconds.

### Security

- **A Pico runs only signed firmware (D248).** The HDMI source cannot change its program through USB, and the Pico refuses older firmware.

## [1.7.0] - 2026-12-31

This section also has the changes of 1.3.1, 1.3.2, 1.4.0, 1.5.0, 1.5.1 and 1.6.1. The newest are first. Text that names 1.6.0 means 1.6.1.

### Added

- **`tapkvm-server admin update sync-package`** gives apt or dnf the package of the installed version, also from a folder on a device without internet.
- The licence texts of the parts of the admin page are on the device at `/licenses.txt`.
- **Video above 1080p at 30 (D216):** 1080p60, 1200p60, 1440p60 and 4K at 30, if the source, the encoder and the viewers can do it. A Raspberry Pi keeps its levels. The largest sizes need a higher uplink budget, and the settings page shows how much.
- **A second, lighter stream (D217):** a viewer with a weak device or a slow connection gets 720p at 30, also through the tunnel. The others keep the full picture. *Second stream* in Settings → Video & audio is on Automatic. It then runs only if the encoder has enough reserve, and never on a Raspberry Pi. Apps of 1.5.1 need no update.
- **Each video encoder is tested with a short video.** An encoder that crashes, hangs or fails is skipped. *System → Hardware* shows each encoder and the reason, and *Test again* repeats the tests. A second graphics card can encode the video too.
- **Settings → Video & audio → Video encoder:** Automatic, Software only, or one of the encoders that work. The server does not restart.
- **Wi-Fi and Bluetooth can be turned off (D220):** Settings → Network → Wi-Fi and Bluetooth. Wi-Fi is on, off, or *Only for the setup hotspot*. The last one is for a box with a network cable. The radio then goes on only for the hotspot, after 2 minutes without a network. `setup-pi.sh --wifi-hotspot-only` and `tapkvm-server admin radio` do the same.
- Settings → Video & audio → Largest video limits the picture for all viewers.
- Live preview: *Video decoding*, Automatic or Software, for a browser that shows a broken picture.
- The list of connected viewers shows what each viewer can play, which stream it gets, and why.
- **Disk check for each distribution:** System → Health now shows errors of ext4, btrfs, XFS, F2FS and
  FAT. The new job *Read test of the system disk* reads the whole disk once a month, slowly, and
  finds places that cannot be read.
- For developers: `scripts/test-soak.sh` and `scripts/test-streams.sh`, and release scripts for each kind of release (D214).
- **More boards (D210).** 74 boards have a profile now. The new ones are from Orange Pi, Radxa, NanoPi, ODROID, Khadas, Libre Computer, NVIDIA, Pine64 and others. Only boards with current support from Armbian or the brand are in the list. The list is in `docs/BOARDS.md`.
- **Capture card mode (D212).** *Settings → Video & audio* shows the sizes and frame rates of a connected USB or PCIe capture card. Select one, or keep *Automatic*. The command line has the same setting: `video.card_mode`.
- **The right keyboard adapter.** For a board that cannot be a USB keyboard itself, the admin page and `admin kvm status` say which adapter fits. For 3.3 V pins this is a Raspberry Pi Pico or Pico 2, and for 5 V pins an Arduino Micro. With a logic level converter, you can use each of them. The wiring guide has a drawing for the converter.
- **Keyboard and mouse bridge for the Raspberry Pi Pico and Pico 2 (D202).** The release has a UF2 file for each board. Hold BOOTSEL, connect the board and copy the file. The wires need no resistors ([WIRING.md](docs/WIRING.md)). It has only passed tests on a computer. The licence texts of its parts are in `tapkvm-hid-bridge-<version>-licenses.txt`.
- **`setup-pi.sh --no-wifi` keeps Wi-Fi off (D200).** Updates keep the choice. `--wifi` turns it on again.
- [WIRING.md](docs/WIRING.md) shows each wire of a Raspberry Pi, a C790 and an Arduino Micro in large drawings. It has the safe wire for the answer of a 5 V Arduino.
- The admin page and `admin kvm status` give the USB port of an Arduino a mark in the list of serial ports. The bridge sketch does not read keys from that port (D201).
- **A warning when the data of a box starts in another box (D205).** This occurs with a copied card or disk. Nothing is locked. On a PC, the root helper gives a digest of the serial number. TapKVM does not send or store the number.
- The remote access card tells you when remote access is off, but the box still has a tunnel token. *Turn remote access off* deletes it (D206).
- An alert comes when the tunnel has no connection for some minutes (D206).
- A step back to the previous version gives an alert (D208).
- `tapkvm-server remote-access` prints if remote access is on (D206).
- `setup-pi.sh --reset` writes the reset to the audit trail and keeps a copy of the trail in `/root`. If it cannot do this, it shows a warning (D203).
- **One download with the server and the clients (D199).** When both have the same version, the release `v<version>` holds the files of both. GitHub marks it "Latest". The separate releases stay.
- The Security checks page shows whether TapKVM installs its own updates.
- **System updates (D197).** The root helper can install all updates of the system as a separate job. It uses apt, dnf or pacman. The job has low priority, and nothing stops it in the middle of an installation. It keeps your config files and stays on the same release of the distribution. The packages of TapKVM stay out of it, because only a signed update changes them. If the power fails, the next run repairs the packages.
- **All other system updates** in System → Jobs (D197). The job is off by default. It installs once a month in a window that you choose: the first Sunday, 03:00 to 05:00, at first. It waits during a recording or a backup, and when space, voltage or the clock are not right.
- **Restart after system updates** (D197): ask (the default), by itself in the window, or never. It never comes by itself while someone controls, records or watches. All apps get a notice 5 minutes before, and people with the right to take control can postpone it. After the start, TapKVM checks that everything works.
- System → Jobs has a card for these updates: day, times, restart choice, *Run now*, the changed packages with both versions, and the log (D197). A waiting restart has *Restart now* and *Later*. The countdown is on every page of the admin page.
- `tapkvm-server admin updates` does the same from a shell: `status`, `schedule`, `run`, `log`, `restart` and `postpone` (D197).
- System → Jobs shows the automatic security updates of the system: on or off, what they install, the last and the next run (D197).
- **The installer sets up the serial pins for a keyboard and mouse adapter (D195).** The option is `setup-pi.sh --serial-adapter`. It is for the Raspberry Pi Zero 2 W, 3 and 4. The adapter is an Arduino Micro, a Pico or a CH9329. The serial console and Bluetooth go off. Updates keep the setting.
- **The box notices a new IP address (D192).** The bell and the audit trail show it, and the signed-in apps get the address. Home Assistant, audit forwarding and syslog connect again at once. An outgoing alert is optional: Settings → Integrations → *New network address*.
- **The box notices that its card runs in another board (D193).** An alert says what to check. The power buttons stay off until an administrator confirms their pins (Settings → Remote control → Power, or `admin power confirm-pins`).
- **A new hostname works without a restart (D193).** The links, the network search and Home Assistant get the new name. The certificate stays, so the apps show no warning.

### Changed

- **The Pico and the Pico 2 show the source the same USB device as the Arduino (D241).** The keyboard and both mice are on one interface. Before, each had its own, and a DVR could ignore the movement of the absolute mouse. To get this, copy the new UF2 file to the Pico ([firmware](firmware/README.md)). The server works with the old and the new firmware.
- **The relative mouse type is the default (D240).** Almost every source takes it, and many DVRs take only the clicks of an absolute mouse. A box on which nobody selected a type changes with this update. For a computer, you can select *Absolute* in **Settings → Remote control**. A type that you selected stays.
- **The admin page is built with Vue (D225).** It has all functions of the old page, and the same look. Each page and each card has its own address, for example `/system/jobs#updates`. The address follows when you scroll. Old addresses still work. Pages load only when you open them, and the files stay in the browser until an update. Pages and dialogs have short animations, and none if your system asks for less motion.
- **Tests in a real browser** open each page at three screen sizes. They also check the live preview, the terminal and the Wi-Fi setup page.
- **The [wiring guide](docs/WIRING.md) starts with the Raspberry Pi Pico and Pico 2.** Seven wires go directly to the header of the Raspberry Pi, without an extension board. The Arduino Micro has its own section at the end.
- **No warning before an update of a .deb or .rpm install.** The update buttons work without a question. Such installs also update by themselves at night. To keep a version, use `apt-mark hold tapkvm-server`, or turn off the automatic updates in System → Maintenance. The Update card has a new line, *Package record*.
- **A capture card on *Automatic*** uses a larger or faster mode when the encoder, *Largest video* and the uplink budget permit it. If the card gives no picture in this mode, it goes back to its usual mode. To keep 1080p at 30, select it in *Capture card mode*.
- If the encoder in use stops, the server uses other hardware first, and the processor last.
- If the encoder is too slow for a large picture, TapKVM goes back to 1080p at 30 and shows the reason on the dashboard.
- On a PC, the video stream names its colours, the same for each encoder.
- While nobody watches for a minute, the box makes 1080p at 30 at most. The best quality comes back with the first viewer that can play it, or with a recording.
- Above 1080p at 30, viewers that come and go do not start the video again and again. Each time that a viewer ends the best quality soon after its return, the next return comes later, after at most 10 minutes. The dashboard shows the reason and the time.
- `tapkvm-server pipeline` prints the command that the server runs now, with the settings of the admin page.
- **No capture card at the start:** TapKVM waits for the card, and the dashboard shows this. Before, it sent the test pattern until a restart.
- *HDMI input mode* shows only for boards that use it. A capture card has *Capture card mode* in its place.
- An adapter with one-way wiring now shows "ready" and a plain note (D201). Before, "no answer" looked like a fault. A missing port, a failed write and a wrong answer are still errors.
- The dashboard says where the settings of a board come from, and how many of them are not confirmed. Before, it said "untested".
- **A factory reset also deletes the TLS certificate and its key (D203).** A box after a reset is a new box for the apps. Each app and browser shows its warning one time.
- `POST /api/backup/run` needs the permission `system.manage` and an unlock, as the other backups do (D204). Change a script that used it with `settings.manage` only.
- A video mode above the limit of the board is accepted for that board only. In another board, TapKVM asks again (D204).
- A version that you went back from does not install itself again at night (D208). *Download and install* can still install it.
- The deletion of old audit entries runs at most once a day, and leaves an entry of its own (D203).
- The page and the guides say that each box needs its own tunnel and its own token.
- On the command line, the update window must be 30 minutes or longer. A change of the automatic storage also moves the system log.
- `admin login-code` without a name asks for the account when the first administrator cannot use the admin page.
- **Updates install by themselves at night (D199).** *install by itself* on the Update card is now on by default. **This also turns it on for each box where nobody saved that choice.** A box where it was turned off stays off.
  - The box installs a newer signed release between 03:00 and 05:00 local time. It does so only while nobody controls, records or watches, and while no other work runs.
  - If the box is in use each night, a warning tells you after two days.
  - An install from a `.deb` or `.rpm` only says that a version is there.
  - To turn it off, use System → Maintenance → Update TapKVM, or `sudo tapkvm-server admin config set update.github_auto 0`.
- *Run now* on the job *Look for updates on GitHub* no longer installs at once. The version waits for the night. *Download and install* on the Update card installs at once.
- Only one job uses the package manager at a time. System updates, updates of TapKVM, fixes and the package check do not run together (D197).
- The automatic restart after a Wi-Fi failure waits while packages or TapKVM are updated. *Reboot device* asks first during the system updates (`reboot.updates`).
- **Install the 32-bit `.deb` of 1.4.0 by hand (D194).** This is for a Pi 2, 3, 4 or Zero 2 W with a 32-bit system. There, an older version from the `.deb` does not find 1.4.0 by itself. One time, install `tapkvm-server_1.4.0_armhf.deb` with apt. After that, updates work as before. 64-bit systems are not affected.
- The installer writes the USB setting of the Raspberry Pi Zero and 4 for that model only. On another model, the same line can turn off the Ethernet port. A card gets this when the installer runs again in the old board, before the card moves. In another board, the installer reports the old line (D193).
- The server has its own releases (tags `server-v…`) and its own version number. The number can be different from the number of the apps (D190).
- A client build that you put on the box yourself (`clients/<platform>/`) needs a `VERSION` file. Without it, the box does not offer the build. Before, the box used its own version for it.

### Fixed

- **The admin page in the apps gave an error for its manifest.** The browser asked for the file without the cookie of the page, and the app refused it (403). The page itself worked.
- **A box without Wi-Fi does not restart by itself (D242).** The Wi-Fi repair restarted a device up to three times a day when it found no Wi-Fi chip, also when the network cable worked. Now it repairs only a chip that worked before, and it restarts the device only if no other network works.
- **A network cable that NetworkManager does not manage counts as a network.** Before, the setup hotspot could start although the cable worked.
- **The health check does not warn about a file system that is read-only on purpose**, for example a read-only volume of Docker. It also finds a file system that a newer Linux kernel stopped after an error (`emergency_ro`).
- **Settings → Remote control opens without a question for your password.** It reads the GPIO lines after you confirm.
- **Files says how to continue** after you close the question for the code or password. Before, it stayed on "Loading…".
- **A tap in the phone apps is a click of 40 ms on the source (D238).** Before, the button was down for about 1 ms, and a DVR could miss it.
- **Recordings play from the first picture when the sound starts later (D230).** The sound track now has silence where the source has no sound. Before, some players, as the one of Android, went to the first sound at once.
- **System → Jobs → *Run now* starts the job again.** The button in the table of jobs showed "Cannot access 'r' before initialization" and started nothing. Scheduled runs and the *Run now…* button of the system updates card were not affected.
- **apt and dnf know the version that runs after each update.** Before, an update from the admin page left them with the old version. Now TapKVM installs the signed package of the new version right after the update, without a second restart. Going back to the previous version does this too. A device that is already behind follows at the next daily look for updates. On Fedora and the RHEL family this also works without the internet.
- **An upgrade with apt or dnf has effect again** after an earlier update from the admin page. The older program stayed in use before.
- **System → Jobs says that the clock is right** when it is. The page always said that the clock was not trusted.
- **Settings → Network gives the real reason when Bluetooth is not available.** Before, it said "No Bluetooth on this device, or a serial adapter uses its port", also when the device has Bluetooth. `admin radio` gives the reason too.
- **Damaged files at the start (for example, a failing SD card):**
  - The bell and the alert channels now say when TapKVM used the older save of the database, or
    started with an empty one. The audit trail has it too. Before, only the log had it.
  - A damaged certificate no longer stops the server. The earlier self-signed certificate comes
    back, or TapKVM makes a new one, and each app asks once to accept it.
  - A `config.toml` that has only zeros no longer stops the server. The defaults apply.
  - A broken audit trail is now also an alert.
  - Each hour, TapKVM compares both saves of the database on the disk with their checksums. If one
    changed, it writes the save again and tells you.
  - The check after each save now reads the disk, and not the memory of Linux.
- **Restore of a backup with another HTTPS port:** the service ran on the port of the backup.
  But the root helper waited on the old one, and put everything back. A server that listens on one
  address only had the same fault. The check now names the new port, and TapKVM opens it in
  firewalld or ufw.
- **Restore on other hardware:** the board setting and the choices of the installer (USB, serial
  adapter, Wi-Fi) came from the backup. They now stay as they are on this device.
- A backup with a damaged certificate or configuration file can be restored. This device keeps its
  own file, and the check says so.
- The check before a restore says if the certificate changes, because the apps then ask you to accept it.
- After a restore from another device, the earlier backups of this device still open without a
  passphrase.
- A viewer with a slow connection no longer keeps the picture of the others small. Before, a short visit of Home Assistant or of a second PC could leave everybody at 720p at 30.
- A viewer that is too slow only for the best level gets 1080p at 30, and not the light stream.
- Two streams that need exactly 90 % of the uplink budget fit.
- After another source or another *Largest video*, the video starts one time with the correct level, and not two times.
- **Remote access without internet:** the tunnel program tried again each 12 seconds and wrote about 70 log lines each time. The wait now grows to 2 minutes. This needs systemd 254 or later (Debian 13, Ubuntu 24.04).
- **Swap on Raspberry Pi OS 13 stays off the SD card.** The system also wrote its swap in memory to a file on the card. The installer turns this file off. Your own choice in `/etc/rpi` stays.
- `avoid_warnings=2` in `config.txt` also turns off the low-voltage warning of TapKVM, for a Raspberry Pi with a faulty sensor. Before, TapKVM still sent alerts and refused the system updates.
- *Start now* for the setup hotspot also works if Wi-Fi is off. The radio goes off again after it.
- The installer no longer promises a setup hotspot when Wi-Fi is off (`--no-wifi`).
- The installer no longer lists security tools as scheduled when they are already installed.
- On a new installation, udev knows the group for the USB keyboard and mouse device without a restart.
- Apps of 1.5.1 lost most pictures of a box with an AMD encoder (VA-API). The stream now has the Constrained Baseline profile if the driver offers it.
- The variable `LIBVA_DRIVER_NAME` no longer hides an AMD or Intel encoder.
- HD video of the AMD, Intel and OpenH264 encoders had wrong colours if the source used BT.709.
- The live preview showed a broken picture after it left out a frame. It now waits for the next keyframe.
- The hint about a black picture did not appear for large pictures, and could appear for a console with only a login prompt.
- **Capture cards get only a mode that they have (D211).** Before, a card without the configured size or frame rate gave no picture.
- **After you disconnect a capture card, the hardware encoder stays.** Before, TapKVM used the software encoder until the next restart.
- **A capture card that comes back under another name is found.** Only the same card or a known capture card takes its place.
- PCIe capture cards are found, and their sound comes from the same card, not from the microphone of the PC.
- Capture cards with rates such as 59.94 or 7.5 frames a second give a picture.
- A JPEG capture card needs less processor time when the stream has fewer frames than the card. TapKVM drops the unwanted frames before it decodes them.
- The command line does not show *Wi-Fi interface "auto" not found* with each command. "auto" is a search and no fault.
- With `--no-wifi`, the installer does not warn about a blocked Wi-Fi radio or a missing Wi-Fi country.
- **The installer turned Wi-Fi on again** when an administrator had turned it off (D200). The Wi-Fi repair and the security check now also accept that choice.
- **A failed service on boxes without a disk to monitor (D200).** `smartd` stops with an error when it finds only an SD card. It now does not start there.
- **A change of the serial port stopped the keys for 30 seconds (D201).** The old port waited for bytes that its device did not read. The serial console had the same wait.
- "The keyboard/mouse writer is busy" goes away when the writer continues.
- "Not available on this hardware" about the board's own USB port no longer shows when an external adapter is selected.
- **A second server on one computer disturbed the first one (D205).** The second one now stops first. It does not take the sockets or change the firewall. A second root helper stops too.
- **An update gave the first administrator account its rights back (D203).** The installer now changes no account while somebody can manage users.
- **After a reset, the tunnel connected again with the token of the last owner (D206).** Each reset now stops the tunnel and deletes the token. `uninstall.sh --purge` and `apt purge` do this too. A removal that keeps the data names the token.
- **An update that lost its power showed "installing" and blocked the next one (D208).** The page now says that it stopped. It also names the installed version. The services start again.
- **A damaged copy of the database could replace a good one in a step back (D208).** TapKVM now checks the copy first. It also checks the previous version before it changes anything. The result says so when the database could not go back.
- After more than one step back, each version gets its database as it was when TapKVM left it.
- A restore says what really occurred: accounts that stayed, came back or are gone, ended sessions and each failure (D203).
- A token for metrics from a backup does not work again after a restore.
- A backup of another box no longer deletes older audit entries of this box.
- A new account no longer gets the notices and tasks of a deleted account with the same name.
- **Stop using a USB drive** keeps a drive that is still in use, and says so. A network share that does not unmount stays set up for the next start.
- A deleted Linux account also goes from the list of the web terminal, with its sudo rule. If its home folder stays, the page says so.
- The virtual drive cannot lose the image that it uses. The file manager does not delete, rename or replace that image.
- When the Home Assistant card goes off or moves to another broker, nothing of the box stays on the old broker.
- *Forget* deletes all saved profiles of a Wi-Fi network.
- An old backup that cannot be deleted shows in the job, the log and the audit trail.
- The page shows the real state of the tunnel. Before, a lost connection could show as connected.
- Remote access shows as off only when cloudflared stopped and the token is deleted. If the first download fails, no token stays.
- A second request to turn on remote access with other values is refused with a message. Before, nothing told you that it was dropped.
- If port 80 is in use at the start, TapKVM tries again each 30 seconds. Before, the setup page stayed off until a restart.
- The removal of a `.deb` or `.rpm` turns off the tunnel service, so it does not fail after each start. A new install turns it on again only if remote access was on.
- An old result of the disk check no longer counts as good. The page shows the correct default level for alerts.
- System → Restarts asked for a restart on a Raspberry Pi when a newer kernel for another board type was installed. TapKVM now compares only kernels of the type that runs (D197).
- An update with the `.deb` or `.rpm` did not bring the new rules of the tunnel service.
- After an update from GitHub, the Update card still showed *Download and install* for the version that runs. It now shows *Reinstall* without a new check.
- After a change of the time zone of the system, the scheduled restarts used the old zone until TapKVM restarted. The new zone now counts at once.
- While a job ran, System → Jobs closed an open list and the history every few seconds. An open page also never signed out in that time.
- If the Update card could not load, *Save* deleted the GitHub repository that was set. The fields are now locked until the card has its data.
- If an action asks about two risks, the page now asks both questions. Before, the second one ended as an error.
- The repair of the capture drivers did not find the camera receiver of a Raspberry Pi. The kernel gave its driver another name (`bcm2835_unicam_legacy`). The System page could also unload that driver.
- On a board without a USB device port, the installer said that remote keyboard and mouse is not possible. It now names the adapter and the pins. The device check warns if the USB cable of an Arduino is in the TapKVM device and not in the source.
- The rows of the power pins have their labels in the correct column on a wide screen. A power LED that cannot be read is no longer shown as not wired.
- Audit entries sent on a connection that was already dead were lost at the collector. The box now sends them again. The collector can get an entry two times, with the same number and hash. Entries that did not arrive also go to a new collector.
- A client on a slow link that did not sign in within 10 seconds got the answer that its device was refused. The box now closes the connection, and the client tries again.
- The job *Check for package updates* could fail with "tapkvm-netd timed out" on a slow or busy box. The server waited 90 seconds, but the system helper can work for 12 minutes. The Lynis update and new SSH keys had the same fault. The server now waits longer than the helper can work.

### Security

- **An update from the admin page renews the service of the tunnel for remote access.** Before, only a `.deb` or `.rpm` update did. A box that got remote access before 1.4.0 did not get the rule that limits the tunnel to Cloudflare's addresses.
- **TapKVM does not select a webcam by itself (D211).** Before, a webcam was used when no capture card was there, and viewers saw the room. TapKVM recognizes a webcam by its name and its maker. A webcam without such a name can still be selected when no card is connected at the start. The sound comes only from the device that gives the picture. If your capture card has the name of a camera, set `[video] device` to its name in `/dev/v4l/by-id/`. The dashboard shows a message in this case.
- The page no longer tells you to connect the TX pin of an adapter directly to the board (D201). A 5 V adapter can damage the pins of the board, which take only 3.3 V.
- **SSH password login goes off only when a key lets somebody in (D204).** Before, the key of root always counted. This was wrong when root was not permitted to sign in. TapKVM asks sshd which values apply. It takes the change back if nobody could sign in.
- **The last SSH key stays while password login is off (D204).** The account that has it stays too.
- The addresses of alerts, the audit copy and the clock show only scheme, host and port in the audit trail and the log (D204). Older entries stay as they are. If one shows an alert address with a key in it, make a new key at that service.
- An address for the audit copy with a user name or a password in it is refused.
- Refused attempts to change accounts, groups, devices, sessions, pairing codes and viewers are in the audit trail. So are refused deletes of recordings, images, shares and drives.
- Each scheduled backup leaves one audit entry, with the names of the old backups that it deleted.
- After a restore with "Keep this device's accounts", an account does not see the tasks of a person with the same name in the backup.
- **The tunnel reaches only what it needs (D196).** It can use the tunnel servers and resolvers of Cloudflare. On the box, it can use the encrypted socket of TapKVM. The box refuses it each other address. Before, private addresses were refused, but a public address of the box was not. Many boxes have such an address with IPv6. A changed route in the Cloudflare account could then reach SSH on it. Update each box that uses remote access.
- The Cloudflare dashboard can no longer ask the tunnel program for diagnosis data of the box.
- **Silent connections no longer block remote access through the tunnel (D191).** Before, 32 connections that sent nothing used all places. A person needed only the hostname to do this. Nothing was readable, and access at home was not affected. Now the box closes a connection that sends no complete request in 30 seconds. One address can have 16 of the 32 places.
- **The admin page over the internet (D185) opens for administrators only.** In 1.3.0, each account that can use the admin page could open it from away, with its own rights. Now the account needs the right to manage security, and an open page ends when the account loses that right. At home nothing changes.

### Removed

- **No version for ARMv6 (D194).** The Raspberry Pi Zero, Zero W and Pi 1 are no longer supported. The last version for them is 1.3.2. The packages and the installer refuse these boards, and an installed older version stays. 32-bit systems on a Pi 2, 3, 4 or Zero 2 W stay supported.
- The download `tapkvm-<version>-raspberry-pi-3b-and-up.tar.gz`. It held the server and the client together. The same files are in the newest server release and the newest client release.
