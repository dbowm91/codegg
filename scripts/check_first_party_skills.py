#!/usr/bin/env python3
"""Check first-party skill metadata, index entries, cited paths, and budget.

WHAT THIS GUARD DOES
    It reads every `.opencode/skills/*/SKILL.md` and enforces six rules:

    S1  metadata - YAML frontmatter whose `name` matches the package
        directory, a nonempty `description`, a unique name, and a row in the
        `AGENTS.md` skills index.
    S2  links - every relative markdown link resolves on disk.
    S3  dead root - every repository path a skill cites must exist. The
        citation is a path, not a line: `crates/codegg-tui/` passes and
        `src/tui/` fails, because the code moved and the citation did not.
    S4  verification cap - a `## Source verification` section may hold at
        most three lines: the heading, a blank, and one dated line.
    S5  byte budget - the skill corpus may not grow past the ceiling recorded
        in `docs/skill-budget.toml`.
    S6  registry - the OpenCode project source stays registered and both
        aliases resolve to the canonical directory.

WHY THE BUDGET IS A RATCHET
    The recorded ceiling is the corpus size at the last bank. It may be
    lowered freely and may not be exceeded, so spending freed bytes requires
    an edit to the manifest in the same change.

WHY THE DEAD-ROOT RULE IS EXACT
    A citation must resolve exactly. A prefix check would accept
    `src/tui/` the moment any `src/` subdirectory existed, which is the
    defect this rule exists to catch. Glob and placeholder tokens are
    skipped because they name no single path.

USAGE
    python3 scripts/check_first_party_skills.py              # check the tree
    python3 scripts/check_first_party_skills.py --self-test   # prove it bites
    python3 scripts/check_first_party_skills.py --bank        # rewrite the manifest

    `--bank` is the only writer of `docs/skill-budget.toml`. Hand-editing
    the ceiling is the one change the ratchet is designed to make visible.
"""

from __future__ import annotations

import argparse
import re
import shutil
import sys
import tempfile
from pathlib import Path

LINK = re.compile(r"\[[^\]]*\]\(([^)]+)\)")
NAME = re.compile(r"(?m)^name:\s*([a-z0-9]+(?:-[a-z0-9]+)*)\s*$")
DESCRIPTION = re.compile(r"(?m)^description:\s*(\S.*)$")
FRONTMATTER = re.compile(r"\A---\s*\n(.*?)\n---\s*(?:\n|$)", re.S)
VERIFICATION_HEADING = "## Source verification"
VERIFICATION_CAP = 3
MANIFEST_REL = "docs/skill-budget.toml"
REQUIRED_GUIDES = {"testing-ci", "tool-execution", "security-hardening", "lsp-ide"}

PATH_PREFIXES = (
    "src/",
    "crates/",
    "tests/",
    "plans/",
    "architecture/",
    "docs/",
    "scripts/",
    "assets/",
    "examples/",
    ".opencode/",
    ".github/",
)
CITED = re.compile(
    r"(?<![\w/.-])(?:" + "|".join(re.escape(p) for p in PATH_PREFIXES) + r")[A-Za-z0-9_./+@-]*"
)
# A token carrying any of these names no single path: a glob, a placeholder,
# or a brace expansion. They are skipped, never resolved.
NOT_A_PATH = set("*?<>{}~$")

# Synthetic paths a skill may cite on purpose, keyed by package and path.
# An entry must name a path the repository deliberately does not hold: an
# output the skill's own process writes, or a fixture. It is not a place to
# park a moved file. Keep it small and keep it justified.
SYNTHETIC_PATHS: set[tuple[str, str]] = {
    # The architecture-review process writes this consolidation; it is an
    # output of the skill, never a checked-in file.
    ("architecture-review", "plans/review_consolidated.md"),
    # Copilot's project skill root is discovered in consumer projects; this
    # repository deliberately does not hold one (the rank table documents it).
    ("skills", ".github/skills/"),
}


def skill_files(root: Path) -> list[Path]:
    return sorted((root / ".opencode/skills").glob("*/SKILL.md"))


