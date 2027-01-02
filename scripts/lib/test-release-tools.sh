#!/usr/bin/env bash
# Test of the scripts around a release: scripts/release-check.sh, release-github.sh,
# release-macos.sh, release.sh and clean-stale.sh --after-release. It goes through the three
# kinds of release (server only, clients only, full with the joint release), from the checks to
# the publish command. All is in a temporary folder and without a network: gh, ssh, scp, docker
# and cargo are stand-ins, GitHub's git is a local bare repository, and the "Mac" is a folder.
# Cases:
#  a) each job of ci.yml is a check on this PC or in the list of jobs that a PC cannot do, for
#     the server and the clients. Each script that such a job runs is called here too
#  b) each script takes the parts that have a meaning for it, and says why it refuses the others
#  c) server only: the checks, main and code scanning, the tag, the builds, the draft, publish.
#     No client file, no macOS step, and "Latest" stays
#  d) clients only: GitHub gives no macOS runner, so the disk image comes from a Mac. The rule:
#     never while GitHub still builds, and never when GitHub made the disk image
#  e) the joint release of two parts that were published at different times
#  f) the full release: both parts with one version, then the joint release, which is "Latest".
#     Here GitHub makes the disk image
#  g) what is wrong in a draft is named: a file too few or too many, other notes, provenance
#  h) main: a scan that fails, an open alert, and work that is not on GitHub stop the tag
#  i) the Mac: a changed tree, a copy with another checksum. It removes only its own folder
#  j) after a release: only named files of TapKVM go, only with --delete, and none that a process uses
#  k) two different versions get no joint release
#  m) a release that this PC and a Mac build: the tests on the Mac before the tag, the files that
#     only GitHub makes, the drafts, no publishing without --publish, and after a fault it goes on
#     at the same step. Then a device gets the public release, and its Pico the new firmware
#  Also: a question that GitHub does not answer never counts as a good answer (d, g)
#  l) no secret is in the output, a log file, a release or the arguments of a program
set -euo pipefail
cd "$(dirname "$0")/../.."
REPO=$PWD
T=$(mktemp -d); trap 'rm -rf "${T:?}"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
for s in release-check release-github release-macos release-here update-device; do [ -x "$REPO/scripts/$s.sh" ] || fail "no scripts/$s.sh"; done
python3 -c 'import yaml' 2>/dev/null || fail "python3 with PyYAML is needed (apt install python3-yaml)"

# a) The steps and ci.yml.
scripts/release-check.sh --list > "$T/list" || fail "a) release-check.sh --list failed"
python3 - "$T/list" <<'PY' || fail "a) release-check.sh does not cover ci.yml (above)"
import re, sys, yaml
bad, here, cannot = [], {}, {}
for line in open(sys.argv[1]):
    kind, name, parts, jobs = [x.strip() for x in line.split("|")][:4]
    for p in parts.split():
        for j in jobs.replace("-", "", 1).split() if jobs == "-" else jobs.split():
            (here if kind == "step" else cannot).setdefault(p, set()).add(j)
jobs = yaml.safe_load(open(".github/workflows/ci.yml"))["jobs"]
listed = lambda x: [x] if isinstance(x, str) else list(x or [])
def closure(job):
    seen, todo = set(), [job]
    while todo:
        j = todo.pop()
        if j not in seen:
            seen.add(j); todo += listed(jobs[j].get("needs"))
    return seen
for p in ("server", "client"):
    want, have = closure("release-" + p), here.get(p, set()) | cannot.get(p, set())
    bad += [f"the job '{j}' of a {p} tag is not a step and not in the list of jobs that a PC cannot do" for j in sorted(want - have)]
    bad += [f"'{j}' is listed for the {p}, but a {p} tag has no such job" for j in sorted(have - want)]
    bad += [f"'{j}' is a step for the {p} and also a job that a PC cannot do" for j in sorted(here.get(p, set()) & cannot.get(p, set()))]
# A job that no release needs also runs on a tag, and a release would not wait for it.
known = closure("release-server") | closure("release-client")
bad += [f"the job '{j}' is in no release: add it to the 'needs' of release-server or release-client" for j in sorted(set(jobs) - known)]
# Each script that a covered job runs is called here, or by the gate (check.sh).
ours = open("scripts/release-check.sh").read() + open("scripts/check.sh").read()
# These prepare the computer of GitHub, or give a value to another script.
other = {"scripts/bootstrap.sh", "scripts/lib/version.sh", "scripts/lib/prev-release.sh"}
for j in sorted(set().union(*here.values())):
    for st in jobs[j].get("steps", []):
        for s in re.findall(r"scripts/[\w/.-]+\.sh", re.sub(r"(?m)^\s*#.*$|\s#\s.*$", "", str(st.get("run", "")))):
            if s not in ours and s not in other:
                bad.append(f"the job '{j}' runs {s}, and no step here does")
            for sub in ("verify-deb", "verify-rpm", "--lint"):
                if s + " " + sub in str(st.get("run", "")) and s + " " + sub not in ours:
                    bad.append(f"the job '{j}' runs {s} {sub}, and no step here does")
print("\n".join(bad)); sys.exit(1 if bad else 0)
PY
ok

# --- the stand-ins -------------------------------------------------------------------------
# The marks: each one is a false secret. l) looks for them everywhere.
MARK=MARKED-FALSE-SECRET
H="$T/home"; B="$T/bin"; W="$T/w"; G="$T/github"; MAC="$T/mac"; OUT="$T/out"; ARGS="$T/args.log"
mkdir -p "$H/.config/tapkvm" "$B" "$W" "$G/rel" "$MAC/bin" "$OUT" "$T/tmp"
printf '%s-release-key\n' "$MARK" > "$H/.config/tapkvm/release-key.pk8"; chmod 600 "$H/.config/tapkvm/release-key.pk8"
printf '%s-keystore\n' "$MARK" > "$H/.config/tapkvm/android-release.keystore"; chmod 600 "$H/.config/tapkvm/android-release.keystore"
export HOME="$H" XDG_CACHE_HOME="$H/.cache" TMPDIR="$T/tmp" G ARGS MAC MARK
unset TAPKVM_CACHE CARGO_TARGET_DIR TAPKVM_RELEASE_KEY TAPKVM_REPO CI
export GH_TOKEN="$MARK-gh" GITHUB_TOKEN="$MARK-github" TAPKVM_RELEASE_KEY_B64="$MARK-key64" TAPKVM_ANDROID_KEYSTORE_PASS="$MARK-pass"
export GIT_CONFIG_NOSYSTEM=1 GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
export TAPKVM_RELEASE_POLL=0.05 TAPKVM_DEVICE_POLL=0
CACHE="$H/.cache/tapkvm"
: > "$ARGS"

