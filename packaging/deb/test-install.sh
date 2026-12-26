#!/usr/bin/env bash
# Install test for the server .deb, run INSIDE a clean Debian or Ubuntu container by
# `scripts/package.sh verify-deb ARCH` and scripts/test-distros.sh (also in CI): install with dependencies,
# (The client package has its own: packaging/deb/test-client.sh, packaging/test-client-upgrade.sh.)
# check binaries, units, maintainer scripts, then purge and check nothing is left.
#   usage (in container): test-install.sh ARCH   with the packages mounted at /pkgs
set -euo pipefail
ARCH="$1"
export DEBIAN_FRONTEND=noninteractive
fail() { echo "FAIL: $*" >&2; exit 1; }
apt-get update -qq
# systemd only to run `systemd-analyze verify` on the units.
apt-get install -y -qq --no-install-recommends /pkgs/tapkvm-server_*_"$ARCH".deb systemd \
  > /tmp/apt.log 2>&1 || { tail -40 /tmp/apt.log; fail "apt-get install"; }
grep -q "sudo /usr/share/tapkvm/setup-pi.sh" /tmp/apt.log || fail "postinst did not print the next step"
echo "-- versions"
tapkvm-server --version
if [ -n "${TAPKVM_EXPECT_VERSION:-}" ]; then   # D142
  # The last word, without awk: a bare image may have none.
  v=$(tapkvm-server --version) || fail "tapkvm-server --version"
  [ "${v##* }" = "$TAPKVM_EXPECT_VERSION" ] || fail "tapkvm-server --version is not $TAPKVM_EXPECT_VERSION ($v)"
fi
# D194: the guard refuses ARMv6, and nothing else.
mkdir -p /tmp/fake && printf '#!/bin/sh\necho armv6l\n' >/tmp/fake/uname && chmod +x /tmp/fake/uname
for a in install upgrade; do
  ! out=$(PATH=/tmp/fake:$PATH sh /var/lib/dpkg/info/tapkvm-server.preinst "$a" 2>&1) || fail "the ARMv6 guard let an ARMv6 CPU through ($a)"
  grep -q "this CPU is ARMv6" <<<"$out" || fail "the ARMv6 guard did not say why: $out"
  sh /var/lib/dpkg/info/tapkvm-server.preinst "$a" || fail "the ARMv6 guard refused this CPU ($a)"
done
# `init` is a command of root, also after a factory reset. The files that it makes
# are for the account of the server, or the server cannot start (D135).
O=/tmp/owner; install -d "$O" && install -d -o nobody "$O/data"
own() { env TAPKVM_CONFIG="$O/config.toml" TAPKVM_DATA_DIR="$O/data" TAPKVM_RUNTIME_DIR="$O/run" "$@"; }
own tapkvm-server init --credentials-file "$O/login" > "$O/log" 2>&1 || { cat "$O/log"; fail "init in a folder of another account"; }
for f in tapkvm.lock tapkvm.db cert.pem key.pem; do
  [ "$(stat -c %U "$O/data/$f")" = nobody ] || fail "init as root keeps $f for $(stat -c %U "$O/data/$f")"
done
[ "$(stat -c %a "$O/data/key.pem")" = 600 ] || fail "the TLS key is readable by others"
# A key that an older version left to root is given back.
chown root "$O/data/key.pem"
own tapkvm-server fingerprint > /dev/null || fail "fingerprint as root"
[ "$(stat -c %U "$O/data/key.pem")" = nobody ] || fail "a TLS key of root is not repaired"
rm -rf "$O"
dpkg -s tapkvm-server | grep -q '^Status: install ok installed' || fail "dpkg -s tapkvm-server"
# The shipped scripts (installer, uninstaller) run awk: the package brings it.
command -v awk >/dev/null || fail "awk missing after the install (a dependency of tapkvm-server)"
echo "-- units"
for u in tapkvm-server tapkvm-netd; do
  f="/usr/lib/systemd/system/$u.service"
  [ -f "$f" ] || fail "$f missing"
  grep -q '^ExecStart=/usr/bin/tapkvm-' "$f" || fail "$f: ExecStart must use /usr/bin"
done
! grep -rq /usr/local/bin /usr/lib/systemd/system/tapkvm-*.service || fail "units reference /usr/local/bin"
out=$(systemd-analyze verify /usr/lib/systemd/system/tapkvm-*.service 2>&1 || true)
[ -z "$out" ] || { echo "$out"; fail "systemd-analyze verify"; }
! getent passwd tapkvm >/dev/null || fail "the server package must not create users (setup-pi.sh does)"
[ ! -e /etc/tapkvm/config.toml ] || fail "postinst must not run the setup"
echo "-- payload"
for f in /usr/share/tapkvm/setup-pi.sh /usr/share/tapkvm/scripts/setup-pi.sh /usr/share/tapkvm/scripts/install/lib.sh \
         /usr/share/tapkvm/scripts/preflight/shells.sh /usr/share/tapkvm/scripts/update-apply.sh /usr/share/tapkvm/deploy/config.example.toml \
         /usr/share/tapkvm/config.example.toml /usr/share/doc/tapkvm-server/copyright; do
  [ -e "$f" ] || fail "$f missing"
