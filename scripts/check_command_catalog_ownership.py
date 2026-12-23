#!/usr/bin/env python3
"""Guard: the daemon owns the command catalog, and no frontend holds a second.

ADR-0052 (accepted 2026-10-24) moved command ownership into the daemon. The
daemon's catalog (`crates/codegg-core/src/command_catalog.rs`) is the single
definition of what commands exist: their identity, display name, aliases,
description, domain, kind, required capability and argument forms. Every
frontend reads that list; none of them compiles its own.

This guard enforces these statically checked invariants:

1. **One set.** The daemon's catalog and the TUI's composer rows are the same
   set of commands. Every row's name is the catalog name or alias of exactly
   one identity, every catalog identity has at least one TUI row, the TUI's
   spellings for an identity are exactly the catalog's name and aliases, and
   the canonical row carries the catalog's description.

2. **The daemon executes only through the catalog.** The only `CoreRequest`
   variants that carry a command are `CommandCatalog` and `CommandExecute`,
   and the daemon's command-effect table names only forms the catalog
   classifies as daemon effects. A frontend-effect form can never be reached
   through the executor.

3. **No frontend holds a second catalog.** The desktop renderer holds no
   slash-prefixed command spelling, no command list and no command-kind
   table of its own, and the TUI holds no kind table of its own either — the
   kind lives in the daemon's catalog. The rule forbids the slash-prefixed
   spellings only: a bare alias such as `resume` is indistinguishable from
   ordinary UI prose, so forbidding it would turn the rule into a
   false-positive machine rather than a boundary.

4. **The command tree is unambiguous.** Every hyphenated top-level name is recorded
   with its catalog identity and reason; command/form paths are unique; no non-empty
   form path extends a required-argument form path; and recorded retired spellings do not resolve.

Why the guard is shaped this way
--------------------------------
The classification lives in **one** file, so the guard's job is to prove the
other copies agree with it rather than to re-derive the classification. A
guard that carried its own copy of the command list would be a second
catalog, which is the defect it exists to catch.

The guard self-tests. `--self-test` builds synthetic trees with one defect
each and proves the detector rejects every one of them. A guard that cannot
be shown to fail on an injected defect is not accepted as evidence.

Usage:
    python3 scripts/check_command_catalog_ownership.py
    python3 scripts/check_command_catalog_ownership.py --self-test

Exit codes: 0 clean, 1 violations found, 2 self-test failure.
"""

from __future__ import annotations

import re
import shutil
import sys
import tempfile
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_desktop_editor_authority as editor_authority  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent

CATALOG_PATH = "crates/codegg-core/src/command_catalog.rs"
TUI_COMMAND_PATH = "crates/codegg-tui/src/command.rs"
PROTOCOL_PATH = "crates/codegg-protocol/src/core.rs"
DAEMON_COMMANDS_PATH = "src/core/daemon_commands.rs"
DISPATCH_PATH = "crates/codegg-tui/src/app/mod.rs"
EXEMPTION_PATH = "docs/command-surface-exemptions.toml"
HYPHEN_ALLOWLIST_PATH = "docs/command-hyphen-allowlist.toml"
RETIREMENTS_PATH = "docs/command-retirements.toml"
ROADMAP_PATH = "plans/subsystems/command-surface-consolidation-corrective-addendum.md"
DESKTOP_RENDERER_DIR = "apps/desktop/src"

# The `CoreRequest` variants that are allowed to carry a command. Anything
# else that starts with `Command` would be a second, unguarded way to run a
# command.
ALLOWED_COMMAND_VARIANTS = {"CommandCatalog", "CommandExecute"}


# ── Rust source helpers ──────────────────────────────────────────────


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def parse_rust_string(text: str, start: int) -> tuple[str, int] | None:
    """Read one Rust string literal starting at the opening quote.

    Returns the decoded value and the index just past the closing quote, or
    `None` when `start` does not point at a string literal. Rust's
    `\\<newline>` continuation swallows the newline and the whitespace that
    follows it, so the value is the concatenation of the pieces.
    """
    if start >= len(text) or text[start] != '"':
        return None
    i = start + 1
    out: list[str] = []
    while i < len(text):
        ch = text[i]
        if ch == "\\":
            nxt = text[i + 1] if i + 1 < len(text) else ""
            if nxt == "n":
                out.append("\n")
                i += 2
                continue
            if nxt == "t":
                out.append("\t")
                i += 2
                continue
            if nxt == "r":
                out.append("\r")
                i += 2
                continue
            if nxt == '"':
                out.append('"')
                i += 2
                continue
            if nxt == "\\":
                out.append("\\")
                i += 2
                continue
            if nxt == "'":
                out.append("'")
                i += 2
                continue
            if nxt == "\n":
                # Line continuation: skip the newline and the leading
                # whitespace of the next line.
                i += 2
                while i < len(text) and text[i] in " \t":
                    i += 1
                continue
            out.append(nxt)
            i += 2
            continue
        if ch == '"':
            return "".join(out), i + 1
        out.append(ch)
        i += 1
    return None


def first_string_after(text: str, marker: str) -> str | None:
    """The first string literal that appears after `marker`."""
    idx = text.find(marker)
    if idx < 0:
        return None
    quote = text.find('"', idx + len(marker))
    if quote < 0:
        return None
    parsed = parse_rust_string(text, quote)
    return None if parsed is None else parsed[0]


def string_literals(text: str) -> list[str]:
    """Every **Rust** string literal in `text`.

    This extractor reads double-quoted Rust strings, and it is written for
    the Rust files this guard reads. The renderer is TypeScript and JavaScript,
    which have three quoting styles; see [`quoted_literal_hits`].
    """
    out: list[str] = []
    i = 0
    while i < len(text):
        if text[i] == '"':
            parsed = parse_rust_string(text, i)
            if parsed is None:
                break
            value, end = parsed
            out.append(value)
            i = end
            continue
        i += 1
    return out


def quoted_literal_hits(text: str, name: str) -> list[int]:
    """The offsets where `name` appears as a complete quoted literal.

    A renderer command name is a defect when it is a **literal** — a
    complete quoted string — not when it appears in prose, so the whole
    literal must be the name.

    All three quoting styles count, because the renderer writes
    single-quoted strings: a scan that reads only double quotes sees a
    sixth of the renderer's literals, and a command list written in the
    renderer's own style would pass.
    """
    hits: list[int] = []
    for match in re.finditer(re.escape(name), text):
        start, end = match.start(), match.end()
        if start == 0 or end >= len(text):
            continue
        before = text[start - 1]
        if before in "'\"`" and text[end] == before:
            hits.append(start)
    return hits


# ── The catalog ──────────────────────────────────────────────────────


@dataclass
class CatalogForm:
    form: str
    kind: str
    argument_required: bool = False
    argument_hint: str = ""
    #: The declared argument source (ADR-0077), or None. A form names the
    #: *kind* of value it takes; the values themselves are the daemon's.
    argument_source: str | None = None


@dataclass
class CatalogCommand:
    command_id: str
    name: str
    aliases: list[str]
    description: str
    kind: str
    capability: str | None
    forms: list[CatalogForm] = field(default_factory=list)


DESCRIPTOR_RE = re.compile(r"CommandDescriptor\s*\{")
FORM_RE = re.compile(r"CommandForm\s*\{")


