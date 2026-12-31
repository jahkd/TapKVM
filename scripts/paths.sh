# shellcheck shell=bash
# Where TapKVM keeps everything that is not the project itself (DECISIONS.md D105).
# Sourced by every script (and by scripts/rust-env.sh); sets variables only.
#
# The project folder holds the project: sources, docs, scripts, packaging and
# the final products in dist/ (its layout: scripts/lib/dist.sh). Everything generated or downloaded lives in one
# cache folder outside it, the same layout on every machine:
#
#   $TAPKVM_CACHE                default ${XDG_CACHE_HOME:-~/.cache}/tapkvm
#     rust/rustup             RUSTUP_HOME: the pinned toolchain (rust-toolchain.toml)
#     rust/cargo              CARGO_HOME: cargo, the crate download cache, cargo tools
#     target/                 CARGO_TARGET_DIR: host builds and tests
#     target-cross/           cross builds (scripts/build-all.sh, both variants)
#     cargo-docker/           crate cache of the build containers
#     tools/                  downloaded tools (Tailwind CLI; checksums stay in tools/)
#     dev/                    the local dev server's data and test sign-in (scripts/dev-server.sh)
#     logs/                   bootstrap, doctor and check logs, coverage report
#
# Override with TAPKVM_CACHE=/somewhere (e.g. a faster disk). Deleting the folder
# is always safe: scripts/bootstrap.sh recreates what is needed.
# scripts/bootstrap.sh also moves the folders older versions kept inside the
# project (.rust, target, target-cross, .cache, .dev, logs, tools/tailwindcss-*).

# The else branch is zsh syntax (this file is also sourced from zsh).
# shellcheck disable=SC2296
if [ -n "${BASH_SOURCE[0]:-}" ]; then _tapkvm_p="${BASH_SOURCE[0]}"; else _tapkvm_p="${(%):-%x}"; fi
TAPKVM_ROOT="$(cd "$(dirname "$_tapkvm_p")/.." && pwd)"
unset _tapkvm_p
export TAPKVM_ROOT
export TAPKVM_CACHE="${TAPKVM_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/tapkvm}"
export TAPKVM_LOGS="$TAPKVM_CACHE/logs"
export TAPKVM_DEV="$TAPKVM_CACHE/dev"
export TAPKVM_TOOLS="$TAPKVM_CACHE/tools"
# A target dir someone set on purpose (CI, an IDE) wins.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$TAPKVM_CACHE/target}"
# A relative one (CI sets "target") starts at the project, for a script that goes to another folder.
case "$CARGO_TARGET_DIR" in /*|[A-Za-z]:*) ;; *) export CARGO_TARGET_DIR="$TAPKVM_ROOT/$CARGO_TARGET_DIR" ;; esac
