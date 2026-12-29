#!/usr/bin/env bash
# Test of installer helpers (scripts/install/lib.sh): swap stays off the SD card,
# Wi-Fi stays off when the owner wants that, and smartd does not fail on a device without a disk
# that it can monitor. rfkill, nmcli, systemctl and smartd are stand-ins that
# write down their calls. No root needed, nothing outside a temporary folder changes.
# The quoted commands run later, in the shell of the installer: they expand there.
# `fail` ends the test, so `A && B || fail` is safe.
# shellcheck disable=SC2016,SC2015
set -euo pipefail
cd "$(dirname "$0")/../.."
T=$(mktemp -d); export T; trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; [ ! -f "$T/calls" ] || sed 's/^/  call: /' "$T/calls" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
U=tapkvm-rfkill-unblock.service

mkdir -p "$T/bin"
for c in rfkill nmcli; do printf '#!/bin/sh\necho "%s $*" >> "$CALLS"\n' "$c" > "$T/bin/$c"; done
cat > "$T/bin/systemctl" <<'EOS'
#!/bin/sh
echo "systemctl $*" >> "$CALLS"
case "$1" in
  is-enabled) echo "${UNIT_STATE:-enabled}" ;;
  is-failed) [ "${SMARTD_FAILED:-0}" = 1 ] ;;
esac
EOS
chmod +x "$T/bin/"*

run() { # run 'assignments; function' in a new shell with the stand-ins
  : > "$T/calls"
  CALLS="$T/calls" PATH="$T/bin:$PATH" SYSTEMD_DIR="$T/etc" SYSTEMD_VENDOR_DIRS="$T/vendor" \
    bash -c "set -euo pipefail; REPO=.; source scripts/install/lib.sh; $1" > "$T/out" 2>&1 || { cat "$T/out" >&2; fail "'$1' ended with an error"; }
}
called() { grep -qF -- "$1" "$T/calls"; }
fresh() { rm -rf "${T:?}/etc" "${T:?}/vendor"; mkdir -p "$T/etc" "$T/vendor"; }

# --- Swap. rpi-swap (Raspberry Pi OS 13) also writes the swap in memory to a file on the card.
rm -rf "$T/rpi"; mkdir -p "$T/rpi/swap.conf.d"; printf '[Main]\n#Mechanism=auto\n' > "$T/rpi/swap.conf"
run 'NEED_REBOOT=0; RPI_SWAP_DIR=$T/rpi swap_in_ram_only; echo "reboot=$NEED_REBOOT"'
grep -qx "Mechanism=zram" "$T/rpi/swap.conf.d/50-tapkvm.conf" || fail "swap still goes to the SD card"; ok
grep -qx "reboot=1" "$T/out" || fail "the new swap setting needs a restart"; ok
run 'NEED_REBOOT=0; RPI_SWAP_DIR=$T/rpi swap_in_ram_only; echo "reboot=$NEED_REBOOT"'
grep -qx "reboot=0" "$T/out" || fail "a second run changes the swap again"; ok
# A choice of the owner stays, in the file or in a drop-in.
rm "$T/rpi/swap.conf.d/50-tapkvm.conf"; printf '[Main]\nMechanism = swapfile\n' > "$T/rpi/swap.conf.d/90-mine.conf"
run 'NEED_REBOOT=0; RPI_SWAP_DIR=$T/rpi swap_in_ram_only'
[ ! -e "$T/rpi/swap.conf.d/50-tapkvm.conf" ] || fail "the swap choice of the owner was changed"; ok
rm "$T/rpi/swap.conf.d/90-mine.conf"; printf '[Main]\nMechanism=none\n' > "$T/rpi/swap.conf"
run 'NEED_REBOOT=0; RPI_SWAP_DIR=$T/rpi swap_in_ram_only'
[ ! -e "$T/rpi/swap.conf.d/50-tapkvm.conf" ] || fail "the swap choice in swap.conf was changed"; ok
# A system without rpi-swap (Armbian, Debian) gets no such file.
run 'NEED_REBOOT=0; RPI_SWAP_DIR=$T/none swap_in_ram_only'
[ ! -e "$T/none" ] || fail "a folder for rpi-swap on a system without it"; ok

