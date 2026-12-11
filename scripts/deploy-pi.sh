#!/usr/bin/env bash
# Build, copy and install on a device, run from the PC.
# Kept under its old name; the script is scripts/device/deploy.sh (same options).
exec "$(dirname "${BASH_SOURCE[0]}")/device/deploy.sh" "$@"
