# Daemon Debugger Milestone 002 — Closure Status

Status: **closed** (2026-12-22)

Source implementation plan:

- `plans/implementation/daemon-debugger/002-tui-debug-panel-and-editor-integration.md`

Source subsystem roadmap:

- `plans/subsystems/daemon-debugger-roadmap.md#5-milestones`

Applicable ADR:

- `plans/adrs/ADR-0108-daemon-owned-debug-sessions-and-dap-adapter-boundary.md` — **accepted 2026-12-21**

Repository baseline reviewed: `65cc901b9` (worktree carries the uncommitted Workorder 8 changes).

Implementation commits or pull requests:

- None — the Workorder 8 changes remain uncommitted in the shared worktree.

## 1. Executive finding

DBG002 is complete. The TUI renders the daemon-owned debugger: a hosted
`Debug` side panel (`SidePanelId::Debug`, label `Debug`, title `DEBUG`,
config key `debug`, manager hint `sessions · breakpoints`, class
`PanelClass::Full`, last in `SidePanelId::ALL`), `/debug` with its 18
catalog forms, `/panels` registration, a pre-session `Breakpoints` section
and launcher (`New Session`, `Edit debug.json`, `Debugger Docs`,
`Debugger Extensions`), an active-session workspace (state header, control
line, `Threads`, `Call Stack`, `Variables`, `Watches`, `Console`), the
editor gutter `●` breakpoint mark and `▶` execution line, and the F9
`EditorPendingEffect::ToggleBreakpoint` gesture. Every rendered value comes
from a daemon `DebugResultDto`; the TUI never spawns an adapter and never
synthesises debuggee state. The panel was driven live in DBG003 at
`/Users/davidbowman/projects/screenshots/workorder8/receipts/dbg-live/`.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Panel host and registry | `crates/codegg-tui/src/panels/mod.rs` `SidePanelId::Debug`; `debug_is_listed_and_selection_materializes_and_docks_its_panel` | pass | `cargo test -p codegg-tui --lib -- panels`: 91 passed. |
| Bounded panel state | `crates/codegg-tui/src/app/state/debug_panel.rs` | pass | `stale_completion_cannot_replace_a_new_project_projection`, `breakpoint_toggle_uses_daemon_cache_and_preserves_other_lines`, `error_retains_the_last_loaded_breakpoint_snapshot`. |
| Dialog sections and key handling | `crates/codegg-tui/src/components/dialogs/debug.rs` `DebugDialog` | pass | `cargo test -p codegg-tui --lib -- debug`: 39 passed; `-- debug_panel`: 21 passed. |
| Daemon request loop, notices, refresh cadence | `crates/codegg-tui/src/commands/debug_panel.rs` (`dispatch_debug`, `refresh`, `apply_loaded`); `app/render.rs::refresh_debug_surfaces` | pass | Reads issue only `DebugRead`, controls only `DebugControl`; periodic `service_refresh` issues `BreakpointsGet`, `SessionList`, `ConfigurationList`, `AdapterList` while a debug surface is open. |
| `/debug` subcommands in the catalog | `crates/codegg-core/src/command_catalog.rs` (`command_id: "debug"`, 18 forms, `catalog_version()` 30); `debug_forms_are_frontend_effects_over_the_expected_paths` | pass | `cargo test -p codegg-core --lib -- debug_forms_are_frontend_effects_over_the_expected_paths the_catalog_version_includes_retry_repos_ssh_git_and_debug`: 2 passed (the plan's `command_catalog` filter matches no test name). |
| Frontend action and route | `crates/codegg-core/src/frontend_action.rs::OpenDebugPanel`; `the_debug_forms_route_to_the_debug_panel_action`; `Dialog::Debug` and `app/modal.rs::open_debug_dialog` | pass | `cargo test -p codegg-tui --lib -- command_route_tests`: 36 passed, 1 failed — see §4. |
| Editor gutter and F9 | `f9_toggles_breakpoints_on_the_cursor_line_through_the_daemon`, `f9_refuses_a_non_workspace_document_with_an_editor_notice` | pass | Toggle reads the daemon breakpoint cache first and sends `SetBreakpoints` with only the toggled line set. |
| Render tests | `crates/codegg-tui/tests/tui_render/tui_debug_panel.inc` (8 tests) | pass | `cargo test -p codegg-tui --test tui_render -- debug`: 8 passed. |
| Failure semantics | `error_retains_the_last_loaded_breakpoint_snapshot`; `terminated_session_notice_survives_later_snapshot_reads`; `late_session_request_completions_cannot_replace_the_termination_notice` | pass | A failed request keeps the previous snapshot with a bounded notice; a terminated session returns to the launcher and says `debug session terminated`. |
| Selected-row legibility | `selected_launcher_and_picker_rows_are_rendered_legibly` | pass | Selected rows use `selection_text` on `selection`; the defect was found in the DBG003 receipt review and fixed. |
| Static guards | `check_command_catalog_ownership.py`, `check_frontend_action_set.py`, `check_command_argument_contract.py`, `check_tui_editor_leaf_authority.py` | pass | All four pass; the stale `"D"` entry was removed from `UNAVAILABLE_SPACE_LEAVES` because `space D` is now the workspace-diagnostics leaf. |
| Docs | `docs/tui.md`, `architecture/tui.md`, `.opencode/skills/tui/SKILL.md`, `architecture/command.md`, `docs/project-vocabulary.toml` | pass | Each names the panel, `/debug` and the F9/gutter marks; the docs carry dated source verification. |
| Live drive | `/Users/davidbowman/projects/screenshots/workorder8/receipts/dbg-live/` | pass | The DBG003 receipt drives the launcher, breakpoints, active session, termination notice, `/panels` and narrow width; 13 text and 13 PNG captures. |
| `scripts/verify.sh quick` | `scripts/verify.sh quick` | pass | 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed on 2026-12-22. |

## 3. Production implementation evidence

- `crates/codegg-tui/src/app/state/debug_panel.rs` holds the bounded view
  state: selected configuration, thread, frame, active session id, console
  scroll, notice, pending request fences and per-session request attribution.
- `crates/codegg-tui/src/commands/debug_panel.rs` issues `CoreRequest::DebugRead`
  and `DebugControl` through the core client and applies completions through
  `DebugPanelState`; the periodic refresh runs while a debug surface is open.
- `crates/codegg-tui/src/components/dialogs/debug.rs` renders the launcher,
  configuration picker and active-session sections and owns the panel keymap
  hint.
- `crates/codegg-tui/src/app/render.rs::refresh_debug_surfaces` adopts the
  app-owned state into every mounted debug surface once per frame.
- `crates/codegg-tui/src/commands/editor.rs` binds F9 in Normal mode; the
  editor gutter renders `●` beside stored breakpoints and `▶` on the
  stopped execution line when the open file matches the daemon's source path.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-tui --lib -- panels
cargo test -p codegg-tui --lib -- command_route_tests
cargo test -p codegg-tui --test tui_render -- debug
cargo test -p codegg-tui --lib -- debug
cargo test -p codegg-tui --lib -- debug_panel
cargo test -p codegg-core --lib -- debug_forms_are_frontend_effects_over_the_expected_paths the_catalog_version_includes_retry_repos_ssh_git_and_debug
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_frontend_action_set.py
python3 scripts/check_command_argument_contract.py
python3 scripts/check_tui_editor_leaf_authority.py
```

### Results

- `panels`: 91 passed.
- `command_route_tests`: 36 passed, 1 failed —
  `the_models_fold_gives_each_form_its_own_kind`, a documented pre-existing
  baseline failure (opening the model dialog has issued the daemon model
  refresh since `2bc0964384`, recorded in
  `plans/closure/tui-contextual-space-and-workspace-files/004-status.md` and
  `plans/closure/sessionless-ide-surface-corrective/005-status.md`). Not caused
  by this milestone; not fixed or weakened here.
- `tui_render -- debug`: 8 passed.
- `debug`: 39 passed; `debug_panel`: 21 passed.
- `codegg-core` catalog tests: 2 passed.
- All four static guards pass; no guard was weakened.

## 5. Invariant review

- **The TUI never spawns an adapter** — the only adapter spawn site is
  `src/debug/adapter.rs::spawn_adapter`, owned by the daemon (DBG001).
- **The TUI never reads debuggee state directly** — every value in the panel
  comes from a `CoreResponse::Debug` result.
- **`SidePanelId::Debug` is hosted** (`is_bespoke` false), appears in
  `SidePanelId::ALL`, and its config key is `debug`.
- **`/debug` is a canonical catalog entry** and the frontend action set stays
  in lockstep (`check_frontend_action_set.py`).
- **No keymap guard is weakened** — F9 is a declared leaf and the keymap hint
  names the verbs the panel dispatches.

## 6. Failure and recovery review

A failed request keeps the previous snapshot and a bounded notice; a
terminated session returns to the launcher with `debug session terminated`
and that notice survives later snapshot reads; a late completion for an
abandoned session cannot replace the notice; no keyboard input in the panel
is forwarded to the composer.

## 7. Migration and compatibility review

No storage migration. The panel, command, dialog and keymap changes are
additive; existing panels, commands and keymaps are unchanged except the new
F9 leaf.

## 8. Security review

The panel issues only the typed debug requests and displays only daemon
answers. No adapter command, no external binary path and no secret is read or
rendered by the TUI.

## 9. Documentation and operations

`docs/tui.md` (Debug panel section and `/debug` row), `architecture/tui.md`
(panel contract), `.opencode/skills/tui/SKILL.md`, `architecture/command.md`
and `docs/project-vocabulary.toml` name the surface; the DBG003 guide
`docs/debug.md` covers the user flow.

## 10. Unresolved findings

None for DBG002 within the ADR-0108 scope. Agent debug tools, collaborative
control, advanced inspection, durable breakpoints, conditional/log/function
breakpoints and exception filters remain out of scope by the plan and the
roadmap.

## 11. Roadmap disposition

DBG002 is closed. DBG001, DBG002 and DBG003 are closed; deferred scope in
roadmap §3 remains deferred.

## 12. Registry updates

`plans/registry.md`, `plans/subsystems/daemon-debugger-roadmap.md` and
`plans/implementation/daemon-debugger/002-tui-debug-panel-and-editor-integration.md`
record DBG002 closed.

## Source verification

**2026-12-22** — inspected `crates/codegg-tui/src/panels/mod.rs`,
`crates/codegg-tui/src/app/state/debug_panel.rs`,
`crates/codegg-tui/src/commands/debug_panel.rs`,
`crates/codegg-tui/src/components/dialogs/debug.rs`,
`crates/codegg-tui/tests/tui_render/tui_debug_panel.inc`,
`crates/codegg-core/src/command_catalog.rs`,
`crates/codegg-core/src/frontend_action.rs`, `crates/codegg-tui/src/app/render.rs`,
`crates/codegg-tui/src/commands/editor.rs`,
`crates/codegg-tui/src/app/modal.rs`, `crates/codegg-tui/src/app/mod.rs` and the
DBG003 receipt at
`/Users/davidbowman/projects/screenshots/workorder8/receipts/dbg-live/` at
head `65cc901b9` with uncommitted Workorder 8 changes; ran the commands in
§4.
