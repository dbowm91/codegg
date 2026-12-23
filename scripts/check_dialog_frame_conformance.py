#!/usr/bin/env python3
"""Guard: one dialog frame.

WHAT THIS GUARD PROTECTS
    Every modal in the terminal UI has one shape: `Section` paints the outer
    edge, the title and the hint; the hint sits on the bottom edge; and no
    dialog paints its verbs as an ordinary body row. `Section::draw` already
    owns that shape (crates/codegg-tui/src/components/section.rs), and the
    contract is written down in architecture/tui.md. This guard is the
    mechanical form of the contract, because the shape regresses one dialog
    at a time and every regression is silent: the box still draws, the keys
    still work, and only the eye notices that the verbs moved from the edge
    into the scrollable body.

    The milestone that added this guard (M002 of the command-surface and
    dialog-management corrective) converts twenty-odd dialogs by hand. The
    point of running the guard FIRST is that the rule is mechanical before it
    is applied, so the work cannot stop halfway and call itself done. On the
    tree that introduced the guard it reports every remaining deviation;
    after the conversion it reports none.

WHAT IT CHECKS
    R1  a hint reaches the edge. A dialog render function that produces a
        hint (it names HintLine, or calls a same-file helper that builds
        one) must pass that hint to `.hint(...)`.
    R2  the hint is chrome, not content. No `Line`, `Span` or `Paragraph`
        constructor in a dialog may be built from a hint: not directly from
        `HintLine::...`, not from a local bound to a hint, and not from a
        same-file helper that renders one. A hint painted this way is a verb
        row that scrolls away with the body.
    R3  one producer for the frame. No dialog module constructs
        `Block::default().borders(...)`. The crate's one frame producer is
        `Section` (owned for the outer edge, plain for an inner box), so a
        raw `Block` bypasses the focus colour policy and the Title-Casing
        rule. A recorded exception carries a reason and is counted.
    R4  the record may only shrink. docs/dialog-frame-exceptions.toml names
        each remaining hand-rolled frame with a reason, its symbol and the
        number of frames that symbol builds. An entry whose file, symbol or
        count no longer matches is STALE and fails: a manifest that only
        fails on a new site rots from the deleted ones, and a manifest that
        records "whatever the tree is" forbids nothing. The number of
        entries is capped in this file, not in the manifest, so the list
        cannot grow without a guard edit.

WHAT IT DELIBERATELY DOES NOT DO
    It does not scan Rust with a regex over raw text. `rust_test_scan` is the
    repository's Rust-aware scanner: it blanks string and character literals
    (without which a lifetime is read as a character literal) and comments,
    and it blanks `#[cfg(test)]` modules while keeping every line on its own
    line, so a reported line number is the file's own. A test fixture that
    paints the host's chrome is not a production frame and is not a finding.
    It does not judge what a hint should say, and it does not require a
    dialog to have one. A dialog with no verbs at all is out of scope.
    It does not decide whether a `Section::plain` inner box is the right
    design. It only insists that a box comes from `Section` rather than from
    a hand-built `Block`.
    It does not scan the side-panel list (components/dialogs/panel_list.rs),
    which is a hosted column body rather than a modal; that exclusion is
    named in this file and printed by --report, never left implicit.

USAGE
    python3 scripts/check_dialog_frame_conformance.py               # check
    python3 scripts/check_dialog_frame_conformance.py --report      # sites
    python3 scripts/check_dialog_frame_conformance.py --self-test   # prove it bites
"""

from __future__ import annotations

import argparse
import re
import sys
import tempfile
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

import rust_test_scan  # noqa: E402  (path is set above)

TUI_SRC = Path("crates") / "codegg-tui" / "src"
DIALOG_DIR = TUI_SRC / "components" / "dialogs"
WORKTREE_PICKER = TUI_SRC / "commands" / "worktree_picker.rs"
APP_RENDER = TUI_SRC / "app" / "render.rs"
APP_PICKER_FUNCTION = "render_project_picker"

# A hosted side-panel column, not a modal: it renders the rows a panel host
# gives it and owns no edge of its own. Named rather than pattern-excluded so
# the exception is visible.
EXCLUDED_MODULES = frozenset({"panel_list.rs"})

MANIFEST_REL = Path("docs") / "dialog-frame-exceptions.toml"
SCHEMA_VERSION = 1

# I1: "the one exception is named in the guard with a reason, and the list
# may only shrink." The cap lives here, not in the manifest, so raising it is
# a guard edit rather than a manifest edit.
EXCEPTION_CEILING = 1

# A rendered hint may only appear as the argument of `.hint(...)`. The empty
# argument form is excluded on purpose: `self.hint()` is a hint *producer*
# call, and a bare `\.hint\s*\(` matches it.
HINT_CALL_RE = re.compile(r"\.hint\s*\(\s*[^)\s]")

