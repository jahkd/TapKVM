#!/usr/bin/env bash
# =============================================================================
# TapKVM — installer for Raspberry Pi and other boards  docs/SETUP.md (read first)
# =============================================================================
# Turns a fresh Linux install into an TapKVM HDMI streaming box: Raspberry Pi OS
# Lite (Bookworm or newer), and on other boards and PCs (Radxa, Orange Pi,
# Rockchip, Jetson, i.MX, RISC-V, x86-64) Debian, Ubuntu, Armbian, DietPi,
# Fedora or Arch. Architectures: armv6l, armv7l, aarch64, riscv64, x86_64.
# Must run as root. Safe to run again (idempotent): it only adds what is
# missing and backs up every system file it changes. `scripts/setup.sh` is the
# same script under a board-neutral name.
#
#   sudo ./scripts/setup-pi.sh                     # uses dist/<target>/tapkvm-server
#   sudo ./scripts/setup-pi.sh --binary ./tapkvm-server
#   sudo HOTSPOT_PASSWORD='my-secret' ./scripts/setup-pi.sh --yes
#
# What it does (each step is printed as it runs):
#   1. checks: root, Raspberry Pi model, CPU architecture, OS
#   2. installs packages: GStreamer, v4l-utils, NetworkManager, iw, avahi,
#      openssh-server, zram, curl …
#   3. boot config: TC358743 HDMI-to-CSI overlay + I2S audio overlay, GPU/CMA memory
#   4. SD-card protection: journald in RAM, tmpfs /tmp, noatime, zram instead of
#      SD swap, fewer clock writes (DECISIONS.md D21)
#   5. Wi-Fi: power saving off, captive-portal DNS for the setup hotspot
#   6. user `tapkvm`, /etc/tapkvm, /var/lib/tapkvm, binary, config, systemd units
#   7. `tapkvm-server init`: database, TLS certificate, admin account
#      → random admin password in /root/tapkvm-admin-credentials.txt (mode 0600)
#   8. enables the services; optional read-only root; asks before rebooting
#
# Options:
#   --binary PATH     tapkvm-server binary to install (default: dist/<target>/tapkvm-server)
#   --yes             non-interactive: accept defaults (no read-only root, no reboot)
#   --skip-packages   don't install packages (offline re-runs; old name --skip-apt)
#   --pi5-port PORT   Pi 5 camera connector for the C790: cam0 or cam1 (default cam1)
#   --reboot          reboot at the end without asking
#   --no-usb-gadget   Pi Zero: keep the USB data port as a normal host port
#                     (default on a Zero: it becomes the remote keyboard/mouse
#                     for the HDMI source, D44 — then it can't take USB devices)
# Environment:
#   HOTSPOT_PASSWORD  WPA2 password of the setup hotspot (8–63 chars). Not set: the
#                     default below on a first install, unchanged on a re-run
#   WIFI_COUNTRY      two-letter country code for Wi-Fi (e.g. PK, DE, US). Without
#                     one, some boards keep Wi-Fi blocked. Not set: kept as it is
#   HOTSPOT_PASSWORD_FILE  read the password from this file instead (it is deleted
#                     afterwards; scripts/deploy-pi.sh uses this, so the password
#                     never appears on a command line or in the output)
# =============================================================================
set -euo pipefail

# Setup hotspot password (DECISIONS.md D11). Change it here, via the environment,
# or later in the web GUI (Settings → Setup hotspot).
HOTSPOT_DEFAULT="pi-jaCk3r"
HOTSPOT_PASSWORD="${HOTSPOT_PASSWORD:-}"
if [ -n "${HOTSPOT_PASSWORD_FILE:-}" ]; then
  [ -r "$HOTSPOT_PASSWORD_FILE" ] || { echo "HOTSPOT_PASSWORD_FILE $HOTSPOT_PASSWORD_FILE is not readable" >&2; exit 1; }
  IFS= read -r HOTSPOT_PASSWORD < "$HOTSPOT_PASSWORD_FILE" || true
  rm -f "$HOTSPOT_PASSWORD_FILE"
fi

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BINARY=""
ASSUME_YES=0
SKIP_APT=0
PI5_PORT="cam1"
DO_REBOOT=""
NEED_REBOOT=0
USB_GADGET=1

