#!/usr/bin/env bash
# The verification gate — run before every commit/push; CI runs the same steps.
#   scripts/check.sh            # fmt + clippy (-D warnings) + unit tests + shell syntax + CSS freshness
#   scripts/check.sh --quick    # fmt + unit tests only
#   scripts/check.sh --e2e      # everything + Docker end-to-end suite (needs Docker, ~5–15 min)
#   scripts/check.sh --deny     # also *require* the supply-chain check (fails if cargo-deny is missing;
#                               # combine with --quick to run it in the fast loop too)
#   scripts/check.sh --no-deny  # skip the supply-chain check (e.g. offline: it fetches RustSec advisories)
#   scripts/check.sh --coverage # run the unit tests with coverage instead: HTML report in $TAPKVM_LOGS/coverage/html/ (cache folder),
#                               # per-file table in $TAPKVM_LOGS/coverage/summary.txt. Needs scripts/bootstrap.sh
#                               # --with-coverage. A second, instrumented build: slow and several GB of
#                               # RAM and disk, so it is opt-in and not part of the pre-push hook.
#   scripts/check.sh --distros  # also every supported distribution in containers (scripts/test-distros.sh, D142):
#                               # unit tests on plain images, our packages and the upgrade from the previous
#                               # release (when dist/release has them), the installer's package step. Needs
#                               # Docker and an x86-64 build; run before tagging a release (docs/RELEASING.md).
# Supply chain (deny.toml): licenses, RustSec advisories, banned crates, sources. Runs in full/e2e
# mode whenever cargo-deny is installed (scripts/bootstrap.sh --with-deny), otherwise prints SKIP.
# Output is also written to $TAPKVM_LOGS/check-<time>.log (~/.cache/tapkvm/logs, scripts/paths.sh). Exit 0 = good to commit.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
MODE=full; DENY=auto; COVERAGE=0; DISTROS=0
for a in "$@"; do
  case "$a" in
    --quick) MODE=quick ;;
    --e2e) MODE=e2e ;;
    --deny) DENY=require ;;
    --no-deny) DENY=off ;;
    --coverage) COVERAGE=1 ;;
    --distros) DISTROS=1 ;;
    -h|--help) sed -n '2,19p' "$0"; exit 0 ;;
    *) echo "unknown option $a (see --help)" >&2; exit 2 ;;
  esac
done
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
mkdir -p "$TAPKVM_LOGS"
LOG="$TAPKVM_LOGS/check-$(date +%Y%m%d-%H%M%S).log"
exec > >(tee -a "$LOG") 2>&1
# shellcheck source=scripts/rust-env.sh
[ -x "$TAPKVM_CACHE/rust/cargo/bin/rustup" ] && source scripts/rust-env.sh >/dev/null
step() { printf '\n\033[1;36m== %s\033[0m\n' "$*"; }
T0=$(date +%s)

# Build folders and logs only grow; sweep them when they pass the limit (scripts/clean-stale.sh).
scripts/clean-stale.sh || true

step "no tool or assistant attribution in files or history (scripts/lib/check-attribution.sh)"
scripts/lib/check-attribution.sh
scripts/lib/test-attribution.sh
# Secrets committed by mistake: the same scan as CI's (codeql.yml), when gitleaks is installed.
if command -v gitleaks >/dev/null; then
  step "no secrets in the history (gitleaks)"
  gitleaks git --redact --no-banner --exit-code 1 .
fi
step "shell scripts (shellcheck -x on every script under scripts/, .shellcheckrc)"
if command -v shellcheck >/dev/null; then
  sh_files=()
  while IFS= read -r f; do
    case "$f" in
      *.sh) sh_files+=("$f") ;;
      *.*) ;;
      *) if head -n1 "$f" 2>/dev/null | grep -qE '^#!.*\b(ba)?sh\b'; then sh_files+=("$f"); fi ;;
    esac
  done < <(git ls-files scripts)
  shellcheck -x "${sh_files[@]}"
  echo "shellcheck: ${#sh_files[@]} scripts clean"
elif [ -n "${CI:-}" ]; then
  echo "shellcheck is required in CI" >&2; exit 1
else
  echo "shellcheck not installed: skipped (install it: apt install shellcheck)"
fi

