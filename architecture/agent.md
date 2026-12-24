# Agent Module Architecture

## Purpose

The `agent` module (`src/agent/`) is Codegg's core orchestration engine. It
manages the execution cycle between LLM providers and tools, handling
streaming, tool dispatch, permissions, context compaction, background
subagents, model routing, and specialized runtimes (research, security
review). It also owns agent resolution, prompt compilation, and runtime
asset management.

## Where It Lives

| File | Role |
|------|------|
| `src/agent/mod.rs` | Module declaration/re-export/composition surface; legacy `resolve_agents()` CLI boundary |
| `src/agent/definition.rs` | `Agent` (19 fields), `AgentMode`, `AgentRuntimeKind` (6 variants), model aliases, execution profiles, config-layer resolution |
| `src/agent/file_agents.rs` | Global/project agent-file loading (markdown/TOML), overlay flags, permission specs, lookup helpers |
| `src/agent/loop.rs` | `AgentLoop` — struct definition, turn identity, live controls, constructors, and high-level `run`/`run_inner` sequencing |
| `src/agent/tool_inspect.rs` | Pure tool-call inspection/classification (paths, bash/test/git/MCP), timeouts, model-flag gating |
| `src/agent/loop_output.rs` | Bounded `AgentLoopTerminalOutput` collector and local-path redaction |
| `src/agent/request_preparation.rs` | Per-turn request preparation: policy, routing, research hints, context frames, tool definitions |
| `src/agent/semantic_router.rs` | Bounded selector execution and exact virtual-model route resolution |
| `src/agent/turn_completion.rs` | Terminal publication, goal accounting/continuation, limit checks, run-boundary journaling, session transcript persistence |
| `src/agent/transcript.rs` | Pure turn→transcript projection (`build_turn_transcript`): prompt, assistant text/reasoning, tool calls with outputs |
| `src/agent/transcript_capture.rs` | In-execution capture of a durable delegated run's recorded conversation |
| `src/agent/habit_observation.rs` | Host-owned habit observation adapter (allowlisted structural metadata only) |
| `src/agent/snapshot_capture.rs` | Snapshot capture, file-change draining, security-review trigger dispatch |
| `src/agent/follow_up.rs` | Notification injection and non-blocking follow-up drain |
| `src/agent/coordinator.rs` | `AgentLoopServices` construction boundary and typed `TurnLifecycle` phases |
| `src/agent/context_runtime.rs` | Turn-lifecycle compaction (`compact_if_needed`) and pack-observation phase (context-owned) |
| `src/agent/tool_batch.rs` | Typed permission/MCP/broker batch boundary for tool calls |
| `src/context/policy.rs` | `ContextPolicyRuntimeState` — ephemeral context-policy backoff |
| `src/agent/provider_turn.rs` | `ProviderTurnAdapter` — attempt-safe provider retry and stream normalization |
| `src/agent/processor.rs` | `EventProcessor` — accumulates `ChatEvent` stream into messages |
| `src/context/compaction.rs` | Canonical `ContextTracker`, budget policy, compaction engine, typed results |
| `src/agent/compaction.rs` | Compatibility re-export for the canonical context compaction owner |
| `src/agent/worker.rs` | `SubAgentPool`, `SubAgentSpawner`, `SubAgentReport`, descendant admission |
| `src/agent/router.rs` | `ModelRouter` — automatic model selection by task complexity |
| `src/agent/policy.rs` | `ExecutionPolicy`, `ToolExposureMode`, profile-aware defaults |
| `src/agent/tool_surface.rs` | `ResolvedToolSurface` — immutable, deterministic tool authority |
| `src/agent/context_frame.rs` | `ContextFrame`, `ContextLedgerState` — post-compaction context snapshot |
| `src/agent/registry.rs` | `AgentRegistry` — source-provenance-tracked agent resolution |
| `src/agent/asset_context.rs` | `AssetContext` — explicit workspace/project identity |
| `src/agent/asset_snapshot.rs` | `ProjectAssetSnapshot` — immutable runtime asset view |
| `src/agent/asset_snapshot_builder.rs` | `ProjectAssetSnapshotBuilder` |
| `src/agent/asset_refresh.rs` | `AssetRefreshCoordinator` — single-flight publication per scope |
| `src/agent/instructions.rs` | `ProjectInstructionResolver` — bounded instruction fragments |
| `src/agent/bootstrap.rs` | Read-only bounded repository evidence and deterministic `AGENTS.md` draft proposals; never writes or executes discovered commands |
| `src/agent/prompt.rs` | `PromptCompiler` — sole production system-prompt assembly |
| `src/agent/turn_runtime.rs` | `TurnRunInput`, `DefaultTurnRuntime` — daemon turn submission |
| `src/agent/specialized_runtime.rs` | Host-owned finalization for security-review and research runtimes |
| `src/agent/progress_recovery.rs` | `AutonomyState`, `RecoveryController` — bounded structured recovery |
| `src/agent/mention.rs` | `@mention` parsing and agent filtering |
| `src/agent/run_control.rs` | Daemon bridge for the durable run-control mailbox and live-turn map |
| `src/agent/job_notification_recovery.rs` | M003 job-notice delivery dispositions (`notify_only` / `resume_owner` / `suppress`) |
| `src/agent/convergence.rs` | Application-owned convergence coordinator over `ConvergenceStore` + `TaskTool` |
| `src/agent/agent_loop_factory.rs` | Typed `AgentLoopBuildInput` → `AgentLoop` construction (daemon callers) |
| `src/agent/builtins/generated.rs` | Auto-generated built-in agent definitions (do not edit) |

## How It Works

### Execution Lifecycle

```
TurnSubmit (daemon) — agent trust: allowed or inherited, else a typed refusal
  → DefaultTurnRuntime builds TurnRunInput
    → AgentLoop constructed per turn
      → PromptCompiler::compile() assembles system prompt
      → ResolvedToolSurface built (native plan/model filtered)
      → ExecutionPolicy derived from ResolvedModelProfile
    → AgentLoop::run()
      Admission → ContextPreparation
      Main loop (repeated per bounded turn):
        ContextPreparation
          → ProviderInvocation (ProviderTurnAdapter)
          → ToolExecution (ToolBatchExecutor, when calls exist)
          → Recovery (AutonomyState / RecoveryController)
        → Completion when the provider has no further calls, gated by the
          WorkPlan arbiter (`src/work_plan_arbiter.rs`): actionable work
          injects one bounded continuation prompt and continues within the
          existing turn/tool/time/token limits; `InFlight` polls the live
          handle; other assessments end the turn without marking complete
      Completion: WorkPlan turn-end close (ordinary plans only, host-passed
        and budget-intact), projection, goal accounting, follow-ups,
        goal continuation, SessionEnd hooks
```

The trust gate is that first step and has no second home: `agent_execution_refusal`
(`src/core/daemon_projects.rs`) reads the launch directory's grant inside the
`TurnSubmit` arm, before a loop exists, so a refused directory never starts an
agent run. `architecture/workspace.md`, "Agent trust is a directory grant".

### Remote workspace execution (R005)

A session bound to a remote workspace carries `WorkspaceTarget` on its
`SessionRuntime` with an empty local `workspace_root`. At turn admission
`src/core/daemon_turns.rs` resolves `RemoteExecutionBinding::resolve` through
the host supervisor and refuses an unregistered or unattached workspace
(`remote_workspace_attach_*`), a host/root mismatch or a malformed binding
(`remote_execution_binding_invalid`) before turn state advances. The turn's
`ExecutionContext` carries the remote target and its tool registry is
converted by `RemoteExecutionBinding::remote_registry`: coordinator-only tools
stay local, per-target and must-refuse tools become typed refusals, and
forwarded tools execute on the node (see `architecture/remote-workspace.md`).
Model, permission, approval, audit, session storage and job ownership remain
on the coordinator. Specialized agents are refused with
`remote_agent_unsupported`, and a new remote worktree/branch launch is refused
with `remote_worktree_r006_dependency` because remote Git/worktrees are R006;
a session starts at the remote root.

`SubAgentRequest.remote_execution` propagates the binding to delegated
children. `src/agent/worker.rs` refuses a remote child that also carries a
local `workspace_root` and refuses specialized agents; it builds a private
coordinator template scratch root only to construct local tool templates, then
converts the registry to remote proxies and applies the remote path policy.
Turn cancellation reaches remote proxy invocations through the unconditionally
installed cancel receiver.

### Semantic model routing

An optional `virtual:<name>` model is resolved by `SemanticRouter` after agent
configuration and before concrete provider invocation. Codegg translates its
`model_routers` config into the shared `eggpool-model-routing` compiler, then
executes the bounded selector through the normal `Provider` abstraction.
Selector output is accepted only when it is an exact compiled route ID;
invalid output, selector failure, or timeout uses the configured default.
Caller cancellation propagates without starting default work. Concrete models
and explicit concrete agent overrides bypass semantic routing.

The execution boundary has two independent decisions:

```text
Codegg selected provider connection / per-turn provider object
    |
    +-- semantic policy chooses one compatible concrete model
    |
    +-- request runs through the already-selected connection
            |
            +-- EggPool connection: EggPool selects the upstream
                account/provider behind its endpoint
```

`apply_semantic_routing` validates the resolved `provider/model` reference
against the existing turn provider and applies only the model suffix. It never
looks up or clones a route-provider as a replacement, and no target failure
re-enters semantic selection after concrete dispatch begins. Direct
cross-provider routes fail closed before dispatch; an EggPool connection is
the intentional aggregation exception. This protects the durable
`ProviderConnectionId`, revision, credential, and lifecycle decision. Selector
prompts and raw session identifiers are not persisted or logged; the bounded
EggPool `/models` probe remains provider discovery, not semantic routing.

Codegg retains `sticky` and `affinity_ttl_s` in the shared policy and
fingerprint, but does not implement EggPool's process-owned async affinity
cache. Codegg evaluates the selector per virtual-model turn, so those fields
do not provide Codegg-side route pinning or provider failover.

`TurnLifecycle` is an in-memory sequencing aid only. Durable run identity,
completion, recovery, and scheduler admission remain owned by the run-control,
RunStore, and scheduler services; the lifecycle enum never becomes a second
durable state machine.

### Coordinator/service ownership (M004)

`AgentLoop` owns only the current agent/turn counters, workspace and run
identity, cancellation/steering/question channels, bounded context ledger,
and transient habit observation. `AgentLoopServices` owns the handles needed
to invoke canonical services and is initialized once by the compatibility
constructor (daemon callers use the typed factory).

| Phase or concern | Canonical owner | Coordinator responsibility |
|---|---|---|
| Context preparation, compaction, cache policy | `crate::context` and `context_runtime` adapters | Sequence preparation and apply typed context plans |
| Provider invocation and retry | `ProviderTurnAdapter` / provider implementation | Supply the request and consume normalized events |
| Tool authorization and execution | `ToolBroker`, `ToolRegistry`, `ToolBatchExecutor` | Order the batch and route outcomes |
| Progress and recovery | `RecoveryController` / convergence services | Feed bounded observations and apply typed recovery decisions |
| Runs, checkpoints, goals, artifacts | RunStore/run-control, checkpoint, goal, artifact services | Trigger persistence at lifecycle boundaries |
| Projection and completion | context projection, event bus, lifecycle hooks | Publish final bounded events and terminal output |

No coordinator field reconstructs context-token policy, subprocess lifecycle,
Git safety/provenance, provider transport, tool authorization, scheduler
admission, or durable completion authority.

The turn's watch-based cancel channel is mirrored to a `CancellationToken`
threaded through `ToolExecutionContext` and the broker. On cancellation, the
broker gives the active tool a bounded cleanup window instead of dropping its
future immediately. Managed process owners then terminate and reap the child;
foreground scheduler-backed test calls request cancellation for their exact
job and wait for its terminal state. Explicit background jobs keep their
durable lifetime beyond the submitting turn.

### Bounded advisor consultation (advisor M001)

`advisor` is the loop's third one-shot helper call, alongside the bounded
provider reviewer (`src/permission/reviewer.rs`) and title runtime
(`src/agent/title.rs`). `advisor_tool_available` in
`src/agent/request_preparation.rs` advertises it only after `[advisor].model`
resolves through the configured `ProviderRegistry`; `advisor_batch_context`
projects the provider-visible messages and pins `original_user_prompt`. The
refusing `AdvisorTool` stub is registered only by the owning session's
`src/tool/factory.rs`; child registries do not register it.