while [ $# -gt 0 ]; do
  case "$1" in
    --binary) BINARY="$2"; shift 2 ;;
    --yes|-y) ASSUME_YES=1; shift ;;
    --skip-apt|--skip-packages) SKIP_APT=1; shift ;;
    --pi5-port) PI5_PORT="$2"; shift 2 ;;
    --reboot) DO_REBOOT=yes; shift ;;
    --no-usb-gadget) USB_GADGET=0; shift ;;
    -h|--help) sed -n '2,40p' "$0"; exit 0 ;;
    *) echo "unknown option: $1 (see --help)" >&2; exit 2 ;;
  esac
done

say()  { printf '\n\033[1;36m==> %s\033[0m\n' "$*"; }
info() { printf '    %s\n' "$*"; }
warn() { printf '    \033[33mwarning:\033[0m %s\n' "$*"; }
die()  { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
# Compressed swap in RAM already set up by the OS (rpi-swap, Armbian, our own)?
have_zram_swap() {
  dpkg -s rpi-swap >/dev/null 2>&1 || swapon --show=NAME --noheadings 2>/dev/null | grep -q zram \
    || [ -e /etc/default/armbian-zram-config ]
}
ask()  { # ask "question" default(y/n) -> 0 for yes
  local d=$2 a
  if [ "$ASSUME_YES" = 1 ]; then [ "$d" = y ]; return; fi
  read -r -p "    $1 [$( [ "$d" = y ] && echo Y/n || echo y/N )] " a || true
  a=${a:-$d}; [[ "$a" =~ ^[Yy] ]]
}
backup() { # backup a file once per run before modifying it
  [ -f "$1" ] && [ ! -f "$1.tapkvm-bak" ] && cp -a "$1" "$1.tapkvm-bak" && info "backup: $1.tapkvm-bak"
  return 0
}
ensure_line() { # ensure_line file "exact line"
  grep -qxF "$2" "$1" 2>/dev/null || { backup "$1"; echo "$2" >> "$1"; info "$1: added '$2'"; NEED_REBOOT=1; }
}
install_file() { # install_file src dest mode
  if ! cmp -s "$1" "$2" 2>/dev/null; then
    [ -f "$2" ] && backup "$2"
    install -D -m "$3" "$1" "$2"; info "installed $2"
    return 0
  fi
  return 1
}

# ----------------------------------------------------------------- 1. checks
say "1/8 Checking the system"
[ "$(id -u)" -eq 0 ] || die "run as root: sudo $0"
MODEL=$(tr -d '\0' < /proc/device-tree/model 2>/dev/null || echo "unknown")
ARCH=$(uname -m)
info "model: $MODEL"
info "arch:  $ARCH, OS: $(. /etc/os-release; echo "$PRETTY_NAME")"
case "$ARCH" in
  armv6l)  TARGET=arm-unknown-linux-musleabihf ;;
  armv7l)  TARGET=armv7-unknown-linux-musleabihf ;;
  aarch64) TARGET=aarch64-unknown-linux-musl ;;
  riscv64) TARGET=riscv64gc-unknown-linux-musl ;;
  x86_64)  TARGET=x86_64-unknown-linux-musl ;;
  *) die "unsupported architecture $ARCH" ;;
