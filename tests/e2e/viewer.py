"""A small viewer in Python for TapKVM's own tests: it signs in, opens the stream and reads
the media messages. Only the standard library. See docs/PROTOCOL.md, sections 2 and 3.

    box = Box("127.0.0.1:8443", "data/cert.pem")
    token = box.login("tv", "secret", "test")
    v = Viewer(box, token, (1920, 1080, 60))
    v.video, v.config, v.close()
"""
import base64, collections, hashlib, http.client, json, os, socket, ssl, struct, threading, time

GUID = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
Frame = collections.namedtuple("Frame", "at pts generation key data")


class Box:
    """The address of a server, and its own certificate, which must be the one that answers."""

    def __init__(self, address, cert):
        self.host, port = address.rsplit(":", 1)
        self.port = int(port)
        self.tls = ssl.create_default_context(cafile=cert)
        self.tls.check_hostname = False  # the certificate itself is pinned

    def login(self, user, password, device):
        c = http.client.HTTPSConnection(self.host, self.port, context=self.tls, timeout=20)
        body = {"username": user, "password": password, "device": {"name": device, "platform": "other"}}
        c.request("POST", "/api/login", json.dumps(body), {"Content-Type": "application/json"})
        r = c.getresponse()
        answer = json.loads(r.read())
        c.close()
        if r.status != 200:
            raise RuntimeError(f"sign-in: {r.status} {answer.get('error')}")
        return answer["token"]


class Viewer:
    """One connection. `plays`: the largest picture that it says it can play, or None."""

    def __init__(self, box, token, plays=None, on_video=None):
        self.config, self.video, self.bytes, self.error = None, 0, 0, None
        self.on_video, self.closing = on_video, False
        self.lock = threading.Lock()
        s = socket.create_connection((box.host, box.port), timeout=20)
        s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.sock = box.tls.wrap_socket(s, server_hostname=box.host)
        self.buf = self.sock.makefile("rb", 1 << 20)
        key = base64.b64encode(os.urandom(16))
        self.sock.sendall(
            b"GET /api/stream HTTP/1.1\r\nHost: %s:%d\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
            b"Sec-WebSocket-Key: %s\r\nSec-WebSocket-Version: 13\r\n\r\n" % (box.host.encode(), box.port, key)
        )
        head = b""
        while not head.endswith(b"\r\n\r\n"):
            line = self.buf.readline()
            if not line:
                raise RuntimeError("the server closed the connection")
            head += line
        want = base64.b64encode(hashlib.sha1(key + GUID).digest())
        if b" 101 " not in head.split(b"\r\n")[0] or want not in head:
            raise RuntimeError(f"no WebSocket: {head[:80]}")
        self.send({"type": "auth", "token": token})
        self.first = plays
        self.beat = time.monotonic()
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    def plays(self, width, height, fps):
        """Say which picture this viewer can play (`decoder_info`)."""
        self.send({"type": "decoder_info", "decoder": "test", "hardware": True, "width": width, "height": height, "fps": fps})

    def send(self, msg, op=1):
        data = msg if isinstance(msg, bytes) else json.dumps(msg).encode()
        n, mask = len(data), os.urandom(4)
        head = bytes([0x80 | op]) + (bytes([0x80 | n]) if n < 126 else bytes([0xFE]) + struct.pack(">H", n))
        with self.lock:
            self.sock.sendall(head + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(data)))

    def _read(self, n):
        d = self.buf.read(n)
        if len(d) != n:
            raise EOFError("the server closed the connection")
        return d

    def _run(self):
        try:
            whole, kind = b"", 0
            while True:
                a, b = self._read(2)
                n = b & 0x7F
                if n > 125:
                    n = int.from_bytes(self._read(2 if n == 126 else 8), "big")
                data, op = self._read(n), a & 0x0F
                if op == 9:
                    self.send(data, 10)
                elif op == 8:
                    raise EOFError(f"the server ended it: {data[2:].decode(errors='replace')}")
                elif op < 3:
                    whole, kind = whole + data, op or kind
                    if a & 0x80:
                        self._message(kind, whole)
                        whole = b""
                if time.monotonic() - self.beat > 5:
                    self.beat = time.monotonic()
                    self.send({"type": "ping", "t": int(self.beat * 1000)})
        except (OSError, EOFError, ValueError) as e:
            if not self.closing:
                self.error = str(e)

    def _message(self, kind, data):
        if kind == 2 and data[3] == 1:
            self.video += 1
            self.bytes += len(data)
            if self.on_video:
                generation, pts = struct.unpack(">HQ", data[6:16])
                self.on_video(Frame(time.monotonic(), pts, generation, bool(data[4] & 1), data[16:]))
        elif kind == 1:
            m = json.loads(data)
            if m["type"] == "config":
                self.config = m
            elif m["type"] == "auth_ok" and self.first:
                self.plays(*self.first)
            elif m["type"] == "ping":
                self.send({"type": "pong", "t": m["t"]})
            elif m["type"] in ("auth_error", "kicked"):
                raise EOFError(f"{m['type']}: {m}")

    def size(self):
        """(width, height, frames a second) of the stream that it gets now."""
        v = (self.config or {}).get("video") or {}
        return tuple(v.get(k) for k in ("width", "height", "fps"))

    def close(self):
        self.closing = True
        try:
            self.send(struct.pack(">H", 1000), 8)
            self.sock.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        self.thread.join(5)
        self.buf.close()
        self.sock.close()
