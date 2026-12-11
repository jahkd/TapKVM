# shellcheck shell=bash
# Step 6b: shells. bash and zsh installed; zsh with Oh My Zsh as the login shell
# for root and every person's account (D88). The work is in
# scripts/preflight/shells.sh, which also runs on its own.
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

say "6b/8 Shells (bash, zsh, Oh My Zsh)"
[ "${SKIP_APT:-0}" = 1 ] || shells_packages "$PM"
setup_shells
