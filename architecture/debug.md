# Debug (daemon-owned DAP sessions and the TUI Debug panel)

CodeGG gives a human debugging surface: the daemon runs a DAP session against a compiled debug adapter, and the terminal UI renders what the daemon reports. The contract is fixed by
`plans/adrs/ADR-0108-daemon-owned-debug-sessions-and-dap-adapter-boundary.md`.

Read with: [protocol.md](protocol.md), [authorization.md](authorization.md), [tui.md](tui.md), [command.md](command.md), [execution-ownership.md](execution-ownership.md).

## Layout

| Surface | Path | Owner |
|---|---|---|
| Protocol DTOs and caps | `crates/codegg-protocol/src/debug.rs` | `codegg-protocol` |
| Request/result variants | `CoreRequest::DebugRead`, `CoreRequest::DebugControl`, `CoreResponse::Debug` in `crates/codegg-protocol/src/core.rs` | `codegg-protocol` |
| Capabilities and grants | `Capability::DebugRead`, `Capability::DebugControl` in `crates/codegg-core/src/team.rs`; `operation_descriptor` Debug arms in `crates/codegg-core/src/authorization/policy.rs` | `codegg-core` |
| Daemon route | `handle_debug_request` in `src/core/daemon_debug.rs`; family map `DaemonRequestFamily::Debug` in `src/core/daemon_family.rs` | daemon |
| Adapter registry and one spawn site | `debug_adapter_definitions`, `resolve_adapter`, `adapter_availability`, `spawn_adapter` in `src/debug/adapter.rs` | daemon |
| Launch configurations | `load_project_configurations`, `parse_entry` in `src/debug/config.rs` | daemon |
| DAP framing client | `DapClient` in `src/debug/dap.rs` | daemon |
| Session manager | `DebugSessionManager`, `DebugSessionManager::handle_operation` in `src/debug/manager.rs` | daemon |
| Panel state | `DebugPanelState` in `crates/codegg-tui/src/app/state/debug_panel.rs` | TUI |
| Panel requests and refresh | `crates/codegg-tui/src/commands/debug_panel.rs` | TUI |
| Panel rendering and keys | `DebugDialog` in `crates/codegg-tui/src/components/dialogs/debug.rs` | TUI |
| Editor marks and F9 | `EditorPendingEffect::ToggleBreakpoint` in `crates/codegg-tui/src/editor_effect.rs` | TUI |

## Protocol variants

`DebugRequestDto` carries `project_id`, an optional `workspace_id`, and one
`DebugOperationDto`. `DebugOperationDto::is_control` splits the halves:

- **Read** (`DebugRead`, capability `debug.read`): `AdapterList`, `ConfigurationList`,
  `SessionList`, `SessionStatus`, `BreakpointsGet`, `ThreadsGet`, `StackGet`,
  `ScopesGet`, `VariablesGet`, `ConsoleGet`.
- **Control** (`DebugControl`, capability `debug.control`): `SessionLaunch`,
  `SessionAttach`, `SessionStop`, `SetBreakpoints`, `Control` (continue, pause,
  next, step-in, step-out), `Evaluate`, `ConsoleInput`.

`DebugResultDto` has one typed variant per read (`Adapters`, `Configurations`,
`Sessions`, `Session`, `Breakpoints`, `Threads`, `Frames`, `Scopes`,
`Variables`, `Value`, `Console`) plus `Error { code, message }`. Truncating
results carry `truncated: true`.

Named bounds in `crates/codegg-protocol/src/debug.rs`: `MAX_DEBUG_SESSIONS` 8,
`MAX_DEBUG_CONFIGURATIONS` 64, `MAX_DEBUG_THREADS` 256, `MAX_DEBUG_FRAMES` 128,
`MAX_DEBUG_SCOPES` 128, `MAX_DEBUG_VARIABLES` 512, `MAX_DEBUG_CONSOLE_LINES` 512,
`MAX_DEBUG_CONSOLE_LINE_BYTES` 8192, `MAX_DEBUG_BREAKPOINTS_PER_SOURCE` 256,
`MAX_DEBUG_EVALUATE_BYTES` 4096.

## Daemon route and workspace authority

`handle_debug_request` in `src/core/daemon_debug.rs`:

1. refuses an operation whose `is_control` half does not match the request
   variant with `debug_operation_mismatch` before any workspace lookup;
2. requires `workspace_id` and refuses a missing one with
   `debug_workspace_not_found` — there is no fallback to the request project;
