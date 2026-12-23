# ADR-0100: Contextual space menu replaces the composer hint row

Status: accepted

Date: 2026-12-18

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#29-system-invariants` (2, 3, 7, 8, 24)
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`

Affected subsystem roadmaps:

- `plans/subsystems/tui-contextual-space-and-workspace-files-roadmap.md`
- `plans/subsystems/tui-composer-helix-parity-roadmap.md` (space amendment superseded only)
- `plans/subsystems/tui-editor-helix-keymap-config-roadmap.md` (menu configuration preserved)

## Context

CodeGG currently has two competing discovery surfaces for the same idea. The editor draws a Helix-style space menu in the lower-right corner of its text area (`EditorPrefix::Space`/`SpaceMenu(MenuPath)`, `SPACE_LEAVES`, `EditorKeymap::menu_view`, `EditorWidget::render_space_menu`). Every other surface instead paints a `composer_hint_row` above the composer (`App::composer_hint_row`, `render_composer_hints`, `FrameClaims::hint_rows`). The row always occupies a line (`Esc normal · type` in Insert, `space help` in Normal) and mixes panel hints, chat-seed hints, stop/working keys and safety facts into one truncated string.

`input.rs` maps both `space` and `?` to `InputAction::Help` in both binding maps. ADR-0042's 2026-10-19 amendment and Decision part 7 deliberately kept `space` as the help chord and put the composer's copy-selection verb (`y`) inside that help box via `HelpRoute::Chord`. The editor's menu does not toggle closed on a second `space`, is not drawn over other panels, and closes when focus leaves the editor.

Workorder 4 requires one contextual space menu for the editor and every panel, toggled by `space`, drawn in the lower-right over every panel, updating when another panel is selected while open, while the composer hint row is removed entirely. `?` remains the help chord. This reverses ADR-0042's space amendment and part 7, so a new decision record is required rather than an unrecorded implementation change.

## Decision drivers

- One keyboard-first discovery surface is easier to learn than a hint row plus an editor-only menu, and matches Helix muscle memory.
- A menu opened by `space` must not spend the composer's only default help chord; `?` is already mapped to help in both maps.
- The menu is presentation and key discovery, not key ownership: authoring of leaf actions stays in each surface's authority.
- `space` is text in Insert and in panel filter fields; changing that would make normal typing impossible.
- Safety facts with deadlines (armed exit, pending permission/question, resize mode) must not become hidden behind opening a menu.

## Considered options

### Option A — One App-level contextual space menu, toggled by space, replacing the hint row

A shared menu model and bottom-right overlay is rendered last in frame composition. An App-level open/closed state tracks the source surface and nested path. Each surface supplies entries and leaf dispatch; the editor supplies its configured `EditorKeymap` view and keeps its configurable nested menus. `space` opens and closes the menu in navigation surfaces, `?` opens help, and the composer's copy verb lives in the composer's space menu. Panel-selection chords remain live while the menu is open and the menu re-derives from the newly active surface.

*Benefits.* One appearance and one toggle contract everywhere; the hint row and its layout reservation disappear; panel switching while open works naturally; the editor's keymap configuration remains authoritative for editor leaves.

*Costs.* The editor's prefix state and the app-level overlay must agree about open/closed; every panel needs a menu provider; existing tests and docs that assert `composer_hint_text` or `space help` must migrate.

*Failure modes.* Two menu states can disagree (one owner must be canonical); a leaf key could be consumed by the menu when a panel-switch chord was intended (panel selection is dispatched first); removing the hint row can silently drop safety facts unless they are relocated.

### Option B — Keep the hint row and add a space menu only to non-editor panels

*Benefits.* Smaller diff; no ADR-0042 change.

*Costs and failure modes.* It preserves the duplication the workorder asks to remove, keeps the layout row, and leaves two shapes that can drift; `space` remains help and cannot be a menu prefix.

### Option C — Move the hint row text into a persistent footer chip instead of a menu

*Benefits.* No key change.

*Costs and failure modes.* It does not provide contextual panel actions or nested menus (path/git submenus in Goal 3), keeps `space` as help, and adds persistent visual noise instead of a discoverable menu.

## Decision

**Option A is selected.** The decision has these parts.

1. **One menu overlay.** `crates/codegg-tui/src/components/space_menu.rs` owns the shared menu view model (title/path, ordered entries with key, label, enabled state, nested-submenu marker) and the single renderer. It anchors to the lower-right of the frame, uses one block/theme style, paints after every main/side/editor panel so it is always on top, and clips when the terminal is too small. Its footer names `<space> close` (or equivalent toggle wording).

2. **One open/closed authority.** The App owns a `SpaceMenuState` with the open flag, the source surface identifier, and the nested `MenuPath` for the editor. It is the only authority for whether the box is visible. The editor keeps its prefix parsing/leaf dispatch machinery and `editor.toml` keymap, with `EditorPrefix` and the shared state synchronized at the dispatch boundary; no second visible-menu flag exists.

3. **Toggle and context.** In a navigation surface (editor Normal, composer Normal, files panel Normal, any docked side panel not in a text field), `space` opens the menu when closed and closes it when open. In Insert mode or a panel filter/input field, `space` is inserted as text and never opens the menu. Pressing a different surface's panel-selection chord while the menu is open keeps the menu open and recomputes its entries for the newly selected surface. Opening a modal dialog/command palette closes the menu; `Esc` closes an open menu before any other Escape handling.

4. **Contextual providers.** Each surface implements a menu provider returning its contextual entries from its existing authority. The composer/LLM surface derives entries from the composer's normal-mode verbs and contextual hints (including `y copy selection` as the replacement for the help-box copy verb). The editor derives its entries from `EditorKeymap::menu_view` and its configured nested menus. Files panel and other panels derive entries from their own keymaps/hints; Goal 3 adds the files panel `p` and `g` submenus through the same provider path. A surface with no entries shows a truthful empty menu rather than a dead box.

5. **Help moves to `?` only.** `InputAction::Help` is removed from bare `space` in both binding maps; `?` remains bound to help. The chord-opened `HelpRoute::Chord` copy path is retired after the composer's copy-selection verb moves into the composer's space menu. ADR-0042 Decision part 7 and the 2026-10-19 space-chord amendment are superseded by this record; all other parts of ADR-0042 (single mode axis, closed claim set, mode gate, uppercase dual encoding, guard) remain in force.

6. **Composer hint row removed entirely.** `composer_hint_row`, `render_composer_hints`, the `hint_rows` layout claim and the reserved hint chunk are deleted. The todo/pending work strip, tasks strip, deliverable card, transient banner and prompt remain. Facts that were only on the hint row are preserved on existing non-hint surfaces: time-sensitive armed-exit and modal-state facts go to the footer status segmentation or transient banner, stop/working controls appear in the composer space menu (and existing working strip), and the todo/pending facts stay on the todo strip. No replacement hint row is introduced.

## Consequences

### Positive

- One menu shape and one toggle contract for editor and panels; the row above the composer is gone and the transcript gains that line back.
- Panel navigation remains available with the menu open, so the menu teaches the newly selected panel's keys without extra keystrokes.
- The editor's configurable menu remains intact and other panels gain a provider seam instead of hardcoded strings.

### Negative

- `space` no longer opens help; users must use `?` (already mapped). The help box's route-dependent copy verb is removed and the copy verb is reachable only through the composer space menu.
- Every panel/surface must provide menu entries, and tests that asserted the hint row must be rewritten against the menu or footer.

### Neutral or deferred

- A future surface may add nested submenus through the same provider/path model; top-level Path and Git submenus land in M003.
- Whether non-editor panels become configurable in `editor.toml` is out of scope; only the editor space menu remains configurable.

## Compatibility and migration

- User-visible key change: `space` no longer opens help; `?` remains help. `space` opens the contextual menu instead.
- No storage migration. No configuration key changes; existing `editor.toml` space-menu bindings keep working and gain toggle-close behavior.
- Existing keymap/help docs and tests are updated in the same milestone that changes dispatch.

## Security and reliability implications

- No daemon authority changes. The menu only displays keys and dispatches the same actions the surface already owns.
- Safety facts that were painted on the hint row must remain observable without opening the menu; moving armed-exit/blocked/queued/modal facts to footer/banner is part of acceptance.
- A menu state must close on modal open and be dropped on route/tab switch so a stale menu cannot act on a different workspace.

## Verification

- A rendered frame proves no composer hint row is reserved or painted in Normal and Insert across main routes.
- Dispatch tests prove `space` toggles the menu open/closed in editor and panel surfaces, `space` inserts text in Insert/filter fields, and `?` still opens help.
- A focus-switch test opens the menu, selects another panel via the panel chord, and asserts the menu remains open with the new surface's entries.
- A static check/test proves `input.rs` no longer binds bare space to `InputAction::Help` and no `composer_hint_row`/`render_composer_hints` symbol or layout hint claim remains.
- tui-test receipt: open menu, toggle closed, reopen, switch panel while open, confirm no hint row and changed menu content.

## Supersession

This record supersedes ADR-0042's section `Amendment: the space chord and the copy verb` (2026-10-19) and Decision part 7 only. The remainder of ADR-0042 remains accepted and is not reopened.