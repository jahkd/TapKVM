#!/usr/bin/env bash
# Upgrade test of the client (D144, D152), run INSIDE a clean container by
# scripts/test-distros.sh: the previous release's client, installed and set up
# as on a Raspberry Pi screen, becomes this release's tapkvm-client.
#   usage (in container): test-client-upgrade.sh deb|rpm ARCH
#   /prev  the previous release's files: its tapkvm-viewer package and tarball
#          (1.0.14 and before), or its tapkvm-client package (1.0.15 and later)
#   /pkgs  this build's packages
#   /new-client  this build's x86-64 client program (what the box offers)
#   /box   the stand-in box (crates/tapkvm-client/tests/stand_in_box.rs)
#   TAPKVM_EXPECT_VERSION  this build's version
# From a release with a tapkvm-viewer package (1.0.14 and before), steps:
#  1. the old viewer package installed; a trusted box added with it; its
#     full-screen screen turned on at login (with the hardware player chosen)
#  2. the old viewer's own updater finds the new version on the box and, as a
#     package install, says to update with the package manager
#  3. the new tapkvm-client package installed by the package manager: it
#     takes the old package's place, and the settings, the trusted box and the
#     full-screen screen's start at login are kept and still work
#  4. a copy of the old viewer installed by hand updates itself from the box
#     to the new client, keeping its settings
#  5. the new package removed: its files go, the user's settings stay
#  6. the previous release's headless tapkvm-client (the TV box service)
#     upgraded to the new client: the service and its account are retired
# From a release with a tapkvm-client package (1.0.15 and later, D152): its
# client set up as a Pi screen (a saved, trusted box; full screen at login),
# upgraded by the package manager: the version goes up, the settings and the
# start at login are kept byte for byte and still play the saved box, the old
# names still run the new client, and removing it keeps the settings. (Its
# updater is in the window since 1.0.15, so there is no headless self-update
# to test.) The previous release must be older than this build.
# Where this system's C library is too old for the new client, the package
# manager must refuse it (and the old viewer must not have been installable).
set -euo pipefail
KIND=$1 ARCH=$2
V=${TAPKVM_EXPECT_VERSION:?the version to expect}
export DEBIAN_FRONTEND=noninteractive TAPKVM_UPDATE_FROM_GITHUB=0
fail() { echo "FAIL: $*" >&2; exit 1; }
# The first file a pattern names, or nothing.
first() { [ -e "$1" ] && echo "$1" || true; }
case "$KIND" in
  deb)
    OLD=$(first /prev/tapkvm-viewer_*_"$ARCH".deb)
    OLDCLI=$(first /prev/tapkvm-client_*_"$ARCH".deb)
    pkg_version() { dpkg-deb -f "$1" Version; }
    NEW=$(first /pkgs/tapkvm-client_*_"$ARCH".deb)
    pm_install() { apt-get install -y -qq --no-install-recommends "$@"; }
    pm_remove() { apt-get purge -y -qq "$@"; }
    installed() { dpkg-query -W -f '${Status}' "$1" 2>/dev/null | grep -q '^install ok installed$'; }
    PM=apt
    need_glibc() { dpkg-deb -f "$1" Depends | sed -n 's/.*libc6 (>= \([0-9.]*\)).*/\1/p'; } ;;
  rpm)
    OLD=$(first /prev/tapkvm-viewer-*."$ARCH".rpm)
    OLDCLI=$(first /prev/tapkvm-client-[0-9]*."$ARCH".rpm)
    pkg_version() { rpm -qp --qf '%{VERSION}' "$1" 2>/dev/null; }
    NEW=$(first /pkgs/tapkvm-client-[0-9]*."$ARCH".rpm)
    pm_install() { dnf -y install "$@"; }
    pm_remove() { dnf -q -y remove "$@"; }
    installed() { rpm -q "$1" >/dev/null 2>&1; }
    PM=dnf
    need_glibc() { rpm -qp --requires "$1" 2>/dev/null | sed -n 's/^glibc >= \([0-9.]*\).*/\1/p' | sed -n 1p; } ;;
  *) fail "usage: test-client-upgrade.sh deb|rpm ARCH" ;;
