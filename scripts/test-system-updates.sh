#!/usr/bin/env bash
# The system updates (D197) with the real package managers and the real systemd, in
# unprivileged containers (Debian 13: apt; Fedora 44: dnf). The root helper runs as its
# own unit (deploy/tapkvm-netd.service) and is asked over its socket, as the server does.
# A local repository offers version 2.0 of small test packages. Then:
#   - a run refuses to start while another program holds the package manager;
#   - the run is a unit of its own: a restart of the helper leaves it alone, and a second
#     run, a restart of the device and an update of TapKVM are refused meanwhile;
#   - a run killed in the middle of an installation is reported as interrupted, and the
#     next run repairs it and ends "done";
#   - that run also repairs what a power cut between two packages leaves. On apt, a program
#     is unpacked and the library of exactly its version is not. On dnf, the new library is
#     there beside the old one, and the repository already has a still newer version;
#   - after it, the outdated package has version 2.0 and the config file that the admin
#     changed, the package that nothing needs is gone, the list of changes and the log are there;
#   - the TapKVM package and the package that the admin holds back keep version 1.0,
#     and no hold or pin of ours stays;
#   - the state of the system's own automatic updates is read.
#
#   scripts/test-system-updates.sh [image…]     (default: debian:13 fedora:44)
# Env: TAPKVM_SYSTEMD_BINARY  the x86-64 server (default dist/prod/bin/linux-x86_64/tapkvm-server)
# Needs Docker and the network: the containers download packages.
set -euo pipefail
cd "$(dirname "$0")/.."
BIN=${TAPKVM_SYSTEMD_BINARY:-dist/prod/bin/linux-x86_64/tapkvm-server}
[ -x "$BIN" ] || { echo "error: $BIN missing (scripts/build-all.sh linux-x86_64)" >&2; exit 2; }
IMAGES=("$@")
[ ${#IMAGES[@]} -gt 0 ] || IMAGES=(debian:13 fedora:44)
c="tapkvm-system-updates-$$"
trap 'docker rm -f "$c" >/dev/null 2>&1 || true' EXIT

for img in "${IMAGES[@]}"; do
  echo "==> $img"
  # Units that change the kernel of this computer are masked, as in test-systemd-install.sh.
  docker run -d --name "$c" --platform linux/amd64 --cgroupns=private -e container=docker --cap-add SYS_ADMIN \
    --security-opt apparmor=unconfined --security-opt seccomp=unconfined --tmpfs /run --tmpfs /run/lock \
    -v "$PWD/deploy":/deploy:ro -v "$(realpath "$BIN")":/server:ro "$img" \
    sh -c 'if command -v apt-get >/dev/null; then
        apt-get -qq update >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get -qq install -y systemd dbus python3-minimal dpkg-dev unattended-upgrades >/dev/null
      else
        dnf -y -q install systemd python3 rpm-build createrepo_c dnf5-plugin-automatic >/dev/null
      fi && systemctl mask systemd-binfmt.service proc-sys-fs-binfmt_misc.automount proc-sys-fs-binfmt_misc.mount systemd-sysctl.service \
        apt-daily.service apt-daily-upgrade.service >/dev/null 2>&1; \
      mount -o remount,rw /sys/fs/cgroup && exec /usr/lib/systemd/systemd' >/dev/null
  for _ in $(seq 300); do
    docker exec "$c" sh -c 'test -S /run/systemd/private' 2>/dev/null && break
    sleep 1
  done
  docker exec "$c" sh -c 'grep -q " /proc/sys ro," /proc/self/mountinfo' || { docker logs "$c" 2>&1 | tail -20; echo "FAIL: systemd did not start, or /proc/sys is writable in the container"; exit 1; }
  out=$(docker exec -i "$c" bash -s <<'IN'
set -euo pipefail
fail() {
  echo "FAIL: $*"
  tail -40 "$(ls -t /var/lib/tapkvm-updates/records/run-*.log 2>/dev/null | head -1)" 2>/dev/null || true
  journalctl -u tapkvm-netd -u tapkvm-system-updates --no-pager 2>/dev/null | tail -20
  exit 1
}
ok() { echo "    ok: $*"; }
command -v apt-get >/dev/null && PM=apt || PM=dnf

# ---- a repository with 1.0 and 2.0 of each test package
mkdir -p /repo /build; cd /build
if [ "$PM" = apt ]; then
  pkg() { # NAME VERSION: the config file differs in each version; slow-tool waits in its postinst while /slow exists
    # A file of its own: dpkg drops a package that another one replaces completely.
    local d=/build/$1-$2; mkdir -p "$d/DEBIAN" "$d/etc" "$d/usr/share/$1"; echo "$2" > "$d/usr/share/$1/version"
    printf 'Package: %s\nVersion: %s\nArchitecture: all\nMaintainer: Test <test@example.com>\nDescription: test package\n' "$1" "$2" > "$d/DEBIAN/control"
    [ "$1" != demo-app ] || echo "Depends: demo-lib (= $2)" >> "$d/DEBIAN/control"
    if [ "$1" = demo-tool ]; then echo "default of $2" > "$d/etc/demo-tool.conf"; echo /etc/demo-tool.conf > "$d/DEBIAN/conffiles"; fi
    if [ "$1" = slow-tool ]; then printf '#!/bin/sh\n[ ! -e /slow ] || { touch /in-postinst; sleep 300; }\n' > "$d/DEBIAN/postinst"; chmod 0755 "$d/DEBIAN/postinst"; fi
    dpkg-deb -b "$d" "/repo/$1_$2_all.deb" >/dev/null
  }
  version() { dpkg-query -W -f='${db:Status-Abbrev} ${Version}' "$1" 2>/dev/null || true; }
  V1="ii  1.0" V2="ii  2.0"
else
  pkg() {
    { printf 'Name: %s\nVersion: %s\nRelease: 1\nSummary: test\nLicense: MIT\nBuildArch: noarch\n' "$1" "$2"
      [ "$1" != demo-app ] || printf 'Requires: demo-lib = %s\n' "$2"
      printf '%%description\ntest\n%%install\nmkdir -p %%{buildroot}/etc\n'
      [ "$1" != demo-tool ] || printf 'echo "default of %s" > %%{buildroot}/etc/demo-tool.conf\n' "$2"
      # shellcheck disable=SC2016
      [ "$1" != slow-tool ] || printf '%%post\n[ ! -e /slow ] || { touch /in-postinst; sleep 300; }\n'
      printf '%%files\n'
      [ "$1" != demo-tool ] || printf '%%config(noreplace) /etc/demo-tool.conf\n'
    } > "$1.spec"
    rpmbuild -bb --define '_rpmdir /repo' "$1.spec" >/dev/null 2>&1
  }
  version() { rpm -q --qf '%{VERSION} ' "$1" 2>/dev/null | grep -v 'not installed' || true; }
  V1="1.0 " V2="2.0 "
fi
NAMES="demo-tool slow-tool held-tool old-lib tapkvm-server demo-lib demo-app"
for n in $NAMES; do pkg "$n" 1.0; done
if [ "$PM" = apt ]; then
  dpkg -i /repo/*_1.0_all.deb >/dev/null; apt-mark auto old-lib >/dev/null; apt-mark hold held-tool >/dev/null
else
  dnf -y -q install /repo/noarch/*-1.0-1.noarch.rpm >/dev/null; dnf -y -q mark dependency old-lib >/dev/null
  echo 'excludepkgs=held-tool' >> /etc/dnf/dnf.conf
fi
echo "changed by the admin" > /etc/demo-tool.conf
for n in demo-tool slow-tool held-tool tapkvm-server; do pkg "$n" 2.0; done
if [ "$PM" = apt ]; then
  publish() { (cd /repo && dpkg-scanpackages -m . > Packages 2>/dev/null); }
  publish
  echo 'deb [trusted=yes] file:/repo ./' > /etc/apt/sources.list.d/test.list
  # An administrator who prefers this repository, also for TapKVM.
  printf 'Package: *\nPin: origin ""\nPin-Priority: 1001\n' > /etc/apt/preferences.d/admin
else
  publish() { createrepo_c -q /repo; }
  publish
  printf '[test]\nname=test\nbaseurl=file:///repo\ngpgcheck=0\n' > /etc/yum.repos.d/test.repo
fi

# ---- the real helper
install -m 0755 /server /usr/local/bin/tapkvm-server
mkdir -p /etc/tapkvm /var/lib/tapkvm; touch /etc/tapkvm/config.toml
install -m 0644 /deploy/tapkvm-netd.service /etc/systemd/system/
systemctl daemon-reload; systemctl start tapkvm-netd || fail "the helper does not start"
cat > /usr/local/bin/ask <<'PY'
#!/usr/bin/python3
"""ask REQUEST-JSON [KEY…]: one request to the root helper; the answer, or the value at KEY."""
import json, socket, sys
s = socket.socket(socket.AF_UNIX); s.settimeout(120); s.connect("/run/tapkvm/netd.sock")
s.sendall(sys.argv[1].encode() + b"\n")
r = json.loads(s.makefile().readline())
v = r["data"] if r["ok"] else r["error"]
for k in sys.argv[2:]:
    v = v.get(k) if isinstance(v, dict) else None
print(v if isinstance(v, str) else json.dumps(v))
PY
chmod 0755 /usr/local/bin/ask
refused() { ask "{\"cmd\":\"$1\"}" refused code; }
run_status() { ask '{"cmd":"system_updates_status"}' run status; }
wait_end() { for _ in $(seq 900); do [ "$(ask '{"cmd":"system_updates_status"}' running)" = true ] || return 0; sleep 1; done; fail "the run does not end"; }
[ "$(ask '{"cmd":"system_updates_status"}' unsupported)" = null ] || fail "not supported here: $(ask '{"cmd":"system_updates_status"}')"

# ---- another program holds the package manager
if [ "$PM" = apt ]; then LOCK=/var/lib/dpkg/lock-frontend; else LOCK=/usr/lib/sysimage/rpm/.rpm.lock; fi
python3 -c 'import fcntl, sys, time
f = open(sys.argv[1], "a"); fcntl.lockf(f, fcntl.LOCK_EX); open("/locked", "w"); time.sleep(300)' "$LOCK" & holder=$!
for _ in $(seq 50); do [ -e /locked ] && break; sleep 0.1; done
[ "$(refused system_updates_start)" = pm_busy ] || fail "started beside another package manager: $(ask '{"cmd":"system_updates_check"}')"
[ ! -e /var/lib/tapkvm-updates/records/state.json ] || fail "a refused start counts as a run"
kill "$holder"; wait "$holder" 2>/dev/null || true
[ "$(refused system_updates_check)" = null ] || fail "cannot start: $(ask '{"cmd":"system_updates_check"}')"
ok "a busy package manager is refused, and that is no run"

# ---- a run, killed in the middle of an installation
touch /slow
first=$(ask '{"cmd":"system_updates_start"}' id)
[ "$first" != null ] || fail "did not start: $(ask '{"cmd":"system_updates_start"}')"
for _ in $(seq 900); do [ -e /in-postinst ] && break; [ "$(run_status)" = running ] || break; sleep 1; done
[ -e /in-postinst ] || fail "the run did not get to the installation: $(ask '{"cmd":"system_updates_status"}')"
[ "$(refused system_updates_start)" = running ] || fail "a second run started"
case "$(ask '{"cmd":"reboot"}')" in '[reboot.updates] '*) ;; *) fail "a restart is not refused during the run" ;; esac
U=$(systemctl show tapkvm-system-updates -p Nice -p IOSchedulingClass -p CPUWeight -p KillMode -p RuntimeMaxUSec -p TimeoutStopUSec)
for p in Nice=15 IOSchedulingClass=3 CPUWeight=20 KillMode=process RuntimeMaxUSec=infinity TimeoutStopUSec=30min; do
  grep -qx "$p" <<<"$U" || grep -qx "${p/=3/=idle}" <<<"$U" || fail "the unit has no $p: $U"
done
systemctl restart tapkvm-netd || fail "the helper does not start again"
[ "$(run_status)" = running ] || fail "a restart of the helper ended the run"
ok "the run is a quiet unit of its own, and nothing starts beside it"
systemctl kill --signal=KILL tapkvm-system-updates
for _ in $(seq 30); do [ "$(run_status)" = interrupted ] && break; sleep 1; done
[ "$(run_status)" = interrupted ] || fail "a killed run is not reported: $(ask '{"cmd":"system_updates_status"}')"
S=$(version slow-tool); [ "$S" != "$V2" ] || fail "the installation was not interrupted ($S)"
ok "a killed run is reported as interrupted (slow-tool: $S)"

# ---- the power fails between two packages that need each other in the same version
if [ "$PM" = apt ]; then
  pkg demo-lib 2.0; pkg demo-app 2.0; publish; VD=$V2
  dpkg --unpack /repo/demo-app_2.0_all.deb >/dev/null
  ! dpkg --configure demo-app >/dev/null 2>&1 || fail "dpkg alone repairs demo-app: this shows nothing"
else
  pkg demo-lib 2.0; mv /repo/noarch/demo-lib-2.0-1.noarch.rpm /build/
  pkg demo-lib 3.0; pkg demo-app 3.0; publish; VD="3.0 "
  rpm -i --nodeps --force /build/demo-lib-2.0-1.noarch.rpm
  dnf -q repoquery --duplicates --qf '%{name}\n' | grep -x demo-lib >/dev/null || fail "demo-lib is not there twice: this shows nothing"
fi

# ---- the next run repairs it
rm -f /slow
second=$(ask '{"cmd":"system_updates_start"}' id)
[ "$second" != null ] && [ "$second" -gt "$first" ] || fail "the next run did not start: $(ask '{"cmd":"system_updates_check"}')"
wait_end
[ "$(run_status)" = done ] || fail "the next run: $(ask '{"cmd":"system_updates_status"}')"
[ "$(version slow-tool)" = "$V2" ] || fail "slow-tool is not repaired: $(version slow-tool)"
[ "$(version demo-tool)" = "$V2" ] || fail "demo-tool: $(version demo-tool)"
for n in demo-app demo-lib; do [ "$(version $n)" = "$VD" ] || fail "$n is not repaired: '$(version $n)'"; done
if [ "$PM" = apt ]; then [ -z "$(dpkg --audit)" ] || fail "dpkg --audit: $(dpkg --audit)"; fi
[ "$(cat /etc/demo-tool.conf)" = "changed by the admin" ] || fail "the config file of the admin was replaced"
[ -z "$(version old-lib)" ] || fail "old-lib is still there"
ok "the next run repairs it, updates, keeps the config file and removes what nothing needs"
echo "    $(ask '{"cmd":"system_updates_status"}' run message)"
[ "$(version tapkvm-server)" = "$V1" ] || fail "the TapKVM package was changed: $(version tapkvm-server)"
[ "$(version held-tool | sed 's/^hi /ii /')" = "$V1" ] || fail "the package that the admin holds back was changed: $(version held-tool)"
if [ "$PM" = apt ]; then
  [ "$(apt-mark showhold)" = held-tool ] || fail "holds: $(apt-mark showhold)"
  # Not grep -q: apt fails when nobody reads the rest.
  apt-get -s full-upgrade | grep '^Inst tapkvm-server' >/dev/null || fail "something of ours still holds TapKVM back"
else
  # It ends with 100 when there are updates.
  { dnf -q check-update tapkvm-server || true; } | grep -q '2\.0' || fail "something of ours still holds TapKVM back"
fi
ok "TapKVM and the held package stay at 1.0, and nothing of ours stays behind"

# ---- the records: this run's changes, and the log
python3 - "$second" <<'PY' || fail "the records"
import json, os, subprocess, sys
ask = lambda q: json.loads(subprocess.check_output(["ask", json.dumps(q)]))
st = ask({"cmd": "system_updates_status"})
run, log = st["run"], ask({"cmd": "system_updates_log"})
assert run["id"] == int(sys.argv[1]) == log["id"], (run["id"], log["id"])
change = {c["name"].split(".")[0]: (c.get("old"), c.get("new")) for c in run["changes"]}
assert change["old-lib"][0][:3] == "1.0" and change["old-lib"][1] is None, change
# Also what the killed run had already installed.
for n in ("demo-tool", "slow-tool"):
    assert [v[:3] for v in change[n]] == ["1.0", "2.0"], change
assert len(log["runs"]) == 2 and log["lines"], log["runs"]
assert not st["running"] and run["finished"] >= run["id"]
d = "/var/lib/tapkvm-updates/records"
assert os.stat(d).st_mode & 0o777 == 0o750 and all(os.stat(f"{d}/{f}").st_mode & 0o027 == 0 for f in os.listdir(d) if f != "apt-preferences")
sec = ask({"cmd": "security_updates_status"})
print("    security updates:", json.dumps(sec))
assert sec["available"] and sec["program"] in ("unattended-upgrades", "dnf-automatic") and sec["scope"] in ("more", "not_installed")
assert isinstance(ask({"cmd": "restart_need"})["needed"], bool)
PY
if [ "$PM" = apt ]; then T=apt-daily-upgrade; systemctl unmask "$T.service" >/dev/null 2>&1; else T=dnf5-automatic; fi
systemctl enable --now "$T.timer" >/dev/null 2>&1 || fail "$T.timer does not start"
# The timer can start its service at once; then there is no next time until that ends.
for _ in $(seq 120); do N=$(ask '{"cmd":"security_updates_status"}' next_run); [ "$N" != null ] && break; sleep 1; done
[[ "$N" =~ ^[0-9]{10}$ ]] || fail "no next security run: $(ask '{"cmd":"security_updates_status"}') $(systemctl show "$T.timer" -p NextElapseUSecRealtime -p LastTriggerUSec -p ActiveState -p SubState)"
systemctl stop "$T.timer" "$T.service"; systemctl mask "$T.service" >/dev/null 2>&1 || true
for _ in $(seq 60); do [ "$(refused system_updates_check)" = null ] && break; sleep 1; done
[ "$(ask '{"cmd":"system_updates_start"}' id)" != null ] || fail "a third run does not start"
wait_end
[ "$(ask '{"cmd":"system_updates_status"}' run message)" = "everything was up to date" ] || fail "the third run: $(ask '{"cmd":"system_updates_status"}')"
ok "the list, the log and the state are there, and a further run finds nothing to do"
echo "ALL-CHECKS-RAN"
IN
  ) || { echo "$out"; echo "FAILED: system updates on $img"; exit 1; }
  echo "$out" | grep -v '^ALL-CHECKS-RAN$'
  # Not passed unless every check above ran (an empty run must not pass).
  echo "$out" | grep -qx 'ALL-CHECKS-RAN' || { echo "FAILED: system updates on $img (the checks did not all run)"; exit 1; }
  docker rm -f "$c" >/dev/null
done
echo "PASSED: system updates"
