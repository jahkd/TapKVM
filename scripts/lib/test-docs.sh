#!/usr/bin/env bash
# shellcheck disable=SC2016  # Markdown backticks in single quotes are literal on purpose
# Test of scripts/lib/check-docs.sh in a throwaway git repository: a correct
# set of docs passes; each kind of fault is caught and named (a missing link
# target, a missing #anchor, a missing script named in prose code or as a
# command, an old dist/ path); placeholders, web links and code that only
# looks like a link are left alone; history (CHANGELOG.md, docs/devlog/) gets
# only the link check; the vendored third_party/ironrdp-* files are skipped.
set -euo pipefail
cd "$(dirname "$0")/../.."
REPO=$PWD
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
cd "$T"
git init -q .
mkdir -p docs/devlog scripts/lib third_party/ironrdp-pdu
: > scripts/build.sh; : > scripts/lib/dist.sh
cat > README.md <<'MD'
# TapKVM

## Getting started

See [the guide](docs/GUIDE.md), [its setup part](docs/GUIDE.md#first-steps-on-a-pi), [below](#getting-started)
and [the project site](https://example.invalid/x). Run `scripts/build.sh`, then look in
`dist/prod/bin/linux-x86_64/`. Placeholders: `docs/devlog/YYYY-MM-DD.md`, `scripts/install/NN-step.sh`,
`deploy/keys/tapkvm-<id>.pub`, `third_party/ironrdp-*`. In code a link is text: `[x](nowhere.md)`.

```bash
scripts/build.sh --variant dev
/usr/share/tapkvm/scripts/setup-pi.sh   # a path on the device, not in this repository
```
MD
cat > docs/GUIDE.md <<'MD'
# Guide
## First steps on a Pi
Back to [the start](../README.md#tapkvm).
MD
printf '# Log\nOld text: dist/x86_64-unknown-linux-musl/ and `scripts/gone.sh` stay as written.\n' > docs/devlog/2026-01-01.md
printf '# Changelog\n- moved from dist/packages/; `scripts/gone.sh` removed\n' > CHANGELOG.md
printf '# Vendored\n[broken](nowhere.md) `scripts/gone.sh`\n' > third_party/ironrdp-pdu/README.md
git add -A
out=$(bash "$REPO/scripts/lib/check-docs.sh" "$T" 2>&1) || fail "correct docs fail: $out"; ok

expect() { # expect FILE TEXT WHAT-TO-SAY: with TEXT appended to FILE, the check fails and says it
  local before; before=$(cat "$1")
  printf '%s\n' "$2" >> "$1"; git add -A
  local out; if out=$(bash "$REPO/scripts/lib/check-docs.sh" "$T" 2>&1); then fail "not caught: $2"; fi
  grep -qF "$3" <<<"$out" || fail "expected '$3' in: $out"
  printf '%s\n' "$before" > "$1"; git add -A; ok
}
expect README.md "See [notes](docs/NOTES.md)." "README.md:14: link to docs/NOTES.md: docs/NOTES.md does not exist"
expect README.md "See [notes](docs/GUIDE.md#last-steps)." "no heading #last-steps in docs/GUIDE.md"
expect README.md "See [here](#nowhere)." "no heading #nowhere in README.md"
expect docs/GUIDE.md "Images: ![logo](img/logo.png)" "link to img/logo.png"
expect README.md 'Then run `scripts/gone.sh --all`.' "names scripts/gone.sh, which does not exist"
expect README.md $'```\nscripts/missing-tool.sh x\n```' "names scripts/missing-tool.sh"
expect README.md 'The binaries are in `dist/x86_64-unknown-linux-musl/`.' "old build path dist/x86_64-unknown-linux-musl"
expect README.md "Packages: dist/packages/ and dist/<target>/." "old build path dist/packages"
expect README.md 'The viewer: dist/aarch64-unknown-linux-gnu-gui/tapkvm-client' "old build path"
expect README.md "Macs: dist/macos/universal/" "old build path dist/macos"
# History gets the link check all the same.
expect CHANGELOG.md "See [old notes](docs/OLD.md)." "CHANGELOG.md:3: link to docs/OLD.md"
expect docs/devlog/2026-01-01.md "[day before](2025-12-31.md)" "link to 2025-12-31.md"
out=$(bash "$REPO/scripts/lib/check-docs.sh" "$T" 2>&1) || fail "clean again: $out"
echo "docs check: $n checks passed"