3. resolves the workspace's durable git root through the same
   `resolve_workspace_git_root` path other workspace-bound reads use;
4. delegates to `DebugSessionManager::handle_operation`.

`resolve_authorization_project` in `src/core/daemon.rs` attributes both
`DebugRead` and `DebugControl` to the request's project so team principals are
checked against the project's own grants. Role grants live in
`crates/codegg-core/src/team.rs`: `Capability::DebugRead` (`debug.read`) and
`Capability::DebugControl` (`debug.control`) are separate.

## Adapter registry and process ownership

`src/debug/adapter.rs` holds the compiled `ADAPTERS` table (`lldb-dap`,
`debugpy`, `dlv`) and is the **only** production debug adapter spawn site,
recorded as `interactive` in `docs/execution-ownership.toml` under
`check_execution_ownership.py`.

`spawn_adapter` resolves the executable through `resolve_configured_command`
(absolute path or one PATH component), launches argv-only with
`current_dir(workspace_root)`, `.env_clear()` plus `PATH`, piped stdio and
null stderr. An absent adapter returns `debug_adapter_unavailable`.
`adapter_availability` reports each adapter's languages, availability and the
detail `adapter executable is not available`.

## Launch configurations

`load_project_configurations` in `src/debug/config.rs` reads
`<workspace_root>/.codegg/debug.json` after canonicalizing both and checking
the file stays inside the root. `parse_entry` allows only `label`, `adapter`,
`request`, `program`, `args`, `cwd`, `env`, `stopOnEntry`, `port`, refuses
any key containing `command` or `executable`, requires `adapter` in the compiled
registry, requires `program` workspace-relative for `launch`, and validates
`env` and size limits. Problems are returned as `DebugProblemDto` entries; a
valid entry beside a bad one still loads.

## DAP client and session manager

`DapClient` in `src/debug/dap.rs` frames and correlates DAP with bounded
headers, bodies and pending requests, a write timeout so a blocked adapter cannot
hold the stdin lock, and a response timeout. `bounded_message` truncates a
message to its cap.

`DebugSessionManager` in `src/debug/manager.rs` owns every session and every
breakpoint:

- `handle_operation` is the one entry; it admits at most
  `MAX_DEBUG_SESSIONS` concurrent sessions and releases a slot after stop or
  exit; a per-session controller lock refuses a second controller;
- `launch` / `launch_with_definition` own the `initialize` → `launch`/`attach`
  DAP sequence and record the adapter's `initialized`/stopped events;
- `stop` bounds the disconnect and exit waits, sets
  `stop_reason Some("stopped")`, and the process monitor removes the entry on
  exit (marking `Failed` only if not already `Terminated`);
- `set_breakpoints` validates the source path against the workspace, bounds
  lines per source, stores the in-memory line set and applies it to active
  sessions; `apply_breakpoints` merges adapter verification and
  `get_breakpoints` aggregates across sessions, reporting disagreement;
- `threads`/`stack`/`scopes`/`variables`/`evaluate`/`console` read the
  session's cached DAP state; `stack` does not mutate owner selection;
- `ConsoleBuffer` bounds console lines and each line's bytes.

Breakpoints are in-memory for the daemon's lifetime — no storage migration, no
persistence. A terminated session answers later requests with
`debug_session_not_found`.

## TUI contract

`DebugPanelState` in `crates/codegg-tui/src/app/state/debug_panel.rs` holds
the launcher, session, configuration and breakpoint snapshots, the selected
row, the active session id, watch and console state, and one bounded `notice`.
It has no process or filesystem authority: every value comes from a
`CoreResponse::Debug` result.

- `service_refresh` ticks about every 1000 ms while a Debug surface is open and
  issues only the read operations (`BreakpointsGet`, `SessionList`,
  `ConfigurationList`, `AdapterList`); `Refresh` coalesces while a request is
  pending; a response is applied only when its scope and generation still match.
- A failed request keeps the previous snapshot and sets a bounded notice naming
  the error code. It never clears the active session.
- A `SessionList` result with a terminated session sets the `debug session
  terminated` notice (or the failure text) and clears the active session; a
  non-terminal `Session` result sets the active session and clears the notice.
- A stopped session chains `ThreadsGet` → `StackGet` → `ScopesGet` →
  `VariablesGet` for the default thread and frame.
