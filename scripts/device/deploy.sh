#!/usr/bin/env bash
# =============================================================================
# TapKVM — install or update a Pi from this PC over SSH          docs/SETUP.md §3
# =============================================================================
#   scripts/deploy-pi.sh <user>@tapkvm.local                # build, copy, install
#   scripts/deploy-pi.sh <user>@tapkvm.local --check        # copy + hardware check only
#   scripts/deploy-pi.sh <user>@tapkvm.local --no-build     # use the binary already in dist/<variant>/bin/
#   scripts/deploy-pi.sh <user>@tapkvm.local -- --reboot    # first install
#   scripts/deploy-pi.sh <user>@tapkvm.local -- --yes       # update, no questions
#   scripts/deploy-pi.sh <user>@tapkvm.local -- --reset     # wipe TapKVM's data on the device, install as new
#   scripts/deploy-pi.sh <user>@tapkvm.local --dev-login-code  # DEV build: `admin login-code` (never prod);
#                                                              # --dev is the same
#   scripts/deploy-pi.sh --help                             # this text
#
# Everything after `--` is passed to scripts/setup-pi.sh on the Pi.
# Setup hotspot password: on a first install it is asked here (hidden, twice;
# Enter = a random one made on the device and shown at the end), or taken from HOTSPOT_PASSWORD. An update keeps the
# current one unless HOTSPOT_PASSWORD is set. It reaches the Pi as SSH input
# (never on a command line) and is never printed.
# Needs SSH access (set up key login once: ssh-copy-id <user>@tapkvm.local).
# sudo on the Pi may ask for your Pi password: this script never handles it.
# =============================================================================
set -euo pipefail
case "${1:-}" in -h|--help) sed -n '2,21p' "$0"; exit 0 ;; esac
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO"
source "$REPO/scripts/lib/tools.sh"
need_tools ssh rsync || exit 2

HOST="${1:-}"
[ -n "$HOST" ] && [[ "$HOST" != -* ]] || { sed -n '2,21p' "$0"; exit 2; }
shift
BUILD=1; CHECK_ONLY=0; INSTALL_ARGS=(); VARIANT=prod
while [ $# -gt 0 ]; do
  case "$1" in
    --no-build) BUILD=0; shift ;;
    --check) CHECK_ONLY=1; shift ;;
    --dev-login-code|--dev) VARIANT=dev; echo "WARNING: development build with one-time sign-in codes (not for production)" >&2; shift ;;
    --) shift; INSTALL_ARGS=("$@"); break ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

say() { printf '\n\033[1;36m==> %s\033[0m\n' "$*"; }
SSH=(ssh -o ConnectTimeout=10)

say "Connecting to $HOST"
ARCH=$("${SSH[@]}" "$HOST" uname -m) || { echo "cannot reach $HOST over SSH (is the Pi on? first boot of a Zero W takes 5-10 min)" >&2; exit 1; }
source "$REPO/scripts/lib/target.sh"
# shellcheck source=scripts/lib/dist.sh
source "$REPO/scripts/lib/dist.sh"
TARGET=$(tapkvm_target_for "$ARCH") || { echo "unsupported architecture: $ARCH (scripts/lib/target.sh)" >&2; exit 1; }
echo "    $ARCH → $TARGET"

if [ "$CHECK_ONLY" = 0 ]; then
  BDIR=$(dist_bin "$VARIANT" "$TARGET")   # dist/<variant>/bin/<platform> (D142)
  BIN="$BDIR/tapkvm-server"
  if [ "$BUILD" = 1 ]; then
    say "Building $TARGET (a few minutes)"
    # shellcheck disable=SC1091
    source scripts/rust-env.sh >/dev/null
    scripts/build-all.sh --variant "$VARIANT" "$TARGET"
  fi
  [ -x "$BIN" ] || { echo "$BIN missing: run without --no-build" >&2; exit 1; }
  BUILT=$(head -1 "$BDIR/VARIANT" 2>/dev/null || echo prod)
  [ "$BUILT" = "$VARIANT" ] || { echo "$BIN is a '$BUILT' build, not '$VARIANT'" >&2; exit 1; }
fi

# Where the copy goes (D85). Not the login account's home: root runs the
# installer from this copy, so it is root-owned under /opt/tapkvm, where
# neither the login account nor the service account can change it. That needs
# sudo without a password over SSH; without it, the old place in the home
# folder is used and said so.
EXCLUDES=(--exclude /dist --exclude target --exclude target-cross --exclude .rust --exclude .dev --exclude .git --exclude .cache --exclude tools --exclude vendor --exclude logs)
if "${SSH[@]}" "$HOST" 'sudo -n true' 2>/dev/null; then
  RDIR=/opt/tapkvm/src
  say "Copying the project to $HOST:$RDIR (owned by root)"
  "${SSH[@]}" "$HOST" "sudo -n install -d -m 0755 -o root -g root /opt/tapkvm $RDIR"
  # Only what the installer needs: no build trees, caches or PC-side tools (they
  # are gigabytes, and the device is on Wi-Fi with an SD card).
  rsync -a --rsync-path="sudo -n rsync" --chown=root:root --chmod=go-w "${EXCLUDES[@]}" ./ "$HOST:$RDIR/"
  # The one server binary the installer needs, at the same place on the device
  # (dist/<variant>/bin/<platform>/): copying all of dist/ sent every target and
  # the release folder, and installed the production binary even for --dev.
  # The device's dist/ is emptied first, so no binary of an earlier deploy stays.
  if [ "$CHECK_ONLY" = 0 ]; then
    "${SSH[@]}" "$HOST" "sudo -n rm -rf $RDIR/dist"
    rsync -a --rsync-path="sudo -n rsync" --chown=root:root --chmod=go-w --mkpath "$BIN" "$BDIR/VARIANT" "$HOST:$RDIR/$BDIR/"
  fi
