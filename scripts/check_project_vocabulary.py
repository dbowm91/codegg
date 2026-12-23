#!/usr/bin/env python3
"""Guard project vocabulary in production TUI string literals.

WHAT THIS GUARD DOES
    It inventories string and byte-string literals under
    crates/codegg-tui/src that contain "workspace", case-insensitively. The
    shared Rust-aware scanner blanks comments and #[cfg(test)] modules, and
    test-only module files are excluded by their established filename suffix.
    Each literal is attributed to its enclosing function (or <module>) and
    keyed by path, symbol, and normalized literal text.

    Every observed literal must have one live technical entry in
    docs/project-vocabulary.toml with a reason. Every live technical entry
    must still be observed. A removed entry is an unobserved tombstone for the
    former literal and records why it was rewritten or removed.

WHAT THIS GUARD DELIBERATELY DOES NOT DO
    It does not infer whether a sentence means a logical project or a concrete
    checkout. That is a reviewed terminology decision: only legitimate domain
    terms are technical; project-as-workspace copy is rewritten and tombstoned.
    It does not scan comments, docs, identifiers, or test bodies as production
    copy, and it does not alter source or manifest files.

USAGE
    python3 scripts/check_project_vocabulary.py              # check the tree
    python3 scripts/check_project_vocabulary.py --report     # inventory as TSV
    python3 scripts/check_project_vocabulary.py --self-test  # prove it bites
"""

from __future__ import annotations

import argparse
import re
import sys
import tempfile
import tomllib
import unicodedata
from dataclasses import dataclass
from pathlib import Path, PurePosixPath

sys.path.insert(0, str(Path(__file__).resolve().parent))
import rust_test_scan

ROOT = Path(__file__).resolve().parent.parent
SOURCE_ROOT = ROOT / "crates" / "codegg-tui" / "src"
SOURCE_DIR_NAME = "crates/codegg-tui/src"
MANIFEST_PATH = ROOT / "docs" / "project-vocabulary.toml"
SCHEMA_VERSION = 1
DISPOSITIONS = {"technical", "removed"}
WORKSPACE_RE = re.compile(r"workspace", re.IGNORECASE)
TEST_ONLY_FILE = "daemon_socket_integration_tests.rs"


@dataclass(frozen=True)
class LiteralSite:
    """One production literal containing the domain word."""

    path: str
    symbol: str
    line: int
    text: str

    @property
    def key(self) -> tuple[str, str, str]:
        return (self.path, self.symbol, self.text)


class ManifestError(Exception):
    """The vocabulary manifest is unreadable or violates the contract."""


def normalize_literal_text(text: str) -> str:
    """Normalize whitespace and Unicode while preserving the literal's words."""
    return unicodedata.normalize("NFC", " ".join(text.split()))


def is_test_only_module_file(path: Path) -> bool:
    """Exclude external test modules by their established source filename."""
    name = path.name.lower()
    return name == TEST_ONLY_FILE or name.endswith("_tests.rs") or name.endswith("_test.rs")


def _enclosing_symbol(functions: list[rust_test_scan.Function], offset: int) -> str:
    candidates = [fn for fn in functions if fn.item_start <= offset <= fn.body_end]
    if not candidates:
        return "<module>"
    return min(candidates, key=lambda fn: fn.body_end - fn.item_start).name


def scan_source_file(path: Path, source_root: Path) -> list[LiteralSite]:
    """Scan one non-test-only source file using the shared Rust lexer."""
    if is_test_only_module_file(path):
        return []
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as exc:
        raise ManifestError("cannot read {}: {}".format(path, exc)) from exc

    scan = rust_test_scan.scan_source(text)
    production = rust_test_scan.production_mask(text, scan)
    relative = SOURCE_DIR_NAME + "/" + path.relative_to(source_root).as_posix()
    functions = rust_test_scan.find_functions(production, path, relative, "tui")
    sites: list[LiteralSite] = []
    for literal in scan.literals:
        if literal.kind not in {"string", "raw", "byte"}:
            continue
        if production[literal.start : literal.end] != text[literal.start : literal.end]:
            continue
        normalized = normalize_literal_text(literal.content)
        if not WORKSPACE_RE.search(normalized):
            continue
        sites.append(
            LiteralSite(
                path=relative,
                symbol=_enclosing_symbol(functions, literal.start),
                line=text.count("\n", 0, literal.start) + 1,
                text=normalized,
            )
        )
    return sites