def parse_catalog(text: str) -> list[CatalogCommand]:
    """Parse the catalog's command entries."""
    commands: list[CatalogCommand] = []
    for match in DESCRIPTOR_RE.finditer(text):
        # Bound the block by brace counting so a nested struct does not leak.
        depth = 0
        i = text.index("{", match.start())
        end = i
        while end < len(text):
            if text[end] == "{":
                depth += 1
            elif text[end] == "}":
                depth -= 1
                if depth == 0:
                    break
            end += 1
        block = text[i : end + 1]

        command_id = first_string_after(block, "command_id:")
        name = first_string_after(block, "name:")
        description = first_string_after(block, "description:")
        if command_id is None or name is None:
            continue
        aliases: list[str] = []
        alias_idx = block.find("aliases:")
        if alias_idx >= 0:
            bracket = block.find("[", alias_idx)
            if bracket >= 0:
                close = block.find("]", bracket)
                aliases = [
                    literal
                    for literal in string_literals(block[bracket:close])
                ]
        kind = ""
        kind_match = re.search(r"kind:\s*CommandKind::(\w+)", block)
        if kind_match:
            kind = kind_match.group(1)
        capability = None
        cap_match = re.search(
            r"capability:\s*(Some\(CommandCapability::(\w+)\)|None)", block
        )
        if cap_match and cap_match.group(2):
            capability = cap_match.group(2)
        forms: list[CatalogForm] = []
        forms_idx = block.find("forms:")
        if forms_idx >= 0:
            forms_block = block[forms_idx:]
            for form_match in FORM_RE.finditer(forms_block):
                form_text = forms_block[
                    form_match.start() : form_match.start() + 400
                ]
                form_value = first_string_after(form_text, "form:")
                form_kind_match = re.search(
                    r"kind:\s*CommandKind::(\w+)", form_text
                )
                required_match = re.search(
                    r"argument_required:\s*(true|false)", form_text
                )
                hint_match = re.search(r'argument_hint:\s*"([^"]*)"', form_text)
                source_match = re.search(
                    r"argument_source:\s*(?:Some\(ArgumentSource::(\w+)\)|None)",
                    form_text,
                )
                if form_value is None or form_kind_match is None:
                    continue
                forms.append(
                    CatalogForm(
                        form=form_value,
                        kind=form_kind_match.group(1),
                        argument_required=bool(
                            required_match and required_match.group(1) == "true"
                        ),
                        argument_hint=hint_match.group(1) if hint_match else "",
                        argument_source=(
                            source_match.group(1)
                            if source_match and source_match.group(1) is not None
                            else None
                        ),
                    )
                )
        commands.append(
            CatalogCommand(
                command_id=command_id,
                name=name,
                aliases=aliases,
                description=description or "",
                kind=kind,
                capability=capability,
                forms=forms,
            )
        )
    return commands


# ── The TUI's command surface ────────────────────────────────────────


@dataclass
class TuiCommand:
    name: str
    aliases: list[str]
    description: str
    action: str
    action_kind: str


TUI_COMMAND_RE = re.compile(
    r'Command::new\(\s*"(?P<name>[^"]+)"\s*,\s*CommandCategory::\w+\s*,\s*'
    r'CommandAction::(?:(?:Builtin\(\s*BuiltinSlashAction::(?P<builtin>\w+)\s*\))|'
    r'(?:Dialog\(\s*Dialog::(?P<dialog>\w+)\s*\))|(?P<template>Template)|'
    r'(?P<process>Process)|(?P<plugin>Plugin)|(?P<unknown>\w+))'
)


def _braced_block(text: str, marker_index: int) -> str:
    """Return the brace-delimited block beginning after `marker_index`."""
    start = text.find("{", marker_index)
    if start < 0:
        return ""
    depth = 0
    for end in range(start, len(text)):
        if text[end] == "{":
            depth += 1
        elif text[end] == "}":
            depth -= 1
            if depth == 0:
                return text[start : end + 1]
    return ""


def parse_composer_commands(text: str) -> list[TuiCommand]:
    """Parse every static row in `CommandRegistry::built_in_commands`.

    Dynamic command sources and tests are deliberately outside this census.
    """
    idx = text.find("fn built_in_commands()")
    if idx < 0:
        return []
    body = _braced_block(text, idx)
    commands: list[TuiCommand] = []
    for match in TUI_COMMAND_RE.finditer(body):
        name = match.group("name")
        if match.group("builtin") is not None:
            action_kind, action = "Builtin", match.group("builtin")
        elif match.group("dialog") is not None:
            action_kind, action = "Dialog", match.group("dialog")
        elif match.group("template") is not None:
            action_kind, action = "Template", "Template"
        elif match.group("process") is not None:
            action_kind, action = "Process", "Process"
        elif match.group("plugin") is not None:
            action_kind, action = "Plugin", "Plugin"
        else:
            action_kind, action = "Unclassified", match.group("unknown")
        # Chained aliases/descriptions are part of the current constructor row.
        next_row = body.find("Command::new(", match.end())
        tail = body[match.end() : next_row if next_row > 0 else len(body)]
        aliases: list[str] = []
        alias_idx = tail.find(".with_aliases(")
        if alias_idx >= 0:
            bracket = tail.find("[", alias_idx)
            close = tail.find("]", bracket)
            if bracket >= 0 and close > bracket:
                aliases = string_literals(tail[bracket:close])
        description = ""
        desc_idx = tail.find(".with_description(")
        if desc_idx >= 0:
            quote = tail.find('"', desc_idx)
            if quote >= 0:
                parsed = parse_rust_string(tail, quote)
                if parsed is not None:
                    description = parsed[0]
        commands.append(
            TuiCommand(
                name=name,
                aliases=aliases,
                description=description,
                action=action,
                action_kind=action_kind,
            )
        )
    return commands


def parse_tui_commands(text: str) -> list[TuiCommand]:
    """Parse every static composer row for catalog ownership."""
    return parse_composer_commands(text)


def parse_dispatch_arms(text: str) -> list[str]:
    """Read the exhaustive action arms in `App::dispatch_builtin_command`."""
    idx = text.find("pub(crate) fn dispatch_builtin_command(")
    if idx < 0:
        return []
    function = _braced_block(text, idx)
    match_idx = function.find("match action")
    if match_idx < 0:
        return []
    match_body = _braced_block(function, match_idx)
    return re.findall(r"(?m)^\s*B::(\w+)\s*=>", match_body)


def parse_dispatch_handlers(text: str) -> dict[str, str]:
    """Map direct dispatcher arms to their delegated handler function."""
    idx = text.find("pub(crate) fn dispatch_builtin_command(")
    if idx < 0:
        return {}
    function = _braced_block(text, idx)
    match_idx = function.find("match action")
    if match_idx < 0:
        return {}
    match_body = _braced_block(function, match_idx)
    targets = re.findall(
        r"(?m)^\s*B::(\w+)\s*=>\s*(?:([A-Za-z_]\w*)::)?([A-Za-z_]\w*)\s*\(",
        match_body,
    )
    return {
        action: f"{module}::{function}" if module else function
        for action, module, function in targets
    }


def snake_case(name: str) -> str:
    return re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()


# ── The daemon's effect table ────────────────────────────────────────

EFFECT_KEY_RE = re.compile(r'\(\s*"([a-z0-9_]+)"\s*,\s*"([^"]*)"\s*\)')


def parse_effect_table(text: str) -> list[tuple[str, str]]:
    """The `(command_id, form)` keys the daemon's effect table names.

    The table is the match in `build_inner_request`: every arm is one
    `(command_id, form)` key, and an arm may name two keys when two
    commands share one effect.

    The parser reads the arms rather than a separate list, so a key that
    exists only in a list is not a key the daemon serves. The table's own
    unit test (`the_effect_table_is_closed` in
    `src/core/daemon_commands.rs`) holds the two views of the table
    together.
    """
    idx = text.find("pub fn build_inner_request(")
    if idx < 0:
        return []
    body = text[idx:]
    end = body.find("\npub fn ", 1)
    if end > 0:
        body = body[:end]
    return [(m.group(1), m.group(2)) for m in EFFECT_KEY_RE.finditer(body)]


def _split_top_level_arguments(text: str) -> list[str]:
    """Split a Rust argument list without splitting nested calls or strings."""
    arguments: list[str] = []
    start = 0
    stack: list[str] = []
    pairs = {")": "(", "]": "[", "}": "{"}
    i = 0
    while i < len(text):
        if text[i] == '"':
            parsed = parse_rust_string(text, i)
            if parsed is None:
                break
            i = parsed[1]
            continue
        ch = text[i]
        if ch in "([{":
            stack.append(ch)
        elif ch in pairs and stack and stack[-1] == pairs[ch]:
            stack.pop()
        elif ch == "," and not stack:
            arguments.append(text[start:i].strip())
            start = i + 1
        i += 1
    final = text[start:].strip()
    if final:
        arguments.append(final)
    return arguments


