"""A stand-in for GitHub (tests/e2e/split-updates.sh): the releases after the split (D179).

The joint release that is GitHub's "Latest" is named in the file FILES/latest: v1.3.0, then
v<SERVER> (D199), with the files of both parts. server-v<SERVER> and client-v<CLIENT>
are published, client-v<CLIENT>9 is still a draft (a tag, but no release for the public), and
server-v<SERVER>9-rc.1 is a release candidate.
usage: fake-github.py CERT KEY FILES SERVER CLIENT
"""

import http.server
import json
import pathlib
import ssl
import sys

REPO = "jahkd/TapKVM"
CERT, KEY, FILES = sys.argv[1], sys.argv[2], pathlib.Path(sys.argv[3])
SERVER, CLIENTS = sys.argv[4], sys.argv[5]
PACKAGE = "tapkvm-{v}-x86_64-unknown-linux-musl.tapkvmpkg"
CLIENT = "tapkvm-client-{v}-linux-x86_64.tar.gz"
SUMS = ["SHA256SUMS", "SHA256SUMS.sig"]
RELEASES = {
    "v1.3.0": ("1.3.0", [PACKAGE, CLIENT, *SUMS], False),
    f"v{SERVER}": (SERVER, [PACKAGE, CLIENT, *SUMS], False),
    f"server-v{SERVER}": (SERVER, [PACKAGE, *SUMS], False),
    f"server-v{SERVER}9-rc.1": (f"{SERVER}9-rc.1", [PACKAGE, *SUMS], True),
    f"client-v{CLIENTS}": (CLIENTS, [CLIENT, *SUMS], False),
}
DRAFTS = [f"client-v{CLIENTS}9"]


def release(tag):
    version, names, pre = RELEASES[tag]
    names = [n.format(v=version) for n in names]
    url = f"https://github.com/{REPO}/releases/download/{tag}/"
    return {
        "tag_name": tag,
        "prerelease": pre,
        "draft": False,
        "published_at": "2027-01-01T00:00:00Z",
        "html_url": f"https://github.com/{REPO}/releases/tag/{tag}",
        "assets": [{"name": n, "size": 100, "browser_download_url": url + n} for n in names],
    }


class GitHub(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        api = f"/repos/{REPO}/"
        path = self.path.split("?")[0]
        if path == api + "releases/latest":
            return self.answer(release((FILES / "latest").read_text().strip()))
        if path.startswith(api + "git/matching-refs/tags/"):
            prefix = path.rsplit("/tags/", 1)[1]
            tags = [t for t in [*RELEASES, *DRAFTS] if t.startswith(prefix)]
            return self.answer([{"ref": f"refs/tags/{t}"} for t in tags])
        if path.startswith(api + "releases/tags/") and path.rsplit("/", 1)[1] in RELEASES:
            return self.answer(release(path.rsplit("/", 1)[1]))
        here = f"/{REPO}/releases/download/client-v{CLIENTS}/"
        if path.startswith(here) and (FILES / path[len(here):]).is_file():
            return self.send((FILES / path[len(here):]).read_bytes())
        self.send(b'{"message":"Not Found"}', 404)

    def answer(self, value):
        self.send(json.dumps(value).encode())

    def send(self, body, status=200):
        self.send_response(status)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        print(self.command, self.path, args[2], flush=True)


server = http.server.ThreadingHTTPServer(("0.0.0.0", 443), GitHub)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(CERT, KEY)
server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
