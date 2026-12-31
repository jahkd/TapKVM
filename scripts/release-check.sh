#!/usr/bin/env bash
# shellcheck disable=SC2329  # the do_* functions run by their name
# The checks that GitHub does on the tag of a release, on this PC and before the tag. A tag that
# fails costs a full build at GitHub. It checks the commit that is checked out, and takes hours.
#
#   scripts/release-check.sh server|client|full [options]
#     server     the server only
#     client     the clients: Windows, macOS, Linux and Android
#     full       both. A joint release builds nothing, so it has no checks of its own
#
#   --prev DIR     the packages of the previous release, for the upgrade tests: for each part of
#                  this release one amd64 .deb and one x86_64 .rpm. Their signature is not checked.
#                  Without --prev, the script downloads them from GitHub and checks their signature
#   --only A,B     only these steps, for example after a correction. This is not the complete
#                  check. A step that tests dist/prod needs the build of this commit there: if it
#                  is of another commit, the script stops and names the steps to add
#   --list         print the steps, the jobs of .github/workflows/ci.yml that each one stands
#                  for, and the jobs that a PC cannot do. It checks nothing
#
# Each step has a log file. At the end there is one line for each step, and the exit status is 0
# only if all of them passed. A new job in ci.yml needs a line in STEPS or CANNOT below
# (scripts/lib/test-release-tools.sh compares them). It pushes and publishes nothing.
#
# Needs Docker, qemu, cargo-deny, cargo-llvm-cov, cargo-fuzz (scripts/bootstrap.sh, scripts/doctor.sh)
# and the release signing key (docs/RELEASING.md, "Secrets and logins"): one step makes the signed
# folder of the release, checks it and removes it.
set -euo pipefail
# shellcheck source=scripts/lib/release-lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/release-lib.sh"
CI_YML=.github/workflows/ci.yml

# step | parts | jobs of ci.yml that it stands for ("-": more than CI does)
STEPS='coverage | server client | test coverage
attribution | server client | attribution
compat | server client | test
deny | server client | supply-chain
firmware-check | server client | test
windows-check | server client | test
build | server client | cross
packages | server client | cross
snapshot | server client | cross
e2e | server client | e2e
split-updates | server | -
moved-box | server client | -
tunnel-unit | server | -
restore | server | -
client-update | client | -
package-record | server | -
distros | server client | distro-list distro-tests-build distros
client-floor | client | client-floor
android-lint | client | android
android-apk | client | android
arm-packages | server client | arm-packages
fuzz | server client | fuzz'
# name | parts | jobs | why
CANNOT='desktop | client | desktop | the tests of the client on Windows need Windows, and Linux on ARM needs that processor
windows-setup | client | windows-setup | the setup program needs Windows, and its test installs it there
macos | client | macos-arm64 macos-arm64-fallback macos | the app for macOS needs a Mac
release-server | server | release-server | it makes the draft at GitHub
release-client | client | release-client | it makes the draft at GitHub'

