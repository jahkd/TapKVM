# Changelog of the server

All notable changes to the TapKVM server: the box, the admin page, the command line and the keyboard-bridge firmware. Its releases have the tag `server-v<version>`. The changes up to 1.3.0 are in [CHANGELOG.md](CHANGELOG.md).

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versioning: [SemVer](https://semver.org/).
- Add entries under **[Unreleased]** in the same change that makes them.
- Sections: Added / Changed / Fixed / Security / Removed.
- The reasons are in `docs/DECISIONS.md` (D-numbers).

## [Unreleased]

### Added
- **Keyboard and mouse bridge for the Raspberry Pi Pico and Pico 2 (D202).** The release has a UF2 file for each board. Hold BOOTSEL, connect the board and copy the file. The wires need no resistors ([WIRING.md](docs/WIRING.md)). It has only passed tests on a computer. The licence texts of its parts are in `tapkvm-hid-bridge-<version>-licenses.txt`.
- **`setup-pi.sh --no-wifi` keeps Wi-Fi off (D200).** Updates keep the choice. `--wifi` turns it on again.
- [WIRING.md](docs/WIRING.md) shows each wire of a Raspberry Pi, a C790 and an Arduino Micro in large drawings. It has the safe wire for the answer of a 5 V Arduino.
- The admin page and `admin kvm status` give the USB port of an Arduino a mark in the list of serial ports. The bridge sketch does not read keys from that port (D201).

### Changed
- An adapter with one-way wiring now shows "ready" and a plain note (D201). Before, "no answer" looked like a fault. A missing port, a failed write and a wrong answer are still errors.
- The dashboard says where the settings of a board come from, and how many of them are not confirmed. Before, it said "untested".

### Fixed
- **The installer turned Wi-Fi on again** when an administrator had turned it off (D200). The Wi-Fi repair and the security check now also accept that choice.
- **A failed service on boxes without a disk to monitor (D200).** `smartd` stops with an error when it finds only an SD card. It now does not start there.
- **A change of the serial port stopped the keys for 30 seconds (D201).** The old port waited for bytes that its device did not read. The serial console had the same wait.
- "The keyboard/mouse writer is busy" goes away when the writer continues.
- "Not available on this hardware" about the board's own USB port no longer shows when an external adapter is selected.

### Security
- The page no longer tells you to connect the TX pin of an adapter directly to the board (D201). A 5 V adapter can damage the pins of the board, which take only 3.3 V.

## [1.4.0] - 2026-12-25

### Security
- **The tunnel reaches only what it needs (D196).** It can use the tunnel servers and resolvers of Cloudflare. On the box, it can use the encrypted socket of TapKVM. The box refuses it each other address. Before, private addresses were refused, but a public address of the box was not. Many boxes have such an address with IPv6. A changed route in the Cloudflare account could then reach SSH on it. Update each box that uses remote access.
- The Cloudflare dashboard can no longer ask the tunnel program for diagnosis data of the box.

### Added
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

### Removed
- **No version for ARMv6 (D194).** The Raspberry Pi Zero, Zero W and Pi 1 are no longer supported. The last version for them is 1.3.2. The packages and the installer refuse these boards, and an installed older version stays. 32-bit systems on a Pi 2, 3, 4 or Zero 2 W stay supported.

### Fixed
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

## [1.3.2] - 2026-12-25

### Security
- **Silent connections no longer block remote access through the tunnel (D191).** Before, 32 connections that sent nothing used all places. A person needed only the hostname to do this. Nothing was readable, and access at home was not affected. Now the box closes a connection that sends no complete request in 30 seconds. One address can have 16 of the 32 places.

## [1.3.1] - 2026-12-24

### Changed
- The server has its own releases (tags `server-v…`) and its own version number. The number can be different from the number of the apps (D190).
- A client build that you put on the box yourself (`clients/<platform>/`) needs a `VERSION` file. Without it, the box does not offer the build. Before, the box used its own version for it.

### Fixed
- The job *Check for package updates* could fail with "tapkvm-netd timed out" on a slow or busy box. The server waited 90 seconds, but the system helper can work for 12 minutes. The Lynis update and new SSH keys had the same fault. The server now waits longer than the helper can work.

### Security
- **The admin page over the internet (D185) opens for administrators only.** In 1.3.0, each account that can use the admin page could open it from away, with its own rights. Now the account needs the right to manage security, and an open page ends when the account loses that right. At home nothing changes.

### Removed
- The download `tapkvm-<version>-raspberry-pi-3b-and-up.tar.gz`. It held the server and the client together. The same files are in the newest server release and the newest client release.
