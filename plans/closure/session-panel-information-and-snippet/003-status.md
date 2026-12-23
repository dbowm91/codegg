# Session Panel Milestone P003 — Closure Status

Status: conditionally closed — the SQLite restore and live `/statusline` evidence are added; §13.8 paging is now covered by the status-line box test, and the orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. The selected-block assumption remains: the restart path seeds SQLite directly, and `SectionSpec`/`SPECS` expose no block metadata, so the block selection the editor reads is not proven from the durable record.

Source implementation plan:

- `plans/implementation/session-panel-information-and-snippet/003-section-editor-on-e.md`

Source subsystem roadmap:

- `plans/subsystems/session-panel-information-and-snippet-addendum.md`

Repository baseline reviewed: `1c40b84cb` (the implementation remains uncommitted in the shared worktree `feat/auto-20261128-eff72923`).

Implementation commits or pull requests:

- None claimed.


### Status correction 2026-12-05 — the quick gate is discharged, the selected-block assumption is not

Old text:
> Status: conditionally closed — the SQLite restore and live `/statusline` evidence are added; §13.8 paging is now covered by the status-line box test, while the selected-block assumption and the orchestrator's final repository gate remain.

New text:
> Status: conditionally closed — the SQLite restore and live `/statusline` evidence are added; §13.8 paging is now covered by the status-line box test, and the orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. The selected-block assumption remains: the restart path seeds SQLite directly, and `SectionSpec`/`SPECS` expose no block metadata, so the block selection the editor reads is not proven from the durable record.

Reason: The orchestrator’s `quick` gate is discharged. The selected-block assumption remains: the restart path seeds SQLite directly, and `SectionSpec`/`SPECS` expose no block metadata, so the block selection the editor reads is not proven from the durable record.

## 1. Executive finding

The section editor is implemented and has focused unit, render-family, and live-frame evidence. This pass adds the SQLite-backed startup restore test `session_panel_sections_restore_the_stored_order_after_restart`, a live `/statusline` frame at 150x45, a source-level paging-consumer sweep, and a rendered-output regression for status-line Ctrl+U/Ctrl+D paging. The former two `tui_side_panels` failures are not reproduced and are withdrawn as current findings.

P003 remains **conditionally closed**, not closed. Criterion 5 has SQLite-backed restart/read-back evidence, but the test seeds the preference directly and does not drive the dialog's asynchronous `Enter` commit end-to-end. Criterion 8 is now met in the audited consumer set: `StatusLineDialog::handle_key` consumes `KeyOutcome::Page(delta)` and pages its visible list window. The selected-block reorder model remains an assumption because `SectionSpec`/`SPECS` expose no block metadata. The orchestrator's final repository gate remains outstanding.

## 2. Requirement-to-evidence matrix

