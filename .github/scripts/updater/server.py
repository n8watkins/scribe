"""The update test job's feed server (.github/workflows/updater.yml).

Serves files from a folder on 127.0.0.1, reading each file at request time so
the job can change a feed between scenarios. Two kinds of path behave
differently, for the refusal scenarios:

  /hang/<path>  sends the headers and the first 4 KiB of <path>, then stops
                sending and holds the connection open (a stalled download);
  /wait/<flag>/<path>
                holds the request until the file <root>/<flag> exists (up to
                ten minutes), then answers it as /<path>, so a scenario can
                let the update through once Scribe is ready for it;
  anything else is the file at that path, or 404.

Every request path is appended to <root>/requests.log, so the job can tell
which feeds a build asked for.

Usage: python server.py <root> <port>
"""

import http.server
import os
import sys
import threading
import time

ROOT = os.path.abspath(sys.argv[1])
PORT = int(sys.argv[2])
LOG = os.path.join(ROOT, "requests.log")
LOG_LOCK = threading.Lock()


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format, *args):  # noqa: A002 - the base class's name
        sys.stderr.write("%s\n" % (format % args))

    def do_GET(self):  # noqa: N802 - the base class's name
        path = self.path.split("?", 1)[0]
        with LOG_LOCK:
            with open(LOG, "a", encoding="utf-8") as log:
                log.write(path + "\n")
        if path.startswith("/wait/"):
            flag, _, rest = path[len("/wait/") :].partition("/")
            flag_file = os.path.normpath(os.path.join(ROOT, flag))
            deadline = time.monotonic() + 600
            while flag_file.startswith(ROOT + os.sep) and not os.path.exists(flag_file):
                if time.monotonic() > deadline:
                    break
                time.sleep(0.2)
            path = "/" + rest
        hang = path.startswith("/hang/")
        if hang:
            path = path[len("/hang") :]
        file = os.path.normpath(os.path.join(ROOT, path.lstrip("/")))
        if not file.startswith(ROOT + os.sep) or not os.path.isfile(file):
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        with open(file, "rb") as handle:
            body = handle.read()
        self.send_response(200)
        content_type = "application/json" if file.endswith(".json") else "application/octet-stream"
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if hang:
            self.wfile.write(body[:4096])
            self.wfile.flush()
            time.sleep(600)
            return
        self.wfile.write(body)


server = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
server.daemon_threads = True
print("serving %s on 127.0.0.1:%d" % (ROOT, PORT), flush=True)
server.serve_forever()
