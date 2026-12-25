#!/usr/bin/env bash
# Release packages from already-built binaries (docs/BUILD.md § Packages).
#
#   scripts/package.sh deb [ARCH…]       # .deb for tapkvm-server, and tapkvm-client (the
#                                        #   client, D144) where one is built
#                                        #   ARCH: amd64 arm64 armhf riscv64 (default: every one built)
#   scripts/package.sh rpm [ARCH…]       # .rpm, same contents (rpmbuild, or Rocky Linux 9 in Docker, D91)
#   scripts/package.sh macos --binary PATH        # TapKVM.app (+ .dmg and ad-hoc signature on macOS)
#   scripts/package.sh windows --exe PATH [--arch x64|arm64]   # zip: exe + install.ps1
#   scripts/package.sh all               # deb and rpm for every built arch + SBOM copy
#   scripts/package.sh verify-deb [ARCH]  # install/purge test of built debs in a clean
#                                        #   debian:stable-slim container (default amd64)
#   scripts/package.sh verify-rpm [ARCH]  # the same for the rpms, in rockylinux:9
#
# Options (any subcommand):
#   --variant V     prod (default) or dev (D104): reads dist/<variant>/bin/, writes
#                   dist/<variant>/packages/; dev names the server package tapkvm-server-dev
#                   (conflicts with tapkvm-server, so the two can't be installed together)
#   --part P        server or client: deb and rpm make only that part's packages (default: both)
#                   Each part's version is its own (scripts/lib/version.sh, D190)
#   --out DIR       output directory (default: dist/<variant>/packages; scripts/lib/dist.sh)
# Environment:
#   DEB_MAINTAINER     Maintainer field (default: PROJECT_MAINTAINER in packaging/project.env)
#   PROJECT_URL        rpm URL / deb Homepage (default: packaging/project.env; empty = left out)
#   SOURCE_DATE_EPOCH  file times / reproducibility (default: last git commit time)
#   TAPKVM_DEB_DOCKER=1   build .debs with dpkg-deb from the pinned Docker image even if the host has one
#
# Inputs come from scripts/build-all.sh, in dist/<variant>/bin/:
#   amd64 <- linux-x86_64/     arm64 <- linux-aarch64/     riscv64 <- linux-riscv64/
#   armhf <- linux-armv6/ (ARMv6 build: runs on every Pi incl. Zero W); its
#   client (ARMv7 and up) <- linux-armv7/tapkvm-client. The client is built
#   for amd64, arm64 and armhf (not riscv64).
# Building packages for an architecture first removes that architecture's
# earlier packages from the output folder, of any version.
# The server is a static musl binary, so its .deb needs no libc dependency; runtime tools
# (GStreamer, v4l-utils, NetworkManager …) are Depends/Recommends as in setup-pi.sh.
# Debs are built with `dpkg-deb --root-owner-group -Zxz` (xz: readable by every
# Debian/Raspberry Pi OS dpkg). Without dpkg-deb on the host it runs in Docker.
# Package installs never run the Pi setup: postinst prints the next step.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
umask 022
DEB_IMAGE=debian:bookworm-slim   # only when the host has no dpkg-deb (or TAPKVM_DEB_DOCKER=1)
RPM_IMAGE=rockylinux:9           # the rpm install test (supported to 2032)
RPM_BUILDER=tapkvm-rpm:el9           # docker/rpm.Dockerfile (Rocky Linux 9 + rpm-build), built on first use

usage() { sed -n '2,34p' "$0"; exit "${1:-0}"; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
say() { printf '\033[1;36m==> %s\033[0m\n' "$*"; }

CMD="${1:-}"; [ -n "$CMD" ] || usage 2; shift
PART=""
OUT=""
VARIANT=prod
BINARY=""; EXE=""; WINARCH=x64; ARCHES=()
while [ $# -gt 0 ]; do
  case "$1" in
    --part) PART="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --variant) VARIANT="$2"; shift 2 ;;
    --binary) BINARY="$2"; shift 2 ;;
    --exe) EXE="$2"; shift 2 ;;
    --arch) WINARCH="$2"; shift 2 ;;
    -h|--help) usage ;;
    amd64|arm64|armhf|riscv64) ARCHES+=("$1"); shift ;;
    *) die "unknown argument $1 (see --help)" ;;
  esac
