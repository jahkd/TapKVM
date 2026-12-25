#!/usr/bin/env bash
# Release builds for all Linux/Pi targets (the server) and the client (Linux and
# Windows) in a pinned
# Docker image, output in dist/<variant>/bin/<platform>/ with SHA256SUMS
# (docs/BUILD.md; the layout: scripts/lib/dist.sh), plus
# dist/<variant>/sbom.cdx.json (CycloneDX SBOM of every crate, cargo xtask sbom).
# Packages from these binaries: scripts/package.sh (.deb / .app / zip).
#
#   scripts/build-all.sh [options] [target|platform…]
#   scripts/build-all.sh                 # everything below
#   scripts/build-all.sh arm-unknown-linux-musleabihf   # just one target
#
# Options:
#   --variant prod|dev  prod (default): production build, dist/prod/; dev: adds the
#                       development-only features (one-time sign-in codes), dist/dev/
#   --no-gui            skip the client (Linux and Windows): the servers only
#   --image-only        only make the build image, build nothing (CI)
#   --jobs N            how many builds at once (default: automatic, about 90% of
#                       this machine, scripts/lib/load.sh); 1 = one after another
#   --max-load F        the load to aim for, as a fraction of the threads (0.9)
#   -h, --help          this text
#
# | target (bin/ folder)                           | devices                                   | binaries                         |
# |------------------------------------------------|-------------------------------------------|----------------------------------|
# | arm-unknown-linux-musleabihf (linux-armv6)     | Pi Zero W / Pi 1 (ARMv6)                  | tapkvm-server                    |
# | armv7-unknown-linux-musleabihf (linux-armv7)   | Zero 2 W / Pi 2 / 3 / 4 on 32-bit OS      | tapkvm-server                    |
# | aarch64-unknown-linux-musl (linux-aarch64)     | Zero 2 W / Pi 3 / 4 / 5 on 64-bit OS,     | tapkvm-server                    |
# |                                                | Rockchip (Radxa, Orange Pi), other ARM64  |                                  |
# | riscv64gc-unknown-linux-musl (linux-riscv64)   | RISC-V boards (VisionFive 2, Milk-V, …)   | tapkvm-server                    |
# | x86_64-unknown-linux-musl (linux-x86_64)       | Linux PCs / servers                       | tapkvm-server                    |
# | x86_64-pc-windows-gnu (windows-x64)            | Windows x64                               | tapkvm-client.exe (the client)   |
# | aarch64-pc-windows-gnullvm (windows-arm64)     | Windows on ARM (Snapdragon PCs, …)        | tapkvm-client.exe (the client)   |
#
# The server is released for Linux only (D143); scripts/check.sh still checks
# that it compiles for Windows and macOS.
#
# The client (a window program, docs/CLIENT.md, D144) needs the system's C
# library and graphics/sound libraries, so it is not one of the static (musl)
# builds above. This script also builds:
#   * tapkvm-client in bin/linux-x86_64/, bin/linux-aarch64/ and
#     bin/linux-armv7/: the Linux client for
#     PCs and for 64-bit and 32-bit ARM (Raspberry Pi 2 to 5 with a desktop, ARM
#     laptops), cross-built in the container against glibc 2.36 (Debian 12,
#     Raspberry Pi OS bookworm, Ubuntu 22.04 and newer), and beside it
#     tapkvm-client-compat, the same client linked for glibc 2.17 for older
#     systems (Rocky Linux 8, Ubuntu 18.04, Debian 10; D153);
#   * tapkvm-client.exe in the two Windows folders: the Windows client,
#     cross-built in the container.
# No client for ARMv6 (Pi Zero W, Pi 1) or RISC-V: too slow to decode the
# picture in software, or no build yet.
# Platform names work in place of target names: `scripts/build-all.sh pi-3`
# builds everything for a Raspberry Pi 3B and up (docs/PLATFORMS.md), and
# `scripts/build-all.sh linux-x86_64` the server and the client for a Linux PC
# (what scripts/test-distros.sh --pkgs build tests, D146).
# TAPKVM_BUILD_PLAN_ONLY=1: print what would be built (lines "target T" and
# "client T") and build nothing (scripts/lib/test-dist.sh checks the names).
# The Android app (D157): the name `android` builds it with scripts/build-android.sh
# (no container; it needs the Android SDK: scripts/build-android.sh --setup), in
# dist/<variant>/bin/android/; with other names, after them. A whole build leaves it
# out, so building needs no Android SDK. The plan prints "app android".
# macOS (the client, optionally the server for trying things out) can only be built
# on a Mac: scripts/build-macos.sh there; this script runs it at the end when
# it is itself run on a Mac.
set -euo pipefail
for a in "$@"; do
  case "$a" in -h|--help) sed -n '2,/^set -euo pipefail/{/^set -euo pipefail/!p}' "$0"; exit 0 ;; esac
