# Daemon Debugger Milestone 001 — DAP Boundary, Adapter Registry, and Debug Sessions

Status: implemented

Repository baseline: `65cc901b9`

Source roadmap:

- `plans/subsystems/daemon-debugger-roadmap.md` §5, DBG001

Long-term requirements:

- `plans/000-long-term-specification.md#4.4-frontends-render-projections`
- `plans/000-long-term-specification.md#24-protocol-and-storage-requirements`
- `plans/000-long-term-specification.md#27-security-requirements`

Applicable ADRs:

- `plans/adrs/ADR-0108-daemon-owned-debug-sessions-and-dap-adapter-boundary.md`
  — **accepted 2026-12-21**, the hard gate for every rule here.
- `plans/adrs/ADR-0108-daemon-owned-debug-sessions-and-dap-adapter-boundary.md`
  Decision §10 defers agent tools, collaborative control, advanced inspection,
  and durable breakpoints; none is implemented here.

Primary class: capability

## 1. Objective

Add the daemon-owned debug boundary: typed protocol DTOs, two capabilities and
two request variants, a compiled adapter registry, a project launch-configuration
reader, a bounded DAP stdio client, and a session manager with breakpoints,
execution control, threads/stack/scopes/variables/evaluate, and a console ring.

## 2. Why this milestone is ready

ADR-0108 is accepted. The seams it extends are closed and stable:
`DaemonRequestFamily::of`, `CoreRequest`/`CoreResponse` exhaustive matches,
`operation_descriptor`, `Capability`, and `daemon_construct.rs`.

## 3. Current implementation evidence

The DBG001 protocol, capability, daemon-family, and adapter/session implementation
is present in the worktree (`crates/codegg-protocol/src/debug.rs`,
`src/core/daemon_debug.rs`, and `src/debug/`). Protocol and capability-policy
checks pass, and the execution-ownership guard passes. The fake-adapter lifecycle
and root/TUI builds remain blocked by unrelated `src/acp.rs` compile errors;
see `plans/closure/daemon-debugger/001-status.md`. No implementation commit
has been created.

## 4. Invariants that must not regress

- I1 one authority; I2 no workspace executable; I3 read is not control;
  I4 one spawn site; I5 honest state (roadmap §2).
- Existing Git/LSP protocol shapes, capability grants, and refusal codes are
  unchanged.
- `CoreRequest` and `CoreResponse` additions are additive serde variants.

## 5. Scope

### In scope

- `crates/codegg-protocol/src/debug.rs` and `pub mod debug;` in the protocol
  crate root.
- `CoreRequest::DebugRead { request: DebugRequestDto }` and
  `CoreRequest::DebugControl { request: DebugRequestDto }`;
  `CoreResponse::Debug { result: DebugResultDto }`.
- `Capability::DebugRead` (`debug.read`) and `Capability::DebugControl`
  (`debug.control`); Viewer+ gets DebugRead, Contributor+ gets DebugControl.
- `DaemonRequestFamily::Debug`; `src/core/daemon_debug.rs`;
  `src/debug/` (adapter registry, launch configuration loader, DAP client,
  session manager).
- `docs/execution-ownership.toml` entry for `src/debug/adapter.rs`.
- Focused tests.

### Explicitly out of scope

- TUI panel, `/debug`, `/panels` and editor integration (DBG002).
- Durable breakpoints, adapter download, agent tools, collaboration transfer,
  and advanced inspection (roadmap §3).

## 6. Required production changes

### Protocol and DTOs

`crates/codegg-protocol/src/debug.rs`:

- Bounds: `MAX_DEBUG_SESSIONS = 8`, `MAX_DEBUG_CONFIGURATIONS = 64`,
  `MAX_DEBUG_THREADS = 256`, `MAX_DEBUG_FRAMES = 128`,
  `MAX_DEBUG_VARIABLES = 512`, `MAX_DEBUG_CONSOLE_LINES = 512`,
  `MAX_DEBUG_CONSOLE_LINE_BYTES = 8192`,
  `MAX_DEBUG_BREAKPOINTS_PER_SOURCE = 256`,
  `MAX_DEBUG_EVALUATE_BYTES = 4096`.
