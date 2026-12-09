#!/usr/bin/env python3
"""A002/A003/A004 acceptance lane.

Drives one isolated TUI against a deterministic loopback provider and records
the evidence the three plans require:

* A004 - the /connect notice paints its endpoint once with no escape debris, and
  /models distinguishes two same-kind connections by name.
* A002 - two active connections of one kind are both live, and a session reaches
  each of them.
* A003 - a re-key under the same name leaves the pinned session runnable, and
  the next turn spends the replacement credential.

The provider is a local stub, so the lane needs no external credential. Each
connection carries its own fake key and the stub records the Authorization
header it receives, which is how a turn's connection is proven rather than
inferred from what the screen claims.

Usage: python3 scripts/codegg_a2a3a4_lane.py [--binary PATH]
"""

from __future__ import annotations

import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import threading
import time
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RECEIPTS = ROOT / "plans/closure/acceptance-usability-corrective/receipts"
MODEL_ID = "gpt-4o-mini"
CLOSE_TIMEOUT = "12000"


def utc_now() -> str:
    return datetime.now(timezone.utc).isoformat()


def write_json(path: Path, value) -> None:
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")


class Stub:
    """A deterministic OpenAI-compatible provider that records its callers."""

    def __init__(self, run_dir: Path) -> None:
        self.events_path = run_dir / "provider-events.jsonl"
        self.lock = threading.Lock()
        self.completions = 0
        owner = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.0"

            def log_message(self, _format, *_args) -> None:
                return

            def _json(self, value) -> None:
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
                self._json({"object": "list", "data": [
                    {"id": MODEL_ID, "object": "model", "created": 0, "owned_by": "lane"}
                ]})

            def do_POST(self) -> None:
                if self.path.rstrip("/") != "/v1/chat/completions":
                    self.send_error(404)
                    return
                length = int(self.headers.get("Content-Length", "0"))
                try:
                    request = json.loads(self.rfile.read(length) or b"{}")
                except ValueError:
                    self.send_error(400)
                    return
                # The answer echoes the tag the caller put in its prompt, so
                # one turn's marker is that turn's alone. A counter would be
                # wrong: a turn may retry, and every attempt would burn a
                # number, moving the next turn's marker out from under it.
                said = " ".join(
                    str(message.get("content") or "")
                    for message in request.get("messages", [])
                    if isinstance(message, dict) and message.get("role") == "user")
                tags = re.findall(r"tag=([A-Za-z0-9_-]+)", said)
                marker = f"LANE_OK_{tags[-1]}" if tags else "LANE_OK"
                with owner.lock:
                    owner.completions += 1
                    with owner.events_path.open("a", encoding="utf-8") as stream:
                        stream.write(json.dumps({
                            "event": "completion",
                            "index": owner.completions,
                            "marker": marker,
                            "model": request.get("model"),
                            "authorization": self.headers.get("Authorization"),
                            "at": utc_now(),
                        }, sort_keys=True) + "\n")
                        stream.flush()
                        os.fsync(stream.fileno())
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Cache-Control", "no-cache")
                self.send_header("Connection", "close")
                self.end_headers()
                self.close_connection = True
                base = {"id": "chatcmpl-lane", "object": "chat.completion.chunk",
                        "created": int(time.time()), "model": MODEL_ID}

                def emit(chunk) -> None:
                    self.wfile.write(("data: " + json.dumps(chunk) + "\n\n").encode("utf-8"))
                    self.wfile.flush()

                emit({**base, "choices": [{"index": 0,
                    "delta": {"role": "assistant", "content": marker},
                    "finish_reason": None}]})
                emit({**base, "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]})
                emit({**base, "choices": [], "usage": {
                    "prompt_tokens": 5, "completion_tokens": 2, "total_tokens": 7}})
                self.wfile.write(b"data: [DONE]\n\n")
                self.wfile.flush()

        class Server(ThreadingHTTPServer):
            daemon_threads = True
            allow_reuse_address = True

        self.server = Server(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    @property
    def base_url(self) -> str:
        host, port = self.server.server_address
        return f"http://{host}:{port}/v1"

    def requests(self):
        if not self.events_path.exists():
            return []
        return [json.loads(line) for line in self.events_path.read_text().splitlines() if line]

    def close(self) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)


class Lane:
    def __init__(self, binary: Path) -> None:
        self.stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
        self.run_dir = RECEIPTS / f"a2a3a4-lane-{self.stamp}"
        self.run_dir.mkdir(parents=True, exist_ok=False)
        self.binary = binary
        self.home = self.run_dir / "home"
        self.workspace = self.run_dir / "workspace"
        self.config = self.workspace / ".codegg" / "codegg.jsonc"
        for directory in (self.home, self.workspace / ".codegg"):
            directory.mkdir(parents=True, exist_ok=True)
        (self.home / "Library" / "Caches").mkdir(parents=True, exist_ok=True)
        self.session = f"a2a3a4-{self.stamp}"
        self.commands_path = self.run_dir / "commands.jsonl"
        self.stub = Stub(self.run_dir)
        self.data_home = Path("/tmp") / f"a2a3a4-{os.getpid()}-data"
        config = {
            "model": f"openai/{MODEL_ID}",
            "mcp": {},
            "plugin": [],
            "provider_connections": {},
            "provider": {"openai": {
                "auth": {"type": "api_key", "value": "config-lane-key"},
                "base_url": self.stub.base_url,
            }},
        }
        self.config.write_text(json.dumps(config, indent=2) + "\n", encoding="utf-8")

    # --- tui-test plumbing -------------------------------------------------

    def tt(self, *args: str) -> tuple[int, str]:
        command = ["tui-test", "--session", self.session, *args]
        finished = subprocess.run(command, capture_output=True, text=True, cwd=str(self.run_dir))
        body = (finished.stdout or "") + (finished.stderr or "")
        with self.commands_path.open("a", encoding="utf-8") as stream:
            stream.write(json.dumps({
                "argv": command, "exit_code": finished.returncode, "at": utc_now(),
            }, sort_keys=True) + "\n")
        return finished.returncode, body

    def screen(self) -> str:
        return self.tt("text", "--full")[1]

    def expect(self, text: str, timeout: str = "30000") -> bool:
        return self.tt("expect", "text", text, "--timeout", timeout)[0] == 0

    def press(self, key: str) -> None:
        self.tt("key", "press", key)

    def enter(self) -> None:
        self.press("Enter")

    def idle(self, timeout: str = "2500") -> None:
        self.tt("wait", "idle", "--timeout", timeout)

    def shot(self, name: str) -> str:
        path = self.run_dir / f"{name}.png"
        self.tt("screenshot", str(path))
        return str(path)

    def save_text(self, name: str) -> str:
        path = self.run_dir / f"{name}.txt"
        path.write_text(self.screen(), encoding="utf-8")
        return str(path)

    # --- the application ---------------------------------------------------

    def start(self, cols: int, rows: int) -> None:
        env_args = []
        for key, value in (("HOME", self.home), ("CODEGG_TUI_CONFIG", self.config)):
            env_args += ["--env", f"{key}={value}"]
        for entry in getattr(self, "extra_env", ()):
            env_args += ["--env", entry]
        for key, letter in (("XDG_CONFIG_HOME", "c"), ("XDG_DATA_HOME", "x"),
                            ("TMPDIR", "t"), ("CODEGG_DAEMON_HOME", "d"),
                            ("CODEGG_DATA_HOME", "b")):
            short = Path("/tmp") / f"a2a3a4-{os.getpid()}-{letter}"
            if short.exists():
                shutil.rmtree(short)
            short.mkdir(parents=True)
            env_args += ["--env", f"{key}={short}"]
        code, body = self.tt("run", "--backend", "xtermjs", "--cols", str(cols),
                             "--rows", str(rows), "--cwd", str(self.workspace),
                             *env_args, str(self.binary))
        if code != 0:
            raise SystemExit(f"tui-test run failed: {body}")
        if not self.expect("Type a prompt to begin"):
            raise SystemExit("the composer never appeared")

    def connect(self, name: str, key: str, endpoint: str = "",
                expect_refusal: bool = False) -> str:
        """Drive /connect for one named connection, following the screen.

        A re-key of an existing name may skip the display-name stage, so the
        sequence is read off the rendered dialog instead of being fixed.

        With ``expect_refusal`` the drive ends on the ``Error:`` line and
        returns that screen: a refused create keeps its dialog open, so the
        reason is read where it was typed. Both outcomes are driven here
        because the two copies drifted — the refusal copy re-read the stage it
        had just advanced past and reported a stall in place of the refusal
        the dialog had already painted.
        """
        transcript = []
        notice = ""
        reviewed = False
        target = endpoint or self.stub.base_url
        self.tt("submit", "/connect")
        self.idle("2500")
        if "i to filter providers" in self.screen():
            self.press("i")
            self.tt("type", "openai")
            self.idle("900")
            self.press("Escape")
            self.idle("900")
            self.enter()
            self.idle("2000")
        for _ in range(20):
            screen = self.screen()
            transcript.append(screen)
            if "Error:" in screen:
                (self.run_dir / f"connect-{name}-refused-screens.txt").write_text(
                    "\n\n=== screen ===\n".join(transcript), encoding="utf-8")
                return screen
            if "Review and press Enter" in screen and not reviewed:
                self.enter()
                reviewed = True
                if expect_refusal:
                    # A review-time refusal is answered by the daemon, so the
                    # next read of the screen is what sees it. Pressing review
                    # again would submit a second create.
                    self.idle("3000")
                    continue
                notice = self.wait_connect_finished(name, transcript)
                transcript.append(notice)
                break
            if "Endpoint override" in screen:
                self.tt("type", target)
                self.enter()
                self.idle("1800")
            elif "API key (masked)" in screen:
                self.tt("type", key)
                self.enter()
                self.idle("2400")
            elif "Display name" in screen:
                # A re-key pre-fills the field with the existing name. Typing it
                # again would submit a different name and quietly add a sibling
                # instead of rotating, so the field is only filled when empty.
                # Enter still advances, whether or not the field was filled here.
                if f"Display name: {name}" not in screen:
                    self.tt("type", name)
                self.enter()
                self.idle("1800")
            elif "press Enter" in screen:
                # Every chooser step (credential kind, TLS policy, scope) is
                # advanced by Enter alone; the default entry is the lane's.
                self.enter()
                self.idle("1500")
            else:
                self.idle("1200")
        else:
            (self.run_dir / f"connect-{name}-failed-screens.txt").write_text(
                "\n\n=== screen ===\n".join(transcript), encoding="utf-8")
            if expect_refusal:
                raise SystemExit(
                    f"the connect dialog for {name} never refused the edit: "
                    f"{dialog_body(self.screen())}")
            raise SystemExit(
                f"the connect dialog for {name} never reached review: "
                f"{dialog_body(screen)}")
        (self.run_dir / f"connect-{name}-screens.txt").write_text(
            "\n\n=== screen ===\n".join(transcript), encoding="utf-8")
        return notice if notice else self.screen()

    def wait_connect_finished(self, name: str, transcript: list) -> str:
        """Wait for the create to finish, then for its notice to paint.

        The review Enter only *starts* the operation: the daemon still has to
        create the connection and fetch the catalog. Returning on a timeout
        instead of on the closed dialog handed every later step a screen whose
        dialog was still live, so the lane's keystrokes went into it and were
        lost. The dialog disappearing and the notice painting are the two facts
        that say the operation finished, and both are read off the screen.
        """
        for _ in range(120):
            screen = self.screen()
            if "Connect to " not in screen:
                if "Error:" in screen:
                    transcript.append(screen)
                    raise SystemExit(
                        f"the connect dialog for {name} refused: {dialog_body(screen)}")
                for _ in range(80):
                    painted = self.screen()
                    if "connected on" in painted:
                        return painted
                    time.sleep(0.25)
                return painted
            time.sleep(0.25)
        transcript.append(self.screen())
        raise SystemExit(
            f"the connect dialog for {name} never closed: {dialog_body(self.screen())}")

    def open_models(self, *labels: str) -> str:
        """Open `/models` and wait until every expected label is in the box.

        The box is the fact: wait for it *and* for the connection context it
        loads separately. A sessionless picker paints one unlabeled row and
        splits it per connection a beat later, so returning on the title alone
        reads a frame that is still being filled in. A tick mark is not a count
        of rows — it marks the one bound row, so a bound session shows one
        however many connections it has.
        """
        self.tt("submit", "/models")
        for _ in range(120):
            screen = self.screen()
            body = model_dialog_body(screen)
            if "Select Model" in body and all(label in body for label in labels):
                return screen
            time.sleep(0.25)
        return self.screen()

    def close_dialog(self) -> None:
        self.press("Escape")
        self.idle("1200")

    def turn(self, prompt: str, tag: str) -> bool:
        self.tt("submit", f"{prompt} tag={tag}")
        finished = self.expect(f"LANE_OK_{tag}", "60000")
        # The marker is the first streamed token; the turn's own teardown
        # (message commit, status row, composer reset) runs after it. Starting
        # the next step on a still-finishing turn is how a slash command gets
        # typed into a composer that is about to be replaced.
        self.idle("4000")
        return finished

    def composer(self) -> tuple:
        """Whether the composer is empty, and the word the status row shows."""
        lines = self.screen().splitlines()
        texts = []
        status = ""
        for index, line in enumerate(lines):
            if "[build][LLM]" in line and index + 1 < len(lines):
                cells = lines[index + 1].split("\u2502")
                # The composer paints its placeholder when it holds nothing,
                # so the row is empty exactly when it is blank or that hint.
                filled = cells[1].strip() if len(cells) > 1 else ""
                texts.append("" if filled.startswith("Ask anything") else filled)
            if "workspace  build" in line:
                cells = line.split("\u2502")
                if len(cells) > 1 and cells[1].split():
                    status = cells[1].split()[0]
        return (all(text == "" for text in texts), status)

    def cli(self, *args: str) -> str:
        """Run the shipped binary against this lane's own daemon and catalog."""
        env = dict(os.environ)
        env.update({"HOME": str(self.home), "CODEGG_TUI_CONFIG": str(self.config)})
        for key, letter in (("XDG_CONFIG_HOME", "c"), ("XDG_DATA_HOME", "x"),
                            ("TMPDIR", "t"), ("CODEGG_DAEMON_HOME", "d"),
                            ("CODEGG_DATA_HOME", "b")):
            env[key] = str(Path("/tmp") / f"a2a3a4-{os.getpid()}-{letter}")
        for entry in getattr(self, "extra_env", ()):
            name, _, value = entry.partition("=")
            env[name] = value
        finished = subprocess.run([str(self.binary), *args], capture_output=True,
                                  text=True, cwd=str(self.workspace), env=env)
        body = (finished.stdout or "") + (finished.stderr or "")
        (self.run_dir / f"cli-{args[0]}.txt").write_text(body, encoding="utf-8")
        return body

    def connect_refused(self, name: str, key: str, endpoint: str) -> str:
        """Drive `/connect` to a refusal and return the screen that names it.

        A refused create keeps its dialog open, so the operator reads the reason
        where they typed it. This is `connect` asking for the refusal outcome:
        one driver, so the two cannot read different stages of the same box.
        """
        return self.connect(name, key, endpoint=endpoint, expect_refusal=True)

    # --- evidence ----------------------------------------------------------

    def db(self) -> sqlite3.Connection:
        path = Path("/tmp") / f"a2a3a4-{os.getpid()}-b" / "codegg" / "codegg.db"
        return sqlite3.connect(str(path))

    def query(self, statement: str):
        with self.db() as con:
            con.row_factory = sqlite3.Row
            return [dict(row) for row in con.execute(statement)]

    def connections(self):
        return self.query(
            "SELECT id, provider_kind, display_name, state, revision "
            "FROM provider_connections ORDER BY time_created")

    def pins(self):
        return self.query(
            "SELECT id, provider_connection_id, provider_connection_revision, "
            "model_catalog_revision FROM session")

    def model_selects(self):
        """Every model address the picker committed, in order."""
        selects = []
        for row in self.query("SELECT action, metadata_json FROM audit_event ORDER BY seq"):
            if row["action"] != "model_select":
                continue
            try:
                metadata = json.loads(row["metadata_json"] or "{}")
            except ValueError:
                continue
            selects.append(metadata.get("model.id"))
        return selects

    def wait_model_select(self, address: str, timeout: float = 20.0) -> bool:
        """Wait until the picker's commit for `address` is durable.

        The keystroke is not the write: the TUI posts a `ModelSelect` and the
        daemon commits the audit row. Reading the table after a fixed idle is
        a race the lane lost once — the row was absent at the read and the
        same read a step later carried it, which reads exactly like a refused
        commit.
        """
        deadline = time.time() + timeout
        while time.time() < deadline:
            if address in self.model_selects():
                return True
            time.sleep(0.25)
        return False

    def completions(self):
        return [row for row in self.stub.requests() if row.get("event") == "completion"]

    def spent(self, tag: str):
        """The credentials the provider was handed for this turn, and no other."""
        return [row.get("authorization") for row in self.completions()
                if row.get("marker") == f"LANE_OK_{tag}"]


def dialog_body(screen: str) -> str:
    """The connect dialog's own lines, so a stuck stage names itself."""
    lines = screen.splitlines()
    for index, line in enumerate(lines):
        if "Connect to " in line:
            return "\n".join(row.split("\u2502\u2502")[0] for row in lines[index:index + 12])
    return "(no connect dialog on screen)"


def model_dialog_body(screen: str) -> str:
    """The picker's own lines, so a transcript mention cannot pass for a row."""
    lines = screen.splitlines()
    for index, line in enumerate(lines):
        if "Models" in line and "\u250c" in line:
            body = []
            for row in lines[index:index + 24]:
                body.append(row[:200])
                if "\u2514" in row:
                    break
            return "\n".join(body)
    return ""


def active(connections, name: str):
    return [c for c in connections if c["display_name"] == name and c["state"] == "active"]


def main() -> int:
    binary = ROOT / "target/debug/codegg"
    if "--binary" in sys.argv:
        binary = Path(sys.argv[sys.argv.index("--binary") + 1])
    if not binary.exists():
        raise SystemExit(f"binary not found: {binary}")
    RECEIPTS.mkdir(parents=True, exist_ok=True)
    lane = Lane(binary)
    assertions = []
    frames = []

    def check(name: str, ok: bool, detail) -> None:
        assertions.append({"assertion": name, "ok": bool(ok), "detail": detail})

    def shot(name: str) -> None:
        frames.append(lane.shot(name))

    try:
        lane.start(150, 45)

        # --- A004: the notice is true at both widths
        notice_alpha = lane.connect("alpha", "alpha-lane-key")
        shot("a4-connect-alpha-150x45")
        check("the connect notice names the connection",
              "alpha connected on" in notice_alpha, notice_alpha[-400:])
        check("the notice paints no escape debris", "]8;;" not in notice_alpha,
              notice_alpha.count("]8;;"))
        check("the notice paints its endpoint once",
              notice_alpha.count(lane.stub.base_url) == 1,
              notice_alpha.count(lane.stub.base_url))

        notice_beta = lane.connect("beta", "beta-lane-key")
        check("the second notice names the second connection",
              "beta connected on" in notice_beta, notice_beta[-400:])
        lane.tt("resize", "240", "45")
        lane.idle("1500")
        shot("a4-connect-beta-240x45")
        notice_240 = lane.screen()
        lane.tt("resize", "150", "45")
        lane.idle("1200")
        # How many notices the scrollback still holds at this width is not the
        # question; whether every notice it does hold paints its endpoint
        # exactly once is. Both notices name the same stub, so a raw count of
        # the endpoint cannot tell one notice painted twice from two notices.
        notice_lines = notice_240.count("connected on")
        endpoints = notice_240.count(lane.stub.base_url)
        check("each notice keeps one endpoint at 240x45",
              notice_lines >= 1 and endpoints == notice_lines
              and "]8;;" not in notice_240,
              {"notices": notice_lines, "endpoints": endpoints})

        connections_before = lane.connections()
        check("two active connections of one kind exist",
              len([c for c in connections_before if c["state"] == "active"]) == 2,
              connections_before)

        # --- A004: the picker names each connection at both widths
        models_150 = lane.open_models("openai · alpha", "openai · beta")
        body_150 = model_dialog_body(models_150)
        shot("a4-models-150x45")
        lane.tt("resize", "240", "45")
        lane.idle("1500")
        body_240 = model_dialog_body(lane.screen())
        shot("a4-models-240x45")
        lane.tt("resize", "150", "45")
        lane.idle("1200")
        check("two same-kind connections are named apart",
              "alpha" in body_150 and "beta" in body_150, body_150)
        check("the picker names both at 240x45",
              "alpha" in body_240 and "beta" in body_240, body_240)

        # --- A002: each turn is selected by its own qualified address
        lane.enter()
        lane.idle("2500")
        alpha_address = f"openai:alpha/{MODEL_ID}"
        beta_address = f"openai:beta/{MODEL_ID}"
        # No session exists yet, so this picker step records its choice on the
        # tab; the durable `ModelSelect` follows when the first prompt creates
        # the session. The commit is asserted where it becomes durable, which
        # is after the turn below.

        first_turn = lane.turn("Reply with the marker only.", "t1")
        shot("a2-turn-alpha-150x45")
        check("the first turn completes", first_turn, lane.screen()[-600:])
        # A submitted prompt is not still sitting in the box afterwards: a
        # restored draft would be appended to the next thing typed.
        clean, status = lane.composer()
        check("a completed turn leaves the composer empty", clean,
              {"empty": clean, "status": status})
        check("the first turn spent alpha's credential",
              any(cred and "alpha-lane-key" in cred and "alpha-lane-key-2" not in cred
                  for cred in lane.spent("t1")), lane.spent("t1"))
        pins_alpha = lane.pins()
        check("the first turn pins the session to alpha",
              bool(pins_alpha) and pins_alpha[0]["provider_connection_id"]
              in {c["id"] for c in active(lane.connections(), "alpha")}, pins_alpha)
        # The picker entered alpha by name before a session existed. Only the
        # connection context can produce `openai:alpha/<model>` — the config
        # model is the bare `openai/<model>` — so this row is that choice.
        check("the picker commits the first connection's address",
              lane.wait_model_select(alpha_address),
              {"selects": lane.model_selects(), "screen": lane.screen()[-500:]})

        lane.open_models("openai · alpha", "openai · beta")
        lane.press("Down")
        lane.enter()
        lane.idle("2500")
        check("the picker commits the second connection's address",
              lane.wait_model_select(beta_address),
              {"selects": lane.model_selects(), "screen": lane.screen()[-500:]})
        second_turn = lane.turn("Reply with the marker only.", "t2")
        shot("a2-turn-beta-150x45")
        check("a turn selected by the second connection's name runs",
              second_turn, lane.screen()[-600:])
        check("the second turn spent beta's credential",
              any(cred and "beta-lane-key" in cred for cred in lane.spent("t2")),
              lane.spent("t2"))
        pins_beta = lane.pins()
        check("the second turn pins the session to beta",
              bool(pins_beta) and pins_beta[0]["provider_connection_id"]
              in {c["id"] for c in active(lane.connections(), "beta")}, pins_beta)

        listing = lane.cli("models")
        check("codegg models names both connections",
              "openai:alpha" in listing and "openai:beta" in listing, listing[-800:])

        # --- A003: back to alpha, then a re-key under the same name
        lane.open_models("openai · alpha", "openai · beta")
        lane.press("Up")
        lane.enter()
        lane.idle("2500")
        check("the picker returns to alpha's qualified address",
              lane.wait_model_select(alpha_address)
              and lane.model_selects()[-1] == alpha_address,
              {"selects": lane.model_selects(), "screen": lane.screen()[-500:]})
        pre_rotation = lane.turn("Reply with the marker only.", "t3")
        shot("a3-turn-before-rekey-150x45")
        check("the pre-rotation turn completes", pre_rotation, lane.screen()[-600:])
        check("the pre-rotation turn spent the original credential",
              any(cred and "alpha-lane-key" in cred and "alpha-lane-key-2" not in cred
                  for cred in lane.spent("t3")), lane.spent("t3"))
        pins_before = lane.pins()

        notice_rekey = lane.connect("alpha", "alpha-lane-key-2")
        check("the re-key notice names alpha",
              "alpha connected on" in notice_rekey, notice_rekey[-400:])
        connections_after = lane.connections()
        retired = [c for c in connections_after
                   if c["display_name"] == "alpha" and c["state"] != "active"]
        replacement = active(connections_after, "alpha")
        check("the superseded row is retired and replaced",
              len(retired) == 1 and len(replacement) == 1,
              {"retired": retired, "replacement": replacement})

        post_rotation = lane.turn("Reply with the marker only.", "t4")
        shot("a3-turn-after-rekey-150x45")
        pins_after = lane.pins()
        check("the same session runs again with no manual selection",
              post_rotation, lane.screen()[-800:])
        check("the pin moved to the replacement",
              bool(pins_after) and replacement
              and pins_after[0]["provider_connection_id"] == replacement[0]["id"],
              {"pin": pins_after, "replacement": replacement})
        check("the post-rotation turn spent the replacement credential",
              any(cred and "alpha-lane-key-2" in cred for cred in lane.spent("t4")),
              lane.spent("t4"))

        # --- A003 second run: an endpoint edit under the same name refuses
        second_endpoint = lane.run_dir / "second-endpoint"
        second_endpoint.mkdir(parents=True, exist_ok=True)
        other = Stub(second_endpoint)
        try:
            refusal = lane.connect_refused("alpha", "alpha-lane-key-3", other.base_url)
        finally:
            other.close()
        refusal_body = dialog_body(refusal)
        check("a second endpoint under the same name is refused",
              "Error:" in refusal, refusal_body)
        check("the refusal names alpha rather than its UUID",
              "alpha" in refusal_body, refusal_body)
        shot("a3-endpoint-refusal-150x45")
        lane.close_dialog()
        check("the refused edit left the connections unchanged",
              lane.connections() == connections_after, lane.connections())

        receipt = {
            "captured_at": utc_now(),
            "lane": "A002/A003/A004 acceptance",
            "binary": str(binary),
            "binary_mtime": datetime.fromtimestamp(
                binary.stat().st_mtime, timezone.utc).isoformat(),
            "provider": "127.0.0.1 loopback OpenAI-compatible deterministic stub",
            "run_dir": str(lane.run_dir),
            "frames": frames,
            "connections_before": connections_before,
            "connections_after": connections_after,
            "pins_before": pins_before,
            "pins_after": pins_after,
            "model_selects": lane.model_selects(),
            "provider_listing": str(lane.run_dir / "cli-models.txt"),
            "stub_requests": lane.stub.requests(),
            "assertions": assertions,
        }
        write_json(lane.run_dir / "receipt.json", receipt)
        failed = [a for a in assertions if not a["ok"]]
        print(json.dumps({"run_dir": str(lane.run_dir), "assertions": len(assertions),
                          "failed": [a["assertion"] for a in failed]}, indent=2))
        return 0 if not failed else 1
    finally:
        lane.tt("close", "--all")
        lane.stub.close()


if __name__ == "__main__":
    sys.exit(main())