| §13 requirement | Running evidence | Result |
|---|---|---|
| 1. `e` on a focused Session panel opens the box; the composer receives nothing. | `session_panel_sections::e_on_the_focused_session_panel_opens_the_editor_and_never_reaches_the_composer`; `session_panel_sections::e_in_insert_mode_stays_composer_text_and_never_opens_the_editor`; receipt `p003-section-editor-150x45.png`. | MET |
| 2. Space toggles; a required row refuses with a visible reason. | `the_required_row_refuses_a_space_toggle_with_a_rendered_reason`; unit `required_vitals_refuses_a_toggle_with_a_visible_reason`; receipt `p003-section-editor-150x45-required-refusal.png` renders the refusal. | MET |
| 3. `J`/`K` move a row within its block and never across one. | `enter_commits_the_reordered_selection_and_the_panel_paints_the_new_order`; `reordering_an_unselected_row_refuses_with_a_rendered_reason`; unit `uppercase_j_and_k_reorder_only_inside_the_selected_section_block`. | PARTIAL — tested under the single-selected-block assumption (§6); the registry has no block metadata. |
| 4. The panel behind the box reflects every toggle before `Enter`. | `enter_commits_the_reordered_selection_and_the_panel_paints_the_new_order` checks the live selection before `Enter` and the painted column order; `reordering_an_unselected_row_refuses_with_a_rendered_reason` checks the toggle preview. | MET |
| 5. `Enter` persists and closes; a restart shows the same set in the same order. | `commands::appearance::tests::session_panel_sections_restore_the_stored_order_after_restart` uses `UserPreferences` backed by migrated in-memory SQLite, creates a fresh configured `App`, restores the stored selection, and asserts exact order `todos,git,vitals`. | PARTIAL — restart/read-back is proved; the test seeds SQLite directly rather than driving `Enter` through the asynchronous writer. |
| 6. `Esc` restores the opened ids exactly; the stored value is unchanged. | `typing_narrows_the_list_and_esc_steps_back_to_normal_without_losing_the_query`; unit `enter_commits_and_escape_restores_the_opening_order`; receipt `p003-section-editor-150x45-after-esc.png`. Cancel emits no commit intent. | MET for selection/cancel intent; no store-level unchanged-value read is asserted. |
| 7. `h`/`l`/`J`/`K` are text in Insert mode. | `insert_mode_keeps_h_l_j_and_k_as_filter_text`; `typing_narrows_the_list_and_esc_steps_back_to_normal_without_losing_the_query`; `e_in_insert_mode_stays_composer_text_and_never_opens_the_editor`. | MET |
| 8. `Ctrl+U`/`Ctrl+D` page every list box. | Source sweep: `SessionPanelSectionsDialog`, `PanelManagerDialog`, `ThemePickerDialog`, `SnippetDialog`, and Logs `InfoDialog` handle `KeyOutcome::Page`; `StatusLineDialog::handle_key` now handles `KeyOutcome::Page(delta)`. `status_line::tests::control_u_and_control_d_page_the_rendered_status_line_list` verifies the visible highlight moves with Ctrl+D and returns to the first row with Ctrl+U. | MET — the only audited gap is resolved; other consumers were source-audited, not individually rerun here. |
| 9. The focused panel's hint row names `e`. | `the_focused_session_panel_hint_names_the_section_editor`; live editor receipts show `e sections` in the panel hint row. | MET |
| 10. `/statusline`'s box behaves exactly as before. | `cargo test -p codegg-tui --lib --locked -- status_line` (18 passed); live receipt `p003-statusline-150x45.png` shows the real Status Line box over the Session panel. Existing non-paging behavior is preserved; the additive paging behavior is required by criterion 8 and covered by a rendered-output regression. | MET for prior behavior, with criterion 8 paging added. |

## 3. Production implementation evidence

- `crates/codegg-tui/src/components/dialogs/session_panel_sections.rs::SessionPanelSectionsDialog` owns the copy (`original`/`selection`), the filter, the notice, and `handle_key`/`toggle_highlighted`/`move_highlighted`/`dialog_esc_disposition`.
- `crates/codegg-tui/src/components/session_sections.rs::SPECS` is the one registry; `SectionId::VITALS` is the only `required` spec. `SectionSpec` exposes no block/group field.
- `crates/codegg-tui/src/components/list_filter.rs::ListFilter::handle_key` reports `KeyOutcome::Page` for exact `Ctrl+U`/`Ctrl+D` and `KeyOutcome::Exit` for a Normal-mode Esc.
- `StatusLineDialog::handle_key` now consumes `KeyOutcome::Page(delta)` via `StatusLineDialog::page`; `status_line::tests::control_u_and_control_d_page_the_rendered_status_line_list` checks both rendered directions. `SessionPanelSectionsDialog::page` supplies the sibling page arithmetic.
- `crates/codegg-tui/src/panels/session.rs::section_editor_key` claims plain `e`; `SessionPanel::composer_hints` renders `e sections`.
- `crates/codegg-tui/src/app/input.rs::process_msg` routes the four `SessionPanelSections` messages; `crates/codegg-tui/src/commands/appearance.rs` owns `dispatch_session_panel_sections`, `commit_session_panel_sections` and `revert_session_panel_sections`.
- `commands/appearance.rs::session_panel_sections_restore_the_stored_order_after_restart` seeds migrated SQLite through `UserPreferences`, builds a fresh configured `App`, and checks the stored selection after startup restore; it does not exercise the dialog's asynchronous `Enter` write.
- `Dialog::SessionPanelSections` (`app/types.rs`) and `DialogType::SessionPanelSections` (`components/component.rs`) are distinct from `StatusLine`. The box is mounted with `App::push_dialog`.

