#!/usr/bin/env python3
"""Static guard: WorkOrder coordinator ownership (Project Work Orders M002).

The `WorkOrderCoordinator` is a readiness/materialization coordinator, not a
scheduler or executor:

- every initial turn enters `JobSubmissionService` + the existing global
  scheduler (`JobKind::AgentTurn`, scheduler-owned `AgentTurnExecutor`);
- the coordinator never constructs an `AgentLoop` directly;
- the coordinator never creates a second scheduler loop/queue
  (`JobScheduler::new`, `BackgroundScheduler`, `spawn_loop`);
- the coordinator never bypasses admission (`JobScheduler::submit`,
  `JobStore::create_job`, `pool.spawner().send`);
- the coordinator never invokes the test runner directly
  (`resolve_and_run_test`, `dispatch_to_test_runner`);
- the coordinator never copies directories ad hoc as "isolation"
  (`fs::copy`, `copy_dir`, `cp -r` shell-outs);
- the work-order core module never executes (no session/job/worktree
  creation from `crates/codegg-core/src/work_order/`).

Run:

  python3 scripts/check_work_order_coordinator.py

Exit code 0 on success, 1 on failure.
"""

from __future__ import annotations

import contextlib
import io
import re
import shutil
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

COORDINATOR_PATHS = [
    ROOT / "src" / "core" / "work_order_coordinator.rs",
    ROOT / "src" / "core" / "daemon_work_orders.rs",
]

CORE_WORK_ORDER_ROOT = ROOT / "crates" / "codegg-core" / "src" / "work_order"

# Patterns forbidden in the daemon coordinator. Each entry maps a regex to a
# human-readable reason. `JobSubmissionService::submit` is the only allowed
# admission path (it is allow-listed separately, not forbidden here).
FORBIDDEN_COORDINATOR = [
    (r"\bAgentLoop::new\s*\(", "direct AgentLoop construction from WorkOrderCoordinator"),
    (r"\bAgentLoop\s*::\s*run\s*\(", "direct AgentLoop execution from WorkOrderCoordinator"),
    (r"\bJobScheduler::new\s*\(", "second scheduler owner in WorkOrderCoordinator"),
    (r"\bBackgroundScheduler\b", "second scheduler loop in WorkOrderCoordinator"),
    (r"\.spawn_loop\s*\(", "second scheduler loop in WorkOrderCoordinator"),
    (r"\bscheduler\s*\.\s*submit\s*\(", "JobScheduler::submit bypasses JobSubmissionService admission"),
    (r"\bJobStore::create_job\s*\(", "direct job creation bypasses JobSubmissionService"),
    (r"\.spawner\(\)\.send(?:_async)?\s*\(", "direct subagent pool send bypasses the scheduler"),
    (r"\btest_runner::runner::resolve_and_run_test\b", "direct test-runner invocation from WorkOrderCoordinator"),
    (r"\bdispatch_to_test_runner\b", "direct test-runner dispatch from WorkOrderCoordinator"),
    (r"\bstd::fs::copy\s*\(", "ad-hoc directory copying is not worktree isolation"),
    (r"\bcopy_dir_all\s*\(", "ad-hoc directory copying is not worktree isolation"),
    (r"\btokio::fs::copy\s*\(", "ad-hoc directory copying is not worktree isolation"),
]

# Patterns forbidden in the core work-order module (it owns domain +
# durable state only; execution lives daemon-side behind JobSubmissionService).
FORBIDDEN_CORE = [
    (r"\bAgentLoop\b", "core work-order module must not reference AgentLoop"),
    (r"\bJobScheduler\b", "core work-order module must not own a scheduler"),
    (r"\bJobSubmissionService\b", "core work-order module must not submit jobs"),
    (r"\bSessionStore\b", "core work-order module must not create sessions"),
    (r"\bWorktreeService\b", "core work-order module must not allocate worktrees"),
    (r"\bProviderRegistry\b", "core work-order module must not resolve providers"),
]

# Required production boundary markers: the coordinator must route initial
# turns through the canonical submission service.
REQUIRED_COORDINATOR = [
    (r"JobSubmissionService", "coordinator must submit initial turns through JobSubmissionService"),
    (r"AgentTurn", "coordinator must submit JobKind::AgentTurn initial turns"),
]


