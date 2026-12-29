#!/usr/bin/env bash
# A backup of one box, restored for real on another one, with systemd running
# as PID 1 (D108): the service stops, the files are replaced, it starts again.
# Two throwaway containers: an older box (the published server) with its own
# HTTPS port, host name, board setting, installer choices and user, and a new
# box with this build. Checked:
#   - a wrong passphrase and a damaged file change nothing;
#   - the backup of the older box comes back: users, certificate, host name, port;
#   - what describes the hardware stays: the board and the installer's choices;
#   - a second restore keeps the accounts of this box (identity "keep");
#   - a service that cannot start puts everything back.
#
#   scripts/test-restore.sh OLD_SERVER [IMAGE]     (default debian:13)
#     OLD_SERVER  the published server: its amd64 .deb, or the program
# Env: TAPKVM_SYSTEMD_BINARY  this build (default dist/prod/bin/linux-x86_64/tapkvm-server)
# Needs Docker, curl and jq. Not --privileged, as scripts/test-systemd-install.sh.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ $# -ge 1 ] || { sed -n '2,20p' "$0"; exit 2; }
OLD=$(realpath "$1"); IMG=${2:-debian:13}; cd "$ROOT"
# shellcheck source=scripts/lib/pkg-cache.sh
source scripts/lib/pkg-cache.sh
# shellcheck source=scripts/lib/systemd-image.sh
source scripts/lib/systemd-image.sh
# shellcheck disable=SC2034  # read by systemd_image
LIST=scripts/lib/distro-images.txt
NEW=$(realpath "${TAPKVM_SYSTEMD_BINARY:-dist/prod/bin/linux-x86_64/tapkvm-server}")
W=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-restore.XXXXXX"); A=tapkvm-restore-old-$$; B=tapkvm-restore-new-$$
case "$OLD" in *.deb) dpkg-deb -x "$OLD" "$W/old"; OLD=$(find "$W/old" -name tapkvm-server -type f -perm -100 | head -1) ;; esac
# shellcheck disable=SC2329  # the trap calls it
cleanup() { docker rm -f "$A" "$B" >/dev/null 2>&1 || true; rm -rf "$W"; }
trap cleanup EXIT
fail=0
ok() { printf '  \033[32m✔\033[0m %s\n' "$1"; }
bad() { printf '  \033[31m✘ %s\033[0m\n' "$1"; fail=1; }
yes() { local good=$1 not=$2; shift 2; if "$@"; then ok "$good"; else bad "$not"; fi; }   # yes GOOD BAD COMMAND...
expect() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: got \"$2\", want \"$3\""; fi; }
PW="restore-test-$RANDOM-$RANDOM-Aa"; PASS="a passphrase of the restore test"

