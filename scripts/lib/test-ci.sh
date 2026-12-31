#!/usr/bin/env bash
# Test of the GitHub workflows (.github/workflows/*.yml, 1.0.15): GitHub builds
# and publishes the releases, so a workflow that quietly does nothing, a job
# the release doesn't wait for, or a job without a time limit is a release
# problem. Reads the files only; no network. Cases:
#  a) every workflow parses
#  b) the test job runs scripts/check.sh (a job that only installed tools
#     passed without testing anything)
#  c) the release waits for every job that builds or tests, directly or
#     through another job
#  d) every job has a time limit and every action is pinned to a full commit
#  e) no job builds or publishes a development build (D181), so the production build fits
#     in its time limit
#  f) every .gitleaksignore entry names a commit of this repository, a file
#     and a rule, with a reason above it
#  g) every job starts with the SHA-256 checkout, none with actions/checkout:
#     it makes a SHA-1 repository and can't fetch this one's commits (every
#     job of the first run on GitHub failed there)
#  h) every job that runs scripts/check.sh gets a pinned shellcheck, checked
#     by its sha256, not the runner's: Ubuntu 24.04 has 0.9.0, which reports
#     functions called indirectly as unreachable (144 findings on GitHub)
#  i) every job that runs scripts/check.sh fetches the whole history: its
#     attribution and gitleaks checks read every commit, and f) looks up the
#     commits .gitleaksignore names (a --depth=1 fetch failed f) on GitHub).
#     With the tags: scripts/lib/check-tests.sh compares the tests with the last release
#  j) the release waits for macOS through the job 'macos', whose script
#     passes only when the macOS build succeeded, or when the repository
#     variable MACOS_BUILT_LOCALLY is 1 (1.0.15: GitHub had no macOS runner,
#     the files came from a Mac); the macOS build is skipped only by it
#  k) a Linux job checks that the code compiles for macOS
#     (scripts/lib/check-macos.sh), so it is checked even without a macOS
#     runner (1.0.15: the server's macOS compile error was found on a Mac)
#  l) the macOS build makes the client only, no
#     server (D143: the server on macOS is not released; its code is still
#     compiled for macOS by k)
#  m) the server is built for Linux only (D143): no Windows job builds or
#     uploads it, and the cross build fails if a tapkvm-server.exe
#     turns up; scripts/build-all.sh builds only the client for Windows, and
#     the local Windows check (scripts/lib/check-windows.sh) compiles no server
#     for any Windows CPU
#  n) one client (D144): the cross build counts three Linux clients
#     named tapkvm-client and none for ARMv6 or RISC-V; nothing is built or
#     published as tapkvm-viewer; the release takes the Apple Silicon disk
#     image only (D147: no Intel or universal build; no command-line tarball); the upgrade test fetches the
#     previous release's viewer packages and x86-64 viewer tarball (what the
#     clients in use are)
#  o) the release job runs when a job it needs through 'macos' was skipped
#     (MACOS_BUILT_LOCALLY=1, D148: 1.0.15's release job was skipped, so
#     nothing was published), and still does not run on a branch, or when
#     any job it needs failed, was cancelled or was skipped
#  p) a macOS build GitHub never gave a runner (abandoned, D151: v1.0.17) fails
#     the job 'macos' with a message that says so, and the release job does not
#     run when a job it needs ended abandoned
#  q) the upgrade test starts from the newest release older than this build
#     (scripts/lib/prev-release.sh, D152): after 1.0.17 was published and the
#     older releases deleted (D149), every push to main upgraded 1.0.17 to
#     1.0.17 and 8 distribution jobs failed; with no older release it is skipped
#  r) the Linux client's two builds (D153): the cross build counts three
#     tapkvm-client-compat beside the three tapkvm-client, the package job
#     lists the compat packages, the client-floor job runs on older systems
#     under qemu, and the release waits for it
#  t) the Android app (D157): a job builds it with scripts/build-android.sh, lints it
#     (--lint), keeps the APK as an artifact, and the release waits for it
#  z) the Android app's Gradle build (D166): that job checks the Gradle wrapper jar
#     (gradle/actions/wrapper-validation) before it runs Gradle
#  bb) two kinds of release (D190): the tags server-v* and client-v*, each with its own
#     job, files and jobs to wait for; client jobs do not run on a server tag; neither
#     release becomes "Latest", and only a tag like client-v1.4.0-rc.1 is a pre-release
#  dd) the joint tag v<version> (D199) starts no workflow
#  ff) the keyboard-bridge firmware (D202): the cross job builds it before the release
#     folder, the server release publishes it with build provenance, the supply-chain job
#     and check.sh read its lock file, and the gate has a stage for it
#  aa) the macOS build falls over (D168): when the xcode-27 build does not
#     succeed (no runner, or it failed), the same steps run on macos-26. The job
#     'macos' waits for both and passes when one of them built the disk image
set -euo pipefail
cd "$(dirname "$0")/../.."
fail() { echo "FAIL: $*" >&2; exit 1; }
python3 -c 'import yaml' 2>/dev/null || fail "python3 with PyYAML is needed (apt install python3-yaml)"