# Row and text constructors. A hint that flows into one of these is painted
# as content.
CONSTRUCTOR_RE = re.compile(
    r"\b(?:ratatui::text::)?Line\s*::\s*from\s*\("
    r"|\b(?:ratatui::text::)?Line\s*::\s*styled\s*\("
    r"|\b(?:ratatui::text::)?Span\s*::\s*raw\s*\("
    r"|\b(?:ratatui::text::)?Span\s*::\s*styled\s*\("
    r"|\b(?:ratatui::widgets::)?Paragraph\s*::\s*new\s*\("
)

# A hand-rolled frame. The optional path prefix is how `files.rs` and the
# crate's tests spell it; the guard normalises both spellings.
BLOCK_RE = re.compile(r"(?:\b[a-z_][a-z0-9_]*\s*::\s*)*\bBlock\s*::\s*default\s*\(\s*\)")
BORDERS_RE = re.compile(r"\.\s*borders\s*\(")

# `fn` is only ever spelled lowercase at an item declaration: a function
# pointer type and a closure bound are `Fn`. Matching the keyword alone is
# linear; the signature-prefix form this replaced backtracked quadratically on
# every `}` and `;` in a 44-file tree and took 10.6 s.
FN_RE = re.compile(r"\bfn\s+([A-Za-z0-9_]+)")

# A helper that yields a hint. A hint object (`HintLine`) and rendered hint
# text (`String`) are both "the hint" to a dialog; a `Vec<Line>` builder is
# content and is not.
PRODUCER_RETURN_RE = re.compile(r"->\s*(?:Option\s*<\s*)?(?:HintLine|String)\b")

LET_RE = re.compile(r"\blet\s+(?:mut\s+)?([A-Za-z0-9_]+)\s*(?::[^=;]*)?=")

# A value built by one of these widgets is a surface, not a hint, whatever it
# is handed. Used to stop `Section::new(..).hint(&hint).draw(..)` -- and every
# value derived from its rect -- from reading as a hint.
WIDGET_HEAD_RE = re.compile(
    r"^(?:ratatui\s*::\s*[a-z_:]+\s*::\s*)?"
    r"(?:(?:Section|Block|Layout|Paragraph|Line|Span|Text|List|Table|Row|Cell|Tabs)\s*::"
    r"|vec\s*!"
    r"|(?:Box|Vec|Option)\s*::"
    r"|(?:Some|Ok|Err)\s*\()"
)

RULE_NAMES = {
    "R1": "hint-not-on-edge",
    "R2": "hint-as-body-row",
    "R3": "hand-rolled-frame",
    "R4": "stale-exception",
}


# --- Source model -----------------------------------------------------------


@dataclass(frozen=True)
class Finding:
    """One deviation, attributed to a file, a symbol and a line."""

    rule: str
    path: str
    symbol: str
    line: int
    message: str

    def render(self) -> str:
        return "{}:{}:{}: {} {}: {}".format(
            self.path, self.symbol, self.line, self.rule, RULE_NAMES[self.rule], self.message
        )

    @property
    def key(self):
        return (self.path, self.symbol, self.line, self.rule)


@dataclass(frozen=True)
class Function:
    """One function, with a mask-coordinate body span."""

    name: str
    line: int
    signature: str
    body_start: int
    body_end: int
    body: str

    @property
    def returns_hint(self) -> bool:
        return PRODUCER_RETURN_RE.search(self.signature) is not None


@dataclass
class Module:
    """One scanned source file, in the scanner's length-preserving mask."""

    rel: str
    source: str
    mask: str
    functions: tuple
    # Filled by `evaluate` once per function, keyed by body offset: a module
    # may declare two `render` methods, so the name is not a key.
    bindings: dict = field(default_factory=dict)

    def line_at(self, offset: int) -> int:
        return self.mask.count("\n", 0, offset) + 1

    def enclosing(self, offset: int):
        best = None
        for fn in self.functions:
            if fn.body_start <= offset <= fn.body_end:
                if best is None or fn.body_start > best.body_start:
                    best = fn
        return best

    def producers(self) -> dict:
        """Same-file helpers that yield a hint, by name."""
        return {fn.name: fn for fn in self.functions if fn.returns_hint and "HintLine" in fn.body}

    def render_functions(self) -> list:
        return [fn for fn in self.functions if fn.name.startswith("render")]


def _matching(mask: str, open_index: int, opener: str, closer: str, limit=None):
    """The index of the closer matching the opener at `open_index`."""
    depth = 0
    cursor = open_index
    stop = len(mask) if limit is None else limit
    while cursor < stop:
        char = mask[cursor]
        if char == opener:
            depth += 1
        elif char == closer:
            depth -= 1
            if depth == 0:
                return cursor
        cursor += 1
    return None


def _functions(mask: str) -> tuple:
    """Every function body in the production view, by brace matching.

    The mask has comments and literals blanked, so a brace spelled in a
    fixture cannot end a body early, and a signature that ends in `;` is a
    declaration rather than a body. A nested item's span is inside its
    parent's; `Module.enclosing` resolves to the innermost, which is the
    symbol a report should name.
    """
    found = []
    for match in FN_RE.finditer(mask):
        brace = mask.find("{", match.end())
        if brace < 0:
            continue
        semi = mask.find(";", match.end(), brace)
        if semi >= 0:
            continue
        end = _matching(mask, brace, "{", "}")
        if end is None:
            continue
        found.append(
            Function(
                name=match.group(1),
                line=mask.count("\n", 0, match.start(1)) + 1,
                signature=mask[match.start() : brace],
                body_start=brace,
                body_end=end,
                body=mask[brace + 1 : end],
            )
        )
    return tuple(found)


