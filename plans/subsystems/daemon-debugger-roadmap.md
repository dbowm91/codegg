# Daemon-Owned Debugger and TUI Debug Panel Roadmap

Status: **closed 2026-12-22** — ADR-0108 accepted 2026-12-21; DBG001–DBG003
closed.

Repository baseline: `65cc901b9`.

Long-term references:

- `plans/000-long-term-specification.md#4.4-frontends-render-projections`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#27-security-requirements`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`

Related ADRs:

- `plans/adrs/ADR-0108-daemon-owned-debug-sessions-and-dap-adapter-boundary.md`
  — **accepted 2026-12-21**, the gate for every milestone here.
- `plans/adrs/ADR-0107-daemon-owned-human-git-panel-and-editable-split-diff.md`
  — the immediate precedent for a daemon-owned human panel with a hosted
  `SidePanelId`, `/git`, `/panels`, and a process-using daemon route.
- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md`
  — the interactive-child process precedent.
- `plans/adrs/ADR-0001-programmatic-tool-execution-authority.md` — untouched;
  no model-facing debug tool is added here.

## 1. Purpose and ownership boundary

This line gives CodeGG a human debugging surface: a daemon-owned debug session
manager speaking DAP to a named adapter, a hosted TUI Debug panel, breakpoint
gutter marks, and an execution line in the source editor.

It owns: the debug protocol DTOs; the compiled debug adapter registry; the
`.codegg/debug.json` launch-configuration contract; the daemon debug session
manager and DAP framing client; in-memory breakpoints; the `Debug` hosted
panel; `/debug`; the editor breakpoint/execution-line presentation; and the
live receipt and documentation.

It does not own: the TUI's process or filesystem authority (none is added); the
scheduler or job model (a debug session is an interactive child, like an LSP
server); the commit/panel host, command catalog, or capability registry beyond
the additive entries it needs; agent-facing debug tools; collaborative control
leases; or runtime inspection of memory, registers, disassembly, or Tokio state.

## 2. Work classification

### Invariants

- **I1 — one authority.** Adapter processes, session state, and breakpoints live
  only in the daemon. The TUI never spawns an adapter and never reads debuggee
  state directly.
- **I2 — no workspace executable.** A launch configuration names an adapter id
  from the compiled registry and workspace-relative paths only. It cannot name a
  command, executable, or arbitrary environment value that replaces the adapter.
- **I3 — read is not control.** A `DebugRead` request never starts a process,
  changes adapter state, or evaluates code; `DebugControl` is required for all of
  those, and the daemon refuses an operation outside the request's half.
- **I4 — one spawn site.** `src/debug/adapter.rs` is the only debug adapter
  spawn site and is recorded in `docs/execution-ownership.toml`.
- **I5 — honest state.** A session with no confirmed stop shows no thread,
  frame, or source line; an adapter that fails or exits moves the session to a
  terminal state with a recorded reason.
- **I6 — canonical registration.** `SidePanelId::Debug` is in
  `SidePanelId::ALL`, `/debug` is in the canonical command catalog with its
  subcommands, and the command/action-set/catalog guards stay green.

### Capabilities

- **C1** — launch a named adapter against a project launch configuration and
  control execution (continue, pause, next, step-in, step-out, stop).
- **C2** — read threads, call stack, scopes, variables, and evaluate watches and
  console expressions while stopped.
- **C3** — set, clear, and list manual source breakpoints from the panel or the
  editor gutter and apply them to active sessions.
- **C4** — browse adapters and launch configurations, and report missing adapter
  binaries and malformed configuration entries.

### Infrastructure

- **N1** — `crates/codegg-protocol/src/debug.rs` DTOs and bounds.
- **N2** — `DebugRead` / `DebugControl` requests, `Debug` response, `Debug`
  daemon family, and `DebugRead` / `DebugControl` capabilities.
- **N3** — `src/debug/` adapter registry, launch-configuration loader, DAP
  framing client, and session manager.
- **N4** — `Debug` hosted side panel, editor gutter marks, and `/debug`.
- **N5** — live tui-test receipt and visual review.

### Polish

- **P1** — a documented `.codegg/debug.json` example and `codegg doctor`
  adapter availability report.
- **P2** — panel messages that name the adapter, the failed request, and the
  reason rather than a generic failure.

## 3. Non-goals and deferred scope

- **No agent-facing debug tool.** A model-facing `debug` tool would need its own
  plan over `ToolBroker`, remote classification, execution budgets, and
  evidence capture; it is deferred.
- **No collaborative debugging.** Observer clients and control-lease transfer are
  deferred; v1 records session ownership and refuses takeover.
- **No advanced runtime inspection.** Memory, registers, disassembly, Tokio
  runtime inspection, and execution recording are deferred.
- **No durable breakpoints.** Breakpoints are in-memory for the daemon lifetime;
  no storage migration.
- **No adapter download.** The operator installs the adapter; an absent binary is
  reported as unavailable.
- **No new debug UI beyond the main paths.** Conditional breakpoints, logpoints,
  function breakpoints, and exception filters are deferred.

## 4. Current state

At `65cc901b9` there is no DAP code, no `/debug` command, no
`SidePanelId::Debug`, and no debug request family. The reusable seams are the
panel host (`SidePanelHost`, `materialize_hosted_panel`), the command catalog
(`BuiltinSlashAction`, `/panels`), the daemon family map
(`DaemonRequestFamily::of`), the authorization descriptors
(`operation_descriptor`), and the interactive process ownership precedent
(`crates/egglsp/src/launch.rs`).

## 5. Milestones

| Milestone | Status | Plan |
|---|---|---|
| DBG001 — DAP boundary, adapter registry, and daemon debug sessions | closed | `plans/implementation/daemon-debugger/001-dap-boundary-and-debug-sessions.md` |
| DBG002 — TUI debug workspace, editor integration, `/debug` and `/panels` | closed 2026-12-22 (`plans/closure/daemon-debugger/002-status.md`) | `plans/implementation/daemon-debugger/002-tui-debug-panel-and-editor-integration.md` |
| DBG003 — Live receipt, visual review, documentation and skill | closed 2026-12-22 (`plans/closure/daemon-debugger/003-status.md`) | `plans/implementation/daemon-debugger/003-live-receipt-and-documentation.md` |

DBG001–DBG003 are closed (`plans/closure/daemon-debugger/001-status.md`–`003-status.md`).

## 6. Completion definition

DBG001–DBG003 are implemented, each with its acceptance evidence and a closure
record under `plans/closure/daemon-debugger/`. The Debug panel is driven on the
main paths by a tui-test receipt and reviewed visually from captured frames.

## Source verification

**2026-12-21** — inspected `crates/codegg-protocol/src/core.rs`,
`crates/codegg-tui/src/panels/mod.rs`, `crates/codegg-tui/src/commands/panels.rs`,
`crates/codegg-tui/src/command.rs`, `src/core/daemon_family.rs`,
`crates/codegg-core/src/authorization/policy.rs`,
`crates/codegg-core/src/team.rs`, `src/lsp/mod.rs`,
`crates/egglsp/src/launch.rs`, and `docs/execution-ownership.toml` at
baseline `65cc901b9`.

**2026-12-21** — rechecked DBG001 implementation, focused protocol/policy tests,
execution ownership, and current root/TUI build blockers recorded in
`plans/closure/daemon-debugger/001-status.md`.

**2026-12-22** — inspected `plans/closure/daemon-debugger/001-status.md`–`003-status.md`,
the receipt at `/Users/davidbowman/projects/screenshots/workorder8/receipts/dbg-live/`,
`plans/registry.md`, and the DBG001–DBG003 implementation plans at head
`65cc901b9` with uncommitted Workorder 8 changes; ran `scripts/verify.sh quick`
(151 guards passed, 0 failed).
