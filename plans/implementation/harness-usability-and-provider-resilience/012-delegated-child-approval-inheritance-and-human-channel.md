# Harness Usability and Provider Resilience Milestone 012 — Delegated child approval inheritance and fail-closed human channel

Status: active

Closure record: pending — `plans/closure/harness-usability-and-provider-resilience/012-status.md` (to be written after clean WP B evidence)

Repository baseline: `work/workorder2-20261215` at `592a86081`

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/000-long-term-specification.md#30-completion-criteria`

Applicable ADRs:

- `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
- `plans/adrs/ADR-0097-sandbox-scoped-approval-policy-and-live-mode-changes.md`

Original plans and closures:

- `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
- `plans/implementation/harness-usability-and-provider-resilience/007-approval-policy-and-live-mode.md`
- `plans/implementation/harness-usability-and-provider-resilience/006-subagent-and-execution-autonomy.md`

Primary class: invariant

## 1. Objective

Make a delegated child run inherit the dispatching turn's accepted approval mode (never broader than
the parent) and give every delegated child loop no interactive human approval channel, so an approval
that would wait for a human fails closed with a typed denial instead of hanging forever on a
`PermissionPending` event no frontend can answer. In particular a YOLO parent's delegated child must
be able to run an eligible escalated tool (such as an ordinary `bash` command) within the child's
narrowed sandbox and authority ceiling.

## 2. Why this corrective is ready

