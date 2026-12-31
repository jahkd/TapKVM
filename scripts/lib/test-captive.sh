#!/usr/bin/env bash
# The DNS answers of the setup hotspot (D252): NetworkManager starts dnsmasq with
# deploy/nm-captive-portal.conf. This starts it the same way on a high port of this
# computer, with a name server that never answers, and asks what a phone asks.
# Needs dnsmasq and python3. Without dnsmasq it says so and ends well.
set -euo pipefail
cd "$(dirname "$0")/../.."
D=$(PATH=$PATH:/usr/sbin:/sbin command -v dnsmasq) || { echo "captive portal DNS: skipped (no dnsmasq here)"; exit 0; }
T=$(mktemp -d); trap 'kill "${P:-}" 2>/dev/null || true; rm -rf "${T:?}"' EXIT
mkdir "$T/conf"; cp "${1:-deploy/nm-captive-portal.conf}" "$T/conf/"
python3 -I - "$D" "$T/conf" <<'PY'
import socket, struct, subprocess, sys, time
dnsmasq, conf = sys.argv[1:]
# The outside name server comes from resolv.conf, as with NetworkManager. Nobody answers there.
open(conf + "/../resolv", "w").write("nameserver 127.0.0.99\n")
free = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); free.bind(("127.0.0.1", 0)); port = free.getsockname()[1]; free.close()
p = subprocess.Popen([dnsmasq, "--conf-file=/dev/null", "--no-hosts", "--keep-in-foreground", "--bind-interfaces", "--strict-order",
    "--listen-address=127.0.0.1", f"--port={port}", f"--resolv-file={conf}/../resolv", "--pid-file=", f"--conf-dir={conf}"])
def ask(name, kind):
    q = struct.pack(">6H", 7, 0x100, 1, 0, 0, 0) + b"".join(bytes([len(l)]) + l.encode() for l in name.split(".")) + b"\0" + struct.pack(">2H", kind, 1)
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.settimeout(1); s.sendto(q, ("127.0.0.1", port))
    try: r = s.recv(512)
    except OSError: return "no answer"
    code, answers = r[3] & 15, struct.unpack(">H", r[6:8])[0]
    return f"error {code}" if code else socket.inet_ntoa(r[-4:]) if answers else "empty"
try:
    for _ in range(50):
        if ask("ready.test", 1) != "no answer": break
        time.sleep(0.1)
    bad = 0
    for name in ["connectivitycheck.gstatic.com", "captive.apple.com", "www.msftconnecttest.com", "tapkvm.setup"]:
        for kind, label, want in [(1, "A", "10.42.0.1"), (28, "AAAA", "empty"), (65, "HTTPS", "empty")]:
            got = ask(name, kind)
            if got != want: bad += 1; print(f"FAIL {label} {name}: {got}, not {want}")
    print("captive portal DNS:", f"{bad} FAILED" if bad else "12 questions, 12 answers at once")
    sys.exit(bad > 0)
finally: p.terminate(); p.wait()
PY