esac
[ -n "$NEW" ] || fail "no tapkvm-client package in /pkgs"
# Which client the previous release had: the viewer (1.0.14 and before), else tapkvm-client.
if [ -n "$OLD" ]; then
  MODE=viewer
  OLDTAR=$(first /prev/tapkvm-viewer-*-linux-x86_64.tar.gz)
  [ -n "$OLDTAR" ] || fail "no previous tapkvm-viewer-*-linux-x86_64.tar.gz in /prev"
  [ -x /new-client ] || fail "no new client program at /new-client"
elif [ -n "$OLDCLI" ]; then
  MODE=client OLD=$OLDCLI
  oldv=$(pkg_version "$OLD")
  [ "$(printf '%s\n%s\n' "${oldv%%[-~]*}" "$V" | sort -V | sed -n 1p)" = "${oldv%%[-~]*}" ] && [ "${oldv%%[-~]*}" != "$V" ] \
    || fail "the previous release's client ($oldv) is not older than $V: nothing to upgrade from (scripts/lib/prev-release.sh picks an older release)"
else
  fail "no previous tapkvm-viewer or tapkvm-client package in /prev"
fi
echo "-- $(basename "$OLD") -> $(basename "$NEW")"
# A fresh container has no package lists: the libraries come from them.
if [ "$KIND" = deb ]; then apt-get update -qq > /tmp/update.log 2>&1 || { tail -20 /tmp/update.log; fail "apt-get update"; }; fi

# The new client needs this C library or newer; older systems must refuse it.
# Into a variable first: with pipefail, `ldd --version | head -1` ends the
# script (ldd is cut off by head and fails).
have=$(ldd --version 2>&1 || true); have=$(sed -n '1s/.* \([0-9]\+\.[0-9]\+\)$/\1/p' <<<"$have")
[ -n "$have" ] || fail "cannot tell this system's C library version"
need=$(need_glibc "$NEW")
[ -n "$need" ] || fail "$(basename "$NEW") names no C library version"
if [ "$(printf '%s\n%s\n' "$need" "$have" | sort -V | sed -n 1p)" != "$need" ]; then
  ! pm_install "$NEW" > /tmp/new.log 2>&1 || fail "installed on glibc $have, which is older than the $need it needs"
  ! pm_install "$OLD" > /tmp/old.log 2>&1 || fail "the previous release's client installed on glibc $have"
  echo "client upgrade test ($KIND): glibc $have is older than the $need the client needs: both packages refused, as they must be"
  exit 0
fi

