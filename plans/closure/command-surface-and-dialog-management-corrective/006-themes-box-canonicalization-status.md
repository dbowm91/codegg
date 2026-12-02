# Command Surface and Dialog Management M006 — Closure Status

Status: closed

Source implementation plan: `plans/implementation/command-surface-and-dialog-management-corrective/006-themes-box-canonicalization.md`
Source subsystem roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M006
Repository baseline reviewed: `0dd6274e0` (2026-12-01)

## 1. Executive finding

`/themes` is a list of names. The colour codes and the filled colour chips are
gone, the list wraps, and it filters with the same grammar every other list in
the app uses.

The box used to be two rows per theme, and the second row was five
`render_color_swatch` chips of `" {hex} "`. That was not only a matter of taste.
The row budget was `2 + (selected ? 1 : 0)` against `area.height - 6` while the
body rendered through `Wrap { trim: true }` — so a **wrapped** row was a
visual row the budget could not see, and at an inner height of 6 the budget
yielded zero themes: an empty body with no message. There was no filter, and
`select_up`/`select_down` clamped at both ends, so the last theme was a wall.

**A theme is a name, and the preview is the swatch.** One row per theme now
carries the marker and the display name and **none of the theme's own
colours**: moving the highlight repaints the whole interface in the candidate
theme, which is a better answer than a chip that costs a row each and shows a
colour the owner was about to see for real. The swatch and its four helpers
are deleted, and `scripts/check_no_hardcoded_selection_colours.py` loses its
`theme.rs` exemption with them — that guard **cannot detect a stale
exception**, so the removal is deliberate and re-running the guard is the
proof.

**The list is a ring; a page is a window.** `ListCursor` is built with
`ScrollPolicy::Wrap`, which had **no production caller** before this — the
policy existed and nothing used it. Stepping wraps at both ends: from the last
theme one `j` reaches the first, and from the first one `k` reaches the last.
Paging uses the same cursor and **clamps**, because a page is a window rather
than a step, and a page that wrapped would jump the owner past the end.

**The filter is the shared one.** `components/list_filter.rs` was extracted
from `panel_list.rs` and is now the filter grammar every list box uses, so this
box does not invent a third one. The visible count is derived **once**, from
the painted height, and the cursor's window arithmetic reads that number — so
the row the owner sees and the row `Enter` commits cannot disagree.

**Not claimed.** The box keeps its `legacy_height` and its 60% width; D7 is
still open and no dialog width moved in this milestone.

## 2. Requirement-to-evidence matrix

| Criterion | Evidence | Result |
|---|---|---|
| One theme is one row, carrying no colour code | `rows_are_one_line_and_carry_no_colour_code` (`crates/codegg-tui/src/components/dialogs/theme.rs`) | met |
| No cell paints a candidate theme's colour | `no_cell_paints_a_candidate_themes_colour` (same file) | met |
| Stepping wraps bottom → top and top → last | `wrap_moves_bottom_to_top_and_top_to_last` (same file) | met |
| Paging clamps rather than wrapping | `paging_does_not_wrap` (same file) | met |
| The filter narrows the list and is bounded | `filter_narrows_rows_and_is_bounded` (same file) | met |
| The filter matches the id as well as the display name | `the_filter_matches_the_id_as_well_as_the_display_name` (same file) | met |
| A small height still lists a theme | `small_height_still_lists_a_theme` (same file) | met |
| The hint sits on the bottom edge rather than in the body | `the_hint_sits_on_the_bottom_edge_rather_than_in_the_body` (same file) | met |
| The colour guard no longer carries a `theme.rs` exemption | `python3 scripts/check_no_hardcoded_selection_colours.py` — exit 0 | met |
| The live box shows names only, wraps, and filters | `plans/closure/command-surface-and-dialog-management-corrective/receipts/m006-themes.svg`, `m006-themes-filter.svg` | met |

## 3. Production implementation evidence

- **`push_theme_row` paints a name.** One theme is one row; the marker and the
  display name are the row's whole content. The selection fill is painted with
  the chrome's own tokens (`selection_text` on `selection`), not with the
  candidate's.
- **`ListCursor::page` is a clamped window step.** `Clamp` outcomes are
  unchanged, so every other caller of the cursor keeps its behaviour.
- **The shared filter is the only filter.** `components/list_filter.rs` owns
  the query grammar, the bounded length and the key outcomes (`Handled`,
  `Step(delta)`, `Page`, `Exit`), and both this box and the `/statusline` box
  read it.

## 4. Verification run

- `cargo test -q -p codegg-tui --lib` — 3471 passed, 0 failed, 1 ignored.
- `python3 scripts/check_no_hardcoded_selection_colours.py` — exit 0.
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

- One test was deleted with the swatch, as the plan recorded:
  `the_swatch_hex_reads_against_its_own_fill`. Its subject no longer exists.
- The `legacy_height` and the 60% width are unchanged and belong to D7.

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
