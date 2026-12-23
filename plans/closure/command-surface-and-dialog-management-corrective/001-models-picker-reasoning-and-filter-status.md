# Command Surface and Dialog Management M001 — Closure Status

Status: closed

Source implementation plan: `plans/implementation/command-surface-and-dialog-management-corrective/001-models-picker-reasoning-and-filter.md`
Source subsystem roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M001
Repository baseline reviewed: `0dd6274e0` (2026-12-01)

## 1. Executive finding

The `/models` box now tells the truth about the models it lists, and it can say
why it knows.

Two defects were in the way and they were independent. The first was the
**ladder**: `ModelDialog::ladder` returned an empty option set for a model the
daemon had published no capability for, so every such row painted a muted dash
— which claimed the model accepts no reasoning level at all, when the truth is
that the daemon published nothing about it and the box was showing the
known-label ladder as a convenience vocabulary. The second was the **map**: the
capability map was filled only by `SessionSelectionLoad`, which the connection
dialog's own load happened to issue. `/models` never asked for it, so a session
that had never opened that dialog painted **every** row on the fallback ladder
— including rows whose model the daemon had published a real capability for.

Both are fixed at the source rather than papered over in the renderer. The
ladder is one derivation (`reasoning_options(capability)`), which always
yields at least `Inherit`, and it **marks** the fallback so the row can say
"these levels are a guess" instead of "this model accepts none". The map is
requested when the box opens (`App::ensure_model_capabilities`), and the box
paints from a snapshot taken at open, so the snapshot is never half a map.

Two presentational defects rode along. The typed filter is painted in the
theme's foreground rather than as raw text, and the `NOR`/`INS` badge holds a
**fixed column**: the body is a wrapped `Paragraph`, so a badge appended
straight after the query moved on every keystroke and a long query pushed it
onto a second row.

**Not claimed.** D7 is still open: `ModelDialog` does not override
`preferred_area`, so the box is still drawn at 60% of the frame width, and no
dialog width moved in this milestone.

## 2. Requirement-to-evidence matrix

| Criterion | Evidence | Result |
|---|---|---|
| A model the daemon published no capability for shows the known-label ladder, marked as a fallback, never a dash | `an_absent_capability_renders_the_known_label_ladder_as_a_fallback` (`crates/codegg-tui/src/components/dialogs/model.rs`) | met |
| A published capability renders exactly the labels it published and nothing else | `a_published_capability_renders_exactly_its_labels` (same file) | met |
| The capability map is requested when the box opens, and only when it is incomplete | `App::ensure_model_capabilities` (`crates/codegg-tui/src/app/modal.rs`) | met |
| The `NOR`/`INS` badge holds one column while the query grows, and a long query cannot push it to a second row | `the_badge_column_does_not_move_while_the_filter_grows` (`crates/codegg-tui/src/components/dialogs/model.rs`) | met |
| The filter is painted in the theme, not as raw text | `ModelDialog::filter_line` (same file) | met |
| The bottom edge carries the box's verbs, not a body row | `scripts/check_dialog_frame_conformance.py` — exit 0, "45 modules, 1 recorded exception(s), no deviation" | met |
| The live box opens on the truth ladder and its filter narrows | `plans/closure/command-surface-and-dialog-management-corrective/receipts/m001-models-empty.svg`, `m001-models-filter.svg` | met |

## 3. Production implementation evidence

- **One derivation.** `ModelDialog::ladder` resolves through
  `reasoning_options(self.capabilities.get(bare_model_id(model_id)))`, so the
  known-label fallback and the published ladder are the same code path with a
  different input. `ReasoningOptionSet` carries a `fallback` flag, which is
  what lets the row mark the guess.
- **The map is requested, not hoped for.** `App::ensure_model_capabilities`
  compares the catalog against the capability map and issues
  `TuiCommand::SessionSelectionLoad` only when a model is missing from it.
  The dialog's snapshot is taken at open, after the load is in flight, and the
  load is idempotent.
- **The badge is a column, not a tail.** `filter_line` computes the badge's
  width, clips the query to the room that remains, pads to the body's inner
  width and only then paints the badge — so the badge starts at the same
  column on every row, whatever the query is.

## 4. Verification run

- `cargo test -q -p codegg-tui --lib` — 3471 passed, 0 failed, 1 ignored.
- `cargo test -q -p codegg-tui --test tui_render` — 1256 passed, 1 failure that
  is **pre-existing** and unrelated (`worktree_command_routes_without_waiting_on_a_runtime_handle`,
  re-verified at the stashed baseline `0dd6274e0`).
