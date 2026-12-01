# Project-local Rust toolchain — the Rust equivalent of a Python venv.
#
#   source scripts/rust-env.sh        # first run installs, later runs just activate
#   cargo build --workspace           # uses the toolchain pinned in rust-toolchain.toml
#   tapkvm_deactivate                    # restore the previous environment
#
# Everything lives in <project>/.rust/ (git-ignored):
#   .rust/rustup   RUSTUP_HOME  - toolchains (exactly the version in rust-toolchain.toml)
#   .rust/cargo    CARGO_HOME   - cargo/rustup binaries, crate registry cache, installed tools
# Nothing is written to ~/.cargo, ~/.rustup or system paths, and the system/distro
# Rust stays untouched. Delete .rust/ to remove it completely.
# See docs/BUILD.md and docs/DECISIONS.md D35.

if [ -n "${BASH_SOURCE[0]:-}" ]; then _tapkvm_src="${BASH_SOURCE[0]}"; else _tapkvm_src="${(%):-%x}"; fi
TAPKVM_ROOT="$(cd "$(dirname "$_tapkvm_src")/.." && pwd)"
unset _tapkvm_src

_TAPKVM_OLD_PATH="$PATH"
_TAPKVM_OLD_RUSTUP_HOME="${RUSTUP_HOME-}"
_TAPKVM_OLD_CARGO_HOME="${CARGO_HOME-}"
_TAPKVM_OLD_PS1="${PS1-}"

export RUSTUP_HOME="$TAPKVM_ROOT/.rust/rustup"
export CARGO_HOME="$TAPKVM_ROOT/.rust/cargo"
export PATH="$CARGO_HOME/bin:$PATH"

if [ ! -x "$CARGO_HOME/bin/rustup" ]; then
  echo "tapkvm: installing a project-local rustup into $TAPKVM_ROOT/.rust (one time)..."
  mkdir -p "$RUSTUP_HOME" "$CARGO_HOME"
  # Official installer; --no-modify-path keeps your shell profile untouched.
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --no-modify-path --default-toolchain none --profile minimal
fi

# Installs the exact pinned toolchain (rust-toolchain.toml) on first use.
(cd "$TAPKVM_ROOT" && rustup show active-toolchain >/dev/null 2>&1 || rustup toolchain install)

PS1="(tapkvm-rust) ${PS1-}"
echo "tapkvm: project Rust active: $(cd "$TAPKVM_ROOT" && rustc --version)"

tapkvm_deactivate() {
  export PATH="$_TAPKVM_OLD_PATH"
  if [ -n "$_TAPKVM_OLD_RUSTUP_HOME" ]; then export RUSTUP_HOME="$_TAPKVM_OLD_RUSTUP_HOME"; else unset RUSTUP_HOME; fi
  if [ -n "$_TAPKVM_OLD_CARGO_HOME" ]; then export CARGO_HOME="$_TAPKVM_OLD_CARGO_HOME"; else unset CARGO_HOME; fi
  PS1="$_TAPKVM_OLD_PS1"
  unset -f tapkvm_deactivate
  unset _TAPKVM_OLD_PATH _TAPKVM_OLD_RUSTUP_HOME _TAPKVM_OLD_CARGO_HOME _TAPKVM_OLD_PS1 TAPKVM_ROOT
}
