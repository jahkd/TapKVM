#!/usr/bin/env bash
# Behaviour test of packaging/client/tapkvm-client-kiosk, run by
# scripts/check.sh. The real launcher runs against stand-ins for the desktop's
# tools (systemctl, pgrep, journalctl, nmcli) and for the client, in a
# throwaway home folder. Nothing outside that folder is read or written.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
K="$HERE/tapkvm-client-kiosk"
T=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-kiosk-test.XXXXXX")
trap 'rm -rf -- "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }

mkdir -p "$T/bin" "$T/home" "$T/run"
# Stand-ins: each writes what it was asked to do into $T/calls.
cat > "$T/bin/systemctl" <<'EOF'
#!/bin/sh
echo "systemctl $*" >> "$CALLS"
case "$*" in *is-active*) echo "${FAKE_ACTIVE:-active}" ;; esac
exit 0
EOF
cat > "$T/bin/journalctl" <<'EOF'
#!/bin/sh
exit 0
EOF
cat > "$T/bin/pgrep" <<'EOF'
#!/bin/sh
case "$*" in *"${FAKE_RUNNING:-nothing-runs}"*) exit 0 ;; esac
exit 1
EOF
# The client: records its arguments and ends as told.
cat > "$T/bin/client" <<'EOF'
#!/bin/sh
echo "client $*" >> "$CALLS"
exit "${FAKE_EXIT:-0}"
EOF
chmod 755 "$T/bin"/*
export PATH="$T/bin:$PATH" HOME="$T/home" XDG_RUNTIME_DIR="$T/run" CALLS="$T/calls" TAPKVM_CLIENT_BIN="$T/bin/client"
unset XDG_CONFIG_HOME WAYLAND_DISPLAY DISPLAY TAPKVM_KIOSK_SERVER TAPKVM_KIOSK_PLAYER
C="$HOME/.config"
U="$C/systemd/user/tapkvm-client.service"; A="$C/autostart/tapkvm.desktop"; E="$C/tapkvm/kiosk.env"
: > "$CALLS"

# ---- off to begin with; help names the commands
[ "$(sh "$K" status)" = off ] || fail "status before enable is not 'off'"; ok
sh "$K" --help | grep -q "enable \[SERVER\]" || fail "--help"; ok

# ---- a name that is not an address changes nothing
if sh "$K" enable 'box; rm -rf x' 2>/dev/null; then fail "a server name with shell characters was accepted"; fi
[ ! -e "$A" ] && [ ! -e "$U" ] || fail "a refused enable left files"; ok

# ---- enable without a desktop: files written, nothing started
out=$(sh "$K" enable 10.0.0.9)
grep -q "starts when the desktop does" <<<"$out" || fail "enable without a display: $out"
grep -q "^ExecStart=$K\$" "$U" || fail "the service does not start this launcher: $(grep ExecStart "$U")"
{ grep -q "^Restart=on-failure$" "$U" && grep -q "^RestartSec=3$" "$U" && grep -q "^StartLimitIntervalSec=0$" "$U"; } || fail "the service does not restart for ever"
grep -q "^EnvironmentFile=-$E\$" "$U" || fail "the service does not read the saved server"
[ "$(cat "$E")" = "TAPKVM_KIOSK_SERVER=10.0.0.9" ] || fail "saved server: $(cat "$E")"
{ grep -q "import-environment WAYLAND_DISPLAY" "$A" && grep -q "systemctl --user restart tapkvm-client.service" "$A"; } || fail "the autostart entry does not hand the display over and start the service"
grep -q "daemon-reload" "$CALLS" || fail "systemd was not told about the new service"
! grep -q "restart tapkvm-client" "$CALLS" || fail "the service was started without a desktop"; ok

# ---- enable with a desktop running: started at once, the saved server kept
: > "$CALLS"
out=$(WAYLAND_DISPLAY=wayland-0 sh "$K" enable)
grep -q "playing now" <<<"$out" || fail "enable with a display: $out"
grep -q "systemctl --user restart tapkvm-client.service" "$CALLS" || fail "the service was not started"
[ "$(cat "$E")" = "TAPKVM_KIOSK_SERVER=10.0.0.9" ] || fail "enable without a name must keep the saved server"; ok

# ---- status: on, and whether the client plays
[ "$(sh "$K" status | head -1)" = on ] || fail "status after enable"
FAKE_RUNNING="--fullscreen" sh "$K" status | grep -q "player: the client, full screen" || fail "status does not see the client"
sh "$K" status | grep -q "player: none running" || fail "status with nothing running"; ok

# ---- play: the client, full screen, with the server the service passes or
# the one saved (also when run by hand, without the service's environment)
: > "$CALLS"
out=$(WAYLAND_DISPLAY=wayland-0 TAPKVM_KIOSK_SERVER=10.0.0.9 sh "$K")
grep -qx "client --fullscreen 10.0.0.9" "$CALLS" || fail "play: $(cat "$CALLS")"
grep -q "plays 10.0.0.9 in $T/bin/client" <<<"$out" || fail "play message: $out"
: > "$CALLS"
sh "$K" >/dev/null
grep -qx "client --fullscreen 10.0.0.9" "$CALLS" || fail "the saved server was not read: $(cat "$CALLS")"
: > "$CALLS"
sh "$K" other.box >/dev/null
grep -qx "client --fullscreen other.box" "$CALLS" || fail "a server given here: $(cat "$CALLS")"; ok

# ---- D144: the bare hardware player is gone; a screen set to it plays the
# client and says so, with what to remove
echo "TAPKVM_KIOSK_PLAYER=hardware" >> "$E"
: > "$CALLS"
out=$(sh "$K")
grep -qx "client --fullscreen 10.0.0.9" "$CALLS" || fail "with the hardware player chosen: $(cat "$CALLS")"
{ grep -q "TAPKVM_KIOSK_PLAYER=hardware: the hardware player was removed in 1.0.15" <<<"$out" && grep -q "remove the line from $E" <<<"$out"; } || fail "$out"
printf 'TAPKVM_KIOSK_SERVER=10.0.0.9\n' > "$E"; ok

# ---- a quit (exit 0) is not a failure and says how to start again; a failure passes through
out=$(FAKE_EXIT=0 sh "$K") || fail "a quit must exit 0 (no restart)"
grep -q "systemctl --user restart tapkvm-client.service" <<<"$out" || fail "the quit message: $out"
if FAKE_EXIT=1 sh "$K" >/dev/null; then fail "the launcher hid the client's failure"; fi; ok

# ---- D198: the client ends with 86 after an update: the new program starts at once,
# in the same run of the launcher (its service then never loses the screen)
# The stand-in ends each start with the next code of $T/codes (then: 0, a quit).
cat > "$T/bin/client2" <<'EOF'
#!/bin/sh
echo "client2 kiosk=${TAPKVM_KIOSK:-} $*" >> "$CALLS"
code=$(sed -n 1p "$CODES"); sed -i 1d "$CODES"
exit "${code:-0}"
EOF
chmod 755 "$T/bin/client2"
export CODES="$T/codes" TAPKVM_KIOSK_PAUSE=0
starts() { grep -c "^client2 " "$CALLS" || true; }
run2() { : > "$CALLS"; printf '%s\n' "$@" > "$CODES"; TAPKVM_CLIENT_BIN="$T/bin/client2" sh "$K"; }
out=$(run2 86 86 0) || fail "a restart after an update must end like the last start: $out"
[ "$(starts)" = 3 ] || fail "after an update the new program did not start: $(cat "$CALLS")"
[ "$(sort -u "$CALLS")" = "client2 kiosk=1 --fullscreen 10.0.0.9" ] || fail "the same box, and the client knows its launcher: $(cat "$CALLS")"
grep -q "quit; not started again" <<<"$out" || fail "a quit after an update: $out"; ok

# ---- D198: a new version that fails at once: three tries, then the old one is back
cp "$T/bin/client2" "$T/good"
# shellcheck disable=SC2016  # the written script expands these
bad() { printf '#!/bin/sh\necho "bad" >> "$CALLS"\nexit %s\n' "$1" > "$T/bin/client2"; cp "$T/good" "$T/bin/client2.old"; }
bad 1
out=$(run2 0) || fail "the old version did not come back: $out"
[ "$(cat "$CALLS")" = "$(printf 'bad\nbad\nbad\nclient2 kiosk=1 --fullscreen 10.0.0.9')" ] || fail "tries: $(cat "$CALLS")"
{ [ ! -e "$T/bin/client2.old" ] && cmp -s "$T/good" "$T/bin/client2"; } || fail "the old program is not in its place"
grep -q "the version before the update is back" <<<"$out" || fail "$out"
# One that the system cannot run at all (126, 127): no second try. Also through a link.
bad 127; ln -sf client2 "$T/bin/linked"
: > "$CALLS"; : > "$CODES"; TAPKVM_CLIENT_BIN="$T/bin/linked" sh "$K" >/dev/null || fail "through a link"
[ "$(grep -c bad "$CALLS")" = 1 ] && [ "$(starts)" = 1 ] || fail "a program that cannot start: $(cat "$CALLS")"
# Each try waits: a broken version never loops fast.
bad 1; began=$(date +%s); TAPKVM_KIOSK_PAUSE=1 run2 0 >/dev/null
[ $(($(date +%s) - began)) -ge 3 ] || fail "no wait between the tries"
# Without an old version, a failure is the service's to handle (Restart=on-failure).
if run2 1 >/dev/null; then fail "a failure was hidden"; fi
[ "$(starts)" = 1 ] || fail "a failure with no update: $(cat "$CALLS")"
unset TAPKVM_KIOSK_PAUSE; ok

# ---- Wi-Fi power saving on (NetworkManager's default): status says so,
# with the fix. On a Pi 3B it stalled video and SSH for seconds at a time.
cat > "$T/bin/nmcli" <<'EOF2'
#!/bin/sh
case "$*" in
  *"connection show --active"*) printf 'Home:802-11-wireless\nlo:loopback\n' ;;
  *"802-11-wireless.powersave connection show Home"*) echo "${FAKE_PS:-0}" ;;
esac
EOF2
chmod 755 "$T/bin/nmcli"
mkdir -p "$T/nm"; export TAPKVM_NM_CONF_DIR="$T/nm"
sh "$K" status | grep -q "Wi-Fi power saving is on" || fail "status did not warn about Wi-Fi power saving"
FAKE_PS=3 sh "$K" status | grep -q "Wi-Fi power saving is on" || fail "status did not warn with power saving set on"
! FAKE_PS=2 sh "$K" status | grep -q "power saving" || fail "warned with power saving off for this connection"
printf '[connection]\nwifi.powersave = 2\n' > "$T/nm/tapkvm-wifi-powersave.conf"
! sh "$K" status | grep -q "power saving" || fail "warned with power saving off for every connection"
rm -f "$T/nm/tapkvm-wifi-powersave.conf" "$T/bin/nmcli"
! sh "$K" status | grep -q "power saving" || fail "warned without NetworkManager"; ok

# ---- disable removes everything it wrote
: > "$CALLS"
[ "$(sh "$K" disable)" = "tapkvm-client-kiosk: off" ] || fail "disable"
[ ! -e "$U" ] && [ ! -e "$A" ] || fail "disable left the service or the autostart entry"
grep -q "systemctl --user stop tapkvm-client.service" "$CALLS" || fail "disable did not stop the service"
[ "$(sh "$K" status)" = off ] || fail "status after disable"; ok

# ---- D144: a screen set up by 1.0.14 (tapkvm-viewer.service, viewer-kiosk.env)
# keeps working after the update, and enable moves it to the new names
OU="$C/systemd/user/tapkvm-viewer.service"; OE="$C/tapkvm/viewer-kiosk.env"
rm -f "$E"
printf '[Service]\nEnvironmentFile=-%s\nExecStart=/usr/bin/tapkvm-viewer-kiosk\n' "$OE" > "$OU"
printf '[Desktop Entry]\nExec=sh -c '"'"'systemctl --user restart tapkvm-viewer.service'"'"'\n' > "$A"
printf 'TAPKVM_KIOSK_SERVER=10.0.0.5\nTAPKVM_KIOSK_PLAYER=viewer\n' > "$OE"
[ "$(sh "$K" status | head -1)" = on ] || fail "a 1.0.14 screen is not on"
: > "$CALLS"; sh "$K" >/dev/null
grep -qx "client --fullscreen 10.0.0.5" "$CALLS" || fail "a 1.0.14 screen's saved server: $(cat "$CALLS")"
sh "$K" enable >/dev/null
[ ! -e "$OU" ] && [ -f "$U" ] || fail "enable did not move the service to tapkvm-client.service"
{ [ ! -e "$OE" ] && grep -qx "TAPKVM_KIOSK_SERVER=10.0.0.5" "$E" && grep -qx "TAPKVM_KIOSK_PLAYER=viewer" "$E"; } || fail "enable did not move the settings: $(cat "$E" 2>&1)"
grep -q "restart tapkvm-client.service" "$A" || fail "the autostart entry still starts the old service"
grep -q "systemctl --user disable --now tapkvm-viewer.service" "$CALLS" || fail "the old service was not stopped"; ok
# disable also takes away a 1.0.14 service that was never moved
printf '[Service]\nExecStart=/usr/bin/tapkvm-viewer-kiosk\n' > "$OU"
sh "$K" disable >/dev/null
[ ! -e "$OU" ] && [ ! -e "$U" ] && [ ! -e "$A" ] || fail "disable left a service"; ok

# ---- without the client it says so
if TAPKVM_CLIENT_BIN="$T/bin/none" sh "$K" status 2>"$T/err"; then fail "ran without a client"; fi
grep -q "the client (tapkvm-client) is not installed" "$T/err" || fail "$(cat "$T/err")"; ok

echo "full-screen launcher: $n checks passed"
