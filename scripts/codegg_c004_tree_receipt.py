#!/usr/bin/env python3
"""Capture the C004 live file-tree receipt.

Drives one real TUI against a deterministic OpenAI-compatible loopback stub,
has the stub emit a single "write" tool call, and records whether the file
appears in the Files panel tree without any keystroke after the write.

The harness never edits production code. It writes only inside the receipt
directory it creates.
"""

import argparse
import hashlib
import json
import os
import re
import secrets
import shutil
import socket
import subprocess
import sys
import threading
import time
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

TUI_TEST = "/Users/davidbowman/.local/bin/tui-test"
MARKER_PREFIX = "C004_TREE_"
DONE_TEXT = "C004_WRITE_DONE"
PROMPT = "Create the marker file now."


def utc_now():
    return datetime.now(timezone.utc)


def iso(dt):
    return dt.astimezone(timezone.utc).isoformat().replace("+00:00", "Z")


def strip_ansi(text):
    return re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", text)


class StubState:
    def __init__(self, marker, content):
        self.marker = marker
        self.content = content
        self.lock = threading.Lock()
        self.requests = []
        self.tool_calls = []
        self.write_emitted = False
        self.started_at = None
        self.stopped_at = None

    def next_index(self):
        with self.lock:
            self.requests.append({})
            return len(self.requests)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    state = None

    def log_message(self, fmt, *args):
        pass

    def _json(self, obj, status=200):
        body = json.dumps(obj).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)
        self.close_connection = True

    def do_GET(self):
        if self.path.rstrip("/").endswith("/models"):
            self._json(
                {
                    "object": "list",
                    "data": [
                        {"id": "gpt-4o-mini", "object": "model", "owned_by": "loopback"},
                    ],
                }
            )
            return
        self._json({"error": "not found"}, status=404)

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length) if length else b""
        try:
            body = json.loads(raw.decode() or "{}")
        except Exception:
            body = {}
        index = self.state.next_index()
        with self.state.lock:
            self.state.requests[index - 1] = {
                "at": iso(utc_now()),
                "path": self.path,
                "model": body.get("model"),
                "stream": bool(body.get("stream")),
                "message_roles": [
                    m.get("role") for m in body.get("messages", []) if isinstance(m, dict)
                ],
                "tool_names": [
                    (t.get("function") or {}).get("name")
                    for t in body.get("tools", [])
                    if isinstance(t, dict)
                ],
                "has_tool_result": any(
                    isinstance(m, dict) and m.get("role") == "tool"
                    for m in body.get("messages", [])
                ),
            }

        if not self.path.rstrip("/").endswith("/chat/completions"):
            self._json({"error": "not found"}, status=404)
            return

        if not body.get("stream"):
            self._json(
                {
                    "id": "chatcmpl-c004-plain",
                    "object": "chat.completion",
                    "created": 0,
                    "model": body.get("model", "gpt-4o-mini"),
                    "choices": [
                        {
                            "index": 0,
                            "message": {"role": "assistant", "content": DONE_TEXT},
                            "finish_reason": "stop",
                        }
                    ],
                    "usage": {
                        "prompt_tokens": 1,
                        "completion_tokens": 1,
                        "total_tokens": 2,
                    },
                }
            )
            return

        write_tool = None
        for tool in body.get("tools", []):
            if not isinstance(tool, dict):
                continue
            fn = tool.get("function") or {}
            name = fn.get("name") or ""
            if name == "write" or name.endswith(".write") or name.endswith("_write"):
                write_tool = name
                break

        has_tool_result = any(
            isinstance(m, dict) and m.get("role") == "tool"
            for m in body.get("messages", [])
        )
        emit_write = write_tool is not None and not has_tool_result and not self.state.write_emitted

        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("Connection", "close")
        self.end_headers()

        def sse(obj):
            payload = json.dumps(obj, separators=(",", ":"))
            self.wfile.write(("data: " + payload + "\n\n").encode())
            self.wfile.flush()
            time.sleep(0.01)

        def chunk(delta, finish=None):
            return {
                "id": "chatcmpl-c004-stream",
                "object": "chat.completion.chunk",
                "created": 0,
                "model": body.get("model", "gpt-4o-mini"),
                "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
            }

        sse(chunk({"role": "assistant", "content": ""}))
        if emit_write:
            arguments = json.dumps(
                {"path": self.state.marker, "content": self.state.content},
                separators=(",", ":"),
            )
            emitted_at = iso(utc_now())
            with self.state.lock:
                self.state.write_emitted = True
                self.state.tool_calls.append(
                    {
                        "at": emitted_at,
                        "request_index": index,
                        "tool_name": write_tool,
                        "arguments": json.loads(arguments),
                        "wire_arguments": arguments,
                    }
                )
            sse(
                chunk(
                    {
                        "tool_calls": [
                            {
                                "index": 0,
                                "id": "call_c004_write_1",
                                "type": "function",
                                "function": {"name": write_tool, "arguments": arguments},
                            }
                        ]
                    }
                )
            )
            sse(chunk({}, finish="tool_calls"))
        else:
            sse(chunk({"content": DONE_TEXT}))
            sse(chunk({}, finish="stop"))
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()
        self.close_connection = True


