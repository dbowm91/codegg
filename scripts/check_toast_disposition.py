#!/usr/bin/env python3
"""Guard: every TUI toast call site must carry an explicit disposition.

WHAT THIS GUARD DOES
    It enumerates the toast-emitting call sites in crates/codegg-tui/src and
    requires each one to be declared in docs/toast-disposition.toml. A call
    site is .toasts.<constructor>( -- the four level constructors and add --
    attributed to its enclosing fn and keyed by path, symbol and constructor.
    The manifest entry carries the site's disposition, the rule it satisfies,
    and the number of calls the entry covers.

    The guard fails on an unrecorded site (a call with no entry) and on a
    stale entry (an entry whose calls are gone), because a disposition
    manifest that only fails on the first half rots from the second: every
    deletion leaves a record claiming a site that no longer exists.

WHAT THIS GUARD DELIBERATELY DOES NOT DO
    It does not decide what a toast should be. It records what each site is,
    so the workstream that removes a class of toast does so as a reviewed
    manifest edit rather than an unreviewable diff. No entry authorizes
    anything.

    It does not scan Rust with a naive regex. A raw pattern matches lifetimes
    as character literals and .toasts. occurrences inside string literals and
    comments, and both errors are silent. The scanner blanks comments and
    string/char literals first, preserving offsets, then matches the call and
    attributes it to the enclosing function by offset.

    It does not scan crates/codegg-tui/tests: integration families assert the
    surface, they do not produce it. Unit-test code inside src is scanned and
    must carry disposition test -- a production site may not be laundered as
    test code, and test code may not be recorded as a product disposition.

USAGE
    python3 scripts/check_toast_disposition.py              # check the tree
    python3 scripts/check_toast_disposition.py --report     # observed sites as TSV
    python3 scripts/check_toast_disposition.py --write --decisions FILE  # rewrite the manifest
    python3 scripts/check_toast_disposition.py --self-test  # prove it bites
"""

from __future__ import annotations

import argparse
import bisect
import json
import re
import sys
import tempfile
import tomllib
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST_PATH = ROOT / "docs" / "toast-disposition.toml"
SOURCE_ROOT = ROOT / "crates" / "codegg-tui" / "src"
SOURCE_DIR_NAME = "crates/codegg-tui/src"

SCHEMA_VERSION = 1

# The constructor vocabulary. This is the guard's own closed set: a manifest
# cannot widen it, so a new toasts.announcement(...) fails even if the
# manifest names it.
CONSTRUCTORS = ("add", "alert", "error", "info", "success", "warn", "warning")

# Disposition vocabulary. removed is the one tombstone: the site is gone, the
# entry records what it was and which surface now carries the information.
DISPOSITIONS = {
    "alert": "announces an event the operator may have missed (rule 1)",
    "test": "test code asserting the notification surface",
    "removed": "deleted; count must be 0 and messages must record what went",
}

TOMBSTONE = "removed"
TEST = "test"
ALERT = "alert"

ENTRY_KEYS = {"path", "symbol", "constructor", "count", "disposition", "rule", "messages"}
HEADER_KEYS = {"schema-version", "allowed-constructors"}

MANIFEST_PREAMBLE = """# TUI notification surface -- toast disposition manifest.
#
# WHAT THIS FILE IS
#   A contract manifest for every toast-emitting call site in crates/codegg-tui/src.
#   A live production site is an alert: an event the operator may have missed
#   (operator rule 1). Unit-test code inside src carries test, and a deleted site
#   stays as a removed tombstone (count 0 and the messages it emitted). The
#   manifest is written only by scripts/check_toast_disposition.py --write
#   --decisions FILE; reviewed decisions re-dispose an existing production site
#   to alert or retire it to a removed tombstone.
#
# WHAT THIS FILE IS NOT
#   It is not a permission and it enables nothing. No entry authorizes a toast:
#   a newly emitting production site fails the guard until reviewed.
#
# KEY
#   path           repository-relative path under crates/codegg-tui/src
#   symbol         the enclosing fn at the call site; never a line number
#   constructor    the ToastManager constructor the site calls
#   count          calls this entry covers; a removed tombstone is count 0
#   disposition    alert | test | removed
#   rule           why the site is alert, or the surface that carries a removed
#                  site's information instead
#   messages       the source message expressions covered by the entry, refreshed
#                  by the writer from the tree; for a removed tombstone, what went
#
# DISPOSITION VOCABULARY
#   alert          announces an event the operator may miss (operator rule 1)
#   test           test code asserting the notification surface
#   removed        deleted; count is 0 and messages record what went
#
#   A live production site outside alert fails the guard; test code must carry
#   test; a removed entry is a tombstone and the guard fails if its calls return.
#   The writer refuses to resurrect or mutate a tombstone and accepts reviewed
#   transitions for existing production sites only.
#
# CONSTRUCTORS
#   The guard's own vocabulary is add, alert, error, info, success, warn and
#   warning. allowed-constructors is what the tree may use. A manifest cannot
#   widen the guard's vocabulary: a new constructor name is a guard edit, and a
#   constructor outside allowed-constructors fails the guard at the site."""

# .toasts may wrap before the dot: rustfmt puts the level call on its own line
# whenever the receiver expression is long, so 641 of this tree's 1142 sites
# are multi-line. A scanner that requires one line would miss more than half
# of them and still exit 0.
CALL_RE = re.compile(
    r"\.toasts\s*\.\s*(" + "|".join(sorted(CONSTRUCTORS, key=len, reverse=True)) + r")\s*\("
)

FN_RE = re.compile(
    r"(?:^|\n)[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?"
    r"(?:unsafe\s+)?(?:extern\s+\"C\"\s+)?fn\s+([A-Za-z0-9_]+)"
)

CFG_TEST_MOD_RE = re.compile(r"#\[cfg\(test\)\]\s*(?:pub\s+)?mod\s+[A-Za-z0-9_]+\s*\{")


@dataclass(frozen=True)
class Site:
    """One observed emitting call, attributed to its enclosing function."""

    path: str
    line: int
    symbol: str
    constructor: str
    message: str
    is_test: bool

    @property
    def key(self) -> tuple[str, str, str]:
        return (self.path, self.symbol, self.constructor)


