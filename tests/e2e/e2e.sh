post /api/elevate/drop >/dev/null
# Even listing Linux accounts needs elevation (ssh.manage, security review A8).
expect_eq "listing Linux users needs elevation" "$(get /api/ssh/users | jq -r .code)" elevation_required
KEY=""
R=$(post /api/ssh/keys "{\"user\":\"root\",\"key\":\"$KEY\"}")
expect_eq "SSH key add needs elevation" "$(echo "$R" | jq -r .code)" elevation_required
check "elevation by TOTP (waits for an unused code step)" elevate_totp
R=$(get /api/ssh/users)
check "list Linux users" sh -c "echo '$R' | jq -e '.users | map(.name) | index(\"root\") != null'"
#!/usr/bin/env bash
# TapKVM end-to-end test (docs/TESTING.md).
#
# Runs inside the `tester` container of docker/compose.test.yml against a real
# server + netd pair. Covers, in order:
#   1. public API + login, wrong password, viewer refused on web
#   2. elevation (password), TOTP enrol / login / replay / elevation by code
#   3. users, clients, pairing, devices
#   4. root helper via the API: Linux users, SSH keys, keygen, files, backup, diagnostics
#   4c. Home Assistant: RTSP camera read by ffmpeg, status card via Mosquitto
#   5. admin CLI over the control socket (status, users, TOTP reset, audit verify, flush)
#   6. 3 concurrent native clients for 40 s with simulated HDMI loss, audio
#      unplug and a 10 Mbit/s uplink: frames flow, recovery happens, quality adapts
#   7. audit trail integrity
# Exit status 0 = all checks passed.
set -uo pipefail

S=${TAPKVM_SERVER:-server:443}
B="https://$S"
J='content-type: application/json'
TMP=$(mktemp -d)
PASS=0
FAIL=0
CJ=$TMP/cookies

ok()   { PASS=$((PASS + 1)); printf '  \033[32m✔\033[0m %s\n' "$1"; }
bad()  { FAIL=$((FAIL + 1)); printf '  \033[31m✘ %s\033[0m\n' "$1"; [ -n "${2:-}" ] && printf '      %s\n' "$2"; }
step() { printf '\n\033[1m== %s\033[0m\n' "$1"; }
check() { # check "description" <command…>   (passes if the command succeeds)
  local d=$1; shift
  if out=$("$@" 2>&1); then ok "$d"; else bad "$d" "$out"; fi
}
expect_eq() { # expect_eq "description" actual expected
  if [ "$2" = "$3" ]; then ok "$1"; else bad "$1" "got '$2', expected '$3'"; fi
}

c()   { curl -sk -b "$CJ" -c "$CJ" "$@"; }
get() { c "$B$1"; }
post() { c -H "$J" -H "x-csrf-token: $CSRF" -d "${2:-{\}}" "$B$1"; }
code() { c -o /dev/null -w '%{http_code}' "$@"; }

# Elevate with a fresh TOTP code. Replay protection rejects codes from a step
# that was already used (USED_STEP), and wrong codes count against a per-user
# limit (5 / 10 min), so wait for an unused 30 s step instead of retrying.
USED_STEP=0
elevate_totp() {
  local r
  while [ $(( $(date +%s) / 30 )) -le "$USED_STEP" ]; do sleep 1; done
  sleep 1 # clear of the step boundary
  r=$(post /api/elevate "{\"code\":\"$(oathtool --totp -b "$SECRET")\"}")
  USED_STEP=$(( $(date +%s) / 30 ))
  [ "$(echo "$r" | jq -r .elevated_secs)" = 1200 ] && return 0
  echo "$r"; return 1
}

ADMIN_PW=$(sed -n 's/^password=//p' /var/lib/tapkvm/admin-credentials.txt)
[ -n "$ADMIN_PW" ] || { echo "no admin credentials found"; exit 1; }

# ----------------------------------------------------------------------------
step "1. public API and login"
check "GET /api/info" sh -c "curl -skf $B/api/info | jq -e '.protocol == 1'"
expect_eq "wrong password -> 401" "$(code -H "$J" -d '{"username":"admin","password":"wrong-password"}' "$B/api/login")" 401
R=$(c -H "$J" -d "{\"username\":\"admin\",\"password\":\"$ADMIN_PW\"}" "$B/api/login")
CSRF=$(echo "$R" | jq -r .csrf)
[ "$CSRF" != null ] && ok "admin web login" || bad "admin web login" "$R"
expect_eq "status needs no elevation" "$(code "$B/api/status")" 200
expect_eq "CSRF enforced" "$(code -H "$J" -d '{"name":"x"}' "$B/api/clients")" 403

