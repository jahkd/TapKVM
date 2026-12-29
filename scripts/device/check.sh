#!/usr/bin/env bash
# =============================================================================
# TapKVM: Raspberry Pi hardware check (read-only)            docs/SETUP.md §7
# =============================================================================
# Reports whether the Pi, the C790 (TC358743) HDMI-to-CSI board, the hardware
# H.264 encoder, power and time are in order. Changes nothing on the system.
#
#   ./scripts/pi-check.sh              # report
#   sudo ./scripts/pi-check.sh         # also reads the kernel log (recommended)
#   ./scripts/pi-check.sh --capture    # also captures 30 frames from the HDMI
#                                      # input to memory (needs a signal and a
#                                      # stopped tapkvm-server: sudo systemctl stop tapkvm-server)
#
# Each line is ok / WARN / FAIL with a hint. Exit code 1 if anything FAILs.
# A copy is written to a new /tmp/tapkvm-pi-check.XXXXXX file; attach it when asking for help.
# =============================================================================
set -uo pipefail

CAPTURE=0
[ "${1:-}" = "--capture" ] && CAPTURE=1
case "${1:-}" in -h|--help) sed -n '2,16p' "$0"; exit 0 ;; esac

# A fresh file of our own (not a fixed name in /tmp that someone could have
# put a link at before a root run).
OUT=$(mktemp /tmp/tapkvm-pi-check.XXXXXX 2>/dev/null) || OUT=/dev/null
FAILS=0
p()    { printf '%s\n' "$*" | tee -a "$OUT"; }
ok()   { p "  ok    $1"; }
warn() { p "  WARN  $1"; [ -n "${2:-}" ] && p "        → $2"; return 0; }
fail() { p "  FAIL  $1"; [ -n "${2:-}" ] && p "        → $2"; FAILS=$((FAILS + 1)); return 0; }
first_of() { for _f in "$@"; do if [ -e "$_f" ]; then echo "$_f"; return 0; fi; done; return 1; } # first existing path of a glob
have() { command -v "$1" >/dev/null 2>&1; }
head_() { p ""; p "$*"; }

p "TapKVM Pi check: $(date -u +%FT%TZ)"
MODEL=$(tr -d '\0' 2>/dev/null < /proc/device-tree/model || echo unknown)
p "model: $MODEL"
p "os:    $(. /etc/os-release 2>/dev/null; echo "${PRETTY_NAME:-?}")   kernel $(uname -r) $(uname -m)"
IS_PI5=0; [[ "$MODEL" == *"Pi 5"* || "$MODEL" == *"Compute Module 5"* ]] && IS_PI5=1
# Other boards (Radxa, Orange Pi, RISC-V, x86): the C790/config.txt sections are
# replaced by a generic list of capture devices and encoders (docs/HARDWARE.md).
IS_PI=0; [[ "$MODEL" == *"Raspberry Pi"* ]] && IS_PI=1

# ------------------------------------------------------------------ tools
head_ "Tools"
TOOLS=(v4l2-ctl media-ctl gst-launch-1.0 gst-inspect-1.0); [ "$IS_PI" = 1 ] && TOOLS+=(vcgencmd)
for t in "${TOOLS[@]}"; do
  if have "$t"; then ok "$t"; else
    case "$t" in
      v4l2-ctl|media-ctl) fail "$t missing" "sudo apt install v4l-utils (the TapKVM installer does this)" ;;
      gst-*) fail "$t missing" "sudo apt install gstreamer1.0-tools (the TapKVM installer does this)" ;;
      vcgencmd) warn "vcgencmd missing (power check skipped)" "sudo apt install raspi-utils" ;;
    esac
  fi
done

if [ "$IS_PI" = 1 ]; then
# ----------------------------------------------------------- boot config
head_ "Boot configuration"
CFG=/boot/firmware/config.txt; [ -f "$CFG" ] || CFG=/boot/config.txt
if [ -f "$CFG" ]; then
  if grep -qE '^\s*dtoverlay=tc358743(,|$)' "$CFG"; then ok "dtoverlay=tc358743 in $CFG"
  else fail "dtoverlay=tc358743 not in $CFG" "run scripts/setup-pi.sh, or add the line under [all] and reboot"; fi
  if grep -qE '^\s*dtoverlay=tc358743-audio' "$CFG"; then ok "dtoverlay=tc358743-audio (I2S audio)"; else warn "no tc358743-audio overlay (no HDMI audio)" "the installer adds it"; fi
  SECT=$(awk '/^\s*\[/{s=$0} /^\s*dtoverlay=tc358743(,|$)/{print s; exit}' "$CFG" | tr -d '[:space:]')
  if [ -n "$SECT" ] && [ "$SECT" != "[all]" ]; then
    warn "dtoverlay=tc358743 is inside the $SECT section" "it only applies to that model; move it under [all]"
  fi
