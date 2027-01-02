# Set up a TapKVM box (Raspberry Pi)

**Supported boards:** Zero 2 W, Pi 2, Pi 3, Pi 4 and Pi 5. The first Pi Zero, Zero W and Pi 1 are not supported (D194). Hardware notes:
- We recommend the **C790** (TC358743) HDMI-to-CSI board.
- A USB (UVC) capture dongle also works (`video.backend = "uvc"`), but a slow board cannot transcode with it.

## 1. What you need

This guide is for a Raspberry Pi with the C790 board. For other boards (Pi 5, Rockchip, RISC-V, x86) and USB HDMI grabbers, see [HARDWARE.md](HARDWARE.md). The same `deploy-pi.sh` and installer work there, and they skip the steps for the Pi only.

| Item | Notes |
|---|---|
| Raspberry Pi + microSD (8 GB+) | A good-quality card. TapKVM writes to it as little as possible (D21/D31). |
| C790 HDMI-to-CSI board | Ribbon cables: 15-pin for Pi 3/4, 15→22-pin for Zero / Zero 2 / Pi 5 |
| Power supply | 5.1 V, 2.5 A for Pi 3. 5 V, 2.5 A for Zero 2 W. 5 V, 5 A for Pi 5. **Check with `vcgencmd get_throttled` → `0x0`.** Undervoltage causes dropped frames. If you measured the voltage and the sensor of the board is wrong, `avoid_warnings=2` in `config.txt` turns the warning off, in TapKVM too. |
| Optional: I2S audio wires | C790 audio header → Pi GPIO (see §5). Without them, viewers see "No audio". |

**Remote keyboard/mouse (Pi Zero):** on a Zero, the installer turns the micro-USB **USB** port into a keyboard and mouse for the HDMI source (§10). This is the data port, not PWR IN. The HDMI source is, for example, your DVR. The port then cannot take a USB stick or a USB Ethernet adapter. Thus, in that setup the Zero uses **Wi-Fi only**, and the options below do not apply. If you want to keep the port for a USB device, install with `--no-usb-gadget`.

**Ethernet on a Pi Zero 2 W** (it has no built-in Ethernet, but the Pi 3B+ has. You cannot use it together with the remote keyboard/mouse above):

| Option | Speed | Notes |
|---|---|---|
| **USB Ethernet adapter + micro-USB OTG adapter** (recommended) | 100 Mbit/s | Connect it to the **USB** port of the Zero (not PWR IN). Buy one with a **Realtek RTL8152/RTL8153** or **ASIX AX88772** chip. Raspberry Pi OS has the drivers, so no setup is necessary. Do not use cheap "SR9700/QF9700/RD9700" adapters (often sold without a label). |
| Waveshare **ETH/USB HUB HAT** for Zero | 100 Mbit/s | RJ45 + 3 USB ports, RTL8152B, spring pins under the Zero (no soldering). Same driver as above. If you connect HDMI audio wires (§5), check that the HAT leaves the GPIO header free. |
| ENC28J60 SPI module (`dtoverlay=enc28j60`) | 10 Mbit/s | Cheapest, but slow, and it uses much CPU on a Zero. Not recommended. |

**Ethernet directly to a DVR/NVR** (no router on the cable): give both ends fixed addresses on a small private subnet. Set **no gateway** on the Pi side. For example, Pi `192.168.250.1/30`, DVR `192.168.250.2/30`. Set the address of the DVR in its own menu first.

The Pi continues to use Wi-Fi for your home network. A cable without a gateway does not count as "online", so the Wi-Fi watchdog and setup hotspot continue to work. The Pi does not route between the two networks, so the DVR stays off your home network.
```bash
sudo nmcli con add type ethernet ifname eth0 con-name dvr-link ipv4.method manual ipv4.addresses 192.168.250.1/30 ipv4.never-default yes ipv6.method disabled
```

