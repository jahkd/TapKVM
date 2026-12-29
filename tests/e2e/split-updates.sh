#!/usr/bin/env bash
# Installed boxes keep finding their updates after the server and the clients
# have their own releases (D179). A stand-in for GitHub (fake-github.py) has the
# joint release v1.3.0 as "Latest", a server and a client release newer than this
# source, a draft and a release candidate. Checked, each in its own container:
#   - the published server of an earlier release: before 1.3.0 it is offered v1.3.0, never
#     a split tag; from 1.3.0 on the newest server release
#   - this build's server is offered the newest server release, not the candidate
#   - when a joint release of that version is "Latest" too (D199), each of these servers is
#     offered that version, also the one from before 1.3.0
#   - both boxes (from 1.3.0 on) fetch the newest client release (signed) for their
#     desktop clients and offer it; the draft is offered to nobody
# No request leaves the machine: the names of GitHub lead to the stand-in.
#
#   tests/e2e/split-updates.sh OLD_SERVER_DEB [IMAGE]
#     OLD_SERVER_DEB  the .deb of the last published server, amd64
#     IMAGE           this build (default: tapkvm:e2e, made by docker/compose.test.yml)
set -euo pipefail
cd "$(dirname "$0")/../.."
[ $# -ge 1 ] || { sed -n '2,21p' "$0"; exit 2; }
DEB=$(realpath "$1"); IMAGE=${2:-tapkvm:e2e}; HERE=$PWD/tests/e2e
# Any image with Python: one of the distribution tests, else the official one.
# It gets a name of this run: the distribution tests, which can run at the same time, delete
# their old image when they make a new one.
PY=tapkvm-split-python:$$
unit=$(docker images --format '{{.Repository}}:{{.Tag}}' | grep -m1 '^tapkvm-unit-debian-13:' || true)
[ -n "$unit" ] && docker tag "$unit" "$PY" 2>/dev/null || { docker pull -q python:3-slim >/dev/null && docker tag python:3-slim "$PY"; }
W=$(mktemp -d); NET=tapkvm-split-$$; NAMES=()
cleanup() { docker rm -f "${NAMES[@]}" >/dev/null 2>&1 || true; docker network rm "$NET" >/dev/null 2>&1 || true; docker rmi "$PY" >/dev/null 2>&1 || true; rm -rf "$W"; }
trap cleanup EXIT
# The releases of the stand-in: the next minor version of each part.
next() { scripts/lib/version.sh "$1" | awk -F'[.-]' '{print $1 "." $2 + 1 ".0"}'; }
NS=$(next server); NC=$(next client); CV=$(scripts/lib/version.sh client)
fail=0
ok() { printf '  \033[32m✔\033[0m %s\n' "$1"; }
expect() { if [ "$2" = "$3" ]; then ok "$1"; else printf '  \033[31m✘ %s: got "%s", want "%s"\033[0m\n' "$1" "$2" "$3"; fail=1; fi; }

# A certificate for GitHub's names, a release key of this test, and a client signed with it.
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=github.com -addext "subjectAltName=DNS:github.com,DNS:api.github.com" \
  -keyout "$W/key.pem" -out "$W/cert.pem" 2>/dev/null
# shellcheck disable=SC1091
source scripts/rust-env.sh >/dev/null
cargo xtask release-key --key "$W/release.pk8" --pub-dir "$W/keys" >/dev/null 2>&1
mkdir -p "$W/files" "$W/tapkvm-client-$NC-linux-x86_64"
echo "the client $NC" > "$W/tapkvm-client-$NC-linux-x86_64/tapkvm-client"
tar -czf "$W/files/tapkvm-client-$NC-linux-x86_64.tar.gz" -C "$W" "tapkvm-client-$NC-linux-x86_64"
(cd "$W/files" && sha256sum -- *.tar.gz > SHA256SUMS)
cargo xtask sign "$W/files/SHA256SUMS" --key "$W/release.pk8" >/dev/null
echo v1.3.0 > "$W/files/latest"
dpkg-deb -x "$DEB" "$W/old"
OLD=$("$W/old/usr/bin/tapkvm-server" --version | awk '{print $NF}')

docker network create --internal "$NET" >/dev/null
NAMES+=("$NET-github")
docker run -d --name "$NET-github" --network "$NET" --network-alias github.com --network-alias api.github.com \
  -v "$HERE/fake-github.py:/fake.py:ro" -v "$W:/w:ro" "$PY" python3 -I /fake.py /w/cert.pem /w/key.pem /w/files "$NS" "$NC" >/dev/null

box() { # box NAME [docker options]: the server and its root helper in one container
  local n="$NET-$1"; shift
  NAMES+=("$n")
  docker run -d --name "$n" --network "$NET" -v "$W/cert.pem:/usr/local/share/ca-certificates/github.crt:ro" \
    -v "$W/keys:/etc/tapkvm/update-keys:ro" "$@" --entrypoint bash "$IMAGE" -c \
    'update-ca-certificates >/dev/null 2>&1; tapkvm-entrypoint netd & exec tapkvm-entrypoint serve --backend test' >/dev/null
  for _ in $(seq 60); do docker exec "$n" curl -skf https://127.0.0.1/api/info >/dev/null 2>&1 && return 0; sleep 0.5; done
  docker logs "$n" 2>&1 | tail -15; echo "$n does not answer"; exit 1
}
# Signs in as the administrator that the container made for itself, then runs the rest.
# shellcheck disable=SC2016
ask() { docker exec "$NET-$1" bash -c '
  set -e; f=/var/lib/tapkvm/admin-credentials.txt; B=https://127.0.0.1; J="content-type: application/json"
  u=$(sed -n "s/^username=//p" $f); p=$(sed -n "s/^password=//p" $f)
  jq -n --arg u "$u" --arg p "$p" "{username:\$u,password:\$p,platform:\"web\"}" > /tmp/l
  csrf=$(curl -sk -c /tmp/c -H "$J" -d @/tmp/l $B/api/login | jq -r .csrf)
  '"$2"; }
# shellcheck disable=SC2016
github='curl -sk -b /tmp/c $B/api/update/github | jq -r "[.latest,.newer] | @csv" | tr -d "\""'
# shellcheck disable=SC2016
release='curl -sk -b /tmp/c $B/api/update/github | jq -r "[.latest,.notes_url] | @csv" | tr -d "\""'
# This build has no repository (docker/compose.test.yml): the administrator sets it, as on the admin page.
# shellcheck disable=SC2016
repo='post() { curl -sk -b /tmp/c -H "$J" -H "x-csrf-token: $csrf" -d "$2" "$B$1"; }
  jq -n --arg p "$p" "{password:\$p}" > /tmp/e; post /api/elevate @/tmp/e >/dev/null
  post /api/update/github/settings "{\"repo\":\"jahkd/TapKVM\",\"auto\":false}" >/dev/null
  '

box old -v "$W/old/usr/bin/tapkvm-server:/usr/local/bin/tapkvm-server:ro"
if [ "$(printf '%s\n' 1.3.0 "$OLD" | sort -V | head -1)" = 1.3.0 ]; then
  expect "the published server $OLD is offered the newest server release" "$(ask old "$github")" "$NS,true"
else
  expect "the published server $OLD is offered the joint release" "$(ask old "$github")" "1.3.0,true"
fi
box new
expect "this server is offered the newest server release" "$(ask new "$repo$github")" "$NS,true"
# shellcheck disable=SC2016
client='jq -c "del(.platform) + {device:{name:\"split\",platform:\"linux\"}}" /tmp/l > /tmp/a; t=$(curl -sk -H "$J" -d @/tmp/a $B/api/login | jq -r .token)
  for i in $(seq 20); do r=$(curl -sk -H "authorization: Bearer $t" "$B/api/client/update?platform=linux-x86_64&version='"$CV"'")
    [ "$(echo "$r" | jq -r .available)" = true ] && break; sleep 1; done; echo "$r" | jq -r ".version // tojson"'
expect "this box offers its clients the newest client release" "$(ask new "$client")" "$NC"
[ "$(printf '%s\n' 1.3.0 "$OLD" | sort -V | head -1)" != 1.3.0 ] \
  || expect "the published box $OLD offers its clients the newest client release" "$(ask old "$client")" "$NC"
# D199: now v$NS with the files of both parts is there too, and it is "Latest".
echo "v$NS" > "$W/files/latest"
expect "with a joint release, the published server $OLD is offered it or its part" "$(ask old "$github")" "$NS,true"
expect "with a joint release, this server is offered its part" "$(ask new "$release")" "$NS,https://github.com/jahkd/TapKVM/releases/tag/server-v$NS"
# Not a pipe: grep -q ends at the first match, and docker logs then fails.
if grep -q "releases/tags/client-v${NC}9 404" <<<"$(docker logs "$NET-github" 2>&1)"; then
  ok "the draft was looked at and passed over"
else
  echo "  the draft was not asked for"; fail=1
fi
[ "$fail" = 0 ] || { docker logs "$NET-github" 2>&1 | tail -20; exit 1; }
echo "split updates: all checks passed"