step "no debugging leftovers (dbg!, todo!, unimplemented!) in Rust sources"
if leftovers=$(git grep -nE '\b(dbg|todo|unimplemented)!' -- '*.rs' ':!third_party' ':!vendor'); then
  echo "$leftovers" >&2; echo "remove these before committing" >&2; exit 1
fi
echo "none"
step "one version everywhere (scripts/lib/check-versions.sh)"
scripts/lib/check-versions.sh
step "docs: links, named files and scripts exist, no old dist/ paths (scripts/lib/check-docs.sh)"
scripts/lib/check-docs.sh
step "dist/ holds only dist/prod, dist/dev and dist/release, every binaries folder its binaries (scripts/lib/dist.sh)"
bash -c 'source scripts/lib/dist.sh && dist_check'

step "format (cargo fmt --check)"
cargo fmt --all -- --check
if [ "$MODE" != quick ]; then
  step "lint (clippy -D warnings)"
  cargo clippy --workspace --all-targets --locked -- -D warnings
  step "lint: headless client (no GUI feature, as packaged for the Pi)"
  cargo clippy -p tapkvm-client --no-default-features --all-targets --locked -- -D warnings
  # The server without Remote Desktop and VNC (D65, D128) must still build.
  cargo check -p tapkvm-server --no-default-features --locked
fi
# D142: in the full run no test may be skipped. Ignored tests run too (the one
# today needs the internet), and a test that skips for missing hardware
# (testtmp::skip_hardware) writes to TAPKVM_TEST_SKIPS: then the check fails.
# A missing tool is never a skip: the test itself fails (testtmp::need_tool).
TEST_ARGS=()
export TAPKVM_TEST_SKIPS="${TMPDIR:-/tmp}/tapkvm-test-skips.$$"
rm -f "$TAPKVM_TEST_SKIPS"
[ "$MODE" = quick ] || TEST_ARGS=(--include-ignored)
no_skips() {
  if [ "$MODE" != quick ] && [ -s "$TAPKVM_TEST_SKIPS" ]; then
    echo "tests were skipped (not allowed in the full run):" >&2; sed 's/^/  /' "$TAPKVM_TEST_SKIPS" >&2
    rm -f "$TAPKVM_TEST_SKIPS"; exit 1
  fi
  rm -f "$TAPKVM_TEST_SKIPS"
}
if [ "$COVERAGE" = 1 ]; then
  step "unit tests with coverage (cargo llvm-cov)"
  if ! cargo llvm-cov --version >/dev/null 2>&1; then
    echo "cargo-llvm-cov is not installed (--coverage given): scripts/bootstrap.sh --with-coverage"; exit 1
  fi
  mkdir -p "$TAPKVM_LOGS/coverage"
  # Vendored third-party crates and the test suites themselves are not what we
  # measure; neither are the thin hardware and display layers (*_sys.rs, listed
  # in docs/TESTING.md, D142), which only a device or a screen can run.
  COV_IGNORE='(^|/)(third_party|fuzz|xtask)/|/src/tests/|/crates/[^/]+/tests/|_sys\.rs$'
  cargo llvm-cov --workspace --locked --ignore-filename-regex "$COV_IGNORE" --html --output-dir "$TAPKVM_LOGS/coverage" -- "${TEST_ARGS[@]}"
  cargo llvm-cov report --ignore-filename-regex "$COV_IGNORE" --summary-only | tee "$TAPKVM_LOGS/coverage/summary.txt"
  echo "coverage: open $TAPKVM_LOGS/coverage/html/index.html; table in $TAPKVM_LOGS/coverage/summary.txt"
  # D142: at least 90 % of lines.
  cargo llvm-cov report --ignore-filename-regex "$COV_IGNORE" --summary-only --fail-under-lines 90 >/dev/null \
    || { echo "coverage below 90 % of lines (see the TOTAL row above)" >&2; exit 1; }
  no_skips
else
  step "unit tests"
  cargo test --workspace --locked -- "${TEST_ARGS[@]}"
  no_skips
