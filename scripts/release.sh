#!/usr/bin/env bash
# Versioned releases (D90): one version for everything, from Cargo.toml.
#
#   scripts/release.sh status              # version, tag, changelog, what a build would make
#   scripts/release.sh bump X.Y.Z[-pre] [--no-tag]
#                                          # set the version, close the changelog section,
#                                          #   commit "Release X.Y.Z" and tag vX.Y.Z (local);
#                                          #   --no-tag: tag later (after `build --snapshot`
#                                          #   and scripts/test-distros.sh, D142)
#   scripts/release.sh tag                 # tag HEAD, a "Release X.Y.Z" commit, as vX.Y.Z
#   scripts/release.sh build [--snapshot] [--skip-build] [TARGET…]
#                                          # everything below into dist/release/<version>/
#   scripts/release.sh verify DIR          # checksums and signature of a release folder
#
# Versioning rules (docs/RELEASING.md):
#   - SemVer. The workspace version in Cargo.toml is the only place it is set;
#     every binary, package, file name, tag and CHANGELOG section follows it.
#   - A release build needs a clean tree whose HEAD is tagged v<version>.
#     --snapshot builds anything, into dist/release/<version>-snapshot.<commit>/,
#     marked as a snapshot in RELEASE.json (for testing, never published).
#   - The release folder itself is versioned: RELEASE.json carries
#     "release_format" (this script's output layout), the update packages carry
#     their own format number (tapkvm-pkg), so tools can tell what they read.
#
# A release folder holds, per CPU type:
#   tapkvm-<v>-<target>.tapkvmpkg     signed update package (System → Maintenance → Update TapKVM)
#   tapkvm-server_<v>_<arch>.deb, tapkvm-server-<v>-<rel>.<arch>.rpm
# and per client platform (D144): tapkvm-client_<v>_<arch>.deb,
#   tapkvm-client-<v>-<rel>.<arch>.rpm, tapkvm-client-<v>-linux-<arch>.tar.gz,
#   and the same for older systems (D153, glibc 2.17): tapkvm-client-compat_<v>_<arch>.deb,
#   tapkvm-client-compat-<v>-<rel>.<arch>.rpm, tapkvm-client-<v>-linux-<arch>-compat.tar.gz,
#   tapkvm-client-<v>-windows-<arch>.zip, TapKVM-<v>-macos-<set>.dmg
# and once: tapkvm-<v>-sbom.cdx.json, RELEASE-NOTES.md (from CHANGELOG.md),
# RELEASE.json, SHA256SUMS and SHA256SUMS.sig (signed with the release key).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
RELEASE_FORMAT=1
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
say() { printf '\033[1;36m==> %s\033[0m\n' "$*"; }
usage() { sed -n '2,34p' "$0"; exit "${1:-0}"; }
SEMVER='^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$'
LINUX_TARGETS=(arm-unknown-linux-musleabihf armv7-unknown-linux-musleabihf aarch64-unknown-linux-musl riscv64gc-unknown-linux-musl x86_64-unknown-linux-musl)

version() { sed -n '/^\[workspace.package\]/,/^\[/ s/^version = "\(.*\)"/\1/p' Cargo.toml; }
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
# The CHANGELOG.md section of version $1 (without its heading).
notes_of() {
  awk -v v="$1" '
    /^## \[/ { if (on) exit; if (index($0, "## [" v "]") == 1) { on = 1; next } }
    on { print }' CHANGELOG.md
}