# From 1.0.15 on: the previous tapkvm-client, set up as on a Pi screen, upgraded.
if [ "$MODE" = client ]; then
  pm_install "$OLD" > /tmp/old.log 2>&1 || { tail -30 /tmp/old.log; fail "installing the previous client"; }
  installed tapkvm-client || fail "the previous client is not installed"
  export HOME=/home/screen XDG_CONFIG_HOME=/home/screen/.config XDG_RUNTIME_DIR=/tmp/run-screen
  mkdir -p "$HOME" "$XDG_RUNTIME_DIR" /tmp/stub "$XDG_CONFIG_HOME/tapkvm"
  printf '#!/bin/sh\necho "systemctl $*" >> /tmp/stub/calls\nexit 0\n' > /tmp/stub/systemctl
  chmod +x /tmp/stub/systemctl
  # A saved, trusted box, as the window saves it (crates/tapkvm-client/src/config.rs).
  ADDR=box.test:8443
  printf '%s\n' 'default = "screen"' '' '[[servers]]' 'name = "screen"' "address = \"$ADDR\"" \
    "fingerprint = \"$(printf 'stand-in box' | sha256sum | cut -c1-64)\"" 'username = "screen"' 'token = "stand-in"' \
    > "$XDG_CONFIG_HOME/tapkvm/client.toml"
  PATH=/tmp/stub:$PATH tapkvm-client-kiosk enable "$ADDR" > /tmp/enable.log 2>&1 || { cat /tmp/enable.log; fail "turning on full screen at login with the previous client"; }
  SETTINGS=("$XDG_CONFIG_HOME/tapkvm/client.toml" "$XDG_CONFIG_HOME/tapkvm/kiosk.env"
            "$XDG_CONFIG_HOME/systemd/user/tapkvm-client.service" "$XDG_CONFIG_HOME/autostart/tapkvm.desktop")
  for f in "${SETTINGS[@]}"; do [ -s "$f" ] || fail "the previous client did not write $f"; done
  sha256sum "${SETTINGS[@]}" > /tmp/settings.sha256
  EXEC=$(sed -n 's/^ExecStart=//p' "$XDG_CONFIG_HOME/systemd/user/tapkvm-client.service")
  echo "   $oldv installed; box saved; full screen at login runs $EXEC"

  pm_install "$NEW" > /tmp/new.log 2>&1 || { tail -30 /tmp/new.log; fail "upgrading tapkvm-client $oldv to $V"; }
  installed tapkvm-client || fail "tapkvm-client is not installed after the upgrade"
  got=$(tapkvm-client --version); [ "${got##* }" = "$V" ] || fail "after the upgrade, tapkvm-client --version: $got"
  got=$(tapkvm-viewer --version 2>&1) && [ "${got##* }" = "$V" ] || fail "tapkvm-viewer (the old name) is not the new client: $got"
  sha256sum -c --quiet /tmp/settings.sha256 || fail "the upgrade changed the user's settings"
  [ -x "$EXEC" ] || fail "full screen at login runs $EXEC, which the upgrade removed"
  st=$(PATH=/tmp/stub:$PATH "$EXEC" status 2>&1 | sed -n 1p)
  [ "$st" = on ] || fail "full screen at login is not on after the upgrade: $st"
  # Played once (no display here, so the window can't open): the saved box, in the new client.
  out=$(timeout 20 env PATH="/tmp/stub:$PATH" TAPKVM_KIOSK_ONCE=1 "$EXEC" 2>&1) || true
  grep -q "plays $ADDR in /usr/bin/tapkvm-client" <<<"$out" || fail "full screen at login does not play the saved box in the new client: $out"
  echo "   $oldv -> $V by $PM: settings, saved box and full screen at login kept"

  pm_remove tapkvm-client > /tmp/rm.log 2>&1 || { tail -20 /tmp/rm.log; fail "removing tapkvm-client"; }
  for f in /usr/bin/tapkvm-client /usr/bin/tapkvm-client-kiosk /usr/bin/tapkvm-viewer /usr/bin/tapkvm-viewer-kiosk; do
    [ ! -e "$f" ] && [ ! -L "$f" ] || fail "$f left after removal"
  done
  sha256sum -c --quiet /tmp/settings.sha256 || fail "removal touched the user's settings"
  echo "   removed: its files gone, settings kept"
  echo "client upgrade test ($KIND $ARCH, from $oldv): PASSED"
  exit 0
fi

