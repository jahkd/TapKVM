#!/usr/bin/env bash
# shellcheck disable=SC2016  # the Python program and the Markdown backticks are literal on purpose
# The docs say only what is there (D142). Over every tracked Markdown file:
#   1. relative links point at files that exist, and #anchors at headings in them;
#   2. repository paths named in code (`scripts/x.sh`, `docs/X.md`, a command's
#      first word in a code block) exist; a line marked <!-- history --> may
#      name a file that was removed later;
#   3. no build path from before the dist/ layout of scripts/lib/dist.sh
#      (dist/<target>/, dist/packages/, dist/macos/, a -gui folder);
#   4. in docs/*.md (not the records DECISIONS, EXTERNAL-AUDIT, PLAN),
#      README.md and AGENTS.md, every --flag written after a
#      `scripts/<name>.sh` command in code is one the script parses (in its own
#      code, a script it sources, or the script a wrapper execs) and is listed
#      in its --help; a script given flags in the docs must have a --help,
#      which is run to read the list (scripts/dev.sh and scripts/dev-server.sh
#      hand their arguments to another program, so those flags are not theirs;
#      nor are flags after `--`);
#   5. "version **X.Y.Z**" in README.md and "release X.Y.Z" in docs/HANDOVER.md
#      equal the workspace version in Cargo.toml; a line marked
#      <!-- history --> is left alone;
#   6. facts about the code, in the same files as 4 (D152): "edition YYYY"
#      equals the edition in Cargo.toml, "Rust X.Y.Z" the channel pinned in
#      rust-toolchain.toml, a "D1–Dn" range (or D1-Dn) ends at the newest
#      "## Dn" in docs/DECISIONS.md, and the README's line
#      "crates/tapkvm-server    server: a | b | …" lists exactly the commands
#      of enum Cmd in crates/tapkvm-server/src/lib.rs (kebab-case);
#   7. wording: outside history (the changelogs only under
#      [Unreleased]), no filler ("seamless", "robust", "simply", "leverage", the
#      list of src/tests/help_text.rs) and no em dash in running text. Headings,
#      code, `quoted` and "quoted" words, a lone "—" table cell (none), quotes
#      (> lines) and diagrams are left alone.
#   8. the same wording in the code people read: comments and string literals
#      in Rust, TypeScript, Kotlin, shell and HTML (the admin page, the clients,
#      the messages of the scripts); code itself is left alone.
#   9. no remark about the test state ("untested", "unverified", "not tested",
#      "never tested", "to be tested"), also with emphasis or up to two words
#      in between. docs/TESTING.md has the one table of what was tested on
#      real devices. Not checked: that file, the records (docs/DECISIONS.md,
#      docs/devlog/, docs/EXTERNAL-AUDIT*), released changelog sections, the
#      name [Unreleased], code, `quoted` and "quoted" words. Text in > lines
#      is checked, because GitHub notes use it.
# History is left as it was written: the changelogs and docs/devlog/ get only the
# link check, docs/DECISIONS.md (a record of what was decided, old paths
# included) is spared check 3. The vendored crates under third_party/ (their folders) are not
# ours to edit and are skipped.
#   scripts/lib/check-docs.sh [ROOT]      ROOT: a git checkout (default: this one)
set -euo pipefail
ROOT="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
cd "$ROOT"
git ls-files -z '*.md' | python3 -I -c '
import os, re, subprocess, sys, unicodedata

files = [f for f in sys.stdin.read().split("\0") if f and not re.match(r"third_party/[^/]+/", f)]
CHANGELOGS = ("CHANGELOG.md", "CHANGELOG-server.md", "CHANGELOG-client.md")
HISTORY = lambda f: f in CHANGELOGS or f.startswith("docs/devlog/")
REPO_DIRS = r"(?:scripts|docs|crates|packaging|deploy|boards|distros|xtask|docker|firmware|fuzz|third_party|\.github)"
PATH = re.compile(r"(?<![\w./~-])(" + REPO_DIRS + r"/[A-Za-z0-9_.@+/-]*[A-Za-z0-9_/])")
OLD_DIST = re.compile(
    r"dist/(?:packages|macos)\b|dist/(?:dev/)?<target>|dist/\*/|dist/(?:dev/)?[a-z0-9_]+-(?:unknown|pc)-[a-z0-9_-]*[a-z0-9_]|dist/[^\s`)]*-gui\b")
LINK = re.compile(r"(?<!\!)\[(?:[^\]\[]|\[[^\]]*\])*\]\(\s*<?([^)\s>]+)>?(?:\s+\"[^\"]*\")?\s*\)|!\[[^\]]*\]\(\s*([^)\s]+)")

