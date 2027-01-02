#!/usr/bin/env bash
# The steps of a release at GitHub (docs/RELEASING.md). The version is that of the project
# folder, and the repository is PROJECT_REPO in packaging/project.env.
#
# These commands only read GitHub:
#   scripts/release-github.sh alerts
#       the open alerts of code scanning, Dependabot and secret scanning. Exit status 1 if there is one
#   scripts/release-github.sh wait server|client|full
#       wait for the builds of the tags, with a line for each job. Exit status: 0 all is good,
#       1 a job failed, 3 only the macOS build is missing because GitHub gave it no runner,
#       4 only the macOS build is missing and it really failed
#   scripts/release-github.sh check-draft server|client|joint [--accept-files] [--built-here]
#       download the draft and check it: checksums, signatures, versions, commit, the same set
#       of files as the previous release, the notes, and the build provenance of each file that
#       GitHub built. --accept-files: added and missing files are correct in this release.
#       --built-here: this PC built the files, so they have no build provenance
#   scripts/release-github.sh secrets server|client|full|joint [--mac <user>@<host>]
#       is each secret and login of this release there? It shows no value
#
# These commands change something at GitHub, but publish nothing:
#   scripts/release-github.sh push-main
#       push main, wait for code scanning of that commit, then show the open alerts
#   scripts/release-github.sh push-tag server|client|full|joint
#       push the tag (full: the tags of both parts). GitHub then builds the draft of a part.
#       The tag must be on a commit of main that code scanning found good
#   scripts/release-github.sh make-draft client DISK-IMAGE
#       only if the macOS build of GitHub ended without a disk image: put the client release
#       together from the files of that build and the disk image of a Mac
#       (scripts/release-macos.sh), sign it and make the draft
#
# For a release that this PC builds (scripts/release-here.sh does these steps):
#   scripts/release-github.sh take-files client|full
#       wait for the setup programs for Windows and the Android app of the tag, download them,
#       and stop the builds of the tags. Nothing else of them is used
#   scripts/release-github.sh stop-build server|client
#       stop the build of a tag, and wait for its end. Its last job can then make no draft
#   scripts/release-github.sh make-draft server --here FOLDER
#   scripts/release-github.sh make-draft client --here FOLDER DISK-IMAGE
#       make the draft from the release folder of this PC. For the client, the disk image and the
#       files of take-files go in too, with a signed list of their own
#
# "scripts/release.sh publish" makes a draft public. No command here deletes or replaces something.
set -euo pipefail
# shellcheck source=scripts/lib/release-lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/release-lib.sh"

# git_push LOG REF…: through the pre-push hook, never with force. A remote of the form
# https://github.com/… uses the login of gh, which git asks for by itself.
git_push() {
  local log=$1 url login=(); shift
  url=$(git remote get-url --push "$(remote)")
  case "$url" in
    *://*@*) die "the address of the remote $(remote) has a login in it. Remove it (git remote set-url). See $SECRETS_DOC" ;;
    https://github.com/*) login=(-c credential.helper= -c "credential.helper=!gh auth git-credential") ;;
  esac
  case "$url" in *github.com*) [[ "$url" =~ [:/]"$R"(\.git)?/?$ ]] || die "the remote $(remote) is not $R" ;; esac
  mkdir -p "${log%/*}"; echo "$(now) push of $*: the pre-push hook does the full gate first (log: $log)"
  git ${login[@]+"${login[@]}"} push "$(remote)" "$@" > "$log" 2>&1 || {
    grep -E 'FAILED|FAIL|panicked|rejected|error' "$log" | head -20 | cut -c1-200 >&2 || true
    die "the push did not succeed: $log"
  }
}

