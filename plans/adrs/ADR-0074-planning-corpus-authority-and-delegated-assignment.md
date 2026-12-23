# ADR-0074 — Planning Corpus Authority and Delegated Assignment Mediation

Status: accepted
Date: 2026-11-28
Decision owners: repository owner (David Bowman)

Related specification sections:

- `plans/000-long-term-specification.md` §16 (durable multilevel agent-run hierarchy),
  §24 (protocol and storage requirements), §26 (reliability and recovery), §29 (system invariants)
- `plans/002-long-term-roadmap.md` Phase 19 (operational hardening and scale closure)

Affected subsystem roadmaps:

- `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md`
- `plans/subsystems/todo-state-scale-and-truthfulness-roadmap.md` (its deferred M002 scope moves here)

Research records this decision rests on:

- `research/codegg-plan-linked-instructions-2026-11-28.md`
- `research/codegg-planning-backend-reconciliation-2026-11-28.md`

Related ADRs:

- `plans/adrs/ADR-0003-long-horizon-work-state-and-context-epochs.md` — accepted. This ADR does not
  reopen it: the checklist stays a bounded projection, and the durable plan stays the authority for
  structure.
- `plans/adrs/ADR-0032-agent-workstream-coordination-and-shared-checkout-ownership.md` — accepted.
  This ADR promotes the workstream claim store from coordination to the delegation channel.

## Context

The owner asked for a planning system baked into the harness: instructions that stay reliable across
compactions, canonical as Markdown so changes are auditable, inspectable by the user, optionally
attached to checklist items, and usable by delegated agents without letting those agents rewrite the
plan.

Three findings shape the decision.

**Most of the machinery exists, in four disconnected places.** A goal carries a `plan_path` whose
whole file is read and digested. `WorkPlan` carries item descriptions, acceptance criteria, evidence,
dependencies and revision-checked updates. The Eggplan binding implements a "repository is canonical,
CodeGG mirrors it, digests reconcile" authority model, but for a structured plan store rather than
prose. And the workstream claim store carries durable, leased, dependency-aware ownership with
compare-and-swap and an event log.

**The delegated-agent proposal was wrong in one specific way.** Giving each subagent its own checklist
would create a second assignment truth that the parent cannot see without a new cross-session write
authority, and it cannot express dependencies, leases or handoff. The claim store already expresses all
of those, and it is already reachable by a child wherever the child's palette includes `task`: the
subagent denial list removes exactly `todowrite`, `todoread`, `plan_enter` and `plan_exit`.

**Eggplan cannot be the prose corpus.** It is excellent at plan structure and closure evidence, but its
store keeps one `plan.json` per plan with revisions as compare-and-swap tokens rather than retained
versions, it has no document or section model, and its Markdown import is explicitly loss-aware. Its
own documentation states that Markdown is never canonical repository state — the opposite of the
requirement here.

## Decision drivers

1. **Stability across compaction** — the model must be able to recover where it is after its narrative
   is summarised away.
2. **Bounded context** — instruction bodies must never be resident; a long-horizon list must not cost
   tokens proportional to its length on every turn.
3. **Auditability** — every change to intent attributable, ordered, and with prior content recoverable.
4. **One truth per fact** — no second state surface that can drift.
5. **Reuse over invention** — prefer an existing authority, with its guard, over a new store.
6. **Optionality** — none of it required for an ordinary session.
7. **Reversibility** — the corpus is files; the assignment is claims; either can be abandoned without a
   data migration of the other.

## Considered options

### Option A — child checklists with a cross-session todo authority

Give each delegated run its own `TodoState`, and let the parent write it.

- *Benefits:* familiar shape; no new primitive; a child can self-author steps.
- *Costs:* a second assignment truth; a new cross-session write authority keyed on run parentage; no
  dependencies, leases or handoff; the parent's view needs a new projection; the deliberate "subagents
  never see planning tools" stance is reversed.
- *Failure modes:* a killed child leaves `in_progress` rows forever; two children claim the same work
  with no conflict detection; the parent's view and the child's disagree with nothing to reconcile them.

### Option B — claim store canonical for assignment, documents for prose, WorkPlan for structure

- *Benefits:* every property in §"Decision drivers" already exists in some component; dependencies and
  CAS are native; a dead child's work is re-offerable; the audit trail is an event log; no stance is
  reversed.
- *Costs:* the claim tool surface is incomplete and must be finished (complete/block/unblock, leases, a
  bounded note, an instruction reference); a corpus needs a new read root outside the workspace.
- *Failure modes:* claims are misused as instructions; the corpus root widens authority beyond a read
  grant; the claim surface grows into a second task tracker.

### Option C — Eggplan canonical for the whole planning system

- *Benefits:* revision CAS, immutable evidence, deterministic closure, hardened writes already built and
  guarded.
- *Costs:* a dependency on an external pinned crate for a new general feature; its Markdown and
  projection crates are forbidden in the production graph by a recorded guard; it has no section model
  and no plan history; prose (ADRs, a registry) does not round-trip.