def _matching_call_end(text: str, opening: int) -> int | None:
    depth = 0
    i = opening
    while i < len(text):
        if text[i] == '"':
            parsed = parse_rust_string(text, i)
            if parsed is None:
                return None
            i = parsed[1]
            continue
        if text[i] == "(":
            depth += 1
        elif text[i] == ")":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return None


def _string_argument(value: str) -> str | None:
    value = value.strip()
    parsed = parse_rust_string(value, 0) if value.startswith('"') else None
    return parsed[0] if parsed is not None and parsed[1] == len(value) else None


def parse_send_command_routes(source_texts: list[str]) -> set[tuple[str, str]]:
    """Return literal (command_id, form) pairs passed to send_command calls."""
    routes: set[tuple[str, str]] = set()
    call_re = re.compile(r"command_route::send_command\s*\(")
    for source in source_texts:
        # Unit-test modules are not production execution paths.
        production = source.split("#[cfg(test)]", 1)[0]
        for match in call_re.finditer(production):
            opening = production.find("(", match.start())
            closing = _matching_call_end(production, opening)
            if closing is None:
                continue
            args = _split_top_level_arguments(production[opening + 1 : closing])
            if len(args) < 4:
                continue
            command_id = _string_argument(args[2])
            form = _string_argument(args[3])
            if command_id is not None and form is not None:
                routes.add((command_id, form))
    return routes


def _rust_function_body(text: str, function_name: str) -> str:
    match = re.search(r"\bfn\s+" + re.escape(function_name) + r"\s*\(", text)
    if match is None:
        return ""
    opening = text.find("(", match.start())
    depth = 0
    closing = None
    for i in range(opening, len(text)):
        if text[i] == "(":
            depth += 1
        elif text[i] == ")":
            depth -= 1
            if depth == 0:
                closing = i
                break
    if closing is None:
        return ""
    return _braced_block(text, closing + 1)


def _handler_body(root: Path, target: str) -> tuple[str, str]:
    parts = target.split("::")
    if len(parts) < 2:
        return "", ""
    module, function = parts[-2], parts[-1]
    path = root / "crates/codegg-tui/src/commands" / f"{module}.rs"
    if not path.is_file():
        return "", ""
    source = read(path)
    return _rust_function_body(source, function), source


STUB_MARKERS = ("use CLI --fork flag for now", "default (no suffix)")
# Decision (2026-11-29): these literal markers are the stub contract; changing
# stub wording requires a reviewed marker update. Arbitrary notice-text analysis
# is not a reliable static detector without handler-specific semantics.
UNAVAILABLE_NOTICE = "not available through this daemon yet"


def derive_stub_rows(
    root: Path, composer: list[TuiCommand], dispatch_text: str
) -> set[tuple[str, str]]:
    handlers = parse_dispatch_handlers(dispatch_text)
    stubs: set[tuple[str, str]] = set()
    for row in composer:
        if row.action_kind != "Builtin":
            continue
        target = handlers.get(row.action)
        if not target:
            continue
        body, _ = _handler_body(root, target)
        if any(marker in literal for literal in string_literals(body) for marker in STUB_MARKERS):
            stubs.add((snake_case(row.action), row.name))
    return stubs


def derive_unexecutable_rows(
    root: Path, composer: list[TuiCommand], dispatch_text: str
) -> set[tuple[str, str]]:
    handlers = parse_dispatch_handlers(dispatch_text)
    disabled_lsp = len(re.findall(r"\blsp_tool\s*:\s*None", dispatch_text)) >= 2
    unexecutable: set[tuple[str, str]] = set()
    for row in composer:
        if row.action_kind != "Builtin":
            continue
        target = handlers.get(row.action)
        if not target:
            continue
        body, _ = _handler_body(root, target)
        has_unavailable_notice = UNAVAILABLE_NOTICE in body
        has_unavailable_lsp_tool = (
            disabled_lsp
            and "lsp" in row.action.lower()
            and "app.lsp_tool" in body
            and "app.core_client.is_some()" not in body
        )
        if has_unavailable_notice or has_unavailable_lsp_tool:
            unexecutable.add((snake_case(row.action), row.name))
    return unexecutable


def derive_duplicate_rows(
    commands: list[CatalogCommand], composer: list[TuiCommand]
) -> set[tuple[str, str]]:
    catalog = {command.command_id: command for command in commands}
    grouped: dict[str, list[TuiCommand]] = {}
    for row in composer:
        if row.action_kind == "Builtin":
            grouped.setdefault(row.action, []).append(row)
    duplicates: set[tuple[str, str]] = set()
    for action, rows in grouped.items():
        if len({row.description for row in rows}) <= 1:
            continue
        command = catalog.get(snake_case(action))
        canonical_name = command.name if command else rows[0].name
        for row in rows:
            if row.name != canonical_name:
                duplicates.add((snake_case(action), row.name))
    return duplicates


def command_route_sources(root: Path) -> list[str]:
    base = root / "crates/codegg-tui/src"
    sources: list[str] = []
    for subdir in ("commands", "app", "runtime"):
        directory = base / subdir
        if not directory.is_dir():
            continue
        for path in sorted(directory.rglob("*.rs")):
            if "test" in path.stem.lower():
                continue
            sources.append(read(path))
    return sources


def parse_roadmap_milestones(text: str) -> set[str]:
    """Read milestone IDs from addendum section 7 headings and section 12."""
    milestones: set[str] = set()
    section7 = text.split("## 7. Milestones", 1)
    if len(section7) == 2:
        section7_text = section7[1].split("## 8.", 1)[0]
        milestones.update(
            f"M{int(number):03d}"
            for number in re.findall(r"(?m)^### Milestone (\d+)\b", section7_text)
        )
    section12 = text.split("## 12. Milestone status", 1)
    if len(section12) == 2:
        section12_text = section12[1].split("\n## ", 1)[0]
        milestones.update(re.findall(r"\bM\d{3}\b", section12_text))
    return milestones


def parse_exemptions(text: str) -> tuple[list[dict[str, str]], list[str]]:
    try:
        raw = tomllib.loads(text)
    except tomllib.TOMLDecodeError as error:
        return [], [f"{EXEMPTION_PATH}: invalid TOML: {error}"]
    entries = raw.get("exemption", [])
    if not isinstance(entries, list):
        return [], [f"{EXEMPTION_PATH}: exemption must be an array of tables"]
    required = {"id", "form", "defect", "owner_milestone", "reason"}
    findings: list[str] = []
    parsed: list[dict[str, str]] = []
    seen: set[tuple[str, str, str]] = set()
    for index, entry in enumerate(entries):
        if not isinstance(entry, dict) or not required.issubset(entry):
            findings.append(
                f"{EXEMPTION_PATH}: exemption {index + 1} must carry {sorted(required)}"
            )
            continue
        if not all(isinstance(entry[field], str) for field in required):
            findings.append(f"{EXEMPTION_PATH}: exemption {index + 1} fields must be strings")
            continue
        key = (entry["id"], entry["form"], entry["defect"])
        if key in seen:
            findings.append(f"{EXEMPTION_PATH}: duplicate exemption {key!r}")
        seen.add(key)
        if not entry["reason"].strip() or "\n" in entry["reason"]:
            findings.append(f"{EXEMPTION_PATH}: exemption {key!r} needs a one-line reason")
        parsed.append(entry)
    return parsed, findings


def check_manifest_coverage(
    expected: set[tuple[str, str]],
    entries: list[dict[str, str]],
    defect: str,
    label: str,
) -> list[str]:
    findings: list[str] = []
    actual = {
        (entry["id"], entry["form"])
        for entry in entries
        if entry.get("defect") == defect
    }
    for missing in sorted(expected - actual):
        findings.append(
            f"{EXEMPTION_PATH}: {label} {missing[0]!r}/{missing[1]!r} has no exemption entry"
        )
    for stale in sorted(actual - expected):
        findings.append(
            f"{EXEMPTION_PATH}: exemption {label} {stale[0]!r}/{stale[1]!r} is not a current defect"
        )
    return findings


