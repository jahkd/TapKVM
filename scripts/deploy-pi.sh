#!/usr/bin/env bash
# =============================================================================
# TapKVM — install or update a Pi from this PC over SSH          docs/SETUP.md §3
# =============================================================================
#   scripts/deploy-pi.sh <user>@tapkvm.local                # build, copy, install
#   scripts/deploy-pi.sh <user>@tapkvm.local --check        # copy + hardware check only
#   scripts/deploy-pi.sh <user>@tapkvm.local --no-build     # use the existing dist/ binary
#   scripts/deploy-pi.sh <user>@tapkvm.local -- --reboot    # first install
#   scripts/deploy-pi.sh <user>@tapkvm.local -- --yes       # update, no questions
#   scripts/deploy-pi.sh <user>@tapkvm.local --dev-login-code  # DEV build: `admin login-code` (never prod)
#
# Everything after `--` is passed to scripts/setup-pi.sh on the Pi.
# Setup hotspot password: on a first install it is asked here (hidden, twice;
# Enter = the default), or taken from HOTSPOT_PASSWORD. An update keeps the
# current one unless HOTSPOT_PASSWORD is set. It reaches the Pi as SSH input
# (never on a command line) and is never printed.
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
    --dev-login-code) export TAPKVM_SERVER_FEATURES=login-code; echo "WARNING: development build with one-time sign-in codes (not for production)" >&2; shift ;;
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
  riscv64) TARGET=riscv64gc-unknown-linux-musl ;;
  x86_64)  TARGET=x86_64-unknown-linux-musl ;;
  *) echo "unsupported architecture: $ARCH" >&2; exit 1 ;;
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
FIRST=1
"${SSH[@]}" "$HOST" 'sudo -n test -e /etc/tapkvm/hotspot.psk 2>/dev/null || test -e /etc/tapkvm/hotspot.psk' && FIRST=0
PW="${HOTSPOT_PASSWORD:-}"
if [ -z "$PW" ] && [ "$FIRST" = 1 ] && [ -t 0 ]; then
  echo "Choose the password of the setup hotspot (8-63 characters; Enter = the default):"
  while :; do
    read -rsp "  password: " PW; echo
    [ -z "$PW" ] && break
    read -rsp "  again:    " PW2; echo
    if [ "$PW" = "$PW2" ] && [ ${#PW} -ge 8 ] && [ ${#PW} -le 63 ]; then break; fi
    echo "  They didn't match or the length is wrong; try again."
  done
fi
PWENV=""
if [ -n "$PW" ]; then
  [ ${#PW} -ge 8 ] && [ ${#PW} -le 63 ] || { echo "the hotspot password must be 8-63 characters" >&2; exit 2; }
  # Into a file only the Pi user can read; the installer reads and deletes it.
  printf '%s\n' "$PW" | "${SSH[@]}" "$HOST" 'umask 077; cat > .tapkvm-hotspot-password'
  PWENV='HOTSPOT_PASSWORD_FILE="$HOME/.tapkvm-hotspot-password"'
fi
unset PW PW2 HOTSPOT_PASSWORD
"${SSH[@]}" -t "$HOST" "cd tapkvm && sudo $PWENV ./scripts/setup-pi.sh $(printf '%q ' "${INSTALL_ARGS[@]+"${INSTALL_ARGS[@]}"}"); rc=\$?; rm -f \"\$HOME/.tapkvm-hotspot-password\"; exit \$rc"

say "Done. After any reboot, check it with: scripts/deploy-pi.sh $HOST --check"
