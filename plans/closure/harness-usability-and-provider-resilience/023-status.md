# Harness Usability and Provider Resilience Milestone 023 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/023-subagent-progress-diagnostics-and-stall-warning.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Accepted ADR: `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`.

Repository baseline reviewed: `faf52b3c6`.
Implementation commit: `0d0034891` (M020–M023 implementation).
Live acceptance at clean `f979659ba`: WP C iteration 4 receipt
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-4/`.

## 1. Executive finding

Milestone 023 is closed. `format_durable_task_get` reports `child_started`,
`last_model_activity_age_secs`, `no_progress_seconds`, `last_child_tool_call` and a
`No progress warning` when a non-terminal, non-live child has made no visible progress for
60 s. The iteration-4 report does not repeat the iteration-3 'running with no progress signal'
finding for `task get`: it records the `task get` output as very rich, with counters,
heartbeat, `no_progress_seconds`, `turn_count` and `last_child_tool_call`. The report still
records P2 gaps for `status_group`/`wait_group` member counters and for a peer-observation
round trip; those are successor items.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| `task get` reports whether the child started | `src/tool/task.rs::format_durable_task_get` computes and renders `child_started`; JSON field present | pass | Derived from live, transcript, tool-call or started evidence |
| Reports model-activity and no-progress ages | `last_model_activity_age_secs` and `no_progress_seconds` from newest visible message and transcript/start time | pass | Rendered and in JSON |
| Warns on a stall | `no_progress_warning` fires at 60 s for a non-terminal, non-live, absent-transcript child; tests cover warning/no-warning cases | pass | Never cancels or fails the run |
| Iteration-4 report confirms the task snapshot is informative | Iteration-4 `agentfindings.md` §1 item 9, §3 P3 task item, §4 `task get` row | pass | Counters, heartbeat, no-progress, turn count and last tool call |
| Clean full live receipt | Iteration-4 `verdict.txt` | pass | Wall 6,094,533 ms; 298 ledger rows; zero failed/timeout/stop lines |

## 3. Production implementation evidence

- `src/tool/task.rs::format_durable_task_get`: computes `child_started`,
  `last_model_activity_age_secs`, `no_progress_seconds` and `no_progress_warning`; renders
  `Child started`, `Last model activity`, `No progress` and the warning.
- `src/tool/task.rs::no_progress_warning`: returns the warning only for a non-terminal,
  non-live, non-present-transcript child beyond the 60 s threshold.
- Focused snapshot and stall-warning tests passed.

## 4. Verification executed

```bash
cargo test -p codegg --lib -- task
cargo test -p codegg --lib -- no_progress
scripts/verify.sh quick
```

- Iteration-4 verdict: submitted `2026-12-17T13:53:23Z` at clean `f979659ba`, terminal
  `2026-12-17T15:34:58Z`, wall 6,094,533 ms, `ttfs_ms=19000`, `admission_status=completed`,
  298 ledger rows at `deepseek/deepseek-v4.1-flash` with effort `max`, `unrecovered_failed_rows=0`,
  `final_ledger_outcome=ok`, `timeout_log_lines=0`, `stop_log_lines=0`, `LEAK_FILES=none`,
  and `agentfindings.md` at 36,569 bytes (sha256 `22ba4ae0...`).
- Iteration-4 report §1 item 9 and §3 P3 task item record `task get` as very informative
  with counters and no-progress ages.

## 5. Invariant review

- `durable_get_snapshot` still degrades unavailable reads to nulls rather than failing `get`.
- `wait` still returns the snapshot on timeout and remains bounded by `timeout_ms` (max 30 s).
- No state transition or cancellation behavior changed; the warning never kills a run.

## 6. Failure and recovery review

A cancelled child still reports its cancelled status and recorded result; a restart
re-derives the snapshot from durable rows.

## 7. Migration and compatibility review

No storage, wire or schema change; three JSON snapshot fields were added additively.

## 8. Security review

The snapshot still excludes the system prompt and internal ids beyond existing fields; no
authority change. Receipt key-leak audit `LEAK_FILES=none`.

## 9. Documentation and operations

- `architecture/agent.md` records the snapshot fields and stall-warning contract with dated
  source verification.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| `status_group` and a timed-out `wait_group` report only `running` with no per-member counters, heartbeat or no-progress ages | medium | Successor task-group diagnostic item (recorded for M032+) |
| A peer-observation message interrupts a child response and costs an extra `task board` round trip | medium | Recorded from iteration 4; not corrected by M023 |
| Other iteration-4 P0–P3 findings | high/low | Tracked as successor correctives M024+; Plan 009 active for WP C iteration 5 |

## 11. Roadmap disposition

Milestone 023 is closed and the roadmap row is marked closed. Plan 009 remains active for
iteration 5.

## 12. Registry updates

- `plans/registry.md`: milestone row 023 marked closed with this closure record; subsystem row
  and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 023 marked
  closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `0d0034891` (implementation), `src/tool/task.rs`, and the
iteration-4 receipt under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-4/` (`verdict.txt`, `agentfindings.md`).
