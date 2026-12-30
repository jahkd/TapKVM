#!/usr/bin/env bash
# Test of scripts/update-apply.sh (D89, D137) with a mocked systemctl and
# health check: a good update, a failed health check rolled back (database
# copy put back), a rollback that fails too, and a manual rollback. Then the bad
# cases: a damaged database copy or release folder, a swap that fails, a kill
# at each step, and rollbacks and updates one after the other. No root.
# shellcheck disable=SC2015 # "a && b || fail": fail ends the script
set -euo pipefail
cd "$(dirname "$0")/../.."
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; [ -f "$T/log" ] && sed 's/^/    log: /' "$T/log" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }

# Mocks: systemctl records what it is asked; curl answers after $T/fails
# failed attempts (a counter), or never when $T/never exists.
mkdir -p "$T/mock"
cat > "$T/mock/systemctl" <<EOF
#!/bin/sh
echo "systemctl \$*" >> "$T/calls"
exit 0
EOF
cat > "$T/mock/curl" <<EOF
#!/bin/sh
echo "curl \$*" >> "$T/calls"
[ -e "$T/never" ] && exit 7
# The version named in $T/dead never answers.
[ -e "$T/dead" ] && [ "\$("$T/bin/tapkvm-server")" = "\$(cat "$T/dead")" ] && exit 7
left=\$(cat "$T/fails" 2>/dev/null || echo 0)
if [ "\$left" -gt 0 ]; then echo \$((left - 1)) > "$T/fails"; exit 7; fi
exit 0
EOF
# A real sync waits for the disk of this computer.
# shellcheck disable=SC2016 # the stand-in expands $*
printf '#!/bin/sh\necho "sync $*" >> "%s"\n' "$T/syncs" > "$T/mock/sync"
chmod +x "$T/mock/systemctl" "$T/mock/curl" "$T/mock/sync"
export PATH="$T/mock:$PATH"
export TAPKVM_UPDATE_CONFIG="$T/config.toml" TAPKVM_UPDATE_BINDIR="$T/bin" TAPKVM_UPDATE_HEALTH_TRIES=2 TAPKVM_UPDATE_HEALTH_SLEEP=0

