#!/usr/bin/env bash
# Preflight: do the package sources work? An image that sat on an SD card for
# a year can have package lists past their validity date, expired or missing
# signing keys, and old CA certificates.
#   sudo scripts/preflight/sources.sh          refresh the lists and report what fails
#   sudo scripts/preflight/sources.sh --fix    apply the safe repairs below
# Repairs, all with signature checking left ON:
#   * lists past their validity date (old image, frozen archive): accepted by
#     age; they are still signed and still verified;
#   * expired or missing signing key: update the distribution's key packages
#     from the sources that still verify (key packages are signed themselves);
#   * pacman: initialise and populate the keyring, update the keyring package;
#   * current CA certificates.
# Never done here: `--allow-unauthenticated`, `trusted=yes`, `SigLevel = Never`,
# `--nogpgcheck`, `curl -k`. If the safe repairs don't work, this says what
# failed and how to fix it by hand.
# (Both modes need root: refreshing package lists does.)
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

# dnf: give up on a stalled mirror after 30 s below 10 kB/s and try the next one.
DNF_OPTS=(--setopt=timeout=30 --setopt=minrate=10k --setopt=retries=5)
APT_KEY_TROUBLE='EXPKEYSIG|NO_PUBKEY|KEYEXPIRED|invalid signature'
APT_TROUBLE="$APT_KEY_TROUBLE|not valid yet|is expired|Certificate verification failed"

# What is wrong with an `apt-get update` output: prints one word per problem.
apt_problems() { # stdin: the output
  local out; out=$(cat)
  grep -q 'not valid yet' <<<"$out" && echo clock
  grep -qE 'Release file .* is expired|is expired \(invalid since' <<<"$out" && echo expired-lists
  grep -qE "$APT_KEY_TROUBLE" <<<"$out" && echo keys
  grep -q 'Certificate verification failed' <<<"$out" && echo certificates
  return 0
}

