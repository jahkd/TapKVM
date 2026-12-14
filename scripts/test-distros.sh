#!/usr/bin/env bash
# Every supported distribution in a clean container (D142; the list is
# scripts/lib/distro-images.txt). For each image:
#   unit       the unit tests on the plain image (no systemd, NetworkManager,
#              Wi-Fi or network), from static test binaries built once, so a
#              test that depends on the host fails here and not for a user
#   packages   our packages from this build: the .deb (Debian, Ubuntu), the
#              .rpm (Fedora, Enterprise Linux, openSUSE), the update package
#              and client tarball (Arch). Installed, --version checked, removed
#   upgrade    deb and rpm: the previous release installed, settings and data
#              written, this build installed over it, both kept (with --prev)
#   installer  the installer's OS detection and package step
#              (scripts/test-installer.sh), so a renamed package fails here
#
#   scripts/test-distros.sh [--pkgs DIR] [--prev DIR] [--steps LIST] [image…]
#     --pkgs DIR    packages of this build (default: the newest dist/release/<version>*,
#                   else dist/prod/packages); "none" skips the packages and upgrade steps
#     --prev DIR    the previous release's packages (default: the newest older
#                   dist/release/<version> folder, if any)
#     --steps LIST  comma-separated subset of unit,packages,upgrade,installer
# Needs Docker and the cross-build image (scripts/build-all.sh makes it); the
# installer step needs dist/prod/bin/linux-x86_64/tapkvm-server (scripts/lib/dist.sh).
# TAPKVM_PREBUILT_TESTS=1 uses test binaries already in
# $TAPKVM_CACHE/target-musl-tests (CI builds them once for every image).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
X86=dist/prod/bin/linux-x86_64   # the static x86-64 build (scripts/lib/dist.sh)
PKGS=""; PREV=""; STEPS="unit,packages,upgrade,installer"; IMAGES=(); BUILD_ONLY=0
while [ $# -gt 0 ]; do
  case "$1" in
    --pkgs) PKGS="$2"; shift 2 ;;
    --prev) PREV="$2"; shift 2 ;;
    --steps) STEPS="$2"; shift 2 ;;
    --build-only) BUILD_ONLY=1; shift ;;   # only build the static test binaries (CI)
    -h|--help) sed -n '2,25p' "$0"; exit 0 ;;
    *) IMAGES+=("$1"); shift ;;
  esac
