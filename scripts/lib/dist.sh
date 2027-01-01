# shellcheck shell=bash
# The dist/ layout (D142): the one place that knows it. Sourced by the build,
# package, release, deploy and test scripts; scripts/lib/test-dist.sh tests it.
#
#   dist/prod/                  production builds (scripts/build-all.sh)
#     bin/<platform>/           tapkvm-server (Linux), tapkvm-client (the client
#                               where one is built: Linux x64, ARM64, ARMv7, with
#                               tapkvm-client-compat for older systems, D153;
#                               tapkvm-client.exe on Windows; tapkvm-android.apk
#                               in bin/android, D157), SHA256SUMS, VARIANT
#     packages/                 .deb, .rpm, zips (scripts/package.sh)
#     firmware/                 the keyboard-bridge firmware, one .uf2 for each board, licences, SHA256SUMS
#                               (scripts/build-firmware.sh, D202)
#     PLATFORMS.md              which folder is for which device
#     sbom.cdx.json             what every binary is made of
#   dist/dev/                   the same for development builds (--variant dev)
#   dist/release/<part>-<version>/  signed, publishable releases (scripts/release.sh)
#
# <platform> uses the release's names: linux-armv7, linux-aarch64, linux-riscv64, linux-x86_64, windows-x64,
# windows-arm64, and on a Mac macos-apple-silicon (Apple Silicon only, D147);
# android holds the Android app, one APK for every phone (scripts/build-android.sh).

DIST_VARIANTS="prod dev"
DIST_PLATFORMS="linux-armv7 linux-aarch64 linux-riscv64 linux-x86_64 windows-x64 windows-arm64 macos-apple-silicon android"

# dist_platform TARGET: the platform folder name of a Rust target.
dist_platform() {
  case "$1" in
    armv7-unknown-linux-musleabihf | armv7-unknown-linux-gnueabihf) echo linux-armv7 ;;
    aarch64-unknown-linux-musl | aarch64-unknown-linux-gnu) echo linux-aarch64 ;;
    riscv64gc-unknown-linux-musl) echo linux-riscv64 ;;
    x86_64-unknown-linux-musl | x86_64-unknown-linux-gnu) echo linux-x86_64 ;;
    x86_64-pc-windows-gnu) echo windows-x64 ;;
    aarch64-pc-windows-gnullvm) echo windows-arm64 ;;
    *) echo "dist_platform: unknown target '$1'" >&2; return 1 ;;
  esac
}

# dist_target PLATFORM: the Rust target of the static (musl or Windows) build.
dist_target() {
  case "$1" in
    linux-armv7) echo armv7-unknown-linux-musleabihf ;;
    linux-aarch64) echo aarch64-unknown-linux-musl ;;
    linux-riscv64) echo riscv64gc-unknown-linux-musl ;;
    linux-x86_64) echo x86_64-unknown-linux-musl ;;
    windows-x64) echo x86_64-pc-windows-gnu ;;
    windows-arm64) echo aarch64-pc-windows-gnullvm ;;
    *) echo "dist_target: unknown platform '$1'" >&2; return 1 ;;
  esac
}

# dist_variant_dir VARIANT: dist/prod or dist/dev.
dist_variant_dir() {
  case "$1" in prod | dev) echo "dist/$1" ;; *) echo "dist: variant must be prod or dev, not '$1'" >&2; return 1 ;; esac
}

# dist_bin VARIANT TARGET-OR-PLATFORM: the binaries' folder.
dist_bin() {
  local p="$2"
  case " $DIST_PLATFORMS " in *" $p "*) ;; *) p=$(dist_platform "$2") || return 1 ;; esac
  local d; d=$(dist_variant_dir "$1") || return 1
  echo "$d/bin/$p"
}

# dist_packages VARIANT: the packages' folder.
dist_packages() { local d; d=$(dist_variant_dir "$1") || return 1; echo "$d/packages"; }

