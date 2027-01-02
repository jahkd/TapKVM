#!/usr/bin/env bash
# What cloudflared can reach under deploy/tapkvm-tunnel.service (D159), checked in
# an unprivileged systemd container (Debian 13, as scripts/test-systemd-install.sh):
# a probe runs with exactly the unit's sandbox (its ExecStart replaced by a drop-in)
# and must
#   - connect to the box's tunnel socket (/run/tapkvm-e2e/e2e.sock),
#   - read its token (/etc/tapkvm-tunnel/token) but nothing in /etc/tapkvm or /var/lib/tapkvm,
#   - be refused (EPERM) by every address that is not Cloudflare's tunnel edge or resolver:
#     loopback, private, the container's gateway, a public address of the box itself (as an
#     IPv6 box has) and any other public address, while the edge and the resolvers are not,
#   - see no other socket in /run (a world-writable one is put there),
#   - see Cloudflare's resolvers in /etc/resolv.conf,
# the unit must not start cloudflared when the kernel does not block addresses (D270),
# and the real cloudflared must start in it and read the token (a made-up one: it
# stops at "invalid token", not at a permission).
#
#   scripts/test-tunnel-unit.sh [CLOUDFLARED]
#
# Env: TAPKVM_SYSTEMD_BINARY  the server of this build (default dist/prod/bin/linux-x86_64/tapkvm-server)
#
# Without an argument it uses cloudflared VERSION below for linux-amd64, kept in
# ~/.cache/tapkvm/ and downloaded once from Cloudflare's GitHub release; the file
# must match SHA256 below or it is deleted and the test fails.
#
# The container is never privileged; when its kernel lacks cgroup BPF the address
# rules cannot work there and the test fails rather than pass without them.
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=2026.12.2
SHA256=758796d8fdea3c095a6899865e50a7a80b99d12d63a6e0e881ac14dcb1da51c2
if [ $# -ge 1 ]; then
  CF=$1
else
  CF="${XDG_CACHE_HOME:-$HOME/.cache}/tapkvm/cloudflared-$VERSION-linux-amd64"
  if [ ! -x "$CF" ]; then
    mkdir -p "$(dirname "$CF")"
    curl -fsSL --proto '=https' --tlsv1.2 -o "$CF.part" \
      "https://github.com/cloudflare/cloudflared/releases/download/$VERSION/cloudflared-linux-amd64"
    echo "$SHA256  $CF.part" | sha256sum -c --quiet - || { rm -f "$CF.part"; echo "FAIL: cloudflared $VERSION does not match its pinned SHA-256" >&2; exit 1; }
    chmod 755 "$CF.part" && mv "$CF.part" "$CF"
  fi
fi
[ -x "$CF" ] || { echo "error: $CF is not executable" >&2; exit 2; }
SERVER=$(realpath "${TAPKVM_SYSTEMD_BINARY:-dist/prod/bin/linux-x86_64/tapkvm-server}")
[ -x "$SERVER" ] || { echo "error: no $SERVER (scripts/build-all.sh makes it)" >&2; exit 2; }
IMG=debian:13
c="tapkvm-tunnel-unit-$$"
trap 'docker rm -f "$c" >/dev/null 2>&1 || true' EXIT
docker run -d --name "$c" --platform linux/amd64 --cgroupns=private -e container=docker --cap-add SYS_ADMIN --cap-add NET_ADMIN --sysctl net.ipv6.conf.lo.disable_ipv6=0 \
  --security-opt apparmor=unconfined --security-opt seccomp=unconfined --tmpfs /run --tmpfs /run/lock \
  -v "$PWD/deploy":/deploy:ro -v "$(realpath "$CF")":/cf:ro -v "$SERVER":/server:ro "$IMG" \
  sh -c 'apt-get -qq update >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get -qq install -y systemd python3-minimal iproute2 >/dev/null \
    && systemctl mask systemd-binfmt.service proc-sys-fs-binfmt_misc.automount proc-sys-fs-binfmt_misc.mount systemd-sysctl.service >/dev/null 2>&1; \
    mount -o remount,rw /sys/fs/cgroup && exec /usr/lib/systemd/systemd' >/dev/null
for _ in $(seq 180); do
  docker exec "$c" sh -c 'test -S /run/systemd/private' 2>/dev/null && break
  sleep 1
done
docker exec "$c" sh -c 'grep -q " /proc/sys ro," /proc/self/mountinfo' || { echo "FAIL: /proc/sys is writable in the container"; exit 1; }
out=$(docker exec -i "$c" bash -s <<'IN'
set -euo pipefail
fail() { echo "FAIL: $*"; exit 1; }
ok() { echo "    ok: $*"; }
install -d /usr/lib/tapkvm /etc/tapkvm /var/lib/tapkvm /run/tapkvm-server/e2e
echo 'server state' > /run/tapkvm-server/state; chmod 0755 /run/tapkvm-server; chmod 0644 /run/tapkvm-server/state
install -m 0755 /cf /usr/lib/tapkvm/cloudflared
install -m 0755 /server /usr/local/bin/tapkvm-server
install -m 0644 /deploy/tapkvm-tunnel.service /etc/systemd/system/tapkvm-tunnel.service
useradd --system --no-create-home --shell /usr/sbin/nologin tapkvm-tunnel
install -d -m 0750 -o root -g tapkvm-tunnel /etc/tapkvm-tunnel
echo 'not-a-real-token' > /etc/tapkvm-tunnel/token; chown root:tapkvm-tunnel /etc/tapkvm-tunnel/token; chmod 0640 /etc/tapkvm-tunnel/token
install -m 0644 /deploy/tunnel-resolv.conf /etc/tapkvm-tunnel/resolv.conf
# As on a system with systemd-resolved: resolv.conf is a link into /run, which the unit empties.
umount /etc/resolv.conf; mkdir -p /run/systemd/resolve; cp /deploy/tunnel-resolv.conf /run/systemd/resolve/stub-resolv.conf
ln -sf ../run/systemd/resolve/stub-resolv.conf /etc/resolv.conf
echo 'admin secrets' > /etc/tapkvm/config.toml; chmod 0644 /etc/tapkvm/config.toml
echo 'secret' > /var/lib/tapkvm/db; chmod 0644 /var/lib/tapkvm/db
# Public addresses of the box itself: on such a box SSH answers there too.
ip addr add 93.184.215.14/32 dev lo; ip -6 addr add 2a01:4f8::22/128 dev lo nodad
# The box's side: a socket that answers, and ports that would.
python3 - <<'PY' &
import socket, os, threading
def unix():
    p = "/run/tapkvm-server/e2e/e2e.sock"
    s = socket.socket(socket.AF_UNIX); s.bind(p); os.chmod(p, 0o666); s.listen()
    while True:
        c, _ = s.accept(); c.sendall(b"box"); c.close()
def tcp(fam, host):
    s = socket.socket(fam); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind((host, 4443)); s.listen()
    while True:
        c, _ = s.accept(); c.sendall(b"loopback"); c.close()
for fam, host in [(socket.AF_INET, "127.0.0.1"), (socket.AF_INET6, "::1"), (socket.AF_INET, "93.184.215.14"), (socket.AF_INET6, "2a01:4f8::22")]:
    threading.Thread(target=tcp, args=(fam, host), daemon=True).start()
# Another service's socket that every user may use.
o = socket.socket(socket.AF_UNIX); o.bind("/run/other.sock"); os.chmod("/run/other.sock", 0o666); o.listen()
unix()
PY
sleep 1
cat > /usr/local/bin/probe <<'PY'
#!/usr/bin/python3
import socket, errno, os, sys, json
gw = sys.argv[1]
def tcp(host, port):
    fam = socket.AF_INET6 if ":" in host else socket.AF_INET
    s = socket.socket(fam); s.settimeout(3)
    try:
        s.connect((host, port)); return "connected"
    except OSError as e:
        return errno.errorcode.get(e.errno, str(e)) if e.errno else type(e).__name__
out = {}
for host, port in [("127.0.0.1", 4443), ("::1", 4443), ("93.184.215.14", 4443), ("2a01:4f8::22", 4443), (gw, 1), (gw, 53), ("9.9.9.9", 443), ("1.1.1.1", 443), ("198.41.192.7", 7844), ("198.41.200.13", 7844)]:
    out[f"{host}:{port}"] = tcp(host, port)
if os.getuid() == 0:  # the control run, outside the unit: addresses only
    print(json.dumps(out)); sys.exit(0)
u = socket.socket(socket.AF_UNIX); u.settimeout(3)
try:
    u.connect("/run/tapkvm-e2e/e2e.sock"); out["socket"] = u.recv(10).decode()
except OSError as e:
    out["socket"] = str(e)
def can_read(p):
    try:
        open(p).read(); return True
    except OSError:
        return False
o = socket.socket(socket.AF_UNIX); o.settimeout(3)
try:
    o.connect("/run/other.sock"); out["other_socket"] = True
except OSError:
    out["other_socket"] = False
out["token"] = open("/etc/tapkvm-tunnel/token").read().strip()
out["etc_tapkvm"] = can_read("/etc/tapkvm/config.toml")
out["var_lib_tapkvm"] = can_read("/var/lib/tapkvm/db")
out["server_runtime"] = can_read("/run/tapkvm-server/state") or os.path.exists("/run/tapkvm-server/e2e/e2e.sock")
out["resolv"] = [l.split()[1] for l in open("/etc/resolv.conf") if l.startswith("nameserver")]
out["uid"] = os.getuid()
print(json.dumps(out))
PY
chmod 0755 /usr/local/bin/probe
# The container's gateway: a private address on the network around it.
GW=$(python3 -c 'import socket,struct
for l in open("/proc/net/route").readlines()[1:]:
    f = l.split()
    if f[1] == "00000000": print(socket.inet_ntoa(struct.pack("<L", int(f[2], 16)))); break')
case "$GW" in 10.*|172.1[6-9].*|172.2[0-9].*|172.3[01].*|192.168.*) ;; *) fail "no private gateway found ($GW)" ;; esac
mkdir -p /etc/systemd/system/tapkvm-tunnel.service.d
printf '[Service]\nType=oneshot\nRestart=no\nExecStart=\nExecStart=/usr/local/bin/probe %s\nStandardOutput=file:/tmp-probe.json\n' "$GW" > /etc/systemd/system/tapkvm-tunnel.service.d/probe.conf
# The output file is written by systemd, outside the sandbox.
touch /tmp-probe.json
systemctl daemon-reload
# The same probe outside the unit: what each address does without the unit's rules.
C=$(/usr/local/bin/probe "$GW"); echo "    without the unit: $C"
systemctl start tapkvm-tunnel.service || { journalctl -u tapkvm-tunnel --no-pager | tail -5; tail -15 /tmp-probe.json; fail "the probe did not run in the unit"; }
if journalctl -b --no-pager | grep -qi 'BPF firewalling not supported\|cgroup BPF'; then
  fail "this kernel/container has no cgroup BPF: IPAddressDeny cannot be checked here"
fi
R=$(cat /tmp-probe.json); echo "    probe: $R"
python3 - "$R" "$C" "$GW" <<'PY'
import json, sys
r, c, gw = json.loads(sys.argv[1]), json.loads(sys.argv[2]), sys.argv[3]
bad = []
# Blocked: dropped (a time-out) or refused with EPERM, where outside the unit the
# address answered (connected, or the port refused): so the unit's rule did it.
blocked = ("EPERM", "timeout", "ETIMEDOUT", "TimeoutError")
for k in ["127.0.0.1:4443", "::1:4443", "93.184.215.14:4443", "2a01:4f8::22:4443", f"{gw}:1", f"{gw}:53", "9.9.9.9:443"]:
    if c[k] in blocked: bad.append(f"{k} does not answer even outside the unit ({c[k]}): nothing proven")
    elif r[k] not in blocked: bad.append(f"{k} is reachable from the unit ({r[k]})")
for k in ["1.1.1.1:443", "198.41.192.7:7844", "198.41.200.13:7844"]:
    if c[k] == "connected" and r[k] != "connected": bad.append(f"Cloudflare's {k} is refused ({r[k]})")
if r["other_socket"]: bad.append("the socket of another service is in reach")
if r["socket"] != "box": bad.append(f"the tunnel socket: {r['socket']}")
if r["token"] != "not-a-real-token": bad.append("the token")
for k in ["etc_tapkvm", "var_lib_tapkvm", "server_runtime"]:
    if r[k]: bad.append(f"{k} is readable")
if r["resolv"][:2] != ["1.1.1.1", "1.0.0.1"]: bad.append(f"resolv.conf: {r['resolv']}")
if r["uid"] == 0: bad.append("runs as root")
print("\n".join("FAIL: " + b for b in bad) if bad else "    ok: the sandbox holds (the tunnel socket only; each address but Cloudflare's edge and resolvers refused, the box's own public ones too; the token readable, /etc/tapkvm not)")
sys.exit(1 if bad else 0)
PY
# The check before the start (D270). It passed in the unit above. Outside the sandbox it fails.
G=$(/usr/local/bin/tapkvm-server tunnel-guard 2>&1) && fail "the check of the block passes without a block"
grep -q 'cannot block network addresses' <<<"$G" || fail "the check does not say why: $G"
# The unit as on a kernel without the block: cloudflared (here a program that leaves a mark) must not start.
D=/etc/systemd/system/tapkvm-tunnel.service.d
start_with() {   # start_with BLOCK-LINES: did the program start?
  printf '[Service]\nType=oneshot\nRestart=no\n%bExecStart=\nExecStart=/bin/echo cloudflared-would-run\n' "$1" > $D/probe.conf
  systemctl daemon-reload; systemctl reset-failed tapkvm-tunnel.service 2>/dev/null || true
  # A mark in the log, not a time: two starts can be in the same second.
  local at; journalctl --sync; at=$(journalctl -n 0 --show-cursor --no-pager | sed -n 's/^-- cursor: //p')
  [ -n "$at" ] || fail "the log has no position"
  systemctl start tapkvm-tunnel.service 2>/dev/null || true
  journalctl --sync; LOG=$(journalctl -u tapkvm-tunnel --after-cursor="$at" --no-pager)
  grep -q 'cloudflared-would-run' <<<"$LOG"
}
start_with '' || { echo "$LOG"; fail "the tunnel does not start with the block"; }
! start_with 'IPAddressDeny=\nIPAddressAllow=\n' || fail "the tunnel starts without the block"
grep -q 'cannot block network addresses' <<<"$LOG" || { echo "$LOG"; fail "the log does not say why the tunnel did not start"; }
# After a rollback, the program is older and does not know the check: remote access must go on.
printf '#!/bin/sh\necho "error: unrecognized subcommand" >&2; exit 2\n' > /usr/local/bin/old; chmod 0755 /usr/local/bin/old
mv /usr/local/bin/tapkvm-server /usr/local/bin/new; mv /usr/local/bin/old /usr/local/bin/tapkvm-server
start_with '' || { echo "$LOG"; fail "the tunnel does not start with the program from before the check"; }
mv /usr/local/bin/new /usr/local/bin/tapkvm-server
ok "the tunnel starts only when the kernel blocks the addresses"
# The real cloudflared in the real unit: it starts, reads the credential, refuses the token.
rm -rf /etc/systemd/system/tapkvm-tunnel.service.d; systemctl daemon-reload
systemctl start tapkvm-tunnel.service || true
for _ in $(seq 20); do journalctl -u tapkvm-tunnel --no-pager | grep -qi 'token' && break; sleep 1; done
J=$(journalctl -u tapkvm-tunnel --no-pager)
echo "$J" | grep -qiE 'permission denied|operation not permitted|bad system call|SIGSYS' && { echo "$J" | tail -15; fail "cloudflared hit the sandbox"; }
echo "$J" | grep -qi 'invalid.*token\|token.*invalid\|Provided Tunnel token is not valid' || { echo "$J" | tail -15; fail "cloudflared did not get as far as the token"; }
ok "cloudflared $(/usr/lib/tapkvm/cloudflared --version | awk '{print $3}') starts in the unit and reads the token"
# It still gets to Cloudflare: a token of the right form for a tunnel that does not exist. DNS,
# the search for the tunnel servers and the connection must work, for each protocol, so that
# Cloudflare itself says no.
python3 -c 'import base64, json, secrets, uuid
print(base64.b64encode(json.dumps({"a": secrets.token_hex(16), "t": str(uuid.uuid4()), "s": base64.b64encode(secrets.token_bytes(32)).decode()}).encode()).decode())' > /etc/tapkvm-tunnel/token
for proto in http2 quic; do
  systemctl stop tapkvm-tunnel.service; systemctl reset-failed tapkvm-tunnel.service || true
  mkdir -p /etc/systemd/system/tapkvm-tunnel.service.d
  printf '[Service]\nEnvironment=TUNNEL_TRANSPORT_PROTOCOL=%s\n' "$proto" > /etc/systemd/system/tapkvm-tunnel.service.d/proto.conf
  systemctl daemon-reload; since=$(date '+%Y-%m-%d %H:%M:%S'); sleep 1
  systemctl start tapkvm-tunnel.service || true
  for _ in $(seq 40); do journalctl -u tapkvm-tunnel --since "$since" --no-pager | grep -qi 'unauthorized\|Register tunnel error from server side' && break; sleep 1; done
  J=$(journalctl -u tapkvm-tunnel --since "$since" --no-pager)
  echo "$J" | grep -qi 'unauthorized\|Register tunnel error from server side' || { echo "$J" | tail -20; fail "cloudflared did not get an answer from Cloudflare over $proto"; }
  ok "cloudflared gets through to Cloudflare over $proto (it refuses the made-up tunnel)"
done
systemctl stop tapkvm-tunnel.service
echo "ALL-CHECKS-RAN"
IN
) || { echo "$out"; echo "FAILED: tunnel unit"; exit 1; }
echo "$out" | grep -v '^ALL-CHECKS-RAN$'
# Not passed unless every check above ran (an empty run must not pass).
echo "$out" | grep -qx 'ALL-CHECKS-RAN' || { echo "FAILED: tunnel unit (the checks did not all run)"; exit 1; }
echo "PASSED: tunnel unit"
