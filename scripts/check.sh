#!/usr/bin/env bash
# The verification gate — run before every commit/push; CI runs the same steps.
#   scripts/check.sh            # fmt + clippy (-D warnings) + unit tests + shell syntax + CSS freshness
#   scripts/check.sh --quick    # fmt + unit tests only
#   scripts/check.sh --e2e      # everything + Docker end-to-end suite (needs Docker, ~5–15 min)
# Output is also written to logs/check-<time>.log. Exit 0 = good to commit.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
MODE=full; [ "${1:-}" = "--quick" ] && MODE=quick; [ "${1:-}" = "--e2e" ] && MODE=e2e
mkdir -p logs
LOG="logs/check-$(date +%Y%m%d-%H%M%S).log"
exec > >(tee -a "$LOG") 2>&1
# shellcheck source=scripts/rust-env.sh
[ -x .rust/cargo/bin/rustup ] && source scripts/rust-env.sh >/dev/null
step() { printf '\n\033[1;36m== %s\033[0m\n' "$*"; }
T0=$(date +%s)

step "format (cargo fmt --check)"
cargo fmt --all -- --check
if [ "$MODE" != quick ]; then
  step "lint (clippy -D warnings)"
  cargo clippy --workspace --all-targets --locked -- -D warnings
fi
step "unit tests"
cargo test --workspace --locked
if [ "$MODE" != quick ]; then
  step "shell scripts parse"
  for f in scripts/*.sh docker/*.sh deploy/*.sh tests/e2e/*.sh .githooks/*; do bash -n "$f"; done
  echo "ok"
  step "compiled CSS is up to date"
  if ls tools/tailwindcss-* >/dev/null 2>&1; then
    cp crates/tapkvm-server/web/app.css "$LOG.css.bak"
    scripts/build-css.sh >/dev/null
    if ! cmp -s "$LOG.css.bak" crates/tapkvm-server/web/app.css; then
      echo "app.css changed after rebuild — commit the regenerated crates/tapkvm-server/web/app.css"; rm -f "$LOG.css.bak"; exit 1
    fi
    rm -f "$LOG.css.bak"; echo "ok"
  else
    echo "skipped (Tailwind CLI not installed: scripts/build-css.sh --fetch)"
  fi
fi
if [ "$MODE" = e2e ]; then
  step "Docker end-to-end suite"
  docker compose -f docker/compose.test.yml up --build --abort-on-container-exit --exit-code-from tester
  docker compose -f docker/compose.test.yml down -v >/dev/null 2>&1 || true
fi
printf '\n\033[1;32mcheck (%s) passed in %ss\033[0m — log: %s\n' "$MODE" "$(( $(date +%s) - T0 ))" "$LOG"