# ── The protocol ─────────────────────────────────────────────────────


def parse_core_request_variants(text: str) -> list[str]:
    """The variant names of the `CoreRequest` enum."""
    idx = text.find("pub enum CoreRequest {")
    if idx < 0:
        return []
    body = text[idx:]
    depth = 0
    i = body.index("{")
    end = i
    while end < len(body):
        if body[end] == "{":
            depth += 1
        elif body[end] == "}":
            depth -= 1
            if depth == 0:
                break
        end += 1
    body = body[: end + 1]
    variants: list[str] = []
    for line in body.splitlines():
        match = re.match(r"\s{4}([A-Z][A-Za-z0-9]*)\s*(\{|,)", line)
        if match:
            variants.append(match.group(1))
    return variants


# ── The checks ───────────────────────────────────────────────────────


def check_catalog_shape(commands: list[CatalogCommand]) -> list[str]:
    findings: list[str] = []
    seen_ids: set[str] = set()
    seen_names: set[str] = set()
    for command in commands:
        if command.command_id in seen_ids:
            findings.append(
                f"{CATALOG_PATH}: duplicate command identity {command.command_id!r}"
            )
        seen_ids.add(command.command_id)
        if command.name in seen_names:
            findings.append(
                f"{CATALOG_PATH}: duplicate command name {command.name!r}"
            )
        seen_names.add(command.name)
        if not command.forms:
            findings.append(
                f"{CATALOG_PATH}: command {command.command_id!r} declares no form"
            )
        # A command that has a daemon-effect form names the capability that
        # form needs. A command whose forms are *all* frontend effects names
        # none: there is nothing for the daemon to authorize.
        has_daemon_effect = any(
            form.kind == "DaemonEffect" for form in command.forms
        )
        if not has_daemon_effect and command.capability is not None:
            findings.append(
                f"{CATALOG_PATH}: command {command.command_id!r} has no "
                "daemon-effect form but names a daemon capability"
            )
        if has_daemon_effect and command.capability is None:
            findings.append(
                f"{CATALOG_PATH}: command {command.command_id!r} has a "
                "daemon-effect form but names no daemon capability"
            )
    return findings


def check_same_set(
    commands: list[CatalogCommand], tui: list[TuiCommand]
) -> list[str]:
    findings: list[str] = []
    by_spelling: dict[str, list[CatalogCommand]] = {}
    for command in commands:
        for spelling in {command.name, *command.aliases}:
            by_spelling.setdefault(spelling, []).append(command)

    tui_by_id: dict[str, list[TuiCommand]] = {}
    for row in tui:
        candidates = by_spelling.get(row.name, [])
        if len(candidates) != 1:
            if not candidates:
                findings.append(
                    f"{TUI_COMMAND_PATH}: composer row {row.name!r} has no catalog identity"
                )
            else:
                findings.append(
                    f"{TUI_COMMAND_PATH}: composer row {row.name!r} matches multiple catalog identities"
                )
            continue
        command = candidates[0]
        tui_by_id.setdefault(command.command_id, []).append(row)

    for command_id, rows in sorted(tui_by_id.items()):
        command = next(command for command in commands if command.command_id == command_id)
        # Names and aliases are both catalog identities; retain exact spelling
        # parity while ownership itself is resolved from each row's name.
        expected = {command.name, *command.aliases}
        actual: set[str] = set()
        for row in rows:
            actual.add(row.name)
            actual.update(row.aliases)
        if actual != expected:
            missing = sorted(expected - actual)
            extra = sorted(actual - expected)
            if missing:
                findings.append(
                    f"{TUI_COMMAND_PATH}: command {command_id!r} is missing the "
                    f"catalog spelling(s) {missing}"
                )
            if extra:
                findings.append(
                    f"{TUI_COMMAND_PATH}: command {command_id!r} has the spelling(s) "
                    f"{extra}, which the catalog does not define"
                )
        canonical = [row for row in rows if row.name == command.name]
        if not canonical:
            findings.append(
                f"{TUI_COMMAND_PATH}: command {command_id!r} has no row for the "
                f"catalog's canonical name {command.name!r}"
            )
        else:
            for row in canonical:
                if row.description != command.description:
                    findings.append(
                        f"{TUI_COMMAND_PATH}: command {command_id!r} describes itself "
                        f"as {row.description!r}, the catalog as {command.description!r}"
                    )
            for row in rows:
                if row.name != command.name and not row.description:
                    findings.append(
                        f"{TUI_COMMAND_PATH}: command {command_id!r} presents the "
                        f"spelling {row.name!r} with no description"
                    )

    for command in commands:
        if command.command_id not in tui_by_id:
            findings.append(
                f"{CATALOG_PATH}: the catalog defines {command.command_id!r}, which the "
                "TUI never dispatches"
            )
    return findings


def check_effect_table(
    commands: list[CatalogCommand], effect_keys: list[tuple[str, str]]
) -> list[str]:
    findings: list[str] = []
    by_id = {command.command_id: command for command in commands}
    for command_id, form in effect_keys:
        command = by_id.get(command_id)
        if command is None:
            findings.append(
                f"{DAEMON_COMMANDS_PATH}: the effect table names {command_id!r}, which "
                "the catalog does not define"
            )
            continue
        match = next((f for f in command.forms if f.form == form), None)
        if match is None:
            findings.append(
                f"{DAEMON_COMMANDS_PATH}: the effect table names the form {form!r} of "
                f"{command_id!r}, which the catalog does not define"
            )
            continue
        if match.kind != "DaemonEffect":
            findings.append(
                f"{DAEMON_COMMANDS_PATH}: the effect table names the frontend-effect "
                f"form {command_id!r}/{form!r}; only daemon effects may be executed"
            )
    return findings


def check_command_surface(
    root: Path,
    catalog: list[CatalogCommand],
    composer: list[TuiCommand],
    dispatch_text: str,
    tui_text: str,
    effect_keys: list[tuple[str, str]],
    entries: list[dict[str, str]],
    roadmap_text: str,
) -> list[str]:
    findings: list[str] = []
    valid_milestones = parse_roadmap_milestones(roadmap_text)
    for entry in entries:
        owner = entry["owner_milestone"]
        if not owner or owner not in valid_milestones:
            findings.append(
                f"{EXEMPTION_PATH}: unknown owner_milestone {owner!r}; "
                "use a milestone present in addendum sections 7 or 12"
            )
    known_defects = {
        "unserved_form",
        "unexecutable_row",
        "stub",
        "duplicate_identity",
    }
    for entry in entries:
        if entry["defect"] not in known_defects:
            findings.append(
                f"{EXEMPTION_PATH}: unknown defect class {entry['defect']!r}"
            )

    effect_set = set(effect_keys)
    unserved = {
        (command.command_id, form.form)
        for command in catalog
        for form in command.forms
        if form.kind == "DaemonEffect"
        and (command.command_id, form.form) not in effect_set
    }
    findings.extend(
        check_manifest_coverage(
            unserved, entries, "unserved_form", "B1 unserved DaemonEffect form"
        )
    )

    route_pairs = parse_send_command_routes(command_route_sources(root))
    entry_by_unserved = {
        (entry["id"], entry["form"]): entry
        for entry in entries
        if entry.get("defect") == "unserved_form"
    }
    catalog_by_id = {command.command_id: command for command in catalog}
    row_by_id = {
        snake_case(row.action): row
        for row in composer
        if row.action_kind == "Builtin"
    }
    dispatch_handlers = parse_dispatch_handlers(dispatch_text)
    for key in sorted(unserved):
        if key in route_pairs:
            continue
        entry = entry_by_unserved.get(key)
        route = entry.get("route", "").strip() if entry else ""
        if not route:
            findings.append(
                f"B2 execution path: {key[0]!r}/{key[1]!r} has no send_command route "
                "and no named route in its exemption"
            )
            continue
        row = row_by_id.get(key[0])
        target = dispatch_handlers.get(row.action) if row else None
        _, handler_source = _handler_body(root, target) if target else ("", "")
        if "CoreRequest::InteractiveProcess" in handler_source and "CoreRequest::InteractiveProcess" not in route:
            findings.append(
                f"B2 execution path: {key[0]!r}/{key[1]!r} uses the raw "
                "InteractiveProcess family but its exemption does not name that route"
            )
        if "CoreRequest" in route and "CoreRequest::" not in route:
            findings.append(
                f"B2 execution path: {key[0]!r}/{key[1]!r} must name its raw CoreRequest variant"
            )

    unexecutable = derive_unexecutable_rows(root, composer, dispatch_text)
    findings.extend(
        check_manifest_coverage(
            unexecutable,
            entries,
            "unexecutable_row",
            "unexecutable row",
        )
    )
    stubs = derive_stub_rows(root, composer, dispatch_text)
    findings.extend(check_manifest_coverage(stubs, entries, "stub", "B4 acknowledged stub"))
    duplicates = derive_duplicate_rows(catalog, composer)
    findings.extend(
        check_manifest_coverage(
            duplicates, entries, "duplicate_identity", "B3 duplicate identity row"
        )
    )

    unclassified = [row for row in composer if row.action_kind == "Unclassified"]
    for row in unclassified:
        findings.append(
            f"{TUI_COMMAND_PATH}: composer row {row.name!r} uses unclassified "
            f"CommandAction arm {row.action!r}"
        )

    idx = tui_text.find("fn built_in_commands()")
    constructors = 0
    if idx >= 0:
        constructor_body = _braced_block(tui_text, idx)
        constructors = len(re.findall(r"\bCommand::new\s*\(", constructor_body))
    if constructors != len(composer):
        findings.append(
            f"B5 complete row set: parsed {len(composer)} composer rows from "
            f"{constructors} Command::new constructors"
        )

    built_in_actions = {row.action for row in composer if row.action_kind == "Builtin"}
    arms = parse_dispatch_arms(dispatch_text)
    for missing in sorted(built_in_actions - set(arms)):
        findings.append(f"B5 complete row set: Builtin action {missing!r} has no dispatch arm")
    for extra in sorted(set(arms) - built_in_actions):
        findings.append(f"B5 complete row set: dispatch arm {extra!r} has no composer row")
    return findings


