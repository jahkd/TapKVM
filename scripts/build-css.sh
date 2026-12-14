#!/usr/bin/env bash
# Compile the web GUI stylesheet with the Tailwind CSS standalone CLI
# (docs/DECISIONS.md D25, D35; docs/BUILD.md § Web GUI).
#
#   scripts/build-css.sh           # one-off build
#   scripts/build-css.sh --watch   # rebuild on change while editing HTML/JS
#   scripts/build-css.sh --fetch   # just download + verify the CLI
#   scripts/build-css.sh --check   # build to a temporary file and compare with the committed one
#                                  # (check.sh: never rewrites app.css while a build reads it)
#
# - No Node.js / npm: the official standalone binary is downloaded once into
#   the cache folder ($TAPKVM_TOOLS, scripts/paths.sh) and verified against the SHA-256 recorded in
#   tools/tailwind.sha256 on first download (trust on first use; commit that file).
# - Output: crates/tapkvm-server/web/app.css — COMMITTED, so `cargo build` never
#   needs this script, the network, or the binary. Only run it when you change
#   classes in the HTML/JS.
# - Alpine.js is NOT used (DECISIONS.md D25); `--fetch-alpine` exists only in
#   case that decision is ever revisited.
set -euo pipefail
case "${1:-}" in
  -h|--help) sed -n '2,18p' "$0"; exit 0 ;;
  ""|--watch|--fetch|--fetch-alpine|--check) ;;
  *) echo "unknown option $1 (see --help)" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
# sha256sum on Linux, shasum on macOS.
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

TAILWIND_VERSION="v4.3.5"
ALPINE_VERSION="3.17.6"
WEB=crates/tapkvm-server/web

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  ASSET=tailwindcss-linux-x64 ;;
  Linux-aarch64) ASSET=tailwindcss-linux-arm64 ;;
  Darwin-arm64)  ASSET=tailwindcss-macos-arm64 ;;
  Darwin-x86_64) ASSET=tailwindcss-macos-x64 ;;
  *) echo "unsupported build host $(uname -s)-$(uname -m); use Linux/macOS" >&2; exit 1 ;;
esac

mkdir -p "$TAPKVM_TOOLS"
BIN="$TAPKVM_TOOLS/tailwindcss-$TAILWIND_VERSION-$ASSET"
SUMS=tools/tailwind.sha256
if [ ! -x "$BIN" ]; then
  echo "downloading Tailwind CSS $TAILWIND_VERSION ($ASSET)..."
  curl -fL --proto '=https' -o "$BIN.part" \
    "https://github.com/tailwindlabs/tailwindcss/releases/download/$TAILWIND_VERSION/$ASSET"
  mv "$BIN.part" "$BIN"
  chmod +x "$BIN"
fi
SUM="$(sha256 "$BIN" | cut -d' ' -f1)"
if grep -q " $(basename "$BIN")$" "$SUMS" 2>/dev/null; then
  grep " $(basename "$BIN")$" "$SUMS" | cut -d' ' -f1 | grep -qx "$SUM" \
    || { echo "checksum mismatch for $BIN — refusing to run it" >&2; exit 1; }
else
  echo "$SUM $(basename "$BIN")" >> "$SUMS"
  echo "recorded checksum in $SUMS (commit it)"
fi

# --fetch: only download + verify the CLI (used by scripts/bootstrap.sh).
if [ "${1:-}" = "--fetch" ]; then
  echo "Tailwind CSS $TAILWIND_VERSION ready: $BIN"
  exit 0
fi

if [ "${1:-}" = "--fetch-alpine" ]; then
  mkdir -p "$WEB/vendor"
  curl -fL --proto '=https' -o "$WEB/vendor/alpine.min.js" \
    "https://cdn.jsdelivr.net/npm/alpinejs@$ALPINE_VERSION/dist/cdn.min.js"
  sha256 "$WEB/vendor/alpine.min.js" | sed "s|$WEB/vendor/||" > "$WEB/vendor/alpine.min.js.sha256"
  echo "Alpine.js $ALPINE_VERSION saved to $WEB/vendor/ (commit it)"
  exit 0
fi

if [ "${1:-}" = "--check" ]; then
  out=$(mktemp "${TMPDIR:-/tmp}/tapkvm-app.XXXXXX.css")
  "$BIN" -i "$WEB/src/app.css" -o "$out" --minify 2>/dev/null
  if cmp -s "$out" "$WEB/app.css"; then rm -f "$out"; echo "ok"; exit 0; fi
  rm -f "$out"
  echo "app.css is out of date: run scripts/build-css.sh and commit crates/tapkvm-server/web/app.css" >&2
  exit 1
fi

ARGS=(-i "$WEB/src/app.css" -o "$WEB/app.css" --minify)
[ "${1:-}" = "--watch" ] && ARGS+=(--watch)
"$BIN" "${ARGS[@]}"
echo "wrote $WEB/app.css ($(wc -c < "$WEB/app.css") bytes)"