else
  RDIR=tapkvm
  say "Copying the project to $HOST:~/$RDIR (sudo asks for a password here, so the root-owned /opt/tapkvm/src can't be used)"
  rsync -a "${EXCLUDES[@]}" ./ "$HOST:$RDIR/"
  if [ "$CHECK_ONLY" = 0 ]; then
    "${SSH[@]}" "$HOST" "rm -rf $RDIR/dist"
    rsync -a --mkpath "$BIN" "$BDIR/VARIANT" "$HOST:$RDIR/$BDIR/"
  fi
fi

if [ "$CHECK_ONLY" = 1 ]; then
  say "Hardware check on the Pi"
  "${SSH[@]}" -t "$HOST" "cd $RDIR && sudo ./scripts/device/check.sh" || true
  exit 0
fi

# The installer is a bash script. Minimal images may not have bash: install it
# first with the system's own package manager (plain sh, so it runs anywhere).
say "Making sure bash is on the device"
"${SSH[@]}" "$HOST" 'command -v bash >/dev/null 2>&1 && exit 0
  echo "    bash is missing: installing it"
  if command -v apt-get >/dev/null 2>&1; then sudo -n env DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l APT_LISTBUGS_FRONTEND=none apt-get install -y -q bash
  elif command -v dnf >/dev/null 2>&1; then sudo -n dnf -y -q install bash
  elif command -v yum >/dev/null 2>&1; then sudo -n yum -y -q install bash
  elif command -v zypper >/dev/null 2>&1; then sudo -n zypper --non-interactive -q install bash
  elif command -v pacman >/dev/null 2>&1; then sudo -n pacman -S --needed --noconfirm bash
  elif command -v apk >/dev/null 2>&1; then sudo -n apk add bash
  else echo "no known package manager: install bash on the device and run again" >&2; exit 1; fi' \
  || { echo "bash could not be installed on $HOST" >&2; exit 1; }

say "Running the installer on the Pi"
FIRST=1
"${SSH[@]}" "$HOST" 'sudo -n test -e /etc/tapkvm/hotspot.psk 2>/dev/null || test -e /etc/tapkvm/hotspot.psk' && FIRST=0
# A reset is a first install again: the hotspot password is asked for.
for a in "${INSTALL_ARGS[@]+"${INSTALL_ARGS[@]}"}"; do [ "$a" = --reset ] && FIRST=1; done
PW="${HOTSPOT_PASSWORD:-}"
# WPA counts bytes (an accented letter is 2): measure the UTF-8 length.
psk_ok() { local n; n=$(printf '%s' "$1" | wc -c); [ "$n" -ge 8 ] && [ "$n" -le 63 ]; }
if [ -z "$PW" ] && [ "$FIRST" = 1 ] && [ -t 0 ]; then
  echo "Choose the password of the setup hotspot (8-63 bytes: plain letters count 1, accented 2; Enter = a random one, shown at the end):"
  while :; do
    read -rsp "  password: " PW; echo
    [ -z "$PW" ] && break
    read -rsp "  again:    " PW2; echo
    if [ "$PW" = "$PW2" ] && psk_ok "$PW"; then break; fi
    echo "  They didn't match or the length is wrong; try again."
  done
fi
PWENV=""
if [ -n "$PW" ]; then
  psk_ok "$PW" || { echo "the hotspot password must be 8-63 bytes" >&2; exit 2; }
  # Into a file only the Pi user can read; the installer reads and deletes it.
  printf '%s\n' "$PW" | "${SSH[@]}" "$HOST" 'umask 077; cat > .tapkvm-hotspot-password'
  # shellcheck disable=SC2016 # expanded by the shell on the device
  PWENV='HOTSPOT_PASSWORD_FILE="$HOME/.tapkvm-hotspot-password"'
fi
unset PW PW2 HOTSPOT_PASSWORD
"${SSH[@]}" -t "$HOST" "cd $RDIR && sudo $PWENV ./scripts/setup-pi.sh --binary $BIN $(printf '%q ' "${INSTALL_ARGS[@]+"${INSTALL_ARGS[@]}"}"); rc=\$?; rm -f \"\$HOME/.tapkvm-hotspot-password\"; exit \$rc"

say "Done. After any reboot, check it with: scripts/deploy-pi.sh $HOST --check"
