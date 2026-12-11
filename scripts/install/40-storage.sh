# shellcheck shell=bash
# Step 4: protect the SD card (logs and temp files in RAM, compressed swap).
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

# ------------------------------------------------------- 4. SD-card protection
say "4/8 Protecting the SD card (RAM first)"
install_file "$REPO/deploy/journald-volatile.conf" /etc/systemd/journald.conf.d/tapkvm-volatile.conf 0644 && systemctl restart systemd-journald || true
# Trixie and newer ship rpi-swap, which already sets up zram swap (sized from RAM):
# leave it alone instead of adding a second zram config. Older images get ours.
if have_zram_swap; then
  info "zram swap: already provided by the OS (rpi-swap on Raspberry Pi OS Trixie, Armbian's zram)"
else
  install_file "$REPO/deploy/zram-generator.conf" /etc/systemd/zram-generator.conf 0644 && NEED_REBOOT=1 || true
fi
if systemctl list-unit-files 2>/dev/null | grep -q '^dphys-swapfile'; then
  dphys-swapfile swapoff 2>/dev/null || true
  systemctl disable --now dphys-swapfile 2>/dev/null || true
  info "SD swap file disabled (zram is used instead)"
fi
grep -qE '^\s*tmpfs\s+/tmp\s' /etc/fstab || { backup /etc/fstab; echo "tmpfs /tmp tmpfs defaults,noatime,nosuid,nodev,size=64M 0 0" >> /etc/fstab; info "/tmp on tmpfs"; NEED_REBOOT=1; }
grep -qE '^\s*tmpfs\s+/var/tmp\s' /etc/fstab || { backup /etc/fstab; echo "tmpfs /var/tmp tmpfs defaults,noatime,nosuid,nodev,size=32M 0 0" >> /etc/fstab; info "/var/tmp on tmpfs"; NEED_REBOOT=1; }
if awk '$2=="/" && $4 !~ /noatime/ {f=1} END {exit !f}' /etc/fstab; then
  backup /etc/fstab; sed -i -E '/\s\/\s/ s/(\S+\s+\/\s+\S+\s+)(\S+)/\1\2,noatime/' /etc/fstab; info "root mounted noatime"; NEED_REBOOT=1
fi
# fake-hwclock: keep the shutdown save, drop the hourly SD write.
[ -f /etc/cron.hourly/fake-hwclock ] && { chmod -x /etc/cron.hourly/fake-hwclock; info "hourly fake-hwclock write disabled"; }
systemctl is-enabled --quiet rsyslog 2>/dev/null && { systemctl disable --now rsyslog; info "rsyslog disabled (journal is in RAM)"; }
# Time sync (G2): no RTC on the Pi, TOTP/certificates/logs need correct time.
# systemd-timesyncd keeps the clock right (no SD writes beyond its tiny clock file).
if ! systemctl is-active --quiet chrony 2>/dev/null && ! systemctl is-active --quiet ntp 2>/dev/null; then
  systemctl enable --now systemd-timesyncd 2>/dev/null && timedatectl set-ntp true 2>/dev/null && info "time sync: systemd-timesyncd enabled" \
    || warn "could not enable systemd-timesyncd; make sure some NTP client runs (TOTP needs a correct clock)"
fi
