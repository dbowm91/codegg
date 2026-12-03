# Todo State Milestone 001 — Closure Status

Status: closed

Source implementation plan:

- `plans/implementation/todo-state/001-truthful-durable-and-scalable-checklist.md`

Source subsystem roadmap:

- `plans/subsystems/todo-state-scale-and-truthfulness-roadmap.md` §7 (M001)

Repository baseline reviewed: `77f32ebed` (the plan's baseline); implementation landed on
`feat/auto-20261128-eff72923`

Implementation commits:

- `a3a2e2b72` — one truthful owner, durable identity and a 512-item checklist (M001)
- `6c288a1e8` — carry `id`/`blocker` in the integration-family `TodoItemInput` literals
- `63c53c9c6` — make `migrate_v97` replayable and the v69 fixture representative
- `3423a298e` — bank the comment budget

## 1. Executive finding

M001 is complete. The checklist has **one owner**, a **durable identity**, **incremental writes**,
a **paged read**, a **512-item bound with a fixed visible projection**, and **every rule the prompt
states is a rule the validator enforces**. ADR-0003 is untouched: the checklist remains a bounded,
short-horizon projection and no plan database was introduced.

The one open owner decision the plan carried (D1: hard ceiling and `ExplicitTodo` default) was
settled by the owner's 2026-11-28 direction to complete the plan, at the plan's own proposals:
**512** and **100**.

## 2. Requirement-to-evidence matrix

| Plan package / criterion | Evidence | Result |
|---|---|---|
| **A** one owner; the loop's reminder reflects a registry write | `AgentLoop` takes `tool_registry.todo_state()`; the second construction site is deleted. `todowrite_updates_the_state_used_for_loop_reminders` writes through the real registry and builds the loop's reminder. **Measured non-vacuity:** with the loop owning a fresh state the test fails with "the loop should have a reminder after todowrite"; restored, it passes | met |
| **A** the read and write tools are registered together, both cases | `todoread` is present whenever `todowrite` is; a state-absent registry answers an empty page rather than omitting the tool | met |
| **B** durable identity | `migrate_v97` adds `id` and `blocker`, backfills `legacy-<position>`, creates the unique index on `(session_id, id)`; `TodoItem`, `TodoItemInput`, `TodoRow`, the store mapping and import/export carry both; the store-to-model conversion uses the persisted id | met |
| **C** incremental writes | `TodoOperation::{Replace,Add,Update,Remove}` behind one candidate validator; `TodoStore::apply` opens `begin_immediate`, reads, applies, validates and rewrites in one transaction; `todowrite` accepts `action`/`id`; the echo is capped at 8 items plus per-state counts | met |
| **D** read surface | `todoread` takes `status`/`limit` (20 default, 100 max)/`offset`, returns a page with total and has-more; the category is `ReadOnly` and the regenerated catalog lists it beside `todowrite` | met |
| **E** bounds and policy | `MAX_TODO_ITEMS 512`, content 512, list 256 KiB, projection 2048, window 16, echo 8; effective bound is `min(policy.max_total_items, MAX_TODO_ITEMS)` behind one helper; defaults 100/16/4/0; `MAX_PROJECTED_WORK_ITEMS 12` independent | met |
| **F** truthfulness | `todo_discipline_contract` receives the single-in-progress rule and emits the sentence only when it is on; `planning_surfaces_contract` no longer asserts a count unconditionally; `TodoUpdated::revision` documented per-turn; `todowrite`'s description is a short router and the canonical map moved to `plans/003-planning-process.md` | met |
| Bounds: 512 accepted, 513 refused; content over the item bound refused by content | `task_state` unit tests (26) | met |
| Configured bound above the ceiling narrows rather than erroring | `task_state` unit tests | met |
| Projection window selects by state and holds the byte ceiling | `task_state` unit tests; measured under `MAX_TODO_PROJECTION_CHARS` | met |
| Contention: two concurrent applies never mix | `session::store` tests (16), including the immediate-transaction shape asserted directly | met |
| Migration: populated v95 upgrades; deterministic ids; unique index exists; a second run is a no-op | `session::schema` tests (11) | met |
| Configuration: a document containing `update_frequency` still parses and is ignored | `removed_todo_update_frequency_is_ignored_and_reserved_access_still_parses` | met |

## 3. Production implementation evidence

- `crates/codegg-core/src/task_state/mod.rs` — the six bounds, the operation enumeration, the
  single candidate validator, the state-ordered window and the bounded echo.
- `crates/codegg-core/src/session/{schema,models,row,store,import}.rs` — `migrate_v97`, the two
  fields, the row mapping, the immediate-transaction `apply`, the import/export fields.
- `crates/codegg-core/src/work_plan/todo_projection.rs` — the named, independent 12-item ceiling.
- `src/tool/todo.rs`, `src/tool/mod.rs`, `src/tool/factory.rs` — the action surface, the paged read,
  the paired registration, the single registry-owned state.
- `src/agent/loop.rs`, `src/agent/prompt.rs` — one owner read from the registry; the contract takes
  the rule rather than only the mode.
- `crates/codegg-config/src/schema.rs` — the four shipped defaults; `update_frequency` retired.
- `architecture/tool-catalog.md` — regenerated, never hand-edited.

## 4. Verification executed

| Command | Result |
|---|---|
| `cargo test -p codegg-core` | 1,056 library tests and every integration family passed |
| `cargo test -p codegg --lib task_state` (core) | 26 passed |
| `cargo test -p codegg-core --lib session::store` | 16 passed |
| `cargo test -p codegg-core --lib session::schema` | 11 passed |
| `cargo test -p codegg-core --lib work_plan::todo_projection` | 6 passed |
| `cargo test -p codegg --lib tool::todo` | 3 passed |
| `cargo test -p codegg --lib agent::prompt` | 27 passed |
| `cargo test -p codegg --lib agent::loop` | 6 passed |
| `cargo test -p codegg --test tool_catalog` | 10 passed after `CODEGG_UPDATE_TOOL_CATALOG=1` regeneration |
| guards | tool-catalog, project-catalog (+self-test), storage-catalog, assertion-quality, duplication, first-party-skills, writer-disposition, execution-ownership, daemon-cwd all passed |
| `cargo check --workspace --all-targets` | clean |
| `scripts/verify.sh quick` | `Quick verification passed.` |

Not run: a full workspace nextest sweep and a clippy pass. They are not required by M001 §11 and no
claim rests on them.

## 5. Invariant review

- ADR-0003 holds: no dependencies, no evidence fields, no sub-items, no second database, no
  unbounded list, no scheduler or `GoalState` change, no compare-and-swap.
- The default write shape is still `replace`; `add`/`update`/`remove` are opt-in.
- Subagents are still denied `todowrite`/`todoread`/`plan_enter`/`plan_exit`; nothing in this
  milestone reversed that.
- Raising the checklist bound did not change the durable projection's own ceiling.

## 6. Failure and recovery review

An invalid operation leaves both the stored list and the live state unchanged, because validation
runs on a candidate before any write and the rewrite is one immediate transaction. Two concurrent
applies produce one of the two valid outcomes and never a mix. A reload returns the same ids,
blockers, order and statuses.

## 7. Migration and compatibility review

**Deviation from the plan text:** the migration is `migrate_v97`, not `migrate_v96`, because R001
landed v96 in the same tree; `STORAGE_LAYOUT_VERSION` and the storage catalog are 97. Both columns
are nullable at the schema level because SQLite cannot add a `NOT NULL` column without a default; the
migration comment states that reason and the writer enforces non-null. The migration is replayable
(`add_column_ignore_duplicate`, `CREATE UNIQUE INDEX IF NOT EXISTS`), which the repository's
rewind-and-remigrate tests require.

## 8. Security review

An item containing a control character is refused with a typed error naming the index, so it cannot
corrupt a rendered line. A pathological list at the item bound cannot exceed the byte bound. No tool
path can raise the effective bound above `MAX_TODO_ITEMS`: the operator's value narrows but never
widens.

## 9. Documentation and operations

`plans/003-planning-process.md` now carries the canonical planning-surface map; `todowrite`'s
description is a router to it. `.opencode/skills/planning/SKILL.md` no longer states a rule the code
does not enforce, and `check_first_party_skills.py` passes.

## 10. Unresolved findings

- **Nothing medium or high.**
- **Low — `subagent_todo_access` is retained and documented as reserved.** ADR-0069 retires it; doing
  so here would have decided another line's question. A configuration that names it still parses.
- **Coverage lesson, recorded because it changed this closure.** Both defects the unfiltered suite
  found (a non-replayable `migrate_v97` and an unrepresentative v69 fixture) were invisible to every
  filtered run the implementers used. Filtered verification is not closure verification.

## 11. Roadmap disposition

M001 is closed; M002 (compare-and-swap, delegation, a paging surface) remains deferred. The
planning-corpus line's P001 was blocked on this milestone's item model and storage number and is now
unblocked.

## 12. Registry updates

- Todo-state row: **M001 closed** (this record); M002 deferred.
- `plans/registry.md` dependency-ready row for M001 moves to closed.
- **Unblock audit:** P001's remaining dependency on M001's durable `id` and on the storage number is
  now satisfied. P001 still needs P001 itself to be implemented; nothing else gates it.
