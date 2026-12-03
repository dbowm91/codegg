# Legibility and Agent-Context Milestone Q002 — Closure Status

Status: conditionally closed
Source implementation plan: `plans/implementation/legibility-and-agent-context/002-tui-list-contract.md`
Source subsystem roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Repository baseline reviewed: `d32161e87`
Implementation commits: the single workstream commit carrying Q001–Q007 on `feat/auto-20261128-eff72923`

## 1. Executive finding

The five dead render bodies are gone, one shared row painter exists and is
adopted, and four more list boxes moved onto the one cursor. Two acceptance
criteria are **not** met and are recorded rather than forced: four filter
grammars still own their keys (a shared filter would change which keys do what),
and eight cursor definitions remain, five of them because the `@App`@ writes the
selection field directly and the render tests assert it. Conditionally closed on
that basis: every migrated surface scrolls correctly, with live receipts.

## 2. Requirement-to-evidence matrix

| Requirement (§13) | Evidence |
|---|---|
| No dead `impl Widget` body remains | 5 deleted, 665 lines; the audit's `dead_widget_bodies` is 1 and that one is named |
| One shared row painter | `crates/codegg-tui/src/components/list_paint.rs`; adopted by `dialogs/template.rs` |
| Cursor and window cannot disagree | `ListCursor` owns both; `review.rs` reads its painted height back |
| **Every list box uses the one cursor** | **not met** — 8 modules still define `select_up`/`select_down`; recorded in section 10 |
| **Every filter uses `ListFilter`** | **not met** — four grammars recorded as exceptions in section 10 |
| No public behaviour changes | ^@cargo test -p codegg-tui --lib` 3491 passed; `--test tui_render` 1257 passed |

## 3. Production implementation evidence

**Deleted** — `ConnectDialog` 316 lines, `ImportDialog` 139, `TreeDialog`
96, `TemplateDialog` 79, and a sixth the plan did not name: `GotoDialog` 35.
The sixth was invisible to the plan *and* to this milestone's own audit because
the detector required a bare `impl Widget` and the body was written
`impl ratatui::widgets::Widget`. The detector now accepts a qualified path,
which is why the metric reports one body rather than two.

**Retained** — `ShareDialog`'s 12-line body, because
`widget_and_component_render_paths_are_equivalent` draws through both and
asserts they agree. Plan §6.1 says keep a body a test calls and record why; the
rule is now stated in `architecture/testing.md`.

**New** — `components/list_paint.rs`: `row_budget` (saturating, clamped at
zero), `ListPaint`, `RowStyles` (theme tokens only) and `paint_list_rows`. It
composes into the caller's `Vec<Line>` rather than writing into a `Buffer`,
because a `Paragraph` owns wrapping and painting spans straight into a buffer
would clip instead of wrap — a rendering change, not a refactor.

Two things this milestone first shipped were deleted when the lint gate ran,
not silenced: a `paint_list_lines` wrapper with no production caller (the one
adopter paints several lines per row) and a zebra-ground option no box set.
Both were dead code that `cargo clippy -D warnings` refuses, and the wrapper's
four test cases now drive `paint_list_rows` directly instead.

**Migrated to `ListCursor`** — `review.rs` (selected and scroll became one
cursor plus the painted height), `research.rs` (hand-rolled window deleted),
`queue.rs` (`clamp_selection` became `place`), `security_review.rs` (kept its
deliberate hunk ring).

## 4. Verification executed

| Command | Result |
|---|---|
| `cargo test -p codegg-tui --lib` | 3491 passed, 0 failed, 1 ignored |
| `cargo test -p codegg-tui --test tui_render` | 1257 passed, 0 failed |
| `cargo test -p codegg-tui --lib connect::connect_restoration_tests` | 12 passed |
| `cargo test -p codegg-tui --lib goto` | 8 passed |
| `check_dialog_frame_conformance.py` | 45 modules, 1 exception |
| `check_no_hardcoded_selection_colours.py`, `check_tui_composer_key_authority.py` | pass |
| `tui-test` receipts at 150×45 and 240×45 | `receipts/`, indexed by `receipts.md` |

## 5. Invariant review

The reported defect was a cursor that moved while the window collapsed above it.
`ListCursor` now owns both the index and the offset, so a scroll fix cannot
land in one and not the other. `review.rs` reads its painted height back into
the cursor at render time, so a resize cannot leave the highlight off the fold.

## 6. Failure and recovery review

`row_budget` saturates rather than wrapping, so a docked panel shorter than its
chrome paints zero rows instead of a list into every row of the screen.
`paint_list_rows` never indexes past the row count, so a list reloaded
mid-render cannot panic.

**One migration broke a test family, and the local runs did not see it.**
`security_review.rs` replaced a public `selected_index` field with a
`cursor: ListCursor`, but `crates/codegg-tui/tests/security_permission/` still
assigned the field, so that family had not compiled since the migration. The
suites reported green above are `--lib` and `tui_render`; neither compiles it.
It is migrated to `cursor.set_index(..)` and `selected_index()`, the accessor is
`pub` because the field it replaced was, and the family now runs 55 tests green.
`verify.sh quick` compiles `--all-targets`, which is how the break surfaced.

## 7. Migration and compatibility review

Key handling is unchanged on every migrated box: the same keys do the same
things. That is precisely why the filters were not unified — `ListFilter`'s
grammar (a Normal/Insert gate and a three-rung Esc ladder) would have changed
what `j`, `k` and `Esc` do in boxes whose grammar differs today.

## 8. Security review

No authorization surface is touched. The `ConnectDialog` secret path was
re-verified while repairing its tests: the rendered frame must not contain the
typed secret, and the assertion that proves it still runs against the live
render path.

## 9. Documentation and operations

The retained duplicate and the one-cursor rule are recorded in
`architecture/testing.md`'s Guard catalogue. The live receipts are the
operator-facing evidence.

## 10. Unresolved findings

- **medium** — eight modules still define `select_up`/`select_down`:
  `mcp.rs` (three cursors), `question.rs`, `session.rs` (59 uses, keyed by row
  index), `model.rs`, plus thin delegating wrappers in the migrated boxes.
  `question.rs` and `model.rs` are blocked on the `App` writing
  `.selected_question` and `.selected` directly
  (`crates/codegg-tui/src/app/mod.rs`) while `tests/tui_render/tui.inc` asserts
  those fields. Migrating them is an App-level change, not a dialog change.
- **medium** — four filters keep their own grammar (`command.rs`, `template.rs`,
  `session.rs`, `model.rs`). `model.rs`'s grammar already matches
  `ListFilter`'s and is the next candidate.
- **low** — `keybind.rs` passed `visible = 0` into the cursor, which is the
  reported bug in latent form; the migrated call now passes the real height.

## 11. Roadmap disposition

Q002 is conditionally closed. The condition is the eight cursor definitions and
four filter grammars above; both are named surfaces with named blockers, not
unexamined remainders.

## 12. Registry updates

The roadmap's milestone table records Q002 as conditionally closed. A follow-up
is owed for the `App`-owned selection fields in `question.rs` and
`model.rs`; it is not registered as a separate plan because the roadmap's
scope already covers it and the blocker is one field pair, not a contract.