Plan 009 WP B attempt 2 reproduced the defect in isolated live state at clean `592a86081` (binary
from `149615625`). Its replacement worker run `59169049-ef53-44fb-88f4-b0322e300a59` stayed
`running` until cleanup cancelled it: `outputs/replacement.txt` was never written and the
replacement notice stayed pending. The preserved receipt is
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-b-subagent-attempt2-failed/`
(see `attempt2-failure-evidence.txt` and `ATTEMPT_FAILED.md`).

The isolated daemon database and source agree on the cause: `core_event_log` records id 62
`tool_started` on child session `623e7548-7ae2-4d9e-a45f-0fb7010b54af-sub-1630883384135` for the
child's `bash` command, then id 63 `permission_pending` with permission id
`perm:623e7548-7ae2-4d9e-a45f-0fb7010b54af-sub-1630883384135::call_c4a2617f49232dd2250844fd-bash`.
No child `tool_completed` follows; the child transcript ends with the scheduler cancellation note.
The delegated child loop was constructed with the default `ApprovalMode::Interactive`, ignored the
YOLO parent's mode, and called `ApprovalRouter::request_human_approval` under a child sub-session id
that no TUI tab owns. That wait has no timeout and is unanswerable. The fix is bounded to the
delegation boundary and the child loop's human-wait paths; no schema migration or protocol change is
required.

## 3. Current implementation evidence

- `src/agent/loop.rs` (`AgentLoop::new`) initialized `approval_mode: Interactive`, and
  `src/agent/worker.rs::execute_agent_task` set only the child sandbox profile and permission checker.
  `SubAgentRequest` carried `parent_sandbox_profile` but no parent approval mode; durable
  `JobPayload::Subagent` / `JobPayload::SubagentRun` in `crates/codegg-core/src/jobs/mod.rs` carried
  no approval mode either.
- `src/tool/task.rs` builds both durable payloads and the legacy `SubAgentRequest`, while
  `src/scheduler/executors.rs` and `src/job_dispatcher.rs` translate payloads into the worker request.
  `src/agent/snapshot_capture.rs` and `src/agent/specialized_runtime.rs` build delegated requests for
  security-review and research children.
- `src/agent/tool_batch.rs` routes `Escalate` through `ApprovalRouter`; every interactive or
  Automatic-fallback human wait calls `ApprovalRouter::request_human_approval`, which publishes
  `PermissionPending` and waits for a frontend answer. A delegated child has no tab or answer channel.
- Existing child git-read preapproval precedent already fails closed with a typed denial when the
  parent approval capability is absent, rather than asking a human.

## 4. Invariants that must not regress

- A child approval mode is never broader than its parent: `codegg_core::approval::child_mode_allowed`
  clamps the inherited mode, and legacy payloads/requests without a captured parent mode default to
  `Interactive` (the narrower legacy behavior).
- Child sandbox narrowing (`resolve_child_sandbox`), deterministic denials, permission-checker
  authority, and ephemeral child decision storage are unchanged. YOLO still never overrides an
  explicit deterministic `Deny`; it only auto-allows an eligible `Escalate` within the resolved
  ceiling.
- A delegated child never publishes an unanswerable `PermissionPending`: every human-wait path
  (`resolve_escalation_via_human`, interactive general `Ask`, interactive live-policy reroute, and
  `automatic_human_fallback`) returns a typed denial when no human channel exists.
- `ApprovalRouter::request_human_approval` remains the single production `PermissionPending`
  publisher; no new direct registry registration or dialog is added.
- The durable payload addition is serde-compatible: `parent_approval_mode` defaults to `None` for
  legacy JSON and is omitted when `None`.
- No owner runtime state, credentials or secrets are touched; live verification keeps the Plan 009
  isolated HOME/daemon, runtime-only key extraction and key-leak audit.

## 5. Scope

### In scope

- Add an optional accepted parent approval mode to `SubAgentRequest`, durable
  `JobPayload::{Subagent,SubagentRun}`, and the legacy direct request path, captured from the
  accepted dispatching tool-call authorization snapshot in `TaskTool`.
- Forward that mode through scheduler executors, the legacy job dispatcher, snapshot capture and
  continuation payloads so a continued delegated run keeps the captured ceiling.
- Resolve the child's effective approval mode in the worker (inherit parent, never broaden), set it
  on the child `AgentLoop`, and mark the child loop as having no human approval channel.
- Fail closed with a typed denial on every child human-approval wait path in `ToolBatch`.
- Focused unit tests, contract/skill documentation and a closure record.

### Explicitly out of scope

- Propagating a live `LivePolicyRegistry` into delegated children; the child keeps its fixed
  inherited mode and narrowed sandbox snapshot.
- Adding a new interactive approval UI or routing child approvals to the parent tab.
- Changing `PermissionChecker`, `ApprovalRouter`, sandbox profiles or live-policy semantics.
- Running Plan 009 WP B/WP C live acceptance itself (tracked and receipted under Plan 009).

## 6. Required production changes

- `crates/codegg-core/src/jobs/mod.rs`: add
  `parent_approval_mode: Option<crate::approval::ApprovalMode>` with `#[serde(default, skip_serializing_if = "Option::is_none")]`
  to `JobPayload::Subagent` and `JobPayload::SubagentRun`; update constructors in
  `crates/codegg-core/src/jobs/schedule.rs`, `src/core/daemon.rs` and test fixtures.
- `src/tool/task.rs`: add `parent_approval_mode_from_context` reading only
  `ToolExecutionContext.execution_authorization.snapshot.approval_mode()`, pass the captured mode
  into both durable payload variants and the legacy `SubAgentRequest`, and preserve the field in
  `continuation_payload`.
- `src/scheduler/executors.rs` and `src/job_dispatcher.rs`: carry `parent_approval_mode` from both
  payload variants into `SubAgentRequest`; `src/agent/snapshot_capture.rs` forwards the loop's
  current mode for its scheduler and fallback child requests.
- `src/agent/worker.rs`: add `SubAgentRequest.parent_approval_mode`, resolve it with
  `resolve_child_approval_mode` (`child_mode_allowed` clamp; absent defaults to `Interactive`), call
  `agent_loop.set_approval_mode(effective_child_approval_mode)` and
  `agent_loop.set_human_approval_channel(false)` after the existing sandbox narrowing.
- `src/agent/coordinator.rs` and `src/agent/loop.rs`: add `AgentLoopServices.human_approval_channel`
  (default `true`) and `AgentLoop::set_human_approval_channel`.
- `src/agent/tool_batch.rs`: add `deny_without_human_approval_channel` and guard the human-wait
  paths (`resolve_escalation_via_human`, interactive arm of `resolve_general_ask_via_human`,
  interactive arm of `reroute_after_live_policy_change`, and `automatic_human_fallback`) so a child
  returns `ToolPermissionOutcome::Denied` naming the missing channel and refused tool.
