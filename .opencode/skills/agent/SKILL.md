---
name: agent
description: Agent loop orchestration, tool dispatch, compaction, routing, delegated runs in codegg
version: 1.0.0
tags:
  - agent
  - loop
  - orchestration
  - runs
---

# Agent Loop Guide

Operational guide for changing `src/agent/`. The full contract lives in
`architecture/agent.md`; this skill covers the ownership boundaries and
invariants that are easy to violate.

## Ownership Map

| Layer | Location | Role |
|-------|----------|------|
| Turn entry | `src/agent/loop.rs`, `turn_runtime.rs`, `coordinator.rs` | `AgentLoop::run`/`run_inner`, `DefaultTurnRuntime.run_turn(TurnRunInput)`, `AgentLoopServices` + typed `TurnLifecycle` phases |
| Request prep | `src/agent/request_preparation.rs`, `tool_surface.rs`, `prompt.rs` | Per-turn policy, `ResolvedToolSurface` (immutable tool authority), `PromptCompiler` (sole system-prompt assembly) |
| Provider turn | `src/agent/provider_turn.rs`, `processor.rs`, `semantic_router.rs`, `router.rs` | `ProviderTurnAdapter` retry/stream normalization, `EventProcessor`, bounded `virtual:<name>` selector, `ModelRouter` |
| Tool dispatch | `src/agent/tool_batch.rs`, `tool_inspect.rs` | Typed permission/MCP/broker batch boundary; pure tool-call inspection (paths, bash/test/git/MCP, timeouts, model-flag gating) |
| Compaction | `src/context/compaction.rs` (owner), `src/agent/compaction.rs` (compat re-export), `context_runtime.rs`, `context_frame.rs` | Canonical `ContextTracker`/budget engine; turn-lifecycle `compact_if_needed`; post-compaction `ContextFrame` snapshot |
| Delegated runs | `src/agent/worker.rs`, `run_control.rs`, `run_integration.rs`, `convergence.rs` | `SubAgentPool`/`SubAgentSpawner`, run control (owner/ancestor lineage, `wait` bounded long-poll), convergence tracking |
| Assets | `src/agent/asset_snapshot*.rs`, `asset_context.rs`, `asset_refresh.rs`, `instructions.rs`, `bootstrap.rs`, `definition.rs`, `registry.rs`, `file_agents.rs` | Immutable `ProjectAssetSnapshot`, explicit `AssetContext`, single-flight `AssetRefreshCoordinator`, bounded repository-init drafts, instruction fragments, agent resolution |
| Built-ins | `assets/agents/*.toml` + `assets/prompts/` → `src/agent/builtins/generated.rs` | Generated built-in agents; never edit `generated.rs` directly. Derive the current set from the scripts/generate_builtin_agents.py rather than pinning a count here. |

## Hard Rules

Repository initialization drafts are deterministic, read-only project evidence.
The `/init` TUI owns preview and explicit approval, while the daemon owns the
fixed-path AGENTS.md publication and subsequent project-scoped refresh. Never
make the analyzer write files, run discovered commands, or read global personal
instructions into the candidate. See `architecture/agent.md`.

1. **`ToolBroker` is the only production tool-call boundary.** Never call
   executors directly from the loop; heavy work goes
   `JobSubmissionService` → `JobScheduler`.
   A top-level model session gets its trusted scratch prompt block from the
   canonical `SessionId`; tool/process authorization is resolved from broker
   context and never inferred from prompt text or a supplied path.
   Durable delegated runs use a private `AgentRunId` root. Shared roots are
   granted only by their direct owner through an opaque `ScratchId` stored in
   the accepted run snapshot; the worker revalidates grants before exposing
   `CODEGG_SHARED_SCRATCH_<ALIAS>`. Keep standard temporary variables private.
   A structured write rejected under a known host temp root can return an
   advisory path under private scratch; preserve the original path and all
   explicit permission decisions. Reads and shell commands are not redirected.
   Terminal run-private scratch is reclaimed after the child returns; a
   soft-deleted session's tree is reclaimed after all durable runs and jobs
   are terminal. Restore prevents cleanup, and startup resumes it.
2. **Never edit `src/agent/builtins/generated.rs`.** Edit
   `assets/agents/*.toml` or `assets/prompts/` then run
   `python3 scripts/generate_builtin_agents.py` (`--check` in CI).
