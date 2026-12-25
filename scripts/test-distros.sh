#!/usr/bin/env bash
# shellcheck disable=SC2016,SC2329,SC2031  # container scripts are single-quoted on purpose; run_image and unit_image run as scripts/lib/load.sh jobs
# Every supported distribution in a clean container (D142; the list is
# scripts/lib/distro-images.txt). For each image:
#   unit       the unit tests on the plain image (no systemd, NetworkManager,
#              Wi-Fi or network), from static test binaries built once, so a
#              test that depends on the host fails here and not for a user
#   packages   our packages from this build: the .deb (Debian, Ubuntu), the
#              .rpm (Fedora, Enterprise Linux), the update package
#              and the client (Arch: its tarball, with the sound library it
#              needs). Installed, --version checked, removed; the client's
#              .deb and .rpm also by packaging/{deb,rpm}/test-client.sh, as
#              CI's verify-deb and verify-rpm do
#   upgrade    deb and rpm: the previous release installed, settings and data
#              written, this build installed over it, both kept (with --prev);
#              and the previous desktop viewer, set up as a Pi screen with a
#              trusted box, becomes this build's tapkvm-client through the
#              package manager and through its own updater from a stand-in box,
#              keeping its settings, trusted box and full screen at login
#              (packaging/test-client-upgrade.sh, D144)
#   installer  the installer's OS detection and package step
#              (scripts/test-installer.sh), so a renamed package fails here
#   systemd    the whole installer with systemd running as PID 1: both
#              services active, the admin page answering, firewalld's port
#              open, and again after a second run (scripts/test-systemd-install.sh, D156)
#
#   scripts/test-distros.sh [--pkgs DIR|build] [--prev DIR] [--steps LIST] [image…]
#     --pkgs DIR    packages of this build (default: for each part the newest
#                   dist/release folder of this version, else dist/prod/packages). From a release
#                   folder of one part, only that part is tested. "none" skips the packages and upgrade steps;
#                   "build" builds this commit's x86-64 server and client first
#                   (scripts/build-all.sh linux-x86_64) and packages the .deb and .rpm
#                   in a temporary folder: what scripts/check.sh --distros tests (D146)
#     --prev DIR    the previous releases' packages, of the server, the client or both
#                   (default: for each part the newest older dist/release folder, if any)
#     --steps LIST  comma-separated subset of unit,packages,upgrade,installer,systemd
#     --jobs N      images at a time (default: as many as this machine takes at
#                   about 90% load, scripts/lib/load.sh; 1 = one after another)
#     --max-load F  the load to aim for, as a fraction of the threads (0.9)
#     --build-only  only build the static test binaries for the unit step and
#                   put them in $TAPKVM_CACHE/musl-tests, run no image (CI
#                   builds them once for every image and ships that folder)
# Needs Docker and the cross-build image (scripts/build-all.sh makes it); the
# installer and systemd steps need dist/prod/bin/linux-x86_64/tapkvm-server (scripts/lib/dist.sh;
# --pkgs build makes it from this commit).
# TAPKVM_PREBUILT_TESTS=1 uses test binaries already in $TAPKVM_CACHE/musl-tests
# (CI builds them once for every image).
# The unit step always runs from $TAPKVM_CACHE/musl-tests, which holds only the
# test binaries and the programs they run (list.txt, bins.txt), mounted at
# /tests, not where they were built: as in CI, where they are built in one job
# and run in another, so a test that finds a program by its build path fails
# here too.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
X86=dist/prod/bin/linux-x86_64   # the x86-64 build: static server, client (scripts/lib/dist.sh)
# shellcheck source=scripts/lib/load.sh
source scripts/lib/load.sh
# shellcheck source=scripts/lib/pkg-cache.sh
source scripts/lib/pkg-cache.sh
load_args "$@"; set -- ${LOAD_REST[@]+"${LOAD_REST[@]}"}
PKGS=""; PREV=""; STEPS="unit,packages,upgrade,installer,systemd"; IMAGES=(); BUILD_ONLY=0
while [ $# -gt 0 ]; do
  case "$1" in
    --pkgs) PKGS="$2"; shift 2 ;;
    --prev) PREV="$2"; shift 2 ;;
    --steps) STEPS="$2"; shift 2 ;;
    --build-only) BUILD_ONLY=1; shift ;;   # only build the static test binaries (CI)
    -h|--help) sed -n '3,40p' "$0"; exit 0 ;;
    *) IMAGES+=("$1"); shift ;;
  esac
