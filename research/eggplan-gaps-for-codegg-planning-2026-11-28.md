# Eggplan gaps for a CodeGG planning corpus

Research record — 2026-11-28
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`
Eggplan revision read: `0dd33b761e85f1364320a9208aaebd5be281c6a5`, from the local Cargo checkout
`eggplan-9288106781712897/0dd33b7`.
Scope: research only. No production code changed, no build or test run. No network source used.

## 1. The question

If Eggplan were used for this line of work, what would it have to add? The companion record established
that it fits plan structure and not prose. This record turns that into a specific upstream ask: what
code, what API, and what acceptance test would close each gap.

An honest answer has to start by withdrawing one of the earlier objections: **Eggplan already imports
this repository's plan template.**

## 2. What already covers us

`architecture/markdown-interchange.md` documents a "supported CodeGG subset" with a section-by-section
mapping:

| Our template | Eggplan import behaviour |
|---|---|
| `## N. Objective` | objective text |
| `## N. Ordered work packages` with `### Work package A — Title` | one Plan item per work package, source order preserved |
| `Dependencies: A, B` inside a work package | exact dependency edges; unknown, self, duplicate and cyclic references fail validation |
| `## N. Acceptance criteria` | plan-level criteria become a final intent item depending on the work packages; named `Work package A: ...` criteria attach to that item |

Item IDs are stable hashes of source identity and normalised headings. Rendering is deterministic: items
sorted by position then ID, stable JSON field order, no timestamps, no locale-dependent sorting. Bounds
are 16 MiB, 20,000 lines, 64 KiB per line, 256 sections. Import creates a revision-zero Draft Plan and
calls no evidence or closure API.

That is a real, working bridge from the documents this repository already writes to structured items with
dependency readiness. It is the strongest single fact in favour of Eggplan for this line, and it was not
visible from the pinned crate's public surface alone.

## 3. The gap list

Each gap states the evidence, why it matters here, the smallest upstream change that would close it, and
the acceptance test that would demonstrate closure.

### G1 — No plan-body history

**Evidence.** The documented store layout keeps one `plans/<plan-id>/plan.json` and nothing per
revision. The revision is a compare-and-swap token: creation starts at zero, an update requires exactly
the current revision and writes the candidate revision one greater. Evidence and closure records are
immutable; plan bodies are overwritten.

**Why it matters.** "Changes are auditable" requires prior content to be recoverable. With one plan
object, the store can prove the current state was written once, not what changed.

**Smallest change.** Either retain previous envelopes under `plans/<plan-id>/revisions/<n>.json`, or
append `{revision, digest, timestamp}` to a bounded history file and expose
`plan_at(plan_id, revision)`. A pruning policy is required so a long-lived plan cannot grow without
bound.

**Acceptance test.** Update a plan twice; read revision 1 and 2; each body byte-identical to what was
written, each digest valid; pruning keeps the newest N and reports what it dropped.

**Priority: low if, and only if, the store lives in a history medium.** Committing `.eggplan/` in a Git
repository gives plan history for free, with a diff. This gap is decisive only for an Eggplan deployment
without Git.

### G2 — No external document reference

**Evidence.** A Plan carries objective, provenance and status; a PlanItem carries description,
acceptance, dependencies, parent, owner, blocker, next action and evidence references. Neither carries a
reference to a document section.

**Why it matters.** The design's core object is an address: a document path, a heading anchor and a
section digest. Without a place to put it, the address cannot survive a round trip through Eggplan, and
the checklist link would be orphaned the moment the plan is imported.

**Smallest change.** An opaque `doc_ref { source, path, anchor, digest }` on PlanItem (and optionally on
Plan), preserved verbatim through revision CAS, import and render, bounded like the other item fields.
Eggplan does not need to resolve it; it only has to carry it.

**Acceptance test.** Create an item with a reference, update the plan, read it back; render to Markdown
and re-import; the reference is byte-identical and no loss is reported for that field.

**Priority: high.** It is the cheapest change and it unblocks the address.

### G3 — Lossy round trip for the CodeGG subset

**Evidence.** The interchange table lists Scope, Findings, Verification, Stop conditions and Handoff notes
as dropped from canonical Plan intent and *named in the loss report*; fenced code blocks are ignored as
semantics and reported as unmapped; item lifecycle is reset to Pending (or Blocked when blocker intent is
present).

**Why it matters.** Those are exactly the sections that make an implementation plan safe to hand to an
agent — the stop conditions and the verification commands. A round trip that drops them cannot be used to
regenerate a document, only to project one.

**Smallest change.** A bounded `extras` map on Plan (section title to raw body, capped in count and
bytes) that is preserved through CAS and re-emitted in stable order on render. Alternatively, state
explicitly that render is a projection and never a regeneration, and make that a documented contract with
a test that fails if someone treats it as one.

**Acceptance test.** Import a CodeGG plan containing Scope, Verification and Stop conditions; render it;
diff against the source; either the sections survive, or the render is documented and tested as a
projection with a loss report that names each dropped section.

**Priority: medium.** It only matters if Eggplan is expected to regenerate documents. If the corpus stays
canonical and Eggplan only reads, this is a documentation gap.

### G4 — No document or section model

**Evidence.** Eggplan models plans, items, criteria and observations. There is no document entity and no
section address.

**Why it matters.** Only if Eggplan is expected to own the corpus, which it should not: ADRs and a registry
are prose, and importing them would lose most of their content.

**Smallest change.** None required, given G2. Making Eggplan own documents would be a new subsystem, not a
gap fix.

**Priority: none.** Recorded so the boundary is explicit rather than discovered later.

### G5 — The canonical direction is the opposite of ours

