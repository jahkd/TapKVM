#!/usr/bin/env bash
# The ARM server and client packages (D156), under qemu: the boxes are ARM
# (Raspberry Pi and other boards), but the distribution tests run x86-64.
# Each in a clean container of its own CPU:
#   deb arm64   Debian 13 (linux/arm64): the server .deb installed, checked
#               and purged (packaging/deb/test-install.sh), the client .deb
#               (packaging/deb/test-client.sh)
#   deb armhf   the same on Debian 13 (linux/arm/v7), and the player of the
#               Pi Zero W (packaging/deb/test-player.sh, D194)
#   rpm aarch64 Fedora 44 (linux/arm64): the server and client .rpm
#               (packaging/rpm/test-install.sh, test-client.sh)
#   raspios     Raspberry Pi OS as the installer sees it: Debian 13 armhf
#               with /etc/rpi-issue; the server .deb installed, and
#               `tapkvm-server os show` must name the raspios profile
# The Pi Zero W's ARMv6 build is the same armhf package (D134); its refusal
# of the client on ARMv6 is checked by the client tests (a stand-in uname).
#
#   scripts/test-arm-packages.sh [--pkgs DIR|build]
#     --pkgs DIR    the packages (default: dist/prod/packages)
#     --pkgs build  build this commit's ARM servers and clients and package them
#                   first (scripts/build-all.sh pi-3 pi-zero; what scripts/check.sh
#                   --distros tests)
# The images are Docker's per-CPU repositories (arm64v8/…, arm32v7/…), never
# the bare names: Docker keeps one CPU type per tag, and pulling debian:13 for
# ARM made the x86-64 tests run Debian under qemu (D156).
# Needs Docker and qemu (scripts/lib/qemu.sh checks it; scripts/bootstrap.sh installs it).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
# shellcheck source=scripts/lib/qemu.sh
source scripts/lib/qemu.sh
PKGS=dist/prod/packages
while [ $# -gt 0 ]; do
  case "$1" in
    --pkgs) PKGS=$2; shift 2 ;;
    -h|--help) sed -n '2,22p' "$0"; exit 0 ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
done
V=$(scripts/lib/version.sh server); CV=$(scripts/lib/version.sh client)
qemu_check linux/arm64 linux/arm/v7 || exit 1
BUILT=""
if [ "$PKGS" = build ]; then
  echo "==> this commit's ARM servers and clients (scripts/build-all.sh pi-3 pi-zero)"
  scripts/build-all.sh pi-3 pi-zero
  BUILT=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-arm-pkgs.XXXXXX")
  scripts/package.sh deb arm64 armhf --out "$BUILT"
  scripts/package.sh rpm arm64 --out "$BUILT"
  PKGS=$BUILT
fi
[ -d "$PKGS" ] || { echo "error: no package folder $PKGS (--pkgs build makes one)" >&2; exit 2; }
PKGS=$(cd "$PKGS" && pwd)
echo "==> server $V, client $CV; packages: $PKGS"
results=(); fail=0
run() { # run NAME PLATFORM IMAGE SCRIPT ARGS…: one test script in a clean container
  local name=$1 plat=$2 img=$3 script=$4 v=$CV; shift 4
  # The two parts have their own versions (D190).
  case "$name" in server*) v=$V ;; esac
  echo "=== $name ($img, $plat)"
  if docker run --rm --platform "$plat" -e TAPKVM_EXPECT_VERSION="$v" -v "$PKGS":/pkgs:ro \
       -v "$ROOT/$script":/t.sh:ro "$img" bash /t.sh "$@"; then
    results+=("ok      $name"); else results+=("FAILED  $name"); fail=1; fi
}
run "server deb arm64" linux/arm64 arm64v8/debian:13 packaging/deb/test-install.sh arm64
run "client deb arm64" linux/arm64 arm64v8/debian:13 packaging/deb/test-client.sh arm64
run "server deb armhf" linux/arm/v7 arm32v7/debian:13 packaging/deb/test-install.sh armhf
run "client deb armhf" linux/arm/v7 arm32v7/debian:13 packaging/deb/test-client.sh armhf
run "player deb armhf" linux/arm/v7 arm32v7/debian:13 packaging/deb/test-player.sh
run "server rpm aarch64" linux/arm64 arm64v8/fedora:44 packaging/rpm/test-install.sh aarch64
run "client rpm aarch64" linux/arm64 arm64v8/fedora:44 packaging/rpm/test-client.sh aarch64
echo "=== raspios stand-in (arm32v7/debian:13 with /etc/rpi-issue)"
if docker run --rm --platform linux/arm/v7 -v "$PKGS":/pkgs:ro arm32v7/debian:13 bash -c '
     set -euo pipefail
     echo "Raspberry Pi reference (stand-in for the installer test)" > /etc/rpi-issue
     apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq /pkgs/tapkvm-server_*_armhf.deb >/tmp/apt.log 2>&1 \
       || { tail -20 /tmp/apt.log; exit 1; }
     id=$(tapkvm-server os show 2>/dev/null | sed -n "s/^id = \"\(.*\)\"/\1/p")
     echo "    tapkvm-server os show: id = $id"
     [ "$id" = raspios ]'; then
  results+=("ok      raspios profile on armhf"); else results+=("FAILED  raspios profile on armhf"); fail=1; fi
[ -z "$BUILT" ] || python3 -c 'import shutil,sys; shutil.rmtree(sys.argv[1], ignore_errors=True)' "$BUILT"
echo "==> ARM packages under qemu:"; printf '    %s\n' "${results[@]}"
exit $fail