done
# The installer is a set of steps plus board and OS profiles: all of it must be there.
ls /usr/share/tapkvm/boards/*/*/board.toml >/dev/null 2>&1 || fail "board profiles missing"
ls /usr/share/tapkvm/distros/*/os.toml >/dev/null 2>&1 || fail "OS profiles missing"
ls /usr/share/tapkvm/deploy/update-keys/*.pub >/dev/null 2>&1 || fail "update signing keys missing"
# Into a variable first: with pipefail, grep -q leaving early fails the pipe (it did once the help grew).
help=$(/usr/share/tapkvm/setup-pi.sh --help) || fail "setup-pi.sh --help"
grep -q "installer" <<<"$help" || fail "setup-pi.sh --help does not describe the installer"
echo "-- upgrade of a set-up box (D134)"
# What setup leaves behind, but stale: a unit copy and no signing keys yet.
mkdir -p /etc/tapkvm/update-keys /etc/systemd/system
echo "[server]" > /etc/tapkvm/config.toml
echo "# stale copy" > /etc/systemd/system/tapkvm-server.service
echo "# stale copy" > /etc/systemd/system/tapkvm-tunnel.service   # remote access is on (D196)
SRV=$(for f in /pkgs/tapkvm-server_*_"$ARCH".deb; do echo "$f"; break; done)
dpkg -i "$SRV" > /tmp/upgrade.log 2>&1 || { cat /tmp/upgrade.log; fail "upgrade (dpkg -i again)"; }
ls /etc/tapkvm/update-keys/*.pub >/dev/null 2>&1 || fail "the upgrade did not bring the signing keys to /etc/tapkvm/update-keys"
cmp -s /etc/systemd/system/tapkvm-server.service /usr/share/tapkvm/deploy/tapkvm-server.service || fail "the upgrade did not refresh the unit copy"
cmp -s /etc/systemd/system/tapkvm-tunnel.service /usr/share/tapkvm/deploy/tapkvm-tunnel.service || fail "the upgrade did not refresh the tunnel's unit: the old address rules stay (D196)"
rm -f /etc/systemd/system/tapkvm-tunnel.service
dpkg -i "$SRV" > /tmp/upgrade.log 2>&1 || { cat /tmp/upgrade.log; fail "upgrade with remote access off"; }
[ ! -e /etc/systemd/system/tapkvm-tunnel.service ] || fail "an upgrade made the tunnel's unit on a box with remote access off"
echo "-- removal and a new install with remote access on"
# systemd does not run here: a stand-in makes and removes the links, as the real one offline.
mkdir -p /tmp/sd /run/systemd/system
cat > /tmp/sd/systemctl <<'EOS'
#!/bin/sh
case "$1" in
  enable|disable|add-wants) SYSTEMD_OFFLINE=1 exec /usr/bin/systemctl "$@" ;;
  is-active) exit 3 ;;
esac
EOS
chmod +x /tmp/sd/systemctl
mkdir -p /etc/tapkvm-tunnel /usr/lib/tapkvm
echo token > /etc/tapkvm-tunnel/token; echo bin > /usr/lib/tapkvm/cloudflared
getent passwd tapkvm-tunnel >/dev/null || useradd --system --user-group tapkvm-tunnel
cp /usr/share/tapkvm/deploy/tapkvm-tunnel.service /etc/systemd/system/tapkvm-tunnel.service
/tmp/sd/systemctl enable tapkvm-tunnel.service > /dev/null 2>&1 || fail "the tunnel's unit cannot be enabled"
W=/etc/systemd/system
[ -L "$W/multi-user.target.wants/tapkvm-tunnel.service" ] || fail "the test did not enable the tunnel's unit"
PATH=/tmp/sd:$PATH dpkg --remove tapkvm-server > /tmp/remove.log 2>&1 || { cat /tmp/remove.log; fail "remove"; }
for l in multi-user.target tapkvm-server.service; do
  [ ! -L "$W/$l.wants/tapkvm-tunnel.service" ] || fail "the removal left the tunnel's unit enabled ($l)"
done
[ -s /etc/tapkvm-tunnel/token ] || fail "a removal without purge deleted the tunnel's token"
grep -q "Kept /etc/tapkvm-tunnel" /tmp/remove.log || fail "the removal does not name the token that it keeps"
rmdir /run/systemd/system
dpkg -i "$SRV" > /tmp/again.log 2>&1 || { cat /tmp/again.log; fail "install after a removal"; }
[ ! -L "$W/tapkvm-server.service.wants/tapkvm-tunnel.service" ] || fail "a left-over token turned remote access on"
# The database of a device with remote access on: a SQLite file with the table settings and
# one row, tunnel.enabled=1. The image has no program that can make it.
mkdir -p /var/lib/tapkvm
base64 -d > /tmp/on.gz <<'DB'
H4sIAAAAAAAC/wsO9MksSVVIyy/KTSxRMGZgYmBkZHBQUGBgADIZGJgZEIARiFnQ+IQAE4NeVSEv4w8GJsYiBsYixuMMIx4EM7KJ
y8oyVpckJuWkFqeWlGTmpRfDaCbnIFfHEFeFEEcnH1cFmKhGdmqlQohrRIhCQJCnr2NQpIK3a6SOQlliTmkqWFxTn4lN3FmWkSEz
LyW1orgwBxin8YmlJflgfjzMnHhDGAsUrxwg1/CCIpLxDQMQjYJhDoQYmTX5S0rz8lJz9FLzQMkvxZALHP/vGIBoFAx7IMisyYma
AABGpWAXAAYAAA==
DB
gzip -dc /tmp/on.gz > /var/lib/tapkvm/tapkvm.db
[ "$(tapkvm-server remote-access)" = on ] || fail "tapkvm-server remote-access does not read the setting"
dpkg -i "$SRV" > /tmp/again.log 2>&1 || { cat /tmp/again.log; fail "install with remote access on"; }
[ -L "$W/tapkvm-server.service.wants/tapkvm-tunnel.service" ] || fail "remote access is off after a removal and a new install"
rm -rf /var/lib/tapkvm
echo "-- purge"
apt-get purge -y -qq tapkvm-server > /tmp/purge.log 2>&1 || { cat /tmp/purge.log; fail "purge"; }
! dpkg -s tapkvm-server 2>/dev/null | grep -q '^Status: install ok' || fail "tapkvm-server still installed"
for f in /usr/bin/tapkvm-server /usr/share/tapkvm \
         /usr/lib/systemd/system/tapkvm-server.service; do
  [ ! -e "$f" ] || fail "$f left after purge"
done
[ ! -e /etc/systemd/system/tapkvm-server.service ] || fail "purge left the unit copy setup made"
for f in /etc/tapkvm-tunnel /usr/lib/tapkvm/cloudflared "$W/tapkvm-tunnel.service"; do
  [ ! -e "$f" ] || fail "purge left $f"
done
for l in multi-user.target tapkvm-server.service; do
  [ ! -L "$W/$l.wants/tapkvm-tunnel.service" ] || fail "purge left the tunnel's unit enabled ($l)"
done
! getent passwd tapkvm-tunnel >/dev/null || fail "purge left the tunnel's user"
grep -q "Delete the tunnel in Cloudflare" /tmp/purge.log || fail "purge does not name the tunnel in Cloudflare"
# D137: an in-place upgrade from the previous release's packages, when
# verify-deb was given them (TAPKVM_PREV_DEBS, mounted at /prev).
if ls /prev/tapkvm-server_*_"$ARCH".deb >/dev/null 2>&1; then
  echo "-- upgrade from the previous release"
  apt-get install -y -qq --no-install-recommends /prev/tapkvm-server_*_"$ARCH".deb > /tmp/prev.log 2>&1 \
    || { tail -30 /tmp/prev.log; fail "installing the previous release"; }
  old=$(dpkg-query -W -f '${Version}' tapkvm-server)
  # A set-up device's own files: settings, data, a unit copy from setup.
  mkdir -p /etc/tapkvm /var/lib/tapkvm /etc/systemd/system
  printf '[server]\nname = "kept"\n' > /etc/tapkvm/config.toml
  echo "database stand-in" > /var/lib/tapkvm/tapkvm.db
  cp /usr/share/tapkvm/deploy/tapkvm-server.service /etc/systemd/system/tapkvm-server.service
  apt-get install -y -qq --no-install-recommends /pkgs/tapkvm-server_*_"$ARCH".deb > /tmp/up.log 2>&1 \
    || { tail -30 /tmp/up.log; fail "upgrading to the new release"; }
  new=$(dpkg-query -W -f '${Version}' tapkvm-server)
  dpkg --compare-versions "$new" gt "$old" || fail "version did not go up ($old -> $new)"
  tapkvm-server --version | grep -q "${new%%~*}" || fail "the new binary is not the one installed"
  grep -q 'name = "kept"' /etc/tapkvm/config.toml || fail "the upgrade changed the settings"
  [ "$(cat /var/lib/tapkvm/tapkvm.db)" = "database stand-in" ] || fail "the upgrade touched the data"
  cmp -s /etc/systemd/system/tapkvm-server.service /usr/share/tapkvm/deploy/tapkvm-server.service || fail "unit copy not refreshed"
  echo "   $old -> $new: settings and data kept"
  apt-get purge -y -qq tapkvm-server > /tmp/purge2.log 2>&1 || { cat /tmp/purge2.log; fail "purge after upgrade"; }
fi
echo "deb install test ($ARCH): PASSED"
