#!/usr/bin/env python3
"""Test stand-in for the email API: appends each request body to mail.log."""
from http.server import BaseHTTPRequestHandler, HTTPServer

class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        with open("mail.log", "ab") as log:
            log.write(body + b"\n")
        self.send_response(200)
        self.end_headers()

HTTPServer(("127.0.0.1", 8025), Handler).serve_forever()
