# ADR-0098: Unbounded execution budgets with opt-in caps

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

`ExecutionLimits` defaults to 100 turns, 1,000,000 tokens and a 600-second timeout, and
`check_limits()` stops turns on them. These limits are not configuration-exposed except through
internal setters, and the work-order live run stopped a turn with an execution-budget message after
failing to write files. The owner wants agents to edit potentially thousands of files over many
hours, continuing through compaction, with no default caps. The prior contract also used
`max_turns` as an outer progress-recovery bound.

## Decision drivers

- No default turn, token or wall-clock cap for orchestrators or subagents.
- Preserve progress-recovery termination for genuinely stuck loops through typed progress/no-evidence
  signals rather than a default turn count.
- Make any cap opt-in through configuration, and keep compaction/continuation within one logical run.
- Do not silently disable explicit operator-configured caps.

## Considered options

### Option A — Optional execution caps, unbounded by default (chosen)

Make every `ExecutionLimits` cap an `Option` defaulting to None (no cap), expose opt-in
configuration keys, and rely on typed no-progress/irreversible conditions, cancellation and
provider errors for termination. If an operator configures a cap, enforce it consistently across
compaction/continuation of the same logical run.

### Option B — Raise defaults to very large values

Rejected by the owner: no default cap; large defaults still surprise long autonomous runs.

### Option C — Unbounded orchestrator, keep default child limits

Rejected: work order explicitly requires long-lived subagents too and subagent tasks routinely last
tens of minutes to hours.

## Decision

`ExecutionLimits` fields become optional caps with no default values. Turn stopping occurs only
for explicit failures, cancellation, typed progress-recovery stop conditions, or an operator-set
cap. Operator configuration may set `max_turns`, `max_tool_calls`, `max_tokens` and a
wall-clock timeout for a run; when set, the cap is tracked across compaction and continuation so
compaction does not reset or evade it. Subagent child-total caps remain opt-in and unset by
default. Documentation and `architecture/agent.md` retire the default max-turns outer bound and
describe the typed progress signals instead. Existing `is_budget_stop_reason` behavior remains for
configured caps and is rendered accurately when triggered.

## Consequences

### Positive

- Long multi-hour, multi-compaction tasks complete without artificial budget stops.
- Operators who need caps can configure them explicitly.

### Negative

- A stuck but non-repeating agent must be stopped by cancellation or provider/error handling unless
  a cap is configured; progress recovery remains the main automatic guard.
- Tests relying on default 100-turn termination must be updated to configure caps explicitly.

### Neutral or deferred

- Provider billing-side quotas remain outside this decision.

## Compatibility and migration

Configuration schema gains additive optional cap fields; omitted means unlimited. Existing
`ExecutionLimits` callers using builder/setter methods keep compiling via additive conversions;
default construction changes semantics intentionally and is covered by tests. No storage migration
unless a durable per-run cap needs a new optional column/JSON field, which stays optional.

## Security and reliability implications

Removing default caps increases runtime duration and resource consumption by design; cancellation
and provider idle bounds remain the safety controls. Progress-recovery stop signals must remain
effective and tested so removing the turn-count bound does not permit infinite futile loops. Opt-in
caps stay enforceable across restarts where durable runs are resumed.

## Verification

Unit tests proving default limits never stop a turn on turn count/tokens/time; configured caps stop
at exact thresholds; compaction/continuation does not reset configured caps; progress-recovery
still stops repeated no-progress loops; config schema/example validation; live multi-hour OpenScale
run completes without budget stop.

## Acceptance record

Accepted by the repository owner (David Bowman) on 2026-12-15 under work order 2, after the owner answered the design question: no default cap, opt-in config only. Acceptance authorizes the execution-budget work of M006 only.

## Supersession

None.

## Source verification

Verified 2026-12-15 against `src/agent/loop.rs`, `src/agent/turn_completion.rs`,
`src/agent/progress_recovery.rs`, `src/agent/worker.rs`, `architecture/agent.md` and the
work-order execution-budget screenshot at `7d6ecfe39`.
