#!/usr/bin/env bash
# Test of the GitHub workflows (.github/workflows/*.yml, 1.0.15): GitHub builds
# and publishes the releases, so a workflow that quietly does nothing, a job
# the release doesn't wait for, or a job without a time limit is a release
# problem. Reads the files only; no network. Cases:
#  a) every workflow parses
#  b) the test job runs scripts/check.sh (a job that only installed tools
#     passed without testing anything)
#  c) the release waits for every job that builds or tests
#  d) every job has a time limit and every action is pinned to a full commit
#  e) the development build has its own job, so the production build fits
#     in its time limit
#  f) every .gitleaksignore entry names a commit of this repository, a file
#     and a rule, with a reason above it
#  g) every job starts with the SHA-256 checkout, none with actions/checkout:
#     it makes a SHA-1 repository and can't fetch this one's commits (every
#     job of the first run on GitHub failed there)
#  h) every job that runs scripts/check.sh gets a pinned shellcheck, checked
#     by its sha256, not the runner's: Ubuntu 24.04 has 0.9.0, which reports
#     functions called indirectly as unreachable (144 findings on GitHub)
#  i) every job that runs scripts/check.sh fetches the whole history: its
#     attribution and gitleaks checks read every commit, and f) looks up the
#     commits .gitleaksignore names (a --depth=1 fetch failed f) on GitHub)
set -euo pipefail
cd "$(dirname "$0")/../.."
fail() { echo "FAIL: $*" >&2; exit 1; }
python3 -c 'import yaml' 2>/dev/null || fail "python3 with PyYAML is needed (apt install python3-yaml)"

out=$(python3 - <<'EOF'
import glob, re, sys, yaml
bad = []
wf = {}
for f in sorted(glob.glob(".github/workflows/*.yml")):
    try:
        wf[f] = yaml.safe_load(open(f))
    except yaml.YAMLError as e:
        bad.append(f"a) {f} does not parse: {e}")
ci = wf.get(".github/workflows/ci.yml") or {}
jobs = ci.get("jobs", {})

def runs(job):
    return [s.get("run", "") for s in jobs.get(job, {}).get("steps", [])]

if not any(r.strip().startswith("scripts/check.sh") for r in runs("test")):
    bad.append("b) the test job does not run scripts/check.sh")
# Everything but the release itself and the helpers that only feed other jobs.
helpers = {"release", "distro-list", "distro-tests-build"}
needs = set(jobs.get("release", {}).get("needs", []))
for j in sorted(set(jobs) - helpers - needs):
    bad.append(f"c) the release does not wait for job '{j}'")
for f, w in wf.items():
    for name, j in (w or {}).get("jobs", {}).items():
        if "timeout-minutes" not in j:
            bad.append(f"d) {f}: job '{name}' has no time limit")
        for s in j.get("steps", []):
            u = s.get("uses")
            if u and not u.startswith("./") and not re.search(r"@[0-9a-f]{40}$", u):
                bad.append(f"d) {f}: job '{name}' uses {u}, not pinned to a full commit")
cross = " ".join(runs("cross"))
if "--variant dev" in cross:
    bad.append("e) the cross job also builds the development variant (its own job keeps both within their limits)")
if not any(r for job in jobs for r in runs(job) if "build-all.sh --variant dev" in r):
    bad.append("e) no job builds the development variant")
for f, w in wf.items():
    for name, j in (w or {}).get("jobs", {}).items():
        steps = j.get("steps", [])
        for st in steps:
            if str(st.get("uses", "")).startswith("actions/checkout"):
                bad.append(f"g) {f}: job '{name}' uses actions/checkout (SHA-1 only; this repository is SHA-256)")
        first = steps[0] if steps else {}
        if not (str(first.get("name", "")).startswith("Check out (SHA-256)") and "--object-format=sha256" in str(first.get("run", ""))):
            bad.append(f"g) {f}: job '{name}' does not start with the SHA-256 checkout")
for name, j in jobs.items():
    rs = [s.get("run", "") for s in j.get("steps", [])]
    if not any("scripts/check.sh" in r for r in rs):
        continue
    if any(re.search(r"apt-get install[^\n]*\bshellcheck\b", r) for r in rs):
        bad.append(f"h) job '{name}' installs the distribution's shellcheck")
    if not any("shellcheck-v" in r and re.search(r"[0-9a-f]{64} ", r) and "sha256sum -c" in r for r in rs):
        bad.append(f"h) job '{name}' does not install a pinned shellcheck checked by sha256")
    if "--depth" in str(j.get("steps", [{}])[0].get("run", "")):
        bad.append(f"i) job '{name}' runs scripts/check.sh on a shallow checkout (--depth)")
print("\n".join(bad))
EOF
)
[ -z "$out" ] || fail "$out"
n=8

# f) The ignore file of gitleaks: "commit:path:rule:line", each under a comment.
if [ -f .gitleaksignore ]; then
  if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
    fail "f) this is a shallow clone, so the commits .gitleaksignore names can't be checked: fetch the whole history (git fetch --unshallow)"
  fi
  prev=""
  while IFS= read -r l; do
    case "$l" in
      ''|'#'*) prev=$l; continue ;;
    esac
    [ -n "$prev" ] || fail "f) .gitleaksignore: no reason above '$l'"
    IFS=: read -r c p rule line <<<"$l"
    [ -n "$c" ] && [ -n "$p" ] && [ -n "$rule" ] && [[ "$line" =~ ^[0-9]+$ ]] || fail "f) .gitleaksignore: '$l' is not commit:path:rule:line"
    git cat-file -e "$c^{commit}" 2>/dev/null || fail "f) .gitleaksignore: $c is not a commit here"
    git cat-file -e "$c:$p" 2>/dev/null || fail "f) .gitleaksignore: $p is not in $c"
  done < .gitleaksignore
fi
n=$((n + 1))
echo "workflows: $n checks passed"
