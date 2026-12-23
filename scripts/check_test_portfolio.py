#!/usr/bin/env python3
"""The test portfolio may not grow past its banked ceiling.

The measured total of test functions lives in architecture/overview.md and the
allowed maximum lives in docs/test-portfolio.toml; this guard compares them. It
is a ratchet in **both** directions, exactly as docs/comment-budget.toml is:

- a tree with more functions than the ceiling fails, so growth is a decision;
- a ceiling that sits above the measured tree fails too, because otherwise the
  headroom a reduction frees could be spent silently by a later test. A
  reduction re-banks the ceiling downward in the same change that retires the
  tests, which is what locks the gain.

The only writer of the manifest is --bank. It re-measures the tree, requires a
reason, and records the date and the baseline commit, so a raise shows up in the
same diff as the tests that needed it. A passing guard run never raises the
ceiling.

Modes:
    python3 scripts/check_test_portfolio.py                     # the guard
    python3 scripts/check_test_portfolio.py --self-test          # non-vacuity
    python3 scripts/check_test_portfolio.py --bank --reason "..."
"""

from __future__ import annotations

import argparse
import concurrent.futures
import os
import sys
import tempfile
import threading
import tomllib
from datetime import date
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import measure_test_portfolio as mtp  # noqa: E402

SCHEMA_VERSION = 1
MANIFEST = ROOT / "docs" / "test-portfolio.toml"
PROVENANCE = ("banked_on", "banked_at", "reason")


class ManifestError(RuntimeError):
    """The manifest is unreadable, unversioned or incomplete."""


def load(path: Path = MANIFEST) -> dict:
    """Read and validate the ceiling manifest. An unknown schema is refused."""
    if not path.is_file():
        raise ManifestError(f"{path} does not exist")
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except tomllib.TOMLDecodeError as error:
        raise ManifestError(f"{path} is not valid TOML: {error}") from error
    version = data.get("schema_version")
    if version != SCHEMA_VERSION:
        raise ManifestError(
            f"{path}: schema_version {version!r} is not supported "
            f"(this guard understands {SCHEMA_VERSION}); refusing to guess"
        )
    ceiling = data.get("ceiling")
    if not isinstance(ceiling, int) or isinstance(ceiling, bool) or ceiling < 0:
        raise ManifestError(f"{path}: ceiling must be a non-negative integer")
    for key in PROVENANCE:
        value = data.get(key)
        if not isinstance(value, str) or not value.strip():
            raise ManifestError(f"{path}: {key} must record a non-empty string")
    return data


def evaluate(root: Path = ROOT, path: Path = MANIFEST) -> tuple[bool, list[str], int]:
    """Compare the tree to its ceiling. Returns (ok, problems, measured total)."""
    manifest = load(path)
    total = mtp.measure(root)["total"]
    ceiling = manifest["ceiling"]
    problems: list[str] = []
    if total > ceiling:
        problems.append(
            f"the test portfolio exceeds its banked ceiling: {total} functions, "
            f"ceiling {ceiling} (+{total - ceiling})."
        )
        problems.append(
            "  Two remedies, both deliberate: retire an equivalent test (and re-bank "
            "the ceiling DOWN in the same change), or"
        )
        problems.append(
            '  raise the ceiling: python3 scripts/check_test_portfolio.py --bank --reason "<why>"'
        )
        problems.append("  A passing test run never raises the ceiling.")
    elif total < ceiling:
        problems.append(
            f"the banked ceiling sits above the measured tree: {total} functions, "
            f"ceiling {ceiling} ({total - ceiling})."
        )
        problems.append(
            "  A reduction must be banked downward in the same change, or the freed "
            "headroom is silently spendable by a later test:"
        )
        problems.append(
            '  python3 scripts/check_test_portfolio.py --bank --reason "<what was retired>"'
        )
    return (not problems, problems, total)