def slug(heading):
    # GitHub: lower case, drop punctuation other than "-" and "_", spaces to "-".
    h = re.sub(r"`|\*\*|__", "", heading.strip()).lower()
    h = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", h)
    out = []
    for ch in h:
        if ch.isalnum() or ch in "-_":
            out.append(ch)
        elif ch == " ":
            out.append("-")
        elif unicodedata.category(ch).startswith(("L", "N")):
            out.append(ch)
    return "".join(out)

anchors_cache = {}
def anchors(path):
    if path not in anchors_cache:
        seen, found = {}, set()
        fence = False
        for line in open(path, encoding="utf-8"):
            if line.lstrip().startswith(("```", "~~~")):
                fence = not fence
                continue
            m = None if fence else re.match(r"#{1,6}\s+(.*?)\s*#*\s*$", line)
            if m:
                s = slug(m.group(1))
                n = seen.get(s, 0); seen[s] = n + 1
                found.add(s if n == 0 else f"{s}-{n}")
            for a in re.findall(r"<a\s+(?:name|id)=\"([^\"]+)\"", line):
                found.add(a)
        anchors_cache[path] = found
    return anchors_cache[path]

def placeholder(p, after):
    # <id>, *, {a,b}, YYYY-MM-DD, NN-step.sh, X.Y.Z, or one of those right after the path.
    return (any(c in p for c in "<>*…{}$") or re.search(r"\b(?:YYYY|MM|DD|NN|X\.Y\.Z)\b", p)
            or re.match(r"[-.]?[<*{$…\[]", after))

bad = []
for f in files:
    text = open(f, encoding="utf-8").read()
    base = os.path.dirname(f)
    fence = False
    for n, line in enumerate(text.split("\n"), 1):
        where = f"{f}:{n}"
        if line.lstrip().startswith(("```", "~~~")):
            fence = not fence
            continue
        # The parts of the line that are code: all of it in a fence, else `spans`.
        code = [line] if fence else re.findall(r"`+([^`]+)`+", line)
        prose = "" if fence else re.sub(r"`+[^`]+`+", "", line)
        # 1. links (prose only: a link in code is text)
        for m in LINK.finditer(prose):
            target = m.group(1) or m.group(2)
            if re.match(r"[a-z][a-z0-9+.-]*:", target) or target.startswith("//"):
                continue
            path, _, frag = target.partition("#")
            dest = os.path.normpath(os.path.join(base, path)) if path else f
            if path and not os.path.exists(dest):
                bad.append(f"{where}: link to {target}: {dest} does not exist"); continue
            if frag and dest.endswith(".md") and os.path.isfile(dest) and frag not in anchors(dest):
                bad.append(f"{where}: link to {target}: no heading #{frag} in {dest}")
        if HISTORY(f) or "<!-- history -->" in line:
            continue
        # 2. paths named in code
        for c in code:
            for m in PATH.finditer(c):
                p = m.group(1).rstrip("/")
                if placeholder(p, c[m.end():]) or re.search(r":\d+$", p):
                    continue
                if not os.path.exists(p):
                    bad.append(f"{where}: names {p}, which does not exist")
        # 3. the old dist/ paths
        if f != "docs/DECISIONS.md":
            for m in OLD_DIST.finditer(line):
                bad.append(f"{where}: old build path {m.group(0)} (now dist/prod|dev/bin/<platform>/, scripts/lib/dist.sh)")

# 4. flags after a scripts/<name>.sh command
RECORD = ("docs/DECISIONS.md", "docs/EXTERNAL-AUDIT.md")   # what was decided then
FLAG_DOC = lambda f: f in ("README.md", "AGENTS.md") or (re.fullmatch(r"docs/[^/]+\.md", f) and f not in RECORD)
# dev.sh runs the command it is given; dev-server.sh passes extra arguments to `tapkvm-server serve`.
RUNS_A_COMMAND = {"scripts/dev.sh", "scripts/dev-server.sh"}
SCRIPT = re.compile(r"(?<![\w./~-])(scripts/[\w./-]+\.sh)\b")
FLAG = re.compile(r"(?<![\w-])--[a-z][a-z0-9-]*")

def code_of(path):
    out = []
    for line in open(path, encoding="utf-8", errors="replace"):
        if line.lstrip().startswith("#"):
            continue
        out.append(re.sub(r"\s#\s.*$", "", line))
    return "".join(out)

