#!/usr/bin/env bash
# The installer and its steps share one shell (setup-pi.sh sources them in a
# loop shellcheck can't follow): options and variables set here are read by the steps.
# shellcheck disable=SC2034
# =============================================================================
# TapKVM: installer for Raspberry Pi and other boards  docs/SETUP.md (read first)
# =============================================================================
# Turns a fresh Linux install into a TapKVM HDMI streaming box: Raspberry Pi OS
# Lite (Bookworm or newer), and on other boards and PCs (Radxa, Orange Pi,
# Rockchip, Jetson, i.MX, RISC-V, x86-64) Debian, Ubuntu, Armbian,
# Fedora, Rocky Linux, AlmaLinux or Arch (distros/). Architectures: armv7l, aarch64, riscv64, x86_64.
# Must run as root. Safe to run again (idempotent): it only adds what is
# missing and backs up every system file it changes. `scripts/setup.sh` is the
# same script under a board-neutral name.
#
#   sudo ./scripts/setup-pi.sh                     # uses dist/prod/bin/<platform>/tapkvm-server
#   sudo ./scripts/setup-pi.sh --binary ./tapkvm-server
#   sudo HOTSPOT_PASSWORD='my-secret' ./scripts/setup-pi.sh --yes
#   sudo ./scripts/setup-pi.sh --reset             # wipe TapKVM's data and settings, then install as new
#                                                  # (asks you to type RESET; scripts/install/12-reset.sh)
#   sudo ./scripts/setup-pi.sh --allow-brew         # may take a tool from Homebrew if the package manager can't provide it (x86-64, 64-bit ARM)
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
#   --binary PATH     tapkvm-server binary to install (default: dist/prod/bin/<platform>/tapkvm-server,
#                     <platform> as in scripts/lib/dist.sh: linux-armv7, linux-aarch64, …)
#   --yes             non-interactive: accept defaults (no read-only root, no reboot)
#   --skip-packages   don't install packages (offline re-runs; old name --skip-apt)
#   --pi5-port PORT   Pi 5 camera connector for the C790: cam0 or cam1 (default cam1)
#   --reboot          reboot at the end without asking
#   --force-os        install on an operating system marked "not supported" in
#                     distros/ (at your own risk; see distros/README.md)
#   --no-usb-gadget   Pi Zero: keep the USB data port as a normal host port
#                     (default on a Zero: it becomes the remote keyboard/mouse
#                     for the HDMI source, D44; then it can't take USB devices)
#   --usb-gadget      undo an earlier --no-usb-gadget
#   --serial-adapter  a keyboard/mouse adapter (Arduino Micro, Pico, CH9329) is
#                     on the serial pins: the serial console and Bluetooth of a
#                     Raspberry Pi go off (D195)
#   --no-serial-adapter  forget an earlier --serial-adapter
#   --no-wifi         do not turn Wi-Fi on, now or at a start. The setup hotspot
#                     then does not start either: keep a network cable connected
#   --wifi-hotspot-only  Wi-Fi is off, and goes on only for the setup hotspot: with a
#                     network cable, this keeps a way in if the cable has no network
#   --wifi            undo one of these two, and turn Wi-Fi on
#   (--no-usb-gadget, --no-wifi, --serial-adapter, --pi5-port and --no-zsh are remembered in
#    /etc/tapkvm/install.env; later runs and updates keep them, D134)
#   --no-security-tools  don't install fail2ban, needrestart, apt-listbugs and
#                     libpam-tmpdir (default: the ones this system supports
#                     are installed once, in the background, D121; later they
#                     are managed in the admin page)
#   --no-zsh          leave login shells as they are (default: zsh with Oh My
#                     Zsh for root and every person's account, D88)
#   --allow-brew      let the preflight use Homebrew for tools the package
#                     manager can't provide (D86)
# Environment:
#   HOTSPOT_PASSWORD  WPA2 password of the setup hotspot (8–63 chars). Not set: a
#                     random one made for this device on a first install (shown at
#                     the end; there is no default, D141), unchanged on a re-run
#   WIFI_COUNTRY      two-letter country code for Wi-Fi (e.g. PK, DE, US). Without
#                     one, some boards keep Wi-Fi blocked. Not set: kept as it is
#   HOTSPOT_PASSWORD_FILE  read the password from this file instead (it is deleted
#                     afterwards; scripts/device/deploy.sh uses this, so the password
#                     never appears on a command line or in the output)
# =============================================================================
set -euo pipefail

