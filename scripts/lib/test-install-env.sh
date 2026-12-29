#!/usr/bin/env bash
# Test of scripts/lib/install-env.sh (D134): choices survive later runs, the
# command line wins, nothing from the file is executed. No root needed.
set -euo pipefail
cd "$(dirname "$0")/../.."
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
export INSTALL_ENV="$T/etc/install.env"

run() { # run 'assignments' -> prints the four values after loading
  bash -c "set -euo pipefail; source scripts/lib/install-env.sh; USB_GADGET=1 PI5_PORT=cam1 NETWORK_SWITCH=''; unset TAPKVM_ZSH; $1; install_env_load; echo \"\$USB_GADGET \$PI5_PORT \${TAPKVM_ZSH:-1} \${NETWORK_SWITCH:-none}\""
}

# Nothing saved: the defaults.
[ "$(run true)" = "1 cam1 1 none" ] || fail "defaults: $(run true)"; ok
# A first run with options saves them; a plain later run gets them back.
bash -c "source scripts/lib/install-env.sh; USB_GADGET=0 PI5_PORT=cam0 TAPKVM_ZSH=0 NETWORK_SWITCH=no install_env_save"
[ "$(stat -c %a "$INSTALL_ENV")" = 644 ] || fail "mode"; ok
[ "$(run true)" = "0 cam0 0 no" ] || fail "remembered: $(run true)"; ok
# The command line wins.
[ "$(run 'USB_GADGET=1; SET_USB_GADGET=1')" = "1 cam0 0 no" ] || fail "command line wins"; ok
[ "$(run 'PI5_PORT=cam1; SET_PI5_PORT=1')" = "0 cam1 0 no" ] || fail "command line wins (port)"; ok
# D195: the serial port for an adapter is remembered too, and an update keeps it.
adapter() { bash -c "source scripts/lib/install-env.sh; SERIAL_ADAPTER=0; $1; install_env_load; echo \$SERIAL_ADAPTER"; }
[ "$(adapter true)" = 0 ] || fail "adapter: off unless asked"; ok
bash -c "source scripts/lib/install-env.sh; USB_GADGET=0 PI5_PORT=cam0 TAPKVM_ZSH=0 NETWORK_SWITCH=no SERIAL_ADAPTER=1 install_env_save"
[ "$(adapter true)" = 1 ] || fail "adapter: remembered"; ok
[ "$(adapter 'SERIAL_ADAPTER=0; SET_SERIAL_ADAPTER=1')" = 0 ] || fail "adapter: the command line wins"; ok
# Wi-Fi off is remembered in the same way.
wifi() { bash -c "source scripts/lib/install-env.sh; WIFI=1; $1; install_env_load; echo \$WIFI"; }
[ "$(wifi true)" = 1 ] || fail "Wi-Fi: on unless asked"; ok
bash -c "source scripts/lib/install-env.sh; WIFI=0 install_env_save"
[ "$(wifi true)" = 0 ] || fail "Wi-Fi: the choice is remembered"; ok
bash -c "source scripts/lib/install-env.sh; WIFI=hotspot install_env_save"
[ "$(wifi true)" = hotspot ] || fail "Wi-Fi only for the hotspot: the choice is remembered"; ok
[ "$(wifi 'WIFI=1; SET_WIFI=1')" = 1 ] || fail "Wi-Fi: the command line wins"; ok
# Junk and code in the file are ignored, never run.
# shellcheck disable=SC2016 # the injection attempt must stay literal
printf 'USB_GADGET=$(touch %s/pwned)\nPI5_PORT=cam9\nNETWORK_SWITCH=maybe\nZSH=1; rm -rf /\n' "$T" > "$INSTALL_ENV"
[ "$(run true)" = "1 cam1 1 none" ] || fail "junk accepted: $(run true)"; ok
[ ! -e "$T/pwned" ] || fail "the file was executed"; ok
# D134: SD-card protections only on flash (scripts/install/lib.sh root_medium_of).
mkdir -p "$T/sys/block/sda" "$T/sys/block/sdb"; echo 0 > "$T/sys/block/sda/removable"; echo 1 > "$T/sys/block/sdb/removable"
for c in mmcblk0:flash mmcblk1p2:flash nvme0n1:disk nvme0n1p3:disk sda:disk sda3:disk sdb1:flash unknown0:flash; do
  got=$(REPO=. bash -c "source scripts/install/lib.sh 2>/dev/null; root_medium_of ${c%%:*} $T/sys")
  [ "$got" = "${c#*:}" ] || fail "root_medium_of ${c%%:*}: $got, expected ${c#*:}"; ok
done
echo "install-env test: $n checks passed"
