#!/usr/bin/env bash
# Test of the tunnel's token and unit in the install and remove scripts: --reset,
# uninstall.sh, the scripts of the .deb and the scriptlets of the .rpm. Remote access
# that is on stays on after an update and after a removal and a new install, also when the
# removal was done by 1.4.0. A token that is only left over turns nothing on: the database
# decides. A reset and a purge leave no token.
# Each script runs as a copy with its system paths in a temporary folder. The real
# systemctl makes and removes the links there (--root). The other programs are stand-ins.
# No root needed, nothing outside the temporary folder changes.
# `fail` ends the test, so `A && B || fail` is safe.
# The stand-ins expand their variables when they run.
# shellcheck disable=SC2015,SC2016
set -euo pipefail
cd "$(dirname "$0")/../.."
SYSTEMCTL=$(command -v systemctl) || { echo "skipped: no systemctl on this computer"; exit 0; }
export SYSTEMCTL
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
R=$T/root; export R
fail() { echo "FAIL: $*" >&2; sed 's/^/  | /' "$T/out" >&2 2>/dev/null || true; exit 1; }
n=0; ok() { n=$((n + 1)); }

# The stand-ins. systemctl: is-active reads a file, start and stop write it.
mkdir -p "$T/bin"
cat > "$T/bin/systemctl" <<'EOS'
#!/bin/sh
echo "systemctl $*" >> "$R/calls"
for a in "$@"; do u=${a%.service}; done
case "$1" in
  is-active) [ -e "$R/active/$u" ] ;;
  stop) shift; for u in "$@"; do rm -f "$R/active/${u%.service}"; done ;;
  disable)
    [ "${2:-}" != --now ] || { rm -f "$R/active/$u"; }
    "$SYSTEMCTL" --root="$R" disable "$u.service" ;;
  is-enabled|enable|reenable|add-wants) "$SYSTEMCTL" --root="$R" "$@" ;;
  list-unit-files) for f in "$R"/etc/systemd/system/tapkvm-*; do [ ! -f "$f" ] || echo "${f##*/} enabled"; done ;;
esac
EOS
cat > "$T/bin/getent" <<'EOS'
#!/bin/sh
grep -q "^$2:" "$R/$1"
EOS
printf '#!/bin/sh\nsed -i "/^$1:/d" "$R/passwd"\n' > "$T/bin/userdel"
printf '#!/bin/sh\nsed -i "/^$1:/d" "$R/group"\n' > "$T/bin/groupdel"
printf '#!/bin/sh\necho 0\n' > "$T/bin/id"
for c in nft iptables ip6tables rpm findmnt nmcli umount; do printf '#!/bin/sh\nexit 1\n' > "$T/bin/$c"; done
chmod +x "$T/bin/"*

# rooted SRC DEST: a copy of the script with each system path below $R. A path that
# the pattern misses stops the test before the copy runs.
rooted() {
  sed -E '1!s@(^|[^A-Za-z0-9_.}$/])/(etc|var|usr|opt|root|run|mnt)([/ "'"'"';:,)]|$)@\1%ROOT%/\2\3@g' "$1" > "$2"
  ! sed '1d; s@%ROOT%/@@g; s@\$[A-Z_]*/@@g; s@^[[:space:]]*#.*@@' "$2" | grep -nE '(^|[^A-Za-z0-9_.}$/%])/(etc|var|usr|opt|root|run|mnt)/' \
    || fail "$1: a system path is not in the temporary folder"
  sed -i "s@%ROOT%@$R@g" "$2"
}
mkdir -p "$T/s"
for f in lib 12-reset update-keys; do rooted "scripts/install/$f.sh" "$T/s/$f.sh"; done
rooted scripts/uninstall.sh "$T/s/uninstall.sh"
for f in prerm postinst postrm; do rooted "packaging/deb/tapkvm-server/$f" "$T/s/deb-$f"; done
for f in post preun postun; do
  { echo '#!/bin/sh'; awk -v s="%$f" '/^%/ { p = ($0 == s); next } p' packaging/rpm/tapkvm-server.spec.in; } > "$T/s/spec"
  [ "$(wc -l < "$T/s/spec")" -gt 2 ] || fail "the .rpm has no %$f"
  rooted "$T/s/spec" "$T/s/rpm-$f"
done

run() { PATH="$T/bin:$PATH" "$@" > "$T/out" 2>&1 || fail "'$*' ended with an error"; }
step() { # step 'commands' with the helpers of the installer, as setup-pi.sh sources them
  run bash -c "set -euo pipefail; REPO=$PWD RESET=1 ASSUME_YES=1 RESET_CONFIRMED=1; source '$T/s/lib.sh'; $1"
}
U=$R/etc/systemd/system/tapkvm-tunnel.service
TOKEN=$R/etc/tapkvm-tunnel/token
CF=$R/usr/lib/tapkvm/cloudflared
wants() { [ -L "$R/etc/systemd/system/$1.wants/tapkvm-tunnel.service" ]; }
on() { [ -s "$TOKEN" ] && [ -f "$U" ] && wants tapkvm-server.service; }
off() { [ ! -e "${TOKEN%/token}" ] && [ ! -e "$U" ] && ! wants tapkvm-server.service && ! wants multi-user.target; }