done
want() { case ",$STEPS," in *",$1,"*) return 0 ;; *) return 1 ;; esac; }
V=$(scripts/lib/version.sh server); CV=$(scripts/lib/version.sh client)   # D190
LIST=scripts/lib/distro-images.txt
profile_of() { awk -v i="$1" '$1 == i {print $2}' "$LIST"; }
kind_of() { awk -v i="$1" '$1 == i {print $3}' "$LIST"; }
[ ${#IMAGES[@]} -gt 0 ] || mapfile -t IMAGES < <(grep -vE '^\s*(#|$)' "$LIST" | awk '{print $1}')
for img in "${IMAGES[@]}"; do [ -n "$(kind_of "$img")" ] || { echo "$img is not in $LIST" >&2; exit 2; }; done

# Packages of this build, and of the previous release.
release_folders() { { find dist/release -mindepth 1 -maxdepth 1 -type d 2>/dev/null || true; } | sed 's,.*/,,'; }
# With no --pkgs: for each part the newest dist/release/<part>-<version> or snapshot folder of
# the version of this source, else dist/prod/packages. Joined, because the images test both parts.
JOINED=""
part_folder() { # part_folder PART VERSION
  [ -d dist/release ] || return 0   # a fresh checkout, as in CI
  find dist/release -mindepth 1 -maxdepth 1 -type d \( -name "$1-$2" -o -name "$1-$2-snapshot.*" \) -exec ls -1dt {} + | sed -n 1p
}
if [ -z "$PKGS" ]; then
  PKGS=none
  for p in server client; do
    if [ "$p" = server ]; then d=$(part_folder server "$V"); else d=$(part_folder client "$CV"); fi
    [ -n "$d" ] || d=dist/prod/packages
    [ -d "$d" ] || continue
    [ -n "$JOINED" ] || JOINED=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-distro-join.XXXXXX")
    find "$d" -maxdepth 1 -type f -name "tapkvm-${p}[_-]*" -exec cp {} "$JOINED/" \;
    [ "$p" = client ] || find "$d" -maxdepth 1 -type f -name '*.tapkvmpkg' -exec cp {} "$JOINED/" \;
    echo "==> $p packages: $d"
    PKGS=$JOINED
  done
fi
# A release folder of one part (--pkgs): only that part's packages are tested. A joint one has both.
ONLY=""
if [ -f "$PKGS/RELEASE.json" ]; then
  ONLY=$(jq -r '.part // empty | select(. != "joint")' "$PKGS/RELEASE.json")
  [ -z "$ONLY" ] || echo "==> $PKGS holds the $ONLY only: the packages of the other part are not tested"
fi
tests_part() { [ -z "$ONLY" ] || [ "$ONLY" = "$1" ]; }
# Each part has its own previous release (the same rule as CI's, D152, D190).
PREV_TMP=""
if [ -z "$PREV" ]; then
  for p in server client; do
    r=$(release_folders | scripts/lib/prev-release.sh "$p" "$(scripts/lib/version.sh "$p")")
    [ -n "$r" ] || continue
    [ -n "$PREV_TMP" ] || PREV_TMP=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-distro-prev.XXXXXX")
    find "dist/release/$r" -maxdepth 1 -type f \( -name "tapkvm-${p}[_-]*" -o -name "tapkvm-viewer[_-]*" \) -exec cp {} "$PREV_TMP/" \;
    echo "==> previous $p release: $r"
  done
  PREV=$PREV_TMP
fi
prev_has() { [ -n "$PREV" ] && [ -n "$(find "$PREV" -maxdepth 1 \( -name "tapkvm-${1}[_-]*.deb" -o -name "tapkvm-${1}[_-]*.rpm" \) | head -1)" ]; }
prev_client() { prev_has client || prev_has viewer; }
# --pkgs build: this commit's own build, packaged now (D146). The gate tests the
# commit it runs on; before a version bump dist/release/<version> is the
# published release, and dist/prod/bin may hold a build of another commit.
BUILT_PKGS=""
if [ "$PKGS" = build ]; then
  echo "==> this commit's x86-64 server and client (scripts/build-all.sh linux-x86_64)"
  TAPKVM_JOBS="$LOAD_JOBS" TAPKVM_MAX_LOAD="$LOAD_MAX" scripts/build-all.sh linux-x86_64
  if want packages || want upgrade; then
    BUILT_PKGS=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-distro-pkgs.XXXXXX")
    scripts/package.sh deb amd64 --out "$BUILT_PKGS"
    scripts/package.sh rpm amd64 --out "$BUILT_PKGS"
    PKGS=$BUILT_PKGS
  else
    PKGS=none
  fi
fi
echo "==> server $V, client $CV; packages: $PKGS; previous release: ${PREV:-none}; steps: $STEPS"
echo "    images: ${IMAGES[*]}"

# Static (musl) test binaries: one build runs on every distribution, old glibc included.
TB="$TAPKVM_CACHE/target-musl-tests"   # where they are built
TS="$TAPKVM_CACHE/musl-tests"          # what the unit step runs: the shipped set
# The upgrade step uses one of them: the stand-in box.
need_tests() { want unit || { want upgrade && [ -n "$PREV" ] && [ "$PKGS" != none ]; }; }
if need_tests && [ -n "${TAPKVM_PREBUILT_TESTS:-}" ] && [ -f "$TS/list.txt" ]; then
  echo "==> unit tests: prebuilt static binaries in $TS (CI)"
elif need_tests; then
  echo "==> building the unit tests as static binaries"
  mkdir -p "$TB"
  img=$(sed -n 's/^IMAGE=//p' scripts/build-all.sh)
  docker image inspect "$img" >/dev/null 2>&1 || docker build -f docker/cross.Dockerfile -t "$img" .
  docker run --rm -v "$PWD":/work -w /work -v "$TAPKVM_CACHE":/cache -e CARGO_HOME=/cache/cargo-docker \
    -e CARGO_BUILD_JOBS="$(load_threads)" \
    -e CARGO_TARGET_DIR=/cache/target-musl-tests --user "$(id -u):$(id -g)" -e HOME=/tmp \
    "$img" bash -c '
      set -euo pipefail
      t=x86_64-unknown-linux-musl
      # Test binaries (T) and the programs built for them to run (B).
      list() { python3 -c "
import sys, json
for l in sys.stdin:
    try: m = json.loads(l)
    except ValueError: continue
    if m.get(\"reason\") == \"compiler-artifact\" and m.get(\"executable\"): print(\"T\" if m[\"profile\"][\"test\"] else \"B\", m[\"executable\"])"; }
      { cargo zigbuild --locked --tests --target $t -p tapkvm-server -p tapkvm-proto -p tapkvm-pkg -p tapkvm-hid-proto --message-format=json-render-diagnostics | list
        # The client is a window program (D144): its modules that run without one (and the stand-in box).
        cargo zigbuild --locked --tests --target $t -p tapkvm-client --no-default-features --features test-tools --message-format=json-render-diagnostics | list
      } > /cache/target-musl-tests/built.txt'
  # The shipped set: the files listed, relative to the build folder, nothing else.
  rm -rf "$TS"; mkdir -p "$TS"
  : > "$TS/list.txt"; : > "$TS/bins.txt"
  while read -r kind f; do
    rel=${f#/cache/target-musl-tests/}
    mkdir -p "$TS/$(dirname "$rel")"
    cp -l "$TB/$rel" "$TS/$rel" 2>/dev/null || cp "$TB/$rel" "$TS/$rel"
    # The stand-in box is a tool of the upgrade step (packaging/test-client-upgrade.sh), not a test to run here.
    case "$kind:$(basename "$rel")" in
      T:stand_in_box-*) echo "$rel" > "$TS/box.txt" ;;
      T:*) echo "$rel" >> "$TS/list.txt" ;;
      *) echo "$rel" >> "$TS/bins.txt" ;;
    esac
  done < <(sort -u "$TB/built.txt")
  echo "    $(wc -l < "$TS/list.txt") test binaries, programs they run: $(sort -u "$TS/bins.txt" | xargs -rn1 basename | sort -u | tr '\n' ' ')"
fi
[ "$BUILD_ONLY" = 0 ] || exit 0

# The unit tests run on the distribution as TapKVM's installer leaves it: an
# image made once per distribution (and again when the package lists or the
# installer change) by running the installer's checks and package step
# (setup.sh, stopping after the packages) and adding what only the tests use
# (iptables: the firewall's fallback; util-linux: unshare). Nothing is skipped
# for a missing tool (D142).
TEST_EXTRAS_apt="iptables util-linux"
TEST_EXTRAS_dnf="iptables util-linux"
TEST_EXTRAS_pacman="iptables util-linux"
unit_image() {
  local img=$1 profile tag sum bin
  profile=$(profile_of "$img")
  # Made again only when what the installer reads changes (its package list and
  # scripts) or what the tests add; not for a change in a test-only script.
  sum=$( { cat "distros/$profile/packages" scripts/setup.sh scripts/install/*.sh scripts/preflight/*.sh
           for f in scripts/lib/*.sh; do case "$f" in */test-*|*/check-*|*/load.sh|*/pkg-cache.sh) ;; *) cat "$f" ;; esac; done
           echo "$TEST_EXTRAS_apt $TEST_EXTRAS_dnf $TEST_EXTRAS_pacman"; } 2>/dev/null | sha256sum | cut -c1-12)
  tag="tapkvm-unit-$(echo "$img" | tr '/:' '--'):$sum"
  if ! docker image inspect "$tag" >/dev/null 2>&1; then
    bin=$X86/tapkvm-server
    [ -x "$bin" ] || { echo "    needs $bin (scripts/build-all.sh x86_64-unknown-linux-musl)" >&2; return 1; }
    echo "    preparing $tag: the installer's packages" >&2
    local name; name="tapkvm-unit-prep-$(echo "$img" | tr '/:.' '---')-$$"
    docker rm -f "$name" >/dev/null 2>&1 || true
    pkgcache_args "$img"
    if ! docker run --name "$name" ${DOCKER_LIMITS[@]+"${DOCKER_LIMITS[@]}"} "${PKGCACHE_ARGS[@]+"${PKGCACHE_ARGS[@]}"}" -e PKGCACHE_PRELUDE="$PKGCACHE_PRELUDE" -v "$PWD/scripts:/tapkvm/scripts:ro" -v "$PWD/distros:/tapkvm/distros:ro" \
         -v "$PWD/$bin:/tapkvm/tapkvm-server:ro" -e TAPKVM_SETUP_STOP_AFTER_PACKAGES=1 \
         -e EXTRAS_apt="$TEST_EXTRAS_apt" -e EXTRAS_dnf="$TEST_EXTRAS_dnf" \
         -e EXTRAS_pacman="$TEST_EXTRAS_pacman" "$img" bash -c '
           eval "$PKGCACHE_PRELUDE"
           set -eo pipefail
           /tapkvm/scripts/setup.sh --yes --binary /tapkvm/tapkvm-server 2>&1 | grep -E "==>|OS profile|skipped|packages OK|^error|ERROR" >&2
           if command -v apt-get >/dev/null; then DEBIAN_FRONTEND=noninteractive apt-get install -y -q $EXTRAS_apt >/dev/null
           elif command -v dnf >/dev/null; then dnf install -y -q $EXTRAS_dnf >/dev/null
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