def load_module(root: Path, rel: Path, function_filter=None) -> Module:
    """Read one scoped file and build its production-view model."""
    path = root / rel
    if not path.is_file():
        raise FileNotFoundError("the scoped source is missing: {}".format(rel.as_posix()))
    source = path.read_text(encoding="utf-8")
    # Two masks, composed. `production_mask` blanks every #[cfg(test)] module
    # but leaves production literals and comments alone; `scan_source(...).mask()`
    # blanks literals and comments (a lifetime is not a character literal, and
    # a `)` inside a format string is not a closing paren) but knows nothing
    # about test modules. The composition is the view both rules need, and it
    # keeps the original's length and newline count so a reported offset is
    # the file's own.
    mask = rust_test_scan.scan_source(rust_test_scan.production_mask(source)).mask()
    functions = _functions(mask)
    if function_filter is not None:
        functions = tuple(fn for fn in functions if fn.name == function_filter)
        if not functions:
            raise FileNotFoundError("{} no longer declares {}()".format(rel.as_posix(), function_filter))
    return Module(rel=rel.as_posix(), source=source, mask=mask, functions=functions)


def scoped_modules(root: Path) -> list:
    """The dialog surface: every modal module plus the two App-painted pickers."""
    modules = []
    dialog_dir = root / DIALOG_DIR
    if not dialog_dir.is_dir():
        raise FileNotFoundError("the dialog directory is missing: {}".format(DIALOG_DIR.as_posix()))
    for path in sorted(dialog_dir.glob("*.rs")):
        if path.name in EXCLUDED_MODULES:
            continue
        modules.append(load_module(root, path.relative_to(root)))
    modules.append(load_module(root, WORKTREE_PICKER))
    modules.append(load_module(root, APP_RENDER, APP_PICKER_FUNCTION))
    return modules


# --- Hint analysis ----------------------------------------------------------


def _statement_rhs(mask: str, eq: int, limit: int) -> str:
    """The text of a `let` initialiser, up to its terminating semicolon."""
    depth = 0
    cursor = eq
    while cursor < limit:
        char = mask[cursor]
        if char in "([{":
            depth += 1
        elif char in ")]}":
            depth -= 1
        elif char == ";" and depth == 0:
            return mask[eq:cursor]
        cursor += 1
    return mask[eq:limit]


def binding_table(module: Module, fn: Function, producers: dict) -> dict:
    """The function's `let` bindings, in source order: name -> [(offset, is_hint)].

    Offset-aware because a name is reused for different values in one body:
    the command palette binds `hint` to a "No results" *Span* and later to
    the real `HintLine`, and a name-only set made the earlier row read as a
    hint. Resolving each reference to the nearest preceding binding is what a
    reader does, and it costs one forward pass: a `let` can only refer to a
    binding above it.
    """
    table: dict = {}
    latest: set = set()
    for match in LET_RE.finditer(module.mask, fn.body_start, fn.body_end):
        eq = module.mask.find("=", match.end() - 1)
        if eq < 0:
            continue
        name = match.group(1)
        rhs = _statement_rhs(module.mask, eq + 1, fn.body_end)
        is_hint = _binds_hint(producers, latest, rhs)
        table.setdefault(name, []).append((eq + 1, is_hint))
        if is_hint:
            latest.add(name)
        else:
            latest.discard(name)
    return table


def hint_names_at(table: dict, offset: int) -> set:
    """The names that hold a hint at `offset`, by nearest preceding binding."""
    names = set()
    for name, entries in table.items():
        latest = False
        for start, is_hint in entries:
            if start < offset:
                latest = is_hint
            else:
                break
        if latest:
            names.add(name)
    return names


def _binds_hint(producers: dict, derived: set, rhs: str) -> bool:
    """True when a `let` initialiser *is* a hint, rather than merely using one.

    The distinction is load-bearing. `let inner = Section::new(..).hint(&hint).draw(..)`
    mentions the hint and is not one: treating it as one made every value
    derived from `inner` -- a `Layout` split, a row count, a width -- look
    like a hint, and the guard flagged ordinary body rows. So the test is
    anchored at the start of the initialiser: a hint constructed, a hint
    producer called, or a derived hint rendered. A `Section`, `Block`,
    `Layout` or `format!` that takes the hint as an argument is not itself
    a hint.
    """
    head = rhs.lstrip()
    while head.startswith("&"):
        head = head[1:].lstrip()
    if re.match(r"HintLine\s*::", head) is not None:
        return True
    for name in producers:
        if re.match(r"(?:self\s*\.\s*)?{}\s*\(".format(re.escape(name)), head) is not None:
            return True
    for name in derived:
        if re.match(r"{}\s*\.\s*render\s*\(".format(re.escape(name)), head) is not None:
            return True
    # A conditional that *produces* a hint, e.g. `let hint = if ... {
    # HintLine::from_items(..).render(0) } else { .. }`. A widget that merely
    # *wraps* a hint (`Section`, `Block`, `Layout`, `Paragraph`, `Line`,
    # `Span`) is not a hint, which is what keeps a box and everything derived
    # from it from poisoning the analysis.
    if WIDGET_HEAD_RE.search(head):
        return False
    if "HintLine" in rhs:
        return True
    # A rendered hint that reaches a String through a `format!` wrapper:
    # `let footer_text = format!(" {} ", footer_hint(x).render(0));`. The
    # wrapper is not a widget, so the binding is still the hint's text.
    return any(
        re.search(r"\b{}\s*\(".format(re.escape(name)), rhs) is not None for name in producers
    )


