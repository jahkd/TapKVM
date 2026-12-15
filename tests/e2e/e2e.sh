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
#   4d. newer features (D53–D67): cipher order, groups and least privilege,
#      unencrypted video, crawler blocking, the settings CLI, Remote Desktop,
#      the web terminal (a real shell), kernel modules, security checks, shares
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

# A connection-level failure (reset, empty reply, TLS) is printed, never silent.
c()   { curl -sk -b "$CJ" -c "$CJ" "$@"; local e=$?; [ $e = 0 ] || echo "  (curl exit $e: ${*: -1})" >&2; return $e; }
get() { c "$B$1"; }
post() { c -H "$J" -H "x-csrf-token: $CSRF" -d "${2:-{\}}" "$B$1"; }
code() { c -o /dev/null -w '%{http_code}' "$@"; }

# Elevate with a fresh TOTP code. Replay protection rejects codes from a step
# that was already used, and wrong codes count against a per-user
# limit (5 / 10 min), so wait for an unused 30 s step instead of retrying.
# The used step is kept in a file: `check` runs its command in a subshell,
# where a variable set here would be lost before the next call.
USED_STEP_FILE=$TMP/totp-used-step
echo 0 > "$USED_STEP_FILE"
elevate_totp() {
  local r
  while [ $(( $(date +%s) / 30 )) -le "$(cat "$USED_STEP_FILE")" ]; do sleep 1; done
  sleep 1 # clear of the step boundary
  r=$(post /api/elevate "{\"code\":\"$(oathtool --totp -b "$SECRET")\"}")
  echo $(( $(date +%s) / 30 )) > "$USED_STEP_FILE"
  [ "$(echo "$r" | jq -r .elevated_secs)" = 1200 ] && return 0
  echo "$r"; return 1
}

ADMIN_PW=$(sed -n 's/^password=//p' /var/lib/tapkvm/admin-credentials.txt)
# The first admin account has a random name (D83).
ADMIN=$(sed -n 's/^username=//p' /var/lib/tapkvm/admin-credentials.txt)
[ -n "$ADMIN_PW" ] && [ -n "$ADMIN" ] || { echo "no admin credentials found"; exit 1; }

# ----------------------------------------------------------------------------
step "1. public API and login"
check "GET /api/info" sh -c "curl -skf $B/api/info | jq -e '.protocol == 1'"
expect_eq "wrong password -> 401" "$(code -H "$J" -d "{\"username\":\"$ADMIN\",\"password\":\"wrong-password\"}" "$B/api/login")" 401
R=$(c -H "$J" -d "{\"username\":\"$ADMIN\",\"password\":\"$ADMIN_PW\"}" "$B/api/login")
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
# D135, D142: a password containing the user name, or a common one, is asked
# about first (409, accepted risk password.weak); too short stays refused.
expect_eq "password with the user name asks first" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"username":"admin2","role":"admin","password":"admin2-password"}' "$B/api/users")" 409
expect_eq "common password asks first" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"username":"admin2","role":"admin","password":"Password123"}' "$B/api/users")" 409
expect_eq "a 7-character password is refused even when the risk is accepted" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"username":"admin2","role":"admin","password":"abc-123","risk_ack":"password.weak"}' "$B/api/users")" 400
R=$(post /api/users '{"username":"admin2","role":"admin","password":"second-admin-pw-7"}')
expect_eq "admin created while elevated" "$(echo "$R" | jq -r .role)" admin

SECRET=$(post /api/me/totp/setup | jq -r .secret)
R=$(post /api/me/totp/enable "{\"code\":\"$(oathtool --totp -b "$SECRET")\"}")
echo $(( $(date +%s) / 30 )) > "$USED_STEP_FILE"
expect_eq "10 recovery codes issued with TOTP" "$(echo "$R" | jq '.recovery_codes | length')" 10
RECOVERY=$(echo "$R" | jq -r '.recovery_codes[0]')
expect_eq "TOTP enabled" "$(echo "$R" | jq -r .ok)" true
R=$(curl -sk -H "$J" -d "{\"username\":\"$ADMIN\",\"password\":\"$ADMIN_PW\"}" "$B/api/login")
expect_eq "login now requires TOTP" "$(echo "$R" | jq -r .code)" totp_required
# Next 30 s step: the current one was consumed by enrolment (replay protection).
NEXT=$(oathtool --totp -b -N "now + 30 seconds" "$SECRET")
R=$(c -H "$J" -d "{\"username\":\"$ADMIN\",\"password\":\"$ADMIN_PW\",\"totp\":\"$NEXT\"}" "$B/api/login")
echo $(( $(date +%s) / 30 + 1 )) > "$USED_STEP_FILE"
CSRF=$(echo "$R" | jq -r .csrf)
[ "$CSRF" != null ] && ok "login with TOTP" || bad "login with TOTP" "$R"
R=$(post /api/elevate "{\"code\":\"$NEXT\"}")
expect_eq "replayed TOTP code rejected" "$(echo "$R" | jq -r .code)" totp_invalid
R=$(post /api/me/totp/disable '{"code":"000000"}')
expect_eq "turning TOTP off needs elevation" "$(echo "$R" | jq -r .code)" elevation_required

# Tests never reach the network: the test box asks no GitHub repository for
# updates or client builds (it did, from its daily update check).
expect_eq "the test box asks GitHub nothing (no repository)" "$(get /api/update | jq -r .github.repo)" ""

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
step "3b. admin page: background polls, saved changes (portal audit, part A)"
# P-A1: the page's own polls (X-TapKVM-Background: 1) are not activity, so the idle time keeps growing.
BGH="X-TapKVM-Background: 1"
idle_now() { c -H "$BGH" "$B/api/sessions" | jq '[.web[] | select(.current)][0].idle_secs'; }
c -H "$BGH" "$B/api/status" >/dev/null
I1=$(idle_now)
sleep 3
c -H "$BGH" "$B/api/status" >/dev/null
I2=$(idle_now)
[ "$I2" -gt "$I1" ] 2>/dev/null && ok "background polls don't reset the idle time ($I1 s, then $I2 s)" || bad "idle time across background polls" "$I1 then $I2"
get /api/session >/dev/null
expect_eq "a real request resets it" "$(c "$B/api/sessions" | jq '[.web[] | select(.current)][0].idle_secs')" 0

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
# D111: passwordless sudo must be what sudo itself does (asked as the user).
R=$(post /api/linux-users/sudo '{"name":"e2euser","nopasswd":true}')
expect_eq "passwordless sudo on, confirmed by sudo" "$(echo "$R" | jq -c "{nopasswd, checked}")" '{"nopasswd":true,"checked":"sudo"}'
R=$(post /api/linux-users/sudo '{"name":"e2euser","nopasswd":false}')
expect_eq "passwordless sudo off, confirmed by sudo" "$(echo "$R" | jq -c "{nopasswd, checked}")" '{"nopasswd":false,"checked":"sudo"}'
R=$(post /api/linux-users/delete '{"name":"e2euser","remove_home":true}')
check "Linux user deleted" sh -c "curl -sk -b $CJ $B/api/ssh/users | jq -e '.users | map(.name) | index(\"e2euser\") == null'"
# P-B14: the keys of a deleted user are an error, never the old list.
check "keys of a deleted Linux user are refused" sh -c "! curl -skf -b $CJ '$B/api/ssh/keys?user=e2euser' >/dev/null"

