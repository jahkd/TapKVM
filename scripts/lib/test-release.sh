#!/usr/bin/env bash
# Test of scripts/release.sh's folder name for a snapshot (D142), in a
# throwaway git repository. The folder is made beforehand, so the script stops
# at "exists already" and names it, before any build. Cases:
#  a) clean tree: <version>-snapshot.<commit> (this once ended the script with
#     no message: a failing $( … && … ) under set -e)
#  b) a changed file: <version>-snapshot.<commit>.dirty
#  c) a release build of an untagged HEAD is refused with what to do
#  d) a release build of a tagged HEAD reaches the binaries: with --skip-build
#     and none built it names the missing one (1.0.14's first real build
#     ended at "dist_bin: command not found": the build path never loaded
#     scripts/lib/dist.sh, only snapshot-free code paths did)
#  e) scripts/macos-release-files.sh (CI's macOS job, and a Mac for 1.0.15)
#     names each set's disk image and command-line tarball as the release
#     lists them, with the license files, and stops when a set has no image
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

# d) tagged: cargo and the toolchain are stubs, the key a placeholder.
mkdir -p scripts/lib bin
cp "$REPO/scripts/lib/dist.sh" scripts/lib/
: > scripts/rust-env.sh
printf '#!/bin/sh\nexit 0\n' > bin/cargo; chmod +x bin/cargo
echo bin/ >> .git/info/exclude
: > "$T/key"
g add -A && g commit -qm d && g tag v9.8.7
out=$(PATH="$PWD/bin:$PATH" TAPKVM_RELEASE_KEY="$T/key" bash scripts/release.sh build --skip-build x86_64-unknown-linux-musl 2>&1) \
  && fail "d) a build with no binaries must stop"
grep -q "command not found" <<<"$out" && fail "d) a helper is missing on the build path: $out"
grep -q "tapkvm-server missing" <<<"$out" || fail "d) $out"
ok

# e) Three sets as build-macos.sh leaves them; the Intel one without a server.
mkdir -p "$T/m/scripts" && cd "$T/m"
cp "$REPO/scripts/macos-release-files.sh" scripts/
printf '[workspace.package]\nversion = "9.8.7"\n' > Cargo.toml
echo license > LICENSE; echo notices > THIRD_PARTY_NOTICES.md
for set in apple-silicon intel universal; do
  d=dist/prod/bin/macos-$set; mkdir -p "$d/TapKVM.app"
  echo "dmg $set" > "$d/TapKVM-9.8.7.dmg"
  for b in tapkvm-client tapkvm-client-headless tapkvm-server; do echo "$b $set" > "$d/$b"; done
done
rm dist/prod/bin/macos-intel/tapkvm-server
out=$(bash scripts/macos-release-files.sh "$T/m/out" 2>&1) || fail "e) $out"
for set in apple-silicon intel universal; do
  [ "$(cat "out/TapKVM-9.8.7-macos-$set.dmg")" = "dmg $set" ] || fail "e) $set: disk image"
  got=$(tar -tzf "out/tapkvm-client-9.8.7-macos-$set.tar.gz" | LC_ALL=C sort | tr '\n' ' ')
  want="LICENSE THIRD_PARTY_NOTICES.md tapkvm-client tapkvm-client-headless tapkvm-server "
  [ "$set" = intel ] && want="LICENSE THIRD_PARTY_NOTICES.md tapkvm-client tapkvm-client-headless "
  [ "$got" = "$want" ] || fail "e) $set: tarball holds $got"
done
[ "$(find out -type f | wc -l | tr -d ' ')" = 6 ] || fail "e) six files expected: $(ls out)"
rm dist/prod/bin/macos-intel/TapKVM-9.8.7.dmg
out=$(bash scripts/macos-release-files.sh "$T/m/out2" 2>&1) && fail "e) a set without its disk image must stop"
grep -q "macos-intel" <<<"$out" || fail "e) the set without an image is named: $out"
ok

echo "release script tests: $n passed"
