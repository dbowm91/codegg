# Repos Panel Milestone 002 — Panel Integration and Focus-View Keymaps

Status: implemented

Closure record: `plans/closure/repos-panel/002-status.md`

Implementation commits: `4b882acb6`

Repository baseline: `d0690908a` on `feat/auto-20261217-8ab62ae2` (2026-12-18)

Source roadmap:

- `plans/subsystems/repos-panel-roadmap.md#rp002--panel-integration-and-focus-view-keymaps`

Long-term requirements:

- `plans/000-long-term-specification.md#13-multi-project-and-multi-session-tui`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`

Applicable ADRs:

- `plans/adrs/ADR-0103-daemon-owned-repositories-panel-organization.md` (D9)

Primary class: capability

## 1. Objective

Make the repos panel a first-class panel in `/panels` and `/repos`, and add
temporary, non-persisted panel shortcuts: `[` swaps the left panel to Repos and back
to its prior state, `]` swaps the right panel to Session and back (including to no
right panel), and `\\` hides all panels for focus view and restores them exactly.

## 2. Why this milestone is ready

- RP001 establishes the Repos dialog/panel identity and component entry.
- The existing `/files` command and `/panels` selector provide the exact pattern for
  panel catalog registration and `Shift+H/L/J` docking.
- `PanelSlot` already records prior panel occupancy for explicit occupy/restore;
  the missing piece is a frontend-scoped temporary override + focus-view snapshot.

## 3. Current implementation evidence

- `crates/codegg-tui/src/panels/mod.rs`: `SidePanelId::ALL` ends with `Diff, Review,
  Files`; `SidePanelHost` owns three `PanelSlot`s; `PanelSlot::occupy/restore`
  track displaced states. No temporary same-edge override or hide-all snapshot.
- `crates/codegg-tui/src/dialog_map.rs`: `DialogType` maps dialogs to dock targets;
  adding `SidePanelId::Repos` requires all match sites updated.
- `crates/codegg-tui/src/command.rs` / `crates/codegg-core/src/command_catalog.rs`:
  `/files` and `/panels` are defined; `/repos` is not. Panel manager/list lives in
  `components/dialogs/panel_manager.rs` and `panel_list.rs`.
- `crates/codegg-tui/src/commands/panels.rs` toggles/selects panels and persists
  layout; `app/state/panel_hotkeys.rs` binds `Shift+H/L/J` docking.
- `crates/codegg-tui/src/input.rs`: bare `\\` maps to `OpenProjectPicker` in main
  Normal mode; `Shift+F`/`F` also open the picker (and panel-local `Shift+F` is fork
  inside the repos panel). `[`/`]` are local keys in ChatBrowser, queue, security
  review and editor unimpaired prefixes.
- Existing snapshots/tests live under `crates/codegg-tui/tests/tui_render/` and
  `crates/codegg-tui/src/command_route_tests.rs`.

## 4. Invariants that must not regress

- Temporary panel overrides and focus-view hiding are never written to config or
  persisted panel layout/preferences.
- Restoring an override restores the exact prior slot state, including hidden state
  and prior panel identity.
- Local component/dialog/editor bindings for `[`, `]` and existing project-picker
  bindings take precedence; global toggles apply only in main Normal context.
- Existing `/files`, `/panels`, panel docking and layout persistence behavior stays
  unchanged when the new shortcuts are not used.
- All panel mutations still go through daemon authority; this milestone adds no
  storage, protocol or authority change.

## 5. Scope

### In scope

- Add `SidePanelId::Repos` to the panel catalog, dialog map, render/hosted-panel
  routing and `/panels` selector/list entries.
- Add `/repos` command to the command catalog and TUI command spec/action so it opens
  the Repos panel like `/files`.
- Add `[` and `]` temporary override actions with per-edge snapshots and `\\`
  focus-view toggle with global snapshot; handle interaction when focus view is active.
- Move the bare-`\\` project-picker alias off the key (project picker remains on
  `Shift+F`/`F`, preserving its existing behavior), update keymap docs/tests.
- TUI tests and tui-test receipt for `/panels`, `/repos`, docking, temporary swaps,
  no-panel restoration, focus view restoration and preserved local keys.

### Explicitly out of scope

- New daemon requests/storage or changes to ReposPanel data behavior (RP001/RP003).
- Changing persisted panel layout schema or adding user-configurable shortcuts.
- Global rebinding of `[`/`]` inside editor or local dialogs.
- New project-picker features; only its removed bare-`\\` alias is adjusted.

## 6. Required production changes

### Core/domain

- No core daemon/domain behavior change beyond command catalog registration for
  `/repos` (catalog is shared authority for command names/descriptions/forms).
- Document the temporary override/focus snapshot model in TUI architecture (frontend
  state only).

### Storage and migrations

- None. Persisted panel layout/preferences are neither extended nor written by these
  temporary actions.

### Protocol and DTOs

- None beyond any existing panel state carried locally. Do not add daemon requests for
  UI-only focus/override state.

### Runtime and concurrency

- Add a small snapshot type for a panel slot (panel id + visible state + any layout
  metadata needed to restore) and focus-view state (three edge snapshots + selected
  edge/focus if needed). Every toggle compares/applies atomically in the app update
  path; no async race exists because these are local app-state transitions.
- Define interactions:
  - `[`: if left slot is currently a temporary Repos override, restore the captured
    pre-override left state and clear the override; otherwise snapshot the current left
    slot state and show Repos on the left. If focus view is active, first restore/exit
    focus view or apply the toggle without corrupting the stored focus snapshot
    (choose and test one coherent behavior; document it).
  - `]`: same rule for the right slot and `SidePanelId::Session`, restoring no panel
    when that was the prior state.
  - `\\`: if not in focus view, snapshot all three slots and hide all panels; if in
    focus view, restore all three slots exactly and clear the snapshot. If another
    panel action occurs during focus view, either exit focus view first or update the
    snapshot coherently; test the chosen behavior.
- Ensure `PanelSlot` restore does not clobber unrelated daemon-hosted component state;
  use existing occupy/release semantics or extend them locally without persisting.

### Frontend or operator surface

- `SidePanelId`: add `Repos` variant/label/title/config key/parent/hint and update
  `ALL`, panel list/order, render dispatch and any exhaustive matches. Host the
  RP001 ReposPanel through the same mechanism as Files.
- `DialogType`: add Repos mapping/dock target and open route; `/repos` command
  resolves to the Repos dialog/panel similarly to `/files`.
- `/panels`: include Repos in the selector/list so it can be sent to left/right/bottom
  slots with existing `Shift+H/L/J` behavior.
- `input.rs` / app input routing: add Normal-mode actions for LeftReposToggle,
  RightSessionToggle and FocusViewToggle. Remove bare `\\` from the
  `OpenProjectPicker` map only; keep `Shift+F`/`F` picker behavior and panel-local
  fork key. Do not consume `[`/`]` when a dialog/editor/chat-browser/queue/security
  review or text input owns the key; define the main Normal context precisely.
  Pinned quick-switch symbols from RP001 remain in the same context.
- Render behavior: `\\` hides left/right/bottom panels including hosted components
  while keeping the main transcript/composer visible; second press restores prior
  panels and selected/focused state as closely as the existing panel host allows.
- Add/update key hint/docs tests for the three new global keys.

### Security and authorization

- No authority change. Ensure key actions do not bypass any panel command or spawn
  filesystem/network work.

### Documentation and static guards

- Update `architecture/tui.md`, `docs/tui.md`, and `tui` skill keymap/panel sections;
  document `\\` focus view and project-picker binding migration.
- Update any command catalog/TUI keymap drift guards, keymap snapshot tests,
  `docs/comment-budget.toml` via sanctioned bank if needed, and test portfolio bank.
- Verify `scripts/check_command_catalog_ownership.py`, TUI keymap drift guard and
  command route tests.

## 7. Ordered work packages

### Work package A — Panel identity and commands

Intent: make Repos exist everywhere a panel is listed/bound.

Required changes: `SidePanelId::Repos`, dialog map/dock target, hosted render route,
`/panels` entries, `/repos` catalog + TUI command spec/shell.

Acceptance evidence: unit/route tests show `/repos` opens Repos, `/panels` lists
Repos, dock moves work through existing panel manager, compile exhaustive matches.

### Work package B — Temporary overrides and focus view

Intent: implement exact snapshot/restore for `[`, `]`, `\\`.

Required changes: slot snapshot type, override/focus state in App/panel host, input
actions and routing, behavior for focus interaction and no-panel right slot, project
picker `\\` alias removal while preserving F/Shift+F.

Acceptance evidence: unit tests for left files→repos→files, right none→session→none,
right other→session→other, hide-all→restore-all, persisted layout unchanged, local
`[`/`] `/editor/dialog/picker bindings unchanged, `\` focus view in snapshots.

### Work package C — tui-test proof and docs/closure

Intent: drive the TUI end-to-end and record evidence.

Required changes: live tui-test script/runs for `/panels`, `/repos`, docking and all
three shortcuts; screenshots/cell dumps under workorder-5 receipts; docs/skills and
closure record.

Acceptance evidence: receipt shows state restoration on screen; focused tests,
guards, `scripts/verify.sh quick` green; closure record.

## 8. Failure, cancellation, restart, and contention semantics

- All toggles are synchronous local app-state changes; no async failure path. If a
  referenced panel cannot be shown (hosted component unavailable), restore the
  snapshot and show a bounded message rather than leaving a blank slot.
- Panel override/focus state is not persisted and resets on TUI restart (daemon/panel
  layout remains whatever was persisted by normal panel operations).
- Rapid repeated key presses toggle between exactly two states (override/restored or
  hidden/restored) with no stacking of snapshots; focus view plus an override sequence
  follows the documented coherent rule and is tested.
- Restart during an override simply opens the persisted layout, not the temporary
  Repos/Session override.

## 9. Compatibility and migration

- Additive enum/dialog/command entries; no protocol/storage migration.
- The persisted panel layout keys for existing panels are unchanged; `Repos` gets its
  own config key/config label consistent with existing panel IDs.
- Bare `\\` no longer opens the project picker; `F`/`Shift+F` remain working and docs
  explain the change. Existing local `[`/`] ` bindings are preserved.

## 10. Required tests

### Focused unit tests

- Panel list ordering/selection includes Repos; `/repos` routes to Repos dialog;
  command catalog/TUI command specs agree.
- Snapshot/restore state machine for `[`, `]`, `\\`, including none/other panel
  prior states, repeated presses, focus view interaction, and no persisted layout
  mutation.

### Integration tests

- tui_render/invariant snapshots for `/panels` with Repos and key hints; command route
  tests for `/repos`; input dispatch order tests proving dialog/editor bindings win
  over global `[`/`] `/`\\`.
- Panel docking to left/right/bottom via existing `Shift+H/L/J` with Repos.

### Restart and recovery tests

- Verify persisted layout is unchanged after using overrides/focus view and after
  restart; panel config reload does not contain temporary Repos/Session override.

### Contention and cancellation tests

- Rapid key sequence toggles do not corrupt snapshots; opening a dialog during focus
  view follows the documented rule; swapping edges independently preserves the other
  edge's snapshot.

### Security and negative tests

- No daemon calls are introduced by UI-only toggles; inspector/no-local-fs guards pass;
  `/repos` still respects existing panel authorization/route constraints.

### Migration and compatibility tests

- Existing `/panels` entries and prior panel layout configs still decode; `/files`
  unchanged; project picker via F/Shift+F still opens and Ctrl+\\ behavior tests stay
  correct; local `[`/`] ` tests remain green.

## 11. Required verification commands

```bash
# narrow tests first (use actual family/member names discovered at implementation)
cargo test -p codegg-tui --lib
cargo test -p codegg-tui --test tui_render
cargo test -p codegg-core command_catalog
# static guards
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_tui_files_keymap_drift.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py
# formatting and linting
cargo fmt --all -- --check
git diff --check
# broader suite appropriate to the change (never full)
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/tui.md` and `docs/tui.md`: panel catalog, temporary override/focus
  behavior, key ownership order and project-picker binding.
- `tui` skill keymap/panel facts; command catalog descriptions if `/repos` listed in
  docs/command docs.
- Workorder-5 receipt index; closure record `plans/closure/repos-panel/002-status.md`;
  roadmap/registry statuses.

## 13. Acceptance criteria

1. Repos appears in `/panels` and can be docked with the existing `Shift+H/L/J`
   panel-placement keys just like `/files`.
2. `/repos` opens the Repos panel and behaves like `/files` for placement/opening.
3. `[` toggles the left panel to Repos and a second `[` restores the prior left panel
   (for example files ↔ repos or none ↔ repos).
4. `]` toggles the right panel to Session and a second `]` restores the original
   right-panel state including no panel.
5. `\\` hides all left/right/bottom panels for focus view and a second `\\` brings
   all back exactly; persisted layout config is unchanged by all temporary toggles.
6. Local `[`/`] ` bindings in editor/chat/queue/security review and existing F/Shift+F
   project-picker behavior remain working.
7. tui-test proves the functionality; focused tests and `scripts/verify.sh quick`
   pass; completion is receipted under workorder-5.

## 14. Stop conditions

Stop and report rather than improvise when:

- a panel toggle requires changing persisted panel layout schema or protocol;
- preserving local `[`/`] ` or editor bindings would be impossible without weakening
  a keymap invariant/ADR-0042 ownership;
- the Repos panel host cannot be added without breaking existing panel docking;
- a guard/test failure indicates an unrelated canonical invariant conflict.

## 15. Closure evidence required

- Focused test results and `scripts/verify.sh quick` result; guard results.
- tui-test receipt under `/Users/davidbowman/projects/screenshots/workorder5/receipts/`
  showing `/panels`, `/repos`, docking, each toggle restore and focus view.
- Updated architecture/docs/skills; closure record `plans/closure/repos-panel/002-status.md`
  naming commands actually run and anything not verified.

## 16. Handoff notes

- Keep the slot snapshot implementation in TUI app/panel code, not daemon; do not
  reuse persisted panel layout writes for temporary overrides.
- Existing tests `commands/workspace_dashboard.rs`/input tests assert `Ctrl+\\`
  behavior and project picker aliases; update only the intentional bare-`\\` alias
  test and preserve the rest.
- Coordinate with RP001 command shell if it lands the initial `/repos` route; avoid
  duplicate command catalog entries.
- Never run `scripts/verify.sh full` or push.