# ----------------------------------------------------------------------------
step "2. elevation and TOTP"
R=$(post /api/users '{"username":"admin2","role":"admin"}')
expect_eq "creating an admin needs elevation" "$(echo "$R" | jq -r .code)" elevation_required
expect_eq "elevation with wrong password fails" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"password":"nope-nope"}' "$B/api/elevate")" 401
R=$(post /api/elevate "{\"password\":\"$ADMIN_PW\"}")
expect_eq "elevation with password" "$(echo "$R" | jq -r .elevated_secs)" 1200
R=$(post /api/users '{"username":"admin2","role":"admin","password":"admin2-password"}')
expect_eq "admin created while elevated" "$(echo "$R" | jq -r .role)" admin

SECRET=$(post /api/me/totp/setup | jq -r .secret)
R=$(post /api/me/totp/enable "{\"code\":\"$(oathtool --totp -b "$SECRET")\"}")
USED_STEP=$(( $(date +%s) / 30 ))
expect_eq "10 recovery codes issued with TOTP" "$(echo "$R" | jq '.recovery_codes | length')" 10
RECOVERY=$(echo "$R" | jq -r '.recovery_codes[0]')
expect_eq "TOTP enabled" "$(echo "$R" | jq -r .ok)" true
R=$(curl -sk -H "$J" -d "{\"username\":\"admin\",\"password\":\"$ADMIN_PW\"}" "$B/api/login")
expect_eq "login now requires TOTP" "$(echo "$R" | jq -r .code)" totp_required
# Next 30 s step: the current one was consumed by enrolment (replay protection).
NEXT=$(oathtool --totp -b -N "now + 30 seconds" "$SECRET")
R=$(c -H "$J" -d "{\"username\":\"admin\",\"password\":\"$ADMIN_PW\",\"totp\":\"$NEXT\"}" "$B/api/login")
USED_STEP=$(( $(date +%s) / 30 + 1 ))
CSRF=$(echo "$R" | jq -r .csrf)
[ "$CSRF" != null ] && ok "login with TOTP" || bad "login with TOTP" "$R"
R=$(post /api/elevate "{\"code\":\"$NEXT\"}")
expect_eq "replayed TOTP code rejected" "$(echo "$R" | jq -r .code)" totp_invalid
R=$(post /api/me/totp/disable '{"code":"000000"}')
expect_eq "turning TOTP off needs elevation" "$(echo "$R" | jq -r .code)" elevation_required

