#!/usr/bin/env bash
# The admin page in a real browser (D225): Chrome opens the page that is built into the
# server, with its content policy. Each page at three screen sizes, the addresses, the
# live preview, the terminal and the Wi-Fi setup page (portal/e2e).
#   scripts/test-portal.sh              # about half a minute, after the build
#   scripts/test-portal.sh setup        # only the files with this word in the name
# No capture hardware and no root: a throwaway server with a test picture. Needs Google
# Chrome, Node.js (docs/BUILD.md) and GStreamer's tools.
set -euo pipefail
case "${1:-}" in -h|--help) sed -n '2,8p' "$0"; exit 0 ;; esac
cd "$(dirname "$0")/.."
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
command -v google-chrome >/dev/null || { echo "Google Chrome is not installed (docs/BUILD.md)" >&2; exit 1; }
scripts/build-portal.sh --setup
command -v node >/dev/null || PATH="$PATH:/home/linuxbrew/.linuxbrew/bin:/opt/homebrew/bin"
cargo build -q --locked -p tapkvm-server --bin tapkvm-server
W=$(mktemp -d "${TMPDIR:-/tmp}/tkp.XXXXXX")   # short: Unix socket paths must be < 108 bytes
PID=
trap '[ -z "$PID" ] || kill "$PID" 2>/dev/null || true; wait 2>/dev/null; rm -rf -- "${W:?}"' EXIT
export TAPKVM_CONFIG="$W/config.toml" TAPKVM_DATA_DIR="$W/data" TAPKVM_RUNTIME_DIR="$W/run"
export TAPKVM_BIN="$CARGO_TARGET_DIR/debug/tapkvm-server"
mkdir -p "$TAPKVM_RUNTIME_DIR"
PORT=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
export TAPKVM_URL="https://127.0.0.1:$PORT"
"$TAPKVM_BIN" init --credentials-file "$W/admin.txt" >/dev/null
"$TAPKVM_BIN" serve --backend test --https-port "$PORT" --http-port 0 --no-netd > "$W/server.log" 2>&1 & PID=$!
for _ in $(seq 100); do curl -ksf -o /dev/null "$TAPKVM_URL/api/info" && break; sleep 0.1; done
cd portal
npx playwright test "$@" || { tail -20 "$W/server.log" >&2; exit 1; }
