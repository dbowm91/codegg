#!/usr/bin/env python3
"""Static guard that rejects reintroduction of path/current-focus
authority into the multi-project TUI frontend.

Corrective milestone M005 of the Multi-Project TUI roadmap establishes the
project catalog and the routing registry as the authoritative
identity surface. The legacy single-project TUI read `project_dir`
as a project authority in several places; new code must not
re-introduce that pattern.

This script scans the TUI execution surface for direct ambient project
authority. Project-scoped operations must resolve the active tab's explicit
execution context before dispatch; process cwd is allowed only at a clearly
marked bootstrap boundary and test fixtures are allowed only in test code.

Exit code 1 if violations are found.

Usage::

    python3 scripts/check_tui_project_authority.py

This is invoked by `scripts/verify.sh quick` and the CI `verify` job.
"""

from __future__ import annotations

import re
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
# The TUI is its own crate. These globs were rooted at the root package's
# src/ and spelled "tui/...", so after the crate split they resolved to no
# file at all and the guard passed by scanning nothing. A guard whose scan
# set is empty asserts nothing; `--self-test` pins the scan set now.
SRC = REPO_ROOT / "crates" / "codegg-tui" / "src"

# Glob patterns for files that are scanned for violations, relative to the
# TUI crate's src/.
PROTECTED_GLOBS: list[str] = [
    "app/state/**/*.rs",
    "app/mod.rs",
    "commands/**/*.rs",
    "runtime/**/*.rs",
    "command.rs",
    "components/dialogs/command.rs",
]

# Patterns that indicate a session/project identity read. Each
# pattern is matched against individual lines; a line containing
# any of these is a candidate finding.
#
# Only the strongest "this looks like project identity" patterns
# are checked here; compat-mode reads for rendering (e.g.,
# `session_state.session.is_some()`) are explicitly allowlisted
# because the legacy surface continues to drive rendering.
PATTERNS: list[re.Pattern] = [
    # Any direct legacy mirror read can select the wrong project after a tab
    # switch, including reads that do not look like an identity comparison.
    re.compile(r"\bsession_state\.project_dir\b"),
    re.compile(r"std::env::current_dir\(\)"),
]

# Allowlist of lines that legitimately use these patterns. Each
# entry is a regex matched against the source line; matches are
# suppressed. New allowlist entries must be added with a comment
# explaining the legitimate compat-mode usage.
ALLOWLIST: list[re.Pattern] = [
    # Doc comments are excluded.
    re.compile(r"^\s*///"),
    re.compile(r"^\s*//\s*!"),
    # Test modules and helper assertions.
    re.compile(r"//\s*test"),
    re.compile(r"#\[test"),
    re.compile(r"#\[cfg\(test"),
    re.compile(r"mod tests"),
    # One-time bootstrap locators must be marked at the exact source line.
    re.compile(r"//\s*bootstrap\b"),
    # Test-only fixtures may use cwd when constructing isolated test data.
    re.compile(r"//\s*test-fixture\b"),
]


@dataclass(frozen=True)
class Finding:
    file: Path
    line_no: int
    line_text: str
    pattern: str


def scanned_files(root: Path = SRC) -> list[Path]:
    """Every protected file the guard actually opens, relative to `root`.

    A guard whose scan set is empty passes by asserting nothing, which is how
    this one behaved while its globs named a directory the crate split had
    deleted. The self-test pins this set, so it cannot empty again silently.
    """
    return sorted(
        path for pattern in PROTECTED_GLOBS for path in root.glob(pattern) if path.is_file()
    )


def collect_findings(root: Path = SRC) -> list[Finding]:
    findings: list[Finding] = []
    for pattern in PROTECTED_GLOBS:
        for path in root.glob(pattern):
            if not path.is_file():
                continue
            try:
                lines = path.read_text().splitlines()
            except UnicodeDecodeError:
                continue
            for i, line in enumerate(lines, 1):
                matched = None
                for pat in PATTERNS:
                    if pat.search(line):
                        matched = pat.pattern
                        break
                if matched is None:
                    continue
                if any(allow.search(line) for allow in ALLOWLIST):
                    continue
                findings.append(Finding(path, i, line.strip(), matched))
    return findings


def main() -> int:
    findings = collect_findings()
    if findings:
        print(
            "Path/current-focus TUI authority patterns found in protected modules.\n"
            "Milestone 4 requires that project identity comes from the routing\n"
            "registry and project catalog, not from session_state or process cwd.\n"
            "Add an allowlist exemption if this is a documented compat-mode usage.\n"
        )
        for f in findings:
            rel = f.file.relative_to(REPO_ROOT)
            print(f"  {rel}:{f.line_no} [{f.pattern}] {f.line_text}")
        print(f"\n{len(findings)} violation(s) found.")
        return 1
    print("TUI project-authority guard passed — no path/current-focus reads in protected modules")
    return 0


def _self_test() -> int:
    """Inject each defect into a synthetic tree and assert rejection.

    The first two cases are the scan set: the real tree must yield protected
    files, and the synthetic tree is built at the same relative paths the
    real one uses, so a glob that stops matching is caught here rather than
    by silently passing in `quick`.
    """
    failures = 0

    def check(name: str, condition: bool, detail: str = "") -> None:
        nonlocal failures
        if condition:
            print(f"  ok: {name}")
        else:
            print(f"  FAIL: {name} {detail}")
            failures += 1

    real = scanned_files()
    check(
        "the real protected scan set is non-empty",
        bool(real),
        f"globs {PROTECTED_GLOBS} matched nothing under {SRC}",
    )
    check(
        "the protected scan set covers app/mod.rs",
        any(path.as_posix().endswith("app/mod.rs") for path in real),
        f"got {[p.name for p in real][:8]}",
    )

    with tempfile.TemporaryDirectory(prefix="codegg-tui-project-self-test-") as raw:
        root = Path(raw)
        target = root / "app" / "mod.rs"
        target.parent.mkdir(parents=True)

        def findings_for(source: str) -> int:
            target.write_text(source)
            return len(collect_findings(root))

        check(
            "a legacy project_dir read is rejected",
            findings_for("fn f() { let d = session_state.project_dir; }\n") == 1,
        )
        check(
            "a process-cwd read is rejected",
            findings_for("fn f() { let d = std::env::current_dir(); }\n") == 1,
        )
        check(
            "a marked bootstrap locator is accepted",
            findings_for("fn f() {\n    let d = std::env::current_dir(); // bootstrap\n}\n")
            == 0,
        )
        check(
            "a doc comment is accepted",
            findings_for("/// session_state.project_dir is the legacy surface\nfn f() {}\n") == 0,
        )
        check(
            "an explicit execution context is accepted",
            findings_for("fn f(tab: &Tab) { let d = tab.execution_context.root(); }\n") == 0,
        )

    if failures:
        print(f"TUI project-authority self-test: {failures} failing")
        return 1
    print("TUI project-authority self-test: all checks pass")
    return 0


if __name__ == "__main__":
    if "--self-test" in sys.argv:
        sys.exit(_self_test())
    sys.exit(main())