`execute_tool_calls_impl` in `src/agent/tool_batch.rs` intercepts the call
before generic registry dispatch. The turn-scoped `AdvisorBatchContext`
enforces one in-flight consultation and no per-turn count (ADR-0070): a run is bounded by the
turn's `ExecutionLimits`, the per-call deadline and that one-in-flight guard, and a consultation
whose advice changed is progress rather than a repeat.
`crate::advisor::build_request` uses the resolved second model and its own
reasoning selections, with `tools: None`; the advisor has no tool, permission,
scheduler, writer, or configuration authority. `run_advisor_consultation`
races the provider future against turn cancellation, a new operator message,
and the deadline; timeout, cancellation, provider failure, empty output, and
malformed output return explicit tool results without retrying or failing the
main turn. Streaming output is bounded and a truncation note is appended when
the cap is reached.

`AdvisorConfig` in `crates/codegg-config/src/schema.rs` defaults the deadline
to 300,000 ms (clamped to 30,000..=300,000), and output to 6,000 characters
(clamped to 1,000..=16,384); it holds no consultation count. `account_advisor_usage` adds reported usage to in-memory turn totals
and goal-accounting deltas. It writes no request-ledger row:
`ProviderTurnAdapter::ledger_open_attempt` in
`src/agent/provider_turn.rs` records a `TurnRequestAttempt` only for a
turn-owned provider request, and the advisor call does not enter that seam;
adding a non-turn ledger row would require a schema change. Logs contain only
bounded metadata (provider/model ids, elapsed time, outcome class, and output
character count). M001 does not supply the forwarding-disclosure surface;
ADR-0067 assigns that point-of-selection disclosure to M002.

### The advisor’s model resolution order (M005, ADR-0079)

The advisor resolves **one** effective model, and the order is fixed:

1. the **checkout preference** `advisor.model`, when the session’s own
   durable binding resolves to a checkout scope and that row exists;
2. otherwise the **configuration** `[advisor].model`, resolved against the
   session’s provider (`provider/model` selects the provider; a bare id
   resolves against the turn provider).

The effective *enabled* state is not a second resolution: it is decided in
one place (`src/advisor.rs::AdvisorPreferences::resolve_effective`).

| Rows present | Who decides | Enabled when |
|---|---|---|
| neither `advisor.enabled` nor `advisor.model` | the configuration | `[advisor].model` is configured and resolves |
| at least one row | the preference layer | `advisor.enabled` is the string `true` **and** the effective model resolves |

So a checkout with no rows behaves exactly as it did before M005, `/advisor
off` (which deletes every row) is indistinguishable from "never
configured", and `/advisor model X` on its own leaves the advisor **off**.
The preference layer narrows what the configuration allows and never
widens it.

The scope is resolved **server-side**, from the session’s own durable
binding (`advisor_preference_scope` → `resolve_worktree_scope`); a
client-supplied scope id is never acceptable. A session with no pool, no
session id, or an unbound or delegated child session resolves to
`AdvisorScope::Config` — the configuration decides — and that is not an
error. A store that is **present but unreadable** is
`AdvisorError::PreferenceUnavailable`: the tool is not advertised and an
`AppEvent::Error` is published. An unreadable store is never reported as
"off", because "off" is a decision and an unreadable store has not made
one.

### Provider-turn attempt safety (execution-reliability M001)

Each logical provider call runs up to the configured attempt bound (default
3, ceiling 8) under one UUID-scoped attempt chain, with no wall-clock chain
deadline. Every attempt publishes `ProviderAttemptStarted`; failures publish
`ProviderAttemptFailed` (secret-safe `error_class`, `visible_output`,
`will_retry`); abandonment after visible output publishes
`ProviderAttemptSuperseded` instead of replaying.

- Only `Transient` taxonomy failures retry, and only before any
  externally visible output (`TextDelta`/`ReasoningDelta`/`ToolCallStarted`).
- After visible output the turn stops with a typed
  `interrupted after visible output (attempt <id>, class <class>)` stream
  error. The partial buffer is discarded, so an abandoned tool-call start
  is never executed and two generations never merge.
- Provider inference has no total wall-clock deadline. Inactivity bounds
  resolve per selected provider (`provider.<id>.timeout`, default 1,800 s
  setup, 1,800 s first event, 1,800 s inter-event idle) and the idle timer
  resets on every decoded event and on content-free stream activity without
  visible output; `Disabled(true)` removes the inactivity bounds.
- Backoff is bounded exponential (1s/2s/4s, 30s cap) with full jitter;
  a server `Retry-After` hint, honored up to 60 s, raises the floor. Sleeps,
  setup/first-event waits, the inter-event loop and active streams observe
  the turn `cancel_rx`; cancellation returns a prompt cancellation error with
  no further attempt.
- The same provider object and request are reused; session-selected
  provider/model never changes here. Attempt diagnostics log only
  provider/model logical IDs plus error class — never credentials or URLs.
- No `CoreEvent`/protocol change was needed: the new bus events map to
  `None` in `map_app_event_to_core_event` (diagnostic-only, older clients
  unaffected).

### Request ledger at the attempt seam (harness-practice-adoption M002)

- The seam records the request's identity **before** the provider stream is
  consumed, so an attempt that fails at setup still has a row.
- A ledger store failure is logged and the request proceeds. The record
  serves the request, never the other way round.
- `outcome = streaming` is the row a process that died mid-attempt leaves
  behind; `ok`, `failed` and `cancelled` are written when the attempt
  settles.
- The section digests are threaded from the compile site
  (`AgentLoop::set_prompt_section_digests`, set beside the compiler
  fingerprint), never rebuilt here. The system, tool and message digests are
  computed from the `ChatRequest` that reaches `provider.stream`.
- The ledger only reads the request: no field, ordering, retry count or
  provider selection changes.

The table, the single writer, the 256-row retention bound, and the
digest-versus-body rule are in [session.md](session.md).

### Agent Resolution (6-layer priority)

1. Compiled built-in agents (from `assets/agents/*.toml` → generated.rs)
2. Global user files: `<config>/codegg/agents/*.toml|*.md`
3. Project files: the catalog project's **primary checkout**
   `.codegg/agents/*.toml|*.md` — the project root, which is *not* the
   workspace root when the session runs inside a managed worktree
4. Workspace files: the **current checkout** `.codegg/agents/*.toml|*.md`
5. Config `agent` map overrides
6. Config `mode` compatibility overrides

Layers 3 and 4 are two different roots and the distinction is load-bearing: a
session in a managed worktree resolves the project layer from the checkout the
project was catalogued against, and the worktree layer from the checkout the
turn is running in.

Overlay behavior: file-based agents merge by default; `replace = true` for
full replacement. TOML files support `extends = "<base>"` for inheritance.
Config layers merge on top of existing agents. The safety envelope
(`apply_safety_envelope`) bounds permissions by the most restrictive across
agent, session, config, and hard-deny.

**`disable = true` is state, not removal.** A disabling overlay — at any file
layer, and the config `agent` layer alike — marks the resolved agent
`ResolvedAgent::disabled = true` and records an Info diagnostic. The agent
**stays in the registry**: it drops out of every enabled projection
(`list_visible`, `list_selectable`, `list_spawnable`, `get_selectable`)
and therefore out of every frontend that could pick or spawn it, but it remains
in `list_managed()`, so `/agents` can show it, disable it again or restore
it. Deleting the name from resolution instead would have made a disabled
default invisible and unrecoverable — the one thing the management surface
exists to prevent. A disabling overlay for a name that resolves to nothing
marks nothing: it is not a way to invent an agent.

### Agent roster axes

Each resolved agent has three independent boolean axes: `selectable` controls
user choice as a session agent, `subagent` controls whether the model may spawn
it through `task`, and `default` selects the initial session agent.
`Agent::resolved_axes()` is the common projection: legacy `mode` values supply
`selectable`/`subagent` only when those fields are absent, while explicitly
declared axes win, including in an `extends` overlay. `default` is independent
of `mode`; a non-selectable agent may be the startup default. If no default is
declared, startup falls back to the first selectable agent (or first resolved
agent if none is selectable). Multiple declared defaults produce a diagnostic
and the alphabetically first name wins deterministically.

Enforcement follows the axis owner, and each projection has exactly one
owner:

| Projection | Owner | Contains |
|------------|-------|----------|
| `list_managed()` | the `/agents` management surface | every resolved definition, including hidden and disabled |
| `list_visible()` | browse surfaces | enabled and not hidden |
| `list_selectable()` | the session agent cycler, the mention picker, and `--agent` | enabled and `selectable` |
| `list_spawnable()` | the `task` tool | enabled and `subagent` |
| `get_selectable(name)` | one session-agent choice | that agent, if enabled and `selectable` |

The TUI cycle, the mention picker (`src/agent/mention.rs`), `headless
--agent`, and `exec --agent` use `selectable`. `list_spawnable()` supplies
the one spawnable set to the `task` tool's schema and its pre-creation
refusal, and the system prompt's spawnable roster is that same set, built by
filtering the agent list on the `subagent` axis (`src/agent/prompt.rs`).

The **asset snapshot** is a third surface and it is not a spawnable set. Its
agent map is every *enabled* definition — `list_managed()` minus `disabled` —
and it is what the model is told about and what the snapshot fingerprint
covers. A subagent (spawned through `task`) and an agent marked `hidden`
(hidden from pickers only) both belong in it, so projecting it through
`selectable` or `spawnable` silently narrows the model's view of its own
environment while the fingerprint still matches. `hidden` changes
presentation only and grants or removes no authority. Roster axes do not
change tool permissions.

`disabled` is **not** a fourth axis and it is not the same thing as
`selectable = false`: an agent can be non-selectable and still spawnable, and
a disabled agent is one whose *definition* was switched off at some layer. A
disabled agent is absent from every enabled projection and present in
`list_managed()`, which is what makes it restorable.

`/agents` reads `list_managed()`, because management must show a disabled
agent in order to restore it; `list_visible()` stays the browse filter. The
agent picker is gone: `/agents` manages agents and subagents and does not
select one (M004), and `Ctrl+A` still cycles the session agent.

The spawn refusal is a `TaskTool` boundary, not a daemon-wide one. A job the
scheduler dispatches directly (`src/scheduler/executors.rs`) and a collaboration
route's agent reference (`src/core/daemon.rs`, shape validation in
`crates/codegg-core/src/collaboration/validation.rs`) are built from an
already-resolved agent name and never pass through `TaskTool::execute`, so
`subagent` is not re-checked there. Those paths are host- or operator-initiated
rather than model-initiated, and the axis bounds what a *model* may spawn.
Validating a scheduled job's agent at schedule-creation time is a named
follow-up; it is a record of the boundary, not an exemption from it.

### Delegated specialized runtimes

A `research` or `security-review` child runs host preparation before the model
is called: `prepare_delegated` builds the plan or bundle, `coordinate_research`
submits the evidence children through the pool the worker already holds, and
`finalize` maps the terminal outcome into the child's result. The ledger is
host-supplied and reaches the child's prompt as evidence, not as instructions,
so a model does not re-derive what the host already validated. The finalized
validation evidence and artifacts travel on `SubAgentResult` and are recorded by
the durable subagent executor (`src/scheduler/executors.rs`), so a parent reads a
validated result rather than model prose.

Preparation runs only on the **scheduler-admitted** route. An unscheduled worker
holds a `SubAgentPool` semaphore permit for the whole of its run, and the
coordinator's evidence children need permits from that same pool, so
coordination there can deadlock under saturation. The specialized path therefore
refuses an unscheduled run with a `SpecializedRuntimeStageError` naming the
runtime and the stage, before provider entry; it never falls back to an ordinary
loop. Machine-capacity ownership for the unscheduled route — `send_and_wait`
against `send_and_wait_scheduled` — stays an open decision of its own, and this
refusal records the boundary rather than exempting anything from it.

### Canonical Prompt Compilation

`PromptCompiler` is the sole production entry point for system prompts.
It consumes a resolved agent, model profile, capability surface, skills,
and an immutable `ProjectAssetSnapshot`. Each block has a typed kind, cache
class, and content hash. The compiler emits a versioned fingerprint used
by `ContextPlan` for context identity. There is no production
post-compaction system-string mutation.

`CompiledPrompt::prompt_cache_layout` optionally returns a `PromptCacheLayout`
when `CacheClass::StablePrefix` blocks are contiguous; it does not alter the
canonical text, block identities, hashes, or fingerprint.
`DefaultTurnRuntime::run_turn` uses the adapter-declared cache capability and
resolved model-profile placement policy to split the layout only when safe.
Otherwise it keeps the legacy system prompt. A permitted suffix is placed once
through the profile-approved late-system or user-control path. This is request
assembly, not context-packer reordering or activation, and it does not change
prompt content or precedence.