release() { # release NAME VERSION [db-copy-content]
  local d="$T/opt/releases/$1"
  mkdir -p "$d/bin"
  printf '#!/bin/sh\necho %s\n' "$2" > "$d/bin/tapkvm-server"
  chmod 755 "$d/bin/tapkvm-server"
  printf '{"version": "%s"}\n' "$2" > "$d/manifest.json"
  [ $# -lt 3 ] || { printf '%s' "$3" > "$d/db-before-update.db"; (cd "$d" && sha256sum db-before-update.db > db-before-update.db.sha256); }
  echo "$d"
}
reset() {
  rm -rf "${T:?}/opt" "${T:?}/bin" "${T:?}/calls" "${T:?}/fails" "${T:?}/never" "${T:?}/dead" "${T:?}/log" "${T:?}/state" "${T:?}/db"*
  mkdir -p "$T/opt/releases" "$T/bin"
  printf 'https_port = 8443\nbind = "0.0.0.0"\n' > "$T/config.toml"
  printf 'live database' > "$T/db"; printf 'x' > "$T/db.sha256"; printf 'y' > "$T/db.prev"
}
run() { bash scripts/update-apply.sh "$@" "$T/log" "$T/db" "$T/state" || true; }
status() { sed -n 's/.*"status":"\([^"]*\)".*/\1/p' "$T/state"; }

# 1. A good update: the new binary installed, services restarted, health asked
#    on the configured port, current/previous switched, older releases removed.
reset
OLDER=$(release 1.0.9 1.0.9); OLD=$(release 1.0.10 1.0.10 "old db"); NEW=$(release 1.0.11 1.0.11)
ln -s "$OLD" "$T/opt/current"; ln -s "$OLDER" "$T/opt/previous"
run apply "$NEW" "$OLD"
[ "$(status)" = "done" ] || fail "good update: status $(status)"; ok
[ "$("$T/bin/tapkvm-server")" = 1.0.11 ] || fail "new binary not installed"; ok
grep -q "systemctl restart tapkvm-netd tapkvm-server" "$T/calls" || fail "services not restarted"; ok
grep -q "https://127.0.0.1:8443/api/info" "$T/calls" || fail "health not asked on 127.0.0.1:8443"; ok
[ "$(readlink -f "$T/opt/current")" = "$NEW" ] && [ "$(readlink -f "$T/opt/previous")" = "$OLD" ] || fail "links"; ok
[ ! -d "$OLDER" ] || fail "the oldest release was kept"; ok
[ "$(cat "$T/db")" = "live database" ] || fail "a good update touched the database"; ok
grep -q '"from":"1.0.10","to":"1.0.11"' "$T/state" || fail "state names the versions"; ok

# 1b. The package record follows (D224): the program of the newer release does it, when the
#     result is already written. If it fails, the result and the installed version stay.
for mode in apply rollback; do
  reset
  A=$(release 1.0.10 1.0.10 "old db"); B=$(release 1.0.11 1.0.11)
  # shellcheck disable=SC2016 # the stand-in expands these
  printf '#!/bin/sh\necho 1.0.11\n[ "$1" != admin ] || { echo "$* $(sed -n "s/.*\\"status\\":\\"\\([^\\"]*\\)\\".*/\\1/p" "%s")" >> "%s"; exit 1; }\n' "$T/state" "$T/calls" > "$B/bin/tapkvm-server"
  if [ $mode = apply ]; then run apply "$B" "$A"; want="done" v=1.0.11; else run rollback "$A" "$B"; want=rolled-back v=1.0.10; fi
  [ "$(tail -1 "$T/calls")" = "admin update sync-package $want" ] || fail "$mode: the package record: $(tail -1 "$T/calls")"; ok
  [ "$(status)" = "$want" ] && [ "$("$T/bin/tapkvm-server" | head -1)" = $v ] || fail "$mode: a failed package record changed the result: $(status)"; ok
done

# 2. The new version never answers: the database copy kept in OLD is put back
#    (the replaced one kept, its checksum files dropped) and OLD reinstalled.
reset
OLD=$(release 1.0.10 1.0.10 "db before update"); NEW=$(release 1.0.11 1.0.11)
ln -s "$OLD" "$T/opt/current"
echo 2 > "$T/fails"   # both health attempts for NEW fail, OLD's first answers
run apply "$NEW" "$OLD"
[ "$(status)" = failed-rolled-back ] || fail "rollback: status $(status)"; ok
[ "$(cat "$T/db")" = "db before update" ] || fail "database copy not put back"; ok
[ "$(cat "$T/db.before-restore")" = "live database" ] || fail "replaced database not kept"; ok
[ ! -e "$T/db.sha256" ] && [ ! -e "$T/db.prev" ] || fail "stale checksum/generation kept"; ok
[ "$("$T/bin/tapkvm-server")" = 1.0.10 ] || fail "old binary not reinstalled"; ok
grep -q "systemctl stop tapkvm-server" "$T/calls" || fail "server not stopped before the database swap"; ok
[ "$(readlink -f "$T/opt/current")" = "$OLD" ] || fail "current must stay on the old release"; ok

# 3. Nothing answers at all: rollback-failed, said in the state.
reset
OLD=$(release 1.0.10 1.0.10 "db before update"); NEW=$(release 1.0.11 1.0.11)
touch "$T/never"
run apply "$NEW" "$OLD"
[ "$(status)" = rollback-failed ] || fail "rollback-failed: status $(status)"; ok
grep -q "did not answer within 0 seconds" "$T/log" || fail "the log says why"; ok

# 4. A manual rollback to the previous release, with its database copy.
reset
PREV=$(release 1.0.10 1.0.10 "db of 1.0.10"); CUR=$(release 1.0.11 1.0.11)
run rollback "$PREV" "$CUR"
[ "$(status)" = rolled-back ] || fail "manual rollback: status $(status)"; ok
[ "$(cat "$T/db")" = "db of 1.0.10" ] && [ "$(readlink -f "$T/opt/current")" = "$PREV" ] || fail "manual rollback result"; ok

# 5. No database copy in the release: the current database stays; IPv6 bind asked in brackets.
reset
printf 'https_port = 443\nbind = "::"\n' > "$T/config.toml"
PREV=$(release 1.0.10 1.0.10); CUR=$(release 1.0.11 1.0.11)
run rollback "$PREV" "$CUR"
[ "$(cat "$T/db")" = "live database" ] || fail "database changed without a copy"; ok
grep -q "https://\[::1\]:443/api/info" "$T/calls" || fail "IPv6 loopback"; ok

# 6. The server owns the database folder, so it can plant links there. Root
#    follows none of them: not for the copy it keeps, not for the one it writes.
reset
mkdir -p "$T/victims"; for v in before restore; do echo "root file" > "$T/victims/$v"; done
ln -s "$T/victims/before" "$T/db.before-restore"; ln -s "$T/victims/restore" "$T/db.restore"
PREV=$(release 1.0.10 1.0.10 "db of 1.0.10"); CUR=$(release 1.0.11 1.0.11)
run rollback "$PREV" "$CUR"
for v in before restore; do [ "$(cat "$T/victims/$v")" = "root file" ] || fail "root wrote through the planted link ($v)"; ok; done
[ "$(cat "$T/db")" = "db of 1.0.10" ] && [ ! -L "$T/db" ] || fail "database not put back past the links"; ok
[ "$(cat "$T/db.before-restore")" = "live database" ] && [ ! -L "$T/db.before-restore" ] || fail "replaced database not kept past the link"; ok
[ ! -e "$T/db.restore" ] || fail "work file left behind"; ok

# 7. A database that is itself a link: its target is not copied into the folder.
reset
rm "$T/db"; echo "root secret" > "$T/victims/secret"; ln -s "$T/victims/secret" "$T/db"
PREV=$(release 1.0.10 1.0.10 "db of 1.0.10"); CUR=$(release 1.0.11 1.0.11)
run rollback "$PREV" "$CUR"
[ "$(cat "$T/victims/secret")" = "root secret" ] || fail "root wrote through the database link"; ok
[ "$(cat "$T/db")" = "db of 1.0.10" ] && [ ! -L "$T/db" ] || fail "database link not replaced"; ok
[ ! -f "$T/db.before-restore" ] || [ -L "$T/db.before-restore" ] || fail "the target of the link was copied"; ok

links() { [ "$(readlink "$T/opt/current")" = "$1" ] && [ "$(readlink "$T/opt/previous")" = "$2" ]; }
message() { sed -n 's/.*"message":"\([^"]*\)".*/\1/p' "$T/state"; }
# A release that is installed and runs now, with another one before it.
installed() { # installed CURRENT PREVIOUS
  ln -sfn "$1" "$T/opt/current"; ln -sfn "$2" "$T/opt/previous"
  cp "$1/bin/tapkvm-server" "$T/bin/tapkvm-server"
}

# 8. The database copy is damaged. Going back by hand changes nothing at all.
#    A copy without a checksum (from before 1.5.0) must at least be a database.
for damage in changed cut empty old-junk; do
  reset
  PREV=$(release 1.0.10 1.0.10 "db of 1.0.10"); CUR=$(release 1.0.11 1.0.11); installed "$CUR" "$PREV"
  case $damage in
    changed) printf 'db of 1.0.1X' > "$PREV/db-before-update.db" ;;
    cut) printf 'db of' > "$PREV/db-before-update.db" ;;
    empty) : > "$PREV/db-before-update.db" ;;
    old-junk) rm "$PREV/db-before-update.db.sha256" ;;
  esac
  run rollback "$PREV" "$CUR"
  [ "$(status)" = rollback-failed ] || fail "damaged copy ($damage): status $(status)"; ok
  [[ "$(message)" = *"database copy of 1.0.10 is damaged"*"1.0.11 stays"* ]] || fail "damaged copy ($damage): message $(message)"; ok
  [ "$(cat "$T/db")" = "live database" ] && [ -e "$T/db.sha256" ] && [ -e "$T/db.prev" ] || fail "damaged copy ($damage): the database changed"; ok
  [ "$("$T/bin/tapkvm-server")" = 1.0.11 ] && links "$CUR" "$PREV" || fail "damaged copy ($damage): something was installed"; ok
  [ ! -e "$T/calls" ] || fail "damaged copy ($damage): a service was touched"; ok
