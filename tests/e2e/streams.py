#!/usr/bin/env python3
"""The client with a real server that changes its stream (scripts/test-streams.sh starts this).

    streams.py SERVER-PROGRAM WORK-FOLDER FRAMES-A-SECOND CLIENT-TEST [ENCODER ...]

For each encoder: a server with a test picture of colour bars in 1920x1080, and the test
`a_real_box_moves_the_viewer_between_its_streams` of the client, which gets its address.
"""
import hashlib, os, ssl, subprocess, sys, tempfile, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from testbox import TestBox
from viewer import Viewer

program, work, fps, client, *encoders = sys.argv[1:]
# The colours of these bars are known. The clock over them moves.
with open(f"{work}/gst-launch-1.0", "w") as f:
    f.write('#!/bin/bash\nexec gst-launch-1.0 "${@/pattern=ball/pattern=smpte100}"\n')
with open(f"{work}/gst-inspect-1.0", "w") as f:
    f.write('#!/bin/bash\nexec gst-inspect-1.0 "$@"\n')
for f in ("gst-launch-1.0", "gst-inspect-1.0"):
    os.chmod(f"{work}/{f}", 0o755)

tested = []
for e in encoders:
    with tempfile.TemporaryDirectory(dir=work) as folder:
        t = TestBox(program, folder, f'fps = {fps}\ngst_launch = "{work}/gst-launch-1.0"')
        try:
            t.until("picture", 60, t.locked)
            t.admin("settings", "set", "quality.budget_kbps", "100000")
            if not t.use(e):
                print(f"note: {e} does not work here", flush=True)
                continue
            t.admin("settings", "set", "video.max_mode", "1080p60")
            t.admin("settings", "set", "video.second_stream", "on")
            i = t.until(f"picture of {e}", 60, lambda: (i := t.locked()) and e in i["pipeline"] and i)
            time.sleep(3)  # the new settings: a restart of the video, or none
            i = t.until(f"picture of {e}", 60, t.locked)
            box, token = t.sign_in()
            # Somebody else keeps the main stream: a viewer alone gets a lower level instead. It also
            # brings the full picture, which rests while nobody watches.
            other = Viewer(box, token, (1920, 1080, int(fps)))
            t.until("picture for the other viewer", 30, lambda: other.video > 5)
            time.sleep(3)
            i = t.until(f"picture of {e}", 60, t.locked)
            if not i["second_ready"] or i["output"][2] != int(fps):
                print(f"note: {e} has no room for two streams at {fps}: {i['output']}, {i['second_note']}", flush=True)
                other.close()
                continue
            with open(f"{folder}/data/cert.pem") as f:
                pin = hashlib.sha256(ssl.PEM_cert_to_DER_cert(f.read())).hexdigest()
            env = {**os.environ, "TAPKVM_TEST_BOX": f"127.0.0.1:{t.port} {pin} {token} 1920 1080 {fps}"}
            print(f"== {e}, 1080p{fps}", flush=True)
            name = "a_real_box_moves_the_viewer_between_its_streams"
            if subprocess.run([client, name, "--nocapture"], env=env).returncode != 0:
                raise SystemExit(f"FAILED: {e}\n{t.log()[-4000:]}")
            if other.error or other.size() != (1920, 1080, int(fps)):
                raise SystemExit(f"FAILED: {e}: the other viewer has {other.size()} {other.error}")
            other.close()
            tested.append(e)
        finally:
            t.kill()
if not tested:
    raise SystemExit("FAILED: no encoder of this computer has room for two streams")
print(f"streams: passed with {', '.join(tested)}")
