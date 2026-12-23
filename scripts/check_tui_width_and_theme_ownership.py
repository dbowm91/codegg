#!/usr/bin/env python3
"""Guard bounded width elision and theme-owned render colours.

The width helper must reserve room for its visible truncation marker, and
both the marked helper and its delegated ellipsis must stay within that
budget. Toast text uses the supplied theme foreground, and the completion
selection uses the theme's paired selection style.

Usage:
    python3 scripts/check_tui_width_and_theme_ownership.py
    python3 scripts/check_tui_width_and_theme_ownership.py --self-test
"""

from __future__ import annotations

import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

import rust_test_scan  # noqa: E402

WRAP = Path("crates/codegg-tui/src/wrap.rs")
TOAST = Path("crates/codegg-tui/src/components/toast.rs")
COMPLETION = Path("crates/codegg-tui/src/components/completion_overlay.rs")
ELISION_BUDGET = "let budget = width.saturating_sub(ellipsis_width);"
TOAST_FOREGROUND = "Style::default().fg(theme.foreground)"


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
        wrap = production_source(root, WRAP)
        toast = production_source(root, TOAST)
        completion = production_source(root, COMPLETION)
    except (OSError, ValueError) as error:
        return [f"cannot scan width/theme sources: {error}"]

    ellipsize = function_body(wrap, "pub fn ellipsize_to_width")
    if ellipsize is None:
        findings.append("ellipsize helper is missing or unparseable")
    elif (
        "let ellipsis_width =" not in ellipsize
        or ELISION_BUDGET not in ellipsize
        or "if used.saturating_add(width) > budget" not in ellipsize
        or "out.push(ELLIPSIS);" not in ellipsize
    ):
        findings.append("ellipsis helper does not reserve its marker within the display-width budget")

    marked = function_body(wrap, "pub fn elide_marked")
    if marked is None:
        findings.append("marked elision helper is missing or unparseable")
    elif (
        "unicode_width::UnicodeWidthStr::width(s) <= max_width" not in marked
        or "let suffix_width = unicode_width::UnicodeWidthStr::width(suffix.as_str());" not in marked
        or "max_width.checked_sub(suffix_width)" not in marked
        or "ellipsize_to_width(s, text_width)" not in marked
        or "next_dropped == dropped" not in marked
        or "return format!(" not in marked
    ):
        findings.append("marked elision does not reserve the marker and fit its text to the remaining columns")

    toast_render = function_body(toast, "pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Theme)")
    if toast_render is None:
        findings.append("toast renderer is missing or unparseable")
    elif TOAST_FOREGROUND not in toast_render or "Color::" in toast_render:
        findings.append("toast body is not painted with the supplied theme foreground")

    completion_render = function_body(
        completion,
        "pub fn render(&self, frame: &mut Frame, prompt_area: Rect, theme: &Theme)",
    )
    if completion_render is None:
        findings.append("completion renderer is missing or unparseable")
    elif "let style = if i == selected" not in completion_render or "theme.selection_style()" not in completion_render or "Color::" in completion_render:
        findings.append("completion selection does not use the theme's paired selection style")
    return findings


def self_test() -> int:
    wrap_text = (REPO_ROOT / WRAP).read_text(encoding="utf-8")
    toast_text = (REPO_ROOT / TOAST).read_text(encoding="utf-8")
    completion_text = (REPO_ROOT / COMPLETION).read_text(encoding="utf-8")
    if ELISION_BUDGET not in wrap_text:
        print("FAIL: elision-budget injection target is missing", file=sys.stderr)
        return 1
    if TOAST_FOREGROUND not in toast_text:
        print("FAIL: toast-colour injection target is missing", file=sys.stderr)
        return 1

    cases = (
        (
            "an ellipsis that consumes text columns",
            WRAP,
            wrap_text.replace(ELISION_BUDGET, "let budget = width;", 1),
            TOAST,
            toast_text,
            COMPLETION,
            completion_text,
            "ellipsis helper does not reserve its marker within the display-width budget",
        ),
        (
            "a literal toast body colour",
            WRAP,
            wrap_text,
            TOAST,
            toast_text.replace(TOAST_FOREGROUND, "Style::default().fg(ratatui::style::Color::White)", 1),
            COMPLETION,
            completion_text,
            "toast body is not painted with the supplied theme foreground",
        ),
    )
    failures = 0
    for name, first_path, first_source, second_path, second_source, third_path, third_source, expected in cases:
        with tempfile.TemporaryDirectory(prefix="tui-width-theme-guard-") as raw:
            root = Path(raw)
            for relative, source in (
                (first_path, first_source),
                (second_path, second_source),
                (third_path, third_source),
            ):
                target = root / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(source, encoding="utf-8")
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
    print("check_tui_width_and_theme_ownership: elision budgets and theme-owned colours hold")
    return 0


if __name__ == "__main__":
    sys.exit(main())