esac
# Raspberry Pi specifics (config.txt overlays, GPU memory, USB gadget) are
# skipped on other boards (Radxa, Orange Pi, RISC-V, x86…): there TapKVM uses a USB
# HDMI grabber or the board's own HDMI input, found at start (docs/HARDWARE.md).
IS_PI=0; [[ "$MODEL" == *"Raspberry Pi"* ]] && IS_PI=1
IS_PI5=0; [[ "$MODEL" == *"Pi 5"* ]] && IS_PI5=1
[ "$IS_PI" = 1 ] || warn "not a Raspberry Pi ($MODEL): Pi-only steps are skipped; capture uses a USB HDMI grabber or the board's HDMI input"
[ -n "$BINARY" ] || BINARY="$REPO/dist/$TARGET/tapkvm-server"
[ -x "$BINARY" ] || die "tapkvm-server binary not found at $BINARY (build with scripts/build-all.sh or pass --binary)"
"$BINARY" --version >/dev/null 2>&1 || die "$BINARY does not run on this CPU ($ARCH) — wrong build target?"
info "binary: $BINARY ($("$BINARY" --version))"
[ -z "$HOTSPOT_PASSWORD" ] || [[ ${#HOTSPOT_PASSWORD} -ge 8 && ${#HOTSPOT_PASSWORD} -le 63 ]] || die "HOTSPOT_PASSWORD must be 8–63 characters"

# --------------------------------------------------------------- 2. packages
say "2/8 Installing packages"
if [ "$SKIP_APT" = 1 ]; then
  info "skipped (--skip-apt)"
else
  # One list of what TapKVM needs, in each distribution's names. Packages a
  # distribution doesn't have are skipped with a note (never a failed install).
  #   base:  GStreamer + plugins (capture, hardware and software H.264, audio),
  #          v4l-utils, ALSA, NetworkManager, iw, rfkill, avahi (tapkvm.local), SSH,
  #          curl/jq/tar/gzip, ping + modprobe (Wi-Fi self-repair, D61)
  #   x264:  software encoder: boards without a hardware one (Pi 5, most RISC-V)
  #          and the automatic fallback (input.rs, SW_FALLBACK_AFTER)
  #   shares: NFS/SMB mount helpers (D55)   lynis: Security checks page (D52)
  #   gpu:   VA-API drivers + vainfo on x86 (D48); NVIDIA's driver is installed
  #          the distribution's way, TapKVM finds NVENC itself
  if command -v apt-get >/dev/null; then PM=apt
  elif command -v dnf >/dev/null; then PM=dnf
  elif command -v pacman >/dev/null; then PM=pacman
  else die "no supported package manager (apt, dnf or pacman): install the packages in docs/SETUP.md by hand and re-run with --skip-packages"; fi
  info "package manager: $PM"
  case "$PM" in
    apt) PKGS=(gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad
               gstreamer1.0-plugins-ugly gstreamer1.0-alsa v4l-utils alsa-utils network-manager iw rfkill
               avahi-daemon openssh-server curl jq tar gzip iputils-ping kmod nfs-common cifs-utils lynis)
         [ "$ARCH" = x86_64 ] && PKGS+=(mesa-va-drivers intel-media-va-driver vainfo)
         # Rockchip boards (RK3566/3568/3588: Radxa, Orange Pi 5…): the MPP
         # hardware encoder for GStreamer, where the OS image provides it.
         grep -qi rockchip /proc/device-tree/compatible 2>/dev/null && PKGS+=(gstreamer1.0-rockchip1 librockchip-mpp1)
         # NXP i.MX 8: the VPU plugins, where provided.
         grep -qi 'fsl,imx8' /proc/device-tree/compatible 2>/dev/null && PKGS+=(imx-gst1.0-plugin)
         have_zram_swap || PKGS+=(systemd-zram-generator) ;;
    dnf) PKGS=(gstreamer1 gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugins-bad-free
               gstreamer1-plugins-ugly-free gstreamer1-plugin-openh264 v4l-utils alsa-utils NetworkManager iw
               util-linux avahi openssh-server curl jq tar gzip iputils kmod nfs-utils cifs-utils lynis)
         [ "$ARCH" = x86_64 ] && PKGS+=(mesa-va-drivers intel-media-driver libva-utils)
         have_zram_swap || PKGS+=(zram-generator) ;;
    pacman) PKGS=(gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad gst-plugins-ugly v4l-utils
               alsa-utils networkmanager iw util-linux avahi openssh curl jq tar gzip iputils kmod nfs-utils
               cifs-utils lynis)
         [ "$ARCH" = x86_64 ] && PKGS+=(libva-mesa-driver intel-media-driver libva-utils)
         have_zram_swap || PKGS+=(zram-generator) ;;
  esac
  available() { # is package $1 known to the package manager?
    case "$PM" in
      apt) apt-cache show "$1" >/dev/null 2>&1 ;;
      dnf) dnf "${DNF_OPTS[@]}" -q info "$1" >/dev/null 2>&1 ;;
      pacman) pacman -Si "$1" >/dev/null 2>&1 ;;
    esac
  }
  [ "$PM" = apt ] && { export DEBIAN_FRONTEND=noninteractive; apt-get update -q; }
  [ "$PM" = pacman ] && pacman -Sy --noconfirm >/dev/null
  # dnf: give up on a stalled mirror after 30 s below 10 kB/s and try the next
  # one, instead of waiting forever (seen in testing). Refresh the lists once.
  DNF_OPTS=(--setopt=timeout=30 --setopt=minrate=10k --setopt=retries=5)
  if [ "$PM" = dnf ]; then
    info "refreshing package lists (Fedora downloads ~100 MB of them the first time; can take a few minutes)"
    dnf "${DNF_OPTS[@]}" -q makecache < /dev/null || warn "package list refresh failed; trying anyway"
  fi
  WANT=(); SKIPPED=()
  for p in "${PKGS[@]}"; do if available "$p"; then WANT+=("$p"); else SKIPPED+=("$p"); fi; done
  [ ${#SKIPPED[@]} -eq 0 ] || warn "not available here, skipped: ${SKIPPED[*]}"
  case "$PM" in
    apt) apt-get install -y -q --no-install-recommends "${WANT[@]}" ;;
    dnf) dnf "${DNF_OPTS[@]}" install -y -q "${WANT[@]}" < /dev/null ;;
    pacman) pacman -S --needed --noconfirm "${WANT[@]}" ;;
  esac
  # Without these TapKVM can't run at all: stop here rather than half-install.
  for c in gst-launch-1.0 v4l2-ctl nmcli iw; do command -v "$c" >/dev/null || die "$c is still missing after installing packages"; done
  # Test hook (scripts/test-installer.sh): stop after the package step in a container.
  [ -z "${TAPKVM_SETUP_STOP_AFTER_PACKAGES:-}" ] || { info "packages OK (stopping: TAPKVM_SETUP_STOP_AFTER_PACKAGES)"; exit 0; }
  # nfs-common pulls in rpcbind, which listens on port 111 on every interface.
  # NFS 4 never needs it and NFS 3 shares are mounted with nolock (D55): keep it off.
  systemctl disable --now rpcbind.service rpcbind.socket >/dev/null 2>&1 || true
  systemctl mask rpcbind.service rpcbind.socket >/dev/null 2>&1 || true
