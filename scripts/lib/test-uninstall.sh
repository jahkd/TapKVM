#!/usr/bin/env bash
# Test of scripts/uninstall.sh (D134, D137) in a clean container: a faked
# installation (programs, units, settings drop-ins, data, the tapkvm user),
# then a normal uninstall (data kept) and --purge (data and user gone), and
# the refusals (not root, a .deb install). systemctl is a recording stand-in:
# containers have no systemd. Needs Docker.
# Usage: scripts/lib/test-uninstall.sh [image]   (default debian:13)
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
IMG=${1:-debian:13}
docker run --rm -v "$REPO/scripts:/tapkvm/scripts:ro" "$IMG" bash -euo pipefail -c '
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
mkdir -p /mock
cat > /mock/systemctl <<"EOF"
#!/bin/sh
echo "systemctl $*" >> /tmp/calls
case "$1" in
  list-unit-files) for f in /etc/systemd/system/tapkvm-*; do [ -e "$f" ] && echo "$(basename "$f") enabled"; done ;;
esac
exit 0
EOF
chmod +x /mock/systemctl; export PATH="/mock:$PATH"
install_fake() {
  mkdir -p /usr/local/bin /etc/systemd/system /etc/tapkvm /var/lib/tapkvm /opt/tapkvm/releases /etc/ssh/sshd_config.d /etc/systemd/system.conf.d
  echo bin > /usr/local/bin/tapkvm-server; echo bin > /usr/local/bin/tapkvm-client
  echo unit > /etc/systemd/system/tapkvm-server.service; echo unit > /etc/systemd/system/tapkvm-netd.service
  echo conf > /etc/ssh/sshd_config.d/10-tapkvm.conf; echo conf > /etc/systemd/system.conf.d/tapkvm-watchdog.conf
  mkdir -p /etc/systemd/system/smartmontools.service.d; echo conf > /etc/systemd/system/smartmontools.service.d/tapkvm-no-disk.conf
  echo cfg > /etc/tapkvm/config.toml; echo db > /var/lib/tapkvm/tapkvm.db
  getent passwd tapkvm >/dev/null || useradd --system --user-group tapkvm
  mkdir -p /etc/tapkvm-tunnel /usr/lib/tapkvm; echo token > /etc/tapkvm-tunnel/token
  echo unit > /etc/systemd/system/tapkvm-tunnel.service; echo bin > /usr/lib/tapkvm/cloudflared; echo bin > /usr/lib/tapkvm/cloudflared.prev
  getent passwd tapkvm-tunnel >/dev/null || useradd --system --user-group tapkvm-tunnel
  echo other > /etc/ssh/sshd_config.d/50-other.conf
}

# Not installed: says so, changes nothing.
out=$(bash /tapkvm/scripts/uninstall.sh --yes 2>&1) && fail "no installation accepted"; echo "$out" | grep -q "doesn.t look installed" || fail "no-install message"; ok

install_fake
# Normal: programs, units and drop-ins gone; data, user and other files kept.
bash /tapkvm/scripts/uninstall.sh --yes >/tmp/out 2>&1 || { cat /tmp/out; fail "uninstall failed"; }
for f in /usr/local/bin/tapkvm-server /usr/local/bin/tapkvm-client /etc/systemd/system/tapkvm-server.service /etc/systemd/system/tapkvm-netd.service /etc/systemd/system/tapkvm-tunnel.service /etc/ssh/sshd_config.d/10-tapkvm.conf /etc/systemd/system.conf.d/tapkvm-watchdog.conf /etc/systemd/system/smartmontools.service.d; do
  [ ! -e "$f" ] || fail "$f left"; ok
done
[ -f /var/lib/tapkvm/tapkvm.db ] && [ -f /etc/tapkvm/config.toml ] || fail "data deleted without --purge"; ok
getent passwd tapkvm >/dev/null || fail "user removed without --purge"; ok
[ -f /etc/ssh/sshd_config.d/50-other.conf ] || fail "a file TapKVM did not make was removed"; ok
grep -q "systemctl disable --now tapkvm-server.service" /tmp/calls || fail "service not disabled"; ok
grep -q "kept: /etc/tapkvm" /tmp/out || fail "the kept data is not named"; ok
grep -q "systemctl disable --now tapkvm-tunnel.service" /tmp/calls || fail "the tunnel is not disabled"; ok
[ -f /etc/tapkvm-tunnel/token ] && grep -q "kept: /etc/tapkvm-tunnel" /tmp/out || fail "the token of the tunnel is not kept and named"; ok

# --purge: the data and the user go too.
install_fake
bash /tapkvm/scripts/uninstall.sh --purge --yes >/tmp/out 2>&1 || { cat /tmp/out; fail "purge failed"; }
[ ! -e /var/lib/tapkvm ] && [ ! -e /etc/tapkvm ] && [ ! -e /opt/tapkvm ] || fail "purge left data"; ok
getent passwd tapkvm >/dev/null && fail "purge left the user"; ok
[ ! -e /etc/tapkvm-tunnel ] && [ ! -e /usr/lib/tapkvm ] || fail "purge left the token of the tunnel or cloudflared"; ok
if getent passwd tapkvm-tunnel >/dev/null || getent group tapkvm-tunnel >/dev/null; then fail "purge left the user of the tunnel"; fi; ok
grep -q "Delete the tunnel in Cloudflare" /tmp/out || fail "purge does not name the tunnel in Cloudflare"; ok

# Installed from a .deb: refused, nothing removed.
install_fake; mkdir -p /var/lib/dpkg/info; touch /var/lib/dpkg/info/tapkvm-server.list
out=$(bash /tapkvm/scripts/uninstall.sh --yes 2>&1) && fail "deb install accepted"
echo "$out" | grep -q "apt remove tapkvm-server" || fail "deb message"; ok
[ -f /usr/local/bin/tapkvm-server ] || fail "something removed on refusal"; ok
rm /var/lib/dpkg/info/tapkvm-server.list

# Not root: refused.
out=$(runuser -u tapkvm -- bash /tapkvm/scripts/uninstall.sh --yes 2>&1) && fail "non-root accepted"
echo "$out" | grep -q "run as root" || fail "root message"; ok

# Without systemd at all (no systemctl): still finishes.
rm /mock/systemctl
bash /tapkvm/scripts/uninstall.sh --yes >/tmp/out 2>&1 || { cat /tmp/out; fail "uninstall without systemctl failed"; }
[ ! -e /usr/local/bin/tapkvm-server ] || fail "without systemctl: binary left"; ok
echo "uninstall test ($HOSTNAME): $n checks passed"
'