## 4. Verification executed

Every row is a command this session actually ran. `scripts/verify.sh` was not run; the orchestrator owns it.

| Command | Exit | Observed result |
|---|---|---|
| `cargo test -p codegg-tui --lib --locked session_panel_sections` | 0 | 9 passed; 0 failed, including the SQLite restore test. |
| `cargo test -p codegg-tui --lib list_filter` | 0 | 6 passed; 0 failed. |
| `cargo test -p codegg-tui --lib panels::session` | 0 | 1 passed; 0 failed. |
| `cargo test -p codegg-tui --lib --locked status_line` | 0 | 17 passed; 0 failed. |
| `cargo test -p codegg-tui --test tui_render -- session_panel_sections` | 0 | 10 passed; 0 failed (with the temporary family-root registration described below). |
| `cargo test -p codegg-tui --test tui_render --locked -- tui_side_panels` | 0 | 36 passed; 0 failed; 1253 filtered out. The two failures reported in the prior draft passed on this rerun. |
| `cargo build --locked -p codegg-cli` | 0 | `target/debug/codegg` built for the live captures. |
| `tui-test --session p003-statusline-live-20261204 screenshot /Users/davidbowman/projects/codegg/.worktrees/feat-auto-20261128-eff72923/plans/closure/session-panel-information-and-snippet/receipts/p003-statusline-150x45.png` | 0 | Captured the live Status Line box over the Session panel at 150x45. |
| `rustfmt --edition 2021 --check crates/codegg-tui/src/commands/appearance.rs crates/codegg-tui/src/components/dialogs/session_panel_sections.rs crates/codegg-tui/tests/tui_render/session_panel_sections.inc crates/codegg-tui/tests/tui_render/session_panel.inc` | 0 | All owned Rust files formatted. |
| `python3 scripts/check_test_assertion_quality.py` | 0 | No finding for the new member. |
| `python3 scripts/check_test_duplication.py` | 0 | No finding for the new member. |
| `python3 scripts/check_comment_budget.py` | 0 | Guard passed. |
| `python3 scripts/rust_test_scan.py --validate` | 0 | All checks pass; no test-scan residual or newline-mask drift. |
| `tui-test sessions` | 0 | `no active sessions`. |
| `scripts/verify.sh quick` / `scoped` | not run | Orchestrator-owned final repository gate. |

### Paging follow-up (2026-12-04)

| Command | Exit | Observed result |
|---|---|---|
| `cargo test -p codegg-tui --lib --locked -- status_line::tests::control_u_and_control_d_page_the_rendered_status_line_list` | 0 | 1 passed; 0 failed; 3658 filtered out. |
| `cargo test -p codegg-tui --lib --locked -- status_line` | 0 | 18 passed; 0 failed; 3641 filtered out. |
| `cargo test -p codegg-tui --lib --locked -- list_filter` | 0 | 6 passed; 0 failed; 3653 filtered out. |
| `rustfmt --edition 2021 --check crates/codegg-tui/src/components/dialogs/status_line.rs` | 1 initially; 0 after formatting | Initial check found only rustfmt line wrapping; `rustfmt --edition 2021 crates/codegg-tui/src/components/dialogs/status_line.rs` exited 0, and the subsequent check exited 0. |
| `python3 scripts/check_comment_budget.py` | 0 | Comment budget guard passed. |

The family root is orchestrator-owned, so the member's two-line registration was added temporarily to obtain the run and then removed. `shasum -a 256` of `crates/codegg-tui/tests/tui_render/mod.rs` was identical before and after (`eb529524da264c9ce1b23de8144d98784cf8a1d595e624389250d4ed5f80cdd0`), and the file's uncommitted modification predates this work. The registration block remains an orchestrator integration item.

The live TUI session was closed. The isolated daemon was stopped with `kill -TERM 79876`; `lsof -U -nP` showed no remaining socket path under the worktree or `/tmp/codegg-p003-statusline-daemon`. No repo-local Unix socket remains.

## 5. Render member and receipts

`crates/codegg-tui/tests/tui_render/session_panel_sections.inc` — ten tests, all reading
painted rows or app-visible state, every key press through `App::on_key`/`App::process_msg`:

