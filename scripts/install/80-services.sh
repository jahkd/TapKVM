# shellcheck shell=bash
# Step 8: start the services; optional read-only root; reboot.
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

# --------------------------------------------------------------- 8. services
say "8/8 Starting services"
# Configured folders outside the unit's defaults get a sandbox drop-in (D106).
TAPKVM_CONFIG=/etc/tapkvm/config.toml /usr/local/bin/tapkvm-server writable-paths --install || warn "could not write the writable-folders drop-in"
# D109: on SELinux systems give every file the installer wrote its default
# label (a unit file with a wrong label is refused by systemd). No-op elsewhere.
if [ -e /sys/fs/selinux/enforce ]; then
  if command -v restorecon >/dev/null; then
    restorecon -RF /usr/local/bin/tapkvm-server /etc/tapkvm /etc/systemd/system/tapkvm-* /var/lib/tapkvm 2>/dev/null || warn "restorecon reported problems"
    systemctl daemon-reload
  else
    warn "SELinux is on but restorecon is missing (package policycoreutils)"
  fi
fi
systemctl enable tapkvm-netd tapkvm-server >/dev/null
# Remote access on (D159): this version's tunnel unit, enabled again so it is also
# wanted by the server (an older unit stayed off after an update until the next boot).
if systemctl is-enabled --quiet tapkvm-tunnel 2>/dev/null; then
  install_file "$REPO/deploy/tapkvm-tunnel.service" /etc/systemd/system/tapkvm-tunnel.service 0644 || true
  systemctl daemon-reload
  systemctl reenable tapkvm-tunnel >/dev/null 2>&1 || warn "could not enable tapkvm-tunnel again"
fi
systemctl restart tapkvm-netd
systemctl restart tapkvm-server
sleep 2
if systemctl is-active --quiet tapkvm-server; then
  info "tapkvm-server running"
else
  warn "tapkvm-server not running yet: journalctl -u tapkvm-server -e"
fi

# D121: the security tools this system supports (the binary decides which:
# package manager, OS family), once per device. The server installs them in
# the background, so the installer does not wait for a slow board.
if [ -e "$SECURITY_TOOLS_MARK" ]; then
  : # offered before: the admin page manages them now
elif [ "${SECURITY_TOOLS:-1}" = 0 ]; then
  info "security tools: not installed (--no-security-tools); Security checks offers them with Fix"
  echo "declined $(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$SECURITY_TOOLS_MARK"
else
  echo "offered $(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$SECURITY_TOOLS_MARK"
  tools_out=""
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    tools_out=$(/usr/local/bin/tapkvm-server admin tools enable --once 2>&1) && break
    sleep 2
  done
  if [ -n "$tools_out" ] && ! grep -q "^error\|Error" <<<"$tools_out"; then
    info "security tools (fail2ban, needrestart, apt-listbugs, libpam-tmpdir):"
    while IFS= read -r l; do info "  $l"; done <<<"$tools_out"
  else
    warn "security tools not scheduled (${tools_out:-no answer}); install them later with Fix on the Security checks page"
  fi
fi

if [ "$ASSUME_YES" = 0 ] && command -v raspi-config >/dev/null; then
  if ask "Make the root filesystem read-only (overlay)? Protects against power cuts, but settings/users/Wi-Fi changes will NOT survive reboots (DECISIONS.md D16)." n; then
    raspi-config nonint enable_overlayfs && NEED_REBOOT=1
  fi
fi

# Hardware watchdog (D134, D142): scripts/lib/watchdog.sh reads the value
# systemd really uses, leaves an existing one alone and never re-executes
# systemd (that reset the Pi Zero W during every update before 1.0.14).
# shellcheck source=../lib/watchdog.sh
source "$REPO/scripts/lib/watchdog.sh"
watchdog_setup

# The distribution's own firewall (D134): Fedora and Enterprise Linux run
# firewalld, and Ubuntu's ufw may be on. Their rules apply next to
# TapKVM's own, so a fresh install would be unreachable. Open the admin page
# (and the plain-HTTP redirect / hotspot page) there; everything else stays
# with the Security checks page (G10), where its Fix opens what features need.
fw_ports=()
p=$(sed -n 's/^https_port *= *\([0-9]*\).*/\1/p' /etc/tapkvm/config.toml 2>/dev/null | head -1); fw_ports+=("${p:-443}")
p=$(sed -n 's/^http_port *= *\([0-9]*\).*/\1/p' /etc/tapkvm/config.toml 2>/dev/null | head -1); [ "${p:-80}" = 0 ] || fw_ports+=("${p:-80}")
if systemctl is-active --quiet firewalld 2>/dev/null && command -v firewall-cmd >/dev/null; then
  for p in "${fw_ports[@]}"; do firewall-cmd -q --permanent --add-port="$p/tcp" 2>/dev/null || true; done
  firewall-cmd -q --permanent --add-service=mdns 2>/dev/null || true
  if firewall-cmd -q --reload 2>/dev/null; then
    info "firewalld: admin page port(s) ${fw_ports[*]}/tcp and mDNS opened"
  else
    warn "firewalld is running and could not be changed: open ${fw_ports[*]}/tcp yourself, or the admin page is unreachable"
  fi
elif command -v ufw >/dev/null && ufw status 2>/dev/null | grep -q "^Status: active"; then
  for p in "${fw_ports[@]}"; do ufw allow "$p/tcp" comment TapKVM >/dev/null 2>&1 || true; done
  info "ufw: admin page port(s) ${fw_ports[*]}/tcp opened"
fi

# The name under the router's domain if it advertises one, else mDNS (.local).
HOST=$(/usr/local/bin/tapkvm-server name 2>/dev/null || echo "$(hostname).local")
FP=$(TAPKVM_CONFIG=/etc/tapkvm/config.toml /usr/local/bin/tapkvm-server fingerprint 2>/dev/null || echo "?")
cat <<EOF

$(printf '\033[1;32m')TapKVM is installed.$(printf '\033[0m')
  Web GUI:          https://$HOST   (or https://<this device's IP address>)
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
