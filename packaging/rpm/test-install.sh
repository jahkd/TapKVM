#!/usr/bin/env bash
# Install, check and remove the built server rpm in a clean container: Rocky Linux 9
# for scripts/package.sh verify-rpm, and every rpm distribution of
# scripts/test-distros.sh (Fedora, Rocky Linux, AlmaLinux).
# The same checks as packaging/deb/test-install.sh.
#   usage (in container): test-install.sh ARCH   with the packages at /pkgs,
#   optionally the previous release's at /prev (upgrade test, D137) and
#   TAPKVM_EXPECT_VERSION=<version> (the binaries must report it, D142).
set -euo pipefail
ARCH="$1"
fail() { echo "FAIL: $*" >&2; exit 1; }
# Container images skip documentation (tsflags=nodocs); a normal system keeps it.
pm_install() { dnf -y --setopt=tsflags= install "$@"; }
pm_remove() { dnf -q -y remove "$@"; }
pm_install systemd /pkgs/tapkvm-server-*."$ARCH".rpm > /tmp/dnf.log 2>&1 \
  || { tail -40 /tmp/dnf.log; fail "install"; }
grep -q "sudo /usr/share/tapkvm/setup-pi.sh" /tmp/dnf.log || fail "%post did not print the next step"
echo "-- versions"
tapkvm-server --version
if [ -n "${TAPKVM_EXPECT_VERSION:-}" ]; then
  # The last word, without awk: a bare image may have none.
  v=$(tapkvm-server --version) || fail "tapkvm-server --version"
  [ "${v##* }" = "$TAPKVM_EXPECT_VERSION" ] || fail "tapkvm-server --version is not $TAPKVM_EXPECT_VERSION ($v)"
fi
rpm -q tapkvm-server >/dev/null || fail "rpm -q"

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
# D194: the ARMv6 guard refuses ARMv6, and nothing else.
rpm -q --scripts tapkvm-server | awk '/^preinstall scriptlet/ {p=1; next} /scriptlet/ {p=0} p' > /tmp/pre
grep -q "this CPU is ARMv6" /tmp/pre || fail "the server package has no ARMv6 guard (%pre)"
mkdir -p /tmp/fake && printf '#!/bin/sh\necho armv6l\n' >/tmp/fake/uname && chmod +x /tmp/fake/uname
if out=$(PATH=/tmp/fake:$PATH sh /tmp/pre 2>&1); then fail "the ARMv6 guard let an ARMv6 CPU through"; fi
grep -q "this CPU is ARMv6" <<<"$out" || fail "the ARMv6 guard did not say why: $out"
sh /tmp/pre || fail "the ARMv6 guard refused this CPU"
# The shipped scripts (installer, uninstaller) run awk: the package brings it.
command -v awk >/dev/null || fail "awk missing after the install (a dependency of tapkvm-server)"
echo "-- units"
for u in tapkvm-server tapkvm-netd; do
  f="/usr/lib/systemd/system/$u.service"
  [ -f "$f" ] || fail "$f missing"
  grep -q '^ExecStart=/usr/bin/tapkvm-' "$f" || fail "$f: ExecStart must use /usr/bin"
done
! grep -rq /usr/local/bin /usr/lib/systemd/system/tapkvm-*.service || fail "units reference /usr/local/bin"
[ ! -e /etc/tapkvm/config.toml ] || fail "%post must not run the setup"
echo "-- payload: the complete installer tree"
for f in /usr/share/tapkvm/setup-pi.sh /usr/share/tapkvm/scripts/setup-pi.sh /usr/share/tapkvm/scripts/install/lib.sh \
         /usr/share/tapkvm/scripts/preflight/shells.sh /usr/share/tapkvm/scripts/update-apply.sh /usr/share/tapkvm/deploy/config.example.toml \
         /usr/share/tapkvm/config.example.toml /usr/share/doc/tapkvm-server/copyright; do
  [ -e "$f" ] || fail "$f missing"