def check_protocol(text: str) -> list[str]:
    findings: list[str] = []
    variants = [
        variant
        for variant in parse_core_request_variants(text)
        if variant.startswith("Command")
    ]
    for variant in sorted(set(variants) - ALLOWED_COMMAND_VARIANTS):
        findings.append(
            f"{PROTOCOL_PATH}: CoreRequest::{variant} carries a command outside the "
            "catalog; only CommandCatalog and CommandExecute may"
        )
    for variant in sorted(ALLOWED_COMMAND_VARIANTS - set(variants)):
        findings.append(
            f"{PROTOCOL_PATH}: CoreRequest::{variant} is missing; the daemon's "
            "command surface needs it"
        )
    return findings


def check_no_second_catalog(root: Path, commands: list[CatalogCommand]) -> list[str]:
    findings: list[str] = []
    renderer = root / DESKTOP_RENDERER_DIR
    if renderer.is_dir():
        # Only slash-prefixed spellings are forbidden. A bare alias such as
        # `resume` or `summarize` is indistinguishable from ordinary UI
        # prose, so forbidding it would make the rule a false-positive
        # machine rather than a boundary.
        names: set[str] = set()
        for command in commands:
            for spelling in (command.name, *command.aliases):
                if spelling.startswith("/"):
                    names.add(spelling)
        for path in sorted(renderer.rglob("*")):
            if not path.is_file():
                continue
            if path.suffix not in {".ts", ".tsx", ".js", ".jsx"}:
                continue
            # Comments are blanked first: a prose note that names a TUI
            # command is not a command list, and the renderer has one.
            text = editor_authority.strip_comments(read(path))
            for name in sorted(names):
                for offset in quoted_literal_hits(text, name):
                    findings.append(
                        f"{path.relative_to(root)}: the renderer holds the command name "
                        f"{name!r}; the daemon's catalog is the only source of "
                        "command names"
                    )
    tui_command = root / TUI_COMMAND_PATH
    if tui_command.is_file():
        text = read(tui_command)
        if re.search(r"enum\s+CommandKind\b", text):
            findings.append(
                f"{TUI_COMMAND_PATH}: the TUI defines its own command-kind table; the "
                "kind lives in the daemon's catalog"
            )
    return findings


def _normalized_path_segments(path: str) -> tuple[str, ...]:
    """Normalize a command path the way the tree compares its segments."""
    return tuple(segment.lower() for segment in path.split())


def parse_hyphen_allowlist(text: str) -> tuple[list[dict[str, str]], list[str]]:
    try:
        raw = tomllib.loads(text)
    except tomllib.TOMLDecodeError as error:
        return [], [f"{HYPHEN_ALLOWLIST_PATH}: invalid TOML: {error}"]
    entries = raw.get("allowlisted_name", [])
    if not isinstance(entries, list):
        return [], [f"{HYPHEN_ALLOWLIST_PATH}: allowlisted_name must be an array of tables"]
    required = {"name", "catalog_id", "reason"}
    findings: list[str] = []
    parsed: list[dict[str, str]] = []
    seen: set[str] = set()
    for index, entry in enumerate(entries):
        if not isinstance(entry, dict) or not required.issubset(entry):
            findings.append(
                f"{HYPHEN_ALLOWLIST_PATH}: allowlisted_name {index + 1} must carry {sorted(required)}"
            )
            continue
        if not all(isinstance(entry[field], str) for field in required):
            findings.append(
                f"{HYPHEN_ALLOWLIST_PATH}: allowlisted_name {index + 1} fields must be strings"
            )
            continue
        name = entry["name"]
        if name in seen:
            findings.append(f"{HYPHEN_ALLOWLIST_PATH}: duplicate allowlisted name {name!r}")
        seen.add(name)
        if not entry["reason"].strip() or "\n" in entry["reason"]:
            findings.append(f"{HYPHEN_ALLOWLIST_PATH}: {name!r} needs a one-line reason")
        parsed.append(entry)
    return parsed, findings


def check_hyphenated_top_level_names(
    commands: list[CatalogCommand], text: str
) -> list[str]:
    entries, findings = parse_hyphen_allowlist(text)
    expected = {
        command.name: command.command_id
        for command in commands
        if any("-" in segment for segment in command.name.lstrip("/").split())
    }
    actual = {entry["name"]: entry["catalog_id"] for entry in entries}
    for name in sorted(expected.keys() - actual.keys()):
        findings.append(
            f"{HYPHEN_ALLOWLIST_PATH}: hyphenated top-level name {name!r} is not recorded"
        )
    for name in sorted(actual.keys() - expected.keys()):
        findings.append(
            f"{HYPHEN_ALLOWLIST_PATH}: stale hyphenated-name entry {name!r} is not a current top-level name"
        )
    for name in sorted(expected.keys() & actual.keys()):
        if expected[name] != actual[name]:
            findings.append(
                f"{HYPHEN_ALLOWLIST_PATH}: {name!r} records catalog id {actual[name]!r}, "
                f"but the catalog uses {expected[name]!r}"
            )
    return findings


def parse_retirements(text: str) -> tuple[list[dict[str, str]], list[str]]:
    try:
        raw = tomllib.loads(text)
    except tomllib.TOMLDecodeError as error:
        return [], [f"{RETIREMENTS_PATH}: invalid TOML: {error}"]
    entries = raw.get("retirement", [])
    if not isinstance(entries, list):
        return [], [f"{RETIREMENTS_PATH}: retirement must be an array of tables"]
    if not entries:
        return [], [f"{RETIREMENTS_PATH}: at least one evidenced retirement is required"]
    required = {"name", "milestone"}
    findings: list[str] = []
    parsed: list[dict[str, str]] = []
    seen: set[str] = set()
    for index, entry in enumerate(entries):
        if not isinstance(entry, dict) or not required.issubset(entry):
            findings.append(
                f"{RETIREMENTS_PATH}: retirement {index + 1} must carry {sorted(required)}"
            )
            continue
        if not all(isinstance(entry[field], str) for field in required):
            findings.append(f"{RETIREMENTS_PATH}: retirement {index + 1} fields must be strings")
            continue
        name = entry["name"]
        milestone = entry["milestone"]
        if not name.strip() or "\n" in name:
            findings.append(f"{RETIREMENTS_PATH}: retirement {index + 1} needs a one-line name")
            continue
        if not milestone.strip() or "\n" in milestone:
            findings.append(f"{RETIREMENTS_PATH}: {name!r} needs a one-line milestone")
        if name in seen:
            findings.append(f"{RETIREMENTS_PATH}: duplicate retired name {name!r}")
        seen.add(name)
        parsed.append(entry)
    return parsed, findings