box() {   # box NAME BINARY HOSTNAME: a container with the server installed
  docker run -d --name "$1" --hostname "$3" --platform linux/amd64 --cgroupns=private -e container=docker --cap-add SYS_ADMIN \
    --security-opt apparmor=unconfined --security-opt seccomp=unconfined --tmpfs /run --tmpfs /run/lock \
    ${PKGCACHE_ARGS[@]+"${PKGCACHE_ARGS[@]}"} -v "$ROOT":/src:ro -v "$2":/src-bin/tapkvm-server:ro "$TAG" \
    sh -c 'mount -o remount,rw /sys/fs/cgroup && exec /usr/lib/systemd/systemd' >/dev/null
  docker exec "$1" sh -c 'grep -q " /proc/sys ro," /proc/self/mountinfo' || { echo "the container can write the kernel's settings"; return 1; }
  # Docker mounts this file: a restore could not replace it. Only this container sees the change.
  docker exec "$1" sh -c "umount /etc/hostname && echo $3 > /etc/hostname"
  for _ in $(seq 60); do
    case "$(docker exec "$1" systemctl is-system-running 2>/dev/null || true)" in running|degraded) break ;; *) sleep 1 ;; esac
  done
  docker exec -e PKGCACHE_PRELUDE="$PKGCACHE_PRELUDE" "$1" bash -c '
    set -e; eval "$PKGCACHE_PRELUDE"; mkdir -p /tapkvm/bin
    for d in scripts deploy distros boards packaging docs; do cp -r "/src/$d" /tapkvm/; done
    cp /src/LICENSE /tapkvm/; cp /src-bin/tapkvm-server /tapkvm/bin/
    /tapkvm/scripts/setup.sh --yes --binary /tapkvm/bin/tapkvm-server --no-zsh --no-security-tools > /tmp/setup.log 2>&1 || { tail -30 /tmp/setup.log; exit 1; }'
}
ip_of() { docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$1"; }
answers() { for _ in $(seq "${2:-60}"); do curl -skf --max-time 3 "$1/api/info" >/dev/null 2>&1 && return 0; sleep 1; done; return 1; }
# login URL USER: a session in $W/cj with the CSRF token in CSRF, elevated
login() {
  U=$1; rm -f "$W/cj"
  CSRF=$(curl -sk -c "$W/cj" -H 'content-type: application/json' -d "{\"username\":\"$2\",\"password\":\"$PW\"}" "$U/api/login" | jq -r '.csrf // empty')
  [ -n "$CSRF" ] || return 1
  post /api/elevate "{\"password\":\"$PW\"}" >/dev/null
}
post() { curl -sk -b "$W/cj" -c "$W/cj" -H 'content-type: application/json' -H "x-csrf-token: $CSRF" -d "$2" "$U$1"; }
get() { curl -sk -b "$W/cj" "$U$1"; }
backup() {   # backup FILE: make one by hand and download it
  local n=""
  post /api/backups '{}' >/dev/null
  for _ in $(seq 60); do n=$(get /api/backups | jq -r 'select(.running == null) | .backups[0].name // empty'); [ -n "$n" ] && break; sleep 1; done
  [ -n "$n" ] && curl -skf -b "$W/cj" "$U/api/backups/download?name=$n" -o "$1"
}
prepare() {  # prepare FILE PASSPHRASE: the answer of the check
  curl -sk -b "$W/cj" -H "x-csrf-token: $CSRF" -H 'content-type: application/octet-stream' -H "x-backup-passphrase: $2" --data-binary @"$1" "$U/api/system/restore"
}
apply() {    # apply TOKEN IDENTITY: start it, then wait until the helper ends
  post /api/backups/restore/apply "{\"token\":\"$1\",\"identity\":\"$2\"}" >/dev/null
  for _ in $(seq 150); do
    docker exec "$B" journalctl -u tapkvm-netd --since "@$T0" --no-pager -o cat | grep -qE 'restore applied|restore failed' && break; sleep 1
  done
  docker exec "$B" journalctl -u tapkvm-netd --since "@$T0" --no-pager -o cat | sed 's/\x1b\[[0-9;]*m//g' | grep -oE 'restore applied|restore failed.*' | tail -1
}
fp() { docker exec "$1" tapkvm-server fingerprint 2>/dev/null; }
conf() { docker exec "$1" sed -n "s/^$2 *= *//p" /etc/tapkvm/config.toml | head -1; }

pkgcache_args "$IMG"
PKGCACHE_ARGS=("${PKGCACHE_ARGS[@]/:\/var/-restore:/var}")   # its own cache: another test can run now
TAG=$(systemd_image "$IMG")
echo "== two boxes"
# One after the other: they share the package cache, which apt locks.
box "$A" "$OLD" old-box; box "$B" "$NEW" new-box
docker exec "$A" sh -c 'sed -i "s/^https_port *=.*/https_port = 8443/; s/^id = \"auto\"/id = \"raspberrypi\/pi-4\"/" /etc/tapkvm/config.toml
  sed -i "s/^SERIAL_ADAPTER=.*/SERIAL_ADAPTER=1/" /etc/tapkvm/install.env; systemctl restart tapkvm-netd tapkvm-server'
for b in "$A" "$B"; do docker exec "$b" tapkvm-server admin user add "tester-$([ "$b" = "$A" ] && echo old || echo new)" --role admin --password "$PW" >/dev/null; done
OLDURL="https://$(ip_of "$A"):8443"; NEWIP=$(ip_of "$B")
answers "$OLDURL"; answers "https://$NEWIP"
echo "  old: $(docker exec "$A" tapkvm-server --version), new: $(docker exec "$B" tapkvm-server --version)"
login "$OLDURL" tester-old; post /api/backups/recovery "{\"passphrase\":\"$PASS\"}" >/dev/null
backup "$W/old.tapkvmbak" && ok "backup of the older box made and downloaded"
ENV0=$(docker exec "$B" cat /etc/tapkvm/install.env)

echo "== a check changes nothing"
login "https://$NEWIP" tester-new
prepare "$W/old.tapkvmbak" "not the passphrase" > "$W/r"; expect "a wrong passphrase is refused" "$(jq -r '.token // "none"' "$W/r")" none
head -c $(( $(stat -c %s "$W/old.tapkvmbak") - 100 )) "$W/old.tapkvmbak" > "$W/cut"
prepare "$W/cut" "$PASS" > "$W/r"; expect "a cut-off file is refused" "$(jq -r '.token // "none"' "$W/r")" none
expect "the box still answers" "$(curl -sk -o /dev/null -w '%{http_code}' "https://$NEWIP/api/info")" 200

FP0=$(fp "$B")
restore() {  # restore URL USER IDENTITY: sign in, check the backup, apply it; prints how it ended
  login "$1" "$2" || { echo "no sign-in at $1"; return; }
  prepare "$W/old.tapkvmbak" "$PASS" > "$W/r"
  T0=$(date +%s); apply "$(jq -r .token "$W/r")" "$3"
}
signs_in() { yes "$2 signs in" "$2 cannot sign in" login "$1" "$2"; }

echo "== a service that cannot start with the restored files"
docker exec "$B" sh -c 'mkdir -p /etc/systemd/system/tapkvm-server.service.d
  printf "[Service]\nExecStartPre=/bin/sh -c \"! grep -q ^https_port.*8443 /etc/tapkvm/config.toml\"\n" > /etc/systemd/system/tapkvm-server.service.d/test.conf; systemctl daemon-reload'
end=$(restore "https://$NEWIP" tester-new backup)
case "$end" in "restore failed"*) ok "it ends with: $(cut -c1-150 <<<"$end")" ;; *) bad "the restore ended with \"$end\"" ;; esac
yes "the box answers again on its own port" "the box does not answer on its own port" answers "https://$NEWIP" 60
expect "its certificate is back" "$(fp "$B")" "$FP0"
expect "its host name is back" "$(docker exec "$B" cat /etc/hostname)" new-box
signs_in "https://$NEWIP" tester-new
docker exec "$B" sh -c 'rm /etc/systemd/system/tapkvm-server.service.d/test.conf; systemctl daemon-reload'

