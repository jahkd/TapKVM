#!/usr/bin/env bash
# =============================================================================
# TapKVM — install or update a Pi from this PC over SSH          docs/SETUP.md §3
# =============================================================================
#   scripts/deploy-pi.sh <user>@tapkvm.local                # build, copy, install
#   scripts/deploy-pi.sh <user>@tapkvm.local --check        # copy + hardware check only
#   scripts/deploy-pi.sh <user>@tapkvm.local --no-build     # use the existing dist/ binary
#   HOTSPOT_PASSWORD='…' scripts/deploy-pi.sh <user>@tapkvm.local -- --reboot
#
# Everything after `--` is passed to scripts/setup-pi.sh on the Pi.
# Needs SSH access (set up key login once: ssh-copy-id <user>@tapkvm.local).
# sudo on the Pi may ask for your Pi password: this script never handles it.
# =============================================================================
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO"

HOST="${1:-}"
[ -n "$HOST" ] && [[ "$HOST" != -* ]] || { sed -n '2,13p' "$0"; exit 2; }
shift
BUILD=1; CHECK_ONLY=0; INSTALL_ARGS=()
while [ $# -gt 0 ]; do
  case "$1" in
    --no-build) BUILD=0; shift ;;
    --check) CHECK_ONLY=1; shift ;;
    --) shift; INSTALL_ARGS=("$@"); break ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

say() { printf '\n\033[1;36m==> %s\033[0m\n' "$*"; }
SSH=(ssh -o ConnectTimeout=10)

say "Connecting to $HOST"
ARCH=$("${SSH[@]}" "$HOST" uname -m) || { echo "cannot reach $HOST over SSH (is the Pi on? first boot of a Zero W takes 5-10 min)" >&2; exit 1; }
case "$ARCH" in
  armv6l)  TARGET=arm-unknown-linux-musleabihf ;;
  armv7l)  TARGET=armv7-unknown-linux-musleabihf ;;
  aarch64) TARGET=aarch64-unknown-linux-musl ;;
  *) echo "unsupported Pi architecture: $ARCH" >&2; exit 1 ;;
esac
echo "    $ARCH → $TARGET"

if [ "$CHECK_ONLY" = 0 ]; then
  BIN="dist/$TARGET/tapkvm-server"
  if [ "$BUILD" = 1 ]; then
    say "Building $TARGET (a few minutes)"
    # shellcheck disable=SC1091
    source scripts/rust-env.sh >/dev/null
    scripts/build-all.sh "$TARGET"
  fi
  [ -x "$BIN" ] || { echo "$BIN missing: run without --no-build" >&2; exit 1; }
fi

say "Copying the project to $HOST:tapkvm/"
rsync -a --exclude target --exclude .rust --exclude .dev --exclude .git --exclude logs ./ "$HOST:tapkvm/"

if [ "$CHECK_ONLY" = 1 ]; then
  say "Hardware check on the Pi"
  "${SSH[@]}" -t "$HOST" "cd tapkvm && sudo ./scripts/pi-check.sh" || true
  exit 0
fi

say "Running the installer on the Pi"
ENV=""
[ -n "${HOTSPOT_PASSWORD:-}" ] && ENV="HOTSPOT_PASSWORD=$(printf '%q' "$HOTSPOT_PASSWORD")"
"${SSH[@]}" -t "$HOST" "cd tapkvm && sudo $ENV ./scripts/setup-pi.sh $(printf '%q ' "${INSTALL_ARGS[@]+"${INSTALL_ARGS[@]}"}")"

say "Done. After any reboot, check it with: scripts/deploy-pi.sh $HOST --check"
