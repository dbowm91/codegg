# Git Panel and Diff Viewer Milestone GP003 — Closure Status

Status: **closed** (2026-12-21)

Source implementation plan:

- `plans/implementation/git-panel-and-diff-viewer/003-editable-split-diff-viewer.md`

Source subsystem roadmap:

- `plans/subsystems/git-panel-and-diff-viewer-roadmap.md#milestone-gp003--editable-split-pane-diff-viewer`

Applicable ADR:

- `plans/adrs/ADR-0107-daemon-owned-human-git-panel-and-editable-split-diff.md`

Repository baseline reviewed: `99ca14f15` on `feat/auto-20261217-8ab62ae2`

Implementation commit:

- `9b36623a3` — implement GP003 editable split diff viewer, diff browsers, docs, guards and banked budgets

## 1. Executive finding

GP003 is complete. A working-tree file diff now opens in the editor route as a split view: the daemon `old_content` baseline is painted read-only on the left from `app/state/diff_view.rs::EditableSplit`, and the live document editor paints the right pane directly from `DocumentSnapshot`. Edits go through the standard editor transaction path and save through the standard document pipeline. Aggregate, commit and commit-file diffs open as read-only hosted `Diff` browsers with per-file parsed patches, binary notices, truncation disclosure and explicit message states. `d` in Changes and `Enter`/`d` in History route through `commands/diff_viewer.rs::open_diff`, stale completions are fenced by request id and editor generation, Normal-mode Esc returns to the Git panel, and Insert-mode Esc stays a mode step. Focused `diff` tests are 100 passed / 0 failed (including `commands::diff_viewer` 11, `components::diff`, `components::dialogs::diff` and `unified_diff`), `git_panel` 20 passed, dialog Git 7 passed, `editor` 881 passed; the authority, vocabulary, legibility, comment, test-quality, toast-disposition and formatting checks pass; `scripts/verify.sh quick` passes. User-facing `docs/tui.md` notes and the live tui-test receipt remain for GP004.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Editable split view: read-only baseline left, live editable right, changed-line markers, save through document pipeline | `crates/codegg-tui/src/app/state/diff_view.rs::{DiffRequestKind,EditableSplit,DiffViewState,changed_ranges}`; `crates/codegg-tui/src/commands/diff_viewer.rs::{open_diff,open_working_file,apply_diff_finished,apply_editable_finished}`; `crates/codegg-tui/src/app/render.rs::App::render_editor_view`; `crates/codegg-tui/src/components/diff.rs::{DiffViewer::from_patch,render_baseline_pane}`; `commands::diff_viewer::tests::{opening_a_working_file_asks_the_daemon_for_old_and_new_bytes,editing_the_right_pane_dirties_and_saves_through_the_document_pipeline,the_split_paints_the_baseline_beside_the_live_editor_and_hides_the_tree}`; `components::diff::tests::{the_baseline_pane_marks_removed_lines_and_says_it_is_read_only,the_baseline_title_states_truncation_and_no_changes,side_by_side_paints_old_on_the_left_and_new_on_the_right}`; `unified_diff::tests::context_after_an_edit_keeps_old_and_new_numbers_in_step` | pass | The stateful test client applies `DocumentChange` and receives `DocumentSave` with the edited text; the baseline stays `one\ntwo\n`; the controller moves `DirtyLocal` then `Synced`; the baseline title carries read-only/truncated/no-changes variants. |
| Aggregate, commit and commit-file read-only browsers with per-file list, patch view, binary/truncated/empty states | `crates/codegg-tui/src/components/dialogs/diff.rs::{DiffBrowserDialog,DiffDialog}`; `commands::diff_viewer::tests::{aggregate_diff_adopts_a_read_only_browser_into_the_diff_panel,a_commit_file_diff_uses_a_single_read_only_viewer}`; `components::dialogs::diff::tests::{a_browser_parses_each_file_patch_and_merges_the_file_with_the_set_truncation,a_browser_renders_binary_files_as_an_explicit_notice,a_browser_with_one_file_skips_the_index,a_message_state_renders_the_title_and_the_message,esc_returns_to_the_git_panel_only_when_asked,s_toggles_the_browser_to_side_by_side}` | pass | Aggregate and commit diffs assert the editor has no attached document; the browser builds real hunks via `DiffViewer::from_patch`; the daemon GitDiff sources are GP001 contracts. |
| Panel wiring and key flow: `d`/Enter opens a diff; History opens commit diffs; Esc/back returns focus to the panel | `crates/codegg-tui/src/components/dialogs/git.rs` Changes/History `d` and Enter arms; `app/input.rs` `GitPanelOpenDiff`/`GitDiffReturnToPanel`; `app/types.rs`; `app/commands.rs::TuiCommand::GitDiffFinished`; `runtime/command_dispatch.rs`; `commands/git_panel.rs::{scope_key,format_git_error}`; `commands::diff_viewer::tests::{normal_esc_closes_the_editable_split_and_reopens_the_git_box,insert_esc_leaves_the_editable_split_open,returning_to_git_reopens_the_box_when_no_hosted_git_content_exists,returning_to_git_focuses_a_hosted_git_panel}`; dialog Git tests `changes_keys_emit_diff_view_graph_model_refresh_and_close` and `history_view_emits_commit_diff_view_switch_and_graph_toggle` | pass | Placeholder removed; Normal Esc closes the split and reopens/focuses Git; Insert Esc only changes mode; hosted Diff content is cleared on return. |
| Stale completions, bounded state and typed failures | `app/state/diff_view.rs::tests` (stale completion dropped by id, change-ranges split/coalesce, apply_result, refresh memo, document-generation binding, close cancels pending); `commands::diff_viewer::tests::a_working_file_error_surfaces_in_the_editor_notice`; `commands::diff_viewer::tests::a_stale_working_file_completion_is_dropped_by_request_id` | pass | Failures surface as editor notice, warning toast and Git panel notice; the toast site is recorded in `docs/toast-disposition.toml`. |
| Documentation, guards and counts | `architecture/tui.md` GP003 diff-viewer section + dated source verification; `.opencode/skills/tui/SKILL.md` diff bullet + dated source-verification line; `architecture/overview.md` Verified counts (TUI state modules 42/43 files, test functions 20,136) and GP003 reconciliation; banked `docs/comment-budget.toml`, `docs/skill-budget.toml`, `docs/test-portfolio.toml`, `docs/toast-disposition.toml` | pass | All banked via sanctioned writers; no hand-edited ceilings. |

