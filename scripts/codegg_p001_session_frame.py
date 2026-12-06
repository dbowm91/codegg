#!/usr/bin/env python3
"""Capture the P001 Session panel after a completed local-provider turn."""

from __future__ import annotations

import hashlib
import json
import os
import re
import shlex
import shutil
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
RECEIPTS = ROOT / "plans/closure/session-panel-information-and-snippet/receipts"
BINARY = ROOT / "target/debug/codegg"
PROMPT = "Please return a short greeting."
MODEL_ID = "gpt-4o-mini"
PROVIDER_ID = "openai"
STREAM_MARKER = "P001_STREAMING"
DONE_MARKER = "P001_DONE"
USAGE = {"prompt_tokens": 64, "completion_tokens": 18, "total_tokens": 82,
         "prompt_tokens_details": {"cached_tokens": 16}}


def utc_now() -> str:
    return datetime.now(timezone.utc).isoformat()


def write_json(path: Path, value: Any) -> None:
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def append_event(path: Path, lock: threading.Lock, value: dict[str, Any]) -> None:
    row = dict(value)
    row["timestamp_ns"] = time.time_ns()
    with lock:
        with path.open("a", encoding="utf-8") as stream:
            stream.write(json.dumps(row, sort_keys=True) + "\n")
            stream.flush()
            os.fsync(stream.fileno())


