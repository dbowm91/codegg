# Session Panel Milestone P003 — The section editor on `e`

Status: conditionally closed; closure record `plans/closure/session-panel-information-and-snippet/003-status.md` names the unmet condition.
Repository baseline: `7ea5d47b7`

Source roadmap: `plans/subsystems/session-panel-information-and-snippet-addendum.md` §7 P003
Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#17-keyboard-and-focus-model`

Applicable ADRs:

- ADR-0042 — Normal-mode key ownership. `e` is added to the panel's own surface and must not shadow a composer binding.
- ADR-0079 — a durable preference write is daemon-owned and carries a revision. The commit goes through the path P001 ships; this milestone adds a second caller, not a second writer.
- ADR-0052 — the catalog is one table and this milestone adds no command. The editor is a panel gesture, not a catalog entry.

Primary class: capability

## 1. Objective

`e` on a focused Session panel opens a section box. Space toggles a row, `J`/`K` move it within its block, `Enter` persists the set, `Esc` restores what was opened, and the panel behind the box reflects every gesture **before** `Enter`.

## 2. Why this shape

The `/statusline` box is the shipped answer to the same problem — a persisted, ordered display selection edited by gesture — and `components/dialogs/status_line.rs` records its four decisions: a copy of the selection in the box, `Enter` as the only writer, `Esc` as a real cancel because nothing behind it moved, and `J`/`K` reusing the application's existing reorder pair. This milestone copies that contract and not its rendering.

The one deliberate divergence is the preview. `/statusline` previews a composed row; a panel's section set has no composed artefact, so the preview is the panel itself: the box opens with the live selection already equal to the committed one (P001), and a toggle writes the live selection immediately, so the panel repaints behind the box. `Esc` restores the ids it opened with. There is no second preview surface to keep in sync.

## 3. Current implementation evidence

Measured at `7ea5d47b7`:

- The panel consumes keys and has no editor arm. `panels/session.rs::handle_key` matches `InputAction` navigation, `ToggleSection`, `FocusSidebar` and `Send`; every other case falls through `_ => {}` to `PanelKey::Consumed`. `e` therefore opens nothing today, and the fallthrough is what keeps a focused sidebar from half-typing a turn.
- The panel advertises its gestures. `panels/session.rs::composer_hints` renders `jk`, `↵`, `space`, `hl` and `⇧S`; `e` is absent.
- The box pattern and its machinery exist: `components/component.rs::DialogType`, `app/types.rs::Dialog`, `app/types.rs::TuiMsg`, `components/dialogs/status_line.rs` (`PREVIEW_ROWS`, `SPECS`, space/`J`/`K`/`Enter`/`Esc`, `ListFilter`), and `components/list_filter.rs::KeyOutcome`.
- The commit path exists and is not a dialog's: `commands/appearance.rs::commit_status_line` is `pub(crate)` and is called from `app/input.rs`, which is how the box reaches the app's writer without owning it.
- P001 ships the registry and the preference this box edits. P003 adds no key to the grammar and no stored value.

## 4. Invariants that must not regress

1. `Enter` is the only writer. Every other gesture edits a live value that `Esc` restores.
2. The box never owns the preference. It holds a copy; `commands/` owns the write, exactly as `commit_status_line` does.
3. A required row cannot be toggled off, and the refusal is visible, not silent.
4. `J`/`K` move only within the row's own block; a move never reorders across a block boundary.
5. In Insert mode, `h`, `l`, `J` and `K` are text. The page movement is read only in Normal mode, before the filter sees the key.
6. `e` is consumed by the panel and never reaches the composer.
7. Exactly one dialog is on screen: this box is appended through the existing dialog queue discipline, never assigned over a mounted dialog.
8. The hint row names `e` when the panel is focused.

## 5. Scope

In:

- a `DialogType` and `Dialog` variant, and the box's render;
- `e` as the panel's open gesture, consumed in `handle_key`;
- toggle, `J`/`K`, `Enter`, `Esc`, and the shared filter for navigation;
- `Ctrl+U`/`Ctrl+D` as `KeyOutcome::Page` for **every** list box, and `h`/`l` as page movement **in this box only**;
- the hint entry;
- the commit caller beside `commit_status_line`.

Out:

- reordering live rows inside a section;
- per-section options, per-section widths or a second panel column;
- a second preference key;
- any command or catalog form;
- any change to `/statusline`'s box beyond the two shared-filter additions.

## 6. Required production changes

- `app/types.rs` — one `DialogType` variant, one `Dialog` variant carrying the opened ids and the live ids, and the `TuiMsg` variants for toggle and move.
- `components/dialogs/mod.rs` — the box module registration and its dispatch arm.
- `components/dialogs/session_panel_sections.rs` — new: the box, modelled on `status_line.rs`.
- `components/component.rs` — the `DialogType` variant beside `StatusLine`.
- `components/list_filter.rs` — `Ctrl+U`/`Ctrl+D` as `KeyOutcome::Page` for every list; the `h`/`l` ruling stays in this box's key handler.
- `panels/session.rs` — the `e` arm and the hint entry.
- `commands/appearance.rs` or a sibling — the commit caller through P001's writer.
- `app/input.rs` — the dispatch arm that routes the box's `Enter` to the commit path, mirroring the `commit_status_line` call already there.

## 7. Ordered work packages

### A. The shared filter additions

Intent: the two keys the roadmap names land once, in the shared grammar, so every list box gains them rather than this box alone.

Changes: `Ctrl+U`/`Ctrl+D` to `KeyOutcome::Page`; a test that every list box consuming `ListFilter` honours them.

Acceptance: a `list_filter` unit test for both keys; a test that a box which does not handle `Page` still receives the outcome rather than a character.

### B. The box

Intent: the four gestures, the copy, and the restore.

Changes: the dialog; the `TuiMsg` variants; the render.

Acceptance: gesture tests mirroring `status_line`'s — space toggles; a required row refuses; `J`/`K` reorder within a block; `Enter` carries the ids; `Esc` returns the opened ids; a filter string narrows the rows and does not edit them.

### C. The panel gesture

Intent: `e` opens the box and cannot leak.

Changes: `panels/session.rs::handle_key`; `composer_hints`.

Acceptance: a test that `e` on a focused panel produces the open intent and is `PanelKey::Consumed`; a test that the composer receives nothing; a hint test that the rendered row contains `e`.

### D. The live preview

Intent: the panel is already showing the gesture's result before `Enter`.

Changes: the toggle writes the live selection through P001's setter; `Esc` restores the opened copy.

Acceptance: a test that the live selection equals the committed selection on `Enter`; a test that `Esc` restores exactly the opened ids, including order; a render test that a toggled-off block disappears from the panel behind the box.

### E. Mode discipline

Intent: text stays text.

Changes: none beyond the key ordering in the box.

Acceptance: a test that `h`, `l`, `J` and `K` are characters in Insert mode; a test that `h`/`l` page in Normal mode in this box only and remain collapse/expand in the panel.

### F. Failure, docs and receipt

Intent: a failed write is visible and never a rollback that contradicts the screen.

Changes: the toast on a failed commit; `architecture/tui.md`, `docs/tui.md`; the receipt.

Acceptance: a test that a failed write leaves the live selection changed and toasts, matching `commit_status_line`; a stored frame of the box open at 150x45.

## 8. Failure, cancellation, restart and contention semantics

- A failed write leaves the live selection changed and toasts. A rollback would contradict what the user sees; `commit_status_line` already set this precedent.
- `Esc` cancels a gesture set, not the preference. After a successful `Enter`, `Esc` is no longer available because the box closed.
- A restart re-reads the preference (P001); the box always opens at the committed value.
- A session switch does not close the box; the selection is a display preference, not session state.
- One writer: `commands/` owns the preference. The box and the panel hold copies.

