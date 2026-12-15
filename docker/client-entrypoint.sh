#!/bin/sh
# Stream clients in Docker for load tests (compose.client-cli.yml, docs/DOCKER.md):
# tapkvm-test-client, the tests' client (never released, D144).
# Env:
#   TAPKVM_SERVER       host:port of the server (required)
#   TAPKVM_USER / TAPKVM_PASSWORD   viewer account   — or —   TAPKVM_PAIR_CODE
#   TAPKVM_FINGERPRINT  expected certificate fingerprint (else trust on first use)
#   TAPKVM_DURATION     seconds to watch (default 30)
set -e
: "${TAPKVM_SERVER:?set TAPKVM_SERVER=host:port}"
export TAPKVM_CLIENT_CONFIG=/tmp/tapkvm-client.toml
TRUST="--trust"
[ -n "$TAPKVM_FINGERPRINT" ] && TRUST="--fingerprint $TAPKVM_FINGERPRINT"
if [ -n "$TAPKVM_PAIR_CODE" ]; then
  tapkvm-test-client add "$TAPKVM_SERVER" --pair "$TAPKVM_PAIR_CODE" $TRUST --device-name "${TAPKVM_DEVICE_NAME:-docker-client}"
else
  tapkvm-test-client add "$TAPKVM_SERVER" --user "$TAPKVM_USER" --password "$TAPKVM_PASSWORD" $TRUST --device-name "${TAPKVM_DEVICE_NAME:-docker-client}"
fi
exec tapkvm-test-client record --duration "${TAPKVM_DURATION:-30}" --summary-json