done
#    With the header of a database, a copy without a checksum is good.
reset
PREV=$(release 1.0.10 1.0.10 "SQLite format 3 and more"); CUR=$(release 1.0.11 1.0.11); installed "$CUR" "$PREV"
rm "$PREV/db-before-update.db.sha256"
run rollback "$PREV" "$CUR"
[ "$(status)" = rolled-back ] && [ "$(cat "$T/db")" = "SQLite format 3 and more" ] || fail "a copy from before 1.5.0: $(status)"; ok

# 9. The swap of the database fails. The result never says success, and the
#    database of now stays complete. `mv` fails for the database only.
broken_swap() {
  # shellcheck disable=SC2016 # the stand-in expands these
  printf '#!/bin/sh\nfor a; do :; done\n[ "$a" != "%s" ] || { echo "mv: no space" >&2; exit 1; }\nexec %s "$@"\n' "$T/db" "$(PATH=${PATH#*:} command -v mv)" > "$T/mock/mv"
  chmod +x "$T/mock/mv"
}
reset; broken_swap
OLD=$(release 1.0.10 1.0.10 "db before update"); NEW=$(release 1.0.11 1.0.11); installed "$OLD" "$OLD"
echo 1.0.11 > "$T/dead"
run apply "$NEW" "$OLD"
[ "$(status)" = rollback-failed ] || fail "failed swap after an update: status $(status)"; ok
[[ "$(message)" = *"1.0.10 runs again"*"database copy could not be put back"* ]] || fail "failed swap: message $(message)"; ok
[ "$(cat "$T/db")" = "live database" ] && [ ! -e "$T/db.restore" ] && [ ! -e "$T/db.before-restore" ] || fail "failed swap: the database"; ok
[ "$("$T/bin/tapkvm-server")" = 1.0.10 ] || fail "failed swap: the previous version must still come back"; ok
reset
PREV=$(release 1.0.10 1.0.10 "db of 1.0.10"); CUR=$(release 1.0.11 1.0.11); installed "$CUR" "$PREV"
run rollback "$PREV" "$CUR"
[ "$(status)" = rollback-failed ] || fail "failed swap in a rollback: status $(status)"; ok
[ "$(cat "$T/db")" = "live database" ] && [ "$("$T/bin/tapkvm-server")" = 1.0.11 ] && links "$CUR" "$PREV" || fail "failed swap in a rollback: the version of now must stay"; ok
[ "$(tail -1 "$T/calls" | cut -c1-4)" = curl ] && grep -q "systemctl restart" "$T/calls" || fail "failed swap in a rollback: the server did not start again"; ok
rm "$T/mock/mv"
#    An update whose copy was damaged later, during the installation.
reset
OLD=$(release 1.0.10 1.0.10 "db before update"); NEW=$(release 1.0.11 1.0.11); installed "$OLD" "$OLD"
mkdir -p "$NEW/src/scripts"
printf 'cp "%s" "%s"; : > "%s"; exit 1\n' "$NEW/bin/tapkvm-server" "$T/bin/tapkvm-server" "$OLD/db-before-update.db" > "$NEW/src/scripts/setup-pi.sh"
run apply "$NEW" "$OLD"
[ "$(status)" = rollback-failed ] && [ "$(cat "$T/db")" = "live database" ] || fail "a copy damaged during the update: $(status)"; ok
[ "$("$T/bin/tapkvm-server")" = 1.0.10 ] || fail "a copy damaged during the update: the previous version must come back"; ok
#    The copy is newer than its old checksum (a 1.4.0 server writes no checksum).
reset
OLD=$(release 1.0.10 1.0.10 "older copy"); NEW=$(release 1.0.11 1.0.11); installed "$OLD" "$OLD"
printf 'fresh copy' > "$OLD/db-before-update.db"; echo 1.0.11 > "$T/dead"
run apply "$NEW" "$OLD"
[ "$(status)" = failed-rolled-back ] && [ "$(cat "$T/db")" = "fresh copy" ] || fail "a fresh copy beside an old checksum: $(status)"; ok