out=$(python3 - <<'EOF'
import glob, json, re, sys, yaml
bad = []
wf = {}
for f in sorted(glob.glob(".github/workflows/*.yml")):
    try:
        wf[f] = yaml.safe_load(open(f))
    except yaml.YAMLError as e:
        bad.append(f"a) {f} does not parse: {e}")
ci = wf.get(".github/workflows/ci.yml") or {}
jobs = ci.get("jobs", {})

def runs(job):
    return [s.get("run", "") for s in jobs.get(job, {}).get("steps", [])]

if not any(r.strip().startswith("scripts/check.sh") for r in runs("test")):
    bad.append("b) the test job does not run scripts/check.sh")
# Everything but the release itself and the helpers that only feed other jobs.
helpers = {"release-server", "release-client", "distro-list", "distro-tests-build"}
def needs_of(job):
    n = jobs.get(job, {}).get("needs", [])
    return [n] if isinstance(n, str) else n
# Directly or through another job (macOS: through 'macos', case j).
def closure(job):
    seen, todo = set(), list(needs_of(job))
    while todo:
        j = todo.pop()
        if j not in seen:
            seen.add(j)
            todo += needs_of(j)
    return seen
needs, server_needs = closure("release-client"), closure("release-server")
# bb) Two kinds of release (D190). The client's waits for every job; the server's for
# every job but those that make or test only the clients, and these do not run on its tag.
client_only = {"desktop", "windows-setup", "android", "macos", "macos-arm64", "macos-arm64-fallback", "client-floor"}
for j in sorted(set(jobs) - helpers - needs):
    bad.append(f"c) the client release does not wait for job '{j}'")
for j in sorted(set(jobs) - helpers - client_only - server_needs):
    bad.append(f"c) the server release does not wait for job '{j}'")
for j in sorted(server_needs & client_only):
    bad.append(f"bb) the server release waits for '{j}', which makes only client files")
for j in sorted(client_only):
    if "!startsWith(github.ref, 'refs/tags/server-v')" not in str(jobs.get(j, {}).get("if", "")):
        bad.append(f"bb) job '{j}' runs on a server tag")
for part, other in (("server", "client"), ("client", "server")):
    rj = jobs.get(f"release-{part}", {})
    txt = json.dumps(rj)
    if f"{other}-v" in txt:
        bad.append(f"bb) release-{part} names the tags of the {other}")
    pub = [st.get("with", {}) for st in rj.get("steps", []) if "softprops/action-gh-release@" in str(st.get("uses", ""))]
    if len(pub) != 1 or str(pub[0].get("draft")).lower() != "true":
        bad.append(f"v) release-{part} does not publish one draft")
        continue
    # GitHub's "Latest" stays the newest joint release: copies from before 1.3.0 look only there (D179).
    if str(pub[0].get("make_latest")).lower() != "false":
        bad.append(f"bb) release-{part} can become GitHub's \"Latest\" (make_latest: false)")
    # Each tag has a "-" now, so contains(ref_name, '-') would make every release a
    # pre-release, which no program takes. The step that decides is run here.
    m = re.fullmatch(r"\$\{\{ *steps\.(\w+)\.outputs\.prerelease *\}\}", str(pub[0].get("prerelease", "")).strip())
    st = next((x for x in rj.get("steps", []) if m and x.get("id") == m.group(1)), None)
    if not st:
        bad.append(f"bb) release-{part}: prerelease is not the result of a step")
    else:
        import subprocess, tempfile
        for tag, want in ((f"{part}-v1.4.0", "false"), (f"{part}-v1.4.0-rc.1", "true")):
            with tempfile.NamedTemporaryFile() as o:
                subprocess.run(["bash", "-e", "-c", st["run"]], env={"PATH": "/usr/bin:/bin", "GITHUB_REF_NAME": tag, "GITHUB_OUTPUT": o.name})
                got = open(o.name).read().strip()
            if got != f"prerelease={want}":
                bad.append(f"bb) release-{part}: {tag} gives '{got}', want prerelease={want}")
    files = str(pub[0].get("files", ""))
    for pat, owner in (("*.tapkvmpkg", "server"), ("*.uf2", "server"), ("tapkvm-hid-bridge-*.txt", "server"), ("*.zip", "client"), ("*-setup.exe", "client"), ("*.dmg", "client"), ("tapkvm-android-*.apk", "client"), ("tapkvm-client-*.tar.gz", "client"), ("SHA256SUMS-desktop", "client")):
        if (pat in files.split()) != (owner == part):
            bad.append(f"bb) release-{part}: {pat} is a file of the {owner}")
    for pat in ("*.deb", "*.rpm", "PLATFORMS.md", "RELEASE-NOTES.md", "*sbom.cdx.json", "RELEASE.json", "SHA256SUMS", "SHA256SUMS.sig"):
        if pat not in files.split():
            bad.append(f"bb) release-{part} does not publish {pat}")
for f, w in wf.items():
    for name, j in (w or {}).get("jobs", {}).items():
        if "timeout-minutes" not in j:
            bad.append(f"d) {f}: job '{name}' has no time limit")
        for s in j.get("steps", []):
            u = s.get("uses")
            if u and not u.startswith("./") and not re.search(r"@[0-9a-f]{40}$", u):
                bad.append(f"d) {f}: job '{name}' uses {u}, not pinned to a full commit")
# e2) One build for each release (D184): a tag, a pull request or a person starts it, never a push to main.
on = ci.get("on", ci.get(True)) or {}
if (on.get("push") or {}) != {"tags": ["server-v*", "client-v*"]} or "pull_request" not in on or "workflow_dispatch" not in on:
    bad.append(f"e2) ci.yml starts on {on}, want tags, pull requests and by hand")
if (cql := wf.get(".github/workflows/codeql.yml") or {}) and "main" not in str((cql.get("on", cql.get(True)) or {}).get("push")):
    bad.append("e2) code scanning does not run on a push to main")
for job in jobs:
    for r in runs(job):
        if "--variant dev" in r or "dist/dev" in r or "tapkvm-android-dev" in r:
            bad.append(f"e) job '{job}' builds or publishes a development build (GitHub builds production only, D181)")
for f, w in wf.items():
    for name, j in (w or {}).get("jobs", {}).items():
        steps = j.get("steps", [])
        for st in steps:
            if str(st.get("uses", "")).startswith("actions/checkout"):
                bad.append(f"g) {f}: job '{name}' uses actions/checkout (SHA-1 only; this repository is SHA-256)")
        first = steps[0] if steps else {}
        if not (str(first.get("name", "")).startswith("Check out (SHA-256)") and "--object-format=sha256" in str(first.get("run", ""))):
            bad.append(f"g) {f}: job '{name}' does not start with the SHA-256 checkout")
for name, j in jobs.items():
    rs = [s.get("run", "") for s in j.get("steps", [])]
    if not any("scripts/check.sh" in r for r in rs):
        continue
    if any(re.search(r"apt-get install[^\n]*\bshellcheck\b", r) for r in rs):
        bad.append(f"h) job '{name}' installs the distribution's shellcheck")
    if not any("shellcheck-v" in r and re.search(r"[0-9a-f]{64} ", r) and "sha256sum -c" in r for r in rs):
        bad.append(f"h) job '{name}' does not install a pinned shellcheck checked by sha256")
    if "--depth" in str(j.get("steps", [{}])[0].get("run", "")):
        bad.append(f"i) job '{name}' runs scripts/check.sh on a shallow checkout (--depth)")
    fetches = re.findall(r"git fetch [^|\n]*", str(j.get("steps", [{}])[0].get("run", "")))
    if not fetches or not all(" --tags " in x for x in fetches):
        bad.append(f"i) job '{name}' runs scripts/check.sh without the release tags (git fetch --tags)")
gate = jobs.get("macos", {})
if "macos" not in set(needs_of("release-client")):
    bad.append("j) the release does not wait for the job 'macos'")
steps = [st for st in gate.get("steps", []) if "MACOS_BUILT_LOCALLY" in str(st.get("run", ""))]
if gate.get("if") != "always() && !startsWith(github.ref, 'refs/tags/server-v')" or len(steps) != 1:
    bad.append("j) job 'macos' must run always() with one step that reads MACOS_BUILT_LOCALLY")
else:
    import subprocess
    for local, built, want in [("", "success", 0), ("", "cancelled", 1), ("", "failure", 1), ("", "skipped", 1),
                               ("1", "skipped", 0), ("1", "success", 0), ("1", "failure", 1), ("1", "cancelled", 1),
                               ("", "abandoned", 1), ("1", "abandoned", 1)]:
        env = {"PATH": "/usr/bin:/bin", "MACOS_BUILT_LOCALLY": local, "MACOS_BUILD": built}
        r = subprocess.run(["bash", "-e", "-c", steps[0]["run"]], env=env, capture_output=True, text=True)
        if (r.returncode != 0) != bool(want):
            bad.append(f"j) job 'macos' with MACOS_BUILT_LOCALLY='{local}' and the build {built}: exit {r.returncode}, want {'failure' if want else 'success'}")
        # p) an abandoned build says that GitHub gave it no runner (D151).
        if built == "abandoned" and "no runner" not in r.stdout + r.stderr:
            bad.append(f"p) job 'macos' with MACOS_BUILT_LOCALLY='{local}' and the build abandoned does not say that GitHub gave it no runner")
# A macOS runner: a macos-* label, or xcode-* (GitHub's label for macOS 27).
def on_mac(j):
    return any(k in str(j.get("runs-on", "")) + json.dumps(j.get("strategy", {})) for k in ("macos", "xcode-"))
mac = [n for n, j in jobs.items() if on_mac(j)]
# Apple Silicon only: no Intel Mac runner, and no x86_64 Apple target (the owner's choice).
for n in mac:
    if "intel" in str(jobs[n].get("runs-on", "")) or "x86_64-apple" in json.dumps(jobs[n]):
        bad.append(f"l) job '{n}' builds for Intel Macs")
for n in mac:
    if "vars.MACOS_BUILT_LOCALLY != '1'" not in str(jobs[n].get("if", "")):
        bad.append(f"j) job '{n}' runs on macOS but is not skipped by MACOS_BUILT_LOCALLY")
if not any("scripts/lib/check-macos.sh" in r for name, j in jobs.items() if "ubuntu" in str(j.get("runs-on", "")) for r in runs(name)):
    bad.append("k) no Linux job runs scripts/lib/check-macos.sh")
mac_runs = [r for name in mac for r in runs(name) if "build-macos.sh" in r]
if not mac_runs:
    bad.append("l) no macOS job runs scripts/build-macos.sh")
for r in mac_runs:
    if "--with-server" in r:
        bad.append(f"l) the macOS build makes the server: {r.strip()}")
desk = jobs.get("desktop", {})
for r in runs("desktop"):
    if "cargo build" in r and "tapkvm-server" in r and "runner.os == 'Linux'" not in r:
        bad.append(f"m) the desktop job builds the server on Windows: {r.strip()}")
for s in desk.get("steps", []):
    if "tapkvm-server.exe" in json.dumps(s.get("with", {})):
        bad.append("m) the desktop job uploads a tapkvm-server.exe")
if not any("tapkvm-server.exe" in r and "test -z" in r for r in runs("cross")):
    bad.append("m) the cross build doesn't fail on a tapkvm-server.exe")
cross = "\n".join(runs("cross"))
if not re.search(r"-path '\*/linux-\*' -name tapkvm-client\b", cross) or 'test "$clients" = 3' not in cross:
    bad.append("n) the cross build does not count three Linux clients named tapkvm-client")
if "linux-armv6" not in cross or "linux-riscv64" not in cross:
    bad.append("n) the cross build does not check that nothing is built for ARMv6 and no client for RISC-V")
text = open(".github/workflows/ci.yml").read()
for l in text.splitlines():
    if "tapkvm-viewer" in l and "-p 'tapkvm-viewer" not in l and not l.lstrip().startswith("#"):
        bad.append(f"n) a tapkvm-viewer file is built or published: {l.strip()}")
rel = "\n".join(runs("release-client"))
if "macos-*.tar.gz" in rel or "-macos-apple-silicon.dmg" not in rel:
    bad.append("n) the release does not take exactly the Apple Silicon disk image")
if [n for n in mac if n not in ("macos-arm64", "macos-arm64-fallback")] or any(w in text for w in ["x86_64-apple-darwin", "macos-universal", "macos-intel", "lipo"]):
    bad.append("n) a macOS job or file other than Apple Silicon's (D147)")
up = "\n".join(r for name in jobs for r in runs(name) if "gh release download" in r)
for pat in ["'tapkvm-viewer_*_amd64.deb'", "'tapkvm-viewer-*.x86_64.rpm'", "'tapkvm-viewer-*-linux-x86_64.tar.gz'"]:
    if pat not in up:
        bad.append(f"n) the upgrade test does not fetch the previous release's {pat}")
# o) The condition of each release job, evaluated for the cases that matter (D148).
for part, anc in (("server", server_needs), ("client", needs)):
    rel_if = str(jobs.get(f"release-{part}", {}).get("if", ""))
    if any("if" in jobs.get(a, {}) for a in anc) and not rel_if.startswith("always()"):
        bad.append(f"o) a job release-{part} waits for can be skipped, so its 'if' must start with always() (GitHub skips a job whose ancestor was skipped)")
    py = rel_if
    py = re.sub(r"startsWith\(github\.ref, '([^']*)'\)", lambda m: f"ref.startswith({m.group(1)!r})", py)
    py = re.sub(r"contains\(needs\.\*\.result, '([a-z]+)'\)", lambda m: f"({m.group(1)!r} in res)", py)
    py = py.replace("always()", "True").replace("cancelled()", "False").replace("&&", " and ").replace("||", " or ")
    py = re.sub(r"!(?!=)", " not ", py)
    if not rel_if or not re.fullmatch(r"[\sA-Za-z_.'()/-]+", py):
        bad.append(f"o) release-{part}: its 'if' is not one this test can read: {rel_if!r}")
        continue
    own, other = f"refs/tags/{part}-v1.2.3", f"refs/tags/{'client' if part == 'server' else 'server'}-v1.2.3"
    cases = [(own, ["success"] * 11, True)] + [(own, ["success"] * 10 + [r], False) for r in ("failure", "cancelled", "skipped", "abandoned")]
    cases += [(ref, ["success"] * 11, False) for ref in (other, "refs/heads/main", "refs/tags/v1.2.3")]
    for ref, res, want in cases:
        got = bool(eval(py, {"__builtins__": {}}, {"ref": ref, "res": res}))
        if got != want:
            bad.append(f"o) release-{part}: its 'if' is {got} for {ref} with needs {sorted(set(res))}, want {want}")
# r) The Linux client's two builds (D153).
if not re.search(r"-path '\*/linux-\*' -name tapkvm-client-compat\b", cross) or 'test "$compat" = 3' not in cross:
    bad.append("r) the cross build does not count three Linux tapkvm-client-compat builds")
cross = "\n".join(runs("cross"))
if "tapkvm-client-compat_*_amd64.deb" not in cross or "tapkvm-client-compat-*.rpm" not in cross:
    bad.append("r) the package job does not list the compat packages")
if 'test "$servers" = 4' not in cross:
    bad.append("r) the cross build does not count four Linux servers")
# The ARM packages are installed before a release of either part (D156).
ap = jobs.get("arm-packages", {})
if not any("scripts/test-arm-packages.sh" in r for r in runs("arm-packages")) or "if" in ap:
    bad.append("r) no arm-packages job for both parts runs scripts/test-arm-packages.sh")
if not any("arm64,arm" == str((st.get("with") or {}).get("platforms", "")) for st in ap.get("steps", [])):
    bad.append("r) the arm-packages job does not set up qemu for arm64 and arm")
for rel in ("release-server", "release-client"):
    if "arm-packages" not in jobs[rel].get("needs", []):
        bad.append(f"r) {rel} does not wait for arm-packages")
cf = jobs.get("client-floor", {})
if not any("scripts/test-client-floor.sh" in r for r in runs("client-floor")):
    bad.append("r) no client-floor job runs scripts/test-client-floor.sh")
if not any("docker/setup-qemu-action@" in str(st.get("uses", "")) for st in cf.get("steps", [])):
    bad.append("r) the client-floor job does not set up qemu")
# Every CPU in scripts/lib/client-floor-images.txt needs its qemu handler:
# in a YAML flow mapping "{ platforms: arm64,arm }" the comma ends the value,
# so only arm64 got installed and the armv7 image failed on GitHub.
qemu = [st for st in cf.get("steps", []) if "docker/setup-qemu-action@" in str(st.get("uses", ""))]
plats = set()
for st in qemu:
    plats |= {x.strip() for x in str((st.get("with") or {}).get("platforms", "")).split(",") if x.strip()}
for need in ("arm64", "arm"):
    if need not in plats:
        bad.append(f"r) the client-floor job's qemu step does not install {need} (got {sorted(plats)})")
if "client-floor" not in needs:
    bad.append("r) the release does not wait for client-floor")
# s) The client's own tests run where its builds are made for Windows and
# macOS, not only on Linux (D156): a Unix-only call in a test or in code the
# Linux run never compiles fails there first.
pkgs = ("-p tapkvm-client", "-p tapkvm-proto", "-p tapkvm-pkg")
def tests_client(steps, cond=None):
    for st in steps:
        r = st.get("run", "")
        if r.strip().startswith("cargo test") and all(p in r for p in pkgs) and (cond is None or cond in str(st.get("if", ""))):
            return True
    return False
dsk = jobs.get("desktop", {})
oses = [m.get("os", "") for m in dsk.get("strategy", {}).get("matrix", {}).get("include", [])]
if not any(o.startswith("windows") for o in oses) or not tests_client(dsk.get("steps", []), "Windows"):
    bad.append("s) the desktop job does not run the client's tests on its Windows runners")
mac = jobs.get("macos-arm64", {})
if not tests_client(mac.get("steps", [])):
    bad.append("s) the macOS job does not run the client's tests")
ios = [r.strip() for r in runs("macos-arm64") if "scripts/build-ios.sh" in r]
if ios != ["scripts/build-ios.sh --test", "scripts/build-ios.sh"]:
    bad.append(f"cc) the macOS job does not test and then build the iOS app: {ios}")
apk = [n for n in jobs if any("scripts/build-android.sh" in r and "--setup" not in r and "--lint" not in r for r in runs(n))]
if not apk:
    bad.append("t) no job builds the Android app (scripts/build-android.sh)")
for n in apk:
    if not any("scripts/build-android.sh --lint" in r for r in runs(n)):
        bad.append(f"t) job '{n}' builds the Android app but does not lint it (scripts/build-android.sh --lint)")
    if not any("upload-artifact" in st.get("uses", "") and "tapkvm-android.apk" in json.dumps(st.get("with", {})) for st in jobs[n].get("steps", [])):
        bad.append(f"t) job '{n}' does not keep tapkvm-android.apk as an artifact")
    if n not in needs:
        bad.append(f"t) the release does not wait for job '{n}'")
# x) The Windows builds the release publishes are checked for their icon (D133).
if not any("scripts/lib/pe-icon.py" in r and "tapkvm-client.exe" in r for r in runs("desktop")):
    bad.append("x) the desktop job does not check the Windows program's icon (scripts/lib/pe-icon.py)")
# u) A release publishes the Android app, signed with the release key (D160): on a
# tag the job takes the key from the repository's secrets and fails without it, the
# APK gets the release's name, and the release lists it in SHA256SUMS-desktop.
an = "\n".join(runs("android"))
an_steps = json.dumps(jobs.get("android", {}).get("steps", []))
if "secrets.TAPKVM_ANDROID_KEYSTORE_B64" not in an_steps or "secrets.TAPKVM_ANDROID_KEYSTORE_PASS" not in an_steps:
    bad.append("u) the android job does not take the release key from the secrets on a tag")
# cc) The full gate runs scripts/test-compat.sh, whose video needs x264enc (ugly) and
# h264parse (bad). The coverage run leaves that stage out.
for name in jobs:
    cmds = "\n".join(runs(name))
    if re.search(r"scripts/check\.sh(?![^\n]*--(quick|coverage))", cmds):
        for pkg in ("gstreamer1.0-plugins-ugly", "gstreamer1.0-plugins-bad"):
            if pkg not in cmds:
                bad.append(f"cc) job '{name}' runs the full gate without {pkg}")
import os, subprocess
for flags, want in ((["--no-deny"], True), (["--coverage", "--no-deny"], False), (["--quick"], False)):
    plan = subprocess.run(["scripts/check.sh", *flags], capture_output=True, text=True, env={**os.environ, "TAPKVM_CHECK_PLAN_ONLY": "1"}).stdout
    if ("stage compat " in plan) != want or "stage rust " not in plan:
        bad.append(f"cc) check.sh {' '.join(flags)}: the compat stage must {'run' if want else 'not run'}")
if any("refs/tags/v'" in json.dumps(j) or "#v}" in json.dumps(j) for j in jobs.values()):
    bad.append("bb) a job still looks for the joint tags v<version>")
# ff) The keyboard-bridge firmware (D202).
cr = runs("cross")
fw_at = next((i for i, r in enumerate(cr) if "scripts/build-firmware.sh" in r), None)
rel_at = next((i for i, r in enumerate(cr) if "scripts/release.sh build" in r), None)
if fw_at is None or rel_at is None or fw_at > rel_at:
    bad.append("ff) the cross job does not run scripts/build-firmware.sh before scripts/release.sh build")
prov = [st["with"].get("subject-path", "") for st in jobs.get("release-server", {}).get("steps", []) if "attest-build-provenance@" in str(st.get("uses", ""))]
if not any("*.uf2" in p.split() for p in prov):
    bad.append("ff) the firmware of the server release has no build provenance")
for crate in ("bridge", "starter"):
    DENY = f"cargo deny --locked --manifest-path firmware/tapkvm-hid-{crate}/Cargo.toml --config deny.toml"
    if not any(DENY in r for r in runs("supply-chain")) or any(DENY not in open(f).read() for f in ("scripts/check.sh", "scripts/release-check.sh")):
        bad.append(f"ff) the supply-chain job, scripts/check.sh and scripts/release-check.sh do not all check the crates of the {crate}")
import tomllib
graph = tomllib.load(open("deny.toml", "rb"))["graph"]["targets"]
for t in ("thumbv6m-none-eabi", "thumbv8m.main-none-eabihf"):
    if t not in graph:
        bad.append(f"ff) deny.toml does not name {t}, so the crates for that chip are not checked")
for flags, want in ((["--no-deny"], True), (["--quick"], True), (["--coverage", "--no-deny"], False)):
    plan = subprocess.run(["scripts/check.sh", *flags], capture_output=True, text=True, env={**os.environ, "TAPKVM_CHECK_PLAN_ONLY": "1"}).stdout
    if ("stage firmware heavy" in plan) != want:
        bad.append(f"ff) check.sh {' '.join(flags)}: the firmware stage must {'run' if want else 'not run'}")
# dd) The joint tag v<version> (D199) has the files of two releases that exist: no workflow builds it.
def matches(pat, tag):
    # GitHub's patterns: `*` stops at `/`, `**` does not; `?` and `+` repeat what stands before them.
    out = ""
    for part in re.findall(r"\*\*|\*|\[[^\]]*\]|[?+]|.", pat):
        out += {"**": ".*", "*": "[^/]*"}.get(part, part if part in "?+" or part[0] == "[" else re.escape(part))
    return re.fullmatch(out, tag) is not None
def starts_on_tag(w, tag):
    on = w.get("on", w.get(True))   # YAML reads the key `on` as true
    if not isinstance(on, dict):    # `on: push` and `on: [push]`: no filters
        on = dict.fromkeys([on] if isinstance(on, str) else on or [])
    if "push" not in on:
        return False
    push = on["push"] or {}
    hit = lambda pats: any(matches(p, tag) for p in ([pats] if isinstance(pats, str) else pats))
    if "tags" in push:
        return hit(push["tags"] or [])
    if "tags-ignore" in push:
        return not hit(push["tags-ignore"] or [])
    # A filter for branches only keeps all tags out. Without one, every tag starts it.
    return not ({"branches", "branches-ignore"} & set(push))
for on, want in (("push", True), ("[push, pull_request]", True), ("{push: }", True), ("{push: {}}", True),
                 ("{push: {paths: [docs/**]}}", True), ("{push: {tags: ['v*']}}", True), ("{push: {tags: v1.4.0}}", True),
                 ("{push: {tags: ['v[0-9]+.[0-9]+.[0-9]+']}}", True), ("{push: {tags: ['*-v[0-9]+.*']}}", False),
                 ("{push: {branches: [main], tags: ['v*']}}", True), ("{push: {tags-ignore: ['server-v*']}}", True),
                 ("{push: {tags-ignore: ['v*']}}", False), ("{push: {tags: ['server-v*', 'client-v*']}}", False),
                 ("{push: {branches: [main]}}", False), ("{push: {branches-ignore: [old]}}", False),
                 ("pull_request", False), ("{workflow_dispatch: }", False)):
    try:
        got = starts_on_tag(yaml.safe_load("on: " + on), "v1.4.0")
    except AttributeError as e:
        got = e
    if got != want:
        bad.append(f"dd) this check says {got} for a workflow with 'on: {on}', want {want}")
for f, w in wf.items():
    if starts_on_tag(w, "v1.4.0"):
        bad.append(f"dd) {f} starts on the joint tag v1.4.0")
if "refs/tags/client-v" not in an_steps or "'refs/tags/'" in an_steps:
    bad.append("u) the android job takes the release key on another tag than client-v*")
if "signed=release" not in an or "tapkvm-android-" not in an:
    bad.append("u) the android job does not check signed=release and name the APK tapkvm-android-<version>.apk")
rel = "\n".join(runs("release-client"))
rel_files = json.dumps(jobs.get("release-client", {}).get("steps", []))
if "tapkvm-android-*.apk" not in rel or "tapkvm-android-*.apk" not in rel_files:
    bad.append("u) the release does not publish tapkvm-android-<version>.apk and list it in SHA256SUMS-desktop")
# y) The APK is the app itself (D181: no dev build): its app id is checked.
if "org.tapkvm.android" not in an or "aapt2" not in an:
    bad.append("y) the android job does not check the app id")
# z) The Gradle wrapper jar runs code from the repository: it is checked first.
for n in apk:
    uses = [st.get("uses", "") for st in jobs[n].get("steps", [])]
    first = next((i for i, st in enumerate(jobs[n].get("steps", [])) if "scripts/build-android.sh" in st.get("run", "")), len(uses))
    if not any(u.startswith("gradle/actions/wrapper-validation@") for u in uses[:first]):
        bad.append(f"z) job '{n}' runs Gradle without checking its wrapper first (gradle/actions/wrapper-validation)")
# v) The release is a draft (D160): installed on the devices and checked before
# the owner's step makes it public (docs/RELEASING.md); devices never see drafts.
# Checked for both release jobs in bb) above.
# aa) The macOS build falls over to macos-26 (D168).
fb = jobs.get("macos-arm64-fallback", {})
def listed(v):
    return [v] if isinstance(v, str) else list(v or [])
if str(jobs.get("macos-arm64", {}).get("runs-on")) != "xcode-27" or str(fb.get("runs-on")) != "macos-26":
    bad.append("aa) the macOS build is not xcode-27 with a macos-26 fallback (job macos-arm64-fallback)")
fif = str(fb.get("if", ""))
if listed(fb.get("needs")) != ["macos-arm64"] or "needs.macos-arm64.result != 'success'" not in fif or "!cancelled()" not in fif:
    bad.append("aa) the fallback does not wait for macos-arm64, or does not run only when that build did not succeed")
def body(j):
    return [st.get("run") or st.get("uses") for st in j.get("steps", [])]
if not fb or body(fb) != body(jobs.get("macos-arm64", {})):
    bad.append("aa) the fallback's steps are not the same as the steps of macos-arm64")
if set(listed(gate.get("needs"))) != {"macos-arm64", "macos-arm64-fallback"}:
    bad.append("aa) job 'macos' does not wait for both macOS builds")
expr = next((str(st.get("env", {}).get("MACOS_BUILD", "")) for st in gate.get("steps", []) if "MACOS_BUILD" in st.get("env", {})), "")
m = re.fullmatch(r"\$\{\{(.*)\}\}", expr.strip())
for first, second, want in [("success", "skipped", "success"), ("abandoned", "success", "success"),
                            ("failure", "success", "success"), ("abandoned", "abandoned", "abandoned"),
                            ("failure", "failure", "failure"), ("skipped", "skipped", "skipped"),
                            ("cancelled", "cancelled", "cancelled")]:
    got = None
    if m:
        py = (m.group(1).replace("needs.macos-arm64-fallback.result", repr(second))
              .replace("needs.macos-arm64.result", repr(first)).replace("&&", " and ").replace("||", " or "))
        try:
            got = eval(py, {"__builtins__": {}})
        except Exception:
            got = None
    if got != want:
        bad.append(f"aa) job 'macos' sees the builds xcode-27={first} macos-26={second} as {got!r}, want {want!r}")
        break
print("\n".join(bad))
EOF
)
[ -z "$out" ] || fail "$out"
# w) The local secret scan is CI's: scripts/fetch-gitleaks.sh pins the version and
# Linux x64 checksum that codeql.yml downloads.
ql=$(cat .github/workflows/codeql.yml)
for k in GITLEAKS_VERSION GITLEAKS_SHA256; do
  v=$(printf '%s\n' "$ql" | sed -n "s/^ *$k: \"\{0,1\}\([0-9a-f.]*\)\"\{0,1\}.*/\1/p" | head -1)
  if [ -z "$v" ] || ! grep -q "$v" scripts/fetch-gitleaks.sh; then fail "w) scripts/fetch-gitleaks.sh does not pin codeql.yml's $k ($v)"; fi
