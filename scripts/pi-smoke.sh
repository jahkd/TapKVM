#!/usr/bin/env bash
# Health and viewer test of a device, run from the PC.
# Kept under its old name; the script is scripts/device/smoke.sh (same options).
exec "$(dirname "${BASH_SOURCE[0]}")/device/smoke.sh" "$@"
