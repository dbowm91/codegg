#!/usr/bin/env python3
"""Guard the daemon's single LSP service identity.

The public, supervised LspService.new_arc* family is intentionally
available to service owners and tests. Production construction is therefore
pinned to daemon factories and the standalone Lsp.new owner; a turn registry
must receive an existing service or refuse. This guard rejects any new
production construction outside that reviewed set.

Run normally to check the repository, or with --self-test to inject a
registry fallback and prove that it is rejected.
"""

from __future__ import annotations

import argparse
import re
import tempfile
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE_ROOTS = ("src", "crates", "apps", "tests")
SOURCE_SUFFIXES = {".rs", ".inc"}
SKIP_PARTS = {"target", "node_modules", ".git"}

CONSTRUCTION = re.compile(r"\bLspService::(?P<method>new_arc(?:_with_[A-Za-z0-9_]+)?)\s*\(")
TEST_CFG = re.compile(r"#\[cfg\([^\]]*\btest\b[^\]]*\)\]")
TEST_ITEM = re.compile(
    r"(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:const\s+)?(?:unsafe\s+)?"
    r"(?P<kind>mod|fn)\s+[A-Za-z_]\w*"
)

# Deliberate runtime ownership boundaries. The daemon uses its configured
# process authority; M004 creates one daemon-owned service scope per
# constrained turn. The standalone Lsp wrapper and causal-frontier contract
# probe are isolated local owners, not turn-registry fallbacks.
EXPECTED_PRODUCTION = {
    ("src/lsp/mod.rs", "new_arc_with_catalog_and_process_authority"): ("daemon", 1),
    ("src/lsp/m004.rs", "new_arc_with_launcher_and_live_process_budget"): ("daemon", 1),
    ("src/lsp/mod.rs", "new_arc"): ("frontend-local-by-design", 1),
    ("src/tool_advisor/causal_frontier.rs", "new_arc"): ("frontend-local-by-design", 1),
}


def source_files(root: Path):
    for rel_root in SOURCE_ROOTS:
        base = root / rel_root
        if not base.is_dir():
            continue
        for path in base.rglob("*"):
            if not path.is_file() or path.suffix not in SOURCE_SUFFIXES:
                continue
            if any(part in SKIP_PARTS for part in path.parts):
                continue
            yield path


def is_test_path(rel_path: str) -> bool:
    return "tests" in Path(rel_path).parts


def mask_non_code(text: str) -> str:
    """Keep offsets while blanking Rust comments and literals for brace matching."""
    chars = list(text)
    i = 0
    while i < len(text):
        start = i
        if text.startswith("//", i):
            end = text.find("\n", i)
            i = len(text) if end < 0 else end
        elif text.startswith("/*", i):
            i += 2
            depth = 1
            while i < len(text) and depth:
                if text.startswith("/*", i):
                    depth += 1
                    i += 2
                elif text.startswith("*/", i):
                    depth -= 1
                    i += 2
                else:
                    i += 1
        elif text[i] == "r" and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            j = i + 1
            while j < len(text) and text[j] == "#":
                j += 1
            if j < len(text) and text[j] == '"':
                delimiter = '"' + "#" * (j - i - 1)
                end = text.find(delimiter, j + 1)
                i = len(text) if end < 0 else end + len(delimiter)
            else:
                i += 1
        elif text[i] == '"':
            i += 1
            while i < len(text):
                if text[i] == "\\":
                    i += 2
                elif text[i] == '"':
                    i += 1
                    break
                else:
                    i += 1
        elif text[i] == "'":
            # Distinguish a character literal from a Rust lifetime.
            j = i + 1
            if j < len(text) and text[j] == "\\":
                j += 2
                if j < len(text) and text[j] == "'":
                    i = j + 1
                else:
                    i += 1
            elif j + 1 < len(text) and text[j + 1] == "'":
                i = j + 2
            else:
                i += 1
        else:
            i += 1
        if i > start and (text.startswith("//", start) or text.startswith("/*", start)
                          or text[start] in ('r', '"', "'")):
            for pos in range(start, i):
                if text[pos] != "\n":
                    chars[pos] = " "
    return "".join(chars)


def test_only_ranges(text: str) -> list[tuple[int, int]]:
    """Return cfg(test)-gated item ranges without leaking into later items."""
    code = mask_non_code(text)
    ranges: list[tuple[int, int]] = []
    for cfg in TEST_CFG.finditer(code):
        cursor = cfg.end()
        while cursor < len(code):
            while cursor < len(code) and code[cursor].isspace():
                cursor += 1
            if code.startswith("#[", cursor):
                end_attr = code.find("]", cursor + 2)
                if end_attr < 0:
                    break
                cursor = end_attr + 1
                continue
            break
        item = TEST_ITEM.match(code, cursor)
        if item is None:
            continue
        opening = code.find("{", item.end())
        if opening < 0:
            continue
        depth = 0
        end = None
        for pos in range(opening, len(code)):
            if code[pos] == "{":
                depth += 1
            elif code[pos] == "}":
                depth -= 1
                if depth == 0:
                    end = pos + 1
                    break
        if end is not None:
            ranges.append((cfg.start(), end))
    return ranges