cat > "$B/gh" <<'STUB'
#!/usr/bin/env bash
# GitHub is the folder $G: rel/<tag>/ (files), rel/<tag>.{draft,title,body}, latest, runs.json,
# jobs-<run>.json, artifacts/<run>/<name>/, alerts-<kind>.json, attest/<sha256>, secrets, variables.
set -euo pipefail
printf 'gh %s\n' "$*" >> "$ARGS"
[ ! -x "$G/on-call" ] || "$G/on-call" "$*"
JQ=. A=(); while [ $# -gt 0 ]; do case "$1" in --jq|-q) JQ=$2; shift 2 ;; *) A+=("$1"); shift ;; esac; done
set -- "${A[@]}"
opt() { local w=$1 i; shift; for ((i = 1; i <= $#; i++)); do [ "${!i}" != "$w" ] || { i=$((i + 1)); echo "${!i}"; return; }; done; }
gone() { echo '{"message":"Not Found","status":"404"}'; echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
case "$1 ${2:-}" in
  "auth status") echo "Logged in, Token: $MARK-gh"; [ ! -e "$G/signed-out" ] ;;
  "auth token") echo "$MARK-gh" ;;
  "api "*)
    p=${2#repos/example/tapkvm}; [ "$p" != "$2" ] || { echo "wrong repository: $2" >&2; exit 1; }
    case "$p" in
      "") echo '{"permissions":{"push":true}}' ;;
      /releases/latest) jq -n --arg t "$(cat "$G/latest")" '{tag_name:$t}' ;;
      /releases\?*) for f in "$G"/rel/*.draft; do t=$(basename "$f" .draft); jq -n --arg t "$t" --argjson d "$(cat "$f")" '{tag_name:$t,draft:$d,prerelease:false}'; done | jq -s . ;;
      /actions/secrets*) jq -R . "$G/secrets" | jq -s '{secrets:map({name:.})}' ;;
      /actions/variables*) jq -R . "$G/variables" | jq -s '{variables:map({name:.})}' ;;
      /actions/runs/*/jobs*) p=${p#/actions/runs/}; cat "$G/jobs-${p%%/*}.json" ;;
      /attestations/sha256:*) f="$G/attest/${p##*:}"; [ -e "$f" ] || gone; cat "$f" ;;
      /*/alerts\?*) p=${p#/}; f="$G/alerts-${p%%/*}.json"; [ -e "$f" ] || gone; cat "$f" ;;
      *) gone ;;
    esac | jq -r "$JQ" ;;
  "run list") # by --workflow and --branch
    b=$(opt --branch "$@"); w=$(opt --workflow "$@")
    jq --arg b "$b" --arg w "${w%.yml}" 'map(select((.workflow == $w) and ($b == "" or .headBranch == $b)))' "$G/runs.json" | jq -r "$JQ" ;;
  "run cancel") jq --argjson i "$3" 'map(if .databaseId == $i then .status = "completed" | .conclusion = "cancelled" else . end)' "$G/runs.json" > "$G/runs.new"; mv "$G/runs.new" "$G/runs.json" ;;
  "run download") d=$(opt -D "$@"); s=$G/artifacts/$3/$(opt -n "$@"); [ -d "$s" ] || { echo "no artifact" >&2; exit 1; }; mkdir -p "$d"; cp -r "$s/." "$d/" ;;
  "release list") for f in "$G"/rel/*.draft; do [ "$(cat "$f")" = true ] || jq -n --arg t "$(basename "$f" .draft)" '{tagName:$t}'; done | jq -s . | jq -r "$JQ" ;;
  "release view") t=$3; [ -e "$G/rel/$t.draft" ] || { echo "release not found" >&2; exit 1; }
    (cd "$G/rel/$t" && printf '%s\n' *) | jq -R '{name:.}' | jq -s --argjson d "$(cat "$G/rel/$t.draft")" --rawfile b "$G/rel/$t.body" '{isDraft:$d,assets:.,body:$b}' | jq -r "$JQ" ;;
  "release download") t=$3; [ -d "$G/rel/$t" ] || { echo "release not found" >&2; exit 1; }; d=$(opt -D "$@"); mkdir -p "$d"; shift 3; pats=()
    while [ $# -gt 0 ]; do [ "$1" != -p ] || { pats+=("$2"); shift; }; shift; done; [ ${#pats[@]} -gt 0 ] || pats=("*")
    shopt -s nullglob; for p in "${pats[@]}"; do for f in "$G/rel/$t"/$p; do cp "$f" "$d/"; done; done ;;
  "release create") t=$3; [ ! -e "$G/rel/$t.draft" ] || exit 1; case " $* " in *" --draft "*) ;; *) echo "not a draft" >&2; exit 1 ;; esac; case " $* " in *" --latest=false "*) ;; *) echo "it can become Latest" >&2; exit 1 ;; esac
    mkdir "$G/rel/$t"; cp "$(opt --notes-file "$@")" "$G/rel/$t.body"; opt --title "$@" > "$G/rel/$t.title"
    shift 3; while [ $# -gt 0 ]; do case "$1" in --title|--notes-file|-R) shift ;; -*) ;; *) cp "$1" "$G/rel/$t/" ;; esac; shift; done; echo true > "$G/rel/$t.draft" ;;
  "release edit") t=$3; for a in "$@"; do case "$a" in --draft=false) echo false > "$G/rel/$t.draft" ;; --latest) echo "$t" > "$G/latest" ;; esac; done; opt --title "$@" > "$G/rel/$t.title" ;;
  *) echo "the stand-in for gh does not know: $*" >&2; exit 1 ;;
esac
STUB
cat > "$B/cargo" <<'STUB'
#!/usr/bin/env bash
# The public key of a private one is its sha256. A signature is the sha256 of that and the file.
set -euo pipefail
printf 'cargo %s\n' "$*" >> "$ARGS"
sig() { { echo "$1"; cat "$2"; } | sha256sum | cut -d' ' -f1; }
case "${1:-} ${2:-}" in
  "xtask sign") k="$HOME/.config/tapkvm/release-key.pk8"; [ "${4:-}" != --key ] || k=$5; sig "$(sha256sum < "$k" | cut -d' ' -f1)" "$3" > "$3.sig" ;;
  "xtask verify-sig") [ "$(sig "$(cat deploy/update-keys/k.pub)" "$3")" = "$(cat "$3.sig")" ] || { echo "bad signature" >&2; exit 1; } ;;
  "xtask bundle") while [ $# -gt 1 ]; do shift; done; echo pkg > "$1" ;;
  "xtask sbom") [ "${3:-}" != -o ] || echo '{"metadata":{"component":{}}}' > "$4" ;;
  "test "*) [ ! -e "$HOME/tests-fail" ] || { echo "test result: FAILED. 1 failed"; exit 1; } ;;
  +*" fuzz") [ "$3" != list ] || echo target_one ;;
esac
STUB
cat > "$B/git" <<STUB
#!/usr/bin/env bash
printf 'git %s\n' "\$*" >> "\$ARGS"
# With the file no-remove, "git worktree add" makes the folder and then reports a fault.
if [ -e "$T/no-remove" ] && [ "\$1 \$2" = "worktree add" ]; then "$(command -v git)" "\$@"; exit 1; fi
exec "$(command -v git)" "\$@"
STUB
cat > "$B/docker" <<'STUB'
#!/usr/bin/env bash
printf 'docker %s\n' "$*" >> "$ARGS"
case "$1 ${2:-}" in
  "images "*) printf '%s\n' tapkvm-cross:1 tapkvm:e2e debian:13 other/tapkvm:1 nottapkvm:2 ;;
  "volume ls") printf '%s\n' tapkvm-pkgcache-apt-debian-13 other-data ;;
esac
STUB
# shellcheck disable=SC2016
printf '#!/bin/sh\necho "rustup $*" >> "$ARGS"\n[ "$1" != toolchain ] || echo "nightly-2026-12-01-x86_64-unknown-linux-gnu"\n' > "$B/rustup"
# The processes of the PC are the lines "<name> <command line>" of $T/processes.
: > "$T/processes"
cat > "$B/pgrep" <<STUB
#!/usr/bin/env bash
full=0; while [ \$# -gt 1 ]; do case "\$1" in -u) shift ;; -f) full=1 ;; -x) ;; esac; shift; done
if [ "\$full" = 1 ]; then cut -d' ' -f2- "$T/processes" | grep -E -- "\$1"; else cut -d' ' -f1 "$T/processes" | grep -xE -- "\$1"; fi
STUB
# The Mac: commands run in the folder $MAC, whose git finds GitHub's repository in $T/origin.git.
cat > "$B/ssh" <<'STUB'
#!/usr/bin/env bash
printf 'ssh %s\n' "$*" >> "$ARGS"
while [ $# -gt 0 ]; do case "$1" in -o) shift 2 ;; *) break ;; esac; done
# The device is the folder $MAC.box. Its programs are in bin, and its server has the version in the file "version".
if [ "$1" = me@box.example ]; then shift; cd "$MAC.box"; exec env -i HOME="$MAC.box" PATH="$MAC.box/bin:$PATH" ARGS="$ARGS" bash -c "$*"; fi
[ "$1" = me@mac.example ] || { echo "ssh: no such host $1" >&2; exit 255; }
shift; [ ! -e "$MAC.down" ] || exit 255
cd "$MAC"; exec env -i HOME="$MAC" PATH="$MAC/bin:$PATH" ARGS="$ARGS" MARK="$MARK" GIT_CONFIG_COUNT=1 \
  GIT_CONFIG_KEY_0="url.$MAC.origin.insteadOf" GIT_CONFIG_VALUE_0=https://github.com/example/tapkvm bash -c "$*"
STUB
cat > "$B/scp" <<'STUB'
#!/usr/bin/env bash
printf 'scp %s\n' "$*" >> "$ARGS"
while [ $# -gt 2 ]; do shift; done
case "$2" in me@box.example:*) cp "$1" "${2#*:}"; exit ;; esac
cp "${1#me@mac.example:}" "$2"; [ ! -e "$MAC.bad-copy" ] || echo x >> "$2"
STUB
printf '#!/bin/sh\nshift\nexec "$@"\n' > "$MAC/bin/caffeinate"
printf '#!/bin/sh\nshift 2\nexec sha256sum "$@"\n' > "$MAC/bin/shasum"
mkdir -p "$MAC.box/bin"; echo "1.9.0 1.9.0" > "$MAC.box/version"
# shellcheck disable=SC2016
printf '#!/bin/sh\n[ "$1" != -n ] || shift\nexec "$@"\n' > "$MAC.box/bin/sudo"
# shellcheck disable=SC2016
printf '#!/bin/sh\necho "${BOX_ARCH:-amd64}"\n' > "$MAC.box/bin/dpkg"
# shellcheck disable=SC2016
printf '#!/bin/sh\n[ ! -e "$HOME/stopped" ]\n' > "$MAC.box/bin/systemctl"
cat > "$MAC.box/bin/apt-get" <<'STUB'
#!/usr/bin/env bash
echo "apt-get $*" >> "$ARGS"; f=${*: -1}; [ -f "$f" ] || exit 1
v=${f##*tapkvm-server_}; read -r _ fw < "$HOME/version"; echo "${v%%_*} $fw" > "$HOME/version"
STUB
cat > "$MAC.box/bin/tapkvm-server" <<'STUB'
#!/usr/bin/env bash
echo "tapkvm-server $*" >> "$ARGS"; read -r v fw < "$HOME/version"
case "$*" in
  --version) echo "tapkvm-server $v" ;;
  "admin kvm status") [ -e "$HOME/no-pico" ] || [ "$v" = "$fw" ] || echo "         Install it with: admin kvm firmware --update" ;;
  "admin kvm firmware --update") echo "$v $v" > "$HOME/version"; echo "The Pico now runs firmware $v." ;;
esac
STUB
chmod +x "$B"/* "$MAC"/bin/* "$MAC.box"/bin/*

# --- the repository, with 1.9.0 of both parts public ----------------------------------------
cd "$W"
mkdir -p scripts/lib crates/tapkvm-{server,client,pkg} android ios packaging deploy/update-keys docs firmware/tapkvm-hid-bridge fuzz docker tests/e2e .github/workflows
cp "$REPO"/scripts/{release,release-check,release-github,release-macos,release-here,update-device,clean-stale,paths,macos-release-files}.sh scripts/
cp "$REPO"/scripts/lib/{version,prev-release,dist,release-lib}.sh scripts/lib/
cp "$REPO/.github/workflows/ci.yml" .github/workflows/
: > scripts/rust-env.sh
# What the checks run: each stand-in writes its name. FAIL_STEP names one that fails.
for s in check test-compat test-distros test-client-floor test-arm-packages test-tunnel-unit test-restore test-client-update-unit test-package-record build-android lib/check-macos lib/check-windows lib/check-attribution lib/check-versions lib/check-docs ../tests/e2e/split-updates ../tests/e2e/moved-box; do
  # shellcheck disable=SC2016  # for the stand-in
  printf '#!/usr/bin/env bash\necho "${0##*/} $*" >> "$ARGS"; echo "${0##*/} $*"\n[ "${FAIL_STEP:-}" != "${0##*/}" ] || { echo "this check failed" >&2; exit 1; }\n' > "scripts/$s.sh"
done
cat > scripts/build-all.sh <<'STUB'
#!/usr/bin/env bash
echo "${0##*/} $*" >> "$ARGS"
s=$(scripts/lib/version.sh server); c=$(scripts/lib/version.sh client)
for p in linux-armv7 linux-aarch64 linux-riscv64 linux-x86_64 windows-x64 windows-arm64; do
  d=dist/prod/bin/$p; mkdir -p "$d"; printf 'prod\nfeatures=\nversion=%s\nclient_version=%s\n' "$s" "$c" > "$d/VARIANT"
  for f in tapkvm-server tapkvm-client tapkvm-client-compat; do printf '#!/bin/sh\necho "%s"\n' "$f" > "$d/$f"; chmod +x "$d/$f"; done
  case "$p" in windows-*) rm "$d"/tapkvm-*; echo exe > "$d/tapkvm-client.exe" ;; linux-riscv64) rm "$d"/tapkvm-client* ;; esac
