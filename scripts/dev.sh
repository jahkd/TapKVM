#!/usr/bin/env bash
# Run any command inside the pinned TapKVM dev container (docs/BUILD.md).
#   scripts/dev.sh cargo build --workspace
#   scripts/dev.sh cargo test --workspace
#   scripts/dev.sh bash
# The crate cache is kept in .cache/cargo (git-ignored) so repeated runs are fast.
# Uses the host network so test servers are reachable from the host.
set -euo pipefail
cd "$(dirname "$0")/.."
IMAGE=tapkvm-dev:1.100.1
if ! docker image inspect "$IMAGE" >/dev/null 2>&1; then
  docker build -f docker/dev.Dockerfile -t "$IMAGE" .
fi
TTY=()
[ -t 0 ] && TTY=(-it)
mkdir -p .cache/cargo
exec docker run --rm "${TTY[@]}" --network host \
  -v "$PWD":/work \
  -e CARGO_HOME=/work/.cache/cargo \
  -e CARGO_TERM_COLOR=always \
  -e HOME=/tmp \
  --user "$(id -u):$(id -g)" \
  "$IMAGE" "$@"
