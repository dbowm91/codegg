# Agent Context Discovery Corrective M003 — A Deterministic, Bounded Memory Prompt

Status: draft — not ready for handoff
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`

Source roadmap: `plans/subsystems/agent-context-discovery-surface-corrective-addendum.md#m003`
Long-term requirements: `plans/000-long-term-specification.md` §§24, 26, 29
Applicable ADRs: none. §14 names the stop conditions.
Primary class: capability

## 1. Objective

Replace the unordered `list("user/preferences").take(10)` injection with one selector that
excludes superseded records, covers user and current-project scope, respects an entry and byte
budget, and produces byte-identical output for identical records regardless of insertion
order.

## 2. Why this milestone is ready

M001 supplies the project read scope; without it a project section would have nothing to
select. The injection point already exists as `PromptBlockKind::MemorySummary`, and the store
already sorts and filters in its scoped read, so this is one selector plus one call-site
change — not a new prompt mechanism.

## 3. Current implementation evidence

- `src/agent/turn_runtime.rs` builds the block from `store.list("user/preferences")` then
  `.take(10)`. `MemoryStore::list` iterates a `HashMap`, so which ten entries appear varies
  with the process's hash seed.
- The block covers user preferences only; project memory is never injected.
- `MemoryStore::get_memory_summary`, which sorts by importance, filters superseded records and
  formats `- [id] title`, has no caller in `src/`.
- Entries are formatted as `- [<full uuid>] <title>`; the id is not useful to the model
  without a `memory_get` call, and the title alone often omits the fact.
- The block label is `memory:user-preferences`.

## 4. Invariants that must not regress

1. The selector is a pure function of the records and the budget: same input, same bytes.
2. A superseded record is never selected.
3. A record outside the resolved scope is never selected.
4. The block stays within its entry and byte budget; a single oversized record is truncated,
   not allowed to blow the budget.
5. Content is one line per record, with control characters removed, and remains marked as
   remembered data rather than instruction.
6. The block's label is stable so the prompt prefix stays cacheable.

## 5. Scope

In: the selector, its comparator and budget, the block format, the injection call site, the
disposition of `get_memory_summary`, and the tests.

Out: what consolidation writes (M002), the record format (M004), authorization (M006). This
milestone does not change the model-facing `memory_search`/`memory_get` descriptions beyond
noting the prompt block's scope.

## 6. Required production changes

**Core (`crates/codegg-core/src/memory/`).** Add one selector:

```
select_prompt_memories(store, scope, budget) -> PromptMemorySelection
  filter: superseded_by.is_none(), namespace in scope
  order:  importance desc, updated_at desc, id asc
  take:   until budget.entries or budget.bytes is reached
```

- Ordering must not depend on iteration order anywhere; the id tie-break makes it total.
- The selector returns the source tag from M001 so the block can group user and project
  entries without a second lookup.
- Format: one heading per non-empty group, then `- <title> — <snippet>` with the snippet
  bounded and flattened. No full UUIDs; `memory_get` still accepts an id obtained from
  `memory_search`, and the prompt never needs one.
- Budget: 10 entries and 2 KiB by default (accepted D4), both configuration-owned constants, not
  literals at the call site.
- Sanitize: replace control characters and newlines with a space, collapse runs, bound each
  field. A title or snippet that cannot be sanitized is dropped with a count, not emitted raw.
- Delete `get_memory_summary` or reimplement it as a thin wrapper over the selector. Do not
  keep two summary formatters.

**Runtime (`src/agent/turn_runtime.rs`).** Replace the ad-hoc block with the selector's
output, using the same `MemoryReadScope` the tool registry uses. Keep the block optional and
the label stable. The label names the scope, not the record count.

**Configuration.** Read the budget from the existing experimental configuration section if a
knob already exists; do not add one unless the review asks. A missing value uses the default.

## 7. Ordered work packages

**WP1 — selector and comparator.** Accept: a property test over shuffled insertion orders
produces identical selections and identical bytes.

**WP2 — filtering and scope.** Accept: a superseded record and a foreign-project record are
absent; a project record is present under `both`.

**WP3 — budget.** Accept: 11 records yield 10; one 4 KiB record is truncated inside the byte
budget; an empty store yields no block at all.

**WP4 — injection and cleanup.** Accept: the turn's prompt contains the block;
`get_memory_summary` has no separate implementation.

## 8. Failure, cancellation, restart semantics

A selector failure is not possible: the store is in memory and the function is total. A
store that failed to open yields an empty selection and therefore no block, which is the
existing behaviour. Restart reloads the records and the same selection is produced.

## 9. Compatibility and migration

No format change. The prompt content changes for every session once project records exist:
this is the intended capability and must be stated in the closure record. The block label
changes once; a session pinned to an older generation keeps its old prompt, as with any
asset change.

## 10. Required tests

- Unit: determinism across ten shuffled insertion orders.
- Unit: comparator is total (no equal pair escapes the id tie-break).
- Unit: superseded excluded; foreign scope excluded; project included under `both`.
- Unit: entry budget, byte budget, single oversized record, sanitization of control
  characters and newlines.
- Integration: the assembled prompt contains the block and no record id.
- Regression: 11 records never yield 11 lines.

## 11. Required verification commands

```bash
cargo test -p codegg-core -- memory
cargo test -p codegg --lib -- agent::
scripts/verify.sh scoped
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/memory.md`: replace the 'injected into the system prompt' description with the
selector's scope, order and budget, and state that the block carries titles and bounded
snippets rather than ids.

## 13. Acceptance criteria (externally observable)

1. Two stores holding the same records in different insertion orders produce byte-identical
   blocks.
2. A superseded record never appears.
3. A project memory appears when the scope includes the current project.
4. The block respects 10 entries and 2 KiB, and truncates rather than overruns.
5. No raw record id and no control character reaches the prompt.

## 14. Stop conditions

- Stop if the existing `PromptBlock` API cannot carry a byte-bounded block without changing
  the prompt assembly contract; report the constraint instead of bypassing assembly.
- Stop if including project memory would push a documented prompt budget over its limit;
  report the measured numbers against D4's accepted budgets. Do not silently switch to
  user-only scope: D4 accepted project content, and dropping it would change the agreed payload.
- Stop if sanitization cannot be made total for a record the store admits; that is an M004
  format question, not a selector workaround.

## 15. Closure evidence required

- The §10 results, including the shuffle determinism run.
- A before/after sample block with ids and content removed, showing the shape only.
- `scripts/verify.sh quick` green.

## 16. Handoff notes

The defect is not that ten is too few. It is that `list` has no order, so the same store can
produce different prompts. Fixing the count without a total order leaves the real bug in
place and makes it harder to see.

Do not add a second cache for the formatted block. The selector is cheap; a cache keyed on
records that change mid-session is how a stale prompt outlives its data.