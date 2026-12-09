#!/usr/bin/env python3
"""A collapsed corpus is a record, not a deletion.

Milestone M005 of the test-suite portfolio line replaces same-shape test corpora
-- one helper, one assertion, N literals -- with one labelled case table per
behaviour. That trade is only safe if every literal the old tests wrote down
still reaches the survivor's table, if the group keeps a named boundary
representative, and if a recorded removal is actually gone.

docs/test-consolidation.toml is that record. Each [[groups]] entry carries:

    shape     a short description of the shared shape
    survivor  "file::test_name" -- the table-driven test that now holds the cases
    boundary  "file::test_name" -- the retained representative for the class
    cases     the literals folded into the survivor's table
    removed   the "file::test_name" entries the table replaced
    reason    why the collapse is safe (optional, recommended)

This guard fails when two groups claim the same survivor or the same removal, when
a recorded case literal is absent from the survivor's body,
when a boundary test does not exist, when a recorded removed function still
exists, and when a group records nothing at all. It reads Rust through
scripts/rust_test_scan.py; it never parses Rust with a regex.

Modes:
    python3 scripts/check_test_consolidation.py             # the guard
    python3 scripts/check_test_consolidation.py --self-test  # non-vacuity
"""

from __future__ import annotations

import argparse
import sys
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import rust_test_scan as rts  # noqa: E402

SCHEMA_VERSION = 1
MANIFEST = ROOT / "docs" / "test-consolidation.toml"
GROUP_KEYS = ("shape", "survivor", "boundary", "cases", "removed")
# `docs/test-duplication.toml` and `docs/test-assertion-quality.toml` spell the
# key `schema-version`. Both spellings are read here so the three same-domain
# manifests can agree; a file declaring both with different values is refused,
# and so is any version this guard does not understand.
SCHEMA_KEYS = ("schema-version", "schema_version")


class ManifestError(RuntimeError):
    """The consolidation manifest is unreadable, unversioned or incomplete."""


def load(path: Path = MANIFEST) -> dict:
    """Read and validate the manifest. An unknown schema is refused."""
    if not path.is_file():
        raise ManifestError(f"{path} does not exist")
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except tomllib.TOMLDecodeError as error:
        raise ManifestError(f"{path} is not valid TOML: {error}") from error
    _refuse_unknown_schema(data, path)
    groups = data.get("groups", [])
    if not isinstance(groups, list):
        raise ManifestError(f"{path}: groups must be an array of tables")
    for index, group in enumerate(groups, start=1):
        if not isinstance(group, dict):
            raise ManifestError(f"{path}: group {index} is not a table")
        for key in GROUP_KEYS:
            if key not in group:
                raise ManifestError(f"{path}: group {index} is missing {key}")
    return data


def _refuse_unknown_schema(data: dict, path: Path) -> None:
    """Refuse a versionless manifest, an ambiguous one and an unknown version."""
    present = [data[key] for key in SCHEMA_KEYS if key in data]
    if not present:
        raise ManifestError(f"{path}: declares no schema version; refusing to guess")
    if len(set(present)) > 1:
        raise ManifestError(f"{path}: conflicting schema versions {present!r}; refusing to guess")
    if present[0] != SCHEMA_VERSION:
        raise ManifestError(
            f"{path}: schema version {present[0]!r} is not supported "
            f"(this guard understands {SCHEMA_VERSION}); refusing to guess"
        )


def _split(entry: str) -> tuple[str, str]:
    """Split "file::name" into its two halves."""
    if "::" not in entry:
        raise ManifestError(f"{entry!r} is not a file::test_name reference")
    path, name = entry.rsplit("::", 1)
    if not path or not name:
        raise ManifestError(f"{entry!r} is not a file::test_name reference")
    return path, name


def _present(case: str, text: str) -> bool:
    """Whether a case literal reaches the survivor, in source or escaped form.

    A TOML basic string parses "\n" to a newline, while the Rust table holds the
    two-character escape; both spellings are accepted so the guard reports a
    missing case rather than a missing spelling. A module-level const table next
    to the survivor is part of the same table, which is why the caller also
    checks the file.
    """
    escaped = (
        case.replace("\\", "\\\\")
        .replace("\n", "\\n")
        .replace("\t", "\\t")
        .replace('"', '\\"')
    )
    return case in text or escaped in text