# This build's x86-64 client: from its tarball, else the build (a branch build
# in CI has packages but no tarballs).
NEW_CLIENT=""
if [ "$PKGS" != none ] && { want packages || want upgrade; }; then
  NEW_CLIENT=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-distro-client.XXXXXX")
  tgz=$(find "$PKGS" -maxdepth 1 -name "tapkvm-client-$CV-linux-x86_64.tar.gz" | head -1)
  if [ -n "$tgz" ]; then tar -xzf "$tgz" -C "$NEW_CLIENT" --strip-components=1
  elif [ -x "$X86/tapkvm-client" ]; then cp "$X86/tapkvm-client" "$NEW_CLIENT/"
  else echo "error: no x86-64 client: no tapkvm-client-$CV-linux-x86_64.tar.gz in $PKGS and no $X86/tapkvm-client" >&2; exit 1; fi
  NEW_CLIENT="$NEW_CLIENT/tapkvm-client"
fi
# The update package for the images that take one (Arch), unpacked once for all.
ARCH_PKG_DIR=""
if [ "$PKGS" != none ] && { want packages || want upgrade; }; then
  for img in "${IMAGES[@]}"; do [ "$(kind_of "$img")" = pkg ] || continue
    ARCH_PKG_DIR=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-distro-pkg.XXXXXX")
    pkg=$(find "$PKGS" -maxdepth 1 -name "tapkvm-*-x86_64-unknown-linux-musl.tapkvmpkg" | head -1)
    if [ -n "$pkg" ]; then
      # shellcheck source=scripts/rust-env.sh
      source scripts/rust-env.sh >/dev/null
      cargo xtask pkg-info "$pkg" --extract "$ARCH_PKG_DIR/pkg" | grep -E '^(version|target|extracted)='
    else
      # A branch build in CI has no update package: the same static binary.
      echo "    no update package in $PKGS: using $X86"
      mkdir -p "$ARCH_PKG_DIR/pkg/bin"; cp "$X86/tapkvm-server" "$ARCH_PKG_DIR/pkg/bin/"
    fi
    mkdir -p "$ARCH_PKG_DIR/client" && cp "$NEW_CLIENT" "$ARCH_PKG_DIR/client/"
    break
  done