do_coverage() { scripts/check.sh --coverage --no-deny; }
do_attribution() { scripts/lib/check-attribution.sh; }
do_compat() { scripts/test-compat.sh; }
do_deny() {
  cargo deny --locked --log-level error check --hide-inclusion-graph
  cargo deny --locked --manifest-path firmware/tapkvm-hid-bridge/Cargo.toml --config deny.toml --log-level error check --hide-inclusion-graph
  cargo deny --locked --manifest-path firmware/tapkvm-hid-starter/Cargo.toml --config deny.toml --log-level error check --hide-inclusion-graph
  cargo xtask sbom -o "$LOGS/sbom.cdx.json"; cargo xtask sbom --check "$LOGS/sbom.cdx.json"
}
do_firmware-check() { scripts/build-firmware.sh --check; }
do_windows-check() { scripts/lib/check-windows.sh --ubuntu; }
do_build() {
  rm -rf dist/prod   # nothing of an older commit is tested
  scripts/build-all.sh
  scripts/build-firmware.sh
  scripts/lib/check-macos.sh
  keep_record build
}
do_packages() { scripts/package.sh all; keep_record packages; scripts/package.sh verify-deb amd64; scripts/package.sh verify-rpm amd64; }
do_snapshot() {
  local d
  for p in $PARTS; do
    # Its name has the commit: `build` refuses a folder that exists, so this one is ours.
    d="dist/release/$p-$(scripts/lib/version.sh "$p")-snapshot.$(git rev-parse --short=12 HEAD)"
    scripts/release.sh build "$p" --snapshot --skip-build
    rm -rf "${d:?}"
  done
}
# A compose project of its own: another run has other containers and volumes.
compose() { docker compose -p "tapkvm-release-$$" -f docker/compose.test.yml "$@"; }
do_e2e() {
  trap 'compose down -v >/dev/null 2>&1 || true' EXIT
  compose up --build --abort-on-container-exit --exit-code-from tester
}
do_split-updates() { tests/e2e/split-updates.sh "$(previous_deb)"; }
do_moved-box() { tests/e2e/moved-box.sh; }
do_tunnel-unit() { scripts/test-tunnel-unit.sh; }
do_restore() { scripts/test-restore.sh "$(previous_deb)"; }
do_client-update() { scripts/test-client-update-unit.sh; }
do_package-record() { scripts/test-package-record.sh; }
do_distros() { scripts/test-distros.sh --pkgs dist/prod/packages --prev "$PREV"; }
do_client-floor() { scripts/test-client-floor.sh --pkgs dist/prod/packages; }
do_android-lint() { scripts/build-android.sh --lint; }
do_android-apk() { scripts/build-android.sh; }
do_arm-packages() { scripts/test-arm-packages.sh --pkgs dist/prod/packages; }
do_fuzz() {
  # The compiler and the time of each target are those of CI.
  local t crash seconds
  seconds=$(sed -n 's/.*-max_total_time=\([0-9]*\).*/\1/p' "$CI_YML" | head -1)
  cd fuzz
  for t in $(cargo "+$FUZZ_TOOLCHAIN" fuzz list); do cargo "+$FUZZ_TOOLCHAIN" fuzz run "$t" -- "-max_total_time=$seconds"; done
  crash=$(find artifacts -type f \( -name 'crash-*' -o -name 'leak-*' -o -name 'timeout-*' -o -name 'oom-*' \) 2>/dev/null || true)
  [ -z "$crash" ] || { echo "a fuzz target found: $crash"; return 1; }
}

# --- the commit of the files in dist/prod -----------------------------------------------------
# The steps "build" and "packages" each keep a record in the git folder of this checkout: the
# commit and one checksum of all files that the step made. The Android step has its own build.
record() { git rev-parse --git-path "tapkvm-release-check-$1"; }
sum_of() { # build|packages
  local d=(dist/prod/packages); [ "$1" = packages ] || d=(dist/prod/bin dist/prod/firmware)
  find "${d[@]}" -type f ! -path 'dist/prod/bin/android/*' | LC_ALL=C sort | while IFS= read -r f; do sha256 "$f"; done | sha256 | cut -d' ' -f1
}
keep_record() {
  local sum; sum=$(sum_of "$1")
  if [ "$(git rev-parse HEAD)" = "$COMMIT" ] && [ -z "$(git status --porcelain)" ]; then echo "$COMMIT $sum" > "$(record "$1")"
  else echo "the project folder changed during the run: no record of the commit"; fi
}
is_of_commit() { local sum; sum=$(sum_of "$1" 2>/dev/null) && [ "$(cat "$(record "$1")" 2>/dev/null)" = "$COMMIT $sum" ]; }
# With --only: a step must not test the files of another commit.
need_built() {
  local add=""
  if wants distros || wants client-floor || wants arm-packages; then
    wants packages || { ! wants build && is_of_commit packages; } || add=packages
  fi
  if [ -n "$add" ] || wants packages || wants snapshot || wants client-update || wants package-record || wants restore; then
    wants build || is_of_commit build || add="build${add:+,$add}"
  fi
  [ -z "$add" ] || die "--only $ONLY tests files in dist/prod, and they are not of commit ${COMMIT:0:12}. Use: --only $add,$ONLY"
}

