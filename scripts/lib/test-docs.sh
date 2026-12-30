#!/usr/bin/env bash
# shellcheck disable=SC2016  # Markdown backticks in single quotes are literal on purpose
# Test of scripts/lib/check-docs.sh in a throwaway git repository: a correct
# set of docs passes; each kind of fault is caught and named (a missing link
# target, a missing #anchor, a missing script named in prose code or as a
# command, an old dist/ path); placeholders, web links and code that only
# looks like a link are left alone; history (CHANGELOG.md, docs/devlog/) gets
# only the link check; the vendored third_party/some-* files are skipped;
# a --flag after a scripts/<name>.sh command must be parsed by the script (or a
# script it sources, or the one a wrapper execs) and listed in its --help, and
# a script given flags must have a --help; the version in README.md and
# docs/HANDOVER.md prose must be the workspace version unless marked history;
# facts the README states about the code must match it (D152): "edition YYYY"
# and "Rust X.Y.Z" in docs (not the records) equal Cargo.toml and
# rust-toolchain.toml, a "D1–Dn" range ends at the newest decision in
# docs/DECISIONS.md, and the README's list of the server's commands is the
# commands of tapkvm-server (enum Cmd in crates/tapkvm-server/src/lib.rs);
# a remark about the test state ("untested", "not tested") is refused outside
# docs/TESTING.md, the records and the released changelog sections.
set -euo pipefail
cd "$(dirname "$0")/../.."
REPO=$PWD
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
cd "$T"
git init -q .
mkdir -p docs/devlog scripts/lib third_party/some-crate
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
printf '[workspace]\n\n[workspace.package]\nversion = "1.2.3"\nedition = "2024"\n' > Cargo.toml
mkdir -p crates/tapkvm-client crates/tapkvm-server/src
printf '[package]\nversion = "1.2.3"\n' > crates/tapkvm-server/Cargo.toml; printf '[package]\nversion = "2.3.4"\n' > crates/tapkvm-client/Cargo.toml
printf '[toolchain]\nchannel = "1.100.1"\n' > rust-toolchain.toml
printf 'enum Cmd {\n    /// Run it.\n    Serve(ServeArgs),\n    WritablePaths {\n        install: bool,\n    },\n    Name,\n}\nenum Other {\n    Hidden,\n}\n' > crates/tapkvm-server/src/lib.rs
cat > README.md <<'MD'
# TapKVM

## Getting started

