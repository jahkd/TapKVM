#!/usr/bin/env bash
# Test of scripts/lib/dist.sh, the dist/ layout (D142), in a throwaway folder:
# the platform names both ways, the paths, and the layout check (loose
# folders from the old layout, a binaries folder without its binaries, a
# package of another version, stray files). Also what scripts/build-all.sh
# builds for each name it takes (nothing is built), and that the gate's
# distribution tests test this commit's own packages (D146). The Linux client
# has two builds (D153): the main one (glibc 2.36) and tapkvm-client-compat
# (glibc 2.17) for older systems, each checked against what it is linked for.
set -euo pipefail
cd "$(dirname "$0")/../.."
REPO=$PWD
# shellcheck source=scripts/lib/dist.sh
source scripts/lib/dist.sh
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }

# Names: every target has its platform and back.
for t in armv7-unknown-linux-musleabihf aarch64-unknown-linux-musl riscv64gc-unknown-linux-musl \
  x86_64-unknown-linux-musl x86_64-pc-windows-gnu aarch64-pc-windows-gnullvm; do
  [ "$(dist_target "$(dist_platform "$t")")" = "$t" ] || fail "round trip of $t"
done
[ "$(dist_platform x86_64-unknown-linux-gnu)" = linux-x86_64 ] && [ "$(dist_platform armv7-unknown-linux-gnueabihf)" = linux-armv7 ] || fail "client targets"
! dist_platform sparc-sun-solaris 2>/dev/null || fail "an unknown target has no platform"; ok
[ "$(dist_bin prod aarch64-unknown-linux-musl)" = dist/prod/bin/linux-aarch64 ] || fail "dist_bin by target"
[ "$(dist_bin dev windows-x64)" = dist/dev/bin/windows-x64 ] || fail "dist_bin by platform"
[ "$(dist_packages dev)" = dist/dev/packages ] || fail "dist_packages"
[ "$(dist_firmware prod)" = dist/prod/firmware ] || fail "dist_firmware (D202)"
[ "$(dist_bin prod android)" = dist/prod/bin/android ] || fail "dist_bin of the Android app (D157)"
! dist_bin staging linux-x86_64 2>/dev/null || fail "only prod and dev"; ok

# A good layout passes.
cd "$T"
mk_bin() { mkdir -p "$1"; for b in "${@:2}"; do echo "$b" > "$1/$b"; done; (cd "$1" && sha256sum tapkvm-* > SHA256SUMS); }
mk_bin dist/prod/bin/linux-x86_64 tapkvm-server tapkvm-client
mk_bin dist/dev/bin/windows-x64 tapkvm-client.exe
mk_bin dist/prod/bin/android tapkvm-android.apk
mkdir -p dist/prod/packages dist/dev/packages dist/release/1.0.13
echo x > dist/release/1.0.13/tapkvm-server_1.0.13_amd64.deb
(cd dist/release/1.0.13 && sha256sum tapkvm-* > SHA256SUMS && echo sig > SHA256SUMS.sig)
: > dist/prod/PLATFORMS.md; : > dist/prod/sbom.cdx.json
: > dist/prod/packages/tapkvm-server_1.0.14_amd64.deb; : > dist/prod/packages/tapkvm-server-1.0.14-1.x86_64.rpm
: > dist/prod/packages/tapkvm-client-1.0.14-windows-x64.zip; : > dist/prod/packages/SHA256SUMS
: > dist/dev/packages/tapkvm-server-dev_1.0.14_arm64.deb
mkdir dist/prod/firmware
for b in pico.uf2 pico2.uf2 arduino.ino licenses.txt; do echo "$b" > "dist/prod/firmware/tapkvm-hid-bridge-1.0.14-$b"; done
(cd dist/prod/firmware && sha256sum -- tapkvm-* > SHA256SUMS)
out=$(dist_check 1.0.14) || fail "a good layout fails: $out"; ok
# The server and the clients have their own versions (D190).
mkdir -p "$T/two/dist/prod/packages"
for f in tapkvm-server_1.3.1_amd64.deb tapkvm-server-1.3.1-1.x86_64.rpm tapkvm-client_1.4.0_amd64.deb tapkvm-client-compat_1.4.0_amd64.deb tapkvm-client-1.4.0-windows-x64.zip; do : > "$T/two/dist/prod/packages/$f"; done
(cd "$T/two" && dist_check 1.3.1 1.4.0) || fail "a server and a client of their own versions"
: > "$T/two/dist/prod/packages/tapkvm-client_1.3.1_amd64.deb"
if out=$(cd "$T/two" && dist_check 1.3.1 1.4.0); then fail "a client with the server's version is not caught"; fi
grep -qF "tapkvm-client_1.3.1_amd64.deb is not of version 1.4.0" <<<"$out" || fail "the wrong client is not named: $out"; ok
# A pre-release, as deb (~) and rpm (Release 0.rc.1) write it.
mkdir -p "$T/pre/dist/prod/packages"; : > "$T/pre/dist/prod/packages/tapkvm-server_2.0.0~rc.1_amd64.deb"; : > "$T/pre/dist/prod/packages/tapkvm-server-2.0.0-0.rc.1.x86_64.rpm"
(cd "$T/pre" && dist_check 2.0.0-rc.1 >/dev/null) || fail "pre-release package names"; ok

