#!/usr/bin/env python3
"""Guard the TUI async-effect boundary and sidebar diff containment.

New direct Tokio effects belong in the async-command helper, where their
completion can be returned to the event loop and registered for cancellation.
The task registry owns its own two spawns; a small, named budget preserves the
existing app/event infrastructure tasks while making any additional raw spawn
fail closed. The file-diff reader must resolve through its canonical,
workspace-contained path helper before reading a path.

Rust source is lexed and test modules are masked by the shared
`scripts/rust_test_scan.py` scanner before this guard examines call tokens.

Usage::

    python3 scripts/check_tui_effect_registration.py [--self-test]
"""

from __future__ import annotations

import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
SRC = REPO_ROOT / "crates" / "codegg-tui" / "src"
DIFF_FILE = "file_diff.rs"
DIFF_FUNCTION = "compute_diff_stats"
CONTAINMENT_HELPER = "resolve_contained_path"
# This separately compiled module is declared under #[cfg(all(test, unix))]
# in lib.rs; the shared scanner masks test modules with bodies, not mod items.
TEST_ONLY_SOURCE_FILES = {"daemon_socket_integration_tests.rs"}

# These direct Tokio spawns are implementation infrastructure already present
# in the audited tree. Counts are upper bounds by symbol, so a new call in one
# of these functions is still rejected. New command effects do not get added
# here; they use spawn_registered_tui_task instead.
DIRECT_SPAWN_BUDGETS: dict[tuple[str, str], int] = {
    ("async_cmd.rs", "spawn_tui_task"): 1,
    ("task_lifecycle.rs", "spawn_with_scope"): 2,
    ("app/mod.rs", "with_config"): 1,
    ("app/mod.rs", "ensure_session_event_stream"): 1,
    ("app/mod.rs", "close_dialog"): 1,
    ("app/mod.rs", "send_local_permission_response"): 1,
    ("app/mod.rs", "send_local_question_response"): 1,
    ("app/mod.rs", "send_notification_speak_to_daemon"): 1,
    ("app/mod.rs", "send_notification_stop_to_daemon"): 1,
    ("runtime/app_events.rs", "handle_event_inner"): 1,
}


@dataclass(frozen=True)
class SpawnFinding:
    rel: str
    line: int
    function: str


def _test_only_gate(inner: str) -> bool:
    """Recognize cfg(test) and cfg(all(test, ...)), but not cfg(any(test, ...))."""
    values = [value for value, _ in _tokens(inner)]
    if values == ["cfg", "(", "test", ")"]:
        return True
    if values[:4] != ["cfg", "(", "all", "("]:
        return False
    depth = 0
    argument: list[str] = []
    for value in values[4:]:
        if value == "(":
            depth += 1
        elif value == ")":
            if depth == 0:
                return argument == ["test"]
            depth -= 1
            if depth == 0:
                if argument == ["test"]:
                    return True
                argument = []
                continue
        elif value == "," and depth == 0:
            if argument == ["test"]:
                return True
            argument = []
            continue
        argument.append(value)
    return False


def _production_mask(source: str) -> str:
    """Blank comments, literals, and scanner-recognized test-only modules."""
    import rust_test_scan

    masked = rust_test_scan.scan_source(source).mask()
    return rust_test_scan.production_mask(
        masked, rust_test_scan.scan_source(masked), is_gate=_test_only_gate
    )


def _tokens(source: str) -> list[tuple[str, int]]:
    """Return Rust identifier/punctuation tokens and their source offsets."""
    tokens: list[tuple[str, int]] = []
    index = 0
    while index < len(source):
        char = source[index]
        if char.isspace():
            index += 1
            continue
        if char.isalpha() or char == "_":
            start = index
            index += 1
            while index < len(source) and (source[index].isalnum() or source[index] == "_"):
                index += 1
            tokens.append((source[start:index], start))
            continue
        if source.startswith("::", index):
            tokens.append(("::", index))
            index += 2
            continue
        tokens.append((char, index))
        index += 1
    return tokens


def _function_at(source: str, rel: str, offset: int) -> str:
    import rust_test_scan

    functions = rust_test_scan.find_functions(source, Path(rel), rel, "src")
    containing = [
        function
        for function in functions
        if function.item_start <= offset <= function.body_end
    ]
    if not containing:
        return "<outside-function>"
    return max(containing, key=lambda function: function.item_start).name


def _spawn_sites(rel: str, source: str) -> list[SpawnFinding]:
    masked = _production_mask(source)
    tokens = _tokens(masked)
    sequences = (
        ("tokio", "::", "spawn", "("),
        ("tokio", "::", "task", "::", "spawn", "("),
    )
    findings: list[SpawnFinding] = []
    values = [value for value, _ in tokens]
    for index, (value, offset) in enumerate(tokens):
        if any(tuple(values[index : index + len(sequence)]) == sequence for sequence in sequences):
            findings.append(
                SpawnFinding(
                    rel=rel,
                    line=masked.count("\n", 0, offset) + 1,
                    function=_function_at(masked, rel, offset),
                )
            )
    return findings


def _unapproved_spawn_sites(rel: str, source: str) -> list[SpawnFinding]:
    findings: list[SpawnFinding] = []
    used: dict[tuple[str, str], int] = {}
    for site in _spawn_sites(rel, source):
        key = (site.rel, site.function)
        used[key] = used.get(key, 0) + 1
        if used[key] > DIRECT_SPAWN_BUDGETS.get(key, 0):
            findings.append(site)
    return findings


