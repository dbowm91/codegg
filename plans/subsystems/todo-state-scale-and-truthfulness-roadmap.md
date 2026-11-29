# Todo state scale and truthfulness Roadmap

Status: active

Long-term references:

- `plans/000-long-term-specification.md` §4 (architectural principles), §16 (durable multilevel
  agent-run hierarchy), §24 (protocol and storage requirements), §26 (reliability and recovery),
  §29 (system invariants)
- `plans/002-long-term-roadmap.md` Phase 19 (operational hardening and scale closure)

Related ADRs:

- `plans/adrs/ADR-0003-long-horizon-work-state-and-context-epochs.md` — **accepted and binding.**
  It fixes the model-facing checklist as a **bounded, short-horizon projection** and rejects
  expanding it into a durable plan database with dependencies, evidence and unbounded item counts
  (its Option A). This roadmap conforms to that decision rather than revisiting it: every bound it
  raises is still a bound, and the projection stays bounded independently of item count.
- No new ADR is required. The next free ADR number is 0069 and this line does not consume it. If a
  stop condition in §10 is met — above all if the prompt projection cannot be kept bounded while the
  item count grows — the required response is an ADR, not a wider checklist.

## 1. Purpose and ownership boundary

This roadmap owns the **model-facing checklist**: what an agent can record, read back, and rely on
about its own in-flight work.

Owned surfaces:

| Surface | Location |
|---|---|
| Checklist state, bounds and validation | `crates/codegg-core/src/task_state/` |
| Persistence | the `todo` table in `crates/codegg-core/src/session/schema.rs` and `TodoStore` in `crates/codegg-core/src/session/store.rs` |
| Model tool surface | `todowrite` and `todoread` in `src/tool/todo.rs` |
| Registration and palette | `src/tool/mod.rs`, `src/tool/factory.rs`, `src/tool/disclosure.rs` |
| Policy | `TaskStatePolicyConfig` in `crates/codegg-config/src/schema.rs` |
| Prompt contract | `todo_discipline_contract` and `planning_surfaces_contract` in `src/agent/prompt.rs` |
| Durable-plan projection into the checklist | `crates/codegg-core/src/work_plan/todo_projection.rs` |

Explicitly **not** owned: `WorkPlan` durable state (the durable long-horizon authority under
ADR-0003), the scheduler, `GoalState`, session projection transport, and any frontend's rendering
policy. Frontends consume the checklist; this line changes what they are fed, not how they paint it.

The distinction that makes the whole line coherent: **the checklist is a projection of attention, not
a record of work.** A long-horizon run needs a large *addressable* checklist, and a small *visible*
one. Conflating those two requirements is what produced the current 12-item wall; satisfying both is
what this roadmap sets out to do.

## 2. Work classification

### Invariants

- **I1 — the visible projection is bounded independently of the stored list.** Whatever the item
  count, the text injected into the model's context per turn has a fixed ceiling.
- **I2 — one state owner.** Exactly one live checklist value per session turn; no second copy that
  can silently diverge.
- **I3 — durable identity.** An item's identity survives persistence, reload and compaction, and a
  write that names an item addresses the same item on the next turn.
- **I4 — the contract matches the policy.** No prompt or tool text may state a rule the validator
  does not enforce.
- **I5 — atomic refusal.** A rejected write leaves the previous list byte-identical; there is no
  partially applied list.
- **I6 — the policy is the only bound source.** No literal item ceiling in a write path, a
  projection path or a frontend that disagrees with the configured bound.

### Capabilities

- **C1 — a checklist large enough for long-horizon work**, addressable by id, with a visible
  projection that stays small.
- **C2 — incremental writes**, so tracking one item's state does not require restating the list.
- **C3 — a paged read**, so an agent can inspect a large list without pulling it whole.

### Infrastructure

- **C4 — persisted item identity and blocker reason** (additive migration).
- **C5 — a transaction-scoped write helper** shared by full replacement and incremental application.
- **C6 — registration that cannot split** the read tool from the write tool.

### Polish

- **C7 — a tool description that routes rather than documents.**
- **C8 — a correct risk classification** for the read tool.
- **C9 — accurate comments and a truthful error taxonomy.**

## 3. Non-goals

Recorded as normative refusals, so a later pass cannot widen them by drift:

1. **Not Option A.** The checklist does not gain dependencies, evidence attachments, sub-item trees,
   file references, estimates, or a durable history of its own revisions. ADR-0003 rejected that and
   this roadmap does not reopen it.