# 10. The folder of the previous release is damaged.
for damage in gone empty not-a-program; do
  reset
  PREV=$(release 1.0.10 1.0.10 "db of 1.0.10"); CUR=$(release 1.0.11 1.0.11); installed "$CUR" "$PREV"
  case $damage in
    gone) rm -r "${PREV:?}/bin" ;;
    empty) : > "$PREV/bin/tapkvm-server" ;;
    not-a-program) printf '\177ELFjunk' > "$PREV/bin/tapkvm-server" ;;
  esac
  run rollback "$PREV" "$CUR"
  [ "$(status)" = rollback-failed ] && [[ "$(message)" = *"release folder of 1.0.10 is damaged"* ]] || fail "damaged release ($damage): $(status) $(message)"; ok
  [ "$(cat "$T/db")" = "live database" ] && [ "$("$T/bin/tapkvm-server")" = 1.0.11 ] && [ ! -e "$T/calls" ] || fail "damaged release ($damage): something changed"; ok
  # The same damage under a failed update: no success, and the services are started.
  reset
  OLD=$(release 1.0.10 1.0.10 "db before update"); NEW=$(release 1.0.11 1.0.11)
  case $damage in gone) rm -r "${OLD:?}/bin" ;; empty) : > "$OLD/bin/tapkvm-server" ;; *) printf '\177ELFjunk' > "$OLD/bin/tapkvm-server" ;; esac
  echo 1.0.11 > "$T/dead"
  run apply "$NEW" "$OLD"
  [ "$(status)" = rollback-failed ] && [ "$(cat "$T/db")" = "live database" ] || fail "damaged release under a failed update ($damage): $(status)"; ok
  [ "$("$T/bin/tapkvm-server")" = 1.0.11 ] && grep -q "systemctl start tapkvm-netd tapkvm-server" "$T/calls" || fail "damaged release under a failed update ($damage): services"; ok
