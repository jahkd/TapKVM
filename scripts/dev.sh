#!/usr/bin/env bash
# Run any command inside the pinned TapKVM dev container (docs/BUILD.md).
#   scripts/dev.sh cargo build --workspace
#   scripts/dev.sh cargo test --workspace
#   scripts/dev.sh bash
# The crate cache and build output stay in the cache folder (scripts/paths.sh),
# mounted at /cache, so repeated runs are fast and the project stays clean.
# Uses the host network so test servers are reachable from the host.
set -euo pipefail
cd "$(dirname "$0")/.."
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
IMAGE=tapkvm-dev:1.100.1
if ! docker image inspect "$IMAGE" >/dev/null 2>&1; then
  docker build -f docker/dev.Dockerfile -t "$IMAGE" .
fi
TTY=()
[ -t 0 ] && TTY=(-it)
mkdir -p "$TAPKVM_CACHE/cargo-docker"
exec docker run --rm "${TTY[@]}" --network host \
  -v "$PWD":/work -v "$TAPKVM_CACHE":/cache \
  -e CARGO_HOME=/cache/cargo-docker \
  -e CARGO_TERM_COLOR=always \
  -e HOME=/tmp \
  --user "$(id -u):$(id -g)" \
  "$IMAGE" "$@"
