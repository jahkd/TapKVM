# Setting up an TapKVM box (Raspberry Pi)

**Supported boards:** Pi Zero W (gen 1), Zero 2 W, Pi 3, Pi 4 and Pi 5. Hardware notes:
- The **C790** (TC358743) HDMI-to-CSI board is recommended.
- A USB (UVC) capture dongle also works (`video.backend = "uvc"`), but the Zero W can't transcode with it.

## 1. What you need

This guide is for a Raspberry Pi with the C790 board. Other boards (Pi 5, Rockchip, RISC-V, x86) and USB HDMI grabbers: see [HARDWARE.md](HARDWARE.md); the same `deploy-pi.sh` and installer work there and skip the Pi-only steps.

| Item | Notes |
|---|---|
| Raspberry Pi + microSD (8 GB+) | A good-quality card. Writes are minimised (D21/D31). |
| C790 HDMI-to-CSI board | Ribbon cables: 15-pin for Pi 3/4, 15→22-pin for Zero / Zero 2 / Pi 5 |
| Power supply | 5.1 V, 2.5 A for Pi 3; 5 V, 2 A for Zero W; 5 V, 5 A for Pi 5. **Check with `vcgencmd get_throttled` → `0x0`.** Undervoltage causes dropped frames. |
| Optional: I2S audio wires | C790 audio header → Pi GPIO (see §5). Without them, viewers see "No audio". |

**Remote keyboard/mouse (Pi Zero):** on a Zero, the installer turns the micro-USB **USB** port (the data port, not PWR IN) into a keyboard and mouse for the HDMI source, e.g. your DVR (§10). That port then can't take a USB stick or a USB Ethernet adapter, so in that setup the Zero uses **Wi-Fi only** and the options below don't apply. Install with `--no-usb-gadget` if you'd rather keep the port for a USB device.

**Ethernet on a Pi Zero W** (it has none built in; the Pi 3B+ does; not combinable with the remote keyboard/mouse above):

| Option | Speed | Notes |
|---|---|---|
| **USB Ethernet adapter + micro-USB OTG adapter** (recommended) | 100 Mbit/s | Plug into the Zero's **USB** port (not PWR IN). Buy one with a **Realtek RTL8152/RTL8153** or **ASIX AX88772** chip: drivers are built into Raspberry Pi OS, no setup. Avoid cheap "SR9700/QF9700/RD9700" ones (often sold unlabeled). |
| Waveshare **ETH/USB HUB HAT** for Zero | 100 Mbit/s | RJ45 + 3 USB ports, RTL8152B, spring pins under the Zero (no soldering). Same driver as above. Check that it still leaves the GPIO header free if you wire HDMI audio (§5). |
| ENC28J60 SPI module (`dtoverlay=enc28j60`) | 10 Mbit/s | Cheapest, but slow and CPU-heavy on a Zero. Not recommended. |

