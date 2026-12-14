#!/usr/bin/env bash
# Preflight: Homebrew as a second source for tools the system's own package
# manager could not provide (D86).
#
#   scripts/preflight/brew.sh                 can Homebrew be used here, is it set up
#   sudo scripts/preflight/brew.sh --setup    install Homebrew's newest release
#   sudo scripts/preflight/brew.sh --update   update Homebrew and the tools TapKVM got from it
#   sudo scripts/preflight/brew.sh --install TOOL...
#
# The system package manager always comes first: its packages are signed,
# updated with the OS and exist for every architecture. Homebrew is only tried
# for a tool that it could not install, and only when:
#   - the owner allowed it (TAPKVM_ALLOW_BREW=1, or the installer's --allow-brew):
#     it downloads software from GitHub that the distribution did not vet;
#   - the machine is x86-64 or 64-bit ARM with glibc. Homebrew has no builds
#     for 32-bit ARM (Pi Zero W, Pi 2/3 with a 32-bit OS) or RISC-V;
#   - git and curl are there (Homebrew itself needs them).
# Homebrew refuses to run as root, so it gets its own account, "linuxbrew",
# with no password and no login shell.
#
# What is locked:
#   - Homebrew itself: its newest release tag (x.y.z; no development branch,
#     no pre-release), looked up on every setup and update.
#   - each tool: brew.lock names the formula and the oldest version TapKVM works
#     with. A tool that installs older than that is refused. (Homebrew serves
#     only the current version of a formula, so the lock is a floor, checked
#     after installing, not a pin to one exact version.)
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

BREW_REPO=https://github.com/Homebrew/brew
BREW_PREFIX=/home/linuxbrew/.linuxbrew
BREW_USER=linuxbrew
BREW_LOCK="$(dirname "${BASH_SOURCE[0]}")/brew.lock"
# Tools taken from Homebrew are linked here, so they are found without
# Homebrew's whole bin folder being on anyone's PATH.
BREW_LINK_DIR=/usr/local/bin

# Why Homebrew can't be used here (empty output and success = it can).
brew_unsupported() {
  case "$(uname -m)" in
    x86_64|aarch64|arm64) ;;
    *) echo "Homebrew has no builds for $(uname -m)"; return 1 ;;
  esac
  [ "$(uname -s)" = Linux ] || { echo "this script is for Linux devices"; return 1; }
  if ldd --version 2>&1 | grep -qi musl; then echo "Homebrew needs glibc (this is a musl system)"; return 1; fi
  command -v git >/dev/null || { echo "Homebrew needs git"; return 1; }
  command -v curl >/dev/null || { echo "Homebrew needs curl"; return 1; }
  return 0
}

brew_allowed() { [ "${TAPKVM_ALLOW_BREW:-0}" = 1 ]; }
brew_present() { [ -x "$BREW_PREFIX/bin/brew" ]; }

# Run brew as its own account, with a fixed environment (no analytics, no
# updating itself in the middle of an install).
brew_run() {
  local shell; shell=$(command -v bash)
  # runuser needs no password and no login shell on the account.
  runuser -u "$BREW_USER" -- env -i HOME=/home/linuxbrew PATH="$BREW_PREFIX/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
    HOMEBREW_NO_ANALYTICS=1 HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_ENV_HINTS=1 HOMEBREW_NO_INSTALL_CLEANUP=1 SHELL="$shell" \
    "$BREW_PREFIX/bin/brew" "$@"
}

# "1.2.10" >= "1.2.9"? (numeric fields; anything after the numbers is ignored)
ver_ge() {
  local a b i x y
  IFS=. read -r -a a <<<"${1%%[!0-9.]*}"; IFS=. read -r -a b <<<"${2%%[!0-9.]*}"
  for i in 0 1 2 3; do
    x=${a[i]:-0}; y=${b[i]:-0}
    [ "$((10#$x))" -gt "$((10#$y))" ] && return 0
    [ "$((10#$x))" -lt "$((10#$y))" ] && return 1
  done
  return 0
}

