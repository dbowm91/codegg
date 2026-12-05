#!/usr/bin/env python3
"""Isolated, repeatable C006 proof of whether an accepted turn survives a TUI close."""

from __future__ import annotations

import argparse
import json
import os
import shutil
import socketserver
import sqlite3
import subprocess
import sys
import threading
import time
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
RECEIPTS = ROOT / "plans/closure/sessionless-workspace-authority-corrective/receipts"
MARKERS = ("C006_BEFORE_CLOSE", "C006_DURING_CLOSE", "C006_COMPLETE")
DETACH_PATH_SYMBOLS = (
    "crates/codegg-tui/src/runtime/event_loop.rs::run_event_loop",
    "crates/codegg-tui/src/app/mod.rs::App::prepare_shutdown",
    "src/core/transport/daemon_socket.rs::handle_client",
    "src/core/daemon.rs::CoreDaemon::note_client_disconnected",
)
IDENTITY_FIELDS = ("session_id", "submission_id", "turn_id")


def check_receipt(receipt_path: Path) -> int:
    failures: list[str] = []
    try:
        receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        print(f"receipt check failed: cannot read {receipt_path}: {error}", file=sys.stderr)
        return 1
    if not isinstance(receipt, dict):
        print(f"receipt check failed: {receipt_path} must contain a JSON object", file=sys.stderr)
        return 1

    identities: list[tuple[str, dict[str, Any]]] = []
    for phase, filename in (
        ("before-close", "turn-before-close.json"),
        ("while-closed", "turn-while-closed.json"),
        ("after-reopen", "turn-after-reopen.json"),
    ):
        sidecar = receipt_path.parent / filename
        try:
            turn_document = json.loads(sidecar.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as error:
            failures.append(f"{filename}: cannot read turn receipt: {error}")
            continue
        turn = turn_document.get("turn_admission_receipt") if isinstance(turn_document, dict) else None
        if not isinstance(turn, dict):
            failures.append(f"{filename}: missing turn_admission_receipt object")
            continue
        identity = {field: turn.get(field) for field in IDENTITY_FIELDS}
        for field, value in identity.items():
            if not isinstance(value, str) or not value:
                failures.append(f"{filename}: missing non-empty identity field {field}")
        identities.append((phase, identity))

    if len(identities) == 3:
        expected = identities[0][1]
        for phase, identity in identities[1:]:
            for field in IDENTITY_FIELDS:
                if identity[field] != expected[field]:
                    failures.append(
                        f"identity mismatch: {field} differs between before-close and {phase}"
                    )

    transcript_path = receipt_path.parent / "transcript-while-closed.json"
    try:
        transcript = json.loads(transcript_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        failures.append(f"transcript-while-closed.json: cannot read transcript: {error}")
    else:
        rows = transcript.get("rows") if isinstance(transcript, dict) else None
        carries_all_markers = isinstance(rows, list) and any(
            isinstance(row, dict)
            and isinstance(row.get("markers"), list)
            and all(marker in row["markers"] for marker in MARKERS)
            for row in rows
        )
        if not carries_all_markers:
            failures.append(
                "transcript-while-closed.json: no single row carries all closed-phase markers"
            )

    detach_path = receipt.get("detach_path")
    if not isinstance(detach_path, str):
        failures.append("receipt: detach_path is missing or not a string")
    else:
        missing = [symbol for symbol in DETACH_PATH_SYMBOLS if symbol not in detach_path]
        if missing:
            failures.append(f"receipt: detach_path omits production symbols: {', '.join(missing)}")

    if failures:
        for failure in failures:
            print(f"FAIL: {failure}", file=sys.stderr)
        return 1
    print(f"receipt check passed: {receipt_path}")
    return 0


def utc_now() -> str:
    return datetime.now(timezone.utc).isoformat()


def write_json(path: Path, value: Any) -> None:
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def append_event(path: Path, lock: threading.Lock, event: dict[str, Any]) -> None:
    event["timestamp_ns"] = time.time_ns()
    with lock:
        with path.open("a", encoding="utf-8") as stream:
            stream.write(json.dumps(event, sort_keys=True) + "\n")
            stream.flush()
            os.fsync(stream.fileno())


class ProviderStub:
    """A loopback OpenAI-compatible stream gated by explicit lane markers."""

    def __init__(self, run_dir: Path):
        self.run_dir = run_dir
        self.events_path = run_dir / "provider-events.jsonl"
        self.events_lock = threading.Lock()
        self.server = self._make_server()
        self.thread = threading.Thread(target=self.server.serve_forever, name="c006-provider", daemon=True)
        self.thread.start()

    def _make_server(self) -> ThreadingHTTPServer:
        owner = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.0"

            def log_message(self, _format: str, *_args: Any) -> None:
                return

            def _json(self, value: dict[str, Any]) -> None:
                body = json.dumps(value).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self) -> None:
                if self.path.rstrip("/") == "/v1/models":
                    append_event(owner.events_path, owner.events_lock, {"event": "models_discovery"})
                    self._json({
                        "object": "list",
                        "data": [{"id": "gpt-4o-mini", "object": "model", "created": 0, "owned_by": "c006"}],
                    })
                    return
                self.send_error(404)

            def _wait_for_marker(self, name: str) -> bool:
                marker = owner.run_dir / name
                deadline = time.monotonic() + 120
                while time.monotonic() < deadline:
                    if marker.exists():
                        append_event(owner.events_path, owner.events_lock, {"event": "marker_observed", "marker": name})
                        return True
                    time.sleep(0.05)
                append_event(owner.events_path, owner.events_lock, {"event": "marker_timeout", "marker": name})
                return False

            def do_POST(self) -> None:
                if self.path.rstrip("/") != "/v1/chat/completions":
                    self.send_error(404)
                    return
                try:
                    body_len = int(self.headers.get("Content-Length", "0"))
                    request = json.loads(self.rfile.read(body_len) or b"{}")
                except (ValueError, json.JSONDecodeError) as error:
                    append_event(owner.events_path, owner.events_lock, {"event": "invalid_request", "error": str(error)})
                    self.send_error(400)
                    return
                append_event(owner.events_path, owner.events_lock, {
                    "event": "completion_request",
                    "model": request.get("model"),
                    "stream": request.get("stream"),
                })
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Cache-Control", "no-cache")
                self.send_header("Connection", "close")
                self.end_headers()
                self.close_connection = True

                def emit(text: str, finish_reason: str | None = None) -> None:
                    chunk = {
                        "id": "chatcmpl-c006-proof",
                        "object": "chat.completion.chunk",
                        "created": int(time.time()),
                        "model": "gpt-4o-mini",
                        "choices": [{"index": 0, "delta": {"content": text}, "finish_reason": finish_reason}],
                    }
                    self.wfile.write(("data: " + json.dumps(chunk) + "\n\n").encode("utf-8"))
                    self.wfile.flush()
                    marker = next((item for item in MARKERS if item in text), "chunk")
                    append_event(owner.events_path, owner.events_lock, {"event": "stream_chunk", "marker": marker})

                try:
                    emit(MARKERS[0])
                    if not self._wait_for_marker("close.marker"):
                        return
                    emit(" " + MARKERS[1])
                    emit(" " + MARKERS[2], "stop")
                    self.wfile.write(b"data: [DONE]\n\n")
                    self.wfile.flush()
                    append_event(owner.events_path, owner.events_lock, {"event": "stream_done"})
                except (BrokenPipeError, ConnectionResetError, OSError) as error:
                    append_event(owner.events_path, owner.events_lock, {"event": "stream_disconnected", "error": str(error)})

        class Server(ThreadingHTTPServer):
            daemon_threads = True
            allow_reuse_address = True

        return Server(("127.0.0.1", 0), Handler)

    @property
    def base_url(self) -> str:
        host, port = self.server.server_address
        return f"http://{host}:{port}/v1"

    def close(self) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)