- `python3 scripts/check_dialog_frame_conformance.py` — exit 0.
- `scripts/verify.sh full` — exit 100. The guard phase, the clippy gate and the
  trusted sandbox-helper build passed. The whole-workspace nextest sweep under the
  `ci` profile ran `18294 tests: 18294 passed, 0 failed, 12 skipped`. The bounded feature pass ran `5503 tests: 5497 passed, 6 failed, 5 skipped` when it was
  re-run to completion, and every one of its `6` failures is the pre-existing
  `lsp_completion_trajectory` red that the baseline `0dd6274e0` reproduces exactly
  (the findings below carry the evidence). The exit code is stated as it is rather than
  rounded to a claim this line did not earn.
- `scripts/verify.sh quick` — exit 0.

## 5. Residuals

- D7 (the `/models` box width) is open and is owned by the owner, not by this
  milestone.
- No capability was retrieved from a live provider in this environment, so the
  receipt shows the **fallback** ladder. That is the honest state of a lane with
  no provider configured, and the receipt says so on screen.

### Findings the line's sweep named

The whole-workspace sweep reaches past this milestone's own surface, so it
names four findings that are not this line's to fix. They are classified
here rather than folded in; the measured counts and the raw logs are in
[`receipts/verification-evidence.md`](receipts/verification-evidence.md).

- **`codegg-client::gui_client child_exit_before_readiness_returns_a_typed_startup_error`
  — pre-existing and flaky.** It fails identically at the baseline `0dd6274e0`
  in a detached worktree with its own target directory — 9 tests run, 8
  passed, 1 failed, and the one is this test — and `crates/codegg-client`
  carries no diff in this line. It then passed **12 of 12** repeat runs with
  the variant the fixture wants (`ChildExited("exit status exit status: 17")`),
  and it passed in the final whole-workspace sweep, so the red is a
  load-sensitive race in that fixture rather than a change here. It belongs to
  the `codegg-client` line and is **not** folded in.
- **`codegg::lsp_test_support lsp_completion_trajectory` — six tests, pre-existing
  and local-only.** They fail in the bounded feature pass and nowhere else:
  the whole-workspace sweep under the `ci` profile is clean, because that
  target is `required-features = ["lsp-test-support"]` (`Cargo.toml:408`) and
  CI never builds it. The baseline `0dd6274e0`, run in a detached worktree
  with its own target directory, reproduces the **identical six** — 12 tests
  run, 6 passed, 6 failed — against this tree's feature pass re-run to
  completion: 5503 tests run, 5497 passed, 6 failed, 5 skipped. No file in the
  LSP path carries a diff in this line: `git diff 0dd6274e0 -- crates/egglsp/
  crates/egglsp-test-server/ src/core/daemon_lsp.rs src/core/daemon_lsp_completion.rs
  tests/lsp_test_support/` is empty. **Not** folded in.
- **`tui_render::nested_runtime_command_dispatch::worktree_command_routes_without_waiting_on_a_runtime_handle`
  — a stale assertion, repaired out of scope.** It asserted the retired
  `/worktree` deep link, which `0c247005d` removed under an owner decision on
  the worktree-picker line; the fixture was never updated and fails identically
  at the baseline — `test result: FAILED. 0 passed; 1 failed`, panicking at
  `nested_runtime_command_dispatch.inc:156` with "/worktree must open the
  Workspace dashboard". The fixture now asserts the **current** contract — bare
  `/worktree` opens its own picker, the Workspace dashboard is absent, the
  route is not `Route::Workspace`, the list read is issued as a task, no toast,
  command mode exited — which is six assertions against the two it had.
- **`/worktree <name>` typed at the prompt never reaches the switch path** —
  pre-existing and out of scope. `App::slash_candidate_nodes` keeps "the last
  valid menu visible" when the filter matches no child, so Enter completes the
  highlighted `new` child and rewrites the typed line to `/worktree new`; the
  typed name never reaches `commands::worktree_picker::dispatch`. Observed
  directly: the prompt reads `/worktree no-such-worktree` before Enter, and
  after Enter the prompt is cleared, `command_mode` is false, `dialog` is
  `None`, no toast is raised and `pending_selector` is `None`. The completion
  path carries no diff in this line and the argument-source contract belongs to
  the worktree-picker line and ADR-0077. This line neither fixes it nor
  enshrines it: the repaired fixture drives **bare** `/worktree`.