class ManifestError(Exception):
    """The manifest is unreadable, or records something the vocabulary forbids."""


# A token that must be blanked before the call pattern runs. Order matters:
# a raw string is matched before the plain string that would stop at its first
# inner quote, and a char literal requires its closing quote so a lifetime is
# never mistaken for one.
TOKEN_RE = re.compile(
    r"//[^\n]*"
    r"|/\*[\s\S]*?\*/"
    r'|r(#*)"[\s\S]*?"\1'
    r'|"(?:\\[\s\S]|[^"\\])*"'
    r"|'(?:\\[\s\S]|[^'\\])'"
)


def _blank_token(match: re.Match) -> str:
    return re.sub(r"[^\n]", " ", match.group(0))


def blank_rust(src: str) -> str:
    """Return src with comments and string/char literals replaced by spaces.

    Offsets are preserved exactly, so a match offset in the result is the same
    offset in the original. Lifetimes are left alone: 'a is not a char
    literal, and treating it as one is the classic way this scan goes wrong.
    The substitution runs over tokens rather than characters: a per-character
    loop over this crate's 250 KB of source took 1.1 s, and the guard runs in
    verify.sh quick.
    """
    return TOKEN_RE.sub(_blank_token, src)


def test_regions(stripped: str) -> list[tuple[int, int]]:
    """Return the [start, end) offsets of every #[cfg(test)] mod body.

    A single trailing test module is the common shape, but not the only one: a
    file may carry a #[cfg(test)] mod fixtures in the middle. Treating
    everything after the first cfg(test) as test code would launder a
    production site that follows it.
    """
    regions: list[tuple[int, int]] = []
    for m in CFG_TEST_MOD_RE.finditer(stripped):
        open_idx = stripped.find("{", m.start(), m.end())
        if open_idx < 0:
            continue
        depth = 0
        i = open_idx
        while i < len(stripped):
            ch = stripped[i]
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    i += 1
                    break
            i += 1
        regions.append((m.start(), i))
    return regions


def _argument_text(src: str, stripped: str, open_idx: int) -> str:
    """Return the first argument's source text, whitespace-collapsed.

    The parenthesis match runs on the blanked text, where a ')' inside a
    string literal cannot close the call early; the slice itself comes from the
    original source, because a message recorded as blank spaces is not a record.
    """
    depth = 0
    i = open_idx
    n = len(stripped)
    while i < n:
        ch = stripped[i]
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                break
        i += 1
    body = re.sub(r"\s+", " ", src[open_idx + 1 : i]).strip()
    return body if len(body) <= 110 else body[:107] + "..."


def scan_source(path: str, src: str) -> list[Site]:
    """Scan one Rust file's text and return every emitting call site."""
    stripped = blank_rust(src)
    fn_offsets = [(m.start(), m.group(1)) for m in FN_RE.finditer(stripped)]
    regions = test_regions(stripped)
    newlines = [i for i, ch in enumerate(stripped) if ch == "\n"]
    sites: list[Site] = []
    for m in CALL_RE.finditer(stripped):
        offset = m.start()
        symbol = "<module>"
        for fn_offset, name in fn_offsets:
            if fn_offset > offset:
                break
            symbol = name
        sites.append(
            Site(
                path=path,
                line=bisect.bisect_left(newlines, offset) + 1,
                symbol=symbol,
                constructor=m.group(1),
                message=_argument_text(src, stripped, m.end() - 1),
                is_test=any(start <= offset < end for start, end in regions),
            )
        )
    return sites


def scan_tree(source_root: Path) -> list[Site]:
    """Scan every .rs file under source_root, paths relative to the repo."""
    sites: list[Site] = []
    for path in sorted(p for p in source_root.rglob("*.rs") if p.is_file()):
        try:
            src = path.read_text(encoding="utf-8")
        except OSError as exc:
            raise ManifestError("cannot read {}: {}".format(path, exc)) from exc
        rel = path.relative_to(source_root.parent.parent.parent).as_posix()
        sites.extend(scan_source(rel, src))
    return sites


def load_manifest(path: Path) -> tuple[dict, list[dict]]:
    """Parse the manifest, refusing an unknown schema version or unknown key."""
    try:
        raw = path.read_text(encoding="utf-8")
    except OSError as exc:
        raise ManifestError("cannot read {}: {}".format(path, exc)) from exc
    try:
        data = tomllib.loads(raw)
    except tomllib.TOMLDecodeError as exc:
        raise ManifestError("{} is not valid TOML: {}".format(path, exc)) from exc
    unknown = set(data) - HEADER_KEYS - {"site"}
    if unknown:
        raise ManifestError(
            "manifest has unknown top-level key(s) {}; allowed: {}".format(
                ", ".join(sorted(unknown)), ", ".join(sorted(HEADER_KEYS | {"site"}))
            )
        )
    version = data.get("schema-version")
    if version != SCHEMA_VERSION:
        raise ManifestError(
            "unknown schema-version {!r}; this guard understands {} only".format(
                version, SCHEMA_VERSION
            )
        )
    allowed = data.get("allowed-constructors")
    if not isinstance(allowed, list) or not allowed:
        raise ManifestError("allowed-constructors must be a non-empty array")
    for name in allowed:
        if name not in CONSTRUCTORS:
            raise ManifestError(
                "allowed-constructors names {!r}, which is not in the guard's vocabulary ({}); "
                "widening the vocabulary is a guard edit, not a manifest edit".format(
                    name, ", ".join(CONSTRUCTORS)
                )
            )
    entries = data.get("site")
    if not isinstance(entries, list) or not entries:
        raise ManifestError("manifest records no sites; an empty manifest enforces nothing")
    return (
        {"schema-version": version, "allowed-constructors": set(allowed)},
        entries,
    )


