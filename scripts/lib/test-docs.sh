#!/usr/bin/env bash
# shellcheck disable=SC2016  # Markdown backticks in single quotes are literal on purpose
# Test of scripts/lib/check-docs.sh in a throwaway git repository: a correct
# set of docs passes; each kind of fault is caught and named (a missing link
# target, a missing #anchor, a missing script named in prose code or as a
# command, an old dist/ path); placeholders, web links and code that only
# looks like a link are left alone; history (CHANGELOG.md, docs/devlog/) gets
# only the link check; the vendored third_party/ironrdp-* files are skipped;
# a --flag after a scripts/<name>.sh command must be parsed by the script (or a
# script it sources, or the one a wrapper execs) and listed in its --help, and
# a script given flags must have a --help; the version in README.md and
# docs/HANDOVER.md prose must be the workspace version unless marked history.
set -euo pipefail
cd "$(dirname "$0")/../.."
REPO=$PWD
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
cd "$T"
git init -q .
mkdir -p docs/devlog scripts/lib third_party/ironrdp-pdu
: > scripts/lib/dist.sh
cat > scripts/build.sh <<'SH'
#!/usr/bin/env bash
# Build.
#   scripts/build.sh [--variant prod|dev] [--jobs N]
for a in "$@"; do case "$a" in -h|--help) sed -n '2,3p' "$0"; exit 0 ;; esac; done
source scripts/lib/opts.sh
for a in "$@"; do case "$a" in --variant|--hidden) ;; esac; done
SH
printf 'case "${1:-}" in --jobs) ;; esac\n' > scripts/lib/opts.sh
printf '#!/usr/bin/env bash\n# Wrapper.\nexec "$(dirname "${BASH_SOURCE[0]}")/lib/real.sh" "$@"\n' > scripts/wrap.sh
printf '#!/usr/bin/env bash\n# real.sh [--real]\ncase "${1:-}" in --real) ;; -h|--help) sed -n 2p "$0" ;; esac\n' > scripts/lib/real.sh
printf '#!/usr/bin/env bash\ncase "${1:-}" in --go) echo go ;; esac\n' > scripts/nohelp.sh
printf '#!/usr/bin/env bash\nexec "$@"\n' > scripts/dev.sh
printf '[workspace]\n\n[workspace.package]\nversion = "1.2.3"\n' > Cargo.toml
cat > README.md <<'MD'
# TapKVM

## Getting started

See [the guide](docs/GUIDE.md), [its setup part](docs/GUIDE.md#first-steps-on-a-pi), [below](#getting-started)
and [the project site](https://example.invalid/x). Run `scripts/build.sh`, then look in
`dist/prod/bin/linux-x86_64/`. Placeholders: `docs/devlog/YYYY-MM-DD.md`, `scripts/install/NN-step.sh`,
`deploy/keys/tapkvm-<id>.pub`, `third_party/ironrdp-*`. In code a link is text: `[x](nowhere.md)`.

```bash
scripts/build.sh --variant dev
scripts/build.sh --jobs 2 -- --hidden   # after -- the flags are another program's
scripts/build.sh                       # or --any-text in a comment
/usr/share/tapkvm/scripts/setup-pi.sh   # a path on the device, not in this repository
```
`scripts/wrap.sh --real`, `scripts/dev.sh cargo test --workspace`, version **1.2.3**,
version **1.0.0** <!-- history -->.
MD
cat > docs/GUIDE.md <<'MD'
# Guide
## First steps on a Pi
Back to [the start](../README.md#tapkvm).
MD
printf '# Log\nOld text: dist/x86_64-unknown-linux-musl/ and `scripts/gone.sh` stay as written.\n' > docs/devlog/2026-01-01.md
printf '# Changelog\n- moved from dist/packages/; `scripts/gone.sh` removed\n' > CHANGELOG.md
printf '# Agents\n' > AGENTS.md
printf '# Handover\nRelease 1.2.3; `scripts/nohelp.sh` (no flags, no --help needed).\n' > docs/HANDOVER.md
printf '# Decisions\nOnce: `scripts/build.sh --old-flag`.\n' > docs/DECISIONS.md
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
expect README.md "See [notes](docs/NOTES.md)." "README.md:18: link to docs/NOTES.md: docs/NOTES.md does not exist"
expect README.md "See [notes](docs/GUIDE.md#last-steps)." "no heading #last-steps in docs/GUIDE.md"
expect README.md "See [here](#nowhere)." "no heading #nowhere in README.md"
expect docs/GUIDE.md "Images: ![logo](img/logo.png)" "link to img/logo.png"
expect README.md 'Then run `scripts/gone.sh --all`.' "names scripts/gone.sh, which does not exist"
expect README.md $'```\nscripts/missing-tool.sh x\n```' "names scripts/missing-tool.sh"
expect README.md 'The binaries are in `dist/x86_64-unknown-linux-musl/`.' "old build path dist/x86_64-unknown-linux-musl"
expect README.md "Packages: dist/packages/ and dist/<target>/." "old build path dist/packages"
expect README.md 'The viewer: dist/aarch64-unknown-linux-gnu-gui/tapkvm-client' "old build path"
expect README.md "Macs: dist/macos/universal/" "old build path dist/macos"
# Flags after a script: parsed by it, listed in its --help, and it has one.
expect README.md 'Run `scripts/build.sh --fast`.' "scripts/build.sh --fast: scripts/build.sh does not accept --fast"
expect docs/GUIDE.md 'Run `scripts/build.sh --hidden`.' "scripts/build.sh --hidden: not listed in scripts/build.sh --help"
expect AGENTS.md $'```\nscripts/nohelp.sh --go\n```' "scripts/nohelp.sh --go: scripts/nohelp.sh has no --help"
expect docs/GUIDE.md 'Run `scripts/wrap.sh --unreal`.' "scripts/wrap.sh --unreal: scripts/lib/real.sh does not accept --unreal"
# The version in prose.
expect README.md "Now at version **1.2.2**." "README.md:18: says 1.2.2, the workspace version is 1.2.3"
expect docs/HANDOVER.md "*Updated (release 1.3.0).*" "docs/HANDOVER.md:3: says 1.3.0"
# History gets the link check all the same.
expect CHANGELOG.md "See [old notes](docs/OLD.md)." "CHANGELOG.md:3: link to docs/OLD.md"
expect docs/devlog/2026-01-01.md "[day before](2025-12-31.md)" "link to 2025-12-31.md"
out=$(bash "$REPO/scripts/lib/check-docs.sh" "$T" 2>&1) || fail "clean again: $out"
echo "docs check: $n checks passed"