# What code scanning says about commit $1: "<status> <conclusion>", or nothing.
scan_of() {
  gh run list -R "$R" --workflow codeql.yml -L 50 --json headSha,status,conclusion \
    --jq "[.[] | select(.headSha == \"$1\")][0] // empty | \"\\(.status) \\(.conclusion)\""
}
# Prints each open alert. Fails if there is one, or if a list cannot be read.
cmd_alerts() {
  local kind filter query out n bad=0
  for kind in code-scanning dependabot secret-scanning; do
    query="state=open&per_page=100"
    case "$kind" in
      code-scanning) query="$query&ref=refs/heads/main"
        filter='.[] | "\(.number) \(.rule.security_severity_level // .rule.severity // "-") \(.rule.id) \(.most_recent_instance.location.path // "-") \(.html_url)"' ;;
      dependabot) filter='.[] | "\(.number) \(.security_advisory.severity) \(.dependency.package.name) \(.security_advisory.ghsa_id) \(.html_url)"' ;;
      # GitHub's answer has the secret itself in the field "secret": never take that field.
      secret-scanning) filter='.[] | "\(.number) \(.secret_type) \(.html_url)"' ;;
    esac
    # On an error, gh prints the answer of GitHub: it is not shown.
    out=$(gh api "repos/$R/$kind/alerts?$query" --paginate --jq "$filter" 2>/dev/null) || { echo "$kind: cannot read the alerts (is it on, and has your login the right?)"; bad=1; continue; }
    n=$(grep -c . <<<"$out" || true)
    echo "$kind: $n open"
    [ "$n" = 0 ] || { while IFS= read -r line; do echo "  $kind $line"; done <<<"$out"; bad=1; }
  done
  [ "$bad" = 0 ] || { echo "Correct each alert in the code. Dismiss none without the OK of the owner (docs/RELEASING.md)" >&2; return 1; }
}

cmd_push_main() {
  local commit there merges scan="" end
  [ "$(git symbolic-ref -q --short HEAD)" = main ] || die "check out main first: only main is pushed here"
  need_clean_tree
  commit=$(git rev-parse HEAD)
  there=$(git ls-remote "$(remote)" refs/heads/main | cut -f1)
  # GitHub accepts no merge commit on main, and says so only after the gate of the hook.
  if [ -n "$there" ] && git cat-file -e "$there^{commit}" 2>/dev/null; then
    merges=$(git log --merges --format='%h %s' "$there..$commit")
    [ -z "$merges" ] || die "main has a merge commit, and GitHub refuses it. Make the history linear first (git rebase): $merges"
  fi
  if [ "$there" = "$commit" ]; then echo "GitHub has this commit of main already"
  else git_push "$TAPKVM_LOGS/push-main-$(date +%Y%m%d-%H%M%S).log" refs/heads/main; fi
  echo "$(now) main is ${commit:0:12}. Waiting for code scanning (codeql.yml)"
  end=$((SECONDS + 5400))
  while [ "$SECONDS" -lt "$end" ]; do
    # One question that fails is no reason to stop.
    scan=$(scan_of "$commit" 2>/dev/null || true)
    case "$scan" in completed*) break ;; esac
    sleep "$POLL"
  done
  echo "$(now) code scanning: ${scan:-no run found}"
  cmd_alerts
  [ "$scan" = "completed success" ] || die "code scanning did not end well: gh run list -R $R --workflow codeql.yml"
  echo "main is good. Next: scripts/release.sh tag, then scripts/release-github.sh push-tag"
}

# A tag of a part goes to GitHub only when its commit is on main there, and code scanning found
# no fault in that main (D149).
need_scanned_main() { # COMMIT…
  local main c
  main=$(git ls-remote "$(remote)" refs/heads/main | cut -f1)
  for c in "$@"; do
    git merge-base --is-ancestor "$c" "$main" 2>/dev/null || die "commit ${c:0:12} is not in main at GitHub: scripts/release-github.sh push-main"
  done
  [ "$(scan_of "$main")" = "completed success" ] || die "code scanning has no good result for main at GitHub: scripts/release-github.sh push-main"
  cmd_alerts
}
ci_secrets_of() { # PART: the repository secrets that its build needs
  echo TAPKVM_RELEASE_KEY_B64
  [ "$1" = server ] || printf '%s\n' TAPKVM_ANDROID_KEYSTORE_B64 TAPKVM_ANDROID_KEYSTORE_PASS
}
# The names only. GitHub gives nobody the value of a repository secret.
names_at_github() { gh api "repos/$R/actions/$1?per_page=100" --jq ".$1[].name" 2>/dev/null || die "cannot read the names of the repository $1 at $R. See $SECRETS_DOC"; }

