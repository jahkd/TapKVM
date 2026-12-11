#!/usr/bin/env bash
# =============================================================================
# TapKVM developer bootstrap — Linux & macOS                 docs/DEV.md
# =============================================================================
# One command from a fresh clone to a working, verified dev environment on
# *this* machine. Safe to re-run (idempotent). Everything is logged to
# logs/bootstrap-<host>-<time>.log.
#
#   scripts/bootstrap.sh              # interactive; asks before sudo installs
#   scripts/bootstrap.sh --yes        # non-interactive (CI, agents, containers)
#   scripts/bootstrap.sh --skip-system   # don't touch system packages
#   scripts/bootstrap.sh --no-verify     # skip the build + test at the end
#   scripts/bootstrap.sh --with-deny     # also install cargo-deny (supply-chain check, pinned)
#   scripts/bootstrap.sh --with-coverage # also install cargo-llvm-cov (test coverage report, pinned)
#                                        # into .rust/cargo/bin; scripts/check.sh then runs it
#
# Steps:
#   1. detect OS / distro / CPU
#   2. system packages via apt | dnf | pacman | zypper | brew (sudo when needed):
#      C toolchain, pkg-config, git, curl, jq, GStreamer (+plugins),
#      v4l-utils, ALSA/X11/Wayland/GL headers (GUI client), oathtool (TOTP tests)
#   3. Rust, project-local (.rust/, like a Python venv) — exact toolchain from
#      rust-toolchain.toml, plus rust-analyzer for editors/agents
#   4. Tailwind CSS standalone CLI (tools/, checksum-pinned)
#   5. git hooks (.githooks: pre-commit = fmt check, pre-push = check gate)
#   6. verify: cargo build + cargo test (workspace)
#   7. environment report (scripts/doctor.sh) → logs/
# Windows: use scripts/bootstrap.ps1.
# =============================================================================
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
ASSUME_YES=0
SKIP_SYSTEM=0
VERIFY=1
WITH_DENY=0
# Pinned supply-chain tool (deny.toml); keep in sync with .github/workflows/ci.yml.
CARGO_DENY_VERSION=0.22.2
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
mkdir -p logs
HOST=$(hostname 2>/dev/null || echo host)
LOG="logs/bootstrap-$HOST-$(date +%Y%m%d-%H%M%S).log"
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
    *" suse "*|*" opensuse"*) FAMILY=suse ;;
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
      PKGS=(build-essential pkg-config git curl ca-certificates jq file xz-utils
            libasound2-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev libxkbcommon-dev
            libwayland-dev libgl1-mesa-dev libegl1-mesa-dev
            gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good
            gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav
            v4l-utils openssh-client oathtool)
      MISSING=(); for p in "${PKGS[@]}"; do dpkg -s "$p" >/dev/null 2>&1 || MISSING+=("$p"); done
      if [ ${#MISSING[@]} -eq 0 ]; then info "all ${#PKGS[@]} packages present"
      elif ask "Install ${#MISSING[@]} apt packages (${MISSING[*]:0:6} …)?"; then
        $SUDO apt-get update -q && DEBIAN_FRONTEND=noninteractive $SUDO apt-get install -y -q --no-install-recommends "${MISSING[@]}"
      else warn "skipped; builds/tests may fail — run scripts/doctor.sh"; fi ;;
    fedora)
      PKGS=(gcc gcc-c++ make pkgconf-pkg-config git curl jq file xz
            alsa-lib-devel libX11-devel libXcursor-devel libXrandr-devel libXi-devel libxkbcommon-devel
            wayland-devel mesa-libGL-devel mesa-libEGL-devel
            gstreamer1 gstreamer1-plugins-base gstreamer1-plugins-base-tools gstreamer1-plugins-good
            gstreamer1-plugins-bad-free gstreamer1-plugin-openh264 v4l-utils openssh-clients oathtool)
      if ask "Install/update dnf packages (${#PKGS[@]})?"; then $SUDO dnf install -y "${PKGS[@]}"; fi ;;
    arch)
      PKGS=(base-devel pkgconf git curl jq file xz alsa-lib libx11 libxcursor libxrandr libxi
            libxkbcommon wayland mesa gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad
            gst-plugins-ugly gst-libav v4l-utils openssh oath-toolkit)
      if ask "Install/update pacman packages (${#PKGS[@]})?"; then $SUDO pacman -S --needed --noconfirm "${PKGS[@]}"; fi ;;
    suse)
      PKGS=(gcc gcc-c++ make pkg-config git curl jq file xz alsa-devel libX11-devel libXcursor-devel
            libXrandr-devel libXi-devel libxkbcommon-devel wayland-devel Mesa-libGL-devel gstreamer
            gstreamer-plugins-base gstreamer-plugins-good gstreamer-plugins-bad v4l-utils openssh oath-toolkit)
      if ask "Install/update zypper packages (${#PKGS[@]})?"; then $SUDO zypper -n install "${PKGS[@]}"; fi ;;
    macos)
      xcode-select -p >/dev/null 2>&1 || { info "installing Xcode Command Line Tools (a dialog may appear)"; xcode-select --install || true; }
      command -v brew >/dev/null || die "Homebrew is required: https://brew.sh (then re-run)"
      PKGS=(git jq gstreamer oath-toolkit)
      if ask "Install/update Homebrew packages (${PKGS[*]})?"; then brew install "${PKGS[@]}"; fi ;;
    *) warn "unknown distro: install the equivalents of the Debian list in this script manually" ;;
  esac
fi

# ------------------------------------------------------------------- 3. Rust
say "3/7 Rust (project-local, pinned by rust-toolchain.toml)"
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh
rustup component add rust-analyzer >/dev/null 2>&1 && info "rust-analyzer installed (editors/agents)" || warn "rust-analyzer not available"
info "$(rustc --version) / $(cargo --version)"
if [ "$WITH_DENY" = 1 ]; then
  if [ "$(cargo deny --version 2>/dev/null)" = "cargo-deny $CARGO_DENY_VERSION" ]; then
    info "cargo-deny $CARGO_DENY_VERSION already installed"
  else
    info "installing cargo-deny $CARGO_DENY_VERSION into .rust/cargo/bin (a few minutes, once)"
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
    info "installing cargo-llvm-cov $CARGO_LLVM_COV_VERSION into .rust/cargo/bin (a few minutes, once)"
    cargo install --locked "cargo-llvm-cov@$CARGO_LLVM_COV_VERSION"
  fi
fi

# --------------------------------------------------------------- 4. Tailwind
say "4/7 Tailwind CSS standalone CLI (only needed to change GUI styles)"
if scripts/build-css.sh --fetch; then info "ok"; else warn "Tailwind CLI unavailable (offline?) — only needed when editing GUI classes"; fi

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