3. **Compaction owner is `src/context/compaction.rs`.** `agent::compaction`
   is a compat re-export; `eggcontext` is the tokenizer primitive only.
4. **Semantic routing never migrates connections.** A `virtual:<name>` route
   resolves to a concrete model compatible with the already-selected
   per-turn provider connection. Concrete models bypass it. `sticky` /
   `affinity_ttl_s` are shared policy fields only; Codegg keeps no local
   affinity cache. Selector failure uses the compatible default route;
   caller cancellation propagates.
5. **Turns carry immutable `Arc<ExecutionContext>`.** Never use
   `std::env::current_dir()` in workspace-bound turn code; thread the
   context (guard: `scripts/check_daemon_cwd_usage.py`).
6. **`PermissionRegistry`/`QuestionRegistry` are sync.** Register the
   responder BEFORE publishing the Pending event.
7. **Run control remains the only sibling control authority.** The legacy
   the team inbox is removed; the `task` tool's board/claim/release/
   handoff-request actions expose bounded same-group coordination facts and
   advisory intent only. They cannot message, cancel, interrupt, or reassign
   another run. Read-only `status`/bounded `wait` on a root child are owned by
   the originating session across turns; a delegated caller must be that run's
   direct parent. Mutating controls remain turn-scoped for root runs. Derive
   the action set from `src/tool/task.rs`.
8. **Peer hints stay untrusted and push-only.** Deliver only allowlisted,
   bounded host observations at provider boundaries; recheck after provider
   completion and refuse a returned tool batch when new peer facts or a gap
   must be reviewed first. Never promote peer text or raw tool output to
   system/developer instructions, and never wake an idle session. On a gap,
   direct the model to re-read the canonical board. This does not serialize
   filesystem writers.
9. **Every progress-recovery incident keys on the whole `action_key()`**, and
   ladder state belongs to one incident (`src/agent/progress_recovery.rs`).
   Two tool-name-only arms got this wrong and each killed ordinary turns:
   `ShortCycle` fired on the same tool with *different* arguments, and
   `EquivalentError` fired on the same tool with the same error class — so a
   model bisecting a build failure stalled for work it never repeated. A
   successful read-only call the turn has never made is `NewEvidence`; a
   successful mutating or process-class call is **not** progress on its own,
   because `state_changed` needs a drained file-change bus event. A
   `ProgressSignal` variant with no producer is a claim, not a hook.

10. **Agent trust is enforced at one boundary, never in a frontend.**
   `agent_execution_refusal` (`src/core/daemon_projects.rs`) is consulted by
   `CoreDaemon::handle_turns_request`'s `TurnSubmit` arm after the runtime binds
   its canonical root and before any turn state is claimed. Only `allowed` and
   `InheritedFromAllowedRepository` permit a run; a second check elsewhere is a
   bypass waiting to diverge, and a frontend check would miss the scheduler and
   every other client. See `architecture/workspace.md`.

11. **Remote execution never falls back to local.** A remote-workspace turn
   resolves `RemoteExecutionBinding::resolve` at admission
   (`src/core/daemon_turns.rs`) and refuses before turn state advances when the
   host/workspace cannot attach or the binding mismatches. `SessionRuntime`
   carries the remote `WorkspaceTarget` with an empty local `workspace_root`;
   the turn's registry is converted with `RemoteExecutionBinding::remote_registry`.
   `SubAgentRequest.remote_execution` propagates the binding to children;
   `src/agent/worker.rs` refuses a remote child with a local `workspace_root`
   and refuses specialized agents, constructing local tool templates only from
   a private coordinator scratch root before converting to remote proxies.
   Specialized agents on a remote turn (`remote_agent_unsupported`) and remote
   new-worktree/branch launches (`remote_worktree_r006_dependency`) are typed
   refusals. The cancel receiver is installed unconditionally so wall-clock or
   non-durable turn cancellation reaches remote proxy invocations. See
   `architecture/remote-workspace.md`.

## Prompt-cache request layout

`PromptCompiler::compile` returns a `CompiledPrompt`; its
`prompt_cache_layout` splits only contiguous stable-prefix blocks.
`DefaultTurnRuntime::run_turn` uses adapter mode and model-profile placement,
keeping legacy assembly when either disallows splitting. A permitted suffix is
placed once; this does not activate context packing or change prompt precedence.

## Progressive tool disclosure