# --- Wi-Fi
fresh
run 'wifi_radio_setup; echo "WIFI=$WIFI"'
called "rfkill unblock wifi" && called "systemctl enable $U" || fail "a new device: Wi-Fi goes on"; ok
grep -q "rfkill unblock wifi" "$T/etc/$U" || fail "the unit is missing"; ok
grep -q -- "--no-wifi" "$T/out" || fail "the output does not name --no-wifi"; ok
run 'WIFI=0 SET_WIFI=1; wifi_radio_setup'
called "rfkill unblock" && fail "--no-wifi turned Wi-Fi on"; ok
called "systemctl disable $U" || fail "--no-wifi leaves the unit on"; ok
# The owner turned the unit off by hand: a later run or update keeps that.
export UNIT_STATE=disabled
run 'wifi_radio_setup; echo "WIFI=$WIFI"'
called "rfkill unblock" && fail "an update turned Wi-Fi on again"; ok
called "systemctl enable" && fail "an update turned the unit on again"; ok
grep -qx "WIFI=0" "$T/out" || fail "the choice is not kept for install.env"; ok
# A reset puts the device back to new: the unit that is off is no choice any more.
echo unit > "$T/etc/$U"
run 'wifi_choice_forget; [ ! -e "$SYSTEMD_DIR/'$U'" ]; wifi_radio_setup; echo "WIFI=$WIFI"'
called "rfkill unblock wifi" && grep -qx "WIFI=1" "$T/out" || fail "--reset keeps Wi-Fi off"; ok
grep -qx wifi_choice_forget scripts/install/12-reset.sh || fail "--reset does not forget the Wi-Fi choice"; ok
run 'WIFI=1 SET_WIFI=1; wifi_radio_setup'
called "rfkill unblock wifi" && called "nmcli radio wifi on" && called "systemctl enable $U" || fail "--wifi turns it on again"; ok
# Only for the hotspot (D220): the unit that is off is not "Wi-Fi off", and the radio is not turned on.
run 'WIFI=hotspot SET_WIFI=0; wifi_radio_setup; echo "WIFI=$WIFI"; HOTSPOT_NOTE=x; hotspot_summary'
grep -qx "WIFI=hotspot" "$T/out" || fail "an update forgets --wifi-hotspot-only"; ok
called "rfkill unblock" && fail "--wifi-hotspot-only turned Wi-Fi on"; ok
called "systemctl disable $U" || fail "--wifi-hotspot-only leaves the unit on"; ok
grep -q "TapKVM-Setup-XXXX" "$T/out" || fail "--wifi-hotspot-only: the summary does not name the hotspot"; ok
unset UNIT_STATE

# The whole step with a country set: raspi-config also turns the radio on, so
# --no-wifi must not call it. "install" is a stand-in: nothing goes to /etc.
for c in raspi-config iw install; do printf '#!/bin/sh\necho "%s $*" >> "$CALLS"\n' "$c" > "$T/bin/$c"; chmod +x "$T/bin/$c"; done
step() { run "say() { :; }; wifi_report() { :; }; install_file() { return 1; }; WIFI_COUNTRY=de $1; source scripts/install/50-wifi.sh"; }
fresh; step 'WIFI=0 SET_WIFI=1'
called raspi-config && fail "--no-wifi: raspi-config turned the radio on"; ok
called "rfkill unblock" && fail "--no-wifi: the step turned Wi-Fi on"; ok
called "iw reg set DE" && called "tapkvm-wifi-country.conf" || fail "--no-wifi: the country is not kept"; ok
grep -q "hotspot: SSID" "$T/out" && fail "--no-wifi promises a hotspot"; ok
# Wi-Fi off is a choice, so nothing warns about it. With Wi-Fi on, both warnings stay.
NOC='true; iw() { printf "global\ncountry 00: DFS-UNSET\n"; }; WIFI_COUNTRY='
RFK='source scripts/preflight/wifi.sh; wifi_iface() { :; }; rfkill() { echo "Soft blocked: yes"; }; wifi_report'
step "$NOC; WIFI=0 SET_WIFI=1"; grep -q "no Wi-Fi country" "$T/out" && fail "--no-wifi: a warning about the country"; ok
step "$NOC; WIFI=1 SET_WIFI=0"; grep -q "no Wi-Fi country" "$T/out" || fail "Wi-Fi on: no warning about the country"; ok
run "WIFI=0; $RFK"; grep -q "Wi-Fi is blocked" "$T/out" && fail "--no-wifi: a warning about the blocked radio"; ok
run "WIFI=1; $RFK"; grep -q "Wi-Fi is blocked" "$T/out" || fail "Wi-Fi on: no warning about the blocked radio"; ok
step 'WIFI=1 SET_WIFI=0'
called "raspi-config nonint do_wifi_country DE" && called "rfkill unblock wifi" || fail "Wi-Fi on: the country step"; ok
grep -q "hotspot: SSID" "$T/out" || fail "Wi-Fi on: the hotspot is not named"; ok
rm "$T/bin/"{raspi-config,iw,install}

