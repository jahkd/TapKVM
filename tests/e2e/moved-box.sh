#!/usr/bin/env bash
# The router gives the box another address, and the box gets another hostname, while
# an app watches it (D192, D193). A real server and the real client code, each in its own
# container on a network of this test. Checked:
#   - a running stream goes on at the new address
#   - an app that starts later, and knows only the old address, finds the box by mDNS
#   - the server writes the new address and the new hostname to the audit trail, and
#     announces the new name; its certificate stays
# No request leaves the machine.
#
#   tests/e2e/moved-box.sh [IMAGE]
#     IMAGE  has a C library as new as this computer (default: archlinux:latest)
set -euo pipefail
cd "$(dirname "$0")/../.."
IMAGE=${1:-archlinux:latest}
# shellcheck disable=SC1091
source scripts/rust-env.sh >/dev/null
W=$(mktemp -d); NET=tapkvm-moved-$$; BOX=moved-box-$$; APP=moved-app-$$
SUBNET=10.213.77
cleanup() { docker rm -f "$BOX" "$APP" >/dev/null 2>&1 || true; docker network rm "$NET" >/dev/null 2>&1 || true; rm -rf "$W"; }
trap cleanup EXIT
fail=0
ok() { printf '  \033[32m✔\033[0m %s\n' "$1"; }
bad() { printf '  \033[31m✘ %s\033[0m\n' "$1"; fail=1; }

cargo build -q -p tapkvm-server --features dev-tools
cargo build -q -p tapkvm-client --features test-tools --bin tapkvm-test-client
TEST=$(cargo test -q -p tapkvm-client --bin tapkvm-client --no-run --message-format=json 2>/dev/null | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -1)
cp "$CARGO_TARGET_DIR/debug/tapkvm-server" "$CARGO_TARGET_DIR/debug/tapkvm-test-client" "$W/"; cp "$TEST" "$W/app-test"
# The libraries that a small image does not have (sound).
mkdir "$W/lib"; ldd "$TEST" | awk '/libasound|libxkb|libwayland|libX/ {print $3}' | xargs -r cp -Lt "$W/lib"

docker network create --internal --subnet "$SUBNET.0/24" "$NET" >/dev/null
# A debug build reads the page and the board files from the source folder.
RUN=(-v "$W:/t:ro" -v "$PWD:$PWD:ro" -e LD_LIBRARY_PATH=/t/lib -e TAPKVM_DATA_DIR=/data -e TAPKVM_CONFIG=/data/config.toml -e TAPKVM_RUNTIME_DIR=/run/t)
docker run -d --name "$BOX" --hostname oldbox --network "$NET" --ip "$SUBNET.20" "${RUN[@]}" "$IMAGE" \
  sh -c 'mkdir -p /data /run/t && /t/tapkvm-server init --credentials-file /data/c >/dev/null && exec /t/tapkvm-server serve --backend test --https-port 443 --http-port 0 --no-netd' >/dev/null
docker run -d --name "$APP" --network "$NET" --ip "$SUBNET.30" -v "$W:/t:ro" -e LD_LIBRARY_PATH=/t/lib -e TAPKVM_CLIENT_CONFIG=/client.toml "$IMAGE" sleep 900 >/dev/null
for _ in $(seq 60); do docker exec "$APP" curl -sk -o /dev/null "https://$SUBNET.20/api/info" && break; sleep 0.5; done
# A password only of this container; it is not shown.
docker exec "$BOX" sed -n 's/^username=/TU=/p; s/^password=/TAPKVM_PASSWORD=/p' /data/c > "$W/env"
TU=$(sed -n 's/^TU=//p' "$W/env")
for _ in $(seq 20); do
  docker exec --env-file "$W/env" "$APP" /t/tapkvm-test-client add "$SUBNET.20" --trust --user "$TU" >"$W/add" 2>&1 && break; sleep 0.5
done
rm "$W/env"
app() { docker exec -e "TAPKVM_TEST_MODE=$1" -e "TAPKVM_TEST_NEW=$SUBNET.55:443" "$APP" /t/app-test --ignored --exact --nocapture moved_tests::a_moved_box_on_a_real_network; }
app watch > "$W/watch" 2>&1 & P=$!
for _ in $(seq 60); do grep -q PLAYING "$W/watch" && break; sleep 0.5; done
grep -q PLAYING "$W/watch" || { bad "the app plays at the first address"; tail -5 "$W/add" "$W/watch"; docker logs "$BOX" 2>&1 | tail -15; exit 1; }
sleep 8  # the server has seen its first address two times

docker network disconnect "$NET" "$BOX" && docker network connect --ip "$SUBNET.55" "$NET" "$BOX"
docker exec "$BOX" sh -c 'echo newbox > /etc/hostname'
if wait "$P" && grep -q FOUND "$W/watch"; then ok "a running stream goes on at the new address ($(grep -o 'FOUND.*' "$W/watch"))"; else bad "a running stream goes on at the new address"; tail -5 "$W/watch"; fi
if app fresh > "$W/fresh" 2>&1 && grep -q FOUND "$W/fresh"; then ok "an app that starts later finds the box ($(grep -o 'FOUND.*' "$W/fresh"))"; else bad "an app that starts later finds the box"; tail -5 "$W/fresh"; fi
sleep 12 # two polls of the hostname
A=$(docker exec "$BOX" /t/tapkvm-server admin audit list 2>&1 || true)
if grep -q "system.address_changed.*$SUBNET.20 -> $SUBNET.55" <<<"$A"; then ok "the audit trail has the new address"; else bad "the audit trail has the new address"; echo "$A" | tail; fi
if grep -q 'system.hostname_changed.*oldbox -> newbox' <<<"$A"; then ok "the audit trail has the new hostname"; else bad "the audit trail has the new hostname"; echo "$A" | tail; fi
I=$(docker exec "$APP" curl -sk "https://$SUBNET.55/api/info")
if [[ $I == *'"name":"newbox"'* ]]; then ok "the server uses the new name"; else bad "the server uses the new name: $I"; fi
[ "$fail" = 0 ] && echo "moved box: all checks passed"
exit "$fail"