echo "hello from e2e $(date)" > "$TMP/hello.txt"
R=$(post /api/files/mkdir '{"path":"/tmp/tapkvm-e2e"}')
expect_eq "mkdir" "$(echo "$R" | jq -r .path)" /tmp/tapkvm-e2e
R=$(c -H "x-csrf-token: $CSRF" -H 'content-type: application/octet-stream' --data-binary @"$TMP/hello.txt" "$B/api/files/upload?path=/tmp/tapkvm-e2e/hello.txt")
expect_eq "upload" "$(echo "$R" | jq -r .size)" "$(stat -c %s "$TMP/hello.txt")"
expect_eq "upload refuses to overwrite" "$(code -H "x-csrf-token: $CSRF" -H 'content-type: application/octet-stream' --data-binary @"$TMP/hello.txt" "$B/api/files/upload?path=/tmp/tapkvm-e2e/hello.txt")" 400
check "list dir" sh -c "curl -sk -b $CJ '$B/api/files/list?path=/tmp/tapkvm-e2e' | jq -e '.entries[0].name == \"hello.txt\"'"
check "download matches" sh -c "curl -skf -b $CJ '$B/api/files/download?path=/tmp/tapkvm-e2e/hello.txt' | cmp - $TMP/hello.txt"
check "folder downloads as tar.gz" sh -c "curl -skf -b $CJ '$B/api/files/download?path=/tmp/tapkvm-e2e' | tar tz | grep -q hello.txt"
# Item 9: the viewer answers byte ranges through the real root helper
head -c 3145728 /dev/urandom > "$TMP/big.log"
c -o /dev/null -H "x-csrf-token: $CSRF" -H 'content-type: application/octet-stream' --data-binary @"$TMP/big.log" "$B/api/files/upload?path=/tmp/tapkvm-e2e/big.log"
V="$B/api/files/view?path=/tmp/tapkvm-e2e/big.log"
expect_eq "view: a range is 206" "$(code -r 2-4 "$V")" 206
check "view: content-range of the range" sh -c "curl -sk -b $CJ -r 2-4 -D - -o /dev/null '$V' | tr -d '\r' | grep -qi '^content-range: bytes 2-4/3145728$'"
check "view: the range's bytes" bash -c "curl -sk -b $CJ -r 2-4 '$V' | cmp - <(head -c 5 $TMP/big.log | tail -c 3)"
check "view: a range near the end (seek)" bash -c "curl -sk -b $CJ -r 3145000- '$V' | cmp - <(tail -c 728 $TMP/big.log)"
expect_eq "view: past the end is 416" "$(code -r 99999999- "$V")" 416
printf '<script>alert(1)</script>' > "$TMP/x.html"
c -o /dev/null -H "x-csrf-token: $CSRF" -H 'content-type: application/octet-stream' --data-binary @"$TMP/x.html" "$B/api/files/upload?path=/tmp/tapkvm-e2e/x.html"
HV=$(c -D - -o /dev/null "$B/api/files/view?path=/tmp/tapkvm-e2e/x.html" | tr -d '\r')
check "view: a web page only as text" sh -c "echo '$HV' | grep -qi '^content-type: text/plain'"
check "view: never sniffed" sh -c "echo '$HV' | grep -qi '^x-content-type-options: nosniff'"
for bad in "/tmp/tapkvm-e2e/../../etc/passwd" "/tmp/%2e%2e/etc/passwd" "/var/lib/tapkvm/tapkvm.db"; do
  check "view: refused $bad" sh -c "[ \$(curl -sk -o /dev/null -w '%{http_code}' -b $CJ '$B/api/files/view?path=$bad') -ge 400 ]"
done
R=$(post /api/files/rename '{"from":"/tmp/tapkvm-e2e/hello.txt","to":"/tmp/tapkvm-e2e/renamed.txt"}')
expect_eq "rename" "$(echo "$R" | jq -r .path)" /tmp/tapkvm-e2e/renamed.txt
expect_eq "protected path refused" "$(post /api/files/delete '{"path":"/etc","recursive":true}' | jq -r '.error | test("refusing")')" true
R=$(post /api/files/delete '{"path":"/tmp/tapkvm-e2e","recursive":true}')
expect_eq "recursive delete" "$(echo "$R" | jq -c .)" "{}"
# P-C1: the bundle needs elevation; the page asks for the code before the download.
post /api/elevate/drop >/dev/null
expect_eq "diagnostics: not elevated -> elevation_required" "$(get /api/system/diagnostics | jq -r .code)" elevation_required
check "elevated again for the diagnostics bundle" elevate_totp
check "diagnostics: elevated -> 200 and a gzip file" sh -c "[ \"\$(curl -sk -b $CJ -o $TMP/diag.tgz -w '%{http_code}' $B/api/system/diagnostics)\" = 200 ] && gzip -t $TMP/diag.tgz"
check "diagnostics bundle" sh -c "curl -skf -b $CJ $B/api/system/diagnostics | tar tz | grep -q events.txt"
check "diagnostics bundle: the hardware inventory is in it (D122)" sh -c "curl -skf -b $CJ $B/api/system/diagnostics | tar xzO ./hardware.json | jq -e '(.interfaces | type) == \"array\" and (.memory_modules | type) == \"array\" and .ids_shown == true'"
check "full log download" sh -c "curl -skf -b $CJ $B/api/events/download | grep -q 'AUDIT '$ADMIN"

# GA5 (portal audit): what the Clients page saves reads back the same, and is saved to disk.
[ "$(get /api/ssh/users | jq -r .code)" = elevation_required ] && elevate_totp >/dev/null
GID=$(post /api/groups '{"name":"e2e shift","description":"first","perms":["dashboard.view"]}' | jq -r .id)
post "/api/groups/$GID" '{"name":"e2e late shift","description":"after 22:00","perms":["dashboard.view","logs.view"]}' >/dev/null
expect_eq "group rename reads back" "$(get /api/perms | jq -c --argjson g "$GID" '.groups[] | select(.id == $g) | {name, description, perms: (.perms | sort)}')" \
  '{"name":"e2e late shift","description":"after 22:00","perms":["dashboard.view","logs.view"]}'
post "/api/devices/$DEV_ID/rename" '{"name":"e2e lobby tv"}' >/dev/null
expect_eq "device rename reads back" "$(get /api/devices | jq -r --argjson d "$DEV_ID" '.[] | select(.id == $d) | .name')" "e2e lobby tv"
TV_ID=$(get /api/users | jq '.[] | select(.username == "e2e-tv") | .id')
post "/api/users/$TV_ID" "{\"groups\":[1,$GID],\"perms\":[\"audit.view\"]}" >/dev/null
expect_eq "user access reads back" "$(get /api/users | jq -c --argjson u "$TV_ID" '.[] | select(.id == $u) | {groups, direct_perms}')" \
  "{\"groups\":[1,$GID],\"direct_perms\":[\"audit.view\"]}"
expect_eq "saved to disk" "$(post /api/system/flush | jq -r 'if type == "object" then has("Written") else . == "Unchanged" end')" true
# Back as it was: later steps sign in as e2e-tv (a viewer).
post "/api/users/$TV_ID" '{"groups":[1],"perms":[]}' >/dev/null
expect_eq "user access restored" "$(get /api/users | jq -c --argjson u "$TV_ID" '.[] | select(.id == $u) | {groups, direct_perms}')" '{"groups":[1],"direct_perms":[]}'
expect_eq "group deleted" "$(c -o /dev/null -w '%{http_code}' -X DELETE -H "x-csrf-token: $CSRF" "$B/api/groups/$GID")" 200

