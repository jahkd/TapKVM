#!/usr/bin/env bash
# The text people read follows the writing rules of ASD-STE100, Simplified
# Technical English (D165). This script checks the rules that a program can
# check. A person checks the other rules (one word for one meaning, the active
# voice, the condition before the instruction).
#
# The text that this script checks:
#   - the Markdown files, but not these records: docs/devlog/,
#     docs/DECISIONS.md, docs/EXTERNAL-AUDIT.md, the changelog
#     entries of released versions, and the vendored third_party/ folders;
#   - the strings of the programs (Rust, JavaScript, Kotlin and HTML in crates/,
#     android/ and xtask/): the admin page, the clients, the messages and the
#     logs. Tests, the built admin page (web/) and strings that are code
#     (SQL, CSS, shell) are not checked.
#
# The rules:
#   long     A sentence has a maximum of 25 words. A numbered step has a
#            maximum of 20 words. Text in `code` or (brackets) counts as one
#            word, and a hyphenated word is one word.
#   para     A paragraph in a document has a maximum of 6 sentences.
#            YAML front matter at the top of a document is not text.
#   semi     No semicolons. Write two sentences, or use a comma or a list.
#   contr    No contractions (don't, it's). Write the full words.
#   ing      A heading does not start with an -ing word ("Installing").
#   word     Use the STE word: "start", not "begin" (the list is WORDS).
# Quoted text ("..." in a document, `code`) is not checked for semi, contr and
# word: it shows what a program prints or what a person types.
#
#   scripts/lib/check-ste.sh [ROOT] [PATH...]   PATH: check only these files
set -euo pipefail
ROOT="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
shift || true
cd "$ROOT"
exec python3 -I - "$@" <<'PY'
import html, re, subprocess, sys

only = sys.argv[1:]
WORDS = {"begin": "start", "begins": "starts", "began": "started", "beginning": "start",
         "commence": "start", "initiate": "start", "utilize": "use", "utilise": "use",
         "prior to": "before", "in order to": "to", "approximately": "about",
         "terminate": "stop", "sufficient": "enough", "however": "but", "whilst": "while",
         "via": "through", "obtain": "get", "require": "need", "requires": "needs"}
WORD_RE = re.compile(r"(?<![\w-])(" + "|".join(re.escape(w) for w in sorted(WORDS, key=len, reverse=True)) + r")(?![\w-])", re.I)
CONTR_RE = re.compile(r"\b[A-Za-z]+(?:n't|'ll|'re|'ve|'d)\b|\b(?:it's|that's|there's|here's|what's|let's|I'm)\b", re.I)
ING_OK = {"string", "strings", "thing", "things", "ring", "spring", "warning", "warnings", "setting", "settings", "ping", "during"}
CHANGELOGS = ("CHANGELOG.md", "CHANGELOG-server.md", "CHANGELOG-client.md")
RECORDS = ("docs/devlog/", "docs/DECISIONS.md", "docs/EXTERNAL-AUDIT.md", "third_party/")
bad = []

def wanted(f):
    return not only or any(f == p or f.startswith(p.rstrip("/") + "/") for p in only)

def count(s):
    s = re.sub(r"`[^`]*`", " X ", s)
    s = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", s)
    s = re.sub(r"\([^()]*\)", " X ", s)
    s = re.sub(r"https?://\S+", " X ", s)
    return len([w for w in s.split() if re.search(r"[A-Za-z0-9{]", w)])

def sentences(s):
    s = re.sub(r"`[^`]*`", "`X`", s)
    s = re.sub(r"\([^()]*\)", lambda m: m.group(0).replace(".", "\u2024"), s)
    s = re.sub(r"\b(e\.g|i\.e|etc|vs|No)\.", lambda m: m.group(0).replace(".", "\u2024"), s)
    return [p for p in re.split(r"(?<=[.!?:])\s+(?=[A-Z0-9`*\"(\[])", s.strip()) if p.strip()]

def words_rules(f, n, prose):
    if ";" in prose:
        bad.append(f"{f}:{n}: semi: a semicolon; write two sentences, or use a comma or a list")
    m = CONTR_RE.search(prose)
    if m:
        bad.append(f"{f}:{n}: contr: \"{m.group(0)}\": write the full words")
    m = WORD_RE.search(prose)
    if m:
        bad.append(f"{f}:{n}: word: \"{m.group(1)}\": use \"{WORDS[m.group(1).lower()]}\"")

def length_rule(f, n, text, limit):
    for s in sentences(text):
        c = count(s)
        if c > limit:
            bad.append(f"{f}:{n}: long: {c} words (the maximum is {limit}): \"{s[:60]}...\"")