def check_tree(root: Path):
    findings: list[str] = []
    production_counts: Counter[tuple[str, str]] = Counter()
    category_counts: Counter[str] = Counter()

    for path in source_files(root):
        rel_path = path.relative_to(root).as_posix()
        text = path.read_text(encoding="utf-8")
        test_ranges = test_only_ranges(text)

        for match in CONSTRUCTION.finditer(text):
            line = text.count("\n", 0, match.start()) + 1
            method = match.group("method")
            if is_test_path(rel_path) or any(start <= match.start() < end for start, end in test_ranges):
                category_counts["test"] += 1
                continue

            key = (rel_path, method)
            expected = EXPECTED_PRODUCTION.get(key)
            if expected is None:
                findings.append(
                    f"{rel_path}:{line}: production LspService::{method} construction "
                    "is not an approved runtime owner (registries must receive or refuse)"
                )
                continue
            production_counts[key] += 1
            category_counts[expected[0]] += 1

    for key, (category, expected_count) in EXPECTED_PRODUCTION.items():
        actual_count = production_counts[key]
        if actual_count != expected_count:
            findings.append(
                f"{key[0]}: expected {expected_count} reviewed {category} "
                f"LspService::{key[1]} construction(s), found {actual_count}"
            )

    return findings, category_counts


def write_fixture(root: Path) -> None:
    files = {
        "src/lsp/mod.rs": """
fn daemon_service() {
    LspService::new_arc_with_catalog_and_process_authority(config, launcher, budget, catalog);
}
impl Lsp {
    pub fn new(config: LspConfig) -> Self {
        let service = LspService::new_arc(config);
        Self { service }
    }
}
""",
        "src/lsp/m004.rs": """
#[cfg(test)]
fn test_only_service() {
    LspService::new_arc_with_launcher(config, launcher);
}
fn constrained_turn_service() {
    LspService::new_arc_with_launcher_and_live_process_budget(config, launcher, budget);
}
""",
        "src/tool_advisor/causal_frontier.rs": """
fn contract_catalog_probe() {
    LspService::new_arc(config);
}
#[cfg(test)]
mod tests {
    fn fixture() { LspService::new_arc(config); }
}
""",
        "src/tool/mod.rs": """
#[cfg(test)]
mod tests {
    fn fixture() { LspService::new_arc(config); }
}
""",
    }
    for rel_path, text in files.items():
        path = root / rel_path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")


def run_self_test() -> int:
    with tempfile.TemporaryDirectory(prefix="lsp-service-identity-") as tmp:
        fixture_root = Path(tmp)
        write_fixture(fixture_root)
        findings, counts = check_tree(fixture_root)
        if findings:
            print("LSP service identity guard self-test failed: compliant fixture rejected")
            for finding in findings:
                print(f"  {finding}")
            return 1
        if counts["daemon"] != 2 or counts["frontend-local-by-design"] != 2 or counts["test"] != 3:
            print(
                "LSP service identity guard self-test failed: "
                f"wrong fixture classification {dict(counts)}"
            )
            return 1

        registry = fixture_root / "src/tool/mod.rs"
        original = registry.read_text(encoding="utf-8")
        registry.write_text(
            "fn registry_fallback() { LspService::new_arc(LspConfig::default()); }\n" + original,
            encoding="utf-8",
        )
        findings, _ = check_tree(fixture_root)
        if not any("src/tool/mod.rs" in finding and "not an approved runtime owner" in finding for finding in findings):
            print("LSP service identity guard self-test failed: injected registry fallback was not rejected")
            for finding in findings:
                print(f"  {finding}")
            return 1

    print("LSP service identity guard self-test passed (injected registry fallback rejected)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true", help="inject and reject an unattached registry fallback")
    args = parser.parse_args()
    if args.self_test:
        return run_self_test()

    findings, counts = check_tree(ROOT)
    if findings:
        print("LSP service identity guard failed:")
        for finding in findings:
            print(f"  {finding}")
        return 1

    print("Reviewed production constructor sites:")
    for (path, method), (category, count) in EXPECTED_PRODUCTION.items():
        print(f"  {category}: {path} LspService::{method} ({count})")
    print(
        "LSP service identity guard passed: "
        f"{counts['daemon']} daemon, "
        f"{counts['frontend-local-by-design']} frontend-local-by-design, "
        f"{counts['test']} test construction sites"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
