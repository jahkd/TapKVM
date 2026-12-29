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
# swap_in_ram_only: rpi-swap (Raspberry Pi OS 13) has swap in memory, but also writes it
# to /var/swap on the card. Keep it in memory only, unless the owner selected something.
swap_in_ram_only() {
  local dir=${RPI_SWAP_DIR:-/etc/rpi} f
  [ -d "$dir" ] || return 0
  [ ! -e "$dir/swap.conf.d/50-tapkvm.conf" ] || return 0
  for f in "$dir/swap.conf" "$dir"/swap.conf.d/*.conf; do
    if [ -f "$f" ] && grep -qE '^[[:space:]]*Mechanism[[:space:]]*=' "$f"; then
      info "swap: left as $f sets it"
      return 0
    fi
  done
  mkdir -p "$dir/swap.conf.d"
  printf '# Written by TapKVM: swap in memory only, so that nothing goes to the SD card.\n[Main]\nMechanism=zram\n' > "$dir/swap.conf.d/50-tapkvm.conf"
  info "swap: in memory only (zram). The swap file on the SD card goes away at the restart"
  NEED_REBOOT=1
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

# wifi_radio_setup: turn Wi-Fi on now and at every start, because some images
# start with a blocked radio. With --no-wifi (WIFI=0), or if the owner turned
# the unit off by hand, leave the radio alone. Sets WIFI, which install.env keeps.
SYSTEMD_DIR=${SYSTEMD_DIR:-/etc/systemd/system}
wifi_choice_forget() {
  systemctl disable tapkvm-rfkill-unblock.service >/dev/null 2>&1 || true
  rm -f "$SYSTEMD_DIR/tapkvm-rfkill-unblock.service"
}
wifi_radio_setup() {
  local unit=tapkvm-rfkill-unblock.service tmp
  command -v rfkill >/dev/null || return 0
  if [ "${SET_WIFI:-0}" != 1 ] && [ "${WIFI:-1}" != hotspot ] && [ -e "$SYSTEMD_DIR/$unit" ] \
     && [ "$(systemctl is-enabled "$unit" 2>/dev/null)" = disabled ]; then WIFI=0; fi
  WIFI=${WIFI:-1}
  if [ "$WIFI" = 0 ]; then
    systemctl disable "$unit" >/dev/null 2>&1 || true
    info "Wi-Fi: not turned on (--no-wifi; --wifi turns it on). The setup hotspot needs Wi-Fi: keep a network cable connected"
    info "if Wi-Fi is on now, 'sudo nmcli radio wifi off' turns it off"
    return 0
  fi
  if [ "$WIFI" = hotspot ]; then
    # The root helper turns the radio on for the hotspot, and off again (D220).
    systemctl disable "$unit" >/dev/null 2>&1 || true
    info "Wi-Fi: only for the setup hotspot, which starts after 2 min without a network"
    return 0
  fi
  rfkill unblock wifi 2>/dev/null || true
  # A radio that NetworkManager keeps off needs its own switch; only when asked.
  if [ "${SET_WIFI:-0}" = 1 ]; then nmcli radio wifi on >/dev/null 2>&1 || true; fi
  tmp=$(mktemp)
  cat > "$tmp" <<'UNIT'
[Unit]
Description=TapKVM: make sure Wi-Fi isn't blocked (D61)
Before=NetworkManager.service
[Service]
Type=oneshot
ExecStart=/bin/sh -c 'rfkill unblock wifi || true'
[Install]
WantedBy=multi-user.target
UNIT
  if install_file "$tmp" "$SYSTEMD_DIR/$unit" 644; then systemctl daemon-reload || true; fi
  systemctl enable "$unit" >/dev/null 2>&1 || true
  rm -f "$tmp"
  info "Wi-Fi: turned on now and at every start (--no-wifi leaves it off)"
}

# Remote access (D159). It is on when the unit is enabled. After a removal that kept the
# data there is no unit: then the setting in the database decides, and the installed program
# reads it. A token alone proves nothing: 1.4.0 left it after a purge and a reset.
# tunnel_setup puts this version's unit there and enables it. tunnel_forget (--reset)
# removes the token and the unit.
TUNNEL_DIR=${TUNNEL_DIR:-/etc/tapkvm-tunnel}
tunnel_setup() {
  if ! systemctl is-enabled --quiet tapkvm-tunnel 2>/dev/null; then
    [ -s "$TUNNEL_DIR/token" ] || return 0
    getent passwd tapkvm-tunnel >/dev/null || return 0
    if [ "$(TAPKVM_CONFIG=/etc/tapkvm/config.toml timeout 60 /usr/local/bin/tapkvm-server remote-access 2>/dev/null)" != on ]; then
      info "remote access is off, but $TUNNEL_DIR has the token of an earlier tunnel. 'Turn remote access off' on the admin page deletes it"
      return 0
    fi
  fi
  install_file "$REPO/deploy/tapkvm-tunnel.service" "$SYSTEMD_DIR/tapkvm-tunnel.service" 0644 || true
  systemctl daemon-reload
  # Again, so that it is also wanted by the server (an older unit stayed off after an
  # update until the next boot).
  systemctl reenable tapkvm-tunnel >/dev/null 2>&1 || warn "could not enable tapkvm-tunnel again"
}
tunnel_forget() {
  [ -e "$SYSTEMD_DIR/tapkvm-tunnel.service" ] || [ -e "$TUNNEL_DIR" ] || return 0
  systemctl disable --now tapkvm-tunnel >/dev/null 2>&1 || true
  rm -f "$SYSTEMD_DIR/tapkvm-tunnel.service" "$SYSTEMD_DIR/tapkvm-tunnel.service.tapkvm-bak"
  rm -rf --one-file-system "$TUNNEL_DIR"
  if systemctl is-active --quiet tapkvm-tunnel 2>/dev/null; then warn "cloudflared did not stop. Restart the device to end the tunnel"; fi
  info "remote access is off and the tunnel's token is deleted. Delete the tunnel in Cloudflare too if you no longer need it"
}

# smartd_setup: the packages bring smartctl, which TapKVM uses, and also the
# service smartd. Without a disk that has SMART (only an SD card, for example),
# smartd ends with status 17 and the system shows a failed unit. A drop-in asks
# smartd first, and systemd skips the start for that one answer. Each other
# error still shows as a failure.
SYSTEMD_VENDOR_DIRS=${SYSTEMD_VENDOR_DIRS:-/usr/lib/systemd/system /lib/systemd/system}
smartd_setup() {
  local u d tmp
  for u in smartmontools smartd; do
    for d in $SYSTEMD_VENDOR_DIRS; do
      [ -f "$d/$u.service" ] && [ ! -L "$d/$u.service" ] || continue
      tmp=$(mktemp)
      cat > "$tmp" <<'UNIT'
# TapKVM: no failed unit on a device without a disk that smartd can monitor.
[Service]
ExecCondition=/bin/sh -c 'smartd -q onecheck $$smartd_opts >/dev/null 2>&1; [ $$? -ne 17 ]'
UNIT
      if install_file "$tmp" "$SYSTEMD_DIR/$u.service.d/tapkvm-no-disk.conf" 644; then systemctl daemon-reload || true; fi
      rm -f "$tmp"
      if systemctl is-failed --quiet "$u.service"; then systemctl restart "$u.service" >/dev/null 2>&1 || true; fi
      break
    done
  done
}

# install_update_keys SRC DEST: shared with the .deb and .rpm scriptlets.
# shellcheck source=update-keys.sh
. "$(dirname "${BASH_SOURCE[0]}")/update-keys.sh"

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

# The hotspot in the summary at the end. It needs Wi-Fi, so with --no-wifi nothing promises it.
hotspot_summary() {
  if [ "$WIFI" = 0 ]; then
    echo "  Setup hotspot:    off, because Wi-Fi is off (setup-pi.sh --wifi turns Wi-Fi on)"
  else
    echo "  Setup hotspot:    TapKVM-Setup-XXXX, password: $HOTSPOT_NOTE"
    echo "                    (turns on by itself after 2 min without a network)"
  fi
}

# The unit of the tunnel for remote access is only there while remote access is on (the root
# helper writes it). An update must renew it: it holds the list of what the tunnel can reach.
tunnel_unit_refresh() {
  local u="${SYSTEMD_DIR:-/etc/systemd/system}/tapkvm-tunnel.service"
  [ -f "$u" ] || return 0
  cmp -s "$REPO/deploy/tapkvm-tunnel.service" "$u" && return 0
  install -m 0644 "$REPO/deploy/tapkvm-tunnel.service" "$u"
  info "installed $u"
}