done
ls /usr/share/tapkvm/boards/*/*/board.toml >/dev/null 2>&1 || fail "board profiles missing"
ls /usr/share/tapkvm/distros/*/os.toml >/dev/null 2>&1 || fail "OS profiles missing"
ls /usr/share/tapkvm/deploy/update-keys/*.pub >/dev/null 2>&1 || fail "update signing keys missing"
help=$(/usr/share/tapkvm/setup-pi.sh --help) || fail "setup-pi.sh --help"   # not piped into grep -q: pipefail
grep -q "installer" <<<"$help" || fail "setup-pi.sh --help does not describe the installer"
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
scriptlet() { rpm -q --scripts tapkvm-server | awk -v s="^$1 scriptlet" '$0 ~ s {p=1; next} /scriptlet/ {p=0} p' > "/tmp/$1"; [ -s "/tmp/$1" ] || fail "no $1 scriptlet"; }
scriptlet preuninstall; scriptlet postuninstall
PATH=/tmp/sd:$PATH sh /tmp/preuninstall 0 || fail "%preun"
for l in multi-user.target tapkvm-server.service; do
  [ ! -L "$W/$l.wants/tapkvm-tunnel.service" ] || fail "the removal left the tunnel's unit enabled ($l)"
done
PATH=/tmp/sd:$PATH sh /tmp/postuninstall 0 > /tmp/postun.log 2>&1 || fail "%postun"
grep -q "Kept /etc/tapkvm-tunnel" /tmp/postun.log || fail "the removal does not name the token that it keeps"
rmdir /run/systemd/system
pm_remove tapkvm-server > /tmp/rm0.log 2>&1 || { cat /tmp/rm0.log; fail "remove"; }
[ -s /etc/tapkvm-tunnel/token ] || fail "the removal deleted the tunnel's token"
mkdir -p /etc/tapkvm && echo "[server]" > /etc/tapkvm/config.toml   # a set-up device
pm_install /pkgs/tapkvm-server-*."$ARCH".rpm > /tmp/again.log 2>&1 || { tail -30 /tmp/again.log; fail "install after a removal"; }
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
scriptlet postinstall; sh /tmp/postinstall 1 > /tmp/post.log 2>&1 || { cat /tmp/post.log; fail "%post"; }
[ -L "$W/tapkvm-server.service.wants/tapkvm-tunnel.service" ] || fail "remote access is off after a removal and a new install"
rm -rf /var/lib/tapkvm
rm -rf /etc/tapkvm /etc/tapkvm-tunnel /usr/lib/tapkvm "$W/tapkvm-tunnel.service" "$W/tapkvm-server.service.wants/tapkvm-tunnel.service"
echo "-- remove"
pm_remove tapkvm-server > /tmp/rm.log 2>&1 || { cat /tmp/rm.log; fail "remove"; }
for f in /usr/bin/tapkvm-server /usr/share/tapkvm \
         /usr/lib/systemd/system/tapkvm-server.service; do
  [ ! -e "$f" ] || fail "$f left after remove"
done
# D142: an in-place upgrade from the previous release, when given (/prev).
if ls /prev/tapkvm-server-*."$ARCH".rpm >/dev/null 2>&1; then
  echo "-- upgrade from the previous release"
  pm_install /prev/tapkvm-server-*."$ARCH".rpm > /tmp/prev.log 2>&1 \
    || { tail -30 /tmp/prev.log; fail "installing the previous release"; }
  old=$(rpm -q --qf '%{VERSION}' tapkvm-server)
  mkdir -p /etc/tapkvm /var/lib/tapkvm /etc/systemd/system
  printf '[server]\nname = "kept"\n' > /etc/tapkvm/config.toml
  echo "database stand-in" > /var/lib/tapkvm/tapkvm.db
  cp /usr/share/tapkvm/deploy/tapkvm-server.service /etc/systemd/system/tapkvm-server.service
  echo "# stale copy" > /etc/systemd/system/tapkvm-tunnel.service   # remote access is on (D196)
  pm_install /pkgs/tapkvm-server-*."$ARCH".rpm > /tmp/up.log 2>&1 \
    || { tail -30 /tmp/up.log; fail "upgrading to the new release"; }
  new=$(rpm -q --qf '%{VERSION}' tapkvm-server)
  [ "$(printf '%s\n%s\n' "$old" "$new" | sort -V | tail -1)" = "$new" ] && [ "$new" != "$old" ] || fail "version did not go up ($old -> $new)"
  tapkvm-server --version | grep -q "$new" || fail "the new binary is not the one installed"
  grep -q 'name = "kept"' /etc/tapkvm/config.toml || fail "the upgrade changed the settings"
  [ "$(cat /var/lib/tapkvm/tapkvm.db)" = "database stand-in" ] || fail "the upgrade touched the data"
  # Not cmp: Rocky and Alma do not have it.
  [ "$(cat /etc/systemd/system/tapkvm-tunnel.service)" = "$(cat /usr/share/tapkvm/deploy/tapkvm-tunnel.service)" ] || fail "the upgrade did not refresh the tunnel's unit: the old address rules stay (D196)"
  echo "   $old -> $new: settings and data kept"
  pm_remove tapkvm-server > /tmp/rm2.log 2>&1 || { cat /tmp/rm2.log; fail "remove after upgrade"; }
fi
echo "rpm install test ($ARCH): PASSED"