def cited_paths(content: str) -> list[str]:
    """Repository paths named by a skill, with any literal line suffix removed."""
    out: list[str] = []
    for match in CITED.finditer(content):
        token = match.group(0).rstrip(".,;:)]")
        token = token.split(":", 1)[0]
        if not token or token in PATH_PREFIXES:
            continue
        if NOT_A_PATH & set(token):
            continue
        # A token the regex stopped in the middle of a wildcard - @scripts/check_@@
        # out of @scripts/check_*.py@@ - is a prefix, not a path.
        tail = content[match.end() : match.end() + 1]
        if tail in ("*", "<", "{"):
            continue
        if token.endswith(("-", "_", "+")):
            continue
        if "NNNN" in token or "..." in token:
            continue
        out.append(token)
    return out


def check_dead_roots(root: Path, skills: list[Path]) -> list[str]:
    """S3 - a cited path must exist exactly as written."""
    errors: list[str] = []
    for guide in skills:
        package = guide.parent.name
        for path in cited_paths(guide.read_text(encoding="utf-8")):
            if (package, path) in SYNTHETIC_PATHS:
                continue
            if not (root / path).exists():
                errors.append(
                    f"{guide}: cites {path!r}, which does not exist. Name the path "
                    f"that holds the symbol, or record it in SYNTHETIC_PATHS"
                )
    return errors


def verification_section(content: str) -> list[str]:
    """S4 - the lines of the trailing verification section, heading included."""
    lines = content.splitlines()
    starts = [i for i, line in enumerate(lines) if line.strip() == VERIFICATION_HEADING]
    if not starts:
        return []
    start = starts[-1]
    end = len(lines)
    for i in range(start + 1, len(lines)):
        if lines[i].startswith("## "):
            end = i
            break
    return lines[start:end]


def check_verification(root: Path, skills: list[Path]) -> list[str]:
    """S4 - the dated line replaces the log; three lines is the whole section."""
    errors: list[str] = []
    for guide in skills:
        section = verification_section(guide.read_text(encoding="utf-8"))
        if len(section) > VERIFICATION_CAP:
            errors.append(
                f"{guide}: the {VERIFICATION_HEADING!r} section is {len(section)} lines, "
                f"over the {VERIFICATION_CAP}-line cap. Keep the heading, a blank, and "
                f"one dated line; the history is in git"
            )
    return errors


def corpus_bytes(skills: list[Path]) -> tuple[int, dict[str, int]]:
    per_skill = {guide.parent.name: len(guide.read_bytes()) for guide in skills}
    return sum(per_skill.values()), per_skill


def read_ceiling(root: Path) -> int | None:
    manifest = root / MANIFEST_REL
    if not manifest.exists():
        return None
    match = re.search(r"(?m)^total_bytes\s*=\s*(\d+)\s*$", manifest.read_text(encoding="utf-8"))
    return int(match.group(1)) if match else None


def check_budget(root: Path, skills: list[Path]) -> list[str]:
    """S5 - the corpus may not grow past the banked ceiling."""
    ceiling = read_ceiling(root)
    if ceiling is None:
        return [f"{MANIFEST_REL} is missing or holds no total_bytes: the corpora cannot be ratcheted"]
    total, _ = corpus_bytes(skills)
    if total > ceiling:
        return [
            f"the skill corpus holds {total} bytes, over the recorded ceiling of "
            f"{ceiling}. Cut the growth, or record the new size with --bank"
        ]
    return []


def validate(root: Path, index: str, *, require_guides: bool = True) -> list[str]:
    """S1, S2 and S6."""
    errors: list[str] = []
    names: set[str] = set()
    for guide in skill_files(root):
        package = guide.parent.name
        content = guide.read_text(encoding="utf-8")
        match = FRONTMATTER.match(content)
        if not match:
            errors.append(f"{guide}: missing YAML frontmatter")
            continue
        name_match = NAME.search(match.group(1))
        if not name_match or name_match.group(1) != package:
            errors.append(f"{guide}: frontmatter name must match package directory")
        if name_match:
            name = name_match.group(1)
            if len(name) > 64:
                errors.append(f"{guide}: package name exceeds 64 characters")
            if name in names:
                errors.append(f"{guide}: duplicate package name {name}")
            names.add(name)
            if f"| `{name}` |" not in index:
                errors.append(f"{guide}: missing AGENTS.md skills index entry")
        if not DESCRIPTION.search(match.group(1)):
            errors.append(f"{guide}: nonempty frontmatter description is required")
        for target in LINK.findall(content):
            target = target.strip().split("#", 1)[0]
            if not target or target.startswith(("http:", "https:", "mailto:", "#")):
                continue
            if not (guide.parent / target).resolve().exists():
                errors.append(f"{guide}: broken relative link {target}")
    if require_guides:
        missing = REQUIRED_GUIDES - names
        if missing:
            errors.append(f"missing required maintenance guides: {', '.join(sorted(missing))}")
    return errors


