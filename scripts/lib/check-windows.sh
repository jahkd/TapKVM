#!/usr/bin/env bash
# Does the code compile for Windows? The client and the release tool are
# checked (never the server: it is for Linux only, D143), and the client's tests (with tapkvm-proto and tapkvm-pkg)
# are built, for x86_64-pc-windows-gnu (D156). The client shares most code with
# Linux; Unix-only calls outside `cfg(unix)` broke that build once, and a test
# that read Unix file modes once, without any Linux check noticing. The tests
# themselves run on CI's Windows runners. Warnings fail it, as on Linux (our
# crates only: cargo caps the lints of dependencies). No icon is put in
# (TAPKVM_NO_EXE_ICON). With mingw-w64 and the Rust target installed it runs
# here; else in the cross-build image (docker/cross.Dockerfile: cargo-zigbuild
# compiles the C parts and links the tests),
# made if missing.
set -euo pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
T=x86_64-pc-windows-gnu
CHECK="cargo check --locked --target $T -p tapkvm-client -p xtask"
if rustup target list --installed 2>/dev/null | grep -qx "$T" && command -v x86_64-w64-mingw32-gcc >/dev/null; then
  TAPKVM_NO_EXE_ICON=1 CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-D warnings" $CHECK
  TAPKVM_NO_EXE_ICON=1 CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-D warnings" \
    cargo test --locked --no-run --target "$T" -p tapkvm-client -p tapkvm-proto -p tapkvm-pkg
else
  img=$(sed -n 's/^IMAGE=//p' scripts/build-all.sh)
  docker image inspect "$img" >/dev/null 2>&1 || docker build -q -f docker/cross.Dockerfile -t "$img" . >/dev/null
  mkdir -p "$TAPKVM_CACHE/target-windows-check" "$TAPKVM_CACHE/cargo-docker"
  docker run --rm -v "$PWD":/work:ro -w /work -v "$TAPKVM_CACHE":/cache -e CARGO_HOME=/cache/cargo-docker \
    -e CARGO_TARGET_DIR=/cache/target-windows-check -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" \
    -e TAPKVM_NO_EXE_ICON=1 -e CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-D warnings" \
    --user "$(id -u):$(id -g)" -e HOME=/tmp "$img" \
    bash -c "cargo-zigbuild ${CHECK#cargo } && cargo zigbuild --locked --tests --target $T -p tapkvm-client -p tapkvm-proto -p tapkvm-pkg"
fi
echo "Windows: the server, the client and the release tool compile, and the client's tests build ($T; CI runs them on Windows, D156)"