# ----------------------------------------------------------------------------
step "4b. operations: recovery code, sessions, backups, recording, metrics, alerts"
post /api/elevate/drop >/dev/null
check "elevation with a TOTP recovery code" sh -c "curl -sk -b $CJ -H '$J' -H 'x-csrf-token: $CSRF' -d '{\"code\":\"$RECOVERY\"}' $B/api/elevate | jq -e '.elevated_secs > 0'"
expect_eq "recovery code is single-use" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d "{\"code\":\"$RECOVERY\"}" "$B/api/elevate")" 401
check "sessions view lists this browser" sh -c "curl -sk -b $CJ $B/api/sessions | jq -e '.web | map(select(.current)) | length == 1'"
check "clock status reported" sh -c "curl -sk -b $CJ $B/api/status | jq -e '.clock.now > 0'"
# D97: backups go to a folder inside a storage location (this device's here);
# the server creates the sub-folder.
BK="$(get /api/storage/locations | jq -r '.locations[] | select(.id == "internal") | .path')/e2e-backups"
R=$(post /api/backup/schedule "{\"schedule\":\"daily\",\"dir\":\"$BK\",\"keep\":2}")
expect_eq "backup schedule saved" "$(echo "$R" | jq -r .schedule)" daily
for i in 1 2 3; do R=$(post /api/backup/run); sleep 1.1; done
check "scheduled backup written by netd, encrypted (D107)" sh -c "echo '$R' | jq -e '.path | startswith(\"$BK/tapkvm-backup-\") and endswith(\"-scheduled.tapkvmbak\")'"
# The file manager can't open TapKVM's own data folder, where "This device" storage
# lives; the run's own report says what rotation removed (third run, keep 2).
check "old backups rotated (keep 2)" sh -c "echo '$R' | jq -e '.removed | length == 1'"
# A backup made by hand, in the background; listed, never rotated.
post /api/backups '{}' >/dev/null
for i in $(seq 1 60); do get /api/backups | jq -e '.running == null and (.backups | map(select(.kind == "manual")) | length == 1)' >/dev/null && break; sleep 1; done
check "manual backup listed, encrypted" sh -c "curl -sk -b $CJ $B/api/backups | jq -e '(.backups | length == 3) and (.backups | all(.encrypted)) and .cipher == \"AES-256-GCM\"'"
MB=$(get /api/backups | jq -r '.backups[] | select(.kind == "manual") | .name')
curl -skf -b "$CJ" "$B/api/backups/download?name=$MB" -o "$TMP/manual.tapkvmbak"
check "downloaded backup is encrypted (no readable database or key inside)" sh -c "head -c 8 $TMP/manual.tapkvmbak | grep -q TKVBAK01 && ! grep -aq 'SQLite format' $TMP/manual.tapkvmbak && ! grep -aq 'PRIVATE KEY' $TMP/manual.tapkvmbak"
expect_eq "recovery passphrase too short" "$(post /api/backups/recovery '{"passphrase":"short"}' | jq -r '.error | test("12 characters")')" true
post /api/backups/recovery '{"passphrase":"e2e recovery passphrase"}' >/dev/null
check "recovery passphrase set" sh -c "curl -sk -b $CJ $B/api/backups | jq -e '.recovery_set == true'"
check "never a path as a name" sh -c "curl -sk -b $CJ -H '$J' -H 'x-csrf-token: $CSRF' -d '{\"name\":\"../../../etc/shadow\"}' $B/api/backups/delete | jq -e '.error'"
# D108: a restore is checked first, with nothing changed. The apply step
# (service stop, swap, start, roll back) needs systemd: tested on a device.
R=$(post /api/backups/restore "{\"name\":\"$MB\"}")
check "restore from the list is checked first (token and report)" sh -c "echo '$R' | jq -e '(.token | length == 32) and .report.encrypted == true and .report.version != null and (.report.entries > 3) and (.default_identity | IN(\"keep\", \"backup\"))'"
R=$(c -H "x-csrf-token: $CSRF" -H 'content-type: application/octet-stream' --data-binary @"$TMP/manual.tapkvmbak" "$B/api/system/restore")
check "an uploaded backup is checked the same way" sh -c "echo '$R' | jq -e '(.token | length == 32) and .report.encrypted == true and (.report.linux_accounts | type == \"array\")'"
printf 'not a backup at all' > "$TMP/junk.tapkvmbak"
c -H "x-csrf-token: $CSRF" -H 'content-type: application/octet-stream' --data-binary @"$TMP/junk.tapkvmbak" "$B/api/system/restore" > "$TMP/junk.json"
check "a damaged file is refused before anything changes" jq -e '.error and (.token == null)' "$TMP/junk.json"
check "nothing was applied by checking" sh -c "curl -sk -b $CJ $B/api/session | jq -e '.user'"
expect_eq "apply needs a known identity" "$(post /api/backups/restore/apply '{"token":"x","identity":"all"}' | jq -r '.error | test("identity")')" true
post /api/backups/delete "{\"name\":\"$MB\"}" >/dev/null
check "manual backup deleted" sh -c "curl -sk -b $CJ $B/api/backups | jq -e '.backups | map(select(.kind == \"manual\")) | length == 0'"
# D112: the downloaded backup goes back into the list, restores from there,
# and the same file or a non-backup is refused.
c -H "x-csrf-token: $CSRF" -H 'content-type: application/octet-stream' --data-binary @"$TMP/manual.tapkvmbak" "$B/api/backups/upload" > "$TMP/up.json"
check "a downloaded backup is added back to the list" jq -e '.kind == "uploaded" and (.name | endswith("-uploaded.tapkvmbak"))' "$TMP/up.json"
UB=$(jq -r .name "$TMP/up.json")
check "listed as uploaded, encrypted, opens on this device" sh -c "curl -sk -b $CJ $B/api/backups | jq -e '.backups[] | select(.name == \"$UB\") | .kind == \"uploaded\" and .encrypted and .this_device'"
check "the uploaded file is the downloaded one, byte for byte" sh -c "curl -skf -b $CJ '$B/api/backups/download?name=$UB' | cmp - $TMP/manual.tapkvmbak"
R=$(post /api/backups/restore "{\"name\":\"$UB\"}")
check "a restore can be prepared from the uploaded backup" sh -c "echo '$R' | jq -e '(.token | length == 32) and .report.encrypted == true'"
c -H "x-csrf-token: $CSRF" -H 'content-type: application/octet-stream' --data-binary @"$TMP/manual.tapkvmbak" "$B/api/backups/upload" > "$TMP/up2.json"
check "the same backup twice is refused" jq -e '.error | test("already in the list")' "$TMP/up2.json"
c -H "x-csrf-token: $CSRF" -H 'content-type: application/octet-stream' --data-binary @"$TMP/junk.tapkvmbak" "$B/api/backups/upload" > "$TMP/up3.json"
check "a file that is not a backup is refused" jq -e '.error | test("not an encrypted TapKVM backup")' "$TMP/up3.json"
check "nothing else was added" sh -c "curl -sk -b $CJ $B/api/backups | jq -e '.backups | map(select(.kind == \"uploaded\")) | length == 1'"
post /api/backups/delete "{\"name\":\"$UB\"}" >/dev/null
R=$(post /api/recording/start '{}')
expect_eq "recording started" "$(echo "$R" | jq -r .ok)" true
sleep 6
post /api/recording/stop >/dev/null; sleep 2
REC=$(get /api/recording | jq -r '.files[0].name')
check "recording file listed" test "$REC" != null
check "recording is Matroska (EBML header)" sh -c "curl -skf -b $CJ '$B/api/recording/download?name=$REC' | head -c 4 | od -An -tx1 | grep -q '1a 45 df a3'"
check "recording view: a range of it (item 9)" sh -c "curl -skf -b $CJ -r 0-3 '$B/api/recording/view?name=$REC' | od -An -tx1 | grep -q '1a 45 df a3'"

# ----------------------------------------------------------------------------
step "4e. accepted risks (D142; the server runs with --simulate-disk-wear)"
WEAR=/var/lib/tapkvm/storage/e2e-sd
R=$(c -w '\n%{http_code}' -H "$J" -H "x-csrf-token: $CSRF" -d "{\"dir\":\"$WEAR\"}" "$B/api/recording/start")
expect_eq "a recording folder on a disk that wears asks first" "$(echo "$R" | tail -1)" 409
expect_eq "the question names the risk" "$(echo "$R" | head -1 | jq -r .risk)" recording.wear
expect_eq "the question says why" "$(echo "$R" | head -1 | jq -r '.reason | test("wear")')" true
check "no folder made before the answer" sh -c "curl -sk -b $CJ '$B/api/files/list?path=/var/lib/tapkvm/storage' | jq -e '[.entries[]?.name] | index(\"e2e-sd\") == null'"
expect_eq "accepted: recording" "$(post /api/recording/start "{\"dir\":\"$WEAR\",\"risk_ack\":\"recording.wear\"}" | jq -r .ok)" true
sleep 2; post /api/recording/stop >/dev/null; sleep 2
expect_eq "the same folder doesn't ask again" "$(post /api/recording/start "{\"dir\":\"$WEAR\"}" | jq -r .ok)" true
sleep 1; post /api/recording/stop >/dev/null; sleep 2
check "listed as accepted" sh -c "curl -sk -b $CJ $B/api/risk | jq -e '.accepted | map(select(.code == \"recording.wear\" and .target == \"$WEAR\")) | length == 1'"
post /api/risk/reset "{\"code\":\"recording.wear\",\"target\":\"$WEAR\"}" >/dev/null
expect_eq "after a reset it asks again" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d "{\"dir\":\"$WEAR\"}" "$B/api/recording/start")" 409
# Back to memory for the later steps (no question there).
RAMDIR=$(get /api/recording | jq -r .ram_dir)
expect_eq "recordings in memory need no question" "$(post /api/recording/start "{\"dir\":\"$RAMDIR\"}" | jq -r .ok)" true
sleep 1; post /api/recording/stop >/dev/null; sleep 1
expect_eq "a weak password asks first" "$(post /api/users '{"username":"weakpw","role":"viewer","password":"password123"}' | jq -r .risk)" password.weak
expect_eq "accepted: the user is created" "$(post /api/users '{"username":"weakpw","role":"viewer","password":"password123","risk_ack":"password.weak"}' | jq -r .username)" weakpw
check "the weak password signs in" sh -c "curl -sk -H '$J' -d '{\"username\":\"weakpw\",\"password\":\"password123\",\"device\":{\"name\":\"e2e\",\"platform\":\"linux\"}}' $B/api/login | jq -e '.token | length > 10'"
check "risk.accepted and risk.reset in the audit trail" sh -c "curl -skf -b $CJ $B/api/events/download | grep -q 'risk.accepted' && curl -skf -b $CJ $B/api/events/download | grep -q 'risk.reset'"
check "metrics with admin session" sh -c "curl -skf -b $CJ $B/metrics | grep -q '^tapkvm_up 1$'"
MT=$(post /api/metrics/token | jq -r .token)
check "metrics with scrape token" sh -c "curl -skf -H 'authorization: Bearer $MT' $B/metrics | grep -q '^tapkvm_input_state'"
expect_eq "metrics refuse anonymous" "$(curl -sk -o /dev/null -w '%{http_code}' "$B/metrics")" 401
expect_eq "alerts: a clear-text webhook asks first (item 13)" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"webhook_url":"http://127.0.0.1:9/nothing-listens"}' "$B/api/alerts")" 409
post /api/alerts '{"webhook_url":"http://127.0.0.1:9/nothing-listens","risk_ack":"forward.cleartext"}' >/dev/null
check "alert test runs curl and reports the failure" sh -c "curl -sk -b $CJ -H '$J' -H 'x-csrf-token: $CSRF' -d '{}' $B/api/alerts/test | jq -e '.results[0].channel == \"webhook\" and .results[0].ok == false'"
post /api/alerts '{"webhook_url":""}' >/dev/null
# Item 13: recipients once however often the form is saved; the SMTP password never comes back; the explicit clear removes it.
post /api/alerts '{"smtp_url":"smtps://mail.example:465","email_to":"a@x.org, A@x.org, b@x.org","smtp_password":"e2e-smtp-pw"}' >/dev/null
post /api/alerts '{"smtp_url":"smtps://mail.example:465","email_to":"a@x.org, A@x.org, b@x.org","smtp_password":""}' >/dev/null
check "alerts: recipients stored once, password kept and hidden" sh -c "curl -sk -b $CJ $B/api/alerts | jq -e '.email_to == \"a@x.org, b@x.org\" and .smtp_password_set'"
expect_eq "alerts: no_secret (SMTP password not in GET)" "$(get /api/alerts | grep -c e2e-smtp-pw)" 0
post /api/alerts '{"clear_smtp_password":true,"smtp_url":"","email_to":""}' >/dev/null
check "alerts: saved SMTP password removed" sh -c "curl -sk -b $CJ $B/api/alerts | jq -e '.smtp_password_set | not'"
check "clock status (D40)" sh -c "curl -sk -b $CJ $B/api/clock | jq -e '.status.now_ms > 0 and (.https_sources | length) >= 1'"
check "clock sync refreshes NTP servers via netd" sh -c "curl -sk -b $CJ -H '$J' -H 'x-csrf-token: $CSRF' -d '{}' $B/api/clock/sync | jq -e '(.ntp | has(\"changed\") or has(\"error\")) and (.status.now_ms > 0)'"
check "clock lists have no repeats" sh -c "curl -sk -b $CJ $B/api/clock | jq -e '(.ntp_servers | map(ascii_downcase) | length == (unique | length)) and (.https_sources | map(ascii_downcase | rtrimstr(\"/\")) | length == (unique | length))'"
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
# Item 13: saving again without a password keeps it; it never comes back; the camera port is served while it is on.
post /api/ha '{"mqtt_enabled":true,"mqtt_host":"mosquitto","mqtt_password":""}' >/dev/null
post /api/ha '{"mqtt_enabled":true,"mqtt_host":"mosquitto","mqtt_password":""}' >/dev/null
for i in $(seq 1 20); do get /api/ha | jq -e '.mqtt_status.connected' >/dev/null && break; sleep 0.5; done   # reconnects after a save
check "HA: MQTT password kept after saving twice" sh -c "curl -sk -b $CJ $B/api/ha | jq -e '.mqtt_password_set and .mqtt_host == \"mosquitto\"'"
expect_eq "HA: no_secret (MQTT password not in GET)" "$(get /api/ha | grep -c e2e-mqtt-pw)" 0
check "HA: the firewall serves the camera port while it is on" sh -c "curl -sk -b $CJ $B/api/firewall | jq -e '.auto | map(select(.port == 8554)) | length == 1'"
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
post /api/ha '{"rtsp_enabled":false,"mqtt_enabled":false,"clear_mqtt_password":true}' >/dev/null
check "HA: saved MQTT password removed" sh -c "curl -sk -b $CJ $B/api/ha | jq -e '.mqtt_password_set | not'"
check "HA: the camera port is no longer served" sh -c "curl -sk -b $CJ $B/api/firewall | jq -e '.auto | map(select(.port == 8554)) | length == 0'"
sleep 2
check "camera port closed when turned off" sh -c "! timeout 5 bash -c 'exec 3<>/dev/tcp/$HOST/8554' 2>/dev/null"
check "MQTT off: the connection ends (availability goes offline)" sh -c "[ \"\$(mosquitto_sub $M -t 'tapkvm/$NODE/availability' -C 1 -W 3)\" = offline ]"
check "MQTT off: status says disconnected" sh -c "curl -sk -b $CJ $B/api/ha | jq -e '.mqtt_status.connected | not'"

