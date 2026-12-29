#!/usr/bin/env python3
"""Normal use of a server, again and again (scripts/test-soak.sh starts this).

    soak.py SERVER-PROGRAM SECONDS WORK-FOLDER [all]

Viewers join and leave, one changes between the main and the light stream, and the video
encoder changes. After each round nobody watches, and the script reads the memory, the open
files, the threads and the child processes of the server. They must not grow.
The program must be a debug build: only root can change settings of a release build.
"""
import os, re, signal, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from testbox import TestBox
from viewer import Viewer

# Above the first rounds. Rounds that are the same need the same, apart from the allocator.
MORE_MEMORY_KB, MORE_FILES, MORE_THREADS = 12 * 1024, 3, 3
FULL, WEAK = (1920, 1080, 60), (1280, 720, 30)
HARDWARE, SOFTWARE = ["nvh264enc", "vah264enc", "qsvh264enc"], ["x264enc", "openh264enc"]
# The program for the video and the one for the sound.
CHILDREN = 2

program, seconds, work = sys.argv[1], float(sys.argv[2]), sys.argv[3]
every = sys.argv[4:] == ["all"]


class Usage:
    def __init__(self, pid):
        proc = f"/proc/{pid}"
        with open(f"{proc}/status") as f:
            status = dict(line.split(":", 1) for line in f)
        self.memory = int(status["VmRSS"].split()[0])
        self.threads = int(status["Threads"])
        self.files = len(os.listdir(f"{proc}/fd"))
        self.children = []
        for t in os.listdir(f"{proc}/task"):
            try:
                with open(f"{proc}/task/{t}/children") as f:
                    kids = f.read().split()
            except FileNotFoundError:
                continue  # a thread that ended now
            for k in kids:
                try:
                    with open(f"/proc/{k}/stat") as f:
                        name, rest = f.read().rsplit(") ", 1)
                    self.children.append((name.split("(", 1)[1], rest[0]))
                except FileNotFoundError:
                    pass

    def __str__(self):
        return f"{self.memory / 1024:.1f} MB, {self.files} files, {self.threads} threads, {len(self.children)} children"


t = TestBox(program, work)
until, log, admin, locked, server = t.until, t.log, t.admin, t.locked, t.server

