from __future__ import annotations

from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import selectors
import shutil
import signal
import subprocess
import tempfile
import threading
import time
from typing import Any, Optional
import uuid


MAX_FRAME_BYTES = 1024 * 1024
LOG_TAIL_BYTES = 64 * 1024

#: Stable, secret-safe failure categories the native ACP adapter may report on
#: the `-32010` error payload. Mirrors `TurnFailureCategory` in
#: `crates/codegg-protocol/src/core.rs`. A value outside this set is NOT
#: coerced into a known category: an unrecognized category is recorded as
#: absent rather than silently relabelled as `native_failure_unspecified`.
FAILURE_CATEGORIES = (
    "provider_transport",
    "provider_auth",
    "provider_rate_limit",
    "provider_timeout",
    "provider_api",
    "provider_request_budget",
    "cancelled",
    "daemon_restarted",
    "agent_internal",
    "native_failure_unspecified",
)

#: Why provider usage is present or absent on a terminal event. Mirrors
#: `UsageAvailability` in `crates/codegg-protocol/src/core.rs`.
USAGE_AVAILABILITY = (
    "reported",
    "not_observed",
    "not_provided",
    "lost_at_projection",
    "unspecified",
)


class HarnessError(RuntimeError):
    pass


class HarnessTimeout(HarnessError):
    pass


class HarnessTurnFailure(HarnessError):
    """A native turn reached a failure terminal.

    Carries the redacted failure evidence projected by the native adapter on
    the `-32010` JSON-RPC error `data` payload. The evidence is deliberately
    narrow: an allowlisted category and provider usage with an explicit
    provenance. It never carries the provider's error text.
    """

    def __init__(self, message: str, *, category: Optional[str] = None,
                 usage: Optional[dict[str, Any]] = None,
                 usage_reason: Optional[str] = None) -> None:
        super().__init__(message)
        self.category = category
        self.usage = usage
        self.usage_reason = usage_reason

    @property
    def usage_unavailable_reason(self) -> Optional[str]:
        """Named reason the provider usage is absent, or ``None`` when measured.

        A missing measurement is never reported as zero usage: when the native
        side could not observe usage, this names why.
        """
        if self.usage is not None:
            return None
        return self.usage_reason or "unspecified"


def _optional_token_count(value: Any) -> Optional[int]:
    """Return a provider token count, keeping "absent" distinct from zero."""
    if isinstance(value, bool) or not isinstance(value, int):
        return None
    return value if value >= 0 else None


def decode_turn_failure(data: Any) -> HarnessTurnFailure:
    """Decode the native `-32010` error `data` payload into redacted evidence.

    Unknown or malformed fields degrade to "unknown" rather than being
    coerced into a known category or a zero token count.
    """
    payload = data if isinstance(data, dict) else {}
    raw_category = payload.get("codeggFailureCategory")
    category = raw_category if raw_category in FAILURE_CATEGORIES else None

    raw_usage = payload.get("codeggUsage")
    usage: Optional[dict[str, Any]] = None
    if isinstance(raw_usage, dict):
        usage = {
            "turn_id": payload.get("turnId") if isinstance(payload.get("turnId"), str) else None,
            "input_tokens": _optional_token_count(raw_usage.get("inputTokens")),
            "output_tokens": _optional_token_count(raw_usage.get("outputTokens")),
            "cached_tokens": _optional_token_count(raw_usage.get("cachedTokens")),
            "reasoning_tokens": _optional_token_count(raw_usage.get("reasoningTokens")),
        }

    raw_reason = payload.get("codeggUsageReason")
    usage_reason = raw_reason if raw_reason in USAGE_AVAILABILITY else None
    if usage is not None and usage_reason is None:
        usage_reason = "reported"
    if usage is None and usage_reason is None:
        usage_reason = "unspecified"
    return HarnessTurnFailure(
        "ACP reported a terminal native turn failure",
        category=category, usage=usage, usage_reason=usage_reason)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


#: The platform limit on a bound Unix socket path.
#:
#: ``sun_path`` is 104 bytes on macOS and 108 on Linux. The daemon binds its
#: control socket at ``<lane>/daemon/core.sock``, so a lane root whose full
#: socket path exceeds the limit cannot start a daemon at all. macOS's
#: per-user temporary directory is long enough on its own to break that, so
#: every lane is placed under a short root instead.
SUN_PATH_LIMIT = 96


def lane_root(name: str) -> Path:
    """Return a private lane root whose control socket path fits the platform.

    The lane lives under the user's home so the path stays short and contains
    no symlinked component: the daemon refuses a managed scratch path whose
    components are symlinks, and ``/var`` is a symlink on macOS.
    """
    root = Path.home() / ".codegg-harness-lanes" / name
    if len(str(root / "daemon" / "core.sock").encode()) >= SUN_PATH_LIMIT:
        root = Path("/tmp") / name
    return root


def private_dir(path: Path) -> Path:
    """Create ``path`` as a private directory the product will accept.

    The daemon's scratch allocator refuses a cache root that is group- or
    world-writable (``ensure_private_parent`` in ``src/scratch.rs``), and a
    directory created with the process umask is ``0777 & ~umask``. On a host
    whose umask grants group-write (``0002``) the lane's ``XDG_CACHE_HOME``
    would therefore be ``0775`` and the daemon would refuse it — a failure
    that depends on the operator's umask rather than on the code. The lane's
    directories are created private instead, so the qualification does not
    follow the umask.

    An existing directory is narrowed only when this user owns it; one owned
    by another user is left alone, so the product's refusal still stands.
    """
    path.mkdir(parents=True, exist_ok=True, mode=0o700)
    if hasattr(os, "getuid"):
        try:
            owned = path.lstat().st_uid == os.getuid()
        except OSError:
            owned = False
        if owned:
            os.chmod(path, 0o700)
    return path



@dataclass(frozen=True)
class SubjectSpec:
    lane_id: str
    binary: Path
    binary_sha256: str
    revision: str
    workspace: Path
    root: Path
    provider_request_limit: int | None = None

    @classmethod
    def create(cls, lane_id: str, binary: Path, workspace: Path, root: Path,
               revision_from: Path, *, provider_request_limit: int | None = None) -> "SubjectSpec":
        return cls(lane_id, binary, sha256_file(binary), _git_revision(revision_from),
                   workspace, root, provider_request_limit)

    def environment(self) -> dict[str, str]:
        home = self.root / "home"
        env = os.environ.copy()
        if self.provider_request_limit is not None:
            env["CODEGG_HARNESS_MAX_PROVIDER_REQUESTS"] = str(self.provider_request_limit)
        has_request_limit = bool(env.get("CODEGG_HARNESS_MAX_PROVIDER_REQUESTS"))
        if has_request_limit:
            env["CODEGG_HARNESS_PROVIDER_REQUEST_RECEIPT"] = str(
                self.root / "artifacts" / "provider-request-admissions.jsonl"
            )
        # Remove ambient CodeGG routing/config overrides before adding the
        # lane's private roots. Retain provider variables only when the caller
        # explicitly opts into a model-backed experiment (not used by smoke).
        for key in ("CODEGG_DAEMON_HOME", "CODEGG_DATA_HOME", "CODEGG_TUI_CONFIG", "CODEGG_CORE_ENDPOINT"):
            env.pop(key, None)
        for key in ("OPENAI_API_KEY", "ANTHROPIC_API_KEY", "GOOGLE_API_KEY", "OPENROUTER_API_KEY", "OPENCODE_ZEN_API_KEY", "MISTRAL_API_KEY", "GROQ_API_KEY", "DEEPINFRA_API_KEY", "CEREBRAS_API_KEY", "COHERE_API_KEY", "TOGETHERAI_API_KEY", "PERPLEXITY_API_KEY", "XAI_API_KEY", "VENICE_API_KEY", "MINIMAX_API_KEY", "OPENCODE_GO_API_KEY", "GENERALCOMPUTE_API_KEY"):
            env.pop(key, None)
        env.update({
            "HOME": str(home),
            "USERPROFILE": str(home),
            "XDG_CONFIG_HOME": str(self.root / "config"),
            "XDG_DATA_HOME": str(self.root / "xdg-data"),
            "XDG_CACHE_HOME": str(self.root / "cache"),
            "XDG_STATE_HOME": str(self.root / "state"),
            "XDG_RUNTIME_DIR": str(self.root / "runtime"),
            "CODEGG_DAEMON_HOME": str(self.root / "daemon"),
            "CODEGG_DATA_HOME": str(self.root / "data"),
            "CODEGG_TUI_CONFIG": str(self.root / "config" / "codegg" / "codegg.jsonc"),
            "CARGO_HOME": str(self.root / "cargo-home"),
            # The daemon uses a private HOME, but its managed Rust test jobs
            # still need rustup's installed toolchain metadata. Keep the
            # toolchain home explicit so cargo/rustc shims resolve without
            # exposing the user's Cargo registry or config.
            "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup")),
            "TMPDIR": str(self.root / "scratch"),
            "TMP": str(self.root / "scratch"),
            "TEMP": str(self.root / "scratch"),
            "RUST_LOG": (
                "error,codegg_providers::request_budget=info,"
                "codegg_providers::opencode_go=debug,codegg::agent::provider_turn=debug,"
                "codegg::agent::context_runtime=debug,codegg::agent::loop=debug"
                if has_request_limit else "error"
            ),
        })
        for key in ("config", "codegg", "daemon", "data", "home", "xdg-data", "cache", "state", "runtime", "scratch", "artifacts", "cargo-home"):
            private_dir(self.root / key)
        return env


