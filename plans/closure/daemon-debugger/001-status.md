# Daemon Debugger Milestone 001 — Closure Status

Status: **closed** (2026-12-21)

Source implementation plan:

- `plans/implementation/daemon-debugger/001-dap-boundary-and-debug-sessions.md`

Source subsystem roadmap:

- `plans/subsystems/daemon-debugger-roadmap.md#5-milestones`

Applicable ADR:

- `plans/adrs/ADR-0108-daemon-owned-debug-sessions-and-dap-adapter-boundary.md` — **accepted 2026-12-21**

Repository baseline reviewed: `65cc901b9` (implementation-plan baseline; the
changes remain uncommitted).

Implementation commits or pull requests:

- None — no commit was requested or created in this scope.

## 1. Executive finding

DBG001 is complete. The daemon owns the debug protocol DTOs, authorization
capabilities, durable-workspace session handler, adapter registry and config
reader, DAP framing/correlation client, bounded session manager, and the one
adapter spawn site. The TUI debug panel is DBG002 and is outside this closure.

Independent verification found one high-severity authorization-resolver gap and
eight lifecycle/test-integrity defects; all were fixed and covered by tests
before closure. Focused results: protocol debug 2 passed, core debug 5 passed,
root `debug::` 18 passed (including the pooled authorization, fake-adapter
lifecycle, timeout, cleanup, capacity and breakpoint tests), root daemon debug
3 passed, core command catalog 15 passed, and root/TUI checks pass. Execution
ownership and comment-budget guards pass.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Typed debug DTOs and additive request/result variants | `crates/codegg-protocol/src/debug.rs`; round-trip tests | pass | `cargo test -p codegg-protocol debug`: 2 passed. |
| Separate `DebugRead`/`DebugControl` capabilities and role grants | `crates/codegg-core/src/authorization/policy.rs`; `crates/codegg-core/src/team.rs` | pass | `cargo test -p codegg-core debug`: 5 passed. |
| Project attribution reaches authorization for team principals | `src/core/daemon.rs::resolve_authorization_project` Debug arms; `src/core/daemon_debug.rs` pooled test | pass | `pooled_debug_authority_allows_viewer_read_and_contributor_control`: Viewer read allowed, Viewer control denied, Contributor control allowed. |
| Durable workspace root resolution; no client path or enumeration; omitted workspace refused | `src/core/daemon_debug.rs`; `src/core/daemon_reads.rs::resolve_workspace_git_root` | pass | `operation_halves_are_structurally_separate`, `mismatched_read_is_refused_before_workspace_resolution`, `omitted_workspace_is_refused_without_project_fallback`: 3 passed. |
| Adapter registry and config reader; project config cannot name an executable | `src/debug/adapter.rs`; `src/debug/config.rs` | pass | Compiled registry only; unknown adapters and executable-bearing keys refused; environment validation wired into the loader. |
| One production adapter spawn site | `src/debug/adapter.rs`; `docs/execution-ownership.toml` | pass | `python3 scripts/check_execution_ownership.py` passed with the interactive entry. |
| Bounded DAP framing, requests, events, console, sessions and breakpoints | `src/debug/dap.rs`; `src/debug/manager.rs` | pass | Named caps; write+flush bounded with the response timeout; frames/headers/events/pending/console/breakpoint-key caps enforced. |
| Process and session lifecycle | `src/debug/manager.rs` | pass | Fake-adapter lifecycle, capacity, cleanup on exit, stop/reap bounds, adapter exit/timeout/oversize-response tests pass. |
| Breakpoint and inspection results are truthful | `src/debug/manager.rs`; `crates/codegg-protocol/src/debug.rs` | pass | Scope/variable truncation reported; multi-session verification merges disagreement; `StackGet` does not mutate owner state. |
| Root and TUI compile | `cargo check -p codegg --lib`; `cargo check -p codegg-tui` | pass | Current source compiles; no debug-specific errors. |
| Comment-budget guard remains green | `python3 scripts/check_comment_budget.py` | pass | No generated manifest was edited. |
| Independent verification findings resolved | Verifier report; fix pass; `cargo test -p codegg --lib debug::` | pass | All nine findings fixed (authorization arm, write timeout, session/breakpoint cleanup, production-path tests, truncation, bounded stop waits, dead helpers removed, read-only stack, merged breakpoint verification). |
| No deferred-scope overreach | `src/debug/` | pass | No agent tools, collaborative leases, durable breakpoints, advanced runtime inspection or adapter download. |

## 3. Production implementation evidence

- **Protocol and authorization:** `crates/codegg-protocol/src/debug.rs` defines the
  session/configuration/breakpoint/inspection DTOs with named bounds and
  `crates/codegg-protocol/src/core.rs` adds the additive request/result
  variants. `crates/codegg-core/src/authorization/policy.rs` declares the direct
  project read/control descriptors and `team.rs` grants them by role.
- **Daemon routing:** `src/core/daemon_debug.rs` rejects operation-half
  mismatches before workspace resolution, requires a workspace identity, and
  resolves only the durable project/workspace root. `src/core/daemon.rs`
  attributes both halves to the request project in
  `resolve_authorization_project` so pooled/team authorization works.
