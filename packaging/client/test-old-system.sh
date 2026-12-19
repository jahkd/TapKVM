#!/usr/bin/env bash
# Run INSIDE a container of an older system by scripts/test-client-floor.sh
# (D153): the main client package (glibc 2.35 or newer) is refused there, and
# tapkvm-client-compat (linked for glibc 2.17) installs with the system's
# package manager and runs under both names.
#   usage (in container): test-old-system.sh deb|rpm ARCH
#   /pkgs  this build's packages; TAPKVM_EXPECT_VERSION  their version
set -euo pipefail
KIND=$1 ARCH=$2
V=${TAPKVM_EXPECT_VERSION:?the version to expect}
fail() { echo "FAIL: $*" >&2; exit 1; }
first() { [ -e "$1" ] && echo "$1" || true; }
export DEBIAN_FRONTEND=noninteractive
have=$(ldd --version 2>&1 || true); have=$(sed -n '1s/.* \([0-9]\+\.[0-9]\+\)$/\1/p' <<<"$have")
[ -n "$have" ] || fail "cannot tell this system's C library version"
# An older system, or the line proves nothing: the client needed 2.35 before D153.
[ "$(printf '%s\n2.35\n' "$have" | sort -V | sed -n 1p)" = "$have" ] && [ "$have" != 2.35 ] \
  || fail "glibc $have is not older than 2.35: pick an older image (scripts/lib/client-floor-images.txt)"
case "$KIND" in
  deb)
    MAIN=$(first /pkgs/tapkvm-client_*_"$ARCH".deb)
    PKG=$(first /pkgs/tapkvm-client-compat_*_"$ARCH".deb)
    [ -n "$MAIN" ] || fail "no tapkvm-client_*_$ARCH.deb in /pkgs"
    [ -n "$PKG" ] || fail "no tapkvm-client-compat_*_$ARCH.deb in /pkgs"
    # Releases past their support moved to archive.debian.org.
    if ! apt-get update -qq > /tmp/update.log 2>&1; then
      sed -i 's|//deb.debian.org|//archive.debian.org|; s|//security.debian.org|//archive.debian.org|; /-updates/d' /etc/apt/sources.list
      apt-get update -qq > /tmp/update.log 2>&1 || { tail -5 /tmp/update.log; fail "apt-get update"; }
    fi
    install() { apt-get install -y -qq --no-install-recommends "$1"; }
    remove() { apt-get purge -y -qq tapkvm-client-compat; } ;;
  rpm)
    MAIN=$(first /pkgs/tapkvm-client-[0-9]*."$ARCH".rpm)
    PKG=$(first /pkgs/tapkvm-client-compat-[0-9]*."$ARCH".rpm)
    [ -n "$MAIN" ] || fail "no tapkvm-client-*.$ARCH.rpm in /pkgs"
    [ -n "$PKG" ] || fail "no tapkvm-client-compat-*.$ARCH.rpm in /pkgs"
    PM=dnf; command -v dnf >/dev/null || PM=yum
    install() { "$PM" -y -q install "$1"; }
    remove() { "$PM" -y -q remove tapkvm-client-compat; } ;;
  *) fail "usage: test-old-system.sh deb|rpm ARCH" ;;
esac
# The main build needs a newer C library: the package manager must refuse it here.
! install "$MAIN" > /tmp/main.log 2>&1 || fail "$(basename "$MAIN") (the main build) installed on glibc $have"
command -v tapkvm-client >/dev/null && fail "a refused package left tapkvm-client behind"
install "$PKG" > /tmp/install.log 2>&1 || { tail -15 /tmp/install.log; fail "installing $(basename "$PKG") on glibc $have"; }
got=$(tapkvm-client --version 2>&1) && [ "${got##* }" = "$V" ] || fail "tapkvm-client --version: $got"
got=$(tapkvm-viewer --version 2>&1) && [ "${got##* }" = "$V" ] || fail "tapkvm-viewer (the old name): $got"
st=$(HOME=/tmp tapkvm-client-kiosk status 2>&1 | sed -n 1p); [ "$st" = off ] || fail "tapkvm-client-kiosk status: $st"
remove > /tmp/remove.log 2>&1 || { tail -10 /tmp/remove.log; fail "removing tapkvm-client"; }
[ ! -e /usr/bin/tapkvm-client ] || fail "/usr/bin/tapkvm-client left after removal"
echo "client on glibc $have ($(uname -m), $KIND): the main build refused, tapkvm-client-compat installed, runs $V, removed: PASSED"