2. **Not a `WorkPlan` replacement or redesign.** `WorkPlan` stays the durable authority. This line
   touches only the projection *from* it, and only to name its existing ceiling.
3. **Not an unbounded list.** "Substantially raised" means a raised **bound** (512), never no bound.
   A config value above the ceiling narrows to the ceiling; it is not an error and it does not raise
   it.
4. **Not a second database.** No new table beyond the additive columns, no new store, no new daemon.
5. **Not a scheduler, `GoalState` or job change.**
6. **Not a frontend redesign.** The desktop's own rendering ceiling and the TUI overlay's row
   budgets stay as they are; only their input bound moves.
7. **Not subagent checklists.** Isolated per-child lists are a real question (a child currently
   cannot touch the checklist at all) and belong to the deferred milestone, not this one.
8. **Not cross-session or cross-checkout checklists.** Session scope is unchanged.
9. **Not a compare-and-swap write protocol.** Lost-update prevention is deferred; this line instead
   makes the *common* write incremental so the window is small, and records the residue.
10. **Not a model-facing "why" field.** Blocker reason is persisted and readable; it is not expanded
    into a rationale/evidence channel.

## 4. Current state

Evidence at baseline `77f32eb`. Stated as observations, not as a runtime failure log.

**The surface.** Two tools exist: `todowrite` replaces the entire list, `todoread` returns it. An
item carries `id`, `content`, `status` (pending / in_progress / completed / blocked /
cancelled), `priority` (low / medium / high) and `blocker`. The tool schema requires content,
status and priority; `id` and `blocker` are optional.

**The bound.** `TaskStatePolicyConfig` carries a mode (`Disabled`, `GuidedCurrentTask`,
`SparsePlan`, `ExplicitTodo`) and `max_total_items`. The shipped defaults are 0 / 4 / 8 / 10,
and the validator refuses above a hard 12. The refusal is already well shaped — `TooManyItems`
names the maximum, the received count, the first dropped item, and states that the previous list was
not written — so the hard part of raising the bound is not the error path.

**What persistence keeps.** The `todo` table stores session id, content, status, priority,
position and timestamps, keyed on `(session_id, position)`. It does not store `id` or
`blocker`. The model is therefore given identity the store cannot honour: every reload re-derives
ids positionally, and the blocker reason a blocked item was required to supply is discarded. The
conversion from the live item to the stored form drops both fields on the way out, and the import and
export paths drop them too.

**Two live checklists.** The agent loop owns a `TodoState` and the tool registry owns a different
`TodoState` built by the tool factory. Nothing bridges them: the accessor added for that purpose on
the request-preparation side has no callers, and the loop's reminder injection and its injection
counter read the loop's copy while `todowrite` writes the registry's. This is a **static
object-graph finding** — no call path connects the two values — and not an observed runtime
divergence. The first work package of the implementation plan exists to prove it in a test before
anything is changed.

**No partial write.** Because every write is a full replacement validated as a whole, there is no way
to move one item to completed without restating every other item. At ten items that is tolerable; it
is the reason the bound cannot simply be raised, because the cost of a write scales with the list.

**A contract the validator contradicts.** The prompt tells the model to keep *exactly one* item in
progress, in both the explicit-todo contract and the planning-surface contract. The shipped
`ExplicitTodo` policy permits several, and a test pins that permission. The contract function
receives only the mode, so it cannot see `require_single_in_progress` even in principle. A prior
corrective changed the policy and its tests but not this text, which is why the contradiction
survived review.

**One policy key with no reader, and one undecided.** `update_frequency` parses and is
then read by nothing, so it advertises a knob that does not exist. `subagent_todo_access` also has no
reader in this line; whether it ever should is the delegation decision, not this line's. The
plan-linked research proposed it as the switch for delegated checklists; the reconciliation research
recommends the workstream claim store instead and the key's removal. See `research/codegg-plan-linked-instructions-2026-11-28.md` and
`research/codegg-planning-backend-reconciliation-2026-11-28.md`.

**An echoing write.** Every `todowrite` result repeats the whole list, and the loop separately
injects a projection. For a large list the same content arrives twice.

**A misclassified read.** `todoread` is declared safe-mutating, so it is treated as a writer by
every consumer that distinguishes read from write. It is also registered only when a checklist state
is present, while the write tool has a fallback registration that exists even without one — so the
default tool surface advertises a write tool with no read tool, which is why the generated catalog
lists one and not the other. The catalog is generated from the default surface and must not be
hand-edited.

