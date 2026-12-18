# TUI contextual space menu and workspace files Milestone 001 — Contextual space menu replaces the composer hint row

Status: closed

Closure record:

- `plans/closure/tui-contextual-space-and-workspace-files/001-status.md`

Repository baseline: `a44582b7e` (branch `feat/auto-20261217-8ab62ae2`)

Source roadmap:

- `plans/subsystems/tui-contextual-space-and-workspace-files-roadmap.md` (M001)

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#29-system-invariants` (2, 3, 7, 8, 24)
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`

Applicable ADRs:

- `plans/adrs/ADR-0100-contextual-space-menu-replaces-composer-hint-row.md`
- `plans/adrs/ADR-0042-composer-normal-mode-key-ownership.md` (all parts except its space-chord amendment and Decision part 7)

Primary class: capability (with invariant: no composer hint row)

## 1. Objective

Replace the composer hint row with one shared, bottom-right, top-most contextual space menu that toggles with `space` in the editor and every panel, shows entries for the active surface, updates while another panel is selected with the menu open, and leaves `?` as the help key. The composer hint row and its layout reservation are deleted entirely while the todo/pending-work strip and safety facts remain observable.

## 2. Why this milestone is ready

ADR-0100 is the only architectural decision required and no code dependency precedes this milestone. The editor already implements a Helix-style space menu (`EditorPrefix::Space`/`SpaceMenu(MenuPath)`, `SPACE_LEAVES`, `EditorKeymap::menu_view`, `EditorWidget::render_space_menu`) whose appearance and keymap contract are the model to adopt. The composer hint row is produced through one chain (`composer_hint_row` → `composer_hint_text_bounded` → `render_composer_hints` → `FrameClaims::hint_rows`), so its removal and the relocation of its facts are bounded.

## 3. Current implementation evidence

- `crates/codegg-tui/src/app/mod.rs`: `composer_hint_row` returns `fit_row(&["Esc normal", "type"])` in Insert and `fit_row(&["space help"])` in Normal; `composer_hint_text_bounded` composes resize mode, pending shell ask, chat seed, editor route, `llm_buffer_key_hints()`, panel `composer_hints`, `situational_facts()` (armed exit, agents blocked, queued count) and `last_error`; `situational_facts` and `llm_buffer_key_hints` are adjacent; `InputAction::Help` is handled around line 4817 and opens `Dialog::Help(HelpRoute::Chord)`.
- `crates/codegg-tui/src/app/render.rs`: `render_composer_hints` (around line 3497) paints the row and is called around line 917; `render_footer`/`build_status_summary` (around line 3886) render the status row; the editor's space-menu view is painted around line 1662.
- `crates/codegg-tui/src/layout.rs`: `FrameClaims` has `hint_rows`/`todo_rows`; `FramePlan` has `hint`/`todo`/`tasks`; `session_layout` and `plan_frame` reserve the hint rows before the todo rows.
- `crates/codegg-tui/src/input.rs`: both Normal and Insert binding maps bind `(NONE, Char(' '))` and `(NONE, Char('?'))` to `InputAction::Help` (around lines 893, 934, 1171, 1200); `HelpRoute` (line 68) carries the chord route and `help_entries_for_mode_and_route` (around line 2146) publishes `y copy selection` there.
- `crates/codegg-tui/src/editor.rs`: `EditorPrefix::Space`/`SpaceMenu(MenuPath)` (lines 119–135), `leaves()` (line 416), `SPACE_LEAVES` (line 721), `SPACE_LEAF_LABELS` (around line 869).
- `crates/codegg-tui/src/editor_keymap.rs`: `MenuPath` (line 196), `EditorMenuView` (around lines 248/290), `EditorKeymap::menu_view` (line 445).
- `crates/codegg-tui/src/components/editor.rs`: `EditorWidget::render_space_menu` (around line 1223) paints the menu inside the editor's text area and does not toggle closed.
- `crates/codegg-tui/src/commands/editor.rs`: `resolve_space_menu` (around line 6295), `arm_space_menu` (around line 6320), `handle_normal_key` (line 6619), and the `space` arm (around line 7243).
- `crates/codegg-tui/src/panels/mod.rs`: `SidePanelHost::composer_hints` (line 1616) delegates to panel implementations; `chat_browser.rs::normal_hints`/`input_hints` return `HintLine`; `components/hint_line.rs` owns the hint type; `components/component.rs::keymap_hint_line`/`advertised_hints` (lines 113–121) expose advertised keys.
- `crates/codegg-tui/src/app/state/` holds panel/route state; `app/render.rs` composes main, side, editor panels and modal dialogs; `SidePanelId` (panels/mod.rs line 447) with `Files` at line 519.

## 4. Invariants that must not regress

- No composer hint row is reserved or painted in any route, mode or dialog.
- `space` inserts a space character in Insert mode and in every panel filter/input field; it never opens the menu there.
- `?` remains bound to help in both Normal and Insert maps; bare `space` never opens help.
- The menu is always painted after main, side and editor panels (top-most) and anchors bottom-right; a terminal too small clips the box rather than panning the layout.
- While the menu is open, panel-selection chords still move focus and the menu stays open with the newly selected surface's entries.
- The editor's configured `editor.toml` space menu remains authoritative for editor leaves, including nested menus.
- Existing todo/pending-work and tasks strips remain rendered as before; armed exit, blocked agents, queued prompts, pending shell ask and resize mode remain observable without opening the menu.
- The modal/dialog focus rules, `Esc` precedence and two-press exit arming remain intact.

## 5. Scope

### In scope

- Shared space-menu model and renderer module; App-level open/closed state with source surface and nested path.
- Toggle semantics for `space` in the editor and every non-text navigation surface; text-space in Insert/filter fields.
- Contextual providers for editor, composer/LLM surface, files panel and side panels.
- Live panel switching while the menu is open.
- Removal of `composer_hint_row`, `composer_hint_text*` hint composition where it only fed the row, `render_composer_hints`, `FrameClaims::hint_rows`/`FramePlan::hint` reservation, and the `space` → help mapping.
- Relocation of safety/status facts to existing footer/banner and composer menu entries; migration of the composer `y copy selection` verb into the composer space menu and retirement of the chord help route.
- Tests, documentation, skill/architecture updates, and tui-test receipts under `/Users/davidbowman/projects/screenshots/workorder4`.

### Explicitly out of scope

- Files-panel create/rename/copy/delete and path/git submenus (M002/M003); the provider seam is designed so M003 can add nested files entries without changing the renderer.
- Making non-editor panel menus configurable through `editor.toml`.
- Git awareness (M004), command catalog changes, new daemon requests, storage changes and any behavior change to editor text editing.

## 6. Required production changes

### Core/domain

None. No daemon or core domain types change.

### Storage and migrations

None.

### Protocol and DTOs

None.

### Runtime and concurrency

- `SpaceMenuState` lives in `App` (or `App`'s UI state) with: `open: bool`, `source: SpaceMenuSource` (Editor, Composer, Files panel, Side panel id, etc.), `path: MenuPath` (empty at top level), and an optional leave-selection. It is the single visible-menu authority; the editor's `EditorPrefix` is synchronized with it at dispatch/query boundaries rather than owning a second visibility flag.
- Opening order: panel-selection chords are dispatched before menu leaf lookup so `Shift+L`/`Shift+H` etc. switch panels while open. Any modal dialog or command-palette open closes the menu. `Esc` closes an open menu before any other Escape handling. Route/tab/session switches close the menu so a stale menu cannot act on another workspace.
- When the menu is open and focus changes to another panel via a panel chord, the menu recomputes entries for the new surface and stays open (editor nested path resets when leaving the editor surface).

### Frontend or operator surface

- New `crates/codegg-tui/src/components/space_menu.rs`: view model (`SpaceMenuView`, `SpaceMenuEntry { key, label, enabled, opens_submenu }`, title/path and close hint) and one renderer used by every surface. Anchors to the lower-right of the frame after all panels; single border/theme style matching the editor's current menu; clips on small terminals; truthfully renders an empty menu when a surface has no entries.
- `App` render order adds `render_space_menu` last, after editor/side/main panels and after the editor widget no longer draws its own copy.
- Editor provider: derives entries from `EditorKeymap::menu_view` at the current `MenuPath`; leaf dispatch remains in `commands/editor.rs`; `space` toggles closed when the menu is already open on the editor; `editor.toml` configuration and nested `q`-style submenu navigation remain unchanged.
- Composer/LLM provider: entries for the composer's normal-mode verbs and contextual hints, including `y copy selection` when a selection exists and stop/working controls when a turn is active; built from the same state that previously fed `composer_hint_text_bounded`, not a new hardcoded list where an existing keymap/hint producer exists.
- Files panel and side-panel providers: entries built from each panel's existing keymap/hint authority (`SidePanelHost::composer_hints`, `keymap_hint_line`, panel key handlers). Panels with no contextual actions show the truthful empty menu.
- Remove the hint row: delete `composer_hint_row`, `render_composer_hints`, the hint-row branch of `composer_hint_text_bounded` (retain/refactor any pure helper still used by the menu), `FrameClaims::hint_rows`, `FramePlan::hint` and the layout reservation/painting call. Keep `todo_rows`/`tasks` reservations and rendering.
- Relocate facts: armed-exit latch, agents blocked, queued count, pending shell ask, resize mode and last error move to the footer status summary/transient banner where not already shown; working/stop controls appear in the composer space menu and the existing working strip. No fact may exist only inside the closed menu.
- Help migration: remove `(NONE, Char(' '))` → `InputAction::Help` from both binding maps, keep `?`; retire the chord-opened help copy route (`HelpRoute::Chord` copy path) once `y copy selection` is reachable through the composer space menu; update `help_entries_for_mode_and_route` and the help dialog copy accordingly.

### Security and authorization

- No authority change. The menu displays keys and dispatches only actions the surface already owns; no new tool, daemon request or filesystem access is introduced.
- A stale open menu is closed on route/tab/session/modal transitions as a UI correctness rule.

### Documentation and static guards

- Update `architecture/tui.md` (hint row removal, space menu module/state/provider contract, layout claims), `docs/tui.md` (space menu toggle, `?` help, key tables) and `.opencode/skills/tui/SKILL.md` (module map and contract pointers).
- Update `plans/adrs/ADR-0042-composer-normal-mode-key-ownership.md` only with a dated supersession pointer if the repository convention requires it; accepted ADR history is not rewritten. `plans/adrs/README.md` gains an ADR-0100 note if needed.
- Update keybinding/guard fixtures that assert `space` is help or assert `composer_hint_row` text. Re-bank comment/skill/doc budgets only through their sanctioned commands if touched.

## 7. Ordered work packages

### Work package A — Shared space-menu model and renderer

Intent: create one menu view model and one bottom-right renderer with no behavior change to existing panels yet.

Required changes: new `components/space_menu.rs` with view/entry types, entry rendering (key column, label, disabled/nested marker, path title, close hint), bottom-right anchoring over an arbitrary `Rect`, and clipping. Move/adapt the editor's menu painting code onto it so editor rendering becomes the shared renderer.

Acceptance evidence: unit render tests for top-level entries, nested path title, empty menu, disabled entry and small-terminal clipping; existing editor menu tests still pass through the shared renderer.

### Work package B — App-level state, toggle and dispatch precedence

Intent: make `SpaceMenuState` the one authority for visibility and wire toggle/dispatch ordering.

Required changes: add `SpaceMenuState` to `App`; bind `space` in navigation surfaces to `toggle_space_menu`; keep text-space in Insert and filter/input contexts; dispatch panel-selection chords before menu leaf keys; close on modal open, route/tab switch and first `Esc`; implement source recomputation when the active surface changes while open; sync editor `EditorPrefix` with the shared state so a second `space` on the editor closes the menu.

Acceptance evidence: dispatch tests for open, toggle-close, open on editor then switch to another panel and back, `space` inserting text in Insert/filter, `Esc` precedence, modal-open closing, and stale source closing on route switch.

### Work package C — Contextual providers for composer, editor, files and side panels

Intent: each surface exposes its contextual entries through one provider seam.

Required changes: define the provider contract (e.g. `App::space_menu_provider()` returning entries + a leaf action enum mapped to existing dispatch); wire editor (`EditorKeymap::menu_view`), composer (existing normal-mode verbs/hints including `y copy selection` and stop/working controls), files panel (existing keys) and side panels (`SidePanelHost` hints). Replace the editor widget's own menu paint call with the App-level overlay. Keep M003's nested files submenus in mind by making entries carry a submenu path/identifier.

Acceptance evidence: unit tests asserting entries for editor, composer, files and each side panel; test that panel switch while open recomputes entries and keeps open; test that an empty surface renders the empty menu.

### Work package D — Remove composer hint row, relocate facts, migrate help

Intent: delete the hint row and every claim/producer tied only to it, with no lost safety facts.

Required changes: delete `composer_hint_row`/`render_composer_hints` and the hint-row reservation/painting; refactor `situational_facts`/`llm_buffer_key_hints` into the provider/footer as needed; add footer/banner coverage for armed exit, blocked/queued, pending ask, resize mode and error; remove `space` → `InputAction::Help` in both maps; retire `HelpRoute::Chord` copy path; update help rendering and tests.

Acceptance evidence: render tests showing no hint row in Normal/Insert across main routes and the transcript gaining the line; footer tests for each relocated fact; input-map tests proving `space` is not help and `?` is help; `composer_hint_row`/`render_composer_hints`/`hint_rows` absent from source.

### Work package E — Documentation, guards, tui-test receipts

Intent: keep contracts/docs accurate and prove the user-facing behavior live.

Required changes: update `architecture/tui.md`, `docs/tui.md`, `.opencode/skills/tui/SKILL.md`; adjust any keybinding/advertised-key guard fixtures; write the tui-test script/receipt under `/Users/davidbowman/projects/screenshots/workorder4` driving: initial frame with no hint row, `space` opens menu, `space` closes it, reopen then panel-switch chord with menu open showing changed entries.

Acceptance evidence: docs updated with dated source verification; focused tests and guards green; tui-test receipt captured and stored.

## 8. Failure, cancellation, restart, and contention semantics

- Menu state is transient UI state; a restart shows it closed. No durable state is introduced.
- If focus/route changes while a leaf action is in flight, the action uses the surface authority it was dispatched against; the menu closes on route/tab/session switch and no stale entry targets another workspace.
- Opening a modal closes the menu so two overlays cannot claim the same key.

## 9. Compatibility and migration

- User-visible key change: `space` toggles the menu; `?` remains help. Existing help text and keybinding docs are updated in the same change.
- Existing `editor.toml` space-menu bindings keep working; the menu gains toggle-close and shared rendering.
- No protocol, storage or configuration migration. Legacy `composer_hint_row` symbols and layout claims are deleted, not deprecated.

## 10. Required tests

### Focused unit tests

- `components/space_menu` renderer: default, nested, empty, disabled, clipped geometry.
- Provider entries per surface; toggle state machine; `Esc`/modal/route-close precedence; panel-switch-while-open recomputation; editor `EditorPrefix`/shared-state synchronization.
- Input maps: `space` not bound to Help in Normal/Insert; `?` bound to Help; space text insertion in Insert and filter inputs.

### Integration tests

- TUI render family tests for absence of the hint row in Normal/Insert/main routes and footer fact rendering.
- Editor menu tests updated to the shared renderer and toggle-close.

### Restart and recovery tests

- State is transient; test that a fresh App has the menu closed and no hint row.

### Contention and cancellation tests

- Panel-selection chord while open keeps the menu open and updates entries; a second chord back restores the previous surface's entries. Modal-open closes. Stale route switch closes.

### Security and negative tests

- No new authority; test that every composer menu leaf dispatches only through the existing action path and that a disabled/absent selection does not dispatch `y copy selection`.

### Migration and compatibility tests

- Existing `editor.toml` nested menu fixture still renders and dispatches through the shared overlay; no stale references to `HelpRoute::Chord` copy behavior remain.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --test tui_render
cargo test -p codegg-tui --lib -- space
cargo fmt --all -- --check
scripts/verify.sh quick
```

