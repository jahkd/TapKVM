#!/usr/bin/env bash
# Release packages from already-built binaries (docs/BUILD.md § Packages).
#
#   scripts/package.sh deb [ARCH…]       # .deb for tapkvm-server + headless tapkvm-client
#                                        #   ARCH: amd64 arm64 armhf (default: every one built)
#   scripts/package.sh macos --binary PATH        # TapKVM.app (+ .dmg and ad-hoc signature on macOS)
#   scripts/package.sh windows --exe PATH [--arch x64|arm64]   # zip: exe + install.ps1
#   scripts/package.sh all               # deb for every built arch + SBOM copy
#   scripts/package.sh verify-deb [ARCH]  # install/purge test of built debs in a clean
#                                        #   debian:stable-slim container (default amd64)
#
# Options (any subcommand):
#   --version V     package version (default: workspace version from Cargo.toml)
#   --out DIR       output directory (default: dist/packages)
# Environment:
#   DEB_MAINTAINER     Maintainer field (default "TapKVM project <tapkvm@localhost>")
#   SOURCE_DATE_EPOCH  file times / reproducibility (default: last git commit time)
#   TAPKVM_DEB_DOCKER=1   build .debs with dpkg-deb from the pinned Docker image even if the host has one
#
# Inputs come from scripts/build-all.sh:
#   amd64 <- dist/x86_64-unknown-linux-musl/     arm64 <- dist/aarch64-unknown-linux-musl/
#   armhf <- dist/arm-unknown-linux-musleabihf/  (ARMv6 build: runs on every Pi incl. Zero W)
# Static musl binaries, so the .debs need no libc dependency; runtime tools
# (GStreamer, v4l-utils, NetworkManager …) are Depends/Recommends as in setup-pi.sh.
# Debs are built with `dpkg-deb --root-owner-group -Zxz` (xz: readable by every
# Debian/Raspberry Pi OS dpkg). Without dpkg-deb on the host it runs in Docker.
# Package installs never run the Pi setup: postinst prints the next step.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
umask 022
DEB_IMAGE=debian:bookworm-slim   # only when the host has no dpkg-deb (or TAPKVM_DEB_DOCKER=1)

usage() { sed -n '2,27p' "$0"; exit "${1:-0}"; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
say() { printf '\033[1;36m==> %s\033[0m\n' "$*"; }

CMD="${1:-}"; [ -n "$CMD" ] || usage 2; shift
VERSION=$(sed -n '/^\[workspace.package\]/,/^\[/ s/^version = "\(.*\)"/\1/p' Cargo.toml)
OUT=dist/packages
BINARY=""; EXE=""; WINARCH=x64; ARCHES=()
while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --binary) BINARY="$2"; shift 2 ;;
    --exe) EXE="$2"; shift 2 ;;
    --arch) WINARCH="$2"; shift 2 ;;
    -h|--help) usage ;;
    amd64|arm64|armhf) ARCHES+=("$1"); shift ;;
    *) die "unknown argument $1 (see --help)" ;;
  esac
done
[[ "$VERSION" =~ ^[0-9][A-Za-z0-9.+~-]*$ ]] || die "bad version '$VERSION'"
MAINTAINER="${DEB_MAINTAINER:-TapKVM project <tapkvm@localhost>}"
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || date +%s)}"
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-package.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

target_of() {
  case "$1" in
    amd64) echo x86_64-unknown-linux-musl ;;
    arm64) echo aarch64-unknown-linux-musl ;;
    armhf) echo arm-unknown-linux-musleabihf ;;
  esac
}

# Set every mtime to SOURCE_DATE_EPOCH so the same inputs give the same .deb.
clamp_times() { find "$1" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} + 2>/dev/null || true; }

sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

dpkg_build() { # dpkg_build <root dir> <output .deb>
  if [ -z "${TAPKVM_DEB_DOCKER:-}" ] && command -v dpkg-deb >/dev/null; then
    dpkg-deb --root-owner-group -Zxz --build "$1" "$2" >/dev/null
  else
    command -v docker >/dev/null || die "need dpkg-deb or Docker to build .deb files"
    local d; d=$(cd "$(dirname "$1")" && pwd)
    mkdir -p "$(dirname "$2")"
    local o; o=$(cd "$(dirname "$2")" && pwd)
    docker run --rm --user "$(id -u):$(id -g)" -e SOURCE_DATE_EPOCH -v "$d":/in:ro -v "$o":/out "$DEB_IMAGE" \
      dpkg-deb --root-owner-group -Zxz --build "/in/$(basename "$1")" "/out/$(basename "$2")" >/dev/null
  fi
}

