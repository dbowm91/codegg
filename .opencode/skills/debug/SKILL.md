---
name: debug
description: Change CodeGG's daemon-owned debug sessions, DAP adapter boundary, and TUI Debug panel safely
version: 1.0.0
tags: [debug, dap, daemon, tui]
---

# Debug sessions and the Debug panel

The human debugging surface is daemon-owned: the TUI renders daemon answers and
never spawns an adapter or reads debuggee state. Read
`architecture/debug.md` before changing any part of it — it owns the
invariants I1–I6 and the request/result map.

## Where the code lives

- Protocol: `crates/codegg-protocol/src/{debug.rs,core.rs}` (`DebugRequestDto`,
  `DebugOperationDto::is_control`, `DebugResultDto`, `MAX_DEBUG_*`, request/response
  variants); authority: `crates/codegg-core/src/{authorization/policy.rs,team.rs}`
  (`operation_descriptor`, `Capability::DebugRead/DebugControl`).
- Daemon: `src/core/{daemon_debug.rs,daemon_family.rs,daemon.rs}`
  (`handle_debug_request`, `DaemonRequestFamily::Debug`,
  `resolve_authorization_project`).
- Session: `src/debug/{manager.rs,adapter.rs,config.rs,dap.rs}`
  (`DebugSessionManager`, `spawn_adapter`, `load_project_configurations`, `DapClient`).
- UI/host: `crates/codegg-tui/src/{app/state/debug_panel.rs,commands/debug_panel.rs,components/dialogs/debug.rs}`
  (`DebugPanelState`, `DebugDialog`); F9/gutter via
  `EditorPendingEffect::ToggleBreakpoint`; catalog/host in
  `crates/codegg-core/src/{command_catalog.rs,frontend_action.rs}`
  (`debug`, `FrontendAction::OpenDebugPanel`, `SidePanelId::Debug`).

## Rules that prevent defects

- **One spawn site.** `spawn_adapter` is the only debug adapter spawn and is
  recorded interactive in `docs/execution-ownership.toml`; pass argv from the
  compiled `ADAPTERS` table, the workspace root as cwd, and `.env_clear()`
  plus `PATH`. Never add a second spawn or let a configuration name a command.
- **Read is not control.** `is_control` chooses the request variant and the
  capability; `handle_debug_request` refuses a mismatched half with
  `debug_operation_mismatch` before workspace resolution, and a read must
  never start a process or evaluate code. Add a new operation to both the
  protocol and the descriptor together.
- **Workspace authority is durable.** `workspace_id` is required; a missing one
  is `debug_workspace_not_found` — never fall back to the request project.
  Resolve the root through the workspace binding, never a client path.
- **Bounds are named.** New collections reuse the `MAX_DEBUG_*` constants; a
  truncated read reports `truncated: true` rather than silently shortening.
- **Honest state.** Termination or adapter failure moves the session to a
  terminal state with a reason; an unknown session answers
  `debug_session_not_found`. `stack` and `scopes` must not mutate the
  session's owner selection.
- **Panel notice semantics.** `DebugPanelState::apply_loaded` clears `notice`
  only on a live `Session` success, a successful `SetBreakpoints`, a watch
  `Evaluate` or a `Console` result — never on every snapshot, or the
  termination notice vanishes. `abandon_session` drops pending operations of an
  ended session, and a late `debug_session_not_found` for a non-active session
  is ignored.
- **Breakpoint publication is per-source transactional.** `set_breakpoints`
  snapshots, applies without the cache lock across DAP waits, then commits or
  restores on failure. A source-scoped lock prevents stale rollback over a
  newer request.
- **Launcher copy describes the panel, not app-wide session availability.**
- **Selected rows use the selection pair.** In `DebugDialog` selected launcher,
  picker and active rows use `selection_text` on `selection`; `accent_text`
  without `bg(primary)` renders dark-on-dark.
- **Additive only.** A new form goes in the catalog descriptor, the frontend
  action set and the TUI dispatch in the same change; no keymap leaf is
  weakened.

## Add a compiled adapter

Append `DebugAdapterDef` to `ADAPTERS` in `src/debug/adapter.rs` (id,
languages, executable, argv). `resolve_configured_command` checks `PATH`;
operators install binaries. No downloads/config commands. Update `docs/debug.md`
and the registry-count test.

## Failure modes to expect

Errors: `debug_adapter_unavailable` (missing/spawn),
`debug_operation_mismatch` (read/control), `debug_workspace_not_found`
(workspace), and `debug_session_not_found` (session). Config errors use
`DebugProblemDto`; malformed files yield one problem and no configurations.
Panel failures retain the snapshot with a bounded notice; termination returns
to the launcher with its reason.

## Live proof

The named-fake-adapter visual check is recorded in `/Users/davidbowman/projects/screenshots/workorder8/receipts/dbg-live/review.md`. Focused coverage is in the core debug manager and TUI dialog/render tests.

## Source verification

**2026-12-22** — checked `src/debug/manager.rs` (`set_breakpoints`, `breakpoint_apply_lock`, `restore_breakpoints`), `src/core/tests/fake_dap_adapter.py` (`setBreakpoints`), `crates/codegg-tui/src/components/dialogs/debug.rs` (`launcher_lines`), and `architecture/debug.md`.