# --- the previous release -------------------------------------------------------------------
previous_deb() {
  local f
  for f in "$PREV"/tapkvm-server_*_amd64.deb; do [ -f "$f" ] && { echo "$f"; return; }; done
  die "$PREV has no tapkvm-server_<version>_amd64.deb of the previous release"
}
# The folder of --prev has what the upgrade tests need. scripts/test-distros.sh leaves out an
# upgrade without packages, and says so only in its log.
check_prev() {
  local p v f x name found
  for p in $PARTS; do
    v=$(scripts/lib/version.sh "$p")
    for name in "tapkvm-${p}_<version>_amd64.deb" "tapkvm-$p-<version>-<release>.x86_64.rpm"; do
      found=""
      for f in "$PREV/tapkvm-$p"[_-][0-9]*"${name##*[>]}"; do
        [ -f "$f" ] || continue
        [ -z "$found" ] || die "$PREV has more than one $name"
        found=${f##*/}
      done
      [ -n "$found" ] || die "$PREV has no $name of the previous $p release"
      x=${found#"tapkvm-$p"[_-]}; case "$x" in *.deb) x=${x%_amd64.deb} ;; *) x=${x%-*} ;; esac
      [ -n "$(scripts/lib/prev-release.sh "$p" "$v" <<<"$x")" ] || die "$PREV/$found is not of a release older than $v"
    done
  done
}
# For each part, the x86-64 packages of its newest public release before this version, as the
# job "distros" takes them. The signed list proves each file.
get_previous() {
  local p v tag d f all
  need_gh; R=$(repo); all=$(public_releases)
  PREV="$RELEASE_CACHE/previous/$(date +%Y%m%d-%H%M%S)-$$"; mkdir -p "$PREV"
  for p in server client; do
    v=$(scripts/lib/version.sh "$p")
    tag=$(scripts/lib/prev-release.sh "$p" "$v" <<<"$all")
    if [ -z "$tag" ]; then
      for_parts "$p" && die "GitHub has no $p release before $v: give a folder with --prev"
      echo "GitHub has no $p release before $v: its upgrade is not tested"; continue
    fi
    d="$PREV.$p"
    gh release download "$tag" -R "$R" -D "$d" -p "tapkvm-${p}_*_amd64.deb" -p "tapkvm-$p-*.x86_64.rpm" -p SHA256SUMS -p SHA256SUMS.sig || die "cannot download $tag"
    cargo xtask verify-sig "$d/SHA256SUMS" >/dev/null || die "$tag: the signature of SHA256SUMS is not valid"
    (cd "$d" && sha256 --quiet --ignore-missing -c SHA256SUMS) >&2 || die "$tag: checksums do not match"
    for f in "$d"/*.deb "$d"/*.rpm; do
      [ -f "$f" ] || die "$tag has no x86-64 packages"
      awk '{ print $2 }' "$d/SHA256SUMS" | grep -qxF -e "${f##*/}" -e "*${f##*/}" || die "$tag: ${f##*/} is in no signed list"
      mv "$f" "$PREV/"
    done
    echo "previous $p release: $tag"
  done
}

# --- the run ---------------------------------------------------------------------------------
KIND="" PREV="" ONLY=""
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) sed -n '3,/^set -euo/p' "$ROOT/scripts/release-check.sh" | sed '$d'; exit 0 ;;
    --list) printf '%s\n' "$STEPS" | sed 's/^/step | /'; printf '%s\n' "$CANNOT" | sed 's/^/cannot | /'; exit 0 ;;
    --prev) [ -d "${2:-}" ] || die "--prev needs a folder"; PREV=$(cd "$2" && pwd); shift ;;
    --only) ONLY=${2:?--only needs a list of steps}; shift ;;
    -*) die "unknown option $1 (see --help)" ;;
    *) [ -z "$KIND" ] || die "name one kind of release (see --help)"; KIND=$1 ;;
  esac
  shift
done
PARTS=$(parts_of "$KIND" "a joint release builds nothing: its files are those of the two parts. Check these with: scripts/release-check.sh full")
cells() { printf '%s\n' "$1" | sed 's/ *| */|/g'; }
for_parts() { local x; for x in $PARTS; do case " $1 " in *" $x "*) return 0 ;; esac; done; return 1; }
WANTED=" "
while IFS='|' read -r name parts _; do for_parts "$parts" && WANTED="$WANTED$name "; done < <(cells "$STEPS")
if [ -n "$ONLY" ]; then
  for name in ${ONLY//,/ }; do case "$WANTED" in *" $name "*) ;; *) die "'$name' is not a step for this release (see --list)" ;; esac; done
  WANTED=" ${ONLY//,/ } "
fi
[ -z "$PREV" ] || check_prev
wants() { case "$WANTED" in *" $1 "*) return 0 ;; *) return 1 ;; esac; }

