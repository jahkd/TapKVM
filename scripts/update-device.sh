#!/usr/bin/env bash
# Installs the public server release on a device with Debian, Ubuntu or Raspberry Pi OS, over SSH.
# The version is that of the project folder.
#
#   scripts/update-device.sh <user>@<host> [--no-firmware]
#     --no-firmware  do not update the firmware of a Raspberry Pi Pico at the device
#
# What it does:
#   1. It downloads the .deb for the processor of the device. It checks the signature of the
#      list and the checksum, here and again on the device.
#   2. It installs the package with apt. The settings stay.
#   3. It waits until the server runs with the new version.
#   4. If a Pico is connected and has older firmware, it installs the one of the package, over
#      the serial wires. The source sees the keyboard and the mouse go away for a moment.
#
# The device needs an SSH login with a key, and sudo without a password.
set -euo pipefail
# shellcheck source=scripts/lib/release-lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/release-lib.sh"
case "${1:-}" in -h|--help) sed -n '2,/^set -euo/p' "$ROOT/scripts/update-device.sh" | sed '$d'; exit 0 ;; esac
HOST=${1:-}; need_host "$HOST"; shift
FIRMWARE=1
# Seconds between two looks at the device (the tests set it).
POLL_DEVICE="${TAPKVM_DEVICE_POLL:-2}"
while [ $# -gt 0 ]; do case "$1" in --no-firmware) FIRMWARE=0 ;; *) die "unknown option $1 (see --help)" ;; esac; shift; done
need_gh; need_command ssh scp
R=$(repo); V=$(scripts/lib/version.sh server); TAG="server-v$V"
[[ "$V" =~ $SEMVER ]] || die "the version '$V' is not correct"
[ "$(release_exists "$TAG")" = false ] || die "$TAG is not public at $R: a device gets only a public release"
# The login shell of a device can be another one, so each command goes to bash.
# shellcheck disable=SC2029  # the values are for the command line of the device
on_device() { ssh "${SSH_OPTS[@]}" "$HOST" "$1" < /dev/null; }
ARCH=$(on_device 'dpkg --print-architecture') || die "SSH does not connect to $HOST without a password, or the device has no dpkg"
case "$ARCH" in amd64|arm64|armhf|riscv64) ;; *) die "there is no server for '$ARCH'" ;; esac

WORK=$(mktemp -d); trap 'rm -rf "${WORK:?}"' EXIT
F="tapkvm-server_${V}_$ARCH.deb"
say "$F: download and check"
gh release download "$TAG" -R "$R" -p "$F" -p SHA256SUMS -p SHA256SUMS.sig -D "$WORK"
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
cargo xtask verify-sig "$WORK/SHA256SUMS" || die "the signature of the list is wrong"
SUM=$(awk -v f="$F" '$2 == f { print $1 }' "$WORK/SHA256SUMS")
[[ "$SUM" =~ ^[0-9a-f]{64}$ ]] && [ "$(sha256 "$WORK/$F" | cut -d' ' -f1)" = "$SUM" ] || die "the checksum of $F is wrong"

D=$(on_device 'mktemp -d /tmp/tapkvm-update.XXXXXX')
[[ "$D" =~ ^/tmp/tapkvm-update\.[A-Za-z0-9]+$ ]] || die "the device gave no good folder name"
trap 'on_device "rm -rf ${D:?}" || true; rm -rf "${WORK:?}"' EXIT
say "install on $HOST"
scp -q "${SSH_OPTS[@]}" "$WORK/$F" "$HOST:$D/$F"
on_device "chmod 755 $D && echo '$SUM  $D/$F' | sha256sum -c - && sudo -n env DEBIAN_FRONTEND=noninteractive apt-get install -y -q $D/$F"
for ((i = 0; i < 20; i++)); do
  ! on_device "systemctl is-active --quiet tapkvm-server" || break
  sleep "$(( POLL_DEVICE ))"
done
on_device "systemctl is-active --quiet tapkvm-server" || die "the server does not run on $HOST: journalctl -u tapkvm-server"
GOT=$(on_device 'tapkvm-server --version'); [ "${GOT##* }" = "$V" ] || die "$HOST has version ${GOT##* }, not $V"
echo "$HOST has $V, and the server runs"

[ "$FIRMWARE" = 1 ] || exit 0
# The server asks the Pico for its version after the start.
sleep "$(( POLL_DEVICE * 4 ))"
if on_device 'sudo -n tapkvm-server admin kvm status' | grep -qF 'admin kvm firmware --update'; then
  say "firmware of the Pico"
  on_device 'sudo -n tapkvm-server admin kvm firmware --update' || die "the Pico did not get the firmware. It keeps the one it has"
else echo "no Pico needs firmware"; fi
