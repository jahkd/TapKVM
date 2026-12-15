#!/usr/bin/env bash
# The macOS files of a release, under the names the release lists, from the
# sets scripts/build-macos.sh made in dist/prod/bin/macos-*/:
#
#   scripts/macos-release-files.sh OUTDIR
#
# For each set (apple-silicon, intel, universal), OUTDIR gets:
#   TapKVM-<version>-macos-<set>.dmg            the viewer app
#   tapkvm-client-<version>-macos-<set>.tar.gz  tapkvm-client,
#       tapkvm-client-headless and tapkvm-server (when built), LICENSE,
#       THIRD_PARTY_NOTICES.md
# CI's macOS job runs it; so does a Mac when the macOS files of a release are
# built there (docs/RELEASING.md). Runs with the bash macOS comes with (3.2).
set -euo pipefail
cd "$(dirname "$0")/.."
[ $# -eq 1 ] || { echo "usage: scripts/macos-release-files.sh OUTDIR" >&2; exit 2; }
out=$1
v=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ -n "$v" ] || { echo "error: no version in Cargo.toml" >&2; exit 1; }
mkdir -p "$out"
found=0
for d in dist/prod/bin/macos-*/; do
  [ -d "$d" ] || continue
  d=${d%/}; n=${d##*/macos-}
  [ -f "$d/TapKVM-$v.dmg" ] || { echo "error: $d has no TapKVM-$v.dmg (run scripts/build-macos.sh)" >&2; exit 1; }
  cp "$d/TapKVM-$v.dmg" "$out/TapKVM-$v-macos-$n.dmg"
  bins=""
  for b in tapkvm-client tapkvm-client-headless tapkvm-server; do
    if [ -e "$d/$b" ]; then bins="$bins $b"; fi
  done
  [ -n "$bins" ] || { echo "error: $d has no programs" >&2; exit 1; }
  # shellcheck disable=SC2086  # $bins: the program names, split on purpose (no arrays: bash 3.2 with set -u)
  tar -czf "$out/tapkvm-client-$v-macos-$n.tar.gz" -C "$d" $bins -C "$PWD" LICENSE THIRD_PARTY_NOTICES.md
  found=$((found + 1))
done
[ "$found" -gt 0 ] || { echo "error: no dist/prod/bin/macos-* sets (run scripts/build-macos.sh)" >&2; exit 1; }
ls -l "$out"
