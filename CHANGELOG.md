# Changelog

All notable changes to TapKVM. Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versioning: [SemVer](https://semver.org/).
- Add entries under **[Unreleased]** in the same change that makes them.
- Sections: Added / Changed / Fixed / Security / Removed.
- Design rationale lives in `docs/DECISIONS.md` (D-numbers). Session detail lives in `docs/devlog/`.

## [Unreleased]

## [1.3.0] - 2026-12-23

1.3.0 is the last release that has the server and the clients together. After it, each has its own releases and version numbers.

### Added

- **Each program finds its own updates (D179).** The server, the desktop client and the Android app look for the newest release of their own kind. They also find the joint releases up to 1.3.0. A box offers its desktop clients the newest client release, not the one with its own version number.
- **The admin page over the internet (D185).** An administrator can open the full admin page away from home, from a signed-in TapKVM app. On Android it opens in the app. On Windows, macOS and Linux it opens in the browser through a link that works one time. It goes through the encrypted connection of the app, so Cloudflare cannot read it. It is off by default: turn it on in the app, or in Settings → Network → *Remote access*. The box asks for the authenticator code or the password.
- **Security checks: remote access (D187).** The check fails while the admin page opens over the internet for an account without an authenticator. *Fix* turns the switch off.
- **A switch on the box itself for the admin page over the internet (D188).** `sudo tapkvm-server admin tunnel page-off` closes the page and locks it. The apps and the admin page cannot turn it on again until root runs `sudo tapkvm-server admin tunnel page-on`. The stream and the apps continue to work.
- **A one-time sign-in link in each build (D188).** `sudo tapkvm-server admin login-code USER` was in development builds only.
- **Lynis: a finding shows the check that corrects it (D189).** *Fix* for the kernel settings also sets three more values that Lynis asks for.
- **The apps open the admin page at home with one tap (D185)**, with no sign-in and no certificate warning.

### Changed

- **Desktop client: a modern look (D182).** It has cards, a clear main button on each screen, and more room in the dialogs. The colours are those of the Android app and the admin page, in light and dark.
- **Admin page: made for phones and tablets (D180).** Each card arranges its content by its own width. Buttons are larger and in line, tables with many buttons become lists where they do not fit, and a label stays with its field. The bell is at the far right. On a computer the pages stay as they were.
- **Android: tablets and phones held wide (D183).** The list shows two or more boxes in a row on a tablet. On a phone held wide, the title is small and the first boxes are in view.
- **Android: the picture fills the screen by default (D183)**, as in the other clients. *More → Picture size* changes it.
- **A short message when USB is not connected.** All clients show "USB not connected to the source". What to do is on the admin page (Settings → Remote control) and in `admin kvm status`.
- **GitHub builds a release once (D184).** A push to `main` starts only the code scan.
- **GitHub builds the production version only (D181).** The Android dev build is no longer in a release. An installed dev app gets no more updates: use the TapKVM app.
- **Each command that changes the box is for root only (D188).** Commands that only read are as before. A refused command is in the audit trail, and an entry of a command names the person who used `sudo`.
- **The Lynis package of the system does not scan each night (D189)** when the box has the official copy. It used an older version, took some minutes on a small board, and replaced the report.

### Removed

- **Remote Desktop (RDP) and VNC (D186).** The two servers, their settings and their permissions are gone. Use the TapKVM apps or the browser. After the update, the box removes the stored settings and permissions, and it closes the two ports in its firewall. The group *Remote desktop user* is now *App operator*, with the same rights in the apps. `admin config import` leaves the old settings in a file out.

### Fixed

- **Boxes on this network: a saved box is not listed again (D183).** All clients compare the certificate that the box announces. Before, a box saved by its name, or one with two addresses, was in the list as a new one. A box whose saved address is no longer its own stays in the list, so that you can add it again.
- **Android: the scanner opens the camera once.** Before, it opened it twice at the same time, and sometimes the camera did not start. It now also tries again for some seconds, has *Try again*, and removes the message about the permission when you allow the camera.
- **Desktop client: the symbols are the same on each system.** On Windows, some were wrong or empty, such as the arrow on *Servers*.
- **Admin page: the GitHub update buttons are off while the box downloads.**
- **Admin page: the same error shows once**, not one time for each part of the page.
- **Restore: accounts that you keep also keep their own permission groups (D188).** Before, a custom group was found by its number. If the backup had another group with that number, the account got the rights of that group.
- **Restore: authenticators of the accounts that you keep continue to work.** Before, a backup of another box also replaced the key that opens their secrets.
- **SSH: *Root login: no* is refused if no other account can become root (D189).** Before, this could lock you out of the box.
- **Commands on a stopped server: saved files stay with the service account.** Before, they belonged to root, and sometimes the server could not read them.
- **Restore: a backup cannot open the admin page to the internet (D188).** It stays closed unless it was open before the restore.
- **Video: a new picture mode at the start is not a failure (D189).** The box waits until the source keeps one mode. A change after that starts the video again immediately.
- **Security checks: safer fixes (D189).** *Fix* for sudo without a password keeps the rule and adds the password. *Fix* for the root sign-in changes nothing if there is no other way in. A failed Lynis scan shows its reason.
- **Lynis: no restart warning for the kernel of another board (D189).**
- **SOC 2 evidence: all audit events are in the list (D188).** About 35 were missing, for example file changes, SSH keys and Wi-Fi.

## [1.2.0] - 2026-12-22

1.2.0 replaces 1.1.7. The v1.1.7 tag was made, but no release was published.

### Added

- **Updates install by themselves on the desktop (D170).** The desktop client checks GitHub for updates at start, after connecting and every 24 hours. It installs them by itself (Preferences → Updates → *Install updates automatically*, on by default). Help → *Check for a newer version* installs the update and starts the new version. A new version starts only when no stream is open, or when you select *Restart now*. A .deb, .rpm or Mac copy gets the checked file in Downloads and the one step left.
- **Updates install by themselves on Android (D171).** The app checks GitHub once a day and downloads the APK. It checks the APK against the signed checksum list of the release, then gives it to Android's installer. Settings → *Updates* has *Check for updates* and *Install updates automatically* (on by default). The first time, Android asks you to allow installs from TapKVM and to confirm. After the install, a notification opens the new version. While a box or a form is open, the install waits. With automatic installs off, the app only tells you about a new version.
- **Add a box over the internet (D176).** While remote access is on, the box's pairing code also names its tunnel. On Android, scan the code. On the desktop, paste the pairing link in *Add by address*. The admin page shows the link as text with *Copy*. When the box does not answer on its own network, the app pairs through the tunnel, with the certificate from the code pinned. Cloudflare cannot read the code or take the place of the box. The apps make the first contact only at private addresses. For an address on the internet, they tell you to use the pairing code.
- **Admin page: *Also sign out apps*** when an admin resets a password or a user changes their own password (D175).
- **Command line: `admin tunnel status` and `admin tunnel off`** (root only, audited) (D175).
- **Admin page: Live preview has the power buttons** for each account with the permission *Power* (D178).
- **Admin page: a line says when the box does not answer.** File uploads and *Restore* show their progress (D178).

### Changed

- **Less work for small boards (D178).** An idle box starts about one third as many helper programs for the Wi-Fi status. A mouse movement reads one setting, not 11. The admin page is sent compressed, about a quarter of the size.
- **Desktop and Android: less work for each picture (D178).**

### Security

- **The tunnel serves only the apps' API (D174).** Before, a sign-in of the admin page worked through the Cloudflare tunnel. Now the tunnel serves only the routes that the apps use. It removes cookies, and refuses a sign-in without a device. The stream through it takes only app tokens.
- **A trusted certificate stays (D173, D177).** On Android, a pairing code or *Add* for a box on the list with another certificate is refused. On the desktop, a saved box with another certificate shows the red certificate warning, also through the tunnel. A sign-in never changes a saved certificate.
- **Root helper (D172).** A restore keeps this device's terminal policy and update keys, and keeps only the known SSH settings. The helper copies files from the file that it checked. The virtual-media drive gets the checked image. cloudflared never runs as root and is never replaced by an older version. The tunnel token is sealed. A downgrade and *Go back* on the admin page stop at 1.2.0. The installer and the packages remove retired update keys. Restore, backup and update do not follow links that the server puts in its folders. Virtual media shows only files that the service account can read. The security check finds DES hashes and sudo rules through `User_Alias`.
- **Accounts and permissions (D175).** Pairing and sign-in codes end with their account, and when its password, groups, permissions or role change. The last user manager is kept in one transaction, and the command line checks it by permission. Ending another user's viewer needs at least that user's rank. *Check for package updates* and *Clock sync* need `settings.manage` to run now. User notes are at most 200 characters and audited. `admin pair` is for root only and refuses disabled accounts. `admin user passwd` writes the enable that it does to the audit trail.
- **Limits (D175).** The limits for one address count an IPv6 address by its /64, also for the console, the terminal, RDP and VNC. The tunnel has one budget for wrong sign-ins and pairing codes, and wrong codes through it do not cancel the codes on the private network. The stream takes only the token kinds made for each link. The control socket checks the caller first and reads at most 64 KiB. Audit entries made through the tunnel say so.
- **Android (D177).** Nothing goes to the box before it accepts the sign-in. In the background, the app gives back control and stops the stream. Recents shows no picture of the viewer or the sign-in. The phone keyboard learns nothing from the field that types to the box. A pairing link from another app gets a warning. The app does not use a Wi-Fi with a sign-in page for the boxes. The log has no user names, box names or addresses. A pairing link with a host longer than 253 characters is refused.
- **Desktop (D170, D173).** A program that a box offers is never installed by itself, because the box gives only its own checksum. On the unencrypted link, a "sign-in refused" message makes the client connect again with TLS. Passwords and codes are cleared on Back, on Reject and on each new check. The log has no addresses at Info and Warn level.

### Fixed

- **Android: the viewer opens in landscape (D169).** When you open a box, the screen turns to landscape also with the rotation lock on. You do not have to turn off the lock. The sensor still turns the picture when you hold the phone the other side up. When you go back, the box list is upright again. With auto-rotate on, the box list and Settings turn with the phone, as before.
- **Android: full screen has its controls again (D177).** A double tap on the picture goes in and out of full screen. In full screen, a tap shows a floating bar with *Take control* or *Release control*, the keys, *Statistics*, *Exit full screen* and *More*. It hides 4 seconds after the last touch.
- **Android: the Keyboard button opens the phone keyboard (D177).** With little room, the typing field and the keys are in one row. Typing without control shows "Take control first."
- **Desktop: a settings file that cannot be read is kept (D173).** It becomes `client.toml.bad-<time>`, the client says so, and it never writes over it. Saves go to the disk before the rename.
- **Desktop: a saved internet address can be removed** (Server settings → *Remove*). *Open the box's admin page* is not offered through the tunnel (D173).
- **Desktop: the tunnel forwarder no longer uses all of a CPU core** after errors when it accepts a connection (D173).
- **Admin page: buttons that a state hides stay hidden** after the permission poll. A page that gets 401 shows the sign-in (D175).
- **Remote access stays on when the helper cannot stop it**, with an error, and the admin page no longer shows it as off (D175).
- **Audit pruning with a clock that was wrong for a time** no longer gives a false tamper alarm (D175).
- **Command line: a firewall change is not confirmed by the end of input.** Without a terminal, use `--yes` (D175).
- **Scheduled jobs run side by side.** A long job does not stop the others. A restart job waits for the other jobs, an update, a backup and a Lynis scan (D172).
- **Audit entries come back after a restore (D175).** After a restore or *Go back*, the later entries of the replaced log were lost.
- **Android: the saved internet address of a box stays (D177).** The app deleted it when it could not reach the box at all.
- **macOS: updates from GitHub find the disk image (D170).** The client looked in the wrong checksum list.
- **Admin page: a wrong password shows its error and keeps the page.** The sign-in form stays as it is while you type (D175).
- **Android: the screen stays on while you watch a box (D178).** Before, the phone locked and the stream stopped.
- **Android: a lost connection shows, and the app connects again after 20 seconds (D178).** *No HDMI signal* and a lost connection show over the picture, also in full screen. The app tries again when the box is at its viewer limit.
- **Android: *Sign in again* is in the menu of each signed-in box (D178).** Use it when the box refuses the saved sign-in. A box that you reach through its tunnel shows *Offline* after it goes off.
- **Desktop: the extra key of European keyboards works**, the key next to the left Shift (D178). Ctrl+V goes to the source when your clipboard has an image. *Type the clipboard* says when there is no text.
- **Desktop: the sound comes back** when the sound device was away or not ready (D178). The client also notices a dead link while it sends.
- **Desktop: a late answer from another box does not hide the running stream (D178).** Enter signs in. Preferences fit in the window with large text.
- **Desktop: *Full screen at login* works for a box with a space in its name, and after you rename it (D178).** If you turned it on before, select *Turn on* again.
- **Wi-Fi: a failed join keeps a network that was saved before (D178).** With an empty password, the saved network was deleted.
- **Backups: a scheduled backup that fails is tried again after 10 minutes**, then about every 70 minutes (D178). You can turn off the schedule when its share or drive is missing.
- **Recording to memory works on boards with 512 MB or 1 GB (D178).** A refused start no longer changes the recordings folder.
- **A full or read-only SD card:** TapKVM waits 10 seconds before it tries to save again (D178). Before, it tried each second and filled the log.
- **The source is off:** TapKVM reloads the capture drivers once, without an alert (D178). Without the audio wires, it starts the sound less and less often.
- **HDMI mode and video limit:** a mode that you save while the picture fails is used at the next attempt. A change of the board's limit takes effect at once (D178).
- **A slow link without sound:** the viewer no longer stays 8 seconds behind (D178). After a short problem on the Home Assistant camera link, automatic quality goes up again.
- **Remote control:** a viewer sees within 5 seconds that its permission changed. An old macro no longer releases the keys of a new one. A VNC app that takes no data for 10 seconds is disconnected (D178).
- **Home Assistant:** the power problem shows only while it lasts, and a change of the MQTT settings is not missed (D178). The Automations list knows ntfy.
- **Audit trail:** an action has its entry also when the browser goes away before the action ends (D178).
- **Admin page: work is not signed out as idle.** Control of the source, the terminal and the console count as activity, and the bell does not (D178).
- **Admin page: each account can set up its authenticator** and see its sessions (D178). Controls that your account may not use are hidden.
- **Admin page: a password reset asks one question.** Before, *Cancel* on the second question still reset the password. The self-signed certificate comes back only from a custom one, and after a question (D178).
- **Admin page: forms keep what you type**, selected text stays selected, and messages do not cover each other (D178). After an update, the page loads again. A PDF that the browser cannot show says so.
- **Admin page: it fits on phones and tablets.** Values have more room, the *?* buttons are easier to tap, and the keyboard reaches folders, filters and *Upload* (D178).

## [1.1.6] - 2026-12-22

1.1.6 replaces 1.1.5, 1.1.4 and 1.1.3. The v1.1.3, v1.1.4 and v1.1.5 tags were made, but GitHub gave their macOS builds no runner, so they were not released.

### Changed

- **CI: the macOS build falls over to macOS 26 (D168).** When the build on the macOS 27 runner (`xcode-27`) gets no runner or fails, the same build runs on the macOS 26 runner. The release takes the disk image from the build that succeeded.
- **Docs: shorter sentences (D165).** A second check of the Markdown docs against ASD-STE100 split the sentences longer than 25 words, removed the compound tenses where the simple tense says the same, and made long sequences into lists. The test table in `docs/TESTING.md` shows all its rows again.

### Fixed

- **Android 17: boxes on the local network (D167).** Android 17 blocks the local network for apps that target it until the user allows *Nearby devices*. On such a phone the app could not find boxes or connect to them, and `.local` names did not work. The app now asks for the permission at the first start. While it is off, the list shows a card with *Allow*, and an error for a box on this network says why. If Android shows no question (the user said no twice), *Allow* opens the settings page of the app. Boxes reached through the internet (Cloudflare tunnel) do not need it. Android 16 and older are not changed.
- **Android: Wi-Fi with mobile data as the main network (D167).** Samsung's *Switch to mobile data* can make mobile data the main network while Wi-Fi stays connected. Android can do the same. The connections of the app then went over mobile data and did not reach the boxes on the Wi-Fi. While this is so, the app now uses the Wi-Fi. A VPN as the main network is not gone around. This applies to Android 13 to 17 (One UI 5 to 9).
- **CI: the macOS disk image is built on the macOS 27 runner** (`xcode-27`). GitHub gave the `macos-26` build no runner three times, so 1.1.3 was not released.
- **Admin page: the remote access card shows at once.** On a Pi Zero W, `cloudflared --version` takes about 10 s. The card waited for it on each visit, so for some seconds it looked as if it was not there. The root helper now reads the version when it starts and keeps it until cloudflared changes. The card shows *checking* until the state comes.
- **Android: the scanner picture is not stretched.** The camera picture is upright and keeps its shape in portrait and landscape. A turn of 180° is also correct. The camera uses a 4:3 size (the full sensor).
- **Android: the scanner camera.** The camera closes when the app goes to the background and opens again when it comes back. A late camera start after Cancel is closed at once, so the camera is not left on. A camera that another app takes, or that stops, gives a message and does not stop the app. Codes are read on a separate thread. A code that is not a pairing code does not stop the scanner. Without camera access, *Open settings* goes to the settings page of the app, and the scanner sees a permission given there.
- **Android: errors do not stop the app.** A panic in the Rust engine becomes an error message (the Android library unwinds, `profile.release-android`). A task that fails in the background ends the wait of its sheet and shows the reason.
- **Android: landscape.** The bars of the viewer stay clear of the navigation bar and the camera cut-out at the sides (3-button navigation).
- **Android: links and shares.** A pairing link or a shared picture is used once. A restart of the app or the recent apps do not use it again. Only shared files (`content://`) are read.
- **Android: diagnostics** show the Android version, the phone and the state of *Nearby devices*.

### Removed

- **The old plans:** `docs/PLAN.md` (the first plan of the project) and `docs/plans/1.0.11.md`. `docs/DECISIONS.md` and the devlog keep what was decided. The docs check lets a line marked `<!-- history -->` name a file that was removed.


## [1.1.2] - 2026-12-21

### Fixed

- **This release replaces 1.1.1.** 1.1.1 was withdrawn. 1.1.2 has all the changes of 1.1.1 (below): the native Android app (D166) and the text in Simplified Technical English (D165). Devices and apps on 1.1.0 or 1.1.1 update to it as usual.
- **Server test:** the recording test waits for the recording to stop. It does not use a fixed pause. A slow build machine failed the test before. There is no change for users.

## [1.1.1] - 2026-12-21 [YANKED]

### Changed

- **Android: a native app (D166).** The screens are now Kotlin and Jetpack Compose (Material 3). The Rust engine stays behind them: the connections, the pinned certificates, the tunnel, the decoder and the saved boxes.
  - Text fields are Android's own. They work with any keyboard, Gboard included: its clipboard, suggestions and voice typing. A long press shows Android's Cut, Copy and Paste menu. The keyboard stays open when you move between fields.
  - A new design. The list becomes a grid on tablets and in landscape. It has an *Add box* button, a menu on each box, and pull to refresh. Settings replaces the side menu. In landscape the stream uses the whole screen. Full screen hides the system bars.
  - Passwords and the internet address use Android's secure field with an eye icon.
  - The boxes saved by 1.1.0 stay. The app updates in place.
- **Android build:** Gradle builds the app (`scripts/build-android.sh` runs it). Each file that Gradle downloads is checked against `android/gradle/verification-metadata.xml`. CI checks the Gradle wrapper first.

- **Simplified Technical English (D165):** the docs, the admin page, both clients and the messages of the server now follow the writing rules of ASD-STE100. Sentences are short, instructions start with a verb, and there are no semicolons or contractions. Button labels did not change, except two:
  - "Require an authenticator" is now "Authenticator needed".
  - In the desktop client, the mouse mode "Relative (like a plugged-in mouse; DVRs need it)" is now "Relative (like a plugged-in mouse, for DVRs)".
- **The STE check:** `scripts/lib/check-ste.sh` is part of `scripts/check.sh`. It checks the rules that a program can check. The records (`docs/DECISIONS.md`, the devlog, the released entries of this file) stay as they were written.

### Removed

- **Vendored eframe and winit:** their patches were for the old Android screens. The desktop client uses the published crates again.

### Fixed

- **Android: no backup of the saved boxes.** Android's backup and transfer to a new phone now leave out the app's files. The device tokens open only on the phone that sealed them.
- **Remote access after an update:** during an update, the tunnel stopped with the server and stayed off until the next boot. `PartOf` stopped the tunnel with the server, and nothing started it again. Now the server also wants the tunnel unit. If remote access is on, an update installs the unit of this version and enables it again.

## [1.1.0] - 2026-12-20

### Fixed

- **Android: away from home the app could not reach the box:** the stream learned the box's tunnel on its own network but kept it only until the app closed; a box added by address, or paired before remote access was on, had no tunnel saved, so the app never tried it elsewhere. The tunnel it learns is now saved with the box, as the desktop clients do.
- **Android: the phone's keyboard would not open, flashed on a long press, and nothing could be pasted:** in the stream, *Keyboard* opens a typing field whose text goes to the source as you type (Enter and Backspace too), and the bar's special keys are sent (they sent nothing before); with the phone's keyboard up the bar folds to one row. A long press focuses a field, and a *Paste* button sits inside any focused field (sign-in, address, typing).
- **Android: the tick by the current picture size** showed as an empty box (the font has no tick); the row now says *Selected*.
- **Android, remote access:** a stream that drops is tried again with the desktop client's backoff (1 to 10 s) instead of freezing on the last picture; it takes the tunnel when the box's own address is gone and moves back when that answers again. A refusal, a kick or a certificate change still ends it.
- **Tunnel relay in the apps:** the local relay to the tunnel now runs on its own thread for the app's life. Started by the phone's list check, it stopped with that check's short-lived loop, and the stream then timed out connecting.
- **Remote access card:** while remote access is on, its form replaces the token (the button says *Replace token*, not *Turn on*), and the tunnel's log wraps and scrolls inside the card instead of widening the page.
- **Android: Back closed the app, and reopening could stick on the splash screen:** an activity restart (navigation mode, a system overlay) left the app "not responding"; reopening after Android had closed the screen never got past the splash. Both are fixed (two small patches to winit and eframe, `third_party/README.md`). Back now steps back one level on every Android version and, on the list, puts the app away.
- **Android: the menu and title sat on the status bar** on Android 15 and newer, and dark mode never applied; the app now keeps clear of the system bars and follows the phone's theme, bars included.
- **Android: a stream that ended while you had control** kept "You control", and Back could not leave the box.

- **Turning remote access on twice at once:** pressing the button again while cloudflared was still downloading (the page showed no progress) started a second install in the same work folder; each deleted it under the other and both failed with "No such file or directory (os error 2)". Turning on, turning off and updating cloudflared now run one at a time, and a failure's reason is written to the audit trail instead of only "failed" (the token is never written there).
- **"A newer kernel waits for a restart" on Raspberry Pi for good:** Raspberry Pi OS installs every flavour of one kernel (v6, v7, v8) and needrestart expects the highest, which a Pi Zero W does not even run. System → Restarts now counts only a new version number as a pending kernel update, and TapKVM's needrestart settings no longer switch back on the kernel hints Raspberry Pi OS turns off.
- **The same fault in the Lynis installer:** the daily Lynis update and the Compliance page's Install button shared one work folder the same way; they now run one at a time too.

### Added

- **A box's internet address by hand (all apps):** Android (*Edit* on the box's card, which also renames and removes it) and the Windows, macOS and Linux client (Server settings) take the tunnel's host name typed in, for a box the app has not reached at home since remote access was turned on. Optional: a box without one works on the private network as before. The host name is private and never shown once saved (an empty field keeps it); connection details no longer print it. The pinned certificate still decides; a name that is not a host name is refused.
- **Android: pull down to refresh** the list of boxes: it looks for boxes on the network and checks the saved ones again at once.
- **Android: Show and Hide** beside password fields (sign-in, Type text). The keyboard is told it is a password either way, so it does not learn it.
- **Code scanning before a push:** `scripts/fetch-codeql.sh` installs the CodeQL CLI that CI uses, and `scripts/check.sh --codeql` (run by the pre-push hook once it is installed) runs the same Rust, JavaScript and workflow queries; results accepted on GitHub are listed with their reasons in `.codeql-accepted`.
- **The wording check covers the code too:** comments and messages in the server, the clients, the admin page and the scripts are held to the same plain wording as the docs (no filler words, no em dashes).
- **The bell:** the admin page's header has a bell with tasks and alerts. Long actions (turning remote access on, updating cloudflared, a job run by hand) answer at once and show their step and progress in the bell and on the button that started them; important warnings and errors (remote access, security, storage, failed scheduled jobs) are alerts. Each item is shown to whoever started it and to the accounts holding the permission it needs; read and dismissed are per person; items stay 30 days.
- **Reinstall this version** on System → Maintenance → Update TapKVM: when the newest GitHub release is the one running, it is downloaded and installed again with the update's checks and rollback, for an install with damaged or changed files. It needs the update permission and a fresh password, and is recorded as `update.github.reinstall`.