def resolve(script):
    # A wrapper that only execs another script: the flags are those of the other script.
    m = re.search(r"exec\s+\"\$\(dirname \"\$\{?(?:BASH_SOURCE\[0\]|0)\}?\"\)/([\w./-]+\.sh)\" \"\$@\"", code_of(script))
    if m:
        target = os.path.normpath(os.path.join(os.path.dirname(script), m.group(1)))
        if os.path.isfile(target):
            return resolve(target)
    return script

accepts_cache, help_cache = {}, {}
def accepts(script):
    if script not in accepts_cache:
        code = code_of(script)
        flags = set(FLAG.findall(code))
        for src in re.findall(r"(?:^|[\s;])(?:source|\.)\s+\"?(?:\$ROOT/|\$\{ROOT\}/)?(scripts/[\w./-]+\.sh)\"?", code, re.M):
            if os.path.isfile(src) and src != script:
                flags |= accepts(src)
        accepts_cache[script] = flags
    return accepts_cache[script]

def help_text(script):
    # None: the script has no --help (it would run, so it is not called).
    if script not in help_cache:
        text = None
        if re.search(r"--help[|)\"]", code_of(script)):
            try:
                r = subprocess.run(["bash", script, "--help"], stdin=subprocess.DEVNULL,
                                   capture_output=True, text=True, timeout=30)
                text = r.stdout + r.stderr if r.returncode == 0 else ""
            except subprocess.TimeoutExpired:
                text = ""
        help_cache[script] = text
    return help_cache[script]

def flags_after(segment):
    # (script, [flags]) for each scripts/<name>.sh command in a piece of code.
    found = list(SCRIPT.finditer(segment))
    for i, m in enumerate(found):
        rest = segment[m.end(): found[i + 1].start() if i + 1 < len(found) else len(segment)]
        rest = re.split(r"\s#|;|&&|\|\||\||(?:^|\s)--(?=\s|$)", rest)[0]
        yield m.group(1), [t.split("=")[0] for t in FLAG.findall(rest)]

for f in files:
    if not FLAG_DOC(f):
        continue
    fence = False
    for n, line in enumerate(open(f, encoding="utf-8").read().split("\n"), 1):
        if line.lstrip().startswith(("```", "~~~")):
            fence = not fence
            continue
        for c in ([line] if fence else re.findall(r"`+([^`]+)`+", line)):
            for name, flags in flags_after(c):
                if not flags or name in RUNS_A_COMMAND or not os.path.isfile(name):
                    continue
                script = resolve(name)
                text = help_text(script)
                if text is None:
                    bad.append(f"{f}:{n}: {name} {flags[0]}: {script} has no --help")
                    continue
                for flag in flags:
                    if flag not in accepts(script):
                        bad.append(f"{f}:{n}: {name} {flag}: {script} does not accept {flag}")
                    elif not re.search(r"(?<![\w-])" + re.escape(flag) + r"(?![\w-])", text):
                        bad.append(f"{f}:{n}: {name} {flag}: not listed in {script} --help")

# 5. the version in prose: each part has its own (D190)
def part_version(path):
    m = re.search(r"^\[package\][^\[]*?^version\s*=\s*\"([^\"]+)\"", open(path).read(), re.M | re.S) if os.path.isfile(path) else None
    return m.group(1) if m else None
for part in ("server", "client"):
    version = part_version(f"crates/tapkvm-{part}/Cargo.toml")
    for f, pat in (("README.md", rf"\b{part}s? \*\*(\d+\.\d+\.\d+)\*\*"), ("docs/HANDOVER.md", rf"\b{part} release (\d+\.\d+\.\d+)\b")):
        if not version or f not in files:
            continue
        for n, line in enumerate(open(f, encoding="utf-8").read().split("\n"), 1):
            if "<!-- history -->" in line:
                continue
            for v in re.findall(pat, line, re.I):
                if v != version:
                    bad.append(f"{f}:{n}: says {part} {v}, it is {version} (scripts/lib/version.sh {part}; mark old text <!-- history -->)")
            for v in re.findall(r"\bversion \*\*(\d+\.\d+\.\d+)\*\*", line, re.I) if part == "server" and f == "README.md" else []:
                bad.append(f"{f}:{n}: version **{v}** names no part: say server **{v}** or clients **{v}**")

# 6. facts about the code (D152)
CURRENT = lambda f: f in ("README.md", "AGENTS.md") or (f.startswith("docs/") and "/" not in f[5:]
                                                    and f not in ("docs/DECISIONS.md", "docs/EXTERNAL-AUDIT.md"))
