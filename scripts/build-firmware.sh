#!/usr/bin/env bash
# Build the keyboard-bridge firmware (firmware/tapkvm-hid-bridge, D202) with its starter program
# (firmware/tapkvm-hid-starter, D248) as files to copy to the USB drive of a Raspberry Pi board:
#
#   dist/prod/firmware/tapkvm-hid-bridge-<version>-pico.uf2    Raspberry Pi Pico (RP2040)
#   dist/prod/firmware/tapkvm-hid-bridge-<version>-pico2.uf2   Raspberry Pi Pico 2 (RP2350, Arm cores)
#   dist/prod/firmware/tapkvm-hid-bridge-<version>-arduino.ino  the sketch for Arduino boards, with its version
#   dist/prod/firmware/SHA256SUMS
#
#   scripts/build-firmware.sh                  # the files above
#   scripts/build-firmware.sh --check          # format, tests on this PC, clippy for each board, and a
#                                              # build into a temporary folder (scripts/check.sh)
#   scripts/build-firmware.sh --check --quick  # format and tests on this PC only
#   scripts/build-firmware.sh --sign           # sign the firmware of these sources into firmware/signed/
#
# The starter runs only signed firmware, so the files have the signed images of firmware/signed/,
# and the server carries the same ones. The build compares them with the sources: a release stops
# when they differ, and --check only says it. --sign needs the release key
# (TAPKVM_RELEASE_KEY, else ~/.config/tapkvm/release-key.pk8). scripts/release.sh bump server calls it.
#
# The version is the server's. The program for the Arduino Nano RP2040 Connect is built and
# checked too, but no file is kept: that board has no release file (firmware/README.md).
# `cargo xtask uf2` makes the files and checks them. No other tool is necessary. Missing Rust
# targets are added to the project's toolchain with rustup.
set -euo pipefail
CHECK=0 QUICK=0 SIGN=0
for a in "$@"; do
  case "$a" in
    --check) CHECK=1 ;;
    --quick) QUICK=1 ;;
    --sign) SIGN=1 ;;
    -h|--help) sed -n '2,/^set -euo pipefail/{/^set -euo pipefail/!p}' "$0"; exit 0 ;;
    *) echo "error: unknown argument '$a' (see --help)" >&2; exit 2 ;;
  esac
done
[ "$QUICK" = 0 ] || [ "$CHECK" = 1 ] || { echo "error: --quick goes with --check (see --help)" >&2; exit 2; }
[ "$SIGN$CHECK" != 11 ] || { echo "error: --sign does not go with --check (see --help)" >&2; exit 2; }
cd "$(dirname "$0")/.."
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
# shellcheck source=scripts/lib/dist.sh
source scripts/lib/dist.sh
die() { echo "error: $*" >&2; exit 1; }
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

# The real folder, as cargo gives it to rustc, also when the project is behind a symbolic link.
ROOT=$(pwd -P) FW=firmware/tapkvm-hid-bridge STARTER=firmware/tapkvm-hid-starter
# cargo runs in their folders: a relative target folder (GitHub's is "target") is one of the project.
case "$CARGO_TARGET_DIR" in /*) ;; *) export CARGO_TARGET_DIR="$ROOT/$CARGO_TARGET_DIR" ;; esac
RP2040=thumbv6m-none-eabi RP2350=thumbv8m.main-none-eabihf
HOST=$(rustc -vV | sed -n 's/^host: //p')
VERSION=$(scripts/lib/version.sh server)
[ "$(sed -n 's/^version = "\(.*\)"/\1/p' "$FW/Cargo.toml" | head -1)" = "$VERSION" ] || die "$FW/Cargo.toml does not have the server's version $VERSION"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
# in_dir FOLDER CARGO-ARGUMENTS: there, for its .cargo/config.toml and rust-toolchain.toml.
in_dir() { (cd "$1" && shift && cargo "$@"); }

if [ "$CHECK" = 1 ]; then
  for d in "$FW" "$STARTER"; do
    echo "== ${d##*/}: format, and tests of the shared part on this PC"
    in_dir "$d" fmt -- --check
    in_dir "$d" test -q --locked --lib --target "$HOST"
  done
  if [ "$QUICK" = 1 ]; then exit 0; fi