cmd_push_tag() {
  local p v t have vars refs=() commits=() tags=()
  case "${1:-}" in
    joint) v=$(joint_version); t="v$v"; joint_commit "$v" >/dev/null; tag_commit "$t" >/dev/null; tags=("$t"); refs=("refs/tags/$t") ;;
    server|client|full)
      for p in $(parts_of "$1"); do
        v=$(scripts/lib/version.sh "$p"); t="$p-v$v"
        tags+=("$t"); refs+=("refs/tags/$t"); commits+=("$(tag_commit "$t")")
        have=$(names_at_github secrets)
        while IFS= read -r x; do grep -qxF "$x" <<<"$have" || die "the repository secret $x is missing at $R, so the build cannot sign. See $SECRETS_DOC"; done < <(ci_secrets_of "$p")
        # With this variable the build makes no disk image. The rule: let GitHub try each time.
        [ "$p" != server ] || continue
        vars=$(names_at_github variables)
        ! grep -qx MACOS_BUILT_LOCALLY <<<"$vars" \
          || die "the repository variable MACOS_BUILT_LOCALLY is set: delete it (gh variable delete MACOS_BUILT_LOCALLY -R $R), so that GitHub builds the disk image"
      done
      need_scanned_main "${commits[@]}" ;;
    *) die "say which tag: server, client, full or joint (see --help)" ;;
  esac
  for t in "${tags[@]}"; do
    git cat-file tag "$t" 2>/dev/null | grep -qE 'BEGIN (PGP|SSH) SIGNATURE' || echo "note: Git did not sign the tag $t (tag.gpgSign). See $SECRETS_DOC"
  done
  # One push for all, so that the hook runs one time.
  git_push "$TAPKVM_LOGS/push-tag-$(date +%Y%m%d-%H%M%S).log" "${refs[@]}"
  echo "$(now) pushed: ${tags[*]}"
  if [ "$1" = joint ]; then echo "It starts no build. Next: scripts/release.sh joint $v"; else echo "Next: scripts/release-github.sh wait $1"; fi
}

cmd_wait() {
  local parts p v end seen="" line name word id open none=0 rc=0; declare -A state=()
  parts=$(parts_of "${1:-}" "the joint tag starts no build, so there is nothing to wait for")
  for p in $parts; do tag_commit "$p-v$(scripts/lib/version.sh "$p")" >/dev/null; done
  end=$((SECONDS + 36000))
  while :; do
    open=0
    for p in $parts; do
      case "${state[$p]:-}" in ""|running|none) ;; *) continue ;; esac
      v=$(scripts/lib/version.sh "$p")
      # A question that fails (the network) is asked again.
      build_state "$p" "$v" 2>/dev/null || STATE=running JOBS=""
      while IFS=$'\t' read -r name word id; do
        case "$word" in ""|runs|skipped) continue ;; esac
        # These jobs only repeat how the two macOS builds ended.
        case "$name/$word" in macos/FAIL|release-client/no-runner) continue ;; esac
        line="$p/$RUN/$name"; case "$seen" in *"|$line|"*) continue ;; esac
        seen="$seen|$line|"; printf '%s %s  %-9s  %s\n' "$(now)" "$p" "$word" "$name"
        [ "$word" != FAIL ] || echo "      the log: gh run view -R $R --job $id --log-failed"
      done <<<"$JOBS"
      state[$p]=$STATE
      case "$STATE" in
        # GitHub needs some time after a push to start the build.
        none) none=$((none + 1)); [ "$none" -le 10 ] || die "GitHub has no build of $p-v$v: scripts/release-github.sh push-tag $p"; open=1 ;;
        running) open=1 ;;
        passed) echo "$(now) $p-v$v: all jobs are good. Next: scripts/release-github.sh check-draft $p" ;;
        failed) echo "$(now) $p-v$v FAILED: $FAILED"; rc=1 ;;
        no-runner)
          echo "$(now) $p-v$v: GitHub gave the macOS build no macOS runner. All other jobs are good, and there is no draft."
          echo "  Next: scripts/release-macos.sh client <user>@<host>, then scripts/release-github.sh make-draft client <disk image>"
          [ "$rc" = 1 ] || rc=3 ;;
        macos-failed)
          echo "$(now) $p-v$v: the macOS build itself failed. All other jobs are good, and there is no draft."
          echo "  Next: read the log. A fault in the code needs a new version. For another cause, build on a Mac: scripts/release-macos.sh client <user>@<host>"
          [ "$rc" = 1 ] || rc=4 ;;
      esac
    done
    [ "$open" = 1 ] || return "$rc"
    # A job that failed is worth knowing at once.
    [ "$rc" != 1 ] || { echo "the other jobs go on at GitHub"; return 1; }
    [ "$SECONDS" -lt "$end" ] || die "the builds are not complete after 10 hours"
    sleep "$POLL"
  done
}

