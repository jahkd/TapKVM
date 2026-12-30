#!/usr/bin/env bash
# shellcheck disable=SC2016  # Markdown backticks in single quotes are literal on purpose
# Test of scripts/lib/check-ste.sh in a throwaway git repository. Text that
# follows the rules passes. The test adds one fault of each kind and the check
# must name it: a long sentence, a long numbered step, a long paragraph, a
# semicolon, a contraction, an -ing heading and a word with an STE word. The
# records, released CHANGELOG entries, code blocks, quoted text, SQL and test
# files are not checked.
set -euo pipefail
cd "$(dirname "$0")/../.."
CHECK=$PWD/scripts/lib/check-ste.sh
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
cd "$T"
git init -q .
mkdir -p docs/devlog crates/app/src crates/app/web crates/app/src/tests
cat > README.md <<'MD'
# TapKVM

## Setup of the box

The box streams the screen of a computer. Connect the HDMI cable to the box.
Type `sudo apt install tapkvm; echo done` to install it (the semicolon is code).
The page shows "Saved; type a new one" when you save.

1. Open the admin page.
2. Push the button.

| Item | Use |
|------|-----|
| Box | Streams the screen. |

```bash
echo one; echo two   # a code block is not checked
```
MD
cat > CHANGELOG.md <<'MD'
# Changelog

## [Unreleased]

### Fixed

- The tunnel starts again after an update.

## [1.0.0]

- Old text is history; it isn't changed.
MD
printf '# Decisions\n\nA record keeps its words; it is not checked.\n' > docs/DECISIONS.md
printf '# Day\n\nHistory; as it was written.\n' > docs/devlog/2026-01-01.md
cat > crates/app/src/lib.rs <<'RS'
pub fn msg() -> &'static str {
    let _q = "SELECT a FROM b WHERE c = 1; DELETE FROM d";
    let _c = '"';
    "The box is ready. Open the page."
}
#[cfg(test)]
mod tests {
    const T: &str = "a test string; it isn't checked";
}
RS
printf 'const T: &str = "a test file; it is not checked";\n' > crates/app/src/tests/t.rs
printf 'const m = "Save the file and restart.";\nconst css = "color: red; display: none";\n' > crates/app/web/app.js
printf '<p>Open the page. Push <b>Save</b>.</p>\n<style>p { color: red; }</style>\n' > crates/app/web/index.html
mkdir -p portal/src
cat > portal/src/Card.vue <<'VUE'
<script setup lang="ts">
const note = 'Save the file and restart.'
</script>

<template>
  <p v-if="a > b" title="Open the page now.">Push the button {{ on ? 'to stop the box' : 'to start the box' }}.</p>
</template>
VUE
mkdir -p android/app/src/main/kotlin android/app/src/test/kotlin ios/app/TapKVM ios/app/TapKVMTests
cat > android/app/src/main/kotlin/Screen.kt <<'KT'
// A comment; not text for people.
val title = "Add a box. Type its ${name.trim()} address."
val raw = """Scan the code. Then sign in."""
val mark = '\u200B'
KT
printf 'val t = "a test string; it is not checked"\n' > android/app/src/test/kotlin/T.kt
cat > ios/app/TapKVM/Screen.swift <<'SW'
// A comment; not text for people.
let title = "Add a box. Type its \(names.first(where: { $0 == ")" }) ?? "old; name") address."
let json = #"{"text":"not for people; it is code"}"#
let long = """
Scan the code. Then sign in.
"""
SW
printf 'let t = "a test string; it is not checked"\n' > ios/app/TapKVMTests/T.swift
git add -A
"$CHECK" "$T" >/dev/null 2>&1 || { "$CHECK" "$T" || true; fail "the clean files were refused"; }
ok

expect() {   # expect RULE FILE: the check fails and names RULE in FILE
  local out
  if out=$("$CHECK" "$T" 2>/dev/null); then fail "$1 in $2 was not caught"; fi
  grep -q "^$2:[0-9]*: $1:" <<<"$out" || { echo "$out" >&2; fail "$1 in $2 not named"; }
  ok
}
restore() { git checkout -q -- . && git clean -qfd; }

