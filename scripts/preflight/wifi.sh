#!/usr/bin/env bash
# Preflight: is there Wi-Fi, and can it be the setup hotspot? The hotspot
# needs a Wi-Fi interface that supports access-point mode. A PC or an
# Ethernet-only board has none; some USB adapters can't do AP mode. Probed,
# never assumed from the board; the server checks the same at run time
# (crates/tapkvm-server/src/wifi_cap.rs).
#   scripts/preflight/wifi.sh           report (changes nothing; no --fix)
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

# First Wi-Fi interface (prints nothing when there is none).
wifi_iface() {
  local d
  for d in /sys/class/net/*/phy80211; do
    [ -e "$d" ] && { basename "$(dirname "$d")"; return 0; }
  done
  return 0
}

# Does `iw phy … info` output (stdin) list AP among the supported modes?
iw_lists_ap() {
  awk '
    /Supported interface modes/ { m = 1; next }
    m && /^[ \t]*\* /           { if ($2 == "AP") found = 1; next }
    m                           { m = 0 }
    END                         { exit !found }'
}

wifi_can_ap() { # wifi_can_ap IFACE
  local phy; phy=$(cat "/sys/class/net/$1/phy80211/name" 2>/dev/null) || return 1
  iw phy "$phy" info 2>/dev/null | iw_lists_ap
}

wifi_report() {
  local i; i=$(wifi_iface)
  if [ -z "$i" ]; then
    info "no Wi-Fi interface on this device: network over Ethernet only, no setup hotspot"
  elif ! command -v iw >/dev/null; then
    info "Wi-Fi $i found; 'iw' is not installed yet, so access-point mode can't be checked"
  elif wifi_can_ap "$i"; then
    info "Wi-Fi $i: access-point mode supported (setup hotspot available)"
  else
    warn "Wi-Fi $i can't act as an access point: no setup hotspot. Keep Ethernet available for recovery"
  fi
  # D134: wifi_iface = "auto" (the default) finds it; only a fixed other name needs changing.
  if [ -n "$i" ] && [ "$i" != wlan0 ]; then
    local set; set=$(sed -n 's/^wifi_iface *= *"\([^"]*\)".*/\1/p' /etc/tapkvm/config.toml 2>/dev/null | head -1)
    case "$set" in
      ""|auto|"$i") info "Wi-Fi interface $i (found by wifi_iface = \"auto\")" ;;
      *) if [ ! -e "/sys/class/net/$set" ]; then
           info "Wi-Fi interface $i (config.toml names $set, which this machine doesn't have; TapKVM uses $i)"
         else warn "the Wi-Fi interface is $i, but /etc/tapkvm/config.toml says wifi_iface = \"$set\": set it to \"auto\" or \"$i\""; fi ;;
    esac
  fi
  if [ "${WIFI:-1}" = 1 ] && command -v rfkill >/dev/null && rfkill list wifi 2>/dev/null | grep -q 'Soft blocked: yes'; then
    warn "Wi-Fi is blocked (rfkill): often no Wi-Fi country is set. The installer unblocks it (not with --no-wifi); set a country with WIFI_COUNTRY=XX"
  fi
}

if pf_is_main; then
  set -uo pipefail
  wifi_report
fi