### Changed

- **Android: no sample boxes in the app.** The list starts empty and keeps the boxes you add or pair (the token sealed with a key in Android's Keystore); each box opens with its own sign-in, its chip says whether it answers, and *Remove* takes it off the phone. Boxes on your network are found as the desktop clients find them. The menu lists only what works: *Send keys*, *Type text…* and *Refresh the picture* now reach the box, and *Picture size* is a list that starts at Fit. Messages show in place instead of pop-ups. Releases also publish a dev build ("TapKVM dev") with the sample boxes, installed beside the app.

## [1.0.18] - 2026-12-20

### Added

- **The Android app is published with the release (D160):** `tapkvm-android-<version>.apk`, a preview for Android 13 and newer, signed with the project's Android key (CI signs it on the release tag from two secrets the owner keeps; without them the tag fails) and listed in the signed `SHA256SUMS-desktop`.
- **Releases are built by GitHub as a draft (D160):** the tag's CI run builds and signs every file (server, all clients, the APK) and creates a draft release; it is installed on the devices from there and then published (`gh release edit --draft=false`). Devices updating from GitHub never see a draft.
- **Remote access, end to end encrypted (D159), first part:** the box has a tunnel listener on a Unix socket (`/run/tapkvm-server/e2e/e2e.sock`) for a Cloudflare tunnel; the apps' own TLS, pinned to the box, runs inside its WebSocket, so Cloudflare carries only ciphertext. Only the apps' API is served there; a tunnelled client counts as the address Cloudflare reports, never as local. The new crate `tapkvm-reach` holds the apps' side: the forwarder and the private-network-first choice with the background move back. Off by default; the admin page, cloudflared and the apps' use of it follow.
- **Remote access, second part (D159):** Settings → Network → *Remote access* turns the tunnel on with its hostname and token. The root helper installs Cloudflare's cloudflared for the CPU, only when GitHub's digest and the release notes' checksum both match the file, and runs it as its own user under `deploy/tapkvm-tunnel.service`, which is denied every loopback and private address and cannot read TapKVM's settings or data. The token goes to the helper only: the server, its backups and the audit trail never hold it. A daily job (`tunnel_update`) keeps cloudflared current and puts the previous version back when a new one does not connect. `scripts/check.sh --distros` checks the unit's limits in a systemd container (`scripts/test-tunnel-unit.sh`).
- **Remote access in the apps (D159):** the desktop client (Windows, macOS, Linux, and the Pi kiosk, which runs it) and the Android app learn a box's tunnel hostname from the box, try its own address first, and go through the tunnel only after checking that the box's pinned certificate answers through it. While on the tunnel they move back to the box's own address in the background as soon as it answers twice, without a lost-connection message. The status line and the connection details say which way; the unencrypted local-network video is never used through the tunnel. Updates from the box take the same way.
- **TapKVM for Android, a preview (D157):** the app lives in `android/`, a crate of the workspace, built by `scripts/build-android.sh` (or `scripts/build-all.sh android`) into `dist/prod/bin/android/tapkvm-android.apk` for Android 13 and newer. It adds a box by address with the certificate shown and pinned, signs in, and shows the live picture; light and dark themes, a drawer, the desktop's menus as sheets, a keyboard bar, landscape while watching, and one scrolling control bar in full screen. CI builds and lints it (job `android`); releases don't publish it yet (sample boxes, unfinished entries: docs/ANDROID.md). `scripts/check.sh` lints the Android build when the NDK is installed, `cargo deny` checks the Android dependencies, and `cargo xtask icons` also makes its launcher icons.

- **The Android app pairs from the box's QR code (D158):** the phone's camera app opens the code's `tapkvm://pair` link in TapKVM; the app also has its own scanner (the camera permission is asked for when it first opens), reads the code from a picture (the photo picker or *Share to TapKVM*), and takes the link pasted into *Add a box*. The certificate is pinned from the code before the code is sent, and no password is needed. QR codes are read in Rust (`rqrr`), on the phone; the camera comes through a small Java activity (`android/java/`), compiled by `scripts/build-android.sh` with `javac` and `d8`.

### Changed

- **The server is not compiled for Windows any more**, on any CPU: the local Windows check (`scripts/lib/check-windows.sh`) checks the client and the release tool only; CI already built only the client there (D143). `scripts/lib/test-ci.sh` rule m guards it.
- **Easier to find:** the README's heading and first line say what TapKVM is in the words people search for (self-hosted IP KVM, KVM over IP, Raspberry Pi and other single-board computers), and the GitHub repository now has a description and topics.
- **The board choice is kept in config.toml** (audit C1, D154): `sudo tapkvm-server board set vendor/board` (or `auto`) writes `[board] id`, the installer saves a `TAPKVM_BOARD` override there, and `board show` says where the choice came from.
- **Boot settings for Armbian and extlinux boards** (audit C2, D154): `tapkvm-server board boot-config [--apply]` writes a profile's overlays into `config.txt`, `armbianEnv.txt` or `extlinux.conf`; the installer uses it for every board instead of warning.
- **The Linux client for older systems (D153):** the client needs glibc 2.35 (it is linked for 2.36), so Rocky Linux and AlmaLinux 9, Ubuntu 20.04 and older could not run it. Each Linux client (x86-64, ARM64, ARMv7) now also comes as `tapkvm-client-compat`, the same client linked for glibc 2.17: `tapkvm-client-compat_<v>_<arch>.deb`, `tapkvm-client-compat-<v>-1.<arch>.rpm` and `tapkvm-client-<v>-linux-<arch>-compat.tar.gz`. The two packages replace each other and keep the settings; each build updates to its own kind, from the box and from GitHub. The client `.rpm` files are xz-compressed so rpm before 4.14 (Amazon Linux 2, CentOS 7) can install them. `scripts/build-all.sh` refuses a build that needs a newer C library than it is linked for.
- **The client on older systems is tested, ARM under qemu (D153):** `scripts/test-client-floor.sh` (in `scripts/check.sh --distros` and a CI job the release waits for) checks on Amazon Linux 2, Ubuntu 18.04 and 20.04, Rocky Linux 8 and Debian 10, ARM64 and ARMv7 included, that the main client package is refused and `tapkvm-client-compat` installs and runs. qemu is set up by `scripts/bootstrap.sh` and checked before every ARM container (`scripts/lib/qemu.sh`), with the fix named when it is missing.

- **More of each release is tested before it ships (D156):** `scripts/check.sh --distros` now also runs the whole installer on every supported distribution with systemd running (`scripts/test-systemd-install.sh`: both services active, the admin page answering, firewalld's port open, a second run), installs the ARM server and client packages under qemu and checks the Raspberry Pi OS profile (`scripts/test-arm-packages.sh`), and tests the client `.deb` and `.rpm` on every image (`packaging/rpm/test-client.sh` is new). CI runs the client's tests on Windows (x64 and ARM64) and macOS, and the local gate compiles the Windows and macOS builds and their tests in the cross-build image instead of skipping them without mingw. Each board profile's capture modules are checked to map to its backend and a golden pipeline. The systemd test also applies this build as a signed update package and rolls it back, the way every box updates from the admin page (and the only way on Arch); `cargo xtask release-key --pub-dir` and `bundle --keys` let it use a throwaway key that never joins the keys devices trust.

### Fixed

- **The Windows client's icon in builds made by GitHub:** the release's Windows programs are linked by Microsoft's linker, where the icon step (which needed zig) left them without an icon. The Windows SDK's `rc.exe` now compiles it, and CI fails if the built `.exe` has no icon (`scripts/lib/pe-icon.py`).
- **`scripts/release.sh bump` checks the docs before the release commit:** it updates README's version marks and stops, naming the lines, when another doc still names the old version, instead of leaving it to the pre-push check after the commit and tag are made.
- **The `dist/` layout check knows GitHub-built releases:** files on the second signed list (`SHA256SUMS-desktop`: Windows, macOS, Android) belong to the release folder.
- **`scripts/release.sh verify` checks the release's own programs:** the versions come from the client tarballs and the server `.deb` in the release folder, not from this PC's `dist/prod` builds, which GitHub-built releases (D160) never contain.
- **The older-systems test on 32-bit ARM in CI:** the job set up qemu for arm64 only, so the armv7 (Debian 10) client test could not start. It now sets up both, and CI's self-test checks the list.
- **Checks that only CI ran now run on every PC:** the secret scan (gitleaks, the same pinned version as CI, installed by `scripts/bootstrap.sh` or `scripts/fetch-gitleaks.sh`) and the client's shortcut tests as a Mac shows them, so these failures show up in `scripts/check.sh` before a push.
- **The client's tests on macOS:** three interface tests expected the Windows and Linux names of the shortcuts (Ctrl+Q) where a Mac shows Cmd+Q and Control+Option+R; they now expect the names this computer shows, from the same table the menus use.
- **Plainer wording across the repository:** filler words and em dashes in running text are gone from the docs, code comments and script messages; `scripts/lib/check-docs.sh` (rule 7) now refuses them in the current docs, as `help_text.rs` already did for the admin page.
- **Two tests that failed now and then:** encoder detection read its fake `gst-inspect-1.0` while another test thread still held it open for writing ("text file busy"); the update upload shared one database copy name with the GitHub update, so one could remove the other's copy. Each update's copy now has its own name. The terminal test now waits up to a minute for a login shell that reads its profile slowly on a loaded machine.
- **Android pairing:** a pairing link for a box the app already knows, naming another certificate, is refused before the code is sent (a link from any app could otherwise re-pin the box); pairing with another box leaves the open one first, so control goes back and its stream ends.
- **The Android app is tested on the PC (D157):** its screens and stream build there too, so `cargo test --workspace` runs 52 tests: the stream end to end against the client's stand-in box, and the screens drawn at phone and tablet sizes, tapped by their labels (docs/ANDROID.md). They found and fixed:
  - addresses with `https://`, a port after an IPv6 address in brackets, or a bare IPv6 address were misread; the app now reads them as the desktop does (`tapkvm_proto::normalize_address`, moved there from the client);
  - after a lost packet the pictures were decoded against a missing one (smeared) and no keyframe was asked for; the frame rate stayed at its last value when pictures stopped;
  - Take control showed "You control" for an account the box refuses, and Back could take control again on the way out; leaving a box kept control and its stream running; a tap on the picture held sideways was no click;
  - Ctrl, Alt, Shift and Win never stayed on; the drawer's lower entries were out of reach on a phone held sideways; Escape on a hardware keyboard closed the sheet with the keyboard;
  - the password stayed in memory after *Later*; a box reporting another fingerprint than the one it presented could be accepted.
- **The server did not start on systems without a `render` group** (audit A11, D156): the service asks systemd for the `video`, `audio` and `render` groups, and a minimal Debian 13 has no `render`; systemd refused to start it. The installer now creates a missing one, as udev does.
- **A client test did not compile for Windows** (D156): it read Unix file modes; it checks them on Unix only.
- **A client window test failed now and then under load:** it probed a port that refuses at once, so the probe could finish before the test saw the window busy (6 of 30 runs beside other work). It now probes a local address that accepts and never answers.
- **Wi-Fi and the setup hotspot on minimal systems** (audit A1, A2): NetworkManager's supplicant and dnsmasq are only Recommends on Debian and Ubuntu, and the installer installs without Recommends; Fedora has no Wi-Fi device type without `NetworkManager-wifi`. Every package list now names them (`wpasupplicant`, `dnsmasq-base`; `NetworkManager-wifi`, `wpa_supplicant`, `dnsmasq`), the server packages recommend them, and the installer stops when `wpa_supplicant` or `dnsmasq` is still missing.
- **Restart after a client update started the old version on Linux** (audit B1): the running program's path follows the rename to `.old`. The client records its path at start and restarts from it.
- **Macs get updates** (audit B3, D155): from the signed disk image, never by writing into TapKVM.app.
- **`tapkvm-server init` no longer prints a generated hotspot password** (code scanning alert 77): the output of `init` can end up in logs. It says the password was made and where it is kept (root only); the installer's summary still shows it, read from that file.
- **CI actions on current releases:** every run warned that `actions/upload-artifact` (v4.6.2) and `actions/download-artifact` (v4.3.0) still use Node.js 20, which GitHub is retiring. They are now v7.0.2 and v8.0.2 (Node.js 24; download now fails on a hash mismatch instead of warning), `softprops/action-gh-release` v3.0.6 (Node.js 24), and the CodeQL action v4.39.7, which fixes GHSA-r4rr-x8p7-qv2x (tokens given to `codeql-action/init` could show in later steps or caches). Each is pinned to its commit as before.
- **README matches the code (D152):** it said edition 2026 (Rust has editions up to 2024, which `Cargo.toml` uses and rustc 1.100.1 says is the newest), a client for Intel Macs (none since 1.0.15, D147), decisions up to D142, a Linux client for Debian 12 or newer without saying Rocky Linux and AlmaLinux 9 can't run it (glibc 2.34), and 9 of the server's 13 commands. HANDOVER's date and decision range were behind too. `scripts/lib/check-docs.sh` now checks these against the code: the edition and the pinned Rust version, every D1–Dn range against the newest decision, and the README's list of server commands against `tapkvm-server`.
- **CI: the upgrade test starts from a release older than the build (D152):** every push to main after 1.0.17 failed 8 distribution jobs, because the upgrade test took the newest tag, 1.0.17, as the previous release and upgraded 1.0.17 to 1.0.17. CI and `scripts/test-distros.sh` now pick the newest release lower than the build's version (`scripts/lib/prev-release.sh`); with none, the upgrade test is skipped with a note, as before 1.0.17.
- **Client upgrade test from 1.0.15 and later (D152):** `packaging/test-client-upgrade.sh` only knew the 1.0.14 viewer, and 1.0.17 has no viewer packages. From a release with a `tapkvm-client` package it now installs that client as a Pi screen (a saved box, full screen at login), upgrades it with apt or dnf and checks that the version goes up, the settings and the start at login are kept byte for byte and still play the saved box, the old names run the new client, and removal keeps the settings.
- **macOS disk image on CI (D152):** the macOS build ran on `macos-15`, whose `diskutil image create from` takes no `--volumeName`, so it failed after the whole build. It now runs on `macos-26`, and `scripts/build-macos.sh` tries the disk image command on a small folder before building (`scripts/lib/macos-dmg.sh`), so a Mac that can't make the image is told at the start.
- **CI: a macOS build that GitHub gave no runner is named as such (D151):** when GitHub queued the macOS build and never assigned a runner, the job `macos` failed with "the macOS build ended: abandoned" (the v1.0.17 tag run). It still fails, so nothing is published without the Apple Silicon disk image, but now says that GitHub gave the build no runner and what can be done. The release job also does not run when a job it needs ended abandoned.

## [1.0.17] - 2026-12-16

### Changed

- **Tests use random passwords, keys and times:** the test passwords (the shared admin and viewer passwords, the wrong-password tries, the Home Assistant RTSP logins), the RTSP nonce test key and times, the MQTT, share-credential and Linux-password test values, and the fuzz target's dummy backup key are made fresh for each run instead of written into the tests. What each test checks is the same.
- **Backup key derivation:** the output buffer of the Argon2 derivation starts from random bytes instead of zeros; Argon2 writes all of it. The vendored `ironrdp-connector` does the same for its premaster secret buffer before it is filled with random bytes. Both were code scanning findings.

### Fixed

- **Tests: the random test passwords never end in 6 digits:** Remote Desktop and VNC read the last 6 characters of a sign-in as the authenticator code when they are all digits, so the two tests that send the admin password alone to an account with an authenticator failed now and then (about 1 run in 17) since the test passwords became random. The shared admin and viewer test passwords now end in a letter.

## [1.0.16] - 2026-12-16

1.0.15 was tagged but never published: its release job was skipped (see Fixed). Everything listed for it is in the next release, 1.0.16.

### Added

- **Record from the window (D144):** *Record* (toolbar, File menu, key R) records the picture as H.264 and the sound as Ogg/Opus, from the first keyframe, into the snapshots folder from Preferences (else Videos/TapKVM). The status bar shows the time recorded; *Stop recording*, disconnecting or leaving keeps what was recorded. Before, only `tapkvm-client record` in a terminal recorded.
- **Install updates from the window (D144):** Help → *Install update* installs the update that *Check for a newer version* found, from the box or from GitHub, then offers *Restart now*. Before, the window only said to run `tapkvm-client update` in a terminal. A copy installed with apt or dnf is told to update with them; from GitHub, the checked package is downloaded and the command to install it shown.
- **Client: updates from GitHub too:** Preferences → Updates has *If the box has none, ask GitHub* (on by default) and a *GitHub repository* (empty: the one built in, as on the box). A release is used only when its `SHA256SUMS` is signed with a TapKVM release key built into the client; a .deb or .rpm install gets the checked package and the `apt`/`dnf` command to install it.
- **Clients learn about updates the box took from GitHub:** before, clients only heard of builds an admin uploaded, so after the box updated itself they still said "no newer version". Now, when a client older than the box checks, the box downloads its own version's client for that platform from the release (checked against the signed `SHA256SUMS`), keeps it, and offers it on the client's next check; meanwhile the client says the box is getting it.
- **Elevate button:** the top bar shows **Elevate** while serious actions are locked (it asks for your authenticator code, or your password without one), and the time left with **Lock** while they are unlocked. Before, the top bar showed nothing until something asked to elevate.
- **Audit trail for updates:** update checks (when what they find changes), the version each client reports (when it changes, "updated from x.y.z"), client downloads from the box and the client builds the box fetches from the release are in Logs & audit → Audit trail.

### Changed

- **Release process (D149):** before a release is tagged, `main` is pushed and GitHub's code scanning and Dependabot alerts for it are fixed in code (none dismissed without the owner's OK); after a release is published and verified, older tags and GitHub releases are deleted so only the latest remains (temporary policy). Both are steps in `docs/RELEASING.md` and rules in `AGENTS.md`.
- **One client: the viewer and the command-line client are now `tapkvm-client`, a window program (D144):** TapKVM is a server and a client. The client is what the desktop viewer was, plus what the command-line client did, in the window: *Record*, Help → *Install update*, and Preferences → *Full screen at login*. It runs on Linux x64, ARM64 and ARMv7, Windows x64 and ARM64, and macOS. Its files are `tapkvm-client_<version>_<arch>.deb`, `tapkvm-client-<version>-1.<arch>.rpm`, `tapkvm-client-<version>-linux-<arch>.tar.gz`, `tapkvm-client-<version>-windows-<arch>.zip` and the macOS disk images. Upgrading keeps the saved boxes, sign-ins, trusted certificates and the full-screen screen: the package replaces `tapkvm-viewer` (apt and dnf do it in one install), `tapkvm-viewer` and `tapkvm-viewer-kiosk` still start it, and a 1.0.14 viewer is offered 1.0.15 by a 1.0.15 box (installed by hand it updates itself; installed with apt or dnf it says to update with them). The full-screen screen's files are now `tapkvm-client.service` and `~/.config/tapkvm/kiosk.env` (`tapkvm-client-kiosk enable` moves a 1.0.14 screen to them). `scripts/deploy-viewer.sh` is now `scripts/deploy-client.sh`.
- **The server is released for Linux only (D143):** on every architecture it ran on before (x86-64, ARM64, ARMv7, ARMv6, RISC-V), but no longer for Windows (`tapkvm-server-<version>-windows-x64.zip` and `…-arm64.zip` are gone) and not for macOS. Capture, the USB keyboard/mouse, the installer and updates are Linux-only, so a Windows or macOS server was for trying things out only. The code still compiles there and the gate checks it (`scripts/check.sh`, `scripts/lib/check-macos.sh`); `scripts/build-macos.sh --with-server` still builds it on a Mac. The macOS files are the client app (D144).
- **Full-screen screen is the client window:** the full-screen screen (Preferences → *Full screen at login*, or `tapkvm-client-kiosk enable` on Linux) plays in the client window, with its toolbar and status bar: Take control, Exit full screen and Quit are on screen. On a Pi 3B it shows 26 of 30 frames a second of a 1280×1024 picture. Before, it was the GStreamer hardware player, which has no bars (removed, D144).
- **Oh My Zsh follows upstream:** Oh My Zsh, zsh-autosuggestions and zsh-syntax-highlighting are no longer pinned to commits. Every install and update takes the newest commit of each (still with git, read-only in /usr/share/oh-my-zsh); with no network the installed one stays.
- **Homebrew follows its releases:** with `--allow-brew`, setup and `brew.sh --update` take Homebrew's newest release tag. Before, Homebrew stayed at the release the installer named, also on updates.

### Security

- **JSON from outside has a size limit (D150):** request bodies that carry an accepted risk (reboot, restart, run-now of a restart job, GitHub update) and the firewall rules and keyboard macros typed by someone are refused when longer than a set limit, before they are parsed, and always read into a named type (`bounded_json.rs`). An oversized body accepts no risk; oversized rules or macros get an error that names the limit. Found by GitHub's code scanning.
- **Code scanning findings fixed in code:** test failure messages no longer print generated passwords, user names, secret setting names or a keyfile's contents; elevation reads a missing password or code without a hard-coded fallback; the interface list's pointer walk and a secret's nonce are written so the analysis can follow them.
- **No accepted dependency advisories left:** the RDP server's sign-in library moved to `sspi` 0.24 and picky 7.0.0-rc.31, which use `rsa` 0.10.0 (fixes RUSTSEC-2023-0071, the Marvin timing attack) and `curve25519-dalek` 5.1.0 (fixes RUSTSEC-2026-0620); `ssh-key` 0.7 no longer brings `rsa` 0.9 into the lock files, the fuzz tests' too. TapKVM never ran the affected code (its RDP is TLS-only with an ECDSA certificate), but the two exceptions are gone from `deny.toml` and `cargo deny` passes without any. The vendored `ironrdp-connector` and, newly vendored, `ironrdp-acceptor` carry the small API changes (third_party/README.md).

### Removed

- **macOS on Intel (D147):** macOS builds are for Apple Silicon only, as macOS itself is dropping Intel Macs. The release has one macOS file, `TapKVM-<v>-macos-apple-silicon.dmg` (the `-intel` and `-universal` disk images and the CI job `macos-universal` are gone; the job is now `macos-arm64`). `scripts/build-macos.sh` stops on an Intel Mac with the reason, a client built for an Intel Mac says why it gets no updates, and a box no longer serves an uploaded `macos-universal` build (upload it as `macos-aarch64`).
- **openSUSE support (D145):** Leap, Tumbleweed and MicroOS are no longer supported or tested. The installer refuses them and names the systems to use (Debian, Ubuntu, Raspberry Pi OS, Fedora, Enterprise Linux 9 or 10, Arch); the .rpm packages no longer name openSUSE's packages; zypper is no longer used by the installer or the root helper. A box already installed on openSUSE keeps running and updating through TapKVM's own update packages, but System → Terminal & packages and the automatic-updates check no longer see its package manager. Release tests now run on 9 distributions.
- **The command-line client and the headless build (D144):** `tapkvm-client add`, `servers`, `forget`, `record`, `play`, `update` and `kiosk` in a terminal, the build without a window, the `tapkvm-client-<version>-<target>.tar.gz` files and the macOS `tapkvm-client-<version>-macos-<set>.tar.gz` are gone. Everything they did is in the window. `tapkvm-client [SERVER] [--fullscreen]` still opens the window on a saved box.
- **The TV box service and the hardware player (D144):** `tapkvm-client-tv` (a console player for a TV, run as the `tapkvm-tv` account) and the GStreamer hardware player of the full-screen screen (`TAPKVM_KIOSK_PLAYER=hardware`) are gone; the client window plays instead. Upgrading the 1.0.14 `tapkvm-client` package stops and removes the service and the account. With the setting left in place the screen says it is ignored.
- **No client for ARMv6 and RISC-V (D144):** a Raspberry Pi Zero W or Pi 1 is too slow to decode the picture in a window, and there is no RISC-V desktop build. The server is still released for both; watch the box from another computer. The armhf client package refuses to install on ARMv6.

### Fixed

- **A release with its macOS files built on a Mac now publishes (D148):** with the repository variable `MACOS_BUILT_LOCALLY` set to 1 the macOS build is skipped on purpose, and GitHub then skipped the release job as well (its condition had no status function), so the 1.0.15 tag built everything and published nothing. The release job now runs when every job it needs succeeded, and still not when one failed, was cancelled or was skipped; the workflow test (case o) evaluates that condition.
- **The gate's distribution tests test the commit they run on:** `scripts/check.sh --distros` took its packages from the newest `dist/release/<version>` folder, which before a version bump is the published release (the 1.0.15 gate tested the 1.0.14 packages and failed every client upgrade step), and its installer step used whatever x86-64 server was built last. The stage now builds this commit's x86-64 server and client and packages them itself (`scripts/test-distros.sh --pkgs build`, D146). `scripts/build-all.sh linux-x86_64` (or `pc`) builds the server and the client for a Linux PC, as `pi-3` does for a Raspberry Pi 3B and up.
- **The end-to-end test stays off the network:** its test box was built with the release's GitHub repository, so its update check asked GitHub. Tests never use the network: the test box is now built with no repository (`UPDATE_REPO=none` in `docker/compose.test.yml`), and the test checks it.
- **Shell checks cover the packaging scripts:** `scripts/check.sh` ran shellcheck on `scripts/` only, so the package maintainer scripts, the full-screen launcher and the install tests under `packaging/` were never checked (7 findings, now fixed). They are checked with the rest.
- **macOS disk image without the deprecation warning:** the `.dmg` is made with `diskutil image create from` (`hdiutil create` is deprecated), compressed the same way (UDZO). The build Mac needs a macOS with `diskutil image`; `scripts/build-macos.sh --check` says so.
- **Windows and macOS build without warnings:** about 200 warnings on Windows and 24 on macOS, all Linux-only code compiled where nothing calls it, are gone: that code is now left out there (`cfg`), the Linux program is unchanged. The Windows and macOS compile checks (`scripts/check.sh`, `scripts/lib/check-macos.sh`) fail on any warning, as Linux does. The compile-only Windows check no longer warns that the .exe has no icon (nothing is linked there).
- **Mac client: Control+Option+R releases control again:** on a Mac, Ctrl+Alt+R and Ctrl+Alt+C needed the Cmd key held as well, so there was no key to give control back. They are now Control+Option+R and Control+Option+C, as Ctrl+Alt on Windows and Linux. The shortcut list, menus, button tips and messages on a Mac name the Mac's keys (Control+Option+R, Cmd+Q, Cmd+W) instead of Ctrl+Alt+R and Ctrl+Q.
- **Server on macOS compiles again:** the web terminal's pseudo-terminal call didn't compile for macOS (Apple declares two of its arguments differently), so `scripts/build-macos.sh --with-server` left the server out with only a note. With `--with-server` a failing server build now stops the script, and `scripts/check.sh --e2e` and CI's cross job check that the server, the client and the release tool compile for macOS (`scripts/lib/check-macos.sh`, in the build image `tapkvm-cross:1.100.1-5`, which can do so without a Mac).
- **File manager: TapKVM's data refused the same way whether a file is there or not:** deleting a file in TapKVM's data folder (for example the database) was refused only if the file existed at that moment; a missing one answered "No such file or directory", and so did the database for the instant each save moves it aside. Nothing was deleted either way, but the answer depended on timing and told whether a file existed there. The path's place is now checked before the file is looked at, so the file manager's refusal is the only answer.
- **Recording into a read-only folder:** on an SD card or other system disk that wears, starting a recording into a folder TapKVM can't write first asked you to accept the wear risk, saved and audited that, and only then refused the folder. It is now refused at once, before the question.
- **CI: one macOS job, and a release can take its macOS files from a Mac:** the two macOS legs of the desktop build only repeated what `macos-universal` builds and starts, and each waited for one of GitHub's scarce macOS runners; they are gone. The repository variable `MACOS_BUILT_LOCALLY=1` skips the macOS build for a release whose macOS files are built on a Mac with `scripts/build-macos.sh` and `scripts/macos-release-files.sh` (new; CI runs the same script), then added and `SHA256SUMS-desktop` signed again (docs/RELEASING.md).
- **CI's shellcheck:** the test and coverage jobs install shellcheck 0.11.0 (checked by its sha256) instead of Ubuntu's 0.9.0, which reported functions called indirectly as unreachable. `scripts/check.sh` says when the installed shellcheck is older than 0.10.
- **Windows release builds package again:** the release tool (`cargo xtask`) used Unix-only file permission calls, so it didn't compile on Windows, where the Windows zips are packaged. It now sets permissions only where they exist, and `scripts/check.sh` compiles it for Windows with the server and viewer.
- **32-bit ARM builds as any user:** `scripts/build-all.sh` failed for the Pi Zero W and 32-bit Pi OS targets when run by a user other than uid 1000 (GitHub's runners): zig's folder in the build image belonged to uid 1000 by accident, and cargo-zigbuild writes a header there. The image (`tapkvm-cross:1.100.1-4`) now unpacks zig as root and makes that header when it is built.
- **`scripts/check.sh` with Python 3.12 and later:** the test runner's list of test programs used a backslash inside an f-string, which newer Python refuses, so the unit tests stopped before running (the pre-push hook and CI's test job; the coverage run uses another runner).
- **Build load records without `flock` (macOS):** two scripts finishing at the same moment could both write the measured-peaks file, and one record was lost. A waiting script could delete a lock another had just taken; a lock left by a finished process is now removed only after its owner is read again under a second lock, and a script removes only its own lock.
- **Updates from GitHub with the repository in another case:** a box or client set to `jahkd/tapkvm` found no update in `jahkd/TapKVM`'s releases (GitHub's download links use the repository's own spelling). Both now take the repository's name in any case, as GitHub does; the tag and file names still have to match exactly.
- **Client builds for clients follow the box's update source:** the box fetched them from the built-in repository even when an admin had turned GitHub off or chosen another repository. A failed fetch goes into the audit trail once, not every hour.
- **CI tested nothing in its test job:** a change in 1.0.14 left the job installing tools and passing. It runs `scripts/check.sh` again; the development build has its own job (each fits its time limit on GitHub's runners); gitleaks' findings in the history were checked (a setting name, the WebSocket standard's sample key, vendored xterm.js) and are listed in `.gitleaksignore`, so a new one still fails. Every job checks the repository out with git itself: GitHub's checkout action makes a SHA-1 repository and cannot fetch this SHA-256 repository's commits. `scripts/lib/test-ci.sh` guards the workflows.
- **Sidebar: one sub-page marked:** after opening a sub-page of another section, the earlier one (for example System → Linux users & SSH) stayed marked beside the current one.
- **Cards stuck on "Loading…":** on a slow box, a page opened before the first status answer (reloading on System or Logs, or a quick click after signing in) ran its loaders without the signed-in user's permissions and never ran them again. The open page now loads again when the permissions arrive.
- **System lists the account may not see:** for a user whose permissions skip a System list (for example Packages or Jobs without the Settings view permission), the list kept "Loading…". It now says the account's permissions don't include it.
- **"Couldn't load this list" on the wrong page:** a load that failed after you moved to another page marked that page's lists as failed and left its own page on "Loading…". The failure now goes to the page the load started on.
- **Client: state of a dropped or closed connection:** after going back to the server list, Help → Check for a newer version stayed enabled with no box to ask, and a pending "take control once encrypted" carried over to the next server. When the link dropped, "You control" and a held pointer stayed while reconnecting, and "Take control on connect" didn't take control again after a reconnect. Both now start from what the box says.
- **Client: no burst of old input after a reconnect:** clicks, typed text and macros made while the link was down were queued and all sent once the box accepted the next connection. They are now dropped.
- **Replaced viewer connections never ended:** when a viewer that had stopped reading was replaced by its own reconnect ("silent for 20 s, place given to a new connection"), the box waited for ever to send it the last close. On a Pi Zero these piled up (14 from one kiosk), each holding its socket, and remote control stayed with the dead connection. Every send to a viewer, the last close included, now has a time limit.
- **Terminal and serial console: a tab that stopped reading:** a send to a browser tab that no longer read (a frozen tab, a link gone one way) waited for ever, and meanwhile the 5-second checks for sign-out, idle and session limits didn't run, so the root shell or console stayed open past them and kept its place. Every send now has a time limit.
- **Kiosk screens and Wi-Fi power saving:** NetworkManager's default power saving made a Pi 3B's Wi-Fi sleep between packets, so the picture stalled and the box dropped the screen every 30 s or so. `scripts/deploy-client.sh --kiosk` now turns it off (as the box's installer does on the box), and `tapkvm-client-kiosk status` warns when it is on.
- **Sign-out left work running:** follow-up polls (backups, security tools, log forwarding, Home Assistant) kept running after signing out; the next one got "signed out" and showed the sign-in again, closing dialogs and moving focus while someone typed. The previous user's SSH keys card also stayed for the next one. Both end at sign-out now.
- **Cards gone after a hiccup:** Settings → Firewall, Power and Virtual media hid their whole card on any error, as if the account had no permission. A timeout or a busy box now shows the error and keeps the card; only a missing permission hides it.
- **Logs → live stopped silently:** after a sign-out or a restart of the box the live list stopped getting events while "live" stayed ticked. It now says when it is reconnecting, and when it stopped for good it unticks "live" and says how to restart it.
- **Preview started on a hidden page:** leaving Live preview right after clicking Start (while the box made the stream token) still started the stream in the background, holding a viewer place until Preview was opened again. It now starts only while Preview is open.
- **Files: quick folder clicks:** clicking one folder and then another before the first list arrived could end on the first folder. The newest click now wins.
- **Client: keys stuck down behind a dialog:** a dialog that opened by itself while you held a key or a mouse button (the box's "Not changed" answer, the update notice) stopped the client's input before the release went out, so the key stayed down on the source. Opening a dialog while in control now lets go of everything first.
- **Live preview froze without a word:** on a link gone one way (a Wi-Fi drop) the picture froze with no message until the browser gave up minutes later, and "Connecting…" could stay for ever. After 20 s with nothing from the box the preview now ends and says why.

## [1.0.14] - 2026-12-14

### Breaking changes
- **New dist/ layout for builders (D142):** builds go to `dist/prod/bin/<platform>/` and `dist/dev/bin/<platform>/` (`linux-armv6`, `linux-armv7`, `linux-aarch64`, `linux-riscv64`, `linux-x86_64`, `windows-x64`, `windows-arm64`; the Linux desktop viewer as `tapkvm-viewer` beside the server), packages to `dist/<variant>/packages/`, one `PLATFORMS.md` and SBOM per variant; `dist/release/<version>/` holds only signed release files. Every build clears its own output first and fails if a target leaves out a binary; `scripts/check.sh` fails on anything in `dist/` outside the layout, so delete old `dist/<target>/` folders once. Release file names are unchanged. `scripts/package.sh all` no longer stops when only some architectures are built, and `cargo xtask bundle` now needs `--binary` and `-o`.

- **Development switches are gone from production builds (D142):** `tapkvm-server serve --simulate-input-drop`, `--simulate-stall`, `--simulate-audio-toggle`, `--simulate-uplink-kbps` and `--dev-http-port` now exist only in builds with the `dev-tools` feature (`build-all.sh --variant dev`, `scripts/dev-server.sh`, the end-to-end test image). A production binary refuses them with a usage error. The Docker test image is now tagged `tapkvm:e2e`.
- **VNC: two connections per address (D142):** one address can no longer take all three VNC slots.

### Fixed

- **Server packages bring awk:** the installer, its steps and the uninstaller run `awk`, which minimal images (openSUSE Tumbleweed) lack; the server `.deb` depends on `mawk | gawk` and the `.rpm` on `gawk`.
- **SOC 2 evidence missed audit events:** the generator stopped reading `lib.rs` at its `mod tests;` line and took the first text argument (often the `-` address) as the action, so `server.stop`, `system.reboot`, `hardening.reapply`, `init.create_admin`, `init.reset_admin`, `wifi.connect` and several `update.*` and `backup.restore_*` events were missing from docs/SOC2-EVIDENCE.md. It now reads the action argument by position and fails on any audit call it can't read.
- Scripts: `build-all.sh --help` started a build instead of printing its options; it and seven more scripts (vendor, deploy, smoke, preflight and its brew step, build-css, check-versions) now print a help that lists every option. The help and error of `tapkvm-server admin user groups` named a command that does not exist; it now points to Clients & users → Permission groups.
- Admin page: the *Full screen*, *Access review (CSV)* and *Send break* buttons had their "?" inside the button, so the browser showed them empty; the "?" is next to them now.
- Adding a client: a name that leaves fewer than 2 letters or digits (only spaces, one letter) is refused with a message about the name, instead of a generic user-name error.
- Files: a new folder's name is one name (no "/", not "." or ".."), trimmed and joined on the server; "a/b" used to create two nested folders.
- Firewall: a rule note with characters the firewall can't keep (brackets, accented letters) is refused with the characters named, instead of being saved changed ("Plex (media)" was saved as "Plex media"). Same for `admin config set firewall.rules`.
- Wi-Fi and hotspot limits are stated in bytes, as they are checked (a network name up to 32 bytes, a password 8–63 bytes; an accented letter counts 2), also by the installer and the deploy script, which counted characters. The session now tells the page the configured password minimum, so dialogs can show the real rule.
- Sign-in: a space before or after the user name (added by a phone keyboard or a paste) no longer makes the sign-in fail as a wrong password; failed tries with and without the space count toward the same lock-out. Saved passwords (SMTP, MQTT) are kept exactly as typed, including spaces at the start or end; only line breaks are refused.
- Restoring a backup: the choice "Keep this device's accounts, second factors and hostname" is sent again. The dialog always sent the other option, so a restore replaced this device's accounts whatever was chosen. Dialogs now read their fields the way a form does (one value per radio group) and focus the first field you can type in.
- Settings → Integrations: a saved SMTP or MQTT password can now be removed (*Remove the saved password*); an empty field still keeps it, also through the API. Addresses need a real host and a port other than 0, e-mail addresses need both parts, and each alert recipient gets one copy. The Home Assistant and audit-forwarding status updates by itself while it is starting or connecting.
- Time settings no longer list the same NTP server or HTTPS time source twice (a router announcing itself, or the same name in other letter case); lists saved with repeats are cleaned once and the clean-up is audited. The NTP list goes to chrony when chrony keeps the time, and Settings → Time says so when no supported NTP client is installed. The list is refreshed on wired and self-managed networks too, and its file is written whole or not at all.
- **Desktop viewer menus:** ticked and current entries (View, Picture size, Stream quality, Mouse type, Mute) show a check mark in a column of their own instead of the blue "selected" fill, which made the text hard to read in the light theme; selected text elsewhere is white on a darker blue (readable in both themes).
- **The system log is saved once per reboot:** a reboot from the admin page saved this boot's journal, then saved it again when systemd stopped the root helper; the stop now skips a save made moments before. The helper's stop timeout (90 s) is set above what its save may take.
- **Kiosk Esc from a keyboard plugged in later:** the full-screen Raspberry Pi player now looks for new keyboards every 2 seconds, so Esc works from one connected after it started; an unplugged keyboard is dropped and read again when it comes back.
- **Storage folders the service can't write are refused at once:** a recordings folder TapKVM's service account can't write (an NFS export squashing root, a folder made by hand) is refused when you start, with the account and what to change (`all_squash,anonuid=<uid>` for NFS), instead of a recording that fails later. Folders TapKVM makes, and its earlier `tapkvm/…` folders, are given to the service account.
- **A network share that stops answering no longer stalls the server:** the recordings and backups pages, starting a recording and preparing a folder reach the folder on a separate thread with a 3 s limit and answer "folder not answering" instead of holding the server's workers (and with them every page and the video).
- **Recordings folder (System → Storage & backup → Recordings):** the "Folder:" line now follows the location and sub-folder as you type, like the backups card; free space is read again on every visit instead of once; "This device" on a wearing system disk shows a note before you start.
- `tapkvm-server admin user add` (and the other places a password is generated) now and then refused its own random password because it happened to contain a short user name; generated passwords now always meet the sign-in rules.
- A start or `init` right after another TapKVM command finished could report "tapkvm-server is running" when a program another part of the server was starting briefly shared the lock; the lock is now waited for up to a second.
- **Stopping a recording right after starting it works (D142):** a Stop that came before the recording was running was lost, and the recording went on.
- **The Pi no longer resets during updates (D142):** turning on the hardware watchdog re-executed systemd under a 15-second watchdog, which reset the Pi Zero mid-update (1.0.12, 1.0.13) and lost the setting. The installer now leaves an active watchdog alone, otherwise writes a 60-second setting safely and asks for one reboot.
- **A power cut during a save no longer loses it (D142):** the save could leave a complete database with an empty checksum, which the next start set aside as damaged, loading the save before it. The checksum is now written and synced first, every rename is synced, an empty or cut-off checksum no longer condemns a good file, and a save cut short after its rename is finished at the next start.
- **Folders too big to check for backups are protected (D142):** the file manager stopped looking for TapKVM backups after 20 000 entries and then allowed the move or delete; it now refuses with a message to use SSH.
- **Wi-Fi requests with bad arguments (D142):** an empty network name or a short password was answered with "NetworkManager is not installed" on systems without it; arguments are now checked first, and nothing runs for a bad request.
- **Full screen on the Pi 3B is stretched again (D142):** the hardware player kept the source's shape (bars) after every start; it now really fills the screen.
- **Esc always leaves full screen (D142):** in the viewer while controlling the source, in the web preview with one press (no longer held), and on the Pi's full-screen player, where Esc now opens the viewer window with its menus.
- **Full-screen key lock after taking control (D142):** in the admin page's full screen, control taken from the full-screen bar now captures keys like Ctrl+W for the source too (before, only control held when full screen opened did, and Ctrl+W closed the tab); releasing control frees them.
- **The viewer window on a Raspberry Pi 3 (D142):** it drew on the processor (wgpu found only a software renderer there, the Pi 3 has no Vulkan) and took every core; it now draws with OpenGL wherever wgpu finds no real graphics chip (`TAPKVM_RENDERER=glow|wgpu` overrides). On a Pi 3B in full screen: about 1.6 cores and 22 fps instead of all four cores.
- **Leaving full screen keeps control taken in the window (D142):** in the viewer and the admin page, only control taken while in full screen is given back when full screen ends.
- **Toolbar tips while controlling (D142):** *Exit full screen*, *Quit* and *Servers* no longer name shortcuts (F, Ctrl+Q, Ctrl+W) that go to the source while you control it.
- **Quit asks while controlling (D142):** with "Ask before closing while controlling a source" on, Quit from the toolbar or the File menu now asks like closing the window does.
- **Removing a device and deleting a group ask first (D142):** like every other delete in the admin page, naming the device (and its user) or the group.
- **An open admin page signs out when idle:** the status, graph, viewer and connected-device updates the page makes every few seconds counted as activity, so the 30-minute idle sign-out never came while a tab was open. They no longer count (header `X-TapKVM-Background: 1`), and a hidden tab stops polling.
- **Nothing of the previous user after signing in again:** after a sign-out (or the idle sign-out) and a new sign-in in the same tab, every page loads again; before, the open page and the dashboard's extra cards kept the previous user's data, and dialogs left open stayed open.
- **Only the buttons you may use:** the dashboard (Rescan input, Restart pipeline, Start recording, Recordings…, Save now, Disconnect) and Clients (Pairing code, Reset password, Disable, Delete, device Rename, Revoke and Remove) hide what your permissions don't allow, as the server refuses it; an operator's dashboard no longer asks for the viewers list every 2 seconds and shows an error, and *Add user* offers the admin role only to someone holding every permission. Changing or deleting a user without `users.manage` now answers 403 before checking that the user exists.
- **Preview after a lost connection:** when the preview's connection closes (server restart, network, being disconnected) the page lets go of remote control as Stop does: keys like F5 and Tab work in the browser again, the touch keys and crosshair go, pointer lock and the gamepad stop, and the reason stays over the picture.
- **Status updates no longer pile up:** on a slow board the dashboard's 2-second status request could take longer than 2 seconds, so requests stacked up and an older answer could overwrite a newer one; the page now waits for the answer before asking again and ignores answers that come back out of order.
- **Reset password and Disable ask first (Clients → Users):** both acted on one click; they now ask in the page's dialog, and the new-password dialog says how many admin-page sessions were signed out instead of claiming existing sessions keep working.
- **Wi-Fi setup page:** *Connect* can't be sent twice while it is sending, a failed join shows its error and the network list again once you rejoin the hotspot (the page keeps asking every 5 s), the network name is checked in the page instead of the browser's pop-up, and the page no longer receives the names of saved networks or the box's addresses before anyone signs in.
- **Dashboard recording button:** it is disabled while its request runs and takes its label from the answer, so a double click no longer starts and stops at once and the label no longer flips back for a moment.
- **Dashboard words:** *Save now* and the database line name the detected system disk (SD card, eMMC, SSD, hard disk) instead of always "SD card", the backup reminder points to System → Storage & backup, the Network card says "No Wi-Fi on this device" where there is none, and the sign-in code box's hint starts over on each attempt. Every "System → …" and "Settings → …" in the page names a sub-page that exists.
- **Preview details:** after picking Stretch, Fit or Fill the list lets go of the keyboard, so the next keys go to the source instead of changing the choice; *Snapshot* stays off until the first picture has arrived (it saved an empty image before).
- **Kiosk: no silent dead end (D142):** `tapkvm-viewer-kiosk enable` and `status`, and the player itself, say when the keyboards can't be read (so Esc can't leave the hardware player) and how to fix it; `enable <box>` keeps other settings in `viewer-kiosk.env`.
- **Nothing lost at a reboot (D142):** *Reboot device* and *Restart service* now write the request to the audit trail and save the database and event log to the SD card before asking for it, and refuse with the reason if the card can't be written. A reboot or shutdown from anywhere (`reboot` over SSH included) records why the server stopped, saves again, copies this boot's system journal to the card when it is kept in RAM (`/var/lib/tapkvm/system-log/`), and syncs the disks.
- **Muted said once in full screen (D142):** the viewer showed "Muted" over the picture as well as in the status line; the note over the picture is now only for a window with the status bar hidden.
- **The server could freeze when systemd was slow to read (D142):** its watchdog pings waited on a full notification socket, holding every worker; it then couldn't even stop. Pings no longer wait.
- **A stop during start-up is clean (D142):** a stop request in the first moments after start could end the server without saving; it is now caught as soon as the server starts.
- **Default-password check on Arch (D142):** the security check needs perl, which a minimal Arch system doesn't have; the installer now installs it there and on openSUSE.
- **Backups at first use (D142):** a scheduled and a manual backup at the same first moment could make two device keys, leaving one backup that couldn't be opened.
- **Hardening applied twice (D142):** the login banner and strict umask kept TapKVM's own text as the "original" to restore.
- **USB keyboard/mouse status (D142):** "USB cable to the HDMI source not connected" showed with the cable in when the source had switched its port off (after the box restarted); the message now says to replug the cable or restart the source.
- **Diagnostics download asks for the code first:** *Download diagnostics* (System → Maintenance) and *Diagnostics bundle* (Logs & audit) need elevation; they now ask for the authenticator code or password before the download starts, instead of saving an error page.
- **Settings and Security checks show only what you may change:** Wi-Fi scan, join and forget, the hotspot, video quality, HDMI mode, audio, remote control, *End current control session* and the Lynis schedules are hidden from users without the permission the server asks for (the Lynis schedules need `security.manage`, as on the server; a refused change puts the old choice back). *Sign out* in the session list shows only on your own sign-ins and, with `devices.manage` or `users.manage`, on others. *Logs & audit* opens the tab you may read. Saving storage settings that move the system log says that this needs `system.manage` before sending anything.
- **Firewall rules from another source are kept:** opening a port that already had a rule (Settings → Network → Firewall) dropped the rule for that port from every other source; now only a rule for the same port, protocol and source is replaced, and the page asks first.
- **Storage values set by hand come back after Automatic:** unticking *Automatic* (Settings → Device → Storage) filled the form with the recommended values, so saving lost what you had set; the form now gets your own values back.
- **Logs & audit → Events → Load older misses nothing:** events written in the same millisecond as the last one shown were skipped by *Load older*; the page now continues from the last event itself (`before=<time>:<id>`).
- **Logs & audit says when it can't load:** a failure loading the events or checking the audit chain left the page blank; it now shows the error like every other page.
- **One Lynis poll at a time:** while a scan ran, each visit to Security checks → Lynis started another 15-second follow-up, and they kept running after leaving the page; now there is one, and it stops when you leave or sign out.
- **Accept-risk reasons:** the page and the server now count the reason for an accepted Lynis risk the same way, in characters (before, the server counted bytes, so 300 accented letters were refused), and a line break becomes a space instead of a refusal. The reason is one line, and a wrong length is said under the field.
- **Security checks honour accepted risks:** the Lynis check counted warnings you had accepted as known risks as open; it now counts only open ones and says how many are accepted ("1 warning(s), 1 accepted").
- **The hotspot name can go back to the default:** the label said an empty name meant the default, but an empty name kept the saved one. Settings → Network → Setup hotspot now says that empty keeps the current name and has *Reset to default* (API: `reset_ssid`).
- **Hotspot password typed twice:** Settings → Network → Setup hotspot asks for the new password twice and says under the field when they differ or the length is wrong; while the hotspot is running it asks first, since devices on it must join again.
- **New recovery codes ask first:** *New recovery codes* (Settings → Security) made new codes at once, and the old ones stopped working; it now asks first.
- **Files: uploading several files goes on after a failure:** one file that failed stopped the rest, and the file picker kept its selection; each failure is now shown with its file name, the next file goes on, and the folder is listed again at the end.
- **Files: overwriting uploads the file once:** uploading over an existing name sent the whole file, waited for the refusal, asked, and sent it again; the page now asks first (it knows the folder's names) and sends it once.
- **Log and audit searches never show stale results:** typing in the search box or changing the level could show an older answer that arrived last (or both, one after the other); only the newest answer is shown now.
- **Video settings: a bad value changes nothing:** a save with one value out of range (for example the uplink budget) was refused after the fields before it had already been written; every value is now checked first.
- **Firewall asks for the code only when needed:** every firewall change asked for the authenticator code or password, even while the page was already unlocked; it now asks only when the unlock is missing or about to end.
- **Run scan shows the new report:** after viewing an older scan (Security checks → Lynis → *View*), *Run scan* kept showing that older report when the new scan finished; a scan started from the page now ends on its own report.
- **fail2ban limits checked on the page:** Security checks → fail2ban → Limits now says under the form which value is out of range (the same limits as the server) instead of the browser's own pop-up.
- **Jobs and automations offer only what you may change (System → Jobs, System → Automations):** a schedule or switch is shown to those the server lets change it (most job schedules are security settings: security.manage and your authenticator code), Run now to those with the job's own permission, and a refused change puts the saved value back instead of showing one that was never saved.
- **Run now on a restart job asks first (System → Jobs):** *Restart the device every day/week* restarted the device at one click; it now asks in the page's own dialog with an "I understand" box, like *Reboot device*.
- **Restart jobs save first (System → Jobs):** *Restart the device every day/week* now saves the event log and database to the system disk before restarting, as *Reboot device* does; a scheduled restart whose save fails doesn't restart and shows as failed with the reason, and *Run now* asks you to accept the risk.
- **When a restart job really runs (System → Jobs):** *Next* for *Restart the device every day/week* now shows the moment the scheduler will restart (the next 03:00 to 05:00 window, up to 3 h before a full period is up) instead of a full period after the last one.
- **A backup made by hand no longer moves the scheduled one (System → Storage & backup → Backups):** *Back up now* pushed the next scheduled backup a full day or week away; the schedule, *Last scheduled backup* and the Jobs page's *Next* now count only scheduled backups.
- **Scheduled jobs and backups under clock jumps:** a clock set forward or back (an hour, a day, or a year ahead and then corrected) could run a job or a scheduled backup again within minutes, or restart the device twice in one night; the scheduler now counts the time since a run it made itself on a clock that can't jump. Scheduled backups also wait while the clock is untrusted, like the other jobs.
- **No recordings or backups into an unmounted share or drive (System → Storage & backup):** a share or USB drive that wasn't mounted left an empty folder on the system disk, which recordings and backups then filled (and starting a recording asked the disk-wear question about it); recording, the backup schedule and the root helper now refuse with "<name> is not mounted" and create nothing. A share must also be one set up under *Network shares*.
- **Removing a share in use (System → Storage & backup → Network shares):** a share recordings or scheduled backups go to, or a recording is writing to, can't be removed any more (as for USB drives); a share that doesn't unmount (busy) is kept with its settings and password instead of being left mounted with nothing describing it.
- **Operators can pick where to record (System → Storage & backup → Recordings):** the storage locations needed *See settings*, so an Operator (who may record) saw no places and Start failed; they are now listed for anyone who may record, and when none can be listed Start is off and says why.
- **needrestart runs once at a time (System → Restarts):** every visitor of the page or the dashboard started its own scan of all processes as root (up to two minutes each); callers at the same moment now share one scan, a check within a minute reuses the last result, and the kept result is never read half-written.
- **Deleting a recording asks first (System → Storage & backup → Recordings):** *Delete* removed the file at one click; it now asks in the page's dialog. Start, Stop, Watch, Download and Delete show only for those who may manage recordings.
- **One follow-up at a time on System → Jobs and the bug check (Terminal & packages):** each Run now and each visit while a bug check ran started its own repeating reload, which kept going after leaving the page; there is now one, only while something runs on the System page, and it stops when you leave or sign out.
- **The System page opens without asking for your code:** opening System asked for the authenticator code at once (for the Linux users) and the update card waited for that; each card now loads on its own and only what you may read is asked for, and *Linux users & SSH* shows *Unlock to show Linux users* until you unlock.
- **Linux users & SSH:** clicking a user's row shows their SSH keys again (only the *Keys* button did), and deleting the user whose keys are shown closes the keys card instead of leaving their old keys on screen.
- **System controls follow your permissions:** *Add Linux user*, the user rows' buttons, SSH keys and the SSH server form now show only with the SSH permission, as the server already required.

### Security

- Alerts, remote syslog and audit forwarding to an unencrypted destination (`http://`, UDP syslog, `udp://`, `tcp://`) now ask the admin to accept the risk (`forward.cleartext`, audited) when the destination is set. A new test checks that no secret setting comes back from any GET route or lands in the audit trail or log.
- **Refused connections no longer flood the audit trail (D142):** a VNC or Remote Desktop connection refused before sign-in (outside address, no free slot) was logged every time; now once per address in each 10 minutes, with how many were left out, and outside addresses count towards the sign-in limiter.
- **Secure defaults listed (D142):** `docs/SECURITY.md` § Secure defaults.
- **Audit CSV safe in spreadsheets:** in *Download audit (CSV)* a field starting with `=`, `+`, `-`, `@`, a tab or CR (a user name typed at sign-in, for example) now gets a leading `'`, so a spreadsheet shows it as text instead of running it as a formula (the access review CSV already did this).

### Added
- Docs check: a script option written in the docs must exist in that script and be listed in its `--help`, and the version named in README and HANDOVER must match the release.
- **View files in the page:** *Files* has a *View* button for text and logs (in 1 MiB parts), pictures, PDFs and videos, and recordings have *Watch* (also while being written). Byte ranges let the player skip through; web pages and SVG are only shown as text, and every answer is sandboxed. API: `GET /api/files/view?path=` (elevated, `files.read`, audited `file.view`), `GET /api/recording/view?name=`.
- **Hardware from real probes (D142):** the USB device controller, capture device, H.264 encoder, sound card and access-point Wi-Fi are now found by probing the machine (at start-up, on kernel device events, every minute and when a settings page opens), not guessed from the board profile, which only chooses defaults. A missing one shows "Not available on this hardware: <reason>" on its card instead of failing later; turning the USB keyboard/mouse on without a controller answers `missing_hardware` with the reason. A device plugged in later is seen without a restart. API: `GET /api/capabilities`.
- **Accepted risks instead of hard refusals (D142):** recordings on an SD card, eMMC or unknown system disk, more than 100 MB of recordings in memory, a weak password, an older update package, updating a .deb/.rpm install from the admin page, a reboot after a failed save, and video beyond the board's limits now ask first: the page shows what can go wrong and goes ahead once you tick "I understand the risk". Each acceptance is in the audit trail; the lasting ones are listed under Settings → Security → Accepted risks with a Reset button. API: 409 `risk_required`, `risk_ack`, `GET /api/risk`, `POST /api/risk/reset`. The password length limits, lock-out guards and the other safety refusals stay as they were.

- **Release checks (D142):** one version in every place (`scripts/lib/check-versions.sh`, `cargo xtask pkg-info`), LICENSE and third-party notices in every package, no `dbg!`/`todo!`/`unimplemented!` in sources; shell scripts pass shellcheck; CI gains a coverage gate, a pinned fuzzing toolchain, a pinned gitleaks checksum and time limits.
- **Every supported distribution tested (D142):** Debian 13 and 12, Ubuntu 26.04 and 24.04, Fedora 44, Rocky 9, AlmaLinux 9 and 10, openSUSE Leap 15.6 and Tumbleweed, and Arch, each in a container: the unit tests on the installer's packages, our package installed and removed, the upgrade from the previous release, the installer's package step (`scripts/test-distros.sh`, `scripts/check.sh --distros`, CI's `distros` matrix). `docs/PLATFORMS.md` says what is tested where. Tests no longer pass by skipping a missing tool.
- **Force the HDMI input mode (D142):** Settings → Video → *Force this mode* offers the source only the chosen resolution, like a one-mode dummy plug, for sources that pick another listed mode.
- **Full screen keeps one bar (D142):** the viewer keeps its menu, toolbar (with Exit full screen and Quit) and status line in one bar instead of a second bar that hid after 10 s; the web preview's bar stays too.
- **Docs:** install and update per platform (USER-GUIDE § 18), troubleshooting for update resets, database recovery and the USB port.
- **Hidden Wi-Fi networks:** Settings → Network → Wi-Fi → *Other network…* joins a network that doesn't broadcast its name (*Hidden network*), with nmcli and with the profile file the password goes into (API: `hidden` on `POST /api/wifi/connect`).

### Changed

- **README rewritten:** features, supported boards and systems, quick start, the quality numbers of this release (tests, coverage, end-to-end, distributions), security reports and licenses.
- **Enterprise Linux and openSUSE profiles say `packages-tested`:** they are tested in containers like Debian, Ubuntu, Fedora and Arch (`scripts/test-distros.sh`), and a test now keeps every container-tested profile at `packages-tested` or better.
- **Session idle test without sleeps:** the web-session idle test runs on a test clock that stands still until moved, so a busy machine can no longer push a check across the limit; it now also checks the limit exactly.
- **No skipped tests:** the HTTPS clock test (`timefix::live_https_time`) is no longer ignored. With the network up it asks the default sources; without it, it runs the same check (curl, the `Date` header, the unverified retry) against a local HTTPS server two minutes ahead.
- Coverage gate: `scripts/check.sh --coverage` (and CI) now fail below 93 % of lines (was 90 %); 1.0.14 measures 93.8 %.
- Documentation: every guide checked against the code for 1.0.14: real page names (Tab → Sub-page → Card), recordings on the system disk after the wear question, installer options, app sign-ins 1–365 days (90 by default), hardware capability notes, viewer menus, test suites and the e2e steps, and a devlog for the day.
- fail2ban: turning it on also writes a short /etc/fail2ban/jail.local (comments only, not a copy of jail.conf) if there is none, which satisfies Lynis' DEB-0880 suggestion; an existing jail.local is never replaced. The daily hardening job puts it back if it goes missing (on devices where fail2ban is already on, the first run adds it and restarts fail2ban once). If Lynis still lists the suggestion while TapKVM's jail file is in place, Security checks lists it under Findings → *Handled by TapKVM*, with the reason, and doesn't count it.
- `POST /api/kvm` takes `null` for a number (mouse speed and step, USB current, typing pause, keep-awake) to put its default back; the page can send an empty field as "default" instead of guessing a value.
- **Sign-in and password managers:** the sign-in name is a real user-name field again, so Chrome offers the saved TapKVM login there instead of your e-mail address, and it no longer fills the saved login into the Wi-Fi, hotspot, mail, MQTT, share or key fields. No field outside the sign-in form looks like a name or e-mail address to autofill.
- **Passwords you set are checked before they are sent:** Change password, Add user, the Linux user and key passphrase dialogs and the recovery passphrase ask for the new one twice and have a *Show* box; Wi-Fi, hotspot, SMTP, MQTT and share passwords have a *Show* box. The rule shown for a web-account password is the device's (*Settings → Security → Sign-in rules → Shortest password*), not a fixed 8.
- **Fields say their limits and check them as you go:** Wi-Fi names and passwords count bytes and say so; *Add a client* shows the user name the name becomes; a new folder is one name; the Wake-on-LAN address, broadcast address, macro name, backup and recording sub-folders, update repository and network share fields are checked with the server's rules; the share dialog offers only the protocol versions of its type and hides the SMB fields for NFS; two services on one port are named before saving. Every field has a label you can click, and phones no longer capitalise or correct addresses, paths and names.
- **Remote control numbers:** the keep-awake, typing pause, mouse speed and USB current fields take any value the device takes (45 s, 333 mA, 0.15), an empty field means the default (shown in the field), and switching the board's power no longer overwrites a current you typed.
- **Help on touch screens:** explanations that were only tooltips (picture scaling, full screen, held keys, access review, serial break) are also behind a "?", and the reason the preview's audio box is off is shown beside it.
- **Forms say what is wrong under the field:** the admin page's dialogs and the Wi-Fi setup page check their fields themselves and show each problem in red under the field ("Required", "At most 3600", "At least 8 characters"), with the first one focused, instead of the browser's grey pop-ups. The setup page uses the same dialogs and notices as the admin page: a failed join opens a dialog with the reason instead of a red line above the form.
- **Help text in the admin page:** each help line is about one sentence; the detail is behind a small "?" next to it (works on touch screens too). The backup and recording folder inputs, the client name and note, and the module filter have labels you can see, and the number fields show their unit.

- **Help text says what happens:** the admin page, its dialogs, the security checks' advice, the server's messages and `admin config show` name places as they are on the page (*Tab → Sub-page → Card*: e.g. *System → Maintenance → Update TapKVM*, *Settings → Network → Setup hotspot*, *Settings → Remote control → Power*), call the system disk the system disk instead of "the SD card", give defaults and ranges where they were missing (the upload budget for all viewers, sign-in session times, the recording's stop time), and drop decision numbers, em dashes and "very serious". The unlock dialog says how long elevation lasts as set, not always 20 minutes. The full-screen button is *Full screen* / *Exit full screen* in the admin page and the viewer alike.
- **Help text is checked:** a test reads every text a person sees (pages, scripts, server messages, settings' help) and fails on filler words, em dashes, "SD card" for the system disk, decision numbers, a "?" that repeats its line, and a "Page → Section" reference that doesn't name a real tab, sub-page and card; the same check covers the docs. The e2e suite checks the page and the security checks' texts too.

### Not yet done (needs the owner or hardware)

- **Publishing on GitHub:** push the repository, turn on branch protection (CI's checks required), private vulnerability reporting, secret scanning and push protection, and add the release key as the secret `TAPKVM_RELEASE_KEY_B64`. CI has never run on a remote; it was checked locally (YAML, shellcheck of every step and script; actionlint and act were not installed).
- **macOS:** `scripts/build-macos.sh` has never run; signing and notarization need an Apple Developer account.
- **Windows:** the `.exe` files are not Authenticode-signed (needs a code-signing certificate).
- **Real hardware not yet tried:** TPM 2.0 sealing and a real hardware clock (D135), boards other than the Pi Zero W and Pi 3B, sound end to end over the C790's I2S.
- **The DVR as the source:** keyboard and mouse (relative mode and its scale, the pattern-lock drag) not yet checked by hand.
- **Home Assistant:** RTSP and MQTT are tested against local servers, not against a real Home Assistant.
- **A Mac as the HDMI source:** the EDID that looks like a real monitor (B9) waits for a test with a Mac; until then "Force this mode" (Settings → Video) offers one mode only.

## [1.0.13] - 2026-12-13

### Security

- **No default setup hotspot password (D141):** a first install without a chosen password makes a random 16-character one for the device, shows it once in the installer's summary and keeps it root-only in `/etc/tapkvm/hotspot.psk`; the root helper does the same if the file is ever missing. The password every device used to ship with is only recognised by the security check, which asks for it to be changed.
- **An interrupted TPM binding is finished, not locked (D141):** a power cut after the sealed key was written but before its record left the key file in place; the device then failed closed. Now the key file is bound again and the stale sealed key kept aside (`secrets.key.tpm.stale-<time>`, audit `security.tpm_stale_blob`); a stale key that differs from the key file still fails closed.
- **Attribution check (D141):** more assistant names; two that are also people's names only count in a tool context or an attribution line.

### Added

- **Tests (D141):** the command line's `init` and `factory-reset`, signed-package staging (unknown signer, older version, missing or broken binary), the install channel, and the update and firewall pages against a fake root helper.

### Changed

- **`build-all.sh` checks its output (D141):** every folder it was meant to fill, the Linux desktop viewers included, must hold binaries from this run and this version, or the build fails.

## [1.0.12] - 2026-12-13

### Added

- **Factory resets are recorded first (D140):** a last audit entry, the whole trail saved next to the database (kept by the reset) and sent to the audit collector before anything is deleted. TPM commands give up after 20 s. The attribution check also covers file names and more tool names.
- **Attribution check (D139):** `scripts/check.sh`, CI and a `commit-msg` hook refuse tool or assistant attribution in any tracked file, commit message, author or tag.
- **Updates from the project's repository without setup (D138):** builds name their GitHub repository (`PROJECT_REPO` in `packaging/project.env`, or `TAPKVM_REPO`; CI uses its own), and devices look there for signed releases unless an admin chose another repository or typed `off`. Installing by itself stays off.

### Fixed

- **A damaged TPM binding record no longer replaces the device key (D140):** if `tpm-bound.json` was damaged, or deleted while `secrets.key.tpm` remained, the server made a new key and overwrote the sealed one, losing every encrypted secret. It now fails closed (recovery required) and leaves both files untouched.
- **The service is never locked out of a TPM it can't open (D140):** a root command (`admin`, `init`) could seal the key to a TPM that the `tapkvm` account couldn't open, so the service started locked. Only `serve` seals the key now, and installs and upgrades give the account the TPM (group `tss`, a udev rule).
- **Required authenticator with a locked device key (D140):** sign-in failed with a server error. Recovery codes now work, and the error says how to recover (`device_key_locked`).
- **Pointer positions while the picture has no size (D137):** a pointer event on the preview before it was laid out (as full screen opens) produced "not a number" positions, sent as `null`. They are 0 now. Found by a property test of the page's pointer mapping.
- **Board bitrate limits are a ceiling (D137):** scaling the quality levels to a board's top bitrate rounded to the nearest 100 kbit/s, so a limit that is not a round hundred could be exceeded by up to 50 kbit/s. Levels are now kept at or below the limit. Found by a property test over random sources and limits.
- **Saving the GitHub update source (D138):** the Update card refused every repository ("no validation rule github_repo"); it is accepted now.
- **Scheduled restarts after the clock was corrected (D137):** a daily or weekly restart recorded while the clock was ahead stopped until real time caught up (a clock a year ahead: no restarts for a year). It now runs in the next quiet hours, as the other scheduled jobs already did.
- **An empty database file no longer wins over a good previous one (D137):** a 0-byte `tapkvm.db` without its checksum file was loaded as an empty database, ignoring the intact `tapkvm.db.prev`, which the next save then replaced (accounts and audit trail lost). A file without TapKVM's tables is now treated as damaged and set aside, and the previous generation is loaded.
- **Uninstalling without systemd (D137):** `scripts/uninstall.sh` stopped right after "Stopping and removing the services" where `systemctl` doesn't exist (a chroot, a container); it now finishes and removes everything it should.
- **Remote Desktop input with a too-short length (D137):** a crafted fast-path input packet underflowed the length in the IronRDP decoder (found by a new fuzz test; release builds rejected it after wrapping, builds with overflow checks panicked). The vendored `ironrdp-pdu` checks it now.

### Security

- **Updates from GitHub only download from the release itself (D137):** a package URL in GitHub's answer only had to start with the repository's download folder; with `..` in it, curl would have fetched another repository's package (still refused unless signed with the release key). Only the exact `…/releases/download/<tag>/<name>` URL counts now.
- **Encrypted backups are out of the file manager's reach again (D137):** since backups are encrypted (`.tapkvmbak`, D107), the file manager no longer recognised them in the owner's backup folder and let them be opened, renamed or deleted there, outside the backup page's own rules and audit. They are protected like the older `.tar.gz` backups.
- **Backups on a shared drive can't be swapped for a link (D137):** downloading or restoring a backup from the list checked that the file was not a link, then opened it again by name; someone who can write to that folder (a network share, a USB drive) could swap it for a link in between and have the root helper read another file. The file is now opened without following links and checked on the open handle.
- **Open Remote Desktop and VNC sessions follow "Require an authenticator" (D137):** a session opened before the rule was turned on kept full control; it now ends within one check (seconds) for an account without an authenticator, as serious actions already stop in the admin page.
- **Sign-in limits held against parallel guesses (D137):** the limit of 10 wrong passwords per name and 20 per address was checked before waiting for a password-check slot, so a burst of parallel attempts all passed it and were then checked one after another (60 of 60 in the new test; hundreds per burst on a fast PC). The limit is now asked again once an attempt holds a slot.
- **An authenticator code works once, also when sent twice at once (D137):** the "already used" step was read and written in two steps, so the same code sent in parallel could sign in several times (5 of 16 in the new test). The step is now claimed in one database statement.
- **Required authenticators on every way in (D137):** with Settings → Security → Sign-in rules → "Require an authenticator", an administrator without one could still sign in over Remote Desktop or VNC, get an app token by signing in or pairing, and take remote control from the app. All of these now refuse (audited) until an authenticator is set up; watching stays possible.
- **Authenticator secrets encrypted at rest (D135):** TOTP secrets in the database are encrypted with a device key (AES-256-GCM, bound to their account); older databases are converted at the first start. The encrypted backup carries the key.
- **Require an authenticator (D135):** Settings → Security → Sign-in rules can require one for every account that can make serious changes. Those without can still sign in and set it up, but make no serious change until they have, and nobody can turn theirs off while the rule is on.
- **Password rules (D135):** a configurable shortest length (8–64; the security checks ask for 12), and common passwords, board defaults (raspberry, orangepi…), passwords containing the user name and runs like 12345678 are refused everywhere a password is set.
- **TPM 2.0 (D135):** with a TPM the device key is sealed in it, so a copy of the SD card or disk is useless on other hardware. If the TPM is later removed, swapped or cleared, the secrets stay locked with a clear "recovery required" message (never a quiet fall-back); recover by putting it back, restoring an encrypted backup, or `tapkvm-server factory-reset`. Without a TPM nothing changes and nothing warns.
- **Hardware clocks (D135):** a battery-backed clock (Pi 5, PCs, DS3231/PCF8523 modules) is found and used: the time stays trusted while offline and the network time is written back to it. A clock that later disappears or loses its time is reported on the dashboard, in health, the security checks and the audit trail; `tapkvm-server hardware forget rtc` clears it after removing it on purpose.
- **Hardware trust card (D135):** Settings → Security shows the TPM, the device key, the hardware clock and the CPU's crypto instructions; `GET /api/hardware-trust`, and the health API carries the same.
- **Root helper sandbox (D135):** `tapkvm-netd` gets the systemd restrictions none of its jobs needs; the unit file lists the stronger ones left off and why.
- **Build pipeline (D135):** every GitHub Action pinned to a full commit, the token read-only by default, CodeQL (Rust, JavaScript, workflows) and a secret scan on every push, `SHA256SUMS-desktop` signed with the release key, and build provenance for every published file.
- **Vulnerability reports (D135):** `SECURITY.md` explains private reporting and the response times; `docs/SOC2-EVIDENCE.md` maps each SOC 2 criterion to its code, tests, security checks and audit events, generated from the source.
- **Clear refusals on other systems (D136):** where systemd, NetworkManager or GNU tar is missing, the jobs that need them say so in one sentence instead of failing halfway; `tapkvm-server os runtime`, the Hardware trust card and a security check show what the system lacks. Fedora, Enterprise Linux and openSUSE installs now get `restorecon` (SELinux labels for SSH keys and settings files).
- **Encoder crashes leave no core dump (D136):** a GStreamer plugin that crashes (the experimental Vulkan encoder does at the end of a stream) can't write the picture it held to disk; the log names the signal, and the software fallback takes over as before.
- **Untested board profiles say so (D136):** the dashboard shows whether this board's profile was tested on the hardware, or written from documentation with how many values are unverified; `boards/README.md` explains how to verify one.
- **Panics on bad input removed (D135):** a Lynis release tag that isn't a version number, an odd Home Assistant discovery payload and a Remote Desktop surface race are errors now, not crashes.

## [1.0.11] - 2026-12-13

### Added

- **Full-screen bar (D133):** in the viewer and the admin page, a bar appears at the top in full screen (move the pointer to the top edge, or touch the top of the screen) with Take control / Release control, the picture mode, Exit full screen and (in the viewer) Quit. It hides after 10 seconds. The admin page offers full screen even while you only watch.
- **Watch first, control from the bar (D133):** a full-screen screen starts watching only; Take control on the bar takes it, and leaving full screen gives it back.
- **More HDMI-in modes (D133):** 1600×900, 1440×900, 1280×1024, 1280×960, 1280×800, 1024×768 and 800×600 at 60 Hz can be the preferred mode, so computers and DVRs send their own size. Every mode in the list says its shape (16:9, 16:10, 5:4, 4:3).
- **Recommended limits per board (D133):** board profiles can say a top bitrate (`max_bitrate_kbps`) and frame rate (`max_fps`); the quality levels scale to them. Pi Zero W 2.5 Mbit/s, Zero 2 W 4, Pi 3 5; faster boards unchanged. This cuts the Pi Zero W's CPU load and heat.
- **Updates from GitHub releases (D133):** System → Update can be given the project's GitHub repository (off until set). A daily job looks for a newer release; "Download and install" (or automatic installs, off by default) fetches the package for this device and installs it with exactly the checks an uploaded package gets.
- **Scheduled device restarts (D133):** daily and weekly restart jobs, both off by default, between 03:00 and 05:00 local time and never within an hour of starting.
- **Every version change on the Update card (D133):** installs over SSH, from a `.deb`/`.rpm` or an update package are recorded at start (audit `version.installed`) and listed with how they were installed.
- **19 more board profiles (D134):** Orange Pi 5, 5 Plus (built-in HDMI input), 5 Pro, 3B and Zero 3; Radxa ZERO 3W/3E, ROCK 5A and 5C; Libre Computer Le Potato / Sweet Potato; NVIDIA Jetson Orin Nano; BeagleBone Black and BeagleY-AI; ODROID-C4 and N2/N2+; Khadas VIM3; NanoPi R6S; StarFive VisionFive 2; Raspberry Pi 400 and 500. All marked untested until someone reports.
- **Power wiring per board (D134):** each line (power button, reset button, power LED) has its own GPIO chip, chosen by label so it survives reboots; the LED line can have a pull-up or pull-down; the settings show each line's name and warn when something else uses it; "Read the LED now" tests the LED before saving; "Use board defaults" fills in the pins the board's profile suggests.
- **The header serial port of the board (D134)** is shown under Remote control for keyboard/mouse adapters; adapters work on every SoC's serial port names.
- **Capture device `auto` (D134):** TapKVM finds the capture node among the board's codec and ISP nodes, and recognises a TC358743 on any CSI receiver.
- **USB grabbers with raw video (YUYV/NV12) and their own sound (D134).**
- **Hardware decoders on more full-screen screens (D134):** Rockchip, stateless V4L2 (mainline Rockchip/Allwinner), Jetson and Intel/AMD.
- **Uninstall script (D134):** `sudo scripts/uninstall.sh` removes TapKVM and keeps the data; `--purge` deletes it too.
- **Hardware watchdog on boards (D134):** a board that hangs restarts by itself after 15 s.
- **Icons (D133):** the Windows viewer and server `.exe` files carry their icons, the server has its own, and the Linux viewer packages install a menu icon.

### Changed

- **Pictures are stretched to the window by default (D133)** in the viewer, the full-screen screen and the admin page; Fit and Fill are one click away. The mouse follows the picture in every mode.
- **Quit really quits a full-screen screen (D133):** the screen service restarts only after a failure (systemd `Restart=on-failure`, launchd, the Windows supervisor), so `systemctl --user restart tapkvm-viewer` and crashes still bring it back.
- **Menu sections open and close with a tap (D133)** on phones and desktops; only sub-pages navigate.
- **Tables on phones (D133):** every table in the admin page shows each row as a small card with the column headings as labels, instead of scrolling sideways (checked on every page at phone and tablet width).
- **Taking control on the unencrypted video link (D62) reconnects encrypted first (D133);** control never goes over the plain link.
- **Smoother sound over Wi-Fi (D134):** the viewer and the browser preview buffer sound adaptively (60 ms, more after a dropout, less on a calm link) and fade over every gap instead of clicking; the hardware players buffer 150 ms and conceal lost packets.
- **Sound controls follow the box (D134):** while HDMI sound is off on the box or nothing is connected, the preview's audio box, the viewer's volume and mute, and its "Play this server's sound" show off and can't be used; your choice comes back with the sound.
- **Installs remember their options (D134)** (`/etc/tapkvm/install.env`): updates no longer undo `--no-usb-gadget`, `--pi5-port` or `--no-zsh`, and never switch the network to NetworkManager unattended.
- **The installer on other systems (D134):** opens the admin page in firewalld or ufw when one runs (Fedora, Enterprise Linux, openSUSE); full upgrades on Arch; refuses openSUSE MicroOS; recognises chronyd/ntpd and wicked; needs a running systemd; protects only SD cards and eMMC (journal, `/tmp`, swap stay on an SSD); leaves an existing RAM `/tmp`; sets zsh once per local account.
- **Updates (D134):** refused on .deb/.rpm installs (update with apt or dnf; the Update card says how TapKVM was installed); an update package must match the CPU exactly; a GitHub release that failed is not retried automatically; pre-releases sort before their release.
- **Packages (D134):** the armhf viewer refuses the ARMv6 Pi Zero W / Pi 1; rpm dependencies openSUSE can satisfy; upgrades bring new update keys and service units; removal disables the services; release bundles include the viewer packages.
- **Board matching uses the CPU type too (D134);** CPU temperature comes from the CPU's own sensor; the Wi-Fi interface is found by itself (`wifi_iface = "auto"`).

### Removed

- **Restoring the old plain `.tar.gz` backups (D133).** Only encrypted `.tapkvmbak` backups are restored.

### Fixed

- **Half the picture missing on the full-screen screen (D133):** the hardware player now restarts when the stream changes picture size (a quality change), instead of showing part of the new frame.
- **The viewer started with `--fullscreen` did not know it was full screen (D133),** so its full-screen controls were missing.
- **The diagnostics bundle never contained the boot settings (D134);** it now collects them on every board.
- **The Rock 5B's HDMI-in module had the wrong name (D134)** (`synopsys_hdmirx`).
- **The board's 1080p frame-rate limit was ignored (D134).**
- **Pi-only encoder settings were used with other boards' V4L2 encoders (D134).**

- **"Server full" after a network drop (D132):** a viewer whose network dropped stayed counted for minutes, so after a few Wi-Fi drops an app could be refused by its own dead connections. The box now gives up on a viewer that stops reading within seconds, and an app that reconnects takes the place of its own silent connections.

## [1.0.10] - 2026-12-12

### Fixed

- **A viewer test could fail by chance:** the viewer's interface tests shared one settings file and ran side by side. They now take turns.
- **Audit trail table:** the time, actor, address and action columns were squeezed and broke in the middle of words while the result column took the spare width. Short columns now stay on one line, the target column takes the room, and table headings no longer wrap anywhere in the admin page.

## [1.0.9] - 2026-12-12

Version 1.0.8 was prepared but never released; its changes are part of this version.

### Added

- **`tapkvm-viewer` packages (D131):** the desktop viewer for Linux is now also a `.deb` and an `.rpm` (x64, ARM64, ARMv7), with a menu entry. The program is installed as `tapkvm-viewer`, beside the command-line `tapkvm-client`.
- **A screen that only shows the box (D131):** `tapkvm-viewer-kiosk enable` plays full-screen whenever the desktop runs, with the board's hardware decoder, and starts again within seconds if it stops. It falls back to the software viewer when hardware decoding fails three times. `scripts/deploy-viewer.sh <user>@<viewer> --box <user>@<box> --kiosk` sets up a Raspberry Pi 3B and up, or a Linux PC, from this computer.
- **The same on Windows and macOS (D131):** `tapkvm-client kiosk enable` (also `disable`, `status`) plays full-screen whenever you are signed in and starts the viewer again if it stops.
- **`scripts/build-macos.sh --check`:** says whether a Mac has everything the build needs, without building. After a build, every set the Mac can run is started and its signature and disk image are verified.

- **More HDMI modes (D130):** the box now accepts everything its capture chip can carry, not only 720p and 1080p30: 1280×1024, 1024×768, 800×600, 1440×900, 1600×900 and similar at 60 Hz, and it offers these to the source. 1080p at 60 Hz still cannot be captured by the C790 board.
- **Raspberry Pi 3B and up as a named platform (D130):** `scripts/build-all.sh pi-3` builds the server, the command-line client and the desktop viewer for a Pi 3B, 3B+, 4, 5 and Zero 2 W (64-bit and 32-bit). A release has them in one download, `tapkvm-<version>-raspberry-pi-3b-and-up.tar.gz`. Every build and release folder now has `PLATFORMS.md`: which file is for which device.
- **Hint for sources that ignore an absolute mouse (D130):** while you control with an absolute mouse, the page says what to do if the pointer does not move. DVRs are named in the mouse type texts of the page and the viewer.

### Changed

- **The x64 Linux viewer now runs on older systems** (Debian 12, Ubuntu 22.04 and newer). It is built in the container against an older C library, like the ARM viewers; before, it needed a distribution as new as the release machine's.
- **Windows viewer packages are now called `tapkvm-viewer-<version>-windows-x64.zip` and `…-windows-arm64.zip`**, like the Linux viewers (they were `tapkvm-client-…`). The contents are the same.

### Fixed

- **Build scripts on a Mac:** `build-all.sh`, `release.sh` and `package.sh` stopped on the bash that macOS ships when a list was empty.
- **Package install test:** the server package's test could fail on its own help-text check.
- **Windows viewer: a console (PowerShell) window opened with it every time.** It is now a window program and opens only its own window. Started from a terminal with a command it still prints there.
- **A source sending 1280×1024 at 60 Hz (many DVRs) was shown as "cannot take" although the picture worked.** The warning is gone for every mode the board captures.
- **A missing picture in a mode at the board's limit** is now explained by the mode, not by copy protection.

## [1.0.7] - 2026-12-12

### Added

- **"No HDMI signal" in Remote Desktop and VNC (D129):** when the source sends nothing for 3 seconds, these apps now show a notice instead of a blank window, and the picture returns by itself when the source does.
- **User guide:** how to give Remmina the box's certificate for VNC, and that TigerVNC asks once instead.

## [1.0.6] - 2026-12-12

### Added

- **VNC server (D128):** *Settings → Remote control → VNC*, off by default, port 5900. Encrypted sign-in only (VeNCrypt: TLS, then your TapKVM username and password, authenticator code after the password); the classic VNC password is not offered. New permission `vnc.connect` (in *Operator*, *Remote desktop user* and *Administrator*). Apps with Open H.264 get the stream unchanged; other apps get a still picture about once a second. Home network and VPN only, up to 3 connections, audited (`vnc.settings`, `vnc.login`, `vnc.end`), opened in the firewall while on, a security check with a fix while on. Works on every server target; installers need nothing new.
- **Remote Desktop for apps without H.264 (D127):** such apps (Ubuntu's Remmina and FreeRDP packages) now get a still picture about once a second instead of a blank window. Audited as `rdp.stills`.

### Fixed

- **Remote Desktop showed a blank white window in Remmina and other apps built on FreeRDP 3.x (D127):** the server's "reset graphics" message named no monitor, which newer FreeRDP rejects, so no picture was ever drawn. It now names one.

## [1.0.5] - 2026-12-12

Version 1.0.4 was prepared but never released; its changes are part of this version.

### Added

- **Desktop viewer, reworked (D124):** a menu bar (File, View, Control, Sound, Help), a toolbar, a status bar and dialog boxes.
  - **A profile per server** (*Settings…*): name and notes, reconnect, whether to use the box's unencrypted local-network video or always TLS, picture size (fit, fill, stretch, 1:1) and smoothing, fullscreen at start, sound and its own volume, take control at connect, pointer shown, scroll speed and direction, questions before power actions.
  - **Preferences:** theme, size, default server and connect at start, snapshots folder, device name, update check.
  - **Connection details:** server version, account and role, encryption, the certificate's fingerprint, picture, quality level, mouse type, who controls. The status bar always says whether the link is encrypted and which mouse the box presents.
  - **Control menu:** *Send keys* (Ctrl+Alt+Del, Alt+Tab, Windows key, Print Screen, Linux consoles…), *Type text…*, macros, power; with a relative mouse the window holds the pointer and sends movement like a real mouse.
  - Questions before the power button, Ctrl+Alt+Del, forgetting a server, and closing while controlling.
- **More platforms (D126):** the desktop viewer for Linux on 64-bit and 32-bit ARM, and the viewer and server for Windows on ARM, are built and released with the rest. `scripts/build-macos.sh` makes the macOS apps on a Mac in three sets: M series (compiled for those processors), Intel, and universal. The Windows server is in the release as a zip. The build, package and release scripts no longer need GNU-only tools, so they run on macOS too. Nothing that was built before was removed.
- **CI and coverage (D126):** the GitHub workflow builds the new targets, makes the three macOS sets with `scripts/build-macos.sh`, and has a `coverage` job that publishes the unit-test coverage report (HTML as an artifact, the per-file table in the run's summary).
- **Mouse type and stream quality from the viewer (D125):** *Control → Mouse type* switches the box between an absolute and a relative mouse (only while you hold remote control; asked first). *View → Stream quality* chooses Automatic or a fixed level, listed with size, frame rate and Mbit/s (needs the permission to change settings; applies to everyone watching). New stream messages `tune`, `tune_result`, `tune_options`; refused on the unencrypted link; audited.

### Changed

- **Web preview:** until the box says which mouse it presents, the page assumes the default, absolute (it assumed relative).

## [1.0.3] - 2026-12-12

### Added

- **Hardware inventory (D122):** **System → Hardware** lists what the device is made of: maker, board, processor and its clock, memory, firmware; every network interface (Ethernet, Wi-Fi, USB adapters, bridges) with state, addresses, speed, driver and bus; Bluetooth adapters; storage devices (SD card, eMMC, NVMe, SATA, USB) with model, size and mount points; PCI/PCIe devices by name; USB devices; temperature, fan and voltage sensors. *Download (JSON)* saves it. The dashboard gets *Network interfaces* and *Disks* cards. Read from the kernel's own tables, so it needs no extra packages and works the same on every board, processor type and distribution; hardware addresses and serial numbers are shown only to people who manage the network or the system.
- **Hardware, further:** video devices (capture board, HDMI bridge chip, encoders), sound cards, batteries and power inputs, and on PCs the fitted memory modules (read from SMBIOS by the root helper). The download goes through the server and is in the audit trail (`hardware.download`). A new job, **Watch for hardware changes** (hourly by default), writes to the audit trail and warns when an interface, disk, PCI, video or sound device appears or goes. The diagnostics bundle now includes `hardware.json`.

### Fixed

- **Release build (D123):** a release now builds the Windows server and viewer and the Linux viewer itself and refuses binaries left from another version; 1.0.1 and 1.0.2 had packaged the viewers built for 1.0.0. The server compiles for Windows again (broken since 1.0.1).
- **Jobs page:** *Check services needing a restart* had no *Run now* button although it can run on request (found by a new test); it and the new hardware watch have one.

## [1.0.2] - 2026-12-12

### Changed

- **Live preview:** the status badges (source mode, stream, audio, viewers) are in a bar above the picture and the diagnosis message in a bar below it; nothing covers the source's own screen any more.

### Added

- **The installer installs the security tools (D121):** fail2ban, needrestart, apt-listbugs and libpam-tmpdir are in each distribution's package list (`distros/*/packages`, condition `@security-tools`), so a new device gets the ones its OS packages: all four on Debian, Raspberry Pi OS and Armbian, three on Ubuntu (no apt-listbugs: it asks Debian's bug tracker), fail2ban and needrestart on Fedora and Enterprise Linux, fail2ban on openSUSE and Arch. Once per device; `--no-security-tools` skips them; an update never reinstalls one an admin removed. `tapkvm-server admin tools status|enable` does the same by hand.
- **Running installs are visible:** while a tool's package installs (15 minutes or more on a Pi Zero), its page and the dashboard say "installing…", the buttons wait, and the view refreshes by itself, also after reloading the page.

### Fixed

- **Lynis scans failed with "another Lynis process is running"** after a scan had been cut off (a service restart during an update, a power cut): the lock file it left is now removed when no Lynis process holds it.
- **Installing fail2ban reported a failure on slow boards** ("systemctl timed out") although it was installed and running: restarting it takes over a minute on a Pi Zero; the limits are now 5 minutes (3 for reloading its settings).
- **"Keep hardening applied" timed out** after 90 seconds when it had to reinstall a package; it now has 30 minutes.

## [1.0.1] - 2026-12-12

### Added

- **fail2ban, needrestart, apt-listbugs and libpam-tmpdir in the admin page (D119, Lynis DEB-0880, DEB-0831, DEB-0810, DEB-0280).** Each one is shown where it matters and managed there:
  - **Security checks → Fail2ban:** jails, failed logins, banned addresses with *Unban*, and editable limits (tries, window, ban length, never-banned addresses with *Add my address*). A dashboard widget shows the bans.
  - **System → Restarts:** services still running libraries an update replaced, whether a newer kernel waits for a restart, *Restart* per service, and list-only or automatic restarts after updates. A dashboard widget and a daily job *Check services needing a restart*.
  - **Packages card:** *Check bugs* asks Debian's bug tracker about the pending updates.
  - **Web terminal card:** a private temporary folder per login session.
- **New security checks with Fix buttons:** *Services restarted after updates*, *Critical bugs shown before upgrading*, *Private temporary folder per login*, and *Services use current libraries* (Fix restarts them). Tools a system can't have (apt-listbugs and libpam-tmpdir outside the Debian family, needrestart on openSUSE and Arch) aren't checked there.

### Changed

- **No conflicts with the new tools:** needrestart never restarts TapKVM or the network stack (in either mode, from the page or a Fix); every package run TapKVM starts (Fix buttons, the installer, the deploy script) passes `NEEDRESTART_MODE=l` and `APT_LISTBUGS_FRONTEND=none` so it never stops for a question, and waits for apt's lock instead of failing; fail2ban keeps the admin's limits when the daily job re-applies it and never bans the device itself; removing a tool from its page tells the daily hardening job to leave it removed.
### Fixed

- **Live preview and Settings → Video show what the HDMI source sends** (`HDMI in 1280×720 @ 60 Hz`), updated every two seconds, so a change at the source is visible; before, the preview showed only the stream sent to viewers, and Settings kept the value from when the page was opened.
- **Black-picture hint** now names the likely cause with USB-C adapters: the adapter blanks the picture for a screen without HDCP (found on the test device: the source sent black frames with its AV-mute flag set, whatever the capture chip's mute and HDCP settings).
- **Web terminal for several Linux accounts (D120):** tick the accounts from a list (login accounts; root only when root's policy names it) instead of typing one name; with more than one on, **Open as** picks the account. Every account is checked against root's policy, a terminal never opens as an account that isn't on, and the security check fails if any of them is root or has passwordless sudo.
- **Admin page forms:** where fields sit side by side, a label that wraps to two lines no longer pushes its neighbours' boxes out of line (e.g. Settings → Security → Sign-in sessions).

## [1.0.0] - 2026-12-12

First public release. Everything below is what 1.0.0 contains, grouped as it was built.

### Added
- **The pre-release audit is in the repo** as `docs/EXTERNAL-AUDIT.md`, edited for publication; ROADMAP Stage C says what was done about each finding.
- **Windows server build fixed:** Unix-only calls in the encrypted backups, security fixes and terminal policy broke it; `scripts/check.sh` now also compiles for Windows when the target is installed.
- **Audit trail forwarding (D114):** a copy of every audit entry to a syslog server (UDP, TCP or TLS, RFC 5424 with the chain hash) or an HTTPS webhook (Settings → Integrations). It never slows the device down: up to 1,000 entries wait while the receiver is away.
- **Access Review export (D115):** every account and sign-in with its rights, as JSON or CSV (Logs → Audit → Access review).
- **Desktop app icon (D116):** the TapKVM logo on the window and task bar, in `TapKVM.app` and in the Windows Start menu.
- **Third-party notices (D117):** `THIRD_PARTY_NOTICES.md` lists every crate and bundled component with its licence; generated (`cargo xtask notices`), checked by `scripts/check.sh`, and shipped in every package.
- **New release signing key for TapKVM (D118):** `tapkvm-release-260d2e28c178dc3c.pub`; the key from before the rename is no longer trusted. `scripts/release.sh` makes a key when there is none and refuses one devices wouldn't trust.
- **Deploying a development build installed the production binary:** `scripts/device/deploy.sh --dev` checked `dist/dev/` but copied all of `dist/` and the installer took `dist/<target>/`. It now sends only the chosen binary (the device copy went from 571 MB to 26 MB).
- **Add a backup to the list (D112):** upload a `.tapkvmbak` you downloaded earlier (System → Storage & backup → Backups); it is kept like a backup made by hand and can then be restored, downloaded or deleted from the list.

### Changed
- **The web terminal needs root's permission (D113):** `sudo tapkvm-server admin terminal allow` (optionally `--user NAME`; a terminal as root must be named). The root helper checks it for every terminal and records refusals and closes in the audit trail. **After updating, the web terminal is off until root allows it.**
- **App sign-ins last 90 days by default, a year at most (D115);** lowering the limit also shortens sign-ins already issued.

### Fixed (gaps)
- **Passwordless sudo works as set (D111):** one sudoers drop-in per account (`zz-tapkvm-<user>`, read last) instead of two that overrode each other; `Defaults:<user> !targetpw` so openSUSE doesn't ask for root's password; the change is confirmed by asking sudo as that user.
- **A backup onto a full or removed drive fails instead of hanging (D111),** and the error includes what `tar` said.
- **Backup headers can't ask for more than 64 MiB of passphrase hashing (D111)** (1 GiB was accepted, enough to stop the root helper on a 512 MB board).
- **Unencrypted backups can't create Linux accounts (D111):** their account list is ignored on restore.
- **32-bit ARM builds compile with 64-bit time:** the clock-setting code built `libc::timespec` with a struct literal, which the padded 64-bit layout on 32-bit musl doesn't allow (D109).
- **The project is now TapKVM (D110):** new name everywhere (programs, packages, services, paths, the service account `tapkvm`, settings variables `TAPKVM_*`, the setup hotspot `TapKVM-Setup`) and a new logo. Earlier test installs must be removed and set up again; earlier backups don't restore.
- **Power button pin:** using a GPIO pin for power control no longer crashes the root helper.
- **SELinux and 2038 (D109):** on Fedora and EL, SSH keys, the SSH drop-in, sudo rules, Wi-Fi profiles, restored files and the installed program now get their default SELinux labels, so sshd can read keys TapKVM adds. The 32-bit ARM builds now use 64-bit time for setting the clock, and a 32-bit build without it no longer compiles.
- **Safer restore (D108, audit BKP-3/4/7/8/9, PORT-1/5, LOG-1):** a backup is checked first and the page shows what it holds before anything changes. You choose whether this device's accounts stay (default) or the backup's come back; everyone is signed out either way. This device's hardware settings are kept, Wi-Fi networks work on any interface, files are installed one by one with safe modes, and a restore that doesn't come back within 90 s is rolled back. Backups now also hold the Linux accounts (names, sudo rights, SSH public keys; no passwords), the hostname and the self-signed certificate. Creating a Linux account with sudo on a system without sudo now says so instead of failing halfway.
- **Encrypted backups and a backup list (D107, audit BKP-5):** backups are `.tapkvmbak` files encrypted with AES-256-GCM, made in the background and listed with Download, Restore and Delete. A recovery passphrase lets a new device open them; scheduled backups are deleted after 90 days, backups made by hand never. Older plain backups still restore. A security check warns while no recovery passphrase is set.
- **Configured folders outside the defaults work under the service sandbox:** `tapkvm-server writable-paths --install` (run by the installer) lets the service write a `data_dir` or `media_dir` placed elsewhere, and the server records an error at start if a configured folder isn't writable (external audit OS-1, D106).
- **sudo works on every distribution:** accounts the admin page gives sudo also get TapKVM's own sudoers rule (Arch ships the wheel rule commented out; openSUSE asks for root's password), the page shows what sudo itself allows, and every distribution installs `sudo` (PORT-3).
- **Unsupported operating system:** a security check says so up front, with what the OS profile lacks (PORT-6).
- **Client updates on 32-bit ARM and RISC-V:** clients report their exact build target (ARMv6, ARMv7, RISC-V); an ARMv7 client may get the ARMv6 build, never the reverse, and old clients asking for `arm` get ARMv6 (PORT-2).
- **GUI viewers are built again:** `build-all.sh` builds the Linux viewer natively and the Windows viewer (`tapkvm-client.exe`) in the container; the musl clients stay headless.
- **The root helper only answers root and TapKVM's own service account,** checked with the connecting process's credentials, and refuses request lines over 1 MiB (external audit SEC-1, D106).
- **Board-aware diagnostics and USB gadget:** the diagnostics bundle uses the board's own tools and boot file and the configured capture device instead of Pi assumptions (external audit OS-2). The "no OTG port" message comes from the board file (a Pi 4 was told it couldn't work), and boards with several USB controllers can name theirs with `udc` in `board.toml` (PORT-4). The Modules page refuses to load a module the "unused network protocols" security fix blocks, instead of failing silently (OS-3).
- **Root helper checks scheduled backups itself:** the folder must be in a storage location and the database snapshot one the server handed over, as the page already required (external audit BKP-6). The backup folder is created only after the whole request is valid (BKP-2). SSH is reloaded the same way by the SSH page, hardening and restore, once instead of twice (PORT-7).
- **Elevation renews only on actions:** reading an elevated page (file lists, SSH keys) kept the elevated window open forever while the page was open; now only changes renew it (external audit SEC-2).
- **The project folder holds only the project (D105):** build output, the pinned toolchain, crate caches, the Tailwind binary, the dev server's data and logs moved to `~/.cache/tapkvm` (Windows: `%LOCALAPPDATA%\tapkvm`; `TAPKVM_CACHE` overrides). The folder went from 88 GB to about 210 MB, most of it the packages in `dist/`. `scripts/cache-migrate.sh` moves an older layout automatically; `make clean` is now `scripts/clean-stale.sh --purge`.
- **Dev setup on every platform:** macOS offers to install Homebrew when it is missing and finds it on Apple Silicon and Intel; Windows installs Git and jq with winget besides the C++ build tools (GStreamer and Docker Desktop optional) and checks for the ARM64 compiler on ARM64 machines.
- **Storage on a fresh install:** choosing *This device* for backups or recordings failed with "not available" until something had created its folder; the folder is now made on first use. Found by the Docker suite.
- **Check script:** the shell-syntax step failed on an empty `deploy/*.sh` pattern and never covered `scripts/install/`, `scripts/preflight/` or `scripts/device/`; it now checks all 61 scripts.
- **One cross-build folder for both variants:** development builds reuse `target-cross` (Cargo keeps both builds of the server side by side) instead of a second full copy of every dependency in `target-cross-dev` (3.5 GB).
- **Build folders no longer grow without limit:** `scripts/clean-stale.sh` (run by every `scripts/check.sh`) sweeps build folders over 20 GB and keeps the last 30 check logs, and `scripts/build-all.sh` runs it before every build; the debug build folder had reached 68 GB.
- **Security automations and job schedules need security rights:** switching off the Lynis scan or update, the hardening re-apply, the health check or the package check, or the *browser fixes the clock* automation, now needs *security.manage* and elevation on the page (root on the command line), as for other security settings. Before, *settings.manage* was enough. The seeded groups needed no change: Security Officer can do it, System Admin no longer can.
- **gpgv on every distribution:** the installer now adds the package that provides `gpgv` (needed to check the signed Lynis release, D101) on Fedora, Rocky/Alma, openSUSE and Arch, where minimal images may lack it.
- **Stale text:** service files and comments named the old user `tapkvm` (now `tapkvm`); the example config pinned 720p30 instead of the 720p-auto default; docs called the relative mouse the default; `setup-pi.sh --help` stopped halfway through its options; the .deb described itself as Raspberry Pi only; client, Docker, test-plan and handover docs were updated for .rpm packages, the dev variant, the distribution matrix and signed updates. A duplicated D92 entry was removed.
- **Tests no longer leave temporary folders behind:** each run keeps them under one folder and removes those of earlier runs.
- **G26:** Home Assistant shows the source's power state (from its power LED), and with control allowed offers *Wake source* and *Source power button* (force-off and reset stay in the admin page), audited as `homeassistant`. A new check warns when Home Assistant may control TapKVM over unencrypted MQTT to another host; Fix turns control off.
- **G25:** how long a desktop or TV app stays signed in is now a setting (Settings → Security → Sign-in sessions, 1–730 days, default 365 from the config file), audited, and the *Sign-ins end in reasonable time* check warns above a year.
- **G19:** the automatic-updates check now also needs apt's two daily timers on (SBC images that save SD writes often mask them, so updates never ran while the check passed); Fix unmasks and enables them. openSUSE's os-update timer is recognised, and its Fix is offered only where os-update is installed.
- **G18:** new Fix buttons: a random setup-hotspot password shown once (never stored or audited); passwordless sudo off for accounts that have a password; password sign-in locked for accounts with default passwords that can still use an SSH key; "Save now" for a failed database save. The account fixes ask first and never take an account's last way in.
- **G27:** Fix buttons that change settings now apply them through the same code as the command line (`settings_apply.rs`). "Camera stream: local network only" now takes effect at once instead of at the camera stream's next wake-up.
- **G17:** the desktop app has a *Macros* menu while you control the source; the server sends the macro names in `kvm_state`.
- **Page freeze:** a card-grid fix could loop forever on pages with a card alone in its row, freezing the browser tab (Settings, System and others). The balancer now changes only what differs, and a test guards it.
- **G15:** `admin group list` and `admin user groups USER GROUP,…` set permission groups from the command line, audited, with the same last-user-manager guard as the page. User and access commands now need root.
- **G14:** port clashes (camera stream, Remote Desktop, unencrypted video, admin page) and a serial console sharing the keyboard/mouse adapter's port are refused the same way on the pages and with `admin config`.
- **G13:** Home Assistant settings, your own firewall rules and keyboard macros are in the settings schema: `admin config` can show and change them (validated as on their pages), and `config export` includes them. The schema test now scans every source folder.
- **G10:** when firewalld or ufw runs next to TapKVM, the security check *Other firewall lets TapKVM's ports in* lists the served ports it blocks, and its Fix opens exactly those ports in that tool.
- **G6:** restoring a backup on a system where nobody has an SSH key yet keeps SSH password login on (the restored "off" would lock everyone out at the next restart). Backups now include the kernel modules chosen to load at boot, and hardening items are applied again after a restore.
- **G8:** SMB 3 network shares can be encrypted (*Encrypt*, mount option `seal`); shares that aren't are named in the security check *No unencrypted links to other systems*.

### Added (D104)
- **Production and development builds:** `build-all.sh --variant prod|dev`, `package.sh … --variant dev` (packages named `tapkvm-server-dev`, conflicting with `tapkvm-server`), `deploy.sh --dev`. Production builds refuse development-only features; packaging and deploy refuse binaries of the other variant.

### Changed
- Docs no longer name the owner's DVR model or brand.

### Added (D103)
- **System → Health:** disk and system health, checked hourly: SMART for SSDs, hard disks and NVMe (smartmontools, now installed on every distribution), eMMC wear, SD card I/O errors, file systems turned read-only, ext4 errors and out-of-memory kills. New problems are logged and alerted once; also a security check (*Storage and system health*).

### Added (D102)
- **Hardening from Lynis findings**, as security checks with Fix buttons: SSH hardening, kernel protections, unused protocols blocked, login banner, private new files (UMASK 027), fail2ban for SSH, auditd. Each writes one file marked "Managed by TapKVM" (delete it to undo). A daily job, *Keep hardening applied*, puts back any applied item that changed back, for example after a package upgrade, and audits each one. Also a "restart needed" check after kernel updates.

### Added (D100, D101)
- **System → Jobs:** everything that runs on a timer: package-update check (daily, refreshes the lists), Lynis updates (daily), Lynis scan (weekly), scheduled backups, clock sync, log pruning, saving to the SD card, firewall check. Schedule, last run and result, next run, the last 20 runs, and Run now (audited). Nothing scheduled runs while the clock isn't trusted.
- **System → Automations:** what TapKVM does by itself when something happens, with a switch where one is safe (video quality, black-picture detection, clock correction from a browser) and a link to the settings of the others.
- **Security checks → Lynis:** its own page. TapKVM installs the official Lynis release and keeps it current daily, only if CISOfy's signature checks out (key and fingerprint ship with TapKVM). Each scan's report is kept (newest 20): view, download, delete, and *New*/*Resolved* findings compared with the scan before.

### Changed
- *Terminal & packages* shows the daily package check instead of checking (as root) every time the page opens.
- Every page's card grid fills its rows: a card alone in its row, or before a full-width card, widens instead of leaving an empty cell (all widths).

### Changed (elevation)
- Elevated mode works like `sudo`: each elevated action starts the window again, so a run of serious changes asks for the code or password once. Background polling doesn't count, so walking away still ends it; Lock and the idle sign-out end it at once.

### Fixed (layout)
- Settings and System pages use an aligned two-column grid: cards in a row have the same height, wide cards and a card left alone in its row span the full width. The previous masonry columns left ragged edges and empty gaps.

### Fixed (live preview)
- The admin page's live preview now shows the server's diagnosis: a band over a black picture ("the source sends a black picture…") that leaves the picture clickable, and the reason in the "no picture" message. Only the desktop app showed it before.

### Fixed (builds)
- The Windows server build works again: the Linux system helper, web terminal and update-apply code are compiled on Linux/Unix only, with clear "Linux only" errors elsewhere.
- Builds without Remote Desktop (`--no-default-features`) work again; the feature switch had moved off the Remote Desktop module.

### Changed (desktop app)
- The desktop app shows the server's "black picture" hint over the picture (D95), and matches the admin page's look: the same accent colour and light/dark following the system (D96).

### Added (D99)
- Security checks: a *Lynis scan results* section lists every warning and suggestion with details and the suggested fix, links each test to its explanation, downloads the raw report, and lets an administrator accept a finding as a known risk with a reason (audited, can be withdrawn).

### Added (D97)
- USB drives as storage: System → Storage lists plugged-in drives; *Use* mounts one safely (no programs or device files) and again at every plug-in.
- Recordings and scheduled backups choose a location (this device, memory, a network share, a USB drive) plus a sub-folder, instead of a typed path. Only folders inside a location are accepted, and the root helper creates them without following links.

### Changed (D98)
- Live preview: clicks and touches land exactly where you point, including the edges and corners, whatever the window or screen shape (the letterbox bars were not accounted for).
- The default mouse type is now absolute (exact and fast); relative stays available for devices that ignore absolute pointers.
- Recordings may go to this device when its disk is an SSD or hard disk.

### Changed (D96)
- Admin page look, TrueNAS-inspired: the Inter typeface (bundled, served by the device), a cyan-blue accent, flat cards with a title band, a sidebar that follows the light/dark theme, settings and system pages in two balanced columns under a header that says what each group is for, and board-neutral wording (no "Pi" where any board applies). Logo and icons in the new accent.

### Added (D95)
- HDMI input: a *Colour format offered* option (automatic, or RGB only), and a hint on the page when a locked source sends a completely black picture, with what to check on the source.

### Fixed
- The HDMI mode "720p, automatic rate" (D94) could not be saved from the admin page (the save handler didn't know it).

### Added (D94)
- HDMI input mode `720p-auto` (the new default): when a source is plugged in but sends no picture, TapKVM tries 30, 60 and 50 Hz in turn and remembers the rate the source locks on for the next plug-in.

### Fixed
- The admin page's script had a syntax error from the previous change (storage card), which stopped every page action including Take control; a test now parses every page script. Security checks: background fixes record their real outcome (audited, shown on the check) instead of "ok" when started; stale "in progress" markers are cleared when the root helper restarts; sudo uses the `wheel` group where there is no `sudo` group; SSH changes apply on socket-activated sshd; Wi-Fi unblock is offered only for a software block and checks the result; boards without Wi-Fi no longer fail the hotspot check; `perl` is installed on Fedora/Enterprise Linux for the default-password check; openSUSE gets `gstreamer-utils`.

### Added (D93)
- Storage settings recommended for the hardware (memory and system disk), re-checked at every start and on by default: little memory keeps nothing in RAM that can live on disk; SD cards are spared; SSD and eMMC save more often. The installer sizes the `/tmp` and `/var/tmp` RAM disks to the memory on every install and update. Manual values on Settings → Device → Storage; `tapkvm-server hardware` shows the detection.

### Added (D92)
- Restoring a backup made by another TapKVM version: a newer backup is refused (update TapKVM first); an older one keeps the settings of features added since, puts the rest back as in the backup, and the system follows (network-share mounts). Backup file names carry the TapKVM version. The audit trail records what was carried over and what changed.

### Added (D92)
- Restoring a backup made by another TapKVM version: a newer backup is refused (update TapKVM first); an older one keeps the settings of features added since, puts the rest back as in the backup, and the system follows (network-share mounts). Backup file names carry the TapKVM version. The audit trail records what was carried over and what changed.

### Fixed (gaps G9, G11, G21, G24)
- The firewall follows a changed SSH port by itself; read-only roles can see the firewall, update and power status; a firewall change that wasn't confirmed in time is recorded as undone, and changes say which rules were added or removed; *Turn on* from the Security checks page can now be confirmed.
- TapKVM backups are out of the file manager's reach wherever they are written, and folder downloads leave them out (G3b); `admin config set firewall.enabled=1` now points to `admin firewall on`, which undoes the change unless you confirm you can still connect (G23).
- A scheduled backup to a folder under /mnt or /media is refused when that drive or share isn't mounted, instead of filling the SD card (G7).

### Added
- **rpm distributions** (D91): Rocky Linux, AlmaLinux 9 and 10, RHEL, CentOS Stream and Oracle Linux get their own profile (EPEL and CRB enabled from the distribution's own repositories). openSUSE Leap and Tumbleweed are supported through zypper, and `yum` is used where `dnf` doesn't exist. Covers the installer, preflight, deploy script, Packages page and Fix buttons.
- **Versioned releases** (D90): `scripts/release.sh status | bump X.Y.Z | build [--snapshot] | verify DIR`. One SemVer version drives everything, and the release folder has signed update packages, .deb and .rpm for every CPU type, the headless client, SBOM, notes, `RELEASE.json` and signed `SHA256SUMS`. New `.rpm` packages (`package.sh rpm`, `verify-rpm`); `cargo xtask release-tree`, `sign`, `verify-sig`; docs/RELEASING.md. CI publishes the signed folder on a tag.

### Changed
- **Updates are signed packages with a way back** (D89): one `.tapkvmpkg` per CPU type with the server and its installer, scripts, service files and profiles, signed with Ed25519 and checked file by file. Applied by its own installer; if TapKVM doesn't answer within two minutes, the previous release and its database come back. Admin page *Update TapKVM* card, `admin update status|apply|rollback|keys`, `cargo xtask bundle` and `cargo xtask release-key`. The unsigned bare-binary upload is gone.
- **zsh with Oh My Zsh for everyone, the same on every device** (D88): the installer and preflight install bash, zsh and git, fetch Oh My Zsh and the zsh-autosuggestions and zsh-syntax-highlighting plugins at pinned commits, and make zsh the login shell for root and every person's account (new accounts too, including ones made in the admin page). An existing `~/.zshrc` is kept. `--no-zsh` opts out. The deploy script installs bash first on a device without it.
- Confirmations in the admin page are the page's own dialogs instead of the browser's pop-ups: a title, the message, Cancel and a named action button. Destructive actions have a red button with the focus on Cancel; the hardest to undo (delete a user, restore a backup, reboot, firewall off, unencrypted video) also need *I understand* ticked.
- Every list and table in the admin page now says "Loading…" until its data arrives, shows a short message when it has no rows instead of a bare header or nothing, and says "Couldn't load this list: …" when loading fails.
- **The first admin account has a random six-character name** instead of `admin` on new installs; it is in the first-run credentials file with the password. Existing installs keep their accounts (D83).
- The deploy script no longer copies build trees and caches (about 4 GB) to the device.
- **Security:** Wi-Fi and hotspot passwords are no longer on a command line while joining; they go to NetworkManager in a root-only file (D81).
- **Security:** the file manager can't open or change TapKVM's own data (accounts, keys, audit trail, configuration); folders that hold it download without it (D81).
- A failed Wi-Fi join no longer removes an older working profile of the same network.
- **Settings and System have sub-pages** in the sidebar instead of one long page each. Old links to `#settings` and `#system` still work (D80).
- **Theme switch:** automatic, light or dark, at the bottom of the sidebar (D80).
- **Admin page layout:** the sections moved from a tab row to a sidebar (a slide-in menu on phones), with a slim top bar (D79).

### Added
- **Installer: Homebrew as a second source (D86).** With `--allow-brew`, a tool the system's package manager can't provide is taken from a pinned Homebrew release (x86-64 and 64-bit ARM only), with minimum versions in `scripts/preflight/brew.lock`. `sudo scripts/preflight/brew.sh --update` is the update routine.
- **Systems where NetworkManager isn't in charge (D86):** the network is left as it is; Wi-Fi setup and the hotspot switch themselves off with a warning instead of fighting the other network service.
- **Firewall (D84).** *Settings → Network → Firewall* and `admin firewall …`: while on, only the admin page, SSH, the features that are switched on (Remote Desktop, camera stream, unencrypted video) and your own rules are reachable. Ports open and close by themselves with the feature. A change is undone after a minute unless the page or command line confirms it can still reach the device. nftables, with an iptables fallback for kernels without it; restored at boot by the root helper.
- **More Fix buttons on the Security checks page (D84):** firewall on, install nftables, Remote Desktop / virtual media / serial console / web terminal off, sign-in limits back to defaults, remove the first-run password file (after the password was changed), automatic updates on Fedora.
- **Security checks:** *First admin password was changed* and *Administrator names aren't the obvious ones* (D83).
- **Security checks: default passwords.** Linux accounts with no password or one that images ship with, and a warning while the first admin password file is still on the device (D82).
- **`setup-pi.sh --reset`:** wipe TapKVM's data and settings on a device and install as new (D82).
- **docs/TEST-PLAN.md:** what to run and what to look at for every feature before a release, and the production install steps.
- **Dashboard system widgets:** System, CPU (with a bar per core), Memory, Network traffic, Storage and Health, with graphs of the last minutes (D78, D79).
- **Dashboard statistics (data side):** `GET /api/system/stats` gives CPU per core, load, memory, swap, temperature, network throughput, storage and 12 minutes of history, read from `/proc` and sampled only while somebody is looking (D78). The page that draws it comes next.
- **Licence:** MIT; `LICENSE` added.
- **Keep-awake:** optional tiny mouse movement every N seconds while nobody is controlling, so the source doesn't blank or lock (`kvm.jiggle_secs`, off by default). **Screenshot** button in the desktop app (D77). *Written; not yet tried on hardware.*
- **Serial console of the source:** its text console (boot messages, login prompt) in the admin page's terminal window, over a USB-serial cable or the board's UART; *Send break*; one person at a time. Off by default; new permission *Serial console* (`console.use`), always elevated; opening and closing audited, content not recorded; a security check warns while it is on (D76). *Written; not yet tried on hardware.*
- **Power control of the source:** Wake-on-LAN, and with a pin wired through an optocoupler: power button, forced power-off, reset button and reading the power LED. *Settings → Power*, a *Power* menu in the desktop app (wake and short press), `tapkvm-server admin power …`. New permission *Power* (`power.control`); forced off and reset ask for elevation; all audited (D75). *Written; not yet tried on hardware.*
- **Virtual media:** show an uploaded disk image or ISO to the HDMI source as a USB drive or CD-ROM, to boot, install or update it (boards with their own USB device port). Off by default; new permission *Virtual media* (`kvm.media`); insert/eject/upload/delete in the page, `tapkvm-server admin kvm media…` on the command line; a security check warns while it is on (D74). *Written; not yet tried on hardware.*
- **Keyboard layouts for typed text:** *Send text*, paste and macros now type correctly on sources set to UK, German, French, Spanish or Italian (*Settings → Remote control → Keyboard layout of the source*; `kvm.layout`). The server does the typing, so every client behaves the same; characters without a key are skipped and named (D73). *Only US is checked against a real device.*
- **Macros:** saved key sequences (`Ctrl+Alt+Delete`, `type …`, `wait …`) that anyone who may control can run from the Live preview; written under *Settings → Remote control* or with `tapkvm-server admin kvm macro-set`. Audited by name (D73).
- **Desktop app:** *Type clipboard* types your clipboard into the source key by key.
- **More bridge boards:** an Arduino sketch for Leonardo/Micro/Pro Micro, Zero/MKR/Nano 33 IoT and ESP32-S2/S3, and an Arduino Nano RP2040 Connect build of the Pico firmware. The docs list the boards that can't work (Uno, classic Nano, NodeMCU, plain ESP32). *The sketch is not compiled yet.*
- **External keyboard/mouse adapters** for boards that can't be a USB keyboard themselves (Pi 3, Pi 5, PCs): CH9329 serial-to-USB modules, and a Raspberry Pi Pico running the new TapKVM HID bridge firmware (`firmware/tapkvm-hid-bridge`). Choose it under *Settings → Remote control*, with a *Test the adapter* button; `tapkvm-server admin kvm status|test` on the command line; `kvm.adapter`, `kvm.serial_port`, `kvm.serial_baud` settings. Web page, apps and Remote Desktop control through it unchanged (D72). *Written; not yet tried on hardware.*
- **Preflight checks:** `scripts/preflight.sh` tells you whether a machine is ready for the installer (clock, package sources, the installer's own tools, Wi-Fi and hotspot capability) and `--fix` repairs what it safely can. The installer runs the same checks first: it fixes a wrong clock, refreshes certificates, repairs package sources with expired lists or keys without turning signature checking off, and installs any tool it needs itself (D71). *Written; not yet tried on a really stale image.*
- **Operating-system profiles:** `distros/<id>/os.toml` + `packages` (Raspberry Pi OS, Debian, Ubuntu, Armbian, Fedora, Arch). The installer now stops in its first step on a system it can't set up (DietPi, openSUSE, Alpine, anything unknown) and says what is missing, instead of half-installing; `--force-os` overrides. New command `tapkvm-server os show|list|env`.
- **Board profiles:** everything board-specific now lives in `boards/<vendor>/<board>/board.toml` (Pi Zero W, Zero 2 W, Pi 3/4/5, other Pis, Radxa ROCK 5B, PC, generic Linux). New command `tapkvm-server board show|list|env`. Adding a board is a directory: see `boards/README.md`.
- **JavaScript tests without Node:** the admin page's DOM-free helpers moved to `web/pure.js` and are run by `cargo test` in a JavaScript engine written in Rust (D68). One test checks that every typeable character maps to a USB key the server knows.
- **More unit tests:** command line, helper protocol, what the root helper refuses, share files, Remote Desktop sign-in, audio state.
- **More security checks:** Remote Desktop on; web terminal on (failed while it runs as root or as a passwordless-sudo account); unencrypted links (MQTT, log forwarding); sign-in limits at their maximum; how many accounts can change security or users; whether the database was saved. *Scheduled backups* now fails when the last one failed or two runs were missed; *Automatic security updates* understands Fedora's timer and says so on Arch.
- **Coverage report:** `scripts/check.sh --coverage` (install once with `scripts/bootstrap.sh --with-coverage`) writes an HTML report to `logs/coverage/`.
- **End-to-end tests for the newer features** (D53–D67): cipher order, groups, unencrypted video, crawler blocking, the settings command line, Remote Desktop, a real shell through the web terminal, kernel modules, security checks, shares.
- **docs/ROADMAP.md:** the plan to open-source, including boards and operating systems as one directory each, a system dashboard and the new admin page.
- **Kernel modules and packages (D67):** System page lists loaded modules (load/unload, optionally at boot; TapKVM's own modules protected) and available package updates; *Update all* / *Install* run in the web terminal like Proxmox.
- **Web terminal (D66):** a shell on the device in the admin page (System → Web terminal), like Proxmox. Off by default; runs as a chosen Linux account via the root helper; needs the new `terminal.use` permission and elevation; ends with the session or after 15 min idle; audited (not keystrokes). xterm.js served locally, hash-pinned.
- **Mouse capture for relative mode:** click the picture and your mouse drives the device like a plugged-in one (pointer lock, `kvm_move`); Remote Desktop relative moves use the same path. The USB gadget asks for 1 ms polling where the kernel allows (was about 10 ms).
- **Remote Desktop server (D65):** connect with Windows Remote Desktop, the Mac Windows App, Remmina or FreeRDP. TLS, TapKVM accounts (authenticator code after the password), new `rdp.connect` permission and *Remote desktop user* group, H.264 passed through with no extra CPU, remote control for those allowed, audited. Settings → Remote Desktop, or `config set rdp.enabled=1`.
- **`tapkvm-server admin config` (D64):** every setting in uci style: show/get, staged set/delete, changes, revert, atomic audited commit, export/import. Security settings need root. One schema drives it, and a test keeps it in sync with the code.
- **Logo, favicon and app icons** (`cargo xtask icons` renders them from `logo.svg`), page metadata and an installable web manifest.
- **Crawler and AI-agent blocking (D63):** robots.txt, ai.txt, noindex/noarchive/noai on every response, and 403 for known AI crawlers, Common Crawl, archives, search engines and self-identifying scanners.
- **SSH key generator:** choose Ed25519, ECDSA (P-256/384/521) or RSA (3072/4096), and an optional passphrase (applied on the device in-process, never on a command line or in logs). Needs elevation.
- **Installer for every board and distribution:** apt, dnf and pacman, with Rockchip/i.MX/x86 GPU extras; Wi-Fi unblocked at every boot, Wi-Fi country (`WIFI_COUNTRY`), SSH enabled, Lynis for the Security checks page. `scripts/setup.sh` alias; `scripts/test-installer.sh` tests it in containers.
- **Stream encryption settings:** choose the preferred cipher (D59), and optionally send video unencrypted to apps on the local network for weak boards (D62; off by default, view-only, shown as a failed security check while on).
- **Wi-Fi self-repair (D61):** if the Wi-Fi chip hangs, the driver is reloaded and, if needed, the device reboots (max 3 times a day). Every automatic action is in the audit trail.
- **Three more default permission groups (D60):** Security officer, User manager and System administrator, with separation of duties pinned by tests.
- **docs/ACCESS.md:** every API route and the permission that guards it, generated from the source and checked by the tests.
- **Session times (D56):** Settings → Sign-in sessions sets the session length (1–24 h), idle sign-out (5–120 min) and elevated time (5–60 min). Idle and elevation changes apply at once.
- **Connected devices (D54):** Dashboard card with USB devices, the USB keyboard/mouse link to the HDMI source, the HDMI mode and network neighbours.
- **Network shares (D55):** System → Network shares mounts NFS or SMB folders at `/mnt/tapkvm/<name>` for backups and recordings; mounted safely (`nosuid,nodev,noexec`), SMB password only in a root-only file. The installer adds `nfs-common` and `cifs-utils` and keeps `rpcbind` off.
- **Security checks page (D53):** a new tab lists ~17 checks (authenticators, SSH, sudo, build, certificate, audit chain, alerts, clock, logs, updates, backups, Wi-Fi), each with the SOC 2 criteria it supports and a one-click fix or a link. Optional **Lynis** scan (installed from the OS repository). Passwordless sudo can be switched per Linux account (checked with `visudo`).
- **Storage settings (D52):** Settings → Storage sets how often logs, the audit trail and settings are saved to the SD card (5–60 min; 10–120 s after security changes) and whether the Linux system log is kept on the card (written every 5–60 min, 16–256 MB). Limits protect the card and the audit trail; changes are audited.
- **Permissions and groups (D49):** 21 permissions, four built-in groups (Viewer, Operator, Auditor, Administrator) and your own groups; extra permissions per user; tabs and buttons follow permissions; changes apply at once.
- **Break-glass sign-in link (D50, development builds only):** `sudo tapkvm-server admin login-code [user]`; root only; single use; not compiled into production builds.
- **NTP sync at boot and hourly:** TapKVM forces timesyncd to query (and waits for the result) at start, every hour and on *Sync now*; internet NTP servers are preferred; if none answers it tries only the local network (router-announced servers, then the router), re-syncs from the internet as soon as it's reachable again, and tries HTTPS time if NTP fails entirely.
- **Remote control keys:** *Send keys* (Ctrl+Alt+Del, Alt+Tab, Win, Ctrl+Alt+F1…, F1–F12 and more), sticky Ctrl/Alt/Shift/Win buttons for phones, *Paste my clipboard* (typed into the source), and *Fullscreen*, which in Chrome/Edge also passes keys like Ctrl+W and Alt+Tab to the source.
- **USB speed, power and current options** (*Settings → Remote control*): full speed (USB 1.1, new default), high speed or super speed (USB 3 OTG ports); "power the Pi from this USB cable" and the current to request (default 500 mA from the cable, 100 mA with its own supply), so a Zero W can run from the DVR's USB port with one cable.
- **Remote keyboard/mouse beyond the Pi Zero:** Pi 4 (USB-C port) and any board with a USB OTG port in peripheral mode; the installer sets up the gadget module and permissions on every board.
- **Gamepad control (D44):** in the Live preview, a USB/Bluetooth gamepad drives the remote mouse and keyboard: stick = pointer (RT = slow), A = click/drag, B = right-click, X/Start = Enter, Y/Back = Esc, D-pad = arrows, LB/RB/right stick = scroll. Polled at 60 Hz with a timer (animation frames are paused when the page isn't painted, which lost drags in testing).
- **Recovery codes download:** the recovery-codes dialog (authenticator turned on, or new codes) has *Download (.txt)* and *Copy*; the file is made in the browser and names the box, account and date.
- **Docs:** `docs/USER-GUIDE.md` (complete guide to the admin page and apps), developer guide `docs/DEV.md` §7–11 (request flow, recipes for common changes, hardware work, debugging, comment standards).
- **`scripts/pi-smoke.sh`:** after a deploy, checks a device from the PC: services, HDMI input, encoder errors, server warnings, power, temperature, memory, and a real viewer session (temporary paired device, recorded and decoded with ffprobe, then revoked).
- **`scripts/encoder-test.sh`:** runs TapKVM's exact pipeline on each H.264 encoder available, checks every frame decodes and flags encoders that ignore the bitrate.
- **GPU and video-engine encoders (D48):** NVIDIA NVENC (`nvh264enc`), AMD/Intel VA-API (`vah264enc`, `vah264lpenc`), Intel Quick Sync (`qsvh264enc`), NVIDIA Jetson (`nvv4l2h264enc`), NXP i.MX 8M Plus (`vpuenc_h264`), and Vulkan Video (`vulkanh264enc`, experimental, only when configured). Picked automatically after the SoC encoders; 1080p60 on all of them. NVENC and AMD VA-API verified with TapKVM's pipeline on real hardware. The installer adds VA-API drivers on x86; `pi-check.sh` lists every encoder it finds.
- **Other boards (D47, docs/HARDWARE.md):** built-in HDMI inputs with DV timings (`hdmirx` backend, e.g. Rockchip RK3588: board EDID kept, pixel format read from the device); Rockchip MPP encoder (`mpph264enc`); RISC-V 64 builds (`riscv64gc-unknown-linux-musl`); automatic switch to software x264 when a hardware encoder fails 8 times in a row (until restart); 1080p60 with Rockchip MPP. The installer skips Pi-only steps on other boards and leaves existing zram (Armbian) alone; `pi-check.sh` lists capture devices and the chosen encoder there; `deploy-pi.sh` handles RISC-V and x86-64. Untested on those boards.
- **Full remote control, including drag and touch (D44):** dragging works like a real mouse (presses land where you touch, every move while a button is held is sent and the path between samples is filled in, so drawing the DVR's unlock pattern works); touch on phones (tap = click, touch and move = drag, hold = right-click; no page scrolling while in control); a "type text" box and Enter/Esc/Backspace/Tab/arrow buttons for phones; the **desktop app** can take control too (toolbar button, Ctrl+Alt+R releases). `tapkvm-server admin settings set` accepts `kvm.*` and `video.edid_profile` (validated like the GUI).
- **HDMI input mode picker (D45):** Settings → HDMI input mode chooses what the C790 offers the source: 1080p 30/25/24 Hz (24 also covers 23.976 film rate) or 720p 60/50 Hz, or automatic. Saving re-sends the EDID so the source switches right away. 1080p 50/60 is not offered (beyond the Pi Zero's capture link and encoder).
- **Remote keyboard/mouse for the HDMI source (D44):** on a Pi Zero the USB data port becomes a USB keyboard + mouse (USB gadget, created by tapkvm-netd; `setup-pi.sh` enables `dwc2` peripheral mode, `--no-usb-gadget` to opt out). Admins click and type on the Live preview ("Take control"): absolute or relative mouse, one controller at a time with take-over, keys released on release/disconnect/blur/10 min idle, audited. Settings → Remote control. New stream messages `kvm_*` (older clients ignore them).
- **Phone RTSP players (D43):** the camera now also serves RTP over **UDP** (what VLC and ExoPlayer-based apps try first), so free players like VLC for iOS/Android work with default settings; creating a login shows a **QR code** with the full stream address. Verified with ffmpeg and GStreamer over UDP and TCP.
- **Home Assistant (D43):** optional RTSP camera (`rtsp://<box>:8554/stream`, H.264 + Opus repackaged without re-encoding, Digest login, TCP only, home network/VPN only) for Home Assistant's Generic Camera and players like VLC; stream-only **Home Assistant logins** (created by an elevated admin, revocable, not TapKVM users); optional MQTT status card via discovery (HDMI input/signal, resolution, viewers, audio, recording, temperature, power, Wi-Fi) with an opt-in recording switch and HDMI-rescan button. Settings → Home Assistant. Tested with ffmpeg and a real Mosquitto broker.
- **`scripts/pi-check.sh`:** read-only hardware check on the Pi: overlay and its config.txt section, TC358743 probe, capture mode (classic or media-controller), HDMI mode, hardware encoder, CMA, swap, power/throttling, clock, network; `--capture` grabs 30 test frames. Writes a report to `/tmp/tapkvm-pi-check.txt`.
- **`scripts/deploy-pi.sh`:** install or update a Pi from the PC in one command (detects the Pi's CPU, builds, copies, runs the installer; `--check` runs the hardware check).
- **Media-controller capture kernels (D42):** EDID, DV timings and HDMI controls go to the TC358743 subdevice when `/dev/video0` is media-controller based, and the pad formats are set with `media-ctl` after each timing lock. Classic kernels are unchanged.
- **Apps: self-signed certificate warnings with Accept / Reject (D41).** First contact shows the fingerprint with Accept / Reject; a **changed** certificate no longer needs removing and re-adding the server — the app stops, shows old and new fingerprints and lets the user accept (re-pin, reconnect) or reject. `tapkvm-client play` asks on a terminal; new `tapkvm-client trust <server> [--fingerprint …]`.
- **Automatic clock correction and time-skew fix (D40):** netd adds DHCP-announced and router NTP servers to timesyncd; HTTPS-`Date` time from several agreeing sources when NTP is blocked; the clock never goes back behind the last trusted time after a power cut; an admin's browser time is used at sign-in (TOTP checked at the browser's time while the server clock is untrusted, then the clock is corrected); Settings → Time card with skew display, "Sync now" and "Set clock from this browser".
- **Server operations (D39, G1–G4, G6, G8–G10, G12–G14, G18):**
  - systemd `Type=notify` + `WatchdogSec=60` with a lock/DB health probe (hangs are restarted, not only crashes);
  - clock check (kernel NTP flag, implausible dates) on the dashboard, in TOTP errors and the log; setup enables `systemd-timesyncd`;
  - 10 one-time TOTP recovery codes (hashed; accepted wherever a TOTP code is; regenerate with elevation);
  - signed-in sessions view: web sessions and app sign-ins, sign out one or "everywhere else";
  - "no picture" diagnosis (no signal / unsupported mode / probably HDCP) on the dashboard and to clients as optional `Status.hint`;
  - alerts by webhook, ntfy or e-mail (via `curl`), batched, de-duplicated, retried while offline; test button;
  - scheduled daily/weekly backups through netd into a folder (USB), rotated; reminder after 30 days without a backup;
  - install your own TLS certificate (validated) and revert to self-signed;
  - client builds published on the server for `tapkvm-client update` (`/api/client/update`, `/api/client/download/{platform}`);
  - server-side recording to Matroska (no re-encoding; refuses the SD card; RAM folder capped at 100 MB);
  - Prometheus `/metrics` with a scrape token;
  - remote syslog (RFC 5424 over UDP);
  - power/throttling monitor ("power problem" warnings).
- **Web GUI:** attention banners, recording controls, backup schedule, TLS certificate, metrics token, client builds, sessions, alerts/syslog form, recovery codes, browser snapshot (PNG).
- **Clients** show the server's diagnosis hint (GUI overlay, headless log).
- **Client (G5, G7, G12):**
  - GUI volume slider and mute (keys **M**, **+**/**−**), remembered in `client.toml`; statistics overlay (**S**); PNG snapshot of the current picture (**P**, built-in encoder);
  - GUI A/V sync: audio follows the displayed video using frame pts (40 ms ahead / 80 ms behind dead band), reset on discontinuity, encoder restart and pause;
  - `tapkvm-client update [server] [--check]`: self-update from the server over the pinned connection, verified by size and SHA-256, atomic executable swap; the GUI shows a notice when a newer client is available.
- docs: feature-gap review (docs/HANDOVER.md § Feature gaps, G1–G18) and D39.
- **Packages (G11):** `scripts/package.sh` (`make package`) builds `.deb`s for `tapkvm-server` and the headless `tapkvm-client` (armhf from the ARMv6 build so it runs on every Pi, arm64, amd64), `TapKVM.app` + `.dmg` (macOS, ad-hoc signed) and a Windows zip with a per-user `install.ps1` (Start menu, Apps entry, `-Uninstall`). Installing the server package never runs the Pi setup; it points to `/usr/share/tapkvm/setup-pi.sh`. The client package ships an optional, disabled `tapkvm-client-tv.service` for Pi TV boxes. `scripts/package.sh verify-deb` installs and purges them in a clean Debian container.
- **Supply chain (G15):** `deny.toml` + `cargo deny check` (licenses allow-list, RustSec advisories, no OpenSSL, crates.io only) in `scripts/check.sh` (when installed; `--deny` to require, `--no-deny` to skip) and CI; `scripts/bootstrap.sh --with-deny` installs the pinned cargo-deny. `scripts/sbom.py` writes a CycloneDX 1.5 SBOM (`dist/sbom.cdx.json`) with purls, SHA-256 checksums and licenses; shipped in packages and releases.
- **Fuzzing (G16):** deterministic robustness tests (random + mutated inputs, round-trip/chunking invariants) for the Annex-B and Ogg parsers, `FrameHeader::decode` and `Control` JSON; a cargo-fuzz crate in `fuzz/` with four targets (docs/TESTING.md §1a).
- **Developer environment system** (D38):
  - `scripts/bootstrap.sh` (Linux: apt/dnf/pacman/zypper; macOS: Homebrew) and `scripts/bootstrap.ps1` (Windows): native, re-runnable setup with full logs in `logs/`;
  - project-local Rust (`scripts/rust-env.sh` / `rust-env.ps1`);
  - `scripts/doctor.sh` environment report;
  - `scripts/check.sh` verification gate (`--quick`, `--e2e`);
  - versioned git hooks (`.githooks`);
  - `scripts/dev-server.sh`;
  - `Makefile` shortcuts.
- **Takeover docs:** `AGENTS.md`, `docs/DEV.md`, `docs/HANDOVER.md`, `CONTRIBUTING.md`, `docs/devlog/`, this changelog.
- **Server `tapkvm-server`:**
  - HDMI capture via GStreamer subprocesses (TC358743 / UVC / macOS / Windows / test pattern);
  - input supervisor with recovery ladder and no-signal handling;
  - auto-quality ladder (1080p30 / 720p60 max);
  - multi-viewer hub with GOP cache and lag control;
  - Opus audio with I2S hot-detect;
  - EDID generator with 30→25 fps fallback.
- **Security:**
  - argon2id accounts, device tokens and pairing codes;
  - optional TOTP with replay protection;
  - 20-minute elevation for very serious actions;
  - CSRF, rate limiting, 30-minute web idle timeout;
  - hash-chained audit trail.
- **Storage:** whole database in RAM with read-back-verified flushes, previous generation kept, corruption fallback, data-dir lock.
- **Root helper `netd`:**
  - Wi-Fi watchdog and setup hotspot with captive portal;
  - SSH authorized_keys / keygen / sshd settings;
  - Linux users;
  - whole-filesystem file manager;
  - backup/restore, diagnostics, self-update with automatic rollback.
- **Admin CLI** `tapkvm-server admin …` over a root-only socket (works offline on the DB file when the server is stopped).
- **Admin web GUI:** Tailwind CSS 4, plain JS, strict CSP. Pages: dashboard, WebCodecs live preview, clients/users/devices, system, files, logs & audit, settings.
- **Native client `tapkvm-client`:**
  - GUI build (egui, openh264, pure-Rust Opus, cpal);
  - headless build (GStreamer hardware playback for Pis, record, stats);
  - certificate pinning, mDNS discovery, reconnect.
- **Deployment:** `scripts/setup-pi.sh` (Pi OS Lite, SD-card protection), systemd units, Docker images and compose files (server, CLI client, GUI client, e2e test), cross builds (static musl, zig), CI workflow, vendoring.
- **Tests:** in-process integration suites for the REST API (15), viewer WebSocket (9) and input supervisor with a fake `gst-launch-1.0` (4), plus new unit tests. 94 tests in total (from 60).

### Changed
- **Service account (D85):** the server runs as `tapkvm` (was `tapkvm`): random free system id, no password, no login shell. Existing installs are renamed in place by the installer. The deploy script now copies the project to a root-owned `/opt/tapkvm/src` instead of the login account's home.
- **The box's name follows your router:** links, QR codes, the first-run output and Home Assistant now use `<hostname>.<the domain your router hands out>` (for example `tapkvm.lan`) instead of always `.local`; `.local` remains the fallback and keeps working for discovery. `tapkvm-server name` prints it (D70).
- **Setup hotspot only where the hardware can do it:** boards without Wi-Fi, or with a Wi-Fi adapter that has no access-point mode, no longer try to start the hotspot every two minutes. The Wi-Fi page and the installer say why, and the Security checks page has a new *Setup hotspot* check.
- **Installer:** split into one file per step (`scripts/install/`); board and OS details come from the profiles, not from model-name checks. Same options and output.
- **Wi-Fi self-repair** reloads the driver the kernel reports for the interface (any chip), falling back to the board profile; it used to assume the Pi's `brcmfmac`.
- The largest source files are now directories, one file per area: `pipeline/`, `api/`, `db/`, `netd/`, `netd_admin/`, `kvm/` (no behaviour change; pinned by the snapshot tests and the access matrix).
- SSH key generator no longer offers ECDSA P-521: about 1 in 12 such keys couldn't be passphrase-encrypted with the ssh-key version IronRDP allows (found by the key test). Existing P-521 keys are still accepted.
- **HDMI-in default is now 720p 30 Hz (D58)** on new installs: the lightest load for a Pi Zero. The other modes, including Automatic (1080p30), stay in Settings → HDMI input mode.
- **Remote mouse defaults to relative (D44):** a standard USB mouse, like a wireless keyboard/mouse receiver (which works on the owner's DVR), is the most compatible; it moves in steps of 8 to stay below pointer acceleration. Absolute stays available in Settings → Remote control.
- **Project tooling is Rust now:** `scripts/sbom.py` and `scripts/upgrade-deps.py` are replaced by `cargo xtask sbom` (same SBOM content) and `cargo xtask upgrade-deps`; the Windows package zip is written by `cargo xtask zip` (reproducible). Python is no longer needed to build, test or package TapKVM. `.cargo/config.toml` (the alias) is now tracked; `scripts/vendor.sh` keeps it.

### Fixed
- **The .deb could not install:** it shipped only the top-level installer, not its steps, preflight checks, board and OS profiles. It now carries the complete tree, and the install tests check for it.
- The audit trail never recorded how an update ended (the job finishes after the server starts). The server now keeps checking while a job runs.
- **Restoring a backup did not restore the database:** the restored file was rejected as damaged (its checksum file described the replaced database), and a recent generation of the current database was loaded instead. Fixed, with a test. Restores and going back after an update now also keep every audit entry made in between.
- The access and audit tests never read the firewall's API file, so its routes weren't checked. A new test fails when an API file is missing from that list.
- Client builds without the desktop app (the Pi) no longer pull in the PNG library or warn that it is unused.
- The Fix button for *unencrypted video* was shown but refused by the server.
- Control messages with numbers too large for a 32-bit float (`1e39`, which became infinity) are now refused (found by the robustness test).
- **Privilege escalation (D60):** someone allowed to manage users could give themselves any permission through a group. Now nobody can grant what they don't hold, or act on a more powerful account.
- **Password changes** now end the account's other admin-page sessions.
- **Audit gaps:** device renames, "Sync now", the address of browser clock corrections, and Wi-Fi changes made from the setup hotspot are now in the audit trail.
- **HDMI hot-plug storm:** while waiting for a signal the Pi re-sent its EDID every 30 s, so a Mac never settled. Rescans now back off (30 s up to 10 min).
- **Encryption cost on the Pi Zero (D59):** the HTTPS server (web page, API, app streams) now prefers ChaCha20-Poly1305 on CPUs without AES hardware: 129 Mbit/s on a Pi Zero W against 8–9 Mbit/s for AES-GCM, which made a 6 Mbit/s stream use most of the CPU just to encrypt it.
- **Pi dropping off Wi-Fi under load (D57):** TapKVM now runs below the system's own services on the CPU (`Nice=5`, `CPUWeight=40`), so Wi-Fi, SSH and the root helper keep running when a 1080p stream with sound fills the single core of a Pi Zero.
- **Empty "Fixed level" quality list** when Settings was opened before the Dashboard had loaded.
- `scripts/pi-smoke.sh --frame out.png` saves one decoded frame and reports its brightness (tells a black source from a broken stream).
- **Slow-looking sign-in:** the Sign in button now shows "Signing in…" and ignores repeated clicks while the password is checked (about a second on a Pi Zero, on purpose); the server runs at most two password checks at once, so bursts of attempts queue instead of slowing every check, and answers "busy, try again" after 10 s.
- **Security review, part 2 (D51):** login floods no longer fill the audit trail; an attacker can't lock an admin out of their usual address; root no longer follows links in users' SSH folders; uploads and backup restores refuse links; the setup page needs the hotspot to be running; Wi-Fi profiles are deleted by UUID and passwords stay out of error messages; the Home Assistant stream limits unsigned connections and binds sign-ins to the address and URI; a clock pushed ahead can't purge the audit trail; the page's connection policy only allows this server; the desktop app refuses a server with no saved fingerprint.
- **Security review (2026-12-10):** app tokens could use the admin API (now watch only); signing out didn't end the browser preview, remote control or live log (now within 5–10 s); the authenticator could be enrolled without re-entering the password; pairing codes could be made for other admins without elevation; no global limit on wrong pairing codes; the version was sent before sign-in on the stream connection.
- **Sign-in page said too much:** it showed the software version and how to find or reset the admin password. Now only the form; `/api/info` no longer reveals the version before sign-in (apps don't need it). The setup hotspot page no longer names the credentials file.
- **Admin page on phones:** the header took a third of the screen and Settings text ran off the right edge. Tabs now scroll in one row, long values wrap, tables scroll inside their card, log rows stack.
- **Remote keyboard/mouse kept disconnecting** on the source: the USB link ran at high speed and the host reset it every few seconds to a minute. It now runs at full speed (USB 1.1, like a real keyboard); no reset since.
- **No video on Raspberry Pi OS Trixie (D46):** the hardware encoder refused to start (`Failed enabling i/p port, ret -3`) because of CBR rate control and duplicate profile/level settings; now VBR with the bitrate target and profile/level only in the caps. The capture caps now carry the colorimetry the device reports (fixes "Device wants bt601 colorimetry"). Verified on a Pi Zero W: 720p60 capture → hardware H.264.
- **HDMI input on Raspberry Pi OS Trixie:** the EDID was never written, so sources sent no picture: `v4l2-ctl` 1.30 dropped `--fix-edid-checksums` (TapKVM computes the checksums itself). Found on the first real Pi Zero W install.
- **Re-running the installer reset the setup-hotspot password** to the default (or to `HOTSPOT_PASSWORD`) even if it had been changed in the web GUI. It is now written only on a first install or when a new one is given.
- The installer no longer prints the hotspot password, and passes it to `tapkvm-server init` through the environment (`TAPKVM_HOTSPOT_PASSWORD`) instead of the command line. `deploy-pi.sh` asks for it on a first install (hidden, twice) and sends it as SSH input.
- Pi (32-bit musl) build warning: setting the clock no longer uses the deprecated `libc::time_t`; a time that doesn't fit is an error instead of wrapping.
- `pi-check.sh` falsely warned "TC358743 not in the running device tree" on the Zero W.
- **Remote keyboard (D44), found in a browser test:** Shift/Ctrl/Alt/Cmd are now taken from every key event too, so Shift+A arrives as a capital A even when the browser sends no separate Shift press (e.g. Shift held before the page had focus); keys whose code the browser leaves empty (on-screen/phone keyboards, some remote tools) are mapped from the key name.
- **EDID conformity:** the generated EDID failed `edid-decode`'s conformity check (no sRGB flag, no Video Capability Data Block, overscan flags). Fixed for every profile; sources can now signal RGB/YCbCr full or limited range (fewer washed-out pictures) and DVR menus are marked underscanned (not cropped).
- **Wi-Fi watchdog with a direct Ethernet cable:** any connected Ethernet used to count as "online", so with the Pi wired only to a DVR (no gateway) a Wi-Fi drop never brought up the setup hotspot. Ethernet now counts only when it has a default gateway; the status also reports `ethernet_link`.
- **Installer:** boot overlays are added under an `[all]` section; appended after a model filter such as `[cm4]` they would have applied to that model only.
- **Installer on Raspberry Pi OS Trixie:** keeps Trixie's own zram swap (`rpi-swap`) instead of adding a second zram device; setup guide notes the slow first boot and cloud-init.
- **Security:** wrong authenticator/recovery codes are now limited per user (5 per 10 min) at sign-in, elevation and TOTP-off; before, a known password reset the limiter and elevation had no limit.
- **Clock (D40):** browser-time corrections at sign-in could move the clock anywhere (incl. backwards); now forward-only, bounded, never below the last trusted time, and skipped when TOTP proves the server clock. Age-based pruning pauses while the clock is untrusted (a wrong clock could delete sessions/logs/audit); backward moves clamp TOTP steps; backups stay due if the last one is dated in the future. Unverified HTTPS time is capped and not trusted; the unverified fallback also covers stale-but-plausible clocks.
- Turning the authenticator off always failed when the session was not yet elevated (the code was consumed by the elevation prompt).
- Database flush could drop the "security change" flag for a write that arrived during the snapshot, or after a failed write (no 10 s retry).
- HDCP / unsupported-mode hint flickered and alternated between diagnoses.
- Signing out an app session didn't disconnect its live stream; a viewer's session no longer needs elevation to sign out.
- Recording did disk I/O on the async workers (a stuck USB drive could stall streaming); it now runs on its own thread with a bounded queue.
- Alerts: failed retries used up the hourly cap and dedup suppressed undelivered messages.
- Scheduled backup: the server could delete the DB snapshot while netd was still archiving it (timeouts aligned; netd refuses a missing snapshot).
- Server compared pre-release versions as text (rc.9 > rc.10), unlike the client.
- "Wi-Fi management is disabled" was shown for any missing system helper (files, SSH, backups…); clearer message.
- Test harness ignored the configured netd socket.
- Annex-B parser: SPS/PPS sent before an AUD were dropped while the access unit was still flagged as carrying config.
- Client Ogg writer: packets of 65 025 bytes or more were written as a corrupt page (now continued on the next page).
- Web self-update and rollback replaced `/usr/local/bin/tapkvm-server` even when another binary was running (e.g. the `.deb` in `/usr/bin`).
- Recordings: audio packets arriving together got duplicate timestamps.
- e2e: stale Docker volumes broke a second run; the HDMI-loss check no longer depends on timing.
- Non-16:9 sources (16:10, 5:4, ultrawide) were squashed into 16:9 by the quality ladder. Scaling now fits within 1920×1080 / 1280×720 while preserving the aspect ratio, with even dimensions.
- Adding or removing an SSH key rewrote `authorized_keys` with only the lines TapKVM could parse, **silently deleting comments, certificate keys and other key types**. Edits now change only the affected line; certificate keys are listed too.
- A bare IPv6 address (`fe80::1`) entered in the client became the unreachable `fe80::1:443`. It's now bracketed (`[fe80::1]:443`).
- The HTTP→HTTPS redirect mangled IPv6 `Host` headers (`[fe80::1]:80` → `https://[fe80/…`). Hosts are now parsed properly, and anything unexpected is rejected.
- The compiled GUI CSS changed whenever unrelated files (Rust code, docs) changed, because Tailwind scanned the whole repository. Scanning is now limited to the GUI files (29.9 KB, down from 31.3 KB).
- Clients sent `client_stats` before `auth`, so concurrent viewers were randomly rejected. The client now waits for `auth_ok`, and the server ignores harmless pre-auth messages.
- Offline database edits could be overwritten by a running server. They are now refused through an exclusive data-dir lock.
- Test-pattern pipeline failed on GStreamer installs without the pango plugin. The clock overlay is now optional.
- Cross-build and dev scripts failed with root-owned Docker cache volumes. The cache now lives in `.cache/cargo`.

### Security
- **Review against known IP-KVM bug classes (D87).** Fixed: the HTTPS clock check no longer drops certificate checking for errors an interceptor causes; Remote Desktop connections dropped before sign-in no longer leave a task that joins the next session; Remote Desktop loses remote control when the permission is removed; the desktop app never sends keys, text or power over the unencrypted video link; the root helper only packs files from the server's runtime folder into backups and diagnostics, and that folder is out of the file manager's reach; Home Assistant's *allow control* switch holds at once; no fixed `/tmp` names as root; secret files are 0600 before they are written.
- **Web terminal hardened:** *Lock* now ends an open terminal; at most two terminals at once; wrong or reused terminal links are audited and rate-limited; the account must exist and not be a system or expired account (checked when you save the setting); the root helper writes its own audit line (`terminal.shell`) for every shell.
- **Remote Desktop hardened:** answers home-network and VPN addresses only and listens on `server.bind`; a connection that doesn't sign in within 30 s is dropped; every rejected sign-in takes the same time and counts against the limiter.
- **Kernel modules:** names starting with `-` are refused and `modprobe` is called with `--`.
- The unencrypted-video port can't be set to the Remote Desktop port.
- SECURITY.md: an honest statement of what the root helper split protects, and one list of known limitations.
- **Dependencies:** `serde_json` 1.0.157 (RUSTSEC-2026-0649, -0650, -0659: RawValue validation bypass, nesting-limit bypass via crafted input, bool map keys); `serde` 1.0.230 and `pin-project-lite` 0.2.19 (previous versions yanked).
- **Accepted dependency advisories:** RUSTSEC-2023-0071 (`rsa`) and RUSTSEC-2026-0620 (`curve25519-dalek`), both only through the RDP server's ironrdp → picky, recorded in `deny.toml` with reasons and a 2027-03 review date; why neither applies is in SECURITY.md.