def check_retired_spellings(
    commands: list[CatalogCommand], text: str
) -> list[str]:
    entries, findings = parse_retirements(text)
    active_names: dict[str, tuple[str, str]] = {}
    active_paths: dict[tuple[str, ...], tuple[str, str, str]] = {}
    for command in commands:
        for spelling in (command.name, *command.aliases):
            normalized_name = spelling.lower()
            active_names.setdefault(normalized_name, (command.command_id, spelling))
            root = _normalized_path_segments(spelling)
            for form in command.forms:
                path = root + _normalized_path_segments(form.form)
                active_paths.setdefault(path, (command.command_id, spelling, form.form))

    for entry in entries:
        retired = entry["name"]
        match = active_names.get(retired.lower())
        if match is not None:
            findings.append(
                f"{RETIREMENTS_PATH}: retired command spelling {retired!r} resolves as "
                f"the name or alias of {match[0]!r}"
            )
            continue
        path_match = active_paths.get(_normalized_path_segments(retired))
        if path_match is not None:
            findings.append(
                f"{RETIREMENTS_PATH}: retired command spelling {retired!r} remains a "
                f"form path of {path_match[0]!r}/{path_match[2]!r}"
            )
    return findings


def check_unreachable_forms(commands: list[CatalogCommand]) -> list[str]:
    findings: list[str] = []
    for command in commands:
        forms_by_path = {
            _normalized_path_segments(form.form): form
            for form in command.forms
            if form.form.split()
        }
        for form in command.forms:
            segments = _normalized_path_segments(form.form)
            for depth in range(1, len(segments)):
                ancestor_path = segments[:depth]
                ancestor = forms_by_path.get(ancestor_path)
                if ancestor is not None and ancestor.argument_required:
                    findings.append(
                        f"{CATALOG_PATH}: unreachable form {command.command_id!r}/{form.form!r} "
                        f"is nested beneath argument-required form {ancestor.form!r}"
                    )
                    break
    return findings


def check_argument_sources(commands: list[CatalogCommand]) -> list[str]:
    """A declared argument source needs a form that accepts an argument.

    ADR-0077 has the catalog name the *kind* of value a form takes while the
    frontend supplies the values. A source on a form with no argument hint
    is that contradiction: the frontend would render a list of values for a
    form that has nowhere to put one, so the list could never be used.

    The requirement is a non-empty `argument_hint`, not
    `argument_required: true`. Requiring the argument would spend the bare
    spelling on the hint — `/worktree` alone would print `accepted args:`
    and never open the picker — which is the opposite of the interaction the
    source exists to serve.
    """
    findings: list[str] = []
    for command in commands:
        for form in command.forms:
            if form.argument_source is None:
                continue
            if not form.argument_hint.strip():
                findings.append(
                    f"{CATALOG_PATH}: argument source {form.argument_source!r} on "
                    f"{command.command_id!r}/{form.form!r} has no argument_hint, so "
                    f"the form accepts no value for the source to supply"
                )
    return findings


def check_duplicate_command_paths(commands: list[CatalogCommand]) -> list[str]:
    findings: list[str] = []
    seen: dict[tuple[str, ...], tuple[str, str, str]] = {}
    for command in commands:
        for name in (command.name, *command.aliases):
            root = _normalized_path_segments(name)
            for form in command.forms:
                path = root + _normalized_path_segments(form.form)
                previous = seen.get(path)
                if previous is not None:
                    previous_id, previous_name, previous_form = previous
                    display = " ".join(path)
                    findings.append(
                        f"{CATALOG_PATH}: duplicate command path {display!r} is declared by "
                        f"{previous_id!r}/{previous_name!r} form {previous_form!r} and "
                        f"{command.command_id!r}/{name!r} form {form.form!r}"
                    )
                else:
                    seen[path] = (command.command_id, name, form.form)
    return findings


def check_real_tree(root: Path) -> list[str]:
    findings: list[str] = []
    catalog_path = root / CATALOG_PATH
    tui_path = root / TUI_COMMAND_PATH
    protocol_path = root / PROTOCOL_PATH
    daemon_path = root / DAEMON_COMMANDS_PATH
    dispatch_path = root / DISPATCH_PATH
    manifest_path = root / EXEMPTION_PATH
    hyphen_allowlist_path = root / HYPHEN_ALLOWLIST_PATH
    retirements_path = root / RETIREMENTS_PATH
    roadmap_path = root / ROADMAP_PATH
    for path in (
        catalog_path,
        tui_path,
        protocol_path,
        daemon_path,
        dispatch_path,
        manifest_path,
        hyphen_allowlist_path,
        retirements_path,
        roadmap_path,
    ):
        if not path.is_file():
            findings.append(f"{path.relative_to(root)}: required source is missing")
            return findings
    catalog_text = read(catalog_path)
    tui_text = read(tui_path)
    daemon_text = read(daemon_path)
    dispatch_text = read(dispatch_path)
    commands = parse_catalog(catalog_text)
    if not commands:
        findings.append(f"{CATALOG_PATH}: no command entries were parsed")
        return findings
    composer = parse_composer_commands(tui_text)
    effect_keys = parse_effect_table(daemon_text)
    entries, manifest_findings = parse_exemptions(read(manifest_path))
    findings.extend(check_catalog_shape(commands))
    findings.extend(check_hyphenated_top_level_names(commands, read(hyphen_allowlist_path)))
    findings.extend(check_duplicate_command_paths(commands))
    findings.extend(check_unreachable_forms(commands))
    findings.extend(check_argument_sources(commands))
    findings.extend(check_retired_spellings(commands, read(retirements_path)))
    findings.extend(check_same_set(commands, parse_tui_commands(tui_text)))
    findings.extend(check_effect_table(commands, effect_keys))
    findings.extend(check_protocol(read(protocol_path)))
    findings.extend(check_no_second_catalog(root, commands))
    findings.extend(manifest_findings)
    findings.extend(
        check_command_surface(
            root,
            commands,
            composer,
            dispatch_text,
            tui_text,
            effect_keys,
            entries,
            read(roadmap_path),
        )
    )
    return findings


# ── Self-test ────────────────────────────────────────────────────────


def _synthetic_tree(source: Path, dest: Path) -> Path:
    """A copy of the real tree with only the files this guard reads.

    `base` is the caller's temporary directory, never the repository root:
    a self-test that copied the tree into the repository would leave a
    duplicate of every file it reads behind it, untracked and invisible to
    `.gitignore`.
    """
    tree = dest / "tree"
    for rel in (
        CATALOG_PATH,
        TUI_COMMAND_PATH,
        PROTOCOL_PATH,
        DAEMON_COMMANDS_PATH,
        DISPATCH_PATH,
        EXEMPTION_PATH,
        HYPHEN_ALLOWLIST_PATH,
        RETIREMENTS_PATH,
        ROADMAP_PATH,
        "crates/codegg-tui/src/commands/lsp.rs",
        "crates/codegg-tui/src/commands/change_review.rs",
        "crates/codegg-tui/src/commands/sessions.rs",
        "crates/codegg-tui/src/commands/session_selection.rs",
        "crates/codegg-tui/src/commands/interactive_terminal.rs",
        "crates/codegg-tui/src/commands/help.rs",
    ):
        target = tree / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / rel, target)
    return tree