need_clean_tree
need_command git jq docker
! wants snapshot || need_key
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
FUZZ_TOOLCHAIN=$(sed -n 's/^ *FUZZ_TOOLCHAIN: *//p' "$CI_YML" | head -1)
# A program that is missing shows now, not after hours.
if wants coverage; then cargo llvm-cov --version >/dev/null 2>&1 || die "cargo-llvm-cov is missing: scripts/bootstrap.sh --with-coverage"; fi
if wants deny; then cargo deny --version >/dev/null 2>&1 || die "cargo-deny is missing: scripts/bootstrap.sh --with-deny"; fi
if wants fuzz; then cargo fuzz --version >/dev/null 2>&1 || die "cargo-fuzz is missing: cargo install --locked cargo-fuzz@$(sed -n 's/.*cargo-fuzz@\([0-9.]*\).*/\1/p' "$CI_YML" | head -1)"; fi
! wants fuzz || { rustup toolchain list | grep -q "^$FUZZ_TOOLCHAIN"; } || die "the compiler of the fuzz step is missing: rustup toolchain install $FUZZ_TOOLCHAIN --profile minimal"
COMMIT=$(git rev-parse HEAD)
[ -z "$ONLY" ] || need_built
LOGS="$TAPKVM_LOGS/release-$KIND-$(date +%Y%m%d-%H%M%S)-$$"; mkdir -p "$LOGS/.status"
say "$KIND release: checks of commit ${COMMIT:0:12}"
echo "logs: $LOGS"
if [ -z "$PREV" ] && { wants distros || wants split-updates || wants restore; }; then get_previous; fi

# step NAME: run it into its log file and write its line. The result is in a file, because a
# step in the background has no other way to give it. It never stops the script.
# `set -e` does not work in a function whose status is asked for, thus the `&` and `wait`.
step() {
  local s=$SECONDS rc=0 word=ok
  wants "$1" || return 0
  (set -euo pipefail; "do_$1") > "$LOGS/$1.log" 2>&1 < /dev/null &
  wait $! || rc=$?
  [ "$rc" = 0 ] || word=FAIL
  printf '%-4s %6ss  %s\n' "$word" "$((SECONDS - s))" "$1" > "$LOGS/.status/$1"
  echo "$(now) $(cat "$LOGS/.status/$1")$([ "$rc" = 0 ] || echo "  $LOGS/$1.log")"
}
failed() { grep -q '^FAIL' "$LOGS/.status/$1" 2>/dev/null; }
lane() { local x; for x in "$@"; do step "$x"; done; }
summary() {
  local name parts jobs reason bad=$1 did="" left=""
  while IFS='|' read -r name parts _; do
    if wants "$name"; then did="$did $name"; elif for_parts "$parts"; then left="$left $name"; fi
  done < <(cells "$STEPS")
  {
    echo "$KIND release, commit $COMMIT"
    while IFS='|' read -r name _; do
      wants "$name" || continue
      if [ -f "$LOGS/.status/$name" ]; then cat "$LOGS/.status/$name"; else printf 'not   done    %s\n' "$name"; fi
    done < <(cells "$STEPS")
    [ -z "$left" ] || echo "Not done:$left"
    echo "Only GitHub does these:"
    while IFS="|" read -r name parts jobs reason; do ! for_parts "$parts" || echo "  $jobs: $reason"; done < <(cells "$CANNOT")
  } > "$LOGS/summary.txt"
  say summary; cat "$LOGS/summary.txt"
  ! grep -q '^FAIL\|^not ' "$LOGS/summary.txt" || bad=1
  if [ "$(git rev-parse HEAD)" != "$COMMIT" ] || [ -n "$(git status --porcelain)" ]; then echo "the project folder changed during the run: do the checks again"; bad=1; fi
  echo "logs: $LOGS"
  [ "$bad" = 0 ] || die "the checks did not pass"
  if [ -n "$left" ]; then
    echo "only these steps passed:$did"
    echo "This is not the complete check of the $KIND release. Next: scripts/release-check.sh $KIND"
    exit 0
  fi
  echo "all checks of the $KIND release passed. Next: scripts/release-github.sh push-main"
  exit 0
}
# Each lane has a process group of its own, so that Ctrl-C ends all that it started.
set -m
stop() { local j; trap - INT TERM; for j in $(jobs -p); do kill -TERM -- "-$j" 2>/dev/null || true; done; echo "stopped" >&2; exit 130; }
trap stop INT TERM

# First and alone: it finds most faults, and some of its tests measure time.
lane coverage attribution & wait $!
! failed coverage || summary 1
lane deny & deny=$!
lane compat firmware-check windows-check build & wait $!
failed build || { lane packages & wait $!; }
if failed build || failed packages; then wait "$deny"; summary 1; fi
lane snapshot & wait $!
wait "$deny"
lane e2e split-updates moved-box tunnel-unit restore client-update package-record & a=$!
lane distros client-floor & b=$!
lane android-lint android-apk & c=$!
wait "$a"; wait "$b"; wait "$c"
lane arm-packages & a=$!
lane fuzz & b=$!
wait "$a"; wait "$b"
summary 0
