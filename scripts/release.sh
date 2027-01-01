#!/usr/bin/env bash
# Versioned releases (D90) of one part: the server or the clients (D179, D190).
# The clients are the desktop client and the Android app, with one version.
#
#   scripts/release.sh status              # both parts: version, tag, changelog
#   scripts/release.sh bump server|client X.Y.Z[-pre] [--no-tag]
#                                          # set the part's version, close its changelog section,
#                                          #   commit "Release <part> X.Y.Z", tag <part>-vX.Y.Z (local);
#                                          #   --no-tag: tag later (after `build --snapshot`
#                                          #   and scripts/test-distros.sh, D142)
#   scripts/release.sh tag server|client   # tag the commit "Release <part> X.Y.Z": HEAD, or the
#                                          #   one below it if HEAD is the other part's
#   scripts/release.sh build server|client [--snapshot] [--skip-build] [TARGET…]
#                                          # the part into dist/release/<part>-<version>/
#                                          #   (TARGET: only these CPU types; server only)
#   scripts/release.sh verify DIR          # checksums, signature and versions of a release folder
#   scripts/release.sh publish server|client
#                                          # make the draft at GitHub public. "Latest" stays on
#                                          #   the newest joint release
#   scripts/release.sh tag joint           # both parts have version X.Y.Z: tag vX.Y.Z on the
#                                          #   newer commit of their two tags (D199)
#   scripts/release.sh joint X.Y.Z         # get the releases of both parts from GitHub, check them,
#                                          #   and make the draft vX.Y.Z with exactly their files
#   scripts/release.sh publish joint       # make that draft public, as "Latest"
#
# The checks before the tag: scripts/release-check.sh. Main, the tags, the builds and the drafts
# at GitHub: scripts/release-github.sh. They use the functions of this file.
# Versioning rules (docs/RELEASING.md):
#   - SemVer. Each part's version is set in its Cargo.toml (scripts/lib/version.sh);
#     every binary, package, file name, tag and changelog section follows it.
#   - A release build needs a clean tree whose HEAD is tagged <part>-v<version>.
#     --snapshot builds anything, into dist/release/<part>-<version>-snapshot.<commit>/,
#     marked as a snapshot in RELEASE.json (for testing, never published).
#   - The release folder itself is versioned: RELEASE.json carries
#     "release_format" (this script's output layout), the update packages carry
#     their own format number (tapkvm-pkg), so tools can tell what they read.
#
# A server release holds, per CPU type:
#   tapkvm-<v>-<target>.tapkvmpkg     signed update package (System → Maintenance → Update TapKVM)
#   tapkvm-server_<v>_<arch>.deb, tapkvm-server-<v>-<rel>.<arch>.rpm
# and the keyboard-bridge firmware (D202): tapkvm-hid-bridge-<v>-pico.uf2 and -pico2.uf2,
# the sketch for Arduino boards in tapkvm-hid-bridge-<v>-arduino.ino, and the licence texts of its parts in tapkvm-hid-bridge-<v>-licenses.txt.
# A client release holds, per platform (D144): tapkvm-client_<v>_<arch>.deb,
#   tapkvm-client-<v>-<rel>.<arch>.rpm, tapkvm-client-<v>-linux-<arch>.tar.gz,
#   and the same for older systems (D153, glibc 2.17): tapkvm-client-compat_<v>_<arch>.deb,
#   tapkvm-client-compat-<v>-<rel>.<arch>.rpm, tapkvm-client-<v>-linux-<arch>-compat.tar.gz,
#   tapkvm-client-<v>-windows-<arch>.zip, TapKVM-<v>-macos-<set>.dmg (CI adds the Android app)
# A joint release holds the files of both.
# Each once: tapkvm-<part>-<v>-sbom.cdx.json, PLATFORMS.md, RELEASE-NOTES.md (from
# CHANGELOG-<part>.md), RELEASE.json, SHA256SUMS and SHA256SUMS.sig (signed with the release key).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
RELEASE_FORMAT=1
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
say() { printf '\033[1;36m==> %s\033[0m\n' "$*"; }
usage() { sed -n '2,50p' "$ROOT/scripts/release.sh"; exit "${1:-0}"; }
SEMVER='^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$'
LINUX_TARGETS=(armv7-unknown-linux-musleabihf aarch64-unknown-linux-musl riscv64gc-unknown-linux-musl x86_64-unknown-linux-musl)

PART=""
part() { case "${1:-}" in server|client) PART=$1 ;; *) die "say which part: server or client (see --help)" ;; esac; }
no_tag() { ! git rev-parse -q --verify "refs/tags/$1" >/dev/null || die "tag $1 exists already"; }
version() { scripts/lib/version.sh "$PART"; }
title() { if [ "$PART" = server ]; then echo "TapKVM server"; else echo "TapKVM clients"; fi; }
# Is $1 newer than $2 (SemVer, a pre-release sorts before its release)?
newer() {
  [ "$1" != "$2" ] || return 1
  local a="${1%%-*}" b="${2%%-*}"
  if [ "$a" = "$b" ]; then
    case "$1:$2" in *-*:*-*) [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -1)" = "$1" ] ;; *-*:*) return 1 ;; *) return 0 ;; esac
  else
    [ "$(printf '%s\n%s\n' "$a" "$b" | sort -V | tail -1)" = "$a" ]
  fi
}
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }
# The section of version $1 in the part's changelog, or in the file $2 (without its heading).
notes_of() {
  awk -v v="$1" '
    /^## \[/ { if (on) exit; if (index($0, "## [" v "]") == 1) { on = 1; next } }
    on { print }' "${2:-CHANGELOG-$PART.md}"
}
# The notes of a joint release, from the RELEASE-NOTES.md of the server ($2) and the clients ($3).
joint_notes() {
  echo "# TapKVM $1"; echo; echo "The server and the clients in one release. The files are the same as in \`server-v$1\` and \`client-v$1\`."
  printf '\n## Server\n'; sed 1d "$2"
  printf '\n## Clients\n'; sed 1d "$3"
}

