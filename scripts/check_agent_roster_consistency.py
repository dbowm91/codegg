#!/usr/bin/env python3
"""Keep builtin agent declarations aligned with ADR-0068 and ADR-0069."""

from __future__ import annotations

import argparse
import re
import sys
import tomllib
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
ADR_PATH = REPO_ROOT / "plans" / "adrs" / "ADR-0068-agent-roster-axes-are-declared-and-enforced.md"
AGENT_DIR = REPO_ROOT / "assets" / "agents"
PROMPT_PATH = REPO_ROOT / "src" / "agent" / "prompt.rs"
AXES = ("selectable", "subagent", "default")
# Builtins added by an accepted ADR after ADR-0068's target table. Each row
# states the same three axes and is checked by the same compare_rosters rules.
POST_ADR_TARGETS = {
    "commit": {"selectable": False, "subagent": False, "default": False},
}
CAPABILITIES = ("read", "verify", "full")
# Tools the `verify` class supplies. A builtin that declares `verify` must not deny
# them, or the explicit deny wins over the class and the agent cannot execute.
VERIFY_EXECUTION_TOOLS = ("bash", "test")
# Writers a `verify` agent must deny explicitly: I4 relies on the explicit deny, not
# on the class default.
WRITER_TOOLS = ("write", "edit", "replace", "apply_patch", "lsp_preview_apply", "commit")
TABLE_ROW = re.compile(
    r"^\|\s*(?P<agents>.*?)\s*\|\s*(?P<selectable>yes|no)"
    r"\s*\|\s*(?P<subagent>yes|no)\s*\|\s*"
    r"(?P<default>\*\*yes\*\*|yes|no)\s*\|$",
    re.IGNORECASE,
)
AGENT_NAME = re.compile(r"\x60([a-z0-9_-]+)\x60")
ARM_LINE = re.compile(r'^\s*((?:"[a-z0-9_]+"(?:\s*\|\s*)?)+)\s*=>')
ARM_NAME = re.compile(r'"([a-z0-9_]+)"')


def parse_target_table(adr_text: str) -> dict[str, dict[str, bool]]:
    targets: dict[str, dict[str, bool]] = {}
    for line in adr_text.splitlines():
        match = TABLE_ROW.match(line.strip())
        if not match:
            continue
        names = AGENT_NAME.findall(match.group("agents"))
        if not names:
            continue
        axes = {axis: match.group(axis).strip("*").lower() == "yes" for axis in AXES}
        for name in names:
            if name in targets:
                raise ValueError(f"duplicate agent '{name}' in ADR target table")
            targets[name] = axes.copy()
    if not targets:
        raise ValueError(f"no roster target table found in {ADR_PATH}")
    return targets


def parse_agent_files(agent_dir: Path) -> dict[str, dict[str, object]]:
    actual: dict[str, dict[str, object]] = {}
    for path in sorted(agent_dir.glob("*.toml")):
        document = tomllib.loads(path.read_text(encoding="utf-8"))
        record = document.get("agent", document)
        name = record.get("name", path.stem)
        if not isinstance(name, str) or not name:
            raise ValueError(f"{path.name}: agent name must be a non-empty string")
        if name in actual:
            raise ValueError(f"duplicate builtin agent name '{name}'")
        permissions = record.get("permissions")
        actual[name] = {
            "axes": {axis: record.get(axis) for axis in AXES},
            "capability": record.get("capability"),
            "role": record.get("role"),
            "permissions": permissions if isinstance(permissions, dict) else {},
        }
    return actual


def parse_prompt_arms(prompt_text: str, function: str) -> set[str]:
    """Collect the quoted match arms of one contract function."""
    start = prompt_text.find(f"fn {function}(")
    if start < 0:
        raise ValueError(f"{function} not found in {PROMPT_PATH}")
    end = prompt_text.find("\n}\n", start)
    body = prompt_text[start : end if end > 0 else len(prompt_text)]
    arms: set[str] = set()
    for line in body.splitlines():
        match = ARM_LINE.match(line)
        if match:
            arms.update(ARM_NAME.findall(match.group(1)))
    if not arms:
        raise ValueError(f"{function} declares no quoted arms")
    return arms


def merge_targets(targets: dict[str, dict[str, bool]]) -> dict[str, dict[str, bool]]:
    merged = {name: axes.copy() for name, axes in targets.items()}
    for name, axes in POST_ADR_TARGETS.items():
        if name in merged:
            raise ValueError(f"duplicate agent '{name}' between ADR table and post-ADR targets")
        merged[name] = axes.copy()
    return merged


