# tapkvm-client: the TapKVM client

The client is a window program. It shows the picture and sound of a TapKVM box, and it controls the source of the box with your keyboard and mouse. It is built for these systems:

- Windows (x64 and ARM64).
- macOS (Apple Silicon). From 1.0.15, Macs with an Intel processor are not supported (D147).
- Linux (x86-64, ARM64 and ARMv7 with a desktop, including a Raspberry Pi 3B and up).

[PLATFORMS.md](PLATFORMS.md) tells which file is for which computer. These are native apps, not web pages (D27). The apps for phones and tablets use the same protocol ([PROTOCOL.md](PROTOCOL.md)): [ANDROID.md](ANDROID.md) and [IOS.md](IOS.md).

From 1.0.15 (D144), there is one client, and it has no command-line commands. Adding servers, recording, updates and the full-screen screen are all in the window. It does not run on a Pi Zero W, Pi 1 or RISC-V board.

## Install

**Windows:** run `tapkvm-client-<v>-windows-x64-setup.exe` (or `-arm64-setup.exe`). It installs for your user, without administrator rights, to `%LOCALAPPDATA%\Programs\TapKVM`, and adds *TapKVM* to the Start menu. A desktop shortcut and the PATH are optional. The file has no paid Windows certificate, so Windows can show *Windows protected your PC*. Compare its SHA-256 with `SHA256SUMS-desktop` in the release, then select *More info* and *Run anyway*.

The setup program replaces an earlier installation, also one from `install.ps1`, and keeps your boxes and settings. To remove it, open the list of apps in the Windows settings and select *TapKVM client*. For a script: `/VERYSILENT /SUPPRESSMSGBOXES`. The file `tapkvm-client-<v>-windows-<arch>.zip` has the app without an installation.

**macOS:** open `TapKVM-<v>-macos-apple-silicon.dmg` and drag TapKVM to Applications. The app is signed ad hoc, not notarized. Thus, for the first start, right-click the app and select Open. There is no build for Macs with an Intel processor (D147). If you build a copy for one by hand, the copy says so when it checks for updates.

**Debian, Ubuntu, Raspberry Pi OS:** `sudo apt install ./tapkvm-client_<v>_<arch>.deb` (`amd64`, `arm64`, or `armhf` for 32-bit ARM). **Fedora and similar:** `sudo dnf install ./tapkvm-client-<v>-1.<arch>.rpm` (`x86_64`, `aarch64`, `armv7hl`). The client is then in the menu as **TapKVM**.

The package installs `/usr/bin/tapkvm-client`, the full-screen launcher `/usr/bin/tapkvm-client-kiosk`, the menu entry and icons. Links have the names of 1.0.14 (`tapkvm-viewer`, `tapkvm-viewer-kiosk`). The install also turns on the small update service (see *A package install* below).
- The package needs Debian 12 (bookworm), Raspberry Pi OS bookworm, Ubuntu 22.04, Fedora 36 or newer (glibc 2.35). apt or dnf refuses an older system.
- **Older systems** (Rocky Linux and AlmaLinux 8 and 9, Ubuntu 18.04 and 20.04, Debian 10 and 11, Amazon Linux 2) use `tapkvm-client-compat`. This is the same client, linked for glibc 2.17 (D153). Use one of these:
  - `sudo apt install ./tapkvm-client-compat_<v>_<arch>.deb`
  - `sudo dnf install ./tapkvm-client-compat-<v>-1.<arch>.rpm` (`yum` on Amazon Linux 2)
  - `tapkvm-client-<v>-linux-<arch>-compat.tar.gz`

  The compat package installs the same commands and keeps the settings. The two packages replace each other (with dnf, add `--allowerasing` to change from one to the other). Each package updates to its own kind. The compat client needs the sound library of the system (libasound). On very old systems, the graphics libraries can be too old for the window.
- The armhf package is for ARMv7 and newer (Pi 2, 3, 4, 5 and Zero 2 W on 32-bit Raspberry Pi OS). It refuses to install on a Pi Zero W or Pi 1 (D134).
- Without a package: `tapkvm-client-<v>-linux-<arch>.tar.gz` (`x86_64`, `aarch64`, `armv7`) holds the folder `tapkvm-client-<v>-linux-<arch>/` with the program `tapkvm-client`.

