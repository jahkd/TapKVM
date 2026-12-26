#!/usr/bin/env bash
# Test of setup-pi.sh --reset (scripts/install/12-reset.sh): the installed
# program records the reset before the data folder goes, the saved audit trail
# stays, and a failure does not stop the reset. The step runs on a copy with
# each system path in a temporary folder. systemctl, nmcli and findmnt are
# stand-ins. No root needed, nothing outside the temporary folder changes.
# shellcheck disable=SC2015
set -euo pipefail
cd "$(dirname "$0")/../.."
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; [ ! -f "$T/out" ] || sed 's/^/  /' "$T/out" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }

mkdir -p "$T/stubs"
for c in systemctl nmcli findmnt umount; do printf '#!/bin/sh\nexit 1\n' > "$T/stubs/$c"; done
chmod +x "$T/stubs/"*
# Every absolute system path of the step goes below $T/fs.
sed -E "s#(^|[ '\"=(])/(var|etc|root|run|opt|mnt|usr)/#\1$T/fs/\2/#g" scripts/install/12-reset.sh > "$T/step.sh"
left=$(grep -vE '^[[:space:]]*#' "$T/step.sh" | grep -oE "(^|[ '\"=(])/(var|etc|root|run|opt|mnt|usr)/" || true)
[ -z "$left" ] || fail "a system path is still in the copy of the step"; ok

# $1: what the installed program does ("" = not installed).
reset() {
  rm -rf "$T/fs"
  mkdir -p "$T/fs/"{var/lib/tapkvm,etc/tapkvm,root,run,opt/tapkvm,mnt,usr/local/bin}
  echo db > "$T/fs/var/lib/tapkvm/tapkvm.db"; echo cfg > "$T/fs/etc/tapkvm/config.toml"
  [ -z "${BEFORE:-}" ] || echo old > "$T/fs/var/lib/tapkvm/$BEFORE"
  if [ -n "$1" ]; then
    printf '#!/bin/sh\nD=%s/fs\n%s\n' "$T" "$1" > "$T/fs/usr/local/bin/tapkvm-server"
    chmod +x "$T/fs/usr/local/bin/tapkvm-server"
  fi
  PATH="$T/stubs:$PATH" RESET=1 ASSUME_YES=1 RESET_CONFIRMED=1 bash -c "
    set -euo pipefail
    say() { echo \"\$*\"; }; info() { echo \"\$*\"; }; warn() { echo \"warning: \$*\"; }; die() { echo \"die: \$*\"; exit 1; }
    wifi_choice_forget() { :; }; tunnel_forget() { :; }
    source '$T/step.sh'" > "$T/out" 2>&1 || fail "the reset stopped"
  [ ! -e "$T/fs/var/lib/tapkvm" ] && [ ! -e "$T/fs/etc/tapkvm" ] || fail "the data is still there"
}
kept() { find "$T/fs/root" -name 'factory-reset-*.audit.jsonl'; }

# shellcheck disable=SC2016
reset '[ -f "$D/var/lib/tapkvm/tapkvm.db" ] || exit 9
echo "$TAPKVM_CONFIG $*" > "$D/root/args"
echo "{}" > "$D/var/lib/tapkvm/factory-reset-1800000000.audit.jsonl"'
[ "$(cat "$T/fs/root/args" 2>/dev/null)" = "$T/fs/etc/tapkvm/config.toml --data-dir $T/fs/var/lib/tapkvm factory-reset --yes" ] \
  || fail "the reset was not recorded before the data went"; ok
f=$(kept); [ -f "$f" ] || fail "the saved audit trail is gone"; ok
[ "$(stat -c %a "$f")" = 600 ] || fail "others can read the saved audit trail"; ok
grep -qF "/root/factory-reset-1800000000.audit.jsonl" "$T/out" || fail "the output does not name the file"; ok
reset 'exit 1'
grep -q "^warning: " "$T/out" || fail "a failure gives no warning"; ok
# The program ends well but saves no file: a full disk, or a database that does not open.
reset 'echo "the audit trail could not be saved: no space left"; echo "next: sudo tapkvm-server init"'
grep -q "^warning: .*no copy of the audit trail" "$T/out" || fail "a lost audit trail gives no warning"; ok
grep -q "^warning: .*no space left" "$T/out" || fail "the reason is not shown"; ok
grep -q "next: " "$T/out" && fail "a step for the person that the installer does itself"; ok
# shellcheck disable=SC2016
OLD='echo old > "$D/var/lib/tapkvm/factory-reset-1.audit.jsonl"'
reset "$OLD"   # a file of an earlier reset is no copy: here the program made it, so it counts
grep -q "no copy of the audit trail" "$T/out" && fail "a new file gives a warning"; ok
BEFORE="factory-reset-1.audit.jsonl" reset 'exit 0'
grep -q "^warning: .*no copy of the audit trail" "$T/out" || fail "the file of an earlier reset hides the loss"; ok
[ -f "$T/fs/root/factory-reset-1.audit.jsonl" ] || fail "the file of an earlier reset is gone"; ok
# shellcheck disable=SC2016
reset 'echo "{}" > "$D/var/lib/tapkvm/factory-reset-2.audit.jsonl"
echo "the audit collector did not get the reset (timed out). The saved file has it"'
grep -q "^warning: .*collector did not get the reset" "$T/out" || fail "nobody hears about the collector"; ok
grep -q "no copy of the audit trail" "$T/out" && fail "a wrong warning"; ok
reset ''
grep -q "^warning: " "$T/out" && fail "a warning without an installed program"; ok
echo "reset-record test: $n checks passed"
