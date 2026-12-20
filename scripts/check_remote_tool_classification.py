#!/usr/bin/env python3
"""Static lint: per-tool remote classification guard.

The contract
------------
ADR-0072 D8 gives every tool name exactly one remote class:

- forwarded: executes on the node registry without a process surface;
- forwarded_process: executes as a process on the node (shell/verify);
- coordinator_only: stays on the coordinator for a remote session;
- per_target: needs a target-specific service (remote Git/LSP, R006);
- must_refuse: refused on a remote workspace.

The Tool trait declares remote_class() as a REQUIRED method with no default,
so a new tool that omits it fails to compile. This guard independently proves
the same invariant against production source through the Rust-aware scanner:
every impl Tool block in src/** must declare fn remote_class, its body must
return one of the five valid classes or delegate through a recorded wrapper
form, and the trait declaration must stay required (no default body).

Delegating forms are recorded here rather than inferred: the boxed-tool
forwarder delegates to self.as_ref(), the unrooted-tool wrapper delegates to
self.inner, and the proxy/refusal stubs read their stored self.remote_class
field.

Rust is read through scripts/rust_test_scan.py, never with a bare regex: the
scanner keeps comments and literals opaque and blanks cfg(test) items with a
length-preserving mask, so offsets and line numbers are the original's.

Run:
  python3 scripts/check_remote_tool_classification.py
  python3 scripts/check_remote_tool_classification.py --self-test

Exit code 0 on success, 1 on failure.
"""

from __future__ import annotations

import re
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import rust_test_scan as rts  # noqa: E402

REPO_ROOT = rts.REPO_ROOT

VALID_CLASSES = (
    "Forwarded",
    "ForwardedProcess",
    "CoordinatorOnly",
    "PerTarget",
    "MustRefuse",
)

LITERAL_RE = re.compile(
    r"^(?:[A-Za-z0-9_]+::)*RemoteToolClass::(" + "|".join(VALID_CLASSES) + r")$"
)

# Recorded delegating forms. Each one forwards the classification of the
# wrapped tool; none of them is a new classification.
DELEGATING_FORMS = {
    "self.remote_class",
    "self.inner.remote_class()",
    "self.as_ref().remote_class()",
}

IMPL_RE = re.compile(r"\bimpl\s+(?:[A-Za-z0-9_]+::)*Tool\s+for\s+([^{]+?)\s*\{")
REMOTE_CLASS_FN_RE = re.compile(
    r"\bfn\s+remote_class\s*\(\s*&self\s*\)\s*->\s*"
    r"(?:[A-Za-z0-9_]+::)*RemoteToolClass\s*\{"
)
REQUIRED_METHOD_RE = re.compile(
    r"\bfn\s+remote_class\s*\(\s*&self\s*\)\s*->\s*"
    r"(?:[A-Za-z0-9_]+::)*RemoteToolClass\s*;"
)
TRAIT_RE = re.compile(r"\btrait\s+Tool\b[^{]*\{")


def _block_end(mask: str, open_index: int) -> int:
    depth = 0
    for index in range(open_index, len(mask)):
        char = mask[index]
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                return index
    return -1


def _line_at(mask: str, offset: int) -> int:
    return mask.count("\n", 0, offset) + 1


def tool_impl_findings(text: str, rel: str) -> list[str]:
    """Find remote-class violations in every impl Tool block of one file."""
    scan = rts.scan_source(text)
    production = rts.production_mask(text, scan)
    structural = rts.scan_source(production).mask()
    findings: list[str] = []
    for match in IMPL_RE.finditer(structural):
        open_index = match.end() - 1
        end = _block_end(structural, open_index)
        if end == -1:
            continue
        type_name = " ".join(match.group(1).split())
        line = _line_at(structural, match.start())
        body = structural[open_index + 1 : end]
        fn_match = REMOTE_CLASS_FN_RE.search(body)
        if fn_match is None:
            findings.append(
                f"{rel}:{line}: impl Tool for {type_name} does not declare"
                " fn remote_class(); every tool must name exactly one"
                " ADR-0072 D8 remote class"
            )
            continue
        fn_open = open_index + 1 + fn_match.end() - 1
        fn_end = _block_end(structural, fn_open)
        if fn_end == -1:
            findings.append(
                f"{rel}:{line}: impl Tool for {type_name} has an unclosed"
                " remote_class() body"
            )
            continue
        expression = " ".join(structural[fn_open + 1 : fn_end].split())
        expression = expression.rstrip(";").strip()
        if LITERAL_RE.match(expression) or expression in DELEGATING_FORMS:
            continue
        findings.append(
            f"{rel}:{line}: impl Tool for {type_name} has an invalid remote"
            f" class expression '{expression}'; expected one of"
            f" {', '.join(VALID_CLASSES)} or a recorded delegating form"
        )
    return findings


def trait_requirement_findings(text: str, rel: str) -> list[str]:
    """The Tool trait must keep remote_class as a required method."""
    scan = rts.scan_source(text)
    production = rts.production_mask(text, scan)
    structural = rts.scan_source(production).mask()
    match = TRAIT_RE.search(structural)
    if match is None:
        return [f"{rel}: Tool trait declaration not found"]
    open_index = match.end() - 1
    end = _block_end(structural, open_index)
    if end == -1:
        return [f"{rel}: Tool trait block is unclosed"]
    body = structural[open_index + 1 : end]
    if REQUIRED_METHOD_RE.search(body) is None:
        line = _line_at(structural, match.start())
        return [
            f"{rel}:{line}: Tool trait must declare a required"
            " fn remote_class(&self) -> RemoteToolClass; with no default body"
        ]
    return []