cmd_status() {
  local v t
  for t in server client; do
    part "$t"; v=$(version); t="$PART-v$v"
    echo "$PART:"
    echo "  version:   $v"
    if git rev-parse -q --verify "refs/tags/$t" >/dev/null; then
      echo "  tag:       $t ($(git rev-parse --short "$t^{commit}"))"
    else
      echo "  tag:       none for $t"
    fi
    if at_tag "$t" && [ -z "$(git status --porcelain)" ]; then
      echo "  HEAD:      clean and tagged $t: 'build $PART' makes the release"
    else
      echo "  HEAD:      not a $PART release ($(git rev-parse --short HEAD)$(if [ -n "$(git status --porcelain)" ]; then echo ", uncommitted changes"; fi)): use 'build $PART --snapshot', or 'bump'"
    fi
    if grep -q "^## \[$v\]" "CHANGELOG-$PART.md"; then echo "  changelog: section [$v] present"; else echo "  changelog: no [$v] section in CHANGELOG-$PART.md ('bump' moves [Unreleased] there)"; fi
  done
  echo "key:         $(for k in deploy/update-keys/*.pub; do [ -e "$k" ] && printf '%s ' "${k##*/}"; done)"
}
# Is HEAD tagged $1? A commit can have a tag of each part.
at_tag() { git tag --points-at HEAD 2>/dev/null | grep -qxF "$1"; }

# The release signing key (D89). Made once when there is none: the private key
# outside the repository (0600, back it up offline), the public key in
# deploy/update-keys/ (committed; every device trusts it). Never made in CI: a
# key that exists only on a runner would sign updates no one can repeat.
# Either way the key must match a committed public key, so a release is never
# signed with a key devices don't trust.
SECRETS_DOC='docs/RELEASING.md, "Secrets and logins"'
release_key() { echo "${TAPKVM_RELEASE_KEY:-$HOME/.config/tapkvm/release-key.pk8}"; }
# The key is there and only its owner can read it. For what must never make a new key:
# devices would not trust it.
need_key() {
  local key; key=$(release_key)
  [ -f "$key" ] || die "no release signing key at $key. See $SECRETS_DOC"
  # shellcheck disable=SC2012  # one file, and `stat` is not the same on Linux and macOS
  [ "$(ls -ln "$key" | cut -c5-10)" = "------" ] || die "other users can read the release signing key: chmod 600 $key"
}
ensure_key() {
  local key probe; key=$(release_key)
  if [ ! -f "$key" ]; then
    [ -z "${CI:-}" ] || die "no release signing key in CI: set TAPKVM_RELEASE_KEY_B64. See $SECRETS_DOC"
    say "no release signing key: making one at $key"
    cargo xtask release-key --key "$key"
    echo "  BACK UP $key NOW (offline, e.g. an encrypted USB stick). Whoever has it can"
    echo "  sign updates every device installs; without it, devices can't take updates"
    echo "  from you until you ship a new key. See $SECRETS_DOC."
  fi
  probe=$(mktemp); echo "tapkvm release key check" > "$probe"
  if ! { cargo xtask sign "$probe" --key "$key" >/dev/null 2>&1 && cargo xtask verify-sig "$probe" >/dev/null 2>&1; }; then
    rm -f "$probe" "$probe.sig"
    die "$key doesn't match any public key in deploy/update-keys/: devices wouldn't trust it"
  fi
  rm -f "$probe" "$probe.sig"
}

cmd_bump() {
  part "${1:-}"; shift
  local new="" cur notag=0 a log="CHANGELOG-$PART.md" files; cur=$(version)
  for a in "$@"; do
    case "$a" in --no-tag) notag=1 ;; *) new="$a" ;; esac
  done
  [[ "$new" =~ $SEMVER ]] || die "give a SemVer version: scripts/release.sh bump $PART 1.2.3 (or 1.2.3-rc.1)"
  newer "$new" "$cur" || die "$new is not newer than $cur"
  [ -z "$(git status --porcelain)" ] || die "commit or stash your changes first"
  no_tag "$PART-v$new"
  grep -q '^## \[Unreleased\]' "$log" || die "$log has no [Unreleased] section"
  notes_of Unreleased | grep -q '[^[:space:]]' || die "$log [Unreleased] is empty: write what changed first"
  # shellcheck disable=SC1091
  source scripts/rust-env.sh >/dev/null
  # shellcheck source=scripts/lib/dist.sh
  source scripts/lib/dist.sh
  ensure_key
  say "$PART version $cur -> $new"
  # The shared crates (tapkvm-proto and others) keep the workspace's version. The
  # keyboard-bridge firmware (outside the workspace) follows the server.
  # fuzz/ has its own lock file, which names the server too.
  # perl, not `sed -i`: GNU and BSD (macOS) sed disagree about -i, \n and 0,/re/.
  if [ "$PART" = server ]; then
    files=(crates/tapkvm-server/Cargo.toml firmware/tapkvm-hid-bridge/Cargo.toml)
    NEW="$new" perl -0pi -e 's/(name = "tapkvm-hid-bridge"\nversion = )"[^"]+"/$1"$ENV{NEW}"/g' firmware/tapkvm-hid-bridge/Cargo.lock
    NEW="$new" perl -0pi -e 's/(name = "tapkvm-server"\nversion = )"[^"]+"/$1"$ENV{NEW}"/g' fuzz/Cargo.lock
  else
    files=(crates/tapkvm-client/Cargo.toml android/Cargo.toml ios/Cargo.toml)
  fi
  NEW="$new" perl -0pi -e 's/^version = "[^"]*"$/version = "$ENV{NEW}"/m' "${files[@]}"
  [ "$(version)" = "$new" ] || die "the version of the $PART was not set"
  cargo update --workspace --offline -q 2>/dev/null || cargo update --workspace -q
  # The firmware has its version in it, and the starter on the boards runs only a signed one (D248).
  if [ "$PART" = server ]; then
    say "sign the firmware"
    TAPKVM_RELEASE_KEY="$(release_key)" scripts/build-firmware.sh --sign || die "the firmware was not signed"
    git add firmware/signed
  fi
  NEW="$new" DAY="$(date -u +%Y-%m-%d)" perl -pi -e 's/^## \[Unreleased\]$/## [Unreleased]\n\n## [$ENV{NEW}] - $ENV{DAY}/' "$log"
  # The docs must name the new version before the commit (README's version line,
  # HANDOVER's state line): 1.0.18's first release commit still said 1.0.17 and
  # only the pre-push gate saw it. On a problem, put the tree back and stop.
  # README's bold version marks ("server **X**", "clients **X**") follow by themselves;
  # any other line is prose for a person to reword, so the bump stops before its
  # commit and keeps its changes.
  CUR="$cur" NEW="$new" WHO="$PART" perl -pi -e 's/\b($ENV{WHO}s?) \*\*\Q$ENV{CUR}\E\*\*/$1 **$ENV{NEW}**/gi' README.md
  local docs
  if ! docs=$(bash scripts/lib/check-docs.sh 2>&1); then
    printf '%s\n' "$docs" | grep -v '^docs: ' >&2
    die "the lines above still name $cur. Reword them (or mark old text <!-- history -->), then: git commit -am \"Release $PART $new\" && scripts/release.sh tag $PART"
  fi
  git add README.md deploy/update-keys Cargo.lock "$log" "${files[@]}" firmware/tapkvm-hid-bridge/Cargo.lock fuzz/Cargo.lock
  git commit -q -m "Release $PART $new"
  if [ "$notag" = 1 ]; then
    echo "committed Release $PART $new, not tagged (nothing pushed). Next: scripts/release-check.sh $PART (or the other part's bump, then: full), scripts/release-github.sh push-main, then scripts/release.sh tag $PART"
    return
  fi
  git tag -a "$PART-v$new" -m "$(title) $new"
  echo "committed and tagged $PART-v$new (nothing pushed). Next: scripts/release-check.sh $PART, scripts/release-github.sh push-main, then push-tag $PART; GitHub builds the draft release (docs/RELEASING.md, D160)"
}

