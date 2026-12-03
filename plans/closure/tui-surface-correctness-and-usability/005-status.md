# TUI Surface Correctness and Usability M005 — Closure Status

Status: **partial — queue and doctor feedback, W7/W8 and the notification manifest are implemented; W6 is stopped under §14**
Date: 2026-12-03
Implementation plan: `plans/implementation/tui-surface-correctness-and-usability/005-narrow-terminal-and-empty-state-surfaces.md`

## Result

The earlier empty-state, title, agent-column and key-hint changes remain in place. The Logs modal is confined to the planned main pane, and Task View wraps its error/footer against the inner width. This pass implements the W5 no-session /queue refusal: it warns when no session is active, while a repeated /queue against an already-open box remains silent. The former no-session expectation was `toasts.is_empty()`; it is superseded by the visible warning above. Only an already-open queue remains silent. The queue unit test and its render assertion now pin the new behavior.

W6 remains the sole failure in the focused render member. Per plan §14, stop rather than add a toast row: `FrameClaims` has no toast claim, the footer is the existing one-row status region, and `ToastManager::render` needs at least three rows for a one-line bordered toast. Carving those rows changes the frame budget/transcript floor. At 80x24 the existing overlay still splices the home placeholder, as the failing render test demonstrates.

Doctor answers too: `dispatch_doctor` warns `doctor: command channel unavailable; request not sent` when the send fails, and `doctor_dispatch_reports_a_failed_command_send` pins it. The toast-disposition manifest records both refusals — `open_queue_box` gains a live `warning` entry (count 1, disposition `alert`) beside its retained `info` tombstone, and `dispatch_doctor` gains its `warning` entry. The same pass reconciled six further sites the refusal workstream had left unrecorded (the six goal completions, four task refusals, the second change-review transport warning and the run-detail channel error), and restored `start_list_tasks` and `start_task_schedule` from tombstones to `alert` entries with the reversal written into each rule: the earlier Rule 4 removal treated a refusal as an echo of the operator's own press, and a command that changes nothing on screen has no other voice.

No receipt-lane session was rerun.

## Requirement-to-evidence matrix (§13)

| Acceptance criterion | Evidence | Disposition |
|---|---|---|
| At 80x24 no description column is painted as a two-character stub | `AgentsDialog::render_body` omits descriptions below the readable-width threshold; `a_narrow_roster_omits_an_unreadable_description_stub` and `a_wide_roster_keeps_its_existing_description` cover narrow and wide behavior. Receipt: receipts/m005-agents-80x24.svg. | **Pass** |
| At 80x24 no footer is clipped mid-word and no footer ends with a dangling separator | The roster/key-hint changes and narrow roster receipt are present; the wider cross-surface footer behavior was not revalidated in this pass. | **Partial — broader footer verification pending** |
| At 80x24 every box title is identifiable | `Section::title_for_width` falls back to the bare label when the subtitle cannot fit; `a_narrow_title_drops_its_subtitle_and_wide_title_is_unchanged` passes. | **Pass** |
| Context, cost and usage boxes say what they hold and what to do when empty | `InfoDialog::empty_context_cost_usage` uses the owner-selected dim — marker; `empty_context_cost_and_usage_boxes_paint_no_explanatory_prose` passes. 80x24 receipts: receipts/m005-context-80x24.svg, receipts/m005-cost-80x24.svg, receipts/m005-usage-80x24.svg. | **Pass per D1** |
| Queue and doctor commands produce a visible answer | `open_queue_box` warns with the exact missing-session message and stays silent when the box is already open; `dispatch_doctor` warns when the command channel cannot carry the request. `opening_the_queue_box_reports_when_no_session_is_attached`, `queue_without_an_active_session_produces_visible_feedback` and `doctor_dispatch_reports_a_failed_command_send` pass, and both sites are recorded in `docs/toast-disposition.toml`. | **Pass** |
| Transient banner does not overlap text beneath it at any width | `transient_toast_does_not_splice_the_home_placeholder` still fails. `FrameClaims` has no toast rows; reserving enough space would alter the row budget/transcript floor, so the §14 stop condition applies. | **Unresolved by stop condition** |
| Notification history does not draw into the sidebar | `App::render` passes `frame_plan.pane` as the Logs modal's available rect; `notification_history_stays_inside_the_main_pane_beside_a_sidebar` passes without changing the panel-host contract. | **Pass** |
| Task box shows whole error and footer at 150x45 | `render_view` measures the inner width and wraps the complete error and owned footer; `task_error_and_footer_fit_the_inner_width_at_150x45` passes. | **Pass** |
| One key notation is used across surfaces | `page_hint_spells_control_keys_consistently` passed in the earlier focused run. | **Pass** |
| New render test fails against baseline and passes after the fix | Historical baseline run was red: **2 passed, 2 failed**, specifically W5 queue feedback and W6 toast overlap. Current focused run is **5 passed, 1 failed**; W6 is the sole failure. | **Partial — W6 prevents a green after result** |

## Owner decisions

- **D1 — empty-state copy:** owner wording, verbatim: “one line. minimal verbosity”; “do not explain in words, it is not needed”; “the user can see that nothing has been sent yet plainly, the user doesn’t need to be told”; “these can be left blank until there is something to report.” Shipped choice: dim — rather than explanatory prose; blank remains the alternative. Rationale: minimal visual indication of emptiness without prose. The three 80x24 receipts are m005-context-80x24.svg, m005-cost-80x24.svg, and m005-usage-80x24.svg under receipts/.
- **D2 — agent description column:** cap at 60 columns and omit below 20 columns, rather than showing a stub. The roster tests cover narrow omission and wide preservation; the 80x24 receipt is receipts/m005-agents-80x24.svg.

