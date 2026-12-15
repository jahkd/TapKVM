#!/usr/bin/env bash
# Build TapKVM for macOS, on a Mac (Apple Silicon or Intel). Run it from a
# checkout of this repository:
#
#   scripts/build-macos.sh                 # all three sets below
#   scripts/build-macos.sh --only native   # only the set for this Mac (fastest)
#   scripts/build-macos.sh --with-server   # also the server (not released, D143)
#   scripts/build-macos.sh --check         # build nothing: say whether this Mac
#                                          # has everything the build needs
#
# Makes three sets in dist/prod/bin/ (the layout: scripts/lib/dist.sh):
#   macos-apple-silicon/   for M-series Macs, compiled for their processors
#                          (target-cpu=apple-m1: every Apple Silicon Mac runs it)
#   macos-intel/           for Intel Macs
#   macos-universal/       one app that runs on both (the two above joined with lipo)
# Each set holds:
#   TapKVM.app, TapKVM-<version>.dmg   the viewer, signed ad hoc (not notarized:
#                                      the first start needs right-click > Open)
#   tapkvm-client                      the same program for the Terminal: with a
#                                      window, and every command-line command
#   tapkvm-client-headless             command line only (no window, no sound)
#   tapkvm-server                      only with --with-server
#   SHA256SUMS, VARIANT
#
# The Mac needs Apple's command-line tools (`xcode-select --install`) and Rust
# from https://rustup.rs. The script downloads only Rust's standard library
# for the other processor (rustup) and the crates Cargo fetches for any build.
#
# It can't be done from Linux: the viewer links Apple's frameworks, which come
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

ONLY=all SERVER=0 CHECK=0
while [ $# -gt 0 ]; do
  case "$1" in
    --only) ONLY="${2:-}"; shift 2 ;;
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

ARM=aarch64-apple-darwin INTEL=x86_64-apple-darwin
case "$(uname -m)" in arm64) NATIVE=apple-silicon ;; x86_64) NATIVE=intel ;; *) die "unknown processor $(uname -m)" ;; esac
case "$ONLY" in
  all) SETS="apple-silicon intel universal" ;;
  native) SETS="$NATIVE" ;;
  apple-silicon|intel|universal) SETS="$ONLY" ;;
  *) die "--only all|native|apple-silicon|intel|universal" ;;
esac
want() { case " $SETS " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }
TARGETS=""
if want apple-silicon || want universal; then TARGETS="$TARGETS $ARM"; fi
if want intel || want universal; then TARGETS="$TARGETS $INTEL"; fi
for T in $TARGETS; do
  rustup target list --installed 2>/dev/null | grep -qx "$T" || rustup target add "$T" \
    || die "Rust's standard library for $T is missing and rustup could not add it"
done

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ -n "$VERSION" ] || die "cannot read the version from Cargo.toml (run this from the repository)"
# Everything the build and the packaging use, checked before an hour of compiling.
for tool in lipo codesign diskutil hdiutil plutil shasum sed install; do
  command -v "$tool" >/dev/null || die "'$tool' is missing (it comes with macOS or Apple's command-line tools)"
done
# The disk images are made with diskutil's image commands (package.sh).
diskutil image create from --help >/dev/null 2>&1 \
  || die "this macOS has no 'diskutil image' to make the disk images with: update macOS"
for f in packaging/macos/Info.plist.in packaging/icons/tapkvm.icns THIRD_PARTY_NOTICES.md Cargo.lock docs/PLATFORMS.md; do
  [ -f "$f" ] || die "$f is missing from this checkout"
done
if [ "$CHECK" = 1 ]; then
  echo "TapKVM $VERSION, sets: $SETS"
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

# Only the Apple Silicon build gets processor-specific code; set per target so
# build scripts and the Intel build are not affected.
export CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS="${CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS:--C target-cpu=apple-m1}"

