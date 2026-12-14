#!/usr/bin/env bash
# Install test for the .debs, run INSIDE a clean Debian or Ubuntu container by
# `scripts/package.sh verify-deb ARCH` and scripts/test-distros.sh (also in CI): install with dependencies,
# check binaries, units, maintainer scripts, then purge and check nothing is left.
#   usage (in container): test-install.sh ARCH   with the packages mounted at /pkgs
set -euo pipefail
ARCH="$1"
export DEBIAN_FRONTEND=noninteractive
fail() { echo "FAIL: $*" >&2; exit 1; }
apt-get update -qq
# systemd only to run `systemd-analyze verify` on the units.
apt-get install -y -qq --no-install-recommends /pkgs/tapkvm-server_*_"$ARCH".deb /pkgs/tapkvm-client_*_"$ARCH".deb systemd \
  > /tmp/apt.log 2>&1 || { tail -40 /tmp/apt.log; fail "apt-get install"; }
grep -q "sudo /usr/share/tapkvm/setup-pi.sh" /tmp/apt.log || fail "postinst did not print the next step"
echo "-- versions"
tapkvm-server --version
tapkvm-client --version
if [ -n "${TAPKVM_EXPECT_VERSION:-}" ]; then   # D142
  for b in tapkvm-server tapkvm-client; do
    # The last word, without awk: a bare image (openSUSE Tumbleweed) has none.
    v=$($b --version) || fail "$b --version"
    [ "${v##* }" = "$TAPKVM_EXPECT_VERSION" ] || fail "$b --version is not $TAPKVM_EXPECT_VERSION ($v)"
  done
fi
for p in tapkvm-server tapkvm-client; do
  dpkg -s "$p" | grep -q '^Status: install ok installed' || fail "dpkg -s $p"
done
# The shipped scripts (installer, uninstaller) run awk: the package brings it.
command -v awk >/dev/null || fail "awk missing after the install (a dependency of tapkvm-server)"
echo "-- units"
for u in tapkvm-server tapkvm-netd tapkvm-client-tv; do
  f="/usr/lib/systemd/system/$u.service"
  [ -f "$f" ] || fail "$f missing"
  grep -q '^ExecStart=/usr/bin/tapkvm-' "$f" || fail "$f: ExecStart must use /usr/bin"
done
! grep -rq /usr/local/bin /usr/lib/systemd/system/tapkvm-*.service || fail "units reference /usr/local/bin"
out=$(systemd-analyze verify /usr/lib/systemd/system/tapkvm-*.service 2>&1 || true)
[ -z "$out" ] || { echo "$out"; fail "systemd-analyze verify"; }
[ "$(systemctl is-enabled tapkvm-client-tv.service 2>/dev/null || true)" = disabled ] || fail "tapkvm-client-tv must ship disabled"
getent passwd tapkvm-tv >/dev/null || fail "tapkvm-tv user missing"
! getent passwd tapkvm >/dev/null || fail "the server package must not create users (setup-pi.sh does)"
[ ! -e /etc/tapkvm/config.toml ] || fail "postinst must not run the setup"
echo "-- payload"
for f in /usr/share/tapkvm/setup-pi.sh /usr/share/tapkvm/scripts/setup-pi.sh /usr/share/tapkvm/scripts/install/lib.sh \
         /usr/share/tapkvm/scripts/preflight/shells.sh /usr/share/tapkvm/scripts/update-apply.sh /usr/share/tapkvm/deploy/config.example.toml \
         /usr/share/tapkvm/config.example.toml /usr/share/doc/tapkvm-server/copyright /etc/default/tapkvm-client-tv; do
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
SRV=$(for f in /pkgs/tapkvm-server_*_"$ARCH".deb; do echo "$f"; break; done)
dpkg -i "$SRV" > /tmp/upgrade.log 2>&1 || { cat /tmp/upgrade.log; fail "upgrade (dpkg -i again)"; }
ls /etc/tapkvm/update-keys/*.pub >/dev/null 2>&1 || fail "the upgrade did not bring the signing keys to /etc/tapkvm/update-keys"
cmp -s /etc/systemd/system/tapkvm-server.service /usr/share/tapkvm/deploy/tapkvm-server.service || fail "the upgrade did not refresh the unit copy"
echo "-- purge"
apt-get purge -y -qq tapkvm-server tapkvm-client > /tmp/purge.log 2>&1 || { cat /tmp/purge.log; fail "purge"; }
for p in tapkvm-server tapkvm-client; do
  ! dpkg -s "$p" 2>/dev/null | grep -q '^Status: install ok' || fail "$p still installed"
done
for f in /usr/bin/tapkvm-server /usr/bin/tapkvm-client /usr/share/tapkvm /etc/default/tapkvm-client-tv \
         /usr/lib/systemd/system/tapkvm-server.service /usr/lib/systemd/system/tapkvm-client-tv.service /var/lib/tapkvm-tv; do
  [ ! -e "$f" ] || fail "$f left after purge"
done
[ ! -e /etc/systemd/system/tapkvm-server.service ] || fail "purge left the unit copy setup made"
# D137: an in-place upgrade from the previous release's packages, when
# verify-deb was given them (TAPKVM_PREV_DEBS, mounted at /prev).
if ls /prev/tapkvm-server_*_"$ARCH".deb >/dev/null 2>&1; then
  echo "-- upgrade from the previous release"
  apt-get install -y -qq --no-install-recommends /prev/tapkvm-server_*_"$ARCH".deb /prev/tapkvm-client_*_"$ARCH".deb > /tmp/prev.log 2>&1 \
    || { tail -30 /tmp/prev.log; fail "installing the previous release"; }
  old=$(dpkg-query -W -f '${Version}' tapkvm-server)
  # A set-up device's own files: settings, data, a unit copy from setup.
  mkdir -p /etc/tapkvm /var/lib/tapkvm /etc/systemd/system
  printf '[server]\nname = "kept"\n' > /etc/tapkvm/config.toml
  echo "database stand-in" > /var/lib/tapkvm/tapkvm.db
  cp /usr/share/tapkvm/deploy/tapkvm-server.service /etc/systemd/system/tapkvm-server.service
  apt-get install -y -qq --no-install-recommends /pkgs/tapkvm-server_*_"$ARCH".deb /pkgs/tapkvm-client_*_"$ARCH".deb > /tmp/up.log 2>&1 \
    || { tail -30 /tmp/up.log; fail "upgrading to the new release"; }
  new=$(dpkg-query -W -f '${Version}' tapkvm-server)
  dpkg --compare-versions "$new" gt "$old" || fail "version did not go up ($old -> $new)"
  tapkvm-server --version | grep -q "${new%%~*}" || fail "the new binary is not the one installed"
  grep -q 'name = "kept"' /etc/tapkvm/config.toml || fail "the upgrade changed the settings"
  [ "$(cat /var/lib/tapkvm/tapkvm.db)" = "database stand-in" ] || fail "the upgrade touched the data"
  cmp -s /etc/systemd/system/tapkvm-server.service /usr/share/tapkvm/deploy/tapkvm-server.service || fail "unit copy not refreshed"
  dpkg -s tapkvm-server tapkvm-client | grep -c '^Status: install ok installed' | grep -q 2 || fail "not both installed"
  echo "   $old -> $new: settings and data kept"
  apt-get purge -y -qq tapkvm-server tapkvm-client > /tmp/purge2.log 2>&1 || { cat /tmp/purge2.log; fail "purge after upgrade"; }
fi
echo "deb install test ($ARCH): PASSED"
