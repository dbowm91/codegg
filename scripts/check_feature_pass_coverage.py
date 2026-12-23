#!/usr/bin/env python3
"""Keep the bounded feature pass aligned with the Rust test map and verify.sh."""
from __future__ import annotations

import argparse
import sys
from pathlib import Path
from typing import Any, Iterable

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import test_feature_gates as gates  # noqa: E402
import test_feature_pass_filter as feature_filter  # noqa: E402

FAMILY_TARGETS = ("lsp_test_support", "server_feature")


class CoverageError(RuntimeError):
    """The feature-pass selector or its verify.sh wiring is incomplete."""


def parse_expression(expression: str) -> list[str]:
    """Parse the deliberately small exact-test union emitted by the renderer."""
    if not expression or expression.strip() != expression or "\n" in expression:
        raise CoverageError("feature-pass selector is empty or contains unexpected whitespace")
    names: list[str] = []
    for term in expression.split(" | "):
        prefix, suffix = "test(=", ")"
        if not term.startswith(prefix) or not term.endswith(suffix):
            raise CoverageError(f"unsupported selector term: {term!r}")
        name = term[len(prefix) : -len(suffix)]
        if not name or "(" in name or ")" in name or " | " in name:
            raise CoverageError(f"invalid exact-test selector name: {name!r}")
        names.append(name)
    if len(names) != len(set(names)):
        raise CoverageError("feature-pass selector contains duplicate exact-test entries")
    return names


def validate_selection(mapping: dict[str, Any], selected: Iterable[str]) -> None:
    """Require every gated test, while allowing only map-classified near-gated extras."""
    by_name = {item["test_name"]: item["class"] for item in mapping["functions"]}
    if len(by_name) != len(mapping["functions"]):
        raise CoverageError("feature-gate map contains duplicate test names")
    required = {name for name, category in by_name.items() if category == "gated"}
    allowed = required | {name for name, category in by_name.items() if category == "near-gated"}
    actual = set(selected)
    missing = sorted(required - actual)
    outside = sorted(actual - allowed)
    if missing:
        raise CoverageError(
            "feature-pass selector omits gated test(s): " + ", ".join(missing[:5])
        )
    if outside:
        raise CoverageError(
            "feature-pass selector includes test(s) outside the gated/near-gated allowance: "
            + ", ".join(outside[:5])
        )


def _feature_pass_section(verify_text: str) -> str:
    run_start = verify_text.find("run_full() {")
    if run_start < 0:
        raise CoverageError("verify.sh has no run_full()")
    run_end = verify_text.find("# ── Scoped tier", run_start)
    if run_end < 0:
        raise CoverageError("verify.sh run_full() has no scoped-tier boundary")
    run_body = verify_text[run_start:run_end]
    section_start = run_body.find("# M002: the feature-enabled pass")
    section_end = run_body.find('echo "==> Full verification passed."', section_start)
    if section_start < 0 or section_end < 0:
        raise CoverageError("run_full() has no bounded feature-pass section")
    return run_body[section_start:section_end]