- `abandon_session` drops pending operations for a session that ended, and a
  `debug_session_not_found` error for a non-active session is ignored, so a
  late result cannot replace the termination notice or re-activate a stale
  session.
- `DebugDialog` renders the launcher, picker and active-session views and owns
  their keys; selected rows use `selection_text` on `selection`.
- The editor draws `●` breakpoints and the `▶` execution line from this panel
  state; `F9` in Normal mode sends `SetBreakpoints` after loading the daemon
  list when the cache is stale.

## Command catalog

`/debug` is a canonical `CommandKind::FrontendEffect` entry in
`crates/codegg-core/src/command_catalog.rs` with 18 forms (bare, `launch`,
`attach`, `sessions`, `continue`, `pause`, `next`, `step-in`, `step-out`,
`stop`, `breakpoints`, `threads`, `stack`, `variables`, `watch`, `console`,
`adapters`, `configs`) and a matching `FrontendAction::OpenDebugPanel`
(`crates/codegg-core/src/frontend_action.rs`). `SidePanelId::Debug` is in
`SidePanelId::ALL`, hosted, label `Debug`, title `DEBUG`, config key `debug`.

## Invariants

- **I1 — one authority.** Adapter processes, sessions and breakpoints exist only
  in the daemon (`src/debug/`, `src/core/daemon_debug.rs`). The TUI never
  spawns an adapter and never reads debuggee state; `DebugPanelState` is
  populated only from `CoreResponse::Debug`.
- **I2 — no workspace executable.** A configuration selects a compiled adapter
  id and workspace-relative paths only; `parse_entry` refuses keys containing
  `command` or `executable`, unknown adapters and escaping paths.
- **I3 — read is not control.** `DebugOperationDto::is_control` selects the
  request variant and capability (`debug.read` / `debug.control`);
  `handle_debug_request` refuses a mismatched half with
  `debug_operation_mismatch` before workspace resolution, and reads never
  start a process or evaluate code.
- **I4 — one spawn site.** `spawn_adapter` in `src/debug/adapter.rs` is the
  only adapter spawn site and is recorded in `docs/execution-ownership.toml`;
  `scripts/check_execution_ownership.py` enforces it.
- **I5 — honest state.** A session shows threads, frames or a source line only
  from DAP results; termination or adapter failure moves it to a terminal state
  with a reason; truncated results report `truncated`; an unknown session
  returns `debug_session_not_found`.
- **I6 — canonical registration.** `SidePanelId::Debug` is in
  `SidePanelId::ALL`, `/debug` is in `crates/codegg-core/src/command_catalog.rs`
  with its forms, and the command-catalog, frontend-action and leaf-authority
  guards stay green.

## Deferred scope

No model-facing debug tool (would need its own plan over `ToolBroker`), no
collaborative debugging or control-lease transfer, no memory/register/
disassembly/runtime inspection, no durable breakpoints, no adapter download, no
conditional/log/function breakpoints or exception filters. See
`plans/subsystems/daemon-debugger-roadmap.md`.

## Source verification

**2026-12-22** — verified against `crates/codegg-protocol/src/debug.rs`
(`DebugRequestDto`, `DebugOperationDto::is_control`, `DebugResultDto` and the
`MAX_DEBUG_*` constants), `crates/codegg-core/src/team.rs`
(`Capability::DebugRead`, `Capability::DebugControl`),
`crates/codegg-core/src/authorization/policy.rs` (`operation_descriptor`),
`crates/codegg-core/src/command_catalog.rs` (`command_id: "debug"`),
`src/core/daemon_debug.rs` (`handle_debug_request`),
`src/core/daemon_family.rs` (`DaemonRequestFamily::Debug`),
`src/debug/adapter.rs` (`spawn_adapter`, `debug_adapter_definitions`),
`src/debug/config.rs` (`load_project_configurations`, `parse_entry`),
`src/debug/dap.rs` (`DapClient`), `src/debug/manager.rs`
(`DebugSessionManager`), `crates/codegg-tui/src/app/state/debug_panel.rs`
(`DebugPanelState`, `abandon_session`), `crates/codegg-tui/src/commands/debug_panel.rs`,
`crates/codegg-tui/src/components/dialogs/debug.rs` (`DebugDialog`),
`crates/codegg-tui/src/editor_effect.rs`
(`EditorPendingEffect::ToggleBreakpoint`), and `docs/execution-ownership.toml`
at head `65cc901b9` with uncommitted Workorder 8 changes.