done
#    The push hook installs the scanner first and stops without one: check.sh only
#    leaves the scan out, and a finding then showed first on GitHub.
for case in "0 0 runs" "1 0 runs" "1 1 stops"; do
  read -r rc_fetch missing want <<<"$case"
  T=$(mktemp -d); mkdir -p "$T/scripts" "$T/.githooks" "$T/bin"
  git init -q "$T"; cp .githooks/pre-push "$T/.githooks/"; cp scripts/fetch-codeql.sh "$T/scripts/"
  echo "TAPKVM_TOOLS='$T/tools'" > "$T/scripts/paths.sh"
  printf '#!/bin/sh\necho fetched >> "%s/log"\nexit %s\n' "$T" "$rc_fetch" > "$T/scripts/fetch-gitleaks.sh"
  printf '#!/bin/sh\necho gate >> "%s/log"\n' "$T" > "$T/scripts/check.sh"
  [ "$missing" = 1 ] || { printf '#!/bin/sh\n' > "$T/bin/gitleaks"; chmod +x "$T/bin/gitleaks"; }
  chmod +x "$T"/scripts/*.sh
  for t in git bash sh sed dirname; do ln -s "$(command -v "$t")" "$T/bin/$t"; done
  (cd "$T" && PATH="$T/bin" bash .githooks/pre-push >/dev/null 2>&1) && got=runs || got=stops
  [ "$(head -1 "$T/log" 2>/dev/null)" = fetched ] || fail "w) .githooks/pre-push does not install the secret scanner first"
  [ "$got" = "$want" ] || fail "w) pre-push with fetch result $rc_fetch, scanner missing=$missing: the gate $got, want: $want"
  rm -rf "$T"
done
# z) Local code scanning is CI's: scripts/fetch-codeql.sh pins the codeql-action
# commit that codeql.yml uses (its bundle is that action's), and nothing else.
pin=$(sed -n 's/^CODEQL_ACTION="\([0-9a-f]*\)"/\1/p' scripts/fetch-codeql.sh)
used=$(grep -oE 'github/codeql-action/[a-z]+@[0-9a-f]+' .github/workflows/codeql.yml | sed 's/.*@//' | sort -u)
[ -n "$pin" ] && [ "$used" = "$pin" ] || fail "z) scripts/fetch-codeql.sh pins codeql-action $pin, codeql.yml uses: $used"
# m) build-all.sh: the Windows targets need and build only the viewer.
grep -q '^    \*windows\*) echo tapkvm-client.exe ;;$' scripts/build-all.sh || fail "m) build-all.sh: a Windows target needs more than tapkvm-client.exe"
grep -q '^    SERVER=""$' scripts/build-all.sh || fail "m) build-all.sh builds the server for Windows"
! grep -v '^\s*#' scripts/lib/check-windows.sh | grep -q 'tapkvm-server' || fail "m) check-windows.sh compiles the server for Windows"
n=14

# q) The previous release: the newest lower version, from the same script as test-distros.sh.
[ -f scripts/lib/prev-release.sh ] || fail "q) no scripts/lib/prev-release.sh"
pr() { printf '%s\n' "${@:3}" | bash scripts/lib/prev-release.sh "$1" "$2"; }
for c in "server|1.0.17||v1.0.17" "server|1.0.18|v1.0.17|v1.0.17 v1.0.18" "client|1.0.10|v1.0.9|v1.0.9 v1.0.10 v1.0.11" \
         "server|1.1.0|v1.0.17|v1.0.17 v1.0.9 v1.1.0-rc1" "server|1.0.18|1.0.17|1.0.17 v1.0.16" "server|1.0.1||" \
         "client|2.0.0|v1.10.0|v1.9.0 v1.10.0 v2.0.0" "server|1.3.1|v1.3.0|v1.3.0 client-v1.4.0 server-v1.3.1" \
         "client|1.4.0|v1.3.0|v1.3.0 server-v1.3.9 client-v1.4.0" "server|1.3.10|server-v1.3.9|v1.3.0 server-v1.3.9 server-v1.3.10 client-v1.3.9" \
         "server|1.4.1|v1.4.0|v1.3.0 server-v1.4.0 client-v1.4.0 v1.4.0" "client|1.4.0|v1.3.0|v1.3.0 server-v1.4.0 client-v1.4.0 v1.4.0" \
         "client|1.5.0|client-1.4.0|1.3.0 client-1.4.0 server-1.4.9 client-1.4.1-snapshot.abc" "client|1.3.0||v1.3.0"; do
  IFS='|' read -r part v want tags <<<"$c"
  # shellcheck disable=SC2086  # the tags, one per word
  got=$(pr "$part" "$v" $tags) || fail "q) prev-release.sh $part $v failed"
  [ "$got" = "$want" ] || fail "q) previous release of $part $v among '$tags': got '$got', want '${want:-none}'"
done
step=$(python3 -c '
import yaml
for s in yaml.safe_load(open(".github/workflows/ci.yml"))["jobs"]["distros"]["steps"]:
    if "gh release download" in s.get("run", ""): print(s["run"])')
grep -q 'scripts/lib/prev-release.sh' <<<"$step" || fail "q) the upgrade test does not pick the previous release with scripts/lib/prev-release.sh"
# A tag with no release (1.1.3: no macOS runner, so not released) is not a
# previous release: pick from the published releases, not from the tags.
grep -q 'gh release list' <<<"$step" || fail "q) the upgrade test picks the previous release from the tags, not the published releases"
grep -q "git tag -l 'v\*' | scripts/lib/prev-release.sh" <<<"$step" && fail "q) the upgrade test reads the tags (a tag can have no release)"
! grep -q 'git describe' <<<"$step" || fail "q) the upgrade test still takes the newest tag (git describe), even the build's own version"
for p in server client; do grep -q "for p in server client" <<<"$step" || fail "q) the upgrade test does not look for the previous $p release"; done
grep -q 'prev-release.sh' scripts/test-distros.sh || fail "q) test-distros.sh does not pick the previous release with scripts/lib/prev-release.sh"
n=$((n + 1))

# f) The ignore file of gitleaks: "commit:path:rule:line", each under a comment.
if [ -f .gitleaksignore ]; then
  if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
    fail "f) this is a shallow clone, so the commits .gitleaksignore names can't be checked: fetch the whole history (git fetch --unshallow)"
  fi
  prev=""
  while IFS= read -r l; do
    case "$l" in
      ''|'#'*) prev=$l; continue ;;
    esac
    [ -n "$prev" ] || fail "f) .gitleaksignore: no reason above '$l'"
    IFS=: read -r c p rule line <<<"$l"
    [ -n "$c" ] && [ -n "$p" ] && [ -n "$rule" ] && [[ "$line" =~ ^[0-9]+$ ]] || fail "f) .gitleaksignore: '$l' is not commit:path:rule:line"
    git cat-file -e "$c^{commit}" 2>/dev/null || fail "f) .gitleaksignore: $c is not a commit here"
    git cat-file -e "$c:$p" 2>/dev/null || fail "f) .gitleaksignore: $p is not in $c"
  done < .gitleaksignore
fi
n=$((n + 1))
echo "workflows: $n checks passed"