def _entry_key(entry: dict, index: int) -> tuple[str, str, str]:
    for key in ("path", "symbol", "constructor", "count", "disposition", "rule"):
        if key not in entry:
            raise ManifestError("site[{}] is missing {!r}".format(index, key))
    extra = set(entry) - ENTRY_KEYS
    if extra:
        raise ManifestError(
            "site[{}] has unknown key(s) {}".format(index, ", ".join(sorted(extra)))
        )
    path, symbol, ctor = entry["path"], entry["symbol"], entry["constructor"]
    if not isinstance(path, str) or not isinstance(symbol, str):
        raise ManifestError("site[{}] path and symbol must be strings".format(index))
    if not path.startswith(SOURCE_DIR_NAME + "/"):
        raise ManifestError(
            "site[{}] path {!r} is outside {}/; the manifest covers this crate's source "
            "only".format(index, path, SOURCE_DIR_NAME)
        )
    if ctor not in CONSTRUCTORS:
        raise ManifestError(
            "site[{}] constructor {!r} is not in the vocabulary ({})".format(
                index, ctor, ", ".join(CONSTRUCTORS)
            )
        )
    return (path, symbol, ctor)


def check(header: dict, entries: list[dict], sites: list[Site]) -> list[str]:
    """Return the failure list. Empty means the manifest matches the tree."""
    failures: list[str] = []
    allowed = header["allowed-constructors"]

    recorded: dict[tuple[str, str, str], dict] = {}
    for index, entry in enumerate(entries):
        key = _entry_key(entry, index)
        if key in recorded:
            failures.append("duplicate entry for {}:{} {}()".format(*key))
            continue
        disposition = entry["disposition"]
        if disposition not in DISPOSITIONS:
            failures.append(
                "site[{}] disposition {!r} is outside the vocabulary ({})".format(
                    index, disposition, ", ".join(sorted(DISPOSITIONS))
                )
            )
        rule = entry["rule"]
        if not isinstance(rule, str) or not rule.strip():
            failures.append(
                "site[{}] has an empty rule; a disposition without a reason is a guess".format(
                    index
                )
            )
        count = entry["count"]
        if not isinstance(count, int) or isinstance(count, bool) or count < 0:
            failures.append("site[{}] count must be a non-negative integer".format(index))
        elif disposition == TOMBSTONE and count != 0:
            failures.append(
                "site[{}] is a removed tombstone but count is {}; a removed site has no "
                "calls left".format(index, count)
            )
        elif disposition != TOMBSTONE and count == 0:
            failures.append(
                "site[{}] has count 0 but disposition {!r}; a deleted site is disposition "
                "'removed'".format(index, disposition)
            )
        messages = entry.get("messages")
        if disposition == TOMBSTONE:
            if not isinstance(messages, list) or not messages:
                failures.append(
                    "site[{}] is a removed tombstone with no messages; record what was "
                    "removed and what carries the information now".format(index)
                )
        elif messages is not None and not isinstance(messages, list):
            failures.append("site[{}] messages must be an array when present".format(index))
        recorded[key] = entry

    observed: dict[tuple[str, str, str], list[Site]] = {}
    for site in sites:
        observed.setdefault(site.key, []).append(site)

    for key in sorted(set(observed) | set(recorded)):
        path, symbol, ctor = key
        label = "{}:{} {}()".format(path, symbol, ctor)
        seen = observed.get(key, [])
        entry = recorded.get(key)
        if entry is None:
            failures.append(
                "unrecorded site: {} x{} (line {}) -- record its disposition in "
                "docs/toast-disposition.toml".format(
                    label, len(seen), ", ".join(str(s.line) for s in seen[:6])
                )
            )
            continue
        if ctor not in allowed:
            failures.append(
                "constructor not allowed: {} -- the manifest's allowed-constructors is "
                "{{{}}}".format(label, ", ".join(sorted(allowed)))
            )
        if entry["disposition"] == TOMBSTONE:
            if seen:
                failures.append(
                    "removed site is back: {} x{} -- the tombstone says it was deleted; "
                    "delete it again or change the disposition".format(label, len(seen))
                )
            continue
        if not seen:
            failures.append(
                "stale entry: {} records count {} but the tree has none -- delete the entry "
                "with the site it described".format(label, entry["count"])
            )
            continue
        if len(seen) != entry["count"]:
            failures.append(
                "count mismatch: {} records {} but the tree has {} (line {})".format(
                    label,
                    entry["count"],
                    len(seen),
                    ", ".join(str(s.line) for s in seen[:6]),
                )
            )
        all_test = all(s.is_test for s in seen)
        if all_test and entry["disposition"] != TEST:
            failures.append(
                "test code recorded as {!r}: {} -- test sites carry 'test'".format(
                    entry["disposition"], label
                )
            )
        if not all_test and entry["disposition"] == TEST:
            failures.append(
                "production site recorded as 'test': {} -- test disposition is for "
                "#[cfg(test)] code only".format(label)
            )
        if not all_test and entry["disposition"] not in (ALERT, TEST):
            failures.append(
                "live production site recorded as {!r}: {} -- live production sites carry "
                "'alert'".format(entry["disposition"], label)
            )

    return failures


def report(sites: list[Site]) -> str:
    """Return the observed surface as TSV."""
    grouped: dict[tuple[str, str, str], list[Site]] = {}
    for site in sites:
        grouped.setdefault(site.key, []).append(site)
    rows = ["path\tsymbol\tconstructor\tcount\ttest\tmessages"]
    for key in sorted(grouped):
        group = grouped[key]
        rows.append(
            "{}\t{}\t{}\t{}\t{}\t{}".format(
                key[0],
                key[1],
                key[2],
                len(group),
                "yes" if all(s.is_test for s in group) else "no",
                " | ".join(sorted({s.message for s in group}))[:300],
            )
        )
    return "\n".join(rows)



# --- Sanctioned manifest writer ---------------------------------------------


def _toml_string(value: str) -> str:
    """Render one TOML basic string without newlines or unescaped quotes."""
    return json.dumps(value, ensure_ascii=False)


def _render_header(header: dict) -> str:
    allowed = [name for name in CONSTRUCTORS if name in header["allowed-constructors"]]
    return (
        MANIFEST_PREAMBLE
        + "\n\nschema-version = {}\nallowed-constructors = [{}]\n".format(
            SCHEMA_VERSION, ", ".join(_toml_string(name) for name in allowed)
        )
    )


