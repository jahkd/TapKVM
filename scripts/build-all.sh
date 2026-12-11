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
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
# Build folders only grow (Cargo never removes old output): sweep any over the
# limit before building (scripts/clean-stale.sh; check.sh does the same).
scripts/clean-stale.sh || true
IMAGE=tapkvm-cross:1.100.1
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -f docker/cross.Dockerfile -t "$IMAGE" .

# Variants (DECISIONS.md D104): production (default) or development.
#   --variant prod   features: default; dev-only features are refused; -> dist/<target>/
#   --variant dev    adds the dev-only features (one-time sign-in codes);  -> dist/dev/<target>/
# Each output folder holds a VARIANT file, which package.sh and deploy.sh check.
VARIANT=prod
TARGETS=()
while [ $# -gt 0 ]; do
  case "$1" in
    --variant) VARIANT="${2:-}"; shift 2 ;;
    --variant=*) VARIANT="${1#*=}"; shift ;;
    *) TARGETS+=("$1"); shift ;;
  esac
done
DEV_ONLY_FEATURES=login-code   # never in a production build
case "$VARIANT" in
  prod)
    XF="${TAPKVM_SERVER_FEATURES:-}"
    for f in ${XF//,/ }; do
      case ",$DEV_ONLY_FEATURES," in *",$f,"*) echo "error: '$f' is development-only; use --variant dev" >&2; exit 2 ;; esac
    done
    FEATURES="${TAPKVM_SERVER_FEATURES:-}"; DIST=dist ;;
  dev)
    FEATURES="$DEV_ONLY_FEATURES${TAPKVM_SERVER_FEATURES:+,$TAPKVM_SERVER_FEATURES}"; DIST=dist/dev ;;
  # One build folder ($TAPKVM_CACHE/target-cross) for both variants: they share every dependency, and Cargo
  # keeps both builds of tapkvm-server side by side (a second folder doubled the
  # space for nothing). The output folders differ: dist/ and dist/dev/.
  *) echo "error: --variant must be prod or dev" >&2; exit 2 ;;
esac
[ ${#TARGETS[@]} -gt 0 ] || TARGETS=(arm-unknown-linux-musleabihf armv7-unknown-linux-musleabihf aarch64-unknown-linux-musl riscv64gc-unknown-linux-musl x86_64-unknown-linux-musl x86_64-pc-windows-gnu)

# Build output and the containers' crate cache live in the cache folder (D105),
# mounted at /cache; only the finished binaries land in the project's dist/.
TDIR="$TAPKVM_CACHE/target-cross"
mkdir -p "$DIST" "$TDIR" "$TAPKVM_CACHE/cargo-docker"
DOCKER_CACHE=(-v "$TAPKVM_CACHE":/cache -e CARGO_HOME=/cache/cargo-docker)
echo "==> variant: $VARIANT${FEATURES:+ (tapkvm-server features: $FEATURES)}"
[ "$VARIANT" = dev ] && echo "    DEVELOPMENT build: never install it on a production device"
for T in "${TARGETS[@]}"; do
  echo "==> $T"
  CLIENT="cargo zigbuild --release --locked --target $T -p tapkvm-client --no-default-features"
  [[ "$T" == *windows* ]] && CLIENT="true"
  # Runs as your user (so dist/ isn't root-owned).
  docker run --rm -v "$PWD":/work "${DOCKER_CACHE[@]}" \
    -e CARGO_TARGET_DIR=/cache/target-cross --user "$(id -u):$(id -g)" -e HOME=/tmp "$IMAGE" \
    bash -c "cargo zigbuild --release --locked --target $T -p tapkvm-server ${FEATURES:+--features $FEATURES} && $CLIENT"
  mkdir -p "$DIST/$T"
  rm -f "$DIST/$T"/tapkvm-server "$DIST/$T"/tapkvm-client "$DIST/$T"/tapkvm-server.exe
  for b in tapkvm-server tapkvm-client tapkvm-server.exe; do
    [ -f "$TDIR/$T/release/$b" ] && cp "$TDIR/$T/release/$b" "$DIST/$T/"
  done
  printf '%s\nfeatures=%s\n' "$VARIANT" "$FEATURES" > "$DIST/$T/VARIANT"
  (cd "$DIST/$T" && sha256sum tapkvm-* > SHA256SUMS && file tapkvm-* | sed 's/^/    /')
done
echo "==> SBOM (CycloneDX 1.5) -> $DIST/sbom.cdx.json"
SDE="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || date +%s)}"
docker run --rm -v "$PWD":/work "${DOCKER_CACHE[@]}" -e CARGO_TARGET_DIR=/cache/target-cross -e SOURCE_DATE_EPOCH="$SDE" \
  --user "$(id -u):$(id -g)" -e HOME=/tmp "$IMAGE" cargo xtask sbom -o "$DIST/sbom.cdx.json"
echo "done: $DIST/ ($VARIANT)"
