#!/usr/bin/env bash
# Is this machine ready for the TapKVM installer? Runs the small checks in
# scripts/preflight/ one after another: clock, the installer's own tools,
# Wi-Fi and setup-hotspot capability and, as root, the package sources.
#   scripts/preflight.sh               report only: changes nothing
#   sudo scripts/preflight.sh          report, including package sources
#   sudo scripts/preflight.sh --fix    repair what can be repaired safely
# Each check is also a program of its own (scripts/preflight/clock.sh,
# tools.sh, sources.sh, wifi.sh) with the same two modes; read the top of each
# file for what --fix does. The installer runs the same code as its first
# steps, so you rarely need this: it is for finding out *why* an install
# fails on an old image, or for checking a board before you start.
set -uo pipefail
D="$(cd "$(dirname "${BASH_SOURCE[0]}")/preflight" && pwd)"
MODE=report
case "${1:-}" in
  --fix) MODE=fix ;;
  ""|--report) ;;
  -h|--help) sed -n '2,12p' "$0"; exit 0 ;;
  *) sed -n '2,12p' "$0"; exit 2 ;;
esac
# shellcheck source=preflight/common.sh
source "$D/common.sh"
[ "$MODE" = report ] || pf_need_root
# shellcheck source=preflight/clock.sh
source "$D/clock.sh"
# shellcheck source=preflight/tools.sh
source "$D/tools.sh"
# shellcheck source=preflight/sources.sh
source "$D/sources.sh"
# shellcheck source=preflight/wifi.sh
source "$D/wifi.sh"
# shellcheck source=preflight/shells.sh
source "$D/shells.sh"
PM=$(pf_pm)
bad=0
say "Clock"
if [ "$MODE" = fix ]; then fix_clock; else clock_report || bad=1; fi
say "Package sources ($PM)"
if [ "$(id -u)" -ne 0 ]; then
  info "skipped: needs root (sudo scripts/preflight.sh)"
else
  if [ "$MODE" = fix ]; then refresh_package_lists "$PM" fix; ca_certificates "$PM"; else refresh_package_lists "$PM"; fi
  if [ "$PKG_LISTS_OK" = 1 ]; then info "package sources: OK"; else bad=1; fi
fi
say "Tools the installer needs"
if [ "$MODE" = fix ]; then preflight_tools "$PM"; else tools_report || bad=1; fi
brew_report
say "Shells (bash, zsh, Oh My Zsh)"
if [ "$MODE" = fix ]; then shells_packages "$PM"; setup_shells; else shells_report || bad=1; fi
say "Wi-Fi and setup hotspot"
wifi_report
echo
if [ "$bad" = 0 ]; then info "ready for the installer"; else warn "not ready: see the warnings above (sudo scripts/preflight.sh --fix repairs what it safely can)"; fi
exit $bad