try:
    until("picture", 60, locked)
    box, token = t.sign_in("soak")

    # The encoders of this computer. The server measures each one while nobody watches.
    encoders = []
    # Two of them, because a measurement takes up to a minute. With "all": each one.
    for kind in (HARDWARE, SOFTWARE):
        for e in kind:
            if not t.use(e):
                continue
            encoders.append(e)
            if not every:
                break
    if not encoders:
        raise SystemExit("FAILED: no encoder of this computer works")
    print(f"encoders: {', '.join(encoders)}", flush=True)

    def viewer(plays):
        v = Viewer(box, token, plays)
        until("picture for a viewer", 30, lambda: v.video > 5 or v.error)
        return v

    def default_budget():
        """With the budget of a new box: a viewer that gets the light stream joins, one that says
        what it can play and one that does not. The level stays for the other viewer."""
        admin("settings", "set", "video.encoder_mode", encoders[0])
        until("picture", 60, lambda: (i := locked()) and encoders[0] in i["pipeline"])
        good = viewer(FULL)
        until("full picture", 30, lambda: good.size() == FULL or not possible())
        for plays in (WEAK, None):
            if not possible():
                good.close()
                until("end of the viewers", 30, lambda: admin("status")["viewers"] == 0)
                return print("note: no room for two streams, so the default budget was not examined", flush=True)
            before = len(log())
            other = viewer(plays)
            until("light stream", 30, lambda: other.size() == WEAK or not possible())
            seen = good.video
            until("picture for the good viewer", 30, lambda: good.video > seen + 60)
            changed = [line for line in log()[before:].splitlines() if "quality level" in line]
            if possible() and (changed or good.size() != FULL):
                raise SystemExit(f"FAILED: a viewer that plays {plays} changed the picture of the other: {changed}")
            other.close()
            until("end of the viewer", 30, lambda: admin("status")["viewers"] == 1)
        good.close()
        until("end of the viewers", 30, lambda: admin("status")["viewers"] == 0)
        print("default budget: a weak and a silent viewer change nothing for the other", flush=True)

    def possible():
        """A slow computer has no room for two streams, or it finds that out in use."""
        i = locked()
        return not i or (i["second_ready"] and not i["slow"])

    default_budget()
    # Room for each viewer, so that only the decoders decide who gets which stream.
    admin("settings", "set", "quality.budget_kbps", "100000")

    def one_round(n):
        """One round of normal use. The number of the changes to another stream and back."""
        changes = 0
        if len(encoders) > 1 or n == 0:
            admin("settings", "set", "video.encoder_mode", encoders[n % len(encoders)])
            until(f"picture of {encoders[n % len(encoders)]}", 60, lambda: (i := locked()) and encoders[n % len(encoders)] in i["pipeline"])
        first = viewer(FULL)
        second = viewer(WEAK)

        if possible():
            until("light stream", 30, lambda: second.size() == WEAK or not possible())
            until("main stream for the other", 30, lambda: first.size() == FULL or not possible())
            changes += second.size() == WEAK
            seen = second.video
            until("picture of the light stream", 30, lambda: second.video > seen + 10)
            second.plays(*FULL)
            until("main stream again", 60, lambda: second.size() == FULL or not possible())
            changes += second.size() == FULL
        for _ in range(3):
            viewer(FULL).close()
        for v in (first, second):
            seen = v.video
            until("picture at the end of a round", 30, lambda: v.video > seen + 10)
            if v.error:
                raise SystemExit(f"FAILED: a viewer was disconnected: {v.error}")
            v.close()
        until("end of the viewers", 30, lambda: admin("status")["viewers"] == 0)
        return changes

    def quiet():
        """The use while nobody watches. A program of an encoder that changed can still end."""
        until("end of the old programs", 30, lambda: len(Usage(server.pid).children) <= CHILDREN and locked())
        return Usage(server.pid)

    # Each encoder one time: the libraries, the caches and the buffers are there then.
    rounds, changes = 0, 0
    warm = []
    for _ in range(max(2, len(encoders))):
        changes += one_round(rounds)
        rounds += 1
        warm.append(quiet())
        print(f"warm-up {rounds}: {warm[-1]}", flush=True)
    base = {k: max(getattr(u, k) for u in warm) for k in ("memory", "files", "threads")}
    start, used = time.monotonic(), []
    while time.monotonic() - start < seconds or len(used) < 2:
        changes += one_round(rounds)
        rounds += 1
        used.append(quiet())
        print(f"{time.monotonic() - start:5.0f} s, round {rounds}: {used[-1]}", flush=True)

    bad = []
    # The last rounds count: one round can have a buffer that goes back later.
    last = used[-3:]
    for k, more in (("memory", MORE_MEMORY_KB), ("files", MORE_FILES), ("threads", MORE_THREADS)):
        now = min(getattr(u, k) for u in last)
        print(f"{k}: {base[k]} after the warm-up, {now} at the end (at most {more} more)")
        if now > base[k] + more:
            bad.append(k)
    if "panicked" in log():
        bad.append("a panic in the log")
    before = {name for u in warm + used for name, _ in u.children}
    server.send_signal(signal.SIGTERM)
    if server.wait(60) != 0:
        bad.append("the exit code of the server")
    print(f"{rounds} rounds, {rounds * 5} viewers, {changes} changes between the streams, child processes: {', '.join(sorted(before))}")
    if not changes:
        print("note: this computer has no room for a second stream, so nobody changed between two streams")
    if bad:
        raise SystemExit(f"FAILED: it grew or it failed: {', '.join(bad)}")
    print("soak: passed")
finally:
    t.kill()
