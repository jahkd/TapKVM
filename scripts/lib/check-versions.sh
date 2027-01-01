#!/usr/bin/env bash
# One version everywhere in each part, the server and the clients (D142, D190).
#   scripts/lib/check-versions.sh                 # sources: Cargo.toml files, templates, /api/info
#   scripts/lib/check-versions.sh --release DIR   # also a built release folder: binaries'
#                                                 # --version, .deb/.rpm metadata, update packages,
#                                                 # LICENSE + THIRD_PARTY_NOTICES in every package,
#                                                 # the firmware files are good for their chips,
#                                                 # and no file of the other part (a joint
#                                                 # release has both parts, D199)
# The versions are those of scripts/lib/version.sh. The shared crates have the workspace's.
set -euo pipefail
case "${1:-}" in
  -h|--help) sed -n '2,10p' "$0"; exit 0 ;;
  ""|--release) ;;
  *) echo "unknown option $1 (see --help)" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/../.."
fail=0; n=0
bad() { echo "release check failed: $*" >&2; fail=1; }
ok() { n=$((n + 1)); }
SV=$(scripts/lib/version.sh server); CV=$(scripts/lib/version.sh client)
W=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ -n "$W" ] || { echo "no workspace version in Cargo.toml" >&2; exit 1; }

# The shared crates have the workspace's version, and the dependencies on them name it.
for f in crates/*/Cargo.toml xtask/Cargo.toml android/Cargo.toml ios/Cargo.toml; do
  case "$f" in
    crates/tapkvm-server/*|crates/tapkvm-client/*|android/*|ios/*) ;;   # their own (version.sh)
    *) if grep -qE '^version = "' "$f"; then bad "$f sets its own version (use version.workspace = true)"; else ok; fi ;;
  esac
  while IFS= read -r line; do
    dv=$(sed -n 's/.*version = "\([^"]*\)".*path = .*/\1/p' <<<"$line")
    if [ -n "$dv" ] && [ "$dv" != "$W" ]; then bad "$f: $line"; else ok; fi
  done < <(grep -E '^tapkvm-[a-z-]+ = \{.*path = ' "$f" || true)
done
# The firmware is outside the workspace but released with the server.
fw=$(sed -n 's/^version = "\(.*\)"/\1/p' firmware/tapkvm-hid-bridge/Cargo.toml | head -1)
if [ "$fw" = "$SV" ]; then ok; else bad "firmware/tapkvm-hid-bridge/Cargo.toml is $fw, the server is $SV"; fi
# Every lock file has the versions of the sources.
for l in "Cargo.lock tapkvm-server $SV" "Cargo.lock tapkvm-client $CV" "Cargo.lock tapkvm-android $CV" "Cargo.lock tapkvm-ios $CV" \
         "fuzz/Cargo.lock tapkvm-server $SV" "firmware/tapkvm-hid-bridge/Cargo.lock tapkvm-hid-bridge $SV"; do
  read -r f name want <<<"$l"
  got=$({ grep -A1 -x "name = \"$name\"" "$f" || true; } | sed -n 's/^version = "\(.*\)"/\1/p')
  if [ "$got" = "$want" ]; then ok; else bad "$f: $name is ${got:-missing}, not $want"; fi
