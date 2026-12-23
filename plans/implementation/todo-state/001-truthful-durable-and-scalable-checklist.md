# Todo state Milestone M001 — Truthful, Durable and Scalable Checklist

Status: **ready for handoff** — the owner directed completion on 2026-11-28, which settles the one
open decision at the plan's own proposals (hard ceiling 512, `ExplicitTodo` default 100)
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`

Source roadmap: `plans/subsystems/todo-state-scale-and-truthfulness-roadmap.md`
Long-term requirements: `plans/000-long-term-specification.md` §24 (protocol and storage
requirements), §26 (reliability and recovery), §29 (system invariants)
Applicable ADRs: `plans/adrs/ADR-0003-long-horizon-work-state-and-context-epochs.md` (accepted;
binding). No new ADR is required for this milestone.
Primary class: invariant

**The one open owner decision is settled at this plan's own proposal.** The exact ceiling and the
`ExplicitTodo` default carried by work package E (roadmap §10, decision D1; the constants and
defaults are listed in §6.6 and §7 here) are **512** and **100**, as recorded in the owner's
2026-11-28 direction to complete the plan. Substituting other values changes no package's design.

## 1. Objective

Make the model-facing checklist **truthful, durable and large enough for long-horizon work** without
turning it into a plan database.

One bounded outcome: an agent can track up to 512 items, address any of them by an identity that
survives a reload, change one without restating the list, and read a page of them — while what is
injected into its context per turn stays under a fixed ceiling and every rule the prompt states is a
rule the validator enforces.

## 2. Why this milestone is ready

**Closed hard dependencies.** ADR-0003 is accepted and settles the design space: the checklist is a
bounded projection, and the durable long-horizon authority is `WorkPlan`. This milestone implements
that decision rather than re-litigating it, so no architectural question is open. The prior
corrective that changed the `ExplicitTodo` policy to permit parallel in-progress items is closed and
its tests pin the permission — which is what makes the prompt contradiction a defect rather than an
undecided policy.

**Stable interface dependencies.** The tool surface, the policy struct and the event payload are all
already additive-friendly: the policy struct does not deny unknown fields, event payloads already
carry an id, and the migration mechanism has an established version list and guard. No consumer must
change shape for this milestone to land.

**Why the packages are one milestone despite covering storage, tools and prompt.** They are causally
chained, not merely co-located:

- A persistent identity is what makes an operation able to name an item on a later turn.
- Operations are what make a large list affordable to maintain, because a full restatement costs
  tokens proportional to the list.
- A large list is what makes the prompt's "keep exactly one item in progress" both wrong and
  expensive, so the contract correction has to describe the same policy object.

Splitting them would ship either a raised bound that is unsafe to use (no incremental write, no
bounded echo) or an operation set that cannot address anything across a reload. This is the
"one complete contract" vertical slice the planning process asks for, not several unrelated
boundaries.

**Not blocked by anything else.** This line is independent of the remote-workspace work in this
worktree and of the closed `long-horizon-work-execution-roadmap.md`, which it cites without
reopening.

## 3. Current implementation evidence

Observations at the baseline. They are the facts the work packages act on; each is stated at the
level of a symbol so the plan does not rot the moment a line moves.

### 3.1 Bounds

| Fact | Evidence |
|---|---|
| Policy fields and their types | `TaskStatePolicyConfig` in `crates/codegg-config/src/schema.rs` — mode, update_frequency, max_total_items, expose_completed_items, allow_model_todo_read, allow_model_todo_write, require_single_in_progress, require_blocker_reason, inject_after_tool_calls, inject_on_resume, inject_after_compaction, subagent_todo_access |
| The hard item ceiling is a literal | the write validation in `crates/codegg-core/src/task_state/mod.rs` refuses above 12; it is not a named constant and not derived from a single place |
| Refusal is already atomic and informative | `TodoStateError::TooManyItems` names the maximum, the received count, the first dropped item, and says the previous list was **not** written |
| Durable-plan projection has its own literal ceiling | `crates/codegg-core/src/work_plan/todo_projection.rs`: `policy.max_total_items.clamp(1, 12)` |

### 3.2 Persistence

| Fact | Evidence |
|---|---|
| The table has no identity and no blocker | `CREATE TABLE IF NOT EXISTS todo` in `crates/codegg-core/src/session/schema.rs`: session_id, content, status, priority, position, time_created, time_updated; `PRIMARY KEY (session_id, position)`; FK to session ON DELETE CASCADE |
| The highest migration is v95 | `migrate_v95` in the same file; `STORAGE_LAYOUT_VERSION` is 95 |
| The write is delete-all then insert, one transaction | `TodoStore::set` in `crates/codegg-core/src/session/store.rs` |
| Import and export drop the same two fields | the session import and export paths in the same file |
| The model types carry neither field | `TodoItem` and `TodoItemInput` in `crates/codegg-core/src/session/models.rs`; `TodoRow` in `crates/codegg-core/src/session/row.rs` |
| The live-to-stored conversion discards them explicitly | `TodoItem::to_session_input(&self, _position)` in `crates/codegg-core/src/task_state/mod.rs` takes the position and drops both the id and the blocker |

### 3.3 Two checklist owners

| Fact | Evidence |
|---|---|
| The loop constructs its own state | the `TodoState` field initialised in `src/agent/loop.rs` |
| The registry holds a different one | the `todo_state` option and its construction in `src/tool/factory.rs` |
| No bridge exists | the accessor added on the request-preparation side in `src/agent/request_preparation.rs` has no callers |
| The loop's reminder and its injection counter read the loop's copy | the reminder injection and the tool-call counter in `src/agent/loop.rs` |

This is a **static object-graph finding**: no call path connects the two values. It is not presented
as an observed runtime divergence, and the first work package exists to turn it into a failing test
before any behaviour changes. If that test does not fail at the baseline, the finding is wrong and
the package stops (§14).

### 3.4 The tool surface

| Fact | Evidence |
|---|---|
| `todowrite` replaces the whole list | `src/tool/todo.rs`: the replace path, then the full projection for the result |
| `todoread` is declared safe-mutating | the same file, where the read tool's category is set |
| Registration can split the pair | `src/tool/mod.rs`: the `with_options` fallback registers only the write tool; the read tool is registered only when a state is present |
| The generated catalog therefore lists one tool | `tests/tool_catalog/render.inc` builds the default surface from `ToolRegistryOptions::default()` with no todo state; the catalog guard is `scripts/check_tool_catalog.py` |
| The write description still carries the canonical-map paragraph | `src/tool/todo.rs`, the long description |

### 3.5 The contract contradiction

| Fact | Evidence |
|---|---|
| The explicit-todo contract requires exactly one in-progress item | `todo_discipline_contract` in `src/agent/prompt.rs` |
| The planning-surface contract says the same unconditionally | `planning_surfaces_contract` in the same file |
| The shipped policy permits several | `explicit_todo_allows_parallel_in_progress_items_by_default` in `crates/codegg-core/src/task_state/mod.rs`; a companion test pins the configured single-item behaviour |
| The contract function cannot see the rule | it receives only the mode, so it cannot read `require_single_in_progress` even in principle |

### 3.6 Smaller defects

- `update_frequency` parses and is read by nothing. `subagent_todo_access` also has no reader
  today, and whether it should ever have one is **undecided**: the plan-linked research proposed it as
  the switch for delegated checklists, while the reconciliation research recommends the workstream
  claim store as the delegation channel and the key's removal. It is neither used nor removed by this
  milestone; the delegation ADR decides.
- Priority does not order the list; position does.
- The `TodoUpdated` revision restarts each turn.
- The desktop bridge caps a parsed list at 256 items (`apps/desktop/src-tauri/src/todos.rs`), above
  today's policy ceiling, so it never binds today.

## 4. Invariants that must not regress

- **I1 — bounded visible projection.** The text injected per turn and the text echoed by a write are
  each capped, and the caps hold with the maximum list stored. This is ADR-0003's own verification
  requirement.
- **I2 — one owner.** Exactly one live checklist value per turn; the loop reads the registry's.
- **I3 — durable identity.** An id reaches the store and comes back; a reload does not renumber.
- **I4 — contract matches policy.** No prompt or tool text states an unenforced rule.
- **I5 — atomic refusal.** A rejected write leaves the stored list and the live state unchanged.
- **I6 — policy is the only bound source.** No second literal ceiling in a write path, a projection
  path or a frontend that silently disagrees.
- **I7 — ADR-0003's boundary.** The checklist gains no dependencies, evidence, sub-items or durable
  revision history.
- **I8 — the durable plan's projection stays separately bounded.** Raising the checklist bound must
  not raise what a `WorkPlan` may project.
- **I9 — session scope and cascade delete are unchanged.** The `todo` table keeps its FK and its
  session key.
- **I10 — no new effect class.** No file, process, network or scheduler effect is introduced; the
  writer-disposition manifest needs no new entry.

## 5. Scope

**In scope**

- Work packages A–F in §7: one owner, durable identity, incremental writes, a paged read, the raised
  and named bounds, and the prompt/description truthfulness corrections.
- One additive migration (v96) and its guard update.
- The generated tool catalog's regeneration.
- Tests at every layer named in §10.
- The documentation touched in §12.

**Out of scope (normative)**

- A compare-and-swap write protocol, an ETag, or a revision that spans turns. Deferred (roadmap M002).
- Subagent-scoped checklists and any change to the three places a subagent is currently denied todo
  access. Deferred.
- Frontend paging UI, new TUI keys, or a redesign of the `Ctrl+T` overlay's row budgets.
- `WorkPlan` storage, `GoalState`, the scheduler, session projection transport.
- Truncating an over-long item silently; the plan refuses instead.
- Changing the default write shape away from `replace`.
- Any attempt to make the checklist durable across sessions or checkouts.

## 6. Required production changes

### 6.1 Core — `crates/codegg-core/src/task_state/mod.rs`

- Replace the literal 12 with `pub const MAX_TODO_ITEMS: usize = 512` and make the effective bound
  `min(policy.max_total_items, MAX_TODO_ITEMS)`, with a named helper so no call site re-derives it.
- Add `pub const MAX_TODO_ITEM_CONTENT_CHARS: usize = 512` and
  `pub const MAX_TODO_LIST_BYTES: usize = 262_144`, and enforce both in the candidate validation.
- Refuse an item whose content contains a control character that would corrupt a rendered line, with
  a typed error naming the index.
- Introduce the operation shape: an enumeration of `Replace`, `Add`, `Update`, `Remove`, and a
  single `apply_operation` that builds a **candidate** list and hands it to one validator. The
  existing `replace_from_model` becomes a call to that path with `Replace`, so there is exactly one
  validator and no second set of rules.
- Add the projection ceiling `MAX_TODO_PROJECTION_CHARS: usize = 2_048` and
  `MAX_TODO_WINDOW_ITEMS: usize = 16`, and make the reminder's window selection choose by state —
  in-progress first, then blocked, then pending — rather than by position alone, then apply the byte
  ceiling.
- Add `MAX_TODO_ECHO_ITEMS: usize = 8` for the tool result echo, which also reports total counts by
  state so a truncated echo is not mistaken for a short list.

### 6.2 Core — persistence

- `crates/codegg-core/src/session/schema.rs`: add `migrate_v96` with two additive columns and a
  deterministic backfill, and a unique index on `(session_id, id)`. Raise
  `STORAGE_LAYOUT_VERSION` to 96. Add the version to the migration test's applied list.
  Columns stay **nullable** at the schema level because SQLite cannot add a NOT NULL column without a
  default; non-null is enforced by the writer and asserted by test. The migration's own comment states
  that reason.
- `crates/codegg-core/src/session/models.rs`: add `id` and `blocker` to `TodoItem` and
  `TodoItemInput`; both optional and defaulted so an older payload still decodes.
- `crates/codegg-core/src/session/row.rs`: add the same two fields to `TodoRow`.
- `crates/codegg-core/src/session/store.rs`: extract the insert loop into a transaction-scoped
  helper; keep `set` as delete-all plus insert; add `apply` that opens its transaction with
  `begin_immediate`, reads the current rows, applies the operation, validates the candidate, and
  rewrites — one transaction, no partial list. Extend the import and export paths to carry both
  fields.
- `TodoItem::to_session_input` stops discarding the id and the blocker, and the store-to-model
  conversion uses the persisted id rather than a positional one.

### 6.3 Root package — tool surface

- `src/tool/todo.rs`: add optional `action` (default `replace`), optional `id` for update and
  remove, and the matching schema descriptions. Keep the parameter names an existing caller already
  uses. Validate in the core, not in the tool.
- Bound the result echo to `MAX_TODO_ECHO_ITEMS` items plus counts.
- `todoread`: add optional `status`, `limit` (default 20, maximum 100) and `offset`, and return
  the page with a total and a has-more flag.
- `todoread`'s category becomes read-only, and every consumer that branches on the name-to-category
  map is checked, not assumed.
- Shrink `todowrite`'s description to a short router: what the two tools are, that the checklist is
  for in-flight steps and `WorkPlan` for durable work, and nothing else. The long canonical-map
  paragraph moves to `plans/003-planning-process.md`.

### 6.4 Root package — ownership and registration

- `src/tool/factory.rs`: keep the registry's `TodoState` and expose it; do not construct a second.
- `src/tool/mod.rs`: unify the `with_options` fallback so the read tool and the write tool are
  registered together, in both the state-present and state-absent cases. A read with no state returns
  an empty read rather than being absent from the surface.
- `src/agent/loop.rs`: take the state from the registry instead of constructing one. Delete the
  second construction site.
- `src/agent/request_preparation.rs`: the accessor added for this purpose either becomes the one
  used by the loop or is removed; a public accessor with no callers is a claim, not a seam.

### 6.5 Root package — prompt

- `src/agent/prompt.rs`: `todo_discipline_contract` takes what it needs to know — the
  single-in-progress rule, not only the mode — and emits the "exactly one item in progress" sentence
  only when that rule is on.
- `planning_surfaces_contract`'s unconditional copy of the same sentence is either derived the same
  way or made neutral about the count.
- The `TodoUpdated` revision's documented meaning is corrected where it is defined: it is per-turn,
  and no consumer may use it for cross-turn ordering.

### 6.6 Configuration

- `crates/codegg-config/src/schema.rs`: change the shipped defaults — `ExplicitTodo` 100,
  `SparsePlan` 16, `GuidedCurrentTask` 4, `Disabled` 0 — and remove `update_frequency` **if and
  only if** the compatibility test in §10 passes without it, and remove `subagent_todo_access` only
  if the delegation ADR rejects child checklists. The reconciliation research recommends keeping
  `subagents` out of the planning tools and using the workstream claims, in which case it goes; this
  milestone does not decide it (`research/codegg-planning-backend-reconciliation-2026-11-28.md`).
- A configured `max_total_items` above the ceiling narrows to the ceiling; it is neither an error
  nor a way to raise it, and that is asserted.

### 6.7 Durable-plan projection

- `crates/codegg-core/src/work_plan/todo_projection.rs`: replace `clamp(1, 12)` with
  `clamp(1, MAX_PROJECTED_WORK_ITEMS)` and define that constant as 12 with a comment stating why it
  is deliberately independent of the checklist's bound.

### 6.8 Generated artifacts

- Regenerate the tool catalog fixture and any generated catalog document; never hand-edit them. Run
  the catalog guard.

## 7. Ordered work packages

Each package ends with a working tree that builds and whose named tests pass. Ordering is by
dependency, not preference.

### A — Prove the two owners, then leave one

**Intent.** Turn a static wiring observation into a demonstrated defect, then remove the second owner.

**Changes.** A test that writes an item through `todowrite` on a real registry and then asserts the
loop's own reminder text contains that item. On the baseline this must fail. Then the registry owns
the state, the loop borrows it, and the second construction site is deleted. Unify the registration
fallback (6.4) in the same package, because the test needs both tools present.

**Acceptance evidence.** The test fails before the change and passes after, recorded verbatim in the
closure record. Exactly one `TodoState` construction remains in production code. The regenerated
catalog lists both tools. The read tool answers with an empty list when no state is configured.

> If the test does not fail at the baseline, stop: the finding is wrong (§14).

### B — Durable identity (migration first)

**Intent.** Make an item's id and blocker reason survive persistence and reload.

**Changes.** Migration v96, the version and its guard, the three model types, the store's row mapping,
the import and export paths, and the conversion that currently discards both fields.

**Acceptance evidence.** A populated v95 database upgrades, and every row acquires a deterministic
`legacy-`-prefixed id; the unique index exists; a reload returns the same ids and blocker reasons in
the same order; import and export round-trip both fields.

### C — Incremental writes

**Intent.** Change one item without restating the list.

**Changes.** The operation enumeration and the single candidate validator; the tool's `action`,
`id` and item parameters; `TodoStore::apply` with `begin_immediate`; the bounded echo.

**Acceptance evidence.** Each operation has a test. `add` appends without renumbering. `update`
changes only the supplied fields and leaves the others byte-identical. `remove` deletes exactly one
item. An invalid operation — an unknown id, a duplicate id, a status the mode forbids, an over-long
content — leaves the stored list and the live state unchanged, asserted by comparing the full list
before and after. The transaction shape is asserted by test, because the queue-store guard does not
cover this path.

### D — Read surface

**Intent.** Let an agent inspect a large list a page at a time, and stop calling the read a write.

**Changes.** The read parameters and result shape; the read-only category and every consumer of the
map; the registration pair's catalog consequence.

**Acceptance evidence.** The default page is 20 and the maximum is 100; a status filter narrows
correctly; `offset` beyond the end returns an empty page rather than an error, with the total still
reported; a consumer that distinguishes read from write no longer treats `todoread` as a writer.

### E — Bounds and policy

**Intent.** Raise the bound, name every constant, and prove the visible projection stays small.

**Changes.** The three storage bounds, the two projection bounds, the policy defaults, the configured
bound's clamp, the dead config keys' removal, and the durable projection's named ceiling.

**Acceptance evidence.** 512 items are accepted and 513 are refused with the existing informative
error. A 513th item over the item-content bound is refused by content, not by count. An operator
value of 10 000 narrows to 512 and is not an error. With 512 items stored, the injected projection is
measured in characters and is under `MAX_TODO_PROJECTION_CHARS`; the measurement is recorded, not
asserted as a sentence. Raising the checklist bound does not change the durable projection's ceiling.
A configuration containing the removed key still parses, or the key stays and the finding is
reported.

### F — Truthfulness

**Intent.** Make every stated rule a real rule, and stop documenting elsewhere what belongs in one
place.

**Changes.** The two prompt contracts, the tool description, the revision's documented meaning, the
planning process's canonical map, and the stale claim in the planning skill.

**Acceptance evidence.** With `require_single_in_progress` on, the injected contract contains the
single-item sentence; with it off, the contract does not, and a test asserts both directions from the
same policy object. The tool description no longer carries the map paragraph. The planning skill's
claim matches reality; its guard passes.

## 8. Failure, cancellation, restart and contention semantics

**Rejected write.** Nothing is persisted and the live state is untouched; the tool returns the typed
error. This is tested by comparing the whole list, not by trusting the error string.

**Store failure mid-write.** The transaction rolls back, so the stored list is the previous list. The
live state must be refreshed from the store rather than left optimistic; the tool reports the failure
and does not claim success.

**Daemon restart.** The live state is rebuilt from the store, so ids and blockers come back. The
injection counter is turn-scoped and restarts; that is already its meaning and is documented rather
than changed.

**Compaction.** The checklist is not part of the conversation transcript, so compaction does not touch
it. A resumed turn reads whatever the store holds — which is why identity must be durable rather than
derived.

**Two concurrent writers on one session.** Only the daemon writes a session's list, so the ordinary
case is serialized by the daemon rather than by the store. The store's own protection is the
`begin_immediate` transaction: two applies serialize, and the loser sees the other's result rather
than a half-applied list. This does **not** implement lost-update detection, and the plan does not
claim it: an apply that read before the other committed is last-writer-wins for the fields it
supplied. That residue is named here, recorded in the closure, and owned by roadmap M002.

**Cancellation.** A cancelled turn leaves whatever was last committed. There is no rollback of a
completed checklist write, because a checklist is a record of intent, not a unit of work.

**Empty list.** Reading an empty list is a defined answer, not an error; the existing empty-read rule
is preserved and its test stays green.

## 9. Compatibility and migration

**Migration.** Additive, forward-only. Nullable columns, a deterministic backfill, a unique index
created after the backfill so it cannot fail on duplicates the backfill itself would create. No row is
rewritten beyond the two new columns. Downgrade is not supported and is not claimed: an older binary
reading a v96 database is out of scope, and the storage version exists to make that refusal explicit.

**Payload compatibility.** Every added field — in the item model, the input model, the row and the
event — is optional and defaulted. An older persisted payload and an older frontend both keep working.

**Tool compatibility.** `action` defaults to `replace`, so an existing prompt and an existing
caller keep their current meaning. A caller that sends an `id` without an `action` is refused
rather than guessed at, because guessing would be the tool inventing an operation.

**Configuration compatibility.** The policy struct does not deny unknown fields, so removing one key
should be inert for an existing configuration. That is a claim, and §10 makes it a test. If the test
fails, the keys stay as documented no-ops for one release and the failure is reported — the removal is
not worth breaking a user's configuration file.

**Storage-layout invariant.** `STORAGE_LAYOUT_VERSION` and the migration-invariant guard move in the
same change as the migration; a version that disagrees with the highest migration fails the guard.

## 10. Required tests

### Focused unit tests

- Bounds: 512 accepted, 513 refused; content over the item bound refused; list over the byte bound
  refused; a configured bound above the ceiling narrows.
- Validation: each operation's happy path; unknown id, duplicate id, forbidden status, missing blocker
  reason when required, multiple in-progress when that rule is on.
- Projection: the window selects by state, the byte ceiling holds, the echo is capped and reports
  counts.
- Contract: the single-in-progress sentence appears if and only if the rule is on, asserted in both
  directions.
- Empty read is an answer, not an error.

### Integration tests

- The loop's reminder reflects a write made through the tool (package A's regression).
- The read tool is present whenever the write tool is, in both the state-present and state-absent
  registrations.
- The read tool is classified as a read by the consumers that branch on the classification.

### Restart and reload tests

- Write a list with ids and a blocker reason, drop the live state, reload from the store, and assert
  ids, blockers, order and statuses are identical.

### Contention tests

- Two concurrent `apply` calls on one session: the final stored list equals one of the two valid
  outcomes and is never a mix; both calls return a defined result.
- The transaction shape is asserted directly (an immediate transaction is opened), because the
  existing queue-store guard does not cover this path.

### Security and bounded-input tests

- An item containing a control character is refused with a typed error naming the index.
- A pathological list at the item bound cannot exceed the byte bound.
- No tool path can raise the effective bound above `MAX_TODO_ITEMS`.

### Migration tests

- A populated v95 database upgrades to v96; every row gets a deterministic id; the unique index exists;
  a second run is a no-op.
- Import and export round-trip ids and blockers.
- The storage-layout invariant guard passes at the new version.

### Compatibility test

- A configuration document containing `update_frequency` still parses after it is removed, and the
  value has no effect. `subagent_todo_access` remains accepted and is documented as reserved.

### Guard and generated-artifact tests

- The tool catalog regenerates cleanly and its guard passes with no hand edit.
- The changed test bodies satisfy the assertion-quality and duplication guards, which are in
  `scripts/verify.sh quick`.

## 11. Required verification commands

Run in this order; report each result rather than a summary verdict.

~~~bash
# focused, cheapest first
cargo test -p codegg-core --lib task_state
cargo test -p codegg-core --lib session::store
cargo test -p codegg-core --lib session::schema
cargo test -p codegg-core --lib work_plan::todo_projection

# root package: tool surface, loop ownership, prompt contract
cargo test -p codegg --lib tool::todo
cargo test -p codegg --lib agent::loop
cargo test -p codegg --lib agent::prompt
cargo test -p codegg --test tool_catalog

# guards for the touched surfaces
python3 scripts/check_tool_catalog.py
python3 scripts/check_project_catalog_invariants.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
python3 scripts/check_first_party_skills.py

# the routine tier
scripts/verify.sh quick
~~~

Notes on what these do and do not prove:

- `cargo test -p codegg --lib <module>` filters by module path; if a filter selects zero tests the
  run still exits 0, so confirm the named test appears as executed rather than trusting the exit code.
- `check_project_catalog_invariants.py` is the guard that ties `STORAGE_LAYOUT_VERSION` to the
  highest migration; it is the one that must be green after v96.
- `check_first_party_skills.py` is required because package F corrects a claim inside
  `.opencode/skills/planning/SKILL.md`.
- No full workspace sweep, no clippy run and no nextest run are required by this plan. If the
  implementer runs them, the closure record says so; if not, it says that instead.

## 12. Documentation updates

- `plans/003-planning-process.md`: a short subsection recording the canonical planning-surface map
  that currently lives in the `todowrite` description — which surface to use for which kind of work,
  and why the checklist is not the durable record.
- `.opencode/skills/planning/SKILL.md`: correct the stale statement about that paragraph, since the
  paragraph is present at this baseline. The skill guard must pass afterwards.
- `architecture/tool.md`: the checklist's bounds, its two write shapes, its session scope, and the
  explicit statement that it is a projection rather than a plan store.
- The generated tool catalog: regenerate only.
- The roadmap and this plan: status transitions as work proceeds; the closure record carries the
  measured projection size.

## 13. Acceptance criteria

Externally observable, in the order a reviewer would check them:

1. An agent can store 512 items and is refused at 513 with an error naming the maximum, the received
   count and the first dropped item, and stating that the previous list was not written.
2. An item's id and blocker reason are the same before and after a reload, a restart and a compaction.
3. `todowrite` can add, update or remove one item without restating the list, and a rejected
   operation leaves the stored and live lists byte-identical.
4. `todoread` returns a bounded page with a total, accepts a status filter, and is classified as a
   read by every consumer that distinguishes read from write.
5. Both tools appear in the regenerated catalog, and neither appears without the other.
6. The prompt contains the single-in-progress rule exactly when the policy enforces it, and never
   otherwise.
7. With 512 items stored, the injected projection is under `MAX_TODO_PROJECTION_CHARS`, with the
   measured value recorded in the closure.
8. Raising the checklist bound leaves the durable-plan projection's ceiling at 12.
9. A configuration document containing the removed key still parses, or the key remains as documented
   no-ops with the failure reported.
10. `scripts/verify.sh quick` passes, and the closure record states exactly which commands ran.

## 14. Stop conditions

Report rather than improvise if any of these occurs:

1. **Package A's regression does not fail at the baseline.** Then the two-owner finding is wrong; stop
   and report the evidence instead of inventing a different defect to fix.
2. **The projection cannot be held under its ceiling with 512 items stored.** This is ADR-0003's own
   verification requirement. Stop and write an ADR; do not raise the ceiling, do not truncate
   silently, and do not move the bound into a frontend.
3. **A bound can only be enforced in a tool or a frontend.** That violates I6. Stop and report which
   path cannot be bounded in the core.
4. **The configuration compatibility test fails after removing `update_frequency`.** Keep it as a deprecated
   no-ops for one release, document them as inert, and report — do not break a user's configuration
   file to remove one unused field.
5. **The migration cannot produce deterministic ids** — for example a duplicate that the unique index
   would reject. Stop and report the database shape rather than inventing a tie-breaker silently.
6. **Unifying the owners changes a documented behaviour beyond the reminder path.** Stop and report the
   behaviour change; it is a different finding with its own decision.
7. **The catalog cannot be regenerated without a hand edit.** Stop; a hand-edited generated artifact is
   the defect, not the fix.
8. **A required test cannot be made to assert a checkable property** and would need a
   `docs/test-assertion-quality.toml` exemption. That exemption needs an owner decision; report it.
9. **The work begins to require dependencies, evidence or sub-items in the checklist.** That is
   ADR-0003's rejected Option A. Stop.

## 15. Closure evidence required

A closure record at
`plans/closure/todo-state-scale-and-truthfulness/001-status.md` using the closure template, carrying:

| Section | Required content |
|---|---|
| Executive finding | what changed for an agent, in one paragraph, without claiming more than was measured |
| Requirement-to-evidence matrix | each §13 criterion mapped to the test or command that demonstrates it |
| Production implementation evidence | the migration, the operations, the bounds, the ownership change — by symbol, not by line number |
| Verification executed | every command run with its result; explicitly list what was **not** run |
| Invariant review | I1–I10, each with how it was checked |
| Failure and recovery review | the rejected write, the store failure, the restart, the contention residue |
| Migration and compatibility review | the upgrade from a populated v95 database; the config-key test's outcome |
| Security review | bounded input, control characters, no new effect class |
| Documentation and operations | the docs changed and the regenerated artifact |
| Unresolved findings | the lost-update residue and anything else, each with a severity and an owner |
| Roadmap disposition | M001 closed or conditionally closed; M002's eligibility stated |
| Registry updates | the rows changed, and the unblock audit's result |

The **measured projection size with 512 items stored** must appear in the record as a number. It is the
one figure that decides whether I1 was achieved or merely asserted.

## 16. Handoff notes

**Read the roadmap first.** It records why the bound is raised at all, and its §3 non-goals are
normative. A change that adds dependencies, evidence or sub-items to the checklist is out of scope
even if it looks natural while implementing the operations.

**Do not reorder B behind C.** An operation that names an item cannot be written before the item has a
persisted identity, and a test that appears to pass on a positional id is testing the wrong thing.

**Do not move the default write shape.** `replace` stays the default. Making `add` the default
would let an older prompt destroy a list it meant to extend.

**Do not hand-edit the catalog.** It is generated from the default registry surface; the fix for the
missing read tool is the registration unification, not a fixture edit.

**Do not treat the token estimates in this plan as measurements.** The figures used to justify the
echo cap and the projection ceiling are estimates; the closure record must carry the measured
character counts instead.

**Expect the first package to be uncomfortable.** It asserts a defect that no test currently catches,
in a path that has shipped. If it does not reproduce, that is a finding worth reporting, not a
failure to work around.

**The one open owner decision** is the ceiling and the `ExplicitTodo` default. 512 and 100 are the
proposal; a different number changes one constant, one default and the tests that pin them, and
nothing else in this plan.
