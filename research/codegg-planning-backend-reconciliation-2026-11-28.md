# Planning corpus backend: reconciling the blackboard and Eggplan

Research record — 2026-11-28 (second pass)
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`
Companion record: `research/codegg-plan-linked-instructions-2026-11-28.md`
Scope: research and design only. No production code was changed and no build, test or verification
command was run.

## 1. The two questions

The first record proposed giving subagents their own checklists and reversing the deliberate "subagents
never see planning tools" stance. Two objections were raised, and both are better than that proposal:

1. **CodeGG already has a blackboard.** Maybe that should be canonically the delegation channel, and
   subagents should continue to have no planning tools at all.
2. **Is Eggplan viable for this general purpose?** Git is not a hard requirement; the requirement is
   that changes are auditable. Git was one way to get that.

This record answers both from source. The short version: the blackboard is a stronger delegation
primitive than a child checklist and it already exists, but its *tool surface* is missing the two
actions the ask needs. Eggplan is an excellent fit for plan structure and a poor fit for prose
intent, and **it does not by itself provide change history** — which is the one property the ask
actually requires.

## 2. What the blackboard actually is

Not a message board. It is a durable, leased, dependency-aware claim store.

| Element | Evidence |
|---|---|
| Claim store | `codegg_core::workstream_claim::WorkstreamClaimStore` |
| Target | `ClaimTarget::Task(AgentTaskId)` or `Path(String)` or `Interface(String)`; the strings are normalised and bounded by `MAX_CLAIM_TARGET_BYTES = 256` |
| State | `ClaimState::{Offered, Claimed, Released, Blocked, Completed}` |
| Owner | `ClaimActor::{Principal, Run}` |
| Dependencies | `WorkstreamClaimDependency` with `ClaimPrerequisite::{Claim, Run}`; up to `MAX_CLAIM_DEPENDENCIES = 32` per claim |
| Concurrency | `ClaimCas` carries `expected_version` and `expected_lease_generation` |
| Leases | `MAX_CLAIM_LEASE_MS` is 24 hours |
| Bounds | `MAX_CLAIMS_PER_GROUP = 128`, `MAX_CLAIM_EVENTS_PER_GROUP = 4096`, idempotency key 128 bytes |
| Transitions (store) | `ClaimTransition::{Renew, Release, Block, Unblock, Complete, Handoff, AcceptOffer}` |
| Audit | `WorkstreamClaimEvent` records actor, action, version and lease generation per change |
| Model surface | the `task` tool's `board`, `claim`, `release_claim` and `request_handoff` actions |

Two facts settle the first question.

**The claim lifecycle is already a checklist lifecycle.** Offered, claimed, released, blocked,
completed map onto pending, in progress, cancelled, blocked, completed. The vocabulary the ask needs
already exists, at the durable layer, with dependencies and optimistic concurrency.

**The denial list is narrower than "no coordination".** The subagent filter removes exactly
`todowrite`, `todoread`, `plan_enter` and `plan_exit`. It does **not** remove `task`.
Where a child's agent palette includes `task` — the nested-delegation case — the board actions are
already reachable, scoped to its group actor. The stance was never "children have no durable
coordination state". It was "children do not get planning tools". Those are different, and the
existing design already chose the first.

## 3. Where the blackboard beats a child checklist

Each of these is a property a child checklist cannot express without new machinery:

1. **The parent already sees and changes it.** `board` reads the group; `claim` and
   `release_claim` act on it with CAS. A child `TodoState` would need a new cross-session write
   authority and a new read projection before a parent could even observe it.
2. **Dependencies are native.** A claim can require another claim or another run. A checklist has
   ordering and nothing else.
3. **A dead child does not hold work forever.** Claims carry lease generations, and the store supports
   renew/release and handoff. A todo row left `in_progress` by a killed child stays that way.
4. **Concurrency is already solved.** Version plus lease generation is exactly the compare-and-swap
   the checklist lacks and that the first record deferred to a later milestone.
5. **It is shared by construction.** Claude Code moved from todos to tasks precisely because subagents
   needed to "coordinate on a shared todo list"; the blackboard is that shared surface, already
   built, already guarded, with an event log.

Point 5 is the reconciliation: the coordination problem Claude solved by sharing a task list is solved
here by a claim store, not by giving every child its own list. Copies of a list coordinate nothing.

## 4. Where the blackboard falls short today

Four gaps, all narrow, all additive. They are why the primitive is not yet usable as the assignment
channel.

1. **A child cannot mark a claim complete or blocked through a tool.** The store has
   `Complete`, `Block` and `Unblock` transitions, but the `task` tool's action set is only
   `board`, `claim`, `release_claim` and `request_handoff`; the dispatch matches exactly those
   four. So the "signal complete or blocked" half of the ask is not expressible today, even though the
   domain supports it.
2. **The tool cannot set a lease.** The `claim` action constructs `NewWorkstreamClaim` with
   `lease_expires_at: None`, hardcoded. The store supports leases; the surface does not use them, so
   a crashed child's claim does not expire from the tool's point of view.
3. **A claim cannot point at an instruction.** `ClaimTarget::Interface` is the nearest thing, but a
   target names *what is owned*, not *where the instruction lives*. A 256-byte target is enough for
   `doc#anchor`, so the field can carry it — but conflating the two makes a claim unreadable as an
   ownership statement.