def render(ceiling: int, reason: str, baseline: str, banked_on: str) -> str:
    """The manifest text. --bank is its only writer."""
    header = [
        "# docs/test-portfolio.toml",
        "#",
        "# The test portfolio CEILING: the number of test functions the tree may",
        "# carry. It is derived from a measurement, never hand-written -- the only",
        "# writer is the --bank mode of scripts/check_test_portfolio.py, which",
        "# re-measures the tree and records the date and the baseline commit.",
        "#",
        "# The ratchet is two-directional. The tree may not exceed the ceiling, and",
        "# the ceiling may not sit above the tree: a reduction is re-banked DOWN in",
        "# the same change that retires the tests, so the freed headroom cannot be",
        "# spent later. Raising the ceiling is a reviewed act, not a side effect of",
        "# a passing run.",
        "",
        "schema_version = 1",
        f"ceiling = {ceiling}",
        f'banked_on = "{banked_on}"',
        f'banked_at = "{baseline}"',
        f'reason = "{_escape(reason)}"',
        "",
        "# The measurement itself is not recorded here: it lives in",
        "# architecture/overview.md (the Test functions row) and is reproduced by",
        "# python3 scripts/measure_test_portfolio.py.",
    ]
    return "\n".join(header) + "\n"


def _escape(text: str) -> str:
    """A TOML basic-string body."""
    return text.replace("\\", "\\\\").replace('"', '\\"').replace("\n", " ")


def bank(
    path: Path = MANIFEST, reason: str = "", root: Path = ROOT, total: int | None = None
) -> int:
    """Re-measure and rewrite the manifest. The only writer of the ceiling."""
    reason = reason.strip()
    if not reason:
        raise ManifestError("--bank requires --reason: a raise or a reduction is a decision")
    measured = mtp.measure(root)["total"]
    if total is not None and total != measured:
        raise ManifestError(
            f"--bank {total} disagrees with the measured tree ({measured} functions); "
            "the manifest records the measurement, not a target"
        )
    ceiling = measured if total is None else total
    text = render(ceiling, reason, mtp.baseline_sha(root), date.today().isoformat())
    path.parent.mkdir(parents=True, exist_ok=True)
    # A unique temporary per writer: two concurrent banks each publish a
    # complete file with one atomic rename, so neither can observe a torn one.
    temporary = path.with_name(f"{path.name}.{os.getpid()}.{threading.get_ident()}.tmp")
    with open(temporary, "w", encoding="utf-8") as handle:
        handle.write(text)
        handle.flush()
        os.fsync(handle.fileno())
    os.replace(temporary, path)
    return ceiling


TWO_TESTS = """#[test]
fn first() {
    assert!(true);
}

#[test]
fn second() {
    assert!(true);
}
"""

ONE_TEST = """#[test]
fn one() {
    assert!(true);
}
"""

THREE_TESTS = """#[test]
fn a() {
    assert!(true);
}

#[test]
fn b() {
    assert!(true);
}

#[test]
fn c() {
    assert!(true);
}
"""


def _fixture(base: Path) -> Path:
    """A four-function tree: two library tests, one family member, one standalone."""
    root = base / "fixture"
    (root / "src").mkdir(parents=True)
    (root / "tests" / "family").mkdir(parents=True)
    (root / "Cargo.toml").write_text(
        '[package]\nname = "fixture"\nversion = "0.0.0"\n\n'
        '[[test]]\nname = "family"\npath = "tests/family/mod.rs"\n',
        encoding="utf-8",
    )
    (root / "src" / "lib.rs").write_text(TWO_TESTS, encoding="utf-8")
    (root / "tests" / "family" / "mod.rs").write_text(ONE_TEST, encoding="utf-8")
    (root / "tests" / "standalone.rs").write_text(ONE_TEST, encoding="utf-8")
    return root


def _rewrite_ceiling(path: Path, ceiling: int) -> None:
    text = path.read_text(encoding="utf-8")
    lines = [
        f"ceiling = {ceiling}" if line.startswith("ceiling = ") else line
        for line in text.splitlines()
    ]
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def _with_schema(path: Path, version: int) -> str:
    return "\n".join(
        f"schema_version = {version}" if line.startswith("schema_version = ") else line
        for line in path.read_text(encoding="utf-8").splitlines()
    ) + "\n"


def _without_reason(path: Path) -> str:
    return "\n".join(
        "" if line.startswith("reason = ") else line
        for line in path.read_text(encoding="utf-8").splitlines()
    ) + "\n"


def _report(failures: list[str]) -> None:
    for failure in failures:
        print(f"ERROR: {failure}", file=sys.stderr)


