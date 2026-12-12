#!/usr/bin/env bash
# Set up a computer as a TapKVM viewer over SSH: a Raspberry Pi 3B and up
# with a desktop, or any Linux PC (docs/PLATFORMS.md, docs/CLIENT.md).
#
#   scripts/deploy-viewer.sh <user>@<viewer> [options]
#
#   --box <user>@<box>   Also sign the viewer in to this TapKVM box: a one-time
#                        pairing code is made on the box over SSH (sudo there)
#                        and used on the viewer. No password is typed or stored.
#   --as <account>       The box account the viewer signs in as (default: the
#                        box's first administrator). A viewer-only account can
#                        watch; remote control needs an account that may.
#   --server <address>   The address the viewer uses to reach the box
#                        (default: the host part of --box).
#   --name <name>        The viewer's name on the box (default: its hostname).
#   --autostart          Open the viewer when the desktop starts.
#   --fullscreen         With --autostart: open it full-screen, playing.
#   --kiosk              A screen that only shows the box: plays full-screen
#                        when the desktop starts (so at boot, with automatic
#                        login), with the board's hardware video decoder, and
#                        is started again within seconds if it stops or
#                        crashes. If the hardware player fails three times in
#                        a row it plays with the software viewer instead and
#                        tries hardware again after the next restart of the
#                        desktop. Installs the package gstreamer1.0-tools if it
#                        is missing (apt, dnf or pacman). Replaces --autostart.
#   --release <dir>      Take the viewer from this release folder
#                        (default: the newest in dist/release/, else dist/).
#   --uninstall          Remove the viewer, its menu entry and its autostart.
#                        The saved sign-in stays (~/.config/tapkvm on the viewer);
#                        revoke the device on the box under Devices.
#
# What it does on the viewer: installs /usr/local/bin/tapkvm-client (the
# desktop viewer; the same program is the command-line client), a menu entry,
# and optionally an autostart entry for the login user. Without --kiosk it
# installs no packages; it never changes a system setting. Needs key-based SSH
# and sudo there. --kiosk adds /usr/local/bin/tapkvm-viewer-kiosk and a
# service of the login user (tapkvm-viewer.service; `journalctl --user -u
# tapkvm-viewer` on the viewer shows which player runs and why).
# Safe to run again: it replaces the program and keeps the saved sign-in.
set -euo pipefail
cd "$(dirname "$0")/.."

die() { echo "error: $*" >&2; exit 1; }
say() { echo "==> $*"; }

VIEWER="" BOX="" AS="" SERVER="" NAME="" AUTOSTART=0 FULLSCREEN=0 KIOSK=0 RELEASE="" UNINSTALL=0
while [ $# -gt 0 ]; do
  case "$1" in
    --box) BOX="${2:-}"; shift 2 ;;
    --as) AS="${2:-}"; shift 2 ;;
    --server) SERVER="${2:-}"; shift 2 ;;
    --name) NAME="${2:-}"; shift 2 ;;
    --autostart) AUTOSTART=1; shift ;;
    --fullscreen) FULLSCREEN=1; shift ;;
    --kiosk) KIOSK=1; shift ;;
    --release) RELEASE="${2:-}"; shift 2 ;;
    --uninstall) UNINSTALL=1; shift ;;
    -h|--help) sed -n '2,40p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) die "unknown option $1 (see --help)" ;;
    *) [ -z "$VIEWER" ] || die "one viewer at a time"; VIEWER="$1"; shift ;;
  esac
done
[ -n "$VIEWER" ] || die "usage: scripts/deploy-viewer.sh <user>@<viewer> [--box <user>@<box>] [--autostart] (see --help)"
[ "$FULLSCREEN" = 0 ] || [ "$AUTOSTART" = 1 ] || die "--fullscreen goes with --autostart"
[ "$KIOSK" = 0 ] || [ "$AUTOSTART$FULLSCREEN" = 00 ] || die "--kiosk replaces --autostart and --fullscreen"

SSH=(ssh -o BatchMode=yes -o ConnectTimeout=15)
v() { "${SSH[@]}" "$VIEWER" "$@"; }
v true 2>/dev/null || die "cannot reach $VIEWER with an SSH key (install one first: ssh-copy-id $VIEWER)"
v sudo -n true 2>/dev/null || die "$VIEWER: sudo asks for a password; this script needs sudo without one"