# brew_lock_line TOOL → "tool formula min-version" (fails if the tool is not in the lock).
brew_lock_line() {
  awk -v t="$1" '$1 == t && $0 !~ /^#/ { print $1, $2, $3; found = 1; exit } END { exit !found }' "$BREW_LOCK"
}

# The version a tool reports (first x.y[.z] in the first line of --version).
tool_version() {
  "$1" --version 2>&1 | head -1 | grep -oE '[0-9]+(\.[0-9]+)+' | head -1
}

brew_setup() {
  local why
  why=$(brew_unsupported) || die "Homebrew can't be used here: $why"
  brew_allowed || die "Homebrew is only installed when you allow it: TAPKVM_ALLOW_BREW=1 (or the installer's --allow-brew)"
  if brew_present; then info "Homebrew: already set up ($(brew_run --version 2>/dev/null | head -1))"; return 0; fi
  local tag
  tag=$(brew_latest_tag) || die "could not look up Homebrew's releases at $BREW_REPO (no network?)"
  info "Homebrew: installing release $tag for the account $BREW_USER"
  if ! id "$BREW_USER" >/dev/null 2>&1; then
    local nologin=/usr/sbin/nologin; [ -x "$nologin" ] || nologin=/sbin/nologin; [ -x "$nologin" ] || nologin=/bin/false
    useradd --system --create-home --home-dir /home/linuxbrew --shell "$nologin" --comment "Homebrew (no login)" "$BREW_USER" \
      || die "could not create the account $BREW_USER"
    usermod --lock "$BREW_USER" 2>/dev/null || true
  fi
  install -d -m 0755 -o "$BREW_USER" -g "$BREW_USER" /home/linuxbrew "$BREW_PREFIX" "$BREW_PREFIX/bin"
  brew_fetch_release "$tag"
  brew_run --version >/dev/null || die "Homebrew was downloaded but does not start"
  info "Homebrew: ready ($(brew_run --version | head -1))"
}

# brew_install TOOL...: each from its locked formula, refused if older than the floor.
brew_install() {
  local tool line formula min ver bin rc=0
  brew_present || brew_setup
  for tool in "$@"; do
    line=$(brew_lock_line "$tool") || { warn "$tool: not in $BREW_LOCK, so not taken from Homebrew"; rc=1; continue; }
    read -r _ formula min <<<"$line"
    info "Homebrew: installing $formula (for $tool)"
    brew_run install --quiet "$formula" </dev/null >/dev/null || { warn "$tool: brew install $formula failed"; rc=1; continue; }
    bin="$BREW_PREFIX/bin/$tool"
    [ -x "$bin" ] || { warn "$tool: $formula was installed but has no $tool"; rc=1; continue; }
    ver=$(tool_version "$bin")
    if [ -n "$ver" ] && ! ver_ge "$ver" "$min"; then
      warn "$tool: Homebrew has $ver, TapKVM needs at least $min: not used"
      rc=1; continue
    fi
    # Never over a tool of the system's own.
    if [ ! -e "$BREW_LINK_DIR/$tool" ] || [ -L "$BREW_LINK_DIR/$tool" ]; then ln -sfn "$bin" "$BREW_LINK_DIR/$tool"; fi
    info "$tool: $formula ${ver:-(version unknown)} from Homebrew"
  done
  return $rc
}

# brew_latest_tag: the newest release of Homebrew (x.y.z tags only, in
# version order). Fails, printing nothing, when the repository can't be read.
brew_latest_tag() {
  local tags
  tags=$(git ls-remote --tags --refs "$BREW_REPO" 2>/dev/null) || return 1
  tags=$(sed -n 's#.*refs/tags/\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)$#\1#p' <<<"$tags" | sort -t. -k1,1n -k2,2n -k3,3n | tail -1)
  [ -n "$tags" ] || return 1
  echo "$tags"
}

