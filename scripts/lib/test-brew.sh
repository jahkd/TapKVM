#!/usr/bin/env bash
# Test of scripts/preflight/brew.sh brew_latest_tag (D86, 1.0.15): Homebrew is
# taken at its newest release, not a pinned one. A local git repository stands
# in for GitHub; no root, no network. Cases:
#  a) the newest plain release tag wins, by version order, not text order
#     (4.10.1 over 4.9.0), and pre-releases and other tags are ignored
#  b) a new release upstream is picked up on the next look
#  c) an unreachable repository gives nothing and fails
set -euo pipefail
cd "$(dirname "$0")/../.."
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
export GIT_CONFIG_GLOBAL=/dev/null GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
git init -q -b main "$T/brew"
tagit() { echo "$1" >> "$T/brew/f"; git -C "$T/brew" add f; git -C "$T/brew" commit -qm "$1"; git -C "$T/brew" tag "$1"; }
for t in 4.9.0 4.10.0 4.10.1 5.0.0-rc1 nightly; do tagit "$t"; done

# shellcheck source=../preflight/brew.sh
source scripts/preflight/brew.sh
BREW_REPO="file://$T/brew"

[ "$(brew_latest_tag)" = 4.10.1 ] || fail "a) got '$(brew_latest_tag)', want 4.10.1"
ok
tagit 4.11.0
[ "$(brew_latest_tag)" = 4.11.0 ] || fail "b) new release not seen: '$(brew_latest_tag)'"
ok
BREW_REPO="file://$T/nothing"
if out=$(brew_latest_tag 2>/dev/null); then fail "c) unreachable repository gave '$out'"; fi
[ -z "$out" ] || fail "c) printed '$out'"
ok
echo "brew: $n cases ok"
