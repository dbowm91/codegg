# Closure Evidence Completion E004 — Snippet Acceptance and Panel Activation

Status: implemented — closed; closure record `plans/closure/closure-evidence-completion-corrective/004-status.md` records the two fixes, the two receipts and P004's named condition.
Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`, clean tree)

Source roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Source closure: `plans/closure/session-panel-information-and-snippet/004-status.md`
Source plan: `plans/implementation/session-panel-information-and-snippet/004-snippet-store-and-box.md`
Applicable ADRs: ADR-0081 (user snippets are a daemon-owned store)
Primary class: capability correctness and evidence

## 1. Objective

Close P004's eight named gates and fix the two defects the post-fix live lane exposed: a panel-row activation that does not insert, and a delete confirmation that exists in source but did not paint live.

## 2. Why this milestone is ready

- The store, wire, catalog and box are landed and live-tested: `SnippetStore::upsert`/`delete` run in one `BEGIN IMMEDIATE` transaction with replay and revision checks; the request/response DTOs and daemon arms exist; the box opens, edits and inserts.
- The remaining work is enumerated by P004's own record, not invented here.
- The panel activation has a concrete defect: `SidebarWidget::toggle_focused` matches `SidebarActivation::InsertSnippet(_)` into an empty arm, so a keyboard/pointer activation is discarded before the app's handler can see it.
- The delete confirmation has a concrete state machine (`SnippetDeleteArmed`, `begin_delete`, `handle_delete_key`, the `delete` badge and its footer) and a live observation that it did not paint; the gap is reproducible and bounded.
- No ADR or credential is required.

## 3. Current implementation evidence

- `crates/codegg-tui/src/components/sidebar.rs::SidebarWidget::activate_focused` maps `SidebarFocusTarget::Snippet(id)` to `SidebarActivation::InsertSnippet(title)`.
- `SidebarWidget::toggle_focused` handles `ToggleSection` and `ToggleAgentNode`; its `InsertSnippet(_)` arm is empty. The app's handler at `app/mod.rs` (the `SidebarActivation::InsertSnippet` arm) is therefore not reached from this path.
- `panels/session.rs` maps the same activation to `TuiMsg::Snippet(SnippetIntent::InsertTitle { title })` on its own path; the two paths differ.
- `crates/codegg-tui/src/commands/snippet.rs::SnippetIntent::InsertTitle` starts a list request with `SnippetListPurpose::InsertTitle`; on success it calls `resolve_title` and `apply_resolution`.
- `resolve_title` returns `TitleResolution::One`, `Missing` or `Ambiguous(ids)`. `EditTitle` reports ambiguity with the count and the ids; `InsertTitle` is the arm P004 says is unproven.
- `components/dialogs/snippet.rs` has `SnippetDeleteArmed`, `begin_delete`, `end_delete` and `handle_delete_key`; it renders a `delete` badge and the `? y confirms · esc cancels` footer.
- `components/sidebar.rs` has `SidebarSnippetState::{Unknown, Loading, Loaded, Unavailable}` and `set_snippets_loading`/`set_snippets`/`set_snippets_unavailable`. The render arms distinguish Unknown/Loading from a verified empty `Loaded` and from `Unavailable`.
- `app/mod.rs` maps `ArgumentSource::SnippetTitles` to the typed-input fallback; the source supplies no completion rows.
- `commands/snippet.rs` maps `SnippetErrorDto::RevisionConflict` to `SnippetWriteOutcome::Conflict { id }` and reports it; whether it re-lists after the conflict is the open part of the gate.

## 4. Invariants that must not regress

- The daemon store is the only snippet authority: no frontend copy, no second file.
- A write carries the compare-and-set revision; a conflict is reported and re-listed, never overwritten silently.
- A body is inserted literally at the caret and submits nothing.
- The snippet box is the only editor; a panel row is an insertion affordance.
- The panel distinguishes Unknown, Loading, a verified empty list and Unavailable; an empty `Loaded` is not the same as “not asked”.
- The delete confirmation is a state, not a toast; `Esc` cancels and leaves the record.

## 5. Scope

In scope:

- the eight gates P004 names;
- the panel activation route;
- the delete confirmation paint and key path;
- the ambiguity report, the state distinction, the failed-list/older-daemon refusal, the CAS re-list, the completion rows and the Tab round trip;
- one isolated live lane at 150x45 and 240x45.

Out of scope:

- the store's schema, its migration or its codec;
- the import/export wire (P005, closed);
- a new snippet field or a new command form;
- the panel's vitals or its section editor (E003);
- a live daemon restart for the store (already evidenced by P004's receipt).

## 6. Required changes

### A — Panel activation

- Make `toggle_focused` return the activation it cannot handle, or route `InsertSnippet` through the same app handler as the keyboard path. Do not add a callback that duplicates the dispatch.
- Update both callers so no activation is silently dropped. The pointer path and the Enter/Space path must produce the same `SnippetIntent::InsertTitle`.
- Add a test with a fake client: activation → `CoreRequest::SnippetList` with `InsertTitle` → the body reaches the composer → no turn starts.

### B — Delete confirmation

- Reproduce the live lane's missing confirmation on current source. Determine whether the key never reaches `begin_delete` or the frame was captured before the render; the record must say which.
- If the key path is wrong, fix it; if the paint is wrong, fix the render. Keep `Esc` cancel and `y` confirm; do not add a second confirmation.
- Add a test: `d` paints the confirmation for the selected row; `y` dispatches `SnippetIntent::Delete`; `Esc` clears the state and leaves the record.

### C — Ambiguous title

- Use `resolve_title`'s `Ambiguous(ids)` for `InsertTitle` as well as `EditTitle`. The report names the count and the ids, exactly as the edit path does.
- Add a test with two records sharing a title: the request resolves to `Ambiguous` and the report contains the count and both ids; nothing is inserted.

### D — Unknown, Loading and verified empty

- Add a test that renders each state: `Unknown` (initial), `Loading` (request in flight), `Loaded` with no rows (“No snippets”), `Loaded` with rows, `Unavailable(reason)’.
- Ensure the first frame does not say “No snippets” before a completed empty list. If the current code does, fix the initial state.