Never run `scripts/verify.sh full` in this workorder; run `scripts/verify.sh quick` after the milestone and focused tui-test receipts. Run `python3 scripts/check_first_party_skills.py` after editing `.opencode/skills/tui/SKILL.md` and bank only through sanctioned commands if a budget guard requires it.

## 12. Documentation updates

- `architecture/tui.md`: space menu module, App state/provider contract, removal of hint row and `hint_rows` layout claim, help/copy migration.
- `docs/tui.md`: space toggle, `?` help, contextual menu per panel, removed hint row.
- `.opencode/skills/tui/SKILL.md`: module map and contract pointers.
- `plans/adrs/ADR-0100-...md`: set accepted status/date and record acceptance when promoted; roadmap/registry statuses.

## 13. Acceptance criteria

- `space` opens and closes one lower-right, top-most menu with the same appearance in the editor and every panel.
- The menu content is contextual to the selected panel and updates when another panel is selected while the menu stays open.
- No composer hint row exists in any situation; todo/pending-work row remains.
- `?` still opens help; `space` no longer opens help and inserts text in Insert/filter fields.
- Safety/status facts previously on the hint row remain visible without opening the menu.
- tui-test proves toggle, absence of the hint row, and dynamic menu change on panel switch.

## 14. Stop conditions