## 9. Compatibility and migration

- No wire change, no migration, no new preference key.
- A stored id this build does not know is dropped at paint (P001) and is not shown in the box.
- An older build reading the same preference keeps its own selection; the key is additive.

## 10. Required tests

Focused:

- `components/list_filter.rs`: `Ctrl+U`/`Ctrl+D` page; a character still reaches the filter.
- `components/dialogs/session_panel_sections.rs`: the five gestures, the required-row refusal, and the filter's non-destructive narrowing.
- `panels/session.rs`: `e` consumed; the hint row.

Integration:

- open, toggle, `Enter`, restart, read back the selection;
- open, toggle, `Esc`, assert the committed value unchanged.

Render:

- a `tui_render` member painting the box at 100, 60 and 40 columns, and the panel behind it before and after a toggle.

Non-regression:

- the `status_line` box's gesture tests unchanged;
- the sidebar's `space`, `hl`, `jk` and `⇧S` behaviour unchanged.

## 11. Required verification commands

    cargo test -p codegg-tui --lib list_filter
    cargo test -p codegg-tui --lib session_panel_sections
    cargo test -p codegg-tui --lib panels::session
    cargo test -p codegg-tui --lib status_line
    cargo test -p codegg-tui --test tui_render -- session_panel
    scripts/verify.sh quick
    scripts/verify.sh scoped

Report each command's actual result. A command not run is reported as not run.

## 12. Documentation updates

- `architecture/tui.md` — the box's gesture table, the live-preview divergence from `/statusline`, and the rule that `Enter` is the only writer.
- `docs/tui.md` — `e` on the Session panel, and what each gesture does.
- `docs/cli.md` — no change; this milestone adds no command.

## 13. Acceptance criteria

1. `e` on a focused Session panel opens the box, and the composer receives nothing.
2. Space toggles the highlighted row; a required row refuses with a visible reason.
3. `J`/`K` move a row within its block and never across one.
4. The panel behind the box reflects every toggle before `Enter`.
5. `Enter` persists the ids and closes; a restart shows the same set in the same order.
6. `Esc` restores the opened ids exactly, and the stored value is unchanged.
7. `h`, `l`, `J` and `K` are text in Insert mode.
8. `Ctrl+U`/`Ctrl+D` page every list box, not only this one.
9. The focused panel's hint row names `e`.
10. `/statusline`'s box behaves exactly as before.

## 14. Stop conditions

Report rather than proceed if:

- `e` is already bound to a Normal-mode action with a different owner. Stop, name the owner, and propose a different key rather than shadowing it.
- the live-preview requirement cannot be met without the box holding the preference writer. Stop and name the second writer.
- the shared filter cannot gain `Page` without changing an existing box's behaviour. Quote the box and the test before changing it.
- the box cannot be mounted beside the existing dialog queue without a second "one dialog" rule.

## 15. Closure evidence required

- the test names and results for §10 with the exact commands from §11;
- two stored frames at 150x45: the box open over the panel, and the panel after `Esc`;
- the answer to whether `e` reaches the box from Insert mode, recorded as measured;
- a closure record at `plans/closure/session-panel-information-and-snippet/003-status.md`.

## 16. Handoff notes

- Read `components/dialogs/status_line.rs` first. Its comment block states why `Esc` needs no restore memory there; this box needs one, and that difference is the whole divergence.
- `panels/session.rs` ends in `_ => {}` and `PanelKey::Consumed` on purpose. Add the `e` arm **before** the fallthrough, and keep the fallthrough.
- The commit path is `pub(crate)` in `commands/`, called from `app/input.rs`. Do not call a `commands::` function from inside the panel.
- `DialogType` and `Dialog` are both in `app/types.rs`; a variant added to one without the other is a non-exhaustive match, not a hidden default.
- Do not add a second preference key. The editor edits P001's value.