# Each fault is found and named.
expect() { # expect WHAT-TO-SAY: the check must fail and say it
  local out; if out=$(dist_check 1.0.14); then fail "not caught: $1"; fi
  grep -qF "$1" <<<"$out" || fail "expected '$1' in: $out"
}
mkdir dist/x86_64-unknown-linux-musl; expect "dist/x86_64-unknown-linux-musl is outside the layout"; rmdir dist/x86_64-unknown-linux-musl; ok
mkdir dist/packages; expect "dist/packages is outside the layout"; rmdir dist/packages; ok
: > dist/sbom.cdx.json; expect "dist/sbom.cdx.json is outside the layout"; rm dist/sbom.cdx.json; ok
mkdir dist/prod/x86_64-unknown-linux-musl; expect "dist/prod/x86_64-unknown-linux-musl is outside the layout"; rmdir dist/prod/x86_64-unknown-linux-musl; ok
mkdir dist/prod/bin/x86_64-unknown-linux-musl; expect "is not a platform folder"; rmdir dist/prod/bin/x86_64-unknown-linux-musl; ok
# The riscv64 case: checksums written, binaries missing.
mkdir -p dist/prod/bin/linux-riscv64; : > dist/prod/bin/linux-riscv64/SHA256SUMS; expect "dist/prod/bin/linux-riscv64 has no binaries"; ok
echo "x" > dist/prod/bin/linux-riscv64/tapkvm-server; echo "abc  tapkvm-client" > dist/prod/bin/linux-riscv64/SHA256SUMS
expect "lists tapkvm-client, which is missing"; rm -r dist/prod/bin/linux-riscv64; ok
# Packages of an earlier version (the dev packages named 1.0.0).
: > dist/dev/packages/tapkvm-client_1.0.0_amd64.deb; expect "tapkvm-client_1.0.0_amd64.deb is not of version 1.0.14"; rm dist/dev/packages/tapkvm-client_1.0.0_amd64.deb; ok
# The firmware folder (D202): the UF2 files of the server's version, as they were built.
w=dist/prod/firmware
: > "$w/tapkvm-hid-bridge-1.0.13-pico.uf2"; expect "tapkvm-hid-bridge-1.0.13-pico.uf2 is not of version 1.0.14"; rm "$w/tapkvm-hid-bridge-1.0.13-pico.uf2"; ok
: > "$w/tapkvm-hid-bridge-1.0.13-licenses.txt"; expect "tapkvm-hid-bridge-1.0.13-licenses.txt is not of version 1.0.14"; rm "$w/tapkvm-hid-bridge-1.0.13-licenses.txt"; ok
: > "$w/bridge.elf"; expect "$w/bridge.elf is outside the layout"; rm "$w/bridge.elf"; ok
cp "$w/tapkvm-hid-bridge-1.0.14-pico.uf2" "$T/keep.uf2"
echo changed >> "$w/tapkvm-hid-bridge-1.0.14-pico.uf2"; expect "$w: SHA256SUMS does not match"; ok
cp "$T/keep.uf2" "$w/tapkvm-hid-bridge-1.0.14-pico.uf2"
mv "$w/SHA256SUMS" "$T/keep.sums"; expect "$w has no SHA256SUMS"; mv "$T/keep.sums" "$w/SHA256SUMS"; ok
# A whole build clears the programs and the firmware of the build before it, so that no file of
# an old version stops the packages. It keeps the folders that it uses again.
(
  mkdir -p "$T/clear" && cd "$T/clear" && mkdir -p dist/prod/bin/{linux-x86_64,linux-armv7} dist/prod/firmware dist/prod/packages dist/dev/bin/linux-x86_64
  dist_clear_build prod dist/prod/bin/linux-armv7
  [ "$(find dist -mindepth 2 -type d | sort | tr '\n' ' ')" = "dist/dev/bin dist/dev/bin/linux-x86_64 dist/prod/bin dist/prod/bin/linux-armv7 dist/prod/packages " ]
) || fail "dist_clear_build"; ok
# shellcheck disable=SC2016  # the pattern matches a literal $ in the script
grep -q '^  dist_clear_build "$VARIANT"' "$REPO/scripts/build-all.sh" || fail "scripts/build-all.sh does not clear the old firmware"; ok

