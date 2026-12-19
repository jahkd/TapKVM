# shellcheck shell=bash
# The installer and its steps share one shell (setup-pi.sh sources them in a
# loop shellcheck can't follow): variables set here are read in other files.
# shellcheck disable=SC2034
# Step 3: boot settings from the board profile (overlays, GPU memory, USB gadget).
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

# ------------------------------------------------------------ 3. boot config
say "3/8 Boot configuration (C790 / TC358743)"
# The board profile's boot settings (boards/<id>/board.toml → [install]):
# overlays for the HDMI bridge and its I2S audio (harmless if not wired: D1),
# the gadget overlay that makes a device-capable USB port a keyboard/mouse
# (D44), and GPU memory on older Pis. Written by the binary (audit C2), one
# tested writer per boot loader: Raspberry Pi config.txt, Armbian
# armbianEnv.txt, extlinux.conf. Idempotent; a copy is kept as .tapkvm-bak.
if [ "$TAPKVM_BOARD_BOOT_CONFIG" = none ]; then
  info "skipped: $TAPKVM_BOARD_NAME has no boot settings TapKVM manages (boot_config = none)"
else
  BOOT_ARGS=(board boot-config --apply --csi-port "$PI5_PORT")   # --pi5-port: the Pi 5's CSI connector
  [ "$USB_GADGET" = 1 ] || BOOT_ARGS+=(--no-usb-gadget)
  BOOT_OUT=$("$BINARY" "${BOOT_ARGS[@]}") || die "could not apply the boot settings for $TAPKVM_BOARD_NAME ($TAPKVM_BOARD_BOOT_CONFIG)"
  while IFS= read -r line; do
    case "$line" in
      "reboot: yes") NEED_REBOOT=1 ;;
      reboot:*) ;;
      *) info "$line" ;;
    esac
  done <<<"$BOOT_OUT"
fi
if [ "$TAPKVM_BOARD_USB_GADGET" = 1 ]; then
  [ "$USB_GADGET" != 1 ] || info "remote keyboard/mouse for the HDMI source uses: $TAPKVM_BOARD_USB_PORT (turn on in Settings → Remote control)"
else
  info "remote keyboard/mouse is not available on this board ($TAPKVM_BOARD_USB_PORT)"
fi
# USB gadget support for remote keyboard/mouse on any board (D44, D47): the
# kernel module and permissions for /dev/hidg*. Harmless without a device-mode
# port. Other boards: their OTG port must be in peripheral/OTG mode in the device
# tree (board-specific overlay, docs/HARDWARE.md).
if [ "$USB_GADGET" = 1 ]; then
  install -D -m 0644 /dev/stdin /etc/modules-load.d/tapkvm-kvm.conf <<<"libcomposite"
  install -D -m 0644 /dev/stdin /etc/udev/rules.d/90-tapkvm-hidg.rules <<<'KERNEL=="hidg[0-9]*", GROUP="tapkvm", MODE="0660"'
  if [ "$TAPKVM_BOARD_BOOT_CONFIG" != rpi-config-txt ]; then
    if ls /sys/class/udc/* >/dev/null 2>&1; then info "USB device-mode port found ($(for u in /sys/class/udc/*; do basename "$u"; break; done)): remote keyboard/mouse possible"
    else info "no USB device-mode port enabled: remote keyboard/mouse unavailable until the board's OTG port is set to peripheral mode"; fi
  fi
fi