def check_tree(root: Path, index: str, *, require_guides: bool = True) -> list[str]:
    skills = skill_files(root)
    errors = validate(root, index, require_guides=require_guides)
    errors += check_dead_roots(root, skills)
    errors += check_verification(root, skills)
    errors += check_budget(root, skills)
    return errors


def bank(root: Path, *, quiet: bool = False) -> int:
    """Rewrite the manifest from the measured corpus. The only writer."""
    skills = skill_files(root)
    total, per_skill = corpus_bytes(skills)
    lines = [
        "# docs/skill-budget.toml",
        "#",
        "# The byte budget of the first-party skill corpus (`.opencode/skills/*/SKILL.md`).",
        "#",
        "# Every value here is a CEILING derived from a measurement of the tree:",
        "# `python3 scripts/check_first_party_skills.py --bank` recomputes it. The",
        "# budget is a ratchet, not a snapshot - a reduction may lower the ceiling",
        "# and no ceiling may be exceeded, so spending the bytes a reduction frees",
        "# requires an edit here, in the same diff as the skill that took them.",
        "",
        f"total_bytes = {total}",
        "",
        "# Per-skill sizes, recorded for the audit trail. The guard enforces the",
        "# corpus total; a per-skill row is evidence, not a second ceiling.",
        "[skills]",
    ]
    for name in sorted(per_skill):
        lines.append(f"{name} = {per_skill[name]}")
    (root / MANIFEST_REL).write_text("\n".join(lines) + "\n", encoding="utf-8")
    if not quiet:
        print(f"banked {len(per_skill)} skills: {total} bytes")
    return 0


CLEAN_SKILL = """---
name: probe
description: A synthetic skill the self-test mutates
---

# Probe

The TUI lives in `crates/codegg-tui/` and nowhere else.

## Source verification

Verified 2026-12-03 against d32161e877160c6a23bec09c594b911a6fd8b848; re-verify the symbols this skill names before relying on a line number.
"""


def _fixture(root: Path) -> Path:
    """A minimal skills tree the self-test can mutate one defect at a time."""
    package = root / ".opencode/skills/probe"
    package.mkdir(parents=True)
    guide = package / "SKILL.md"
    guide.write_text(CLEAN_SKILL, encoding="utf-8")
    (root / "crates/codegg-tui/src").mkdir(parents=True)
    (root / "crates/codegg-tui/src/lib.rs").write_text("// probe\n", encoding="utf-8")
    (root / MANIFEST_REL).parent.mkdir(parents=True, exist_ok=True)
    (root / MANIFEST_REL).write_text(
        "total_bytes = %d\n\n[skills]\nprobe = %d\n"
        % (len(guide.read_bytes()), len(guide.read_bytes())),
        encoding="utf-8",
    )
    return guide


def _probe_errors(root: Path, guide: Path) -> list[str]:
    index = "| " + chr(96) + "probe" + chr(96) + " | probe |"
    return check_tree(root, index, require_guides=False)


