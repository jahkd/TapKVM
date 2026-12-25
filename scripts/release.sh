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
#   scripts/release.sh tag server|client   # tag HEAD, a "Release <part> X.Y.Z" commit
#   scripts/release.sh build server|client [--snapshot] [--skip-build] [TARGET…]
#                                          # the part into dist/release/<part>-<version>/
#                                          #   (TARGET: only these CPU types; server only)
#   scripts/release.sh verify DIR          # checksums, signature and versions of a release folder
#   scripts/release.sh publish server|client
#                                          # make the draft at GitHub public. "Latest" stays v1.3.0
#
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
# A client release holds, per platform (D144): tapkvm-client_<v>_<arch>.deb,
#   tapkvm-client-<v>-<rel>.<arch>.rpm, tapkvm-client-<v>-linux-<arch>.tar.gz,
#   and the same for older systems (D153, glibc 2.17): tapkvm-client-compat_<v>_<arch>.deb,
#   tapkvm-client-compat-<v>-<rel>.<arch>.rpm, tapkvm-client-<v>-linux-<arch>-compat.tar.gz,
#   tapkvm-client-<v>-windows-<arch>.zip, TapKVM-<v>-macos-<set>.dmg (CI adds the Android app)
# and each once: tapkvm-<part>-<v>-sbom.cdx.json, PLATFORMS.md, RELEASE-NOTES.md (from
# CHANGELOG-<part>.md), RELEASE.json, SHA256SUMS and SHA256SUMS.sig (signed with the release key).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
RELEASE_FORMAT=1
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
say() { printf '\033[1;36m==> %s\033[0m\n' "$*"; }
usage() { sed -n '2,38p' "$0"; exit "${1:-0}"; }
SEMVER='^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$'
LINUX_TARGETS=(arm-unknown-linux-musleabihf armv7-unknown-linux-musleabihf aarch64-unknown-linux-musl riscv64gc-unknown-linux-musl x86_64-unknown-linux-musl)

# Copies from before 1.3.0 look only at GitHub's "Latest", so it stays the last joint release (D179).
LATEST=v1.3.0
PART=""
part() { case "${1:-}" in server|client) PART=$1 ;; *) die "say which part: server or client (see --help)" ;; esac; }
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
# The section of version $1 in the part's changelog (without its heading).
notes_of() {
  awk -v v="$1" '
    /^## \[/ { if (on) exit; if (index($0, "## [" v "]") == 1) { on = 1; next } }
    on { print }' "CHANGELOG-$PART.md"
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
  part "${1:-}"; shift
  local new="" cur notag=0 a log="CHANGELOG-$PART.md" files; cur=$(version)
  for a in "$@"; do
    case "$a" in --no-tag) notag=1 ;; *) new="$a" ;; esac
  done
  [[ "$new" =~ $SEMVER ]] || die "give a SemVer version: scripts/release.sh bump $PART 1.2.3 (or 1.2.3-rc.1)"
  newer "$new" "$cur" || die "$new is not newer than $cur"
  [ -z "$(git status --porcelain)" ] || die "commit or stash your changes first"
  ! git rev-parse -q --verify "refs/tags/$PART-v$new" >/dev/null || die "tag $PART-v$new exists already"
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
    files=(crates/tapkvm-client/Cargo.toml android/Cargo.toml)
  fi
  NEW="$new" perl -0pi -e 's/^version = "[^"]*"$/version = "$ENV{NEW}"/m' "${files[@]}"
  [ "$(version)" = "$new" ] || die "the version of the $PART was not set"
  cargo update --workspace --offline -q 2>/dev/null || cargo update --workspace -q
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
    echo "committed Release $PART $new, not tagged (nothing pushed). Next: scripts/release.sh build $PART --snapshot, scripts/test-distros.sh, then scripts/release.sh tag $PART"
    return
  fi
  git tag -a "$PART-v$new" -m "$(title) $new"
  echo "committed and tagged $PART-v$new (nothing pushed). Next: push main, wait for code scanning, then push the tag; GitHub builds the draft release (docs/RELEASING.md, D160)"
}

# Tag the release commit made by `bump --no-tag`.
cmd_tag() {
  part "${1:-}"
  local v; v=$(version)
  [ -z "$(git status --porcelain)" ] || die "commit or stash your changes first"
  [ "$(git log -1 --format=%s)" = "Release $PART $v" ] || die "HEAD is not the \"Release $PART $v\" commit"
  ! git rev-parse -q --verify "refs/tags/$PART-v$v" >/dev/null || die "tag $PART-v$v exists already"
  git tag -a "$PART-v$v" -m "$(title) $v"
  echo "tagged $PART-v$v (nothing pushed). Next: push the tag; GitHub builds the draft release (docs/RELEASING.md, D160)"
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
              "$P/linux-x86_64/tapkvm-client-compat" "$P/linux-aarch64/tapkvm-client-compat" "$P/linux-armv7/tapkvm-client-compat" \
              "$P/linux-armv6/tapkvm-player"; do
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
        PLATFORMS.md) kind=guide ;;
        TapKVM-*-macos-*.dmg) kind=client; target=${f#TapKVM-"$v"-}; target=${target%.dmg} ;;
        tapkvm-client-*.tar.gz) kind=client; target=${f#tapkvm-client-"$v"-}; target=${target%.tar.gz} ;;
        *sbom*) kind=sbom ;; RELEASE-NOTES.md) kind=notes ;;
      esac
      jq -n --arg file "$f" --arg kind "$kind" --arg target "$target" \
        --arg sha256 "$(sha256 "$f" | cut -d' ' -f1)" --argjson size "$(wc -c < "$f" | tr -d ' ')" \
        '{file:$file, kind:$kind, target:$target, size:$size, sha256:$sha256}'
    done | jq -s --argjson fmt "$RELEASE_FORMAT" --arg part "$PART" --arg version "$v" --arg label "$label" --arg commit "$commit" \
      --argjson snapshot "$snapshot" --argjson created "$SOURCE_DATE_EPOCH" \
      '{release_format:$fmt, part:$part, version:$version, name:$label, tag:(if $snapshot == 1 then null else $part + "-v" + $version end),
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

# Make the part's draft public (D160). GitHub marks a new release "Latest" by
# itself, so --latest=false, and the result is read back.
cmd_publish() {
  part "${1:-}"
  local v tag repo now; v=$(version); tag="$PART-v$v"
  # shellcheck source=packaging/project.env
  source packaging/project.env
  repo="${TAPKVM_REPO:-$PROJECT_REPO}"; [ -n "$repo" ] || die "no repository: PROJECT_REPO in packaging/project.env"
  [ "$(gh release view "$tag" -R "$repo" --json isDraft --jq .isDraft)" = true ] || die "$tag is not a draft at $repo"
  gh release edit "$tag" -R "$repo" --draft=false --latest=false --verify-tag
  now=$(gh api "repos/$repo/releases/latest" --jq .tag_name)
  [ "$now" = "$LATEST" ] || die "GitHub's \"Latest\" is $now now, and it must stay $LATEST: copies from before 1.3.0 look only there. Put it back: gh release edit $LATEST -R $repo --latest"
  echo "published $tag; \"Latest\" is still $LATEST"
}

case "${1:-}" in
  status) cmd_status ;;
  bump) shift; cmd_bump "$@" ;;
  tag) shift; cmd_tag "$@" ;;
  publish) shift; cmd_publish "$@" ;;
  build) shift; cmd_build "$@" ;;
  verify) shift; cmd_verify "$@" ;;
  -h|--help|"") usage ;;
  *) die "unknown command $1 (see --help)" ;;
esac