# dist_firmware VARIANT: the folder of the keyboard-bridge firmware.
dist_firmware() { local d; d=$(dist_variant_dir "$1") || return 1; echo "$d/firmware"; }
# dist_clear_build VARIANT [FOLDER...]: remove the programs and the firmware of the build
# before, but keep each FOLDER of bin/.
dist_clear_build() {
  local d root k keep; root=$(dist_variant_dir "$1") || return 1; shift
  for d in "$root/bin"/*; do
    [ -e "$d" ] || continue
    keep=0; for k in "$@"; do [ "$d" = "$k" ] && keep=1; done
    [ "$keep" = 1 ] || rm -rf "$d"
  done
  rm -rf "$root/firmware"
}

# dist_check [SERVER-VERSION [CLIENT-VERSION]]: every file in dist/ is where the layout puts it, every
# binaries folder has its binaries, and (with versions) every package in a
# packages folder is of the version of its part (D190; one version given: of both). Prints what is wrong; returns 1 if
# anything is. Run from the project folder.
dist_check() {
  local sv="${1:-}" cv="${2:-${1:-}}" want bad=0 e v sub p f name deb rpm r
  [ -d dist ] || return 0
  for e in dist/* dist/.[!.]*; do
    [ -e "$e" ] || continue
    case "${e#dist/}" in prod | dev | release) ;; *) echo "dist: $e is outside the layout (dist/prod, dist/dev, dist/release)"; bad=1 ;; esac
  done
  for v in $DIST_VARIANTS; do
    [ -d "dist/$v" ] || continue
    for sub in "dist/$v"/* "dist/$v"/.[!.]*; do
      [ -e "$sub" ] || continue
      case "${sub##*/}" in bin | packages | firmware | PLATFORMS.md | sbom.cdx.json) ;; *) echo "dist: $sub is outside the layout"; bad=1 ;; esac
    done
    for p in "dist/$v/bin"/* "dist/$v/bin"/.[!.]*; do
      [ -e "$p" ] || continue
      name=${p##*/}
      case " $DIST_PLATFORMS " in *" $name "*) ;; *) echo "dist: $p is not a platform folder ($DIST_PLATFORMS)"; bad=1; continue ;; esac
      if ! ls "$p"/tapkvm-* >/dev/null 2>&1; then echo "dist: $p has no binaries"; bad=1; continue; fi
      f="$p/SHA256SUMS"
      [ -f "$f" ] || { echo "dist: $p has no SHA256SUMS"; bad=1; continue; }
      while read -r _ name; do
        [ -f "$p/${name#\*}" ] || { echo "dist: $p/SHA256SUMS lists ${name#\*}, which is missing"; bad=1; }
      done < "$f"
    done
    if [ -d "dist/$v/firmware" ]; then
      p="dist/$v/firmware"
      for f in "$p"/* "$p"/.[!.]*; do
        [ -e "$f" ] || continue
        case "${f##*/}" in
          SHA256SUMS) ;;
          tapkvm-hid-bridge-*-pico.uf2 | tapkvm-hid-bridge-*-pico2.uf2 | tapkvm-hid-bridge-*-arduino.ino | tapkvm-hid-bridge-*-licenses.txt)
            case "$f" in
              *"-hid-bridge-${sv:-*}-pico.uf2" | *"-hid-bridge-${sv:-*}-pico2.uf2" | *"-hid-bridge-${sv:-*}-arduino.ino" | *"-hid-bridge-${sv:-*}-licenses.txt") ;;
              *) [ -z "$sv" ] || { echo "dist: $f is not of version $sv (left over from an earlier build?)"; bad=1; } ;;
            esac ;;
          *) echo "dist: $f is outside the layout"; bad=1 ;;
        esac
      done
      if [ ! -f "$p/SHA256SUMS" ]; then echo "dist: $p has no SHA256SUMS"; bad=1
      elif ! (cd "$p" && if command -v sha256sum >/dev/null; then sha256sum -c SHA256SUMS; else shasum -a 256 -c SHA256SUMS; fi) >/dev/null 2>&1; then
        echo "dist: $p: SHA256SUMS does not match the files"; bad=1
      fi
    fi
    if [ -n "$sv" ] && [ -d "dist/$v/packages" ]; then
      for f in "dist/$v/packages"/*; do
        [ -f "$f" ] || continue
        name=${f##*/}
        case "$name" in SHA256SUMS | SHA256SUMS.sig | sbom.cdx.json) continue ;; esac
        case "$name" in tapkvm-server*) want=$sv ;; *) want=$cv ;; esac
        # The version as each package format writes it (scripts/package.sh, D90).
        deb=${want%%+*}; deb=${deb/-/\~}; rpm=${want%%[-+]*}
        case "$name" in
          *"_${deb}_"* | *"-${rpm}-"* | *"-$want-"* | *"-$want."*) ;;
          *) echo "dist: $f is not of version $want (left over from an earlier build?)"; bad=1 ;;
        esac
      done
    fi
  done
  # A release folder holds only what it publishes: every file in its signed
  # SHA256SUMS, and the list and its signature. A release GitHub built (D160)
  # also has SHA256SUMS-desktop (Windows, macOS, Android), signed the same way.
  for r in dist/release/*/; do
    [ -d "$r" ] || continue
    r=${r%/}
    if [ ! -f "$r/SHA256SUMS" ] || [ ! -f "$r/SHA256SUMS.sig" ]; then echo "dist: $r has no signed SHA256SUMS"; bad=1; continue; fi
    local lists="$r/SHA256SUMS"
    if [ -f "$r/SHA256SUMS-desktop" ]; then
      [ -f "$r/SHA256SUMS-desktop.sig" ] || { echo "dist: $r/SHA256SUMS-desktop has no signature"; bad=1; }
      lists="$lists $r/SHA256SUMS-desktop"
    fi
    for f in "$r"/* "$r"/.[!.]*; do
      [ -e "$f" ] || continue
      name=${f##*/}
      case "$name" in SHA256SUMS | SHA256SUMS.sig | SHA256SUMS-desktop | SHA256SUMS-desktop.sig) continue ;; esac
      # shellcheck disable=SC2086 # lists: one or two file names, no spaces
      awk '{sub(/^\*/, "", $2); print $2}' $lists | grep -qxF "$name" || { echo "dist: $f is not in $r/SHA256SUMS (not part of the release)"; bad=1; }
    done
  done
  return "$bad"
}

