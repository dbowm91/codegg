#!/usr/bin/env python3
"""Guard session/conversation refusals through recorded TUI toast dispositions.

The refusal surface is the closed set of TUI toast and info/dialog sinks. A
Rust-aware scan follows direct literals, local bindings (including a binding
initialized by a bare no-argument call to an indexed same-file helper), and simple helper
functions whose direct returned string literal is called in a sink argument. It also
traces bounded `ComposerTargetStart::Refused(binding)` and deferred
`ComposerTargetOutcome::Refused(binding)` flows to `ComposerRefusal` Display literals.
Nested sink calls are attributed to their innermost
containing function. This is deliberately not general Rust dataflow or name resolution;
other cross-file helpers and computed return values are not resolved. The TOML manifest
records the disposition for each emitting function and subject. New, changed, and stale
entries fail; removed refusals remain as tombstones.

Run without arguments to check, with --report to list the observed constructor
set and dispositions, with --write --decisions FILE to rewrite the manifest
from reviewed new/retire/rewrite decisions, or with --self-test to exercise the
guard contract.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tempfile
import tomllib
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE_ROOT = ROOT / "crates" / "codegg-tui" / "src"
MANIFEST_PATH = ROOT / "docs" / "refusal-disposition.toml"
SCHEMA_VERSION = 1

# The UI sinks are deliberately fixed in code; adding one requires a guard
# change and cannot be authorized by the manifest.
TOAST_CONSTRUCTORS = ("add", "alert", "error", "info", "success", "warn", "warning")
DIALOG_CONSTRUCTORS = (
    "open_info_dialog",
    "show_short_or_info",
    "InfoDialog::new",
    "ConfirmDialog::new",
)
CONSTRUCTORS = tuple(
    ["toast." + name for name in TOAST_CONSTRUCTORS] + list(DIALOG_CONSTRUCTORS)
)
SUBJECT_PATTERNS = {
    "session": re.compile(r"\bsessions?\b", re.IGNORECASE),
    "conversation": re.compile(r"\bconversations?\b", re.IGNORECASE),
    "project": re.compile(r"\bprojects?\b", re.IGNORECASE),
}
TRANSPORT_PATTERN = re.compile(r"\b(?:connection|channel|transport)\b", re.IGNORECASE)
TAB_CAPACITY_PATTERN = re.compile(r"\b(?:tab capacity|tab limit)\b", re.IGNORECASE)
TRANSPORT_SITE = (
    "crates/codegg-tui/src/commands/shell.rs",
    "submit_shell_ask_standalone",
)
DISPOSITIONS = {
    "binds-on-demand",
    "data-state",
    "authorization",
    "transport",
    "removed",
    "TabCapacity",
}
ENTRY_KEYS = {"path", "symbol", "subject", "messages", "disposition", "rule"}
HEADER_KEYS = {"schema-version", "allowed-constructors"}

sys.path.insert(0, str(ROOT / "scripts"))
from rust_test_scan import _match_brace, scan_source  # noqa: E402

# Inventory each direct toast constructor and the shared info/dialog sinks.
TOAST_CALL_RE = r"(?:\.toasts\s*\.\s*|\bToast\s*::\s*)(?P<toast>" + "|".join(
    sorted(TOAST_CONSTRUCTORS, key=len, reverse=True)
) + r")\s*\("
CALL_RE = re.compile(
    TOAST_CALL_RE
    + r"|\b(?P<app_dialog>open_info_dialog|show_short_or_info)\s*\("
    + r"|\b(?P<widget_dialog>InfoDialog\s*::\s*new|ConfirmDialog\s*::\s*new)\s*\("
)
BINDING_RE = re.compile(
    r"\b(?P<kind>let\s+(?:mut\s+)?|const\s+|static\s+(?:mut\s+)?)"
    r"(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*(?::[^=;]+)?="
)
IDENTIFIER_RE = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
CALL_IDENTIFIER_RE = re.compile(r"\b([A-Za-z_][A-Za-z0-9_]*)\s*\(")
SIMPLE_HELPER_CALL_RE = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)\(\)")
COMPOSER_REFUSAL_DISPLAY_RE = re.compile(r"\bimpl\s+(?:std::fmt::)?Display\s+for\s+ComposerRefusal\b")
COMPOSER_REFUSED_BINDING_RE = re.compile(
    r"\bComposerTargetStart\s*::\s*Refused\s*\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*\)"
)
DEFERRED_REFUSED_BINDING_RE = re.compile(
    r"\bComposerTargetOutcome\s*::\s*Refused\s*\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*\)"
)
# These are the stable refusal variants at the ComposerTargetStart boundary.
# ResolutionInProgress is operation/data state: refusing the duplicate action
# preserves the already pending lookup and its continuation, not tab capacity.
COMPOSER_REFUSAL_DISPOSITIONS = {
    "NoProject": "data-state",
    "TabCapacity": "TabCapacity",
    "WorkspaceUnavailable": "data-state",
    "ResolutionInProgress": "data-state",
}
COMPOSER_REFUSAL_VARIANT_RE = re.compile(r"\bSelf::([A-Za-z_][A-Za-z0-9_]*)\s*=>")
FN_RE = re.compile(
    r"(?:^|\n)[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?"
    r"(?:unsafe\s+)?(?:extern\s+\"C\"\s+)?fn\s+([A-Za-z0-9_]+)"
)
CFG_TEST_MOD_RE = re.compile(r"#\[cfg\(test\)\]\s*(?:pub\s+)?mod\s+[A-Za-z0-9_]+\s*\{")


class ManifestError(Exception):
    """The manifest cannot be used to enforce the refusal contract."""


@dataclass(frozen=True)
class Candidate:
    path: str
    symbol: str
    subject: str
    messages: tuple[str, ...]
    constructors: tuple[str, ...]

    @property
    def key(self) -> tuple[str, str, str, tuple[str, ...]]:
        return (self.path, self.symbol, self.subject, self.messages)

    @property
    def location(self) -> tuple[str, str, str]:
        return (self.path, self.symbol, self.subject)


def test_spans(mask: str) -> list[tuple[int, int]]:
    spans = []
    for match in CFG_TEST_MOD_RE.finditer(mask):
        open_index = mask.find("{", match.start(), match.end())
        if open_index < 0:
            continue
        end = _match_brace(mask, open_index)
        if end > open_index:
            spans.append((match.start(), end))
    return spans


def matching_paren(mask: str, open_index: int) -> int:
    depth = 0
    for index in range(open_index, len(mask)):
        if mask[index] == "(":
            depth += 1
        elif mask[index] == ")":
            depth -= 1
            if depth == 0:
                return index
    raise ManifestError("unclosed warning/error toast call at source offset {}".format(open_index))


def function_spans(mask: str) -> list[tuple[int, int, str]]:
    matches = list(FN_RE.finditer(mask))
    spans = []
    for index, match in enumerate(matches):
        limit = matches[index + 1].start() if index + 1 < len(matches) else len(mask)
        open_index = mask.find("{", match.end(), limit)
        if open_index < 0:
            continue
        end = _match_brace(mask, open_index)
        if end > open_index:
            spans.append((match.start(), end, match.group(1)))
    return spans


def statement_end(mask: str, start: int, limit: int) -> int:
    stack = []
    closing = {")": "(", "]": "[", "}": "{"}
    for index in range(start, limit):
        char = mask[index]
        if char in "([{":
            stack.append(char)
        elif char in ")]}":
            if stack and stack[-1] == closing[char]:
                stack.pop()
        elif char == ";" and not stack:
            return index
    return limit


def binding_values(
    mask: str,
    scanned,
    match: re.Match,
    limit: int,
    helper_returns: dict[str, set[str]],
) -> tuple[set[str], set[str]]:
    start = match.end()
    end = statement_end(mask, start, limit)
    literals = {
        literal.content.strip()
        for literal in scanned.literals
        if start <= literal.start < end and literal.kind in ("string", "raw_string")
    }
    initializer = "".join(mask[start:end].split())
    helper_call = SIMPLE_HELPER_CALL_RE.fullmatch(initializer)
    if helper_call:
        literals.update(helper_returns.get(helper_call.group(1), set()))
    references = set(IDENTIFIER_RE.findall(mask[start:end]))
    references.discard(match.group("name"))
    return literals, references


def collect_bindings(
    mask: str,
    scanned,
    start: int,
    end: int,
    helper_returns: dict[str, set[str]],
) -> dict[str, tuple[set[str], set[str]]]:
    return {
        match.group("name"): binding_values(mask, scanned, match, end, helper_returns)
        for match in BINDING_RE.finditer(mask, start, end)
    }


def simple_return_literal(mask: str, scanned, start: int, end: int) -> str | None:
    """Resolve a direct literal-return expression, not arbitrary Rust dataflow."""
    literals = [
        literal
        for literal in scanned.literals
        if start <= literal.start < end and literal.kind in ("string", "raw_string")
    ]
    if len(literals) != 1:
        return None
    literal = literals[0]
    expression = mask[start:end]
    local_start = literal.start - start
    local_end = literal.end - start
    expression = expression[:local_start] + "LITERAL" + expression[local_end:]
    compact = "".join(expression.split())
    if compact not in {
        "LITERAL",
        "LITERAL.into()",
        "LITERAL.to_string()",
        "LITERAL.to_owned()",
        "String::from(LITERAL)",
    }:
        return None
    value = literal.content.strip()
    return value or None


def trailing_expression_start(mask: str, start: int, end: int) -> int:
    stack = []
    closing = {")": "(", "]": "[", "}": "{"}
    last_semicolon = start
    for index in range(start + 1, end):
        char = mask[index]
        if char in "([{":
            stack.append(char)
        elif char in ")]}":
            if stack and stack[-1] == closing[char]:
                stack.pop()
        elif char == ";" and not stack:
            last_semicolon = index
    return last_semicolon + 1


def returned_helper_literals(mask: str, scanned, functions) -> dict[str, set[str]]:
    """Index simple literal return values by function name for sink-call resolution."""
    helpers: dict[str, set[str]] = {}
    for function_start, function_end, name in functions:
        body_open = mask.find("{", function_start, function_end + 1)
        if body_open < 0:
            continue
        values = set()
        for returned in re.finditer(r"\breturn\b", mask[body_open + 1 : function_end]):
            expression_start = body_open + 1 + returned.end()
            expression_end = statement_end(mask, expression_start, function_end)
            value = simple_return_literal(mask, scanned, expression_start, expression_end)
            if value is not None:
                values.add(value)
        tail_start = trailing_expression_start(mask, body_open, function_end)
        tail = simple_return_literal(mask, scanned, tail_start, function_end)
        if tail is not None:
            values.add(tail)
        if values:
            helpers.setdefault(name, set()).update(values)
    return helpers


def resolve_literals(
    mask: str,
    scanned,
    start: int,
    end: int,
    bindings: dict[str, tuple[set[str], set[str]]],
    helper_returns: dict[str, set[str]],
) -> set[str]:
    result = {
        literal.content.strip()
        for literal in scanned.literals
        if start <= literal.start < end and literal.kind in ("string", "raw_string")
    }
    pending = IDENTIFIER_RE.findall(mask[start:end])
    visited = set()
    while pending:
        name = pending.pop()
        if name in visited:
            continue
        visited.add(name)
        bound = bindings.get(name)
        if bound is None:
            continue
        literals, references = bound
        result.update(literals)
        pending.extend(references)
    for call in CALL_IDENTIFIER_RE.finditer(mask[start:end]):
        result.update(helper_returns.get(call.group(1), set()))
    return {message for message in result if message}


def composer_refusal_display_messages(mask: str, scanned) -> dict[str, set[str]]:
    """Map each ComposerRefusal Display arm to its literal user-facing text."""
    variants: dict[str, set[str]] = {}
    for impl in COMPOSER_REFUSAL_DISPLAY_RE.finditer(mask):
        open_index = mask.find("{", impl.end())
        if open_index < 0:
            continue
        end = _match_brace(mask, open_index)
        if end <= open_index:
            continue
        arms = [
            arm
            for arm in COMPOSER_REFUSAL_VARIANT_RE.finditer(mask, open_index, end)
        ]
        for index, arm in enumerate(arms):
            arm_end = arms[index + 1].start() if index + 1 < len(arms) else end
            messages = {
                literal.content.strip()
                for literal in scanned.literals
                if arm.end() < literal.start < arm_end
                and literal.kind in ("string", "raw_string")
                and literal.content.strip()
            }
            if messages:
                variants.setdefault(arm.group(1), set()).update(messages)
    return variants


def composer_refusal_disposition_groups(variants: dict[str, set[str]]) -> dict[str, set[str]]:
    """Split typed display text by its reviewed refusal semantics; unknown variants fail closed."""
    unknown = set(variants) - set(COMPOSER_REFUSAL_DISPOSITIONS)
    if unknown:
        raise ManifestError(
            "ComposerRefusal variant(s) need an explicit reviewed disposition: {}".format(
                ", ".join(sorted(unknown))
            )
        )
    groups: dict[str, set[str]] = {}
    for variant, messages in variants.items():
        disposition = COMPOSER_REFUSAL_DISPOSITIONS[variant]
        groups.setdefault(disposition, set()).update(messages)
    return groups


def has_composer_refusal_display_flow(mask: str, start: int, end: int) -> bool:
    """Recognize only the refused-enum binding converted with to_string in one function."""
    body = mask[start:end]
    for refused in COMPOSER_REFUSED_BINDING_RE.finditer(body):
        binding = re.escape(refused.group(1))
        if re.search(r"\b" + binding + r"\s*\.\s*to_string\s*\(\s*\)", body[refused.end() :]):
            return True
    return False


def has_deferred_composer_refusal_flow(mask: str, start: int, end: int) -> bool:
    """Recognize a deferred refusal only when its exact binding reaches an error toast."""
    body = mask[start:end]
    for refused in DEFERRED_REFUSED_BINDING_RE.finditer(body):
        binding = re.escape(refused.group(1))
        if re.search(
            r"\.\s*toasts\s*\.\s*error\s*\(\s*&\s*" + binding + r"\s*\)",
            body[refused.end() :],
        ):
            return True
    return False


def scan_text(
    path: str, text: str, composer_refusal_messages: dict[str, set[str]] | None = None
) -> list[Candidate]:
    """Find session/conversation messages emitted through known TUI sinks."""
    scanned = scan_source(text)
    mask = scanned.mask()
    if composer_refusal_messages is None:
        composer_refusal_messages = composer_refusal_display_messages(mask, scanned)
    composer_refusal_groups = composer_refusal_disposition_groups(composer_refusal_messages)
    all_composer_refusal_messages = {
        message for messages in composer_refusal_groups.values() for message in messages
    }
    tests = test_spans(mask)
    functions = function_spans(mask)
    helper_returns = returned_helper_literals(mask, scanned, functions)
    global_bindings = {}
    for match in BINDING_RE.finditer(mask):
        if not match.group("kind").startswith(("const", "static")):
            continue
        if any(start <= match.start() < end for start, end, _ in functions + [(a, b, "") for a, b in tests]):
            continue
        global_bindings[match.group("name")] = binding_values(
            mask, scanned, match, len(mask), helper_returns
        )
    local_bindings = {
        (start, end): collect_bindings(mask, scanned, start, end, helper_returns)
        for start, end, _ in functions
    }
    groups: dict[tuple[str, str, str], dict[str, set[str]]] = {}
    composer_groups: dict[tuple[str, str, str, str], dict[str, set[str]]] = {}
    for call in CALL_RE.finditer(mask):
        offset = call.start()
        if any(start <= offset < end for start, end in tests):
            continue
        open_index = call.end() - 1
        close_index = matching_paren(mask, open_index)
        function = next(
            (span for span in reversed(functions) if span[0] <= offset < span[1]),
            None,
        )
        symbol = function[2] if function else "<module>"
        bindings = dict(global_bindings)
        if function:
            bindings.update(local_bindings[(function[0], function[1])])
        direct_literals = resolve_literals(
            mask, scanned, open_index + 1, close_index, bindings, helper_returns
        )
        refusal_flow = bool(
            function
            and (
                has_composer_refusal_display_flow(mask, function[0], function[1])
                or has_deferred_composer_refusal_flow(mask, function[0], function[1])
            )
        )
        literals = set(direct_literals)
        if refusal_flow:
            literals.update(all_composer_refusal_messages)
        toast = call.group("toast")
        app_dialog = call.group("app_dialog")
        widget_dialog = call.group("widget_dialog")
        if toast:
            constructor = "toast." + toast
        elif app_dialog:
            constructor = app_dialog
        else:
            constructor = re.sub(r"\s*::\s*", "::", widget_dialog)
        subjects = [
            subject
            for subject, pattern in SUBJECT_PATTERNS.items()
            if any(pattern.search(message) for message in literals)
        ]
        if path == TRANSPORT_SITE[0] and symbol == TRANSPORT_SITE[1]:
            if any(TRANSPORT_PATTERN.search(message) for message in literals):
                subjects.append("transport")
        for subject in subjects:
            pattern = SUBJECT_PATTERNS.get(subject, TRANSPORT_PATTERN)
            direct_matching = {
                message for message in direct_literals if pattern.search(message)
            }
            if direct_matching:
                group = groups.setdefault((path, symbol, subject), {})
                group.setdefault(constructor, set()).update(direct_matching)
            if refusal_flow:
                for disposition, messages in composer_refusal_groups.items():
                    matching = {message for message in messages if pattern.search(message)}
                    if matching:
                        group = composer_groups.setdefault(
                            (path, symbol, subject, disposition), {}
                        )
                        group.setdefault(constructor, set()).update(matching)

    candidates = [
        Candidate(
            site_path,
            symbol,
            subject,
            tuple(sorted({message for values in constructors.values() for message in values})),
            tuple(sorted(constructors)),
        )
        for (site_path, symbol, subject), constructors in groups.items()
    ]
    candidates.extend(
        Candidate(
            site_path,
            symbol,
            subject,
            tuple(sorted({message for values in constructors.values() for message in values})),
            tuple(sorted(constructors)),
        )
        for (site_path, symbol, subject, _disposition), constructors in composer_groups.items()
    )
    return sorted(candidates, key=lambda candidate: candidate.key)


def scan_tree() -> list[Candidate]:
    sources = []
    for path in sorted(SOURCE_ROOT.rglob("*.rs")):
        try:
            text = path.read_text(encoding="utf-8")
        except OSError as exc:
            raise ManifestError("cannot read {}: {}".format(path, exc)) from exc
        sources.append((path, text))
    composer_refusal_messages: dict[str, set[str]] = {}
    for _, text in sources:
        scanned = scan_source(text)
        for variant, messages in composer_refusal_display_messages(scanned.mask(), scanned).items():
            composer_refusal_messages.setdefault(variant, set()).update(messages)
    composer_refusal_disposition_groups(composer_refusal_messages)
    candidates = []
    for path, text in sources:
        candidates.extend(
            scan_text(path.relative_to(ROOT).as_posix(), text, composer_refusal_messages)
        )
    return candidates


def entry_key(entry: dict) -> tuple[str, str, str, tuple[str, ...]]:
    return (
        entry["path"],
        entry["symbol"],
        entry["subject"],
        tuple(sorted(entry["messages"])),
    )


def disposition_error(messages: list[str], disposition: str) -> str | None:
    names_capacity = any(TAB_CAPACITY_PATTERN.search(message) for message in messages)
    if names_capacity and disposition != "TabCapacity":
        return "tab-capacity messages require the TabCapacity disposition"
    if disposition == "TabCapacity" and not names_capacity:
        return "TabCapacity requires a message that names tab capacity"
    return None


def load_manifest(path: Path = MANIFEST_PATH) -> list[dict]:
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except OSError as exc:
        raise ManifestError("cannot read {}: {}".format(path, exc)) from exc
    except tomllib.TOMLDecodeError as exc:
        raise ManifestError("{} is not valid TOML: {}".format(path, exc)) from exc
    unknown = set(data) - HEADER_KEYS - {"site"}
    if unknown:
        raise ManifestError("unknown top-level key(s): {}".format(", ".join(sorted(unknown))))
    if data.get("schema-version") != SCHEMA_VERSION:
        raise ManifestError("schema-version must be {}".format(SCHEMA_VERSION))
    constructors = data.get("allowed-constructors")
    if not isinstance(constructors, list) or set(constructors) != set(CONSTRUCTORS):
        raise ManifestError(
            "allowed-constructors must exactly match the guard's closed set: {}".format(
                ", ".join(CONSTRUCTORS)
            )
        )
    entries = data.get("site")
    if not isinstance(entries, list) or not entries:
        raise ManifestError("manifest must contain at least one [[site]]")
    validate_entries(entries)
    return entries


def validate_entries(entries: list[dict]) -> None:
    seen = set()
    for index, entry in enumerate(entries):
        if not isinstance(entry, dict):
            raise ManifestError("site[{}] must be a table".format(index))
        missing = ENTRY_KEYS - set(entry)
        extra = set(entry) - ENTRY_KEYS
        if missing or extra:
            raise ManifestError(
                "site[{}] keys mismatch (missing: {}; extra: {})".format(
                    index, ", ".join(sorted(missing)), ", ".join(sorted(extra))
                )
            )
        if not isinstance(entry["path"], str) or not entry["path"].startswith(
            "crates/codegg-tui/src/"
        ):
            raise ManifestError("site[{}] path must be under crates/codegg-tui/src".format(index))
        if not isinstance(entry["symbol"], str) or not entry["symbol"]:
            raise ManifestError("site[{}] symbol must be non-empty".format(index))
        if entry["subject"] not in {*SUBJECT_PATTERNS, "transport"}:
            raise ManifestError("site[{}] has unknown subject {!r}".format(index, entry["subject"]))
        if entry["disposition"] not in DISPOSITIONS:
            raise ManifestError(
                "site[{}] has unknown disposition {!r}".format(index, entry["disposition"])
            )
        if not isinstance(entry["rule"], str) or not entry["rule"].strip():
            raise ManifestError("site[{}] rule must be non-empty".format(index))
        if (
            not isinstance(entry["messages"], list)
            or not entry["messages"]
            or any(not isinstance(message, str) or not message for message in entry["messages"])
        ):
            raise ManifestError("site[{}] messages must be a non-empty string array".format(index))
        # Tombs record the historical message; only active entries carry a
        # disposition that must agree with the message's semantics.
        if entry["disposition"] != "removed":
            semantic_error = disposition_error(entry["messages"], entry["disposition"])
            if semantic_error:
                raise ManifestError("site[{}] {}".format(index, semantic_error))
            if entry["disposition"] == "TabCapacity" and entry["subject"] != "project":
                raise ManifestError(
                    "site[{}] TabCapacity must have subject = 'project'".format(index)
                )
        key = entry_key(entry)
        if key in seen:
            raise ManifestError("duplicate site entry: {}".format(key[:3]))
        seen.add(key)


def check(entries: list[dict], candidates: list[Candidate]) -> list[str]:
    failures = []
    recorded = {entry_key(entry): entry for entry in entries}
    observed = {candidate.key: candidate for candidate in candidates}
    locations: dict[tuple[str, str, str], list[Candidate]] = {}
    for candidate in candidates:
        locations.setdefault(candidate.location, []).append(candidate)
        if candidate.key not in recorded:
            failures.append(
                "unrecorded {} refusal: {}::{} -- messages: {}".format(
                    candidate.subject,
                    candidate.path,
                    candidate.symbol,
                    " | ".join(candidate.messages),
                )
            )
    for key, entry in recorded.items():
        candidate = observed.get(key)
        if entry["disposition"] == "removed":
            if candidate is not None:
                failures.append(
                    "removed refusal is back: {}::{} ({})".format(
                        entry["path"], entry["symbol"], entry["subject"]
                    )
                )
            else:
                old_messages = set(entry["messages"])
                for current in locations.get(key[:3], []):
                    if old_messages.intersection(current.messages):
                        failures.append(
                            "removed refusal is back: {}::{} ({})".format(
                                entry["path"], entry["symbol"], entry["subject"]
                            )
                        )
                        break
            continue
        if candidate is None:
            failures.append(
                "stale refusal entry: {}::{} ({})".format(
                    entry["path"], entry["symbol"], entry["subject"]
                )
            )
    return failures


def report(entries: list[dict], candidates: list[Candidate]) -> str:
    recorded = {entry_key(entry): entry for entry in entries}
    rows = ["constructor-set\t" + ",".join(CONSTRUCTORS)]
    for candidate in sorted(candidates, key=lambda item: item.key):
        entry = recorded.get(candidate.key)
        disposition = entry["disposition"] if entry else "UNRECORDED"
        rows.append(
            "{}\t{}\t{}\t{}\t{}\t{}".format(
                candidate.path,
                candidate.symbol,
                candidate.subject,
                disposition,
                ",".join(candidate.constructors),
                " | ".join(candidate.messages),
            )
        )
    for entry in sorted(entries, key=entry_key):
        if entry["disposition"] == "removed":
            rows.append(
                "{}\t{}\t{}\tremoved\t-\t{}".format(
                    entry["path"],
                    entry["symbol"],
                    entry["subject"],
                    " | ".join(entry["messages"]),
                )
            )
    return "\n".join(rows)



# --- Sanctioned manifest writer ---------------------------------------------


def _toml_string(value: str) -> str:
    return json.dumps(value, ensure_ascii=False)


def _manifest_preamble(path: Path) -> str:
    raw = path.read_text(encoding="utf-8")
    marker = "[[site]]"
    index = raw.find(marker)
    if index < 0:
        raise ManifestError("{} has no [[site]] entries".format(path))
    return raw[:index].rstrip("\n") + "\n"


def _load_writer_decisions(
    path: Path | None,
) -> tuple[list[dict], list[dict], list[dict]]:
    """Load reviewed new, retire, and rewrite decisions for --write."""
    if path is None:
        return [], [], []
    try:
        raw = path.read_text(encoding="utf-8")
    except OSError as exc:
        raise ManifestError("cannot read decisions {}: {}".format(path, exc)) from exc
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise ManifestError("{} is not valid JSON: {}".format(path, exc)) from exc
    if not isinstance(data, dict):
        raise ManifestError(
            "{} must be a JSON object with new, retire, and rewrite lists".format(path)
        )
    extra = set(data) - {"new", "retire", "rewrite"}
    if extra:
        raise ManifestError("decisions has unknown key(s): {}".format(", ".join(sorted(extra))))
    new_items = data.get("new", [])
    retire_items = data.get("retire", [])
    rewrite_items = data.get("rewrite", [])
    if (
        not isinstance(new_items, list)
        or not isinstance(retire_items, list)
        or not isinstance(rewrite_items, list)
    ):
        raise ManifestError("decisions new, retire, and rewrite must be lists")
    new_required = {"path", "symbol", "subject", "messages", "disposition", "rule"}
    retire_required = {"path", "symbol", "subject", "messages", "rule"}
    rewrite_required = {
        "path",
        "symbol",
        "subject",
        "old_messages",
        "messages",
        "disposition",
        "rule",
    }
    new_decisions: list[dict] = []
    retire_decisions: list[dict] = []
    rewrite_decisions: list[dict] = []
    for index, item in enumerate(new_items):
        if not isinstance(item, dict):
            raise ManifestError("new[{}] must be an object".format(index))
        missing = new_required - set(item)
        extra_keys = set(item) - new_required
        if missing or extra_keys:
            raise ManifestError(
                "new[{}] keys mismatch (missing: {}; extra: {})".format(
                    index, ", ".join(sorted(missing)), ", ".join(sorted(extra_keys))
                )
            )
        _validate_refusal_decision(item, "new[{}]".format(index), allow_removed=False)
        new_decisions.append(item)
    for index, item in enumerate(retire_items):
        if not isinstance(item, dict):
            raise ManifestError("retire[{}] must be an object".format(index))
        missing = retire_required - set(item)
        extra_keys = set(item) - retire_required
        if missing or extra_keys:
            raise ManifestError(
                "retire[{}] keys mismatch (missing: {}; extra: {})".format(
                    index, ", ".join(sorted(missing)), ", ".join(sorted(extra_keys))
                )
            )
        _validate_refusal_decision(item, "retire[{}]".format(index), allow_removed=True)
        retire_decisions.append(item)
    for index, item in enumerate(rewrite_items):
        if not isinstance(item, dict):
            raise ManifestError("rewrite[{}] must be an object".format(index))
        missing = rewrite_required - set(item)
        extra_keys = set(item) - rewrite_required
        if missing or extra_keys:
            raise ManifestError(
                "rewrite[{}] keys mismatch (missing: {}; extra: {})".format(
                    index, ", ".join(sorted(missing)), ", ".join(sorted(extra_keys))
                )
            )
        old_messages = item["old_messages"]
        if (
            not isinstance(old_messages, list)
            or not old_messages
            or any(not isinstance(message, str) or not message for message in old_messages)
        ):
            raise ManifestError(
                "rewrite[{}] old_messages must be a non-empty string array".format(index)
            )
        if sorted(old_messages) == sorted(item["messages"]):
            raise ManifestError(
                "rewrite[{}] does not change the recorded messages".format(index)
            )
        _validate_refusal_decision(
            {key: value for key, value in item.items() if key != "old_messages"},
            "rewrite[{}]".format(index),
            allow_removed=False,
        )
        rewrite_decisions.append(item)
    return new_decisions, retire_decisions, rewrite_decisions


def _validate_refusal_decision(item: dict, label: str, *, allow_removed: bool) -> None:
    if not isinstance(item["path"], str) or not item["path"].startswith("crates/codegg-tui/src/"):
        raise ManifestError("{} path must be under crates/codegg-tui/src".format(label))
    if not isinstance(item["symbol"], str) or not item["symbol"]:
        raise ManifestError("{} symbol must be non-empty".format(label))
    if item["subject"] not in {*SUBJECT_PATTERNS, "transport"}:
        raise ManifestError("{} has unknown subject {!r}".format(label, item["subject"]))
    if (
        not isinstance(item["messages"], list)
        or not item["messages"]
        or any(not isinstance(message, str) or not message for message in item["messages"])
    ):
        raise ManifestError("{} messages must be a non-empty string array".format(label))
    if not isinstance(item["rule"], str) or not item["rule"].strip():
        raise ManifestError("{} rule must be non-empty".format(label))
    if "disposition" in item:
        if item["disposition"] not in DISPOSITIONS:
            raise ManifestError("{} has unknown disposition {!r}".format(label, item["disposition"]))
        if not allow_removed and item["disposition"] == "removed":
            raise ManifestError("{} may not use disposition removed".format(label))
        semantic = disposition_error(item["messages"], item["disposition"])
        if semantic:
            raise ManifestError("{}: {}".format(label, semantic))
        if item["disposition"] == "TabCapacity" and item["subject"] != "project":
            raise ManifestError("{} TabCapacity must have subject = 'project'".format(label))


def _decision_key(item: dict) -> tuple[str, str, str, tuple[str, ...]]:
    return (
        item["path"],
        item["symbol"],
        item["subject"],
        tuple(sorted(item["messages"])),
    )


def _insert_refusal_by_path(entries: list[dict], entry: dict) -> None:
    index = len(entries)
    for offset, existing in enumerate(entries):
        if existing["path"] == entry["path"]:
            index = offset + 1
    if index == len(entries):
        for offset, existing in enumerate(entries):
            if existing["path"] > entry["path"]:
                index = offset
                break
    entries.insert(index, entry)


def sync_entries(
    entries: list[dict],
    candidates: list[Candidate],
    new_decisions: list[dict],
    retire_decisions: list[dict],
    rewrite_decisions: list[dict] | None = None,
) -> tuple[list[dict], dict]:
    """Reconcile a refusal manifest with observed sites and reviewed decisions."""
    if rewrite_decisions is None:
        rewrite_decisions = []
    recorded = {entry_key(entry): entry for entry in entries}
    observed = {candidate.key: candidate for candidate in candidates}
    for entry in entries:
        if entry["disposition"] != "removed":
            continue
        old_messages = set(entry["messages"])
        for candidate in candidates:
            if candidate.key == entry_key(entry) or (
                candidate.location == (entry["path"], entry["symbol"], entry["subject"])
                and old_messages.intersection(candidate.messages)
            ):
                raise ManifestError(
                    "refusing to resurrect tombstoned refusal {}::{} ({})".format(
                        entry["path"], entry["symbol"], entry["subject"]
                    )
                )

    new_by_key: dict[tuple[str, str, str, tuple[str, ...]], dict] = {}
    for decision in new_decisions:
        key = _decision_key(decision)
        if key in new_by_key:
            raise ManifestError(
                "duplicate new decision for {}::{} ({})".format(key[0], key[1], key[2])
            )
        if key not in observed or key in recorded:
            raise ManifestError(
                "new decision for {}::{} ({}) names no unrecorded refusal".format(
                    key[0], key[1], key[2]
                )
            )
        new_by_key[key] = decision
    retire_by_key: dict[tuple[str, str, str, tuple[str, ...]], dict] = {}
    for decision in retire_decisions:
        key = _decision_key(decision)
        if key in retire_by_key:
            raise ManifestError(
                "duplicate retire decision for {}::{} ({})".format(key[0], key[1], key[2])
            )
        recorded_entry = recorded.get(key)
        if (
            recorded_entry is None
            or recorded_entry["disposition"] == "removed"
            or key in observed
        ):
            raise ManifestError(
                "retire decision for {}::{} ({}) names no stale active entry".format(
                    key[0], key[1], key[2]
                )
            )
        retire_by_key[key] = decision

    rewrite_replacements: dict[tuple[str, str, str, tuple[str, ...]], dict] = {}
    rewrite_new_keys: set[tuple[str, str, str, tuple[str, ...]]] = set()
    for decision in rewrite_decisions:
        old_key = (
            decision["path"],
            decision["symbol"],
            decision["subject"],
            tuple(sorted(decision["old_messages"])),
        )
        new_key = _decision_key(decision)
        if old_key == new_key:
            raise ManifestError(
                "rewrite decision for {}::{} ({}) does not change the recorded messages".format(
                    old_key[0], old_key[1], old_key[2]
                )
            )
        if old_key in rewrite_replacements:
            raise ManifestError(
                "duplicate rewrite decision for {}::{} ({})".format(
                    old_key[0], old_key[1], old_key[2]
                )
            )
        recorded_entry = recorded.get(old_key)
        if recorded_entry is None or recorded_entry["disposition"] == "removed":
            raise ManifestError(
                "rewrite decision for {}::{} ({}) names no active recorded entry".format(
                    old_key[0], old_key[1], old_key[2]
                )
            )
        if old_key in observed:
            raise ManifestError(
                "rewrite decision for {}::{} ({}) names an entry that is still emitted".format(
                    old_key[0], old_key[1], old_key[2]
                )
            )
        if old_key in retire_by_key:
            raise ManifestError(
                "rewrite decision for {}::{} ({}) conflicts with a retire decision".format(
                    old_key[0], old_key[1], old_key[2]
                )
            )
        if new_key in recorded or new_key in new_by_key or new_key in rewrite_new_keys:
            raise ManifestError(
                "rewrite decision for {}::{} ({}) targets an already-recorded or newly declared refusal".format(
                    new_key[0], new_key[1], new_key[2]
                )
            )
        if new_key not in observed:
            raise ManifestError(
                "rewrite decision for {}::{} ({}) names no observed replacement refusal".format(
                    new_key[0], new_key[1], new_key[2]
                )
            )
        rewrite_new_keys.add(new_key)
        rewrite_replacements[old_key] = {
            "path": decision["path"],
            "symbol": decision["symbol"],
            "subject": decision["subject"],
            "messages": sorted(decision["messages"]),
            "disposition": decision["disposition"],
            "rule": decision["rule"],
        }

    retired_map: dict[tuple[str, str, str, tuple[str, ...]], dict] = {}
    remaining_stale: list[dict] = []
    for entry in entries:
        key = entry_key(entry)
        if entry["disposition"] == "removed":
            continue
        if key in observed:
            continue
        if key in rewrite_replacements:
            continue
        if key in retire_by_key:
            replacement = dict(entry)
            replacement["disposition"] = "removed"
            replacement["rule"] = retire_by_key[key]["rule"]
            retired_map[key] = replacement
        else:
            remaining_stale.append(entry)

    new_entries: list[dict] = []
    unrecorded_keys: list[tuple[str, str, str, tuple[str, ...]]] = []
    for key in sorted(observed):
        if key in recorded or key in rewrite_new_keys:
            continue
        if key in new_by_key:
            decision = new_by_key[key]
            new_entries.append(
                {
                    "path": decision["path"],
                    "symbol": decision["symbol"],
                    "subject": decision["subject"],
                    "messages": sorted(decision["messages"]),
                    "disposition": decision["disposition"],
                    "rule": decision["rule"],
                }
            )
        else:
            unrecorded_keys.append(key)

    stale_by_location: dict[tuple[str, str, str], list[dict]] = {}
    for entry in remaining_stale:
        stale_by_location.setdefault(
            (entry["path"], entry["symbol"], entry["subject"]), []
        ).append(entry)
    unrecorded_by_location: dict[tuple[str, str, str], list[tuple[str, str, str, tuple[str, ...]]]] = {}
    for key in unrecorded_keys:
        unrecorded_by_location.setdefault(key[:3], []).append(key)

    paired_map: dict[tuple[str, str, str, tuple[str, ...]], dict] = {}
    for location in sorted(set(stale_by_location) | set(unrecorded_by_location)):
        stale_at = stale_by_location.get(location, [])
        unrecorded_at = unrecorded_by_location.get(location, [])
        if stale_at and not unrecorded_at:
            raise ManifestError(
                "stale refusal(s) at {}::{} ({}) need --decisions retire".format(*location)
            )
        if unrecorded_at and not stale_at:
            raise ManifestError(
                "unrecorded refusal(s) at {}::{} ({}) need reviewed --decisions new: {}".format(
                    location[0],
                    location[1],
                    location[2],
                    " | ".join(
                        " / ".join(observed[key].messages) for key in unrecorded_at
                    ),
                )
            )
        if len(stale_at) != 1 or len(unrecorded_at) != 1:
            raise ManifestError(
                "ambiguous refusal drift at {}::{} ({}): {} stale, {} unrecorded; supply --decisions".format(
                    location[0], location[1], location[2], len(stale_at), len(unrecorded_at)
                )
            )
        entry = stale_at[0]
        candidate = observed[unrecorded_at[0]]
        replacement = dict(entry)
        replacement["messages"] = list(candidate.messages)
        semantic = disposition_error(
            replacement["messages"], replacement["disposition"]
        )
        if semantic:
            raise ManifestError(
                "paired refusal {}::{} ({}) has incompatible disposition: {}".format(
                    entry["path"], entry["symbol"], entry["subject"], semantic
                )
            )
        replacement_key = entry_key(replacement)
        if replacement_key in recorded and replacement_key != entry_key(entry):
            raise ManifestError(
                "paired refusal would duplicate recorded entry {}::{} ({})".format(
                    entry["path"], entry["symbol"], entry["subject"]
                )
            )
        paired_map[entry_key(entry)] = replacement

    final: list[dict] = []
    for entry in entries:
        key = entry_key(entry)
        if key in paired_map:
            final.append(paired_map[key])
        elif key in retired_map:
            final.append(retired_map[key])
        elif key in rewrite_replacements:
            continue
        else:
            final.append(dict(entry))
    appended = list(new_entries) + [
        rewrite_replacements[key] for key in sorted(rewrite_replacements)
    ]
    for entry in sorted(appended, key=lambda item: (item["path"], item["symbol"], item["subject"], tuple(item["messages"]))):
        _insert_refusal_by_path(final, entry)
    failures = check(final, candidates)
    if failures:
        raise ManifestError(
            "writer refuses to emit an invalid manifest: {}".format("; ".join(failures))
        )
    try:
        validate_entries(final)
    except ManifestError as exc:
        raise ManifestError(
            "writer refuses to emit an invalid manifest: {}".format(exc)
        ) from exc
    return final, {
        "paired": len(paired_map),
        "retired": len(retired_map),
        "added": len(new_entries),
        "rewritten": len(rewrite_replacements),
    }


def _render_manifest(preamble: str, entries: list[dict]) -> str:
    lines = [preamble.rstrip("\n"), ""]
    for entry in entries:
        lines.append("[[site]]")
        lines.append("path = {}".format(_toml_string(entry["path"])))
        lines.append("symbol = {}".format(_toml_string(entry["symbol"])))
        lines.append("subject = {}".format(_toml_string(entry["subject"])))
        lines.append(
            "messages = [{}]".format(
                ", ".join(_toml_string(message) for message in entry["messages"])
            )
        )
        lines.append("disposition = {}".format(_toml_string(entry["disposition"])))
        lines.append("rule = {}".format(_toml_string(entry["rule"])))
        lines.append("")
    return "\n".join(lines).rstrip("\n") + "\n"


def write_manifest(manifest_path: Path, decisions_path: Path | None) -> dict:
    """Rewrite the manifest as the sanctioned writer; never invent a disposition."""
    entries = load_manifest(manifest_path)
    candidates = scan_tree()
    new_decisions, retire_decisions, rewrite_decisions = _load_writer_decisions(
        decisions_path
    )
    synced, summary = sync_entries(
        entries, candidates, new_decisions, retire_decisions, rewrite_decisions
    )
    preamble = _manifest_preamble(manifest_path)
    rendered = _render_manifest(preamble, synced)
    temporary = manifest_path.with_name(manifest_path.name + ".tmp")
    temporary.write_text(rendered, encoding="utf-8")
    temporary.replace(manifest_path)
    return summary


def _writer_self_test() -> list[str]:
    """Prove the sanctioned writer updates structure without inventing dispositions."""
    failures: list[str] = []
    path = "crates/codegg-tui/src/fixture.rs"

    def entry(symbol: str, subject: str, messages: list[str], disposition: str, rule: str) -> dict:
        return {
            "path": path,
            "symbol": symbol,
            "subject": subject,
            "messages": list(messages),
            "disposition": disposition,
            "rule": rule,
        }

    def candidate(symbol: str, subject: str, messages: list[str]) -> Candidate:
        return Candidate(path, symbol, subject, tuple(sorted(messages)), ("toast.warning",))

    entries = [
        entry(
            "paired",
            "session",
            ["The old session message is no longer emitted."],
            "data-state",
            "paired rule",
        ),
        entry(
            "retire",
            "conversation",
            ["The retired conversation refusal is gone."],
            "data-state",
            "old rule",
        ),
        entry(
            "tomb",
            "session",
            ["The deleted refusal stays deleted."],
            "removed",
            "deleted; carried elsewhere",
        ),
    ]
    candidates = [
        candidate("paired", "session", ["The reworded session message is refused."]),
        candidate("added", "project", ["The new project refusal is emitted."]),
    ]
    new_decisions = [
        {
            "path": path,
            "symbol": "added",
            "subject": "project",
            "messages": ["The new project refusal is emitted."],
            "disposition": "data-state",
            "rule": "the project is missing from the current projection",
        }
    ]
    retire_decisions = [
        {
            "path": path,
            "symbol": "retire",
            "subject": "conversation",
            "messages": ["The retired conversation refusal is gone."],
            "rule": "removed; the shared resolver now reports the conversation as unavailable",
        }
    ]
    final: list[dict] = []
    try:
        final, summary = sync_entries(entries, candidates, new_decisions, retire_decisions)
        lookup = {entry_key(item): item for item in final}
        paired = lookup.get(
            (path, "paired", "session", ("The reworded session message is refused.",))
        )
        if (
            paired is None
            or paired["disposition"] != "data-state"
            or paired["rule"] != "paired rule"
        ):
            failures.append(
                "writer did not update a reworded refusal while preserving its disposition"
            )
        if (path, "added", "project", ("The new project refusal is emitted.",)) not in lookup:
            failures.append("writer did not apply a reviewed new-site decision")
        retired = lookup.get(
            (path, "retire", "conversation", ("The retired conversation refusal is gone.",))
        )
        if (
            retired is None
            or retired["disposition"] != "removed"
            or "shared resolver" not in retired["rule"]
        ):
            failures.append("writer did not tombstone a retired refusal with its reviewed rule")
        tomb = lookup.get((path, "tomb", "session", ("The deleted refusal stays deleted.",)))
        if tomb is None or tomb["disposition"] != "removed":
            failures.append("writer dropped an existing tombstone")
        if summary != {"paired": 1, "retired": 1, "added": 1, "rewritten": 0}:
            failures.append("writer summary was {}".format(summary))
    except ManifestError as exc:
        failures.append("writer rejected a clean update: {}".format(exc))

    try:
        sync_entries(entries, candidates, [], retire_decisions)
        failures.append("writer accepted a new refusal without a decision")
    except ManifestError as exc:
        if "need reviewed --decisions new" not in str(exc):
            failures.append("writer missing-new-decision error was unexpected: {}".format(exc))
    try:
        sync_entries(entries, [candidates[0]], [], [])
        failures.append("writer accepted a stale refusal without a retire decision")
    except ManifestError as exc:
        if "need --decisions retire" not in str(exc):
            failures.append("writer missing-retire-decision error was unexpected: {}".format(exc))

    resurrecting = entries + [
        entry("revive", "session", ["A tombstoned refusal returns."], "removed", "deleted earlier")
    ]
    try:
        sync_entries(
            resurrecting,
            candidates + [candidate("revive", "session", ["A tombstoned refusal returns."])],
            new_decisions,
            retire_decisions,
        )
        failures.append("writer resurrected a tombstoned refusal")
    except ManifestError as exc:
        if "resurrect" not in str(exc):
            failures.append("writer resurrection error was unexpected: {}".format(exc))

    capacity_entries = [
        entry(
            "capacity_retire",
            "project",
            ["Project tab limit reached ({}). Close another tab to open this project."],
            "TabCapacity",
            "capacity rule",
        )
    ]
    capacity_retire = [
        {
            "path": path,
            "symbol": "capacity_retire",
            "subject": "project",
            "messages": [
                "Project tab limit reached ({}). Close another tab to open this project."
            ],
            "rule": "removed; capacity is now reported through the sheet error path",
        }
    ]
    try:
        capacity_final, _summary = sync_entries(
            capacity_entries, [], [], capacity_retire
        )
        if (
            len(capacity_final) != 1
            or capacity_final[0]["disposition"] != "removed"
            or "sheet error" not in capacity_final[0]["rule"]
        ):
            failures.append("writer did not tombstone a retired TabCapacity refusal")
        else:
            with tempfile.TemporaryDirectory() as raw_tmp:
                probe = Path(raw_tmp) / "capacity-tombstone.toml"
                probe.write_text(
                    _render_manifest(
                        "schema-version = 1\n"
                        'allowed-constructors = ["toast.add", "toast.alert", "toast.error", '
                        '"toast.info", "toast.success", "toast.warn", "toast.warning", '
                        '"open_info_dialog", "show_short_or_info", "InfoDialog::new", '
                        '"ConfirmDialog::new"]\n',
                        capacity_final,
                    ),
                    encoding="utf-8",
                )
                if check(load_manifest(probe), []):
                    failures.append("retired TabCapacity tombstone did not validate")
    except ManifestError as exc:
        failures.append("writer rejected a retired TabCapacity refusal: {}".format(exc))
    try:
        validate_entries(
            [
                entry(
                    "capacity_active",
                    "project",
                    ["Project tab limit reached ({}). Close another tab to open this project."],
                    "data-state",
                    "wrong",
                )
            ]
        )
        failures.append("active misclassified TabCapacity entry was not rejected")
    except ManifestError as exc:
        if "tab-capacity messages require" not in str(exc):
            failures.append(
                "active misclassified TabCapacity error was unexpected: {}".format(exc)
            )

    incompatible = [
        entry("capacity", "project", ["Old capacity text."], "data-state", "old rule"),
    ]
    try:
        sync_entries(
            incompatible,
            [
                candidate(
                    "capacity",
                    "project",
                    ["Project tab limit reached ({}). Close another tab to open this project."],
                )
            ],
            [],
            [],
        )
        failures.append("writer accepted a paired refusal with an incompatible disposition")
    except ManifestError as exc:
        if "incompatible disposition" not in str(exc):
            failures.append(
                "writer incompatible-disposition error was unexpected: {}".format(exc)
            )

    rewrite_entries = [
        entry("rewrite", "session", ["Old first refusal wording."], "data-state", "old first rule"),
        entry("rewrite", "session", ["Old second refusal wording."], "data-state", "old second rule"),
    ]
    rewrite_candidates = [
        candidate("rewrite", "session", ["New first refusal wording."]),
        candidate("rewrite", "session", ["New second refusal wording."]),
    ]
    rewrite_decisions = [
        {
            "path": path,
            "symbol": "rewrite",
            "subject": "session",
            "old_messages": ["Old first refusal wording."],
            "messages": ["New first refusal wording."],
            "disposition": "data-state",
            "rule": "reworded first refusal",
        },
        {
            "path": path,
            "symbol": "rewrite",
            "subject": "session",
            "old_messages": ["Old second refusal wording."],
            "messages": ["New second refusal wording."],
            "disposition": "data-state",
            "rule": "reworded second refusal",
        },
    ]
    try:
        rewritten_final, rewritten_summary = sync_entries(
            rewrite_entries, rewrite_candidates, [], [], rewrite_decisions
        )
        rewritten_lookup = {entry_key(item): item for item in rewritten_final}
        if (
            len(rewritten_final) != 2
            or rewritten_summary.get("rewritten") != 2
            or (path, "rewrite", "session", ("New first refusal wording.",))
            not in rewritten_lookup
            or (path, "rewrite", "session", ("Old first refusal wording.",))
            in rewritten_lookup
            or rewritten_lookup.get(
                (path, "rewrite", "session", ("New second refusal wording.",)), {}
            ).get("rule")
            != "reworded second refusal"
        ):
            failures.append(
                "writer did not apply reviewed rewrite decisions to a reworded location"
            )
    except ManifestError as exc:
        failures.append(
            "writer rejected a reworded location with rewrite decisions: {}".format(exc)
        )
    try:
        sync_entries(rewrite_entries, rewrite_candidates, [], [], [])
        failures.append("writer accepted ambiguous reworded refusals without rewrite decisions")
    except ManifestError as exc:
        if "ambiguous refusal drift" not in str(exc):
            failures.append("writer ambiguous-rewrite error was unexpected: {}".format(exc))
    try:
        rewrite_tombstone = rewrite_entries + [
            entry("gone", "session", ["Old withdrawn refusal."], "removed", "deleted")
        ]
        sync_entries(
            rewrite_tombstone,
            rewrite_candidates,
            [],
            [],
            rewrite_decisions
            + [
                {
                    "path": path,
                    "symbol": "gone",
                    "subject": "session",
                    "old_messages": ["Old withdrawn refusal."],
                    "messages": ["New replacement refusal."],
                    "disposition": "data-state",
                    "rule": "not allowed",
                }
            ],
        )
        failures.append("writer rewrote a tombstoned refusal")
    except ManifestError as exc:
        if "no active recorded entry" not in str(exc):
            failures.append("writer tombstone-rewrite error was unexpected: {}".format(exc))

    if final:
        preamble = (
            "schema-version = 1\n"
            'allowed-constructors = ["toast.add", "toast.alert", "toast.error", "toast.info", '
            '"toast.success", "toast.warn", "toast.warning", "open_info_dialog", '
            '"show_short_or_info", "InfoDialog::new", "ConfirmDialog::new"]\n'
        )
        with tempfile.TemporaryDirectory() as raw_tmp:
            probe = Path(raw_tmp) / "refusal-writer.toml"
            probe.write_text(_render_manifest(preamble, final), encoding="utf-8")
            try:
                loaded = load_manifest(probe)
                if check(loaded, candidates):
                    failures.append("rendered refusal manifest does not check clean")
            except ManifestError as exc:
                failures.append("rendered refusal manifest did not reload: {}".format(exc))
    return failures


def self_test() -> int:
    fixture = """\
