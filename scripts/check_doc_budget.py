#!/usr/bin/env python3
"""Guard: AGENTS.md fits the runtime's project-instruction budget, and the
Skills index is inside the part that survives.

WHY
    The runtime hands an agent at most 32768 bytes of project instructions.
    It does not warn: the text past that offset is simply not there, and the
    cut lands wherever it lands, usually mid-sentence. A file that grows past
    the budget therefore loses its own tail, and the tail is where the
    Skills index lives. A reader is told to consult an index that no agent
    was given.

    Nothing else notices. The file is valid Markdown at any size, and the
    skills guard only requires that a skill appear in the index -- it cannot
    see that the index was truncated away.

WHAT THIS GUARD CHECKS
    budgets.agents_md_bytes   AGENTS.md is at most the budget.
    index.offset              the Skills index heading starts before the
                              byte at which the runtime stops reading.
    index.complete            every .opencode/skills/<name>/SKILL.md has a
                              row naming it inside that section.

    The completeness check is the one that fails silently today: a skill can
    be added, the index row forgotten, and every other guard stays green.

WHAT THIS GUARD DOES NOT DO
    It does not judge the prose, require a section, or check the order of
    anything except the index. Compression is a judgement; this guard only
    keeps the file loadable and its index true.

USAGE
    python3 scripts/check_doc_budget.py
    python3 scripts/check_doc_budget.py --budget 32768
    python3 scripts/check_doc_budget.py --self-test
"""

from __future__ import annotations

import argparse
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
AGENTS = "AGENTS.md"
SKILLS = Path(".opencode/skills")
INDEX_HEADING = "### Skills index"
DEFAULT_BUDGET = 32768


def skills(root: Path) -> list[str]:
    base = root / SKILLS
    if not base.is_dir():
        return []
    return sorted(
        path.parent.name for path in base.glob("*/SKILL.md") if path.is_file()
    )


def index_section(text: str) -> tuple[int, str]:
    """The Skills index heading offset and the section's text."""
    offset = text.find(INDEX_HEADING)
    if offset < 0:
        return -1, ""
    tail = text[offset:]
    end = len(tail)
    for marker in ("\n## ", "\n### "):
        position = tail.find(marker, len(INDEX_HEADING))
        if 0 <= position < end:
            end = position
    return offset, tail[:end]


def measure(root: Path, budget: int) -> dict:
    path = root / AGENTS
    if not path.is_file():
        return {
            "missing": True,
            "bytes": 0,
            "budget": budget,
            "index_offset": -1,
            "skills": skills(root),
            "missing_rows": [],
        }
    data = path.read_bytes()
    text = data.decode("utf-8", "replace")
    offset, section = index_section(text)
    present = {name for name in skills(root) if ("`" + name + "`") in section}
    return {
        "missing": False,
        "bytes": len(data),
        "budget": budget,
        "index_offset": offset,
        "skills": skills(root),
        "missing_rows": sorted(set(skills(root)) - present),
    }


def violations(facts: dict) -> list[str]:
    out: list[str] = []
    if facts["missing"]:
        out.append(f"{AGENTS} is missing")
        return out
    if facts["bytes"] > facts["budget"]:
        out.append(
            f"{facts['bytes']} bytes is over the {facts['budget']}-byte budget: "
            f"{facts['bytes'] - facts['budget']} bytes are never handed to an agent"
        )
    limit = min(facts["budget"], facts["bytes"])
    if facts["index_offset"] < 0:
        out.append(f"the {INDEX_HEADING} section is missing")
    elif facts["index_offset"] >= limit:
        out.append(
            f"the Skills index starts at byte {facts['index_offset']}, past the "
            f"byte the runtime stops reading at ({limit})"
        )
    for name in facts["missing_rows"]:
        out.append(f"the Skills index has no row for the skill {name!r}")
    return out


def report(facts: dict) -> None:
    print("AGENTS.md budget")
    print(f"  bytes            {facts['bytes']}")
    print(f"  budget           {facts['budget']}")
    print(f"  headroom         {facts['budget'] - facts['bytes']}")
    print(f"  index offset     {facts['index_offset']}")
    print(
        f"  skills indexed   "
        f"{len(facts['skills']) - len(facts['missing_rows'])}/{len(facts['skills'])}"
    )


def _write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def _self_test() -> int:
    failures: list[str] = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        _write(root / ".opencode/skills/alpha/SKILL.md", "---\nname: alpha\n---\n")
        _write(root / ".opencode/skills/beta/SKILL.md", "---\nname: beta\n---\n")

        body = (
            "# AGENTS.md\n"
            "\n"
            "## Quick start\n"
            "text\n"
            "\n"
            "### Skills index\n"
            "\n"
            "| Skill | Read with it |\n"
            "|---|---|\n"
            "| `alpha` | `architecture/alpha.md` |\n"
            "| `beta` | `architecture/beta.md` |\n"
        )
        _write(root / AGENTS, body)
        facts = measure(root, 32768)
        if violations(facts):
            failures.append(f"a fitting file was rejected: {violations(facts)}")

        # An exact-budget file is accepted.
        exact = body + "x" * (32768 - len(body))
        _write(root / AGENTS, exact)
        facts = measure(root, 32768)
        if facts["bytes"] != 32768:
            failures.append(f"the fixture is {facts['bytes']} bytes, expected 32768")
        if violations(facts):
            failures.append(f"an exact-budget file was rejected: {violations(facts)}")

        # One byte over is rejected.
        _write(root / AGENTS, exact + "x")
        if not any("over the" in item for item in violations(measure(root, 32768))):
            failures.append("an oversized file was accepted")

        # A skill with no index row is rejected.
        _write(root / AGENTS, body)
        _write(root / ".opencode/skills/gamma/SKILL.md", "---\nname: gamma\n---\n")
        if not any("gamma" in item for item in violations(measure(root, 32768))):
            failures.append("a skill missing from the index was accepted")

        # An index past the cut is rejected: filler pushes the heading past a
        # small budget, the way a growing file pushes it past 32768.
        _write(
            root / AGENTS,
            "# AGENTS.md\n\n## Quick start\n" + ("filler " * 50) + "\n" + body,
        )
        if not any("stops reading" in item for item in violations(measure(root, 200))):
            failures.append("an index past the cut was accepted")

        # A missing index section is rejected.
        _write(root / AGENTS, "# AGENTS.md\n\ntext\n")
        if not any("is missing" in item for item in violations(measure(root, 32768))):
            failures.append("a missing index section was accepted")

    if failures:
        for failure in failures:
            print(f"FAIL {failure}")
        return 1
    print("self-test: fitting, exact-budget, oversized, missing-row, index-past-cut")
    print("self-test: and missing-section cases all behave as specified")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Check that AGENTS.md fits the runtime budget and its Skills index is complete."
    )
    parser.add_argument("--budget", type=int, default=DEFAULT_BUDGET)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    if args.self_test:
        return _self_test()
    facts = measure(ROOT, args.budget)
    if args.json:
        import json

        print(json.dumps(facts, indent=2, sort_keys=True))
    else:
        report(facts)
    failures = violations(facts)
    if failures:
        print("")
        for failure in failures:
            print(f"FAIL {failure}")
        return 1
    print("")
    print("OK: the file fits and every skill has a row inside it")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