done
STUB
cat > scripts/package.sh <<'STUB'
#!/usr/bin/env bash
echo "${0##*/} $*" >> "$ARGS"
# Into a release folder: all packages except the .rpm of the server, which a release then misses.
if [ "$1" != all ]; then
  p="" d=""; while [ $# -gt 0 ]; do case "$1" in --part) p=$2 ;; --out) d=$2 ;; esac; shift; done
  [ -n "$d" ] || exit 0
  v=$(scripts/lib/version.sh "${p:-client}")
  if [ "$p" = server ]; then echo deb > "$d/tapkvm-server_${v}_amd64.deb"
  else for f in _${v}_amd64.deb -$v-1.x86_64.rpm -$v-linux-x86_64.tar.gz -$v-windows-x64.zip -$v-windows-arm64.zip; do echo "$f" > "$d/tapkvm-client$f"; done; fi
  exit 0
fi
mkdir -p dist/prod/packages; for p in server client; do echo "$p of $(git rev-parse HEAD)" > "dist/prod/packages/tapkvm-${p}_$(scripts/lib/version.sh "$p")_amd64.deb"; done
STUB
cat > scripts/build-firmware.sh <<'STUB'
#!/usr/bin/env bash
echo "${0##*/} $*" >> "$ARGS"; [ "${1:-}" != --check ] || exit 0
[ "${1:-}" != --sign ] || { mkdir -p firmware/signed; scripts/lib/version.sh server > firmware/signed/pico.bin; exit 0; }
mkdir -p dist/prod/firmware; for x in pico.uf2 pico2.uf2 arduino.ino licenses.txt; do echo "$x" > "dist/prod/firmware/tapkvm-hid-bridge-$(scripts/lib/version.sh server)-$x"; done
echo "// Version $(scripts/lib/version.sh server)." > "dist/prod/firmware/tapkvm-hid-bridge-$(scripts/lib/version.sh server)-arduino.ino"
STUB
cat > scripts/build-macos.sh <<'STUB'
#!/usr/bin/env bash
echo "${0##*/} $* cache=${TAPKVM_CACHE:-none}" >> "$ARGS"; [ "${1:-}" != --check ] || exit 0
[ ! -e "$HOME/build-fails" ] || { echo "error: the compiler stopped"; exit 1; }
[ ! -e "$HOME/tree-changes" ] || echo changed >> README.md
d=dist/prod/bin/macos-apple-silicon; mkdir -p "$d"; echo "disk image of $(git rev-parse HEAD)" > "$d/TapKVM-$(scripts/lib/version.sh client).dmg"
STUB
chmod +x scripts/*.sh scripts/lib/*.sh tests/e2e/*.sh
printf '[workspace.package]\nversion = "1.3.0"\n' > Cargo.toml; : > Cargo.lock
for p in crates/tapkvm-server crates/tapkvm-client android ios firmware/tapkvm-hid-bridge; do printf '[package]\nname = "%s"\nversion = "1.9.0"\n' "${p##*/}" > "$p/Cargo.toml"; done
printf 'name = "tapkvm-hid-bridge"\nversion = "1.9.0"\n' > firmware/tapkvm-hid-bridge/Cargo.lock; printf 'name = "tapkvm-server"\nversion = "1.9.0"\n' > fuzz/Cargo.lock
echo 'PROJECT_REPO=example/tapkvm' > packaging/project.env; echo guide > docs/PLATFORMS.md; echo x | tee README.md LICENSE > THIRD_PARTY_NOTICES.md
sha256sum < "$H/.config/tapkvm/release-key.pk8" | cut -d' ' -f1 > deploy/update-keys/k.pub
printf '/dist\n/target\n' > .gitignore
for p in server client; do printf '# Changelog\n\n## [Unreleased]\n\n- a %s change\n\n## [1.9.0] - 2026-01-01\n\n- old\n' "$p" > "CHANGELOG-$p.md"; done
export PATH="$B:$PATH"
q() { command git -c init.defaultBranch=main "$@"; }
q init -q . && q add -A && q commit -qm "Release client 1.9.0" && for t in server-v1.9.0 client-v1.9.0 v1.9.0; do q tag -a "$t" -m x; done
q init -q --bare "$T/mac.origin" && q remote add origin "$T/mac.origin" && q push -q origin main --tags

