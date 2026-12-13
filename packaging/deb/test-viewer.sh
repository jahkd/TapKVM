#!/usr/bin/env bash
# Test of the tapkvm-viewer .deb, run INSIDE a clean Debian container by
# `scripts/package.sh verify-deb ARCH`: what the package holds and declares,
# then, where this system's C library is new enough for the build, a real
# install with dependencies, the full-screen launcher's own checks, and a purge.
#   usage (in container): test-viewer.sh ARCH   with the packages mounted at /pkgs
set -euo pipefail
ARCH="$1"
export DEBIAN_FRONTEND=noninteractive
fail() { echo "FAIL: $*" >&2; exit 1; }
DEB=$(ls /pkgs/tapkvm-viewer_*_"$ARCH".deb | head -1)
echo "-- contents of $(basename "$DEB")"
LIST=$(dpkg-deb -c "$DEB")
for f in ./usr/bin/tapkvm-viewer ./usr/bin/tapkvm-viewer-kiosk ./usr/share/applications/tapkvm.desktop ./usr/share/doc/tapkvm-viewer/copyright; do
  grep -q " $f\$" <<<"$LIST" || fail "$f is not in the package"
done
! grep -q "usr/bin/tapkvm-client" <<<"$LIST" || fail "the viewer package must not carry tapkvm-client (that is the headless package's file)"
! grep -qE "DEBIAN/(postinst|prerm|postrm)" <<<"$LIST" || fail "the viewer package runs nothing at install"
# D134: the only script is the ARMv6 guard, and it refuses ARMv6.
dpkg-deb -I "$DEB" preinst >/tmp/preinst || fail "the viewer package has no ARMv6 guard (preinst)"
mkdir -p /tmp/fake && printf '#!/bin/sh\necho armv6l\n' >/tmp/fake/uname && chmod +x /tmp/fake/uname
! PATH=/tmp/fake:$PATH sh /tmp/preinst install 2>/dev/null || fail "the ARMv6 guard let an ARMv6 CPU through"
sh /tmp/preinst install || fail "the ARMv6 guard refused this CPU"
dpkg-deb -f "$DEB" Depends | grep -qE "^libc6 \(>= [0-9]+\.[0-9]+\), libasound2" || fail "Depends: $(dpkg-deb -f "$DEB" Depends)"
NEED=$(dpkg-deb -f "$DEB" Depends | sed 's/.*libc6 (>= \([0-9.]*\)).*/\1/')
HAVE=$(dpkg-query -W -f='${Version}' libc6 | sed 's/-.*//')
if dpkg --compare-versions "$HAVE" lt "$NEED"; then
  echo "viewer package test ($ARCH): contents PASSED; install not tried (this system has glibc $HAVE, the build needs $NEED)"
  exit 0
fi
apt-get update -qq
apt-get install -y -qq --no-install-recommends "$DEB" > /tmp/apt.log 2>&1 || { tail -40 /tmp/apt.log; fail "apt-get install"; }
echo "-- installed"
tapkvm-viewer --version
[ -z "$(ldd /usr/bin/tapkvm-viewer | grep 'not found')" ] || fail "libraries missing: $(ldd /usr/bin/tapkvm-viewer | grep 'not found')"
grep -q '^Exec=/usr/bin/tapkvm-viewer$' /usr/share/applications/tapkvm.desktop || fail "menu entry does not start the viewer"
grep -q '^Icon=tapkvm$' /usr/share/applications/tapkvm.desktop && [ -s /usr/share/icons/hicolor/scalable/apps/tapkvm.svg ] && [ -s /usr/share/icons/hicolor/512x512/apps/tapkvm.png ] || fail "menu icon missing (D133)"
tapkvm-viewer-kiosk --help | grep -q "enable" || fail "tapkvm-viewer-kiosk --help"
[ "$(tapkvm-viewer-kiosk status)" = off ] || fail "the full-screen viewer must be off after install"
tapkvm-viewer-kiosk enable 'bad;name' 2>/dev/null && fail "a server name with a shell character was accepted" || true
[ ! -e "$HOME/.config/autostart/tapkvm.desktop" ] || fail "a refused enable left an autostart entry"
echo "-- purge"
apt-get purge -y -qq tapkvm-viewer > /tmp/purge.log 2>&1 || { cat /tmp/purge.log; fail "purge"; }
for f in /usr/bin/tapkvm-viewer /usr/bin/tapkvm-viewer-kiosk /usr/share/applications/tapkvm.desktop; do
  [ ! -e "$f" ] || fail "$f left after purge"
done
echo "viewer package test ($ARCH): PASSED"
