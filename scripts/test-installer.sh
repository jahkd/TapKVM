#!/usr/bin/env bash
# Runs the installer's first two steps (checks + packages) in clean containers
# of each supported distribution, to prove that the OS profile is detected,
# every package name in distros/<os>/packages resolves (or is skipped on
# purpose) and the essentials end up installed. Then checks that an operating
# system marked "not supported" is refused with its reason instead of being
# half-installed. Needs Docker and an x86-64 server build (scripts/build-all.sh).
# Usage: scripts/test-installer.sh [image…]
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$REPO/dist/x86_64-unknown-linux-musl/tapkvm-server"
[ -x "$BIN" ] || { echo "build first: scripts/build-all.sh (needs $BIN)" >&2; exit 1; }
MOUNTS=(-v "$REPO/scripts:/tapkvm/scripts:ro" -v "$REPO/distros:/tapkvm/distros:ro" -v "$BIN:/tapkvm/tapkvm-server:ro")
IMAGES=("$@"); [ ${#IMAGES[@]} -gt 0 ] || IMAGES=(debian:13 ubuntu:26.04 ubuntu:24.04 fedora:41 archlinux:latest)
fail=0
for img in "${IMAGES[@]}"; do
  echo "=== $img"
  if docker run --rm "${MOUNTS[@]}" -e TAPKVM_SETUP_STOP_AFTER_PACKAGES=1 "$img" \
      bash -c 'set -o pipefail; /tapkvm/scripts/setup.sh --yes --binary /tapkvm/tapkvm-server 2>&1 | grep -E "==>|board:|OS profile|clock:|installer tools|installing tools|CA cert|package sources|package manager|skipped|packages OK|error|warning"'; then
    echo "--- $img: OK"
  else
    echo "--- $img: FAILED"; fail=1
  fi
done
# Refusal: must stop in step 1, say why, and install nothing.
if [ $# -eq 0 ]; then
  img=opensuse/leap:15.6
  echo "=== $img (must be refused)"
  out=$(docker run --rm "${MOUNTS[@]}" "$img" bash -c '/tapkvm/scripts/setup.sh --yes --binary /tapkvm/tapkvm-server 2>&1; echo "exit=$?"') || true
  echo "$out" | grep -E "OS profile|error|exit=" || true
  if echo "$out" | grep -q "is not supported yet" && echo "$out" | grep -q "exit=1" && ! echo "$out" | grep -q "2/8"; then
    echo "--- $img: refused as expected"
  else
    echo "--- $img: NOT refused cleanly"; fail=1
  fi
fi
exit $fail
