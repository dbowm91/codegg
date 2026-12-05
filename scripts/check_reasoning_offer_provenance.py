#!/usr/bin/env python3
"""Guard source provenance for the OpenCode Go reasoning offer.

R003 records D1: effort labels are offered only from a model's declared
capability record. The captured catalog records must remain attributable, and
the Rust test for an unestablished effort axis must remain active. This guard
checks those evidence links; it does not reimplement the offer policy.

Run directly or with --self-test to prove the guard rejects an undated label
record and a removed test.
"""

from __future__ import annotations

import argparse
import sys
import tomllib
from datetime import date
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
ASSET_PATHS = (
    "crates/codegg-core/assets/model-adapters/opencode_go.toml",
    "crates/codegg-core/assets/model-adapters/opencode_go_deepseek.toml",
)
TEST_REL = "crates/codegg-protocol/src/provider.rs"
TEST_NAME = "an_unestablished_effort_axis_offers_no_effort_labels"

sys.path.insert(0, str(Path(__file__).resolve().parent))

import rust_test_scan  # noqa: E402  (path is set above)


def _match_sections(source: str, label: str) -> tuple[list[dict], list[list[str]]]:
    """Parse match records and keep their source comments paired by section."""
    try:
        parsed = tomllib.loads(source)
    except tomllib.TOMLDecodeError as error:
        raise ValueError(f"{label}: invalid TOML: {error}") from error
    matches = parsed.get("match")
    if not isinstance(matches, list):
        raise ValueError(f"{label}: no match records")

    lines = source.splitlines()
    starts = [index for index, line in enumerate(lines) if line.strip() == "[[match]]"]
    if len(starts) != len(matches):
        raise ValueError(f"{label}: cannot pair parsed match records with source sections")
    sections = [
        lines[start : starts[index + 1] if index + 1 < len(starts) else len(lines)]
        for index, start in enumerate(starts)
    ]
    return matches, sections


def check_asset_sources(asset_sources: dict[str, str]) -> list[str]:
    """Require dated references on each captured match declaring effort labels."""
    failures: list[str] = []
    for label in ASSET_PATHS:
        source = asset_sources.get(label)
        if source is None:
            failures.append(f"{label}: asset source is missing")
            continue
        try:
            matches, sections = _match_sections(source, label)
        except ValueError as error:
            failures.append(str(error))
            continue

        for index, (match, section) in enumerate(zip(matches, sections), start=1):
            capability = match.get("reasoning_capability")
            if not isinstance(capability, dict) or "accepted_effort_labels" not in capability:
                continue
            source_lines = [
                line.strip()[len("# Source:") :].strip()
                for line in section
                if line.strip().startswith("# Source:")
            ]
            prefix = f"{label}: match {index}"
            if len(source_lines) != 1:
                failures.append(
                    f"{prefix}: accepted_effort_labels needs exactly one dated # Source reference"
                )
                continue

            fields = source_lines[0].split(maxsplit=1)
            if len(fields) != 2 or not fields[1].strip():
                failures.append(
                    f"{prefix}: accepted_effort_labels needs a source date and reference"
                )
                continue
            source_date, source_reference = fields
            try:
                valid_date = date.fromisoformat(source_date).isoformat() == source_date
            except ValueError:
                valid_date = False
            if not valid_date:
                failures.append(f"{prefix}: invalid or missing ISO source date {source_date!r}")
            if not source_reference.strip():
                failures.append(f"{prefix}: source reference is empty")
    return failures


def check_offer_test_source(source: str) -> list[str]:
    """Require the offer-rule test to exist as an active Rust test function."""
    tests = rust_test_scan.find_test_functions(source, Path(TEST_REL), TEST_REL, "crates")
    matches = [test for test in tests if test.name == TEST_NAME]
    if not matches:
        return [f"{TEST_REL}: required test {TEST_NAME} is missing"]
    if len(matches) != 1:
        return [f"{TEST_REL}: required test {TEST_NAME} appears {len(matches)} times"]
    if matches[0].is_ignored:
        return [f"{TEST_REL}: required test {TEST_NAME} is marked #[ignore]"]
    return []


