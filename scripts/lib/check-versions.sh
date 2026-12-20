#!/usr/bin/env bash
# One version everywhere (D142).
#   scripts/lib/check-versions.sh                 # sources: Cargo.toml files, templates, /api/info
#   scripts/lib/check-versions.sh --release DIR   # also a built release folder: binaries'
#                                                 # --version, .deb/.rpm metadata, update packages,
#                                                 # and LICENSE + THIRD_PARTY_NOTICES in every package
# The version is the workspace's (Cargo.toml [workspace.package] version).
set -euo pipefail
case "${1:-}" in
  -h|--help) sed -n '2,6p' "$0"; exit 0 ;;
  ""|--release) ;;
  *) echo "unknown option $1 (see --help)" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/../.."
fail=0; n=0
bad() { echo "release check failed: $*" >&2; fail=1; }
ok() { n=$((n + 1)); }
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ -n "$V" ] || { echo "no workspace version in Cargo.toml" >&2; exit 1; }

# Crates: their own version comes from the workspace; internal dependencies name it.
for f in crates/*/Cargo.toml xtask/Cargo.toml android/Cargo.toml; do
  if grep -qE '^version = "' "$f"; then bad "$f sets its own version (use version.workspace = true)"; else ok; fi
  while IFS= read -r line; do
    dv=$(sed -n 's/.*version = "\([^"]*\)".*path = .*/\1/p' <<<"$line")
    if [ -n "$dv" ] && [ "$dv" != "$V" ]; then bad "$f: $line"; else ok; fi
  done < <(grep -E '^tapkvm-[a-z-]+ = \{.*path = ' "$f" || true)
done
# The firmware is outside the workspace but released with it.
fw=$(sed -n 's/^version = "\(.*\)"/\1/p' firmware/tapkvm-hid-bridge/Cargo.toml | head -1)
if [ "$fw" = "$V" ]; then ok; else bad "firmware/tapkvm-hid-bridge/Cargo.toml is $fw"; fi
# Templates take the version at build time, never a literal one.
for f in packaging/macos/Info.plist.in packaging/rpm/*.spec.in; do
  if grep -q '@VERSION@' "$f" && ! grep -qE '<string>[0-9]+\.[0-9]+\.[0-9]+</string>|^Version: +[0-9]' "$f"; then ok; else bad "$f: not templated with @VERSION@"; fi
done
# /api/info reports the binary's own version.
if grep -q '"version": env!("CARGO_PKG_VERSION")' crates/tapkvm-server/src/api/status.rs; then ok; else bad "/api/info does not report CARGO_PKG_VERSION"; fi
# The changelog has the section for a released version.
if git describe --exact-match --tags HEAD 2>/dev/null | grep -qx "v$V"; then
  if grep -q "^## \[$V\]" CHANGELOG.md; then ok; else bad "CHANGELOG.md has no [$V] section"; fi
fi

if [ "${1:-}" = "--release" ]; then
  D="${2:?usage: --release DIR}"
  [ -d "$D" ] || { echo "$D: no such folder" >&2; exit 1; }
  # The release's own programs this machine can run (D160: GitHub builds the
  # release, so this PC's dist/prod builds are not what ships): both Linux
  # clients (D153) from their tarballs, the server from its .deb.
  H=$(uname -m); case "$H" in x86_64) DA=amd64 ;; aarch64) DA=arm64 ;; *) DA=$H ;; esac
  W=$(mktemp -d); trap 'rm -rf "$W"' EXIT
  runs() {   # runs ARCHIVE PROGRAM
    local got; got=$("$2" --version 2>/dev/null | awk '{print $NF}')
    if [ "$got" = "$V" ]; then ok; else bad "$(basename "$1"): ${2##*/} --version says ${got:-nothing}"; fi
  }
  for t in "$D/tapkvm-client-$V-linux-$H.tar.gz" "$D/tapkvm-client-$V-linux-$H-compat.tar.gz"; do
    [ -e "$t" ] || continue
    rm -rf "$W/x"; mkdir -p "$W/x"; tar -xzf "$t" -C "$W/x"
    f=$(find "$W/x" -type f -name 'tapkvm-client*' -perm -u+x | head -1)
    if [ -n "$f" ]; then runs "$t" "$f"; else bad "$(basename "$t"): no tapkvm-client in it"; fi
  done
  t="$D/tapkvm-server_${V}_$DA.deb"
  if [ -e "$t" ] && command -v dpkg-deb >/dev/null; then
    rm -rf "$W/x"; dpkg-deb -x "$t" "$W/x"
    if [ -x "$W/x/usr/bin/tapkvm-server" ]; then runs "$t" "$W/x/usr/bin/tapkvm-server"; else bad "$(basename "$t"): no usr/bin/tapkvm-server"; fi
  fi
  for f in "$D"/*.deb; do
    [ -e "$f" ] || continue
    if command -v dpkg-deb >/dev/null; then
      got=$(dpkg-deb -f "$f" Version)
      # Debian versions may carry a revision ("-1").
      if [ "${got%-*}" = "$V" ] || [ "$got" = "$V" ]; then ok; else bad "$f: Version $got"; fi
    fi
  done
  for f in "$D"/*.rpm; do
    [ -e "$f" ] || continue
    if command -v rpm >/dev/null; then
      got=$(rpm -qp --qf '%{VERSION}' "$f" 2>/dev/null)
      if [ "$got" = "$V" ]; then ok; else bad "$f: Version $got"; fi
    else
      case "$(basename "$f")" in *-"$V"-[0-9]*.rpm) ok ;; *) bad "$f: file name has no $V" ;; esac
    fi
  done
  # shellcheck source=scripts/rust-env.sh
  [ -n "${CARGO_HOME:-}" ] || source scripts/rust-env.sh >/dev/null
  for f in "$D"/*.tapkvmpkg; do
    [ -e "$f" ] || continue
    got=$(cargo xtask pkg-info "$f" | sed -n 's/^version=//p')
    if [ "$got" = "$V" ]; then ok; else bad "$f: signed manifest says $got"; fi
  done
  for f in "$D"/*; do
    case "$(basename "$f")" in
      *.sig|SHA256SUMS*|RELEASE*|PLATFORMS.md) ;;
      *"$V"*) ok ;;
      *) bad "$f: file name has no $V" ;;
    esac
  done
  if jq -e --arg v "$V" '.version == $v' "$D/RELEASE.json" >/dev/null; then ok; else bad "$D/RELEASE.json version"; fi
  # Every package carries the licence and the third-party notices.
  for f in "$D"/*; do
    case "$f" in
      *.deb) list=$(dpkg-deb -c "$f" 2>/dev/null) ;;
      *.tar.gz) list=$(tar -tzf "$f") ;;
      *.zip) list=$(python3 -c 'import sys,zipfile; print("\n".join(zipfile.ZipFile(sys.argv[1]).namelist()))' "$f") ;;
      *.tapkvmpkg) list=$(cargo xtask pkg-info "$f" | sed -n 's/^file=//p') ;;
      *.rpm) if command -v rpm >/dev/null; then list=$(rpm -qpl "$f" 2>/dev/null); else continue; fi ;;
      *) continue ;;
    esac
    if grep -qE '(^|/)LICENSE(\.txt)?$' <<<"$list" && grep -qE '(^|/)THIRD_PARTY_NOTICES\.(md|txt)$' <<<"$list"; then
      ok
    else
      bad "$(basename "$f") lacks LICENSE or THIRD_PARTY_NOTICES"
    fi
  done
fi
[ "$fail" = 0 ] || exit 1
echo "versions: $V in all $n places checked"
