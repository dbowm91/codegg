#!/usr/bin/env python3
"""Static guard against annotations that silence an unused-item signal.

Two attribute shapes hide the same defect: an item that nothing reaches.

- `#[allow(unused_imports)]` and its `#[expect(...)]`/`#[cfg_attr(...)]`
  spellings keep the build quiet about an import nothing uses. When the import
  *is* used the annotation is redundant, and the next edit that moves the use
  away is caught by the annotation instead of the compiler.
- `#[cfg(any())]` compiles a whole item out. A function behind it is dead by
  construction, so the callers it was the only one of stay invisible: the
  compiler cannot report them because the item it would report on does not
  exist. This crate carried 558 such lines.

Both are read from a Rust-aware mask, so the same text inside a comment or a
string literal is not a finding, and `#[cfg(any(target_os = "linux"))]` -- a
platform table, which is a real condition -- is not mistaken for a disabled
item.

Dead-code allowances are deliberately out of scope here: they are counted and
ratcheted by the legibility baseline, which fails when the measured value
rises above its ceiling.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import rust_test_scan  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent
CRATE = REPO_ROOT / "crates" / "codegg-tui"
SCANNED_DIRECTORIES = ("src", "tests")

UNUSED_ALLOWANCE = re.compile(r"(?:allow|expect)\s*\(\s*unused(?:_imports)?\s*[,)]")
DISABLED_ITEM = re.compile(r"cfg\s*\(\s*any\s*\(\s*\)\s*\)")
CHECKS = (
    (UNUSED_ALLOWANCE, "an allowance or expectation for an unused item"),
    (DISABLED_ITEM, "a disabled item: cfg(any()) is never true"),
)


class ShapeError(Exception):
    """The source shape this check needs is absent."""


def findings_in_source(source: str, label: str) -> list[str]:
    """Report every suppression attribute in a Rust-aware view of `source`."""
    mask = rust_test_scan.scan_source(source).mask()
    findings = []
    for pattern, description in CHECKS:
        for match in pattern.finditer(mask):
            line = mask.count("\n", 0, match.start()) + 1
            findings.append(f"{label}:{line}: {description}: {match.group(0).strip()}")
    return findings


def check_repository() -> tuple[int, list[str]]:
    if not CRATE.is_dir():
        raise ShapeError(f"TUI crate not found: {CRATE}")
    checked = 0
    findings = []
    for directory in SCANNED_DIRECTORIES:
        root = CRATE / directory
        if not root.is_dir():
            raise ShapeError(f"source directory not found: {root}")
        for path in sorted(root.rglob("*.rs")):
            checked += 1
            findings.extend(
                findings_in_source(
                    path.read_text(encoding="utf-8"), str(path.relative_to(REPO_ROOT))
                )
            )
    if checked == 0:
        raise ShapeError("no Rust sources were found in the TUI crate")
    return checked, findings


def self_test() -> int:
    clean = """
use std::process::Command;
#[allow(dead_code)]
fn kept() {}
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn platform() {}
"""
    commented = """
// #[allow(unused_imports)] is what this guard forbids.
const NOTE: &str = "#[cfg(any())]";
/* #[expect(unused_imports)] */
"""
    unused_allowance = """
use std::collections::HashMap;
#[allow(unused_imports)]
use std::process::Command;
"""
    unused_expectation = """
#[expect(unused_imports)]
use std::process::Command;
"""
    cfg_attr_allowance = """
#[cfg_attr(feature = "x", allow(unused_imports))]
use std::process::Command;
"""
    bare_unused = """
#[allow(unused)]
fn helper() {}
"""
    disabled_item = """
/// reachable history
#[cfg(any())]
fn legacy(&mut self) {}
"""
    cases = (
        ("clean-fixture", clean, 0),
        ("commented-fixture", commented, 0),
        ("unused-allowance-fixture", unused_allowance, 1),
        ("unused-expectation-fixture", unused_expectation, 1),
        ("cfg-attr-allowance-fixture", cfg_attr_allowance, 1),
        ("bare-unused-fixture", bare_unused, 1),
        ("disabled-item-fixture", disabled_item, 1),
    )
    for label, source, expected in cases:
        findings = findings_in_source(source, label)
        if len(findings) != expected:
            print(f"FAIL: {label} produced {len(findings)} findings, expected {expected}")
            for finding in findings:
                print(f"  {finding}")
            return 1
    print("PASS: suppression fixtures rejected, comment and platform fixtures accepted")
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
    print(f"PASS: {checked} TUI sources carry no unused-item allowance and no disabled item")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