else
  fail "config.txt not found"
fi
# The node's depth differs per model (Zero W: soc/i2c0mux/i2c@1/tc358743@f), so
# look for the bound driver or for the node anywhere in the tree.
if ls -d /sys/bus/i2c/drivers/tc358743/*-* >/dev/null 2>&1 \
   || find /proc/device-tree -name 'tc358743@*' 2>/dev/null | grep -q .; then
  ok "overlay active in the running device tree"
else
  warn "TC358743 not in the running device tree" "reboot after changing config.txt"
fi

# ----------------------------------------------------------------- driver
head_ "HDMI-to-CSI bridge (C790 / TC358743)"
if [ "$(id -u)" -eq 0 ]; then
  KLOG=$(dmesg 2>/dev/null | grep -iE 'tc358743|unicam|rp1-cfe' | tail -15)
  if [ -n "$KLOG" ]; then p "  kernel log:"; printf '%s\n' "$KLOG" | sed 's/^/        /' | tee -a "$OUT"; fi
  if printf '%s' "$KLOG" | grep -qiE 'tc358743.*(not found|failed|error|-121|-5\b)'; then
    fail "the kernel could not talk to the TC358743" "check the ribbon cable: both latches closed, contacts toward the pins, power off when re-seating"
  fi
else
  p "  (run with sudo to include the kernel log)"
fi
BRIDGE=""
for d in /sys/class/video4linux/v4l-subdev*; do
  [ -e "$d/name" ] || continue
  n=$(cat "$d/name"); p "  subdev /dev/$(basename "$d"): $n"
  [[ "$n" == tc358743* ]] && BRIDGE="/dev/$(basename "$d")"
done
if [ ! -e /dev/video0 ]; then
  fail "/dev/video0 missing: no capture device" "ribbon cable seated? overlay set? reboot done? (see kernel log above)"
  VIDEO_OK=0
else
  VIDEO_OK=1
  INFO=$(v4l2-ctl -d /dev/video0 --info 2>&1)
  DRV=$(printf '%s\n' "$INFO" | sed -n 's/.*Driver name *: *//p' | head -1)
  CARD=$(printf '%s\n' "$INFO" | sed -n 's/.*Card type *: *//p' | head -1)
  p "  /dev/video0: driver '$DRV', card '$CARD'"
  case "$DRV$CARD" in
    *unicam*|*rp1-cfe*|*rp1_cfe*|*tc358743*) ok "/dev/video0 is the CSI receiver" ;;
    *) warn "/dev/video0 is '$DRV': not the CSI receiver" "another camera/USB device took video0; set video.device in /etc/tapkvm/config.toml" ;;
  esac
  MC=0
  printf '%s\n' "$INFO" | awk '/Device Caps/{f=1} f' | grep -qx $'\t\tI/O MC' && MC=1
  CTL=/dev/video0
  if [ "$MC" = 1 ]; then
    p "  capture is media-controller based (newer kernel / Pi 5)"
    if [ -n "$BRIDGE" ]; then ok "HDMI receiver control node: $BRIDGE"; CTL=$BRIDGE
    else fail "media-controller capture but no tc358743 subdev" "the bridge did not probe: check the cable and kernel log"; fi
    have media-ctl && { p "  media graph:"; media-ctl -d "$(first_of /dev/media*)" -p 2>/dev/null | grep -E "entity|pad[0-9]|->|\[fmt" | head -25 | sed 's/^/        /' | tee -a "$OUT"; }
  else
    ok "classic video-node capture (EDID and timings on /dev/video0)"
  fi
  if TIM=$(v4l2-ctl -d "$CTL" --query-dv-timings 2>&1); then
    W=$(printf '%s\n' "$TIM" | sed -n 's/.*Active width: *//p'); H=$(printf '%s\n' "$TIM" | sed -n 's/.*Active height: *//p')
    F=$(printf '%s\n' "$TIM" | sed -n 's/.*(\([0-9.]*\) frames per second).*/\1/p')
    ok "HDMI signal: ${W}x${H} @ ${F} fps"
  else
    case "$TIM" in
      *"No link"*|*"No lock"*|*"Link"*) warn "no HDMI signal" "connect a powered-on source; TapKVM's EDID (written at start) asks for 1080p30/720p60" ;;
      *"out of range"*) warn "HDMI mode out of range for the C790" "set the source to 1080p30, 1080p25 or 720p60" ;;
      *) warn "could not read HDMI timings: $(printf '%s' "$TIM" | tail -1)" "with no EDID loaded, start tapkvm-server once (it writes one) or connect a source" ;;
    esac
  fi
  ASTAT=$(v4l2-ctl -d "$CTL" --get-ctrl=audio_present 2>/dev/null | awk -F: '{print $2}' | tr -d ' ')
  [ -n "$ASTAT" ] && p "  HDMI audio present: $ASTAT"
