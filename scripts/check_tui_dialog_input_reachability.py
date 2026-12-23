#!/usr/bin/env python3
"""Static guard for dialog text-input reachability and approval modifiers."""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import rust_test_scan  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent
DIALOGS = REPO_ROOT / "crates" / "codegg-tui" / "src" / "components" / "dialogs"
PERMISSION = DIALOGS / "permission.rs"
INPUT_METHOD = re.compile(r"\bfn\s+(?P<name>append_[A-Za-z_]\w*|backspace)\s*\(")
LETTER_ROUTE = re.compile(
    r"\bcode\s+if(?P<guard>[^{}]*?)=>\s*\{\s*match\s+Self\s*::\s*option_for_key\s*\(\s*code\s*\)"
)
EXPECTED_GUARD = (
    "key.modifiers==KeyModifiers::NONE||key.modifiers==KeyModifiers::SHIFT"
)
DECISION_LETTER = re.compile(r"['\"]([yYpPnN])['\"]")


class ShapeError(Exception):
    """The source shape needed by this check is absent or ambiguous."""


def source_views(source: str) -> tuple[str, str, str]:
    """Return a test-masked source, its structure-only view, and code view."""
    initial = rust_test_scan.scan_source(source)
    production = rust_test_scan.production_mask(source, initial)
    scan = rust_test_scan.scan_source(production)
    return production, scan.mask(), scan.code()


def matching_brace(mask: str, opening: int) -> int | None:
    depth = 0
    for index in range(opening, len(mask)):
        if mask[index] == "{":
            depth += 1
        elif mask[index] == "}":
            depth -= 1
            if depth == 0:
                return index
    return None


def function_bodies(mask: str, name: str) -> list[tuple[int, int]]:
    """Find a named function's body spans in a Rust-aware structural view."""
    signature = re.compile(rf"\bfn\s+{re.escape(name)}\s*\(")
    spans = []
    for match in signature.finditer(mask):
        opening = mask.find("{", match.end())
        semicolon = mask.find(";", match.end())
        if opening < 0 or (semicolon >= 0 and semicolon < opening):
            continue
        closing = matching_brace(mask, opening)
        if closing is not None:
            spans.append((opening + 1, closing))
    return spans


def input_method_findings(source: str, label: str) -> tuple[int, list[str]]:
    """Require dialog append/backspace helpers to be called from handle_key."""
    _, mask, _ = source_views(source)
    handlers = [
        mask[start:end]
        for name in ("handle_key", "handle_input_key")
        for start, end in function_bodies(mask, name)
    ]
    methods = list(INPUT_METHOD.finditer(mask))
    findings = []
    for method in methods:
        name = method.group("name")
        call = re.compile(rf"\b{re.escape(name)}\s*\(")
        if not any(call.search(handler) for handler in handlers):
            line = mask.count("\n", 0, method.start()) + 1
            findings.append(
                f"{label}:{line}: dialog input method {name} is not reached from a key handler"
            )
    return len(methods), findings


def permission_findings(source: str, label: str) -> list[str]:
    """Pin the approval-letter arm to the explicit NONE-or-SHIFT modifier set."""
    _, mask, code = source_views(source)
    handlers = function_bodies(mask, "handle_key")
    if len(handlers) != 1:
        raise ShapeError(f"{label}: expected one production handle_key method")
    start, end = handlers[0]
    handler_mask = mask[start:end]
    handler_code = code[start:end]
    findings = []

    if DECISION_LETTER.search(handler_code):
        findings.append(
            f"{label}: approval letters are matched directly in handle_key instead of through the guarded option arm"
        )

    route = LETTER_ROUTE.search(handler_mask)
    if route is None:
        findings.append(f"{label}: guarded option_for_key letter arm is missing")
        return findings

    guard = re.sub(r"\s+", "", route.group("guard"))
    if guard != EXPECTED_GUARD:
        findings.append(
            f"{label}: approval letter arm must admit exactly NONE or SHIFT modifiers"
        )
    opening = handler_mask.find("{", route.start())
    closing = matching_brace(handler_mask, opening) if opening >= 0 else None
    if closing is None or not re.search(r"\bself\s*\.\s*commit\s*\(", handler_mask[opening:closing]):
        findings.append(f"{label}: guarded option_for_key arm no longer commits its choice")
    return findings


def check_repository() -> tuple[int, list[str]]:
    if not DIALOGS.is_dir():
        raise ShapeError(f"dialog source directory not found: {DIALOGS}")
    checked = 0
    findings = []
    for path in sorted(DIALOGS.rglob("*.rs")):
        count, input_findings = input_method_findings(
            path.read_text(encoding="utf-8"), str(path.relative_to(REPO_ROOT))
        )
        checked += count
        findings.extend(input_findings)
    if checked == 0:
        raise ShapeError("no dialog append_*/backspace methods were found")
    findings.extend(permission_findings(PERMISSION.read_text(encoding="utf-8"), str(PERMISSION.relative_to(REPO_ROOT))))
    return checked, findings


def self_test() -> int:
    wired_input = """
impl Dialog { fn append_char(&mut self, c: char) { self.input.push(c); }
fn handle_key(&mut self, c: char) { self.append_char(c); } }
"""
    unreachable_input = """
impl Dialog { fn append_char(&mut self, c: char) { self.input.push(c); } }
"""
    guarded_approval = """
impl PermissionDialog { fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
match key.code { code if key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT => {
match Self::option_for_key(code) { Some(choice) => self.commit(choice), _ => None, } }, _ => None, }
} }
"""
    unguarded_approval = """
impl PermissionDialog { fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
match key.code { KeyCode::Char('y') => self.commit(0),
code if key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT => {
match Self::option_for_key(code) { Some(choice) => self.commit(choice), _ => None, } }, _ => None, }
} }
"""
    wired_count, wired_findings = input_method_findings(wired_input, "wired-fixture")
    broken_count, broken_findings = input_method_findings(unreachable_input, "unreachable-fixture")
    guarded_findings = permission_findings(guarded_approval, "guarded-fixture")
    unguarded_findings = permission_findings(unguarded_approval, "unguarded-fixture")
    if wired_count != 1 or wired_findings:
        print("FAIL: wired dialog input fixture was rejected")
        return 1
    if broken_count != 1 or not broken_findings:
        print("FAIL: unreachable dialog input fixture was not rejected")
        return 1
    if guarded_findings:
        print("FAIL: guarded approval fixture was rejected")
        return 1
    if not any("matched directly" in finding for finding in unguarded_findings):
        print("FAIL: unguarded approval-letter fixture was not rejected")
        return 1
    print("PASS: wired input accepted; unreachable input rejected")
    print("PASS: guarded approval accepted; direct unguarded letter rejected")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    try:
        checked, findings = check_repository()
    except (OSError, ShapeError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 2
    if findings:
        for finding in findings:
            print(f"FAIL: {finding}")
        return 1
    print(f"PASS: {checked} dialog append_*/backspace methods reach a key handler; approval letters require NONE or SHIFT")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