# --- a draft ---------------------------------------------------------------------------------
# File names with <version> in place of version $1. A pre-release has other forms in a .deb
# (1.4.0~rc.1) and in an .rpm (1.4.0-0.rc.1).
plain_names() {
  local v=${1//./\\.} b
  case "$1" in *-*) b=${v%%-*}; sed -e "s/$b~${v#*-}/<version>/g" -e "s/$b-0\\.${v#*-}/<version>-1/g" -e "s/$v/<version>/g" ;; *) sed "s/$v/<version>/g" ;; esac | LC_ALL=C sort
}
asset_names() { gh release view "$1" -R "$R" --json assets --jq '.assets[].name'; }
# check_files DIR KIND VERSION TAG: the same set of files as the previous release of that kind.
check_files() {
  local all prev old added missing kind=$2 part=$2 prefix="$2-v"
  # A joint release is compared with the one before it, a part with its own.
  [ "$kind" != joint ] || part=server prefix=v
  # An assignment of its own: if GitHub does not answer, the check ends here.
  all=$(public_releases)
  prev=$({ grep "^$prefix" <<<"$all" || true; } | scripts/lib/prev-release.sh "$part" "$3")
  [ -n "$prev" ] || { echo "files: no earlier $kind release to compare with"; return 0; }
  old=${prev##*v}
  asset_names "$prev" | plain_names "$old" > "$WORK/old"
  (cd "$1" && printf '%s\n' *) | plain_names "$3" > "$WORK/new"
  missing=$(LC_ALL=C comm -23 "$WORK/old" "$WORK/new"); added=$(LC_ALL=C comm -13 "$WORK/old" "$WORK/new")
  if [ -z "$missing$added" ]; then echo "files: $(wc -l < "$WORK/new" | tr -d ' '), the same files as $prev"; return 0; fi
  echo "files: not the same as $prev"
  [ -z "$missing" ] || while IFS= read -r f; do echo "  missing: $f"; done <<<"$missing"
  [ -z "$added" ] || while IFS= read -r f; do echo "  added: $f"; done <<<"$added"
  [ "$ACCEPT" = 1 ] || die "added or missing files. If they are correct, use --accept-files"
}
# The notes of a part, made again from the changelog in its tag.
notes_from_tag() { # PART VERSION
  PART=$1; git show "refs/tags/$1-v$2:CHANGELOG-$1.md" > "$WORK/changelog"
  echo "# $(title) $2"; echo; notes_of "$2" "$WORK/changelog"
}
# GitHub can change the line ends and the empty lines at the end.
same_text() { [ "$(tr -d '\r' < "$1")" = "$(tr -d '\r' < "$2")" ]; }
check_notes() { # DIR KIND VERSION TAG
  if [ "$2" = joint ]; then
    notes_from_tag server "$3" > "$WORK/s"; notes_from_tag client "$3" > "$WORK/c"; joint_notes "$3" "$WORK/s" "$WORK/c" > "$WORK/notes"
  else notes_from_tag "$2" "$3" > "$WORK/notes"; fi
  same_text "$WORK/notes" "$1/RELEASE-NOTES.md" || die "RELEASE-NOTES.md is not the changelog section of $3 (the notes of $4)"
  gh release view "$4" -R "$R" --json body --jq .body > "$WORK/body"
  same_text "$WORK/notes" "$WORK/body" || die "the notes that GitHub shows for $4 are not the changelog section of $3"
  echo "notes: equal to the changelog"
}
# GitHub's record says that the workflow built this file from this tag and commit. This reads the
# record. `gh attestation verify` of a newer gh also checks its Sigstore signature.
has_provenance() { # FILE TAG
  local sum; sum=$(sha256 "$1" | cut -d' ' -f1)
  gh api "repos/$R/attestations/sha256:$sum" --jq '.attestations[].bundle.dsseEnvelope.payload' 2>/dev/null | tr -d '\r' | while IFS= read -r p; do base64 -d <<<"$p"; echo; done \
    | jq -es --arg s "$sum" --arg t "refs/tags/$2" --arg c "$(tag_commit "$2")" --arg r "https://github.com/$R" 'any(.[];
        any(.subject[]; .digest.sha256 == $s) and (.predicate.buildDefinition
          | .externalParameters.workflow == {ref: $t, path: ".github/workflows/ci.yml", repository: $r}
            and any(.resolvedDependencies[]; .digest.gitCommit == $c)))' >/dev/null 2>&1
}
check_provenance() { # DIR KIND VERSION
  local f name part n=0 without=() clients=1 skipped=0
  # Only the job "release-client" writes the record. It did not run if a Mac made the disk image.
  if [ "$2" != server ]; then
    build_state client "$3" || die "cannot read the build of client-v$3"
    case "$STATE" in no-runner|macos-failed) clients=0 ;; esac
  fi
  for f in "$1"/*; do
    name=${f##*/}
    case "$name" in
      *.tapkvmpkg|*.uf2|tapkvm-server*.deb|tapkvm-server*.rpm) part=server ;;
      *.deb|*.rpm|*.tar.gz|*.zip|*-setup.exe|*.dmg|*.apk) part=client ;;
      *) continue ;;
    esac
    if [ "$part" = client ] && [ "$clients" = 0 ]; then skipped=$((skipped + 1)); continue; fi
    if has_provenance "$f" "$part-v$3"; then n=$((n + 1)); else without+=("$name"); fi
  done
  [ ${#without[@]} -eq 0 ] || die "no build provenance of the right tag and commit: ${without[*]}"
  [ "$n" = 0 ] || echo "provenance: $n files, each built by GitHub from its tag"
  [ "$skipped" = 0 ] || echo "provenance: $skipped client files have no build provenance, because a Mac made the disk image of client-v$3. The two signed lists give the proof"
}

# The last steps of a client release folder: the second signed list, and the checks.
complete_client() { # DIR VERSION TAG
  (cd "$1" && sha256 -- *.zip *-setup.exe "TapKVM-$2-macos-apple-silicon.dmg" "tapkvm-android-$2.apk" > SHA256SUMS-desktop)
  cargo xtask sign "$1/SHA256SUMS-desktop" --key "$(release_key)" >/dev/null
  cmd_verify "$1"
  manifest_is "$1" client "$2" "$3"
}
new_draft() { # PART VERSION DIR
  local pre=() tag="$1-v$2"
  case "$2" in *-*) pre=(--prerelease) ;; esac
  PART=$1; say "draft $tag"
  gh release create "$tag" -R "$R" --draft --latest=false --verify-tag ${pre[@]+"${pre[@]}"} --title "$(title) $2" --notes-file "$3/RELEASE-NOTES.md" "$3"/*
}
# release-macos.sh writes this record: the disk image is of this version and commit.
need_disk_image() { # DISK-IMAGE VERSION TAG
  local want="TapKVM-$2-macos-apple-silicon.dmg"
  [ "${1##*/}" = "$want" ] || die "the disk image must have the name $want"
  [ "$(cat "$1.record" 2>/dev/null)" = "$(tag_commit "$3") $(sha256 "$1" | cut -d' ' -f1)" ] \
    || die "$1 is not the disk image that scripts/release-macos.sh made from $3"
}