- Incidental compile hygiene: four existing `admit_with_promotions` test calls in
  `crates/codegg-core/tests/core_execution/human_shell_promotion.inc` omitted the already-required
  `retry_payload_json: Option<&str>` argument; pass `None` so `cargo check --workspace --all-targets`
  can compile. No production behavior changes there.

## 7. Ordered work packages

### Work package A — Parent mode capture and durable forwarding

Intent: the accepted parent mode reaches the worker request from every dispatch path.

Required changes: `JobPayload` fields, `TaskTool` capture and payload literals, executor/dispatcher
forwarding, snapshot capture, continuation preservation and default `None` constructors.

Acceptance evidence: payload serde round-trip and continuation tests pass; all literal sites
compile.

### Work package B — Child loop mode and fail-closed human channel

Intent: delegated children inherit the parent mode without broadening and never wait on an
unanswerable human approval.

Required changes: worker resolution/`set_approval_mode`/`set_human_approval_channel(false)` and
`ToolBatch` typed denial guards.

Acceptance evidence: worker inheritance/clamp test and ToolBatch Interactive-deny and YOLO-allow
tests pass with no pending permission registered.

### Work package C — Documentation, guards, commit and live rerun

Intent: record the contract, register the corrective, commit it, rebuild and rerun Plan 009 WP B at
the clean committed feature head.

Acceptance evidence: `architecture/permission.md` clause 8 and `.opencode/skills/permission/SKILL.md`
updated together with dated source verification; guards and `scripts/verify.sh quick` pass; focused
commit; preserved attempt 2 plus fresh WP B attempt 3 receipt showing the replacement child writes
`outputs/replacement.txt` and the delegated notices deliver.

## 8. Failure, cancellation, restart, and contention semantics

A missing authorization snapshot or a legacy job payload with `parent_approval_mode: None` fails
narrower to `Interactive`. A child in `Interactive` or an `Automatic` child whose reviewer defers or
is unavailable gets a typed denial immediately instead of publishing `PermissionPending`; it does
not block or consume an approval timeout. A child in `Yolo` still goes through the normal
`Escalate` path and auto-allows only within its narrowed sandbox ceiling; deterministic `Deny` still
denies. Existing Interactive parents and non-delegated loops keep their human approval channel
(`human_approval_channel: true`). Scheduler restarts and continuations reload the captured mode from
the additive payload field and keep the same ceiling.

## 9. Compatibility and migration

No database or wire schema migration. The durable `JobPayload` variants gain an optional
`parent_approval_mode` field with `#[serde(default, skip_serializing_if = "Option::is_none")]`;
legacy rows decode as `None` and behave as `Interactive` children with the fail-closed human channel.
`SubAgentRequest` is internal. Research children and other internal constructors that do not have a
parent policy pass `None`.

## 10. Required tests

### Focused unit tests

- `src/agent/worker.rs::child_approval_mode_tests::child_inherits_parent_mode_and_never_broadens`
  (YOLO/Automatic/Interactive inheritance, legacy `None` default, broader requested mode refused,
  narrower requested mode accepted).
- `src/agent/tool_batch.rs::live_policy_tests::delegated_child_without_human_channel_denies_escalation_instead_of_waiting`
  (Interactive escalation returns a typed denial quickly with no `PermissionPending`).
- `src/agent/tool_batch.rs::live_policy_tests::delegated_yolo_child_allows_an_escalation_within_its_sandbox`
  (YOLO child auto-allows an eligible escalation without a human channel).
- `src/tool/task.rs::tests::continuation_payload_preserves_parent_approval_mode` and
  `parent_approval_mode_comes_only_from_accepted_authorization`.
- `crates/codegg-core/src/jobs/mod.rs::tests::subagent_payloads_carry_parent_approval_mode_without_breaking_legacy_json`.

### Integration tests

- Plan 009 WP B isolated `tui-test` driver rerun against the rebuilt binary at the committed fix
  (attempt 3), preserving the failed attempt 2 receipt.