def scan_tree(source_root: Path = SOURCE_ROOT) -> list[LiteralSite]:
    """Return all matching production literals in deterministic source order."""
    if not source_root.is_dir():
        raise ManifestError("source directory does not exist: {}".format(source_root))
    sites: list[LiteralSite] = []
    for path in sorted(source_root.rglob("*.rs")):
        if path.is_file() and not is_test_only_module_file(path):
            sites.extend(scan_source_file(path, source_root))
    return sorted(sites, key=lambda site: (site.path, site.symbol, site.line, site.text))


def load_manifest(path: Path) -> list[dict]:
    """Load and validate the recorded live entries and removed tombstones."""
    try:
        raw = path.read_text(encoding="utf-8")
    except OSError as exc:
        raise ManifestError("cannot read {}: {}".format(path, exc)) from exc
    try:
        data = tomllib.loads(raw)
    except tomllib.TOMLDecodeError as exc:
        raise ManifestError("{} is not valid TOML: {}".format(path, exc)) from exc

    unknown = set(data) - {"schema-version", "literal"}
    if unknown:
        raise ManifestError("manifest has unknown top-level key(s): {}".format(", ".join(sorted(unknown))))
    if data.get("schema-version") != SCHEMA_VERSION:
        raise ManifestError(
            "unknown schema-version {!r}; this guard understands {} only".format(
                data.get("schema-version"), SCHEMA_VERSION
            )
        )
    entries = data.get("literal", [])
    if not isinstance(entries, list):
        raise ManifestError("literal must be an array of tables")

    for index, entry in enumerate(entries):
        if not isinstance(entry, dict):
            raise ManifestError("literal[{}] must be a table".format(index))
        required = {"path", "symbol", "text", "disposition", "reason"}
        if set(entry) != required:
            missing = sorted(required - set(entry))
            extra = sorted(set(entry) - required)
            raise ManifestError(
                "literal[{}] keys mismatch (missing: {}; unknown: {})".format(
                    index, ", ".join(missing) or "none", ", ".join(extra) or "none"
                )
            )
        if not all(isinstance(entry[key], str) for key in required):
            raise ManifestError("literal[{}] fields must all be strings".format(index))
        path_value = entry["path"]
        path_parts = PurePosixPath(path_value).parts
        if (
            not path_value.startswith(SOURCE_DIR_NAME + "/")
            or ".." in path_parts
            or "\\" in path_value
        ):
            raise ManifestError("literal[{}] path is outside {}: {!r}".format(index, SOURCE_DIR_NAME, path_value))
        text = entry["text"]
        if normalize_literal_text(text) != text or not WORKSPACE_RE.search(text):
            raise ManifestError("literal[{}] text must be normalized and contain 'workspace'".format(index))
        if entry["disposition"] not in DISPOSITIONS:
            raise ManifestError(
                "literal[{}] disposition {!r} is outside the vocabulary ({})".format(
                    index, entry["disposition"], ", ".join(sorted(DISPOSITIONS))
                )
            )
        if not entry["reason"].strip():
            raise ManifestError("literal[{}] has an empty reason".format(index))
    return entries


def _entry_key(entry: dict) -> tuple[str, str, str]:
    return (entry["path"], entry["symbol"], entry["text"])


def check(entries: list[dict], sites: list[LiteralSite]) -> list[str]:
    """Return unrecorded, duplicate, stale, and resurrected-literal findings."""
    failures: list[str] = []
    recorded: dict[tuple[str, str, str], dict] = {}
    for index, entry in enumerate(entries):
        key = _entry_key(entry)
        if key in recorded:
            failures.append("duplicate manifest entry for {}:{} {!r}".format(*key))
            continue
        recorded[key] = entry

    observed: dict[tuple[str, str, str], list[LiteralSite]] = {}
    for site in sites:
        observed.setdefault(site.key, []).append(site)

    for key in sorted(set(observed) | set(recorded)):
        entry = recorded.get(key)
        seen = observed.get(key, [])
        label = "{}:{} {!r}".format(*key)
        if entry is None:
            failures.append("unrecorded literal: {} (line {})".format(label, seen[0].line))
        elif entry["disposition"] == "removed":
            if seen:
                failures.append("removed literal is still observed: {}".format(label))
        elif not seen:
            failures.append("stale technical entry: {}".format(label))
    return failures


def report(entries: list[dict], sites: list[LiteralSite]) -> str:
    """Return the observed literal inventory as TSV."""
    recorded: dict[tuple[str, str, str], list[dict]] = {}
    for entry in entries:
        recorded.setdefault(_entry_key(entry), []).append(entry)
    rows = ["path\tsymbol\tline\tdisposition\tliteral text"]
    for site in sites:
        matches = recorded.get(site.key, [])
        disposition = matches[0]["disposition"] if len(matches) == 1 else "UNRECORDED"
        rows.append("{}\t{}\t{}\t{}\t{}".format(site.path, site.symbol, site.line, disposition, site.text))
    return "\n".join(rows)


