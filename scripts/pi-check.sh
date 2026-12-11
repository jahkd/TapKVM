#!/usr/bin/env bash
# Hardware and install check, run on the device.
# Kept under its old name; the script is scripts/device/check.sh (same options).
exec "$(dirname "${BASH_SOURCE[0]}")/device/check.sh" "$@"
