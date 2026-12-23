#!/usr/bin/env python3
"""Static guard for the C005 delegated idle-continuation entry (ADR-0031).

`CoreDaemon::submit_idle_continuation_turn` is daemon-internal delegated
admission: no CoreRequest variant, no transport route, no bearer. The ADR
restricts it to exactly two call sites — the post-commit fanout wake
(`maybe_dispatch_idle_continuation`) and the bounded restart twin
(`reconcile_idle_continuation_wakes`). Any other caller would be a
general daemon-may-submit-as-anyone backdoor.

Checks:
1. The definition lives in `src/core/daemon_continuation.rs`.
2. Every *call* of `submit_idle_continuation_turn(` outside the definition
   is inside one of the two permitted caller functions, in an allowed file.
3. No `CoreRequest` variant mentions dispatch (dispatch is never a wire op).

Exit code 0 if all checks pass, 1 if any fail.
"""

from __future__ import annotations

import contextlib
import io
import re
import shutil
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
CONTINUATION_MODULE = REPO_ROOT / "src" / "core" / "daemon_continuation.rs"
PROTOCOL_CORE = REPO_ROOT / "crates" / "codegg-protocol" / "src" / "core.rs"

ENTRY = "submit_idle_continuation_turn"
PERMITTED_CALLERS = {
    "maybe_dispatch_idle_continuation",
    "reconcile_idle_continuation_wakes",
}
PERMITTED_FILES = {
    "src/core/daemon_continuation.rs",
    "src/core/daemon_bootstrap.rs",
}


def _read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def check_definition_site() -> bool:
    source = _read(CONTINUATION_MODULE)
    if f"pub(crate) async fn {ENTRY}" not in source and f"pub async fn {ENTRY}" not in source:
        print(f"  FAIL: {ENTRY} definition not found in daemon_continuation.rs")
        return False
    return True


def check_call_sites() -> bool:
    ok = True
    # Definition + declaration lines that are not calls.
    definition = re.compile(rf"async fn {ENTRY}\s*\(")
    for path in sorted((REPO_ROOT / "src").rglob("*.rs")):
        # Skip our own guard-adjacent unit tests only if they never call.
        source = _read(path)
        for match in re.finditer(rf"{ENTRY}\s*\(", source):
            start = match.start()
            line_start = source.rfind("\n", 0, start) + 1
            line_end = source.find("\n", match.end())
            line = source[line_start:line_end if line_end != -1 else len(source)]
            if definition.search(line):
                continue  # the definition itself
            if "maybe_dispatch_idle_continuation" in line and "async fn" in line:
                continue
            # Enclosing function: nearest preceding `async fn F(` / `fn F(`.
            preceding = source[:start]
            fns = re.findall(r"(?:async\s+)?fn\s+(\w+)\s*[<(]", preceding)
            caller = fns[-1] if fns else "<top-level>"
            rel = str(path.relative_to(REPO_ROOT))
            if caller not in PERMITTED_CALLERS or rel not in PERMITTED_FILES:
                print(
                    f"  FAIL: {ENTRY} called from {caller}() in {rel} "
                    f"(permitted: {sorted(PERMITTED_CALLERS)})"
                )
                ok = False
    return ok


def check_no_wire_dispatch() -> bool:
    source = _read(PROTOCOL_CORE)
    match = re.search(r"pub enum CoreRequest \{(.*?)\n\}", source, re.DOTALL)
    if not match:
        print("  FAIL: CoreRequest enum not found")
        return False
    body = match.group(1)
    for forbidden in ("Dispatch", "dispatch", "IdleContinuationSubmit", "idle_continuation_turn"):
        if forbidden in body:
            print(f"  FAIL: CoreRequest carries a dispatch surface ({forbidden})")
            return False
    return True


# --- Self-test --------------------------------------------------------------

# The guard walks REPO_ROOT/src for call sites and reads two fixed files, so
# pointing REPO_ROOT at a fixture repoints every rule at once.
_SELF_TEST_PATHS = {
    "REPO_ROOT": "",
    "CONTINUATION_MODULE": "src/core/daemon_continuation.rs",
    "PROTOCOL_CORE": "crates/codegg-protocol/src/core.rs",
}

_SELF_TEST_SOURCES = (
    "src/core/daemon_continuation.rs",
    "src/core/daemon_bootstrap.rs",
    "crates/codegg-protocol/src/core.rs",
)

_CLEAN_RESULT = "check_idle_continuation_callsites: all checks pass"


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
    real_root = REPO_ROOT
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

    def edit(tree: Path, rel: str, mutate_text) -> None:
        path = tree / rel
        original = path.read_text(encoding="utf-8")
        patched = mutate_text(original)
        if patched == original:
            raise AssertionError(f"self-test mutation did not change {rel}")
        path.write_text(patched, encoding="utf-8")

    def write(tree: Path, rel: str, text: str) -> None:
        path = tree / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def unchanged(tree: Path) -> None:
        return None

    def entry_renamed(tree: Path) -> None:
        edit(
            tree,
            "src/core/daemon_continuation.rs",
            lambda text: text.replace(ENTRY, "submit_idle_turn"),
        )

    def third_caller(tree: Path) -> None:
        write(
            tree,
            "src/core/daemon_injected.rs",
            "async fn evil(&self) { self."
            + ENTRY
            + "(turn).await; }\n",
        )

    def permitted_caller(tree: Path) -> None:
        # The fan-out and the restart twin are the two permitted callers, in
        # two permitted files. The gate must keep accepting them.
        write(
            tree,
            "src/core/daemon_bootstrap.rs",
            "async fn reconcile_idle_continuation_wakes(&self) { self."
            + ENTRY
            + "(turn).await; }\n",
        )

    def dispatch_becomes_a_wire_operation(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-protocol/src/core.rs",
            lambda text: text.replace(
                "pub enum CoreRequest {", "pub enum CoreRequest {\n    Dispatch,", 1
            ),
        )

    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    case("entry definition renamed", entry_renamed, 1, "definition not found")
    case(
        "a third caller outside the permitted files",
        third_caller,
        1,
        "called from evil() in src/core/daemon_injected.rs",
    )
    case("permitted restart twin caller", permitted_caller, 0, _CLEAN_RESULT)
    case(
        "dispatch becomes a wire operation",
        dispatch_becomes_a_wire_operation,
        1,
        "CoreRequest carries a dispatch surface",
    )

    # Anti-vacuity: rule 2 is a directory walk, and an empty walk passes every
    # call site by finding none of them.
    walked = len(list((real_root / "src").rglob("*.rs")))
    if walked == 0:
        failures.append(
            "anti-vacuity: the src/ walk finds no Rust files, so no call site "
            "would be checked"
        )

    if failures:
        for failure in failures:
            print(f"idle-continuation-callsites self-test failed: {failure}")
        return 1
    print(f"idle-continuation-callsites self-test ok (5 cases, {walked} sources)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    checks = [
        ("delegated entry defined once", check_definition_site),
        ("call sites restricted to fanout + twin", check_call_sites),
        ("dispatch is never a wire operation", check_no_wire_dispatch),
    ]
    failed = []
    for name, check in checks:
        try:
            passed = check()
        except OSError as error:
            print(f"  FAIL: {name}: {error}")
            passed = False
        print(f"  {'ok' if passed else 'FAIL'}: {name}")
        if not passed:
            failed.append(name)
    if failed:
        print(f"check_idle_continuation_callsites: {len(failed)} failing")
        return 1
    print("check_idle_continuation_callsites: all checks pass")
    return 0


if __name__ == "__main__":
    sys.exit(main())
