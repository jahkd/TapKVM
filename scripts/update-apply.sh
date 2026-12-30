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
# rollback: keep a copy of the database in OLD, reinstall NEW, then put back the
#           copy kept in NEW (made when we left it). The database goes last: a job
#           that is killed never leaves OLD running with the older database. If NEW
#           does not answer, OLD comes back with its database. A damaged NEW
#           changes nothing.
#
# "done", "failed-rolled-back" and "rolled-back" are only written when the
# database is right too. If the job is killed, the root helper sees that it
# ended without a result (update::settle).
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
    # A new file that takes the name: a kill never leaves half a program.
    install -m 755 "$1/bin/tapkvm-server" "$BINDIR/.tapkvm-server.new" &&
      sync "$BINDIR/.tapkvm-server.new" && mv -fT "$BINDIR/.tapkvm-server.new" "$BINDIR/tapkvm-server" && systemctl restart tapkvm-netd tapkvm-server
  fi
}

# Run a command on the database folder with the rights of the folder's owner.
# The server owns that folder and can plant a link at any name in it. The
# command can reach no more than the server can (1.2.0 re-audit).
as_db_owner() {
  local dir uid gid
  dir=$(dirname "$DB")
  uid=$(stat -L -c %u "$dir") && gid=$(stat -L -c %g "$dir") || return 1
  if [ "$(id -u)" = 0 ] && [ "$uid" != 0 ]; then
    setpriv --reuid "$uid" --regid "$gid" --clear-groups -- "$@"
  else
    "$@"
  fi
}

# Does the program in this release folder start and say what it is?
runs() { local said; said=$(timeout 60 "$1/bin/tapkvm-server" --version 2>/dev/null) && [ -n "$said" ]; }

COPY=db-before-update.db

# Record what the database copy in a release folder is, right after it was made.
# A checksum that cannot be written (a full disk) leaves none: an empty one would
# make a good copy look damaged.
seal_copy() {
  rm -f "$1/$COPY.sha256" "$1/$COPY.sha256.new"
  [ -f "$1/$COPY" ] || return 0
  (cd "$1" && umask 077 && sha256sum "$COPY" > "$COPY.sha256.new" && mv -fT "$COPY.sha256.new" "$COPY.sha256") && return 0
  rm -f "$1/$COPY.sha256.new"
  echo "== no checksum for the database copy in $(basename "$1")"
}

# Is the database copy of this release folder as it was made? None is right too.
# A copy from before 1.5.0 has no checksum: then it must at least be a database.
copy_ok() {
  [ -f "$1/$COPY" ] || return 0
  if [ -f "$1/$COPY.sha256" ]; then
    (cd "$1" && sha256sum --status -c "$COPY.sha256" 2>/dev/null)
  else
    [ "$(head -c 15 "$1/$COPY")" = "SQLite format 3" ]
  fi
}

# Keep the database as it is now in the release folder that we leave. An older
# copy there goes: it would bring back a state from long ago.
keep_db() {
  local copy="$1/$COPY"
  rm -f "$copy" "$copy.sha256" "$copy.new"
  if [ ! -f "$DB" ] || [ -L "$DB" ]; then
    echo "== no database file to keep"
    return 0
  fi
  if (umask 077 && as_db_owner cat -- "$DB" > "$copy.new") && sync "$copy.new" && mv -fT "$copy.new" "$copy" && seal_copy "$1"; then
    echo "== kept a copy of the database in $(basename "$1")"
  else
    rm -f "$copy" "$copy.sha256" "$copy.new"
    return 1
  fi
}