# ----------------------------------------------------------------------------
step "3. users, clients, pairing, devices"
R=$(post /api/clients '{"name":"e2e-tv","pairing":true}')
VPW=$(echo "$R" | jq -r .password)
PAIR=$(echo "$R" | jq -r .pairing.code)
[ ${#VPW} -ge 12 ] && ok "client account created with generated password" || bad "client created" "$R"
[ ${#PAIR} -eq 6 ] && ok "pairing code issued" || bad "pairing code" "$R"
expect_eq "viewer cannot use the web GUI" "$(code -H "$J" -d "{\"username\":\"e2e-tv\",\"password\":\"$VPW\"}" "$B/api/login")" 403
R=$(curl -sk -H "$J" -d "{\"code\":\"$PAIR\",\"device\":{\"name\":\"paired-box\",\"platform\":\"android\"}}" "$B/api/pair")
DEV_TOKEN=$(echo "$R" | jq -r .token)
[ ${#DEV_TOKEN} -eq 43 ] && ok "pairing code exchanged for a device token" || bad "pair" "$R"
expect_eq "pairing code is single-use" "$(code -H "$J" -d "{\"code\":\"$PAIR\",\"device\":{\"name\":\"x\",\"platform\":\"ios\"}}" "$B/api/pair")" 401
expect_eq "device token cannot call admin API" "$(curl -sk -o /dev/null -w '%{http_code}' -H "authorization: Bearer $DEV_TOKEN" "$B/api/users")" 403
DEV_ID=$(get /api/devices | jq '[.[] | select(.name=="paired-box")][0].id')
R=$(post "/api/devices/$DEV_ID/revoke")
expect_eq "device revoked" "$(echo "$R" | jq -r .ok)" true

# ----------------------------------------------------------------------------
step "4. root helper (runs as root in the netd container)"
post /api/elevate/drop >/dev/null
# Even listing Linux accounts needs elevation (ssh.manage, security review A8).
expect_eq "listing Linux users needs elevation" "$(get /api/ssh/users | jq -r .code)" elevation_required
KEY="ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl e2e@test"
R=$(post /api/ssh/keys "{\"user\":\"root\",\"key\":\"$KEY\"}")
expect_eq "SSH key add needs elevation" "$(echo "$R" | jq -r .code)" elevation_required
check "elevation by TOTP (waits for an unused code step)" elevate_totp
R=$(get /api/ssh/users)
check "list Linux users" sh -c "echo '$R' | jq -e '.users | map(.name) | index(\"root\") != null'"
R=$(post /api/ssh/keys "{\"user\":\"root\",\"key\":\"$KEY\"}")
FP=$(echo "$R" | jq -r '.added[0]')
[[ "$FP" == SHA256:* ]] && ok "SSH key added to root" || bad "add key" "$R"
check "key listed" sh -c "curl -sk -b $CJ '$B/api/ssh/keys?user=root' | jq -e '.keys | map(.fingerprint) | index(\"$FP\") != null'"
check "authorized_keys download" sh -c "curl -skf -b $CJ '$B/api/ssh/keys/download?user=root' | grep -q e2e@test"
R=$(post /api/ssh/keys/delete "{\"user\":\"root\",\"fingerprint\":\"$FP\"}")
expect_eq "SSH key removed" "$(jq -c . <<<"$R")" "{}"
R=$(post /api/ssh/keygen '{"user":"root","comment":"gen@e2e","authorize":true}')
check "keypair generated (private key returned once)" jq -e '.private_key | startswith("-----BEGIN OPENSSH PRIVATE KEY-----")' <<<"$R"
R=$(post /api/linux-users '{"name":"e2euser","password":"e2e-password-1","sudo":true}')
expect_eq "Linux user created" "$(echo "$R" | jq -r .name)" e2euser
R=$(post /api/linux-users/delete '{"name":"e2euser","remove_home":true}')
check "Linux user deleted" sh -c "curl -sk -b $CJ $B/api/ssh/users | jq -e '.users | map(.name) | index(\"e2euser\") == null'"

echo "hello from e2e $(date)" > "$TMP/hello.txt"
R=$(post /api/files/mkdir '{"path":"/tmp/tapkvm-e2e"}')
expect_eq "mkdir" "$(echo "$R" | jq -r .path)" /tmp/tapkvm-e2e
R=$(c -H "x-csrf-token: $CSRF" -H 'content-type: application/octet-stream' --data-binary @"$TMP/hello.txt" "$B/api/files/upload?path=/tmp/tapkvm-e2e/hello.txt")
expect_eq "upload" "$(echo "$R" | jq -r .size)" "$(stat -c %s "$TMP/hello.txt")"
expect_eq "upload refuses to overwrite" "$(code -H "x-csrf-token: $CSRF" -H 'content-type: application/octet-stream' --data-binary @"$TMP/hello.txt" "$B/api/files/upload?path=/tmp/tapkvm-e2e/hello.txt")" 400
check "list dir" sh -c "curl -sk -b $CJ '$B/api/files/list?path=/tmp/tapkvm-e2e' | jq -e '.entries[0].name == \"hello.txt\"'"
check "download matches" sh -c "curl -skf -b $CJ '$B/api/files/download?path=/tmp/tapkvm-e2e/hello.txt' | cmp - $TMP/hello.txt"
check "folder downloads as tar.gz" sh -c "curl -skf -b $CJ '$B/api/files/download?path=/tmp/tapkvm-e2e' | tar tz | grep -q hello.txt"
R=$(post /api/files/rename '{"from":"/tmp/tapkvm-e2e/hello.txt","to":"/tmp/tapkvm-e2e/renamed.txt"}')
expect_eq "rename" "$(echo "$R" | jq -r .path)" /tmp/tapkvm-e2e/renamed.txt
expect_eq "protected path refused" "$(post /api/files/delete '{"path":"/etc","recursive":true}' | jq -r '.error | test("refusing")')" true
R=$(post /api/files/delete '{"path":"/tmp/tapkvm-e2e","recursive":true}')
expect_eq "recursive delete" "$(echo "$R" | jq -c .)" "{}"
check "backup contains DB, config and certificate" sh -c "curl -skf -b $CJ $B/api/system/backup | tar tz > $TMP/bk.txt && grep -q var/lib/tapkvm/tapkvm.db $TMP/bk.txt && grep -q etc/tapkvm/config.toml $TMP/bk.txt && grep -q var/lib/tapkvm/cert.pem $TMP/bk.txt"
check "diagnostics bundle" sh -c "curl -skf -b $CJ $B/api/system/diagnostics | tar tz | grep -q events.txt"
check "full log download" sh -c "curl -skf -b $CJ $B/api/events/download | grep -q 'AUDIT admin'"

# ----------------------------------------------------------------------------
step "4b. operations: recovery code, sessions, backups, recording, metrics, alerts"
post /api/elevate/drop >/dev/null
check "elevation with a TOTP recovery code" sh -c "curl -sk -b $CJ -H '$J' -H 'x-csrf-token: $CSRF' -d '{\"code\":\"$RECOVERY\"}' $B/api/elevate | jq -e '.elevated_secs > 0'"
expect_eq "recovery code is single-use" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d "{\"code\":\"$RECOVERY\"}" "$B/api/elevate")" 401
check "sessions view lists this browser" sh -c "curl -sk -b $CJ $B/api/sessions | jq -e '.web | map(select(.current)) | length == 1'"
check "clock status reported" sh -c "curl -sk -b $CJ $B/api/status | jq -e '.clock.now > 0'"
post /api/files/mkdir '{"path":"/tmp/tapkvm-bk"}' >/dev/null
R=$(post /api/backup/schedule '{"schedule":"daily","dir":"/tmp/tapkvm-bk","keep":2}')
expect_eq "backup schedule saved" "$(echo "$R" | jq -r .schedule)" daily
for i in 1 2 3; do R=$(post /api/backup/run); sleep 1.1; done
check "scheduled backup written by netd" sh -c "echo '$R' | jq -e '.path | startswith(\"/tmp/tapkvm-bk/tapkvm-backup-\") and endswith(\".tar.gz\")'"
check "old backups rotated (keep 2)" sh -c "curl -sk -b $CJ '$B/api/files/list?path=/tmp/tapkvm-bk' | jq -e '[.entries[] | select(.name | startswith(\"tapkvm-backup-\"))] | length == 2'"
R=$(post /api/recording/start '{}')
expect_eq "recording started" "$(echo "$R" | jq -r .ok)" true
sleep 6
post /api/recording/stop >/dev/null; sleep 2
REC=$(get /api/recording | jq -r '.files[0].name')
check "recording file listed" test "$REC" != null
check "recording is Matroska (EBML header)" sh -c "curl -skf -b $CJ '$B/api/recording/download?name=$REC' | head -c 4 | od -An -tx1 | grep -q '1a 45 df a3'"
check "metrics with admin session" sh -c "curl -skf -b $CJ $B/metrics | grep -q '^tapkvm_up 1$'"
MT=$(post /api/metrics/token | jq -r .token)
check "metrics with scrape token" sh -c "curl -skf -H 'authorization: Bearer $MT' $B/metrics | grep -q '^tapkvm_input_state'"
expect_eq "metrics refuse anonymous" "$(curl -sk -o /dev/null -w '%{http_code}' "$B/metrics")" 401
post /api/alerts '{"webhook_url":"http://127.0.0.1:9/nothing-listens"}' >/dev/null
check "alert test runs curl and reports the failure" sh -c "curl -sk -b $CJ -H '$J' -H 'x-csrf-token: $CSRF' -d '{}' $B/api/alerts/test | jq -e '.results[0].channel == \"webhook\" and .results[0].ok == false'"
post /api/alerts '{"webhook_url":""}' >/dev/null
check "clock status (D40)" sh -c "curl -sk -b $CJ $B/api/clock | jq -e '.status.now_ms > 0 and (.https_sources | length) >= 1'"
check "clock sync refreshes NTP servers via netd" sh -c "curl -sk -b $CJ -H '$J' -H 'x-csrf-token: $CSRF' -d '{}' $B/api/clock/sync | jq -e '(.ntp | has(\"changed\") or has(\"error\")) and (.status.now_ms > 0)'"
expect_eq "clock set refused (NTP-synced host or no CAP_SYS_TIME in Docker)" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d "{\"client_time_ms\":$(date +%s%3N)}" "$B/api/clock/set")" 400

# ----------------------------------------------------------------------------
step "4c. Home Assistant: RTSP camera (ffmpeg) and status card (Mosquitto)"
HOST=${S%%:*}
R=$(post /api/ha '{"rtsp_enabled":true,"mqtt_enabled":true,"mqtt_host":"mosquitto","mqtt_port":1883,"mqtt_user":"tapkvm","mqtt_password":"e2e-mqtt-pw","allow_control":true}')
expect_eq "Home Assistant settings saved" "$(echo "$R" | jq -r .ok)" true
R=$(post /api/ha/logins '{"label":"Home Assistant"}')
HA_USER=$(echo "$R" | jq -r .username); HA_PW=$(echo "$R" | jq -r .password); HA_ID=$(echo "$R" | jq -r .id)
expect_eq "Home Assistant login created" "$HA_USER" home-assistant
URL="rtsp://$HA_USER:$HA_PW@$HOST:8554/stream"
for i in $(seq 1 20); do get /api/ha | jq -e '.rtsp_status.listening == 8554 and .mqtt_status.connected' >/dev/null && break; sleep 0.5; done
check "camera listening and MQTT connected" sh -c "curl -sk -b $CJ $B/api/ha | jq -e '.rtsp_status.listening == 8554 and .mqtt_status.connected'"
check "ffprobe sees H.264 video and Opus audio (Digest login)" sh -c \
  "ffprobe -v error -rtsp_transport tcp -show_entries stream=codec_name -of csv=p=0 '$URL' > $TMP/probe.txt && grep -qx h264 $TMP/probe.txt && grep -qx opus $TMP/probe.txt"
check "ffmpeg decodes 60 video frames" sh -c \
  "timeout 60 ffmpeg -nostdin -v error -rtsp_transport tcp -i '$URL' -map 0:v -frames:v 60 -f framemd5 - > $TMP/frames.txt && [ \$(grep -vc '^#' $TMP/frames.txt) -ge 60 ]"
check "ffmpeg over RTP/UDP (what phone players try first)" sh -c \
  "timeout 60 ffmpeg -nostdin -v error -rtsp_transport udp -i '$URL' -map 0:v -frames:v 30 -f framemd5 - > $TMP/udp.txt && [ \$(grep -vc '^#' $TMP/udp.txt) -ge 30 ]"
check "wrong RTSP password refused" sh -c "! timeout 20 ffprobe -v error -rtsp_transport tcp 'rtsp://$HA_USER:wrong@$HOST:8554/stream' 2>$TMP/wrong.txt && grep -q 401 $TMP/wrong.txt"
check "the RTSP login can't sign in to the web GUI" sh -c "[ \$(curl -sk -o /dev/null -w '%{http_code}' -H '$J' -d '{\"username\":\"$HA_USER\",\"password\":\"$HA_PW\"}' $B/api/login) = 401 ]"
M="-h mosquitto -u tapkvm -P e2e-mqtt-pw"
NODE=$(get /api/ha | jq -r .node_id)
check "discovery published (retained)" sh -c "mosquitto_sub $M -t 'homeassistant/#' -W 3 -v 2>/dev/null | grep -q '^homeassistant/sensor/$NODE/hdmi_input/config '"
check "recording switch offered (control allowed)" sh -c "mosquitto_sub $M -t 'homeassistant/switch/$NODE/recording/config' -C 1 -W 3 | jq -e '.command_topic == \"tapkvm/$NODE/recording/set\"'"
check "state JSON (retained)" sh -c "mosquitto_sub $M -t 'tapkvm/$NODE/state' -C 1 -W 3 | jq -e 'has(\"input\") and has(\"viewers\") and has(\"recording\")'"
check "availability online" sh -c "[ \"\$(mosquitto_sub $M -t 'tapkvm/$NODE/availability' -C 1 -W 3)\" = online ]"
mosquitto_pub $M -t "tapkvm/$NODE/rescan/press" -m PRESS
sleep 2
check "HDMI rescan from Home Assistant, audited as homeassistant" sh -c "curl -sk -b $CJ '$B/api/audit?limit=200' | jq -e 'map(select(.actor == \"homeassistant\" and .action == \"input.rescan\")) | length >= 1'"
mosquitto_pub $M -t "tapkvm/$NODE/recording/set" -m ON
sleep 3
check "recording switch ON starts a recording" sh -c "curl -sk -b $CJ $B/api/recording | jq -e '.status.active'"
mosquitto_pub $M -t "tapkvm/$NODE/recording/set" -m OFF
sleep 2
check "recording switch OFF stops it" sh -c "curl -sk -b $CJ $B/api/recording | jq -e '.status.active | not'"
check "wrong MQTT password is reported" sh -c "! mosquitto_pub -h mosquitto -u tapkvm -P nope -t x -m y 2>/dev/null"
expect_eq "revoke Home Assistant login" "$(code -X DELETE -H "x-csrf-token: $CSRF" "$B/api/ha/logins/$HA_ID")" 200
check "revoked login no longer works" sh -c "! timeout 20 ffprobe -v error -rtsp_transport tcp '$URL' 2>/dev/null"
post /api/ha '{"rtsp_enabled":false,"mqtt_enabled":false}' >/dev/null
sleep 2
check "camera port closed when turned off" sh -c "! timeout 5 bash -c 'exec 3<>/dev/tcp/$HOST/8554' 2>/dev/null"

# ----------------------------------------------------------------------------
step "5. admin CLI over the root-only control socket"
check "admin status (running)" sh -c "tapkvm-server admin status | grep -q 'server      running'"
check "admin user list" sh -c "tapkvm-server admin user list | grep -q e2e-tv"
check "admin totp reset" sh -c "tapkvm-server admin totp reset admin | grep -q '\"totp_enabled\":false'"
check "admin pair prints a code" sh -c "tapkvm-server admin --json pair e2e-tv | jq -e '.code | length == 6'"
check "admin audit verify" sh -c "tapkvm-server admin audit verify | grep -q VERIFIED"
check "admin flush (verified write)" sh -c "tapkvm-server admin flush | grep -qE 'flushed and verified|unchanged'"
check "offline edit refused while server runs" sh -c "! tapkvm-server admin --offline user list"

# ----------------------------------------------------------------------------
step "6. three concurrent native clients (40 s, faults injected)"
pids=()
for i in 1 2 3; do
  (
    export TAPKVM_CLIENT_CONFIG=$TMP/client$i.toml
    tapkvm-client add "$S" --user e2e-tv --password "$VPW" --trust --device-name "e2e-client-$i" >/dev/null 2>&1 &&
    tapkvm-client record --duration 40 --summary-json --quiet > "$TMP/sum$i.json" 2>"$TMP/err$i.txt"
  ) &
  pids+=($!)
done
sleep 8
LEVEL=$(get /api/status | jq .quality.level)
VIEWERS=$(get /api/status | jq .viewers)
expect_eq "3 viewers connected" "$VIEWERS" 3
[ "$LEVEL" -ge 1 ] && ok "quality stepped down for 3 viewers on a 10 Mbit/s uplink (level $LEVEL)" || bad "quality adapts" "level $LEVEL"
for p in "${pids[@]}"; do wait "$p"; done
for i in 1 2 3; do
  f=$TMP/sum$i.json
  if ! jq -e . "$f" >/dev/null 2>&1; then bad "client $i summary" "$(cat "$TMP/err$i.txt")"; continue; fi
  check "client $i received video (>300 frames)" jq -e '.video_frames > 300' "$f"
  check "client $i received audio" jq -e '.audio_packets > 200' "$f"
  # Timing-independent: a "lost" followed later by "locked" (the 40 s window may end inside the next drop).
  check "client $i saw HDMI loss and recovery" jq -e '(.input_states | index("lost")) as $i | $i != null and (.input_states[$i:] | index("locked")) != null' "$f"
  check "client $i saw audio unplug and replug" jq -e '(.audio_states | index("unavailable")) != null and (.audio_states | index("active")) != null' "$f"
  check "client $i stayed connected" jq -e '.disconnects == 0 and .fatal == null' "$f"
done
sleep 4
LEVEL2=$(get /api/status | jq .quality.level)
echo "     (quality level after viewers left: $LEVEL2)"

# ----------------------------------------------------------------------------
step "7. audit trail"
R=$(get /api/audit/verify)
check "hash chain verified" sh -c "echo '$R' | jq -e .ok"
for a in login.web elevate totp.enable totp.recovery_code ssh.key.add file.upload backup.download backup.schedule backup.run recording.start metrics.token.create linux.user.create totp.reset ha.change ha.login.create ha.login.revoke; do
  check "audited: $a" sh -c "curl -sk -b $CJ '$B/api/audit?limit=1000' | jq -e 'map(.action) | index(\"$a\") != null'"
done

printf '\n\033[1m%d passed, %d failed\033[0m\n' "$PASS" "$FAIL"
rm -rf "$TMP"
[ "$FAIL" -eq 0 ]