4. **There is no note.** `WorkstreamClaimEvent.action` is an action label. "Stopped because the
   migration conflicts with v95" has nowhere bounded to live, unless it goes into the run transcript,
   which is exactly what compaction erodes.

None of these requires a new store, a new table or a new tool family. Three are parameter or variant
additions on an existing action; the fourth is a bounded field on an existing record.

## 5. Recommendation for delegation

**Uphold the stance. Subagents keep no planning tools.**

- The child's assignment is its **claim set**, not a checklist. `board` filtered to its own actor is
  its work list: durable, dependency-ordered, parent-adjustable.
- The parent seeds claims at spawn (with dependencies), adjusts them as conditions change, and reads
  progress from the board. That is the "parent can start an agent with several todos" requirement,
  expressed in the primitive that already has ownership and CAS.
- The child transitions its own claims. Complete, blocked and a bounded note are the signal; the parent
  decides whether the plan changes.
- The child reads the corpus but cannot write it. Its assignment carries the address, so it can fetch
  the section with the ordinary read tool.

What this deletes from the earlier proposal: a child `TodoState`, a cross-session todo write
authority, a parent-to-child todo API, and the reversal of the planning-tool denial. What it keeps:
the address, on-demand resolution, and the bounded projection.

**Consequence for configuration.** `subagent_todo_access` is then dead for good, and should be
removed rather than retained. The first record recommended keeping it because it looked like the
switch for delegated checklists; if the blackboard is the delegation channel, the switch should not
exist at all. This is a decision, not a discovered fact, and the M001 plan now states it as
contingent rather than reserved.

## 6. Is Eggplan viable?

### 6.1 What it is

From the pinned checkout (`0dd33b76`, the revision CodeGG already depends on):

- **A repository-local planning and evidence mechanism.** It models bounded plans, derives dependency
  readiness, records observations, and assesses closure from structured state. It does not schedule or
  execute work.
- **A file-backed store** under a repository-local state root. In Eggplan's own words, `config.toml`,
  `plans/<plan-id>/plan.json`, an append-only `evidence/` directory, `supersessions/`, and
  `closure.json` with a recoverable pending-closure record alongside it.
- **Revision-checked writes.** Creation starts at revision zero; an update requires exactly the current
  revision and a candidate one greater; stale calls return a typed conflict. The plan envelope carries
  storage schema version, a validated plan, and a SHA-256 digest of canonical bytes, revalidated on
  open.
- **Immutable evidence.** Append-only, idempotent by id plus canonical bytes, conflicting on the same id
  with different content. Bounds: 10,000 observations per plan, 1 MiB each, 16 MiB per plan.
- **Deterministic closure from evidence.** Closure takes the repository lock, recaptures the Git subject
  twice, requires equality, and refuses with typed errors on staleness, drift or capture failure.
  Closure cannot be reached by ordinary CAS.
- **Hardened writes.** Symlink rejection, staging in the destination directory, `sync_all`, atomic
  persist, directory sync, recoverable pending-closure transactions.

### 6.2 What it is excellent at

Everything the checklist is bad at: bounded plan structure, dependencies, acceptance criteria, evidence
that cannot be fabricated by the model, closure that requires host evidence, revision CAS, digests, and
a single-owner authority boundary with its own guard. If the question were "what should own plan
structure", Eggplan would be the answer and `WorkPlan` would be the mirror.