class ProviderStub:
    def __init__(self, run_dir: Path):
        self.run_dir = run_dir
        self.events_path = run_dir / "provider-events.jsonl"
        self.lock = threading.Lock()
        self.server = self._make_server()
        self.thread = threading.Thread(target=self.server.serve_forever, name="p001-provider", daemon=True)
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
                if self.path.rstrip("/") != "/v1/models":
                    self.send_error(404)
                    return
                append_event(owner.events_path, owner.lock, {"event": "models_discovery"})
                self._json({"object": "list", "data": [{
                    "id": "gpt-4o-mini", "object": "model", "created": 0, "owned_by": "p001"
                }]})

            def _wait_release(self) -> bool:
                deadline = time.monotonic() + 120
                marker = owner.run_dir / "release.marker"
                while time.monotonic() < deadline:
                    if marker.exists():
                        append_event(owner.events_path, owner.lock, {"event": "release_observed"})
                        return True
                    time.sleep(0.05)
                append_event(owner.events_path, owner.lock, {"event": "release_timeout"})
                return False

            def _emit(self, chunk: dict[str, Any]) -> None:
                self.wfile.write(("data: " + json.dumps(chunk) + "\n\n").encode("utf-8"))
                self.wfile.flush()

            def do_POST(self) -> None:
                if self.path.rstrip("/") != "/v1/chat/completions":
                    self.send_error(404)
                    return
                try:
                    body_len = int(self.headers.get("Content-Length", "0"))
                    request = json.loads(self.rfile.read(body_len) or b"{}")
                except (ValueError, json.JSONDecodeError) as error:
                    append_event(owner.events_path, owner.lock,
                                 {"event": "invalid_request", "error": str(error)})
                    self.send_error(400)
                    return
                append_event(owner.events_path, owner.lock, {
                    "event": "completion_request", "model": request.get("model"),
                    "stream": request.get("stream"),
                    "stream_options": request.get("stream_options"),
                })
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Cache-Control", "no-cache")
                self.send_header("Connection", "close")
                self.end_headers()
                self.close_connection = True
                base = {"id": "chatcmpl-p001", "object": "chat.completion.chunk",
                        "created": int(time.time()), "model": "gpt-4o-mini"}
                try:
                    self._emit({**base, "choices": [{"index": 0,
                        "delta": {"role": "assistant", "content": STREAM_MARKER + " "},
                        "finish_reason": None}]})
                    append_event(owner.events_path, owner.lock, {"event": "stream_started"})
                    if not self._wait_release():
                        return
                    self._emit({**base, "choices": [{"index": 0,
                        "delta": {"content": DONE_MARKER}, "finish_reason": None}]})
                    self._emit({**base, "choices": [{"index": 0,
                        "delta": {}, "finish_reason": "stop"}]})
                    self._emit({**base, "choices": [], "usage": USAGE})
                    append_event(owner.events_path, owner.lock,
                                 {"event": "usage_sent", "usage": USAGE})
                    self.wfile.write(b"data: [DONE]\n\n")
                    self.wfile.flush()
                    append_event(owner.events_path, owner.lock, {"event": "stream_done"})
                except (BrokenPipeError, ConnectionResetError, OSError) as error:
                    append_event(owner.events_path, owner.lock,
                                 {"event": "stream_disconnected", "error": str(error)})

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
        self.stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + f"-{os.getpid()}"
        self.run_dir = RECEIPTS / f"p001-session-run-{self.stamp}"
        self.receipt_path = RECEIPTS / f"p001-session-frame-{self.stamp}.json"
        self.run_dir.mkdir(parents=True, exist_ok=False)
        self.logs = self.run_dir / "commands"
        self.logs.mkdir()
        self.home = self.run_dir / "home"
        self.data_home = self.run_dir / "data"
        self.daemon_home = self.run_dir / "daemon"
        self.xdg_config = self.run_dir / "xdg-config"
        self.xdg_data = self.run_dir / "xdg-data"
        self.tmp = self.run_dir / "tmp"
        self.workspace = self.run_dir / "workspace"
        for directory in (self.home, self.data_home, self.daemon_home, self.xdg_config,
                          self.xdg_data, self.tmp, self.workspace):
            directory.mkdir(parents=True)
        (self.home / "Library" / "Caches").mkdir(parents=True)
        (self.workspace / ".codegg").mkdir()
        self.config_path = self.workspace / ".codegg" / "codegg.jsonc"
        self.db_path = self.data_home / "codegg" / "codegg.db"
        self.physical_home = self.home.resolve()
        self.session = f"p001-session-{self.stamp}"
        self.aliases = {
            "HOME": Path("/tmp") / f"p001h-{os.getpid()}",
            "XDG_CONFIG_HOME": Path("/tmp") / f"p001c-{os.getpid()}",
            "XDG_DATA_HOME": Path("/tmp") / f"p001x-{os.getpid()}",
            "TMPDIR": Path("/tmp") / f"p001t-{os.getpid()}",
            "CODEGG_DAEMON_HOME": Path("/tmp") / f"p001d-{os.getpid()}",
            "CODEGG_DATA_HOME": Path("/tmp") / f"p001b-{os.getpid()}",
        }
        self.alias_targets = {
            "HOME": self.home, "XDG_CONFIG_HOME": self.xdg_config,
            "XDG_DATA_HOME": self.xdg_data, "TMPDIR": self.tmp,
            "CODEGG_DAEMON_HOME": self.daemon_home, "CODEGG_DATA_HOME": self.data_home,
        }
        self.created_aliases: list[str] = []
        self.env = {key: os.environ[key] for key in ("PATH", "LANG", "LC_ALL", "TERM")
                    if key in os.environ}
        self.env.update({key: str(value) for key, value in self.aliases.items()})
        self.env["CODEGG_TUI_CONFIG"] = str(self.config_path)
        self.provider: ProviderStub | None = None
        self.commands: list[dict[str, Any]] = []
        self.failures: list[str] = []
        self.turn: dict[str, Any] | None = None
        self.frames: dict[str, dict[str, Any]] = {}
        self.streaming_visible = False
        self.working_visible = False
        self.provider_done = False
        self.completed = False

    def command(self, label: str, argv: list[str], *, timeout: int = 30,
                env: dict[str, str] | None = None, cwd: Path | None = None,
                required: bool = True) -> subprocess.CompletedProcess[str] | None:
        index = len(self.commands) + 1
        stem = f"{index:02d}-{label}"
        out_path = self.logs / f"{stem}.stdout.txt"
        err_path = self.logs / f"{stem}.stderr.txt"
        actual_env = env or self.env
        actual_cwd = cwd or self.run_dir
        started = utc_now()
        try:
            result = subprocess.run(argv, cwd=str(actual_cwd), env=actual_env,
                                    text=True, capture_output=True, timeout=timeout, check=False)
            stdout, stderr, exit_code = result.stdout, result.stderr, result.returncode
        except subprocess.TimeoutExpired as error:
            stdout = error.stdout or ""
            stderr = error.stderr or ""
            exit_code = None
            result = None
        out_path.write_text(stdout, encoding="utf-8")
        err_path.write_text(stderr, encoding="utf-8")
        row = {
            "label": label, "command": shlex.join(argv), "argv": argv,
            "cwd": str(actual_cwd), "started_at": started, "finished_at": utc_now(),
            "exit_code": exit_code, "stdout": str(out_path.relative_to(self.run_dir)),
            "stderr": str(err_path.relative_to(self.run_dir)),
        }
        self.commands.append(row)
        with (self.run_dir / "commands.jsonl").open("a", encoding="utf-8") as stream:
            stream.write(json.dumps(row, sort_keys=True) + "\n")
        if required and exit_code != 0:
            self.failures.append(f"{label} exited {exit_code}")
        return result

    def tui(self, label: str, *args: str, timeout: int = 30,
            required: bool = True) -> subprocess.CompletedProcess[str] | None:
        return self.command(label, ["tui-test", "--session", self.session, *args],
                            timeout=timeout, required=required)

    def expect(self, label: str, text: str, timeout: int = 20) -> bool:
        result = self.tui(label, "expect", "text", text, "--timeout", str(timeout * 1000),
                          timeout=timeout + 5, required=False)
        ok = result is not None and result.returncode == 0
        if not ok:
            self.failures.append(f"{label}: text not observed: {text!r}")
        return ok

    def _prepare_aliases(self) -> None:
        for key, alias in self.aliases.items():
            if alias.exists() or alias.is_symlink():
                raise RuntimeError(f"isolated short path already exists: {alias}")
            alias.symlink_to(self.alias_targets[key], target_is_directory=True)
            self.created_aliases.append(key)

    def _write_config(self) -> None:
        assert self.provider is not None
        config = {
            "model": f"{PROVIDER_ID}/{MODEL_ID}",
            "provider_connections": {},
            "provider": {"openai": {
                "base_url": self.provider.base_url,
                "auth": {"type": "api_key", "value": "p001-loopback-only"},
            }},
            "mcp": {}, "plugin": [],
        }
        write_json(self.config_path, config)
        config_env = dict(self.env)
        config_env["HOME"] = str(self.physical_home)
        result = self.command("validate-isolated-config",
                              [str(BINARY), "validate", "--config", str(self.config_path)],
                              env=config_env, cwd=self.workspace)
        if result is None or result.returncode != 0:
            raise RuntimeError("isolated loopback-provider config did not validate")

    def _launch(self) -> None:
        argv = ["tui-test", "--session", self.session, "run", "--backend", "xtermjs",
                "--cols", "150", "--rows", "45", "--cwd", str(self.workspace)]
        for key in self.aliases:
            value = self.physical_home if key == "HOME" else self.aliases[key]
            argv.extend(["--env", f"{key}={value}"])
        argv.extend(["--env", f"CODEGG_TUI_CONFIG={self.config_path}", str(BINARY)])
        result = self.command("launch-tui-150x45", argv, timeout=40, cwd=self.workspace)
        if result is None or result.returncode != 0:
            return
        try:
            launch_info = json.loads(result.stdout)
        except json.JSONDecodeError as error:
            self.failures.append(f"tui-test launch returned invalid JSON: {error}")
            return
        if launch_info.get("session") != self.session:
            self.failures.append(f"tui-test launched unexpected session: {launch_info.get('session')!r}")
        self.launch_info = launch_info

    def _read_turn_receipt(self) -> dict[str, Any] | None:
        if not self.db_path.exists():
            return None
        try:
            connection = sqlite3.connect(f"file:{self.db_path}?mode=ro", uri=True, timeout=2)
            connection.row_factory = sqlite3.Row
            columns = ("submission_id, session_id, principal_id, turn_id, request_sha256, status, "
                       "accepted_at_ms, updated_at_ms")
            row = connection.execute(
                f"SELECT {columns} FROM turn_admission_receipt ORDER BY accepted_at_ms DESC LIMIT 1"
            ).fetchone()
            connection.close()
            return dict(row) if row is not None else None
        except sqlite3.Error:
            return None

    def _read_projection_snapshot(self) -> dict[str, Any]:
        if not self.db_path.is_file():
            raise RuntimeError(f"projection database is missing: {self.db_path}")
        if not self.turn or not self.turn.get("session_id"):
            raise RuntimeError("completed durable turn receipt has no session_id")

        session_id = str(self.turn["session_id"])
        turn_id = str(self.turn.get("turn_id") or "")
        if not turn_id:
            raise RuntimeError("completed durable turn receipt has no turn_id")
        connection = sqlite3.connect(self.db_path.as_uri() + "?mode=ro", uri=True, timeout=2)
        connection.row_factory = sqlite3.Row
        try:
            connection.execute("PRAGMA query_only = ON")
            connection.execute("BEGIN")
            streams = connection.execute(
                "SELECT id, projection_version, high_water_seq, latest_checkpoint_seq "
                "FROM projection_stream WHERE kind = 'session' AND session_id = ? "
                "AND lifecycle = 'active'",
                (session_id,),
            ).fetchall()
            if len(streams) != 1:
                raise RuntimeError(
                    f"expected one active session projection stream for {session_id}, found {len(streams)}"
                )
            stream = dict(streams[0])
            stream_id = str(stream["id"])
            max_event_seq = connection.execute(
                "SELECT MAX(event_seq) FROM projection_event WHERE stream_id = ?",
                (stream_id,),
            ).fetchone()[0]
            if max_event_seq is None:
                raise RuntimeError(f"active projection stream {stream_id} has no events")
            max_event_seq = int(max_event_seq)
            high_water_seq = int(stream["high_water_seq"])
            if high_water_seq != max_event_seq:
                raise RuntimeError(
                    f"projection high_water_seq {high_water_seq} does not match maximum event_seq {max_event_seq}"
                )
            max_event_row = connection.execute(
                "SELECT event_seq, timestamp_ms, projection_version, event_kind, session_id, turn_id, payload_json "
                "FROM projection_event WHERE stream_id = ? AND event_seq = ?",
                (stream_id, max_event_seq),
            ).fetchone()
            if max_event_row is None:
                raise RuntimeError(f"maximum projection event {max_event_seq} disappeared")
            max_event = dict(max_event_row)
            if max_event.get("session_id") not in (None, session_id):
                raise RuntimeError("maximum projection event belongs to a different session")

            checkpoint_row = connection.execute(
                "SELECT checkpoint_seq, projection_version, snapshot_json, snapshot_bytes, created_at "
                "FROM projection_checkpoint WHERE stream_id = ? "
                "ORDER BY checkpoint_seq DESC LIMIT 1",
                (stream_id,),
            ).fetchone()
            if checkpoint_row is None:
                try:
                    envelope = json.loads(max_event["payload_json"])
                except (TypeError, json.JSONDecodeError) as error:
                    raise RuntimeError(f"maximum projection event has invalid JSON: {error}") from error
                if not isinstance(envelope, dict):
                    raise RuntimeError("maximum projection event envelope is not a JSON object")
                if envelope.get("session_id") != session_id:
                    raise RuntimeError("maximum projection event envelope belongs to a different session")
                if envelope.get("event_seq") != max_event_seq:
                    raise RuntimeError("maximum projection event envelope has a different event_seq")
                if envelope.get("protocol_version") != int(max_event["projection_version"]):
                    raise RuntimeError("maximum projection event protocol version differs from its row")
                if envelope.get("timestamp_ms") != int(max_event["timestamp_ms"]):
                    raise RuntimeError("maximum projection event timestamp differs from its row")
                payload = envelope.get("payload")
                payload = payload if isinstance(payload, dict) else {}
                completed_turn = None
                if payload.get("kind") == "turn_completed" and payload.get("turn_id") == turn_id:
                    completed_turn = {
                        key: payload.get(key) for key in (
                            "turn_id", "completed_at", "input_tokens", "output_tokens",
                            "cached_tokens", "reasoning_tokens", "context_limit", "stop_reason",
                        )
                    }
                return {
                    "valid": False,
                    "evidence_kind": "read_only_durable_session_projection_event_without_checkpoint",
                    "error": f"active projection stream {stream_id} has no checkpoint",
                    "session_id": session_id,
                    "turn_id": turn_id,
                    "stream": {
                        "stream_id": stream_id,
                        "lifecycle": "active",
                        "projection_version": int(stream["projection_version"]),
                        "high_water_seq": high_water_seq,
                        "maximum_event_seq": max_event_seq,
                        "high_water_matches_maximum_event_seq": True,
                        "latest_checkpoint_seq": stream["latest_checkpoint_seq"],
                    },
                    "maximum_event": {
                        "event_seq": int(max_event["event_seq"]),
                        "timestamp_ms": int(max_event["timestamp_ms"]),
                        "projection_version": int(max_event["projection_version"]),
                        "event_kind": max_event["event_kind"],
                        "session_id": max_event["session_id"],
                        "turn_id": max_event["turn_id"],
                    },
                    "checkpoint": None,
                    "checkpoint_snapshot": None,
                    "checkpoint_snapshot_fields": {
                        "protocol_version": None,
                        "event_seq": None,
                        "generated_at_ms": None,
                    },
                    "available_projection_event": {
                        "protocol_version": envelope["protocol_version"],
                        "event_seq": envelope["event_seq"],
                        "timestamp_ms": envelope["timestamp_ms"],
                        "session_id": envelope["session_id"],
                        "turn_id": envelope.get("turn_id"),
                        "payload_kind": payload.get("kind"),
                        "completed_turn": completed_turn,
                    },
                }
            checkpoint = dict(checkpoint_row)
            if stream["latest_checkpoint_seq"] != checkpoint["checkpoint_seq"]:
                raise RuntimeError(
                    "projection stream latest_checkpoint_seq does not match its newest checkpoint"
                )
            try:
                snapshot = json.loads(checkpoint["snapshot_json"])
            except (TypeError, json.JSONDecodeError) as error:
                raise RuntimeError(f"checkpoint snapshot is invalid JSON: {error}") from error
            if not isinstance(snapshot, dict):
                raise RuntimeError("checkpoint snapshot is not a JSON object")
            snapshot_keys = (
                "protocol_version", "event_seq", "generated_at_ms", "primary_session_id",
                "project_id", "workspace_id",
            )
            missing_snapshot_keys = [key for key in snapshot_keys if key not in snapshot]
            if missing_snapshot_keys:
                raise RuntimeError(
                    f"checkpoint snapshot is missing fields: {', '.join(missing_snapshot_keys)}"
                )
            if snapshot["primary_session_id"] != session_id:
                raise RuntimeError("checkpoint snapshot belongs to a different primary session")
            if int(checkpoint["projection_version"]) != int(snapshot["protocol_version"]):
                raise RuntimeError("checkpoint and snapshot projection versions differ")

            turn_candidates = [snapshot.get("active_turn"), *snapshot.get("recent_turns", [])]
            projected_turn = next(
                (candidate for candidate in turn_candidates
                 if isinstance(candidate, dict) and candidate.get("turn_id") == turn_id),
                None,
            )
            turn_fields = {
                key: projected_turn.get(key) if projected_turn else None
                for key in (
                    "turn_id", "status", "started_at", "updated_at", "input_tokens",
                    "output_tokens", "cached_tokens", "reasoning_tokens", "context_limit",
                    "stop_reason",
                )
            }
            turn_fields["turn_id"] = turn_id
            needed_fields = (
                "status", "started_at", "updated_at", "input_tokens", "output_tokens", "cached_tokens",
            )
            needs_fallback = any(turn_fields.get(key) is None for key in needed_fields)
            fallback_events: dict[str, Any] = {}
            if needs_fallback:
                event_rows = connection.execute(
                    "SELECT event_seq, timestamp_ms, projection_version, event_kind, payload_json "
                    "FROM projection_event WHERE stream_id = ? AND turn_id = ? ORDER BY event_seq DESC",
                    (stream_id, turn_id),
                ).fetchall()
                for row in event_rows:
                    try:
                        envelope = json.loads(row["payload_json"])
                    except (TypeError, json.JSONDecodeError) as error:
                        raise RuntimeError(
                            f"matching projection event {row['event_seq']} is invalid JSON: {error}"
                        ) from error
                    if envelope.get("session_id") != session_id:
                        continue
                    payload = envelope.get("payload")
                    if not isinstance(payload, dict):
                        continue
                    kind = payload.get("kind")
                    if kind == "turn_completed" and "completed" not in fallback_events:
                        fallback_events["completed"] = {
                            "event_seq": int(row["event_seq"]),
                            "event_kind": row["event_kind"],
                            "timestamp_ms": int(row["timestamp_ms"]),
                            "projection_version": int(row["projection_version"]),
                            "payload": payload,
                        }
                    elif kind == "turn_started" and "started" not in fallback_events:
                        fallback_events["started"] = {
                            "event_seq": int(row["event_seq"]),
                            "event_kind": row["event_kind"],
                            "timestamp_ms": int(row["timestamp_ms"]),
                            "projection_version": int(row["projection_version"]),
                            "payload": payload,
                        }
                    if "completed" in fallback_events and "started" in fallback_events:
                        break
                completed_payload = (fallback_events.get("completed") or {}).get("payload", {})
                started_payload = (fallback_events.get("started") or {}).get("payload", {})
                started_turn = started_payload.get("turn", {})
                fallback_values = {
                    "status": "completed" if completed_payload else None,
                    "started_at": started_turn.get("started_at"),
                    "updated_at": completed_payload.get("completed_at"),
                    "input_tokens": completed_payload.get("input_tokens"),
                    "output_tokens": completed_payload.get("output_tokens"),
                    "cached_tokens": completed_payload.get("cached_tokens"),
                    "reasoning_tokens": completed_payload.get("reasoning_tokens"),
                    "context_limit": completed_payload.get("context_limit"),
                    "stop_reason": completed_payload.get("stop_reason"),
                }
                for key, value in fallback_values.items():
                    if turn_fields.get(key) is None and value is not None:
                        turn_fields[key] = value
            turn_fields["source"] = (
                "checkpoint_snapshot_plus_matching_event_payload"
                if fallback_events and needs_fallback else "checkpoint_snapshot"
            )
            turn_fields["fallback_event_payloads"] = {
                key: {field: value[field] for field in (
                    "event_seq", "event_kind", "timestamp_ms", "projection_version"
                )}
                for key, value in fallback_events.items()
            }
            if turn_fields.get("status") != "completed":
                raise RuntimeError(f"projection turn {turn_id} is not completed")
            absent_turn_fields = [key for key in needed_fields if turn_fields.get(key) is None]
            if absent_turn_fields:
                raise RuntimeError(
                    f"completed projection turn is missing fields: {', '.join(absent_turn_fields)}"
                )
            return {
                "valid": True,
                "evidence_kind": "read_only_durable_session_projection_stream_snapshot",
                "session_id": session_id,
                "turn_id": turn_id,
                "stream": {
                    "stream_id": stream_id,
                    "lifecycle": "active",
                    "projection_version": int(stream["projection_version"]),
                    "high_water_seq": high_water_seq,
                    "maximum_event_seq": max_event_seq,
                    "high_water_matches_maximum_event_seq": True,
                },
                "maximum_event": {
                    "event_seq": int(max_event["event_seq"]),
                    "timestamp_ms": int(max_event["timestamp_ms"]),
                    "projection_version": int(max_event["projection_version"]),
                    "event_kind": max_event["event_kind"],
                    "session_id": max_event["session_id"],
                    "turn_id": max_event["turn_id"],
                },
                "checkpoint": {
                    "checkpoint_seq": int(checkpoint["checkpoint_seq"]),
                    "projection_version": int(checkpoint["projection_version"]),
                    "snapshot_bytes": int(checkpoint["snapshot_bytes"]),
                    "created_at": int(checkpoint["created_at"]),
                },
                "checkpoint_snapshot": {key: snapshot[key] for key in snapshot_keys},
                "completed_turn": turn_fields,
            }
        finally:
            connection.close()

    def _wait_turn(self, target: str, timeout: int = 35) -> dict[str, Any] | None:
        deadline = time.monotonic() + timeout
        row = None
        while time.monotonic() < deadline:
            row = self._read_turn_receipt()
            if row and row.get("status") == target:
                return row
            if row and row.get("status") not in ("accepted", target):
                return row
            time.sleep(0.1)
        return row

    def _wait_provider_event(self, name: str, timeout: int = 20) -> bool:
        if self.provider is None:
            return False
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                events = [json.loads(line) for line in self.provider.events_path.read_text(
                    encoding="utf-8").splitlines() if line]
            except (OSError, json.JSONDecodeError):
                events = []
            if any(event.get("event") == name for event in events):
                return True
            time.sleep(0.05)
        return False

    def _wait_notices_clear(self, timeout: float = 25.0) -> bool:
        """Let the startup notices expire before a frame is read.

        They paint as boxes over the Session panel, so a capture taken while one
        is up loses the panel rows underneath it -- not a missing fact, an
        unreadable frame.
        """
        deadline = time.monotonic() + timeout
        while True:
            text = self.tui("poll-notices", "text", "--full", timeout=10, required=False)
            body = text.stdout if text is not None and text.returncode == 0 else ""
            if not re.search(r"[┌+]\s*(?:WARNING|INFO|ERROR)\b", body):
                return True
            if time.monotonic() >= deadline:
                self.failures.append("startup notices did not clear before the frame capture")
                return False
            time.sleep(1.0)

    def _capture_frame(self, name: str, cols: int) -> dict[str, Any]:
        png = RECEIPTS / f"p001-session-{cols}x45-{self.stamp}.png"
        text_path = self.run_dir / f"frame-{cols}x45.txt"
        state = self.command(f"state-{cols}x45",
                             ["tui-test", "--json", "--session", self.session, "state"],
                             required=False)
        screenshot = self.tui(f"screenshot-{cols}x45", "screenshot", str(png), required=False)
        text = self.tui(f"text-{cols}x45", "text", "--full", required=False)
        if screenshot is None or screenshot.returncode != 0 or not png.is_file():
            self.failures.append(f"{cols}x45: screenshot file was not captured")
        if text is None or text.returncode != 0:
            self.failures.append(f"{cols}x45: text snapshot was not captured")
            frame_text = ""
        else:
            frame_text = text.stdout
            text_path.write_text(frame_text, encoding="utf-8")
        upper_lines = [line.strip() for line in frame_text.splitlines()]

        def value_row(label: str) -> str | None:
            for line in upper_lines:
                upper = line.upper()
                position = upper.find(label.upper())
                if position >= 0:
                    suffix = upper[position + len(label):].strip(" |│─\t:║█▌")
                    if suffix:
                        return line
            return None

        # The panel prints the session's identity as values, not as labelled rows:
        # the title and short id, then "model (provider)" with the reasoning level
        # beside it. Read those rows, and cross-check the values the durable turn
        # receipt already knows rather than accepting any line that looks similar.
        short_id = str((self.turn or {}).get("session_id") or "")[:8]
        rows = {
            "vitals_header": next((line for line in upper_lines if "LAST TURN" in line.upper()), None),
            "status": next((line for line in upper_lines
                            if re.search(r"\bidle\b", line, re.I)
                            and "workspace-write" in line.lower()), None),
            "last_turn_age": value_row("LAST TURN"),
            "session_id": next((line for line in upper_lines if short_id and short_id in line), None),
            "model": next((line for line in upper_lines if MODEL_ID in line), None),
            "provider": next((line for line in upper_lines if f"({PROVIDER_ID})" in line), None),
            "thinking": next((line for line in upper_lines
                              if MODEL_ID in line and "DEFAULT" in line.upper()), None),
            "context_used_limit": value_row("CONTEXT"),
            "cache_hit_read_new": next((line for line in upper_lines
                                        if re.search(r"\bread\s+\d", line, re.I)
                                        and re.search(r"\bnew\s+\d", line, re.I)), None),
            "speed_label": next((line for line in upper_lines if "SPEED (TURN)" in line.upper()), None),
            "speed_value": value_row("SPEED (TURN)"),
        }
        context_ok = bool(rows["context_used_limit"] and re.search(
            r"\d+\s*/\s*[\d.,]+k?", rows["context_used_limit"])
            and "%" in rows["context_used_limit"])
        cache_ok = rows["cache_hit_read_new"] is not None
        speed_ok = bool(rows["speed_label"] and rows["speed_value"] and re.search(
            r"\d+\s*(?:TOK/S|TOKENS/SEC)", rows["speed_value"].upper()))
        facts = {
            "status": bool(rows["status"] and "IDLE" in rows["status"].upper()),
            "last_turn_age": rows["last_turn_age"] is not None,
            "session_id": rows["session_id"] is not None,
            "model": rows["model"] is not None,
            "provider": rows["provider"] is not None,
            "thinking": rows["thinking"] is not None,
            "context_used_and_limit": context_ok,
            "cache_hit_rate_read_and_new": cache_ok,
            "whole_turn_speed": speed_ok,
        }
        state_stdout = state.stdout if state is not None else ""
        try:
            state_value = json.loads(state_stdout) if state_stdout else None
        except json.JSONDecodeError:
            state_value = state_stdout.strip()
        size = png.stat().st_size if png.is_file() else None
        digest = hashlib.sha256(png.read_bytes()).hexdigest() if png.is_file() else None
        return {
            "name": name, "png": str(png.relative_to(ROOT)), "png_bytes": size,
            "png_sha256": digest, "text_snapshot": str(text_path.relative_to(ROOT)),
            "terminal_grid": {"columns": cols, "rows": 45,
                              "launch_or_resize_command": self._grid_command(cols),
                              "tui_test_state_exit_code": state.returncode if state else None,
                              "tui_test_state": state_value},
            "observed_rows": rows, "observed_facts": facts,
        }

    def _grid_command(self, cols: int) -> str:
        if cols == 150:
            return (f"tui-test --session {self.session} run --backend xtermjs --cols 150 "
                    f"--rows 45 --cwd {self.workspace} ... {BINARY}")
        return f"tui-test --session {self.session} resize 240 45"

    def _release(self) -> None:
        if self.provider is not None:
            write_json(self.provider.run_dir / "release.marker", {"released_at": utc_now()})

    def _run_flow(self) -> dict[str, Any]:
        for path in (RECEIPTS / f"p001-session-150x45-{self.stamp}.png",
                     RECEIPTS / f"p001-session-240x45-{self.stamp}.png",
                     self.receipt_path):
            if path.exists():
                raise RuntimeError(f"refusing to overwrite existing receipt: {path}")
        self._prepare_aliases()
        self.provider = ProviderStub(self.run_dir)
        self._write_config()
        self._launch()
        initial_ready = self.expect("expect-initial-composer", "Type a prompt to begin", timeout=30)
        submitted = self.tui("submit-prompt", "submit", PROMPT, timeout=20)
        if submitted is None or submitted.returncode != 0:
            self.failures.append("prompt submission failed")
        self.streaming_visible = self.expect("expect-stream-marker", STREAM_MARKER, timeout=45)
        self.working_visible = self.expect("expect-working-status", "working", timeout=5)
        accepted = self._wait_turn("accepted")
        if not accepted:
            self.failures.append("no durable accepted-turn receipt appeared")
        elif accepted.get("status") != "accepted":
            self.failures.append(f"turn was not accepted: {accepted.get('status')!r}")
        self.turn = accepted
        self._release()
        self.provider_done = self._wait_provider_event("stream_done", timeout=30)
        if not self.provider_done:
            self.failures.append("loopback provider did not finish its SSE stream")
        done_visible = self.expect("expect-completed-answer", DONE_MARKER, timeout=30)
        completed = self._wait_turn("completed", timeout=40)
        self.completed = bool(completed and completed.get("status") == "completed")
        if not self.completed:
            self.failures.append(f"durable turn status was {completed.get('status') if completed else None!r}, expected 'completed'")
        if completed:
            self.turn = completed
        self._wait_notices_clear()
        frame_150 = self._capture_frame("with-session-150x45", 150)
        resize = self.tui("resize-terminal-240x45", "resize", "240", "45", timeout=20)
        if resize is None or resize.returncode != 0:
            self.failures.append("tui-test positional resize to 240x45 failed")
        frame_240 = self._capture_frame("with-session-240x45", 240)
        self.frames = {"150x45": frame_150, "240x45": frame_240}
        try:
            projection_snapshot = self._read_projection_snapshot()
            if not projection_snapshot.get("valid"):
                self.failures.append(
                    "projection snapshot evidence could not be read: "
                    + str(projection_snapshot.get("error", "snapshot is invalid"))
                )
        except Exception as error:
            projection_snapshot = {"valid": False, "error": f"{type(error).__name__}: {error}"}
            self.failures.append(f"projection snapshot evidence could not be read: {projection_snapshot['error']}")
        idle_visible = bool(frame_150.get("observed_facts", {}).get("status"))
        speed_visible = bool(frame_150.get("observed_facts", {}).get("whole_turn_speed"))
        cache_visible = bool(frame_150.get("observed_facts", {}).get("cache_hit_rate_read_and_new"))
        events_path = self.provider.events_path if self.provider else None
        try:
            provider_events = [json.loads(line) for line in events_path.read_text(
                encoding="utf-8").splitlines() if line] if events_path else []
        except (OSError, json.JSONDecodeError):
            provider_events = []
        usage_event = next((row for row in provider_events if row.get("event") == "usage_sent"), None)
        required_rows = ("vitals_header", "status", "session_id", "model", "provider", "thinking")
        required = all(all(frame.get("observed_rows", {}).get(row)
                           for row in required_rows)
                       for frame in (frame_150, frame_240))
        optional_vitals = ("last_turn_age", "cache_hit_rate_read_and_new", "whole_turn_speed")
        optional_vitals_present = all(
            all(frame.get("observed_facts", {}).get(fact)
                for fact in optional_vitals)
            for frame in (frame_150, frame_240)
        )
        receipt_ok = bool(initial_ready and self.streaming_visible and self.working_visible
                          and self.provider_done and self.completed and done_visible and self.turn
                          and projection_snapshot.get("valid") and required and optional_vitals_present
                          and all(frame.get("png_sha256") for frame in (frame_150, frame_240)))
        return {
            "criterion_1_met": receipt_ok,
            "initial_composer_observed": initial_ready,
            "stream_marker_observed": self.streaming_visible,
            "working_status_observed_while_stub_waited": self.working_visible,
            "provider_sse_completed": self.provider_done,
            "completed_answer_observed": done_visible,
            "durable_turn_receipt": self.turn,
            "projection_snapshot": projection_snapshot,
            "completed_turn_status_observed": self.completed,
            "idle_status_observed": idle_visible,
            "speed_row_observed": speed_visible,
            "cache_row_observed": cache_visible,
            "provider_usage_event": usage_event,
            "provider_events": str(self.provider.events_path.relative_to(ROOT)) if self.provider else None,
            "frames": self.frames,
        }

    def _cleanup(self) -> None:
        self._release()
        self.tui("close-session-all", "close", "--all", timeout=20, required=False)
        if BINARY.is_file():
            self.command("stop-isolated-codegg-daemon", [str(BINARY), "daemon", "stop"],
                         timeout=20, required=False)
        self.tui("stop-tui-test-daemon", "daemon", "stop", timeout=20, required=False)
        if self.provider is not None:
            self.provider.close()
        for key in reversed(self.created_aliases):
            alias = self.aliases[key]
            try:
                if alias.is_symlink() and alias.resolve(strict=True) == self.alias_targets[key].resolve(strict=True):
                    alias.unlink()
                else:
                    self.failures.append(f"isolated short path changed; left untouched: {alias}")
            except OSError as error:
                self.failures.append(f"could not safely remove isolated short path {alias}: {error}")
        self.created_aliases.clear()

    def run(self) -> int:
        result: dict[str, Any] = {"criterion_1_met": False}
        try:
            result = self._run_flow()
        except Exception as error:
            self.failures.append(f"driver exception: {type(error).__name__}: {error}")
        finally:
            self._cleanup()
        run_status = bool(result.get("criterion_1_met") and not self.failures)
        missing = []
        for frame_name, frame in self.frames.items():
            for fact, present in frame.get("observed_facts", {}).items():
                if present:
                    continue
                if fact == "last_turn_age":
                    reason = ("No LAST TURN value row was painted in the captured Session panel."
                              " The completed durable turn receipt does not establish why the"
                              " panel timestamp source was unavailable.")
                elif fact == "cache_hit_rate_read_and_new":
                    usage = (result.get("provider_usage_event") or {}).get("usage", {})
                    cached = (usage.get("prompt_tokens_details") or {}).get("cached_tokens")
                    reason = (f"No HIT / READ / NEW row was painted; the loopback provider event"
                              f" recorded cached_tokens={cached}, but the capture does not"
                              f" identify why that value did not appear in the panel.")
                elif fact == "whole_turn_speed":
                    reason = ("No SPEED (turn) value row was painted in the captured completed-turn"
                              " frame; the capture does not establish why a usable speed sample"
                              " was unavailable.")
                else:
                    reason = "The completed-turn tui-test text frame did not contain a value row for this fact."
                missing.append({"frame": frame_name, "fact": fact, "reason": reason})
        receipt = {
            "milestone": "P001", "captured_at": utc_now(),
            "criterion_1_met": run_status,
            "result": result, "missing_rows": missing, "failures": self.failures,
            "isolation": {
                "run_dir": str(self.run_dir), "daemon_home": str(self.daemon_home),
                "data_home": str(self.data_home), "workspace": str(self.workspace),
                "home": str(self.home), "xdg_config": str(self.xdg_config),
                "xdg_data": str(self.xdg_data), "tmp": str(self.tmp),
                "provider": "127.0.0.1 loopback-only OpenAI-compatible deterministic stub",
            },
            "usage_caveat": "The stub explicitly reports its deterministic test usage counters; they are provider-wire values, not metering from an external model service.",
            "commands": self.commands,
        }
        write_json(self.receipt_path, receipt)
        print(json.dumps({"receipt": str(self.receipt_path.relative_to(ROOT)),
                          "criterion_1_met": run_status, "failures": self.failures,
                          "frames": result.get("frames", {})}, indent=2))
        return 0 if run_status else 1


def main() -> int:
    RECEIPTS.mkdir(parents=True, exist_ok=True)
    if not BINARY.is_file():
        print(f"missing prebuilt binary: {BINARY}", file=sys.stderr)
        return 2
    return Proof().run()


if __name__ == "__main__":
    sys.exit(main())
