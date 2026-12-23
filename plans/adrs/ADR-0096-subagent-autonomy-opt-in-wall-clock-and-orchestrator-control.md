# ADR-0096: Subagent autonomy, opt-in wall clock, and orchestrator control

Status: accepted — owner acceptance recorded 2026-12-15

Date: 2026-12-15
Accepted: 2026-12-15

Decision owners: repository owner (David Bowman)

Related specification sections:

- `plans/000-long-term-specification.md#16-durable-multilevel-agent-run-hierarchy`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Affected subsystem roadmaps:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md` — M006.

## Context

Delegated runs default to a 600 s wall-clock timeout that unconditionally clamps any configured or
requested budget; typical slow-provider subagent tasks need 20 to 45+ minutes or hours under
steering. Orchestrator visibility relies on durable terminal notifications, but the legacy
in-process path lacks a push notice, `continue` only handles recognized transient failures, and
there is no `/retry` command for a failed orchestrator turn when parent and child share a failing
provider. The owner chose: wall clock off by default with opt-in only; /retry retries the failed
orchestrator turn and shows failed subagents without automatically restarting them; the orchestrator
must be able to poll, steer, stop and restart subagents and always be notified of terminal states.

## Decision drivers

- No default wall-clock termination for subagents; timeouts only by explicit opt-in with safeguards.
- Every terminal subagent outcome is persisted and delivered to the orchestrator, even across
  orchestrator provider failure or restart.
- Orchestrator controls: poll/status/get, steer, stop/interrupt/cancel, restart/continue, including
  provider-timeout failures; no silent automatic restart.
- /retry exists for the failed orchestrator turn with failed-subagent visibility and stopped status.

## Considered options

### Option A — Off-by-default opt-in wall clock, durable notices, explicit control and /retry (chosen)

Remove the default timeout and unconditional wrapping. Accept a configured timeout only when the
owner explicitly sets config, or a per-spawn value supplied explicitly by the parent and above a
safety floor. Guarantee durable terminal notices on every path. Broaden restart to explicit recovery
of provider-timeout/deadline failures using recorded task context. Add /retry.

### Option B — Remove all wall-clock timeouts

Rejected: the owner asked to keep an opt-in option, carefully bounded.

### Option C — Keep the 600 s default and raise it

Rejected: still fails ordinary slow-provider tasks and repeats the reported failure.

### Option D — Auto-restart failed subagents from /retry

Rejected by the owner: /retry retries the orchestrator turn and surfaces failed subagents as
recoverable notices; it does not auto-restart children.

## Decision

Subagent wall-clock limits are off by default. A configured `wall_clock_timeout_secs: Option<u64>`
is opt-in; a per-spawn override is accepted only when explicitly supplied and at or above a declared
minimum floor, never inferred from parent/run budgets. Every terminal outcome (completed, failed,
cancelled, timed out, provider failure) persists a durable notification and guarantees delivery to
the orchestrator at the next turn admission, including after orchestrator retry/follow-up. Task
actions remain the control surface; `continue`/restart recovers failed runs including
provider-timeout/deadline failures, creating a new attempt from the recorded task and controls
without duplicating concurrent live attempts, and is explicitly parent-initiated. /retry is a
daemon-owned command that retries the last failed orchestrator turn, retains and displays stopped
status and failed-subagent notices, and does not restart children. The TUI displays a stopped
status for failed turns/subagents.

## Consequences

### Positive

- Long subagent work is no longer killed by default; orchestrator can see and manage failures.
- Parent provider failures have a recovery path with correct visibility.

### Negative

- Runaway subagents require explicit orchestrator/user cancellation when wall clock is off.
- Additional durable notification and retry command surfaces must be tested across restart.

### Neutral or deferred

- Automatic subagent restart and hierarchical restart policies are out of scope.

## Compatibility and migration

Existing configs that omit the key now mean no timeout; explicitly set values still apply. Existing
recorded runs and notifications remain readable; additive notification fields are optional. Task
tool descriptions and docs are updated to the new semantics. No destructive migration.

## Security and reliability implications

Restart preserves the child's recorded tools, workspace paths, sandbox, worktree and model authority
and does not widen permissions. Parent-only ownership checks remain. Notification dedup prevents
repeated injection. /retry uses existing turn-admission authorization and cannot create a new
session authority. Cancellation remains prompt.

## Verification

Tests for default no timeout, config opt-in, per-spawn floor refusal, timeout failure notice,
notification persistence/delivery when orchestrator fails and later retries, restart of a
provider-timeout child, no auto-restart by /retry, stopped-status display, task action ownership
and duplication guards; live OpenScale subagent/orchestrator runs.

## Acceptance record

Accepted by the repository owner (David Bowman) on 2026-12-15 under work order 2, after the owner answered the design questions: wall-clock timeout opt-in only, off by default; /retry retries the failed orchestrator turn and shows failed subagents without auto-restarting them; all terminal outcomes are reported. Acceptance authorizes M006 together with ADR-0098.

## Supersession

None.

## Source verification

Verified 2026-12-15 against `crates/codegg-config/src/schema.rs`, `src/agent/worker.rs`,
`src/tool/task.rs`, `src/agent/task_tool_runtime.rs`, `src/core/daemon_bootstrap.rs` and
`src/agent/follow_up.rs` at `7d6ecfe39`.
