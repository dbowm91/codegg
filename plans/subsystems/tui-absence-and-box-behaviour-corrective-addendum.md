# TUI Absence and Box Behaviour Corrective Addendum

Status: closed — all five milestones (B001–B005) are closed.

Long-term references:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md`
- `plans/002-long-term-roadmap.md`

Related ADRs:

- ADR-0042 (`space`-chord composer amendment) and the four-chord model recorded in `architecture/tui.md`. This line does not add a chord.

Supersedes, in the narrow parts named here:

- `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` M005, "narrow-terminal and empty-state surfaces", conditionally closed on 2026-12-04. M005 owned the empty-state class and did not reach the hosted-panel placeholder strings; this line owns them now, and says so rather than reopening M005.
- `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` M002 ("one dialog frame") owns the frame's geometry. This line owns the frame's **keys and destination**, not its drawing.

## 1. Purpose and ownership boundary

This line owns **what a box says when it has nothing to show, what closes it, and where it goes**:

1. the placeholder vocabulary of hosted panels and the terminal's first paint;
2. the close key and the filter key of every box, and the mode badge that reports them;
3. the transition from a box to a panel;
4. the toast frame, its stacking and its duplication;
5. the help box's paging keys.

The owner's finding, verbatim: "many panels will display '... nothing to show yet' - this behavior must be forbidden"; "terminal must never show 'press i for a shell' - it must show the actual terminal when called immediately"; "INS (i) for filter, NOR (esc). ESC to close the box. (many may instead use q - this needs to be unified behind ESC for simplicity)"; "Do not immediately bind to a panel blindly. open the command as a box. then shift+h/j/k/l is the canonical way a user can bring it to a panel"; "Help box needs to accept ctrl+u/ctrl+d for page up/page down."

It does **not** own: why a panel has nothing to show (that is the sibling line, `plans/subsystems/sessionless-workspace-authority-corrective-addendum.md`, which owns the workspace binding behind the data); the Git block's wording; the `+N/-M` stat on changed-file rows; the panel manager's geometry; the command catalog.

## 2. Work classification

### Invariants

- A surface never states an absence it did not establish, and never states it as a placeholder for "not loaded".
- Every box closes on `Esc`. A second key may exist; it may not be the only one.
- The mode badge reports the mode the box is actually in.
- A toast never extends another surface's band and never appears twice for one event.

### Capabilities

- The terminal shows a shell when it is opened, not an instruction to press a key.
- A box can be moved into a panel, and `/toast` is the named case that cannot today.
- The help box pages with `Ctrl+U`/`Ctrl+D`.

### Infrastructure

- One close-key dispatch shared by every box, so a new box cannot inherit a different key by accident.

### Polish

- The placeholder vocabulary, once truthful, reads as a sentence about the state rather than a shrug.

## 3. Non-goals

- Reopening M005 or the dialog-frame milestone. Both are cited, not rewritten.
- Adding a chord or a key outside the four-chord model in `architecture/tui.md`.
- Merging the Session panel with the project task view. The owner clarified on 2026-12-04 that the intent was not a merge of domains but that "jobs/tasks/subagents [be] shown on the session side panel". That is **already implemented**: `SessionPanel` renders the same `SidebarWidget` that carries `set_jobs`, `set_subagents` and `set_todos`, populated in production from the projection snapshot in `app/render.rs`. `/tasks` stays the project WorkOrder view. What this line does own is that those sections remain legible when they hold nothing — B001 work package E.
- The `+N/-M` stat, which is owned by the sibling line's C004 under decision D3 there.
- The workspace binding, panel population, and the `not a git repo` substitution, all owned by the sibling line.

## 4. Current state

**Placeholder vocabulary.** `crates/codegg-tui/src/panels/hosted.rs` carries the "has nothing to show yet" sentence; the owner's frames show it on Plugins (`Plugins has nothing to show yet. / installed · trust`), Models (`switch · provider`) and Files (`browse · open in editor`). `docs/toast-disposition.toml` records two occurrences of the string, so removing it shrinks a banked manifest — permitted, and it must be done in the same change.

**Terminal first paint.** `crates/codegg-tui/src/panels/terminal.rs` carries the "press i for a shell" hint. The interactive terminal resolver requires an active session, which the sibling line owns; this line owns what the panel *paints* while it is not yet attached, and the requirement that opening the terminal starts the shell rather than prompting for a mode.

**Toast frame.** The owner's `bad_toast.png` shows two WARNING frames stacked at the lower right, both carrying the same `restored tabs did not include the directory you launched in …` sentence, and the composer's dark band extended behind them. Two identical warnings for one event is a duplication, not a layout preference: `crates/codegg-tui/src/commands/manifest_restore.rs::record_launch_override` records a diagnostic **and** raises a toast, and `apply_plan` calls it whenever the launch binding changed. The restore is re-driven on catalog and project-detail arrival, and the announcement flag that suppresses replay is set only when at least one restored entry opens a tab. **That is the hypothesis this line must test, not a conclusion**: a second pass with the flag unset would explain both the duplicate and why the owner sees it at startup.

**Close keys, filter keys, and the handoff.** This document did **not** complete the inventory. The owner reports that some boxes close on `q` rather than `Esc`, that `i` enters a filter on some surfaces but not others, and that `/toast` binds a panel immediately instead of opening a box. Those are C002's and C003's first work package: an exhaustive table of dialog kind → close keys → filter key → badge, and command → destination. No milestone here may change a key before that table exists.

**Help paging.** The owner reports the help box does not accept `Ctrl+U`/`Ctrl+D`. Whether a shared pager already exists elsewhere in the tree is C005's first read; if it does, this is reuse rather than a new mechanism.

## 5. Target architecture

- **Absence is a state with a sentence.** A panel that has not loaded says it is loading; a panel that loaded nothing says what it looked for and found none; a panel that cannot answer says why. "Nothing to show yet" ceases to exist as a fallback for all three.
- **One close path.** `Esc` is dispatched by the dialog host before any dialog-specific handler, and a dialog that wants another key adds it rather than replacing `Esc`.
- **The badge is derived, not asserted.** The INS/NOR badge renders the same field the filter dispatch reads.
- **A box has a destination.** A picker opened by a command can be placed with `Shift+H/J/K/L`; the placement moves the same instance, preserving its filter and selection.
- **Toasts are keyed.** One event, one toast; an identical message within a window replaces rather than appends, and the toast layer is composed after the composer so it cannot extend its band.

## 6. Dependency graph

```text
B001 truthful absence and terminal first paint   (independent; ready)
B002 box key unification                          (needs the inventory)
    |
    `--> B003 box-to-panel handoff                (hard: needs B002's dispatch)
B004 toast frame and duplication                  (independent)
B005 help pager                                   (independent)
```

