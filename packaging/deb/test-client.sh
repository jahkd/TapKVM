#!/usr/bin/env bash
# Test of the tapkvm-client .deb (D131, D144), run INSIDE a clean Debian
# container by `scripts/package.sh verify-deb ARCH`: what the package holds and
# declares, then, where this system's C library is new enough for the build, a
# real install with dependencies, the full-screen launcher's own checks, and
# a purge.
#   usage (in container): test-client.sh ARCH   with the packages at /pkgs
set -euo pipefail
ARCH="$1"
export DEBIAN_FRONTEND=noninteractive
fail() { echo "FAIL: $*" >&2; exit 1; }
DEB=$(find /pkgs -maxdepth 1 -name "tapkvm-client_*_$ARCH.deb" | sed -n 1p)
echo "-- contents of $(basename "$DEB")"
LIST=$(dpkg-deb -c "$DEB")
for f in ./usr/bin/tapkvm-client ./usr/bin/tapkvm-client-kiosk ./usr/share/applications/tapkvm.desktop ./usr/share/doc/tapkvm-client/copyright \
         ./usr/lib/systemd/system/tapkvm-client-update.path ./usr/lib/systemd/system/tapkvm-client-update.timer ./usr/lib/systemd/system/tapkvm-client-update.service ./usr/lib/tmpfiles.d/tapkvm-client-update.conf; do
  grep -q " $f\$" <<<"$LIST" || fail "$f is not in the package"
done
# The names of 1.0.14 and before, which older screens and menus start (D144).
grep -q " ./usr/bin/tapkvm-viewer -> tapkvm-client\$" <<<"$LIST" || fail "no tapkvm-viewer link to the client"
grep -q " ./usr/bin/tapkvm-viewer-kiosk -> tapkvm-client-kiosk\$" <<<"$LIST" || fail "no tapkvm-viewer-kiosk link to the launcher"
! grep -q "tapkvm-client-tv" <<<"$LIST" || fail "the TV box service of 1.0.14 is still in the package"
# It takes over 1.0.14's tapkvm-viewer, and it and tapkvm-client-compat (the
# build for older systems, D153) replace each other.
for k in Conflicts Replaces; do
  [ "$(dpkg-deb -f "$DEB" "$k")" = "tapkvm-viewer, tapkvm-client-compat" ] || fail "$k: $(dpkg-deb -f "$DEB" "$k") (must take over tapkvm-viewer and replace tapkvm-client-compat)"
done
[ "$(dpkg-deb -f "$DEB" Provides)" = tapkvm-viewer ] || fail "Provides: $(dpkg-deb -f "$DEB" Provides) (must provide tapkvm-viewer)"
# D134: the ARMv6 guard refuses ARMv6, and nothing else.
dpkg-deb -I "$DEB" preinst >/tmp/preinst || fail "the client package has no ARMv6 guard (preinst)"
mkdir -p /tmp/fake && printf '#!/bin/sh\necho armv6l\n' >/tmp/fake/uname && chmod +x /tmp/fake/uname
# Run as dpkg runs it: dpkg-maintscript-helper (the conffile 1.0.14 left) needs
# dpkg's environment, and stops outside it (CI on 1.0.15's first push).
export DPKG_MAINTSCRIPT_NAME=preinst DPKG_MAINTSCRIPT_PACKAGE=tapkvm-client
out=$(PATH=/tmp/fake:$PATH sh /tmp/preinst install 2>&1) && fail "the ARMv6 guard let an ARMv6 CPU through"
grep -q "this CPU is ARMv6" <<<"$out" || fail "the ARMv6 guard did not say why: $out"
sh /tmp/preinst install || fail "the ARMv6 guard refused this CPU"
unset DPKG_MAINTSCRIPT_NAME DPKG_MAINTSCRIPT_PACKAGE
dpkg-deb -f "$DEB" Depends | grep -qE "^libc6 \(>= [0-9]+\.[0-9]+\), libasound2" || fail "Depends: $(dpkg-deb -f "$DEB" Depends)"
NEED=$(dpkg-deb -f "$DEB" Depends | sed 's/.*libc6 (>= \([0-9.]*\)).*/\1/')
HAVE=$(dpkg-query -W -f='${Version}' libc6 | sed 's/-.*//')
if dpkg --compare-versions "$HAVE" lt "$NEED"; then
  echo "client package test ($ARCH): contents PASSED; install not tried (this system has glibc $HAVE, the build needs $NEED)"
  exit 0