release_files() { # release_files server|client VERSION: the names of a release, without its lists
  if [ "$1" = server ]; then echo "tapkvm-$2-x86_64-unknown-linux-musl.tapkvmpkg tapkvm-server_$2_amd64.deb tapkvm-server-$2-1.x86_64.rpm tapkvm-hid-bridge-$2-pico.uf2 tapkvm-hid-bridge-$2-pico2.uf2 tapkvm-hid-bridge-$2-arduino.ino tapkvm-hid-bridge-$2-licenses.txt"
  else echo "tapkvm-client_$2_amd64.deb tapkvm-client-$2-1.x86_64.rpm tapkvm-client-$2-linux-x86_64.tar.gz tapkvm-client-$2-windows-x64.zip tapkvm-client-$2-windows-arm64.zip"; fi
}
folder() { # folder DIR server|client VERSION COMMIT: the signed folder that the job "cross" makes
  local f; mkdir -p "$1"
  for f in $(release_files "$2" "$3") "tapkvm-$2-$3-sbom.cdx.json"; do echo "$f" > "$1/$f"; done
  echo guide > "$1/PLATFORMS.md"
  { if [ "$2" = server ]; then echo "# TapKVM server $3"; else echo "# TapKVM clients $3"; fi; echo
    sed -n "/^## \\[$3\\]/,/^## \\[[^$]*/{/^## \\[/d;p}" "CHANGELOG-$2.md"; } > "$1/RELEASE-NOTES.md"
  jq -n --arg p "$2" --arg v "$3" --arg c "$4" '{release_format:1,part:$p,version:$v,tag:($p + "-v" + $v),commit:$c[0:12],snapshot:false}' > "$1/RELEASE.json"
  sums "$1"
}
sums() { (cd "$1" && for f in *; do case "$f" in SHA256SUMS*|*.dmg|*.apk) ;; *) sha256sum -- "$f" ;; esac; done > SHA256SUMS); cargo xtask sign "$1/SHA256SUMS"; }
desktop_sums() { (cd "$1" && for f in *.zip *-setup.exe *.dmg *.apk; do [ ! -e "$f" ] || sha256sum -- "$f"; done > SHA256SUMS-desktop); cargo xtask sign "$1/SHA256SUMS-desktop"; }
attest() { # attest FILE TAG COMMIT
  local s; s=$(sha256sum < "$1" | cut -d' ' -f1); mkdir -p "$G/attest"
  jq -n --arg s "$s" --arg t "refs/tags/$2" --arg c "$3" '{subject:[{digest:{sha256:$s}}],predicate:{buildDefinition:{externalParameters:{workflow:{ref:$t,path:".github/workflows/ci.yml",repository:"https://github.com/example/tapkvm"}},resolvedDependencies:[{digest:{gitCommit:$c}}]}}} | @base64' \
    | jq '{attestations:[{bundle:{dsseEnvelope:{payload:.}}}]}' > "$G/attest/$s"
}
draft() { mv "$1" "$G/rel/$2"; echo true > "$G/rel/$2.draft"; echo "$2" > "$G/rel/$2.title"; printf '%s\r\n' "$(sed 's/$/\r/' "$G/rel/$2/RELEASE-NOTES.md")" > "$G/rel/$2.body"; }
RUN=100; echo '[]' > "$G/runs.json"
run() { # run WORKFLOW BRANCH COMMIT STATUS CONCLUSION: a new run, or the new state of the last one
  jq --arg w "$1" --arg b "$2" --arg c "$3" --arg s "$4" --arg r "$5" --argjson i "$RUN" \
    '[{databaseId:$i,workflow:$w,headBranch:$b,headSha:$c,status:$s,conclusion:$r,event:"push"}] + map(select(.databaseId != $i))' "$G/runs.json" > "$G/runs.new"; mv "$G/runs.new" "$G/runs.json"
}
job() { # job NAME CONCLUSION [no-runner]
  jq -n --arg n "$1" --arg c "$2" --argjson r "$([ -n "${3:-}" ] || [ "$2" = skipped ] && echo 0 || echo 7)" '{id:($n|length),name:$n,status:"completed",conclusion:$c,runner_id:$r,steps:(if $r == 0 then [] else [{}] end)}'
}
COMMON=("test" "distros (debian:13)" arm-packages attribution coverage e2e supply-chain fuzz cross)
# github_builds PART MACOS: what GitHub does with a tag. MACOS: ok, no-runner or failed.
github_builds() {
  local p=$1 mac=${2:-ok} v t c d j end=success; v=$(scripts/lib/version.sh "$p"); t="$p-v$v"; c=$(q rev-parse "$t^{commit}"); RUN=$((RUN + 1))
  [ "$(q ls-remote "$T/mac.origin" "refs/tags/$t^{}" | cut -f1)" = "$c" ] || fail "$t was not pushed"
  [ "$p" = server ] || [ "$mac" = ok ] || end=failure
  { for j in "${COMMON[@]}"; do job "$j" success; done
    if [ "$p" = server ]; then for j in desktop android macos client-floor release-client; do job "$j" skipped; done; job release-server success
    else
      for j in client-floor "desktop (windows)" android; do job "$j" success; done; job release-server skipped
      case "$mac" in
        ok) job macos-arm64 success; job macos-arm64-fallback skipped; job macos success; job release-client success ;;
        no-runner) job macos-arm64 cancelled no-runner; job macos-arm64-fallback cancelled no-runner; job macos failure; job release-client skipped ;;
        failed) job macos-arm64 failure; job macos-arm64-fallback cancelled no-runner; job macos failure; job release-client skipped ;;
      esac
    fi; } | jq -s '{jobs:.}' > "$G/jobs-$RUN.json"
  run ci "$t" "$c" completed "$end"
  d="$T/build-$RUN"; folder "$d" "$p" "$v" "$c"
  if [ "$p" = client ]; then
    local a="$G/artifacts/$RUN"; mkdir -p "$a"/{linux-and-pi/release,linux-and-pi/prod,android,windows-x64/p,windows-arm64/p,windows-setup-x64,windows-setup-arm64}
    cp -r "$d" "$a/linux-and-pi/release/client-$v"; echo "apk $v" > "$a/android/tapkvm-android-$v.apk"; echo test > "$a/android/tapkvm-android.apk"
    echo native > "$a/windows-x64/p/tapkvm-client-$v-windows-x64.zip"
    for j in x64 arm64; do echo "setup $j" > "$a/windows-setup-$j/tapkvm-client-$v-windows-$j-setup.exe"; done
    [ "$mac" = ok ] || return 0
    cp "$a"/windows-setup-*/* "$d/"
    cp "$a/android/tapkvm-android-$v.apk" "$d/"; echo "disk image of $c" > "$d/TapKVM-$v-macos-apple-silicon.dmg"; desktop_sums "$d"
  fi
  for j in "$d"/*.{deb,rpm,tapkvmpkg,uf2,tar.gz,zip,exe,dmg,apk}; do [ ! -e "$j" ] || attest "$j" "$t" "$c"; done
  draft "$d" "$t"
}
scan() { RUN=$((RUN + 1)); run codeql main "$(q rev-parse main)" completed "${1:-success}"; }
printf '%s\n' TAPKVM_RELEASE_KEY_B64 TAPKVM_ANDROID_KEYSTORE_B64 TAPKVM_ANDROID_KEYSTORE_PASS > "$G/secrets"; : > "$G/variables"
for k in code-scanning dependabot secret-scanning; do echo '[]' > "$G/alerts-$k.json"; done
echo v1.9.0 > "$G/latest"
for p in server client; do d="$T/old-$p"; folder "$d" "$p" 1.9.0 "$(q rev-parse HEAD)"; [ "$p" = server ] || { echo a > "$d/tapkvm-android-1.9.0.apk"; echo d > "$d/TapKVM-1.9.0-macos-apple-silicon.dmg"; for j in x64 arm64; do echo s > "$d/tapkvm-client-1.9.0-windows-$j-setup.exe"; done; desktop_sums "$d"; }; draft "$d" "$p-v1.9.0"; echo false > "$G/rel/$p-v1.9.0.draft"; done
mkdir "$G/rel/v1.9.0"; for p in server client; do cp "$G/rel/$p-v1.9.0"/* "$G/rel/v1.9.0/"; done; sums "$G/rel/v1.9.0"; echo false > "$G/rel/v1.9.0.draft"; echo x > "$G/rel/v1.9.0.body"

# r WANTED-EXIT-STATUS SCRIPT ARGS…: run it, keep what it says for l), and put it in $out.
c_=0
r() {
  local want=$1 rc=0; shift; c_=$((c_ + 1)); echo "== $*" > "$OUT/$c_"
  bash "scripts/$1" "${@:2}" >> "$OUT/$c_" 2>&1 || rc=$?
  out=$(cat "$OUT/$c_"); [ "$rc" = "$want" ] || fail "$WHERE) $*: exit status $rc, want $want: $out"
}
says() { grep -qE -- "$1" <<<"$out" || fail "$WHERE) not said: $1. It says: $out"; }
silent() { ! grep -qE -- "$1" <<<"$out" || fail "$WHERE) it says '$1': $out"; }
latest() { [ "$(cat "$G/latest")" = "$1" ] || fail "$WHERE) \"Latest\" is $(cat "$G/latest"), not $1"; }
# no_answer TEXT: GitHub does not answer the questions with TEXT, until "answers".
no_answer() { printf '%s\n' '#!/bin/sh' "case \"\$1\" in *\"$1\"*) echo \"gh: no connection\" >&2; exit 1 ;; esac" > "$G/on-call"; chmod +x "$G/on-call"; }
answers() { rm "$G/on-call"; }
mark() { MARKLINE=$(wc -l < "$ARGS"); }
ran() { tail -n "+$((MARKLINE + 1))" "$ARGS" | grep -qE -- "$1"; }

# b) The parts.
WHERE=b
for s in release-check release-github release-macos release-here update-device; do r 0 $s.sh --help; says "$s.sh"; silent '^(set |ROOT=)'; done
r 0 release-github.sh --help; for x in push-main alerts push-tag wait take-files check-draft make-draft secrets; do says "release-github.sh $x"; done
r 1 release-check.sh; says "server, client or full"
r 1 release-check.sh joint; says "joint release builds nothing"
r 1 release-github.sh wait joint; says "starts no build"
r 1 release-github.sh wait; says "server, client or full"
r 1 release-github.sh check-draft full; says "server, client or joint"
r 1 release-github.sh push-tag android; says "server, client, full or joint"
r 1 release-github.sh make-draft server x.dmg; says "no macOS file"
r 1 release-github.sh make-draft joint x.dmg; says "release.sh joint"
r 1 release-macos.sh server me@mac.example; says "no macOS file"
r 1 release-macos.sh joint me@mac.example; says "release.sh joint"
r 1 release-macos.sh client; says "<user>@<host>"
r 1 release-macos.sh client -oProxyCommand=x; says "<user>@<host>"
r 1 release-macos.sh test; says "<user>@<host>"
r 1 release-here.sh joint; says "server, client or full"
r 1 release-here.sh full; says "--mac <user>@<host>"
r 1 release-here.sh client --mac -oProxyCommand=x; says "<user>@<host>"
r 1 update-device.sh; says "<user>@<host>"
r 1 release-github.sh take-files server; says "client or full"
ok

# c) Server only.
WHERE=c
r 0 release.sh bump server 2.0.0 --no-tag
mark; r 0 release-check.sh server
for x in coverage attribution compat deny firmware-check windows-check build packages snapshot e2e split-updates restore distros arm-packages fuzz; do says "ok +[0-9]+s +$x"; done
silent "(ok|FAIL).*(android|client-floor)"; says "release-server"; silent "desktop"
ran '^check.sh --coverage --no-deny' || fail "c) the coverage run did not start"
ran '^build-android.sh|^test-client-floor.sh' && fail "c) a check of the clients ran for a server release"
prev=$(sed -n 's/^test-distros.sh .*--prev \([^ ]*\).*/\1/p' "$ARGS" | tail -1)
[ -f "$prev/tapkvm-server_1.9.0_amd64.deb" ] || fail "c) the previous release is not in $prev: $(ls "$prev")"
[ -z "$(ls dist/release 2>/dev/null)" ] || fail "c) the test folder stays: $(ls dist/release)"
cp -r "$prev" "$T/prev"; prev="$T/prev"
logs=$(sed -n 's/^logs: //p' <<<"$out" | tail -1); [ -s "$logs/coverage.log" ] && [ -s "$logs/summary.txt" ] || fail "c) no log files in ${logs:-no folder}"
# A check that fails is named, the others go on, and the run fails.
FAIL_STEP=test-arm-packages.sh r 1 release-check.sh server --prev "$prev"; says "FAIL.*arm-packages"; says "ok .*fuzz"; says "arm-packages\.log"
FAIL_STEP=check.sh r 1 release-check.sh server --prev "$prev"; says "FAIL.*coverage"; silent "ok .*build"
r 0 release-check.sh server --prev "$prev" --only attribution,arm-packages; silent "(ok|FAIL|not) .*coverage"
# Some steps are not the complete check: the summary names the others, and the next command is the complete run.
says "only these steps passed: attribution arm-packages$"; says "not the complete check"; says "[Nn]ot done:.* coverage .*distros"; says "Next: scripts/release-check.sh server$"; silent "all checks|push-main"
# Packages that somebody made again after the check are not those of the commit.
cp -r dist/prod/packages "$T/packages"; echo x >> dist/prod/packages/tapkvm-server_2.0.0_amd64.deb
mark; r 1 release-check.sh server --prev "$prev" --only attribution,arm-packages; says "arm-packages.*dist/prod"; says "only packages,attribution,arm-packages"; ran '^test-arm-packages.sh' && fail "c) a step ran with other packages"
rm -rf dist/prod/packages; mv "$T/packages" dist/prod/packages
# --prev needs the packages of each part of the release, of an older version.
mkdir "$T/prev-none" "$T/prev-server" "$T/prev-same"; cp "$prev"/tapkvm-server* "$T/prev-server/"
mark; r 1 release-check.sh server --prev "$T/prev-none"; says "tapkvm-server_<version>_amd64.deb"
echo x | tee "$T/prev-same/tapkvm-server_2.0.0_amd64.deb" > "$T/prev-same/tapkvm-server-2.0.0-1.x86_64.rpm"
r 1 release-check.sh server --prev "$T/prev-same"; says "tapkvm-server_2.0.0_amd64.deb.*older than 2.0.0"
cp "$prev"/tapkvm-server_* "$T/prev-same/"; r 1 release-check.sh server --prev "$T/prev-same"; says "more than one"
ran '^(check|test-distros).sh' && fail "c) a step ran with a wrong --prev"
echo x >> README.md; r 1 release-check.sh server; says "commit"; q checkout -q README.md
# A previous release that somebody changed is refused.
cp -r "$G/rel/server-v1.9.0" "$T/keep"; echo x >> "$G/rel/server-v1.9.0/tapkvm-server_1.9.0_amd64.deb"; cp "$G/rel/v1.9.0/tapkvm-server_1.9.0_amd64.deb" "$T/keep.deb"; echo x >> "$G/rel/v1.9.0/tapkvm-server_1.9.0_amd64.deb"
rm -rf "$CACHE/release/previous"; r 1 release-check.sh server --only distros; says "1.9.0"; says "checksums"
rm -rf "$G/rel/server-v1.9.0"; mv "$T/keep" "$G/rel/server-v1.9.0"; mv "$T/keep.deb" "$G/rel/v1.9.0/tapkvm-server_1.9.0_amd64.deb"
r 0 release.sh tag server
r 1 release-github.sh push-tag server; says "push-main"
# GitHub refuses merge commits on main. That shows before the long gate, not after it.
q checkout -q -b side HEAD~1; q commit -q --allow-empty -m "Side"; q checkout -q main; before=$(q rev-parse HEAD)
q merge -q --no-ff -m "A merge" side; mark; r 1 release-github.sh push-main; says "merge commit"; says "A merge"
ran '^git.* push ' && fail "c) a push started with a merge commit in main"
q reset -q --hard "$before"; q branch -q -D side
scan; mark; r 0 release-github.sh push-main; says "code scanning.*success"
[ "$(q ls-remote origin refs/heads/main | cut -f1)" = "$(q rev-parse HEAD)" ] || fail "c) main is not at GitHub"
[ -z "$(q ls-remote origin refs/tags/server-v2.0.0)" ] || fail "c) push-main pushed a tag"
ran 'push.*(--force|-f |--no-verify)' && fail "c) a forced push, or one without the hook"
r 1 release-github.sh wait server; says "push-tag server"
r 0 release-github.sh push-tag server
[ -z "$(q ls-remote origin refs/tags/client-v2.0.0)" ] || fail "c) another tag was pushed"
github_builds server
r 0 release-github.sh wait server; says "ok +cross"; says "check-draft server"; silent "macOS"
mark; r 0 release-github.sh check-draft server; says "2.0.0"; says "same files as server-v1.9.0"; says "provenance: 5"; says "notes"
r 1 release-github.sh check-draft server; says "exists already"
r 0 release.sh publish server; latest v1.9.0; [ "$(cat "$G/rel/server-v2.0.0.title")" = "TapKVM server 2.0.0" ] || fail "c) the title is $(cat "$G/rel/server-v2.0.0.title")"
[ ! -e "$G/rel/v2.0.0.draft" ] || fail "c) a server release made a joint release"
grep -q '^ssh' "$ARGS" && fail "c) a server release used a Mac"
r 1 release.sh tag joint; says "one version"
ok