fi
if ! systemctl is-active --quiet NetworkManager; then
  warn "NetworkManager is not active (older images use dhcpcd)."
  if ask "Switch networking to NetworkManager now? (needed for Wi-Fi management; an SSH session may drop briefly)" y; then
    systemctl enable --now NetworkManager
    if systemctl is-enabled --quiet dhcpcd 2>/dev/null; then systemctl disable dhcpcd; NEED_REBOOT=1; fi
  fi
fi

# ------------------------------------------------------------ 3. boot config
say "3/8 Boot configuration (C790 / TC358743)"
if [ "$IS_PI" = 0 ]; then
  info "skipped: not a Raspberry Pi (no config.txt overlays, GPU memory or USB gadget)"
else
CFG=/boot/firmware/config.txt; [ -f "$CFG" ] || CFG=/boot/config.txt
[ -f "$CFG" ] || die "config.txt not found"
# Lines appended at the end belong to the last [section]. If that is a model
# filter like [cm4] or [pi4], our overlays would only apply to that model:
# open an [all] section first.
LAST_SECTION=$(grep -E '^\s*\[' "$CFG" | tail -1 | tr -d '[:space:]')
if [ -n "$LAST_SECTION" ] && [ "$LAST_SECTION" != "[all]" ] && ! grep -qxF "dtoverlay=tc358743" "$CFG"; then
  backup "$CFG"; printf '\n[all]\n' >> "$CFG"; info "$CFG: opened an [all] section (last one was $LAST_SECTION)"
fi
if [ "$IS_PI5" = 1 ]; then
  ensure_line "$CFG" "dtoverlay=tc358743,$PI5_PORT"
else
  ensure_line "$CFG" "dtoverlay=tc358743"
  # Older Pis: GPU memory for the hardware encoder (ignored on Pi 5).
  grep -q '^gpu_mem=' "$CFG" || ensure_line "$CFG" "gpu_mem=128"
fi
# I2S audio from the C790 (harmless if the wires are not connected: D1).
ensure_line "$CFG" "dtoverlay=tc358743-audio"
# Remote keyboard/mouse (D44): the Pis with a USB port that can act as a device
# are the Zero family (micro-USB "USB" data port) and the Pi 4 (USB-C power
# port; its USB-A ports are unaffected). That port becomes device-only.
if [[ "$MODEL" == *"Zero"* || "$MODEL" == *"Pi 4"* ]]; then
  if [ "$USB_GADGET" = 1 ]; then
    ensure_line "$CFG" "dtoverlay=dwc2,dr_mode=peripheral"
    if [[ "$MODEL" == *"Pi 4"* ]]; then
      info "Pi 4: remote keyboard/mouse uses the USB-C port, which is also its power input: use a USB-C power/data splitter"
    else
      info "USB data port: remote keyboard/mouse for the HDMI source (turn on in Settings → Remote control)"
    fi
  else
    info "USB data port left as a normal host port (--no-usb-gadget)"
  fi
