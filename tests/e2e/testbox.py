"""A server with a test picture for TapKVM's own tests, and its log and settings. Only the
standard library. The program must be a debug build: only root can change settings of a
release build.

    t = TestBox("target/debug/tapkvm-server", "/tmp/work")
    t.until("picture", 60, t.locked)
    box, token = t.sign_in()
    t.admin("settings", "set", "video.max_mode", "1080p30")
    t.kill()
"""
import json, os, re, secrets, socket, subprocess, time

from viewer import Box


class TestBox:
    """`video`: more lines for the part [video] of the config file."""

    def __init__(self, program, work, video="fps = 60"):
        self.program, self.work = program, work
        self.password = secrets.token_hex(18)  # never a "-" at the start: that is an option
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            self.port = s.getsockname()[1]
        with open(f"{work}/config.toml", "w") as f:
            f.write(
                f'[server]\nname = "tapkvm-test"\nbind = "127.0.0.1"\n[video]\nbackend = "test"\n{video}\n'
                '[network]\nnetd_socket = ""\nmanage_wifi = false\n'
            )
        os.makedirs(f"{work}/run", exist_ok=True)
        os.environ.update(TAPKVM_CONFIG=f"{work}/config.toml", TAPKVM_DATA_DIR=f"{work}/data", TAPKVM_RUNTIME_DIR=f"{work}/run")
        subprocess.run([program, "init", "--credentials-file", f"{work}/credentials"], check=True, capture_output=True)
        self.admin("user", "add", "viewer", "--role", "viewer", "--password", self.password, offline=True)
        with open(f"{work}/server.log", "w") as out:
            self.server = subprocess.Popen(
                [program, "serve", "--backend", "test", "--https-port", str(self.port), "--http-port", "0", "--no-netd"], stdout=out, stderr=out
            )

    def until(self, what, limit, f):
        """Look until `f` is true. The limit is for a server that hangs, not for a slow computer."""
        end = time.monotonic() + limit
        while time.monotonic() < end:
            r = f()
            if r:
                return r
            time.sleep(0.05)
        raise SystemExit(f"FAILED: no {what} after {limit} s\n{self.log()[-3000:]}")

    def log(self):
        with open(f"{self.work}/server.log", errors="replace") as f:
            return re.sub(r"\x1b\[[0-9;]*m", "", f.read())

    def admin(self, *args, offline=False, ok=True):
        r = subprocess.run(
            [self.program, "admin", "--json", *(["--offline"] if offline else []), *args], capture_output=True, text=True
        )
        if ok and r.returncode:
            raise SystemExit(f"FAILED: admin {args[0]}: {r.stderr}")
        return json.loads(r.stdout) if r.returncode == 0 and r.stdout.strip() else None

    def locked(self):
        """What the server says about its input, while it sends a picture."""
        if self.server.poll() is not None:
            raise SystemExit(f"FAILED: the server ended\n{self.log()[-3000:]}")
        s = self.admin("status", ok=False)
        return s and s["server"] == "running" and s["stream"]["input"] == "locked" and s["input"]

    def use(self, encoder):
        """Select this encoder and wait until the server knows its speed. False: it does not work here."""
        # Before the first test ends, the server refuses each encoder.
        self.until("test of the encoders", 120, lambda: re.search(r"encoder \w+: \d+ frames a second", self.log()))
        if self.admin("settings", "set", "video.encoder_mode", encoder, ok=False) is None:
            return False
        self.until(f"measurement of {encoder}", 180, lambda: re.search(rf"encoder {encoder}: \d+ frames a second", self.log()))
        return True

    def sign_in(self, device="test"):
        box = Box(f"127.0.0.1:{self.port}", f"{self.work}/data/cert.pem")
        return box, box.login("viewer", self.password, device)

    def kill(self):
        if self.server.poll() is None:
            self.server.kill()
            self.server.wait()