# --- a release that this PC builds -----------------------------------------------------------
# Stops the build of tag $1 at GitHub, and waits for its end: its last job makes a draft.
stop_build() {
  local line id status i
  for ((i = 0; i < 120; i++)); do
    line=$(run_of "$1") || { sleep "$POLL"; continue; }
    [ -n "$line" ] || return 0
    read -r id status _ <<<"$line"
    [ "$status" != completed ] || { echo "$(now) the build of $1 at GitHub is at its end"; return 0; }
    [ "$i" -gt 0 ] || gh run cancel "$id" -R "$R" >/dev/null
    sleep "$POLL"
  done
  die "the build of $1 at GitHub does not stop: gh run cancel $id -R $R"
}
cmd_take_files() {
  local v tag dir end name word what open bad files
  case "${1:-}" in client|full) ;; *) die "say client or full: a server release needs no file that only GitHub makes" ;; esac
  v=$(scripts/lib/version.sh client); tag="client-v$v"; dir="$RELEASE_CACHE/client-$v-github"
  [ ! -e "$dir" ] || die "$dir exists already"
  tag_is_pushed "$tag" || die "the tag $tag at GitHub is on another commit than here"
  [ "$1" = client ] || stop_build "server-v$(scripts/lib/version.sh server)"
  end=$((SECONDS + 21600))
  while :; do
    [ "$SECONDS" -lt "$end" ] || die "GitHub did not make the files of $tag in 6 hours"
    RUN="" JOBS=""; build_state client "$v" 2>/dev/null || { sleep "$POLL"; continue; }
    open=0 bad=""
    for what in '^windows-setup .*x64\)$' '^windows-setup .*arm64\)$' '^android$'; do
      word=$(awk -F'\t' -v n="$what" '$1 ~ n { print $2 }' <<<"$JOBS"); name=$(awk -F'\t' -v n="$what" '$1 ~ n { print $1 }' <<<"$JOBS")
      case "$word" in ok) ;; ""|runs) open=1 ;; *) bad="$bad${bad:+, }$name" ;; esac
    done
    [ -z "$bad" ] || die "$tag, build $RUN: failed: $bad. Read the log (gh run view $RUN -R $R), then run the jobs again: gh run rerun $RUN -R $R --failed"
    [ "$open" = 1 ] || break
    sleep "$POLL"
  done
  echo "$(now) the files are ready in build $RUN"
  stop_build "$tag"
  files=(windows-setup-x64 windows-setup-arm64 android)
  for name in "${files[@]}"; do gh run download "$RUN" -R "$R" -n "$name" -D "$WORK/in/$name" || die "build $RUN has no files $name"; done
  mkdir "$WORK/files"
  cp "$WORK/in/windows-setup-x64/tapkvm-client-$v-windows-x64-setup.exe" "$WORK/in/windows-setup-arm64/tapkvm-client-$v-windows-arm64-setup.exe" "$WORK/in/android/tapkvm-android-$v.apk" "$WORK/files/" \
    || die "build $RUN does not have all files of $v"
  mkdir -p "$RELEASE_CACHE"; mv "$WORK/files" "$dir"
  echo "files of GitHub: $dir"
}
make_draft_here() { # server|client FOLDER [DISK-IMAGE]
  local p=$1 folder=${2:-} dmg=${3:-} v tag d files
  [ -d "$folder" ] || die "there is no release folder '$folder': scripts/release.sh build $p"
  need_key
  v=$(scripts/lib/version.sh "$p"); tag="$p-v$v"; files="$RELEASE_CACHE/client-$v-github"
  ! release_exists "$tag" >/dev/null || die "the release $tag is at GitHub already"
  tag_is_pushed "$tag" || die "the tag $tag at GitHub is on another commit than here"
  build_state "$p" "$v" || die "cannot read the build of $tag"
  [ "$STATE" != running ] || die "GitHub still builds $tag, and its last job makes a draft: scripts/release-github.sh take-files"
  # shellcheck source=scripts/rust-env.sh
  source scripts/rust-env.sh >/dev/null
  ensure_key
  cmd_verify "$folder"; manifest_is "$folder" "$p" "$v" "$tag"
  d="$WORK/out"; mkdir "$d"; cp "$folder"/* "$d/"
  if [ "$p" = client ]; then
    [ -f "$dmg" ] || die "there is no disk image '$dmg': scripts/release-macos.sh makes it"
    need_disk_image "$dmg" "$v" "$tag"
    [ -d "$files" ] || die "there is no $files: scripts/release-github.sh take-files client"
    cp "$dmg" "$files"/* "$d/"
    complete_client "$d" "$v" "$tag"
  fi
  new_draft "$p" "$v" "$d"
  echo "draft $tag made. Next: scripts/release-github.sh check-draft $p --built-here"
}

cmd_check_draft() {
  local kind=${1:-} v tag dir state
  case "$kind" in
    server|client) v=$(scripts/lib/version.sh "$kind"); tag="$kind-v$v" ;;
    joint) v=$(joint_version); tag="v$v" ;;
    *) die "say which draft: server, client or joint (see --help)" ;;
  esac
  shift; ACCEPT=0 BUILT_HERE=0
  while [ $# -gt 0 ]; do case "$1" in --accept-files) ACCEPT=1 ;; --built-here) BUILT_HERE=1 ;; *) die "unknown option $1 (see --help)" ;; esac; shift; done
  tag_commit "$tag" >/dev/null
  state=$(release_exists "$tag") || die "GitHub has no draft $tag. See scripts/release-github.sh wait"
  [ "$state" = true ] || die "$tag is public already, not a draft"
  dir="$RELEASE_CACHE/$kind-$v-draft"
  [ ! -e "$dir" ] || die "$dir exists already: remove it to check the draft again"
  mkdir -p "$RELEASE_CACHE"
  say "$tag: download"
  gh release download "$tag" -R "$R" -D "$dir" || die "cannot download $tag"
  say "$tag: checks"
  cmd_verify "$dir"
  if [ "$kind" = joint ]; then
    [ "$(jq -r '[.part, .version, .tag, .snapshot] | join(" ")' "$dir/RELEASE.json")" = "joint $v $tag false" ] || die "$tag: RELEASE.json is of another release"
    (joint_is_current "$v" "$R")   # in a subshell, because it has an EXIT trap of its own
  else
    tag_is_pushed "$tag" || die "the tag $tag at GitHub is on another commit than here"
    manifest_is "$dir" "$kind" "$v" "$tag"
  fi
  check_files "$dir" "$kind" "$v"
  check_notes "$dir" "$kind" "$v" "$tag"
  if [ "$BUILT_HERE" = 1 ]; then echo "provenance: none, because this PC and a Mac built the files. The signed lists give the proof"
  else check_provenance "$dir" "$kind" "$v"; fi
  echo "the draft $tag ($v) is good. Its files: $dir"
  if [ "$kind" = joint ]; then echo "Next: scripts/release.sh publish server, client (if they are drafts), then joint"
  else echo "Next: install these files on the devices, then scripts/release.sh publish $kind (a full release: the joint draft first)"; fi
}

# The client release from the files of the build at GitHub and the disk image of a Mac. The same
# work as the job "release-client" of ci.yml.
cmd_make_draft() {
  local v tag dmg f name d apk
  case "${1:-}/${2:-}" in server/--here|client/--here) make_draft_here "$1" "${@:3}"; return ;; esac
  case "${1:-}" in
    client) ;;
    server) die "a server release has no macOS file: GitHub makes its draft from the tag" ;;
    joint) die "the joint draft is made from the two releases: scripts/release.sh joint" ;;
    *) die "only the client release can need this: make-draft client DISK-IMAGE (see --help)" ;;
  esac
  dmg=${2:-}; [ -f "$dmg" ] || die "there is no disk image '$dmg': scripts/release-macos.sh makes it"
  need_key
  v=$(scripts/lib/version.sh client); tag="client-v$v"; apk="tapkvm-android-$v.apk"
  if release_exists "$tag" >/dev/null; then
    build_state client "$v" || die "cannot read the build of $tag"
    [ "$STATE" != passed ] || die "GitHub made the disk image of $tag and a draft with it"
    die "the release $tag is at GitHub already"
  fi
  need_no_macos_from_github "$v"
  tag_is_pushed "$tag" || die "the tag $tag at GitHub is on another commit than here"
  need_disk_image "$dmg" "$v" "$tag"
  # shellcheck source=scripts/rust-env.sh
  source scripts/rust-env.sh >/dev/null
  ensure_key
  d="$WORK/out"; mkdir "$d"
  for name in linux-and-pi android windows-x64 windows-arm64 windows-setup-x64 windows-setup-arm64; do
    say "$name: download from build $RUN"
    gh run download "$RUN" -R "$R" -n "$name" -D "$WORK/in/$name" || die "build $RUN has no files $name any more"
  done
  cp "$WORK/in/linux-and-pi/release/client-$v"/* "$d/" || die "build $RUN has no signed folder client-$v"
  [ -f "$WORK/in/android/$apk" ] || die "build $RUN has no $apk"
  cp "$WORK/in/android/$apk" "$dmg" "$d/"
  # The zips of the signed folder win over those of the same name that Windows built.
  while IFS= read -r f; do [ -e "$d/${f##*/}" ] || cp "$f" "$d/"; done < <(find "$WORK/in/windows-x64" "$WORK/in/windows-arm64" -type f -name '*.zip')
  for f in x64 arm64; do
    cp "$WORK/in/windows-setup-$f/tapkvm-client-$v-windows-$f-setup.exe" "$d/" || die "build $RUN has no setup program for Windows ($f)"
  done
  complete_client "$d" "$v" "$tag"
  new_draft client "$v" "$d"
  echo "draft $tag made. Next: scripts/release-github.sh check-draft client"
}

