#!/usr/bin/env python3
"""Agent identity literals, and prompt assets that nothing reads.

Two rules, one guard:

1. **No name literal where a property exists.** A production site may not
   compare a string literal against a builtin agent name. A name is not a
   role: `plan.toml` declares `role = "planner"`, and a project-authored agent
   that declares the same role must behave the same under a name of its own.
   The permitted home for a name that is genuinely a name is
   `src/agent/names.rs`.
2. **No unreferenced prompt asset.** Every file under `assets/prompts/` must be
   reached by a `prompt_file` key, by the generator's `{name}.md` convention, or
   by an `include_str!`. An asset nothing reads is a second, divergent copy of
   guidance the model never sees, and it invites a reviewer to trust text that
   is not shipped.

The builtin name set is read from `assets/agents/*.toml`, so adding an agent
does not require editing this guard.

Rust is read through `scripts/rust_test_scan.py`, never with a bare regex: that
scanner keeps literals and comments opaque and gives the `#[cfg(test)]`
production view this rule needs. A regex over Rust misreads lifetimes as
character literals and undercounts test code by 76%.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import rust_test_scan as rts  # noqa: E402

REPO_ROOT = rts.REPO_ROOT
NAMES_MODULE = "src/agent/names.rs"
AGENT_DIR = "assets/agents"
PROMPT_DIR = "assets/prompts"

COMPARISON_BEFORE = re.compile(r"(==|!=|matches!\s*\(|\.unwrap_or(?:_else)?\s*\()\s*$")
# The comparison has to be about an agent, or it is about something else that
# happens to share the word: `install.rs` compares a *path component* to
# "build", which is not an agent name.
AGENT_CUE = re.compile(r"\bagent\b|\.name\s*$")


def builtin_names(root: Path = REPO_ROOT) -> set[str]:
    names: set[str] = set()
    for path in sorted((root / AGENT_DIR).glob("*.toml")):
        names.add(path.stem)
        for line in path.read_text(encoding="utf-8").splitlines():
            match = re.match(r'\s*name\s*=\s*"([^"]+)"', line)
            if match:
                names.add(match.group(1))
    return names


def name_literal_findings(text: str, rel: str, names: set[str]) -> list[str]:
    """Rule 1 over one source text."""
    if rel == NAMES_MODULE:
        return []
    scan = rts.scan_source(text)
    production = rts.production_mask(text, scan)
    findings: list[str] = []
    for literal in scan.literals:
        if literal.content not in names:
            continue
        # A `#[cfg(test)]` region is blanked in the production view, so the
        # literal's own first byte is no longer part of the shipping text.
        blanked = production[literal.start] == " " and text[literal.start] != " "
        if blanked:
            continue
        window = production[max(0, literal.start - 60) : literal.start]
        if not COMPARISON_BEFORE.search(window) or not AGENT_CUE.search(window):
            continue
        line = production.count("\n", 0, literal.start) + 1
        findings.append(
            f"{rel}:{line}: compares the agent name {literal.content!r} instead of the"
            f" property it stands for; use the property, or {NAMES_MODULE}"
        )
    return findings


def prompt_asset_paths(root: Path = REPO_ROOT) -> list[str]:
    base = root / "assets"
    return sorted(
        path.relative_to(base).as_posix()
        for path in (root / PROMPT_DIR).rglob("*")
        if path.is_file()
    )


def _declared_name(path: Path) -> str:
    for line in path.read_text(encoding="utf-8").splitlines():
        match = re.match(r'\s*name\s*=\s*"([^"]+)"', line)
        if match:
            return match.group(1)
    return path.stem


def referenced_asset_paths(root: Path = REPO_ROOT) -> set[str]:
    referenced: set[str] = set()
    for path in (root / "assets").rglob("*.toml"):
        text = path.read_text(encoding="utf-8", errors="ignore")
        for match in re.finditer(r'prompt_file\s*=\s*"([^"]+)"', text):
            referenced.add(match.group(1).strip().lstrip("/"))
    # The generator convention: assets/agents/<name>.toml reads
    # prompts/agents/<name>.md without declaring `prompt_file`.
    for path in sorted((root / AGENT_DIR).glob("*.toml")):
        referenced.add(f"prompts/agents/{_declared_name(path)}.md")
    # `include_str!` paths are relative to the .rs file, so match the tail that
    # survives normalisation (`../../assets/prompts/x.md` -> `prompts/x.md`).
    for tree in ("src", "crates"):
        for source in (root / tree).rglob("*.rs"):
            text = source.read_text(encoding="utf-8", errors="ignore")
            for match in re.finditer(r'include_str!\s*\(\s*"([^"]+)"\s*\)', text):
                value = match.group(1)
                if "assets/" in value:
                    referenced.add(value.split("assets/", 1)[1])
                else:
                    referenced.add("/".join(value.split("/")[-2:]))
    return referenced


def orphan_asset_findings(assets: list[str], referenced: set[str]) -> list[str]:
    return [
        f"assets/{rel}: no `prompt_file`, no generator convention and no"
        f" `include_str!` reaches this file"
        for rel in assets
        if rel not in referenced
    ]


def repo_findings(root: Path = REPO_ROOT) -> list[str]:
    names = builtin_names(root)
    findings: list[str] = []
    for source in rts.iter_source_files(root):
        if source.tree == "tests":
            continue
        findings.extend(name_literal_findings(source.text, source.rel, names))
    findings.extend(
        orphan_asset_findings(prompt_asset_paths(root), referenced_asset_paths(root))
    )
    return findings


def _report(label: str, findings: list[str], failures: list[str]) -> None:
    if findings:
        print(f"FAIL: {label}")
        for finding in findings:
            print(f"  {finding}")
        failures.append(label)
    else:
        print(f"ok: {label}")


def self_test() -> int:
    failures: list[str] = []

    clean = "fn f(agent: &Agent) -> bool { agent.is_planner() }\n"
    _report(
        "a property comparison is accepted",
        name_literal_findings(clean, "src/agent/x.rs", {"plan"}),
        failures,
    )

    literal = 'fn f(agent: &Agent) -> bool { agent.name == "plan" }\n'
    injected = name_literal_findings(literal, "src/agent/x.rs", {"plan"})
    if injected:
        print("ok: an agent-name literal is rejected")
    else:
        print("FAIL: the injected literal produced no finding")
        failures.append("injected literal")

    _report(
        "the names module is the permitted home",
        name_literal_findings(literal, NAMES_MODULE, {"plan"}),
        failures,
    )

    test_only = (
        "#[cfg(test)]\nmod tests {\n    #[test]\n"
        '    fn t() { assert!(agent.name == "plan"); }\n}\n'
    )
    _report(
        "a test-only comparison is not a production site",
        name_literal_findings(test_only, "src/agent/x.rs", {"plan"}),
        failures,
    )

    unrelated = 'fn f(component: &str) -> bool { component == "build" }\n'
    _report(
        "a non-agent comparison sharing the word is not a finding",
        name_literal_findings(unrelated, "src/install.rs", {"build"}),
        failures,
    )

    orphans = orphan_asset_findings(["prompts/contracts/subagent.md"], set())
    if orphans:
        print("ok: an orphaned prompt asset is rejected")
    else:
        print("FAIL: an injected orphaned asset produced no finding")
        failures.append("injected orphaned asset")
    _report(
        "a referenced prompt asset is accepted",
        orphan_asset_findings(
            ["prompts/agents/build.md"], {"prompts/agents/build.md"}
        ),
        failures,
    )

    if failures:
        print(f"self-test FAILED: {len(failures)} case(s)")
        return 1
    print("self-test passed")
    return 0


def main(argv: list[str]) -> int:
    if "--self-test" in argv:
        return self_test()
    if "--validate" in argv:
        print(f"{len(builtin_names())} builtin agent names")
        print(f"{len(prompt_asset_paths())} prompt assets")
        return 0
    findings = repo_findings()
    if findings:
        print(f"FAIL: {len(findings)} agent identity finding(s)")
        for finding in findings:
            print(f"  {finding}")
        return 1
    print("agent identity guard passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))