def validate_wiring(verify_text: str) -> None:
    """Require a generated selector on --lib and both whole, unfiltered families."""
    section = _feature_pass_section(verify_text)
    lines = section.splitlines()
    assignment_index = next(
        (
            index
            for index, line in enumerate(lines)
            if "feature_pass_selector=" in line
            and "$REPO_ROOT/scripts/test_feature_pass_filter.py" in line
            and "--format nextest-expr" in line
        ),
        None,
    )
    if assignment_index is None:
        raise CoverageError("run_full() does not generate the feature-pass selector")
    print_index = next(
        (
            index
            for index, line in enumerate(lines)
            if "Feature-pass library selector:" in line and "$feature_pass_selector" in line
        ),
        None,
    )
    if print_index is None or print_index <= assignment_index:
        raise CoverageError("run_full() does not print the generated library selector")

    commands = [
        (index, line)
        for index, line in enumerate(lines)
        if "cargo nextest run -p codegg" in line and not line.lstrip().startswith("echo ")
    ]
    if len(commands) != 2:
        raise CoverageError(
            "run_full() feature pass must have exactly two nextest invocations "
            "(filtered library and unfiltered families)"
        )
    library = [(index, line) for index, line in commands if "--lib" in line]
    family = [(index, line) for index, line in commands if "--test" in line]
    if len(library) != 1 or len(family) != 1:
        raise CoverageError("feature pass must separate its --lib and integration-family invocations")
    library_index, library_line = library[0]
    family_index, family_line = family[0]
    expected_common = (
        "-p codegg",
        "--locked",
        "--features server,plugins,lsp-test-support",
        "--profile subset",
    )
    for index, command in commands:
        missing = [argument for argument in expected_common if argument not in command]
        if missing:
            raise CoverageError("feature-pass invocation lacks required option(s): " + ", ".join(missing))
    if '--filterset "$feature_pass_selector"' not in library_line:
        raise CoverageError("the generated selector is not applied to the --lib invocation")
    if "--test" in library_line:
        raise CoverageError("integration families must not be part of the filtered --lib invocation")
    if library_index <= print_index:
        raise CoverageError("the selector must be printed before the filtered library invocation")
    for target in FAMILY_TARGETS:
        if f"--test {target}" not in family_line:
            raise CoverageError(f"the unfiltered family invocation omits --test {target}")
    if "--lib" in family_line:
        raise CoverageError("the whole integration families must use their separate invocation")
    if any(option in family_line for option in ("--filterset", "-E ", "--filter ")):
        raise CoverageError("the integration-family invocation must remain unfiltered")
    if family_index <= library_index:
        raise CoverageError("the whole-family invocation must follow the filtered library invocation")


def _expect_rejection(action: Any, description: str) -> None:
    try:
        action()
    except CoverageError:
        return
    raise AssertionError(f"coverage self-test failed to reject {description}")


def _drop_family_leg(verify_text: str, target: str) -> str:
    section = _feature_pass_section(verify_text)
    lines = verify_text.splitlines()
    for index, line in enumerate(lines):
        if (
            "cargo nextest run -p codegg" in line
            and not line.lstrip().startswith("echo ")
            and f"--test {target}" in line
        ):
            lines[index] = line.replace(f"--test {target}", "", 1)
            return "\n".join(lines) + "\n"
    raise AssertionError(f"self-test could not find family leg {target}")


def _self_test(mapping: dict[str, Any], expression: str, verify_text: str) -> None:
    names = parse_expression(expression)
    validate_selection(mapping, names)
    validate_wiring(verify_text)

    gated = sorted(
        item["test_name"] for item in mapping["functions"] if item["class"] == "gated"
    )
    if not gated:
        raise AssertionError("self-test requires at least one gated test")
    omitted = set(names)
    omitted.remove(gated[0])
    _expect_rejection(
        lambda: validate_selection(mapping, omitted), "an omitted gated function"
    )

    ungated = next(
        (item["test_name"] for item in mapping["functions"] if item["class"] == "ungated"),
        "not_a_mapped_test",
    )
    outside = names + [ungated]
    _expect_rejection(
        lambda: validate_selection(mapping, outside),
        "a selector entry outside the near-gated allowance",
    )

    mutated_verify = _drop_family_leg(verify_text, FAMILY_TARGETS[-1])
    _expect_rejection(lambda: validate_wiring(mutated_verify), "a dropped family leg")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args(argv)
    try:
        mapping = gates.build_map(args.root)
        expression = feature_filter.render_expression(mapping)
        verify_path = args.root / "scripts" / "verify.sh"
        verify_text = verify_path.read_text(encoding="utf-8")
        names = parse_expression(expression)
        validate_selection(mapping, names)
        validate_wiring(verify_text)
        if args.self_test:
            _self_test(mapping, expression, verify_text)
            print("check_feature_pass_coverage --self-test: rejection fixtures pass")
        else:
            gated = mapping["counts"]["gated"]
            near = mapping["counts"]["near-gated"]
            print(
                "feature-pass coverage: "
                f"{gated} gated required; {near} near-gated allowance; "
                f"selector renders {len(names)} exact library tests; "
                f"families={','.join(FAMILY_TARGETS)}"
            )
        return 0
    except (OSError, ValueError, CoverageError, AssertionError) as error:
        print(f"check_feature_pass_coverage: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