fi

# One image, every step; its output goes to its own log. Runs as a job of
# scripts/lib/load.sh: its containers carry the image's name and this run's id,
# its limits (DOCKER_LIMITS) come from its share of the machine.
run_image() {
  local img=$1 kind ok=1 slug uimg prevmount=() tmp
  kind=$(kind_of "$img"); slug=$(echo "$img" | tr '/:.' '---')
  tmp=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-distro-$slug.XXXXXX")
  pkgcache_args "$img"
  local dock=(docker run --rm ${DOCKER_LIMITS[@]+"${DOCKER_LIMITS[@]}"} "${PKGCACHE_ARGS[@]+"${PKGCACHE_ARGS[@]}"}" -e PKGCACHE_PRELUDE="$PKGCACHE_PRELUDE")
  echo "=== $img ($(profile_of "$img"), $kind)"
  if want unit; then
    echo "--- unit tests (the installer's packages, no systemd running, no NetworkManager running, no network)"
    # Fixtures are read from the source tree, so it is mounted where the binaries were built (/work).
    # SYS_ADMIN and no seccomp filter: the firewall tests load rules in their own
    # network namespace (unshare -rn), as on a normal machine.
    if uimg=$(unit_image "$img") && docker run --rm --name "tapkvm-unit-$slug-$RUN" ${DOCKER_LIMITS[@]+"${DOCKER_LIMITS[@]}"} \
         --network none --cap-add SYS_ADMIN --security-opt seccomp=unconfined \
         --security-opt apparmor=unconfined -v "$PWD":/work:ro -v "$TS":/tests:ro -e TMPDIR=/tmp -e HOME=/tmp \
         -e TAPKVM_TEST_SKIPS=/tmp/skips -e THREADS="${RUST_TEST_THREADS:-4}" "$uimg" \
         sh -c 'cd /work/crates/tapkvm-server || exit 1; bad=0; n=0
                for b in $(cat /tests/list.txt); do
                  b=/tests/$b
                  out=$("$b" -q --test-threads "$THREADS" 2>&1) || { bad=1; echo "    FAILED in $(basename "$b"):"; echo "$out" | sed -n "/^---- /,/^note: run with/p; /^error/p; /^test result/p" | head -80; }
                  n=$((n + $(echo "$out" | sed -n "s/^test result: [a-zA-Z]*\. \([0-9]*\) passed.*/\1/p" | awk "{s+=\$1} END {print s+0}")))
                done
                if [ -s /tmp/skips ]; then echo "    skipped tests:"; sed "s/^/      /" /tmp/skips; bad=1; fi
                [ "$bad" = 0 ] || exit 1
                echo "    all unit tests passed ($n), none skipped"'; then :; else echo "    unit tests FAILED on $img"; ok=0; fi
  fi
  if [ "$PKGS" != none ] && { want packages || want upgrade; }; then
    if want upgrade && [ -n "$PREV" ] && [ "$kind" != pkg ]; then prevmount=(-v "$(cd "$PREV" && pwd)":/prev:ro); fi
    case "$kind" in
      deb)
        if tests_part server; then
        echo "--- .deb install$(if [ ${#prevmount[@]} -gt 0 ] && prev_has server; then echo ", upgrade from the previous release"; fi), purge"
        "${dock[@]}" --name "tapkvm-pkg-$slug-$RUN" -e TAPKVM_EXPECT_VERSION="$V" -v "$(cd "$PKGS" && pwd)":/pkgs:ro ${prevmount[@]+"${prevmount[@]}"} \
          -v "$PWD/packaging/deb/test-install.sh":/test-install.sh:ro "$img" bash -c 'eval "$PKGCACHE_PRELUDE"; exec bash /test-install.sh amd64' || ok=0
        fi
        if tests_part client; then
        echo "--- client .deb: contents, Conflicts and Replaces, ARMv6 guard, install, purge"
        "${dock[@]}" --name "tapkvm-pkg-$slug-$RUN" -e TAPKVM_EXPECT_VERSION="$CV" -v "$(cd "$PKGS" && pwd)":/pkgs:ro \
          -v "$PWD/packaging/deb/test-client.sh":/test-client.sh:ro "$img" bash -c 'eval "$PKGCACHE_PRELUDE"; exec bash /test-client.sh amd64' || ok=0
        fi ;;
      rpm)
        if tests_part server; then
        echo "--- .rpm install$(if [ ${#prevmount[@]} -gt 0 ] && prev_has server; then echo ", upgrade from the previous release"; fi), remove"
        "${dock[@]}" --name "tapkvm-pkg-$slug-$RUN" -e TAPKVM_EXPECT_VERSION="$V" -v "$(cd "$PKGS" && pwd)":/pkgs:ro ${prevmount[@]+"${prevmount[@]}"} \
          -v "$PWD/packaging/rpm/test-install.sh":/test-install.sh:ro "$img" bash -c 'eval "$PKGCACHE_PRELUDE"; exec bash /test-install.sh x86_64' || ok=0
        fi
        if tests_part client; then
        echo "--- client .rpm: contents, Conflicts and Obsoletes, ARMv6 guard, install, remove"
        "${dock[@]}" --name "tapkvm-pkg-$slug-$RUN" -e TAPKVM_EXPECT_VERSION="$CV" -v "$(cd "$PKGS" && pwd)":/pkgs:ro \
          -v "$PWD/packaging/rpm/test-client.sh":/test-client.sh:ro "$img" bash -c 'eval "$PKGCACHE_PRELUDE"; exec bash /test-client.sh x86_64' || ok=0
        fi ;;
    esac
    # D144: the previous desktop viewer becomes this build's tapkvm-client.
    if [ ${#prevmount[@]} -gt 0 ] && [ "$kind" != pkg ] && prev_client && tests_part client; then
      local box; box="$TS/$(cat "$TS/box.txt")"
      echo "--- client: the previous viewer (package, Pi screen, trusted box) upgraded to tapkvm-client"
      "${dock[@]}" --name "tapkvm-pkg-$slug-$RUN" -e TAPKVM_EXPECT_VERSION="$CV" -v "$(cd "$PKGS" && pwd)":/pkgs:ro "${prevmount[@]}" \
        -v "$box":/box:ro -v "$NEW_CLIENT":/new-client:ro -v "$PWD/packaging/test-client-upgrade.sh":/test-client-upgrade.sh:ro "$img" \
        bash -c 'eval "$PKGCACHE_PRELUDE"; exec bash /test-client-upgrade.sh '"$kind"' '"$( [ "$kind" = deb ] && echo amd64 || echo x86_64 )" || ok=0
    fi
    case "$kind" in
      pkg)
        echo "--- update package (signature checked, unpacked as on a device) and the client"
        "${dock[@]}" --name "tapkvm-pkg-$slug-$RUN" -e V="$V" -e CV="$CV" -v "$ARCH_PKG_DIR":/inst:ro "$img" bash -c '
          set -euo pipefail
          eval "$PKGCACHE_PRELUDE"
          # The client'"'"'s one library to have (others are opened when there is a desktop).
          pacman -Sy --noconfirm --needed -q alsa-lib >/dev/null
          mkdir -p /opt/tapkvm && cp -r /inst/pkg/. /opt/tapkvm/ && cp /inst/client/tapkvm-client /usr/local/bin/
          ln -s /opt/tapkvm/bin/tapkvm-server /usr/local/bin/tapkvm-server
          for b in "tapkvm-server $V" "tapkvm-client $CV"; do
            got=$(${b% *} --version); got=${got##* }; echo "    ${b% *} --version: $got"; [ "$got" = "${b#* }" ]
          done
          tapkvm-server os show | head -3 | sed "s/^/    /"
          rm -rf /opt/tapkvm /usr/local/bin/tapkvm-server /usr/local/bin/tapkvm-client
          ! command -v tapkvm-server >/dev/null && echo "    removed"' || ok=0 ;;
    esac
  fi
  if want installer; then
    echo "--- installer: OS detection and package step"
    TMPDIR="$tmp" TAPKVM_DOCKER_LIMITS="${DOCKER_LIMITS[*]-}" scripts/test-installer.sh "$img" || ok=0
  fi
  if want systemd; then
    echo "--- the whole installer with systemd running: services, admin page, firewall, a second run"
    TAPKVM_SYSTEMD_BINARY="$X86/tapkvm-server" TAPKVM_DOCKER_LIMITS="${DOCKER_LIMITS[*]-}" \
      scripts/test-systemd-install.sh "$img" | sed -n '/^    /p' || ok=0
    # One system for each package manager with its own way to repair (D197).
    case "$img" in debian:13|fedora:44)
      echo "--- system updates with the real package manager"
      TAPKVM_SYSTEMD_BINARY="$X86/tapkvm-server" scripts/test-system-updates.sh "$img" | sed -n '/^    /p' || ok=0 ;;
    esac
  fi
  python3 -c 'import shutil,sys; shutil.rmtree(sys.argv[1], ignore_errors=True)' "$tmp"
  [ "$ok" = 1 ]
}

