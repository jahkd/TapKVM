#!/usr/bin/env bash
# The disk image of a client release, built on a Mac over SSH. The rule: let the macOS job of
# GitHub run. Only if it ends without a disk image, use this one (docs/RELEASING.md).
#
#   scripts/release-macos.sh client <user>@<host> [--skip-tests] [--now]
#     --skip-tests  do not run the tests of the client on the Mac. The job of GitHub runs them,
#                   so say in the notes of your work why they did not run
#     --now         do not wait for the macOS job of GitHub (scripts/release-here.sh)
#   scripts/release-macos.sh test <user>@<host>
#     only the tests of the clients, for the commit that is checked out here. They need no tag and
#     nothing at GitHub. Run them before the tag: a fault that only macOS has shows here
#
# What it does:
#   1. It stops if GitHub still builds the tag client-v<version>, made a disk image, or has
#      another job that failed.
#   2. On the Mac, it makes a new folder ~/tapkvm-release.<random>. It gets the tag from GitHub
#      into this folder, and compares the commit with the tag here. No other checkout is used.
#      For "test", the commit comes from this PC.
#   3. It tests and builds there with scripts/build-macos.sh, also if the connection breaks for
#      some time. It refuses the result if a file of the source changed.
#   4. It copies the disk image to this PC and compares the checksums.
#   5. It removes that one folder from the Mac. After a failure the folder stays, and the script
#      names it.
#
# The Mac needs Apple Silicon, Apple's command-line tools and Rust from https://rustup.rs, and an
# SSH login with a key. The script installs no program. If it is missing, rustup adds the pinned
# toolchain, and that stays. The result goes to release/client-<version>-macos/ in the cache folder.
set -euo pipefail
# shellcheck source=scripts/lib/release-lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/release-lib.sh"
# shellcheck source=scripts/paths.sh
source scripts/paths.sh

case "${1:-}" in
  ""|-h|--help) sed -n '2,/^set -euo/p' "$ROOT/scripts/release-macos.sh" | sed '$d'; exit 0 ;;
  client|test) MODE=$1 ;;
  server) die "a server release has no macOS file" ;;
  joint|full) die "only the client release has a macOS file: release-macos.sh client. The joint release takes it from there (scripts/release.sh joint)" ;;
  *) die "say: scripts/release-macos.sh client <user>@<host>" ;;
