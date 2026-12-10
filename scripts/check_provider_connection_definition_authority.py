#!/usr/bin/env python3
"""Guard the single author of the provider-connection definition columns.

ADR-0084 D1 makes the configuration file the authority for a connection's
definition and the row family its projection, so no production path may
insert or update a definition column outside the projection write. The
materializer and the rotation both call that one write; neither carries the
SQL. Rust source is read and structurally split through rust_test_scan; matching runs on the
scanner's literal-preserving view, because the SQL lives in a string literal
and the scanner's mask would hide it.
"""

from __future__ import annotations

import argparse
import re
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

import rust_test_scan  # noqa: E402  (path is set above)

CONNECTION_TABLE = "provider_connections"
PROJECTION_MODULE = "crates/codegg-core/src/provider_connections.rs"
PROJECTION_FUNCTION = "apply_definition"

# The columns a declaration projects onto. `id`, `state`, `revision` and the
# two timestamps are not among them: the id is the declaration's map key, and
# `state` and `revision` are the projection's own state, which `transition`
# owns. A write that names none of these columns is not a definition write.
DEFINITION_COLUMNS = frozenset(
    {
        "provider_kind",
        "display_name",
        "endpoint",
        "tls_policy",
        "scope_kind",
        "scope_ref",
        "secret_ref",
        "secret_provider_ref",
        "secret_account_ref",
    }
)

# A feature whose name ends in this suffix selects test-only code. The gate's
# feature name is read from the raw source, because the scanner's mask blanks
# string literals and would hide which feature was named.
TEST_SUPPORT_SUFFIX = "-test-support"
TEST_SUPPORT_FEATURES = frozenset({"test-support"})

_INSERT_RE = re.compile(
    r"INSERT\s+INTO\s+provider_connections\s*\(([^)]*)\)", re.IGNORECASE
)
_UPDATE_RE = re.compile(
    r"UPDATE\s+provider_connections\s+SET\s+(.*?)(?:\s+WHERE\b|$)", re.IGNORECASE
)
_FEATURE_RE = re.compile(r"feature\s*=\s*\"([^\"]*)\"")


def _split_arguments(text: str) -> list[str]:
    """Split a cfg argument list on its top-level commas."""
    parts: list[str] = []
    current: list[str] = []
    depth = 0
    for char in text:
        if char in "([":
            depth += 1
        elif char in ")]":
            depth -= 1
        if char == "," and depth == 0:
            parts.append("".join(current))
            current = []
            continue
        current.append(char)
    parts.append("".join(current))
    return [part.strip() for part in parts if part.strip()]


def _permissive_gate(inner: str) -> bool:
    """True for a gate that includes the `test` token.

    The attribute's inner text comes from the scanner's mask, where string
    literals are blanked, so a feature name cannot be read from it. The
    `test` token survives, and it is what this predicate keys on.
    """
    text = "".join(inner.split())
    if text == "cfg(test)":
        return True
    if not (text.startswith("cfg(any(") or text.startswith("cfg(all(")):
        return False
    arguments = text[len("cfg(") : -1]
    open_paren = arguments.index("(")
    close_paren = arguments.rindex(")")
    return "test" in _split_arguments(arguments[open_paren + 1 : close_paren])


def _attribute_text(text: str, start: int) -> str:
    """The attribute that governs the item starting at `start`."""
    end = text.find("]", start)
    if end == -1:
        return text[start : start + 200]
    return text[start : end + 1]


def _is_test_support_feature(name: str) -> bool:
    """True when a feature name selects test-only code."""
    return name in TEST_SUPPORT_FEATURES or name.endswith(TEST_SUPPORT_SUFFIX)


def _production_view(text: str, scan) -> str:
    """`text` with every test-only module blanked out.

    Blanking keeps the length and the newline count, so a line number the
    guard reports is the source's own. The gate is narrowed by the raw
    attribute text: a module gated on a feature that is not a test-support
    feature stays in the production view even when it also names `test`.
    """
    spans = rust_test_scan.cfg_test_module_spans(text, scan, is_gate=_permissive_gate)
    kept = []
    for start, end in spans:
        names = _FEATURE_RE.findall(_attribute_text(text, start))
        if all(_is_test_support_feature(name) for name in names):
            kept.append((start, end))
    if not kept:
        return text
    buf = list(text)
    for start, end in kept:
        for index in range(start, min(end, len(buf))):
            if buf[index] != "\n":
                buf[index] = " "
    return "".join(buf)


def _definition_columns(body: str) -> list[str]:
    """The definition columns an INSERT or an UPDATE in `body` writes."""
    flat = " ".join(body.split())
    found: set[str] = set()
    for match in _INSERT_RE.finditer(flat):
        for part in match.group(1).split(","):
            name = part.strip().split(" ")[0].strip("\"'")
            if name in DEFINITION_COLUMNS:
                found.add(name)
    for match in _UPDATE_RE.finditer(flat):
        for part in match.group(1).split(","):
            name = part.split("=")[0].strip()
            if name in DEFINITION_COLUMNS:
                found.add(name)
    return sorted(found)


def _is_projection_write(rel: str, name: str) -> bool:
    return rel == PROJECTION_MODULE and name == PROJECTION_FUNCTION