### 6.3 What it lacks for this purpose

1. **No change history for plan bodies.** The documented layout keeps one `plan.json` per plan. The
   revision is a CAS token, not a retained version. Evidence and closures are immutable; plan bodies
   are overwritten. So Eggplan alone does **not** satisfy "changes made are auditable" — you would get
   a current state and a promise that it was written once, not a history of what changed.
2. **No document or section model.** Eggplan models plans, items, criteria and observations. It has no
   concept of "section 7 of this document" and therefore no home for a reference like
   `doc#anchor`. The address is a corpus concept, not a plan concept.
3. **Lossy Markdown.** `eggplan-markdown` does bounded, loss-aware import and deterministic
   rendering, with a native marker plus a JSON fence and a documented CodeGG subset; it reports
   `dropped_fields` and limits itself to 16 MiB, 20,000 lines and 256 sections. That is a good
   interchange format for *plans*. It is not a home for ADRs, a registry table, or free prose: import
   is explicitly loss-aware.
4. **The production graph deliberately excludes it.** `Cargo.toml` pins three crates and states that
   `eggplan-cli`, `projection`, `markdown` and `integrations` "must never enter the production
   graph", enforced by `scripts/check_work_plan_repository_binding.py`. Using the Markdown and
   projection crates is therefore a recorded decision to widen that boundary, not a dependency bump.
5. **It is an external pinned dependency with an upstream release cadence**, already carrying a
   reviewed-pin discipline and a frozen digest matrix. Making it canonical for a new general feature
   raises the cost of every future bump.

### 6.4 Verdict

**Viable for plan structure, not for the corpus.** If the design wants dependency readiness, host
evidence and deterministic closure, Eggplan is the strongest available owner and `WorkPlan` stays a
mirror. It cannot canonically hold ADRs, a registry, or section-addressable prose, and it cannot
provide the change history the ask requires. Using it would also widen a guard that currently forbids
its Markdown surface, which is an explicit decision.

## 7. The audit requirement, without assuming Git

The requirement is auditability, not Git. What audit actually needs is: every change attributable,
ordered, and replayable, with the prior content recoverable. Three ways to get it:

| Option | Attributable | Ordered | Prior content recoverable | Human-diffable | Cost |
|---|---|---|---|---|---|
| **Git repository** | yes, by author and commit | yes | yes | yes, native tooling | low; an existing capability |
| Append-only ledger of `path, sha256, revision, actor, turn, time` | yes | yes | **no** unless blobs are stored | no; a log, not a diff | low to write, high to use |
| Content-addressed blobs plus a manifest | yes | yes | yes | no; you diff by extracting | real: reimplement a Git subset |

The middle option is the trap: it looks like audit, but it records *that* a document changed without
retaining what it said. Adding blobs to it produces the third option, which is a Git subset with no
ecosystem. So the honest conclusion is: **Git is not a hard requirement, but a content-retaining
history medium is, and Git is the cheapest sufficient one.**

A fourth option deserves a mention because it combines the existing pieces: put Eggplan's own store
under Git. `plan.json` is JSON and diffable, so `git diff` gives plan-history audit while Eggplan
gives CAS and closure. That is a legitimate architecture — it is simply a *structured* corpus rather
than a prose one, and it does not serve ADRs.

## 8. The reconciled architecture

Four layers, each canonical for exactly one thing, no overlap:

| Layer | Canonical for | Backend | Audit | Who writes |
|---|---|---|---|---|
| **Corpus** | prose intent: ADRs, registry, subsystem and implementation documents | documents in a history medium (Git recommended) | diff plus history | parent, with approval; never a child |
| **Plan** | structured intent: items, dependencies, acceptance, evidence, closure | `WorkPlan` today; Eggplan if dependency and closure rigour is wanted | revision plus evidence | parent |
| **Assignment** | who owns which piece, and what is ready | the **blackboard** (workstream claims) | versioned events | parent offers, child transitions |
| **Attention** | what the model is doing right now | the checklist | none needed | parent only |

The link runs through the layers, not around them: a **claim** carries the assignment and is the
child's work list; a **todo** carries the parent's attention and may reference a corpus section; a
**plan item** carries the acceptance criteria. One address, three consumers.