# The Linux client's two builds (D153): tapkvm-client linked for glibc 2.36
# (Debian 12, Ubuntu 22.04 and newer: it needs 2.35), and tapkvm-client-compat
# linked for glibc 2.17 for older systems (Rocky Linux 8, Ubuntu 18.04, Amazon
# Linux 2), shipped under its own name. The packages take the version the
# binary names (client_glibc) as their dependency.
# shellcheck disable=SC2034  # used by the scripts that source this file
CLIENT_GLIBC=2.36
# shellcheck disable=SC2034  # the same
CLIENT_COMPAT_GLIBC=2.17
# client_glibc BIN: the newest glibc version BIN names (what it needs).
client_glibc() { LC_ALL=C grep -ao 'GLIBC_[0-9][0-9.]*' "$1" | sort -uV | tail -1 | cut -d_ -f2; }
# client_glibc_check BIN LIMIT: BIN needs no glibc newer than LIMIT; else says so, returns 1.
client_glibc_check() {
  local g; g=$(client_glibc "$1")
  [ -n "$g" ] || { echo "error: $1 names no glibc version" >&2; return 1; }
  [ "$(printf '%s\n%s\n' "$g" "$2" | sort -V | tail -1)" = "$2" ] && return 0
  echo "error: $1 needs glibc $g, newer than the $2 it is built for (D153)" >&2
  return 1
}

# openh264_asm_check DIR: every OpenH264 library that was built under DIR has its x64
# assembly; else says so, returns 1. Without nasm, the crate's build goes on with no
# assembly and the client decodes more slowly (up to 1.5.1).
openh264_asm_check() {
  local f n=0
  while IFS= read -r f; do
    n=$((n + 1))
    LC_ALL=C grep -aqE '[A-Za-z0-9]_(sse2|ssse3|sse41|avx2)' "$f" && continue
    echo "error: $f has no assembly: nasm was missing when it was built. Build with nasm, after you delete $1" >&2
    return 1
  done < <(find "$1" -name 'libopenh264*.a')
  [ "$n" -gt 0 ] || { echo "error: no OpenH264 library under $1" >&2; return 1; }
}
