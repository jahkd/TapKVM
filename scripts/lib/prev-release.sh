#!/usr/bin/env bash
# The previous release of a part: the newest release lower than the build's own
# version (D152, D190). The upgrade tests start from it: CI with the repository's
# releases, scripts/test-distros.sh with its dist/release folders.
#   printf '%s\n' v1.3.0 client-v1.4.0 server-v1.3.1 | scripts/lib/prev-release.sh server 1.3.1   # → v1.3.0
# Reads one name per line: a tag (server-v1.3.1, client-v1.4.0, or the joint v1.3.0)
# or a folder (the same without the v); anything else (a snapshot, a release
# candidate, the other part) is left out. Prints the name as it was read, or
# nothing when no release is older: then there is nothing to upgrade from.
set -euo pipefail
usage="usage: prev-release.sh server|client VERSION < names"
P=${1:?$usage}; V=${2:?$usage}
case "$P" in server|client) ;; *) echo "$usage" >&2; exit 2 ;; esac
sed -nE "s/^(($P-)?v?([0-9]+\\.[0-9]+\\.[0-9]+))\$/\\3 \\1/p" \
  | while read -r x name; do
      if [ "$x" != "$V" ] && [ "$(printf '%s\n%s\n' "$x" "$V" | sort -V | head -1)" = "$x" ]; then echo "$x $name"; fi
    done | sort -V | tail -1 | cut -d' ' -f2