# 1. The old viewer, set up as on a Pi screen.
pm_install "$OLD" > /tmp/old.log 2>&1 || { tail -30 /tmp/old.log; fail "installing the previous viewer"; }
installed tapkvm-viewer || fail "the previous viewer is not installed"
oldv=$(tapkvm-viewer --version); oldv=${oldv##* }
export HOME=/home/screen XDG_CONFIG_HOME=/home/screen/.config XDG_RUNTIME_DIR=/tmp/run-screen
mkdir -p "$HOME" "$XDG_RUNTIME_DIR" /tmp/stub
# No user session in a container: systemctl only records what it was asked.
printf '#!/bin/sh\necho "systemctl $*" >> /tmp/stub/calls\nexit 0\n' > /tmp/stub/systemctl
chmod +x /tmp/stub/systemctl
NEWBIN=/tmp/new-client
cp /new-client "$NEWBIN"
mkfifo /tmp/box.in
/box --serve "$NEWBIN" "$V" < /tmp/box.in > /tmp/box.out & BOX=$!
exec 3> /tmp/box.in
for _ in $(seq 100); do [ -s /tmp/box.out ] && break; sleep 0.1; done
read -r ADDR FP < /tmp/box.out || fail "the stand-in box did not start"
tapkvm-viewer add "$ADDR" --fingerprint "$FP" --user screen --password stand-in > /tmp/add.log 2>&1 || { cat /tmp/add.log; fail "the old viewer adding the box"; }
PATH=/tmp/stub:$PATH tapkvm-viewer-kiosk enable "$ADDR" > /tmp/enable.log 2>&1 || { cat /tmp/enable.log; fail "turning on the old full-screen screen"; }
echo "TAPKVM_KIOSK_PLAYER=hardware" >> "$XDG_CONFIG_HOME/tapkvm/viewer-kiosk.env"
SETTINGS=("$XDG_CONFIG_HOME/tapkvm/client.toml" "$XDG_CONFIG_HOME/tapkvm/viewer-kiosk.env"
          "$XDG_CONFIG_HOME/systemd/user/tapkvm-viewer.service" "$XDG_CONFIG_HOME/autostart/tapkvm.desktop")
for f in "${SETTINGS[@]}"; do [ -s "$f" ] || fail "the old viewer did not write $f"; done
grep -q "$FP" "$XDG_CONFIG_HOME/tapkvm/client.toml" || fail "the box is not trusted"
sha256sum "${SETTINGS[@]}" > /tmp/settings.sha256
EXEC=$(sed -n 's/^ExecStart=//p' "$XDG_CONFIG_HOME/systemd/user/tapkvm-viewer.service")
echo "   $oldv installed; box trusted; full screen at login runs $EXEC"

# 2. The old viewer's own updater: the box offers the new version; a package
#    install is updated by the package manager, not by the viewer.
out=$(tapkvm-viewer update --check 2>&1) || fail "update --check: $out"
grep -q "update available: tapkvm-client $oldv → $V" <<<"$out" || fail "the old viewer did not see $V on the box: $out"
out=$(tapkvm-viewer update 2>&1) && fail "the old viewer replaced a package's file itself: $out"
grep -q "installed by $PM: update it with $PM" <<<"$out" || fail "the old viewer did not point at $PM: $out"
echo "   the old viewer's updater: $V offered by the box, update with $PM"

# 3. The package manager installs the new client over it.
pm_install "$NEW" > /tmp/new.log 2>&1 || { tail -30 /tmp/new.log; fail "installing tapkvm-client over tapkvm-viewer"; }
installed tapkvm-client || fail "tapkvm-client is not installed"
if installed tapkvm-viewer && [ "$KIND" = deb ]; then fail "tapkvm-viewer is still installed beside tapkvm-client"; fi
if [ "$KIND" = rpm ] && rpm -q --qf '%{NAME}\n' tapkvm-viewer 2>/dev/null | grep -qx tapkvm-viewer; then
  fail "tapkvm-viewer is still installed beside tapkvm-client"
fi
got=$(tapkvm-client --version); [ "${got##* }" = "$V" ] || fail "tapkvm-client --version: $got"
sha256sum -c --quiet /tmp/settings.sha256 || fail "the upgrade changed the user's settings"
[ -x "$EXEC" ] || fail "the full-screen screen's start at login runs $EXEC, which the upgrade removed"
got=$(tapkvm-viewer --version 2>&1) && [ "${got##* }" = "$V" ] || fail "tapkvm-viewer (the old name) is not the new client: $got"
st=$(PATH=/tmp/stub:$PATH "$EXEC" status 2>&1 | sed -n 1p)
[ "$st" = on ] || fail "the full-screen screen is not on after the upgrade: $st"
# Played once (no display here, so the window can't open): the new client,
# the saved box, and the hardware player no longer offered.
out=$(timeout 20 env PATH="/tmp/stub:$PATH" TAPKVM_KIOSK_ONCE=1 "$EXEC" 2>&1) || true
grep -q "plays $ADDR in /usr/bin/tapkvm-client" <<<"$out" || fail "the full-screen screen does not play the saved box in the new client: $out"
grep -q "TAPKVM_KIOSK_PLAYER=hardware" <<<"$out" || fail "the hardware player's setting is not explained: $out"
echo "   $oldv -> $V by $PM: settings, trusted box and full screen at login kept"

# 4. A copy of the old viewer installed by hand updates itself.
mkdir -p /tmp/oldtar /opt/screen && tar -xzf "$OLDTAR" -C /tmp/oldtar
# Only coreutils here: bare images (AlmaLinux 10) have no find or cmp.
cp "$(first /tmp/oldtar/*/tapkvm-client)" /opt/screen/tapkvm-client || fail "no tapkvm-client in $(basename "$OLDTAR")"
out=$(/opt/screen/tapkvm-client update 2>&1) || fail "the old viewer installed by hand did not update itself: $out"
grep -q "installed tapkvm-client $V" <<<"$out" || fail "the old viewer installed by hand: $out"
[ "$(sha256sum < /opt/screen/tapkvm-client)" = "$(sha256sum < "$NEWBIN")" ] || fail "the copy installed by hand is not the new client"
got=$(/opt/screen/tapkvm-client --version); [ "${got##* }" = "$V" ] || fail "the updated copy: $got"
sha256sum -c --quiet /tmp/settings.sha256 || fail "updating itself changed the settings"
echo "   $oldv installed by hand -> $V by its own updater, settings kept"
exec 3>&-; wait "$BOX" || true

# 5. Removed: its files go, the user's settings stay.
pm_remove tapkvm-client > /tmp/rm.log 2>&1 || { tail -20 /tmp/rm.log; fail "removing tapkvm-client"; }
for f in /usr/bin/tapkvm-client /usr/bin/tapkvm-viewer /usr/bin/tapkvm-viewer-kiosk; do
  [ ! -e "$f" ] || fail "$f left after removal"
done
sha256sum -c --quiet /tmp/settings.sha256 || fail "removal touched the user's settings"
echo "   removed: its files gone, settings kept"

# 6. 1.0.14's headless tapkvm-client and its TV box service become the client.
case "$KIND" in
  deb) OLDCLI=$(first /prev/tapkvm-client_*_"$ARCH".deb) ;;
  rpm) OLDCLI=$(first /prev/tapkvm-client-[0-9]*."$ARCH".rpm) ;;
