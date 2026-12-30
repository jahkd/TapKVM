#!/usr/bin/env bash
# Test of scripts/lib/package-program.sh (D224): which program stays at an upgrade of the
# .deb or .rpm, and which service needs no restart. No root.
set -euo pipefail
cd "$(dirname "$0")/../.."
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
mkdir -p "$T/usr/bin" "$T/usr/local/bin" "$T/mock" "$T/proc/7"
export TAPKVM_ROOT=$T TAPKVM_PROC=$T/proc PATH="$T/mock:$PATH"
L=$T/usr/local/bin/tapkvm-server
program() { rm -f "$2"; printf '#!/bin/sh\necho "tapkvm-server %s"\n' "$1" > "$2"; chmod 755 "$2"; }
run() { sh scripts/lib/package-program.sh "$@"; }
# PACKAGE  PROGRAM  RESULT
while read -r new old want; do
  program "$new" "$T/usr/bin/tapkvm-server"; program "$old" "$L"
  run link > "$T/out"
  if [ "$want" = link ]; then [ "$(readlink "$L")" = /usr/bin/tapkvm-server ]; else [ ! -L "$L" ] && grep -q "$old from an update package stays" "$T/out"; fi ||
    fail "package $new over $old: not $want"; ok
done <<'C'
1.6.2 1.6.2 link
1.7.0 1.6.2 link
1.10.0 1.9.0 link
1.7.0 1.7.0-rc.1 link
1.6.2 1.7.0 stays
C
# A link and a missing program are left as they are, and so is all when the new program does not start.
rm -f "$L"; ln -s /elsewhere "$L"; run link; [ "$(readlink "$L")" = /elsewhere ] || fail "a link was changed"; ok
rm -f "$L"; run link; [ ! -e "$L" ] && [ ! -L "$L" ] || fail "a program was made"; ok
program 1.0.0 "$L"; : > "$T/usr/bin/tapkvm-server"; run link; [ ! -L "$L" ] || fail "linked to a program that does not start"; ok
# The program that runs.
program 1.6.2 "$T/usr/bin/tapkvm-server"; program 1.6.2 "$T/proc/7/exe"
printf '#!/bin/sh\ncat "%s/pid"\n' "$T" > "$T/mock/systemctl"; chmod 755 "$T/mock/systemctl"
echo 7 > "$T/pid"; run runs tapkvm-server || fail "the same program needs a restart"; ok
program 1.6.1 "$T/proc/7/exe"; ! run runs tapkvm-server || fail "an old program needs no restart"; ok
for p in 0 "" 9; do echo "$p" > "$T/pid"; ! run runs tapkvm-server 2>/dev/null || fail "MainPID '$p' counts as running"; ok; done
echo "package program: $n checks passed"
