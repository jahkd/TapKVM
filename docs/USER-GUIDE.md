# TapKVM user guide

For the people who **use** an TapKVM box: the admin who looks after it and the
people who watch. Installing it is in [SETUP.md](SETUP.md); running and
repairing it in [OPERATIONS.md](OPERATIONS.md); which boards work in
[HARDWARE.md](HARDWARE.md). Words in *italics* are what you see on screen.

**Contents**
1. [What TapKVM does](#1-what-tapkvm-does)
2. [Addresses and the first sign-in](#2-addresses-and-the-first-sign-in)
3. [The admin page at a glance](#3-the-admin-page-at-a-glance)
4. [Dashboard](#4-dashboard)
5. [Watching](#5-watching)
6. [People, apps and pairing](#6-people-apps-and-pairing)
7. [Controlling the HDMI source with mouse and keyboard](#7-controlling-the-hdmi-source-with-mouse-and-keyboard)
8. [Picture, sound and the HDMI input mode](#8-picture-sound-and-the-hdmi-input-mode)
9. [Recording](#9-recording)
10. [Home Assistant](#10-home-assistant)
11. [Alerts](#11-alerts)
12. [Wi-Fi and the setup hotspot](#12-wi-fi-and-the-setup-hotspot)
13. [Time](#13-time)
14. [Security: what protects the box, and good habits](#14-security-what-protects-the-box-and-good-habits)
15. [System page: SSH, backups, certificates, updates, power](#15-system-page-ssh-backups-certificates-updates-power)
16. [Files](#16-files)
17. [Logs and the audit trail](#17-logs-and-the-audit-trail)
18. [Installing and updating TapKVM](#18-installing-and-updating-tapkvm)
19. [Troubleshooting](#19-troubleshooting)
20. [Words used in this guide](#20-words-used-in-this-guide)

---

## 1. What TapKVM does

TapKVM is a small box (usually a Raspberry Pi Zero W with an HDMI-input board)
that you plug into the **HDMI output** of another device (a DVR/NVR, a set-top
box, a PC, a game console) and that sends the picture and sound over your
network to:

- the **TapKVM app** (the client) on Windows, macOS and Linux, also full screen on a Raspberry Pi 3B or newer with a desktop;
- the **Live preview** in the admin page (any modern browser, also on phones);
- **Home Assistant** and phone video players, if you turn that on (§10).

Optionally the box also acts as a **USB mouse and keyboard** for the device it
watches, so you can operate that device remotely: open its menus, type its
password, draw its unlock pattern (§7).

One encoded stream is shared by everybody watching, so more viewers don't make
the box work harder; quality adapts to what your Wi-Fi can carry.

## 2. Addresses and the first sign-in

**The admin page:** `https://<box-address>` in a browser, for example
`https://tapkvm.lan` (the device name followed by your router's domain; `.local` also works on most networks) or `https://192.168.1.20`. Port 443 is the normal HTTPS
port, so you don't type it. `.local` names work on most home networks; if
yours doesn't resolve them, use the IP address (shown by your router, or by
`hostname -I` on the box).

**First sign-in, step by step:**
1. Find the admin password. The installer printed it, and it is stored on the
   box. From the PC that installed it:
   ```bash
   ssh <user>@<box-address> sudo cat /root/tapkvm-admin-credentials.txt
   ```
   The file holds the username (`admin`), the password and the certificate
   **fingerprint**.
2. Open the admin page. The browser warns that the connection is not private /
   the certificate is not trusted. That is expected: the box made its own
   certificate (nobody else can vouch for a box in your house). Open the
   certificate details and compare its **SHA-256 fingerprint** with the one in
   the file; when they match, continue (*Advanced → Proceed*). If they don't
   match, stop: something else is answering at that address.
3. Sign in with `admin` and the password.
4. **Change the password:** *Password* (top right).
5. **Set up the authenticator:** *Settings → Security → Set up authenticator…*
   Scan the QR code with an authenticator app (Aegis, Google Authenticator,
   1Password, Bitwarden…) and enter the 6-digit code it shows.
6. **Store the 10 recovery codes** it shows next: *Download (.txt)* saves them
   as a file (with the box's name, your account and the date), *Copy* puts them
   on the clipboard for a password manager, or write them down. Each one works
   once in place of an authenticator code if your phone is lost. They are shown
   only this once; *Settings → Security → New recovery codes…* makes a fresh
   set (and cancels the old one).

After 30 minutes without activity the admin page signs you out. The page's own
updates (status, graphs, viewers) don't count as activity, so a tab left open
signs out too; a hidden tab stops updating until you look at it again.

## 3. The admin page at a glance

| Tab | What's there |
|---|---|
| **Dashboard** | Is the HDMI input OK, who is watching, stream, audio, device health, network, storage |
| **Live preview** | Watch in the browser; take control of the source with mouse/keyboard/touch |
| **Clients & users** | Add an app with a pairing code; accounts; signed-in devices |
| **System** | Sub-pages: *Terminal & packages*, *Linux users & SSH*, *Storage & backup* (USB drives, network shares, backups, recordings), *Maintenance* (certificate, monitoring, updates, diagnostics, restart/reboot), *Restarts*, *Health*, *Hardware*, *Jobs*, *Automations* |
| **Files** | The box's files (admins, elevated): browse, view, upload, download |
| **Logs & audit** | What happened (events) and who did what (audit trail) |
| **Security checks** | Sub-pages: *Checks* (the device's security settings, each with *Fix* or *Open*), *Lynis* (scans and findings), *Fail2ban* |
| **Settings** | Sub-pages: *Security* (authenticator, sign-in rules and sessions, accepted risks, stream encryption), *Video & audio*, *Remote control*, *Network* (Wi-Fi, firewall, remote access, setup hotspot), *Integrations* (alerts, log forwarding, Home Assistant), *Device* (time, what stays in memory) |

**The bell** (top right) lists tasks and alerts. A task is a long action someone
started, such as turning remote access on or running a job by hand: it shows its
current step and progress while it runs, then its result, and the button that
started it shows the same step. An alert is a warning or error to act on (remote
access lost, storage nearly full, a scheduled job that failed); the same problem
again counts up instead of adding a line. You see what you started and what
needs a permission you hold: a security officer sees remote-access work, an
operator sees storage warnings but not security tasks. The number on the bell is
what you have not read; *Dismiss* hides an item for you only. Items are kept for
30 days (at most 200); the audit trail keeps its own longer record.

Top right: *Lock* (appears only while elevated, see below), *Password*,
*Sign out*.

**Elevation.** Actions that run as the box's administrator (root), such as SSH and
Linux users, files, backups and restore, certificates, updates, reboot, the
remote-control and Home Assistant switches, ask for your **authenticator
code** (or your password if the authenticator is off) once, then stay unlocked
for **20 minutes** by default (5 to 60, *Settings → Security → Sign-in sessions*). *Lock* ends that early. Everything done while elevated is
in the audit trail.

**Risky actions ask first.** A few actions that can do harm but that you may
still want are not refused; a dialog *Accept the risk?* says what can go wrong,
and *Go ahead* works only after you tick *I understand the risk*. These are:
recordings on a system disk that wears out (an SD card, eMMC or an unknown
disk) or more than 100 MB of recordings in memory, video above what the board
handles, updating a package-managed install from the admin page (each remembered
once accepted, per folder for recordings), and a restart that couldn't save
first, installing an older version, a weak password and alerts or audit entries
sent unencrypted (asked every time). Every answer is in the audit trail;
*Settings → Security → Accepted risks* lists the remembered ones, and *Reset*
makes the action ask again.

**Two kinds of accounts.** *Admins* see all tabs. *Viewers* can only watch
(apps and Live preview) and change their own password.

## 4. Dashboard

The sections are in the sidebar on the left; on a phone, tap the menu button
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

**Settings and System have sub-pages**, listed under them in the sidebar when
you open one:

| Section | Sub-pages |
|---|---|
| **Settings** | *Security* (authenticator, sign-in times, signed-in sessions, stream encryption) · *Video & audio* · *Remote control* (keyboard/mouse, virtual media, power, serial console, Remote Desktop, VNC) · *Network* (Wi-Fi, firewall, remote access, hotspot) · *Integrations* (Home Assistant, alerts, log forwarding) · *Device* (time, SD-card writes) |
| **System** | *Terminal & packages* (web terminal, packages, kernel modules) · *Linux users & SSH* · *Storage & backup* (network shares, backup, recordings) · *Maintenance* (TLS certificate, monitoring, updates, diagnostics) |

Where this guide says *Settings → Remote control* and the like, look on the
sub-page that lists it above.

**Light or dark:** the *Theme* button at the bottom of the sidebar switches
between automatic (the same as your device), light and dark. The choice is
remembered in that browser.

| Card | What it tells you | Buttons |
|---|---|---|
| **HDMI input** | *Signal locked* with the resolution and frame rate, or *No signal*, with a **Diagnosis** line: source off or cable loose, unsupported mode, or *probably HDCP* (copy protection, see §19) | *Rescan input* (ask the source for its mode again), *Restart pipeline* (restart capture and encoding) |
| **Stream** | The quality being sent (resolution, frame rate, bitrate) and whether it adapts automatically | *Start recording*, *Recordings…* |
| **Audio** | *Streaming*, *Paused* (nobody watching), or *No audio* (no audio wired, §8) | |
| **Network** | Wi-Fi network and signal, addresses, hotspot state | |
| **Storage & integrity** | When settings were last saved to the system disk, audit chain status | *Save to … now* (names the detected disk, for example *Save to SD card now*) |
| **Connected viewers** | Who is watching, from where, with which app | |
| **Connected devices** | USB devices on the box, whether the HDMI source has accepted the USB keyboard/mouse, the HDMI mode, and devices on the network it talked to recently (hardware addresses only for people who manage the network) | |

Settings, users and logs live in memory and are saved to the system disk regularly
(and verified after each save) to spare it. *Save to … now* is
useful right before you unplug the box.

## 5. Watching

### In the browser (Live preview)
*Live preview → Start preview.* Tick *audio* for sound (browsers only allow
sound after a click). While the box sends no sound (HDMI sound switched off
in *Settings → Video & audio*, or nothing connected) the *audio* box shows unticked and
can't be used; your choice comes back with the sound. *Snapshot (PNG)* saves the current picture. It uses the
browser's built-in video decoder (WebCodecs): Chrome, Edge and Safari 16.4 or
newer work; if another browser shows no picture, use one of those. The preview counts as one viewer.

*picture* chooses how the picture fills the player: **Stretch** (default: the
whole area, whatever the source's shape), **Fit** (whole picture, with bars) or
**Fill** (no bars, edges cut off). Clicks and the mouse follow the picture in
every mode. *Full screen* works while you only watch too. In full screen a bar
stays at the top, above the picture: *Take control* / *Release control*, the
picture mode, *Exit full screen* and the stream's status. Leaving full screen
gives back control taken in full screen; control you took before stays.

### The TapKVM app (Windows, macOS, Linux)
1. Start the app. Boxes on your network appear under *On this network*. Over a
   VPN, type the address.
2. The first time, the app shows the box's **certificate fingerprint** with
   *Accept* / *Reject*. Compare it with the admin page's (*Dashboard → Health*
   or the credentials file) and accept. The app remembers it.
3. Sign in with a username and password, or with a **6-digit pairing code**
   from the admin (§6), easier on a TV or for family members.

While watching:

| Key / action | Effect |
|---|---|
| **F** or double-click | Full screen (**Esc** always leaves it, while you control the source too; to send Esc to the source, leave full screen or use the window). In full screen one bar stays at the top: the menu, the toolbar with *Take control* / *Release control*, *Exit full screen* and *Quit*, and the status line. While you control the source, only **Esc** and **Ctrl+Alt+R** reach the app; every other key goes to the source. Leaving full screen gives back control taken in full screen; control taken in the window stays. A screen set to *Preferences → Full screen at login* shows the same bar |
| **M** / 🔊 | Mute / unmute |
| **+** / **−** | Volume |
| **S** | Statistics (frame rate, bitrate, errors, audio sync) |
| **P** | Save a snapshot (PNG) to your Pictures folder |
| **R** / *File → Start recording* | Record the picture (`.h264`) and sound (`.ogg`) to Videos/TapKVM, or to the snapshots folder chosen in Preferences; **R** again (*File → Stop recording*) stops |
| **🖱 Take control** | Admins: mouse and keyboard go to the source (§7). **Ctrl+Alt+R** gives control back |

The picture is **stretched to the window** by default. *View → Picture size*
switches it for the box you watch (*Stretch to window*, *Fit to window*, *Fill
window (crop)*, *Actual size (1:1)*); *File → Server settings…* (or *Settings…*
in the server list) keeps the choice for that box.

If the input or the network drops, **the last picture stays on screen** with a
message (*No HDMI signal*, *Reconnecting…*) and it continues by itself.

More (installing, recording, full screen at login, updates, settings files):
[CLIENT.md](CLIENT.md).

### Phones and tablets
There is no TapKVM phone app yet. Two ways today:
- **Home Assistant app** (iOS/Android), if you use Home Assistant: §10.
- **Any RTSP player** (VLC, for example) on your home network or VPN: turn on
  the camera stream (§10) and give the player its own Home Assistant login.
- The **Live preview** in the phone's browser (Chrome/Safari).

### Several people at once
Everybody receives the same stream. With *Automatic* quality (§8) the box
starts at the best quality and steps down to 720p only if the Wi-Fi can't carry
all viewers, and back up when people leave.

## 6. People, apps and pairing

**Add someone who will only watch:** *Clients & users → Add a client*: type a
name (e.g. `living-room-tv`) and *Add client*. The user name it becomes is
shown under the field as you type (letters, digits and `. _ -`; anything else
becomes `-`). TapKVM creates a viewer account and shows:
- a **6-digit pairing code** and a **QR code**, valid for 10 minutes: enter
  the code in the app instead of a password;
- the generated password, if you prefer that (shown once).

**Accounts:** *Clients & users → Users → Add user…*. On each user: *Access…*, *Reset password*,
*Disable* / *Enable*, *Delete*. Reset password, Disable and Delete ask first.
A reset signs the user out of the admin page and says how many sessions
ended; their apps stay signed in until you revoke the devices. Disable signs
them out everywhere.

**Stream encryption** (*Settings → Security → Stream encryption*): the preferred cipher (leave on Automatic unless told otherwise), and *Unencrypted video on the local network* for boards too slow to encrypt. With that on, the apps at home get the picture unencrypted (anyone on your network could watch it); sign-in and remote control stay encrypted, and the Security checks page shows it as a failed check until you turn it off.

**Who may do what: groups:** *Access…* opens a list of groups to tick:
- **Viewer:** watches in the apps; can't open the admin page.
- **Operator:** live preview, remote control (also over Remote Desktop and VNC), power (wake, power button), recordings, HDMI input, event log.
- **Remote desktop user:** watches and controls the source from a Remote Desktop or VNC app only; can't open the admin page.
- **Auditor:** read-only: dashboard, users, settings, event log, audit trail, security checks.
- **Security officer:** security checks and fixes, certificates, encryption and sign-in rules; reads the audit trail and log. Can't manage users or the system.
- **User manager:** adds and removes watch-only users and their devices (for example new TVs or staff phones).
- **System administrator:** network, settings, updates, backups, files, SSH, virtual media and the serial console. Can't manage users or read the audit trail. (Files and SSH give full control of the device, so pick these people carefully.)
- **Administrator:** everything.

You can only give permissions you have yourself, and you can't change, reset,
disable, delete or sign in as someone who has permissions you don't. Changing a
password signs that account out of the admin page everywhere else; apps it
signed in stay signed in until you revoke them under *Devices*. The full list
of which permission each action needs is in [ACCESS.md](ACCESS.md).

Make your own under *Permission groups → New group…* (for example "Front desk:
watch and take control"). For one-off exceptions, open *Extra permissions* in
*Access…* and tick single permissions. Changes apply at once, also to people
who are signed in or watching. Permissions marked *serious* need you to confirm
with your password or authenticator. TapKVM refuses to remove the last person
who can manage users. People only see the tabs they may use. To sign one person out of every
browser and app: on the box, `sudo tapkvm-server admin user logout <name>`.
A group that still has members can't be deleted (move them first), and
*Delete* asks first.

**Devices:** every app that signed in, with its last address and time.
*Rename* to tell them apart. *Revoke* disconnects it at once and it can't reconnect without signing in
again: revoke a lost laptop or a phone you sold. *Remove* deletes the entry
(it asks first).

**Your own sign-ins:** *Settings → Security → Signed-in sessions*: browsers and apps
signed in as you. *Sign out everywhere else* if you signed in on a computer
that isn't yours.

## 7. Controlling the HDMI source with mouse and keyboard

The box can pretend to be a **USB mouse and keyboard** for the device it
watches. You then click, type and drag in the Live preview (or the desktop app)
and the device reacts as if you were sitting in front of it. Typical use: a
DVR's menus, its password or unlock pattern.

**Wiring (Pi Zero W / Zero 2 W; other boards: [HARDWARE.md](HARDWARE.md)):** a
USB **data** cable (not a charge-only cable) from the Zero's port marked **USB**
(the middle one, not *PWR IN*) to a free USB port on the device. Your existing
wireless mouse/keyboard can stay plugged in: both work.
- **One cable:** the device's USB port can also power the Zero; leave *PWR IN*
  empty and set *Settings → Remote control → Power for the board* to *From this USB cable only*. Watch the
  dashboard for undervoltage; the box then restarts whenever the device does.
- **Separate power:** power the Zero from *PWR IN* as usual.
Details: [SETUP.md §10](SETUP.md).

**Turn it on:** *Settings → Remote control → Enable remote keyboard/mouse* →
*Save* (asks for elevation). The card shows *ready* once the device has
accepted the box as a keyboard and mouse. If this machine has no USB device
controller, the card says "Not available on this hardware" with the reason and
the switch is refused; use an external adapter (*What plays keyboard and mouse*).
The same kind of note appears on *Video quality* (no capture device or encoder)
and *Audio* (no sound card). TapKVM looks again each time the page opens, so a
device connected later is found without a restart.

**Use it:**
1. *Live preview → Start preview → Take control.* One admin controls at a time;
   every control session is in the audit trail.
2. **Mouse:** move, click, right-click, scroll and drag on the picture.
3. **Touch (phone/tablet):** tap = click; touch and move = drag (**draw an
   unlock pattern** this way); touch and hold still = right-click (menu).
4. **Keyboard:** typing goes to the device while you control it. For phone
   keyboards, or to send a password in one go: type it in *Type text to send*
   (tick *show* to check it) and press *Send text*. The buttons *Enter*, *Esc*,
   *⌫*, *Tab* and the arrows send those keys.
   - **Keyboard layout.** When TapKVM types for you (*Send text*, *Paste my
     clipboard*, macros) it has to know which layout the *device* is set to:
     *Settings → Remote control → Keyboard layout of the source* (US, UK,
     German, French, Spanish, Italian). If pasted text comes out with the wrong
     characters (`z` and `y` swapped, `"` instead of `@`), this is the setting.
     Characters the layout has no key for are skipped and named under the
     picture. Italian has no key for `` ` `` and `~`. Only US has been checked
     against a real device so far.
   - **Macros.** Saved key sequences, run with *Run macro* under the picture
     by anyone who may control. An administrator writes them under *Settings →
     Remote control → Macros*, one step per line: a key or combination
     (`Enter`, `F2`, `Ctrl+Alt+Delete`, `Win+R`), `type some text`, or
     `wait 500` (milliseconds). Releasing control stops a running macro.
     **Don't put passwords in a macro**: everyone who may change settings can
     read it, and it is in backups.
   - If the device drops characters from long pasted text, raise *Pause after
     each typed key*.
5. **Gamepad / joystick** (USB or Bluetooth Xbox, PlayStation and similar pads;
   press any button once so the browser sees it; the page then shows
   *Gamepad: <name>*):

   | Pad | Does |
   |---|---|
   | Left stick | moves the pointer (further = faster) |
   | Hold RT / R2 | slow, precise pointer |
   | A / Cross | left click; hold it and move = drag (unlock pattern) |
   | B / Circle | right click (menu) |
   | X / Square, Start | Enter |
   | Y / Triangle, Back / Share | Esc |
   | D-pad | arrow keys |
   | LB / RB or right stick | scroll |

6. *Release control* when done (closing the page releases it too).

**Keep the device awake** (*Settings → Remote control*): set a number of
seconds and TapKVM moves the mouse a hair that often, so the device doesn't
blank its screen or lock. It only does this while nobody is controlling, and
the pointer ends where it was. Leave it at 0 (or empty) if the device should
lock itself when unattended. In this card an empty number field means the
default, shown greyed in the field. **Screenshots:** *Snapshot (PNG)* under the live picture in
the admin page, *Snapshot* in the desktop app (**P**; saved to your Pictures folder, or to the *Snapshots folder* set in the preferences).

**Serial console** (*Settings → Remote control → Serial console*). For devices that have a
serial port: their text console (boot messages, login prompt) in this page,
also when the screen shows nothing.
1. Connect the device's serial port to the TapKVM board (USB-serial cable, or
   the board's UART pins: see the hardware guide).
2. Tick **Enabled**, choose the **port** and the **speed** the device uses
   (115200 is the most common, older gear uses 9600), and save.
3. **Open console.** Press Enter to get a prompt. **Send break** is for
   Linux's SysRq and some boot monitors.

One person at a time. It closes when you sign out, after 15 minutes without
typing, or if the cable is unplugged. Who can: *System administrator* and
*Administrator* (permission *Serial console*), with your password or
authenticator code. Opening and closing are in the audit trail; what you type
is not recorded. Not tried on real hardware yet.

**Power** (*Settings → Remote control → Power*). Turn the device on and off from here.
- **Wake (network):** enter the device's network card address (MAC) once. It
  must support Wake-on-LAN, have it switched on in its own settings, and be
  on the same network. No wiring.
- **Power button / Force off / Reset button:** need a pin of the TapKVM board
  wired to the device's power-switch header (see the hardware guide). *Power
  button* is a normal press: it turns the device on, or asks it to shut down.
  *Force off* holds the button until it is off, and *Reset* restarts it at
  once: both lose unsaved work and ask for your password or code again.
- **Is it on?** shows if the device's power LED is wired to a pin too.
- **Wiring:** for each of the three, pick the GPIO chip (by its label,
  e.g. `pinctrl-bcm2835`) and the line. The form shows the line's name and
  warns when something else on the board uses it. **Use board defaults** fills
  in the pins your board's profile suggests (check them before wiring); **Read
  the LED now** tests the LED line before you save. If the LED reads wrong when
  the device is off, set its *pull resistor*.
- In the desktop app: the **Power** menu has *Wake* and *Press power button*.

Who can: *Operator*, *System administrator* and *Administrator* (permission
*Power*). Changing the wiring settings needs the security permission.
Everything is in the audit trail. Not tried on real hardware yet.

**Virtual media** (*Settings → Remote control → Virtual media*; Pi Zero and other boards with a
USB device port). Shows a disk image or an ISO file to the device as a USB
drive or CD-ROM, so you can boot, install or update it from here.
1. *Settings → Remote control*: tick **Virtual media** and save. The keyboard
   and mouse re-connect once.
2. **Upload image** (`.iso` or `.img`), or put files in the folder the page
   names. Images take SD-card space: the page shows what is free.
3. **Insert as CD-ROM** or **Insert as disk**. A CD-ROM is read-only. ISO
   files over 2.3 GB only work as a disk. *…writable* lets the device change
   the image file.
4. **Eject** when done. The *Security checks* page reminds you while it is on.

Who can: the *Administrator* and *System administrator* groups (permission
*Virtual media*); inserting, uploading and deleting ask for your password or
authenticator code again. Everything is in the audit trail. Not tried on real
hardware yet.

**Mouse type** (*Settings → Remote control*):
- *Relative*: behaves like a normal USB mouse; works with nearly
  every device. The pointer follows your moves; if it drifts from where you
  point, press *Re-home pointer* (moves it to the top-left corner and back in
  step with you). *Pixels per mouse step* tunes the speed.
  **With a real mouse, click the picture once to capture your mouse** (the
  page says so): from then on your movements go to the device exactly like a
  mouse plugged into it, at full speed, with the device's own pointer
  acceleration. **Esc** lets go. Touchscreens and the gamepad keep the
  point-and-tap behaviour.
- *Absolute*: clicks land exactly where you point. Try it; if the pointer
  doesn't move on your device, go back to *Relative*.

**USB speed:** keep *Full speed* (USB 1.1, like a real keyboard). If the device
keeps losing the keyboard/mouse, that's the first thing to check, then the
cable. *High speed* (USB 2.0) and *Super speed* (USB 3, some other boards) are
there if a device needs them.

**Power and current:** *Power for the board* says whether the box has its own
supply or runs from this cable; *Current to request* is what it asks the device
for (100 mA with its own supply, 500 mA from the cable; at most 500, or 900 at
super speed). Saving any of these reconnects the keyboard/mouse once.

**Keys your browser or computer keeps** (Ctrl+W, Ctrl+T, Alt+Tab, the Windows
key, Ctrl+Alt+Del): pick them under *Send keys*, or press *Full screen*: in
Chrome and Edge the page then receives those keys too and passes them on (hold
**Esc** to leave full screen). *Ctrl / Alt / Shift / Win* buttons stay held until
tapped again. On a phone, tap *Ctrl* then type `c` for Ctrl+C. *Paste my
clipboard* types your computer's clipboard into the device (passwords,
commands); copying text *from* the device isn't possible, it's a picture.

The same works from the **desktop app**: *🖱 Take control* in the toolbar;
**Ctrl+Alt+R** releases. While you control, the app's own shortcuts (F, M, S,
P) are off so the keys reach the device.

### With a Remote Desktop app

Any Remote Desktop app can show the picture and, if you may control, pass your
keyboard and mouse on: **Windows Remote Desktop** (`mstsc`), the Mac
**Windows App**, **Remmina** or **FreeRDP** on Linux.

1. An admin turns it on: **Settings → Remote control → Remote Desktop** (port 3389 by default).
2. The account needs the **Remote Desktop** permission. The built-in group
   *Remote desktop user* gives exactly that (watch and control, no admin page);
   *Operator* and *Administrator* have it too.
3. In the app, connect to the device's address (e.g. `tapkvm.local` or its IP),
   with your TapKVM username and password. **If your account has an
   authenticator, type the 6-digit code right after your password** in the
   password box: `MyPassword123456`.
4. The app warns that the certificate isn't trusted and that the server doesn't
   support **NLA**. Both are expected: compare the fingerprint with the one on
   the Remote Desktop card, then continue. The connection is encrypted (TLS).

You get control at once if you have the remote-control permission and remote
control is turned on; otherwise the picture is view-only. Only one Remote
Desktop connection at a time. Remote Desktop only answers devices on your
home network or VPN, and a connection that doesn't sign in within 30 seconds is
dropped. It ends when your session time runs out
(*Session times*), when an admin turns Remote Desktop off, disables your
account or removes the permission, or from *Who's watching*.

**Apps without H.264:** some builds of Remmina and FreeRDP (Ubuntu's packages,
for one) can't show H.264. TapKVM notices within a few seconds and sends them a
**still picture about once a second** instead: enough for a BIOS or a DVR menu,
not for video. Keyboard and mouse work the same. Windows Remote Desktop, the
Mac's Windows App and Remmina from Flathub get the full picture.

**No picture from the source:** a Remote Desktop or VNC app shows "NO HDMI
SIGNAL" when the source has sent nothing for a few seconds (off, asleep or
unplugged). The picture returns by itself.

### With a VNC app

For apps that speak VNC: **TigerVNC**, **Remmina**, and others that know
*VeNCrypt* (encrypted sign-in with a username).

1. An admin turns it on: **Settings → Remote control → VNC** (port 5900 by default).
2. The account needs the **VNC** permission (*Remote desktop user*, *Operator*
   and *Administrator* have it).
3. Connect to the device's address and port. Sign in with your TapKVM username
   and password; with an authenticator, type the 6-digit code right after the
   password.
4. The app shows the certificate: compare the fingerprint with the one on the
   VNC card. **TigerVNC** asks once whether to trust it. **Remmina** instead
   asks for "certificate authentication files": save the box's certificate
   (`openssl s_client -connect <address>:443 </dev/null | openssl x509 > tapkvm-cert.pem`),
   choose it as *CA Certificate File*, leave the other three empty, and connect
   by the box's name (`<name>.local`), not its IP address: Remmina also checks
   the name in the certificate.

Apps that only offer the old single "VNC password" (no username) can't
connect: that sign-in is too weak and TapKVM doesn't offer it. Most VNC apps
have no H.264 and get a still picture about once a second; apps with "Open
H.264" get the full picture. Up to three VNC connections; one controls at a
time. The same limits as Remote Desktop apply (home network or VPN only,
session time, *Who's watching*).

**Limits:** the Remote Desktop picture is sent as H.264, which the desktop apps support.
Microsoft's phone and tablet apps don't accept H.264 from a server, so they show
no picture yet; use the TapKVM app or the browser there. No sound over Remote
Desktop yet.

### Where recordings and backups go

In *System → Storage & backup*, recordings and scheduled backups each have a **Where** list and a sub-folder:

- **USB drive**: plug it in, open *USB drives*, press **Use**. TapKVM mounts it now and every time it is plugged in. Press **Stop using** before unplugging it for good.
- **Network share**: add it under *Network shares* first. TapKVM writes as its own service account (`tapkvm`), so the share must let that account write: on an NFS server that maps root to nobody (`root_squash`, the default), export the folder with `all_squash,anonuid=<tapkvm's uid>,anongid=<its gid>`; the page names the uid when a folder can't be written.
- **This device**: fine on a PC or a board with an SSD; on an SD card, eMMC or an unknown disk TapKVM asks you to accept the wear risk first, once per folder (Settings → Security → Accepted risks lists it, *Reset* asks again).
- **Memory** (recordings only): about 100 MB, lost at restart.

The sub-folder (for example `tapkvm/recordings`) is created for you. The line under the list shows the folder as you type.

## 8. Picture, sound and the HDMI input mode

**Video quality** (*Settings*): *Automatic* (recommended) picks the best level
the network can carry for everybody. Untick it to force a level. *Uplink budget*
is the total bandwidth TapKVM may use for all viewers together. Each board has a
recommended top bitrate: a Pi Zero W sends at most 2.5 Mbit/s (it encrypts and
sends every bit on one core, and runs hot above that), a Zero 2 W 4 Mbit/s, a
Pi 3 5 Mbit/s; faster boards have no limit.

**HDMI input mode** (*Settings → Video & audio*): which resolution the box asks the source for:

| Mode | Best for |
|---|---|
| **720p, automatic rate** (default) | 720p at the rate your source sends: 30 Hz first (lightest for a Pi Zero), then 60 and 50 Hz, 15 s each, when a plugged-in source shows no picture. The rate that worked is tried first next time |
| 720p 30 Hz | Lightest load on a Pi Zero: menus, camera grids, a desktop |
| *Automatic* | 1080p 30 Hz, falls back to 25 Hz if the source can't |
| 1080p 30 / 25 Hz | Detail (camera grids, text) |
| 1080p 24 Hz | Films (also covers 23.976 Hz) |
| 720p 60 / 50 Hz | Smoothest menus and mouse pointer, recommended while you control a DVR |
| 1600×900, 1440×900, 1280×800 at 60 Hz (16:9, 16:10) | Computers and laptops with those screens: they send their own size |
| 1280×1024, 1280×960, 1024×768, 800×600 at 60 Hz (5:4, 4:3) | DVRs, servers, BIOS screens and older PCs |

Each entry in the list says its shape. The computer modes are captured at 60 Hz
and streamed at up to 30 frames a second.

*Save and re-detect* sends the new mode to the source: the picture goes away
for a few seconds while it switches. Some devices only output what their own
menu is set to; set the same resolution there. 1080p at 50/60 Hz isn't offered
on a Pi with the C790 (the board and the Pi Zero can't capture or encode it).

**What the box accepts** (C790 and other TC358743 boards), whatever mode is
chosen above:

| The source sends | Result |
|---|---|
| 1920×1080 at 24, 25 or 30 Hz | Shown as it is |
| 1280×720 at 24 to 60 Hz | Shown as it is |
| 1280×1024, 1280×960, 1280×800, 1024×768, 800×600, 640×480, 1440×900, 1600×900 at 60 Hz | Shown in its own shape; above 720 lines at up to 30 frames a second |
| 1920×1080 at 50 Hz, 1600×1200 at 60 Hz | Tried (it fits the board on paper, but is untested); the page says so if no picture arrives |
| 1920×1080 at 60 Hz, anything larger | Not possible with this board; the page says which mode arrived |

**DVRs and recorders.** Most send one fixed mode from their own display menu
and ignore what the box asks for. Two things to know:
- **The picture is not 16:9?** The recorder is sending a 5:4 or 4:3 mode
  (1280×1024 and 1024×768 are common defaults). The box shows it in its real
  shape. For a 16:9 picture set the recorder's display resolution to
  **1280×720**. Do not pick 1920×1080 unless the recorder can send it at 30 Hz.
- **The pointer does not move?** Recorders usually ignore an absolute mouse.
  Set *Mouse type* to **Relative** (section 7).

**Audio** (*Settings*): *Stream HDMI audio*. With the C790 board, sound needs
its extra audio wires connected to the Pi ([SETUP.md](SETUP.md)); without them
viewers see *No audio*. Connect them and sound starts by itself. A USB grabber's
own sound is used by itself when it has any. Over Wi-Fi, viewers and the
browser keep a little more sound buffered after a dropout and fade over gaps
instead of clicking.

## 9. Recording

*Dashboard → Start recording*, or *System → Storage & backup → Recordings*. TapKVM copies the live
stream into `.mkv` files (video and audio as they are, no quality loss).
- Recordings on the system disk when it is an SD card, eMMC or of unknown
  kind **ask first**: they wear the flash out. Prefer a USB drive or a network
  share, or memory (100 MB, lost at reboot). Once accepted, a folder doesn't ask
  again until you reset it (Settings → Security → Accepted risks).
- A network share or USB drive that isn't mounted is refused ("nas is not
  mounted"), for recordings and for scheduled backups: nothing is written to
  the empty folder on the system disk instead.
- *stop after … min* ends it automatically; empty = until you press *Stop*.
- Watch or download recordings from *Recordings…* or *Files*.
- On a Pi Zero with remote control on, the USB port is taken: use the RAM
  folder or another box.

## 10. Home Assistant

Two independent parts, both off until you turn them on in *Settings → Integrations →
Home Assistant*:

**Camera (RTSP):** the HDMI picture as a camera in Home Assistant (and in any
RTSP player such as VLC).
1. Tick *Offer the camera stream* → *Save*. The *Stream address* appears, e.g.
   `rtsp://tapkvm.local:8554/stream`.
2. *Add Home Assistant login*: TapKVM shows a username and password **once**. This
   login can watch the camera and nothing else. Revoke it any time; its stream
   stops at once.
3. In Home Assistant: *Settings → Devices & services → Add integration →
   Generic Camera*, stream source = the address, with that username and
   password; *RTSP transport* TCP.
- Leave *Also allow public internet addresses* off: the camera stream isn't
  encrypted, so keep it on your home network or VPN.
- Home Assistant shows cameras to **every** Home Assistant account in your
  house; it has no per-camera permissions.

**Status card (MQTT):** an "TapKVM" device with sensors (HDMI input, signal,
resolution, viewers, audio, recording, temperature, power, Wi-Fi) for
dashboards and automations ("notify me when the HDMI signal is lost").
1. In Home Assistant install the **Mosquitto broker** add-on and create a user
   for TapKVM.
2. In TapKVM: tick *Send status to Home Assistant*, enter the broker
   (`homeassistant.local`), port 1883, that user and password → *Save*.
3. The device appears in Home Assistant under *MQTT* by itself; the status
   next to the card's title updates by itself while it connects.
4. Leave the password field empty to keep the saved password. If the broker
   stops asking for one, tick *Remove the saved password* and save.
5. *Allow control from Home Assistant* adds a recording switch and an HDMI
   rescan button (logged in the audit trail).

Step-by-step with screenshots-free detail: [OPERATIONS.md § Home Assistant](OPERATIONS.md).

## 11. Alerts

*Settings → Integrations → Alerts & log forwarding.* The box tells you when something needs
attention: HDMI input lost for a minute, a failed save to the system disk, audit
problems, falling back to the hotspot, undervoltage, a wrong clock. Messages
are batched, at most one per 30 minutes per message, and retried when the box
was offline. Choose any of:
- **Webhook** (a URL that receives JSON; Home Assistant webhooks work);
- **ntfy** (push notifications to your phone: `https://ntfy.sh/<a-long-secret-topic>`);
- **E-mail** through your mail provider's SMTP server.

*Send test alert* checks the setup. *Remote syslog* copies the log to another
machine (optional). Each recipient gets one copy, even if the address is typed
twice. Leave the SMTP password empty to keep the saved one; *Remove the saved
password* deletes it.

Alerts and audit entries name users and network addresses. Destinations that
send them unencrypted (an `http://` webhook or ntfy address, remote syslog over
UDP, audit forwarding to `udp://` or `tcp://`) ask you to accept that risk when
you set them. `https://` and `tls://` don't ask.

## 11a. Firewall

*Settings → Network → Firewall*. While it is **on**, only the ports in its list
can be reached from the network; everything else on the device is blocked.

- **SSH and the admin page** are always open, so the firewall can't lock you out.
- **TapKVM's own features** (Remote Desktop, the camera stream for Home Assistant,
  unencrypted video) open their port when you turn them on and close it when you
  turn them off. Nothing to do by hand.
- **Your own rules:** a port, tcp or udp, optionally only *from* one address or
  network (for example `192.168.1.0/24`), and a note. *Close* removes one.
- **Safety net:** after any change the page checks that it still reaches the
  device. If it doesn't, the device puts the previous rules back within a minute.
- It is **off** until you turn it on; the Security checks page shows that as a
  failed check with a **Fix** button.
- From SSH: `sudo tapkvm-server admin firewall status`, `on`, `off`,
  `allow 8080/tcp --from 192.168.1.0/24`, `deny 8080/tcp`.

If the device also runs ufw or firewalld, those keep working: their rules apply
as well, and the page tells you.

## 12. Wi-Fi and the setup hotspot

*Settings → Network → Wi-Fi*: *Scan*, pick a network, enter its password, *Connect*.
A network that doesn't broadcast its name: *Other network…*, type its name and
password; *Hidden network* stays ticked, so the box looks for it by name.
*Saved networks* are tried in order.

**Setup hotspot.** If the box can't reach any saved Wi-Fi for 2 minutes (new
router, changed password, moved house), it opens its own Wi-Fi network
(*TapKVM-Setup-…*, the password you chose at install):
1. Join it from a phone or laptop. A sign-in page opens by itself (if not, open
   `http://10.42.0.1`).
2. Pick your network, enter its password, *Connect*. The hotspot closes while
   the box joins. If joining fails, the hotspot comes back within a minute;
   rejoin it and the open page shows why in a dialog, and the form again. A
   name longer than 32 bytes or a password shorter than 8 characters is shown
   in red under its field before anything is sent. Wi-Fi names and passwords
   are counted in bytes: plain letters count 1, accented letters and emoji 2
   to 4. *Show the password* shows what you typed.
3. While nobody uses the hotspot, the box retries the saved networks every 5
   minutes, so it also recovers by itself after a router outage.

*Settings → Network → Setup hotspot*: change its name or password, or start/stop it by
hand. An empty name keeps the current one; *Reset to default* goes back to the
default name (*TapKVM-Setup-* and the end of the Wi-Fi hardware address). A new
password is typed twice; while the hotspot is running, changing it asks first,
because devices on it must join again with the new password. A wired Ethernet connection with internet access counts as online, so the
hotspot stays off then.

### Remote access over the internet

*Settings → Network → Remote access* lets the TapKVM apps reach this box from
anywhere through your own Cloudflare tunnel. The apps' encryption ends on the box,
so Cloudflare carries only data it cannot read; the admin page stays on the local
network. Setting up the tunnel in Cloudflare and turning it on here:
[REMOTE-ACCESS.md](REMOTE-ACCESS.md). Turning it on can take minutes on a Pi Zero W
(cloudflared is downloaded and checked first); the button and the bell show each
step, and pressing again while it runs follows the same task.

## 13. Time

The Pi has no clock battery. TapKVM forces a time sync at every start and every hour, and corrects the time by itself: from the internet
(NTP, including time servers your router announces), from secure websites if
NTP is blocked, never going backwards after a power cut, and from an admin's
browser at sign-in. *Settings → Device → Time* shows the box's time and how far it is
from your browser's, with *Sync now* and *Set clock from this browser*. A
yellow clock banner means the time couldn't be confirmed yet: authenticator
codes still work (TapKVM also accepts the code by your browser's time and fixes
the clock).

## 14. Security: what protects the box, and good habits

What TapKVM does for you:
- every connection is encrypted (HTTPS; apps pin the box's certificate, so a
  fake box is refused);
- passwords are stored as slow hashes (argon2id); repeated wrong passwords are
  slowed down and blocked for a while;
- the web server runs without administrator rights; a separate small helper
  does the few root tasks, and those need elevation (§3);
- the **audit trail** records every sign-in and change, chained so that edits
  to it are detected (§17).

Good habits:
- turn on the authenticator and keep the recovery codes;
- give each person their own account or pairing, so you can revoke one without
  affecting the others;
- don't forward the box's ports on your router; use a VPN (WireGuard,
  Tailscale) to watch from outside;
- keep a backup (§15) on something other than the box;
- update TapKVM when a new version comes out (§18).

Full details: [SECURITY.md](SECURITY.md).

## 15. System page: SSH, backups, certificates, updates, power

All of these need elevation.

| Card | Use |
|---|---|
| **Linux users & SSH keys** | Accounts for logging in to the box itself (not TapKVM accounts). New accounts get zsh with Oh My Zsh as their shell, like every other account on the device. Add public keys, or *Generate keypair…* |
| **SSH server** | Password login on/off (refused until someone has a key), root login policy |
| **Network shares** | NFS or SMB (Windows, NAS) folders mounted at `/mnt/tapkvm/<name>`; pick one as the folder for scheduled backups or recordings. Shows whether it's mounted and the free space |
| **Backup & restore** | Only encrypted `.tapkvmbak` backups are restored (the old `.tar.gz` ones are refused). Restoring works with backups from the same or an older TapKVM (newer ones are refused: update first); settings of features added since the backup keep their current values. Each backup holds users, devices, settings, audit trail, certificate, config, Wi-Fi networks and SSH policy, encrypted (it still holds secrets: keep the files private). *Restore* replaces all of it and restarts TapKVM |
| **Scheduled backups** | Daily/weekly to a folder (use a USB drive), keeping the last N; scheduled backups older than 90 days are deleted |
| **Backups list** | Every backup in that folder, encrypted (AES-256-GCM): *Back up now* (in the background), *Download*, *Restore*, *Delete*, **Add a backup to the list** (upload a `.tapkvmbak` you downloaded earlier, from this device or another; kept like one made by hand, never deleted automatically), and the **recovery passphrase** a new device needs to open them (OPERATIONS.md) |
| **Recordings** | §9 |
| **TLS certificate** | Install your own certificate (from your own CA or `tailscale cert`) instead of the self-signed one; apps then ask once to accept the new fingerprint. *Back to self-signed* undoes it |
| **Monitoring & client updates** | A token for Prometheus (`/metrics`); app builds the box offers to the app (*Help → Check for a newer version*) |
| **Update TapKVM** | Upload a signed update package (`.tapkvmpkg`) for this box. It is checked, installed with its own installer, and if TapKVM doesn't answer within two minutes the previous version and its database come back by themselves. *Go back to the previous version* does that by hand (changes since the update are lost, except the audit trail). *Last version change* and the log list every version this box has run and how it was installed (installer over SSH, `.deb`/`.rpm`, update package). **From GitHub releases**: enter the project's repository (`owner/name`); *Check now* asks for the newest release, *Download and install* installs its package for this box with the same checks as an upload, *Reinstall this version* installs the release already running again from GitHub (for damaged or changed files; settings are kept), and *install by itself* lets the daily job do it |
| **Storage** (Settings tab) | *Automatic* (default): chosen from the memory and system disk, re-checked at every start; turn it off to set these yourself. How often logs, the audit trail and settings are saved to the system disk, and whether the Linux system log is kept on it. Shows the estimated writes per day. Values outside safe limits are refused |
| **Diagnostics & power** | *Download diagnostics* (logs and state for a bug report, no passwords), *Restart service*, *Reboot device* (both save everything to the system disk first and refuse if they can't). For a regular restart, turn on *Restart the device every day* or *every week* under Jobs (both off by default): between 03:00 and 05:00 local time, never within an hour of starting, the first one a full day or week after turning it on. These save first too: a scheduled restart that can't save doesn't happen, and *Run now* asks first |

### Web terminal

A shell on the device inside the admin page, like Proxmox's node shell
(**System → Terminal & packages → Web terminal**).

- **Off by default.** An administrator turns it on and ticks the **Linux
  accounts** it may run as, from the list of login accounts on the device (up
  to 8; system accounts aren't listed, and `root` only when root allowed it by
  name). With more than one ticked, **Open as** picks the account each time. The shell is that account's normal login
  shell; with `sudo` it can become root, so treat this permission like root.
- **Root has to allow it first**. On the device, run
  `sudo tapkvm-server admin terminal allow` (any normal login account) or
  `sudo tapkvm-server admin terminal allow --user pi` (only that account;
  a terminal as `root` must be named this way). `… terminal deny` withdraws it,
  `… terminal status` shows it. The card shows what root allows. The device's
  root helper checks this for every terminal, so even a compromised server
  can't open a shell root didn't allow; refusals are in the audit trail.
- Opening it needs the **Web terminal** permission (built-in groups
  *Administrator* and *System administrator*) and your authenticator code.
- It closes when you sign out or your admin-page session times out, when you
  press **Lock**, after **15 minutes without typing**, at your session time
  limit, or when an administrator turns it off or removes your permission.
  Elevated mode running out does not close it, so a long update can
  finish.
- At most **two terminals** can be open at the same time on one device.
- Opening and closing (with duration) are in the audit trail. **What you type
  is not recorded** (it would capture passwords); the shell's own history and
  `sudo`'s log work as on any Linux machine.
- Copy and paste: select to copy, **Ctrl+Shift+V** (or right-click) to paste in
  most browsers.
- **Private temporary folder** (Debian, Ubuntu, Raspberry Pi OS): the line
  under the card shows whether **libpam-tmpdir** is installed. With it, every
  login session (this terminal, SSH) gets its own `$TMPDIR` instead of the
  shared `/tmp`, where other accounts could read or pre-create files. *Install* /
  *Remove…* need the *Change security settings* permission and your
  authenticator code. TapKVM's own services don't log in, so they are not
  affected.

### Packages and kernel modules

**Packages** shows the updates the device knows about (press *Check again*
after a while; the list refreshes when you update). *Update all…* and
*Install…* open the **web terminal** with the right command already typed
(`apt-get`, `dnf` or `pacman`, with `sudo` unless the terminal runs as root),
so you see everything and answer the package manager's questions. The web
terminal has to be on for these buttons.

**Critical bugs in pending updates** (Debian family): with **apt-listbugs**
installed, *Check bugs* asks Debian's bug tracker whether any update listed
above has a known critical, grave or serious bug (it needs the internet and can
take a minute). Each bug links to its report. Updates you run in the web
terminal show the same warning and let you stop before installing. Updates
TapKVM runs by itself never stop to ask.

### Hardware (System → Hardware)

What the device is made of, read from the system itself:

- **This device:** maker, board, serial number, processor and its clock, memory,
  firmware, operating system and kernel.
- **Network interfaces:** Ethernet, Wi-Fi, USB network adapters and bridges, with
  state, addresses, hardware (MAC) address, speed, driver and what they are
  attached to; Bluetooth adapters.
- **Storage devices:** SD cards, eMMC, NVMe (M.2 / PCIe), SATA and USB disks with
  model, size, serial number and where they are mounted. Their condition is on
  *Health*.
- **Video and sound devices** (the capture board, its HDMI bridge chip, hardware
  encoders, sound cards) and **Power** (batteries, mains), where present.
- **Memory modules** on PCs: slot, size, kind, speed, maker and part number.
- **PCI / PCIe devices**, **USB devices** and **Sensors** (temperatures, fans,
  voltages), where the system has them. A Raspberry Pi Zero has no PCI bus; the
  card says so.

*Download (JSON)* saves the list, e.g. for a support request; the download is
recorded in the audit trail. The job **Watch for hardware changes** (System →
Jobs; hourly unless you change it) records in the audit trail, and warns, when a
network interface, disk, PCI, video or sound device appears or goes. Virtual
interfaces and ordinary USB devices such as keyboards are not watched. Hardware addresses
and serial numbers are shown only to people who may manage the network or the
system; everyone else sees the rest.

### Restarts (System → Restarts)

After an update, a service that is already running keeps using the old copy of
a replaced library until it restarts, so a security fix isn't in effect yet.
**needrestart** (Debian family, Fedora and Enterprise Linux) lists those
services and says whether a newer kernel waits for a device restart. *Check now*
looks again (up to two minutes on a Pi Zero); the daily job *Check services
needing a restart* does it on its own, and the dashboard shows the last result.

- *Restart* restarts one service (asks first; audited).
- **TapKVM itself and the network** (NetworkManager, wpa_supplicant and the
  like) are never restarted from here or automatically: restarting them would
  cut the page you are using. Restart the device for those.
- *After updates*: **only list services** (the default) or **restart them
  automatically**; the protected ones above are left alone either way.

**Kernel modules** lists what's loaded. *Load…* loads one (optionally at every
boot); *Unload* removes one. Modules TapKVM needs (HDMI capture, the encoder,
the USB keyboard/mouse, Wi-Fi, audio) can't be unloaded from here, so a click
can't cut you off. Changes need your authenticator code and are audited.

## 15a. Security checks

The **Security checks** tab lists what an auditor would ask about: authenticators,
SSH, sudo, certificates, the audit trail, alerts, the clock, updates and backups
(including whether the last scheduled backup actually worked), and the optional
ways in: Remote Desktop, the web terminal (shown as failed while it runs as root
or as an account with passwordless sudo), unencrypted links such as MQTT and log
forwarding, how long sign-ins last, and how many accounts can change security.
It also covers default passwords, services still running replaced libraries,
brute-force protection (fail2ban) and the other system-hardening items.
Each line says what was found and what to do. **Fix** applies a safe change (it
asks for your password and is recorded in the audit trail); **Open** takes you to
the page where you change it yourself. *Run scan* runs **Lynis**, an open-source
security scanner (install it with *Fix* first; a scan takes several minutes on a
Pi Zero). The Findings card has tabs for warnings, suggestions, what is new or
resolved since the previous scan, *Accepted risks*, and *Handled by TapKVM*:
suggestions TapKVM's own setup already answers (for example DEB-0880, which asks
for a fail2ban jail.local), each with how it is answered. Those are not counted
as open. The page is evidence for a SOC 2 audit, not a certificate.

The installer installs these tools on a new device (the ones its operating
system packages; skip with `--no-security-tools`), and
`sudo tapkvm-server admin tools status` shows what is there. Checks from
Lynis's suggestions, each with a *Fix* that installs the tool if it is missing:
brute-force protection for SSH (**fail2ban**), services restarted after updates
(**needrestart**), critical bugs shown before upgrading (**apt-listbugs**) and a
private temporary folder per login (**libpam-tmpdir**). The last two exist only
on Debian-family systems and aren't checked elsewhere. *Services use current
libraries* warns when an update left services running old libraries; its *Fix*
restarts them (not TapKVM or the network). Once fixed, the daily job *Keep
hardening applied* keeps each tool installed; removing one from its own page
makes that job leave it removed.

### Fail2ban (Security checks → Fail2ban)

Shows each jail (TapKVM sets up one for SSH), how many logins failed, which
addresses are banned now, and an *Unban* button for each. **Limits**: failed
logins before a ban (2–20), the time they are counted over, and how long a ban
lasts (up to 7 days). **Never ban** takes addresses or networks such as
`192.168.1.0/24`; *Add my address* adds the computer you are using, so a typo
in your own SSH password can't lock you out. The device itself is never banned.
Changes need the *Change security settings* permission and your authenticator
code, and are audited. fail2ban keeps about 30–40 MB of memory in use, which the
page points out on boards with less than 1 GB.

**Passwordless sudo** for a Linux account is switched on System → Linux users & SSH.
Turn it off once you no longer need it for scripts: with it on, anyone who gets
that account's SSH key also gets root.

## 16. Files

The box's whole filesystem, as administrator: browse, *Upload…*, *New folder…*,
download (folders as `.tar.gz`), rename, delete. Needs elevation, and every
action is audited. Be careful: you can break the system here.

*View* opens a file in the page: text and logs (the first MiB, then *Load
more*), pictures up to 20 MB, PDFs up to 50 MB and videos (`.mkv`, `.webm`,
`.mp4`, which you can skip through). Web pages and SVG files are shown as text,
never run; other files are download only. Recordings have a *Watch* button
(*System → Storage & backup → Recordings*), also while one is being written.

TapKVM's own data (accounts, keys, the audit trail, its configuration) is not
shown and can't be changed here; use *System → Storage & backup → Backups* to
copy it. Disk images for virtual media are reachable.

## 17. Logs and the audit trail

*Logs & audit → Events*: what the box did (input lost/locked, quality changes,
Wi-Fi, errors). Filter by level, search, tick *live* to follow, *Download full
log*.

*Audit trail*: who did what, when, from which address: sign-ins (also failed
ones), changes, elevations, control sessions, pairing. Filter, *Download audit
(CSV)*. Each entry is chained to the previous one; the dashboard shows whether
the chain is intact (*Storage & integrity*).

## 18. Installing and updating TapKVM

| Platform | Install | Update |
|---|---|---|
| Raspberry Pi (the box) | `docs/SETUP.md`: copy the project or the `tapkvm-<version>-raspberry-pi-3b-and-up.tar.gz` bundle, run `sudo scripts/setup-pi.sh` | Admin page (*System → Maintenance → Update TapKVM*, signed package or *From GitHub releases*), or `scripts/deploy-pi.sh` from a PC (below). A watchdog change asks for one reboot at the end |
| Debian, Ubuntu, Raspberry Pi OS (.deb) | `sudo apt install ./tapkvm-server_<version>_<arch>.deb` (box) or `./tapkvm-client_<version>_<arch>.deb` (app) | Install the newer .deb the same way. The admin page refuses its own updates on these installs and says so |
| Fedora, RHEL-like (.rpm) | `sudo dnf install ./tapkvm-server-<version>-1.<arch>.rpm` (box) or `./tapkvm-client-<version>-1.<arch>.rpm` (app) | Install the newer .rpm the same way |
| Windows (app) | Unzip `tapkvm-client-<version>-windows-<arch>.zip`, run `install.ps1` | *Help → Install update* in the app, or run the newer zip's `install.ps1` |
| macOS (app) | Open `TapKVM-<version>-macos-<set>.dmg`, drag TapKVM to Applications | *Help → Install update* in the app, or the newer .dmg. Not yet signed or notarised: the first start needs right-click → Open |
| Linux app without packages | `tapkvm-client-<version>-linux-<arch>.tar.gz` (x86_64, aarch64, armv7): unpack and run `tapkvm-client` (copy it to `~/.local/bin` to keep it) | *Help → Install update* in the app |
| Docker (server, test pattern only) | `docker compose -f docker/compose.server.yml up -d` (docs/DOCKER.md) | Rebuild the image and `up -d` again |

Settings and the database are kept by every update. Each release's notes list
anything that changes behaviour (CHANGELOG.md, *Breaking changes*).

### Updating the box

From the PC that has the TapKVM source code (recommended; builds, copies and
installs, keeping your settings and hotspot password):
```bash
scripts/deploy-pi.sh <user>@<box-address> -- --yes
scripts/pi-smoke.sh <user>@<box-address>          # check it afterwards
```
Or in the admin page: *System → Maintenance → Update TapKVM*, upload the update
package for the box's CPU (`tapkvm-<version>-arm-unknown-linux-musleabihf.tapkvmpkg`
for a Pi Zero W), or let the box fetch it from the project's GitHub releases
(*From GitHub releases* on the same card). Only packages signed with a key the
box trusts are accepted, wherever they come from.
Apps update from the app: *Help → Check for a newer version*, then *Help → Install update* (§5). An app installed from a .deb or .rpm says to update with apt or dnf.

## 19. Troubleshooting

| You see | Try |
|---|---|
| *Black picture* (input locked, page says the source sends a black picture) | The source is on but shows nothing on this display. On a Mac: System Settings → Displays, check this display is on and not mirroring a sleeping screen; move a window onto it. Try *Colour format offered → RGB only*, another adapter or another port. |
| *The source sends another resolution than the one offered* (Settings → Video & audio → HDMI input mode shows *Offered now* and *Source is sending* differently) | The box also lists other modes so every source finds one it can send. Tick *Force this mode: offer only this one* and save: the source then has only that mode to pick. If the picture stays black, the source can't send it: untick, or set the resolution in the source's own menu. |
| *No signal* | Is the source on and set to output HDMI? Reseat the HDMI cable and the ribbon cable (power off first). *Rescan input*. Try *HDMI input mode → 720p 60 Hz* |
| *No signal, probably HDCP* | The source encrypts its output (streaming boxes, Blu-ray). TapKVM can't show copy-protected video; many devices can turn HDCP off in their menu |
| *Unsupported mode* | Set the source to 1080p or 720p (§8) |
| Picture stutters | Check *Dashboard → Network* signal; move the box or the router; lower the *Uplink budget*; fewer viewers at once |
| *No audio* | The audio wires aren't connected (C790), or the source sends no sound |
| App says the certificate changed | Expected after a reinstall, a restored backup or a new certificate: compare the new fingerprint with the dashboard, then *Accept new certificate* |
| Can't reach the admin page | Same network? Try the IP address instead of `.local`. If the Wi-Fi changed, look for the *TapKVM-Setup-…* hotspot (§12) |
| Forgot the admin password | On the box: `sudo tapkvm-server admin user passwd admin` prints a new one (and signs that account out everywhere) |
| Lost the authenticator phone | Use a recovery code; or on the box: `sudo tapkvm-server admin totp reset <user>` |
| Card says *USB cable to the HDMI source not detected* though it's plugged in | The source switched its USB port off after the box restarted: unplug and replug the cable, or restart the source |
| The box restarted on its own during an update | Older versions (1.0.13 and before) could; from 1.0.14 the update asks for a reboot instead. See OPERATIONS.md § Troubleshooting |
| Pointer doesn't move during remote control | *Mouse type → Relative*; check the USB data cable and that it's in the Zero's *USB* port; the card should say *ready* |
| Pointer lands in the wrong place or moves slowly | Click the picture to capture the mouse (relative mode); or *Re-home pointer* and adjust *Pixels per mouse step*; or try *Absolute* |
| Dashboard shows undervoltage | Use a 5 V 2.5 A supply and a short, thick cable |
| Something else | *System → Maintenance → Diagnostics & power → Download diagnostics* and look in *Logs & audit*; [OPERATIONS.md § Troubleshooting](OPERATIONS.md) |

## 20. Words used in this guide

| Word | Meaning |
|---|---|
| **Admin / viewer** | TapKVM account types: admins manage, viewers only watch |
| **Pairing code** | 6-digit code that signs an app in without typing a password (10 minutes) |
| **Fingerprint** | A long code identifying the box's certificate; compare it to know you reached *your* box |
| **Elevation** | 20 minutes of permission for root-level actions, unlocked with your authenticator code |
| **Authenticator / TOTP** | The app on your phone that shows a new 6-digit code every 30 seconds |
| **Recovery codes** | One-time codes that replace the authenticator if you lose it (download them when you turn the authenticator on) |
| **EDID** | What the box tells the source about which resolutions it accepts (the HDMI input mode) |
| **HDCP** | Copy protection on HDMI; TapKVM can't capture protected video |
| **RTSP** | A standard video-stream format used by cameras, Home Assistant and VLC |
| **MQTT** | The messaging system Home Assistant uses for device status |
| **Audit trail** | Tamper-evident record of who did what |