done
cd "$(dirname "$0")/.."
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
# Build folders only grow (Cargo never removes old output): sweep any over the
# limit before building (scripts/clean-stale.sh; check.sh does the same).
PLAN_ONLY=${TAPKVM_BUILD_PLAN_ONLY:-}
# The Android app: take the name out; alone, it is all this run builds.
ANDROID=0; ONLY_ANDROID=1; ARGS=(); takes_value=0
for a in "$@"; do
  if [ "$takes_value" = 1 ]; then ARGS+=("$a"); takes_value=0; continue; fi
  case "$a" in
    android) ANDROID=1 ;;
    --variant|--jobs|--max-load) ARGS+=("$a"); takes_value=1 ;;
    -*) ARGS+=("$a") ;;
    *) ARGS+=("$a"); ONLY_ANDROID=0 ;;
  esac
done
set -- ${ARGS[@]+"${ARGS[@]}"}
if [ "$ANDROID" = 1 ] && [ "$ONLY_ANDROID" = 1 ]; then
  if [ -n "$PLAN_ONLY" ]; then echo "app android"; exit 0; fi
  exec scripts/build-android.sh "$@"
fi
[ -n "$PLAN_ONLY" ] || scripts/clean-stale.sh || true
IMAGE=tapkvm-cross:1.100.1-5
[ -n "$PLAN_ONLY" ] || docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -f docker/cross.Dockerfile -t "$IMAGE" .

# Variants (DECISIONS.md D104): production (default) or development.
#   --variant prod   features: default; dev-only features are refused; -> dist/prod/
#   --variant dev    adds the dev-only features (one-time sign-in codes);  -> dist/dev/
# A whole build clears dist/<variant>/bin/ first; a build of some targets clears
# their folders. Every folder must end up with its binaries (D142).
# Each output folder holds a VARIANT file, which package.sh and deploy.sh check.
VARIANT=prod
TARGETS=()
GUI=1
# --jobs N / --max-load F: how many builds at once (scripts/lib/load.sh; default automatic).
# shellcheck source=scripts/lib/load.sh
source scripts/lib/load.sh
load_args "$@"; set -- ${LOAD_REST[@]+"${LOAD_REST[@]}"}
while [ $# -gt 0 ]; do
  case "$1" in
    --no-gui) GUI=0; shift ;;
    --image-only) exit 0 ;;   # just the build image above (CI's distribution tests use it)
    --variant) VARIANT="${2:-}"; shift 2 ;;
    --variant=*) VARIANT="${1#*=}"; shift ;;
    *) TARGETS+=("$1"); shift ;;
  esac