done
#     Its installer is damaged, or its program starts but never answers: the
#     version and the database of now come back.
for damage in installer silent; do
  reset
  PREV=$(release 1.0.10 1.0.10 "db of 1.0.10"); CUR=$(release 1.0.11 1.0.11); installed "$CUR" "$PREV"
  if [ "$damage" = installer ]; then mkdir -p "$PREV/src/scripts"; echo 'if then' > "$PREV/src/scripts/setup-pi.sh"; else echo 1.0.10 > "$T/dead"; fi
  run rollback "$PREV" "$CUR"
  [ "$(status)" = rollback-failed ] && [[ "$(message)" = *"1.0.11 runs again"* ]] || fail "rollback to a $damage fault: $(status) $(message)"; ok
  [ "$(cat "$T/db")" = "live database" ] || fail "rollback to a $damage fault: the database of now is lost"; ok
  # The database goes back after the installation: a damaged installer never touches it.
  if [ "$damage" = installer ]; then [ ! -e "$T/db.before-restore" ]; else [ "$(cat "$T/db.before-restore")" = "db of 1.0.10" ]; fi ||
    fail "rollback to a $damage fault: the replaced database"; ok
  [ "$("$T/bin/tapkvm-server")" = 1.0.11 ] && links "$CUR" "$PREV" || fail "rollback to a $damage fault: the version of now"; ok