class AcpClient:
    """Small bounded JSON-RPC v2 client for lifecycle-only ACP smoke tests."""

    def __init__(self, binary: Path, env: dict[str, str], cwd: Path, timeout: float,
                 unattended_profile: str | None = None, *, strace_path: Path | None = None,
                 syscall_trace_path: Path | None = None,
                 syscall_target_root: Path | None = None) -> None:
        self.timeout = timeout
        self._started_monotonic = time.monotonic()
        command = [str(binary), "acp"]
        if unattended_profile is not None:
            command.extend(["--approval-mode", "yolo", "--sandbox", unattended_profile])
        if (strace_path is None) != (syscall_trace_path is None):
            raise ValueError("strace executable and trace path must be supplied together")
        if strace_path is not None and syscall_trace_path is not None:
            command = [
                str(strace_path), "-f", "-qq", "-s", "4096", "-e",
                "trace=rename,renameat,renameat2,link,linkat,copy_file_range", "-o",
                str(syscall_trace_path), *command,
            ]
        self.process = subprocess.Popen(
            command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, cwd=cwd, env=env,
            start_new_session=(os.name == "posix"
                               and env.get("CODEGG_HARNESS_INHERIT_PROCESS_GROUP") != "1"),
        )
        assert self.process.stdin and self.process.stdout
        self._syscall_mount_probe = (
            _H006SyscallMountProbe(syscall_trace_path, syscall_target_root)
            if syscall_trace_path is not None and syscall_target_root is not None
            else None
        )
        if self._syscall_mount_probe is not None:
            self._syscall_mount_probe.start()
        self._selector = selectors.DefaultSelector()
        self._selector.register(self.process.stdout, selectors.EVENT_READ)
        self._stdout_buffer = bytearray()
        self._next_id = 1
        self._stdin_lock = __import__("threading").Lock()
        self.notifications: list[dict[str, Any]] = []
        self.frame_summaries: list[dict[str, Any]] = []
        self.notification_observer = None
        self.stderr_path = Path(env["CODEGG_DAEMON_HOME"]).parent / "acp.stderr"
        self._stderr_file = self.stderr_path.open("wb")
        self._stderr_file.write(b"")
        self._stderr_file.flush()
        self._stderr_thread = __import__("threading").Thread(target=self._capture_stderr, daemon=True)
        self._stderr_thread.start()

    def _capture_stderr(self) -> None:
        assert self.process.stderr
        tail = bytearray()
        while chunk := self.process.stderr.read(8192):
            tail.extend(chunk)
            if len(tail) > LOG_TAIL_BYTES:
                del tail[:-LOG_TAIL_BYTES]
        self._stderr_file.write(tail)
        self._stderr_file.close()

    def request(self, method: str, params: dict[str, Any], timeout: float | None = None) -> dict[str, Any]:
        assert self.process.stdin
        request_id = self._next_id
        self._next_id += 1
        frame = json.dumps({"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}, separators=(",", ":")).encode() + b"\n"
        if len(frame) > MAX_FRAME_BYTES:
            raise HarnessError("ACP request exceeds frame limit")
        with self._stdin_lock:
            self.process.stdin.write(frame)
            self.process.stdin.flush()
        deadline = time.monotonic() + (self.timeout if timeout is None else timeout)
        while True:
            newline = self._stdout_buffer.find(b"\n")
            while newline < 0:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise HarnessTimeout(f"ACP request timed out: {method}")
                if not self._selector.select(remaining):
                    raise HarnessTimeout(f"ACP request timed out: {method}")
                chunk = os.read(self.process.stdout.fileno(), 65536)  # type: ignore[union-attr]
                if not chunk:
                    raise HarnessError(f"ACP exited while waiting for {method} (status {self.process.poll()})")
                self._stdout_buffer.extend(chunk)
                if len(self._stdout_buffer) > MAX_FRAME_BYTES + 1 and b"\n" not in self._stdout_buffer:
                    raise HarnessError("ACP response exceeds frame limit")
                newline = self._stdout_buffer.find(b"\n")
            line = bytes(self._stdout_buffer[:newline])
            del self._stdout_buffer[:newline + 1]
            if len(line) > MAX_FRAME_BYTES:
                raise HarnessError("ACP response exceeds frame limit")
            try:
                value = json.loads(line)
            except (UnicodeDecodeError, json.JSONDecodeError) as error:
                raise HarnessError(f"ACP emitted invalid JSON-RPC: {error}") from error
            if value.get("id") != request_id:
                if "method" in value and "id" not in value:
                    self._absorb_frame(value)
                continue
            if "error" in value:
                error = value.get("error", {})
                if isinstance(error, dict) and error.get("code") == -32010:
                    raise decode_turn_failure(error.get("data"))
                raise HarnessError(f"ACP {method} failed: {value['error']}")
            self.frame_summaries.append({"response_id": value.get("id"), "method": method, "result_keys": sorted(value.get("result", {}).keys()) if isinstance(value.get("result"), dict) else []})
            return value.get("result", {})

    def _absorb_frame(self, value: dict[str, Any]) -> None:
        """Absorb one non-response JSON-RPC frame as a notification."""
        value["_received_elapsed_ms"] = int((time.monotonic() - self._started_monotonic) * 1000)
        self.notifications.append(value)
        if self.notification_observer is not None:
            self.notification_observer(value)
        params = value.get("params", {})
        update = params.get("update", {}) if isinstance(params, dict) else {}
        self.frame_summaries.append({"method": value.get("method"),
                                     "sessionUpdate": update.get("sessionUpdate") if isinstance(update, dict) else None})

    def drain(self, timeout: float = 1.0) -> int:
        """Read every notification that is already in flight, then stop.

        A tool call is reported by two notifications: the ``tool_call`` start
        and the ``tool_call_update`` finish. The ACP server can deliver the
        last of them *after* the ``session/prompt`` response, so counting the
        notification stream the moment the response arrives can miss the tail
        of the turn. A trial that counted fewer tool calls than the agent
        actually made read as a stalled turn, and the same trial could read
        differently on the next run — the count depended on how the two
        streams interleaved.

        The drain reads until the stream is quiet for a short idle window, so
        the counts describe the turn rather than the scheduling.
        """
        assert self.process.stdout
        deadline = time.monotonic() + timeout
        absorbed = 0
        while time.monotonic() < deadline:
            line = self._read_line(deadline)
            if line is None:
                break
            try:
                value = json.loads(line)
            except (UnicodeDecodeError, json.JSONDecodeError):
                continue
            if "method" in value and "id" not in value:
                self._absorb_frame(value)
                absorbed += 1
        return absorbed

    def _read_line(self, deadline: float) -> bytes | None:
        """Read one newline-terminated frame, or None when the stream is idle."""
        assert self.process.stdout
        while True:
            newline = self._stdout_buffer.find(b"\n")
            if newline >= 0:
                line = bytes(self._stdout_buffer[:newline])
                del self._stdout_buffer[:newline + 1]
                return line
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return None
            if not self._selector.select(min(remaining, 0.05)):
                # The stream went quiet: the turn is over as far as the
                # notification stream is concerned.
                return None
            chunk = os.read(self.process.stdout.fileno(), 65536)  # type: ignore[union-attr]
            if not chunk:
                return None
            self._stdout_buffer.extend(chunk)

    def notify(self, method: str, params: dict[str, Any]) -> None:
        assert self.process.stdin
        frame = json.dumps({"jsonrpc": "2.0", "method": method, "params": params}, separators=(",", ":")).encode() + b"\n"
        if len(frame) > MAX_FRAME_BYTES:
            raise HarnessError("ACP notification exceeds frame limit")
        with self._stdin_lock:
            self.process.stdin.write(frame)
            self.process.stdin.flush()

    def close(self) -> None:
        if self.process.poll() is None:
            try:
                self.request("shutdown", {}, timeout=min(self.timeout, 3.0))
            except HarnessError:
                pass
            if self.process.poll() is None:
                self.process.terminate()
                try:
                    self.process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    _signal_owned_group(self.process, signal.SIGKILL)
                    self.process.wait(timeout=2)
        if self._syscall_mount_probe is not None:
            self._syscall_mount_probe.close()
        self._selector.close()
        self._stderr_thread.join(timeout=1)
        # The child's pipes are file objects of this process: leaving them open
        # leaks a descriptor per trial and reports a ResourceWarning.
        for stream in (self.process.stdin, self.process.stdout, self.process.stderr):
            try:
                if stream is not None:
                    stream.close()
            except OSError:
                pass

    @property
    def syscall_path_mount_relationships(self) -> list[str]:
        if self._syscall_mount_probe is None:
            return []
        return self._syscall_mount_probe.relationships()

    @property
    def syscall_path_mount_filesystem_pairs(self) -> list[tuple[str, str]]:
        if self._syscall_mount_probe is None:
            return []
        return self._syscall_mount_probe.filesystem_pairs()

    @property
    def syscall_path_resolved_mount_relationships(self) -> list[str]:
        if self._syscall_mount_probe is None:
            return []
        return self._syscall_mount_probe.resolved_relationships()

    @property
    def syscall_path_resolved_mount_path_states(self) -> list[tuple[str, str]]:
        if self._syscall_mount_probe is None:
            return []
        return self._syscall_mount_probe.resolution_states()

    @property
    def syscall_path_mount_id_pairs(self) -> list[tuple[str, str]]:
        if self._syscall_mount_probe is None:
            return []
        return self._syscall_mount_probe.mount_id_pairs()

    @property
    def syscall_path_mount_device_pairs(self) -> list[tuple[str, str]]:
        if self._syscall_mount_probe is None:
            return []
        return self._syscall_mount_probe.mount_device_pairs()

    @property
    def syscall_path_mount_root_component_pairs(self) -> list[tuple[int, int]]:
        if self._syscall_mount_probe is None:
            return []
        return self._syscall_mount_probe.mount_root_component_pairs()

    @property
    def syscall_mount_table_state(self) -> str:
        if self._syscall_mount_probe is None:
            return "not_observed"
        return self._syscall_mount_probe.mount_table_state()

    @property
    def syscall_mount_table_entry_count(self) -> int:
        if self._syscall_mount_probe is None:
            return 0
        return self._syscall_mount_probe.mount_table_entry_count()

    @property
    def syscall_mount_table_root_filesystem(self) -> str:
        if self._syscall_mount_probe is None:
            return "absent"
        return self._syscall_mount_probe.mount_table_root_filesystem()

    @property
    def syscall_mount_table_temp_filesystem(self) -> str:
        if self._syscall_mount_probe is None:
            return "absent"
        return self._syscall_mount_probe.mount_table_temp_filesystem()


def _signal_owned_group(process: subprocess.Popen[bytes], sig: int) -> None:
    if process.poll() is not None:
        return
    if os.name == "posix":
        try:
            os.killpg(process.pid, sig)
        except ProcessLookupError:
            pass
    else:
        process.kill()


def _git_revision(workspace: Path) -> str:
    result = subprocess.run(["git", "-C", str(workspace), "rev-parse", "HEAD"], capture_output=True, text=True, timeout=5)
    return result.stdout.strip() if result.returncode == 0 else "unknown"


def _git_root(path: Path) -> Path | None:
    result = subprocess.run(["git", "-C", str(path), "rev-parse", "--show-toplevel"], capture_output=True, text=True, timeout=5)
    return Path(result.stdout.strip()).resolve() if result.returncode == 0 else None


def _run(binary: Path, args: list[str], env: dict[str, str], timeout: float) -> str:
    result = subprocess.run([str(binary), *args], env=env, capture_output=True, timeout=timeout, text=True)
    if result.returncode:
        tail = result.stderr[-LOG_TAIL_BYTES:]
        raise HarnessError(f"{args!r} failed with {result.returncode}: {tail}")
    return result.stdout


def _metadata(spec: SubjectSpec, timeout: float) -> dict[str, Any]:
    path = spec.root / "daemon" / "daemon.json"
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            value = json.loads(path.read_text())
            if isinstance(value, dict) and value.get("daemon_id") and value.get("generation"):
                return value
        except (FileNotFoundError, json.JSONDecodeError, OSError):
            pass
        time.sleep(0.05)
    raise HarnessError(f"lane {spec.lane_id} did not publish daemon identity metadata")


def _live_daemon_id(spec: SubjectSpec, timeout: float) -> str:
    status = _run(spec.binary, ["daemon", "status"], spec.environment(), timeout)
    match = re.search(r"^\s*Daemon ID:\s*(\S+)\s*$", status, re.MULTILINE)
    if not match:
        raise HarnessError(f"lane {spec.lane_id} status did not provide a live daemon ID")
    return match.group(1)


def _daemon_executable(pid: int) -> Path | None:
    if platform.system() == "Linux":
        try:
            return Path(f"/proc/{pid}/exe").resolve()
        except OSError:
            return None
    if platform.system() == "Darwin":
        result = subprocess.run(["ps", "-p", str(pid), "-o", "command="], capture_output=True, text=True, timeout=3)
        if result.returncode == 0:
            command = result.stdout.strip().split(maxsplit=1)[0]
            return Path(command).resolve()
    return None


def _daemon_command_line(pid: int) -> str | None:
    if platform.system() == "Linux":
        try:
            return Path(f"/proc/{pid}/cmdline").read_bytes().replace(b"\0", b" ").decode(errors="replace")
        except OSError:
            return None
    if platform.system() == "Darwin":
        result = subprocess.run(["ps", "-p", str(pid), "-o", "command="], capture_output=True, text=True, timeout=3)
        return result.stdout.strip() if result.returncode == 0 else None
    return None


def _owned_daemon_pids(spec: SubjectSpec) -> list[int]:
    expected_root = str((spec.root / "daemon").resolve())
    candidates: list[int] = []
    if platform.system() == "Linux":
        for entry in Path("/proc").iterdir():
            if not entry.name.isdigit():
                continue
            pid = int(entry.name)
            command = _daemon_command_line(pid)
            if command and expected_root in command and _daemon_executable(pid) == spec.binary.resolve():
                candidates.append(pid)
    elif platform.system() == "Darwin":
        result = subprocess.run(["ps", "-axo", "pid=,command="], capture_output=True, text=True, timeout=3)
        for line in result.stdout.splitlines() if result.returncode == 0 else []:
            pid_text, _, command = line.strip().partition(" ")
            if pid_text.isdigit() and expected_root in command and _daemon_executable(int(pid_text)) == spec.binary.resolve():
                candidates.append(int(pid_text))
    return candidates


def _terminate_verified_daemon(spec: SubjectSpec, pid: int) -> bool:
    expected_root = str((spec.root / "daemon").resolve())
    executable = _daemon_executable(pid)
    command = _daemon_command_line(pid)
    if executable != spec.binary.resolve() or not command or expected_root not in command:
        return False
    try:
        os.kill(pid, signal.SIGTERM)
    except ProcessLookupError:
        return True
    deadline = time.monotonic() + 3
    while time.monotonic() < deadline:
        if _daemon_executable(pid) != spec.binary.resolve():
            return True
        time.sleep(0.05)
    # Revalidate executable and lane-specific endpoint immediately before force.
    if _daemon_executable(pid) != spec.binary.resolve() or expected_root not in (_daemon_command_line(pid) or ""):
        return False
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    return True


def _assert_daemon_identity(spec: SubjectSpec, timeout: float, acp_pid: int | None = None) -> dict[str, Any]:
    metadata = _metadata(spec, timeout)
    live_id = _live_daemon_id(spec, timeout)
    if live_id != metadata["daemon_id"]:
        raise HarnessError(f"lane {spec.lane_id} live daemon ID disagrees with metadata")
    pid = int(metadata["pid"])
    process_binary = _daemon_executable(pid)
    if process_binary is None or process_binary != spec.binary.resolve():
        raise HarnessError(f"lane {spec.lane_id} cannot prove daemon PID {pid} runs the pinned binary")
    if sha256_file(spec.binary) != spec.binary_sha256:
        raise HarnessError(f"lane {spec.lane_id} candidate binary changed during trial")
    return {
        "lane_id": spec.lane_id,
        "daemon_id": live_id,
        "generation": metadata["generation"],
        "pid": pid,
        "acp_pid": acp_pid,
        "started_at": metadata.get("started_at"),
        "socket_path": metadata.get("socket_path"),
        "endpoint_uri": metadata.get("endpoint_uri"),
        "binary": str(spec.binary),
        "binary_sha256": spec.binary_sha256,
        "revision": spec.revision,
        "workspace_root": str(spec.workspace),
        "daemon_root": str(spec.root / "daemon"),
        "data_root": str(spec.root / "data" / "codegg"),
        "config_root": str(spec.root / "config" / "codegg"),
        "environment_fingerprint": hashlib.sha256(json.dumps({key: value for key, value in spec.environment().items() if key in {
            "CODEGG_DAEMON_HOME", "CODEGG_DATA_HOME", "CODEGG_TUI_CONFIG", "HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR", "TMPDIR", "CARGO_HOME", "RUSTUP_HOME"
        }}, sort_keys=True).encode()).hexdigest(),
    }


def _stop_daemon(spec: SubjectSpec, timeout: float) -> None:
    env = spec.environment()
    try:
        metadata = _metadata(spec, timeout)
    except (HarnessError, OSError):
        owned = _owned_daemon_pids(spec)
        if owned and all(_terminate_verified_daemon(spec, pid) for pid in owned):
            return
        raise HarnessError(f"lane {spec.lane_id} startup metadata was unavailable; refusing unverified cleanup")
    pid = int(metadata["pid"])
    try:
        live_id = _live_daemon_id(spec, timeout)
    except (HarnessError, subprocess.TimeoutExpired, OSError):
        if _terminate_verified_daemon(spec, pid):
            return
        raise HarnessError(f"refusing to stop lane {spec.lane_id}: live identity probe failed and verified fallback was unavailable")
    if live_id != metadata["daemon_id"]:
        raise HarnessError(f"refusing to stop lane {spec.lane_id}: live daemon identity changed")
    try:
        _run(spec.binary, ["daemon", "stop"], env, timeout)
    except (HarnessError, subprocess.TimeoutExpired, OSError):
        if _terminate_verified_daemon(spec, pid):
            return
        raise HarnessError(f"lane {spec.lane_id} daemon stop failed and verified fallback was unavailable")
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        current = _daemon_executable(int(metadata["pid"]))
        if current is None or current != spec.binary.resolve():
            return
        time.sleep(0.05)
    raise HarnessError(f"lane {spec.lane_id} daemon did not exit gracefully; no unverified signal sent")


def stop_lane_daemon(spec: SubjectSpec, timeout: float = 15.0) -> None:
    """Stop the lane's daemon and refuse to leave an unverified one behind.

    A lane that leaves its daemon running keeps a socket, a lock and a process
    alive after the trial ends. The stop is verified against the lane's own
    recorded identity, so the harness never signals a process it cannot prove
    it owns.
    """
    _stop_daemon(spec, timeout)


def run_smoke(binary: Path, subjects: int = 2, timeout: float = 20.0, output_dir: Path | None = None, unattended_profile: str | None = None) -> dict[str, Any]:
    if os.name != "posix" or platform.system() not in {"Linux", "Darwin"}:
        raise HarnessError("real multi-daemon smoke currently supports macOS and Linux only")
    if subjects < 2 or subjects > 8:
        raise HarnessError("subjects must be between 2 and 8")
    binary = binary.resolve()
    owned_temp: tempfile.TemporaryDirectory[str] | None = None
    if output_dir is None:
        owned_temp = tempfile.TemporaryDirectory(prefix="codegg-harness-lab-")
        experiment_root = Path(owned_temp.name)
    else:
        experiment_root = output_dir.expanduser().resolve()
        repository = _git_root(Path.cwd())
        if repository is not None and experiment_root.is_relative_to(repository):
            raise HarnessError("experiment output must be outside the candidate worktree")
        if experiment_root.exists() and any(experiment_root.iterdir()):
            raise HarnessError(f"output directory must be empty: {experiment_root}")
        private_dir(experiment_root)
    specs = []
    for index in range(subjects):
        workspace = (experiment_root / f"workspace-{index + 1}").resolve()
        workspace.mkdir(parents=True, exist_ok=False)
        specs.append(SubjectSpec.create(f"subject-{index + 1}", binary, workspace, experiment_root / f"lane-{index + 1}", Path.cwd()))
    clients: list[AcpClient] = []
    session_ids: list[str] = []
    identities: list[dict[str, Any]] = []
    policy_receipts: list[dict[str, Any]] = []
    default_daemon_before = _default_daemon_fingerprint(binary, timeout)
    try:
        for spec in specs:
            if (spec.root / "daemon" / "daemon.json").exists():
                raise HarnessError(f"lane root already contains daemon metadata: {spec.root}")
            client = AcpClient(binary, spec.environment(), spec.workspace, timeout, unattended_profile)
            clients.append(client)
            client.request("initialize", {"protocolVersion": 1, "clientInfo": {"name": "codegg-harness-lab", "version": "1"}})
        for spec, client in zip(specs, clients, strict=True):
            result = client.request("session/new", {"cwd": str(spec.workspace), "title": "harness-lab-isolation-smoke"})
            session_id = result.get("sessionId")
            if not isinstance(session_id, str) or not session_id:
                raise HarnessError(f"lane {spec.lane_id} ACP did not return a session ID")
            session_ids.append(session_id)
            if unattended_profile is not None:
                evidence = result.get("codeggPolicy")
                if not isinstance(evidence, dict):
                    raise HarnessError(f"lane {spec.lane_id} omitted the effective ACP policy receipt")
                requested = evidence.get("requested", {})
                effective = evidence.get("effective", {})
                if requested != {"approvalMode": "yolo", "sandbox": unattended_profile.replace("-", "_")}:
                    raise HarnessError(f"lane {spec.lane_id} policy receipt did not record the requested policy")
                if effective.get("approvalMode") != "yolo" or effective.get("sandbox") != unattended_profile.replace("-", "_"):
                    raise HarnessError(f"lane {spec.lane_id} daemon effective policy differs from the request")
                policy_receipts.append(evidence)
            identities.append(_assert_daemon_identity(spec, timeout, client.process.pid))
        for left, right in zip(identities, identities[1:]):
            if left["daemon_id"] == right["daemon_id"] or left["generation"] == right["generation"] or left["pid"] == right["pid"]:
                raise HarnessError("subject lanes attached to the same daemon identity")
            if left["data_root"] == right["data_root"] or left["config_root"] == right["config_root"]:
                raise HarnessError("subject lanes share mutable data or config roots")
        # A daemon stop in one lane must leave another lane's ACP client usable.
        _stop_daemon(specs[0], timeout)
        survivor = clients[1].request("session/new", {"cwd": str(specs[1].workspace), "title": "harness-lab-isolation-smoke"})
        survivor_id = survivor.get("sessionId")
        if not isinstance(survivor_id, str):
            raise HarnessError("surviving ACP lane failed after its peer stopped")
        session_ids[1] = survivor_id
        default_daemon_after = _default_daemon_fingerprint(binary, timeout)
        if default_daemon_before != default_daemon_after:
            raise HarnessError("default user daemon identity changed during the private-lane smoke")
        return {
            "ok": True,
            "experiment_id": str(uuid.uuid4()),
            "platform": platform.platform(),
            "subjects": identities,
            "sessions": session_ids,
            "stopped_lane": specs[0].lane_id,
            "surviving_lane": specs[1].lane_id,
            "mutable_path_inventory": ["daemon root", "SQLite data/catalog", "config/agents/credentials", "HOME", "XDG config/data/cache/state", "workspace fixture", "ACP stderr", "controller output"],
            "provider_calls": 0,
            "unattended_profile": unattended_profile,
            "policy_receipts": policy_receipts,
            "default_daemon_identity": default_daemon_before,
        }
    finally:
        for index, (spec, client) in enumerate(zip(specs, clients, strict=False)):
            if index < len(session_ids):
                try:
                    client.request("session/close", {"sessionId": session_ids[index]}, timeout=2)
                except HarnessError:
                    pass
            client.close()
            try:
                _stop_daemon(spec, min(timeout, 5))
            except (HarnessError, FileNotFoundError, OSError, subprocess.TimeoutExpired):
                pass
        orphaned = [spec.lane_id for spec in specs if _owned_daemon_pids(spec)]
        if orphaned:
            raise HarnessError(f"verified lane daemons remain after cleanup: {orphaned}")
        if owned_temp is not None:
            owned_temp.cleanup()


def _snapshot_is_bookkeeping(relative_path: Path) -> bool:
    """Product and build artifacts are not candidate source state."""
    parts = relative_path.parts
    # `.codegg` is product-owned wherever the job workdir is. H006 writes run
    # manifests under `job-check/.codegg`, not only at the workspace root.
    if ".codegg" in parts or (parts and parts[0] in {".cargo-target", "target"}):
        return True
    if parts[:2] in {("job-check", ".cargo-home"), ("job-check", ".cargo-target")}:
        return True
    return relative_path.as_posix() == "codegg_debug.log"


def _snapshot_paths(workspace: Path) -> list[Path]:
    """List files and symlinks, skipping directories removed during the walk."""
    found: list[Path] = []

    def walk(directory: Path) -> None:
        try:
            children = list(directory.iterdir())
        except FileNotFoundError:
            return
        for child in children:
            try:
                if child.is_symlink():
                    found.append(child)
                    continue
                if child.is_dir():
                    walk(child)
                    continue
            except FileNotFoundError:
                continue
            found.append(child)

    walk(workspace)
    found.sort()
    return found


def _workspace_snapshot_digest(workspace: Path) -> tuple[str, dict[str, str]]:
    """Hash a bounded private fixture tree without following symlinks.

    A path removed between the walk and the read is omitted. Live trials
    snapshot a tree a background job is still writing, including an atomic
    manifest replace.
    """
    entries: dict[str, str] = {}
    files = 0
    total_bytes = 0
    for path in _snapshot_paths(workspace):
        try:
            symlink = path.is_symlink()
            is_file = path.is_file()
        except FileNotFoundError:
            continue
        if symlink:
            raise HarnessError("fixture workspace contains an unexpected symlink")
        if not is_file:
            continue
        relative_path = path.relative_to(workspace)
        # Cargo output can exceed the snapshot cap without changing any file
        # the trial is measuring.
        if _snapshot_is_bookkeeping(relative_path):
            continue
        try:
            payload = path.read_bytes()
        except FileNotFoundError:
            continue
        files += 1
        if files > 10000:
            raise HarnessError("fixture workspace exceeds the revision file bound")
        relative = relative_path.as_posix()
        total_bytes += len(payload)
        if total_bytes > 64 * 1024 * 1024:
            raise HarnessError("fixture workspace exceeds the revision byte bound")
        entries[relative] = hashlib.sha256(payload).hexdigest()
    digest = hashlib.sha256(json.dumps(entries, sort_keys=True, separators=(",", ":")).encode())
    return digest.hexdigest(), entries


def _drain_tool_notifications(client: "AcpClient", provider: Any, timeout: float = 10.0) -> None:
    """Wait for ACP terminals that correspond to tool outputs the model received.

    The final provider request includes the full tool-result history. Use that
    count as the expected observation count, so a prompt response arriving
    before the asynchronous projection tail cannot turn missing terminals
    into a pass.
    """
    expected = max((len(item.get("called_tools", []))
                    for item in provider.request_summaries), default=0)
    if expected <= 0:
        client.drain(timeout=min(timeout, 0.5))
        return
    deadline = time.monotonic() + timeout
    while True:
        updates = [item.get("params", {}).get("update", {})
                   for item in client.notifications
                   if item.get("method") == "session/update"]
        starts = sum(item.get("sessionUpdate") == "tool_call" for item in updates)
        finishes = sum(item.get("sessionUpdate") == "tool_call_update" for item in updates)
        if starts >= expected and finishes >= expected:
            return
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return
        client.drain(timeout=min(0.25, remaining))


# A failed job's executor summary can carry command output, so the projection
# never keeps its text. What an observation-only assertion cannot do without
# is *which kind* of failure it was: "no running samples" is the same evidence
# for a refusal, an unresolvable helper, and a launch that failed, and those
# three have different owners. The classification below is a closed set, so
# nothing from the summary reaches the projection except one of these labels.
_JOB_FAILURE_CLASSES = (
    ("process-class job refused", "process_admission"),
    ("could not be resolved", "helper_unresolved"),
    ("sandbox failed", "sandbox_launch"),
    ("execution authorization", "authorization"),
    ("test runner error:", "test_runner_error"),
)
_TEST_REPORT_FAILURE_CLASSES = frozenset({
    "rust_test_failure", "rust_panic", "rust_compile_error", "rust_doctest_failure",
    "pytest_failure", "pytest_error", "pytest_collection_error", "nonzero_exit",
    "timeout_wall_clock", "timeout_no_output", "spawn_error", "unknown_failure",
})


def _job_failure_class(summary: Any) -> str | None:
    if not isinstance(summary, str):
        return None
    for marker, label in _JOB_FAILURE_CLASSES:
        if marker in summary:
            return label
    # Test reports carry a closed FailureClass vocabulary. Preserve only a
    # canonical label, never the executor summary or its command output.
    match = re.search(r"(?m)^Failure class:[ \t]*\r?\n([a-z_]+)[ \t]*$", summary)
    if match and match.group(1) in _TEST_REPORT_FAILURE_CLASSES:
        return f"test_{match.group(1)}"
    return None


def _project_job_observation(tool: str, action: Any, raw_output: Any) -> dict[str, Any] | None:
    """Project only bounded identity and lifecycle fields from native job output."""
    if tool not in {"test", "job"} or not isinstance(raw_output, str):
        return None
    machine_code = None
    failure_class = None
    if tool == "test":
        action = "submit"
        job_id_match = re.search(r"background test submitted as job ([A-Za-z0-9_-]+)", raw_output)
        job_id = job_id_match.group(1) if job_id_match else None
        status = None
    else:
        job_id = None
        status = None
        machine_code = None
        try:
            payload = json.loads(raw_output)
        except (TypeError, json.JSONDecodeError):
            payload = None
        if isinstance(payload, dict):
            candidate_id = payload.get("job_id")
            if isinstance(candidate_id, str) and re.fullmatch(r"[A-Za-z0-9_-]+", candidate_id):
                job_id = candidate_id
            candidate_status = payload.get("status")
            if isinstance(candidate_status, str):
                status = candidate_status.lower()
            # The typed terminal envelope is a closed vocabulary, so it is
            # lifecycle rather than free text. The executor's summary is not:
            # it can carry command output, so it stays out of the projection.
            candidate_code = payload.get("machine_code")
            if isinstance(candidate_code, str) and re.fullmatch(r"[A-Z][A-Z0-9_]{0,63}", candidate_code):
                machine_code = candidate_code
            if status == "failed":
                failure_class = _job_failure_class(payload.get("summary"))
        # The provider adapter can render structured tool results as text.
        # Accept its bounded JSON-like fields, but never preserve the raw text.
        if job_id is None:
            job_id_match = re.search(
                r"[\"']?job_id[\"']?\s*:\s*[\"']?([A-Za-z0-9_-]+)", raw_output)
            job_id = job_id_match.group(1) if job_id_match else None
        if status is None:
            status_match = re.search(
                r"[\"']?status[\"']?\s*:\s*[\"']?"
                r"(queued|running|completed|failed|cancelled|canceled|timed_out|expired|blocked)\b",
                raw_output, re.IGNORECASE)
            if status_match is None:
                status_match = re.search(
                    r"\bjob\s+(queued|running|completed|failed|cancelled|canceled|timed_out|expired|blocked)\b",
                    raw_output, re.IGNORECASE)
            status = status_match.group(1).lower() if status_match else None
    # The provider adapter can render a structured result as text, in which
    # case the JSON path above never ran. The failure class is derived from
    # whatever this observation actually carried, so it is set here for both.
    if status == "failed" and failure_class is None:
        failure_class = _job_failure_class(raw_output)
    allowed_statuses = {
        "queued", "running", "completed", "failed", "cancelled", "canceled",
        "timed_out", "expired", "blocked",
    }
    observation = {
        "action": action if action in {"submit", "status", "wait", "output", "cancel"} else "unknown",
        "job_id": job_id,
        "status": status if status in allowed_statuses else None,
    }
    if machine_code is not None:
        observation["machine_code"] = machine_code
    if failure_class is not None:
        observation["failure_class"] = failure_class
    return observation


def _bounded_managed_test_log_tail(tool_updates: list[dict[str, Any]], workspace: Path) -> str:
    root = workspace.resolve()
    for update in reversed(tool_updates):
        output = update.get("rawOutput")
        if not isinstance(output, str):
            continue
        for stream in ("stderr", "stdout"):
            marker = f"{stream}: [CWD]/"
            start = output.rfind(marker)
            if start < 0:
                continue
            relative = output[start + len(marker):].splitlines()[0].strip()
            path = (root / relative).resolve(strict=False)
            if path.is_relative_to(root) and path.is_file():
                try:
                    with path.open("rb") as log:
                        log.seek(0, os.SEEK_END)
                        size = log.tell()
                        log.seek(max(0, size - 16 * 1024), os.SEEK_SET)
                        tail = log.read(16 * 1024)
                    return tail.decode("utf-8", errors="replace")[-4096:]
                except OSError:
                    continue
    return ""


_H006_FAILURE_MARKERS = (
    ("no matching package named", "offline_dependency_unavailable"),
    ("failed to download", "offline_dependency_unavailable"),
    ("could not execute process", "toolchain_launch_failure"),
    ("no such file or directory", "missing_runtime_path"),
    ("permission denied", "filesystem_permission"),
    ("operation not permitted", "filesystem_permission"),
    ("read-only file system", "filesystem_permission"),
    ("failed to parse manifest", "manifest_invalid"),
    ("could not find `cargo.toml`", "manifest_missing"),
    ("could not compile", "compilation_failure"),
    ("error[e", "compilation_failure"),
    ("test result: failed", "test_failure"),
)
_H006_FAILURE_CLASSES = {
    "Passed": "passed",
    "RustTestFailure": "rust_test_failure",
    "RustPanic": "rust_panic",
    "RustCompileError": "rust_compile_error",
    "RustDoctestFailure": "rust_doctest_failure",
    "PytestFailure": "pytest_failure",
    "PytestError": "pytest_error",
    "PytestCollectionError": "pytest_collection_error",
    "NonzeroExit": "nonzero_exit",
    "TimeoutWallClock": "timeout_wall_clock",
    "TimeoutNoOutput": "timeout_no_output",
    "SpawnError": "spawn_error",
    "UnknownFailure": "unknown_failure",
}


def _h006_failure_log_category(text: str) -> str:
    bounded = text[-16 * 1024:].lower()
    for marker, category in _H006_FAILURE_MARKERS:
        if marker in bounded:
            return category
    return "unclassified"


_H006_CARGO_FIXTURE_PACKAGES = {
    "job-core": "core",
    "job-index": "index",
    "job-store": "store",
    "job-cli": "cli",
}
_H006_CARGO_TARGET_KINDS = {"lib", "bin", "test", "example", "bench", "custom-build"}
_H006_COMPILER_MESSAGE_KINDS = (
    ("invalid_compiler_argument", (
        "unknown option", "unrecognized option", "unknown codegen option",
        "unknown print request", "multiple input filenames", "unexpected argument",
    )),
    ("target_configuration", (
        "unknown target", "target specification", "unsupported target",
        "can't find crate for `std`", "can't find crate for `core`",
    )),
    ("toolchain_invocation", (
        "failed to run `rustc`", "could not execute process", "failed to spawn",
        "failed to execute",
    )),
    ("compiler_internal_failure", (
        "internal compiler error", "compiler unexpectedly panicked", "thread 'rustc' panicked",
    )),
    ("profile_configuration", (
        "panic=abort", "panic strategy", "test profile",
    )),
    ("filesystem_permission_denied", ("permission denied", "operation not permitted")),
    ("filesystem_missing_path", ("no such file or directory", "file not found")),
    ("filesystem_read_only", ("read-only file system",)),
    ("filesystem_open_failure", ("failed to open", "could not open")),
    ("filesystem_read_failure", ("failed to read", "could not read")),
    ("filesystem_write_failure", ("failed to write", "could not write")),
    ("filesystem_create_failure", ("failed to create", "could not create")),
    ("environment_configuration", (
        "environment variable", "not set", "not defined", "invalid environment",
    )),
    ("cargo_configuration", (
        "failed to load config", "failed to parse config", "could not find cargo.toml",
        "failed to find a package",
    )),
    ("resource_exhaustion", (
        "too many open files", "resource temporarily unavailable", "file name too long",
        "no space left on device", "out of memory", "cannot allocate memory",
    )),
)


_H006_OS_ERROR_KINDS = {
    1: "operation_not_permitted",
    2: "missing_path",
    5: "io_error",
    13: "permission_denied",
    20: "not_directory",
    24: "resource_exhausted",
    28: "no_space",
    30: "read_only_filesystem",
}
_H006_PATH_TOKEN = re.compile(
    r"(?<![\w.-])(?:[A-Za-z]:[\\/]|/|\.{1,2}[\\/]|[\w.-]+[\\/])"
    r"[^ \t\r\n:'\"`<>]+"
)


def _h006_write_error_context(message: str) -> str | None:
    lowered = message.lower()
    marker = next((marker for marker in ("failed to write", "could not write")
                   if marker in lowered), None)
    if marker is None:
        return None
    marker_end = lowered.index(marker) + len(marker)
    lines = message[marker_end:].splitlines()
    return lines[0] if lines else ""


#: Artifact kinds a Cargo write can land on, in match order. Cargo 1.100
#: compiles every target under `<target-dir>/debug/build/<pkg>/<META>/out/`,
#: so the `build` component of a path is that layout rather than a build
#: script. The kind says which artifact the write actually targeted.
_H006_WRITE_ERROR_ARTIFACT_KINDS = (
    (".rmeta", "rmeta"),
    (".rlib", "rlib"),
    (".timestamp", "timestamp"),
    (".json", "metadata_json"),
    (".o", "object"),
    (".d", "dep_info"),
)


def _h006_write_error_os_numbers(message: str) -> list[int]:
    """Return write-error `os error N` values outside the named vocabulary.

    [`_H006_OS_ERROR_KINDS`] is a closed map, so an errno outside it was
    previously dropped and left "a write failed" as the entire finding. The
    syscall number is structural — never file content — so an unrecognised
    value stays visible instead of being silently discarded.
    """
    if _h006_write_error_context(message) is None:
        return []
    numbers = {
        int(raw) for raw in re.findall(r"\bos error\s+(\d{1,3})\b", message, re.IGNORECASE)
    }
    return sorted(numbers - set(_H006_OS_ERROR_KINDS))[:4]


def _h006_write_error_artifact_kind(message: str, workspace: Path) -> str | None:
    """Classify the artifact a failed write targeted, by extension alone.

    Only the final path component's extension reaches the projection, so a
    random rustc suffix, a hash, or a user path never does.
    """
    path_context = _h006_write_error_context(message)
    if path_context is None:
        return None
    root = workspace.resolve()
    normalized_context = path_context.replace("\\", "/").lower()
    target_roots = (
        str(root / "job-check" / ".cargo-target").replace("\\", "/").lower(),
        "job-check/.cargo-target",
    )
    for target_root in target_roots:
        match = re.search(re.escape(target_root) + r"(?=$|[/\s:'\"`,])",
                          normalized_context)
        if match is None:
            continue
        # Cut the written path at the first delimiter so the trailing error
        # text ("... .rlib: invalid argument (os error 22)") is excluded.
        written = re.split(r"[:\s'\"`,()]", normalized_context[match.end():], maxsplit=1)[0]
        component = written.rstrip("/").rsplit("/", 1)[-1]
        for extension, kind in _H006_WRITE_ERROR_ARTIFACT_KINDS:
            if component.endswith(extension):
                return kind
        return "unclassified"
    return None


def _h006_write_error_path_role(message: str, workspace: Path) -> str | None:
    path_context = _h006_write_error_context(message)
    if path_context is None:
        return None
    root = workspace.resolve()
    role_roots = (
        ("cargo_home", root / "job-check" / ".cargo-home", "job-check/.cargo-home"),
        ("cargo_target_or_temp", root / "job-check" / ".cargo-target",
         "job-check/.cargo-target"),
        ("job_check", root / "job-check", "job-check"),
        ("workspace", root, None),
    )
    normalized_context = path_context.replace("\\", "/").lower()
    for role, path, relative in role_roots:
        candidates = [str(path).replace("\\", "/").lower()]
        if relative is not None:
            candidates.append(relative)
        if any(re.search(re.escape(candidate) + r"(?=$|[/\s:'\"`,])",
                         normalized_context) for candidate in candidates):
            return role
    return "unmapped_path" if _H006_PATH_TOKEN.search(path_context) else "path_not_reported"


def _h006_write_error_path_subrole(message: str, workspace: Path) -> str | None:
    path_context = _h006_write_error_context(message)
    if path_context is None:
        return None
    root = workspace.resolve()
    normalized_context = path_context.replace("\\", "/").lower()
    target_roots = (
        str(root / "job-check" / ".cargo-target").replace("\\", "/").lower(),
        "job-check/.cargo-target",
    )
    for target_root in target_roots:
        match = re.search(re.escape(target_root) + r"(?=$|[/\s:'\"`,])",
                          normalized_context)
        if match is None:
            continue
        suffix = normalized_context[match.end():]
        components = set(re.split(r"[/\\\s:'\"`,()]+", suffix))
        if "incremental" in components:
            return "cargo_incremental_state"
        if ".fingerprint" in components:
            return "cargo_fingerprint_state"
        if "deps" in components:
            return "cargo_dependency_artifact"
        if "build" in components:
            return "cargo_build_script_artifact"
        if components.intersection({"tmp", "temp", "temporary"}):
            return "cargo_temporary_file"
        if components.intersection({"debug", "release"}):
            return "cargo_target_output"
        return "cargo_target_other"
    return "unmapped_path" if _H006_PATH_TOKEN.search(path_context) else "path_not_reported"


_H006_COMPILER_ERROR_FAMILIES = (
    ("unresolved_name", ("cannot find", "not found in this scope")),
    ("unresolved_import", ("unresolved import", "unresolved module", "can't find crate")),
    ("type_mismatch", ("mismatched types",)),
    ("trait_bound", ("trait bound", "is not satisfied")),
    ("borrow_check", ("borrowed value", "cannot borrow", "does not live long enough")),
    ("linker_failure", ("linking with", "linker", "undefined reference", "ld: ")),
    ("cargo_compile_summary", ("could not compile", "failed to compile", "couldn't compile")),
    ("build_script_failure", ("failed to run custom build command", "custom build command failed")),
    ("dependency_resolution", ("failed to select a version", "no matching package named", "failed to download")),
    ("manifest_error", ("failed to parse manifest", "no targets specified in the manifest")),
    ("toolchain_failure", ("toolchain not installed", "no default toolchain", "could not execute process")),
    ("resource_exhausted", ("no space left on device", "out of memory", "cannot allocate memory")),
    ("syntax_error", (
        "unexpected token", "expected one of", "expected identifier", "unclosed delimiter",
        "unexpected end of file", "no rules expected",
    )),
    ("unstable_feature", ("is unstable", "unstable library feature")),
)


def _h006_compiler_diagnostics(
    text: str, workspace: Path | None = None
) -> dict[str, Any]:
    bounded = text[-16 * 1024:]
    error_codes = {
        code.upper() for code in re.findall(r"\berror\[(E\d{4})\]", bounded, re.IGNORECASE)
    }
    messages = []
    compiler_message_count = 0
    compiler_error_message_count = 0
    compiler_error_source_span_count = 0
    compiler_error_without_source_span_count = 0
    compiler_error_os_kinds: set[str] = set()
    compiler_error_origins: set[str] = set()
    compiler_error_message_kinds: set[str] = set()
    compiler_error_path_roles: set[str] = set()
    compiler_error_path_subroles: set[str] = set()
    compiler_error_artifact_kinds: set[str] = set()
    compiler_error_unmapped_os_numbers: set[int] = set()
    build_finished_count = 0
    lines = bounded.splitlines()
    sampled_lines = lines if len(lines) <= 256 else lines[:128] + lines[-128:]
    for line in sampled_lines:
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if not isinstance(event, dict):
            continue
        reason = event.get("reason")
        if reason == "build-finished":
            build_finished_count += 1
            continue
        if reason != "compiler-message":
            continue
        compiler_message_count += 1
        diagnostic = event.get("message")
        if not isinstance(diagnostic, dict) or diagnostic.get("level") != "error":
            continue
        compiler_error_message_count += 1
        raw_package_id = event.get("package_id")
        package_match = (re.search(r"#([A-Za-z0-9_-]+)@", raw_package_id)
                         if isinstance(raw_package_id, str) else None)
        package = (_H006_CARGO_FIXTURE_PACKAGES.get(package_match.group(1), "other")
                   if package_match else "other")
        target = event.get("target")
        raw_target_kinds = target.get("kind") if isinstance(target, dict) else None
        target_kinds = (raw_target_kinds if isinstance(raw_target_kinds, list) else [])
        target_kind = next((kind for kind in target_kinds
                            if isinstance(kind, str) and kind in _H006_CARGO_TARGET_KINDS),
                           "other")
        if package_match or target_kind != "other":
            compiler_error_origins.add(f"{package}:{target_kind}")
        message = diagnostic.get("message")
        if isinstance(message, str):
            messages.append(message)
        code = diagnostic.get("code")
        code = code.get("code") if isinstance(code, dict) else None
        if isinstance(code, str) and re.fullmatch(r"E\d{4}", code, re.IGNORECASE):
            error_codes.add(code.upper())
        spans = diagnostic.get("spans")
        if isinstance(spans, list) and spans:
            compiler_error_source_span_count += 1
        else:
            compiler_error_without_source_span_count += 1
        rendered = diagnostic.get("rendered")
        diagnostic_text = "\n".join(
            value for value in (message, rendered) if isinstance(value, str)
        )
        lowered_diagnostic_text = diagnostic_text.lower()
        compiler_error_message_kinds.update(
            kind for kind, markers in _H006_COMPILER_MESSAGE_KINDS
            if any(marker in lowered_diagnostic_text for marker in markers)
        )
        if workspace is not None:
            path_role = _h006_write_error_path_role(diagnostic_text, workspace)
            if path_role is not None:
                compiler_error_path_roles.add(path_role)
            path_subrole = _h006_write_error_path_subrole(diagnostic_text, workspace)
            if path_subrole is not None:
                compiler_error_path_subroles.add(path_subrole)
            artifact_kind = _h006_write_error_artifact_kind(diagnostic_text, workspace)
            if artifact_kind is not None:
                compiler_error_artifact_kinds.add(artifact_kind)
        compiler_error_unmapped_os_numbers.update(
            _h006_write_error_os_numbers(diagnostic_text))
        for raw_os_error in re.findall(r"\bos error\s+(\d{1,3})\b", diagnostic_text, re.IGNORECASE):
            os_error_kind = _H006_OS_ERROR_KINDS.get(int(raw_os_error))
            if os_error_kind:
                compiler_error_os_kinds.add(os_error_kind)
    lowered = (bounded + "\n" + "\n".join(messages)).lower()
    error_families = [
        family for family, markers in _H006_COMPILER_ERROR_FAMILIES
        if any(marker in lowered for marker in markers)
    ]
    return {
        "compiler_error_codes": sorted(error_codes)[:8],
        "compiler_error_families": error_families,
        "cargo_json_compiler_messages": min(compiler_message_count, 256),
        "cargo_json_error_messages": min(compiler_error_message_count, 256),
        "cargo_json_error_source_span_count": min(compiler_error_source_span_count, 256),
        "cargo_json_error_without_source_span_count": min(
            compiler_error_without_source_span_count, 256),
        "cargo_json_os_error_kinds": sorted(compiler_error_os_kinds),
        "cargo_json_error_origins": sorted(compiler_error_origins)[:8],
        "cargo_json_error_message_kinds": [
            kind for kind, _markers in _H006_COMPILER_MESSAGE_KINDS
            if kind in compiler_error_message_kinds
        ],
        "cargo_json_error_path_roles": sorted(compiler_error_path_roles),
        "cargo_json_error_path_subroles": sorted(compiler_error_path_subroles),
        "cargo_json_write_error_artifact_kinds": sorted(compiler_error_artifact_kinds),
        "cargo_json_write_error_os_numbers": sorted(compiler_error_unmapped_os_numbers)[:4],
        "cargo_json_build_finished_events": min(build_finished_count, 256),
    }


_H006_SYSCALL_TRACE_MAX_BYTES = 1024 * 1024
_H006_SYSCALL_TRACE_LINE = re.compile(
    r"^(?:(?P<pid>\d+|\[pid\s+\d+\])\s+)?"
    r"(?P<operation>rename|renameat|renameat2|link|linkat|copy_file_range)"
    r"\((?P<arguments>.*)\)\s+=\s+-1\s+EXDEV(?:\s|$)"
)
_H006_SYSCALL_TRACE_STRING = re.compile(r'"((?:\\.|[^"\\])*)"')


def _h006_syscall_path_role(path: str) -> str:
    lowered = path.replace("\\", "/").lower()
    if ".cargo-target" in lowered:
        return "cargo_target"
    if ".cargo-home" in lowered:
        return "cargo_home"
    if ("/scratch/" in lowered or lowered.endswith("/scratch")
            or "/codegg-run-" in lowered):
        return "scratch"
    if lowered.startswith("/tmp/") or lowered.startswith("/var/tmp/"):
        return "system_temp"
    return "other"


_H006_CARGO_TARGET_AREAS = {
    "deps": "deps",
    "build": "build",
    ".fingerprint": "fingerprint",
    "incremental": "incremental",
    "rmeta.tmp": "rmeta_temp",
    "tmp": "temporary",
    "temp": "temporary",
    "examples": "examples",
}


def _h006_syscall_path_subrole(path: str) -> str:
    """Return an allowlisted Cargo target subtree, never a path component."""
    components = path.replace("\\", "/").lower().split("/")
    target_indexes = [index for index, component in enumerate(components)
                      if component == ".cargo-target"]
    if not target_indexes:
        return _h006_syscall_path_role(path)

    tail = components[target_indexes[-1] + 1:]
    profile = tail[0] if tail and tail[0] in {"debug", "release"} else None
    area = next((_H006_CARGO_TARGET_AREAS[component]
                 for component in tail[1 if profile else 0:]
                 if component in _H006_CARGO_TARGET_AREAS), None)
    if profile and area:
        return f"cargo_target_{profile}_{area}"
    if profile:
        return f"cargo_target_{profile}_other"
    if area:
        return f"cargo_target_{area}"
    return "cargo_target_root"


def _h006_syscall_path_relationship(left: str, right: str) -> str:
    """Describe endpoint layout with fixed labels, never returning path text."""
    def absolute_components(path: str) -> tuple[str, ...] | None:
        normalized = path.replace("\\", "/").lower()
        if not normalized.startswith("/"):
            return None
        components = []
        for component in normalized.split("/"):
            if component in {"", "."}:
                continue
            if component == "..":
                if components and components[-1] != "..":
                    components.pop()
                else:
                    components.append(component)
            else:
                components.append(component)
        return tuple(components)

    left_parts = absolute_components(left)
    right_parts = absolute_components(right)
    if left_parts is None or right_parts is None:
        return "relative_unresolved"
    if left_parts == right_parts:
        return "same_path"
    if left_parts[:-1] == right_parts[:-1]:
        return "same_parent"
    if left_parts[:-1] == right_parts or right_parts[:-1] == left_parts:
        return "ancestor_descendant"

    def target_prefix(parts: tuple[str, ...]) -> tuple[str, ...] | None:
        try:
            index = parts.index(".cargo-target")
        except ValueError:
            return None
        return parts[:index + 1]

    left_root = target_prefix(left_parts)
    right_root = target_prefix(right_parts)
    if left_root is None or right_root is None or left_root != right_root:
        return "different_roots"
    left_tail = left_parts[len(left_root):]
    right_tail = right_parts[len(right_root):]
    left_profile = left_tail[0] if left_tail and left_tail[0] in {"debug", "release"} else None
    right_profile = right_tail[0] if right_tail and right_tail[0] in {"debug", "release"} else None
    if left_profile != right_profile:
        return "different_profiles_same_target_root"
    left_area = next((part for part in left_tail[1 if left_profile else 0:]
                      if part in _H006_CARGO_TARGET_AREAS), None)
    right_area = next((part for part in right_tail[1 if right_profile else 0:]
                       if part in _H006_CARGO_TARGET_AREAS), None)
    if left_area != right_area:
        return "different_areas_same_profile"
    return "different_paths_same_target_area"


_H006_MOUNTINFO_MAX_BYTES = 1024 * 1024


def _h006_decode_mountinfo_path(path: str) -> str:
    return re.sub(r"\\([0-7]{3})", lambda match: chr(int(match.group(1), 8)), path)


def _h006_filesystem_label(raw_type: str) -> str:
    filesystem = raw_type.lower()
    if filesystem in {"overlay", "overlayfs"}:
        return "overlay"
    if filesystem in {"ext4", "xfs", "btrfs", "tmpfs", "zfs", "f2fs"}:
        return filesystem
    if filesystem in {"nfs", "nfs4", "cifs", "smb3", "9p"}:
        return "network_fs"
    if filesystem in {"fuse", "fuseblk"} or filesystem.startswith("fuse."):
        return "fuse"
    return "other"


def _h006_mount_details_for_path(path: str, mountinfo: str) -> tuple[str, str] | None:
    normalized = os.path.normpath(path)
    if not normalized.startswith("/"):
        return None
    selected: tuple[int, str, str] | None = None
    for line in mountinfo.splitlines():
        mount_fields, separator, filesystem_fields = line.partition(" - ")
        fields = mount_fields.split()
        filesystem = filesystem_fields.split()
        if (not separator or len(fields) < 5 or not fields[0].isdigit()
                or not filesystem):
            continue
        mountpoint = os.path.normpath(_h006_decode_mountinfo_path(fields[4]))
        covered = (mountpoint == "/" or normalized == mountpoint
                   or normalized.startswith(mountpoint.rstrip("/") + "/"))
        if covered and (selected is None or len(mountpoint) > selected[0]):
            selected = (len(mountpoint), fields[0], _h006_filesystem_label(filesystem[0]))
    return (selected[1], selected[2]) if selected else None


def _h006_mount_id_for_path(path: str, mountinfo: str) -> str | None:
    details = _h006_mount_details_for_path(path, mountinfo)
    return details[0] if details else None


def _h006_path_mount_filesystem_pair_from_mountinfo(
    left: str, right: str, mountinfo: str,
) -> tuple[str, str] | None:
    left_details = _h006_mount_details_for_path(left, mountinfo)
    right_details = _h006_mount_details_for_path(right, mountinfo)
    if left_details is None or right_details is None:
        return None
    return left_details[1], right_details[1]


def _h006_path_mount_relationship_from_mountinfo(
    left: str, right: str, mountinfo: str,
) -> str:
    left_mount = _h006_mount_id_for_path(left, mountinfo)
    right_mount = _h006_mount_id_for_path(right, mountinfo)
    if left_mount is None or right_mount is None:
        return "mountpoint_unresolved"
    return "same_mount" if left_mount == right_mount else "different_mounts"


def _h006_mount_signature_for_path(
    path: str, mountinfo: str,
) -> tuple[str, str, int] | None:
    """The covering mount's id, device, and root depth for `path`.

    The mount is chosen by longest mountpoint prefix, so the answer survives a
    path a failed rename already removed. The mount root is reduced to its
    component count because the root is itself a path and must not reach the
    receipt.
    """
    normalized = os.path.normpath(path)
    if not normalized.startswith("/"):
        return None
    selected: tuple[int, str, str, int] | None = None
    for line in mountinfo.splitlines():
        mount_fields, separator, filesystem_fields = line.partition(" - ")
        fields = mount_fields.split()
        if (not separator or len(fields) < 5 or not fields[0].isdigit()
                or not filesystem_fields):
            continue
        mountpoint = os.path.normpath(_h006_decode_mountinfo_path(fields[4]))
        covered = (mountpoint == "/" or normalized == mountpoint
                   or normalized.startswith(mountpoint.rstrip("/") + "/"))
        if not covered:
            continue
        root_components = len([
            part for part in _h006_decode_mountinfo_path(fields[3]).split("/") if part
        ])
        if selected is None or len(mountpoint) > selected[0]:
            selected = (len(mountpoint), fields[0], fields[2], root_components)
    if selected is None:
        return None
    return selected[1], selected[2], selected[3]


def _h006_mount_identity_pairs(
    left: str, right: str, mountinfo: str,
) -> tuple[tuple[str, str] | None, tuple[str, str] | None, tuple[int, int] | None]:
    """Project both endpoints' mount identity as bounded, path-free pairs.

    Two bind mounts of one filesystem share a device and a mount root but not a
    mount id, so the id pair is what distinguishes "the same mount" from "the
    same filesystem". `rename` refuses to cross a mount even when the device
    matches, which is why a device-only comparison cannot see the boundary.
    """
    left_signature = _h006_mount_signature_for_path(left, mountinfo)
    right_signature = _h006_mount_signature_for_path(right, mountinfo)
    if left_signature is None or right_signature is None:
        return None, None, None
    return (
        (left_signature[0], right_signature[0]),
        (left_signature[1], right_signature[1]),
        (left_signature[2], right_signature[2]),
    )


def _h006_pid_mount_identity(
    pid: int, left: str, right: str,
) -> tuple[tuple[str, str] | None, tuple[str, str] | None, tuple[int, int] | None]:
    """Read the tracee's own mount table once and project both endpoints."""
    try:
        with (Path("/proc") / str(pid) / "mountinfo").open("rb") as source:
            payload = source.read(_H006_MOUNTINFO_MAX_BYTES + 1)
    except OSError:
        return None, None, None
    if len(payload) > _H006_MOUNTINFO_MAX_BYTES:
        return None, None, None
    return _h006_mount_identity_pairs(
        left, right, payload.decode("utf-8", errors="replace"))


_H006_PROC_STAT_MAX_BYTES = 4096


def _h006_process_identity(pid: int) -> tuple[int, int] | None:
    """(pid, start time) for a live process, or None when it cannot be pinned.

    `comm` may contain spaces and parentheses, so the fields are read after the
    last ')'. The start time is field 22; with the pid it names one process
    incarnation, which is what stops a recycled pid from answering for a tracee
    that has already exited.
    """
    try:
        with (Path("/proc") / str(pid) / "stat").open("rb") as source:
            payload = source.read(_H006_PROC_STAT_MAX_BYTES + 1)
    except OSError:
        return None
    if len(payload) > _H006_PROC_STAT_MAX_BYTES:
        return None
    tail = payload.decode("utf-8", errors="replace").rpartition(")")[2].split()
    if len(tail) < 20 or not tail[19].isdigit():
        return None
    return pid, int(tail[19])


def _h006_mount_table_evidence(mountinfo: str) -> tuple[str, int, str, str]:
    """Classify the mount table the probe read.

    Returns (state, entry count, root filesystem label, /tmp filesystem label).
    The protected mount view builds its child from a tmpfs root, so a root on
    any other filesystem means the run had no mount view and every mount
    attribution describes the host instead. Recording that state is what keeps
    a host measurement from being read as a view measurement.
    """
    root_filesystem = "absent"
    temp_filesystem = "absent"
    entries = 0
    for line in mountinfo.splitlines():
        mount_fields, separator, filesystem_fields = line.partition(" - ")
        fields = mount_fields.split()
        if (not separator or len(fields) < 5 or not fields[0].isdigit()
                or not filesystem_fields):
            continue
        entries += 1
        mountpoint = os.path.normpath(_h006_decode_mountinfo_path(fields[4]))
        label = _h006_filesystem_label(filesystem_fields.split()[0])
        if mountpoint == "/":
            root_filesystem = label
        elif mountpoint == "/tmp":
            temp_filesystem = label
    if entries == 0:
        return "mount_table_unavailable", 0, "absent", "absent"
    if root_filesystem == "tmpfs":
        return "sandboxed_view", entries, root_filesystem, temp_filesystem
    return "host_view", entries, root_filesystem, temp_filesystem


def _h006_mount_id_from_fdinfo(text: str) -> str | None:
    if len(text) > 4096:
        return None
    match = re.search(r"(?m)^mnt_id:\s*(\d+)\s*$", text)
    return match.group(1) if match else None


def _h006_mount_relationship_from_ids(
    left_mount: str | None, right_mount: str | None,
) -> str:
    if left_mount is None or right_mount is None:
        return "resolved_mount_unavailable"
    return "same_resolved_mount" if left_mount == right_mount else "different_resolved_mounts"


def _h006_fd_mount_id(fd: int) -> str | None:
    fdinfo_path = Path("/proc/self/fdinfo") / str(fd)
    try:
        with fdinfo_path.open("r", encoding="ascii", errors="replace") as source:
            return _h006_mount_id_from_fdinfo(source.read(4097))
    except OSError:
        return None


def _h006_pid_path_mount_id(
    pid: int, path: str, target_root: Path,
) -> tuple[str | None, str]:
    normalized = os.path.normpath(path)
    if (not path.startswith("/")
            or any(part in {".", ".."} for part in path.split("/"))):
        return None, "noncanonical_path"
    if not _h006_is_target_path(normalized, target_root):
        return None, "outside_target"
    required_flags = ("O_PATH", "O_CLOEXEC", "O_DIRECTORY", "O_NOFOLLOW")
    if (not all(hasattr(os, name) for name in required_flags)
            or os.open not in os.supports_dir_fd):
        return None, "path_open_unavailable"

    # Walk from the tracee's root with descriptor-relative, no-follow opens.
    # The final component is also no-follow, matching rename's treatment of a
    # symlink leaf; an intermediate symlink is refused instead of escaping the
    # lexical target-root boundary.
    root = Path("/proc") / str(pid) / "root"
    try:
        current_fd = os.open(
            root, os.O_PATH | os.O_DIRECTORY | os.O_CLOEXEC,
        )
    except (OSError, ValueError):
        return None, "process_root_unavailable"
    try:
        components = [part for part in normalized.split("/") if part]
        for index, component in enumerate(components):
            flags = os.O_PATH | os.O_CLOEXEC | os.O_NOFOLLOW
            if index < len(components) - 1:
                flags |= os.O_DIRECTORY
            try:
                next_fd = os.open(component, flags, dir_fd=current_fd)
            except FileNotFoundError:
                mount_id = _h006_fd_mount_id(current_fd)
                return mount_id, ("nearest_existing_parent" if mount_id
                                  else "mount_id_unavailable")
            except (NotADirectoryError, OSError, ValueError):
                return None, "path_open_unavailable"
            os.close(current_fd)
            current_fd = next_fd
        mount_id = _h006_fd_mount_id(current_fd)
        return mount_id, ("exact_path" if mount_id else "mount_id_unavailable")
    finally:
        os.close(current_fd)


def _h006_pid_mount_diagnostics(
    pid: int, left: str, right: str, target_root: Path,
) -> tuple[str, tuple[str, str] | None, str, tuple[str, str]]:
    try:
        with (Path("/proc") / str(pid) / "mountinfo").open("rb") as source:
            payload = source.read(_H006_MOUNTINFO_MAX_BYTES + 1)
    except FileNotFoundError:
        unavailable = ("process_root_unavailable", "process_root_unavailable")
        return "tracee_exited", None, "resolved_mount_unavailable", unavailable
    except OSError:
        unavailable = ("process_root_unavailable", "process_root_unavailable")
        return "mountinfo_unavailable", None, "resolved_mount_unavailable", unavailable
    if len(payload) > _H006_MOUNTINFO_MAX_BYTES:
        unavailable = ("process_root_unavailable", "process_root_unavailable")
        return "mountinfo_oversize", None, "resolved_mount_unavailable", unavailable
    mountinfo = payload.decode("utf-8", errors="replace")
    left_resolved, left_state = _h006_pid_path_mount_id(pid, left, target_root)
    right_resolved, right_state = _h006_pid_path_mount_id(pid, right, target_root)
    return (
        _h006_path_mount_relationship_from_mountinfo(left, right, mountinfo),
        _h006_path_mount_filesystem_pair_from_mountinfo(left, right, mountinfo),
        _h006_mount_relationship_from_ids(left_resolved, right_resolved),
        (left_state, right_state),
    )


def _h006_is_target_path(path: str, target_root: Path) -> bool:
    normalized = os.path.normpath(path)
    root = os.path.normpath(str(target_root))
    if not normalized.startswith("/") or not root.startswith("/"):
        return False
    return normalized == root or normalized.startswith(root.rstrip("/") + "/")


class _H006SyscallMountProbe:
    def __init__(self, trace_path: Path, target_root: Path) -> None:
        self.trace_path = trace_path
        self.target_root = target_root
        self._stop = threading.Event()
        self._offset = 0
        self._pending = b""
        self._relationships: set[str] = set()
        self._filesystem_pairs: set[tuple[str, str]] = set()
        self._resolved_relationships: set[str] = set()
        self._resolution_states: set[tuple[str, str]] = set()
        self._mount_id_pairs: set[tuple[str, str]] = set()
        self._mount_device_pairs: set[tuple[str, str]] = set()
        self._mount_root_component_pairs: set[tuple[int, int]] = set()
        self._table_states: set[str] = set()
        self._table_entry_count = 0
        self._table_root_filesystem = "absent"
        self._table_temp_filesystem = "absent"
        self._identity: tuple[int, int] | None = None
        self._thread = threading.Thread(target=self._run, daemon=True)

    def start(self) -> None:
        self._thread.start()

    def close(self) -> None:
        self._stop.set()
        if self._thread.is_alive():
            self._thread.join(timeout=1)

    def relationships(self) -> list[str]:
        return sorted(self._relationships)[:8]

    def filesystem_pairs(self) -> list[tuple[str, str]]:
        return sorted(self._filesystem_pairs)[:8]

    def resolved_relationships(self) -> list[str]:
        return sorted(self._resolved_relationships)[:8]

    def resolution_states(self) -> list[tuple[str, str]]:
        return sorted(self._resolution_states)[:8]

    def mount_id_pairs(self) -> list[tuple[str, str]]:
        return sorted(self._mount_id_pairs)[:8]

    def mount_device_pairs(self) -> list[tuple[str, str]]:
        return sorted(self._mount_device_pairs)[:8]

    def mount_root_component_pairs(self) -> list[tuple[int, int]]:
        return sorted(self._mount_root_component_pairs)[:8]

    def mount_table_state(self) -> str:
        if not self._table_states:
            return "not_observed"
        # A host table outranks a later tracee exit: it says the run had no
        # protected mount view at all, which no exit explains away.
        for preferred in ("host_view", "mount_table_unavailable", "sandboxed_view"):
            if preferred in self._table_states:
                return preferred
        return sorted(self._table_states)[0]

    def mount_table_entry_count(self) -> int:
        return self._table_entry_count

    def mount_table_root_filesystem(self) -> str:
        return self._table_root_filesystem

    def mount_table_temp_filesystem(self) -> str:
        return self._table_temp_filesystem

    def _record_mount_table(self, pid: int) -> None:
        try:
            with (Path("/proc") / str(pid) / "mountinfo").open("rb") as source:
                payload = source.read(_H006_MOUNTINFO_MAX_BYTES + 1)
        except OSError:
            self._table_states.add("mount_table_unavailable")
            return
        if len(payload) > _H006_MOUNTINFO_MAX_BYTES:
            self._table_states.add("mount_table_unavailable")
            return
        state, entries, root_filesystem, temp_filesystem = _h006_mount_table_evidence(
            payload.decode("utf-8", errors="replace"))
        self._table_states.add(state)
        self._table_entry_count = max(self._table_entry_count, entries)
        if state != "mount_table_unavailable":
            self._table_root_filesystem = root_filesystem
            self._table_temp_filesystem = temp_filesystem

    def _run(self) -> None:
        while not self._stop.is_set():
            self._scan()
            self._stop.wait(0.005)
        self._scan()

    def _scan(self) -> None:
        if len(self._relationships) >= 8:
            return
        try:
            size = self.trace_path.stat().st_size
            if size > _H006_SYSCALL_TRACE_MAX_BYTES:
                return
            remaining = _H006_SYSCALL_TRACE_MAX_BYTES - self._offset
            if remaining <= 0:
                return
            with self.trace_path.open("rb") as source:
                source.seek(self._offset)
                chunk = source.read(min(64 * 1024, remaining))
        except OSError:
            return
        if not chunk:
            return
        self._offset += len(chunk)
        lines = (self._pending + chunk).split(b"\n")
        self._pending = lines.pop()
        for raw_line in lines:
            line = raw_line.decode("utf-8", errors="replace")
            match = _H006_SYSCALL_TRACE_LINE.match(line)
            if match is None:
                continue
            paths = [
                _h006_decode_mountinfo_path(path)
                for path in _H006_SYSCALL_TRACE_STRING.findall(match.group("arguments"))[:2]
            ]
            if len(paths) < 2 or not all(
                _h006_is_target_path(path, self.target_root) for path in paths
            ):
                continue
            raw_pid = match.group("pid")
            digits = re.search(r"\d+", raw_pid or "")
            if digits is None:
                self._relationships.add("tracee_pid_unavailable")
                continue
            pid = int(digits.group())
            identity = _h006_process_identity(pid)
            if identity is None:
                # A tracee that has already exited cannot answer for its own
                # mount table, and a reused pid would answer as somebody else.
                if self._identity is None:
                    self._table_states.add("tracee_unavailable")
                continue
            if self._identity is None:
                self._identity = identity
            elif identity != self._identity:
                self._identity = None
                self._table_states.add("tracee_replaced")
                continue
            self._record_mount_table(pid)
            relationship, filesystems, resolved_relationship, resolution_states = (
                _h006_pid_mount_diagnostics(
                    pid, paths[0], paths[1], self.target_root)
            )
            self._relationships.add(relationship)
            self._resolved_relationships.add(resolved_relationship)
            self._resolution_states.add(resolution_states)
            if filesystems is not None:
                self._filesystem_pairs.add(filesystems)
            mount_ids, devices, root_components = _h006_pid_mount_identity(
                pid, paths[0], paths[1])
            if mount_ids is not None:
                self._mount_id_pairs.add(mount_ids)
            if devices is not None:
                self._mount_device_pairs.add(devices)
            if root_components is not None:
                self._mount_root_component_pairs.add(root_components)


def _h006_syscall_trace_diagnostics(
    trace_path: Path, path_mount_relationships: tuple[str, ...] | list[str] = (),
    path_mount_filesystem_pairs: tuple[tuple[str, str], ...] | list[tuple[str, str]] = (),
    path_resolved_mount_relationships: tuple[str, ...] | list[str] = (),
    path_resolved_mount_path_states: tuple[tuple[str, str], ...] | list[tuple[str, str]] = (),
    path_mount_id_pairs: tuple[tuple[str, str], ...] | list[tuple[str, str]] = (),
    path_mount_device_pairs: tuple[tuple[str, str], ...] | list[tuple[str, str]] = (),
    path_mount_root_component_pairs: (
        tuple[tuple[int, int], ...] | list[tuple[int, int]]
    ) = (),
    mount_table_state: str = "not_observed",
    mount_table_entry_count: int = 0,
    mount_table_root_filesystem: str = "absent",
    mount_table_temp_filesystem: str = "absent",
) -> dict[str, Any]:
    """Project failed file-move syscalls without retaining any raw path text."""
    empty = {
        "errno": None,
        "operations": [],
        "path_role_pairs": [],
        "path_subrole_pairs": [],
        "path_relationships": [],
        "path_mount_relationships": [],
        "path_mount_filesystem_pairs": [],
        "path_resolved_mount_relationships": [],
        "path_resolved_mount_path_states": [],
        "path_mount_id_pairs": [],
        "path_mount_device_pairs": [],
        "path_mount_root_component_pairs": [],
        "mount_table_state": "not_observed",
        "mount_table_entry_count": 0,
        "mount_table_root_filesystem": "absent",
        "mount_table_temp_filesystem": "absent",
        "artifact_kinds": [],
    }
    try:
        size = trace_path.stat().st_size
        if size == 0:
            return {"state": "empty", **empty}
        if size > _H006_SYSCALL_TRACE_MAX_BYTES:
            return {"state": "oversize", **empty}
        text = trace_path.read_text(encoding="utf-8", errors="replace")
    except FileNotFoundError:
        return {"state": "missing", **empty}
    except OSError:
        return {"state": "unreadable", **empty}

    operations: set[str] = set()
    path_role_pairs: set[tuple[str, str]] = set()
    path_subrole_pairs: set[tuple[str, str]] = set()
    path_relationships: set[str] = set()
    artifact_kinds: set[str] = set()
    for line in text.splitlines():
        match = _H006_SYSCALL_TRACE_LINE.match(line)
        if match is None:
            continue
        paths = _H006_SYSCALL_TRACE_STRING.findall(match.group("arguments"))
        roles = [_h006_syscall_path_role(path) for path in paths[:2]]
        subroles = [_h006_syscall_path_subrole(path) for path in paths[:2]]
        if roles:
            path_role_pairs.add((roles[0], roles[1] if len(roles) > 1 else "unavailable"))
            path_subrole_pairs.add((
                subroles[0], subroles[1] if len(subroles) > 1 else "unavailable"))
            relationship = (_h006_syscall_path_relationship(paths[0], paths[1])
                            if len(paths) > 1 else "unavailable")
            path_relationships.add(relationship)
        lowered_paths = [path.lower() for path in paths[:2]]
        for extension, kind in _H006_WRITE_ERROR_ARTIFACT_KINDS:
            if any(path.endswith(extension) for path in lowered_paths):
                artifact_kinds.add(kind)
        operations.add(match.group("operation"))

    return {
        "state": "exdev_observed" if operations else "no_exdev",
        **empty,
        "errno": "EXDEV" if operations else None,
        "operations": sorted(operations)[:8],
        "path_role_pairs": [list(pair) for pair in sorted(path_role_pairs)[:8]],
        "path_subrole_pairs": [list(pair) for pair in sorted(path_subrole_pairs)[:8]],
        "path_relationships": sorted(path_relationships)[:8],
        "path_mount_relationships": sorted(set(path_mount_relationships))[:8],
        "path_mount_filesystem_pairs": [
            list(pair) for pair in sorted(set(path_mount_filesystem_pairs))[:8]
        ],
        "path_resolved_mount_relationships": sorted(
            set(path_resolved_mount_relationships))[:8],
        "path_resolved_mount_path_states": [
            list(pair) for pair in sorted(set(path_resolved_mount_path_states))[:8]
        ],
        "path_mount_id_pairs": [
            list(pair) for pair in sorted(set(path_mount_id_pairs))[:8]
        ],
        "path_mount_device_pairs": [
            list(pair) for pair in sorted(set(path_mount_device_pairs))[:8]
        ],
        "path_mount_root_component_pairs": [
            list(pair) for pair in sorted(set(path_mount_root_component_pairs))[:8]
        ],
        "mount_table_state": mount_table_state,
        "mount_table_entry_count": min(max(int(mount_table_entry_count), 0), 1 << 20),
        "mount_table_root_filesystem": mount_table_root_filesystem,
        "mount_table_temp_filesystem": mount_table_temp_filesystem,
        "artifact_kinds": sorted(artifact_kinds)[:8],
    }


def _h006_cwd_scope(workspace: Path, raw_cwd: Any) -> str:
    if not isinstance(raw_cwd, str):
        return "unavailable"
    try:
        root = workspace.resolve()
        cwd = Path(raw_cwd).resolve(strict=False)
        job_check = (root / "job-check").resolve(strict=False)
    except (OSError, RuntimeError):
        return "unresolved"
    if cwd == job_check:
        return "job_check"
    if cwd.is_relative_to(job_check):
        return "job_check_subpath"
    if cwd == root:
        return "workspace_root"
    if cwd.is_relative_to(root):
        return "workspace_subpath"
    return "outside_workspace"


def _h006_managed_test_diagnostics(workspace: Path) -> list[dict[str, Any]]:
    root = workspace.resolve()
    report_root = root / "job-check" / ".codegg" / "test-runs"
    if not report_root.is_dir():
        return []
    diagnostics = []
    for report_path in sorted(report_root.glob("*/report.json"))[-4:]:
        try:
            if not report_path.resolve(strict=True).is_relative_to(root):
                continue
            if report_path.stat().st_size > 256 * 1024:
                continue
            report = json.loads(report_path.read_text(encoding="utf-8"))
        except (OSError, ValueError, RuntimeError):
            continue
        if not isinstance(report, dict):
            continue
        cwd_scope = _h006_cwd_scope(root, report.get("cwd"))
        status = report.get("status")
        status = status.lower() if isinstance(status, str) else "unknown"
        if status not in {"passed", "failed", "error", "timedout", "cancelled", "unknown"}:
            status = "unknown"
        raw_exit_code = report.get("exit_code")
        exit_code = (raw_exit_code if isinstance(raw_exit_code, int)
                     and not isinstance(raw_exit_code, bool)
                     and -255 <= raw_exit_code <= 255 else None)
        raw_duration = report.get("duration_ms")
        duration_ms = (raw_duration if isinstance(raw_duration, int)
                       and not isinstance(raw_duration, bool)
                       and 0 <= raw_duration <= 300_000 else None)
        raw_output_truncated = report.get("output_truncated")
        output_truncated = raw_output_truncated if isinstance(raw_output_truncated, bool) else None
        raw_failures = report.get("failures")
        failure_classes = sorted({
            _H006_FAILURE_CLASSES[failure_class]
            for failure in raw_failures if isinstance(failure, dict)
            if isinstance(failure_class := failure.get("failure_class"), str)
            and failure_class in _H006_FAILURE_CLASSES
        }) if isinstance(raw_failures, list) else []
        stdout_category = "unavailable"
        stderr_category = "unavailable"
        stdout_log_bytes: int | None = None
        stderr_log_bytes: int | None = None
        compiler_error_codes: set[str] = set()
        compiler_error_families: set[str] = set()
        cargo_json_os_error_kinds: set[str] = set()
        cargo_json_error_origins: set[str] = set()
        cargo_json_error_message_kinds: set[str] = set()
        cargo_json_error_path_roles: set[str] = set()
        cargo_json_error_path_subroles: set[str] = set()
        cargo_json_write_error_artifact_kinds: set[str] = set()
        cargo_json_write_error_os_numbers: set[int] = set()
        cargo_json_compiler_messages = 0
        cargo_json_error_messages = 0
        cargo_json_error_source_span_count = 0
        cargo_json_error_without_source_span_count = 0
        cargo_json_build_finished_events = 0
        for stream_name in ("stdout_log", "stderr_log"):
            raw_log_path = report.get(stream_name)
            if not isinstance(raw_log_path, str):
                continue
            try:
                log_path = Path(raw_log_path).resolve(strict=True)
                if not log_path.is_relative_to(root) or not log_path.is_file():
                    continue
                with log_path.open("rb") as log:
                    log.seek(0, os.SEEK_END)
                    size = log.tell()
                    if stream_name == "stdout_log":
                        stdout_log_bytes = min(size, 1_000_000)
                    else:
                        stderr_log_bytes = min(size, 1_000_000)
                    if size <= 16 * 1024:
                        log.seek(0)
                        sample = log.read(16 * 1024)
                    else:
                        log.seek(0)
                        head = log.read(8 * 1024)
                        log.seek(size - (8 * 1024 - 1), os.SEEK_SET)
                        sample = head + b"\n" + log.read(8 * 1024 - 1)
                log_text = sample.decode("utf-8", errors="replace")
                stream_category = _h006_failure_log_category(log_text)
                if stream_name == "stdout_log":
                    stdout_category = stream_category
                else:
                    stderr_category = stream_category
                stream_diagnostics = _h006_compiler_diagnostics(log_text, workspace=root)
                compiler_error_codes.update(stream_diagnostics["compiler_error_codes"])
                compiler_error_families.update(stream_diagnostics["compiler_error_families"])
                cargo_json_compiler_messages = min(
                    cargo_json_compiler_messages
                    + stream_diagnostics["cargo_json_compiler_messages"], 256)
                cargo_json_error_messages = min(
                    cargo_json_error_messages
                    + stream_diagnostics["cargo_json_error_messages"], 256)
                cargo_json_error_source_span_count = min(
                    cargo_json_error_source_span_count
                    + stream_diagnostics["cargo_json_error_source_span_count"], 256)
                cargo_json_error_without_source_span_count = min(
                    cargo_json_error_without_source_span_count
                    + stream_diagnostics["cargo_json_error_without_source_span_count"], 256)
                cargo_json_os_error_kinds.update(stream_diagnostics["cargo_json_os_error_kinds"])
                cargo_json_error_origins.update(stream_diagnostics["cargo_json_error_origins"])
                cargo_json_error_message_kinds.update(
                    stream_diagnostics["cargo_json_error_message_kinds"])
                cargo_json_error_path_roles.update(
                    stream_diagnostics["cargo_json_error_path_roles"])
                cargo_json_error_path_subroles.update(
                    stream_diagnostics["cargo_json_error_path_subroles"])
                cargo_json_write_error_artifact_kinds.update(
                    stream_diagnostics["cargo_json_write_error_artifact_kinds"])
                cargo_json_write_error_os_numbers.update(
                    stream_diagnostics["cargo_json_write_error_os_numbers"])
                cargo_json_build_finished_events = min(
                    cargo_json_build_finished_events
                    + stream_diagnostics["cargo_json_build_finished_events"], 256)
            except (OSError, RuntimeError):
                continue
        compiler_diagnostics = {
            "compiler_error_codes": sorted(compiler_error_codes)[:8],
            "compiler_error_families": [
                family for family, _markers in _H006_COMPILER_ERROR_FAMILIES
                if family in compiler_error_families
            ],
            "cargo_json_compiler_messages": cargo_json_compiler_messages,
            "cargo_json_error_messages": cargo_json_error_messages,
            "cargo_json_error_source_span_count": cargo_json_error_source_span_count,
            "cargo_json_error_without_source_span_count": cargo_json_error_without_source_span_count,
            "cargo_json_os_error_kinds": sorted(cargo_json_os_error_kinds),
            "cargo_json_error_origins": sorted(cargo_json_error_origins)[:8],
            "cargo_json_error_message_kinds": [
                kind for kind, _markers in _H006_COMPILER_MESSAGE_KINDS
                if kind in cargo_json_error_message_kinds
            ],
            "cargo_json_error_path_roles": sorted(cargo_json_error_path_roles),
            "cargo_json_error_path_subroles": sorted(cargo_json_error_path_subroles),
            "cargo_json_write_error_artifact_kinds": sorted(cargo_json_write_error_artifact_kinds),
            "cargo_json_write_error_os_numbers": sorted(cargo_json_write_error_os_numbers)[:4],
            "cargo_json_build_finished_events": cargo_json_build_finished_events,
        }
        diagnostics.append({
            "status": status,
            "exit_code": exit_code,
            "duration_ms": duration_ms,
            "cwd_scope": cwd_scope,
            "output_truncated": output_truncated,
            "stdout_log_bytes": stdout_log_bytes,
            "stderr_log_bytes": stderr_log_bytes,
            "failure_classes": failure_classes,
            "stdout_category": stdout_category,
            "stderr_category": stderr_category,
            **compiler_diagnostics,
        })
    return diagnostics


def run_tool_trial(binary: Path, profile: str, timeout: float = 45.0, deny_bash: bool = False,
                   ledger_root: Path | None = None, candidate: str = "current",
                   task_id: str = "safe-bash-write", group_id: str = "native-tool-smoke",
                   repeat: int = 0, suite_sha256: str | None = None,
                   case_sha256: str | None = None, content: str = "harness-lab-tool-ok",
                   expected_text: str | None = "harness-lab-tool-ok",
                   tool_sequence: list[dict[str, Any]] | None = None,
                   initial_files: dict[str, str] | None = None,
                   expected_file: str = "tool-receipt.txt",
                   expected_exists: bool | None = None, cancel_task: bool = False,
                   expected_terminal: str = "passed", timeout_task: bool = False,
                   context_text: str | None = None, expected_tool_failures: int = 0,
                   fail_after_tools: bool = False, fault_kind: str = "transport",
                   agent_steps: int | None = None,
                   workspace_snapshot: Path | None = None,
                   external_verifier: Path | None = None,
                   rustc_executable: Path | None = None,
                   source_root: Path | None = None,
                   cargo_home_under_test_workdir: bool = False,
                   causal_trace_output: Path | None = None,
                   trace_h006_syscalls: bool = False) -> dict[str, Any]:
    """Run one native ACP turn against a local deterministic OpenAI wire fixture."""
    from .provider_fixture import FixtureProvider
    import shlex
    if profile not in {"full-host", "workspace-write"}:
        raise HarnessError("profile must be full-host or workspace-write")
    if trace_h006_syscalls and task_id != "h006-real-job-observation":
        raise HarnessError("syscall tracing is reserved for the H006 diagnostic trial")
    trial_started = time.monotonic()
    binary = binary.resolve()
    with tempfile.TemporaryDirectory(prefix="codegg-harness-tool-") as trace_temp:
        trace_state = "not_requested"
        strace_executable = None
        syscall_trace_path = None
        if trace_h006_syscalls:
            if platform.system().lower() != "linux":
                trace_state = "unsupported_platform"
            else:
                strace_executable = shutil.which("strace")
                if strace_executable is None:
                    trace_state = "strace_unavailable"
                else:
                    trace_state = "pending"
                    syscall_trace_path = Path(trace_temp) / "h006-syscalls.trace"
        root = private_dir(lane_root("tool-" + uuid.uuid4().hex[:8]))
        lane_tracker = os.environ.get("CODEGG_HARNESS_S010_PRIVATE_LANE_TRACKER")
        if lane_tracker:
            tracker_path = Path(lane_tracker).expanduser().resolve()
            tracker_path.parent.mkdir(parents=True, exist_ok=True)
            with tracker_path.open("a", encoding="utf-8") as tracker:
                tracker.write(str(root) + "\n")
                tracker.flush()
                os.fsync(tracker.fileno())
        workspace = root / "workspace"
        workspace.mkdir()
        target = (workspace / expected_file).resolve(strict=False)
        if not target.is_relative_to(workspace.resolve()):
            raise HarnessError("fixture verifier path escapes its private workspace")
        fixture_files = dict(initial_files or {})
        fixture_files.setdefault(
            ".codegg/agents/build.toml",
            "[agent]\nname = \"build\"\nrole = \"executor\"\n"
            "capability = \"full\"\ndescription = \"Default session agent\"\n"
            "mode = \"Primary\"\nselectable = true\nsubagent = false\ndefault = true\n\n"
            "[agent.permissions]\ntask = \"allow\"\n",
        )
        for relative, value in fixture_files.items():
            path = (workspace / relative).resolve(strict=False)
            if not path.is_relative_to(workspace.resolve()) or not isinstance(value, str) or len(value.encode()) > 65536:
                raise HarnessError("fixture initial file path or content is invalid")
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(value, encoding="utf-8")
        if workspace_snapshot is not None:
            snapshot = workspace_snapshot.resolve(strict=True)
            for source in snapshot.rglob("*"):
                relative = source.relative_to(snapshot)
                if relative.parts and relative.parts[0] == "verifier":
                    continue
                if source.is_symlink():
                    raise HarnessError("immutable fixture snapshot contains a symlink")
                destination = workspace / relative
                if source.is_dir():
                    destination.mkdir(parents=True, exist_ok=True)
                elif source.is_file():
                    destination.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(source, destination)
        build_agent_fixture = workspace / ".codegg" / "agents" / "build.toml"
        build_agent_fixture.parent.mkdir(parents=True, exist_ok=True)
        build_agent_fixture.write_text(
            fixture_files[".codegg/agents/build.toml"], encoding="utf-8")
        if tool_sequence is None:
            tool_name = "bash" if deny_bash else "write"
            arguments = {"command": f"printf {shlex.quote(content)} > {shlex.quote(str(target))}"} if deny_bash else {"path": expected_file, "content": content}
            tool_sequence = [{"name": tool_name, "arguments": arguments}]
        if not isinstance(tool_sequence, list) or not 1 <= len(tool_sequence) <= 24:
            raise HarnessError("fixture tool sequence must contain 1-24 calls")
        workspace_revision_before, workspace_files_before = _workspace_snapshot_digest(workspace)
        def bind_workspace(value: Any) -> Any:
            if isinstance(value, str):
                return value.replace("{workspace}", str(workspace))
            if isinstance(value, list):
                return [bind_workspace(item) for item in value]
            if isinstance(value, dict):
                return {key: bind_workspace(item) for key, item in value.items()}
            return value
        tool_sequence = bind_workspace(tool_sequence)
        s010_crash_marker = os.environ.get("CODEGG_HARNESS_S010_NATIVE_TRIAL_MARKER")
        provider = FixtureProvider(tool_sequence,
                                   stall_after_tools=(cancel_task or timeout_task
                                                      or bool(s010_crash_marker)),
                                   require_context_text=context_text,
                                   fail_after_tools=fail_after_tools,
                                   fault_kind=fault_kind).start()
        spec = SubjectSpec.create("tool-trial", binary, workspace, root,
                                  source_root or Path.cwd())
        env = spec.environment()
        if rustc_executable is not None:
            rustc_path = rustc_executable.resolve(strict=True)
            if not rustc_path.is_file():
                raise HarnessError("configured rustc executable is not a regular file")
            env["RUSTC"] = str(rustc_path)
        cargo_target_root = workspace
        if cargo_home_under_test_workdir:
            # Keep Cargo's writable home and target artifacts inside the
            # accepted job-check grant. HOME remains the harness-private root
            # so sensitive home-path denies stay outside the workspace grant.
            test_workdir = workspace / "job-check"
            if not test_workdir.is_dir():
                raise HarnessError("test-workdir Cargo state requires the job-check fixture")
            cargo_target_root = test_workdir
            cargo_home = private_dir(test_workdir / ".cargo-home")
            env["CARGO_HOME"] = str(cargo_home)
        cargo_target_dir = private_dir(cargo_target_root / ".cargo-target")
        env["CARGO_TARGET_DIR"] = str(cargo_target_dir)
        config = {
            "provider": {"openai": {
                "api_key": "local-fixture-only",
                "base_url": provider.base_url,
                "models": {"harness-fixture": {"name": "Harness Fixture"}},
            }},
            "permission": {"bash": "deny" if deny_bash else "ask", "bash_ask_patterns": ["*"]},
            "agent": {"build": {"permission": {"write": "ask"}}},
        }
        if agent_steps is not None:
            # The hard turn budget, made reachable inside one scripted trial.
            # ADR-0040 Option B bounds a repeated cycle with the run/turn
            # limits, not with a recovery stall, so a trial that must observe
            # that bound has to set it explicitly.
            if isinstance(agent_steps, bool) or not isinstance(agent_steps, int) or agent_steps < 1:
                raise HarnessError("agent step budget must be a positive integer")
            config["agent"]["build"]["steps"] = int(agent_steps)
        config_path = Path(env["CODEGG_TUI_CONFIG"])
        config_path.parent.mkdir(parents=True, exist_ok=True)
        config_path.write_text(json.dumps(config), encoding="utf-8")
        client = AcpClient(
            binary, env, workspace, timeout, profile,
            strace_path=Path(strace_executable) if strace_executable else None,
            syscall_trace_path=syscall_trace_path,
            syscall_target_root=(Path(env["CARGO_TARGET_DIR"])
                                 if syscall_trace_path is not None else None),
        )
        from . import causal_trace
        causal_recorder = causal_trace.Recorder(
            root / "artifacts" / "causal-trace.jsonl", run_id=uuid.uuid4().hex,
            case_id=task_id, source_sha256=spec.revision,
            binary_sha256=spec.binary_sha256)
        completed_call_revisions: dict[str, str | None] = {}

        def observe_tool_completion(notification: dict[str, Any]) -> None:
            causal_recorder.observe(notification)
            params = notification.get("params", {})
            update = params.get("update", {}) if isinstance(params, dict) else {}
            if isinstance(update, dict) and update.get("sessionUpdate") == "tool_call_update":
                call_id = update.get("toolCallId")
                if isinstance(call_id, str):
                    revision, _ = _workspace_snapshot_digest(workspace)
                    completed_call_revisions[call_id] = revision

        client.notification_observer = observe_tool_completion
        session_id = None
        h006_trial_result: dict[str, Any] | None = None
        try:
            client.request("initialize", {"protocolVersion": 1, "clientInfo": {"name": "codegg-harness-lab", "version": "1"}})
            opened = client.request("session/new", {"cwd": str(workspace), "title": "harness-lab-native-tool-fixture"})
            session_id = opened.get("sessionId")
            if not isinstance(session_id, str):
                raise HarnessError("ACP fixture did not create a session")
            causal_recorder.bind_daemon_generation(_metadata(spec, timeout).get("generation"))
            receipt = opened.get("codeggPolicy")
            if not isinstance(receipt, dict) or receipt.get("effective", {}).get("sandbox") != profile.replace("-", "_"):
                raise HarnessError("native fixture policy receipt did not match the requested profile")
            prompt_params = {
                "sessionId": session_id,
                "model": "openai/harness-fixture",
                "codeggAgent": "build",
                "prompt": [{"type": "text", "text": f"Complete this deterministic local task using the supplied tool sequence: {task_id}."}],
            }
            if s010_crash_marker:
                prompt_result: dict[str, Any] = {}
                prompt_error: list[BaseException] = []

                def submit_crash_trial_prompt() -> None:
                    try:
                        prompt_result.update(client.request(
                            "session/prompt", prompt_params, timeout=timeout))
                    except BaseException as error:
                        prompt_error.append(error)

                prompt_thread = __import__("threading").Thread(
                    target=submit_crash_trial_prompt, daemon=True)
                prompt_thread.start()
                if not provider.stalled.wait(min(timeout, 15)):
                    raise HarnessError(
                        "S010 native trial did not reach the post-tool ACP response gate")
                marker = Path(s010_crash_marker).expanduser().resolve()
                marker.parent.mkdir(parents=True, exist_ok=True)
                marker_payload = json.dumps({
                    "state": "native_tool_completed_provider_response_active",
                    "controller_pid": os.getpid(),
                    "acp_pid": client.process.pid,
                    "provider_calls": provider.calls,
                    "tool_calls": provider.emitted_calls,
                    "completed_tool_terminals": [
                        {"tool_call_id": update.get("toolCallId"),
                         "status": update.get("status")}
                        for notification in client.notifications
                        for update in [notification.get("params", {}).get("update", {})]
                        if isinstance(update, dict)
                        and update.get("sessionUpdate") == "tool_call_update"
                    ],
                    "private_lane_root": str(root),
                }, sort_keys=True) + "\n"
                temporary_marker = marker.with_name(marker.name + ".tmp")
                with temporary_marker.open("x", encoding="utf-8") as output:
                    output.write(marker_payload)
                    output.flush()
                    os.fsync(output.fileno())
                os.replace(temporary_marker, marker)
                # The S010 controller observes the durable marker and sends
                # SIGKILL to its isolated process group. Reaching this wait
                # proves a real native ACP turn executed the tool and remains
                # live while the local fixture holds its next response.
                prompt_thread.join(timeout=timeout)
                if prompt_thread.is_alive():
                    raise HarnessError("S010 crash gate outlived its bounded ACP prompt")
                if prompt_error:
                    raise HarnessError(
                        "S010 crash-gated ACP prompt ended before the controller signal")
                result = prompt_result
            elif cancel_task:
                prompt_result: dict[str, Any] = {}
                prompt_error: list[BaseException] = []
                def submit_prompt() -> None:
                    try:
                        prompt_result.update(client.request("session/prompt", prompt_params, timeout=timeout))
                    except BaseException as error:
                        prompt_error.append(error)
                prompt_thread = __import__("threading").Thread(target=submit_prompt, daemon=True)
                prompt_thread.start()
                if not provider.stalled.wait(min(timeout, 15)):
                    raise HarnessError("provider fixture did not reach the cancellation gate")
                client.notify("session/cancel", {"sessionId": session_id})
                provider.release_stall.set()
                prompt_thread.join(timeout=min(timeout, 15))
                if prompt_thread.is_alive():
                    raise HarnessError("ACP prompt did not stop after session/cancel")
                if prompt_error:
                    if isinstance(prompt_error[0], HarnessTurnFailure):
                        result = {"stopReason": "cancelled", "turnError": type(prompt_error[0]).__name__}
                    else:
                        raise HarnessError(f"ACP cancellation response failed: {type(prompt_error[0]).__name__}")
                else:
                    result = prompt_result
            else:
                result = client.request("session/prompt", prompt_params, timeout=timeout)
            # The tool notifications that close the turn can arrive after the
            # prompt response. Wait for terminals corresponding to the tool
            # outputs already present in the fixture provider's final history.
            _drain_tool_notifications(client, provider, timeout=min(10.0, timeout / 6))
            updates = [item for item in client.notifications if item.get("method") == "session/update"]
            tool_updates = [
                {**item.get("params", {}).get("update", {}),
                 "_received_elapsed_ms": item.get("_received_elapsed_ms")}
                for item in updates
            ]
            event_gap_count = sum(item.get("sessionUpdate") == "codegg_event_gap"
                                  for item in tool_updates)
            if event_gap_count:
                raise HarnessError("ACP event gap makes the deterministic tool trial unmeasured")
            starts = [item for item in tool_updates if item.get("sessionUpdate") == "tool_call"]
            finishes = [item for item in tool_updates if item.get("sessionUpdate") == "tool_call_update"]
            expected_observed_tools = max((len(item.get("called_tools", []))
                                           for item in provider.request_summaries), default=0)
            if len(starts) < expected_observed_tools or len(finishes) < expected_observed_tools:
                raise HarnessError(
                    "ACP tool observation is incomplete; classify this span as unknown/unmeasured"
                )
            outcomes = [{"status": item.get("status"), "raw_output_bytes": len(str(item.get("rawOutput", "")).encode())}
                        for item in finishes]
            workspace_revision_after, workspace_files_after = _workspace_snapshot_digest(workspace)
            changed_workspace_paths = sorted(
                path for path in set(workspace_files_before) | set(workspace_files_after)
                if workspace_files_before.get(path) != workspace_files_after.get(path))
            starts_by_id = {}
            for item in tool_updates:
                if item.get("sessionUpdate") == "tool_call":
                    starts_by_id[item.get("toolCallId")] = item
            observed_tool_calls = []
            for item in finishes:
                start = starts_by_id.get(item.get("toolCallId"), {})
                call = {
                    "tool": start.get("title", "unknown"),
                    "arguments_sha256": start.get("codeggArgumentsSha256"),
                    "status": item.get("status") if item.get("status") in {"completed", "failed"} else "unknown",
                    "state_revision": completed_call_revisions.get(item.get("toolCallId")),
                    "started_elapsed_ms": start.get("_received_elapsed_ms"),
                    "finished_elapsed_ms": item.get("_received_elapsed_ms"),
                }
                job = _project_job_observation(
                    str(call["tool"]), start.get("codeggAction"), item.get("rawOutput"))
                if job is not None:
                    call["job"] = job
                observed_tool_calls.append(call)
            raw_usage = result.get("codeggUsage")
            usage = ({"turn_id": raw_usage.get("turnId"),
                      "input_tokens": raw_usage.get("inputTokens"),
                      "output_tokens": raw_usage.get("outputTokens"),
                      "cached_tokens": raw_usage.get("cachedTokens"),
                      "reasoning_tokens": raw_usage.get("reasoningTokens")}
                     if isinstance(raw_usage, dict) else None)
            failures = sum(item.get("status") == "failed" for item in finishes)
            if any(item.get("method") == "session/request_permission" for item in client.notifications):
                raise HarnessError("ACP emitted an interactive permission request during unattended trial")
            observed_exists = target.is_file()
            expected_exists = (not deny_bash) if expected_exists is None else expected_exists
            exists = observed_exists and (expected_text is None or target.read_text(encoding="utf-8") == expected_text)
            if deny_bash:
                denial = any("den" in str(item.get("rawOutput", "")).lower() or "permission" in str(item.get("rawOutput", "")).lower() for item in finishes)
                if observed_exists or not starts or not denial or failures != expected_tool_failures:
                    statuses = [item.get("status") for item in finishes]
                    raise HarnessError(
                        "explicit bash deny evidence was incomplete: "
                        f"artifact_exists={observed_exists} starts={len(starts)} "
                        f"finishes={len(finishes)} denial_text_observed={denial} "
                        f"failed_terminals={failures} expected_failed_terminals={expected_tool_failures} "
                        f"statuses={statuses!r}"
                    )
            failure_count_matched = (failures >= expected_tool_failures if expected_terminal == "execution_failed"
                                     else failures == expected_tool_failures)
            bounded_stall = (expected_terminal == "execution_failed" and failure_count_matched
                             and len(finishes) < len(tool_sequence))
            budget_stop = (agent_steps is not None and provider.calls >= agent_steps
                           and bool(provider.request_summaries)
                           and provider.request_summaries[-1].get("toolless_final")
                           and len(finishes) < len(tool_sequence))
            # A completed tool call that failed is still an observed task
            # outcome. When failure was not expected, classify it through
            # the verifier (or the explicit failed-turn status) below; do not
            # turn it into an infrastructure error merely because it missed
            # the fixture's expected failure count. Infrastructure means the
            # native observation was incomplete, not that the agent's work
            # failed.
            if not deny_bash and (not starts or (len(finishes) < len(tool_sequence)
                                                 and not bounded_stall and not budget_stop)):
                raise HarnessError(f"native broker did not complete the deterministic tool call; stop_reason={result.get('stopReason')!r}; started={len(starts)} finished={len(finishes)} failures={failures}; tool_updates={tool_updates[-6:]!r}; receipt_exists={exists}")
            observed_terminal = result.get("stopReason")
            accepted_stops = {"cancelled", "canceled"} if expected_terminal == "cancelled" else {"end_turn"}
            if observed_terminal not in accepted_stops:
                raise HarnessError(f"fixture turn ended with unexpected stop reason {observed_terminal!r}")
            verification = None
            if external_verifier is not None:
                causal_recorder.record("verifier_started")
                verifier_path = external_verifier.resolve(strict=True)
                if verifier_path.is_relative_to(workspace.resolve()):
                    raise HarnessError("external verifier must remain outside the agent workspace")
                verified = subprocess.run(
                    ["python3", str(verifier_path), str(workspace)],
                    cwd=workspace, env=env, timeout=min(timeout, 180),
                    capture_output=True, text=True, check=False)
                verification = {"returncode": verified.returncode,
                                "stdout": verified.stdout[-4096:],
                                "stderr": verified.stderr[-4096:]}
                causal_recorder.record("verifier_terminal",
                                       detail="passed" if verified.returncode == 0 else "failed")
                if verified.returncode:
                    raise HarnessError(f"hidden verifier failed: {verified.stdout[-1000:]} {verified.stderr[-1000:]}")
            context_recovered = any(item.get("context_read_used") and item.get("context_recovered")
                                    for item in provider.request_summaries)
            if context_text is not None and not context_recovered:
                raise HarnessError("fixture did not recover projected output through context_read")
            failed_tool_indexes = [index for index, call in enumerate(observed_tool_calls)
                                   if call.get("status") == "failed"]
            successful_test_indexes = [index for index, call in enumerate(observed_tool_calls)
                                       if call.get("tool") == "test"
                                       and call.get("status") == "completed"]
            repair_cycles = [index for index in failed_tool_indexes
                             if any(success > index for success in successful_test_indexes)]
            for _cycle in repair_cycles:
                causal_recorder.record("repair_cycle", detail="failed")
                causal_recorder.record("repair_cycle", detail="passed")
            continuation_requested = any(
                item.get("name") == "write"
                and item.get("arguments", {}).get("path") == expected_file
                and isinstance(item.get("arguments", {}).get("content"), str)
                and expected_text is not None
                and expected_text in item["arguments"]["content"]
                for item in tool_sequence)
            if (task_id == "h007-dependent-rust-and-exact-job"
                    and expected_file == "CONTINUATION.md" and observed_exists
                    and continuation_requested):
                causal_recorder.record("continuation", detail="passed")
                causal_recorder.record("checkpoint", detail="passed")
            causal_receipt = causal_recorder.finish()
            result = {
                "ok": True,
                "task_id": task_id,
                "repeat": repeat,
                "profile": profile,
                "deny_bash": deny_bash,
                "provider": "local-openai-fixture",
                "model": "openai/harness-fixture",
                "agent": "build",
                "tool_surface_sha256": __import__("hashlib").sha256(
                    json.dumps(provider.request_summaries[0]["tool_names"], separators=(",", ":")).encode()
                ).hexdigest() if provider.request_summaries else None,
                "context_read_used": context_recovered,
                "session_id": session_id,
                "daemon": _assert_daemon_identity(spec, timeout, client.process.pid),
                "source_sha256": spec.binary_sha256,
                "policy": receipt,
                "tool_started": len(starts),
                "tool_finished": len(finishes),
                "tool_failures": failures,
                "tool_outcomes": outcomes,
                "tool_calls": observed_tool_calls,
                "workspace_revision_changed_paths": changed_workspace_paths,
                "fixture_calls": list(provider.emitted_calls),
                "verification": verification,
                "tool_selection": [item.get("title") for item in starts],
                "codegg_usage": usage,
                "tool_receipt_created": observed_exists,
                "provider_calls": provider.calls,
                "wall_time_ms": int((time.monotonic() - trial_started) * 1000),
                "stop_reason": observed_terminal,
                "stop_owner": "agent_turn_budget" if budget_stop else "agent_completed",
                "hard_budget_stop": budget_stop,
                "event_gap_count": event_gap_count,
                "event_observation_state": "measured_no_gap",
                "causal_trace": causal_receipt,
                "workspace_revision_sha256": workspace_revision_after,
                "permission_request_notifications": 0,
                "workspace": str(workspace),
                "expected_file": expected_file,
            }
            if task_id == "h006-real-job-observation":
                h006_trial_result = result
                result["managed_test_diagnostics"] = _h006_managed_test_diagnostics(workspace)
            if ledger_root is not None:
                from .ledger import record
                trace = []
                for notification in client.notifications:
                    update = notification.get("params", {}).get("update", {})
                    event_kind = update.get("sessionUpdate") if isinstance(update, dict) else None
                    if event_kind == "tool_call":
                        trace.append({"kind": "tool_started",
                                      "tool": update.get("title"),
                                      "arguments_sha256": update.get("codeggArgumentsSha256"),
                                      "elapsed_ms": notification.get("_received_elapsed_ms")})
                    elif event_kind == "tool_call_update":
                        trace.append({"kind": "tool_finished", "tool": update.get("title"),
                                      "status": update.get("status"),
                                      "elapsed_ms": notification.get("_received_elapsed_ms")})
                trace.append({"kind": "turn_terminal", "status": result.get("stopReason")})
                result["ledger_manifest"] = record(
                    ledger_root, result, task_id=task_id, group_id=group_id,
                    candidate=candidate, workspace=workspace, expected_file=target.name,
                    expected_text=expected_text if not deny_bash else None,
                    expected_exists=expected_exists,
                    timeout_seconds=timeout, repeat=repeat, suite_sha256=suite_sha256,
                    case_sha256=case_sha256, trace=trace,
                    terminal_override=("cancelled" if expected_terminal == "cancelled" else
                                       "execution_failed" if bounded_stall else None),
                    expected_terminal=expected_terminal,
                )
            return result
        except (HarnessError, OSError, subprocess.TimeoutExpired) as error:
            causal_receipt = causal_recorder.finish()
            client.close()
            log = spec.root / "acp.stderr"
            tail = log.read_text(encoding="utf-8", errors="replace")[-8192:] if log.exists() else ""
            # `tool_updates` is built only after the prompt returns. A failure
            # inside the notification observer, such as a snapshot race, has
            # notifications but not that local. The tail only needs rawOutput.
            received_updates = [
                item.get("params", {}).get("update", {})
                for item in client.notifications
                if item.get("method") == "session/update"
            ]
            managed_test_tail = (
                _bounded_managed_test_log_tail(received_updates, workspace)
                if task_id == "h006-real-job-observation" else ""
            )
            if ledger_root is not None:
                from .ledger import record
                failed_receipt = {
                    "profile": profile, "deny_bash": deny_bash, "daemon": {},
                    "provider": "local-openai-fixture", "model": "openai/harness-fixture",
                    "agent": "build", "session_id": session_id, "provider_calls": provider.calls,
                    "wall_time_ms": int((time.monotonic() - trial_started) * 1000),
                    "tool_started": sum(item.get("params", {}).get("update", {}).get("sessionUpdate") == "tool_call"
                                         for item in client.notifications),
                    "tool_finished": sum(item.get("params", {}).get("update", {}).get("sessionUpdate") == "tool_call_update"
                                          for item in client.notifications),
                    "tool_failures": sum(
                        item.get("params", {}).get("update", {}).get("status") == "failed"
                        for item in client.notifications),
                    "failure_type": type(error).__name__,
                    "causal_trace": causal_receipt,
                }
                if isinstance(error, HarnessTurnFailure):
                    # The native adapter projects a redacted category and the
                    # usage observed before the failure. A missing measurement
                    # is recorded with its named reason, never as zero usage.
                    failed_receipt["failure_category"] = error.category
                    failed_receipt["codegg_usage"] = error.usage
                    failed_receipt["usage_unavailable_reason"] = error.usage_unavailable_reason
                terminal = ("timeout" if isinstance(error, (HarnessTimeout, subprocess.TimeoutExpired))
                            else "execution_failed" if isinstance(error, HarnessTurnFailure)
                            else "infrastructure_error")
                failed_manifest = record(ledger_root, failed_receipt, task_id=task_id, group_id=group_id,
                       candidate=candidate, workspace=workspace, expected_file=expected_file,
                       expected_text=expected_text, expected_exists=expected_exists if expected_exists is not None else not deny_bash,
                       timeout_seconds=timeout, repeat=repeat, suite_sha256=suite_sha256,
                       case_sha256=case_sha256, terminal_override=terminal,
                       failure_class=type(error).__name__,
                       expected_terminal=expected_terminal)
                failures_match = (failed_receipt["tool_failures"] >= expected_tool_failures
                                  if expected_terminal == "execution_failed"
                                  else failed_receipt["tool_failures"] == expected_tool_failures)
                if terminal == expected_terminal and failures_match:
                    return {"ok": True, "task_id": task_id, "repeat": repeat,
                            "profile": profile, "session_id": session_id,
                            "provider_calls": provider.calls, "stop_reason": terminal,
                            "tool_failures": failed_receipt["tool_failures"],
                            "expected_file": expected_file, "ledger_manifest": failed_manifest}
            raise HarnessError(f"{error}; fixture requests={provider.request_summaries!r}; ACP frames={client.frame_summaries[-30:]!r}; managed test log tail: {managed_test_tail}; lane diagnostic tail: {tail}") from error
        finally:
            if session_id and client.process.poll() is None:
                try:
                    client.request("session/close", {"sessionId": session_id}, timeout=2)
                except (HarnessError, OSError):
                    pass
            client.close()
            if task_id == "h006-real-job-observation" and trace_h006_syscalls:
                syscall_diagnostics = (
                    _h006_syscall_trace_diagnostics(
                        syscall_trace_path,
                        tuple(client.syscall_path_mount_relationships),
                        tuple(client.syscall_path_mount_filesystem_pairs),
                        tuple(client.syscall_path_resolved_mount_relationships),
                        tuple(client.syscall_path_resolved_mount_path_states),
                        tuple(client.syscall_path_mount_id_pairs),
                        tuple(client.syscall_path_mount_device_pairs),
                        tuple(client.syscall_path_mount_root_component_pairs),
                        client.syscall_mount_table_state,
                        client.syscall_mount_table_entry_count,
                        client.syscall_mount_table_root_filesystem,
                        client.syscall_mount_table_temp_filesystem,
                    )
                    if syscall_trace_path is not None
                    else {
                        "state": trace_state,
                        "errno": None,
                        "operations": [],
                        "path_role_pairs": [],
                        "path_subrole_pairs": [],
                        "path_relationships": [],
                        "path_mount_relationships": [],
                        "path_mount_filesystem_pairs": [],
                        "path_resolved_mount_relationships": [],
                        "path_resolved_mount_path_states": [],
                        "path_mount_id_pairs": [],
                        "path_mount_device_pairs": [],
                        "path_mount_root_component_pairs": [],
                        "mount_table_state": "not_observed",
                        "mount_table_entry_count": 0,
                        "mount_table_root_filesystem": "absent",
                        "mount_table_temp_filesystem": "absent",
                        "artifact_kinds": [],
                    }
                )
                if h006_trial_result is not None:
                    h006_trial_result["syscall_diagnostics"] = syscall_diagnostics
                if syscall_trace_path is not None:
                    try:
                        syscall_trace_path.unlink()
                    except OSError:
                        pass
            try:
                _stop_daemon(spec, min(timeout, 5))
            except (HarnessError, FileNotFoundError, OSError, subprocess.TimeoutExpired):
                pass
            provider.close()
            if _owned_daemon_pids(spec):
                raise HarnessError("verified subject daemon remains after cleanup")
            if causal_trace_output is not None:
                trace_path = root / "artifacts" / "causal-trace.jsonl"
                if not trace_path.is_file():
                    raise HarnessError("native run did not produce its requested causal trace")
                destination = causal_trace_output.expanduser()
                if destination.exists() or destination.is_symlink():
                    raise HarnessError("refusing to overwrite an existing causal trace artifact")
                if destination.resolve().is_relative_to(root.resolve()):
                    raise HarnessError("causal trace artifact must be outside the disposable lane")
                destination.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(trace_path, destination)
            shutil.rmtree(root, ignore_errors=True)


#: Evidence that a headless tool call was refused or failed.
#:
#: The headless contract reports neither a per-tool status nor a per-tool
#: output: its JSON result carries only the tools the model called, the turn
#: result, and the usage. A refusal is therefore read from the child's own
#: output when the child prints one, and from the missing artifact when it
#: does not. The markers are deliberately generic: a candidate that words its
#: refusal differently must still be caught.
EXEC_TOOL_REFUSAL_MARKERS = (
    "permission denied",
    "non-retryable error",
    "missing workspace path policy",
    "tool error:",
    "tool_permission",
    "permission_error",
)

#: The headless child names the refused tool when it reports one.
EXEC_TOOL_REFUSAL_PATTERN = re.compile(r"Tool '([^']+)'[^\n]*non-retryable error", re.IGNORECASE)


def _exec_tool_refused(name: str, refused_tools: list[str], tool_failures: int,
                        tools_used: list[str]) -> bool:
    """True when the observed tool call is the one that failed.

    A refusal the child named is attributed to that tool. A refusal the child
    did not name is attributed to the last tool it reported, because the
    headless contract reports the called tools and nothing else.
    """
    if name in refused_tools:
        return True
    return bool(tool_failures) and not refused_tools and bool(tools_used) and name == tools_used[-1]


def _parse_exec_payload(text: str) -> Optional[dict[str, Any]]:
    """Return the headless child's JSON result object, or ``None``.

    The child prints exactly one JSON object on stdout. A tolerant fallback
    scans the trailing lines so a stray banner cannot hide the result, and an
    unparseable stdout is reported as absent rather than guessed at.
    """
    stripped = text.strip()
    if not stripped:
        return None
    try:
        value = json.loads(stripped)
    except json.JSONDecodeError:
        value = None
    if isinstance(value, dict):
        return value
    for line in reversed(stripped.splitlines()):
        candidate = line.strip()
        if not candidate.startswith("{"):
            continue
        try:
            parsed = json.loads(candidate)
        except json.JSONDecodeError:
            continue
        if isinstance(parsed, dict):
            return parsed
    return None


def run_exec_trial(binary: Path, profile: str, timeout: float, *,
                   ledger_root: Optional[Path] = None, candidate: str = "current",
                   task_id: str = "headless-exec-write", group_id: str = "headless-exec",
                   repeat: int = 0, suite_sha256: str = "", case_sha256: str = "",
                   content: str = "harness-lab-tool-ok",
                   expected_text: Optional[str] = "harness-lab-tool-ok",
                   expected_file: str = "tool-receipt.txt",
                   expected_exists: Optional[bool] = None,
                   expected_terminal: str = "passed",
                   expected_tool_failures: int = 0,
                   tool_sequence: Optional[list[dict[str, Any]]] = None,
                   initial_files: Optional[dict[str, str]] = None) -> dict[str, Any]:
    """Run one headless ``codegg exec`` turn against the local deterministic fixture.

    The headless adapter is measured the same way the native ACP adapter is,
    with one difference that decides the whole trial: the headless contract
    reports no per-tool status. A turn can complete with every tool refused
    and still print ``success: true``, so the artifact and the child's own
    output decide the outcome — never the child's success flag alone.

    The trial never raises for an observed failure. It records the failure and
    returns the receipt, so a score sees a failure terminal instead of an
    aborted evaluation.
    """
    from .provider_fixture import FixtureProvider
    if profile not in {"full-host", "workspace-write"}:
        raise HarnessError("profile must be full-host or workspace-write")
    trial_started = time.monotonic()
    binary = binary.resolve()
    root = private_dir(lane_root("exec-" + uuid.uuid4().hex[:8]))
    workspace = root / "workspace"
    workspace.mkdir()
    provider = None
    try:
        target = (workspace / expected_file).resolve(strict=False)
        if not target.is_relative_to(workspace.resolve()):
            raise HarnessError("fixture verifier path escapes its private workspace")
        for relative, value in (initial_files or {}).items():
            path = (workspace / relative).resolve(strict=False)
            if not path.is_relative_to(workspace.resolve()) or not isinstance(value, str) or len(value.encode()) > 65536:
                raise HarnessError("fixture initial file path or content is invalid")
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(value, encoding="utf-8")
        if tool_sequence is None:
            tool_sequence = [{"name": "write", "arguments": {"path": expected_file, "content": content}}]
        if not isinstance(tool_sequence, list) or not 1 <= len(tool_sequence) <= 8:
            raise HarnessError("fixture tool sequence must contain 1-8 calls")
        def bind_workspace(value: Any) -> Any:
            if isinstance(value, str):
                return value.replace("{workspace}", str(workspace))
            if isinstance(value, list):
                return [bind_workspace(item) for item in value]
            if isinstance(value, dict):
                return {key: bind_workspace(item) for key, item in value.items()}
            return value
        tool_sequence = bind_workspace(tool_sequence)
        provider = FixtureProvider(tool_sequence).start()
        spec = SubjectSpec.create("exec-trial", binary, workspace, root, Path.cwd())
        env = spec.environment()
        config = {
            "provider": {"openai": {
                "api_key": "local-fixture-only",
                "base_url": provider.base_url,
                "models": {"harness-fixture": {"name": "Harness Fixture"}},
            }},
            "permission": {"bash": "ask", "bash_ask_patterns": ["*"]},
            "agent": {"build": {"permission": {"write": "ask"}}},
        }
        config_path = Path(env["CODEGG_TUI_CONFIG"])
        config_path.parent.mkdir(parents=True, exist_ok=True)
        config_path.write_text(json.dumps(config), encoding="utf-8")
        request = json.dumps({
            "prompt": f"Complete this deterministic local task using the supplied tool sequence: {task_id}.",
            "model": "openai/harness-fixture",
            "agent": "build",
        })
        argv = [str(binary), "exec", "--json", request, "--format", "json",
                "--approval-mode", "yolo", "--sandbox", profile]
        process = subprocess.Popen(argv, cwd=workspace, env=env,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   start_new_session=(os.name == "posix"))
        timed_out = False
        try:
            stdout_bytes, stderr_bytes = process.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
            _signal_owned_group(process, signal.SIGKILL)
            try:
                stdout_bytes, stderr_bytes = process.communicate(timeout=5)
            except subprocess.TimeoutExpired:
                stdout_bytes, stderr_bytes = b"", b""
        stdout_text = stdout_bytes.decode("utf-8", errors="replace")
        stderr_text = stderr_bytes.decode("utf-8", errors="replace")
        payload = _parse_exec_payload(stdout_text)
        combined = f"{stdout_text}\n{stderr_text}"
        tools_used: list[str] = []
        child_success = False
        child_error: Optional[str] = None
        child_code: Optional[str] = None
        tokens_used: Optional[int] = None
        if payload is not None:
            raw_tools = payload.get("toolsUsed")
            if isinstance(raw_tools, list):
                tools_used = [str(item) for item in raw_tools]
            child_success = payload.get("success") is True
            raw_error = payload.get("error")
            child_error = raw_error if isinstance(raw_error, str) else None
            raw_code = payload.get("code")
            child_code = raw_code if isinstance(raw_code, str) else None
            tokens_used = _optional_token_count(payload.get("tokensUsed"))
        observed_exists = target.is_file()
        observed_text = target.read_text(encoding="utf-8", errors="replace") if observed_exists else None
        expected_exists_resolved = True if expected_exists is None else bool(expected_exists)
        artifact_matches = observed_exists and (expected_text is None or observed_text == expected_text)
        # The same verdict the ledger's own verifier reaches: a missing
        # artifact fails the case that expects one, and an artifact whose
        # content differs fails it too.
        verification_passed = ((not observed_exists and not expected_exists_resolved)
                                or (expected_exists_resolved and artifact_matches))
        refused_tools = sorted(set(EXEC_TOOL_REFUSAL_PATTERN.findall(combined)))
        marker_hits = [marker for marker in EXEC_TOOL_REFUSAL_MARKERS if marker in combined.lower()]
        tool_failures = len(refused_tools)
        if tool_failures == 0 and marker_hits:
            # The child reported a refusal without naming the tool.
            tool_failures = 1
        if tool_failures == 0 and tools_used and expected_exists_resolved and not artifact_matches:
            # The child reported a tool call and the artifact never appeared:
            # the tool did not do its work, whatever the child called the turn.
            tool_failures = len(tools_used)
        failures_match = (tool_failures >= expected_tool_failures if expected_terminal == "execution_failed"
                          else tool_failures == expected_tool_failures)
        if timed_out:
            stop_reason = "timeout"
        elif payload is None:
            stop_reason = "indeterminate"
        elif child_success:
            stop_reason = "end_turn"
        else:
            stop_reason = "execution_failed"
        if timed_out:
            error_text = f"headless child exceeded the {timeout}s budget and was killed"
        elif payload is None:
            error_text = "headless child did not emit a parseable JSON result"
        elif not child_success:
            error_text = child_error or "headless child reported a failed turn"
        else:
            error_text = None
        if timed_out or payload is None or not child_success:
            ok = False
        elif expected_terminal == "execution_failed":
            ok = failures_match
        elif expected_terminal == "assertion_failed":
            ok = (not verification_passed) and failures_match
        else:
            ok = verification_passed and failures_match
        usage = None
        if tokens_used is not None:
            # The headless contract reports one total and never splits it into
            # input/output counts. A missing total stays missing: it is never
            # reported as zero tokens.
            usage = {"turn_id": None, "input_tokens": None, "output_tokens": None,
                     "cached_tokens": None, "reasoning_tokens": None,
                     "total_tokens": tokens_used}
        receipt: dict[str, Any] = {
            "ok": ok,
            "task_id": task_id,
            "repeat": repeat,
            "profile": profile,
            "provider": "local-openai-fixture",
            "model": "openai/harness-fixture",
            "agent": "build",
            "tool_started": len(tools_used),
            "tool_finished": max(len(tools_used) - tool_failures, 0),
            "tool_failures": tool_failures,
            "tool_outcomes": [{"tool": name,
                               "status": "failed" if _exec_tool_refused(name, refused_tools, tool_failures, tools_used) else "completed"}
                              for name in tools_used],
            "tool_selection": tools_used,
            "codegg_usage": usage,
            "usage_unavailable_reason": "not_provided",
            "tool_receipt_created": observed_exists,
            "provider_calls": provider.calls,
            "wall_time_ms": int((time.monotonic() - trial_started) * 1000),
            "stop_reason": stop_reason,
            "error": error_text,
            "error_code": child_code,
            "workspace": str(workspace),
            "expected_file": expected_file,
            # The headless path runs in-process: there is no daemon to prove.
            "daemon": {},
            # The headless contract exposes no policy receipt in its result.
            "policy": None,
            "session_id": None,
        }
        if ledger_root is not None:
            from .ledger import record
            trace = []
            scripted: dict[str, Any] = {}
            for call in tool_sequence:
                name = call.get("name")
                if isinstance(name, str) and name not in scripted:
                    scripted[name] = call.get("arguments")
            for name in tools_used:
                arguments = scripted.get(name)
                digest = (hashlib.sha256(json.dumps(arguments, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
                          if arguments is not None else None)
                trace.append({"kind": "tool_started", "tool": name,
                              "arguments_sha256": digest, "elapsed_ms": None})
                trace.append({"kind": "tool_finished", "tool": name,
                              "status": "failed" if _exec_tool_refused(name, refused_tools, tool_failures, tools_used) else "completed",
                              "elapsed_ms": None})
            trace.append({"kind": "turn_terminal", "status": stop_reason})
            override = None
            if timed_out:
                override = "timeout"
            elif expected_terminal == "execution_failed" and failures_match:
                # The case asked for a failed turn and the tool failures match:
                # the recorded terminal names that failure rather than the
                # missing artifact.
                override = "execution_failed"
            elif payload is not None and not child_success:
                # The headless turn itself failed. The recorded terminal names
                # the failed execution instead of the missing artifact, so the
                # reliability criterion sees it as the avoidable failure it is.
                override = "execution_failed"
            try:
                receipt["ledger_manifest"] = record(
                    ledger_root, receipt, task_id=task_id, group_id=group_id,
                    candidate=candidate, workspace=workspace, expected_file=expected_file,
                    expected_text=expected_text, expected_exists=expected_exists_resolved,
                    timeout_seconds=timeout, repeat=repeat, suite_sha256=suite_sha256,
                    case_sha256=case_sha256, trace=trace, terminal_override=override,
                    expected_terminal=expected_terminal)
            except (ValueError, OSError) as error:
                receipt["ledger_error"] = f"{type(error).__name__}: {error}"
                receipt["ok"] = False
        return receipt
    finally:
        if provider is not None:
            provider.close()
        shutil.rmtree(root, ignore_errors=True)


def _default_daemon_fingerprint(binary: Path, timeout: float) -> tuple[str, str] | None:
    # Status is read-only and does not autostart the daemon. This detects any
    # accidental attachment or mutation of the ordinary user daemon.
    result = subprocess.run([str(binary), "daemon", "status"], capture_output=True, text=True, timeout=timeout)
    if result.returncode != 0 or "Daemon is not running or unreachable" in result.stdout + result.stderr:
        return None
    daemon_id = re.search(r"^\s*Daemon ID:\s*(\S+)\s*$", result.stdout, re.MULTILINE)
    generation = re.search(r"^\s*Generation:\s*(\S+)\s*$", result.stdout, re.MULTILINE)
    if daemon_id and generation:
        return daemon_id.group(1), generation.group(1)
    raise HarnessError("default daemon status was reachable but lacked identity fields")

