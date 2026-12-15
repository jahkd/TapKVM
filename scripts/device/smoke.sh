#!/usr/bin/env bash
# =============================================================================
# TapKVM — smoke test a running device from this PC            docs/TESTING.md §4
# =============================================================================
#   scripts/pi-smoke.sh <user>@<host>              # health + 10 s viewer test
#   scripts/pi-smoke.sh <user>@<host> --no-stream  # health only, changes nothing
#   scripts/pi-smoke.sh <user>@<host> --frame <out.png>  # also save one decoded frame (1 s in)
#                                                  # and report its brightness
#   SECONDS_TO_RECORD=30 scripts/pi-smoke.sh <user>@<host>
#
# Run after scripts/deploy-pi.sh (and after a reboot) to see that the
# installed TapKVM really works, not only that it installed:
#   1. health (over SSH, read-only): services active, HDMI input state,
#      encoder, kernel encoder errors, warnings/errors in the server log since
#      it started, undervoltage, temperature, memory, the security tools.
#   2. viewer test (unless --no-stream): a real app session from this PC.
#      It creates a pairing code for the first admin account, signs a
#      temporary app device ("tapkvm-smoke-<time>") in with it, records
#      SECONDS_TO_RECORD seconds of video and audio, checks the video decodes
#      with ffprobe, then REVOKES that device again. Pairing, sign-in and
#      revocation appear in the audit trail as usual. The client's saved
#      server and the recordings live in a temporary directory, deleted at
#      the end.
#
# Needs: SSH key login and passwordless sudo on the device (sudo runs only
# `tapkvm-server admin …`, `journalctl`, `dmesg`), and here: cargo-built
# $CARGO_TARGET_DIR/debug/tapkvm-test-client (TapKVM's own test client, never
# released: cargo build -p tapkvm-client --features test-tools --bin
# tapkvm-test-client; or TAPKVM_TEST_CLIENT_BIN), ffprobe, jq.
# Exit code: 0 = all good, 1 = a check failed.
# =============================================================================
set -u
case "${1:-}" in -h|--help) sed -n '2,29p' "$0"; exit 0 ;; esac
cd "$(dirname "$0")/../.." || exit 1
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
TARGET=${1:?usage: scripts/pi-smoke.sh <user>@<host> [--no-stream | --frame <out.png>]}
STREAM=1; [ "${2:-}" = "--no-stream" ] && STREAM=0
# --frame <out.png>: also save one decoded frame (1 s in) and report its
# brightness, to tell a black source picture from a broken stream.
FRAME=""; [ "${2:-}" = "--frame" ] && FRAME=${3:?--frame needs an output .png path}
HOST=${TARGET#*@}
REC_S=${SECONDS_TO_RECORD:-10}
CLIENT=${TAPKVM_TEST_CLIENT_BIN:-$CARGO_TARGET_DIR/debug/tapkvm-test-client}
SSH=(ssh -o BatchMode=yes -o ConnectTimeout=10 "$TARGET")
FAIL=0
ok()   { printf '  \033[32mok\033[0m    %s\n' "$*"; }
warn() { printf '  \033[33mwarn\033[0m  %s\n' "$*"; }
bad()  { printf '  \033[31mFAIL\033[0m  %s\n' "$*"; FAIL=1; }
source scripts/lib/tools.sh
need_tools ssh curl jq ffprobe || exit 2

echo "== health ($TARGET)"
"${SSH[@]}" true 2>/dev/null || { bad "no SSH key login to $TARGET"; exit 1; }
for s in tapkvm-server tapkvm-netd; do
  st=$("${SSH[@]}" systemctl is-active "$s" 2>/dev/null)
  if [ "$st" = active ]; then ok "$s active"; else bad "$s is $st"; fi
done
STATUS=$("${SSH[@]}" sudo -n tapkvm-server admin status --json 2>/dev/null)
if ! jq -e . >/dev/null 2>&1 <<<"$STATUS"; then bad "admin status gave no JSON"; STATUS='{}'; fi
ok "version $(jq -r '.version // "?"' <<<"$STATUS"), up $(jq -r '.uptime_s // 0' <<<"$STATUS") s, audit chain $(jq -r 'if .audit.ok == false then "BROKEN" else "ok" end' <<<"$STATUS")"
jq -e '.audit.ok == false' >/dev/null <<<"$STATUS" && FAIL=1
INPUT=$(jq -c '.input // {}' <<<"$STATUS")
state=$(jq -r '.stream.input // "?"' <<<"$STATUS")
mode=$(jq -r '(.source // []) as $s | if ($s|length)==3 then "\($s[0])x\($s[1])@\($s[2])" else "no mode" end' <<<"$INPUT")
enc=$(jq -r '.encoder // "?"' <<<"$INPUT")
fps=$(jq -r '.delivered_fps // 0' <<<"$INPUT")
case "$state" in
  locked) ok "HDMI input locked ($mode, delivering $fps fps), encoder $enc, $(jq -r '.failures' <<<"$INPUT") pipeline failures ($(jq -r '[.restarts - 1, 0] | max' <<<"$INPUT") restarts)" ;;
  *) warn "HDMI input: $state — $(jq -r '.hint // .last_error // ""' <<<"$INPUT" | cut -c1-140) (encoder $enc)" ;;
