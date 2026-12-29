# shellcheck shell=bash
# The installer and its steps share one shell (setup-pi.sh sources them in a
# loop shellcheck can't follow): variables set here are read in other files.
# shellcheck disable=SC2034
# Step 4: protect the SD card (logs and temp files in RAM, compressed swap).
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

# ------------------------------------------------------- 4. SD-card protection
say "4/8 Protecting the SD card (RAM first)"
# D134: only when the system runs from an SD card or eMMC. On an SSD, NVMe or
# hard disk the journal stays on disk (logs survive a reboot) and /tmp and swap
# are left as the system set them up. Settings an earlier run made stay.
MEDIUM=$(root_medium)
if [ "$MEDIUM" = disk ]; then
  info "the system runs from an SSD or hard disk, not an SD card: journal, /tmp and swap left as they are"
else
install_file "$REPO/deploy/journald-volatile.conf" /etc/systemd/journald.conf.d/tapkvm-volatile.conf 0644 && systemctl restart systemd-journald || true
# Trixie and newer ship rpi-swap, which already sets up zram swap (sized from RAM):
# no second zram config, but its file on the card goes. Older images get ours.
if have_zram_swap; then
  info "zram swap: already provided by the OS (rpi-swap on Raspberry Pi OS Trixie, Armbian's zram)"
  swap_in_ram_only
else
  install_file "$REPO/deploy/zram-generator.conf" /etc/systemd/zram-generator.conf 0644 && NEED_REBOOT=1 || true
fi
if systemctl list-unit-files 2>/dev/null | grep -q '^dphys-swapfile'; then
  dphys-swapfile swapoff 2>/dev/null || true
  systemctl disable --now dphys-swapfile 2>/dev/null || true
  info "SD swap file disabled (zram is used instead)"
fi
# RAM disks sized to the memory (D93), re-checked on every install and update:
# under 1 GB /tmp gets 32 MB and /var/tmp stays on disk; otherwise 64 MB / 32 MB
# (128 MB /tmp from 4 GB). Only lines this installer wrote are changed; a
# tmpfs line the owner wrote is left alone.
RAM_MB=$(awk '/^MemTotal:/ {print int($2/1024)}' /proc/meminfo 2>/dev/null)
RAM_MB=${RAM_MB:-0}
if [ "$RAM_MB" -lt 1024 ]; then TMP_SIZE=32M; VARTMP_SIZE=""
elif [ "$RAM_MB" -lt 4096 ]; then TMP_SIZE=64M; VARTMP_SIZE=32M
else TMP_SIZE=128M; VARTMP_SIZE=32M; fi
info "memory: ${RAM_MB} MB -> /tmp in RAM ${TMP_SIZE}, /var/tmp ${VARTMP_SIZE:+in RAM $VARTMP_SIZE}${VARTMP_SIZE:-on disk}"
tapkvm_tmpfs() { # mount point, size ("" = not in RAM)
  local mp="$1" size="$2" ours="tmpfs $1 tmpfs defaults,noatime,nosuid,nodev,size="
  local want="${ours}${size} 0 0"
  if grep -qE "^tmpfs $mp tmpfs defaults,noatime,nosuid,nodev,size=[0-9]+M 0 0\$" /etc/fstab; then
    # Ours: adjust or remove.
    if [ -z "$size" ]; then
      backup /etc/fstab; sed -i "\#^${ours}[0-9]*M 0 0\$#d" /etc/fstab; info "$mp no longer in RAM (little memory)"; NEED_REBOOT=1
    elif ! grep -qxF "$want" /etc/fstab; then
      backup /etc/fstab; sed -i "s#^${ours}[0-9]*M 0 0\$#${want}#" /etc/fstab; info "$mp RAM disk now $size"; NEED_REBOOT=1
    fi
  elif [ -n "$size" ] && ! grep -qE "^\s*\S+\s+$mp\s" /etc/fstab && [ "$(findmnt -no FSTYPE "$mp" 2>/dev/null)" != tmpfs ]; then
    # (Already in RAM through systemd's tmp.mount on Debian 13, Fedora, Arch: left alone, D134.)
    backup /etc/fstab; echo "$want" >> /etc/fstab; info "$mp on tmpfs ($size)"; NEED_REBOOT=1
  fi
}
tapkvm_tmpfs /tmp "$TMP_SIZE"
tapkvm_tmpfs /var/tmp "$VARTMP_SIZE"
fi
if awk '$2=="/" && $4 !~ /noatime/ {f=1} END {exit !f}' /etc/fstab; then
  backup /etc/fstab; sed -i -E '/\s\/\s/ s/(\S+\s+\/\s+\S+\s+)(\S+)/\1\2,noatime/' /etc/fstab; info "root mounted noatime"; NEED_REBOOT=1
fi
# fake-hwclock: keep the shutdown save, drop the hourly SD write.
[ -f /etc/cron.hourly/fake-hwclock ] && { chmod -x /etc/cron.hourly/fake-hwclock; info "hourly fake-hwclock write disabled"; }
systemctl is-enabled --quiet rsyslog 2>/dev/null && { systemctl disable --now rsyslog; info "rsyslog disabled (journal is in RAM)"; }
# Time sync (G2): no RTC on the Pi, TOTP/certificates/logs need correct time.
# systemd-timesyncd keeps the clock right (no SD writes beyond its tiny clock file).
# Any NTP client already running counts: Debian's chrony, Fedora/EL's
# chronyd, ntpd, ntpsec (enabling timesyncd next to chronyd stops it) (D134).
ntp_running=0
for u in chrony chronyd ntp ntpd ntpsec; do systemctl is-active --quiet "$u" 2>/dev/null && ntp_running=1; done
if [ "$ntp_running" = 0 ]; then
  if systemctl enable --now systemd-timesyncd 2>/dev/null && timedatectl set-ntp true 2>/dev/null; then
    info "time sync: systemd-timesyncd enabled"
  else
    warn "could not enable systemd-timesyncd; make sure some NTP client runs (TOTP needs a correct clock)"
  fi
fi