**Ethernet straight to a DVR/NVR** (no router on the cable): give both ends fixed addresses on a small private subnet, with **no gateway** on the Pi side, e.g. Pi `192.168.250.1/30`, DVR `192.168.250.2/30` (set the DVR's address in its own menu first). The Pi keeps using Wi-Fi for your home network. A cable without a gateway does not count as "online", so the Wi-Fi watchdog and setup hotspot keep working. The Pi does not route between the two: the DVR stays off your home network.
```bash
sudo nmcli con add type ethernet ifname eth0 con-name dvr-link ipv4.method manual ipv4.addresses 192.168.250.1/30 ipv4.never-default yes ipv6.method disabled
```

**Wiring the C790:**
- Connect the ribbon to the camera (CSI) connector. On the Zero, contacts face the board.
- On a **Pi 5**, note which port you used, `CAM0` or `CAM1`; the installer's `--pi5-port` defaults to `cam1`.

## 2. Flash the OS

1. With **Raspberry Pi Imager**, choose **Raspberry Pi OS Lite**:
   - **32-bit** for the Zero W (ARMv6);
   - **64-bit** recommended for Pi 3/4/5.
2. In Imager's settings:
   - set a hostname (e.g. `tapkvm`), username and password;
   - **enable SSH**;
   - optionally preconfigure Wi-Fi. If you don't, the TapKVM setup hotspot handles it later.
3. Boot the Pi and SSH in: `ssh <user>@tapkvm.local`.
   - **Trixie (Raspberry Pi OS 13)** is supported and is the default image. Imager's settings are applied by cloud-init on the first boot. On a Zero W the first boot takes **5–10 minutes** (filesystem resize + cloud-init); the green LED flickers while it works. Wait before deciding it failed.
   - If SSH never answers, the settings were probably not applied: re-flash and check that Imager's customisation step (hostname, user, Wi-Fi, SSH) was filled in. `/var/log/cloud-init-output.log` on the card shows what ran.
   - Trixie already uses zram swap (`rpi-swap`); the installer keeps it and only adds its own zram config on older images.

## 3. Get TapKVM onto the Pi

Build the binaries on a PC (docs/BUILD.md), or take them from a release:
```bash
scripts/build-all.sh arm-unknown-linux-musleabihf        # Zero W
scripts/build-all.sh aarch64-unknown-linux-musl          # Pi 3/4/5 on 64-bit OS
```
**Not sure the board is ready?** `scripts/preflight.sh` (on the board, from the copied project folder) reports on the clock, the package sources, the tools the installer needs and whether the Wi-Fi can be a setup hotspot; `sudo scripts/preflight.sh --fix` repairs what it safely can. The installer does the same as its first step, so this is only for finding out why an install on an old image fails.

**Shells.** The installer makes zsh with Oh My Zsh the login shell for root and every person's account, updated to the newest Oh My Zsh and plugins on every install and update (D88); `--no-zsh` leaves shells alone. `scripts/preflight/shells.sh` shows what is in place.

**A tool the distribution can't provide?** Add `--allow-brew` to the installer: on x86-64 and 64-bit ARM it may then take that one tool from Homebrew's newest release (its own no-login account `linuxbrew`; minimum versions in `scripts/preflight/brew.lock`). Not available on 32-bit ARM boards such as the Pi Zero W. Later, `sudo scripts/preflight/brew.sh --update` updates what came from it.

**Network not run by NetworkManager** (systemd-networkd, ifupdown, connman): the installer leaves it alone. TapKVM then works over the network you have, without the Wi-Fi page's setup and the hotspot.

**Easiest, from your PC** (builds, copies, runs the installer over SSH; set up key login once with `ssh-copy-id <user>@tapkvm.local`):
```bash
scripts/deploy-pi.sh <user>@tapkvm.local -- --reboot   # first install: asks the hotspot password (hidden)
scripts/deploy-pi.sh <user>@tapkvm.local --check       # after the reboot: hardware check
scripts/deploy-pi.sh <user>@tapkvm.local -- --yes      # later updates: no questions, keeps the hotspot password
```
A password you choose is never shown on screen or put on a command line. Press Enter at the prompt instead and the device makes a random one of its own (there is no default password, D141): the installer's summary shows it once, and it stays in `/etc/tapkvm/hotspot.psk` (root only). Change it later in Settings → Network → Setup hotspot.
Or by hand: copy the project folder, or at least `scripts/`, `deploy/`, `docs/`, `README.md` and `dist/prod/bin/<platform>/` (`linux-armv6` for a Zero W; [PLATFORMS.md](PLATFORMS.md)), to the Pi:
```bash
rsync -a --exclude .git --exclude dist ./ <user>@tapkvm.local:tapkvm/
rsync -a --mkpath dist/prod/bin/linux-armv6/ <user>@tapkvm.local:tapkvm/dist/prod/bin/linux-armv6/   # your platform's folder
```

## 4. Run the installer (as root)

```bash
cd tapkvm
sudo ./scripts/setup-pi.sh                                     # hotspot password: a random one, shown at the end
sudo HOTSPOT_PASSWORD='choose-a-good-one' ./scripts/setup-pi.sh  # or choose it now
```

**What it does** is printed step by step (also in the script header):
1. installs packages;
2. configures the C790 overlays and memory;
3. turns on SD-card protection;
4. configures Wi-Fi and the setup hotspot;
5. installs TapKVM and its systemd services;
6. creates the database, TLS certificate and **admin account**.

**Options:**

| Option | Effect |
|---|---|
| `--binary PATH` | Use a specific `tapkvm-server` binary |
| `--yes` | Non-interactive |
| `--skip-packages` | Offline re-run (old name `--skip-apt`) |
| `--pi5-port cam0` | C790 on the Pi 5's CAM0 port |
| `--reboot` | Reboot at the end without asking |
| `--no-usb-gadget` / `--usb-gadget` | Pi Zero: keep the USB data port a host port / undo that |
| `--no-zsh` | Leave login shells as they are |
| `--no-security-tools` | Don't install fail2ban, needrestart, apt-listbugs and libpam-tmpdir (by default the ones this system supports are installed once, in the background, and then managed in the admin page; D121) |
| `--allow-brew` | May take a tool the package manager can't provide from Homebrew's newest release (x86-64 and 64-bit ARM; D86) |
| `--force-os` | Install on an operating system marked "not supported" in `distros/` (at your own risk; distros/README.md) |
| `--reset` | Wipe TapKVM's data and settings, then install as new; asks you to type `RESET` (docs/OPERATIONS.md § Starting over on a device) |

`--no-usb-gadget`, `--pi5-port` and `--no-zsh`, and your answer to switching the network to NetworkManager, are kept in `/etc/tapkvm/install.env` and used again by every later run and update (D134). Delete a line there to be asked again.

**Environment:** `HOTSPOT_PASSWORD` (setup hotspot, 8–63 bytes: plain letters count 1, accented letters 2), `WIFI_COUNTRY` (two letters, e.g. `PK`; some boards keep Wi-Fi blocked without one).

**Other boards and PCs:** the same installer (also available as `scripts/setup.sh`) runs on Debian, Ubuntu, Armbian (apt), Fedora, Rocky Linux, AlmaLinux, RHEL, CentOS Stream (dnf, or yum on older ones), openSUSE (zypper) and Arch (pacman), on armv6l, armv7l, aarch64, riscv64 and x86_64. It installs the distribution's names for GStreamer and the other tools, plus board extras where the OS provides them: Rockchip MPP (Radxa, Orange Pi 5), NXP i.MX VPU plugins, VA-API drivers on x86. A package the distribution doesn't have is skipped with a note; the install stops only if the essentials (`gst-launch-1.0`, `v4l2-ctl`, `nmcli`, `iw`) are missing. Raspberry Pi steps (config.txt overlays, GPU memory) are skipped elsewhere. It also unblocks Wi-Fi at every boot and makes sure SSH is on. `scripts/test-distros.sh` checks the package step, the unit tests and the packages in a clean container of every supported distribution (the list: `scripts/lib/distro-images.txt`; docs/TESTING.md).

**On other systems (D134):** Fedora, Enterprise Linux and openSUSE run firewalld (Ubuntu may run ufw): the installer opens the admin page's port there so you can reach it. Arch gets a full upgrade with the packages (Arch doesn't support partial ones). openSUSE MicroOS is refused (read-only root). The SD-card protections (journal, `/tmp` and swap in RAM) are applied only when the system runs from an SD card or eMMC; on an SSD or NVMe disk they are left out. Boards with a hardware watchdog get it switched on from the next reboot when it is off (a hung board restarts after 60 s; one systemd already runs is left as it is; not on x86-64 PCs; remove `/etc/systemd/system.conf.d/tapkvm-watchdog.conf` to turn it off). The installer stops early when systemd isn't running (a chroot, a container, WSL1).