def collect_spawn_findings(root: Path = SRC) -> list[SpawnFinding]:
    """Find production Tokio spawns beyond the named per-function budgets."""
    findings: list[SpawnFinding] = []
    for path in sorted(root.rglob("*.rs")):
        rel = path.relative_to(root).as_posix()
        if rel in TEST_ONLY_SOURCE_FILES:
            continue
        findings.extend(_unapproved_spawn_sites(rel, path.read_text()))
    return findings


def _has_call(source: str, name: str) -> bool:
    tokens = _tokens(source)
    return any(
        tokens[index][0] == name and index + 1 < len(tokens) and tokens[index + 1][0] == "("
        for index in range(len(tokens))
    )


def diff_uses_containment(rel: str, source: str) -> bool:
    """Require compute_diff_stats to call the contained-path resolver in production."""
    import rust_test_scan

    if rel != DIFF_FILE:
        return False
    masked = _production_mask(source)
    functions = rust_test_scan.find_functions(masked, Path(rel), rel, "src")
    targets = [function for function in functions if function.name == DIFF_FUNCTION]
    return len(targets) == 1 and _has_call(targets[0].body_text, CONTAINMENT_HELPER)


def containment_findings(root: Path = SRC) -> list[str]:
    path = root / DIFF_FILE
    if not path.is_file():
        return [f"missing {DIFF_FILE}"]
    if not diff_uses_containment(DIFF_FILE, path.read_text()):
        return [f"{DIFF_FILE}::{DIFF_FUNCTION} does not call {CONTAINMENT_HELPER}"]
    return []


def main() -> int:
    spawn_findings = collect_spawn_findings()
    diff_findings = containment_findings()
    if spawn_findings or diff_findings:
        print("TUI effect-registration / diff-containment violations:")
        for finding in spawn_findings:
            print(f"  {finding.rel}:{finding.line} raw Tokio spawn in {finding.function}")
        for finding in diff_findings:
            print(f"  {finding}")
        print(f"\n{len(spawn_findings) + len(diff_findings)} violation(s) found.")
        return 1
    direct_count = sum(
        len(_spawn_sites(path.relative_to(SRC).as_posix(), path.read_text()))
        for path in SRC.rglob("*.rs")
    )
    print(
        "TUI effect-registration guard passed — "
        f"{direct_count} direct Tokio spawn(s) are within named budgets; "
        "file_diff.rs resolves through the containment helper"
    )
    return 0


def _self_test() -> int:
    """Prove injected production violations fail and test-only code is ignored."""
    failures = 0

    def check(name: str, condition: bool, detail: str = "") -> None:
        nonlocal failures
        if condition:
            print(f"  ok: {name}")
        else:
            print(f"  FAIL: {name} {detail}")
            failures += 1

    check("the real TUI source scan set is non-empty", any(SRC.rglob("*.rs")))

    raw_spawn = "pub fn injected() { tokio::spawn(async {}); }\n"
    check(
        "injected raw Tokio effect spawn outside approved owners is rejected",
        len(_spawn_sites("commands/injected.rs", raw_spawn)) == 1,
    )
    test_only_spawn = (
        "#[cfg(test)]\nmod tests { fn injected() { tokio::spawn(async {}); } }\n"
    )
    check(
        "a spawn confined to a cfg(test) module is masked",
        not _spawn_sites("commands/injected.rs", test_only_spawn),
    )
    compound_test_spawn = (
        "#[cfg(all(test, unix))]\n"
        "mod tests { fn injected() { tokio::spawn(async {}); } }\n"
    )
    check(
        "a spawn behind cfg(all(test, ...)) is masked",
        not _spawn_sites("commands/injected.rs", compound_test_spawn),
    )
    feature_or_test_spawn = (
        "#[cfg(any(test, feature = \"fixture\"))]\n"
        "mod conditional { fn injected() { tokio::spawn(async {}); } }\n"
    )
    check(
        "a production-selectable cfg(any(test, ...)) spawn is still checked",
        len(_spawn_sites("commands/injected.rs", feature_or_test_spawn)) == 1,
    )
    registry_spawns = (
        "fn spawn_with_scope() { tokio::spawn(fut); tokio::spawn(async {}); }\n"
    )
    check(
        "the task-registry's bounded internal spawns are accepted",
        not _unapproved_spawn_sites("task_lifecycle.rs", registry_spawns),
    )
    registry_overflow = (
        "fn spawn_with_scope() { tokio::spawn(a); tokio::spawn(b); tokio::spawn(c); }\n"
    )
    check(
        "an extra raw spawn in a budgeted function is rejected",
        len(_unapproved_spawn_sites("task_lifecycle.rs", registry_overflow)) == 1,
    )

    contained = (
        "fn compute_diff_stats() { let path = resolve_contained_path(root, input); read(path); }\n"
    )
    bypass = "fn compute_diff_stats() { read(input); }\n"
    check(
        "the production diff reader's containment helper call is accepted",
        diff_uses_containment(DIFF_FILE, contained),
    )
    check(
        "injected diff path-resolution bypass is rejected",
        not diff_uses_containment(DIFF_FILE, bypass),
    )
    test_only_helper = (
        "fn compute_diff_stats() { read(input); }\n"
        "#[cfg(test)]\nmod tests { fn fixture() { resolve_contained_path(root, input); } }\n"
    )
    check(
        "a test-only helper call cannot satisfy production containment",
        not diff_uses_containment(DIFF_FILE, test_only_helper),
    )

    if failures:
        print(f"TUI effect-registration self-test: {failures} failing")
        return 1
    print("TUI effect-registration self-test: all checks pass")
    return 0


if __name__ == "__main__":
    if "--self-test" in sys.argv:
        sys.exit(_self_test())
    sys.exit(main())