fi

else
# --------------------------------------------- capture on other boards
head_ "Capture devices (not a Raspberry Pi)"
FOUND=0
for v in /sys/class/video4linux/video*; do
  [ -e "$v" ] || continue
  DEV="/dev/$(basename "$v")"
  DRV=$(v4l2-ctl -d "$DEV" --info 2>/dev/null | awk -F: '/Driver name/{gsub(/^[ \t]+/,"",$2); print $2; exit}')
  case "$DRV" in
    *hdmirx*) ok "$DEV: built-in HDMI input ($DRV): TapKVM backend 'hdmirx'"; FOUND=1
              TIM=$(v4l2-ctl -d "$DEV" --query-dv-timings 2>&1 | awk -F: '/Active width|Active height/{gsub(/ /,"",$2); printf "%s ", $2}')
              if [ -n "$TIM" ]; then p "        HDMI signal: ${TIM% }"; else p "        no HDMI signal"; fi ;;
    uvcvideo) if v4l2-ctl -d "$DEV" --list-formats 2>/dev/null | grep -q MJPG; then ok "$DEV: USB capture (uvcvideo, MJPEG): TapKVM backend 'uvc'"; FOUND=1; fi ;;
  esac
done
[ "$FOUND" = 1 ] || warn "no HDMI capture device found" "plug in a USB HDMI grabber (MJPEG), or use a board with an HDMI input (e.g. RK3588 hdmirx)"
fi # IS_PI

# ---------------------------------------------------------------- encoder
head_ "H.264 encoder"
if [ "$IS_PI5" = 1 ]; then
  if have gst-inspect-1.0 && gst-inspect-1.0 --exists x264enc; then ok "x264enc (Pi 5 has no hardware encoder)"; else fail "x264enc missing" "sudo apt install gstreamer1.0-plugins-ugly"; fi
elif [ "$IS_PI" = 1 ]; then
  ENC=$(v4l2-ctl --list-devices 2>/dev/null | awk '/bcm2835-codec-encode/{getline; gsub(/[ \t]/,""); print; exit}')
  [ -z "$ENC" ] && ENC=$(for v in /sys/class/video4linux/video*; do [ "$(cat "$v/name" 2>/dev/null)" = "bcm2835-codec-encode" ] && echo "/dev/$(basename "$v")"; done | head -1)
  if [ -n "$ENC" ]; then ok "hardware encoder: $ENC"; else fail "hardware H.264 encoder (bcm2835-codec) not found" "needs the vc4/codec drivers; check 'lsmod | grep bcm2835_codec'"; fi
  if have gst-inspect-1.0; then
    if gst-inspect-1.0 --exists v4l2h264enc; then ok "GStreamer v4l2h264enc"; else fail "GStreamer v4l2h264enc missing" "sudo apt install gstreamer1.0-plugins-good"; fi
  fi