# Tag the release commit made by `bump --no-tag`, or a joint release.
cmd_tag() {
  if [ "${1:-}" = joint ]; then
    local jv at; jv=$(joint_version); at=$(joint_commit "$jv")
    no_tag "v$jv"
    git tag -a "v$jv" -m "TapKVM $jv" "$at"
    echo "tagged v$jv (nothing pushed). Next: scripts/release-github.sh push-tag joint (it starts no build), then scripts/release.sh joint $jv"
    return
  fi
  part "${1:-}"
  local v at=HEAD other=server; v=$(version); [ "$PART" = client ] || other=client
  [ -z "$(git status --porcelain)" ] || die "commit or stash your changes first"
  # For a joint release both parts are bumped before the checks: go below the other one's
  # release commit. Any other commit there would be missing from the release.
  case "$(git log -1 --format=%s)" in "Release $other "*) at=HEAD^ ;; esac
  [ "$(git log -1 --format=%s "$at")" = "Release $PART $v" ] \
    || die "HEAD is not the \"Release $PART $v\" commit. If work came after that commit: docs/RELEASING.md, \"The release commit\""
  no_tag "$PART-v$v"
  git tag -a "$PART-v$v" -m "$(title) $v" "$at"
  echo "tagged $PART-v$v (nothing pushed). Next: scripts/release-github.sh push-tag $PART; GitHub builds the draft release (docs/RELEASING.md, D160)"
}

