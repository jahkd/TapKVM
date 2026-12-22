# shellcheck shell=bash
# The installer and its steps share one shell (setup-pi.sh sources them in a
# loop shellcheck can't follow): variables set here are read in other files.
# shellcheck disable=SC2034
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
# root_medium [sys dir] -> "flash" (SD card or eMMC: mmcblk*, or anything
# unknown) or "disk" (NVMe, SATA/USB SSD or hard disk) (D134). The SD-card
# protections (journal and /tmp in RAM, zram instead of a swap file) only
# make sense on flash cards; on an SSD they just lose logs at every reboot.
root_medium() {
  local sys=${1:-/sys} src disk
  src=$(findmnt -no SOURCE / 2>/dev/null | head -1)
  src=$(readlink -f "$src" 2>/dev/null || echo "$src")
  disk=$(lsblk -no PKNAME "$src" 2>/dev/null | head -1)
  [ -n "$disk" ] || disk=$(basename "$src")
  root_medium_of "$disk" "$sys"
}
root_medium_of() { # root_medium_of DISK [sys dir]
  local d=$1 sys=${2:-/sys}
  case "$d" in
    mmcblk*) echo flash; return ;;
    nvme*) echo disk; return ;;
    sd*|vd*|xvd*)
      # A USB card reader or stick says removable=1: flash. A fixed disk: a disk.
      # (Under LVM or LUKS the parent can be a partition: sda3 -> sda.)
      d=${d%%[0-9]*}
      if [ "$(cat "$sys/block/$d/removable" 2>/dev/null)" = 0 ]; then echo disk; else echo flash; fi
      return ;;
  esac
  echo flash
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
# install_update_keys SRC DEST: after this, DEST holds exactly the *.pub keys
# that SRC holds (D89, 1.1.7 audit). The installer removes a key that this
# release does not ship (a retired or leaked key), and every other file in
# DEST. When SRC holds no key (a damaged copy), the installer removes nothing,
# so that updates continue to work.
install_update_keys() {
  local src=$1 dest=$2 k n=0
  install -d -m 0755 "$dest"
  for k in "$src"/*.pub; do
    [ -f "$k" ] || continue
    n=$((n + 1))
    install -m 0644 "$k" "$dest/$(basename "$k")"
  done
  if [ "$n" = 0 ]; then warn "no update keys in $src: the keys in $dest stay"; return 0; fi
  for k in "$dest"/* "$dest"/.[!.]*; do
    [ -e "$k" ] || [ -L "$k" ] || continue
    case "$k" in *.pub) [ -f "$src/$(basename "$k")" ] && [ ! -L "$k" ] && continue ;; esac
    rm -rf -- "$k"; info "removed $k (this release does not ship it)"
  done
}

# The small checks and repairs the first steps use live in scripts/preflight/
# (each one also runs on its own; scripts/preflight.sh runs them all):
#   clock.sh    fix_clock, clock_report
#   tools.sh    preflight_tools (the tools these steps call)
#   sources.sh  refresh_package_lists, ca_certificates
#   wifi.sh     wifi_iface, wifi_can_ap, wifi_report
#   shells.sh   shells_packages, setup_shells (bash, zsh, Oh My Zsh)
for _pf in common clock tools sources wifi shells; do
  # shellcheck source=/dev/null
  source "$REPO/scripts/preflight/$_pf.sh"
done
unset _pf

# The service account TapKVM runs as (D85). Keep in step with SERVICE_USER in
# crates/tapkvm-server/src/config.rs and User= in deploy/tapkvm-server.service
# (a test compares them).
TAPKVM_USER=tapkvm

# A random id that is free as both a user id and a group id, from the system
# range in /etc/login.defs (falls back to 200-999).
free_system_id() {
  local lo hi i id
  lo=$(awk '$1=="SYS_UID_MIN"{print $2}' /etc/login.defs 2>/dev/null); hi=$(awk '$1=="SYS_UID_MAX"{print $2}' /etc/login.defs 2>/dev/null)
  [[ "$lo" =~ ^[0-9]+$ ]] || lo=200; [[ "$hi" =~ ^[0-9]+$ ]] || hi=999
  [ "$lo" -lt 100 ] && lo=100
  for _ in $(seq 1 200); do
    id=$(( lo + (RANDOM * 32768 + RANDOM) % (hi - lo + 1) ))
    getent passwd "$id" >/dev/null && continue
    getent group "$id" >/dev/null && continue
    echo "$id"; return 0
  done
  return 1
}

# The shell that refuses a login, wherever this distribution keeps it.
nologin_shell() {
  local s
  for s in /usr/sbin/nologin /sbin/nologin /usr/bin/nologin /bin/false; do [ -x "$s" ] && { echo "$s"; return; }; done
  echo /bin/false
}
