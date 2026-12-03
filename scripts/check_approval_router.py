#!/usr/bin/env python3
"""Static guard: production permission escalation goes through ApprovalRouter.

M003 establishes `ApprovalRouter` (`src/permission/approval.rs`) as the
single production owner that resolves deterministic escalations. Tool
implementations and `AgentLoop` call sites must not independently invent
human/reviewer/bypass behavior by registering `PermissionPending` directly.

Allowed direct registration:
  - Inside `src/permission/approval.rs` (the router itself)
  - Inside `crates/codegg-core/src/bus/` (registry definition)
  - Inside `#[cfg(test)]` blocks and `tests/` fixtures

The responder side (`respond_scoped` / `unregister_scoped` in daemon/TUI)
is not restricted by this guard; only the requester side (`register*` +
`PermissionPending` publish) is owned by the router.

Run:
  python3 scripts/check_approval_router.py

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
SRC = ROOT / "src"

REGISTER_PATTERNS = [
    re.compile(r"PermissionRegistry::register_with_session\s*\("),
    re.compile(r"PermissionRegistry::register\s*\("),
]

APPROVAL_OWNER = "src/permission/approval.rs"


def is_test_file(rel: str) -> bool:
    return (
        "/tests/" in rel
        or rel.startswith("tests/")
        or rel.endswith("_test.rs")
        or "/test_support" in rel
    )


def check_file(path: Path) -> list[str]:
    rel = str(path.relative_to(ROOT))
    if rel == APPROVAL_OWNER:
        return []
    if is_test_file(rel):
        return []
    # Registry definition itself is not a requester.
    if rel.startswith("crates/codegg-core/src/bus/"):
        return []
    try:
        lines = path.read_text().splitlines()
    except Exception:
        return []
    # Skip files with no relevant tokens quickly.
    text = "\n".join(lines)
    if "PermissionRegistry" not in text:
        return []
    errors: list[str] = []
    in_test_cfg = False
    brace_depth = 0
    for idx, line in enumerate(lines):
        stripped = line.strip()
        if stripped.startswith("//") or stripped.startswith("///") or stripped.startswith("//!"):
            continue
        # Track #[cfg(test)] modules loosely: if the file contains a
        # cfg(test) mod, allow register sites inside it by checking
        # proximity to the attribute (best-effort, matches existing guards).
        if "#[cfg(test)]" in line:
            in_test_cfg = True
        brace_depth += line.count("{") - line.count("}")
        if brace_depth < 0:
            brace_depth = 0
            in_test_cfg = False
        for pattern in REGISTER_PATTERNS:
            if pattern.search(line):
                # Allow responder-adjacent comments? No: any register
                # outside the owner is a violation, even in daemon code
                # (daemon only responds, never registers).
                if not in_test_cfg:
                    errors.append(f"  {rel}:{idx + 1}: {stripped}")
                break
    return errors


# --- Self-test --------------------------------------------------------------

# The guard's root-anchored paths, so a self-test can point every one of them
# at a synthetic tree. A path the detector reads but this table omits would
# leave part of the scan pointed at the real repository.
_SELF_TEST_PATHS = {
    "ROOT": "",
    "SRC": "src",
}

# The files the fixture must contain. The scan root itself is asserted to be
# non-empty separately: this guard's failure mode is a renamed directory
# leaving the walk with nothing to read, which passes silently.
_SELF_TEST_SOURCES = (
    "src/permission/approval.rs",
    "src/core/daemon.rs",
)

_CLEAN_RESULT = "approval-router guard passed"


def _run_at(root: Path) -> tuple[int, str]:
    """Run the guard's own main() against root, with its output captured."""
    saved = {name: globals()[name] for name in _SELF_TEST_PATHS}
    saved_argv = sys.argv
    buffer = io.StringIO()
    try:
        for name, rel in _SELF_TEST_PATHS.items():
            globals()[name] = root if rel == "" else root / rel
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

    def unchanged(tree: Path) -> None:
        return None

    def _write(tree: Path, rel: str, text: str) -> None:
        path = tree / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def register_outside_router(tree: Path) -> None:
        _write(
            tree,
            "src/core/daemon_injected.rs",
            "fn register_directly() { PermissionRegistry::register(pending); }\n",
        )

    def register_inside_test_module(tree: Path) -> None:
        _write(
            tree,
            "src/core/daemon_injected.rs",
            "#[cfg(test)]\nmod injected {\n"
            "    fn f() { PermissionRegistry::register(pending); }\n}\n",
        )

    def register_inside_router(tree: Path) -> None:
        # The owner itself is the one place a direct registration is allowed,
        # so a minimal owner fixture carrying one must still pass.
        _write(
            tree,
            "src/permission/approval.rs",
            "fn request(pending: Pending) { PermissionRegistry::register(pending); }\n",
        )

    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    # The regression: a second requester registers PermissionPending directly.
    case(
        "direct registration outside the router",
        register_outside_router,
        1,
        "PermissionRegistry::register",
    )
    # Two shapes the rule must keep accepting, so the guard is not merely a
    # text search that fails on its own subject.
    case("registration in the router", register_inside_router, 0, _CLEAN_RESULT)
    case(
        "registration inside a test module",
        register_inside_test_module,
        0,
        _CLEAN_RESULT,
    )

    # Anti-vacuity: the walk is the whole rule. Two guards in this repository
    # passed by scanning zero files after a directory rename, so the set the
    # guard walks is asserted to be non-empty in both the fixture and the tree.
    with tempfile.TemporaryDirectory() as tmp:
        tree = _synthetic_tree(real_root, Path(tmp))
        scanned = len(list((tree / "src").rglob("*.rs")))
        if scanned != len(_SELF_TEST_SOURCES):
            failures.append(
                "anti-vacuity: the fixture scan set is "
                f"{scanned} file(s), expected {len(_SELF_TEST_SOURCES)}"
            )
    real_scanned = len(list((real_root / "src").rglob("*.rs")))
    if real_scanned == 0:
        failures.append(
            "anti-vacuity: the real src/ scan set is empty, so the guard would "
            "pass by checking nothing"
        )

    if failures:
        for failure in failures:
            print(f"approval-router self-test failed: {failure}")
        return 1
    print(f"approval-router self-test ok (6 cases, {real_scanned} production files)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    violations: list[str] = []
    for rust_file in sorted(SRC.rglob("*.rs")):
        violations.extend(check_file(rust_file))
    if violations:
        print(
            "approval-router guard failed: production permission escalation "
            "must go through ApprovalRouter (src/permission/approval.rs):"
        )
        for violation in violations:
            print(violation)
        print(
            "\nMove new escalation paths behind ApprovalRouter::request_human_approval "
            "or route_escalation instead of registering PermissionPending directly."
        )
        return 1
    print("approval-router guard passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