## 7. Milestones

### B001 — Truthful absence and first paint

Class: capability

Objective: remove the placeholder vocabulary from hosted panels, and make opening the terminal paint a shell rather than an instruction.

Dependencies: none.

Deliverable boundary: `panels/hosted.rs`, `panels/terminal.rs`, the tests that pin their strings, and `docs/toast-disposition.toml` (shrink only). Not the resolver that decides whether a session exists.

User or operator value: a panel a user opens either shows content or says why not.

Exit conditions: no hosted panel renders "has nothing to show yet"; each panel names its state (loading / empty-with-scope / failed-with-reason); a live receipt at 150x45 and 240x45 for Files, Models, Plugins and Terminal; the disposition manifest shrinks by exactly the removed entries.

Deferred work: the data behind each panel (sibling line).

### B002 — One close key and one filter key

Class: capability

Objective: `Esc` closes every box, `i` enters filter from Normal on every filterable surface, and the badge reports the real mode.

Dependencies: the inventory work package (first thing the milestone does).

Deliverable boundary: the dialog host's key dispatch, the per-dialog handlers that currently answer `q`, and the badge render. `scripts/check_tui_composer_key_authority.py` is the guard to consult; a new binding is a declared change there.

User or operator value: the same key does the same thing everywhere.

Exit conditions: the exhaustive table is committed to the closure record; a test per box that `Esc` closes it; a test that `i` reaches filter and the badge reads INS; every surviving `q` binding is either removed or recorded as an exception with a reason.

