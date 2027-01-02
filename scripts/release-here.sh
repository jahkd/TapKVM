#!/usr/bin/env bash
# A release that this PC and a Mac build (docs/RELEASING.md, D276). GitHub makes only the setup
# programs for Windows and the signed Android app. Before this, close the changelogs and make the
# release commits: scripts/release.sh bump … --no-tag.
#
#   scripts/release-here.sh server|client|full [--mac <user>@<host>] [--prev FOLDER]
#                           [--accept-files] [--publish] [--device <user>@<host>]…
#     --mac          the Mac for the tests and the disk image. A server release needs none
#     --prev         a folder with the packages of the previous release, for release-check.sh
#     --accept-files files that are new or missing in the drafts are correct in this release
#     --publish      make the drafts public. Without it, the script stops at the good drafts
#     --device       then install the public server on this device (scripts/update-device.sh)
#
# The steps, in this order:
#   mac-tests     the tests of the clients on the Mac, before something goes to GitHub
#   push-main     push main, wait for code scanning, look at the alerts
#   push-tags     make the tags and push them
#   check, disk-image, github-files   at the same time: the complete release check, the disk
#                 image, and the files of GitHub. Then the builds of GitHub stop
#   folders       the signed release folders. The part whose tag is on an older commit gets a
#                 checkout of its own
#   drafts        make the drafts of the parts, then download and check them
#   joint         full only: the joint tag and its draft
#   publish, device
#
# A step that fails names its log. Start the same command again: the steps that ended well do not
# run again. It deletes nothing at GitHub.
set -euo pipefail
# shellcheck source=scripts/lib/release-lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/release-lib.sh"
# shellcheck source=scripts/paths.sh
source scripts/paths.sh

KIND=${1:-}
case "$KIND" in
  ""|-h|--help) sed -n '2,/^set -euo/p' "$ROOT/scripts/release-here.sh" | sed '$d'; exit 0 ;;
  server|client|full) shift ;;
  *) die "say which release: server, client or full (see --help)" ;;
esac
MAC_HOST="" PUBLISH=0 DEVICES=() CHECK_ARGS=() ACCEPT=()
while [ $# -gt 0 ]; do
  case "$1" in
    --mac) need_host "${2:-}"; MAC_HOST=$2; shift ;;
    --device) need_host "${2:-}"; DEVICES+=("$2"); shift ;;
    --prev) [ -d "${2:-}" ] || die "--prev needs a folder"; CHECK_ARGS=(--prev "$2"); shift ;;
    --accept-files) ACCEPT=(--accept-files) ;;
    --publish) PUBLISH=1 ;;
    *) die "unknown option $1 (see --help)" ;;
  esac
  shift