Turn construction adds one bounded required capability block for the
canonical session's private scratch path. It is compiled with the normal
runtime blocks and does not change on each tool call; other sessions receive
their own path. The broker independently carries the authenticated session
identity to the tool/process owners, so the prompt text itself never grants
filesystem authority.

Durable delegated runs get a separate private root keyed by `AgentRunId` under
their originating session scratch tree. A parent may create a named shared
resource with `task` and grant its opaque `ScratchId` to selected direct child
runs. The run record stores the immutable grant snapshot. At child startup the
worker rechecks session, direct-parent ownership, alias, and revocation against
`AgentRunStore`; only then does it provision paths and attach them to the child
authorization context. Standard temp variables still point only at the private
run root. Shared roots use `CODEGG_SHARED_SCRATCH_<ALIAS>` and are added as
explicit structured-tool and Required-sandbox roots. Prompt text is descriptive
and does not confer access. Structured tools reject ungranted reads and writes;
Required sandboxes deny ungranted writes, while native backends that permit
broad reads provide no OS-level read-confidentiality guarantee. Revocation
blocks new child admission while an
already-admitted attempt retains its durable scratch lease until its child run
and managed processes have completed.

Terminal run-private scratch is reclaimed after the supervised child process
returns. When the owning session is soft-deleted, its complete managed scratch
tree is reclaimed only after all durable runs and jobs are terminal. Cleanup
defers while work remains active, stops if the session is restored, and is
re-armed by daemon startup reconciliation. Durable transcripts, run results,
and Git worktrees are stored outside this tree.

Prompt-block precedence for overlapping work state (M002 §6.9, M004 §6.5):
current turn user input outranks an active goal revision newer than the
checkpoint, which outranks the installed continuation projection
(`PromptBlockKind::ContinuationState`, source
`continuation:installed-checkpoint`, `required` so a future active
packer cannot silently omit resume state), which outranks stale
checkpoint semantic next steps. `GoalContext`
(`goal:active-checkpoint`) remains the pre-first-compaction projection;
once an installed checkpoint exists the compiler must prefer the single
`ContinuationState` projection and must not emit a contradictory
duplicate objective/progress projection. M004 activates durable rollover:
`AgentLoop::compact_if_needed` sequences prepare/verify/replace/install
(A-J) and `inject_installed_continuation_for_turn` restores the latest
installed projection at turn start with newer-goal merge.

Delegated role output contracts remain in force across follow-ups: a follow-up
sets the task direction for that turn but does not cancel or replace the role
output shape. When the two cannot both be satisfied, the child keeps the role
format and reports the conflict within it. Before a delegated report makes a
repository-behavior claim, it must inspect relevant source with bounded,
read-only tools and distinguish source-established behavior from inference or
unverified claims. This is an evidence-quality rule, not additional tool
authority.

Prompt compilation names its **subject**. `PromptSubject::Primary` is the
principal that reads results — the session turn (`src/agent/turn_runtime.rs`)
and the CLI's single-shot run (`crates/codegg-cli/src/main.rs`).
`PromptSubject::Delegated` is the child run that returns one
(`src/agent/worker.rs`). The subject is a required field on `PromptCompilerInput`
and `PromptContext` with no `Default` and no `Option` form, so a new construction
site fails to compile rather than inheriting a subject: a delegated contract
reaching the session agent, and a contract vanishing from a child, are both
silent failures otherwise.

Exactly one block is gated on it: `agent:output:{role}`
(`subagent_output_contract`), which is written for a run that *returns* a result
and is now emitted only for `Delegated`. A declared `role` therefore buys an
output contract only on the delegated path — the session agent is not told to
return a summary to a parent it does not have. The adjacent follow-up contract
(`agent:follow-up-output-precedence`) keeps its `role.is_some()` gate: "treat a
follow-up as the current task direction" is true for any agent, and gating it on
the subject would drop guidance from every primary turn.

A literal that is really a property is not a name. Plan mode is
`Agent::is_planner()` (`role == "planner"`), the session default is
`file_agents::find_default_agent` (the declared `default` axis), and the few
places that hold a name and nothing else — raw tool arguments, where no roster is
in scope to resolve one against — read it from `src/agent/names.rs`.
`scripts/check_agent_identity_literals.py` enforces both halves: no production
comparison against a builtin name outside that module, and no prompt asset that
nothing reads.
### Per-Turn Reasoning Capability

The resolved model profile carries a per-model **reasoning capability
record**: the accepted reasoning-effort labels, whether reasoning can be
turned off, whether a fixed thinking budget is accepted and within which
bounds, and whether the model always reasons. Each dimension is
independent and carries its own status, so an undeclared dimension is
`Unknown` — not `Unsupported`.

`codegg_core::model_profile::capability` owns three things:

- `resolve_reasoning_capability(baseline, operator_override, overlay)` —
  the effective capability for a model, resolved in the order operator
  override, adapter baseline, discovery overlay, unknown. The resolution
  is **read-only**: it never mutates the baseline, the configuration, or
  any in-flight turn state, and it is resolved per turn against the
  model that turn will actually use.
- `merge_capability(baseline, specific)` — the narrowing merge that
  applies when one adapter is merged over another. A merge may remove
  from a dimension's accepted set and may never widen it.
- `evaluate_reasoning_selection(model, selection, capability, policy,
  target)` — the local admission check. It produces exactly one of
  `Reject`, `WarnDrop`, `AllowWithWarning`, or `Allow`.

The check applies the kernel's capability machinery, whose default policy
is **fail-closed**: an unsupported dimension is `Reject`, an unknown one
is `Reject`, and a mixed one is `WarnDrop`. A `Reject` is a typed refusal
that names the model and the dimension; a `WarnDrop` drops the
unsupported dimension and records a notice that says **what was
dropped**. A silently dropped dimension is the defect this contract
exists to remove.

An **absent** selection is always allowed: the check exists to refuse a
*selection* the model does not accept, not to gate ordinary turns. The
kernel's neutral capability type is status-only — it carries no
accepted-label list and never validates a label — so the accepted-label
set and the budget bounds are CodeGG's own record's business.

See [model-adapters.md](model-adapters.md) for the record's shape, the
shipped baseline, and the merge and resolution rules.

### Runtime Asset Refresh

`AssetRefreshCoordinator` owns one publication stream per
`(project_id, workspace_id)`. It accepts an explicit `AssetContext`,
builds a candidate outside the publication lock, and assigns a generation
on publish. Failures retain the previous valid snapshot.
`TurnRunInput::asset_snapshot` pins the published `Arc` for the whole
turn. Refresh swaps affect subsequent turns only.

### Repository initialization drafts

`agent::bootstrap::analyze_project` accepts an explicit project root and
returns an ephemeral `InstructionDraft` for that root's `AGENTS.md`. It scans
a small allowlist of README, manifest, task, workflow, and local instruction
files under entry, depth, count, byte, and elapsed-time limits. Symlinks and common
build, vendor, cache, and dependency directories are skipped. Observations
contain source paths and short facts only; file contents, README prose,
environment data, and private global instructions are never copied into the
draft. Discovered commands are described as unverified and never run.

The candidate is deterministic and source-attributed. On an existing root
`AGENTS.md`, only the delimited CodeGG-managed section is replaced; text
outside that section is preserved. The draft carries the observed target
digest, or an absent marker, for a later guarded publication step. Analysis
itself has no filesystem write, provider, or network behavior.

The TUI `/init` command requests that proposal through the authenticated core
client and shows the full candidate, diff, and evidence in a review dialog.
The user must press `a` to publish. `core::daemon_project_init` accepts only a
one-use, client/project/workspace-bound draft token and writes the fixed root
`AGENTS.md` target after digest, file-type, workspace, and editor-dirty checks.
The successful publication is audited as a file mutation and triggers a
project-scoped asset refresh; existing turn snapshots remain pinned.

### Durable Edit Checkpoints

`ToolBatchExecutor` (`src/agent/tool_batch.rs`) is the canonical
mutation boundary for the native file-edit surface. For each batch
containing supported mutators (`write`, `edit`, `replace`, `multiedit`,
`apply_patch` update/create/delete/move), it derives the complete
bounded affected path set from accepted structured arguments via
`crates/codegg-core/src/snapshot/affected_paths.rs`, captures
`FileState::Absent` / `Present { hash, content }` pre-state before
execution, executes tools (serializing overlapping paths within the
batch to `effective_max = 1` so pre/post ordering is deterministic),
captures post-state for the same path set after execution, and
persists an `EditCheckpoint` with explicit
`workspace_id`/`session_id`/`turn_id`/`batch_seq` provenance via
`EditCheckpointManager`. A foreign workspace `FileChanged` event cannot
contaminate another turn's checkpoint because durability no longer
drains the unscoped global event stream. `FileChanged` remains an
observational UI signal (`crates/codegg-tui/src/file_diff.rs`, `projection`).

Regular calls from one provider response also share a batch-local semaphore.
Admission has a separate 30-second bound and emits `queued`, `admitted`, and
terminal phase telemetry with batch-local queue depth and effective
parallelism. Each tool's execution timeout starts only after it receives a
permit; an admission timeout explicitly says execution never started.
Cancelling or dropping the owning batch drops pending acquires and their queue
accounting. This semaphore is not daemon-wide or shared with subagents;
process and durable work remain governed by their scheduler owners.

Checkpoints reuse `SnapshotOptions` bounds and `is_safe_relative_path`
validation; oversized/binary/symlink cases or malformed move args mark
the batch non-restorable rather than storing a partial checkpoint.
Non-restorable tools (bash, plugins/MCP, git) never produce a
checkpoint. Daemon restart rehydrates checkpoints from SQLite;
no broadcast receiver state is required.

### Every tool-path await is bounded

The per-tool `tokio::time::timeout` wraps only `exec_fut`, which is
constructed *after* a tool has acquired its execution permit. Any await that
happens before that — the semaphore acquire, the workspace repository
checkpoint lease — therefore runs outside every timeout. Because the batch
joins all futures with `join_all`, a single unbounded await stalls the entire
batch: no tool is reported as failing, no error is returned, and the TUI spins
on one tool call indefinitely. Two guards close that class:

- `effective_max` is clamped to at least 1 before `Semaphore::new`. Config
  validation rejects `server.max_parallel_tools == 0`, but a profile-supplied
  value reaches `effective_max` through `ExecutionPolicy::from_profile`
  without that guard, and a zero-permit semaphore is permanently unsatisfiable.
- The permit acquire and the repository lease acquire are both wrapped in
  `tokio::time::timeout` using the same `tool_timeout()` (default 120s). A
  permit that never arrives becomes `ToolError::Timeout` with a `tracing::warn!`;
  a lease that never arrives drops checkpoint authority, which the surrounding
  code already treats as the recoverable "batch non-restorable" degradation.

`tool_timeout()` was previously bound to `_timeout_secs` and discarded, so the
intended telemetry never fired; it now drives both bounds.

### Tool-call timeouts

One effective duration is resolved per call, in `AgentLoop::effective_tool_timeout`
(`src/agent/tool_batch.rs`), and threaded through
`ToolExecutionContext::timeout_ms` so the batch wrapper and the tool itself
cannot disagree:

```text
model "timeout" / "timeout_ms" argument  (clamped to [1s, 3600s])
        |
        +-- absent --> per-tool ToolTimeoutConfig default
        |               (server.tool_timeout_seconds overrides)
```

Precedence and bounds live in `resolve_tool_timeout`. A malformed, zero, or
negative value falls back to the default instead of inventing a duration. The
ceiling matches the bound config validation already enforces on
`server.tool_timeout_seconds`, and is restated in the `bash` tool schema so the
model can see it rather than discover it by having its call killed.

Two properties this exists to protect:

- **A legitimate long run is not cut off.** The model-requested timeout used to
  be honoured only by the child process (`bash.rs` read `input["timeout"]`)
  while the batch wrapper applied `get_tool_timeout(name)` unconditionally, so
  a build asking for 1800s was still killed at the 120s default. The agent had
  no way to run a full build.
- **A timeout does not discard what it collected.** `bash` returned only the
  command line on `TimedOut`, throwing away the drained pipes. Those bytes are
  the only evidence of *where* a run went long, and are now returned as the
  tool result via `partial_timeout_report` (tail-bounded, so the tail shows
  where the command stopped).

Three deadlines wrap one tool call and **must stay strictly ordered**:

| Deadline | Bound | Role |
|---|---|---|
| `T` | the tool itself | primary bound; produces the detailed `ToolError::Timeout` with partial output |
| `T + 5s` | broker watchdog (`BROKER_WATCHDOG_GRACE_MS`) | backstop for a tool whose own teardown wedges |
| `T + 10s` | batch wrapper (`2 × TOOL_TIMEOUT_GRACE`) | last-resort backstop |