def _load_asset_sources(root: Path) -> tuple[dict[str, str], list[str]]:
    sources: dict[str, str] = {}
    failures: list[str] = []
    for label in ASSET_PATHS:
        try:
            sources[label] = (root / label).read_text(encoding="utf-8")
        except OSError as error:
            failures.append(f"{label}: cannot read asset: {error}")
    return sources, failures


def _load_test_source(root: Path) -> tuple[str | None, list[str]]:
    path = root / TEST_REL
    try:
        return path.read_text(encoding="utf-8"), []
    except OSError as error:
        return None, [f"{TEST_REL}: cannot read Rust source: {error}"]


def _self_test(root: Path = REPO_ROOT) -> int:
    """Prove an undated label record and a removed test are rejected."""
    failures = 0
    undated = """schema_version = 1
[[match]]
provider = ["opencode_go"]
[match.reasoning_capability]
effort_status = "supported"
accepted_effort_labels = ["low"]
"""
    asset_sources, asset_failures = _load_asset_sources(root)
    asset_sources[ASSET_PATHS[0]] = undated
    provenance_findings = asset_failures + check_asset_sources(asset_sources)
    expected_provenance_rejection = (
        f"{ASSET_PATHS[0]}: match 1: accepted_effort_labels needs exactly one dated # Source reference"
    )
    if expected_provenance_rejection in provenance_findings:
        print("  PASS: an undated effort-label record is rejected")
    else:
        print("  FAIL: the guard did not reject the injected undated record")
        failures += 1

    source, source_failures = _load_test_source(root)
    if source_failures or source is None:
        for finding in source_failures:
            print(f"  FAIL: {finding}")
        return 1
    tests = rust_test_scan.find_test_functions(source, Path(TEST_REL), TEST_REL, "crates")
    candidates = [test for test in tests if test.name == TEST_NAME]
    if len(candidates) != 1:
        print(f"  FAIL: cannot inject removal of exactly one {TEST_NAME} test")
        return 1
    test = candidates[0]
    without_test = source[: test.item_start] + source[test.body_end + 1 :]
    removal_findings = check_offer_test_source(without_test)
    expected_removal = f"{TEST_REL}: required test {TEST_NAME} is missing"
    if expected_removal in removal_findings:
        print("  PASS: removing the offer-rule test is rejected")
    else:
        print("  FAIL: the guard did not reject the removed offer-rule test")
        failures += 1

    asset_sources, asset_failures = _load_asset_sources(root)
    current_findings = asset_failures + check_asset_sources(asset_sources)
    current_findings.extend(check_offer_test_source(source))
    if current_findings:
        for finding in current_findings:
            print(f"  FAIL: real tree: {finding}")
        failures += 1
    else:
        print("  PASS: real tree satisfies both guarded evidence links")

    print("check_reasoning_offer_provenance --self-test: " + ("FAILED" if failures else "all checks pass"))
    return 1 if failures else 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true", help="prove both guard checks reject defects")
    args = parser.parse_args(argv)
    if args.self_test:
        return _self_test()

    failures: list[str] = []
    assets, asset_failures = _load_asset_sources(REPO_ROOT)
    failures.extend(asset_failures)
    failures.extend(check_asset_sources(assets))
    source, source_failures = _load_test_source(REPO_ROOT)
    failures.extend(source_failures)
    if source is not None:
        failures.extend(check_offer_test_source(source))

    if failures:
        for finding in failures:
            print(f"  FAIL: {finding}")
        print(f"check_reasoning_offer_provenance: {len(failures)} failing")
        return 1
    print("check_reasoning_offer_provenance: all checks pass")
    return 0


if __name__ == "__main__":
    sys.exit(main())