# d) Clients only.
WHERE=d
r 0 release.sh bump client 2.0.0 --no-tag
# A folder with the previous server only is not enough.
r 1 release-check.sh client --only distros --prev "$T/prev-none"; says "tapkvm-client_<version>_amd64.deb"
for x in client full; do r 1 release-check.sh $x --prev "$T/prev-server"; says "tapkvm-client_<version>_amd64.deb"; done
cp "$G/rel/client-v1.9.0/tapkvm-client_1.9.0_amd64.deb" "$T/prev-server/"; echo x > "$T/prev-server/tapkvm-client-compat-1.9.0-1.x86_64.rpm"
r 1 release-check.sh full --prev "$T/prev-server"; says "tapkvm-client-<version>-<release>.x86_64.rpm"
# The packages in dist/prod are of the commit before the bump.
r 1 release-check.sh client --only client-floor; says "only build,packages,client-floor"
for x in packages client-update client-floor; do r 1 release-check.sh client --only $x; says "$x.*dist/prod"; done
r 0 release-check.sh client --only build,packages,client-floor; says "only these steps passed: build packages client-floor$"
r 0 release-check.sh client --only client-floor,client-update
r 0 release-check.sh client; says "all checks of the client release passed"; says "previous client release: v1.9.0"
[ -f "$(sed -n 's/^test-distros.sh .*--prev \([^ ]*\).*/\1/p' "$ARGS" | tail -1)/tapkvm-client-1.9.0-1.x86_64.rpm" ] || fail "d) the previous clients are not in the folder"
says "ok .*android"; says "ok .*client-floor"; silent "(ok|FAIL).*split-updates"; says "macos-arm64"
r 0 release.sh tag client; scan; r 0 release-github.sh push-main
echo MACOS_BUILT_LOCALLY > "$G/variables"; r 1 release-github.sh push-tag client; says "MACOS_BUILT_LOCALLY"
# GitHub does not answer: the variable can be there, so no tag goes out.
no_answer 'actions/variables'; r 1 release-github.sh push-tag client; says "cannot read the names of the repository variables"; answers
[ -z "$(q ls-remote origin refs/tags/client-v2.0.0)" ] || fail "d) the tag was pushed without a look at the variables"
: > "$G/variables"
sed -i /KEYSTORE_PASS/d "$G/secrets"; r 1 release-github.sh push-tag client; says "TAPKVM_ANDROID_KEYSTORE_PASS"; says "Secrets and logins"; echo TAPKVM_ANDROID_KEYSTORE_PASS >> "$G/secrets"
r 0 release-github.sh push-tag client
# While GitHub still builds, nobody makes the disk image.
RUN=$((RUN + 1)); run ci client-v2.0.0 "$(q rev-parse 'client-v2.0.0^{commit}')" in_progress ""
{ job cross success; job macos-arm64 cancelled no-runner; } | jq -s '{jobs:.}' > "$G/jobs-$RUN.json"
r 1 release-macos.sh client me@mac.example; says "still"
q clone -q "$T/mac.origin" "$MAC/tapkvm"; echo mine > "$MAC/tapkvm/mine"; mkdir -p "$MAC/.cache/tapkvm"; echo keep > "$MAC/.cache/tapkvm/keep"
RUN=$((RUN - 1)); rm "$G/runs.json"; echo '[]' > "$G/runs.json"; scan; github_builds client no-runner
r 3 release-github.sh wait client; says "no macOS runner"; says "release-macos.sh client"; says "ok +cross"; silent "FAIL"
r 1 release-github.sh check-draft client; says "no draft"
# i) The Mac.
WHERE=i
touch "$MAC.down"; r 1 release-macos.sh client me@mac.example; says "Secrets and logins"; rm "$MAC.down"
touch "$MAC/tree-changes"; r 1 release-macos.sh client me@mac.example; says "changed"; rm "$MAC/tree-changes"
touch "$MAC/build-fails"; r 1 release-macos.sh client me@mac.example; says "the compiler stopped"; rm "$MAC/build-fails"
[ "$(find "$MAC" -maxdepth 1 -name 'tapkvm-release.*' | wc -l)" = 2 ] || fail "i) the folder of a build that failed is gone"
says "tapkvm-release\."; find "$MAC" -maxdepth 1 -name 'tapkvm-release.*' -exec rm -rf {} +
touch "$MAC.bad-copy"; r 1 release-macos.sh client me@mac.example; says "checksum"; rm "$MAC.bad-copy"
dmg="$CACHE/release/client-2.0.0-macos/TapKVM-2.0.0-macos-apple-silicon.dmg"
[ ! -e "$dmg" ] || fail "i) a copy with another checksum stays"
find "$MAC" -maxdepth 1 -name 'tapkvm-release.*' -exec rm -rf {} +
mark; r 0 release-macos.sh client me@mac.example; says "$dmg"; says "make-draft client"
[ "$(cat "$dmg")" = "disk image of $(q rev-parse 'client-v2.0.0^{commit}')" ] || fail "i) the disk image is not of the tag: $(cat "$dmg")"
[ -z "$(find "$MAC" -maxdepth 1 -name 'tapkvm-release.*')" ] || fail "i) the folder on the Mac stays"
[ "$(cat "$MAC/tapkvm/mine") $(cat "$MAC/.cache/tapkvm/keep")" = "mine keep" ] || fail "i) other files of the Mac changed"
ran 'build-macos.sh  cache=.*tapkvm-release\.' || fail "i) the build used the cache of the Mac"
ran 'cargo test .*tapkvm-client' || fail "i) the tests of the client did not run on the Mac"
ok
WHERE=d
r 1 release-github.sh make-draft client "$T/none.dmg"; says "none.dmg"
cp -r "${dmg%/*}" "$T/other"; echo x >> "$T/other/${dmg##*/}"; r 1 release-github.sh make-draft client "$T/other/${dmg##*/}"; says "release-macos.sh"
cp "$G/artifacts/$RUN/android/tapkvm-android-2.0.0.apk" "$T/apk"; rm "$G/artifacts/$RUN/android/tapkvm-android-2.0.0.apk"
r 1 release-github.sh make-draft client "$dmg"; says "tapkvm-android-2.0.0.apk"; [ ! -e "$G/rel/client-v2.0.0.draft" ] || fail "d) a draft without the Android app"
mv "$T/apk" "$G/artifacts/$RUN/android/tapkvm-android-2.0.0.apk"
r 0 release-github.sh make-draft client "$dmg"; says "check-draft client"
[ "$(cat "$G/rel/client-v2.0.0.draft")" = true ] || fail "d) not a draft"
cmp -s "$dmg" "$G/rel/client-v2.0.0/${dmg##*/}" || fail "d) the disk image is not in the draft"
grep -q windows-arm64-setup.exe "$G/rel/client-v2.0.0/SHA256SUMS-desktop" || fail "d) the setup programs for Windows are not in the signed list"
[ "$(cat "$G/rel/client-v2.0.0/tapkvm-client-2.0.0-windows-x64.zip")" = tapkvm-client-2.0.0-windows-x64.zip ] || fail "d) the zip of the signed folder must win"
[ ! -e "$G/rel/client-v2.0.0/tapkvm-android.apk" ] || fail "d) the test copy of the Android app is in the draft"
r 1 release-github.sh make-draft client "$dmg"; says "already"
r 0 release-github.sh check-draft client; says "no build provenance"; says "same files as client-v1.9.0"
r 0 release.sh publish client; latest v1.9.0
ok