def _argument_holds_hint(producers: dict, derived: set, text: str) -> bool:
    """True when an expression is built from a hint.

    Used for the arguments of a row constructor and of an edge call, where
    the question is what the expression *contains*: a rendering of a hint
    constructor, a producer call, or a local bound to a hint.
    """
    if "HintLine" in text:
        return True
    for name in producers:
        if re.search(r"\b{}\s*\(".format(re.escape(name)), text) is not None:
            return True
    for name in derived:
        if re.search(r"\b{}\b".format(re.escape(name)), text) is not None:
            return True
    return False


def _hint_call_spans(mask: str) -> list:
    """The argued spans of every `.hint(...)` call, so the edge is exempt."""
    spans = []
    for match in HINT_CALL_RE.finditer(mask):
        # The pattern's last character is the first argument character, not
        # the paren; find the paren explicitly.
        open_index = mask.find("(", match.start())
        close = _matching(mask, open_index, "(", ")")
        if close is not None:
            spans.append((open_index, close))
    return spans


def _inside(spans: list, offset: int) -> bool:
    return any(start <= offset <= end for start, end in spans)


TITLE_CALL_RE = re.compile(r"\.\s*(?:title|title_top)\s*\(")


def _hint_is_on_an_edge(module: Module, fn: Function, producers: dict, derived: set) -> bool:
    """True when the function puts its hint on an edge rather than in a row.

    `.hint(...)` is the Section bottom edge. `.title(hint)` / `.title_top(hint)`
    is the same kind of surface on a box that owns its own title; the
    permission box uses it for the one frame the manifest records, and a
    title is chrome, not a body row.
    """
    if HINT_CALL_RE.search(fn.body) is not None:
        return True
    for pattern in (TITLE_CALL_RE,):
        for match in pattern.finditer(module.mask, fn.body_start, fn.body_end):
            open_index = match.end() - 1
            close = _matching(module.mask, open_index, "(", ")", fn.body_end)
            if close is None:
                continue
            if _argument_holds_hint(producers, derived, module.source[open_index + 1 : close]):
                return True
    return False


def check_hint_reaches_edge(module: Module, producers: dict) -> list:
    """R1: a render function that produces a hint must put it on the edge."""
    findings = []
    for fn in module.render_functions():
        if "HintLine" not in fn.body and not any(
            re.search(r"\b{}\s*\(".format(re.escape(name)), fn.body) for name in producers
        ):
            continue
        names = hint_names_at(module.bindings.get(fn.body_start, {}), fn.body_end)
        if _hint_is_on_an_edge(module, fn, producers, names):
            continue
        findings.append(
            Finding(
                rule="R1",
                path=module.rel,
                symbol=fn.name,
                line=fn.line,
                message=(
                    "this render function produces a hint and never passes it to .hint(); "
                    "the verbs belong on the bottom edge of the Section the dialog already draws"
                ),
            )
        )
    return findings


def check_hint_is_not_content(module: Module, producers: dict) -> list:
    """R2: no row constructor may be built from a hint."""
    hint_spans = _hint_call_spans(module.mask)
    findings = []
    for fn in module.functions:
        table = module.bindings.get(fn.body_start, {})
        sites = []
        for match in CONSTRUCTOR_RE.finditer(module.mask, fn.body_start, fn.body_end):
            open_index = match.end() - 1
            close = _matching(module.mask, open_index, "(", ")", fn.body_end)
            if close is None or _inside(hint_spans, open_index):
                continue
            argument = module.source[open_index + 1 : close]
            if _argument_holds_hint(producers, hint_names_at(table, match.start()), argument):
                sites.append((match.start(), open_index, close))
        # Report the innermost constructor that holds the hint:
        # Line::from(Span::styled(hint...)) is one defect at the Span, not two.
        held = [
            site
            for site in sites
            if not any(other[1] > site[1] and other[2] < site[2] for other in sites)
        ]
        seen_lines = set()
        for start, _open_index, _close in held:
            line = module.line_at(start)
            if line in seen_lines:
                continue
            seen_lines.add(line)
            findings.append(
                Finding(
                    rule="R2",
                    path=module.rel,
                    symbol=fn.name,
                    line=line,
                    message=(
                        "a rendered hint is painted as a body row; move it to "
                        "Section::hint() and delete the row"
                    ),
                )
            )
    return findings


