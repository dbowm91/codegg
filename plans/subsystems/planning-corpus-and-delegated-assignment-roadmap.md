# Planning Corpus and Delegated Assignment Roadmap

Status: closed

Long-term references:

- `plans/000-long-term-specification.md` §16 (durable multilevel agent-run hierarchy), §24 (protocol
  and storage requirements), §26 (reliability and recovery), §29 (system invariants)
- `plans/002-long-term-roadmap.md` Phase 19 (operational hardening and scale closure)

Related ADRs:

- `plans/adrs/ADR-0074-planning-corpus-authority-and-delegated-assignment.md` — **proposed**, and the
  gate for every milestone here.
- `plans/adrs/ADR-0003-long-horizon-work-state-and-context-epochs.md` — accepted; the checklist stays a
  bounded projection and the durable plan stays the structural authority.
- `plans/adrs/ADR-0032-agent-workstream-coordination-and-shared-checkout-ownership.md` — accepted; the
  claim store gains the delegation role without losing its coordination role.

Research records:

- `research/codegg-plan-linked-instructions-2026-11-28.md`
- `research/codegg-planning-backend-reconciliation-2026-11-28.md`
- `research/eggplan-gaps-for-codegg-planning-2026-11-28.md`

## 1. Purpose and ownership boundary

Make a long-horizon run **resumable from durable intent** rather than from a summarised narrative: a
planning corpus of Markdown documents that survives any number of compactions, checklist items that
*address* sections of it instead of copying them, and a delegated agent whose assignment is a durable
claim rather than a private copy of the parent's list.

Owned surfaces:

| Surface | Where |
|---|---|
| Corpus identity, root and history | a new application-layer module beside `src/work_plan_repository_binding.rs`, plus one additive binding table |
| Section addressing and resolution | a new pure module in `crates/codegg-core` |
| Checklist address field and detail resolution | `crates/codegg-core/src/task_state/` and `src/tool/todo.rs` |
| Injected spine | `src/context/block_builder.rs` and the prompt block kinds |
| Delegated assignment | `crates/codegg-core/src/workstream_claim.rs` and the `task` tool's workstream actions |

Explicitly not owned: `WorkPlan` storage, `Goal`, the scheduler, the writer permit, frontend layout,
and Eggplan itself.

The line's organising rule, from the ADR: **one truth per fact.** Prose intent lives in the corpus,
structure in `WorkPlan`, ownership in claims, attention in the checklist. No layer mirrors another's
job.

## 2. Work classification

### Invariants

- **I1 — an item carries an address, never instruction text.** The body is fetched, never stored twice.
- **I2 — the injected block is byte-stable.** No timestamps, counters or revision numbers in the text.
- **I3 — the visible projection is capped independently of document and item count.**
- **I4 — a stale instruction is reported, not silently followed.** Section-scoped digest, precise to the
  section.
- **I5 — the corpus is a read grant.** Never a writer root, never an execution root.
- **I6 — a rejected address leaves the previous list unchanged.**
- **I7 — assignment is parent-mediated.** A child transitions its own claims and cannot name anyone
  else's.
- **I8 — optionality is a tested property.** No corpus, no links and no claims must behave exactly as
  today.

### Capabilities

- **C1** — a checklist item can reference a document section and resolve it on demand.
- **C2** — a user can inspect the corpus with ordinary tools (open, diff, log) and jump from an item to
  its section.
- **C3** — a parent can seed, adjust and release a child's claims; a child can complete or block them.
- **C4** — the corpus is auditable: attributable, ordered, prior content recoverable.

### Infrastructure

- **C5** — corpus identity and an additive binding table.
- **C6** — a bounded section resolver (slug, explicit id, ambiguity refusal, digest, line range).
- **C7** — corpus repository lifecycle: init, per-turn commit, dirty detection, offline degradation.
- **C8** — a cache-tier split for the injected spine.

### Polish

- **C9** — item rows show address and staleness.
- **C10** — an editor jump from an item to its resolved section.

## 3. Non-goals

1. **No child planning tools.** Subagents keep the existing denial. This reverses the first research
   record's proposal and it is the ADR's decision.
2. **No prose in checklist items.** An item has an address, not an instruction body.
3. **No Eggplan for the corpus.** It has no section model and no plan history. Its adoption for plan
   structure is deferred, not rejected.
4. **No digest-only audit ledger.** A log that records that a document changed without keeping what it
   said is not audit.