# ----------------------------------------------------------------------------
step "4d. newer features: ciphers, groups, plain video, crawlers, settings CLI, RDP, terminal, modules, checks"
# Still elevated from 4b when the suite runs in order; elevate again only if that ran out.
[ "$(get /api/ssh/users | jq -r .code)" = elevation_required ] && elevate_totp >/dev/null
check "elevated for the settings below" sh -c "curl -sk -b $CJ $B/api/ssh/users | jq -e '.users | length > 0'"
HOST=${S%:*}

# D59: stream cipher order
check "cipher order is readable" sh -c "curl -sk -b $CJ $B/api/tls/ciphers | jq -e '.order and (.choices | length >= 3) and (.aes_hardware | type == \"boolean\")'"
post /api/tls/ciphers '{"order":"chacha"}' >/dev/null
expect_eq "cipher order now chacha" "$(get /api/tls/ciphers | jq -r .order)" chacha
check "ChaCha20 is negotiated first" sh -c "echo | openssl s_client -connect $S -tls1_3 2>/dev/null | grep -q CHACHA20"
expect_eq "unknown cipher order refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"order":"none"}' "$B/api/tls/ciphers")" 400
post /api/tls/ciphers '{"order":"auto"}' >/dev/null

# D49/D60: groups, least privilege, no escalation
check "eight built-in groups" sh -c "curl -sk -b $CJ $B/api/perms | jq -e '[.groups[] | select(.id < 100)] | length == 8'"
check "27 permissions in the catalogue" sh -c "curl -sk -b $CJ $B/api/perms | jq -e '.perms | length == 27'"
OPID=$(post /api/users '{"username":"e2e-op","password":"op-pass-for-e2e-9","role":"viewer"}' | jq -r .id)
expect_eq "operator group assigned" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"groups":[2]}' "$B/api/users/$OPID")" 200
OPJ=$TMP/op-cookies
OPCSRF=$(curl -sk -c "$OPJ" -H "$J" -d '{"username":"e2e-op","password":"op-pass-for-e2e-9"}' "$B/api/login" | jq -r .csrf)
[ -n "$OPCSRF" ] && [ "$OPCSRF" != null ] && ok "operator signs in to the admin page" || bad "operator sign-in"
op() { curl -sk -b "$OPJ" -o /dev/null -w '%{http_code}' -H "$J" -H "x-csrf-token: $OPCSRF" "$@"; }
expect_eq "operator can't make themself administrator" "$(op -d '{"groups":[4]}' "$B/api/users/$OPID")" 403
expect_eq "operator can't list users" "$(op "$B/api/users")" 403
expect_eq "operator can't read the audit trail" "$(op "$B/api/audit")" 403
expect_eq "operator can't change security settings" "$(op -d '{"order":"aes"}' "$B/api/tls/ciphers")" 403
expect_eq "operator sees the dashboard" "$(op "$B/api/status")" 200

# D62: unencrypted LAN video is off by default and shows as a failed check while on
expect_eq "plain video off by default" "$(get /api/stream/plain | jq -r .enabled)" false
post /api/stream/plain '{"enabled":true}' >/dev/null
expect_eq "check fails while plain video is on" "$(get /api/compliance | jq -r '.checks[] | select(.id=="stream_encrypted") | .status')" fail
post /api/stream/plain '{"enabled":false}' >/dev/null
expect_eq "check passes again" "$(get /api/compliance | jq -r '.checks[] | select(.id=="stream_encrypted") | .status')" pass

# D63: crawlers, AI agents and archives
expect_eq "AI crawler refused" "$(curl -sk -o /dev/null -w '%{http_code}' -A 'Mozilla/5.0 (compatible; GPTBot/1.2)' "$B/")" 403
expect_eq "normal browser served" "$(curl -sk -o /dev/null -w '%{http_code}' -A 'Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0' "$B/")" 200
check "robots.txt disallows everything" sh -c "curl -sk $B/robots.txt | grep -q '^Disallow: /$'"
check "noindex header on every answer" sh -c "curl -skI $B/api/info | grep -qi '^x-robots-tag:.*noindex'"

# D64: uci-style settings CLI (root on the control socket)
check "config get" sh -c "tapkvm-server admin config get session.idle_minutes | grep -qx 30"
check "config set stages a change" sh -c "tapkvm-server admin config set session.idle_minutes=31 | grep -q staged"
check "staged change listed, not yet applied" sh -c "tapkvm-server admin config changes | grep -q \"session.idle_minutes='31'\" && tapkvm-server admin config get session.idle_minutes | grep -qx 30"
check "config revert drops it" sh -c "tapkvm-server admin config revert >/dev/null && ! tapkvm-server admin config changes | grep -q idle_minutes"
check "out-of-range value refused" sh -c "! tapkvm-server admin config set session.idle_minutes=9999"
check "unknown key refused" sh -c "! tapkvm-server admin config set no.such.key=1"
check "config commit applies" sh -c "tapkvm-server admin config set session.idle_minutes=31 >/dev/null && tapkvm-server admin config commit | grep -q committed && tapkvm-server admin config get session.idle_minutes | grep -qx 31"
expect_eq "the admin page sees the committed value" "$(get /api/session-times | jq -r .settings.idle_minutes)" 31
tapkvm-server admin config set session.idle_minutes=30 >/dev/null && tapkvm-server admin config commit >/dev/null
check "config export lists keys" sh -c "tapkvm-server admin config export | grep -q '^session.idle_minutes='"

