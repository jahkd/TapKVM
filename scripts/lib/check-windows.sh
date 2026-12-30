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
#   --ubuntu  in a container with the tools of GitHub's computers (docker/windows-check.Dockerfile)
set -euo pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
if [ "${1:-}" = --ubuntu ]; then
  rust=$(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml); img=tapkvm-windows-check:$rust-1
  docker image inspect "$img" >/dev/null 2>&1 || docker build -q --build-arg "RUST=$rust" -f docker/windows-check.Dockerfile -t "$img" docker >/dev/null
  mkdir -p "$TAPKVM_CACHE/target-windows-ubuntu" "$TAPKVM_CACHE/cargo-docker"
  exec docker run --rm -v "$PWD":/work:ro -w /work -v "$TAPKVM_CACHE":/cache -e TAPKVM_CACHE=/cache -e HOME=/tmp \
    -e CARGO_HOME=/cache/cargo-docker -e CARGO_TARGET_DIR=/cache/target-windows-ubuntu -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" \
    -e "RUSTUP_TOOLCHAIN=$rust" --user "$(id -u):$(id -g)" "$img" bash scripts/lib/check-windows.sh
fi
T=x86_64-pc-windows-gnu
CHECK="cargo check --locked --target $T -p tapkvm-client -p xtask"
# The C++ part of the video decoder uses a function of libmingw32 that libgcc asks for only after
# the linker examined that library. Without "-u", the link fails with mingw-w64 11 (Ubuntu 24.04,
# the computers of GitHub), and it is good with 13.
LINK="-C link-arg=-Wl,-u,__mingwthr_key_dtor"
if rustup target list --installed 2>/dev/null | grep -qx "$T" && command -v x86_64-w64-mingw32-gcc >/dev/null; then
  TAPKVM_NO_EXE_ICON=1 CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-D warnings $LINK" $CHECK
  TAPKVM_NO_EXE_ICON=1 CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-D warnings $LINK" \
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
echo "Windows: the client and the release tool compile, and the client's tests build ($T; CI runs them on Windows, D156)"