# scripts/paths.sh: a script can go to another folder and still find the programs, also with the
# relative target folder that GitHub sets (.github/workflows/ci.yml).
# shellcheck disable=SC2016  # the shell that this starts expands the variables
target_dir() { env CARGO_TARGET_DIR="$1" "$2" -c 'cd / && . "$0/scripts/paths.sh" && echo "$CARGO_TARGET_DIR"' "$REPO"; }
SHELLS=(bash); if command -v zsh >/dev/null; then SHELLS+=(zsh); fi
for s in "${SHELLS[@]}"; do
  [ "$(target_dir target "$s")" = "$REPO/target" ] || fail "a relative target folder in $s: $(target_dir target "$s")"
  [ "$(target_dir /some/where "$s")" = /some/where ] || fail "a full target folder in $s: $(target_dir /some/where "$s")"
done; ok

# scripts/build-firmware.sh with a stand-in for cargo. The program that it "builds" has the real
# folder of the project in it, unless the caller maps that folder away.
B="$T/real/project"; mkdir -p "$B/scripts/lib" "$B/firmware/tapkvm-hid-bridge" "$B/firmware/tapkvm-hid-starter" "$B/firmware/arduino/tapkvm_hid_bridge" "$B/bin"
echo "// the sketch" > "$B/firmware/arduino/tapkvm_hid_bridge/tapkvm_hid_bridge.ino"
cp "$REPO/scripts/build-firmware.sh" "$B/scripts/"; cp "$REPO/scripts/lib/dist.sh" "$B/scripts/lib/"
# shellcheck disable=SC2016  # the variable expands in the script that this writes
printf 'export CARGO_HOME=/no/cargo CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/no/target}"\n' > "$B/scripts/rust-env.sh"
printf '#!/bin/sh\necho 1.0.14\n' > "$B/scripts/lib/version.sh"
printf 'version = "1.0.14"\n' > "$B/firmware/tapkvm-hid-bridge/Cargo.toml"
printf '#!/bin/sh\necho "host: here"\n' > "$B/bin/rustc"
printf '#!/bin/sh\nprintf "thumbv6m-none-eabi\\nthumbv8m.main-none-eabihf\\n"\n' > "$B/bin/rustup"
cat > "$B/bin/cargo" <<'STUB'
#!/bin/bash
if [ "$1" = build ]; then
  crate=${PWD##*/}
  while [ "$1" != --target ]; do shift; done
  real=$(cd ../.. && pwd -P); name=$real/src
  case "$*" in *"--remap-path-prefix=$real=/tapkvm"*) name=/tapkvm/src ;; esac
  mkdir -p "$CARGO_TARGET_DIR/$2/release" && echo "$name" > "$CARGO_TARGET_DIR/$2/release/$crate"
