# TUI Surface Correctness and Usability M005 — Closure Status

Status: **complete — every §13 criterion is implemented and pinned by a test, a guard or a receipt; the agents pair and the three empty-info frames were re-captured from the final artifact (`receipts/integration-pass.md`)**
Date: 2026-12-03
Implementation plan: `plans/implementation/tui-surface-correctness-and-usability/005-narrow-terminal-and-empty-state-surfaces.md`

## Result

All ten work packages are implemented and committed. The milestone committed its surfaces in two steps: `79e33e9f3` carries W2, W3, W4, W5, W7 and W8, and the banner work (W6) followed once the frame-plan question below was settled. `Section::title_for_width` keeps a subtitle only when the border has room, the agents roster drops an unreadable description column, the context, cost and usage boxes carry the owner's single marker, `/queue` and `/doctor` both answer a missing precondition, the notification history is confined to the frame plan's pane, and Task View measures and wraps against its inner width.

### The banner owns a planned region (W6)

The earlier pass stopped here under §14, on the reading that reserving a banner region would change the frame plan's row budget and move the transcript's floor. That reading was wrong, and the correction is the substance of W6: `TuiLayout::plan_frame` clamps **every** on-demand strip through `composer_budget` and `strip_budget` against `MIN_TRANSCRIPT_HEIGHT`, so a new claim carved the way `present_rows` is carved cannot lower the floor. A banner costs the transcript three rows exactly while it is visible, which is what the hint line, todo strip, tasks overlay and deliverable card already cost.

So the transient banner is a strip now. `FrameClaims::toast_rows` states the claim and `ToastManager::rows_for(width)` measures it, both from the same `toast_height` derivation the painter uses, so the claim and the paint cannot disagree. `FramePlan::toast` is carved after the deliverable card and immediately above the input box, and `App::render` paints into that rect — the fixed `Rect { x: width − 60, y: 2, … }` overlay is gone. The strips tile the composer, `plan.toast` is asserted disjoint from `plan.viewport` and `plan.prompt`, and `transient_toast_does_not_splice_the_home_placeholder` passes with the whole-placeholder assertion it always had.

### The footer loses whole verbs in one place

`Section` now fits the hint to the edge it paints on, so a surface that rendered its hint unbounded still loses a whole verb rather than half of one; `fit_parts` owns the rule and `a_narrow_edge_drops_whole_verbs_and_never_a_dangling_separator` pins it. Task View's owned footer packs by whole items instead of word-wrapping, which also kept a wrapped row from starting with a dangling separator and hiding the exit key mid-row.

## Requirement-to-evidence matrix (§13)

| Acceptance criterion | Evidence | Disposition |
|---|---|---|
| At 80x24 no description column is painted as a two-character stub | `AgentsDialog::render_body` omits descriptions below the readable-width threshold; `a_narrow_roster_omits_an_unreadable_description_stub` and `a_wide_roster_keeps_its_existing_description` cover narrow and wide. Receipt: `receipts/m005-agents-80x24.svg`. | **Pass** |
| At 80x24 no footer is clipped mid-word and no footer ends with a dangling separator | `Section::draw` fits the hint to `area.width` through `hint_line::fit_parts`; `hint_line`'s `no_budget_ends_in_the_middle_of_an_item` and `twenty_verbs_render_within_every_budget_without_a_partial_item` cover the composition, and `a_narrow_edge_drops_whole_verbs_and_never_a_dangling_separator` covers the painted edge. | **Pass** |
| At 80x24 every box title is identifiable | `Section::title_for_width` falls back to the bare label; `a_narrow_title_drops_its_subtitle_and_wide_title_is_unchanged`. | **Pass** |
| Context, cost and usage boxes say what they hold and what to do when empty | `InfoDialog::empty_context_cost_usage` paints one dim `—` in `theme.muted`, which is the owner's D1 answer; `empty_context_cost_and_usage_boxes_paint_no_explanatory_prose` and `empty_context_cost_and_usage_marker_is_dimmed`. Receipts: `receipts/m005-context-80x24.svg`, `-cost-`, `-usage-`. | **Pass per D1** |
| Queue and doctor commands produce a visible answer | `open_queue_box` warns `No active session. Open one to use /queue.` and stays silent for an already-open box; `dispatch_doctor` warns when the command channel cannot carry the request. `opening_the_queue_box_reports_when_no_session_is_attached`, `queue_without_an_active_session_produces_visible_feedback`, `doctor_dispatch_reports_a_failed_command_send`; both sites recorded in `docs/toast-disposition.toml`. | **Pass** |
| The transient banner does not overlap text beneath it at any width | `FramePlan::toast` is a reserved strip above the input box; `App::render` paints only into it. The plan's tiling test asserts `plan.toast` is disjoint from `plan.viewport` and `plan.prompt` across the size and claim matrix, and `transient_toast_does_not_splice_the_home_placeholder` renders 80x24 and finds the whole placeholder. | **Pass** |
| The notification history does not draw into the sidebar | `App::render` passes `frame_plan.pane` as the Logs modal's available rect; `notification_history_stays_inside_the_main_pane_beside_a_sidebar`. | **Pass** |
| The tasks box shows its whole error line and its whole footer at 150x45 | `render_view` measures the inner width, wraps the error and packs the footer by whole verbs; `task_error_and_footer_fit_the_inner_width_at_150x45` asserts both, item by item. | **Pass** |
| One key notation is used across surfaces | The caret spelling is retired: `page_hint_spells_control_keys_consistently` requires `Ctrl+d/Ctrl+u` and rejects `^d/^u`. | **Pass** |
| The new render test fails against the baseline and passes after the fix | The member `narrow_terminal_surfaces` was red before the fixes — 2 passed, 2 failed (W5 and W6), then 5 passed, 1 failed while only W6 remained — and is **6 passed, 0 failed** now. | **Pass** |