ws = open("Cargo.toml").read() if os.path.isfile("Cargo.toml") else ""
m = re.search(r"^\[workspace\.package\][^\[]*?^edition\s*=\s*\"(\d{4})\"", ws, re.M | re.S)
edition = m.group(1) if m else None
tc = open("rust-toolchain.toml").read() if os.path.isfile("rust-toolchain.toml") else ""
m = re.search(r"^channel\s*=\s*\"(\d+\.\d+\.\d+)\"", tc, re.M)
rust = m.group(1) if m else None
dec = open("docs/DECISIONS.md", encoding="utf-8").read() if os.path.isfile("docs/DECISIONS.md") else ""
newest = max((int(x) for x in re.findall(r"^## D(\d+)\b", dec, re.M)), default=None)
for f in files:
    if not CURRENT(f):
        continue
    for n, line in enumerate(open(f, encoding="utf-8").read().split("\n"), 1):
        if "<!-- history -->" in line:
            continue
        for e in re.findall(r"\bedition (\d{4})\b", line, re.I):
            if edition and e != edition:
                bad.append(f"{f}:{n}: says edition {e}, Cargo.toml has {edition} (rustc --edition lists the editions there are)")
        for v in re.findall(r"\bRust (\d+\.\d+\.\d+)\b", line):
            if rust and v != rust:
                bad.append(f"{f}:{n}: says Rust {v}, rust-toolchain.toml pins {rust}")
        for sep, r in re.findall(r"\bD1\s*([–-])\s*D(\d+)\b", line):
            if newest and int(r) != newest:
                bad.append(f"{f}:{n}: says D1{sep}D{r}, docs/DECISIONS.md goes to D{newest}")
cmd_src = "crates/tapkvm-server/src/lib.rs"
if "README.md" in files and os.path.isfile(cmd_src):
    m = re.search(r"^(?:pub )?enum Cmd \{\n(.*?)^\}", open(cmd_src, encoding="utf-8").read(), re.M | re.S)
    have = [re.sub(r"(?<!^)(?=[A-Z])", "-", v).lower() for v in re.findall(r"^    ([A-Z]\w*)\b", m.group(1), re.M)] if m else []
    for n, line in enumerate(open("README.md", encoding="utf-8").read().split("\n"), 1):
        m = re.match(r"crates/tapkvm-server\s+server:\s*(.*)$", line)
        if not m or not have:
            continue
        listed = [w.strip() for w in m.group(1).split("|") if w.strip()]
        for c in have:
            if c not in listed:
                bad.append(f"README.md:{n}: the commands of the server: leaves out {c} ({cmd_src}, enum Cmd)")
        for c in listed:
            if c not in have:
                bad.append(f"README.md:{n}: the commands of the server: names {c}, which tapkvm-server does not have")

# 7. wording
FILLER = ["seamlessly", "seamless", "robust", "ensure", "ensures", "leverage", "comprehensive", "effortlessly",
          "powerful", "simply", "easily", "streamline", "empower", "please note", "note that", "in order to",
          "utilize", "state-of-the-art", "cutting-edge", "very serious"]
FILLER_RE = re.compile(r"(?<![\w-])(" + "|".join(re.escape(w) for w in FILLER) + r")(?![\w-])", re.I)
for f in files:
    if f.startswith("docs/devlog/"):
        continue
    text = open(f, encoding="utf-8").read().split("\n")
    fence, unreleased = False, False
    for n, line in enumerate(text, 1):
        if line.lstrip().startswith("```"):
            fence = not fence
            continue
        if f in CHANGELOGS:
            if line.startswith("## "):
                unreleased = line.startswith("## [Unreleased]")
            if not unreleased:
                continue
        if fence or re.match(r"\s*#{1,6} ", line) or line.lstrip().startswith(">") or re.search(r"[│┃┌└├─]", line):
            continue
        prose = re.sub(r"`[^`]*`|\"[^\"]*\"|\u201c[^\u201d]*\u201d|<!--.*?-->", "", line)
        prose = re.sub(r"\|\s*—\s*(?=\||;)", "|", prose)
        m = FILLER_RE.search(prose)
        if m:
            bad.append(f"{f}:{n}: filler \"{m.group(1)}\": say what happens instead")
        if "—" in prose:
            bad.append(f"{f}:{n}: an em dash in running text: use a colon, a comma or brackets")

