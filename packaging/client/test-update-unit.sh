#!/usr/bin/env bash
# Run INSIDE a container with systemd by scripts/test-client-update-unit.sh (D198), as root.
#   /in/old, /in/new  the packages of this version and of a newer one
#   /in/releases      stand-ins for GitHub, /in/key the release key of this test
#   OLD, NEW          the two versions
set -euo pipefail
fail() {
  echo "FAIL: $*"; echo "-- the service said:"; journalctl -u tapkvm-client-update.service --no-pager -n 40 -o cat | sed 's/^/   /'
  exit 1
}
ok() { echo "    ok: $*"; }
S=tapkvm-client-update.service P=tapkvm-client-update.path T=tapkvm-client-update.timer
RUN=/run/tapkvm-client VAR=/var/lib/tapkvm-client-update
if command -v dpkg >/dev/null; then
  OLDPKG=$(echo /in/old/tapkvm-client_*.deb) NEWPKG=$(echo /in/new/tapkvm-client_*.deb) SLOW=/in/slow.deb
  add() { DEBIAN_FRONTEND=noninteractive dpkg -i "$1"; }
  remove() { dpkg -P tapkvm-client; }
  version() { dpkg-query -W -f '${db:Status-Status} ${Version}' tapkvm-client; }
  has() { [ "$(dpkg-query -W -f '${db:Status-Status}' "$1" 2>/dev/null)" = installed ]; }
  WANT="installed "