BIN=/usr/local/bin/tapkvm-client
MENU=/usr/local/share/applications/tapkvm.desktop
KIOSK_BIN=/usr/local/bin/tapkvm-viewer-kiosk
UNIT=tapkvm-viewer.service
# A user service needs the session's bus; over SSH it is found through the runtime folder.
USERCTL='XDG_RUNTIME_DIR=/run/user/$(id -u) systemctl --user'

if [ "$UNINSTALL" = 1 ]; then
  say "removing the viewer from $VIEWER"
  v "$USERCTL disable --now $UNIT 2>/dev/null; rm -f ~/.config/systemd/user/$UNIT ~/.config/autostart/tapkvm.desktop; $USERCTL daemon-reload 2>/dev/null; sudo -n rm -f $BIN $MENU $KIOSK_BIN"
  echo "removed. The saved sign-in is still in ~/.config/tapkvm on the viewer; revoke the device on the box under Devices."
  exit 0
fi

# ---- which build
ARCH=$(v uname -m)
case "$ARCH" in
  aarch64) GUI=aarch64-unknown-linux-gnu-gui; REL=aarch64 ;;
  armv7l) GUI=armv7-unknown-linux-gnueabihf-gui; REL=armv7 ;;
  x86_64) GUI=x86_64-unknown-linux-gnu-gui; REL=x86_64 ;;
  armv6l) die "$VIEWER is an ARMv6 board (Pi Zero W, Pi 1): too slow for the desktop viewer; use the tapkvm-client .deb and its TV service (docs/CLIENT.md)" ;;
  *) die "$VIEWER: no desktop viewer is built for $ARCH (docs/PLATFORMS.md)" ;;
esac
# The ARM viewers are built against glibc 2.36 (Debian 12, Raspberry Pi OS bookworm).
GLIBC=$(v "ldd --version 2>/dev/null | head -1 | grep -o '[0-9]*\.[0-9]*\$'" || true)
if [ -n "$GLIBC" ] && [ "$ARCH" != x86_64 ] && [ "$(printf '%s\n2.36\n' "$GLIBC" | sort -V | head -1)" != 2.36 ]; then
  die "$VIEWER has glibc $GLIBC; the viewer needs 2.36 or newer (Raspberry Pi OS bookworm, Debian 12)"
fi

WORK=$(mktemp -d); trap 'rm -rf "$WORK"' EXIT
[ -n "$RELEASE" ] || RELEASE=$(find dist/release -mindepth 1 -maxdepth 1 -type d 2>/dev/null | sort -V | tail -1)
PKG=$(find "${RELEASE:-/nonexistent}" -maxdepth 1 -name "tapkvm-viewer-*-linux-$REL.tar.gz" 2>/dev/null | head -1)
if [ -n "$PKG" ]; then
  # A release file: check it against the release's own list before using it.
  (cd "$RELEASE" && grep " $(basename "$PKG")\$" SHA256SUMS | sha256sum --quiet -c -) || die "$PKG does not match $RELEASE/SHA256SUMS"
  tar -xzf "$PKG" -C "$WORK" --strip-components=1
  FROM="$PKG"
elif [ -x "dist/$GUI/tapkvm-client" ]; then
  cp "dist/$GUI/tapkvm-client" "$WORK/"
  FROM="dist/$GUI"
else
  die "no viewer for $ARCH: build one first (scripts/build-all.sh pi-3, or scripts/release.sh build)"
fi
say "viewer for $ARCH from $FROM"

# ---- install
v "cat > /tmp/tapkvm-client.new" < "$WORK/tapkvm-client"
v "sudo -n install -m 0755 /tmp/tapkvm-client.new $BIN && rm -f /tmp/tapkvm-client.new"
VERSION=$(v "$BIN --version") || die "the viewer does not start on $VIEWER: $(v "ldd $BIN 2>&1 | grep 'not found'" | tr '\n' ' ')"
say "installed: $VERSION"
MISSING=$(v "ldd $BIN 2>/dev/null | grep 'not found'" || true)
[ -z "$MISSING" ] || die "libraries missing on $VIEWER: $MISSING"

v "sudo -n install -d /usr/local/share/applications && sudo -n tee $MENU >/dev/null" <<EOF
[Desktop Entry]
Type=Application
Name=TapKVM
Comment=Watch and control a TapKVM box
Exec=$BIN
Icon=video-display
Terminal=false
Categories=Network;RemoteAccess;
EOF
say "menu entry: TapKVM"

