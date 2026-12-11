#!/usr/bin/env bash
# Preflight: is the clock right? Boards without a battery-backed clock (every
# Raspberry Pi) boot with an old date, and then package downloads and HTTPS
# fail with errors that don't say why ("certificate is not yet valid",
# "Release file is not valid yet").
#   scripts/preflight/clock.sh          report: synchronised? how far off?
#   sudo scripts/preflight/clock.sh --fix
# --fix: turns NTP on and waits half a minute; if it stays unsynchronised and
# the date is more than 10 minutes off, sets it from two web servers that
# agree with each other (plain HTTP `Date:` headers: HTTPS can't be used while
# the clock is wrong). That is a rough, unauthenticated setting to get NTP and
# HTTPS working again; it is never used when NTP is synchronised, and never
# sets a date earlier than CLOCK_FLOOR (the installer passes the build time).
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

PF_TIME_HOSTS="deb.debian.org archive.ubuntu.com connectivitycheck.gstatic.com detectportal.firefox.com"

clock_synced() { [ "$(timedatectl show -p NTPSynchronized --value 2>/dev/null)" = yes ]; }

# `Date:` of a plain-HTTP reply as Unix time. Uses bash's own networking:
# curl may not be installed yet.
http_time() { # http_time HOST
  local host=$1 line
  line=$( { exec 3<>"/dev/tcp/$host/80" && printf 'HEAD / HTTP/1.0\r\nHost: %s\r\nConnection: close\r\n\r\n' "$host" >&3 \
            && timeout 6 grep -i -m1 '^date:' <&3; } 2>/dev/null ) || return 1
  line=${line#*: }; line=${line%$'\r'}
  date -u -d "$line" +%s 2>/dev/null
}

# Two web servers' idea of the time, if two answer and agree within 2 minutes.
# Prints one Unix time; fails otherwise.
web_time() {
  local host t times=()
  for host in $PF_TIME_HOSTS; do
    t=$(timeout 10 bash -c "$(declare -f http_time); http_time $host" 2>/dev/null) && [ -n "$t" ] && times+=("$t")
    [ ${#times[@]} -ge 2 ] && break
  done
  [ ${#times[@]} -ge 2 ] || return 1
  local a=${times[0]} b=${times[1]}
  [ $(( a > b ? a - b : b - a )) -le 120 ] || return 2
  echo "$a"
}

clock_report() {
  local now t off
  now=$(date +%s)
  if clock_synced; then info "clock: synchronised by NTP ($(date -u '+%Y-%m-%d %H:%M') UTC)"; return 0; fi
  if t=$(web_time); then
    off=$(( now - t ))
    if [ "${off#-}" -le 600 ]; then info "clock: not NTP-synchronised, but within 10 minutes of two web servers"; return 0; fi
    warn "clock is wrong: it says $(date -u '+%Y-%m-%d %H:%M') UTC, two web servers say $(date -u -d "@$t" '+%Y-%m-%d %H:%M') UTC (fix: sudo scripts/preflight/clock.sh --fix)"
    return 1
  fi
  warn "clock: not NTP-synchronised and no time source answered (no network yet?)"
  return 1
}

fix_clock() {
  local floor=${CLOCK_FLOOR:-0} i now t
  if clock_synced; then info "clock: synchronised ($(date -u '+%Y-%m-%d %H:%M') UTC)"; return 0; fi
  # Ask for NTP and give it half a minute (not where there is no time service
  # to ask, e.g. a container).
  if timedatectl set-ntp true 2>/dev/null; then
    for i in $(seq 1 15); do clock_synced && break; sleep 2; done
  fi
  if clock_synced; then info "clock: synchronised by NTP ($(date -u '+%Y-%m-%d %H:%M') UTC)"; return 0; fi
  now=$(date +%s)
  t=$(web_time); case $? in
    0) ;;
    2) warn "time sources disagree; leaving the clock alone"; return 0 ;;
    *) if [ "$now" -lt "$floor" ]; then
         warn "the clock is wrong ($(date -u '+%Y-%m-%d')) and no time source answered: downloads will fail until the network works or the date is set (sudo date -s 'YYYY-MM-DD HH:MM')"
       else
         warn "clock not synchronised (NTP unreachable); the date looks plausible, continuing"
       fi
       return 0 ;;
  esac
  if [ $(( now > t ? now - t : t - now )) -le 600 ]; then info "clock: not NTP-synchronised, but within 10 minutes of two web servers"; return 0; fi
  if [ "$t" -lt "$floor" ]; then warn "time sources report a date before this program was built; leaving the clock alone"; return 0; fi
  date -u -s "@$t" >/dev/null && info "clock: was $(date -u -d "@$now" '+%Y-%m-%d %H:%M'), set to $(date -u '+%Y-%m-%d %H:%M') UTC from two web servers that agree (NTP will refine it)"
}

if pf_is_main; then
  set -uo pipefail
  case "${1:-}" in
    --fix) pf_need_root; fix_clock ;;
    ""|--report) clock_report ;;
    *) sed -n '2,13p' "$0"; exit 2 ;;
  esac
fi