printf '\nThis sentence has far too many words in it because it goes on and on about the box and the page and the cable and the screen.\n' >> README.md
expect long README.md; restore
printf '3. Open the admin page, push the green button, wait for the light, and then push the other button on the box.\n' >> README.md
expect long README.md; restore
printf '\nOne. Two. Three. Four. Five. Six. Seven.\n' >> README.md
expect para README.md; restore
printf '\nThe box is ready; open the page.\n' >> README.md
expect semi README.md; restore
printf '\nThe box doesn'"'"'t start.\n' >> README.md
expect contr README.md; restore
printf '\n## Installing the box\n' >> README.md
expect ing README.md; restore
printf '\nBegin the update.\n' >> README.md
expect word README.md; restore
printf -- '- The tunnel isn'"'"'t on.\n' >> CHANGELOG.md
sed -i 's/^- The tunnel starts again after an update\./- The tunnel is on; it starts again./' CHANGELOG.md
expect semi CHANGELOG.md; restore
sed -i 's/The box is ready. Open the page./The box is ready; open the page./' crates/app/src/lib.rs
expect semi crates/app/src/lib.rs; restore
sed -i 's/Save the file and restart./Don'"'"'t save the file./' crates/app/web/app.js
expect contr crates/app/web/app.js; restore
sed -i 's/Open the page. Push/Open the page; push/' crates/app/web/index.html
expect semi crates/app/web/index.html; restore
sed -i "s/'Save the file and restart.'/\"Don't save the file.\"/" portal/src/Card.vue
expect contr portal/src/Card.vue; restore
sed -i 's/Push the button/Push the button; now/' portal/src/Card.vue
expect semi portal/src/Card.vue; restore
sed -i "s/to stop the box/to stop; now start the box/" portal/src/Card.vue
expect semi portal/src/Card.vue; restore
sed -i 's/Open the page now./Open the page; now go./' portal/src/Card.vue
expect semi portal/src/Card.vue; restore
sed -i 's/Add a box. Type/Add a box; type/' android/app/src/main/kotlin/Screen.kt
expect semi android/app/src/main/kotlin/Screen.kt; restore
sed -i 's/Scan the code. Then sign in./Don'"'"'t scan the code./' android/app/src/main/kotlin/Screen.kt
expect contr android/app/src/main/kotlin/Screen.kt; restore

sed -i 's/Add a box. Type/Add a box; type/' ios/app/TapKVM/Screen.swift
expect semi ios/app/TapKVM/Screen.swift; restore
sed -i 's/Scan the code. Then sign in./Don'"'"'t scan the code./' ios/app/TapKVM/Screen.swift
expect contr ios/app/TapKVM/Screen.swift; restore
# The text after a value in the string is checked too.
sed -i 's/ address."$/ address; now."/' ios/app/TapKVM/Screen.swift
expect semi ios/app/TapKVM/Screen.swift; restore

# Generated code in a string is not text. Each line of a usage text is
# checked on its own, but a sentence that wraps in an HTML page is one sentence.
cat >> crates/app/src/lib.rs <<'RS'
pub fn gen() -> String {
    format!("pub const KEYS: &[&str] = &[{}];\n", 1)
}
pub const USAGE: &str = "usage:
  app run [--fast] [--slow] [--name NAME] [--port PORT] [--host HOST] [--key KEY]
  app stop [--now]";
RS
"$CHECK" "$T" >/dev/null 2>&1 || { "$CHECK" "$T" || true; fail "generated code or a usage text was refused"; }
ok; restore
printf '<p>This sentence on the page is far too long because it goes on and on\nabout the box and the page and the cable and the screen.</p>\n' >> crates/app/web/index.html
expect long crates/app/web/index.html; restore

# A | in `code` or escaped (\|) does not end a table cell.
printf '| Call | Answer |\n|---|---|\n| `GET /x` | The state: `{state: "on"\\|"off"\\|"unknown", actions: [a, b, c], list: [Text], can_edit, mac, list, of, many, more, fields, here, and, there, too}`. |\n' >> README.md
"$CHECK" "$T" >/dev/null 2>&1 || { "$CHECK" "$T" || true; fail "a | in code split a table cell"; }
ok; restore

# A log line with "name: {value};" is text, not CSS (CSS has two or more
# property: value; pairs).
sed -i '1i pub fn w(e: \&str) { eprintln!("hotspot password not stored ({e:#}); the helper makes one"); }' crates/app/src/lib.rs
expect semi crates/app/src/lib.rs; restore

# YAML front matter is data, not a paragraph.
printf -- '---\nname: x\ncolors:\n  a: "#fff"\n  b: "#000"\n  c: "#111"\n  d: "#222"\n  e: "#333"\n  f: "#444"\n  g: "#555"\n---\n\n# Design\n\nThe page is plain.\n' > docs/DESIGN.md
git add docs/DESIGN.md
"$CHECK" "$T" >/dev/null 2>&1 || { "$CHECK" "$T" || true; fail "front matter was read as a paragraph"; }
ok; git rm -qf docs/DESIGN.md; restore

# Only the files named are checked.
printf '\nThe box is ready; open the page.\n' >> README.md
"$CHECK" "$T" crates/app >/dev/null 2>&1 || fail "a path filter still checked README.md"
ok; restore

echo "check-ste: $n cases"
