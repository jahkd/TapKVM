# shellcheck shell=bash
# Step 1a (only with --reset): put TapKVM back to "never installed" on this
# device, so the steps after this one do a first install.
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.
#
# Removed, and not recoverable without a backup:
#   /var/lib/tapkvm   accounts, authenticator secrets, paired apps, settings, the
#                  audit trail, the TLS certificate (its fingerprint changes, so
#                  apps must accept the new one), disk images, saved recordings
#   /etc/tapkvm       configuration and the hotspot password
#   /root/tapkvm-admin-credentials.txt
#   the setup hotspot's NetworkManager profile
#   remote access: the tunnel's token (/etc/tapkvm-tunnel) and its unit
#   update releases with their database copies, update logs (D89)
#   TapKVM's network-share mounts, journal, kernel-module and time-server settings
#   (kept: its SSH policy and sudo rules, see below)
# Kept as /root/factory-reset-<time>.audit.jsonl: the audit trail, with an entry for this reset.
# Kept: the operating system, its packages, the boot configuration, Linux
# accounts and SSH keys, the cloudflared program, and the saved Wi-Fi networks (removing those would
# take a headless device off the network).
[ "${RESET:-0}" = 1 ] || return 0

say "1a/8 Reset: removing TapKVM's data and settings"
# A share mounted inside the data folder must not be emptied by the removal.
if command -v findmnt >/dev/null && findmnt -rno TARGET | grep -q '^/var/lib/tapkvm/'; then
  die "something is mounted below /var/lib/tapkvm ($(findmnt -rno TARGET | grep '^/var/lib/tapkvm/' | tr '\n' ' ')). Unmount it first; nothing was removed."
fi
if [ "$ASSUME_YES" != 1 ] || [ "${RESET_CONFIRMED:-0}" != 1 ]; then
  [ -t 0 ] || die "--reset removes all of TapKVM's data. Run it in a terminal and confirm, or pass --reset-confirmed as well; nothing was removed."
  info "This removes every TapKVM account, setting, paired app, the audit trail, the TLS certificate and the token of the tunnel for remote access."
  info "A copy of the audit trail stays in /root."
  info "It can't be undone. Take a backup first if you want any of it (System → Backup)."
  read -rp "    Type RESET to go on: " _answer
  [ "$_answer" = RESET ] || die "not confirmed; nothing was removed"
fi
systemctl stop tapkvm-server tapkvm-netd 2>/dev/null || true
# Network shares TapKVM mounted (Settings → Storage): their credentials go with
# /etc/tapkvm, so their mount units would fail at every boot. Unmount and remove
# them first, so nothing below can reach into a share (gap G5).
for unit in /etc/systemd/system/mnt-tapkvm-*.mount; do
  [ -e "$unit" ] || continue
  systemctl disable --now "$(basename "$unit")" >/dev/null 2>&1 || true
  rm -f "$unit"
done
if command -v findmnt >/dev/null && findmnt -rno TARGET | grep -q '^/mnt/tapkvm/'; then
  findmnt -rno TARGET | grep '^/mnt/tapkvm/' | sort -r | while read -r m; do umount "$m" 2>/dev/null || umount -l "$m" || true; done
fi
findmnt -rno TARGET 2>/dev/null | grep -q '^/mnt/tapkvm/' && die "a share under /mnt/tapkvm is still mounted; unmount it and run again (nothing else was removed)"
rmdir /mnt/tapkvm/* /mnt/tapkvm 2>/dev/null || true
# System settings TapKVM's pages wrote, so a fresh install starts from the
# defaults again and the pages show the truth:
#   journal on the SD card, kernel modules loaded at boot, TapKVM's time servers.
# Kept on purpose: TapKVM's SSH policy (/etc/ssh/sshd_config.d/10-tapkvm.conf, e.g.
# "no password logins") and passwordless-sudo rules made for Linux accounts:
# removing them could open the device up; change them on the new install.
rm -f /etc/systemd/journald.conf.d/tapkvm-zz-storage.conf /etc/modules-load.d/tapkvm-admin.conf \
      /etc/systemd/timesyncd.conf.d/50-tapkvm.conf
# The Wi-Fi choice too: a unit that --no-wifi left turned off would look like a choice of the owner (D200).
wifi_choice_forget
# Before the services start again in the last step: else the tunnel of the last owner starts too.
tunnel_forget
systemctl daemon-reload 2>/dev/null || true
systemctl restart systemd-journald 2>/dev/null || true
systemctl try-restart systemd-timesyncd 2>/dev/null || true
if command -v nmcli >/dev/null; then
  nmcli connection delete id tapkvm-hotspot >/dev/null 2>&1 || true
fi
# The installed program records the reset, sends it to the audit collector and saves the
# trail (D140), all before the data goes. A program that cannot do it does not stop the reset,
# but the person hears it.
if [ -x /usr/local/bin/tapkvm-server ] && [ -f /var/lib/tapkvm/tapkvm.db ]; then
  # A file of an earlier reset is not the copy of this trail.
  _before=" $(cd /var/lib/tapkvm && echo factory-reset-*.audit.jsonl) "
  _new=0
  _said=$(TAPKVM_CONFIG=/etc/tapkvm/config.toml timeout -k 5 60 /usr/local/bin/tapkvm-server --data-dir /var/lib/tapkvm factory-reset --yes 2>&1) \
    || warn "the installed TapKVM could not record the reset in its audit trail"
  # The program goes on after a problem with the trail or the collector, and says so.
  printf '%s\n' "$_said" | tr -d '\000-\010\013-\037\177' | { grep -E 'could not|did not|[Ee]rror' || true; } \
    | while read -r _line; do warn "$_line"; done
fi
for f in /var/lib/tapkvm/factory-reset-*.audit.jsonl; do
  [ -f "$f" ] && [ ! -L "$f" ] || continue   # the folder belongs to the service account: no links
  case "${_before:-}" in *" $(basename "$f") "*) ;; *) _new=1 ;; esac
  if install -m 600 "$f" /root/; then
    info "the audit trail of this device is kept in /root/$(basename "$f")"
  else
    warn "could not keep the audit trail $f"
  fi
done
[ "${_new:-1}" = 1 ] || warn "no copy of the audit trail is in /root: the installed TapKVM did not save one"
rm -rf --one-file-system /var/lib/tapkvm /var/lib/tapkvm-restore /var/lib/tapkvm-updates /etc/tapkvm /run/tapkvm
# Update releases (with their database copies), their state and logs (D89).
rm -rf --one-file-system /opt/tapkvm/releases /var/log/tapkvm-update
rm -f /opt/tapkvm/current /opt/tapkvm/previous /opt/tapkvm/update-state.json
rm -f /root/tapkvm-admin-credentials.txt
info "removed. The steps below install TapKVM as new: a new admin password is written to /root/tapkvm-admin-credentials.txt"
