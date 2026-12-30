#!/usr/bin/env bash
# =============================================================================
# TapKVM developer bootstrap: Linux & macOS                 docs/DEV.md
# =============================================================================
# One command from a fresh clone to a working, verified dev environment on
# *this* machine. Safe to re-run (idempotent). Everything is logged to
# ~/.cache/tapkvm/logs/bootstrap-<host>-<time>.log.
# Linux (x86_64, arm64, armhf, riscv64) and macOS (Apple Silicon and Intel; the
# macOS release is built on Apple Silicon only, D147);
# Windows: scripts/bootstrap.ps1.
#
#   scripts/bootstrap.sh              # interactive; asks before sudo installs
#   scripts/bootstrap.sh --yes        # non-interactive (CI, agents, containers)
#   scripts/bootstrap.sh --skip-system   # don't touch system packages
#   scripts/bootstrap.sh --no-verify     # skip the build + test at the end
#   scripts/bootstrap.sh --with-deny     # also install cargo-deny (supply-chain check, pinned)
#   scripts/bootstrap.sh --with-coverage # also install cargo-llvm-cov (test coverage report, pinned)
#                                        # into the cache folder; scripts/check.sh then runs it
#
# Steps:
#   1. detect OS / distro / CPU
#   0. the cache folder outside the project (scripts/paths.sh, D105): toolchain,
#      builds, downloaded tools, logs; folders older versions kept in the project move there
#   2. system packages via apt | dnf | pacman | Homebrew (sudo when needed;
#      Homebrew is offered when missing on macOS):
#      C toolchain, pkg-config, git, curl, jq, GStreamer (+plugins),
#      v4l-utils, ALSA/X11/Wayland/GL headers (GUI client), oathtool (TOTP tests)
#   3. Rust in the cache folder (like a Python venv): exact toolchain from
#      rust-toolchain.toml, plus rust-analyzer for editors/agents
#   4. Tailwind CSS standalone CLI (cache folder, checksum-pinned in tools/) and
#      gitleaks, the secret scanner CI runs (scripts/fetch-gitleaks.sh, pinned)
#   5. git hooks (.githooks: pre-commit = fmt check, pre-push = check gate)
#   6. verify: cargo build + cargo test (workspace)
#   7. environment report (scripts/doctor.sh) → cache folder logs/
# =============================================================================
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
ASSUME_YES=0
SKIP_SYSTEM=0
VERIFY=1
WITH_DENY=0
# Pinned supply-chain tool (deny.toml); keep in sync with .github/workflows/ci.yml.
CARGO_DENY_VERSION=0.22.3
# Pinned coverage tool (scripts/check.sh --coverage).
WITH_COVERAGE=0
CARGO_LLVM_COV_VERSION=0.9.4
for a in "$@"; do
  case "$a" in
    --yes|-y) ASSUME_YES=1 ;;
    --skip-system) SKIP_SYSTEM=1 ;;
    --no-verify) VERIFY=0 ;;
    --with-deny) WITH_DENY=1 ;;
    --with-coverage) WITH_COVERAGE=1 ;;
    -h|--help) sed -n '2,30p' "$0"; exit 0 ;;
    *) echo "unknown option $a (see --help)" >&2; exit 2 ;;
  esac
done

# ------------------------------------------------------------------ logging
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
# Everything generated lives outside the project (D105); older layouts move out.
scripts/cache-migrate.sh
mkdir -p "$TAPKVM_LOGS"
HOST=$(hostname 2>/dev/null || echo host)
LOG="$TAPKVM_LOGS/bootstrap-$HOST-$(date +%Y%m%d-%H%M%S).log"
exec > >(tee -a "$LOG") 2>&1
START=$(date +%s)
say()  { printf '\n\033[1;36m==> %s\033[0m\n' "$*"; }
info() { printf '    %s\n' "$*"; }
warn() { printf '    \033[33mwarning:\033[0m %s\n' "$*"; }
die()  { printf '\033[31merror:\033[0m %s\n    (full log: %s)\n' "$*" "$LOG" >&2; exit 1; }
trap 'die "bootstrap failed at line $LINENO"' ERR
ask() {
  [ "$ASSUME_YES" = 1 ] && return 0
  local a; read -r -p "    $1 [Y/n] " a || true; [[ -z "$a" || "$a" =~ ^[Yy] ]]
}
info "log: $LOG"
info "cache: $TAPKVM_CACHE"
info "repo: $ROOT  (commit $(git rev-parse --short HEAD 2>/dev/null || echo none))"

