#!/usr/bin/env python3
"""Guard against path-derived canonical ProjectId construction.

The canonical project-storage module is included in the scan. ``--fixture``
lets closure tests prove that an intentionally invalid path-derived identity
is rejected without putting that invalid code in the production source tree.
"""

from __future__ import annotations

import contextlib
import io
import re
import shutil
import sys
import tempfile
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
IDENTITY_MODULE = ROOT / "crates/codegg-core/src/identity.rs"
SOURCE_ROOT = ROOT / "crates/codegg-core/src"
AUTHORITATIVE_MODULES = {
    ROOT / "crates/codegg-core/src/project_storage.rs",
    ROOT / "crates/codegg-core/src/context.rs",
}
DAEMON_PROTOCOL_SOURCES = {
    ROOT / "src/core/daemon.rs",
    ROOT / "src/server/routes/project.rs",
    ROOT / "src/server/routes/session.rs",
    ROOT / "src/server/ws.rs",
}
MARKER = "identity-path-guard: project IDs must not be derived from paths"
FORBIDDEN_PATTERNS = (
    re.compile(r"ProjectId::new_unchecked\b"),
    re.compile(r"ProjectId::from_path\b"),
    re.compile(r"ProjectId::parse\(\s*&?(?:path|directory|canonical_root)\b"),
    re.compile(r"ProjectId::parse\(\s*&?\w+\.(?:to_string_lossy|display)\b"),
    re.compile(r"project_id\s*:\s*(?:directory|project_dir)\b"),
    re.compile(r"id\s*:\s*state\.project_dir\b"),
    re.compile(r"\b\w+\.project_id\s*(?:!=|==)\s*state\.project_dir\b"),
)


def find_violations(text: str) -> list[str]:
    return [pattern.pattern for pattern in FORBIDDEN_PATTERNS if pattern.search(text)]


# --- Self-test --------------------------------------------------------------

# The guard's root-anchored paths and the two sets it walks. Pointing them at a
# fixture repoints every rule at once.
_SELF_TEST_PATHS = {
    "ROOT": "",
    "IDENTITY_MODULE": "crates/codegg-core/src/identity.rs",
    "SOURCE_ROOT": "crates/codegg-core/src",
    "AUTHORITATIVE_MODULES": {
        "crates/codegg-core/src/project_storage.rs",
        "crates/codegg-core/src/context.rs",
    },
    "DAEMON_PROTOCOL_SOURCES": {
        "src/core/daemon.rs",
        "src/server/routes/project.rs",
        "src/server/routes/session.rs",
        "src/server/ws.rs",
    },
}

_SELF_TEST_SOURCES = (
    "crates/codegg-core/src/identity.rs",
    "crates/codegg-core/src/project_storage.rs",
    "crates/codegg-core/src/context.rs",
    "src/core/daemon.rs",
    "src/server/routes/project.rs",
    "src/server/routes/session.rs",
    "src/server/ws.rs",
)

_CLEAN_RESULT = "identity path guard seam: no forbidden ProjectId construction found"


def _run_at(root: Path, extra_argv: tuple[str, ...] = ()) -> tuple[int, str]:
    """Run the guard's own main() against root, with its output captured."""
    saved = {name: globals()[name] for name in _SELF_TEST_PATHS}
    saved_argv = sys.argv
    buffer = io.StringIO()
    try:
        for name, spec in _SELF_TEST_PATHS.items():
            globals()[name] = _resolve(root, spec)
        sys.argv = [saved_argv[0], *extra_argv]
        with contextlib.redirect_stdout(buffer), contextlib.redirect_stderr(buffer):
            try:
                code = main()
            except SystemExit as exit_request:
                code = exit_request.code if isinstance(exit_request.code, int) else 1
    finally:
        globals().update(saved)
        sys.argv = saved_argv
    return code, buffer.getvalue()


