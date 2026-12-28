#!/usr/bin/env bash
# The disk image of a client release, built on a Mac over SSH. The rule: let the macOS job of
# GitHub run. Only if it ends without a disk image, use this one (docs/RELEASING.md).
#
#   scripts/release-macos.sh client <user>@<host> [--skip-tests]
#     --skip-tests  do not run the tests of the client on the Mac. The job of GitHub runs them,
#                   so say in the notes of your work why they did not run
#
# What it does:
#   1. It stops if GitHub still builds the tag client-v<version>, made a disk image, or has
#      another job that failed.
#   2. On the Mac, it makes a new folder ~/tapkvm-release.<random>. It gets the tag from GitHub
#      into this folder, and compares the commit with the tag here. No other checkout is used.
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
  client) ;;
  server) die "a server release has no macOS file" ;;
  joint|full) die "only the client release has a macOS file: release-macos.sh client. The joint release takes it from there (scripts/release.sh joint)" ;;
  *) die "say: scripts/release-macos.sh client <user>@<host>" ;;
esac
HOST=${2:-}; need_host "$HOST"; shift 2
TESTS=1
while [ $# -gt 0 ]; do case "$1" in --skip-tests) TESTS=0 ;; *) die "unknown option $1 (see --help)" ;; esac; shift; done

need_gh; need_command ssh scp git
R=$(repo); V=$(scripts/lib/version.sh client); TAG="client-v$V"; C=$(tag_commit "$TAG")
[[ "$V" =~ $SEMVER ]] && [[ "$R" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]] || die "the version '$V' or the repository '$R' is not correct"
FILE="TapKVM-$V-macos-apple-silicon.dmg"; OUT="$RELEASE_CACHE/client-$V-macos"
[ ! -e "$OUT/$FILE" ] || die "$OUT/$FILE exists already"
need_no_macos_from_github "$V"
on_mac "$HOST" true 2>/dev/null || die "SSH does not connect to $HOST without a password. Connect one time by hand first. See $SECRETS_DOC"

say "$TAG (${C:0:12}) on $HOST"
# The values are checked above, so they are safe in the command line of the Mac.
W=$(on_mac "$HOST" "R=$R TAG=$TAG C=$C TESTS=$TESTS bash -s" <<'MAC'
set -euo pipefail
W=$(mktemp -d "$HOME/tapkvm-release.XXXXXX")
export PATH="/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
git clone -q --depth 1 --branch "$TAG" "https://github.com/$R" "$W/src" >&2
[ "$(git -C "$W/src" rev-parse HEAD)" = "$C" ] || { echo "the tag at GitHub is on another commit. The folder $W stays" >&2; exit 1; }
# All that the build writes is in $W, also the crates: the caches of this Mac stay as they are.
cat > "$W/build.sh" <<'BUILD'
W=$1 TESTS=$2
export TAPKVM_CACHE="$W/cache" CARGO_HOME="$W/cargo"
unset CARGO_TARGET_DIR
( set -euo pipefail
  cd "$W/src"
  rustup show
  scripts/build-macos.sh --check
  [ "$TESTS" = 0 ] || cargo test --locked -p tapkvm-client -p tapkvm-proto -p tapkvm-pkg
  scripts/build-macos.sh
  scripts/macos-release-files.sh "$W/out"
) & wait $!; rc=$?
# Written in one step, so that nobody reads half of it.
echo "$rc" > "$W/rc.new"; mv "$W/rc.new" "$W/rc"
BUILD
nohup caffeinate -is bash "$W/build.sh" "$W" "$TESTS" > "$W/build.log" 2>&1 < /dev/null &
echo "$W"
MAC
) || die "the build did not start on $HOST"
# Only a folder of this form is used, and removed at the end.
[[ "$W" =~ ^/[A-Za-z0-9._/-]*/tapkvm-release\.[A-Za-z0-9]+$ ]] || die "the Mac gave no good folder name"
stays() { echo "the folder on the Mac stays, so that you can look at it. Remove it when you do not need it: $W" >&2; die "$*"; }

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

sum=$(on_mac "$HOST" "shasum -a 256 '$W/out/$FILE'" | cut -d' ' -f1)
[[ "$sum" =~ ^[0-9a-f]{64}$ ]] || stays "the Mac has no $FILE"
# The copy gets its name only when it is proven, so a bad one is never used.
PART_FILE=$(mktemp -d)/copy.dmg
scp -q "${SSH_OPTS[@]}" "$HOST:$W/out/$FILE" "$PART_FILE" || stays "the copy did not succeed"
[ "$(sha256 "$PART_FILE" | cut -d' ' -f1)" = "$sum" ] || stays "the copy ($PART_FILE) has another checksum than the disk image on the Mac"
mkdir -p "$OUT"; mv "$PART_FILE" "$OUT/$FILE"; rmdir "${PART_FILE%/*}"
# `release-github.sh make-draft` reads this: the commit and the checksum.
echo "$C $sum" > "$OUT/$FILE.record"
# The form of $W is checked above.
on_mac "$HOST" "rm -rf '${W:?}'" || echo "note: the folder $W is still on the Mac"
echo "disk image: $OUT/$FILE"
echo "checksum:   $sum"
echo "Next: scripts/release-github.sh make-draft client $OUT/$FILE"
