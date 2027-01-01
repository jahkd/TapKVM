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
#  n) a server release has the keyboard-bridge firmware for both boards (D202), of its own
#     version and checked, and RELEASE.json names them
#  g) bump, h) verify, i) publish, l) joint and m) tag: see there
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

# parts DIR: a tree whose server is 9.8.7 and whose clients are 5.4.3 (D190).
parts() {
  mkdir -p "$1"/scripts/lib "$1"/crates/tapkvm-{server,client,pkg} "$1"/{android,ios,xtask}
  cp "$REPO/scripts/lib/version.sh" "$1/scripts/lib/"
  printf '[workspace.package]\nversion = "1.3.0"\n' > "$1/Cargo.toml"
  printf '[package]\nname = "tapkvm-server"\nversion = "9.8.7"\n' > "$1/crates/tapkvm-server/Cargo.toml"
  printf '[package]\nname = "tapkvm-client"\nversion = "5.4.3"\n' > "$1/crates/tapkvm-client/Cargo.toml"
  printf '[package]\nname = "tapkvm-android"\nversion = "5.4.3"\n' > "$1/android/Cargo.toml"
  printf '[package]\nname = "tapkvm-ios"\nversion = "5.4.3"\n' > "$1/ios/Cargo.toml"
  printf '[package]\nname = "tapkvm-pkg"\nversion.workspace = true\n' > "$1/crates/tapkvm-pkg/Cargo.toml"
}
parts "$T/r"
cp "$REPO/scripts/release.sh" "$T/r/scripts/"
cd "$T/r"
g() { git -c user.name=t -c user.email=t@example.invalid "$@"; }
g init -q . && g add -A && g commit -qm init
c=$(git rev-parse --short=12 HEAD)
echo dist/ > .git/info/exclude

mkdir -p "dist/release/server-9.8.7-snapshot.$c"
out=$(bash scripts/release.sh build server --snapshot 2>&1) && fail "a) should stop at the existing folder"
grep -q "dist/release/server-9.8.7-snapshot.$c exists already" <<<"$out" || fail "a) clean tree: $out"
ok

echo changed >> Cargo.toml
mkdir -p "dist/release/server-9.8.7-snapshot.$c.dirty"
out=$(bash scripts/release.sh build server --snapshot 2>&1) && fail "b) should stop at the existing folder"
grep -q "dist/release/server-9.8.7-snapshot.$c.dirty exists already" <<<"$out" || fail "b) changed tree: $out"
ok

g checkout -q Cargo.toml
out=$(bash scripts/release.sh build server 2>&1) && fail "c) an untagged release build must be refused"
grep -q "HEAD is not tagged server-v9.8.7" <<<"$out" || fail "c) $out"
out=$(bash scripts/release.sh build client 2>&1) && fail "c) an untagged client release must be refused"
grep -q "HEAD is not tagged client-v5.4.3" <<<"$out" || fail "c) the client: $out"
for a in "build" "build --snapshot" "bump 9.9.9" "tag" "publish" "build android"; do
  # shellcheck disable=SC2086  # the arguments, one per word
  out=$(bash scripts/release.sh $a 2>&1) && fail "c) '$a' names no part and was accepted"
  grep -q "server or client" <<<"$out" || fail "c) '$a' does not ask for the part: $out"
done
ok

# d) tagged: cargo and the toolchain are stubs, the key a placeholder.
mkdir -p scripts/lib bin
cp "$REPO/scripts/lib/dist.sh" scripts/lib/
: > scripts/rust-env.sh
printf '#!/bin/sh\nexit 0\n' > bin/cargo; chmod +x bin/cargo
echo bin/ >> .git/info/exclude
: > "$T/key"
g add -A && g commit -qm d && g tag server-v9.8.7 && g tag client-v5.4.3
out=$(PATH="$PWD/bin:$PATH" TAPKVM_RELEASE_KEY="$T/key" bash scripts/release.sh build server --skip-build x86_64-unknown-linux-musl 2>&1) \
  && fail "d) a build with no binaries must stop"
grep -q "command not found" <<<"$out" && fail "d) a helper is missing on the build path: $out"
grep -q "tapkvm-server missing" <<<"$out" || fail "d) $out"
out=$(PATH="$PWD/bin:$PATH" TAPKVM_RELEASE_KEY="$T/key" bash scripts/release.sh build client --skip-build 2>&1) && fail "d) a client build with no binaries must stop"
grep -q "command not found" <<<"$out" && fail "d) the client: a helper is missing on the build path: $out"
grep -q "tapkvm-client.*missing" <<<"$out" || fail "d) the client: $out"
rm -rf dist/release/client-5.4.3 dist/release/server-9.8.7
# Client binaries of another version are never packaged, whatever the server's version.
for p in windows-x64 windows-arm64 linux-x86_64 linux-aarch64 linux-armv7; do
  mkdir -p "dist/prod/bin/$p"; : > "dist/prod/bin/$p/tapkvm-client"; : > "dist/prod/bin/$p/tapkvm-client-compat"; : > "dist/prod/bin/$p/tapkvm-client.exe"
  printf 'prod\nfeatures=\nversion=5.4.3\nclient_version=5.4.2\n' > "dist/prod/bin/$p/VARIANT"
done
out=$(PATH="$PWD/bin:$PATH" TAPKVM_RELEASE_KEY="$T/key" bash scripts/release.sh build client --skip-build 2>&1) && fail "d) old clients were packaged"
grep -q "built for version '5.4.2', not 5.4.3" <<<"$out" || fail "d) the old client is not named: $out"
rm -rf dist
ok