# --- documents ---------------------------------------------------------------
md = [f for f in subprocess.run(["git", "ls-files", "*.md"], capture_output=True, text=True).stdout.split()
      if not f.startswith(RECORDS) and wanted(f)]
for f in md:
    lines = open(f, encoding="utf-8").read().split("\n")
    fence, live = False, f not in CHANGELOGS
    para, start, limit, lone = [], 0, 25, False

    def flush():
        global para
        if para:
            text = " ".join(para)
            length_rule(f, start, text, limit)
            if not lone and len(sentences(text)) > 6:
                bad.append(f"{f}:{start}: para: {len(sentences(text))} sentences (the maximum is 6)")
            words_rules(f, start, re.sub(r"`[^`]*`|\"[^\"]*\"|\u201c[^\u201d]*\u201d|<!--.*?-->", "", text))
        para = []

    # YAML front matter (--- ... --- at the top) is data, not text.
    if lines and lines[0].strip() == "---" and "---" in [l.strip() for l in lines[1:]]:
        end = [l.strip() for l in lines[1:]].index("---") + 2
        lines = [""] * end + lines[end:]
    for n, line in enumerate(lines, 1):
        if f in CHANGELOGS and line.startswith("## "):
            flush()
            live = line.startswith("## [Unreleased]")
            continue
        if not live:
            continue
        if line.lstrip().startswith("```"):
            flush(); fence = not fence; continue
        if fence:
            continue
        h = re.match(r"\s*#{1,6}\s+(.*)", line)
        if h:
            flush()
            w = re.match(r"[A-Za-z]+", h.group(1))
            if w and w.group(0).lower().endswith("ing") and w.group(0).lower() not in ING_OK:
                bad.append(f"{f}:{n}: ing: the heading starts with \"{w.group(0)}\": use a noun or a command")
            continue
        s = line.strip()
        if not s or s.startswith((">", "<!--")) or re.match(r"\|?\s*:?-{3,}", s) or re.search(r"[│┃┌└├─]", s):
            flush(); continue
        if s.startswith("|"):
            flush()
            # A cell ends at a | that is not escaped (\|) and not in `code`.
            cells, cur, code, k = [], "", False, 0
            body = s.strip()[1:-1] if s.strip().endswith("|") else s.strip()[1:]
            while k < len(body):
                ch = body[k]
                if ch == "\\" and body[k + 1:k + 2] == "|":
                    cur += "|"; k += 2; continue
                if ch == "`":
                    code = not code
                if ch == "|" and not code:
                    cells.append(cur); cur = ""
                else:
                    cur += ch
                k += 1
            cells.append(cur)
            for cell in cells:
                para, start, limit, lone = [cell], n, 25, True
                flush()
            continue
        m = re.match(r"(\d+[.)]|[-*+])\s+(.*)", s)
        if m:
            flush()
            para, start, lone = [m.group(2)], n, True
            limit = 20 if m.group(1)[0].isdigit() else 25
            continue
        if not para:
            start, limit, lone = n, (limit if line.startswith("  ") and lone else 25), (line.startswith("  ") and lone)
        para.append(s)
    flush()

# --- the strings of the programs ---------------------------------------------
def rust_strings(t):
    out, i, n, line = [], 0, len(t), 1
    while i < n:
        c = t[i]
        if c == "\n":
            line += 1; i += 1; continue
        if t.startswith("//", i):
            j = t.find("\n", i); i = n if j < 0 else j; continue
        if t.startswith("/*", i):
            j = t.find("*/", i + 2); line += t[i:j].count("\n"); i = n if j < 0 else j + 2; continue
        if c in "rb" and (i == 0 or not (t[i - 1].isalnum() or t[i - 1] == "_")):
            m = re.match(r"b?r(#*)\"", t[i:i + 40])
            if m:
                end = '"' + m.group(1); j = t.find(end, i + m.end())
                s = t[i + m.end():j]; out.append((line, s)); line += s.count("\n"); i = j + len(end); continue
        if c == "'":
            m = re.match(r"'(\\.|\\u\{[0-9a-fA-F]+\}|[^\\'])'", t[i:i + 12])
            i += m.end() if m else 1
            continue
        if c == '"':
            j, buf = i + 1, []
            while j < n and t[j] != '"':
                if t[j] == "\\":
                    if t[j + 1] == "\n":
                        j += 2
                        while j < n and t[j] in " \t\n":
                            j += 1
                        buf.append(" ")
                        continue
                    buf.append(t[j:j + 2]); j += 2; continue
                buf.append(t[j]); j += 1
            out.append((line, "".join(buf))); line += t[i:j].count("\n"); i = j + 1; continue
        i += 1
    return out