# D56: session times are bounded
expect_eq "idle limit can't be turned off" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"max_hours":12,"idle_minutes":0,"elevated_minutes":20}' "$B/api/session-times")" 400

# D65: Remote Desktop
expect_eq "RDP off by default" "$(get /api/rdp | jq -r .enabled)" false
check "nothing listens on 3389 while off" sh -c "! timeout 3 bash -c 'exec 3<>/dev/tcp/$HOST/3389'"
post /api/rdp '{"enabled":true,"port":3389}' >/dev/null
rdp_hello() { # X.224 Connection Request asking for NLA; prints the reply as hex
  exec 3<>"/dev/tcp/$HOST/3389" || return 1
  printf '\x03\x00\x00\x13\x0e\xe0\x00\x00\x00\x00\x00\x01\x00\x08\x00\x03\x00\x00\x00' >&3
  timeout 5 head -c 19 <&3 | od -An -tx1 | tr -d ' \n'; exec 3>&-
}
R=""; for _ in 1 2 3 4 5 6 7 8; do sleep 1; R=$(rdp_hello 2>/dev/null) && [ -n "$R" ] && break; done
# Byte 12 = 0x02 (negotiation response), bytes 16-19 = selected protocol 1 (TLS), never 2/3 (NLA).
expect_eq "RDP answers and picks TLS, not NLA" "${R:22:2}${R:30:8}" "0201000000"
expect_eq "RDP port can't be taken by plain video" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"enabled":false,"port":3389}' "$B/api/stream/plain")" 400
expect_eq "check warns while RDP is on" "$(get /api/compliance | jq -r '.checks[] | select(.id=="rdp") | .status')" warn
post /api/rdp '{"enabled":false}' >/dev/null
# The server checks the switch every 3 s; allow up to 10 s for the listener to close.
for _ in $(seq 1 10); do timeout 2 bash -c "exec 3<>/dev/tcp/$HOST/3389" 2>/dev/null || break; sleep 1; done
# D128: VNC
expect_eq "VNC off by default" "$(get /api/vnc | jq -r .enabled)" false
check "nothing listens on 5900 while off" sh -c "! timeout 3 bash -c 'exec 3<>/dev/tcp/$HOST/5900'"
post /api/vnc '{"enabled":true,"port":5900}' >/dev/null
vnc_hello() { # RFB version exchange; prints the server's version and its security types as hex
  exec 3<>"/dev/tcp/$HOST/5900" || return 1
  timeout 5 head -c 12 <&3 | od -An -tx1 | tr -d ' \n'; printf 'RFB 003.008\n' >&3
  timeout 5 head -c 2 <&3 | od -An -tx1 | tr -d ' \n'; exec 3>&-
}
R=""; for _ in 1 2 3 4 5 6 7 8; do sleep 1; R=$(vnc_hello 2>/dev/null) && [ -n "$R" ] && break; done
# "RFB 003.008\n", then one security type: 19 (VeNCrypt). Never 1 (none) or 2 (classic password).
expect_eq "VNC answers and offers only VeNCrypt" "$R" "524642203030332e3030380a0113"
expect_eq "VNC can't take Remote Desktop's port" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"enabled":true,"port":3389}' "$B/api/vnc")" 400
expect_eq "check warns while VNC is on" "$(get /api/compliance | jq -r '.checks[] | select(.id=="vnc") | .status')" warn
post /api/vnc '{"enabled":false}' >/dev/null
for _ in $(seq 1 10); do timeout 2 bash -c "exec 3<>/dev/tcp/$HOST/5900" 2>/dev/null || break; sleep 1; done
check "VNC off: port 5900 closed again" sh -c "! timeout 3 bash -c 'exec 3<>/dev/tcp/$HOST/5900' 2>/dev/null"
check "RDP off: port 3389 closed again" sh -c "! timeout 3 bash -c 'exec 3<>/dev/tcp/$HOST/3389' 2>/dev/null"

# D66: web terminal (a real shell through the root helper)
expect_eq "terminal off by default" "$(get /api/terminal | jq -r .enabled)" false
expect_eq "no token while off" "$(code -X POST -H "x-csrf-token: $CSRF" "$B/api/terminal/token")" 400
expect_eq "unknown Linux account refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"enabled":true,"user":"no-such-user"}' "$B/api/terminal")" 400
post /api/terminal '{"enabled":true,"user":"root"}' >/dev/null
expect_eq "check fails while the terminal runs as root" "$(get /api/compliance | jq -r '.checks[] | select(.id=="terminal") | .status')" fail
expect_eq "operator gets no terminal" "$(op -X POST "$B/api/terminal/token")" 403
TTOK=$(c -X POST -H "x-csrf-token: $CSRF" "$B/api/terminal/token" | jq -r .token)
term() { # term <token> <command>: minimal WebSocket client (masked frames) over openssl
  perl -e '
    my ($host, $tok, $cmd) = @ARGV; $| = 1;
    sub frame { my ($op, $p) = @_; my @m = (17, 34, 51, 68); my $i = 0;
      my $x = join "", map { chr(ord($_) ^ $m[$i++ % 4]) } split //, $p;
      return chr(0x80|$op) . chr(0x80|length $p) . join("", map { chr } @m) . $x }
    print "GET /api/terminal/ws HTTP/1.1\r\nHost: $host\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n",
          "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nOrigin: https://$host\r\n\r\n";
    sleep 1; print frame(1, qq({"token":"$tok","resize":[100,30]}));
    if (length $cmd) { sleep 3; print frame(2, $cmd); sleep 4 } else { sleep 3 }
  ' "$HOST" "$1" "$2" | timeout 20 openssl s_client -quiet -connect "$S" 2>/dev/null
}
term "$TTOK" 'stty size; echo TAPKVM_OK_$((6*7)); id -un; exit
' > "$TMP/term.out"
check "terminal: WebSocket upgraded" grep -aq "101 Switching" "$TMP/term.out"
check "terminal: the shell ran a command" grep -aq "TAPKVM_OK_42" "$TMP/term.out"
check "terminal: window size reached the shell" grep -aq "30 100" "$TMP/term.out"
check "terminal: a used token is refused" sh -c "$(declare -f term); S=$S HOST=$HOST; term '$TTOK' '' | grep -aq 'invalid or expired token'"
post /api/terminal '{"enabled":false,"user":"root"}' >/dev/null

expect_eq "terminal: root's policy is shown (D113)" "$(get /api/terminal | jq -c .policy)" '{"allowed":true,"users":["root"]}'

# D114: the audit trail copied to a syslog collector (TCP, RFC 5424 + RFC 6587)
ME=$(hostname -i | awk '{print $1}')
perl -MIO::Socket::INET -e '
  my $l = IO::Socket::INET->new(LocalAddr => "0.0.0.0", LocalPort => 6601, Listen => 1, ReuseAddr => 1) or die;
  my $c = $l->accept; $c->autoflush(1); open my $o, ">", $ARGV[0] or die; $o->autoflush(1);
  local $SIG{ALRM} = sub { exit 0 }; alarm 25;
  while (sysread($c, my $b, 4096)) { print $o $b }' "$TMP/syslog.out" &
SYSLOG_PID=$!
sleep 1
expect_eq "audit forwarding: clear-text http refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"target":"http://x.example/"}' "$B/api/audit/forward")" 400
expect_eq "audit forwarding: clear-text tcp asks first (item 13)" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d "{\"target\":\"tcp://$ME:6601\"}" "$B/api/audit/forward")" 409
post /api/audit/forward "{\"target\":\"tcp://$ME:6601\",\"risk_ack\":\"forward.cleartext\"}" >/dev/null
post /api/alerts '{"syslog_min_level":"info"}' >/dev/null   # one more audited action
for _ in 1 2 3 4 5 6 7 8 9 10; do grep -aq 'action="alerts.change"' "$TMP/syslog.out" 2>/dev/null && break; sleep 1; done
check "audit forwarding: entries reach the collector as RFC 5424" grep -aq 'tapkvm-server - audit \[tapkvm-audit@32473 ' "$TMP/syslog.out"
check "audit forwarding: the change itself is the first entry" grep -aq 'action="audit.forward"' "$TMP/syslog.out"
check "audit forwarding: entries carry their chain hash" grep -aqE 'hash="[0-9a-f]{64}"' "$TMP/syslog.out"
check "audit forwarding: counted as sent" sh -c "curl -sk -b $CJ $B/api/audit/forward | jq -e '.status.sent >= 2 and .status.dropped == 0'"
post /api/audit/forward '{"target":""}' >/dev/null
kill "$SYSLOG_PID" 2>/dev/null; wait "$SYSLOG_PID" 2>/dev/null

