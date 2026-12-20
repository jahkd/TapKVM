#!/usr/bin/env bash
# Code scanning as CI runs it (.github/workflows/codeql.yml): CodeQL's default
# code-scanning suites for Rust, JavaScript and the workflows, no build. A result
# fails unless .codeql-accepted lists its rule and file with the reason (what
# GitHub's dismissed alerts record: used in tests, false positive).
#
#   scripts/lib/codeql-local.sh          # scripts/check.sh --codeql runs this
set -euo pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
CODEQL=$(scripts/fetch-codeql.sh)
W="$TAPKVM_CACHE/codeql"
rm -rf "$W"; mkdir -p "$W"
for lang in rust javascript actions; do
  case $lang in javascript) ql=javascript-typescript ;; *) ql=$lang ;; esac
  "$CODEQL" database create "$W/db-$lang" --language="$lang" --build-mode=none --source-root=. \
    --threads=0 --overwrite --quiet >/dev/null
  "$CODEQL" database analyze "$W/db-$lang" "codeql/$lang-queries:codeql-suites/$lang-code-scanning.qls" \
    --format=sarif-latest --output="$W/$ql.sarif" --threads=0 --quiet >/dev/null
done
python3 -I - "$W" .codeql-accepted <<'PY'
import glob, json, sys, re
w, acc = sys.argv[1], sys.argv[2]
ok = set()
for line in open(acc, encoding="utf-8"):
    line = line.split("#", 1)[0].strip()
    if line:
        rule, path = line.split()[:2]
        ok.add((rule, path))
bad, seen = [], 0
for f in sorted(glob.glob(f"{w}/*.sarif")):
    for run in json.load(open(f))["runs"]:
        for r in run.get("results", []):
            seen += 1
            loc = r["locations"][0]["physicalLocation"]
            path = loc["artifactLocation"]["uri"]
            line = loc.get("region", {}).get("startLine", 0)
            if (r["ruleId"], path) not in ok:
                bad.append(f"{path}:{line}: {r['ruleId']}: {r['message']['text'][:160]}")
for b in bad:
    print(b)
print(f"codeql: {seen} results, {len(bad)} not accepted in .codeql-accepted", file=sys.stderr)
sys.exit(1 if bad else 0)
PY