def js_strings(t):
    out, i, n, line, prev = [], 0, len(t), 1, ""
    while i < n:
        c = t[i]
        if c == "\n":
            line += 1; i += 1; continue
        if t.startswith("//", i):
            j = t.find("\n", i); i = n if j < 0 else j; continue
        if t.startswith("/*", i):
            j = t.find("*/", i + 2); line += t[i:j].count("\n"); i = n if j < 0 else j + 2; continue
        if c == "/" and prev in "(,=:[!&|?{};+-*%<>~^":
            j, cls = i + 1, False
            while j < n and (t[j] != "/" or cls) and t[j] != "\n":
                if t[j] == "\\":
                    j += 2; continue
                cls = True if t[j] == "[" else False if t[j] == "]" else cls
                j += 1
            i, prev = j + 1, "x"; continue
        if c in "\"'`":
            j, buf = i + 1, []
            while j < n and t[j] != c:
                if t[j] == "\\":
                    buf.append(t[j:j + 2]); j += 2; continue
                if c == "`" and t.startswith("${", j):
                    d, j = 1, j + 2
                    while j < n and d:
                        d += {"{": 1, "}": -1}.get(t[j], 0); j += 1
                    buf.append(" X "); continue
                buf.append(t[j]); j += 1
            out.append((line, "".join(buf))); line += t[i:j].count("\n"); i, prev = j + 1, "s"; continue
        if not c.isspace():
            prev = c
        i += 1
    return out

def kotlin_strings(t):
    out, i, n, line = [], 0, len(t), 1
    while i < n:
        c = t[i]
        if c == "\n":
            line += 1; i += 1; continue
        if t.startswith("//", i):
            j = t.find("\n", i); i = n if j < 0 else j; continue
        if t.startswith("/*", i):
            j = t.find("*/", i + 2); line += t[i:j].count("\n"); i = n if j < 0 else j + 2; continue
        if c == "'":
            j = t.find("'", i + 2 if t[i + 1:i + 2] == "\\" else i + 1); i = n if j < 0 else j + 1; continue
        if c == '"':
            raw = t.startswith('"""', i)
            end, j, buf = ('"""' if raw else '"'), i + (3 if raw else 1), []
            while j < n and not t.startswith(end, j):
                if not raw and t[j] == "\\":
                    buf.append(t[j:j + 2]); j += 2; continue
                if t.startswith("${", j):
                    d, j = 1, j + 2
                    while j < n and d:
                        d += {"{": 1, "}": -1}.get(t[j], 0); j += 1
                    buf.append(" X "); continue
                if t[j] == "$" and j + 1 < n and (t[j + 1].isalpha() or t[j + 1] == "_"):
                    j += 1
                    while j < n and (t[j].isalnum() or t[j] == "_"):
                        j += 1
                    buf.append("X"); continue
                buf.append(t[j]); j += 1
            out.append((line, "".join(buf))); line += t[i:j].count("\n"); i = j + len(end); continue
        i += 1
    return out

# "\\(value)" is a value in Swift, also with strings and brackets inside. #"..."# is JSON or another code.
def swift_strings(t):
    out, i, n, line = [], 0, len(t), 1
    while i < n:
        c = t[i]
        if c == "\n":
            line += 1; i += 1; continue
        if t.startswith("//", i):
            j = t.find("\n", i); i = n if j < 0 else j; continue
        if t.startswith("/*", i):
            j = t.find("*/", i + 2); line += t[i:j].count("\n"); i = n if j < 0 else j + 2; continue
        if t.startswith('#"', i):
            j = t.find('"#', i + 2); line += t[i:j].count("\n"); i = n if j < 0 else j + 2; continue
        if c == '"':
            end = '"""' if t.startswith('"""', i) else '"'
            j, buf = i + len(end), []
            while j < n and not t.startswith(end, j):
                if t.startswith("\\(", j):
                    d, j, quoted = 1, j + 2, False
                    while j < n and d:
                        if t[j] == '"': quoted = not quoted
                        elif not quoted: d += {"(": 1, ")": -1}.get(t[j], 0)
                        j += 1
                    buf.append(" X "); continue
                if t[j] == "\\":
                    buf.append(t[j:j + 2]); j += 2; continue
                buf.append(t[j]); j += 1
            out.append((line, "".join(buf))); line += t[i:j].count("\n"); i = j + len(end); continue
        i += 1
    return out

def html_text(t):
    out, line = [], 1
    for part in re.split(r"(<script.*?</script>|<style.*?</style>|<[^>]*>)", t, flags=re.S):
        if not part.startswith("<"):
            out.append((line, part))
        else:
            for a in re.findall(r"\b(?:title|placeholder|aria-label|alt)=\"([^\"]*)\"", part):
                out.append((line, a))
        line += part.count("\n")
    return out

