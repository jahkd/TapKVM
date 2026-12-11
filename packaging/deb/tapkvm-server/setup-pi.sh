#!/usr/bin/env bash
# /usr/share/tapkvm/setup-pi.sh — installed by the tapkvm-server .deb (packaging/).
# Runs the regular installer (scripts/setup-pi.sh, shipped next to
# this file with the deploy/ files it needs) against the packaged binary.
#   sudo /usr/share/tapkvm/setup-pi.sh [--yes] [--skip-packages] [--pi5-port cam0] …
# All options are passed through; see --help.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
case " $* " in *" -h "*|*" --help "*) exec "$HERE/scripts/setup-pi.sh" --help ;; esac
"$HERE/scripts/setup-pi.sh" --binary /usr/bin/tapkvm-server "$@"
# setup-pi.sh also copies the binary to /usr/local/bin. Point that at the
# packaged binary so `tapkvm-server` on PATH, the units and apt upgrades all use
# the same file. A signed update (D89) installs its own binary here, which
# replaces this link with a file: from then on the services run the updated
# copy and `apt upgrade` has no effect until this script runs again (putting
# the packaged binary back). Use one update channel per device.
if [ -f /usr/local/bin/tapkvm-server ] && ! [ -L /usr/local/bin/tapkvm-server ]; then
  ln -sf /usr/bin/tapkvm-server /usr/local/bin/tapkvm-server
  echo "    /usr/local/bin/tapkvm-server -> /usr/bin/tapkvm-server (packaged binary)"
fi