# brew_fetch_release TAG: put that release in place (first setup, or a newer
# release came out).
brew_fetch_release() {
  local tag=$1 src="$BREW_PREFIX/Homebrew"
  rm -rf "$src"
  runuser -u "$BREW_USER" -- git -c advice.detachedHead=false clone -q --depth 1 --branch "$tag" "$BREW_REPO" "$src" \
    || die "could not download Homebrew $tag from $BREW_REPO"
  runuser -u "$BREW_USER" -- ln -sfn ../Homebrew/bin/brew "$BREW_PREFIX/bin/brew"
}

# The update routine. Homebrew itself moves to its newest release tag (not
# "brew update", which would follow the development branch). Then the
# formulas TapKVM took from it are upgraded, and each is checked against its
# floor again.
brew_update() {
  brew_present || { info "Homebrew: not set up, nothing to update"; return 0; }
  local tool formula min ver line mine=() bad=0 have
  local tag
  have=$(runuser -u "$BREW_USER" -- git -C "$BREW_PREFIX/Homebrew" describe --tags --exact-match 2>/dev/null || true)
  if ! tag=$(brew_latest_tag); then
    warn "Homebrew: could not look up its releases (no network?); staying at ${have:-the installed version}"
  elif [ "$have" != "$tag" ]; then
    info "Homebrew: moving to release $tag${have:+ (from $have)}"
    brew_fetch_release "$tag"
  else
    info "Homebrew: at the newest release $tag"
  fi
  while read -r tool formula min; do
    case "$tool" in ""|\#*) continue ;; esac
    [ "$(readlink "$BREW_LINK_DIR/$tool" 2>/dev/null)" = "$BREW_PREFIX/bin/$tool" ] && mine+=("$formula:$tool:$min")
  done < "$BREW_LOCK"
  [ ${#mine[@]} -gt 0 ] || { info "Homebrew: no tool in use comes from it"; return 0; }
  # Forget the cached package index so the upgrade sees current versions.
  # shellcheck disable=SC2016 # expanded by the Homebrew user's shell
  runuser -u "$BREW_USER" -- sh -c 'rm -f "$HOME"/.cache/Homebrew/api/*.json' 2>/dev/null || true
  for line in "${mine[@]}"; do
    IFS=: read -r formula tool min <<<"$line"
    brew_run upgrade --quiet "$formula" </dev/null >/dev/null 2>&1 || true
    ver=$(tool_version "$BREW_PREFIX/bin/$tool")
    if [ -n "$ver" ] && ver_ge "$ver" "$min"; then info "$tool: $ver"; else warn "$tool: version ${ver:-unknown} is below $min"; bad=1; fi
  done
  brew_run cleanup --quiet >/dev/null 2>&1 || true
  return $bad
}

brew_report() {
  local why
  if why=$(brew_unsupported); then
    if brew_present; then info "Homebrew: set up ($(brew_run --version 2>/dev/null | head -1 || echo "needs root to query"))"
    else info "Homebrew: usable here as a fallback, not set up (only with TAPKVM_ALLOW_BREW=1 or --allow-brew)"; fi
  else
    info "Homebrew: not usable here ($why); the system's package manager is the only source"
  fi
}

if pf_is_main; then
  set -uo pipefail
  case "${1:-}" in
    --setup) pf_need_root; TAPKVM_ALLOW_BREW=1 brew_setup ;;
    --update) pf_need_root; brew_update ;;
    --install) pf_need_root; shift; [ $# -gt 0 ] || die "--install needs tool names"; TAPKVM_ALLOW_BREW=1 brew_install "$@" ;;
    ""|--report) brew_report ;;
    -h|--help) sed -n '2,27p' "$0"; exit 0 ;;
    *) sed -n '2,27p' "$0"; exit 2 ;;
  esac
fi