# --- Frame analysis ---------------------------------------------------------


def _has_borders(mask: str, block_end: int) -> bool:
    """True when the method chain starting at `Block::default()` sets borders."""
    stop = mask.find(";", block_end)
    chain = mask[block_end : stop if stop >= 0 else block_end + 400]
    return BORDERS_RE.search(chain) is not None


@dataclass(frozen=True)
class FrameSite:
    path: str
    symbol: str
    line: int


def frame_sites(module: Module) -> list:
    """Every `Block::default().borders(...)` in the module's scoped functions.

    The span filter is what keeps `app/render.rs` to `render_project_picker`:
    that file paints the whole application, and only the one App-painted
    picker is part of the dialog surface.
    """
    sites = []
    for match in BLOCK_RE.finditer(module.mask):
        owner = module.enclosing(match.start())
        if owner is None:
            continue
        if not _has_borders(module.mask, match.end()):
            continue
        sites.append(
            FrameSite(
                path=module.rel,
                symbol=owner.name if owner else "<module>",
                line=module.line_at(match.start()),
            )
        )
    return sites


def check_one_producer(modules: list, exceptions) -> tuple:
    """R3: no hand-rolled frame outside a recorded exception."""
    findings = []
    observed = {}
    for module in modules:
        for site in frame_sites(module):
            key = (site.path, site.symbol)
            observed[key] = observed.get(key, 0) + 1
            if key in exceptions:
                continue
            findings.append(
                Finding(
                    rule="R3",
                    path=site.path,
                    symbol=site.symbol,
                    line=site.line,
                    message=(
                        "a Block is built with its own borders; Section is the crate's one "
                        "frame producer (Section::new for an edge, Section::plain for an "
                        "inner box) or the module belongs in docs/dialog-frame-exceptions.toml"
                    ),
                )
            )
    return findings, observed


# --- Manifest ---------------------------------------------------------------


class ManifestError(Exception):
    """The manifest is unreadable, or records something the guard forbids."""


HEADER_KEYS = {"schema-version", "exception"}
ENTRY_KEYS = {"path", "symbol", "count", "reason"}


def load_manifest(root: Path) -> dict:
    """Parse the exception manifest, refusing an unknown shape."""
    path = root / MANIFEST_REL
    try:
        raw = path.read_text(encoding="utf-8")
    except OSError as exc:
        raise ManifestError("cannot read {}: {}".format(MANIFEST_REL.as_posix(), exc)) from exc
    try:
        data = tomllib.loads(raw)
    except tomllib.TOMLDecodeError as exc:
        raise ManifestError(
            "{} is not valid TOML: {}".format(MANIFEST_REL.as_posix(), exc)
        ) from exc
    unknown = set(data) - HEADER_KEYS
    if unknown:
        raise ManifestError(
            "manifest has unknown top-level key(s) {}; allowed: {}".format(
                ", ".join(sorted(unknown)), ", ".join(sorted(HEADER_KEYS))
            )
        )
    version = data.get("schema-version")
    if version != SCHEMA_VERSION:
        raise ManifestError(
            "unknown schema-version {!r}; this guard understands {} only".format(
                version, SCHEMA_VERSION
            )
        )
    entries = data.get("exception", [])
    if not isinstance(entries, list):
        raise ManifestError("exception must be an array of tables")
    recorded = {}
    for index, entry in enumerate(entries):
        if not isinstance(entry, dict):
            raise ManifestError("exception[{}] is not a table".format(index))
        for key in ("path", "symbol", "count", "reason"):
            if key not in entry:
                raise ManifestError("exception[{}] is missing {!r}".format(index, key))
        extra = set(entry) - ENTRY_KEYS
        if extra:
            raise ManifestError(
                "exception[{}] has unknown key(s) {}".format(index, ", ".join(sorted(extra)))
            )
        path_value, symbol = entry["path"], entry["symbol"]
        if not isinstance(path_value, str) or not isinstance(symbol, str):
            raise ManifestError("exception[{}] path and symbol must be strings".format(index))
        if not isinstance(entry["reason"], str) or not entry["reason"].strip():
            raise ManifestError(
                "exception[{}] has an empty reason; an exception without a reason is a "
                "permission".format(index)
            )
        count = entry["count"]
        if not isinstance(count, int) or isinstance(count, bool) or count <= 0:
            raise ManifestError("exception[{}] count must be a positive integer".format(index))
        key = (path_value, symbol)
        if key in recorded:
            raise ManifestError("duplicate exception for {}:{}".format(path_value, symbol))
        recorded[key] = entry
    return recorded