An inherited absolute deadline remains a hard cap on the broker watchdog. If
that parent deadline arrives before the grace window, it takes precedence.

The broker arms its invocation watchdog at `T + 5s` internally while keeping
`BrokerInvocationContext::timeout_ms` at `T`; this lets the tool and its
`ToolExecutionContext` share the same execution budget. Passing the grace
duration through the context would lengthen the child process timeout itself,
so a requested one-second command could run for six seconds. When the tool
returns a typed timeout, the broker preserves its bounded diagnostic text,
including `partial_timeout_report()` output, in the terminal timed-out value.
The batch wrapper remains at `T + 10s` as a last-resort backstop.

`AppEvent::ToolResult` is published per *batch*, not per tool, so a slow call
freezes every sibling row in the chat area on "waiting for command/tool
output..." until the slowest tool in the batch returns. The live activity line
(`architecture/tui.md`) is what signals the agent is still working.

The model-facing timeout message names the ceiling when a request was clamped,
and otherwise says how to recover — re-run with a larger `timeout` if the work
is legitimately slow, or diagnose the cause if it should have been fast. This
follows OpenCode's model-visible per-call timeout; like OpenCode and Codex,
CodeGG has no total turn deadline (see below).

Note there is still no *default total turn deadline*: `ExecutionLimits.timeout`
(off by default; opt-in through `execution.wall_clock_timeout_secs`) is checked at the **provider-iteration boundary** — never around
an in-flight tool batch — and the batch itself is awaited without an outer
wrapper. A check that fires retains its reason and publishes it as the turn's
`stop_reason`, after at most one tool-stripped summary call, so a turn that ran
out of budget is not reported as an ordinary completion. The follow-up drain
that processes queued continuation prompts calls the same check before each of
its own provider calls, so a follow-up cannot outlive the turn that drains it.
Neither OpenCode nor Codex CLI imposes a total deadline either — Codex instead
yields a `session_id` at `yield_time_ms` and lets the model poll. A hard turn
deadline is deliberately not added: it kills exactly the long builds this
section exists to protect. Closing that gap, if wanted, should adopt
yield-and-resume rather than a wall-clock cut-off.

### Durable run control

`codegg_core::agent_run_control` owns the ordered, bounded mailbox and the
stable-boundary journal. `src/agent/run_control.rs` is the daemon bridge: it
authorizes the exact originating turn for mutating controls on a top-level run
or the direct parent run for a child, persists a control, then feeds a live
run's existing follow-up, steering, and cancellation channels. Read-only
`status`, bounded `wait`, and journal observation use the durable originating
session for a top-level run, so an owner can observe its child after the
spawning turn ends; nested observers still need the direct parent run handle.
Live channels are an optimization; queued/delivered records are replayed when
a run reattaches after disconnect or restart.

The same bridge keeps a bounded live-turn map keyed by the exact
(session_id, turn_id) supplied by TurnRunInput. A top-level child completion
uses that endpoint when the originating root turn is still active; it never
guesses from session-only or current-UI state. Nested completion continues to
use the direct parent run handle. Turn-owned group completion follows the
persisted owner discriminator, and member-terminal reconciliation publishes
the bounded group projection through the same bus path. Durable notification
claims prevent replay or concurrent reconciliation from duplicating terminal
follow-ups.

The `task` tool action set is the schema enum in `src/tool/task.rs:1278`:
`scratch_create`, `scratch_revoke`, `spawn`, `converge`, `convergence_status`,
`convergence_decide`, `convergence_cancel`, `spawn_many`, `create_group`,
`status` (`get` is the legacy alias), `message`, `interrupt`, `wait`, `cancel`,
`status_group`, `wait_group`, `cancel_group`, `board`, `claim`,
`release_claim`, `request_handoff`. `message` is ordinary bounded model input.
`interrupt` sets the loop steering flag and delivers at the next safe
boundary; it does not claim to preempt a side effect already executing.
`wait` and `wait_group` clamp `timeout_ms` to 30,000 and a timeout means
`still running`, never run failure. The journal records lifecycle, control,
safe-boundary, completion, and recovery milestones only; token streams, hidden
reasoning, credentials, and complete tool output remain outside it.

Durable orchestration ownership is explicit: a root turn owns its accepted
top-level fan-out, while a delegated run owns only its direct descendants.
`AgentRunRecord.depth` is persisted and validated transactionally against the
parent, so scheduler/worker hops cannot reset descendant depth. Nested TaskTool
instances are built from the current run and store-derived task context; a
parent's parent is never used as the nested owner.

TaskTool structured execution preserves the accepted model tool-call identity
from `ToolExecutionContext.invocation_key`. Explicit input idempotency keys
override it; direct legacy calls receive a fresh bounded compatibility key.
Delegation, group, and mailbox acceptance therefore distinguish identical
intentional calls while retrying one accepted call idempotently. Durable task
rows retain a bounded request fingerprint so reusing one call identity for a
different spawn request fails closed.

The invocation key is a bounded digest of the execution owner (root turn or
durable run), provider-turn occurrence, provider call ID, and accepted call
ordinal. Delegation identity is derived from that resolved call identity only;
the durable task row's bounded request fingerprint independently rejects
reusing one accepted call identity for a different spawn request. Thus
identical requests from different accepted calls remain distinct while an
internal retry of one accepted call remains idempotent.

## Key Types & APIs

### Agent (`src/agent/definition.rs:78`)

```rust
pub struct Agent {
    pub name: String,
    pub role: Option<String>,
    pub description: String,
    pub mode: AgentMode,
    pub mode_name: Option<String>,
    pub model: Option<String>,
    pub fallback_model: Option<String>,
    pub variant: Option<String>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub color: Option<String>,
    pub steps: Option<usize>,
    pub system_prompt: Option<String>,
    pub permissions: HashMap<String, String>,
    pub git_read_only: bool,
    pub hidden: bool,
    pub selectable: bool,
    pub subagent: bool,
    pub default: bool,
    pub thinking_budget: Option<usize>,
    pub reasoning_effort: Option<String>,
    pub runtime_kind: Option<AgentRuntimeKind>,
}
```

### AgentRuntimeKind (`src/agent/definition.rs:30`)

```rust
pub enum AgentRuntimeKind {
    Standard,        // Default
    SecurityReview,  // Defensive scanning
    Research,        // Multi-hop research
    Compaction,      // Context compaction
    Title,           // Title generation
    Summary,         // Summary generation
}
```

### AgentLoop (`src/agent/loop.rs:90`)

The loop has 50 direct fields. Service and policy handles are grouped in
`AgentLoopServices` so the coordinator cannot accidentally initialize one
canonical concern independently of the others.

Full field list: `services`, `lifecycle`, `state`, `limits`, `steering`,
`follow_up_tx`, `follow_up_rx`, `question_tx`, `question_rx`, `plugin_service`,
`session_id`, `usage_session_id`, `turn_id`, `prompt_section_digests`,
`inherited_execution_audit`, `workspace_id`, `workspace_locks`,
`workspace_service_lease`, `workspace_path_policy`, `checkpoint_batch_seq`,
`recent_findings`, `reviewer_denial_counts`, `original_user_prompt`,
`current_user_prompt`, `incoming_prefix_identities`,
`peer_observations_present_this_turn`, `frontend_user_controls_possible`,
`compaction_chain_base`, `subagent_pool`, `submission`, `workspace_root`,
`working_directory`, `max_tool_calls`, `goal_wall_clock`, `cancel_rx`,
`steer_rx`, `pending_steer`, `local_paths`, `context_ledger`, `run_id`,
`scratch_scope`, `peer_observation_rx`, `peer_observation_session_id`,
`peer_group_members`, `peer_claim_targets`, `peer_observation_seen`,
`peer_observation_gap`, `habit_project_namespace`, `habit_actions`,
`habit_had_failure`.

- **Coordinator state**: `state`, `limits`, `lifecycle`, `pending_steer`, and live control channels
- **Identity**: `session_id`, `turn_id`, `run_id`, and immutable `workspace_root`
- **Service boundary**: `services: AgentLoopServices` (provider, context, tool, recovery, persistence, and projection handles)
- **Compatibility/observation**: `context_ledger`, `recent_findings`, and bounded habit observation
- **Delegation**: `subagent_pool`, `submission`
- **Scratch scope**: `scratch_scope` carries the turn's private scratch authority
- **Peer observation (blackboard)**: the seven `peer_observation_*` /
  `peer_group_members` / `peer_claim_targets` fields hold the bounded
  same-session/same-group fact stream drained at provider boundaries

### AgentLoopState (`src/agent/loop.rs:55`)

```rust
pub struct AgentLoopState {
    pub current_agent: String,
    pub reasoning_override: Option<String>,
    pub turn_count: usize,
    pub total_tokens: usize,
    pub start_time: Instant,
    pub plan_mode: bool,
    pub plan_topic: Option<String>,
    pub tool_call_count: usize,
    pub unaccounted_tool_calls: usize,
    pub unaccounted_input_tokens: i64,
    pub unaccounted_output_tokens: i64,
}
```

### ExecutionLimits (`src/agent/loop.rs`)

```rust
pub struct ExecutionLimits {
    pub max_turns: Option<usize>,   // Default: None (no cap)
    pub max_tokens: Option<usize>,  // Default: None (no cap)
    pub timeout: Option<Duration>,  // Default: None (no timeout)
}
```

Every cap is opt-in through `execution.max_turns`, `execution.max_tokens` and
`execution.wall_clock_timeout_secs`; an omitted key leaves that axis unbounded.
`check_limits` retains the reason it returns and only enforces a configured cap.
That reason is published on `CoreEvent::TurnCompleted.stop_reason` and
`AppEvent::AgentFinished.stop_reason` instead of the previous provider finish
(an interrupt or cancel still wins and publishes `interrupted`). The token cap
reads `AgentLoopState::total_tokens`, which mirrors the run's provider-reported
usage as each `Finish` arrives; a run that reports no usage never trips it. The
configured `max_tool_calls` cap is tracked separately on the loop and preserves a
tighter value. Configured counters carry across compaction and continuation for
one logical run. When no cap is configured, typed progress-recovery termination
and cancellation remain the stop paths.

Three tool-result classifications are part of the same contract:

- An MCP `tools/call` response with `isError: true` is a failed tool result
  (`ToolError`) with the server text retained and marked, not a successful result
  carrying error text.
- An exhausted `stop_reason=tool_calls` response with no parseable call fails the
  turn with the existing bounded 600-character diagnostic; it does not publish a
  completed turn.
- A batch of `question` calls keeps one receiver per question, and cleanup is
  scoped by each question id (`unregister_scoped`), so one answer cannot fill a
  sibling's result.

### ResolvedAgentExecutionProfile (`src/agent/definition.rs` — re-exported via `mod.rs`)

Fully resolved execution profile for subagent tasks. Bundles agent,
runtime kind, resolved model, and effective permissions.
`resolve()` applies model inheritance: agent.model → fallback_model →
parent model → config model → emergency default.

### EMERGENCY_DEFAULT_MODEL (`src/agent/definition.rs:390`)

```rust
pub const EMERGENCY_DEFAULT_MODEL: &str = "openai/gpt-4o";
pub const EMERGENCY_DEFAULT_WORKHORSE_MODEL: &str = "openai/gpt-4o-mini";
```

`EMERGENCY_DEFAULT_WORKHORSE_MODEL` is defined at
`src/agent/definition.rs:393`.

### Durable delegated runs

Daemon-owned `task spawn` calls create an `AgentTaskRecord` and an
`AgentRunRecord` in `codegg_core::agent_run` before submitting a
`JobPayload::SubagentRun`. The typed task/run IDs are the durable ownership
identities; the scheduler's `JobId`/`AttemptId` remain the queue and attempt
authority, and the numeric `TaskStore` ID is only a compatibility alias.

SQLite `create_or_get` starts its read-then-write admission transaction with
`BEGIN IMMEDIATE`, so concurrent idempotent submissions do not fail while
upgrading a stale deferred snapshot. Terminal failure detail is bounded and
field-redacted before persistence; authorized `task status`, `wait`, and
durable `get` responses include the failure stage/class and safe detail while
preserving the existing session/project access checks.

The run store persists bounded provenance (session/turn, project/repository/
workspace, agent/model, authority digest, budget, lineage, job/attempt links)
and validates lifecycle transitions. Duplicate call-derived delegation keys
resolve the original task/run only when the bounded request fingerprint also
matches. Completion, cancellation, submission failure, and startup
recovery use first-terminal-wins semantics; scheduler-owned cancellation and
generation recovery reconcile the durable run rather than relying only on a
live `CancellationToken`.