## Owner decisions

- **D1 — empty-state copy.** The owner wrote, verbatim: “one line. minimal verbosity. the user can see that nothing has been sent yet plainly, the user doesn't need to be told. these can be left blank until there is something to report. do not explain in words, it is not needed.” Shipped: a single `—` in `theme.muted` with `Modifier::DIM`, no prose and no next step. The blank body was recorded as the alternative the owner also allowed; the test asserts the absence of prose rather than the marker alone, so either shape passes it, and the dim marker is the one shipped. §6.4 asked for “what the box holds, why it is empty, and what to do about it”; the owner's answer narrows that, and the narrowing is recorded as a narrowing. Receipts: `m005-context-80x24.svg`, `m005-cost-80x24.svg`, `m005-usage-80x24.svg`, each verified at pixel level to contain exactly one `—` and no explanatory prose.
- **D2 — the narrow-width description column.** Drop the column below a readable minimum rather than show a fragment; the plan's own default. Shipped as a 20-column floor and a 60-column cap on the description, which keeps the wide rendering byte-identical. Receipt: `m005-agents-80x24.svg`.

## Changes and symbols

- `crates/codegg-tui/src/components/section.rs` — `Section::title_for_width`; `Section::draw` fits the hint to the edge; `title_surface_name`.
- `crates/codegg-tui/src/components/dialogs/info.rs` — `InfoDialog::empty_context_cost_usage` and the dim marker.
- `crates/codegg-tui/src/components/dialogs/agents.rs` — the description-width policy and `Ctrl+d/Ctrl+u` in the hint.
- `crates/codegg-tui/src/components/dialogs/task_view.rs` — inner-width measurement, `truncate` through `wrap::ellipsize_to_width`, wrapped error, and `footer_lines` packing the footer by whole verbs.
- `crates/codegg-tui/src/layout.rs` — `FrameClaims::toast_rows`, `FramePlan::toast`, the carve after `present`, and the disjointness assertions.
- `crates/codegg-tui/src/components/toast.rs` — `toast_height` and `ToastManager::rows_for`, with `render` confined to the rect it was given.
- `crates/codegg-tui/src/app/render.rs` — claims `toast_rows` and paints `plan.toast`; the floating overlay rectangle is deleted; the Logs modal is confined to `frame_plan.pane`.
- `crates/codegg-tui/src/commands/queue.rs`, `crates/codegg-tui/src/commands/diagnostics.rs` — the two refusals.
- `docs/toast-disposition.toml` — `open_queue_box` gains a live `warning` entry beside its `info` tombstone; `dispatch_doctor` gains its `warning` entry.
- `scripts/check_tui_render_invariant_baseline.py` — unchanged and green: no recorded entry changed and none was added unbanked.

## Test-first and failure evidence

- **Red before:** the member ran 2 passed, 2 failed on the unfixed surfaces (W5's queue feedback and W6's splice). That is recorded here as historical evidence; it was not recreated.
- **After, observed on this tree:** `cargo test -p codegg-tui --test tui_render --locked` passes; the member alone is 6 passed, 0 failed. `cargo test -p codegg-tui --lib --locked` is 3552 passed, 0 failed, 1 ignored.
- `python3 scripts/check_comment_budget.py` passes, and the ceilings were re-banked downwards by the guard's own `--bank` after the trim; no ceiling was raised.
- `python3 scripts/audit_legibility.py --check` reports every gated metric at or under its ceiling.

