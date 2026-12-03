#!/usr/bin/env python3
"""Guard: the repository's legibility metrics are reproducible and may only fall.

WHAT THIS GUARD MEASURES
    Seven properties, each recorded in docs/legibility-baseline.toml:

      1  comment_artifact_lines    comment lines citing a milestone id, a
                                   closure or a section symbol
      2  history_narration_lines   comment lines narrating what the code used
                                   to do
      3  dead_code_allows          allow(dead_code) sites in code
      4  dead_widget_bodies        impl Widget for &X render bodies in a
                                   dialog that also implements Component
      5  unwired_guards            scripts/check_* that neither verify.sh nor
                                   CI runs
      6  wired_without_self_test   guards run by both that carry no self-test
      7  agents_md_bytes           AGENTS.md size against the runtime budget

    It also records a coverage floor (rust_files_scanned), so a metric that
    fell because the scan read fewer files is not mistaken for a reduction.

WHY A RATCHET
    Six of the findings behind this tool share a shape: a corpus grew back
    after the line that shrank it closed. The comment budget already answers
    that shape for comment mass; this generalises the pattern instead of
    inventing a second philosophy. A measurement may fall freely and may not
    rise above its recorded ceiling. Banking after a reduction lowers the
    ceilings, so a cleanup keeps what it won; the only way to spend what a
    reduction frees is to bank again, and that edit is visible in review.

WHAT THIS GUARD DOES NOT DO
    It does not judge prose. Metrics 1 and 2 are pattern counts, not quality
    scores: a comment can match a pattern and still be the right comment, and
    a comment can miss every pattern and be noise. The judgement about what a
    comment should say is a reviewer's; this tool only keeps a decided corpus
    from refilling silently.

    It does not scan Rust with a regex. scripts/rust_test_scan.py is the
    shared Rust-aware scanner, because a regex scan misreads lifetimes as
    character literals and undercounts tests/ badly.

USAGE
    python3 scripts/audit_legibility.py              # report (never fails)
    python3 scripts/audit_legibility.py --check      # ratchet
    python3 scripts/audit_legibility.py --json       # report for another tool
    python3 scripts/audit_legibility.py --bank       # rewrite the baseline
    python3 scripts/audit_legibility.py --self-test  # prove it measures
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tempfile
import tomllib
from dataclasses import asdict, dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST_REL = "docs/legibility-baseline.toml"
SOURCE_TREES = ("src", "crates", "tests")
DIALOG_TREE = Path("crates/codegg-tui/src/components/dialogs")
AGENTS_MD = "AGENTS.md"
AGENTS_BUDGET = 32768
SKILLS = Path(".opencode/skills")
REGISTRY = Path("plans/registry.md")

ARTIFACT_PATTERNS = (
    ("milestone", re.compile(r"\b[MCPQW]\d{3}\b")),
    ("closure", re.compile(r"\bclosure\b", re.IGNORECASE)),
    ("section", re.compile("\u00a7")),
)

HISTORY_PATTERN = re.compile(
    r"\b(?:used to|previously|formerly|no longer|the bug|this change"
    r"|regression|had been|was fixed)\b",
    re.IGNORECASE,
)

DEAD_CODE_ALLOW = re.compile(r"#\s*\[\s*allow\s*\(\s*dead_code\s*\)\s*\]")
WIDGET_IMPL = re.compile(
    r"impl\s+(?:[A-Za-z_][A-Za-z0-9_]*\s*::\s*)*Widget\s+for\s+&\s*([A-Za-z_][A-Za-z0-9_]*)"
)
COMPONENT_IMPL = re.compile(
    r"impl\s+(?:[A-Za-z_][A-Za-z0-9_]*\s*::\s*)*Component\s+for\s+&?\s*([A-Za-z_][A-Za-z0-9_]*)"
)
GUARD_CALL = re.compile(r"scripts/check[-_][a-z0-9_.-]+\.(?:py|sh)")
GUARD_FILE = re.compile(r"check[-_][a-z0-9_.-]+\.(?:py|sh)")
SELF_TEST = re.compile(r"self[-_]test", re.IGNORECASE)


@dataclass(frozen=True)
class Spec:
    """What a metric is, how it is gated, and why it exists."""

    key: str
    label: str
    direction: str
    why: str


SPECS = (
    Spec(
        "comment_artifact_lines",
        "comment lines citing a milestone, a closure or a section symbol",
        "max",
        "A comment states the rule the code obeys. A milestone id, a closure "
        "or a section symbol records the change that introduced the rule, "
        "which git already holds.",
    ),
    Spec(
        "history_narration_lines",
        "comment lines narrating what the code used to do",
        "max",
        "A history in a comment describes a tree that no longer exists. The "
        "sentence states the rule; the incident belongs in the architecture "
        "document that owns it.",
    ),
    Spec(
        "dead_code_allows",
        "allow(dead_code) sites in code",
        "max",
        "An item with no caller is deleted, not silenced. The site count is "
        "the size of the suppression surface.",
    ),
    Spec(
        "dead_widget_bodies",
        "impl Widget for &X bodies beside a live Component implementation",
        "max",
        "One behaviour has one implementation. A second render body that no "
        "caller reaches is a duplicate the compiler keeps alive.",
    ),
    Spec(
        "unwired_guards",
        "guards on disk that neither verify.sh nor CI runs",
        "max",
        "A guard that runs only when somebody remembers it protects nothing.",
    ),
    Spec(
        "wired_without_self_test",
        "guards run by both verify.sh and CI that carry no self-test",
        "max",
        "A guard that cannot fail on an injected defect is not evidence.",
    ),
    Spec(
        "agents_md_bytes",
        "AGENTS.md size in bytes",
        "max",
        "The runtime hands an agent at most 32768 bytes of project "
        "instructions; everything past that is lost mid-sentence.",
    ),
    Spec(
        "rust_files_scanned",
        "Rust source files the scan read",
        "min",
        "A metric that fell because the scan read fewer files is not a "
        "reduction. The floor makes a partial scan fail.",
    ),
    Spec(
        "registry_longest_row",
        "characters in the longest plans/registry.md table row",
        "max",
        "The registry is an index, not an archive. A row a reader cannot take "
        "in at a glance has stopped indexing anything, and the narrative it "
        "carried belongs in the document that owns the requirement.",
    ),
)

SECONDARY = (
    Spec(
        "comment_lines",
        "comment lines across src, crates and tests",
        "target",
        "Context for the artifact share. Comment mass is gated by "
        "docs/comment-budget.toml, not here.",
    ),
    Spec(
        "skill_bytes",
        "bytes of SKILL.md across .opencode/skills",
        "target",
        "Recorded, not gated: what an agent needs is a judgement, not a "
        "ceiling.",
    ),
    Spec(
        "tui_skill_lines",
        "lines in .opencode/skills/tui/SKILL.md",
        "target",
        "Recorded, not gated: a skill's context cost is its bytes, which "
        "docs/skill-budget.toml owns. Lines follow the wrap width, and a "
        "narrower wrap is worth more lines than a wider one is worth less.",
    ),
)

SPEC_BY_KEY = {spec.key: spec for spec in SPECS + SECONDARY}


@dataclass
class Metric:
    """One measurement, its recorded values and the reason it is gated."""

    key: str
    label: str
    measured: int
    direction: str
    why: str
    recorded: int | None = None
    ceiling: int | None = None
    detail: str = ""


@dataclass
class Report:
    """Every measurement of one tree."""

    metrics: list[Metric] = field(default_factory=list)
    secondary: list[Metric] = field(default_factory=list)
    errors: list[str] = field(default_factory=list)
    coverage: dict = field(default_factory=dict)


# ---------------------------------------------------------------------------
# Measurement
# ---------------------------------------------------------------------------


def load_scanner():
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import rust_test_scan

    return rust_test_scan


def source_files(root: Path) -> list[Path]:
    """Every Rust source or include file in the three source trees."""
    out: list[Path] = []
    for tree in SOURCE_TREES:
        base = root / tree
        if not base.is_dir():
            continue
        for pattern in ("*.rs", "*.inc"):
            for path in sorted(base.rglob(pattern)):
                if "target" in path.parts:
                    continue
                out.append(path)
    return out


def _rel(path: Path, root: Path) -> str:
    try:
        return path.relative_to(root).as_posix()
    except ValueError:
        return path.as_posix()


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


def dead_widget_bodies(dialogs: Path, root: Path, errors: list[str]) -> list[dict]:
    """Every impl Widget for &X block whose type also has a Component impl."""
    blocks: list[dict] = []
    if not dialogs.is_dir():
        return blocks
    rts = load_scanner()
    for path in sorted(dialogs.rglob("*.rs")):
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as exc:
            errors.append(f"{_rel(path, root)}: cannot be read: {exc}")
            continue
        scan = rts.scan_source(text)
        mask = scan.mask()
        components = {match.group(1) for match in COMPONENT_IMPL.finditer(mask)}
        for match in WIDGET_IMPL.finditer(mask):
            name = match.group(1)
            if name not in components:
                continue
            brace = mask.find("{", match.end())
            if brace < 0:
                continue
            end = _block_end(mask, brace)
            if end < 0:
                continue
            blocks.append(
                {
                    "file": _rel(path, root),
                    "type": name,
                    "lines": text.count("\n", match.start(), end) + 1,
                }
            )
    return blocks


def _run_guards_body(path: Path) -> str:
    try:
        text = path.read_text(encoding="utf-8")
    except OSError:
        return ""
    match = re.search(r"(?m)^run_guards\(\)\s*\{", text)
    if match is None:
        return ""
    tail = text[match.end() :]
    end = re.search(r"(?m)^\}", tail)
    return tail if end is None else tail[: end.start()]


def _guard_names(text: str) -> set[str]:
    return {Path(name).name for name in GUARD_CALL.findall(text)}


def guard_sets(root: Path) -> tuple[list[str], set[str], set[str]]:
    """The guards on disk, the ones verify.sh runs, and the ones CI runs."""
    scripts = root / "scripts"
    on_disk: list[str] = []
    if scripts.is_dir():
        paths = set(scripts.glob("check_*")) | set(scripts.glob("check-*"))
        on_disk = sorted(
            path.name
            for path in paths
            if path.is_file() and GUARD_FILE.fullmatch(path.name)
        )
    quick = _guard_names(_run_guards_body(scripts / "verify.sh"))
    ci_path = root / ".github/workflows/ci.yml"
    ci = _guard_names(ci_path.read_text(encoding="utf-8")) if ci_path.is_file() else set()
    return on_disk, quick, ci


def has_self_test(root: Path, name: str) -> bool:
    try:
        text = (root / "scripts" / name).read_text(encoding="utf-8")
    except OSError:
        return False
    return SELF_TEST.search(text) is not None


def _manifest_value(root: Path, relative: Path) -> int:
    try:
        return (root / relative).stat().st_size
    except OSError:
        return 0


def measure(root: Path) -> Report:
    """Measure every metric on the tree at root."""
    rts = load_scanner()
    report = Report()
    comment_lines = 0
    artifact_lines = 0
    history_lines = 0
    allows = 0
    files = source_files(root)
    for path in files:
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as exc:
            report.errors.append(f"{_rel(path, root)}: cannot be read: {exc}")
            continue
        try:
            scan = rts.scan_source(text)
        except Exception as exc:  # noqa: BLE001 - a scanner failure is a finding
            report.errors.append(f"{_rel(path, root)}: cannot be scanned: {exc}")
            continue
        allows += len(DEAD_CODE_ALLOW.findall(scan.mask()))
        for comment in scan.comments:
            body = scan.text[comment.start : comment.end]
            for line in body.splitlines():
                comment_lines += 1
                if any(pattern.search(line) for _name, pattern in ARTIFACT_PATTERNS):
                    artifact_lines += 1
                if HISTORY_PATTERN.search(line):
                    history_lines += 1

    blocks = dead_widget_bodies(root / DIALOG_TREE, root, report.errors)
    block_lines = sum(block["lines"] for block in blocks)

    on_disk, quick, ci = guard_sets(root)
    unwired = [name for name in on_disk if name not in quick and name not in ci]
    without_self_test = [
        name
        for name in on_disk
        if name in quick and name in ci and not has_self_test(root, name)
    ]
    agents_bytes = _manifest_value(root, Path(AGENTS_MD))
    if agents_bytes == 0:
        report.errors.append(f"{AGENTS_MD}: missing or empty")

    values = {
        "comment_artifact_lines": artifact_lines,
        "history_narration_lines": history_lines,
        "dead_code_allows": allows,
        "dead_widget_bodies": len(blocks),
        "unwired_guards": len(unwired),
        "wired_without_self_test": len(without_self_test),
        "agents_md_bytes": agents_bytes,
        "rust_files_scanned": len(files),
        "registry_longest_row": _longest_table_row(root / REGISTRY),
    }
    details = {
        "dead_widget_bodies": "; ".join(
            f"{block['file']}: {block['type']} ({block['lines']} lines)"
            for block in blocks
        ),
        "unwired_guards": ", ".join(unwired),
        "wired_without_self_test": ", ".join(without_self_test),
        "comment_artifact_lines": f"{len(files)} files scanned",
    }
    for spec in SPECS:
        metric = Metric(
            key=spec.key,
            label=spec.label,
            measured=values[spec.key],
            direction=spec.direction,
            why=spec.why,
            detail=details.get(spec.key, ""),
        )
        if spec.key == "agents_md_bytes":
            metric.detail = f"budget {AGENTS_BUDGET}"
        report.metrics.append(metric)

    secondary_values = {
        "comment_lines": comment_lines,
        "skill_bytes": _skill_bytes(root),
        "tui_skill_lines": _line_count(root / SKILLS / "tui/SKILL.md"),
    }
    for spec in SECONDARY:
        report.secondary.append(
            Metric(
                key=spec.key,
                label=spec.label,
                measured=secondary_values[spec.key],
                direction=spec.direction,
                why=spec.why,
            )
        )

    report.coverage = {
        "files_scanned": len(files),
        "dialogs_with_dead_bodies": len(blocks),
        "dead_widget_lines": block_lines,
        "guards_on_disk": len(on_disk),
        "guards_in_quick": len(quick & set(on_disk)),
        "guards_in_ci": len(ci & set(on_disk)),
        "agents_md_budget": AGENTS_BUDGET,
    }
    return report


def _skill_bytes(root: Path) -> int:
    base = root / SKILLS
    if not base.is_dir():
        return 0
    return sum(
        path.stat().st_size for path in sorted(base.glob("*/SKILL.md")) if path.is_file()
    )


def _line_count(path: Path) -> int:
    try:
        return len(path.read_text(encoding="utf-8").splitlines())
    except OSError:
        return 0


def _longest_table_row(path: Path) -> int:
    """The longest Markdown table row, which is what the registry budget is about.

    Prose paragraphs in the registry are unconstrained; a row is a control
    entry a reader has to take in at one glance. Measuring the longest *line*
    would report a bullet paragraph and say nothing about the table.
    """
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError:
        return 0
    return max((len(line) for line in lines if line.lstrip().startswith("|")), default=0)


# ---------------------------------------------------------------------------
# Manifest
# ---------------------------------------------------------------------------


def load_manifest(root: Path) -> dict | None:
    path = root / MANIFEST_REL
    if not path.is_file():
        return None
    try:
        return tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as exc:
        raise SystemExit(f"{MANIFEST_REL}: cannot be parsed: {exc}") from exc


def apply_manifest(report: Report, manifest: dict | None) -> None:
    if not manifest:
        return
    gated = manifest.get("metric", {})
    for metric in report.metrics:
        record = gated.get(metric.key)
        if not isinstance(record, dict):
            continue
        if isinstance(record.get("measured"), int):
            metric.recorded = int(record["measured"])
        if isinstance(record.get("ceiling"), int):
            metric.ceiling = int(record["ceiling"])
    secondary = manifest.get("secondary", {})
    for metric in report.secondary:
        record = secondary.get(metric.key)
        if isinstance(record, dict) and isinstance(record.get("measured"), int):
            metric.recorded = int(record["measured"])


def _toml_string(value: str) -> str:
    escaped = value.replace("\\", "\\\\").replace('"', '\\"')
    return '"' + escaped + '"'


def render_manifest(report: Report) -> str:
    lines = [
        "# docs/legibility-baseline.toml",
        "#",
        "# The legibility baseline of the repository.",
        "#",
        "# THIS FILE IS GENERATED. Written only by",
        "#",
        "#     python3 scripts/audit_legibility.py --bank",
        "#",
        "# and checked by",
        "#",
        "#     python3 scripts/audit_legibility.py --check",
        "#",
        "# A ceiling is a ratchet. A measurement may fall freely and may not",
        "# rise above it; direction = max fails on a rise, direction = min",
        "# fails when coverage falls below the floor, and direction = target is",
        "# reported and never gated. Banking after a reduction lowers the",
        "# ceilings, so a cleanup keeps what it won, and the only way to spend",
        "# what a reduction frees is to bank again, which is visible in review.",
        "",
    ]
    for metric in report.metrics:
        lines += [
            f"[metric.{metric.key}]",
            f"measured = {metric.measured}",
            f"ceiling = {metric.measured}",
            f"direction = {_toml_string(metric.direction)}",
            f"why = {_toml_string(metric.why)}",
            "",
        ]
    for metric in report.secondary:
        lines += [
            f"[secondary.{metric.key}]",
            f"measured = {metric.measured}",
            f"direction = {_toml_string(metric.direction)}",
            f"why = {_toml_string(metric.why)}",
            "",
        ]
    return "\n".join(lines).rstrip() + "\n"


def bank(root: Path, report: Report, quiet: bool = False) -> int:
    previous = load_manifest(root)
    apply_manifest(report, previous)
    raised = [
        metric
        for metric in report.metrics
        if metric.ceiling is not None and metric.measured > metric.ceiling
    ]
    path = root / MANIFEST_REL
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(render_manifest(report), encoding="utf-8")
    if not quiet:
        print(f"BANKED {MANIFEST_REL}")
        for metric in report.metrics:
            print(f"  {metric.key:26} {metric.measured}")
        for metric in raised:
            print(
                f"WARNING {metric.key} rose from {metric.ceiling} to {metric.measured}: "
                "the diff records the growth, and review decides whether it is justified"
            )
    return 0


# ---------------------------------------------------------------------------
# Check
# ---------------------------------------------------------------------------


def violations(report: Report, manifest: dict | None) -> list[str]:
    out = list(report.errors)
    if manifest is None:
        out.append(f"{MANIFEST_REL} is missing: the baseline cannot be checked")
        return out
    gated = manifest.get("metric", {})
    for metric in report.metrics:
        record = gated.get(metric.key)
        if not isinstance(record, dict):
            out.append(f"{metric.key}: no ceiling is recorded")
            continue
        ceiling = record.get("ceiling")
        if not isinstance(ceiling, int):
            out.append(f"{metric.key}: the recorded ceiling is not an integer")
            continue
        if metric.direction == "max" and metric.measured > ceiling:
            out.append(
                f"{metric.key}: {metric.measured} is over the recorded ceiling of "
                f"{ceiling} ({metric.label})"
            )
        elif metric.direction == "min" and metric.measured < ceiling:
            out.append(
                f"{metric.key}: {metric.measured} is below the recorded floor of "
                f"{ceiling} ({metric.label})"
            )
    return out


# ---------------------------------------------------------------------------
# Report
# ---------------------------------------------------------------------------


def _delta(metric: Metric) -> str:
    if metric.recorded is None:
        return "-"
    change = metric.measured - metric.recorded
    return f"{change:+d}"


def print_report(report: Report, manifest: dict | None) -> None:
    print("legibility baseline")
    print("")
    header = f"{'metric':26} {'measured':>9} {'banked':>7} {'delta':>6} {'ceiling':>8}  status"
    print(header)
    print("-" * len(header))
    for metric in report.metrics:
        ceiling = "-" if metric.ceiling is None else str(metric.ceiling)
        status = "ok"
        if metric.ceiling is not None:
            if metric.direction == "max" and metric.measured > metric.ceiling:
                status = "OVER"
            elif metric.direction == "min" and metric.measured < metric.ceiling:
                status = "UNDER"
        elif manifest is None:
            status = "no baseline"
        print(
            f"{metric.key:26} {metric.measured:9d} "
            f"{'-' if metric.recorded is None else metric.recorded:>7} "
            f"{_delta(metric):>6} {ceiling:>8}  {status}"
        )
    if report.secondary:
        print("")
        print("recorded, not gated")
        for metric in report.secondary:
            print(
                f"{metric.key:26} {metric.measured:9d} "
                f"{'-' if metric.recorded is None else metric.recorded:>7} "
                f"{_delta(metric):>6}"
            )
    print("")
    print("coverage")
    for key, value in report.coverage.items():
        print(f"  {key:26} {value}")
    notes = [metric for metric in report.metrics if metric.detail]
    if notes:
        print("")
        print("detail")
        for metric in notes:
            print(f"  {metric.key}: {metric.detail}")
    if report.errors:
        print("")
        print("read errors")
        for error in report.errors:
            print(f"  {error}")
    if manifest is None:
        print("")
        print(f"note: {MANIFEST_REL} does not exist; run --bank to record a baseline")


# ---------------------------------------------------------------------------
# Self-test
# ---------------------------------------------------------------------------


def _write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def _synthetic_tree(dest: Path) -> None:
    _write(
        dest / "src/artifacts.rs",
        "//! A fixture.\n"
        "\n"
        "/// M001 this line cites a milestone.\n"
        "/// This line carries a section symbol: \u00a7 4.2.\n"
        "/// This line names a closure record.\n"
        "#[allow(dead_code)]\n"
        "fn artifact() {}\n",
    )
    _write(dest / "tests/fixtures/artifact.inc", "/// Q002 this line is in an include file.\n")
    _write(
        dest / "crates/codegg-tui/src/components/dialogs/sample.rs",
        "impl Component for SampleDialog {\n"
        "    fn render(&self) {}\n"
        "}\n"
        "\n"
        "impl Widget for &SampleDialog {\n"
        "    fn render(self, area: Rect, buf: &mut Buffer) {\n"
        "        let _ = (area, buf);\n"
        "    }\n"
        "}\n",
    )
    _write(
        dest / "crates/codegg-tui/src/components/dialogs/live.rs",
        "impl Component for LiveDialog {\n    fn render(&self) {}\n}\n",
    )
    _write(dest / "scripts/check_alpha.py", "def _self_test():\n    return 0\n")
    _write(dest / "scripts/check_beta.py", "def main():\n    return 0\n")
    _write(dest / "scripts/check_gamma.py", "def _self_test():\n    return 0\n")
    _write(
        dest / "scripts/verify.sh",
        "run_guards() {\n"
        "    python3 scripts/check_alpha.py\n"
        "    python3 scripts/check_beta.py\n"
        "}\n"
        "\n"
        "echo done\n",
    )
    _write(
        dest / ".github/workflows/ci.yml",
        "run: python3 scripts/check_alpha.py\nrun: python3 scripts/check_beta.py\n",
    )
    _write(dest / "AGENTS.md", "fixture\n")


def _self_test() -> int:
    failures: list[str] = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        _synthetic_tree(root)
        report = measure(root)
        values = {metric.key: metric.measured for metric in report.metrics}

        expected = {
            "comment_artifact_lines": 4,
            "history_narration_lines": 0,
            "dead_code_allows": 1,
            "dead_widget_bodies": 1,
            "unwired_guards": 1,
            "wired_without_self_test": 1,
            "agents_md_bytes": 8,
            "rust_files_scanned": 4,
        }
        for key, want in expected.items():
            got = values.get(key)
            if got != want:
                failures.append(f"{key}: measured {got}, expected {want}")

        # The metric must fall when the file that carries the artifact is gone,
        # which is what proves the include file was scanned at all.
        (root / "tests/fixtures/artifact.inc").unlink()
        without_inc = {m.key: m.measured for m in measure(root).metrics}
        if without_inc["comment_artifact_lines"] != expected["comment_artifact_lines"] - 1:
            failures.append(
                "the include file is not scanned: removing it did not lower "
                f"comment_artifact_lines ({without_inc['comment_artifact_lines']} "
                f"against {expected['comment_artifact_lines']})"
            )

        # A ceiling below the measurement must be rejected.
        manifest_path = root / MANIFEST_REL
        manifest_path.parent.mkdir(parents=True, exist_ok=True)
        bank(root, measure(root), quiet=True)
        lowered = load_manifest(root)
        lowered["metric"]["comment_artifact_lines"]["ceiling"] = 2
        violations_now = violations(measure(root), lowered)
        if not any("comment_artifact_lines" in item for item in violations_now):
            failures.append(
                "a hand-edited ceiling below the measurement was not rejected: "
                f"{violations_now}"
            )

        # Banking must produce a manifest that passes.
        bank(root, measure(root), quiet=True)
        if violations(measure(root), load_manifest(root)):
            failures.append("the banked manifest does not pass its own check")
        if not manifest_path.is_file():
            failures.append("--bank wrote no manifest")

        # Anti-vacuity: emptying the pattern set must empty the metric, and the
        # fixture above must be enough to notice. If someone empties the set in
        # the source, the first assertion fails.
        global ARTIFACT_PATTERNS
        saved = ARTIFACT_PATTERNS
        ARTIFACT_PATTERNS = ()
        try:
            emptied = measure(root)
        finally:
            ARTIFACT_PATTERNS = saved
        if emptied.metrics[0].measured != 0:
            failures.append("an empty pattern set still measured an artifact")
        if values["comment_artifact_lines"] == 0:
            failures.append("the pattern set is vacuous: it measures nothing on the fixture")

    if failures:
        for failure in failures:
            print(f"FAIL {failure}")
        return 1
    print("self-test: measurement, include scanning, ceiling rejection, banking and")
    print("self-test: pattern non-vacuity all proved")
    return 0


# ---------------------------------------------------------------------------
# Entry point
# ---------------------------------------------------------------------------


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Measure the repository's legibility baseline and enforce its ratchet."
    )
    group = parser.add_mutually_exclusive_group()
    group.add_argument(
        "--report", action="store_true", help="print the report and the delta (default)"
    )
    group.add_argument(
        "--check", action="store_true", help="fail when a gated metric is over its ceiling"
    )
    group.add_argument(
        "--bank", action="store_true", help="rewrite docs/legibility-baseline.toml"
    )
    group.add_argument(
        "--self-test", action="store_true", help="prove the tool measures and rejects"
    )
    parser.add_argument("--json", action="store_true", help="print the report as JSON")
    args = parser.parse_args(argv)

    if args.self_test:
        return _self_test()

    report = measure(ROOT)
    manifest = load_manifest(ROOT)
    apply_manifest(report, manifest)

    if args.bank:
        return bank(ROOT, report)

    if args.json:
        failures = violations(report, manifest) if args.check else []
        payload = {
            "metrics": [asdict(metric) for metric in report.metrics],
            "secondary": [asdict(metric) for metric in report.secondary],
            "coverage": report.coverage,
            "errors": report.errors,
            "violations": failures,
        }
        print(json.dumps(payload, indent=2, sort_keys=True))
        if args.check:
            return 1 if failures else 0
        return 1 if report.errors else 0

    print_report(report, manifest)

    if args.check:
        failures = violations(report, manifest)
        print("")
        if failures:
            for failure in failures:
                print(f"FAIL {failure}")
            return 1
        print("OK: every gated metric is at or under its recorded ceiling")
        return 0
    return 0


if __name__ == "__main__":
    sys.exit(main())