def check_manifest(recorded: dict, observed: dict, modules: list) -> list:
    """R4: every recorded exception still describes the tree, and the list may only shrink."""
    findings = []
    if len(recorded) > EXCEPTION_CEILING:
        findings.append(
            Finding(
                rule="R4",
                path=MANIFEST_REL.as_posix(),
                symbol="<manifest>",
                line=1,
                message=(
                    "{} recorded exception(s); the ceiling is {}. I1 says the list may only "
                    "shrink, and raising the ceiling is a guard edit".format(
                        len(recorded), EXCEPTION_CEILING
                    )
                ),
            )
        )
    by_rel = {module.rel: module for module in modules}
    for (path, symbol), entry in sorted(recorded.items()):
        module = by_rel.get(path)
        if module is None:
            findings.append(
                Finding(
                    rule="R4",
                    path=MANIFEST_REL.as_posix(),
                    symbol=symbol,
                    line=1,
                    message="stale entry: {} is not in the scanned dialog surface".format(path),
                )
            )
            continue
        if not any(fn.name == symbol for fn in module.functions):
            findings.append(
                Finding(
                    rule="R4",
                    path=MANIFEST_REL.as_posix(),
                    symbol=symbol,
                    line=1,
                    message="stale entry: {} no longer declares {}()".format(path, symbol),
                )
            )
            continue
        actual = observed.get((path, symbol), 0)
        if actual == 0:
            findings.append(
                Finding(
                    rule="R4",
                    path=MANIFEST_REL.as_posix(),
                    symbol=symbol,
                    line=1,
                    message=(
                        "stale entry: {}:{} no longer hand-rolls a frame; delete the "
                        "exception with the code it described".format(path, symbol)
                    ),
                )
            )
        elif actual != entry["count"]:
            findings.append(
                Finding(
                    rule="R4",
                    path=MANIFEST_REL.as_posix(),
                    symbol=symbol,
                    line=1,
                    message=(
                        "stale entry: {}:{} now builds {} frame(s), the record says {}; a "
                        "recorded exception's shape is part of the record".format(
                            path, symbol, actual, entry["count"]
                        )
                    ),
                )
            )
    return findings


# --- Driver -----------------------------------------------------------------


def evaluate(root: Path) -> tuple:
    """Run every rule over one tree. Empty findings means the tree conforms."""
    modules = scoped_modules(root)
    recorded = load_manifest(root)
    findings = []
    for module in modules:
        producers = module.producers()
        # One binding analysis per function, shared by R1 and R2: the
        # resolution is the expensive part of the scan.
        module.bindings = {
            fn.body_start: binding_table(module, fn, producers) for fn in module.functions
        }
        findings.extend(check_hint_reaches_edge(module, producers))
        findings.extend(check_hint_is_not_content(module, producers))
    frame_findings, observed = check_one_producer(modules, set(recorded))
    findings.extend(frame_findings)
    findings.extend(check_manifest(recorded, observed, modules))
    deduped = {}
    for finding in findings:
        deduped.setdefault(finding.key, finding)
    return sorted(deduped.values(), key=lambda f: (f.path, f.line, f.rule)), modules, recorded


def report(modules: list, recorded: dict) -> str:
    """Print the observed surface, so every classification is auditable."""
    rows = ["kind\tpath\tsymbol\tline\tdetail"]
    for module in modules:
        producers = module.producers()
        for fn in module.render_functions():
            produces = "HintLine" in fn.body or any(
                re.search(r"\b{}\s*\(".format(re.escape(name)), fn.body) for name in producers
            )
            rows.append(
                "render\t{}\t{}\t{}\thint={} edge={}".format(
                    module.rel,
                    fn.name,
                    fn.line,
                    "yes" if produces else "no",
                    "yes" if HINT_CALL_RE.search(fn.body) else "no",
                )
            )
        for match in BLOCK_RE.finditer(module.source):
            production = module.mask[match.start() : match.end()].strip() != ""
            owner = module.enclosing(match.start()) if production else None
            if owner is not None:
                borders = "yes" if _has_borders(module.mask, match.end()) else "no"
                symbol = owner.name
                record = "yes" if (module.rel, symbol) in recorded else "no"
            else:
                # A test-module fixture, or a construction outside the scoped
                # functions of a file the guard only partially scans.
                borders = "n/a"
                symbol = "<not-production-or-not-scoped>"
                record = "n/a"
            rows.append(
                "block\t{}\t{}\t{}\tproduction={} borders={} recorded={}".format(
                    module.rel,
                    symbol,
                    module.line_at(match.start()),
                    "yes" if production else "no",
                    borders,
                    record,
                )
            )
    rows.append(
        "excluded\t{}\t<module>\t0\ta hosted side-panel column body, not a modal".format(
            (DIALOG_DIR / "panel_list.rs").as_posix()
        )
    )
    return "\n".join(rows)


# --- Self-test --------------------------------------------------------------


COMPLIANT = r"""
use crate::components::hint_line::HintLine;
use crate::components::section::Section;

pub struct FixtureDialog;

impl FixtureDialog {
    fn hint(&self) -> HintLine {
        HintLine::from_items(&[("Esc", "close"), ("Enter", "select")])
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let hint = self.hint();
        let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).split(area);
        let inner = Section::new("Fixture", theme)
            .focused(true)
            .hint(&hint.render(0))
            .draw(rows[0], frame.buffer_mut());
        let body = vec![Line::from("one"), Line::from("two")];
        frame.render_widget(Paragraph::new(body), inner);
    }
}
"""