# ---- sign in to a box
if [ -n "$BOX" ]; then
  b() { "${SSH[@]}" "$BOX" "$@"; }
  b sudo -n true 2>/dev/null || die "cannot reach $BOX with an SSH key and sudo"
  [ -n "$SERVER" ] || SERVER="${BOX#*@}"
  [ -n "$NAME" ] || NAME=$(v hostname)
  if v "$BIN servers 2>/dev/null" | grep -qF "$SERVER"; then
    say "already signed in to $SERVER: kept (forget it on the viewer to sign in again: tapkvm-client forget $SERVER)"
  else
    command -v jq >/dev/null || die "jq is needed on this PC to read the pairing code"
    [ -n "$AS" ] || AS=$(b sudo -n tapkvm-server admin user list --json 2>/dev/null | jq -r '[.[] | select(.role=="admin")][0].username // empty')
    [ -n "$AS" ] || die "could not find an account on $BOX (give one with --as)"
    # The fingerprint is read from the box itself over SSH, so the viewer pins the real certificate.
    FP=$(b sudo -n tapkvm-server admin status --json 2>/dev/null | jq -r '.fingerprint // empty')
    [ -n "$FP" ] || die "could not read the certificate fingerprint from $BOX"
    CODE=$(b sudo -n tapkvm-server admin pair "$AS" --json 2>/dev/null | jq -r '.code // empty')
    [ -n "$CODE" ] || die "could not make a pairing code for '$AS' on $BOX"
    # The code goes over SSH on standard input, not on a command line others could list.
    printf '%s\n%s\n%s\n%s\n' "$SERVER" "$CODE" "$FP" "$NAME" | v 'read -r s; read -r c; read -r f; read -r n; '"$BIN"' add "$s" --pair "$c" --fingerprint "$f" --device-name "$n"' \
      || die "sign-in to $SERVER failed (can the viewer reach it? is the code still valid?)"
    say "signed in to $SERVER as '$AS', device name '$NAME'"
  fi
fi

# ---- a screen that only shows the box
if [ "$KIOSK" = 1 ]; then
  if ! v "command -v gst-launch-1.0 >/dev/null"; then
    say "installing gstreamer1.0-tools (the hardware player needs gst-launch-1.0)"
    v 'if command -v apt-get >/dev/null; then sudo -n env DEBIAN_FRONTEND=noninteractive apt-get install -y -q gstreamer1.0-tools >/dev/null
       elif command -v dnf >/dev/null; then sudo -n dnf install -y -q gstreamer1 >/dev/null
       elif command -v pacman >/dev/null; then sudo -n pacman -S --noconfirm --needed gstreamer >/dev/null
       else exit 1; fi' || echo "warning: could not install it; the screen will use the software viewer" >&2
  fi
  v "sudo -n tee $KIOSK_BIN >/dev/null && sudo -n chmod 0755 $KIOSK_BIN" <<'EOF'
#!/bin/sh
# TapKVM full-screen screen (scripts/deploy-viewer.sh --kiosk). One run plays
# until the player stops; tapkvm-viewer.service starts it again.
# Hardware decoding first (GStreamer picks the board's decoder); after three
# short runs in a row, the software viewer. The count lives in the session's
# runtime folder, so hardware is tried again after the desktop restarts, and
# sooner once a player has run for ten minutes.
BIN=/usr/local/bin/tapkvm-client
STATE="${XDG_RUNTIME_DIR:-/tmp}/tapkvm-viewer-kiosk.fails"
fails=$(cat "$STATE" 2>/dev/null || echo 0)
case "$fails" in ''|*[!0-9]*) fails=0 ;; esac
start=$(date +%s)
if [ "$fails" -lt 3 ] && [ -n "$WAYLAND_DISPLAY" ] && command -v gst-launch-1.0 >/dev/null; then
  echo "tapkvm-viewer-kiosk: hardware player (attempt after $fails short runs)"
  # The board's own decoder when GStreamer has one (Raspberry Pi: v4l2h264dec;
  # letting decodebin choose failed to negotiate on a Pi 3B), else its choice.
  DEC="decodebin ! videoconvert"
  ! gst-inspect-1.0 v4l2h264dec >/dev/null 2>&1 || DEC="v4l2h264dec ! videoconvert"
  "$BIN" play --backend gst --video-decoder "$DEC" --video-sink "waylandsink fullscreen=true" "$@"
  code=$?
  ran=$(( $(date +%s) - start ))
  if [ "$ran" -ge 30 ]; then echo 0 > "$STATE"; else echo $((fails + 1)) > "$STATE"; fi
  echo "tapkvm-viewer-kiosk: hardware player stopped after ${ran}s (exit $code)"
