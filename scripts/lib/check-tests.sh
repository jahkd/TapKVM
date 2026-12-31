#!/usr/bin/env bash
# The tests do not become weaker: this tree against the last release.
#
#   scripts/lib/check-tests.sh [ROOT]
#
# The last release is the nearest tag server-v*, client-v* or v* before HEAD. A tag on HEAD
# itself does not count: it is the release that is made now, and it has the same tests.
# A release of both parts has two commits, "Release server X" and "Release client X", so then
# a tag on the commit below does not count either.
# The check reads the files as they are now, also what is not committed. It fails when:
#   removed   a test is gone: a Rust #[test] or #[tokio::test], a Kotlin @Test, or a stage of
#             scripts/check.sh. A Rust file that no `mod` line names does not count: the
#             compiler does not read it.
#   ignored   a test has a new #[ignore], #[cfg(...)], @Ignore or the like, also on its module
#             or class
#   fewer     a shell test (test-*.sh, tests/e2e/*.sh) has fewer lines that check something
#   limit     a limit is less strict: LIMITS below, and the `len() > N` in an assert of a test
# A test with another name or in another file passes when its body is the same. Spaces and
# comments do not count. The same goes for the lines of a shell test.
#
# Exceptions: scripts/lib/test-exceptions.txt, one for each line, as this check prints them:
#   removed crates/x/src/y.rs::tests::name | the reason
# An exception without a reason fails, and so does one that is not needed (any more).
#
# With no release to compare with (no tags, or a shallow clone), nothing is checked. The
# check says so. In CI (the variable CI is set) this is a failure.
# Needs git and python3, no network. Its test: scripts/lib/test-check-tests.sh.
set -euo pipefail
cd "${1:-$(dirname "$0")/../..}"
exec python3 -I - <<'PY'
import os, posixpath, re, subprocess, sys
from collections import Counter, defaultdict
from functools import lru_cache

EXCEPTIONS = "scripts/lib/test-exceptions.txt"
GATE = "scripts/check.sh"
STE = "scripts/lib/check-ste.sh"
SERVER_TESTS = "crates/tapkvm-server/src/tests/"
# name, file, pattern, what is weaker: a "lower" or a "higher" number, or a lower "count" of matches.
LIMITS = [
    ("coverage", GATE, r"--fail-under-lines (\d+)", "lower"),
    ("fuzz-seconds", ".github/workflows/ci.yml", r"-max_total_time=(\d+)", "lower"),
    ("license-confidence", "deny.toml", r"^confidence-threshold = ([\d.]+)", "lower"),
    ("ste-words", STE, r"\b(?:limit, lone = \[\], 0,|limit = 20 if .* else) (\d+)", "higher"),
    ("ste-words-step", STE, r"\blimit = (\d+) if", "higher"),
    ("ste-sentences", STE, r"len\(sentences\(text\)\) > (\d+)", "higher"),
    ("help-characters", "portal/src/guards/texts.test.ts", r"\bl\.text\.length > (\d+)", "higher"),
    ("details-characters", "portal/src/guards/texts.test.ts", r"\bd\.text\.length > (\d+)", "higher"),
] + [("warnings-" + posixpath.basename(f)[:-3], f, r"-D warnings", "count") for f in
     (GATE, "scripts/build-android.sh", "scripts/build-firmware.sh", "scripts/lib/check-windows.sh", "scripts/lib/check-macos.sh")]


def stop(msg, code=1):
    print("check-tests: " + msg, file=sys.stderr if code else sys.stdout)
    sys.exit(code)