## Changes and symbols

- `crates/codegg-tui/src/components/section.rs` — `Section::title_for_width` narrow-subtitle fallback (earlier pass).
- `crates/codegg-tui/src/components/dialogs/info.rs` — `InfoDialog::empty_context_cost_usage` dim empty marker (earlier pass).
- `crates/codegg-tui/src/components/dialogs/agents.rs` — `AgentsDialog::render_body` description-width policy and consistent key hint (earlier pass).
- `crates/codegg-tui/src/app/render.rs` — Logs modal area is limited to `frame_plan.pane` in `App::render` (earlier pass); W6 overlay remains unchanged.
- `crates/codegg-tui/src/components/dialogs/task_view.rs` — `render_view` uses post-chrome width; `truncate` is display-width-aware and `wrapped_lines` preserves complete error/footer (earlier pass).
- `crates/codegg-tui/src/commands/queue.rs` — `open_queue_box` emits `toasts.warning("No active session. Open one to use /queue.")`; already-open duplicate stays silent.
- `crates/codegg-tui/tests/tui_render/narrow_terminal_surfaces.inc` — queue no-session and exact-message render assertion; W8 measurement ignores frame-border glyphs while retaining complete error/footer assertions; W6 regression retained.

## Test-first and failure evidence

- **Red before:** the focused member on the unfixed tree exited 101 with **2 passed / 2 failed**, W5 and W6. This is historical evidence and was not recreated by rerunning the receipt lane.
- **Current after:** `cargo test -p codegg-tui --test tui_render --locked -- narrow_terminal_surfaces` compiled and ran six tests: **5 passed, 1 failed**. The only failure is `transient_toast_does_not_splice_the_home_placeholder`; the 80x24 output shows the overlay splitting “Type a prompt to begin”. W5, W7 and W8 checks pass.
- `cargo test -p codegg-tui --lib --locked opening_the_queue_box_reports_when_no_session_is_attached`: **1 passed, 0 failed**.
- `cargo test -p codegg-tui --lib --locked a_narrow_title_drops_its_subtitle_and_wide_title_is_unchanged`: **1 passed, 0 failed**.
- Targeted rustfmt --edition 2021 --check over the changed TUI source and narrow_terminal_surfaces.inc: pass.
- Earlier focused validations from preceding passes remain evidence only for their earlier tree: InfoDialog empty-marker and Agents tests, tui_info_dialog_panel_chrome (13 passed), and the codegg CLI build passed. No full test suite, verify.sh, or receipt-lane rerun is claimed.
- Owner-reported, not run in this session: `cargo test -p codegg-tui --lib --locked app::modal` — 4 passed, 0 failed. `crates/codegg-tui/src/app/modal.rs` was not edited.

## Live receipt evidence

The banked receipts are present in `plans/closure/tui-surface-correctness-and-usability/receipts/`:

- **80x24:** m005-agents-80x24.svg, m005-context-80x24.svg, m005-cost-80x24.svg, m005-usage-80x24.svg, m005-toast-resize-80x24.svg, m005-queue-no-feedback-80x24.svg, m005-doctor-80x24.svg, m005-exit-arm-80x24.svg.
- **150x45:** m005-agents-150x45.svg, m005-context-150x45.svg, m005-cost-150x45.svg, m005-usage-150x45.svg, m005-toast-resize-150x45.svg, m005-queue-no-feedback-150x45.svg, m005-doctor-150x45.svg.
- **240x45:** m005-agents-240x45.svg, m005-sessions-240x45.svg.

The two m005-queue-no-feedback receipts predate the current W5 warning and are not evidence of the updated queue state. The queue render test is the current verification; the receipt lane was not rerun.

## Invariant review

- No frame-plan row claim or transcript-floor geometry changed; the W6 §14 stop condition is preserved rather than worked around.
- The current toast overlay still draws at the top of its existing frame area; its position is not claimed to satisfy W6.
- Logs placement uses existing main-pane geometry only. The host still owns panel placement, focus and panel rectangles; the Logs modal does not change that contract.
- Task View uses the same inner rect for owned and hosted rendering; hosted content is not inset a second time. Error/footer wrapping changes row presentation, not task state or key handling.
- W5 refuses before mounting a queue with no active session; the queue dialog and refresh path are unchanged, and duplicate open remains silent.
- No daemon, protocol, storage, public API, async behavior, app/modal.rs, or toast-disposition manifest change was made.

## Roadmap and registry dispositions

No roadmap or registry file was modified. At this inspection `plans/registry.md` lists M005 as **active**, while the roadmap table in `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` still lists M005 as **ready** and M006 as blocked on M001–M005 landing. Reconcile those shared statuses after the remaining findings and evidence are resolved.

## Remaining blockers and risks

- **W6:** one current red remains. No toast-owned region exists in `FrameClaims`; reserving enough rows would change the frame budget/transcript floor. Leave unresolved under §14 rather than changing the layout contract.
- **Footer criterion:** cross-surface footer verification remains partial.
- **Shared status/docs:** reconcile the registry/roadmap status mismatch and complete any outstanding plan §12 docs with their owners; neither was changed in this scoped pass.

## Source verification

Verified 2026-12-03 against M005 §§13–16, current queue/layout/toast/render implementations and tests, the existing `open_queue_box` disposition entry, current roadmap and registry rows, and the in-repository receipt paths. The focused render command and results above were run in this session; receipt-lane and full-suite validation were not run.
