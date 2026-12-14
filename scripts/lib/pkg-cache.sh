# shellcheck shell=bash
# shellcheck disable=SC2034  # PKGCACHE_ARGS and PKGCACHE_PRELUDE are for the scripts that source this
# Downloaded distribution packages kept between container runs (D142), so the
# distribution tests don't fetch the same packages every time. Sourced by
# scripts/test-distros.sh and scripts/test-installer.sh.
#
# One Docker volume per package family and release (tapkvm-pkgcache-apt-debian-13,
# …-dnf-rockylinux-9): images of one family can run side by side without
# fighting over the package manager's lock, and Debian and Ubuntu never share a
# file of the same name. Only downloaded packages are kept: the package lists
# are fetched fresh in every run, so what is installed (and tested) is the same.
#   apt     /var/cache/apt/archives   (the images' docker-clean hook removed)
#   dnf     /var/cache/dnf, /var/cache/libdnf5 (dnf5)   keepcache=True
#   zypper  /var/cache/zypp/packages  keep-packages on every repository
#   pacman  /var/cache/pacman/pkg     (pacman keeps them anyway)
# TAPKVM_PKG_CACHE=0 turns it off.

# pkgcache_family IMAGE: the package manager of IMAGE's profile (its line in
# scripts/lib/distro-images.txt names the profile; distros/<profile>/os.toml
# names the manager), so a distribution added there needs nothing here.
pkgcache_family() {
  local root profile pm
  root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
  profile=$(awk -v i="$1" '$1 == i { print $2 }' "$root/scripts/lib/distro-images.txt" 2>/dev/null)
  pm=$(sed -n 's/^package_manager *= *"\(.*\)".*/\1/p' "$root/distros/${profile:-none}/os.toml" 2>/dev/null | head -1)
  echo "${pm:-none}"
}

# pkgcache_args IMAGE: sets PKGCACHE_ARGS (docker run options) for IMAGE.
pkgcache_args() {
  PKGCACHE_ARGS=()
  [ "${TAPKVM_PKG_CACHE:-1}" = 1 ] || return 0
  local fam vol; fam=$(pkgcache_family "$1")
  vol="tapkvm-pkgcache-$fam-$(echo "$1" | tr '/:.' '---')"
  case "$fam" in
    apt) PKGCACHE_ARGS=(-v "$vol:/var/cache/apt/archives") ;;
    dnf) PKGCACHE_ARGS=(-v "$vol:/var/cache/dnf" -v "$vol-5:/var/cache/libdnf5") ;;
    zypper) PKGCACHE_ARGS=(-v "$vol:/var/cache/zypp/packages") ;;
    pacman) PKGCACHE_ARGS=(-v "$vol:/var/cache/pacman/pkg") ;;
    apk) PKGCACHE_ARGS=(-v "$vol:/var/cache/apk") ;;
    *) ;;   # a manager without a known cache folder: nothing kept, nothing changed
  esac
}

# Run first in the container (as root): keep what is downloaded.
# shellcheck disable=SC2016
PKGCACHE_PRELUDE='if [ "${TAPKVM_PKG_CACHE:-1}" = 1 ]; then
  rm -f /etc/apt/apt.conf.d/docker-clean 2>/dev/null
  [ ! -d /etc/apt/apt.conf.d ] || echo "Binary::apt::APT::Keep-Downloaded-Packages \"true\";" > /etc/apt/apt.conf.d/99tapkvm-keep
  if [ -f /etc/dnf/dnf.conf ] && ! grep -q "^keepcache" /etc/dnf/dnf.conf; then echo keepcache=True >> /etc/dnf/dnf.conf; fi
  if command -v zypper >/dev/null 2>&1; then zypper -n -q modifyrepo --all --keep-packages >/dev/null 2>&1 || true; fi
fi'
