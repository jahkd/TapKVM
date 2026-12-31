#!/usr/bin/env bash
# This server with the client of the last release, and the server of the last
# release with this client (D190). The two parts are released separately, so a box
# and its clients can have different versions. In each direction: sign in, receive
# video and sound, take control, press a key, move the pointer, release.
#   scripts/test-compat.sh
# The last release of a part is its newest tag before HEAD: server-v* or client-v*, or
# the joint v1.3.0. Its programs are built from the source of the tag, once
# ($TAPKVM_CACHE/compat/). The test's client program (tapkvm-test-client) is always
# this commit's file, compiled with the release's client code.
# No Docker, no root and no hardware: a test picture, and files for the USB
# keyboard and mouse. Needs GStreamer's tools and jq.
set -euo pipefail
cd "$(dirname "$0")/.."
[ $# -eq 0 ] || { sed -n '2,13p' "$0"; exit 2; }
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
TOOL=crates/tapkvm-client/src/bin/tapkvm-test-client.rs
W=$(mktemp -d "${TMPDIR:-/tmp}/tkc.XXXXXX")
trap 'rm -rf "$W"' EXIT
fail=0
ok()  { printf '  \033[32m✔\033[0m %s\n' "$1"; }
bad() { printf '  \033[31m✘ %s\033[0m\n' "$1"; fail=1; }

last_tag() { # last_tag PART: its newest release tag before this commit
  # A release of both parts has two commits, each with a tag. Neither is an earlier release.
  local first=HEAD
  case "$(git log -2 --format=%s | cut -d' ' -f1,2 | sort | paste -sd,)" in "Release client,Release server") first=HEAD^ ;; esac
  git tag --merged HEAD --no-contains "$first" | scripts/lib/prev-release.sh "$1" 999999.0.0
}
build() { # build PART FROM-DIR TARGET-DIR
  local what=(-p tapkvm-server --bin tapkvm-server)
  [ "$1" = server ] || what=(-p tapkvm-client --no-default-features --features test-tools --bin tapkvm-test-client)
  (cd "$2" && CARGO_TARGET_DIR="$3" cargo build -q --locked "${what[@]}")
}
program() { if [ "$1" = server ]; then echo tapkvm-server; else echo tapkvm-test-client; fi; }
released() { # released PART TAG: builds it if needed, prints the path
  local key dir src out
  key=$(git rev-parse --short=12 "$2^{commit}"); [ "$1" = server ] || key="$key-$(sha256sum "$TOOL" | cut -c1-12)"
  dir="$TAPKVM_CACHE/compat/$1-$key"
  if [ ! -x "$dir/$(program "$1")" ]; then
    echo "==> building the $1 of $2" >&2
    src="$dir.src"; out="$dir.build"; rm -rf "$src" "$out"; mkdir -p "$src" "$dir"
    git archive "$2" | tar -x -C "$src"
    [ "$1" = server ] || cp "$TOOL" "$src/$TOOL"
    build "$1" "$src" "$out" >&2
    # The source stays: a debug build reads its embedded files from there.
    cp "$out/debug/$(program "$1")" "$dir/"; rm -rf "$out"
  fi
  echo "$dir/$(program "$1")"
}