done
# Templates take the version at build time, never a literal one.
for f in packaging/macos/Info.plist.in packaging/rpm/*.spec.in; do
  if grep -q '@VERSION@' "$f" && ! grep -qE '<string>[0-9]+\.[0-9]+\.[0-9]+</string>|^Version: +[0-9]' "$f"; then ok; else bad "$f: not templated with @VERSION@"; fi
done
# /api/info reports the binary's own version.
if grep -q '"version": env!("CARGO_PKG_VERSION")' crates/tapkvm-server/src/api/status.rs; then ok; else bad "/api/info does not report CARGO_PKG_VERSION"; fi
# The part's changelog has the section for a released version.
for p in "server $SV" "client $CV"; do
  read -r P V <<<"$p"
  if git tag --points-at HEAD 2>/dev/null | grep -qx "$P-v$V"; then
    if grep -q "^## \[$V\]" "CHANGELOG-$P.md"; then ok; else bad "CHANGELOG-$P.md has no [$V] section"; fi
  fi
done

if [ "${1:-}" = "--release" ]; then
  D="${2:?usage: --release DIR}"
  [ -d "$D" ] || { echo "$D: no such folder" >&2; exit 1; }
  P=$(jq -r '.part // empty' "$D/RELEASE.json")
  case "$P" in
    server) V=$SV ;;
    client) V=$CV ;;
    joint) V=$SV; if [ "$SV" = "$CV" ]; then ok; else bad "a joint release has one version: the server is $SV, the client $CV"; fi ;;
    *) echo "$D/RELEASE.json names no part: check a joint release (up to 1.3.0) with the scripts of its tag" >&2; exit 1 ;;
  esac
  # The forms of a pre-release in .deb and .rpm files, as scripts/package.sh writes them:
  # 1.4.0-rc.1 is 1.4.0~rc.1 and 1.4.0-0.rc.1.
  DV=${V/-/\~}; RV=${V%%-*}; RR=1
  case "$V" in *-*) RR=${V#*-}; RR="0.${RR//-/.}" ;; esac
  # Only the files of its part.
  for f in "$D"/*; do
    case "$P:$(basename "$f")" in
      server:tapkvm-client*|server:TapKVM-*|server:tapkvm-android*|server:*SHA256SUMS-desktop*|client:tapkvm-server*|client:tapkvm-hid-bridge*|client:*.tapkvmpkg)
        bad "$(basename "$f") is not a $P file" ;;
      *) ok ;;
    esac
  done
  if [ "$P" = joint ]; then
    for p in server client; do
      if [ -n "$(find "$D" -maxdepth 1 -name "tapkvm-${p}[_-]*" ! -name '*sbom*' -print -quit)" ]; then ok; else bad "the joint release has no $p file"; fi
    done
  fi
  # The release's own programs this machine can run (D160: GitHub builds the
  # release, so this PC's dist/prod builds are not what ships): both Linux
  # clients (D153) from their tarballs, the server from its .deb.
  H=$(uname -m); case "$H" in x86_64) DA=amd64 ;; aarch64) DA=arm64 ;; *) DA=$H ;; esac
  T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
  runs() {   # runs ARCHIVE PROGRAM
    local got; got=$("$2" --version 2>/dev/null | awk '{print $NF}')
    if [ "$got" = "$V" ]; then ok; else bad "$(basename "$1"): ${2##*/} --version says ${got:-nothing}"; fi
  }
  for t in "$D/tapkvm-client-$V-linux-$H.tar.gz" "$D/tapkvm-client-$V-linux-$H-compat.tar.gz"; do
    [ -e "$t" ] || continue
    rm -rf "$T/x"; mkdir -p "$T/x"; tar -xzf "$t" -C "$T/x"
    f=$(find "$T/x" -type f -name 'tapkvm-client*' -perm -u+x | head -1)
    if [ -n "$f" ]; then runs "$t" "$f"; else bad "$(basename "$t"): no tapkvm-client in it"; fi
  done
  t="$D/tapkvm-server_${V}_$DA.deb"
  if [ -e "$t" ] && command -v dpkg-deb >/dev/null; then
    rm -rf "$T/x"; dpkg-deb -x "$t" "$T/x"
    if [ -x "$T/x/usr/bin/tapkvm-server" ]; then runs "$t" "$T/x/usr/bin/tapkvm-server"; else bad "$(basename "$t"): no usr/bin/tapkvm-server"; fi
  fi
  for f in "$D"/*.deb; do
    [ -e "$f" ] || continue
    if command -v dpkg-deb >/dev/null; then
      got=$(dpkg-deb -f "$f" Version)
      # Debian versions may carry a revision ("-1").
      if [ "${got%-*}" = "$DV" ] || [ "$got" = "$DV" ]; then ok; else bad "$f: Version $got"; fi
      # The list of crates in the package names the version of the package.
      doc=$(dpkg-deb -c "$f" | sed -n 's,.* \(\./usr/share/doc/[^ ]*/sbom\.cdx\.json\)$,\1,p')
      if [ -n "$doc" ]; then
        got=$(dpkg-deb --fsys-tarfile "$f" | tar -xO "$doc" | jq -r .metadata.component.version)
        if [ "$got" = "$V" ]; then ok; else bad "$(basename "$f"): sbom.cdx.json says $got"; fi
      fi
    fi
  done
  for f in "$D"/*.rpm; do
    [ -e "$f" ] || continue
    if command -v rpm >/dev/null; then
      got=$(rpm -qp --qf '%{VERSION}-%{RELEASE}' "$f" 2>/dev/null) || got="not readable"
      # The release can end with the distribution (1.fc44).
      case "$got" in "$RV-$RR"|"$RV-$RR".*) ok ;; *) bad "$f: Version $got" ;; esac
    else
      case "$(basename "$f")" in *-"$RV-$RR".*) ok ;; *) bad "$f: file name has no $V" ;; esac
    fi
  done
  # shellcheck source=scripts/rust-env.sh
  [ -n "${CARGO_HOME:-}" ] || source scripts/rust-env.sh >/dev/null
  for f in "$D"/*.tapkvmpkg; do
    [ -e "$f" ] || continue
    got=$(cargo xtask pkg-info "$f" | sed -n 's/^version=//p')
    if [ "$got" = "$V" ]; then ok; else bad "$f: signed manifest says $got"; fi
  done
  # The keyboard-bridge firmware (D202): both files. Releases up to 1.4.0 can have none.
  first=$(printf '%s\n' "$V" 1.4.0 | sort -V | head -1)
  if [ -n "$(find "$D" -maxdepth 1 -name '*.uf2' -print -quit)" ] || { [ "$P" != client ] && [ "$first" = 1.4.0 ] && [ "$V" != 1.4.0 ]; }; then
    for b in pico pico2; do
      f="$D/tapkvm-hid-bridge-$V-$b.uf2"
      if [ ! -e "$f" ]; then bad "no tapkvm-hid-bridge-$V-$b.uf2"
      elif got=$(cargo xtask uf2 check "$f" 2>&1); then ok
      else bad "$(tail -1 <<<"$got")"; fi
    done
    # The sketch for Arduino boards is a file of its own from 1.8.0 on.
    if [ "$(printf '%s\n' "$V" 1.8.0 | sort -V | head -1)" = 1.8.0 ]; then
      f="$D/tapkvm-hid-bridge-$V-arduino.ino"
      if [ ! -e "$f" ]; then bad "no tapkvm-hid-bridge-$V-arduino.ino"
      elif head -1 "$f" | grep -qF "Version $V."; then ok
      else bad "$f does not say that it is version $V"; fi
    fi
    # The BSD parts of a UF2 file may be given to others only with their licence text.
    f="$D/tapkvm-hid-bridge-$V-licenses.txt"
    if [ ! -e "$f" ]; then bad "no tapkvm-hid-bridge-$V-licenses.txt"
    elif grep -q "Redistributions in binary form" "$f"; then ok
    else bad "$f does not have the licence texts of the firmware"; fi
  fi
  for f in "$D"/*; do
    case "$(basename "$f")" in
      *.sig|SHA256SUMS*|RELEASE*|PLATFORMS.md) ;;
      *"$V"*|*"$DV"*|*"$RV-$RR"*) ok ;;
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
echo "versions: server $SV and client $CV in all $n places checked"