def is_comment_line(line: str) -> bool:
    return line.lstrip().startswith("//")


def check_file(path: Path, rules: list[tuple[str, str]]) -> list[str]:
    failures: list[str] = []
    try:
        content = path.read_text(encoding="utf-8")
    except OSError as error:
        return [f"{path}: could not read source: {error}"]
    lines = content.splitlines()
    for pattern, reason in rules:
        for match in re.finditer(pattern, content):
            line_no = content[: match.start()].count("\n") + 1
            if 1 <= line_no <= len(lines) and is_comment_line(lines[line_no - 1]):
                continue
            failures.append(f"{path.relative_to(ROOT)}:{line_no}: {reason} (`{match.group(0)}`)")
    return failures


def check_required(path: Path) -> list[str]:
    failures: list[str] = []
    try:
        content = path.read_text(encoding="utf-8")
    except OSError as error:
        return [f"{path}: could not read source: {error}"]
    for pattern, reason in REQUIRED_COORDINATOR:
        if not re.search(pattern, content):
            failures.append(f"{path.relative_to(ROOT)}: {reason}")
    return failures


# --- Self-test --------------------------------------------------------------

# The guard's root-anchored paths, so a self-test can point every one of them
# at a synthetic tree instead of re-reading the repository.
_SELF_TEST_PATHS = {
    "ROOT": "",
    "COORDINATOR_PATHS": [
        "src/core/work_order_coordinator.rs",
        "src/core/daemon_work_orders.rs",
    ],
    "CORE_WORK_ORDER_ROOT": "crates/codegg-core/src/work_order",
}

_SELF_TEST_SOURCES = (
    "src/core/work_order_coordinator.rs",
    "src/core/daemon_work_orders.rs",
    "crates/codegg-core/src/work_order/coordinator.rs",
    "crates/codegg-core/src/work_order/mod.rs",
    "crates/codegg-core/src/work_order/model.rs",
    "crates/codegg-core/src/work_order/store.rs",
    "crates/codegg-core/src/work_order/trigger.rs",
)

_CLEAN_RESULT = "work-order coordinator ownership guard ok"


def _resolve(root: Path, spec):
    if spec == "":
        return root
    if isinstance(spec, (list, tuple)):
        return type(spec)(root / rel for rel in spec)
    return root / spec


def _run_at(root: Path) -> tuple[int, str]:
    """Run the guard's own main() against root, with its output captured."""
    saved = {name: globals()[name] for name in _SELF_TEST_PATHS}
    saved_argv = sys.argv
    buffer = io.StringIO()
    try:
        for name, spec in _SELF_TEST_PATHS.items():
            globals()[name] = _resolve(root, spec)
        sys.argv = [saved_argv[0]]
        with contextlib.redirect_stdout(buffer), contextlib.redirect_stderr(buffer):
            try:
                code = main()
            except SystemExit as exit_request:
                code = exit_request.code if isinstance(exit_request.code, int) else 1
    finally:
        globals().update(saved)
        sys.argv = saved_argv
    return code, buffer.getvalue()


def _synthetic_tree(real_root: Path, base: Path) -> Path:
    """A copy of every file this guard reads, inside a temporary directory."""
    tree = base / "tree"
    for rel in _SELF_TEST_SOURCES:
        source = real_root / rel
        if not source.is_file() or source.stat().st_size == 0:
            raise AssertionError(f"self-test source is missing or empty: {rel}")
        target = tree / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
    return tree


