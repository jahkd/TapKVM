#!/usr/bin/env bash
# Test of the tapkvm-player .deb (D194), run INSIDE a clean Debian armhf container by
# `scripts/package.sh verify-deb armhf`: what the package holds, a real install with its
# dependencies, the account and its folder, that the service is off, and a purge.
#   usage (in container): test-player.sh   with the packages at /pkgs
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
fail() { echo "FAIL: $*" >&2; exit 1; }
DEB=$(find /pkgs -maxdepth 1 -name "tapkvm-player_*_armhf.deb" | sed -n 1p)
[ -n "$DEB" ] || fail "no tapkvm-player package"
LIST=$(dpkg-deb -c "$DEB")
for f in ./usr/bin/tapkvm-player ./usr/lib/systemd/system/tapkvm-player.service ./usr/share/doc/tapkvm-player/copyright; do
  grep -q " $f\$" <<<"$LIST" || fail "$f is not in the package"
done
apt-get update -qq
apt-get install -y -qq --no-install-recommends "$DEB" > /tmp/apt.log 2>&1 || { tail -40 /tmp/apt.log; fail "apt-get install"; }
got=$(tapkvm-player --version); echo "$got"
[ -z "${TAPKVM_EXPECT_VERSION:-}" ] || [ "$got" = "tapkvm-player $TAPKVM_EXPECT_VERSION" ] || fail "the package holds $got, not $TAPKVM_EXPECT_VERSION"
# The Pi Zero W is ARMv6: an ARMv7 instruction stops a program there. Under qemu, QEMU_CPU
# gives that processor. Debian's own programs are ARMv7, thus one of them must stop: this
# shows that the check works (on a real ARM processor QEMU_CPU does nothing).
if ! (QEMU_CPU=arm1176 /bin/true) 2>/dev/null; then
  QEMU_CPU=arm1176 tapkvm-player --version >/dev/null || fail "tapkvm-player does not run on an ARMv6 processor"
  echo "-- runs on ARMv6"
fi
for l in /usr/lib/tapkvm-player/plugins/*; do [ -f "$l" ] || fail "$l points to no plugin: $(readlink "$l")"; done
[ "$(stat -c '%U:%G %a' /var/lib/tapkvm-player)" = "tapkvm-player:tapkvm-player 700" ] || fail "the folder of the paired box is open to others"
[ "$(getent passwd tapkvm-player | cut -d: -f7)" = /usr/sbin/nologin ] || fail "the account can sign in"
! find /etc/systemd/system -name 'tapkvm-player.service' | grep -q . || fail "the service must be off after the install"
rc=0; out=$(runuser -u tapkvm-player -- tapkvm-player run 2>&1) || rc=$?
if [ "$rc" != 78 ] || ! grep -q "No box is paired" <<<"$out"; then fail "with no box: exit $rc, $out"; fi
echo "-- purge"
touch /var/lib/tapkvm-player/client.toml
apt-get purge -y -qq tapkvm-player > /tmp/purge.log 2>&1 || { cat /tmp/purge.log; fail "purge"; }
for f in /usr/bin/tapkvm-player /var/lib/tapkvm-player /usr/lib/tapkvm-player; do [ ! -e "$f" ] || fail "$f left after purge"; done
! getent passwd tapkvm-player >/dev/null || fail "the account is left after purge"
echo "player package test: PASSED"