def compare_rosters(
    targets: dict[str, dict[str, bool]],
    actual: dict[str, dict[str, object]],
    role_arms: set[str],
    output_arms: set[str],
) -> list[str]:
    findings: list[str] = []
    for name in sorted(targets.keys() - actual.keys()):
        findings.append(f"missing builtin file for ADR agent '{name}'")
    for name in sorted(actual.keys() - targets.keys()):
        findings.append(f"builtin '{name}' is absent from the ADR target table")
    for name in sorted(targets.keys() & actual.keys()):
        axes = actual[name]["axes"]
        for axis in AXES:
            value = axes.get(axis)
            expected = targets[name][axis]
            if type(value) is not bool:
                findings.append(f"{name}.{axis} must be explicitly declared as a boolean")
            elif value != expected:
                findings.append(
                    f"{name}.{axis}={str(value).lower()}, ADR requires {str(expected).lower()}"
                )
    for name in sorted(actual):
        record = actual[name]
        capability = record["capability"]
        if capability not in CAPABILITIES:
            findings.append(
                f"{name}.capability must be declared explicitly as one of {CAPABILITIES}"
            )
        role = record["role"]
        if not isinstance(role, str) or not role:
            findings.append(f"{name}.role must be a non-empty string")
        else:
            if role not in role_arms:
                findings.append(f"{name}.role='{role}' has no role_contract arm")
            if role not in output_arms:
                findings.append(f"{name}.role='{role}' has no subagent_output_contract arm")
        if capability == "verify":
            permissions = record["permissions"]
            for tool in VERIFY_EXECUTION_TOOLS:
                if str(permissions.get(tool, "")).lower() == "deny":
                    findings.append(
                        f"{name} declares capability=verify but denies '{tool}'; the explicit"
                        " deny wins over the class, so it could not execute anything"
                    )
            for tool in WRITER_TOOLS:
                if str(permissions.get(tool, "")).lower() != "deny":
                    findings.append(
                        f"{name} declares capability=verify and must deny writer '{tool}'"
                        " explicitly: the class default is not the control"
                    )
    if sum(1 for axes in targets.values() if axes["default"]) != 1:
        findings.append("ADR target table must declare exactly one default agent")
    if sum(1 for record in actual.values() if record["axes"].get("default") is True) != 1:
        findings.append("builtin files must declare exactly one default agent")
    return findings


def self_test() -> int:
    targets = {
        "build": {"selectable": False, "subagent": False, "default": True},
        "verifier": {"selectable": False, "subagent": True, "default": False},
    }
    writer_denies = {tool: "deny" for tool in WRITER_TOOLS}
    actual = {
        "build": {
            "axes": targets["build"].copy(),
            "capability": "full",
            "role": "executor",
            "permissions": {},
        },
        "verifier": {
            "axes": targets["verifier"].copy(),
            "capability": "verify",
            "role": "semantic_verifier",
            "permissions": dict(writer_denies),
        },
    }
    roles = {"executor", "semantic_verifier"}
    if compare_rosters(targets, actual, roles, roles):
        print("FAIL: matching rosters were rejected")
        print(compare_rosters(targets, actual, roles, roles))
        return 1
    print("ok: matching roster accepted")

    mutated = {name: {**record, "axes": record["axes"].copy()} for name, record in actual.items()}
    mutated["build"]["axes"]["selectable"] = True
    if not any("build.selectable" in f for f in compare_rosters(targets, mutated, roles, roles)):
        print("FAIL: changed selectable axis was not rejected")
        return 1
    print("ok: mismatched builtin axis rejected")

    undeclared = {name: dict(record) for name, record in actual.items()}
    undeclared["build"]["capability"] = None
    if not any("build.capability" in f for f in compare_rosters(targets, undeclared, roles, roles)):
        print("FAIL: undeclared capability was not rejected")
        return 1
    print("ok: undeclared capability rejected")

    orphan_role = {name: dict(record) for name, record in actual.items()}
    orphan_role["build"]["role"] = "unclaimed_role"
    if not any(
        "role_contract arm" in f and "unclaimed_role" in f
        for f in compare_rosters(targets, orphan_role, roles, roles)
    ):
        print("FAIL: role with no contract arm was not rejected")
        return 1
    print("ok: role with no contract arm rejected")

    open_writer = {name: dict(record) for name, record in actual.items()}
    open_perms = dict(open_writer["verifier"]["permissions"])
    open_perms.pop("write")
    open_writer["verifier"] = {**open_writer["verifier"], "permissions": open_perms}
    if not any(
        "must deny writer 'write'" in f
        for f in compare_rosters(targets, open_writer, roles, roles)
    ):
        print("FAIL: verify agent with an open writer was not rejected")
        return 1
    print("ok: verify agent with an open writer rejected")
    print("self-test passed")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()

    try:
        targets = merge_targets(parse_target_table(ADR_PATH.read_text(encoding="utf-8")))
        actual = parse_agent_files(AGENT_DIR)
        prompt_text = PROMPT_PATH.read_text(encoding="utf-8")
        role_arms = parse_prompt_arms(prompt_text, "role_contract")
        output_arms = parse_prompt_arms(prompt_text, "subagent_output_contract")
    except (OSError, tomllib.TOMLDecodeError, ValueError) as error:
        print(f"agent roster consistency guard failed: {error}", file=sys.stderr)
        return 1

    findings = compare_rosters(targets, actual, role_arms, output_arms)
    if findings:
        print("Agent roster differs from ADR-0068/ADR-0069:")
        for finding in findings:
            print(f"  - {finding}")
        return 1
    print(f"agent roster consistency guard passed ({len(actual)} builtins)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
