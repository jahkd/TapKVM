#!/usr/bin/env bash
# Test the H.264 encoders GStreamer has here.
# Kept under its old name; the script is scripts/device/encoder-test.sh (same options).
exec "$(dirname "${BASH_SOURCE[0]}")/device/encoder-test.sh" "$@"