esac
[ -n "$OLDCLI" ] || fail "no previous tapkvm-client package in /prev"
pm_install "$OLDCLI" > /tmp/oldcli.log 2>&1 || { tail -30 /tmp/oldcli.log; fail "installing the previous headless client"; }
getent passwd tapkvm-tv >/dev/null || fail "the previous headless client made no tapkvm-tv account"
[ -f /usr/lib/systemd/system/tapkvm-client-tv.service ] || fail "the previous headless client has no TV box service"
mkdir -p /etc/systemd/system/multi-user.target.wants /var/lib/tapkvm-tv
ln -sf /usr/lib/systemd/system/tapkvm-client-tv.service /etc/systemd/system/multi-user.target.wants/tapkvm-client-tv.service
pm_install "$NEW" > /tmp/new2.log 2>&1 || { tail -30 /tmp/new2.log; fail "upgrading the headless client to the new one"; }
got=$(tapkvm-client --version); [ "${got##* }" = "$V" ] || fail "after the headless upgrade, tapkvm-client --version: $got"
! getent passwd tapkvm-tv >/dev/null || fail "the tapkvm-tv account is left after the upgrade"
! getent group tapkvm-tv >/dev/null || fail "the tapkvm-tv group is left after the upgrade"
for f in /usr/lib/systemd/system/tapkvm-client-tv.service /etc/systemd/system/multi-user.target.wants/tapkvm-client-tv.service \
         /var/lib/tapkvm-tv /etc/default/tapkvm-client-tv; do
  [ ! -e "$f" ] && [ ! -L "$f" ] || fail "$f left after the upgrade from the headless client"
done
pm_remove tapkvm-client > /tmp/rm3.log 2>&1 || { tail -20 /tmp/rm3.log; fail "removing tapkvm-client after the headless upgrade"; }
echo "   the headless client -> $V: TV box service and its account retired"
echo "client upgrade test ($KIND $ARCH): PASSED"