# n) The firmware (D202). The stand-in for cargo refuses a UF2 file that says "bad".
cat > bin/cargo <<'STUB'
#!/bin/sh
[ "$2 $3 $4" = "uf2 check --signed" ] || exit 0
shift 4
for f in "$@"; do ! grep -q bad "$f" || { echo "$f: wrong family for this chip" >&2; exit 1; }; done
STUB
printf '#!/bin/sh\nexit 0\n' > scripts/package.sh
printf '#!/bin/sh\nexit 0\n' > scripts/lib/check-versions.sh
chmod +x scripts/package.sh scripts/lib/check-versions.sh
mkdir -p docs; echo guide > docs/PLATFORMS.md
printf '## [9.8.7]\n- x\n' > CHANGELOG-server.md
g add -A && g commit -qm n && g tag -f server-v9.8.7 >/dev/null
b=dist/prod/bin/linux-x86_64; mkdir -p "$b"; printf 'prod\nfeatures=\nversion=9.8.7\n' > "$b/VARIANT"
printf '#!/bin/sh\necho "tapkvm-server 9.8.7"\n' > "$b/tapkvm-server"; chmod +x "$b/tapkvm-server"
srv() { rm -rf dist/release/server-9.8.7; PATH="$PWD/bin:$PATH" TAPKVM_RELEASE_KEY="$T/key" bash scripts/release.sh build server --skip-build x86_64-unknown-linux-musl 2>&1; }
w=dist/prod/firmware; mkdir -p "$w"
out=$(srv) && fail "n) a server release without the firmware was made"
grep -q "tapkvm-hid-bridge-9.8.7-pico.uf2 is missing" <<<"$out" || fail "n) the missing firmware is not named: $out"
echo one > "$w/tapkvm-hid-bridge-9.8.7-pico.uf2"; echo two > "$w/tapkvm-hid-bridge-9.8.6-pico2.uf2"
out=$(srv) && fail "n) the firmware of another version was taken"
grep -q "tapkvm-hid-bridge-9.8.7-pico2.uf2 is missing" <<<"$out" || fail "n) the old firmware: $out"
echo bad > "$w/tapkvm-hid-bridge-9.8.7-pico2.uf2"
echo licences > "$w/tapkvm-hid-bridge-9.8.7-licenses.txt"; echo "// Version 9.8.7." > "$w/tapkvm-hid-bridge-9.8.7-arduino.ino"
out=$(srv) && fail "n) a firmware file that fails its check was released"
grep -q "wrong family" <<<"$out" || fail "n) the bad firmware is not named: $out"
echo two > "$w/tapkvm-hid-bridge-9.8.7-pico2.uf2"; rm "$w/tapkvm-hid-bridge-9.8.7-licenses.txt"
out=$(srv) && fail "n) a server release without the licences of the firmware was made"
grep -q "tapkvm-hid-bridge-9.8.7-licenses.txt is missing" <<<"$out" || fail "n) the missing licences are not named: $out"
echo licences > "$w/tapkvm-hid-bridge-9.8.7-licenses.txt"
rm "$w/tapkvm-hid-bridge-9.8.7-arduino.ino"
out=$(srv) && fail "n) a server release without the Arduino sketch was made"
grep -q "tapkvm-hid-bridge-9.8.7-arduino.ino is missing" <<<"$out" || fail "n) the missing sketch is not named: $out"
echo "// Version 9.8.6." > "$w/tapkvm-hid-bridge-9.8.7-arduino.ino"
out=$(srv) && fail "n) the sketch of another version was taken"
grep -q "arduino.ino is not of version 9.8.7" <<<"$out" || fail "n) the old sketch is not named: $out"
echo "// Version 9.8.7." > "$w/tapkvm-hid-bridge-9.8.7-arduino.ino"
# The stand-in makes no signature, so `verify` at the end of the build has nothing to refuse.
out=$(srv) || fail "n) a server release with both files failed: $out"
r=dist/release/server-9.8.7
for x in pico.uf2 pico2.uf2 arduino.ino licenses.txt; do cmp -s "$w/tapkvm-hid-bridge-9.8.7-$x" "$r/tapkvm-hid-bridge-9.8.7-$x" || fail "n) the file $x is not in the release"; done
[ "$(find "$r" -name '*.uf2' | wc -l)" = 2 ] || fail "n) more firmware than the two files: $(find "$r" -name '*.uf2')"
[ "$(grep -c '\.uf2$' "$r/SHA256SUMS")" = 2 ] || fail "n) SHA256SUMS does not have the firmware: $(cat "$r/SHA256SUMS")"
[ "$(jq -r '.artifacts[] | select(.file | endswith(".uf2")) | .kind + ":" + .target' "$r/RELEASE.json" | sort | tr '\n' ' ')" = "firmware:pico firmware:pico2 " ] \
  || fail "n) RELEASE.json: $(cat "$r/RELEASE.json")"
rm -rf dist
ok

# e) The set build-macos.sh leaves, with a server (--with-server); no other set (D147).
parts "$T/m" && cd "$T/m"
cp "$REPO/scripts/macos-release-files.sh" scripts/
echo license > LICENSE; echo notices > THIRD_PARTY_NOTICES.md
d=dist/prod/bin/macos-apple-silicon; mkdir -p "$d/TapKVM.app"
echo "dmg apple-silicon" > "$d/TapKVM-5.4.3.dmg"
echo "tapkvm-client apple-silicon" > "$d/tapkvm-client"
echo server > "$d/tapkvm-server"
out=$(bash scripts/macos-release-files.sh "$T/m/out" 2>&1) || fail "e) $out"
[ "$(cat out/TapKVM-5.4.3-macos-apple-silicon.dmg)" = "dmg apple-silicon" ] || fail "e) apple-silicon: disk image"
[ "$(find out -type f | wc -l | tr -d ' ')" = 1 ] || fail "e) the disk image only: $(find out -type f | tr '\n' ' ')"
# An Intel or universal set (as before D147) is refused, not released.
for set in intel universal; do
  mkdir -p "dist/prod/bin/macos-$set"; echo "dmg $set" > "dist/prod/bin/macos-$set/TapKVM-5.4.3.dmg"
  out=$(bash scripts/macos-release-files.sh "$T/m/out-$set" 2>&1) && fail "e) a macos-$set set must stop"
  grep -q "macos-$set: macOS is built for Apple Silicon only" <<<"$out" || fail "e) macos-$set is named: $out"
  rm -r "dist/prod/bin/macos-$set"
done
rm "$d/TapKVM-5.4.3.dmg"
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
parts "$T/b" && cd "$T/b"
mkdir -p bin deploy/update-keys firmware/tapkvm-hid-bridge fuzz docs
cp "$REPO/scripts/release.sh" scripts/; cp "$REPO/scripts/lib/dist.sh" scripts/lib/
: > scripts/rust-env.sh
printf '#!/bin/sh\nexit 0\n' > bin/cargo; chmod +x bin/cargo
# shellcheck disable=SC2016  # the variables expand in the script that this writes
printf '#!/bin/sh\n[ "$1" = --sign ] || exit 1\nmkdir -p firmware/signed; echo "$TAPKVM_RELEASE_KEY $(scripts/lib/version.sh server)" > firmware/signed/pico.bin\n' > scripts/build-firmware.sh; chmod +x scripts/build-firmware.sh
cat > scripts/lib/check-docs.sh <<'STUB'
#!/bin/sh
v=$(scripts/lib/version.sh server)
bad=$(grep -n "9\.8\.7" README.md docs/HANDOVER.md 2>/dev/null)
[ "$v" = 9.8.7 ] || [ -z "$bad" ] || { echo "$bad" | sed 's/$/ (says 9.8.7)/'; exit 1; }
STUB
: > Cargo.lock; echo k > deploy/update-keys/k.pub
printf '[package]\nversion = "9.8.7"\n' > firmware/tapkvm-hid-bridge/Cargo.toml
printf 'name = "tapkvm-hid-bridge"\nversion = "9.8.7"\n\nname = "tapkvm-hid-proto"\nversion = "1.3.0"\n' > firmware/tapkvm-hid-bridge/Cargo.lock
printf 'name = "tapkvm-pkg"\nversion = "1.3.0"\n\nname = "tapkvm-server"\nversion = "9.8.7"\n' > fuzz/Cargo.lock
printf '# Server changelog\n\n## [Unreleased]\n\n- a server change\n\n## [9.8.7] - 2026-01-01\n' > CHANGELOG-server.md
printf '# Client changelog\n\n## [Unreleased]\n\n- a client change\n\n## [5.4.3] - 2026-01-01\n' > CHANGELOG-client.md
printf 'Server **9.8.7**, clients **5.4.3**.\n' > README.md
printf 'server release 9.8.7 is out\n' > docs/HANDOVER.md
g init -q . && echo bin/ > .git/info/exclude && g add -A && g commit -qm init
before=$(git rev-parse HEAD)
bump() { GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid \
  GIT_CONFIG_COUNT=2 GIT_CONFIG_KEY_0=commit.gpgsign GIT_CONFIG_VALUE_0=false GIT_CONFIG_KEY_1=tag.gpgsign GIT_CONFIG_VALUE_1=false \
  PATH="$PWD/bin:$PATH" TAPKVM_RELEASE_KEY="$T/key" bash scripts/release.sh "$@" 2>&1; }