# D115: access review export and the app sign-in limit
check "access review: users with permissions, Linux accounts from the root helper" sh -c "curl -sk -b $CJ $B/api/access-review | jq -e '(.users | map(select(.permissions | index(\"users.manage\"))) | length >= 1) and (.linux_accounts | type == \"array\")'"
check "access review: CSV with one row per account" sh -c "curl -sk -b $CJ '$B/api/access-review?format=csv' | head -1 | grep -q '^kind,name,status,role,groups,permissions,totp,sudo,'"
check "access review: each export audited" sh -c "curl -sk -b $CJ '$B/api/audit?limit=20' | jq -e '[.[] | select(.action == \"access.review\")] | length >= 2'"
expect_eq "app sign-ins can't last over a year" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"max_hours":12,"idle_minutes":30,"elevated_minutes":20,"app_token_days":400}' "$B/api/session-times")" 400

# D67: kernel modules and packages
check "modules listed" sh -c "curl -sk -b $CJ $B/api/system/modules | jq -e '(.loaded | type == \"array\") and (.boot | type == \"array\")'"
expect_eq "a module TapKVM needs can't be unloaded" "$(post /api/system/modules '{"name":"tc358743","load":false}' | jq -r '.error | test("needed by TapKVM")')" true
expect_eq "a module name can't be an option" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"name":"-r","load":true}' "$B/api/system/modules")" 400
check "package manager detected" sh -c "curl -sk -b $CJ -m 120 $B/api/system/packages | jq -e '.pm == \"apt\"'"

# D53/D55: security checks and shares answer with the root helper's facts
check "security checks: summary and root facts" sh -c "curl -sk -b $CJ $B/api/compliance | jq -e '(.summary.pass + .summary.warn + .summary.fail) >= 15 and ([.checks[].id] | index(\"ssh_password\") != null and index(\"session_limits\") != null and index(\"db_flush\") != null)'"
expect_eq "unknown fix refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"id":"rm -rf"}' "$B/api/compliance/fix")" 400
# Item 17: the help text names real places and the system disk. "SD card"
# stays only where SD cards are the subject (Health, the disk list, wear).
expect_eq "admin page: SD card only where it is the subject" "$(curl -sk "$B/" | grep -o 'SD card' | wc -l | tr -d ' ')" 5
expect_eq "security checks: no page names that don't exist" "$(get /api/compliance | grep -c -e 'System → Backup' -e 'Settings → Setup hotspot' -e 'Clients & users → Linux users' -e 'SD card')" 0
check "shares list" sh -c "curl -sk -b $CJ $B/api/shares | jq -e '.shares | type == \"array\"'"
expect_eq "share with a bad name refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"share":{"name":"../x","kind":"nfs","server":"10.0.0.1","path":"/a"}}' "$B/api/shares")" 400
code -X DELETE -H "x-csrf-token: $CSRF" "$B/api/users/$OPID" >/dev/null

# GB9 (P-B6, P-B7): never a share or drive that isn't mounted; a share in use stays.
[ "$(get /api/ssh/users | jq -r .code)" = elevation_required ] && elevate_totp >/dev/null
UNM=/mnt/tapkvmusb/deadbeef/tapkvm
expect_eq "recording into a USB drive that isn't mounted: refused, no wear question" "$(post /api/recording/start "{\"dir\":\"$UNM\"}" | jq -r .error)" "deadbeef is not mounted"
expect_eq "scheduled backups into it: refused" "$(post /api/backup/schedule "{\"schedule\":\"daily\",\"dir\":\"$UNM\",\"keep\":7}" | jq -r .error)" "deadbeef is not mounted"
expect_eq "a share that isn't set up: refused" "$(post /api/recording/start '{"dir":"/mnt/tapkvm/nosuch/tapkvm"}' | jq -r '.error | test("not a network share set up here")')" true
# A share pointing nowhere: kept in the list when only the mount failed.
post /api/shares '{"share":{"name":"gone","kind":"nfs","server":"192.0.2.1","path":"/none"}}' >/dev/null
if get /api/shares | jq -e '.shares | map(.name) | index("gone") != null' >/dev/null; then
  expect_eq "recording into the unmounted share: refused" "$(post /api/recording/start '{"dir":"/mnt/tapkvm/gone/tapkvm"}' | jq -r .error)" "gone is not mounted"
  expect_eq "scheduled backups into it: refused" "$(post /api/backup/schedule '{"schedule":"daily","dir":"/mnt/tapkvm/gone/tapkvm","keep":7}' | jq -r .error)" "gone is not mounted"
  OLDBK=$(tapkvm-server admin config get backup.dir)
  tapkvm-server admin config set backup.dir=/mnt/tapkvm/gone/tapkvm >/dev/null && tapkvm-server admin config commit >/dev/null
  check "a share scheduled backups go to is not removed" sh -c "curl -sk -b $CJ -X DELETE -H 'x-csrf-token: $CSRF' $B/api/shares/gone | jq -e '.error | test(\"scheduled backups\")'"
  tapkvm-server admin config set "backup.dir=$OLDBK" >/dev/null && tapkvm-server admin config commit >/dev/null
  code -X DELETE -H "x-csrf-token: $CSRF" "$B/api/shares/gone" >/dev/null
else
  echo "  (this container can't save a share whose mount fails: no mount.nfs or systemd; the drive and unknown-share checks above stand for it)"
fi

# ----------------------------------------------------------------------------
step "4f. full KVM, dashboard statistics, sealed files (D71-D81)"
[ "$(get /api/ssh/users | jq -r .code)" = elevation_required ] && elevate_totp >/dev/null

# D78: dashboard statistics
R=$(get /api/system/stats)
check "statistics: system information" sh -c "echo '$R' | jq -e '(.info | type == \"object\") and (.interval_s > 0) and (.uptime_s > 0)'"
check "statistics: at least one sample" sh -c "curl -sk -b $CJ $B/api/system/stats | jq -e '[.. | arrays] | map(length) | max >= 1'"

# Item 3: the recordings card reads the locations on every visit, with fresh free space
for n in 1 2; do
  check "storage locations ($n): this device's free space and wear flag" sh -c "curl -sk -b $CJ $B/api/storage/locations | jq -e '.locations[] | select(.id == \"internal\") | (.free_bytes | type == \"number\" and . > 0) and (.wears | type == \"boolean\")'"
done

# D142: what this hardware can do comes from probes, each missing one with its reason
CAPS=$(get /api/capabilities)
# The reasons contain apostrophes: the JSON goes in as an argument, never inside quotes.
check "capabilities: every feature probed with a reason" sh -c 'printf "%s" "$1" | jq -e "[.usb, .capture, .audio, .hotspot] | all(type == \"object\" and (.reason | length) > 0)"' _ "$CAPS"
expect_eq "capabilities: the test pattern captures without a device" "$(echo "$CAPS" | jq -r .capture.present)" true
if [ "$(echo "$CAPS" | jq -r .usb.present)" = false ]; then
  expect_eq "no USB controller: turning the gadget on says why" "$(post /api/kvm '{"enabled":true}' | jq -r '.code + " " + .feature')" "missing_hardware usb"
  expect_eq "no USB controller: nothing turned on" "$(get /api/kvm | jq -r .enabled)" false
else
  ok "USB controller present here: $(echo "$CAPS" | jq -r .usb.reason)"
fi

# D73: macros (saved by name; the audit trail never has the content)
expect_eq "macro saved" "$(post /api/kvm/macros '{"name":"e2e-cad","script":"Ctrl+Alt+Delete\nwait 100\ntype hello"}' | jq -r .saved)" e2e-cad
check "macro listed" sh -c "curl -sk -b $CJ $B/api/kvm/macros | jq -e '[.. | objects | select(.name? == \"e2e-cad\")] | length == 1'"
expect_eq "macro with an unknown key refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"name":"bad","script":"Ctrl+NoSuchKey"}' "$B/api/kvm/macros")" 400
expect_eq "macro deleted" "$(code -X DELETE -H "x-csrf-token: $CSRF" "$B/api/kvm/macros/e2e-cad")" 200
check "audited: macro by name, not content" sh -c "curl -sk -b $CJ '$B/api/audit?limit=1000' | jq -e '(map(select(.action == \"kvm.macro_save\")) | length >= 1) and (tostring | contains(\"type hello\") | not)'"

# D74: virtual media (no USB device port in a container: status answers, inserts are refused)
check "virtual media: status and library" sh -c "curl -sk -b $CJ $B/api/kvm/media | jq -e 'type == \"object\"'"
expect_eq "virtual media: a path is not a name" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"name":"../../etc/shadow"}' "$B/api/kvm/media/insert")" 400
check "virtual media: an image that isn't there is refused" sh -c "[ \$(curl -sk -o /dev/null -w '%{http_code}' -b $CJ -H '$J' -H 'x-csrf-token: $CSRF' -d '{\"name\":\"nothing.iso\"}' $B/api/kvm/media/insert) -ge 400 ]"