def self_test(verbose: bool = False) -> None:
    """S3, S4 and S5 must each reject their defect and accept the clean case."""
    def say(message: str) -> None:
        if verbose:
            print(message)

    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary)
        guide = _fixture(root)
        clean = guide.read_text(encoding="utf-8")

        # S1/S2 stay load-bearing: a wrong name and a broken link are rejected.
        guide.write_text(clean.replace("name: probe", "name: wrong"), encoding="utf-8")
        errors = _probe_errors(root, guide)
        if not any("frontmatter name must match" in error for error in errors):
            raise AssertionError(f"S1 did not reject a mismatched name: {errors}")
        guide.write_text(clean.replace("(#", "(#"), encoding="utf-8")
        guide.write_text(
            clean.replace("# Probe", "# Probe\n\n[gone](missing.md)"), encoding="utf-8"
        )
        errors = _probe_errors(root, guide)
        if not any("broken relative link" in error for error in errors):
            raise AssertionError(f"S2 did not reject a broken link: {errors}")
        guide.write_text(clean, encoding="utf-8")
        if _probe_errors(root, guide):
            raise AssertionError(f"the clean fixture must pass: {_probe_errors(root, guide)}")
        say("  accepted the clean fixture")

        # S3 - a dead root is rejected, and the live root is accepted in the
        # same breath, so the rejection is the path and not the check.
        guide.write_text(clean.replace("crates/codegg-tui/", "src/tui/"), encoding="utf-8")
        errors = _probe_errors(root, guide)
        if not any("src/tui/" in error and "does not exist" in error for error in errors):
            raise AssertionError(f"S3 did not reject the dead root src/tui/: {errors}")
        say(f"  rejected the dead root: {errors[0]}")
        if not (root / "crates/codegg-tui").is_dir():
            raise AssertionError("the live root fixture is missing, so the case proves nothing")
        guide.write_text(clean, encoding="utf-8")
        if _probe_errors(root, guide):
            raise AssertionError("S3 rejected the live root crates/codegg-tui/: anti-vacuity failed")

        # S3 exception table: the same dead path passes once it is recorded.
        SYNTHETIC_PATHS.add(("probe", "src/tui/"))
        try:
            guide.write_text(clean.replace("crates/codegg-tui/", "src/tui/"), encoding="utf-8")
            errors = _probe_errors(root, guide)
            if any("src/tui/" in error for error in errors):
                raise AssertionError(f"S3 ignored the recorded exception: {errors}")
            say("  accepted a recorded synthetic path")
        finally:
            SYNTHETIC_PATHS.discard(("probe", "src/tui/"))

        # S4 - a five-line verification section is rejected; three passes.
        guide.write_text(
            clean + "Second pass.\nThird pass.\n", encoding="utf-8"
        )
        errors = _probe_errors(root, guide)
        if not any("over the 3-line cap" in error for error in errors):
            raise AssertionError(f"S4 did not reject a long verification section: {errors}")
        say(f"  rejected a long verification log: {errors[0]}")
        guide.write_text(clean, encoding="utf-8")
        section = verification_section(guide.read_text(encoding="utf-8"))
        if len(section) != 3:
            raise AssertionError(f"the clean verification section is {len(section)} lines, not 3")

        # S5 - growth past the banked ceiling is rejected, and --bank accepts it.
        guide.write_text(
            clean.replace(
                "## Source verification", ("padding line\n" * 40) + "## Source verification"
            ),
            encoding="utf-8",
        )
        errors = _probe_errors(root, guide)
        if not any("over the recorded ceiling" in error for error in errors):
            raise AssertionError(f"S5 did not reject corpus growth: {errors}")
        say(f"  rejected corpus growth: {errors[0]}")
        bank(root, quiet=True)
        if _probe_errors(root, guide):
            raise AssertionError(f"a banked corpus must pass: {_probe_errors(root, guide)}")
        say("  accepted the corpus after --bank")

        # S5 must ratchet down as well as up: a stale ceiling is not an error,
        # but a manifest without one cannot be checked at all.
        (root / MANIFEST_REL).write_text("[skills]\nprobe = 1\n", encoding="utf-8")
        errors = _probe_errors(root, guide)
        if not any("holds no total_bytes" in error for error in errors):
            raise AssertionError(f"S5 did not reject a manifest with no ceiling: {errors}")
        say("  rejected a manifest with no ceiling")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true", help="prove the guard bites")
    parser.add_argument("--bank", action="store_true", help="rewrite the manifest from the tree")
    args = parser.parse_args()
    repository = Path(__file__).resolve().parent.parent
    if args.self_test:
        self_test(verbose=True)
        print("first-party skill guard self-test passed")
        return 0
    if args.bank:
        return bank(repository)
    index = (repository / "AGENTS.md").read_text(encoding="utf-8")
    errors = check_tree(repository, index)
    source = (repository / "src/skills/registry.rs").read_text(encoding="utf-8")
    if '.join(".opencode").join("skills")' not in source:
        errors.append("src/skills/registry.rs: OpenCode project source is not registered")
    canonical = (repository / ".opencode/skills").resolve()
    for alias in [repository / ".skills", repository / ".agents/skills"]:
        if not alias.exists() or alias.resolve() != canonical:
            errors.append(f"{alias}: expected alias to canonical .opencode/skills directory")
    self_test()
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print("first-party skill metadata, index, link, path, and budget checks passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
