# Command Hierarchy and Completion Milestone 002 — Level-Aware Completion

Status: draft — not ready for handoff
Repository baseline: `77f32ebe` (2026-11-28)

Source roadmap: `plans/subsystems/command-hierarchy-and-completion-roadmap.md` §7.2
Depends on: M001 (`plans/implementation/command-hierarchy-and-completion/001-catalog-schema-and-command-tree.md`)

Primary class: **capability**.

## 1. Objective

Make the composer's slash popup a tree navigator: a bare `/` lists top-level commands only,
a space lists that command's children, the list is alphabetical, narrows as the user types,
completes with `Tab`, and wraps at both ends. `Enter` runs a leaf and narrows a parent; a
leaf missing a required argument says what it accepts.

## 2. Why this milestone is ready

M001 supplies the resolver and the ordered tree, and it changes no composer code, so this
milestone starts from a green tree and a green `quick`. The popup already exists and is
already the single rendering path; this milestone changes what feeds it.

**Example substitution (2026-11-28).** The catalog declares form children for only two
commands at this baseline: `/agents` (`--all`, `diff`, `reload`, `show`, `validate`) and
`/collaborators` (`presence`). `/memory` gains children in M003, which merges its leaf ids
into forms, so the level proof here uses `/agents` and `/collaborators` and M003's exit
carries the `/memory ` demonstration. Nothing about the machinery changes.

## 3. Current implementation evidence

- `App::completion_rows` filters `slash_completions` with
  `fuzzy_score(filter, item_name)` where `filter` is the raw text after `/`, spaces
  included. On an empty filter every row scores `usize::MAX` and declaration order
  survives; on a scored filter it sorts by score with no tiebreak. Alphabetic order is not
  implemented anywhere.
- `completion_sel` movement is duplicated three times and clamps at both ends, so neither
  direction wraps.
- `accept_completion` replaces the whole buffer from the last `/` and is reached from
  `Enter` at two sites; `Tab` is unbound in the composer.
- `slash_completions` is a flat `Vec<CompletionItem>` rebuilt from
  `CommandRegistry::commands()` on every project switch.
- Because the filter keeps the space and no label contains one, `fuzzy_score` never
  consumes the query and returns 0 for every row (`src/util/fuzzy.rs` returns 0 when the
  query is not exhausted). So `/memory ` — and any command followed by a space — falls to
  `No results`. That is the concrete defect this milestone removes.

## 4. Invariants that must not regress

- One popup, one renderer. No second completion surface.
- `Enter` still runs a leaf command; `Tab` never executes anything.
- The popup is at most eight rows and keeps the selection visible.
- File and agent completion are unchanged.
- The catalog remains the only source of the rows; the TUI holds no path table.

## 5. Scope

### In scope

- Derive the completion level from the typed text: the completed prefix resolves to a
  node, and the trailing segment filters that node's children.
- Alphabetical ordering at every level, case-insensitive with a byte-order tiebreak.
- Wrap-around in one shared movement helper used by all three call sites.
- `Tab` completes the highlighted segment without executing.
- `Enter` on a parent narrows; `Enter` on a leaf runs; a leaf that requires an argument and
  was given none prints `accepted args: <argument_hint>`.
- Render the level: the row label is the segment, the description is the form summary, and
  the popup border shows the resolved path.
- A bare `/` never lists a sub-command: top-level names only.

### Explicitly out of scope

- Any curated top-level subset. The owner's answer is that the top level is the command set,
  not a selected tier; M005 only enforces that no sub-command leaks into it.
- Migrating any command (M003/M004).
- The desktop frontend.
- Any change to `command_catalog.rs`.

## 6. Required production changes

### Core/domain

None. The tree comes from M001.

### Frontend or operator surface

- `App`: a `slash_level()` derivation returning the resolved node plus the trailing
  segment, and `completion_rows` rewritten to read it instead of the flat vector.
  `slash_completions` stops being the slash source; keep it deleted rather than stale, so
  no second list can drift.
- `App::move_completion(delta)`: one helper with modular arithmetic; the three duplicated
  blocks call it.
- `App::complete_segment()` for `Tab`: replace only the current segment, append a space when
  the node has children, and never call the executor. `accept_completion` keeps its
  `Enter` behaviour for leaves and delegates to `complete_segment` for parents.
- `render_completions`: label per level, summary as the description, breadcrumb in the
  border, and no `No results` box for a leaf that simply takes an argument — show the
  argument hint instead.
- Key binding: `Tab` is consulted **before** the editor's own `Tab` action, and only while
  `show_completions` is true with `CompletionType::Slash`. The editor's `Tab` is unchanged
  everywhere else.

### Security and authorization

None. Completion executes nothing.

### Documentation and static guards

`docs/tui.md` gains the composer keys and the level behaviour. No guard change.

## 7. Ordered work packages

### Work package A — Level derivation

