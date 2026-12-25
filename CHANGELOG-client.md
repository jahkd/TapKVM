# Changelog of the clients

All notable changes to the TapKVM clients: the desktop client and the Android app, which have one version. Its releases have the tag `client-v<version>`. The changes up to 1.3.0 are in [CHANGELOG.md](CHANGELOG.md).

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versioning: [SemVer](https://semver.org/).
- Add entries under **[Unreleased]** in the same change that makes them.
- Sections: Added / Changed / Fixed / Security / Removed.
- The reasons are in `docs/DECISIONS.md` (D-numbers).

## [Unreleased]

### Added
- **Desktop: an installed update starts by itself (D198).** A full-screen display starts the new version after a notice of 10 seconds. A window that shows a box does this after 10 minutes without use. It never does this while you control or record. The same box opens again in the same window. *Install updates automatically* in Preferences turns this off.
- **Mac: the app updates itself.** The client replaces the whole app from the signed disk image. If it cannot do this, you get the disk image in Downloads, as before.
- **Linux packages: the .deb and .rpm update without a password.** The packages have a small update service. When your client finds a new version, it asks this service. The service gets the release itself, checks its signature and installs only a higher version of the client. Install this version by hand, because older packages do not have the service. To turn it off: `sudo systemctl disable --now tapkvm-client-update.path`.
- If a new version does not start, the old version comes back. The client does not install that version by itself again.
- **Desktop and Android: a notice before the box restarts.** After system updates, the box can need a restart (D197). The apps show the time that is left, and you can continue to work. *Postpone* asks the box to restart later, if your account may do this. This needs a box that sends the notice.
- The desktop client tells the box when it is a full-screen display (`?display=1`). A restart of the box after system updates then does not wait for it.

### Fixed
- **Linux: the full-screen screen stayed off after an update.** The service stopped the new version when the old one ended. Now the launcher starts the new version. A Mac with full screen at login had the same fault.
- The packages for older systems (`tapkvm-client-compat`) got the main package as their update, which such a system cannot install. They now get their own kind.
- Windows: with full screen at login on, only the first update of a session was installed. The old program still ran, and the client could not delete it.

## [1.4.0] - 2026-12-25

### Added
- The apps save the private addresses that the box tells them, and try them over a VPN, where a search does not work. This needs a box with the server 1.4.0 or newer.

### Changed
- **Desktop: errors and updates are dialogs.** A refused sign-in or a box that does not answer opens a dialog. A new version does this too. The app tells about an update one time. After *Later*, a card stays above the list of servers. While you watch a box, no dialog opens by itself: the toolbar has the button *Update…*.
- **The admin page is in the menu of each box.** In the desktop client, use the ⋯ menu of a saved box. For the box on the screen, use the *File* menu. In the Android app, use the ⋮ menu of the box. Before, these options were in the *Help* menu and in the settings of the Android app.
- The bars at the top are lower in the desktop client and in the Android app. The picture gets the room.
- Android: *Diagnostics* and *About* are pages of their own.
- A computer without AES hardware asks the box for ChaCha20 encryption, which needs less processor time there.

### Fixed
- A long message over the picture went out of the window. Now it wraps, in the middle of the picture. The desktop client and the Android app both do this.
- In a small window, the texts of the status bar were drawn over each other.
- A connection that the box closed was explained with a long technical text and a link.
- **A box with a new IP address is found again (D192).** Before, the apps kept the old address. The box was then offline, or the app used the internet at home. Now the desktop client and the Android app look for the certificate of the box on the network and save the new address. The name, the sign-in and the settings stay.
- **A box saved by a hostname that no longer exists is found too (D193).** The app then saves its address. A hostname that works stays.
- The unencrypted video (off by default) goes only to an address that you saved or that the box itself gave.
- In the Android app, one box that is off no longer delays the status of the others.
- The list of boxes on the network showed a saved box as a new one after its address changed.

## [1.3.2] - 2026-12-23

Version 1.3.1 has a tag, but it was not published: its build on GitHub stopped.

### Changed
- The desktop client and the Android app have their own releases (tags `client-v…`) and their own version number. The number can be different from the number of the box. The apps show their updates in the same place as before (D190).