# refresh_package_lists PM [fix]: refresh; with "fix", repair. Sets PKG_LISTS_OK=0|1.
refresh_package_lists() {
  local pm=$1 fix=${2:-} out probs
  PKG_LISTS_OK=1
  case "$pm" in
    apt)
      export DEBIAN_FRONTEND=noninteractive
      out=$(apt-get update -q 2>&1) && ! grep -qE "^(E|W): .*($APT_TROUBLE)" <<<"$out" && return 0
      probs=$(apt_problems <<<"$out")
      if grep -qx clock <<<"$probs"; then
        warn "package lists are dated in the future for this clock: the clock is wrong (scripts/preflight/clock.sh)"
      fi
      if [ "$fix" = fix ] && grep -qx expired-lists <<<"$probs"; then
        warn "some package lists are past their validity date (old image); accepting them by age, signatures are still checked"
        out=$(apt-get update -q -o Acquire::Check-Valid-Until=false 2>&1) || true
      fi
      if [ "$fix" = fix ] && grep -qx keys <<<"$probs"; then
        info "a package source's signing key is expired or missing: updating the key packages from the sources that still verify"
        local k keys=()
        for k in debian-archive-keyring raspberrypi-archive-keyring raspbian-archive-keyring ubuntu-keyring armbian-keyring; do
          dpkg -s "$k" >/dev/null 2>&1 && keys+=("$k")
        done
        [ ${#keys[@]} -eq 0 ] || apt-get install -y -q --only-upgrade "${keys[@]}" >/dev/null 2>&1 || true
        out=$(apt-get update -q 2>&1) || true
      fi
      if grep -qE "^E: |$APT_KEY_TROUBLE" <<<"$out"; then
        PKG_LISTS_OK=0
        warn "package lists could not be refreshed cleanly:"
        grep -E '^(E|W): ' <<<"$out" | head -5 | sed 's/^/      /'
        warn "by hand: a source with an expired key needs its current key from the vendor's site (never 'trusted=yes'); a dead source can be commented out in /etc/apt/sources.list.d/"
      fi ;;
    dnf)
      info "refreshing package lists (Fedora downloads ~100 MB of them the first time; can take a few minutes)"
      if ! out=$("$DNF" "${DNF_OPTS[@]}" -q makecache < /dev/null 2>&1); then
        if [ "$fix" = fix ] && grep -qiE 'gpg|signature|key' <<<"$out"; then
          info "a repository key looks outdated: updating the distribution's key package"
          # The distribution's own key package (Fedora, Enterprise Linux, EPEL).
          for k in fedora-gpg-keys rocky-gpg-keys almalinux-release centos-gpg-keys epel-release; do
            rpm -q "$k" >/dev/null 2>&1 && "$DNF" "${DNF_OPTS[@]}" -q -y upgrade --refresh "$k" < /dev/null >/dev/null 2>&1 || true
          done
        fi
        "$DNF" "${DNF_OPTS[@]}" -q makecache --refresh < /dev/null >/dev/null 2>&1 || { PKG_LISTS_OK=0; warn "package list refresh failed: $(tail -1 <<<"$out")"; }
      fi ;;
    zypper)
      info "refreshing package lists"
      # Plain refresh: a repository with a new key fails here and is reported;
      # keys are never trusted automatically (--gpg-auto-import-keys is not used).
      zr=0; out=$("${ZYPPER[@]}" refresh 2>&1) || { zr=1; PKG_LISTS_OK=0; warn "zypper could not refresh: $(tail -1 <<<"$out")"; }
      # Only a failed refresh can be a key problem (a normal one also says
      # "Looking for gpg keys").
      if [ "$fix" = fix ] && [ "$zr" -ne 0 ] && grep -qiE 'gpg|signature|key' <<<"$out"; then
        warn "a repository key changed: check it with 'zypper refresh' by hand and accept it only if it is the distribution's"
      fi ;;
    pacman)
      out=$(pacman -Sy --noconfirm 2>&1) || PKG_LISTS_OK=0
      # Arch images older than a few months have an outdated keyring: the
      # documented repair is to initialise it and update the keyring package first.
      if [ "$fix" = fix ] && { [ ! -d /etc/pacman.d/gnupg ] || grep -qiE 'signature|keyring|unknown trust|corrupted' <<<"$out"; }; then
        info "refreshing the pacman keyring"
        pacman-key --init >/dev/null 2>&1 || true
        pacman-key --populate >/dev/null 2>&1 || true
        local kr=(archlinux-keyring); pacman -Si archlinuxarm-keyring >/dev/null 2>&1 && kr+=(archlinuxarm-keyring)
        if pacman -Sy --needed --noconfirm "${kr[@]}" >/dev/null 2>&1; then PKG_LISTS_OK=1; else PKG_LISTS_OK=0; fi
      fi
      [ "$PKG_LISTS_OK" = 1 ] || warn "pacman could not refresh its package lists: $(tail -1 <<<"$out")" ;;
    *) PKG_LISTS_OK=0; warn "no supported package manager (apt, dnf/yum, zypper, pacman)" ;;
  esac
  return 0
}

# Current CA certificates: without them HTTPS (updates, the server's own time
# check) fails on an old image even with a correct clock.
ca_certificates() { # ca_certificates PM
  local rc=0
  case "$1" in
    apt) apt-get install -y -q --no-install-recommends ca-certificates >/dev/null 2>&1 ;;
    dnf) "$DNF" "${DNF_OPTS[@]}" -q -y install ca-certificates < /dev/null >/dev/null 2>&1 ;;
    zypper) "${ZYPPER[@]}" -q install ca-certificates >/dev/null 2>&1 ;;
    pacman) pacman -Syu --needed --noconfirm ca-certificates >/dev/null 2>&1 ;;
    *) false ;;
  esac || rc=$?
  if [ "$rc" = 0 ]; then info "CA certificates: current"; else warn "could not install or update ca-certificates"; fi
}

if pf_is_main; then
  set -uo pipefail
  case "${1:-}" in
    --fix) pf_need_root; refresh_package_lists "$(pf_pm)" fix; ca_certificates "$(pf_pm)" ;;
    ""|--report) pf_need_root; refresh_package_lists "$(pf_pm)" ;;
    *) sed -n '2,19p' "$0"; exit 2 ;;
  esac
  [ "$PKG_LISTS_OK" = 1 ] && info "package sources: OK"
  [ "$PKG_LISTS_OK" = 1 ]
fi