It's safe to run again: it only adds what's missing and backs up changed files as `*.tapkvm-bak`.

**What this system provides (D136):** `tapkvm-server os runtime` prints whether systemd, NetworkManager, GNU tar and SELinux/AppArmor (with `restorecon`) are there, and names what is missing; the matching jobs (services and updates, Wi-Fi and the hotspot, backups) are refused with that sentence on systems without them.

**Factory reset (D135):** `sudo systemctl stop tapkvm-server && sudo tapkvm-server factory-reset --yes && sudo tapkvm-server init` deletes the database, the keys and the TPM/clock bindings (backups stay) and makes a new admin account.

**Removing TapKVM:** `sudo ./scripts/uninstall.sh` removes the programs, services and system settings TapKVM added and keeps the data (database, audit trail, settings); `--purge` deletes those too. Installed from a `.deb`/`.rpm`: `sudo apt remove tapkvm-server` / `sudo dnf remove tapkvm-server`. Take a backup first if the audit trail may be needed.

**Reboot** when asked (boot overlays, zram and tmpfs take effect then).

## 5. First sign-in

```bash
sudo cat /root/tapkvm-admin-credentials.txt     # url, username (random, six characters), random password, TLS fingerprint
```
1. Open `https://tapkvm.<your router's domain>` (the installer prints the exact name, e.g. `https://tapkvm.lan`; `sudo tapkvm-server name` prints it again), `https://tapkvm.local`, or `https://<ip>`. TapKVM takes the domain from what your router hands out; `.local` is the fallback when it hands out none (D70).
2. Accept the one-time browser warning (self-signed certificate). Check that the fingerprint matches.
3. Recommended right away (docs/SECURITY.md):
   1. **Settings → Security → Set up authenticator** (TOTP).
   2. **System → Linux users & SSH**: add your public key for your user, then turn password login off.
   3. **Settings → Network → Setup hotspot**: if you let the installer make a random password, read it with `sudo cat /etc/tapkvm/hotspot.psk` or set your own here. Re-running the installer (an update) keeps it.
   4. **Clients & users → Add a client** for each computer that will run the client.
   5. **System → Storage & backup → Backups**: make one, download it and keep it off the device.

