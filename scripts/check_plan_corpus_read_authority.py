#!/usr/bin/env python3
"""Keep the planning corpus as a narrowly scoped read-only tool allowance.

The corpus root may be selected only by the existing ReadTool registration.
It must not become a writer, execution, process, or sandbox grant. The
self-test injects both a writer grant and an execution grant and requires each
to be rejected.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ROOT_REFERENCE = re.compile(r"\b(?:plan_corpus_root|corpus_root)\b", re.IGNORECASE)
FORBIDDEN_GRANT = re.compile(
    r"with_allowed_root\s*\(|with_workdir\s*\(|"
    r"with_child_workspace_ceiling|"
    r"(?:write|writer|execution|process)[_-]?(?:roots?|grants?)\s*(?:\.|\[|=)|"
    r"(?:sandbox|grant).{0,40}\b(?:root|path)\b",
    re.IGNORECASE,
)


def rust_sources() -> list[Path]:
    sources: list[Path] = []
    for base in ("src", "crates"):
        root = ROOT / base
        if root.is_dir():
            sources.extend(sorted(root.rglob("*.rs")))
    return sources


def check(registry: str, read_tool: str, sources: list[tuple[str, str]]) -> list[str]:
    failures: list[str] = []
    if "read_tool.with_additional_read_root(binding.root.clone())" not in registry:
        failures.append("the corpus root must be attached only to the existing read tool")
    if "additional_read_roots: Vec<PathBuf>" not in read_tool:
        failures.append("ReadTool's additional read-only root list is missing")
    if "validate_path(original_path, &read_root)" not in read_tool:
        failures.append("additional roots must use the existing canonical path validator")
    for name, source in sources:
        for line_number, line in enumerate(source.splitlines(), 1):
            code = line.split("//", 1)[0]
            if ROOT_REFERENCE.search(code) and FORBIDDEN_GRANT.search(code):
                failures.append(
                    f"{name}:{line_number}: corpus root appears in a writer/execution grant"
                )
    return failures


def main() -> int:
    registry_path = ROOT / "src/tool/mod.rs"
    read_path = ROOT / "src/tool/read.rs"
    registry = registry_path.read_text(encoding="utf-8")
    read_tool = read_path.read_text(encoding="utf-8")
    sources = [(str(path.relative_to(ROOT)), path.read_text(encoding="utf-8")) for path in rust_sources()]

    if "--self-test" in sys.argv[1:]:
        for injected in (
            "write_tool.with_allowed_root(plan_corpus_root);",
            "execution_roots.push(plan_corpus_root);",
        ):
            failures = check(registry, read_tool, sources + [("injected.rs", injected)])
            if not failures:
                print(f"self-test failed to reject: {injected}", file=sys.stderr)
                return 1
        print("planning-corpus read-authority self-test passed (writer and execution grants rejected)")
        return 0

    failures = check(registry, read_tool, sources)
    if failures:
        print("planning-corpus read-authority check failed:", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1
    print("planning-corpus read-authority check passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
