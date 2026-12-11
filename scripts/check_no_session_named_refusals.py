#!/usr/bin/env python3
"""Guard: no production surface refuses an action for want of a session.

WHAT THIS GUARD DOES
    It scans the production Rust sources of the TUI and the daemon and fails
    when a string literal tells the user that an action is refused because no
    session is bound. That sentence is a promise the product is not allowed to
    make: every action either works without a session, or binds one on demand
    (ADR-0085).

    A literal is the unit, not a line. The message the user reads is a literal,
    so a comment explaining why the sentence was retired is legal and a literal
    that renders it is not. The guard uses the shared Rust-aware scanner
    (scripts/rust_test_scan.py) rather than a regex: without it a lifetime reads
    as a character literal and a message inside a comment reads as shipped copy.

WHAT THIS GUARD DELIBERATELY DOES NOT DO
    It does not decide what an action should do instead. It only refuses the
    sentence. A converted action is proved by its own test.

    It does not scan test modules inside src, nor crates/codegg-tui/tests. A test
    may assert that the sentence is gone; that assertion is the point.

USAGE
    python3 scripts/check_no_session_named_refusals.py            # check the tree
    python3 scripts/check_no_session_named_refusals.py --report   # observed literals
    python3 scripts/check_no_session_named_refusals.py --self-test
"""

from __future__ import annotations

import argparse
import re
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from rust_test_scan import _match_brace, scan_source  # noqa: E402

SOURCE_ROOTS = (ROOT / "crates" / "codegg-tui" / "src", ROOT / "src")

# Normalised, lower-cased fragments. A literal containing any of them is the
# refusal this guard exists to prevent. Fragments are deliberately short so a
# reworded sentence cannot slip through by adding a word in the middle.
FORBIDDEN = (
    "no active session",
    "no session is bound",
    "no session is attached",
    "requires an active session",
    "open a session tab",
    "open or create one before",
    "there is no active session",
    # A precondition phrased as "session-bound" is the same refusal, and it
    # is how two editor reads (LSP and completion) escaped this guard.
    "session-bound",
    # The editor's document open said "the attached session has no bound
    # project/workspace" while the scope it needed came from the active tab;
    # neither fragment above matches that shape.
    "session has no bound",
)

WHITESPACE = re.compile(r"\s+")


def display_path(path: Path) -> str:
    """A repo-relative label when the path is inside the tree, else the path.

    The self-test writes into a temporary directory, which is deliberately
    outside ROOT; a bare relative_to would raise there and the self-test would
    prove nothing.
    """
    try:
        return str(path.relative_to(ROOT))
    except ValueError:
        return str(path)


def normalise(text: str) -> str:
    """One lower-cased line, so a wrapped literal is still one sentence."""
    return WHITESPACE.sub(" ", text).strip().lower()


def test_spans(mask: str) -> list:
    """Spans of cfg(test) modules, whose literals are assertions."""
    spans = []
    for match in re.finditer(r"#\[cfg\(test\)\]", mask):
        open_index = mask.find("{", match.end())
        if open_index < 0:
            continue
        end = _match_brace(mask, open_index)
        if end > open_index:
            spans.append((open_index, end))
    return spans


def scan_file(path: Path) -> list:
    """Every production literal in one file that carries a session refusal."""
    text = path.read_text(encoding="utf-8", errors="replace")
    scan = scan_source(text)
    spans = test_spans(scan.mask())
    found = []
    for literal in scan.literals:
        if literal.kind not in ("string", "raw_string", "byte_string"):
            continue
        if any(start <= literal.start <= end for start, end in spans):
            continue
        sentence = normalise(literal.content)
        for fragment in FORBIDDEN:
            if fragment in sentence:
                line = text.count("\n", 0, literal.start) + 1
                found.append((display_path(path), line, literal.content.strip()))
                break
    return found


def check_tree() -> list:
    findings = []
    for root in SOURCE_ROOTS:
        if not root.is_dir():
            continue
        for path in sorted(root.rglob("*.rs")):
            findings.extend(scan_file(path))
    return findings


def self_test() -> int:
    """Prove the guard bites, and that a test module may assert the sentence."""
    failures = []
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        bad = root / "bad.rs"
        bad.write_text(
            "pub fn refuse() -> String {\n"
            "    \"No active session. Open one to use /queue.\".to_string()\n"
            "}\n",
            encoding="utf-8",
        )
        good = root / "good.rs"
        good.write_text(
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    #[test]\n"
            "    fn the_sentence_is_gone() {\n"
            "        assert!(!\"no active session\".is_empty());\n"
            "    }\n"
            "}\n"
            "pub fn copy() -> String {\n"
            "    \"the project has no files yet\".to_string()\n"
            "}\n",
            encoding="utf-8",
        )
        bound = root / "bound.rs"
        bound.write_text(
            "pub fn refuse() -> String {\n"
            "    \"Cannot open document: the attached session has no bound project/workspace.\"\n"
            "        .to_string()\n"
            "}\n",
            encoding="utf-8",
        )
        if not scan_file(bad):
            failures.append("the injected production refusal was not detected")
        if not scan_file(bound):
            failures.append("the injected \"session has no bound\" refusal was not detected")
        if scan_file(good):
            failures.append("a cfg(test) assertion was reported as shipped copy")
    if failures:
        for failure in failures:
            print("SELF-TEST FAILED: " + failure, file=sys.stderr)
        return 1
    print("self-test passed: a production refusal is detected, a test assertion is not")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="no session-named refusals")
    parser.add_argument("--report", action="store_true", help="print observed literals")
    parser.add_argument("--self-test", action="store_true", help="prove the guard bites")
    arguments = parser.parse_args()

    if arguments.self_test:
        return self_test()

    findings = check_tree()
    if arguments.report:
        for path, line, content in findings:
            print(str(path) + ":" + str(line) + ": " + content)
        return 0
    if findings:
        for path, line, content in findings:
            print(str(path) + ":" + str(line) + ": " + content, file=sys.stderr)
        print(
            str(len(findings)) + " production literal(s) refuse an action for want of a session.",
            file=sys.stderr,
        )
        print(
            "An action either works without a session or binds one on demand (ADR-0085).",
            file=sys.stderr,
        )
        return 1
    print("no session-named refusal in production source")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
