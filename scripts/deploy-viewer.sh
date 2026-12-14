#!/usr/bin/env bash
# Commands in single quotes run on the viewer over SSH and expand there.
# shellcheck disable=SC2016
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
#                        (default: the newest in dist/release/, else the build in
#                        dist/prod/bin/<platform>/tapkvm-viewer).
#   --uninstall          Remove the viewer, its menu entry and its autostart.
#                        The saved sign-in stays (~/.config/tapkvm on the viewer);
#                        revoke the device on the box under Devices.
#
# What it does on the viewer (D131):
#   * Debian, Ubuntu, Raspberry Pi OS, with a release that has the package:
#     installs tapkvm-viewer_<version>_<arch>.deb with apt (the program is
#     then /usr/bin/tapkvm-viewer, with its menu entry and the full-screen
#     launcher tapkvm-viewer-kiosk; apt adds the libraries it needs).
#   * Anywhere else, or from a build folder: copies the program to
#     /usr/local/bin/tapkvm-client with the same menu entry and launcher
#     (packaging/viewer/), and installs no packages unless --kiosk needs
#     gst-launch-1.0.
# It changes one system setting, with --kiosk only: Wi-Fi power saving is
# turned off (NetworkManager), as the box's installer does on the box; it
# stalled the picture for seconds on a Pi 3B. Needs key-based SSH and sudo there.
# --kiosk turns on a service of the login user (tapkvm-viewer.service;
# `tapkvm-viewer-kiosk status` on the viewer shows which player runs and why).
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
    -h|--help) sed -n '2,45p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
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

MENU=/usr/local/share/applications/tapkvm.desktop
UNIT=tapkvm-viewer.service
# The desktop's own session, for commands sent over SSH: its bus and, when a
# desktop is running, its display.
SESSION='export XDG_RUNTIME_DIR=/run/user/$(id -u); W=$(ls "$XDG_RUNTIME_DIR"/wayland-? 2>/dev/null | head -1); [ -z "$W" ] || export WAYLAND_DISPLAY=$(basename "$W");'
# The launcher, wherever this or an earlier run put it.
KIOSK_CMD='K=$(command -v tapkvm-viewer-kiosk || echo /usr/local/bin/tapkvm-viewer-kiosk);'

if [ "$UNINSTALL" = 1 ]; then
  say "removing the viewer from $VIEWER"
  v "$SESSION $KIOSK_CMD"' [ ! -x "$K" ] || "$K" disable >/dev/null 2>&1; rm -f ~/.config/autostart/tapkvm.desktop; if dpkg -s tapkvm-viewer >/dev/null 2>&1; then sudo -n apt-get purge -y -q tapkvm-viewer >/dev/null; fi; sudo -n rm -f /usr/local/bin/tapkvm-client /usr/local/bin/tapkvm-viewer-kiosk /etc/NetworkManager/conf.d/tapkvm-viewer-wifi-powersave.conf '"$MENU"
  echo "removed. The saved sign-in is still in ~/.config/tapkvm on the viewer; revoke the device on the box under Devices."
  exit 0
fi

# ---- which build
ARCH=$(v uname -m)
case "$ARCH" in
  aarch64) REL=aarch64; DEBARCH=arm64 ;;
  armv7l) REL=armv7; DEBARCH=armhf ;;
  x86_64) REL=x86_64; DEBARCH=amd64 ;;
  armv6l) die "$VIEWER is an ARMv6 board (Pi Zero W, Pi 1): too slow for the desktop viewer; use the tapkvm-client .deb and its TV service (docs/CLIENT.md)" ;;
  *) die "$VIEWER: no desktop viewer is built for $ARCH (docs/PLATFORMS.md)" ;;
esac
GLIBC=$(v "ldd --version 2>/dev/null | head -1 | grep -o '[0-9]*\.[0-9]*\$'" || true)