def git(*args, data=None):
    r = subprocess.run(["git", *args], input=data, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if r.returncode:
        stop("git %s: %s" % (args[0], r.stderr.decode(errors="replace").strip()))
    return r.stdout


# --- the last release ---------------------------------------------------------
def last_release():
    tags = {}
    for l in git("for-each-ref", "--format=%(refname:short) %(objectname) %(*objectname)", "refs/tags").decode().splitlines():
        name, *ids = l.split()
        if re.fullmatch(r"(?:server-|client-)?v\d+\.\d+\.\d+", name):
            tags.setdefault(ids[-1], name)
    made = [re.match(r"Release (server|client) \d", s) for s in git("log", "-2", "--topo-order", "--format=%s", "HEAD").decode().splitlines()]
    both = len(made) == 2 and all(made) and made[0][1] != made[1][1]
    for c in git("rev-list", "--topo-order", "HEAD").decode().split()[2 if both else 1:]:
        if c in tags:
            return tags[c]
    why, fix = ("this is a shallow clone", "--unshallow --tags") if git("rev-parse", "--is-shallow-repository").strip() == b"true" else \
        ("no tag server-v*, client-v* or v* is before HEAD", "--tags")
    msg = "NOT CHECKED: %s, so there is no release to compare with. Get the history and the tags: git fetch %s" % (why, fix)
    stop(msg, 1 if os.environ.get("CI") else 0)


# --- the two trees ------------------------------------------------------------
def is_shell_test(f):
    return f.endswith(".sh") and (posixpath.basename(f).startswith("test-") or f.startswith("tests/e2e/"))


def wanted(f):
    if re.search(r"(^|/)(third_party|vendor)/", f):
        return False
    return f.endswith((".rs", ".kt", ".swift")) or is_shell_test(f) or f in {x[1] for x in LIMITS}


def tree_of(tag):
    names = [(m[2], m[1]) for m in (re.match(r"100\d+ blob (\w+)\t(.*)", l, re.S) for l in
             git("ls-tree", "-r", "-z", tag).decode().split("\0")) if m and wanted(m[2])]
    out, at, files = git("cat-file", "--batch", data="".join(i + "\n" for _, i in names).encode()), 0, {}
    for name, _ in names:
        end = out.index(b"\n", at)
        size = int(out[at:end].split()[-1])
        files[name] = out[end + 1:end + 1 + size].decode(errors="replace")
        at = end + size + 2
    return files


def tree_now():
    files = {}
    for f in git("ls-files", "-z", "--cached", "--others", "--exclude-standard").decode().split("\0"):
        if f and wanted(f) and os.path.isfile(f):
            with open(f, encoding="utf-8", errors="replace") as h:
                files[f] = h.read()
    return files


# --- the tests in a file ------------------------------------------------------
# Comments, then strings and characters. A lifetime ('a) is none of them.
RUST = re.compile(r"""(//[^\n]*|/\*.*?\*/)|\bb?r(\#*)".*?"\2|"(?:\\.|[^"\\])*"|'(?:\\u\{\w+\}|\\?[^\n])'""", re.S)
KOTLIN = re.compile(r'''(//[^\n]*|/\*.*?\*/)|(""").*?"""|"(?:\\.|[^"\\\n])*"|'(?:\\u\w{4}|\\?[^\n])\'''', re.S)


def blank(s):
    return re.sub(r"[^\n]", " ", s)


@lru_cache(maxsize=None)   # most files are the same in both trees
def views(text, tokens):
    """The text without comments, and the same also without strings. Each place stays."""
    clean = tokens.sub(lambda m: blank(m[0]) if m[1] else m[0], text)
    return clean, tokens.sub(lambda m: blank(m[0]), text)


def block_end(code, at):
    """The end of the block that starts at or after `at`."""
    depth = 0
    for m in re.compile(r"[{}]").finditer(code, at):
        depth += 1 if m[0] == "{" else -1
        if depth == 0:
            return m.end()
    return len(code)


def squeeze(s):
    return re.sub(r"\s+", "", s)


ATTRS = r"((?:#\[(?:[^\[\]]|\[[^\[\]]*\])*\]\s*)*)"
VIS = r"(?:pub\s*(?:\([^)]*\)\s*)?)?"
R_FN = re.compile(ATTRS + VIS + r"(?:async\s+)?(?:unsafe\s+)?fn\s+(\w+)")
R_MOD = re.compile(ATTRS + VIS + r"\bmod\s+(\w+)\s*([{;])")
R_TEST = re.compile(r"#\[\s*(?:\w+\s*::\s*)*test\s*[(\]]")
R_ATTR = re.compile(r"#!?\[(?:[^\[\]]|\[[^\[\]]*\])*\]")


def conditions(clean, start, end):
    """The attributes that can turn a test off."""
    found = {squeeze(a) for a in R_ATTR.findall(clean[start:end]) if re.match(r"#!?\[\s*(ignore\b|cfg\s*\(|cfg_attr\b.*\bignore\b)", a, re.S)}
    return found - {"#[cfg(test)]", "#![cfg(test)]"}


def crate_root(f):
    """A file that cargo reads without a `mod` line."""
    d, stem = posixpath.split(f[:-3])
    return stem in ("lib", "main", "build") or \
        bool(re.search(r"(^|/)(tests|benches|examples|bin|fuzz_targets)$", d)) and "/src/tests" not in d


def rust(files):
    tests, children, own = {}, {}, {}
    for f, text in files.items():
        if not f.endswith(".rs"):
            continue
        clean, code = views(text, RUST)
        here, stem = posixpath.dirname(f), posixpath.basename(f)[:-3]
        inside = here if stem == "mod" or crate_root(f) else posixpath.join(here, stem)
        head = re.match(r"(?:\s*#!\[(?:[^\[\]]|\[[^\[\]]*\])*\])*", code)
        own[f] = conditions(clean, 0, head.end())
        mods = []
        for m in R_MOD.finditer(code):
            conds = conditions(clean, *m.span(1))
            if m[3] == "{":
                mods.append((m.start(), block_end(code, m.end() - 1), m[2], conds))
                continue
            around = [x for x in mods if x[0] < m.start() < x[1]]
            conds = conds.union(*[x[3] for x in around])
            p = re.search(r'#\[\s*path\s*=\s*"([^"]+)"', clean[m.start(1):m.end(1)])
            base = posixpath.join(inside, *[x[2] for x in around])
            paths = [posixpath.normpath(posixpath.join(base if around else here, p[1]))] if p else \
                [posixpath.join(base, m[2] + ".rs"), posixpath.join(base, m[2], "mod.rs")]
            for c in paths:
                children.setdefault(c, []).append((f, conds))
        for m in R_FN.finditer(code) if R_TEST.search(code) else ():
            if not R_TEST.search(m[1]):
                continue
            around = [x for x in mods if x[0] < m.start() < x[1]]
            conds = conditions(clean, *m.span(1)).union(*[x[3] for x in around])
            add(tests, "::".join([f] + [x[2] for x in around] + [m[2]]), f, conds, clean[m.end():block_end(code, m.end())])

    def reached(f, seen=()):
        """The conditions of the file, or None when the compiler does not read it."""
        if f in seen or f not in own:
            return None
        ways = [(c, reached(p, seen + (f,))) for p, c in children.get(f, [])]
        ways = [own[f] | c | up for c, up in ways if up is not None]
        if ways:
            return min(ways, key=len)
        return own[f] if crate_root(f) and f not in children else None

    cache = {f: reached(f) for f in {t["file"] for t in tests.values()}}
    for t in tests.values():
        if cache[t["file"]] is not None:
            t["conds"] = t["conds"] | cache[t["file"]]
    return {k: t for k, t in tests.items() if cache[t["file"]] is not None}


K_NOTES = r"((?:@[\w.:]+(?:\([^()]*\))?\s*)*)"
K_WORDS = r"(?:(?:public|internal|private|open|override|suspend|abstract|final)\s+)*"
K_FUN = re.compile(K_NOTES + K_WORDS + r"fun\s+(`[^`\n]+`|\w+)\s*\(")
K_CLASS = re.compile(K_NOTES + K_WORDS + r"class\s+(\w+)")
K_OFF = re.compile(r"@[\w.:]*(?:Ignore|Disabled|SdkSuppress|RequiresDevice|RequiresApi)\w*(?:\([^()]*\))?")


def kotlin(files):
    tests = {}
    for f, text in files.items():
        if not f.endswith(".kt"):
            continue
        clean, code = views(text, KOTLIN)
        off = lambda m: {squeeze(x) for x in K_OFF.findall(clean[m.start(1):m.end(1)])}
        classes = [(m.start(), block_end(code, m.end()), m[2], off(m)) for m in K_CLASS.finditer(code)]
        for m in K_FUN.finditer(code):
            if not re.search(r"@(?:[\w.]+\.)?(?:Test|ParameterizedTest)\b", m[1]):
                continue
            around = [x for x in classes if x[0] < m.start() < x[1]]
            conds = off(m).union(*[x[3] for x in around])
            add(tests, "::".join([f] + [x[2] for x in around] + [m[2]]), f, conds, clean[m.end():block_end(code, m.end())])
    return tests


SWIFT = re.compile(r'''(//[^\n]*|/\*.*?\*/)|(""").*?"""|#".*?"#|"(?:\\.|[^"\\\n])*"''', re.S)
S_FUN = re.compile(r"((?:@\w+(?:\((?:[^()]|\([^()]*\))*\))?\s*)*)(?:(?:private|static|mutating|nonisolated)\s+)*func\s+(\w+)\s*\(")
S_TYPE = re.compile(r"((?:@\w+(?:\((?:[^()]|\([^()]*\))*\))?\s*)*)(?:(?:private|final)\s+)*(?:struct|class|enum|extension|actor)\s+(\w+)")
S_OFF = re.compile(r"\.(?:disabled|enabled)\b|@available")


def swift(files):
    tests = {}
    for f, text in files.items():
        if not f.endswith(".swift"):
            continue
        clean, code = views(text, SWIFT)
        off = lambda m: {squeeze(x) for x in S_OFF.findall(clean[m.start(1):m.end(1)])}
        types = [(m.start(), block_end(code, m.end()), m[2], off(m)) for m in S_TYPE.finditer(code)]
        for m in S_FUN.finditer(code):
            if not re.search(r"@Test\b", m[1]):
                continue
            around = [x for x in types if x[0] < m.start() < x[1]]
            conds = off(m).union(*[x[3] for x in around])
            add(tests, "::".join([f] + [x[2] for x in around] + [m[2]]), f, conds, clean[m.end():block_end(code, m.end())])
    return tests


def stages(files):
    tests, text = {}, files.get(GATE, "")
    for name in re.findall(r"^STAGES=\((\w+)\)", text, re.M) + re.findall(r"\badd (\w+) \"", text):
        m = re.search(r"^st_%s\(\) \{(.*?)\}$" % name, text, re.M | re.S)
        add(tests, "%s::st_%s" % (GATE, name), GATE, set(), m[1] if m else name)
    return tests


def add(tests, key, f, conds, body):
    n, k = 1, key
    while k in tests:
        n, k = n + 1, "%s#%d" % (key, n + 1)
    tests[k] = {"file": f, "conds": conds, "body": squeeze(body), "text": body}


# --- the lines of a shell test that check something ---------------------------
S_CHECK = re.compile(r"(?:^|[;&|{(!]|\b(?:then|else|do)\b)\s*(?:fail|bad|check|want|expect|expect_eq|refused|refuses)\s+[\"'$\w-]|\bbad\.append\(")


def shell(files):
    out = {}
    for f, text in files.items():
        if is_shell_test(f):
            lines = [l.strip() for l in text.splitlines() if not l.lstrip().startswith("#")]
            out[f] = Counter(l.replace(posixpath.basename(f), "THIS") for l in lines for _ in S_CHECK.findall(l))
    return out


# --- compare ------------------------------------------------------------------
problems = {}   # what an exception names -> what is wrong
tag = last_release()
old, new = tree_of(tag), tree_now()
found = []
for kind, read in (("Rust", rust), ("Kotlin", kotlin), ("Swift", swift), ("stages", stages)):
    a, b = read(old), read(new)
    for which, t in ((tag, a), ("this tree", b)):
        # The iOS app is newer than some releases: those have no Swift file at all.
        if not t and not (kind == "Swift" and which == tag and not any(f.endswith(".swift") for f in old)):
            stop("found no %s tests in %s: this check does not read them any more" % (kind, which))
    found.append("%d %s (%d in %s)" % (len(b), kind, len(a), tag))
    pairs = [(k, k) for k in a if k in b]
    fresh = defaultdict(list)
    for k in b:
        if k not in a:
            fresh[b[k]["body"]].append(k)
    for k in a:
        if k in b:
            continue
        same = fresh[a[k]["body"]]
        name = k.split("::")[-1]
        if same:
            same.sort(key=lambda x: x.split("::")[-1] != name)
            pairs.append((k, same.pop(0)))
        else:
            problems["removed " + k] = "this test of %s is gone" % tag
    for k, l in pairs:
        more = b[l]["conds"] - a[k]["conds"]
        if more:
            problems["ignored " + l] = "new since %s: %s" % (tag, " ".join(sorted(more)))
        # The floors: assert!(rows.len() > 100, ...). The same text with a lower number is weaker.
        floors = [defaultdict(list), defaultdict(list)]
        for body, d in ((a[k]["text"], floors[0]), (b[l]["text"], floors[1])):
            for m in re.finditer(r"(assert!\([^;]*?\.(?:len|count)\(\)\s*>=?)\s*(\d[\d_]*)", body):
                d[squeeze(m[1])].append(int(m[2].replace("_", "")))
        for text, was in floors[0].items():
            now = floors[1].get(text)
            if now and sum(now) < sum(was) and len(now) == len(was):
                problems["limit %s=%d" % (l, min(now))] = "lower than in %s (%d): %s" % (tag, min(was), text)

a, b = shell(old), shell(new)
for which, t in ((tag, a), ("this tree", b)):
    if not sum(sum(c.values()) for c in t.values()):
        stop("found no shell tests in %s: this check does not read them any more" % which)
found.append("%d checks in %d shell tests (%d in %s)" % (sum(sum(c.values()) for c in b.values()), len(b), sum(sum(c.values()) for c in a.values()), tag))
gained = Counter()   # lines that are new in a file: they can come from another one
for f in b:
    gained += b[f] - a.get(f, Counter())
for f in sorted(a):
    was, now = a[f], b.get(f, Counter())
    less = sum(was.values()) - sum(now.values())
    if less <= 0:
        continue
    moved = (was - now) & gained
    gained -= moved
    if less > sum(moved.values()):
        problems["fewer %s=%d" % (f, sum(now.values()))] = "%s has %d lines that check something" % (tag, sum(was.values()))

for name, f, pattern, weaker in LIMITS:
    was, now = (re.findall(pattern, t.get(f, ""), re.M) for t in (old, new))
    if not was:
        continue
    if weaker == "count":
        was, now, worse = len(was), len(now), len(now) < len(was)
    elif not now:
        now, worse = "gone", True
    else:
        pick = min if weaker == "lower" else max
        was, now = pick(was, key=float), pick(now, key=float)
        worse = float(now) < float(was) if weaker == "lower" else float(now) > float(was)
    if worse:
        problems["limit %s=%s" % (name, now)] = "less strict than in %s (%s), %s" % (tag, was, f)

# --- the exceptions -----------------------------------------------------------
bad, used = [], set()
if os.path.exists(EXCEPTIONS):
    with open(EXCEPTIONS, encoding="utf-8") as h:
        for n, l in enumerate(h, 1):
            l = l.strip()
            if not l or l.startswith("#"):
                continue
            what, _, reason = (x.strip() for x in l.partition("|"))
            if not reason:
                bad.append("%s:%d: no reason: %s" % (EXCEPTIONS, n, what))
            if what in used or what not in problems:
                bad.append("%s:%d: not needed, remove it: %s" % (EXCEPTIONS, n, what))
            used.add(what)
left = [k for k in problems if k not in used]
if left or bad:
    for k in left:
        print("  %s\n      %s" % (k, problems[k]))
    for l in bad:
        print("  " + l)
    if left:
        print("Put the test or the limit back. If the change is correct, add the line to %s: <the line> | <the reason>" % EXCEPTIONS)
    stop("FAILED: weaker than %s (%d), wrong exceptions (%d)" % (tag, len(left), len(bad)))
print("tests against %s: %s, %d exceptions" % (tag, ", ".join(found), len(used)))
PY