echo "==> TapKVM $VERSION for macOS: $SETS"
for T in $TARGETS; do
  echo "==> $T: viewer"
  cargo build --release --locked --target "$T" -p tapkvm-client
  cp "$TDIR/$T/release/tapkvm-client" "$PARTS/tapkvm-client.$T"
  echo "==> $T: command-line client"
  cargo build --release --locked --target "$T" -p tapkvm-client --no-default-features
  cp "$TDIR/$T/release/tapkvm-client" "$PARTS/tapkvm-client-headless.$T"
  if [ "$SERVER" = 1 ]; then
    echo "==> $T: server (untested on macOS)"
    # Asked for, so a failure stops the build (1.0.15: it was skipped with a
    # note, and the server's macOS compile error went unnoticed).
    cargo build --release --locked --target "$T" -p tapkvm-server \
      || die "the server does not build for $T (build without --with-server to make the viewer only)"
    cp "$TDIR/$T/release/tapkvm-server" "$PARTS/tapkvm-server.$T"
  fi
done

# One set: each program from one target, or the two joined.
make_set() { # make_set NAME TARGET…
  local name="$1" d="$OUT/macos-$1" prog parts t; shift
  mkdir -p "$d"
  for prog in tapkvm-client tapkvm-client-headless tapkvm-server; do
    parts=""
    for t in "$@"; do [ -f "$PARTS/$prog.$t" ] && parts="$parts $PARTS/$prog.$t"; done
    [ -n "$parts" ] || continue
    # shellcheck disable=SC2086  # a list of paths without spaces
    if [ $# -gt 1 ]; then lipo -create -output "$d/$prog" $parts; else cp $parts "$d/$prog"; fi
    chmod 0755 "$d/$prog"
    # Apple Silicon runs nothing unsigned; an ad-hoc signature is enough for a file you built.
    codesign --force --sign - "$d/$prog"
  done
  echo "==> $name: TapKVM.app and the disk image ($(lipo -archs "$d/tapkvm-client"))"
  scripts/package.sh macos --binary "$d/tapkvm-client" --out "$d" --version "$VERSION"
  printf 'prod\nfeatures=gui\nversion=%s\nplatform=macos-%s\n' "$VERSION" "$name" > "$d/VARIANT"
  (cd "$d" && shasum -a 256 tapkvm-* TapKVM-*.dmg > SHA256SUMS)
}
if want apple-silicon; then make_set apple-silicon "$ARM"; fi
if want intel; then make_set intel "$INTEL"; fi
if want universal; then make_set universal "$ARM" "$INTEL"; fi
cp docs/PLATFORMS.md dist/prod/PLATFORMS.md   # which file is for which Mac and device

# Every set this Mac can run must start, as the app and as the two
# command-line programs, and say the version just built. (An Apple Silicon Mac
# runs the Intel set too when Rosetta is installed; an Intel Mac only its own.)
runs_here() { # runs_here <set>
  case "$1" in
    universal|"$NATIVE") return 0 ;;
    intel) arch -x86_64 /usr/bin/true 2>/dev/null ;;
    *) return 1 ;;
  esac
}
for set in $SETS; do
  runs_here "$set" || { echo "    $set: not started here (this Mac cannot run it)"; continue; }
  for prog in "$OUT/macos-$set/TapKVM.app/Contents/MacOS/tapkvm-client" "$OUT/macos-$set/tapkvm-client" "$OUT/macos-$set/tapkvm-client-headless"; do
    got=$("$prog" --version) || die "$prog does not start"
    case "$got" in *"$VERSION"*) ;; *) die "$prog says '$got', not version $VERSION" ;; esac
  done
  codesign --verify --deep --strict "$OUT/macos-$set/TapKVM.app" || die "$set: TapKVM.app's signature does not verify"
  hdiutil verify -quiet "$OUT/macos-$set/TapKVM-$VERSION.dmg" || die "$set: the disk image does not verify"
  echo "    $set: app, command-line programs, signature and disk image check out"
done
echo "done: $OUT/"
find "$OUT"/macos-* -maxdepth 1 \( -name '*.dmg' -o -name 'tapkvm-*' \) -exec ls -lh {} + | sed 's/^/    /'
echo "Open a .dmg and drag TapKVM to Applications. First start: right-click the app > Open."