fi
for t in "$RP2040" "$RP2350"; do
  rustup target list --installed | grep -qxF "$t" || rustup target add "$t" || die "Rust's standard library for $t is missing, and rustup cannot add it"
done
if [ "$CHECK" = 1 ]; then
  for d in "$FW" "$STARTER"; do
    echo "== ${d##*/}: clippy (-D warnings) for the tests and for each board"
    in_dir "$d" clippy -q --locked --lib --tests --target "$HOST" -- -D warnings
    in_dir "$d" clippy -q --locked --release --target "$RP2040" -- -D warnings
    in_dir "$d" clippy -q --locked --release --target "$RP2040" --features nano-rp2040-connect -- -D warnings
    in_dir "$d" clippy -q --locked --release --target "$RP2350" -- -D warnings
  done
fi

# elf FOLDER TARGET FILE: the program for one chip. The folder names of this PC do not go into it:
# the same sources and toolchain make the same file everywhere.
elf() {
  local d=$1 t=$2 file=$3 flags
  # --config replaces nothing: cargo adds these flags to those of .cargo/config.toml.
  flags="target.'$t'.rustflags=[\"--remap-path-prefix=$ROOT=/tapkvm\", \"--remap-path-prefix=$CARGO_HOME=/cargo\"]"
  in_dir "$d" build -q --locked --release --target "$t" --config "$flags"
  cp "$CARGO_TARGET_DIR/$t/release/${d##*/}" "$file"
  ! grep -aqF -e "$ROOT" -e "$CARGO_HOME" "$file" || die "${d##*/} for $t has a folder name of this PC in it"
}
mkdir "$T/out"
for b in "pico $RP2040" "pico2 $RP2350"; do
  read -r board t <<<"$b"
  elf "$FW" "$t" "$T/$board.elf"
  if [ "$SIGN" = 1 ]; then
    mkdir -p firmware/signed
    cargo xtask firmware sign "$board" "$T/$board.elf" "$VERSION" "firmware/signed/$board.bin" ${TAPKVM_RELEASE_KEY:+--key "$TAPKVM_RELEASE_KEY"}
    continue
  fi
  if ! cargo xtask firmware same "$board" "$T/$board.elf" "$VERSION"; then
    [ "$CHECK" = 1 ] || die "firmware/signed/$board.bin is not the firmware of these sources"
    echo "note: the release needs it signed again (the maintainer's step)" >&2
  fi
  elf "$STARTER" "$t" "$T/starter.elf"
  cargo xtask uf2 make "$board" "$T/starter.elf" "$T/out/tapkvm-hid-bridge-$VERSION-$board.uf2"
done
if [ "$SIGN" = 1 ]; then echo "signed: firmware/signed/ (firmware $VERSION)"; exit 0; fi
cargo xtask uf2 check --signed "$T/out"/*.uf2
# A UF2 file cannot hold the licence texts of its parts, so they are in a file next to it.
cargo xtask notices --firmware "$T/out/tapkvm-hid-bridge-$VERSION-licenses.txt"
# The Arduino IDE builds the sketch for the board, so it goes out as its source.
{ echo "// Version $VERSION. MIT licence, https://github.com/jahkd/TapKVM"; cat firmware/arduino/tapkvm_hid_bridge/tapkvm_hid_bridge.ino; } > "$T/out/tapkvm-hid-bridge-$VERSION-arduino.ino"
if [ "$CHECK" = 1 ]; then echo "firmware $VERSION: checked"; exit 0; fi

OUT=$(dist_firmware prod)
mkdir -p "$OUT"
# Files of an earlier build do not stay.
rm -f "$OUT"/tapkvm-hid-bridge-* "$OUT/SHA256SUMS"
cp "$T/out"/* "$OUT/"
(cd "$OUT" && sha256 -- tapkvm-hid-bridge-* > SHA256SUMS)
echo "done: $OUT/ (firmware $VERSION)"
