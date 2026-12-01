#!/usr/bin/env bash
# Run a local TapKVM server for development — no hardware, no root, no netd.
#   scripts/dev-server.sh                       # test pattern + tone, https://localhost:8443
#   scripts/dev-server.sh --simulate-input-drop 60:5 --simulate-audio-toggle 30
#   TAPKVM_DEV_RESET=1 scripts/dev-server.sh       # start from an empty database
# Extra arguments go to `tapkvm-server serve` (see `tapkvm-server serve --help`).
#
# State lives in .dev/ (git-ignored):
#   .dev/data/                 database, TLS cert
#   .dev/admin-credentials.txt admin login (created on first run)
#   .dev/server.log            server output (also on screen)
# Also listens on http://127.0.0.1:8081 (loopback-only plain HTTP) for browsers
# and tools that refuse the self-signed certificate.
# Admin CLI against this server (from another shell):
#   TAPKVM_DATA_DIR=.dev/data TAPKVM_RUNTIME_DIR=/tmp/tapkvm-dev-$USER target/debug/tapkvm-server admin status
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
[ "${TAPKVM_DEV_RESET:-0}" = 1 ] && rm -rf .dev
mkdir -p .dev
export TAPKVM_CONFIG="$ROOT/.dev/config.toml"           # may not exist: defaults apply
export TAPKVM_DATA_DIR="$ROOT/.dev/data"
export TAPKVM_RUNTIME_DIR="/tmp/tapkvm-dev-${USER:-dev}"   # short: Unix socket paths must be < 108 bytes
mkdir -p "$TAPKVM_RUNTIME_DIR"
cargo build -q -p tapkvm-server
BIN=target/debug/tapkvm-server
if [ ! -f .dev/data/tapkvm.db ]; then
  "$BIN" init --credentials-file .dev/admin-credentials.txt
  echo "admin credentials: .dev/admin-credentials.txt"
fi
"$BIN" serve --backend test --https-port "${TAPKVM_HTTPS_PORT:-8443}" --http-port "${TAPKVM_HTTP_PORT:-0}" \
  --no-netd --dev-http-port "${TAPKVM_DEV_HTTP_PORT:-8081}" "$@" 2>&1 | tee .dev/server.log
