#!/usr/bin/env bash
# =============================================================================
# TapKVM uninstaller (D134), for a device set up with scripts/setup-pi.sh.
#
#   sudo scripts/uninstall.sh            remove the programs, services and
#                                        system settings TapKVM added;
#                                        keep the data
#   sudo scripts/uninstall.sh --purge    also delete /etc/tapkvm, /var/lib/tapkvm
#                                        (database, accounts, audit trail),
#                                        /opt/tapkvm, the update logs, and for
#                                        remote access the tunnel's token
#                                        (/etc/tapkvm-tunnel) and cloudflared
#   --yes                                don't ask (with --purge too: deletes
#                                        the data without asking)
#
# Installed from a .deb or .rpm: remove it with apt or dnf instead (this
# script says so and stops). Make a backup first (System → Storage & backup → Backups) when the
# data may be needed again: the audit trail is evidence (SOC 2 CC7.2).
#
# Left on purpose, listed at the end: boot settings (config.txt overlays,
# USB gadget mode), the login shell and Oh My Zsh, packages the installer
# added, and the hotspot/Wi-Fi connections in NetworkManager. Removing those
# can make the device unreachable or break other software.
# =============================================================================
set -euo pipefail
PURGE=0 YES=0
for a in "$@"; do
  case "$a" in
    --purge) PURGE=1 ;;
    --yes|-y) YES=1 ;;
    -h|--help) sed -n '2,/^# ====.*$/p' "$0" | sed -n '2,$p' | grep -v '^# ====' ; exit 0 ;;
    *) echo "unknown option: $a (see --help)" >&2; exit 2 ;;
  esac