# e) The joint release of parts that were published at different times.
WHERE=e
r 0 release.sh tag joint
r 0 release-github.sh push-tag joint
r 0 release.sh joint 2.0.0; says "check-draft joint"
r 0 release-github.sh check-draft joint; says "same files as v1.9.0"; says "provenance: 5"
latest v1.9.0; r 0 release.sh publish joint; latest v2.0.0; [ "$(cat "$G/rel/v2.0.0.title")" = "TapKVM 2.0.0" ] || fail "e) the title is $(cat "$G/rel/v2.0.0.title")"
[ "$(cat "$G/rel/v1.9.0.draft") $(cat "$G/rel/server-v1.9.0.draft")" = "false false" ] || fail "e) an older release is gone"
ok

# f) The full release, with the disk image from GitHub.
WHERE=f
for p in server client; do perl -pi -e "s/^## \\[Unreleased\\]\$/## [Unreleased]\n\n- a new $p change/" "CHANGELOG-$p.md"; done; q commit -qam "Work"
r 0 release.sh bump server 2.1.0 --no-tag; r 0 release.sh bump client 2.1.0 --no-tag
cp "$G"/rel/client-v1.9.0/tapkvm-client*{.deb,.rpm} "$prev/"; r 0 release-check.sh full --prev "$prev"; says "ok .*split-updates"; says "ok .*android-apk"; says "ok .*snapshot"
scan; r 0 release-github.sh push-main; r 0 release.sh tag server; r 0 release.sh tag client
mark; r 0 release-github.sh push-tag full; [ "$(tail -n "+$((MARKLINE + 1))" "$ARGS" | grep -c '^git.* push ')" = 1 ] || fail "f) the two tags need one push, so that the hook runs once"
github_builds server; github_builds client ok
r 0 release-github.sh wait full; says "server +ok +cross"; says "client +ok +macos-arm64"
r 1 release-macos.sh client me@mac.example; says "GitHub made the disk image"
r 1 release-github.sh make-draft client "$dmg"; says "GitHub made the disk image"
r 0 release-github.sh check-draft server; r 0 release-github.sh check-draft client; says "provenance: 9"
r 0 release.sh tag joint; r 0 release-github.sh push-tag joint; r 0 release.sh joint 2.1.0
ok

