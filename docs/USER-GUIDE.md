# TapKVM user guide

This guide is for the people who **use** a TapKVM box: the admin who manages
it, and the people who watch. [SETUP.md](SETUP.md) tells how to install it.
[OPERATIONS.md](OPERATIONS.md) tells how to operate and repair it.
[HARDWARE.md](HARDWARE.md) tells which boards work. Words in *italics* are
what you see on the screen.

**Contents**
1. [What TapKVM does](#1-what-tapkvm-does)
2. [Addresses and the first sign-in](#2-addresses-and-the-first-sign-in)
3. [The admin page at a glance](#3-the-admin-page-at-a-glance)
4. [Dashboard](#4-dashboard)
5. [Watch the picture](#5-watch-the-picture)
6. [People, apps and pairing](#6-people-apps-and-pairing)
7. [Control the HDMI source with mouse and keyboard](#7-control-the-hdmi-source-with-mouse-and-keyboard)
8. [Picture, sound and the HDMI input mode](#8-picture-sound-and-the-hdmi-input-mode)
9. [Record](#9-record)
10. [Home Assistant](#10-home-assistant)
11. [Alerts](#11-alerts)
    - 11a. [Firewall](#11a-firewall)
12. [Wi-Fi and the setup hotspot](#12-wi-fi-and-the-setup-hotspot)
13. [Time](#13-time)
14. [Security: what protects the box, and good habits](#14-security-what-protects-the-box-and-good-habits)
15. [System page: SSH, backups, certificates, updates, power](#15-system-page-ssh-backups-certificates-updates-power)
    - 15a. [Security checks](#15a-security-checks)
16. [Files](#16-files)
17. [Logs and the audit trail](#17-logs-and-the-audit-trail)
18. [Install and update TapKVM](#18-install-and-update-tapkvm)
19. [Problems and solutions](#19-problems-and-solutions)
20. [Words used in this guide](#20-words-used-in-this-guide)

---

## 1. What TapKVM does

TapKVM is a small box, usually a Raspberry Pi with an HDMI-input board.
You connect it to the **HDMI output** of a different device (a DVR/NVR, a
set-top box, a PC, a game console). The box sends the picture and sound over
your network to these places:

- the **TapKVM app** (the client) on Windows, macOS and Linux, also full screen on a Raspberry Pi 3B or newer with a desktop
- the **app for phones and tablets**: Android ([ANDROID.md](ANDROID.md)), iPhone and iPad ([IOS.md](IOS.md))
- the **Live preview** on the admin page (all modern browsers, also on phones)
- **Home Assistant** and phone video players, if you turn that on (§10).

The box can also act as a **USB mouse and keyboard** for the device that it
watches. Then you can operate that device remotely: open its menus, type its
password, draw its unlock pattern (§7).

Viewers share an encoded stream, so more viewers hardly make the box work
harder. The quality adapts to what your Wi-Fi can carry.

## 2. Addresses and the first sign-in

**The admin page:** `https://<box-address>` in a browser. For example,
`https://tapkvm.lan` (the device name followed by the domain of your router)
or `https://192.168.1.20`. Port 443 is the normal HTTPS port, so you do not
type it. `.local` names work on most home networks. If your network does not
resolve them, use the IP address. Your router shows it, or `hostname -I` on
the box.

**If the address changes:** a router can give the box another IP address. The
apps find the box again and save the new address. In a browser, use the name of
the box, or reserve a fixed address for it in the router.

**First sign-in, step by step:**
1. Find the admin password. The installer showed it, and the box keeps it. From the PC that installed it:
   ```bash
   ssh <user>@<box-address> sudo cat /root/tapkvm-admin-credentials.txt
   ```
   The file holds the username (six random characters), the password and the
   certificate **fingerprint**.
2. Open the admin page. The browser gives a warning that the connection is
   not private, or that the certificate is not trusted. This is normal.
   - The box made its own certificate, and nobody else can confirm a box in your house.
   - Open the certificate details. Compare its **SHA-256 fingerprint** with the one in the file.
   - If they are the same, continue (*Advanced → Proceed*).
   - If they are not the same, stop. A different device answers at that address.
3. Sign in with the username and the password from the file.
4. **Change the password:** *Password* (top right). Then remove the file with the first password.
   Open *Security checks → Checks*. Click *Fix* at *First admin password is no longer stored on the device*.
5. **Set up the authenticator:** *Settings → Security → Set up authenticator…*
   Scan the QR code with an authenticator app (Aegis, Google Authenticator,
   1Password, Bitwarden…). Enter the 6-digit code that the app shows.
6. **Keep the 10 recovery codes** that show next.
   - *Download (.txt)* saves them as a file, with the name of the box, your account and the date.
   - *Copy* puts them on the clipboard for a password manager. You can also write them down.
   - If you lose your phone, each code works one time in place of an authenticator code.
   - They show only this one time. *Settings → Security → New recovery codes…* makes a new set and cancels the old set.

After 30 minutes without activity, the admin page signs you out. The updates
of the page itself (status, graphs, viewers) do not count as activity.
When you control the source, or type in the web terminal or the serial
console, you are active. When you only watch, you are not. Thus a
tab that you leave open also signs out. A hidden tab stops its updates until
you look at it again.

## 3. The admin page at a glance

| Tab | Contents |
|---|---|
| **Dashboard** | Is the HDMI input OK, who is watching, stream, audio, device health, network, storage |
| **Live preview** | Watch in the browser. Take control of the source with mouse/keyboard/touch |
| **Clients & users** | Add an app with a pairing code. Accounts. Signed-in devices |
| **System** | Sub-pages: *Terminal & packages*, *Linux users & SSH*, *Storage & backup* (USB drives, network shares, backups, recordings), *Maintenance* (certificate, monitoring, updates, diagnostics, restart/reboot), *Restarts*, *Health*, *Hardware*, *Jobs*, *Automations* |
| **Files** | The files of the box (admins, elevated): browse, view, upload, download |
| **Logs & audit** | What happened (events) and who did what (audit trail) |
| **Security checks** | Sub-pages: *SOC 2* (the state of each criterion, and the evidence to download), *Checks* (the security settings of the device, each with *Fix* or *Open*), *Lynis* (scans and findings), *Fail2ban* |
| **Settings** | Sub-pages: *Security* (authenticator, sign-in rules and sessions, accepted risks, stream encryption), *Video & audio* and *Remote control*. Also *Network* (Wi-Fi, firewall, remote access, setup hotspot), *Integrations* (alerts, log forwarding, Home Assistant) and *Device* (time, what stays in memory). Each account with the admin page has *Security* with its own authenticator and signed-in sessions. The other cards need the permission to see settings. |

**The bell** (top right) shows tasks and alerts.
- A task is a long action that someone started, for example to turn on remote access or to run a job by hand. While it runs, the task shows its current step and progress. Then it shows its result. The button that started it shows the same step.
- An alert is a warning or error that needs an action (remote access lost, storage almost full, a scheduled job that failed). If the same problem occurs again, the count increases and no new line is added.
- You see what you started, and what needs a permission that you have. For example, a security officer sees remote-access work. An operator sees storage warnings, but not security tasks.
- The number on the bell is the number of items that you have not read. *Dismiss* hides an item only for you.
- The box keeps items for 30 days (at most 200). The audit trail keeps its own, longer record.

Top right: *Elevate* or *Lock* (*Lock* shows only while elevated, see below),
*Password*, *Sign out*. On a phone, a tablet held upright or in a
window narrower than 1024 px, *Change password* and *Sign out* are in the menu.

If the box does not answer for more than 10 seconds, a line at the top says
so. After an update, the page loads again by itself.

**Elevation.** Some actions run as the administrator of the box (root). These
include SSH and Linux users, files, backups and restore, certificates,
updates, reboot, and the remote-control and Home Assistant switches. For
these actions, the page asks one time for your **authenticator code** (or your
password if the authenticator is off). They then stay unlocked for
**20 minutes** by default (5 to 60, *Settings → Security → Sign-in sessions*).
*Lock* stops elevation early. The audit trail records everything that you do
while elevated.

**Risky actions ask first.** Some actions can cause harm, but you can still
want them. TapKVM does not refuse them. A dialog *Accept the risk?* tells what
can go wrong. *Go ahead* works only after you tick *I understand the risk*.

These actions ask, and TapKVM keeps your answer (for recordings, for each folder):
- recordings on a system disk that wears out (an SD card, eMMC or an unknown disk)
- more than 100 MB of recordings in memory
- video above what the board can do.

These actions ask each time:
- a restart that could not save first
- installing an older version
- a weak password
- alerts or audit entries sent unencrypted.

The audit trail has every answer. *Settings → Security → Accepted risks* shows
the kept answers, and *Reset* makes the action ask again.

**Two kinds of accounts.** *Admins* see all tabs. *Viewers* can only watch
in the apps. They cannot open the admin page. Groups give rights between the
two (§6).

## 4. Dashboard

The sections are in the sidebar on the left. On a phone, tap the menu button
(three lines) at the top left to open it.

The first row shows the device itself, updated every few seconds while the
page is open, with graphs of the last minutes:

| Card | What it shows |
|---|---|
| **System** | Name, model, processor, operating system, kernel, TapKVM version, uptime |
| **CPU** | How busy it is now, load, temperature, a graph, and a bar per core |
| **Memory** | How much is in use, a graph, swap, and how much TapKVM itself uses |
| **Network traffic** | In and out per network interface |
| **Storage** | How full the system disk is (and TapKVM's data disk, if separate) |
| **Network interfaces** | Each interface (Ethernet, Wi-Fi, USB adapter), whether it is up, its speed and address |
| **Disks** | Each storage device: SD card, eMMC, NVMe, SSD, hard disk or USB drive, with size and model |
| **Restarts** | needrestart's last check: services still on old libraries, whether the kernel needs a device restart (where needrestart is available) |
| **Brute-force protection** | fail2ban: on or not, addresses banned now and since it started (for those who may see Security checks) |
| **Health** | Power warnings (undervoltage), uptimes, the TLS fingerprint, the clock |

A bar turns amber at 75 % and red at 90 %.

More cards give the state of the other pages. You see only the cards for which
your account has the permission:

| Card | What it shows |
|---|---|
| **Security checks** | How many checks are OK, and the three most important ones that are not |
| **Network protection** | The firewall, remote access through the tunnel, and a route from Cloudflare that is not from TapKVM |
| **System health** | The result of the health checks, and each warning |
| **Keyboard and mouse** | If remote control is ready, who has control, and the firmware of the adapter |
| **Updates** | The version of TapKVM, the newest release, and the updates of the system |
| **Backup** | The schedule, the last backup and its result |
| **Jobs** | The jobs that failed, and the next one |
| **Tasks and alerts** | The five newest ones |
| **Last changes** | The six newest entries of the audit trail |

**Settings, System and Security checks have sub-pages**, listed under them in
the sidebar when you open one:

| Section | Sub-pages |
|---|---|
| **Settings** | *Security* (authenticator, sign-in times, signed-in sessions, stream encryption) · *Video & audio* · *Remote control* (keyboard/mouse, virtual media, power, serial console). Also *Network* (Wi-Fi, firewall, remote access, hotspot) · *Integrations* (Home Assistant, alerts, log forwarding) · *Device* (time, SD-card writes). Each account with the admin page has *Security* with its own authenticator and signed-in sessions. The other cards need the permission to see settings. |
| **System** | *Terminal & packages* (web terminal, packages, kernel modules) · *Linux users & SSH* · *Storage & backup* (USB drives, network shares, backup, recordings) · *Maintenance* (TLS certificate, monitoring, updates, Pico firmware, diagnostics) · *Restarts* · *Health* · *Hardware* · *Jobs* · *Automations* |
| **Security checks** | *SOC 2* · *Checks* · *Lynis* · *Fail2ban* |

Where this guide says *Settings → Remote control* and the like, look on the
sub-page that lists it above.

**Light or dark:** the *Theme* button at the bottom of the sidebar switches
between automatic (the same as your device), light and dark. The choice is
remembered in that browser.

| Card | What it tells you | Buttons |
|---|---|---|
| **HDMI input** | *Signal locked* with the resolution and frame rate, or *No signal*. A **Diagnosis** line shows the cause: source off or cable loose, unsupported mode, or *probably HDCP* (copy protection, see §19). **Copy protection** says if the source protects its video. A C790 tells it. Other capture devices do not | *Rescan input* (ask the source for its mode again), *Restart pipeline* (restart capture and encoding) |
| **Stream** | The quality being sent (resolution, frame rate, bitrate) and whether it adapts automatically | *Start recording*, *Recordings…* |
| **Audio** | *Audio streaming*, *Paused* (nobody watching), *No audio* (no audio wired, §8), or *Disabled* (HDMI sound is off in *Settings → Video & audio*) | |
| **Network** | Wi-Fi network and signal, addresses, hotspot state | |
| **Storage & integrity** | When settings were last saved to the system disk, audit chain status | *Save to … now* (names the detected disk, for example *Save to SD card now*) |
| **Connected viewers** | Who is watching, from where, with which app, and if hardware or software decodes | *Details* (if the person shares them), *Disconnect* |
| **Connected devices** | USB devices on the box, whether the HDMI source accepts the USB keyboard/mouse, and the HDMI mode. Also the devices on the network that the box talked to recently (hardware addresses only for people who manage the network) | |

Settings, users and logs live in memory and are saved to the system disk regularly
(and checked after each save) to spare it. *Save to … now* is
useful right before you unplug the box.

## 5. Watch the picture

### In the browser (Live preview)
*Live preview → Start preview.* For sound, tick *audio* (browsers allow sound
only after a click). The box can send no sound, because HDMI sound is off in
*Settings → Video & audio* or nothing is connected. Then the *audio* box shows
unticked and you cannot use it. Your choice comes back with the sound.
*Snapshot (PNG)* saves the current picture.

The preview uses the built-in video decoder of the browser (WebCodecs). Chrome,
Edge and Safari 16.4 or newer work. If a different browser shows no picture,
use one of these. The preview counts as one viewer.

*picture* sets how the picture fills the player:
- **Stretch** (default): the full area, whatever the shape of the source.
- **Fit**: the full picture, with bars.
- **Fill**: no bars, the edges are cut off.

*video decoding* is *Automatic* or *Software*. Select *Software* if the picture is
green, broken or black only in this browser. The processor of your computer then
decodes the video. This preview then gets at most 1080p at 30. Without a second stream,
all viewers get the same while it is open.
If the browser has no software decoder, the page says so and uses *Automatic*.

Clicks and the mouse follow the picture in every mode. *Full screen* also
works while you only watch. In full screen, a bar stays at the top, above the
picture. It has *Take control* / *Release control*, the picture mode, *Exit
full screen* and the status of the stream. When you leave full screen, you give
back the control that you took in full screen. Control that you took before
stays.

### The TapKVM app (Windows, macOS, Linux)
1. Start the app. Boxes on your network show under *On this network*. Over a VPN, type the address under *Add by address*.
   Away from home without a VPN, paste the pairing link there (§6).
2. The first time, the app shows the **certificate fingerprint** of the box with *Accept* / *Reject*.
   Compare it with the fingerprint on the admin page (*Dashboard → Health* or the credentials file), then accept.
   The app keeps it.
3. Sign in with a username and password. Or use a **6-digit pairing code** from the admin (§6).
   A pairing code is easier on a TV or for family members.

While you watch:

| Key / action | Effect |
|---|---|
| **F** or double-click | Full screen. **Esc** always leaves it, also while you control the source. To send Esc to the source, leave full screen or use the window. In full screen, one bar stays at the top. It has the menu, the toolbar with *Take control* / *Release control*, *Exit full screen* and *Quit*, and the status line. While you control the source, only **Esc** and **Ctrl+Alt+R** go to the app. Every other key goes to the source. When you leave full screen, you give back the control that you took in full screen. Control that you took in the window stays. A screen set to *Preferences → Full screen at login* shows the same bar |
| **M** / 🔊 | Mute / unmute |
| **+** / **−** | Volume |
| **S** | Statistics (frame rate, bitrate, video decoder, errors, audio sync) |
| **P** | Save a snapshot (PNG) to your Pictures folder |
| **R** / *File → Start recording* | Record the picture and sound into one video file (`.mkv`) in Videos/TapKVM, or to the snapshots folder set in Preferences. **R** again (*File → Stop recording*) stops |
| **🖱 Take control** | For people with the remote-control permission: mouse and keyboard go to the source (§7). **Ctrl+Alt+R** gives back control. With a relative mouse, **Ctrl+Alt+M** frees the pointer for the menus |

By default, the app **stretches the picture to the window**. *View → Picture
size* changes it for the box that you watch (*Stretch to window*, *Fit to
window*, *Fill window (crop)*, *Actual size (1:1)*). *File → Server settings…*
(or *Settings…* in the server list) keeps the choice for that box.

On Linux and macOS, the graphics chip of your computer decodes the video if its driver
can. If not, and on Windows, the app decodes in software. The setting *Video decoding* in
the preferences changes it: *Automatic*, *Hardware* or *Software*
([CLIENT.md](CLIENT.md#video-decoding)).

If the input or the network fails, **the last picture stays on the screen**
with a message (*No HDMI signal*, *Reconnecting…*). The app then continues
automatically.

More information (installation, recording, full screen at login, updates,
settings files): [CLIENT.md](CLIENT.md).

### Phones and tablets
There are these methods:
- The **TapKVM app for Android** (Android 13 or newer). Install
  `tapkvm-android-<version>.apk` from the release. Then select *Scan code* and
  scan the QR code of the admin page (§6). See [ANDROID.md](ANDROID.md).
  The app decodes the video in software. To use the video hardware of the
  phone, set *Video decoding* in the *More* menu of the viewer to *Hardware*.
  If the picture is then wrong or late, select *Software*.
  The app plays the sound of the box. *More* in the viewer has the volume, *Mute*,
  *Save snapshot* and *Start recording*. The files are in Pictures/TapKVM and
  Movies/TapKVM.
  At the first start, a page shows the permissions of Android with the reason for
  each. *Settings*, *Permissions* shows them later.
- The **TapKVM app for iPhone and iPad** (iOS 18 or newer). You build it on a Mac, because
  Apple lets only signed apps start: [IOS.md](IOS.md). It has the same functions. It uses the
  video hardware by itself, and its snapshots and recordings go to Photos.
- **Home Assistant app** (iOS/Android), if you use Home Assistant: §10.
- **Any RTSP player** (VLC, for example) on your home network or VPN. Turn on
  the camera stream (§10), and give the player its own Home Assistant login.
- The **Live preview** in the browser of the phone (Chrome/Safari).

### Several people at once
All viewers get the same stream. If the encoder has room for a second one, a slow or
weak viewer gets a lighter stream (*Second stream*, §8).

At most 6 can watch at the same time. Apps and browser previews count together. To change
this, set *Viewers at the same time* (1 to 100) in *Settings → Video & audio*. All viewers
share the *Uplink budget*, so increase it too.

With *Automatic* quality (§8), the box starts
at the best quality. If the Wi-Fi cannot carry all viewers, it goes down to
720p. When people leave, it goes up again.

## 6. People, apps and pairing

**Add a person who will only watch:** *Clients & users → Add a client*. Type a
name (e.g. `living-room-tv`), then click *Add client*. While you type, the
user name shows under the field. It has letters, digits and `. _ -`, and other
characters become `-`. TapKVM creates a viewer account and shows these items:
- a **6-digit pairing code** and a **QR code**, valid for 10 minutes. Enter the code in the app instead of a password. In the apps for phones and tablets, scan the QR code. For a box that the app saved already, select *Sign in* and type the 6 digits.
- a **pairing link** with *Copy*. In the desktop app, paste it under *Add by address*.
- the generated password, if you prefer it (it shows only one time).

**Pair over the internet:** while remote access is on (§12), the QR code and the
pairing link also hold the internet address of the box. Thus they add an app
that is not on your network. The internet address alone does not add a box.
Send the link only to the person who will use it. The code in it works one
time.

**Accounts:** *Clients & users → Users → Add user…*. Each user has
*Pairing code* (for one more app), *Access…*, *Reset password*, *Disable* /
*Enable*, *Delete*. Reset password, Disable and Delete ask first.

A reset asks one question and signs the user out of the admin page.
Then it shows how many sessions stopped. With the box *Also sign out their apps*, each app must sign in again with the new password.
Without it, the apps stay signed in until their sign-in ends or you revoke the devices.
*Cancel* changes nothing.
Disable signs the user out everywhere.

**Stream encryption** (*Settings → Security → Stream encryption*): the
preferred cipher (keep Automatic, unless you have a reason to change it). Also
*Unencrypted video on the local network*, for boards that are too slow to
encrypt. With that setting on, the apps at home get the picture unencrypted.
Anyone on your network could watch it. Sign-in and remote control stay
encrypted. The Security checks page shows this setting as a failed check until
you turn it off.

**Who can do what: groups:** *Access…* opens a list of groups to tick:
- **Viewer:** watches in the apps. Cannot open the admin page.
- **Operator:** live preview, remote control, power (wake, power button), recordings, HDMI input, event log.
- **App operator:** watches and controls the source from the apps only. Cannot open the admin page.
- **Auditor:** read-only: dashboard, users, settings, event log, audit trail, security checks.
- **Security officer:** security checks and fixes, certificates, encryption and sign-in rules. Reads the audit trail and log. Cannot manage users or the system.
- **User manager:** adds and removes watch-only users and their devices (for example new TVs or staff phones).
- **System administrator:** network, settings, updates, backups, files, SSH and the web terminal. Also the HDMI input, power, virtual media, the serial console and the event log. Cannot manage users or read the audit trail. Files and SSH give full control of the device, so select these people carefully.
- **Administrator:** everything.

You can give only the permissions that you have yourself. You cannot change,
reset, disable, delete or sign in as a person who has permissions that you do
not have. A password change signs that account out of the admin page in all
other places. To sign out your apps too, tick *Also sign out my apps* when you
change your password. If you do not, they stay signed in until their sign-in
ends or someone revokes them under *Devices*. [ACCESS.md](ACCESS.md) has the full list of the
permission that each action needs.

You can make your own groups under *Permission groups → New group…* (for
example "Front desk: watch and take control"). For single exceptions, open
*Extra permissions* in *Access…* and tick single permissions. Changes apply
immediately, also to people who are signed in or who watch. Permissions marked
*serious* need a confirmation with your password or authenticator.

TapKVM does not remove the last person who can manage users. People see only
the tabs that they can use. To sign one person out of every browser and app,
run `sudo tapkvm-server admin user logout <name>` on the box. You cannot delete
a group that still has members (move them first). *Delete* asks first.

**Devices:** every app that signed in, with its last address and time.
*Rename* helps you to tell them apart. *Revoke* disconnects the app
immediately. It cannot connect again without a new sign-in. Revoke a lost
laptop or a phone that you sold. *Remove* deletes the entry (it asks first).

Each app must sign in again after 90 days (default, *Settings → Security →
Sign-in sessions*).

**Your own sign-ins:** *Settings → Security → Signed-in sessions* shows the
browsers and apps signed in as you. If you signed in on a computer that is not
yours, use *Sign out everywhere else*.

## 7. Control the HDMI source with mouse and keyboard

The box can act as a **USB mouse and keyboard** for the device that it
watches. You click, type and drag in the Live preview (or the desktop app),
and the device reacts as if you sat in front of it. Typical uses are the menus
of a DVR, its password or its unlock pattern.

**Connection (Zero 2 W. Other boards: [HARDWARE.md](HARDWARE.md)):**
use a USB **data** cable (not a charge-only cable). Connect it to a free USB
port on the device. On the Zero, use the port with the label **USB** (the
middle port, not *PWR IN*). Your wireless mouse/keyboard can stay connected, and both
work.
- **One cable:** the USB port of the device can also supply power to the Zero.
  Leave *PWR IN* empty. Set *Settings → Remote control → Power for the board*
  to *From this USB cable only*. Look for undervoltage on the dashboard. The
  box then restarts each time the device restarts.
- **Separate power:** supply power to the Zero through *PWR IN* as usual.

Details: [SETUP.md §10](SETUP.md).

**Turn it on:** *Settings → Remote control → Enable remote keyboard/mouse* →
*Save* (asks for elevation). When the device accepts the box as a
keyboard and mouse, the card shows *ready*.
- If this machine has no USB device controller, the card says "Not available
  on this hardware" with the reason. TapKVM refuses the switch. Use an
  external adapter (*What plays keyboard and mouse*). A Raspberry Pi Pico or
  Pico 2 is a good one: three wires and one file. [WIRING.md](WIRING.md) shows
  the wires.
- *Firmware of the Pico* shows its version. *Update* installs the version of
  this box over the wires, and nobody touches the Pico ([firmware](../firmware/README.md#update-from-tapkvm)).
  *System → Maintenance → Pico firmware* gets the newest version from GitHub, or installs the same version again.
- The same kind of note shows on *Video quality* (no capture device or
  encoder) and *Audio* (no sound card).
- TapKVM looks again each time the page opens. Thus it finds a device that you
  connect later, without a restart.

**Use it:**
1. *Live preview → Start preview → Take control.* One person controls at a time.
   The audit trail records every control session.
2. **Mouse:** move, click, right-click, scroll and drag on the picture.
3. **Touch (phone/tablet):** tap = click. Touch and move = drag (**draw an unlock pattern** this way).
   Touch and hold still = right-click (menu).
   In the apps, a tap with two fingers is a right click, and two fingers turn the wheel.
   *More*, *Gestures* on a phone or tablet shows all of them. A touchscreen of a computer has the same gestures.
   With a relative mouse, one finger moves the pointer. To drag, tap, then touch again and move.
   A real mouse at a tablet works as a mouse, with its right button and its wheel.
4. **Keyboard:** while you control the device, your typing goes to it.
   A real keyboard at a tablet works too. In the apps, Ctrl+Alt+R gives control back.
   For phone keyboards, or to send a password in one step, type it in *Type text to send*.
   Tick *show* to check it, then push *Send text*.
   The buttons *Enter*, *Esc*, *⌫*, *Tab* and the arrows send those keys.
   - **Keyboard layout.** When TapKVM types for you (*Send text*, *Paste my
     clipboard*, macros), it must know the layout of the *device*. Set it in
     *Settings → Remote control → Keyboard layout of the source* (US, UK,
     German, French, Spanish, Italian). If pasted text has the wrong
     characters (`z` and `y` changed, `"` instead of `@`), check this
     setting. TapKVM skips characters that have no key in the layout, and
     shows them under the picture. Italian has no key for `` ` `` and `~`.
   - **Macros.** Saved key sequences. Any person who can control can run them
     with *Run macro* under the picture. An administrator writes them under
     *Settings → Remote control → Macros*, one step on each line. A step is a
     key or combination (`Enter`, `F2`, `Ctrl+Alt+Delete`, `Win+R`), `type some
     text`, or `wait 500` (milliseconds). When you release control, a running
     macro stops. **Do not put passwords in a macro**: every person who can
     change settings can read it, and it is in backups.
   - If the device loses characters from long pasted text, increase *Pause
     after each typed key*.
5. **Gamepad / joystick** (USB or Bluetooth Xbox, PlayStation and similar pads).
   Push a button one time, so that the browser sees the pad.
   The page then shows *Gamepad: <name>*:

   | Pad | Does |
   |---|---|
   | Left stick | moves the pointer (further = faster) |
   | Hold RT / R2 | slow, precise pointer |
   | A / Cross | left click. Hold it and move = drag (unlock pattern) |
   | B / Circle | right click (menu) |
   | X / Square, Start | Enter |
   | Y / Triangle, Back / Share | Esc |
   | D-pad | arrow keys |
   | LB / RB or right stick | scroll |

6. When you are done, click *Release control* (when you close the page, it also releases control).

**Keep the device awake** (*Settings → Remote control*): set a number of
seconds. At that interval, TapKVM moves the mouse a very small distance, so the
device does not blank its screen or lock. It does this only while nobody
controls the device, and the pointer goes back to where it was. If the device
must lock itself when nobody is there, keep it at 0 (or empty). In this card,
an empty number field means the default, which shows greyed in the field.

**Screenshots:** *Snapshot (PNG)* under the live picture on the admin page,
or *Snapshot* in the desktop app (**P**). The app saves it to your Pictures
folder, or to the *Snapshots folder* set in the preferences. In the apps for phones and
tablets, it is *More*, *Save snapshot*.

**Serial console** (*Settings → Remote control → Serial console*). For devices
that have a serial port, this page shows their text console (boot messages,
login prompt), also when the screen shows nothing.
1. Connect the serial port of the device to the TapKVM board (USB-serial cable, or the UART pins of the board).
   See the hardware guide.
2. Tick **Enabled**, and select the **port** and the **speed** that the device uses.
   115200 is the most common, and older equipment uses 9600. Then save.
3. **Open console.** Push Enter to get a prompt. **Send break** is for the Linux SysRq and some boot monitors.

One person at a time can use the console. It closes when you sign out, after
15 minutes without typing, or if the cable is disconnected. *System
administrator* and *Administrator* (permission *Serial console*) can use it,
with your password or authenticator code. The audit trail records each open
and close, but not what you type.

**Power** (*Settings → Remote control → Power*). Turn the device on and off
from here. *Live preview* has the same buttons for each account with the
permission *Power*.
- **Wake (network):** enter the network card address (MAC) of the device one
  time. The device must support Wake-on-LAN, have it on in its own settings,
  and be on the same network. No wires are necessary.
- **Power button / Force off / Reset button:** these need a pin of the TapKVM
  board connected to the power-switch header of the device. See the hardware
  guide.
  - *Power button* is a normal press. It turns the device on, or asks it to shut down.
  - *Force off* holds the button until the device is off. *Reset* restarts the device immediately.
  - Both lose unsaved work, and both ask again for your password or code.
- **Is it on?** shows if the power LED of the device is also connected to a pin.
- **Connection:** for each of the three, select the GPIO chip (by its label,
  e.g. `pinctrl-bcm2835`) and the line.
  - The form shows the name of the line. It gives a warning when a different part of the board uses it.
  - **Use board defaults** fills in the pins that the profile of your board suggests. Check them before you connect wires.
  - **Read the LED now** tests the LED line before you save. If the LED value is wrong when the device is off, set its *pull resistor*.
- **The card is in another board:** the buttons stay off, because the same pin can do
  something else there. Check the wiring and the lines, then select **Confirm the pins**
  (D193). As root: `tapkvm-server admin power confirm-pins`.
- In the desktop app, **Control → Power** has *Wake over the network* and *Press the power button…*.

*Operator*, *System administrator* and *Administrator* (permission *Power*)
can use it. A change to the connection settings needs the security
permission. The audit trail records everything.

**Virtual media** (*Settings → Remote control → Virtual media*, Pi Zero and
other boards with a USB device port). This shows a disk image or an ISO file
to the device as a USB drive or CD-ROM. Thus you can boot, install or update
the device from here.
1. *Settings → Remote control*: tick **Virtual media** and save. The keyboard and mouse connect again one time.
2. **Upload image** (`.iso` or `.img`), or put files in the folder that the page names.
   Images use SD-card space, and the page shows the free space.
3. **Insert as CD-ROM** or **Insert as disk**. A CD-ROM is read-only.
   ISO files over 2.3 GB work only as a disk. *…writable* lets the device change the image file.
4. When you are done, click **Eject**. While virtual media is on, the *Security checks* page reminds you.

The *Administrator* and *System administrator* groups (permission *Virtual
media*) can use it. Insert, upload and delete ask again for your password or
authenticator code. The audit trail records everything.

**Mouse type** (*Settings → Remote control*):
- *Relative* (default, D240): acts as a normal USB mouse, and works with almost every device.
  - The pointer follows your movements. If it drifts from where you point, push *Re-home pointer*.
    This moves the pointer to the top-left corner and then back in step with you.
  - *Pixels per mouse step* adjusts the speed.
  - **With a real mouse, click the picture one time to capture your mouse** (the page says so).
    After that, your movements go to the device as from a mouse connected to it.
    They go at full speed, with the pointer acceleration of the device. **Esc** releases the mouse.
  - Touchscreens and the gamepad keep the point-and-tap behaviour.
- *Absolute*: clicks go to the exact point. It is the best type for a computer.
  Many DVRs take the clicks but ignore the movement. If the pointer does not move
  on your device, select *Relative*.

**USB speed:** keep *Full speed* (USB 1.1, as on a real keyboard). If the
device frequently loses the keyboard/mouse, check this setting first, then the
cable. *High speed* (USB 2.0) and *Super speed* (USB 3, some other boards) are
available if a device needs them.

**Power and current:** *Power for the board* tells whether the box has its own
power supply or gets power from this cable. *Current to request* is the
current that the box asks the device for. This is 100 mA with its own supply,
and 500 mA from the cable (at most 500, or 900 at super speed). When you save
any of these settings, the keyboard/mouse connects again one time.

**Keys that your browser or computer keeps** (Ctrl+W, Ctrl+T, Alt+Tab, the
Windows key, Ctrl+Alt+Del): select them under *Send keys*, or push *Full
screen*. In Chrome and Edge, the page then also gets those keys and sends them
on (hold **Esc** to leave full screen). The *Ctrl / Alt / Shift / Win* buttons
stay held until you tap them again. On a phone, tap *Ctrl*, then type `c` for
Ctrl+C. *Paste my clipboard* types the clipboard of your computer into the
device (passwords, commands). You cannot copy text *from* the device, because
it is a picture.

The same works from the **desktop app**: *🖱 Take control* in the toolbar.
**Ctrl+Alt+R** releases control. While you control the device, the shortcuts
of the app (F, M, S, P) are off, so the keys go to the device.

### Where recordings and backups go

In *System → Storage & backup*, recordings and scheduled backups each have a **Where** list and a sub-folder:

- **USB drive**: connect it, open *USB drives*, and push **Use**. TapKVM mounts it now, and each time you connect it. Before you disconnect it permanently, push **Stop using**. If something still uses the drive, TapKVM says so and keeps it: do not disconnect it then.
- **Network share**: add it under *Network shares* first. TapKVM writes as its own service account (`tapkvm`), so the share must let that account write.
  - Some NFS servers map root to nobody (`root_squash`, the default). On these servers, export the folder with `all_squash,anonuid=<tapkvm's uid>,anongid=<its gid>`.
  - If TapKVM cannot write to a folder, the page names the uid.
- **This device**: good on a PC or a board with an SSD. On an SD card, eMMC or an unknown disk, TapKVM asks you to accept the wear risk first, one time for each folder. Settings → Security → Accepted risks lists it, and *Reset* asks again.
- **Memory** (recordings only): up to about 100 MB, less on a board with little memory. Lost at restart.

TapKVM creates the sub-folder for you (for example `tapkvm/recordings`). While you type, the line under the list shows the folder.

## 8. Picture, sound and the HDMI input mode

**Video quality** (*Settings*): *Automatic* (recommended) selects the best
level that the network can carry for all viewers. To force a level, untick it.

*Viewers at the same time* is how many apps and browser previews can watch together.
It is 6 until you change it. The next viewer sees "server full". A change counts from
the next viewer on, and nobody loses the picture. With more viewers, increase the
uplink budget too.

*Uplink budget* is the total bandwidth that TapKVM can use for all viewers
together. Each board has a recommended top bitrate:
- A Zero 2 W sends at most 4 Mbit/s, and a Pi 3 at most 5 Mbit/s.
- A Pi 4 and newer have no limit. Some other boards have one, and the page shows it.

*Largest video* is the largest picture that viewers can get. *Automatic* uses what
the encoder of the box can do. On a Raspberry Pi, this is 1080p at 30 or 720p at 60.
A PC with a good graphics card can send 1080p at 60, 1440p at 60 or 4K at 30.
For more than 1080p at 30, all of these must be true:
- The source sends it, and the capture card can capture it. Set the mode in *Capture card mode*.
- Each viewer of the main stream can play it. Home Assistant always gets the main stream, and it brings all viewers to 1080p at 30. An older app does the same if there is no second stream.
- The uplink budget is high enough. The line below the budget shows what the best level needs.

While nobody watches, the box makes at most 1080p at 30 to save power. The first viewer that can
play more gets the larger picture after about a second. A recording also brings it back. To keep it all the time, turn off *Automatic (recommended)* in *Video quality* and select level 0.

Each change of the level stops the picture of all viewers for a moment. If viewers come and go
often, the larger picture thus comes back later each time, after at most 10 minutes. The line *Note* in
*Dashboard → Stream* shows the time.

If the encoder is too slow in use, TapKVM goes back to 1080p at 30. It does the same
if the capture card gives no picture in its better mode. A faster USB port can help. The line *Note* in
*Dashboard → Stream* shows the reason. *Dashboard → Connected viewers* shows what each viewer can play.

*Second stream* gives a light stream (720p at 30) to viewers that cannot follow the
main one. The others keep the full picture, if the uplink budget is enough for both streams.
- *Automatic* uses it if the encoder has enough reserve, for example on a PC with a
  good graphics card. It never does on a Raspberry Pi.
- *On* also uses it with less reserve. If the encoder cannot do it, the page shows the reason.
- *Off* gives all viewers the same stream. One weak viewer can then lower the picture for all.

A viewer gets the light stream if it cannot play the main one. It also gets it if its
connection is slow for 3 seconds while others keep up. It gets a smaller main stream at once.
It tries the larger one again later, but only if the uplink budget has room for it.

The picture stops for a moment when the light stream starts. *Dashboard → Connected viewers*
shows who gets which stream, and why. Recordings always use the main stream.

*Details* shows the device of a viewer: the app, the system and the model, what decodes the video, and why it is not the
hardware. The button appears only if the person at the device allows it with *Share diagnostics*. Each box has its own switch:
- Android, iPhone and iPad: open the box, then *More*, *Share diagnostics*.
- Desktop app: *Server settings*, *Diagnostics*.
- Admin page: *share device details* in the live preview.

The same window shows how the stream plays there. The app sends numbers after six seconds and then each ten seconds, and the
box checks them. *Check* names a fault with an advice, for example a device that is too slow or a network that stops. The
table has the last two minutes. It works in your network and through remote access, always encrypted.

**After the device left**, open *Clients & users*, *Devices* and select *Diagnostics*. The box keeps the last 10 connections
of each device for 30 days. It deletes them when the person turns *Share diagnostics* off. If the device is not connected
then, the box deletes them at its next connection. On the command line, use `sudo tapkvm-server admin device reports <id>`.

TapKVM asks for your code or password first, and the audit trail records each look. An app of version 1.7.1 and the live
preview are not kept: the box forgets their details when they disconnect.

*Video encoder* selects the part of the box that makes the video:
- *Automatic* is correct for most boxes. It uses the first encoder that works.
- *Software only* uses the processor. Try it if the picture is broken in all apps.
- The other entries are the encoders that passed the test of TapKVM.

The picture stops for a moment when you change it. The server does not restart.

**HDMI input mode** (*Settings → Video & audio*): the resolution that the box asks the source for:

| Mode | Best for |
|---|---|
| **720p, automatic rate** (default) | 720p at the rate that your source sends. If a connected source shows no picture, the box tries other rates for 15 s each. It tries 30 Hz first (lightest for a Pi Zero), then 60 and 50 Hz. Next time, it tries the rate that worked first |
| 720p 30 Hz | Lightest load on a Pi Zero: menus, camera grids, a desktop |
| *Automatic* | 1080p 30 Hz. If the source cannot send it, 25 Hz |
| 1080p 30 / 25 Hz | Detail (camera grids, text) |
| 1080p 24 Hz | Films (also for 23.976 Hz) |
| 720p 60 / 50 Hz | Smoothest menus and mouse pointer, recommended while you control a DVR |
| 1600×900, 1440×900, 1280×800 at 60 Hz (16:9, 16:10) | Computers and laptops with those screens: they send their own size |
| 1280×1024, 1280×960, 1024×768, 800×600 at 60 Hz (5:4, 4:3) | DVRs, servers, BIOS screens and older PCs |

Each entry in the list shows its shape. The box captures the computer modes at
60 Hz and streams them at up to 30 frames a second.

*Save and re-detect* sends the new mode to the source. The picture goes away
for a few seconds while the source changes. Some devices send only what their
own menu is set to. On these devices, set the same resolution in their menu.
1080p at 50/60 Hz is not available on a Pi with the C790, because the board
and the Pi Zero cannot capture or encode it.

**Capture card mode** (*Settings → Video & audio*): with a USB or PCIe capture card, this
replaces the HDMI input mode. The list shows the sizes and frame rates of your card.
- *Automatic* is correct for most cards.
- Select *1280×720, 60 Hz* for the smoothest mouse pointer.
- *Automatic* starts with 1080p at 30. It uses a larger or faster mode when three things permit it:
  the video encoder, *Largest video* and the *Uplink budget*. It takes only modes with the shape 16:9.
- With the default budget, *Automatic* uses 1080p at 60 on a fast PC. For 1440p at 60 or 4K at 30, increase the budget.
- If you connect another card that does not have the saved mode, TapKVM uses the nearest one.

If you disconnect the card, the dashboard shows it. The picture comes back when you connect the card again.

**What the box accepts** (C790 and other TC358743 boards), whatever mode you select above:

| The source sends | Result |
|---|---|
| 1920×1080 at 24, 25 or 30 Hz | Shown as it is |
| 1280×720 at 24 to 60 Hz | Shown as it is |
| 1280×1024, 1280×960, 1280×800, 1024×768, 800×600, 640×480, 1440×900, 1600×900 at 60 Hz | Shown in its own shape. Above 720 lines, at up to 30 frames a second |
| 1920×1080 at 50 Hz, 1600×1200 at 60 Hz | Fits the limits of the board. If no picture arrives, the page says so |
| 1920×1080 at 60 Hz, anything larger | Not possible with this board. The page shows which mode arrived |

**DVRs and recorders.** Most send one fixed mode from their own display menu,
and ignore what the box asks for. Two important points:
- **The picture is not 16:9?** The recorder sends a 5:4 or 4:3 mode
  (1280×1024 and 1024×768 are common defaults). The box shows it in its real
  shape. For a 16:9 picture, set the display resolution of the recorder to
  **1280×720**. Do not select 1920×1080 unless the recorder can send it at 30 Hz.
- **The pointer does not move?** Recorders usually ignore an absolute mouse.
  Set *Mouse type* to **Relative** (section 7).

**Audio** (*Settings*): *Stream HDMI audio*. With the C790 board, sound needs
its extra audio wires connected to the Pi ([SETUP.md](SETUP.md)). Without them,
viewers see *No audio*. When you connect them, sound starts automatically. If a
USB grabber has its own sound, the box uses it automatically.

Over Wi-Fi, the
viewers and the browser keep a little more sound in the buffer after a
dropout. They fade over gaps instead of clicking.

## 9. Record

*Dashboard → Start recording*, or *System → Storage & backup → Recordings*.
TapKVM copies the live stream into `.mkv` files (video and audio as they are,
no quality loss).
- Recordings on a system disk that is an SD card, eMMC or of unknown kind
  **ask first**, because they wear out the flash. Use a USB drive, a network
  share, or memory (up to about 100 MB, less on a board with little
  memory, lost at reboot) if possible. After you accept, a
  folder does not ask again until you reset it (Settings → Security → Accepted
  risks).
- TapKVM refuses a network share or USB drive that is not mounted ("nas is not
  mounted"), for recordings and for scheduled backups. It does not write to the
  empty folder on the system disk instead.
- A new file starts after each change of the picture size or the quality. If nobody watches
  when a recording starts, TapKVM first starts the video again with the best level. The first
  file then starts about a second later.
- *stop after … min* stops the recording automatically. Empty = until you push *Stop*.
- Watch or download recordings from *Recordings…* or *Files*.
- On a Pi Zero with remote control on, the USB port is in use. Use the RAM
  folder or a different box.

## 10. Home Assistant

There are two independent parts. Both are off until you turn them on in
*Settings → Integrations → Home Assistant*:

**Camera (RTSP):** the HDMI picture as a camera in Home Assistant (and in any
RTSP player such as VLC).
1. Tick *Offer the camera stream* → *Save*. The *Stream address* shows, e.g. `rtsp://tapkvm.local:8554/stream`.
2. *Add Home Assistant login*: TapKVM shows a username and password **one time**.
   This login can watch the camera and do nothing else.
   You can revoke it at any time, and its stream stops immediately.
3. In Home Assistant, select *Settings → Devices & services → Add integration → Generic Camera*.
   Set the stream source to the address, with that username and password. Set *RTSP transport* to TCP.
- Keep *Also allow public internet addresses* off. The camera stream is not
  encrypted, so keep it on your home network or VPN.
- Home Assistant shows cameras to **every** Home Assistant account in your
  house. It has no permissions for each camera.

**Status card (MQTT):** a "TapKVM" device with sensors (HDMI input, signal,
resolution, viewers, audio, recording, temperature, power, Wi-Fi). Use it for
dashboards and automations ("notify me when the HDMI signal is lost").
1. In Home Assistant, install the **Mosquitto broker** add-on and create a user for TapKVM.
2. In TapKVM, tick *Send status to Home Assistant*.
   Enter the broker (`homeassistant.local`), port 1883, that user and password → *Save*.
3. The device shows automatically in Home Assistant under *MQTT*.
   While TapKVM connects, the status next to the title of the card updates automatically.
4. To keep the saved password, leave the password field empty.
   If the broker stops asking for a password, tick *Remove the saved password* and save.
5. *Allow control from Home Assistant* adds a recording switch and an HDMI rescan button.
   It also adds *Wake source* and *Source power button*. The audit trail records each use.

More details, step by step: [OPERATIONS.md § Home Assistant](OPERATIONS.md).

## 11. Alerts

*Settings → Integrations → Alerts & log forwarding.* The box tells you when
something needs attention. Examples are an HDMI input lost for a minute, a
failed save to the system disk, and audit problems. Others are a fallback to
the hotspot, undervoltage, and a wrong clock. The box collects messages and sends at most
one for each message every 30 minutes. If the box was offline, it tries again.
Select one or more of these:
- **Webhook** (a URL that gets JSON. Home Assistant webhooks work).
- **ntfy** (push notifications to your phone: `https://ntfy.sh/<a-long-secret-topic>`).
- **E-mail** through the SMTP server of your mail provider.

*Send test alert* checks the setup. *Remote syslog* copies the log to a
different machine (optional). The card *Audit trail forwarding* on the same page
sends a copy of each audit entry to a syslog server or a SIEM. Each recipient gets one copy, also if you type
the address two times. To keep the saved SMTP password, leave the field empty.
*Remove the saved password* deletes it.

Alerts and audit entries name users and network addresses. Some destinations
send them unencrypted: an `http://` webhook or ntfy address, remote syslog over
UDP, and audit forwarding to `udp://` or `tcp://`. When you set them, they ask
you to accept that risk. `https://` and `tls://` do not ask.

## 11a. Firewall

*Settings → Network → Firewall*. While the firewall is **on**, the network can
reach only the ports in its list. It blocks all other ports on the device.

- **SSH and the admin page** are always open, so the firewall cannot lock you out.
- **The TapKVM features** (the camera stream for Home
  Assistant, unencrypted video) open their port when you turn them on. They
  close it when you turn them off. You do not have to do anything by hand.
- **Your own rules:** a port, tcp or udp, optionally only *from* one address or
  network (for example `192.168.1.0/24`), and a note. *Close* removes a rule.
- **Safety net:** after each change, the page checks that it can still reach
  the device. If it cannot, the device puts back the previous rules within a
  minute.
- The firewall is **off** until you turn it on. The Security checks page shows
  that as a failed check with a **Fix** button.
- From SSH: `sudo tapkvm-server admin firewall status`, `on`, `off`,
  `allow 8080/tcp --from 192.168.1.0/24`, `deny 8080/tcp`.

If the device also runs ufw or firewalld, they continue to work. Their rules
also apply, and the page tells you.

## 12. Wi-Fi and the setup hotspot

*Settings → Network → Wi-Fi*: *Scan*, select a network, enter its password,
then *Connect*. For a network that does not broadcast its name, use *Other
network…*, and type its name and password. *Hidden network* stays ticked, so
the box looks for the network by name. The box tries the *Saved networks* in
order.

**Setup hotspot.** The box can fail to reach a saved Wi-Fi for 2 minutes (new
router, changed password, new house). It then opens its own Wi-Fi network
(*TapKVM-Setup-…*, with the password that you chose at install):
1. Connect a phone or laptop to it. A sign-in page opens automatically. If it does not, open `http://tapkvm.setup` in its browser.
2. Select your network, enter its password, then *Connect*. The hotspot closes while the box connects.
   - If the connection fails, the hotspot comes back within a minute.
     Connect to it again. The open page shows the cause in a dialog, and shows the form again.
   - Before the page sends anything, it shows errors in red under the field.
     This is for a name longer than 32 bytes or a password shorter than 8 characters.
   - Wi-Fi names and passwords are counted in bytes. Plain letters count 1, accented letters and emoji 2 to 4.
   - *Show the password* shows what you typed.
3. While nobody uses the hotspot, the box tries the saved networks again every 5 minutes.
   Thus it also recovers automatically after a router failure.

**Turn Wi-Fi or Bluetooth off:** *Settings → Network → Wi-Fi and Bluetooth*. For Wi-Fi:
- *On*: the box uses Wi-Fi as described above.
- *Only for the setup hotspot*: for a box with a network cable. The radio is off. If the box
  has no network for 2 minutes, the radio and the hotspot go on. When the cable works again
  and nobody uses the hotspot, both go off after 10 minutes.
- *Off, also without a network*: the radio stays off. Only *Start now* for the hotspot turns it on.

On the command line: `sudo tapkvm-server admin radio wifi hotspot` (or `on`, `off`).

You can turn Wi-Fi off only while a network cable works. If you connect to a network from the
hotspot, Wi-Fi is then *On*.

On a Raspberry Pi, a keyboard and mouse adapter on the serial pins uses the port of the Bluetooth
radio. Bluetooth is then not available, and the card tells you so. Wi-Fi continues to work.

*Settings → Network → Setup hotspot*: change its name or password, or start or
stop it by hand.
- An empty name keeps the current name. *Reset to default* goes back to the
  default name (*TapKVM-Setup-* and the end of the Wi-Fi hardware address).
- You type a new password two times. While the hotspot runs, a password change
  asks first, because devices on the hotspot must connect again with the new
  password.
- A wired Ethernet connection with internet access counts as online, so the
  hotspot then stays off.

### Remote access over the internet

*Settings → Network → Remote access* lets the TapKVM apps reach this box from
anywhere through your own Cloudflare tunnel. The encryption of the apps ends on
the box, so Cloudflare carries only data that it cannot read. The admin page
stays on the local network, unless you turn on *Admin page over the internet* in
the same section. Then an administrator can open it from a TapKVM app that is
signed in, on each network. Other accounts can open it at home only.

[REMOTE-ACCESS.md](REMOTE-ACCESS.md) tells how to
set up the tunnel in Cloudflare and how to turn it on here. Each box needs its
own tunnel and its own token. To add an app that
is away from home, use the pairing link or the QR code (§6).

On a slow board, it can take minutes to turn it on, because the box first
downloads and checks cloudflared. The button and the bell show each step. If
you push the button again while the task runs, you follow the same task. To use
another hostname or token, wait until the task ends.

## 13. Time

The Pi has no clock battery. TapKVM forces a time sync at every start and every
hour, and corrects the time automatically. It uses these sources:
- the internet (NTP, including time servers that your router announces)
- secure websites, if NTP is blocked
- the browser of an admin at sign-in.

The clock never goes backwards after a power failure.

*Settings → Device → Time* shows the time of the box, and the difference from
the time of your browser. It has *Sync now* and *Set clock from this browser*.
A yellow clock banner means that TapKVM could not confirm the time yet.
Authenticator codes still work: TapKVM also accepts the code by the time of
your browser, and corrects the clock.

## 14. Security: what protects the box, and good habits

What TapKVM does for you:
- Every connection is encrypted (HTTPS). Apps pin the certificate of the box,
  so they refuse a false box.
- TapKVM stores passwords as slow hashes (argon2id). It slows down and blocks
  repeated wrong passwords for some time.
- The web server runs without administrator rights. A separate small helper
  does the few root tasks, and those need elevation (§3).
- The **audit trail** records every sign-in and change. Its entries are
  chained, so TapKVM detects changes to it (§17).

Good habits:
- Turn on the authenticator and keep the recovery codes.
- Set the rules for all accounts under *Settings → Security → Sign-in rules*.
  There you can make an authenticator necessary for accounts that can make
  serious changes. You also set the shortest password.
- Give each person their own account or pairing. Then you can revoke one
  without an effect on the others.
- Do not forward the ports of the box on your router. To watch from outside,
  use a VPN (WireGuard, Tailscale) or *Remote access* (§12).
- Keep a backup (§15) on a device other than the box.
- Update TapKVM when a new version is released (§18).

Full details: [SECURITY.md](SECURITY.md).

## 15. System page: SSH, backups, certificates, updates, power

Changes on these cards and backup downloads need elevation. *Linux users & SSH
keys* also needs it to show its data. *Recordings* does not need it. *Storage*
needs it only when you change *Automatic* or the Linux system log settings.

| Card | Use |
|---|---|
| **Linux users & SSH keys** | Accounts to log in to the box itself (not TapKVM accounts). New accounts get zsh with Oh My Zsh as their shell, as every other account on the device. Add public keys, or *Generate keypair…*. While SSH password login is off, TapKVM does not delete the last SSH key or the account that has it. You can turn SSH password login off only when an SSH key lets someone in. The key of root does not count while root may not sign in. A deleted account also goes from the web terminal. If its home folder stays, a message tells you |
| **SSH server** | Password login on/off (refused until someone has a key), root login policy |
| **Network shares** | NFS or SMB (Windows, NAS) folders mounted at `/mnt/tapkvm/<name>`. Select one as the folder for scheduled backups or recordings. Shows whether it is mounted, and the free space |
| **Backup & restore** | TapKVM restores only encrypted `.tapkvmbak` backups, and refuses the old `.tar.gz` backups. Restore works with backups from the same or an older TapKVM. TapKVM refuses newer backups, so update first. Settings of features added after the backup keep their current values. Each backup holds users, devices, settings, audit trail, certificate, configuration, Wi-Fi networks and SSH policy, encrypted. It still holds secrets, so keep the files private. *Restore* replaces all of it and restarts TapKVM |
| **Scheduled backups** | Daily/weekly to a folder (use a USB drive), with the last N kept. TapKVM deletes scheduled backups older than 90 days |
| **Backups list** | Every backup in that folder, encrypted (AES-256-GCM). The buttons are *Back up now* (in the background), *Download*, *Restore* and *Delete*. **Add a backup to the list** uploads a `.tapkvmbak` that you downloaded before, from this device or a different device. TapKVM keeps it as a backup made by hand, and never deletes it automatically. The card also shows the **recovery passphrase** that a new device needs to open the backups (OPERATIONS.md) |
| **Recordings** | §9 |
| **TLS certificate** | Install your own certificate (from your own CA or `tailscale cert`) instead of the self-signed one. Apps then ask one time to accept the new fingerprint. *Back to self-signed* undoes it |
| **Monitoring & client updates** | A token for Prometheus (`/metrics`). App builds that the box offers to the app (*Help → Check for a newer version*) |
| **Update TapKVM** | See below |
| **Storage** (Settings tab) | *Automatic* (default): TapKVM selects the values from the memory and system disk, and checks them again at every start. Turn it off to set these values yourself. The values are how often TapKVM saves logs, the audit trail and settings to the system disk. Also whether the Linux system log is kept on it. The card shows the estimated writes each day. TapKVM refuses values outside safe limits |
| **Diagnostics & power** | *Download diagnostics* (logs and state for a bug report, no passwords), *Restart service*, *Reboot device*. Both save everything to the system disk first, and refuse if they cannot. See below for regular restarts |

**Update TapKVM:** upload a signed update package (`.tapkvmpkg`) for this box.
- TapKVM checks it and installs it with its own installer. If TapKVM does not
  answer within two minutes, the previous version and its database come back
  automatically.
- *Go back to the previous version* does that by hand. Changes after the
  update are lost, but not the audit trail. It does not go further than
  1.2.0. For an older version, use the command line (OPERATIONS.md).
- *Last version change* and the log show every version that this box ran,
  and how it was installed (installer over SSH, `.deb`/`.rpm`, update package).
- **From GitHub releases**: the box looks in the repository of the project. To
  use a different one, enter it as `owner/name`. `off` stops the checks.
  - *Check now* asks for the newest release.
  - *Download and install* installs its package for this box, with the same checks as an upload.
  - *Reinstall this version* installs the running release again from GitHub
    (for damaged or changed files). It keeps the settings.
  - *install by itself at night* is on by default. The box then installs a newer
    release between 03:00 and 05:00 local time. It waits while somebody controls,
    records or watches. To choose the time yourself, turn it off.
  - An install from a `.deb` or `.rpm` does not update itself. The page only says
    that a version is there.

**Regular restarts:** turn on *Restart the device every day* or *every week*
under Jobs (both off by default).
- The restart occurs between 03:00 and 05:00 local time, and never within an
  hour after a start. The first restart occurs a full day or week after you
  turn it on.
- These restarts also save first. If a scheduled restart cannot save, it does
  not occur, and *Run now* asks first.

### Web terminal

This is a shell on the device inside the admin page, like the node shell of
Proxmox (**System → Terminal & packages → Web terminal**).

- **Off by default.** An administrator turns it on and ticks the **Linux
  accounts** that it can run as. The list shows the login accounts on the
  device (up to 8). System accounts are not in the list, and `root` is only
  there when root allowed it by name.
  - With more than one account ticked, **Open as** selects the account each time.
  - The shell is the normal login shell of that account. With `sudo` it can
    become root, so treat this permission like root.
- **Root must allow it first**. On the device, run
  `sudo tapkvm-server admin terminal allow` (any normal login account), or
  `sudo tapkvm-server admin terminal allow --user pi` (only that account).
  A terminal as `root` must be named this way.
  - `… terminal deny` withdraws it, and `… terminal status` shows it. The card
    shows what root allows.
  - The root helper of the device checks this for every terminal. Thus even a
    compromised server cannot open a shell that root did not allow. The audit
    trail records refusals.
- To open it, you need the **Web terminal** permission (built-in groups
  *Administrator* and *System administrator*) and your authenticator code.
- It closes in these cases:
  - you sign out, or your admin-page session times out
  - you push **Lock**
  - **15 minutes without typing**
  - your session time limit ends
  - an administrator turns it off or removes your permission.

  When elevated mode ends, the terminal does not close, so a long update can
  finish.
- At most **two terminals** can be open at the same time on one device.
- The audit trail records each open and close (with duration). **It does not
  record what you type**, because that would capture passwords. The history of
  the shell and the log of `sudo` work as on any Linux machine.
- Copy and paste: select to copy, **Ctrl+Shift+V** (or right-click) to paste in
  most browsers.
- **Private temporary folder** (Debian, Ubuntu, Raspberry Pi OS): the line
  under the card shows whether **libpam-tmpdir** is installed.
  - With it, every login session (this terminal, SSH) gets its own `$TMPDIR`
    instead of the shared `/tmp`. In `/tmp`, other accounts could read or
    create files first.
  - *Install* / *Remove…* need the *Change security settings* permission and
    your authenticator code.
  - The TapKVM services do not log in, so this has no effect on them.

### Packages and kernel modules

**Packages** shows the updates that the device knows about. Push *Check
again* after some time. The list refreshes when you update. *Update all…* and
*Install…* open the **web terminal** with the correct command already typed
(`apt-get`, `dnf` or `pacman`, with `sudo` unless the terminal runs as root).
Thus you see everything and answer the questions of the package manager. The
web terminal must be on for these buttons.

**Critical bugs in pending updates** (Debian family): **apt-listbugs** must be
installed. *Check bugs* then asks the Debian bug tracker whether an update in
the list above has a known critical, grave or serious bug. It needs the
internet, and it can take a minute. Each bug links to its report.

Updates that
you run in the web terminal show the same warning, and let you stop before the
installation. Updates that TapKVM runs automatically never stop to ask.

### Hardware (System → Hardware)

This page shows the parts of the device, read from the system itself:

- **This device:** maker, board, serial number, processor and its clock, memory,
  firmware, operating system and kernel.
- **Network interfaces:** Ethernet, Wi-Fi, USB network adapters and bridges, with
  state, addresses, hardware (MAC) address, speed, driver and what they are
  attached to. Also Bluetooth adapters.
- **Storage devices:** SD cards, eMMC, NVMe (M.2 / PCIe), SATA and USB disks with
  model, size, serial number and mount point. *Health* shows their condition.
- **Video and sound devices** (the capture board, its HDMI bridge chip, hardware
  encoders, sound cards) and **Power** (batteries, mains), if there are any.
- **Video encoders:** each H.264 encoder, if it works, and the reason if it does
  not. Also a graphics card without an encoder, and what it lacks. The line below
  the table shows the sizes that the encoder in use can do. *Test again* repeats
  the tests, for example after you install a driver. It needs the permission
  *Settings*. The picture can stop for some seconds.
- **Memory modules** on PCs: slot, size, kind, speed, maker and part number.
- **PCI / PCIe devices**, **USB devices** and **Sensors** (temperatures, fans,
  voltages), if the system has them. A Raspberry Pi Zero has no PCI bus, and
  the card says so.

*Download (JSON)* saves the list, e.g. for a support request. The audit trail
records the download.

The job **Watch for hardware changes** (System → Jobs, hourly by default)
watches for changes. When a network interface, disk, PCI, video or sound
device comes or goes, the job records it in the audit trail and gives a
warning. It does not watch virtual interfaces and ordinary USB devices such as
keyboards. Only people who can manage the network or the system see the
hardware addresses and serial numbers. All other people see the rest.

### Health, jobs and automations

- **System → Health** shows the condition of the disks and file systems. An
  hourly job checks them, and *Check now* does it immediately. If something gets
  worse, TapKVM logs a warning.
- **System → Jobs** lists everything that runs on a timer. You can change a
  schedule, or use *Run now*. No scheduled job runs while the clock is not
  trusted.
- *Security updates of the system* shows the automatic updates that the system
  makes by itself. You see what they install, and the last and next run.
  TapKVM does not run them.
- *All other system updates* installs all updates of the operating system once
  a month. It is off by default. The first time is the first Sunday of the
  month, 03:00 to 05:00 local time. If you turn it on in that time, it waits
  for the next month. *Run now* starts at once, with the same safety checks.
- TapKVM does not start the updates while it records or makes a backup. It also
  waits if space is low, the clock is not trusted or the power supply is too
  weak. It tries again in the same window.
- The card *All other system updates* on the same page has the settings. Set
  the day, the start and end time, and what to do if a restart is needed. *Save*
  asks for your authenticator code. The card also shows the packages of the last
  run with their old and new version, and the log.
- After updates that need a restart, TapKVM asks you: the bell opens System →
  Jobs. There you select *Restart now* or *Later*. *Later* waits for the next
  window. TapKVM can also restart by itself in the window, or never.
- A restart by itself never comes while someone controls, records or watches.
  All apps and the admin page show a countdown of five minutes. If you may take
  control, you can postpone the restart by an hour, or on the admin page to the
  next window.
- **System → Automations** lists what TapKVM does automatically when something
  occurs, for example when a cable is connected but no picture arrives. Some have
  a switch here. You set up the others on their own page.

### Restarts (System → Restarts)

After an update, a running service continues to use the old copy of a
replaced library until it restarts. Thus a security fix is not active yet.
**needrestart** (Debian family, Fedora and Enterprise Linux) shows these
services. It also tells whether a newer kernel waits for a device restart.
*Check now* looks again (up to two minutes on a Pi Zero). The daily job *Check
services needing a restart* does it automatically, and the dashboard shows the
last result.

- *Restart* restarts one service (asks first, audited).
- TapKVM never restarts **TapKVM itself and the network** (NetworkManager,
  wpa_supplicant and similar) from here or automatically. A restart of them
  would disconnect the page that you use. For these, restart the device.
- *After updates*: **only list services** (the default) or **restart them
  automatically**. In both cases, TapKVM does not touch the protected services
  above.

**Kernel modules** (*System → Terminal & packages*) shows the loaded modules. *Load…* loads one (optionally at
every boot). *Unload* removes one. You cannot unload the modules that TapKVM
needs (HDMI capture, the encoder, the USB keyboard/mouse, Wi-Fi, audio) from
here. Thus a click cannot disconnect you. Changes need your authenticator code,
and the audit trail records them.

## 15a. Security checks

### SOC 2

*Security checks → SOC 2* is the page for a review:

- **Security checks:** how many checks are OK, as a percentage.
- **Needs attention:** the checks to correct first, with a link to the place.
- **Checks by criterion:** each SOC 2 criterion (for example CC6.1) with its checks. A check with two criteria counts for both.
- **Evidence:** if the audit trail is intact, and the downloads. The access review is the list of all accounts with their permissions. It needs a confirmation.
- **Latest audit entries.**

You see only the parts that your permissions include. The page supports a SOC 2 audit. It is not a certification.

### Checks

The *Checks* page shows the items that an auditor would ask about:
- authenticators, SSH, sudo, certificates, the audit trail, alerts, the clock
- updates and backups (including whether the last scheduled backup worked)
- the optional ways in: the web terminal, unencrypted links
  such as MQTT and log forwarding, and remote access. Remote access shows as
  failed while the admin page opens over the internet for an account without
  an authenticator. The web terminal shows as failed while it
  runs as root or as an account with passwordless sudo.
- how long sign-ins last, and how many accounts can change security
- default passwords, services that still run replaced libraries,
  brute-force protection (fail2ban) and the other system-hardening items.

Each line tells what TapKVM found and what to do. **Fix** applies a safe change
(it asks for your password, and the audit trail records it). **Open** takes you
to the page where you change it yourself. *Run scan* runs **Lynis**, an
open-source security scanner. Install it with *Fix* first. A scan takes some
minutes on a Pi Zero.

The Findings card has these tabs:
- warnings and suggestions
- what is new or resolved after the previous scan
- *Accepted risks*
- *Handled by TapKVM*: suggestions that the TapKVM setup already answers, each
  with the answer. An example is DEB-0880, which asks for a fail2ban
  jail.local. These do not count as open.

The page is evidence for a SOC 2 audit, not a certificate.

On a new device, the installer installs these tools, if its operating system
has packages for them (skip with `--no-security-tools`). On a new device, it
also turns on the kernel protections and blocks unused network protocols.
`sudo tapkvm-server admin tools status` shows what is installed. Some checks
come from the Lynis suggestions. Each has a *Fix* that installs the tool if it
is missing:
- brute-force protection for SSH (**fail2ban**)
- services restarted after updates (**needrestart**)
- critical bugs shown before upgrades (**apt-listbugs**)
- a private temporary folder for each login (**libpam-tmpdir**).

The last two are only on Debian-family systems, and TapKVM does not check them
on other systems. *Services use current libraries* gives a warning when an
update left services with old libraries. Its *Fix* restarts them (not TapKVM or
the network). After a fix, the daily job *Keep hardening applied* keeps each
tool installed. If you remove a tool from its own page, that job does not
install it again.

### Fail2ban (Security checks → Fail2ban)

This page shows each jail (TapKVM sets up one for SSH), the number of failed
logins, and the addresses that are banned now. Each address has an *Unban*
button.
- **Limits**: failed logins before a ban (2–20), the time over which they are
  counted, and the duration of a ban (up to 7 days).
- **Never ban** takes addresses or networks such as `192.168.1.0/24`. *Add my
  address* adds the computer that you use. Thus a wrong SSH password of your
  own cannot lock you out.
- TapKVM never bans the device itself.
- Changes need the *Change security settings* permission and your
  authenticator code. The audit trail records them.
- fail2ban uses about 30–40 MB of memory. On boards with less than 1 GB, the
  page tells you this.

**Passwordless sudo** for a Linux account is set on System → Linux users &
SSH. When you no longer need it for scripts, turn it off. While it is on, a
person who gets the SSH key of that account also gets root.

## 16. Files

This page shows the full filesystem of the box, as administrator. You can
browse, *Upload…*, *New folder…*, download (folders as `.tar.gz`), rename and
delete. It needs elevation, and the audit trail records every action. Be
careful: you can break the system here.

*View* opens a file in the page:
- text and logs (the first MiB, then *Load more*)
- pictures up to 20 MB, and PDFs up to 50 MB (some browsers, such as Chrome and
  Edge, do not show a PDF here: download it)
- videos (`.mkv`, `.webm`, `.mp4`), in which you can skip forward and back.

Other files, such as web pages and SVG files, have no *View* button. You can only
download them. Recordings have a *Watch* button (*System → Storage
& backup → Recordings*), also while TapKVM writes one.

The page does not show the TapKVM data (accounts, keys, the audit trail, its
configuration), and you cannot change it here. To copy it, use *System →
Storage & backup → Backups*. You can get to the disk images for virtual media.

## 17. Logs and the audit trail

*Logs & audit → Events*: what the box did (input lost/locked, quality changes,
Wi-Fi, errors). Filter by level, search, tick *live* to follow, or use
*Download full log*. *Older* and *Newer* below the list go through the entries.
*Diagnostics bundle* makes a file for a fault report.

*Audit trail*: who did what, when, and from which address. It records
sign-ins (also failed ones), changes, elevations, control sessions and pairing.
You can filter, or use *Download audit (CSV)*. Each entry is chained to the
previous one. The dashboard shows whether the chain is intact (*Storage &
integrity*). *Access review (CSV)* lists every account and sign-in with its rights.

## 18. Install and update TapKVM

| Platform | Install | Update |
|---|---|---|
| Raspberry Pi (the box) | `docs/SETUP.md`: copy the project and run `sudo scripts/setup-pi.sh`, or install the .deb (next row) | Admin page (*System → Maintenance → Update TapKVM*, signed package or *From GitHub releases*), or `scripts/deploy-pi.sh` from a PC (below). A watchdog change asks for one reboot at the end |
| Debian, Ubuntu, Raspberry Pi OS (.deb) | `sudo apt install ./tapkvm-server_<version>_<arch>.deb` (box) or `./tapkvm-client_<version>_<arch>.deb` (app) | Install the newer .deb the same way. The admin page can also update the box, but it asks you to accept the risk first (§3) |
| Fedora, RHEL-like (.rpm) | `sudo dnf install ./tapkvm-server-<version>-1.<arch>.rpm` (box) or `./tapkvm-client-<version>-1.<arch>.rpm` (app) | Install the newer .rpm the same way. The admin page can also update the box, as for the .deb |
| Windows (app) | Run `tapkvm-client-<version>-windows-<arch>-setup.exe` | The app installs new versions automatically (below). Or run the newer setup program |
| macOS (app) | Open `TapKVM-<version>-macos-apple-silicon.dmg`, drag TapKVM to Applications | The app downloads the newer .dmg and shows the last step (below). The app is not notarised, so for the first start, right-click the app and select Open |
| Linux app without packages | `tapkvm-client-<version>-linux-<arch>.tar.gz` (x86_64, aarch64, armv7): unpack and run `tapkvm-client`. To keep it, copy it to `~/.local/bin` | The app installs new versions automatically (below) |
| Android (app) | Open `tapkvm-android-<version>.apk` on the phone ([ANDROID.md](ANDROID.md)) | The app installs new versions automatically (below) |
| iPhone, iPad (app) | Build it on a Mac and start it from Xcode ([IOS.md](IOS.md)) | Build the newer version the same way |
| Docker (server, test pattern only) | `docker compose -f docker/compose.server.yml up -d` (docs/DOCKER.md) | Build the image again and run `up -d` again |

Every update keeps the settings and the database. The notes of each release
show all changes in behaviour (*Breaking changes*). The box and the apps have
separate releases, so their version numbers can be different.

### Update the box

The recommended method is from the PC that has the TapKVM source code. The
script builds, copies and installs, and keeps your settings and hotspot
password:
```bash
scripts/deploy-pi.sh <user>@<box-address> -- --yes
scripts/pi-smoke.sh <user>@<box-address>          # check it afterwards
```
You can also use the admin page: *System → Maintenance → Update TapKVM*.
Upload the update package for the CPU of the box
(`tapkvm-<version>-aarch64-unknown-linux-musl.tapkvmpkg` for a 64-bit Pi).
Or let the box get it from the GitHub releases of the project (*From GitHub
releases* on the same card). The box accepts only packages signed with a key
that it trusts, wherever they come from.

### Update the apps

The desktop app looks for a newer version at start, after it connects and every
24 hours. *Help → Check for a newer version* looks immediately, and installs a
newer release from GitHub. The setting
*Preferences → Install updates automatically* is on by default.
- The app installs a signed release from GitHub by itself, then restarts. While
  a stream is open or you use the window, an automatic update does not restart
  the app. It shows *Restart now* instead.
- If the app came from a .deb, an .rpm or a Mac disk image, it downloads the
  new file to Downloads and checks it. *Help → Install update* shows the last step.
- The box can also offer an app build. The app installs it only after you click
  the button that names the box.

The Android app looks one time a day. *Settings → Updates* has *Install updates
automatically* (on by default) and *Check for updates*. The first time, Android
asks you to allow the installation.

The app for iPhone and iPad does not look for updates.

## 19. Problems and solutions

| You see | Try |
|---|---|
| *Black picture* (input locked, page says the source sends a black picture) | The source is on, but shows nothing on this display. On a Mac, open System Settings → Displays. Check that this display is on, and does not mirror a sleeping screen. Move a window onto it. Try *Colour format offered → RGB only*, a different adapter or a different port. |
| *The source sends another resolution than the one offered* (Settings → Video & audio → HDMI input mode shows different values for *Offered now* and *Source is sending*) | The box also lists other modes, so every source finds one that it can send. Tick *Force this mode: offer only this one* and save. The source then has only that mode to select. If the picture stays black, the source cannot send that mode. Untick it, or set the resolution in the own menu of the source. |
| *No signal* | Is the source on and set to send HDMI? Disconnect and connect again the HDMI cable and the ribbon cable (power off first). *Rescan input*. Try *HDMI input mode → 720p 60 Hz* |
| *No signal, probably HDCP* | The source encrypts its output (streaming boxes, Blu-ray). TapKVM cannot show copy-protected video. Many devices can turn off HDCP in their menu |
| *Unsupported mode* | Set the source to 1080p or 720p (§8) |
| The picture in the app is wrong, or the app says that the hardware video decoder failed | Set *Video decoding* in the preferences to *Software*. Update the graphics driver of the computer |
| Picture stutters | Check the signal in *Dashboard → Network*. Move the box or the router. Decrease the *Uplink budget*. Use fewer viewers at the same time |
| The app says *server full* | The box is at its viewer limit. Increase *Viewers at the same time* in *Settings → Video & audio*, or close an app that nobody uses |
| The phone finds no boxes | On Android 17, allow *Nearby devices*. On an iPhone or iPad, turn on *Local Network* for TapKVM in the iOS settings. The phone must be on the network of the box |
| *No audio* | The audio wires are not connected (C790), or the source sends no sound |
| App says the certificate changed | This is normal after a reinstall, a restored backup or a new certificate. Compare the new fingerprint with the dashboard, then *Accept new certificate* |
| Cannot reach the admin page | Same network? Try the IP address instead of `.local`. If the Wi-Fi changed, look for the *TapKVM-Setup-…* hotspot (§12) |
| Forgot the admin password | On the box: `sudo tapkvm-server admin user passwd <user>` shows a new password (and signs that account out everywhere). `sudo tapkvm-server admin user list` shows the names |
| Lost the authenticator phone | Use a recovery code. Or on the box: `sudo tapkvm-server admin totp reset <user>` |
| Card says *USB not connected to the source*, but the cable is connected | The source turned off its USB port after the box restarted. Disconnect and connect the cable again, or restart the source |
| The box restarted by itself during an update | Older versions (1.0.13 and before) could do this. From 1.0.14, the update asks for a reboot instead. See OPERATIONS.md § Fault isolation |
| Pointer does not move during remote control | *Mouse type → Relative*. Check the USB data cable, and check that it is in the *USB* port of the Zero. The card must show *ready* |
| Pointer moves, but clicks do nothing | Update the firmware of the Pico in *Settings → Remote control*. With an Arduino, set *Mouse type → Absolute* |
| Pointer goes to the wrong place or moves slowly | Click the picture to capture the mouse (relative mode). Or use *Re-home pointer* and adjust *Pixels per mouse step*. Or try *Absolute* |
| Dashboard shows undervoltage | Use a 5 V 2.5 A supply and a short, thick cable |
| Something else | *System → Maintenance → Diagnostics & power → Download diagnostics*, and look in *Logs & audit*. See [OPERATIONS.md § Fault isolation](OPERATIONS.md) |

## 20. Words used in this guide

| Word | Meaning |
|---|---|
| **Admin / viewer** | TapKVM account types: admins manage, viewers only watch in the apps |
| **Pairing code** | 6-digit code that signs an app in without a password (10 minutes) |
| **Fingerprint** | A long code that identifies the certificate of the box. Compare it to know that you reached *your* box |
| **Elevation** | 20 minutes (default) of permission for root-level actions, unlocked with your authenticator code |
| **Authenticator / TOTP** | The app on your phone that shows a new 6-digit code every 30 seconds |
| **Recovery codes** | One-time codes that replace the authenticator if you lose it (download them when you turn on the authenticator) |
| **EDID** | What the box tells the source about the resolutions that it accepts (the HDMI input mode) |
| **HDCP** | Copy protection on HDMI. TapKVM cannot capture protected video |
| **RTSP** | A standard video-stream format that cameras, Home Assistant and VLC use |
| **MQTT** | The messaging system that Home Assistant uses for device status |
| **Audit trail** | A record of who did what, which shows if someone changed it |