done
say() { printf '\n\033[1;36m==> %s\033[0m\n' "$*"; }
info() { printf '    %s\n' "$*"; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
ask() { [ "$YES" = 1 ] && return 0; local a; read -r -p "    $1 [y/N] " a || true; [[ "$a" =~ ^[Yy] ]]; }
[ "$(id -u)" = 0 ] || die "run as root (sudo $0)"

if [ -f /var/lib/dpkg/info/tapkvm-server.list ]; then
  die "TapKVM was installed from a .deb here: sudo apt remove tapkvm-server (or 'apt purge' to delete the data too)"
fi
if command -v rpm >/dev/null && rpm -q --quiet tapkvm-server 2>/dev/null; then
  die "TapKVM was installed from an .rpm here: sudo dnf remove tapkvm-server"
fi
[ -e /usr/local/bin/tapkvm-server ] || [ -d /etc/tapkvm ] || [ -e /etc/systemd/system/tapkvm-server.service ] \
  || die "TapKVM doesn't look installed here (no /usr/local/bin/tapkvm-server, /etc/tapkvm or service)"

echo "This removes TapKVM's programs, services and system settings from $(hostname)."
[ "$PURGE" = 0 ] || echo "With --purge it also DELETES the database (accounts, audit trail), settings, certificates, releases and the token of the tunnel for remote access."
ask "Continue?" || { echo "nothing changed"; exit 1; }

say "Stopping and removing the services"
# Without systemctl (a chroot, a container) there is nothing to stop: go on.
HAVE_SYSTEMCTL=0; command -v systemctl >/dev/null && HAVE_SYSTEMCTL=1
units=""
[ "$HAVE_SYSTEMCTL" = 0 ] || units=$(systemctl list-unit-files --no-legend 'tapkvm-*' 'mnt-tapkvm-*' 2>/dev/null | awk '{print $1}' || true)
for u in $units; do
  systemctl disable --now "$u" >/dev/null 2>&1 || true
  info "stopped $u"
done
for f in /etc/systemd/system/tapkvm-* /etc/systemd/system/mnt-tapkvm-*; do
  [ -e "$f" ] || continue
  rm -rf "$f"; info "removed $f"
done
[ "$HAVE_SYSTEMCTL" = 0 ] || systemctl daemon-reload || true

say "Removing programs and system settings"
for f in /usr/local/bin/tapkvm-server /usr/local/bin/tapkvm-client /usr/local/lib/tapkvm /usr/local/share/doc/tapkvm \
         /etc/modprobe.d/tapkvm-wifi-country.conf /etc/modules-load.d/tapkvm-admin.conf /etc/modules-load.d/tapkvm-kvm.conf \
         /etc/NetworkManager/conf.d/tapkvm-wifi-powersave.conf /etc/NetworkManager/dnsmasq-shared.d/tapkvm-captive.conf \
         /etc/ssh/sshd_config.d/10-tapkvm.conf /etc/systemd/journald.conf.d/tapkvm-volatile.conf \
         /etc/systemd/journald.conf.d/tapkvm-zz-storage.conf /etc/systemd/timesyncd.conf.d/50-tapkvm.conf \
         /etc/rpi/swap.conf.d/50-tapkvm.conf \
         /etc/udev/rules.d/90-tapkvm-hidg.rules /etc/udev/rules.d/60-tapkvm-tpm.rules /etc/systemd/system.conf.d/tapkvm-watchdog.conf \
         /etc/systemd/system/smartmontools.service.d/tapkvm-no-disk.conf /etc/systemd/system/smartd.service.d/tapkvm-no-disk.conf; do
  [ -e "$f" ] || continue
  rm -rf "$f"; info "removed $f"
done
rmdir /etc/systemd/system/smartmontools.service.d /etc/systemd/system/smartd.service.d 2>/dev/null || true
# TapKVM's own firewall table (D84); a reboot would drop it anyway.
if command -v nft >/dev/null && nft list table inet tapkvm >/dev/null 2>&1; then nft delete table inet tapkvm && info "removed the TapKVM firewall table"; fi
for t in iptables ip6tables; do
  if command -v "$t" >/dev/null && "$t" -n -L TapKVM-INPUT >/dev/null 2>&1; then
    "$t" -D INPUT -j TapKVM-INPUT 2>/dev/null || true; "$t" -F TapKVM-INPUT; "$t" -X TapKVM-INPUT; info "removed the TapKVM $t chain"
  fi
done
if [ "$HAVE_SYSTEMCTL" = 1 ]; then
  systemctl reload ssh sshd >/dev/null 2>&1 || true
  systemctl restart systemd-journald >/dev/null 2>&1 || true
fi

if [ "$PURGE" = 1 ]; then
  say "Deleting TapKVM's data (--purge)"
  tunnel=0; [ ! -e /etc/tapkvm-tunnel ] || tunnel=1
  if [ "$YES" = 1 ] || ask "Delete /etc/tapkvm, /var/lib/tapkvm, /var/lib/tapkvm-restore, /var/lib/tapkvm-updates, /opt/tapkvm, /var/log/tapkvm-update, /etc/tapkvm-tunnel and cloudflared for good?"; then
    for d in /etc/tapkvm /var/lib/tapkvm /var/lib/tapkvm-restore /var/lib/tapkvm-updates /opt/tapkvm /var/log/tapkvm-update /root/tapkvm-admin-credentials.txt \
             /etc/tapkvm-tunnel /usr/lib/tapkvm/cloudflared /usr/lib/tapkvm/cloudflared.prev /usr/lib/tapkvm/.cloudflared-work; do
      [ -e "$d" ] || continue
      rm -rf "$d"; info "deleted $d"
    done
    rmdir /usr/lib/tapkvm 2>/dev/null || true
    for u in tapkvm tapkvm-tunnel; do
      if getent passwd "$u" >/dev/null; then userdel "$u" 2>/dev/null && info "removed the $u user"; fi
      if getent group "$u" >/dev/null; then groupdel "$u" 2>/dev/null || true; fi
    done
    [ "$tunnel" = 0 ] || info "Delete the tunnel in Cloudflare too if you no longer need it."
  else
    PURGE=0
    info "data kept"
  fi
fi

say "Done"
[ "$PURGE" = 1 ] || info "kept: /etc/tapkvm, /var/lib/tapkvm (database, accounts, audit trail), /opt/tapkvm (releases), the tapkvm user"
if [ "$PURGE" = 0 ] && [ -e /etc/tapkvm-tunnel ]; then
  info "kept: /etc/tapkvm-tunnel (the token of the tunnel for remote access), cloudflared, the tapkvm-tunnel user. --purge deletes them"
fi
cat <<'EOF'
    left on purpose (change by hand if wanted):
      - boot settings the installer added (config.txt / armbianEnv.txt overlays, USB gadget mode)
      - login shells and Oh My Zsh, packages the installer installed
      - NetworkManager connections (Wi-Fi, the TapKVM-Setup hotspot)
      - ports opened in firewalld or ufw
    A reboot puts the boot settings and kernel modules back as they are now configured.
EOF
