#!/usr/bin/env bash
# Tests of scripts/lib/version.sh in a throwaway tree: each part has its own version (D190).
set -euo pipefail
cd "$(dirname "$0")/../.."
SRC=$PWD; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
n=0
fail() { echo "version test failed: $*" >&2; exit 1; }
is() { if [ "$2" = "$3" ]; then n=$((n + 1)); else fail "$1: got '$2', expected '$3'"; fi; }
refuses() { local what=$1; shift; if "$@" >/dev/null 2>&1; then fail "$what was accepted"; else n=$((n + 1)); fi; }
tree() {   # tree SERVER CLIENT ANDROID [IOS]
  rm -rf "$T/r"; mkdir -p "$T/r/scripts/lib" "$T/r/crates/tapkvm-server" "$T/r/crates/tapkvm-client" "$T/r/android" "$T/r/ios"
  cp "$SRC/scripts/lib/version.sh" "$T/r/scripts/lib/"
  printf '[workspace.package]\nversion = "1.3.0"\n' > "$T/r/Cargo.toml"
  # A dependency's version line must not be read as the version of the part.
  printf '[package]\nname = "tapkvm-server"\nversion = "%s"\n\n[dependencies.x]\nversion = "9.9.9"\n' "$1" > "$T/r/crates/tapkvm-server/Cargo.toml"
  printf '[package]\nname = "tapkvm-client"\nversion = "%s"\n' "$2" > "$T/r/crates/tapkvm-client/Cargo.toml"
  printf '[package]\nname = "tapkvm-android"\nversion = "%s"\n' "$3" > "$T/r/android/Cargo.toml"
  printf '[package]\nname = "tapkvm-ios"\nversion = "%s"\n' "${4:-$3}" > "$T/r/ios/Cargo.toml"
}
V="$T/r/scripts/lib/version.sh"
tree 1.3.1 1.4.0 1.4.0
is "server" "$(bash "$V" server)" 1.3.1
is "client" "$(bash "$V" client)" 1.4.0
is "from another folder" "$(cd / && bash "$V" client)" 1.4.0
refuses "an unknown part" bash "$V" android
refuses "no part" bash "$V"
tree 1.3.1 1.4.0 1.4.1
refuses "a desktop client and an Android app with different versions" bash "$V" client
is "the server does not depend on that" "$(bash "$V" server)" 1.3.1
tree 1.3.1 1.4.0 1.4.0 1.4.1
refuses "an iOS app with a different version" bash "$V" client
tree "" 1.4.0 1.4.0
refuses "a server with no version" bash "$V" server
echo "version script: $n checks passed"
