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
#     names each set's disk image as the release lists it, makes nothing else
#     (no command-line tarball: the client is a window program, D144), and
#     stops when a set has no image
#  f) scripts/lib/macos-dmg.sh: a macOS whose 'diskutil image create from'
#     takes no --volumeName (macos-15-arm64, CI run 49968669595: exit 64 after
#     the whole build) is found before the build, a macOS that takes it is
#     accepted, and the disk image is made with the volume name; a fake
#     diskutil stands in for macOS's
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

# e) The set build-macos.sh leaves, with a server (--with-server); no other set (D147).
mkdir -p "$T/m/scripts" && cd "$T/m"
cp "$REPO/scripts/macos-release-files.sh" scripts/
printf '[workspace.package]\nversion = "9.8.7"\n' > Cargo.toml
echo license > LICENSE; echo notices > THIRD_PARTY_NOTICES.md
d=dist/prod/bin/macos-apple-silicon; mkdir -p "$d/TapKVM.app"
echo "dmg apple-silicon" > "$d/TapKVM-9.8.7.dmg"
echo "tapkvm-client apple-silicon" > "$d/tapkvm-client"
echo server > "$d/tapkvm-server"
out=$(bash scripts/macos-release-files.sh "$T/m/out" 2>&1) || fail "e) $out"
[ "$(cat out/TapKVM-9.8.7-macos-apple-silicon.dmg)" = "dmg apple-silicon" ] || fail "e) apple-silicon: disk image"
[ "$(find out -type f | wc -l | tr -d ' ')" = 1 ] || fail "e) the disk image only: $(find out -type f | tr '\n' ' ')"
# An Intel or universal set (as before D147) is refused, not released.
for set in intel universal; do
  mkdir -p "dist/prod/bin/macos-$set"; echo "dmg $set" > "dist/prod/bin/macos-$set/TapKVM-9.8.7.dmg"
  out=$(bash scripts/macos-release-files.sh "$T/m/out-$set" 2>&1) && fail "e) a macos-$set set must stop"
  grep -q "macos-$set: macOS is built for Apple Silicon only" <<<"$out" || fail "e) macos-$set is named: $out"
  rm -r "dist/prod/bin/macos-$set"
done
rm "$d/TapKVM-9.8.7.dmg"
out=$(bash scripts/macos-release-files.sh "$T/m/out2" 2>&1) && fail "e) a set without its disk image must stop"
grep -q "macos-apple-silicon has no" <<<"$out" || fail "e) the set without an image is named: $out"
ok

# f) The disk image tool, with a fake diskutil (on Linux; the real one only on a Mac).
mkdir -p "$T/f/bin" "$T/f/stage"; echo app > "$T/f/stage/TapKVM.app"
fake() { # fake old|new: macOS 15's diskutil (no --volumeName for 'create from'), or a newer one
  cat > "$T/f/bin/diskutil" <<FAKE
#!/usr/bin/env bash
[ "\$1 \$2 \$3" = "image create from" ] || exit 1
shift 3
[ "\${1:-}" = --help ] && { echo "Usage: diskutil image create from [--format <format>] <source> <destination>"; exit 0; }
vol=""
while [ \$# -gt 2 ]; do
  case "\$1" in
    --format) shift 2 ;;
    --volumeName) [ "$1" = new ] || { echo "Error: Unknown option '--volumeName'" >&2; exit 64; }; vol=\$2; shift 2 ;;
    *) echo "Error: Unknown option '\$1'" >&2; exit 64 ;;
  esac
done
[ -d "\$1" ] || exit 1
echo "volume=\$vol" > "\$2"
FAKE
  chmod +x "$T/f/bin/diskutil"
}
dmg() { PATH="$T/f/bin:$PATH" bash -c 'source "$1"; shift; "$@"' _ "$REPO/scripts/lib/macos-dmg.sh" "$@"; }
[ -f "$REPO/scripts/lib/macos-dmg.sh" ] || fail "f) no scripts/lib/macos-dmg.sh"
fake old
out=$(dmg dmg_check 2>&1) && fail "f) a diskutil without --volumeName for 'create from' passed the check: $out"
grep -q "volumeName" <<<"$out" || fail "f) the refusal does not name what is missing: $out"
fake new
out=$(dmg dmg_check 2>&1) || fail "f) a diskutil that takes --volumeName was refused: $out"
dmg dmg_make "$T/f/stage" "$T/f/TapKVM-9.8.7.dmg" "TapKVM 9.8.7" >/dev/null 2>&1 || fail "f) dmg_make failed"
[ "$(cat "$T/f/TapKVM-9.8.7.dmg")" = "volume=TapKVM 9.8.7" ] || fail "f) the disk image's volume is not named: $(cat "$T/f/TapKVM-9.8.7.dmg")"
grep -q 'dmg_check' "$REPO/scripts/build-macos.sh" || fail "f) build-macos.sh does not check the disk image tool before building"
grep -q 'dmg_make' "$REPO/scripts/package.sh" || fail "f) package.sh does not make the disk image with dmg_make"
ok

