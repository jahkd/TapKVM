#!/usr/bin/env bash
# shellcheck disable=SC2329  # the st_* stages run as scripts/lib/load.sh jobs
# The verification gate: run before every commit/push; CI runs the same steps.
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
#                               # unit tests on plain images, this commit's x86-64 build packaged (built by the
#                               # stage, D146) and the upgrade from the previous release (when dist/release has
#                               # one), the installer's package step, the whole installer with systemd running
#                               # (scripts/test-systemd-install.sh, D156); the Linux client on older systems,
#                               # ARM under qemu (scripts/test-client-floor.sh, D153); the ARM packages under
#                               # qemu (scripts/test-arm-packages.sh, D156); what cloudflared can reach (scripts/test-tunnel-unit.sh, D159). Needs Docker; run before tagging a release
#                               # (docs/RELEASING.md).
#   scripts/check.sh --codeql   # also code scanning as CI runs it (scripts/lib/codeql-local.sh, about 8 minutes;
#                               # scripts/fetch-codeql.sh installs the CLI); results not in .codeql-accepted fail
#   scripts/check.sh --jobs N   # how many stages and test binaries at once (default: automatic, about 90% of
#                               # this machine, scripts/lib/load.sh); --jobs 1 runs everything one after another
#   scripts/check.sh --max-load F  # the load to aim for, as a fraction of the threads (default 0.9)
#   TAPKVM_LIMIT_FACTOR=2 scripts/check.sh  # each stage has a time limit (stage_limit below); this makes
#                               # every limit two times as long, for a slow or very busy computer
# Supply chain (deny.toml): licenses, RustSec advisories, banned crates, sources. Runs in full/e2e
# mode whenever cargo-deny is installed (scripts/bootstrap.sh --with-deny), otherwise prints SKIP.
# Output is also written to $TAPKVM_LOGS/check-<time>.log (~/.cache/tapkvm/logs, scripts/paths.sh). Exit 0 = good to commit.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
MODE=full; DENY=auto; COVERAGE=0; DISTROS=0; CODEQL=0
# --jobs N / --max-load F: how much runs side by side (scripts/lib/load.sh; default automatic, about
# 90% of this machine; --jobs 1: every stage and every test binary one after another, as before).
# shellcheck source=scripts/lib/load.sh
source "$ROOT/scripts/lib/load.sh"
load_args "$@"; set -- ${LOAD_REST[@]+"${LOAD_REST[@]}"}
for a in "$@"; do
  case "$a" in
    --quick) MODE=quick ;;
    --e2e) MODE=e2e ;;
    --deny) DENY=require ;;
    --no-deny) DENY=off ;;
    --coverage) COVERAGE=1 ;;
    --distros) DISTROS=1 ;;
    --codeql) CODEQL=1 ;;
    -h|--help) sed -n '/^#   scripts\/check.sh/,/^# Supply chain/{/^# Supply chain/!p}' "$0"; exit 0 ;;
    *) echo "unknown option $a (see --help)" >&2; exit 2 ;;
  esac
done
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
# TAPKVM_CHECK_PLAN_ONLY=1: print the stages and lanes this machine gets, run nothing
# (scripts/lib/test-load.sh checks the sums on fake 4-, 12- and 64-thread machines).
PLAN_ONLY=${TAPKVM_CHECK_PLAN_ONLY:-}
if [ -z "$PLAN_ONLY" ]; then
  mkdir -p "$TAPKVM_LOGS"
  LOG="$TAPKVM_LOGS/check-$(date +%Y%m%d-%H%M%S).log"
  # A Ctrl-C, a closed terminal or a stop does not end tee: the last lines go through it.
  # (-i is for the Ctrl-C: bash does not pass on a trap '' INT here.)
  exec > >(trap '' HUP TERM; exec tee -a -i "$LOG") 2>&1
  # shellcheck source=scripts/rust-env.sh
  [ -x "$TAPKVM_CACHE/rust/cargo/bin/rustup" ] && source scripts/rust-env.sh >/dev/null