5. **No per-worktree corpus.** One corpus per project, or none.
6. **No corpus mirror in SQLite.** Identity and binding only; never a second copy of the prose.
7. **No second reader and no second Markdown parser.** The ordinary read tool reads sections.
8. **No sixth checklist status.** Completion disposition, not status.
9. **No new UI framework.** The existing task overlay and editor panel gain rows and a jump.
10. **No corpus migration tooling for other harnesses.** Import from another tool's plan files is out of
    scope; Eggplan's Markdown import is the only interchange considered, and only for plans.

## 4. Current state

At baseline `77f32eb`. Cited by symbol; details and the argument are in the research records.

- A goal may carry a `plan_path`; the harness reads the **whole** file when it is under the workspace
  root, otherwise records `plan_unavailable`, and digests the whole content. There is no section
  addressing.
- `WorkPlan` items carry description (1024 chars), up to 16 acceptance criteria (512 chars each),
  evidence, dependencies and revision-checked updates. There is no document reference.
- An external-plan binding already implements repository-canonical, mirror-second, digest-reconciled
  authority for Eggplan, with a stable per-item id map and a single-owner guard.
- The workstream claim store carries `ClaimState::{Offered, Claimed, Released, Blocked, Completed}`,
  targets `Task`/`Path`/`Interface` (256 bytes), 32 dependencies, compare-and-swap on version and
  lease generation, leases to 24 hours, and a 4096-event audit log.
- The `task` tool exposes only `board`, `claim`, `release_claim` and `request_handoff`; the
  `claim` action hardcodes `lease_expires_at: None`. Complete, block and unblock exist in the store
  and are unreachable from the model.
- The subagent filter removes `todowrite`, `todoread`, `plan_enter` and `plan_exit`; it does not
  remove `task`.
- The checklist block is injected at `CacheClass::Volatile` with a session-scoped id, and a test pins
  that tier.
- `subagent_todo_access` and `update_frequency` parse and are read by nothing.

## 5. Target architecture

~~~
corpus (documents, history)      plan (WorkPlan: items, acceptance, evidence)
        |                                  |
        |  address: doc#anchor             |  assignment: claim
        v                                  v
   checklist item  --- resolves --->  section body        delegated child
   (attention, parent only)           (read on demand)     (claim set, no planning tools)
~~~

Four rules make it hold:

1. **The address is the only thing duplicated.** A document path, an anchor and a section digest. The
   digest is computed by the harness from the resolved body, never accepted from the model.
2. **Resolution is two-phase and bounded.** Proving at write time costs a receipt; retrieving at read
   time costs a range; the body is paid for only by an explicit read.
3. **The injected spine is a map, not the territory.** Document inventory, pinned standing instructions
   and the item window, byte-stable, in a cacheable tier.
4. **Assignment is claims.** Dependencies, leases and compare-and-swap already exist there; a checklist
   copy would have none of them.

## 6. Dependency graph

**Hard**

- Every milestone → **ADR-0074 acceptance** (accepted 2026-11-28; satisfied). It fixes the corpus
  location, the read grant, the delegation channel and the removal of `subagent_todo_access`.
- P001 → **todo-state M001** (closed; satisfied). An address on an item is only durable once item ids
  survive a reload and an incremental write can name an item.
- P002 → ADR-0074 only. It touches the claim store and the `task` tool, which M001 does not touch.

**Interface**

- Frontends ← the projection. Fields are additive and defaulted.
- The generated tool catalog ← tool registration. Regenerate, never hand-edit.
- The storage-layout invariant ← whichever migration lands second takes the next free number after
  M001's v96.

**Soft**

- C9 and C10 (inspection) read best after P001's resolution exists.
- P003 is gated on upstream Eggplan work, not on this line.

**Operational**

- A new read root outside the workspace needs its own guard entry, and the guards that assert writer and
  execution roots must be re-run deliberately.
- No dependency on the remote-workspace line; the corpus is a local checkout even when the workspace is
  not.

## 7. Milestones

### P001 — Corpus and section-linked checklist items

- **Class:** capability, with invariants I1–I6.
- **Objective:** a checklist item can reference a section of a project planning corpus, prove the
  reference at write time, resolve it on demand, and report staleness precisely — with the injected
  block staying bounded and byte-stable.
- **Dependencies:** ADR-0074; M001.
- **Deliverable boundary:** corpus identity plus binding table, section resolver, corpus repository
  lifecycle, `plan_ref` on items, resolution through `todoread` detail, spine split. It does not
  include claim changes, an editor jump, or Eggplan.
- **Exit conditions:** the plan's acceptance criteria hold, including the section-digest precision test,
  the byte-stability test, and a measured spine size with the maximum list stored.

### P002 — Workstream claim surface completion

- **Class:** capability, with invariants I7 and I8.
- **Objective:** a parent can assign work as claims with dependencies and a lease, and a child can
  complete, block or unblock its own claim with a bounded note and an instruction reference — every
  transition compare-and-swap checked.