# The files of each part, into $OUT. They use the variables of cmd_build.
server_files() {
  local t b
  for t in "${targets[@]}"; do
    b=$(dist_bin prod "$t")
    [ -x "$b/tapkvm-server" ] || die "$b/tapkvm-server missing (build it, or drop --skip-build)"
    # D134: never package a binary left over from another version or variant.
    [ "$(sed -n 's/^version=//p' "$b/VARIANT" 2>/dev/null)" = "$v" ] || die "$b was built for version '$(sed -n 's/^version=//p' "$b/VARIANT" 2>/dev/null)', not $v: scripts/build-all.sh $t"
    [ "$(head -1 "$b/VARIANT" 2>/dev/null)" = prod ] || die "$b holds a development build: scripts/build-all.sh $t"
    "$b/tapkvm-server" --version >/dev/null 2>&1 || file "$b/tapkvm-server" | grep -qE "statically linked|static-pie linked" || die "$b/tapkvm-server is not usable"
    say "update package $t"
    cargo xtask bundle --version "$v" --target "$t" --binary "$b/tapkvm-server" ${keyarg[@]+"${keyarg[@]}"} -o "$OUT/tapkvm-$v-$t.tapkvmpkg"
  done
  # The keyboard-bridge firmware (D202): the file for each board, checked again.
  local fw; fw="$(dist_firmware prod)/tapkvm-hid-bridge-$v"
  for t in pico.uf2 pico2.uf2 arduino.ino licenses.txt; do
    [ -f "$fw-$t" ] || die "$fw-$t is missing (scripts/build-firmware.sh makes it)"
  done
  say "keyboard-bridge firmware"
  cargo xtask uf2 check --signed "$fw-pico.uf2" "$fw-pico2.uf2" || die "the firmware is not good: scripts/build-firmware.sh makes it again"
  head -1 "$fw-arduino.ino" | grep -qF "Version $v." || die "$fw-arduino.ino is not of version $v: scripts/build-firmware.sh makes it again"
  cp "$fw-pico.uf2" "$fw-pico2.uf2" "$fw-arduino.ino" "$fw-licenses.txt" "$OUT/"
  say ".deb and .rpm"
  scripts/package.sh deb --part server --out "$OUT"
  scripts/package.sh rpm --part server --out "$OUT"
}
client_files() {
  # Clients built on this machine (scripts/build-all.sh): the Windows zips
  # with their installer (x64 and ARM), and the Linux clients (x64 built here,
  # ARM cross-built). macOS needs a Mac: scripts/build-macos.sh there, and its
  # dist/prod/bin/macos-*/ are added when present and of this version.
  # A client left in dist/ by an earlier version is never packaged under this
  # one's name (it happened: 1.0.1 and 1.0.2 shipped the 1.0.0 viewers).
  built_for() { sed -n 's/^client_version=//p' "$1/VARIANT" 2>/dev/null; }
  local P=dist/prod/bin
  for vd in "$P"/windows-* "$P"/linux-*; do
    [ -e "$vd/tapkvm-client.exe" ] || [ -e "$vd/tapkvm-client" ] || continue
    [ "$(built_for "$vd")" = "$v" ] || die "$vd was built for version '$(built_for "$vd")', not $v: run scripts/build-all.sh (or this command without --skip-build)"
  done
  for vd in "$P"/macos-*/; do
    [ -d "$vd" ] || continue
    [ "$(built_for "$vd")" = "$v" ] || die "$vd was built for version '$(built_for "$vd")', not $v: scripts/build-macos.sh on a Mac"
  done
  # D153: each Linux client also as tapkvm-client-compat (glibc 2.17, older systems).
  for need in "$P/windows-x64/tapkvm-client.exe" "$P/windows-arm64/tapkvm-client.exe" \
              "$P/linux-x86_64/tapkvm-client" "$P/linux-aarch64/tapkvm-client" "$P/linux-armv7/tapkvm-client" \
              "$P/linux-x86_64/tapkvm-client-compat" "$P/linux-aarch64/tapkvm-client-compat" "$P/linux-armv7/tapkvm-client-compat"; do
    [ -f "$need" ] || die "$need is missing (scripts/build-all.sh makes it)"
  done
  local wd wa
  for wa in x64 arm64; do
    wd="$P/windows-$wa"
    [ -f "$wd/tapkvm-client.exe" ] || continue
    say "Windows client ($wa)"
    scripts/package.sh windows --exe "$wd/tapkvm-client.exe" --arch "$wa" --out "$OUT"
    # No server for Windows: it is released for Linux only (D143).
    [ ! -f "$wd/tapkvm-server.exe" ] || die "$wd/tapkvm-server.exe: the server is released for Linux only (scripts/build-all.sh no longer builds it)"
  done
  # macOS, built on a Mac (scripts/build-macos.sh): the Apple Silicon disk image
  # (D147: no Intel or universal build).
  local md mn
  for md in "$P"/macos-*/; do
    [ -f "$md/TapKVM-$v.dmg" ] || continue
    mn=$(basename "$md"); mn=${mn#macos-}
    [ "$mn" = apple-silicon ] || die "$md: macOS is released for Apple Silicon only (D147); delete that folder"
    say "macOS ($mn)"
    cp "$md/TapKVM-$v.dmg" "$OUT/TapKVM-$v-macos-$mn.dmg"
  done
  local g
  # D153: tapkvm-client-compat (linked for glibc 2.17, older systems) as
  # tapkvm-client-<v>-linux-<arch>-compat.tar.gz, the program inside named tapkvm-client.
  for g in "$P"/linux-{x86_64,aarch64,armv7}/tapkvm-client "$P"/linux-{x86_64,aarch64,armv7}/tapkvm-client-compat; do
    [ -x "$g" ] || continue
    local gd gname; gd=$(mktemp -d); gname="tapkvm-client-$v-$(basename "$(dirname "$g")")"
    [ "$(basename "$g")" = tapkvm-client ] || gname="$gname-compat"
    mkdir "$gd/$gname"; cp "$g" "$gd/$gname/tapkvm-client"; cp LICENSE THIRD_PARTY_NOTICES.md "$gd/$gname/"
    tar --sort=name --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner -czf "$OUT/$gname.tar.gz" -C "$gd" "$gname"
    rm -rf "$gd"
  done
  say ".deb and .rpm"
  scripts/package.sh deb --part client --out "$OUT"
  scripts/package.sh rpm --part client --out "$OUT"
}

# seal DIR VERSION: RELEASE.json from the fields on stdin and every file in DIR, then the
# signed SHA256SUMS.
seal() {
  local keyarg=(); [ -z "${TAPKVM_RELEASE_KEY:-}" ] || keyarg=(--key "$TAPKVM_RELEASE_KEY")
  (
    v=$2; cd "$1"
    for f in *; do
      case "$f" in SHA256SUMS*|RELEASE.json) continue ;; esac
      [ -f "$f" ] || continue
      local kind=other target=""
      case "$f" in
        *.tapkvmpkg) kind=update; target=${f#tapkvm-"$v"-}; target=${target%.tapkvmpkg} ;;
        tapkvm-hid-bridge-*.uf2) kind=firmware; target=${f#tapkvm-hid-bridge-"$v"-}; target=${target%.uf2} ;;
        tapkvm-hid-bridge-*-arduino.ino) kind=firmware; target=arduino ;;
        tapkvm-hid-bridge-*-licenses.txt) kind=licences ;;
        *.deb) kind=deb ;; *.rpm) kind=rpm ;;
        tapkvm-client-*-windows-x64.zip) kind=client; target=windows ;;
        tapkvm-client-*-windows-arm64.zip) kind=client; target=windows-arm64 ;;
        PLATFORMS.md) kind=guide ;;
        TapKVM-*-macos-*.dmg) kind=client; target=${f#TapKVM-"$v"-}; target=${target%.dmg} ;;
        tapkvm-android-*.apk) kind=client; target=android ;;
        tapkvm-client-*.tar.gz) kind=client; target=${f#tapkvm-client-"$v"-}; target=${target%.tar.gz} ;;
        *sbom*) kind=sbom ;; RELEASE-NOTES.md) kind=notes ;;
      esac
      jq -n --arg file "$f" --arg kind "$kind" --arg target "$target" \
        --arg sha256 "$(sha256 "$f" | cut -d' ' -f1)" --argjson size "$(wc -c < "$f" | tr -d ' ')" \
        '{file:$file, kind:$kind, target:$target, size:$size, sha256:$sha256}'
    done | jq -s . > .artifacts
    # The fields come from stdin.
    jq --argjson fmt "$RELEASE_FORMAT" --argjson created "$SOURCE_DATE_EPOCH" --slurpfile a .artifacts \
      '{release_format:$fmt} + . + {created:$created, artifacts:$a[0]}' > RELEASE.json
    rm -f .artifacts
    sha256 -- * | grep -vE ' SHA256SUMS(\.sig)?$' > SHA256SUMS
  )
  cargo xtask sign "$1/SHA256SUMS" ${keyarg[@]+"${keyarg[@]}"}
}