def _resolve(root: Path, spec):
    if spec == "":
        return root
    if isinstance(spec, (list, tuple, set, frozenset)):
        return type(spec)(root / rel for rel in spec)
    return root / spec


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

    def edit(tree: Path, rel: str, mutate_text) -> None:
        path = tree / rel
        original = path.read_text(encoding="utf-8")
        patched = mutate_text(original)
        if patched == original:
            raise AssertionError(f"self-test mutation did not change {rel}")
        path.write_text(patched, encoding="utf-8")

    def append(tree: Path, rel: str, extra: str) -> None:
        edit(tree, rel, lambda text: text + "\n" + extra + "\n")

    def unchanged(tree: Path) -> None:
        return None

    def path_derived_id_in_the_daemon(tree: Path) -> None:
        append(
            tree,
            "src/core/daemon.rs",
            "fn injected(path: &Path) { let _ = ProjectId::new_unchecked(path); }",
        )

    def path_derived_id_in_the_core(tree: Path) -> None:
        append(
            tree,
            "crates/codegg-core/src/project_storage.rs",
            "fn injected(path: &Path) { let _ = ProjectId::from_path(path); }",
        )

    def marker_removed(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/identity.rs",
            lambda text: text.replace(
                "identity-path-guard: project IDs must not be derived from paths",
                "identity guard marker",
            ),
        )

    def daemon_source_missing(tree: Path) -> None:
        (tree / "src/server/ws.rs").unlink()

    def authoritative_module_missing(tree: Path) -> None:
        (tree / "crates/codegg-core/src/context.rs").unlink()

    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    case(
        "path-derived identity in a daemon source",
        path_derived_id_in_the_daemon,
        1,
        "ProjectId::new_unchecked",
    )
    case(
        "path-derived identity in the core scan",
        path_derived_id_in_the_core,
        1,
        "ProjectId::from_path",
    )
    case("guard marker removed", marker_removed, 1, "identity path guard marker is missing")
    case(
        "daemon source moved away",
        daemon_source_missing,
        1,
        "missing daemon/protocol source",
    )
    case(
        "authoritative module moved away",
        authoritative_module_missing,
        1,
        "missing authoritative identity module",
    )

    # The documented --fixture entry is itself an injection point, so both
    # directions are proved: a clean fixture passes and a defective one fails.
    with tempfile.TemporaryDirectory() as tmp:
        tree = _synthetic_tree(real_root, Path(tmp))
        clean_fixture = tree / "clean_fixture.rs"
        clean_fixture.write_text("fn f() { let _ = ProjectId::parse(id); }\n", encoding="utf-8")
        code, output = _run_at(tree, ("--fixture", str(clean_fixture)))
        if code != 0 or "fixture passed identity path guard" not in output:
            failures.append(
                "--fixture clean case: expected exit 0 and the pass line; got "
                f"exit {code} and {output.strip()!r}"
            )
        dirty_fixture = tree / "dirty_fixture.rs"
        dirty_fixture.write_text("fn f() { let _ = ProjectId::from_path(p); }\n", encoding="utf-8")
        code, output = _run_at(tree, ("--fixture", str(dirty_fixture)))
        if code != 1 or "ProjectId::from_path" not in output:
            failures.append(
                "--fixture defect case: expected exit 1 and the pattern name; got "
                f"exit {code} and {output.strip()!r}"
            )

    # Anti-vacuity: the core scan is a directory walk. A moved crate root would
    # leave it scanning nothing, and the two fixed lists would still pass.
    for rel in ("crates/codegg-core/src", "src"):
        walked = len(list((real_root / rel).rglob("*.rs")))
        if walked == 0:
            failures.append(
                f"anti-vacuity: the {rel}/ walk finds no Rust files, so the scan "
                "would check nothing"
            )

    if failures:
        for failure in failures:
            print(f"identity-path-usage self-test failed: {failure}")
        return 1
    print("identity-path-usage self-test ok (8 cases)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    if MARKER not in IDENTITY_MODULE.read_text(encoding="utf-8"):
        print("identity path guard marker is missing", file=sys.stderr)
        return 1

    if len(sys.argv) == 3 and sys.argv[1] == "--fixture":
        fixture = Path(sys.argv[2]).resolve()
        if not fixture.exists():
            print(f"fixture does not exist: {fixture}", file=sys.stderr)
            return 2
        violations = [
            f"{fixture.relative_to(ROOT) if fixture.is_relative_to(ROOT) else fixture}: {pattern}"
            for pattern in find_violations(fixture.read_text(encoding="utf-8"))
        ]
        if violations:
            print("path-derived ProjectId construction detected:", file=sys.stderr)
            print("\n".join(violations), file=sys.stderr)
            return 1
        print("fixture passed identity path guard")
        return 0

    violations: list[str] = []
    for source in SOURCE_ROOT.rglob("*.rs"):
        if source == IDENTITY_MODULE:
            continue
        text = source.read_text(encoding="utf-8")
        for pattern in find_violations(text):
            violations.append(f"{source.relative_to(ROOT)}: {pattern}")

    for source in DAEMON_PROTOCOL_SOURCES:
        if not source.exists():
            violations.append(f"missing daemon/protocol source: {source.relative_to(ROOT)}")
            continue
        for pattern in find_violations(source.read_text(encoding="utf-8")):
            violations.append(f"{source.relative_to(ROOT)}: {pattern}")

    for source in AUTHORITATIVE_MODULES:
        if not source.exists():
            violations.append(f"missing authoritative identity module: {source.relative_to(ROOT)}")

    if violations:
        print("path-derived ProjectId construction detected:", file=sys.stderr)
        print("\n".join(violations), file=sys.stderr)
        return 1

    print("identity path guard seam: no forbidden ProjectId construction found")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