write_control() { # write_control <template> <root> <arch>
  local size; size=$(du -sk --exclude=DEBIAN "$2" | cut -f1)
  sed -e "s|@VERSION@|$VERSION|" -e "s|@ARCH@|$3|" -e "s|@MAINTAINER@|$MAINTAINER|" -e "s|@SIZE@|$size|" \
    "$1" > "$2/DEBIAN/control"
}

write_copyright() { # write_copyright <dir>
  cat > "$1/copyright" <<EOF
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: tapkvm
Comment: The binary is statically linked (musl) and includes the Rust crates
 listed with their licenses in sbom.cdx.json (CycloneDX, when present) and
 in Cargo.lock of the source release. Policy: deny.toml.

Files: *
Copyright: TapKVM contributors
License: MIT
 Permission is hereby granted, free of charge, to any person obtaining a copy
 of this software and associated documentation files (the "Software"), to deal
 in the Software without restriction, including without limitation the rights
 to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 copies of the Software, and to permit persons to whom the Software is
 furnished to do so, subject to the following conditions:
 .
 The above copyright notice and this permission notice shall be included in all
 copies or substantial portions of the Software.
 .
 THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 SOFTWARE.
EOF
  chmod 0644 "$1/copyright"
  if [ -f dist/sbom.cdx.json ]; then install -m 0644 dist/sbom.cdx.json "$1/sbom.cdx.json"; fi
}