# Every image as x86-64: Docker keeps one CPU type per tag, and an ARM test
# pulling the same name (debian:13 for armhf) made these steps run under qemu
# (D156). A tag holding another CPU's image is pulled again for x86-64.
for img in "${IMAGES[@]}"; do
  a=$(docker image inspect -f '{{.Architecture}}' "$img" 2>/dev/null || true)
  if [ -n "$a" ] && [ "$a" != amd64 ]; then
    echo "==> $img is a $a image here: pulling the x86-64 one"
    docker pull -q --platform linux/amd64 "$img" >/dev/null
  fi
done

# Images side by side, as many as this machine takes (scripts/lib/load.sh);
# --jobs 1 runs them one after another as before. Every container gets its
# share: --cpus and --memory.
RUN=$$
LOGS=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-distro-logs.XXXXXX")
load_init
load_plan distro "${#IMAGES[@]}" 2
mem_share=$(( $(load_mem_kb) / LOAD_SLOTS / 1024 ))   # MB
[ "$mem_share" -ge 2048 ] || mem_share=2048
DOCKER_LIMITS=()
[ "$LOAD_SLOTS" -le 1 ] || DOCKER_LIMITS=(--cpus "$LOAD_SLOT_THREADS" --memory "${mem_share}m")
echo "==> ${#IMAGES[@]} images, $LOAD_SLOTS at a time${DOCKER_LIMITS[*]:+ (each ${DOCKER_LIMITS[*]})}"
T_START=$(date +%s)
for img in "${IMAGES[@]}"; do
  load_spawn distro "$img" "$LOGS/$(echo "$img" | tr '/:.' '---').log" -- run_image "$img"