done
case "$PART" in ""|server|client) ;; *) die "--part must be server or client" ;; esac
wants() { [ -z "$PART" ] || [ "$PART" = "$1" ]; }   # wants server|client: make this part's packages?
SERVER_VERSION=$(scripts/lib/version.sh server) || die "no server version"
CLIENT_VERSION=$(scripts/lib/version.sh client) || die "no client version"
# use_version server|client: the version of the package made next, in each format.
use_version() {
  case "$1" in server) VERSION=$SERVER_VERSION ;; client) VERSION=$CLIENT_VERSION ;; esac
  [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?(\+[0-9A-Za-z.]+)?$ ]] || die "bad version '$VERSION' (SemVer: 1.2.3, 1.2.3-rc.1)"
  # SemVer to each package format (D90): a pre-release sorts before the release.
  #   deb: 1.2.3-rc.1 -> 1.2.3~rc.1      rpm: Version 1.2.3, Release 0.rc.1 (a release: Release 1)
  DEB_VERSION=${VERSION%%+*}; DEB_VERSION=${DEB_VERSION/-/\~}
  RPM_VERSION=${VERSION%%[-+]*}
  case "$VERSION" in *-*) RPM_RELEASE="0.$(echo "${VERSION#*-}" | sed 's/+.*//; s/-/./g')" ;; *) RPM_RELEASE=1 ;; esac
}
use_version server; use_version client   # both are SemVer, or nothing is made
# Project URL and maintainer: packaging/project.env (D135), then the environment.
PROJECT_URL_ENV="${PROJECT_URL:-}"
# shellcheck source=../packaging/project.env
. "$ROOT/packaging/project.env"
# D138: the repository's page when no other URL is given.
PROJECT_REPO="${TAPKVM_REPO:-$PROJECT_REPO}"
[ -n "${PROJECT_URL:-}" ] || [ -z "$PROJECT_REPO" ] || PROJECT_URL="https://github.com/$PROJECT_REPO"
PROJECT_URL="${PROJECT_URL_ENV:-$PROJECT_URL}"
MAINTAINER="${DEB_MAINTAINER:-$PROJECT_MAINTAINER}"
if [ -n "$PROJECT_URL" ]; then
  DEB_URL_SED="s|^Maintainer: .*|&\nHomepage: $PROJECT_URL|"; RPM_URL_SED="s|@URL@|$PROJECT_URL|"
else
  DEB_URL_SED=""; RPM_URL_SED="/^URL:/d"
fi
# Variant (D104): where the binaries come from, where packages go, the server package's name.
# shellcheck source=scripts/lib/dist.sh
source scripts/lib/dist.sh
# shellcheck source=scripts/lib/qemu.sh
source scripts/lib/qemu.sh
case "$VARIANT" in
  prod) SERVER_PKG=tapkvm-server ;;
  dev) SERVER_PKG=tapkvm-server-dev ;;
  *) die "--variant must be prod or dev" ;;
esac
DIST=$(dist_variant_dir "$VARIANT")
OUT_DEFAULT=0; [ -n "$OUT" ] || { OUT=$(dist_packages "$VARIANT"); OUT_DEFAULT=1; }
# The binaries must be the variant asked for (build-all.sh writes VARIANT).
check_variant() { # check_variant <dist dir> server|client
  local v w key=version; [ "$2" = server ] || key=client_version
  v=$(head -1 "$1/VARIANT" 2>/dev/null || echo prod)
  [ "$v" = "$VARIANT" ] || die "$1 holds a '$v' build, not '$VARIANT': scripts/build-all.sh --variant $VARIANT"
  # D134: and the version being packaged, so an old binary never ships under a new number.
  w=$(sed -n "s/^$key=//p" "$1/VARIANT" 2>/dev/null || true)
  [ "$w" = "$VERSION" ] || die "$1: the $2 was built for version '${w:-unknown}', not $VERSION: scripts/build-all.sh --variant $VARIANT"
}
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || date +%s)}"
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-package.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

target_of() {
  case "$1" in
    amd64) echo x86_64-unknown-linux-musl ;;
    arm64) echo aarch64-unknown-linux-musl ;;
    armhf) echo arm-unknown-linux-musleabihf ;;
    riscv64) echo riscv64gc-unknown-linux-musl ;;
  esac
}
bin_of() { dist_bin "$VARIANT" "$(target_of "$1")"; }   # bin_of <deb arch>: its binaries' folder

# Set every mtime to SOURCE_DATE_EPOCH so the same inputs give the same .deb.
clamp_times() { find "$1" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} + 2>/dev/null || true; }

sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }
# `timeout` is GNU: macOS has it only with coreutils (as timeout or gtimeout).
limit() { local t secs="$1"; shift; t=$(command -v timeout || command -v gtimeout || true); if [ -n "$t" ]; then "$t" "$secs" "$@"; else "$@"; fi; }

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
  sed -e "s|@VERSION@|$DEB_VERSION|" -e "s|@ARCH@|$3|" -e "s|@MAINTAINER@|$MAINTAINER|" -e "s|@SIZE@|$size|" -e "$DEB_URL_SED" \
    "$1" > "$2/DEBIAN/control"
}