deb_server() { # deb_server <arch> <dist dir>
  local R="$WORK/tapkvm-server_$1" P=packaging/deb/tapkvm-server
  install -d -m 0755 "$R/DEBIAN" "$R/usr/bin" "$R/usr/lib/systemd/system" "$R/usr/share/tapkvm/deploy" \
    "$R/usr/share/tapkvm/scripts" "$R/usr/share/doc/tapkvm-server"
  install -m 0755 "$2/tapkvm-server" "$R/usr/bin/tapkvm-server"
  # Units: deploy/ is for the /usr/local install done by setup-pi.sh; the package
  # owns /usr/bin. Same units, adjusted paths (deploy/ itself stays unchanged).
  for u in tapkvm-server.service tapkvm-netd.service; do
    sed -e 's|/usr/local/bin/tapkvm-server|/usr/bin/tapkvm-server|g' \
        -e 's|file:///usr/local/share/doc/tapkvm/README.md|file:///usr/share/doc/tapkvm-server/README.md|' \
        "deploy/$u" > "$R/usr/lib/systemd/system/$u"
    grep -q '/usr/local' "$R/usr/lib/systemd/system/$u" && die "$u still references /usr/local"
    chmod 0644 "$R/usr/lib/systemd/system/$u"
  done
  # /usr/share/tapkvm mirrors the repo layout that scripts/setup-pi.sh expects
  # ($REPO/deploy/…), so the wrapper /usr/share/tapkvm/setup-pi.sh can run it as is.
  for f in deploy/*; do
    case "$f" in
      *.service) install -m 0644 "$R/usr/lib/systemd/system/$(basename "$f")" "$R/usr/share/tapkvm/deploy/" ;;
      *.sh) install -m 0755 "$f" "$R/usr/share/tapkvm/deploy/" ;;
      *) install -m 0644 "$f" "$R/usr/share/tapkvm/deploy/" ;;
    esac
  done
  ln -s deploy/config.example.toml "$R/usr/share/tapkvm/config.example.toml"
  install -m 0755 scripts/setup-pi.sh "$R/usr/share/tapkvm/scripts/setup-pi.sh"
  install -m 0755 "$P/setup-pi.sh" "$R/usr/share/tapkvm/setup-pi.sh"
  install -m 0644 README.md "$R/usr/share/doc/tapkvm-server/README.md"
  write_copyright "$R/usr/share/doc/tapkvm-server"
  for s in postinst prerm postrm; do install -m 0755 "$P/$s" "$R/DEBIAN/$s"; done
  write_control "$P/control.in" "$R" "$1"
  clamp_times "$R"
  dpkg_build "$R" "$OUT/tapkvm-server_${VERSION}_$1.deb"
  echo "    $OUT/tapkvm-server_${VERSION}_$1.deb"
}

deb_client() { # deb_client <arch> <dist dir>
  local R="$WORK/tapkvm-client_$1" P=packaging/deb/tapkvm-client
  install -d -m 0755 "$R/DEBIAN" "$R/usr/bin" "$R/usr/lib/systemd/system" "$R/etc/default" "$R/usr/share/doc/tapkvm-client"
  install -m 0755 "$2/tapkvm-client" "$R/usr/bin/tapkvm-client"
  install -m 0644 "$P/tapkvm-client-tv.service" "$R/usr/lib/systemd/system/tapkvm-client-tv.service"
  install -m 0644 "$P/tapkvm-client-tv.default" "$R/etc/default/tapkvm-client-tv"
  echo /etc/default/tapkvm-client-tv > "$R/DEBIAN/conffiles"
  if [ -f docs/CLIENT.md ]; then install -m 0644 docs/CLIENT.md "$R/usr/share/doc/tapkvm-client/CLIENT.md"; fi
  write_copyright "$R/usr/share/doc/tapkvm-client"
  for s in postinst prerm postrm; do install -m 0755 "$P/$s" "$R/DEBIAN/$s"; done
  write_control "$P/control.in" "$R" "$1"
  clamp_times "$R"
  dpkg_build "$R" "$OUT/tapkvm-client_${VERSION}_$1.deb"
  echo "    $OUT/tapkvm-client_${VERSION}_$1.deb"
}

cmd_deb() {
  local explicit=${#ARCHES[@]} built=0
  [ "$explicit" -gt 0 ] || ARCHES=(amd64 arm64 armhf)
  for a in "${ARCHES[@]}"; do
    local d; d="dist/$(target_of "$a")"
    if [ ! -x "$d/tapkvm-server" ]; then
      [ "$explicit" -gt 0 ] && die "$d/tapkvm-server missing: scripts/build-all.sh $(target_of "$a")"
      echo "    skip $a ($d not built)"; continue
    fi
    say "deb $a  ($d, version $VERSION)"
    file "$d/tapkvm-server" | grep -q 'statically linked' || die "$d/tapkvm-server is not a static binary"
    deb_server "$a" "$d"
    if [ -x "$d/tapkvm-client" ]; then deb_client "$a" "$d"; else echo "    skip tapkvm-client ($d/tapkvm-client missing)"; fi
    built=$((built + 1))
  done
  [ "$built" -gt 0 ] || die "no binaries in dist/: run scripts/build-all.sh first"
}

cmd_macos() {
  [ -n "$BINARY" ] || die "macos: --binary PATH (the tapkvm-client GUI build, ideally the lipo universal binary)"
  [ -f "$BINARY" ] || die "$BINARY not found"
  local BUNDLE_ID="${TAPKVM_BUNDLE_ID:-org.tapkvm.client}" stage="$WORK/macos" app
  app="$stage/TapKVM.app"
  say "TapKVM.app (version $VERSION)"
  install -d -m 0755 "$app/Contents/MacOS" "$app/Contents/Resources"
  install -m 0755 "$BINARY" "$app/Contents/MacOS/tapkvm-client"
  sed -e "s|@VERSION@|$VERSION|g" -e "s|@BUNDLE_ID@|$BUNDLE_ID|g" packaging/macos/Info.plist.in > "$app/Contents/Info.plist"
  printf 'APPL????' > "$app/Contents/PkgInfo"
  # The plist must be well-formed and name our binary (catches template mistakes on any OS).
  grep -q '@[A-Z_]*@' "$app/Contents/Info.plist" && die "Info.plist: unreplaced placeholder"
  grep -A1 '<key>CFBundleExecutable</key>' "$app/Contents/Info.plist" | grep -q '<string>tapkvm-client</string>' || die "Info.plist: CFBundleExecutable is not tapkvm-client"
  if command -v plutil >/dev/null; then plutil -lint -s "$app/Contents/Info.plist" || die "Info.plist does not parse"; fi
  rm -rf "$OUT/TapKVM.app"; cp -R "$app" "$OUT/TapKVM.app"
  if [ "$(uname -s)" = Darwin ]; then
    # Ad-hoc signature: required for arm64 binaries; not notarized (Gatekeeper asks once).
    codesign --force --deep --sign - "$OUT/TapKVM.app"
    codesign --verify --verbose "$OUT/TapKVM.app"
    ln -s /Applications "$stage/Applications"
    rm -rf "$stage/TapKVM.app"; cp -R "$OUT/TapKVM.app" "$stage/TapKVM.app"
    hdiutil create -volname "TapKVM $VERSION" -srcfolder "$stage" -ov -format UDZO "$OUT/TapKVM-$VERSION.dmg"
    echo "    $OUT/TapKVM-$VERSION.dmg"
  else
    echo "    $OUT/TapKVM.app (not signed, no .dmg: codesign/hdiutil need macOS)"
  fi
}

cmd_windows() {
  [ -n "$EXE" ] || die "windows: --exe PATH (tapkvm-client.exe GUI build)"
  [ -f "$EXE" ] || die "$EXE not found"
  case "$WINARCH" in x64|arm64) ;; *) die "--arch x64|arm64" ;; esac
  local name="tapkvm-client-$VERSION-windows-$WINARCH" d
  d="$WORK/$name"
  say "$name.zip"
  install -d "$d"
  install -m 0755 "$EXE" "$d/tapkvm-client.exe"
  # PowerShell 5.1 needs a BOM to read non-ASCII scripts; ours is ASCII, CRLF for Notepad users.
  sed 's/$/\r/' packaging/windows/install.ps1 > "$d/install.ps1"
  printf '%s\r\n' "TapKVM viewer $VERSION for Windows ($WINARCH)" "" \
    "Install for this user (no admin rights needed):" \
    "  right-click install.ps1 > Run with PowerShell, or" \
    "  powershell -ExecutionPolicy Bypass -File .\\install.ps1 [-AddToPath]" "" \
    "Uninstall: Settings > Apps > TapKVM viewer, or install.ps1 -Uninstall" "" \
    "Or just run tapkvm-client.exe from this folder." > "$d/README.txt"
  if [ -f dist/sbom.cdx.json ]; then cp dist/sbom.cdx.json "$d/"; fi
  (cd "$d" && sha256 tapkvm-client.exe install.ps1 > SHA256SUMS)
  clamp_times "$d"
  rm -f "$OUT/$name.zip"
  cargo xtask zip "$OUT/$name.zip" "$WORK/$name"   # reproducible (SOURCE_DATE_EPOCH)
  echo "    $OUT/$name.zip"
}

cmd_verify_deb() {
  local a="${ARCHES[0]:-amd64}" plat
  case "$a" in amd64) plat=linux/amd64 ;; arm64) plat=linux/arm64 ;; armhf) plat=linux/arm/v7 ;; esac
  ls "$OUT"/tapkvm-server_*_"$a".deb >/dev/null 2>&1 || die "no $OUT/tapkvm-server_*_$a.deb: scripts/package.sh deb $a"
  say "install test $a in debian:stable-slim ($plat; foreign arches need qemu binfmt)"
  docker run --rm --platform "$plat" -v "$OUT":/pkgs:ro -v "$ROOT/packaging/deb/test-install.sh":/test-install.sh:ro \
    debian:stable-slim bash /test-install.sh "$a"
  exit 0
}

case "$CMD" in
  deb) cmd_deb ;;
  verify-deb) cmd_verify_deb ;;
  macos) cmd_macos ;;
  windows) cmd_windows ;;
  all)
    cmd_deb
    if [ -f dist/sbom.cdx.json ]; then cp dist/sbom.cdx.json "$OUT/"; fi ;;
  -h|--help) usage ;;
  *) die "unknown command $CMD (see --help)" ;;
esac
sums() { # SHA256SUMS over the plain files in $OUT
  local files=() f
  for f in *; do if [ -f "$f" ] && [ "$f" != SHA256SUMS ]; then files+=("$f"); fi; done
  if [ ${#files[@]} -gt 0 ]; then sha256 "${files[@]}" > SHA256SUMS; fi
}
(cd "$OUT" && sums)
echo "done: $OUT/ (SHA256SUMS updated)"
