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
print("\n".join(bad))
EOF
)
[ -z "$out" ] || fail "$out"
n=5

# f) The ignore file of gitleaks: "commit:path:rule:line", each under a comment.
if [ -f .gitleaksignore ]; then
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