# The list of crates, with the name and version of the package's part (D190). xtask writes one
# for the whole project, with the version of one of its crates.
part_sbom() { # part_sbom server|client DEST
  [ -f "$DIST/sbom.cdx.json" ] || return 0
  jq --arg n "tapkvm-$1" --arg v "$VERSION" '.metadata.component.name = $n | .metadata.component.version = $v' "$DIST/sbom.cdx.json" > "$2"
  chmod 0644 "$2"
}
write_copyright() { # write_copyright <dir> server|client
  cat > "$1/copyright" <<EOF
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: tapkvm
Comment: The binary is statically linked (musl) and includes the Rust crates
 listed with their licenses in THIRD_PARTY_NOTICES.md and sbom.cdx.json
 (CycloneDX, when present), and in Cargo.lock of the source release.
 Policy: deny.toml.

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
  install -m 0644 THIRD_PARTY_NOTICES.md "$1/THIRD_PARTY_NOTICES.md"
  install -m 0644 LICENSE "$1/LICENSE"   # D142: LICENSE and notices in every package
  part_sbom "$2" "$1/sbom.cdx.json"
}

# The files of the server package, the same for .deb and .rpm: the binary,
# systemd units pointing at /usr/bin, and in /usr/share/tapkvm the complete
# installer tree (scripts with their steps, deploy, boards, distros, docs) from
# `cargo xtask release-tree`, the same files an update package carries (D89).
server_root() { # server_root <root dir> <dist dir>
  local R="$1"
  install -d -m 0755 "$R/usr/bin" "$R/usr/lib/systemd/system" "$R/usr/share/tapkvm" "$R/usr/share/doc/tapkvm-server"
  install -m 0755 "$2/tapkvm-server" "$R/usr/bin/tapkvm-server"
  cargo xtask release-tree "$R/usr/share/tapkvm" >/dev/null || die "cargo xtask release-tree failed"
  # Units: deploy/ is for the /usr/local install done by setup-pi.sh; the package
  # owns /usr/bin. Same units, adjusted paths.
  for u in tapkvm-server.service tapkvm-netd.service; do
    sed -e 's|/usr/local/bin/tapkvm-server|/usr/bin/tapkvm-server|g' \
        -e 's|file:///usr/local/share/doc/tapkvm/README.md|file:///usr/share/doc/tapkvm-server/README.md|' \
        "deploy/$u" > "$R/usr/lib/systemd/system/$u"
    grep -q '/usr/local' "$R/usr/lib/systemd/system/$u" && die "$u still references /usr/local"
    chmod 0644 "$R/usr/lib/systemd/system/$u"
    install -m 0644 "$R/usr/lib/systemd/system/$u" "$R/usr/share/tapkvm/deploy/$u"
  done
  ln -s deploy/config.example.toml "$R/usr/share/tapkvm/config.example.toml"
  install -m 0755 packaging/deb/tapkvm-server/setup-pi.sh "$R/usr/share/tapkvm/setup-pi.sh"
  install -m 0644 README.md "$R/usr/share/doc/tapkvm-server/README.md"
  write_copyright "$R/usr/share/doc/tapkvm-server" server
}
deb_server() { # deb_server <arch> <dist dir>
  local R="$WORK/tapkvm-server_$1" P=packaging/deb/tapkvm-server
  server_root "$R" "$2"
  install -d -m 0755 "$R/DEBIAN"
  for s in postinst prerm postrm; do install -m 0755 "$P/$s" "$R/DEBIAN/$s"; done
  write_control "$P/control.in" "$R" "$1"
  if [ "$VARIANT" = dev ]; then
    # perl, not `sed -i`: BSD (macOS) sed has another -i and no \n in replacements.
    PKG="$SERVER_PKG" perl -pi -e 's/^Package: tapkvm-server$/Package: $ENV{PKG}\nConflicts: tapkvm-server\nReplaces: tapkvm-server\nProvides: tapkvm-server/; s/^Description: /Description: DEVELOPMENT BUILD, not for production: /' "$R/DEBIAN/control"
  fi
  clamp_times "$R"
  dpkg_build "$R" "$OUT/${SERVER_PKG}_${DEB_VERSION}_$1.deb"
  echo "    $OUT/${SERVER_PKG}_${DEB_VERSION}_$1.deb"
}

