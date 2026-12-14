#!/usr/bin/env bash
# Release builds for all Linux/Pi targets (+ Windows GNU server) in a pinned
# Docker image, output in dist/<variant>/bin/<platform>/ with SHA256SUMS
# (docs/BUILD.md; the layout: scripts/lib/dist.sh), plus
# dist/<variant>/sbom.cdx.json (CycloneDX SBOM of every crate, cargo xtask sbom).
# Packages from these binaries: scripts/package.sh (.deb / .app / zip).
#
#   scripts/build-all.sh                 # everything below
#   scripts/build-all.sh arm-unknown-linux-musleabihf   # just one target
#
# | target (bin/ folder)                           | devices                                   | binaries                         |
# |------------------------------------------------|-------------------------------------------|----------------------------------|
# | arm-unknown-linux-musleabihf (linux-armv6)     | Pi Zero W / Pi 1 (ARMv6)                  | tapkvm-server, tapkvm-client (headless) |
# | armv7-unknown-linux-musleabihf (linux-armv7)   | Zero 2 W / Pi 2 / 3 / 4 on 32-bit OS      | tapkvm-server, tapkvm-client (headless) |
# | aarch64-unknown-linux-musl (linux-aarch64)     | Zero 2 W / Pi 3 / 4 / 5 on 64-bit OS,     | tapkvm-server, tapkvm-client (headless) |
# |                                                | Rockchip (Radxa, Orange Pi), other ARM64  |                                  |
# | riscv64gc-unknown-linux-musl (linux-riscv64)   | RISC-V boards (VisionFive 2, Milk-V, …)   | tapkvm-server, tapkvm-client (headless) |
# | x86_64-unknown-linux-musl (linux-x86_64)       | Linux PCs / servers                       | tapkvm-server, tapkvm-client (headless) |
# | x86_64-pc-windows-gnu (windows-x64)            | Windows x64                               | tapkvm-server.exe, tapkvm-client.exe (GUI viewer) |
# | aarch64-pc-windows-gnullvm (windows-arm64)     | Windows on ARM (Snapdragon PCs, …)        | tapkvm-server.exe, tapkvm-client.exe (GUI viewer) |
#
# GUI viewers (the desktop window, docs/CLIENT.md): the musl clients above are
# headless (a GUI needs the system's C library and graphics/sound libraries).
# This script also builds:
#   * tapkvm-viewer in bin/linux-x86_64/, bin/linux-aarch64/ and
#     bin/linux-armv7/: the Linux desktop viewer for
#     PCs and for 64-bit and 32-bit ARM (Raspberry Pi 2 to 5 with a desktop, ARM
#     laptops), cross-built in the container against glibc 2.36 (Debian 12,
#     Raspberry Pi OS bookworm, Ubuntu 22.04 and newer);
#   * tapkvm-client.exe in the two Windows folders: the Windows viewers,
#     cross-built in the container.
# Platform names work in place of target names: `scripts/build-all.sh pi-3`
# builds everything for a Raspberry Pi 3B and up (docs/PLATFORMS.md).
# macOS (viewer, command-line client, optionally the server) can only be built
# on a Mac: scripts/build-macos.sh there; this script runs it at the end when
# it is itself run on a Mac. `--no-gui` skips the viewers.
set -euo pipefail
cd "$(dirname "$0")/.."
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
# Build folders only grow (Cargo never removes old output): sweep any over the
# limit before building (scripts/clean-stale.sh; check.sh does the same).
scripts/clean-stale.sh || true
IMAGE=tapkvm-cross:1.100.1-3
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -f docker/cross.Dockerfile -t "$IMAGE" .