done
load_wait_all || true
# Each image's output and result, in the list's order.
fail=0; results=(); failed=()
for img in "${IMAGES[@]}"; do
  echo; cat "$LOGS/$(echo "$img" | tr '/:.' '---').log"
  if [ "$(load_status "$img")" = 0 ]; then results+=("ok      $img"); else results+=("FAILED  $img"); failed+=("$img"); fail=1; fi
done
python3 -c 'import shutil,sys; shutil.rmtree(sys.argv[1], ignore_errors=True)' "$LOGS"
[ -z "$PREV_TMP" ] || rm -rf "$PREV_TMP"
[ -z "$JOINED" ] || rm -rf "$JOINED"
[ -z "$ARCH_PKG_DIR" ] || python3 -c 'import shutil,sys; shutil.rmtree(sys.argv[1])' "$ARCH_PKG_DIR"
[ -z "$NEW_CLIENT" ] || python3 -c 'import shutil,sys; shutil.rmtree(sys.argv[1])' "$(dirname "$NEW_CLIENT")"
[ -z "$BUILT_PKGS" ] || python3 -c 'import shutil,sys; shutil.rmtree(sys.argv[1], ignore_errors=True)' "$BUILT_PKGS"
echo; echo "==> distributions ($STEPS), $(( $(date +%s) - T_START ))s, $LOAD_SLOTS at a time:"; printf '    %s\n' "${results[@]}"
[ "$fail" = 0 ] || { echo "==> FAILED: ${failed[*]}"; }
exit $fail
