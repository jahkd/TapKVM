#!/usr/bin/env bash
# The version of one part (D190): the server and the clients have their own.
#   scripts/lib/version.sh server   # crates/tapkvm-server/Cargo.toml (also the firmware)
#   scripts/lib/version.sh client   # crates/tapkvm-client/Cargo.toml, android/Cargo.toml and ios/Cargo.toml
# The desktop client, the Android app and the iOS app are released together, so their versions must be equal.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
of() {
  local v; v=$(sed -n '/^\[package\]/,/^\[[^p]/ s/^version = "\(.*\)"/\1/p' "$1")
  [ -n "$v" ] || { echo "error: $1 has no version of its own" >&2; exit 1; }
  echo "$v"
}
case "${1:-}" in
  server) of crates/tapkvm-server/Cargo.toml ;;
  client)
    c=$(of crates/tapkvm-client/Cargo.toml); a=$(of android/Cargo.toml); i=$(of ios/Cargo.toml)
    [ "$c" = "$a" ] || { echo "error: the desktop client is $c and the Android app is $a: they must be equal" >&2; exit 1; }
    [ "$c" = "$i" ] || { echo "error: the desktop client is $c and the iOS app is $i: they must be equal" >&2; exit 1; }
    echo "$c" ;;
  *) echo "usage: scripts/lib/version.sh server|client" >&2; exit 2 ;;
esac
