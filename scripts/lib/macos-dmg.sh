# shellcheck shell=bash
# The macOS disk image (.dmg), made with diskutil's image commands (hdiutil
# create is deprecated). Sourced by scripts/build-macos.sh (dmg_check, before
# the build) and scripts/package.sh (dmg_make). D152: the volume is named with
# --volumeName, which 'diskutil image create from' takes on the Mac that made
# 1.0.17's image but not on macOS 15 (CI's macos-15-arm64 runner stopped with
# "Unknown option '--volumeName'", exit 64, after the whole build), so the
# check tries it on a small folder instead of reading the help text.

# dmg_check: this Mac can make the disk image; else says why and returns 1.
dmg_check() {
  local d rc=0 out
  d=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-dmg-check.XXXXXX") || return 1
  mkdir "$d/src" && echo "TapKVM" > "$d/src/check"
  out=$(diskutil image create from --format UDZO --volumeName "TapKVM check" "$d/src" "$d/check.dmg" 2>&1) || rc=$?
  rm -rf "$d"
  [ "$rc" = 0 ] && return 0
  echo "this macOS ($(sw_vers -productVersion 2>/dev/null || echo unknown)) cannot make the disk image: 'diskutil image create from --volumeName' failed (exit $rc): $(printf '%s' "$out" | sed -n 1p)" >&2
  echo "  update macOS (macOS 15 lacks --volumeName there; CI builds on macos-26)" >&2
  return 1
}

# dmg_make SOURCE_FOLDER IMAGE VOLUME_NAME: a compressed (UDZO) disk image of the folder.
dmg_make() {
  rm -f "$2"
  diskutil image create from --format UDZO --volumeName "$3" "$1" "$2"
}
