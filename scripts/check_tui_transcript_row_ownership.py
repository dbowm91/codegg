#!/usr/bin/env python3
"""Guard transcript row ownership and shared search-chrome accounting.

The layout cache records the rows produced by the transcript builder. A part
lookup must only return a recorded range that contains the requested row, and
both rendering and viewport resolution must use the same search-chrome
accessor. The Rust checks run over the scanner's production view so test-only
code, comments and literals cannot satisfy them.

Usage:
    python3 scripts/check_tui_transcript_row_ownership.py
    python3 scripts/check_tui_transcript_row_ownership.py --self-test
"""

from __future__ import annotations

import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

import rust_test_scan  # noqa: E402

MESSAGES = Path("crates/codegg-tui/src/components/messages.rs")
LAYOUT = Path("crates/codegg-tui/src/components/messages/layout.rs")
RANGE_CHECK = "if target < start || target >= start.saturating_add(count) {\n            return None;\n        }"
RESOLVER_CHROME = "let content_line = line.checked_sub(self.search_chrome_rows())?;"


def production_source(root: Path, relative: Path) -> str:
    source = (root / relative).read_text(encoding="utf-8")
    scan = rust_test_scan.scan_source(source)
    return rust_test_scan.production_mask(source, scan)


def function_body(source: str, marker: str) -> str | None:
    start = source.find(marker)
    if start < 0:
        return None
    opening = source.find("{", start)
    if opening < 0:
        return None
    depth = 0
    for index in range(opening, len(source)):
        if source[index] == "{":
            depth += 1
        elif source[index] == "}":
            depth -= 1
            if depth == 0:
                return source[opening : index + 1]
    return None


def inspect(root: Path) -> list[str]:
    findings: list[str] = []
    try:
        messages = production_source(root, MESSAGES)
        layout = production_source(root, LAYOUT)
    except (OSError, ValueError) as error:
        return [f"cannot scan transcript sources: {error}"]

    part_lookup = function_body(layout, "pub fn find_part_at_line")
    if part_lookup is None:
        findings.append("part lookup is missing or unparseable")
    else:
        range_guard = function_body(part_lookup, "if target < start")
        if (
            "target < start || target >= start.saturating_add(count)" not in part_lookup
            or range_guard is None
            or "return None;" not in range_guard
        ):
            findings.append("part lookup does not refuse rows outside the recorded range")

    chrome_accessor = function_body(messages, "pub fn search_chrome_rows")
    render = function_body(messages, "fn render(self, area: Rect")
    resolver = function_body(messages, "fn content_line_at_viewport_line")
    if (
        "const SEARCH_CHROME_ROWS: usize = 2;" not in messages
        or chrome_accessor is None
        or "SEARCH_CHROME_ROWS" not in chrome_accessor
        or render is None
        or "self.search_chrome_rows()" not in render
        or resolver is None
        or "line.checked_sub(self.search_chrome_rows())?" not in resolver
    ):
        findings.append("rendering and viewport resolution do not share search-chrome accounting")
    return findings


def self_test() -> int:
    layout_text = (REPO_ROOT / LAYOUT).read_text(encoding="utf-8")
    messages_text = (REPO_ROOT / MESSAGES).read_text(encoding="utf-8")
    if RANGE_CHECK not in layout_text:
        print("FAIL: range-check injection target is missing", file=sys.stderr)
        return 1
    if RESOLVER_CHROME not in messages_text:
        print("FAIL: chrome injection target is missing", file=sys.stderr)
        return 1

    cases = (
        (
            "an unchecked part lookup",
            MESSAGES,
            messages_text,
            LAYOUT,
            layout_text.replace(RANGE_CHECK, "", 1),
            "part lookup does not refuse rows outside the recorded range",
        ),
        (
            "a resolver that ignores search chrome",
            MESSAGES,
            messages_text.replace(RESOLVER_CHROME, "let content_line = line;", 1),
            LAYOUT,
            layout_text,
            "rendering and viewport resolution do not share search-chrome accounting",
        ),
    )
    failures = 0
    for name, _first_path, first_source, _second_path, second_source, expected in cases:
        with tempfile.TemporaryDirectory(prefix="tui-transcript-row-guard-") as raw:
            root = Path(raw)
            (root / MESSAGES).parent.mkdir(parents=True, exist_ok=True)
            (root / LAYOUT).parent.mkdir(parents=True, exist_ok=True)
            (root / MESSAGES).write_text(first_source, encoding="utf-8")
            (root / LAYOUT).write_text(second_source, encoding="utf-8")
            findings = inspect(root)
            if expected in findings:
                print(f"  rejected: {name}")
            else:
                failures += 1
                print(f"  FAIL: {name} was not rejected", file=sys.stderr)

    if failures:
        print(f"self-test: {failures} injection(s) were not rejected", file=sys.stderr)
        return 1
    print("self-test: 2 injections, both rejected")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return self_test()
    findings = inspect(REPO_ROOT)
    if findings:
        for finding in findings:
            print(f"FAIL: {finding}", file=sys.stderr)
        return 1
    print("check_tui_transcript_row_ownership: row ownership and chrome accounting are shared")
    return 0


if __name__ == "__main__":
    sys.exit(main())
