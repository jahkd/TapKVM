#!/usr/bin/env bash
# The previous release of a build: the newest release version lower than the
# build's own (D152). The upgrade tests start from it: CI with the repository's
# tags, scripts/test-distros.sh with its dist/release folders.
#   printf '%s\n' v1.0.16 v1.0.17 | scripts/lib/prev-release.sh 1.0.17   # → 1.0.16
#   git tag -l 'v*' | scripts/lib/prev-release.sh 1.0.18                  # → 1.0.17
# Reads one name per line: X.Y.Z or vX.Y.Z; anything else (a snapshot, a
# release candidate) is not a release and is left out. Prints the version
# without the v, or nothing when no release is older: then there is nothing
# to upgrade from (main between a release and the next version bump, D149
# keeps only the newest release).
set -euo pipefail
V=${1:?usage: prev-release.sh VERSION < versions}
sed -n 's/^v\{0,1\}\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)$/\1/p' \
  | while read -r x; do
      if [ "$x" != "$V" ] && [ "$(printf '%s\n%s\n' "$x" "$V" | sort -V | head -1)" = "$x" ]; then echo "$x"; fi
    done | sort -V | tail -1
