#!/usr/bin/env python3
"""Static guard for bounded, metadata-only project discovery.

The discovery module is intentionally a core-only boundary.  This guard keeps
future changes from turning it into an activation path or an unbounded crawler.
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
MODULE = ROOT / "crates/codegg-core/src/project_discovery.rs"
LIB = ROOT / "crates/codegg-core/src/lib.rs"


def production_source() -> str:
    source = MODULE.read_text(encoding="utf-8")
    # Tests may create fixture directories; the production guard deliberately
    # excludes that section.
    return source.split("#[cfg(test)]", 1)[0]


def check_module_and_export() -> bool:
    if not MODULE.is_file():
        print("  FAIL: project_discovery.rs is missing")
        return False
    if "pub mod project_discovery" not in LIB.read_text(encoding="utf-8"):
        print("  FAIL: codegg-core does not export project_discovery")
        return False
    return True


def check_explicit_bounds() -> bool:
    source = production_source()
    required = ("MAX_", "max_depth", "max_entries", "max_candidates", "max_elapsed", "CancellationToken")
    missing = [item for item in required if item not in source]
    if missing:
        print(f"  FAIL: discovery bounds/cancellation markers missing: {', '.join(missing)}")
        return False
    return True


def check_no_activation_imports() -> bool:
    source = production_source()
    forbidden = (
        r"use\s+.*(?:egglsp|provider|agent|workspace_services)",
        r"(?:Lsp|Indexer|Provider|AgentLoop|WorkspaceServices)",
        r"(?:Command::new|tokio::process|std::process)",
    )
    for pattern in forbidden:
        if re.search(pattern, source, re.IGNORECASE):
            print(f"  FAIL: activation/process dependency pattern found: {pattern}")
            return False
    return True


def check_no_candidate_writes_or_cwd() -> bool:
    source = production_source()
    forbidden = (
        r"std::env::current_dir",
        r"(?:create|remove|rename|write)_dir",
        r"fs::write",
        r"File::create",
        r"OpenOptions",
    )
    for pattern in forbidden:
        if re.search(pattern, source):
            print(f"  FAIL: candidate write/process-cwd pattern found: {pattern}")
            return False
    return True


def check_remote_locators_not_scanned() -> bool:
    source = production_source()
    for line in source.splitlines():
        if re.search(r"(?:Ssh|LinkedNode|remote)", line, re.IGNORECASE) and re.search(
            r"(?:PathBuf::from|canonicalize|scan)", line
        ):
            print("  FAIL: remote locator data is converted into a local scan path")
            return False
    return True


# --- Self-test --------------------------------------------------------------

# The guard's root-anchored paths, so a self-test can point every one of them
# at a synthetic tree instead of re-reading the repository.
_SELF_TEST_PATHS = {
    "ROOT": "",
    "MODULE": "crates/codegg-core/src/project_discovery.rs",
    "LIB": "crates/codegg-core/src/lib.rs",
}

_SELF_TEST_SOURCES = (
    "crates/codegg-core/src/project_discovery.rs",
    "crates/codegg-core/src/lib.rs",
)

_CLEAN_RESULT = "5/5 discovery invariant checks passed."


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

    def edit(tree: Path, rel: str, mutate_text) -> None:
        path = tree / rel
        original = path.read_text(encoding="utf-8")
        patched = mutate_text(original)
        if patched == original:
            raise AssertionError(f"self-test mutation did not change {rel}")
        path.write_text(patched, encoding="utf-8")

    def unchanged(tree: Path) -> None:
        return None

    def inject_production(text: str, line: str) -> str:
        """Insert a line into the production half, before any test module."""
        marker = "#[cfg(test)]"
        index = text.find(marker)
        if index == -1:
            return text + "\n" + line + "\n"
        return text[:index] + line + "\n" + text[index:]

    def drop_bounds(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/project_discovery.rs",
            lambda text: text.replace("MAX_", "LIMIT_"),
        )

    def drop_export(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/lib.rs",
            lambda text: text.replace(
                "pub mod project_discovery", "mod project_discovery"
            ),
        )

    def activation_dependency(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/project_discovery.rs",
            lambda text: inject_production(text, "use crate::provider::ProviderRegistry;"),
        )

    def process_cwd(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/project_discovery.rs",
            lambda text: inject_production(text, "let _cwd = std::env::current_dir();"),
        )

    def activation_in_test_module(tree: Path) -> None:
        # Test code may build fixtures; only the production half is bounded.
        edit(
            tree,
            "crates/codegg-core/src/project_discovery.rs",
            lambda text: text + "\nuse crate::provider::ProviderRegistry;\n",
        )

    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    case("bounds removed", drop_bounds, 1, "discovery bounds/cancellation markers missing")
    case("module export removed", drop_export, 1, "does not export project_discovery")
    case(
        "activation dependency in production",
        activation_dependency,
        1,
        "activation/process dependency pattern found",
    )
    case(
        "process cwd read in production",
        process_cwd,
        1,
        "candidate write/process-cwd pattern found",
    )
    # The production/test split must keep exempting test code, or the guard
    # becomes a false-positive machine and gets narrowed or dropped.
    case(
        "activation dependency only in test code",
        activation_in_test_module,
        0,
        _CLEAN_RESULT,
    )

    # Anti-vacuity: every rule reads production_source(), which is the text
    # before the first test module. A file that opened with one would leave
    # every rule scanning an empty string and passing.
    production = (real_root / "crates/codegg-core/src/project_discovery.rs").read_text(
        encoding="utf-8"
    ).split("#[cfg(test)]", 1)[0]
    if not production.strip():
        failures.append(
            "anti-vacuity: project_discovery.rs has no production text before its "
            "test module, so every bound would be checked against nothing"
        )

    if failures:
        for failure in failures:
            print(f"discovery-invariants self-test failed: {failure}")
        return 1
    print("discovery-invariants self-test ok (7 cases)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    checks = [
        ("module and export", check_module_and_export),
        ("explicit finite bounds", check_explicit_bounds),
        ("no activation/process imports", check_no_activation_imports),
        ("no candidate writes or cwd inference", check_no_candidate_writes_or_cwd),
        ("remote locators remain inert", check_remote_locators_not_scanned),
    ]
    results = [(name, check()) for name, check in checks]
    for name, ok in results:
        print(f"  [{'PASS' if ok else 'FAIL'}] {name}")
    passed = sum(ok for _, ok in results)
    print(f"{passed}/{len(results)} discovery invariant checks passed.")
    return 0 if passed == len(results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