Each delegated attempt carries `AgentRunBudget.max_wall_clock_secs` through
the scheduler into its worker. The worker applies the smaller of that budget
and `subagent.wall_clock_timeout_secs`. Both are optional per attempt: an
omitted value means no wall-clock timeout, and an explicit per-spawn value is
never clamped to the parent or durable run budget. An explicit value below the
1,200-second floor is refused. When a timeout is in force and expires, the
worker signals the child's existing cancellation channel, allows up to five
seconds for tool and process cleanup, then records a typed timeout as
`deadline_exceeded`. This bound is per delegated attempt; it does not impose a
total deadline on a foreground agent turn.

Mutation-capable durable children are automatically allocated a
`WorktreeLease` during `Preparing`, before the child loop is built. The
request's filesystem, terminal, Bash, Git, and commit tools are rooted at the
leased worktree; read-only children reuse the parent root and retain no write
or Git authority. Child Git policy permits only local staging/commit, while
push, remote/configuration, reset/clean, history integration, and recovery
remain separately controlled.

A delegated child holds no workspace services lease of its own, so it inherits
the workspace identity the scheduler bound its job to
(`JobExecutionContext::workspace_id`) and installs the workspace path policy
for the root its executor bound it to. That policy is the per-workspace
single-root policy over that root — the bundle always builds it with
`WorkspacePathPolicy::for_workspace` — so it is the *same* policy the parent
turn holds, not a stand-in for one. The broker refuses a tool call whose
execution context carries no workspace identity and no path policy ("verified
tool authority is missing workspace ..."), so a child without them loses
*every* tool, including the writes into the scratch space it was provisioned.
Scratch roots stay out of the path policy: they are carried by the tool-level
scratch scope, in the same way a parent turn's session scratch is not part of
the workspace policy. The in-process standalone core's root turn, which has no
lease either, installs the policy for its own canonical root for the same
reason.

Completion persists a bounded `codegg_core::agent_run_result::AgentRunResult`
with Git-derived base/result commits, changed paths, repository state,
findings, validation/artifact slots, retryability, and recovery guidance.
The transcript is explanatory only. `AgentRunIntegrationService` validates
the recorded base and a clean, unchanged parent before dispatching an
explicit typed merge, cherry-pick, or rebase; no child completion mutates the
parent automatically.

#### The delegated run's durable terminal notice

A delegated run has two channels to its orchestrator, and only one of them
is authoritative.

- The **durable notice row** (ADR-0031) is authoritative. `task`'s durable
  spawn path subscribes the delegated job for it *after* the submit succeeds
  and *before* the tool reports acceptance, with the kind token `subagent`,
  the parent's session and turn, the same invocation key the submit used, the
  parent's owner principal, the parent's workspace, and the
  `JobCompletionDisposition::NotifyOnly` disposition. The scheduler already
  records a terminal notice for any subscribed job, so no scheduler change
  is involved. The next parent turn's boundary drains the notice and hands
  it to the model as a `Message::System` that names the child
  (`src/agent/follow_up.rs`).
- The **in-band push** (`RunControlService::record_terminal`) is a fast path
  for a parent turn that is still running. It is a `try_send` on a bounded
  channel: a full or closed channel drops it, and a parent turn that has
  already ended has no channel at all. The drop log says so explicitly. The
  push stays because removing it would cost turn latency, not because it can
  be relied on.

A subscription failure never fails the delegated work: it is logged at `warn`
with the job id and the reason, and delivery falls back to the in-band push.
A *conflicting owner* on the same invocation key is the one exception — the
spawn fails rather than silently re-targeting the notice at a session that
did not ask for it. A delegated spawn with no host-originated parent session
skips the subscription and logs the reason; it does not fabricate a session
id.

A **retry after a daemon restart** completes the subscription rather than
skipping it. The retry's delegation key resolves the original run, whose
`job_id` is already attached, so the tool returns the run's status instead
of re-submitting — and it subscribes that already-submitted job before it
returns. Without that, a crash between the submit and the subscription would
leave the child with no notice at all, because the retry would never reach
the submit. The invocation key is the same one the submit used, so the
subscription is created once, not twice.

The delegated kind has its own notice content: the notice names the run, the
recorded outcome (or states plainly that the run recorded none), and the
result reference the orchestrator reads for the full result. `task action=get`
returns that recorded result under a named field, bounded by the run-result
store's own bound, next to the `result_ref` pointer it always returned.

The guarantee is scoped to the **durable delegated path** — the daemon's
`task spawn` through `JobPayload::SubagentRun`. The legacy in-process path
(`src/agent/worker.rs`, `JobPayload::Subagent`) has no push at all and no
durable notice; it is unchanged by this milestone.

#### Continuing a delegated run

A delegated run that failed with a **continuable** failure may be continued by
the principal that spawned it. ADR-0051 §4 fixes the authority: the spawning
principal only, under the parent's own authority and ceiling, **one**
continuation per terminal failure, a new attempt of the same `run_id`, and no
provider entry before the recorded transcript has been read back and its
redaction re-verified.

`task action=continue` is the model's way in. The tool's description states
the capability, the bound, and when it is warranted.

The flow is decided in order, and every step is decided **before** any
provider entry:

1. **Resolve** the run and read its terminal outcome and its parent.
2. **Authorize** the actor. `RunControlService::authorize_continuation`
   (`src/agent/run_control.rs`) reuses `authorize`'s rule at the *principal's*
   granularity: `authorize` binds a **turn** to a run, because a turn
   addresses a live child, while a continuation addresses a run whose turn has
   already ended — the parent learns of the failure on a later turn. The
   continuation therefore binds the **session** that spawned the run (or, for a
   nested delegation, the run's own parent run). The turn-level rule is
   untouched and still governs `message`, `interrupt` and `cancel`.
3. **Classify** the terminal failure against the recorded continuability
   decision (§"The recorded continuability decision" below).
4. **Claim** the continuation. The claim is a compare-and-swap on the
   continuation authorization's unique key: exactly one request wins, and
   every other request is told it lost. A duplicate request is **refused,
   never replayed**.
5. **Read back** the recorded transcript and **re-verify** its redaction. The
   seeded context is exactly what the store holds; a row that fails
   re-verification is refused rather than seeded.
6. **Seed and dispatch** a new attempt under the parent's authority, with the
   attempt ordinal incremented.

Every refusal is a typed reason (`ContinuationRefusal`): `run_not_found`,
`not_terminal`, `no_live_parent`, `wrong_principal`, `run_cancelled`,
`run_superseded`, `authorization_expired`, `already_continued`,
`not_continuable`, `transcript_absent`, `transcript_unverified`,
`ceiling_widened`, `ceiling_unavailable`. The action's answer states the run,
the attempt ordinal, whether the continuation was accepted or refused, and —
when refused — the typed reason.

A refusal does not consume the run's one continuation: the claim is released
when the refusal happens before any dispatch.

##### The recorded continuability decision

ADR-0051 deferred the provider-failure retryability taxonomy to this
milestone. The decision is recorded explicitly, per class, in
`codegg_core::agent_run_attempt::DelegatedFailureClass`. It is **not** a
generic bucket, and an unrecognised class is not continuable — the
classification fails closed.

| class | continuable | reason |
| --- | --- | --- |
| `provider_authentication` | no | the continuation carries the parent's authority unchanged, so it presents the same credentials; retrying an unchanged request that was refused for its credentials cannot succeed |
| `provider_rate_limit` | yes | throttling is transient by the provider taxonomy the repository already owns, and a later attempt is a different moment |
| `provider_transient` | yes | a 5xx, a transport error or an interrupted stream is transient one level up, by the same taxonomy |
| `deadline_exceeded` | yes | a fresh attempt gets a fresh deadline; the work itself is unchanged |
| `budget_exhausted` | yes | a fresh attempt gets a fresh budget |
| `tool_permission_denied` | yes | the parent's own tool policy is carried through unchanged, so the continuation is the parent's chance to re-dispatch with authority the child could use |
| `cancelled` | no | a cancellation is a decision, not a failure |
| `unclassified` | no | an unrecognised failure is not assumed recoverable |

The provider classes are produced by the repository's **own** provider
taxonomy (`ProviderError::error_class()`), so a second recogniser is not
invented. `AppError::Provider`, `AppError::Cancelled` and the permission
errors are what the child's terminal error is classified against.

##### The ceiling is carried through unchanged

The continuation's job payload is the attempt's own payload, read back from
the attempt record, with only the delegation key changed. The parent's
`denied_tools`, `allowed_paths`, model, sandbox profile and worktree ceiling
are therefore byte-identical: a continuation cannot widen them. The
`continue` action accepts an optional `allowed_paths` that may only *narrow*
the recorded ceiling; anything wider is refused with `ceiling_widened`.

The delegated job's own admission is unchanged: a continuation is an
explicitly authorized new attempt, **not** the scheduler retrying a
`no_retry` job, so the job keeps `RetryPolicy::no_retry()` and
`IdempotencyClass::NonIdempotent`.

##### The continuation's outcome arrives on the same channel

The continuation dispatches through the ordinary submission path, and the
dispatched job subscribes for its own durable terminal notice with the same
service and the same kind token the first attempt's job used. The parent's
existing drain (`src/agent/follow_up.rs`) therefore picks the continuation's
outcome up. **No second notification channel is created.**

##### Crash safety

A crash between the claim and the dispatch leaves the continuation claimed and
not dispatched. `RunControlService::reconcile_continuations` surfaces it as
`needs_attention` — it is **never** replayed, because the attempt bound is one
per terminal failure and a replay would be a second attempt the parent never
authorized.



`codegg_core::agent_convergence` owns the bounded, host-side lifecycle for a
produce/verify convergence request. `ConvergenceRecord` persists the exact
delegated objective and acceptance criteria, their SHA-256 digests, the
turn/run owner, a hard maximum of four cycles, and a revision-checked state
machine. `ConvergenceCycleRecord` stores only references to existing producer
groups/runs and verifier runs; it never copies transcripts, hidden reasoning,
tool arguments, credentials, or complete `AgentRunResult` values.

`ConvergenceStore` has in-memory and SQLite implementations. The store
enforces idempotent creation, first-valid reference/verdict/decision writes,
compare-and-set lifecycle transitions, bounded owner/recovery listings, and
terminal monotonicity. `assemble_verifier_evidence` is a pure assembler over
the durable spec and bounded authoritative run-result fields. Its semantic
`Pass` verdict is advisory and is never `GoalVerificationVerdict::Met`, a
permission approval, Git integration authorization, or goal-completion
authority.

`classify_reconciliation` is a pure restart classifier. It reports whether an
existing run/group can advance, needs execution resumption, failed/cancelled,
or needs attention; M001 does not schedule work. The internal
`ConvergenceSummary` is intentionally bounded for a later frontend-neutral
projection and leaves detailed specs and evidence to authorized on-demand
fetches.

`SubAgentPool` remains the child-runtime adapter and retains semantic
delegation limits such as depth, fan-out, and tool budgets. Scheduler-owned
requests do not acquire the pool's machine-capacity semaphore, so resource
contention queues at the global scheduler. Standalone compatibility paths may
continue to use the pool directly and do not claim daemon guarantees.

The session projection adds bounded summaries for the durable run tree, owned
worktrees, and run groups. Run depth is copied from `AgentRunRecord` by the
single projection adapter; callers never infer it from parent presence or
presentation nesting. Group summaries expose only the bounded turn/run owner
discriminator and optional session/turn identity. It is derived from the
authoritative stores and is safe to replay after reconnect or daemon restart; it is never a second
execution or control authority. The summary includes typed run/task identity,
status/control state, branch/base/result commit, validation, and
attention-required state while leaving prompts, mailboxes, transcripts,
reasoning, and full artifacts behind their existing durable handles.

The legacy numeric `TaskStore` alias, `Subagent*` events, and `task get` remain
read/control compatibility surfaces for older clients and standalone mode.
New daemon clients should prefer typed run IDs, `wait`/group joins, and push
notifications.

### Model Aliases (`src/agent/definition.rs:385`)

```rust
pub const MODEL_ALIAS_FRONTIER: &str = "tier.frontier";
pub const MODEL_ALIAS_WORKHORSE: &str = "tier.workhorse";
```

### SubAgentRequest (`src/agent/worker.rs:82`)

```rust
pub struct SubAgentRequest {
    pub task_id: u64,
    pub child_instance_id: String,
    pub originating_turn_id: Option<String>,
    pub run_id: Option<codegg_core::identity::AgentRunId>,
    pub prompt: String,
    pub agent: String,
    pub parent_id: Option<String>,
    pub parent_run_id: Option<codegg_core::identity::AgentRunId>,
    pub denied_tools: Vec<String>,
    pub allowed_paths: Vec<String>,
    pub description: String,
    pub depth: usize,
    pub max_tool_calls: Option<usize>,
    pub parent_model: Option<String>,
    pub workspace_root: Option<PathBuf>,
    pub workspace_id: Option<codegg_core::workspace::WorkspaceId>,
    pub workspace_locks: Option<Arc<codegg_core::workspace_services::WorkspaceLockTable>>,
    pub parent_sandbox_profile: Option<codegg_core::approval::SandboxProfile>,
    pub sandbox_profile: Option<codegg_core::approval::SandboxProfile>,
    pub process_admission: Option<crate::tool::process_admission::SharedProcessAdmission>,
    pub writer_fence: Option<crate::tool::writer_fence::SharedWriterFence>,
    pub remote_execution:
        Option<std::sync::Arc<crate::core::remote_execution::RemoteExecutionBinding>>,
}
```

`run_id`/`parent_run_id` carry typed durable run identity;
`workspace_locks` is shared with the owning turn when the child runs in the same
workspace; `parent_sandbox_profile` is the parent-turn ceiling the child is
narrowed against and can never broaden, and a `FullHost` request under a
constrained parent fails closed. `child_instance_id` is the delegated child's
own instance identity (the worker fills a fresh UUID when it is empty) and
`originating_turn_id` is the turn the child was dispatched from;
`process_admission` and `writer_fence` carry the scheduler-bound process
admission and checkout-writer authorities the child executor was given.
`remote_execution` carries the remote workspace binding for a child of a remote
turn; a remote child with a local `workspace_root`, and specialized agents on a
remote workspace, are refused.

### SubAgentReport (`src/agent/worker.rs:31`)

```rust
pub struct SubAgentReport {
    pub summary: String,
    pub files_examined: Vec<String>,
    pub commands_run: Vec<String>,
    pub findings: Vec<SubAgentFinding>,
    pub next_steps: Vec<String>,
    pub confidence: Option<String>,
}
```

### ModelRouter (`src/agent/router.rs:22`)

Routes by task complexity (Simple/Medium/Complex) based on tool name and
prompt content keywords. Configured via `auto_route_models`,
`small_model`, `medium_model`, `model`.

### ExecutionPolicy (`src/agent/policy.rs:12`)

Per-turn configuration derived from `ResolvedModelProfile`. Controls
context window, compaction threshold, reserved output tokens, max
parallel tools, tool exposure mode (Full/Curated/MinimalWithDiscovery),
and disabled tools. It has 13 fields; see
`src/agent/policy.rs:12` for the full listing.

### ToolExposureMode (`src/agent/policy.rs:5`)

```rust
pub enum ToolExposureMode {
    Full,                  // All tools (default for unknown models)
    Curated,               // Frontier/reviewer: core + specialized
    MinimalWithDiscovery,  // Fast/fragile/local: core + tool_search
}
```

Coding-oriented profiles preserve a complete native loop: inspect/search,
edit/create, controlled command execution, supervised test verification, and
context-artifact recovery when registered. Goal and WorkPlan tools are
promoted from the policy-allowed deferred universe only when their host-bound
session state is active; WorkOrder remains distinct from live task delegation.

### Capability & AgentCapabilitySet (`src/agent/tool_surface.rs:15`)

15 capability kinds: `FilesystemRead`, `FilesystemWrite`, `ShellReadonly`,
`ShellMutating`, `GitRead`, `GitWrite`, `NetworkResearch`, `Delegate`,
`ManageTodos`, `ManageGoals`, `ManageWorkOrders`, `Terminal`, `Image`,
`MemoryRead`, `PluginExecute`. The capability set is
monotonic and supports intersection for parent ceiling enforcement.

### AgentRegistry (`src/agent/registry.rs:697`)

Central registry separating declarative sources from resolved runtime
agents. API: `load_for_context()`, `get()`, `get_selectable()`,
`list_managed()`, `list_visible()`, `list_selectable()`,
`list_spawnable()`, `diagnostics()`, `source_stack()` and `axis_source()`.
The default startup agent is resolved by `find_default_agent()`. There is no
ambiguous `list()`: every projection names its own audience, so a consumer
that wants everything says `list_managed()` and a consumer that wants "what
the user may pick" says `list_selectable()`. `list_visible()` remains a
browse-only `!hidden` filter. Uses `BTreeMap` for deterministic iteration
order.

## Configuration Surface

| Config Key | Effect |
|------------|--------|
| `model` | Default model for all agents |
| `small_model` | ModelRouter simple-tier model |
| `medium_model` | ModelRouter medium-tier model |
| `auto_route_models` | Enable ModelRouter (default: false) |
| `agent.<name>` | Per-agent overrides (model, prompt, permissions, etc.) |
| `[advisor]` | Optional bounded second-model consultation; distinct from local `[tool_advisor]` ranking |
| `mode.<name>` | Mode definitions applied to matching agents |
| `compaction.*` | Compaction settings (mode, policy, thresholds) |
| `server.max_parallel_tools` | Override max parallel tool executions |
| `[context_policy]` | Context budget compaction settings |
| `[context_packer]` | Cache-aware context packing settings |
| `[model_profile.<model>]` | Per-model profile overrides |
| `EMERGENCY_DEFAULT_MODEL` | Hardcoded fallback when no model configured |
| `CODEGG_ROUTING_DISABLE=1` | Kill switch for command routing |

## Existing managed read-only delegated placement (A002)

`task.spawn` and each `task.spawn_many` child may request
`placement=existing_managed_read_only` with that child's exact `worktree_id`.
The scheduler resolves the ID against the durable project/repository and
workspace binding, rejects active sessions/jobs and any non-clean or
non-`Ready` worktree, then takes an exclusive run-owned lease. The child root,
allowed path and workspace identity are rebound to the selected checkout. Its
effective tool registry retains only `read`, `list` and `glob`, and task
delegation is disabled so the child cannot widen that surface. The lease's
generation is released on completion, cancellation, or a pre-dispatch failure;
the checkout itself is retained. This contract excludes arbitrary external
processes running as the same OS user and does not permit concurrent readers.

The task tool keeps `auto` as the default. Its placement guidance recommends a
new isolated checkout for independent edits, and the existing-checkout mode
only when the caller has an exact managed worktree ID for inspection. The
serialized shared mode remains restricted and denies process-class tools. The
spawn response states the selected mode's rationale; this explanation grants
no additional authority and never implies Cargo cache or shared-target reuse.

## Background job continuation (M003)

`src/agent/job_notification_recovery.rs` drives M001 generic job notices at
safe turn boundaries through `follow_up.rs::inject_pending_notifications`
(exact owning session only; no cross-turn injection; no stale sender for
ended turns; no synthesized user utterance; completed turns are never
reopened). Three dispositions: `notify_only` (default — durable attention
event, next turn may inspect/consume, zero model tokens spent by delivery),
`resume_owner` (explicit opt-in via `on_complete` — one single-use lease per
logical terminal, consumed exactly once under duplicate terminals and
concurrent frontends, within TTL and wake budget), `suppress`
(cancelled/archived — audit/inspect only). The lease binds immutable
session/turn/principal/workspace ancestry plus the authorized mode; user
cancel, expiry, revocation, or owner mismatch suppresses it before any
invocation. No recursive `AgentLoop::run()` from scheduler callbacks and no
competing inference queue: M003 consumption only authorizes one bounded
continuation at the next user-authorized turn; without C002 it never
auto-spends inference on an idle turn. Delivery states
`Pending → SessionEventCommitted → AvailableToOwner/ResumeQueued →
Consumed/Expired/Suppressed` are queryable via
`JobNotificationService::delivery_state`. Crash at persist/append/ack/claim
boundaries reconstructs without duplicate inference (confirm-then-mark,
mark-then-consume, consume-then-ack are separate durable steps).

C002 adds the opt-in idle leg without changing the marker above: a
host-trusted `ContinuationGrant` (migration v77) plus an exactly-once
`idle_continuation` intent (`UNIQUE(notice_id, grant_id)`) authorizes at most
one bounded owner turn while idle. A model `resume_owner` without a grant
stays notify-only for idle (legacy leases never auto-resume); the accepted
turn id + cause persist before dispatch, and ambiguity after provider start
becomes `needs_attention` (never replayed). Only host-authored compact
refs enter authorized context; `on_complete` copy in tool descriptions names
the grant requirement.

C004 (delivery slice) publishes the durable terminal to live frontends
without waiting for the next turn: the daemon-owned fanout emits one
persisted, session-scoped `CoreEvent::BackgroundJobCompleted` per logical
terminal immediately after the notice commits, replayable on reconnect and
restart with the identical notice id/status. Delivery spends zero model
tokens. C005 (ADR-0031, accepted) wires the authenticated resume the
slice left blocked: host-approved grants through daemon request
authority plus the daemon-internal delegated entry, so a granted terminal
admits exactly one canonical owner turn while idle; ungranted and legacy
rows stay notify-only (see `architecture/jobs.md` and
`architecture/authorization.md`).

## Invariants & Gotchas

### Progress recovery keys on the whole call, never the tool name

`RecoveryController::detect` (`src/agent/progress_recovery.rs`) classifies a
tool observation into an `IncidentKind` and provides bounded guidance
(`Nudge` → `Correct` → `RestoreBasePalette` → `Replan`). Repetition alone does
not terminate a turn: observations without a correlated state revision and
complete-work signal are `Unknown`, not confirmed stagnation. Configured
`ExecutionLimits` caps, goal limits, typed progress-recovery termination,
cancellation and policy outcomes remain terminal authorities. No production observation path currently emits
affirmative `ConfirmedStagnation`; adding one requires trustworthy state and
completeness evidence.

- **Every incident is keyed on `action_key()`** — canonical tool *plus*
  normalized-argument fingerprint. There is deliberately no tool-name-only
  check, and that holds for `EquivalentError` too. Two earlier arms violated
  it, both keyed on `canonical_tool` alone. The first was `ShortCycle`, which
  fired exactly when the same tool was reached for again with *different*
  arguments — reading a second file, running a second grep — so it climbed the
  whole ladder and killed the turn. The second was `EquivalentError`, which
  compared tool *plus* error class, so a model bisecting a build failure ran
  five different commands, saw the same `tool_error` class five times, and was
  terminated for work it had never repeated. Both are gone. Repeated *work* is
  `ExactRepeat` / `EquivalentResult` / `EquivalentError`, keyed on the whole
  call.
- **A successful read-only call this turn has never made is `NewEvidence`.**
  Novelty is a fact, not a heuristic: it cannot be a repeat, so it must never
  be escalated, and it resets `recoveries`/`transitions`. Reading a dozen
  different files, or alternating reads and bash, is progress. Novelty is
  derived from history; there is no `new_evidence` field to set.
- **A successful mutating or process-class call carries no progress signal
  on its own.** `state_changed` is the only such signal and it needs a drained
  file-change bus event, which nothing emits for process execution. Crediting
  those calls unconditionally would credit every step a looping model takes.
  Widening this requires a per-tool state-change observation, which does not
  exist yet.
- **Ladder state belongs to one incident.** A detected incident whose
  `action_key()` differs from the tracked one starts at `Nudge` instead of
  inheriting a count the model has already climbed. Without this, unrelated
  failures accumulated into a terminal stall, and a model that fixed its
  problem mid-sequence was terminated for the failures that preceded the fix.
  Recovery counts saturate for bounded diagnostic guidance; they do not become
  terminal authority without affirmative stagnation evidence.

Error *wording* is deliberately not part of any key: the argument fingerprint
already says which work a call is, and letting phrasing into the key would make
classification unstable across two ways of reporting the same failure.

`EffectClass` must be populated for the novel-read rule to apply; the loop
reads it from the tool's contract (`src/agent/loop.rs`). `None` means the
registry has no entry for that tool name — *unknown*, never read-only, matching
`ToolEffectClass`'s own conservative default. A `ProgressSignal` variant with
no producer is not a hook for a future signal; `ChildAdvanced` sat permanently
`false` at the only construction site and was removed rather than left to read
as supported. A configured `ExecutionLimits::max_turns` remains an opt-in outer
cap, not this ladder; with none configured, only typed stop signals,
cancellation and policy outcomes terminate the run.

### Session transcript persistence

A completed run is written to the session transcript so reloading the session
reproduces the conversation instead of replacing it with whatever imports left
behind.

- `src/agent/transcript.rs::build_turn_transcript` is the pure projection:
  the run's prompt plus the assistant's text, reasoning, and tool calls
  (with outputs and status) as ordered parts. Consecutive text deltas merge
  into one part; a tool call closes the open text so the reply reads in the
  order it was produced.
- `turn_completion.rs::persist_turn_transcript` runs once per `run_inner`,
  **after** goal continuation has folded autonomous follow-ups into
  `all_events` — otherwise the stored reply would be only the first provider
  pass.
- Every failure is logged and swallowed. The run has already succeeded; a
  transcript write is bookkeeping and must not turn a completed turn into an
  error.
- `MessageData.role` is what keeps a text-only reply from reloading as the
  user's own words. It is optional and absent on pre-existing rows and
  compatibility imports, so readers still fall back to inferring role from
  parts.
- A subagent or other synthetic transcript has no `session` row;
  `append_batch` returns `Ok(None)` rather than failing the foreign key.
  Their output stays in the run journal.
- The TUI never writes this. `set_message_store` refuses in
  `AppMode::RemoteCore` — the daemon owns durable storage.

### Delegated-run transcript capture (in execution)

A durable delegated run's transcript is the parent's window into what the
child did. The window is only useful while the child is still running, so the
capture happens **inside** the agent loop, not in a batch after the run.

- `src/agent/transcript_capture.rs` owns the sink. `AgentRunTranscriptCapture`
  is the loop's contract: one `TranscriptCheckpoint` per semantic moment.
  `StoreTranscriptCapture` is the store-backed implementation and the only
  writer; every body reaches the durable store through
  `AgentRunTranscriptStore::append`, so write-time redaction and both bounds
  apply to a live capture exactly as they applied to the batch it replaced.
- The loop holds `Option<Arc<dyn AgentRunTranscriptCapture>>`. It is `None`
  for every turn that is not a durable delegated run, so an ordinary turn
  records nothing and behaves identically. `src/agent/worker.rs` installs the
  sink with `set_transcript_capture` before the run starts.
- There are exactly **three** seams, and each is a semantic boundary rather
  than a stream event:
  - the provider response is complete → the model's assistant message for
    that turn (once per response, never per text delta, never the provider's
    private reasoning);
  - the loop has accepted the structured calls → one `ToolCall` row per
    logical call, **before** any tool runs, so a reader sees a call that is
    still pending;
  - the loop has delivered the result to the model → one `ToolResult` row
    carrying the redacted, bounded text the model received and the tool's
    actual outcome.
- **Nothing here can fail the delegated work.** A write failure is logged and
  remembered as a recording failure; the child's execution is untouched, and
  a failed write is never reported as an absent transcript.
- A failed or cancelled child keeps the observations it had already made:
  they were committed during the run. The failure itself is classified
  (`classify_delegated_failure`) and written as the last `TerminalNote`,
  naming its class.
- A call the child never executed stays a call with no result. Nothing
  fabricates an outcome, and one logical call is one row per recorded attempt.

`scripts/check_delegated_transcript_store.py` enforces the seams exist and
that the post-run batch reconstruction stays gone; its `--self-test` injects
each defect and proves the guard rejects it.

### Bounded run groups

`codegg_core::agent_run_group::AgentRunGroupService` coordinates at most 16
already-accepted direct child runs. Members are admitted independently by the
single scheduler; a group is not a workflow engine or a second resource
authority. `all` collects every terminal member, `any_successful` completes on
the first successful member, `first_completed` uses member order as the
deterministic tie-break, and `detached` returns after durable acceptance while
the group remains observable until all members finish. Cancellation is an
explicit persisted option for the `any_successful` and `first_completed`
policies. `spawn_many`, `status_group`, `wait_group`, and `cancel_group` are
bounded additions to the existing task tool; single `spawn` remains the
normal path.

The blackboard extends this same `task` surface with `board`, `claim`,
`release_claim`, and `request_handoff`. `board` returns an authorized bounded
group projection, stored claims/dependencies, and at most 16 handoff requests.
Its freshly assembled tool snapshot explicitly reports `snapshot_only` because
it has no replay cursor; consumers must use the existing projection stream
when stable replay continuity is required. Claim and release actions use the
M003 CAS contract. `request_handoff` appends a structured request and never
changes claim ownership; direct parent/child control remains in RunControl.

Active run loops subscribe to the bounded global event bus for group, terminal,
progress, worktree, claim, and durable result-evidence hints. A result hint
contains only a bounded relative changed-path list, commit ID, and typed
validation kind/status pairs from `AgentRunResult`; it is delivered only when
the paths overlap another member's active path claim. Unsupported path and
standalone test-job sources are marked unavailable. At each provider boundary
the loop emits at most 16 allowlisted same-session/same-group facts (8 KiB) in
a user message explicitly marked as untrusted data. Before dispatching a
provider-returned tool batch, the loop drains peer events again; if a new fact
or continuity gap arrived while the provider was in flight, it refuses the
whole batch and gives the model the observation before another action can be
chosen. This fence does not wake an idle session or serialize filesystem
writers. A broadcast gap or new process marks continuity unavailable; the
model can re-read the canonical board. Raw tool output, terminal prose,
prompts, and credentials are never promoted into system/developer instructions.

- **Singleton daemon**: Exactly one daemon per OS user. `AgentLoop` runs
  inside the daemon; it does not hold the daemon lock itself.
- **Workspace root is immutable**: `workspace_root` is captured at
  construction. Never derive from `std::env::current_dir()` mid-turn.
- **Sync registries**: `PermissionRegistry`, `QuestionRegistry` are
  synchronous (`fn`, not `async fn`). Register before publishing events.
- **Registration-before-publish**: When publishing `PermissionPending` or
  `QuestionPending`, register the responder first.
- **Tool call count is cumulative**: For hard limits. Goal accounting
  uses separate `unaccounted_*` deltas.
- **Recovery never expands tool surface**: Permission denial is typed
  separately from tool failure. No base-palette restoration on failure.
- **AgentLoop::run returns Vec<ChatEvent>**: Compatibility vector.
  `terminal_output()` exposes only bounded public text to finalizers.
  Reasoning deltas are never passed to specialized finalizers.
- **Agent files merge by default**: `replace = true` for full replacement.
  Markdown files are merge-only (no overlay flags).
- **TOML-only features**: `bash_permission`, `path_permission`, `replace`,
  `merge` keys only work in TOML format, not markdown.
- **`disable = true`** marks an agent disabled (Info diagnostic). It stays
  resolved and keeps its place in the management projection; see §Agent
  Resolution.

### Editing agents from the TUI (M004)

The `/agents` surface writes agent config through the same registry and the
same `document.v1` surface every other file uses — there is no second write
path, and the loader above is unchanged.

- **Three authorities, not three paths into one.** A **worktree** agent
  (`<checkout>/.codegg/agents/<name>.toml`) is inside the workspace and is
  edited under `DocumentScope::Workspace`. A **project** agent
  (`<primary checkout>/.codegg/agents/<name>.toml`) is outside the current
  workspace when the session runs in a managed worktree, so it is edited
  under `DocumentScope::ProjectAgent` — a daemon authority
  (`src/core/project_agent_authority.rs`) with its own root, its own
  per-project write gate, and a primary checkout resolved from the **catalog
  project's own durable record**, never from a caller-supplied path. A
  **global** agent (`<config>/codegg/agents/<name>.toml`) is outside every
  workspace and every project, so it is edited under
  `DocumentScope::GlobalAgent` — the third daemon authority
  (`src/core/global_agent_authority.rs`). The project and global scopes share
  the **narrower** allowed shape: a bare `<name>.toml`, one level,
  `[A-Za-z0-9_-]{1,64}`, with no LSP managed document. See
  `architecture/tui.md` § *Scope: three authorities*.
- **The global root is shared state, and the project root is
  project-shared.** `:wq` on a global agent changes what every project on the
  machine does; `:wq` on a project agent changes what every worktree of that
  project sees. That is why the scope is on screen (editor badge, `/agents`
  row badge, template header) rather than inferred from a path that reads the
  same at every scope.
- **Precedence is the registry's, unchanged.** The loader layers
  builtin → global → project → worktree, so a default carrying overrides at
  several scopes is defined by the innermost one. `/agents` presents the
  effective file.
- **Authorization is not yet tiered.** One daemon serves one OS user today, so
  an admin capability would be untestable theatre. The seam is recorded: when
  one daemon serves many agents, an admin capability must gate the global root
  resolution, and `DocumentScope` (already on the wire) is the discriminator.
- **Built-ins have no file.** `build`/`explore` are compiled into
  `generated.rs`. "Editing" one materialises an override; "restoring" drops
  that override and falls back to the compiled definition, which is exact
  because there is no saved copy to go stale. They cannot be deleted —
  deleting would only remove the override and leave the agent present. A
  built-in is global by construction (ADR-0078 R3), so its override and its
  `disable = true` flag are written at the global scope; the management
  surface offers a built-in **override** and **disable**, never a scope.
- **A save is the only thing that publishes.** `:wq` on an agent config
  triggers the daemon `AssetRefresh`, so a new agent appears in `/agents`
  without a second command. Nothing appears until the file is written.
- **Name validity is enforced at creation.** A name becomes a path segment,
  so `is_valid_agent_name` refuses anything outside `[A-Za-z0-9_-]` up to 64
  characters before the path is built.

## Testing

### Convergence coordinator (`src/agent/convergence.rs`)

The convergence vertical slice is application-owned and composes the durable
`ConvergenceStore` with `TaskTool`, `AgentRunStore`, and the existing event bus.
`task` actions `converge`, `convergence_status`, `convergence_decide`, and
`convergence_cancel` create one producer, wait for its authoritative terminal
result, then submit one fresh `verifier` run. The coordinator advances only
after durable state is persisted; terminal notifications are wake-ups and
reconciliation remains safe to repeat.

The verifier receives a bounded `VerifierEvidencePacket` assembled from
`AgentRunResult`, never producer transcript or hidden reasoning. Its host-side
denied-tool ceiling is intersected into the child request, so project agent
overrides cannot grant mutation, shell, delegation, permission, or goal
completion authority. A marked `Pass | Revise | Inconclusive` result is persisted
as semantic evidence only. The exact turn/run owner must explicitly choose
`accept`, `stop`, `escalate`, `repair`, or `replan`. Repair requires a terminal
successful clean result with complete same-repository worktree provenance and
seeds a new scheduler-owned run/worktree from its immutable result commit.
Replan uses the recorded original base or an owner-selected validated
last-clean result base. Both decisions advance one bounded cycle, remain
restart-safe through idempotency, and receive a fresh verifier. Accepting does
not merge Git or complete a goal.

M003 convergence defaults to two cycles, with a hard maximum of four and a
producer width ceiling of three (the current strategy is deliberately the
single-producer strategy). Creation-time wall-clock checks and repeated
result/verdict fingerprints exhaust rather than permit retry loops. Unknown
models remain `SoloPreferred`; `auto_convergence` is false by default and only
a configured `ConvergenceCapable` root model receives optional guidance. The
projection exposes remaining budget, selected terminal result, and finding
count; the result remains an explicit integration handoff and host goal
verification remains authoritative.

- Unit tests: `src/agent/mod.rs::tests`, `src/agent/registry.rs::tests`
- Integration: `tests/agent_loop/agent_loop_harness.inc` (extensive harness)
- Compaction: `tests/agent_loop/compaction.inc`
- Narrowest run:
  ```bash
  cargo test --test agent_loop -- compaction
  cargo test -p codegg --lib agent
  ```

## Related Docs

- [compaction.md](compaction.md) — context window compaction
- [model-adapters.md](model-adapters.md) — declarative model adapters
- [agent-tool-surface.md](agent-tool-surface.md) — resolved tool surface
- [provider.md](provider.md) — provider trait and registry
- [permission.md](permission.md) — permission system
- [goal.md](goal.md) — goal runtime for long-horizon work
- [scheduler.md](scheduler.md) — global admission scheduler

## Source Verification

Verified 2026-12-17 for lax provider inactivity defaults and stream-activity
liveness against `DEFAULT_PROVIDER_SETUP_TIMEOUT_MS`,
`DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS` and
`DEFAULT_PROVIDER_IDLE_TIMEOUT_MS` in `crates/codegg-config/src/schema.rs`,
`ChatEvent::StreamActivity` in `crates/codegg-providers/src/provider_core.rs`,
`shared_stream` in `crates/codegg-providers/src/wire.rs`, and
`stream_once_inner` and `stream_idle_timeout` in
`src/agent/provider_turn.rs`. Defaults are 1,800 s for setup, first event
and inter-event idle; activity restarts the active bound without visible
output. This supersedes the 300 s / 300 s / 180 s defaults in the 2026-12-16
entry below.

Verified 2026-12-16 for plan 006 execution autonomy against
`SubagentConfig` and `ExecutionConfig` in `crates/codegg-config/src/schema.rs`,
`ExecutionLimits` and `AgentLoop::new` in `src/agent/loop.rs`, `check_limits`
in `src/agent/turn_completion.rs`, `resolve_subagent_wall_clock_timeout_secs`
and `run_with_subagent_wall_clock_timeout` in `src/agent/worker.rs`, and the
legacy notification wiring in `src/tool/task.rs`.

Verified 2026-12-16 for provider-turn timeout and retry policy against
`ProviderTimeout`, `ProviderTimeoutPhases` and `ResolvedProviderTimeout` in
`crates/codegg-config/src/schema.rs`; `provider_timeout_bounds`,
`stream_idle_timeout`, `next_event_with_idle_timeout` and `retry_delay` in
`src/agent/provider_turn.rs`; and `RetryContext::for_provider_inference` /
`for_operation` in `crates/codegg-providers/src/retry.rs`. This supersedes
the fixed `MAX_ATTEMPTS` 3 and fixed timeout constants recorded in the
2026-10-06 and 2026-10-23 entries below.

Verified 2026-10-06 against source. Corrected: `AgentLoop` field count
32 → 34 (all 34 names now listed, `src/agent/loop.rs:86` — the count has
drifted again since; see the third pass below);
`SubAgentRequest` listing 11 → 16 fields (`src/agent/worker.rs:82` — also
drifted since; see the third pass below);
`Capability` 12 → 15 kinds (`src/agent/tool_surface.rs:15`); stale refs
`tool_surface.rs:14` → `:15`, `policy.rs:4` → `:5`,
`registry.rs:374` → `:377`, `ToolExposureMode`. Verified accurate:
`Agent` (18 fields, `definition.rs:78` — now 19; see the third pass below),
`AgentRuntimeKind` (6 variants,
`:30`), `AgentLoopState` (10 fields, `loop.rs:56` — now 11; see the third
pass below), `ExecutionLimits`
(3 fields, `loop.rs:70`), `SubAgentReport` (6 fields, `worker.rs:31`),
`ModelRouter` (`router.rs:22`), `ExecutionPolicy` (13 fields,
`policy.rs:12`), `EMERGENCY_DEFAULT_MODEL` (`:379`), `MODEL_ALIAS_*`
(`:374`), referenced test files.

Second pass (2026-10-06) against all of `src/agent/*.rs`,
`src/tool/task.rs`, `src/agent/builtins/generated.rs`, `assets/agents/*.toml`,
and the three referenced guard scripts:
- **`task` tool action set was stale.** It listed six ops; the schema enum at
  `src/tool/task.rs:799` had sixteen, and the four `convergence_*` plus four
  `*_group` ops were undocumented at the durable-run-control section even
  though the bounded-run-groups section described them. Rewrote the list from
  the enum and added the `wait_group` 30s clamp (re-anchored on 2026-10-23
  to `task.rs:1703`).
- "Where It Lives" listed `src/agent/loop.rs` twice (two rows); merged into
  one and annotated the verified `Agent` / `AgentRuntimeKind` shapes.
- Verified accurate: every `src/agent/*` path in the inventory table;
  `AgentLoop::run`/`run_inner` (`loop.rs:913`/`:923`);
  `TurnRunInput`/`DefaultTurnRuntime` (`turn_runtime.rs:84`/`:193`) and
  per-turn construction (`:725`); `AgentLoopServices`/`TurnLifecycle`
  (`coordinator.rs:44`/`:122`) with 6 `TurnPhase` variants (`:110`);
  `ResolvedToolSurface` (`tool_surface.rs:147`), `PromptCompiler`
  (`prompt.rs:338`), `ProviderTurnAdapter` (`provider_turn.rs:42`),
  `EventProcessor` (`processor.rs:5`), `SemanticRouter`
  (`semantic_router.rs:92`), `ModelRouter` (`router.rs:22`);
  `MAX_ATTEMPTS` 3 and the 1s/2s/4s / 30s-cap backoff
  (`provider_turn.rs:64`/`:66`/`:532-534`); `ExecutionLimits` defaults 100 /
  1,000,000 / 600s (`loop.rs:79-81`); 5-layer agent resolution and the
  `~/.config/codegg/agents` + `.codegg/agents` paths
  (`definition.rs:484-516`); `ExecutionLimits` header at `:70`; the
  compatibility re-export at `src/agent/compaction.rs:6`;
  `compact_if_needed` (`context_runtime.rs:827`); `ContextFrame`
  (`context_frame.rs:131`); `SubAgentPool`/`SubAgentSpawner`
  (`worker.rs:284`/`:752`) and the bounded `RunControlService::wait`
  (`run_control.rs:318`); `ProjectAssetSnapshot`/`AssetContext`/
  `AssetRefreshCoordinator` (`asset_snapshot.rs:34`, `asset_context.rs:82`,
  `asset_refresh.rs:130`); `MAX_GROUP_MEMBERS` 16 and
  `MAX_GROUP_WAIT_MS` 30,000 (`crates/codegg-core/src/agent_run_group.rs:20-22`);
  the four `TaskPolicy` wire names; `TaskStatePolicy` variants
  `SoloPreferred`/`ConvergenceCapable` (`schema.rs:105`/`:107`);
  `apply_semantic_routing` (`request_preparation.rs:691`) and its
  single call site (`loop.rs:846`); the absence of `src/agent/team.rs`;
  `Arc<ExecutionContext>` on `AgentLoopBuildInput`
  (`agent_loop_factory.rs:27`); the 10 built-in agents in `generated.rs`;
  and all three guard scripts, including that
  `check_daemon_cwd_usage.py` guards `core/**` plus `agent/turn_runtime.rs`
  and `agent/worker.rs` specifically.

Third pass (2026-10-23) against tree `12999178a` (static grep and file reads
only; no build or test run). The two earlier passes were written against a
2026-10-06 tree; several anchors had drifted.

Counts corrected:
- **`AgentLoop` has 42 direct fields, not 34.** The seven missing names are
  `scratch_scope`, `peer_observation_rx`, `peer_observation_session_id`,
  `peer_group_members`, `peer_claim_targets`, `peer_observation_seen`, and
  `peer_observation_gap` (`src/agent/loop.rs:90`). The list and the count are
  now complete and agree.
- **`Agent` has 19 fields, not 18.** The missing field is `git_read_only`
  (`src/agent/definition.rs:78`).
- **`AgentLoopState` has 11 fields, not 10.** The missing field is
  `reasoning_override` (`src/agent/loop.rs:55`).
- **`SubAgentRequest` has 21 fields, not 16.** The missing fields are
  `child_instance_id`, `originating_turn_id`, `process_admission`, and
  `writer_fence` (`src/agent/worker.rs:82`).
- **The `task` tool action set has 22 entries, not 16.** The schema enum is
  now `src/tool/task.rs:1278`; the six undocumented entries are
  `scratch_create`, `scratch_revoke`, `board`, `claim`, `release_claim`, and
  `request_handoff` (the last four are the blackboard surface, which the
  bounded-run-groups section already described).

Line anchors corrected:
- `AgentLoop` `loop.rs:86` → `:90`; `AgentLoopState` `loop.rs:56` → `:55`;
  `ExecutionLimits` `loop.rs:70` → `:74` and its defaults `loop.rs:79-81` →
  `:83-85` (the `Default` impl starts at `:80`).
- `AgentRegistry` `registry.rs:377` → `:378`.
- `EMERGENCY_DEFAULT_MODEL` `definition.rs:379` → `:390`;
  `EMERGENCY_DEFAULT_WORKHORSE_MODEL` `:382` → `:393`; `MODEL_ALIAS_*`
  `:374` → `:385`.
- `SubAgentPool`/`SubAgentSpawner` `worker.rs:284`/`:752` → `:312`/`:810`.
- `PromptCompiler` `prompt.rs:338` → `:317`; `ProviderTurnAdapter`
  `provider_turn.rs:42` → `:43`; `MAX_ATTEMPTS` `provider_turn.rs:64` → `:65`;
  the backoff helper is `backoff_cap` (`provider_turn.rs:467`), not
  `:532-534`.
- `TurnRunInput`/`DefaultTurnRuntime` `turn_runtime.rs:84`/`:193` → `:84`/`:235`;
  per-turn construction is `AgentLoopBuildInput` (`turn_runtime.rs:927`).
- `AgentLoopServices`/`TurnLifecycle` `coordinator.rs:44`/`:122` →
  `:44`/`:153`; the 6 `TurnPhase` variants are at `coordinator.rs:141`.
- `AgentLoop::run`/`run_inner` `loop.rs:766`/`:776` → `:913`/`:923`.
- `apply_semantic_routing` `request_preparation.rs:691` → `:703`; its single
  call site `loop.rs:846` → `:989`.
- `AssetContext` `asset_context.rs:82` → `:84`.
- The compatibility re-export is `src/agent/compaction.rs:7` (the file is
  7 lines; the `pub use` is the last one).
- 5-layer agent resolution and the `~/.config/codegg/agents` +
  `.codegg/agents` paths: `definition.rs:484-516` → `resolve_agents_with_context`
  at `definition.rs:495`.
- The 30s `timeout_ms` clamp is at `task.rs:1703` (`wait_group`) and
  `task.rs:1760` (`wait`); the 2026-10-06 entry's `task.rs:1101` is stale.

Also corrected:
- The "Narrowest run" block's `cargo test -p codegg --test compaction` was
  rewritten to the family form (`cargo test --test agent_loop -- compaction`);
  `compaction` is a member of the `agent_loop` family.
- "Where It Lives" gained the four agent-module rows that existed in the tree
  but were not listed: `src/agent/run_control.rs`,
  `src/agent/job_notification_recovery.rs`, `src/agent/convergence.rs`, and
  `src/agent/agent_loop_factory.rs`.

Verified accurate on 2026-10-23: `AgentRuntimeKind` (6 variants,
`definition.rs:30`); `SubAgentReport` (6 fields, `worker.rs:31`);
`ModelRouter` (`router.rs:22`); `ExecutionPolicy` (13 fields, `policy.rs:12`);
`ToolExposureMode` (`policy.rs:5`); the 15 `Capability` kinds
(`tool_surface.rs:15`); `ContextFrame` (`context_frame.rs:131`);
`compact_if_needed` (`context_runtime.rs:827`); the bounded
`RunControlService::wait` (`run_control.rs:318`);
`ProjectAssetSnapshot`/`AssetRefreshCoordinator` (`asset_snapshot.rs:34`,
`asset_refresh.rs:130`); `MAX_GROUP_MEMBERS` 16 and `MAX_GROUP_WAIT_MS` 30,000
(`crates/codegg-core/src/agent_run_group.rs:20-22`); `OrchestrationTier`
variants `SoloPreferred`/`ConvergenceCapable`
(`crates/codegg-config/src/schema.rs:105`/`:107`); `Arc<ExecutionContext>` on
`AgentLoopBuildInput` (`agent_loop_factory.rs:27`); the 10 built-in agents in
`generated.rs` (and 10 `assets/agents/*.toml`); and the absence of
`src/agent/team.rs`.

2026-12-17 — checked `src/tool/task.rs::format_durable_task_get`; the durable
snapshot reports `child_started`, `last_model_activity_age_secs` and
`no_progress_seconds`, and emits a no-progress warning for a non-terminal run
without a live loop after 60 s.

2026-12-17 — checked `src/tool/task.rs::group_member_progress`,
`member_progress_snapshot` and `format_group_summary`; `status_group` and timed-out
`wait_group` now print each member's `turn_count`,
`last_child_tool_call_age_secs`, `no_progress_seconds` and the same 60 s stall
warning used by `task get`.

2026-12-20 — checked R005 remote execution propagation against
`src/core/remote_execution.rs::RemoteExecutionBinding`,
`src/core/daemon_turns.rs` remote binding admission,
`src/core/session_runtime.rs::SessionRuntime`,
`src/agent/worker.rs::SubAgentRequest.remote_execution` and remote
registry/refusal paths, and the unconditional `set_cancel_receiver` wiring.

## Source verification

2026-12-24 — checked `src/agent/prompt.rs::{CompiledPrompt::prompt_cache_layout,
PromptCacheLayout}` and `src/agent/turn_runtime.rs::assemble_prompt_cache_request`
against the profile placement and legacy-fallback paths.