- An unresolved architecture decision materially changes authority, ownership or key contract.
- Removing the hint row would drop a safety fact with no existing non-hint surface to carry it.
- The shared overlay cannot preserve the editor's configured nested keymap without a second menu authority.
- Scope expands into files mutation or git awareness (M002–M004).

## 15. Closure evidence required

- Commit(s) implementing the work packages.
- Test command outputs and counts for focused tests and `scripts/verify.sh quick`.
- tui-test receipt path under `/Users/davidbowman/projects/screenshots/workorder4` with stored frames showing toggle and panel-switch changes.
- Documentation diff summary and dated source verification lines.
- Closure record `plans/closure/tui-contextual-space-and-workspace-files/001-status.md`.

## 16. Handoff notes

- The workorder forbids `scripts/verify.sh full` and pushing; commit locally as work packages land.
- `render.rs` and `app/mod.rs` are large; use existing helper boundaries and avoid driving behavior through `AppMode` alone (use `App::is_ws_attach_transport()` where an answer path is involved).
- Follow the TUI skill rules for slow handlers (`spawn_tui_task` + `finish`/`fail`) if any asynchronous action is added; this milestone should stay synchronous.

## Source verification

Checked 2026-12-18 against baseline `a44582b7e`: hint row chain in `crates/codegg-tui/src/app/mod.rs`, `app/render.rs`, `layout.rs`; input map space/help bindings in `input.rs`; editor space menu in `editor.rs`, `editor_keymap.rs`, `components/editor.rs`, `commands/editor.rs`; panel hint delegation in `panels/mod.rs` and `chat_browser.rs`.
