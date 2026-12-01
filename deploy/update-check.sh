#!/bin/sh
# Post-update health check with automatic rollback (DECISIONS.md D22).
# Scheduled by tapkvm-netd with `systemd-run --on-active=90` after a server
# update is installed from the web GUI. Installed to /usr/local/lib/tapkvm/.
# $1 = the binary that was replaced (/usr/local/bin/tapkvm-server for setup-pi.sh
# installs, /usr/bin/tapkvm-server for the .deb).
BIN=${1:-/usr/local/bin/tapkvm-server}
PORT=$(sed -n 's/^https_port *= *\([0-9]*\).*/\1/p' /etc/tapkvm/config.toml 2>/dev/null | head -1)
PORT=${PORT:-443}
if systemctl is-active --quiet tapkvm-server && curl -skf --max-time 5 "https://127.0.0.1:$PORT/api/info" >/dev/null; then
  logger -t tapkvm-update "new tapkvm-server is healthy ($("$BIN" --version))"
  exit 0
fi
if [ -x "$BIN.prev" ]; then
  cp "$BIN.prev" "$BIN"
  systemctl restart tapkvm-netd tapkvm-server
  logger -t tapkvm-update "new tapkvm-server was unhealthy: ROLLED BACK to $("$BIN" --version)"
else
  logger -t tapkvm-update "new tapkvm-server is unhealthy and no previous binary exists"
fi