# g) Faults of a draft.
WHERE=g
again() { rm -rf "${CACHE:?}/release/$1-2.1.0-draft"; }
r 0 release-github.sh check-draft joint; again joint; again server; again client
s="$G/rel/server-v2.1.0"; cp -r "$s" "$T/s"; cp "$s.body" "$T/s.body"
back() { rm -rf "$s"; cp -r "$T/s" "$s"; cp "$T/s.body" "$s.body"; again server; }
rm "$s/tapkvm-server-2.1.0-1.x86_64.rpm"; sums "$s"; r 1 release-github.sh check-draft server; says "missing: tapkvm-server-<version>-1.x86_64.rpm"; again server
no_answer 'release list'; r 1 release-github.sh check-draft server; says "cannot read the releases"; silent "is good|no earlier"; answers; back
echo new > "$s/tapkvm-server_2.1.0_arm64.deb"; sums "$s"; attest "$s/tapkvm-server_2.1.0_arm64.deb" server-v2.1.0 "$(q rev-parse 'server-v2.1.0^{commit}')"
r 1 release-github.sh check-draft server; says "added: tapkvm-server_<version>_arm64.deb"; again server
r 0 release-github.sh check-draft server --accept-files; says "added: "; back
echo "other words" > "$s.body"; r 1 release-github.sh check-draft server; says "notes"; back
echo changed > "$s/tapkvm-server_2.1.0_amd64.deb"; r 1 release-github.sh check-draft server; says "checksums"; again server
sums "$s"; r 1 release-github.sh check-draft server; says "provenance.*tapkvm-server_2.1.0_amd64.deb"; again server
attest "$s/tapkvm-server_2.1.0_amd64.deb" server-v2.0.0 "$(q rev-parse 'server-v2.0.0^{commit}')"; r 1 release-github.sh check-draft server; says "provenance.*tapkvm-server_2.1.0_amd64.deb"; again server
attest "$s/tapkvm-server_2.1.0_amd64.deb" client-v2.1.0 "$(q rev-parse 'server-v2.1.0^{commit}')"; r 1 release-github.sh check-draft server; says "provenance.*tapkvm-server_2.1.0_amd64.deb"; back
echo bad > "$s/SHA256SUMS.sig"; r 1 release-github.sh check-draft server; says "signature"; back
WHERE=f
r 0 release.sh publish server; r 0 release.sh publish client; latest v2.0.0; r 0 release.sh publish joint; latest v2.1.0
r 1 release-github.sh check-draft server; says "public"
ok

# A build that fails for another reason, and a macOS build that really failed.
WHERE=d
perl -pi -e 's/^## \[Unreleased\]$/## [Unreleased]\n\n- later/' CHANGELOG-client.md; q commit -qam "Work"
r 0 release.sh bump client 2.2.0 --no-tag; r 0 release.sh tag client; scan; r 0 release-github.sh push-main; r 0 release-github.sh push-tag client
github_builds client failed; r 4 release-github.sh wait client; says "macos-arm64"; says "gh run view"; silent "FAIL +macos$"; says "read the log"
github_builds client no-runner; jq '(.jobs[]|select(.name=="e2e")|.conclusion)="failure"' "$G/jobs-$RUN.json" > "$G/j" && mv "$G/j" "$G/jobs-$RUN.json"
r 1 release-github.sh wait client; says "FAIL +e2e"; r 1 release-macos.sh client me@mac.example; says "e2e"
ok

# h) main, code scanning and alerts.
WHERE=h
echo more > more.txt; q add -A; q commit -qm "A change"; scan failure
r 1 release-github.sh push-main; says "code scanning.*failure"
scan; jq -n --arg m "$MARK-in-an-alert" '[{number:7,secret_type:"some_token",secret:$m,html_url:"https://github.com/x/7"}]' > "$G/alerts-secret-scanning.json"
r 1 release-github.sh push-main; says "secret-scanning.*7.*some_token"; r 1 release-github.sh alerts; says "1 open"
echo '[]' > "$G/alerts-secret-scanning.json"; r 0 release-github.sh alerts; says "0 open"
rm "$G/alerts-dependabot.json"; r 1 release-github.sh alerts; says "dependabot"; echo '[]' > "$G/alerts-dependabot.json"
echo x >> more.txt; r 1 release-github.sh push-main; says "commit"; q checkout -q more.txt
q checkout -q -b side; r 1 release-github.sh push-main; says "main"; q checkout -q main
touch "$G/signed-out"; r 1 release-github.sh alerts; says "Secrets and logins"; rm "$G/signed-out"
# The secrets: what is there and what is not, without their values.
r 0 release-github.sh secrets full --mac me@mac.example; says "ok +release signing key"; says "ok +TAPKVM_ANDROID_KEYSTORE_B64"; says "ok +the Mac"
r 0 release-github.sh secrets server; silent "ANDROID"
chmod 644 "$H/.config/tapkvm/release-key.pk8"; r 1 release-github.sh secrets server; says "chmod 600"; chmod 600 "$H/.config/tapkvm/release-key.pk8"
mv "$H/.config/tapkvm/release-key.pk8" "$T/away"; r 1 release-github.sh secrets joint; says "MISSING +release signing key"; says "Secrets and logins"
r 1 release-check.sh server --prev "$prev"; says "Secrets and logins"; r 1 release-github.sh make-draft client "$dmg"; says "Secrets and logins"
[ ! -e "$H/.config/tapkvm/release-key.pk8" ] || fail "h) a new key was made"; mv "$T/away" "$H/.config/tapkvm/release-key.pk8"
ok

# k) Different versions.
WHERE=k
r 1 release.sh tag joint; says "one version"; says 'RELEASING.md, "Parts that were published at different times"'; r 1 release-github.sh push-tag joint; says "one version"; r 1 release-github.sh check-draft joint; says "one version"
ok