done

# 11. Back, back again, back a third time, then a new update. Each version gets
#     the database as it was when it was left, never one from long ago.
reset
A=$(release 1.0.10 1.0.10 "A at the update"); B=$(release 1.0.11 1.0.11); installed "$B" "$A"
printf 'B at the first step back' > "$T/db"
run rollback "$A" "$B"
[ "$(status)" = rolled-back ] && links "$A" "$B" && [ "$(cat "$T/db")" = "A at the update" ] || fail "first rollback: $(status)"; ok
printf 'A later' > "$T/db"
run rollback "$B" "$A"
[ "$(status)" = rolled-back ] && links "$B" "$A" && [ "$("$T/bin/tapkvm-server")" = 1.0.11 ] || fail "second rollback: $(status)"; ok
[ "$(cat "$T/db")" = "B at the first step back" ] || fail "second rollback: database $(cat "$T/db")"; ok
printf 'B later' > "$T/db"
run rollback "$A" "$B"
[ "$(status)" = rolled-back ] && [ "$(cat "$T/db")" = "A later" ] || fail "third rollback: database $(cat "$T/db")"; ok
[ "$(stat -c %a "$B/db-before-update.db")" = 600 ] || fail "the kept database is readable by others"; ok
C=$(release 1.0.12 1.0.12); printf 'A at the second update' > "$A/db-before-update.db"
run apply "$C" "$A"
[ "$(status)" = "done" ] && links "$C" "$A" && [ ! -d "$B" ] && [ "$(cat "$T/db")" = "A later" ] || fail "an update after the rollbacks: $(status)"; ok
printf 'C later' > "$T/db"
run rollback "$A" "$C"
[ "$(status)" = rolled-back ] && [ "$(cat "$T/db")" = "A at the second update" ] || fail "a rollback of that update: database $(cat "$T/db")"; ok

# 12. No copy of the database of now can be kept: nothing changes.
reset
PREV=$(release 1.0.10 1.0.10 "db of 1.0.10"); CUR=$(release 1.0.11 1.0.11); installed "$CUR" "$PREV"
mkdir -p "$CUR/db-before-update.db.new/x"
run rollback "$PREV" "$CUR"
[ "$(status)" = rollback-failed ] && [ "$(cat "$T/db")" = "live database" ] && [ "$("$T/bin/tapkvm-server")" = 1.0.11 ] || fail "no room for a copy: $(status)"; ok
grep -q "systemctl start tapkvm-server" "$T/calls" || fail "no room for a copy: the server stays stopped"; ok

# 12b. The checksum of the copy cannot be written (a full disk): the good copy is
#      still put back when the update fails.
reset
PREV=$(release 1.0.10 1.0.10 "SQLite format 3 copy"); CUR=$(release 1.0.11 1.0.11); installed "$PREV" "$PREV"
echo 1.0.11 > "$T/dead"
mkdir -p "$T/full"
printf '#!/bin/bash\n[ "$*" != db-before-update.db ] || exit 1\nexec %q "$@"\n' "$(command -v sha256sum)" > "$T/full/sha256sum"
chmod +x "$T/full/sha256sum"
PATH="$T/full:$PATH" run apply "$CUR" "$PREV"
[ "$(status)" = failed-rolled-back ] && [ "$(cat "$T/db")" = "SQLite format 3 copy" ] || fail "no checksum: $(status), database $(cat "$T/db")"; ok

