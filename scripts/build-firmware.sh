#!/usr/bin/env bash
# Build the keyboard-bridge firmware (firmware/tapkvm-hid-bridge, D202) as files to copy
# to the USB drive of a Raspberry Pi board:
#
#   dist/prod/firmware/tapkvm-hid-bridge-<version>-pico.uf2    Raspberry Pi Pico (RP2040)
#   dist/prod/firmware/tapkvm-hid-bridge-<version>-pico2.uf2   Raspberry Pi Pico 2 (RP2350, Arm cores)
#   dist/prod/firmware/SHA256SUMS
#
#   scripts/build-firmware.sh                  # the files above
#   scripts/build-firmware.sh --check          # format, tests on this PC, clippy for each board, and a
#                                              # build into a temporary folder (scripts/check.sh)
#   scripts/build-firmware.sh --check --quick  # format and tests on this PC only
#
# The version is the server's. The program for the Arduino Nano RP2040 Connect is built and
# checked too, but no file is kept: that board has no release file (firmware/README.md).
# `cargo xtask uf2` makes the files and checks them. No other tool is necessary. Missing Rust
# targets are added to the project's toolchain with rustup.
set -euo pipefail
CHECK=0 QUICK=0
for a in "$@"; do
  case "$a" in
    --check) CHECK=1 ;;
    --quick) QUICK=1 ;;
    -h|--help) sed -n '2,/^set -euo pipefail/{/^set -euo pipefail/!p}' "$0"; exit 0 ;;
    *) echo "error: unknown argument '$a' (see --help)" >&2; exit 2 ;;
  esac
done
[ "$QUICK" = 0 ] || [ "$CHECK" = 1 ] || { echo "error: --quick goes with --check (see --help)" >&2; exit 2; }
cd "$(dirname "$0")/.."
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
# shellcheck source=scripts/lib/dist.sh
source scripts/lib/dist.sh
die() { echo "error: $*" >&2; exit 1; }
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

# The real folder, as cargo gives it to rustc, also when the project is behind a symbolic link.
ROOT=$(pwd -P) FW=firmware/tapkvm-hid-bridge
# cargo runs in $FW: a relative target folder (GitHub's is "target") is one of the project.
case "$CARGO_TARGET_DIR" in /*) ;; *) export CARGO_TARGET_DIR="$ROOT/$CARGO_TARGET_DIR" ;; esac
RP2040=thumbv6m-none-eabi RP2350=thumbv8m.main-none-eabihf
HOST=$(rustc -vV | sed -n 's/^host: //p')
VERSION=$(scripts/lib/version.sh server)
[ "$(sed -n 's/^version = "\(.*\)"/\1/p' "$FW/Cargo.toml" | head -1)" = "$VERSION" ] || die "$FW/Cargo.toml does not have the server's version $VERSION"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
# fw CARGO-ARGUMENTS: in the firmware's folder, for its .cargo/config.toml and rust-toolchain.toml.
fw() { (cd "$FW" && cargo "$@"); }

if [ "$CHECK" = 1 ]; then
  echo "== firmware: format"
  fw fmt -- --check
  echo "== firmware: tests of the shared part on this PC"
  fw test -q --locked --lib --target "$HOST"
  if [ "$QUICK" = 1 ]; then exit 0; fi
fi
for t in "$RP2040" "$RP2350"; do
  rustup target list --installed | grep -qxF "$t" || rustup target add "$t" || die "Rust's standard library for $t is missing, and rustup cannot add it"
done
if [ "$CHECK" = 1 ]; then
  echo "== firmware: clippy (-D warnings) for the tests and for each board"
  fw clippy -q --locked --lib --tests --target "$HOST" -- -D warnings
  fw clippy -q --locked --release --target "$RP2040" -- -D warnings
  fw clippy -q --locked --release --target "$RP2040" --features nano-rp2040-connect -- -D warnings
  fw clippy -q --locked --release --target "$RP2350" -- -D warnings
fi

# elf TARGET [CARGO-ARGUMENTS]: the program for one chip, into $T/bridge.elf. The folder names of
# this PC do not go into it: the same sources and toolchain make the same file everywhere.
elf() {
  local t=$1; shift
  fw build -q --locked --release --target "$t" "$@" \
    --config "target.\"$t\".rustflags=[\"--remap-path-prefix=$ROOT=/tapkvm\", \"--remap-path-prefix=$CARGO_HOME=/cargo\"]"
  cp "$CARGO_TARGET_DIR/$t/release/tapkvm-hid-bridge" "$T/bridge.elf"
  ! grep -aqF -e "$ROOT" -e "$CARGO_HOME" "$T/bridge.elf" || die "the firmware for $t has a folder name of this PC in it"
}
mkdir "$T/out"
# The Nano has another boot2 and LED pin. Its program is checked like a Pico file.
elf "$RP2040" --features nano-rp2040-connect
cargo xtask uf2 make pico "$T/bridge.elf" "$T/nano-rp2040-connect.uf2"
elf "$RP2040"
cargo xtask uf2 make pico "$T/bridge.elf" "$T/out/tapkvm-hid-bridge-$VERSION-pico.uf2"
elf "$RP2350"
cargo xtask uf2 make pico2 "$T/bridge.elf" "$T/out/tapkvm-hid-bridge-$VERSION-pico2.uf2"
cargo xtask uf2 check "$T/out"/*.uf2
# A UF2 file cannot hold the licence texts of its parts, so they are in a file next to it.
cargo xtask notices --firmware "$T/out/tapkvm-hid-bridge-$VERSION-licenses.txt"
if [ "$CHECK" = 1 ]; then echo "firmware $VERSION: checked"; exit 0; fi

OUT=$(dist_firmware prod)
mkdir -p "$OUT"
# Files of an earlier build do not stay.
rm -f "$OUT"/tapkvm-hid-bridge-* "$OUT/SHA256SUMS"
cp "$T/out"/* "$OUT/"
(cd "$OUT" && sha256 -- tapkvm-hid-bridge-* > SHA256SUMS)
echo "done: $OUT/ (firmware $VERSION)"
