#!/usr/bin/env bash
# Release builds for all Linux/Pi targets (+ Windows GNU server) in a pinned
# Docker image, output in dist/<target>/ with SHA256SUMS (docs/BUILD.md), plus
# dist/sbom.cdx.json (CycloneDX SBOM of every crate, cargo xtask sbom).
# Packages from these binaries: scripts/package.sh (.deb / .app / zip).
#
#   scripts/build-all.sh                 # everything below
#   scripts/build-all.sh arm-unknown-linux-musleabihf   # just one target
#
# | target                          | devices                                   | binaries                         |
# |---------------------------------|-------------------------------------------|----------------------------------|
# | arm-unknown-linux-musleabihf    | Pi Zero W / Pi 1 (ARMv6)                  | tapkvm-server, tapkvm-client (headless) |
# | armv7-unknown-linux-musleabihf  | Zero 2 W / Pi 2 / 3 / 4 on 32-bit OS      | tapkvm-server, tapkvm-client (headless) |
# | aarch64-unknown-linux-musl      | Zero 2 W / Pi 3 / 4 / 5 on 64-bit OS,     | tapkvm-server, tapkvm-client (headless) |
# |                                 | Rockchip (Radxa, Orange Pi), other ARM64  |                                  |
# | riscv64gc-unknown-linux-musl    | RISC-V boards (VisionFive 2, Milk-V, …)   | tapkvm-server, tapkvm-client (headless) |
# | x86_64-unknown-linux-musl       | Linux PCs / servers                       | tapkvm-server, tapkvm-client (headless) |
# | x86_64-pc-windows-gnu           | Windows x64                               | tapkvm-server.exe                   |
#
# The desktop GUI client links platform libraries (X11/Wayland/ALSA, Cocoa,
# Win32), so it is built natively on each OS — locally with
# `cargo build --release -p tapkvm-client`, or by .github/workflows/release.yml
# (Linux x64/arm64, macOS Apple Silicon + Intel universal, Windows x64/arm64).
set -euo pipefail
cd "$(dirname "$0")/.."
IMAGE=tapkvm-cross:1.100.1
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -f docker/cross.Dockerfile -t "$IMAGE" .

TARGETS=("$@")
[ ${#TARGETS[@]} -gt 0 ] || TARGETS=(arm-unknown-linux-musleabihf armv7-unknown-linux-musleabihf aarch64-unknown-linux-musl riscv64gc-unknown-linux-musl x86_64-unknown-linux-musl x86_64-pc-windows-gnu)

mkdir -p dist
# TAPKVM_SERVER_FEATURES=login-code: development build with break-glass sign-in codes.
[ -n "${TAPKVM_SERVER_FEATURES:-}" ] && echo "==> tapkvm-server features: $TAPKVM_SERVER_FEATURES (NOT for production)"
for T in "${TARGETS[@]}"; do
  echo "==> $T"
  CLIENT="cargo zigbuild --release --locked --target $T -p tapkvm-client --no-default-features"
  [[ "$T" == *windows* ]] && CLIENT="true"
  # Runs as your user (so dist/ isn't root-owned); the crate cache lives in .cache/ (git-ignored).
  mkdir -p .cache/cargo
  docker run --rm -v "$PWD":/work -e CARGO_HOME=/work/.cache/cargo \
    -e CARGO_TARGET_DIR=/work/target-cross --user "$(id -u):$(id -g)" -e HOME=/tmp "$IMAGE" \
    bash -c "cargo zigbuild --release --locked --target $T -p tapkvm-server ${TAPKVM_SERVER_FEATURES:+--features $TAPKVM_SERVER_FEATURES} && $CLIENT"
  mkdir -p "dist/$T"
  for b in tapkvm-server tapkvm-client tapkvm-server.exe; do
    [ -f "target-cross/$T/release/$b" ] && cp "target-cross/$T/release/$b" "dist/$T/"
  done
  (cd "dist/$T" && sha256sum * > SHA256SUMS && file * | grep -v SHA256SUMS | sed 's/^/    /')
done
echo "==> SBOM (CycloneDX 1.5) -> dist/sbom.cdx.json"
SDE="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || date +%s)}"
docker run --rm -v "$PWD":/work -e CARGO_HOME=/work/.cache/cargo -e SOURCE_DATE_EPOCH="$SDE" \
  --user "$(id -u):$(id -g)" -e HOME=/tmp "$IMAGE" cargo xtask sbom -o dist/sbom.cdx.json
echo "done: dist/"