- **Dependencies:** ADR-0074.
- **Deliverable boundary:** store note and lease defaults, three new tool actions, an instruction
  reference on the claim, an owner-filtered board, additive projection fields.
- **Exit conditions:** the plan's acceptance criteria hold, including stale-version refusal, sibling
  isolation, and lease expiry releasing a dead child's claim.

### P003 — Eggplan adoption for plan structure (superseded)

- **Class:** infrastructure.
- **Objective:** if dependency readiness, host evidence and deterministic closure become requirements,
  make Eggplan the plan-structure owner with its store committed to the corpus history.
- **Dependencies:** the upstream gaps in `research/eggplan-gaps-for-codegg-planning-2026-11-28.md`
  would have to close for the whole of that objective, and the store-into-corpus clause additionally
  contradicts guard rule 5 and ADR-0074 — see the correction below.
- **Deliverable boundary:** not written, and it will not be.
- **Exit conditions:** not applicable; this milestone is not planable as written.
- **Correction (2026-11-29):** this entry claimed "a superseding ADR must widen the production-graph
  guard that currently forbids its Markdown and projection crates". That was false. `eggplan-core`,
  `eggplan-repo` and `eggplan-codegg-compat` entered the production graph with no widening at
  all: the guard (the `Cargo.toml` note plus `scripts/check_work_plan_repository_binding.py`)
  forbids only `eggplan-cli`/`projection`/`markdown`/`integrations`, which plan structure
  never needed. The adoption itself shipped on the separate `eggplan-assessment-integration` line
  (roadmap closed with M001, M002, M003 and C001): `src/work_plan_eggplan.rs` is the production
  assessment facade and `architecture/work_plan.md` states the Eggplan repository `Plan` is
  canonical for repository-bound plans. The residual clause — the store "committed to the corpus
  history" — is refused **by design**, not deferred: guard rule 5 forbids copying the repository-local
  `.eggplan` state root anywhere, CodeGG opens that store read-only, `.eggplan` is excluded from the
  governed subject, and ADR-0074 keeps the corpus for prose. Superseded, not deferred.

### P004 — Corpus commit authority

- **Class:** capability, correcting P001's one unmet criterion.
- **Objective:** the trusted Git route admits staging **only** when the configuration-surface
  certificate proves no filter command is declared, so a turn that changed a corpus document
  produces one attributable commit and a clean turn produces none.
- **Dependencies:** P001 (implemented). ADR-0075 is the record this milestone produces, **accepted
  2026-11-29**.
- **Deliverable boundary:** the trusted route's admission decision for `add`, the
  `GIT_ATTR_NOSYSTEM` pin, the corpus repository precondition and its failure degradation, and the
  guard obligations. It does not create the corpus repository, does not discharge any other
  operation, and does not touch C007's private-index publication.
- **Exit conditions:** the plan's acceptance criteria hold, including a staging refusal on a
  filter-declaring repository, exactly one labelled commit per changed turn, and a guard that
  rejects an injected defect for each new obligation.

### P005 — Managed repository creation

- **Class:** infrastructure, correcting the third finding P004's closure record §10 recorded.
- **Objective:** the corpus repository has an owner inside CodeGG. A root that is an existing
  directory outside any other repository becomes a corpus repository with `main` as its unborn
  branch, while the work-tree pin stays unconditional for every operation that has a repository.
- **Dependencies:** P004 (closed; ADR-0075 accepted). ADR-0076 is the record this milestone
  produces and is **accepted 2026-11-29**; the milestone closed with the acceptance, recorded at
  `plans/closure/planning-corpus/005-status.md`.
- **Deliverable boundary:** the typed `egggit` creation entry point and its internal argv shape,
  the creation preconditions and their refusals, the corpus lifecycle step, the guard obligations,
  and the plan, ADR and docs. It does not admit creation under contained execution, does not
  re-initialize a repository that already exists, and does not change corpus storage or
  addressing.
- **Exit conditions:** the plan's acceptance criteria hold, including a fixed argv unreachable by
  plumbing, `git init` still failing through the public route, four refusals that create nothing,
  and owner acceptance of ADR-0076.

## 8. Cross-cutting requirements

**Storage.** One additive table binding project to corpus root, repository identity, head commit and
last observed digest. No prose in SQLite. The migration number is taken at handoff after M001's v96.

**Authority.** The corpus root is registered as a read root, excluded from writer roots, execution roots
and sandbox write allowances, and asserted by a guard in the shape of
`scripts/check_work_plan_repository_binding.py`. Path normalisation refuses traversal, symlinks and
absolute paths.