BODY_ROW = r"""
use crate::components::hint_line::HintLine;
use crate::components::section::Section;

pub struct FixtureDialog;

impl FixtureDialog {
    fn hint(&self) -> HintLine {
        HintLine::from_items(&[("Esc", "close"), ("Enter", "select")])
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let inner = Section::new("Fixture", theme)
            .focused(true)
            .draw(area, frame.buffer_mut());
        let mut lines: Vec<Line> = Vec::new();
        lines.push(Line::from("body"));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            self.hint().render(0),
            Style::default().fg(theme.muted),
        )));
        frame.render_widget(Paragraph::new(lines), inner);
    }
}
"""

HELPER_ROW = r"""
use crate::components::hint_line::HintLine;
use crate::components::section::Section;

fn footer(dialog: &FixtureDialog) -> String {
    let mut hint = HintLine::new();
    hint.push_required("Esc", "close").push("Enter", "select");
    hint.render(0)
}

pub struct FixtureDialog;

impl FixtureDialog {
    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let inner = Section::plain(theme).draw(area, frame.buffer_mut());
        let mut lines: Vec<Line> = Vec::new();
        let text = footer(self);
        lines.push(Line::from(Span::styled(
            text,
            Style::default().fg(theme.muted),
        )));
        frame.render_widget(Paragraph::new(lines), inner);
    }
}
"""

UNPAINTED = r"""
use crate::components::hint_line::HintLine;
use crate::components::section::Section;

pub struct FixtureDialog;

impl FixtureDialog {
    fn hint(&self) -> HintLine {
        HintLine::from_items(&[("Esc", "close")])
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let _verbs = self.hint();
        let inner = Section::new("Fixture", theme).draw(area, frame.buffer_mut());
        frame.render_widget(Paragraph::new("body"), inner);
    }
}
"""

HAND_ROLLED = r"""
use crate::components::section::Section;

pub struct FixtureDialog;

impl FixtureDialog {
    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.border))
            .title(" Fixture ");
        let inner = block.inner(area);
        frame.render_widget(block, area);
        frame.render_widget(Paragraph::new("body"), inner);
    }
}
"""

TEST_FIXTURE = r"""
use crate::components::section::Section;

pub struct FixtureDialog;

impl FixtureDialog {
    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let inner = Section::new("Fixture", theme).draw(area, frame.buffer_mut());
        frame.render_widget(Paragraph::new("body"), inner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::widgets::{Block, Borders};

    fn hosted_rows(dialog: &mut FixtureDialog, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                frame.render_widget(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" Fixture "),
                    frame.area(),
                );
                dialog.render(frame, frame.area(), &theme);
            })
            .unwrap();
        Vec::new()
    }
}
"""

CAP_FIXTURE = r"""
pub struct FixtureDialog;

impl FixtureDialog {
    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let a = Block::default().borders(Borders::ALL);
        let b = Block::default().borders(Borders::ALL);
        let inner = a.inner(area);
        frame.render_widget(a, area);
        frame.render_widget(b, inner);
    }

    pub fn render_alt(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let c = Block::default().borders(Borders::ALL);
        frame.render_widget(c, area);
    }
}
"""

BACKGROUND_BLOCK = r"""
use crate::components::section::Section;

pub struct FixtureDialog;

impl FixtureDialog {
    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let backdrop = Block::default().style(Style::default().bg(theme.background));
        frame.render_widget(backdrop, area);
        let inner = Section::new("Fixture", theme).draw(area, frame.buffer_mut());
        frame.render_widget(Paragraph::new("body"), inner);
    }
}
"""


def _manifest_text(entries: list) -> str:
    lines = ["schema-version = 1", ""]
    for entry in entries:
        lines.append("[[exception]]")
        for key in ("path", "symbol", "count", "reason"):
            value = entry[key]
            if isinstance(value, int) and not isinstance(value, bool):
                lines.append("{} = {}".format(key, value))
            else:
                lines.append('{} = "{}"'.format(key, str(value).replace('"', '\\"')))
        lines.append("")
    return "\n".join(lines)


def _write_tree(tmp: Path, dialog_source: str, manifest: str) -> Path:
    dialogs = tmp / DIALOG_DIR
    dialogs.mkdir(parents=True, exist_ok=True)
    (dialogs / "fixture.rs").write_text(dialog_source, encoding="utf-8")
    (dialogs / "panel_list.rs").write_text(HAND_ROLLED, encoding="utf-8")
    picker = tmp / WORKTREE_PICKER
    picker.parent.mkdir(parents=True, exist_ok=True)
    picker.write_text(COMPLIANT, encoding="utf-8")
    app_render = tmp / APP_RENDER
    app_render.parent.mkdir(parents=True, exist_ok=True)
    # The guard scans only that one function in app/render.rs, because the file
    # otherwise paints the whole application.
    app_render.write_text(
        COMPLIANT.replace("pub fn render(", "pub fn {}(".format(APP_PICKER_FUNCTION)),
        encoding="utf-8",
    )
    manifest_path = tmp / MANIFEST_REL
    manifest_path.parent.mkdir(parents=True, exist_ok=True)
    manifest_path.write_text(manifest, encoding="utf-8")
    return tmp