# 8. the same wording in the code people read: comments and string literals in
#    Rust, TypeScript, Kotlin, shell and the HTML pages (the admin page, the
#    clients, the messages of the scripts). Code itself (ensure! of anyhow, names) is
#    left alone, as are `quoted` words and this check and its tests.
import subprocess
SRC_SKIP = ("third_party/", "fuzz/corpus", "scripts/lib/check-docs.sh", "scripts/lib/test-docs.sh",
            "scripts/lib/check-ste.sh", "scripts/lib/test-ste.sh",  # their word lists name the words
            "crates/tapkvm-server/src/tests/help_text.rs")
srcs = [f for f in subprocess.run(["git", "ls-files", "-z", "*.rs", "*.js", "*.kt", "*.kts", "*.sh", "*.html", "*.vue", "*.ts"],
                                  capture_output=True, text=True).stdout.split("\0")
        if f and not f.startswith(SRC_SKIP) and not f.endswith((".min.js", ".test.ts")) and not f.startswith("crates/tapkvm-server/web/") and "/lib/" not in f.replace("scripts/lib/", "")]
STR_RE = re.compile(r"\"((?:[^\"\\]|\\.)*)\"")
def prose_of(f, line):
    if f.endswith((".html", ".vue")):
        t = re.sub(r"<script.*?</script>|<style.*?</style>", "", line)
        return re.sub(r"<[^>]*>", " ", t)
    out = []
    if f.endswith(".sh"):
        m = re.search(r"(?:^|\s)#(?!!)(.*)$", line)
        if m:
            out.append(m.group(1))
    else:
        m = re.search(r"//(.*)$", line)
        if m:
            out.append(m.group(1))
        m = re.match(r"\s*\*\s?(.*)$", line)
        if m:
            out.append(m.group(1))
    out += STR_RE.findall(line)
    return " ".join(out)
for f in srcs:
    try:
        text = open(f, encoding="utf-8").read().split("\n")
    except (UnicodeDecodeError, FileNotFoundError):
        continue
    for n, line in enumerate(text, 1):
        prose = re.sub(r"`[^`]*`", "", prose_of(f, line))
        # A lone "\u2014" table cell (none), and a decision heading made by code.
        prose = re.sub(r"\|\s*\u2014\s*(?=\|)|##[^\n]*", "", prose)
        m = FILLER_RE.search(prose)
        if m:
            bad.append(f"{f}:{n}: filler \"{m.group(1)}\": say what happens instead")
        if "\u2014" in prose and not re.fullmatch(r"\s*\u2014\s*", prose):
            bad.append(f"{f}:{n}: an em dash in a comment or message: use a colon, a comma or brackets")

# 9. remarks about the test state: docs/TESTING.md is the only place for them
STATE_RE = re.compile(r"(?<![\w-])(untested|unverified|unreleased|may not work|to be (?:tested|verified)"
                      r"|(?:not|never|nobody|no one|\w+n[\x27\u2019]t)(?:[ -]\w+){0,2}[ -](?:tested|verified|tried))(?![\w-])", re.I)
def state_text(line):
    # What a person reads: no code, quoted words, comments or link targets, and no
    # Markdown marks between the words. A digit before the mark makes it inches (5").
    line = re.sub(r"`[^`]*`|(?<!\d)\"[^\"]*\"|\u201c[^\u201d]*\u201d|<!--.*?-->|\[Unreleased\]|(?<=\])\([^)]*\)", "", line)
    line = re.sub(r"^\s*(?:>\s*)+|[*\[\]()]|(?<!\w)_+|_+(?!\w)", "", line)
    return re.sub(r"\s+", " ", line).strip()
STATE_SKIP = ("docs/TESTING.md", "docs/DECISIONS.md", "docs/devlog/", "docs/EXTERNAL-AUDIT")
for f in files:
    if f.startswith(STATE_SKIP):
        continue
    fence, skip, prose = False, f in CHANGELOGS, []
    for line in open(f, encoding="utf-8").read().split("\n"):
        if line.lstrip().startswith(("```", "~~~")):
            fence = not fence
            prose.append("")
            continue
        if f in CHANGELOGS and line.startswith("## "):
            skip = not line.startswith("## [Unreleased]")
        prose.append("" if fence or skip else state_text(line))
    for n, line in enumerate(prose, 1):
        # The words can be on two lines: a match counts for the line where it starts.
        both = line + " " + prose[n] if n < len(prose) else line
        for m in STATE_RE.finditer(both):
            if m.start() < len(line):
                bad.append(f"{f}:{n}: \"{m.group(1)}\": say what the part does and which hardware it needs. The state of tests is in docs/TESTING.md, \"What was tested on real devices\"")

for b in bad:
    print(b)
print(f"docs: {len(files)} files, {len(bad)} problems", file=sys.stderr)
sys.exit(1 if bad else 0)
'
