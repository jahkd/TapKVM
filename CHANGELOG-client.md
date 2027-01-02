# Changelog of the clients

All notable changes to the TapKVM clients: the desktop client and the Android app, which have one version. Its releases have the tag `client-v<version>`. The changes up to 1.3.0 are in [CHANGELOG.md](CHANGELOG.md).

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versioning: [SemVer](https://semver.org/).
- Add entries under **[Unreleased]** in the same change that makes them.
- Sections: Added / Changed / Fixed / Security / Removed.
- The reasons are in `docs/DECISIONS.md` (D-numbers).

## [Unreleased]

## [1.8.0] - 2027-01-02

### Added

- **Desktop: the video hardware of many more computers works (D269).** Before, the app needed a driver with Vulkan Video. Now it also uses the decoder of Windows (Direct3D 11), and VA-API on Linux. This covers Intel from the 6th generation and the small N and J chips. It also covers AMD processors with graphics, Radeon RX 400 and later, and GeForce GTX 10 and later. [The list](docs/CLIENT.md) has the details. On Windows, select *Hardware* in *Video decoding*.
- **Desktop on ARM boards with Linux: the video decoder of the board (D269).** The app uses it through V4L2 if no Vulkan Video or VA-API is there. As for each chip, it must decode the test pictures exactly.
- **iPad: the app captures a real mouse with the mouse type *Relative* (D274).** Click the picture. Ctrl+Alt+M frees the mouse.
- Desktop: with `RUST_LOG=info`, the app writes each connection, and why it ended.
- **Desktop: the shared details name the graphics chips of the computer (D269).** They go out only if *Share diagnostics with this box* is on.

### Fixed

- **Desktop: the report of the stream has the time to decode a picture (D269).** It was always 0.
- **The names of the mouse types say when to use each one.** *Relative* works with almost any source. *Absolute* is the best one for a computer. The old name said that *Relative* is for DVRs.

## [1.7.3] - 2027-01-01

### Added

- **Desktop: *Video decoding* is in the *View* menu too (D267).** You can change between *Automatic*, *Hardware* and *Software* while you watch. The menu also shows what is in use now. The phone apps have this in *More*.

### Fixed

- **Android app: the bar in full screen has light icons in the dark theme (D268).** They were black on a dark bar.
- **Desktop: the status bar is easy to read in the light theme (D268).** The dots and the text for an unencrypted link were too pale.

- **Android app: you can drag with a touchpad on FydeOS (D264).** Some touchpads name the button only in the press. Others name it only in the movement. The app then released the button at the first movement, or turned the wheel. Now the button stays down until you release it.
- **Android app: the video hardware of more devices works (D265).** Some decoders refused to start, because the app asked them for a low delay. The app then used software. Now it asks again with fewer settings. A tablet with a Spreadtrum chip reported this fault. If a device has more than one video hardware, each one gets its turn before the software.
- **Android app: the first drag after *Take control* works with the relative mouse type (D264).** The app captured the mouse while the button was down. Now it captures the mouse after the click.

## [1.7.2] - 2027-01-01

### Changed

- **Share diagnostics is a setting of each box (D263).** It was one switch for all boxes. It is off for each box until you turn it on. The old switch does not count, because the box now keeps the last 10 connections of the device for 30 days. Turn the switch off, and the box deletes them. The box needs 1.7.2 too.
- **The app sends the first numbers about the stream after six seconds (D263)**, and then each ten seconds.
- **Phones and tablets: software decoding starts after about 5 seconds if the video hardware shows no picture (D263).** Before, it could take about 7 seconds.

## [1.7.1] - 2027-01-01

### Added

- **More buttons and keys go to the source (D246).** Each app sends the back and forward buttons of a mouse, and F13 to F24. On phones and tablets, the keys of Japanese and Korean keyboards work too. On Android, the media keys do. The box needs 1.7.1, and *The source is: A computer* in its settings.
- **Share device details with the box (D259).** An admin can then see what decodes the video on this device, and why. It is off by default, and its text lists what goes out. With it, the app also sends numbers about the stream each ten seconds, and no picture (D262).
- **Video decoding shows what decodes now, and why (D249).** Before, *Hardware* stayed selected after a fault, and nothing said that software did the work.

### Changed

- **Phones and tablets: the menu of an open box fits on one screen (D257).** *More* now has tiles for the actions, and one line for each setting with its value. All functions and names stay.

### Fixed

- **The sound no longer breaks about once a minute (D256).** This is for all apps. The desktop app also cut the sound for each late packet.
- **Android: the mouse works when you use the device over VNC (D255).** With the relative mouse type, the app captured the mouse, and the button to release control was out of reach. Turn off *Capture the mouse* in *Mouse type*, or press Ctrl+Alt+M.
- **Android: the video hardware works on FydeOS and similar systems (D249).** It showed no picture there, and the app changed to software. Now the app takes the pictures from memory.
- **The list *On this network* finds boxes on FydeOS and similar systems (D250).**

## [1.7.0] - 2026-12-31

This section also has the changes of 1.3.1, 1.3.2, 1.4.0, 1.5.0, 1.5.1 and 1.6.1. The newest are first. Text that names 1.6.0 means 1.6.1.

### Added

- **An app for iPhone and iPad (D231).** It has the screens and the functions of the Android app, for iOS and iPadOS 18 and later. You build it on a Mac with Xcode, because Apple lets only signed apps start: [docs/IOS.md](docs/IOS.md).
- **Android: the app plays the sound of the box.** Each box keeps its own volume and mute. They are in *More → Sound* while its stream is open. In landscape and in full screen, a speaker button mutes the box.
  - A call pauses the sound. It comes back after the call.
  - If another app starts to play, or you pull out the headphones, the app mutes the box.
  - The music of the phone stops only when the box really sends sound.
- **Android: snapshots and recording.** In *More*, *Save snapshot* saves the picture of the box to Pictures/TapKVM. *Start recording* saves picture and sound to Movies/TapKVM. The time of the recording shows over the picture. A recording also ends when you leave the box or the app, and the app keeps it. Full screen has a button for each in its bar.
- **Android: the functions of the desktop client.** *More* has *Type the clipboard*, *Macros*, *Mouse type*, *Power*, *Stream quality*, *Connection details* and *Reconnect*. The app shows the answer of the box.
- **Android: the whole mouse.** While you control the source, a long press is a right click, two fingers turn the wheel, and a double tap is a double click. With the relative mouse type (for DVRs), the picture works as a touchpad. *More → Gestures* shows all of them.
- **Phones and tablets: a default box (D232).** Select *Open at start* in the menu of a box, or *Settings → Default box*. The box opens in full screen when the app starts. The app only shows it until you tap *Take control*.
- **Android: start after boot, and kiosk mode (D232).** Two switches in *Settings → Start*. With *Kiosk mode*, TapKVM is the Home app of a tablet that only shows a box. It connects again by itself and installs updates at night.
- **Phones and tablets: sign in with the 6 digits of a pairing code.** This is the first form now. The sixth digit signs you in. *Use a password* opens the old form.
- **Phones and tablets: a real keyboard and mouse (D233).** Movement, right click, wheel and held keys go to the source. *Esc* does not close the viewer. Ctrl+Alt+C takes control and Ctrl+Alt+R gives it back, as in the desktop client.
- **The same gestures in each app (D239).** A touchscreen of a computer now has the gestures of the phone apps: a tap with two fingers is a right click, and two fingers turn the wheel. With the relative mouse type, a tap and then a touch that moves is a drag. On a touchpad with Android 14 or newer, two fingers turn the wheel.
- **Chromebooks and computers with Android apps, such as FydeOS (D236).** The mouse and the touchpad work as on a computer, also with the relative mouse type. The window keeps its size when you open a box. The app installs on devices without a camera or a touchscreen.
- **Phones and tablets: type first, then *Send* (D235).** The text goes to the source as a whole when you select *Send*. Before, each letter went out while you typed.
- Phones and tablets: *Enter* and *Backspace* keys in the bar with the special keys.
- **Android: a page for the permissions.** At the first start, it shows what the app asks Android for, and why. Later, it is in *Settings → Permissions*. Snapshots and recordings need no permission, and the app cannot see your other photos and videos.
- **The video hardware of your device can decode the picture (D215).** This needs less processor time, and large pictures play better. If the hardware has a fault, the app changes to software and tells you.
- **The setting *Video decoding*: Automatic, Hardware or Software.** *Automatic* uses the hardware on Linux and macOS, and software on Windows and Android. Select *Hardware* there to use the graphics chip. The change works while you watch.
- Windows and Linux need a graphics driver with Vulkan Video for H.264. A Mac with Apple Silicon needs nothing more.
- **Larger and faster pictures:** each app tells the box what it can play. With a box of 1.6.1, that is up to 1080p60, 1440p60 or 4K at 30.
- **Windows: a setup program (D219).** `tapkvm-client-<version>-windows-x64-setup.exe` or `-arm64-setup.exe` installs the app without administrator rights. It takes over an installation of `install.ps1`, and your boxes and settings stay. The app then updates itself as before, and *Settings → Apps* shows the correct version.
- The statistics show the decoder, the size of the picture and the reason if the hardware is not in use.
- **Desktop: an installed update starts by itself (D198).** A full-screen display starts the new version after a notice of 10 seconds. A window that shows a box does this after 10 minutes without use. It never does this while you control or record. The same box opens again in the same window. *Install updates automatically* in Preferences turns this off.
- **Mac: the app updates itself.** The client replaces the whole app from the signed disk image. If it cannot do this, you get the disk image in Downloads, as before.
- **Linux packages: the .deb and .rpm update without a password.** The packages have a small update service. When your client finds a new version, it asks this service. The service gets the release itself, checks its signature and installs only a higher version of the client. Install this version by hand, because older packages do not have the service. To turn it off: `sudo systemctl disable --now tapkvm-client-update.path`.
- If a new version does not start, the old version comes back. The client does not install that version by itself again.
- **Desktop and Android: a notice before the box restarts.** After system updates, the box can need a restart (D197). The apps show the time that is left, and you can continue to work. *Postpone* asks the box to restart later, if your account may do this. This needs a box that sends the notice.
- The desktop client tells the box when it is a full-screen display (`?display=1`). A restart of the box after system updates then does not wait for it.
- The apps save the private addresses that the box tells them, and try them over a VPN, where a search does not work. This needs a box with the server 1.4.0 or newer.

### Changed

- **Android: the app asks for the permission to install its updates (D243).** *Install updates* is on the page of the first start and in *Settings → Permissions*. After you allow it, a waiting update continues by itself.
- **The texts about the pairing code say where it comes from.** The admin page of the box makes the code, and each app only takes it.
- **Desktop: a recording is one video file (`.mkv`) with picture and sound.** VLC and other players open it with a double-click. Before, the picture was a raw `.h264` file that VLC did not play, and the sound was in a second file. Where the source has no sound, the file has silence, so that each player starts at the first picture (D230).
- Android: each box keeps its own picture size. A double tap changes full screen only while you watch.
- Desktop: the names of snapshots and recordings have the local time. Before, they had UTC.
- Windows: the zip has the app without an installation. `install.ps1` is not in it any more. An app that was installed with it updates itself as before.
- This version has the same number as the server, so that one release has all the files. Only the Linux app has a change. The Windows, macOS and Android apps are built again without one.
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

- **Desktop: a click no longer ends control (D237).** With the relative mouse type, the hidden pointer could stand on *Release control*, and a click for the source pressed it. The mouse now belongs to the source only. **Ctrl+Alt+M** frees the pointer for the menus, and control stays.
- **Android: a green picture with the video hardware (D234, D244).** On some devices, such as computers with FydeOS, *Hardware* showed green and magenta colours and reported no error. The app now compares the colours with the stream. If they are wrong, it reads the pictures from the video hardware and draws them itself. If that does not help, it changes to software and says so.
- **Android: buttons keep their text on one line with large text.** On the empty list, *Type address* was broken over two lines beside *Scan code*. Now it goes to the next row. In Settings, *Video decoding* becomes a list when its three buttons have no room.
- Android: *Add box* does not cover the buttons of the empty list. *Type address* does the same there.
- **Desktop: each dialog stays inside a small window, also with large text.** Before, the left side of some dialogs was cut, for example of Preferences. In a narrow window, each field is now under its name.
- Desktop: in a narrow window, the toolbar continues on a second row. Before, its buttons covered each other. The status bar ends a long text with "…" and shows all of it under the mouse.
- Streams of a box with an AMD encoder (VA-API) lost most of their pictures in the desktop app, and some in the Android app.
- Wrong colours for streams with BT.709 or full range, for example 1080p from an NVIDIA encoder. All apps now show the same colours.
- At 60 pictures a second, the picture could stop for about half a second after the start.
- After damaged data, the picture comes back at the next keyframe.
- The x64 apps for Windows and Linux decode faster in software. They were built without the assembly code of OpenH264.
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

- Linux: an update of `zvariant`, which the client uses for screen readers on the same computer (RUSTSEC-2026-0741).
- **Linux: a message from another program cannot stop the screen reader support.** RUSTSEC-2026-0724, D213. Before, one D-Bus message of an unknown kind stopped it until a restart of the app. The server does not have this fault.
- If an address leads to another of your saved boxes, the certificate warning names that box. Through the tunnel, you cannot accept its certificate (D207).
- If a damaged settings file is kept, the client tells you where it is, because it can contain sign-ins.

### Notes on the earlier versions

1.3.2: Version 1.3.1 has a tag, but it was not published: its build on GitHub stopped.
