#!/bin/sh
# Headless client in Docker (compose.client-cli.yml, docs/DOCKER.md).
# Env:
#   TAPKVM_SERVER       host:port of the server (required)
#   TAPKVM_USER / TAPKVM_PASSWORD   viewer account   — or —   TAPKVM_PAIR_CODE
#   TAPKVM_FINGERPRINT  expected certificate fingerprint (else trust on first use)
#   TAPKVM_MODE         record (default) | play-gst
#   TAPKVM_DURATION     seconds to record (record mode; default 30)
set -e
: "${TAPKVM_SERVER:?set TAPKVM_SERVER=host:port}"
export TAPKVM_CLIENT_CONFIG=/tmp/tapkvm-client.toml
TRUST="--trust"
[ -n "$TAPKVM_FINGERPRINT" ] && TRUST="--fingerprint $TAPKVM_FINGERPRINT"
if [ -n "$TAPKVM_PAIR_CODE" ]; then
  tapkvm-client add "$TAPKVM_SERVER" --pair "$TAPKVM_PAIR_CODE" $TRUST --device-name "${TAPKVM_DEVICE_NAME:-docker-client}"
else
  tapkvm-client add "$TAPKVM_SERVER" --user "$TAPKVM_USER" --password "$TAPKVM_PASSWORD" $TRUST --device-name "${TAPKVM_DEVICE_NAME:-docker-client}"
fi
case "${TAPKVM_MODE:-record}" in
  record)   exec tapkvm-client record --duration "${TAPKVM_DURATION:-30}" --summary-json ;;
  play-gst) exec tapkvm-client play --backend gst --video-sink fakesink --audio-sink fakesink ;;
  *) echo "unknown TAPKVM_MODE=$TAPKVM_MODE" >&2; exit 2 ;;
esac
