#!/bin/sh
# For the scripts of the server's .deb and .rpm at an upgrade (D224).
#   package-program.sh link        /usr/local/bin/tapkvm-server becomes a link to the program of
#                                  the package again. An update package made it a file, and then
#                                  an upgrade had no effect. A newer program there stays.
#   package-program.sh runs UNIT   true if UNIT runs exactly the program of the package: then
#                                  it needs no restart.
# TAPKVM_ROOT and TAPKVM_PROC: only for scripts/lib/test-package-program.sh.
set -eu
R=${TAPKVM_ROOT:-} PROC=${TAPKVM_PROC:-/proc}
NEW=$R/usr/bin/tapkvm-server
OLD=$R/usr/local/bin/tapkvm-server
# SemVer for `sort -V`: a pre-release is older than its release.
version() { "$1" --version 2>/dev/null | sed -n 's/^tapkvm-server //p' | sed 's/-/~/'; }
case "${1:-}" in
  link)
    [ -f "$OLD" ] && [ ! -L "$OLD" ] || exit 0
    new=$(version "$NEW"); old=$(version "$OLD")
    [ -n "$new" ] || exit 0
    if [ "$(printf '%s\n%s\n' "$old" "$new" | sort -V | tail -n 1)" != "$new" ]; then
      echo "tapkvm-server: TapKVM $old from an update package stays, because this package has $new"
      exit 0
    fi
    rm -f "$OLD.link"
    ln -s /usr/bin/tapkvm-server "$OLD.link"
    mv -fT "$OLD.link" "$OLD" ;;
  runs)
    pid=$(systemctl show --property MainPID --value "$2" 2>/dev/null) || exit 1
    case "$pid" in ""|0) exit 1 ;; esac
    a=$(sha256sum < "$PROC/$pid/exe") && b=$(sha256sum < "$NEW") && [ "$a" = "$b" ] ;;
  *) echo "usage: $0 link|runs UNIT" >&2; exit 2 ;;
esac