**Priority does not order anything.** It is stored and rendered, and the list's order is position.

**A per-turn revision.** The `TodoUpdated` event's revision field restarts each turn, so a consumer
cannot use it to detect a lost update across turns.

**A stale description.** The `todowrite` description still carries a long "canonical map" paragraph
describing which planning surface to use for which task. The planning skill claims that paragraph was
removed; at this baseline it is present, so the claim is stale rather than the code being wrong.

**A wider frontend ceiling than the policy allows.** The desktop bridge caps a parsed list at 256
items, above the policy's 12, so today it never binds. After this roadmap raises the ceiling to 512
it still will not bind at the default, but it will bind at raised configuration — which is the
correct direction for a renderer ceiling and should be asserted rather than assumed.

## 5. Target architecture

**One owner.** The registry owns the checklist for a turn; the loop borrows it. The registry's
accessor is the only way the loop reaches it, and a test proves the loop's reminder text reflects a
write made through the tool.

**Three independent bounds, all named.**

| Bound | Constant | Value | Purpose |
|---|---|---|---|
| Items | `MAX_TODO_ITEMS` | 512 | the hard ceiling; configuration may lower it, never raise it |
| Item content | `MAX_TODO_ITEM_CONTENT_CHARS` | 512 | one item cannot become a document |
| Whole list | `MAX_TODO_LIST_BYTES` | 262144 | 512 items at the item bound cannot exceed this, and a pathological list is refused before it reaches the store |

**A visible projection with its own ceiling.** The text injected per turn is capped by
`MAX_TODO_PROJECTION_CHARS` (2048) and by a window of `MAX_TODO_WINDOW_ITEMS` items chosen by
state — in-progress first, then blocked, then pending nearest the cursor — never by position alone.
The tool's own echo is capped at `MAX_TODO_ECHO_ITEMS` (8) plus **counts**, so a 512-item list
never enters context by way of a write result.

**Identity that survives.** An item's `id` is minted once, persisted, and reloaded. A legacy row
without one is backfilled deterministically, so an upgrade does not renumber a list that a running
turn is addressing.

**Two write shapes, one validator.** `replace` states the whole list; `add`, `update` and
`remove` state an operation. All four produce a candidate list, validate that candidate with the
same rules, and only then persist — in one transaction. `replace` remains the default so an older
caller and an older prompt keep working unchanged.

**A paged read.** `todoread` takes an optional status filter and a bounded page, defaulting to the
window an agent usually wants rather than to everything.

**A contract derived from the policy.** The prompt's rules are computed from the same policy object
the validator uses, so "exactly one in progress" appears only when that rule is on.

**The durable projection stays separately bounded.** The `WorkPlan`→checklist projection has its
own named ceiling of 12. It is deliberately *not* the policy bound: a durable plan with hundreds of
work items must not be able to flood the checklist, and an operator raising the checklist bound must
not thereby raise what a durable plan may project.

## 6. Dependency graph

Hard dependencies (cannot start without):

- **M001 → ADR-0003.** Interface dependency, already satisfied: the ADR is accepted and fixes the
  bounded-projection rule M001 implements.
- **The incremental write packages → the durable-identity migration.** An operation that names an
  item is meaningless before ids survive a reload.

Interface dependencies (stable, must not change shape):

- **Frontends ← the projection and event payloads.** Field additions are additive and defaulted; no
  existing field changes meaning.
- **The generated tool catalog ← tool registration.** The catalog is regenerated, never hand-edited.
- **`TaskStatePolicyConfig` ← operator configuration.** Removing two dead keys must not make an
  existing configuration unparseable.

Soft dependencies (ordering preference, not correctness):

- The prompt-contract correction reads best after the policy's own defaults are final.
- Naming the projection's ceiling reads best after the item bound is named.

Operational dependencies:

- A migration touching an existing session database, with the storage-layout version and its
  invariant guard updated in the same change.
- No hard dependency on any other open plan in `plans/registry.md`. This line is independent of
  the remote-workspace line and of the closed long-horizon roadmap, which it cites but does not
  reopen.

## 7. Milestones

### M001 — Truthful, durable and scalable checklist

- **Class:** invariant (primary), with capability and infrastructure work in service of it.
- **Objective:** an agent can track a long-horizon task in a checklist of up to 512 items whose
  visible projection stays small, whose items keep their identity and blocker reason across a
  reload, and whose prompt states only rules the validator enforces.
