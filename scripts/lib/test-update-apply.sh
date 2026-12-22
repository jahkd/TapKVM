#!/usr/bin/env bash
# Test of scripts/update-apply.sh (D89, D137) with a mocked systemctl and
# health check: a good update, a failed health check rolled back (database
# copy put back), a rollback that fails too, and a manual rollback. No root.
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
left=\$(cat "$T/fails" 2>/dev/null || echo 0)
if [ "\$left" -gt 0 ]; then echo \$((left - 1)) > "$T/fails"; exit 7; fi
exit 0
EOF
chmod +x "$T/mock/systemctl" "$T/mock/curl"
export PATH="$T/mock:$PATH"
export TAPKVM_UPDATE_CONFIG="$T/config.toml" TAPKVM_UPDATE_BINDIR="$T/bin" TAPKVM_UPDATE_HEALTH_TRIES=2 TAPKVM_UPDATE_HEALTH_SLEEP=0

release() { # release NAME VERSION [db-copy-content]
  local d="$T/opt/releases/$1"
  mkdir -p "$d/bin"
  printf '#!/bin/sh\necho %s\n' "$2" > "$d/bin/tapkvm-server"
  printf '{"version": "%s"}\n' "$2" > "$d/manifest.json"
  [ $# -lt 3 ] || printf '%s' "$3" > "$d/db-before-update.db"
  echo "$d"
}
reset() {
  rm -rf "${T:?}/opt" "${T:?}/bin" "${T:?}/calls" "${T:?}/fails" "${T:?}/never" "${T:?}/log" "${T:?}/state" "${T:?}/db"*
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

echo "update-apply test: $n checks passed"
