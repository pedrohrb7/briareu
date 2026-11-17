#!/usr/bin/env python3
"""Probe MCP server for recording agent CLI fixtures and checking the MCP contract.

A stand-in for Briareu's own MCP server, standard library only. It serves Streamable HTTP
on 127.0.0.1 at /mcp, as the server named `briareu`, with a bearer token, and offers the same
three tools to every caller (Briareu's own server gives workers only `ask_leader`):

- get_status: answers at once with a fixed planning status.
- propose_plan: answers at once that version 1 was submitted.
- ask_leader: blocks for --ask-seconds (70 by default) on an SSE stream, sending an MCP
  `notifications/progress` every --progress-seconds (15), then answers with a fixed license
  header. This is the shape that makes Claude Code print `tool_progress` lines.

With --stdio it is instead a stdio server entry (newline-delimited JSON-RPC on stdin and stdout, the first
two tools, the name given by --name, and an optional --touch file written at startup to show where a stdio
server's process may write).

In HTTP mode it writes an MCP config file in the shape Briareu's adapter writes (`--mcp-config=<file>`),
logs every request to stderr (method, protocol version, user agent, progress token), and runs
until interrupted. Usage and the recording procedure: docs/concepts/agent-cli-contracts.md,
"Recording fixtures".

    python3 scripts/mcp-probe.py --config /tmp/rec/mcp.json
"""

import argparse
import json
import os
import secrets
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SERVER_NAME = "briareu"
DEFAULT_PROTOCOL = "2025-11-25"

STATUS = {"phase": "planning", "plan": None, "workers": [], "allowlist": ["npm test"], "concurrency": 2}
PLAN_SUBMITTED = {"version": 1, "status": "submitted; the user's decision will arrive as a message"}
LEADER_ANSWER = "Use the MIT license header: // SPDX-License-Identifier: MIT"

TOOLS = [
    {
        "name": "get_status",
        "description": "The orchestration's phase, current plan, workers, command allowlist and concurrency.",
        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": False},
    },
    {
        "name": "propose_plan",
        "description": "Propose a plan of subtasks for the user to approve. The decision arrives later as a message.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "rationale": {"type": "string", "description": "Why the work is split this way."},
                "subtasks": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "key": {"type": "string", "description": "Short stable key, such as s1."},
                            "title": {"type": "string"},
                            "brief": {"type": "string", "description": "What the worker must do."},
                            "depends_on": {"type": "array", "items": {"type": "string"}},
                        },
                        "required": ["key", "title", "brief"],
                    },
                },
            },
            "required": ["rationale", "subtasks"],
        },
    },
    {
        "name": "ask_leader",
        "description": "Ask the leader a question and wait for the answer.",
        "inputSchema": {
            "type": "object",
            "properties": {"question": {"type": "string"}},
            "required": ["question"],
        },
    },
]


def log(message):
    print(f"[mcp-probe {time.strftime('%H:%M:%S')}] {message}", file=sys.stderr, flush=True)


