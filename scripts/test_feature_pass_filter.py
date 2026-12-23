#!/usr/bin/env python3
"""Render the feature-gate map as an exact nextest filterset expression."""
from __future__ import annotations

import argparse
import sys
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_feature_gates as gates  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent


def selected_test_names(mapping: dict[str, Any]) -> list[str]:
    return sorted(function["test_name"] for function in mapping["functions"] if function["class"] in ("gated", "near-gated"))


def render_expression(mapping: dict[str, Any]) -> str:
    names = selected_test_names(mapping)
    if not names:
        raise ValueError("feature-pass selector is empty")
    return " | ".join(f"test(={name})" for name in names)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--format", choices=("nextest-expr",), default="nextest-expr")
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    args = parser.parse_args(argv)
    try:
        mapping = gates.build_map(args.root)
        expression = render_expression(mapping)
        print(expression)
        return 0
    except (OSError, ValueError) as error:
        print(f"test_feature_pass_filter: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
