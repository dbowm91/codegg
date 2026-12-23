# Harness Usability and Provider Resilience Milestone 012 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/012-delegated-child-approval-inheritance-and-human-channel.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `work/workorder2-20261215` at `592a86081`.
Implementation commit: `f6efc7fbd` — fix(agent): inherit delegated child approval mode and fail closed without human channel (M012).
Live acceptance at clean `f3c09ff4d` (Plan 013 feature head; binary sha256
`d1bac87ac4252fa60690899c08e4d97c16644459f3ff598c7a039009a4b2f7c5`).

## 1. Executive finding

Milestone 012 is closed. A delegated child now inherits the accepted dispatching approval mode,
never broader than its parent, and delegated child loops have no human approval channel, so any
human wait fails closed with a typed denial instead of publishing an unanswerable
`PermissionPending`. The original live defect is fixed and verified: WP B attempt 3 at clean
`f6efc7fbd` showed the slow child's `bash` command starting without a `PermissionPending` wait,
and the clean WP B attempt 4 at `f3c09ff4d` passed every driver check.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Delegated child inherits parent approval mode and never broadens | `src/agent/worker.rs::resolve_child_approval_mode`; unit test `child_approval_mode_tests::child_inherits_parent_mode_and_never_broadens`; live YOLO parent children ran read/write/bash without approval waits | pass | Legacy absent mode defaults to `Interactive` |
| Durable forwarding across dispatch paths | `JobPayload::{Subagent,SubagentRun}.parent_approval_mode`; `src/tool/task.rs` capture and continuation; `src/scheduler/executors.rs`, `src/job_dispatcher.rs`, `src/agent/snapshot_capture.rs`; serde round-trip test `subagent_payloads_carry_parent_approval_mode_without_breaking_legacy_json` | pass | Additive optional field; legacy JSON defaults to `None` |
| Child human waits fail closed with a typed denial | `src/agent/tool_batch.rs::deny_without_human_approval_channel`; `delegated_child_without_human_channel_denies_escalation_instead_of_waiting`; `delegated_yolo_child_allows_an_escalation_within_its_sandbox` | pass | No unanswerable `PermissionPending` registered |
| Parent mode captured only from accepted authorization | `src/tool/task.rs::parent_approval_mode_from_context`; `parent_approval_mode_comes_only_from_accepted_authorization`; `continuation_payload_preserves_parent_approval_mode` | pass | No ad hoc source path |
| Live delegated work, supervision, replacement, and notices | Receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-b-subagent/` (`verdict.txt`, `db/checks.kv`, `artifacts/workspace-outputs/`, `text/*.txt`, `screens/*.png`, `key-leak-audit.txt`) | pass | Attempt 4: four completed turns; worker wrote both outputs (sum 42, marker `S009_SUBAGENT_OK`); slow child cancelled; replacement completed; all 3 notices delivered and injected; 13 task calls covering spawn/wait/get/status/message/cancel |
| No wall-clock or budget stop, key safety | Attempt 4 `verdict.txt`: `timeout_log_lines=0`, `stop_log_lines=0`, `key_leak_audit=LEAK_FILES=none`; ledger 30 rows all `ok`, model `deepseek/deepseek-v4.1-flash`, effort `max` | pass | Only the requested OpenScale model used |
| Documentation and guards | `architecture/permission.md` clause 8 and `.opencode/skills/permission/SKILL.md` updated together; guards and `scripts/verify.sh quick` passed before the Plan 012 commit | pass | Skill trimmed within its own byte budget |

## 3. Production implementation evidence

- `crates/codegg-core/src/jobs/mod.rs`: additive optional `parent_approval_mode` on durable
  `JobPayload::Subagent` and `JobPayload::SubagentRun`; legacy JSON decodes to `None`.
- `src/tool/task.rs`: captures the accepted parent mode from the dispatched authorization snapshot,
  forwards it into both durable payloads and the legacy `SubAgentRequest`, and preserves it across
  continuation.
- `src/scheduler/executors.rs`, `src/job_dispatcher.rs`, `src/agent/snapshot_capture.rs`:
  forward the captured mode to the worker request.
- `src/agent/worker.rs`: `resolve_child_approval_mode` clamps with `child_mode_allowed`, sets
  the child loop mode with `AgentLoop::set_approval_mode`, and marks the child loop with
  `set_human_approval_channel(false)` after sandbox narrowing.
- `src/agent/coordinator.rs`, `src/agent/loop.rs`, `src/agent/tool_batch.rs`: human-channel
  capability and fail-closed typed denials on interactive escalation, general ask, live-policy
  reroute, and automatic human fallback paths.
- `architecture/permission.md`, `.opencode/skills/permission/SKILL.md`: clause 8 / matching
  invariant and dated source verification.

## 4. Verification executed

### Commands run before the Plan 012 commit

```bash
cargo fmt --all -- --check
cargo test -p codegg --lib --locked -- agent::worker::child_approval_mode_tests::child_inherits_parent_mode_and_never_broadens --exact
cargo test -p codegg --lib --locked -- agent::tool_batch::live_policy_tests::delegated_child_without_human_channel_denies_escalation_instead_of_waiting --exact
cargo test -p codegg --lib --locked -- agent::tool_batch::live_policy_tests::delegated_yolo_child_allows_an_escalation_within_its_sandbox --exact
cargo test -p codegg --lib --locked -- tool::task::tests::continuation_payload_preserves_parent_approval_mode --exact
cargo test -p codegg --lib --locked -- tool::task::tests::parent_approval_mode_comes_only_from_accepted_authorization --exact
cargo test -p codegg-core --lib --locked -- jobs::tests::subagent_payloads_carry_parent_approval_mode_without_breaking_legacy_json --exact
python3 scripts/check_approval_router.py
python3 scripts/check_approval_reviewer.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
python3 scripts/check_doc_budget.py
scripts/verify.sh quick
cargo build --bin codegg --locked
```

### Results

- Focused tests: all six passed. Guards listed above passed. `scripts/verify.sh quick` passed
  (comment budget and skill corpus byte ceiling resolved by trimming within the skill; test
  portfolio banked to 19,546).
- Plan 012 binary at `f6efc7fbd`: sha256
  `f1f786c6c02463281d792696a434180fe88c018045a89e535c8d4b7d36f257`.
- WP B attempt 3 at `f6efc7fbd` (preserved at
  `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-b-subagent-attempt3-failed/`):
  child approval inheritance and fail-closed channel worked live (slow child `bash` started with no
  `PermissionPending`); the parent later hit an unrelated pre-output provider stream error that
  became Plan 013.
- WP B attempt 4 at clean `f3c09ff4d` (receipt
  `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-b-subagent/`):
  all checks passed. Turn timings: turn 1 110,667 ms; turn 2 100,596 ms; turn 3 75,468 ms;
  turn 4 15,152 ms; all admissions `completed`. Worker run `52d5f219-f139-4a71-9331-7237a0ff28c7`
  completed with `outputs/subagent-report.md`, `outputs/subagent-data.json`, sum 42 and marker
  `S009_SUBAGENT_OK`; slow run `77fa628d-be9d-4916-bc53-dcc92ef0ccb3` cancelled with control
  result; replacement run `93736e71-1a6e-402d-bfa0-00d6368b07c1` completed; all three notices
  delivered with injected event ids; 13 task calls (`spawn=3`, `wait=4`, `get=3`, `status=1`,
  `message=1`, `cancel=1`); 30 ledger rows all `ok`; `runtime_preference_after=yolo||{"mode":"effort","level":"max"}`;
  zero timeout/stop log lines; `LEAK_FILES=none`.

## 5. Invariant review

- Child approval mode is always clamped by `child_mode_allowed`; legacy payloads/requests default
  narrower to `Interactive`.
- Child sandbox narrowing, deterministic denials, permission-checker authority and ephemeral child
  decision storage are unchanged.
- No child path publishes `PermissionPending`; `ApprovalRouter::request_human_approval` remains the
  only production publisher for loops that have a human channel.
- The durable payload extension is additive and omitted when `None`.
- Isolated live state, runtime-only key extraction and key-leak audit were preserved.

## 6. Failure and recovery review

Attempt 1 failed on a driver wait for visual `working` text (driver defect). Attempt 2 exposed the
child approval hang fixed by Plan 012. Attempt 3 confirmed the Plan 012 fix and exposed the
pre-output canonical stream error fixed by Plan 013. Attempt 4 passed fully. All failed receipts
remain preserved and unmodified; none was overwritten. Scheduler continuation reloads the captured
mode from the payload and keeps the ceiling.

## 7. Migration and compatibility review

No database, wire or protocol migration. Legacy durable payloads decode `parent_approval_mode` as
`None` and behave as `Interactive` children with the fail-closed human channel. Non-delegated
loops keep `human_approval_channel = true`.

## 8. Security review

Delegated children cannot broaden approval authority or block on an unanswerable approval prompt.
The live attempt 4 receipt repeated masked key entry, isolated HOME/daemon roots, and the key-leak
audit over the receipt package and isolated state; `LEAK_FILES=none`. No owner state or
credentials were accessed.

## 9. Documentation and operations

- `architecture/permission.md` clause 8 and `.opencode/skills/permission/SKILL.md` updated.
- `plans/registry.md` and roadmap status rows mark M012 closed with this record.
- Plan 012 plan header updated to closed; failed attempt receipts preserved.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | Attempt 4 did not trigger a live canonical stream error retry, so Plan 013's retry path was proven by focused tests rather than by a live failed attempt followed by recovery. | Coverage note only; attempt 3 preserved the original defect and the retry loop is unit-tested. | Recorded in Plan 013 closure. |
| low | Attempt 3 daemon log recorded `WARN Failed to store ToolCallStarted event ... FOREIGN KEY constraint failed` for the child tool start; the event still appeared in `core_event_log`. | Observability/ledger warning; no functional failure in attempts 3–4. | Carry as a candidate WP C finding to review under Plan 009. |

## 11. Roadmap disposition

Milestone 012 is complete and closed. Plan 009 remains active with WP A, WP D and WP B passed and
WP C (exact `agentfindings` prompt iterations) next.

## 12. Registry updates

- Registry subsystem row updated to M012 closed while M009 remains active.
- Implementation-plan row M012 marked closed with this closure record.
- Roadmap milestone status table row 012 marked closed with this record.

## Source verification

Verified 2026-12-17 against the clean candidate tree at `f3c09ff4d`, the focused tests and guards
listed in §4, Plan 012's implementation commit `f6efc7fbd`, the preserved failed attempts 1–3, and
the clean WP B attempt 4 receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-b-subagent/`.