pair() ( # pair DIR NAME SERVER CLIENT: in a subshell, so its server ends with it
  local d="$W/$1" name=$2 server=$3 client=$4 port pw pid=""
  trap '[ -z "$pid" ] || { kill "$pid"; wait "$pid"; } 2>/dev/null || true' EXIT
  echo "==> $name: $("$server" --version), $("$client" --version)"
  mkdir -p "$d/run"; : > "$d/keyboard"; : > "$d/mouse"
  port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  printf '[server]\nname = "tapkvm-compat"\nbind = "127.0.0.1"\n[kvm]\nkeyboard_dev = "%s"\nmouse_dev = "%s"\n' "$d/keyboard" "$d/mouse" > "$d/config.toml"
  local -x TAPKVM_CONFIG="$d/config.toml" TAPKVM_DATA_DIR="$d/data" TAPKVM_RUNTIME_DIR="$d/run" TAPKVM_CLIENT_CONFIG="$d/client.toml"
  pw=$(python3 -c 'import secrets; print(secrets.token_hex(18))')
  { "$server" init --credentials-file "$d/credentials" \
    && "$server" admin --offline user add compat --role admin --password "$pw" \
    && "$server" admin --offline settings set kvm.enabled 1 \
    && "$server" admin --offline settings set kvm.mouse_mode absolute; } > "$d/setup.log" 2>&1 || { cat "$d/setup.log"; bad "set up the server"; exit 1; }
  "$server" serve --backend test --https-port "$port" --http-port 0 --no-netd > "$d/server.log" 2>&1 & pid=$!
  for _ in $(seq 60); do curl -skf "https://127.0.0.1:$port/api/info" > "$d/info" 2>/dev/null && break; sleep 0.5; done
  [ -s "$d/info" ] || { tail -20 "$d/server.log"; bad "the server does not answer"; exit 1; }

  if TAPKVM_PASSWORD="$pw" "$client" add "127.0.0.1:$port" --user compat --trust --device-name compat > "$d/add.log" 2>&1; then ok "the client signs in"
  else cat "$d/add.log"; bad "sign in"; exit 1; fi
  "$client" record --duration 10 --summary-json --quiet > "$d/summary" 2> "$d/record.log" || true
  if jq -e '.video_frames > 100 and .keyframes > 0' "$d/summary" >/dev/null 2>&1; then ok "video: $(jq -r '"\(.video_frames) frames, \(.resolutions | join(" "))"' "$d/summary")"
  else cat "$d/summary" "$d/record.log"; bad "video: the server speaks protocol $(jq .protocol "$d/info")"; fi
  if jq -e '.audio_packets > 100' "$d/summary" >/dev/null 2>&1; then ok "sound: $(jq .audio_packets "$d/summary") packets"; else bad "sound"; fi
  if jq -e '.disconnects == 0 and .fatal == null' "$d/summary" >/dev/null 2>&1; then ok "no disconnect"; else bad "the client was disconnected"; fi
  if timeout 60 "$client" control > "$d/control.log" 2>&1; then ok "control: taken and released"; else cat "$d/control.log"; bad "control"; fi
  sleep 1
  # An A is usage 0x04, in the first key place of the 8-byte keyboard report.
  if python3 -c 'import sys; b = open(sys.argv[1], "rb").read(); sys.exit(not any(b[i + 2] == 4 for i in range(0, len(b) - 7, 8)))' "$d/keyboard"; then ok "the key arrived at the USB keyboard"; else bad "no A at the USB keyboard"; fi
  # Taking control writes reports too, so look for the position that the client sent
  # (0.25, 0.75 of 32767, in the 6-byte report: buttons, x, y, wheel). The absolute type is
  # set above, because the default is relative from 1.7.0 (D240).
  if python3 -c 'import struct, sys; b = open(sys.argv[1], "rb").read(); r = [struct.unpack("<BHHb", b[i:i + 6]) for i in range(0, len(b) - 5, 6)]; sys.exit(not any(abs(x - 8192) < 3 and abs(y - 24575) < 3 for _, x, y, _ in r))' "$d/mouse"; then ok "the pointer arrived at the USB mouse"; else bad "the pointer did not arrive at the USB mouse"; fi
  [ "$fail" = 0 ] || tail -20 "$d/server.log"
  exit "$fail"
)

st=$(last_tag server); ct=$(last_tag client)
[ -n "$st" ] && [ -n "$ct" ] || { echo "no release tag before this commit: git fetch --tags" >&2; exit 1; }
for p in server client; do build "$p" . "$CARGO_TARGET_DIR"; done
old_server=$(released server "$st"); old_client=$(released client "$ct")
pair 1 "this server, client of $ct" "$CARGO_TARGET_DIR/debug/tapkvm-server" "$old_client" > "$W/1.log" 2>&1 & a=$!
pair 2 "server of $st, this client" "$old_server" "$CARGO_TARGET_DIR/debug/tapkvm-test-client" > "$W/2.log" 2>&1 & b=$!
wait "$a" || fail=1
wait "$b" || fail=1
cat "$W/1.log" "$W/2.log"
[ "$fail" = 0 ] || { echo "compatibility: FAILED"; exit 1; }
echo "compatibility: this server with $ct and this client with $st: all checks passed"
