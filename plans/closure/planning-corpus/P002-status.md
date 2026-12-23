# Planning Corpus Milestone P002 — Closure Status

Status: closed

Source implementation plan:

- `plans/implementation/planning-corpus/P002-workstream-claim-surface.md`

Source subsystem roadmap:

- `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md` §12

Repository baseline reviewed: `8e4a53e4b`; implementation landed on `feat/auto-20261128-eff72923`

Implementation commits:

- `6715734d2` — the claim surface: bounded note, opaque instruction reference, caller-set lease, three
  compare-and-swap actions, `mine_only`, and migration v99

## 1. Executive finding

P002 closes as a **surface completion**, which is what it claimed to be. The store already had the
states, the transitions, compare-and-swap, prerequisite chains and every bound; the tool exposed four of
the eight actions and hardcoded `lease_expires_at: None`, so three transitions had no call site. The
milestone adds no store, no table family and no tool — it reaches what was already there.

The delegation channel is now expressible: a parent creates claims with a lease and a dependency chain,
a child completes, blocks or unblocks **its own** claim with a bounded note, and every transition is
compare-and-swap with an event recording actor, version and lease generation. Subagents keep **no**
planning tools; the existing denial is upheld rather than reversed.

## 2. Requirement-to-evidence matrix

| Criterion (plan §13) | Test | Result |
|---|---|---|
| 1. A child can complete, block and unblock its own claim; a stale version is a typed conflict | `tests/core_daemon/workstream_claim_m003.inc:784`; a stale CAS reports `current_version: 4` | met |
| 2. A child cannot transition a claim it does not own, and no parameter names another actor | `OwnedByAnother` in the same family; the schema has no actor argument | met |
| 3. A parent can create, adjust and release its group's claims, including with dependencies | `:959` (dependency chain and projection), `:941` (group-owner release) | met |
| 4. A lease set at creation expires and the claim becomes re-offerable; a live lease is not reaped | `:522` — a 40 ms lease checked after a 60 ms sleep: while the owning run is live, replacement is refused, the claim keeps its version and generation, and renewal is stale; once the run is completed, replacement succeeds | met |
| 5. A note is bounded and round-trips; an over-long note is refused before write | `:719` plus the tool's `maxLength: 512` | met |
| 6. An instruction reference round-trips opaquely and refuses a traversal path | `:719` | met |
| 7. `board` with the owner filter returns only the caller's claims | `src/tool/task.rs:4285` | met |
| 8. Every transition produces one event with actor, version and lease generation | `:784` asserts `claimed`, `blocked`, `unblocked`, `completed` with actors, versions `[1,2,3,4]` and generations `[1,1,1,2]` | met |
| 9. An older projection payload decodes | `crates/codegg-protocol/src/projection/workstream.rs:513` decodes with both new fields absent | met |
| 10. Subagent planning-tool denial is unchanged | `src/agent/definition.rs:1177` — `plan_enter` and `plan_exit` still denied | met |
| 11. `scripts/verify.sh quick` passes, and the closure states exactly which commands ran | §4 | met |

## 3. Production implementation evidence

- **Core** (`crates/codegg-core/src/workstream_claim.rs`): `note: Option<String>` bounded by
  `MAX_CLAIM_NOTE_CHARS = 512`; `instruction: Option<ClaimInstructionRef>`, a deliberately local two-field
  value so the milestone takes no dependency on P001's resolver and inherits none of its conditionality;
  `NewWorkstreamClaim` carries both plus a caller-set `lease_expires_at`. Validation refuses an over-long
  note, an absolute or traversing instruction path, and a lease beyond the existing 24-hour ceiling.
- **Store** (`migrate_v99`): two additive columns through `add_column_ignore_duplicate`, so the chain
  stays replayable under the migration tests that rewind the marker and re-run it.
  `STORAGE_LAYOUT_VERSION` 98 → 99; the storage catalog is regenerated at 99 and the v98-populated
  upgrade test carries forward a claim row with both fields null.
- **Tool** (`src/tool/task.rs`): `complete_claim`, `block_claim` and `unblock_claim` added to the schema
  enum, the dispatch match and the exact-list test together; `claim` gains `lease_seconds` (default 3600,
  maximum 86400) and `instruction`; `board` gains `mine_only`. Every arm returns the updated claim
  projection, bounded, with no list echo.
- **Projection** (`crates/codegg-protocol/src/projection/{mod,snapshot,workstream}.rs`): both fields
  optional and defaulted; `crates/codegg-tui/src/components/sidebar.rs` renders state and note.
- **Architecture**: `architecture/{tool,workstream_claims,blackboard_contract_matrix,storage-catalog}.md`
  updated; the generated catalog is regenerated, never hand-edited.

