# shellcheck shell=bash
# Hardware watchdog setup for the installer (D134, fixed in D142). Sourced by
# scripts/install/80-services.sh and by scripts/lib/test-watchdog.sh.
#
# A board that hangs (kernel lock-up, power dip) restarts by itself instead of
# staying dark. systemd feeds /dev/watchdog. Boards only: a PC's watchdog is
# the owner's business.
#
# Rules (D142):
# - Ask systemd which value it really uses (systemctl show). Raspberry Pi OS
#   sets RuntimeWatchdogSec=1min outside /etc; grepping /etc alone missed it.
# - Already on: leave it alone.
# - Off: write a drop-in with 60 s (a slow board under installer load needs the
#   margin), written crash-safe: temp file, fsync, rename, sync.
# - Never `systemctl daemon-reexec`: on a Pi Zero W the re-exec takes ~14 s
#   without PID 1 feeding /dev/watchdog, so the board reset in every update of
#   1.0.12 and 1.0.13. systemd reads the setting at boot; NEED_REBOOT=1 says so.
# - Idempotent: a second run changes nothing.
#
# Test hooks (environment): WATCHDOG_ROOT prefixes /etc and /dev; info / warn
# fall back to echo when the installer's helpers are not loaded.

watchdog_effective() {
  # Prints the runtime watchdog systemd uses, in microseconds or "infinity";
  # empty when it can't be read.
  local v
  v=$(systemctl show -p RuntimeWatchdogUSec --value 2>/dev/null) || v=""
  if [ -z "$v" ]; then
    # Fallback: the last RuntimeWatchdogSec= in the merged configuration.
    v=$(systemd-analyze cat-config systemd/system.conf 2>/dev/null |
      sed -n 's/^[[:space:]]*RuntimeWatchdogSec=[[:space:]]*//p' | tail -1)
  fi
  printf '%s' "$v"
}

watchdog_is_off() { # watchdog_is_off VALUE: 0 (true) when the value means "no watchdog"
  case "$1" in
    "" | 0 | 0s | 0us | off | infinity) return 0 ;;
    *) return 1 ;;
  esac
}

watchdog_setup() {
  local root="${WATCHDOG_ROOT:-}" board="${TAPKVM_BOARD_ID:-}"
  local dir="$root/etc/systemd/system.conf.d" f tmp v
  f="$dir/tapkvm-watchdog.conf"
  _wd_info() { if declare -F info >/dev/null; then info "$@"; else echo "$*"; fi; }
  _wd_warn() { if declare -F warn >/dev/null; then warn "$@"; else echo "warning: $*"; fi; }
  [ -e "$root/dev/watchdog0" ] || return 0
  [ "$board" != generic/x86-64 ] || return 0
  if [ -f "$f" ]; then
    _wd_info "hardware watchdog: TapKVM setting present ($f), unchanged"
    return 0
  fi
  v=$(watchdog_effective)
  if [ -z "$v" ]; then
    _wd_warn "hardware watchdog: systemd's setting couldn't be read; treating it as off"
  fi
  if ! watchdog_is_off "$v"; then
    _wd_info "hardware watchdog: already on (systemd uses RuntimeWatchdogUSec=$v), left as it is"
    return 0
  fi
  mkdir -p "$dir"
  tmp="$f.tmp.$$"
  cat > "$tmp" <<'EOF'
# TapKVM (D134, D142): restart the board if it hangs. Remove this file to turn it off.
# systemd reads it at boot: it takes effect after the next reboot.
[Manager]
RuntimeWatchdogSec=60s
RebootWatchdogSec=2min
EOF
  chmod 0644 "$tmp"
  # fsync the file, rename it into place, then fsync the folder, before
  # anything else happens (a reset right after must not lose it).
  sync "$tmp" 2>/dev/null || sync
  mv -f "$tmp" "$f"
  sync -f "$f" 2>/dev/null || sync
  # Read by setup-pi.sh's reboot prompt at the end of 80-services.sh.
  # shellcheck disable=SC2034
  NEED_REBOOT=1
  _wd_info "hardware watchdog: turns on at the next boot (a hung board restarts after 60 s)"
}
