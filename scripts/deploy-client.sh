#!/usr/bin/env bash
# Commands in single quotes run on the client computer over SSH and expand there.
# shellcheck disable=SC2016
# Install the TapKVM client on a computer over SSH: a Raspberry Pi 3B and up
# with a desktop, or any Linux PC (docs/PLATFORMS.md, docs/CLIENT.md).
#
#   scripts/deploy-client.sh <user>@<computer> [options]
#
#   --kiosk [SERVER]     A screen that only shows the box: the client plays it
#                        full screen when the desktop starts (so at boot, with
#                        automatic login), and is started again within seconds
#                        if it crashes. Add and sign in to the box in the
#                        client's window first (Add server); SERVER is needed
#                        only when several boxes are saved. Also turns
#                        Wi-Fi power saving off (NetworkManager).
#   --autostart          Open the client window when the desktop starts.
#   --fullscreen         With --autostart: open it full screen, playing.
#   --release <dir>      Take the client from this release folder (default:
#                        the newest client in dist/release/, else the build in
#                        dist/prod/bin/<platform>/tapkvm-client).
#   --uninstall          Remove the client, its menu entry and its start at
#                        login. The saved boxes and sign-ins stay
#                        (~/.config/tapkvm); revoke the device on the box
#                        (Clients & users, Devices).
#
# What it does on the computer (D131, D144):
#   * Debian, Ubuntu, Raspberry Pi OS, with a release that has the package:
#     installs tapkvm-client_<version>_<arch>.deb with apt (the program is
#     then /usr/bin/tapkvm-client, with its menu entry and the full-screen
#     launcher tapkvm-client-kiosk; apt adds the libraries it needs, and the
#     package takes the place of 1.0.14's tapkvm-viewer).
#   * Anywhere else, or from a build folder: copies the program to
#     /usr/local/bin/tapkvm-client with the same menu entry and launcher
#     (packaging/client/).
# It changes one system setting, with --kiosk only: Wi-Fi power saving is
# turned off (NetworkManager), as the box's installer does on the box; it
# stalled the picture for seconds on a Pi 3B. Needs key-based SSH and sudo
# there. Safe to run again: it replaces the program and keeps the settings.
set -euo pipefail
cd "$(dirname "$0")/.."

die() { echo "error: $*" >&2; exit 1; }
say() { echo "==> $*"; }

HOST="" SERVER="" AUTOSTART=0 FULLSCREEN=0 KIOSK=0 RELEASE="" UNINSTALL=0
while [ $# -gt 0 ]; do
  case "$1" in
    --kiosk) KIOSK=1; shift
             if [ $# -gt 0 ] && [ "${1#-}" = "$1" ] && [ "${1#*@}" = "$1" ]; then SERVER="$1"; shift; fi ;;
    --autostart) AUTOSTART=1; shift ;;
    --fullscreen) FULLSCREEN=1; shift ;;
    --release) RELEASE="${2:-}"; shift 2 ;;
    --uninstall) UNINSTALL=1; shift ;;
    -h|--help) sed -n '4,38p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) die "unknown option $1 (see --help)" ;;
    *) [ -z "$HOST" ] || die "one computer at a time"; HOST="$1"; shift ;;
  esac
done
[ -n "$HOST" ] || die "usage: scripts/deploy-client.sh <user>@<computer> [--kiosk [SERVER]] [--autostart] (see --help)"
[ "$FULLSCREEN" = 0 ] || [ "$AUTOSTART" = 1 ] || die "--fullscreen goes with --autostart"
[ "$KIOSK" = 0 ] || [ "$AUTOSTART$FULLSCREEN" = 00 ] || die "--kiosk replaces --autostart and --fullscreen"
case "$SERVER" in *[!A-Za-z0-9.:_-]*) die "--kiosk '$SERVER' is not an address" ;; esac

