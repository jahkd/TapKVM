#!/usr/bin/env bash
# Vendor every crate source into vendor/ so the project builds with no network
# and no crates.io, today or in 20 years (docs/DECISIONS.md D35, docs/BUILD.md).
#
#   scripts/vendor.sh            # writes vendor/ and adds a section to .cargo/config.toml
#   cargo build --offline        # now works without internet
#   scripts/vendor.sh --archive  # also packs tapkvm-src-vendored-<version>.tar.gz
#
# Keep the archive (plus `docker save tapkvm-dev:1.100.1`) with each release.
set -euo pipefail
case "${1:-}" in
  -h|--help) sed -n '2,9p' "$0"; exit 0 ;;
  ""|--archive) ;;
  *) echo "unknown option $1 (see --help)" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."
mkdir -p .cargo
# .cargo/config.toml is tracked (it holds the `cargo xtask` alias): keep that
# part and append the vendored-sources section. `git checkout .cargo/config.toml`
# undoes it. Cargo reads that file in firmware/ too, so the crates of the firmware are
# also in vendor/ (D202).
ALIAS=$(git show HEAD:.cargo/config.toml 2>/dev/null || sed '/^# --- vendored sources/,$d' .cargo/config.toml)
{ printf '%s\n\n# --- vendored sources (scripts/vendor.sh) ---\n' "$ALIAS"; cargo vendor --locked --versioned-dirs --sync firmware/tapkvm-hid-bridge/Cargo.toml --sync firmware/tapkvm-hid-starter/Cargo.toml vendor; } > .cargo/config.toml.new
mv .cargo/config.toml.new .cargo/config.toml
echo "vendored $(find vendor -mindepth 1 -maxdepth 1 -type d | wc -l) crates into vendor/ ($(du -sh vendor | cut -f1)); .cargo/config.toml points cargo at it"
if [ "${1:-}" = "--archive" ]; then
  V=$(scripts/lib/version.sh server)
  tar --exclude=target --exclude='target-*' --exclude=.rust --exclude=dist --exclude=node_modules \
      -czf "tapkvm-src-vendored-$V.tar.gz" .
  echo "wrote tapkvm-src-vendored-$V.tar.gz"
fi
