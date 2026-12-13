#!/usr/bin/env bash
# No tool or assistant attribution in TapKVM (D139): fails if a tracked file,
# a commit message, a commit author/committer or a tag carries a co-author
# trailer, a "generated with/by" line or the name of an AI tool or model.
# Run by scripts/check.sh and CI; also by hand: scripts/lib/check-attribution.sh
# .githooks/commit-msg runs it on each new message: --message FILE.
#
# Exceptions (names only, never attribution lines): the crawler block list
# (D63) names AI crawlers by their user agents, so web.rs, robots.txt and the
# test that sends those agents may name them. The bare word "Opus" is the
# audio codec ("Opus 48 kHz") and is not matched; the vendor-prefixed model
# name is. Vendored upstream sources (third_party/) are not ours to edit.
set -euo pipefail
cd "$(dirname "$0")/../.."

# Lines that attribute work, wherever they appear.
ATTRIB='co-authored-by|(generated|written|created|assisted) (with|by) [^.]{0,40}(claude|gpt|copilot|gemini|grok|cursor|llm|\bai\b)|noreply@anthropic|claude\.(ai|com)/code|\bassisted-by:'
# Tool, model and vendor names.
NAMES='claude|anthropic|openai|chatgpt|\bgpt-?[0-9]|copilot|gemini|\bgrok\b|\bsonnet\b|\bhaiku\b|(claude|anthropic)[ -]opus|cursor\.(sh|com)|\bllama[ -]?[0-9]|mistral\.ai|ai[- ]generated'
# Files that list crawler user agents (D63).
CRAWLER_FILES='^(crates/tapkvm-server/src/web\.rs|crates/tapkvm-server/web/robots\.txt|crates/tapkvm-server/src/tests/api\.rs)$'
SELF='scripts/lib/check-attribution.sh'

bad=0
report() { echo "attribution check: $*" >&2; bad=1; }

# A commit message about to be written (the commit-msg hook): that alone.
if [ "${1:-}" = --message ]; then
  hits=$(grep -v '^#' "$2" | grep -inE "$ATTRIB|$NAMES" || true)
  [ -z "$hits" ] || { report "in the commit message:"$'\n'"$hits"; echo "attribution check: commit refused (D139)" >&2; exit 1; }
  exit 0
fi

# 1. Tracked files (and staged new ones).
mapfile -d '' files < <(git ls-files -z --cached | grep -zv -e '^third_party/' -e "^$SELF\$")
if [ "${#files[@]}" -gt 0 ]; then
  hits=$(printf '%s\0' "${files[@]}" | xargs -0 grep -IinE "$ATTRIB" -- 2>/dev/null || true)
  [ -z "$hits" ] || report "attribution lines in files:"$'\n'"$hits"
  hits=$(printf '%s\0' "${files[@]}" | grep -zvE "$CRAWLER_FILES" | xargs -0 grep -IinE "$NAMES" -- 2>/dev/null || true)
  [ -z "$hits" ] || report "AI tool or model names in files:"$'\n'"$hits"
fi

# 2. History: every commit's message, author and committer; every tag.
if git rev-parse -q --verify HEAD >/dev/null; then
  hits=$(git log --all --format='%h%x09%an <%ae>%x09%cn <%ce>%n%B%x00' | tr '\0' '\n' | grep -inE "$ATTRIB|$NAMES" || true)
  [ -z "$hits" ] || report "in commit history:"$'\n'"$hits"
  hits=$(git for-each-ref refs/tags --format='%(refname:short)%09%(taggername) %(taggeremail)%09%(contents)' | grep -inE "$ATTRIB|$NAMES" || true)
  [ -z "$hits" ] || report "in tags:"$'\n'"$hits"
fi

[ "$bad" = 0 ] || { echo "attribution check: FAILED (see D139 in docs/DECISIONS.md)" >&2; exit 1; }
echo "attribution check: ${#files[@]} files and $(git rev-list --all 2>/dev/null | wc -l) commits clean"
