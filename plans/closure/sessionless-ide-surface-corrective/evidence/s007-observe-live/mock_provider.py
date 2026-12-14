#!/usr/bin/env python3
"""Credential-free OpenAI-compatible fixture; binds only IPv4 loopback."""
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

BASE = Path(__file__).resolve().parent
PORT_FILE = BASE / "provider-port.txt"
REQUEST_LOG = BASE / "provider-requests.log"
MODEL_ID = "s007-synthetic"


def record(method, path):
    safe_path = path.split("?", 1)[0]
    with REQUEST_LOG.open("a", encoding="utf-8") as f:
        f.write(f"{method} {safe_path}\n")


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, fmt, *args):
        record(self.command, self.path)

    def send_json(self, value):
        body = json.dumps(value, separators=(",", ":")).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path.split("?", 1)[0].endswith("/models"):
            self.send_json({"object": "list", "data": [{"id": MODEL_ID, "object": "model", "created": 1, "owned_by": "s007-fixture"}]})
        else:
            self.send_json({"object": "list", "data": []})

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        request_body = self.rfile.read(length)
        is_live = b"S007_LIVE_EVENT_PROMPT" in request_body
        reply = "S007_LIVE_EVENT_REPLY" if is_live else "S007_SEED_REPLY"
        try:
            request = json.loads(request_body or b"{}")
        except (json.JSONDecodeError, UnicodeDecodeError):
            request = {}
        if request.get("stream"):
            event = {"choices": [{"index": 0, "delta": {"content": reply}, "finish_reason": "stop"}]}
            body = ("data: " + json.dumps(event, separators=(",", ":")) + "\n\ndata: [DONE]\n\n").encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_json({"id": "s007-chat", "object": "chat.completion", "created": 1, "model": MODEL_ID, "choices": [{"index": 0, "message": {"role": "assistant", "content": reply}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})

    def do_HEAD(self):
        self.send_response(200)
        self.send_header("Content-Length", "0")
        self.end_headers()


if __name__ == "__main__":
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    PORT_FILE.write_text(str(server.server_address[1]) + "\n", encoding="utf-8")
    print("listening=127.0.0.1:" + str(server.server_address[1]), flush=True)
    server.serve_forever()