# D75: power control (nothing is set up: status answers, actions are refused with a reason)
check "firewall: status lists the admin page port" sh -c "curl -sk -b $CJ $B/api/firewall | jq -e '(.auto | map(.note) | index(\"Admin page and apps\")) != null and .enabled == false'"
check "jobs: every scheduled job is listed" sh -c "curl -sk -b $CJ $B/api/jobs | jq -e '[.jobs[].id] as \$i | all([\"packages\",\"lynis_update\",\"lynis_scan\",\"hardening\",\"backup\",\"time_sync\"][]; . as \$x | \$i | index(\$x) != null)'"
check "jobs: opening the packages page runs no check" sh -c "curl -sk -b $CJ $B/api/system/packages | jq -e 'has(\"checked\")'"
check "automations: listed with switches" sh -c "curl -sk -b $CJ $B/api/automations | jq -e '[.automations[] | select(.switch)] | length >= 3'"
check "lynis: page answers with its scan history" sh -c "curl -sk -b $CJ $B/api/lynis | jq -e 'has(\"history\")'"
check "security checks: hardening items present" sh -c "curl -sk -b $CJ $B/api/compliance | jq -e '[.checks[].id] | index(\"ssh_harden\") != null'"
check "health: the page answers" sh -c "curl -sk -b $CJ $B/api/health | jq -e 'has(\"items\") and has(\"job\")'"
# D119: fail2ban, needrestart, apt-listbugs, libpam-tmpdir (the Debian container has none installed)
check "tools: all four reported, supported on Debian" sh -c "curl -sk -b $CJ $B/api/tools | jq -e '.pm == \"apt\" and ([.tools[] | select(.supported)] | length) == 4 and (.applied | type) == \"array\"'"
check "fail2ban: page answers with default limits" sh -c "curl -sk -b $CJ $B/api/fail2ban | jq -e '.installed == false and .limits.maxretry == 5 and (.your_ip | type) == \"string\"'"
expect_eq "fail2ban: a limit that bans no one is refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"maxretry":1,"findtime_min":10,"bantime_min":60,"ignoreip":[]}' "$B/api/fail2ban/settings")" 400
expect_eq "fail2ban: a never-ban entry that isn't an address is refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"maxretry":5,"findtime_min":10,"bantime_min":60,"ignoreip":["1.2.3.4; reboot"]}' "$B/api/fail2ban/settings")" 400
expect_eq "fail2ban: unban of a non-address is refused by root" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"jail":"sshd","ip":"nope"}' "$B/api/fail2ban/unban")" 400
expect_eq "tools: removing an unknown tool is refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"tool":"bash"}' "$B/api/tools/remove")" 400
expect_eq "needrestart: TapKVM itself is never restarted from the page" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"service":"tapkvm-server.service"}' "$B/api/needrestart/restart")" 400
expect_eq "needrestart: a mode other than list/automatic is refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"mode":"i"}' "$B/api/needrestart/mode")" 400
check "needrestart: not installed is reported, not an error" sh -c "curl -sk -b $CJ $B/api/needrestart | jq -e '.installed == false'"
check "apt-listbugs: no check yet" sh -c "curl -sk -b $CJ $B/api/listbugs | jq -e '.last == null'"
check "security checks: the three new tools warn with a Fix" sh -c "curl -sk -b $CJ $B/api/compliance | jq -e '[.checks[] | select(.id==\"needrestart_on\" or .id==\"listbugs_on\" or .id==\"pam_tmpdir_on\") | select(.status==\"warn\" and .fix == .id)] | length == 3'"
check "jobs: the restarts check is listed" sh -c "curl -sk -b $CJ $B/api/jobs | jq -e '[.jobs[].id] | index(\"restarts\") != null'"
check "audit: the refused restart is recorded" sh -c "curl -sk -b $CJ '$B/api/audit?limit=200' | jq -e 'map(select(.action == \"needrestart.restart\")) | length >= 1'"
check "hardware: the list as a file, and the download is audited (D122)" sh -c "curl -sk -b $CJ $B/api/system/hardware/download | jq -e '(.capture | type) == \"array\" and (.memory_modules | type) == \"array\"' && curl -sk -b $CJ '$B/api/audit?limit=200' | jq -e 'map(select(.action == \"hardware.download\")) | length >= 1'"
expect_eq "jobs: the hardware watch runs from the page (D122)" "$(code -X POST -H "$J" -H "x-csrf-token: $CSRF" -d '{}' "$B/api/jobs/hardware/run")" 200
check "jobs: the hardware watch is listed (D122)" sh -c "curl -sk -b $CJ $B/api/jobs | jq -e '[.jobs[].id] | index(\"hardware\") != null'"
check "hardware inventory: every section answers (D122)" sh -c "curl -sk -b $CJ $B/api/system/hardware | jq -e '(.interfaces | type) == \"array\" and (.disks | type) == \"array\" and (.pci | type) == \"array\" and (.sensors | type) == \"array\" and (.system.arch | type) == \"string\"'"
check "web terminal: accounts to choose from and the list that is on (D120)" sh -c "curl -sk -b $CJ $B/api/terminal | jq -e '(.accounts | type) == \"array\" and (.users | type) == \"array\"'"
expect_eq "firewall: a rule with a bad source is refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"enabled":true,"rules":[{"port":9000,"proto":"tcp","from":"1.2.3.4; drop"}]}' "$B/api/firewall")" 400
expect_eq "firewall: port 0 is refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"enabled":true,"rules":[{"port":0,"proto":"tcp"}]}' "$B/api/firewall")" 400
check "power: status" sh -c "curl -sk -b $CJ $B/api/power | jq -e 'type == \"object\"'"
expect_eq "power: unknown action refused" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{"action":"explode"}' "$B/api/power/action")" 400
check "power: wake without an address is refused" sh -c "[ \$(curl -sk -o /dev/null -w '%{http_code}' -b $CJ -H '$J' -H 'x-csrf-token: $CSRF' -d '{\"action\":\"wake\"}' $B/api/power/action) -ge 400 ]"

# D76: serial console (off: no token)
check "console: status" sh -c "curl -sk -b $CJ $B/api/console | jq -e '.enabled == false'"
C=$(code -H "$J" -H "x-csrf-token: $CSRF" -d '{}' "$B/api/console/token")
check "console: no token while it is off (HTTP $C)" sh -c "[ '$C' -ge 400 ] && [ '$C' -lt 500 ]"

# D81: TapKVM's own data is out of the file manager's reach
check "files: the data folder can't be listed" sh -c "curl -sk -b $CJ '$B/api/files/list?path=/var/lib/tapkvm' | jq -e '.error | test(\"file manager\")'"
check "files: the configuration can't be downloaded" sh -c "curl -sk -b $CJ '$B/api/files/download?path=/etc/tapkvm/config.toml' | grep -q 'file manager'"
expect_eq "files: the database can't be deleted" "$(post /api/files/delete '{"path":"/var/lib/tapkvm/tapkvm.db"}' | jq -r '.error | test("file manager")')" true
expect_eq "files: a missing file in the data folder is refused the same way" "$(post /api/files/delete '{"path":"/var/lib/tapkvm/not-there"}' | jq -r '.error | test("file manager")')" true
expect_eq "files: a folder holding it can't be renamed" "$(post /api/files/rename '{"from":"/var/lib","to":"/var/lib2"}' | jq -r '.error | test("TapKVM")')" true
check "files: other folders still list" sh -c "curl -sk -b $CJ '$B/api/files/list?path=/usr' | jq -e '.entries | length > 0'"
check "files: an archive of /etc leaves the configuration out" sh -c "curl -sk -b $CJ '$B/api/files/download?path=/etc' | tar -tzf - 2>/dev/null | grep -c '^etc/tapkvm/' | grep -qx 0"