# g) bump and the docs (1.0.18's release commit still said 1.0.17 in README.md
#    and HANDOVER.md; only the pre-push gate saw it, after commit and tag).
#    README's bold "**X**" marks follow the bump; any other stale line stops it
#    before the commit, changes kept, with the way on named. The docs check is a
#    stub: it reports a line while HANDOVER.md still says 9.8.7.
mkdir -p "$T/b" && cd "$T/b"
mkdir -p scripts/lib bin deploy/update-keys crates/a xtask android firmware/tapkvm-hid-bridge docs
cp "$REPO/scripts/release.sh" scripts/; cp "$REPO/scripts/lib/dist.sh" scripts/lib/
: > scripts/rust-env.sh
printf '#!/bin/sh\nexit 0\n' > bin/cargo; chmod +x bin/cargo
cat > scripts/lib/check-docs.sh <<'STUB'
#!/bin/sh
v=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
bad=$(grep -n "9\.8\.7" README.md docs/HANDOVER.md 2>/dev/null)
[ "$v" = 9.8.7 ] || [ -z "$bad" ] || { echo "$bad" | sed 's/$/ (says 9.8.7)/'; exit 1; }
STUB
printf '[workspace.package]\nversion = "9.8.7"\n' > Cargo.toml
: > Cargo.lock; echo k > deploy/update-keys/k.pub
for f in crates/a/Cargo.toml xtask/Cargo.toml android/Cargo.toml firmware/tapkvm-hid-bridge/Cargo.toml; do printf '[package]\nversion = "9.8.7"\n' > "$f"; done
: > firmware/tapkvm-hid-bridge/Cargo.lock
printf '# Changelog\n\n## [Unreleased]\n\n- a change\n\n## [9.8.7] - 2026-01-01\n' > CHANGELOG.md
printf 'Version **9.8.7**.\n| Server | version **9.8.7** |\n' > README.md
printf 'release 9.8.7 is out\n' > docs/HANDOVER.md
g init -q . && echo bin/ > .git/info/exclude && g add -A && g commit -qm init
before=$(git rev-parse HEAD)
bump() { GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid \
  GIT_CONFIG_COUNT=2 GIT_CONFIG_KEY_0=commit.gpgsign GIT_CONFIG_VALUE_0=false GIT_CONFIG_KEY_1=tag.gpgsign GIT_CONFIG_VALUE_1=false \
  PATH="$PWD/bin:$PATH" TAPKVM_RELEASE_KEY="$T/key" bash scripts/release.sh "$@" 2>&1; }
out=$(bump bump 9.8.8) && fail "g) bump committed while HANDOVER.md names the old version: $out"
grep -q "docs/HANDOVER.md:1" <<<"$out" || fail "g) the stale line is not named: $out"
grep -q "README.md" <<<"$out" && fail "g) README's bold version marks were not updated: $out"
grep -q 'release.sh tag' <<<"$out" || fail "g) the way on is not named: $out"
[ "$(git rev-parse HEAD)" = "$before" ] || fail "g) a commit was made"
git rev-parse -q --verify refs/tags/v9.8.8 >/dev/null && fail "g) a tag was made"
grep -q '"9.8.8"' Cargo.toml || fail "g) the bump's changes were not kept"
printf 'release 9.8.8 is out\n' > docs/HANDOVER.md
GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=commit.gpgsign GIT_CONFIG_VALUE_0=false g commit -qam "Release 9.8.8"
out=$(bump tag) || fail "g) tag after the fix failed: $out"
git rev-parse -q --verify refs/tags/v9.8.8 >/dev/null || fail "g) no tag after the fix: $out"
ok

# h) `verify` checks the versions of the release's own programs (D160: GitHub
#    builds them), not this PC's dist/prod builds. 1.0.18's draft verified
#    fine and then failed on dist/prod/bin saying 1.0.17. A release folder with
#    a client tarball and a server .deb whose programs say V passes; one whose
#    client says another version is named.
cd "$REPO"
V=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
H=$(uname -m); case "$H" in x86_64) DA=amd64 ;; aarch64) DA=arm64 ;; *) DA=$H ;; esac
mkrel() {   # mkrel DIR CLIENT_VERSION
  local d=$1 cv=$2 w="$T/h-work"
  rm -rf "$d" "$w"; mkdir -p "$d" "$w/tapkvm-client-$V-linux-$H" "$w/deb/DEBIAN" "$w/deb/usr/bin" "$w/deb/usr/share/doc/tapkvm-server"
  printf '#!/bin/sh\necho "tapkvm-client %s"\n' "$cv" > "$w/tapkvm-client-$V-linux-$H/tapkvm-client"
  printf '#!/bin/sh\necho "tapkvm-server %s"\n' "$V" > "$w/deb/usr/bin/tapkvm-server"
  chmod 755 "$w/tapkvm-client-$V-linux-$H/tapkvm-client" "$w/deb/usr/bin/tapkvm-server"
  for x in LICENSE THIRD_PARTY_NOTICES.md; do echo x > "$w/tapkvm-client-$V-linux-$H/$x"; echo x > "$w/deb/usr/share/doc/tapkvm-server/$x"; done
  tar -czf "$d/tapkvm-client-$V-linux-$H.tar.gz" -C "$w" "tapkvm-client-$V-linux-$H"
  printf 'Package: tapkvm-server\nVersion: %s\nArchitecture: %s\nMaintainer: t <t@example.invalid>\nDescription: t\n' "$V" "$DA" > "$w/deb/DEBIAN/control"
  dpkg-deb --root-owner-group -b "$w/deb" "$d/tapkvm-server_${V}_$DA.deb" >/dev/null
  printf '{"version":"%s"}\n' "$V" > "$d/RELEASE.json"
}
if command -v dpkg-deb >/dev/null; then
  mkrel "$T/h-good" "$V"
  out=$(scripts/lib/check-versions.sh --release "$T/h-good" 2>&1) || fail "h) a release whose programs say $V failed: $out"
  mkrel "$T/h-bad" 0.0.1
  out=$(scripts/lib/check-versions.sh --release "$T/h-bad" 2>&1) && fail "h) a client that says 0.0.1 passed: $out"
  grep -q "tapkvm-client-$V-linux-$H.tar.gz.*says 0.0.1" <<<"$out" || fail "h) the release's own client is not what was checked: $out"
  ok
fi

echo "release script tests: $n passed"
