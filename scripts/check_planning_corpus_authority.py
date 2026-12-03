#!/usr/bin/env python3
"""Keep the planning corpus as a read-only model-facing grant.

The daemon's repository-binding module owns the corpus root and Git lifecycle.
The only model-facing filesystem allowance is ReadTool's additional read root;
it must never be copied into a writer, process, or sandbox grant.
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REGISTRY = "src/tool/mod.rs"
READ_TOOL = "src/tool/read.rs"
BINDING = "src/plan_corpus_repository_binding.rs"
MANIFEST = "docs/writer-disposition.toml"
EXPECTED_READ_GRANT = "read_tool.with_additional_read_root(binding.root.clone())"


def authority_violations(registry: str, read_tool: str, manifest: str) -> list[str]:
    failures: list[str] = []
    if EXPECTED_READ_GRANT not in registry:
        failures.append(f"{REGISTRY}: corpus root must be granted only to ReadTool")
    for line_no, line in enumerate(registry.splitlines(), 1):
        if "binding.root" in line and EXPECTED_READ_GRANT not in line:
            failures.append(
                f"{REGISTRY}:{line_no}: corpus root escaped the read-only ReadTool grant"
            )
    if "pub fn with_additional_read_root" not in read_tool:
        failures.append(f"{READ_TOOL}: additional read-root support is missing")
    if "additional_read_roots" not in read_tool:
        failures.append(f"{READ_TOOL}: additional root is not isolated to ReadTool")

    entry = re.search(
        r"(?ms)^\[\[root\]\]\s*id = \"module\.plan_corpus_repository_binding\"\n.*?(?=^\[\[root\]\]|\Z)",
        manifest,
    )
    if entry is None:
        failures.append(f"{MANIFEST}: daemon corpus lifecycle disposition is missing")
    else:
        disposition = entry.group(0)
        for field in (
            'path = "src/plan_corpus_repository_binding.rs"',
            'surface = "daemon"',
            'scope = "non-checkout"',
            'locator = "managed-root:',
        ):
            if field not in disposition:
                failures.append(f"{MANIFEST}: corpus lifecycle disposition lacks {field}")
    return failures


def self_test(registry: str, read_tool: str, manifest: str) -> bool:
    injected = registry + "\nwrite_tool.with_allowed_root(binding.root.clone());\n"
    failures = authority_violations(injected, read_tool, manifest)
    return any("escaped the read-only ReadTool grant" in failure for failure in failures)


def main() -> int:
    registry = (ROOT / REGISTRY).read_text(encoding="utf-8")
    read_tool = (ROOT / READ_TOOL).read_text(encoding="utf-8")
    manifest = (ROOT / MANIFEST).read_text(encoding="utf-8")
    if "--self-test" in sys.argv[1:]:
        if not self_test(registry, read_tool, manifest):
            print("planning-corpus authority self-test failed: injected writer grant was accepted")
            return 1
        print("planning-corpus authority self-test passed")
    failures = authority_violations(registry, read_tool, manifest)
    if failures:
        print("planning-corpus authority check failed:")
        for failure in failures:
            print(f"  - {failure}")
        return 1
    print("planning-corpus authority check passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