SSH=(ssh -o BatchMode=yes -o ConnectTimeout=15)
v() { "${SSH[@]}" "$HOST" "$@"; }
v true 2>/dev/null || die "cannot reach $HOST with an SSH key (install one first: ssh-copy-id $HOST)"
v sudo -n true 2>/dev/null || die "$HOST: sudo asks for a password; this script needs sudo without one"

MENU=/usr/local/share/applications/tapkvm.desktop
# The desktop's own session, for commands sent over SSH: its bus and, when a
# desktop is running, its display.
SESSION='export XDG_RUNTIME_DIR=/run/user/$(id -u); W=$(ls "$XDG_RUNTIME_DIR"/wayland-? 2>/dev/null | head -1); [ -z "$W" ] || export WAYLAND_DISPLAY=$(basename "$W");'
# The launcher, wherever this or an earlier run (or 1.0.14) put it.
KIOSK_CMD='K=$(command -v tapkvm-client-kiosk || command -v tapkvm-viewer-kiosk || echo /usr/local/bin/tapkvm-client-kiosk);'
# What 1.0.14 or an earlier run of this script copied by hand.
OLD_FILES="/usr/local/bin/tapkvm-client /usr/local/bin/tapkvm-client-kiosk /usr/local/bin/tapkvm-viewer-kiosk"

if [ "$UNINSTALL" = 1 ]; then
  say "removing the client from $HOST"
  v "$SESSION $KIOSK_CMD"' [ ! -x "$K" ] || "$K" disable >/dev/null 2>&1; rm -f ~/.config/autostart/tapkvm.desktop
     for p in tapkvm-client tapkvm-viewer; do if dpkg -s "$p" >/dev/null 2>&1; then sudo -n apt-get purge -y -q "$p" >/dev/null; fi; done
     sudo -n rm -f '"$OLD_FILES"' /etc/NetworkManager/conf.d/tapkvm-viewer-wifi-powersave.conf '"$MENU"
  echo "removed. The saved boxes are still in ~/.config/tapkvm on $HOST; revoke the device on the box (Clients & users, Devices)."
  exit 0
fi

# ---- which build
ARCH=$(v uname -m)
case "$ARCH" in
  aarch64) REL=aarch64; DEBARCH=arm64 ;;
  armv7l) REL=armv7; DEBARCH=armhf ;;
  x86_64) REL=x86_64; DEBARCH=amd64 ;;
  armv6l) die "$HOST is an ARMv6 board (Pi Zero W, Pi 1): the window client does not run there. Install the package tapkvm-player on it (D194, docs/CLIENT.md)" ;;
  *) die "$HOST: no client is built for $ARCH (docs/PLATFORMS.md)" ;;
esac
GLIBC=$(v "ldd --version 2>/dev/null | head -1 | grep -o '[0-9]*\.[0-9]*\$'" || true)

WORK=$(mktemp -d); trap 'rm -rf "$WORK"' EXIT
# client-<version>, or a joint release up to 1.3.0; a server release has no client (D190).
newest_client_release() {
  { find dist/release -mindepth 1 -maxdepth 1 -type d 2>/dev/null || true; } \
    | sed -nE 's,^dist/release/((client-)?([0-9].*))$,\3 \1,p' | sort -V | tail -1 | sed -nE 's,^[^ ]+ ,dist/release/,p'
}
[ -n "$RELEASE" ] || RELEASE=$(newest_client_release)
sha_ok() { (cd "$RELEASE" && grep " $(basename "$1")\$" SHA256SUMS | sha256sum --quiet -c -) || die "$1 does not match $RELEASE/SHA256SUMS"; }
DEB=$(find "${RELEASE:-/nonexistent}" -maxdepth 1 -name "tapkvm-client_*_$DEBARCH.deb" 2>/dev/null | head -1 || true)
PKG=$(find "${RELEASE:-/nonexistent}" -maxdepth 1 -name "tapkvm-client-*-linux-$REL.tar.gz" 2>/dev/null | head -1 || true)
# The computer must be able to run what is installed: the C library it was built against.
needs_glibc() { LC_ALL=C grep -ao 'GLIBC_[0-9][0-9.]*' "$1" | sort -uV | tail -1 | cut -d_ -f2; }
check_glibc() { # check_glibc <program file>
  local need; need=$(needs_glibc "$1")
  [ -z "$GLIBC" ] || [ -z "$need" ] || [ "$(printf '%s\n%s\n' "$GLIBC" "$need" | sort -V | head -1)" = "$need" ] \
    || die "$HOST has glibc $GLIBC; this client build needs $need or newer"
}