done
DEV_ONLY_FEATURES=dev-tools   # never in a production build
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
#             32-bit Raspberry Pi OS; the server and the client for both
#   linux-x86_64, pc   a Linux PC (x86-64): the server and the client
GUI_ASKED=()   # the clients the platform names ask for (target:library folder)
EXPANDED=()
# ${A[@]+"${A[@]}"}: an empty list, also for the bash 3.2 that macOS ships (it calls a plain "${A[@]}" unset).
for t in ${TARGETS[@]+"${TARGETS[@]}"}; do
  case "$t" in
    pi-zero|pi-zero-w|pi-1) EXPANDED+=(arm-unknown-linux-musleabihf) ;;
    pi-3|pi-3b|pi-3b-and-up|pi-4|pi-5|pi-zero-2-w) EXPANDED+=(aarch64-unknown-linux-musl armv7-unknown-linux-musleabihf)
      GUI_ASKED+=(aarch64-unknown-linux-gnu:aarch64-linux-gnu armv7-unknown-linux-gnueabihf:arm-linux-gnueabihf) ;;
    linux-x86_64|pc) EXPANDED+=(x86_64-unknown-linux-musl); GUI_ASKED+=(x86_64-unknown-linux-gnu:x86_64-linux-gnu) ;;
    *) EXPANDED+=("$t") ;;
  esac