# m) Built here.
WHERE=m
for p in server client; do perl -pi -e "s/^## \\[Unreleased\\]\$/## [Unreleased]\n\n- built here $p/" "CHANGELOG-$p.md"; done; q commit -qam "Work"
r 0 release.sh bump server 3.0.0 --no-tag; r 0 release.sh bump client 3.0.0 --no-tag; scan
head=$(q rev-parse HEAD)
# The builds that GitHub starts for the two tags.
RUN=$((RUN + 1)); server_run=$RUN; run ci server-v3.0.0 "$(q rev-parse HEAD~1)" in_progress ""; job cross success | jq -s '{jobs:.}' > "$G/jobs-$RUN.json"
RUN=$((RUN + 1)); run ci client-v3.0.0 "$head" in_progress ""; a="$G/artifacts/$RUN"; mkdir -p "$a"/{android,windows-setup-x64,windows-setup-arm64}
echo "apk 3.0.0" > "$a/android/tapkvm-android-3.0.0.apk"; for j in x64 arm64; do echo "setup $j" > "$a/windows-setup-$j/tapkvm-client-3.0.0-windows-$j-setup.exe"; done
here_jobs() { { job "windows-setup (windows-2022, x64)" "$1"; job "windows-setup (windows-11-arm, arm64)" success; job android success; } | jq -s '{jobs:.}' > "$G/jobs-$RUN.json"; }
here_jobs failure
here=(full --mac me@mac.example --prev "$prev")
# A test that fails on the Mac stops all of it before something goes to GitHub.
touch "$MAC/tests-fail"; mark; r 1 release-here.sh "${here[@]}"; says "mac-tests"; says "test result: FAILED"; rm "$MAC/tests-fail"
ran '^git.* push ' && fail "m) a push after a test that failed on the Mac"
[ -z "$(q tag -l '*3.0.0')" ] || fail "m) a tag after a test that failed on the Mac"
find "$MAC" -maxdepth 1 -name 'tapkvm-release.*' -exec rm -rf {} +
# A job of GitHub that fails is named. The steps beside it end, and their work stays.
mark; r 1 release-here.sh "${here[@]}"; says "github-files"; says "windows-setup .*x64"; says "ok +check"; says "ok +disk-image"
ran 'cargo test .*--no-fail-fast.*tapkvm-client' || fail "m) no tests on the Mac"
[ -z "$(find "$MAC" -maxdepth 1 -name 'tapkvm-release.*')" ] || fail "m) a folder on the Mac stays"
[ ! -e "$G/rel/client-v3.0.0.draft" ] || fail "m) a draft without the files of GitHub"
here_jobs success
# A fault in the middle of a step, where the commands after it would succeed, stops the step.
touch "$T/no-remove"; r 1 release-here.sh "${here[@]}"; says "FAIL +folder-server"; silent "ok +folder-server"; rm "$T/no-remove"; q worktree prune
# It goes on there, and stops before the public step.
mark; r 1 release-here.sh "${here[@]}"; says "done before.*push-main"; says "added: tapkvm|missing: tapkvm|accept-files"
ran '^git.* push .*refs/heads/main|cargo test|^build-macos' && fail "m) a step ran again"
mark; r 0 release-here.sh "${here[@]}" --accept-files; says "--publish"; silent "published"
for x in server-v3.0.0 client-v3.0.0 v3.0.0; do [ "$(cat "$G/rel/$x.draft")" = true ] || fail "m) $x is not a draft"; done; latest v2.1.0
[ "$(jq -r --argjson i "$server_run" '.[] | select(.databaseId == $i) | .conclusion' "$G/runs.json")$(jq -r --argjson i "$RUN" '.[] | select(.databaseId == $i) | .conclusion' "$G/runs.json")" = cancelledcancelled ] || fail "m) a build at GitHub goes on and can write over a draft"
d="$G/rel/client-v3.0.0"; for x in TapKVM-3.0.0-macos-apple-silicon.dmg tapkvm-android-3.0.0.apk tapkvm-client-3.0.0-windows-x64-setup.exe tapkvm-client-3.0.0-windows-arm64-setup.exe; do grep -q " $x\$" "$d/SHA256SUMS-desktop" || fail "m) $x is not in the signed list"; done
[ "$(cut -c1-12 <<<"$(q rev-parse 'server-v3.0.0^{commit}')")" = "$(jq -r .commit "$G/rel/server-v3.0.0/RELEASE.json")" ] || fail "m) the server is not of its tag"
q worktree list | grep -q 'release/' && fail "m) the folder of the older tag stays"
# Another commit is another release.
q commit -q --allow-empty -m "Later"; r 1 release-here.sh "${here[@]}" --publish; says "Release client 3.0.0|commit"; q reset -q --hard "$head"
# A device gets only a public release.
r 1 update-device.sh me@box.example; says "not public"; [ "$(cat "$MAC.box/version")" = "1.9.0 1.9.0" ] || fail "m) a draft went to the device"
mark; r 0 release-here.sh "${here[@]}" --accept-files --publish --device me@box.example; says "published v3.0.0"; says "ok +device"; latest v3.0.0
[ "$(cat "$MAC.box/version")" = "3.0.0 3.0.0" ] || fail "m) the device has $(cat "$MAC.box/version")"
ran '^apt-get .*install' || fail "m) no installation"
# A board without a Pico, a server that does not start, a file that somebody changed.
echo "1.9.0 1.9.0" > "$MAC.box/version"; touch "$MAC.box/no-pico"; mark; r 0 update-device.sh me@box.example; ran 'firmware --update' && fail "m) an update for a Pico that is not there"; rm "$MAC.box/no-pico"
echo "1.9.0 1.9.0" > "$MAC.box/version"; touch "$MAC.box/stopped"; mark; r 1 update-device.sh me@box.example; says "does not run"; ran 'firmware --update' && fail "m) the Pico got firmware from a server that does not run"; rm "$MAC.box/stopped"
cp "$G/rel/server-v3.0.0/tapkvm-server_3.0.0_amd64.deb" "$T/deb"; echo x >> "$G/rel/server-v3.0.0/tapkvm-server_3.0.0_amd64.deb"
mark; r 1 update-device.sh me@box.example; says "checksum"; ran '^scp' && fail "m) a changed file went to the device"; mv "$T/deb" "$G/rel/server-v3.0.0/tapkvm-server_3.0.0_amd64.deb"
[ -z "$(find "$MAC.box" -name '*.deb')" ] || fail "m) the package stays on the device"
ok

# j) After a release.
WHERE=j
mkdir -p "$CACHE"/{target,rust,tools,my-worktree,target-of-someone} dist/release/x dist/prod "$T/tmp/tapkvm-old" "$T/tmp/tapkvm-dev-me" "$T/tmp/other"
find "$OUT" -newer "$T/list" >/dev/null; cp -r "$CACHE/logs" "$T/kept-logs"
mark; r 0 clean-stale.sh --after-release; says "$CACHE/release"; says "$CACHE/target\$"; says "tapkvm-cross:1"; says "nothing is deleted"; silent "rust\$|tools\$|other|debian:|tapkvm-dev-me"
[ -d "$CACHE/release" ] && [ -d "$CACHE/target" ] || fail "j) the list deleted something"
r 2 clean-stale.sh --delete; says "after-release"
echo x >> more.txt; r 1 clean-stale.sh --after-release --delete; says "changes"; q checkout -q more.txt
# A build or a test that runs stops it, also one that only cargo started.
for x in "bash bash scripts/build-android.sh --lint" "bash bash /x/scripts/build-macos.sh" "bash scripts/test-client-floor.sh" "bash scripts/test-arm-packages.sh" "bash scripts/dev-server.sh" "bash tests/e2e/moved-box.sh" \
         "bash scripts/release.sh build server" "bash scripts/lib/check-macos.sh" "cargo cargo test" "rustc /x/bin/rustc --crate-name x"; do
  echo "$x" > "$T/processes"; r 1 clean-stale.sh --after-release --delete; says "nothing is deleted"
done
echo "bash bash scripts/clean-stale.sh --after-release --delete" > "$T/processes"
# A folder that a process uses stays, also if the file or the working folder is far below it.
mkdir -p "$T"/tmp/{tapkvm-file/a/b,tapkvm-cwd/a/b,tapkvm-fil}; echo x > "$T/tmp/tapkvm-file/a/b/open"
(exec 7< "$T/tmp/tapkvm-file/a/b/open"; exec sleep 300) & p1=$!
(cd "$T/tmp/tapkvm-cwd/a/b" && exec sleep 300) & p2=$!
trap 'kill "$p1" "$p2" 2>/dev/null || true; rm -rf "${T:?}"' EXIT
for _ in $(seq 100); do [ "$(readlink "/proc/$p2/cwd")" != "$T/tmp/tapkvm-cwd/a/b" ] || [ "$(cat "/proc/$p1/comm")$(cat "/proc/$p2/comm")" != sleepsleep ] || break; sleep 0.05; done
r 0 clean-stale.sh --after-release --delete; says "in use, stays: .*tapkvm-file$"; says "in use, stays: .*tapkvm-cwd$"
[ -e "$T/tmp/tapkvm-file/a/b/open" ] && [ -d "$T/tmp/tapkvm-cwd/a/b" ] || fail "j) a folder that a process uses is gone"
[ ! -e "$T/tmp/tapkvm-fil" ] || fail "j) a folder with a similar name stays"
kill "$p1" "$p2"; wait "$p1" "$p2" 2>/dev/null || true
r 0 clean-stale.sh --after-release --delete; [ ! -e "$T/tmp/tapkvm-file" ] && [ ! -e "$T/tmp/tapkvm-cwd" ] || fail "j) a folder that no process uses stays"
for x in "$CACHE/release" "$CACHE/target" dist/release dist/prod "$T/tmp/tapkvm-old"; do [ ! -e "$x" ] || fail "j) $x stays"; done
for x in "$CACHE"/{rust,tools,my-worktree,target-of-someone} "$T/tmp/other" "$T/tmp/tapkvm-dev-me" "$H/.config/tapkvm/release-key.pk8"; do [ -e "$x" ] || fail "j) $x is gone"; done
ran '^docker .*prune' && fail "j) a prune"
ran '^docker rmi .*(debian|other|nottapkvm)|^docker volume rm .*other' && fail "j) an image or a volume of another project"
ran '^docker rmi tapkvm-cross:1 tapkvm:e2e$' || fail "j) the images of TapKVM stay"
ok

# l) The secrets.
WHERE=l
[ "$(wc -l < "$ARGS")" -gt 200 ] || fail "l) the stand-ins wrote almost nothing"
if found=$(grep -rlF -- "$MARK" "$OUT" "$ARGS" "$T/kept-logs" "$CACHE" "$G/rel" "$W" "$MAC" "$T/tmp" | grep -v "/bin/" | head -5); [ -n "$found" ]; then fail "l) a secret is in: $found"; fi
grep -nE '^[^#]*set -[a-wyz]*x' "$REPO"/scripts/release*.sh "$REPO/scripts/lib/release-lib.sh" && fail "l) a script prints its commands (set -x)"
grep -nE -- '--clobber|release delete|push .*(--delete|--force| :)|system prune' "$REPO"/scripts/release-*.sh "$REPO/scripts/lib/release-lib.sh" && fail "l) a script deletes or replaces something at GitHub"
ok

echo "release tools tests: $n passed"