done
want() { case ",$STEPS," in *",$1,"*) return 0 ;; *) return 1 ;; esac; }
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
LIST=scripts/lib/distro-images.txt
profile_of() { awk -v i="$1" '$1 == i {print $2}' "$LIST"; }
kind_of() { awk -v i="$1" '$1 == i {print $3}' "$LIST"; }
[ ${#IMAGES[@]} -gt 0 ] || mapfile -t IMAGES < <(grep -vE '^\s*(#|$)' "$LIST" | awk '{print $1}')
for img in "${IMAGES[@]}"; do [ -n "$(kind_of "$img")" ] || { echo "$img is not in $LIST" >&2; exit 2; }; done

# Packages of this build, and of the previous release.
release_folders() { find dist/release -mindepth 1 -maxdepth 1 -type d -printf '%f\n' 2>/dev/null || true; }
newest_release() { # newest_release REGEX: the newest dist/release folder matching it
  release_folders | { grep -E "$1" || true; } | sort -V -r | head -1
}
if [ -z "$PKGS" ]; then
  r=$(newest_release "^${V//./\\.}(-snapshot\..*)?\$")
  if [ -n "$r" ]; then PKGS="dist/release/$r"; elif [ -d dist/prod/packages ]; then PKGS=dist/prod/packages; else PKGS=none; fi
fi
if [ -z "$PREV" ]; then
  r=$(release_folders | { grep -E '^[0-9]+\.[0-9]+\.[0-9]+$' || true; } \
        | while read -r x; do if [ "$x" != "$V" ] && [ "$(printf '%s\n%s\n' "$x" "$V" | sort -V | head -1)" = "$x" ]; then echo "$x"; fi; done | sort -V | tail -1)
  [ -z "$r" ] || PREV="dist/release/$r"
fi
echo "==> version $V; packages: $PKGS; previous release: ${PREV:-none}; steps: $STEPS"
echo "    images: ${IMAGES[*]}"

# Static (musl) test binaries: one build runs on every distribution, old glibc included.
TB="$TAPKVM_CACHE/target-musl-tests"
if want unit && [ -n "${TAPKVM_PREBUILT_TESTS:-}" ] && [ -f "$TB/list.txt" ]; then
  echo "==> unit tests: prebuilt static binaries in $TB (CI)"
elif want unit; then
  echo "==> building the unit tests as static binaries"
  mkdir -p "$TB"
  img=$(sed -n 's/^IMAGE=//p' scripts/build-all.sh)
  docker image inspect "$img" >/dev/null 2>&1 || docker build -f docker/cross.Dockerfile -t "$img" .
  docker run --rm -v "$PWD":/work -w /work -v "$TAPKVM_CACHE":/cache -e CARGO_HOME=/cache/cargo-docker \
    -e CARGO_TARGET_DIR=/cache/target-musl-tests --user "$(id -u):$(id -g)" -e HOME=/tmp \
    "$img" bash -c '
      set -euo pipefail
      t=x86_64-unknown-linux-musl
      list() { python3 -c "
import sys, json
for l in sys.stdin:
    try: m = json.loads(l)
    except ValueError: continue
    if m.get(\"reason\") == \"compiler-artifact\" and m.get(\"executable\") and m[\"profile\"][\"test\"]: print(m[\"executable\"])"; }
      { cargo zigbuild --locked --tests --target $t -p tapkvm-server -p tapkvm-proto -p tapkvm-pkg -p tapkvm-hid-proto --message-format=json-render-diagnostics | list
        cargo zigbuild --locked --tests --target $t -p tapkvm-client --no-default-features --message-format=json-render-diagnostics | list
      } > /cache/target-musl-tests/list.txt'
  echo "    $(wc -l < "$TB/list.txt") test binaries"
fi
[ "$BUILD_ONLY" = 0 ] || exit 0

# The unit tests run on the distribution as TapKVM's installer leaves it: an
# image made once per distribution (and again when the package lists or the
# installer change) by running the installer's checks and package step
# (setup.sh, stopping after the packages) and adding what only the tests use
# (iptables: the firewall's fallback; util-linux: unshare). Nothing is skipped
# for a missing tool (D142). (The one ignored test needs the internet, which
# these containers don't have; scripts/check.sh's full run runs it.)
TEST_EXTRAS_apt="iptables util-linux"
TEST_EXTRAS_dnf="iptables util-linux"
TEST_EXTRAS_zypper="iptables util-linux"
TEST_EXTRAS_pacman="iptables util-linux"
unit_image() {
  local img=$1 profile tag sum bin
  profile=$(profile_of "$img")
  sum=$(cat "distros/$profile/packages" scripts/setup.sh scripts/install/*.sh scripts/preflight/*.sh scripts/lib/*.sh \
          "$0" 2>/dev/null | sha256sum | cut -c1-12)
  tag="tapkvm-unit-$(echo "$img" | tr '/:' '--'):$sum"
  if ! docker image inspect "$tag" >/dev/null 2>&1; then
    bin=$X86/tapkvm-server
    [ -x "$bin" ] || { echo "    needs $bin (scripts/build-all.sh x86_64-unknown-linux-musl)" >&2; return 1; }
    echo "    preparing $tag: the installer's packages" >&2
    local name="tapkvm-unit-prep-$$"
    docker rm -f "$name" >/dev/null 2>&1 || true
    if ! docker run --name "$name" -v "$PWD/scripts:/tapkvm/scripts:ro" -v "$PWD/distros:/tapkvm/distros:ro" \
         -v "$PWD/$bin:/tapkvm/tapkvm-server:ro" -e TAPKVM_SETUP_STOP_AFTER_PACKAGES=1 \
         -e EXTRAS_apt="$TEST_EXTRAS_apt" -e EXTRAS_dnf="$TEST_EXTRAS_dnf" -e EXTRAS_zypper="$TEST_EXTRAS_zypper" \
         -e EXTRAS_pacman="$TEST_EXTRAS_pacman" "$img" bash -c '
           set -eo pipefail
           /tapkvm/scripts/setup.sh --yes --binary /tapkvm/tapkvm-server 2>&1 | grep -E "==>|OS profile|skipped|packages OK|^error|ERROR" >&2
           if command -v apt-get >/dev/null; then DEBIAN_FRONTEND=noninteractive apt-get install -y -q $EXTRAS_apt >/dev/null
           elif command -v dnf >/dev/null; then dnf install -y -q $EXTRAS_dnf >/dev/null
           elif command -v zypper >/dev/null; then zypper -n -q install $EXTRAS_zypper >/dev/null
           elif command -v pacman >/dev/null; then pacman -S --noconfirm --needed -q $EXTRAS_pacman >/dev/null; fi'; then
      docker rm -f "$name" >/dev/null 2>&1 || true
      echo "    the installer's package step failed on $img" >&2; return 1
    fi
    docker commit "$name" "$tag" >/dev/null || { docker rm -f "$name" >/dev/null; return 1; }
    docker rm -f "$name" >/dev/null
    # Older images of this distribution: replaced.
    docker images --format '{{.Repository}}:{{.Tag}}' "tapkvm-unit-$(echo "$img" | tr '/:' '--')" | grep -vx "$tag" | xargs -r docker rmi -f >/dev/null 2>&1 || true
  fi
  echo "$tag"
}

ARCH_PKG_DIR=""
fail=0; results=()
for img in "${IMAGES[@]}"; do
  kind=$(kind_of "$img")
  echo; echo "=== $img ($(profile_of "$img"), $kind)"
  ok=1
  if want unit; then
    echo "--- unit tests (the installer's packages, no systemd running, no NetworkManager running, no network)"
    # Fixtures are read from the source tree, so it is mounted where the binaries were built (/work).
    # SYS_ADMIN and no seccomp filter: the firewall tests load rules in their own
    # network namespace (unshare -rn), as on a normal machine.
    if uimg=$(unit_image "$img") && docker run --rm --network none --cap-add SYS_ADMIN --security-opt seccomp=unconfined \
         --security-opt apparmor=unconfined -v "$PWD":/work:ro -v "$TB":/cache/target-musl-tests:ro -e TMPDIR=/tmp -e HOME=/tmp \
         -e TAPKVM_TEST_SKIPS=/tmp/skips "$uimg" \
         sh -c 'cd /work/crates/tapkvm-server || exit 1; bad=0; n=0
                for b in $(cat /cache/target-musl-tests/list.txt); do
                  out=$("$b" -q --test-threads 4 2>&1) || { bad=1; echo "    FAILED in $(basename "$b"):"; echo "$out" | sed -n "/^---- /,/^note: run with/p; /^error/p; /^test result/p" | head -80; }
                  n=$((n + $(echo "$out" | sed -n "s/^test result: [a-zA-Z]*\. \([0-9]*\) passed.*/\1/p" | awk "{s+=\$1} END {print s+0}")))
                done
                if [ -s /tmp/skips ]; then echo "    skipped tests:"; sed "s/^/      /" /tmp/skips; bad=1; fi
                [ "$bad" = 0 ] || exit 1
                echo "    all unit tests passed ($n), none skipped"'; then :; else echo "    unit tests FAILED on $img"; ok=0; fi
  fi
  if [ "$PKGS" != none ] && { want packages || want upgrade; }; then
    prevmount=()
    if want upgrade && [ -n "$PREV" ] && [ "$kind" != pkg ]; then prevmount=(-v "$(cd "$PREV" && pwd)":/prev:ro); fi
    case "$kind" in
      deb)
        echo "--- .deb install${prevmount:+, upgrade from $(basename "${PREV:-}")}, purge"
        docker run --rm -e TAPKVM_EXPECT_VERSION="$V" -v "$(cd "$PKGS" && pwd)":/pkgs:ro "${prevmount[@]}" \
          -v "$PWD/packaging/deb/test-install.sh":/test-install.sh:ro "$img" bash /test-install.sh amd64 || ok=0 ;;
      rpm)
        echo "--- .rpm install${prevmount:+, upgrade from $(basename "${PREV:-}")}, remove"
        docker run --rm -e TAPKVM_EXPECT_VERSION="$V" -v "$(cd "$PKGS" && pwd)":/pkgs:ro "${prevmount[@]}" \
          -v "$PWD/packaging/rpm/test-install.sh":/test-install.sh:ro "$img" bash /test-install.sh x86_64 || ok=0 ;;
      pkg)
        echo "--- update package (signature checked, unpacked as on a device) and client tarball"
        if [ -z "$ARCH_PKG_DIR" ]; then
          ARCH_PKG_DIR=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-distro-pkg.XXXXXX")
          pkg=$(find "$PKGS" -maxdepth 1 -name "tapkvm-*-x86_64-unknown-linux-musl.tapkvmpkg" | head -1)
          tgz=$(find "$PKGS" -maxdepth 1 -name "tapkvm-client-*-x86_64-unknown-linux-musl.tar.gz" | head -1)
          if [ -n "$pkg" ]; then
            # shellcheck source=scripts/rust-env.sh
            source scripts/rust-env.sh >/dev/null
            cargo xtask pkg-info "$pkg" --extract "$ARCH_PKG_DIR/pkg" | grep -E '^(version|target|extracted)='
          else
            # A branch build in CI has no update package: the same static binary.
            echo "    no update package in $PKGS: using $X86"
            mkdir -p "$ARCH_PKG_DIR/pkg/bin"; cp "$X86/tapkvm-server" "$ARCH_PKG_DIR/pkg/bin/"
          fi
          mkdir -p "$ARCH_PKG_DIR/client"
          if [ -n "$tgz" ]; then tar -xzf "$tgz" -C "$ARCH_PKG_DIR/client"; else cp "$X86/tapkvm-client" "$ARCH_PKG_DIR/client/"; fi
        fi
        docker run --rm -e V="$V" -v "$ARCH_PKG_DIR":/inst:ro "$img" bash -c '
          set -euo pipefail
          mkdir -p /opt/tapkvm && cp -r /inst/pkg/. /opt/tapkvm/ && cp /inst/client/tapkvm-client /usr/local/bin/
          ln -s /opt/tapkvm/bin/tapkvm-server /usr/local/bin/tapkvm-server
          for b in tapkvm-server tapkvm-client; do
            got=$($b --version | awk "{print \$NF}"); echo "    $b --version: $got"; [ "$got" = "$V" ]
          done
          tapkvm-server os show | head -3 | sed "s/^/    /"
          rm -rf /opt/tapkvm /usr/local/bin/tapkvm-server /usr/local/bin/tapkvm-client
          ! command -v tapkvm-server >/dev/null && echo "    removed"' || ok=0 ;;
    esac
  fi
  if want installer; then
    echo "--- installer: OS detection and package step"
    scripts/test-installer.sh "$img" || ok=0
  fi
  if [ "$ok" = 1 ]; then results+=("ok      $img"); else results+=("FAILED  $img"); fail=1; fi
done
[ -z "$ARCH_PKG_DIR" ] || python3 -c 'import shutil,sys; shutil.rmtree(sys.argv[1])' "$ARCH_PKG_DIR"
echo; echo "==> distributions ($STEPS):"; printf '    %s\n' "${results[@]}"
exit $fail