# --- secrets ---------------------------------------------------------------------------------
cmd_secrets() {
  local kind=${1:-} mac="" bad=0 have x p key
  case "$kind" in server|client|full|joint) shift ;; *) die "say which release: server, client, full or joint (see --help)" ;; esac
  while [ $# -gt 0 ]; do case "$1" in --mac) need_host "${2:-}"; mac=$2; shift ;; *) die "unknown option $1 (see --help)" ;; esac; shift; done
  there() { printf 'ok       %s\n' "$*"; }
  gone() { printf 'MISSING  %s\n' "$*"; bad=1; }
  if [ "$(gh api "repos/$R" --jq .permissions.push 2>/dev/null)" = true ]; then there "the login of gh, with the right to write to $R"; else gone "the right to write to $R, for the login of gh"; fi
  key=$(release_key)
  # Subshells: these functions end the script on a fault.
  if [ ! -f "$key" ]; then gone "release signing key ($key)"
  elif ! (need_key); then gone "release signing key: its file mode is wrong"
  elif (source scripts/rust-env.sh >/dev/null; ensure_key) >/dev/null 2>&1; then there "release signing key, and it matches a public key in deploy/update-keys/"
  else gone "release signing key: it matches no public key in deploy/update-keys/"; fi
  if [ "$(git config --type=bool tag.gpgSign || true)" != true ]; then echo "note     Git signs no tags here (tag.gpgSign is off)"
  elif [ "$(git config gpg.format || true)" = ssh ]; then there "Git signs tags with an SSH key"
  elif gpg --list-secret-keys "$(git config user.signingKey || git config user.email)" >/dev/null 2>&1; then there "Git signing key"
  else gone "Git signing key"; fi
  if [ "$kind" != joint ]; then
    have=$(names_at_github secrets)
    for x in $(for p in $(parts_of "$kind"); do ci_secrets_of "$p"; done | sort -u); do
      if grep -qxF "$x" <<<"$have"; then there "$x, a repository secret"; else gone "$x, a repository secret"; fi
    done
  fi
  if [ -n "$mac" ]; then if on_mac "$mac" true 2>/dev/null; then there "the Mac $mac, with an SSH key"; else gone "the Mac $mac: SSH does not connect without a password"; fi
  elif [ "$kind" = client ] || [ "$kind" = full ]; then echo "note     no Mac was checked (--mac <user>@<host>). Only a build without a macOS runner needs one"; fi
  [ "$bad" = 0 ] || die "something is missing. See $SECRETS_DOC"
}

cmd=${1:-}; [ $# -eq 0 ] || shift
case "$cmd" in ""|-h|--help) sed -n '2,/^set -euo/p' "$ROOT/scripts/release-github.sh" | sed '$d'; exit 0 ;; esac
WORK=$(mktemp -d); trap 'rm -rf "${WORK:?}"' EXIT
R=$(repo)
case "$cmd" in
  alerts) need_gh; cmd_alerts ;;
  push-main) need_gh; cmd_push_main ;;
  push-tag) need_gh; cmd_push_tag "$@" ;;
  wait) need_gh; cmd_wait "$@" ;;
  stop-build) need_gh; case "${1:-}" in server|client) stop_build "$1-v$(scripts/lib/version.sh "$1")" ;; *) die "say server or client" ;; esac ;;
  take-files) need_gh; cmd_take_files "$@" ;;
  check-draft) need_gh; cmd_check_draft "$@" ;;
  make-draft) need_gh; cmd_make_draft "$@" ;;
  secrets) need_gh; cmd_secrets "$@" ;;
  *) die "unknown command $cmd (see --help)" ;;
esac
