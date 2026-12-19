#!/usr/bin/env bash
# Build TapKVM for macOS, on an Apple Silicon Mac. Run it from a checkout of
# this repository:
#
#   scripts/build-macos.sh                 # the client set below
#   scripts/build-macos.sh --with-server   # also the server (not released, D143)
#   scripts/build-macos.sh --check         # build nothing: say whether this Mac
#                                          # has everything the build needs
#
# Makes one set in dist/prod/bin/ (the layout: scripts/lib/dist.sh):
#   macos-apple-silicon/   for M-series Macs, compiled for their processors
#                          (target-cpu=apple-m1: every Apple Silicon Mac runs it)
# Macs with an Intel processor are not supported from 1.0.15 (D147): macOS
# itself drops them, so there is no Intel or universal set, and the script
# stops on an Intel Mac. It holds:
#   TapKVM.app, TapKVM-<version>.dmg   the client, signed ad hoc (not notarized:
#                                      the first start needs right-click > Open)
#   tapkvm-client                      the program in the app, on its own
#   tapkvm-server                      only with --with-server
#   SHA256SUMS, VARIANT
#
# The Mac needs Apple's command-line tools (`xcode-select --install`) and Rust
# from https://rustup.rs. The script downloads only Rust's standard library
# for aarch64-apple-darwin if it is missing (rustup) and the crates Cargo
# fetches for any build.
#
# It can't be done from Linux: the client links Apple's frameworks, which come
# with the macOS SDK and may only be used on Apple hardware. That is why the
# release made on a Linux PC has no macOS files (docs/RELEASING.md).
#
# The server on macOS is for trying things out (--with-server) and is not part
# of a release (D143): capture, the USB keyboard/mouse and the installer are
# Linux-only, and it is not tested. Its code is still compiled for macOS by
# scripts/lib/check-macos.sh, so it keeps building.
# With --with-server, a server that doesn't build stops the script.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

SERVER=0 CHECK=0
while [ $# -gt 0 ]; do
  case "$1" in
    --with-server) SERVER=1; shift ;;
    --check) CHECK=1; shift ;;
    -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 0 ;;
    *) echo "error: unknown option $1 (see --help)" >&2; exit 2 ;;
  esac
done
die() { echo "error: $*" >&2; exit 1; }
[ "$(uname -s)" = Darwin ] || die "this script runs on macOS (on Linux use scripts/build-all.sh)"
command -v cargo >/dev/null || die "Rust is not installed: see https://rustup.rs, then open a new Terminal"
xcrun --show-sdk-path >/dev/null 2>&1 || die "Apple's command-line tools are missing: run  xcode-select --install"

# Apple Silicon only (D147). An Intel Mac could compile the set but not start
# it, and the build checks that each set starts.
case "$(uname -m)" in
  arm64) ;;
  x86_64) die "TapKVM is built for and runs on Apple Silicon Macs only from 1.0.15 (D147); this Mac has an Intel processor: build on an M-series Mac" ;;
  *) die "unknown processor $(uname -m)" ;;
esac
T=aarch64-apple-darwin SET=apple-silicon
rustup target list --installed 2>/dev/null | grep -qx "$T" || rustup target add "$T" \
  || die "Rust's standard library for $T is missing and rustup could not add it"

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ -n "$VERSION" ] || die "cannot read the version from Cargo.toml (run this from the repository)"
# Everything the build and the packaging use, checked before an hour of compiling.
for tool in codesign diskutil hdiutil plutil shasum sed install; do
  command -v "$tool" >/dev/null || die "'$tool' is missing (it comes with macOS or Apple's command-line tools)"
done
# The disk image is made with diskutil's image commands (package.sh): tried
# here on a small folder, before an hour of compiling (D152).
# shellcheck source=scripts/lib/macos-dmg.sh
source scripts/lib/macos-dmg.sh
dmg_check || die "this Mac cannot make the disk image"
for f in packaging/macos/Info.plist.in packaging/icons/tapkvm.icns THIRD_PARTY_NOTICES.md Cargo.lock docs/PLATFORMS.md; do
  [ -f "$f" ] || die "$f is missing from this checkout"
done
if [ "$CHECK" = 1 ]; then
  echo "TapKVM $VERSION, set: $SET"
  echo "Rust: $(rustc --version) (this repository pins $(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml 2>/dev/null || echo '?'); rustup installs it by itself)"
  echo "Targets: $(rustup target list --installed 2>/dev/null | grep apple-darwin | tr '\n' ' ')"
  echo "macOS SDK: $(xcrun --show-sdk-path)"
  echo "This Mac has what the build needs. Run it without --check."
  exit 0
fi
OUT=dist/prod/bin
PARTS=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-macos.XXXXXX"); trap 'rm -rf "$PARTS"' EXIT
TDIR="${CARGO_TARGET_DIR:-target}"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
# This build's own folders are cleared first; the Linux and Windows ones stay.
rm -rf "$OUT"/macos-*; mkdir -p "$OUT"

# Processor-specific code for the client; set per target so build scripts
# (compiled for this Mac too) are not affected.
export CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS="${CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS:--C target-cpu=apple-m1}"

echo "==> TapKVM $VERSION for macOS: $SET"
echo "==> $T: client"
cargo build --release --locked --target "$T" -p tapkvm-client
PROGS=tapkvm-client
if [ "$SERVER" = 1 ]; then
  echo "==> $T: server (untested on macOS)"
  # Asked for, so a failure stops the build (1.0.15: it was skipped with a
  # note, and the server's macOS compile error went unnoticed).
  cargo build --release --locked --target "$T" -p tapkvm-server \
    || die "the server does not build for $T (build without --with-server to make the client only)"
  PROGS="$PROGS tapkvm-server"
fi

d="$OUT/macos-$SET"
mkdir -p "$d"
for prog in $PROGS; do
  cp "$TDIR/$T/release/$prog" "$d/$prog"
  chmod 0755 "$d/$prog"
  # Apple Silicon runs nothing unsigned; an ad-hoc signature is enough for a file you built.
  codesign --force --sign - "$d/$prog"
done
echo "==> $SET: TapKVM.app and the disk image"
scripts/package.sh macos --binary "$d/tapkvm-client" --out "$d" --version "$VERSION"
printf 'prod\nfeatures=gui\nversion=%s\nplatform=macos-%s\n' "$VERSION" "$SET" > "$d/VARIANT"
(cd "$d" && shasum -a 256 tapkvm-* TapKVM-*.dmg > SHA256SUMS)
cp docs/PLATFORMS.md dist/prod/PLATFORMS.md   # which file is for which Mac and device

# The set must start, as the app and as the program on its own, and say the
# version just built.
for set in $SET; do
  for prog in "$OUT/macos-$set/TapKVM.app/Contents/MacOS/tapkvm-client" "$OUT/macos-$set/tapkvm-client"; do
    got=$("$prog" --version) || die "$prog does not start"
    case "$got" in *"$VERSION"*) ;; *) die "$prog says '$got', not version $VERSION" ;; esac
  done
  codesign --verify --deep --strict "$OUT/macos-$set/TapKVM.app" || die "$set: TapKVM.app's signature does not verify"
  hdiutil verify -quiet "$OUT/macos-$set/TapKVM-$VERSION.dmg" || die "$set: the disk image does not verify"
  echo "    $set: app, program, signature and disk image check out"
done
echo "done: $OUT/"
find "$OUT"/macos-* -maxdepth 1 \( -name '*.dmg' -o -name 'tapkvm-*' \) -exec ls -lh {} + | sed 's/^/    /'
echo "Open a .dmg and drag TapKVM to Applications. First start: right-click the app > Open."