- `DebugRequestDto { project_id, workspace_id: Option<String>, operation: DebugOperationDto }`.
- `DebugOperationDto` (snake_case): `AdapterList`, `ConfigurationList`,
  `SessionList`, `SessionStatus { debug_session_id }`,
  `SessionLaunch { configuration }`, `SessionAttach { configuration }`,
  `SessionStop { debug_session_id }`,
  `SetBreakpoints { debug_session_id: Option<String>, source_path, lines: Vec<u32> }`,
  `BreakpointsGet`, `Control { debug_session_id, action: DebugControlActionDto }`,
  `ThreadsGet { debug_session_id }`, `StackGet { debug_session_id, thread_id }`,
  `ScopesGet { debug_session_id, frame_id }`,
  `VariablesGet { debug_session_id, variables_reference }`,
  `Evaluate { debug_session_id, expression, frame_id: Option<i64>, context: DebugEvaluateContextDto }`,
  `ConsoleInput { debug_session_id, command }`,
  `ConsoleGet { debug_session_id }`.
- `DebugControlActionDto`: `Continue`, `Pause`, `Next`, `StepIn`, `StepOut`.
- `DebugEvaluateContextDto`: `Watch`, `Console`, `Hover`.
- `DebugConfigurationDto { label, adapter, request: DebugLaunchKindDto, program: Option<String>, args: Vec<String> (default), cwd: Option<String>, env: BTreeMap<String, String> (default), stop_on_entry: bool (default), port: Option<u16> }`.
- `DebugLaunchKindDto { Launch, Attach }`.
- `DebugAdapterDto { id, languages, available: bool, detail: Option<String> }`.
- `DebugProblemDto { index, label: Option<String>, message }`.
- `DebugSessionStateDto { Starting, Running, Stopped, Terminated, Failed }`.
- `DebugSessionDto { id, project_id, label, adapter, request, state, stop_reason: Option<String>, thread_id: Option<i64>, frame_id: Option<i64>, source_path: Option<String>, line: Option<u32>, failure: Option<String>, owner: bool }`.
- `DebugBreakpointDto { source_path, line, verified: bool, message: Option<String> }`.
- `DebugThreadDto { id, name, stopped }`.
- `DebugStackFrameDto { id, name, source_path: Option<String>, line, column }`.
- `DebugScopeDto { name, variables_reference, expensive }`.
- `DebugVariableDto { name, value, type_name: Option<String>, variables_reference }`.
- `DebugConsoleLineDto { seq, category, text }`.
- `DebugResultDto`: `Adapters { adapters }`, `Configurations { configurations, problems }`,
  `Sessions { sessions }`, `Session { session }`, `Breakpoints { breakpoints }`,
  `Threads { threads, truncated }`, `Frames { frames, truncated }`,
  `Scopes { scopes }`, `Variables { variables }`,
  `Value { result, type_name, variables_reference }`,
  `Console { lines, truncated }`, `Error { code, message }`.

### Core/domain

`src/debug/adapter.rs`:

- `DebugAdapterDef { id: &'static str, languages: &'static [&'static str], command: &'static str, args: &'static [&'static str] }`.
- `debug_adapter_definitions() -> &'static [DebugAdapterDef]` with
  `lldb-dap` (c, cpp, rust, swift, objective-c), `debugpy` (python),
  `dlv` (go).
- `resolve_adapter(id) -> Option<&'static DebugAdapterDef>`.
- `adapter_availability(def) -> DebugAdapterDto` using bounded executable
  lookup (`resolve_configured_command`-style PATH resolution); unavailable
  reports a bounded detail with no host secrets.