WORK=$(mktemp -d); trap 'rm -rf "$WORK"' EXIT
[ -n "$RELEASE" ] || RELEASE=$(find dist/release -mindepth 1 -maxdepth 1 -type d 2>/dev/null | sort -V | tail -1)
sha_ok() { (cd "$RELEASE" && grep " $(basename "$1")\$" SHA256SUMS | sha256sum --quiet -c -) || die "$1 does not match $RELEASE/SHA256SUMS"; }
DEB=$(find "${RELEASE:-/nonexistent}" -maxdepth 1 -name "tapkvm-viewer_*_$DEBARCH.deb" 2>/dev/null | head -1)
PKG=$(find "${RELEASE:-/nonexistent}" -maxdepth 1 -name "tapkvm-viewer-*-linux-$REL.tar.gz" 2>/dev/null | head -1)
# The viewer must be able to run what is installed: the C library it was built against.
needs_glibc() { LC_ALL=C grep -ao 'GLIBC_[0-9][0-9.]*' "$1" | sort -uV | tail -1 | cut -d_ -f2; }
check_glibc() { # check_glibc <program file>
  local need; need=$(needs_glibc "$1")
  [ -z "$GLIBC" ] || [ -z "$need" ] || [ "$(printf '%s\n%s\n' "$GLIBC" "$need" | sort -V | head -1)" = "$need" ] \
    || die "$VIEWER has glibc $GLIBC; this viewer build needs $need or newer"
}

# ---- install
if [ -n "$DEB" ] && v "command -v apt-get >/dev/null"; then
  # A release package: checked against the release's own list, installed by apt.
  sha_ok "$DEB"
  dpkg-deb --fsys-tarfile "$DEB" | tar -xO ./usr/bin/tapkvm-viewer > "$WORK/tapkvm-viewer" && check_glibc "$WORK/tapkvm-viewer"
  say "viewer package for $ARCH: $DEB"
  v "cat > /tmp/tapkvm-viewer.deb" < "$DEB"
  v "sudo -n env DEBIAN_FRONTEND=noninteractive apt-get install -y -q /tmp/tapkvm-viewer.deb >/tmp/tapkvm-viewer-apt.log 2>&1; r=\$?; rm -f /tmp/tapkvm-viewer.deb; [ \$r = 0 ] || { tail -15 /tmp/tapkvm-viewer-apt.log; exit 1; }" \
    || die "apt could not install the viewer package on $VIEWER"
  # What an earlier run of this script copied by hand is replaced by the package.
  v "sudo -n rm -f /usr/local/bin/tapkvm-client /usr/local/bin/tapkvm-viewer-kiosk $MENU"
  BIN=/usr/bin/tapkvm-viewer
else
  if [ -n "$PKG" ]; then
    sha_ok "$PKG"
    tar -xzf "$PKG" -C "$WORK" --strip-components=1
    FROM="$PKG"
  elif [ -x "dist/prod/bin/linux-$REL/tapkvm-viewer" ]; then   # scripts/lib/dist.sh
    cp "dist/prod/bin/linux-$REL/tapkvm-viewer" "$WORK/tapkvm-client"
    FROM="dist/prod/bin/linux-$REL"
  else
    die "no viewer for $ARCH: build one first (scripts/build-all.sh pi-3, or scripts/release.sh build)"
  fi
  check_glibc "$WORK/tapkvm-client"
  say "viewer for $ARCH from $FROM"
  BIN=/usr/local/bin/tapkvm-client
  v "cat > /tmp/tapkvm-client.new" < "$WORK/tapkvm-client"
  v "sudo -n install -m 0755 /tmp/tapkvm-client.new $BIN && rm -f /tmp/tapkvm-client.new"
  v "cat > /tmp/tapkvm-viewer-kiosk.new" < packaging/viewer/tapkvm-viewer-kiosk
  v "sudo -n install -m 0755 /tmp/tapkvm-viewer-kiosk.new /usr/local/bin/tapkvm-viewer-kiosk && rm -f /tmp/tapkvm-viewer-kiosk.new"
  sed "s|@BIN@|$BIN|" packaging/viewer/tapkvm.desktop | v "sudo -n install -d /usr/local/share/applications && sudo -n tee $MENU >/dev/null"
  # The menu icon (D133).
  v "sudo -n install -d /usr/local/share/icons/hicolor/scalable/apps && sudo -n tee /usr/local/share/icons/hicolor/scalable/apps/tapkvm.svg >/dev/null" < crates/tapkvm-server/web/logo.svg
  v "sudo -n install -d /usr/local/share/icons/hicolor/192x192/apps && sudo -n tee /usr/local/share/icons/hicolor/192x192/apps/tapkvm.png >/dev/null" < crates/tapkvm-server/web/icon-192.png
