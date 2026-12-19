#!/usr/bin/env bash
# The Linux client on older systems (D153): its build linked for glibc 2.17,
# tapkvm-client-compat, must install and run on systems older than the
# supported list, where the main build is refused. Every line of
# scripts/lib/client-floor-images.txt, in a clean container: the main .deb or
# .rpm refused, the compat one installed with the system's package manager,
# --version under both names, the full-screen launcher, removal
# (packaging/client/test-old-system.sh). ARM lines run under qemu
# (scripts/lib/qemu.sh checks it first; scripts/bootstrap.sh installs it).
#
#   scripts/test-client-floor.sh [--pkgs DIR|build] [image[@platform]…]
#     --pkgs DIR    the packages (default: dist/prod/packages)
#     --pkgs build  build this commit's clients and packages first
#                   (scripts/build-all.sh linux-x86_64 pi-3 pi-zero; package.sh
#                   deb amd64 arm64 armhf, rpm amd64 arm64), into a temporary folder
#     image         only these lines (e.g. rockylinux:8, or debian:10@linux/arm64)
set -euo pipefail
cd "$(dirname "$0")/.."
# shellcheck source=scripts/lib/qemu.sh
source scripts/lib/qemu.sh
PKGS=dist/prod/packages; ONLY=()
while [ $# -gt 0 ]; do
  case "$1" in
    --pkgs) PKGS=$2; shift 2 ;;
    -h|--help) sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) ONLY+=("$1"); shift ;;
  esac
done
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
LINES=()
while read -r img plat kind _; do
  case "$img" in ''|'#'*) continue ;; esac
  if [ ${#ONLY[@]} -gt 0 ]; then
    hit=0; for o in "${ONLY[@]}"; do { [ "$o" = "$img" ] || [ "$o" = "$img@$plat" ]; } && hit=1; done
    [ "$hit" = 1 ] || continue
  fi
  LINES+=("$img $plat $kind")
done < scripts/lib/client-floor-images.txt
[ ${#LINES[@]} -gt 0 ] || { echo "error: no line of scripts/lib/client-floor-images.txt matches ${ONLY[*]}" >&2; exit 2; }
plats=(); for l in "${LINES[@]}"; do read -r _ p _ <<<"$l"; plats+=("$p"); done
qemu_check "${plats[@]}" || exit 1
if [ "$PKGS" = build ]; then
  echo "==> this commit's clients and packages"
  scripts/build-all.sh linux-x86_64 pi-3 pi-zero
  PKGS=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-floor-pkgs.XXXXXX")
  scripts/package.sh deb amd64 arm64 armhf --out "$PKGS"
  scripts/package.sh rpm amd64 arm64 --out "$PKGS"
fi
[ -d "$PKGS" ] || { echo "error: no package folder $PKGS (--pkgs build makes one)" >&2; exit 2; }
PKGS=$(cd "$PKGS" && pwd)
echo "==> version $V; packages: $PKGS; ${#LINES[@]} systems"
bad=()
for l in "${LINES[@]}"; do
  read -r img plat kind <<<"$l"
  case "$kind:$(qemu_name "$plat")" in
    deb:x86_64) a=amd64 ;; deb:aarch64) a=arm64 ;; deb:arm) a=armhf ;;
    rpm:x86_64) a=x86_64 ;; rpm:aarch64) a=aarch64 ;; rpm:arm) a=armv7hl ;;
    *) echo "error: $img $plat: unknown kind $kind" >&2; exit 2 ;;
  esac
  echo "=== $img ($plat, $kind $a)"
  if docker run --rm --platform "$plat" --name "tapkvm-floor-$(echo "$img-$plat" | tr ':/.' '---')-$$" \
       -e TAPKVM_EXPECT_VERSION="$V" -v "$PKGS":/pkgs:ro \
       -v "$PWD/packaging/client/test-old-system.sh":/test-old-system.sh:ro "$img" bash /test-old-system.sh "$kind" "$a"; then :
  else bad+=("$img@$plat"); fi
done
if [ ${#bad[@]} -gt 0 ]; then echo "==> FAILED: ${bad[*]}"; exit 1; fi
echo "==> the client installs and runs on all ${#LINES[@]} older systems"
