# shellcheck shell=bash
# Project-pinned Rust toolchain — the Rust equivalent of a Python venv.
#
#   source scripts/rust-env.sh        # first run installs, later runs just activate
#   cargo build --workspace           # uses the toolchain pinned in rust-toolchain.toml
#   tapkvm_deactivate                    # restore the previous environment
#
# Everything lives outside the project, in the TapKVM cache folder (scripts/paths.sh,
# DECISIONS.md D105; default ~/.cache/tapkvm):
#   rust/rustup   RUSTUP_HOME       - toolchains (exactly the version in rust-toolchain.toml)
#   rust/cargo    CARGO_HOME        - cargo/rustup binaries, crate download cache, cargo tools
#   target/       CARGO_TARGET_DIR  - build output
# Nothing is written to ~/.cargo, ~/.rustup or system paths, and the system/distro
# Rust stays untouched. Delete the cache folder to remove it completely.
# Linux and macOS (Intel and Apple Silicon); Windows: scripts/rust-env.ps1.
# See docs/BUILD.md and docs/DECISIONS.md D35.

# The else branch is zsh syntax (this file is also sourced from zsh).
# shellcheck disable=SC2296
if [ -n "${BASH_SOURCE[0]:-}" ]; then _tapkvm_src="${BASH_SOURCE[0]}"; else _tapkvm_src="${(%):-%x}"; fi
_tapkvm_dir="$(cd "$(dirname "$_tapkvm_src")" && pwd)"
unset _tapkvm_src

_TAPKVM_OLD_PATH="$PATH"
_TAPKVM_OLD_RUSTUP_HOME="${RUSTUP_HOME-}"
_TAPKVM_OLD_CARGO_HOME="${CARGO_HOME-}"
_TAPKVM_OLD_CARGO_TARGET_DIR="${CARGO_TARGET_DIR-}"
_TAPKVM_OLD_PS1="${PS1-}"

# shellcheck source=scripts/paths.sh
. "$_tapkvm_dir/paths.sh"
unset _tapkvm_dir
# Older versions kept the toolchain inside the project: move it out once.
if [ -d "$TAPKVM_ROOT/.rust" ] && [ ! -d "$TAPKVM_CACHE/rust" ]; then
  bash "$TAPKVM_ROOT/scripts/cache-migrate.sh"
fi

export RUSTUP_HOME="$TAPKVM_CACHE/rust/rustup"
export CARGO_HOME="$TAPKVM_CACHE/rust/cargo"
export PATH="$CARGO_HOME/bin:$PATH"

if [ ! -x "$CARGO_HOME/bin/rustup" ]; then
  echo "tapkvm: installing rustup into $TAPKVM_CACHE/rust (one time)..."
  mkdir -p "$RUSTUP_HOME" "$CARGO_HOME"
  # Official installer; --no-modify-path keeps your shell profile untouched.
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --no-modify-path --default-toolchain none --profile minimal
fi

# Installs the exact pinned toolchain (rust-toolchain.toml) on first use.
(
  cd "$TAPKVM_ROOT" || exit 1
  if ! rustup show active-toolchain >/dev/null 2>&1; then rustup toolchain install; fi
)

PS1="(tapkvm-rust) ${PS1-}"
echo "tapkvm: project Rust active: $(cd "$TAPKVM_ROOT" && rustc --version); builds in $CARGO_TARGET_DIR"

tapkvm_deactivate() {
  export PATH="$_TAPKVM_OLD_PATH"
  if [ -n "$_TAPKVM_OLD_RUSTUP_HOME" ]; then export RUSTUP_HOME="$_TAPKVM_OLD_RUSTUP_HOME"; else unset RUSTUP_HOME; fi
  if [ -n "$_TAPKVM_OLD_CARGO_HOME" ]; then export CARGO_HOME="$_TAPKVM_OLD_CARGO_HOME"; else unset CARGO_HOME; fi
  if [ -n "$_TAPKVM_OLD_CARGO_TARGET_DIR" ]; then export CARGO_TARGET_DIR="$_TAPKVM_OLD_CARGO_TARGET_DIR"; else unset CARGO_TARGET_DIR; fi
  PS1="$_TAPKVM_OLD_PS1"
  unset -f tapkvm_deactivate
  unset _TAPKVM_OLD_PATH _TAPKVM_OLD_RUSTUP_HOME _TAPKVM_OLD_CARGO_HOME _TAPKVM_OLD_CARGO_TARGET_DIR _TAPKVM_OLD_PS1 \
    TAPKVM_ROOT TAPKVM_CACHE TAPKVM_LOGS TAPKVM_DEV TAPKVM_TOOLS
}