fi
apt-get update -qq
apt-get install -y -qq --no-install-recommends "$DEB" > /tmp/apt.log 2>&1 || { tail -40 /tmp/apt.log; fail "apt-get install"; }
echo "-- installed"
got=$(tapkvm-client --version); echo "$got"
[ -z "${TAPKVM_EXPECT_VERSION:-}" ] || [ "$got" = "tapkvm-client $TAPKVM_EXPECT_VERSION" ] || fail "the package holds $got, not $TAPKVM_EXPECT_VERSION"
tapkvm-viewer --version | grep -q "^tapkvm-client " || fail "tapkvm-viewer is not the client"
! ldd /usr/bin/tapkvm-client | grep -q 'not found' || fail "libraries missing: $(ldd /usr/bin/tapkvm-client | grep 'not found')"
grep -q '^Exec=/usr/bin/tapkvm-client$' /usr/share/applications/tapkvm.desktop || fail "menu entry does not start the client"
grep -q '^Icon=tapkvm$' /usr/share/applications/tapkvm.desktop && [ -s /usr/share/icons/hicolor/scalable/apps/tapkvm.svg ] && [ -s /usr/share/icons/hicolor/512x512/apps/tapkvm.png ] || fail "menu icon missing (D133)"
# The update service (D198): what a user can do is open the pipe, and only root starts the update.
# With the real systemd: scripts/test-client-update-unit.sh.
! grep -qa TAPKVM_TEST_RELEASE /usr/bin/tapkvm-client || fail "the package holds a test build, which takes a test key"
grep -qx 'p /run/tapkvm-client/ask 0666 root root -' /usr/lib/tmpfiles.d/tapkvm-client-update.conf || fail "the pipe of the update service is not as it must be"
grep -qx 'ExecStart=/usr/bin/tapkvm-client package-update' /usr/lib/systemd/system/tapkvm-client-update.service || fail "the update service starts something else"
[ ! -e /var/lib/tapkvm-client-update ] || [ "$(stat -c '%a %U' /var/lib/tapkvm-client-update)" = "700 root" ] || fail "others can open the folder of the update service"
tapkvm-client-kiosk --help | grep -q "enable" || fail "tapkvm-client-kiosk --help"
[ "$(tapkvm-client-kiosk status)" = off ] || fail "the full-screen screen must be off after install"
tapkvm-client-kiosk enable 'bad;name' 2>/dev/null && fail "a server name with a shell character was accepted" || true
[ ! -e "$HOME/.config/autostart/tapkvm.desktop" ] || fail "a refused enable left an autostart entry"
echo "-- purge"
apt-get purge -y -qq tapkvm-client > /tmp/purge.log 2>&1 || { cat /tmp/purge.log; fail "purge"; }
for f in /usr/bin/tapkvm-client /usr/bin/tapkvm-client-kiosk /usr/bin/tapkvm-viewer /usr/bin/tapkvm-viewer-kiosk /usr/share/applications/tapkvm.desktop \
         /usr/lib/systemd/system/tapkvm-client-update.path /var/lib/tapkvm-client-update /run/tapkvm-client \
         /etc/systemd/system/multi-user.target.wants/tapkvm-client-update.path; do
  [ ! -e "$f" ] && [ ! -L "$f" ] || fail "$f left after purge"
done
echo "client package test ($ARCH): PASSED"