# Setup hotspot password (D11, D141): from the environment or a file; else a
# random one per device. Change it later in the web GUI (Settings → Network → Setup hotspot).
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
SERIAL_ADAPTER=0
WIFI=1
# D121: fail2ban, needrestart, apt-listbugs, libpam-tmpdir, once per device.
SECURITY_TOOLS=1
SECURITY_TOOLS_MARK=/etc/tapkvm/security-tools.offered
FORCE_OS=0
RESET=0
RESET_CONFIRMED=0
# D134: choices made once are kept in /etc/tapkvm/install.env and used again on
# every later run (updates re-run this installer with only --yes). An option
# given on the command line wins and is saved.
NETWORK_SWITCH=""
SET_USB_GADGET=0 SET_SERIAL_ADAPTER=0 SET_WIFI=0 SET_PI5_PORT=0 SET_ZSH=0

while [ $# -gt 0 ]; do
  case "$1" in
    --binary) [ $# -ge 2 ] || { echo "--binary needs a file" >&2; exit 2; }; BINARY="$2"; shift 2 ;;
    --yes|-y) ASSUME_YES=1; shift ;;
    --skip-apt|--skip-packages) SKIP_APT=1; shift ;;
    --pi5-port) [ $# -ge 2 ] || { echo "--pi5-port needs cam0 or cam1" >&2; exit 2; }; PI5_PORT="$2"; SET_PI5_PORT=1; shift 2 ;;
    --reboot) DO_REBOOT=yes; shift ;;
    --no-usb-gadget) USB_GADGET=0; SET_USB_GADGET=1; shift ;;
    --usb-gadget) USB_GADGET=1; SET_USB_GADGET=1; shift ;;
    --serial-adapter) SERIAL_ADAPTER=1; SET_SERIAL_ADAPTER=1; shift ;;
    --no-serial-adapter) SERIAL_ADAPTER=0; SET_SERIAL_ADAPTER=1; shift ;;
    --no-wifi) WIFI=0; SET_WIFI=1; shift ;;
    --wifi-hotspot-only) WIFI=hotspot; SET_WIFI=1; shift ;;
    --wifi) WIFI=1; SET_WIFI=1; shift ;;
    --force-os) FORCE_OS=1; shift ;;
    --reset) RESET=1; shift ;;
    --allow-brew) export TAPKVM_ALLOW_BREW=1; shift ;;
    --no-zsh) export TAPKVM_ZSH=0; SET_ZSH=1; shift ;;
    --no-security-tools) SECURITY_TOOLS=0; shift ;;
    --reset-confirmed) RESET_CONFIRMED=1; shift ;;
    -h|--help) sed -n '2,/^set -euo pipefail/{/^set -euo pipefail/!p}' "$0"; exit 0 ;;
    *) echo "unknown option: $1 (see --help)" >&2; exit 2 ;;
  esac
done

# Earlier choices (D134): /etc/tapkvm/install.env, read as data.
# shellcheck source=lib/install-env.sh
source "$REPO/scripts/lib/install-env.sh"
[ "$RESET" = 1 ] || install_env_load
case "$PI5_PORT" in cam0|cam1) ;; *) echo "--pi5-port must be cam0 or cam1, not '$PI5_PORT'" >&2; exit 2 ;; esac

# The steps live in scripts/install/, one file each, run in file-name order.
# They are sourced (not executed) so they share the variables set above and the
# helpers in lib.sh. To add a step: a new NN-name.sh there. Anything specific to
# one board or one operating system belongs in boards/ or distros/, not here.
# shellcheck source-path=SCRIPTDIR/install
source "$REPO/scripts/install/lib.sh"
for step in "$REPO"/scripts/install/[0-9][0-9]-*.sh; do
  # shellcheck source=/dev/null
  source "$step"
done
[ -n "${TAPKVM_SETUP_STOP_AFTER_PACKAGES:-}" ] || install_env_save