- **Dependencies:** none open. ADR-0003 is accepted; the durable identity migration is internal to
  the milestone and is its own first ordering constraint.
- **Deliverable boundary:** the six work packages in
  `plans/implementation/todo-state/001-truthful-durable-and-scalable-checklist.md`. It does not
  include a compare-and-swap protocol, subagent lists, frontend paging UI, or any `WorkPlan`
  storage change.
- **Exit conditions:** the acceptance criteria in the plan's §13 hold; the migration applies to a
  database populated at the previous version; the generated catalog lists both tools; a rejected
  write leaves the prior list unchanged; the injected projection stays under its ceiling with 512
  items stored; `scripts/verify.sh quick` passes.
- **Explicitly not "one releasable capability".** The packages are causally chained rather than
  merely co-located — identity enables operations, operations make the raised bound affordable, and
  the raised bound is what the prompt correction must describe. Splitting them would ship either a
  bound that is unsafe to use or an operation set that cannot address an item across a reload.

### M002 — Deferred: concurrency, delegation and paging surface

- **Class:** capability.
- **Objective:** a checklist write is safe against a concurrent writer, a delegated child can hold a
  scoped list, and a frontend can page a large list.
- **Dependencies:** M001 (hard).
- **Deliverable boundary:** not written. It is registered as eligible for fresh planning rather than
  drafted ahead of need, per the planning process.
- **Exit conditions:** to be defined when it is planned. Its three parts are independent of each
  other and may be split then.
- **Why deferred and not dropped:** each part is a real gap that M001 makes visible rather than
  creates. M001 shrinks the lost-update window and records the residue; it does not close it.
- **Scope note (2026-11-28):** this is the *narrow* version of delegation. A broader direction —
  checklist items that **address** sections of a repository planning corpus, with delegation carried
  by workstream claims instead of parent-mediated child checklists — is researched in
  `research/codegg-plan-linked-instructions-2026-11-28.md` and
  `research/codegg-planning-backend-reconciliation-2026-11-28.md`. It is **not** part of this
  milestone. Its gate is ADR-0069, which is **proposed** and not accepted, because it grants a read
  root outside the workspace, promotes the claim store to the delegation channel, and retires
  `subagent_todo_access` — the key this milestone leaves in place precisely because that decision is
  not its own. The direction is planned as
  `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md` P001 and P002, both blocked
  on that acceptance. M002 does not depend on any of it.

No M003 is proposed. Committing a number for work nobody has scoped would be a planning artifact,
not a plan.

## 8. Cross-cutting requirements

**Storage.** One additive migration: nullable `id` and `blocker` columns, a deterministic
backfill for existing rows, and a uniqueness constraint on `(session_id, id)` that tolerates the
pre-migration nulls. The storage-layout version and the migration-invariant guard move together.
Downgrade is not supported and is not claimed.

**Protocol and projection.** The checklist snapshot already carries an id; it begins carrying a real
one. Any field added to an event or projection payload is optional and defaulted so an older
frontend still decodes it.

**Security and bounded input.** Every bound is enforced in the core validator rather than in a tool
or a frontend, so a second caller cannot bypass it. Item content is refused when it exceeds the item
bound or contains control characters that would corrupt a rendered line; refusals are typed and name
the offending index. No new file, process or network effect is introduced — the checklist stays a
pure in-memory plus single-table surface, and the writer-disposition manifest needs no new entry.

**Concurrency.** A read-then-write path must open its transaction with `begin_immediate`. A
deferred transaction takes no lock, so the read holds a shared lock and the write must upgrade it,
which SQLite refuses without waiting; two such writers then fail instead of one winning. The existing
queue-store guard does not cover this path, so the rule is asserted in a test rather than assumed to
be guarded.

**Observability.** The revision field's actual semantics are documented where it is defined, and a
consumer that needs cross-turn ordering is told it cannot use it.

**Configuration compatibility.** Removing a key must not make an existing configuration unparseable.
The policy struct does not deny unknown fields, so removal should be inert; that is a claim to be
tested, not assumed. If a parse fails, the keys stay as deprecated no-ops and the finding is reported
rather than papered over.

**Documentation.** The tool catalog is generated and regenerated. Prose lives in the architecture
docs and the planning process, not in a tool description.

## 9. Verification strategy

Layered, cheapest first, and honest about what each layer proves:

1. **Core unit tests** (`codegg-core`): bounds, validation, projection ceilings, the empty-read
   rule, the policy-derived contract inputs.