Split the typed text at the last whitespace, resolve the completed prefix through the tree,
and expose the node plus the trailing segment. Acceptance: `/`, `/memory`, `/memory `,
`/memory s`, and `/lsp preview ` each produce the documented level.

### Work package B — Rows

Filter the node's children by the trailing segment (prefix-first, then substring), sort
alphabetically, and return the items the renderer consumes. At the root with no segment, the
rows are the top-level names and nothing else. Acceptance: an empty segment lists every
child in alphabetical order; a one-character segment narrows without reordering by score; a
bare `/` contains no sub-command.

### Work package C — Wrap-around

One `move_completion(delta)` helper; down from the last index yields 0, up from 0 yields the
last. Replace the three duplicated blocks. Acceptance: index tests at both boundaries and
on a single-row list.

### Work package D — `Tab`

Bind `Tab` in the composer ahead of the editor action while the slash popup is open.
`Tab` fills the highlighted segment, leaves the cursor at the end, appends a space when the
node has children, and does not execute. Acceptance: a test asserts the buffer text after
`Tab` and asserts that no command ran.

### Work package E — `Enter` semantics

`Enter` on a parent completes and narrows; on a leaf it runs; with a partial segment that
matches exactly one child it completes to that child; with several it does nothing and
leaves the popup open; on a leaf whose form requires an argument and has none, it prints
`accepted args: <argument_hint>` and does not dispatch. Acceptance: tests for all five
cases.

### Work package F — Rendering

Breadcrumb in the popup border (`/lsp › preview`), segment-only labels, summaries as
descriptions, argument hint for a leaf. Acceptance: a recorded frame per case.

## 8. Failure, cancellation, restart, and contention semantics

An unresolvable prefix leaves the popup showing the last level rather than an empty list;
`Esc` closes the popup and does not clear the buffer (the current `Esc` behaviour that
clears a typed command is a separate complaint and is not changed here).

## 9. Compatibility and migration

No catalog or wire change. At this milestone the flat hyphenated spellings are still the
only spelling and every one of them still runs, because the catalog is untouched until M003
merges the families. M002 changes presentation only: it groups the existing commands into a
tree and adds levels, `Tab`, wrap and alphabetical order. **D2 forbids a `legacy` field**,
so M003 deletes the flat spellings outright rather than leaving them resolvable beside the
new paths — a retired name must resolve to nothing.

## 10. Required tests

### Focused unit tests

- Level derivation for the five inputs in work package A.
- Alphabetical ordering, including a case-insensitive tiebreak.
- Wrap arithmetic at both boundaries and with one row.
- `Tab` fills and does not execute; `Enter` narrows on a parent and runs a leaf.

### Integration tests

- A render test for each level's rows and for the breadcrumb.
- File and agent completion unchanged: one existing test each stays green.

### Security and negative tests

- `Tab` with the popup closed leaves the editor's `Tab` behaviour intact.

### Migration and compatibility tests

None in this milestone.

## 11. Required verification commands

```bash
cargo test -p codegg-tui -- completion
cargo test -p codegg-tui --test tui_render -- completion
scripts/verify.sh quick
```

plus a `tui-test` receipt for `/agents `/`/collaborators `, `Tab`, and one wrap at
each end (`/memory ` joins in M003).

## 12. Documentation updates

`docs/tui.md`: the composer keys (`Tab` completes, `Enter` runs or narrows) and the level
behaviour.

## 13. Acceptance criteria

1. `/agents ` lists `--all`, `diff`, `reload`, `show`, `validate` in alphabetical order, not
   an empty popup, and `/collaborators ` lists `presence`; `/memory ` is proved in M003 once
   the family exists.
2. A bare `/` lists top-level commands only, with no sub-command among them.
3. A one-character segment narrows the list without reordering by score.
4. `Tab` fills the highlighted segment and executes nothing, and is bound only while the
   popup is open.
5. Down from the last row selects the first; up from the first selects the last.
6. `Enter` on a parent narrows; on a leaf it runs; a leaf missing a required argument prints
   `accepted args: <hint>`.
7. The popup still renders at most eight rows with the selection visible.
8. A recorded frame exists for each of 1, 2, 4 and 5.

## 14. Stop conditions

- `Tab` cannot be given precedence over the editor action without changing the editor's
  keymap contract. Report; do not silently rebind `Tab` globally.
- The level cannot be derived from the buffer without a second parser. Report; do not add a
  TUI-side path table.
- A required render change would need a second popup. Report.

## 15. Closure evidence required

- Test output for the five focused groups.
- The recorded frames.
- The `tui-test` receipt.
- `scripts/verify.sh quick` output.

## 16. Handoff notes

Presentation only: nothing here renames or retires a command. The win is that `/memory `
stops being an empty popup and starts being a menu, which is the precondition for M003's
migration being a catalog edit rather than a second UX change.
