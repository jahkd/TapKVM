#!/usr/bin/env bash
# Normal use of a server for some time (D216): viewers join and leave, one changes between
# the main and the light stream, and the video encoder changes. After each round the memory,
# the open files, the threads and the child processes of the server must be as before.
#   scripts/test-soak.sh            # about one minute, after a setup of about one minute
#   scripts/test-soak.sh 3600       # one hour
#   scripts/test-soak.sh --all 600  # with each encoder of this computer, not only two
#   scripts/test-soak.sh --keep 60  # keep the folder with the log
# No Docker, no root and no capture hardware: a test picture. One hardware and one software
# encoder take part, as far as this computer has them. Needs GStreamer's tools and Python 3.
set -euo pipefail
cd "$(dirname "$0")/.."
KEEP=0; ALL=()
while [ $# -gt 0 ]; do
  case "$1" in --keep) KEEP=1 ;; --all) ALL=(all) ;; *) break ;; esac
  shift
done
SECONDS_="${1:-60}"
[[ $# -le 1 && "$SECONDS_" =~ ^[1-9][0-9]{0,6}$ ]] || { sed -n '2,12p' "$0"; exit 2; }
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
cargo build -q --locked -p tapkvm-server --bin tapkvm-server
W=$(mktemp -d "${TMPDIR:-/tmp}/tks.XXXXXX")   # short: Unix socket paths must be < 108 bytes
trap '[ "$KEEP" = 1 ] && echo "log: $W/server.log" || rm -rf "$W"' EXIT
python3 -B tests/e2e/soak.py "$CARGO_TARGET_DIR/debug/tapkvm-server" "$SECONDS_" "$W" "${ALL[@]}"