fi
step() { printf '\n\033[1;36m== %s\033[0m\n' "$*"; }
T0=$(date +%s)

# Build folders and logs only grow; sweep them when they pass the limit (scripts/clean-stale.sh).
[ -n "$PLAN_ONLY" ] || scripts/clean-stale.sh || true

# The stages. Each is a function with its own log; the independent ones run
# side by side through scripts/lib/load.sh, and the summary below lists them
# in this order, with every failure. Stages that need cargo run one after
# another in st_rust (cargo locks its build folder anyway), with most threads.
st_attribution() {
  scripts/lib/check-attribution.sh
  scripts/lib/test-attribution.sh
}
st_gitleaks() { "$GITLEAKS" git --redact --verbose --no-banner --exit-code 1 .; }
st_codeql() { scripts/lib/codeql-local.sh; }
st_shellcheck() {
  if command -v shellcheck >/dev/null; then
    local sh_files=() f v
    # 0.9 and older report functions called indirectly (load.sh jobs, traps)
    # as unreachable; the directives here use 0.10's SC2329 for those.
    v=$(shellcheck --version | sed -n 's/^version: //p')
    case "$v" in
      0.[0-9]|0.[0-9].*) echo "shellcheck $v is too old: 0.10 or later is needed (https://github.com/koalaman/shellcheck/releases)" >&2; return 1 ;;
    esac
    while IFS= read -r f; do
      case "$f" in
        *.sh) sh_files+=("$f") ;;
        *.*) ;;
        *) if head -n1 "$f" 2>/dev/null | grep -qE '^#!.*\b(ba)?sh\b'; then sh_files+=("$f"); fi ;;
      esac
    done < <(git ls-files scripts packaging; git ls-files --others --exclude-standard scripts packaging)
    shellcheck -x "${sh_files[@]}"
    echo "shellcheck: ${#sh_files[@]} scripts clean"
  elif [ -n "${CI:-}" ]; then
    echo "shellcheck is required in CI" >&2; return 1
  else
    echo "shellcheck not installed: skipped (0.10 or later: https://github.com/koalaman/shellcheck/releases)"
  fi
}
st_leftovers() {
  local leftovers
  if leftovers=$(git grep -nE '\b(dbg|todo|unimplemented)!' -- '*.rs' ':!third_party' ':!vendor'); then
    echo "$leftovers" >&2; echo "remove these before committing" >&2; return 1
  fi
  echo "none"
}
st_versions() { scripts/lib/check-versions.sh; }
st_docs() { scripts/lib/check-docs.sh; }
st_ste() { scripts/lib/check-ste.sh; }
st_tests() { scripts/lib/check-tests.sh; }
st_dist() { bash -c 'source scripts/lib/dist.sh && dist_check'; }
# D142: in the full run no test may be skipped. Ignored tests run too (the one
# today needs the internet), and a test that skips for missing hardware
# (testtmp::skip_hardware) writes to TAPKVM_TEST_SKIPS: then the check fails.
# A missing tool is never a skip: the test itself fails (testtmp::need_tool).
TEST_ARGS=()
export TAPKVM_TEST_SKIPS="${TMPDIR:-/tmp}/tapkvm-test-skips.$$"
[ -n "$PLAN_ONLY" ] || rm -f "$TAPKVM_TEST_SKIPS"
[ "$MODE" = quick ] || TEST_ARGS=(--include-ignored)
no_skips() {
  if [ "$MODE" != quick ] && [ -s "$TAPKVM_TEST_SKIPS" ]; then
    echo "tests were skipped (not allowed in the full run):" >&2; sed 's/^/  /' "$TAPKVM_TEST_SKIPS" >&2
    rm -f "$TAPKVM_TEST_SKIPS"; return 1
  fi
  rm -f "$TAPKVM_TEST_SKIPS"
}
st_rust() {
  # The cargo stages share one build folder: one after another, in the heavy
  # lane, with its threads (CARGO_BUILD_JOBS, set by load_spawn --threads).
  echo "== format (cargo fmt --check)"
  cargo fmt --all -- --check
  if [ "$MODE" != quick ]; then
    echo "== lint (clippy -D warnings)"
    cargo clippy --workspace --all-targets --locked -- -D warnings
    echo "== lint: the client's test tools without the window (tapkvm-test-client, the stand-in box; D144)"
    cargo clippy -p tapkvm-client --no-default-features --features test-tools --all-targets --locked -- -D warnings
  fi
  if [ "$COVERAGE" = 1 ]; then
    echo "== unit tests with coverage (cargo llvm-cov)"
    if ! cargo llvm-cov --version >/dev/null 2>&1; then
      echo "cargo-llvm-cov is not installed (--coverage given): scripts/bootstrap.sh --with-coverage"; return 1
    fi
    mkdir -p "$TAPKVM_LOGS/coverage"
    # Vendored third-party crates and the test suites themselves are not what we
    # measure; neither are the thin hardware and display layers (*_sys.rs, listed
    # in docs/TESTING.md, D142), which only a device or a screen can run.
    local COV_IGNORE='(^|/)(third_party|fuzz|xtask)/|/src/tests/|/crates/[^/]+/tests/|_sys\.rs$'
    # One instrumented run; its test threads come from scripts/lib/load.sh.
    RUST_TEST_THREADS=$CARGO_BUILD_JOBS cargo llvm-cov --workspace --locked --ignore-filename-regex "$COV_IGNORE" --html --output-dir "$TAPKVM_LOGS/coverage" -- ${TEST_ARGS[@]+"${TEST_ARGS[@]}"}
    cargo llvm-cov report --ignore-filename-regex "$COV_IGNORE" --summary-only | tee "$TAPKVM_LOGS/coverage/summary.txt"
    echo "coverage: open $TAPKVM_LOGS/coverage/html/index.html; table in $TAPKVM_LOGS/coverage/summary.txt"
    # D142: at least 93 % of lines.
    cargo llvm-cov report --ignore-filename-regex "$COV_IGNORE" --summary-only --fail-under-lines 93 >/dev/null \
      || { echo "coverage below 93 % of lines (see the TOTAL row above)" >&2; return 1; }
    no_skips
  else
    echo "== unit tests (scripts/lib/run-tests.sh: test binaries side by side)"
    TAPKVM_CPU_LIMIT=$CARGO_BUILD_JOBS TAPKVM_LOAD_NESTED=1 scripts/lib/run-tests.sh --jobs "$LOAD_JOBS" --max-load 1 -- ${TEST_ARGS[@]+"${TEST_ARGS[@]}"}
    no_skips
  fi
  # D142: development switches only with the dev-tools feature.
  echo "== production build has no development switches (serve --help)"
  local dev_switches
  dev_switches=$(cargo run -q --locked -p tapkvm-server -- serve --help | grep -oE -- '--(simulate-[a-z-]+|dev-http-port)' || true)
  if [ -n "$dev_switches" ]; then echo "development switches in a production build: $dev_switches" >&2; return 1; fi
  echo "none listed"
  if [ "$MODE" != quick ]; then
    # The Windows client shares most code with Linux (scripts/lib/check-windows.sh, D156).
    echo "== Windows build compiles"
    scripts/lib/check-windows.sh
    # The Android app (D157, D166): the engine compiled for Android, the Kotlin app's
    # JVM tests, and its screen tests when an emulator or phone is on adb.
    echo "== Android engine and app: no warnings, JVM tests (scripts/build-android.sh --lint)"
    local rc=0
    scripts/build-android.sh --lint || rc=$?
    [ "$rc" = 0 ] || [ "$rc" = 3 ] || return 1
    echo "== Android screen tests on an emulator or phone (scripts/build-android.sh --ui-tests)"
    rc=0
    scripts/build-android.sh --ui-tests || rc=$?
    [ "$rc" = 0 ] || [ "$rc" = 3 ] || return 1
    echo "== third-party notices are up to date"
    cargo xtask notices --check
    echo "ok"
  fi
}
st_firmware() {
  # The keyboard-bridge firmware is not in the workspace (D202).
  if [ "$MODE" = quick ]; then scripts/build-firmware.sh --check --quick; else scripts/build-firmware.sh --check; fi
}
st_deny() {
  if cargo deny --version >/dev/null 2>&1; then
    # Warnings (duplicate crate versions) are informational; run `cargo deny check` to see them.
    cargo deny --locked --log-level error check --hide-inclusion-graph
    # The keyboard-bridge firmware and its starter have their own lock files.
    cargo deny --locked --manifest-path firmware/tapkvm-hid-bridge/Cargo.toml --config deny.toml --log-level error check --hide-inclusion-graph
    cargo deny --locked --manifest-path firmware/tapkvm-hid-starter/Cargo.toml --config deny.toml --log-level error check --hide-inclusion-graph
    scripts/build-portal.sh --audit  # the npm packages of the admin page
  elif [ "$DENY" = require ]; then
    echo "cargo-deny is not installed (--deny given): scripts/bootstrap.sh --with-deny"; return 1
  else
    echo "SKIP: cargo-deny not installed (install it with scripts/bootstrap.sh --with-deny)"
    echo "      (or: cargo install --locked cargo-deny@0.22.3); force with --deny, silence with --no-deny"
  fi
}
st_parse() {
  # nullglob: a pattern that matches nothing is skipped, not passed on literally.
  shopt -s nullglob
  local n=0 f
  for f in scripts/*.sh scripts/*/*.sh docker/*.sh deploy/*.sh tests/e2e/*.sh .githooks/* packaging/deb/*/preinst packaging/deb/*/postinst packaging/deb/*/prerm packaging/deb/*/postrm packaging/*.sh packaging/deb/*.sh packaging/deb/*/*.sh packaging/rpm/*.sh packaging/windows/*.sh; do
    bash -n "$f"; n=$((n + 1))
  done
  shopt -u nullglob
  sh -n packaging/client/tapkvm-client-kiosk; bash -n packaging/client/test-kiosk.sh; bash -n packaging/client/test-kiosk-unit.sh; bash -n packaging/client/test-update-unit.sh; n=$((n + 4))
  echo "$n scripts"
  echo "ok"
}
st_kiosk() { packaging/client/test-kiosk.sh; packaging/client/test-kiosk-unit.sh; echo "ok"; }
st_install_services() { scripts/lib/test-install-services.sh; scripts/lib/test-tunnel-scripts.sh; echo "ok"; }
st_reset_record() { scripts/lib/test-reset-record.sh; echo "ok"; }
st_install_env() { scripts/lib/test-install-env.sh; echo "ok"; }
st_update_apply() { scripts/lib/test-update-apply.sh; scripts/lib/test-package-program.sh; echo "ok"; }
st_watchdog() { scripts/lib/test-watchdog.sh; }
st_shells() { scripts/lib/test-shells.sh; }
st_ci() { scripts/lib/test-ci.sh; echo "ok"; }
st_brew() { scripts/lib/test-brew.sh; }
st_release() { scripts/lib/test-version.sh && scripts/lib/test-release.sh; }
st_release_tools() { scripts/lib/test-release-tools.sh; }
st_captive() { scripts/lib/test-captive.sh; }
st_arduino() { firmware/arduino/test/run.sh; }
st_dist_rules() { scripts/lib/test-dist.sh; }
st_qemu() { scripts/lib/test-qemu.sh; }
st_docs_check() { scripts/lib/test-docs.sh; echo "ok"; }
st_ste_check() { scripts/lib/test-ste.sh; }
st_tests_check() { scripts/lib/test-check-tests.sh; }
st_load() { scripts/lib/test-load.sh; }
st_portal() { scripts/build-portal.sh --check; }
st_portal_browser() { scripts/test-portal.sh; }
st_uninstall() { scripts/lib/test-uninstall.sh; echo "ok"; }
st_compat() { scripts/test-compat.sh; }
st_soak() { scripts/test-soak.sh; }
st_macos() { scripts/lib/check-macos.sh; }
st_e2e() {
  # Its own compose project, so another check running at the same time (or a
  # left-over one) never shares its containers or volumes. Start from empty volumes.
  local p="tapkvm-test-$$"
  docker compose -p "$p" -f docker/compose.test.yml down -v >/dev/null 2>&1 || true
  # A trap: the containers must also go when the stage is stopped (time limit, Ctrl-C).
  # shellcheck disable=SC2064  # $p is known now
  trap "docker compose -p '$p' -f docker/compose.test.yml down -v -t 5 >/dev/null 2>&1 || true" EXIT
  docker compose -p "$p" -f docker/compose.test.yml up --build --abort-on-container-exit --exit-code-from tester
}
st_moved() { tests/e2e/moved-box.sh; }
# This commit's packages, built by the stage (D146), not a release folder of the same version.
st_client_floor() { scripts/test-client-floor.sh --pkgs build; }
st_arm_pkgs() { scripts/test-arm-packages.sh --pkgs build; }
st_tunnel_unit() { scripts/test-tunnel-unit.sh; }
st_client_update() { scripts/test-client-update-unit.sh; }
st_package_record() { scripts/test-package-record.sh; }
st_distros() { TAPKVM_CPU_LIMIT=$LOAD_SLOT_THREADS TAPKVM_LOAD_NESTED=1 scripts/test-distros.sh --pkgs build --jobs "$LOAD_JOBS" --max-load 1; }

# Which stages this mode runs, in the order the summary lists them, and their titles.
STAGES=(attribution); TITLES=("no tool or assistant attribution in files or history (scripts/lib/check-attribution.sh)")
add() { STAGES+=("$1"); TITLES+=("$2"); }
# Secrets committed by mistake: the same scan as CI's (codeql.yml), with the copy
# scripts/fetch-gitleaks.sh keeps (same version and checksum) or gitleaks on the PATH.
GITLEAKS="$TAPKVM_TOOLS/gitleaks-$(sed -n 's/^GITLEAKS_VERSION="\(.*\)"/\1/p' scripts/fetch-gitleaks.sh)"
[ -x "$GITLEAKS" ] || GITLEAKS=$(command -v gitleaks || true)
if [ -n "$GITLEAKS" ]; then add gitleaks "no secrets in the history (gitleaks)"
else echo "note: no gitleaks, so the secret scan runs only on GitHub; scripts/fetch-gitleaks.sh installs it" >&2; fi
# --codeql: code scanning as CI runs it (scripts/fetch-codeql.sh, about 8 minutes);
# the pre-push hook adds it when the CLI is installed.
[ "$CODEQL" = 1 ] && add codeql "code scanning: CodeQL for Rust, JavaScript, workflows (.codeql-accepted)"
add shellcheck "shell scripts (shellcheck -x on every script under scripts/, .shellcheckrc)"
add leftovers "no debugging leftovers (dbg!, todo!, unimplemented!) in Rust sources"
add versions "one version everywhere in each part (scripts/lib/check-versions.sh)"
add docs "docs: links, named files and scripts exist, no old dist/ paths (scripts/lib/check-docs.sh)"
add ste "the text people read follows ASD-STE100 writing rules (scripts/lib/check-ste.sh, D165)"
add tests "no test is gone or newly ignored and no limit is lower since the last release (scripts/lib/check-tests.sh)"
add dist "dist/ holds only dist/prod, dist/dev and dist/release, every binaries folder its binaries (scripts/lib/dist.sh)"
add rust "Rust: format, lint, unit tests$([ "$COVERAGE" = 1 ] && echo ' with coverage'), no development switches$([ "$MODE" != quick ] && echo ', Windows and Android builds, third-party notices')"
# Its code is not in the coverage numbers, so not in that run.
[ "$COVERAGE" = 1 ] || add firmware "keyboard-bridge firmware: format, tests$([ "$MODE" != quick ] && echo ', clippy and UF2 files for each board') (scripts/build-firmware.sh --check, D202)"
if [ "$DENY" = require ] || { [ "$DENY" = auto ] && [ "$MODE" != quick ]; }; then
  add deny "supply chain (cargo deny check: licenses, advisories, bans, sources)"
fi
if [ "$MODE" != quick ]; then
  add parse "shell scripts parse"
  add kiosk "full-screen launcher (packaging/client/test-kiosk.sh)"
  add install_services "installer: Wi-Fi stays off when chosen, smartd without a disk (scripts/lib/test-install-services.sh), the tunnel's token and unit (test-tunnel-scripts.sh)"
  add reset_record "reset keeps the audit trail (scripts/lib/test-reset-record.sh)"
  add install_env "installer choices kept between runs (scripts/lib/test-install-env.sh)"
  add update_apply "update apply and roll-back with a mocked systemctl (scripts/lib/test-update-apply.sh), the program at a package upgrade (scripts/lib/test-package-program.sh, D224)"
  add watchdog "hardware watchdog setup with a mocked systemctl (scripts/lib/test-watchdog.sh)"
  add shells "Oh My Zsh and plugins follow upstream, local repositories (scripts/lib/test-shells.sh)"
  add ci "GitHub workflows: the test job tests, the release waits for every job, limits and pins (scripts/lib/test-ci.sh)"
  add brew "Homebrew's newest release is picked, local repository (scripts/lib/test-brew.sh)"
  add release "versions of the two parts and the release script (scripts/lib/test-version.sh, test-release.sh)"
  add release_tools "the steps of each kind of release with stand-ins, and no secret in their output (scripts/lib/test-release-tools.sh)"
  add captive "setup hotspot: each question of a phone gets an answer at once (scripts/lib/test-captive.sh)"
  add arduino "Arduino sketch: its rules, with a pretend board (firmware/arduino/test/run.sh)"
  add dist_rules "dist/ layout rules, what each build-all.sh name builds (scripts/lib/test-dist.sh)"
  add qemu "ARM containers need qemu, checked first (scripts/lib/test-qemu.sh)"
  add docs_check "the docs check itself (scripts/lib/test-docs.sh)"
  add ste_check "the STE check itself (scripts/lib/test-ste.sh)"
  add tests_check "the check of the tests itself (scripts/lib/test-check-tests.sh)"
  add load "the load helper with fake hardware (scripts/lib/test-load.sh)"
  add portal "admin page: types, lint, tests, and the committed build is up to date (scripts/build-portal.sh, D225)"
  # Needs GStreamer's "bad" and "ugly" plugins; once is enough, so not in the coverage run.
  [ "$COVERAGE" = 1 ] || add compat "each part works with the last release of the other (scripts/test-compat.sh, D190)"
  [ "$COVERAGE" = 1 ] || add portal_browser "the admin page in Chrome, from a test server (scripts/test-portal.sh, D225)"
  [ "$COVERAGE" = 1 ] || add soak "one minute of normal use: memory, files and programs do not grow (scripts/test-soak.sh, D216)"
fi
# Seconds with the cross-build image at hand; without it only --e2e, which makes the image.
if [ "$MODE" = e2e ] || { [ "$MODE" != quick ] && docker image inspect "$(sed -n 's/^IMAGE=//p' scripts/build-all.sh)" >/dev/null 2>&1; }; then
  add macos "macOS compiles: server, client, release tool (scripts/lib/check-macos.sh)"
fi
if [ "$MODE" = e2e ]; then
  add uninstall "uninstaller in a clean container (scripts/lib/test-uninstall.sh)"
  add e2e "Docker end-to-end suite"
  add moved "a box with a new address and hostname, seen by an app (tests/e2e/moved-box.sh)"
fi
if [ "$DISTROS" = 1 ]; then
  add distros "supported distributions in containers (scripts/test-distros.sh)"
  add client_floor "the Linux client on older systems, ARM under qemu (scripts/test-client-floor.sh, D153)"
  add arm_pkgs "the ARM server and client packages and the Raspberry Pi OS profile, under qemu (scripts/test-arm-packages.sh, D156)"
  add tunnel_unit "what cloudflared can reach under its locked-down unit, in a systemd container (scripts/test-tunnel-unit.sh, D159)"
  add client_update "the update service of the client packages, in systemd containers (scripts/test-client-update-unit.sh, D198)"
  add package_record "the record of apt and dnf after an update package, in containers (scripts/test-package-record.sh, D224)"
fi

# One heavy lane (cargo, Docker: rust, deny, e2e, uninstall, distros, one after
# another, as they compete for the same build folder, memory and disk) and light
# lanes beside it for the one-thread checks. The lanes' threads add up to the
# budget, about 90% of this machine; --jobs 1 runs everything in one lane.
heavy() { case "$1" in rust|firmware|compat|portal_browser|soak|e2e|moved|distros|client_floor|arm_pkgs|client_update|package_record|uninstall|deny|macos|codeql) return 0 ;; *) return 1 ;; esac; }
# The time limit of a stage in seconds. A stage that hangs stops there, with a message that
# names it. The limits are far above what a stage needs with an empty cache on a busy
# computer. TAPKVM_LIMIT_FACTOR makes them longer.
stage_limit() {
  case "$1" in
    distros) echo 28800 ;;
    rust|arm_pkgs|client_update) echo 14400 ;;
    e2e|client_floor|codeql) echo 10800 ;;
    firmware|compat|portal_browser|soak|macos|moved|tunnel_unit|package_record) echo 7200 ;;
    deny|uninstall) echo 3600 ;;
    *) echo 1800 ;;
  esac
}
HEAVY=(); LIGHT=()
for s_ in "${STAGES[@]}"; do if heavy "$s_"; then HEAVY+=("$s_"); else LIGHT+=("$s_"); fi; done
load_init
BUDGET=$(awk -v t="$LOAD_THREADS" -v m="$LOAD_MAX" 'BEGIN { b = int(t * m); print (b < 1 ? 1 : b) }')
if [ "$LOAD_JOBS" = 1 ] || [ "$BUDGET" -lt 2 ]; then
  LANES=0                                  # light stages wait their turn in the one lane
  HEAVY_THREADS=$BUDGET; [ "$LOAD_JOBS" = 1 ] && HEAVY_THREADS=$LOAD_THREADS
else
  if [ "$LOAD_JOBS" = auto ]; then LANES=$((BUDGET / 3)); else LANES=$((LOAD_JOBS - 1)); fi
  [ ${#HEAVY[@]} -gt 0 ] || LANES=$BUDGET
  [ "$LANES" -ge 1 ] || LANES=1
  [ "$LANES" -le ${#LIGHT[@]} ] || LANES=${#LIGHT[@]}
  [ "$LANES" -lt "$BUDGET" ] || [ ${#HEAVY[@]} -eq 0 ] || LANES=$((BUDGET - 1))
  HEAVY_THREADS=$((BUDGET - LANES))
fi
if [ "$LANES" = 0 ]; then LOAD_SLOTS=1; unset LOAD_LIGHT_SLOTS
else LOAD_LIGHT_SLOTS=$LANES; LOAD_SLOTS=$((LANES + 1)); fi
LOAD_SLOT_THREADS=1
load_log "plan for ${#STAGES[@]} stages: budget $BUDGET threads; heavy lane $HEAVY_THREADS threads (${HEAVY[*]-none}); $LANES light lanes of 1 thread"
if [ -n "$PLAN_ONLY" ]; then
  echo "budget $BUDGET"
  if [ ${#HEAVY[@]} -gt 0 ] || [ "$LANES" = 0 ]; then echo "lane heavy $HEAVY_THREADS"; fi
  for ((l = 0; l < LANES; l++)); do echo "lane light 1"; done
  for s_ in "${STAGES[@]}"; do if heavy "$s_"; then l="heavy $HEAVY_THREADS"; else l="light 1"; fi; echo "stage $s_ $l $(($(stage_limit "$s_") * LOAD_LIMIT_FACTOR))"; done
  exit 0
fi
SLOGS=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-check.XXXXXX")
# Ctrl-C, a closed terminal, a cancelled CI job: the stages have their own process groups
# (their time limit needs that), so they are stopped here, with all their processes.
interrupted() { # interrupted EXIT-STATUS
  set +e; trap '' INT TERM HUP PIPE
  local s_ on=()
  for s_ in ${LOAD_NAMES[@]+"${LOAD_NAMES[@]}"}; do [ -n "$(load_status "$s_")" ] || on+=("$s_"); done
  printf '\ncheck (%s) interrupted, stopping: %s\n' "$MODE" "${on[*]-}"
  load_stop_all
  rm -rf "$SLOGS"; rm -f "$TAPKVM_TEST_SKIPS"
  exit "$1"
}
trap 'interrupted 130' INT; trap 'interrupted 143' TERM; trap 'interrupted 129' HUP
step "${#STAGES[@]} stages: one heavy lane of $HEAVY_THREADS threads, $LANES light lanes beside it"
idx() { local i; for i in "${!STAGES[@]}"; do if [ "${STAGES[$i]}" = "$1" ]; then echo "$i"; fi; done; }
spawn_heavy() { load_spawn "heavy-check-$1" "$1" "$SLOGS/$(idx "$1").log" --threads "$HEAVY_THREADS" --limit "$(stage_limit "$1")" -- "st_$1"; }
# The first heavy stage, then the light ones beside it, then the other heavy ones in turn.
[ ${#HEAVY[@]} -eq 0 ] || spawn_heavy "${HEAVY[0]}"
for s_ in ${LIGHT[@]+"${LIGHT[@]}"}; do
  load_spawn "light-check-$s_" "$s_" "$SLOGS/$(idx "$s_").log" --threads 1 --limit "$(stage_limit "$s_")" -- "st_$s_"
done
for s_ in ${HEAVY[@]+"${HEAVY[@]:1}"}; do spawn_heavy "$s_"; done
load_wait_all || true

# Every stage's output and result, in the fixed order above.
failed=()
for i in "${!STAGES[@]}"; do
  step "${TITLES[$i]}"
  cat "$SLOGS/$i.log"
  [ "$(load_status "${STAGES[$i]}")" = 0 ] || failed+=("${STAGES[$i]}")
done
step "summary"
for i in "${!STAGES[@]}"; do
  st=$(load_status "${STAGES[$i]}")
  printf '  %-6s %5ss  %s\n' "$([ "$st" = 0 ] && echo ok || echo FAILED)" "$(load_elapsed "${STAGES[$i]}")" "${TITLES[$i]}"
  over=$(load_limited "${STAGES[$i]}")
  [ -z "$over" ] || printf '                 stopped at its time limit: %s, %s seconds\n' "${STAGES[$i]}" "$over"
done
rm -rf "$SLOGS"
if [ ${#failed[@]} -gt 0 ]; then
  printf '\n\033[1;31mcheck (%s) FAILED in %ss: %s\033[0m, log: %s\n' "$MODE" "$(( $(date +%s) - T0 ))" "${failed[*]}" "$LOG"
  exit 1
fi
printf '\n\033[1;32mcheck (%s) passed in %ss\033[0m, log: %s\n' "$MODE" "$(( $(date +%s) - T0 ))" "$LOG"