# ------------------------------------------------------------------ 1. detect
say "1/7 Detecting this machine"
OS=$(uname -s); ARCH=$(uname -m)
FAMILY=unknown
if [ "$OS" = Darwin ]; then
  FAMILY=macos
elif [ -f /etc/os-release ]; then
  . /etc/os-release
  case " ${ID:-} ${ID_LIKE:-} " in
    *" debian "*|*" ubuntu "*|*" raspbian "*) FAMILY=debian ;;
    *" fedora "*|*" rhel "*|*" centos "*) FAMILY=fedora ;;
    *" arch "*|*" manjaro "*) FAMILY=arch ;;
  esac
fi
info "OS: $OS ${PRETTY_NAME:-}  arch: $ARCH  family: $FAMILY"
SUDO=""
if [ "$(id -u)" -ne 0 ] && [ "$FAMILY" != macos ]; then SUDO=sudo; fi

# ---------------------------------------------------------- 2. system packages
say "2/7 System packages"
if [ "$SKIP_SYSTEM" = 1 ]; then
  info "skipped (--skip-system)"
else
  case "$FAMILY" in
    debian)
      PKGS=(build-essential pkg-config git curl ca-certificates jq python3-yaml file xz-utils
            libasound2-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev libxkbcommon-dev
            libwayland-dev libgl1-mesa-dev libegl1-mesa-dev
            gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good
            gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav
            v4l-utils openssh-client oathtool
            qemu-user-binfmt)   # ARM containers on this machine (scripts/lib/qemu.sh, D153)
      MISSING=(); for p in "${PKGS[@]}"; do dpkg -s "$p" >/dev/null 2>&1 || MISSING+=("$p"); done
      if [ ${#MISSING[@]} -eq 0 ]; then info "all ${#PKGS[@]} packages present"
      elif ask "Install ${#MISSING[@]} apt packages (${MISSING[*]:0:6} …)?"; then
        $SUDO apt-get update -q && DEBIAN_FRONTEND=noninteractive $SUDO apt-get install -y -q --no-install-recommends "${MISSING[@]}"
      else warn "skipped; builds/tests may fail: run scripts/doctor.sh"; fi ;;
    fedora)
      PKGS=(gcc gcc-c++ make pkgconf-pkg-config git curl jq python3-pyyaml file xz
            alsa-lib-devel libX11-devel libXcursor-devel libXrandr-devel libXi-devel libxkbcommon-devel
            wayland-devel mesa-libGL-devel mesa-libEGL-devel
            gstreamer1 gstreamer1-plugins-base gstreamer1-plugins-base-tools gstreamer1-plugins-good
            gstreamer1-plugins-bad-free gstreamer1-plugin-openh264 v4l-utils openssh-clients oathtool
            qemu-user-static)   # ARM containers on this machine (scripts/lib/qemu.sh, D153)
      if ask "Install/update dnf packages (${#PKGS[@]})?"; then $SUDO dnf install -y "${PKGS[@]}"; fi ;;
    arch)
      PKGS=(base-devel pkgconf git curl jq python-yaml file xz alsa-lib libx11 libxcursor libxrandr libxi
            libxkbcommon wayland mesa gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad
            gst-plugins-ugly gst-libav v4l-utils openssh oath-toolkit
            qemu-user-static qemu-user-static-binfmt)   # ARM containers (scripts/lib/qemu.sh, D153)
      if ask "Install/update pacman packages (${#PKGS[@]})?"; then $SUDO pacman -S --needed --noconfirm "${PKGS[@]}"; fi ;;
    macos)
      xcode-select -p >/dev/null 2>&1 || { info "installing Xcode Command Line Tools (a dialog may appear)"; xcode-select --install || true; }
      if ! command -v brew >/dev/null; then
        # Homebrew's own locations: Apple Silicon /opt/homebrew, Intel /usr/local.
        for p in /opt/homebrew/bin/brew /usr/local/bin/brew; do [ -x "$p" ] && eval "$("$p" shellenv)" && break; done
      fi
      if ! command -v brew >/dev/null; then
        if ask "Homebrew is missing; install it with its official installer (brew.sh)?"; then
          NONINTERACTIVE=$ASSUME_YES /bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
          for p in /opt/homebrew/bin/brew /usr/local/bin/brew; do [ -x "$p" ] && eval "$("$p" shellenv)" && break; done
        fi
        command -v brew >/dev/null || die "Homebrew is required on macOS: https://brew.sh (then re-run)"
      fi
      PKGS=(git jq pyyaml pkgconf gstreamer oath-toolkit)
      if ask "Install/update Homebrew packages (${PKGS[*]})?"; then brew install "${PKGS[@]}"; fi ;;
    *) warn "unknown distro: install the equivalents of the Debian list in this script manually" ;;
  esac