## Live receipt evidence

Seventeen receipts are banked under `plans/closure/tui-surface-correctness-and-usability/receipts/`:

- **80x24:** `m005-agents-80x24.svg`, `m005-context-80x24.svg`, `m005-cost-80x24.svg`, `m005-usage-80x24.svg`, `m005-toast-resize-80x24.svg`, `m005-queue-no-feedback-80x24.svg`, `m005-doctor-80x24.svg`, `m005-exit-arm-80x24.svg`.
- **150x45:** `m005-agents-150x45.svg`, `m005-context-150x45.svg`, `m005-cost-150x45.svg`, `m005-usage-150x45.svg`, `m005-toast-resize-150x45.svg`, `m005-queue-no-feedback-150x45.svg`, `m005-doctor-150x45.svg`.
- **240x45:** `m005-agents-240x45.svg`, `m005-sessions-240x45.svg`.

The two `m005-queue-no-feedback` receipts predate the queue refusal and are kept as the before-state; the queue's current state is pinned by its unit test and its rendered assertion. The banner's own region is pinned by the render member rather than by a receipt, because the receipt lane predates W6.

## Invariant review

- The frame plan gained one claim and changed no existing one: `toast_rows` is clamped against the same budget as the deliverable card, the strips still tile the composer, and the transcript keeps `MIN_TRANSCRIPT_HEIGHT`.
- The toast owns its region, so no chrome overlaps content; the notification history stays inside the pane and the panel host keeps its own rects and focus.
- The footer rule landed in the shared chrome, so every surface inherits it; no surface lost a verb it advertises.
- Task View uses one inner rect for owned and hosted rendering; the wrapping changes presentation, not task state or key handling.
- `/queue` and `/doctor` refuse before doing anything, and both refusals are recorded in the orchestrator-owned manifest.
- No daemon, protocol, storage, public API or wire change.

## Roadmap and registry dispositions

The roadmap's M005 row and `plans/registry.md` are updated by the workstream closeout: M005 moves from active to complete, and M006 is unblocked because M001–M005 have landed.

## Remaining blockers and risks

None for this milestone. The two follow-ups it recorded are owned elsewhere: M003 holds the doctor refusal's stale-completion tests, and the research containment stop belongs to M003's own record.

## Correction — 2026-12-05

The banner decision above is superseded by a reported product defect. The old text, quoted verbatim:

> So the transient banner is a strip now. `FrameClaims::toast_rows` states the claim and `ToastManager::rows_for(width)` measures it, both from the same `toast_height` derivation the painter uses, so the claim and the paint cannot disagree. `FramePlan::toast` is carved after the deliverable card and immediately above the input box, and `App::render` paints into that rect — the fixed `Rect { x: width − 60, y: 2, … }` overlay is gone.

and the §13 row it supported:

> | The transient banner does not overlap text beneath it at any width | `FramePlan::toast` is a reserved strip above the input box; `App::render` paints only into it. The plan's tiling test asserts `plan.toast` is disjoint from `plan.viewport` and `plan.prompt` across the size and claim matrix, and `transient_toast_does_not_splice_the_home_placeholder` renders 80x24 and finds the whole placeholder. | **Pass** |

The reported defect: the banner "expand[s] the black row and should display in upper right, on top of panels", and was additionally unseen by earlier passes because the default theme was red on black.

The new contract:

> `TuiLayout::plan_frame` publishes the banner as a floating overlay in `FramePlan::toast` — flush to the frame's right edge, starting at the transcript's first row — and `App::render` paints the manager only there. It takes no row from the composer and cannot move the transcript floor: the overlay is bounded by the transcript it covers, painted after the panels so it floats over a docked column, and before the dialog so a modal still wins.

The tests this reverses, and what replaced them, are quoted assertion by assertion in the commit that made the change (`494cb870d`). Nothing in this record above is rewritten: the strip was the correct reading of M005's own criterion, and the criterion is what changed.

## Source verification

Verified 2026-12-03 against M005 §§6, 10, 13–16, the current `layout.rs`/`toast.rs`/`app/render.rs`/`section.rs`/`task_view.rs` sources, the render member's observed counts, `docs/toast-disposition.toml`, `docs/comment-budget.toml` after re-banking, and the banked receipt paths. The §14 banner stop recorded by the earlier pass is superseded with the reason stated above. No receipt-lane run is claimed for W6.