out=$(bump bump server 9.8.8) && fail "g) bump committed while HANDOVER.md names the old version: $out"
grep -q "docs/HANDOVER.md:1" <<<"$out" || fail "g) the stale line is not named: $out"
grep -q "README.md" <<<"$out" && fail "g) README's bold version marks were not updated: $out"
grep -q 'release.sh tag server' <<<"$out" || fail "g) the way on is not named: $out"
[ "$(git rev-parse HEAD)" = "$before" ] || fail "g) a commit was made"
[ -z "$(git tag -l)" ] || fail "g) a tag was made"
[ "$(scripts/lib/version.sh server)" = 9.8.8 ] || fail "g) the bump's changes were not kept"
printf 'server release 9.8.8 is out\n' > docs/HANDOVER.md
GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=commit.gpgsign GIT_CONFIG_VALUE_0=false g commit -qam "Release server 9.8.8"
out=$(bump tag client) && fail "g) a client tag on the server's release commit: $out"
out=$(bump tag server) || fail "g) tag after the fix failed: $out"
git rev-parse -q --verify refs/tags/server-v9.8.8 >/dev/null || fail "g) no tag after the fix: $out"
# The server's bump leaves the clients and the shared crates alone, and moves the
# firmware and the lock files (fuzz/ has its own) with it.
[ "$(scripts/lib/version.sh client)" = 5.4.3 ] || fail "g) the server's bump changed the clients"
grep -qx 'Server \*\*9.8.8\*\*, clients \*\*5.4.3\*\*.' README.md || fail "g) README: $(cat README.md)"
grep -q '"1.3.0"' Cargo.toml || fail "g) the shared crates' version changed"
grep -q '^version = "9.8.8"' firmware/tapkvm-hid-bridge/Cargo.toml || fail "g) the firmware did not follow the server"
[ "$(grep -c 9.8.8 firmware/tapkvm-hid-bridge/Cargo.lock)/$(grep -c 1.3.0 firmware/tapkvm-hid-bridge/Cargo.lock)" = 1/1 ] || fail "g) the firmware's lock file"
[ "$(grep -c 9.8.8 fuzz/Cargo.lock)/$(grep -c 1.3.0 fuzz/Cargo.lock)" = 1/1 ] || fail "g) the lock file of fuzz/"
grep -q '^## \[9.8.8\]' CHANGELOG-server.md || fail "g) the server's changelog has no section"
[ "$(git show HEAD:firmware/signed/pico.bin)" = "$T/key 9.8.8" ] || fail "g) the firmware of the new version was not signed: $(git show HEAD:firmware/signed/pico.bin 2>&1)"
# A client bump, in one go: only client files, its own changelog, commit and tag.
out=$(bump bump client 5.5.0) || fail "g) the client's bump failed: $out"
[ "$(git log -1 --format=%s)" = "Release client 5.5.0" ] || fail "g) the commit: $(git log -1 --format=%s)"
git rev-parse -q --verify refs/tags/client-v5.5.0 >/dev/null || fail "g) no client tag"
[ "$(git show --format= --name-only HEAD | LC_ALL=C sort | tr '\n' ' ')" = "CHANGELOG-client.md README.md android/Cargo.toml crates/tapkvm-client/Cargo.toml ios/Cargo.toml " ] \
  || fail "g) the client's bump changed: $(git show --format= --name-only HEAD | tr '\n' ' ')"
grep -qx 'Server \*\*9.8.8\*\*, clients \*\*5.5.0\*\*.' README.md || fail "g) README: $(cat README.md)"
ok