enum ComposerRefusal { NoProject, TabCapacity, WorkspaceUnavailable, ResolutionInProgress }
enum ComposerTargetStart { Refused(ComposerRefusal), Ready }
enum ComposerTargetOutcome { Refused(String), Cancelled }
impl std::fmt::Display for ComposerRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoProject => f.write_str("No project selected; choose a project first."),
            Self::TabCapacity => write!(f, "Project tab limit reached ({}). Close another tab to open this project.", 16),
            Self::WorkspaceUnavailable => f.write_str("No unambiguous registered workspace and root are available for this project."),
            Self::ResolutionInProgress => f.write_str("A Workspace project lookup is still awaiting completion."),
        }
    }
}
pub fn composer_display_refusal(&mut self) {
    let target = ComposerTargetStart::Refused(ComposerRefusal::TabCapacity);
    if let ComposerTargetStart::Refused(refusal) = target {
        self.toasts.error(&refusal.to_string());
    }
}
pub fn deferred_prompt_capacity_resume(&mut self, outcome: ComposerTargetOutcome) {
    let error = match outcome {
        ComposerTargetOutcome::Refused(error) => error,
        ComposerTargetOutcome::Cancelled => "cancelled".to_string(),
    };
    self.toasts.error(&error);
}
pub fn bind_action(&mut self) {
    self.toasts.warning("A session will be created on demand.");
}
pub fn data_state(&mut self) {
    let message = format!("The session {} is not listed.", "active");
    self.toasts.error(&message);
}
pub fn authorization(&mut self) {
    self.toasts.warning("This session is not authorized.");
}
pub fn info_dialog(&mut self) {
    let lines = vec!["The conversation is not active.".to_string()];
    app.open_info_dialog(InfoType::Usage, lines);
}
pub fn short_info(&mut self) {
    let message = "A session is required.".to_string();
    app.show_short_or_info(InfoType::Usage, vec![message]);
}
pub fn project_scope(&mut self) {
    self.toasts.error("No project is selected; choose one in /projects.");
}
pub fn tab_capacity(&mut self) {
    self.toasts.error("Project tab limit reached (16). Close another tab to open this project.");
}
pub fn info_widget(&mut self) {
    let lines = vec!["Session report unavailable".to_string()];
    InfoDialog::new(theme, InfoType::Usage, lines);
}
pub fn confirm_dialog(&mut self) {
    let title = "Conversation unavailable".to_string();
    ConfirmDialog::new(title, "The session cannot proceed".to_string());
}
pub fn static_constructor(&mut self) {
    Toast::warning("Session state is unavailable.");
}
pub fn submit_shell_ask_standalone(&mut self) {
    self.toasts.warning("No daemon connection or remote channel is available.");
}
pub fn helper_return_and_nested(&mut self) {
    fn session_message() -> String { "A session is not bound".into() }
    self.toasts.error(session_message());
    fn nested_status() {
        self.toasts.info("A conversation is not active.");
    }
}
pub fn helper_return_binding(&mut self) {
    fn conversation_message() -> String { "A conversation is not bound".into() }
    let message = conversation_message();
    self.toasts.error(&message);
}
pub fn removed(&mut self) {
    self.toasts.warning("A conversation is not available.");
}
#[cfg(test)]
mod tests {
    fn assertion() {
        app.open_info_dialog(InfoType::Usage, vec!["A test session is not bound.".into()]);
    }
}
"""
    path = "crates/codegg-tui/src/commands/shell.rs"
    all_candidates = scan_text(path, fixture)
    expected = {
        ("composer_display_refusal", "project"),
        ("deferred_prompt_capacity_resume", "project"),
        ("bind_action", "session"),
        ("data_state", "session"),
        ("authorization", "session"),
        ("info_dialog", "conversation"),
        ("short_info", "session"),
        ("project_scope", "project"),
        ("tab_capacity", "project"),
        ("info_widget", "session"),
        ("confirm_dialog", "conversation"),
        ("confirm_dialog", "session"),
        ("static_constructor", "session"),
        ("helper_return_and_nested", "session"),
        ("helper_return_binding", "conversation"),
        ("nested_status", "conversation"),
        ("submit_shell_ask_standalone", "transport"),
        ("removed", "conversation"),
    }
    got = {(candidate.symbol, candidate.subject) for candidate in all_candidates}
    failures = []
    if got != expected:
        failures.append("fixture scan produced {} instead of {}".format(sorted(got), sorted(expected)))
    by_loc = {(candidate.symbol, candidate.subject): candidate for candidate in all_candidates}
    dispositions = {
        ("bind_action", "session"): "binds-on-demand",
        ("data_state", "session"): "data-state",
        ("authorization", "session"): "authorization",
        ("info_dialog", "conversation"): "data-state",
        ("short_info", "session"): "binds-on-demand",
        ("project_scope", "project"): "binds-on-demand",
        ("tab_capacity", "project"): "TabCapacity",
        ("info_widget", "session"): "data-state",
        ("confirm_dialog", "conversation"): "data-state",
        ("confirm_dialog", "session"): "data-state",
        ("static_constructor", "session"): "data-state",
        ("helper_return_and_nested", "session"): "data-state",
        ("helper_return_binding", "conversation"): "data-state",
        ("nested_status", "conversation"): "data-state",
        ("submit_shell_ask_standalone", "transport"): "transport",
        ("removed", "conversation"): "removed",
    }
    entries = []
    for location, disposition in dispositions.items():
        candidate = by_loc.get(location)
        messages = list(candidate.messages) if candidate else ["A conversation is not available."]
        entries.append({
            "path": path, "symbol": location[0], "subject": location[1],
            "messages": messages, "disposition": disposition, "rule": "fixture",
        })
    display_refusals = [
        candidate
        for candidate in all_candidates
        if candidate.symbol == "composer_display_refusal" and candidate.subject == "project"
    ]
    capacity_display = next(
        (candidate for candidate in display_refusals
         if any(TAB_CAPACITY_PATTERN.search(message) for message in candidate.messages)),
        None,
    )
    state_display = next(
        (candidate for candidate in display_refusals
         if "A Workspace project lookup is still awaiting completion." in candidate.messages),
        None,
    )
    if capacity_display is None:
        failures.append("ComposerRefusal TabCapacity display text was not traced separately")
    else:
        entries.append({
            "path": path, "symbol": capacity_display.symbol, "subject": capacity_display.subject,
            "messages": list(capacity_display.messages), "disposition": "TabCapacity", "rule": "fixture",
        })
    if state_display is None or not {
        "No project selected; choose a project first.",
        "No unambiguous registered workspace and root are available for this project.",
        "A Workspace project lookup is still awaiting completion.",
    }.issubset(state_display.messages):
        failures.append("ComposerRefusal data-state variants, including ResolutionInProgress, were not grouped")
    else:
        entries.append({
            "path": path, "symbol": state_display.symbol, "subject": state_display.subject,
            "messages": list(state_display.messages), "disposition": "data-state", "rule": "fixture",
        })
        if disposition_error(list(state_display.messages), "TabCapacity") is None:
            failures.append("ResolutionInProgress was accepted as TabCapacity without capacity semantics")
    deferred_refusals = [
        candidate for candidate in all_candidates
        if candidate.symbol == "deferred_prompt_capacity_resume" and candidate.subject == "project"
    ]
    deferred_capacity = next(
        (candidate for candidate in deferred_refusals if any(TAB_CAPACITY_PATTERN.search(message) for message in candidate.messages)),
        None,
    )
    deferred_state = next(
        (candidate for candidate in deferred_refusals if "A Workspace project lookup is still awaiting completion." in candidate.messages),
        None,
    )
    if deferred_capacity is None:
        failures.append("deferred ComposerTargetOutcome capacity refusal was not traced")
    else:
        entries.append({
            "path": path, "symbol": deferred_capacity.symbol, "subject": deferred_capacity.subject,
            "messages": list(deferred_capacity.messages), "disposition": "TabCapacity", "rule": "fixture",
        })
    if deferred_state is None:
        failures.append("deferred ComposerTargetOutcome data-state refusals were not traced")
    else:
        entries.append({
            "path": path, "symbol": deferred_state.symbol, "subject": deferred_state.subject,
            "messages": list(deferred_state.messages), "disposition": "data-state", "rule": "fixture",
        })
    without_deferred_sink = fixture.replace(
        "self.toasts.error(&error);", "self.toasts.error(\"offline\");", 1
    )
    if any(
        candidate.symbol == "deferred_prompt_capacity_resume"
        for candidate in scan_text(path, without_deferred_sink)
    ):
        failures.append("deferred ComposerTargetOutcome refusal flowed without its bound error sink")
    active = [candidate for candidate in all_candidates if candidate.symbol != "removed"]
    capacity = by_loc.get(("tab_capacity", "project"))
    if capacity is None:
        failures.append("TabCapacity fixture was not observed")
    else:
        if disposition_error(list(capacity.messages), "TabCapacity") is not None:
            failures.append("TabCapacity fixture was not accepted")
        if disposition_error(list(capacity.messages), "data-state") is None:
            failures.append("tab-capacity regression was not rejected as data-state")
    project = by_loc.get(("project_scope", "project"))
    if project is not None and disposition_error(list(project.messages), "TabCapacity") is None:
        failures.append("TabCapacity was accepted without a capacity message")
    expected_display_message = (
        "Project tab limit reached ({}). Close another tab to open this project."
    )
    if capacity_display is None or expected_display_message not in capacity_display.messages:
        failures.append("ComposerRefusal Display tab-capacity text was not traced through the refusal sink")
    elif disposition_error(list(capacity_display.messages), "data-state") is None:
        failures.append("ComposerRefusal Display tab-capacity text was accepted as data-state")
    if state_display is not None and disposition_error(list(state_display.messages), "data-state") is not None:
        failures.append("ComposerRefusal ResolutionInProgress was not accepted as data-state")
    without_binding_conversion = fixture.replace(
        "refusal.to_string()", "\"offline\".to_string()", 1
    )
    without_conversion_candidates = scan_text(path, without_binding_conversion)
    if any(
        candidate.symbol == "composer_display_refusal" and candidate.subject == "project"
        for candidate in without_conversion_candidates
    ):
        failures.append("ComposerRefusal Display flowed without the binding's .to_string()")
    if check(entries, active):
        failures.append("one or more disposition fixtures did not validate")
    reworded = scan_text(
        "crates/codegg-tui/src/commands/new_action.rs",
        'pub fn new_action(&mut self) { self.toasts.warning("This conversation cannot be acted on yet."); }',
    )
    if not any("unrecorded conversation refusal" in failure for failure in check(entries, active + reworded)):
        failures.append("a reworded refusal outside the old fragment list was not detected")
    reworded_project = scan_text(
        "crates/codegg-tui/src/commands/new_project_action.rs",
        'pub fn new_project_action(&mut self) { self.toasts.warning("The selected project is unavailable."); }',
    )
    if not any("unrecorded project refusal" in failure for failure in check(entries, active + reworded_project)):
        failures.append("a reworded project refusal was not detected")
    stale_entry = dict(entries[0])
    stale_entry["messages"] = ["A session is not available."]
    if not any("stale refusal entry" in failure for failure in check(entries + [stale_entry], active)):
        failures.append("a stale active entry was not detected")
    returned = scan_text(path, 'pub fn removed(&mut self) { self.toasts.warning("A conversation is not available."); }')
    removed_entry = [entry for entry in entries if entry["disposition"] == "removed"]
    if not any("removed refusal is back" in failure for failure in check(removed_entry, returned)):
        failures.append("a reintroduced tombstoned refusal was not detected")
    failures.extend(_writer_self_test())
    if failures:
        for failure in failures:
            print("SELF-TEST FAILED: " + failure, file=sys.stderr)
        return 1
    print("self-test passed: direct and deferred TabCapacity classification, binding, subjects, rewording, stale entries, tombstones, test exclusion, and sanctioned writer")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="session/conversation/project refusal dispositions")
    parser.add_argument("--report", action="store_true", help="print observed candidates and dispositions")
    parser.add_argument("--self-test", action="store_true", help="prove the guard bites")
    parser.add_argument(
        "--write",
        action="store_true",
        help="rewrite the manifest from the tree using reviewed new/retire/rewrite decisions",
    )
    parser.add_argument(
        "--decisions",
        type=Path,
        help="JSON object with reviewed new, retire, and rewrite decisions required by --write",
    )
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if args.write:
        try:
            summary = write_manifest(MANIFEST_PATH, args.decisions)
        except ManifestError as exc:
            print("refusal-disposition: {}".format(exc), file=sys.stderr)
            return 1
        print(
            "refusal-disposition written: {} paired, {} retired, {} added, {} rewritten".format(
                summary["paired"],
                summary["retired"],
                summary["added"],
                summary["rewritten"],
            )
        )
        return 0
    try:
        candidates = scan_tree()
        if args.report and not MANIFEST_PATH.exists():
            entries = []
        else:
            entries = load_manifest()
    except ManifestError as exc:
        print("refusal-disposition: {}".format(exc), file=sys.stderr)
        return 1
    if args.report:
        print(report(entries, candidates))
        return 0
    failures = check(entries, candidates)
    if failures:
        for failure in failures:
            print("refusal-disposition: {}".format(failure), file=sys.stderr)
        print(
            "refusal-disposition: {} problem(s); {} observed site(s), {} recorded entry(ies)".format(
                len(failures), len(candidates), len(entries)
            ),
            file=sys.stderr,
        )
        return 1
    print(
        "refusal-disposition ok: {} observed site(s), {} recorded entry(ies)".format(
            len(candidates), len(entries)
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