def find_violations(root: Path = REPO_ROOT) -> list[str]:
    findings: list[str] = []
    for source in rts.iter_source_files(root):
        if source.tree != "src":
            continue
        findings.extend(tool_impl_findings(source.text, source.rel))
        if source.rel == "src/tool/mod.rs":
            findings.extend(trait_requirement_findings(source.text, source.rel))
    return findings


def _write_fixture(root: Path, files: dict[str, str]) -> None:
    for rel, text in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")


TRAIT_FIXTURE = (
    "pub trait Tool: Send + Sync {\n"
    "    fn remote_class(&self) -> RemoteToolClass;\n"
    "}\n"
)

COMPLIANT_IMPL = (
    "pub struct Demo;\n"
    "#[async_trait]\n"
    "impl Tool for Demo {\n"
    "    fn remote_class(&self) -> crate::tool::RemoteToolClass {\n"
    "        crate::tool::RemoteToolClass::Forwarded\n"
    "    }\n"
    "}\n"
)

UNCLASSIFIED_IMPL = (
    "pub struct Unclassified;\n"
    "#[async_trait]\n"
    "impl Tool for Unclassified {\n"
    "    fn name(&self) -> &str {\n"
    "        \"unclassified\"\n"
    "    }\n"
    "}\n"
)

INVALID_CLASS_IMPL = (
    "pub struct Tunnel;\n"
    "#[async_trait]\n"
    "impl Tool for Tunnel {\n"
    "    fn remote_class(&self) -> crate::tool::RemoteToolClass {\n"
    "        crate::tool::RemoteToolClass::Tunneled\n"
    "    }\n"
    "}\n"
)

DELEGATING_IMPL = (
    "pub struct Wrapper;\n"
    "#[async_trait]\n"
    "impl Tool for Wrapper {\n"
    "    fn remote_class(&self) -> crate::tool::RemoteToolClass {\n"
    "        self.inner.remote_class()\n"
    "    }\n"
    "}\n"
)

TEST_ONLY_UNCLASSIFIED = (
    "#[cfg(test)]\n"
    "mod tests {\n"
    "    struct MockTool;\n"
    "    #[async_trait]\n"
    "    impl Tool for MockTool {\n"
    "        fn name(&self) -> &str {\n"
    "            \"mock\"\n"
    "        }\n"
    "    }\n"
    "}\n"
)


def _self_test() -> int:
    """Prove the guard rejects genuine violations and accepts compliant code."""
    print("check_remote_tool_classification --self-test")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        _write_fixture(
            root,
            {
                "src/tool/mod.rs": TRAIT_FIXTURE,
                "src/tool/demo.rs": COMPLIANT_IMPL + DELEGATING_IMPL,
                "src/tool/cfg_test_only.rs": TEST_ONLY_UNCLASSIFIED,
            },
        )
        if find_violations(root):
            print(
                "  FAIL: self-test rejected a compliant tree. The guard is broken."
            )
            return 1
        print("  ok: compliant tree accepted (declared, delegating, cfg(test))")

        _write_fixture(root, {"src/tool/demo.rs": UNCLASSIFIED_IMPL})
        violations = find_violations(root)
        if not any(
            "src/tool/demo.rs" in message and "Unclassified" in message
            for message in violations
        ):
            print(
                "  FAIL: an unclassified impl Tool passed the guard: "
                f"{violations}"
            )
            return 1
        print("  ok: injected unclassified tool rejected")

        _write_fixture(root, {"src/tool/demo.rs": INVALID_CLASS_IMPL})
        violations = find_violations(root)
        if not any(
            "src/tool/demo.rs" in message and "Tunneled" in message
            for message in violations
        ):
            print(
                "  FAIL: an invalid remote class passed the guard: "
                f"{violations}"
            )
            return 1
        print("  ok: injected unknown remote class rejected")

        _write_fixture(root, {"src/tool/demo.rs": COMPLIANT_IMPL})
        _write_fixture(
            root,
            {
                "src/tool/mod.rs": (
                    "pub trait Tool: Send + Sync {\n"
                    "    fn remote_class(&self) -> RemoteToolClass {\n"
                    "        RemoteToolClass::CoordinatorOnly\n"
                    "    }\n"
                    "}\n"
                )
            },
        )
        violations = find_violations(root)
        if not any("src/tool/mod.rs" in message for message in violations):
            print(
                "  FAIL: a default remote_class trait body passed the guard: "
                f"{violations}"
            )
            return 1
        print("  ok: injected default trait body rejected")

    if find_violations(REPO_ROOT):
        print("  FAIL: self-test passed but the real tree has violations")
        return 1
    print("  ok: unmodified tree still passes")
    return 0


def main(argv: list[str]) -> int:
    if "--self-test" in argv:
        return _self_test()
    findings = find_violations(REPO_ROOT)
    if findings:
        print(f"FAIL: {len(findings)} remote tool classification finding(s)")
        for finding in findings:
            print(f"  {finding}")
        return 1
    print("OK: every production Tool declares one ADR-0072 D8 remote class.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