# h) `verify` checks the versions of the release's own programs (D160: GitHub
#    builds them), not this PC's dist/prod builds. 1.0.18's draft verified
#    fine and then failed on dist/prod/bin saying 1.0.17. A release folder with
#    a client tarball and a server .deb whose programs say V passes; one whose
#    client says another version is named.
cd "$REPO"
SV=$(scripts/lib/version.sh server); CV=$(scripts/lib/version.sh client)
H=$(uname -m); case "$H" in x86_64) DA=amd64 ;; aarch64) DA=arm64 ;; *) DA=$H ;; esac
# good_uf2 BOARD FILE: a small file that is good for the chip, made without `cargo xtask uf2`.
good_uf2() {
  python3 -I - "$1" "$2" <<'PY'
import struct, sys
pico = sys.argv[1] == "pico"
img = bytearray(768)
at = 256 if pico else 0
img[at:at + 8] = struct.pack("<2I", 0x20040000, 0x10000201)
if pico:
    crc = 0xffffffff
    for b in img[:252]:
        crc ^= b << 24
        for _ in range(8):
            crc = (crc << 1 ^ (0x04c11db7 if crc >> 31 else 0)) & 0xffffffff
    img[252:256] = struct.pack("<I", crc)
else:
    img[272:292] = struct.pack("<5I", 0xffffded3, 0x10210142, 0x1ff, 0, 0xab123579)
def block(flags, addr, n, count, family, data):
    return struct.pack("<8I476sI", 0x0a324655, 0x9e5d5157, flags, addr, 256, n, count, family, data, 0x0ab16f30)
out = b"" if pico else block(0xa000, 0x103fff00, 0, 2, 0xe48bff57, b"\xef" * 256 + struct.pack("<I", 0x9957e304))
for n in range(3):
    out += block(0x2000, 0x10000000 + n * 256, n, 3, 0xe48bff56 if pico else 0xe48bff59, bytes(img[n * 256:n * 256 + 256]))
open(sys.argv[2], "wb").write(out)
PY
}
mkserver() {   # mkserver DIR VERSION-OF-THE-PROGRAM
  local d=$1 w="$T/h-work"
  rm -rf "$d" "$w"; mkdir -p "$d" "$w/deb/DEBIAN" "$w/deb/usr/bin" "$w/deb/usr/share/doc/tapkvm-server"
  printf '#!/bin/sh\necho "tapkvm-server %s"\n' "$2" > "$w/deb/usr/bin/tapkvm-server"; chmod 755 "$w/deb/usr/bin/tapkvm-server"
  for x in LICENSE THIRD_PARTY_NOTICES.md; do echo x > "$w/deb/usr/share/doc/tapkvm-server/$x"; done
  printf 'Package: tapkvm-server\nVersion: %s\nArchitecture: %s\nMaintainer: t <t@example.invalid>\nDescription: t\n' "$SV" "$DA" > "$w/deb/DEBIAN/control"
  dpkg-deb --root-owner-group -b "$w/deb" "$d/tapkvm-server_${SV}_$DA.deb" >/dev/null
  for x in pico pico2; do good_uf2 "$x" "$d/tapkvm-hid-bridge-$SV-$x.uf2"; done
  echo "Redistributions in binary form" > "$d/tapkvm-hid-bridge-$SV-licenses.txt"
  echo "// Version $SV." > "$d/tapkvm-hid-bridge-$SV-arduino.ino"
  printf '{"release_format":1,"part":"server","version":"%s"}\n' "$SV" > "$d/RELEASE.json"
}
mkclient() {   # mkclient DIR VERSION-OF-THE-PROGRAM
  local d=$1 w="$T/h-work" n="tapkvm-client-$CV-linux-$H"
  rm -rf "$d" "$w"; mkdir -p "$d" "$w/$n"
  printf '#!/bin/sh\necho "tapkvm-client %s"\n' "$2" > "$w/$n/tapkvm-client"; chmod 755 "$w/$n/tapkvm-client"
  for x in LICENSE THIRD_PARTY_NOTICES.md; do echo x > "$w/$n/$x"; done
  tar -czf "$d/$n.tar.gz" -C "$w" "$n"
  printf '{"part":"client","version":"%s"}\n' "$CV" > "$d/RELEASE.json"
}
check() { scripts/lib/check-versions.sh --release "$1" 2>&1; }
mkclient "$T/h-client" "$CV"; out=$(check "$T/h-client") || fail "h) a client release whose program says $CV failed: $out"
mkclient "$T/h-bad" 0.0.1; out=$(check "$T/h-bad") && fail "h) a client that says 0.0.1 passed: $out"
grep -q "tapkvm-client-$CV-linux-$H.tar.gz.*says 0.0.1" <<<"$out" || fail "h) the release's own client is not what was checked: $out"
# The firmware is a server file (D202).
: > "$T/h-client/tapkvm-hid-bridge-$CV-pico.uf2"; out=$(check "$T/h-client") && fail "h) firmware in a client release passed"
grep -q "tapkvm-hid-bridge-$CV-pico.uf2 is not a client file" <<<"$out" || fail "h) the firmware is not named: $out"
rm "$T/h-client/tapkvm-hid-bridge-$CV-pico.uf2"
# A release holds its own part only.
: > "$T/h-client/tapkvm-server_${CV}_arm64.deb"; out=$(check "$T/h-client") && fail "h) a server file in a client release passed"
grep -q "tapkvm-server_${CV}_arm64.deb is not a client file" <<<"$out" || fail "h) the server file is not named: $out"
if command -v dpkg-deb >/dev/null; then
  mkserver "$T/h-server" "$SV"; out=$(check "$T/h-server") || fail "h) a server release whose program says $SV failed: $out"
  for f in "tapkvm-client-$SV-windows-x64.zip" "TapKVM-$SV-macos-apple-silicon.dmg" "tapkvm-android-$SV.apk"; do
    : > "$T/h-server/$f"; out=$(check "$T/h-server") && fail "h) $f in a server release passed"
    grep -q "$f is not a server file" <<<"$out" || fail "h) $f is not named: $out"; rm "$T/h-server/$f"
  done
fi
# The firmware of a release: a file for each board, each one good for its chip.
if command -v dpkg-deb >/dev/null; then
  b="tapkvm-hid-bridge-$SV"
  mkserver "$T/h-fw" "$SV"; echo x > "$T/h-fw/$b-pico.uf2"
  out=$(check "$T/h-fw") && fail "h) a firmware file that is no UF2 file passed"
  grep -q "$b-pico.uf2: the size" <<<"$out" || fail "h) the bad firmware is not named: $out"
  good_uf2 pico2 "$T/h-fw/$b-pico.uf2"; good_uf2 pico "$T/h-fw/$b-pico2.uf2"
  out=$(check "$T/h-fw") && fail "h) two swapped firmware files passed"
  [ "$(grep -c 'wrong family' <<<"$out")" = 2 ] || fail "h) the swapped files are not named: $out"
  mkserver "$T/h-fw" "$SV"; echo "// Version 1.0.0." > "$T/h-fw/$b-arduino.ino"
  out=$(check "$T/h-fw") && fail "h) the sketch of another version passed"
  grep -q "$b-arduino.ino does not say" <<<"$out" || fail "h) the old sketch is not named: $out"
  rm "$T/h-fw/$b-arduino.ino"; out=$(check "$T/h-fw") && fail "h) a release without the sketch passed"
  grep -q "no $b-arduino.ino" <<<"$out" || fail "h) the missing sketch is not named: $out"
  # `release.sh verify` of a signed folder. The stand-in for cargo accepts each signature, and
  # gives `uf2` to the real one.
  c="$T/h-cache/rust/cargo/bin"; mkdir -p "$c"
  # shellcheck source=scripts/rust-env.sh
  [ -n "${CARGO_HOME:-}" ] || source scripts/rust-env.sh >/dev/null
  # shellcheck disable=SC2016  # the $2 and $@ of the stand-in
  printf '#!/bin/sh\n[ "$2" = uf2 ] || exit 0\nexport CARGO_HOME="%s" RUSTUP_HOME="%s"\nexec "%s" "$@"\n' \
    "$CARGO_HOME" "${RUSTUP_HOME:-$HOME/.rustup}" "$(command -v cargo)" > "$c/cargo"
  printf '#!/bin/sh\nexit 0\n' > "$c/rustup"; chmod +x "$c/cargo" "$c/rustup"
  verify() { (cd "$1" && find . -type f ! -name 'SHA256SUMS*' -printf '%f\n' | sort | xargs sha256sum -- > SHA256SUMS; : > SHA256SUMS.sig)
    TAPKVM_CACHE="$T/h-cache" bash scripts/release.sh verify "$1" 2>&1; }
  mkserver "$T/h-fw" "$SV"; out=$(verify "$T/h-fw") || fail "h) verify refused a server release with both firmware files: $out"
  for x in pico pico2; do
    mkserver "$T/h-fw" "$SV"; rm "$T/h-fw/$b-$x.uf2"
    out=$(verify "$T/h-fw") && fail "h) verify accepted a server release without the file for the $x"
    grep -q "no $b-$x.uf2" <<<"$out" || fail "h) the missing file for the $x is not named: $out"
  done
  mkserver "$T/h-fw" "$SV"; rm "$T/h-fw/$b-licenses.txt"
  out=$(verify "$T/h-fw") && fail "h) verify accepted the firmware without its licences"
  grep -q "no $b-licenses.txt" <<<"$out" || fail "h) the missing licences are not named: $out"
  mkserver "$T/h-fw" "$SV"; : > "$T/h-fw/$b-licenses.txt"
  out=$(verify "$T/h-fw") && fail "h) verify accepted an empty licence file"
  grep -q "$b-licenses.txt does not have" <<<"$out" || fail "h) the empty licence file is not named: $out"
