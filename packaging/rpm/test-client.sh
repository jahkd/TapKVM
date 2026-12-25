#!/usr/bin/env bash
# Test of the tapkvm-client .rpm (D131, D144, D153), run INSIDE a clean rpm
# container by `scripts/package.sh verify-rpm ARCH` and by every rpm image of
# scripts/test-distros.sh: what the package holds and declares, then, where
# this system's C library is new enough for the build, a real install with
# dependencies, the full-screen launcher's own checks, and a removal.
# The same checks as packaging/deb/test-client.sh.
#   usage (in container): test-client.sh ARCH   with the packages at /pkgs
set -euo pipefail
ARCH="$1"
fail() { echo "FAIL: $*" >&2; exit 1; }
RPM=$(find /pkgs -maxdepth 1 -name "tapkvm-client-[0-9]*.$ARCH.rpm" | sed -n 1p)
[ -n "$RPM" ] || fail "no tapkvm-client-<version>.$ARCH.rpm in /pkgs"
echo "-- contents of $(basename "$RPM")"
LIST=$(rpm -qlp "$RPM" 2>/dev/null)
for f in /usr/bin/tapkvm-client /usr/bin/tapkvm-client-kiosk /usr/share/applications/tapkvm.desktop \
         /usr/bin/tapkvm-viewer /usr/bin/tapkvm-viewer-kiosk \
         /usr/lib/systemd/system/tapkvm-client-update.path /usr/lib/systemd/system/tapkvm-client-update.timer /usr/lib/systemd/system/tapkvm-client-update.service /usr/lib/tmpfiles.d/tapkvm-client-update.conf; do
  grep -qx "$f" <<<"$LIST" || fail "$f is not in the package"
done
! grep -q "tapkvm-client-tv" <<<"$LIST" || fail "the TV box service of 1.0.14 is still in the package"
# It takes over 1.0.14's tapkvm-viewer, and it and tapkvm-client-compat (the
# build for older systems, D153) replace each other.
rpm -qp --conflicts "$RPM" 2>/dev/null | grep -qx "tapkvm-client-compat" \
  || fail "Conflicts: $(rpm -qp --conflicts "$RPM" 2>/dev/null | tr '\n' ' ')(must name tapkvm-client-compat)"
rpm -qp --obsoletes "$RPM" 2>/dev/null | grep -qx "tapkvm-viewer < 1.0.15" \
  || fail "Obsoletes: $(rpm -qp --obsoletes "$RPM" 2>/dev/null | tr '\n' ' ')(must take over tapkvm-viewer)"
rpm -qp --provides "$RPM" 2>/dev/null | grep -q "^tapkvm-viewer = " \
  || fail "Provides: $(rpm -qp --provides "$RPM" 2>/dev/null | tr '\n' ' ')(must provide tapkvm-viewer)"
REQ=$(rpm -qp --requires "$RPM" 2>/dev/null)
if ! grep -qE '^glibc >= [0-9]+\.[0-9]+$' <<<"$REQ" || ! grep -qx alsa-lib <<<"$REQ"; then fail "Requires: $(tr '\n' ' ' <<<"$REQ")"; fi
# D134: the ARMv6 guard refuses ARMv6, and nothing else.
rpm -qp --scripts "$RPM" 2>/dev/null | awk '/^preinstall scriptlet/ {p=1; next} /scriptlet/ {p=0} p' > /tmp/pre
grep -q "this CPU is ARMv6" /tmp/pre || fail "the client package has no ARMv6 guard (%pre)"
mkdir -p /tmp/fake && printf '#!/bin/sh\necho armv6l\n' >/tmp/fake/uname && chmod +x /tmp/fake/uname
out=$(PATH=/tmp/fake:$PATH sh /tmp/pre 2>&1) && fail "the ARMv6 guard let an ARMv6 CPU through"
grep -q "this CPU is ARMv6" <<<"$out" || fail "the ARMv6 guard did not say why: $out"
sh /tmp/pre || fail "the ARMv6 guard refused this CPU"
NEED=$(sed -n 's/^glibc >= //p' <<<"$REQ")
HAVE=$(rpm -q --qf '%{VERSION}' glibc)
if [ "$(printf '%s\n%s\n' "$NEED" "$HAVE" | sort -V | head -1)" != "$NEED" ]; then
  echo "client package test ($ARCH): contents PASSED; install not tried (this system has glibc $HAVE, the build needs $NEED)"
  exit 0
fi
dnf -y --setopt=tsflags= install "$RPM" > /tmp/dnf.log 2>&1 || { tail -40 /tmp/dnf.log; fail "dnf install"; }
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
echo "-- remove"
dnf -q -y remove tapkvm-client > /tmp/remove.log 2>&1 || { cat /tmp/remove.log; fail "remove"; }
for f in /usr/bin/tapkvm-client /usr/bin/tapkvm-client-kiosk /usr/bin/tapkvm-viewer /usr/bin/tapkvm-viewer-kiosk /usr/share/applications/tapkvm.desktop \
         /usr/lib/systemd/system/tapkvm-client-update.path /var/lib/tapkvm-client-update /run/tapkvm-client \
         /etc/systemd/system/multi-user.target.wants/tapkvm-client-update.path; do
  [ ! -e "$f" ] && [ ! -L "$f" ] || fail "$f left after removal"
done
echo "client package test ($ARCH): PASSED"