else
  # The order of LINUX_ORDER in crates/tapkvm-server/src/pipeline/encoder.rs (a test compares
  # them): hardware first, then software. The server also tests each one with a short video.
  # Without LIBVA_DRIVER_NAME, as in the first test of the server: this variable can hide a GPU.
  unset LIBVA_DRIVER_NAME
  PICK=""
  for e in v4l2h264enc mpph264enc nvv4l2h264enc vpuenc_h264 nvh264enc vah264enc vah264lpenc qsvh264enc x264enc openh264enc; do
    if have gst-inspect-1.0 && gst-inspect-1.0 --exists "$e"; then p "  found $e"; [ -z "$PICK" ] && PICK=$e; fi
  done
  case "$PICK" in
    x264enc|openh264enc) ok "TapKVM will use the software encoder $PICK (no hardware encoder found)" ;;
    ?*) ok "TapKVM tries the hardware encoder $PICK first (System → Hardware shows if it works)" ;;
    *) fail "no H.264 encoder" "sudo apt install gstreamer1.0-plugins-ugly (x264); Rockchip vendor images: gstreamer1.0-rockchip1" ;;
  esac
  for n in /dev/dri/renderD*; do
    [ -e "$n" ] && p "  GPU $n: driver $(basename "$(readlink -f "/sys/class/drm/$(basename "$n")/device/driver")")"
  done
  case "$(tr '\0' ' ' 2>/dev/null < /proc/device-tree/compatible)" in
    *rockchip,*) if [ -e /dev/mpp_service ]; then ok "/dev/mpp_service (Rockchip video encoder)"
                 else warn "/dev/mpp_service missing" "this kernel has no driver for the video encoder; the image of the board maker has one"; fi ;;
  esac
fi

# ----------------------------------------------------------------- memory
head_ "Memory"
CMA=$(awk '/CmaTotal/{print int($2/1024)}' /proc/meminfo)
MEM=$(awk '/MemTotal/{print int($2/1024)}' /proc/meminfo)
p "  RAM ${MEM} MB, CMA ${CMA:-?} MB"
if [ "$IS_PI" = 0 ]; then :; elif [ -n "$CMA" ] && [ "$CMA" -lt 96 ]; then warn "CMA ${CMA} MB is small for 1080p capture + encode" "the installer sets dtoverlay=vc4-kms-v3d,cma-128"; else ok "CMA ${CMA} MB"; fi
SWAP=$(swapon --show=NAME --noheadings 2>/dev/null | tr '\n' ' ')
ZBACK=$(cat /sys/block/zram0/backing_dev 2>/dev/null || true)
case "$SWAP" in *zram*) if [ -n "$ZBACK" ] && [ "$ZBACK" != none ]; then warn "swap in RAM, but also written to $ZBACK" "run the installer again: it keeps the swap in memory only"; else ok "swap in RAM (zram): $SWAP"; fi ;; "") warn "no swap" "fine for TapKVM; zram is set up by rpi-swap or the installer" ;; *) warn "swap on $SWAP" "swap on flash storage (SD card, eMMC) wears it out; the installer switches to zram" ;; esac

# ------------------------------------------------------- USB keyboard/mouse
head_ "Remote keyboard/mouse (USB gadget, D44)"
case "$MODEL" in
  *Zero*)
    UDC=$(first_of /sys/class/udc/*); UDC=${UDC##*/}
    if [ -z "$UDC" ]; then
      warn "USB data port is not in device mode" "setup-pi.sh adds dtoverlay=dwc2,dr_mode=peripheral (then reboot); skip if you installed with --no-usb-gadget"
    else
      ok "USB device controller: $UDC"
      if [ -e /dev/hidg0 ] && [ -e /dev/hidg1 ]; then ok "keyboard/mouse gadget present ($(stat -c %G /dev/hidg0) group)"; else p "  info  gadget not created: turn it on in Settings → Remote control"; fi
      ST=$(cat "/sys/class/udc/$UDC/state" 2>/dev/null)
      case "$ST" in configured) ok "the HDMI source has detected the keyboard/mouse" ;; *) p "  info  USB state: ${ST:-?} (\"configured\" once the cable to the source's USB port is in)" ;; esac
    fi ;;
  *) if first_of /sys/class/udc/* >/dev/null; then
       p "  info  this board has a USB device-mode port ($(basename "$(first_of /sys/class/udc/*)")): remote keyboard/mouse may work (tested only on the Pi Zero)"
     else
       p "  info  no USB device-mode port: remote keyboard/mouse needs an adapter on a serial port (docs/HARDWARE.md)"
       # An Arduino whose USB goes to this computer types here, not on the source.
       if grep -qsix '2341\|2a03' /sys/bus/usb/devices/*/idVendor; then
         warn "an Arduino is on a USB port of this device" "its USB cable goes to the HDMI source; only its serial pins go here (docs/HARDWARE.md)"
       fi
     fi ;;
