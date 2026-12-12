#!/usr/bin/env bash
# Install, check and remove the built rpms in a clean Rocky Linux 9 container
# (scripts/package.sh verify-rpm). The same checks as packaging/deb/test-install.sh.
set -euo pipefail
ARCH="$1"
fail() { echo "FAIL: $*" >&2; exit 1; }
# Container images skip documentation (tsflags=nodocs); a normal system keeps it.
dnf -y --setopt=tsflags= install systemd /pkgs/tapkvm-server-*."$ARCH".rpm /pkgs/tapkvm-client-*."$ARCH".rpm > /tmp/dnf.log 2>&1 \
  || { tail -40 /tmp/dnf.log; fail "dnf install"; }
grep -q "sudo /usr/share/tapkvm/setup-pi.sh" /tmp/dnf.log || fail "%post did not print the next step"
echo "-- versions"
tapkvm-server --version
tapkvm-client --version
rpm -q tapkvm-server tapkvm-client >/dev/null || fail "rpm -q"
echo "-- units"
for u in tapkvm-server tapkvm-netd tapkvm-client-tv; do
  f="/usr/lib/systemd/system/$u.service"
  [ -f "$f" ] || fail "$f missing"
  grep -q '^ExecStart=/usr/bin/tapkvm-' "$f" || fail "$f: ExecStart must use /usr/bin"
done
! grep -rq /usr/local/bin /usr/lib/systemd/system/tapkvm-*.service || fail "units reference /usr/local/bin"
getent passwd tapkvm-tv >/dev/null || fail "tapkvm-tv user missing"
[ ! -e /etc/tapkvm/config.toml ] || fail "%post must not run the setup"
echo "-- payload: the complete installer tree"
for f in /usr/share/tapkvm/setup-pi.sh /usr/share/tapkvm/scripts/setup-pi.sh /usr/share/tapkvm/scripts/install/lib.sh \
         /usr/share/tapkvm/scripts/preflight/shells.sh /usr/share/tapkvm/scripts/update-apply.sh /usr/share/tapkvm/deploy/config.example.toml \
         /usr/share/tapkvm/config.example.toml /usr/share/doc/tapkvm-server/copyright /etc/default/tapkvm-client-tv; do
  [ -e "$f" ] || fail "$f missing"
done
ls /usr/share/tapkvm/boards/*/*/board.toml >/dev/null 2>&1 || fail "board profiles missing"
ls /usr/share/tapkvm/distros/*/os.toml >/dev/null 2>&1 || fail "OS profiles missing"
ls /usr/share/tapkvm/deploy/update-keys/*.pub >/dev/null 2>&1 || fail "update signing keys missing"
help=$(/usr/share/tapkvm/setup-pi.sh --help) || fail "setup-pi.sh --help"   # not piped into grep -q: pipefail
grep -q "installer" <<<"$help" || fail "setup-pi.sh --help does not describe the installer"
echo "-- remove"
dnf -q -y remove tapkvm-server tapkvm-client > /tmp/rm.log 2>&1 || { cat /tmp/rm.log; fail "remove"; }
for f in /usr/bin/tapkvm-server /usr/bin/tapkvm-client /usr/share/tapkvm \
         /usr/lib/systemd/system/tapkvm-server.service /usr/lib/systemd/system/tapkvm-client-tv.service /var/lib/tapkvm-tv; do
  [ ! -e "$f" ] || fail "$f left after remove"
done
echo "rpm install test ($ARCH): PASSED"