**Audio (optional):**
- Connect the C790's I2S pins to the Pi's PCM pins: **BCK → GPIO18 (pin 12), LRCK/WFS → GPIO19 (pin 35), SD/DATA → GPIO20 (pin 38), GND → GND**.
- The gen-1 Zero W needs a soldered header (or soldered wires).
- No restart is needed; audio appears within ~5 s (D1).
- Check your board's silkscreen labels, since revisions differ.

## 6. No Wi-Fi yet? Use the setup hotspot

If the Pi has no saved Wi-Fi, or can't reach one for **2 minutes**:
1. It opens the hotspot **`TapKVM-Setup-XXXX`**, with the password you chose at install, the random one the installer showed (`sudo cat /etc/tapkvm/hotspot.psk`), or the one set later in Settings.
2. Join it from a phone. The setup page opens automatically, or browse to `http://10.42.0.1`.
3. Pick your network, enter its password, then press **Connect**. The hotspot closes while the Pi joins.
   - If joining fails (wrong password or out of range), the hotspot comes back within about a minute and shows the error.
4. While the hotspot is up and nobody is using it, the Pi retries the saved networks every 5 minutes.

## 7. Check that it works

From your PC (health over SSH plus a real 10-second viewer session; details in TESTING.md §4):

```bash
scripts/pi-smoke.sh <user>@tapkvm.local
```

Or on the Pi itself:

```bash
sudo /opt/tapkvm/src/scripts/device/check.sh # read-only hardware check: C790, encoder, power, clock

sudo tapkvm-server admin status          # running, input locked, video 1920x1080 @ 30
vcgencmd get_throttled                # must be throttled=0x0
journalctl -u tapkvm-server -e           # service log (kept in RAM)
```
- Dashboard → **HDMI input** should say *Signal locked*.
- **Live preview** shows the picture.
- If the input stays *No signal*, read the **Diagnosis** line (no signal / unsupported mode / probably HDCP) and see docs/OPERATIONS.md § Troubleshooting.
- No yellow **clock** banner: the clock is synchronised (setup enables `systemd-timesyncd`; it needs UDP port 123 to the internet or a local NTP server).
- Settings → Security → Security: set up the authenticator and **store the 10 recovery codes**.

## 8. Clients

Install the client on each computer that should show the box ([CLIENT.md](CLIENT.md#install)): Windows, macOS, or Linux with a desktop (Debian 12 or newer, also a Raspberry Pi 3B and up). Then, in its window:

1. Pick the box under *On this network*, or type its address under *Add by address*, and press **Add…**.
2. Compare the certificate's fingerprint with the one on the box's dashboard, then accept it.
3. Sign in with a user name and password, or tick *Use a 6-digit pairing code from the admin* and enter the code from **Clients & users → Add a client** (valid 10 minutes).

For a screen that only shows the box (a TV on a Pi 3B or newer with a desktop), turn on **Preferences → Full screen at login** ([CLIENT.md](CLIENT.md#full-screen-at-login-kiosk)). A Pi Zero W or Pi 1 can't run the client; 1.0.15 removed the TV box service for boards without a desktop.

## 9. Optional: a USB drive for backups and recordings

Scheduled backups and recordings are best kept off the system disk. Recordings on a system disk that is an SD card, eMMC or of unknown kind are allowed only after an admin accepts the wear risk; the answer is remembered per folder and can be reset under Settings → Security → *Accepted risks*. (On a Pi Zero set up as remote keyboard/mouse, §10, the USB port is taken: use a network share or skip this.) Plug in a USB stick: System → Storage & backup → *USB drives* lists it, and *Use* mounts it for TapKVM (D97); recordings and backups then pick that location plus a sub-folder. Or mount it by hand so the `tapkvm` user can write:
```bash
sudo mkdir -p /media/usb
# FAT/exFAT stick:
echo 'UUID=<uuid-from-blkid>  /media/usb  exfat  defaults,nofail,uid=tapkvm,gid=tapkvm,umask=007  0  0' | sudo tee -a /etc/fstab
sudo mount /media/usb
```
Then: System → Storage & backup → *Backups* → *Schedule* (e.g. `/media/usb/tapkvm-backups`, weekly, keep 8) and System → Storage & backup → *Recordings* (e.g. `/media/usb/recordings`). `nofail` lets the Pi boot without the stick; TapKVM reports a missing drive in the log and on the dashboard.

## 10. Optional: control the HDMI source with keyboard and mouse (Pi Zero)

On a Pi Zero / Zero W / Zero 2 W, anyone with the *remote control* permission (`kvm.control`, D49) can click and type on the **Live preview** and the HDMI source (for example a DVR's on-screen menu) receives it as if a USB keyboard and mouse were plugged in. Boards without a USB device-mode port use an external adapter instead (CH9329, a Pico or an Arduino bridge; D72, docs/HARDWARE.md). Decision D44.

**Wiring — choose one:**

*A. One cable (no power supply needed):* connect the Zero's micro-USB port labelled **USB** to a USB-A port on the DVR with a **micro-USB to USB-A data cable** (a plain phone cable; "charge-only" cables won't work), and leave **PWR IN** empty. The DVR's port powers the Pi and receives the keyboard/mouse. Then set *Settings → Remote control → Remote control (keyboard/mouse) → Power for the board → From this USB cable only* (asks the DVR for 500 mA). A Zero W with the C790 needs roughly 300–450 mA, which most DVR ports give; check that the dashboard shows no **undervoltage** (or run `scripts/pi-smoke.sh`). The Pi restarts whenever the DVR does; TapKVM is built for that (database saved and verified, clock corrected after boot).

*B. Separate power:* power the Zero from **PWR IN** as usual and connect the **USB** port to the DVR as above. Both micro-USB ports share the Pi's 5 V line, so the Pi's supply also feeds the DVR's port. If the Pi or the DVR behaves oddly (the Pi stays on with its own power off, or the DVR's USB port shuts down), use a "USB power blocker" / "data only" adapter, or tape over the 5 V pin.

**Plugged into a computer or a USB hub (for example a MacBook through a USB-C hub) with PWR IN also connected:** cut the 5 V line on the data cable. Otherwise the Pi's charger and the hub feed each other, and every dip on the hub (the computer sleeping, re-plugging) wobbles the Pi's 5 V. The Wi-Fi chip is the first thing to hang: the Pi keeps running but drops off the network, often without an undervoltage warning. Use a "USB power blocker" adapter, or put a small piece of Kapton or electrical tape over the **VBUS** pin of the cable's USB-A plug: hold the plug with the contacts facing you and the plastic tongue below, VBUS is the pin on the far left. Data keeps working; the Pi's USB mode doesn't need that line.

**Keyboard/mouse keeps disconnecting?** Keep *USB speed* at **Full speed** (default; USB 1.1 like a real keyboard, far more tolerant of cables than high speed), use a short cable without adapters or hubs, and check for undervoltage.

**Other boards:** the Pi 4 does this on its USB-C port (with a power/data splitter); other boards on their USB OTG port in peripheral mode. See [HARDWARE.md § Remote keyboard/mouse on any board](HARDWARE.md).

**Turn it on:** Settings → Remote control → **Remote control (keyboard/mouse)** → *Enable remote keyboard/mouse* → Save (needs elevation). The card shows **ready** once the DVR has detected the keyboard/mouse; "USB cable to the HDMI source not connected" means it hasn't (check the cable, and that it's in the **USB** port, not PWR IN).

**Use it:** Live preview → *Start preview* → **Take control**. Your mouse and keyboard on the picture now go to the DVR. Click **Release control** when done.
- **Drag** works like a real mouse: hold the button and move (for example to draw the DVR's unlock pattern). The whole path is sent, even if you move fast.
- **Phone or tablet:** tap = click, touch and move = drag (draw the pattern with your finger), hold still for about half a second = right-click (opens the DVR's menu). The page doesn't scroll while you're in control. Below the picture there's a box to **type text** into the DVR (for example a password; it uses US keyboard layout) and buttons for Enter, Esc, Backspace, Tab and the arrows.
- **Desktop app:** click **🖱 Take control** in the player's toolbar; mouse, drag, wheel and keyboard on the picture go to the DVR (the app's own shortcuts like F and M are off meanwhile). **Ctrl+Alt+R** or **Release control** gives it back.

One admin controls at a time; another admin sees who controls and can take over. Control ends by itself after 10 minutes without input, and keys are released when you switch tabs or windows.

**Mouse type:** *Absolute* is the default (D98): the pointer lands exactly where you click. *Relative* acts like an ordinary USB mouse, the same kind as the receiver of a wireless keyboard/mouse set, so it works on nearly every DVR. When you take control, the pointer is first pushed into the top-left corner and then moved from there. If clicks land short of or past where you click, adjust *pixels per mouse step* (e.g. 2 if the pointer moves only halfway). If it drifts, for example after someone used the DVR's own mouse, click **Re-home pointer**. *Absolute* puts the pointer exactly where you click with no drift, but only if the DVR supports that kind of pointer: try it, and switch back if the pointer doesn't move.

**Check on the Pi:**
```bash
ls -l /dev/hidg0 /dev/hidg1; cat /sys/class/udc/*/state
```
`configured` means the DVR has detected it; `not attached` means no cable or the DVR's USB port is off.