# The client's files (same for .deb and .rpm; D131, D144). The program and its
# full-screen launcher, also under their names up to 1.0.14 (tapkvm-viewer,
# tapkvm-viewer-kiosk), which older screens and menus start.
client_dir() { # client_dir <deb arch>: the build folder of the client
  case "$1" in
    amd64) dist_bin "$VARIANT" linux-x86_64 ;;
    arm64) dist_bin "$VARIANT" linux-aarch64 ;;
    armhf) dist_bin "$VARIANT" linux-armv7 ;;
    *) echo /nonexistent ;;
  esac
}
# The C library the client was linked against decides where it can be installed
# (client_glibc: scripts/lib/dist.sh, D153).
client_root() { # client_root <root dir> <client dir> [binary]: the binary installed as tapkvm-client
  local R="$1" P=packaging/client B="${3:-tapkvm-client}"
  check_variant "$2" client
  install -d -m 0755 "$R/usr/bin" "$R/usr/share/applications" "$R/usr/share/doc/tapkvm-client"
  install -m 0755 "$2/$B" "$R/usr/bin/tapkvm-client"
  install -m 0755 "$P/tapkvm-client-kiosk" "$R/usr/bin/tapkvm-client-kiosk"
  ln -s tapkvm-client "$R/usr/bin/tapkvm-viewer"
  ln -s tapkvm-client-kiosk "$R/usr/bin/tapkvm-viewer-kiosk"
  sed 's|@BIN@|/usr/bin/tapkvm-client|' "$P/tapkvm.desktop" > "$R/usr/share/applications/tapkvm.desktop"
  chmod 0644 "$R/usr/share/applications/tapkvm.desktop"
  # The menu and task bar icon (D133), named "tapkvm" in the desktop entry.
  install -D -m 0644 crates/tapkvm-server/web/logo.svg "$R/usr/share/icons/hicolor/scalable/apps/tapkvm.svg"
  install -D -m 0644 crates/tapkvm-server/web/icon-512.png "$R/usr/share/icons/hicolor/512x512/apps/tapkvm.png"
  install -D -m 0644 crates/tapkvm-server/web/icon-192.png "$R/usr/share/icons/hicolor/192x192/apps/tapkvm.png"
  if [ -f docs/CLIENT.md ]; then install -m 0644 docs/CLIENT.md "$R/usr/share/doc/tapkvm-client/CLIENT.md"; fi
  write_copyright "$R/usr/share/doc/tapkvm-client" client
}
# deb_client <arch> <client dir> [compat]: tapkvm-client, or with "compat"
# tapkvm-client-compat (D153: the same client linked for glibc 2.17, for older
# systems; the two packages replace each other).
deb_client() {
  local name=tapkvm-client B=tapkvm-client other=tapkvm-client-compat P=packaging/deb/tapkvm-client g s R
  if [ "${3:-}" = compat ]; then name=tapkvm-client-compat B=tapkvm-client-compat other=tapkvm-client; fi
  R="$WORK/${name}_$1"
  client_root "$R" "$2" "$B"
  g=$(client_glibc "$2/$B"); [ -n "$g" ] || die "$2/$B: cannot tell which C library it needs"
  install -d -m 0755 "$R/DEBIAN"
  # preinst refuses ARMv6 (D134); the scripts also retire 1.0.14's TV box service (D144),
  # each for its own package.
  for s in preinst postinst postrm; do sed "s/ 1\.0\.15~ tapkvm-client -- / 1.0.15~ $name -- /" "$P/$s" > "$R/DEBIAN/$s"; chmod 0755 "$R/DEBIAN/$s"; done
  write_control "$P/control.in" "$R" "$1"
  G="$g" N="$name" O="$other" perl -pi -e 's/\@GLIBC\@/$ENV{G}/; s/\@NAME\@/$ENV{N}/; s/\@OTHER\@/$ENV{O}/' "$R/DEBIAN/control"
  if [ "$name" = tapkvm-client-compat ]; then
    sed -i 's/^Description: TapKVM client (a window, and a full-screen screen)$/Description: TapKVM client for older systems (glibc 2.17)/' "$R/DEBIAN/control"
  fi
  clamp_times "$R"
  dpkg_build "$R" "$OUT/${name}_${DEB_VERSION}_$1.deb"
  echo "    $OUT/${name}_${DEB_VERSION}_$1.deb (needs glibc $g or newer)"
}

# The picture-only player for ARMv6 (D194): a Debian package only, for Raspberry Pi OS.
deb_player() { # deb_player <dist dir>
  local R="$WORK/tapkvm-player_armhf" P=packaging/deb/tapkvm-player D=usr/share/doc/tapkvm-player x s
  check_variant "$1" client
  install -d -m 0755 "$R/DEBIAN" "$R/usr/bin" "$R/usr/lib/systemd/system" "$R/usr/lib/tapkvm-player/plugins" "$R/$D"
  install -m 0755 "$1/tapkvm-player" "$R/usr/bin/tapkvm-player"
  install -m 0644 "$P/tapkvm-player.service" "$R/usr/lib/systemd/system/tapkvm-player.service"
  for x in coreelements videoparsersbad video4linux2 kms; do
    ln -s "/usr/lib/arm-linux-gnueabihf/gstreamer-1.0/libgst$x.so" "$R/usr/lib/tapkvm-player/plugins/libgst$x.so"
  done
  install -m 0644 docs/CLIENT.md "$R/$D/CLIENT.md"
  write_copyright "$R/$D" client
  for s in postinst prerm postrm; do install -m 0755 "$P/$s" "$R/DEBIAN/$s"; done
  write_control "$P/control.in" "$R" armhf
  clamp_times "$R"
  dpkg_build "$R" "$OUT/tapkvm-player_${DEB_VERSION}_armhf.deb"
  echo "    $OUT/tapkvm-player_${DEB_VERSION}_armhf.deb"
}