# ----------------------------------------------------------------------------
# GC8: settings changed on the pages are what the next start reads. Each is
# set to a value that is not its default, read back, saved with `admin
# flush`, and read from a copy of the saved database the way a start reads
# it (offline, in another data folder). The old values are put back after.
step "4g. settings persist"
[ "$(get /api/ssh/users | jq -r .code)" = elevation_required ] && elevate_totp >/dev/null
P=$TMP/persist; mkdir -p "$P/old"
for r in settings storage session-times sign-in-rules rdp vnc stream/plain console kvm; do get "/api/$r" > "$P/old/${r//\//_}.json"; done
persist() { # persist <route> <body> <jq check on the GET answer>
  local r=$1 body=$2 want=$3
  expect_eq "persist: POST /api/$r" "$(code -H "$J" -H "x-csrf-token: $CSRF" -d "$body" "$B/api/$r")" 200
  check "persist: GET /api/$r shows it" sh -c "curl -sk -b $CJ $B/api/$r | jq -e '$want'"
}
persist settings '{"quality_auto":false,"pinned_level":2,"budget_kbps":7000,"edid_color":"rgb"}' '.quality_auto == false and .pinned_level == 2 and .budget_kbps == 7000 and .edid_color == "rgb"'
persist storage '{"auto":false,"flush_minutes":41,"security_flush_seconds":37,"journal_on_sd":false,"journal_sync_minutes":25,"journal_max_mb":96}' '.settings.flush_minutes == 41 and .manual.security_flush_seconds == 37'
persist session-times '{"max_hours":6,"idle_minutes":20,"elevated_minutes":10,"app_token_days":30}' '.settings.max_hours == 6 and .settings.idle_minutes == 20'
persist sign-in-rules '{"password_min_length":12}' '.password_min_length == 12'
persist rdp '{"enabled":false,"port":3390}' '.port == 3390'
persist vnc '{"enabled":false,"port":5901}' '.port == 5901'
persist stream/plain '{"enabled":false,"port":8555}' '.port == 8555'
persist console '{"enabled":false,"port":"/dev/ttyUSB1","baud":9600}' '.port == "/dev/ttyUSB1" and .baud == 9600'
persist kvm '{"jiggle_secs":120,"type_delay_ms":20}' '.jiggle_secs == 120 and .type_delay_ms == 20'
check "persist: saved to disk" sh -c "tapkvm-server admin flush | grep -qE 'flushed and verified|unchanged'"
cp -r /var/lib/tapkvm "$P/data"
tapkvm-server --data-dir "$P/data" admin --offline config show > "$P/show.txt" 2>"$P/show.err"
for kv in quality.auto=0 quality.pinned_level=2 quality.budget_kbps=7000 video.edid_color=rgb storage.auto=0 storage.flush_minutes=41 \
  storage.security_flush_seconds=37 session.max_hours=6 session.idle_minutes=20 auth.password_min_length=12 rdp.port=3390 \
  vnc.port=5901 stream.plain_port=8555 console.port=/dev/ttyUSB1 console.baud=9600 kvm.jiggle_secs=120 kvm.type_delay_ms=20; do
  check "persist: the saved database holds ${kv%%=*}" grep -q "^${kv%%=*}='${kv#*=}'" "$P/show.txt"
done
# Back to how the suite found them.
o() { jq -c "$1" "$P/old/$2.json"; }
post /api/settings "$(o '{quality_auto, pinned_level, budget_kbps, edid_color}' settings)" >/dev/null
post /api/storage "$(o '.settings + {auto}' storage)" >/dev/null
post /api/session-times "$(o '.settings' session-times)" >/dev/null
post /api/sign-in-rules "$(o '{password_min_length}' sign-in-rules)" >/dev/null
post /api/rdp "$(o '{enabled, port}' rdp)" >/dev/null
post /api/vnc "$(o '{enabled, port}' vnc)" >/dev/null
post /api/stream/plain "$(o '{enabled, port}' stream_plain)" >/dev/null
post /api/console "$(o '{enabled, port, baud}' console)" >/dev/null
post /api/kvm "$(o '{jiggle_secs, type_delay_ms}' kvm)" >/dev/null
check "persist: the old video settings are back" sh -c 'curl -sk -b "$1" "$2/api/settings" | jq -e --argjson o "$3" ".budget_kbps == \$o.budget_kbps and .quality_auto == \$o.quality_auto"' _ "$CJ" "$B" "$(o . settings)"

# ----------------------------------------------------------------------------
step "5. admin CLI over the root-only control socket"
check "admin status (running)" sh -c "tapkvm-server admin status | grep -q 'server      running'"
check "admin user list" sh -c "tapkvm-server admin user list | grep -q e2e-tv"
check "admin totp reset" sh -c "tapkvm-server admin totp reset $ADMIN | grep -q '\"totp_enabled\":false'"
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
    tapkvm-test-client add "$S" --user e2e-tv --password "$VPW" --trust --device-name "e2e-client-$i" >/dev/null 2>&1 &&
    tapkvm-test-client record --duration 40 --summary-json --quiet > "$TMP/sum$i.json" 2>"$TMP/err$i.txt"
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
# P-C20: a field that a spreadsheet would run as a formula gets a leading '.
code -H "$J" -d '{"username":"=cmd|calc","password":"wrong-password"}' "$B/api/login" >/dev/null
csv_has() { c "$B/api/audit/download" | grep -qF -- "$1"; }
check "audit CSV: a name starting with = is not a formula" csv_has "\"'=cmd|calc\""
for a in login.web elevate tls.ciphers stream.plain_lan rdp.settings vnc.settings terminal.settings terminal.open terminal.close terminal.shell settings.change totp.enable totp.recovery_code ssh.key.add file.upload backup.download backup.upload backup.schedule backup.run recording.start metrics.token.create linux.user.create totp.reset ha.change ha.login.create ha.login.revoke; do
  check "audited: $a" sh -c "curl -sk -b $CJ '$B/api/audit?limit=1000' | jq -e 'map(.action) | index(\"$a\") != null'"
done

# ----------------------------------------------------------------------------
step "8. form fields: limits round trip (item 16 GF9)"
# Step 7 reset the admin's authenticator: from here the password elevates.
elevate_pw() { [ "$(post /api/elevate "{\"password\":\"$ADMIN_PW\"}" | jq -r '.elevated_secs > 0')" = true ]; }
check "elevate for the form checks (password: no authenticator since step 7)" elevate_pw
# The routes that send their own limits (the page sets min/max from them):
# the lowest and the highest are kept, one below and one above are refused.
# The saved values are put back afterwards.
for route in /api/sign-in-rules /api/session-times; do
  SAVED=$(get "$route")
  VALS=$(echo "$SAVED" | jq -c '(.settings // del(.limits, .defaults)) | with_entries(select(.value | type == "number"))')
  for k in $(echo "$SAVED" | jq -r '.limits | keys[]'); do
    lo=$(echo "$SAVED" | jq --arg k "$k" '.limits[$k][0]'); hi=$(echo "$SAVED" | jq --arg k "$k" '.limits[$k][1]')
    for v in "$lo" "$hi"; do
      post "$route" "$(echo "$VALS" | jq -c --arg k "$k" --argjson v "$v" '.[$k] = $v')" >/dev/null
      expect_eq "$route $k=$v is kept" "$(get "$route" | jq "(.settings // .).$k")" "$v"
    done
    below=$((lo - 1))
    [ "$k" = app_token_days ] && below="" # 0 means "keep the current value" (older clients)
    for v in $below $((hi + 1)); do
      expect_eq "$route $k=$v is refused" \
        "$(code -H "$J" -H "x-csrf-token: $CSRF" -d "$(echo "$VALS" | jq -c --arg k "$k" --argjson v "$v" '.[$k] = $v')" "$B$route")" 400
    done
  done
  post "$route" "$VALS" >/dev/null
  expect_eq "$route put back" "$(get "$route" | jq -c '(.settings // del(.limits, .defaults)) | with_entries(select(.value | type == "number"))')" "$VALS"
done
check "elevate again after the session times" elevate_pw
# Remote control numbers (pure.js FORM_LIMITS.schema): any whole number in
# range is kept (45 s too), an empty field (null) is the default, out of
# range is refused with the field named.
KVM_SAVED=$(get /api/kvm | jq -c '{jiggle_secs, type_delay_ms}')
for kv in jiggle_secs:0:3600:0 type_delay_ms:0:200:10; do
  IFS=: read -r k lo hi def <<<"$kv"
  for v in "$lo" 45 "$hi"; do
    post /api/kvm "{\"$k\":$v}" >/dev/null
    expect_eq "/api/kvm $k=$v is kept" "$(get /api/kvm | jq ".$k")" "$v"
  done
  post /api/kvm "{\"$k\":null}" >/dev/null
  expect_eq "/api/kvm $k=null is the default ($def)" "$(get /api/kvm | jq ".$k")" "$def"
  for v in $((lo - 1)) $((hi + 1)); do
    R=$(post /api/kvm "{\"$k\":$v}")
    check "/api/kvm $k=$v is refused, naming the field" sh -c "echo '$R' | jq -e '.error | test(\"$k\")'"
  done
done
post /api/kvm "$KVM_SAVED" >/dev/null
expect_eq "/api/kvm put back" "$(get /api/kvm | jq -c '{jiggle_secs, type_delay_ms}')" "$KVM_SAVED"
# A user name with spaces around it is found (F5: the server trims it, the
# password never): the right password signs in (no authenticator since step 7).
R=$(curl -sk -H "$J" -d "{\"username\":\" $ADMIN \",\"password\":\"$ADMIN_PW\"}" "$B/api/login")
expect_eq "sign-in finds a user name typed with spaces around it" "$(echo "$R" | jq -r '.csrf | length > 0')" true
expect_eq "the password is never trimmed" "$(code -H "$J" -d "{\"username\":\"$ADMIN\",\"password\":\" $ADMIN_PW\"}" "$B/api/login")" 401

printf '\n\033[1m%d passed, %d failed\033[0m\n' "$PASS" "$FAIL"
rm -rf "$TMP"
[ "$FAIL" -eq 0 ]