# 13. A kill (SIGKILL to the whole job, as a power cut) before each step: each
#     program that changes something is a step. Whatever is left can start: a
#     whole program, a whole database without the checksum of another one, and a
#     state file that reads. The next job then ends as usual. That the state does
#     not stay "applying" is the part of the root helper (update::settle).
mkdir -p "$T/kill"
for c in mv ln rm install sync cat sha256sum systemctl curl; do
  real=$T/mock/$c; [ -x "$real" ] || real=$(PATH=${PATH#*:} command -v "$c")
  cat > "$T/kill/$c" <<EOF
#!/bin/bash
read -r i < "$T/step"; i=\$((i + 1)); echo \$i > "$T/step"
[ \$i != "\$(<"$T/kill-at")" ] || kill -9 0
exec "$real" "\$@"
EOF
  chmod +x "$T/kill/$c"
done
one_kill() { # one_kill MODE NEW OLD: true when the job was killed before step $k
  echo 0 > "$T/step"; echo "$k" > "$T/kill-at"
  ! { PATH="$T/kill:$PATH" setsid -w bash scripts/update-apply.sh "$1" "$2" "$3" "$T/log" "$T/db" "$T/state"; } 2>/dev/null
}
for way in good failed back; do
  k=0
  while :; do
    k=$((k + 1)); [ "$k" -lt 200 ] || fail "kill: the job has no end"
    reset
    OLDER=$(release 1.0.9 1.0.9); OLD=$(release 1.0.10 1.0.10 "copied database"); NEW=$(release 1.0.11 1.0.11)
    if [ "$way" = back ]; then installed "$NEW" "$OLD"; else installed "$OLD" "$OLDER"; fi
    [ "$way" != failed ] || echo 1.0.11 > "$T/dead"
    if [ "$way" = back ]; then one_kill rollback "$OLD" "$NEW" || break; else one_kill apply "$NEW" "$OLD" || break; fi
    at="killed before step $k ($way)"
    case "$("$T/bin/tapkvm-server")" in 1.0.10|1.0.11) ;; *) fail "$at: no whole program is installed" ;; esac
    # The program and its database belong together: the version that was left never
    # runs on the older database, or the newer one is lost with the next job.
    [ "$way" != back ] || [ "$("$T/bin/tapkvm-server")" != 1.0.11 ] || [ "$(cat "$T/db")" = "live database" ] ||
      fail "$at: 1.0.11 runs on the older database"
    case "$(cat "$T/db" 2>&1)" in
      "live database") ;;
      "copied database") [ ! -e "$T/db.sha256" ] && [ ! -e "$T/db.prev" ] || fail "$at: the checksum or generation of another database" ;;
      *) fail "$at: the database is $(cat "$T/db" 2>&1)" ;;
    esac
    [ ! -e "$T/state" ] || python3 -c 'import json, sys; json.load(open(sys.argv[1]))["status"]' "$T/state" || fail "$at: the state does not read"
    for l in current previous; do [ -x "$(readlink -f "$T/opt/$l")/bin/tapkvm-server" ] || fail "$at: $l names no release"; done
    # The next update from there.
    rm -f "$T/dead"; NEXT=$(release 1.0.12 1.0.12); FROM=$(readlink "$T/opt/current")
    run apply "$NEXT" "$FROM"
    [ "$(status)" = "done" ] && links "$NEXT" "$FROM" && [ "$("$T/bin/tapkvm-server")" = 1.0.12 ] || fail "$at: the next update: $(status)"
    ok
  done
  [ "$k" -gt 10 ] || fail "kill ($way): only $k steps"
  case "$way:$(status)" in good:done|failed:failed-rolled-back|back:rolled-back) ok ;; *) fail "without a kill ($way): $(status)" ;; esac
done

echo "update-apply test: $n checks passed"
