# shellcheck shell=bash
# shellcheck disable=SC2034  # the scripts that source this file use its variables
# What scripts/release-check.sh, release-github.sh, release-macos.sh, release-here.sh and
# update-device.sh share, on top of the functions of scripts/release.sh. Sourced only. It reads GitHub and changes nothing there.
#
# No secret goes to the output, to a log file or to the arguments of a program: gh keeps its own
# login, `cargo xtask` reads the key from its file, and these scripts ask for names only.
# shellcheck source=scripts/release.sh
source "$(dirname "${BASH_SOURCE[0]}")/../release.sh"
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
# Downloads and disk images of releases. `scripts/clean-stale.sh --after-release` removes it.
RELEASE_CACHE="$TAPKVM_CACHE/release"
# Seconds between two questions to GitHub or to the Mac (the tests set it).
POLL="${TAPKVM_RELEASE_POLL:-30}"
now() { date +%H:%M; }

need_command() { local c; for c in "$@"; do command -v "$c" >/dev/null || die "$c is not installed. See scripts/doctor.sh and docs/RELEASING.md"; done; }
# The output of `gh auth status` has a part of the token, so it is never shown.
need_gh() {
  need_command gh jq
  gh auth status >/dev/null 2>&1 || die "gh is not signed in to GitHub. See $SECRETS_DOC"
}
need_clean_tree() { [ -z "$(git status --porcelain)" ] || die "there are changes without a commit: commit or stash them first"; }

# A Mac for the disk image, or a device: an SSH name or <user>@<host>, never an option of ssh.
SSH_OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=15)
need_host() { [[ "${1:-}" =~ ^[A-Za-z0-9_][A-Za-z0-9._-]*(@[A-Za-z0-9][A-Za-z0-9._-]*)?$ ]] || die "name the computer: <user>@<host>"; }
# shellcheck disable=SC2029  # the values are for the command line of the Mac
on_mac() { local h=$1; shift; ssh "${SSH_OPTS[@]}" "$h" "$@"; }

# The parts of a kind of release, one for each word.
parts_of() {
  case "${1:-}" in
    server|client) echo "$1" ;;
    full) echo "server client" ;;
    joint) die "${2:-a joint release is made from two releases that exist}" ;;
    *) die "say which release: server, client or full (see --help)" ;;
  esac
}
tag_commit() { git rev-parse -q --verify "refs/tags/$1^{commit}" || die "there is no tag $1 here: scripts/release.sh tag"; }
release_exists() { gh release view "$1" -R "$R" --json isDraft --jq .isDraft 2>/dev/null; }
# The names of the public releases at GitHub.
public_releases() { gh release list -R "$R" --exclude-drafts --limit 100 --json tagName --jq '.[].tagName' || die "cannot read the releases of $R"; }

# The newest build of tag $1 on its commit: "<run> <status> <conclusion>", or nothing.
run_of() {
  local c; c=$(tag_commit "$1")
  gh run list -R "$R" --workflow ci.yml --branch "$1" -L 20 --json databaseId,headSha,status,conclusion \
    --jq "[.[] | select(.headSha == \"$c\")][0] // empty | \"\\(.databaseId) \\(.status) \\(if .conclusion == \"\" then \"-\" else .conclusion end)\""
}
# The jobs of run $1, a line for each: name, what became of it, job number (tab between them).
#   ok, skipped, runs, or FAIL. "no-runner": GitHub never gave it a computer, so no step ran
#   (D151; GitHub shows such a job as cancelled).
jobs_of() {
  gh api "repos/$R/actions/runs/$1/jobs?per_page=100" --paginate --jq '.jobs[] | [.name,
    (if .status != "completed" then "runs" elif .conclusion == "success" then "ok" elif .conclusion == "skipped" then "skipped"
     elif (.runner_id // 0) == 0 and (.steps | length) == 0 then "no-runner" else "FAIL" end), .id] | @tsv'
}
job_is() { awk -F'\t' -v n="$1" '$1 == n { print $2; f = 1 } END { if (!f) print "none" }' <<<"$JOBS"; }

# build_state PART VERSION sets STATE, RUN and JOBS (the lines of jobs_of):
#   none          GitHub has no build of the tag on this commit
#   running       it is not complete
#   passed        all is good, and GitHub made the draft
#   no-runner     only the macOS build is missing: GitHub gave it no runner
#   macos-failed  only the macOS build is missing: it ran and failed
#   failed        another job failed (FAILED names the jobs)
# It returns 1 if GitHub gives no answer.
build_state() {
  local line status mac fallback; RUN="" JOBS="" FAILED=""
  STATE=none; line=$(run_of "$1-v$2") || return 1; [ -n "$line" ] || return 0
  read -r RUN status _ <<<"$line"
  JOBS=$(jobs_of "$RUN") || return 1
  mac=$(job_is macos-arm64); fallback=$(job_is macos-arm64-fallback)
  # A job that waits for another one is "skipped" when that one fails. For a client, no other
  # job than these can be skipped.
  FAILED=$(awk -F'\t' -v p="$1" '$1 ~ /^(macos|macos-arm64|macos-arm64-fallback|release-server|release-client)$/ { next }
    $2 == "FAIL" || $2 == "no-runner" || (p == "client" && $2 == "skipped") { printf "%s%s", s, $1; s = ", " }' <<<"$JOBS")
  if [ -n "$FAILED" ]; then STATE=failed
  elif [ "$status" != completed ]; then STATE=running
  elif [ "$(job_is "release-$1")" = ok ]; then STATE=passed
  elif [ "$1" = client ] && [ "$mac" != ok ] && [ "$fallback" != ok ]; then
    if [ "$mac" = FAIL ] || [ "$fallback" = FAIL ]; then STATE=macos-failed
    elif [ "$mac" = no-runner ] || [ "$fallback" = no-runner ]; then STATE=no-runner
    else STATE=failed FAILED="macos ($mac)"; fi
  else STATE=failed FAILED="release-$1"; fi
}
# The disk image comes from a Mac only when the build of GitHub ended without one.
need_no_macos_from_github() { # VERSION
  build_state client "$1" || die "cannot read the build of client-v$1 at $R"
  case "$STATE" in
    no-runner|macos-failed) return 0 ;;
    passed) die "GitHub made the disk image of client-v$1: use its draft (scripts/release-github.sh check-draft client)" ;;
    running) die "GitHub still builds client-v$1: scripts/release-github.sh wait client. A Mac makes the disk image only when that build has none" ;;
    none) die "GitHub has no build of client-v$1: scripts/release-github.sh push-tag client" ;;
    *) die "client-v$1: more than the macOS build is missing ($FAILED). Correct this first" ;;
  esac
}
