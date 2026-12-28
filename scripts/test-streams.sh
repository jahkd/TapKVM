#!/usr/bin/env bash
# A real server changes a real client between its main and its light stream (D216). The test
# picture has known colours: each picture must show, and with these colours. It uses OpenH264
# and each graphics chip that the client finds.
#   scripts/test-streams.sh              # 1080p at 60, with one hardware encoder of this computer
#   scripts/test-streams.sh 60 x264enc openh264enc
# The main stream needs more than 30 frames a second: each viewer can play 1080p at 30.
# No Docker, no root and no capture hardware. Needs GStreamer's tools and Python 3.
set -euo pipefail
cd "$(dirname "$0")/.."
FPS="${1:-60}"; [ $# -eq 0 ] || shift
[[ "$FPS" =~ ^[1-9][0-9]?$ ]] || { sed -n '2,9p' "$0"; exit 2; }
[ $# -gt 0 ] || set -- nvh264enc vah264enc qsvh264enc
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
# The colours of each picture are examined: a slow build cannot follow 60 a second.
export CARGO_PROFILE_TEST_OPT_LEVEL=2
cargo build -q --locked -p tapkvm-server --bin tapkvm-server
cargo build -q --locked -p tapkvm-client --bin tapkvm-client
CLIENT=$(cargo test -q --locked -p tapkvm-client --bin tapkvm-client --no-run --message-format=json |
  python3 -c 'import json,sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["target"]["name"] == "tapkvm-client" and m["profile"]["test"]:
        print(m["executable"])')
W=$(mktemp -d "${TMPDIR:-/tmp}/tkm.XXXXXX")   # short: Unix socket paths must be < 108 bytes
trap 'rm -rf "$W"' EXIT
export TAPKVM_TEST_GPU_CLIENT="$CARGO_TARGET_DIR/debug/tapkvm-client"
python3 -B tests/e2e/streams.py "$CARGO_TARGET_DIR/debug/tapkvm-server" "$W" "$FPS" "$CLIENT" "$@"
