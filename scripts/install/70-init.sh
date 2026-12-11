# shellcheck shell=bash
# Step 7: database, certificate, first admin account.
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

# ------------------------------------------------------------------- 7. init
say "7/8 Database, certificate and admin account"
# The hotspot password goes through the environment (not visible in the process
# list) and is written only when chosen now or on a first install: a re-run keeps
# one changed in the web GUI.
PSK_FILE=$(sed -n 's/^[[:space:]]*hotspot_password_file[[:space:]]*=[[:space:]]*"\(.*\)".*/\1/p' /etc/tapkvm/config.toml | head -1)
PSK_FILE="${PSK_FILE:-/etc/tapkvm/hotspot.psk}"
if [ -n "$HOTSPOT_PASSWORD" ]; then
  HP="$HOTSPOT_PASSWORD"; HOTSPOT_NOTE="the password you chose"
elif [ ! -s "$PSK_FILE" ]; then
  HP="$HOTSPOT_DEFAULT"; HOTSPOT_NOTE="'$HOTSPOT_DEFAULT' (the default: change it in Settings → Setup hotspot)"
else
  HP=""; HOTSPOT_NOTE="unchanged (change it in Settings → Setup hotspot)"
fi
(
  if [ -n "$HP" ]; then export TAPKVM_HOTSPOT_PASSWORD="$HP"; fi
  TAPKVM_CONFIG=/etc/tapkvm/config.toml /usr/local/bin/tapkvm-server init --credentials-file /root/tapkvm-admin-credentials.txt
)
unset HP
chown -R "$TAPKVM_USER:$TAPKVM_USER" /var/lib/tapkvm
chmod 600 /root/tapkvm-admin-credentials.txt 2>/dev/null || true
