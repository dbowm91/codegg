# Harness Usability and Provider Resilience Milestone 016 — Delegated child session event persistence

Status: implemented
Repository baseline: `b2a08b80a`

Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Applicable ADRs:

- `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`
- `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
- `plans/adrs/ADR-0097-sandbox-scoped-approval-policy-and-live-mode-changes.md`
- `plans/adrs/ADR-0098-unbounded-execution-budgets-with-opt-in-caps.md`

Original plans and closures:

- `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`

Primary class: invariant

## 1. Objective

Persist delegated child tool-call session events without violating the `session_events.session_id`
foreign key by ensuring the child session row exists before the child loop emits events.

## 2. Why this corrective is ready

WP C iteration 1's daemon log recorded 56 warnings from `codegg::agent::tool_batch`:
`Failed to store ToolCallStarted/Finished event: database error ... FOREIGN KEY constraint failed`
for child session ids `ab899b8a-...-sub-2899637808674` and `...-sub-1454903317193`. The child
id is constructed in `src/agent/worker.rs` but no `session` row is ever inserted.

## 3. Current implementation evidence

- `src/agent/worker.rs::execute_agent_task` receives `_session_store: Arc<SessionStore>` and
  computes `subagent_session_id = "{parent_id}-sub-{task_id}"`.
- `src/agent/tool_batch.rs` writes `SessionEvent::ToolCallStarted/Finished` through the event
  store; `session_events.session_id REFERENCES session(id)`.
- `crates/codegg-core/src/session/store.rs::fork_as` and
  `create_with_id_and_origin` show the child-session insert shape; `src/core/daemon.rs` has a
  recovery-only `ensure_session_row`.

## 4. Invariants that must not regress

- A child session row is owned by the same project/workspace and parent as its parent session; a
  child never resolves to an unrelated project.
- Concurrent retries of the same child id converge on one row, never duplicate or conflict.
- If the parent session row is absent, the missing row is logged and event persistence does not
  create an orphan or a synthetic project.
- Parent session events and queries are unchanged.

## 5. Scope

### In scope

- Add a converge-on-existing child-session ensure helper to `SessionStore` (or worker) that inserts
  a child row with the parent's project, workspace and directory and `parent_id = parent`.
- Call it before the child `AgentLoop` runs, using the injected session store.
- Focused test proving the row exists and tool events persist; and a missing-parent test.

### Explicitly out of scope

- Changing the `session_events` schema or removing the FK.
- Backfilling historical orphan sessions.

## 6. Required production changes

- `crates/codegg-core/src/session/store.rs`: `ensure_delegated_child(parent_id, child_id)`
  converging on an existing row with the same parent.
- `src/agent/worker.rs`: call it at child session-id creation; log a warning on failure without
  masking the tool call.

## 7. Ordered work packages

### Work package A — Child row and event persistence

Required changes and focused tests in `store.rs` and `worker.rs`.

Acceptance evidence: a test emits a tool event for a child session id and asserts it persists; a
second ensure returns the same row.

## 8. Failure, cancellation, restart, and contention semantics

A failed ensure is logged and the child still runs; its tool events may fail to persist as today
rather than failing the tool call. Restart converges on the existing row.

## 9. Compatibility and migration

No schema migration; an existing child row is returned unchanged.

## 10. Required tests

- `crates/codegg-core/src/session/store.rs`: `ensure_delegated_child_is_idempotent`.
- `src/agent/tool_batch.rs`: `delegated_child_tool_events_persist_with_session_row`.

## 11. Required verification commands

```bash
cargo test -p codegg-core --lib -- ensure_delegated_child
cargo test -p codegg --lib -- delegated_child_tool_events
scripts/verify.sh quick
```

## 12. Documentation updates

Record the child-session row contract in `architecture/session.md` if it names session event
ownership; otherwise no doc change.

## 13. Acceptance criteria

No `FOREIGN KEY constraint failed` warnings for delegated child tool events; the child session row
exists under the parent's project/workspace.

## 14. Stop conditions

Stop and report if `SessionStore` cannot be reached from the child path or if the parent row is
routinely absent.

## 15. Closure evidence required

Focused tests and `scripts/verify.sh quick` pass; WP C iteration 2's daemon log has no child FK
event warnings.
