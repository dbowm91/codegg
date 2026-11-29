# Planning corpus Milestone P002 — Workstream Claim Surface Completion

Status: **ready for handoff** — ADR-0069 accepted 2026-11-28
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`

Source roadmap: `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md`
Long-term requirements: `plans/000-long-term-specification.md` §16, §26, §29
Applicable ADRs: `plans/adrs/ADR-0069-planning-corpus-authority-and-delegated-assignment.md`
(accepted 2026-11-28, gating); ADR-0032 (accepted).
Primary class: capability

## 1. Objective

Make the workstream claim store usable as the **delegation channel**: a parent can assign work as claims
with dependencies and a lease; a child can complete, block or unblock its own claim with a bounded note
and an optional instruction reference; every transition is compare-and-swap checked and every change is in
the event log. Subagents keep no planning tools.

One bounded outcome: four new capabilities on an existing primitive — completion, blocking, leases and a
note — with no new store and no new tool family.

## 2. Why this milestone is blocked, and what unblocks it

**ADR-0069 is proposed.** It decides that claims, not child checklists, are the assignment channel. If the
owner chooses child checklists instead, this milestone is superseded and its work should not start.

Nothing else gates it. The store, the states, the transitions, the compare-and-swap and the event log
already exist; the tool does not expose three of them.

## 3. Current implementation evidence

| Fact | Evidence |
|---|---|
| Claims are durable, leased and dependency-aware | `WorkstreamClaim` in `crates/codegg-core/src/workstream_claim.rs`: project, workspace, group, target, state, owner, version, lease generation, lease expiry |
| States already match a work lifecycle | `ClaimState::{Offered, Claimed, Released, Blocked, Completed}` |
| The store supports the transitions the ask needs | `ClaimTransition::{Renew, Release, Block, Unblock, Complete, Handoff, AcceptOffer}` |
| Concurrency is solved | `ClaimCas { claim_id, actor, expected_version, expected_lease_generation, transition }` |
| Dependencies are native | `ClaimPrerequisite::{Claim, Run}`; up to 32 per claim |
| Bounds | 256-byte target, 128 claims and 4096 events per group, 24-hour maximum lease |
| Only four actions are exposed | the `task` schema action enum and the dispatch match: `board`, `claim`, `release_claim`, `request_handoff` |
| The tool cannot set a lease | the `claim` arm constructs `NewWorkstreamClaim` with `lease_expires_at: None` |
| There is no note and no instruction reference | `WorkstreamClaim` and `NewWorkstreamClaim` carry neither |
| A child is not denied the board | the subagent filter removes `todowrite`, `todoread`, `plan_enter` and `plan_exit` only |

## 4. Invariants that must not regress

- **I1** every transition is compare-and-swap; a stale version or lease generation is a typed conflict.
- **I2** a child can transition only claims it owns, and cannot name another actor's claim.
- **I3** the parent keeps full authority over its group's claims.
- **I4** the note is bounded, is not an instruction field, and never becomes a free-form task body.
- **I5** the event log records every transition with actor, version and lease generation.
- **I6** no new store, table family, or tool; the claim surface grows by parameters and three actions.
- **I7** subagent planning-tool denial is unchanged.
- **I8** the existing four actions keep their current semantics and payloads.

## 5. Scope

**In**

- A bounded note on a claim, persisted and projected.
- An optional instruction reference on a claim, stored opaquely (a document path and an anchor).
- A lease parameter on `claim`, with a documented default and the existing 24-hour ceiling.
- Three actions: complete, block and unblock.
- An owner filter on `board` so a child can read its own assignment cheaply.

**Out**

- Resolving the instruction reference to a section range. That is P001's resolver; this milestone stores
  the reference and round-trips it.
- Any planning tool for a child; any cross-session todo authority.
- A general task tracker: no assignee graph, no priorities, no free-form bodies.
- Frontend redesign beyond rendering the state and note the projection already carries.

## 6. Required production changes

### 6.1 Core

- `WorkstreamClaim` gains `note: Option<String>` bounded by a new
  `MAX_CLAIM_NOTE_CHARS = 512`, and `instruction: Option<ClaimInstructionRef>` where the reference is
  a bounded document path and anchor (reusing P001's `PlanAddress` if it has landed, otherwise a local
  two-field type to avoid a false dependency).
- `NewWorkstreamClaim` gains the same two fields and a `lease_expires_at` that the caller may set.
- `ClaimTransition` is unchanged: complete, block and unblock already exist. The work is to reach them.
- Validation refuses a note above its bound, an instruction path that is absolute or traverses, and a
  lease beyond 24 hours.

### 6.2 Store

- One additive migration for the two columns. **Reserved at v99**: R001 took v96, todo-state M001 took v97 and
  P001 takes v98, so P002 is v99 and moves `STORAGE_LAYOUT_VERSION` to 99. The number was taken at handoff, after
  table if P001 lands first.
- The existing CAS path is reused unchanged; no new transition logic.
- Reading a claim returns the note and the instruction reference.

### 6.3 Tool surface

- `claim` gains optional `lease_seconds` (default 3600, maximum 86400) and optional `instruction`.
- New actions `complete_claim`, `block_claim`, `unblock_claim`, each taking `claim_id`,
  `expected_version`, `expected_lease_generation` and an optional `note`.
- `board` gains `mine_only`, filtering to the calling actor's claims.
- Every new arm returns the updated claim projection, bounded, with no list echo.
- The action enum in the schema and the dispatch match are extended together; the generated catalog is
  regenerated, never hand-edited.

### 6.4 Projection and frontends

- The claim projection gains the note and the reference as optional, defaulted fields.
- The task overlay renders state and note; nothing else changes.

## 7. Ordered work packages

### A — Store: note, reference, lease

**Intent.** Persist what the surface will accept, without touching transition logic.

**Changes.** The two columns and their migration, the validation bounds, the lease parameter plumbed to
`NewWorkstreamClaim`.

**Acceptance evidence.** A note round-trips and is bounded; an over-long note is refused before write; a
lease beyond the ceiling is refused; an existing claim without a note still reads.

### B — Three transitions on the surface

**Intent.** Make completion and blocking expressible.

**Changes.** The three actions, their CAS requirements, the schema enum, the dispatch, the catalog.

**Acceptance evidence.** Complete, block and unblock each succeed with the current version; a stale
version is a typed conflict and leaves the claim unchanged; a wrong actor is refused; the event log gains
one event per transition.

### C — Assignment ergonomics

**Intent.** Make a parent-to-child assignment a single readable call, and a child's own view cheap.

**Changes.** The instruction reference and lease on `claim`, `mine_only` on `board`.

**Acceptance evidence.** A parent creates three claims with one depending on another and one carrying an
instruction reference; a child reads only its own; the dependency is visible and unsatisfied until the
prerequisite completes.

### D — Projection, guard and docs

**Intent.** Show it, bound it, and stop it drifting into a tracker.

**Changes.** The additive projection fields, the overlay row, the guard entries for the new actions, and
the documentation.

**Acceptance evidence.** An older payload decodes; the catalog lists exactly the documented actions;
the guards pass; the docs state that the note is not an instruction field.

## 8. Failure, cancellation, restart and contention

**Stale transition.** A typed conflict naming the current version; the caller re-reads and retries. No
partial state.

**Child cancellation.** The claim keeps its state and its lease. When the lease expires the parent can
release or re-offer it; nothing is reclaimed automatically for a live run.

**Parent cancellation.** The group's claims remain; a subsequent run in the group can adopt them through
the existing handoff action.

**Daemon restart.** Claims are durable; a resumed child re-reads the board rather than trusting memory.

**Two children, one claim.** The CAS admits exactly one; the other is told it lost and re-reads.

**Claim completed twice.** The second attempt is a stale-version conflict, not a silent success.

## 9. Compatibility and migration

- Two additive columns; existing rows read with nulls.
- The projection gains optional fields; an older frontend ignores them.
- The four existing actions are unchanged; the new actions are additive.
- `ClaimTarget` is unchanged: an instruction reference is a separate field, because conflating "what is
  owned" with "where the instruction lives" makes a claim unreadable as an ownership statement.
- Downgrade is not supported and is not claimed.

## 10. Required tests

**Store.** Note round-trip and bound; instruction reference round-trip and traversal refusal; lease
default and ceiling; migration on a populated database.

**CAS.** Complete, block and unblock succeed at the current version; stale version is a typed conflict;
wrong actor refused; double completion refused.

**Authority.** A child transitions its own claim; it cannot transition a sibling's; it cannot transition a
grandchild's through the parent's group; the parent can transition any claim in its group.

**Assignment.** Parent creates a dependency chain and a child sees an unsatisfied prerequisite; completing
the prerequisite makes the dependent claim actionable.

**Lease.** A lease expires and the claim is re-offerable; a live lease is not reaped.

**Projection.** Additive fields decode when absent; the board filter returns only the caller's claims.

**Guards.** The catalog lists exactly the documented actions; the action-set guard passes.

## 11. Required verification commands

~~~bash
cargo test -p codegg-core --lib workstream_claim
cargo test -p codegg --lib tool::task
cargo test -p codegg-core --lib session::schema
cargo test -p codegg --test tool_catalog

python3 scripts/check_tool_catalog.py
python3 scripts/check_project_catalog_invariants.py
python3 scripts/check_frontend_action_set.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py

scripts/verify.sh quick
~~~

No full sweep or clippy run is required by this plan. Report exactly what ran in the closure record.

## 12. Documentation updates

- The tool description for `task`: the three new actions, the lease parameter and its default, and the
  note bound.
- `architecture/tool.md`: the claim lifecycle, who may transition what, and the rule that the note is
  not an instruction field.
- The generated catalog: regenerate only.
- The user-facing delegation section: how a parent assigns work, and what a child can and cannot change.

## 13. Acceptance criteria

1. A child can complete, block and unblock its own claim; a stale version is a typed conflict.
2. A child cannot transition a claim it does not own, and there is no parameter by which it names another
   actor.
3. A parent can create, adjust and release its group's claims, including with dependencies.
4. A lease set at creation expires, and the claim becomes re-offerable; a live lease is not reaped.
5. A note is bounded and round-trips; an over-long note is refused before write.
6. An instruction reference round-trips opaquely and refuses a traversal path.
7. `board` with the owner filter returns only the caller's claims.
8. Every transition produces one event with actor, version and lease generation.
9. An older projection payload decodes.
10. Subagent planning-tool denial is unchanged, asserted by the existing test.
11. `scripts/verify.sh quick` passes, and the closure record states exactly which commands ran.

## 14. Stop conditions

1. **ADR-0069 chooses child checklists.** Stop; this milestone is superseded rather than adapted.
2. **The action enum must grow beyond the three** to express the ask. Stop and report; a fourth spelling of
   the same transition is surface sprawl.
3. **The note wants to become an instruction field** — longer than its bound, or carrying prose steps.
   Stop; that is the corpus's job.
4. **The actor model cannot express "own claim only"** without a new authority. Stop and report the shape
   needed; a check that merely refuses is weaker than an absent parameter.
5. **Lease expiry would reap a live child.** Stop; the default is wrong, and the failure mode is lost work.
6. **The migration number collides** with M001's or P001's landed migration. Renumber.
7. **A frontend cannot decode an older payload** because a field was not optional. Stop and make it
   optional; compatibility is not negotiable for a projection.

## 15. Closure evidence required

A closure record at `plans/closure/planning-corpus/P002-status.md` carrying: each acceptance criterion
mapped to its test; the CAS conflict cases observed; the lease-expiry test's timings; the guard results; the
action list as it appears in the regenerated catalog; and everything not run.

## 16. Handoff notes

**This completes a surface; it does not invent one.** If a change adds a store, a table family or a tool,
the design has drifted.

**Keep the note short.** It exists so a child can say why it stopped. A note that grows into a plan is a
signal that the corpus link is missing, not that the bound is too small.

**Do not resolve the instruction reference here.** Storing it is this milestone; resolving it is P001's
resolver, and duplicating that logic would create the second parser the roadmap refuses.

**Every new action needs a guard update and a catalog regeneration.** A hand-edited catalog is the defect,
not the fix.