DB=$R/var/lib/tapkvm/tapkvm.db
program() { # the stand-in for tapkvm-server reads the stand-in for the database, as the real one does
  mkdir -p "$R/usr/local/bin" "$R/usr/bin"
  cat > "$R/usr/local/bin/tapkvm-server" <<'EOS'
#!/bin/sh
[ "$1" = remote-access ] || exit 0
[ "$TAPKVM_CONFIG" = "$R/etc/tapkvm/config.toml" ] || { echo "the wrong settings file" >&2; exit 1; }
if grep -qsx "tunnel.enabled=1" "$R/var/lib/tapkvm/tapkvm.db"; then echo on; else echo off; fi
EOS
  chmod +x "$R/usr/local/bin/tapkvm-server"; cp "$R/usr/local/bin/tapkvm-server" "$R/usr/bin/tapkvm-server"
}
box() { # box on|off: a set-up device, with remote access on or off
  rm -rf "$R"
  mkdir -p "$R/active" "$R/etc/systemd/system" "$R/etc/tapkvm" "$R/var/lib/tapkvm" "$R/run/systemd/system" "$R/usr/local/bin" \
    "$R/usr/lib/systemd/system" "$R/usr/share/tapkvm"
  cp -r deploy "$R/usr/share/tapkvm/deploy"
  echo "[server]" > "$R/etc/tapkvm/config.toml"; program; echo "tunnel.enabled=0" > "$DB"
  cp deploy/tapkvm-server.service deploy/tapkvm-netd.service "$R/etc/systemd/system/"
  printf 'tapkvm:x\n' > "$R/passwd"; touch "$R/active/tapkvm-server" "$R/active/tapkvm-netd"
  cp "$R/passwd" "$R/group"
  [ "$1" = on ] || return 0
  mkdir -p "${TOKEN%/token}" "${CF%/cloudflared}"
  echo "tunnel.enabled=1" > "$DB"
  echo token > "$TOKEN"; echo bin > "$CF"; echo bin > "$CF.prev"
  cp deploy/tapkvm-tunnel.service "$U"
  echo "tapkvm-tunnel:x" >> "$R/passwd"; cp "$R/passwd" "$R/group"
  touch "$R/active/tapkvm-tunnel"
  "$SYSTEMCTL" --root="$R" enable tapkvm-tunnel.service 2>/dev/null
  on || fail "the test device has no remote access"
}

