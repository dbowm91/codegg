# Legibility and Agent-Context Milestone Q002 — One List Contract in the TUI

Status: implemented
Repository baseline: `d32161e87`

Source roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Long-term requirements: `plans/000-long-term-specification.md` §4.2
Applicable ADRs: none. No surface, authority or protocol moves; every change is behind an existing key handler.
Primary class: polish

## 1. Objective

Every list box in the TUI is built from the same three parts — a filter, a cursor, a row painter — and the five render bodies no caller reaches are gone. A user-visible consequence: the scroll behaviour just corrected in `/agents` (a cursor that pinned itself to the top row) is a class, not an incident, and the other boxes should not be able to repeat it.

## 2. Why this milestone is ready

Independent of the rest of the line. `components/list_filter.rs` and `components/scroll.rs` exist and are used by three dialogs and several call sites; this milestone extends their reach rather than designing them. The dialog frame contract (`Section::hint`) is closed and enforced by `check_dialog_frame_conformance.py`, so the painter work cannot collide with it.

## 3. Current implementation evidence

- 44 modules under `crates/codegg-tui/src/components/dialogs/`, 35,058 lines.
- **Filters.** `ListFilter` (`components/list_filter.rs`, `pub(crate)`, with `push/pop/clear/matches/handle_key` returning `KeyOutcome`) is used by `panel_list.rs`, `status_line.rs` and `theme.rs`. Four dialogs still carry a raw string: `command.rs:18` (`query`), `model.rs:60`, `session.rs:249`, `template.rs:20` (`filter`). A fifth string, `workspace_dashboard.rs:51` (`filter_query`), is a different shape: it is a render snapshot of a filter the `App` owns — the module's own comment says the App handles the filter text — so it is classified before any migration rather than counted as a hand-rolled filter.
- **Cursors.** 24 `select_up`/`select_down` method definitions across 12 dialog modules, against one `ListCursor` (`components/scroll.rs`: `up/down/page_up/page_down/home/end/place`). `CenteredScroll` is named by nine files; the rest re-derive their own window arithmetic.
- **Paint loops.** At least eight loops repeat the same shape — enumerate, skip while `i < scroll`, choose the selected style, format the row. `template.rs` contains two of them with the same body.
- **Dead render bodies.** Five dialogs carry a complete second render implementation as `impl Widget for &X` beside the live `impl Component for X`: `ConnectDialog` (316 lines), `ImportDialog` (139), `TreeDialog` (96), `TemplateDialog` (79), `ShareDialog` (12) — 642 lines. No `frame.render_widget(&<dialog>, …)` call exists anywhere in the crate, `apps/desktop` or `tests/`; the only Widget-trait call sites are the transcript, the composer and the status bar.

## 4. Invariants that must not regress

- **Key handling is unchanged.** The same keys produce the same outcome on the same surface; `scripts/check_tui_composer_key_authority.py`, `check_tui_editor_key_authority.py` and `check_tui_files_keymap_drift.py` stay green.
- **Rendering is byte-identical** for the same state and size. A snapshot diff is a failure, not an acceptable visual change.
- **`Section` remains the only frame painter**; the verbs stay on the bottom edge (`check_dialog_frame_conformance.py`).
- **`ScrollPolicy::Wrap` stays opt-in.** One recorded ring caller exists (`theme.rs`); a list that clamps must not start wrapping because it moved onto `ListCursor`.
- `docs/toast-disposition.toml` is not edited by this milestone. A new toast is a reported need, not an edit.

## 5. Scope

**In:** the dead `impl Widget` bodies; the four raw filter fields; `select_up`/`select_down` in the 12 dialog modules; one shared row painter and one row-budget helper; the tests and `tui-test` transcripts named in §10.

**Out:** the transcript, composer and status bar Widget implementations (they are live); `permission.rs`'s title badge (a recorded guard exception); the editor and its key handling; any change to a dialog's verbs or size; performance work as a goal.

## 6. Required production changes

### 6.1 Delete the dead render bodies

Delete all five `impl Widget for &X` blocks and any import that becomes unused. The condition is the search that found no caller, repeated in the closure record. `ShareDialog`'s block is 12 lines and may be a thin delegation — read it before deleting, and if it *is* called from a test, keep it and record why.

### 6.2 One row painter

Add `paint_list_rows` beside `ListCursor`, taking rows, the cursor's offset, the selected index, the viewport and the theme, and returning the rows painted. It owns the three things every loop repeats: the scroll skip, the selected style, and the alternate background. Then reduce `template.rs`'s two loops to it first — they are identical, so the extraction is proved before any dialog's shape changes.

Row budget: one `row_budget(area, chrome_rows) -> usize` helper replaces the `saturating_sub` arithmetic each dialog re-derives, so a budget and the paint cannot disagree — the defect that once let the themes box render zero rows and no message.

### 6.3 Migrate the four filters

