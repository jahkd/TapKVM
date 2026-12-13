#!/bin/sh
# Entrypoint of the tapkvm image (docs/DOCKER.md).
#   serve [args…]  init on first start (credentials -> /var/lib/tapkvm/admin-credentials.txt), then run the server
#   netd           run the root helper
#   anything else  exec it (e.g. `tapkvm-server admin status`, `bash`)
set -e
mkdir -p /run/tapkvm /run/tapkvm-server /run/sshd /var/lib/tapkvm
case "$1" in
  serve)
    if [ ! -f /var/lib/tapkvm/tapkvm.db ]; then
      # No hotspot password given: init makes a random one (D141).
      if [ -n "${TAPKVM_HOTSPOT_PASSWORD:-}" ]; then
        tapkvm-server init --credentials-file /var/lib/tapkvm/admin-credentials.txt --hotspot-password "$TAPKVM_HOTSPOT_PASSWORD"
      else
        tapkvm-server init --credentials-file /var/lib/tapkvm/admin-credentials.txt
      fi
    fi
    exec tapkvm-server "$@"
    ;;
  netd)
    # sshd host keys so `sshd -T` (effective SSH settings) works in the container.
    ssh-keygen -A >/dev/null 2>&1 || true
    exec tapkvm-server netd
    ;;
  *)
    exec "$@"
    ;;
esac