esac
"${SSH[@]}" 'sudo -n dmesg 2>/dev/null | grep -c "Failed enabling i/p port"' 2>/dev/null | {
  read -r n; if [ "${n:-0}" = 0 ]; then ok "no hardware-encoder errors since boot"; else bad "$n hardware-encoder start errors since boot (dmesg)"; fi; }
SINCE=$("${SSH[@]}" systemctl show -p ActiveEnterTimestamp --value tapkvm-server 2>/dev/null)
LOG=$("${SSH[@]}" "sudo -n journalctl -u tapkvm-server --since '$SINCE' -p warning --no-pager -o cat 2>/dev/null" | tail -n 50)
n=$(grep -c . <<<"$LOG")
if [ "$n" = 0 ]; then ok "no warnings or errors in the server log since it started"
else warn "$n warning/error lines since start; last ones:"; tail -n 5 <<<"$LOG" | sed 's/^/          /' | cut -c1-160; fi
if "${SSH[@]}" command -v vcgencmd >/dev/null 2>&1; then
  thr=$("${SSH[@]}" vcgencmd get_throttled 2>/dev/null | cut -d= -f2)
  if [ "$thr" = 0x0 ]; then ok "power: no undervoltage or throttling"; else warn "power: throttled=$thr (0x50005 etc. = undervoltage: use a better supply/cable)"; fi
fi
temp=$("${SSH[@]}" 'cat /sys/class/thermal/thermal_zone0/temp 2>/dev/null' 2>/dev/null)
if [ -n "$temp" ]; then
  t=$((temp / 1000))
  if [ "$t" -lt 75 ]; then ok "temperature ${t} °C"; else warn "temperature ${t} °C"; fi
fi
mem=$("${SSH[@]}" "awk '/MemAvailable/{print int(\$2/1024)}' /proc/meminfo" 2>/dev/null)
if [ -n "$mem" ]; then
  if [ "$mem" -gt 40 ]; then ok "memory available ${mem} MB"; else warn "memory available only ${mem} MB"; fi
fi
# D121: the security tools (informational: which ones this OS has and whether they are installed).
tools=$("${SSH[@]}" "sudo -n tapkvm-server admin tools status 2>/dev/null" 2>/dev/null | awk '{n=$1; $1=""; sub(/^ +/,""); printf "%s%s (%s)", (NR>1?", ":""), n, $0}')
[ -n "$tools" ] && { case "$tools" in *"(not installed)"*) warn "security tools: $tools" ;; *) ok "security tools: $tools" ;; esac; }

