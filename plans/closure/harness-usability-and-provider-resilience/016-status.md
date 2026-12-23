# Harness Usability and Provider Resilience Milestone 016 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/016-delegated-child-session-events.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `b2a08b80a`.
Implementation commit: `65c9cddef` — fix(harness): apply M014-M018 corrective plans from WP C iteration 1.
Live acceptance at clean `2d3f0a683`: WP C iteration 3 receipt
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-3/`.

## 1. Executive finding

Milestone 016 is closed. A delegated child session row is ensured before the child loop emits
tool-call events, with the parent's project, workspace and directory and `parent_id = parent`,
converging on an existing row. "FOREIGN KEY constraint failed" warnings for delegated child
`session_events` are gone from the clean iteration-2 and iteration-3 daemon logs, while the
iteration-3 child sessions persisted 8, 30 and 34 session events across their tool calls.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Child row exists before child tool events are written | `crates/codegg-core/src/session/store.rs::ensure_delegated_child`; `src/agent/worker.rs` calls it when the child session id is formed and before the child loop runs | pass | Failure is logged without masking the tool call |
| Child row belongs to the parent's project/workspace and names the parent | Integration test `ensure_delegated_child_converges_under_its_parent` asserts `second.parent_id == parent.id` and `second.project_id == parent.project_id` | pass | `SessionOrigin` preserved through the insert |
| Concurrent/retry ensures converge on one row | Same test calls `ensure_delegated_child` twice and asserts the same id is returned both times | pass | No duplicate or conflict |
| Missing parent logs and creates no orphan | Same test asserts `ensure_delegated_child("missing-parent", "missing-child")` returns an error | pass | No synthetic project |
| Live child tool events persist without foreign-key failures | Iteration-2 and iteration-3 `daemon-log.txt` contain no `FOREIGN KEY constraint failed`; iteration-3 child sessions `...-sub-1/2/3` have 8/30/34 `session_events` rows | pass | 4/15/17 tool calls respectively |
| No schema migration | `session_events` schema and FK unchanged; no migration added | pass | Existing child rows returned unchanged |

## 3. Production implementation evidence

- `crates/codegg-core/src/session/store.rs`: `SessionStore::ensure_delegated_child` inserts
  or returns the child with the parent's project, workspace and directory and `parent_id`.
- `src/agent/worker.rs`: calls `ensure_delegated_child` at child session-id creation, logging
  a warning on failure without masking the tool call.
- `crates/codegg-core/tests/core_session/session_listing.inc`:
  `ensure_delegated_child_converges_under_its_parent`.

## 4. Verification executed

```bash
cargo test -p codegg-core --test core_session -- ensure_delegated_child_converges_under_its_parent
scripts/verify.sh quick
```

- The integration test passed (idempotent convergence, same parent/project, missing-parent error).
- `scripts/verify.sh quick` passed at the implementation commit.

## 5. Invariant review

- A child never resolves to an unrelated project; it inherits the parent's project/workspace.
- A missing parent still errors rather than creating an orphan or synthetic project.
- Parent session events and queries are unchanged.

## 6. Failure and recovery review

A failed ensure is logged and the child still runs; its tool events may fail to persist as before
rather than failing the tool call. Restart converges on the existing row.

## 7. Migration and compatibility review

No schema migration. An existing child row is returned unchanged.

## 8. Security review

The helper writes only a session row under the parent's existing project/workspace; it adds no
authority and creates no row for a missing parent.

## 9. Documentation and operations

No user-facing claim changed; the event-storage contract is already recorded in
`architecture/session.md`, which did not require an edit.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| Plan's named tests `ensure_delegated_child_is_idempotent` (unit) and `delegated_child_tool_events_persist_with_session_row` were folded into the integration test `ensure_delegated_child_converges_under_its_parent` and live event evidence | low | Implementation coverage is equivalent; recorded as a test-name deviation |
| A cancelled delegated child's in-flight provider turn leaves a `streaming` ledger row without an admission receipt (iteration-3 `...-sub-3` turn 9) | low | Recorded in closure 019; unrelated to session-event persistence |

## 11. Roadmap disposition

Milestone 016 is closed and the roadmap row is marked closed.

## 12. Registry updates

- `plans/registry.md`: milestone row 016 marked closed with this closure record; subsystem row
  and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 016 marked closed;
  dated verification entry appended.

## Source verification

Verified 2026-12-17 against `65c9cddef` and the iteration-2/3 receipts under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/`
(`daemon-log.txt`, read-only database queries for `session_events` per child session).