def _validate_decision_common(item: dict, label: str) -> None:
    if not isinstance(item["path"], str) or not item["path"].startswith(SOURCE_DIR_NAME + "/"):
        raise ManifestError("{} path must be under {}/".format(label, SOURCE_DIR_NAME))
    if not isinstance(item["symbol"], str) or not item["symbol"]:
        raise ManifestError("{} symbol must be non-empty".format(label))
    if item["constructor"] not in CONSTRUCTORS:
        raise ManifestError("{} constructor is outside the vocabulary".format(label))
    if not isinstance(item["rule"], str) or not item["rule"].strip():
        raise ManifestError("{} rule must be non-empty".format(label))


def _load_decisions(path: Path | None) -> tuple[list[dict], list[dict]]:
    """Load reviewed new-site decisions and existing-site transitions for --write."""
    if path is None:
        return [], []
    try:
        raw = path.read_text(encoding="utf-8")
    except OSError as exc:
        raise ManifestError("cannot read decisions {}: {}".format(path, exc)) from exc
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise ManifestError("{} is not valid JSON: {}".format(path, exc)) from exc
    if isinstance(data, list):
        new_items, transition_items = data, []
    elif isinstance(data, dict):
        extra = set(data) - {"new", "transitions"}
        if extra:
            raise ManifestError("decisions has unknown key(s): {}".format(", ".join(sorted(extra))))
        new_items = data.get("new", [])
        transition_items = data.get("transitions", [])
        if not isinstance(new_items, list) or not isinstance(transition_items, list):
            raise ManifestError("decisions new and transitions must be lists")
    else:
        raise ManifestError("{} must be a JSON object with new and transitions lists".format(path))
    new_required = {"path", "symbol", "constructor", "disposition", "rule"}
    new_decisions: list[dict] = []
    transitions: list[dict] = []
    for index, item in enumerate(new_items):
        if not isinstance(item, dict):
            raise ManifestError("new[{}] must be an object".format(index))
        missing = new_required - set(item)
        extra = set(item) - new_required
        if missing or extra:
            raise ManifestError(
                "new[{}] keys mismatch (missing: {}; extra: {})".format(
                    index, ", ".join(sorted(missing)), ", ".join(sorted(extra))
                )
            )
        _validate_decision_common(item, "new[{}]".format(index))
        if item["disposition"] != ALERT:
            raise ManifestError(
                "new[{}] disposition must be 'alert'; live production decisions use alert only".format(
                    index
                )
            )
        new_decisions.append(item)
    for index, item in enumerate(transition_items):
        if not isinstance(item, dict):
            raise ManifestError("transitions[{}] must be an object".format(index))
        required = set(new_required)
        if "messages" in item:
            required.add("messages")
        missing = required - set(item)
        extra = set(item) - required
        if missing or extra:
            raise ManifestError(
                "transitions[{}] keys mismatch (missing: {}; extra: {})".format(
                    index, ", ".join(sorted(missing)), ", ".join(sorted(extra))
                )
            )
        _validate_decision_common(item, "transitions[{}]".format(index))
        if item["disposition"] not in {ALERT, TOMBSTONE}:
            raise ManifestError(
                "transitions[{}] disposition must be 'alert' or 'removed', not {!r}".format(
                    index, item["disposition"]
                )
            )
        if item["disposition"] == TOMBSTONE:
            messages = item.get("messages")
            if (
                not isinstance(messages, list)
                or not messages
                or any(not isinstance(message, str) or not message for message in messages)
            ):
                raise ManifestError(
                    "transitions[{}] retired site requires non-empty messages".format(index)
                )
        elif "messages" in item:
            raise ManifestError(
                "transitions[{}] alert transition does not take messages".format(index)
            )
        transitions.append(item)
    return new_decisions, transitions