def detect_problems(root: Path = ROOT) -> list[str]:
    """Find production writers of the definition columns."""
    problems: list[str] = []
    projection_found = False
    for source in rust_test_scan.iter_source_files(root):
        if "tests" in Path(source.rel).parts:
            continue
        production = _production_view(source.text, source.scan)
        for function in rust_test_scan.find_functions(
            production, source.path, source.rel, source.tree
        ):
            if _is_projection_write(source.rel, function.name):
                projection_found = True
                continue
            body = rust_test_scan.scan_source(function.body_text).code()
            columns = _definition_columns(body)
            if not columns:
                continue
            problems.append(
                f"{source.rel}:{function.line}: function '{function.name}' writes the "
                f"definition column(s) {', '.join(columns)} outside "
                f"{PROJECTION_MODULE}::{PROJECTION_FUNCTION}"
            )
    if not projection_found:
        problems.append(
            f"missing projection write {PROJECTION_MODULE}::{PROJECTION_FUNCTION}: "
            "the configuration file has no projection to write"
        )
    return problems


def _write_fixture(root: Path, rel: str, text: str) -> None:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


COLUMN_LIST = (
    "id, provider_kind, display_name, endpoint, tls_policy, scope_kind, scope_ref, "
    "secret_ref, secret_provider_ref, secret_account_ref, state, revision, "
    "time_created, time_updated"
)

PROJECTION_SOURCE = (
    "impl ProviderConnectionStore {\n"
    "    pub async fn apply_definition(&self) {\n"
    "        sqlx::query(\n"
    f"            \"INSERT INTO provider_connections ({COLUMN_LIST}) "
    "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)\",\n"
    "        );\n"
    "    }\n"
    "}\n"
)

LEGACY_AUTHOR_BODY = (
    "    impl ProviderConnectionStore {\n"
    "        pub async fn create(&self) {\n"
    "            sqlx::query(\n"
    f"                \"INSERT INTO provider_connections ({COLUMN_LIST}) "
    "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)\",\n"
    "            );\n"
    "        }\n"
    "    }\n"
)

GATED_LEGACY_SOURCE = (
    "#[cfg(any(test, feature = \"test-support\"))]\n"
    "mod legacy_authors {\n"
    "    use super::*;\n\n"
    + LEGACY_AUTHOR_BODY
    + "}\n"
)

UNGATED_LEGACY_SOURCE = "mod legacy_authors {\n    use super::*;\n\n" + LEGACY_AUTHOR_BODY + "}\n"

PRODUCTION_FEATURE_SOURCE = (
    "#[cfg(any(test, feature = \"production\"))]\n"
    "mod legacy_authors {\n"
    "    use super::*;\n\n"
    + LEGACY_AUTHOR_BODY
    + "}\n"
)


def run_self_test() -> int:
    failures: list[str] = []

    def check(name: str, condition: bool, detail: str = "") -> None:
        if condition:
            print(f"  ok: {name}")
        else:
            print(f"  FAIL: {name}{': ' + detail if detail else ''}")
            failures.append(name)

    def fixture(root: Path, extra: dict[str, str] | None = None) -> None:
        _write_fixture(root, PROJECTION_MODULE, PROJECTION_SOURCE)
        for rel, text in (extra or {}).items():
            _write_fixture(root, rel, text)

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        fixture(
            root,
            {
                "crates/example/src/lib.rs": (
                    "fn rogue_writer() {\n"
                    "    sqlx::query(\"INSERT INTO provider_connections "
                    "(id, provider_kind) VALUES (?, ?)\");\n"
                    "}\n"
                )
            },
        )
        problems = detect_problems(root)
        check(
            "a second insert outside the projection write rejected",
            any("rogue_writer" in item for item in problems),
            str(problems),
        )

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        fixture(
            root,
            {
                "crates/example/src/lib.rs": (
                    "fn rogue_updater() {\n"
                    "    sqlx::query(\"UPDATE provider_connections SET endpoint = ? "
                    "WHERE id = ?\");\n"
                    "}\n"
                )
            },
        )
        problems = detect_problems(root)
        check(
            "an update of a definition column outside the projection write rejected",
            any("rogue_updater" in item and "endpoint" in item for item in problems),
            str(problems),
        )

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        fixture(root, {"crates/codegg-core/src/legacy.rs": UNGATED_LEGACY_SOURCE})
        problems = detect_problems(root)
        check(
            "a legacy author that lost its gate rejected",
            any("create" in item for item in problems),
            str(problems),
        )

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        fixture(root, {"crates/codegg-core/src/legacy.rs": PRODUCTION_FEATURE_SOURCE})
        problems = detect_problems(root)
        check(
            "a legacy author gated on a production feature rejected",
            any("create" in item for item in problems),
            str(problems),
        )

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        _write_fixture(root, "crates/example/src/lib.rs", "fn reader() {}\n")
        problems = detect_problems(root)
        check(
            "a tree whose projection write is gone rejected",
            any("missing projection write" in item for item in problems),
            str(problems),
        )

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        fixture(root, {"crates/codegg-core/src/legacy.rs": GATED_LEGACY_SOURCE})
        problems = detect_problems(root)
        check("a gated legacy author and a clean tree accepted", not problems, str(problems))

    if failures:
        print(f"check_provider_connection_definition_authority --self-test: "
              f"{len(failures)} failing")
        return 1
    print("check_provider_connection_definition_authority --self-test: all checks pass")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="prove the guard rejects a definition writer outside the projection write",
    )
    args = parser.parse_args()

    if args.self_test:
        print("check_provider_connection_definition_authority --self-test")
        return run_self_test()

    try:
        problems = detect_problems()
    except OSError as error:
        print(f"check_provider_connection_definition_authority: source scan failed: {error}")
        return 1
    if problems:
        print("check_provider_connection_definition_authority check failed:")
        for problem in problems:
            print(f"  - {problem}")
        print(f"check_provider_connection_definition_authority: {len(problems)} violation(s)")
        return 1
    print("check_provider_connection_definition_authority: all checks pass")
    return 0


if __name__ == "__main__":
    sys.exit(main())