**From another computer, over SSH:** `scripts/deploy-client.sh <user>@<computer>` installs the client on a Raspberry Pi 3B and up with a desktop, or on any Linux PC. If the release has a .deb, the script installs it with apt. If not, it puts the program in `/usr/local/bin` with the same menu entry and launcher. Options:
- `--kiosk [SERVER]`: a screen that only shows the box (see [Full screen at login](#full-screen-at-login-kiosk)). This option also turns off Wi-Fi power saving.
- `--autostart`: open the window when the desktop starts. With `--fullscreen`, open it full screen and playing.
- `--release <dir>`: take the client from this release folder. The default is the newest client release in `dist/release/`, or else the build in `dist/prod/bin/`.
- `--uninstall`: remove the client, its menu entry and its start at login. Saved servers stay.

The script needs key-based SSH and sudo on that computer. It does not sign in to the box. After the script, add the box in the window. Its `--help` has the details.

**Start the client:** from the menu, or with `tapkvm-client [SERVER] [--fullscreen]`. The window opens with the server list. With `SERVER` (the name or address of a saved server), it connects to that server. With `--fullscreen`, it opens full screen. On Windows, no console window opens.

## Add a server

1. Start the client. Boxes on the local network show under *On this network*. Click *Add…*. Over a VPN, type `host[:port]` under *Add by address* and click *Add…*. IPv6 works bare or as `[fe80::1]:8443`. The address must be private (see *First contact* below).
2. **Certificate check:** TapKVM boxes use their own certificate. The client shows its fingerprint with **Accept** and **Reject**. Accept only if it is the same as on the dashboard of the box or in `/root/tapkvm-admin-credentials.txt`. The client keeps the certificate (pinned, D4).
   - **If it changes later** (reinstall, a backup with a new certificate, the own certificate of the admin), the client stops. It shows a second warning with the old and new fingerprints. **Accept new certificate** pins the new one and connects again. **Reject** goes back to the server list (D41).
   - *Sign in again…*, *Add by address* and *Add* for a box that is already saved compare the certificate with the saved one. If it is different, the client shows the same red warning, never the first question. If you accept, the sign-in screen comes next. If it is the same, the sign-in screen comes immediately. Signing in never changes a saved certificate. Only *Accept new certificate* changes it (D173).
3. **Sign in** with username and password, and the authenticator code if the account has one. Or tick *Use a 6-digit pairing code from the admin page* and enter a code. Click *Sign in* or press Enter. An admin makes the code on the admin page of the box: Clients & users → Add a client. The client does not keep the password. It clears the password and the codes when you sign in, click *Back* or *Reject*, or start a new probe. The box gives this computer a device token.

The server list then has *Connect*, *Settings…* and a menu (*Make it the default*, *Sign in again…*, *Forget…*). *Forget…* removes the address, certificate and sign-in from this computer. The device stays in the list on the box until an admin removes it there (Clients & users, Devices). Until then, its sign-in stays valid on the box. A sign-in that ends after you leave the form or forget the box is not kept. The client tells the box to end it.

### First contact: private addresses only

When you add a box by its address, the client has no certificate to compare with. On the internet, another computer can answer as the box and then receive the password. Thus the client makes the first contact only at these addresses:

- private addresses (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, IPv6 `fc00::/7`)
- loopback and link-local addresses
- shared addresses (`100.64.0.0/10`), which many VPNs use
- names that have at least one such address.

The client refuses a public IP address, and a name that has only public addresses. It sends nothing to the box, and the message tells you to use the pairing link. The client looks up the name one time and connects only to its private addresses. It uses no proxy for this connection.

- A name can have a private address and also a public IPv6 address, for example at home. The client then uses only the private address.
- Pairing links and saved boxes do not have this limit, because their certificate is pinned.

### Add a box over the internet (D176)

Use the pairing link of the box. Its address alone does not add a box over the internet.

1. An admin makes a pairing code on the admin page of the box: Clients & users → Add a client. The pairing link is `tapkvm://pair?host=…&code=…&fp=…`. When remote access is on, the link also has `&tunnel=<hostname>` ([REMOTE-ACCESS.md](REMOTE-ACCESS.md)).
2. Paste the full link into *Add by address* and click *Add…*. The client clears the field, because the link holds the one-time code.
3. The client tries the own address of the box first. If the box does not answer within 2 seconds, the client uses the tunnel in the link. The certificate in the link is pinned on both ways. There is no certificate question.
4. The client sends the code only to the certificate in the link. If the box or the tunnel presents another certificate, the client stops and shows that certificate. It does not send the code. Cloudflare carries only encrypted data, so it cannot read or use the code. The box limits wrong codes.
5. The client saves the box with its tunnel hostname. This is the hostname that the box reports, else the one in the link. Later connections use the own address first and the tunnel when the box does not answer (see *Over the internet* below).

Rules:

- A link with a tunnel that is not a plain hostname pairs on the own network of the box only. The client does not use that tunnel.
- If you type the internet address of a box, the client does not try it. It tells you to use the pairing link (see *First contact*). If a typed hostname does not answer as a box, the message also tells you to use the pairing link.
- A pairing link never changes the certificate of a saved box. If the box is saved with another certificate, the client does not send the code. Use *Sign in again…* to see the certificate (D173).

## Watch and control

### The window (D124)

- **Bars:** the window has a **menu bar** (File, View, Control, Sound, Help) and a **toolbar** with the most used commands. The **status bar** always shows these items:
  - connected or not
  - how the link is protected (🔒 *Encrypted (TLS, certificate pinned)* or 🔓 *Unencrypted video on the local network*)
  - the size and rate of the picture
  - who has remote control, and which mouse type the box presents
  - the volume and the number of viewers.

  You can hide the toolbar and the status bar (View).
- **Full screen:** one bar stays at the top. It has the menu, the toolbar with *Take control* / *Release control*, *Exit full screen* in place of *Full screen*, and *Quit*. The toolbar shows here even if it is hidden in View. The status line comes after it (D142). The status bar at the bottom goes away, so nothing shows two times. A full-screen screen starts in watch-only mode. When you leave full screen, the client gives back the control that you took in full screen (D133). Control that you took in the window stays (D142).
- **Menu ticks:** some entries show a check mark when they are on or in use. These are View → Full screen, Picture size, Smooth when resized, Statistics, Stream quality, Toolbar, Status bar, Control → Mouse type and Sound → Mute. The check mark is in its own column, which is empty when the entry is off, so the labels align. A selected row has the soft accent colour of the theme. Its text is easy to read in the light and the dark theme (D182).
- **A box with a new address (D192):** your router can give the box another IP address. If the box does not answer at the saved address, the client looks for it.
  - It tries the other private addresses that the box told it, and the addresses where the box was before. Then it searches the network with mDNS for the certificate of the box.
  - It uses a new address only if the pinned certificate answers there. No other device gets your sign-in.
  - It then saves the new address. The name, the sign-in and the settings of the box stay. A shortcut or a start entry with the old address still opens the box.
  - A box saved by a hostname keeps it while the hostname works. If it no longer exists, the client saves the address (D193).
  - mDNS works on the same network only. Over a VPN, the client tries the addresses that it knows.
- **Over the internet (D159):** a box with remote access on tells the client the hostname of its tunnel. Remote access is on the admin page of the box, in Settings → Network → *Remote access* ([REMOTE-ACCESS.md](REMOTE-ACCESS.md)). The client saves the hostname with the box. If this computer has not reached the box at home, type the hostname as the *Internet address* of the box in Server settings. If the box says on its own network that it has no tunnel, the client removes the saved hostname. To add a new box over the internet, use its pairing link (see *Add a box over the internet*).
  - If the box does not answer on its own address within 2 seconds, the client checks that the tunnel reaches the box. It uses the pinned certificate of the box for this check, then connects through the tunnel. The status line then ends in *over the internet*.
  - While the client uses the tunnel, it checks the own address of the box in the background. When the address answers two times in a row, the client goes back to it, without a lost-connection message.
  - The client never uses the unencrypted local-network video (D62) through the tunnel. The Pi kiosk does the same (it runs this client).
  - If the tunnel answers with a different certificate, the client does not use it. It shows the red certificate warning (D41) with the fingerprint that the tunnel presented. It does not try the own address of the box again and again.
  - If the certificate through the tunnel belongs to another box on your list, the warning names that box, and you cannot accept the certificate. The cause is usually one tunnel token on two boxes.
  - On the own address of the box, the warning also names the other box, but you can accept the certificate. This is correct when one box is on your list two times (at home and through a VPN), or when an admin installed one certificate on two boxes.
  - To remove a saved internet address, click *Remove* beside the field in Server settings, then *Save*. An empty field keeps the saved address.
  - *Open the admin page* is in the ⋯ menu of a saved box, and in the File menu while you watch it. It works at home and away (D185). The page opens in your browser through this program, with no certificate warning. Close the program, and the page stops. Away from home, an administrator must first turn on *Admin page over the internet…* in the same menu. The box then asks for the authenticator code or the password ([REMOTE-ACCESS.md](REMOTE-ACCESS.md#the-admin-page-over-the-internet-d185)). A box before 1.3.0 opens its page at its own address, at home only.
- **Server list:** every saved server with *Connect*, *Settings…* and a menu (make it the default, sign in again, open the admin page, forget). Below are the boxes on the network that you do not have yet, then *Add by address*.

| Key / action | Effect |
|---|---|
| **F**, **F11** or double-click | Full screen |
| **Esc** | Leave full screen, also while you control the source (D142). In a window, while you control the source, Esc goes to the source. The web preview leaves full screen on one press |
| **M** | Mute / unmute |
| **+** / **−** | Volume ±10 % |
| **S** | Statistics overlay: stream format, received fps/bitrate, the video decoder, decode errors and skipped frames, audio queue, A/V offset. It also shows how the link is protected |
| **R** | Start or stop recording (File → Start recording, see [Record](#record)) |
| **P** | Save a PNG snapshot of the picture (`tapkvm-YYYY-MM-DD_HH-MM-SS-mmm.png`, local time) to the snapshots folder. This is Pictures, unless Preferences name a different folder |
| **Ctrl+I** | Connection details: server, version, the account you are signed in as, and encryption. The route: this network, or over the internet through the tunnel of the box. Also the hostname of the tunnel, the fingerprint of the certificate (with *Copy*), picture, quality level, mouse type, and who controls |
| **Ctrl+,** | Preferences |
| **Ctrl+W** / **Ctrl+Q** | Back to the server list / quit. While you control the source, Quit (and closing the window) first asks for confirmation (*Quit while controlling the source?*). To stop this question, turn off Preferences → *ask before closing while controlling a source* (on by default) |
| **F1** | The list of shortcuts |
| **Ctrl+Alt+C** / **Ctrl+Alt+R** | Take / release remote control (on a Mac: Control+Option+C / Control+Option+R) |
| **Ctrl+Alt+M** | With a relative mouse: free the pointer for the menus, or hold it again. Control stays (on a Mac: Control+Option+M) |

While the window controls the source, every key goes to the source. Only Ctrl+Alt+R, Ctrl+Alt+M with a relative mouse, and Esc in full screen stay with the client. The other shortcuts work again after you release control.

### Remote control

You need the *remote control* permission, and remote control must be on (D44, D49):

- Click *Take control* on the toolbar or in the Control menu. Mouse, drag, scroll wheel and keyboard on the picture then go to the source.
- **On a touchscreen (D239):** a tap clicks. A long press or a tap with two fingers is a right click, and a tap with three fingers is a middle click. Two fingers turn the wheel, and one finger drags. With a relative mouse, one finger moves the pointer. To drag, tap, then touch again and move. A touchpad uses the gestures of your system.
- **Control → Send keys** sends keys that your own system would keep, for example Ctrl+Alt+Del, Alt+Tab, Alt+F4, the Windows key, Print Screen and Ctrl+Alt+F1. **Type the clipboard** and **Type text…** make the box type text key by key (passwords, commands). If the clipboard has no text, the client says so and types nothing. **Macros** shows the saved macros of the box. **Power** wakes the source or pushes its power button.
- **Mouse type:** the box presents an *absolute* mouse or a *relative* mouse. The relative mouse is the default (D240), and almost every source takes it. With the absolute mouse, the pointer goes to the exact point, which is best for a computer. The mouse type is a setting of the box, and the status bar shows it.
  - While you hold remote control, you can change it in **Control → Mouse type** (D125). The client asks first, because the source sees the keyboard and mouse disconnected and connected again. The change also applies to everyone on the box. After the change, take control again.
  - You can also set it on the admin page (Settings → Remote control → Remote control (keyboard/mouse)).
  - With a relative mouse, the window holds the pointer while you are in control. It sends movement as a connected mouse does. Your clicks go to the source only (D237). Ctrl+Alt+M frees the pointer for the menus, and a click on the picture holds it again. Ctrl+Alt+R releases control. *Control → Reset the pointer position* moves it to a known corner again.
- On the unencrypted local-network video link, keyboard, mouse and power are not available, because they never go unencrypted. The Control menu says so. To always use the encrypted connection, untick *Use unencrypted video* in the settings of the server.

### Stream quality

View → Stream quality (D125) has *Automatic* and the fixed levels. With *Automatic*, the box adapts to the viewers and the Wi-Fi. The menu shows each fixed level with its size, frame rate and Mbit/s, for example "1280×720 at 60 fps, 4 Mbit/s". The box has one encoder, so the choice applies to everyone who watches.

Your account needs the permission to change settings (admins have it). Without it, the menu shows the level in use. The levels come from what the source sends and what the board can encode. You set the size of the HDMI signal itself on the source.

### When the box restarts

After system updates, the box can need a restart (D197). A bar above the picture then shows the time that is left and the reason (D198). It covers nothing, and you can continue to work.
- ***Postpone*** asks the box to restart later. The button shows only if your account may do this. It does not show on the unencrypted link.
- If the restart is postponed or called off, the client shows *The box does not restart now.*
- When the box restarts, the client connects again automatically.

### Settings for each server

*Settings…* in the list, or File → Server settings. The client saves them for each server in `client.toml`:

| Page | What |
|---|---|
| Server | Name (you choose it), notes, address, account and certificate. *Forget this server* |
| Connection | Connect again automatically. Use the unencrypted local-network video when the box offers it (off = always TLS). That link carries only video: *Take control* first connects again with encryption for the session (D133) |
| Picture | How this window shows the picture (what the box sends is in **View → Stream quality**). Stretch to window (default, D133), fit to window, fill (crop) or actual size (1:1). Smooth or sharp when resized. Start in fullscreen. Statistics |
| Sound | Play the sound of this server. Its own volume and mute instead of those of the app. While the box sends no sound (HDMI sound off, or nothing connected), these three settings show off and you cannot use them. Your choice comes back with the sound (D134) |
| Keyboard and mouse | Take control when the picture shows. The pointer shown over the picture (small cross, arrow, hidden). Scroll speed and direction. Ask before a power action or Ctrl+Alt+Del |
| Diagnostics | *Share diagnostics with this box*, off by default (D263). The admin of the box can then see the app, the system, the graphics chips and the decoder of this computer. The admin also sees how well the stream plays. The box keeps the last 10 connections for 30 days. It deletes them when you turn this off |

### Preferences

File → Preferences has the settings of the app on this computer:

- light, dark or as the system
- size of text and buttons
- toolbar and status bar
- the default server, and whether to connect to it at start
- ask before closing while controlling a source
- full screen at login (*Turn on* / *Turn off*, see [Full screen at login](#full-screen-at-login-kiosk))
- the name of this device as the box shows it. The default is the name of the computer and a short mark, for example `office-pc (7f3a)`. Each installation makes its own mark one time. The box takes two devices of one user with the same name as one device, and revokes them together. Devices that are signed in keep the name that the box knows
- video decoding: *Automatic*, *Hardware* or *Software* (see [Video decoding](#video-decoding))
- the snapshots folder (when you set it, recordings go there too)
- updates (see [Updates](#updates)).

The client watches and controls. You manage the users, video settings, mouse type and updates of the box on its admin page. To open it, use *Open the admin page* in the ⋯ menu of the box.

### Video decoding

*Video decoding* selects what decodes the picture on this computer. It is in the *Video* part of the preferences. While you watch a box, it is also in the *View* menu:

- **Automatic** (the default): on Linux and macOS, the graphics chip decodes the video if it can. If not, the client decodes in software with OpenH264. On Windows, *Automatic* is software.
- **Hardware:** the graphics chip decodes the video if it can, on each system. The client then uses the chip also if software is faster. After a fault, the client continues in software.
- **Software:** the client always decodes in software. Select this if the picture is wrong or stops.

The change starts at the next keyframe, about one second later, also while a stream runs. The setting stays after an update. The apps for phones and tablets have the same three values.

**What the graphics chip needs:**

| Computer | What it needs | Name in the statistics |
|---|---|---|
| Linux, x86-64 or 64-bit ARM | a graphics driver with Vulkan Video for H.264. Without it, a VA-API driver | *Vulkan Video* or *VA-API* |
| Linux, other processors | a VA-API driver | *VA-API* |
| ARM board with 64-bit Linux | without the two above, a V4L2 driver that reads the H.264 stream itself and gives NV12, such as `bcm2835-codec` or `venus` | *V4L2* |
| Windows, x64 or ARM | a graphics driver with Vulkan Video for H.264. Without it, each driver that gives its video decoder to Windows | *Vulkan Video* or *Direct3D 11* |
| Mac with Apple Silicon | macOS 11 or newer. The decoder (VideoToolbox) is a part of macOS | *VideoToolbox* |

TapKVM does not install drivers. Without a good driver, the client decodes in software. To see what the driver has on Linux, run `vulkaninfo | grep VK_KHR_video_decode_h264` or `vainfo | grep H264`. On an ARM board, run `v4l2-ctl --list-devices`.

**Graphics chips with an H.264 decoder (D269).** The list is from the documents of the makers and of the Linux drivers. It starts with the chips of 2015. TapKVM has no list of chips in its code. The app uses each chip that passes the test, also an older or a newer one.

| Maker | Chips | VA-API driver on Linux |
|---|---|---|
| Intel Core and Core Ultra | 6th generation (Skylake) and all later ones: HD, UHD, Iris and Iris Xe graphics | `intel-media-driver` (Debian and Ubuntu: `intel-media-va-driver`) |
| Intel Atom, Celeron, Pentium and N series, for example in mini PCs and thin clients | Apollo Lake (J3455, N4200), Goldmont Plus (J4105, N4100, J5005), Jasper Lake (N5105, N6005), Elkhart Lake (J6412), Alder Lake-N (N95, N100, N305), Twin Lake (N150) | the same |
| Intel Arc | all | the same |
| AMD processors with graphics | Carrizo, Bristol Ridge and Stoney Ridge (A and E series). All Ryzen, Athlon and Ryzen Embedded with graphics, from Raven Ridge (2200G, V1000) to Ryzen AI. Steam Deck | Mesa (Debian and Ubuntu: `mesa-va-drivers`) |
| AMD Radeon cards | RX 400, RX 500, Vega, Radeon VII, and RX 5000 to RX 9000 | the same |
| NVIDIA GeForce, and the professional cards of the same years | GTX 10 series (Pascal), GTX 16 series, and all RTX | `nvidia-vaapi-driver`. The driver from NVIDIA also has Vulkan Video |

**Each generation (D269).** *Source* means that the source or the documents of the driver name it. *Expected* means that the generations before and after it have the decoder, and that the list has no document for it.

| Maker | Generations | Basis |
|---|---|---|
| Intel Core | 6th (Skylake), 7th, 8th, 9th, 10th (Comet Lake and Ice Lake), 11th (Tiger Lake and Rocket Lake), 12th, 13th, 14th | Source |
| Intel Core Ultra | Series 1 (Meteor Lake), Series 2 (Lunar Lake), Series 3 (Panther Lake), Nova Lake | Source |
| Intel Core Ultra | Series 2 for desktops and large laptops (Arrow Lake) | Expected |
| Intel small chips | Apollo Lake, Goldmont Plus, Jasper Lake, Elkhart Lake, Alder Lake-N | Source |
| Intel small chips | Twin Lake, the successor of Alder Lake-N | Expected |
| Intel Arc | A series (Alchemist), B series (Battlemage) | Source |
| AMD processors with graphics | Carrizo, Stoney Ridge, and Ryzen with graphics of the series 2000 to 9000, Ryzen AI 300 and 400, Ryzen AI Max, Steam Deck | Source |
| AMD processors with graphics | Bristol Ridge, between Carrizo and Stoney Ridge | Expected |
| AMD Radeon | RX 400, RX 500, Vega, Radeon VII, RX 5000, RX 6000, RX 7000, RX 9000 | Source |
| NVIDIA | GTX 10 (Pascal), Titan V (Volta), GTX 16 and RTX 20 (Turing), RTX 30 (Ampere), RTX 40 (Ada), RTX 50 (Blackwell) | Source |
| NVIDIA for professionals | Quadro P, GP100, GV100, T400 to T2000, Quadro RTX, RTX A, RTX Ada, RTX PRO Blackwell | Source |
| NVIDIA for data centres | Tesla P4, P6, P40, P100, V100 and T4, A2 to A100, L4, L40, L40S, H100, B200, B300 | Source |
| NVIDIA for data centres | L20, H200, GH200, B100 | Expected |
| All three | newer generations | Expected. The test at the start decides |

- **Processors without graphics:** the Ryzen desktop processors before the 7000 series have graphics only with a *G* in the name. Intel processors with an *F* in the name have none. These computers use their graphics card.
- **NVIDIA:** the source is the [support matrix of NVIDIA](https://developer.nvidia.com/video-encode-and-decode-gpu-support-matrix-new).
- **Mini PCs with other chips:** an Intel processor with Radeon RX Vega M has the decoder of both makers. A Mac mini with Apple silicon uses VideoToolbox. On computers with Snapdragon or Zhaoxin processors and on ARM boards, the test at the start decides. Without a decoder that passes, the app decodes in software.
- **No video decoder:** the GeForce MX150, MX330, MX350 and MX450 of laptops have none. The laptop then uses the graphics of its processor. The same is true for the small Radeon R5 M and R7 M chips of laptops that the Linux driver names Topaz.
- **AMD on Windows:** the driver has Vulkan Video only for the newer Radeon chips. Windows gives the decoder of the others to the client.
- **Fedora and openSUSE:** their own Mesa has no H.264. Install the package from RPM Fusion or Packman.

**How it works:**

- The client starts itself a second time for the graphics driver. If the driver crashes or hangs, only that process ends.
- The client looks for the libraries of the system when it opens the decoder: Vulkan, VA-API, Media Foundation or VideoToolbox. If one of them or one of its functions is missing, the client starts and decodes in software.
- On Linux and Windows, the client first tries each chip with Vulkan Video. If none passes the test, it tries each chip with VA-API or with Direct3D 11.
- `LIBVA_DRIVER_NAME` names one driver for all chips. The client first tries without it. If that fails, it uses the value.
- On a Mac, the client uses only the video hardware, not the software decoder of macOS.
- Before the client uses a graphics chip, it decodes some test pictures. Each one must be equal to the picture of OpenH264. If a computer has more than one chip, a graphics card comes first with Vulkan Video and with Direct3D 11.
- The stream starts in software. The graphics chip takes over at the first keyframe after it is ready.
- After an error, no picture for one second or a wrong size, the client goes back to software at the next keyframe. It says this one time.
- It tries the graphics chip again at the next connection to the box, also when the connection comes back by itself. After more faults it waits before it tries again: first 1 minute, then up to 1 hour. A change of the setting tries it at once.
- With *Automatic*, if software on this computer can play clearly more than the graphics chip, the client stays in software. The slower chip helps while software does not keep up.
- The client tells the box what it can play. While the computer is too busy, it tells the box a lower value. The full value comes back after 30 seconds with low load, or at a new connection. If this occurs again, the wait becomes longer, up to 16 minutes.
- The colours follow the data in the stream: BT.601 or BT.709, limited or full range. A stream without this data is BT.601. The colours are the same with each decoder, and in the apps for phones.
- If the box changes the size of the picture, the client continues with the same decoder. The mouse stays at the same place of the source.

The statistics (**S**) show the decoder in use and the size of the picture. If the client tries the graphics chip and then uses software, they also show the reason. On Windows, *Automatic* is software and does not try the chip, so there is no reason to show.

### Behaviour that you see (D8)

- On *Buffering*, *No HDMI signal* or *Reconnecting…*, the **last picture stays on screen** with a message. Audio pauses.
- When the box sends no audio, the status bar shows *no sound from the box*. If you hide the status bar, **"No audio"** shows over the picture.
- If the sound device of your computer goes away or is not ready, the client tries to open the default device again. The first try after a failure is after 10 seconds. The wait then increases to at most 5 minutes.
- The client connects again automatically (1 → 8 s backoff). If no data comes from the box for 20 s, the link is dead and the client connects again. This is also true while the client sends.
- If the device is revoked or the account is deleted, the client stops with a message. Sign in again.
- On the unencrypted local-network video link (D62), any device on the network can send a "sign-in refused" or "disconnected" message. On that link, the client does not stop for these messages. It connects again with TLS, and only the answer on the TLS link is final.
  - If the device was revoked or signed out, the box refuses the TLS connection, and the client stops.
  - If an admin only clicked *Disconnect*, the box accepts the TLS connection. The client then shows the picture again. A second *Disconnect* is final, because it comes on the TLS link.
- **A/V sync:** the client shows the picture immediately after it decodes it. Audio follows the picture through the frame timestamps (both use the clock of the server).
  - If audio is more than 40 ms ahead of the picture, the client adds a little silence. If audio is more than 80 ms behind, the client cuts some audio. Between these limits, nothing changes. The gap must stay for half a second, because one late packet is not a fault (D256).
  - Sync starts again after a break in the stream, an encoder restart or a pause. While the picture is frozen, audio plays when it arrives.
  - The client cuts the audio queue when it is more than 300 ms above its target. The target starts at 60 ms and grows after a dropout. For 5 minutes, it does not go back to a length that was too short (D256).

## Record

File → Start recording, the *Record* button on the toolbar, or **R** records what the window shows. File → Stop recording (or **R** again) stops and saves. The recording is one Matroska file (`.mkv`) with the picture and the sound, as the box sends them (D227). VLC and other video players open it.

- **Folder:** `Videos/TapKVM` in your home folder, or the snapshots folder if Preferences name one.
- **Name:** the local date and time, for example `tapkvm-2026-12-31_00-09-34-446.mkv`. A snapshot has the same name with `.png`.
- **Sound:** the box sends sound only while its source plays sound. The file has silence for the other times, so that each player starts at the first picture (D230). If none came, the message after the stop says it.
- **Another picture size:** the recording continues in a second file, with `-2` in its name.

The box itself can also record to Matroska on a USB drive or network share (docs/OPERATIONS.md).

## Updates

**Check (D170):** the client checks for a newer version at these times. It does only one check at a time.
- **At start:** it asks GitHub (when *Ask GitHub for a newer version* is on).
- **After the first connection:** it asks one time. The setting is Preferences → Updates: *After connecting, ask the box for a newer version of this app* (on by default).
- **Every 24 hours** while the client runs: it asks GitHub, and the box when it is connected.
- **Help → Check for a newer version** asks immediately. If GitHub has a newer version, the client downloads it, installs it and starts again. Before it starts again, it closes the stream. If you control the source or record at that moment, it does not start again: the notice shows *Restart now*.

The client always asks GitHub first. It asks the box only when GitHub has nothing newer, does not answer or is turned off. So a box cannot hide a release.

**Signed releases only.** The client never installs the program of a box by itself, also not after *Check for a newer version*. The box gives the program and also its checksum. Thus a bad box could run any program on each computer that connects.

**The notice** is a dialog, one time. After *Later*, it is a card above the list of servers. While you watch a box, the button *Update…* in the toolbar opens it.

**Install by itself:** Preferences → Updates → *Install updates automatically* is on by default. Settings files from before 1.2.0 load with it on. When it is on and a check finds a newer version on GitHub:
- **A copy that can replace itself** installs the update in the background. Examples: Windows (the folder from the zip), Linux from the tarball, or any copy in a folder that you can write to. Then see *Start of the new version*.
- **A Mac copy:** the client replaces the whole app from the signed disk image (see *A Mac* below).
- **A .deb or .rpm copy:** the client asks the update service of the package, which installs the new version (see *A package install* below).
- **Without that service, or on a Mac where the app cannot be replaced:** the client downloads the file from GitHub and checks it. It keeps the file in Downloads. The notice tells you that one step is left. *Last step* (or Help → Install update) shows the `apt`, `dnf` or `open` command. The client never uses `sudo`. If the checked file is already in Downloads, the client does not download it again.
- **A copy in a folder that you cannot write to** (for example `/usr/local/bin` as a normal user, or `C:\Program Files`): the client shows the notice only.
- When more than one window is open, one window installs the update. The others wait for it, then use the installed version. The lock is a small file beside the program (`.tapkvm-client.lock`).
- The client does not install the same version two times in one run. If an update fails, the notice shows the reason. Help → Install update tries again.

**Start of the new version (D198):** the client starts again without a click when this does not disturb anybody.
- **The list of servers, not in use:** immediately.
- **A full-screen display** (full screen at login, or started with `--fullscreen`): after a notice of 10 seconds.
- **A normal window that shows a box:** after 10 minutes without keyboard, mouse or touch in the window.
- **Never** while you control the source or record. Also not while a dialog, a message or an admin page is open, or while there is text that you typed.
- The new version opens the same box in the same window: size, place, maximized or full screen. Wayland does not give the place of a window.
- *Restart now* starts it immediately. Before this, the client closes the stream and gives back keyboard and mouse control, as Quit does.

**If the new version does not start:** the client starts the new program one time before it uses it. If that fails, the old version stays. The old program stays beside the new one until the new one ran for one minute. The client does not install a version by itself again if that version did not stay. Help → Install update tries it again.

When *Install updates automatically* is off, the client shows a notice, and Help → Install update installs the update.

**When a box offers a version:** the client shows a notice with the name of the box. Help → Install update then asks a question. The question names the box and says that the client does not check the release signature. *Install from "<name of the box>"* installs the program, and *Cancel* does nothing. Install it only if you trust the box.

A .deb, .rpm or Mac copy does not install the program of a box. There, Help → Install update shows how to update with the package manager or the disk image. If the client already has a signed release from GitHub, it ignores the offer of the box.

- **From the box:** an admin can upload builds on the *Files* page. The card *Monitoring & client updates* (System → Maintenance) names the folder and lists the builds. A client that is older than the newest client release can check when the box has nothing newer for it. The box then downloads that release, and offers it on the next check (D179). The release is in the GitHub repository that the box updates from, and the box does not download while that is turned off. During the download, *Check for a newer version* says that the box is getting it.
- **From GitHub:**
  - Preferences → Updates has *Ask GitHub for a newer version* (on by default) and *GitHub repository*. If the repository field is empty, the client uses the repository built into it, which is the same as for the box. You can also enter the `owner/name` of a different repository.
  - `TAPKVM_UPDATE_FROM_GITHUB=0` turns it off, whatever Preferences say.
  - The client uses a download only when two conditions are true. A TapKVM release key built into the client signed the checksum list of the release, and this list names the download exactly. The list is `SHA256SUMS` for Windows and Linux, and `SHA256SUMS-desktop` for the Mac disk image.
  - If the client cannot reach GitHub, it asks the box. If the box has nothing newer, *Check for a newer version* shows the reason why GitHub did not answer.
- **A Mac** (D155, D198) updates from its signed disk image. The client downloads `TapKVM-<v>-macos-apple-silicon.dmg` and checks it. It mounts the image read-only, copies the app beside the old one and checks the signature of the copy. Then it changes the names, and it never writes into an app. This needs an app in a folder that you can write to, usually Applications.
  - If the app runs from the disk image, or if a step fails, the image stays in Downloads. Open it and drag TapKVM to Applications.
- **A package install** (.deb or .rpm, D198) has a small update service of the system, `tapkvm-client-update`. The client can only ask it for an update, and gives it no name, version or file. The service then does these steps:
  - It gets the newest release from the GitHub repository built into the client, and checks the signature with the release keys built into the client.
  - It installs only a higher version of the same package, with `apt-get`, `dnf` or `yum`. It never installs the server, an older version or another package, and it never removes a package.
  - If another package manager works, it tries again for 15 minutes. If a power cut stops an install, it finishes the install at the next start of the computer.
  - `journalctl -u tapkvm-client-update` shows what it did.
  - It works only when a client asks. If *Install updates automatically* is off in the client of each user, it does nothing until somebody selects *Install update*.
  - **To turn it off for the whole computer:** `sudo systemctl disable --now tapkvm-client-update.path`. It stays off after an upgrade. A hold of the package (`apt-mark hold tapkvm-client`) also stops the update.
  - If the service is off or cannot install, the client downloads the checked package to the Downloads folder and shows the command. For example: `sudo apt install ./tapkvm-client_<v>_<arch>.deb` or `sudo dnf install …`. This is also so for a different *GitHub repository* in Preferences.
- **Checks on the program of a box:** the client gets it only over the pinned certificate of the box (never trust-on-first-use), after you confirm the question. These checks find a broken download, not a bad box. Before the client replaces anything, these conditions must be true:
  - The version is newer.
  - The download comes from `/api/client/download/<key>` of that box.
  - The file has the announced size and SHA-256.
- **Replacement:** the client writes the new file to `<exe>.new`. It renames the running program to `<exe>.old` and renames the new file into its place (this works on Windows too). The new version deletes `<exe>.old` after it ran for one minute. A window of the older version that is still open does not delete it. Restart starts the program from the path it was started from (on Linux, the path of the running program moves to `.old`). You must have write access to the folder of the program.
- **Platform key** `<os>-<arch>`: os is `linux`, `macos` or `windows`. arch is `x86_64`, `aarch64` or `armv7` (from the build target). The box selects the build by this key (API: `GET /api/client/update?platform=&version=`, `GET /api/client/download/<key>`, device token as Bearer, docs/PROTOCOL.md).
- **Audit trail:** the box records these events in Logs & audit → Audit trail:
  - the version that each client account reports, when it changes (`update.viewer_version`)
  - each download of an update (`update.viewer_download`)
  - each client build that it got from the release (`update.viewer_fetch`).

## Full screen at login (kiosk)

This is a screen that only shows the box. The client plays the default server full screen while you are logged in (thus at boot, with automatic login). If the client stops, it starts again within 3 seconds.

**Turn it on:** first, add the box in the window and sign in to it. Then select Preferences → Full screen at login → *Turn on*. It plays the default server, or the only saved server if there is one. It keeps the address of the server, so you can rename the server later. For a server with an IPv6 address it keeps the name: after a rename, select *Turn on* again. *Turn off* stops it.

If the box is not on the list any more, the client opens the list and says so.
- **Windows** keeps it running with a start entry for your user. **macOS** uses a LaunchAgent. **Linux** uses the launcher below.
- The window fills the screen with one bar at the top: *Take control*, *Exit full screen* and *Quit*, then the status line. It starts in watch-only mode (D133).
- **Quit** (on the toolbar) stops the screen until the next login. On Linux, `systemctl --user restart tapkvm-client` also starts it. After a crash, the screen starts again.
- If wgpu finds no real graphics chip (only a software renderer, as on a Pi 3B), the client draws with OpenGL (D142). `TAPKVM_RENDERER=glow` or `wgpu` forces one renderer (`gl` and `opengl` also mean OpenGL).
- On a Pi 3B, the client shows about 26 of 30 frames a second of a 1280×1024 picture. It uses about 1.6 of its 4 cores.

**On Linux, the launcher** is `tapkvm-client-kiosk`. It comes from the package, or from `packaging/client/` when `scripts/deploy-client.sh` installed the client. Run it as the user of the desktop:

```bash
tapkvm-client-kiosk enable          # or: enable <server> when several boxes are saved
tapkvm-client-kiosk status          # is it on, and is the client playing
tapkvm-client-kiosk disable
```

- **After an update** (D198), the client ends with the exit code 86, and the launcher starts the new version. Thus the screen stays on. If a new version fails three times within a minute of its start, the launcher puts the old version back.
- It runs as a systemd user service, `tapkvm-client.service`. `journalctl --user -u tapkvm-client` shows what it did.
- Its settings are in `~/.config/tapkvm/kiosk.env`, one `NAME=value` per line. `enable <server>` sets `TAPKVM_KIOSK_SERVER=` there and keeps the other lines.
- A screen set up by 1.0.14 (`tapkvm-viewer.service`, `viewer-kiosk.env`) continues to work. `enable` moves it to the names above.
- The launcher ignores `TAPKVM_KIOSK_PLAYER=hardware` (the GStreamer hardware player of 1.0.14). It prints a note to remove the line. 1.0.15 removed the hardware player.
- From another computer: `scripts/deploy-client.sh <user>@<computer> --kiosk [SERVER]` installs the client and turns this on.
- This is for a computer with a desktop. A board without a desktop (Raspberry Pi OS Lite) needs a desktop installed first.

## Settings files

- **Saved servers** (addresses, pinned fingerprints, device tokens, the settings for each server, and Preferences):
  - Linux: `~/.config/tapkvm/client.toml`
  - macOS: `~/Library/Application Support/tapkvm/client.toml`
  - Windows: `%APPDATA%\tapkvm\client.toml`
  
  The file has mode 0600 on Unix. `TAPKVM_CLIENT_CONFIG` names a different file.
  
  The client writes the file to a temporary file, flushes it to the disk, then renames it. You can open more than one window: each change reads the file again under a lock (`client.toml.lock`), so no window removes what another one saved. A lock of a program that ended is free immediately.
  
  If the client cannot write the file (for example, the disk is full), it shows an error and keeps the change while the window is open. It writes the change with the next change that it can save.
  
  If the file cannot be read at start (damaged, or edited by hand with an error), the client moves it to `client.toml.bad-<time>` and shows a message. It then starts with no saved servers, also when you start it with a server name. While this message shows, the client does not start again by itself after an update. The client never writes over a settings file that it cannot read.
  
  The damaged file still holds the sign-ins of your boxes. When you do not need it any more, delete it. *Forget…* does not change it.
- **Full screen at login on Linux:** `~/.config/tapkvm/kiosk.env` and the user service `~/.config/systemd/user/tapkvm-client.service`.
- **The last update:** `update.tried`, beside `client.toml`, has the version that an update started. The client deletes it when that version ran for one minute.
- **The window before a restart:** `restart.json`, beside `client.toml`, has the address of the box and the look of the window. The client writes it only when a service or `kiosk run` starts the new version. The next start reads it and deletes it.
- **macOS LaunchAgent:** `~/Library/LaunchAgents/org.tapkvm.viewer-kiosk.plist`. This is the name of 1.0.14, kept so the client finds a Mac that was set up then.
- **Windows start entry:** `TapKVMKiosk` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

## Upgrade from 1.0.14

1.0.14 had two programs: the desktop viewer (`tapkvm-viewer`) and the command-line client (`tapkvm-client`, also the TV box service). The `tapkvm-client` of 1.0.15 replaces both.

- **A 1.0.14 viewer** has no GitHub updater. It updates from its box. When the box runs 1.0.15, Help → Check for a newer version in the 1.0.14 viewer offers the 1.0.15 client.
  - Installed by hand: it updates itself from the box and keeps its settings.
  - Installed from a package: it tells you to update with the package manager. For example: `sudo apt install ./tapkvm-client_<v>_<arch>.deb` or `sudo dnf install ./tapkvm-client-<v>-1.<arch>.rpm`. The new package replaces `tapkvm-viewer` and keeps the settings, trusted servers and full screen at login.
- **A 1.0.14 headless `tapkvm-client` package:** when you install the 1.0.15 package, it removes the TV box service (`tapkvm-client-tv`) and the `tapkvm-tv` account. It does not move the saved server. Add the box in the window. You cannot install the 1.0.15 client on a Pi Zero W or Pi 1. On these boards, remove the old package.
- Older entries continue to start the client: a menu or script that runs `tapkvm-viewer` or `tapkvm-viewer-kiosk`, and the 1.0.14 Windows and macOS start-at-login entries.

## Problems and solutions

- **The picture stops for seconds on Wi-Fi** (seen on a Pi 3B): Wi-Fi power saving makes the radio sleep between packets. The box can then drop the screen as silent.
  - `tapkvm-client-kiosk status` gives a warning when power saving is on for the Wi-Fi in use.
  - `scripts/deploy-client.sh --kiosk` turns it off (`/etc/NetworkManager/conf.d/tapkvm-viewer-wifi-powersave.conf`, from the next reconnect or restart). `--uninstall` removes this file.
  - By hand: `sudo nmcli connection modify <Wi-Fi name> 802-11-wireless.powersave 2`, then connect again.
- **"The device was removed" or a refused sign-in:** the device or account was revoked on the box. Use *Sign in again…* in the server list.
- **The certificate changed:** see [Add a server](#add-a-server). Before you accept the new fingerprint, compare it with the dashboard of the box.
- **The picture is wrong, or *The hardware video decoder failed* comes back:** update the graphics driver. Or set *Video decoding* in the preferences to *Software*.
- **No box under *On this network*:** this is normal over a VPN or a different subnet. Add the box by address.
- **The armhf package refuses to install:** the board is ARMv6 (Pi Zero W, Pi 1). TapKVM does not run there (D194). Use a Zero 2 W, a Pi 3 or newer.
- **apt or dnf refuses the package:** the C library of the system is too old (see [Install](#install)).
- **The full-screen screen does not start on Linux:** run `tapkvm-client-kiosk status`, then `journalctl --user -u tapkvm-client`. Make sure that the box is added and signed in in the window, and that the desktop logs in automatically.
- **Logs:** to see what the client does, start it from a terminal with `RUST_LOG=info tapkvm-client`.