def _insert_by_path(entries: list[dict], entry: dict) -> None:
    """Place a new entry after the last entry with the same path."""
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
    header: dict,
    entries: list[dict],
    sites: list[Site],
    decisions: list[dict],
    transitions: list[dict] | None = None,
) -> tuple[list[dict], dict]:
    """Reconcile a manifest with observed sites without inventing dispositions."""
    if transitions is None:
        transitions = []
    observed: dict[tuple[str, str, str], list[Site]] = {}
    for site in sites:
        observed.setdefault(site.key, []).append(site)
    recorded: dict[tuple[str, str, str], dict] = {}
    for index, entry in enumerate(entries):
        key = _entry_key(entry, index)
        if key in recorded:
            raise ManifestError("duplicate entry for {}:{} {}()".format(*key))
        recorded[key] = entry

    decisions_by_key: dict[tuple[str, str, str], dict] = {}
    for decision in decisions:
        key = (decision["path"], decision["symbol"], decision["constructor"])
        if key in decisions_by_key:
            raise ManifestError("duplicate decision for {}:{} {}()".format(*key))
        if decision["constructor"] not in header["allowed-constructors"]:
            raise ManifestError(
                "decision for {}:{} {}() uses a constructor not allowed by the manifest".format(*key)
            )
        decisions_by_key[key] = decision

    transitions_by_key: dict[tuple[str, str, str], dict] = {}
    for transition in transitions:
        key = (transition["path"], transition["symbol"], transition["constructor"])
        if key in transitions_by_key:
            raise ManifestError("duplicate transition for {}:{} {}()".format(*key))
        if key in decisions_by_key:
            raise ManifestError(
                "site {}:{} {}() has both a new decision and a transition".format(*key)
            )
        recorded_entry = recorded.get(key)
        if recorded_entry is None:
            raise ManifestError("transition names no recorded site: {}:{} {}()".format(*key))
        if recorded_entry["disposition"] == TOMBSTONE:
            raise ManifestError("refusing to mutate tombstoned site {}:{} {}()".format(*key))
        if recorded_entry["disposition"] == TEST:
            raise ManifestError("transition names test-only site {}:{} {}()".format(*key))
        if transition["constructor"] not in header["allowed-constructors"]:
            raise ManifestError(
                "transition for {}:{} {}() uses a constructor not allowed by the manifest".format(
                    *key
                )
            )
        transitions_by_key[key] = transition

    kept: list[dict] = []
    dropped = 0
    updated = 0
    redisposed = 0
    retired = 0
    consumed_decisions: set[tuple[str, str, str]] = set()
    consumed_transitions: set[tuple[str, str, str]] = set()
    for index, entry in enumerate(entries):
        key = _entry_key(entry, index)
        seen = observed.get(key)
        if entry["disposition"] == TOMBSTONE:
            if seen:
                raise ManifestError(
                    "refusing to resurrect tombstoned site {}:{} {}()".format(*key)
                )
            kept.append(dict(entry))
            continue
        transition = transitions_by_key.get(key)
        if transition is not None and transition["disposition"] == ALERT and not seen:
            raise ManifestError(
                "transition to alert for {}:{} {}() names a stale site; retire it as removed".format(
                    *key
                )
            )
        if transition is not None and transition["disposition"] == TOMBSTONE and seen:
            raise ManifestError(
                "transition to removed for {}:{} {}() names a live site; delete the toast call first".format(
                    *key
                )
            )
        if not seen:
            if transition is not None:
                replacement = dict(entry)
                replacement["disposition"] = TOMBSTONE
                replacement["count"] = 0
                replacement["rule"] = transition["rule"]
                replacement["messages"] = sorted(transition["messages"])
                kept.append(replacement)
                consumed_transitions.add(key)
                retired += 1
            else:
                dropped += 1
            continue
        all_test = all(site.is_test for site in seen)
        if entry["disposition"] == TEST and not all_test:
            raise ManifestError(
                "site {}:{} {}() changed from test to production; review its disposition".format(
                    *key
                )
            )
        if entry["disposition"] != TEST and all_test:
            raise ManifestError(
                "site {}:{} {}() changed from production to test; review its disposition".format(
                    *key
                )
            )
        replacement = dict(entry)
        if transition is not None:
            if entry["disposition"] != ALERT:
                redisposed += 1
            replacement["disposition"] = ALERT
            replacement["rule"] = transition["rule"]
            consumed_transitions.add(key)
        if replacement["count"] != len(seen):
            replacement["count"] = len(seen)
            updated += 1
        observed_messages = sorted({site.message for site in seen})
        if replacement.get("messages") != observed_messages:
            replacement["messages"] = observed_messages
        kept.append(replacement)

    new_entries: list[dict] = []
    missing: list[str] = []
    for key in sorted(observed):
        if key in recorded:
            continue
        seen = observed[key]
        all_test = all(site.is_test for site in seen)
        if key in decisions_by_key:
            if all_test:
                raise ManifestError(
                    "decision for {}:{} {}() names test-only code; tests use disposition test".format(
                        *key
                    )
                )
            decision = decisions_by_key[key]
            consumed_decisions.add(key)
            new_entries.append(
                {
                    "path": key[0],
                    "symbol": key[1],
                    "constructor": key[2],
                    "count": len(seen),
                    "disposition": decision["disposition"],
                    "rule": decision["rule"],
                    "messages": sorted({site.message for site in seen}),
                }
            )
        elif all_test:
            new_entries.append(
                {
                    "path": key[0],
                    "symbol": key[1],
                    "constructor": key[2],
                    "count": len(seen),
                    "disposition": TEST,
                    "rule": "test code asserting the notification surface",
                    "messages": sorted({site.message for site in seen}),
                }
            )
        else:
            missing.append("{}:{} {}()".format(*key))
    if missing:
        raise ManifestError(
            "new production site(s) need reviewed --decisions: {}".format(", ".join(missing))
        )
    unused = sorted(set(decisions_by_key) - consumed_decisions)
    if unused:
        raise ManifestError(
            "decision(s) name no unrecorded production site: {}".format(
                ", ".join("{}:{} {}()".format(*key) for key in unused)
            )
        )
    unused_transitions = sorted(set(transitions_by_key) - consumed_transitions)
    if unused_transitions:
        raise ManifestError(
            "transition(s) name no reconciled site: {}".format(
                ", ".join("{}:{} {}()".format(*key) for key in unused_transitions)
            )
        )

    for entry in sorted(
        new_entries, key=lambda item: (item["path"], item["symbol"], item["constructor"])
    ):
        _insert_by_path(kept, entry)

    failures = check(header, kept, sites)
    if failures:
        raise ManifestError(
            "writer refuses to emit an invalid manifest: {}".format("; ".join(failures))
        )
    return kept, {
        "updated": updated,
        "dropped": dropped,
        "added": len(new_entries),
        "redisposed": redisposed,
        "retired": retired,
    }


def _render_manifest(preamble: str, entries: list[dict]) -> str:
    lines = [preamble.rstrip("\n"), ""]
    for entry in entries:
        lines.append("[[site]]")
        lines.append("path = {}".format(_toml_string(entry["path"])))
        lines.append("symbol = {}".format(_toml_string(entry["symbol"])))
        lines.append("constructor = {}".format(_toml_string(entry["constructor"])))
        lines.append("count = {}".format(entry["count"]))
        lines.append("disposition = {}".format(_toml_string(entry["disposition"])))
        lines.append("rule = {}".format(_toml_string(entry["rule"])))
        if "messages" in entry:
            lines.append(
                "messages = [{}]".format(
                    ", ".join(_toml_string(message) for message in entry["messages"])
                )
            )
        lines.append("")
    return "\n".join(lines).rstrip("\n") + "\n"


def write_manifest(
    manifest_path: Path, source_root: Path, decisions_path: Path | None
) -> dict:
    """Rewrite the manifest as the sanctioned writer; never invent a disposition."""
    header, entries = load_manifest(manifest_path)
    sites = scan_tree(source_root)
    new_decisions, transitions = _load_decisions(decisions_path)
    synced, summary = sync_entries(header, entries, sites, new_decisions, transitions)
    preamble = _render_header(header)
    rendered = _render_manifest(preamble, synced)
    temporary = manifest_path.with_name(manifest_path.name + ".tmp")
    temporary.write_text(rendered, encoding="utf-8")
    temporary.replace(manifest_path)
    return summary


