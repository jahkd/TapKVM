# shellcheck shell=bash
# Helpers every step uses: messages, questions, backups, idempotent file edits.
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

say()  { printf '\n\033[1;36m==> %s\033[0m\n' "$*"; }
info() { printf '    %s\n' "$*"; }
warn() { printf '    \033[33mwarning:\033[0m %s\n' "$*"; }
die()  { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
# Compressed swap in RAM already set up by the OS (rpi-swap, Armbian, our own)?
have_zram_swap() {
  dpkg -s rpi-swap >/dev/null 2>&1 || swapon --show=NAME --noheadings 2>/dev/null | grep -q zram \
    || [ -e /etc/default/armbian-zram-config ]
}
ask()  { # ask "question" default(y/n) -> 0 for yes
  local d=$2 a
  if [ "$ASSUME_YES" = 1 ]; then [ "$d" = y ]; return; fi
  read -r -p "    $1 [$( [ "$d" = y ] && echo Y/n || echo y/N )] " a || true
  a=${a:-$d}; [[ "$a" =~ ^[Yy] ]]
}
backup() { # backup a file once per run before modifying it
  [ -f "$1" ] && [ ! -f "$1.tapkvm-bak" ] && cp -a "$1" "$1.tapkvm-bak" && info "backup: $1.tapkvm-bak"
  return 0
}
ensure_line() { # ensure_line file "exact line"
  grep -qxF "$2" "$1" 2>/dev/null || { backup "$1"; echo "$2" >> "$1"; info "$1: added '$2'"; NEED_REBOOT=1; }
}
install_file() { # install_file src dest mode
  if ! cmp -s "$1" "$2" 2>/dev/null; then
    [ -f "$2" ] && backup "$2"
    install -D -m "$3" "$1" "$2"; info "installed $2"
    return 0
  fi
  return 1
}

# First Wi-Fi interface (empty = none), and whether a Wi-Fi interface can act
# as an access point (needed for the setup hotspot). Probed, never assumed
# from the board: a PC or an Ethernet-only board has none, some USB adapters
# can't do AP mode. The server checks the same at run time (wifi_cap.rs).
wifi_iface() {
  local d
  for d in /sys/class/net/*/phy80211; do
    [ -e "$d" ] && { basename "$(dirname "$d")"; return 0; }
  done
  return 0
}
wifi_can_ap() { # wifi_can_ap IFACE
  local phy; phy=$(cat "/sys/class/net/$1/phy80211/name" 2>/dev/null) || return 1
  iw phy "$phy" info 2>/dev/null | awk '
    /Supported interface modes/ { m = 1; next }
    m && /^[ \t]*\* /           { if ($2 == "AP") found = 1; next }
    m                           { m = 0 }
    END                         { exit !found }'
}