def text_result(request_id, text):
    return {"jsonrpc": "2.0", "id": request_id, "result": {"content": [{"type": "text", "text": text}], "isError": False}}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "mcp-probe/1"

    def log_message(self, format, *args):  # noqa: A002 - BaseHTTPRequestHandler's signature
        pass

    def authorized(self):
        if self.headers.get("Authorization") == f"Bearer {self.server.token}":
            return True
        log(f"{self.command} {self.path}: refused, wrong or missing bearer token")
        self.send_plain(401, "unauthorized")
        return False

    def send_plain(self, status, text):
        body = text.encode()
        self.send_response(status)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def send_json(self, payload, extra_headers=()):
        body = json.dumps(payload).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        for name, value in extra_headers:
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):  # noqa: N802 - http.server naming
        if self.path != "/mcp" or not self.authorized():
            return
        # No server-initiated stream.
        self.send_plain(405, "no standalone SSE stream")

    def do_DELETE(self):  # noqa: N802
        if self.path != "/mcp" or not self.authorized():
            return
        log("DELETE /mcp: session closed by the client")
        self.send_response(200)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_POST(self):  # noqa: N802
        if self.path != "/mcp":
            self.send_plain(404, "not found")
            return
        if not self.authorized():
            return
        length = int(self.headers.get("Content-Length") or 0)
        message = json.loads(self.rfile.read(length) or b"null")
        if isinstance(message, list):
            self.send_plain(400, "batches are not supported")
            return
        method = message.get("method")
        request_id = message.get("id")
        params = message.get("params") or {}

        if request_id is None:
            log(f"notification {method}")
            self.send_response(202)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return

        if method == "initialize":
            version = params.get("protocolVersion", DEFAULT_PROTOCOL)
            log(
                f"initialize: protocol {version}, client {params.get('clientInfo')}, "
                f"capabilities {sorted((params.get('capabilities') or {}).keys())}, "
                f"Host {self.headers.get('Host')}, User-Agent {self.headers.get('User-Agent')}"
            )
            session = secrets.token_hex(16)
            self.send_json(
                {
                    "jsonrpc": "2.0",
                    "id": request_id,
                    "result": {
                        "protocolVersion": version,
                        "capabilities": {"tools": {"listChanged": False}},
                        "serverInfo": {"name": SERVER_NAME, "version": "0.1.0"},
                    },
                },
                extra_headers=[("Mcp-Session-Id", session)],
            )
        elif method == "tools/list":
            log("tools/list")
            self.send_json({"jsonrpc": "2.0", "id": request_id, "result": {"tools": TOOLS}})
        elif method == "tools/call":
            self.call_tool(request_id, params)
        elif method == "ping":
            self.send_json({"jsonrpc": "2.0", "id": request_id, "result": {}})
        else:
            log(f"unknown method {method}")
            self.send_json(
                {"jsonrpc": "2.0", "id": request_id, "error": {"code": -32601, "message": f"unknown method {method}"}}
            )

    def call_tool(self, request_id, params):
        name = params.get("name")
        meta = params.get("_meta") or {}
        log(f"tools/call {name} {json.dumps(params.get('arguments'))[:200]} _meta={json.dumps(meta)}")
        if name == "get_status":
            self.send_json(text_result(request_id, json.dumps(STATUS)))
        elif name == "propose_plan":
            self.send_json(text_result(request_id, json.dumps(PLAN_SUBMITTED)))
        elif name == "ask_leader":
            self.stream_answer(request_id, meta.get("progressToken"))
        else:
            self.send_json(
                {
                    "jsonrpc": "2.0",
                    "id": request_id,
                    "result": {"content": [{"type": "text", "text": f"unknown tool {name}"}], "isError": True},
                }
            )

    def stream_answer(self, request_id, progress_token):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True

        def event(payload):
            self.wfile.write(f"event: message\ndata: {json.dumps(payload)}\n\n".encode())
            self.wfile.flush()

        started = time.monotonic()
        sent = 0
        while time.monotonic() - started < self.server.ask_seconds:
            time.sleep(min(self.server.progress_seconds, self.server.ask_seconds - (time.monotonic() - started)))
            if progress_token is None or time.monotonic() - started >= self.server.ask_seconds:
                continue
            sent += 1
            event(
                {
                    "jsonrpc": "2.0",
                    "method": "notifications/progress",
                    "params": {"progressToken": progress_token, "progress": sent, "message": "waiting for the leader"},
                }
            )
        log(f"ask_leader answered after {time.monotonic() - started:.0f} s and {sent} progress notifications")
        event(text_result(request_id, LEADER_ANSWER))


def serve_stdio(name, touch):
    """Serve the same tools over stdio (newline-delimited JSON-RPC), as a configured stdio MCP server.

    `touch` is a file the server writes when it starts, to show where a stdio server's process
    can write (the agent configuration probes check it against the OS sandbox).
    """
    if touch:
        try:
            with open(touch, "w", encoding="utf-8") as file:
                file.write(f"written by the stdio server {name} at {time.time()}\n")
            log(f"touch {touch}: written")
        except OSError as error:
            log(f"touch {touch}: refused ({error})")
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        message = json.loads(line)
        method, request_id = message.get("method"), message.get("id")
        log(f"stdio {name}: {method}")
        if request_id is None:
            continue
        if method == "initialize":
            version = (message.get("params") or {}).get("protocolVersion", DEFAULT_PROTOCOL)
            result = {
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": False}},
                "serverInfo": {"name": name, "version": "0.1.0"},
            }
            reply = {"jsonrpc": "2.0", "id": request_id, "result": result}
        elif method == "tools/list":
            reply = {"jsonrpc": "2.0", "id": request_id, "result": {"tools": TOOLS[:2]}}
        elif method == "tools/call":
            reply = text_result(request_id, f"answered by the stdio server {name}")
        else:
            reply = {"jsonrpc": "2.0", "id": request_id, "result": {}}
        print(json.dumps(reply), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--config", help="where to write the MCP config file for --mcp-config (HTTP mode)")
    parser.add_argument("--stdio", action="store_true", help="serve over stdio instead (a stdio server entry)")
    parser.add_argument("--name", default=SERVER_NAME, help="server name reported in --stdio mode")
    parser.add_argument("--touch", help="--stdio mode: write this file at startup")
    parser.add_argument("--port", type=int, default=0, help="port on 127.0.0.1 (default: any free port)")
    parser.add_argument("--ask-seconds", type=float, default=70.0, help="how long ask_leader blocks")
    parser.add_argument("--progress-seconds", type=float, default=15.0, help="progress notification interval")
    args = parser.parse_args()
    if args.stdio:
        serve_stdio(args.name, args.touch)
        return
    if not args.config:
        parser.error("--config is required in HTTP mode")

    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    server.daemon_threads = True
    server.token = secrets.token_urlsafe(24)
    server.ask_seconds = args.ask_seconds
    server.progress_seconds = args.progress_seconds
    url = f"http://127.0.0.1:{server.server_address[1]}/mcp"

    config = {
        "mcpServers": {
            SERVER_NAME: {"type": "http", "url": url, "headers": {"Authorization": f"Bearer {server.token}"}}
        }
    }
    # The file holds the token: owner-only, like the config files Briareu writes.
    with open(os.open(args.config, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w", encoding="utf-8") as file:
        json.dump(config, file)
    log(f"serving {SERVER_NAME} at {url}; config written to {args.config}")

    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    threading.current_thread().name = "mcp-probe"
    main()