# --- Self-test ---------------------------------------------------------------

FIXTURE_SOURCE = """\
pub fn save(&mut self) {
    self.toasts
        .warning("disk is read-only");
}

pub fn tidy(&mut self) {
    self.present();
    self.toasts.info("tidied");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records() {
        let mut app = App::default();
        app.toasts.error("boom");
    }
}
"""


def _fixture_manifest(entries: list[dict], allowed: list[str] | None = None) -> str:
    allowed = allowed or ["add", "error", "info", "success", "warning"]
    lines = [
        "schema-version = 1",
        "allowed-constructors = [{}]".format(", ".join(repr(a) for a in allowed)),
        "",
    ]
    for entry in entries:
        lines.append("[[site]]")
        for key in ("path", "symbol", "constructor", "count", "disposition", "rule"):
            value = entry[key]
            lines.append(
                "{} = {!r}".format(key, value) if isinstance(value, str) else "{} = {}".format(key, value)
            )
        if "messages" in entry:
            lines.append("messages = [{}]".format(", ".join(repr(m) for m in entry["messages"])))
        lines.append("")
    return "\n".join(lines)


def _good_entries() -> list[dict]:
    path = "crates/codegg-tui/src/fixture.rs"
    return [
        {
            "path": path,
            "symbol": "save",
            "constructor": "warning",
            "count": 1,
            "disposition": "alert",
            "rule": "a read-only disk is missable",
        },
        {
            "path": path,
            "symbol": "tidy",
            "constructor": "info",
            "count": 1,
            "disposition": "alert",
            "rule": "a neutral completion the operator may have missed",
        },
        {
            "path": path,
            "symbol": "records",
            "constructor": "error",
            "count": 1,
            "disposition": "test",
            "rule": "test code asserting the surface",
        },
    ]


def _run_check(tmp: Path, source: str, manifest_text: str) -> list[str]:
    source_root = tmp / "crates" / "codegg-tui" / "src"
    source_root.mkdir(parents=True, exist_ok=True)
    (source_root / "fixture.rs").write_text(source, encoding="utf-8")
    manifest_path = tmp / "toast-disposition.toml"
    manifest_path.write_text(manifest_text, encoding="utf-8")
    header, entries = load_manifest(manifest_path)
    return check(header, entries, scan_tree(source_root))