For each of `command.rs`, `model.rs`, `session.rs`, `template.rs`: replace the string field with `ListFilter`, route the key path through `handle_key` → `KeyOutcome`, and render the query through `filter_row`/`mode_badge`. `model.rs` has the most surface (it also holds a capability map); migrate it last. `workspace_dashboard` is classified first and separately: if the App is the owner of its filter, the `ListFilter` belongs in the App state and the snapshot keeps carrying only what it renders — which may put this dialog out of scope.

### 6.4 Migrate the cursors

For each of the 12 modules: replace the paired `select_up`/`select_down` (and any hand-rolled page/home/end) with `ListCursor::up/down/page_up/page_down/home/end`, constructing it with `ScrollPolicy::Clamp` unless the dialog is a ring. **D2 must be answered before this step:** whether `CenteredScroll` becomes the single policy for list boxes or remains one option. The plan's default is Clamp plus CenteredScroll for long lists, and the owner is asked before a ring list changes.

Order by risk, not by file name: dialogs with no filter first, then the four filtered ones, `model.rs` last.

## 7. Ordered work packages

1. **W1 — delete.** The five dead bodies, the search evidence, and a build. Independent of everything else.
2. **W2 — the painter.** `paint_list_rows` and `row_budget`, called first by `template.rs`'s two loops.
3. **W3 — filters.** Four dialogs, one commit each, `model.rs` last.
4. **W4 — cursors.** Twelve modules, one commit each, ordered by risk.
5. **W5 — receipts.** The `tui-test` scenarios in §10 plus the closure record.

## 8. Failure, cancellation, restart, contention semantics

No task, lock or cancellation path changes. The one runtime consideration is that a dialog may be rendered while its rows are reloaded from the daemon (the agents roster does this); the painter must read the same slice length it was given and must not index past it. A cursor placed beyond a shortened list is clamped by `ListCursor::place`, which is why the painter takes the cursor rather than an index pair.

## 9. Compatibility and migration

No public type changes outside the crate: `ListFilter` and `ListCursor` are `pub(crate)`. A dialog's struct field changes from `String` to `ListFilter`, which is internal. No saved state, config key or wire type is affected.

## 10. Required tests

- **Unit:** `paint_list_rows` paints the selected row once and never paints a row below the viewport; `row_budget` clamps at zero; a Clamp cursor stops at both ends and a Wrap cursor rings.
- **Existing families:** `cargo test -p codegg-tui --lib` and `cargo test -p codegg-tui --test tui_render` must pass unchanged. If a snapshot changes, the change is the defect unless the plan said so.
- **`tui-test` (required, not optional):** a live transcript at **150x45** and **240x45** for each migrated surface — `/agents` (roster scroll past the fold), `/models` (filter typing, then scroll), `/themes` (wrap still rings), `/files` (scroll parity), and one unfiltered dialog (`/sessions`). Each transcript must show the cursor moving while rows above it stay visible; that is the property the user reported broken.
- **Anti-vacuity:** one test that fails if the painter is bypassed — a dialog whose rows are painted by the old loop must be caught by the family that reads every dialog module. If no such test exists, add one that asserts each migrated dialog names `paint_list_rows`, so a new dialog cannot quietly re-derive.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib
cargo test -p codegg-tui --test tui_render
python3 scripts/check_dialog_frame_conformance.py
python3 scripts/check_tui_composer_key_authority.py
python3 scripts/check_no_hardcoded_selection_colours.py
scripts/verify.sh quick
scripts/verify.sh full
```

Plus the `tui-test` runs named in §10, recorded as transcripts with the terminal size in the caption.

## 12. Documentation updates

- `architecture/tui.md` — one paragraph: a list box is a filter, a cursor and a painter, and a new dialog uses all three.
- `.opencode/skills/tui/SKILL.md` — the pointer to that paragraph. Q007 shrinks this skill; if Q007 has landed, add one line, not a section.

## 13. Acceptance criteria

1. The five `impl Widget for &X` bodies are gone, and the closure record carries the search that found no caller for each.
2. No dialog module defines `select_up` or `select_down`, and none holds a raw `filter: String`.
3. `template.rs` paints through `paint_list_rows` at both of its former loops, and the two render identically.
4. The `tui-test` transcripts at both sizes show the cursor moving with rows above it visible on every migrated surface.
5. `verify.sh full` passes, and no snapshot changed.

## 14. Stop conditions

- If deleting a Widget body changes a rendered frame, stop: the body was live through a path the search missed, and the search is the defect to fix first.
- If `ListFilter`'s `KeyOutcome` cannot express a dialog's key semantics without widening the enum, stop and record the dialog as an exception rather than widening a shared type to fit one caller.
- If a dialog's rows come from a daemon response mid-render and the cursor migration would change when that response is read, stop and split that dialog out.
- If D2 is unanswered, do not touch `theme.rs` or any ring list.

## 15. Closure evidence required

The deletion searches, the before/after `tui-test` transcripts at 150x45 and 240x45, the two test-family results, the `verify.sh full` exit status, and a closure record that names every dialog migrated and every one left with its reason.