fi
# A pre-release has another form in each package format (1.4.0~rc.1, 1.4.0-0.rc.1).
mkdir -p "$T/rc" && git archive HEAD | tar -x -C "$T/rc" && cp scripts/lib/*.sh "$T/rc/scripts/lib/"
if command -v dpkg-deb >/dev/null; then
  for f in crates/tapkvm-server firmware/tapkvm-hid-bridge; do perl -0pi -e 's/^version = "[^"]*"$/version = "7.0.0-rc.1"/m' "$T/rc/$f/Cargo.toml"; done
  perl -0pi -e 's/(name = "tapkvm-(server|hid-bridge)"\nversion = )"[^"]+"/$1"7.0.0-rc.1"/g' "$T/rc"/{,fuzz/,firmware/tapkvm-hid-bridge/}Cargo.lock
  SV0=$SV; SV=7.0.0-rc.1; mkserver "$T/h-rc" "$SV"
  rm "$T/h-rc"/*.deb "$T/h-rc"/*.uf2 "$T/h-rc"/*.txt; sed -i 's/^Version: .*/Version: 7.0.0~rc.1/' "$T/h-work/deb/DEBIAN/control"
  dpkg-deb --root-owner-group -b "$T/h-work/deb" "$T/h-rc/tapkvm-server_7.0.0~rc.1_$DA.deb" >/dev/null; SV=$SV0
  : > "$T/h-rc/tapkvm-server-7.0.0-0.rc.1.x86_64.rpm"
  out=$("$T/rc/scripts/lib/check-versions.sh" --release "$T/h-rc" 2>&1) || true
  grep -E 'Version|file name' <<<"$out" | grep -v 'x86_64.rpm: Version' | grep -q . && fail "h) a release candidate is refused: $out"
  # From the first version after 1.4.0, a server release with no firmware at all is not complete.
  for x in pico pico2; do grep -q "no tapkvm-hid-bridge-7.0.0-rc.1-$x.uf2" <<<"$out" || fail "h) the missing firmware of a new release is not named: $out"; done
  # The list of crates inside a package names its part and version, not the other one's.
  mkdir -p "$T/h-work/deb/usr/share/doc/tapkvm-server"
  for v in "$CV.9" "$SV"; do
    mkserver "$T/h-sbom" "$SV"; printf '{"metadata":{"component":{"name":"tapkvm","version":"%s"}}}' "$v" > "$T/h-work/deb/usr/share/doc/tapkvm-server/sbom.cdx.json"
    dpkg-deb --root-owner-group -b "$T/h-work/deb" "$T/h-sbom/tapkvm-server_${SV}_$DA.deb" >/dev/null
    if out=$(check "$T/h-sbom"); then [ "$v" = "$SV" ] || fail "h) a wrong version in the list of crates passed"
    else [ "$v" != "$SV" ] || fail "h) $out"; grep -q "sbom.cdx.json says $v" <<<"$out" || fail "h) the list of crates is not named: $out"; fi
  done
