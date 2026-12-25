#!/usr/bin/env bash
# The full-screen screen after an update, with a real service of the user (D198),
# run by scripts/check.sh. systemd stops everything in a service when its main process
# ends: a client that started its new version and ended itself took the screen away.
# The service is temporary and has a name of its own. The client is a stand-in, no
# window opens. Without a user session the test is skipped.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if ! systemctl --user show-environment >/dev/null 2>&1; then echo "full-screen service: skipped (no user session of systemd)"; exit 0; fi
T=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-kiosk-unit.XXXXXX")
U="tapkvm-test-kiosk-$$-$RANDOM"
clean() { systemctl --user stop "$U.service" >/dev/null 2>&1 || true; systemctl --user reset-failed "$U.service" >/dev/null 2>&1 || true; }
trap 'clean; rm -rf -- "$T"' EXIT
fail() { echo "FAIL: $*" >&2; cat "$T/log" >&2 || true; exit 1; }
n=0; ok() { n=$((n + 1)); }

# The stand-in: version 1 "installs" version 2 over itself and ends as $1 says.
# Version 2 plays until $T/quit is there.
client() {
  cat > "$T/tapkvm-client" <<EOF
#!/bin/sh
echo "v1 \$*" >> "$T/log"
printf '#!/bin/sh\necho "v2 \$*" >> "$T/log"; echo \$\$ > "$T/pid"\nwhile [ ! -e "$T/quit" ]; do sleep 0.1; done\nexit 0\n' > "$T/new"
chmod 755 "$T/new"; mv "$T/new" "\$0"
$1
EOF
  chmod 755 "$T/tapkvm-client"; rm -f "$T/quit" "$T/pid"; : > "$T/log"
}
# Start launcher $1 as the service does.
start() {
  clean
  systemd-run --user --quiet --unit="$U" -p Restart=on-failure -p RestartSec=1 -p StartLimitIntervalSec=0 \
    -E HOME="$T" -E TAPKVM_CLIENT_BIN="$T/tapkvm-client" -E TAPKVM_KIOSK_PAUSE=1 "$1" 192.0.2.7
}
until_true() { for _ in $(seq 80); do if "$@"; then return 0; fi; sleep 0.1; done; return 1; }
plays() { [ -s "$T/pid" ] && kill -0 "$(cat "$T/pid")" 2>/dev/null; }
gone() { ! systemctl --user is-active --quiet "$U.service"; }
prop() { systemctl --user show -p "$1" --value "$U.service"; }

# ---- the fault, as it was: the new version is started, the old one ends with 0
# shellcheck disable=SC2016  # the written script expands these
client '"$0" "$@" & sleep 0.5; exit 0'
start "$HERE/tapkvm-client-kiosk"
until_true gone || fail "the service with a clean end is still active"
! plays || fail "the fault is not there: a child outlives its service on this system"; ok

# ---- exit 86: the launcher starts the new version, the service never ends
client 'exit 86'
start "$HERE/tapkvm-client-kiosk"
until_true plays || fail "the new version does not play"
sleep 1.5
plays && [ "$(prop ActiveState)" = active ] && [ "$(prop NRestarts)" = 0 ] || fail "the screen did not stay on: $(prop ActiveState), $(prop NRestarts)"
[ "$(cat "$T/log")" = "$(printf 'v1 --fullscreen 192.0.2.7\nv2 --fullscreen 192.0.2.7')" ] || fail "starts"
# Quit by a person ends the screen, and it stays off.
touch "$T/quit"
until_true gone || fail "Quit did not end the service"
sleep 1.5; gone && [ "$(grep -c v2 "$T/log")" = 1 ] || fail "started again after Quit"; ok

# ---- a launcher of an older version passes the code on: systemd starts it again
# shellcheck disable=SC2016  # the written script expands these
printf '#!/bin/sh\n"$TAPKVM_CLIENT_BIN" --fullscreen "$@"\nexit $?\n' > "$T/old-launcher"; chmod 755 "$T/old-launcher"
client 'exit 86'
start "$T/old-launcher"
until_true plays || fail "with an older launcher the new version does not play"
[ "$(prop NRestarts)" = 1 ] || fail "restarts: $(prop NRestarts)"
touch "$T/quit"; until_true gone || fail "Quit with an older launcher"; ok

echo "full-screen service: $n checks passed"