| Test | Property |
|---|---|
| `the_editor_opens_as_its_own_modal_box_over_a_still_painted_panel` | `Dialog::SessionPanelSections` is mounted, its type is not `StatusLine`, its title paints exactly once, and the Session panel still paints behind it. |
| `every_registered_section_paints_and_only_the_required_row_is_marked_required` | All 16 `SPECS` rows paint; exactly one row carries ` required`; it is Vitals, marked `[·]`, ordered first. |
| `the_required_row_refuses_a_space_toggle_with_a_rendered_reason` | The refusal sentence paints and no selection preview occurs. |
| `typing_narrows_the_list_and_esc_steps_back_to_normal_without_losing_the_query` | Insert typing narrows to one row, the query survives the Insert→Normal Esc step, and the next Esc leaves with the opening selection. |
| `control_d_and_control_u_page_the_section_list` | `Ctrl+D` moves the window and the highlight; `Ctrl+U` returns to the first row. |
| `reordering_an_unselected_row_refuses_with_a_rendered_reason` | "Only selected sections can be reordered" paints and nothing moves. |
| `enter_commits_the_reordered_selection_and_the_panel_paints_the_new_order` | The preview carries `J`'s order before `Enter`; `Enter` commits it and the panel column paints Git before Session. |
| `the_focused_session_panel_hint_names_the_section_editor` | A focused panel renders `e sections`; an unfocused one renders no hint. |
| `e_on_the_focused_session_panel_opens_the_editor_and_never_reaches_the_composer` | `e` opens the editor and leaves the composer empty. |
| `e_in_insert_mode_stays_composer_text_and_never_opens_the_editor` | In Insert the panel does not claim `e`; it is composer text. |

Receipts in `plans/closure/session-panel-information-and-snippet/receipts/`, captured with
`tui-test` from `target/debug/codegg` built by the command in §4, launched as
`codegg --standalone --cwd /tmp/p003-receipt2/project`:

| File | Grid | State |
|---|---|---|
| `p003-section-editor-150x45.png` | 150x45 | The editor open over the focused Session panel, all 16 rows, Vitals required. |
| `p003-section-editor-150x45-required-refusal.png` | 150x45 | Space on Vitals: the refusal sentence is on the notice row. |
| `p003-section-editor-150x45-after-esc.png` | 150x45 | The editor closed by Esc; the panel is unchanged and still focused. |
| `p003-section-editor-240x45.png` | 240x45 | The same editor at the wider grid. |
| `p003-statusline-150x45.png` | 150x45 | Live `/statusline` Status Line box with the Session panel still painted behind it. |

The three 150x45 frames are one session (open, refuse, leave); the 240x45 frame is the same
session after a resize and a reopen, so the pair proves the layout, not two app builds.

## 6. Assumptions

- **One reorderable block.** `SectionSpec` has no block field, so the selected ids are the
  only ordered, reorderable block and inactive rows follow in registry order. `J`/`K` never
  move an unselected row; the refusal is rendered. This needs the parent's acceptance or a
  registry contract change.
