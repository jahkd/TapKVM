#!/usr/bin/env bash
# Install, check and remove the built rpms in a clean container: Rocky Linux 9
# for scripts/package.sh verify-rpm, and every rpm distribution of
# scripts/test-distros.sh (dnf: Fedora, Rocky, AlmaLinux; zypper: openSUSE).
# The same checks as packaging/deb/test-install.sh.
#   usage (in container): test-install.sh ARCH   with the packages at /pkgs,
#   optionally the previous release's at /prev (upgrade test, D137) and
#   TAPKVM_EXPECT_VERSION=<version> (the binaries must report it, D142).
set -euo pipefail
ARCH="$1"
fail() { echo "FAIL: $*" >&2; exit 1; }
if command -v zypper >/dev/null; then
  # openSUSE: our packages aren't signed with a key zypper knows (the release
  # is signed as a whole, SHA256SUMS.sig), so local files are allowed unsigned.
  pm_install() { zypper -n --no-gpg-checks install --allow-unsigned-rpm "$@"; }
  # The Tumbleweed image skips documentation (/usr/etc/zypp/zypp.conf.d/
  # excludedocs.conf, like dnf's tsflags=nodocs below); a normal system keeps it.
  # A file of the same name under /etc overrides it.
  mkdir -p /etc/zypp/zypp.conf.d
  printf '[main]\nrpm.install.excludedocs = no\n' > /etc/zypp/zypp.conf.d/excludedocs.conf
  pm_remove() { zypper -n remove "$@"; }
else
  # Container images skip documentation (tsflags=nodocs); a normal system keeps it.
  pm_install() { dnf -y --setopt=tsflags= install "$@"; }
  pm_remove() { dnf -q -y remove "$@"; }
fi
pm_install systemd /pkgs/tapkvm-server-*."$ARCH".rpm /pkgs/tapkvm-client-*."$ARCH".rpm > /tmp/dnf.log 2>&1 \
  || { tail -40 /tmp/dnf.log; fail "install"; }
grep -q "sudo /usr/share/tapkvm/setup-pi.sh" /tmp/dnf.log || fail "%post did not print the next step"
echo "-- versions"
tapkvm-server --version
tapkvm-client --version
if [ -n "${TAPKVM_EXPECT_VERSION:-}" ]; then
  for b in tapkvm-server tapkvm-client; do
    # The last word, without awk: a bare image (openSUSE Tumbleweed) has none.
    v=$($b --version) || fail "$b --version"
    [ "${v##* }" = "$TAPKVM_EXPECT_VERSION" ] || fail "$b --version is not $TAPKVM_EXPECT_VERSION ($v)"
  done
fi
rpm -q tapkvm-server tapkvm-client >/dev/null || fail "rpm -q"
# The shipped scripts (installer, uninstaller) run awk: the package brings it.
command -v awk >/dev/null || fail "awk missing after the install (a dependency of tapkvm-server)"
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
pm_remove tapkvm-server tapkvm-client > /tmp/rm.log 2>&1 || { cat /tmp/rm.log; fail "remove"; }
for f in /usr/bin/tapkvm-server /usr/bin/tapkvm-client /usr/share/tapkvm \
         /usr/lib/systemd/system/tapkvm-server.service /usr/lib/systemd/system/tapkvm-client-tv.service /var/lib/tapkvm-tv; do
  [ ! -e "$f" ] || fail "$f left after remove"
done
# D142: an in-place upgrade from the previous release, when given (/prev).
if ls /prev/tapkvm-server-*."$ARCH".rpm >/dev/null 2>&1; then
  echo "-- upgrade from the previous release"
  pm_install /prev/tapkvm-server-*."$ARCH".rpm /prev/tapkvm-client-*."$ARCH".rpm > /tmp/prev.log 2>&1 \
    || { tail -30 /tmp/prev.log; fail "installing the previous release"; }
  old=$(rpm -q --qf '%{VERSION}' tapkvm-server)
  mkdir -p /etc/tapkvm /var/lib/tapkvm /etc/systemd/system
  printf '[server]\nname = "kept"\n' > /etc/tapkvm/config.toml
  echo "database stand-in" > /var/lib/tapkvm/tapkvm.db
  cp /usr/share/tapkvm/deploy/tapkvm-server.service /etc/systemd/system/tapkvm-server.service
  pm_install /pkgs/tapkvm-server-*."$ARCH".rpm /pkgs/tapkvm-client-*."$ARCH".rpm > /tmp/up.log 2>&1 \
    || { tail -30 /tmp/up.log; fail "upgrading to the new release"; }
  new=$(rpm -q --qf '%{VERSION}' tapkvm-server)
  [ "$(printf '%s\n%s\n' "$old" "$new" | sort -V | tail -1)" = "$new" ] && [ "$new" != "$old" ] || fail "version did not go up ($old -> $new)"
  tapkvm-server --version | grep -q "$new" || fail "the new binary is not the one installed"
  grep -q 'name = "kept"' /etc/tapkvm/config.toml || fail "the upgrade changed the settings"
  [ "$(cat /var/lib/tapkvm/tapkvm.db)" = "database stand-in" ] || fail "the upgrade touched the data"
  [ "$(rpm -q tapkvm-server tapkvm-client | grep -c -v 'not installed')" = 2 ] || fail "not both installed"
  echo "   $old -> $new: settings and data kept"
  pm_remove tapkvm-server tapkvm-client > /tmp/rm2.log 2>&1 || { cat /tmp/rm2.log; fail "remove after upgrade"; }
fi
echo "rpm install test ($ARCH): PASSED"
