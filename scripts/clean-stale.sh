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
#   scripts/clean-stale.sh --after-release           # list what a release leaves on this PC, delete nothing
#   scripts/clean-stale.sh --after-release --delete  # delete the things on that list
#   scripts/clean-stale.sh --purge        # delete all build output and dist/ (make clean); keeps toolchain and caches
#
# A sweep removes: incremental caches (always safe), and files under build/ and
# deps/ not modified for --days. scripts/check.sh and scripts/build-all.sh run
# this at their start.
# The list of --after-release names each thing: the downloads of releases, the build folders,
# dist/, and the Docker images and volumes that the scripts of TapKVM made. A folder that is not
# in the list in this script stays, and so do the toolchains, the tools and each other project.
# --delete stops while a build or a test runs, and leaves each folder in which a process works.
# `make clean` removes the build folders completely.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
LIMIT=20; DAYS=7; ALL=0; PURGE=0; AFTER=0; DELETE=0; KEEP_LOGS=30
while [ $# -gt 0 ]; do
  case "$1" in
    --limit) LIMIT=$2; shift 2 ;;
    --days) DAYS=$2; shift 2 ;;
    --all) ALL=1; shift ;;
    --purge) PURGE=1; shift ;;
    --after-release) AFTER=1; shift ;;
    --delete) DELETE=1; shift ;;
    -h|--help) sed -n '2,22p' "$0"; exit 0 ;;
    *) echo "unknown option $1 (see --help)" >&2; exit 2 ;;
  esac
done

[ "$DELETE" = 0 ] || [ "$AFTER" = 1 ] || { echo "--delete needs --after-release (see --help)" >&2; exit 2; }

# The paths that the processes of this user have open: their files, programs and working folders.
open_paths() {
  if [ -e /proc/self/fd ]; then
    # A process that ends during the search, or one of another user, is no fault.
    { find /proc/[0-9]*/cwd /proc/[0-9]*/exe /proc/[0-9]*/fd -maxdepth 1 -type l -printf '%l\n' 2>/dev/null || true; } | sort -u
  elif command -v lsof >/dev/null; then { lsof -n -P -u "$(id -u)" -Fn 2>/dev/null || true; } | sed -n 's/^n//p' | sort -u
  fi
}
# in_use PATH: a process has PATH, or something below it, open. An empty list means that the
# search did not work, because this script itself is always in it. Then PATH counts as in use.
in_use() {
  local real open; open=$(open_paths)
  [ -n "$open" ] || return 0
  if [ -d "$1" ]; then real=$(cd "$1" && pwd -P) || return 0; else real="$(cd "$(dirname "$1")" && pwd -P)/${1##*/}"; fi
  REAL=$real awk 'BEGIN { p = ENVIRON["REAL"]; n = length(p) } $0 == p || substr($0, 1, n + 1) == p "/" { f = 1 } END { exit !f }' <<<"$open"
}
# A build, a test or a release step of TapKVM runs, or a cargo or rustc of any project.
busy() {
  pgrep -u "$(id -u)" -f '(^|[ /])(tests/e2e/[a-z0-9-]+|scripts/(lib/)?(check|package|dev|dev-server|bootstrap|encoder-test|release|(build|test|check|deploy|release|run)-[a-z0-9-]+))\.sh( |$)' ||
    pgrep -u "$(id -u)" -x 'cargo|cargo-.*|rustc|rustdoc|clippy-driver'
}

# --after-release: only names from these lists, each one printed. Never `docker prune`: it also
# takes the images of other projects.
after_release() {
  local f d=() images=() volumes=()
  for f in release target target-cross target-docker target-fuzz target-musl-tests target-windows-check target-macos-check \
           target-android musl-tests compat cargo-docker android-build android-gradle-project; do
    [ ! -e "$TAPKVM_CACHE/$f" ] || d+=("$TAPKVM_CACHE/$f")
  done
  for f in release prod dev; do [ ! -e "$ROOT/dist/$f" ] || d+=("$ROOT/dist/$f"); done
  while IFS= read -r f; do d+=("$f"); done < <(find "${TMPDIR:-/tmp}" -maxdepth 1 -user "$(id -un)" -name 'tapkvm*' ! -name 'tapkvm-dev*' 2>/dev/null | sort)
  if command -v docker >/dev/null; then
    while IFS= read -r f; do images+=("$f"); done < <(docker images --format '{{.Repository}}:{{.Tag}}' 2>/dev/null | grep -E '^tapkvm(-[a-z0-9.-]+)?:' | grep -v ':<none>$' || true)
    while IFS= read -r f; do volumes+=("$f"); done < <(docker volume ls -q 2>/dev/null | grep '^tapkvm-pkgcache-' || true)
  fi
  for f in ${d[@]+"${d[@]}"}; do printf '%5s GB  %s\n' "$(gb "$f")" "$f"; done
  for f in ${images[@]+"${images[@]}"}; do echo "image     $f"; done
  for f in ${volumes[@]+"${volumes[@]}"}; do echo "volume    $f"; done
  if [ "$DELETE" = 0 ]; then echo "clean-stale: nothing is deleted. With --delete, the things on this list go"; return 0; fi
  [ -z "$(git status --porcelain)" ] || { echo "clean-stale: the project has changes without a commit, so nothing is deleted" >&2; return 1; }
  if busy >/dev/null; then
    echo "clean-stale: a check, a build, a test or a release step runs, so nothing is deleted" >&2; return 1
  fi
  for f in ${d[@]+"${d[@]}"}; do
    if in_use "$f"; then echo "in use, stays: $f"; continue; fi
    rm -rf -- "${f:?}"
  done
  # docker refuses an image or a volume that a container uses: it stays.
  [ ${#images[@]} -eq 0 ] || docker rmi "${images[@]}" >/dev/null || echo "some images are in use and stay"
  [ ${#volumes[@]} -eq 0 ] || docker volume rm "${volumes[@]}" >/dev/null || echo "some volumes are in use and stay"
  echo "clean-stale: deleted. The next build makes these things again"
}

gb() { du -s --block-size=1G "$1" 2>/dev/null | cut -f1; }

if [ "$AFTER" = 1 ]; then after_release; exit; fi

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
