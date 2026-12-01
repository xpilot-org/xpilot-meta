#!/usr/bin/env python3
"""Local mock of the xpilot-meta HTTPS API for test_meta_https.c.

usage: mock_meta.py LOGFILE  -> prints "GOODPORT BADPORT" then serves forever.
 good port: POST /v1/heartbeat -> 200 {ok, notices:[server notice]}, GET servers.json -> envelope
 bad  port: always answers 200 with an HTML page (captive-portal style) / 404 for POST
"""
import json, sys, threading
from http.server import BaseHTTPRequestHandler, HTTPServer

log = open(sys.argv[1], "a", buffering=1)

class Good(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def _send(self, code, obj):
        b = json.dumps(obj).encode()
        self.send_response(code); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        body = json.loads(self.rfile.read(n))   # must be valid JSON (UTF-8)
        log.write("POST %s %s\n" % (self.path, json.dumps(body, ensure_ascii=False)))
        assert self.path == "/v1/heartbeat"
        assert self.headers["Content-Type"] == "application/json"
        self._send(200, {"ok": True, "upserted": 0 if body.get("remove") else 1,
                         "removed": 1 if body.get("remove") else 0,
                         "notices": [{"id": "mock-server-notice", "level": "critical",
                                      "audience": ["server"], "text": "mock hello",
                                      "url": "https://www.xpilot.org/modern/#upgrade"}]})
    def do_GET(self):
        log.write("GET %s\n" % self.path)
        if self.path == "/v1/servers.json":
            self._send(200, {"meta": "mock", "count": 0, "servers": [], "notices": []})
        else:
            self._send(404, {"error": "nope"})

class Bad(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        b = b"<html>please log in</html>"
        self.send_response(200); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_POST(self):
        self.send_response(404); self.send_header("Content-Length", "0"); self.end_headers()

g = HTTPServer(("127.0.0.1", 0), Good); b = HTTPServer(("127.0.0.1", 0), Bad)
for s in (g, b):
    threading.Thread(target=s.serve_forever, daemon=True).start()
print(g.server_port, b.server_port, flush=True)
threading.Event().wait()