# ---------------------------------------------------------------- rpm (D90)
rpm_arch() { case "$1" in amd64) echo x86_64 ;; arm64) echo aarch64 ;; armhf) echo armv7hl ;; riscv64) echo riscv64 ;; esac; }
# rpm_build <name> <arch> <root dir> <spec template>: the root is packaged as is
# (prebuilt static binaries: no build step, no stripping, no debug package).
rpm_build() {
  local name="$1" arch; arch=$(rpm_arch "$2")
  local top="$WORK/rpm-$name-$2"
  install -d "$top/SPECS" "$top/RPMS"
  local rel=(-e "s|@NAME@|tapkvm-client|" -e "s|@OTHER@|tapkvm-client-compat|")
  if [ "$name" = tapkvm-client-compat ]; then
    rel=(-e "s|@NAME@|tapkvm-client-compat|" -e "s|@OTHER@|tapkvm-client|"
         -e 's/^Summary: *TapKVM client (a window, and a full-screen screen)$/Summary:        TapKVM client for older systems (glibc 2.17)/')
  fi
  if [ "$VARIANT" = dev ] && [ "$name" = tapkvm-server ]; then
    name=$SERVER_PKG
    rel=(-e "s/^Name: *tapkvm-server$/Name:           $SERVER_PKG\nConflicts:      tapkvm-server\nProvides:       tapkvm-server = $RPM_VERSION-$RPM_RELEASE/"
         -e 's/^Summary: */Summary:        DEVELOPMENT BUILD, not for production: /')
  fi
  { sed -e "s|@VERSION@|$RPM_VERSION|" -e "s|@RELEASE@|$RPM_RELEASE|" -e "s|@ARCH@|$arch|" \
        -e "s|@MAINTAINER@|$MAINTAINER|" -e "$RPM_URL_SED" -e "s|@GLIBC@|${RPM_GLIBC:-2.17}|" ${rel[@]+"${rel[@]}"} "$4"
    echo; echo "%files"
    (cd "$3" && find . -mindepth 1 \( -type f -o -type l \) | sort | sed 's|^\.||') | while read -r f; do
      case "$f" in
        /etc/*) echo "%config(noreplace) $f" ;;
        *) echo "$f" ;;
      esac
    done
    # Directories this package owns (not shared ones like /usr/share/doc).
    (cd "$3" && for d in ./usr/share/tapkvm ./usr/share/doc/tapkvm-*; do [ ! -d "$d" ] || find "$d" -type d; done | sort | sed 's|^\.|%dir |')
  } > "$top/SPECS/$name.spec"
  # Format 4: rpm 6 makes format 6 by default, which rpm before 4.12 (Amazon
  # Linux 2) refuses. Older rpmbuilds know only format 4 and ignore this.
  local args=(-bb --define "_rpmformat 4" --target "$arch" --define "_topdir /work/top" --define "_rootdir /work/root"
              --define "_buildhost tapkvm-release" --define "use_source_date_epoch_as_buildtime 1"
              --define "clamp_mtime_to_source_date_epoch 1" "/work/top/SPECS/$name.spec")
  if [ -z "${TAPKVM_RPM_DOCKER:-}" ] && command -v rpmbuild >/dev/null; then
    rpmbuild -bb --define "_rpmformat 4" --target "$arch" --define "_topdir $top" --define "_rootdir $3" --define "_buildhost tapkvm-release" \
      --define "use_source_date_epoch_as_buildtime 1" --define "clamp_mtime_to_source_date_epoch 1" "$top/SPECS/$name.spec" >/dev/null \
      || die "rpmbuild failed for $name ($arch)"
  else
    command -v docker >/dev/null || die "need rpmbuild or Docker to build .rpm files"
    docker image inspect "$RPM_BUILDER" >/dev/null 2>&1 \
      || limit 900 docker build -q -f docker/rpm.Dockerfile -t "$RPM_BUILDER" docker >/dev/null \
      || die "could not build the rpm builder image (docker/rpm.Dockerfile)"
    limit 600 docker run --rm -e SOURCE_DATE_EPOCH -v "$top":/work/top -v "$3":/work/root:ro "$RPM_BUILDER" \
      bash -c "rpmbuild $(printf "%q " "${args[@]}") >/dev/null; chown -R $(id -u):$(id -g) /work/top" \
      || die "rpmbuild failed for $name ($arch)"
  fi
  local f; f=$(find "$top/RPMS" -name "*.rpm" | head -1)
  [ -n "$f" ] || die "rpmbuild made no package for $name"
  cp "$f" "$OUT/"
  echo "    $OUT/$(basename "$f")"
}

cmd_rpm() {
  # Its own list: "all" runs deb then rpm, and the deb run's full list must not
  # make the rpm run think every architecture was asked for by name.
  local explicit=${#ARCHES[@]} built=0 arches=(amd64 arm64 armhf riscv64) a d g
  [ "$explicit" -eq 0 ] || arches=("${ARCHES[@]}")
  for a in "${arches[@]}"; do
    d=$(bin_of "$a"); g=$(client_dir "$a")
    if wants server; then
      if [ -x "$d/tapkvm-server" ]; then
        use_version server; check_variant "$d" server
        rm -f "$OUT"/tapkvm-server*."$(rpm_arch "$a")".rpm
        say "server rpm $a  ($d, version $RPM_VERSION-$RPM_RELEASE)"
        server_root "$WORK/rpm-root-server-$a" "$d"
        clamp_times "$WORK/rpm-root-server-$a"
        rpm_build tapkvm-server "$a" "$WORK/rpm-root-server-$a" packaging/rpm/tapkvm-server.spec.in
        built=$((built + 1))
      else
        [ "$explicit" -gt 0 ] && die "$d/tapkvm-server missing: scripts/build-all.sh --variant $VARIANT $(target_of "$a")"
        echo "    skip the server for $a ($d not built)"
      fi
    fi
    wants client || continue
    rm -f "$OUT"/tapkvm-client*."$(rpm_arch "$a")".rpm
    if [ ! -x "$g/tapkvm-client" ]; then echo "    no tapkvm-client for $a (no client is built for it)"; continue; fi
    use_version client
    say "client rpm $a  ($g, version $RPM_VERSION-$RPM_RELEASE)"
    client_root "$WORK/rpm-root-client-$a" "$g"
    clamp_times "$WORK/rpm-root-client-$a"
    RPM_GLIBC=$(client_glibc "$g/tapkvm-client") rpm_build tapkvm-client "$a" "$WORK/rpm-root-client-$a" packaging/rpm/tapkvm-client.spec.in
    if [ -x "$g/tapkvm-client-compat" ]; then   # D153: for older systems
      client_root "$WORK/rpm-root-client-compat-$a" "$g" tapkvm-client-compat
      clamp_times "$WORK/rpm-root-client-compat-$a"
      RPM_GLIBC=$(client_glibc "$g/tapkvm-client-compat") rpm_build tapkvm-client-compat "$a" "$WORK/rpm-root-client-compat-$a" packaging/rpm/tapkvm-client.spec.in
    fi
    built=$((built + 1))
  done
  [ "$built" -gt 0 ] || die "no binaries in $DIST/: run scripts/build-all.sh --variant $VARIANT first"
}

cmd_verify_rpm() {
  [ "$VARIANT" = prod ] || die "verify-rpm tests production packages; development packages share their files"
  local a="${ARCHES[0]:-amd64}" plat
  case "$a" in amd64) plat=linux/amd64 ;; arm64) plat=linux/arm64 ;; armhf) plat=linux/arm/v7 ;; riscv64) plat=linux/riscv64 ;; esac
  ls "$OUT"/tapkvm-server-*."$(rpm_arch "$a")".rpm >/dev/null 2>&1 || die "no $OUT/tapkvm-server-*.$(rpm_arch "$a").rpm: scripts/package.sh rpm $a"
  qemu_check "$plat" || die "cannot run $plat containers here (scripts/lib/qemu.sh)"
  say "install test $a in $RPM_IMAGE ($plat)"
  docker run --rm --platform "$plat" -v "$OUT":/pkgs:ro -v "$ROOT/packaging/rpm/test-install.sh":/test-install.sh:ro \
    "$RPM_IMAGE" bash /test-install.sh "$(rpm_arch "$a")"
  # The client's package, where one was built for this architecture.
  if ls "$OUT"/tapkvm-client-[0-9]*."$(rpm_arch "$a")".rpm >/dev/null 2>&1; then
    say "client package test $a"
    docker run --rm --platform "$plat" -e TAPKVM_EXPECT_VERSION="$CLIENT_VERSION" -v "$OUT":/pkgs:ro -v "$ROOT/packaging/rpm/test-client.sh":/test-client.sh:ro \
      "$RPM_IMAGE" bash /test-client.sh "$(rpm_arch "$a")"
  fi
  exit 0
}

cmd_deb() {
  # Its own list: "all" runs deb then rpm, and the deb run's full list must not
  # make the rpm run think every architecture was asked for by name.
  local explicit=${#ARCHES[@]} built=0 arches=(amd64 arm64 armhf riscv64) a d g
  [ "$explicit" -eq 0 ] || arches=("${ARCHES[@]}")
  for a in "${arches[@]}"; do
    d=$(bin_of "$a"); g=$(client_dir "$a")
    if wants server; then
      if [ -x "$d/tapkvm-server" ]; then
        use_version server; check_variant "$d" server
        rm -f "$OUT"/tapkvm-server*_*_"$a".deb
        say "server deb $a  ($d, version $VERSION)"
        file "$d/tapkvm-server" | grep -qE 'statically linked|static-pie linked' || die "$d/tapkvm-server is not a static binary"
        deb_server "$a" "$d"
        built=$((built + 1))
      else
        [ "$explicit" -gt 0 ] && die "$d/tapkvm-server missing: scripts/build-all.sh --variant $VARIANT $(target_of "$a")"
        echo "    skip the server for $a ($d not built)"
      fi
    fi
    wants client || continue
    # The picture-only player for ARMv6 (D194) is a client package.
    if [ "$a" = armhf ]; then
      rm -f "$OUT"/tapkvm-player_*_armhf.deb
      if [ -x "$d/tapkvm-player" ]; then
        use_version client
        say "player deb armhf  ($d, version $VERSION)"
        file "$d/tapkvm-player" | grep -qE 'statically linked|static-pie linked' || die "$d/tapkvm-player is not a static binary"
        deb_player "$d"
        built=$((built + 1))
      else
        echo "    no tapkvm-player ($d not built)"
      fi
    fi
    rm -f "$OUT"/tapkvm-client*_*_"$a".deb
    if [ ! -x "$g/tapkvm-client" ]; then echo "    no tapkvm-client for $a (no client is built for it)"; continue; fi
    use_version client
    say "client deb $a  ($g, version $VERSION)"
    deb_client "$a" "$g"
    if [ -x "$g/tapkvm-client-compat" ]; then deb_client "$a" "$g" compat; fi
    built=$((built + 1))
  done
  [ "$built" -gt 0 ] || die "no binaries in $DIST/: run scripts/build-all.sh --variant $VARIANT first"
}

cmd_macos() {
  [ -n "$BINARY" ] || die "macos: --binary PATH (the tapkvm-client GUI build for aarch64-apple-darwin, D147)"
  [ -f "$BINARY" ] || die "$BINARY not found"
  local BUNDLE_ID="${TAPKVM_BUNDLE_ID:-org.tapkvm.client}" stage="$WORK/macos" app
  app="$stage/TapKVM.app"
  use_version client
  say "TapKVM.app (version $VERSION)"
  install -d -m 0755 "$app/Contents/MacOS" "$app/Contents/Resources"
  install -m 0755 "$BINARY" "$app/Contents/MacOS/tapkvm-client"
  install -m 0644 packaging/icons/tapkvm.icns "$app/Contents/Resources/tapkvm.icns"   # cargo xtask icons
  install -m 0644 THIRD_PARTY_NOTICES.md "$app/Contents/Resources/THIRD_PARTY_NOTICES.md"
  install -m 0644 LICENSE "$app/Contents/Resources/LICENSE"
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
    # diskutil's image commands (hdiutil create is deprecated); compressed (UDZO).
    # shellcheck source=scripts/lib/macos-dmg.sh
    source scripts/lib/macos-dmg.sh
    dmg_check || die "no disk image made"
    dmg_make "$stage" "$OUT/TapKVM-$VERSION.dmg" "TapKVM $VERSION"
    echo "    $OUT/TapKVM-$VERSION.dmg"
  else
    echo "    $OUT/TapKVM.app (not signed, no .dmg: codesign/diskutil need macOS)"
  fi
}

cmd_windows() {
  [ -n "$EXE" ] || die "windows: --exe PATH (tapkvm-client.exe GUI build)"
  [ -f "$EXE" ] || die "$EXE not found"
  case "$WINARCH" in x64|arm64) ;; *) die "--arch x64|arm64" ;; esac
  use_version client
  local name="tapkvm-client-$VERSION-windows-$WINARCH" d   # named like the Linux clients (D144)
  d="$WORK/$name"
  say "$name.zip"
  install -d "$d"
  install -m 0755 "$EXE" "$d/tapkvm-client.exe"
  install -m 0644 packaging/icons/tapkvm.ico "$d/tapkvm.ico"   # Start menu and Apps list icon
  # PowerShell 5.1 needs a BOM to read non-ASCII scripts; ours is ASCII, CRLF for Notepad users.
  sed 's/$/\r/' packaging/windows/install.ps1 > "$d/install.ps1"
  printf '%s\r\n' "TapKVM client $VERSION for Windows ($WINARCH)" "" \
    "Install for this user (no admin rights needed):" \
    "  right-click install.ps1 > Run with PowerShell, or" \
    "  powershell -ExecutionPolicy Bypass -File .\\install.ps1 [-AddToPath]" "" \
    "Uninstall: Settings > Apps > TapKVM client, or install.ps1 -Uninstall" "" \
    "Or just run tapkvm-client.exe from this folder." > "$d/README.txt"
  part_sbom client "$d/sbom.cdx.json"
  sed 's/$/\r/' THIRD_PARTY_NOTICES.md > "$d/THIRD_PARTY_NOTICES.txt"
  sed 's/$/\r/' LICENSE > "$d/LICENSE.txt"
  (cd "$d" && sha256 tapkvm-client.exe install.ps1 tapkvm.ico > SHA256SUMS)
  clamp_times "$d"
  rm -f "$OUT/$name.zip"
  cargo xtask zip "$OUT/$name.zip" "$WORK/$name"   # reproducible (SOURCE_DATE_EPOCH)
  echo "    $OUT/$name.zip"
}

cmd_verify_deb() {
  [ "$VARIANT" = prod ] || die "verify-deb tests production packages; development packages share their files"
  local a="${ARCHES[0]:-amd64}" plat
  case "$a" in amd64) plat=linux/amd64 ;; arm64) plat=linux/arm64 ;; armhf) plat=linux/arm/v7 ;; riscv64) plat=linux/riscv64 ;; esac
  ls "$OUT"/tapkvm-server_*_"$a".deb >/dev/null 2>&1 || die "no $OUT/tapkvm-server_*_$a.deb: scripts/package.sh deb $a"
  qemu_check "$plat" || die "cannot run $plat containers here (scripts/lib/qemu.sh)"
  say "install test $a in debian:stable-slim ($plat)"
  # D137: TAPKVM_PREV_DEBS=<folder with the previous release's debs> adds an in-place upgrade test.
  local prev=()
  if [ -n "${TAPKVM_PREV_DEBS:-}" ]; then
    ls "$TAPKVM_PREV_DEBS"/tapkvm-server_*_"$a".deb >/dev/null 2>&1 || die "no tapkvm-server_*_$a.deb in TAPKVM_PREV_DEBS=$TAPKVM_PREV_DEBS"
    prev=(-v "$(cd "$TAPKVM_PREV_DEBS" && pwd)":/prev:ro)
  fi
  docker run --rm --platform "$plat" -v "$OUT":/pkgs:ro "${prev[@]}" -v "$ROOT/packaging/deb/test-install.sh":/test-install.sh:ro \
    debian:stable-slim bash /test-install.sh "$a"
  # The client's package, where one was built for this architecture.
  if ls "$OUT"/tapkvm-client_*_"$a".deb >/dev/null 2>&1; then
    say "client package test $a"
    docker run --rm --platform "$plat" -e TAPKVM_EXPECT_VERSION="$CLIENT_VERSION" -v "$OUT":/pkgs:ro -v "$ROOT/packaging/deb/test-client.sh":/test-client.sh:ro \
      debian:stable-slim bash /test-client.sh "$a"
  fi
  # The ARMv6 player (D194).
  if [ "$a" = armhf ] && ls "$OUT"/tapkvm-player_*_armhf.deb >/dev/null 2>&1; then
    say "player package test"
    docker run --rm --platform "$plat" -e TAPKVM_EXPECT_VERSION="$CLIENT_VERSION" -v "$OUT":/pkgs:ro -v "$ROOT/packaging/deb/test-player.sh":/test-player.sh:ro \
      debian:stable-slim bash /test-player.sh
  fi
  exit 0
}

case "$CMD" in
  deb) cmd_deb ;;
  verify-deb) cmd_verify_deb ;;
  rpm) cmd_rpm ;;
  verify-rpm) cmd_verify_rpm ;;
  macos) cmd_macos ;;
  windows) cmd_windows ;;
  all)
    # A fresh packages folder: only this run's packages in it (D142).
    [ "$OUT_DEFAULT" = 0 ] || { rm -rf "${OUT:?}"; mkdir -p "$OUT"; }
    cmd_deb
    cmd_rpm
    if [ -f "$DIST/sbom.cdx.json" ]; then cp "$DIST/sbom.cdx.json" "$OUT/"; fi ;;
  -h|--help) usage ;;
  *) die "unknown command $CMD (see --help)" ;;
esac
# dist/ stays in its layout, and its packages folders hold this version only (D142).
if [ "$OUT_DEFAULT" = 1 ]; then dist_check "$SERVER_VERSION" "$CLIENT_VERSION" || die "dist/ is not in its layout (scripts/lib/dist.sh)"; fi
sums() { # SHA256SUMS over the plain files in $OUT
  local files=() f
  for f in *; do if [ -f "$f" ] && [ "$f" != SHA256SUMS ]; then files+=("$f"); fi; done
  if [ ${#files[@]} -gt 0 ]; then sha256 "${files[@]}" > SHA256SUMS; fi
}
(cd "$OUT" && sums)
echo "done: $OUT/ (SHA256SUMS updated)"
