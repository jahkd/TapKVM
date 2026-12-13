#!/usr/bin/env bash
# Preflight: does this system have the tools the installer itself calls?
# Minimal images leave some out (no `hostname` on Fedora/Arch, no `cmp` or
# `awk` on slim ones).
#   scripts/preflight/tools.sh          report what is missing and its package
#   sudo scripts/preflight/tools.sh --fix
# --fix installs the missing ones with the system's own package manager (apt,
# dnf, pacman). That is the robust choice: signed, updated with the OS,
# present on every architecture. Only for a tool it could not provide, and
# only if allowed (TAPKVM_ALLOW_BREW=1), Homebrew is tried next (brew.sh: x86-64
# and 64-bit ARM only, pinned release, minimum versions in brew.lock).
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
# shellcheck source=brew.sh
source "$(dirname "${BASH_SOURCE[0]}")/brew.sh"

# "command:apt package:dnf package:pacman package:zypper package". Adding a tool the steps
# in scripts/install/ start to use: a line here.
PREFLIGHT_TOOLS="
awk:mawk:gawk:gawk:gawk
sed:sed:sed:sed:sed
grep:grep:grep:grep:grep
cmp:diffutils:diffutils:diffutils:diffutils
install:coreutils:coreutils:coreutils:coreutils
getent:libc-bin:glibc-common:glibc:glibc
useradd:passwd:shadow-utils:shadow:shadow
hostname:hostname:hostname:inetutils:hostname
swapon:util-linux:util-linux:util-linux:util-linux
ip:iproute2:iproute:iproute2:iproute2
tar:tar:tar:tar:tar
"

# Fills PF_MISSING (commands) and PF_PKGS (their packages for package manager $1).
tools_missing() {
  local pm=$1 line cmd col
  PF_MISSING=(); PF_PKGS=()
  case "$pm" in apt) col=2 ;; dnf) col=3 ;; pacman) col=4 ;; zypper) col=5 ;; *) col=0 ;; esac
  for line in $PREFLIGHT_TOOLS; do
    cmd=${line%%:*}
    command -v "$cmd" >/dev/null && continue
    PF_MISSING+=("$cmd")
    [ "$col" = 0 ] || PF_PKGS+=("$(echo "$line" | cut -d: -f"$col")")
  done
}

tools_report() {
  local pm; pm=$(pf_pm)
  command -v systemctl >/dev/null || warn "systemd (systemctl) not found: TapKVM's services are systemd units"
  tools_missing "$pm"
  if [ ${#PF_MISSING[@]} -eq 0 ]; then info "installer tools: all present"; return 0; fi
  warn "installer tools missing: ${PF_MISSING[*]}${PF_PKGS[*]:+ (packages: ${PF_PKGS[*]})}"
  return 1
}

# preflight_tools PM: install what is missing, or stop with the list.
# SKIP_APT=1 (the installer's --skip-packages) means: don't install, just stop.
preflight_tools() {
  local pm=$1 cmd
  # systemd can't be added by a package. (Not checked in the container test,
  # where systemd isn't running.)
  [ -n "${TAPKVM_SETUP_STOP_AFTER_PACKAGES:-}" ] || command -v systemctl >/dev/null \
    || die "systemd (systemctl) not found: TapKVM needs a systemd-based system (distros/README.md)"
  # Installed is not running (WSL1, a chroot, a container): stop before
  # anything is written, not half-way at daemon-reload (D134).
  [ -n "${TAPKVM_SETUP_STOP_AFTER_PACKAGES:-}" ] || [ -d /run/systemd/system ] \
    || die "systemd is installed but not running here (a chroot, container or WSL1?): TapKVM needs a system booted with systemd"
  tools_missing "$pm"
  if [ ${#PF_MISSING[@]} -eq 0 ]; then info "installer tools: all present"; return 0; fi
  if [ "${SKIP_APT:-0}" = 1 ] || [ ${#PF_PKGS[@]} -eq 0 ]; then
    die "the installer needs these tools, which are missing: ${PF_MISSING[*]} (install them and re-run)"
  fi
  info "installing tools the installer needs: ${PF_MISSING[*]} (packages: ${PF_PKGS[*]})"
  case "$pm" in
    apt) DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends "${PF_PKGS[@]}" >/dev/null ;;
    dnf) "$DNF" -q -y --setopt=timeout=30 --setopt=retries=5 install "${PF_PKGS[@]}" < /dev/null >/dev/null ;;
    zypper) "${ZYPPER[@]}" -q install --no-recommends "${PF_PKGS[@]}" >/dev/null ;;
    pacman) pacman -Syu --needed --noconfirm "${PF_PKGS[@]}" >/dev/null ;;   # no partial upgrades (D134)
  esac || warn "the package manager could not install: ${PF_PKGS[*]}"
  local left=()
  for cmd in "${PF_MISSING[@]}"; do command -v "$cmd" >/dev/null || left+=("$cmd"); done
  [ ${#left[@]} -eq 0 ] && return 0
  # Second source (D86).
  local why
  if ! brew_allowed; then
    die "still missing after installing packages: ${left[*]}. Fix the package sources (sudo scripts/preflight.sh --fix), or allow Homebrew as a second source: --allow-brew"
  elif ! why=$(brew_unsupported); then
    die "still missing after installing packages: ${left[*]}. Homebrew can't help here: $why"
  fi
  brew_install "${left[@]}" || true
  hash -r
  for cmd in "${left[@]}"; do command -v "$cmd" >/dev/null || die "$cmd is still missing (not available from the package manager or Homebrew)"; done
}

if pf_is_main; then
  set -uo pipefail
  case "${1:-}" in
    --fix) pf_need_root; preflight_tools "$(pf_pm)" ;;
    ""|--report) tools_report ;;
    *) sed -n '2,11p' "$0"; exit 2 ;;
  esac
fi