def vue_text(t):
    # The script, then the template: its text, plain attributes, and the strings in expressions.
    at = t.find("\n<template>") + 1 or len(t)
    out, line = js_strings(t[:at]), t.count("\n", 0, at) + 1
    inner = lambda code: [(line + n - 1, s) for n, s in js_strings(code)]
    for part in re.split(r"(<!--.*?-->|<(?:[^>\"]|\"[^\"]*\")*>|\{\{.*?\}\})", t[at:], flags=re.S):
        if part.startswith("{{"):
            out += inner(part[2:-2])
        elif not part.startswith("<"):
            out.append((line, part))
        elif not part.startswith("<!--"):
            for k, v in re.findall(r"\s([:@#\w.-]+)=\"([^\"]*)\"", part):
                if k[0] in ":@#" or k.startswith("v-"):
                    out += inner(v)
                elif k in ("title", "placeholder", "aria-label", "alt", "label"):
                    out.append((line, v))
        line += part.count("\n")
    return out

CODE_RE = re.compile(r"^\s*(SELECT|INSERT|UPDATE|DELETE|CREATE|PRAGMA|ALTER|WITH|DROP|BEGIN)\b|[a-z-]+:\s*[^;\s{}]+;\s*[a-z-]+:\s*[^;\s{}]+|"
                     r"\b(?:pub |const |static |let )[\w: &\[\]]*=|"
                     r"\bset -[eu]|&&|\|\||=>|\$\(|\bfn\b|^\s*[#.][\w-]+\s*\{|^[\w.-]+=|\bif \[|;\s*(then|do|fi|done)\b")
# Signs that a string with a semicolon is code, not text: an assignment, a
# variable, a 'quoted' word (CSP), a command-line flag, a redirection, a ;; of a
# shell case, or a snake_case name. A line with "ste: code" in a comment (or
# the line before it) marks a string as code where no sign shows it.
SIGNS_RE = re.compile(r";.*(=|\$|(^|\s)'[^'\s]+'|\s--?[A-Za-z]|>|;;|\b[a-z]+_[a-z_]+\b)|(=|\$|(^|\s)'[^'\s]+'|\s--?[A-Za-z]|>|\b[a-z]+_[a-z_]+\b).*;")
srcs = [f for f in subprocess.run(["git", "ls-files", "crates/*.rs", "android/*.rs", "xtask/*.rs", "crates/*.js",
                                    "crates/*.html", "android/*.kt", "ios/*.rs", "ios/*.swift", "portal/*.vue", "portal/*.ts", "portal/*.js",
                                    "portal/*.html"], capture_output=True, text=True).stdout.split()
        if wanted(f) and "/tests/" not in f and "tapkvm-server/web/" not in f and "/fuzz/" not in f
        and "/TapKVMTests/" not in f and "/src/test/" not in f and "/src/androidTest/" not in f and "/src/sharedTest/" not in f
        and not f.endswith(("_tests.rs", "/tests.rs", ".min.js", ".test.ts", ".config.ts", "/guards/templates.ts"))]
for f in srcs:
    t = open(f, encoding="utf-8").read()
    src_lines = t.split("\n")
    if f.endswith(".html"):
        found = html_text(t)
    elif f.endswith(".vue"):
        found = vue_text(t)
    elif f.endswith((".js", ".ts")):
        found = js_strings(t)
    elif f.endswith(".kt"):
        found = kotlin_strings(t)
    elif f.endswith(".swift"):
        found = swift_strings(t)
    else:
        # In Rust, the test modules at the end of a file are not checked.
        m = re.search(r"^#\[cfg\(test\)\]\s*\n(?:\s*#\[[^\n]*\]\s*\n)*\s*(?:pub(?:\([^)]*\))? )?mod \w+ \{", t, re.M)
        found = rust_strings(t[:m.start()] if m else t)
    for n, s in found:
        if CODE_RE.search(s) or SIGNS_RE.search(re.sub(r"\{[^{}]*\}", "", s)) or s.rstrip("\\n").rstrip().endswith(";") \
                or "ste: code" in "".join(src_lines[max(0, n - 2):n]):
            continue
        # Each line of a string with line breaks (a usage text, a list) is
        # checked as its own text.
        for part in ([s] if f.endswith(".html") else re.split(r"\n|\\n", s)):
            p = re.sub(r"<[^>]*>", " ", part)
            p = re.sub(r"\s+", " ", html.unescape(p.replace("\\t", " "))).strip()
            if len(p.split()) < 3 or not re.search(r"[a-z]{3}", p):
                continue
            length_rule(f, n, p, 25)
            words_rules(f, n, re.sub(r"`[^`]*`", "", p))

for b in bad:
    print(b)
print(f"ste: {len(md)} documents, {len(srcs)} program files, {len(bad)} problems", file=sys.stderr)
sys.exit(1 if bad else 0)
PY