else
  info "remote keyboard/mouse needs a Pi Zero's USB data port or a Pi 4's USB-C port: not available on this model"
fi
# More contiguous memory for 1080p capture buffers.
if grep -q '^dtoverlay=vc4-kms-v3d$' "$CFG"; then
  backup "$CFG"; sed -i 's/^dtoverlay=vc4-kms-v3d$/dtoverlay=vc4-kms-v3d,cma-128/' "$CFG"; info "$CFG: cma-128"; NEED_REBOOT=1
fi
fi # IS_PI
# USB gadget support for remote keyboard/mouse on any board (D44, D47): the
# kernel module and permissions for /dev/hidg*. Harmless without a device-mode
# port. Other boards: their OTG port must be in peripheral/OTG mode in the device
# tree (board-specific overlay, docs/HARDWARE.md).
if [ "$USB_GADGET" = 1 ]; then
  install -D -m 0644 /dev/stdin /etc/modules-load.d/tapkvm-kvm.conf <<<"libcomposite"
  install -D -m 0644 /dev/stdin /etc/udev/rules.d/90-tapkvm-hidg.rules <<<'KERNEL=="hidg[0-9]*", GROUP="tapkvm", MODE="0660"'
  if [ "$IS_PI" = 0 ]; then
    if ls /sys/class/udc/* >/dev/null 2>&1; then info "USB device-mode port found ($(ls /sys/class/udc | head -1)): remote keyboard/mouse possible"
    else info "no USB device-mode port enabled: remote keyboard/mouse unavailable until the board's OTG port is set to peripheral mode"; fi
  fi
fi

# ------------------------------------------------------- 4. SD-card protection
say "4/8 Protecting the SD card (RAM first)"
install_file "$REPO/deploy/journald-volatile.conf" /etc/systemd/journald.conf.d/tapkvm-volatile.conf 0644 && systemctl restart systemd-journald || true
# Trixie and newer ship rpi-swap, which already sets up zram swap (sized from RAM):
# leave it alone instead of adding a second zram config. Older images get ours.
if have_zram_swap; then
  info "zram swap: already provided by the OS (rpi-swap on Raspberry Pi OS Trixie, Armbian's zram)"
else
  install_file "$REPO/deploy/zram-generator.conf" /etc/systemd/zram-generator.conf 0644 && NEED_REBOOT=1 || true
fi
if systemctl list-unit-files 2>/dev/null | grep -q '^dphys-swapfile'; then
  dphys-swapfile swapoff 2>/dev/null || true
  systemctl disable --now dphys-swapfile 2>/dev/null || true
  info "SD swap file disabled (zram is used instead)"
fi
grep -qE '^\s*tmpfs\s+/tmp\s' /etc/fstab || { backup /etc/fstab; echo "tmpfs /tmp tmpfs defaults,noatime,nosuid,nodev,size=64M 0 0" >> /etc/fstab; info "/tmp on tmpfs"; NEED_REBOOT=1; }
grep -qE '^\s*tmpfs\s+/var/tmp\s' /etc/fstab || { backup /etc/fstab; echo "tmpfs /var/tmp tmpfs defaults,noatime,nosuid,nodev,size=32M 0 0" >> /etc/fstab; info "/var/tmp on tmpfs"; NEED_REBOOT=1; }
if awk '$2=="/" && $4 !~ /noatime/ {f=1} END {exit !f}' /etc/fstab; then
  backup /etc/fstab; sed -i -E '/\s\/\s/ s/(\S+\s+\/\s+\S+\s+)(\S+)/\1\2,noatime/' /etc/fstab; info "root mounted noatime"; NEED_REBOOT=1
fi
# fake-hwclock: keep the shutdown save, drop the hourly SD write.
[ -f /etc/cron.hourly/fake-hwclock ] && { chmod -x /etc/cron.hourly/fake-hwclock; info "hourly fake-hwclock write disabled"; }
systemctl is-enabled --quiet rsyslog 2>/dev/null && { systemctl disable --now rsyslog; info "rsyslog disabled (journal is in RAM)"; }
# Time sync (G2): no RTC on the Pi, TOTP/certificates/logs need correct time.
# systemd-timesyncd keeps the clock right (no SD writes beyond its tiny clock file).
if ! systemctl is-active --quiet chrony 2>/dev/null && ! systemctl is-active --quiet ntp 2>/dev/null; then
  systemctl enable --now systemd-timesyncd 2>/dev/null && timedatectl set-ntp true 2>/dev/null && info "time sync: systemd-timesyncd enabled" \
    || warn "could not enable systemd-timesyncd; make sure some NTP client runs (TOTP needs a correct clock)"
fi

# ------------------------------------------------------------------- 5. Wi-Fi
say "5/8 Wi-Fi and setup hotspot"
# Some images start with Wi-Fi soft-blocked until a country is set (Raspberry
# Pi OS), or after a radio was switched off: unblock now and at every boot.
if command -v rfkill >/dev/null; then
  rfkill unblock wifi 2>/dev/null || true
  cat > /tmp/tapkvm-rfkill.service <<'UNIT'
[Unit]
Description=TapKVM: make sure Wi-Fi isn't blocked (D61)
Before=NetworkManager.service
[Service]
Type=oneshot
ExecStart=/bin/sh -c 'rfkill unblock wifi || true'
[Install]
WantedBy=multi-user.target
UNIT
  install_file /tmp/tapkvm-rfkill.service /etc/systemd/system/tapkvm-rfkill-unblock.service 644 && systemctl daemon-reload || true
  systemctl enable tapkvm-rfkill-unblock.service >/dev/null 2>&1 || true
  rm -f /tmp/tapkvm-rfkill.service
fi
if [ -n "${WIFI_COUNTRY:-}" ]; then
  [[ "$WIFI_COUNTRY" =~ ^[A-Za-z]{2}$ ]] || die "WIFI_COUNTRY must be a two-letter code"
  WIFI_COUNTRY=${WIFI_COUNTRY^^}
  iw reg set "$WIFI_COUNTRY" 2>/dev/null || true
  if command -v raspi-config >/dev/null; then raspi-config nonint do_wifi_country "$WIFI_COUNTRY" >/dev/null 2>&1 || true
  else install -D -m 644 /dev/stdin /etc/modprobe.d/tapkvm-wifi-country.conf <<< "options cfg80211 ieee80211_regdom=$WIFI_COUNTRY"; fi
  info "Wi-Fi country: $WIFI_COUNTRY"
elif [ "$(iw reg get 2>/dev/null | awk '/^global/{getline; print $2; exit}')" = "00:" ]; then
  warn "no Wi-Fi country set: some channels stay off; re-run with WIFI_COUNTRY=XX"
fi
# SSH: the way in for the admin CLI and recovery. Key login is set up by the
# owner; turning off password login is offered on the Security checks page.
for u in ssh sshd; do systemctl enable --now "$u.service" >/dev/null 2>&1 && break; done
install_file "$REPO/deploy/nm-wifi-powersave.conf" /etc/NetworkManager/conf.d/tapkvm-wifi-powersave.conf 0644 || true
install_file "$REPO/deploy/nm-captive-portal.conf" /etc/NetworkManager/dnsmasq-shared.d/tapkvm-captive.conf 0644 || true
info "hotspot: SSID TapKVM-Setup-XXXX (starts after 2 min without Wi-Fi); password set in step 7"
systemctl is-active --quiet NetworkManager && nmcli general reload >/dev/null 2>&1 || true

# ----------------------------------------------------------- 6. install files
say "6/8 Installing TapKVM"
getent group tapkvm >/dev/null || groupadd --system tapkvm
id tapkvm >/dev/null 2>&1 || useradd --system --gid tapkvm --home-dir /var/lib/tapkvm --shell /usr/sbin/nologin tapkvm
usermod -aG video,audio tapkvm 2>/dev/null || true
getent group render >/dev/null && usermod -aG render tapkvm || true
install -d -m 0755 /etc/tapkvm
install -d -m 0750 -o tapkvm -g tapkvm /var/lib/tapkvm
install -d -m 0755 /usr/local/lib/tapkvm /usr/local/share/doc/tapkvm
if systemctl is-active --quiet tapkvm-server; then systemctl stop tapkvm-server; fi
install -m 0755 "$BINARY" /usr/local/bin/tapkvm-server
info "installed /usr/local/bin/tapkvm-server"
[ -f /etc/tapkvm/config.toml ] || { install -m 0644 "$REPO/deploy/config.example.toml" /etc/tapkvm/config.toml; info "installed /etc/tapkvm/config.toml"; }
install_file "$REPO/deploy/update-check.sh" /usr/local/lib/tapkvm/update-check.sh 0755 || true
install_file "$REPO/deploy/tapkvm-server.service" /etc/systemd/system/tapkvm-server.service 0644 || true
install_file "$REPO/deploy/tapkvm-netd.service" /etc/systemd/system/tapkvm-netd.service 0644 || true
cp -r "$REPO/README.md" "$REPO/docs" /usr/local/share/doc/tapkvm/ 2>/dev/null || true
systemctl daemon-reload

# ------------------------------------------------------------------- 7. init
say "7/8 Database, certificate and admin account"
# The hotspot password goes through the environment (not visible in the process
# list) and is written only when chosen now or on a first install: a re-run keeps
# one changed in the web GUI.
PSK_FILE=$(sed -n 's/^[[:space:]]*hotspot_password_file[[:space:]]*=[[:space:]]*"\(.*\)".*/\1/p' /etc/tapkvm/config.toml | head -1)
PSK_FILE="${PSK_FILE:-/etc/tapkvm/hotspot.psk}"
if [ -n "$HOTSPOT_PASSWORD" ]; then
  HP="$HOTSPOT_PASSWORD"; HOTSPOT_NOTE="the password you chose"