fi

# ------------------------------------------------------------------- 3. Rust
say "3/7 Rust (project-local, pinned by rust-toolchain.toml)"
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh
if rustup component add rust-analyzer >/dev/null 2>&1; then info "rust-analyzer installed (editors/agents)"; else warn "rust-analyzer not available"; fi
info "$(rustc --version) / $(cargo --version)"
if [ "$WITH_DENY" = 1 ]; then
  if [ "$(cargo deny --version 2>/dev/null)" = "cargo-deny $CARGO_DENY_VERSION" ]; then
    info "cargo-deny $CARGO_DENY_VERSION already installed"
  else
    info "installing cargo-deny $CARGO_DENY_VERSION into $CARGO_HOME/bin (a few minutes, once)"
    cargo install --locked "cargo-deny@$CARGO_DENY_VERSION"
  fi
else
  cargo deny --version >/dev/null 2>&1 || info "cargo-deny not installed (optional supply-chain check): scripts/bootstrap.sh --with-deny"
fi
if [ "$WITH_COVERAGE" = 1 ]; then
  # The compiler's own coverage tools (llvm-profdata, llvm-cov) for the pinned toolchain.
  rustup component add llvm-tools-preview >/dev/null && info "llvm-tools installed"
  if [ "$(cargo llvm-cov --version 2>/dev/null)" = "cargo-llvm-cov $CARGO_LLVM_COV_VERSION" ]; then
    info "cargo-llvm-cov $CARGO_LLVM_COV_VERSION already installed"
  else
    info "installing cargo-llvm-cov $CARGO_LLVM_COV_VERSION into $CARGO_HOME/bin (a few minutes, once)"
    cargo install --locked "cargo-llvm-cov@$CARGO_LLVM_COV_VERSION"
  fi
fi

# --------------------------------------------------------- 4. the admin page
say "4/7 Packages of the admin page (only needed to change it, and for scripts/check.sh)"
if scripts/build-portal.sh --setup; then info "ok"; else warn "no Node.js, or no network: only needed to change the admin page and for scripts/check.sh"; fi
# The secret scanner CI runs, so scripts/check.sh runs it before every commit too.
if scripts/fetch-gitleaks.sh >/dev/null; then info "gitleaks ok"; else warn "gitleaks unavailable: the secret scan then runs only on GitHub"; fi

# -------------------------------------------------------------- 5. git hooks
say "5/7 Git hooks"
if git rev-parse --git-dir >/dev/null 2>&1; then
  scripts/install-hooks.sh
else
  warn "not a git checkout; hooks skipped"
fi

# ----------------------------------------------------------------- 6. verify
say "6/7 Verify: build + unit tests"
if [ "$VERIFY" = 1 ]; then
  cargo build --workspace --locked
  cargo test --workspace --locked
else
  info "skipped (--no-verify)"
fi

# ----------------------------------------------------------------- 7. report
say "7/7 Environment report"
scripts/doctor.sh || warn "doctor reported missing optional tools (see above)"

cat <<EOF

$(printf '\033[1;32m')Dev environment ready$(printf '\033[0m') in $(( $(date +%s) - START )) s.
  Activate Rust in a shell:   source scripts/rust-env.sh
  Before every commit/push:   scripts/check.sh            (CI runs the same)
  Run the server locally:     scripts/dev-server.sh
  Agents start with:          AGENTS.md
  Log of this run:            $LOG
EOF