- **Normal mode only.** A focused panel owns the keyboard in Normal mode;
  `SidePanel::claims_insert_keys` defaults false and `SessionPanel` does not override it, so
  `e` is composer text in Insert (measured by the member's Insert test).
- **One writer.** The dialog holds a copy; `commands/appearance.rs` owns the preference write,
  and only the commit intent reaches it.

## 7. Failure, cancellation, restart and contention

- Cancel: `Esc` returns the ids captured on open and emits no commit intent. The persisted value is not read back on this path, so unchanged storage is inferred from the absence of a commit, not asserted by a store-level cancel test.
- Failure presentation: no injected write failure ran. `commit_session_panel_sections` follows `commit_status_line` (toast on config save failure, log on preference failure); that path is source-verified, not exercised.
- Restart: `session_panel_sections_restore_the_stored_order_after_restart` migrates an in-memory SQLite pool, writes the ordered value through `UserPreferences`, then attaches the same preferences to a fresh configured `App` and verifies startup restore preserves `todos,git,vitals`. The test directly seeds the store; it does not execute the dialog `Enter` message and wait for its asynchronous write.
- Paging: source audit confirms the section editor, panel manager, theme picker, snippet box and Logs info box handle `KeyOutcome::Page`. `StatusLineDialog::handle_key` explicitly ignores it (`KeyOutcome::Page(_) => None`), so `/statusline` currently does not page. See the acceptance/scope conflict and bounded proposal in §11; this worker did not change that unowned dialog.
- Contention/non-regression: the latest `tui_side_panels` run passed 36/36, including the two tests previously reported failing. Those failures are withdrawn as current evidence; no P003-specific contention defect was reproduced.

## 8. Migration and compatibility

No wire change, no schema migration, no new preference key. The editor edits the existing
ordered selection; unknown ids are dropped at paint by `SessionPanelSelection`. Older-build
compatibility was not exercised.

## 9. Security review

The editor edits a local display preference. It performs no filesystem traversal, network
request, permission grant or command execution. No new trust boundary is introduced.

## 10. Documentation and operations

`architecture/tui.md` ("Session panel section editor") and `docs/tui.md` ("Editing Session
panel sections") are present and name the same symbols as this record. No `docs/cli.md`
change is required because no command was added.

## 11. Unresolved findings

| Severity | Finding | Required action |
|---|---|---|
| Medium | The render-family member's permanent registration belongs to the orchestrator-owned family root; 10 tests passed with a temporary registration that was removed. | Integrate the two-line member registration in the family root during orchestration; do not edit that root in this scope. |
| Medium | The SQLite restart test seeds the stored preference directly; the complete dialog `Enter` → asynchronous write → fresh-app restore path is not exercised. | Add or authorize an end-to-end persistence test through the commit message and writer before claiming the full §13.5 round trip. |
| Resolved | **OLD expectation:** “`StatusLineDialog::handle_key` ignores `KeyOutcome::Page(_)`.” **NEW expectation (criterion 8):** “`Ctrl+U`/`Ctrl+D` page **every list box**, not only this one.” `StatusLineDialog::handle_key` now routes `KeyOutcome::Page(delta)` to `self.page(delta)`; `control_u_and_control_d_page_the_rendered_status_line_list` verifies the painted window in both directions. | Resolved in `crates/codegg-tui/src/components/dialogs/status_line.rs`; `list_filter.rs` was not changed. |
| Low | The selected-block reorder rule is assumed: `SectionSpec`/`SPECS` provide no block membership metadata. | Parent/owner accepts the single-selected-block model or assigns a registry-contract change; do not invent grouping metadata here. |
| Low | No injected preference-write failure test ran. | Add one if failure presentation must be demonstrated rather than source-verified. |

## 12. Roadmap disposition

P003 remains **conditionally closed**, not closed. Criterion 8's paging finding is resolved and the SQLite restart/read-back test and live `/statusline` frame remain evidenced. The orchestrator's final repository gate is the remaining closure condition; it must account for the still-partial `Enter`-through-asynchronous-writer restart proof, the one-block reorder assumption (no block metadata in `SectionSpec`/`SPECS`), and the orchestrator-owned render-family registration. `plans/registry.md` and `architecture/overview.md` remain orchestrator-owned and were not edited; no dependency/unblocking decision is made here.

## Source verification

Rechecked 2026-12-04 against P003 §§5–16; `SessionPanelSectionsDialog` key handling/tests and `DialogEscDisposition`; `ListFilter::handle_key`; `SessionPanel::composer_hints` / `handle_key`; P003 intent routing and preference commit/revert; `App::panel_owns_keyboard`; `SidePanel::claims_insert_keys`; `App::with_config` seed and startup restore call sites; the `StatusLine` dialog constructor; the current focused-test compiler output; and the Rust-aware comment scanner results recorded above.

Rechecked 2026-12-04 by the P003 evidence pass: `Dialog::SessionPanelSections` and `DialogType::SessionPanelSections` in `crates/codegg-tui/src/app/types.rs` and `crates/codegg-tui/src/components/component.rs`; `SessionPanelSectionsDialog::handle_key` / `toggle_highlighted` / `move_highlighted`; `SPECS` / `SectionId::VITALS`; `ListFilter::handle_key`; `SessionPanel::composer_hints`; `App::push_dialog` and `process_msg`; `commit_session_panel_sections` / `revert_session_panel_sections`; `architecture/tui.md` and `docs/tui.md` section-editor text; plus the commands and receipts in §§4–5 of this record.


2026-12-04 — evidence update rechecked P003 acceptance criteria §§5, 13–15; `SectionSpec`/`SPECS` in `crates/codegg-tui/src/components/session_sections.rs`; `ListFilter::handle_key`; each `KeyOutcome::Page` consumer in `components/dialogs/session_panel_sections.rs`, `panel_list.rs`, `theme.rs`, `snippet.rs`, and `info.rs`; and `StatusLineDialog::handle_key` in `status_line.rs` (the explicit no-op Page arm). Rechecked `session_panel_sections_restore_the_stored_order_after_restart` and the SQLite preference/startup restore path in `commands/appearance.rs`. Re-read the 150x45 live receipt `p003-statusline-150x45.png`. The exact commands and results are in §4. `tui-test sessions` reported no active sessions; the isolated daemon was stopped and a socket scan found no endpoint under the worktree.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The gate's `quick` tier is discharged; the record's own condition, named in the status paragraph above, is not, and it is stated there verbatim. 
## Source verification

2026-12-04 — rechecked `StatusLineDialog::step`, `StatusLineDialog::page`, and `StatusLineDialog::handle_key` in `crates/codegg-tui/src/components/dialogs/status_line.rs`; the rendered regression `control_u_and_control_d_page_the_rendered_status_line_list`; the sibling `SessionPanelSectionsDialog::page` / `handle_key`; and `ListFilter::handle_key` in `components/list_filter.rs` (unchanged). Rechecked `session_panel_sections_restore_the_stored_order_after_restart` in `crates/codegg-tui/src/commands/appearance.rs`: it directly calls `UserPreferences::set` before constructing the fresh `App`, so it still does not exercise dialog Enter through the asynchronous writer and restart. Rechecked `SectionSpec` and `SPECS` in `crates/codegg-tui/src/components/session_sections.rs`: `SectionSpec` has `id`, `label`, `required`, and `default_on`, with no block metadata. The exact follow-up test, formatting, and comment-budget commands and results are recorded in §4.

### Renamed regression (2026-12-05)

`session_panel_sections_restore_the_stored_order_after_restart` is now `session_panel_sections_commit_through_editor_restore_after_restart_and_escape_does_not_write` in `crates/codegg-tui/src/commands/appearance.rs`. The replacement drives the dialog's `Enter` through the asynchronous writer and restores from a fresh app, which is the path §11 above named as unproven, and it also asserts that `Esc` writes nothing. The direct SQLite seeding the earlier test relied on is gone, so criterion 5 stands on stronger evidence than the body claimed.

`uppercase_j_and_k_reorder_only_inside_the_selected_section_block` is now `uppercase_j_and_k_reorder_within_the_selected_sections`, renamed under the flat selected-list model D1 chose on 2026-12-05.

### Correction 2026-12-05 — criterion 3 describes a flat list, not a block

Row 3 of §2 above still reads:

> | 3. `J`/`K` move a row within its block and never across one. | `enter_commits_the_reordered_selection_and_the_panel_paints_the_new_order`; `reordering_an_unselected_row_refuses_with_a_rendered_reason`; unit `uppercase_j_and_k_reorder_only_inside_the_selected_section_block`. | PARTIAL — tested under the single-selected-block assumption (§6); the registry has no block metadata. |

That reading is superseded by D1, answered on 2026-12-05 as the flat selected-list model. The restated criterion:

| 3. `J`/`K` move the highlighted row within the one selected list and never drop a required row. | `enter_commits_the_reordered_selection_and_the_panel_paints_the_new_order`; `reordering_an_unselected_row_refuses_with_a_rendered_reason`; unit `uppercase_j_and_k_reorder_within_the_selected_sections`. | MET — the flat list is the contract, so adjacency is the rule rather than a weaker stand-in for a boundary. `required_vitals_cannot_be_removed` covers the required-row half. |

`SectionSpec` and `SPECS` expose no block metadata because there is no block. The §6 paragraph that called the flat model an open assumption, and the §11 finding built on it, are historical: they described the code before the decision, and the decision chose the code's model over the plan's earlier wording.