def _self_test() -> int:
    """Prove the guard fails on growth, on unbanked reduction and on a bad schema."""
    failures: list[str] = []
    with tempfile.TemporaryDirectory(prefix="codegg-test-portfolio-") as raw:
        base = Path(raw)
        root = _fixture(base)
        manifest = base / "test-portfolio.toml"
        total = mtp.measure(root)["total"]
        if total != 4:
            _report([f"the fixture must measure 4 functions, measured {total}"])
            return 1
        bank(manifest, "self-test fixture", root, total)
        ok, problems, _ = evaluate(root, manifest)
        if not ok:
            failures.append(f"the unmodified fixture must pass: {problems[0]}")

        (root / "tests" / "extra.rs").write_text(ONE_TEST, encoding="utf-8")
        ok, problems, _ = evaluate(root, manifest)
        if ok:
            failures.append("the guard did not reject an injected +1")
        else:
            print(f"  rejected an injected +1: {problems[0]}")
        (root / "tests" / "extra.rs").unlink()

        _rewrite_ceiling(manifest, total + 1)
        ok, problems, _ = evaluate(root, manifest)
        if ok:
            failures.append("the guard did not reject a ceiling above the tree")
        else:
            print(f"  rejected a ceiling above the tree: {problems[0]}")
        bank(manifest, "self-test restore", root, total)

        for label, text in (
            ("an unknown schema version", _with_schema(manifest, 99)),
            ("a missing reason", _without_reason(manifest)),
        ):
            broken = base / "broken.toml"
            broken.write_text(text, encoding="utf-8")
            try:
                load(broken)
            except ManifestError as error:
                print(f"  refused {label}: {error}")
            else:
                failures.append(f"the guard did not refuse {label}")

        bank(manifest, "self-test rewrite", root, total)
        bank(manifest, "self-test rewrite again", root, total)
        text = manifest.read_text(encoding="utf-8")
        ceilings = [line for line in text.splitlines() if line.startswith("ceiling = ")]
        if ceilings != [f"ceiling = {total}"]:
            failures.append(f"two banks must leave one ceiling, found {ceilings}")

        with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
            writes = [
                pool.submit(bank, manifest, f"concurrent {index}", root, total)
                for index in (1, 2)
            ]
            for write in writes:
                write.result()
        try:
            data = load(manifest)
        except ManifestError as error:
            failures.append(f"a concurrent bank tore the manifest: {error}")
        else:
            if data["ceiling"] != total:
                failures.append("a concurrent bank changed the ceiling")

        outside = base / "outside.rs"
        outside.write_text(THREE_TESTS, encoding="utf-8")
        (root / "tests" / "linked.rs").symlink_to(outside)
        escaped = mtp.measure(root)
        if escaped["total"] != total:
            failures.append(
                f"a symlink out of the root changed the total: {escaped['total']} != {total}"
            )
        elif escaped["skipped_outside_root"] != 3:
            failures.append(
                "a symlink out of the root was not reported as skipped: "
                f"{escaped['skipped_outside_root']}"
            )
        else:
            print(f"  excluded {escaped['skipped_outside_root']} functions behind a symlink")

    if failures:
        _report(failures)
        return 1
    print("test portfolio guard self-test passed")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--self-test", action="store_true", help="prove the guard can fail")
    parser.add_argument(
        "--bank", nargs="?", type=int, const=-1, help="rewrite the ceiling from the tree"
    )
    parser.add_argument("--reason", default="", help="why the ceiling moved; required by --bank")
    parser.add_argument("--manifest", default=str(MANIFEST))
    args = parser.parse_args()
    path = Path(args.manifest)
    if args.self_test:
        return _self_test()
    try:
        if args.bank is not None:
            explicit = None if args.bank == -1 else args.bank
            ceiling = bank(path, args.reason, total=explicit)
            print(f"banked test portfolio ceiling at {ceiling}")
            return 0
        ok, problems, total = evaluate(ROOT, path)
    except ManifestError as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 1
    if not ok:
        for problem in problems:
            print(f"ERROR: {problem}", file=sys.stderr)
        return 1
    manifest = load(path)
    print(
        f"test portfolio guard passed: {total} functions, ceiling {manifest['ceiling']}, "
        f"banked {manifest['banked_on']} at {manifest['banked_at'][:12]}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