fi
# A crate that is missing from a lock file is named.
sed -i 's/^name = "tapkvm-android"$/name = "x"/' "$T/rc/Cargo.lock"
out=$("$T/rc/scripts/lib/check-versions.sh" 2>&1) && fail "h) a missing crate passed"
grep -q "Cargo.lock: tapkvm-android is missing" <<<"$out" || fail "h) the missing crate is not named: $out"
# A joint release holds the files of both parts, and both have one version (D199).
if command -v dpkg-deb >/dev/null; then
  mkserver "$T/h-server" "$SV"
  joint_of() { # joint_of DIR CLIENT-DIR: the server .deb with the client files of CLIENT-DIR
    mkdir "$1"; cp "$T/h-server"/*.deb "$T/h-server"/*.uf2 "$T/h-server"/*.ino "$T/h-server"/*.txt "$1/"; [ -z "${2:-}" ] || cp "$2"/*.tar.gz "$1/"
    printf '{"part":"joint","version":"%s"}\n' "$SV" > "$1/RELEASE.json"
  }
  mkclient "$T/h-good" "$CV"; joint_of "$T/h-joint" "$T/h-good"
  if [ "$SV" = "$CV" ]; then
    out=$(check "$T/h-joint") || fail "h) a joint release failed: $out"
    joint_of "$T/h-joint-old" "$T/h-bad"; out=$(check "$T/h-joint-old") && fail "h) a joint release with a client that says 0.0.1 passed"
    grep -q "says 0.0.1" <<<"$out" || fail "h) the wrong client of a joint release is not named: $out"
    joint_of "$T/h-joint-half"; out=$(check "$T/h-joint-half") && fail "h) a joint release with no client passed"
    grep -q "no client file" <<<"$out" || fail "h) the missing client is not named: $out"
  else
    out=$(check "$T/h-joint") && fail "h) a joint release of two versions passed"
    grep -q "one version" <<<"$out" || fail "h) $out"
  fi
fi
printf '{"version":"1.3.0"}\n' > "$T/h-bad/RELEASE.json"; out=$(check "$T/h-bad") && fail "h) a release that names no part passed"
grep -q "names no part" <<<"$out" || fail "h) $out"
ok

# i) `publish` never makes the release of a part GitHub's "Latest" (D179): the copies from
#    before 1.3.0 look only there. If it is not the newest joint release afterwards, it says
#    so and fails. No joint release in the list: v1.3.0.
cd "$T/b"; mkdir -p packaging; echo 'PROJECT_REPO=example/tapkvm' > packaging/project.env
cat > bin/gh <<'STUB'
#!/bin/sh
echo "$*" >> "$GH_LOG"
case "$*" in
  *releases/latest*) echo "$GH_LATEST" ;;
  "release view"*) echo "${GH_DRAFT:-true}" ;;
esac
STUB
chmod +x bin/gh; export GH_LOG="$T/gh.log"
: > "$GH_LOG"; out=$(GH_LATEST=v1.3.0 bump publish client) || fail "i) publish failed: $out"
grep -qE '^release edit client-v5\.5\.0 .*--draft=false.*--latest=false' "$GH_LOG" || fail "i) published with: $(cat "$GH_LOG")"
out=$(GH_LATEST=client-v5.5.0 bump publish client) && fail "i) a split release as Latest passed: $out"
grep -q 'release edit v1.3.0' <<<"$out" || fail "i) the way back is not named: $out"
: > "$GH_LOG"; out=$(GH_DRAFT=false GH_LATEST=v1.3.0 bump publish client) && fail "i) a release that is no draft was published again: $out"
grep -q 'release edit' "$GH_LOG" && fail "i) it changed a published release"
ok

# l) The joint release (D199), with a stand-in for gh whose releases are folders. The parts are
#    two drafts with files of their own; the stand-in for cargo signs with the content of a key file.
#    Each case has a new GitHub, so nothing is removed here.
mkdir -p "$T/l"
cat > "$T/l/gh" <<'STUB'
#!/usr/bin/env bash
# A release is a folder $G/<tag>; $G/<tag>.is-draft says true or false, $G/latest holds "Latest".
set -euo pipefail
echo "$*" >> "$GH_LOG"
if [ "$1" = api ]; then
  case "$2" in
    */releases/latest) cat "$G/latest" ;;
    */releases\?*) for f in "$G"/*.is-draft; do [ "$(cat "$f")" = true ] || basename "$f" .is-draft; done ;;
  esac
  exit 0
fi
sub=$2; tag=$3; shift 3
case "$sub" in
  view) [ -d "$G/$tag" ] || { echo "release not found" >&2; exit 1; }; cat "$G/$tag.is-draft" ;;
  download)
    [ -d "$G/$tag" ] || exit 1
    pats=(); dir=.
    while [ $# -gt 0 ]; do case "$1" in -D) dir=$2; shift ;; -p) pats+=("$2"); shift ;; esac; shift; done
    [ ${#pats[@]} -gt 0 ] || pats=("*")
    # shellcheck disable=SC2086  # the pattern is a glob
    mkdir -p "$dir"; for p in "${pats[@]}"; do cp "$G/$tag"/$p "$dir/"; done ;;
  create)
    mkdir "$G/$tag"; echo false > "$G/$tag.is-draft"
    for a in "$@"; do case "$a" in --draft) echo true > "$G/$tag.is-draft" ;; dist/*) cp "$a" "$G/$tag/" ;; esac; done ;;
  edit) for a in "$@"; do case "$a" in --draft=false) echo false > "$G/$tag.is-draft" ;; --latest) echo "$tag" > "$G/latest" ;; esac; done ;;
esac
STUB
cat > "$T/l/cargo" <<'STUB'
#!/usr/bin/env bash
# xtask sign FILE [--key K] / verify-sig FILE. The one trusted key is in deploy/update-keys/k.pub.
mac() { cat "$1" "$2" | sha256sum | cut -d' ' -f1; }
case "$1 $2" in
  "xtask sign") mac "${5:-$TAPKVM_RELEASE_KEY}" "$3" > "$3.sig" ;;
  "xtask verify-sig") [ "$(mac deploy/update-keys/k.pub "$3")" = "$(cat "$3.sig")" ] ;;
esac
STUB
chmod +x "$T/l/gh" "$T/l/cargo"
parts "$T/l/r" && cd "$T/l/r"
perl -pi -e 's/9\.8\.7|5\.4\.3/2.0.0/' crates/*/Cargo.toml android/Cargo.toml ios/Cargo.toml
mkdir -p packaging deploy/update-keys
cp "$REPO/scripts/release.sh" scripts/; cp "$REPO/scripts/lib/dist.sh" scripts/lib/; : > scripts/rust-env.sh
# The real check-versions.sh is tested in h).
# shellcheck disable=SC2016  # the $2 of the stand-in
printf '#!/bin/sh\necho "versions checked: $2"\n' > scripts/lib/check-versions.sh; chmod +x scripts/lib/*.sh
echo 'PROJECT_REPO=example/tapkvm' > packaging/project.env; echo the-key > deploy/update-keys/k.pub; cp deploy/update-keys/k.pub "$T/l/key"; chmod 600 "$T/l/key"
git init -q . && echo dist/ > .git/info/exclude && g add -A && g commit -qm "Release server 2.0.0" && g tag -a server-v2.0.0 -m s
echo x > more.txt && g add -A && g commit -qm "Release client 2.0.0" && g tag -a client-v2.0.0 -m c
git init -q --bare "$T/l/origin.git" && git remote add origin "$T/l/origin.git" && git push -q origin HEAD --tags
export GH_LOG G
rel() { GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid \
  GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=tag.gpgsign GIT_CONFIG_VALUE_0=false \
  PATH="$T/l:$PATH" TAPKVM_RELEASE_KEY="$T/l/key" bash scripts/release.sh "$@" 2>&1; }
sign() { PATH="$T/l:$PATH" cargo xtask sign "$1" --key "$T/l/key"; }
seal() { (cd "$1" && find . -maxdepth 1 -type f ! -name 'SHA256SUMS*' -printf '%f\n' | sort | xargs sha256sum -- > SHA256SUMS); sign "$1/SHA256SUMS"; }
drafts() { # a new GitHub with both parts as its jobs leave them, and v1.3.0 as "Latest"
  local p f d
  G=$(mktemp -d "$T/l/github-XXXXXX")
  mkdir "$G"/{v1.3.0,server-v2.0.0,client-v2.0.0}; echo v1.3.0 > "$G/latest"
  echo false > "$G/v1.3.0.is-draft"; echo true > "$G/server-v2.0.0.is-draft"; echo true > "$G/client-v2.0.0.is-draft"
  for p in server client; do
    d="$G/$p-v2.0.0"
    if [ "$p" = server ]; then set -- tapkvm-2.0.0-x86_64-unknown-linux-musl.tapkvmpkg tapkvm-server_2.0.0_amd64.deb tapkvm-hid-bridge-2.0.0-pico.uf2 tapkvm-hid-bridge-2.0.0-pico2.uf2
    else set -- tapkvm-client_2.0.0_amd64.deb tapkvm-client-2.0.0-linux-x86_64.tar.gz tapkvm-client-2.0.0-windows-x64.zip; fi
    for f in "$@" "tapkvm-$p-2.0.0-sbom.cdx.json"; do echo "$f" > "$d/$f"; done
    echo platforms > "$d/PLATFORMS.md"
    printf '# TapKVM %s 2.0.0\n\n### Fixed\n- a %s fault\n' "$p" "$p" > "$d/RELEASE-NOTES.md"
    printf '{"release_format":1,"part":"%s","version":"2.0.0","tag":"%s-v2.0.0","commit":"%s","snapshot":false}\n' \
      "$p" "$p" "$(git rev-parse --short=12 "$p-v2.0.0^{commit}")" > "$d/RELEASE.json"
    seal "$d"
  done
  d="$G/client-v2.0.0"; echo dmg > "$d/TapKVM-2.0.0-macos-apple-silicon.dmg"; echo apk > "$d/tapkvm-android-2.0.0.apk"
  (cd "$d" && sha256sum -- *.zip *.dmg *.apk > SHA256SUMS-desktop); sign "$d/SHA256SUMS-desktop"
}
aside() { local d; d=$(mktemp -d "$T/l/aside-XXXXXX"); mv "$@" "$d/"; }

# What is not as the parts were built is refused, and nothing is left behind.
refused() { # refused WHAT PATTERN
  local out; : > "$GH_LOG"
  out=$(rel joint 2.0.0) && fail "l) $1 was accepted"
  grep -qE "$2" <<<"$out" || fail "l) $1 is not named: $out"
  ! grep -q '^release create' "$GH_LOG" || fail "l) $1: a draft was made"
  [ -z "$(ls -A dist/release 2>/dev/null)" ] || fail "l) $1 left $(ls -A dist/release)"
}
drafts; refused "a joint release with no tag of its own" "release.sh tag joint"
out=$(rel tag joint) || fail "l) tag joint failed: $out"
[ "$(git rev-parse 'v2.0.0^{commit}')" = "$(git rev-parse 'client-v2.0.0^{commit}')" ] || fail "l) v2.0.0 is not on the newer commit of the two parts"
refused "a tag that is not at GitHub" "push"
git push -q origin v2.0.0
drafts; echo changed >> "$G/server-v2.0.0/tapkvm-server_2.0.0_amd64.deb"; refused "a changed file" "checksums do not match"
drafts; echo bad > "$G/client-v2.0.0/SHA256SUMS.sig"; refused "a list with a wrong signature" "signature"
drafts; echo apk2 > "$G/client-v2.0.0/tapkvm-android-2.0.0.apk"; refused "a changed APK" "checksums do not match"
drafts; echo bad > "$G/client-v2.0.0/SHA256SUMS-desktop.sig"; refused "a second list with a wrong signature" "signature"
drafts; aside "$G/client-v2.0.0"/SHA256SUMS-desktop*; refused "a client release without its second list" "SHA256SUMS-desktop"
drafts; echo x > "$G/server-v2.0.0/extra.deb"; refused "a file that no list names" "extra.deb"
drafts; sed -i 's/"commit":"[0-9a-f]*"/"commit":"0123456789ab"/' "$G/server-v2.0.0/RELEASE.json"; seal "$G/server-v2.0.0"; refused "a release of another commit" "0123456789ab"
drafts; echo other > "$G/server-v2.0.0/tapkvm-client_2.0.0_amd64.deb"; seal "$G/server-v2.0.0"; refused "one name with two contents" "tapkvm-client_2.0.0_amd64.deb"
drafts; aside "$G/client-v2.0.0"; refused "a part with no release" "client-v2.0.0"
drafts; git push -q -f origin "server-v2.0.0^{commit}:refs/tags/client-v2.0.0"; refused "a tag that is on another commit at GitHub" "client-v2.0.0"
git push -q -f origin client-v2.0.0
perl -pi -e 's/2\.0\.0/2.0.1/' crates/tapkvm-server/Cargo.toml; refused "two versions" "the server .*2.0.1"
out=$(rel tag joint) && fail "l) a joint tag for two versions"
perl -pi -e 's/2\.0\.1/2.0.0/' crates/tapkvm-server/Cargo.toml
out=$(rel joint 2.0.0-rc.1) && fail "l) a joint pre-release was made"

# The parts can have another PLATFORMS.md: the newer commit has the right one.
drafts; echo newer > "$G/client-v2.0.0/PLATFORMS.md"; seal "$G/client-v2.0.0"
: > "$GH_LOG"; out=$(rel joint 2.0.0) || fail "l) joint failed: $out"
j="$G/v2.0.0"; [ "$(cat "$j.is-draft")" = true ] || fail "l) the joint release is no draft"
grep -E '^release create v2.0.0 ' "$GH_LOG" | grep -q -- '--verify-tag' || fail "l) made with: $(cat "$GH_LOG")"
[ "$(cat "$j/PLATFORMS.md")" = newer ] || fail "l) PLATFORMS.md is not the one of the newer commit"
# Exactly the files of both parts, byte for byte, with one list, one manifest and one set of notes.
for p in server client; do
  for f in "$G/$p-v2.0.0"/*; do
    case "${f##*/}" in RELEASE.json | RELEASE-NOTES.md | PLATFORMS.md | SHA256SUMS | SHA256SUMS.sig) continue ;; esac
    cmp -s "$f" "$j/${f##*/}" || fail "l) ${f##*/} is not in the joint release as it is in the $p release"
  done