def _run_fixture(dialog_source: str, entries: list) -> str:
    with tempfile.TemporaryDirectory() as raw:
        tmp = _write_tree(Path(raw), dialog_source, _manifest_text(entries))
        try:
            findings, _modules, _recorded = evaluate(tmp)
        except (ManifestError, FileNotFoundError) as exc:
            return "error: {}".format(exc)
        return "; ".join(f.render() for f in findings)


def self_test() -> int:
    """Inject each defect and prove the guard rejects it for the stated reason."""
    fixture_rel = (DIALOG_DIR / "fixture.rs").as_posix()
    recorded_fixture = [
        {
            "path": fixture_rel,
            "symbol": "render",
            "count": 1,
            "reason": "the fixture records its own frame",
        }
    ]

    cases = [
        ("compliant dialog", _run_fixture(COMPLIANT, []), ""),
        ("body-row footer", _run_fixture(BODY_ROW, []), "R2 hint-as-body-row"),
        ("body-row footer through a helper", _run_fixture(HELPER_ROW, []), "R2 hint-as-body-row"),
        ("unpainted hint", _run_fixture(UNPAINTED, []), "R1 hint-not-on-edge"),
        ("hand-rolled frame", _run_fixture(HAND_ROLLED, []), "R3 hand-rolled-frame"),
        (
            "recorded hand-rolled frame",
            _run_fixture(HAND_ROLLED, recorded_fixture),
            "",
        ),
        (
            "stale file entry",
            _run_fixture(
                COMPLIANT,
                [
                    {
                        "path": (DIALOG_DIR / "gone.rs").as_posix(),
                        "symbol": "render",
                        "count": 1,
                        "reason": "no such file",
                    }
                ],
            ),
            "R4 stale-exception",
        ),
        (
            "stale symbol entry",
            _run_fixture(
                COMPLIANT,
                [
                    {
                        "path": fixture_rel,
                        "symbol": "gone",
                        "count": 1,
                        "reason": "no such symbol",
                    }
                ],
            ),
            "R4 stale-exception",
        ),
        (
            "stale count entry",
            _run_fixture(
                COMPLIANT,
                [
                    {
                        "path": fixture_rel,
                        "symbol": "render",
                        "count": 2,
                        "reason": "no frames left",
                    }
                ],
            ),
            "R4 stale-exception",
        ),
        ("test-module fixture is not a production frame", _run_fixture(TEST_FIXTURE, []), ""),
        ("background block is not a frame", _run_fixture(BACKGROUND_BLOCK, []), ""),
        (
            "duplicate exception",
            _run_fixture(HAND_ROLLED, recorded_fixture + recorded_fixture),
            "duplicate exception",
        ),
    ]

    # The ceiling is independent of the record: two real frame-building
    # symbols, one valid entry each, so the only remaining failure is the cap.
    cases.append(
        (
            "exception ceiling",
            _run_fixture(
                CAP_FIXTURE,
                [
                    {
                        "path": fixture_rel,
                        "symbol": "render",
                        "count": 2,
                        "reason": "cap probe, first frame",
                    },
                    {
                        "path": fixture_rel,
                        "symbol": "render_alt",
                        "count": 1,
                        "reason": "cap probe, second frame",
                    },
                ],
            ),
            "the ceiling is 1",
        )
    )

    failures = 0
    for name, output, needle in cases:
        ok = needle in output if needle else output == ""
        if not ok:
            failures += 1
            print("  [FAIL] self-test: {}: expected {!r}, got {!r}".format(name, needle, output))
        else:
            print("  [PASS] self-test: {}: {!r}".format(name, needle or "accepted"))

    if failures:
        print("{} self-test case(s) FAILED.".format(failures))
        return 1
    print("All guard self-test cases passed.")
    return 0


def main(argv: list) -> int:
    parser = argparse.ArgumentParser(description="one dialog frame guard")
    parser.add_argument("--self-test", action="store_true", help="inject defects and prove it bites")
    parser.add_argument("--report", action="store_true", help="print the observed surface as TSV")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    try:
        findings, modules, recorded = evaluate(ROOT)
    except (ManifestError, FileNotFoundError) as exc:
        print("dialog-frame: {}".format(exc), file=sys.stderr)
        return 1

    if args.report:
        print(report(modules, recorded))
        return 0

    if findings:
        for finding in findings:
            print("dialog-frame: {}".format(finding.render()), file=sys.stderr)
        print(
            "dialog-frame: {} deviation(s) across {} dialog module(s). "
            "The hint belongs on the bottom edge (Section::hint) and the frame "
            "belongs to Section.".format(len(findings), len(modules)),
            file=sys.stderr,
        )
        return 1

    print(
        "dialog-frame ok: {} modules, {} recorded exception(s), no deviation".format(
            len(modules), len(recorded)
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
