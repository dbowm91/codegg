# ADR-0108: Daemon-Owned Debug Sessions and the DAP Adapter Boundary

Status: accepted

Date: 2026-12-21

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md#4.4-frontends-render-projections`
- `plans/000-long-term-specification.md#24-protocol-and-storage-requirements`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#27-security-requirements`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`

Affected subsystem roadmaps:

- `plans/subsystems/daemon-debugger-roadmap.md`

## Context

Workorder 8 requires a daemon-owned debugging system and a TUI debug view with
execution controls, variables, watches, call stack and threads, a debug console,
source-editor integration, launch and session management, and an inspection
surface. The reference layout is Zed's debug panel: a Breakpoints pane plus a
session launcher (`New Session`, `Edit debug.json`, `Debugger Docs`,
`Debugger Extensions`), fed by project-local debug tasks.

No debugger exists in the repository at `65cc901b9`: there is no DAP code, no
`/debug` command, no breakpoint state, and no debug request family. The TUI
holds no local process or filesystem authority, so it cannot spawn a debug
adapter or read debuggee state itself. The daemon already owns every comparable
surface: the hosted side-panel host (`SidePanelId::ALL`, `SidePanelHost`),
the canonical command catalog, typed `CoreRequest` families with a single
routing table (`DaemonRequestFamily::of`), capability descriptors
(`crates/codegg-core/src/authorization/policy.rs::operation_descriptor`), and
process ownership recorded in `docs/execution-ownership.toml`.

Debug adapters are external programs that launch the debuggee and speak Debug
Adapter Protocol (DAP) over stdio. Starting one is a process-spawning authority
surface, and a project-local launch file is an input that can request execution.
Both need an explicit recorded decision before any code is written.

## Decision drivers

1. Business logic and adapter processes stay in the daemon; the TUI renders
   daemon-owned snapshots and dispatches typed requests.
2. A project workspace cannot name an executable. A launch configuration names
   an adapter from the daemon's compiled registry and workspace-relative paths
   only.
3. Adapter children use argv-only launching with no shell and are recorded under
   the existing execution-ownership manifest.
4. Read and control are distinct capabilities: reading debug state is not
   permission to start a session, change adapter state, or evaluate code in the
   debuggee.
5. Breakpoints and session membership are daemon-owned so two frontends see one
   truth and a stopped session survives a TUI reconnect.
6. The panel and command join the canonical registries so `/panels`, `/debug`,
   docking, focus, the panel manager, help, and the static guards agree.

## Considered options

### Option A — Frontend-spawned adapters and local debug state

Benefits: no protocol or daemon change. Costs: gives the TUI process-spawn and
filesystem authority it deliberately lacks, makes breakpoints and session state
frontend-private, and duplicates DAP handling per frontend. Rejected.

### Option B — One daemon request family with read and control separated (selected)

The daemon gains a debug service with a compiled adapter registry, a bounded DAP
client, a session manager and in-memory breakpoint state. Read operations and
control operations are separate `CoreRequest` variants asking for distinct
capabilities. Project-local `.codegg/debug.json` declares launch configurations
whose adapter is a registry id. The TUI gains a hosted Debug panel, `/debug`
subcommands, gutter breakpoints, and an execution-line overlay.

Benefits: one authority for every frontend; a workspace cannot introduce an
executable; capability checks are structural; breakpoints survive frontend
reconnect for the daemon's lifetime. Costs: a new protocol family, two new
capabilities, a new recorded process-spawn site, and new panel/command registry
entries.

### Option C — Route debug adapters through the scheduler job service

Benefits: reuses job admission. Costs: a debug session is a long-lived
interactive child with bidirectional stdio, not a finite job; the scheduler's
attempt model and output capture do not fit DAP framing, and a job would have to
stay open for the session's lifetime. Rejected; the interactive-process owner
precedent (LSP, MCP) is the matching contract.

## Decision

Adopt Option B.

1. **Protocol contract.** A new `crates/codegg-protocol/src/debug.rs` defines
   `DebugRequestDto`, `DebugResultDto`, `DebugOperationDto`, and bounded DTOs
   for launch configurations, sessions, threads, stack frames, scopes, variables,
   breakpoints, and console output. `CoreRequest` gains `DebugRead { request }`
   and `DebugControl { request }`; `CoreResponse` gains `Debug { result }`.
   Every collection carries a named maximum. All additions are additive serde
   variants and fields; no existing shape changes.

2. **Capabilities and routing.** `Capability` gains `DebugRead`
   (`debug.read`) and `DebugControl` (`debug.control`), both
   `ScopeKind::DirectProject`. Viewer and above receive `DebugRead`;
   Contributor and above receive `DebugControl`. `DaemonRequestFamily::of`
   gains a `Debug` family owned by `src/core/daemon_debug.rs`. A
   `DebugControl` request that carries a read-only operation is refused as
   incoherent, and a `DebugRead` request can never carry a control operation.

3. **Adapter registry.** `src/debug/adapter.rs::debug_adapter_definitions()`
   returns `&'static [DebugAdapterDef]`. Each definition carries `id`,
   `languages`, `command`, and `args`; v1 ships definitions for
   `lldb-dap`, `debugpy`, and `dlv`. The daemon resolves availability by
   locating the executable and reports a typed `Unavailable` entry when it is
   absent. No download mechanism is added.

4. **Launch configurations.** The daemon reads `.codegg/debug.json` from the
   project's bound workspace root. The file is an array of launch configurations
   with `label`, `adapter`, `request` (`launch` or `attach`), and
   optional `program`, `args`, `cwd`, `env`, `stopOnEntry`, and
   `port`. `adapter` must name a registry id; a configuration that names a
   command, executable, or any unknown adapter is refused with a reported
   problem. `program` and `cwd` are validated as workspace-relative paths.
   A malformed entry is reported without hiding the remaining entries; an absent
   file is an empty list, not an error.