class Proof:
    def __init__(self) -> None:
        stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + f"-{os.getpid()}"
        self.run_dir = RECEIPTS / f"c006-{stamp}"
        self.run_dir.mkdir(parents=True, exist_ok=False)
        self.logs = self.run_dir / "commands"
        self.logs.mkdir()
        self.home = self.run_dir / "home"
        self.physical_home: Path | None = None
        self.data_home = self.run_dir / "data"
        self.daemon_home = self.run_dir / "daemon"
        self.xdg_config = self.run_dir / "xdg-config"
        self.xdg_data = self.run_dir / "xdg-data"
        self.tmp = self.run_dir / "tmp"
        self.workspace = self.run_dir / "workspace"
        for directory in (self.home, self.data_home, self.daemon_home, self.xdg_config, self.xdg_data, self.tmp, self.workspace):
            directory.mkdir(parents=True)
        self.physical_home = self.home.resolve()
        (self.physical_home / "Library" / "Caches").mkdir(parents=True)
        (self.workspace / ".codegg").mkdir()
        self.config_path = self.workspace / ".codegg" / "codegg.jsonc"
        self.db_path = self.data_home / "codegg" / "codegg.db"
        self.tui_first = f"c006-first-{os.getpid()}"
        self.tui_second = f"c006-second-{os.getpid()}"
        self.failures: list[str] = []
        self.command_index = 0
        self.tui_launches: dict[str, dict[str, Any]] = {}
        self.provider: ProviderStub | None = None
        self.session_id: str | None = None
        self.submission_id: str | None = None
        self.turn_id: str | None = None
        pid = os.getpid()
        self.short_aliases = {
            "home": Path("/tmp") / f"c006h-{pid}",
            "xdg_config": Path("/tmp") / f"c006c-{pid}",
            "xdg_data": Path("/tmp") / f"c006x-{pid}",
            "tmp": Path("/tmp") / f"c006t-{pid}",
            "daemon": Path("/tmp") / f"c006d-{pid}",
            "data": Path("/tmp") / f"c006b-{pid}",
        }
        self.short_alias_targets = (
            (self.short_aliases["home"], self.home),
            (self.short_aliases["xdg_config"], self.xdg_config),
            (self.short_aliases["xdg_data"], self.xdg_data),
            (self.short_aliases["tmp"], self.tmp),
            (self.short_aliases["daemon"], self.daemon_home),
            (self.short_aliases["data"], self.data_home),
        )
        self.created_short_aliases: list[tuple[Path, Path]] = []
        self.app_env = self._make_env()

    def _make_env(self) -> dict[str, str]:
        env = {key: os.environ[key] for key in ("PATH", "LANG", "LC_ALL", "TERM") if key in os.environ}
        env.update({
            "HOME": str(self.short_aliases["home"]),
            "XDG_CONFIG_HOME": str(self.short_aliases["xdg_config"]),
            "XDG_DATA_HOME": str(self.short_aliases["xdg_data"]),
            "TMPDIR": str(self.short_aliases["tmp"]),
            "CODEGG_DAEMON_HOME": str(self.short_aliases["daemon"]),
            "CODEGG_DATA_HOME": str(self.short_aliases["data"]),
            "CODEGG_TUI_CONFIG": str(self.config_path),
        })
        return env

    def _prepare_short_aliases(self) -> None:
        for alias, target in self.short_alias_targets:
            if alias.exists() or alias.is_symlink():
                raise RuntimeError(f"short isolated path already exists: {alias}")
            alias.symlink_to(target, target_is_directory=True)
            self.created_short_aliases.append((alias, target))

    def command(self, label: str, argv: list[str], *, timeout: int = 30, check: bool = True,
                env: dict[str, str] | None = None, cwd: Path | None = None) -> subprocess.CompletedProcess[str] | None:
        self.command_index += 1
        stem = f"{self.command_index:02d}-{label}"
        out_path = self.logs / f"{stem}.stdout.txt"
        err_path = self.logs / f"{stem}.stderr.txt"
        started = utc_now()
        try:
            result = subprocess.run(
                argv,
                cwd=str(cwd or self.run_dir),
                env=env or self.app_env,
                text=True,
                capture_output=True,
                timeout=timeout,
                check=False,
            )
        except subprocess.TimeoutExpired as error:
            out_path.write_text(error.stdout or "", encoding="utf-8")
            err_path.write_text(error.stderr or "", encoding="utf-8")
            self._log_command(label, argv, started, None, out_path, err_path, f"timeout after {timeout}s")
            self.failures.append(f"{label} timed out after {timeout}s")
            return None
        out_path.write_text(result.stdout, encoding="utf-8")
        err_path.write_text(result.stderr, encoding="utf-8")
        self._log_command(label, argv, started, result.returncode, out_path, err_path, None)
        if check and result.returncode != 0:
            self.failures.append(f"{label} exited {result.returncode}")
        return result

    def _log_command(self, label: str, argv: list[str], started: str, code: int | None,
                     stdout: Path, stderr: Path, error: str | None) -> None:
        row = {
            "label": label,
            "argv": argv,
            "started_at": started,
            "finished_at": utc_now(),
            "exit_code": code,
            "stdout": str(stdout.relative_to(self.run_dir)),
            "stderr": str(stderr.relative_to(self.run_dir)),
            "error": error,
        }
        with (self.run_dir / "commands.jsonl").open("a", encoding="utf-8") as stream:
            stream.write(json.dumps(row, sort_keys=True) + "\n")

    def tui(self, session: str, label: str, *args: str, timeout: int = 30, check: bool = True) -> subprocess.CompletedProcess[str] | None:
        return self.command(label, ["tui-test", "-v", "--session", session, *args], timeout=timeout, check=check)

    def _write_config(self) -> None:
        assert self.provider is not None
        config = {
            "model": "openai/gpt-4o-mini",
            "provider_connections": {},
            "provider": {
                "openai": {
                    "base_url": self.provider.base_url,
                    "auth": {"type": "api_key", "value": "c006-loopback-only"},
                }
            },
            "mcp": {},
            "plugin": [],
        }
        write_json(self.config_path, config)
        config_env = dict(self.app_env)
        config_env["HOME"] = str(self.physical_home)
        validated = self.command("validate-isolated-config", [str(ROOT / "target/debug/codegg"), "validate", "--config", str(self.config_path)], env=config_env, cwd=self.workspace)
        if validated is None or validated.returncode != 0:
            raise RuntimeError("isolated project config did not validate")

    def _run_tui(self, session: str, label: str, *app_args: str) -> None:
        argv = [
            "tui-test", "-v", "--session", session, "run", "--backend", "xtermjs",
            "--cols", "120", "--rows", "40", "--cwd", str(self.workspace),
        ]
        for key in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "TMPDIR", "CODEGG_DAEMON_HOME", "CODEGG_DATA_HOME", "CODEGG_TUI_CONFIG"):
            value = str(self.physical_home) if key == "HOME" else self.app_env[key]
            argv.extend(["--env", f"{key}={value}"])
        argv.extend([str(ROOT / "target/debug/codegg"), "--", *app_args])
        launched = self.command(label, argv, timeout=30)
        if launched is None or launched.returncode != 0:
            return
        try:
            launch_info = json.loads(launched.stdout)
        except json.JSONDecodeError:
            self.failures.append(f"{label}: tui-test run returned invalid launch JSON")
            return
        self.tui_launches[label] = launch_info
        if launch_info.get("session") != session:
            self.failures.append(
                f"{label}: tui-test launched terminal session {launch_info.get('session')!r}, "
                f"expected {session!r}; app arguments may have been parsed as tui-test globals"
            )

    def _read_receipt(self, *, submission_id: str | None = None) -> dict[str, Any] | None:
        if not self.db_path.exists():
            return None
        try:
            connection = sqlite3.connect(f"file:{self.db_path}?mode=ro", uri=True, timeout=2)
            connection.row_factory = sqlite3.Row
            columns = "submission_id, session_id, principal_id, turn_id, request_sha256, status, accepted_at_ms, updated_at_ms"
            if submission_id is None:
                row = connection.execute(
                    f"SELECT {columns} FROM turn_admission_receipt ORDER BY accepted_at_ms DESC LIMIT 1"
                ).fetchone()
            else:
                row = connection.execute(
                    f"SELECT {columns} FROM turn_admission_receipt WHERE submission_id = ?",
                    (submission_id,),
                ).fetchone()
            connection.close()
            return dict(row) if row is not None else None
        except sqlite3.Error:
            return None

    def _capture_receipt(self, name: str, *, submission_id: str | None = None) -> dict[str, Any] | None:
        row = self._read_receipt(submission_id=submission_id)
        write_json(self.run_dir / f"turn-{name}.json", {
            "captured_at": utc_now(),
            "database": str(self.db_path.relative_to(self.run_dir)),
            "turn_admission_receipt": row,
        })
        return row

    def _capture_transcript_markers(self, name: str) -> list[dict[str, Any]]:
        matched: list[dict[str, Any]] = []
        if not self.db_path.exists() or not self.session_id:
            write_json(self.run_dir / f"transcript-{name}.json", {"captured_at": utc_now(), "rows": matched})
            return matched
        try:
            connection = sqlite3.connect(f"file:{self.db_path}?mode=ro", uri=True, timeout=2)
            connection.row_factory = sqlite3.Row
            for table, query in (
                ("message", "SELECT id, session_id, time_created, time_updated, data FROM message WHERE session_id = ? ORDER BY time_created, id"),
                ("part", "SELECT id, message_id, session_id, time_created, time_updated, data FROM part WHERE session_id = ? ORDER BY time_created, id"),
            ):
                for row in connection.execute(query, (self.session_id,)):
                    raw = dict(row)
                    try:
                        content = json.loads(raw["data"])
                        text = json.dumps(content, ensure_ascii=False, sort_keys=True)
                    except (TypeError, json.JSONDecodeError):
                        content = raw["data"]
                        text = str(content)
                    present = [marker for marker in MARKERS if marker in text]
                    if present:
                        matched.append({"table": table, "row": raw, "markers": present})
            connection.close()
        except sqlite3.Error as error:
            self.failures.append(f"could not read durable transcript rows: {error}")
        write_json(self.run_dir / f"transcript-{name}.json", {"captured_at": utc_now(), "rows": matched})
        return matched

    def _wait_for_transcript_marker(self, name: str, marker: str, *, timeout: int = 20) -> list[dict[str, Any]]:
        deadline = time.monotonic() + timeout
        rows: list[dict[str, Any]] = []
        while True:
            rows = self._capture_transcript_markers(name)
            if any(marker in row.get("markers", []) for row in rows) or time.monotonic() >= deadline:
                return rows
            time.sleep(0.1)

    def _expect(self, session: str, label: str, marker: str, *, timeout: int = 20) -> bool:
        result = self.tui(session, label, "expect", "text", marker, "--timeout", str(timeout * 1000), timeout=timeout + 5, check=False)
        ok = result is not None and result.returncode == 0
        if not ok:
            self.failures.append(f"{label}: expected visible text {marker!r}")
        return ok

    def _wait_for_text(self, session: str, label: str, text: str, *, timeout: int = 5) -> bool:
        result = self.tui(session, label, "expect", "text", text, "--timeout", str(timeout * 1000), timeout=timeout + 5, check=False)
        return result is not None and result.returncode == 0

    def _event_seen(self, event: str, marker: str | None = None, timeout: int = 20) -> bool:
        path = self.run_dir / "provider-events.jsonl"
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line]
            except (OSError, json.JSONDecodeError):
                rows = []
            if any(row.get("event") == event and (marker is None or row.get("marker") == marker) for row in rows):
                return True
            time.sleep(0.05)
        self.failures.append(f"provider event not observed: {event}/{marker or ''}")
        return False

    def _marker(self, name: str) -> None:
        path = self.run_dir / name
        write_json(path, {"created_at": utc_now(), "timestamp_ns": time.time_ns()})

    def _capture_frame(self, session: str, name: str) -> str | None:
        image = self.run_dir / f"frame-{name}.svg"
        screenshot = self.tui(session, f"screenshot-{name}", "screenshot", str(image), check=False)
        if screenshot is None or screenshot.returncode != 0 or not image.is_file():
            self.failures.append(f"{name}: screenshot capture failed")
        result = self.tui(session, f"text-{name}", "text", "--full", check=False)
        if result is None or result.returncode != 0:
            self.failures.append(f"{name}: text frame capture failed")
            return None
        (self.run_dir / f"frame-{name}.txt").write_text(result.stdout, encoding="utf-8")
        return result.stdout

    def _receipt_identity(self, row: dict[str, Any] | None, phase: str) -> bool:
        if not row:
            self.failures.append(f"no durable turn admission receipt at {phase}")
            return False
        if self.session_id is None:
            self.session_id = row["session_id"]
            self.submission_id = row["submission_id"]
            self.turn_id = row["turn_id"]
            write_json(self.run_dir / "identity.json", {
                "session_id": self.session_id,
                "submission_id": self.submission_id,
                "turn_id": self.turn_id,
            })
            return True
        same = row["session_id"] == self.session_id and row["submission_id"] == self.submission_id and row["turn_id"] == self.turn_id
        if not same:
            self.failures.append(f"turn identity changed at {phase}: {row}")
        return same

    def _run_cycle(self) -> dict[str, Any]:
        if shutil.which("tui-test") is None:
            raise RuntimeError("tui-test is not on PATH")
        self._prepare_short_aliases()
        self.provider = ProviderStub(self.run_dir)
        self._write_config()
        self._run_tui(self.tui_first, "launch-first", "--model", "openai/gpt-4o-mini")
        self._expect(self.tui_first, "expect-initial-prompt", "Type a prompt to begin", timeout=30)

        # The prompt is deterministic; the mock provider, not a real model, controls the stream.
        self.tui(self.tui_first, "submit-prompt", "submit", "Reply only with the stream I send you.", check=False)
        before_visible = self._expect(self.tui_first, "expect-before-close", MARKERS[0], timeout=45)
        self._capture_frame(self.tui_first, "before-close")
        before = self._capture_receipt("before-close")
        self._receipt_identity(before, "before close")
        if before and before["status"] != "accepted":
            self.failures.append(f"turn status before close was {before['status']!r}, expected 'accepted'")
        if not before_visible or not before or before["status"] != "accepted":
            return {
                "before_visible": before_visible,
                "accepted_before_close": bool(before and before["status"] == "accepted"),
                "turn_status": before.get("status") if before else None,
                "reattached": False,
            }

        # Clear any startup dialog, arm the documented Ctrl+C exit, and only
        # confirm after the TUI visibly asks for the second press.
        escape = self.tui(self.tui_first, "dismiss-before-close", "key", "press", "Escape", check=False)
        escape_frame = self._capture_frame(self.tui_first, "after-close-escape")
        arm_attempts = 0
        arm_hint_visible = self._wait_for_text(
            self.tui_first, "observe-close-arm-before-key", "press ctrl+c again to exit", timeout=1
        )
        while escape_frame is not None and not arm_hint_visible and arm_attempts < 2:
            self.tui(self.tui_first, f"graceful-close-arm-{arm_attempts + 1}", "key", "press", "Ctrl+C", check=False)
            arm_attempts += 1
            arm_hint_visible = self._wait_for_text(
                self.tui_first, f"observe-close-arm-{arm_attempts}", "press ctrl+c again to exit", timeout=2
            )
            if not arm_hint_visible:
                arm_frame = self._capture_frame(self.tui_first, f"after-close-ctrl-c-{arm_attempts}")
                if arm_frame is None or "INFO" in arm_frame.upper():
                    break
        confirm = None
        waited = None
        if arm_hint_visible:
            confirm = self.tui(self.tui_first, "graceful-close-confirm", "key", "press", "Ctrl+C", check=False)
            waited = self.tui(self.tui_first, "wait-first-exit", "wait", "exit", "--timeout", "15000", timeout=20, check=False)
        graceful_close = arm_hint_visible and confirm is not None and confirm.returncode == 0 and waited is not None and waited.returncode == 0
        if not graceful_close:
            self.failures.append("first TUI did not exit after a verified two-press Ctrl+C sequence")
            self.tui(self.tui_first, "force-close-first-harness-session", "close", check=False)
        self._marker("close.marker")
        close_event = {
            "closed_at": utc_now(),
            "escape_command_exit_code": escape.returncode if escape else None,
            "arm_attempt_count": arm_attempts,
            "arm_hint_visible": arm_hint_visible,
            "confirm_command_exit_code": confirm.returncode if confirm else None,
            "process_exit_observed": graceful_close,
            "process_exit_wait_code": waited.returncode if waited else None,
        }
        write_json(self.run_dir / "close-observation.json", close_event)
        during = self._event_seen("stream_chunk", MARKERS[1], timeout=25)
        closed_stream_done = self._event_seen("stream_done", timeout=20)
        closed_transcript = self._wait_for_transcript_marker("while-closed", MARKERS[1], timeout=20)
        closed_transcript_progress = any(MARKERS[1] in row.get("markers", []) for row in closed_transcript)
        if not closed_transcript_progress:
            self.failures.append("no durable transcript progress captured while the TUI was closed")
        closed_receipt = self._capture_receipt("while-closed", submission_id=self.submission_id)
        self._receipt_identity(closed_receipt, "while TUI closed")
        if closed_receipt and closed_receipt["status"] not in ("accepted", "completed"):
            self.failures.append(f"turn status while TUI closed was {closed_receipt['status']!r}, expected accepted or completed")

        if self.session_id is None:
            self.failures.append("cannot reattach because no session ID was recorded")
            return {"before_visible": before_visible, "during_chunk": during, "reattached": False}

        self._run_tui(self.tui_second, "launch-second", "--session", self.session_id, "--model", "openai/gpt-4o-mini")
        self.tui(self.tui_second, "inspect-second-test-sessions", "sessions", "--json", check=False)
        reattach_ready = self._wait_for_text(self.tui_second, "wait-second-ui-ready", "Ask anything", timeout=30)
        if not reattach_ready:
            self.failures.append("second TUI did not reach its composer after reopen")
        after_visible = self._expect(self.tui_second, "expect-closed-phase-progress", MARKERS[1], timeout=25) if reattach_ready else False
        complete_visible = self._expect(self.tui_second, "expect-complete", MARKERS[2], timeout=30) if reattach_ready else False
        attach_text = self._capture_frame(self.tui_second, "after-reopen")
        had_closed_progress = attach_text is not None and MARKERS[1] in attach_text
        write_json(self.run_dir / "reattach-observation.json", {
            "captured_at": utc_now(),
            "session_id": self.session_id,
            "submission_id": self.submission_id,
            "turn_id": self.turn_id,
            "ui_ready": reattach_ready,
            "frame_captured": attach_text is not None,
            "closed_phase_visible_on_reattach": had_closed_progress,
        })
        self._capture_transcript_markers("after-reopen")
        reopened = self._capture_receipt("after-reopen", submission_id=self.submission_id)
        self._receipt_identity(reopened, "after reopen")
        if reopened and reopened["status"] not in ("accepted", "completed"):
            self.failures.append(f"turn status after reopen was {reopened['status']!r}, expected accepted or completed")

        if reattach_ready:
            self._capture_frame(self.tui_second, "after-reopen-progress")
        after = self._capture_receipt("after-reopen-progress", submission_id=self.submission_id)
        self._receipt_identity(after, "after reopen progress")
        self._capture_transcript_markers("after-reopen-progress")
        if after and after["status"] not in ("accepted", "completed"):
            self.failures.append(f"turn status after reopen progress was {after['status']!r}, expected accepted or completed")
        final = None
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            final = self._capture_receipt("final", submission_id=self.submission_id)
            if final and final["status"] != "accepted":
                break
            time.sleep(0.1)
        if final and final["status"] != "completed":
            self.failures.append(f"terminal turn status was {final['status']!r}, expected 'completed'")
        if not final:
            self.failures.append("no final durable turn receipt was found")
        if reattach_ready:
            self._capture_frame(self.tui_second, "after-reopen-complete")
        self._capture_transcript_markers("final")
        return {
            "before_visible": before_visible,
            "during_chunk": during,
            "closed_progress_visible_on_reattach": had_closed_progress,
            "after_reopen_visible": after_visible,
            "complete_visible": complete_visible,
            "reattached": reattach_ready,
            "reattach_frame_captured": attach_text is not None,
            "same_turn_id": bool(before and closed_receipt and reopened and before["turn_id"] == closed_receipt["turn_id"] == reopened["turn_id"]),
            "same_submission_id": bool(before and closed_receipt and reopened and before["submission_id"] == closed_receipt["submission_id"] == reopened["submission_id"]),
            "turn_status_while_closed": closed_receipt.get("status") if closed_receipt else None,
            "provider_stream_done_while_closed": closed_stream_done,
            "closed_progress_durable_while_closed": closed_transcript_progress,
            "final_status": final.get("status") if final else None,
            "graceful_close": graceful_close,
        }

    def run(self) -> int:
        build = self.command(
            "build-codegg-cli",
            ["cargo", "build", "--locked", "-p", "codegg-cli"],
            timeout=1800,
            env=os.environ.copy(),
            cwd=ROOT,
        )
        if build is None or build.returncode != 0:
            self.failures.append("workspace codegg-cli build failed")
            return self._finish({"build_ok": False})
        try:
            result = self._run_cycle()
        except Exception as error:
            self.failures.append(f"driver exception: {type(error).__name__}: {error}")
            result = {"driver_error": f"{type(error).__name__}: {error}"}
        finally:
            # Release any marker waiters before stopping the local provider.
            for marker in ("close.marker",):
                if not (self.run_dir / marker).exists():
                    self._marker(marker)
            if self.provider is not None:
                self.provider.close()
            self._cleanup()
        return self._finish(result)

    def _cleanup(self) -> None:
        binary = ROOT / "target/debug/codegg"
        self.tui(self.tui_first, "close-first-harness-session", "close", check=False)
        self.tui(self.tui_second, "close-second-harness-session", "close", check=False)
        if binary.exists():
            self.command("stop-isolated-codegg-daemon", [str(binary), "daemon", "stop"], timeout=20, check=False)
        for session, label in ((self.tui_first, "stop-first-tui-test-daemon"), (self.tui_second, "stop-second-tui-test-daemon")):
            self.tui(session, label, "daemon", "stop", timeout=20, check=False)
        for alias, target in reversed(self.created_short_aliases):
            try:
                if alias.is_symlink():
                    if alias.resolve(strict=True) == target.resolve(strict=True):
                        alias.unlink()
                    else:
                        self.failures.append(f"left replaced isolated alias untouched: {alias}")
                elif alias.exists():
                    self.failures.append(f"left non-symlink isolated alias untouched: {alias}")
            except OSError as error:
                self.failures.append(f"could not safely clean isolated alias {alias}: {error}")
        self.created_short_aliases.clear()

    def _finish(self, result: dict[str, Any]) -> int:
        verdict = "the run survived" if (
            result.get("graceful_close")
            and result.get("before_visible")
            and result.get("during_chunk")
            and result.get("closed_progress_durable_while_closed")
            and result.get("provider_stream_done_while_closed")
            and result.get("reattached")
            and result.get("closed_progress_visible_on_reattach")
            and result.get("same_submission_id")
            and result.get("after_reopen_visible")
            and result.get("complete_visible")
            and result.get("same_turn_id")
            and result.get("final_status") == "completed"
        ) else "proof inconclusive"
        if verdict == "the run survived" and not result.get("closed_progress_visible_on_reattach"):
            follow_up = "closed-phase progress was not visible immediately on reattach; assess transcript replay separately"
        else:
            follow_up = None
        receipt = {
            "milestone": "C006",
            "captured_at": utc_now(),
            "verdict": verdict,
            "result": result,
            "failures": self.failures,
            "follow_up": follow_up,
            "isolation": {
                "daemon_home": str(self.daemon_home),
                "data_home": str(self.data_home),
                "workspace": str(self.workspace),
                "provider": "loopback-only OpenAI-compatible deterministic stream",
            },
            "detach_path": "crates/codegg-tui/src/runtime/event_loop.rs::run_event_loop -> crates/codegg-tui/src/app/mod.rs::App::prepare_shutdown -> src/core/transport/daemon_socket.rs::handle_client -> src/core/daemon.rs::CoreDaemon::note_client_disconnected",
            "harness_change": {
                "cause": "A codegg app argument --session <turn UUID> collided with tui-test's global --session option; the previous launch used the UUID as the tui-test terminal name, leaving the requested second terminal inactive.",
                "fix": "_run_tui now inserts an explicit -- argument boundary before codegg app arguments and checks the launched tui-test terminal name.",
                "closed_phase_capture": "The deterministic response now completes after the verified close and before the second TUI launch, allowing its durable message row to be captured while closed; completion during close is an allowed proof outcome when the same turn identity is retained.",
                "change_type": "test harness only; no production behavior or keep-alive changed",
            },
            "tui_test_launches": self.tui_launches,
            "tui_test_ready_semantics": "run returns as soon as the program is spawned by default; ready:false is not a readiness timeout or process-exit signal. The driver separately probes the app composer with expect text Ask anything; exit code 3 means no active terminal session.",
        }
        write_json(self.run_dir / "receipt.json", receipt)
        print(json.dumps({"receipt_dir": str(self.run_dir), "verdict": verdict, "result": result, "failures": self.failures}, indent=2))
        return 0 if verdict == "the run survived" and not self.failures else 1


def main() -> int:
    parser = argparse.ArgumentParser(description="Run or check the isolated C006 run-survival proof.")
    parser.add_argument(
        "--check",
        metavar="RECEIPT",
        type=Path,
        help="validate an existing proof receipt without launching a TUI",
    )
    args = parser.parse_args()
    if args.check is not None:
        return check_receipt(args.check)

    RECEIPTS.mkdir(parents=True, exist_ok=True)
    proof = Proof()
    return proof.run()


if __name__ == "__main__":
    sys.exit(main())
