# shellcheck shell=bash
# Step 5: Wi-Fi country, power saving off, the setup hotspot.
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

# ------------------------------------------------------------------- 5. Wi-Fi
say "5/8 Wi-Fi and setup hotspot"
# Is there Wi-Fi at all, and can it be the setup hotspot? Said here so nobody
# waits for a hotspot this hardware can never start (scripts/preflight/wifi.sh).
wifi_report
# Some images start with Wi-Fi soft-blocked until a country is set (Raspberry
# Pi OS): unblock now and at every boot, unless the owner wants Wi-Fi off.
wifi_radio_setup
if [ -n "${WIFI_COUNTRY:-}" ]; then
  [[ "$WIFI_COUNTRY" =~ ^[A-Za-z]{2}$ ]] || die "WIFI_COUNTRY must be a two-letter code"
  WIFI_COUNTRY=${WIFI_COUNTRY^^}
  iw reg set "$WIFI_COUNTRY" 2>/dev/null || true
  # raspi-config also turns the radio on: not with --no-wifi.
  if [ "$WIFI" = 1 ] && command -v raspi-config >/dev/null; then raspi-config nonint do_wifi_country "$WIFI_COUNTRY" >/dev/null 2>&1 || true
  else install -D -m 644 /dev/stdin /etc/modprobe.d/tapkvm-wifi-country.conf <<< "options cfg80211 ieee80211_regdom=$WIFI_COUNTRY"; fi
  info "Wi-Fi country: $WIFI_COUNTRY"
elif [ "$WIFI" = 1 ] && [ "$(iw reg get 2>/dev/null | awk '/^global/{getline; print $2; exit}')" = "00:" ]; then
  warn "no Wi-Fi country set: some channels stay off; re-run with WIFI_COUNTRY=XX"
fi
# SSH: the way in for the admin CLI and recovery. Key login is set up by the
# owner; turning off password login is offered on the Security checks page.
for u in ssh sshd; do systemctl enable --now "$u.service" >/dev/null 2>&1 && break; done
install_file "$REPO/deploy/nm-wifi-powersave.conf" /etc/NetworkManager/conf.d/tapkvm-wifi-powersave.conf 0644 || true
install_file "$REPO/deploy/nm-captive-portal.conf" /etc/NetworkManager/dnsmasq-shared.d/tapkvm-captive.conf 0644 || true
[ "$WIFI" = 0 ] || info "hotspot: SSID TapKVM-Setup-XXXX (starts after 2 min without Wi-Fi); password set in step 7"
systemctl is-active --quiet NetworkManager && nmcli general reload >/dev/null 2>&1 || true
