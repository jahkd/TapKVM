# shellcheck shell=bash
# The installer and its steps share one shell (setup-pi.sh sources them in a
# loop shellcheck can't follow): variables set here are read in other files.
# shellcheck disable=SC2034
# Step 3: boot settings from the board profile (overlays, GPU memory, USB gadget).
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

# ------------------------------------------------------------ 3. boot config
say "3/8 Boot configuration (C790 / TC358743)"
if [ "$IS_PI" = 0 ]; then
  info "skipped: $TAPKVM_BOARD_NAME has no boot settings TapKVM manages (boot_config = $TAPKVM_BOARD_BOOT_CONFIG)"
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
# The overlays this board needs (boards/<id>/board.toml → [install] overlays):
# the HDMI bridge, its I2S audio (harmless if the wires are not connected: D1),
# and on boards with a device-capable USB port the dwc2 overlay for remote
# keyboard/mouse (D44), which makes that port device-only.
for ov in $TAPKVM_BOARD_OVERLAYS; do
  case "$ov" in
    tc358743,cam[01]) ov="tc358743,$PI5_PORT" ;;   # Pi 5: which CSI connector (--pi5-port)
    dwc2*) if [ "$USB_GADGET" != 1 ]; then info "USB data port left as a normal host port (--no-usb-gadget)"; continue; fi ;;
  esac
  ensure_line "$CFG" "dtoverlay=$ov"
done
# GPU memory for the VideoCore hardware encoder (older Pis; 0 = not needed).
if [ "${TAPKVM_BOARD_GPU_MEM:-0}" -gt 0 ]; then
  grep -q '^gpu_mem=' "$CFG" || ensure_line "$CFG" "gpu_mem=$TAPKVM_BOARD_GPU_MEM"
fi
if [ "$TAPKVM_BOARD_USB_GADGET" = 1 ]; then
  [ "$USB_GADGET" != 1 ] || info "remote keyboard/mouse for the HDMI source uses: $TAPKVM_BOARD_USB_PORT (turn on in Settings → Remote control)"
else
  info "remote keyboard/mouse is not available on this board ($TAPKVM_BOARD_USB_PORT)"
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
    if ls /sys/class/udc/* >/dev/null 2>&1; then info "USB device-mode port found ($(for u in /sys/class/udc/*; do basename "$u"; break; done)): remote keyboard/mouse possible"
    else info "no USB device-mode port enabled: remote keyboard/mouse unavailable until the board's OTG port is set to peripheral mode"; fi
  fi
fi