def _writer_self_test(tmp: Path) -> list[str]:
    """Prove the sanctioned writer updates structure without inventing dispositions."""
    failures: list[str] = []
    path = "crates/codegg-tui/src/fixture.rs"
    header = {
        "schema-version": 1,
        "allowed-constructors": {"add", "error", "info", "success", "warning"},
    }
    entries = _good_entries()
    entries.append(
        {
            "path": path,
            "symbol": "gone",
            "constructor": "info",
            "count": 0,
            "disposition": "removed",
            "rule": "deleted; the buffer shows the result",
            "messages": ["gone"],
        }
    )
    sites = [
        Site(path, 1, "save", "warning", '"disk is read-only"', False),
        Site(path, 2, "save", "warning", '"disk is read-only"', False),
        Site(path, 3, "records", "error", '"boom"', True),
        Site(path, 4, "fresh", "error", '"new failure"', False),
    ]
    decisions = [
        {
            "path": path,
            "symbol": "fresh",
            "constructor": "error",
            "disposition": "alert",
            "rule": "a new failure is an alert",
        }
    ]
    final: list[dict] = []
    try:
        final, summary = sync_entries(header, entries, sites, decisions)
        lookup = {_entry_key(entry, index): entry for index, entry in enumerate(final)}
        if lookup[(path, "save", "warning")]["count"] != 2:
            failures.append("writer did not update a recorded count")
        if (path, "tidy", "info") in lookup:
            failures.append("writer kept a stale active entry")
        if (path, "gone", "info") not in lookup:
            failures.append("writer dropped a tombstone")
        if lookup[(path, "fresh", "error")]["disposition"] != "alert":
            failures.append("writer did not apply a reviewed new-site disposition")
        if summary != {
            "updated": 1,
            "dropped": 1,
            "added": 1,
            "redisposed": 0,
            "retired": 0,
        }:
            failures.append("writer summary was {}".format(summary))
        if check(header, final, sites):
            failures.append("writer emitted an invalid manifest")
    except ManifestError as exc:
        failures.append("writer rejected a clean update: {}".format(exc))
    try:
        sync_entries(header, entries, sites, [])
        failures.append("writer accepted a new production site without a decision")
    except ManifestError as exc:
        if "need reviewed --decisions" not in str(exc):
            failures.append("writer missing-decision error was unexpected: {}".format(exc))
    poster = entries + [
        {
            "path": path,
            "symbol": "revive",
            "constructor": "warning",
            "count": 0,
            "disposition": "removed",
            "rule": "deleted",
            "messages": ["old"],
        }
    ]
    try:
        sync_entries(
            header,
            poster,
            [Site(path, 1, "revive", "warning", '"old"', False)],
            [],
        )
        failures.append("writer resurrected a tombstoned site")
    except ManifestError as exc:
        if "resurrect" not in str(exc):
            failures.append("writer resurrection error was unexpected: {}".format(exc))
    transition_entries = [
        {
            "path": path,
            "symbol": "redispose",
            "constructor": "warning",
            "count": 1,
            "disposition": "repeated",
            "rule": "old repeated rule",
            "messages": ["old message expr"],
        },
        {
            "path": path,
            "symbol": "retire",
            "constructor": "info",
            "count": 1,
            "disposition": "result",
            "rule": "old result rule",
            "messages": ["old retire message"],
        },
    ]
    transition_sites = [
        Site(path, 10, "redispose", "warning", '"the refusal"', False),
    ]
    transitions = [
        {
            "path": path,
            "symbol": "redispose",
            "constructor": "warning",
            "disposition": "alert",
            "rule": "a real refusal is an alert",
        },
        {
            "path": path,
            "symbol": "retire",
            "constructor": "info",
            "disposition": "removed",
            "rule": "echo removed; the row shows the state",
            "messages": ["old retire message"],
        },
    ]
    try:
        transition_final, transition_summary = sync_entries(
            header, transition_entries, transition_sites, [], transitions
        )
        transition_lookup = {
            _entry_key(item, index): item for index, item in enumerate(transition_final)
        }
        redisposed = transition_lookup.get((path, "redispose", "warning"), {})
        retired_entry = transition_lookup.get((path, "retire", "info"), {})
        if (
            redisposed.get("disposition") != "alert"
            or redisposed.get("rule") != "a real refusal is an alert"
            or retired_entry.get("disposition") != "removed"
            or retired_entry.get("count") != 0
            or retired_entry.get("messages") != ["old retire message"]
            or "row shows the state" not in retired_entry.get("rule", "")
            or transition_summary.get("redisposed") != 1
            or transition_summary.get("retired") != 1
            or check(header, transition_final, transition_sites)
        ):
            failures.append(
                "writer did not apply reviewed transitions or tombstone retirement"
            )
    except ManifestError as exc:
        failures.append("writer rejected clean reviewed transitions: {}".format(exc))
    negative_transitions = [
        (
            "mutate tombstone",
            [
                {
                    "path": path,
                    "symbol": "gone",
                    "constructor": "info",
                    "count": 0,
                    "disposition": "removed",
                    "rule": "deleted",
                    "messages": ["gone"],
                }
            ],
            [],
            [
                {
                    "path": path,
                    "symbol": "gone",
                    "constructor": "info",
                    "disposition": "alert",
                    "rule": "cannot revive",
                }
            ],
            "tombstoned",
        ),
        (
            "retire live site",
            transition_entries[:2],
            transition_sites
            + [Site(path, 11, "retire", "info", '"old retire message"', False)],
            transitions[1:],
            "names a live site",
        ),
        (
            "alert stale site",
            transition_entries[:1],
            [],
            transitions[:1],
            "names a stale site",
        ),
    ]
    for label, neg_entries, neg_sites, neg_transitions, needle in negative_transitions:
        try:
            sync_entries(header, neg_entries, neg_sites, [], neg_transitions)
            failures.append("writer accepted invalid transition: {}".format(label))
        except ManifestError as exc:
            if needle not in str(exc):
                failures.append(
                    "writer {} transition error was unexpected: {}".format(label, exc)
                )
    decisions_probe = tmp / "toast-transition-decisions.json"
    decisions_probe.write_text(
        json.dumps(
            {
                "transitions": [
                    {
                        "path": path,
                        "symbol": "retire",
                        "constructor": "info",
                        "disposition": "removed",
                        "rule": "retired without messages",
                    }
                ]
            }
        ),
        encoding="utf-8",
    )
    try:
        _load_decisions(decisions_probe)
        failures.append("writer accepted a retired transition without messages")
    except ManifestError as exc:
        if "requires non-empty messages" not in str(exc):
            failures.append(
                "writer retired-without-messages error was unexpected: {}".format(exc)
            )
    decisions_probe.write_text(
        json.dumps(
            {
                "new": [
                    {
                        "path": path,
                        "symbol": "fresh",
                        "constructor": "error",
                        "disposition": "removed",
                        "rule": "wrong new disposition",
                    }
                ]
            }
        ),
        encoding="utf-8",
    )
    try:
        _load_decisions(decisions_probe)
        failures.append("writer accepted a non-alert new-site decision")
    except ManifestError as exc:
        if "new[0] disposition must be 'alert'" not in str(exc):
            failures.append(
                "writer non-alert new-decision error was unexpected: {}".format(exc)
            )

    if final:
        preamble = (
            "schema-version = 1\n"
            'allowed-constructors = ["add", "error", "info", "success", "warning"]\n'
        )
        probe = tmp / "toast-writer.toml"
        probe.write_text(_render_manifest(preamble, final), encoding="utf-8")
        try:
            loaded_header, loaded_entries = load_manifest(probe)
            if check(loaded_header, loaded_entries, sites):
                failures.append("rendered manifest does not check clean")
        except ManifestError as exc:
            failures.append("rendered manifest did not reload: {}".format(exc))
    return failures


