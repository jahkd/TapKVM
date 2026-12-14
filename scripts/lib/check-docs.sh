#!/usr/bin/env bash
# shellcheck disable=SC2016  # the Python program and the Markdown backticks are literal on purpose
# The docs say only what is there (D142). Over every tracked Markdown file:
#   1. relative links point at files that exist, and #anchors at headings in them;
#   2. repository paths named in code (`scripts/x.sh`, `docs/X.md`, a command's
#      first word in a code block) exist;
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
#      <!-- history --> is left alone.
# History is left as it was written: CHANGELOG.md and docs/devlog/ get only the
# link check, docs/DECISIONS.md (a record of what was decided, old paths
# included) is spared check 3. The vendored third_party/ironrdp-* files are not
# ours to edit and are skipped.
#   scripts/lib/check-docs.sh [ROOT]      ROOT: a git checkout (default: this one)
set -euo pipefail
ROOT="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
cd "$ROOT"
git ls-files -z '*.md' | python3 -I -c '
import os, re, subprocess, sys, unicodedata

files = [f for f in sys.stdin.read().split("\0") if f and not re.match(r"third_party/ironrdp-", f)]
HISTORY = lambda f: f == "CHANGELOG.md" or f.startswith("docs/devlog/")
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
        if HISTORY(f):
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
RECORD = ("docs/DECISIONS.md", "docs/EXTERNAL-AUDIT.md", "docs/PLAN.md")   # what was decided or planned then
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

# 5. the version in prose
if os.path.isfile("Cargo.toml"):
    m = re.search(r"^\[workspace\.package\][^\[]*?^version\s*=\s*\"([^\"]+)\"", open("Cargo.toml").read(), re.M | re.S)
    version = m.group(1) if m else None
    for f, pat in (("README.md", r"version \*\*(\d+\.\d+\.\d+)\*\*"), ("docs/HANDOVER.md", r"\brelease (\d+\.\d+\.\d+)\b")):
        if not version or f not in files:
            continue
        for n, line in enumerate(open(f, encoding="utf-8").read().split("\n"), 1):
            if "<!-- history -->" in line:
                continue
            for v in re.findall(pat, line, re.I):
                if v != version:
                    bad.append(f"{f}:{n}: says {v}, the workspace version is {version} (Cargo.toml; mark old text <!-- history -->)")

for b in bad:
    print(b)
print(f"docs: {len(files)} files, {len(bad)} problems", file=sys.stderr)
sys.exit(1 if bad else 0)
'