cmd_build() {
  part "${1:-}"; shift
  local snapshot=0 skip_build=0 targets=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --snapshot) snapshot=1 ;;
      --skip-build) skip_build=1 ;;
      -h|--help) usage ;;
      -*) die "unknown option $1" ;;
      *) targets+=("$1") ;;
    esac
    shift
  done
  # build-all.sh makes both parts: a server alone only for named CPU types.
  local whole=0
  [ "$PART" = server ] || [ ${#targets[@]} -eq 0 ] || die "a client release has every platform: name no CPU type"
  [ ${#targets[@]} -gt 0 ] || { targets=("${LINUX_TARGETS[@]}"); whole=1; }
  local v tag commit label; v=$(version); tag="$PART-v$v"; commit=$(git rev-parse --short=12 HEAD)
  if [ "$snapshot" = 0 ]; then
    [ -z "$(git status --porcelain)" ] || die "uncommitted changes: a release is built from a clean tree (or use --snapshot)"
    at_tag "$tag" || die "HEAD is not tagged $tag: run scripts/release.sh bump $PART X.Y.Z first (or use --snapshot)"
    label="$PART-$v"
  else
    # Not "$( [ … ] && echo .dirty)": in a clean tree that substitution fails and set -e
    # ended the script without a word.
    label="$PART-$v-snapshot.$commit"
    if [ -n "$(git status --porcelain)" ]; then label="$label.dirty"; fi
  fi
  local OUT="dist/release/$label"
  [ ! -e "$OUT" ] || die "$OUT exists already; remove it to build again"
  export SOURCE_DATE_EPOCH; SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
  # shellcheck disable=SC1091
  source scripts/rust-env.sh >/dev/null
  # dist_bin, where build-all.sh put each target's binaries.
  # shellcheck source=scripts/lib/dist.sh
  source scripts/lib/dist.sh
  ensure_key
  if [ "$snapshot" = 0 ] && [ -n "$(git status --porcelain deploy/update-keys)" ]; then
    # A new public key belongs in the release it signs: commit it and move the
    # tag, unless the tag was already published.
    if [ -n "$(git remote)" ] && git ls-remote --tags "$(git remote | head -1)" "$tag" 2>/dev/null | grep -q .; then
      die "made a new key, but $tag is already pushed: commit deploy/update-keys and release a new version"
    fi
    git add deploy/update-keys
    git commit -q -m "Release signing key"
    git tag -f -a "$tag" -m "$(title) $v" >/dev/null
    commit=$(git rev-parse --short=12 HEAD)
    SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
    say "committed the new public key and moved $tag to it"
  fi
  local keyarg=(); [ -z "${TAPKVM_RELEASE_KEY:-}" ] || keyarg=(--key "$TAPKVM_RELEASE_KEY")

  if [ "$skip_build" = 0 ]; then
    if [ "$whole" = 1 ]; then
      say "building every target and the clients (scripts/build-all.sh)"
      scripts/build-all.sh
    else
      say "building ${#targets[@]} targets (scripts/build-all.sh)"
      scripts/build-all.sh "${targets[@]}"
    fi
    [ "$PART" = client ] || scripts/build-firmware.sh
  fi
  # The release folder is new (checked above): only this run's signed files go in (D142).
  mkdir -p "$OUT"
  if [ "$PART" = server ]; then server_files; else client_files; fi
  if [ -f dist/prod/sbom.cdx.json ]; then
    jq --arg n "tapkvm-$PART" --arg v "$v" '.metadata.component.name = $n | .metadata.component.version = $v' dist/prod/sbom.cdx.json > "$OUT/tapkvm-$PART-$v-sbom.cdx.json"
  fi
  cp docs/PLATFORMS.md "$OUT/PLATFORMS.md"
  rm -f "$OUT/SHA256SUMS" "$OUT/sbom.cdx.json"   # package.sh's own list; one list below

  say "notes and manifest"
  { echo "# $(title) $v"; echo
    if [ "$snapshot" = 1 ]; then echo "Snapshot of commit $commit, not a release."; echo; notes_of Unreleased
    else notes_of "$v"; fi
  } > "$OUT/RELEASE-NOTES.md"
  jq -n --arg part "$PART" --arg version "$v" --arg label "$label" --arg commit "$commit" --argjson snapshot "$snapshot" \
    '{part:$part, version:$version, name:$label, tag:(if $snapshot == 1 then null else $part + "-v" + $version end), commit:$commit, snapshot:($snapshot == 1)}' \
    | seal "$OUT" "$v"
  cmd_verify "$OUT"
  echo "release $label: $OUT/ ($(find "$OUT" -mindepth 1 -maxdepth 1 | wc -l) files)"
}

cmd_verify() {
  local d="${1:-}"; [ -d "$d" ] || die "usage: scripts/release.sh verify DIR"
  # shellcheck disable=SC1091
  source scripts/rust-env.sh >/dev/null
  # A release with files that GitHub built on Windows, macOS or for Android has a second list.
  local list f lists=(SHA256SUMS); [ ! -e "$d/SHA256SUMS-desktop" ] || lists+=(SHA256SUMS-desktop)
  for list in "${lists[@]}"; do
    (cd "$d" && sha256 --quiet -c "$list") || die "$d/$list: checksums do not match"
    cargo xtask verify-sig "$d/$list" || die "$list signature is not valid"
  done
  for f in "$d"/*; do
    f=${f##*/}; case "$f" in SHA256SUMS|SHA256SUMS.sig|SHA256SUMS-desktop|SHA256SUMS-desktop.sig) continue ;; esac
    (cd "$d" && awk '{ sub(/^[^ ]+ [ *]/, ""); print }' "${lists[@]}") | grep -qxF "$f" || die "$d/$f is in no signed list"
  done
  jq -e --argjson fmt "$RELEASE_FORMAT" '.release_format == $fmt' "$d/RELEASE.json" >/dev/null \
    || die "$d/RELEASE.json: release format $(jq -r .release_format "$d/RELEASE.json") is not $RELEASE_FORMAT"
  echo "$d: checksums and signature OK"
  scripts/lib/check-versions.sh --release "$d"
}

repo() {
  # shellcheck source=packaging/project.env
  source packaging/project.env
  local r="${TAPKVM_REPO:-$PROJECT_REPO}"
  [ -n "$r" ] || die "no repository: PROJECT_REPO in packaging/project.env"
  echo "$r"
}
is_draft() { gh release view "$1" -R "$2" --json isDraft --jq .isDraft; }
# The newest joint release at GitHub that is public. Copies from before 1.3.0 look only at
# "Latest", so "Latest" is always this one (D179, D199). The first of them is v1.3.0.
newest_joint() {
  { echo v1.3.0; gh api "repos/$1/releases?per_page=100" --paginate --jq '.[] | select(.draft or .prerelease | not) | .tag_name'; } \
    | grep -xE 'v[0-9]+\.[0-9]+\.[0-9]+' | sort -V | tail -1
}

# The one version of a joint release (D199). A pre-release is refused: no program takes one.
joint_version() {
  local s c; s=$(scripts/lib/version.sh server); c=$(scripts/lib/version.sh client)
  [ "$s" = "$c" ] || die "a joint release needs one version: the server is $s, the clients are $c in this checkout. See docs/RELEASING.md, \"Parts that were published at different times\""
  case "$s" in *-*) die "$s is a pre-release: no program takes one, so it gets no joint release" ;; esac
  echo "$s"
}
# The commit of a joint release: the newer one of the two parts.
joint_commit() {
  local s c
  s=$(git rev-parse -q --verify "refs/tags/server-v$1^{commit}") || die "no tag server-v$1"
  c=$(git rev-parse -q --verify "refs/tags/client-v$1^{commit}") || die "no tag client-v$1"
  if git merge-base --is-ancestor "$s" "$c"; then echo "$c"
  elif git merge-base --is-ancestor "$c" "$s"; then echo "$s"
  else die "server-v$1 and client-v$1 are on two branches: a joint release needs one line of commits"; fi
}