esac
HOST=${2:-}; need_host "$HOST"; shift 2
TESTS=1 NOW=0
while [ $# -gt 0 ]; do case "$1" in --skip-tests) TESTS=0 ;; --now) NOW=1 ;; *) die "unknown option $1 (see --help)" ;; esac; shift; done

[ "$MODE" = test ] || need_gh
need_command ssh scp git
R=$(repo); V=$(scripts/lib/version.sh client); TAG="client-v$V"
if [ "$MODE" = test ]; then TAG=HEAD NOW=1; [ "$TESTS" = 1 ] || die "test runs the tests"; need_clean_tree; C=$(git rev-parse HEAD); else C=$(tag_commit "$TAG"); fi
[[ "$V" =~ $SEMVER ]] && [[ "$R" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]] || die "the version '$V' or the repository '$R' is not correct"
FILE="TapKVM-$V-macos-apple-silicon.dmg"; OUT="$RELEASE_CACHE/client-$V-macos"
[ "$MODE" = test ] || [ ! -e "$OUT/$FILE" ] || die "$OUT/$FILE exists already"
[ "$NOW" = 1 ] || need_no_macos_from_github "$V"
on_mac "$HOST" true 2>/dev/null || die "SSH does not connect to $HOST without a password. Connect one time by hand first. See $SECRETS_DOC"

say "$TAG (${C:0:12}) on $HOST"
# shellcheck disable=SC2016  # $HOME is that of the Mac
W=$(on_mac "$HOST" 'mktemp -d "$HOME/tapkvm-release.XXXXXX"') || die "the Mac made no folder"
# Only a folder of this form is used, and removed at the end.
[[ "$W" =~ ^/[A-Za-z0-9._/-]*/tapkvm-release\.[A-Za-z0-9]+$ ]] || die "the Mac gave no good folder name"
stays() { echo "the folder on the Mac stays, so that you can look at it. Remove it when you do not need it: $W" >&2; die "$*"; }
# The commit as one file, with its history.
[ "$MODE" != test ] || git bundle create -q - HEAD | on_mac "$HOST" "cat > '$W/commit.bundle'" || stays "the commit did not arrive on the Mac"
# The values are checked above, so they are safe in the command line of the Mac.
on_mac "$HOST" "R=$R TAG=$TAG C=$C TESTS=$TESTS MODE=$MODE W=$W bash -s" <<'MAC' || stays "the build did not start on $HOST"
set -euo pipefail
export PATH="/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
if [ "$MODE" = test ]; then git clone -q "$W/commit.bundle" "$W/src" >&2
else git clone -q --depth 1 --branch "$TAG" "https://github.com/$R" "$W/src" >&2; fi
[ "$(git -C "$W/src" rev-parse HEAD)" = "$C" ] || { echo "the Mac has another commit than $TAG here" >&2; exit 1; }
# All that the build writes is in $W, also the crates: the caches of this Mac stay as they are.
cat > "$W/build.sh" <<'BUILD'
W=$1 TESTS=$2 MODE=$3
export TAPKVM_CACHE="$W/cache" CARGO_HOME="$W/cargo"
unset CARGO_TARGET_DIR
( set -euo pipefail
  cd "$W/src"
  rustup show
  scripts/build-macos.sh --check
  [ "$TESTS" = 0 ] || cargo test --locked --no-fail-fast -p tapkvm-client -p tapkvm-proto -p tapkvm-pkg
  [ "$MODE" != test ] || exit 0
  scripts/build-macos.sh
  scripts/macos-release-files.sh "$W/out"
) & wait $!; rc=$?
# Written in one step, so that nobody reads half of it.
echo "$rc" > "$W/rc.new"; mv "$W/rc.new" "$W/rc"
BUILD
nohup caffeinate -is bash "$W/build.sh" "$W" "$TESTS" "$MODE" > "$W/build.log" 2>&1 < /dev/null &
MAC
# The form of $W is checked above.
remove_folder() { on_mac "$HOST" "rm -rf '${W:?}'" || echo "note: the folder $W is still on the Mac"; }

echo "$(now) the build runs in $W"
rc="" END=$((SECONDS + 10800))
while [ -z "$rc" ] && [ "$SECONDS" -lt "$END" ]; do
  sleep "$POLL"
  # The connection can break for some time: the build goes on.
  rc=$(on_mac "$HOST" "cat '$W/rc' 2>/dev/null" 2>/dev/null || true)
done
mkdir -p "$TAPKVM_LOGS"; LOG="$TAPKVM_LOGS/macos-$V-$(date +%Y%m%d-%H%M%S).log"
on_mac "$HOST" "cat '$W/build.log'" > "$LOG" 2>/dev/null || true
echo "$(now) the build ended: ${rc:-no result after 3 hours}. Log: $LOG"
[ "$rc" = 0 ] || { tail -20 "$LOG" >&2; stays "the build on the Mac failed"; }
changed=$(on_mac "$HOST" "git -C '$W/src' status --porcelain") || stays "cannot read the state of the source on the Mac"
[ -z "$changed" ] || stays "the build changed a file of the source, so the disk image is not of the tag"
if [ "$MODE" = test ]; then remove_folder; echo "the tests of the clients passed on $HOST, for ${C:0:12}"; exit 0; fi

sum=$(on_mac "$HOST" "shasum -a 256 '$W/out/$FILE'" | cut -d' ' -f1)
[[ "$sum" =~ ^[0-9a-f]{64}$ ]] || stays "the Mac has no $FILE"
# The copy gets its name only when it is proven, so a bad one is never used.
PART_FILE=$(mktemp -d)/copy.dmg
scp -q "${SSH_OPTS[@]}" "$HOST:$W/out/$FILE" "$PART_FILE" || stays "the copy did not succeed"
[ "$(sha256 "$PART_FILE" | cut -d' ' -f1)" = "$sum" ] || stays "the copy ($PART_FILE) has another checksum than the disk image on the Mac"
mkdir -p "$OUT"; mv "$PART_FILE" "$OUT/$FILE"; rmdir "${PART_FILE%/*}"
# `release-github.sh make-draft` reads this: the commit and the checksum.
echo "$C $sum" > "$OUT/$FILE.record"
remove_folder
echo "disk image: $OUT/$FILE"
echo "checksum:   $sum"
echo "Next: scripts/release-github.sh make-draft client $OUT/$FILE"