Deferred work: a configurable keymap (out of scope).

### B003 — Move a box into a panel

Class: capability

Objective: a command opens a picker as a box, and `Shift+H/J/K/L` places that box into a panel, preserving its state.

Dependencies: B002 (hard: the same dispatch surface).

Deliverable boundary: the placement path (`with_placement` and the panel host), the `/toast` command's opening behaviour, and the commands that today bind a panel immediately.

User or operator value: a user can choose where a surface lives instead of having it chosen for them.

Exit conditions: `/toast` opens a box that can be placed, and a live receipt shows it in a panel with its filter preserved; at least one existing immediate-bind command is migrated; the four-chord model in `architecture/tui.md` records the handoff.

Deferred work: persistence of the placement (that is the sibling line's per-session state, not this one).

### B004 — Toast frame and duplication

Class: polish

Objective: one toast per event, and a frame that does not extend the composer's band.

Dependencies: none.

Deliverable boundary: the toast layer's composition, the dedup key, and `record_launch_override`'s diagnostic-versus-toast split if the hypothesis holds.

User or operator value: a warning is read once, where it belongs.

Exit conditions: the restore that produces the owner's frame produces one warning, proven by a live receipt; the toast is painted inside its own region; a test that an identical message inside the window replaces rather than appends.

Deferred work: toast history and dismissal persistence.

### B005 — Help pager keys

Class: polish

Objective: `Ctrl+U`/`Ctrl+D` page the help box.

Dependencies: none.

Deliverable boundary: the help box's scroll key set, reusing the shared pager if one exists.

User or operator value: paging a long help list without leaving it.

Exit conditions: a test that the two keys move by a page and clamp at the ends; a live receipt.

Deferred work: search inside help.

## 8. Cross-cutting requirements

### Storage and migration

None. `docs/toast-disposition.toml` is a banked manifest and may only shrink; no ceiling is raised.

### Protocol and compatibility

None; no wire change.

### Security and authorization

None.

### Concurrency, cancellation, and recovery

A toast raised while the restore is re-driven must not double; the dedup key is the message plus its origin event.

### Observability and audit

The diagnostics surface keeps the restore diagnostic even after the toast is deduplicated: the two are different recorders and only the toast is deduplicated.

### Performance and resource use

A page-sized scroll in the help box must not re-layout the transcript.

### Documentation and operations

`architecture/tui.md` records the close key, the badge derivation and the handoff; `docs/tui.md` tells a user what `Esc` does and how to move a box into a panel.

## 9. Verification strategy

- Unit: the badge derivation, the toast dedup key, the pager arithmetic.
- Render: each box's close path, with the pinned frame.
- Live: `tui-test` lanes at 150x45 and 240x45 per milestone, stored under `plans/closure/tui-absence-and-box-behaviour-corrective/receipts/`.
- Negative: a box with a filter open must still close on `Esc` in one press.

## 10. Risks and decision points

- **D1 — the Session/task question, resolved by clarification 2026-12-04.** The original finding read "Session and Task panels should likely be combined … /tasks panel should be removed". The clarification narrows it to visibility: live jobs, tasks and subagents on the session side panel. `crates/codegg-tui/src/panels/session.rs` renders `SidebarWidget`, which already carries a Subagents section, a Jobs section (live states only, filtered by `is_live_state`) and a Todos section, each with activations that open a run, a subagent tab and a job detail. They are populated from the projection snapshot in `crates/codegg-tui/src/app/render.rs`, are bounded with honest totals (`set_subagents_with_total`, `set_jobs_with_total`), and the subagent rows are the *same* derived vector the `Ctrl+T` overlay and the tab bar render. **No merge is needed and none is planned.** The residual gap is the state the owner was actually in: with no session and therefore no snapshot, the sections carry no rows and no hint that they will, so the panel reads as though it never had such content. B001 work package E addresses exactly that idle case. The owner confirmed on 2026-12-04 that "tasks" means the **todo checklist**, which `App::set_todos` already mirrors into the panel (`crates/codegg-tui/src/app/mod.rs` — "the sidebar owns its own copy for its section rendering", alongside the above-input strip). So the requirement is met today with no new milestone, and no project-WorkOrder content is added to the panel; `/tasks` stays exactly as it is.
- **D2 — `q`.** Retiring every `q` is a behaviour change for anyone used to it. The expectation is "unified behind `Esc`", which permits `q` to survive as a documented alias; the milestone picks one and says which.
- **Risk — a guard that pins the placeholder.** Any test asserting "has nothing to show yet" must be rewritten, with the old and new expectation quoted in the commit message.
- **Risk — an incomplete inventory.** B002 and B003 may not start from the owner's examples alone; the table is the deliverable that makes them safe.

## 11. Completion definition

Closed when no hosted panel states an unestablished absence; the terminal paints a shell when opened; `Esc` closes every box and `i` filters on every filterable one, with the table committed; a box can be moved into a panel and `/toast` proves it; one event produces one toast inside its own region; and the help box pages. Each with stored evidence.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| B001 truthful absence and first paint | closed | `plans/implementation/tui-absence-and-box-behaviour-corrective/001-truthful-absence-and-first-paint.md` | `plans/closure/tui-absence-and-box-behaviour-corrective/001-status.md` | none |
| B002 close and filter keys | closed | `plans/implementation/tui-absence-and-box-behaviour-corrective/002-one-close-key-and-one-filter-key.md` | `plans/closure/tui-absence-and-box-behaviour-corrective/002-status.md` | none |
| B003 box-to-panel handoff | closed | `plans/implementation/tui-absence-and-box-behaviour-corrective/003-a-box-can-become-a-panel.md` | `plans/closure/tui-absence-and-box-behaviour-corrective/003-status.md` | none |
| B004 toast frame and duplication | closed | `plans/implementation/tui-absence-and-box-behaviour-corrective/004-one-toast-per-event.md` | `plans/closure/tui-absence-and-box-behaviour-corrective/004-status.md` | none |
| B005 help pager | closed | `plans/implementation/tui-absence-and-box-behaviour-corrective/005-help-pager-keys.md` | `plans/closure/tui-absence-and-box-behaviour-corrective/005-status.md` | none |

## Source verification

2026-12-04 — read against `feat-auto-20261128-eff72923` at `7ea5d47b7`. Verified directly: the placeholder string in `crates/codegg-tui/src/panels/hosted.rs`, the terminal hint in `crates/codegg-tui/src/panels/terminal.rs`, the two-toast frame in the owner's `bad_toast.png`, the duplicate-message mechanism in `crates/codegg-tui/src/commands/manifest_restore.rs::record_launch_override` and `apply_plan`, and the two `docs/toast-disposition.toml` entries. **Not** verified in this pass: the close-key/filter-key inventory, the `/toast` binding behaviour, the existence of a shared pager, and whether `Ctrl+U`/`Ctrl+D` reach the help box. Those are named as the first work package of the milestones that need them, and no change is planned before they are answered.

2026-12-04 (milestone plans written, same branch at `1c40b84cb`) — re-read for B002–B005: the close and filter handlers in `components/dialogs/help.rs`, `files.rs` and `agents.rs`; the `Esc | q` handlers in `job_detail.rs`, `task_view.rs`, `run_detail.rs`, `connection_selection.rs`, `security_review.rs`, `source_preview.rs`, `device_secret.rs` and `trigger_secret.rs`; `SidePanelHost::with_placement` and `materialize_hosted_panel`; `record_launch_override` and its caller `apply_plan`; `PAGE_STEP` and `scroll_by` in `help.rs`. The inventory is now **partial, not exhaustive**: the remaining dialog modules are B002 work package A. **Still not verified:** whether `/toast` today binds a panel or opens a box (B003 work package A resolves it), and whether a shared pager exists outside the help dialog.

2026-12-05 (status reconciliation) — re-read the five milestone closure records' first Status: lines and the record links in the §12 table for this edit; no production source was re-read.