remote() { git remote | head -1; }
# GitHub has the tag $1 on the same commit. The commit of an annotated tag is on the second
# line, "<tag>^{}".
tag_is_pushed() {
  [ "$(git ls-remote "$(remote)" "refs/tags/$1" "refs/tags/$1^{}" | tail -1 | cut -f1)" = "$(git rev-parse "refs/tags/$1^{commit}")" ]
}
# manifest_is DIR PART VERSION TAG: RELEASE.json in DIR is of this release, built from its tag.
manifest_is() {
  local c
  jq -e --arg p "$2" --arg v "$3" --arg t "$4" '.part == $p and .version == $v and .tag == $t and .snapshot == false' "$1/RELEASE.json" >/dev/null \
    || die "$4: RELEASE.json is of another release"
  c=$(jq -r .commit "$1/RELEASE.json")
  [ "$(git rev-parse -q --verify "$c^{commit}")" = "$(git rev-parse "refs/tags/$4^{commit}")" ] || die "$4 was built from $c, not from its tag"
}

# The joint tag of version $1 is on $2, the commit of joint_commit, and GitHub has the same three tags.
joint_tags() {
  local t at
  at=$(git rev-parse -q --verify "refs/tags/v$1^{commit}") || die "there is no tag v$1 on $2: scripts/release.sh tag joint, then push it"
  [ "$at" = "$2" ] || die "the tag v$1 is on another commit than the newer part ($2). If a part was made again: docs/RELEASING.md, \"The joint release\""
  for t in "server-v$1" "client-v$1" "v$1"; do
    tag_is_pushed "$t" || die "the tag $t at $(remote) is missing or on another commit (scripts/release-github.sh push-tag)"
  done
}
# The joint release $1 at GitHub still has the files of the two parts there. A part that was
# made again after it has other files under the same version. The manifests and the lists are
# enough for this: `verify` checked the files against them.
joint_is_current() {
  local v=$1 R=$2 W p t d at
  at=$(joint_commit "$v")
  joint_tags "$v" "$at"
  W=$(mktemp -d); JOINT_TMP=$W; trap 'rm -rf "${JOINT_TMP:?}"' EXIT
  for t in "v$v" "server-v$v" "client-v$v"; do
    gh release download "$t" -R "$R" -D "$W/$t" -p RELEASE.json -p 'SHA256SUMS*' || die "cannot read the lists of $t at $R"
  done
  for p in server client; do
    [ "$(jq -r --arg p "$p" '.parts[$p].commit' "$W/v$v/RELEASE.json")" = "$(jq -r .commit "$W/$p-v$v/RELEASE.json")" ] \
      || die "the draft v$v has $p-v$v of another commit: make it again (docs/RELEASING.md)"
    # The parts list neither their own lists nor, in the first list, the files of the second one.
    (cd "$W/$p-v$v"; cat SHA256SUMS; [ ! -e SHA256SUMS-desktop ] || { cat SHA256SUMS-desktop; sha256 SHA256SUMS-desktop*; }) >> "$W/parts"
  done
  # The joint release has its own notes and manifest, and one PLATFORMS.md of the two.
  for d in "$W/parts" "$W/v$v/SHA256SUMS"; do
    awk '{ h = $1; sub(/^[^ ]+ [ *]/, ""); if ($0 !~ /^(RELEASE\.json|RELEASE-NOTES\.md|PLATFORMS\.md)$/) print h "  " $0 }' "$d" | sort -u > "$d.files"
  done
  d=$(comm -3 "$W/parts.files" "$W/v$v/SHA256SUMS.files" | sed 's/^[^ ]*  //' | sort -u | tr '\n' ' ')
  [ -z "$d" ] || die "the draft v$v does not have the files of both parts: make it again (docs/RELEASING.md). Different: $d"
}