def _index(root: Path) -> dict[tuple[str, str], object]:
    """Every test function keyed by (file, name)."""
    return {(function.rel, function.name): function for function in rts.collect_test_functions(root)}


def check_tree(root: Path = ROOT, path: Path = MANIFEST) -> list[str]:
    """Every violation the manifest records against the tree."""
    data = load(path)
    functions = _index(root)
    violations: list[str] = []
    seen_survivors: dict[str, int] = {}
    seen_removed: dict[str, int] = {}
    for index, group in enumerate(data.get("groups", []), start=1):
        label = f"group {index} ({group.get('shape', 'no shape')})"
        cases = group.get("cases", [])
        removed = group.get("removed", [])
        if not cases:
            violations.append(f"{label}: records no cases; a collapse without cases removes coverage")
        if not removed:
            violations.append(f"{label}: records no removed functions; it is not a consolidation")

        survivor_ref = str(group["survivor"])
        if survivor_ref in seen_survivors:
            violations.append(
                f"{label}: survivor {survivor_ref} is already group "
                f"{seen_survivors[survivor_ref]}'s survivor; one table per behaviour"
            )
        else:
            seen_survivors[survivor_ref] = index

        survivor_path, survivor_name = _split(survivor_ref)
        survivor = functions.get((survivor_path, survivor_name))
        if survivor is None:
            violations.append(f"{label}: survivor {group['survivor']} is not a test function")
        else:
            file_text = ""
            survivor_file = root / survivor_path
            if survivor_file.is_file():
                file_text = survivor_file.read_text(encoding="utf-8")
            for case in cases:
                if not _present(str(case), survivor.body_text) and not _present(
                    str(case), file_text
                ):
                    violations.append(
                        f"{label}: case {case!r} is not in the body of {group['survivor']}"
                    )

        boundary_path, boundary_name = _split(str(group["boundary"]))
        if (boundary_path, boundary_name) not in functions:
            violations.append(f"{label}: boundary {group['boundary']} is not a test function")

        for entry in removed:
            entry_ref = str(entry)
            if entry_ref in seen_removed:
                violations.append(
                    f"{label}: {entry_ref} is already recorded as removed by group "
                    f"{seen_removed[entry_ref]}; a function is collapsed once"
                )
            else:
                seen_removed[entry_ref] = index
            removed_path, removed_name = _split(entry_ref)
            if not (root / removed_path).is_file():
                violations.append(f"{label}: removed entry {entry} names a file that does not exist")
                continue
            if (removed_path, removed_name) in functions:
                violations.append(f"{label}: {entry} is recorded as removed but still exists")
    return violations


SURVIVOR = """#[test]
fn table_survives() {
    for case in ["alpha", "beta"] {
        assert!(true, "{case}");
    }
}
"""

BOUNDARY = """#[test]
fn boundary_rep() {
    assert!(true);
}
"""

GONE = """#[test]
fn gamma_test() {
    assert!(true);
}
"""

GROUP = """
[[groups]]
shape = "self-test shape"
survivor = "src/a.rs::table_survives"
boundary = "tests/b.rs::boundary_rep"
reason = "self-test fixture"
cases = ["alpha", "beta"]
removed = ["src/a.rs::gamma_test"]
"""


def _fixture(base: Path) -> tuple[Path, Path]:
    root = base / "fixture"
    (root / "src").mkdir(parents=True)
    (root / "tests").mkdir(parents=True)
    (root / "src" / "a.rs").write_text(SURVIVOR, encoding="utf-8")
    (root / "tests" / "b.rs").write_text(BOUNDARY, encoding="utf-8")
    manifest = base / "test-consolidation.toml"
    manifest.write_text("schema_version = 1\n" + GROUP, encoding="utf-8")
    return root, manifest


def _with(old: str, new: str) -> str:
    return ("schema_version = 1\n" + GROUP).replace(old, new)


