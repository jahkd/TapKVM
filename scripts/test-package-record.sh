#!/usr/bin/env bash
# The package record after an update package (D224), with the real apt, dnf and rpm, in
# containers without a network.
#   scripts/test-package-record.sh [debian:13] [fedora:44] [rockylinux:9]
#
# A folder with a key made for this run stands in for the release on GitHub. The package of an
# older version is installed, and an update package puts the newer program in place, as
# scripts/update-apply.sh does it. What it checks:
#   - a release with another key and a changed package are refused, and nothing changes
#   - the package manager gets the version that runs, and the program is the link again
#   - a second run has nothing to do; a hold of the admin stays (apt)
#   - the way back to the older version works too
#   - an upgrade by hand takes over from the program of an update package, but never an older one
# Env: TAPKVM_SERVER_BINARY  the production server (default dist/prod/bin/linux-x86_64/tapkvm-server)
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
# shellcheck source=scripts/lib/pkg-cache.sh
source scripts/lib/pkg-cache.sh
IMAGES=("$@"); [ $# -gt 0 ] || IMAGES=(debian:13 fedora:44 rockylinux:9)
BIN=${TAPKVM_SERVER_BINARY:-dist/prod/bin/linux-x86_64/tapkvm-server}
[ -x "$BIN" ] || { echo "error: $BIN missing (scripts/build-all.sh x86_64-unknown-linux-musl)" >&2; exit 2; }
WORK=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-package-record.XXXXXX")
C="tapkvm-package-record-$$"
trap 'for i in "${!IMAGES[@]}"; do docker rm -f "$C-$i" >/dev/null 2>&1 || true; done; rm -rf "$WORK"' EXIT
NOW=$(scripts/lib/version.sh server)
OLD=1.0.0

# packages VERSION PROGRAM: the server's packages, by scripts/package.sh in a copy of the project.
packages() {
  local v=$1 t="$WORK/tree-$1" out="$WORK/in/$1"
  mkdir -p "$t" "$out"
  git ls-files -z | xargs -0 cp -P --parents -t "$t"
  sed -i "s/^version = \"$NOW\"/version = \"$v\"/" "$t/crates/tapkvm-server/Cargo.toml"
  install -D "$2" "$t/dist/prod/bin/linux-x86_64/tapkvm-server"
  printf 'prod\nversion=%s\n' "$v" > "$t/dist/prod/bin/linux-x86_64/VARIANT"
  { "$t/scripts/package.sh" deb amd64 --part server --out "$out" && "$t/scripts/package.sh" rpm amd64 --part server --out "$out"; } \
    > "$WORK/package.log" 2>&1 || { tail -30 "$WORK/package.log"; echo "error: no packages $v" >&2; exit 1; }
}
# scripts/package.sh takes only a static program.
printf '#include <stdio.h>\nint main(void) { puts("tapkvm-server %s"); return 0; }\n' "$OLD" | gcc -static -O1 -x c -o "$WORK/old-program" -
echo "==> packages $OLD and $NOW"
packages "$OLD" "$WORK/old-program"
packages "$NOW" "$BIN"
cp "$BIN" "$WORK/in/program"; cp "$WORK/old-program" "$WORK/in/old-program"
for k in good other; do cargo xtask release-key --key "$WORK/$k.pk8" --pub-dir "$WORK/pub-$k" >/dev/null; done
cat "$WORK"/pub-good/*.pub > "$WORK/in/test.pub"
for r in good other changed back; do
  v=$NOW; [ $r != back ] || v=$OLD
  mkdir -p "$WORK/in/releases/$r"; cp "$WORK/in/$v"/tapkvm-server[_-]* "$WORK/in/releases/$r/"
  (cd "$WORK/in/releases/$r" && sha256sum -- *.deb *.rpm > SHA256SUMS)
  k=good; [ $r != other ] || k=other
  cargo xtask sign "$WORK/in/releases/$r/SHA256SUMS" --key "$WORK/$k.pk8" >/dev/null
done
for f in "$WORK"/in/releases/changed/*.deb "$WORK"/in/releases/changed/*.rpm; do echo x >> "$f"; done

cat > "$WORK/in/inside.sh" <<'EOS'
set -euo pipefail
NOW=$1 OLD=$2 L=/usr/local/bin/tapkvm-server
fail() { echo "FAIL: $*" >&2; tail -30 /tmp/log >&2 || true; exit 1; }
deb=0; command -v dpkg >/dev/null && deb=1
if [ $deb = 1 ]; then
  export DEBIAN_FRONTEND=noninteractive
  put() { dpkg -i --force-depends "/in/$1"/tapkvm-server_*.deb; }
  has() { dpkg-query -W -f '${Version}' tapkvm-server; }
else
  put() { rpm -U --oldpackage --replacepkgs --nodeps "/in/$1"/tapkvm-server-*.rpm; }
  has() { rpm -q --qf '%{VERSION}' tapkvm-server; }
  # No lists of the repositories, as on a device that was never online or has old lists.
  dnf clean all > /tmp/log 2>&1
fi
sync() { "${P:-/in/program}" admin update sync-package --from "/in/releases/$1" > /tmp/log 2>&1; }
update() { rm -f "$L"; install -m 755 "$1" "$L"; }   # what an update package leaves
linked() { [ "$(readlink "$L")" = /usr/bin/tapkvm-server ]; }
put "$OLD" > /tmp/log 2>&1 || fail "the older package"
mkdir -p /etc/tapkvm/update-keys; echo '[server]' > /etc/tapkvm/config.toml
cp /in/test.pub /etc/tapkvm/update-keys/test.pub
keys() { cp /in/test.pub /etc/tapkvm/update-keys/test.pub; }   # an upgrade puts the shipped keys back
update /in/program
for r in other changed; do
  ! sync $r || fail "the release '$r' was accepted"
  [ "$(has)" = "$OLD" ] && ! linked || fail "the release '$r' changed something"
done
if [ $deb = 1 ]; then
  apt-mark hold tapkvm-server >/dev/null
  ! sync good || fail "a hold was ignored"; grep -q hold /tmp/log || fail "the hold is not named"
  apt-mark unhold tapkvm-server >/dev/null
fi
sync good || fail "sync-package"
[ "$(has)" = "$NOW" ] || fail "the record is $(has)"
linked && [ "$(tapkvm-server --version)" = "tapkvm-server $NOW" ] || fail "the program is not the link"
[ "$(cat /etc/tapkvm/config.toml)" = '[server]' ] || fail "the settings changed"
sync good || fail "a second run"; grep -q 'nothing to do' /tmp/log || fail "a second run did something"
keys; update /in/old-program
sync back || fail "the way back"
[ "$(has)" = "$OLD" ] && linked || fail "the way back: $(has)"
update /in/old-program; put "$NOW" > /tmp/log 2>&1 || fail "an upgrade by hand"
linked || fail "an upgrade by hand has no effect: the update's older program stays"
printf '#!/bin/sh\necho "tapkvm-server 99.0.0"\n' > /tmp/newer; update /tmp/newer
put "$NOW" > /tmp/log 2>&1; ! linked || fail "an older package replaced a newer program"
echo "record $OLD -> $NOW -> $OLD, upgrade by hand: ok"
EOS

# The packages that ours needs, installed before: then the test needs no network.
image() {
  local tag add name
  case "$(pkgcache_family "$1")" in
    apt) add='apt-get update -qq && apt-get install -y -qq --no-install-recommends /in/'"$OLD"'/tapkvm-server_*.deb >/dev/null && apt-get purge -y -qq tapkvm-server >/dev/null' ;;
    *) add='dnf -y -q install /in/'"$OLD"'/tapkvm-server-*.rpm >/dev/null && rpm -e tapkvm-server' ;;
  esac
  tag="tapkvm-package-record-$(echo "$1" | tr '/:.' '---'):$( (echo "$1 $add"; cat packaging/deb/tapkvm-server/control.in packaging/rpm/tapkvm-server.spec.in) | sha256sum | cut -c1-12)"
  if ! docker image inspect "$tag" >/dev/null 2>&1; then
    name="$C-prep-$(echo "$1" | tr '/:.' '---')"
    docker run --name "$name" -v "$WORK/in:/in:ro" "$1" bash -c "$add" > "$WORK/$name.log" 2>&1 || { tail -30 "$WORK/$name.log" >&2; docker rm -f "$name" >/dev/null 2>&1; return 1; }
    docker commit "$name" "$tag" >/dev/null; docker rm -f "$name" >/dev/null
  fi
  echo "$tag"
}
one() { # one INDEX IMAGE
  local tag; tag=$(image "$2") || { echo "$2: FAIL: no image"; return 1; }
  docker run --rm --name "$C-$1" --network none -v "$WORK/in:/in:ro" "$tag" bash /in/inside.sh "$NOW" "$OLD" 2>&1 | sed "s|^|$2: |"
}
chmod -R a+rX "$WORK/in"
pids=(); bad=0
for i in "${!IMAGES[@]}"; do one "$i" "${IMAGES[$i]}" & pids+=($!); done
for p in "${pids[@]}"; do wait "$p" || bad=1; done
[ $bad = 0 ] || exit 1
echo "package record: ok (${IMAGES[*]})"