# ---- install
if [ -n "$DEB" ] && v "command -v apt-get >/dev/null"; then
  # A release package: checked against the release's own list, installed by apt.
  sha_ok "$DEB"
  dpkg-deb --fsys-tarfile "$DEB" | tar -xO ./usr/bin/tapkvm-client > "$WORK/tapkvm-client" && check_glibc "$WORK/tapkvm-client"
  say "client package for $ARCH: $DEB"
  v "cat > /tmp/tapkvm-client.deb" < "$DEB"
  v "sudo -n env DEBIAN_FRONTEND=noninteractive apt-get install -y -q /tmp/tapkvm-client.deb >/tmp/tapkvm-client-apt.log 2>&1; r=\$?; rm -f /tmp/tapkvm-client.deb; [ \$r = 0 ] || { tail -15 /tmp/tapkvm-client-apt.log; exit 1; }" \
    || die "apt could not install the client package on $HOST"
  v "sudo -n rm -f $OLD_FILES $MENU"
  BIN=/usr/bin/tapkvm-client
else
  if [ -n "$PKG" ]; then
    sha_ok "$PKG"
    tar -xzf "$PKG" -C "$WORK" --strip-components=1
    FROM="$PKG"
  elif [ -x "dist/prod/bin/linux-$REL/tapkvm-client" ]; then   # scripts/lib/dist.sh
    cp "dist/prod/bin/linux-$REL/tapkvm-client" "$WORK/tapkvm-client"
    FROM="dist/prod/bin/linux-$REL"
  else
    die "no client for $ARCH: build one first (scripts/build-all.sh pi-3, or scripts/release.sh build client)"
  fi
  check_glibc "$WORK/tapkvm-client"
  say "client for $ARCH from $FROM"
  BIN=/usr/local/bin/tapkvm-client
  v "cat > /tmp/tapkvm-client.new" < "$WORK/tapkvm-client"
  v "sudo -n install -m 0755 /tmp/tapkvm-client.new $BIN && rm -f /tmp/tapkvm-client.new"
  v "cat > /tmp/tapkvm-client-kiosk.new" < packaging/client/tapkvm-client-kiosk
  v "sudo -n install -m 0755 /tmp/tapkvm-client-kiosk.new /usr/local/bin/tapkvm-client-kiosk && rm -f /tmp/tapkvm-client-kiosk.new"
  # 1.0.14's launcher name, which screens set up then still start.
  v "sudo -n ln -sf tapkvm-client-kiosk /usr/local/bin/tapkvm-viewer-kiosk"
  sed "s|@BIN@|$BIN|" packaging/client/tapkvm.desktop | v "sudo -n install -d /usr/local/share/applications && sudo -n tee $MENU >/dev/null"
  # The menu icon (D133).
  v "sudo -n install -d /usr/local/share/icons/hicolor/scalable/apps && sudo -n tee /usr/local/share/icons/hicolor/scalable/apps/tapkvm.svg >/dev/null" < crates/tapkvm-server/web/logo.svg
  v "sudo -n install -d /usr/local/share/icons/hicolor/192x192/apps && sudo -n tee /usr/local/share/icons/hicolor/192x192/apps/tapkvm.png >/dev/null" < crates/tapkvm-server/web/icon-192.png