else
  OLDPKG=$(echo /in/old/tapkvm-client-[0-9]*.rpm) NEWPKG=$(echo /in/new/tapkvm-client-[0-9]*.rpm) SLOW=/in/slow.rpm
  add() { rpm -U --oldpackage --replacepkgs "$1"; }
  remove() { rpm -e tapkvm-client; }
  version() { rpm -q --qf '%{VERSION}' tapkvm-client; }
  has() { rpm -q "$1" >/dev/null 2>&1; }
  WANT=""
  # No network here, and dnf stops when it cannot reach a repository.
  sed -i 's/^enabled=1/enabled=0/' /etc/yum.repos.d/*.repo
fi
# The commands of a normal user.
person() { systemd-run --quiet --wait --pipe --uid=person bash -c "$1" < /dev/null; }
ask() { person ": <>$RUN/ask"; }
state() { cat $RUN/state 2>/dev/null || true; }
# The service ends a minute after its work. The test does not wait for that.
end() { timeout 60 systemctl stop $S 2>/dev/null || fail "the service does not stop"; }
# Wait for a new end of the service, at most 90 s.
answer() {
  local before=$1 s
  for _ in $(seq 180); do
    s=$(state)
    if [ "$s" != "$before" ] && [[ "$s" == *'"done":true'* ]]; then echo "$s"; return 0; fi
    sleep 0.5
  done
  echo "no answer (last: $(state))"
}
release() { # release NAME: what GitHub has now
  mkdir -p /etc/systemd/system/$S.d
  printf '[Service]\nEnvironment=TAPKVM_TEST_RELEASE=/in/releases/%s TAPKVM_TEST_RELEASE_KEY=%s\n' "$1" "$(cat /in/key)" > /etc/systemd/system/$S.d/test.conf
  systemctl daemon-reload
}
on() { # the scripts of the package start it and do not wait
  for _ in $(seq 20); do ! systemctl is-active --quiet $P || return 0; sleep 0.25; done
  fail "the service is not on"
}
old() { # the old version again, with the test client in it
  end; add "$OLDPKG" > /tmp/old.log 2>&1 || { cat /tmp/old.log; fail "installing $OLD"; }
  install -m 0755 /in/test-client /usr/bin/tapkvm-client
  on
}
is() { [ "$(version)" = "$WANT$1" ] || fail "$(version) is installed, not $1 ($2)"; }

release good
add "$OLDPKG" > /tmp/old.log 2>&1 || { cat /tmp/old.log; fail "installing $OLD"; }
on; systemctl is-enabled --quiet $P || fail "the service is not on after the install"
systemctl is-enabled --quiet $T || fail "the timer for a repair is not on after the install"
[ "$(stat -c '%F %a %U' $RUN/ask)" = "fifo 666 root" ] || fail "the pipe: $(stat -c '%F %a %U' $RUN/ask)"
[ "$(stat -c '%a %U' $RUN) $(stat -c '%a %U' $VAR)" = "755 root 700 root" ] || fail "the folders: $(stat -c '%a %U' $RUN $VAR)"
said=$(systemd-analyze verify /usr/lib/systemd/system/$P /usr/lib/systemd/system/$T /usr/lib/systemd/system/$S 2>&1 | grep tapkvm || true)
[ -z "$said" ] || fail "systemd-analyze verify: $said"
ok "on after the install"

# The production client: the test key is nothing to it (and there is no network here).
b=$(state); ask; s=$(answer "$b")
[[ "$s" == *"could not be fetched"* ]] || fail "the production client: $s"
is "$OLD" "production client"
ok "the production client does not take the test release"

old
for c in "rm -f $RUN/ask" "mv $RUN/ask $RUN/x" "ln -s /etc/shadow $RUN/x" "echo x > $RUN/state" "ls $VAR" "touch $VAR/installing" \
         "systemctl start $S" "tapkvm-client package-update"; do
  if person "$c" >/dev/null 2>&1; then fail "a user can: $c"; fi
done
ok "a user can only ask"

for r in other:"not signed" old:"the release has" inside:"inside the package"; do
  release "${r%%:*}"; b=$(state)
  # What a user writes into the pipe is not read.
  person "timeout 1 bash -c 'exec 3<>$RUN/ask; echo ../../etc/passwd >&3'" || true
  s=$(answer "$b"); [[ "$s" == *"${r#*:}"* ]] || fail "release '${r%%:*}': $s"
  is "$OLD" "release ${r%%:*}"
  [ -z "$(ls -A $VAR)" ] || fail "left in $VAR: $(ls -A $VAR)"
  end; ok "refused: ${r%%:*} (${r#*:}…)"
done

# Another install has the lock for 25 seconds. The service waits, and installs.
release good
add $SLOW > /tmp/slow.log 2>&1 & slow=$!
sleep 2; b=$(state); ask
s=$(answer "$b"); wait $slow || fail "the other install: $(cat /tmp/slow.log)"
[[ "$s" == *"version $NEW is installed"* ]] || fail "with the lock taken: $s"
is "$NEW" "lock"; has slow || fail "the other package is not installed"
[ -z "$(ls -A $VAR)" ] || fail "left in $VAR: $(ls -A $VAR)"
on
ok "waited for the other install, then installed $NEW"

# Asked again: once a minute, and never so often that systemd gives up.
for _ in $(seq 30); do ask; done
systemctl is-active --quiet $P || fail "many wishes turned the service off"
ok "many wishes do nothing"

installing() { for _ in $(seq 60); do [ ! -e $VAR/installing ] || return 0; sleep 0.25; done; fail "no install started: $(state)"; }
# Stopped in the middle (a shutdown does this too): the install ends first.
# At any moment of it: the scripts of the package use systemd too.
for wait in 0 1 2; do
  old; ask; installing; sleep $wait; end
  is "$NEW" "stopped"
  [[ "$(state)" == *"version $NEW is installed"* ]] || fail "stopped: $(state)"
  sleep 1; ! systemctl is-active --quiet $S || fail "it started again after the stop"
  on
done
ok "a stop waits for the end of the install"

# Killed in the middle, as by a power cut. At the next start of the computer, the timer sees the
# mark that is left, and the service repairs. The timer is started here as that start does it.
old; ask; installing; sleep 2
systemctl kill -s KILL $S 2>/dev/null || true
[ -e $VAR/installing ] || fail "no mark is left after the kill"
sleep 1; ! systemctl is-active --quiet $S || fail "it runs although nobody asked"
systemctl start $T
for _ in $(seq 120); do [ -e $VAR/installing ] || break; sleep 0.5; done
[ ! -e $VAR/installing ] || fail "the mark is still there"
for _ in $(seq 40); do [ "$(version)" != "$WANT$NEW" ] || break; sleep 0.5; done
is "$NEW" "killed"
ok "a killed install is finished"

# Turned off by the admin.
old; systemctl disable --now $P >/dev/null 2>&1; b=$(state)
ask; sleep 3
if [ "$(state)" != "$b" ] || systemctl is-active --quiet $S; then fail "it works although it is off"; fi
add "$NEWPKG" >/dev/null 2>&1
if systemctl is-enabled --quiet $P || systemctl is-enabled --quiet $T || systemctl is-active --quiet $P; then fail "an upgrade turned it on again"; fi
ok "off stays off after an upgrade"

systemctl enable --now $P >/dev/null 2>&1
remove > /tmp/rm.log 2>&1 || { cat /tmp/rm.log; fail "removal"; }
for f in $RUN $VAR /usr/lib/systemd/system/$P /usr/lib/systemd/system/$S /etc/systemd/system/multi-user.target.wants/$P /etc/systemd/system/multi-user.target.wants/$T; do
  [ ! -e "$f" ] && [ ! -L "$f" ] || fail "$f left after the removal"
done
! systemctl is-active --quiet $P || fail "still active after the removal"
ok "nothing left after the removal"