def _self_test() -> int:
    """Prove the guard rejects a missing literal, a missing boundary and a stale removal."""
    failures: list[str] = []
    with tempfile.TemporaryDirectory(prefix="codegg-test-consolidation-") as raw:
        base = Path(raw)
        root, manifest = _fixture(base)
        violations = check_tree(root, manifest)
        if violations:
            _report([f"the unmodified fixture must pass: {violations[0]}"])
            return 1

        cases = [
            ("a missing case literal", _with('"beta"', '"delta"'), None),
            ("a missing boundary", _with("tests/b.rs::boundary_rep", "tests/b.rs::absent"), None),
            ("a stale removal", _with("src/a.rs::gamma_test", "src/a.rs::table_survives"), None),
            ("a group with no cases", _with('cases = ["alpha", "beta"]', "cases = []"), None),
        ]
        for label, text, _ in cases:
            injected = base / "injected.toml"
            injected.write_text(text, encoding="utf-8")
            found = check_tree(root, injected)
            if found:
                print(f"  rejected {label}: {found[0]}")
            else:
                failures.append(f"the guard did not reject {label}")

        duplicated = base / "duplicated.toml"
        duplicated.write_text("schema_version = 1\n" + GROUP + GROUP, encoding="utf-8")
        found = check_tree(root, duplicated)
        if found:
            print(f"  rejected a duplicated group: {found[0]}")
        else:
            failures.append("the guard did not reject a duplicated group")

        broken = base / "broken.toml"
        broken.write_text(_with("schema_version = 1", "schema_version = 99"), encoding="utf-8")
        try:
            load(broken)
        except ManifestError as error:
            print(f"  refused an unknown schema version: {error}")
        else:
            failures.append("the guard did not refuse an unknown schema version")

        alias = base / "alias.toml"
        alias.write_text(
            ("schema_version = 1\n" + GROUP).replace("schema_version = 1", "schema-version = 1"),
            encoding="utf-8",
        )
        try:
            load(alias)
        except ManifestError as error:
            failures.append(f"the guard refused the sibling `schema-version` spelling: {error}")
        else:
            print("  accepted the sibling `schema-version` spelling")

        conflict = base / "conflict.toml"
        conflict.write_text(
            ("schema_version = 1\n" + GROUP).replace(
                "schema_version = 1", "schema_version = 1\nschema-version = 2"
            ),
            encoding="utf-8",
        )
        try:
            load(conflict)
        except ManifestError as error:
            print(f"  refused conflicting schema spellings: {error}")
        else:
            failures.append("the guard did not refuse conflicting schema spellings")

        (root / "src" / "gone.rs").write_text(GONE, encoding="utf-8")
        still_there = base / "still-there.toml"
        still_there.write_text(
            _with('removed = ["src/a.rs::gamma_test"]', 'removed = ["src/gone.rs::gamma_test"]'),
            encoding="utf-8",
        )
        found = check_tree(root, still_there)
        if found:
            print(f"  rejected a recorded removal that still exists: {found[0]}")
        else:
            failures.append("the guard did not reject a recorded removal that still exists")

    if failures:
        _report(failures)
        return 1
    print("test consolidation guard self-test passed")
    return 0


def _report(failures: list[str]) -> None:
    for failure in failures:
        print(f"ERROR: {failure}", file=sys.stderr)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--self-test", action="store_true", help="prove the guard can fail")
    parser.add_argument("--manifest", default=str(MANIFEST))
    args = parser.parse_args()
    if args.self_test:
        return _self_test()
    try:
        violations = check_tree(ROOT, Path(args.manifest))
    except ManifestError as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 1
    if violations:
        for violation in violations:
            print(f"ERROR: {violation}", file=sys.stderr)
        print(f"{len(violations)} consolidation violation(s)", file=sys.stderr)
        return 1
    data = load(Path(args.manifest))
    groups = data.get("groups", [])
    collapsed = sum(len(group.get("removed", [])) for group in groups)
    print(f"test consolidation guard passed: {len(groups)} groups, {collapsed} functions collapsed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