fi
VERSION=$(v "$BIN --version") || die "the client does not start on $HOST: $(v "ldd $BIN 2>&1 | grep 'not found'" | tr '\n' ' ')"
say "installed: $VERSION ($BIN), menu entry TapKVM"
MISSING=$(v "ldd $BIN 2>/dev/null | grep 'not found'" || true)
[ -z "$MISSING" ] || die "libraries missing on $HOST: $MISSING"
SAVED=$(v 'grep -c "^\[\[servers\]\]" ~/.config/tapkvm/client.toml 2>/dev/null' || true)

# ---- how it starts
if [ "$KIOSK" = 1 ]; then
  [ "${SAVED:-0}" -gt 0 ] || die "no box is saved on $HOST yet: open TapKVM there, Add server, then run this again"
  # Wi-Fi power saving makes the radio sleep between packets: on small boards
  # the stream stalled for seconds and the box dropped the screen as silent.
  if v 'command -v nmcli >/dev/null && [ -d /etc/NetworkManager/conf.d ]'; then
    v "sudo -n tee /etc/NetworkManager/conf.d/tapkvm-viewer-wifi-powersave.conf >/dev/null" < deploy/nm-wifi-powersave.conf
    v 'nmcli -t -f NAME,TYPE connection show --active | sed -n "s/:802-11-wireless\$//p" | while IFS= read -r c; do sudo -n nmcli connection modify "$c" 802-11-wireless.powersave 2; done' || true
    say "Wi-Fi power saving: off (from the next Wi-Fi reconnect or restart)"
  fi
  # 1.0.14's choice of player: there is one player now, the client (D144).
  v 'for f in ~/.config/tapkvm/kiosk.env ~/.config/tapkvm/viewer-kiosk.env; do [ ! -f "$f" ] || sed -i "/^TAPKVM_KIOSK_PLAYER=/d" "$f"; done'
  # A client window left open by an earlier autostart would cover the screen.
  v "$SESSION $KIOSK_CMD"' pkill -u "$(id -u)" -x tapkvm-client 2>/dev/null; pkill -u "$(id -u)" -x tapkvm-viewer 2>/dev/null; "$K" enable '"$SERVER" \
    || die "could not turn the full-screen screen on (is $HOST's desktop user the SSH user?)"
  if v 'ls /run/user/$(id -u)/wayland-? >/dev/null 2>&1'; then
    sleep 8
    say "full-screen screen: $(v "$SESSION $KIOSK_CMD"' "$K" status' | tr '\n' ' ')"
  else
    say "full-screen screen on; it starts when the desktop does"
  fi
  v 'grep -rqs "^autologin-user=" /etc/lightdm /etc/gdm3 /etc/sddm.conf* 2>/dev/null' || echo "note: no automatic login found on $HOST; the screen starts after someone logs in to the desktop" >&2
else
  # Not (or no longer) a full-screen screen.
  v "$SESSION $KIOSK_CMD"' if [ -x "$K" ] && [ "$("$K" status 2>/dev/null | head -1)" = on ]; then "$K" disable >/dev/null 2>&1; fi; rm -f ~/.config/autostart/tapkvm.desktop' || true
  if [ "$AUTOSTART" = 1 ]; then
    EXEC="$BIN"
    [ "$FULLSCREEN" = 0 ] || EXEC="$BIN --fullscreen"
    v "mkdir -p ~/.config/autostart && cat > ~/.config/autostart/tapkvm.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=TapKVM
Exec=$EXEC
Terminal=false
X-GNOME-Autostart-enabled=true
EOF
    say "starts with the desktop of $(v whoami)$( [ "$FULLSCREEN" = 0 ] || echo ', full screen')"
  fi
fi

if [ "$KIOSK" = 1 ]; then echo "done: $HOST plays the box full screen whenever its desktop runs."
elif [ "${SAVED:-0}" -gt 0 ]; then echo "done: on $HOST, open TapKVM from the menu$( [ "$AUTOSTART" = 0 ] || echo ' (it also opens when the desktop starts)')."
else echo "done: on $HOST, open TapKVM from the menu and add the box (Add server, with a pairing code from the box's Clients & users page, Add a client)."; fi
