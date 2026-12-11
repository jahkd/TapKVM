# shellcheck shell=bash
# Step 8: start the services; optional read-only root; reboot.
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

# --------------------------------------------------------------- 8. services
say "8/8 Starting services"
systemctl enable tapkvm-netd tapkvm-server >/dev/null
systemctl restart tapkvm-netd
systemctl restart tapkvm-server
sleep 2
systemctl is-active --quiet tapkvm-server && info "tapkvm-server running" || warn "tapkvm-server not running yet: journalctl -u tapkvm-server -e"

if [ "$ASSUME_YES" = 0 ] && command -v raspi-config >/dev/null; then
  if ask "Make the root filesystem read-only (overlay)? Protects against power cuts, but settings/users/Wi-Fi changes will NOT survive reboots (DECISIONS.md D16)." n; then
    raspi-config nonint enable_overlayfs && NEED_REBOOT=1
  fi
fi

HOST=$(hostname)
FP=$(TAPKVM_CONFIG=/etc/tapkvm/config.toml /usr/local/bin/tapkvm-server fingerprint 2>/dev/null || echo "?")
cat <<EOF

$(printf '\033[1;32m')TapKVM is installed.$(printf '\033[0m')
  Web GUI:          https://$HOST.local   (or https://<this Pi's IP>)
  Admin login:      sudo cat /root/tapkvm-admin-credentials.txt
  TLS fingerprint:  $FP
  Manage from SSH:  sudo tapkvm-server admin --help
  Setup hotspot:    TapKVM-Setup-XXXX, password: $HOTSPOT_NOTE
                    (turns on by itself after 2 min without Wi-Fi)
  Docs:             /usr/local/share/doc/tapkvm/docs/
EOF
if [ "$NEED_REBOOT" = 1 ]; then
  echo "  A reboot is needed to apply the changes above."
  if [ "$DO_REBOOT" = yes ] || ask "Reboot now?" n; then systemctl reboot; fi
fi