- *Failure modes:* the corpus becomes JSON, the user loses diffable prose, and "auditable" becomes a
  revision counter with no history.

### Option D — corpus inside each checkout

- *Benefits:* no new read authority; the workspace root already covers it.
- *Costs:* one corpus per worktree, so a step created in one checkout addresses a section that may not
  exist in another; a confined child sees a different corpus from its parent.
- *Failure modes:* divergence between worktrees presented as one plan; silent loss of links.

## Decision

Adopt **Option B**, with these binding choices:

1. **Four layers, one owner each.** The **corpus** is canonical for prose intent (ADRs, registry,
   subsystem and implementation documents) and lives in a history medium. The **plan** is canonical for
   structured intent and stays `WorkPlan` for this line. The **assignment** is canonical in the
   workstream claim store. The **attention** surface is the checklist, parent-scope only.
2. **The corpus is one repository per project, outside the workspace**, registered as a **read-only**
   root. It is never a writer root and never an execution root. Agents write corpus documents only
   through the existing writer fence, and CodeGG commits the result, so every change is attributable.
3. **Git is the history medium.** Git is not required by the specification, but a content-retaining
   history medium is: a digest ledger that records *that* a document changed without keeping what it
   said is not audit. Git is the cheapest sufficient medium.
4. **A checklist item carries an address, never instruction text**: a document path, a section anchor,
   and a section digest computed by the harness. The body is fetched on demand with the ordinary read
   tool.
5. **Delegation runs through claims, not checklists.** A subagent keeps no planning tools. The parent
   offers, adjusts and releases claims; the child transitions its own. The claim surface is completed
   to make that usable.
6. **`subagent_todo_access` is removed**, not reserved. With claims as the delegation channel there is
   no switch to keep.
7. **Eggplan is not adopted for the corpus.** It remains the option for plan structure if dependency
   readiness and host-evidence closure become requirements; the upstream gaps that would make that
   worthwhile are recorded in `research/eggplan-gaps-for-codegg-planning-2026-11-28.md`.

## Consequences

**Positive.** One truth per fact. A long-horizon run can be resumed from the corpus and the claim board
after any number of compactions. The injected block becomes cache-stable. Delegated work gains leases
and conflict detection it would not otherwise have. Nothing new is required for an ordinary session.

**Negative.** Two new surfaces to keep bounded: the corpus root authority and the claim surface. The
corpus lives outside the checkout, which is a new concept for users to learn. A read grant outside the
workspace must be defended by a guard, and it is the kind of authority that tends to widen if nobody
watches it.

**Neutral.** `WorkPlan` stays the plan layer, so the Eggplan decision is deferred rather than
reversed. The checklist's own scale work (M001) is unchanged and remains a prerequisite for links,
because an address on a positional id is not durable.

## Compatibility and migration

- New configuration keys, all optional and defaulted: corpus enablement, corpus root override, and the
  spine's byte budget.
- Removing `subagent_todo_access` is a config-surface change. The policy struct does not deny unknown
  fields, so an existing file still parses; the key becomes inert and is documented as removed.
- Projection and event payloads gain optional, defaulted fields. An older frontend decodes them.
- Storage gains one additive binding table for corpus identity; the migration number is taken at
  handoff, after M001's v96.
- No breaking change to `WorkPlan`, the claim store's existing rows, or the checklist's storage.

## Security and reliability implications

- The corpus root is a **read** grant only. It must be excluded from writer roots, execution roots and
  sandbox write allowances, and a guard must assert that exclusion rather than a comment.
- Document paths are normalised and must resolve inside the corpus root; traversal, symlinks and
  absolute paths are refused.
- A missing or unreadable corpus degrades to a typed `unavailable` outcome. It never stalls a turn and
  never fabricates an instruction.
- Commit attribution names the session and turn. A dirty working tree is visible as dirty before it is
  committed.
- Claim transitions are compare-and-swap; a stale version is a typed conflict, never a silent overwrite.

## Verification

The decision is implemented correctly when all of the following hold, each by test rather than review:

1. A section digest is section-scoped: editing one section does not change another's.
2. The injected spine is byte-identical across turns when nothing changed.
3. With the maximum supported item count, the injected projection stays under its stated ceiling, with
   the measured value recorded.
4. A broken or ambiguous address is refused at write time and leaves the prior list unchanged.
5. An unavailable corpus degrades rather than failing the turn.
6. A child cannot write the corpus, asserted by authority.
7. A child can complete or block its own claim and cannot touch a sibling's.
8. A killed child's claim does not block its group indefinitely.
9. An unlinked, corpus-free, claim-free session is byte-identical to the baseline.
10. The corpus root is absent from every writer and execution grant, asserted by guard.

## Supersession

None. This ADR does not supersede ADR-0003 (the checklist remains a bounded projection) or ADR-0032
(the claim store keeps its coordination role and gains the delegation role). It supersedes the earlier
proposal, recorded only in the research records, to give subagents their own checklists.
