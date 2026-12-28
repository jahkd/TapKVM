# Changelog of the clients

All notable changes to the TapKVM clients: the desktop client and the Android app, which have one version. Its releases have the tag `client-v<version>`. The changes up to 1.3.0 are in [CHANGELOG.md](CHANGELOG.md).

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versioning: [SemVer](https://semver.org/).
- Add entries under **[Unreleased]** in the same change that makes them.
- Sections: Added / Changed / Fixed / Security / Removed.
- The reasons are in `docs/DECISIONS.md` (D-numbers).

## [Unreleased]

### Added
- **Windows, macOS and Linux: the graphics chip decodes the video.** Windows and Linux need a driver with Vulkan Video for H.264. A Mac needs nothing more. After a fault, the app decodes in software and tells you.
- **Windows, macOS and Linux: the setting *Video decoding*** (Automatic or Software) in the preferences. The change starts about one second later, also while you watch.
- The apps tell the box how large a picture they can play. The statistics show the decoder.
- **Android: the video hardware decodes the picture.** If the hardware has a fault or is too slow, the app changes to software and tells you.
- **Android: the setting *Video decoding*** (Automatic or Software), in Settings and in the More menu of the viewer. It takes effect at once.
- Android: the app tells the box the largest picture that the device can play. The statistics show the decoder, its time for a picture, and the pictures that wait.

### Fixed
- All apps: at 60 pictures a second, the picture could stop for about half a second after the start. The queue before the decoder was too small for the pictures that the box sends at the start.
- Streams of a box with an AMD encoder (VA-API) lost most of their pictures in the desktop app.
- The x64 apps for Windows and Linux decode faster in software. They were built without the assembly code of OpenH264.
- Android: the software decoder showed wrong colours for streams with BT.709, for example 1080p from an NVIDIA encoder.

## [1.5.1] - 2026-12-27

### Changed

- This version has the same number as the server, so that one release has all the files. Only the Linux app has a change. The Windows, macOS and Android apps are built again without one.

### Security

- **Linux: a message from another program cannot stop the screen reader support.** RUSTSEC-2026-0724, D213. Before, one D-Bus message of an unknown kind stopped it until a restart of the app. The server does not have this fault.

## [1.5.0] - 2026-12-26

This section also has the changes of 1.3.1, 1.3.2 and 1.4.0. The newest are first.

### Added

- **Desktop: an installed update starts by itself (D198).** A full-screen display starts the new version after a notice of 10 seconds. A window that shows a box does this after 10 minutes without use. It never does this while you control or record. The same box opens again in the same window. *Install updates automatically* in Preferences turns this off.
- **Mac: the app updates itself.** The client replaces the whole app from the signed disk image. If it cannot do this, you get the disk image in Downloads, as before.
- **Linux packages: the .deb and .rpm update without a password.** The packages have a small update service. When your client finds a new version, it asks this service. The service gets the release itself, checks its signature and installs only a higher version of the client. Install this version by hand, because older packages do not have the service. To turn it off: `sudo systemctl disable --now tapkvm-client-update.path`.
- If a new version does not start, the old version comes back. The client does not install that version by itself again.
- **Desktop and Android: a notice before the box restarts.** After system updates, the box can need a restart (D197). The apps show the time that is left, and you can continue to work. *Postpone* asks the box to restart later, if your account may do this. This needs a box that sends the notice.
- The desktop client tells the box when it is a full-screen display (`?display=1`). A restart of the box after system updates then does not wait for it.
- The apps save the private addresses that the box tells them, and try them over a VPN, where a search does not work. This needs a box with the server 1.4.0 or newer.

### Changed

- Each new installation has its own default device name, for example "office-pc (7f3a)" (D207). Two phones or computers with one name are now two devices, and you can revoke one of them. Devices that are signed in keep their name.
- *Forget* says that the sign-in stays valid on the box until an administrator removes the device.
- After you forget the default box, the next box can become the default.
- **Desktop: errors and updates are dialogs.** A refused sign-in or a box that does not answer opens a dialog. A new version does this too. The app tells about an update one time. After *Later*, a card stays above the list of servers. While you watch a box, no dialog opens by itself: the toolbar has the button *Update…*.
- **The admin page is in the menu of each box.** In the desktop client, use the ⋯ menu of a saved box. For the box on the screen, use the *File* menu. In the Android app, use the ⋮ menu of the box. Before, these options were in the *Help* menu and in the settings of the Android app.
- The bars at the top are lower in the desktop client and in the Android app. The picture gets the room.
- Android: *Diagnostics* and *About* are pages of their own.
- A computer without AES hardware asks the box for ChaCha20 encryption, which needs less processor time there.
- The desktop client and the Android app have their own releases (tags `client-v…`) and their own version number. The number can be different from the number of the box. The apps show their updates in the same place as before (D190).

### Fixed

- **Two windows of the desktop client changed each other's list (D207).** A window does not bring back a box that another window removed. It does not lose a box that another window added.
- **An unknown choice in the settings made all saved boxes go away (D207).** The default now replaces it. This can be a theme, picture size or pointer of a later version. In the Android app, such a choice stopped the start.
- A change that cannot be written, for example with a full disk, stays in the window. The client writes it with the next change.
- *Preferences* and *Server settings* save only what you changed in the dialog.
- *Forget* closes the admin page of the box and stops a sign-in that runs.
- A sign-in or a pairing that ends after you left it is not saved. The app tells the box to end it.
- When you change to another box, an attempt to connect to the previous one ends.
- Full screen at login: if the box is not on the list any more, the client opens the list and says so. Before, it started again and again.
- Two windows install an update one time. A window of the older version does not delete the program that you can go back to.
- Android: the list shows "Its tunnel leads to another box" when the certificate of the box is a different one. Before, it showed "Offline".
- **Linux: the full-screen screen stayed off after an update.** The service stopped the new version when the old one ended. Now the launcher starts the new version. A Mac with full screen at login had the same fault.
- The packages for older systems (`tapkvm-client-compat`) got the main package as their update, which such a system cannot install. They now get their own kind.
- Windows: with full screen at login on, only the first update of a session was installed. The old program still ran, and the client could not delete it.
- A long message over the picture went out of the window. Now it wraps, in the middle of the picture. The desktop client and the Android app both do this.
- In a small window, the texts of the status bar were drawn over each other.
- A connection that the box closed was explained with a long technical text and a link.
- **A box with a new IP address is found again (D192).** Before, the apps kept the old address. The box was then offline, or the app used the internet at home. Now the desktop client and the Android app look for the certificate of the box on the network and save the new address. The name, the sign-in and the settings stay.
- **A box saved by a hostname that no longer exists is found too (D193).** The app then saves its address. A hostname that works stays.
- The unencrypted video (off by default) goes only to an address that you saved or that the box itself gave.
- In the Android app, one box that is off no longer delays the status of the others.
- The list of boxes on the network showed a saved box as a new one after its address changed.

### Security

- If an address leads to another of your saved boxes, the certificate warning names that box. Through the tunnel, you cannot accept its certificate (D207).
- If a damaged settings file is kept, the client tells you where it is, because it can contain sign-ins.

### Notes on the earlier versions

1.3.2: Version 1.3.1 has a tag, but it was not published: its build on GitHub stopped.