echo "== the settings of the backup, with the accounts of this box"
expect "the restore ends well" "$(restore "https://$NEWIP" tester-new keep)" "restore applied"
yes "it answers on the port of the backup" "no answer on the port of the backup" answers "https://$NEWIP:8443" 20
expect "the certificate is the backup's" "$(fp "$B")" "$(fp "$A")"
yes "the check said so" "the check did not name the other certificate" grep -q "the certificate changes to that of the backup" "$W/r"
signs_in "https://$NEWIP:8443" tester-new
if login "https://$NEWIP:8443" tester-old; then bad "a user of the backup came along"; else ok "no user of the backup came along"; fi

echo "== everything of the older box"
expect "the restore ends well" "$(restore "https://$NEWIP:8443" tester-new backup)" "restore applied"
jq -c '.report | {version, board, host, kept_settings, warnings}' "$W/r"
yes "it answers on the port of the backup" "no answer on the port of the backup" answers "https://$NEWIP:8443" 20
expect "the certificate is the older box's" "$(fp "$B")" "$(fp "$A")"
expect "the host name is the older box's" "$(docker exec "$B" cat /etc/hostname)" old-box
expect "the board setting is this box's" "$(conf "$B" id)" '"auto"'
expect "the installer's choices are this box's" "$(docker exec "$B" cat /etc/tapkvm/install.env)" "$ENV0"
signs_in "https://$NEWIP:8443" tester-old
yes "both services run" "a service does not run" docker exec "$B" systemctl is-active --quiet tapkvm-netd tapkvm-server
[ "$fail" = 0 ] || docker exec "$B" journalctl -u tapkvm-server -u tapkvm-netd -p warning --no-pager -o cat | sed 's/\x1b\[[0-9;]*m//g' | cut -c1-220 | sort | uniq -c | head -25
exit $fail
