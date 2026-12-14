# shellcheck shell=bash
# Step 1: architecture, binary, board and operating-system profile.
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

# ----------------------------------------------------------------- 1. checks
say "1/8 Checking the system"
[ "$(id -u)" -eq 0 ] || die "run as root: sudo $0"
MODEL=$(tr -d '\0' < /proc/device-tree/model 2>/dev/null || echo "unknown")
ARCH=$(uname -m)
info "model: $MODEL"
info "arch:  $ARCH, OS: $(. /etc/os-release; echo "$PRETTY_NAME")"
source "$REPO/scripts/lib/target.sh"
TARGET=$(tapkvm_target_for "$ARCH") || die "unsupported architecture $ARCH (scripts/lib/target.sh)"
# shellcheck source=scripts/lib/dist.sh
source "$REPO/scripts/lib/dist.sh"
[ -n "$BINARY" ] || BINARY="$REPO/$(dist_bin prod "$TARGET")/tapkvm-server"   # dist/prod/bin/<platform> (D142)
[ -x "$BINARY" ] || die "tapkvm-server binary not found at $BINARY (build with scripts/build-all.sh or pass --binary)"
"$BINARY" --version >/dev/null 2>&1 || die "$BINARY does not run on this CPU ($ARCH) — wrong build target?"
info "binary: $BINARY ($("$BINARY" --version))"
# What this board and this operating system need comes from the profiles in
# boards/ and distros/, which are built into the binary: the installer asks it
# (KEY='value' lines, checked by the binary's tests) and never guesses from the
# model name. TAPKVM_BOARD=vendor/board overrides the board detection.
eval "$("$BINARY" board env)" || die "could not read the board profile from $BINARY"
eval "$("$BINARY" os env)" || die "could not read the operating-system profile from $BINARY"
info "board: $TAPKVM_BOARD_NAME ($TAPKVM_BOARD_ID, $TAPKVM_BOARD_STATUS)"
info "OS profile: ${TAPKVM_OS_ID:-none} (${TAPKVM_OS_STATUS:-unknown})"
if [ "$TAPKVM_OS_SUPPORTED" != 1 ]; then
  if [ "$FORCE_OS" = 1 ] && [ -n "$TAPKVM_OS_ID" ]; then
    warn "$TAPKVM_OS_NAME is not supported: $TAPKVM_OS_MISSING"
    warn "continuing because of --force-os"
  else
    die "$TAPKVM_OS_NAME is not supported yet. $TAPKVM_OS_MISSING"
  fi
fi
[ "$TAPKVM_BOARD_STATUS" = tested ] || warn "this board profile is untested on real hardware: please report what works (boards/README.md)"
# Boards without boot settings of their own (PCs, unlisted boards) skip step 3:
# there TapKVM uses a USB HDMI grabber or the board's own HDMI input, found at start.
IS_PI=0; [ "$TAPKVM_BOARD_BOOT_CONFIG" = rpi-config-txt ] && IS_PI=1
[ "$TAPKVM_BOARD_BOOT_CONFIG" = none ] || [ "$IS_PI" = 1 ] || warn "boot configuration '$TAPKVM_BOARD_BOOT_CONFIG' is not automated yet: set this board's overlays by hand (boards/$TAPKVM_BOARD_ID)"
# WPA counts bytes (an accented letter is 2), as the server does.
HP_BYTES=$(printf '%s' "$HOTSPOT_PASSWORD" | wc -c)
[ -z "$HOTSPOT_PASSWORD" ] || [[ $HP_BYTES -ge 8 && $HP_BYTES -le 63 ]] || die "HOTSPOT_PASSWORD must be 8–63 bytes (plain letters count 1, accented 2)"
