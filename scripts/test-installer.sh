#!/usr/bin/env bash
# Runs the installer's package step in clean containers of each supported
# distribution, to prove every package name resolves (or is skipped on
# purpose) and the essentials end up installed. Needs Docker and an x86-64
# server build (scripts/build-all.sh). Usage: scripts/test-installer.sh [image…]
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$REPO/dist/x86_64-unknown-linux-musl/tapkvm-server"
[ -x "$BIN" ] || { echo "build first: scripts/build-all.sh (needs $BIN)" >&2; exit 1; }
IMAGES=("$@"); [ ${#IMAGES[@]} -gt 0 ] || IMAGES=(debian:trixie ubuntu:24.04 fedora:41 archlinux:latest)
fail=0
for img in "${IMAGES[@]}"; do
  echo "=== $img"
  if docker run --rm -v "$REPO/scripts:/tapkvm/scripts:ro" -v "$BIN:/tapkvm/tapkvm-server:ro" -e TAPKVM_SETUP_STOP_AFTER_PACKAGES=1 "$img" \
      bash -c 'command -v bash >/dev/null; /tapkvm/scripts/setup.sh --yes --binary /tapkvm/tapkvm-server 2>&1 | grep -E "==>|package manager|skipped|packages OK|error"'; then
    echo "--- $img: OK"
  else
    echo "--- $img: FAILED"; fail=1
  fi
done
exit $fail
