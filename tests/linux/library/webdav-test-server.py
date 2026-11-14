#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Minimal WebDAV server for testing kr2lib::WebDavClient.

Implements just enough of RFC 4918 for the library sync: OPTIONS, PROPFIND
(Depth 0/1, 207 multistatus), MKCOL, PUT, GET, DELETE, Basic auth.

Usage: webdav-test-server.py <port> <root-dir> [user] [password]
"""
import base64
import email.utils
import os
import re
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import unquote, urlsplit


def tlog(*args):
    print(f"[{time.strftime('%H:%M:%S')}.{int(time.time()*1000)%1000:03d}]", *args, flush=True)


class WebDavHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        sys.stderr.write("[dav] %s\n" % (fmt % args))

    # --- helpers ---------------------------------------------------------
    def _authorized(self):
        if self.server.user is None:
            return True
        auth = self.headers.get("Authorization", "")
        if not auth.startswith("Basic "):
            return False
        expect = "Basic " + base64.b64encode(
            f"{self.server.user}:{self.server.password}".encode()).decode()
        return auth == expect

    def _deny(self):
        self.send_response(401)
        self.send_header("WWW-Authenticate", 'Basic realm="kr2lib-test"')
        self.send_header("Content-Length", "0")
        self.end_headers()

    def _local_path(self):
        rel = unquote(urlsplit(self.path).path).rstrip("/")
        root = os.path.abspath(self.server.root)
        path = os.path.abspath(os.path.join(root, rel.lstrip("/")))
        if not (path == root or path.startswith(root + os.sep)):
            raise ValueError("path traversal")
        return path

    def _propfind_entry(self, path, rel, server_path):
        is_dir = os.path.isdir(path)
        stat = os.stat(path)
        display = server_path + ("/" if is_dir else "")
        mtime = email.utils.formatdate(stat.st_mtime, usegmt=True)
        size = "" if is_dir else f"<D:getcontentlength>{stat.st_size}</D:getcontentlength>"
        coll = "<D:collection/>" if is_dir else ""
        return f"""<D:response>
<D:href>{display}</D:href>
<D:propstat><D:prop>
{coll}{size}<D:getlastmodified>{mtime}</D:getlastmodified>
</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>
</D:response>"""

    def _drain_body(self):
        # PROPFIND carries a request body; if we don't read it, the leftover
        # bytes get parsed as the next request on this keep-alive connection.
        length = int(self.headers.get("Content-Length", "0") or 0)
        if length:
            tlog("drain", length, "bytes")
            data = self.rfile.read(length)
            tlog("drained", len(data))

    def _do_propfind(self):
        tlog("propfind: resolving path")
        try:
            path = self._local_path()
        except ValueError:
            self.send_error(403)
            return
        tlog("propfind: path =", path)
        depth = self.headers.get("Depth", "1")
        if not os.path.exists(path):
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        root = os.path.abspath(self.server.root)
        server_base = urlsplit(self.path).path.rstrip("/")
        if not os.path.isdir(server_base.rstrip("/")) and os.path.isfile(path):
            server_base = os.path.dirname(server_base)
        entries = [self._propfind_entry(path, "", server_base)]
        if os.path.isdir(path) and depth == "1":
            for name in sorted(os.listdir(path)):
                child = os.path.join(path, name)
                rel = server_base + "/" + name
                entries.append(self._propfind_entry(child, name, rel))
        body = ("""<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:">""" + "".join(entries) + "</D:multistatus>").encode()
        tlog("propfind: sending 207, body", len(body), "bytes")
        self.send_response(207)
        self.send_header("Content-Type", "application/xml; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    # --- verbs -----------------------------------------------------------
    def do_OPTIONS(self):
        self.send_response(200)
        self.send_header("Allow", "OPTIONS, GET, PUT, DELETE, PROPFIND, MKCOL")
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_PROPFIND(self):
        self._drain_body()
        if not self._authorized():
            return self._deny()
        self._do_propfind()

    def do_MKCOL(self):
        self._drain_body()
        if not self._authorized():
            return self._deny()
        try:
            path = self._local_path()
        except ValueError:
            self.send_error(403)
            return
        if os.path.exists(path):
            self.send_response(405)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        os.makedirs(path)
        self.send_response(201)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_PUT(self):
        # Read the body before replying: a 401 that leaves the body in the
        # keep-alive stream poisons the next request (same as PROPFIND).
        length = int(self.headers.get("Content-Length", "0") or 0)
        data = self.rfile.read(length) if length else b""
        if not self._authorized():
            return self._deny()
        try:
            path = self._local_path()
        except ValueError:
            self.send_error(403)
            return
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            f.write(data)
        self.send_response(201)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_GET(self):
        if not self._authorized():
            return self._deny()
        try:
            path = self._local_path()
        except ValueError:
            self.send_error(403)
            return
        if not os.path.isfile(path):
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        with open(path, "rb") as f:
            data = f.read()
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Last-Modified", email.utils.formatdate(os.path.getmtime(path), usegmt=True))
        self.end_headers()
        self.wfile.write(data)

    def do_DELETE(self):
        self._drain_body()
        if not self._authorized():
            return self._deny()
        try:
            path = self._local_path()
        except ValueError:
            self.send_error(403)
            return
        if os.path.isdir(path):
            import shutil
            shutil.rmtree(path)
        elif os.path.exists(path):
            os.remove(path)
        else:
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        self.send_response(204)
        self.send_header("Content-Length", "0")
        self.end_headers()


def main():
    port = int(sys.argv[1])
    root = os.path.abspath(sys.argv[2])
    os.makedirs(root, exist_ok=True)
    server = ThreadingHTTPServer(("127.0.0.1", port), WebDavHandler)
    server.root = root
    server.user = sys.argv[3] if len(sys.argv) > 3 else None
    server.password = sys.argv[4] if len(sys.argv) > 4 else None
    print(f"WebDAV test server on http://127.0.0.1:{port}{'' if server.user is None else ' (auth)'}")
    server.serve_forever()


if __name__ == "__main__":
    main()
