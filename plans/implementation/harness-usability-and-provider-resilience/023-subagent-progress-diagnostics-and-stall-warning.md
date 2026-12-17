# Harness Usability and Provider Resilience Milestone 023 — Subagent progress diagnostics and stall warning

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/023-status.md`
Repository baseline: `faf52b3c6`

Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Applicable ADRs:

- `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`

Original plans and closures:

- `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
- `plans/closure/harness-usability-and-provider-resilience/019-status.md`

Primary class: capability

## 1. Objective

Let a parent distinguish "still thinking" from "never started" by reporting whether the child
started, its last model activity, and how long it has made no progress, and warn on a stalled wait.

## 2. Why this corrective is ready

WP C iteration 3 at clean `2d3f0a683` spawned the `research` agent and saw, across three
30-second waits, `Status: running`, `Heartbeat: 33s/68s/210s ago`, `Last child tool call: none`,
`transcript_state: absent` and `Live attached: false` while its three evidence children actually
executed 4/15/17 tool calls. The task durability surface has transcript, tool-call, heartbeat and
job data, but no start marker, no model-activity age, no no-progress age and no stall warning.

## 3. Current implementation evidence

- `src/tool/task.rs::durable_get_snapshot` computes `transcript_state`,
  `last_child_tool_call`, `turn_count`, `heartbeat_age_secs`, `live_attached` and
  `job_state`, but not `child_started`, `last_model_activity` or `no_progress_seconds`.
- `src/tool/task.rs` `action == "wait"` timeout returns `Timed out: true\n{snapshot}` with no
  stall warning.
- The iteration-3 research run's own transcript has no rows (its evidence children own the tool
  calls), so `transcript_state: absent` is accurate for the run but is not explained as "started,
  no visible progress".

## 4. Invariants that must not regress

- `durable_get_snapshot` still degrades unavailable reads to nulls rather than failing
  `get`; it never exposes system-prompt rows or internal ids beyond existing fields.
- `wait` still returns the same snapshot on timeout and remains bounded by `timeout_ms` (max 30 s).
- Terminal runs keep their existing terminal guidance; losing a transcript to a cancelled child
  still reports the recorded cancellation; no new persistence or schema change.
- No state transition or cancellation behavior changes.

## 5. Scope

In scope: compute `child_started`, `last_model_activity_age_secs` and
`no_progress_seconds` in the durable snapshot; render them in the text; add a stall warning line
when a non-terminal run has no visible progress beyond the threshold (60 s) and no live attach;
include the warning in `wait` timeouts through the snapshot; focused tests.

Explicitly out of scope: auto-failing a stalled run, a new `stalled` lifecycle state, a new
`task list` action (the existing `board` action lists runs), and emitting a model-start
transcript row at spawn.

## 6. Required production changes

- `src/tool/task.rs::durable_get_snapshot`: track the newest visible model message age and
  newest visible transcript entry age; derive `child_started` from started/transcript/live/tool
  evidence; add `no_progress_seconds`; render the new lines and a stall warning when
  applicable; add JSON fields.
- Tests in `src/tool/task.rs`.

## 7. Ordered work packages

### Work package A — Snapshot fields and stall warning

Acceptance evidence: a non-terminal run with no transcript and no live loop beyond 60 s reports
`Child started` and a `No progress warning` line; a run with a recent model message or tool
call reports its age and no warning; existing snapshot tests still pass.

## 8. Failure, cancellation, restart, contention semantics

Unchanged: no state transition is added and a stall warning never cancels or fails a run. A
cancelled child still reports its cancelled status and recorded result; restart re-derives the
snapshot from durable rows.

## 9. Compatibility and migration

No schema or wire change; new JSON fields are additive and `text` keeps existing lines.

## 10. Required tests

- `src/tool/task.rs`: `snapshot_stall_warning_reports_no_progress`, and update
  `durable_get_orders_recorded_first_and_filters_system_prompt` for the new fields.

## 11. Required verification commands

```bash
cargo test -p codegg --lib -- task
python3 scripts/check_comment_budget.py
scripts/verify.sh quick
```

## 12. Documentation updates

The `task` tool parameter description and `architecture/agent.md` if it lists the durable
status fields; append dated source verification.

## 13. Acceptance criteria

`task status`/`get`/wait-timeout output states whether the child started, when its last model
activity was, and how long it has made no progress, with a stall warning when applicable.
Focused tests and `scripts/verify.sh quick` pass.

## 14. Stop conditions

Stop and report if the snapshot cannot read model messages without exceeding its existing read
bound, or if adding fields breaks a `task` consumer test.

## 15. Closure evidence required

Focused tests and `scripts/verify.sh quick` pass; the next WP C iteration's research status
shows progress/stall fields and the warning on a stalled wait.