**Connect the C790:**
- Connect the ribbon to the camera (CSI) connector. On the Zero, the contacts face the board.
- On a **Pi 5**, write down the port that you used, `CAM0` or `CAM1`. The default of the `--pi5-port` installer option is `cam1`.

## 2. Flash the OS

1. With **Raspberry Pi Imager**, select **Raspberry Pi OS Lite**:
   - **64-bit** (recommended) for Zero 2 W and Pi 3/4/5.
   - **32-bit** for a Pi 2. It also works on Zero 2 W and Pi 3/4.
2. In the settings of Imager:
   - Set a hostname (e.g. `tapkvm`), username and password.
   - **Enable SSH**.
   - Optional: set up Wi-Fi. If you do not, the TapKVM setup hotspot does this later.
3. Start the Pi and connect with SSH: `ssh <user>@tapkvm.local`.
   - **Trixie (Raspberry Pi OS 13)** is supported, and it is the default image. cloud-init applies the Imager settings on the first boot. On a slow board, the first boot takes **5–10 minutes** (filesystem resize + cloud-init). The green LED flickers during this time. Wait before you decide that it failed.
   - If SSH never answers, the settings were probably not applied. Flash the card again. Make sure that you filled in the customisation step of Imager (hostname, user, Wi-Fi, SSH). `/var/log/cloud-init-output.log` on the card shows what ran.
   - Trixie already has compressed swap in memory (`rpi-swap`), but it also writes it to a file on the card. The installer turns the file off (`/etc/rpi/swap.conf.d/50-tapkvm.conf`). If you select another swap in `/etc/rpi`, your choice stays. Older images get the zram configuration of TapKVM.

## 3. Get TapKVM onto the Pi

**From a release:** install the server package for your device ([PLATFORMS.md](PLATFORMS.md)). On Raspberry Pi OS, use `sudo apt install ./tapkvm-server_<version>_<arch>.deb`. Then run `sudo /usr/share/tapkvm/setup-pi.sh`. This is the installer of §4, with the same options. You do not need the other steps of this section. After the installer and the reboot, continue with §5.

**From the source:** build the binaries on a PC ([BUILD.md](BUILD.md)):
```bash
scripts/build-all.sh armv7-unknown-linux-musleabihf      # Pi 2/3/4, Zero 2 W on 32-bit OS
scripts/build-all.sh aarch64-unknown-linux-musl          # Pi 3/4/5 on 64-bit OS
```
**Not sure that the board is ready?** Run `scripts/preflight.sh` on the board, from the copied project folder. It reports on the clock, the package sources and the tools that the installer needs. It also tells whether the Wi-Fi can be a setup hotspot. `sudo scripts/preflight.sh --fix` fixes what it can fix safely. The installer does the same as its first step. Thus, you need this only to find out why an install on an old image fails.

**Shells.** The installer makes zsh with Oh My Zsh the login shell for root and for the account of every person. Every install and update updates Oh My Zsh and its plugins to the newest versions (D88). `--no-zsh` does not change the shells. `scripts/preflight/shells.sh` shows what is installed.

**Does the distribution not supply a tool?** Add `--allow-brew` to the installer. On x86-64 and 64-bit ARM, it can then take that one tool from the newest Homebrew release. Homebrew uses its own no-login account, `linuxbrew`. The minimum versions are in `scripts/preflight/brew.lock`. This option is not available on 32-bit ARM systems. Later, `sudo scripts/preflight/brew.sh --update` updates the tools that came from Homebrew.

**Network not managed by NetworkManager** (systemd-networkd, ifupdown, connman): the installer does not change it. TapKVM then works over the network that you have, without the setup on the Wi-Fi page and without the hotspot.