class Harness:
    def __init__(self, args, run_dir):
        self.args = args
        self.run_dir = run_dir
        self.repo = Path(args.repo_root).resolve()
        self.binary = Path(args.binary).resolve()
        self.session = "c004-" + args.suffix
        self.commands = []
        self.started_at = utc_now()
        self.home = run_dir / "home"
        self.data = run_dir / "data"
        self.daemon = run_dir / "daemon"
        self.socket_alias = Path("/tmp") / ("c004-" + secrets.token_hex(6))
        self.socket_endpoint = self.socket_alias / "core.sock"
        self.tmp = run_dir / "tmp"
        self.xdg_config = run_dir / "xdg-config"
        self.xdg_data = run_dir / "xdg-data"
        self.workspace = run_dir / "workspace"
        self.config_path = self.workspace / ".codegg" / "codegg.jsonc"
        self.marker = MARKER_PREFIX + secrets.token_hex(4) + ".txt"
        self.content = (
            "C004 marker written by the write tool at "
            + iso(utc_now())
            + "\n"
        )
        self.stub_state = StubState(self.marker, self.content)
        self.server = None
        self.port = None
        self.log = []

    # -- recording -----------------------------------------------------
    def note(self, line):
        self.log.append(line)
        print(line, flush=True)

    def redact(self, value):
        if isinstance(value, str):
            for source, replacement in (
                (str(self.run_dir), "$RECEIPT"),
                (str(self.socket_alias), "$SOCKET_DIR"),
                (str(self.repo), "$WORKTREE"),
                (str(Path.home()), "$HOME"),
                (TUI_TEST, "tui-test"),
            ):
                value = value.replace(source, replacement)
            return value
        if isinstance(value, list):
            return [self.redact(item) for item in value]
        if isinstance(value, dict):
            return {key: self.redact(item) for key, item in value.items()}
        return value

    def record(self, label, argv, proc, started, finished):
        entry = {
            "label": label,
            "argv": self.redact(argv),
            "started_at": iso(started),
            "finished_at": iso(finished),
            "exit_code": proc.returncode,
        }
        self.commands.append(entry)
        cmd_dir = self.run_dir / "commands"
        cmd_dir.mkdir(parents=True, exist_ok=True)
        index = len(self.commands)
        (cmd_dir / f"{index:02d}-{label}.stdout.txt").write_text(
            self.redact(proc.stdout or "")
        )
        (cmd_dir / f"{index:02d}-{label}.stderr.txt").write_text(
            self.redact(proc.stderr or "")
        )
        with (self.run_dir / "commands.jsonl").open("a") as fh:
            fh.write(json.dumps(entry, sort_keys=True) + "\n")
        self.note(
            f"[{index:02d}] {label}: exit={proc.returncode} "
            f"({(finished - started).total_seconds():.2f}s)"
        )
        return proc

    def run(self, label, argv, required=True, timeout=180, env=None):
        started = utc_now()
        try:
            proc = subprocess.run(
                argv, capture_output=True, text=True, timeout=timeout, env=env
            )
        except subprocess.TimeoutExpired as error:
            proc = subprocess.CompletedProcess(argv, 124, error.stdout or "", "timeout")
        finished = utc_now()
        self.record(label, argv, proc, started, finished)
        if required and proc.returncode != 0:
            raise RuntimeError(f"{label} failed with exit {proc.returncode}")
        return proc

    def tui(self, label, argv_after_session, required=True, timeout=180):
        return self.run(
            label,
            [TUI_TEST, "-v", "--session", self.session] + argv_after_session,
            required=required,
            timeout=timeout,
        )

    def tui_json(self, label, argv_after_session, required=True, timeout=180):
        proc = self.tui(label, ["--json"] + argv_after_session, required, timeout)
        try:
            return proc, json.loads(proc.stdout)
        except Exception:
            return proc, None

    # -- setup ---------------------------------------------------------
    def prepare(self):
        for directory in [
            self.home,
            self.data,
            self.daemon,
            self.tmp,
            self.xdg_config,
            self.xdg_data,
            self.workspace,
        ]:
            directory.mkdir(parents=True, exist_ok=True)
        (self.home / ".isolated-home-marker").write_text("c004 isolated home\n")
        # The agent's managed scratch tree lives under the user cache directory
        # (dirs::cache_dir()), and a missing root is refused as "not a real
        # directory" before the first turn can run. Creating it keeps the run
        # inside the isolated HOME instead of reaching the real one.
        (self.home / "Library" / "Caches").mkdir(parents=True, exist_ok=True)
        (self.data / ".isolated-data-marker").write_text("c004 isolated data\n")
        (self.daemon / ".isolated-daemon-marker").write_text("c004 isolated daemon\n")
        (self.workspace / "README.md").write_text(
            "# C004 receipt workspace\n\nThis directory is disposable.\n"
        )
        (self.workspace / "notes").mkdir(exist_ok=True)
        (self.workspace / "notes" / "alpha.txt").write_text("alpha\n")
        config = {
            "mcp": {},
            "model": "openai/gpt-4o-mini",
            "plugin": [],
            "provider": {
                "openai": {
                    "auth": {"type": "api_key", "value": "c004-loopback-only"},
                    "base_url": f"http://127.0.0.1:{self.port}/v1",
                }
            },
            "provider_connections": {},
            "permission": {
                "read": "allow",
                "glob": "allow",
                "grep": "allow",
                "write": "allow",
                "edit": "allow",
            },
        }
        (self.workspace / ".codegg").mkdir(exist_ok=True)
        self.config_path.write_text(json.dumps(config, indent=2) + "\n")

    def start_stub(self):
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            self.port = sock.getsockname()[1]
        handler = type("C004Handler", (Handler,), {"state": self.stub_state})
        self.server = ThreadingHTTPServer(("127.0.0.1", self.port), handler)
        self.server.daemon_threads = True
        self.stub_state.started_at = iso(utc_now())
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.note(f"stub listening on 127.0.0.1:{self.port}")

    def stop_stub(self):
        if self.server is not None:
            self.server.shutdown()
            self.server.server_close()
            self.stub_state.stopped_at = iso(utc_now())

    def child_env(self):
        env = [
            "--env", f"HOME={self.home}",
            "--env", f"XDG_CONFIG_HOME={self.xdg_config}",
            "--env", f"XDG_DATA_HOME={self.xdg_data}",
            "--env", f"TMPDIR={self.tmp}",
            "--env", f"CODEGG_DAEMON_HOME={self.daemon}",
            "--env", f"CODEGG_DATA_HOME={self.data}",
            "--env", f"CODEGG_TUI_CONFIG={self.config_path}",
            "--env", "RUST_LOG=codegg=debug,codegg_tui=debug",
        ]
        if self.args.daemon_attached:
            env.extend(["--env", f"CODEGG_CORE_ENDPOINT={self.socket_endpoint}"])
        return env

    def isolated_process_env(self):
        env = os.environ.copy()
        env.update({
            "HOME": str(self.home),
            "XDG_CONFIG_HOME": str(self.xdg_config),
            "XDG_DATA_HOME": str(self.xdg_data),
            "TMPDIR": str(self.tmp),
            "CODEGG_DAEMON_HOME": str(self.daemon),
            "CODEGG_CORE_ENDPOINT": str(self.socket_endpoint),
            "CODEGG_DATA_HOME": str(self.data),
            "CODEGG_TUI_CONFIG": str(self.config_path),
            "RUST_LOG": "codegg=debug,codegg_tui=debug",
        })
        return env

    def stop_daemon(self):
        if not self.args.daemon_attached or not (self.daemon / "daemon.json").is_file():
            return None
        return self.run(
            "stop-isolated-daemon",
            [str(self.binary), "daemon", "stop", "--endpoint", str(self.socket_endpoint)],
            required=False,
            timeout=30,
            env=self.isolated_process_env(),
        )

    def launch_argv(self):
        core_args = [str(self.binary)]
        if not self.args.daemon_attached:
            core_args.append("--standalone")
        core_args.extend([
            "--cwd", str(self.workspace),
            "--model", "openai/gpt-4o-mini",
            "--yolo", "--sandbox", "workspace-write",
        ])
        return (
            [TUI_TEST, "-v", "--session", self.session, "run", "--backend", "xtermjs",
             "--cols", str(self.args.cols), "--rows", str(self.args.rows),
             "--cwd", str(self.workspace)]
            + self.child_env()
            + ["--"]
            + core_args
        )

    # -- interaction ---------------------------------------------------
    def wait_ready(self):
        for text in ["Type a prompt to begin", "Ask anything"]:
            proc = self.tui("wait-ready-" + re.sub(r"\W+", "-", text.lower()),
                            ["expect", "text", text, "--timeout", "30000"],
                            required=False, timeout=60)
            if proc.returncode == 0:
                return text
        raise RuntimeError("TUI never showed a ready prompt")

    def open_files_panel(self):
        self.tui("escape-to-normal", ["key", "press", "Escape"])
        normal = self.tui("expect-normal", ["expect", "text", "[NOR]", "--timeout", "2000"],
                          required=False, timeout=10)
        if normal.returncode != 0:
            # A startup dialog may have taken the first Escape; dismiss again.
            self.tui("escape-to-normal-2", ["key", "press", "Escape"])
            self.tui("expect-normal-2", ["expect", "text", "[NOR]", "--timeout", "5000"])
        self.tui("open-panel-manager", ["key", "press", "Shift+S"])
        self.tui("expect-panels-dialog", ["expect", "text", "Panels", "--timeout", "5000"])
        self.tui("filter-insert", ["key", "press", "i"])
        # The manager matches a row on its label, its title and its hint, and
        # "files" also matches Session, Diff and Review through their hints, so
        # the cursor would load whichever row comes first in the registry.
        # "browse" appears only in the Files hint, so the row that loads is the
        # file tree and no other.
        self.tui("type-filter", ["type", "browse"])
        self.tui("expect-files-row", ["expect", "text", "Files", "--timeout", "5000"])
        self.tui("expect-unique-match", ["expect", "text", "(1/", "--timeout", "5000"])
        self.tui("load-files-panel", ["key", "press", "Enter"])
        self.tui("expect-panel-title", ["expect", "text", "Files", "--timeout", "10000"])
        self.tui("expect-root-listing", ["expect", "text", "README.md", "--timeout", "20000"])
        # A loaded panel takes the keyboard, and `Shift+H` is the documented
        # way back to the main buffer from a right-hand column. Then `i` puts
        # the composer in Insert, so the prompt reaches the composer instead of
        # the panel's own filter box.
        self.tui("leave-panel", ["key", "press", "H"])
        self.tui("composer-insert", ["key", "press", "i"])
        self.tui("expect-insert", ["expect", "text", "[INS]", "--timeout", "5000"])

    def capture(self, prefix):
        svg = self.run_dir / f"frame-{prefix}.svg"
        self.tui("screenshot-" + prefix, ["screenshot", str(svg)])
        proc, data = self.tui_json("text-" + prefix, ["text"])
        text = (data or {}).get("data", {}).get("text", proc.stdout or "")
        (self.run_dir / f"frame-{prefix}.txt").write_text(text)
        full = self.tui("text-full-" + prefix, ["text", "--full"])
        (self.run_dir / f"frame-{prefix}-full.txt").write_text(full.stdout or "")
        return text

    def find_marker(self, label):
        proc, data = self.tui_json(label, ["find", "text", self.marker], required=False)
        matches = []
        if data and data.get("data"):
            matches = data["data"].get("matches", [])
        return proc, matches

    def wait_panel_marker(self, panel_x):
        """Poll read-only find commands until the marker is inside the panel."""
        deadline = time.time() + 20
        poll = 0
        last = None
        while time.time() < deadline:
            poll += 1
            proc, matches = self.find_marker(f"find-marker-panel-poll-{poll:03d}")
            last = (proc, matches)
            in_panel = [
                match for match in matches
                if panel_x is not None
                and match.get("start", {}).get("column", -1) >= panel_x
            ]
            if in_panel:
                return proc, matches, in_panel, poll, f"find-marker-panel-poll-{poll:03d}"
            time.sleep(0.1)
        return last[0], last[1], [], poll, None

    # -- verification --------------------------------------------------
    def panel_column(self, frame_text):
        column = None
        for line in frame_text.splitlines():
            match = re.search(r"┌\s*Files\b", line)
            if match:
                column = match.start()
        return column

    def verify(self, before_text, after_text, before_matches, after_matches,
               done_observed, panel_x, observed_label, log_evidence):
        marker_path = self.workspace / self.marker
        exists = marker_path.is_file()
        stat = marker_path.stat() if exists else None
        sha = hashlib.sha256(marker_path.read_bytes()).hexdigest() if exists else None
        content_matches = (
            marker_path.read_text() == self.content if exists else False
        )
        panel_after_x = self.panel_column(after_text)
        if panel_x is None:
            panel_x = panel_after_x
        in_panel = [
            match for match in after_matches
            if panel_x is not None and match.get("start", {}).get("column", -1) >= panel_x
        ]
        marker_row = None
        frame_line = None
        if in_panel:
            row = in_panel[0]["start"]["row"]
            lines = after_text.splitlines()
            if 0 <= row < len(lines):
                marker_row = row
                frame_line = lines[row]
        mtime = iso(datetime.fromtimestamp(stat.st_mtime, timezone.utc)) if stat else None
        lower = mtime
        upper = None
        if observed_label is not None:
            for command in self.commands:
                if command["label"] == observed_label:
                    upper = command["finished_at"]
        if upper is None:
            for command in self.commands:
                if command["label"].startswith("expect-marker"):
                    upper = command["finished_at"]
                    break
        input_verbs = {"key", "type", "submit", "write", "mouse", "click", "scroll", "paste"}
        between = []
        inputs_between = []
        if lower is not None and upper is not None:
            for command in self.commands:
                if command["started_at"] >= lower and command["started_at"] <= upper:
                    verb = command["argv"][4] if len(command["argv"]) > 4 else ""
                    between.append({"label": command["label"], "verb": verb,
                                    "started_at": command["started_at"],
                                    "finished_at": command["finished_at"],
                                    "exit_code": command["exit_code"]})
                    if verb in input_verbs:
                        inputs_between.append(command["label"])
        def log_time(line):
            match = re.match(r"^(\S+Z)", line)
            return match.group(1) if match else None

        listing = log_evidence.get("tree_listing_task_lines", [])
        stale = log_evidence.get("stale_discard_lines", [])
        listing_after_write = [
            line for line in listing
            if lower is not None and (log_time(line) or "") >= lower
        ]
        assertions = [
            {
                "name": "daemon log records a file_tree_listing task after the marker write",
                "outcome": "pass" if listing_after_write else "fail",
                "evidence": listing_after_write[:1],
            },
            {
                "name": "no stale file-change refresh was discarded",
                "outcome": "pass" if not stale else "fail",
                "evidence": stale[:1],
            },
            {
                "name": "marker file exists",
                "outcome": "pass" if exists else "fail",
                "evidence": str(marker_path),
            },
            {
                "name": "marker content is exactly the tool-call content",
                "outcome": "pass" if content_matches else "fail",
                "evidence": sha,
            },
            {
                "name": "marker absent from the frame before the turn",
                "outcome": "pass" if not before_matches else "fail",
                "evidence": f"find matched {len(before_matches)} time(s) before submit",
            },
            {
                "name": "marker present in the frame after the turn",
                "outcome": "pass" if after_matches else "fail",
                "evidence": f"find matched {len(after_matches)} time(s)",
            },
            {
                "name": "marker match lies inside the Files panel",
                "outcome": "pass" if in_panel else "fail",
                "evidence": f"panel column {panel_x}; matches {after_matches}",
            },
            {
                "name": "turn completion observed",
                "outcome": "pass" if done_observed else "fail",
                "evidence": DONE_TEXT,
            },
            {
                "name": "Files panel is docked while the composer is focused",
                "outcome": "pass" if panel_x is not None and panel_after_x == panel_x
                and "[INS]" in before_text else "fail",
                "evidence": f"panel column before={panel_x}, after={panel_after_x}; composer insert mode={('[INS]' in before_text)}",
            },
            {
                "name": "no input command between the file write and the tree observation",
                "outcome": "pass" if not inputs_between else "fail",
                "evidence": f"{len(between)} command(s) between; input commands: {inputs_between}",
            },
        ]
        if self.args.daemon_attached:
            assertions.append({
                "name": "TUI used the isolated daemon-attached transport",
                "outcome": "pass" if log_evidence.get("exists") else "fail",
                "evidence": "default socket core mode; isolated daemon.log exists",
            })
        verdict = "pass" if all(a["outcome"] == "pass" for a in assertions) else "fail"
        return {
            "verdict": verdict,
            "assertions": assertions,
            "marker": {
                "relative_path": self.marker,
                "absolute_path": f"$WORKSPACE/{self.marker}",
                "content": self.content,
                "sha256": sha,
                "mtime_utc": mtime,
                "existed_before_submit": bool(before_matches),
            },
            "tree": {
                "panel_column": panel_x,
                "marker_matches": after_matches,
                "marker_match_in_panel": in_panel[0] if in_panel else None,
                "marker_row": marker_row,
                "frame_line": frame_line,
            },
            "no_keystroke": {
                "write_completed_at": lower,
                "tree_observed_at": upper,
                "commands_between": between,
                "input_commands_between": inputs_between,
            },
        }

    def daemon_log_evidence(self):
        log_path = self.daemon / "daemon.log"
        if not log_path.is_file():
            return {"path": "$DAEMON_HOME/daemon.log", "exists": False, "lines": []}
        lines = strip_ansi(log_path.read_text(errors="replace")).splitlines()
        picked = [
            line for line in lines
            if "file_tree_listing" in line
            or "discarded stale file-change tree refresh" in line
        ]
        return {
            "path": "$DAEMON_HOME/daemon.log",
            "exists": True,
            "tree_listing_task_lines": [l for l in picked if "file_tree_listing" in l],
            "stale_discard_lines": [l for l in picked if "discarded stale" in l],
            "all_matching_lines": picked,
        }

    def redact_daemon_log(self):
        log_path = self.daemon / "daemon.log"
        if log_path.is_file():
            text = strip_ansi(log_path.read_text(errors="replace"))
            log_path.write_text(self.redact(text))

    # -- main ----------------------------------------------------------
    def execute(self):
        # The stub binds its port first: `prepare` writes the provider base URL
        # into the isolated config, and a config written before the port is
        # known carries "127.0.0.1:None" and fails as an invalid URL.
        self.start_stub()
        self.prepare()
        if str(self.port) not in self.config_path.read_text():
            raise RuntimeError("isolated config does not carry the stub port")
        before_text = ""
        after_text = ""
        before_matches = []
        after_matches = []
        done_observed = False
        panel_x = None
        observed_label = None
        failure = None
        try:
            if self.args.daemon_attached:
                if self.socket_alias.exists() or self.socket_alias.is_symlink():
                    raise RuntimeError("short daemon socket alias already exists")
                self.socket_alias.symlink_to(self.daemon, target_is_directory=True)
            self.run(
                "validate-isolated-config",
                [str(self.binary), "validate", "--config", str(self.config_path)],
                timeout=60,
            )
            launch = self.run("launch-tui", self.launch_argv(), timeout=60)
            self.note("launch stdout: " + (launch.stdout or "").strip())
            ready = self.wait_ready()
            self.note("ready text: " + ready)
            self.open_files_panel()
            before_text = self.capture(f"before-{self.args.cols}x{self.args.rows}")
            panel_x = self.panel_column(before_text)
            if panel_x is None:
                raise RuntimeError("Files panel title not found in the before frame")
            self.note(f"Files panel column: {panel_x}")
            _, before_matches = self.find_marker("find-marker-before-submit")
            if before_matches:
                raise RuntimeError("marker already present before the turn")
            self.tui("submit-prompt", ["submit", PROMPT])
            self.tui("expect-marker", ["expect", "text", self.marker, "--timeout", "45000"],
                     timeout=60)
            poll_proc, after_matches, in_panel, poll_count, observed_label = (
                self.wait_panel_marker(panel_x)
            )
            self.note(f"panel-marker poll: {poll_count} attempt(s), in panel={bool(in_panel)}")
            if not in_panel:
                raise RuntimeError("marker never appeared inside the Files panel")
            after_text = self.capture(f"{self.args.cols}x{self.args.rows}")
            done = self.tui("expect-turn-complete",
                            ["expect", "text", DONE_TEXT, "--timeout", "45000"],
                            required=False, timeout=60)
            done_observed = done.returncode == 0
            self.tui("escape-to-normal-final", ["key", "press", "Escape"], required=False)
            self.tui("arm-exit", ["key", "press", "Ctrl+C"], required=False)
            self.tui("expect-exit-arm",
                     ["expect", "text", "press ctrl+c again to exit", "--timeout", "3000"],
                     required=False, timeout=10)
            self.tui("confirm-exit", ["key", "press", "Ctrl+C"], required=False)
            self.tui("wait-exit", ["wait", "exit", "--timeout", "15000"],
                     required=False, timeout=30)
        except Exception as error:  # noqa: BLE001 - the receipt records the failure.
            failure = str(error)
            self.note("FAILURE: " + failure)
        finally:
            self.tui("close-harness-session", ["close"], required=False, timeout=30)
            stopped = self.stop_daemon()
            if stopped is not None and stopped.returncode != 0:
                stop_failure = f"isolated daemon stop failed with exit {stopped.returncode}"
                failure = f"{failure}; {stop_failure}" if failure else stop_failure
            self.stop_stub()
            if self.socket_alias.is_symlink():
                self.socket_alias.unlink()

        log_evidence = self.daemon_log_evidence()
        self.redact_daemon_log()
        evidence = self.verify(
            before_text, after_text, before_matches, after_matches, done_observed,
            panel_x, observed_label, log_evidence,
        )
        if failure:
            evidence["verdict"] = "fail"
            evidence["assertions"].append(
                {"name": "harness completed", "outcome": "fail", "evidence": failure}
            )
        receipt = {
            "milestone": "C004",
            "kind": "live file-tree refresh receipt",
            "captured_at": iso(utc_now()),
            "run_dir": str(self.run_dir.relative_to(self.repo)),
            "verdict": evidence["verdict"],
            "assertion_count": len(evidence["assertions"]),
            "failure": failure,
            "launch": {
                "program": "target/debug/codegg",
                "mode": "daemon-attached (default socket core)" if self.args.daemon_attached
                else "standalone (in-process core)",
                "args": (["--cwd", str(self.workspace), "--model", "openai/gpt-4o-mini",
                          "--yolo", "--sandbox", "workspace-write"] if self.args.daemon_attached
                         else ["--standalone", "--cwd", str(self.workspace),
                               "--model", "openai/gpt-4o-mini", "--yolo",
                               "--sandbox", "workspace-write"]),
                "backend": "xtermjs",
                "size": {"cols": self.args.cols, "rows": self.args.rows},
                "session": self.session,
            },
            "provider": {
                "kind": "deterministic OpenAI-compatible loopback stub",
                "endpoint": f"http://127.0.0.1:{self.port}/v1",
                "stub_started_at": self.stub_state.started_at,
                "stub_stopped_at": self.stub_state.stopped_at,
                "requests": self.stub_state.requests,
            },
            "isolation": {
                "workspace": str(self.workspace.relative_to(self.repo)),
                "home": str(self.home.relative_to(self.repo)),
                "data": str(self.data.relative_to(self.repo)),
                "daemon": str(self.daemon.relative_to(self.repo)),
                "tmp": str(self.tmp.relative_to(self.repo)),
                "xdg_config": str(self.xdg_config.relative_to(self.repo)),
                "xdg_data": str(self.xdg_data.relative_to(self.repo)),
                "config": str(self.config_path.relative_to(self.repo)),
            },
            "tool_call": {
                "calls": self.stub_state.tool_calls,
                "note": "the stub, not the model, chose the path and content; the TUI executed the write tool call it received",
            },
            "marker": evidence["marker"],
            "tree": evidence["tree"],
            "assertions": evidence["assertions"],
            "no_keystroke": evidence["no_keystroke"],
            "daemon_log": log_evidence,
            "commands": self.redact(self.commands),
            "files": {
                "frame_svg": f"frame-{self.args.cols}x{self.args.rows}.svg",
                "frame_text": f"frame-{self.args.cols}x{self.args.rows}.txt",
                "before_svg": f"frame-before-{self.args.cols}x{self.args.rows}.svg",
                "before_text": f"frame-before-{self.args.cols}x{self.args.rows}.txt",
                "commands": "commands.jsonl",
            },
            "harness_log": self.redact(self.log),
        }
        receipt = self.redact(receipt)
        (self.run_dir / "stub-tool-calls.json").write_text(
            json.dumps(self.stub_state.tool_calls, indent=2) + "\n"
        )
        (self.run_dir / "stub-requests.json").write_text(
            json.dumps(self.stub_state.requests, indent=2) + "\n"
        )
        (self.run_dir / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
        self.note("verdict: " + evidence["verdict"])
        return 0 if evidence["verdict"] == "pass" else 1


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--cols", type=int, required=True)
    parser.add_argument("--rows", type=int, required=True)
    parser.add_argument("--suffix", required=True)
    parser.add_argument("--repo-root", required=True)
    parser.add_argument("--binary", required=True)
    parser.add_argument("--daemon-attached", action="store_true")
    args = parser.parse_args()

    stamp = utc_now().strftime("%Y%m%dT%H%M%SZ")
    repo = Path(args.repo_root).resolve()
    run_dir = (
        repo / "plans" / "closure" / "sessionless-workspace-authority-corrective"
        / "receipts" / f"c004-{stamp}-{args.suffix}"
    )
    if run_dir.exists():
        print(f"refusing to reuse {run_dir}", file=sys.stderr)
        return 2
    run_dir.mkdir(parents=True)
    harness = Harness(args, run_dir)
    return harness.execute()


if __name__ == "__main__":
    sys.exit(main())