## 4. Verification executed

Local, on `darwin`, in this worktree:

- `cargo test -p codegg-core --lib` — **1,071 passed**.
- `cargo test -p codegg --test core_daemon -- workstream_claim_m003` — **10 passed**.
- `cargo test -p codegg --lib tool::task` — **24 passed**, including the exact 26-action list.
- `cargo test -p codegg --lib test_builtin_research_mode_all_and_permissions` — 1 passed.
- `cargo check --workspace --all-targets` — passed.
- Tool catalog generator tests (10) and storage catalog generator tests (6) — passed; the catalog reports
  layout version 99.
- `python3 scripts/check_{tool_catalog,project_catalog_invariants,frontend_action_set,test_assertion_quality,test_duplication,comment_budget}.py` — pass.
- Per-file `rustfmt --check` on changed files — pass.
- `scripts/verify.sh quick` — **passed**, including the contract-matrix guard, the generated-storage
  checks and the workspace all-targets check.

**Not run:** hosted CI, clippy, and any live multi-agent delegation where two real subagents contend for
one claim. The CAS and lease evidence is single-process test evidence; concurrency is modelled by version
and generation movement rather than by two racing processes.

## 5. Invariant review

- **I1** every transition is compare-and-swap: a stale version or lease generation is a typed conflict
  carrying the current version, and the claim is unchanged.
- **I2** a child transitions only claims it owns, and there is **no parameter** by which it names another
  actor — the actor is the bound caller.
- **I3** the parent keeps full authority over its group's claims, which the group-owner release covers.
- **I4** the note is bounded, is not an instruction field, and never becomes a free-form body; the schema
  description says so and the bound is enforced before write.
- **I5** every transition appends exactly one event with actor, version and lease generation.
- **I6** no new store, table family or tool: the surface grew by parameters and three actions.
- **I7** subagent planning-tool denial is unchanged and asserted.
- **I8** the four existing actions keep their semantics and payloads; the exact-list test pins the whole
  26-action set so an accidental rename or removal fails.

## 6. Failure and recovery review

- **Stale transition** → typed conflict naming the current version; the caller re-reads. No partial state.
- **Child cancellation** → the claim keeps its state and lease; nothing is reclaimed for a live run, and
  the lease-expiry test proves a live owner is not displaced.
- **Parent cancellation** → the group's claims remain and a later run can adopt them through the existing
  handoff action.
- **Two children, one claim** → the CAS admits exactly one; the loser is told and re-reads.
- **Claim completed twice** → the second attempt is a stale-version conflict, not a silent success.

## 7. Migration and compatibility review

Two additive columns; existing rows read with nulls, and a v98-populated database is upgraded in a test
rather than assumed. The projection gains optional fields so an older payload decodes. `ClaimTarget` is
unchanged: the instruction reference is a separate field, because conflating "what is owned" with "where
the instruction lives" makes a claim unreadable as an ownership statement. Downgrade is not supported and
is not claimed.

## 8. Security review

No process surface, no filesystem surface and no new grant. The note and the instruction reference are
both bounded and validated before write, and the instruction path refuses absolutism and traversal. The
one authority-relevant decision is negative and deliberate: no actor parameter exists, so a child cannot
name a sibling or a grandchild even by supplying a value.

## 9. Documentation and operations

`architecture/tool.md` states the claim lifecycle, who may transition what, and that the note is not an
instruction field; `architecture/workstream_claims.md` and the contract matrix are updated, with the
matrix's consumer marker moved to the current claim call site. The generated tool catalog is regenerated.

## 10. Unresolved findings

1. **No direct owner transfer.** `claim` assigns ownership to the bound caller and `request_handoff`
   records a request, so a parent cannot hand a claim to a specific child. If the delegation channel needs
   that, it is a new action and an authority decision, not a parameter to bolt on. Severity: low for this
   milestone, which delivers completion, blocking and leases.
2. **Single-process concurrency evidence.** Contention is proven by version and generation movement, not
   by two racing processes. Severity: low — the store's CAS is the same one R002-style tests exercise.

## 11. Roadmap disposition

P002 is closed. The planning-corpus roadmap's four layers now each have an owner: prose intent in the
corpus (P001, conditionally closed on its commit path), structure in `WorkPlan` under ADR-0003,
assignment in the claim store (this milestone), and attention in the parent-only checklist. P003 remains
deferred on Eggplan's own gaps.

P002 does not inherit P001's conditionality: it takes nothing from the corpus commit path and types its
instruction reference locally.

## 12. Registry updates

- Roadmap §12: P002 `ready` → `closed`.
- `plans/registry.md`: the P002 row moves to *Recently closed or conditionally closed work*; the planning
  corpus subsystem row records P001 conditionally closed and P002 closed.