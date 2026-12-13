#!/usr/bin/env bash
# Apply or roll back an TapKVM release (D89). Started by the root helper (or
# `tapkvm-server admin update` as root) as its own systemd job, so it keeps going
# while the TapKVM services restart. Not meant to be run by hand.
#
#   update-apply.sh apply    NEW OLD LOG DB STATE
#   update-apply.sh rollback NEW OLD LOG DB STATE
#
# NEW/OLD are release folders (/opt/tapkvm/releases/…): for apply NEW is
# the release being installed and OLD the one we leave; for rollback NEW is the
# previous release we go back to and OLD the current one. DB is TapKVM's database
# file; STATE the JSON file the admin page reads.
#
# apply:    run NEW's installer → wait up to 2 min for TapKVM to answer → on
#           success mark NEW current; otherwise put back the database copy
#           kept in OLD and reinstall OLD.
# rollback: put back the database copy kept in NEW (made when we updated away
#           from it) and reinstall NEW.
set -uo pipefail
MODE=$1 NEW=$2 OLD=$3 LOG=$4 DB=$5 STATE=$6
# Overridable for scripts/lib/test-update-apply.sh only.
CONFIG=${TAPKVM_UPDATE_CONFIG:-/etc/tapkvm/config.toml}
BINDIR=${TAPKVM_UPDATE_BINDIR:-/usr/local/bin}
TRIES=${TAPKVM_UPDATE_HEALTH_TRIES:-24}
PAUSE=${TAPKVM_UPDATE_HEALTH_SLEEP:-5}
BASE=$(dirname "$(dirname "$NEW")")
STARTED=$(date +%s)
exec >>"$LOG" 2>&1

state() { # state STATUS MESSAGE
  local msg=${2//[\"\\]/}
  printf '{"status":"%s","from":"%s","to":"%s","started":%s,"finished":%s,"message":"%s","log":"%s"}\n' \
    "$1" "$(basename "$OLD")" "$(basename "$NEW")" "$STARTED" "$([ "$1" = applying ] || [ "$1" = rolling-back ] && echo 0 || date +%s)" \
    "$msg" "$LOG" > "$STATE.tmp" && chmod 644 "$STATE.tmp" && mv "$STATE.tmp" "$STATE"
}
version() { sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' "$1/manifest.json" | head -1; }

# TapKVM answers on its admin page port within 2 minutes.
healthy() {
  local port host
  port=$(sed -n 's/^https_port *= *\([0-9]*\).*/\1/p' "$CONFIG" 2>/dev/null | head -1)
  port=${port:-443}
  # The address it listens on (D134): loopback answers for 0.0.0.0 / ::, a
  # specific address must be asked directly.
  host=$(sed -n 's/^bind *= *"\([^"]*\)".*/\1/p' "$CONFIG" 2>/dev/null | head -1)
  case "$host" in ""|0.0.0.0) host=127.0.0.1 ;; "::"|"[::]") host="[::1]" ;; *:*) host="[$host]" ;; esac
  for _ in $(seq 1 "$TRIES"); do
    if systemctl is-active --quiet tapkvm-server && curl -skf --max-time 5 "https://$host:$port/api/info" >/dev/null; then
      echo "== TapKVM answers on port $port"
      return 0
    fi
    sleep "$PAUSE"
  done
  echo "== TapKVM did not answer within $((TRIES * PAUSE)) seconds"
  return 1
}

# Install a release: its own installer when it has one, else just its binary.
install_release() {
  echo "== installing $(basename "$1") (TapKVM $(version "$1"))"
  if [ -f "$1/src/scripts/setup-pi.sh" ]; then
    bash "$1/src/scripts/setup-pi.sh" --yes --binary "$1/bin/tapkvm-server"
  else
    install -m 755 "$1/bin/tapkvm-server" "$BINDIR/tapkvm-server" && systemctl restart tapkvm-netd tapkvm-server
  fi
}

# Put back the database copy kept in a release folder.
restore_db() {
  local copy="$1/db-before-update.db" owner
  if [ ! -f "$copy" ]; then
    echo "== no database copy in $(basename "$1"); keeping the current database"
    return 0
  fi
  owner=$(stat -c %U:%G "$DB" 2>/dev/null || echo root:root)
  systemctl stop tapkvm-server
  # Keep the database being replaced: TapKVM carries its later audit entries over
  # at start, so going back loses no audit history.
  [ -f "$DB" ] && cp -p "$DB" "$DB.before-restore"
  install -m 600 -o "${owner%%:*}" -g "${owner##*:}" "$copy" "$DB.restore" && mv "$DB.restore" "$DB"
  # Its checksum and previous generation describe the replaced database: drop
  # them, or TapKVM would reject the copy as damaged (db::forget_generations).
  rm -f "$DB.sha256" "$DB.prev" "$DB.prev.sha256"
  echo "== database put back as it was before the update"
}

mark() { # mark CURRENT PREVIOUS
  ln -sfn "$1" "$BASE/.current.new" && mv -T "$BASE/.current.new" "$BASE/current"
  ln -sfn "$2" "$BASE/.previous.new" && mv -T "$BASE/.previous.new" "$BASE/previous"
}

# Keep the current and previous release; remove older ones.
prune() {
  local d cur prev
  cur=$(readlink -f "$BASE/current"); prev=$(readlink -f "$BASE/previous")
  for d in "$BASE"/releases/*/; do
    d=${d%/}
    [ "$d" = "$cur" ] || [ "$d" = "$prev" ] || { echo "== removing old release $(basename "$d")"; rm -rf "$d"; }
  done
}

echo "== $(date -Is) $MODE: $(basename "$OLD") -> $(basename "$NEW")"
case "$MODE" in
  apply)
    state applying "installing TapKVM $(version "$NEW")"
    if install_release "$NEW" && healthy; then
      mark "$NEW" "$OLD"
      prune
      state "done" "TapKVM $(version "$NEW") is running"
      exit 0
    fi
    echo "== the update failed: going back to $(basename "$OLD")"
    state rolling-back "the new version failed; going back to TapKVM $(version "$OLD")"
    restore_db "$OLD"
    if install_release "$OLD" && healthy; then
      state failed-rolled-back "TapKVM $(version "$NEW") did not start; back on $(version "$OLD")"
    else
      state rollback-failed "going back to $(version "$OLD") failed too; see the log"
    fi
    ;;
  rollback)
    state rolling-back "going back to TapKVM $(version "$NEW")"
    restore_db "$NEW"
    if install_release "$NEW" && healthy; then
      mark "$NEW" "$OLD"
      state rolled-back "back on TapKVM $(version "$NEW")"
    else
      state rollback-failed "going back to $(version "$NEW") failed; see the log"
    fi
    ;;
  *) echo "unknown mode $MODE"; exit 2 ;;
esac