left_over() { # a device with remote access off, and the token that 1.4.0 left on it
  box on; rm -f "$U" "$R"/etc/systemd/system/*.wants/tapkvm-tunnel.service "$R/active/tapkvm-tunnel"
  echo "tunnel.enabled=0" > "$DB"
}
dormant() { [ -s "$TOKEN" ] && ! wants tapkvm-server.service && ! wants multi-user.target; }

# --- setup-pi.sh --reset
box on; step "source '$T/s/12-reset.sh'"
off || fail "--reset left the tunnel's token or unit"; ok
[ ! -e "$R/active/tapkvm-tunnel" ] || fail "--reset did not stop the tunnel"; ok
grep -q "Delete the tunnel in Cloudflare" "$T/out" || fail "--reset does not name the tunnel in Cloudflare"; ok
step tunnel_setup
off || fail "the last step of the installer made the tunnel's unit again after --reset"; ok
box off; step "source '$T/s/12-reset.sh'"
! grep -qi "cloudflare" "$T/out" || fail "--reset names a tunnel on a device without remote access"; ok

# --- an update
box on; echo "# stale copy" >> "$U"; step tunnel_setup
on && cmp -s "$U" deploy/tapkvm-tunnel.service || fail "an update does not refresh the unit or turns it off"; ok
box off; step tunnel_setup
off || fail "an update made a tunnel on a device with remote access off"; ok
left_over; step tunnel_setup
dormant && [ ! -e "$U" ] || fail "a left-over token turned the tunnel on, although remote access is off"; ok
grep -q "remote access is off" "$T/out" || fail "the installer does not name the token that is left over"; ok
rm -f "$DB"; step tunnel_setup
dormant && [ ! -e "$U" ] || fail "a left-over token turned the tunnel on on a device without a database"; ok
printf '#!/bin/sh\nexit 2\n' > "$R/usr/local/bin/tapkvm-server"; step tunnel_setup
dormant && [ ! -e "$U" ] || fail "a program that cannot tell the setting turned the tunnel on"; ok
grep -qx tunnel_setup scripts/install/80-services.sh || fail "80-services.sh does not call tunnel_setup"; ok

# --- uninstall.sh
box on; run bash "$T/s/uninstall.sh" --yes
[ -s "$TOKEN" ] && [ ! -e "$U" ] || fail "uninstall.sh: the token is part of the data, the unit is not"; ok
grep -q "kept:.*/etc/tapkvm-tunnel" "$T/out" || fail "uninstall.sh does not name the token that it keeps"; ok
program; step tunnel_setup
on || fail "remote access is off after uninstall.sh and a new install"; ok
run bash "$T/s/uninstall.sh" --purge --yes
off || fail "uninstall.sh --purge left the tunnel's token"; ok
[ ! -e "${CF%/cloudflared}" ] || fail "uninstall.sh --purge left cloudflared"; ok
! grep -q tapkvm "$R/passwd" "$R/group" || fail "uninstall.sh --purge left a user or a group"; ok
grep -q "Delete the tunnel in Cloudflare" "$T/out" || fail "--purge does not name the tunnel in Cloudflare"; ok

# uninstall.sh of 1.4.0 removed the unit, and kept the token and the database.
box on; rm -f "$U" "$R"/etc/systemd/system/*.wants/tapkvm-tunnel.service; step tunnel_setup
on || fail "remote access is off after the uninstall.sh of 1.4.0 and a new install"; ok

# --- the .deb: remove, install again, purge
box on; run sh "$T/s/deb-prerm" remove
! wants multi-user.target && ! wants tapkvm-server.service || fail ".deb: the tunnel's unit is still enabled after the removal"; ok
[ ! -e "$R/active/tapkvm-tunnel" ] || fail ".deb: the tunnel still runs after the removal"; ok
run sh "$T/s/deb-postrm" remove
[ -s "$TOKEN" ] && grep -q "Kept $R/etc/tapkvm-tunnel" "$T/out" || fail ".deb: the removal does not keep and name the token"; ok
run sh "$T/s/deb-postinst" configure 1.4.0
on || fail ".deb: remote access is off after a removal and a new install"; ok
! wants multi-user.target || fail ".deb: the tunnel starts at boot although the server does not"; ok
run sh "$T/s/deb-prerm" upgrade 1.4.2
on || fail ".deb: an upgrade turned remote access off"; ok
run sh "$T/s/deb-prerm" remove; run sh "$T/s/deb-postrm" purge
off || fail ".deb: purge left the tunnel's token or unit"; ok
[ ! -e "${CF%/cloudflared}" ] && ! grep -q tapkvm-tunnel "$R/passwd" "$R/group" || fail ".deb: purge left cloudflared or its user"; ok
grep -q "Delete the tunnel in Cloudflare" "$T/out" || fail ".deb: purge does not name the tunnel in Cloudflare"; ok
box off; run sh "$T/s/deb-postinst" configure 1.4.0
off || fail ".deb: a tunnel on a device with remote access off"; ok

# --reset of 1.4.0 left the token and the unit; then the package was removed and installed.
left_over; cp deploy/tapkvm-tunnel.service "$U"; run sh "$T/s/deb-postinst" configure 1.4.0
dormant || fail ".deb: a left-over token turned the tunnel on, although remote access is off"; ok
# The scripts of 1.4.0 left the unit enabled at a removal.
box on; run sh "$T/s/deb-postinst" configure 1.4.0
on || fail ".deb: remote access is off after an update from 1.4.0"; ok

# --- the .rpm: remove, install again
box on; run sh "$T/s/rpm-preun" 1
on || fail ".rpm: an upgrade turned remote access off"; ok
run sh "$T/s/rpm-preun" 0
! wants multi-user.target && ! wants tapkvm-server.service || fail ".rpm: the tunnel's unit is still enabled after the removal"; ok
[ ! -e "$R/active/tapkvm-tunnel" ] || fail ".rpm: the tunnel still runs after the removal"; ok
run sh "$T/s/rpm-postun" 0
[ -s "$TOKEN" ] && grep -q "Kept $R/etc/tapkvm-tunnel" "$T/out" || fail ".rpm: the removal does not name the token that it keeps"; ok
run sh "$T/s/rpm-post" 1
on || fail ".rpm: remote access is off after a removal and a new install"; ok
box off; run sh "$T/s/rpm-post" 2
off || fail ".rpm: a tunnel on a device with remote access off"; ok
left_over; cp deploy/tapkvm-tunnel.service "$U"; run sh "$T/s/rpm-post" 1
dormant || fail ".rpm: a left-over token turned the tunnel on, although remote access is off"; ok
box on; run sh "$T/s/rpm-post" 2
on || fail ".rpm: remote access is off after an update from 1.4.0"; ok
echo "tunnel scripts test: $n checks passed"