esac

# ------------------------------------------------------------------ power
head_ "Power"
if [ "$IS_PI" = 0 ]; then
  p "  info  power and throttling checks need vcgencmd (Raspberry Pi only)"
elif have vcgencmd; then
  T=$(vcgencmd get_throttled 2>/dev/null | sed 's/.*=//')
  case "$T" in
    0x0) ok "no undervoltage or throttling since boot" ;;
    "") warn "vcgencmd get_throttled gave no answer" ;;
    *) V=$((T)); MSG=""
       (( V & 0x1 )) && MSG+="undervoltage NOW; "; (( V & 0x10000 )) && MSG+="undervoltage since boot; "
       (( V & 0x4 )) && MSG+="throttled NOW; "; (( V & 0x40000 )) && MSG+="throttled since boot; "
       fail "power problem ($T): ${MSG%; }" "use a 5 V / 2 A+ supply and a short, thick cable into PWR IN" ;;
  esac
  TEMP=$(vcgencmd measure_temp 2>/dev/null | sed 's/temp=//'); [ -n "$TEMP" ] && p "  temperature $TEMP"
fi

# ------------------------------------------------------------------- time
head_ "Clock"
if have timedatectl; then
  SYNC=$(timedatectl show -p NTPSynchronized --value 2>/dev/null)
  if [ "$SYNC" = yes ]; then ok "clock synchronised ($(date -u +%FT%TZ))"; else warn "clock not synchronised ($(date -u +%FT%TZ))" "needs internet or a local NTP server; TapKVM also corrects it (D40)"; fi
fi

# --------------------------------------------------------------- network
head_ "Network"
if have nmcli; then
  ok "NetworkManager: $(nmcli -t -f STATE general 2>/dev/null)"
  W=$(nmcli -t -f DEVICE,STATE,CONNECTION device 2>/dev/null | grep '^wlan0' | head -1); [ -n "$W" ] && p "  $W"
else
  warn "NetworkManager not installed" "the TapKVM installer installs it (needed for the setup hotspot)"
fi
IP=$(hostname -I 2>/dev/null | awk '{print $1}'); p "  address: ${IP:-none}   name: $(tapkvm-server name 2>/dev/null || echo "$(hostname).local")"

# ------------------------------------------------------------------- TapKVM
head_ "TapKVM"
if have tapkvm-server; then
  p "  $(tapkvm-server --version 2>/dev/null)   service: $(systemctl is-active tapkvm-server 2>/dev/null)   netd: $(systemctl is-active tapkvm-netd 2>/dev/null)"
else
  p "  not installed yet (scripts/setup-pi.sh)"
fi

# --------------------------------------------------------------- capture
if [ "$CAPTURE" = 1 ]; then
  head_ "Test capture (30 frames to memory)"
  if systemctl is-active --quiet tapkvm-server 2>/dev/null; then
    warn "tapkvm-server is running and owns the camera" "sudo systemctl stop tapkvm-server, then re-run; start it again afterwards"
  elif [ "${VIDEO_OK:-0}" = 1 ] && have gst-launch-1.0; then
    if [ -n "${W:-}" ]; then
      v4l2-ctl -d "$CTL" --set-dv-bt-timings query >/dev/null 2>&1
      if [ "${MC:-0}" = 1 ] && [ -n "$BRIDGE" ]; then
        MD=$(first_of /dev/media*); BN=$(cat "/sys/class/video4linux/$(basename "$BRIDGE")/name")
        media-ctl -d "$MD" -V "'$BN':0 [fmt:UYVY8_1X16/${W}x${H} field:none colorspace:srgb]" 2>&1 | tee -a "$OUT"
      fi
      if timeout 20 gst-launch-1.0 -q v4l2src device=/dev/video0 num-buffers=30 ! "video/x-raw,format=UYVY,width=$W,height=$H" ! fakesink >>"$OUT" 2>&1; then
        ok "captured 30 frames at ${W}x${H}"
      else
        fail "capture failed (details in $OUT)" "send $OUT; common causes: CMA too small, ribbon cable, unsupported mode"
      fi
    else
      warn "no HDMI signal: capture skipped"
    fi
  fi
fi

p ""
if [ "$FAILS" -gt 0 ]; then p "$FAILS problem(s) found. Report saved to $OUT"; exit 1; fi
p "No problems found. Report saved to $OUT"