fi
# D142: development switches only with the dev-tools feature.
step "production build has no development switches (serve --help)"
dev_switches=$(cargo run -q --locked -p tapkvm-server -- serve --help | grep -oE -- '--(simulate-[a-z-]+|dev-http-port)' || true)
if [ -n "$dev_switches" ]; then echo "development switches in a production build: $dev_switches" >&2; exit 1; fi
echo "none listed"
if [ "$MODE" != quick ]; then
  # The Windows server and viewer share most code with Linux; Unix-only calls
  # outside `cfg(unix)` broke that build once without any Linux check noticing.
  step "Windows build compiles"
  if rustup target list --installed 2>/dev/null | grep -qx x86_64-pc-windows-gnu && command -v x86_64-w64-mingw32-gcc >/dev/null; then
    cargo check --locked --target x86_64-pc-windows-gnu -p tapkvm-server -p tapkvm-client
    echo "ok"
  else
    echo "skipped (needs: rustup target add x86_64-pc-windows-gnu, and mingw-w64); scripts/build-all.sh and CI build it"
  fi
fi
if [ "$DENY" = require ] || { [ "$DENY" = auto ] && [ "$MODE" != quick ]; }; then
  step "supply chain (cargo deny check: licenses, advisories, bans, sources)"
  if cargo deny --version >/dev/null 2>&1; then
    # Warnings (duplicate crate versions) are informational; run `cargo deny check` to see them.
    cargo deny --locked --log-level error check --hide-inclusion-graph
  elif [ "$DENY" = require ]; then
    echo "cargo-deny is not installed (--deny given): scripts/bootstrap.sh --with-deny"; exit 1
  else
    echo "SKIP: cargo-deny not installed — install: scripts/bootstrap.sh --with-deny"
    echo "      (or: cargo install --locked cargo-deny@0.22.2); force with --deny, silence with --no-deny"
  fi
fi
if [ "$MODE" != quick ]; then
  step "shell scripts parse"
  # nullglob: a pattern that matches nothing is skipped, not passed on literally.
  shopt -s nullglob
  n=0
  for f in scripts/*.sh scripts/*/*.sh docker/*.sh deploy/*.sh tests/e2e/*.sh .githooks/* packaging/deb/*/postinst packaging/deb/*/prerm packaging/deb/*/postrm packaging/deb/*.sh packaging/deb/*/*.sh packaging/rpm/*.sh packaging/windows/*.sh; do
    bash -n "$f"; n=$((n + 1))
  done
  shopt -u nullglob
  sh -n packaging/viewer/tapkvm-viewer-kiosk; bash -n packaging/viewer/test-kiosk.sh; n=$((n + 2))
  echo "$n scripts"
  echo "ok"
  step "full-screen launcher (packaging/viewer/test-kiosk.sh)"
  packaging/viewer/test-kiosk.sh
  echo "ok"
  step "installer choices kept between runs (scripts/lib/test-install-env.sh)"
  scripts/lib/test-install-env.sh
  echo "ok"
  step "update apply and roll-back with a mocked systemctl (scripts/lib/test-update-apply.sh)"
  scripts/lib/test-update-apply.sh
  echo "ok"
  step "hardware watchdog setup with a mocked systemctl (scripts/lib/test-watchdog.sh)"
  scripts/lib/test-watchdog.sh
  step "snapshot folder names of the release script (scripts/lib/test-release.sh)"
  scripts/lib/test-release.sh
  step "dist/ layout rules (scripts/lib/test-dist.sh)"
  scripts/lib/test-dist.sh
  step "the docs check itself (scripts/lib/test-docs.sh)"
  scripts/lib/test-docs.sh
  echo "ok"
  step "third-party notices are up to date"
  cargo xtask notices --check
  echo "ok"
  step "compiled CSS is up to date"
  if ls "$TAPKVM_TOOLS"/tailwindcss-* >/dev/null 2>&1; then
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
  step "uninstaller in a clean container (scripts/lib/test-uninstall.sh)"
  scripts/lib/test-uninstall.sh
  echo "ok"
  step "Docker end-to-end suite"
  # Start from empty volumes: data left by an earlier run makes user/client creation fail.
  docker compose -f docker/compose.test.yml down -v >/dev/null 2>&1 || true
  docker compose -f docker/compose.test.yml up --build --abort-on-container-exit --exit-code-from tester
  docker compose -f docker/compose.test.yml down -v >/dev/null 2>&1 || true
fi
if [ "$DISTROS" = 1 ]; then
  step "supported distributions in containers (scripts/test-distros.sh)"
  scripts/test-distros.sh
fi
printf '\n\033[1;32mcheck (%s) passed in %ss\033[0m — log: %s\n' "$MODE" "$(( $(date +%s) - T0 ))" "$LOG"