if [ $STREAM = 1 ]; then
  echo "== viewer test ($REC_S s from this PC)"
  [ -x "$CLIENT" ] || { bad "no $CLIENT (cargo build -p tapkvm-client --features test-tools --bin tapkvm-test-client, or set TAPKVM_TEST_CLIENT_BIN)"; exit 1; }
  TMP=$(mktemp -d); DEV="tapkvm-smoke-$(date +%Y%m%d-%H%M%S)"
  cleanup() {
    # Revoke every device this run created (matched by its unique name).
    for id in $("${SSH[@]}" sudo -n tapkvm-server admin device list --json 2>/dev/null |
                jq -r --arg n "$DEV" '.[] | select(.name == $n and (.revoked|not)) | .id'); do
      if "${SSH[@]}" sudo -n tapkvm-server admin device revoke "$id" >/dev/null 2>&1; then
        ok "temporary device #$id revoked"
      else
        bad "could not revoke temporary device #$id — revoke '$DEV' in the admin page"
      fi
    done
    rm -rf "$TMP"
  }
  trap cleanup EXIT
  ADMIN=$("${SSH[@]}" sudo -n tapkvm-server admin user list --json 2>/dev/null | jq -r '[.[] | select(.role=="admin")][0].username // empty')
  FP=$(jq -r '.fingerprint // empty' <<<"$STATUS")
  [ -n "$ADMIN" ] && [ -n "$FP" ] || { bad "could not read the admin account or certificate fingerprint"; exit 1; }
  CODE=$("${SSH[@]}" sudo -n tapkvm-server admin pair "$ADMIN" --json 2>/dev/null | jq -r '.code // empty')
  [ -n "$CODE" ] || { bad "could not create a pairing code"; exit 1; }
  export TAPKVM_CLIENT_CONFIG="$TMP/client.toml"
  # The fingerprint comes from the device itself over SSH, so this is a real pin.
  if ! "$CLIENT" add "$HOST" --pair "$CODE" --fingerprint "$FP" --device-name "$DEV" >"$TMP/add.log" 2>&1; then
    bad "sign-in with the pairing code failed: $(tail -n 2 "$TMP/add.log" | tr '\n' ' ')"; exit 1
  fi
  ok "signed in as a temporary device ($DEV)"
  SUM=$("$CLIENT" record --video "$TMP/v.h264" --audio "$TMP/a.ogg" --duration "$REC_S" --summary-json --quiet 2>"$TMP/rec.err")
  if ! jq -e . >/dev/null 2>&1 <<<"$SUM"; then bad "recording failed: $(tail -n 2 "$TMP/rec.err" | tr '\n' ' ')"; exit 1; fi
  vf=$(jq -r .video_frames <<<"$SUM"); kf=$(jq -r .keyframes <<<"$SUM"); ap=$(jq -r .audio_packets <<<"$SUM")
  mb=$(jq -r '.video_bytes / 1e6 * 10 | floor / 10' <<<"$SUM"); dis=$(jq -r .disconnects <<<"$SUM")
  res=$(jq -r '.resolutions | join(", ")' <<<"$SUM"); ins=$(jq -r '.input_states | join(" → ")' <<<"$SUM")
  kbps=$(jq -r '(.video_bytes * 8 / (if .seconds > 0 then .seconds else 1 end) / 1000) | floor' <<<"$SUM")
  if [ "$(jq -r .connected <<<"$SUM")" = true ]; then ok "connected; input $ins"; else bad "never connected"; fi
  if [ "$vf" -gt 0 ]; then ok "$vf video frames ($kf keyframes, $mb MB ≈ $kbps kbit/s), $res"; else bad "no video frames (input: $ins)"; fi
  [ "$dis" = 0 ] || warn "$dis disconnects during the test"
  if [ "$ap" -gt 0 ]; then ok "$ap audio packets"; else warn "no audio packets (no audio wired, or the source sends none)"; fi
  if [ "$vf" -gt 0 ]; then
    dec=$(ffprobe -v error -count_frames -select_streams v:0 -show_entries stream=nb_read_frames,width,height,profile -of csv=p=0 "$TMP/v.h264" 2>"$TMP/ffprobe.err")
    n=$(awk -F, '{print $NF}' <<<"$dec")
    if [ -n "$n" ] && [ "$n" -ge $((vf * 95 / 100)) ]; then ok "ffprobe decodes $n frames ($dec)"
    else bad "ffprobe decoded ${n:-0} of $vf frames: $(head -n 2 "$TMP/ffprobe.err" | tr '\n' ' ')"; fi
    if [ -n "$FRAME" ] && command -v ffmpeg >/dev/null; then
      ffmpeg -v error -y -i "$TMP/v.h264" -vf "select=gte(n\,30)" -frames:v 1 "$FRAME" 2>"$TMP/frame.err"
      # Average and brightest luma (0-255; black is 16 in TV range).
      st=$(ffmpeg -v error -i "$FRAME" -vf signalstats,metadata=print:file=- -f null - 2>/dev/null)
      y=$(awk -F= '/YAVG/{printf "%.1f", $2}' <<<"$st"); ymax=$(awk -F= '/YMAX/{print $2}' <<<"$st")
      ok "frame saved to $FRAME (average brightness ${y:-?}/255, brightest pixel ${ymax:-?})"
    fi
  fi
  cleanup; trap - EXIT
fi
echo
[ $FAIL = 0 ] && echo "smoke test passed" || echo "smoke test FAILED"
exit $FAIL