def _self_test(base: Path) -> int:
    failures: list[str] = []

    def case(name: str, mutate, expect: str) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # The synthetic tree lives under the temporary directory, so a
            # self-test never leaves a copy of the repository behind.
            tree = _synthetic_tree(base, root)
            mutate(tree)
            findings = check_real_tree(tree)
            if not any(expect in finding for finding in findings):
                failures.append(
                    f"{name}: the injected defect was not reported "
                    f"(expected a finding containing {expect!r}; got {findings!r})"
                )
            else:
                print(f"--self-test: {name}: injected defect rejected")

    def drop_catalog_command(tree: Path) -> None:
        """Remove the catalog's last descriptor, keeping its TUI row.

        Anchored on the file's own structure rather than on a command
        name. This case once named `models_refresh`, and the fold that
        retired that command left the self-test unable to find it — so
        the guard's only anti-vacuity evidence was broken while normal
        mode stayed green.
        """
        path = tree / CATALOG_PATH
        text = path.read_text(encoding="utf-8")
        # Bound the search by the catalog's own accessor: the file's test
        # module also builds a `CommandDescriptor`, and the first version of
        # this case removed a test fixture instead of a catalog entry.
        region_end = text.index("pub fn the_catalog")
        start = text.rindex("CommandDescriptor {", 0, region_end)
        end = text.index("        },\n", start) + len("        },\n")
        path.write_text(text[:start] + text[end:], encoding="utf-8")

    def drift_tui_description(tree: Path) -> None:
        """Drift the first described row away from its catalog entry."""
        path = tree / TUI_COMMAND_PATH
        text = path.read_text(encoding="utf-8")
        marker = '.with_description("'
        idx = text.index(marker) + len(marker)
        text = text[:idx] + "Drifted: " + text[idx:]
        path.write_text(text, encoding="utf-8")

    def drop_tui_row(tree: Path) -> None:
        """Spell a TUI row as a name the catalog does not define.

        The row is no longer a row for its catalog command, so that
        command is one the TUI never dispatches — the direction the
        catalog-side case cannot reach. Renaming rather than deleting
        keeps the edit independent of how the row's builder chain is
        written, which is what made the old name-anchored version break.
        """
        path = tree / TUI_COMMAND_PATH
        text = path.read_text(encoding="utf-8")
        # Bound the search by the last builtin row's own builder: the file
        # also constructs `Command::new` in its test module, and renaming
        # one of those would prove nothing about the builtin surface.
        region_end = text.index("fn append_dynamic_commands")
        idx = text.rindex("Command::new(", 0, region_end)
        open_quote = text.index('"', idx)
        close_quote = text.index('"', open_quote + 1)
        text = (
            text[: open_quote + 1]
            + "/guard-unknown"
            + text[close_quote:]
        )
        path.write_text(text, encoding="utf-8")

    def effect_table_names_frontend_form(tree: Path) -> None:
        path = tree / DAEMON_COMMANDS_PATH
        text = path.read_text(encoding="utf-8")
        # `exit` is a frontend effect: the frontend owns it, and the daemon
        # may never execute one.
        text = text.replace(
            "    let shape = match (command_id, form) {",
            '    let shape = match (command_id, form) {\n'
            '        ("exit", "") => json!({ "type": "asset_refresh" }),',
            1,
        )
        path.write_text(text, encoding="utf-8")

    def renderer_command_list_single_quoted_tsx(tree: Path) -> None:
        renderer = tree / DESKTOP_RENDERER_DIR
        renderer.mkdir(parents=True, exist_ok=True)
        (renderer / "commands_single_quoted_tsx.tsx").write_text(
            "export const COMMANDS = ['/reload'];\n", encoding="utf-8"
        )

    def renderer_command_list_single_quoted_ts(tree: Path) -> None:
        renderer = tree / DESKTOP_RENDERER_DIR
        renderer.mkdir(parents=True, exist_ok=True)
        (renderer / "commands_single_quoted_ts.ts").write_text(
            "export const COMMANDS = ['/reload'];\n", encoding="utf-8"
        )

    def renderer_command_list_double_quoted_tsx(tree: Path) -> None:
        renderer = tree / DESKTOP_RENDERER_DIR
        renderer.mkdir(parents=True, exist_ok=True)
        (renderer / "commands_double_quoted_tsx.tsx").write_text(
            'export const COMMANDS = ["/reload"];\n', encoding="utf-8"
        )

    def renderer_command_list_template_literal_tsx(tree: Path) -> None:
        renderer = tree / DESKTOP_RENDERER_DIR
        renderer.mkdir(parents=True, exist_ok=True)
        (renderer / "commands_template_literal_tsx.tsx").write_text(
            "export const COMMANDS = [`/reload`];\n", encoding="utf-8"
        )

    def extra_command_variant(tree: Path) -> None:
        path = tree / PROTOCOL_PATH
        text = path.read_text(encoding="utf-8")
        text = text.replace(
            "pub enum CoreRequest {\n    Initialize,",
            "pub enum CoreRequest {\n    Initialize,\n    CommandRun { id: String },",
            1,
        )
        path.write_text(text, encoding="utf-8")

    def remove_one_served_effect(
        tree: Path, *, only_without_route: bool = False
    ) -> tuple[str, str]:
        path = tree / DAEMON_COMMANDS_PATH
        text = path.read_text(encoding="utf-8")
        effect_keys = parse_effect_table(text)
        catalog = parse_catalog((tree / CATALOG_PATH).read_text(encoding="utf-8"))
        daemon_forms = {
            (command.command_id, form.form)
            for command in catalog
            for form in command.forms
            if form.kind == "DaemonEffect"
        }
        routed = parse_send_command_routes(command_route_sources(tree))
        candidates = [
            key
            for key in effect_keys
            if key in daemon_forms and not (only_without_route and key in routed)
        ]
        if not candidates:
            raise AssertionError("no served effect row to remove")
        command_id, form = candidates[0]
        pattern = re.compile(
            r'\(\s*"' + re.escape(command_id) + r'"\s*,\s*"' + re.escape(form) + r'"\s*\)'
        )
        changed, count = pattern.subn("", text, count=1)
        if count != 1:
            raise AssertionError(f"could not remove served effect {command_id}/{form}")
        path.write_text(changed, encoding="utf-8")
        return command_id, form

    def inject_unserved_form_without_route(tree: Path) -> None:
        """Make one served form unserved and exempt it with no named route.

        The B2 rule needs three things at once: a form that is unserved, an
        exemption that covers it, and no named route on that exemption.
        Injecting all three keeps the case independent of what the live
        manifest happens to hold. A self-test that needs the repository to be
        in one particular state stops biting the moment the repository moves
        on, and the last unserved form was served here — so a self-test that
        edited the live entry would have failed rather than proved anything.
        """
        command_id, form = remove_one_served_effect(tree, only_without_route=True)
        path = tree / EXEMPTION_PATH
        text = path.read_text(encoding="utf-8")
        block = (
            "\n[[exemption]]\n"
            f'id = "{command_id}"\n'
            f'form = "{form}"\n'
            'defect = "unserved_form"\n'
            'owner_milestone = "M002"\n'
            'reason = "injected defect: the exemption names no route"\n'
        )
        path.write_text(text.rstrip("\n") + "\n" + block, encoding="utf-8")

    def inject_duplicate_builtin_row(tree: Path) -> None:
        path = tree / TUI_COMMAND_PATH
        text = path.read_text(encoding="utf-8")
        marker = '            Command::new("/help",'
        injection = (
            '            Command::new("/help-copy", CommandCategory::System, '
            'CommandAction::Builtin(BuiltinSlashAction::Help))\n'
            '                .with_description("Injected duplicate action"),\n'
        )
        if marker not in text:
            raise AssertionError("could not locate /help row")
        path.write_text(text.replace(marker, injection + marker, 1), encoding="utf-8")

    def inject_unlisted_stub(tree: Path) -> None:
        path = tree / "crates/codegg-tui/src/commands/help.rs"
        text = path.read_text(encoding="utf-8")
        marker = "pub(crate) fn dispatch_help(app: &mut App) {"
        if marker not in text:
            raise AssertionError("could not locate help handler")
        text = text.replace(
            marker,
            marker + '\n    let _guard_injected_stub = "default (no suffix)";',
            1,
        )
        path.write_text(text, encoding="utf-8")

    def inject_unclassified_action_arm(tree: Path) -> None:
        path = tree / TUI_COMMAND_PATH
        text = path.read_text(encoding="utf-8")
        old = "CommandAction::Builtin(BuiltinSlashAction::Help)"
        if old not in text:
            raise AssertionError("could not locate /help action")
        path.write_text(text.replace(old, "CommandAction::UnclassifiedTestAction", 1), encoding="utf-8")

    def change_composer_name_to_unknown(tree: Path) -> None:
        path = tree / TUI_COMMAND_PATH
        text = path.read_text(encoding="utf-8")
        old = 'Command::new("/help",'
        if old not in text:
            raise AssertionError("could not locate /help row")
        path.write_text(text.replace(old, 'Command::new("/unlisted-help",', 1), encoding="utf-8")

    def inject_unknown_milestone(tree: Path) -> None:
        """Exempt one now-unserved form under a milestone that does not exist.

        The rule reads the owner of every entry, so the case has to have an
        entry to misattribute. The live manifest may hold none, so the case
        injects the exemption it needs rather than editing one that happens
        to be there.
        """
        command_id, form = remove_one_served_effect(tree, only_without_route=True)
        path = tree / EXEMPTION_PATH
        text = path.read_text(encoding="utf-8")
        block = (
            "\n[[exemption]]\n"
            f'id = "{command_id}"\n'
            f'form = "{form}"\n'
            'defect = "unserved_form"\n'
            'owner_milestone = "M999"\n'
            'reason = "injected defect: the owner milestone does not exist"\n'
        )
        path.write_text(text.rstrip("\n") + "\n" + block, encoding="utf-8")

    def append_catalog_form(
        text: str,
        command_id: str,
        form: str,
        required: bool,
        hint: str = "",
        source: str | None = None,
    ) -> str:
        marker = f'command_id: "{command_id}",'
        descriptor = text.index(marker)
        forms = text.index("forms: &[", descriptor)
        closing = text.index("],", forms)
        argument_required = str(required).lower()
        source_line = (
            f"                    argument_source: Some(ArgumentSource::{source}),\n"
            if source is not None
            else ""
        )
        injected = (
            "\n                CommandForm {\n"
            f'                    form: "{form}",\n'
            "                    kind: CommandKind::FrontendEffect,\n"
            f'                    argument_hint: "{hint}",\n'
            f"                    argument_required: {argument_required},\n"
            '                    summary: "Injected guard form",\n'
            "                    capability: None,\n"
            f"{source_line}"
            "                },\n"
        )
        return text[:closing] + injected + text[closing:]

    def inject_unlisted_hyphenated_name(tree: Path) -> None:
        path = tree / CATALOG_PATH
        text = path.read_text(encoding="utf-8")
        old = 'name: "/help",'
        if old not in text:
            raise AssertionError("could not locate /help catalog name")
        path.write_text(text.replace(old, 'name: "/help-extra",', 1), encoding="utf-8")

    def inject_duplicate_command_path(tree: Path) -> None:
        """Declare one form path twice, so two rows claim one path."""
        path = tree / CATALOG_PATH
        text = path.read_text(encoding="utf-8")
        text = append_catalog_form(text, "help", "guard-dup", False)
        text = append_catalog_form(text, "help", "guard-dup", False)
        path.write_text(text, encoding="utf-8")

    def inject_unreachable_nested_form(tree: Path) -> None:
        path = tree / CATALOG_PATH
        text = path.read_text(encoding="utf-8")
        text = append_catalog_form(text, "models", "guard-parent", True)
        text = append_catalog_form(text, "models", "guard-parent child", False)
        path.write_text(text, encoding="utf-8")

    def inject_source_without_a_hint(tree: Path) -> None:
        """A source on a form that accepts no argument (ADR-0077)."""
        path = tree / CATALOG_PATH
        text = path.read_text(encoding="utf-8")
        text = append_catalog_form(
            text, "models", "guard-source", False, source="WorktreeNames"
        )
        path.write_text(text, encoding="utf-8")

    def inject_retired_alias(tree: Path) -> None:
        path = tree / CATALOG_PATH
        text = path.read_text(encoding="utf-8")
        descriptor = text.index('command_id: "help",')
        aliases = text.index("aliases: &[],", descriptor)
        text = text[:aliases] + text[aliases:].replace(
            "aliases: &[],", 'aliases: &["/plugins"],', 1
        )
        path.write_text(text, encoding="utf-8")

    case(
        "a hyphenated top-level name missing from the recorded allowlist",
        inject_unlisted_hyphenated_name,
        "hyphenated top-level name",
    )
    case(
        "a form path declared twice",
        inject_duplicate_command_path,
        "duplicate command path",
    )
    case(
        "a form nested beneath an argument-required form",
        inject_unreachable_nested_form,
        "unreachable form",
    )
    case(
        "a retired spelling restored as a catalog alias",
        inject_retired_alias,
        "retired command spelling",
    )
    case(
        "a declared argument source on a form with no argument hint",
        inject_source_without_a_hint,
        "has no argument_hint",
    )

    case(
        "a catalog command whose TUI row is missing from the catalog",
        drop_catalog_command,
        "has no catalog identity",
    )
    case(
        "a TUI description that drifted from the catalog",
        drift_tui_description,
        "describes itself as",
    )
    case(
        "a TUI row the catalog does not know",
        drop_tui_row,
        "the TUI never dispatches",
    )
    case(
        "a composer row with an unclassifiable CommandAction arm",
        inject_unclassified_action_arm,
        "unclassified CommandAction arm",
    )
    case(
        "a composer row whose name is not a catalog identity",
        change_composer_name_to_unknown,
        "no catalog identity",
    )
    case(
        "an effect-table entry naming a frontend-effect form",
        effect_table_names_frontend_form,
        "frontend-effect form",
    )
    # The renderer writes single-quoted strings, so the rule is proved
    # against the quoting style a reviewer would actually use, and against
    # the extensions the renderer actually uses.
    case(
        "a renderer command list written with single quotes in a .tsx file",
        renderer_command_list_single_quoted_tsx,
        "commands_single_quoted_tsx.tsx: the renderer holds the command name",
    )
    case(
        "a renderer command list written with single quotes in a .ts file",
        renderer_command_list_single_quoted_ts,
        "commands_single_quoted_ts.ts: the renderer holds the command name",
    )
    case(
        "a renderer command list written with double quotes in a .tsx file",
        renderer_command_list_double_quoted_tsx,
        "commands_double_quoted_tsx.tsx: the renderer holds the command name",
    )
    case(
        "a renderer command list written with a template literal",
        renderer_command_list_template_literal_tsx,
        "commands_template_literal_tsx.tsx: the renderer holds the command name",
    )
    case(
        "a CoreRequest variant that carries a command outside the catalog",
        extra_command_variant,
        "carries a command outside the catalog",
    )
    case(
        "B1 a served daemon-effect form removed from the effect table",
        remove_one_served_effect,
        "B1 unserved DaemonEffect form",
    )
    case(
        "B2 an unserved form with no named execution route",
        inject_unserved_form_without_route,
        "B2 execution path",
    )
    case(
        "B3 a duplicate Builtin action with a different description",
        inject_duplicate_builtin_row,
        "B3 duplicate identity row",
    )
    case(
        "B4 a new acknowledged stub in a handler",
        inject_unlisted_stub,
        "B4 acknowledged stub",
    )
    case(
        "an exemption assigned to a nonexistent milestone",
        inject_unknown_milestone,
        "unknown owner_milestone",
    )

    if failures:
        for failure in failures:
            print(f"SELF-TEST FAILURE: {failure}", file=sys.stderr)
        return 2
    print("self-test passed: 20 injected defect classes were all rejected")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test(REPO_ROOT)
    findings = check_real_tree(REPO_ROOT)
    if findings:
        print("command catalog ownership violations:", file=sys.stderr)
        for finding in findings:
            print(f"  - {finding}", file=sys.stderr)
        return 1
    print("command catalog ownership: clean")
    return 0


if __name__ == "__main__":
    sys.exit(main())