# The joint release from the releases of both parts, which can be drafts (D199). Nothing is
# built: the files are those that GitHub built and that were tested.
cmd_joint() {
  local v at t p f name R OUT W
  [[ "${1:-}" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "give the version of both parts: scripts/release.sh joint 1.4.0"
  v=$(joint_version)
  [ "$v" = "$1" ] || die "both parts are $v here, not $1"
  OUT="dist/release/$v"; [ ! -e "$OUT" ] || die "$OUT exists already; remove it to make it again"
  at=$(joint_commit "$v"); R=$(repo)
  joint_tags "$v" "$at"
  if is_draft "v$v" "$R" >/dev/null 2>&1; then die "the release v$v is at GitHub already"; fi
  need_key
  # shellcheck disable=SC1091
  source scripts/rust-env.sh >/dev/null
  ensure_key

  W=$(mktemp -d); JOINT_TMP=$W; trap 'rm -rf "${JOINT_TMP:?}"' EXIT
  mkdir "$W/joint"
  for p in server client; do
    t="$p-v$v"
    say "$t: download and check"
    gh release download "$t" -R "$R" -D "$W/$p" || die "no release $t at GitHub"
    # Macs and Android look in the second list only.
    [ "$p" = server ] || [ -f "$W/$p/SHA256SUMS-desktop" ] || die "$t has no SHA256SUMS-desktop"
    cmd_verify "$W/$p"
    manifest_is "$W/$p" "$p" "$v" "$t"
    for f in "$W/$p"/*; do
      name=${f##*/}
      case "$name" in
        RELEASE.json|RELEASE-NOTES.md|SHA256SUMS|SHA256SUMS.sig) continue ;;
        # A guide, and the newer commit has the right one.
        PLATFORMS.md) [ "$(git rev-parse "$t^{commit}")" = "$at" ] || continue ;;
        *) [ ! -e "$W/joint/$name" ] || cmp -s "$f" "$W/joint/$name" || die "$name is not the same file in both parts" ;;
      esac
      cp "$f" "$W/joint/$name"
    done
  done

  say "notes, manifest and signature"
  joint_notes "$v" "$W/server/RELEASE-NOTES.md" "$W/client/RELEASE-NOTES.md" > "$W/joint/RELEASE-NOTES.md"
  SOURCE_DATE_EPOCH=$(git log -1 --format=%ct "$at")
  jq -n --arg v "$v" --arg at "${at:0:12}" --slurpfile s "$W/server/RELEASE.json" --slurpfile c "$W/client/RELEASE.json" \
    '{part:"joint", version:$v, name:$v, tag:("v" + $v), commit:$at, snapshot:false,
      parts:{server:($s[0] | {tag, commit}), client:($c[0] | {tag, commit})}}' | seal "$W/joint" "$v"
  mkdir -p dist/release; mv "$W/joint" "$OUT"
  cmd_verify "$OUT"
  say "draft v$v"
  gh release create "v$v" -R "$R" --draft --latest=false --verify-tag --title "TapKVM $v" --notes-file "$OUT/RELEASE-NOTES.md" "$OUT"/*
  echo "draft v$v from $OUT/. Next: scripts/release-github.sh check-draft joint, publish both parts, then scripts/release.sh publish joint"
}

# Make a draft public (D160). GitHub marks a new release "Latest" by itself, so the command
# says what must be "Latest", and the result is read back.
cmd_publish() {
  local v tag R p now want name
  if [ "${1:-}" = joint ]; then v=$(joint_version); tag="v$v"; name="TapKVM $v"
  else part "${1:-}"; v=$(version); tag="$PART-v$v"; name="$(title) $v"; fi
  R=$(repo)
  [ "$(is_draft "$tag" "$R")" = true ] || die "$tag is not a draft at $R"
  want=$(newest_joint "$R")
  if [ "${1:-}" = joint ]; then
    for p in server client; do
      [ "$(is_draft "$p-v$v" "$R")" = false ] || die "publish $p-v$v first: $tag has its files"
    done
    newer "$v" "${want#v}" || die "$want is public already, and $v is older"
    joint_is_current "$v" "$R"
    want=$tag
    gh release edit "$tag" -R "$R" --draft=false --latest --verify-tag --title "$name"
  else
    gh release edit "$tag" -R "$R" --draft=false --latest=false --verify-tag --title "$name"
  fi
  now=$(gh api "repos/$R/releases/latest" --jq .tag_name)
  [ "$now" = "$want" ] || die "GitHub's \"Latest\" is $now now, and it must be $want: copies from before 1.3.0 look only there. Put it right: gh release edit $want -R $R --latest"
  if [ "$tag" = "$want" ]; then echo "published $tag, and it is \"Latest\" now"; else echo "published $tag; \"Latest\" is still $want"; fi
}

# A script that sources this file gets the functions only.
[ "${BASH_SOURCE[0]}" = "$0" ] || return 0

case "${1:-}" in
  status) cmd_status ;;
  bump) shift; cmd_bump "$@" ;;
  tag) shift; cmd_tag "$@" ;;
  publish) shift; cmd_publish "$@" ;;
  joint) shift; cmd_joint "$@" ;;
  build) shift; cmd_build "$@" ;;
  verify) shift; cmd_verify "$@" ;;
  -h|--help|"") usage ;;
  *) die "unknown command $1 (see --help)" ;;
esac
