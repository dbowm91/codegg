#!/usr/bin/env python3
"""Guard the C001 delta-write boundary for configuration persistence.

Production callers use the delta writer rather than Config::save*, and a
single function may not load a merged Config and write it back. Rust source
is read and structurally split through rust_test_scan; matching runs only on
its comment/literal-masked code.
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

CONFIG_WRITE_MODULE = "crates/codegg-config/src/config_write.rs"
SAVE_CALL_RE = re.compile(r"\bConfig\s*::\s*(?P<method>save|save_global|save_to)\s*\(")
METHOD_CALL_RE = re.compile(
    r"\b(?P<receiver>[A-Za-z_]\w*)\s*\.\s*"
    r"(?P<method>save|save_global|save_to)\b\s*\("
)
LOAD_CALL_RE = re.compile(r"\bConfig\s*::\s*(?P<method>load|load_or_default)\s*\(")
CONFIG_TYPED_BINDING_RE = re.compile(
    r"\b(?P<name>[A-Za-z_]\w*)\s*:\s*"
    r"(?:(?:&\s*(?:'[A-Za-z_]\w*\s*)?(?:mut\s*)?))?"
    r"(?:[A-Za-z_]\w*::)*Config\b"
)
CONFIG_CONSTRUCTED_BINDING_RE = re.compile(
    r"\blet\s+(?:mut\s+)?(?P<name>[A-Za-z_]\w*)\s*=\s*"
    r"(?:[A-Za-z_]\w*::)*Config\s*::\s*(?:load|load_or_default|default)\s*\("
)
ALIAS_BINDING_RE = re.compile(
    r"\blet\s+(?:mut\s+)?(?P<name>[A-Za-z_]\w*)\s*=\s*(?P<source>[A-Za-z_]\w*)\b"
)


def _production_code(source: rust_test_scan.SourceFile) -> str:
    """Remove test-only modules and attributed test functions before analysis."""
    text = rust_test_scan.production_view(source.text, source.scan)
    tests = rust_test_scan.find_test_functions(text, source.path, source.rel, source.tree)
    if not tests:
        return text
    chars = list(text)
    for test in tests:
        for index in range(test.item_start, min(test.body_end + 1, len(chars))):
            if chars[index] != "\n":
                chars[index] = " "
    return "".join(chars)


def _config_bindings(signature: str, body: str) -> set[str]:
    """Names known to hold Config values from a type or Config constructor."""
    bindings = {
        match.group("name")
        for match in CONFIG_TYPED_BINDING_RE.finditer(signature + "\n" + body)
    }
    bindings.update(
        match.group("name") for match in CONFIG_CONSTRUCTED_BINDING_RE.finditer(body)
    )
    # Follow simple local aliases without pretending to resolve arbitrary expressions.
    changed = True
    while changed:
        changed = False
        for match in ALIAS_BINDING_RE.finditer(body):
            if match.group("source") in bindings and match.group("name") not in bindings:
                bindings.add(match.group("name"))
                changed = True
    return bindings


def _save_calls(code: str, bindings: set[str]) -> set[str]:
    """Return Config save symbols called in this function body."""
    methods = {match.group("method") for match in SAVE_CALL_RE.finditer(code)}
    methods.update(
        match.group("method")
        for match in METHOD_CALL_RE.finditer(code)
        if match.group("receiver") in bindings
    )
    return methods


def detect_problems(root: Path = ROOT) -> list[str]:
    """Find production Config save callers and merged-load/write functions."""
    problems: list[str] = []
    for source in rust_test_scan.iter_source_files(root):
        if "tests" in Path(source.rel).parts:
            continue
        production = _production_code(source)
        for function in rust_test_scan.find_functions(
            production, source.path, source.rel, source.tree
        ):
            body = rust_test_scan.scan_source(function.body_text).code()
            body_start = function.body_end - len(function.body_text) + 1
            signature = rust_test_scan.scan_source(
                production[function.item_start:body_start]
            ).code()
            bindings = _config_bindings(signature, body)
            saves = _save_calls(body, bindings)
            if source.rel != CONFIG_WRITE_MODULE:
                for method in sorted(saves):
                    problems.append(
                        f"{source.rel}:{function.line}: function '{function.name}' "
                        f"calls Config::{method} outside {CONFIG_WRITE_MODULE}"
                    )
            loads = {match.group("method") for match in LOAD_CALL_RE.finditer(body)}
            if loads and saves:
                load = sorted(loads)[0]
                for method in sorted(saves):
                    problems.append(
                        f"{source.rel}:{function.line}: function '{function.name}' "
                        f"calls Config::{load} and Config::{method} in one production function"
                    )
    return problems


def _write_fixture(root: Path, rel: str, text: str) -> None:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def run_self_test() -> int:
    failures: list[str] = []

    def check(name: str, condition: bool, detail: str = "") -> None:
        if condition:
            print(f"  ok: {name}")
        else:
            print(f"  FAIL: {name}{': ' + detail if detail else ''}")
            failures.append(name)

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        _write_fixture(
            root,
            "crates/example/src/lib.rs",
            "fn external_writer(config: &Config) { config.save_global().unwrap(); }\n",
        )
        problems = detect_problems(root)
        check(
            "external save_global caller rejected",
            any("lib.rs" in item and "external_writer" in item and "Config::save_global" in item for item in problems),
            str(problems),
        )

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        _write_fixture(
            root,
            "crates/example/src/lib.rs",
            "fn load_then_save() {\n"
            "    let config = Config::load_or_default();\n"
            "    config.save().unwrap();\n"
            "}\n",
        )
        problems = detect_problems(root)
        check(
            "Config load and save in one function rejected",
            any(
                "lib.rs" in item
                and "load_then_save" in item
                and "Config::load_or_default" in item
                and "Config::save" in item
                for item in problems
            ),
            str(problems),
        )

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        _write_fixture(
            root,
            "crates/example/src/lib.rs",
            "fn read_config() { let config = Config::load_or_default(); let _ = config; }\n"
            "#[cfg(test)]\nmod tests {\n"
            "    fn test_only_writer(config: &Config) { config.save_global(); }\n"
            "}\n",
        )
        _write_fixture(
            root,
            "crates/example/tests/integration.rs",
            "fn integration_writer(config: &Config) { config.save_global(); }\n",
        )
        problems = detect_problems(root)
        check("clean production fixture accepted; test code excluded", not problems, str(problems))

    if failures:
        print(f"check_config_write_authority --self-test: {len(failures)} failing")
        return 1
    print("check_config_write_authority --self-test: all checks pass")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true", help="prove the guard rejects both violations")
    args = parser.parse_args()

    if args.self_test:
        print("check_config_write_authority --self-test")
        return run_self_test()

    try:
        problems = detect_problems()
    except OSError as error:
        print(f"check_config_write_authority: source scan failed: {error}")
        return 1
    if problems:
        print("check_config_write_authority check failed:")
        for problem in problems:
            print(f"  - {problem}")
        print(f"check_config_write_authority: {len(problems)} violation(s)")
        return 1
    print("check_config_write_authority: all checks pass")
    return 0


if __name__ == "__main__":
    sys.exit(main())