**Concurrency.** Claim transitions are compare-and-swap on version and lease generation. Corpus writes
are serialised per project by the daemon; two sessions editing the same document is a conflict to
report, not a merge to attempt.

**Observability.** Corpus commits name session and turn. A dirty working tree is reported as dirty
before commit. Resolution outcomes are typed: unchanged, changed, unavailable, dirty.

**Security.** The corpus is data, not instructions to the harness: a document's content is never
executed, never used to widen a grant, and never treated as a tool directive. This matters because the
corpus is model-writable at the parent scope.

**Documentation.** A user-facing section on the corpus: where it lives, how to inspect it, what a commit
means, and how to disable it.

## 9. Verification strategy

Layered, cheapest first: pure resolver unit tests in `codegg-core`; corpus lifecycle tests over a
temporary repository; checklist tests for the address field and rejection; context-block tests for the
tier and byte-stability; claim tests for CAS and lease expiry; migration tests for the binding table;
then the generated catalog and the guards, then `scripts/verify.sh quick`. No full sweep is claimed by
this roadmap.

Two measurements are required rather than asserted: the injected spine's bytes with the maximum list
stored, and the number of corpus commits a representative session produces.

## 10. Risks and decision points

**R1 — the read grant widens.** A read root outside the workspace is exactly the kind of authority that
grows into a writer root by accident. *Mitigation:* a guard that asserts exclusion from every writer and
execution list, with a self-test.

**R2 — anchor drift.** Renaming a heading silently breaks links. *Mitigation:* explicit `{#id}` for
headings likely to move; ambiguity is refused, not guessed; a changed digest is reported.

**R3 — the corpus becomes a log.** Status creeping into documents would produce a commit per status
flip. *Mitigation:* the non-goal is normative; status stays in the store.

**R4 — claim surface sprawl.** Completing the surface could turn it into a second tracker.
*Mitigation:* four actions plus three transitions, no free-form task bodies; the note is bounded and is
not an instruction field.

**R5 — commit spam.** One commit per turn that changed intent is the cadence; a turn that changed nothing
commits nothing.

**Decision point — stop and re-decide if** the spine cannot be held byte-stable and under budget, or if
the corpus root cannot be narrowed to a read grant. Both are ADR-level, not implementation-level.

## 11. Completion definition

1. An item can carry an address; a broken or ambiguous address is refused at write time.
2. Resolution returns a range and a section digest without the body; staleness is section-precise.
3. The injected spine is byte-stable and under its ceiling at the maximum list size, measured.
4. The corpus is a read-only root, guarded, with history a user can diff.
5. A parent can seed and adjust a child's claims; a child can complete or block its own; a stale version
   is a typed conflict.
6. An unlinked, corpus-free, claim-free session is byte-identical to the baseline.
7. `scripts/verify.sh quick` passes, and the closure records state exactly what ran.

P003 is not part of this definition.

## 12. Milestone status table

| Milestone | Class | Status | Plan | Blocking condition |
|---|---|---|---|---|
| P001 corpus and section-linked items | capability | **closed** — criterion 6 was the only unmet criterion and **P004 discharged it**; closure `plans/closure/planning-corpus/P001-status.md` | `plans/implementation/planning-corpus/P001-corpus-and-section-linked-items.md` | None. The condition was Git staging authority: the trusted route refused `git add` unconditionally, before the configuration-surface detector it already ran could be consulted. P004 made the route admit staging under a clean certificate, and P001's own closure record is not edited. |
| P002 claim surface completion | capability | **closed** — closure `plans/closure/planning-corpus/P002-status.md` | `plans/implementation/planning-corpus/P002-workstream-claim-surface.md` | None — ADR-0074 discharged; the surface completed with no new store, table family or tool |
| P003 Eggplan plan-structure adoption | infrastructure | **superseded — the adoption shipped on the separate `eggplan-assessment-integration` line (M001–M003 + C001, closed); the store-into-corpus clause is refused by design** | not written, and it will not be | Not blocked — obsolete. Guard rule 5 plus ADR-0074; see the §7 correction |
| P004 corpus commit authority | capability | **closed** — closure `plans/closure/planning-corpus/004-status.md` | `plans/implementation/planning-corpus/004-corpus-commit-authority.md` | None — ADR-0075 (**accepted 2026-11-29**) records the decision this milestone implements |
| P005 managed repository creation | infrastructure | **closed** — closure `plans/closure/planning-corpus/005-status.md`; ADR-0076 **accepted 2026-11-29** | `plans/implementation/planning-corpus/005-managed-repository-creation.md` | None — the corpus repository is created by CodeGG at first use, and the `--work-tree` pin stays unconditional for every operation that has a repository |