done
[ "$KIND" = server ] || [ -n "$MAC_HOST" ] || die "the clients need a Mac: --mac <user>@<host>"
[ "$KIND" != client ] || [ ${#DEVICES[@]} -eq 0 ] || die "--device installs the server, and a client release has none"
need_gh; need_command git ssh scp; need_clean_tree
[ "$KIND" != full ] || joint_version >/dev/null
read -ra PARTS <<<"$(parts_of "$KIND")"
LAST=${PARTS[${#PARTS[@]}-1]}; V=$(scripts/lib/version.sh "$LAST")
[ "$(git log -1 --format=%s)" = "Release $LAST $V" ] || die "the last commit must be \"Release $LAST $V\": scripts/release.sh bump $LAST … --no-tag"

COMMIT=$(git rev-parse HEAD); STATE_DIR="$RELEASE_CACHE/here-$KIND-$V"; DONE="$STATE_DIR/done"; LOGS="$TAPKVM_LOGS/release-here-$KIND-$V"
mkdir -p "$STATE_DIR" "$LOGS"; touch "$DONE"
[ ! -s "$STATE_DIR/commit" ] || [ "$(cat "$STATE_DIR/commit")" = "$COMMIT" ] || die "$STATE_DIR is of commit $(cut -c1-12 "$STATE_DIR/commit"), and HEAD is ${COMMIT:0:12}. For a new start, remove that folder"
echo "$COMMIT" > "$STATE_DIR/commit"
echo "$KIND $V (${COMMIT:0:12}). Logs: $LOGS"
[ ! -s "$DONE" ] || echo "done before: $(paste -sd' ' "$DONE")"

is_done() { grep -qxF "$1" "$DONE"; }
# run_step NAME COMMAND…: into its log. The result is in RC. Never write "run_step … ||": Bash then
# ignores "set -e" in the whole step, and a fault in the middle of a function does not stop it.
run_step() {
  local name=$1; shift; RC=0
  ! is_done "$name" || return 0
  set +e; ( set -euo pipefail; "$@" ) > "$LOGS/$name.log" 2>&1; RC=$?; set -e
  if [ "$RC" = 0 ]; then echo "$name" >> "$DONE"; echo "$(now) ok    $name"; return 0; fi
  echo "$(now) FAIL  $name ($LOGS/$name.log)"; grep -v '^$' "$LOGS/$name.log" | tail -n 12 | cut -c1-220
}
step() { run_step "$@"; [ "$RC" = 0 ] || die "stopped at $1. Correct the cause, then start the same command again"; }

push_tags() {
  local p
  for p in "${PARTS[@]}"; do git rev-parse -q --verify "refs/tags/$p-v$(scripts/lib/version.sh "$p")" >/dev/null || scripts/release.sh tag "$p"; done
  scripts/release-github.sh push-tag "$KIND"
}
stop_server_build() { scripts/release-github.sh stop-build server; }
# The signed folder of part $1, in $STATE_DIR.
folder() {
  local p=$1 v tag from=$ROOT; v=$(scripts/lib/version.sh "$p"); tag="$p-v$v"
  [ ! -e "$STATE_DIR/$p-$v" ] || rm -rf "${STATE_DIR:?}/$p-$v"
  unset CARGO_TARGET_DIR
  if at_tag "$tag"; then
    # release-check.sh built dist/prod from this commit. An older try can have left its folder.
    rm -rf "dist/release/$p-$v"
    scripts/release.sh build "$p" --skip-build
  else
    from="$STATE_DIR/checkout-$p"
    [ ! -e "$from" ] || git worktree remove --force "$from"
    git worktree add -q --detach "$from" "$tag"
    if [ "$p" = server ]; then (cd "$from" && scripts/release.sh build server "${LINUX_TARGETS[@]}"); else (cd "$from" && scripts/release.sh build client); fi
  fi
  mv "$from/dist/release/$p-$v" "$STATE_DIR/$p-$v"
  [ "$from" = "$ROOT" ] || git worktree remove --force "$from"
}
make_draft() {
  local p=$1 v; v=$(scripts/lib/version.sh "$p")
  if [ "$p" = client ]; then scripts/release-github.sh make-draft client --here "$STATE_DIR/client-$v" "$RELEASE_CACHE/client-$v-macos/TapKVM-$v-macos-apple-silicon.dmg"
  else scripts/release-github.sh make-draft server --here "$STATE_DIR/server-$v"; fi
}
check_draft() {
  local v; if [ "$1" = joint ]; then v=$V; else v=$(scripts/lib/version.sh "$1"); fi
  # The download of a check that stopped.
  rm -rf "${RELEASE_CACHE:?}/$1-$v-draft"
  scripts/release-github.sh check-draft "$1" --built-here ${ACCEPT[@]+"${ACCEPT[@]}"}
}
joint_tag() {
  git rev-parse -q --verify "refs/tags/v$V" >/dev/null || scripts/release.sh tag joint
  scripts/release-github.sh push-tag joint
}

[ "$KIND" = server ] || step mac-tests scripts/release-macos.sh test "$MAC_HOST"
step push-main scripts/release-github.sh push-main
step push-tags push_tags
# At the same time. If one fails, the others end, and their work stays.
bad=0 jobs=()
beside() { { run_step "$@"; exit "$RC"; } & }
beside check scripts/release-check.sh "$KIND" ${CHECK_ARGS[@]+"${CHECK_ARGS[@]}"}; jobs+=($!)
if [ "$KIND" = server ]; then beside github-files stop_server_build; jobs+=($!)
else
  beside disk-image scripts/release-macos.sh client "$MAC_HOST" --now --skip-tests; jobs+=($!)
  beside github-files scripts/release-github.sh take-files "$KIND"; jobs+=($!)
fi
for j in "${jobs[@]}"; do wait "$j" || bad=1; done
[ "$bad" = 0 ] || die "stopped. Correct the cause, then start the same command again"
# The part of this commit first: it uses the files that the release check built.
for ((i = ${#PARTS[@]} - 1; i >= 0; i--)); do step "folder-${PARTS[i]}" folder "${PARTS[i]}"; done
for p in "${PARTS[@]}"; do step "draft-$p" make_draft "$p"; done
for p in "${PARTS[@]}"; do step "check-draft-$p" check_draft "$p"; done
if [ "$KIND" = full ]; then
  step joint-tag joint_tag
  step joint scripts/release.sh joint "$V"
  step check-draft-joint check_draft joint
  PARTS+=(joint)
fi
grep -hE '^ +(added|missing): ' "$LOGS"/check-draft-*.log | sort -u || true
if [ "$PUBLISH" = 0 ]; then echo "$(now) the drafts are good, and nothing is public. Next: the same command with --publish"; exit 0; fi
for p in "${PARTS[@]}"; do step "publish-$p" scripts/release.sh publish "$p"; tail -n 1 "$LOGS/publish-$p.log"; done
for d in ${DEVICES[@]+"${DEVICES[@]}"}; do step "device-$d" scripts/update-device.sh "$d"; done
echo "$(now) all steps are done. Next: \"After a release\" in docs/RELEASING.md"