def _write_fixture(root: Path, source: str, entries: list[dict]) -> tuple[Path, Path]:
    source_root = root / SOURCE_DIR_NAME
    source_root.mkdir(parents=True, exist_ok=True)
    source_file = source_root / "fixture.rs"
    source_file.write_text(source, encoding="utf-8")
    manifest = root / "project-vocabulary.toml"
    manifest.write_text(_render_fixture_manifest(entries), encoding="utf-8")
    return source_root, manifest


def _toml_string(value: str) -> str:
    import json

    return json.dumps(value, ensure_ascii=False)


def _render_fixture_manifest(entries: list[dict]) -> str:
    lines = ["schema-version = 1", ""]
    for entry in entries:
        lines.append("[[literal]]")
        for key in ("path", "symbol", "text", "disposition", "reason"):
            lines.append("{} = {}".format(key, _toml_string(entry[key])))
        lines.append("")
    return "\n".join(lines)


def _technical(path: str, symbol: str, text: str) -> dict:
    return {
        "path": path,
        "symbol": symbol,
        "text": normalize_literal_text(text),
        "disposition": "technical",
        "reason": "Names the concrete workspace root, not the logical project.",
    }


def self_test() -> int:
    """Prove failure for missing/stale records and success for valid exclusions."""
    failures: list[str] = []
    checks = 0

    def record(name: str, condition: bool, detail: str = "") -> None:
        nonlocal checks
        checks += 1
        if condition:
            print("  ok: {}".format(name))
        else:
            failures.append(name)
            print("  FAIL: {} {}".format(name, detail))

    with tempfile.TemporaryDirectory() as raw_tmp:
        tmp = Path(raw_tmp)
        path = SOURCE_DIR_NAME + "/fixture.rs"
        live_source = 'pub fn root_label() -> &\'static str { "workspace root" }\n'

        source_root, manifest_path = _write_fixture(tmp / "unrecorded", live_source, [])
        entries = load_manifest(manifest_path)
        result = check(entries, scan_tree(source_root))
        record("unrecorded production literal fails", any("unrecorded literal" in item for item in result), str(result))

        stale = [_technical(path, "removed_fn", "workspace id")]
        source_root, manifest_path = _write_fixture(tmp / "stale", "pub fn clean() {}\n", stale)
        result = check(load_manifest(manifest_path), scan_tree(source_root))
        record("stale technical entry fails", any("stale technical entry" in item for item in result), str(result))

        valid = [_technical(path, "root_label", "workspace root")]
        test_source = (
            '#[cfg(test)]\nmod tests {\n    const COPY: &str = "workspace fixture";\n}\n'
            'pub fn root_label() -> &\'static str { "workspace root" }\n'
        )
        source_root, manifest_path = _write_fixture(tmp / "exclusions", test_source, valid)
        excluded = source_root / "nested"
        excluded.mkdir()
        (excluded / "extra_tests.rs").write_text(
            'pub fn only_test() -> &\'static str { "workspace fixture file" }\n', encoding="utf-8"
        )
        sites = scan_tree(source_root)
        result = check(load_manifest(manifest_path), sites)
        record(
            "cfg(test) module and test-only file are ignored",
            not result and len(sites) == 1 and sites[0].key == (path, "root_label", "workspace root"),
            str(result),
        )
        record("valid technical entry passes", not result, str(result))

    if failures:
        print("project-vocabulary self-test: {} failing of {} checks".format(len(failures), checks))
        return 1
    print("project-vocabulary self-test ok ({} checks)".format(checks))
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="production TUI project vocabulary guard")
    parser.add_argument("--self-test", action="store_true", help="inject defects and prove the guard bites")
    parser.add_argument("--report", action="store_true", help="print the observed inventory as TSV")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()

    try:
        entries = load_manifest(MANIFEST_PATH)
        sites = scan_tree(SOURCE_ROOT)
    except ManifestError as exc:
        print("project-vocabulary: {}".format(exc), file=sys.stderr)
        return 1

    if args.report:
        print(report(entries, sites))
        return 0

    failures = check(entries, sites)
    if failures:
        for failure in failures:
            print("project-vocabulary: {}".format(failure), file=sys.stderr)
        print(
            "project-vocabulary: {} problem(s); {} observed literal(s), {} recorded entry(ies)".format(
                len(failures), len(sites), len(entries)
            ),
            file=sys.stderr,
        )
        return 1
    technical = sum(entry["disposition"] == "technical" for entry in entries)
    removed = len(entries) - technical
    print(
        "project-vocabulary ok: {} observed literal(s), {} technical entry(ies), {} removed tombstone(s)".format(
            len(sites), technical, removed
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