5. **Process ownership.** `src/debug/adapter.rs` is the single debug adapter
   spawn site and is recorded in `docs/execution-ownership.toml` under
   `interactive`. It launches one argv-only child per debug session, with a
   cleared environment plus explicit variables, the validated workspace root as
   its working directory, and no shell. The daemon caps live debug sessions at
   `MAX_DEBUG_SESSIONS` and refuses a launch beyond the cap with a typed
   capacity error.

6. **Session ownership.** A debug session records the authenticated client
   that started it. Control operations from another client are refused with a
   typed not-owner error. Read operations are available to any client holding
   `debug.read` for the project. Observer clients, ownership transfer, and
   control leases are deferred to a later decision; this ADR records ownership
   and refuses takeover.

7. **Breakpoints.** Breakpoints are daemon-owned and in-memory for the
   daemon's lifetime, keyed by project, workspace, and workspace-relative
   source path. Setting a breakpoint stores it and applies it to active
   sessions through DAP `setBreakpoints`. A manual source breakpoint is the
   only kind v1 applies; hit conditions, logpoints, function breakpoints, and
   exception filters are deferred. Durable breakpoints across daemon restart
   are deferred with no storage migration.

8. **DAP client.** `src/debug/dap.rs` owns Content-Length framing over the
   adapter's stdio, request/response correlation, a bounded timeout for each
   request, a bounded console-output ring, and event reduction into session
   state (stopped, continued, terminated, thread/frame invalidation). The
   session performs `initialize`, `launch` or `attach`, applies stored
   breakpoints, and sends `configurationDone` before reporting ready.

9. **TUI surface.** `SidePanelId::Debug` joins `SidePanelId::ALL` and is
   hosted in `DebugDialog`. `/debug` is a canonical catalog command whose
   subcommands cover launch, attach, continue, pause, next, step-in, step-out,
   stop, breakpoints, threads, stack, variables, watch, console, and sessions.
   The editor gutter marks breakpoint lines and the current execution line, and
   a Normal-mode chord toggles a breakpoint on the cursor line. The panel
   layout follows the reference: a Breakpoints section and session launcher
   before a session, then execution controls, threads, call stack, variables,
   watches, and console for the active session.

10. **Deferred scope.** Agent-facing debugger tools, collaborative control
    transfer, memory/register/disassembly/Tokio runtime inspection, and
    execution recording are not implemented by this decision. Any later
    agent-facing tool must pass the canonical tool registry, `ToolBroker`,
    remote classification, and execution ownership; any later control transfer
    requires its own decision.

## Consequences

### Positive

- The TUI becomes a usable debugger client without acquiring process or
  filesystem authority.
- A repository cannot execute an arbitrary binary through `.codegg/debug.json`.
- Capability separation keeps read-only observation distinct from debuggee
  control.
- The Debug panel and command reuse the existing panel host, dialog, editor
  gutter, command catalog, and daemon request seams.

### Negative

- `CoreRequest`, `CoreResponse`, `Capability`, the daemon family map, the
  authorization policy, and the desktop route table each gain exhaustive arms.
- Debug sessions are lost on daemon restart and breakpoints are not durable.
- Only installed adapters can be used; the v1 registry does not download one.

### Neutral or deferred

- Collaborative debugging, agent debug tools, and advanced runtime inspection
  remain deferred with the named authority reasons above.

## Compatibility and migration

All protocol additions are additive serde variants and fields, so older peers
decode existing shapes unchanged. No storage migration is required. No existing
command, panel, or capability changes meaning.

## Security and reliability implications

Adapter commands come only from compiled definitions; project configuration
cannot name an executable. Paths are validated against the bound workspace.
Children are argv-only with no shell. Control requires `debug.control` and
session ownership; read requires `debug.read`. Adapter requests are bounded by
timeouts and output bounds, and an adapter that exits or times out moves the
session to a terminal failed state rather than hanging the panel.

## Verification

Focused protocol, policy, and daemon tests for read/control separation, adapter
registry availability, launch configuration parsing and refusal, workspace path
validation, session launch/stop against a fake DAP adapter process, breakpoint
application, threads/stack/scopes/variables/evaluate mapping, ownership refusal,
and session capacity; TUI unit tests for the Debug panel, `/debug` subcommands,
`/panels` registration, and editor breakpoint/execution-line rendering; a
tui-test receipt driving the panel on the main paths; `scripts/verify.sh quick`
green; static guards for command catalog, frontend actions, execution ownership,
and remote tool classification.

## Acceptance record

Accepted by the repository owner on 2026-12-21 under the workorder 8 directive
after review of the draft against repository baseline `65cc901b9`. Acceptance
authorizes DBG001 through DBG003 only; the deferred scope in Decision §10 is not
authorized.

## Supersession

None.

## Source verification

**2026-12-21** — inspected `crates/codegg-protocol/src/core.rs`,
`crates/codegg-protocol/src/lib.rs`, `crates/codegg-tui/src/panels/mod.rs`,
`crates/codegg-tui/src/panels/hosted.rs`,
`crates/codegg-tui/src/commands/panels.rs`, `crates/codegg-tui/src/command.rs`,
`crates/codegg-core/src/authorization/policy.rs`,
`crates/codegg-core/src/team.rs`, `src/core/daemon_family.rs`,
`src/core/daemon.rs`, `src/core/daemon_reads.rs`, `src/lsp/mod.rs`,
`crates/egglsp/src/launch.rs`, and `docs/execution-ownership.toml` at
baseline `65cc901b9`.
