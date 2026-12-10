# Setting up an TapKVM box (Raspberry Pi)

**Supported boards:** Pi Zero W (gen 1), Zero 2 W, Pi 3, Pi 4 and Pi 5. Hardware notes:
- The **C790** (TC358743) HDMI-to-CSI board is recommended.
- A USB (UVC) capture dongle also works (`video.backend = "uvc"`), but the Zero W can't transcode with it.

## 1. What you need

| Item | Notes |
|---|---|
| Raspberry Pi + microSD (8 GB+) | A good-quality card. Writes are minimised (D21/D31). |
| C790 HDMI-to-CSI board | Ribbon cables: 15-pin for Pi 3/4, 15→22-pin for Zero / Zero 2 / Pi 5 |
| Power supply | 5.1 V, 2.5 A for Pi 3; 5 V, 2 A for Zero W; 5 V, 5 A for Pi 5. **Check with `vcgencmd get_throttled` → `0x0`.** Undervoltage causes dropped frames. |
| Optional: I2S audio wires | C790 audio header → Pi GPIO (see §5). Without them, viewers see "No audio". |

**Ethernet on a Pi Zero W** (it has none built in; the Pi 3B+ does):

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
**Easiest, from your PC** (builds, copies, runs the installer over SSH; set up key login once with `ssh-copy-id <user>@tapkvm.local`):
```bash
HOTSPOT_PASSWORD='choose-a-good-one' scripts/deploy-pi.sh <user>@tapkvm.local -- --reboot
scripts/deploy-pi.sh <user>@tapkvm.local --check     # after the reboot: hardware check
```
Or by hand: copy the project folder, or at least `scripts/`, `deploy/`, `docs/`, `README.md` and `dist/<target>/`, to the Pi:
```bash
rsync -a --exclude target --exclude .rust ./ <user>@tapkvm.local:tapkvm/
```

## 4. Run the installer (as root)

```bash
cd tapkvm
sudo HOTSPOT_PASSWORD='choose-a-good-one' ./scripts/setup-pi.sh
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
| `--skip-apt` | Offline re-run |
| `--pi5-port cam0` | C790 on the Pi 5's CAM0 port |
| `--reboot` | Reboot at the end without asking |

It's safe to run again: it only adds what's missing and backs up changed files as `*.tapkvm-bak`.

**Reboot** when asked (boot overlays, zram and tmpfs take effect then).

## 5. First sign-in

```bash
sudo cat /root/tapkvm-admin-credentials.txt     # url, username=admin, random password, TLS fingerprint
```
1. Open `https://tapkvm.local` (or `https://<ip>`).
2. Accept the one-time browser warning (self-signed certificate). Check that the fingerprint matches.
3. Recommended right away (docs/SECURITY.md):
   1. **Settings → Security → Set up authenticator** (TOTP).
   2. **System → SSH keys**: add your public key for your user, then turn password login off.
   3. **Settings → Setup hotspot**: change the password if you didn't set `HOTSPOT_PASSWORD`.
   4. **Clients & users → Add client** for each viewer device.
   5. **System → Backup**: download one and keep it off the device.

**Audio (optional):**
- Connect the C790's I2S pins to the Pi's PCM pins: **BCK → GPIO18 (pin 12), LRCK/WFS → GPIO19 (pin 35), SD/DATA → GPIO20 (pin 38), GND → GND**.
- The gen-1 Zero W needs a soldered header (or soldered wires).
- No restart is needed; audio appears within ~5 s (D1).
- Check your board's silkscreen labels, since revisions differ.

## 6. No Wi-Fi yet? Use the setup hotspot

If the Pi has no saved Wi-Fi, or can't reach one for **2 minutes**:
1. It opens the hotspot **`TapKVM-Setup-XXXX`**, with the password from `HOTSPOT_PASSWORD` (default `pi-jaCk3r`).
2. Join it from a phone. The setup page opens automatically, or browse to `http://10.42.0.1`.
3. Pick your network, enter its password, then press **Connect**. The hotspot closes while the Pi joins.
   - If joining fails (wrong password or out of range), the hotspot comes back within about a minute and shows the error.
4. While the hotspot is up and nobody is using it, the Pi retries the saved networks every 5 minutes.

## 7. Check that it works

```bash
sudo ~/tapkvm/scripts/pi-check.sh          # read-only hardware check: C790, encoder, power, clock

sudo tapkvm-server admin status          # running, input locked, video 1920x1080 @ 30
vcgencmd get_throttled                # must be throttled=0x0
journalctl -u tapkvm-server -e           # service log (kept in RAM)
```
- Dashboard → **HDMI input** should say *Signal locked*.
- **Live preview** shows the picture.
- If the input stays *No signal*, read the **Diagnosis** line (no signal / unsupported mode / probably HDCP) and see docs/OPERATIONS.md § Troubleshooting.
- No yellow **clock** banner: the clock is synchronised (setup enables `systemd-timesyncd`; it needs UDP port 123 to the internet or a local NTP server).
- Settings → Security: set up the authenticator and **store the 10 recovery codes**.

## 8. Viewers

Install `tapkvm-client` on each viewer (docs/CLIENT.md), then:
```bash
tapkvm-client add tapkvm.local --pair 123456        # code from "Add client"
tapkvm-client                                    # desktop window
```
A spare Pi can drive a TV with no desktop: `tapkvm-client play --backend gst --video-sink kmssink`.

## 9. Optional: a USB drive for backups and recordings

Scheduled backups and recordings should not go to the SD card (recordings are refused there). Plug in a USB stick and mount it so the `tapkvm` user can write:
```bash
sudo mkdir -p /media/usb
# FAT/exFAT stick:
echo 'UUID=<uuid-from-blkid>  /media/usb  exfat  defaults,nofail,uid=tapkvm,gid=tapkvm,umask=007  0  0' | sudo tee -a /etc/fstab
sudo mount /media/usb
```
Then: System → Backup → *Scheduled backups* (e.g. `/media/usb/tapkvm-backups`, weekly, keep 8) and System → *Recordings* (e.g. `/media/usb/recordings`). `nofail` lets the Pi boot without the stick; TapKVM reports a missing drive in the log and on the dashboard.