# Put back the database copy kept in a release folder. Fails when there is a copy
# and it is not in use after this; the database is then the one from before.
SWAPPED=0
restore_db() {
  local copy="$1/$COPY"
  if [ ! -f "$copy" ]; then
    echo "== no database copy in $(basename "$1"); keeping the current database"
    return 0
  fi
  if ! copy_ok "$1"; then
    echo "== the database copy in $(basename "$1") is damaged; keeping the current database"
    return 1
  fi
  systemctl stop tapkvm-server
  # Root opens the copy, the owner writes it: a new file that takes the name,
  # never through a link. Keep the database being replaced: TapKVM carries its
  # later audit entries over at start, so going back loses no audit history. Its
  # checksum and previous generation describe the replaced database: drop them,
  # or TapKVM would reject the copy as damaged (db::forget_generations). They go
  # first: after a kill at any step, the file with the name is a database that
  # TapKVM accepts.
  # shellcheck disable=SC2016 # the inner shell expands these
  if as_db_owner bash -c '
    set -e; umask 077; set -C
    db=$1
    rm -rf -- "$db.restore" "$db.before-restore"
    trap "rm -f -- \"\$db.restore\"" EXIT
    cat > "$db.restore"
    [ "$(sha256sum < "$db.restore")" = "$2" ]
    sync "$db.restore"
    rm -f -- "$db.sha256" "$db.prev" "$db.prev.sha256" "$db.tmp" "$db.sha256.tmp"
    if [ -f "$db" ] && [ ! -L "$db" ]; then
      # The name is never without a database: a second name, or else a copy.
      ln -T -- "$db" "$db.before-restore" 2>/dev/null || cp -T -- "$db" "$db.before-restore"
    fi
    mv -fT -- "$db.restore" "$db" || { rm -f -- "$db.before-restore"; exit 1; }
  ' restore-db "$DB" "$(sha256sum < "$copy")" < "$copy"; then
    SWAPPED=1
    echo "== database put back as it was before the update"
  else
    echo "== the database could not be put back; keeping the current database"
    return 1
  fi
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

# On an install from a .deb or .rpm, the package manager gets the version that now runs
# too (D224). The program of the newer release does it. TapKVM runs already: if this
# fails, the update still counts, and the server tries again each day.
package_record() { # package_record RELEASE
  "$1/bin/tapkvm-server" admin update sync-package || echo "== the package record did not follow: see above"
}

echo "== $(date -Is) $MODE: $(basename "$OLD") -> $(basename "$NEW")"
case "$MODE" in
  apply)
    state applying "installing TapKVM $(version "$NEW")"
    # The copy was made a moment ago, by the version that we leave.
    seal_copy "$OLD"
    if install_release "$NEW" && healthy; then
      mark "$NEW" "$OLD"
      prune
      state "done" "TapKVM $(version "$NEW") is running"
      package_record "$NEW"
      exit 0
    fi
    echo "== the update failed: going back to $(basename "$OLD")"
    state rolling-back "the new version failed; going back to TapKVM $(version "$OLD")"
    if ! runs "$OLD"; then
      echo "== $(basename "$OLD") is damaged: its program does not start"
      systemctl start tapkvm-netd tapkvm-server
      state rollback-failed "the new version failed, and the release folder of $(basename "$OLD") is damaged; see the log"
      exit 0
    fi
    restored=1; restore_db "$OLD" || restored=0
    if ! install_release "$OLD" || ! healthy; then
      state rollback-failed "going back to $(version "$OLD") failed too; see the log"
    elif [ "$restored" = 0 ]; then
      state rollback-failed "TapKVM $(version "$OLD") runs again, but its database copy could not be put back: it uses the database of $(version "$NEW")"
    else
      state failed-rolled-back "TapKVM $(version "$NEW") did not start; back on $(version "$OLD")"
    fi
    ;;
  rollback)
    state rolling-back "going back to TapKVM $(version "$NEW")"
    # All that can be known before is checked before anything changes.
    why=""
    if ! runs "$NEW"; then
      why="the release folder of $(basename "$NEW") is damaged"
    elif ! copy_ok "$NEW"; then
      why="the database copy of $(basename "$NEW") is damaged"
      echo "== to go back with the database of now, remove $NEW/$COPY and $NEW/$COPY.sha256 first"
    fi
    if [ -n "$why" ]; then
      echo "== $why: nothing changed"
      state rollback-failed "$why. Nothing changed, TapKVM $(version "$OLD") stays"
      exit 0
    fi
    # It saves its database when it stops.
    systemctl stop tapkvm-server
    if ! keep_db "$OLD"; then
      echo "== the database of now could not be kept: nothing changed"
      systemctl start tapkvm-server
      state rollback-failed "no copy of the database could be kept. Nothing changed, TapKVM $(version "$OLD") stays"
      exit 0
    fi
    if install_release "$NEW" && restore_db "$NEW" && systemctl start tapkvm-server && healthy; then
      mark "$NEW" "$OLD"
      state rolled-back "back on TapKVM $(version "$NEW")"
      package_record "$OLD"
      exit 0
    fi
    echo "== going back failed: $(basename "$OLD") comes back"
    restored=1; [ "$SWAPPED" = 0 ] || restore_db "$OLD" || restored=0
    if ! install_release "$OLD" || ! healthy; then
      state rollback-failed "going back to $(version "$NEW") failed, and $(version "$OLD") did not start again; see the log"
    elif [ "$restored" = 0 ]; then
      state rollback-failed "going back to $(version "$NEW") failed. TapKVM $(version "$OLD") runs again, but with the older database; see the log"
    else
      state rollback-failed "going back to $(version "$NEW") failed. TapKVM $(version "$OLD") runs again; see the log"
    fi
    ;;
  *) echo "unknown mode $MODE"; exit 2 ;;
esac
