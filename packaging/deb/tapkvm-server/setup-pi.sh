#!/usr/bin/env bash
# /usr/share/tapkvm/setup-pi.sh — installed by the tapkvm-server .deb (packaging/).
# Runs the regular Raspberry Pi installer (scripts/setup-pi.sh, shipped next to
# this file with the deploy/ files it needs) against the packaged binary.
#   sudo /usr/share/tapkvm/setup-pi.sh [--yes] [--skip-apt] [--pi5-port cam0] …
# All options are passed through; see --help.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
case " $* " in *" -h "*|*" --help "*) exec "$HERE/scripts/setup-pi.sh" --help ;; esac
"$HERE/scripts/setup-pi.sh" --binary /usr/bin/tapkvm-server "$@"
# setup-pi.sh also copies the binary to /usr/local/bin. Point that at the
# packaged binary so `tapkvm-server` on PATH, the units and apt upgrades all use
# the same file. Web-GUI self-updates replace the binary that is running
# (resolved through this symlink to /usr/bin/tapkvm-server, netd_admin::bin_path);
# a later `apt upgrade` of the package overwrites such a manual update.
if [ -f /usr/local/bin/tapkvm-server ] && ! [ -L /usr/local/bin/tapkvm-server ]; then
  ln -sf /usr/bin/tapkvm-server /usr/local/bin/tapkvm-server
  echo "    /usr/local/bin/tapkvm-server -> /usr/bin/tapkvm-server (packaged binary)"
fi