def _self_test() -> int:
    real_root = ROOT
    failures: list[str] = []

    def case(name: str, mutate, expect_code: int, needle: str) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tree = _synthetic_tree(real_root, Path(tmp))
            mutate(tree)
            code, output = _run_at(tree)
        if code != expect_code or needle not in output:
            failures.append(
                f"{name}: expected exit {expect_code} and {needle!r}; "
                f"got exit {code} and {output.strip()!r}"
            )

    def append(tree: Path, rel: str, extra: str) -> None:
        path = tree / rel
        path.write_text(
            path.read_text(encoding="utf-8") + "\n" + extra + "\n", encoding="utf-8"
        )

    def edit(tree: Path, rel: str, mutate_text) -> None:
        path = tree / rel
        original = path.read_text(encoding="utf-8")
        patched = mutate_text(original)
        if patched == original:
            raise AssertionError(f"self-test mutation did not change {rel}")
        path.write_text(patched, encoding="utf-8")

    def unchanged(tree: Path) -> None:
        return None

    def coordinator_builds_a_loop(tree: Path) -> None:
        append(
            tree,
            "src/core/work_order_coordinator.rs",
            "fn injected() { let _ = AgentLoop::new(config); }",
        )

    def coordinator_owns_a_scheduler(tree: Path) -> None:
        append(
            tree,
            "src/core/work_order_coordinator.rs",
            "fn injected(loop_handle: BackgroundScheduler) {}",
        )

    def coordinator_bypasses_admission(tree: Path) -> None:
        append(
            tree,
            "src/core/work_order_coordinator.rs",
            "fn injected(scheduler: &JobScheduler) { scheduler.submit(job); }",
        )

    def comment_naming_a_forbidden_call(tree: Path) -> None:
        # Prose may name what the code must not do, or the guard's own reason
        # for a rule would read as a violation.
        append(
            tree,
            "src/core/work_order_coordinator.rs",
            "// AgentLoop::new( must never appear on this path",
        )

    def coordinator_loses_the_submission_service(tree: Path) -> None:
        edit(
            tree,
            "src/core/work_order_coordinator.rs",
            lambda text: text.replace("JobSubmissionService", "JobService"),
        )

    def core_module_executes(tree: Path) -> None:
        append(
            tree,
            "crates/codegg-core/src/work_order/store.rs",
            "fn injected() { let _ = SessionStore::open(path); }",
        )

    def coordinator_file_moved(tree: Path) -> None:
        (tree / "src/core/daemon_work_orders.rs").unlink()

    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    case(
        "the coordinator builds an AgentLoop",
        coordinator_builds_a_loop,
        1,
        "direct AgentLoop construction from WorkOrderCoordinator",
    )
    case(
        "the coordinator owns a second scheduler",
        coordinator_owns_a_scheduler,
        1,
        "second scheduler loop in WorkOrderCoordinator",
    )
    case(
        "the coordinator bypasses admission",
        coordinator_bypasses_admission,
        1,
        "JobScheduler::submit bypasses JobSubmissionService admission",
    )
    case(
        "a comment names a forbidden call",
        comment_naming_a_forbidden_call,
        0,
        _CLEAN_RESULT,
    )
    case(
        "the coordinator stops submitting through the service",
        coordinator_loses_the_submission_service,
        1,
        "coordinator must submit initial turns through JobSubmissionService",
    )
    case(
        "the core work-order module creates a session",
        core_module_executes,
        1,
        "core work-order module must not create sessions",
    )
    case("a coordinator file moved away", coordinator_file_moved, 1, "coordinator file is missing")

    # Anti-vacuity: the core half of this guard is a directory glob. A renamed
    # module directory would make it check no file at all.
    core_dir = real_root / "crates" / "codegg-core" / "src" / "work_order"
    if not core_dir.is_dir():
        failures.append(
            "anti-vacuity: the core work-order module directory does not exist, so "
            "the execution rules would check nothing"
        )
    elif not list(core_dir.glob("*.rs")):
        failures.append(
            "anti-vacuity: the core work-order module directory holds no Rust file, "
            "so the execution rules would check nothing"
        )

    if failures:
        for failure in failures:
            print(f"work-order-coordinator self-test failed: {failure}")
        return 1
    print("work-order-coordinator self-test ok (8 cases)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    failures: list[str] = []
    for path in COORDINATOR_PATHS:
        if not path.exists():
            failures.append(f"{path.relative_to(ROOT)}: coordinator file is missing")
            continue
        failures.extend(check_file(path, FORBIDDEN_COORDINATOR))
    if CORE_WORK_ORDER_ROOT.exists():
        for child in sorted(CORE_WORK_ORDER_ROOT.glob("*.rs")):
            failures.extend(check_file(child, FORBIDDEN_CORE))
    else:
        failures.append("crates/codegg-core/src/work_order/: module is missing")
    coordinator = ROOT / "src" / "core" / "work_order_coordinator.rs"
    if coordinator.exists():
        failures.extend(check_required(coordinator))

    if failures:
        print("work-order coordinator ownership guard failed:")
        for line in failures:
            print(f"  {line}")
        return 1
    print("work-order coordinator ownership guard ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