### Contention and cancellation tests

- Existing cancellation/stop behavior for a slow child is re-exercised by the WP B driver; the
  `PermissionPending` fail-closed path is proven not to wait or register a pending owner.

### Security and negative tests

- Tests assert a child cannot broaden the parent approval mode; legacy payload decoding defaults to
  `None`; no secret-bearing surface is added, and the live rerun repeats the Plan 009 key-leak audit.

## 11. Required verification commands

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

Do not run `scripts/verify.sh full` per the work order. Do not claim commands not actually run.

## 12. Documentation updates

- `architecture/permission.md`: clause 8 delegated-child approval inheritance and fail-closed human
  channel rule plus dated source verification.
- `.opencode/skills/permission/SKILL.md`: matching invariant bullet and dated source verification,
  trimmed elsewhere to stay within the skill byte budget.
- `plans/registry.md` and
  `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: M012 registration, active
  status, then closure.
- `plans/closure/harness-usability-and-provider-resilience/012-status.md`: closure record with WP B
  attempt 3 evidence.

## 13. Acceptance criteria

- A delegated child of a YOLO parent receives `ApprovalMode::Yolo`, narrows its sandbox normally,
  and auto-allows an eligible escalation within that sandbox without a human answer.
- A delegated child that has no human channel never waits for a human approval and never publishes
  an unanswerable `PermissionPending`; it returns a typed denial.
- A child's approval mode can never exceed the parent's, and legacy payloads/requests default to
  `Interactive`.
- `TaskTool` captures the mode only from the accepted dispatching authorization snapshot;
  continuation preserves it; serde legacy round-trips default to `None`.
- Plan 009 WP B attempt 3 passes on the rebuilt clean binary, including the replacement worker's
  `outputs/replacement.txt`, delivered notices, and zero wall-clock/budget stops.

## 14. Stop conditions

- A required fix would broaden delegated-child sandbox or authority semantics, require a protocol
  schema break, or introduce a second human-approval route: stop and report.
- A guard fails because a manifest or skill byte budget would need hand-editing or weakening: stop
  and report rather than hand-editing it.
- Live OpenScale is unavailable or rejects the key: record external failure on the WP B rerun
  rather than substituting another provider/model.

## 15. Closure evidence required

Focused test output, approval/skill/comment/test/doc guards, `scripts/verify.sh quick` result,
rebuilt binary identity at the committed feature head, fresh WP B attempt 3 live receipt including
replacement output and notice evidence plus key-leak audit, and the closure record. Preserve the
failed attempt 2 receipt unchanged.

## 16. Handoff notes

Candidate worktree is `/Users/davidbowman/projects/codegg/.worktrees/s007cand` on
`work/workorder2-20261215`. Preserve failed live receipts; never print or commit the OpenScale key.
Default shell cwd is a different worktree, so use absolute paths. The failed WP B attempt 2 driver
can be adapted for attempt 3; poll durable `turn_admission_receipt` for turn completion rather than
visual `working` text.

## Source verification

Verified 2026-12-16 against the candidate working tree at `592a86081` plus the Plan 012 changes:
`src/agent/worker.rs::resolve_child_approval_mode`, `SubAgentRequest::parent_approval_mode`,
`AgentLoop::set_human_approval_channel`, `ToolBatch::deny_without_human_approval_channel`,
`ToolBatch::{resolve_escalation_via_human,resolve_general_ask_via_human,reroute_after_live_policy_change,automatic_human_fallback}`,
`src/tool/task.rs::{parent_approval_mode_from_context,continuation_payload}`,
`crates/codegg-core/src/jobs/mod.rs::JobPayload::{Subagent,SubagentRun}`,
`crates/codegg-core/src/approval.rs::{child_mode_allowed,resolve_child_sandbox}`,
`src/scheduler/executors.rs`, `src/job_dispatcher.rs`, `src/agent/snapshot_capture.rs`,
`src/agent/specialized_runtime.rs`, `src/core/daemon.rs`, `crates/codegg-core/src/jobs/schedule.rs`,
and the preserved WP B attempt 2 receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-b-subagent-attempt2-failed/`.