done
files() { find "$@" -maxdepth 1 -type f -printf '%f\n' | sort -u; }
[ "$(files "$j")" = "$(files "$G/server-v2.0.0" "$G/client-v2.0.0")" ] || fail "l) the files: $(files "$j" | tr '\n' ' ')"
(cd "$j" && sha256sum --quiet -c SHA256SUMS && sha256sum --quiet -c SHA256SUMS-desktop) || fail "l) the lists do not match"
[ "$(wc -l < "$j/SHA256SUMS")" = "$(files "$j" | grep -vcE '^SHA256SUMS(\.sig)?$')" ] || fail "l) SHA256SUMS does not list every file: $(cat "$j/SHA256SUMS")"
PATH="$T/l:$PATH" cargo xtask verify-sig "$j/SHA256SUMS" || fail "l) SHA256SUMS is not signed"
[ "$(jq -r '[.part, .version, .tag, .parts.server.tag, .parts.client.tag] | join(" ")' "$j/RELEASE.json")" = "joint 2.0.0 v2.0.0 server-v2.0.0 client-v2.0.0" ] \
  || fail "l) RELEASE.json: $(cat "$j/RELEASE.json")"
[ "$(jq -r '.artifacts[] | select(.file | test("apk$|tapkvmpkg$|uf2$")) | .kind' "$j/RELEASE.json" | sort | tr '\n' ' ')" = "client firmware firmware update " ] || fail "l) the kinds in RELEASE.json: $(cat "$j/RELEASE.json")"
for x in "a server fault" "a client fault"; do grep -q "$x" "$j/RELEASE-NOTES.md" || fail "l) the notes do not have '$x'"; done
[ "$(cat "$G/latest")" = v1.3.0 ] || fail "l) a draft moved \"Latest\""
grep -q "versions checked: dist/release/2.0.0" <<<"$out" || fail "l) the versions of the joint folder were not checked: $out"
out=$(rel joint 2.0.0) && fail "l) a second joint release of a version was made"
# "Latest" moves with `publish joint` only, after both parts.
out=$(rel publish joint) && fail "l) published before its parts"
grep -q "server-v2.0.0" <<<"$out" || fail "l) the part that is still a draft is not named: $out"
for p in server client; do
  out=$(rel publish "$p") || fail "l) publish $p: $out"
  [ "$(cat "$G/latest")" = v1.3.0 ] || fail "l) the $p release moved \"Latest\""
