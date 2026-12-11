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
# Kept: the operating system, its packages, the boot configuration, Linux
# accounts and SSH keys, and the saved Wi-Fi networks (removing those would
# take a headless device off the network).
[ "${RESET:-0}" = 1 ] || return 0

say "1a/8 Reset: removing TapKVM's data and settings"
# A share mounted inside the data folder must not be emptied by the removal.
if command -v findmnt >/dev/null && findmnt -rno TARGET | grep -q '^/var/lib/tapkvm/'; then
  die "something is mounted below /var/lib/tapkvm ($(findmnt -rno TARGET | grep '^/var/lib/tapkvm/' | tr '\n' ' ')). Unmount it first; nothing was removed."
fi
if [ "$ASSUME_YES" != 1 ] || [ "${RESET_CONFIRMED:-0}" != 1 ]; then
  [ -t 0 ] || die "--reset removes all of TapKVM's data. Run it in a terminal and confirm, or pass --reset-confirmed as well; nothing was removed."
  info "This removes every TapKVM account, setting, paired app, the audit trail and the TLS certificate."
  info "It can't be undone. Take a backup first if you want any of it (System → Backup)."
  read -rp "    Type RESET to go on: " _answer
  [ "$_answer" = RESET ] || die "not confirmed; nothing was removed"
fi
systemctl stop tapkvm-server tapkvm-netd 2>/dev/null || true
if command -v nmcli >/dev/null; then
  nmcli connection delete id tapkvm-hotspot >/dev/null 2>&1 || true
fi
rm -rf --one-file-system /var/lib/tapkvm /etc/tapkvm /run/tapkvm
# Update releases (with their database copies), their state and logs (D89).
rm -rf --one-file-system /opt/tapkvm/releases /var/log/tapkvm-update
rm -f /opt/tapkvm/current /opt/tapkvm/previous /opt/tapkvm/update-state.json
rm -f /root/tapkvm-admin-credentials.txt
info "removed. The steps below install TapKVM as new: a new admin password is written to /root/tapkvm-admin-credentials.txt"
