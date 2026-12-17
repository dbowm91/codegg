# Harness Usability and Provider Resilience Milestone 032 — Task group progress diagnostics

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/032-status.md`
Repository baseline: `fb9b29a60`
Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md#26-reliability-and-recovery`
Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
Original plan: `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
Primary class: capability

## 1. Objective

Include per-member progress in `status_group` and timed-out `wait_group` output: turn count, last child tool-call age, no-progress age and a stall warning.

## 2. Why this corrective is ready

WP C iteration 4 `wait_group` timed out with both members merely `running`; `status_group` printed the same three lines, so the parent could not distinguish a stuck child from a busy one.

## 3. Current implementation evidence

- `src/tool/task.rs::format_group_summary` prints group status, member counts and per-member status only.
- `format_durable_task_get` already computes `turn_count`, `last_child_tool_call_age_secs`, `no_progress_seconds` and `no_progress_warning` per run.

## 4. Invariants that must not regress

- Group wait bounds, timeout semantics, member ordering and terminal notices.
- Per-member diagnostics reuse the same snapshot logic as `task get`.

## 5. Scope

In: group summary informational fields only.
Out: changing waits, scheduling, cancellation or stall thresholds.

## 6. Required production changes

- Extract/reuse the per-run diagnostic snapshot in `task.rs` for group members and print `turn_count`, `last_child_tool_call_age_secs`, `no_progress_seconds` and the existing stall warning in `format_group_summary`.

## 7. Ordered work packages

1. Factor the member diagnostic calculation.
2. Extend `format_group_summary` and add a focused group-summary test with a non-progressing member.

## 8. Failure, cancellation, restart, contention semantics

Unchanged; a missing transcript store still prints the existing unknown fields.

## 9. Compatibility and migration

Additive output lines.

## 10. Required tests

`task` group summary tests.

## 11. Required verification commands

```bash
cargo test -p codegg --lib tool::task
```

## 12. Documentation updates

`architecture/agent.md` dated verification note.

## 13. Acceptance criteria

`wait_group` timeout and `status_group` include the per-member progress counters and stall warning when applicable.

## 14. Stop conditions

Report if the group formatter cannot reach transcript access without widening authority.

## 15. Closure evidence required

Focused task tests and the clean iteration-5 receipt.

## 16. Handoff notes

Keep defaults bounded (existing 20-line transcript tail, no new polling).