**Fastest, from your PC:** the script builds, copies, and runs the installer over SSH. Set up key login one time with `ssh-copy-id <user>@tapkvm.local`.
```bash
scripts/deploy-pi.sh <user>@tapkvm.local -- --reboot   # first install: asks the hotspot password (hidden)
scripts/deploy-pi.sh <user>@tapkvm.local --check       # after the reboot: hardware check
scripts/deploy-pi.sh <user>@tapkvm.local -- --yes      # later updates: no questions, keeps the hotspot password
```
A password that you choose never shows on the screen or on a command line. If you press Enter at the prompt instead, the device makes a random password (there is no default password, D141). The summary of the installer shows it one time, and it stays in `/etc/tapkvm/hotspot.psk` (root only). To change it later, use Settings → Network → Setup hotspot.

You can also copy the files by hand. Copy the project folder to the Pi, or at least `scripts/`, `deploy/`, `distros/`, `docs/`, `README.md` and `dist/prod/bin/<platform>/` (`linux-aarch64` for a 64-bit Pi, see [PLATFORMS.md](PLATFORMS.md)):
```bash
rsync -a --exclude .git --exclude dist ./ <user>@tapkvm.local:tapkvm/
rsync -a --mkpath dist/prod/bin/linux-aarch64/ <user>@tapkvm.local:tapkvm/dist/prod/bin/linux-aarch64/   # your platform's folder
```

## 4. Run the installer (as root)

```bash
cd tapkvm
sudo ./scripts/setup-pi.sh                                     # hotspot password: a random one, shown at the end
sudo HOTSPOT_PASSWORD='choose-a-good-one' ./scripts/setup-pi.sh  # or choose it now
```

**What it does:** the installer shows each step while it runs (the script header also lists them):
1. It installs packages.
2. It configures the C790 overlays and memory.
3. It turns on SD-card protection.
4. It configures Wi-Fi and the setup hotspot.
5. It installs TapKVM and its systemd services.
6. It creates the database, TLS certificate and **admin account**.

**Options:**

| Option | Effect |
|---|---|
| `--binary PATH` | Use a specific `tapkvm-server` binary |
| `--yes` | Non-interactive |
| `--skip-packages` | Offline re-run (old name `--skip-apt`) |
| `--pi5-port cam0` | C790 on the CAM0 port of the Pi 5 |
| `--reboot` | Reboot at the end without a question |
| `--no-usb-gadget` / `--usb-gadget` | Pi Zero: keep the USB data port a host port / undo that |
| `--serial-adapter` / `--no-serial-adapter` | Give the serial pins to a keyboard and mouse adapter ([HARDWARE.md](HARDWARE.md)) / forget that choice. The serial console of a Raspberry Pi goes off, and Bluetooth too, except on a Pi 5 or 500 (D195, D253). `--no-serial-adapter` does not change the boot files: the installer tells you which lines to delete |
| `--no-wifi` / `--wifi` | Keep Wi-Fi off, for example on a box with a network cable / turn it on again (D200) |
| `--wifi-hotspot-only` | Keep Wi-Fi off, but let the setup hotspot turn it on if the box has no network for 2 minutes (D220) |
| `--no-zsh` | Do not change the login shells |
| `--no-security-tools` | Do not install fail2ban, needrestart, apt-listbugs and libpam-tmpdir. By default, the installer installs the tools that this system supports one time, in the background. The same option leaves out the kernel protections and the block of unused network protocols (D271). You then manage them on the admin page (D121) |
| `--allow-brew` | Can take a tool from the newest Homebrew release if the package manager cannot supply it (x86-64 and 64-bit ARM, D86) |
| `--force-os` | Install on an operating system marked "not supported" in `distros/` (at your own risk, see distros/README.md) |
| `--reset` | Delete the data and settings of TapKVM, then install as new. It asks you to type `RESET` (docs/OPERATIONS.md § Reset a device) |

The installer keeps `--no-usb-gadget`, `--serial-adapter`, `--no-wifi`, `--wifi-hotspot-only`, `--pi5-port` and `--no-zsh` in `/etc/tapkvm/install.env`. It also keeps your answer about the change to NetworkManager there. Every later run and update uses them again (D134). To get the question again, delete its line there.

