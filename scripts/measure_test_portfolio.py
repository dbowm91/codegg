#!/usr/bin/env python3
"""Measure the test portfolio: functions, trees, and Cargo-target attribution.

One script measures the size of the verification corpus so that no document and
no guard has to hand-maintain it. It reports the number of test *functions* the
tree carries, per tree and in total, and the package and Cargo target each one
is built into.

The Rust parsing is not reimplemented here. `scripts/rust_test_scan.py` is the
repository Rust-aware scanner and the only parser this script may use: a regex
over this tree misreads a lifetime as a character literal and undercounts the
integration tree badly.

Target attribution follows Cargo own rules rather than a filename guess. A
`[[test]]` table in a package manifest claims its declared `path` and, when that
path is a directory entry point (`tests/<family>/mod.rs`), every module beneath
that directory. A `tests/<name>.rs` with no declaration is Cargo autodiscovered
integration target of that name. A source file under `src/` belongs to the
package library target when `src/lib.rs` exists and to its binary target when
`src/main.rs` exists -- both when both exist, in which case the function is
reported under both targets and still counted once in the total.

Modes:
    python3 scripts/measure_test_portfolio.py
    python3 scripts/measure_test_portfolio.py --format toml
    python3 scripts/measure_test_portfolio.py --root /tmp/fixture --baseline HEAD
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import tomllib
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import rust_test_scan as rts  # noqa: E402

SCHEMA_VERSION = 1
DEFAULT_PACKAGE = "codegg"


@dataclass(frozen=True)
class Target:
    """One Cargo target, as a test binary or a unit-test target."""

    package: str
    name: str
    kind: str
    functions: int


def package_directory(root: Path, package: str) -> Path:
    """The directory that holds the package manifest."""
    return root if package == DEFAULT_PACKAGE else root / "crates" / package


def packages(root: Path) -> list[str]:
    """Every Rust package in the workspace, root package first."""
    found = [DEFAULT_PACKAGE]
    for manifest in sorted(root.glob("crates/*/Cargo.toml")):
        found.append(manifest.parent.name)
    return found


def _manifest(root: Path, package: str) -> dict:
    path = package_directory(root, package) / "Cargo.toml"
    if not path.is_file():
        return {}
    try:
        return tomllib.loads(path.read_text(encoding="utf-8"))
    except tomllib.TOMLDecodeError as error:
        raise SystemExit(f"cannot parse {path}: {error}") from error


def declared_test_targets(root: Path, package: str) -> list[tuple[str, str]]:
    """The `[[test]]` tables of a package, as (name, path) pairs."""
    declared: list[tuple[str, str]] = []
    for table in _manifest(root, package).get("test", []):
        name = table.get("name")
        path = table.get("path")
        if not name:
            continue
        declared.append((name, path or f"tests/{name}.rs"))
    return declared


def binary_targets(root: Path, package: str) -> list[str]:
    """The package binary target names."""
    manifest = _manifest(root, package)
    names = [table.get("name") for table in manifest.get("bin", []) if table.get("name")]
    if not names and (package_directory(root, package) / "src" / "main.rs").is_file():
        names = [package]
    return names


def target_map(root: Path, package: str) -> list[tuple[str, str]]:
    """Every integration target of a package: declared first, then discovered."""
    directory = package_directory(root, package)
    declared = declared_test_targets(root, package)
    claimed = {path for _, path in declared}
    found = list(declared)
    tests_dir = directory / "tests"
    if tests_dir.is_dir():
        for path in sorted(tests_dir.glob("*.rs")):
            rel = path.relative_to(directory).as_posix()
            if rel not in claimed:
                found.append((path.stem, rel))
        for entry in sorted(tests_dir.glob("*/main.rs")):
            rel = entry.relative_to(directory).as_posix()
            if rel not in claimed:
                found.append((entry.parent.name, rel))
    return found


def _split(rel: str) -> tuple[str, str]:
    """Split a repository-relative path into (package, path inside the package)."""
    parts = rel.split("/")
    if len(parts) >= 3 and parts[0] == "crates":
        return parts[1], "/".join(parts[2:])
    return DEFAULT_PACKAGE, rel


def attribution(rel: str, root: Path, maps: dict[str, list[tuple[str, str]]]) -> list[Target]:
    """The targets a source file is built into. Empty when nothing claims it."""
    package, inner = _split(rel)
    directory = package_directory(root, package)
    found: list[Target] = []
    if inner.startswith("tests/"):
        for name, path in maps.get(package, []):
            entry = path.rsplit("/", 1)[0] if "/" in path else ""
            if inner == path or (path.endswith("/mod.rs") and inner.startswith(entry + "/")):
                found.append(Target(package, name, "test", 0))
                break
        else:
            stem = inner[len("tests/"):]
            if stem.endswith(".rs") and "/" not in stem:
                found.append(Target(package, stem[:-3], "test", 0))
    elif inner.startswith("src/"):
        if (directory / "src" / "lib.rs").is_file():
            found.append(Target(package, "lib", "lib", 0))
        for name in binary_targets(root, package):
            found.append(Target(package, name, "bin", 0))
    return found


def _inside(path: Path, root: Path) -> bool:
    """False when a resolved path escapes the measured root."""
    try:
        path.resolve().relative_to(root.resolve())
    except (OSError, ValueError):
        return False
    return True


def measure(root: Path = ROOT) -> dict:
    """The portfolio measurement. Deterministic apart from `measured_at`."""
    maps = {package: target_map(root, package) for package in packages(root)}
    counts: dict[Target, int] = {}
    trees = {tree: 0 for tree in rts.TREES}
    inside: dict[str, bool] = {}
    skipped = 0
    unattributed = 0
    for function in rts.collect_test_functions(root):
        if function.rel not in inside:
            inside[function.rel] = _inside(function.file, root)
        if not inside[function.rel]:
            skipped += 1
            continue
        trees[function.tree] += 1
        targets = attribution(function.rel, root, maps)
        if not targets:
            unattributed += 1
        for target in targets:
            counts[target] = counts.get(target, 0) + 1
    return {
        "schema_version": SCHEMA_VERSION,
        "measured_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "baseline_sha": baseline_sha(root),
        "total": sum(trees.values()),
        "trees": dict(sorted(trees.items())),
        "targets": [
            {
                "package": target.package,
                "target": target.name,
                "kind": target.kind,
                "functions": count,
            }
            for target, count in sorted(
                counts.items(), key=lambda item: (item[0].package, item[0].kind, item[0].name)
            )
        ],
        "unattributed": unattributed,
        "skipped_outside_root": skipped,
    }


def baseline_sha(root: Path = ROOT, rev: str = "HEAD") -> str:
    """The commit a measurement was taken at, or `unknown` outside a repository."""
    try:
        result = subprocess.run(
            ["git", "-C", str(root), "rev-parse", rev],
            capture_output=True,
            text=True,
            timeout=15,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return "unknown"
    return result.stdout.strip() if result.returncode == 0 else "unknown"


def render_json(measurement: dict) -> str:
    return json.dumps(measurement, indent=2, sort_keys=False) + "\n"


def render_toml(measurement: dict) -> str:
    lines = [
        f'schema_version = {measurement["schema_version"]}',
        f'measured_at = "{measurement["measured_at"]}"',
        f'baseline_sha = "{measurement["baseline_sha"]}"',
        f'total = {measurement["total"]}',
        f'unattributed = {measurement["unattributed"]}',
        f'skipped_outside_root = {measurement["skipped_outside_root"]}',
        "",
        "[trees]",
    ]
    for tree, count in measurement["trees"].items():
        lines.append(f"{tree} = {count}")
    for target in measurement["targets"]:
        lines.extend(
            [
                "",
                "[[targets]]",
                f'package = "{target["package"]}"',
                f'target = "{target["target"]}"',
                f'kind = "{target["kind"]}"',
                f'functions = {target["functions"]}',
            ]
        )
    return "\n".join(lines) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", default=str(ROOT), help="repository root to measure")
    parser.add_argument("--format", choices=("json", "toml"), default="json")
    parser.add_argument("--baseline", default="HEAD", help="git rev the measurement is taken at")
    parser.add_argument("--output", help="write the measurement here instead of stdout")
    args = parser.parse_args()
    root = Path(args.root).resolve()
    if not root.is_dir():
        print(f"ERROR: {root} is not a directory", file=sys.stderr)
        return 2
    measurement = measure(root)
    measurement["baseline_sha"] = baseline_sha(root, args.baseline)
    rendered = render_json(measurement) if args.format == "json" else render_toml(measurement)
    if args.output:
        Path(args.output).write_text(rendered, encoding="utf-8")
    else:
        sys.stdout.write(rendered)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
