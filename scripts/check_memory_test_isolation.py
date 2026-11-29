#!/usr/bin/env python3
"""Keep memory-store tests isolated from the production user directory.

A test source path or a Rust cfg(test)-gated body may not construct the
production MemoryStore::new store. Every with_root call is also checked for
an obviously relative path literal; runtime construction remains the final
absolute-root authority.
"""

from __future__ import annotations

import argparse
import re
import sys
import tempfile
from pathlib import Path, PureWindowsPath

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import rust_test_scan as rts  # noqa: E402

_MEMORY_NEW = re.compile(r"\bMemoryStore\s*::\s*new\s*\(")
_MEMORY_WITH_ROOT = re.compile(r"\bMemoryStore\s*::\s*with_root\s*\(")
_PATH_CONSTRUCTOR = re.compile(
    r"\s*(?:(?:std\s*::\s*path\s*::\s*)?PathBuf\s*::\s*from"
    r"|(?:std\s*::\s*path\s*::\s*)?Path\s*::\s*new)\s*\("
)
_PATH_ASSIGNMENT = re.compile(
    r"\blet\s+(?:mut\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*"
    r"(?:(?:std::path::)?PathBuf::from|(?:std::path::)?Path::new)\s*\("
)
_EMPTY_PATH_ASSIGNMENT = re.compile(
    r"\blet\s+(?:mut\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*"
    r"(?:(?:std::path::)?PathBuf::new|(?:std::path::)?Path::new)\s*\(\s*\)"
)


def _line(text: str, offset: int) -> int:
    return text.count("\n", 0, offset) + 1


def _first_argument(mask: str, opening: int) -> tuple[int, int] | None:
    """Return the first argument span for a balanced Rust call."""
    start = opening + 1
    stack: list[str] = []
    pairs = {")": "(", "]": "[", "}": "{"}
    for index in range(start, len(mask)):
        char = mask[index]
        if char in "([{":
            stack.append(char)
        elif char in ")]}" :
            if not stack:
                return (start, index) if char == ")" else None
            if stack.pop() != pairs[char]:
                return None
        elif char == "," and not stack:
            return start, index
    return None


def _absolute_path_literal(value: str) -> bool:
    return Path(value).is_absolute() or PureWindowsPath(value).is_absolute()


def _relative_assignments(source) -> dict[str, str]:
    """Track direct relative PathBuf/Path literals assigned in this source."""
    assignments: dict[str, str] = {}
    for match in _PATH_ASSIGNMENT.finditer(source.mask):
        opening = source.mask.find("(", match.start(), match.end())
        span = _first_argument(source.mask, opening)
        if span is None:
            continue
        literal = next(
            (
                item
                for item in source.scan.literals
                if span[0] <= item.start < span[1] and item.kind == "string"
            ),
            None,
        )
        if literal is not None and not _absolute_path_literal(literal.content):
            assignments[match.group(1)] = literal.content
    for match in _EMPTY_PATH_ASSIGNMENT.finditer(source.mask):
        assignments[match.group(1)] = ""
    return assignments


def _relative_root_literal(
    source, start: int, end: int, assignments: dict[str, str]
) -> str | None:
    """Find a relative literal used as the root, not a joined path segment."""
    literals = [
        literal
        for literal in source.scan.literals
        if start <= literal.start < end and literal.kind == "string"
    ]
    if literals:
        first = literals[0]
        argument = source.mask[start:end]
        raw_argument = source.text[start:end]
        leading = len(raw_argument) - len(raw_argument.lstrip())
        direct_literal = first.start == start + leading
        path_constructor = _PATH_CONSTRUCTOR.match(argument) is not None
        if direct_literal or path_constructor:
            return None if _absolute_path_literal(first.content) else first.content
    variable = source.mask[start:end].strip()
    if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", variable):
        return assignments.get(variable)
    return None


def _expected_rejection_test(source, start: int, end: int) -> bool:
    """Allow a relative root only when the call explicitly asserts rejection."""
    lo = max(0, start - 180)
    hi = min(len(source.mask), end + 180)
    context = source.mask[lo:hi]
    return (
        "assert" in context
        and "Err" in context
        and "MemoryError::InvalidRoot" in context
    )


def _inspect_source(source) -> list[str]:
    violations: list[str] = []
    rel = source.rel
    is_test_path = "tests" in Path(rel).parts
    test_code = source.mask if is_test_path else rts.test_view(source.text, source.scan)

    for match in _MEMORY_NEW.finditer(test_code):
        violations.append(
            f"{rel}:{_line(source.text, match.start())}: test code constructs "
            "MemoryStore::new(); use an isolated with_root fixture instead"
        )

    assignments = _relative_assignments(source)
    for match in _MEMORY_WITH_ROOT.finditer(source.mask):
        opening = source.mask.find("(", match.start(), match.end())
        span = _first_argument(source.mask, opening)
        if span is None:
            continue
        relative = _relative_root_literal(source, *span, assignments)
        if relative is not None and not _expected_rejection_test(
            source, match.start(), span[1]
        ):
            violations.append(
                f"{rel}:{_line(source.text, match.start())}: MemoryStore::with_root "
                f"uses relative root {relative!r}"
            )
    return violations


def check_tree(root: Path) -> list[str]:
    """Find test-only production-store use and relative literal roots."""
    return [
        violation
        for source in rts.iter_source_files(root)
        for violation in _inspect_source(source)
    ]


def _write(root: Path, rel: str, text: str) -> None:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def _self_test() -> int:
    failures: list[str] = []
    actual = check_tree(ROOT)
    if actual:
        failures.append("the current repository must pass before fixture injection")
        for violation in actual:
            print(f"  unexpected: {violation}")

    with tempfile.TemporaryDirectory(prefix="codegg-memory-isolation-") as raw:
        scratch = Path(raw)
        _write(
            scratch,
            "src/memory_probe.rs",
            '#[cfg(test)] mod tests { fn fixture() { let _ = MemoryStore::with_root( '
            'std::env::temp_dir().join("memory"), false); } }\n',
        )
        if check_tree(scratch):
            failures.append("the clean isolated fixture must pass")

        _write(
            scratch,
            "src/memory_probe.rs",
            '#[cfg(test)] mod tests { fn fixture() { let _ = MemoryStore::new(); } }\n',
        )
        new_violations = check_tree(scratch)
        if not any("MemoryStore::new" in violation for violation in new_violations):
            failures.append("the guard did not reject MemoryStore::new in a cfg(test) body")
        else:
            print(f"  rejected cfg(test) MemoryStore::new: {new_violations[0]}")

        _write(
            scratch,
            "src/memory_probe.rs",
            "",
        )
        _write(
            scratch,
            "tests/memory_probe.rs",
            'fn fixture() { let relative = PathBuf::from("relative-memory-root"); '
            'let _ = MemoryStore::with_root(relative, false); }\n',
        )
        relative_violations = check_tree(scratch)
        if not any("relative root" in violation for violation in relative_violations):
            failures.append("the guard did not reject a relative with_root path")
        else:
            print(f"  rejected relative with_root path: {relative_violations[0]}")

    if failures:
        for failure in failures:
            print(f"ERROR: {failure}", file=sys.stderr)
        return 1
    print("memory test isolation guard self-test passed")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="prove the guard rejects test-only production and relative-root constructions",
    )
    args = parser.parse_args()
    if args.self_test:
        return _self_test()
    violations = check_tree(ROOT)
    if violations:
        for violation in violations:
            print(f"ERROR: {violation}", file=sys.stderr)
        print(f"{len(violations)} memory test isolation violation(s)", file=sys.stderr)
        return 1
    print("memory test isolation guard passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
