#!/usr/bin/env bash
# The workspace's unit and integration tests, test binaries side by side
# (D142). The same tests `cargo test --workspace` runs: every test binary of
# every crate, each from its crate's folder as cargo runs it, plus the doc
# tests; only the order of the binaries differs. How many at once and how many
# threads each comes from scripts/lib/load.sh (about 90% of this machine);
# --jobs 1 runs them one after another with every thread, as cargo does.
#   scripts/lib/run-tests.sh [--jobs N] [--max-load F] [-- TEST ARGS…]
# e.g. `-- --include-ignored`. Prints each binary's result in a fixed order,
# the totals, and every failing binary; exit 1 if any failed.
set -euo pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
# shellcheck source=scripts/lib/load.sh
source scripts/lib/load.sh
load_args "$@"; set -- ${LOAD_REST[@]+"${LOAD_REST[@]}"}
[ "${1:-}" != -- ] || shift
TEST_ARGS=("$@")
W=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-tests.XXXXXX"); trap 'rm -rf "$W"' EXIT

echo "==> building the test binaries"
cargo test --workspace --locked --no-run --message-format=json-render-diagnostics > "$W/build.json"
# executable, crate folder, a stable name (crate/kind/name)
python3 -I -c '
import json, os, sys
seen = set()
for l in open(sys.argv[1]):
    try: m = json.loads(l)
    except ValueError: continue
    if m.get("reason") != "compiler-artifact" or not m.get("executable") or not m["profile"]["test"]: continue
    exe = m["executable"]
    if exe in seen: continue
    seen.add(exe)
    pkg = m["package_id"].split("#")[-1].split("@")[0].split("/")[-1]
    kind = m["target"]["kind"][0]
    name = m["target"]["name"]  # not inside the f-string: Python 3.12 and later refuse a backslash there
    print("\t".join([exe, os.path.dirname(m["manifest_path"]), f"{pkg}/{kind}/{name}"]))
' "$W/build.json" | sort -t "$(printf '\t')" -k3 > "$W/list"
echo "    $(wc -l < "$W/list") test binaries"

run_bin() { # run_bin EXE DIR: as cargo test runs it
  cd "$2" && "$1" ${TEST_ARGS[@]+"${TEST_ARGS[@]}"}
}
load_init
load_plan test "$(($(wc -l < "$W/list") + 1))" 1
i=0
while IFS="$(printf '\t')" read -r exe dir name; do
  i=$((i + 1))
  load_spawn "test:$name" "$name" "$W/$i.log" -- run_bin "$exe" "$dir"
done < "$W/list"
load_spawn test:doc doc-tests "$W/doc.log" -- cargo test --workspace --locked --doc
load_wait_all || true

# Results in a fixed order, then the totals.
passed=0; failed=0; ignored=0; bad=()
i=0
show() { # show NAME LOG
  local st r
  st=$(load_status "$1")
  # || true: a test without libtest (harness = false, such as the client's stand-in
  # box) prints no "test result:" line, and with pipefail the empty grep ended the
  # script before any result was shown. Such a test shows its own last line.
  r=$(grep -E '^test result:' "$2" | tail -1 || true)
  [ -n "$r" ] || r=$(grep -v '^[[:space:]]*$' "$2" | tail -1 || true)
  printf '    %-6s %-48s %s\n' "$([ "$st" = 0 ] && echo ok || echo FAILED)" "$1" "${r#test result: }"
  while read -r p f g; do passed=$((passed + p)); failed=$((failed + f)); ignored=$((ignored + g)); done < <(
    grep -E '^test result:' "$2" | sed -E 's/.* ([0-9]+) passed; ([0-9]+) failed; ([0-9]+) ignored.*/\1 \2 \3/')
  if [ "$st" != 0 ]; then bad+=("$1"); sed -n '/^failures:/,$p; /^error/p; /panicked/p' "$2" | head -60 | sed 's/^/        /'; fi
}
echo "==> test binaries"
while IFS="$(printf '\t')" read -r exe dir name; do i=$((i + 1)); show "$name" "$W/$i.log"; done < "$W/list"
show doc-tests "$W/doc.log"
echo "==> tests: $passed passed, $failed failed, $ignored ignored ($LOAD_SLOTS at a time, $LOAD_SLOT_THREADS threads each)"
if [ ${#bad[@]} -gt 0 ]; then echo "==> FAILED: ${bad[*]}" >&2; exit 1; fi