done
TARGETS=(${EXPANDED[@]+"${EXPANDED[@]}"})
TARGETS_ASKED=(${TARGETS[@]+"${TARGETS[@]}"})
# sha256sum on Linux, shasum on macOS.
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }
[ ${#TARGETS[@]} -gt 0 ] || TARGETS=(arm-unknown-linux-musleabihf armv7-unknown-linux-musleabihf aarch64-unknown-linux-musl riscv64gc-unknown-linux-musl x86_64-unknown-linux-musl x86_64-pc-windows-gnu aarch64-pc-windows-gnullvm)
# Windows has only the client, so nothing to build there without it.
if [ "$GUI" = 0 ]; then
  for t in "${TARGETS[@]}"; do
    [ ${#TARGETS_ASKED[@]} -eq 0 ] || [[ "$t" != *windows* ]] || { echo "error: $t has only the client, which --no-gui leaves out" >&2; exit 2; }
  done
  KEEP=(); for t in "${TARGETS[@]}"; do [[ "$t" == *windows* ]] || KEEP+=("$t"); done; TARGETS=("${KEEP[@]}")
fi

# Build output and the containers' crate cache live in the cache folder (D105),
# mounted at /cache; only the finished binaries land in the project's dist/.
# shellcheck source=scripts/lib/dist.sh
source scripts/lib/dist.sh
DIST=$(dist_variant_dir "$VARIANT")
TDIR="$TAPKVM_CACHE/target-cross"
mkdir -p "$DIST" "$TDIR" "$TAPKVM_CACHE/cargo-docker"
DOCKER_CACHE=(-v "$TAPKVM_CACHE":/cache -e CARGO_HOME=/cache/cargo-docker)
# D138: the built-in update repository, when given in the environment (CI).
[ -z "${TAPKVM_REPO+x}" ] || DOCKER_CACHE+=(-e TAPKVM_REPO)
# The version these binaries are built from, written next to them (VARIANT)
# so a release never packages a binary left over from an earlier version.
# The server and the client in one folder have their own versions (D190).
SERVER_VERSION=$(scripts/lib/version.sh server); CLIENT_VERSION=$(scripts/lib/version.sh client)
# The commit too: a target already built from this commit, in a clean tree,
# with the same features, is used again (check, snapshot and release build
# each target once per commit). TAPKVM_REBUILD=1 builds it anyway.
COMMIT=$(git rev-parse --short=12 HEAD 2>/dev/null || echo none)
[ -z "$(git status --porcelain 2>/dev/null)" ] || COMMIT="$COMMIT.dirty"
BUILD_START=$(date +%s)
echo "==> variant: $VARIANT${FEATURES:+ (tapkvm-server features: $FEATURES)}, commit $COMMIT"
[ "$VARIANT" = dev ] && echo "    DEVELOPMENT build: never install it on a production device"

# What each target folder must hold once built.
need_of() { # need_of TARGET
  case "$1" in
    *windows*) echo tapkvm-client.exe ;;
    # The picture-only player goes with the ARMv6 server (D194).
    arm-unknown-linux-musleabihf) echo tapkvm-server tapkvm-player ;;
    *) echo tapkvm-server ;;
  esac
}
GUI_TARGETS=()
if [ "$GUI" = 1 ]; then
  if [ "${#TARGETS_ASKED[@]}" -eq 0 ]; then
    GUI_TARGETS=(x86_64-unknown-linux-gnu:x86_64-linux-gnu aarch64-unknown-linux-gnu:aarch64-linux-gnu armv7-unknown-linux-gnueabihf:arm-linux-gnueabihf)
  else
    # A platform name asks for its own clients (pi-3: the ARM ones; linux-x86_64: the PC's); a target name for none.
    GUI_TARGETS=(${GUI_ASKED[@]+"${GUI_ASKED[@]}"})
  fi
fi
if [ -n "$PLAN_ONLY" ]; then
  for T in "${TARGETS[@]}"; do echo "target $T"; done
  for GT in ${GUI_TARGETS[@]+"${GUI_TARGETS[@]}"}; do echo "client ${GT%%:*}"; done
  [ "$ANDROID" = 0 ] || echo "app android"
  exit 0
fi
# reusable FOLDER NEEDS…: built from this clean commit with these features and complete.
reusable() {
  local d=$1 f; shift
  [ "${TAPKVM_REBUILD:-0}" = 0 ] && [ "${COMMIT%.dirty}" = "$COMMIT" ] || return 1
  [ "$(sed -n 's/^commit=//p' "$d/VARIANT" 2>/dev/null)" = "$COMMIT" ] || return 1
  [ "$(head -1 "$d/VARIANT" 2>/dev/null)" = "$VARIANT" ] && [ "$(sed -n 's/^features=//p' "$d/VARIANT")" = "$FEATURES" ] || return 1
  for f in "$@"; do [ -f "$d/$f" ] || return 1; done
}
# Per platform folder: everything that goes in it (the server, and the client
# where one is built).
BUILD=(); REUSED=()
for T in "${TARGETS[@]}"; do
  B=$(dist_bin "$VARIANT" "$T"); n=$(need_of "$T")
  for GT in ${GUI_TARGETS[@]+"${GUI_TARGETS[@]}"}; do [ "$(dist_platform "${GT%%:*}")" = "$(dist_platform "$T")" ] && n="$n tapkvm-client tapkvm-client-compat"; done
  # shellcheck disable=SC2086  # a list of file names
  if reusable "$B" $n; then REUSED+=("$T"); else BUILD+=("$T"); fi
done
# Clients whose platform has no server target in this run.
for GT in ${GUI_TARGETS[@]+"${GUI_TARGETS[@]}"}; do
  p=$(dist_platform "${GT%%:*}"); found=0
  for T in "${TARGETS[@]}"; do [ "$(dist_platform "$T")" = "$p" ] && found=1; done
  [ "$found" = 1 ] || { echo "error: the $p client is built without the $p server" >&2; exit 2; }
done
[ ${#REUSED[@]} -eq 0 ] || echo "==> already built from $COMMIT, used again: ${REUSED[*]}"
# This build's own output is cleared first: a whole build clears dist/<variant>/bin/
# but the folders it uses again; otherwise the folders of the targets it builds.
if [ ${#TARGETS_ASKED[@]} -eq 0 ]; then
  for d in "$DIST/bin"/*; do
    [ -e "$d" ] || continue
    keep=0; for T in ${REUSED[@]+"${REUSED[@]}"}; do [ "$d" = "$(dist_bin "$VARIANT" "$T")" ] && keep=1; done
    [ "$keep" = 1 ] || rm -rf "$d"
  done
fi
for T in ${BUILD[@]+"${BUILD[@]}"}; do rm -rf "$(dist_bin "$VARIANT" "$T")"; done

# One job per target and per client, side by side at about 90% of this
# machine (scripts/lib/load.sh; --jobs 1: one after another). Each target has
# its own Cargo folder: Cargo locks a folder while it builds, so a shared one
# made the targets wait for each other.
build_target() { # build_target TARGET: the server (Linux) or the client (Windows)
  local T=$1 CLIENT
  local SERVER="cargo zigbuild --release --locked --target $T -p tapkvm-server ${FEATURES:+--features $FEATURES}"
  CLIENT=""
  # ARMv6: the picture-only player too (D194), in the same folder of crates.
  if [ "$T" = arm-unknown-linux-musleabihf ]; then
    CLIENT=" && cargo zigbuild --release --locked --target $T -p tapkvm-client --no-default-features --features player --bin tapkvm-player"
  fi
  # Windows: only the client (no server: D143).
  if [[ "$T" == *windows* ]]; then
    SERVER=""
    CLIENT="cargo zigbuild --release --locked --target $T -p tapkvm-client"
  fi
  # Runs as your user (so dist/ isn't root-owned).
  # Windows on ARM: Rust's unwinder is not linked by itself there unless some
  # C++ is (the client has some, the server none).
  docker run --rm --name "tapkvm-build-$T-$$" ${DOCKER_LIMITS[@]+"${DOCKER_LIMITS[@]}"} -v "$PWD":/work "${DOCKER_CACHE[@]}" \
    -e CARGO_TARGET_AARCH64_PC_WINDOWS_GNULLVM_RUSTFLAGS="-C link-arg=-lunwind" -e CARGO_BUILD_JOBS \
    -e CARGO_TARGET_DIR="/cache/target-cross/by-target/$T" --user "$(id -u):$(id -g)" -e HOME=/tmp "$IMAGE" \
    bash -c "$SERVER$CLIENT"
  local B b; B=$(dist_bin "$VARIANT" "$T"); mkdir -p "$B"
  # Every binary this target makes must be there: a missing one fails the
  # build (it used to leave a folder with checksums and no binaries).
  for b in $(need_of "$T"); do
    [ -f "$TDIR/by-target/$T/$T/release/$b" ] || { echo "error: the build of $T made no $b" >&2; return 1; }
    cp "$TDIR/by-target/$T/$T/release/$b" "$B/"
  done
  # The Windows client is a window program: built as a console program, a
  # console window opens beside it every time (it did, up to 1.0.7).
  if [ -f "$B/tapkvm-client.exe" ] && ! file "$B/tapkvm-client.exe" | grep -q "(GUI)"; then
    echo "error: $B/tapkvm-client.exe is a console program, not a window program" >&2; return 1
  fi
  file "$B"/tapkvm-* | sed 's/^/    /'
}
# The Linux clients, cross-built in the container: tapkvm-client linked for
# glibc $CLIENT_GLIBC, and tapkvm-client-compat for $CLIENT_COMPAT_GLIBC (older
# systems, D153; scripts/lib/dist.sh)
# (D126 for ARM; D131 for x64, which used to be built on this PC and then only
# ran on distributions as new as this PC's). They link only the C library and
# the sound library; windows and graphics are loaded when they start. The
# client has no development-only features, so both variants get the same build.
build_client() { # build_client TARGET:LIBARCH: tapkvm-client and tapkvm-client-compat
  local GT=$1 T LIBDIR ENVNAME G
  T="${GT%%:*}"; LIBDIR="/usr/lib/${GT##*:}"
  ENVNAME="CARGO_TARGET_$(echo "$T" | tr 'a-z-' 'A-Z_')_RUSTFLAGS"
  G=$(dist_bin "$VARIANT" "$T"); mkdir -p "$G"   # next to the server of the same platform
  # The main build, linked for glibc $CLIENT_GLIBC (it needs 2.35).
  docker run --rm --name "tapkvm-build-$T-client-$$" ${DOCKER_LIMITS[@]+"${DOCKER_LIMITS[@]}"} -v "$PWD":/work "${DOCKER_CACHE[@]}" \
    -e CARGO_TARGET_DIR="/cache/target-cross/by-target/$T" -e CARGO_BUILD_JOBS --user "$(id -u):$(id -g)" -e HOME=/tmp \
    -e PKG_CONFIG_ALLOW_CROSS=1 -e PKG_CONFIG_PATH="$LIBDIR/pkgconfig" -e "$ENVNAME=-L native=$LIBDIR" "$IMAGE" \
    cargo zigbuild --release --locked --target "$T.$CLIENT_GLIBC" -p tapkvm-client
  [ -f "$TDIR/by-target/$T/$T/release/tapkvm-client" ] || { echo "error: the client build for $T made no tapkvm-client" >&2; return 1; }
  client_glibc_check "$TDIR/by-target/$T/$T/release/tapkvm-client" "$CLIENT_GLIBC" || return 1
  cp "$TDIR/by-target/$T/$T/release/tapkvm-client" "$G/tapkvm-client"
  file "$G/tapkvm-client" | sed 's/^/    /'
  # D153: the compat build for older systems, linked for glibc $CLIENT_COMPAT_GLIBC, in
  # its own build folder. It says what it is (TAPKVM_CLIENT_COMPAT=1), so it
  # updates to compat builds. The sound library in the image (Debian 12's)
  # needs glibc 2.34 itself; the system's own is used at run time, so the
  # linker is not asked to check that copy (--allow-shlib-undefined), and
  # client_glibc_check checks ours.
  docker run --rm --name "tapkvm-build-$T-client-compat-$$" ${DOCKER_LIMITS[@]+"${DOCKER_LIMITS[@]}"} -v "$PWD":/work "${DOCKER_CACHE[@]}" \
    -e CARGO_TARGET_DIR="/cache/target-cross/by-target/$T-compat" -e CARGO_BUILD_JOBS --user "$(id -u):$(id -g)" -e HOME=/tmp \
    -e TAPKVM_CLIENT_COMPAT=1 -e PKG_CONFIG_ALLOW_CROSS=1 -e PKG_CONFIG_PATH="$LIBDIR/pkgconfig" \
    -e "$ENVNAME=-L native=$LIBDIR -C link-arg=-Wl,--allow-shlib-undefined" "$IMAGE" \
    cargo zigbuild --release --locked --target "$T.$CLIENT_COMPAT_GLIBC" -p tapkvm-client
  [ -f "$TDIR/by-target/$T-compat/$T/release/tapkvm-client" ] || { echo "error: the compat client build for $T made no tapkvm-client" >&2; return 1; }
  client_glibc_check "$TDIR/by-target/$T-compat/$T/release/tapkvm-client" "$CLIENT_COMPAT_GLIBC" || return 1
  cp "$TDIR/by-target/$T-compat/$T/release/tapkvm-client" "$G/tapkvm-client-compat"
  file "$G/tapkvm-client-compat" | sed 's/^/    /'
}
JOBS=(); for T in ${BUILD[@]+"${BUILD[@]}"}; do JOBS+=("$T"); done
for GT in ${GUI_TARGETS[@]+"${GUI_TARGETS[@]}"}; do
  T=${GT%%:*}; for R in ${REUSED[@]+"${REUSED[@]}"}; do [ "$(dist_platform "$R")" = "$(dist_platform "$T")" ] && continue 2; done
  JOBS+=("$GT")
done
LOGS=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-build-logs.XXXXXX")
if [ ${#JOBS[@]} -gt 0 ]; then
  load_init
  load_plan cargo-build "${#JOBS[@]}" 2
  DOCKER_LIMITS=()
  [ "$LOAD_SLOTS" -le 1 ] || DOCKER_LIMITS=(--cpus "$LOAD_SLOT_THREADS")
  for J in "${JOBS[@]}"; do
    if [[ "$J" == *:* ]]; then
      load_spawn "cargo-build-${J%%:*}-client" "${J%%:*} client" "$LOGS/${J%%:*}-client.log" --container "tapkvm-build-${J%%:*}-client-$$" -- build_client "$J"
    else
      load_spawn "cargo-build-$J" "$J" "$LOGS/$J.log" --container "tapkvm-build-$J-$$" -- build_target "$J"
    fi
  done
  load_wait_all || true
fi
# Each job's output, in a fixed order; every failure named.
failed=()
for J in ${JOBS[@]+"${JOBS[@]}"}; do
  n=${J%%:*}; [[ "$J" == *:* ]] && n="$n client"
  echo "==> $n"; f="$LOGS/$(echo "$n" | tr ' ' '-').log"; grep -vE '^\s+(Compiling|Downloaded|Downloading) ' "$f" | tail -40 || true
  [ "$(load_status "$n")" = 0 ] || failed+=("$n")
done
python3 -c 'import shutil,sys; shutil.rmtree(sys.argv[1], ignore_errors=True)' "$LOGS"
[ ${#failed[@]} -eq 0 ] || { echo "error: these builds failed: ${failed[*]}" >&2; exit 1; }
# Checksums and VARIANT, once per folder, after every job that writes to it.
BUILT_DIRS=()
for T in ${BUILD[@]+"${BUILD[@]}"}; do
  B=$(dist_bin "$VARIANT" "$T")
  printf '%s\nfeatures=%s\nversion=%s\nclient_version=%s\ncommit=%s\n' "$VARIANT" "$FEATURES" "$SERVER_VERSION" "$CLIENT_VERSION" "$COMMIT" > "$B/VARIANT"
  (cd "$B" && sha256 tapkvm-* > SHA256SUMS)
  touch "$B"; BUILT_DIRS+=("$B")
done
# On a Mac: the macOS builds too (they can't be made anywhere else).
if [ "$GUI" = 1 ] && [ "$(uname -s)" = Darwin ] && [ "${#TARGETS_ASKED[@]}" -eq 0 ] && [ "$VARIANT" = prod ]; then
  scripts/build-macos.sh
fi
# D141: every folder this run was meant to fill holds binaries from this run
# and this version (the GUI clients included), so nothing stale is shipped.
for D in ${BUILT_DIRS[@]+"${BUILT_DIRS[@]}"}; do
  [ "$(sed -n 's/^version=//p' "$D/VARIANT")/$(sed -n 's/^client_version=//p' "$D/VARIANT")" = "$SERVER_VERSION/$CLIENT_VERSION" ] \
    || { echo "error: $D/VARIANT is not server $SERVER_VERSION and client $CLIENT_VERSION" >&2; exit 1; }
  for b in "$D"/tapkvm-*; do
    [ "$(basename "$b")" = SHA256SUMS ] && continue
    [ "$(stat -c %Y "$b" 2>/dev/null || stat -f %m "$b")" -ge "$BUILD_START" ] || { echo "error: $b was not rebuilt by this run" >&2; exit 1; }
  done
done
echo "==> checked: ${#BUILT_DIRS[@]} folders rebuilt for server $SERVER_VERSION and client $CLIENT_VERSION ($VARIANT), ${#REUSED[@]} used again from $COMMIT"
echo "==> SBOM (CycloneDX 1.5) -> $DIST/sbom.cdx.json"
SDE="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || date +%s)}"
docker run --rm -v "$PWD":/work "${DOCKER_CACHE[@]}" -e CARGO_TARGET_DIR=/cache/target-cross -e SOURCE_DATE_EPOCH="$SDE" \
  --user "$(id -u):$(id -g)" -e HOME=/tmp "$IMAGE" cargo xtask sbom -o "$DIST/sbom.cdx.json"
# Which folder is for which device, next to the folders themselves.
cp docs/PLATFORMS.md "$DIST/PLATFORMS.md"
# The Android app, when asked for with other names.
[ "$ANDROID" = 0 ] || scripts/build-android.sh --variant "$VARIANT"
# Nothing anywhere in dist/ outside the layout (D142).
dist_check || { echo "error: dist/ is not in its layout (scripts/lib/dist.sh); move or delete what is listed" >&2; exit 1; }
echo "done: $DIST/ ($VARIANT); which folder is for which device: $DIST/PLATFORMS.md"
