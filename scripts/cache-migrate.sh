#!/usr/bin/env bash
# Move what older versions kept inside the project folder out to $TAPKVM_CACHE
# (DECISIONS.md D105; layout in scripts/paths.sh). Run by scripts/bootstrap.sh,
# and by scripts/rust-env.sh when it finds the old toolchain folder.
#
#   scripts/cache-migrate.sh      # safe to re-run: moves only what is still there
#
# Toolchain, dev-server data, logs and the Tailwind binary are moved (a rename
# on the same disk, so it is instant). Build output is moved too; if the cache
# already has its own copy, the old one is deleted (it is rebuilt when needed).
# Nothing is overwritten: if both old and new hold data that can't be rebuilt
# (toolchain, dev server), the old folder stays and a note says so.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
mkdir -p "$TAPKVM_CACHE"
moved=0

# move OLD NEW REBUILDABLE: rename OLD to NEW unless NEW exists; then a
# rebuildable OLD is deleted and a precious one is left with a note.
move() {
  local old=$1 new=$2 rebuildable=$3
  [ -e "$old" ] || return 0
  if [ ! -e "$new" ]; then
    mkdir -p "$(dirname "$new")"
    mv "$old" "$new"
    echo "cache-migrate: $old -> $new"
  elif [ "$rebuildable" = 1 ]; then
    rm -rf "$old"
    echo "cache-migrate: removed $old (the cache already has $new)"
  else
    echo "cache-migrate: kept $old: $new already exists (compare, then delete one)"
    return 0
  fi
  moved=1
}

move .rust "$TAPKVM_CACHE/rust" 0
move .dev "$TAPKVM_DEV" 0
move target "$TAPKVM_CACHE/target" 1
move target-cross "$TAPKVM_CACHE/target-cross" 1
move target-docker "$TAPKVM_CACHE/target-docker" 1
move .cache/cargo "$TAPKVM_CACHE/cargo-docker" 1
move fuzz/target "$TAPKVM_CACHE/target-fuzz" 1
# Folders nothing uses any more.
for old in target-cross-dev firmware/*/target; do
  [ -e "$old" ] && { rm -rf "$old"; echo "cache-migrate: removed $old (no longer used)"; moved=1; }
done
rmdir .cache 2>/dev/null || true
# Logs (logs/README.md belonged to the old layout) and the Tailwind binary.
if [ -d logs ]; then
  mkdir -p "$TAPKVM_LOGS"
  find logs -mindepth 1 -maxdepth 1 ! -name README.md -exec mv -n {} "$TAPKVM_LOGS/" \;
  rm -f logs/README.md; rmdir logs 2>/dev/null && { echo "cache-migrate: logs/ -> $TAPKVM_LOGS"; moved=1; } || true
fi
for b in tools/tailwindcss-*; do
  [ -e "$b" ] || continue
  mkdir -p "$TAPKVM_TOOLS"; mv -n "$b" "$TAPKVM_TOOLS/"; echo "cache-migrate: $b -> $TAPKVM_TOOLS/"; moved=1
done
[ "$moved" = 1 ] && echo "cache-migrate: done; everything generated now lives in $TAPKVM_CACHE" || true