### E — Failed list and older daemon

- A controlled failed-list response maps to `Unavailable` with the reason, not to an empty `Loaded`.
- An unknown-tag refusal from an older daemon maps to `Unavailable` (the existing unknown-tag test covers the panel; extend it to the box and the log).
- Add both tests.

### F — Compare-and-set conflict

- A delete/update with a stale revision surfaces the conflict and re-lists; the record is not removed locally.
- Add a test: a conflict response produces the conflict message, a second list request, and a list that still contains the record.

### G — Completion rows

- `ArgumentSource::SnippetTitles` must supply rows for the `/snippet ` and `/snippet edit ` forms. Reuse the panel's list or the daemon request that already backs the panel; do not invent a second title source.
- The rows are titles (not ids), prefix-filtered, bounded, and the typed fallback remains for an exact title that is not in the rows.
- Add a test that the completion menu shows the titles for both forms and that choosing one dispatches the corresponding purpose.

### H — Tab focus and body bounds

- `Tab` moves title → body and a second `Tab` returns to the title; `BackTab` reverses. The focus manager must forward the key to the snippet dialog (it already does for `DialogType::Snippets`).
- Cover an empty body (refused by name), an over-bound body (refused with the bound), and a body containing the placeholder syntax (stored and inserted literally).
- Add both focus directions and all three body cases.

### I — Live lane

- One isolated lane, 150x45 and 240x45, driving the production binary: add a snippet, edit it, insert from the box, activate a panel row by keyboard and pointer, delete with confirmation, exercise the ambiguous title, and observe the unknown/loading/empty/unavailable states.
- Write a receipt JSON with each gate, the observed text and the frame path. A gate that is not observed is recorded as not observed, not inferred.

## 7. Ordered work packages

### A — Activation route

Acceptance: keyboard and pointer both insert; the test observes the list request, the resolution and the composer body; no turn starts.

### B — Delete confirmation

Acceptance: the reproduction names the cause; the test paints the state and exercises `y` and `Esc`; the live lane shows the confirmation.

### C — Ambiguity