**Evidence.** `eggplan-markdown` states that Markdown "is intent input or a human projection; it is never
canonical repository state." Our ADR makes documents canonical for prose and a plan store canonical for
structure.

**Why it matters.** Two components cannot both be canonical for the same fact. This is not a defect in
Eggplan; it is a boundary that must be written down on both sides.

**Smallest change.** None upstream. The boundary is: Eggplan is canonical for plan structure if adopted;
documents are canonical for prose, always.

**Priority: none.** It is a constraint on our architecture, not a request.

### G6 — No stated embedding contract

**Evidence.** `eggplan-markdown` is a library with a small public surface (import with format detection
and a report, deterministic render). CodeGG's production graph excludes it by an explicit guard, together
with `projection`, `cli` and `integrations`.

**Why it matters.** Using it means widening a recorded boundary. That is our decision, but it is easier to
make if upstream states that the library API is stable, that no CLI is required, and what the compatibility
policy is across releases.

**Smallest change.** A short section in the upstream documentation: supported embedding surface, the two
functions and their guarantees, and the versioning policy for the Markdown format (the `v1` marker already
implies one).

**Acceptance test.** A CodeGG test that imports and renders a fixture using only the library, with no CLI,
and fails if the format version changes without an explicit migration note.

**Priority: medium.** It reduces the cost of every future pin bump.

### G7 — Git is required for closure, not for planning

**Evidence.** `RepositoryStore::open` ensures the state directories and does not consult Git.
`GitSubjectSource` is constructed from the store root and used for subject capture; `finalize_closure`
captures the subject twice under the repository lock and fails with typed errors on staleness, drift or
capture failure. Ordinary create and update do not require a subject.

**Why it matters.** "Git is not a hard requirement" is true for plan lifecycle and false for deterministic
closure. A user with no Git checkout can create, update and read plans, but cannot close one.

**Smallest change.** Document the boundary, and ensure the failure is a typed "no subject" error rather
than a generic capture error. A non-Git closure path would be a product decision and should probably be
refused, since closure is precisely the evidence-grounded transition.

**Acceptance test.** Create, update and read a plan in a non-Git directory; assert success. Attempt closure;
assert a typed error naming the missing subject.

**Priority: low.** It is documentation plus one error variant, and our corpus is a Git repository anyway.

## 4. What is not an Eggplan gap

Three items belong to CodeGG, and confusing them with upstream work would send the ask to the wrong place:

- **The production-graph guard.** `Cargo.toml` forbids the Markdown and projection crates. Admitting them
  is an ADR-level decision here, enforced by `scripts/check_work_plan_repository_binding.py`.
- **The canonical-direction boundary.** Ours to write in ADR-0069 and the roadmap.
- **The core boundary.** `codegg-core` stays free of every Eggplan crate; repository I/O belongs in the
  application layer. That is our rule, not theirs.

## 5. Two integration architectures, and the trap between them

**A — Eggplan as the plan-structure owner, with its store committed to the corpus.**
Documents stay canonical for prose; Eggplan imports the work packages into items with dependencies; the
store directory is committed alongside the documents, so history comes from Git and G1 becomes optional.
Needs G2 and, if documents are to be regenerated, G3. Costs a guard widening and a pin-discipline burden.
This is coherent because exactly one component owns structure.

**B — Eggplan for closure evidence only, `WorkPlan` keeps structure.**
Close to today's state. Documents and `WorkPlan` carry the plan; Eggplan is used when host-evidence
closure is wanted. No new gaps, no guard change. Costs nothing and gains little.

**The trap.** Importing our plans into Eggplan *while* `WorkPlan` also owns the same structure produces
three structural copies — documents, `WorkPlan`, Eggplan — reconciled by digests that disagree. The
adoption decision must retire one owner, not add a third. This is the strongest argument for keeping B
until dependency readiness or host-evidence closure is an actual requirement rather than an aspiration.

## 6. Prioritised ask, with acceptance tests

| Priority | Gap | Ask | Closing test |
|---|---|---|---|
| 1 | G2 | opaque `doc_ref` on PlanItem, preserved through CAS and render | round-trip preserves it byte-identically |
| 2 | G6 | documented embedding surface for import and render, no CLI | a library-only fixture test passes |
| 3 | G3 | bounded `extras` preserved and re-emitted, or a documented projection-only contract | diff of import then render is either identical or fails explicitly |
| 4 | G7 | document the non-Git path; typed missing-subject error | create/update in a non-Git directory succeed; closure names the missing subject |
| 5 | G1 | per-revision retention plus `plan_at` (only without Git) | two revisions readable by number |

G4 and G5 need nothing.

## 7. Revisit triggers

Do not adopt Eggplan for structure until one of these is true:

1. Dependency readiness across plan items becomes a requirement the checklist and `WorkPlan` cannot meet.
2. Host-evidence closure becomes a requirement — a plan cannot be closed on model assertion alone.
3. G2 and G3 ship upstream, so a round trip stops losing the sections that make a plan safe.

Until then, `WorkPlan` is the weaker but sufficient owner, and the documents are the durable intent.

## 8. Limits of this record

- Read from the pinned checkout's `README.md`, `architecture/repository.md`,
  `architecture/markdown-interchange.md`, `crates/eggplan-markdown/src/lib.rs` and a targeted read of
  `crates/eggplan-repo/src/store.rs` and `git_subject.rs`. Not read: the full store implementation, the
  assessment crate, the CLI, or the upstream issue tracker.
- "No plan history" is a reading of the documented layout, not an experiment. The acceptance test in G1 is
  how to settle it.
- "Closure requires a subject" is read from the documented closure sequence and the typed errors around it.
- No claim is made about upstream's willingness to take these changes.
