# Planning corpus Milestone P001 — Corpus and Section-Linked Checklist Items

Status: **active** — ADR-0069 accepted 2026-11-28 and todo-state M001 closed, so both original gates are
discharged. Packages A and B are implemented; C–F are in progress. The two "blockers" a handoff raised are
settled in §2: neither needed an ADR amendment or a widened grant.
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`

Source roadmap: `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md`
Long-term requirements: `plans/000-long-term-specification.md` §24, §26, §29
Applicable ADRs: `plans/adrs/ADR-0069-planning-corpus-authority-and-delegated-assignment.md`
(accepted 2026-11-28, gating); ADR-0003 (accepted).
Primary class: capability

## 1. Objective

A checklist item can **address** a section of a project planning corpus — a document path and a heading
anchor — prove that address when it is written, and resolve it to a line range and a section digest on
demand. Instruction bodies never enter the item, the echo, or the per-turn projection. The injected
projection becomes byte-stable and cacheable.

One bounded outcome: linking and resolution work end to end for one project, with a read-only corpus and
a precise staleness signal.

## 2. What gated this milestone, and how each gate closed

The two original gates are discharged: ADR-0069 was accepted 2026-11-28 and todo-state M001 has landed.

A handoff review then raised two further blockers and stopped. Both were checked against source and
neither is a blocker, which is recorded here so the next reader does not re-derive them:

- **"No established daemon-owned history/write path."** The established path is a `git` invocation. The
  `commit` tool already spawns `std::process::Command::new("git")` directly (`src/tool/commit.rs:892`),
  which is a declared `native-git` writer with a disposition entry, not a new kind of surface. A corpus
  commit uses the same mechanism against a CodeGG-managed root, and is declared as
  `surface = daemon` / `scope = non-checkout` / locator `managed-root` — three tokens that already exist
  in `docs/writer-disposition.toml`'s own vocabulary. Stop condition 4 is "the manifest *cannot express*
  it"; adding an entry is the intended shape. What must not happen is widening the *model-facing* grants:
  the corpus root stays in no writer root, execution root or sandbox allowance (I5, criterion 5).
- **"The registry says Git is not a hard requirement, so the medium is unchosen."** That sentence is
  about the long-term specification: what auditability needs is *a* history medium that retains prior
  content. ADR-0069, once accepted, settles it for this line by choosing Git. Acceptance is the decision;
  the specification's latitude is not a pending choice.
- **"D/E need the R003a-protected `src/tool/factory.rs`."** They do not. Tool construction is
  `ToolRegistry::with_options` in `src/tool/mod.rs`, which is where these tools are registered; the
  factory file is not on the path for a `todowrite`/`todoread` parameter change.

The context/cache interface and storage-layout guard remain stable. The P001 migration is reserved at v98;
do not reuse or renumber it.

## 3. Current implementation evidence

| Fact | Evidence |
|---|---|
| A goal can carry a plan file, read whole | `Goal.plan_path` consumed in `src/agent/context_runtime.rs`; the file is read with a whole-file read only when it is under the workspace root, else `plan_unavailable`; the digest is over the entire content |
| Plan mode reads a named plan file | `plan_exit` takes an optional `plan_file` and reads it into the build context in `src/tool/plan.rs` |
| The checklist block is volatile | `build_todo_reminder_block` in `src/context/block_builder.rs`; a test asserts `CacheClass::Volatile` and priority 40 |
| Cache tiers exist | `CacheClass::{StablePrefix, SlowChanging, Volatile, NeverCache}` and `Lossiness::{Lossless, ProjectedRecoverable, SummaryOnly}` in `src/context/block.rs` |
| The checklist has no address field | the item schema in `src/tool/todo.rs` |
| WorkPlan carries no document reference | `WorkItem` in `crates/codegg-core/src/work_plan/model.rs` |
| There is no section parser | `crates/codegg-document` is a text buffer, position and edit crate, not a Markdown section resolver |
| A single-root path validator | the workspace tools validate against one `allowed_root` through `validate_path` |

## 4. Invariants that must not regress

- **I1** an item carries an address, never instruction text.
- **I2** the injected spine is byte-identical when nothing changed: no timestamps, counters or revision
  numbers in the text.
- **I3** the projection is capped independently of document and item count.
- **I4** staleness is section-precise; a different section changing must not mark this item stale.
- **I5** the corpus root is a read grant, excluded from writer roots, execution roots and sandbox write
  allowances.
- **I6** a rejected address leaves the previous list unchanged.
- **I7** ADR-0003's boundary: no dependencies, evidence or sub-items enter the checklist.
- **I8** optionality: no corpus and no links behaves exactly as the baseline.
- **I9** the workspace root rules are unchanged: a corpus read is an additional *read-only* allowance,
  never a second workspace root.

## 5. Scope

**In**

- Corpus identity: one repository per project, a binding row, a root resolver.
- A bounded section resolver: slug anchors, explicit ids, ambiguity refusal, section digest, line range.
- Corpus lifecycle: initialise, detect dirty, commit once per turn that changed intent, degrade offline.
- `plan_ref` on checklist items with write-time proof.
- Resolution through `todoread` detail, returning a range and digest, never the body.
- The spine split and its cache tier.

**Out**

- Claim changes (P002), an editor jump (roadmap C10), Eggplan (P003).
- Prose in items, a second reader, a second Markdown parser, a corpus mirror in SQLite.
- Cross-project corpora, importing another tool's plans, and any corpus write by a child.

## 6. Required production changes

### 6.1 Core — a pure resolver

A new module `crates/codegg-core/src/plan_corpus/` with no I/O:

- `PlanAddress { doc, anchor }` with bounds: doc is a relative, normalised `\.md` path within the
  corpus; anchor is at most 128 characters.
- `resolve_section(document, address) -> Result<ResolvedSection, ResolveError>` where
  `ResolvedSection { title, start_line, end_line, digest }`.
- Slug rules documented and tested: lowercase, punctuation dropped, spaces to hyphens, a leading section
  number retained. An explicit `{#id}` suffix overrides the slug and is stripped from the title.
- Ambiguity is a typed error, never a first-match.
- Digest: the first eight hex characters of SHA-256 over the normalised section body, where normalisation
  is documented (CRLF to LF, trailing whitespace per line trimmed, trailing blank lines dropped). The
  normalisation is part of the contract because changing it would invalidate every stored digest.
- Bounds: `MAX_CORPUS_DOC_BYTES` (2 MiB), `MAX_RESOLVED_SECTION_LINES` (400), and an inline cap of 60
  lines above which resolution reports the range and refuses to inline.

### 6.2 Core — item and validation

- The item type gains `plan_ref: Option<PlanAddress>` and a harness-owned `plan_digest: Option<String>`.
  The model may supply the address; it may not supply the digest.
- The candidate validator resolves every address in a candidate list and refuses the whole write on any
  failure, so I6 holds: a rejected address leaves the previous list unchanged.

### 6.3 Application layer — corpus ownership

A new module beside `src/work_plan_repository_binding.rs`, which is the only production owner of
corpus state:

- Root resolution: one repository per project, under the data directory, keyed by project identity. A
  configured override is honoured and validated.
- Initialisation: create the directory layout and repository if absent; idempotent.
- Read: resolve an address against the working tree, returning the range and digest. Reads are bounded
  and never load more than one document at a time beyond its byte bound.
- Write: only through the existing writer fence, and only at parent scope.
- Commit: after a turn that changed intent, one commit naming session and turn; nothing when clean.
- Offline or missing: a typed `unavailable` outcome with a reason.

### 6.4 Read authority

- The corpus root is added as an additional **read-only** allowance for read-class tools. It is not a
  workspace root and must not be consulted by any writer, any process launcher or any sandbox write
  allowance.
- Path validation for corpus reads refuses absolute paths, traversal and symlinks, and asserts the
  resolved path is inside the root after canonicalisation.
- A guard asserts the exclusion, in the shape of `scripts/check_work_plan_repository_binding.py`, with a
  self-test that injects a writer grant and proves rejection.

### 6.5 Storage

- One additive table: project identity, corpus root, repository identity, head commit, last observed
  digest, timestamps. No document content.
- The migration takes the next free number at handoff (M001 takes v96), and
  `STORAGE_LAYOUT_VERSION` moves with it; `scripts/check_project_catalog_invariants.py` must pass.

### 6.6 Tool surface

- `todowrite`: an optional `plan_ref` object per item, resolved at write time, with a one-line receipt
  naming the section and its line count and digest.
- `todoread`: `detail` on a single item returns the address, the resolved range and the digest state
  (`unchanged`, `changed`, `unavailable`, `dirty`), and a suggestion to read the range. It never
  returns the body.
- The result echo stays bounded by M001's cap and never includes a body.

### 6.7 Context

- Split the injected block: `plan:spine` as `SlowChanging`, containing the corpus inventory (document
  paths and titles), pinned standing instructions, and the item window with addresses; and a
  `Volatile` remainder that is empty in the common case.
- Cap the spine in bytes (2048 to match M001's projection ceiling) and assert byte-stability across turns
  with an unchanged state.
- No timestamp, turn counter or revision number in the text.

## 7. Ordered work packages

### A — Resolver, pure and heavily tested

**Intent.** Make addressing deterministic before anything stores one.

**Changes.** The module in 6.1, with no I/O and no dependency on the store.

**Acceptance evidence.** Slug and explicit-id resolution; duplicate headings refused; missing heading
refused; CRLF and trailing-whitespace normalisation; digest stability across a re-read; and a precision
test — editing section A leaves section B's digest unchanged, and the same test fails against a
whole-file digest implementation.

### B — Corpus identity, storage and read authority

**Intent.** Give the corpus a durable identity and the narrowest possible read grant.

**Changes.** The binding table and migration, the root resolver, the read-only allowance, the guard and
its self-test.

**Acceptance evidence.** A project resolves to one root; two projects never share one; the guard rejects
an injected writer or execution grant; a traversal and a symlink escape are refused.

### C — Corpus lifecycle

**Intent.** Keep the corpus a repository with attributable history, without commit spam.

**Changes.** Initialisation, dirty detection, commit-once-per-turn, offline degradation, and the writer
disposition entry the commit requires.

**Acceptance evidence.** Init is idempotent; a turn that changed nothing commits nothing; a turn that
changed a document produces exactly one commit naming session and turn; an unavailable root yields a
typed outcome rather than an error that fails the turn.

### D — Address on the item, proven at write time

**Intent.** Let an item carry an address, and make a bad address a refused write.

**Changes.** The item fields, candidate validation, the tool parameter, the receipt, and storage for both
fields.

**Acceptance evidence.** A valid address round-trips through a reload; a broken address, an ambiguous
anchor and a traversal path each refuse the whole write with the previous list byte-identical; the digest
is never accepted from the model.

### E — Resolution surface

**Intent.** Let an agent find the section without paying for it until it reads it.

**Changes.** `todoread` detail, the four typed outcomes, the inline cap.

**Acceptance evidence.** Detail returns a range and digest and no body; a changed section reports
`changed` with both digests; a missing document reports `unavailable` with a reason; a 300-line
section reports its range and refuses to inline.

### F — Spine, tier and measurement

**Intent.** Make the injected block cheap and stable.

**Changes.** The block split, the tier, the byte cap, and the measurement.

**Acceptance evidence.** The spine's tier is asserted; two consecutive turns with no change produce
byte-identical text; the spine stays under its cap with the maximum supported item count, and the measured
byte count is recorded.

## 8. Failure, cancellation, restart and contention

**Corpus missing at write time.** The address cannot be proven, so the write is refused with a typed
error naming the document. An agent that wants the step anyway omits the address; the item is still valid.

**Corpus missing at read time.** The item remains, detail reports `unavailable`, and the turn
continues. Losing an instruction must not lose the work list.

**Document edited between write and read.** The digest differs, so detail reports `changed` with both
digests. The item is not invalidated automatically: an audited edit is a signal, not corruption.

**Daemon restart.** The binding row is durable; the working tree is on disk. A resumed turn resolves
again rather than trusting a cached range, because line numbers move.

**Two sessions, one document.** Corpus writes are serialised per project by the daemon. A conflicting
edit is reported, never merged silently.

**Commit failure.** The document change survives in the working tree and the next turn reports `dirty`
until a commit succeeds. Nothing is rolled back, because the prose is the user's work.

## 9. Compatibility and migration

- The binding table is additive; an existing database upgrades with an empty table, and a project without
  a corpus simply has no row.
- `plan_ref` and `plan_digest` are optional and defaulted; an older payload decodes and an older
  frontend ignores them.
- The context block split changes injected text, so the byte-identical-baseline test is scoped to the
  no-corpus case; with a corpus configured, the text is new by definition.
- The read allowance is additive and read-only; no existing path rule changes.
- Downgrade is not supported and is not claimed.

## 10. Required tests

**Resolver (unit).** Slug forms including numbered headings; explicit id override; duplicate heading
refused; missing heading refused; empty section; CRLF; trailing whitespace; digest stability; section
precision.

**Corpus lifecycle.** Init idempotence; one commit per changed turn; none when clean; unavailable root;
traversal and symlink refusal.

**Storage.** Migration applies to a populated previous-version database; binding upsert; project isolation;
storage-layout invariant.

**Tool.** Valid address round-trip; broken and ambiguous refusal with an unchanged list; model-supplied
digest ignored; detail outcomes; bounded echo.

**Context.** Tier assertion; byte-stability across two turns; cap at maximum items with a recorded
measurement.

**Authority.** A child cannot write the corpus; the corpus root appears in no writer or execution grant;
the guard's self-test proves it rejects an injected grant.

**Optionality.** With no corpus and no addresses, injected text and tool results are byte-identical to the
baseline.

## 11. Required verification commands

~~~bash
cargo test -p codegg-core --lib plan_corpus
cargo test -p codegg-core --lib task_state
cargo test -p codegg-core --lib session::schema
cargo test -p codegg --lib tool::todo
cargo test -p codegg --lib context::block_builder
cargo test -p codegg --test tool_catalog

python3 scripts/check_tool_catalog.py
python3 scripts/check_project_catalog_invariants.py
python3 scripts/check_writer_disposition.py
python3 scripts/check_execution_ownership.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py

scripts/verify.sh quick
~~~

A `cargo test` filter that selects zero tests still exits zero; confirm each named test appears as
executed rather than trusting the exit code. No full sweep or clippy run is required by this plan.

## 12. Documentation updates

- `architecture/tool.md`: the address field, the four resolution outcomes, and the rule that a body is
  never echoed.
- `architecture/tool-catalog.md`: regenerate only.
- A user-facing section on the corpus: location, inspection, commit meaning, disabling it.
- `plans/003-planning-process.md`: the corpus layout convention and the anchor convention, so authored
  documents use explicit ids where a heading is likely to move.

## 13. Acceptance criteria

1. An item can carry a document address, and a broken or ambiguous address refuses the whole write with
   the previous list unchanged.
2. A reload preserves the address and the digest.
3. Detail returns a line range and a digest and never the body; four outcomes are distinguishable.
4. Editing one section does not change another section's digest.
5. The corpus root is a read grant, absent from every writer and execution grant, asserted by a guard.
6. A turn that changed a document produces one attributable commit; a clean turn produces none.
7. The spine's tier is asserted, and two unchanged turns produce byte-identical injected text.
8. With the maximum item count, the spine stays under its byte cap, with the measured value recorded.
9. A child cannot write the corpus.
10. A session with no corpus and no addresses is byte-identical to the baseline.
11. `scripts/verify.sh quick` passes, and the closure record states exactly which commands ran.

## 14. Stop conditions

1. **The read grant cannot be narrowed** to read-class tools without changing an established root rule.
   Stop and report; a widened grant is an ADR amendment, not an implementation detail.
2. **The spine cannot be made byte-stable** without a timestamp or counter. Stop; I2 is the point.
3. **Digest normalisation cannot be pinned** unambiguously across platforms. Stop and report the cases;
   a digest that changes with the platform is worse than none.
4. **The corpus lifecycle requires a new writer authority.** Stop for parent authorization and ownership
   before implementation; then add the daemon-managed non-checkout-root disposition entry. The manifest
   can represent this root, but it grants no authority by itself.
5. **Anchor ambiguity is common** in the documents the user actually writes. Stop and bring evidence; the
   answer may be mandatory explicit ids rather than slugs.
6. **The migration number collides** with M001's landed migration. Renumber; do not reuse.
7. **The optionality test cannot be made byte-identical** because M001 already changed the text. Re-baseline
   against M001's output, and say so explicitly rather than claiming the original baseline.

## 15. Closure evidence required

A closure record at `plans/closure/planning-corpus/P001-status.md` using the closure template, carrying:
each acceptance criterion mapped to its test; the measured spine bytes at maximum item count; the commit
count for a representative session; the guard's self-test output; whether the commit needed a new writer
disposition entry; and everything that was not run.

## 16. Handoff notes

**Before resuming, confirm the parent decisions in §2.** ADR-0069 and M001 are satisfied; lifecycle writer authorization and tool-factory ownership remain open.

**Resolution uses the existing read tool.** If a second reader appears in the change, stop: the design's
whole efficiency argument is one reader, one permission path, one cache.

**Never store line numbers.** They are a resolution result, not state. An edit above a section moves it,
and a stored range silently points at the wrong lines.

**The digest is the harness's.** A model-supplied digest is a claim, not evidence. Ignore it and recompute.

**Prefer explicit ids over slugs where a heading is likely to be reworded.** The corpus is authored by us;
the anchor convention is a documentation decision we control, and it is cheaper than repairing broken
links later.