This is why the earlier proposal was wrong in one specific way: it tried to give the child a
*smaller copy of the parent's attention surface* instead of the *assignment surface the parent
already controls*. Claims are the assignment surface.

## 9. What survives from the first record, and what changes

**Survives unchanged:**

- Link, never copy. Instruction text lives in the corpus; the item holds an address and a section
  digest.
- Section-scoped digests, because a whole-file digest flags every item when any section changes.
- Bounded, on-demand resolution through the existing read tool; no second reader, no second parser.
- The bounded projection and the cache-tier split: a `SlowChanging` spine, no timestamps or counters
  in the injected text.
- Optionality: an unlinked, corpus-free session behaves exactly as today.

**Changes:**

- No child checklist, no child planning tools, no cross-session todo authority. Replaced by claims.
- `subagent_todo_access` is removed rather than reserved.
- The delegation plan is a *surface completion* of the blackboard (complete/block/unblock, leases, a
  bounded note, an instruction reference), not a new subsystem.
- Eggplan is an option for the plan layer, not the corpus, and only with an explicit guard decision.

## 10. Decision matrix

| Decision | Option A | Option B | Recommendation |
|---|---|---|---|
| Delegation channel | child checklist (new authority) | blackboard claims (exists) | **B** |
| Planning tools for children | enable | keep denied | **keep denied** |
| Prose corpus backend | Git documents | Eggplan | **Git**, because Eggplan has no section model and no plan history |
| Plan structure backend | `WorkPlan` | Eggplan | **`WorkPlan`** for this line; Eggplan only if dependency and closure rigour is the goal |
| Audit medium | Git | digest ledger | **Git**; a ledger without blobs is not audit |
| `subagent_todo_access` | keep | remove | **remove**, contingent on the delegation decision |

## 11. What a plan must prove

1. A parent can seed claims with dependencies at spawn, and a child can read the board and see exactly
   its own assignment.
2. A child can transition a claim to completed and to blocked through a tool, and the transition is
   CAS-checked; a stale version is a typed refusal.
3. A parent can adjust a live child's claims; a child cannot touch a sibling's or a grandchild's.
4. A killed child's claim does not block its group indefinitely (lease expiry or handoff).
5. A claim carries an instruction address, and resolving it returns a range and a digest without the
   body.
6. A child cannot write the corpus, asserted by authority rather than by prompt.
7. An unlinked, corpus-free, claim-free session is byte-identical to the baseline.
8. If Eggplan is used: the guard change is explicit, the pinned revision is recorded, and a plan-body
   change is recoverable from the history medium — the test that proves the audit requirement is met.

## 12. Open questions for the owner

1. Is the blackboard definitively the delegation channel (removing `subagent_todo_access`), or a
   bridge until child checklists are reconsidered?
2. Should a claim carry an instruction reference as a fourth target kind, a separate field, or reuse
   `Interface`?
3. Should leases be exposed on the tool surface, and what is the default for a delegated claim?
4. Does the plan layer stay `WorkPlan`, or is Eggplan promoted for new work with the Markdown and
   projection crates admitted to the production graph?
5. Corpus history: a Git repository (recommended), or an in-product content-addressed store if Git is
   genuinely unwanted?
6. If a claim can be completed by a child, does completion need host evidence, or is the child's
   assertion enough for the assignment layer while closure evidence stays with the plan layer?

## 13. Evidence and limits

Repository evidence is cited by symbol and module. Three limits are stated rather than glossed:

- "A child can already reach the board" follows from `task` not appearing in the subagent denial
  list. Whether every child agent's palette includes `task` is an agent-definition question, not a
  hard denial, and a plan must confirm it for the agents it relies on.
- "Eggplan keeps no revision history" is derived from its documented store layout, which lists one
  `plan.json` per plan and no per-revision objects. It is a reading of the documented layout, not an
  experiment.
- The four blackboard gaps were verified against the tool schema's action enum and the dispatch match,
  both of which list exactly four workstream actions.

Eggplan source read from the local Cargo checkout of the pinned revision
(`eggplan-9288106781712897/0dd33b7`): `README.md`, `architecture/repository.md` and
`crates/eggplan-markdown/src/lib.rs`. No network source was used in this pass.