# --- smartd
for u in smartmontools smartd; do
  fresh; echo unit > "$T/vendor/$u.service"
  SMARTD_FAILED=1 run smartd_setup
  D="$T/etc/$u.service.d/tapkvm-no-disk.conf"
  [ -f "$D" ] || fail "$u: no drop-in"; ok
  called "systemctl daemon-reload" && called "systemctl restart $u.service" || fail "$u: the failed state stays"; ok
  run smartd_setup
  called "systemctl restart" && fail "$u: restarted without need"; ok
done
[ ! -e "$T/etc/smartmontools.service.d" ] || fail "a drop-in for a unit that is not there"; ok
fresh; run smartd_setup
[ -z "$(ls -A "$T/etc")" ] || fail "no smartd here, but something was written"; ok

# The condition itself, as systemd passes it to the shell ($$ is one $).
fresh; echo unit > "$T/vendor/smartd.service"; run smartd_setup
COND=$(sed -n "s/^ExecCondition=\/bin\/sh -c '\(.*\)'\$/\1/p" "$T/etc/smartd.service.d/tapkvm-no-disk.conf" | sed 's/\$\$/$/g')
[ -n "$COND" ] || fail "no ExecCondition"; ok
for c in 0:start 17:skip 16:start 2:start 1:start; do
  printf '#!/bin/sh\nexit %s\n' "${c%%:*}" > "$T/bin/smartd"; chmod +x "$T/bin/smartd"
  if PATH="$T/bin:$PATH" sh -c "$COND"; then got=start; else got=skip; fi
  [ "$got" = "${c#*:}" ] || fail "smartd exit ${c%%:*}: $got, expected ${c#*:}"; ok
done
# --- the summary at the end: the hotspot needs Wi-Fi
run 'WIFI=1; HOTSPOT_NOTE=unchanged; hotspot_summary'
grep -q "TapKVM-Setup-XXXX, password: unchanged" "$T/out" && grep -q "turns on by itself" "$T/out" || fail "Wi-Fi on: the summary names the hotspot"; ok
run 'WIFI=0; HOTSPOT_NOTE=unchanged; hotspot_summary'
grep -q "turns on by itself" "$T/out" && fail "Wi-Fi off: the summary promises a hotspot"; ok
grep -q "off, because Wi-Fi is off" "$T/out" || fail "Wi-Fi off: the summary does not say why there is no hotspot"; ok
grep -q '^\$(hotspot_summary)$' scripts/install/80-services.sh || fail "the installer does not use hotspot_summary"; ok

# --- an update from the admin page renews the unit of the tunnel (the packages did, the installer did not)
fresh; run 'tunnel_unit_refresh'
[ ! -e "$T/etc/tapkvm-tunnel.service" ] || fail "remote access is off, but its unit was made"; ok
echo "# an old copy" > "$T/etc/tapkvm-tunnel.service"; run 'tunnel_unit_refresh'
cmp -s "$T/etc/tapkvm-tunnel.service" deploy/tapkvm-tunnel.service || fail "the old unit of the tunnel stays after an update"; ok
[ -z "$(find "$T/etc" -name '*.tapkvm-bak*')" ] || fail "a copy of the old, weaker unit stays"; ok
awk '/^tunnel_unit_refresh$/ { t=NR } /^systemctl daemon-reload$/ { r=NR } END { exit !(t && r > t) }' scripts/install/60-files.sh ||
  fail "the installer does not renew the unit before systemd reads it"; ok

# --- the rule for /dev/hidg* names a group that a new system does not have yet
awk '/useradd --system/ { u=NR } /udevadm control --reload/ { r=NR } END { exit !(u && r > u) }' scripts/install/60-files.sh ||
  fail "udev does not read its rules again after the group is made"; ok
echo "install-services test: $n checks passed"
