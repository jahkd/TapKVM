#!/usr/bin/env bash
# Test of scripts/release.sh's folder name for a snapshot (D142), in a
# throwaway git repository. The folder is made beforehand, so the script stops
# at "exists already" and names it, before any build. Cases:
#  a) clean tree: <version>-snapshot.<commit> (this once ended the script with
#     no message: a failing $( … && … ) under set -e)
#  b) a changed file: <version>-snapshot.<commit>.dirty
#  c) a release build of an untagged HEAD is refused with what to do
set -euo pipefail
cd "$(dirname "$0")/../.."
REPO=$PWD
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }

mkdir -p "$T/r/scripts"
cp "$REPO/scripts/release.sh" "$T/r/scripts/"
cd "$T/r"
printf '[workspace.package]\nversion = "9.8.7"\n' > Cargo.toml
g() { git -c user.name=t -c user.email=t@example.invalid "$@"; }
g init -q . && g add -A && g commit -qm init
c=$(git rev-parse --short=12 HEAD)
echo dist/ > .git/info/exclude

mkdir -p "dist/release/9.8.7-snapshot.$c"
out=$(bash scripts/release.sh build --snapshot 2>&1) && fail "a) should stop at the existing folder"
grep -q "dist/release/9.8.7-snapshot.$c exists already" <<<"$out" || fail "a) clean tree: $out"
ok

echo changed >> Cargo.toml
mkdir -p "dist/release/9.8.7-snapshot.$c.dirty"
out=$(bash scripts/release.sh build --snapshot 2>&1) && fail "b) should stop at the existing folder"
grep -q "dist/release/9.8.7-snapshot.$c.dirty exists already" <<<"$out" || fail "b) changed tree: $out"
ok

g checkout -q Cargo.toml
out=$(bash scripts/release.sh build 2>&1) && fail "c) an untagged release build must be refused"
grep -q "HEAD is not tagged v9.8.7" <<<"$out" || fail "c) $out"
ok

echo "release script tests: $n passed"