cmd_status() {
  local v; v=$(version)
  echo "version:   $v (Cargo.toml)"
  if git rev-parse -q --verify "refs/tags/v$v" >/dev/null; then
    echo "tag:       v$v ($(git rev-parse --short "v$v^{commit}"))"
  else
    echo "tag:       none for v$v"
  fi
  if [ "$(git describe --exact-match --tags HEAD 2>/dev/null || true)" = "v$v" ] && [ -z "$(git status --porcelain)" ]; then
    echo "HEAD:      clean and tagged v$v: 'build' makes release $v"
  else
    echo "HEAD:      not a release ($(git rev-parse --short HEAD)$( [ -n "$(git status --porcelain)" ] && echo ", uncommitted changes")): use 'build --snapshot', or 'bump'"
  fi
  if grep -q "^## \[$v\]" CHANGELOG.md; then echo "changelog: section [$v] present"; else echo "changelog: no [$v] section yet ('bump' moves [Unreleased] there)"; fi
  echo "key:       $(for k in deploy/update-keys/*.pub; do [ -e "$k" ] && printf '%s ' "${k##*/}"; done)"
}

# The release signing key (D89). Made once when there is none: the private key
# outside the repository (0600, back it up offline), the public key in
# deploy/update-keys/ (committed; every device trusts it). Never made in CI: a
# key that exists only on a runner would sign updates no one can repeat.
# Either way the key must match a committed public key, so a release is never
# signed with a key devices don't trust.
release_key() { echo "${TAPKVM_RELEASE_KEY:-$HOME/.config/tapkvm/release-key.pk8}"; }
ensure_key() {
  local key probe; key=$(release_key)
  if [ ! -f "$key" ]; then
    [ -z "${CI:-}" ] || die "no release signing key in CI: set TAPKVM_RELEASE_KEY_B64 (docs/RELEASING.md)"
    say "no release signing key: making one at $key"
    cargo xtask release-key --key "$key"
    echo "  BACK UP $key NOW (offline, e.g. an encrypted USB stick). Whoever has it can"
    echo "  sign updates every device installs; without it, devices can't take updates"
    echo "  from you until you ship a new key (docs/RELEASING.md \"Changing the key\")."
  fi
  probe=$(mktemp); echo "tapkvm release key check" > "$probe"
  if ! { cargo xtask sign "$probe" --key "$key" >/dev/null 2>&1 && cargo xtask verify-sig "$probe" >/dev/null 2>&1; }; then
    rm -f "$probe" "$probe.sig"
    die "$key doesn't match any public key in deploy/update-keys/: devices wouldn't trust it"
  fi
  rm -f "$probe" "$probe.sig"
}

cmd_bump() {
  local new="" cur notag=0 a; cur=$(version)
  for a in "$@"; do
    case "$a" in --no-tag) notag=1 ;; *) new="$a" ;; esac
  done
  [[ "$new" =~ $SEMVER ]] || die "give a SemVer version: scripts/release.sh bump 1.2.3 (or 1.2.3-rc.1)"
  newer "$new" "$cur" || die "$new is not newer than $cur"
  [ -z "$(git status --porcelain)" ] || die "commit or stash your changes first"
  ! git rev-parse -q --verify "refs/tags/v$new" >/dev/null || die "tag v$new exists already"
  grep -q '^## \[Unreleased\]' CHANGELOG.md || die "CHANGELOG.md has no [Unreleased] section"
  notes_of Unreleased | grep -q '[^[:space:]]' || die "CHANGELOG.md [Unreleased] is empty: write what changed first"
  # shellcheck disable=SC1091
  source scripts/rust-env.sh >/dev/null
  # shellcheck source=scripts/lib/dist.sh
  source scripts/lib/dist.sh
  ensure_key
  say "version $cur -> $new"
  # perl, not `sed -i`: GNU and BSD (macOS) sed disagree about -i, \n and 0,/re/.
  NEW="$new" perl -0pi -e 's/(\[workspace\.package\]\n(?:(?!\[)[^\n]*\n)*?version = )"[^"\n]*"/$1"$ENV{NEW}"/' Cargo.toml
  # Our own crates pin each other by version too (`{ version = "X", path = … }`),
  # and the keyboard-bridge firmware (outside the workspace) follows the release.
  NEW="$new" perl -pi -e 's/\{ version = "[^"]+", path = "\.\.\//{ version = "$ENV{NEW}", path = "..\//' crates/*/Cargo.toml xtask/Cargo.toml android/Cargo.toml
  NEW="$new" perl -0pi -e 's/^version = ".*"$/version = "$ENV{NEW}"/m' firmware/tapkvm-hid-bridge/Cargo.toml
  NEW="$new" perl -0pi -e 's/(name = "tapkvm-hid-(?:bridge|proto)"\nversion = )"[^"]+"/$1"$ENV{NEW}"/g' firmware/tapkvm-hid-bridge/Cargo.lock
  # shellcheck disable=SC1091
  source scripts/rust-env.sh >/dev/null
  cargo update --workspace --offline -q 2>/dev/null || cargo update --workspace -q
  NEW="$new" DAY="$(date -u +%Y-%m-%d)" perl -pi -e 's/^## \[Unreleased\]$/## [Unreleased]\n\n## [$ENV{NEW}] - $ENV{DAY}/' CHANGELOG.md
  # The docs must name the new version before the commit (README's version line,
  # HANDOVER's state line): 1.0.18's first release commit still said 1.0.17 and
  # only the pre-push gate saw it. On a problem, put the tree back and stop.
  # README's bold version marks ("Version **X**") follow by themselves; any other
  # line is prose for a person to reword, so the bump stops before its commit
  # and keeps its changes.
  CUR="$cur" NEW="$new" perl -pi -e 's/\*\*\Q$ENV{CUR}\E\*\*/**$ENV{NEW}**/g' README.md
  local docs
  if ! docs=$(bash scripts/lib/check-docs.sh 2>&1); then
    printf '%s\n' "$docs" | grep -v '^docs: ' >&2
    die "the lines above still name $cur. Reword them (or mark old text <!-- history -->), then: git commit -am \"Release $new\" && scripts/release.sh tag"
  fi
  git add README.md deploy/update-keys Cargo.toml Cargo.lock CHANGELOG.md crates/*/Cargo.toml xtask/Cargo.toml android/Cargo.toml firmware/tapkvm-hid-bridge/Cargo.toml firmware/tapkvm-hid-bridge/Cargo.lock
  git commit -q -m "Release $new"
  if [ "$notag" = 1 ]; then
    echo "committed Release $new, not tagged (nothing pushed). Next: scripts/release.sh build --snapshot, scripts/test-distros.sh, then scripts/release.sh tag"
    return
  fi
  git tag -a "v$new" -m "TapKVM $new"
  echo "committed and tagged v$new (nothing pushed). Next: push main, wait for code scanning, then push the tag; GitHub builds the draft release (docs/RELEASING.md, D160)"
}

# Tag the release commit made by `bump --no-tag`.
cmd_tag() {
  local v; v=$(version)
  [ -z "$(git status --porcelain)" ] || die "commit or stash your changes first"
  [ "$(git log -1 --format=%s)" = "Release $v" ] || die "HEAD is not the \"Release $v\" commit"
  ! git rev-parse -q --verify "refs/tags/v$v" >/dev/null || die "tag v$v exists already"
  git tag -a "v$v" -m "TapKVM $v"
  echo "tagged v$v (nothing pushed). Next: push the tag; GitHub builds the draft release (docs/RELEASING.md, D160)"
}

cmd_build() {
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
  # No targets named: the whole release, which includes the Windows and Linux
  # clients (build-all.sh builds those only when it is given no target list).
  local whole=0
  [ ${#targets[@]} -gt 0 ] || { targets=("${LINUX_TARGETS[@]}"); whole=1; }
  local v commit label; v=$(version); commit=$(git rev-parse --short=12 HEAD)
  if [ "$snapshot" = 0 ]; then
    [ -z "$(git status --porcelain)" ] || die "uncommitted changes: a release is built from a clean tree (or use --snapshot)"
    [ "$(git describe --exact-match --tags HEAD 2>/dev/null || true)" = "v$v" ] \
      || die "HEAD is not tagged v$v: run scripts/release.sh bump X.Y.Z first (or use --snapshot)"
    label="$v"
  else
    # Not "$( [ … ] && echo .dirty)": in a clean tree that substitution fails and set -e
    # ended the script without a word.
    label="$v-snapshot.$commit"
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
    if [ -n "$(git remote)" ] && git ls-remote --tags "$(git remote | head -1)" "v$v" 2>/dev/null | grep -q .; then
      die "made a new key, but v$v is already pushed: commit deploy/update-keys and release a new version"
    fi
    git add deploy/update-keys
    git commit -q -m "Release signing key"
    git tag -f -a "v$v" -m "TapKVM $v" >/dev/null
    commit=$(git rev-parse --short=12 HEAD)
    SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
    say "committed the new public key and moved v$v to it"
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
  fi
  # The release folder is new (checked above): only this run's signed files go in (D142).
  mkdir -p "$OUT"
  local b
  for t in "${targets[@]}"; do
    b=$(dist_bin prod "$t")
    [ -x "$b/tapkvm-server" ] || die "$b/tapkvm-server missing (build it, or drop --skip-build)"
    # D134: never package a binary left over from another version or variant.
    [ "$(sed -n 's/^version=//p' "$b/VARIANT" 2>/dev/null)" = "$v" ] || die "$b was built for version '$(sed -n 's/^version=//p' "$b/VARIANT" 2>/dev/null)', not $v: scripts/build-all.sh $t"
    [ "$(head -1 "$b/VARIANT" 2>/dev/null)" = prod ] || die "$b holds a development build: scripts/build-all.sh $t"
    "$b/tapkvm-server" --version >/dev/null 2>&1 || file "$b/tapkvm-server" | grep -qE "statically linked|static-pie linked" || die "$b/tapkvm-server is not usable"
    say "update package $t"
    cargo xtask bundle --target "$t" --binary "$b/tapkvm-server" ${keyarg[@]+"${keyarg[@]}"} -o "$OUT/tapkvm-$v-$t.tapkvmpkg"
  done
  say ".deb and .rpm"
  scripts/package.sh deb --version "$v" --out "$OUT"
  scripts/package.sh rpm --version "$v" --out "$OUT"
  if [ -f dist/prod/sbom.cdx.json ]; then cp dist/prod/sbom.cdx.json "$OUT/tapkvm-$v-sbom.cdx.json"; fi
  # Clients built on this machine (scripts/build-all.sh): the Windows zips
  # with their installer (x64 and ARM), and the Linux clients (x64 built here,
  # ARM cross-built). macOS needs a Mac: scripts/build-macos.sh there, and its
  # dist/prod/bin/macos-*/ are added when present and of this version.
  # A client left in dist/ by an earlier version is never packaged under this
  # one's name (it happened: 1.0.1 and 1.0.2 shipped the 1.0.0 viewers).
  built_for() { sed -n 's/^version=//p' "$1/VARIANT" 2>/dev/null; }
  local P=dist/prod/bin
  for vd in "$P"/windows-* "$P"/linux-*; do
    [ -e "$vd/tapkvm-client.exe" ] || [ -e "$vd/tapkvm-client" ] || continue
    [ "$(built_for "$vd")" = "$v" ] || die "$vd was built for version '$(built_for "$vd")', not $v: run scripts/build-all.sh (or this command without --skip-build and without a target list)"
  done
  for vd in "$P"/macos-*/; do
    [ -d "$vd" ] || continue
    [ "$(built_for "$vd")" = "$v" ] || die "$vd was built for version '$(built_for "$vd")', not $v: scripts/build-macos.sh on a Mac"
  done
  [ "$whole" = 0 ] || [ -f "$P/windows-x64/tapkvm-client.exe" ] || die "the Windows client is missing from a whole release"
  if [ "$whole" = 1 ]; then
    # D153: each Linux client also as tapkvm-client-compat (glibc 2.17, older systems).
    for need in "$P/windows-arm64/tapkvm-client.exe" \
                "$P/linux-x86_64/tapkvm-client" "$P/linux-aarch64/tapkvm-client" "$P/linux-armv7/tapkvm-client" \
                "$P/linux-x86_64/tapkvm-client-compat" "$P/linux-aarch64/tapkvm-client-compat" "$P/linux-armv7/tapkvm-client-compat"; do
      [ -f "$need" ] || die "$need is missing from a whole release (scripts/build-all.sh makes it)"
    done
  fi
  local wd wa
  for wa in x64 arm64; do
    wd="$P/windows-$wa"
    [ -f "$wd/tapkvm-client.exe" ] || continue
    say "Windows client ($wa)"
    scripts/package.sh windows --exe "$wd/tapkvm-client.exe" --arch "$wa" --version "$v" --out "$OUT"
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
  # Raspberry Pi 3B and up (3B, 3B+, 4, 5, Zero 2 W), in one download (D130):
  # the server and the client, for a 64-bit
  # and for a 32-bit Raspberry Pi OS. The same files are also in this folder
  # under their own names; this is the set for people who look for their board.
  # .deb file names carry Debian's version: "1.1.0-rc.1" is "1.1.0~rc.1" (D134).
  local pb="tapkvm-$v-raspberry-pi-3b-and-up" pd dv="${v%%+*}"; dv="${dv/-/\~}"
  if [ -f "$OUT/tapkvm-client-$v-linux-aarch64.tar.gz" ] && [ -f "$OUT/tapkvm-server_${dv}_arm64.deb" ] && [ -f "$OUT/tapkvm-$v-armv7-unknown-linux-musleabihf.tapkvmpkg" ]; then
    say "Raspberry Pi 3B and up, in one download"
    pd=$(mktemp -d); mkdir -p "$pd/$pb/64-bit" "$pd/$pb/32-bit"
    cp "$OUT/tapkvm-server_${dv}_arm64.deb" "$OUT/tapkvm-client_${dv}_arm64.deb" "$OUT/tapkvm-$v-aarch64-unknown-linux-musl.tapkvmpkg" \
       "$OUT/tapkvm-client-$v-linux-aarch64.tar.gz" "$pd/$pb/64-bit/"
    cp "$OUT/tapkvm-server_${dv}_armhf.deb" "$OUT/tapkvm-client_${dv}_armhf.deb" "$OUT/tapkvm-$v-armv7-unknown-linux-musleabihf.tapkvmpkg" \
       "$OUT/tapkvm-client-$v-linux-armv7.tar.gz" "$pd/$pb/32-bit/"
    cp docs/PLATFORMS.md LICENSE THIRD_PARTY_NOTICES.md "$pd/$pb/"
    sed "s/@VERSION@/$v/g" packaging/raspberry-pi-3b-and-up.txt > "$pd/$pb/README.txt"
    tar --sort=name --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner -czf "$OUT/$pb.tar.gz" -C "$pd" "$pb"
    rm -rf "$pd"
  elif [ "$whole" = 1 ]; then
    die "the Raspberry Pi 3B-and-up set cannot be made: its 64-bit or 32-bit files are missing from $OUT"
  fi
  cp docs/PLATFORMS.md "$OUT/PLATFORMS.md"
  rm -f "$OUT/SHA256SUMS" "$OUT/sbom.cdx.json"   # package.sh's own list; one list below

  say "notes and manifest"
  { echo "# TapKVM $v"; echo
    if [ "$snapshot" = 1 ]; then echo "Snapshot of commit $commit, not a release."; echo; notes_of Unreleased
    else notes_of "$v"; fi
  } > "$OUT/RELEASE-NOTES.md"
  (
    cd "$OUT"
    for f in *; do
      [ -f "$f" ] || continue
      local kind=other target=""
      case "$f" in
        *.tapkvmpkg) kind=update; target=${f#tapkvm-"$v"-}; target=${target%.tapkvmpkg} ;;
        *.deb) kind=deb ;; *.rpm) kind=rpm ;;
        tapkvm-client-*-windows-x64.zip) kind=client; target=windows ;;
        tapkvm-client-*-windows-arm64.zip) kind=client; target=windows-arm64 ;;
        tapkvm-*-raspberry-pi-3b-and-up.tar.gz) kind=bundle; target=raspberry-pi-3b-and-up ;;
        PLATFORMS.md) kind=guide ;;
        TapKVM-*-macos-*.dmg) kind=client; target=${f#TapKVM-"$v"-}; target=${target%.dmg} ;;
        tapkvm-client-*.tar.gz) kind=client; target=${f#tapkvm-client-"$v"-}; target=${target%.tar.gz} ;;
        *sbom*) kind=sbom ;; RELEASE-NOTES.md) kind=notes ;;
      esac
      jq -n --arg file "$f" --arg kind "$kind" --arg target "$target" \
        --arg sha256 "$(sha256 "$f" | cut -d' ' -f1)" --argjson size "$(wc -c < "$f" | tr -d ' ')" \
        '{file:$file, kind:$kind, target:$target, size:$size, sha256:$sha256}'
    done | jq -s --argjson fmt "$RELEASE_FORMAT" --arg version "$v" --arg label "$label" --arg commit "$commit" \
      --argjson snapshot "$snapshot" --argjson created "$SOURCE_DATE_EPOCH" \
      '{release_format:$fmt, version:$version, name:$label, tag:(if $snapshot == 1 then null else "v" + $version end),
        commit:$commit, snapshot:($snapshot == 1), created:$created, artifacts:.}' > RELEASE.json
    sha256 -- * | grep -v ' SHA256SUMS' > SHA256SUMS
  )
  cargo xtask sign "$OUT/SHA256SUMS" ${keyarg[@]+"${keyarg[@]}"}
  cmd_verify "$OUT"
  echo "release $label: $OUT/ ($(find "$OUT" -mindepth 1 -maxdepth 1 | wc -l) files)"
}

cmd_verify() {
  local d="${1:-}"; [ -d "$d" ] || die "usage: scripts/release.sh verify DIR"
  (cd "$d" && if command -v sha256sum >/dev/null; then sha256sum --quiet -c SHA256SUMS; else shasum -a 256 --quiet -c SHA256SUMS; fi) || die "checksums do not match"
  # shellcheck disable=SC1091
  source scripts/rust-env.sh >/dev/null
  cargo xtask verify-sig "$d/SHA256SUMS" || die "SHA256SUMS signature is not valid"
  jq -e --argjson fmt "$RELEASE_FORMAT" '.release_format == $fmt' "$d/RELEASE.json" >/dev/null \
    || die "$d/RELEASE.json: release format $(jq -r .release_format "$d/RELEASE.json") is not $RELEASE_FORMAT"
  echo "$d: checksums and signature OK"
  scripts/lib/check-versions.sh --release "$d"
}

case "${1:-}" in
  status) cmd_status ;;
  bump) shift; cmd_bump "$@" ;;
  tag) cmd_tag ;;
  build) shift; cmd_build "$@" ;;
  verify) shift; cmd_verify "$@" ;;
  -h|--help|"") usage ;;
  *) die "unknown command $1 (see --help)" ;;
esac