done
# The joint draft must still be made from these two releases: each can be made again after it.
github=$G
stale() { # stale WHAT PATTERN: in the GitHub that was changed
  : > "$GH_LOG"; out=$(rel publish joint) && fail "l) published although $1"
  grep -qE "$2" <<<"$out" || fail "l) $1: not named: $out"
  ! grep -q '^release edit' "$GH_LOG" || fail "l) $1: the draft was changed at GitHub"
}
copy() { G=$(mktemp -d "$T/l/github-XXXXXX"); cp -r "$github/." "$G/"; }
copy; echo again > "$G/server-v2.0.0/tapkvm-server_2.0.0_amd64.deb"; seal "$G/server-v2.0.0"
stale "the server was made again" "tapkvm-server_2.0.0_amd64.deb"
copy; echo apk2 > "$G/client-v2.0.0/tapkvm-android-2.0.0.apk"
(cd "$G/client-v2.0.0" && sha256sum -- *.zip *.dmg *.apk > SHA256SUMS-desktop); sign "$G/client-v2.0.0/SHA256SUMS-desktop"
stale "the APK was made again" "tapkvm-android-2.0.0.apk"
copy; aside "$G/server-v2.0.0/tapkvm-server_2.0.0_amd64.deb"; seal "$G/server-v2.0.0"
stale "the server lost a file" "tapkvm-server_2.0.0_amd64.deb"
copy; sed -i 's/"commit":"[0-9a-f]*"/"commit":"0123456789ab"/' "$G/server-v2.0.0/RELEASE.json"; seal "$G/server-v2.0.0"
stale "the server is of another commit" "server-v2.0.0.*commit"
git push -q -f origin "server-v2.0.0^{commit}:refs/tags/v2.0.0"
copy; stale "the joint tag at GitHub is on another commit" "tag v2.0.0"
git push -q -f origin v2.0.0
G=$github
out=$(rel publish joint) || fail "l) publish joint: $out"
[ "$(cat "$G/latest") $(cat "$j.is-draft")" = "v2.0.0 false" ] || fail "l) v2.0.0 is not public or not \"Latest\""
# From now on a part must leave "Latest" at v2.0.0.
echo true > "$G/client-v2.0.0.is-draft"; out=$(rel publish client) || fail "l) a part after the joint release: $out"
grep -q 'still v2.0.0' <<<"$out" || fail "l) $out"
echo v1.3.0 > "$G/latest"; echo true > "$G/client-v2.0.0.is-draft"
out=$(rel publish client) && fail "l) \"Latest\" on an older joint release passed"
grep -q 'release edit v2.0.0' <<<"$out" || fail "l) the way back is not v2.0.0: $out"
ok

# m) `tag` with the release commits of both parts at the end of main: each tag goes on its own
#    commit. Any other commit after them would be left out of the release, so it is refused.
git clone -q "$T/l/origin.git" "$T/l/both" && cd "$T/l/both" && git tag -d server-v2.0.0 client-v2.0.0 >/dev/null
out=$(rel tag server) || fail "m) tag server below the release commit of the clients: $out"
[ "$(git log -1 --format=%s server-v2.0.0)" = "Release server 2.0.0" ] || fail "m) server-v2.0.0 is on: $(git log -1 --format=%s server-v2.0.0)"
out=$(rel tag client) || fail "m) tag client: $out"
[ "$(git rev-parse 'client-v2.0.0^{commit}')" = "$(git rev-parse HEAD)" ] || fail "m) client-v2.0.0 is not on its release commit"
git tag -d server-v2.0.0 >/dev/null; echo y > more.txt; g commit -qam "A fix"
out=$(rel tag server) && fail "m) a commit after the release commit was left out of the release"
grep -q 'Release server 2.0.0' <<<"$out" || fail "m) the commit that is needed is not named: $out"
# The clients made again on a later commit: the joint tag is on the old one.
g tag -a server-v2.0.0 -m s 'HEAD^^'; g tag -f -a client-v2.0.0 -m c >/dev/null
out=$(rel joint 2.0.0) && fail "m) a joint release with its tag on an old commit"
grep -q 'v2.0.0 is on another commit' <<<"$out" || fail "m) the old joint tag is not named: $out"
ok

# --help shows the header only.
bash "$REPO/scripts/release.sh" --help | grep -qE '^(set |ROOT=|SEMVER=)' && fail "release.sh --help prints code"
# j) deploy-client.sh takes the newest folder with client files, never a server release.
mkdir -p "$T/j/dist/release" && cd "$T/j"
eval "$(sed -n '/^newest_client_release() {/,/^}/p' "$REPO/scripts/deploy-client.sh")"
grep -q -- "-printf" <<<"$(declare -f newest_client_release)" && fail "j) find -printf: macOS does not have it"
[ -z "$(newest_client_release)" ] || fail "j) a client release out of nothing: $(newest_client_release)"
mkdir -p dist/release/{1.3.0,server-1.9.0,server-1.9.0-snapshot.abc}
[ "$(newest_client_release)" = dist/release/1.3.0 ] || fail "j) got $(newest_client_release), want the joint 1.3.0"
mkdir -p dist/release/client-1.4.0 dist/release/client-1.10.0
[ "$(newest_client_release)" = dist/release/client-1.10.0 ] || fail "j) got $(newest_client_release), want client-1.10.0"
ok

# k) In a fresh checkout there is no dist/ folder, as in CI: the scripts must go on. The first
# tag of client 1.3.1 stopped there with no message.
mkdir -p "$T/k/cache/musl-tests" "$T/k/src" && cd "$REPO" && git archive HEAD | tar -x -C "$T/k/src"
cp "$REPO/scripts/test-distros.sh" "$REPO/scripts/deploy-client.sh" "$T/k/src/scripts/"
echo x > "$T/k/cache/musl-tests/list.txt"; cd "$T/k/src"
out=$(TAPKVM_CACHE="$T/k/cache" TAPKVM_PREBUILT_TESTS=1 scripts/test-distros.sh --steps unit --build-only 2>&1) \
  || fail "k) test-distros.sh stops with no dist/ folder: $out"
grep -q "packages: none" <<<"$out" || fail "k) test-distros.sh found packages out of nothing: $out"
# A joint folder has the packages of both parts, and both are tested.
for part in server client joint; do
  mkdir -p "$T/k/$part"; printf '{"part":"%s"}\n' "$part" > "$T/k/$part/RELEASE.json"
  got=$(PKGS="$T/k/$part" bash -euo pipefail -c "$(sed -n '/^ONLY=""/,/^tests_part()/p' scripts/test-distros.sh)"'
    for p in server client; do if tests_part "$p"; then echo "tests $p"; fi; done' | sed -n 's/^tests //p' | tr '\n' ' ')
  case "$part" in joint) want="server client " ;; *) want="$part " ;; esac
  [ "$got" = "$want" ] || fail "k) test-distros.sh with a $part folder tests: ${got:-nothing}, want: $want"
done
DEBARCH=amd64 REL=x86_64 RELEASE="" bash -euo pipefail -c "$(grep -E '^(DEB|PKG)=' scripts/deploy-client.sh)" \
  || fail "k) deploy-client.sh stops with no release folder"
ok

echo "release script tests: $n passed"