fi
VERSION=$(v "$BIN --version") || die "the viewer does not start on $VIEWER: $(v "ldd $BIN 2>&1 | grep 'not found'" | tr '\n' ' ')"
say "installed: $VERSION ($BIN), menu entry TapKVM"
MISSING=$(v "ldd $BIN 2>/dev/null | grep 'not found'" || true)
[ -z "$MISSING" ] || die "libraries missing on $VIEWER: $MISSING"

# ---- sign in to a box
if [ -n "$BOX" ]; then
  b() { "${SSH[@]}" "$BOX" "$@"; }
  b sudo -n true 2>/dev/null || die "cannot reach $BOX with an SSH key and sudo"
  [ -n "$SERVER" ] || SERVER="${BOX#*@}"
  [ -n "$NAME" ] || NAME=$(v hostname)
  if v "$BIN servers 2>/dev/null" | grep -qF "$SERVER"; then
    say "already signed in to $SERVER: kept (forget it on the viewer to sign in again: $(basename "$BIN") forget $SERVER)"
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
case "$SERVER" in *[!A-Za-z0-9.:_-]*) die "--server '$SERVER' is not an address" ;; esac

# ---- how it starts
if [ "$KIOSK" = 1 ]; then
  # A screen that only shows the box: packaging/viewer/tapkvm-viewer-kiosk does the work.
  if ! v "command -v gst-launch-1.0 >/dev/null"; then
    say "installing gstreamer1.0-tools (the hardware player needs gst-launch-1.0)"
    v 'if command -v apt-get >/dev/null; then sudo -n env DEBIAN_FRONTEND=noninteractive apt-get install -y -q gstreamer1.0-tools >/dev/null
       elif command -v dnf >/dev/null; then sudo -n dnf install -y -q gstreamer1 >/dev/null
       elif command -v pacman >/dev/null; then sudo -n pacman -S --noconfirm --needed gstreamer >/dev/null
       else exit 1; fi' || echo "warning: could not install it; the screen will use the software viewer" >&2
  fi
  # Wi-Fi power saving makes the radio sleep between packets: on small boards
  # the stream stalled for seconds and the box dropped the screen as silent.
  if v 'command -v nmcli >/dev/null && [ -d /etc/NetworkManager/conf.d ]'; then
    v "sudo -n tee /etc/NetworkManager/conf.d/tapkvm-viewer-wifi-powersave.conf >/dev/null" < deploy/nm-wifi-powersave.conf
    v 'nmcli -t -f NAME,TYPE connection show --active | sed -n "s/:802-11-wireless\$//p" | while IFS= read -r c; do sudo -n nmcli connection modify "$c" 802-11-wireless.powersave 2; done' || true
    say "Wi-Fi power saving: off (from the next Wi-Fi reconnect or restart)"
  fi
  # A viewer window left open by an earlier autostart would cover the screen.
  v "$SESSION $KIOSK_CMD"' pkill -u "$(id -u)" -x tapkvm-client 2>/dev/null; pkill -u "$(id -u)" -x tapkvm-viewer 2>/dev/null; "$K" enable '"$SERVER" \
    || die "could not turn the full-screen viewer on (is $VIEWER's desktop user the SSH user?)"
  if v 'ls /run/user/$(id -u)/wayland-? >/dev/null 2>&1'; then
    sleep 8
    say "full-screen viewer: $(v "$SESSION $KIOSK_CMD"' "$K" status' | tr '\n' ' ')"
  else
    say "full-screen viewer installed; it starts when the desktop does"
  fi
  v 'grep -rqs "^autologin-user=" /etc/lightdm /etc/gdm3 /etc/sddm.conf* 2>/dev/null' || echo "note: no automatic login found on $VIEWER; the viewer starts after someone logs in to the desktop" >&2
else
  # Not (or no longer) a full-screen screen.
  v "$SESSION $KIOSK_CMD"' if [ -f ~/.config/systemd/user/'"$UNIT"' ] && [ -x "$K" ]; then "$K" disable >/dev/null 2>&1; fi; rm -f ~/.config/autostart/tapkvm.desktop' || true
  if [ "$AUTOSTART" = 1 ]; then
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
  fi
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
