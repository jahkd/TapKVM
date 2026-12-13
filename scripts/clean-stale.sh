#!/usr/bin/env bash
# Keep build output and logs from growing without limit. Cargo only ever adds:
# every toolchain, feature or dependency change leaves old build-script output
# (vendored C libraries) and incremental caches behind, and a debug target
# reached 68 GB this way. Everything removed here is rebuilt when needed.
#
#   scripts/clean-stale.sh                # sweep build folders over the limit, prune old logs
#   scripts/clean-stale.sh --limit 20     # size (GB) a build folder may reach before it is swept (default 20)
#   scripts/clean-stale.sh --days 7       # keep build files used in the last N days (default 7)
#   scripts/clean-stale.sh --all          # sweep every build folder regardless of size
#   scripts/clean-stale.sh --purge        # delete all build output and dist/ (make clean); keeps toolchain and caches
#
# A sweep removes: incremental caches (always safe), and files under build/ and
# deps/ not modified for --days. scripts/check.sh and scripts/build-all.sh run
# this at their start.
# `make clean` removes the build folders completely.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
LIMIT=20; DAYS=7; ALL=0; PURGE=0; KEEP_LOGS=30
while [ $# -gt 0 ]; do
  case "$1" in
    --limit) LIMIT=$2; shift 2 ;;
    --days) DAYS=$2; shift 2 ;;
    --all) ALL=1; shift ;;
    --purge) PURGE=1; shift ;;
    -h|--help) sed -n '2,16p' "$0"; exit 0 ;;
    *) echo "unknown option $1 (see --help)" >&2; exit 2 ;;
  esac
done

gb() { du -s --block-size=1G "$1" 2>/dev/null | cut -f1; }

swept=0
# Build folders in the cache (scripts/paths.sh), and in-project ones older
# versions made (scripts/cache-migrate.sh moves those out).
BUILD=("$CARGO_TARGET_DIR" "$TAPKVM_CACHE/target-cross" "$TAPKVM_CACHE/target-docker" "$TAPKVM_CACHE/target-fuzz"
       target target-cross target-cross-dev target-docker fuzz/target firmware/*/target)
if [ "$PURGE" = 1 ]; then
  for t in "${BUILD[@]}" dist; do [ -e "$t" ] && { rm -rf "$t"; echo "clean-stale: removed $t"; }; done
  exit 0
fi
for t in "${BUILD[@]}"; do
  [ -d "$t" ] || continue
  size=$(gb "$t")
  if [ "$ALL" = 0 ] && [ "${size:-0}" -lt "$LIMIT" ]; then continue; fi
  # Incremental caches: recreated on the next build of each crate.
  find "$t" -type d -name incremental -prune -exec rm -rf {} + 2>/dev/null || true
  # Old build-script output and compiled dependencies nothing has used lately.
  for sub in build deps; do
    find "$t" -type d -name "$sub" -prune -print0 2>/dev/null |
      while IFS= read -r -d '' d; do
        find "$d" -mindepth 1 -maxdepth 1 -mtime +"$DAYS" -exec rm -rf {} + 2>/dev/null || true
      done
  done
  echo "clean-stale: $t ${size} GB -> $(gb "$t") GB"
  swept=1
done
[ "$swept" = 1 ] || echo "clean-stale: build folders under ${LIMIT} GB, nothing to sweep"

# Check logs: keep the newest $KEEP_LOGS.
if [ -d "$TAPKVM_LOGS" ]; then
  old=() # no `mapfile`: macOS ships bash 3.2
  # Newest first by time; the log names are ours (no spaces or newlines).
  # shellcheck disable=SC2012
  while IFS= read -r f; do old+=("$f"); done < <(ls -1t "$TAPKVM_LOGS"/check-*.log 2>/dev/null | tail -n +$((KEEP_LOGS + 1)))
  if [ ${#old[@]} -gt 0 ]; then rm -f "${old[@]}"; echo "clean-stale: removed ${#old[@]} old check logs"; fi
fi