**Environment:**
- `HOTSPOT_PASSWORD`: the setup hotspot password, 8–63 bytes. Plain letters count 1 byte, accented letters 2.
- `WIFI_COUNTRY`: two letters, e.g. `PK`. Some boards keep Wi-Fi blocked without it.

**Other boards and PCs:** the same installer (also available as `scripts/setup.sh`) runs on these systems:
- Debian, Ubuntu, Armbian (apt), Fedora, Rocky Linux, AlmaLinux, RHEL, CentOS Stream (dnf, or yum on older ones) and Arch (pacman).
- On armv7l, aarch64, riscv64 and x86_64.

It installs GStreamer and the other tools with the package names of the distribution. It also installs board extras where the OS supplies them: Rockchip MPP (Radxa, Orange Pi 5), NXP i.MX VPU plugins, VA-API drivers on x86.

If the distribution does not have a package, the installer skips it with a note. The install stops only if the essentials (`gst-launch-1.0`, `v4l2-ctl`, `nmcli`, `iw`, `wpa_supplicant`, `dnsmasq`) are missing. On other boards, the installer skips the Raspberry Pi steps (config.txt overlays, GPU memory). It also unblocks Wi-Fi at every boot and turns on SSH.

`scripts/test-distros.sh` checks the package step, the unit tests and the packages in a clean container of every supported distribution. The list is in `scripts/lib/distro-images.txt` (see also docs/TESTING.md).

**On other systems (D134):**
- Fedora and Enterprise Linux run firewalld (Ubuntu can run ufw). The installer opens the port of the admin page there, so you can reach it.
- Arch gets a full upgrade with the packages, because Arch does not support partial upgrades.
- The installer refuses openSUSE (not supported from 1.0.15, D145).
- The installer applies the SD-card protections (journal, `/tmp` and swap in RAM) only when the system runs from an SD card or eMMC. On an SSD or NVMe disk, it does not apply them.
- On boards with a hardware watchdog that is off, the installer turns it on from the next reboot. A board that hangs then restarts after 60 s. If systemd already runs a watchdog, the installer does not change it. This does not apply to x86-64 PCs. To turn it off, remove `/etc/systemd/system.conf.d/tapkvm-watchdog.conf`.
- The installer stops early when systemd is not running (a chroot, a container, WSL1).

You can safely run the installer again. It adds only what is missing, and it backs up changed files as `*.tapkvm-bak`.

**What this system supplies (D136):** `tapkvm-server os runtime` shows whether systemd, NetworkManager, GNU tar and SELinux/AppArmor (with `restorecon`) are there. It names what is missing. On systems without these parts, TapKVM refuses the related jobs (services and updates, Wi-Fi and the hotspot, backups) with that sentence.

**Factory reset (D135):** `sudo systemctl stop tapkvm-server && sudo tapkvm-server factory-reset --yes && sudo tapkvm-server init && sudo systemctl start tapkvm-server` deletes the database, the keys, the TLS certificate and the TPM/clock bindings (backups stay). It also stops the tunnel for remote access and deletes its token. It then makes a new admin account. The certificate is new, so each app and browser shows a warning once. `init` gives the files in the data folder to the account of the server. If the server cannot read its TLS key, stop it, run `sudo tapkvm-server init` and start it again.

**Remove TapKVM:** `sudo ./scripts/uninstall.sh` removes the programs, the services and most of the system settings that TapKVM added. `--purge` deletes the data too, with the token of the tunnel for remote access. If you can need the audit trail later, make a backup first.

Without `--purge`, the script keeps the data (database, audit trail, settings, the token of the tunnel). After a new install, remote access is on again if it was on before. It also keeps the boot settings, login shells, installed packages, NetworkManager connections and open firewall ports. It lists them at the end.

If you installed from a `.deb`/`.rpm`: `sudo apt remove tapkvm-server` / `sudo dnf remove tapkvm-server`. This keeps the data. `sudo apt purge tapkvm-server` also deletes the token of the tunnel, but keeps the other data. After `dnf remove`, use the command that it shows to delete the token.

