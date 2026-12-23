# Maintainability and Quality Milestone 003 — Durable Notification Lease/State Core

Status: implemented 2026-12-18 — closure `plans/closure/maintainability-quality-corrective/003-status.md`

Repository baseline: b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde (review baseline 2026-12-18; original Goal 4 audit baseline cd5f4db244147d8c9ba23fd0bbc9ce95c5dee467); worktree clean at review.

Source roadmap:

- plans/subsystems/maintainability-quality-corrective-addendum.md#milestone-3--durable-notification-lease-state-core

Long-term requirements:

- plans/000-long-term-specification.md#26-reliability-and-recovery
- plans/000-long-term-specification.md#29-system-invariants
- plans/001-terminology-and-domain-model.md#12-audit-and-observability-terms

Applicable ADRs:

- None proposed if persisted records, transitions, and authorities remain unchanged.

Primary class: infrastructure

## 1. Objective

Extract the identical bounded lease/state mechanics used by durable job and tool-program notification queues into a shared core primitive, while keeping each queue’s record model, service, table, delivery content, and lifecycle authority distinct.

## 2. Why this milestone is ready

The audit identifies common policy bounds, six state names, and string conversions in the two durable services. Current source confirms JobNotificationService and ToolProgramNotificationService each own separate caches, indexes, SQLite-backed records, and service logic. The overlap is specific enough to isolate, and durable transitions are concurrency-sensitive; the focused restart, idempotency, lease-expiry, and contention tests are specified in WP-C and §10, so the plan is ready for handoff.

## 3. Current implementation evidence

src/scheduler/job_notifications.rs defines JobNotificationPolicy, JobNotificationState, job_notification_state_to_str, and JobNotificationService. src/scheduler/tool_program_notifications.rs defines NotificationPolicy, NotificationState, notification_state_to_str, and ToolProgramNotificationService. Both use pending/claimed/delivered/suppressed/expired/failed states and share defaults for pending-per-session, claim lease, and payload bytes. Job notifications additionally own summary length and continuation policy; the tool program service persists its own record/table. src/core/notification.rs is presentation policy/routing and is not this queue state machine. src/agent/follow_up.rs injects both services separately.

## 4. Invariants that must not regress

- Job and tool-program notification IDs, records, delivery content, parent/session association, and table ownership remain distinct.
- Existing persisted state tokens and serde representations remain byte-compatible.
- Pending bounds, payload limits, lease timeouts, compare-and-set transitions, idempotent record/claim behavior, and terminal-state semantics remain unchanged.
- A failed transition is never reported as success; duplicate completion is not delivered twice.
- Restart reconciliation continues to respect acknowledged/terminal records and per-service lifecycle.
- NotificationRouter presentation policy is not merged into durable queue policy.

## 5. Scope

### In scope

- Identify truly shared policy fields, state encoding/decoding, and pure lease transition predicates.
- Add a core primitive or narrow helper used by both durable services.
- Keep compatibility aliases/re-exports where public Rust type names are already used.
- Add cross-service parity, state round-trip, idempotency, restart, and contention evidence.

### Explicitly out of scope

- Merging notification tables or records, changing database schema, changing delivery fanout, or introducing a new queue.
- Merging JobContinuationPolicy, job summary bounds, tool-program completion semantics, or visual/audio/TTS/quiet-hours policy.
- Changing session visibility, authorization, or cross-session routing.

## 6. Required production changes

### Core/domain

Define only the shared bounds/state/lease primitives that are true for both adapters. Keep distinct public type aliases or adapter types where existing code depends on JobNotificationState and NotificationState names.

### Storage and migrations

No schema change is expected. Each service retains its own table and row format. Any need to rewrite persisted values is a stop condition requiring migration review.

### Protocol and DTOs

No protocol DTO change. Existing response records keep their own fields and serialization.

### Runtime and concurrency

Both services delegate only the common state transition or lease calculation. Preserve service-specific SQL predicates, transaction boundaries, locks, and completion fanout; never move database ownership into the shared helper.

### Frontend or operator surface

None. User-facing delivery and completion summaries remain service-specific.

### Security and authorization

Keep each queue’s current parent/session authorization and validation. A shared state helper does not grant delivery or continuation authority.

### Documentation and static guards

Document the adapter boundary and persisted-value compatibility. Update architecture/skill surfaces together only if the durable notification authority or state contract changes.

## 7. Ordered work packages

### Work package A — Write a state and policy equivalence matrix

Intent: prove shared and non-shared fields before extraction.

Required changes: compare defaults, state transition graph, expiry semantics, payload handling, SQL CAS predicates, duplicate handling, restart reconciliation, and public serialized names for both services.

Acceptance evidence: matrix explicitly marks job-only continuation/summary fields and tool-program-only record behavior as excluded.

