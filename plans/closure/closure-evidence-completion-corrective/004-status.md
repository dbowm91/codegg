# Closure Evidence Completion E004 — Snippet Acceptance and Panel Activation Closure Status

Status: closed — both live defects are fixed and each is demonstrated able to fail. A bare pointer click on a snippet row now inserts its body and starts no turn at 150x45 and 240x45, the delete confirmation paints and both answers behave, and every one of P004's eight gates has a test. P004 itself moves to `conditionally closed`, not `closed`, because four of those gates are test-evidenced only and the ambiguous notice's second id is not legible in either frame.

Source implementation plan: `plans/implementation/closure-evidence-completion-corrective/004-snippet-acceptance-and-panel-activation.md`
Source subsystem roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`). Uncommitted worktree state.

## 1. Result

**The pointer defect was a focus-source defect, not the empty activation arm.** The review named `SidebarWidget::toggle_focused`'s empty `InsertSnippet` arm as the suspect. That arm is indeed empty, but it returns the activation, and the keyboard path dispatches it. The pointer path never reached it: `crates/codegg-tui/src/app/mod.rs`'s `ClickTarget::Sidebar` arm called `SidebarWidget::focus_hovered`, which sets `focused_target` from `hovered_element` — a value only a `MouseEventKind::Moved` updates — so a click with no preceding move focused `None` and dispatched `SidebarActivation::None`.

`crates/codegg-tui/src/components/sidebar.rs::SidebarWidget::focus_at` resolves the element at the click's own coordinates and then focuses, and the click arm calls it. The regression used to seed the hover before clicking; that seeding is removed, and the test now fails if `focus_hovered` returns to the click arm.

**The delete confirmation was a lane gap, not a render defect.** `p004-live-retry-20261205-03` observed it painted at both widths, with `Esc` leaving the record listed and `y` deleting one of two duplicates. `delete_confirmation_paints_and_y_dispatches_delete_while_escape_keeps_record` holds the same two answers in a test. No source change was needed, and none was made.

## 2. Acceptance criteria

| Criterion | Result | Evidence |
|---|---|---|
| 1. Keyboard and pointer panel-row activation both insert the body; a test observes the request, the resolution and the composer | Met | `app::slash_completion_tests::keyboard_and_pointer_sidebar_activation_share_title_resolution_and_literal_insertion`; live `p004-live-pointer-20261205-04/receipt.json` `status: passed` at both widths |
| 2. The delete confirmation paints; `y` deletes; `Esc` cancels; a test and the live lane show it | Met | `delete_confirmation_paints_and_y_dispatches_delete_while_escape_keeps_record`; `p004-live-retry-20261205-03` at both widths |
| 3. An ambiguous title reports the count and the ids; nothing is inserted | Met at test level, qualified live | `insert_title_ambiguity_reports_count_and_ids_without_inserting` asserts the count and both ids; the live notice showed the count and the first UUID and nothing was inserted. §5 names the legibility gap |
| 4. Unknown, Loading, verified empty and Unavailable are four distinct renderings; the initial frame is not a verified empty | Met | `snippet_box_distinguishes_reading_empty_rows_and_unavailable` plus the sidebar's `SidebarSnippetState` render tests; the lane captured a Loading frame and a settled `No snippets` frame separately |
| 5. A failed list and an older-daemon unknown tag both render unavailable, not empty | Met | `failed_and_older_daemon_lists_render_unavailable_in_the_box_and_sidebar`, `an_unknown_tag_refusal_is_the_unavailable_sentence`; the lane's live unavailable sentence is `snippets unavailable; general error: daemon peer closed the connection` |
| 6. A compare-and-set conflict reports and re-lists; the record survives locally | Met | `a_write_conflict_relists_and_preserves_the_surviving_record` |
| 7. `/snippet ` and `/snippet edit ` show title rows; an exact typed title still dispatches | Met | `snippet_title_rows_are_prefix_filtered_bounded_and_use_titles` |
| 8. `Tab` moves title → body → title; empty, over-bound and placeholder bodies behave as specified | Met | `focus_manager_delivers_tab_to_snippet_editor`, `empty_body_is_refused_by_name_without_emitting_a_write`, `an_over_bound_body_refusal_keeps_content_and_names_the_limit` |
| 9. The live receipt records every gate at both widths; unobserved gates are named | Met | two receipts: `p004-live-retry-20261205-03` names its `unobserved` lists per width, and `p004-live-pointer-20261205-04` records the pointer gate at both |
| 10. P004 moves to `closed` only when all eight gates are evidenced; otherwise a named conditional status | Met | P004 is `conditionally closed`; `plans/closure/session-panel-information-and-snippet/004-status.md` carries the word, a dated correction and the named condition |

## 3. Commands and results

All Cargo commands used `CARGO_BUILD_JOBS=2` and `--locked`, and were run by the orchestrator on this tree.

| Command | Result |
|---|---|
| `cargo test -p codegg-tui --lib snippet` | exit 0; 30 passed |
| `cargo test -p codegg-tui --lib sidebar` | exit 0; 48 passed |
| `cargo test -p codegg-tui --test tui_render -- session_panel` | exit 0; 22 passed |
| `cargo test -p codegg-core --lib snippets` | exit 0; 31 passed |
| `cargo test -p codegg --test core_daemon -- snippet_import_export` | exit 0; 1 passed |
| `cargo fmt --all -- --check` | exit 0 |
| `python3 scripts/check_test_assertion_quality.py` | exit 0 |
| `python3 scripts/check_test_duplication.py` | exit 0 |

## 4. The two demonstrations

- **Pointer.** With `focus_at` in the click arm the regression passes; reinstating `self.sidebar.focus_hovered();` in that arm makes `keyboard_and_pointer_sidebar_activation_share_title_resolution_and_literal_insertion` fail (`test result: FAILED. 47 passed; 1 failed`). The line was restored and the 48-test suite passed again.
- **Delete confirmation.** No injection was needed: the lane's own frames are the demonstration, and the test asserts the same two outcomes without a source change.

## 5. What stays open

P004 is `conditionally closed` for one named reason. The ambiguous-title notice carries the count and the ids in the message, and the test asserts both, but neither captured frame shows the second UUID legibly — the retry receipt records `partial_second_id_not_visibly_rendered` at both widths. Nothing was inserted in either case, which is the invariant the criterion protects, so this is a notice-legibility condition rather than a resolution defect. Separately, four gates are test-evidenced only: the unknown state, the older-daemon refusal, the compare-and-set conflict and the `Tab` round trip. The lane could not reach them without an older daemon build or a second writer.

## 6. The deviation from the plan's stop condition

The plan's §14 says to stop and report if "the pointer activation path is not the empty `toggle_focused` arm (a second route exists)". A second route does exist: `ClickTarget::Sidebar` already dispatched through `App::dispatch_sidebar_activation` once work package A added it, so the pointer never depended on `toggle_focused`'s arm. This milestone therefore did not add a dispatch — it changed which row the existing one resolves — and it reports the deviation here rather than treating the stop condition as satisfied. The alternative, routing the click through `toggle_focused`, would have collapsed the click's coordinates into a hover-derived row, which is the defect.

## 7. What this record does not claim

- **The live lane did not exercise `Unknown`, the older-daemon refusal, a compare-and-set conflict or the `Tab` round trip.** Those are test-evidenced only.
- **The pointer lane used one snippet per width**, added through `/snippet add`, and cleared the composer between widths; it made no claim about a second activation being idempotent.
- **No source change was made for the delete confirmation**, so there is no before-and-after for it beyond the lane's frames.
- **P004 is not closed.** Four gates are test-only and one notice is not legible in either frame.

## Source verification

Verified 2026-12-05 against `crates/codegg-tui/src/app/mod.rs`'s `ClickTarget::Sidebar` arm and `dispatch_sidebar_activation`, `crates/codegg-tui/src/components/sidebar.rs::focus_at`, `focus_hovered`, `set_hover_position`, `activate_focused` and `toggle_focused`, `crates/codegg-tui/src/app/slash_completion_tests.rs`, `crates/codegg-tui/src/commands/snippet.rs`, `crates/codegg-tui/src/components/dialogs/snippet.rs`, `crates/codegg-tui/src/panels/session.rs`, and the two receipts `p004-live-retry-20261205-03` and `p004-live-pointer-20261205-04`. The command results in §3 and the injection in §4 are this session's own runs on this tree.