# Variants (DECISIONS.md D104): production (default) or development.
#   --variant prod   features: default; dev-only features are refused; -> dist/prod/
#   --variant dev    adds the dev-only features (one-time sign-in codes);  -> dist/dev/
# A whole build clears dist/<variant>/bin/ first; a build of some targets clears
# their folders. Every folder must end up with its binaries (D142).
# Each output folder holds a VARIANT file, which package.sh and deploy.sh check.
VARIANT=prod
TARGETS=()
GUI=1
while [ $# -gt 0 ]; do
  case "$1" in
    --no-gui) GUI=0; shift ;;
    --image-only) exit 0 ;;   # just the build image above (CI's distribution tests use it)
    --variant) VARIANT="${2:-}"; shift 2 ;;
    --variant=*) VARIANT="${1#*=}"; shift ;;
    *) TARGETS+=("$1"); shift ;;
  esac
done
DEV_ONLY_FEATURES=login-code,dev-tools   # never in a production build
case "$VARIANT" in
  prod)
    XF="${TAPKVM_SERVER_FEATURES:-}"
    for f in ${XF//,/ }; do
      case ",$DEV_ONLY_FEATURES," in *",$f,"*) echo "error: '$f' is development-only; use --variant dev" >&2; exit 2 ;; esac
    done
    FEATURES="${TAPKVM_SERVER_FEATURES:-}" ;;
  dev)
    FEATURES="$DEV_ONLY_FEATURES${TAPKVM_SERVER_FEATURES:+,$TAPKVM_SERVER_FEATURES}" ;;
  # One build folder ($TAPKVM_CACHE/target-cross) for both variants: they share every dependency, and Cargo
  # keeps both builds of tapkvm-server side by side (a second folder doubled the
  # space for nothing). The output folders differ: dist/prod/ and dist/dev/.
  *) echo "error: --variant must be prod or dev" >&2; exit 2 ;;
esac
# Platform names (docs/PLATFORMS.md) in place of target names:
#   pi-zero   Raspberry Pi Zero W and Pi 1 (ARMv6)
#   pi-3      Raspberry Pi 3B and up: 3B, 3B+, 4, 5, Zero 2 W, on a 64-bit or a
#             32-bit Raspberry Pi OS; server, command-line client and the
#             desktop viewer for both
ARM_GUI=0
EXPANDED=()
# ${A[@]+"${A[@]}"}: an empty list, also for the bash 3.2 that macOS ships (it calls a plain "${A[@]}" unset).
for t in ${TARGETS[@]+"${TARGETS[@]}"}; do
  case "$t" in
    pi-zero|pi-zero-w|pi-1) EXPANDED+=(arm-unknown-linux-musleabihf) ;;
    pi-3|pi-3b|pi-3b-and-up|pi-4|pi-5|pi-zero-2-w) EXPANDED+=(aarch64-unknown-linux-musl armv7-unknown-linux-musleabihf); ARM_GUI=1 ;;
    *) EXPANDED+=("$t") ;;
  esac