## 3. Production implementation evidence

- **App-owned diff state:** `crates/codegg-tui/src/app/state/diff_view.rs` adds `DiffRequestKind` (`WorkingFile`, `Aggregate`, `Commit`, `CommitFile`), `EditableSplit` (baseline, old/new changed ranges, truncation, loading/error, return-to-Git flag, changed revision), `changed_ranges` via `similar::TextDiff::from_lines` with coalescing, revision-memoized `refresh_changed`, and `DiffViewState` with request-id fencing and editable-generation binding. It holds baseline text only, never live text.
- **Command path:** `crates/codegg-tui/src/commands/diff_viewer.rs` routes `open_diff` to `open_working_file` or `open_browser`/`open_commit_file`, issues `CoreRequest::GitDiff`, applies `GitDiffFinished` with stale-request fencing, and passes working-file results into `EditableSplit`. `return_to_git_panel` clears hosted Diff content and focuses a hosted Git panel or reopens the Git box.
- **Split rendering:** `crates/codegg-tui/src/app/render.rs::render_editor_view` gives the viewport to a 50/50 split with a one-column separator and a `Block` inner calculation that saturates at zero height; it hides the tree, computes changed ranges from the live snapshot and paints `render_baseline_pane` on the left and the standard `EditorWidget` on the right.
- **Read-only diff browser:** `crates/codegg-tui/src/components/diff.rs` adds `DiffViewer::{from_hunks,from_patch}`, real inline and paired side-by-side rendering through `render_content_in`, the `truncated` flag, and `render_baseline_pane` with removed-line markers and a read-only hint. `crates/codegg-tui/src/components/dialogs/diff.rs` adds browser title/message/return-to-Git state, per-file patch parsing, binary notice rendering, single-file skipping, and explicit no-changes/error messages.
- **Line-number correctness:** `crates/codegg-tui/src/unified_diff.rs::parse_patch` advances old/new counters before recording each equal/delete/insert line so old and new numbers diverge after edits; the regression is pinned by `context_after_an_edit_keeps_old_and_new_numbers_in_step`.
- **Editor integration:** `commands/editor.rs` closes an editable split when a different document opens or the view leaves, and handles Normal-mode Esc to close the split (returning to Git only when the split was opened from Git) while Insert-mode Esc remains the mode step. `commands/git_panel.rs`, `panels/hosted.rs`, `panels/mod.rs`, `app/mod.rs`, `app/types.rs`, `app/input.rs`, `app/commands.rs`, `runtime/command_dispatch.rs` and `components/editor.rs` carry the owned state, hosted reset, message/command arms and `CHROME_ROWS` visibility.
- **No daemon, protocol, storage or Cargo changes.** GP003 consumes the GP001 diff sources and GP002 panel entry points.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-tui --lib -- diff                         # 100 passed
cargo test -p codegg-tui --lib -- git_panel                    # 20 passed
cargo test -p codegg-tui --lib -- components::dialogs::git      # 7 passed
cargo test -p codegg-tui --lib -- editor                        # 881 passed
python3 scripts/check_tui_editor_text_authority.py
python3 scripts/check_tui_editor_key_authority.py
python3 scripts/check_project_vocabulary.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
python3 scripts/check_test_portfolio.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_toast_disposition.py
python3 scripts/audit_legibility.py --check
cargo fmt --all -- --check
scripts/verify.sh quick
```

Comment budget banked to 146,166 lines / 1,308,209 words across 1,699 files via `python3 scripts/check_comment_budget.py --bank`; skill budget banked to 28 skills / 373,154 bytes via `python3 scripts/check_first_party_skills.py --bank`; test portfolio banked to 20,136 functions via `python3 scripts/check_test_portfolio.py --bank --reason "GP003 editable split diff viewer adds focused state, render, and end-to-end diff tests"`; the new toast site was recorded via `python3 scripts/check_toast_disposition.py --write --decisions ...`. `architecture/overview.md` was re-measured: TUI state modules 41 → 42 (43 files) and test functions 20,106 → 20,136 (`crates/` 10,227).

### Results

All focused tests, guards, formatting and the quick gate passed. `scripts/verify.sh quick` exited 0. No `scripts/verify.sh full` was attempted and no push was performed.

## 5. Invariant review

- The right-pane text is the document controller snapshot; `EditableSplit` holds only the daemon baseline and changed ranges, never live text, and `check_tui_editor_text_authority.py` passes.
- Edits use `DocumentController::apply_local` through `handle_editor_key`; saves use `save_editor`, preserving dirty/conflict semantics and the existing save pipeline.
- Diff reads are bounded by the existing GP001 response limits; truncation is carried into the baseline title and browser header, and binary files render an explicit notice.
- History and aggregate diffs are read-only: they never attach an editor document, and no edit key can reach them.
- Stale diff responses are dropped by request id; working-file results additionally require matching path, scope and editor generation; a working-file error surfaces typed and clears its pending request.
- Existing `/review-change patch` `DiffDialog`/`DiffBrowserDialog` behavior is preserved and its focused tests still pass.

## 6. Failure and recovery review

- Missing active project/checkout, unavailable daemon or missing command channel produce typed panel notices and attach no diff.
- A stale request id after close or a different open is dropped without clearing newer state; pending editor edits continue through the standard document pipeline.
- A `GitDiff` error leaves the split unloaded with its error text, an editor notice, a warning toast and a Git panel notice; `return_to_git_panel` restores a usable Git panel.
- Normal-mode Esc closes the split before any mode change; Insert-mode Esc changes to Normal and leaves the split active; overlays (completion, LSP panel, command/search lines, palette) still consume Esc first.
- Narrow terminal sizes do not underflow: `render_baseline_pane` returns for areas under 4×3 and the right viewport uses saturating height arithmetic; the render test drives 24×8, 8×4, 3×2 and 1×1.

## 7. Compatibility and migration review

- New `TuiMsg`, `TuiCommand` and route/state variants are additive exhaustive-match arms; no persisted-state migration and no protocol/storage/Cargo change.
- `DiffViewer::{new,render_in,render_hunks_in}` and `DiffDialog`/`DiffBrowserDialog::new` remain for existing read-only diff callers.
- Unchanged behavior for other commands that open `DiffDialog` and for the Git panel command routes covered by `git_panel` and dialog Git suites.

## 8. Security review

- No TUI-side Git execution or filesystem read for diff facts; every diff, document open, change and save is a typed daemon request.
- The baseline is display-only App state and cannot be edited; all document mutations use the existing `DocumentController` writer-lease path.
- Request-id and generation fencing prevents stale daemon answers from being painted against a newer document or commit.
- No new secrets, shell interpolation, path resolution or authority path was introduced.

## 9. Documentation and operations

Updated `architecture/tui.md` with the GP003 editable split diff and read-only diff browser section, replaced the GP002 placeholder notes, and appended a dated source-verification paragraph. Updated `.opencode/skills/tui/SKILL.md` with the diff-viewer module bullet and appended a dated sentence to its single-line source verification. Updated `architecture/overview.md` Verified counts and the GP003 reconciliation. Comment, skill, test-portfolio and toast-disposition writers were used for their manifests.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | User-facing `docs/tui.md` diff-viewer guidance was not added in GP003 | Users have architecture/skill coverage but no user guide section yet | GP004 documentation updates. |
| low | Live `tui-test` receipt was not produced in GP003 | Behavior is covered by focused state/render/route tests and the quick gate, not a live terminal transcript | GP004 live `tui-test` receipt. |
| low | Pre-existing TUI baseline failures remain (`cargo test -p codegg-tui --lib async_cmd_tests::` two tests; `frontend_parity` compile failure on `SidebarWidget.agent_runs`/`run_groups`; `tui_render/tui_editor_cost.inc` missing `EditorWidget.profile`; `tui_render/invariants/capture.rs` missing `PanelCtx.keymap`) | Unrelated focused suites remain red at baseline | Excluded from GP003 evidence; untouched. |
| low | Word-level intra-line diff highlighting, inline hunk staging and three-way merge conflict resolution are not implemented | They are explicitly out of GP003 scope | Future milestone if requested. |

## 11. Roadmap disposition

Milestone GP003 closed; GP004 (`/git`, `/panels`, user-facing docs, live tui-test receipt, closure) becomes active.

## 12. Registry updates

Updated the roadmap status table and dated source-verification log, the registry active/implementation rows and history entry to record GP003 closed at implementation `9b36623a3`, cite this closure record, and promote GP004 active. Updated the living-list note and the workorder 7 progress log; no push was performed.