elif [ ! -s "$PSK_FILE" ]; then
  HP="$HOTSPOT_DEFAULT"; HOTSPOT_NOTE="'$HOTSPOT_DEFAULT' (the default: change it in Settings → Setup hotspot)"
else
  HP=""; HOTSPOT_NOTE="unchanged (change it in Settings → Setup hotspot)"
fi
(
  if [ -n "$HP" ]; then export TAPKVM_HOTSPOT_PASSWORD="$HP"; fi
  TAPKVM_CONFIG=/etc/tapkvm/config.toml /usr/local/bin/tapkvm-server init --credentials-file /root/tapkvm-admin-credentials.txt
)
unset HP
chown -R tapkvm:tapkvm /var/lib/tapkvm
chmod 600 /root/tapkvm-admin-credentials.txt 2>/dev/null || true

# --------------------------------------------------------------- 8. services
say "8/8 Starting services"
systemctl enable tapkvm-netd tapkvm-server >/dev/null
systemctl restart tapkvm-netd
systemctl restart tapkvm-server
sleep 2
systemctl is-active --quiet tapkvm-server && info "tapkvm-server running" || warn "tapkvm-server not running yet: journalctl -u tapkvm-server -e"

if [ "$ASSUME_YES" = 0 ] && command -v raspi-config >/dev/null; then
  if ask "Make the root filesystem read-only (overlay)? Protects against power cuts, but settings/users/Wi-Fi changes will NOT survive reboots (DECISIONS.md D16)." n; then
    raspi-config nonint enable_overlayfs && NEED_REBOOT=1
  fi
fi

HOST=$(hostname)
FP=$(TAPKVM_CONFIG=/etc/tapkvm/config.toml /usr/local/bin/tapkvm-server fingerprint 2>/dev/null || echo "?")
cat <<EOF

$(printf '\033[1;32m')TapKVM is installed.$(printf '\033[0m')
  Web GUI:          https://$HOST.local   (or https://<this Pi's IP>)
  Admin login:      sudo cat /root/tapkvm-admin-credentials.txt
  TLS fingerprint:  $FP
  Manage from SSH:  sudo tapkvm-server admin --help
  Setup hotspot:    TapKVM-Setup-XXXX, password: $HOTSPOT_NOTE
                    (turns on by itself after 2 min without Wi-Fi)
  Docs:             /usr/local/share/doc/tapkvm/docs/
EOF
if [ "$NEED_REBOOT" = 1 ]; then
  echo "  A reboot is needed to apply the changes above."
  if [ "$DO_REBOOT" = yes ] || ask "Reboot now?" n; then systemctl reboot; fi
fi
