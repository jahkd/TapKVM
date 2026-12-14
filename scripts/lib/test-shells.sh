#!/usr/bin/env bash
# Test of scripts/preflight/shells.sh omz_install (D88, 1.0.15): Oh My Zsh and
# its plugins follow upstream. Local git repositories stand in for GitHub;
# no root and no network needed. Cases:
#  a) first run: Oh My Zsh and both plugins installed at upstream's newest commit
#  b) upstream moves on: the next run takes the new commits
#  c) nothing new upstream: a run keeps what is there ("up to date")
#  d) upstream unreachable: what is installed stays, with a warning
#  e) the report names the installed commits and passes
set -euo pipefail
cd "$(dirname "$0")/../.."
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
export GIT_CONFIG_GLOBAL=/dev/null GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t

up() { # up NAME: an upstream repository with one commit
  git init -q -b master "$T/up/$1"
  echo 1 > "$T/up/$1/f"; git -C "$T/up/$1" add f; git -C "$T/up/$1" commit -qm one
}
bump() { echo "$RANDOM" >> "$T/up/$1/f"; git -C "$T/up/$1" commit -qam more; }
head_of() { git -C "$1" rev-parse HEAD; }
for r in omz sugg hl; do up "$r"; done

# shellcheck source=../preflight/shells.sh
source scripts/preflight/shells.sh
OMZ_REPO="file://$T/up/omz"
OMZ_DIR="$T/share/oh-my-zsh"
ZSH_PLUGINS="
zsh-autosuggestions file://$T/up/sugg
zsh-syntax-highlighting file://$T/up/hl
"
P="$OMZ_DIR/custom/plugins"

omz_install > "$T/out1" 2>&1 || { cat "$T/out1"; fail "a) first install failed"; }
[ "$(head_of "$OMZ_DIR")" = "$(head_of "$T/up/omz")" ] || fail "a) Oh My Zsh not at upstream's newest"
[ "$(head_of "$P/zsh-autosuggestions")" = "$(head_of "$T/up/sugg")" ] || fail "a) autosuggestions not at newest"
[ "$(head_of "$P/zsh-syntax-highlighting")" = "$(head_of "$T/up/hl")" ] || fail "a) syntax-highlighting not at newest"
ok

bump omz; bump hl
omz_install > "$T/out2" 2>&1 || { cat "$T/out2"; fail "b) update run failed"; }
[ "$(head_of "$OMZ_DIR")" = "$(head_of "$T/up/omz")" ] || fail "b) Oh My Zsh stayed on the old commit"
[ "$(head_of "$P/zsh-syntax-highlighting")" = "$(head_of "$T/up/hl")" ] || fail "b) syntax-highlighting stayed on the old commit"
[ -d "$P/zsh-autosuggestions" ] || fail "b) a plugin went missing when Oh My Zsh was replaced"
ok

omz_install > "$T/out3" 2>&1
grep -q "Oh My Zsh up to date" "$T/out3" || { cat "$T/out3"; fail "c) no 'up to date' when nothing changed"; }
ok

before=$(head_of "$OMZ_DIR")
mv "$T/up/omz" "$T/up/omz.gone"
omz_install > "$T/out4" 2>&1 || true
[ "$(head_of "$OMZ_DIR")" = "$before" ] || fail "d) installed Oh My Zsh changed with upstream unreachable"
grep -q "could not fetch Oh My Zsh" "$T/out4" || { cat "$T/out4"; fail "d) no warning"; }
mv "$T/up/omz.gone" "$T/up/omz"
ok

shells_report > "$T/rep" 2>&1 || true
grep -q "Oh My Zsh: $(head_of "$OMZ_DIR" | cut -c1-12)" "$T/rep" || { cat "$T/rep"; fail "e) report doesn't name the commit"; }
grep -q "pinned" "$T/rep" && fail "e) report still talks about a pinned version"
ok

echo "shells: $n cases ok"