def self_test() -> int:
    """Inject each defect and assert the guard rejects it for the stated reason."""
    cases: list[tuple[str, str, str, str]] = []
    with tempfile.TemporaryDirectory() as raw_tmp:
        tmp = Path(raw_tmp)

        def run(source: str, entries: list[dict], allowed: list[str] | None = None) -> str:
            return "; ".join(_run_check(tmp, source, _fixture_manifest(entries, allowed)))

        cases.append(("clean tree", "", run(FIXTURE_SOURCE, _good_entries()), ""))

        cases.append(
            (
                "unrecorded site",
                "unrecorded",
                run(
                    FIXTURE_SOURCE.replace(
                        "self.present();",
                        'self.present();\n    self.toasts.error("unrecorded");',
                    ),
                    _good_entries(),
                ),
                "unrecorded site",
            )
        )

        stale = _good_entries() + [
            {
                "path": "crates/codegg-tui/src/fixture.rs",
                "symbol": "gone",
                "constructor": "warning",
                "count": 1,
                "disposition": "alert",
                "rule": "no longer exists",
            }
        ]
        cases.append(("stale entry", "stale", run(FIXTURE_SOURCE, stale), "stale entry"))

        mismatched = [dict(e) for e in _good_entries()]
        mismatched[0]["count"] = 2
        cases.append(
            ("count mismatch", "mismatch", run(FIXTURE_SOURCE, mismatched), "count mismatch")
        )

        cases.append(
            (
                "string literal is not a site",
                "",
                run(
                    FIXTURE_SOURCE.replace(
                        "self.present();",
                        'self.present();\n    let _hint = ".toasts.info(nope";',
                    ),
                    _good_entries(),
                ),
                "",
            )
        )

        # A Rust string may continue across a line with a trailing backslash.
        # Matching the escape as "backslash + one character" cannot consume
        # "backslash + newline", so the literal is left unbalanced and every
        # quote after it pairs with the wrong partner -- which blanked whole
        # sections of commands/editor.rs and reported 109 real sites as gone.
        cases.append(
            (
                "line-continued string is not a site",
                "",
                run(
                    FIXTURE_SOURCE.replace(
                        "self.present();",
                        'self.present();\n    let _long = "first \\\n        .toasts.info(nope) second";',
                    ),
                    _good_entries(),
                ),
                "",
            )
        )

        cases.append(
            (
                "comment is not a site",
                "",
                run(
                    FIXTURE_SOURCE.replace(
                        "self.present();",
                        'self.present();\n    // self.toasts.error("commented");',
                    ),
                    _good_entries(),
                ),
                "",
            )
        )

        bad_version = _fixture_manifest(_good_entries()).replace(
            "schema-version = 1", "schema-version = 2"
        )
        try:
            _run_check(tmp, FIXTURE_SOURCE, bad_version)
            cases.append(("unknown schema version", "unknown schema-version", "accepted", "unknown schema-version"))
        except ManifestError as exc:
            cases.append(("unknown schema version", "unknown schema-version", str(exc), "unknown schema-version"))

        bad_disposition = [dict(e) for e in _good_entries()]
        bad_disposition[0]["disposition"] = "probably-fine"
        cases.append(
            (
                "unknown disposition",
                "outside the vocabulary",
                run(FIXTURE_SOURCE, bad_disposition),
                "outside the vocabulary",
            )
        )

        empty_rule = [dict(e) for e in _good_entries()]
        empty_rule[0]["rule"] = "  "
        cases.append(("empty rule", "empty rule", run(FIXTURE_SOURCE, empty_rule), "empty rule"))

        cases.append(
            (
                "constructor not allowed",
                "not allowed",
                run(FIXTURE_SOURCE, _good_entries(), allowed=["add", "error", "warning"]),
                "not allowed",
            )
        )

        resurrected = [dict(e) for e in _good_entries()]
        resurrected.append(
            {
                "path": "crates/codegg-tui/src/fixture.rs",
                "symbol": "tidy",
                "constructor": "warning",
                "count": 0,
                "disposition": "removed",
                "rule": "deleted in the notification-surface workstream",
                "messages": ["the tidy finished"],
            }
        )
        cases.append(
            (
                "removed site is back",
                "removed site is back",
                run(
                    FIXTURE_SOURCE.replace(
                        'self.toasts.info("tidied");',
                        'self.toasts.warning("the tidy finished");',
                    ),
                    resurrected,
                ),
                "removed site is back",
            )
        )

        tombstone = [dict(e) for e in _good_entries() if e["symbol"] != "tidy"]
        tombstone.append(
            {
                "path": "crates/codegg-tui/src/fixture.rs",
                "symbol": "tidy",
                "constructor": "info",
                "count": 0,
                "disposition": "removed",
                "rule": "deleted; the buffer shows the result",
                "messages": ["tidied"],
            }
        )
        cases.append(
            (
                "tombstone accepted",
                "",
                run(
                    FIXTURE_SOURCE.replace('    self.toasts.info("tidied");\n', ""),
                    tombstone,
                ),
                "",
            )
        )

        laundered = [dict(e) for e in _good_entries()]
        laundered[1]["disposition"] = "test"
        cases.append(
            (
                "production site as test",
                "production site recorded as 'test'",
                run(FIXTURE_SOURCE, laundered),
                "production site recorded as 'test'",
            )
        )

        for non_alert in ("echo", "result", "repeated", "duplicate", "unclassified"):
            misclassified = [dict(e) for e in _good_entries()]
            misclassified[0]["disposition"] = non_alert
            cases.append(
                (
                    "live {} production disposition".format(non_alert),
                    non_alert,
                    run(FIXTURE_SOURCE, misclassified),
                    "live production site recorded as {!r}".format(non_alert),
                )
            )

        writer_failures = _writer_self_test(tmp)

    failed = len(writer_failures)
    for failure in writer_failures:
        print("toast-disposition self-test failed: {}".format(failure))
    for name, _expectation, output, needle in cases:
        ok = needle in output if needle else output == ""
        if not ok:
            failed += 1
            print(
                "toast-disposition self-test failed: {}: expected {!r}, got {!r}".format(
                    name, needle, output
                )
            )
    if failed:
        return 1
    print("toast-disposition self-test ok ({} cases)".format(len(cases)))
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="toast-disposition guard")
    parser.add_argument("--self-test", action="store_true", help="inject defects and prove it bites")
    parser.add_argument("--report", action="store_true", help="print the observed surface as TSV")
    parser.add_argument(
        "--write",
        action="store_true",
        help="rewrite the manifest from the tree using reviewed new-site decisions",
    )
    parser.add_argument(
        "--decisions",
        type=Path,
        help="JSON list of new-site decisions required by --write",
    )
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()
    if args.write:
        try:
            summary = write_manifest(MANIFEST_PATH, SOURCE_ROOT, args.decisions)
        except ManifestError as exc:
            print("toast-disposition: {}".format(exc), file=sys.stderr)
            return 1
        print(
            "toast-disposition written: {} updated, {} added, {} stale dropped, "
            "{} re-disposed, {} retired".format(
                summary["updated"],
                summary["added"],
                summary["dropped"],
                summary["redisposed"],
                summary["retired"],
            )
        )
        return 0

    try:
        header, entries = load_manifest(MANIFEST_PATH)
        sites = scan_tree(SOURCE_ROOT)
    except ManifestError as exc:
        print("toast-disposition: {}".format(exc), file=sys.stderr)
        return 1

    if args.report:
        print(report(sites))
        return 0

    failures = check(header, entries, sites)
    if failures:
        for failure in failures:
            print("toast-disposition: {}".format(failure), file=sys.stderr)
        print(
            "toast-disposition: {} problem(s); {} observed site(s), {} recorded entr(ies)".format(
                len(failures), len(sites), len(entries)
            ),
            file=sys.stderr,
        )
        return 1
    print(
        "toast-disposition ok: {} site(s) across {} file(s), {} entr(ies)".format(
            len(sites), len({s.path for s in sites}), len(entries)
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