### Work package B — Extract common policy-neutral primitives

Intent: share the common mechanics with no database ownership.

Required changes: add the shared state/policy primitive in codegg-core; adapt each service through a thin local layer; preserve public names as aliases or adapters where needed.

Acceptance evidence: both services exercise the same helper and all persisted values/defaults remain unchanged.

### Work package C — Prove durability and transition equivalence

Intent: validate failure, restart, and concurrent claims.

Required changes: use existing isolated storage pools and service test harnesses; add parity tests for lease expiry, duplicate claim/ack, per-session cap, and simultaneous claims.

Acceptance evidence: at most one claimant wins per lease generation; duplicate delivery remains idempotent; restart does not recreate acknowledged notices.

## 8. Failure, cancellation, restart, and contention semantics

Keep current semantics for not found, conflicting transition, unavailable storage, serialization failure, lease expiry, and failed delivery. Restart reconstructs each adapter’s own records. Concurrent claimers must continue to use the existing transactional/CAS winner; a shared pure helper must not weaken lock/transaction ordering. Cancellation during persistence must leave a retryable or terminal state exactly as it does today.

## 9. Compatibility and migration

No schema migration. Preserve SQL state tokens and serialized enum names. Retain existing public Rust names with a re-export or adapter if downstream code may use them. Stop if factoring requires changing table names, columns, public response shape, or the job continuation contract.

## 10. Required tests

### Focused unit tests

Test shared state conversion round trips, legal and illegal transitions, common bounds, lease expiry boundaries, and adapter-specific policy exclusions.

### Integration tests

Run job notification and tool-program notification service families against the existing isolated SQLite test pools.

### Restart and recovery tests

For both services, persist pending, claimed, acknowledged, and expired states; reconstruct service after restart; prove acknowledged records are not recreated and stale claims expire as before.

### Contention and cancellation tests

Race multiple claimants for one notification and race duplicate terminal delivery; test cancellation around durable commit and lease expiry using deterministic synchronization.

### Security and negative tests

Reject empty/invalid session association and unauthorized claims exactly as current service validation requires; ensure a common type does not expose cross-session delivery.

### Migration and compatibility tests

No migration is planned; test old serialized state tokens and existing table rows using current fixtures.

## 11. Required verification commands

```bash
cargo test -p codegg --lib
cargo test -p codegg-core --lib
cargo test -p codegg --lib notification
scripts/verify.sh scoped
```

Use current family/member names as verified at implementation time; these commands were not run while drafting this proposal.

## 12. Documentation updates

Update module-level docs for the shared state helper and adapter boundary. No user-facing guide or architecture contract is needed unless durable ownership or persisted semantics change; if that occurs, stop and update canonical docs/skill together.

## 13. Acceptance criteria

- Job and tool-program services use one shared implementation for only equivalent lease/state bounds.
- Both record models, stores, tables, delivery routes, and job continuation state remain distinct.
- Persisted state tokens, service defaults, CAS behavior, idempotency, and restart behavior are unchanged.
- Focused parity, restart, contention, and negative tests pass.

## 14. Stop conditions

- A shared state machine cannot represent both services without changing their transitions.
- Database ownership, transaction order, table shape, or persisted text must change.
- A public compatibility alias would break type identity or serde compatibility.
- An existing test relies on behavior that contradicts the current source contract.
- Scope expands into presentation notifications or cross-session delivery.

## 15. Closure evidence required

Include the field/state equivalence matrix; pre/post persisted state and serde fixtures; exact focused command results; restart and contention outcomes including race winner counts; transaction/CAS review; public alias disposition; migration statement; and any adapter mechanics deliberately left separate.

## 16. Handoff notes

Keep codegg-core domain-only and dependency-clean. Existing test pools own migrations; use isolated_pool() and do not add a second migrate(). The review baseline is clean at `b8cb8e4d6`; revalidate the service records and defaults at implementation-time HEAD. No source changes were made by plan authoring.

## Source verification

2026-12-17 — inspected policy/state definitions and service adapters in src/scheduler/job_notifications.rs and src/scheduler/tool_program_notifications.rs, presentation routing in src/core/notification.rs, and follow-up injection in src/agent/follow_up.rs. No Cargo, build, test, verify, or formatting command was run.

2026-12-18 — reviewed and promoted to `ready for handoff` at clean HEAD `b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde`: rechecked `JobNotificationPolicy`/`JobNotificationState`/`job_notification_state_to_str` against `NotificationPolicy`/`NotificationState`/`notification_state_to_str` (same six lowercase snake_case tokens and 16/300_000/8_192 defaults; job-only summary/continuation fields remain distinct), separate tables/caches/services, and the existing restart/claim test coverage. No schema change and no ADR required.
