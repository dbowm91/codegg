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

- Protocol: `crates/codegg-protocol/src/debug.rs` (`DebugRequestDto`,
  `DebugOperationDto::is_control`, `DebugResultDto`, `MAX_DEBUG_*` caps);
  variants in `CoreRequest::DebugRead` / `DebugControl` and `CoreResponse::Debug`
  in `crates/codegg-protocol/src/core.rs`.
- Authority: `operation_descriptor` Debug arms in
  `crates/codegg-core/src/authorization/policy.rs` and `Capability::DebugRead` /
  `Capability::DebugControl` in `crates/codegg-core/src/team.rs`.
- Daemon: `handle_debug_request` in `src/core/daemon_debug.rs`; family
  `DaemonRequestFamily::Debug` in `src/core/daemon_family.rs`; project
  attribution in `src/core/daemon.rs` (`resolve_authorization_project`).
- Session owner: `DebugSessionManager` in `src/debug/manager.rs`; adapter
  registry and spawn in `src/debug/adapter.rs`; configuration reader
  `load_project_configurations` in `src/debug/config.rs`; DAP framing
  `DapClient` in `src/debug/dap.rs`.
- TUI: `DebugPanelState` in `crates/codegg-tui/src/app/state/debug_panel.rs`,
  requests/refresh in `crates/codegg-tui/src/commands/debug_panel.rs`,
  `DebugDialog` in `crates/codegg-tui/src/components/dialogs/debug.rs`,
  F9 and gutter marks from `EditorPendingEffect::ToggleBreakpoint`.
- Catalog and panel host: the `debug` descriptor in
  `crates/codegg-core/src/command_catalog.rs`, `FrontendAction::OpenDebugPanel`
  in `crates/codegg-core/src/frontend_action.rs`, `SidePanelId::Debug`.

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
- **Selected rows use the selection pair.** In `DebugDialog` selected launcher,
  picker and active rows use `selection_text` on `selection`; `accent_text`
  without `bg(primary)` renders dark-on-dark.
- **Additive only.** A new form goes in the catalog descriptor, the frontend
  action set and the TUI dispatch in the same change; no keymap leaf is
  weakened.

## Add a compiled adapter

Append a `DebugAdapterDef` to `ADAPTERS` in `src/debug/adapter.rs` with a
stable id, its languages, the executable name and argv. Availability is
`resolve_configured_command` on `PATH`; the operator installs the binary.
There is no download and no config-supplied command. Extend
`docs/debug.md`'s adapter table and the registry test that counts the table.

## Failure modes to expect

- `debug_adapter_unavailable` — executable missing or spawn failed.
- `debug_operation_mismatch` — read/control half mismatch.
- `debug_workspace_not_found` — omitted or unknown workspace.
- `debug_session_not_found` — stopped, terminated or unknown session.
- A configuration problem is a `DebugProblemDto` beside the valid entries; a
  malformed file reports one problem and no configurations.
- A failed request in the panel keeps the last snapshot and shows a bounded
  notice; a terminated session returns to the launcher with its reason.

## Live proof

The receipt at `/Users/davidbowman/projects/screenshots/workorder8/receipts/dbg-live/`
drives the panel with a named fake adapter; its `review.md` records the visual
check. Verify focused tests with
`cargo test -p codegg-tui --lib -- debug_panel`,
`cargo test -p codegg-tui --test tui_render -- debug`,
`cargo test -p codegg --lib -- debug::`, and
`cargo test -p codegg --lib -- daemon_debug`.

## Source verification

**2026-12-22** — verified paths and symbols above against `crates/codegg-protocol/src/debug.rs`, `crates/codegg-core/src/authorization/policy.rs`, `crates/codegg-core/src/team.rs`, `src/core/daemon_debug.rs`, `src/debug/`, and `crates/codegg-tui/src/app/state/debug_panel.rs` at head `65cc901b9` with uncommitted Workorder 8 changes.