**Reboot** when the installer asks. The boot overlays, zram and tmpfs start to work after the reboot.

## 5. First sign-in

```bash
sudo cat /root/tapkvm-admin-credentials.txt     # url, username (random, six characters), random password, TLS fingerprint
```
1. Open `https://tapkvm.<your router's domain>`, `https://tapkvm.local`, or `https://<ip>`. The installer shows the exact name, e.g. `https://tapkvm.lan`.
   - `sudo tapkvm-server name` shows the name again.
   - TapKVM takes the domain from your router. If the router gives no domain, TapKVM uses `.local` (D70).
2. Accept the one-time browser warning (self-signed certificate). Make sure that the fingerprint is the same.
3. Do these steps immediately (recommended, see docs/SECURITY.md):
   1. **Settings → Security → Set up authenticator** (TOTP).
   2. **System → Linux users & SSH**: add your public key for your user, then turn off password login.
   3. **Settings → Network → Setup hotspot**: if the installer made a random password, set your own here. To read the random password, use `sudo cat /etc/tapkvm/hotspot.psk`. When you run the installer again (an update), it keeps the password.
   4. **Clients & users → Add a client** for each computer that will run the client.
   5. **System → Storage & backup → Backups**: make a backup, download it and keep it off the device.

**Audio (optional):**
- [WIRING.md](WIRING.md) shows each pin in large drawings, together with the wires of a Raspberry Pi Pico.
- Connect the I2S pins of the C790 to the PCM pins of the Pi:
  - **BCK → GPIO18 (pin 12)**
  - **LRCK/WFS → GPIO19 (pin 35)**
  - **SD/DATA → GPIO20 (pin 38)**
  - **GND → GND**.
- A Zero 2 W without a header needs a soldered header (or soldered wires).
- No restart is necessary. Audio starts within about one minute (D1).
- Check the silkscreen labels of your board, because revisions are different.

## 6. No Wi-Fi yet? Use the setup hotspot

The Pi starts the setup hotspot if it has no saved Wi-Fi, or if it cannot reach one for **2 minutes**:
1. The Pi opens the hotspot **`TapKVM-Setup-XXXX`**. Its password is one of these:
   - the password that you chose at install
   - the random password that the installer showed (`sudo cat /etc/tapkvm/hotspot.psk`)
   - the password set later in Settings.
2. Connect a phone to the hotspot. The setup page opens automatically. If it does not, open `http://tapkvm.setup` in its browser. No address is necessary.
3. Select your network, enter its password, then push **Connect**. The hotspot closes while the Pi connects.
   - If the connection fails (wrong password or out of range), the hotspot comes back within about a minute and shows the error.
4. While the hotspot is on and nobody uses it, the Pi tries the saved networks again every 5 minutes.

## 7. Check that it works

From your PC (health over SSH plus a real 10-second viewer session, details in TESTING.md §4):

```bash
scripts/pi-smoke.sh <user>@tapkvm.local
```

Or on the Pi itself. `deploy-pi.sh` puts its copy in `/opt/tapkvm/src`. If sudo asks for a password, or if you copied the project by hand, use `~/tapkvm` in the command. If you installed a package, use `/usr/share/tapkvm`:

```bash
sudo /opt/tapkvm/src/scripts/device/check.sh # read-only hardware check: C790, encoder, power, clock

sudo tapkvm-server admin status          # running, input locked, video 1920x1080 @ 30
vcgencmd get_throttled                # must be throttled=0x0
journalctl -u tapkvm-server -e           # service log (kept in RAM)
```
- Dashboard → **HDMI input** must show *Signal locked*.
- **Live preview** shows the picture.
- If the input stays *No signal*, read the **Diagnosis** line (no signal / unsupported mode / probably HDCP). Then see docs/OPERATIONS.md § Fault isolation.
- No yellow **clock** banner: the clock is synchronised. Setup turns on `systemd-timesyncd`. It needs UDP port 123 to the internet or to a local NTP server.
- Settings → Security → Security: set up the authenticator and **keep the 10 recovery codes**.

