#!/usr/bin/env bash
# The update service of the client packages (D198) with the real systemd and the real package
# managers, in containers without a network: Debian 13 (.deb) and Fedora 44 (.rpm).
#   scripts/test-client-update-unit.sh [debian:13] [fedora:44]
#
# A folder stands in for GitHub, and its releases have a key made for this run. Only a client
# built with --features test-tools takes them. The packages hold the production client, and the
# test puts the test client in its place. So it also checks that the production client does not
# trust the test key.
#
# What it checks:
#   - the service is on after the install; a user can ask, and can do nothing else
#   - a release with another key, an old signed package and another package under the right name
#     are refused
#   - a newer package is installed: after another install that has the lock, and also when the
#     service is stopped in the middle
#   - an install that was killed is finished
#   - what an admin turned off stays off after an upgrade, and all is gone after a removal
# Env: TAPKVM_CLIENT_BINARY       the production client (default dist/prod/bin/linux-x86_64/tapkvm-client)
#      TAPKVM_CLIENT_TEST_BINARY  the same with --features test-tools (default: built here)
# Needs Docker, dpkg-deb and rpmbuild (or the containers that scripts/package.sh uses).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
ROOT=$PWD
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
# shellcheck source=scripts/lib/pkg-cache.sh
source scripts/lib/pkg-cache.sh
# shellcheck source=scripts/lib/systemd-image.sh
source scripts/lib/systemd-image.sh
IMAGES=("$@"); [ $# -gt 0 ] || IMAGES=(debian:13 fedora:44)
BIN=${TAPKVM_CLIENT_BINARY:-dist/prod/bin/linux-x86_64/tapkvm-client}
[ -x "$BIN" ] || { echo "error: $BIN missing (scripts/build-all.sh linux-x86_64)" >&2; exit 2; }
WORK=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-client-update.XXXXXX")
C="tapkvm-client-update-$$"
trap 'docker rm -f "$C" >/dev/null 2>&1 || true; rm -rf "$WORK"' EXIT

TEST=${TAPKVM_CLIENT_TEST_BINARY:-}
if [ -z "$TEST" ]; then
  echo "==> the test client (--features test-tools)"
  L=/usr/lib/x86_64-linux-gnu T=x86_64-unknown-linux-gnu
  docker run --rm -v "$ROOT":/work -v "$TAPKVM_CACHE":/cache -e CARGO_HOME=/cache/cargo-docker -e CARGO_TARGET_DIR=/cache/target-cross/client-test \
    --user "$(id -u):$(id -g)" -e HOME=/tmp -e PKG_CONFIG_ALLOW_CROSS=1 -e PKG_CONFIG_PATH=$L/pkgconfig \
    -e CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-L native=$L" "$(sed -n 's/^IMAGE=//p' scripts/build-all.sh)" \
    cargo zigbuild --locked --target $T.2.36 -p tapkvm-client --bin tapkvm-client --features test-tools
  TEST="$TAPKVM_CACHE/target-cross/client-test/$T/debug/tapkvm-client"
fi
grep -qa TAPKVM_TEST_RELEASE "$TEST" || { echo "error: $TEST is not a test build" >&2; exit 2; }

# packages VERSION OUT: the packages of the client at VERSION, by scripts/package.sh in a copy of
# the project. Those of 99.0.0 have an install that takes 8 seconds, to stop and to kill it.
NEW=99.0.0
OLD=$(scripts/lib/version.sh client)
packages() {
  local v=$1 out=$2 t; t="$WORK/tree-$1"
  mkdir -p "$t" "$out"
  git ls-files -z -- Cargo.toml LICENSE THIRD_PARTY_NOTICES.md crates/*/Cargo.toml crates/tapkvm-server/web android/Cargo.toml ios/Cargo.toml docs/CLIENT.md packaging scripts |
    xargs -0 cp --parents -t "$t"
  sed -i "s/^version = \"$OLD\"/version = \"$v\"/" "$t/crates/tapkvm-client/Cargo.toml" "$t/android/Cargo.toml" "$t/ios/Cargo.toml"
  if [ "$v" = $NEW ]; then
    sed -i 's/^exit 0$/sleep 8; exit 0/' "$t/packaging/deb/tapkvm-client/postinst"
    echo 'sleep 8' >> "$t/packaging/rpm/tapkvm-client.spec.in"
  fi
  install -D "$BIN" "$t/dist/prod/bin/linux-x86_64/tapkvm-client"
  printf 'prod\nclient_version=%s\n' "$v" > "$t/dist/prod/bin/linux-x86_64/VARIANT"
  { "$t/scripts/package.sh" deb amd64 --part client --out "$out" && "$t/scripts/package.sh" rpm amd64 --part client --out "$out"; } \
    > "$WORK/package.log" 2>&1 || { tail -30 "$WORK/package.log"; echo "error: no packages $v" >&2; exit 1; }
}
echo "==> packages $OLD and $NEW"
packages "$OLD" "$WORK/in/old"
packages $NEW "$WORK/in/new"
# Another package whose install takes long, to have the lock.
mkdir -p "$WORK/slow/DEBIAN"
printf 'Package: slow\nVersion: 1\nArchitecture: all\nMaintainer: test <test@example.com>\nDescription: slow\n' > "$WORK/slow/DEBIAN/control"
printf '#!/bin/sh\nsleep 25\n' > "$WORK/slow/DEBIAN/postinst"; chmod 755 "$WORK/slow/DEBIAN/postinst"
dpkg-deb --root-owner-group -b "$WORK/slow" "$WORK/in/slow.deb" >/dev/null
printf 'Name: slow\nVersion: 1\nRelease: 1\nSummary: slow\nLicense: MIT\nBuildArch: noarch\n%%description\nslow\n%%post\nsleep 25\n%%files\n' > "$WORK/slow.spec"
rpmbuild -bb --define "_topdir $WORK/rpm" --define "_rpmformat 4" "$WORK/slow.spec" >/dev/null 2>&1
cp "$WORK"/rpm/RPMS/noarch/slow-*.rpm "$WORK/in/slow.rpm"
cp "$TEST" "$WORK/in/test-client"; cp "$BIN" "$WORK/in/prod-client"

# The releases: good, with another key, with an old signed list, and with the wrong package inside.
. packaging/project.env
REPO=${TAPKVM_REPO:-$PROJECT_REPO}
for k in good other; do cargo xtask release-key --key "$WORK/$k.pk8" --pub-dir "$WORK/pub-$k" >/dev/null; done
cat "$WORK"/pub-good/*.pub | tr -d '\n' > "$WORK/in/key"
DEB=tapkvm-client_${NEW}_amd64.deb RPM=tapkvm-client-$NEW-1.x86_64.rpm
release() { # release NAME KEY: sign the packages in it, and write GitHub's answers
  local d="$WORK/in/releases/$1" n
  [ -f "$d/SHA256SUMS" ] || (cd "$d" && sha256sum -- *.deb *.rpm > SHA256SUMS)
  cargo xtask sign "$d/SHA256SUMS" --key "$WORK/$2.pk8" >/dev/null
  echo "[{\"ref\":\"refs/tags/client-v$NEW\"}]" > "$d/client-v"
  for n in "$DEB" "$RPM" SHA256SUMS SHA256SUMS.sig; do
    printf '{"name":"%s","browser_download_url":"https://github.com/%s/releases/download/client-v%s/%s"}\n' "$n" "$REPO" "$NEW" "$n"
  done | jq -s --arg t "client-v$NEW" '{tag_name: $t, assets: .}' > "$d/client-v$NEW"
}
for r in good other old inside; do mkdir -p "$WORK/in/releases/$r"; cp "$WORK/in/new/$DEB" "$WORK/in/new/$RPM" "$WORK/in/releases/$r/"; done
cp "$WORK/in/old/tapkvm-client_${OLD}_amd64.deb" "$WORK/in/releases/inside/$DEB"
cp "$WORK/in/old/tapkvm-client-$OLD-1.x86_64.rpm" "$WORK/in/releases/inside/$RPM"
# The list of an older release, signed by the right key, in the place of the new one.
printf '%s  tapkvm-client_1.0.0_amd64.deb\n%s  tapkvm-client-1.0.0-1.x86_64.rpm\n' "$(sha256sum < "$WORK/in/new/$DEB" | cut -c1-64)" \
  "$(sha256sum < "$WORK/in/new/$RPM" | cut -c1-64)" > "$WORK/in/releases/old/SHA256SUMS"
release good good; release other other; release old good; release inside good
chmod -R a+rX "$WORK/in"

# client_image IMAGE: with systemd, the sound library and the certificates of the system, made once. Then no test needs the network.
client_image() {
  local base add tag name
  base=$(systemd_image "$1") || return 1
  case "$(pkgcache_family "$1")" in
    apt) add='apt-get update -qq && apt-get install -y -qq --no-install-recommends libasound2t64 ca-certificates >/dev/null' ;;
    *) add='dnf -y -q install alsa-lib ca-certificates >/dev/null' ;;
  esac
  tag="tapkvm-client-update-$(echo "$1" | tr '/:.' '---'):$(printf '%s %s' "$base" "$add" | sha256sum | cut -c1-12)"
  if ! docker image inspect "$tag" >/dev/null 2>&1; then
    name="tapkvm-client-update-prep-$$"
    docker run --name "$name" "$base" bash -c "$add" >&2 || { docker rm -f "$name" >/dev/null 2>&1; return 1; }
    docker commit --change 'CMD ["/usr/lib/systemd/systemd"]' --change 'STOPSIGNAL SIGRTMIN+3' "$name" "$tag" >/dev/null
    docker rm -f "$name" >/dev/null
  fi
  echo "$tag"
}

one() {
  local tag; tag=$(client_image "$1") || return 1
  docker rm -f "$C" >/dev/null 2>&1 || true
  docker run -d --name "$C" --network none --cgroupns=private -e container=docker --cap-add SYS_ADMIN \
    --security-opt apparmor=unconfined --security-opt seccomp=unconfined --tmpfs /run --tmpfs /run/lock -v "$WORK/in":/in:ro "$tag" \
    sh -c 'mount -o remount,rw /sys/fs/cgroup && exec /usr/lib/systemd/systemd' >/dev/null
  docker exec "$C" sh -c 'grep -q " /proc/sys ro," /proc/self/mountinfo' || { echo "FAIL: /proc/sys is writable in the container"; return 1; }
  for _ in $(seq 60); do docker exec "$C" test -S /run/systemd/private 2>/dev/null && break; sleep 1; done
  docker exec "$C" useradd -m person
  docker cp packaging/client/test-update-unit.sh "$C":/test.sh >/dev/null
  docker exec -e OLD="$OLD" -e NEW=$NEW "$C" bash /test.sh
}
for i in "${IMAGES[@]}"; do
  echo "==> $i"
  one "$i" || { echo "FAIL: $i"; exit 1; }
  docker rm -f "$C" >/dev/null
done
echo "client update service: PASSED"
