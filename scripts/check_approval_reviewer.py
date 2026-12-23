#!/usr/bin/env python3
"""Static guard: automatic approval reviewer isolation (M006).

The reviewer (`src/permission/reviewer.rs`) is an authorization helper, not a
general reasoning subagent. It must keep a small read-only tool surface and
must never become a second policy or containment owner:

- exact tool palette: read/glob/grep/list/diff/git_read only;
- no PermissionPending registration, human-approval wait, or ApprovalRouter
  recursion (the router owns the single human-wait path);
- no mutating/process/shell/network/subagent construction (bash, terminal,
  edit/write/patch/replace, task/subagent, webfetch/websearch/research);
- no approval-mode/sandbox-profile mutation (set_approval_mode,
  set_sandbox_profile);
- Automatic escalations in `src/agent/tool_batch.rs` resolve through the
  reviewer helper rather than inventing a second routing path.

Run:
  python3 scripts/check_approval_reviewer.py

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
REVIEWER = ROOT / "src" / "permission" / "reviewer.rs"
TOOL_BATCH = ROOT / "src" / "agent" / "tool_batch.rs"

EXPECTED_PALETTE = ["read", "glob", "grep", "list", "diff", "git_read"]

FORBIDDEN_PATTERNS = [
    (re.compile(r"PermissionRegistry::register"), "PermissionRegistry registration"),
    (re.compile(r"PermissionPending"), "PermissionPending publish"),
    (re.compile(r"request_human_approval"), "human-approval wait"),
    (re.compile(r"ApprovalRouter"), "ApprovalRouter recursion"),
    (re.compile(r"set_approval_mode"), "approval-mode mutation"),
    (re.compile(r"set_sandbox_profile"), "sandbox-profile mutation"),
    (re.compile(r"TaskTool"), "subagent/task construction"),
    (re.compile(r"SubAgent"), "subagent construction"),
    (re.compile(r"tool::bash"), "shell tool import"),
    (re.compile(r"tool::terminal"), "terminal tool import"),
    (re.compile(r"tool::(edit|write|apply_patch|replace)"), "mutation tool import"),
    (re.compile(r"tool::(webfetch|websearch|research)"), "network tool import"),
    (re.compile(r'"bash"'), "bash tool reference"),
    (re.compile(r'"terminal"'), "terminal tool reference"),
    (re.compile(r'"task"'), "task tool reference"),
]


def check_palette(text: str) -> list[str]:
    errors: list[str] = []
    match = re.search(
        r"pub const REVIEWER_ALLOWED_TOOLS[^=]*=\s*&\[([^\]]*)\]", text
    )
    if not match:
        return ["REVIEWER_ALLOWED_TOOLS constant not found"]
    names = re.findall(r'"([^"]+)"', match.group(1))
    if names != EXPECTED_PALETTE:
        errors.append(
            f"reviewer tool palette is {names}, expected {EXPECTED_PALETTE}"
        )
    return errors


def check_forbidden(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    lines = text.splitlines()
    in_test_cfg = False
    for idx, line in enumerate(lines):
        stripped = line.strip()
        if stripped.startswith("//"):
            continue
        if "#[cfg(test)]" in line:
            in_test_cfg = True
        if in_test_cfg:
            continue
        for pattern, label in FORBIDDEN_PATTERNS:
            if pattern.search(line):
                errors.append(f"  {path}:{idx + 1}: {label}: {stripped}")
                break
    return errors


def check_tool_batch_wiring() -> list[str]:
    errors: list[str] = []
    try:
        text = TOOL_BATCH.read_text()
    except OSError as exc:
        return [f"cannot read tool_batch.rs: {exc}"]
    if "resolve_automatic_escalation" not in text:
        errors.append("tool_batch.rs: Automatic reviewer helper not wired")
    if "RegistryReviewerInvestigator" not in text:
        errors.append("tool_batch.rs: read-only reviewer investigator not wired")
    if "ProviderReviewerBackend" not in text:
        errors.append("tool_batch.rs: provider reviewer backend not wired")
    if "reviewer_denial_counts" not in text:
        errors.append("tool_batch.rs: equivalent-denial backstop not wired")
    return errors


# --- Self-test --------------------------------------------------------------

# The guard's root-anchored paths, so a self-test can point every one of them
# at a synthetic tree. A path the detector reads but this table omits would
# leave part of the scan pointed at the real repository, and the case would
# assert nothing about it.
_SELF_TEST_PATHS = {
    "ROOT": "",
    "REVIEWER": "src/permission/reviewer.rs",
    "TOOL_BATCH": "src/agent/tool_batch.rs",
}

_SELF_TEST_SOURCES = (
    "src/permission/reviewer.rs",
    "src/agent/tool_batch.rs",
)

_CLEAN_RESULT = "approval-reviewer guard passed"


def _run_at(root: Path) -> tuple[int, str]:
    """Run the guard's own main() against root, with its output captured.

    Calling main() rather than re-deriving the checks is the point: the
    self-test proves the entry point the gates run, not a private helper the
    entry point might no longer reach.
    """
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

    def widen_palette(tree: Path) -> None:
        path = tree / "src/permission/reviewer.rs"
        text = path.read_text(encoding="utf-8")
        marker = "pub const REVIEWER_ALLOWED_TOOLS"
        start = text.index(marker)
        opening = text.index("= &[", start)
        closing = text.index("]", opening)
        text = text[:closing] + ', "bash", ' + text[closing:]
        path.write_text(text, encoding="utf-8")

    def rename_palette_constant(tree: Path) -> None:
        path = tree / "src/permission/reviewer.rs"
        text = path.read_text(encoding="utf-8")
        path.write_text(
            text.replace("REVIEWER_ALLOWED_TOOLS", "REVIEWER_TOOLS"), encoding="utf-8"
        )

    def import_forbidden_tool(tree: Path) -> None:
        path = tree / "src/permission/reviewer.rs"
        text = path.read_text(encoding="utf-8")
        path.write_text("use crate::bus::PermissionPending;\n" + text, encoding="utf-8")

    def unwire_tool_batch(tree: Path) -> None:
        path = tree / "src/agent/tool_batch.rs"
        text = path.read_text(encoding="utf-8")
        patched = text.replace("resolve_automatic_escalation", "review_escalation")
        if patched == text:
            raise AssertionError("self-test could not locate resolve_automatic_escalation")
        path.write_text(patched, encoding="utf-8")

    # The clean fixture must be accepted: a guard that rejects everything would
    # pass every defect case below while being useless.
    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    # A palette that gains a shell tool is the regression the constant exists
    # to catch.
    case("reviewer palette widened", widen_palette, 1, "reviewer tool palette is")
    # A renamed constant must not silently disable the palette check.
    case(
        "palette constant renamed",
        rename_palette_constant,
        1,
        "REVIEWER_ALLOWED_TOOLS constant not found",
    )
    # The read-only boundary: a bus-registration import is the first step back
    # toward a second human-wait path.
    case("forbidden import added", import_forbidden_tool, 1, "PermissionPending publish")
    # ... and a dropped tool_batch wiring must be reported, not tolerated.
    case(
        "automatic reviewer unwired",
        unwire_tool_batch,
        1,
        "Automatic reviewer helper not wired",
    )

    # Anti-vacuity: the palette detector reads a constant out of a file. If the
    # file were relocated or emptied the detector would answer "not found",
    # which this case proves is a failure rather than a silent pass.
    with tempfile.TemporaryDirectory() as tmp:
        tree = _synthetic_tree(real_root, Path(tmp))
        (tree / "src/permission/reviewer.rs").write_text("", encoding="utf-8")
        code, output = _run_at(tree)
    if code != 1 or "constant not found" not in output:
        failures.append(
            "anti-vacuity: an empty reviewer.rs was not reported as a missing "
            f"palette constant; got exit {code} and {output.strip()!r}"
        )

    if failures:
        for failure in failures:
            print(f"approval-reviewer self-test failed: {failure}")
        return 1
    print("approval-reviewer self-test ok (6 cases)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    errors: list[str] = []
    try:
        text = REVIEWER.read_text()
    except OSError as exc:
        print(f"approval-reviewer guard failed: cannot read reviewer.rs: {exc}")
        return 1
    errors.extend(check_palette(text))
    errors.extend(check_forbidden(Path("src/permission/reviewer.rs"), text))
    errors.extend(check_tool_batch_wiring())
    if errors:
        print("approval-reviewer guard failed:")
        for error in errors:
            print(error)
        print(
            "\nKeep the reviewer read-only, recursion-free, and ceiling-preserving; "
            "route Automatic escalations through the reviewer helper."
        )
        return 1
    print("approval-reviewer guard passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