2. **Storage tests**: the migration against a populated previous-version database, backfill
   determinism, the uniqueness constraint, and the transaction shape of an incremental write.
3. **Tool tests** (root package): every operation, the atomic-refusal property, the echo cap, the
   paged read, and the registration pair.
4. **Loop tests**: the reminder reflects a tool write (the two-owner regression), and the injection
   counter still behaves.
5. **Generated-artifact checks**: the tool catalog regenerates and the catalog guard passes; no
   hand edit.
6. **Guard scripts** relevant to the touched surfaces, then `scripts/verify.sh quick`.

No full sweep, no nextest workspace run and no clippy run are claimed by this roadmap. A plan's
closure record reports exactly which of these ran and which did not.

The one measurement worth recording rather than asserting: the injected projection's size with 512
stored items, in characters, before and after. It is the number I1 is about, and a bound with no
observed value under load is a claim.

## 10. Risks and decision points

**R1 — a large list becomes a context cost, defeating its purpose.** The projection is the risk, not
the store. *Mitigation:* the projection ceiling, the window selection rule and the bounded echo are
all part of M001, not follow-ups; the raise lands **after** the operations that make a large list
affordable to maintain.

**R2 — the migration touches every existing session.** *Mitigation:* additive nullable columns, a
deterministic backfill, and a tested upgrade from a populated database. No row is rewritten beyond
the two new columns.

**R3 — removing a configuration key breaks someone's file.** *Mitigation:* test first; keep the keys
as deprecated no-ops if the test fails, and report it.

**R4 — unifying the two checklist owners changes behaviour somewhere.** *Mitigation:* the plan's first
package is a failing test that demonstrates the split, so the behavioural change is measured rather
than hoped for. If the test cannot be made to fail on the baseline, the finding is wrong and the
package stops.

**R5 — a frontend's own ceiling becomes the real bound.** *Mitigation:* assert the relationship
between the policy ceiling and the desktop ceiling instead of leaving it to inspection.

**D1 — how large is "substantially raised"?** The plan proposes a hard ceiling of 512 with an
`ExplicitTodo` default of 100 (from 10), `SparsePlan` 16 (from 8), `GuidedCurrentTask` 4
unchanged. This is the one decision the owner is asked to confirm; the plan is a draft until then.
The reasoning is recorded in the plan so a different number can be substituted without redesign: the
ceiling is a safety bound, and the default is what an ordinary session gets without configuring
anything.

**D2 — should `add` eventually be the default?** Not now. Changing a default write shape silently
would make an older prompt destroy a list it meant to extend. Deferred with the reasoning recorded.

**Decision point — stop and write an ADR if** the projection cannot be held under its ceiling while
the stored list grows (see §14 of the plan). ADR-0003's verification requirement is exactly that the
projection stays bounded while the durable plan is larger; a design that cannot meet it needs a
decision, not a workaround.

## 11. Completion definition

This roadmap is complete when:

1. One checklist owner exists per turn and a test proves a tool write is visible to the injection
   path.
2. An item's id and blocker reason survive persistence, reload and a compaction, proven by test.
3. The hard ceiling is 512, the defaults are as D1 records them, and every bound is a named constant
   read from policy rather than a literal.
4. A write can add, update or remove one item without restating the list, and a rejected write leaves
   the prior list unchanged, proven by test.
5. The read tool is classified as a read, is registered whenever the write tool is, and appears in the
   regenerated catalog.
6. The prompt states only rules the validator enforces, derived from the same policy object.
7. The injected projection stays under its ceiling with the maximum list stored, with the measured
   value recorded.
8. The two dead policy keys are removed, or retained as documented no-ops with the reason.
9. `scripts/verify.sh quick` passes, and the closure record states exactly what ran.

The deferred milestone is **not** part of this definition and its absence does not block closure.

## 12. Milestone status table

| Milestone | Class | Status | Plan | Blocking condition |
|---|---|---|---|---|
| M001 — truthful, durable and scalable checklist | invariant | **closed** | `plans/implementation/todo-state/001-truthful-durable-and-scalable-checklist.md` | — (D1 settled at 512 / 100 by owner direction 2026-11-28; closure `plans/closure/todo-state/001-status.md`) |
| M002 — concurrency, delegation and paging surface | capability | **deferred — eligible for fresh planning** | not written | M001 closed; delegated assignment moved to the planning-corpus line by ADR-0069, so M002 is now only compare-and-swap and a paging surface |
