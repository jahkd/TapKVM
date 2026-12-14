#!/usr/bin/env bash
# Behaviour test of packaging/viewer/tapkvm-viewer-kiosk, run by
# scripts/check.sh. The real launcher runs against stand-ins for the desktop's
# tools (systemctl, pgrep, journalctl, gst-launch-1.0, gst-inspect-1.0) and
# for the viewer, in a throwaway home folder. Nothing outside that folder is
# read or written.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
K="$HERE/tapkvm-viewer-kiosk"
T=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-kiosk-test.XXXXXX")
trap 'rm -rf -- "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }

mkdir -p "$T/bin" "$T/home" "$T/run"
# Stand-ins: each writes what it was asked to do into $T/calls.
cat > "$T/bin/systemctl" <<'EOF'
#!/bin/sh
echo "systemctl $*" >> "$CALLS"
case "$*" in *is-active*) echo "${FAKE_ACTIVE:-active}" ;; esac
exit 0
EOF
cat > "$T/bin/journalctl" <<'EOF'
#!/bin/sh
exit 0
EOF
cat > "$T/bin/pgrep" <<'EOF'
#!/bin/sh
case "$*" in *"${FAKE_RUNNING:-nothing-runs}"*) exit 0 ;; esac
exit 1
EOF
cat > "$T/bin/gst-launch-1.0" <<'EOF'
#!/bin/sh
exit 0
EOF
# FAKE_V4L2: 1 = the board has a decoder and a converter, dec = a decoder only, 0 = neither.
cat > "$T/bin/gst-inspect-1.0" <<'EOF'
#!/bin/sh
case "${FAKE_V4L2:-1}:$1" in 1:*|dec:v4l2h264dec|mpp:mppvideodec|sl:v4l2slh264dec|nv:nvv4l2decoder|nv:nvvidconv|va:vah264dec) exit 0 ;; esac
exit 1
EOF
# The screen: 1440x900, as the owner's Pi 3B reports it (FAKE_SCREEN=0: no wlr-randr answer).
cat > "$T/bin/wlr-randr" <<'EOF'
#!/bin/sh
[ "${FAKE_SCREEN:-1}" = 1 ] || exit 1
printf 'HDMI-A-1 "Monitor"\n  Enabled: yes\n  Modes:\n    1920x1080 px, 60.000000 Hz (preferred)\n    1440x900 px, 59.887001 Hz (current)\n'
EOF
# The viewer: records its arguments and ends as told.
cat > "$T/bin/viewer" <<'EOF'
#!/bin/sh
echo "viewer $*" >> "$CALLS"
exit "${FAKE_EXIT:-0}"
EOF
chmod 755 "$T/bin"/*
# A keyboard this user can read (Esc works); the keyboard section below takes it away.
mkdir -p "$T/input"; : > "$T/input/event0"
export PATH="$T/bin:$PATH" HOME="$T/home" XDG_RUNTIME_DIR="$T/run" CALLS="$T/calls" TAPKVM_VIEWER_BIN="$T/bin/viewer" TAPKVM_INPUT_DIR="$T/input"
unset XDG_CONFIG_HOME WAYLAND_DISPLAY DISPLAY TAPKVM_KIOSK_SERVER
C="$HOME/.config"
: > "$CALLS"

# ---- off to begin with; help names the commands
[ "$(sh "$K" status)" = off ] || fail "status before enable is not 'off'"; ok
sh "$K" --help | grep -q "enable \[SERVER\]" || fail "--help"; ok

# ---- a name that is not an address changes nothing
if sh "$K" enable 'box; rm -rf x' 2>/dev/null; then fail "a server name with shell characters was accepted"; fi
[ ! -e "$C/autostart/tapkvm.desktop" ] && [ ! -e "$C/systemd/user/tapkvm-viewer.service" ] || fail "a refused enable left files"; ok

# ---- enable without a desktop: files written, nothing started
out=$(sh "$K" enable 10.0.0.9)
grep -q "starts when the desktop does" <<<"$out" || fail "enable without a display: $out"
U="$C/systemd/user/tapkvm-viewer.service"; A="$C/autostart/tapkvm.desktop"
grep -q "^ExecStart=$K\$" "$U" || fail "the service does not start this launcher: $(grep ExecStart "$U")"
grep -q "^Restart=on-failure$" "$U" && grep -q "^RestartSec=3$" "$U" && grep -q "^StartLimitIntervalSec=0$" "$U" || fail "the service does not restart for ever"
grep -q "^EnvironmentFile=-$C/tapkvm/viewer-kiosk.env$" "$U" || fail "the service does not read the saved server"
[ "$(cat "$C/tapkvm/viewer-kiosk.env")" = "TAPKVM_KIOSK_SERVER=10.0.0.9" ] || fail "saved server: $(cat "$C/tapkvm/viewer-kiosk.env")"
grep -q "import-environment WAYLAND_DISPLAY" "$A" && grep -q "systemctl --user restart tapkvm-viewer.service" "$A" || fail "the autostart entry does not hand the display over and start the service"
grep -q "daemon-reload" "$CALLS" || fail "systemd was not told about the new service"
! grep -q "restart tapkvm-viewer" "$CALLS" || fail "the service was started without a desktop"; ok

# ---- enable with a desktop running: started at once
: > "$CALLS"
out=$(WAYLAND_DISPLAY=wayland-0 sh "$K" enable)
grep -q "playing now" <<<"$out" || fail "enable with a display: $out"
grep -q "systemctl --user restart tapkvm-viewer.service" "$CALLS" || fail "the service was not started"
[ "$(cat "$C/tapkvm/viewer-kiosk.env")" = "TAPKVM_KIOSK_SERVER=10.0.0.9" ] || fail "enable without a name must keep the saved server"; ok

# ---- status says which player runs
[ "$(sh "$K" status | head -1)" = on ] || fail "status after enable"
FAKE_RUNNING="play --backend gst" sh "$K" status | grep -q "player: hardware" || fail "status does not see the hardware player"
FAKE_RUNNING="play --fullscreen" sh "$K" status | grep -q "player: software viewer" || fail "status does not see the software viewer"
sh "$K" status | grep -q "player: none running" || fail "status with nothing running"; ok

# ---- 1.0.15: by default the viewer window, with its toolbar and status bar,
# also where the board has a hardware decoder; the count is not touched.
: > "$CALLS"; rm -f "$T/run/tapkvm-viewer-kiosk.fails"
out=$(WAYLAND_DISPLAY=wayland-0 TAPKVM_KIOSK_SERVER=10.0.0.9 sh "$K")
grep -q "^viewer play --fullscreen 10.0.0.9$" "$CALLS" || fail "default player: $(cat "$CALLS")"
grep -q "viewer window (the default; TAPKVM_KIOSK_PLAYER=hardware for the bare hardware player)" <<<"$out" || fail "default message: $out"
[ ! -e "$T/run/tapkvm-viewer-kiosk.fails" ] || fail "the viewer window touched the hardware count"; ok

# ---- TAPKVM_KIOSK_PLAYER=hardware: the hardware player first, with the Pi's
# decoder and the saved server
export TAPKVM_KIOSK_PLAYER=hardware
: > "$CALLS"
WAYLAND_DISPLAY=wayland-0 TAPKVM_KIOSK_SERVER=10.0.0.9 FAKE_EXIT=3 sh "$K" >/dev/null && fail "the launcher hid the player's failure"
grep -q "^viewer play --backend gst --leave-on-esc --video-decoder v4l2h264dec ! v4l2convert ! video/x-raw,width=1440,height=900,pixel-aspect-ratio=1/1 --video-sink waylandsink fullscreen=true 10.0.0.9$" "$CALLS" \
  || fail "hardware player call (stretched to the current mode): $(cat "$CALLS")"
[ "$(cat "$T/run/tapkvm-viewer-kiosk.fails")" = 1 ] || fail "a short run was not counted"; ok
# Bars when asked, and when the screen size is unknown: no size given to the scaler.
for env in "TAPKVM_KIOSK_PICTURE=fit" "FAKE_SCREEN=0"; do
  : > "$CALLS"; rm -f "$T/run/tapkvm-viewer-kiosk.fails"
  env WAYLAND_DISPLAY=wayland-0 FAKE_EXIT=3 "$env" sh "$K" >/dev/null || true
  grep -q -- "--video-decoder v4l2h264dec ! v4l2convert --video-sink" "$CALLS" || fail "$env: $(cat "$CALLS")"
done; ok
# A decoder without the board's converter: converted in software.
: > "$CALLS"; rm -f "$T/run/tapkvm-viewer-kiosk.fails"
WAYLAND_DISPLAY=wayland-0 FAKE_V4L2=dec FAKE_EXIT=3 sh "$K" >/dev/null || true
grep -q -- "--video-decoder v4l2h264dec ! videoconvert --video-sink" "$CALLS" || fail "decoder without converter: $(cat "$CALLS")"; ok
# D134: other boards' own decoders.
for c in "mpp:mppvideodec ! videoconvert" "sl:v4l2slh264dec ! videoconvert" "nv:nvv4l2decoder ! nvvidconv ! video/x-raw ! videoconvert" "va:vah264dec ! videoconvert"; do
  : > "$CALLS"; rm -f "$T/run/tapkvm-viewer-kiosk.fails"
  WAYLAND_DISPLAY=wayland-0 FAKE_V4L2=${c%%:*} FAKE_EXIT=3 sh "$K" >/dev/null || true
  grep -q -- "--video-decoder ${c#*:} --video-sink" "$CALLS" || fail "decoder ${c%%:*}: $(cat "$CALLS")"; ok
done
rm -f "$T/run/tapkvm-viewer-kiosk.fails"; echo 1 > "$T/run/tapkvm-viewer-kiosk.fails"
# Without the Pi's decoder GStreamer chooses.
: > "$CALLS"
WAYLAND_DISPLAY=wayland-0 FAKE_V4L2=0 FAKE_EXIT=3 sh "$K" other.box >/dev/null || true
grep -q "^viewer play --backend gst --leave-on-esc --video-decoder decodebin ! videoconvert --video-sink waylandsink fullscreen=true other.box$" "$CALLS" || fail "decodebin call: $(cat "$CALLS")"
[ "$(cat "$T/run/tapkvm-viewer-kiosk.fails")" = 2 ] || fail "second short run not counted"; ok

# 1.0.15: a short run that ends for another reason (sign-in refused, kicked,
# the box unreachable with reconnecting off: exit 1) is not the hardware
# player failing, and does not count.
echo 1 > "$T/run/tapkvm-viewer-kiosk.fails"
WAYLAND_DISPLAY=wayland-0 FAKE_EXIT=1 sh "$K" >/dev/null && fail "the launcher hid the viewer's failure"
[ "$(cat "$T/run/tapkvm-viewer-kiosk.fails")" = 1 ] || fail "a refused sign-in counted as a hardware failure"
echo 2 > "$T/run/tapkvm-viewer-kiosk.fails"; ok

# ---- after three short runs: the software viewer, and the count stays
WAYLAND_DISPLAY=wayland-0 FAKE_EXIT=3 sh "$K" >/dev/null || true
[ "$(cat "$T/run/tapkvm-viewer-kiosk.fails")" = 3 ] || fail "third short run not counted"
: > "$CALLS"
out=$(WAYLAND_DISPLAY=wayland-0 TAPKVM_KIOSK_SERVER=10.0.0.9 sh "$K")
grep -q "^viewer play --fullscreen 10.0.0.9$" "$CALLS" || fail "software viewer call: $(cat "$CALLS")"
grep -q "software viewer (hardware player unavailable or failed 3 times)" <<<"$out" || fail "$out"
[ "$(cat "$T/run/tapkvm-viewer-kiosk.fails")" = 3 ] || fail "a short software run must not reset the count"; ok

# ---- a quit (exit 0) is not a failure: it does not count, and says how to start again
echo 2 > "$T/run/tapkvm-viewer-kiosk.fails"; : > "$CALLS"
out=$(WAYLAND_DISPLAY=wayland-0 FAKE_EXIT=0 sh "$K") || fail "a quit must exit 0 (no restart)"
[ "$(cat "$T/run/tapkvm-viewer-kiosk.fails")" = 0 ] || fail "a quit counted as a failure"
grep -q "systemctl --user restart tapkvm-viewer.service" <<<"$out" || fail "the quit message: $out"; ok
# ---- TAPKVM_KIOSK_PLAYER=viewer (the default, named): the viewer window
: > "$CALLS"
WAYLAND_DISPLAY=wayland-0 TAPKVM_KIOSK_PLAYER=viewer sh "$K" >/dev/null
grep -q "^viewer play --fullscreen$" "$CALLS" || fail "TAPKVM_KIOSK_PLAYER=viewer: $(cat "$CALLS")"; ok

# ---- no Wayland desktop: the software viewer at once
rm -f "$T/run/tapkvm-viewer-kiosk.fails"; : > "$CALLS"
DISPLAY=:0 sh "$K" >/dev/null
grep -q "^viewer play --fullscreen$" "$CALLS" || fail "without Wayland: $(cat "$CALLS")"; ok

# ---- a damaged count is read as none
echo "many" > "$T/run/tapkvm-viewer-kiosk.fails"; : > "$CALLS"
WAYLAND_DISPLAY=wayland-0 sh "$K" >/dev/null
grep -q "play --backend gst" "$CALLS" || fail "a damaged count blocked the hardware player"; ok

# ---- D142: no readable keyboard: with the hardware player chosen, enable,
# status and the hardware run say how to fix it
unset TAPKVM_KIOSK_PLAYER
mv "$T/input/event0" "$T/input/kept"; ln -s "$T/input/gone" "$T/input/event3"   # unreadable, even for root
! sh "$K" status | grep -q "can't read" || fail "warned although the viewer window (the default) runs"
echo "TAPKVM_KIOSK_PLAYER=hardware" >> "$C/tapkvm/viewer-kiosk.env"
err=$(sh "$K" enable 2>&1 >/dev/null)
grep -q "can't read the keyboards ($T/input/event\*), so Esc can't leave" <<<"$err" || fail "enable did not warn: $err"
if ! grep -q "usermod -aG input" <<<"$err" || ! grep -q "remove TAPKVM_KIOSK_PLAYER=hardware from $C/tapkvm/viewer-kiosk.env" <<<"$err"; then
  fail "the warning lacks the fixes: $err"
fi
sh "$K" status | grep -q "can't read the keyboards" || fail "status did not warn"
out=$(WAYLAND_DISPLAY=wayland-0 TAPKVM_KIOSK_PLAYER=hardware sh "$K" 2>&1) || true
grep -q "can't read the keyboards" <<<"$out" || fail "the hardware run did not say why Esc won't work: $out"
# The viewer window chosen again: no warning, it has its toolbar.
sed -i 's/^TAPKVM_KIOSK_PLAYER=hardware$/TAPKVM_KIOSK_PLAYER=viewer/' "$C/tapkvm/viewer-kiosk.env"
! sh "$K" status | grep -q "can't read" || fail "warned although the viewer window is chosen"
# Saving a server keeps that choice.
sh "$K" enable 10.0.0.7 >/dev/null 2>&1
if ! grep -qx "TAPKVM_KIOSK_PLAYER=viewer" "$C/tapkvm/viewer-kiosk.env" || ! grep -qx "TAPKVM_KIOSK_SERVER=10.0.0.7" "$C/tapkvm/viewer-kiosk.env"; then
  fail "enable SERVER dropped other settings: $(cat "$C/tapkvm/viewer-kiosk.env")"
fi
printf 'TAPKVM_KIOSK_SERVER=10.0.0.9\n' > "$C/tapkvm/viewer-kiosk.env"
rm -f "$T/input/event3"; mv "$T/input/kept" "$T/input/event0"
! sh "$K" status | grep -q "can't read" || fail "warned with a readable keyboard"; ok

# ---- 1.0.15: Wi-Fi power saving on (NetworkManager's default): status says so,
# with the fix. On a Pi 3B it stalled video and SSH for seconds at a time.
sh "$K" enable >/dev/null
cat > "$T/bin/nmcli" <<'EOF2'
#!/bin/sh
case "$*" in
  *"connection show --active"*) printf 'Home:802-11-wireless\nlo:loopback\n' ;;
  *"802-11-wireless.powersave connection show Home"*) echo "${FAKE_PS:-0}" ;;
esac
EOF2
chmod 755 "$T/bin/nmcli"
mkdir -p "$T/nm"; export TAPKVM_NM_CONF_DIR="$T/nm"
sh "$K" status | grep -q "Wi-Fi power saving is on" || fail "status did not warn about Wi-Fi power saving"
FAKE_PS=3 sh "$K" status | grep -q "Wi-Fi power saving is on" || fail "status did not warn with power saving set on"
! FAKE_PS=2 sh "$K" status | grep -q "power saving" || fail "warned with power saving off for this connection"
printf '[connection]\nwifi.powersave = 2\n' > "$T/nm/tapkvm-wifi-powersave.conf"
! sh "$K" status | grep -q "power saving" || fail "warned with power saving off for every connection"
rm -f "$T/nm/tapkvm-wifi-powersave.conf" "$T/bin/nmcli"
! sh "$K" status | grep -q "power saving" || fail "warned without NetworkManager"; ok

# ---- enable clears the count; disable removes everything it wrote
echo 3 > "$T/run/tapkvm-viewer-kiosk.fails"
sh "$K" enable >/dev/null
[ ! -e "$T/run/tapkvm-viewer-kiosk.fails" ] || fail "enable did not clear the count"
: > "$CALLS"
[ "$(sh "$K" disable)" = "tapkvm-viewer-kiosk: off" ] || fail "disable"
[ ! -e "$U" ] && [ ! -e "$A" ] || fail "disable left the service or the autostart entry"
grep -q "systemctl --user stop tapkvm-viewer.service" "$CALLS" || fail "disable did not stop the service"
[ "$(sh "$K" status)" = off ] || fail "status after disable"; ok

# ---- without the viewer it says so
if TAPKVM_VIEWER_BIN="$T/bin/none" sh "$K" status 2>"$T/err"; then fail "ran without a viewer"; fi
grep -q "viewer program is not installed" "$T/err" || fail "$(cat "$T/err")"; ok

echo "full-screen launcher: $n checks passed"