`AgentLoop::build_tool_definitions` merges policy-filtered MCP definitions with
native definitions before `apply_tool_exposure_filter`, then resolves one
`ResolvedToolSurface` per provider request. `tool_definition_surface_token`
and `refresh_tool_definitions_for_request` rebuild the request tool list only
when activation state, permission version, plan mode, MCP inventory,
model/agent, LSP flag, or deferral settings change. On providers without native
`defer_loading`, only immediate plus session-activated tools are sent;
`ToolSearchSession` (`src/tool/tool_search.rs`) records activation only on an
exact `name` + `detail=schema` lookup and prunes revoked names on the next
`replace_surface`. Never add durable activation or bypass
`ResolvedToolSurface`.

## Orientation Facts

- **A turn is one `AgentLoop` instance.** `DefaultTurnRuntime::run_turn`
  builds a fresh loop per turn (`src/agent/turn_runtime.rs` (`run_turn`), via
  `crate::agent::agent_loop_factory::build_agent_loop` at
  `src/agent/agent_loop_factory.rs` (`build_agent_loop`)), so
  per-loop state — `AgentLoopState`, `ContextCacheStats`, `context_ledger`,
  `ExecutionLimits` — is per-turn and never spans turns.
- **Turn phases are typed and in-memory only.** `TurnPhase` (`src/agent/coordinator.rs`) has six variants — `Admission`,
  `ContextPreparation`, `ProviderInvocation`, `ToolExecution`, `Recovery`,
  `Completion`. `TurnLifecycle` is a sequencing aid; durable state belongs to
  run-control/RunStore/scheduler.
- **Provider retry is bounded before visible output.** The loop runs at most
  `bounds.retry_attempts` (default `DEFAULT_PROVIDER_RETRY_ATTEMPTS = 3`,
  `crates/codegg-config/src/schema.rs`) narrowed by the UUID-scoped attempt
  chain's remaining attempts (`src/agent/provider_turn.rs`
  `stream_with_retry_inner`); backoff is full jitter in `[0, cap]` with a 1s
  base and 30s cap (`BASE_RETRY_DELAY`, `MAX_RETRY_DELAY`). After a
  `TextDelta`/`ReasoningDelta`/`ToolCallStarted` the turn aborts rather than
  replaying, so an abandoned tool-call start never executes.
- **Group ops are bounded.** `MAX_GROUP_MEMBERS = 16` and
  `MAX_GROUP_WAIT_MS = 30_000`
  (`crates/codegg-core/src/agent_run_group.rs`); `wait`/`wait_group`
  clamp `timeout_ms` to 30,000 and a timeout means *still running*.

## Static Guards

```bash
python3 scripts/generate_builtin_agents.py --check  # agent asset staleness + schema
python3 scripts/check_daemon_cwd_usage.py           # no current_dir in daemon turn code
python3 scripts/check_scheduler_bypass.py           # heavy work via JobSubmissionService
```

`check_daemon_cwd_usage.py` guards `src/core/**` plus the specific turn-code
files `src/agent/turn_runtime.rs` and `src/agent/worker.rs` (not all of
`src/agent/`), with tool `default()` constructors allowlisted.

## Testing

```bash
cargo test -p codegg agent::
cargo test --test agent_loop -- agent_convergence
cargo test --test agent_loop -- agent_loop_harness
cargo test --test tool_programs -- tool_program_scenarios  # programmatic tool path through the loop
```

The root package's integration tests are **families** — one cargo executable
per subject area, under `tests/<family>/`. `cargo test --test <member>` names
no target, selects zero tests, and still exits 0. The correct form is
`cargo test --test <family> -- <member>`.

## See Also

- `architecture/agent.md` — authoritative contract
- `.opencode/skills/context/SKILL.md` — packer observation, tool-palette policy, volatile-tail
- `.opencode/skills/jobs/SKILL.md` + `.opencode/skills/scheduler/SKILL.md` — durable runs and admission
- `.opencode/skills/core/SKILL.md` — turn submission transport

## Source verification

Verified 2026-12-24 against `src/agent/prompt.rs::CompiledPrompt::prompt_cache_layout`, `src/agent/turn_runtime.rs::assemble_prompt_cache_request`, `src/agent/request_preparation.rs::{build_tool_definitions,refresh_tool_definitions_for_request,tool_definition_surface_token}`, `src/agent/loop.rs::AgentLoop::run_inner`, and `src/tool/tool_search.rs::{ToolSearchSession,ToolSearchTool,activate_exact}`.
