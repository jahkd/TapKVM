# shellcheck shell=bash
# Step 6: user, directories, binary, config, service files.
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

# ----------------------------------------------------------- 6. install files
say "6/8 Installing TapKVM"
# The service account (D85): TapKVM runs as it, and nobody signs in as it.
# It gets a random free id from the system range, the same number for
#    user and group, so it is not the predictable "first free system id".
systemctl stop tapkvm-server 2>/dev/null || true
if ! id "$TAPKVM_USER" >/dev/null 2>&1; then
  TAPKVM_ID=$(free_system_id) || die "no free system user id for $TAPKVM_USER"
  getent group "$TAPKVM_USER" >/dev/null || groupadd --system --gid "$TAPKVM_ID" "$TAPKVM_USER"
  useradd --system --uid "$TAPKVM_ID" --gid "$TAPKVM_USER" --home-dir /var/lib/tapkvm --no-create-home \
    --shell "$(nologin_shell)" --comment "TapKVM service account (no login)" "$TAPKVM_USER"
  info "service account $TAPKVM_USER created (id $TAPKVM_ID)"
  # The rule for /dev/hidg* (30-boot-config.sh) names this group: udev read it before the group was there.
  udevadm control --reload >/dev/null 2>&1 || true
fi
# No way in: no password (locked), no shell, no SSH keys of its own.
usermod --lock --shell "$(nologin_shell)" "$TAPKVM_USER" 2>/dev/null || true
# The unit's SupplementaryGroups (video audio render): systemd refuses to start
# it when one is missing, and a minimal system without udev's rules may lack
# render (Debian 13 in a container, D156). Made as udev makes them: system groups.
for g in video audio render; do
  getent group "$g" >/dev/null || { groupadd --system "$g" && info "group $g created (the service account needs it)"; }
  usermod -aG "$g" "$TAPKVM_USER"
done
# D135/D140: the TPM device (/dev/tpmrm0) is made group tss's, and the account a member.
sh "$REPO/scripts/lib/tpm-access.sh" "$REPO" "$TAPKVM_USER"
install -d -m 0755 /etc/tapkvm
install -d -m 0750 -o "$TAPKVM_USER" -g "$TAPKVM_USER" /var/lib/tapkvm
install -d -m 0755 /usr/local/lib/tapkvm /usr/local/share/doc/tapkvm
if systemctl is-active --quiet tapkvm-server; then systemctl stop tapkvm-server; fi
# A new file that takes the name: a kill or a power cut never leaves half a program.
install -m 0755 "$BINARY" /usr/local/bin/.tapkvm-server.new
sync /usr/local/bin/.tapkvm-server.new
mv -fT /usr/local/bin/.tapkvm-server.new /usr/local/bin/tapkvm-server
info "installed /usr/local/bin/tapkvm-server"
[ -f /etc/tapkvm/config.toml ] || { install -m 0644 "$REPO/deploy/config.example.toml" /etc/tapkvm/config.toml; info "installed /etc/tapkvm/config.toml"; }
# A board chosen for this install (TAPKVM_BOARD=vendor/board) is saved, so the
# services use the same profile as the installer (audit C1).
if [ "${TAPKVM_BOARD_CHOSEN:-}" = environment ]; then
  TAPKVM_CONFIG=/etc/tapkvm/config.toml /usr/local/bin/tapkvm-server board set "$TAPKVM_BOARD_ID" >/dev/null || die "could not save the board $TAPKVM_BOARD_ID in /etc/tapkvm/config.toml"
  info "board $TAPKVM_BOARD_ID saved in /etc/tapkvm/config.toml ([board] id)"
fi
# Updates (D89): the keys update packages must be signed with, exactly as
# this release ships them (a key it no longer ships is removed, 1.2.0 audit).
install_update_keys "$REPO/deploy/update-keys" /etc/tapkvm/update-keys
rm -f /usr/local/lib/tapkvm/update-check.sh
# Installed from somewhere other than a release folder (a copied project, the
# deploy script): the recorded current/previous releases no longer describe
# what is installed. Forget them; the next update makes a release from what is
# installed now, so there is always something to go back to.
case "$(readlink -f "$REPO")" in
  /opt/tapkvm/releases/*) ;;
  *) rm -f /opt/tapkvm/current /opt/tapkvm/previous ;;
esac
install_file "$REPO/deploy/tapkvm-server.service" /etc/systemd/system/tapkvm-server.service 0644 || true
install_file "$REPO/deploy/tapkvm-netd.service" /etc/systemd/system/tapkvm-netd.service 0644 || true
tunnel_unit_refresh
cp -r "$REPO/README.md" "$REPO/docs" /usr/local/share/doc/tapkvm/ 2>/dev/null || true
systemctl daemon-reload