- `spawn_adapter(def, workspace_root) -> Result<DapChild, DebugError>` is the
  single spawn site: argv-only, no shell, `env_clear` plus an explicit minimal
  environment, `current_dir(workspace_root)`, piped stdio.

`src/debug/config.rs`:

- `load_project_configurations(workspace_root) -> ProjectDebugConfig` reads
  `.codegg/debug.json` (bounded file size, e.g. 256 KiB). Missing file →
  empty. Invalid JSON → one problem. Each entry is validated:
  `label` non-empty, `adapter` in the registry, `request` launch/attach,
  `program`/\`cwd\` relative paths without `..`, `env` keys bounded.
  An unknown key that names a command/executable (e.g. `adapterCommand`)
  is refused with a problem. Other malformed entries are reported individually;
  valid entries survive.

`src/debug/dap.rs`:

- `DapClient` over the child's stdin/stdout: writes
  `Content-Length: N\r\n\r\n` + JSON, reads frames with a
  `MAX_DAP_FRAME_BYTES` cap (e.g. 4 MiB), correlates request seq to
  response, and dispatches events to the session manager.
- Each request has a bounded timeout (e.g. 10 s initialize/launch/attach,
  5 s others) and returns a typed `DebugError { code, message }`.

`src/debug/manager.rs`:

- `DebugSessionManager` holds sessions by id (random UUID), breakpoints keyed
  by `(project_id, workspace_id, source_path)`, and a console ring per
  session (bounded by `MAX_DEBUG_CONSOLE_LINES` and line bytes).
- Launch flow: resolve project/workspace root from the durable binding
  (`resolve_project_workspace_root`), validate the configuration, refuse
  beyond `MAX_DEBUG_SESSIONS`, spawn, send `initialize` (adapterID, lines
  start 1, pathFormat), then `launch` or `attach` with a bounded
  configuration body (`program`/\`cwd\` joined to the workspace root;
  `env`; `stopOnEntry`; `port`), apply stored breakpoints through
  `setBreakpoints` (`source.path` is the validated workspace path), send
  `configurationDone` when the adapter supports it; reduce
  `stopped`/`continued`/`terminated`/\`output\` events. Track
  state honestly.
- Read operations answer from session state (threads, top frame, scopes,
  variables by `variablesReference`, console lines).
- `SetBreakpoints` stores the lines for the source and applies them to every
  active session of the same project/workspace; the response carries
  adapter-verified flags.
- `SessionStop` sends `disconnect` (bounded wait), then kills/reaps the
  child; state becomes `Terminated`.
- Ownership: `SessionLaunch`/`SessionAttach` records the calling client id;
  control operations from another client return `DebugResultDto::Error` with
  `debug_session_not_owner`.

### Runtime and concurrency

- Track the child handle with an exit monitor (like `crates/egglsp/src/runtime.rs`);
  an unexpected exit sets `Failed` with a bounded message and releases the slot.
- Never hold a mutex across DAP I/O; per-session async state guarded by a
  short-lived lock, with request ids unique per session.

### Security and authorization

- `operation_descriptor`: `R::DebugRead { .. }` → `"debug_read"`,
  `ScopeKind::DirectProject`, `Some(Capability::DebugRead)`;
  `R::DebugControl { .. }` → `"debug_control"`, `ScopeKind::DirectProject`,
  `Some(Capability::DebugControl)`. Add both to the representative request
  matrix in lockstep.
- In `handle_debug_request`: a `DebugRead` request whose operation is a
  control operation, or a `DebugControl` request whose operation is a read
  operation, returns `DebugResultDto::Error { code: "debug_operation_mismatch", .. }`
  before any side effect.
- Reuse the same project-scoped non-enumerability rule as Git reads: an
  unresolved project/workspace answers a single not-found shape.

### Documentation and static guards

- Add the `src/debug/adapter.rs` entry to `docs/execution-ownership.toml`
  (owner `interactive`) and run `python3 scripts/check_execution_ownership.py`.
- No new guard unless a silent defect remains possible after the tests below.

## 7. Ordered work packages

### Work package A — Protocol and capabilities

Required changes: protocol DTOs and bounds; `CoreRequest`/`CoreResponse`
variants; `Capability` variants, `ALL`, `as_str`, `parse`, role grants;
`DaemonRequestFamily::Debug`; `operation_descriptor` arms and matrix rows;
desktop route arm if exhaustive.

Acceptance evidence: protocol round-trip tests; capability parse/name tests;
policy test that DebugRead requires `debug.read` and DebugControl requires
`debug.control`; family routing test.

### Work package B — Adapter registry and launch configurations

Required changes: `src/debug/adapter.rs`, `src/debug/config.rs`, module root
wiring, ownership manifest entry.

Acceptance evidence: registry ids resolve and unknown ids refuse; availability
reports installed vs missing; config loader tests for valid entries, malformed
entry isolation, executable-key refusal, path escape refusal, absent file.

### Work package C — DAP client and session manager

Required changes: `src/debug/dap.rs`, `src/debug/manager.rs`,
`src/core/daemon_debug.rs`, `CoreDaemon` field and constructor wiring,
daemon dispatch arm.

Acceptance evidence: a fake DAP adapter binary under `src/core/tests/` (no real
adapter required) exercising initialize → launch → setBreakpoints →
configurationDone → stopped event → threads/stack/scopes/variables/evaluate →
continue → terminated; typed errors for unknown session, not-owner control,
capacity, adapter exit, and operation mismatch; breakpoint storage and
application; console line bounds.

## 8. Failure, cancellation, restart, and contention semantics

- An adapter that fails to spawn reports `debug_adapter_unavailable` and stores
  no session.
- A DAP request timeout marks the session `Failed` with a bounded message and
  releases its slot.
- `SessionStop` cancels outstanding waits and always reaps the child.
- Two concurrent launches beyond `MAX_DEBUG_SESSIONS` refuse the second.
- Control from a non-owner client refuses with `debug_session_not_owner`.

## 9. Compatibility and migration

No storage migration. All protocol additions are additive serde variants.

## 10. Required tests

### Focused unit tests

- `cargo test -p codegg-protocol debug` (if protocol has tests in-crate;
  otherwise protocol tests live in the daemon test family).
- `cargo test -p codegg-core debug` for capabilities and policy.
- `cargo test -p codegg --lib daemon_debug` for the fake-adapter lifecycle.

### Integration tests

- `cargo test -p codegg-core command_catalog` unchanged and green.
- One daemon test proving DebugRead can list adapters/configs/sessions without
  spawning, and DebugControl cannot be satisfied by a DebugRead request.

### Security and negative tests

- Project config naming an adapter command is refused.
- A launch configuration with `../` program or cwd is refused.
- Non-owner control is refused.

## 11. Required verification commands

```bash
cargo test -p codegg-core debug
cargo test -p codegg --lib daemon_debug
python3 scripts/check_execution_ownership.py
scripts/verify.sh quick
```

## 12. Acceptance

- Protocol, capability, policy, family, config, registry, and fake-adapter
  session tests pass.
- `scripts/verify.sh quick` is green with no weakened guard.

## Source verification

**2026-12-21** — inspected `crates/codegg-protocol/src/core.rs`,
`crates/codegg-protocol/src/git.rs`, `src/core/daemon_reads.rs`,
`src/core/daemon_git.rs`, `src/core/daemon_family.rs`,
`crates/codegg-core/src/authorization/policy.rs`,
`crates/codegg-core/src/team.rs`, `crates/egglsp/src/launch.rs`, and
`docs/execution-ownership.toml` at baseline `65cc901b9`.

**2026-12-21** — rechecked the current protocol, authorization, daemon debug
handler, adapter/session implementation, ownership manifest, and focused test
results; current blocked validation is recorded in
`plans/closure/daemon-debugger/001-status.md`.