elif [ "$2 $3" = "uf2 make" ]; then cp "$5" "$6"
elif [ "$2 $3" = "firmware same" ]; then [ ! -e old-firmware ]
elif [ "$2 $3" = "notices --firmware" ]; then echo licences > "$4"; fi
STUB
chmod +x "$B/scripts/lib/version.sh" "$B/bin"/*
ln -s "$T/real" "$T/link"
# A release never has signed firmware that is not made from its sources. A check only says it.
: > "$B/old-firmware"
out=$(cd "$B" && PATH="$B/bin:$PATH" CARGO_TARGET_DIR=target bash scripts/build-firmware.sh 2>&1) && fail "old signed firmware went into the files"; ok
grep -q "firmware/signed/pico.bin is not the firmware of these sources" <<<"$out" || fail "the old firmware is not named: $out"; ok
out=$(cd "$B" && PATH="$B/bin:$PATH" CARGO_TARGET_DIR=target bash scripts/build-firmware.sh --check 2>&1) || fail "--check stops at old signed firmware: $out"; ok
grep -q "the release needs it signed again" <<<"$out" || fail "--check does not say it: $out"; ok
rm "$B/old-firmware"
# GitHub sets a target folder that is relative to the project (.github/workflows/ci.yml).
out=$(cd "$B" && PATH="$B/bin:$PATH" CARGO_TARGET_DIR=target bash scripts/build-firmware.sh 2>&1) || fail "the firmware with a relative target folder: $out"; ok
[ -d "$B/target/thumbv6m-none-eabi" ] && [ ! -e "$B/firmware/tapkvm-hid-bridge/target" ] || fail "the firmware was not built into the target folder of the project"; ok
[ "$(find "$B/dist/prod/firmware" -type f -printf '%f\n' | LC_ALL=C sort | xargs)" = "SHA256SUMS tapkvm-hid-bridge-1.0.14-arduino.ino tapkvm-hid-bridge-1.0.14-licenses.txt tapkvm-hid-bridge-1.0.14-pico.uf2 tapkvm-hid-bridge-1.0.14-pico2.uf2" ] || fail "the files of the firmware: $(ls "$B/dist/prod/firmware")"; ok
(cd "$B" && dist_check 1.0.14) || fail "the firmware folder that the script makes"; ok
[ "$(head -2 "$B/dist/prod/firmware/tapkvm-hid-bridge-1.0.14-arduino.ino" | cut -c1-18 | xargs)" = "// Version 1.0.14. // the sketch" ] || fail "the sketch has no version in its first line"; ok
out=$(cd "$T/link/project" && PATH="$B/bin:$PATH" CARGO_TARGET_DIR="$T/fwtarget" bash scripts/build-firmware.sh 2>&1) || fail "the firmware in a folder behind a link: $out"
! grep -rqF "$T/real" "$B/dist/prod/firmware" || fail "the firmware has a folder name of this PC in it"; ok
# scripts/vendor.sh: the config that it writes is also valid in firmware/, so it needs those crates too.
mkdir -p "$T/vendor/scripts/lib" "$T/vendor/.cargo" "$T/vendor/bin"; cp "$REPO/scripts/vendor.sh" "$T/vendor/scripts/"; : > "$T/vendor/.cargo/config.toml"
printf '#!/bin/sh\necho "$*" > args; mkdir -p vendor/a\n' > "$T/vendor/bin/cargo"; chmod +x "$T/vendor/bin/cargo"
(cd "$T/vendor" && PATH="$T/vendor/bin:$PATH" bash scripts/vendor.sh >/dev/null 2>&1) || fail "vendor.sh with a stand-in for cargo"
grep -qF -e "--sync firmware/tapkvm-hid-bridge/Cargo.toml --sync firmware/tapkvm-hid-starter/Cargo.toml" "$T/vendor/args" || fail "vendor.sh leaves out the crates of the firmware: $(cat "$T/vendor/args")"; ok

# A release folder: only its signed, listed files.
: > dist/release/1.0.13/notes.txt; expect "dist/release/1.0.13/notes.txt is not in dist/release/1.0.13/SHA256SUMS"; rm dist/release/1.0.13/notes.txt; ok
mkdir dist/release/1.0.12; : > dist/release/1.0.12/x.deb; expect "dist/release/1.0.12 has no signed SHA256SUMS"; rm -r dist/release/1.0.12; ok
# A release GitHub built (D160) has a second signed list, SHA256SUMS-desktop,
# for the Windows, macOS and Android files (the 1.0.18 draft, downloaded,
# failed this check). Files on it belong; one on neither list still does not.
r=dist/release/1.0.13
echo apk > "$r/tapkvm-android-1.0.13.apk"; (cd "$r" && sha256sum tapkvm-android-1.0.13.apk > SHA256SUMS-desktop && echo sig > SHA256SUMS-desktop.sig)
out=$(dist_check 1.0.14) || fail "a release with SHA256SUMS-desktop fails: $out"; ok
: > "$r/stray.apk"; expect "$r/stray.apk is not in $r/SHA256SUMS"; rm "$r/stray.apk"
rm "$r/SHA256SUMS-desktop.sig"; expect "$r/SHA256SUMS-desktop has no signature"
rm "$r/tapkvm-android-1.0.13.apk" "$r/SHA256SUMS-desktop"; ok
out=$(dist_check 1.0.14) || fail "clean again: $out"

# The real project's scripts use the layout: no script writes or reads the old folders
# (the docs check and its test name the old paths on purpose, to find them in docs).
cd "$REPO"
# shellcheck disable=SC2016  # the pattern matches a literal $ in the scripts
old=$(git grep -nE 'dist/(packages|dev/[a-z0-9_]+-|macos|[a-z0-9_]+-(unknown|pc)-)|dist/\$(T|t|TARGET|GUI|host)\b|"dist/\$' -- scripts packaging Makefile .github xtask crates ':!scripts/lib/test-dist.sh' ':!scripts/lib/dist.sh' ':!scripts/lib/check-docs.sh' ':!scripts/lib/test-docs.sh' || true)
[ -z "$old" ] || fail "old dist/ paths still used:
$old"; ok

# build-all.sh: the servers and clients each name builds (TAPKVM_BUILD_PLAN_ONLY: nothing built).
plan() { TAPKVM_BUILD_PLAN_ONLY=1 scripts/build-all.sh "$@" | grep -E '^(target|client|app) ' | sort | tr '\n' ' '; }
got=$(plan linux-x86_64); [ "$got" = "client x86_64-unknown-linux-gnu target x86_64-unknown-linux-musl " ] || fail "linux-x86_64: the PC's server and client, got: $got"
[ "$(plan pc)" = "$got" ] || fail "pc is linux-x86_64"; ok
got=$(plan --no-gui linux-x86_64); [ "$got" = "target x86_64-unknown-linux-musl " ] || fail "--no-gui linux-x86_64: the server only, got: $got"; ok
got=$(plan pi-3); [ "$got" = "client aarch64-unknown-linux-gnu client armv7-unknown-linux-gnueabihf target aarch64-unknown-linux-musl target armv7-unknown-linux-musleabihf " ] || fail "pi-3: the ARM servers and clients, got: $got"; ok
got=$(plan android); [ "$got" = "app android " ] || fail "android: the Android app only (scripts/build-android.sh, D157), got: $got"; ok
got=$(plan android linux-x86_64); [ "$got" = "app android client x86_64-unknown-linux-gnu target x86_64-unknown-linux-musl " ] || fail "android with a platform, got: $got"; ok
got=$(plan x86_64-unknown-linux-musl); [ "$got" = "target x86_64-unknown-linux-musl " ] || fail "a target name: its server only, got: $got"; ok
got=$(plan); [ "$(grep -o 'target ' <<<"$got" | wc -l)" = 6 ] && [ "$(grep -o 'client ' <<<"$got" | wc -l)" = 3 ] || fail "a whole build: 6 targets and 3 clients, got: $got"; ok
# The gate's distribution tests build and package the commit under test (D146): without
# --pkgs they took dist/release/<version>, the published release before a version bump.
grep -qE '^st_distros\(\) \{.*scripts/test-distros\.sh --pkgs build ' scripts/check.sh || fail "scripts/check.sh --distros must test this commit's packages (--pkgs build)"
# shellcheck disable=SC2016  # the pattern matches a literal $ in the script
sed -n '/^if \[ "\$PKGS" = build \]/,/^fi/p' scripts/test-distros.sh | grep -q ' scripts/build-all\.sh linux-x86_64$' || fail "test-distros.sh --pkgs build must build linux-x86_64 (server and client)"; ok
# macOS is Apple Silicon only (D147): no Intel or universal target, set or file comes back.
# (Lines naming D147, and the tests named below, check that such a set is refused.)
mac=$(git grep -nE 'x86_64-apple-darwin|macos-(intel|universal)|lipo( |$)|-(intel|universal)\.dmg' -- scripts packaging Makefile .github xtask crates deny.toml ':!scripts/lib/test-dist.sh' ':!scripts/lib/test-ci.sh' ':!scripts/lib/test-release.sh' ':!crates/tapkvm-server/src/tests/api.rs' | grep -v 'D147' || true)
[ -z "$mac" ] || fail "an Intel or universal macOS build is back (D147):
$mac"; ok
# The Linux client's two builds (D153): the main one linked for glibc 2.36, and
# tapkvm-client-compat linked for 2.17 for older systems. Each needs at most
# what it is linked for; build-all.sh builds and checks both, package.sh and
# release.sh ship both under their own names.
[ "${CLIENT_GLIBC:-}" = 2.36 ] || fail "CLIENT_GLIBC (scripts/lib/dist.sh) is '${CLIENT_GLIBC:-}', not 2.36 (D153)"
[ "${CLIENT_COMPAT_GLIBC:-}" = 2.17 ] || fail "CLIENT_COMPAT_GLIBC (scripts/lib/dist.sh) is '${CLIENT_COMPAT_GLIBC:-}', not 2.17 (D153)"
G=$(mktemp -d); printf 'x GLIBC_2.2.5 y GLIBC_2.17 z GLIBC_2.14 ' > "$G/old"; printf 'x GLIBC_2.17 GLIBC_2.34 ' > "$G/new"
[ "$(client_glibc "$G/old")" = 2.17 ] || fail "client_glibc: the newest version named, got $(client_glibc "$G/old")"
out=$(client_glibc_check "$G/old" 2.17 2>&1) || fail "a client needing glibc 2.17 was refused for 2.17: $out"
out=$(client_glibc_check "$G/new" 2.36 2>&1) || fail "a client needing glibc 2.34 was refused for 2.36: $out"
out=$(client_glibc_check "$G/new" 2.17 2>&1) && fail "a client needing glibc 2.34 passed for 2.17"
{ grep -q "2.34" <<<"$out" && grep -q "2.17" <<<"$out"; } || fail "the refusal names what it needs and the limit: $out"
rm -rf "$G"
# shellcheck disable=SC2016  # the patterns match a literal $ in the scripts
{ grep -q '\$T\.\$CLIENT_GLIBC"' scripts/build-all.sh && grep -q '\$T\.\$CLIENT_COMPAT_GLIBC"' scripts/build-all.sh; } \
  || fail "build-all.sh does not link the clients for \$CLIENT_GLIBC and \$CLIENT_COMPAT_GLIBC"
grep -q 'TAPKVM_CLIENT_COMPAT=1' scripts/build-all.sh || fail "build-all.sh does not tell the compat build what it is (TAPKVM_CLIENT_COMPAT=1)"
[ "$(grep -c 'client_glibc_check ' scripts/build-all.sh)" -ge 2 ] || fail "build-all.sh does not check both clients' C library"
grep -q 'tapkvm-client-compat' scripts/build-all.sh || fail "build-all.sh does not write tapkvm-client-compat"
! grep -q '^client_glibc()' scripts/package.sh || fail "package.sh has its own client_glibc: use scripts/lib/dist.sh's"
grep -q 'tapkvm-client-compat' scripts/package.sh || fail "package.sh makes no tapkvm-client-compat package"
grep -q 'tapkvm-client-compat' scripts/release.sh || fail "release.sh ships no compat tarball"
# shellcheck disable=SC2016  # the pattern matches a literal $ in the script
grep -qE '"\$P/linux-armv7/tapkvm-client-compat"( \\|; do)$' scripts/release.sh || fail "release.sh does not need the compat clients in a whole release"
# D194: nothing is built for ARMv6, and its names are errors, not an ARMv7 build.
! dist_platform arm-unknown-linux-musleabihf 2>/dev/null || fail "ARMv6 has a platform folder"
! dist_target linux-armv6 2>/dev/null || fail "linux-armv6 has a target"
! grep -qE 'armv6|arm-unknown' scripts/build-all.sh scripts/package.sh scripts/release.sh || fail "a build script still names ARMv6"
grep -qF -- "-linux-\$H-compat.tar.gz" scripts/lib/check-versions.sh || fail "check-versions.sh does not check the compat client's version"
got=$(plan pi-3); [ "$got" = "client aarch64-unknown-linux-gnu client armv7-unknown-linux-gnueabihf target aarch64-unknown-linux-musl target armv7-unknown-linux-musleabihf " ] \
  || fail "pi-3: the plan is unchanged by the second build (it is part of each client job), got: $got"; ok
# The x64 clients have the assembly of OpenH264 (1.6.0): without nasm its build goes on
# with no assembly, and only the speed says so.
A=$(mktemp -d); mkdir -p "$A/full/x/out" "$A/part/x/out" "$A/part/y/out" "$A/none"
printf 'sym IdctResAddPred_sse2 McHorVer20_avx2 ' | tee "$A/full/x/out/libopenh264_decoder.a" > "$A/part/x/out/libopenh264_decoder.a"
printf 'sym IdctResAddPred_c ' > "$A/part/y/out/libopenh264_common.a"
out=$(openh264_asm_check "$A/full" 2>&1) || fail "an OpenH264 with assembly was refused: $out"
out=$(openh264_asm_check "$A/part" 2>&1) && fail "an OpenH264 without assembly passed"
{ grep -q "libopenh264_common.a" <<<"$out" && grep -q "nasm" <<<"$out"; } || fail "the refusal names the file and nasm: $out"
! openh264_asm_check "$A/none" 2>/dev/null || fail "a build with no OpenH264 passed"
rm -rf "$A"
[ "$(grep -c 'openh264_asm_check ' scripts/build-all.sh)" -ge 3 ] || fail "build-all.sh does not check the assembly of all three x64 clients"
grep -qE '\bnasm\b' <(grep -v '^#' docker/cross.Dockerfile) || fail "the build image has no nasm"; ok
# The Windows setup program takes its files from the zip (D219). Windows builds that zip without
# scripts/build-all.sh, so the list of parts (SBOM) can be absent before.
W=$(mktemp -d); echo program > "$W/client.exe"
out=$(scripts/package.sh windows --exe "$W/client.exe" --arch x64 --out "$W/out" 2>&1) || fail "scripts/package.sh windows: $out"
files=$(python3 -I -c 'import sys, zipfile; print("\n".join(n.split("/", 1)[1] for n in zipfile.ZipFile(sys.argv[1]).namelist()))' "$W"/out/tapkvm-client-*-windows-x64.zip)
needs=$(sed -n 's/^Source: "{#SourceDir}\\\([^"]*\)".*/\1/p' packaging/windows/tapkvm.iss)
rm -rf "$W"
[ "$(grep -c . <<<"$needs")" -ge 4 ] || fail "no Source lines found in tapkvm.iss"
while IFS= read -r f; do grep -qxF "$f" <<<"$files" || fail "the setup program needs $f, and the Windows zip does not have it"; done <<<"$needs"; ok
echo "dist layout: $n checks passed"