Acceptance: the count and the ids are in the report; nothing is inserted; both edit and insert paths report the same shape.

### D — State distinction

Acceptance: five render cases; the initial state is not a verified empty.

### E — Failed list and older daemon

Acceptance: both map to unavailable; the reason is shown; no empty list is claimed.

### F — Conflict

Acceptance: conflict message + re-list + record still present.

### G — Completion rows

Acceptance: both forms show rows; an exact typed title still works; the rows are bounded.

### H — Tab and bounds

Acceptance: title↔body both directions; empty, over-bound and placeholder bodies behave as specified.

### I — Live receipt

Acceptance: every gate has a line in the JSON; the two widths; the binary is the worktree's build.

## 8. Failure, cancellation, restart, contention semantics

- A list request is bound to the session and a stale completion is rejected; the panel's existing request-id guard stays.
- A failed write leaves the box open with the reason; the store is unchanged.
- A daemon restart is out of scope here (P004's receipt already covers the store); the list path must still recover on reconnect via the existing refresh.
- Two rapid activations of the same row must not insert twice; the request id guard or a local debounce must make it idempotent.

## 9. Compatibility and migration

No storage or wire change. The completion rows are a frontend read of an existing list. The delete confirmation is a frontend state. The ambiguity report uses the existing response.

## 10. Required tests

- `cargo test -p codegg-tui --lib snippet`
- `cargo test -p codegg-tui --lib sidebar`
- `cargo test -p codegg-tui --test tui_render -- session_panel`
- `cargo test -p codegg-core --lib snippets` (non-regression for the store)
- `cargo test -p codegg --test core_daemon -- snippet_import_export` (non-regression for P005)
- `python3 scripts/check_test_assertion_quality.py` and `check_test_duplication.py`

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib snippet
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib sidebar
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --test tui_render -- session_panel
CARGO_BUILD_JOBS=2 cargo test -p codegg-core --lib snippets
CARGO_BUILD_JOBS=2 cargo test -p codegg --test core_daemon -- snippet_import_export
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
```

## 12. Documentation updates

- `docs/tui.md`: the panel-row insertion gesture, the delete confirmation, the ambiguity report and the completion rows.
- `architecture/tui.md`: the one activation route and the state distinction.
- P004's closure record: the dated correction and the gate table.
- The registry: P004's status word and the remaining condition, if any.

## 13. Acceptance criteria

1. Keyboard and pointer panel-row activation both insert the body; a test observes the request, the resolution and the composer.
2. The delete confirmation paints; `y` deletes; `Esc` cancels; a test and the live lane show it.
3. An ambiguous title reports the count and the ids; nothing is inserted.
4. Unknown, Loading, verified empty and Unavailable are four distinct renderings; the initial frame is not a verified empty.
5. A failed list and an older-daemon unknown tag both render unavailable, not empty.
6. A compare-and-set conflict reports and re-lists; the record survives locally.
7. `/snippet ` and `/snippet edit ` show title rows; an exact typed title still dispatches.
8. `Tab` moves title → body → title; empty, over-bound and placeholder bodies behave as specified.
9. The live receipt records every gate at both widths; unobserved gates are named.
10. P004 moves to `closed` only when all eight gates are evidenced; otherwise it keeps a named conditional status.

## 14. Stop conditions

Stop and report rather than improvise if:

- the pointer activation path is not the empty `toggle_focused` arm (a second route exists);
- the delete confirmation cannot be reproduced and the live lane's frame is the only evidence it failed;
- the ambiguous-title response does not carry ids;
- the completion source would need a new daemon request;
- a gate would need a credential or a live model.

## 15. Closure evidence required

- The eight-gate table with a test and, where required, a live line for each.
- The activation and delete reproductions, old and new behaviour quoted.
- The live receipt JSON and the frames at both widths.
- The old and new P004 status paragraphs, quoted.
- The focused commands and exit codes.

## 16. Handoff notes

P004's record already names the gates; do not add a ninth. The two defects are the reason the milestone is blocked, not a reason to re-plan the store. If the pointer path cannot be fixed without a new event, stop and report the boundary rather than adding a second dispatch.
