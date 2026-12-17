# Harness Usability and Provider Resilience Milestone 032 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/032-task-group-progress-diagnostics.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`. Repository baseline reviewed: `fb9b29a60`. Implementation commit: `2641db10c` (M024–M032). Live acceptance: WP C iteration 5 receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-5/` at clean `2641db10c`; iteration 5 ended on a terminal provider `stream_interrupted` error after 260 ledger rows and wrote no `agentfindings.md`, so focused tests and observed run artifacts are the evidence source.

## 1. Executive finding

Milestone 032 is closed. `status_group` and timed-out `wait_group` (and group creation) now report per-member `turn_count`, `last_child_tool_call_age_secs`, `no_progress_seconds` and the same 60 s stall warning used by `task get`. Focused `tool::task` tests passed (32). The live iteration-5 run did not leave a group summary in its artifacts; the behavior is covered by focused tests.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Group summary reports per-member turn count | `src/tool/task.rs::group_member_progress`/`member_progress_snapshot`; `format_group_summary` prints `turn_count`; unit test asserts `turn_count=2` | pass | Focused tests |
| Reports last child tool age and no-progress seconds | Member progress fields from the transcript window and run start; unit test asserts both | pass | Focused tests |
| Stall warning matches `task get` | `no_progress_warning` threshold 60 s used per member; unit test asserts warning/no-warning | pass | Focused tests |
| Create/status/wait paths all use it | `group_member_progress` called in create, `status_group` and both `wait_group` outcomes | pass | Focused tests |

## 3. Production implementation evidence

- `src/tool/task.rs`: added `GroupMemberProgress`, `group_member_progress` and `member_progress_snapshot` (bounded transcript window, live-attach check, run-start fallback, `no_progress_warning`); `format_group_summary` now takes progress and prints per-member counters and warning; call sites in create, status_group and wait_group updated; unit test `group_summary_reports_per_member_progress_and_stall_warning` added.

## 4. Verification executed

```bash
cargo test -p codegg --lib tool::task   # 32 passed
scripts/verify.sh quick                 # passed
```

## 5. Invariant review

- The stall warning never cancels, fails or transitions a run.
- Missing transcripts or stores degrade to `unknown` counters rather than failing group status.
- Wait timeouts remain bounded by `timeout_ms` (max 30 s).

## 6. Failure and recovery review

A missing transcript store or unreadable run yields `unknown` for the counters and no warning; a terminal member never warns; live-attached or recently active members never warn.

## 7. Migration and compatibility review

Additive per-member fields/lines in group summary text; no schema or wire change.

## 8. Security review

Only bounded transcript-window metadata (turn counts, tool-call age) is read; no system prompt or payload is exposed in the group summary.

## 9. Documentation and operations

- `architecture/agent.md` carries a dated 2026-12-17 verification note naming `group_member_progress`, `member_progress_snapshot` and `format_group_summary`.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| Group summaries were not re-exercised in iteration 5 before the provider failure | low | Focused tests cover; no iteration remains under the five-run cap |
| Cross-milestone deferred iteration-4 P2/P3 findings | low–medium | Listed in `009-status.md` §10 |

## 11. Roadmap disposition

Milestone 032 is closed and the roadmap row is marked closed. Plan 009 closes with a documented 5-iteration stop in `plans/closure/harness-usability-and-provider-resilience/009-status.md`; deferred iteration-4 P2/P3 items are listed there in §10.

## 12. Registry updates

- `plans/registry.md`: milestone row 032 marked closed with this closure record; subsystem row and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 032 marked closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `2641db10c` (implementation and focused tests) and the WP C iteration-5/iteration-4 receipts under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/`.
