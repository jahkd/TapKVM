#!/usr/bin/env bash
# Does the code compile for macOS? `cargo check` of the server, the viewer
# and the release tool for aarch64-apple-darwin, in the cross-build image
# (docker/cross.Dockerfile: zig compiles the C and C++ parts). Nothing is
# linked: that needs Apple's SDK, which only a Mac may use, so the macOS
# builds themselves stay with scripts/build-macos.sh. 1.0.15: the server
# didn't compile for macOS (an openpty argument Apple declares `*mut`) and
# nothing on Linux noticed. Warnings fail it, as on Linux (our crates only:
# cargo caps the lints of dependencies). Needs Docker; builds the image if it
# is missing.
set -euo pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
img=$(sed -n 's/^IMAGE=//p' scripts/build-all.sh)
docker image inspect "$img" >/dev/null 2>&1 || docker build -q -f docker/cross.Dockerfile -t "$img" . >/dev/null
mkdir -p "$TAPKVM_CACHE/target-macos-check" "$TAPKVM_CACHE/cargo-docker"
docker run --rm -v "$PWD":/work:ro -w /work -v "$TAPKVM_CACHE":/cache -e CARGO_HOME=/cache/cargo-docker \
  -e CARGO_TARGET_DIR=/cache/target-macos-check -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" \
  -e CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS="-D warnings" \
  --user "$(id -u):$(id -g)" -e HOME=/tmp "$img" \
  cargo check --locked --target aarch64-apple-darwin -p tapkvm-server -p tapkvm-client -p xtask
echo "macOS: the server, the viewer and the release tool compile (aarch64-apple-darwin)"