See [the guide](docs/GUIDE.md), [its setup part](docs/GUIDE.md#first-steps-on-a-pi), [below](#getting-started)
and [the project site](https://example.invalid/x). Run `scripts/build.sh`, then look in
`dist/prod/bin/linux-x86_64/`. Placeholders: `docs/devlog/YYYY-MM-DD.md`, `scripts/install/NN-step.sh`,
`deploy/keys/tapkvm-<id>.pub`, `third_party/some-*`. In code a link is text: `[x](nowhere.md)`.

```bash
scripts/build.sh --variant dev
scripts/build.sh --jobs 2 -- --hidden   # after -- the flags are another program's
scripts/build.sh                       # or --any-text in a comment
/usr/share/tapkvm/scripts/setup-pi.sh   # a path on the device, not in this repository
```
`scripts/wrap.sh --real`, `scripts/dev.sh cargo test --workspace`, server **1.2.3**,
version **1.0.0** <!-- history -->. Rust 1.100.1 (pinned, edition 2024); why: D1–D3.

```
crates/tapkvm-server    server: serve | writable-paths | name
```
MD
cat > docs/GUIDE.md <<'MD'
# Guide
## First steps on a Pi
Back to [the start](../README.md#tapkvm).
MD
printf '# Log\nOld text: dist/x86_64-unknown-linux-musl/ and `scripts/gone.sh` stay as written.\n' > docs/devlog/2026-01-01.md
printf '# Changelog\n- moved from dist/packages/; `scripts/gone.sh` removed\n' > CHANGELOG.md
printf '# Agents\n' > AGENTS.md
printf '# Handover\nServer release 1.2.3; `scripts/nohelp.sh` (no flags, no --help needed).\n' > docs/HANDOVER.md
printf '# Decisions\nOnce: `scripts/build.sh --old-flag`; edition 2021 then.\nA file since removed: `scripts/old-plan.sh`. <!-- history -->\n\n## D2 — Two\n\n## D3 — Three\n' > docs/DECISIONS.md
printf '# Vendored\n[broken](nowhere.md) `scripts/gone.sh`\n' > third_party/some-crate/README.md
git add -A
out=$(bash "$REPO/scripts/lib/check-docs.sh" "$T" 2>&1) || fail "correct docs fail: $out"; ok

expect() { # expect FILE TEXT WHAT-TO-SAY: with TEXT appended to FILE, the check fails and says it
  local before; before=$(cat "$1")
  printf '%s\n' "$2" >> "$1"; git add -A
  local out; if out=$(bash "$REPO/scripts/lib/check-docs.sh" "$T" 2>&1); then fail "not caught: $2"; fi
  grep -qF "$3" <<<"$out" || fail "expected '$3' in: $out"
  printf '%s\n' "$before" > "$1"; git add -A; ok
}
expect README.md "See [notes](docs/NOTES.md)." "README.md:22: link to docs/NOTES.md: docs/NOTES.md does not exist"
expect README.md "See [notes](docs/GUIDE.md#last-steps)." "no heading #last-steps in docs/GUIDE.md"
expect README.md "See [here](#nowhere)." "no heading #nowhere in README.md"
expect docs/GUIDE.md "Images: ![logo](img/logo.png)" "link to img/logo.png"
expect README.md 'Then run `scripts/gone.sh --all`.' "names scripts/gone.sh, which does not exist"
expect docs/DECISIONS.md 'Then: `scripts/old-plan.sh`.' "names scripts/old-plan.sh, which does not exist"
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
expect README.md "Server **1.2.2**, clients **2.3.4**." "README.md:22: says server 1.2.2, it is 1.2.3"
expect README.md "Server **1.2.3**, clients **1.2.3**." "README.md:22: says client 1.2.3, it is 2.3.4"
expect README.md "Now at version **1.2.3**." "README.md:22: version **1.2.3** names no part"
expect docs/HANDOVER.md "*Updated (server release 1.3.0).*" "docs/HANDOVER.md:3: says server 1.3.0"
expect docs/HANDOVER.md "*Updated (client release 1.2.3).*" "docs/HANDOVER.md:3: says client 1.2.3"
# Facts about the code (D152).
expect README.md "Built with edition 2026." "README.md:22: says edition 2026, Cargo.toml has 2024"
expect docs/GUIDE.md "Needs Rust 1.99.0." "docs/GUIDE.md:4: says Rust 1.99.0, rust-toolchain.toml pins 1.100.1"
expect docs/HANDOVER.md "Why: D1-D2." "docs/HANDOVER.md:3: says D1-D2, docs/DECISIONS.md goes to D3"
expect AGENTS.md "Decisions (D1–D4)." "AGENTS.md:2: says D1–D4, docs/DECISIONS.md goes to D3"
sed -i 's/server: serve | writable-paths | name/server: serve | name/' README.md; git add -A
out=$(bash "$REPO/scripts/lib/check-docs.sh" "$T" 2>&1) && fail "a server command left out of the README's list passed"
grep -qF "leaves out writable-paths" <<<"$out" || fail "expected 'leaves out writable-paths' in: $out"
sed -i 's/server: serve | name/server: serve | name | old | writable-paths/' README.md; git add -A
out=$(bash "$REPO/scripts/lib/check-docs.sh" "$T" 2>&1) && fail "a command the server does not have passed"
grep -qF "names old" <<<"$out" || fail "expected 'names old' in: $out"
sed -i 's/server: serve | name | old | writable-paths/server: serve | writable-paths | name/' README.md; git add -A; ok
# Wording (7): filler and em dashes in running text; quoted words, code, headings,
# a lone "—" table cell and history are left alone.
expect docs/GUIDE.md "It works seamlessly with every box." "docs/GUIDE.md:4: filler \"seamlessly\""
expect README.md "Plug it in — it starts." "README.md:22: an em dash in running text"
expect docs/HANDOVER.md "This simply restarts it." "filler \"simply\""
allowed() { # allowed FILE TEXT: with TEXT appended to FILE, the check still passes
  local before; before=$(cat "$1")
  printf '%s\n' "$2" >> "$1"; git add -A
  local out; out=$(bash "$REPO/scripts/lib/check-docs.sh" "$T" 2>&1) || fail "flagged although allowed: $2: $out"
  printf '%s\n' "$before" > "$1"; git add -A; ok
}
allowed docs/GUIDE.md 'Filler words such as "simply" are refused.'
allowed docs/GUIDE.md 'Run `make robust`.'
allowed docs/GUIDE.md '| a | — |'
allowed docs/GUIDE.md '## D9 — Nine'
allowed docs/GUIDE.md '> They said it was seamless.'
allowed docs/devlog/2026-01-01.md 'Old and seamless — fine.'
allowed CHANGELOG.md '- Released long ago, seamlessly.'
expect CHANGELOG.md $'## [Unreleased]\n- Works seamlessly now.' "CHANGELOG.md:4: filler \"seamlessly\""
# Wording (8): the same in comments and messages of the code; code itself is left alone.
mkdir -p src tools web; : > src/main.rs; : > tools/run.sh; : > web/page.html; : > web/app.js; : > web/page.vue; git add -A
expect src/main.rs "// Reconnects seamlessly." "src/main.rs:1: filler \"seamlessly\""
expect tools/run.sh 'echo "Done — restart it."' "tools/run.sh:1: an em dash in a comment or message"
expect web/page.html "<p>Simply press Start.</p>" "web/page.html:1: filler \"Simply\""
expect web/app.js 'toast("Saved — reload")' "web/app.js:1: an em dash"
expect web/page.vue "<p>Simply press Start.</p>" "web/page.vue:1: filler \"Simply\""
allowed src/main.rs 'ensure!(n > 0, "the count must be positive");'
allowed src/main.rs '//! | `usb` | none | — |'
allowed src/main.rs 'let robust = 1;'
allowed src/main.rs '// Names such as `robust` in backquotes.'
# Test state (9): only docs/TESTING.md, the records and released changelog sections have it.
expect README.md "The adapter is untested." "README.md:22: \"untested\""
expect docs/GUIDE.md "| Pi 5 | Unverified |" "docs/GUIDE.md:4: \"Unverified\""
expect AGENTS.md "Sound was not tested here." "AGENTS.md:2: \"not tested\""
expect docs/HANDOVER.md "This was never tested." "docs/HANDOVER.md:3: \"never tested\""
expect docs/GUIDE.md "It is not yet tested." "\"not yet tested\""
expect docs/GUIDE.md "It has never been verified." "\"never been verified\""
expect docs/GUIDE.md "Nobody tried it." "\"Nobody tried\""
expect docs/GUIDE.md "It may not work." "\"may not work\""
expect docs/GUIDE.md "An unreleased function." "\"unreleased\""
expect docs/GUIDE.md $'The sound was not\ntested on a board.' "docs/GUIDE.md:4: \"not tested\""
expect docs/GUIDE.md "## Untested boards" "docs/GUIDE.md:4: \"Untested\""
# Emphasis, brackets, spaces and a word between do not hide the remark.
expect docs/GUIDE.md "It is **not** tested." "docs/GUIDE.md:4: \"not tested\""
expect docs/GUIDE.md "Not *yet* tested." "\"Not yet tested\""
expect docs/GUIDE.md "It is not (yet) tested." "\"not yet tested\""
expect docs/GUIDE.md "It is _untested_." "\"untested\""
expect docs/GUIDE.md "It is not  tested." "\"not tested\""
expect docs/GUIDE.md "It is not-tested." "\"not-tested\""
expect docs/GUIDE.md "It wasn't tested." "\"wasn't tested\""
expect docs/GUIDE.md "It hasn’t been tested." "\"hasn’t been tested\""
expect docs/GUIDE.md "It is not properly tested." "\"not properly tested\""
expect docs/GUIDE.md "It is not actually tested." "\"not actually tested\""
expect docs/GUIDE.md "No one has tested it." "\"No one has tested\""
expect docs/GUIDE.md "Nobody has tested it." "\"Nobody has tested\""
expect docs/GUIDE.md "The sound is to be tested." "\"to be tested\""
expect docs/GUIDE.md 'A 5" screen is untested on a 7" screen.' "\"untested\""
expect docs/GUIDE.md $'> [!NOTE]\n> The sound is untested.' "docs/GUIDE.md:5: \"untested\""
expect CHANGELOG.md $'## [Unreleased]\n- The sound is untested.' "CHANGELOG.md:4: \"untested\""
allowed CHANGELOG.md $'## [Unreleased]\n- The sound works.\n## [1.0.0]\n- The sound is untested.'
allowed docs/devlog/2026-01-01.md "The sound was not tested."
allowed docs/DECISIONS.md "The encoder is untested."
allowed docs/GUIDE.md "Add a line under [Unreleased]."
allowed docs/GUIDE.md 'The value `untested` and the word "untested" are names.'
allowed docs/GUIDE.md $'```\nstate: untested\n```'
allowed docs/GUIDE.md "The script does not test the sound. The boards that a person tested are in the table."
allowed docs/GUIDE.md 'A 5" screen has the state "untested" in the list.'
allowed docs/GUIDE.md "The link [state](https://example.invalid/untested) has a name."
allowed docs/GUIDE.md "It does not start. Tested boards are in the table."
for f in docs/TESTING.md docs/EXTERNAL-AUDIT.md docs/EXTERNAL-AUDIT-2.md; do
  printf '# Record\n' > "$f"; git add -A
  allowed "$f" "The sound was never tested."
done
# History gets the link check all the same.
expect CHANGELOG.md "See [old notes](docs/OLD.md)." "CHANGELOG.md:3: link to docs/OLD.md"
expect docs/devlog/2026-01-01.md "[day before](2025-12-31.md)" "link to 2025-12-31.md"
out=$(bash "$REPO/scripts/lib/check-docs.sh" "$T" 2>&1) || fail "clean again: $out"
echo "docs check: $n checks passed"