else
  echo "tapkvm-viewer-kiosk: software viewer (hardware player unavailable or failed $fails times)"
  "$BIN" play --fullscreen "$@"
  code=$?
  ran=$(( $(date +%s) - start ))
  [ "$ran" -lt 600 ] || echo 0 > "$STATE"
  echo "tapkvm-viewer-kiosk: software viewer stopped after ${ran}s (exit $code)"
fi
exit "$code"
EOF
  v "mkdir -p ~/.config/systemd/user ~/.config/autostart && cat > ~/.config/systemd/user/$UNIT" <<EOF
[Unit]
Description=TapKVM full-screen viewer
# Never give up restarting: a screen on a wall has nobody to start it again.
StartLimitIntervalSec=0

[Service]
ExecStart=$KIOSK_BIN${SERVER:+ $SERVER}
Restart=always
RestartSec=3
EOF
  # Started by the desktop (so at boot with automatic login), which hands its
  # display to the service; systemd keeps it running from then on.
  v "cat > ~/.config/autostart/tapkvm.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=TapKVM full-screen viewer
Exec=sh -c 'systemctl --user import-environment WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE; systemctl --user restart $UNIT'
Terminal=false
X-GNOME-Autostart-enabled=true
EOF
  v "$USERCTL daemon-reload"
  # Start it now if a desktop is running (the display's name is read from the session's folder).
  if v 'ls /run/user/$(id -u)/wayland-? >/dev/null 2>&1'; then
    v 'export XDG_RUNTIME_DIR=/run/user/$(id -u); export WAYLAND_DISPLAY=$(basename "$(ls /run/user/$(id -u)/wayland-? | head -1)"); pkill -u "$(id -u)" -x tapkvm-client 2>/dev/null; rm -f "$XDG_RUNTIME_DIR/tapkvm-viewer-kiosk.fails"; systemctl --user import-environment WAYLAND_DISPLAY; systemctl --user restart '"$UNIT"
    sleep 8
    say "full-screen viewer: $(v "$USERCTL is-active $UNIT") ($(v "pgrep -x gst-launch-1.0 >/dev/null && echo 'hardware player' || echo 'software viewer, or still starting'"))"
  else
    say "full-screen viewer installed; it starts when the desktop does"
  fi
  v 'grep -rqs "^autologin-user=" /etc/lightdm /etc/gdm3 /etc/sddm.conf* 2>/dev/null' || echo "note: no automatic login found on $VIEWER; the viewer starts after someone logs in to the desktop" >&2
elif [ "$AUTOSTART" = 1 ]; then
  EXEC="$BIN"
  [ "$FULLSCREEN" = 0 ] || EXEC="$BIN play --fullscreen"
  v "mkdir -p ~/.config/autostart && cat > ~/.config/autostart/tapkvm.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=TapKVM
Exec=$EXEC
Terminal=false
X-GNOME-Autostart-enabled=true
EOF
  say "starts with the desktop of $(v whoami)$( [ "$FULLSCREEN" = 0 ] || echo ', full-screen')"
else
  v "rm -f ~/.config/autostart/tapkvm.desktop"
fi
if [ "$KIOSK" = 0 ]; then
  v "$USERCTL disable --now $UNIT 2>/dev/null; rm -f ~/.config/systemd/user/$UNIT; sudo -n rm -f $KIOSK_BIN" || true
fi

# ---- does a picture arrive?
if v "$BIN servers 2>/dev/null" | grep -q .; then
  SUM=$(v "cd /tmp && $BIN record ${SERVER:+$SERVER} --video /tmp/tapkvm-check.h264 --duration 6 --summary-json --quiet 2>/dev/null; rm -f /tmp/tapkvm-check.h264" || true)
  if command -v jq >/dev/null && jq -e '.video_frames > 0' >/dev/null 2>&1 <<<"$SUM"; then
    say "picture arrives: $(jq -r '"\(.video_frames) frames in \(.seconds | floor) s, \(.resolutions | join(", "))"' <<<"$SUM")"
  else
    echo "warning: signed in, but no picture arrived in 6 s (is a source plugged in to the box?)" >&2
  fi
fi
if [ "$KIOSK" = 1 ]; then echo "done: $VIEWER plays the box full-screen whenever its desktop runs."
else echo "done: on $VIEWER, open TapKVM from the menu$( [ "$AUTOSTART" = 0 ] || echo ' (it also opens when the desktop starts)')."; fi
