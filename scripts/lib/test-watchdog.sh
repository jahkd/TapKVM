#!/usr/bin/env bash
# Test of scripts/lib/watchdog.sh (D134, D142) with a mocked systemctl, sync
# and systemd-analyze, under a temporary root. No root needed. Cases:
#  a) systemd already uses 1 min (set outside /etc, like Raspberry Pi OS):
#     nothing written, nothing re-executed
#  b) watchdog off (0): drop-in written with 60 s, synced, NEED_REBOOT=1,
#     no daemon-reexec
#  c) a second run is a no-op
#  d) generic/x86-64, or no /dev/watchdog0: nothing happens
# In every case `daemon-reexec` must never reach systemctl.
set -euo pipefail
cd "$(dirname "$0")/../.."
REPO=$PWD
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; [ -f "$T/calls" ] && sed 's/^/    calls: /' "$T/calls" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }

mkdir -p "$T/mock"
cat > "$T/mock/systemctl" <<EOF
#!/bin/sh
echo "systemctl \$*" >> "$T/calls"
case "\$*" in
  "show -p RuntimeWatchdogUSec --value") cat "$T/effective" 2>/dev/null; exit 0 ;;
esac
exit 0
EOF
cat > "$T/mock/systemd-analyze" <<EOF
#!/bin/sh
echo "systemd-analyze \$*" >> "$T/calls"
exit 1
EOF
cat > "$T/mock/sync" <<EOF
#!/bin/sh
echo "sync \$*" >> "$T/calls"
exit 0
EOF
chmod +x "$T/mock/"*
export PATH="$T/mock:$PATH"

run() { # run BOARD: source the library in a fresh shell and print NEED_REBOOT
  WATCHDOG_ROOT="$T/root" TAPKVM_BOARD_ID="$1" bash -c '
    NEED_REBOOT=0
    source "$0/scripts/lib/watchdog.sh"
    watchdog_setup >> "$1/out"
    echo "$NEED_REBOOT"' "$REPO" "$T"
}
reset() { rm -rf "$T/root" "$T/calls" "$T/out" "$T/effective"; mkdir -p "$T/root/dev" "$T/root/etc/systemd"; : > "$T/root/dev/watchdog0"; : > "$T/calls"; }
F="$T/root/etc/systemd/system.conf.d/tapkvm-watchdog.conf"
no_reexec() { ! grep -q "daemon-reexec" "$T/calls" || fail "$1: daemon-reexec was called"; }

# a) already on (1 min from a file outside /etc): left alone.
reset; printf '1min' > "$T/effective"
nr=$(run raspberrypi/pi-zero-w)
[ ! -e "$F" ] || fail "a: a drop-in was written although the watchdog is on"; ok
[ "$nr" = 0 ] || fail "a: NEED_REBOOT=$nr"; ok
grep -q "already on" "$T/out" || fail "a: no message"; ok
no_reexec a; ok

# b) off: written with 60 s, synced, reboot asked, no re-exec.
reset; printf '0' > "$T/effective"
nr=$(run raspberrypi/pi-zero-w)
[ -f "$F" ] || fail "b: no drop-in"; ok
grep -qx 'RuntimeWatchdogSec=60s' "$F" || fail "b: not 60s: $(cat "$F")"; ok
grep -qx 'RebootWatchdogSec=2min' "$F" || fail "b: RebootWatchdogSec missing"; ok
[ "$(stat -c %a "$F")" = 644 ] || fail "b: mode $(stat -c %a "$F")"; ok
for leftover in "$T/root/etc/systemd/system.conf.d/"*tmp*; do [ -e "$leftover" ] && fail "b: temp file left: $leftover"; done; ok
grep -q "^sync" "$T/calls" || fail "b: sync not called"; ok
[ "$nr" = 1 ] || fail "b: NEED_REBOOT=$nr"; ok
no_reexec b; ok
# infinity counts as off too
reset; printf 'infinity' > "$T/effective"
[ "$(run raspberrypi/pi-3b)" = 1 ] && [ -f "$F" ] || fail "b: infinity not treated as off"; ok

# c) a second run is a no-op: same bytes, no reboot asked, no re-exec.
reset; printf '0' > "$T/effective"
run raspberrypi/pi-zero-w >/dev/null
sum1=$(sha256sum "$F"); : > "$T/calls"
nr=$(run raspberrypi/pi-zero-w)
[ "$(sha256sum "$F")" = "$sum1" ] || fail "c: file changed"; ok
[ "$nr" = 0 ] || fail "c: NEED_REBOOT=$nr on the second run"; ok
! grep -q "^sync" "$T/calls" || fail "c: wrote again"; ok
no_reexec c; ok

# d) a PC, or no watchdog device: nothing at all.
reset; printf '0' > "$T/effective"
nr=$(run generic/x86-64)
[ ! -e "$F" ] && [ "$nr" = 0 ] && [ ! -s "$T/calls" ] || fail "d: generic/x86-64 was changed"; ok
reset; rm "$T/root/dev/watchdog0"; printf '0' > "$T/effective"
nr=$(run raspberrypi/pi-zero-w)
[ ! -e "$F" ] && [ "$nr" = 0 ] && [ ! -s "$T/calls" ] || fail "d: no /dev/watchdog0 but changed"; ok

# The installer must never re-execute systemd for the watchdog.
! grep -n "daemon-reexec" scripts/install/80-services.sh scripts/lib/watchdog.sh | grep -v '^\S*:\s*#' | grep -v "Never\|never" || fail "daemon-reexec in the installer"; ok
# The installer's reboot prompt reads NEED_REBOOT after the watchdog step set it.
svc="$REPO/scripts/install/80-services.sh"
setup_line=$(grep -n '^watchdog_setup$' "$svc" | cut -d: -f1)
prompt_line=$(grep -nF "if [ \"\$NEED_REBOOT\" = 1 ]" "$svc" | cut -d: -f1)
[ -n "$setup_line" ] && [ -n "$prompt_line" ] && [ "$setup_line" -lt "$prompt_line" ] \
  || fail "80-services.sh must run watchdog_setup before its NEED_REBOOT prompt ($setup_line, $prompt_line)"; ok
echo "watchdog: $n checks passed"