- **Adapter and DAP:** `src/debug/adapter.rs` is the one spawn site, launching
  only compiled adapter definitions with argv, a cleared environment plus PATH,
  the workspace root as cwd and piped stdio; `src/debug/config.rs` reads
  `.codegg/debug.json` without allowing an executable override;
  `src/debug/dap.rs` frames and correlates requests and events with bounded
  headers, bodies, pending requests and timeouts, including a bounded write so a
  blocked adapter cannot hold the stdin lock.
- **Session manager:** `src/debug/manager.rs` owns in-memory sessions and
  breakpoints, bounds sessions, requests, events, console output and breakpoint
  keys, removes terminated sessions, applies breakpoints to active sessions,
  merges verification across sessions, and reports scope/variable truncation.
- **No TUI or deferred scope:** the panel and `/debug` are DBG002; no agent
  tool, lease transfer, persistent breakpoint, memory/register/disassembly
  inspection or adapter download is included.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-protocol debug
cargo test -p codegg-core debug
cargo test -p codegg-core command_catalog
cargo test -p codegg --lib daemon_debug
cargo test -p codegg --lib debug::
cargo test -p codegg --lib debug::manager::tests
cargo check -p codegg --lib
cargo check -p codegg-tui
python3 scripts/check_execution_ownership.py
python3 scripts/check_comment_budget.py
rustfmt --edition 2021 --check src/debug/adapter.rs src/debug/config.rs src/debug/dap.rs src/debug/manager.rs
```

### Results

- Protocol debug: 2 passed.
- Core debug: 5 passed.
- Core command catalog: 15 passed.
- Root daemon debug: 3 passed.
- Root `debug::`: 18 passed, including the fake-adapter lifecycle, pooled
  authority, DAP blocked-write timeout, capacity/reap, cleanup, truncation,
  breakpoint disagreement, adapter failure and stop-bound tests.
- Root library and TUI checks: passed (one unused `process_id` field warning in
  `src/debug/manager.rs` remains, with no behavioral effect).
- Execution-ownership, comment-budget and scoped formatting checks: passed.
- `scripts/verify.sh quick` ran on the final tree after DBG002 and DBG003: 151
  guards passed, 0 failed, and `cargo check --workspace --locked` passed; `full`
  was not run.

## 5. Invariant review

- **I1 one authority:** adapter spawn and session state live in daemon-owned
  `src/debug/`; the TUI never spawns an adapter.
- **I2 no workspace executable:** project configurations select registry ids only;
  path/config validation stays in the daemon.
- **I3 read is not control:** protocol variants, policy descriptors, role grants
  and operation-half refusal are separate; `StackGet` no longer mutates owner
  state.
- **I4 one spawn site:** `src/debug/adapter.rs` is recorded as interactive in
  `docs/execution-ownership.toml` and the guard passes.
- **I5 honest state:** session state reflects daemon results, terminated sessions
  are removed, unsupported or refused operations return typed errors, and
  truncation is reported.

## 6. Failure and recovery review

Session admission is bounded and slots are released after stop or exit. A blocked
adapter write times out without retaining the stdin lock. Unexpected exit moves
the session to a failed state and removes it from the session map after the
monitor exits; `SessionStop` bounds its disconnect and exit waits. A DAP
oversize frame, timeout or error fails pending requests with typed results and
never fabricates state. No durable state or restart migration is introduced.

## 7. Migration and compatibility review

No storage migration is required. Debug protocol DTOs and request variants are
additive; existing request/response shapes are unchanged. An unknown adapter or
configuration key is refused with a typed error. No schema version changes.

## 8. Security review

Authorization is structurally separated by capability and direct project scope,
and team principals now resolve the request project through the daemon's existing
authorization resolver. Workspace roots are resolved by durable bindings, never
client paths, and omitted workspace identity is refused. Adapter launch is
argv-only from compiled definitions; workspace paths are canonicalized inside the
root, and project configs cannot name an executable. Breakpoints, console output
and responses are bounded.

## 9. Documentation and operations

`docs/execution-ownership.toml` records the interactive adapter spawn site.
User and architecture documentation, the debug skill and live receipt are DBG002
and DBG003 scope and are not part of this closure.

## 10. Unresolved findings

None for DBG001. The parent-visible limitations are the deferred roadmap scope
(agent tools, collaborative debugging, advanced runtime inspection, durable
breakpoints, adapter download) and DBG002/DBG003 work.

## 11. Roadmap disposition

DBG001–DBG003 closed (`plans/closure/daemon-debugger/001-status.md`–
`003-status.md`).

## 12. Registry updates

`plans/registry.md` records DBG001–DBG003 closed.

## Source verification

**2026-12-21** — inspected `crates/codegg-protocol/src/debug.rs`,
`crates/codegg-protocol/src/core.rs`, `src/core/daemon_debug.rs`,
`src/core/daemon.rs`, `src/debug/adapter.rs`, `src/debug/config.rs`,
`src/debug/dap.rs`, `src/debug/manager.rs`,
`crates/codegg-core/src/authorization/policy.rs`,
`crates/codegg-core/src/team.rs`, and `docs/execution-ownership.toml`;
ran the commands above at baseline `65cc901b9` with uncommitted changes.
