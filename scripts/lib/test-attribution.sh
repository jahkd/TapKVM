#!/usr/bin/env bash
# Tests for scripts/lib/check-attribution.sh (D139, D140): which commit
# messages and file names it refuses, and which ordinary words it lets pass.
set -uo pipefail
cd "$(dirname "$0")/../.." || exit 1
CHECK=scripts/lib/check-attribution.sh
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
pass=0; fail=0
msg() { # msg <expect: refuse|allow> <text>
  printf '%s\n' "$2" > "$T/m"
  if "$CHECK" --message "$T/m" >/dev/null 2>&1; then got=allow; else got=refuse; fi
  if [ "$got" = "$1" ]; then pass=$((pass+1)); else fail=$((fail+1)); echo "FAIL: expected $1, got $got: $2"; fi
}
# Each name or line is built from two pieces so this file never contains it whole.
for w in "Co-Authored""-By: someone" "Generated"" with an LLM" "Cl""aude" "Anth""ropic" "Chat""GPT" "Gem""ini" "Co""pilot" \
         "Wind""surf" "Code""ium" "De""vin" "Ai""der" "Tab""nine" "Qw""en" "Deep""Seek" "GP""T-4" "Cur""sor" "Cur""sor AI" "son""net" \
         "Co""dex" "Ki""ro" "Cl""ine" "Open""Hands" "Open""-Hands" "Source""graph Cody" "Co""dy AI" "Ju""les agent"; do
  msg refuse "Fix the thing

Done with $w."
done
# Attribution lines naming the two that are also people's names.
msg refuse "Generated with Co""dy"
msg refuse "Written by Ju""les"
# Ordinary words that must pass.
for w in "the mouse cursor moves" "std::io::Cursor::new(data)" "Opus 48 kHz audio" "a gemstone" "devine" "raider" \
         "Cody reviewed the wiring" "Jules Verne" "decline the request" "incline" "a codexed rule" "kirov" "openhand" \
         "# a comment line naming Cl""aude is ignored by git"; do
  msg allow "$w"
done
# File names: a tracked file named after a tool would be refused.
names() { # names <expect> <path>
  if printf '%s\n' "$2" | "$CHECK" --names >/dev/null; then got=allow; else got=refuse; fi
  if [ "$got" = "$1" ]; then pass=$((pass+1)); else fail=$((fail+1)); echo "FAIL: file name $2: expected $1, got $got"; fi
}
names refuse ".cur""sorrules"; names refuse "docs/.wind""surfrules"; names refuse ".ai""der.conf.yml"; names refuse ".cur""sor/rules/x.mdc"
names refuse "notes/cl""aude.md"; names refuse "DEEP""SEEK-notes.txt"
names allow "crates/x/src/cursor.rs"; names allow "web/cursor.svg"; names allow "docs/continue.md"
if grep -q 'name-only' "$CHECK"; then pass=$((pass+1)); else fail=$((fail+1)); echo "FAIL: history file names not checked"; fi
echo "attribution check tests: $pass passed, $fail failed"
[ "$fail" = 0 ]