done
TARGETS=(${EXPANDED[@]+"${EXPANDED[@]}"})
TARGETS_ASKED=(${TARGETS[@]+"${TARGETS[@]}"})
# sha256sum on Linux, shasum on macOS.
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }
[ ${#TARGETS[@]} -gt 0 ] || TARGETS=(arm-unknown-linux-musleabihf armv7-unknown-linux-musleabihf aarch64-unknown-linux-musl riscv64gc-unknown-linux-musl x86_64-unknown-linux-musl x86_64-pc-windows-gnu aarch64-pc-windows-gnullvm)

# Build output and the containers' crate cache live in the cache folder (D105),
# mounted at /cache; only the finished binaries land in the project's dist/.
# shellcheck source=scripts/lib/dist.sh
source scripts/lib/dist.sh
DIST=$(dist_variant_dir "$VARIANT")
# This build's own output folder is cleared first: nothing from an earlier build stays.
if [ ${#TARGETS_ASKED[@]} -eq 0 ]; then
  rm -rf "${DIST:?}/bin"
else
  for T in "${TARGETS[@]}"; do rm -rf "$(dist_bin "$VARIANT" "$T")"; done
fi
TDIR="$TAPKVM_CACHE/target-cross"
mkdir -p "$DIST" "$TDIR" "$TAPKVM_CACHE/cargo-docker"
DOCKER_CACHE=(-v "$TAPKVM_CACHE":/cache -e CARGO_HOME=/cache/cargo-docker)
# D138: the built-in update repository, when given in the environment (CI).
[ -z "${TAPKVM_REPO+x}" ] || DOCKER_CACHE+=(-e TAPKVM_REPO)
# The version these binaries are built from, written next to them (VARIANT)
# so a release never packages a binary left over from an earlier version.
WS_VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
BUILD_START=$(date +%s)
BUILT_DIRS=()
echo "==> variant: $VARIANT${FEATURES:+ (tapkvm-server features: $FEATURES)}"
[ "$VARIANT" = dev ] && echo "    DEVELOPMENT build: never install it on a production device"
for T in "${TARGETS[@]}"; do
  echo "==> $T"
  CLIENT="cargo zigbuild --release --locked --target $T -p tapkvm-client --no-default-features"
  # Windows: the client there is the GUI viewer (no headless build for Windows).
  if [[ "$T" == *windows* ]]; then
    CLIENT="true"
    [ "$GUI" = 1 ] && CLIENT="cargo zigbuild --release --locked --target $T -p tapkvm-client"
  fi
  # Runs as your user (so dist/ isn't root-owned).
  # Windows on ARM: Rust's unwinder is not linked by itself there unless some
  # C++ is (the viewer has some, the server none).
  docker run --rm -v "$PWD":/work "${DOCKER_CACHE[@]}" \
    -e CARGO_TARGET_AARCH64_PC_WINDOWS_GNULLVM_RUSTFLAGS="-C link-arg=-lunwind" \
    -e CARGO_TARGET_DIR=/cache/target-cross --user "$(id -u):$(id -g)" -e HOME=/tmp "$IMAGE" \
    bash -c "cargo zigbuild --release --locked --target $T -p tapkvm-server ${FEATURES:+--features $FEATURES} && $CLIENT"
  B=$(dist_bin "$VARIANT" "$T")
  mkdir -p "$B"
  # Every binary this target makes must be there: a missing one fails the
  # build (it used to leave a folder with checksums and no binaries).
  case "$T" in
    *windows*) NEED="tapkvm-server.exe"; [ "$GUI" = 1 ] && NEED="$NEED tapkvm-client.exe" ;;
    *) NEED="tapkvm-server tapkvm-client" ;;
  esac
  for b in $NEED; do
    [ -f "$TDIR/$T/release/$b" ] || { echo "error: the build of $T made no $b" >&2; exit 1; }
    cp "$TDIR/$T/release/$b" "$B/"
  done
  # The Windows viewer is a window program: built as a console program, a
  # console window opens beside it every time (it did, up to 1.0.7).
  if [ -f "$B/tapkvm-client.exe" ] && ! file "$B/tapkvm-client.exe" | grep -q "(GUI)"; then
    echo "error: $B/tapkvm-client.exe is a console program, not a window program" >&2; exit 1
  fi
  printf '%s\nfeatures=%s\nversion=%s\n' "$VARIANT" "$FEATURES" "$WS_VERSION" > "$B/VARIANT"
  touch "$B"; BUILT_DIRS+=("$B")
  (cd "$B" && sha256 tapkvm-* > SHA256SUMS && file tapkvm-* | sed 's/^/    /')
done
# The Linux desktop viewers, cross-built in the container against glibc 2.36
# (D126 for ARM; D131 for x64, which used to be built on this PC and then only
# ran on distributions as new as this PC's). They link only the C library and
# the sound library; windows and graphics are loaded when they start. The
# viewer has no development-only features, so both variants get the same build.
if [ "$GUI" = 1 ] && { [ "${#TARGETS_ASKED[@]}" -eq 0 ] || [ "$ARM_GUI" = 1 ]; }; then
  for GT in x86_64-unknown-linux-gnu:x86_64-linux-gnu aarch64-unknown-linux-gnu:aarch64-linux-gnu armv7-unknown-linux-gnueabihf:arm-linux-gnueabihf; do
    T="${GT%%:*}"; LIBDIR="/usr/lib/${GT##*:}"
    echo "==> $T-gui (Linux desktop viewer, glibc 2.36+)"
    ENVNAME="CARGO_TARGET_$(echo "$T" | tr 'a-z-' 'A-Z_')_RUSTFLAGS"
    docker run --rm -v "$PWD":/work "${DOCKER_CACHE[@]}" \
      -e CARGO_TARGET_DIR=/cache/target-cross --user "$(id -u):$(id -g)" -e HOME=/tmp \
      -e PKG_CONFIG_ALLOW_CROSS=1 -e PKG_CONFIG_PATH="$LIBDIR/pkgconfig" -e "$ENVNAME=-L native=$LIBDIR" "$IMAGE" \
      cargo zigbuild --release --locked --target "$T.2.36" -p tapkvm-client
    # Next to the server and the headless client of the same platform, as tapkvm-viewer.
    G=$(dist_bin "$VARIANT" "$T")
    mkdir -p "$G"
    [ -f "$TDIR/$T/release/tapkvm-client" ] || { echo "error: the viewer build for $T made no tapkvm-client" >&2; exit 1; }
    cp "$TDIR/$T/release/tapkvm-client" "$G/tapkvm-viewer"
    [ -f "$G/VARIANT" ] || printf '%s\nfeatures=gui\nversion=%s\n' "$VARIANT" "$WS_VERSION" > "$G/VARIANT"
    touch "$G"; BUILT_DIRS+=("$G")
    (cd "$G" && sha256 tapkvm-* > SHA256SUMS && file tapkvm-viewer | sed 's/^/    /')
  done
fi
# On a Mac: the macOS builds too (they can't be made anywhere else).
if [ "$GUI" = 1 ] && [ "$(uname -s)" = Darwin ] && [ "${#TARGETS_ASKED[@]}" -eq 0 ] && [ "$VARIANT" = prod ]; then
  scripts/build-macos.sh
fi
# D141: every folder this run was meant to fill holds binaries from this run
# and this version (the GUI viewers included), so nothing stale is shipped.
for D in "${BUILT_DIRS[@]}"; do
  [ "$(sed -n 's/^version=//p' "$D/VARIANT")" = "$WS_VERSION" ] || { echo "error: $D/VARIANT is not version $WS_VERSION" >&2; exit 1; }
  for b in "$D"/tapkvm-*; do
    [ "$(basename "$b")" = SHA256SUMS ] && continue
    [ "$(stat -c %Y "$b" 2>/dev/null || stat -f %m "$b")" -ge "$BUILD_START" ] || { echo "error: $b was not rebuilt by this run" >&2; exit 1; }
  done
done
echo "==> checked: ${#BUILT_DIRS[@]} folders rebuilt for $WS_VERSION ($VARIANT)"
echo "==> SBOM (CycloneDX 1.5) -> $DIST/sbom.cdx.json"
SDE="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || date +%s)}"
docker run --rm -v "$PWD":/work "${DOCKER_CACHE[@]}" -e CARGO_TARGET_DIR=/cache/target-cross -e SOURCE_DATE_EPOCH="$SDE" \
  --user "$(id -u):$(id -g)" -e HOME=/tmp "$IMAGE" cargo xtask sbom -o "$DIST/sbom.cdx.json"
# Which folder is for which device, next to the folders themselves.
cp docs/PLATFORMS.md "$DIST/PLATFORMS.md"
# Nothing anywhere in dist/ outside the layout (D142).
dist_check || { echo "error: dist/ is not in its layout (scripts/lib/dist.sh); move or delete what is listed" >&2; exit 1; }
echo "done: $DIST/ ($VARIANT); which folder is for which device: $DIST/PLATFORMS.md"