## 8. Clients

Install the client on each computer that must show the box ([CLIENT.md](CLIENT.md#install)). It runs on Windows, macOS, or Linux with a desktop (Debian 12 or newer, also a Raspberry Pi 3B and up). Older systems use `tapkvm-client-compat`. For a phone or a tablet, see [ANDROID.md](ANDROID.md) or [IOS.md](IOS.md). Then, in its window:

1. Select the box under *On this network*, or type its address under *Add by address*. Then push **Add…**.
2. Compare the fingerprint of the certificate with the one on the dashboard of the box, then accept it.
3. Sign in with a user name and password. Or tick *Use a 6-digit pairing code from the admin page*. Then enter the code from **Clients & users → Add a client** (valid 10 minutes).

A screen that only shows the box can be a TV on a Pi 3B or newer with a desktop. For such a screen, turn on **Preferences → Full screen at login** ([CLIENT.md](CLIENT.md#full-screen-at-login-kiosk)).

## 9. Optional: a USB drive for backups and recordings

Keep scheduled backups and recordings off the system disk if possible. The system disk can be an SD card, eMMC or of an unknown kind. On such a disk, recordings are allowed only after an admin accepts the wear risk. TapKVM keeps the answer for each folder. You can reset it under Settings → Security → *Accepted risks*.

On a Pi Zero set up as remote keyboard/mouse (§10), the USB port is in use. Use a network share there, or skip this step.

Connect a USB stick. System → Storage & backup → *USB drives* shows it, and *Use* mounts it for TapKVM (D97). Recordings and backups then use that location plus a sub-folder. You can also mount it by hand, so that the `tapkvm` user can write to it:
```bash
sudo mkdir -p /media/usb
# FAT/exFAT stick:
echo 'UUID=<uuid-from-blkid>  /media/usb  exfat  defaults,nofail,uid=tapkvm,gid=tapkvm,umask=007  0  0' | sudo tee -a /etc/fstab
sudo mount /media/usb
```
Then set System → Storage & backup → *Backups* → *Schedule* (e.g. `/media/usb/tapkvm-backups`, weekly, keep 8). Also set System → Storage & backup → *Recordings* (e.g. `/media/usb/recordings`). With `nofail`, the Pi can start without the stick. TapKVM reports a missing drive in the log and on the dashboard.

## 10. Optional: control the HDMI source with keyboard and mouse (Pi Zero)

On a Zero 2 W, a person with the *remote control* permission (`kvm.control`, D49) can click and type on the **Live preview**. The HDMI source (for example the on-screen menu of a DVR) gets the input as if a USB keyboard and mouse were connected. Boards without a USB device-mode port use an external adapter instead: a Raspberry Pi Pico or Pico 2, an Arduino Micro or a CH9329 (D72). [WIRING.md](WIRING.md) shows its wires on a Raspberry Pi 3 or 4. Decision D44.

**Connection: choose one:**

*A. One cable (no power supply necessary):*
- Connect the micro-USB port of the Zero with the label **USB** to a USB-A port on the DVR. Use a **micro-USB to USB-A data cable** (a plain phone cable). "Charge-only" cables do not work.
- Leave **PWR IN** empty. The port of the DVR supplies power to the Pi and gets the keyboard/mouse input.
- Then set *Settings → Remote control → Remote control (keyboard/mouse) → Power for the board → From this USB cable only*. This asks the DVR for 500 mA.
- A Zero 2 W with the C790 can need more than the 500 mA of a USB 2.0 port. Make sure that the dashboard shows no **undervoltage** (or run `scripts/pi-smoke.sh`). If it does, use option B.
- The Pi restarts each time the DVR restarts. TapKVM is designed for this (it saves and verifies the database, and it corrects the clock after boot).

*B. Separate power:* supply power to the Zero through **PWR IN** as usual, and connect the **USB** port to the DVR as above. Both micro-USB ports share the 5 V line of the Pi, so the power supply of the Pi also supplies the DVR port. The Pi can stay on with its own power off, or the USB port of the DVR can shut down. If such problems occur, use a "USB power blocker" / "data only" adapter, or put tape over the 5 V pin.

**Connected to a computer or a USB hub, with PWR IN also connected:** an example is a MacBook through a USB-C hub. In this case, cut the 5 V line on the data cable.
- If you do not, the charger of the Pi and the hub supply power to each other. Each voltage drop on the hub (the computer sleeps, a device is connected again) changes the 5 V of the Pi.
- The Wi-Fi chip hangs first. The Pi continues to run, but it goes off the network, often without an undervoltage warning.
- Use a "USB power blocker" adapter. Or put a small piece of Kapton or electrical tape over the **VBUS** pin of the USB-A plug of the cable. Hold the plug with the contacts toward you and the plastic tongue below. VBUS is the pin on the far left.
- Data continues to work. The USB mode of the Pi does not need that line.

**Does the keyboard/mouse disconnect frequently?** Keep *USB speed* at **Full speed** (the default). This is USB 1.1, as on a real keyboard, and it accepts bad cables much better than high speed. Use a short cable without adapters or hubs, and check for undervoltage.

**Other boards:** the Pi 4 does this on its USB-C port (with a power/data splitter). Other boards do it on their USB OTG port in peripheral mode. See [HARDWARE.md § Remote keyboard/mouse on any board](HARDWARE.md).

**Turn it on:** Settings → Remote control → **Remote control (keyboard/mouse)** → *Enable remote keyboard/mouse* → Save (needs elevation). When the DVR detects the keyboard/mouse, the card shows **ready**. "USB not connected to the source" means that the DVR did not detect it. Check the cable, and check that it is in the **USB** port, not PWR IN.

**Use it:** Live preview → *Start preview* → **Take control**. Your mouse and keyboard on the picture now go to the DVR. When you are done, click **Release control**.
- **Drag** works as on a real mouse: hold the button and move (for example, to draw the unlock pattern of the DVR). TapKVM sends the full path, also when you move fast.
- **Phone or tablet:**
  - Tap = click. Touch and move = drag (draw the pattern with your finger). Hold still for about half a second = right-click (opens the menu of the DVR).
  - The page does not scroll while you are in control.
  - Below the picture, there is a field to **type text** into the DVR (for example, a password). It uses the layout that you set in *Keyboard layout of the source* (US by default). There are also buttons for Enter, Esc, Backspace, Tab and the arrows.
- **Desktop app:** click **🖱 Take control** in the toolbar of the player. Mouse, drag, wheel and keyboard on the picture go to the DVR. During this time, the shortcuts of the app (such as F and M) are off. **Ctrl+Alt+R** or **Release control** gives back control.

One person controls at a time. Another person with the permission sees who controls, and can take control. Control stops automatically after 10 minutes without input. TapKVM releases the keys when you change tabs or windows.

**Mouse type:** *Relative* is the default (D240), because almost every source takes it. With *Absolute*, the pointer goes to the exact point where you click, with no drift. It is the best type for a computer. A DVR must support that kind of pointer. If the pointer does not move, select *Relative*.

*Relative* acts as an ordinary USB mouse, the same kind as the receiver of a wireless keyboard/mouse set. Thus it works on almost every DVR. When you take control, TapKVM first pushes the pointer into the top-left corner and then moves it from there. If clicks go short of or past the point where you click, adjust *pixels per mouse step*. For example, set 2 if the pointer moves only halfway. If the pointer drifts, for example after someone used the own mouse of the DVR, click **Re-home pointer**.

**Check on the Pi:**
```bash
ls -l /dev/hidg0 /dev/hidg1; cat /sys/class/udc/*/state
```
`configured` means that the DVR detected it. `not attached` means that there is no cable, or that the USB port of the DVR is off.
