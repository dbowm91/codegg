# Agent Context Discovery Corrective M002 — The Core Owns Consolidation

Status: draft — not ready for handoff
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`

Source roadmap: `plans/subsystems/agent-context-discovery-surface-corrective-addendum.md#m002`
Long-term requirements: `plans/000-long-term-specification.md` §§24, 26, 29
Applicable ADRs: none reopened. §14 names the ADR stop conditions.
Primary class: capability

## 1. Objective

Make one consolidation routine the only writer of project memory, called by the core at a
successful terminal transition, writing the durable `ProjectId`
namespace, with a topic key that can match, a supersede direction that is honest, bounded
history, and a `/memory-consolidate` effect that answers in every runtime mode.

## 2. Why this milestone is ready

M001 gives the read path that makes what this milestone writes observable, so the change is
verifiable end to end rather than by internal inspection. The core already receives the
store, the message store and the resolved binding; the catalog already declares
`/memory-consolidate` as a `DaemonEffect` with `CommandExecute`. No new family, no new
capability vocabulary, and no storage engine are needed.

## 3. Current implementation evidence

- Consolidation runs only in the TUI, on `AgentFinished`, and only when `App::memory_store` is
  `Some` and `experimental.memory_auto_consolidate` is true. In daemon-client mode the CLI
  builds that store as `None`, so the automatic path cannot run; the flag also defaults to
  false.
- `App::handle_memory_command` is the only `/memory-consolidate` path and errors with 'Memory
  store not available' when the store is absent.
- The catalog row exists as `CommandKind::DaemonEffect` with
  `CommandCapability::CommandExecute`, but `build_inner_request` has no row for it, so the
  daemon would refuse it as `command_not_served` even where a store exists.
- `ConsolidateSession` keys existing records by title-with-prefix-stripped and looks up
  `format!("{pattern_type}:{matched_text}")`. The two key spaces cannot coincide, so the
  branch that supersedes is unreachable and every run adds records with fresh UUIDs.
- Where the branch would run it sets the **new** record's `superseded_by` to the **old**
  record's id, and `save_unlocked` skips every record with `superseded_by.is_some()`. A
  'superseded' record therefore exists only in memory and disappears at restart.
- `InprocCoreClient` is **not** a second core: it constructs a `CoreDaemon` and forwards
  `CoreClient::request` to it (`src/core/mod.rs`), kept for embedded/inproc mode. The real
  split is TUI-vs-core: the TUI holds the store and reads the flag, while the core — which
  owns the session binding and the turn — never consolidates.

## 4. Invariants that must not regress

1. Consolidation never fails, delays or rewrites a turn's terminal event.
2. New project memory is written only under `project/{sha256(ProjectId)}`.
3. A repeated run over unchanged messages adds no record.
4. A superseded record is never an effective read result, and its link points from the older
   record to the newer one.
5. Every transport mode performs the same consolidation for the same session, because there
   is one core.
6. `/memory-consolidate` requires a session and refuses without one rather than guessing.
7. No memory content enters a log, a run record or an event payload.

## 5. Scope

In: the consolidation routine, its topic key and supersede semantics, both core call sites,
the configuration read, the additive request variant, the effect-table row, and the removal of
the TUI's own consolidation.

Out: the read resolver (M001), the record format (M004), the prompt (M003), the root and
writer lease (M005), authorization and bounds (M006). Consolidation does not gain a new
model-facing tool and does not change scoring weights.

## 6. Required production changes

**Core (`crates/codegg-core/src/memory/`).**

- One `topic_key(pattern_type, matched_text)` used by both the scored match and the existing
  record. Decode an existing record's topic from its title prefix with one total mapping
  (`Preference:` → `UserPreference`, `Convention:` → `CodingConvention`, and so on). An
  unrecognized prefix falls back to the whole title. The two sides must call the same
  function; a test asserts a match, not a near-match.
- Supersede: when the new record wins, set the **old** record's `superseded_by` to the new
  id. The new record is not superseded.
- A repeat with identical content is a no-op; identical content under the same topic is the
  idempotency rule, so no per-session marker is required.
- Persist superseded records (remove the `superseded_by.is_some()` skip in `save_unlocked`)
  and filter them from every effective read. Prune beyond three superseded records per topic,
  oldest first, inside consolidation.
- Bound the routine: at most the existing 20 new records per run, and no more than the
  configured message count it is given.

**Core runtime (both implementations).**

- One function: given session id, `ProjectId`, workspace root and the message list, run the
  routine and return a count. It is not a trait method with two bodies.
- `CoreDaemon`: call it from the turn-completion task, after the terminal event is published,
  guarded by a successful stop reason, spawned so it cannot delay the terminal transition.
- `InprocCoreClient` needs no second call site: it delegates to `CoreDaemon`. Do not add a
  second mechanism for it; prove the delegation in a test instead.
- Read `experimental.memory_auto_consolidate` through the existing configuration snapshot,
  not a fresh disk read per turn. An absent or false flag means automatic consolidation is
  off, as today.

**Protocol and daemon.**

- One additive variant: `CoreRequest::MemoryConsolidate { session_id }` in the existing Ops
  family. No family is added and no existing variant changes shape. Record it in the plan's
  closure evidence as an additive protocol decision.
- Policy descriptor: `ScopeKind::ViaSession` with the narrowest existing read capability the
  session needs. If the correct descriptor requires a new `Capability` variant, stop for an
  ADR; do not reuse a write capability for a read.
- `handle_ops_request`: load the session's messages through the existing message-store read
  path, resolve the durable `ProjectId` from the daemon's own session binding, and run the one
  consolidation function. A session the caller cannot see is refused without enumeration.

**Command surface.** Add one effect-table row for `("memory_consolidate", "")` returning
`CommandEffect::NeedsSession` when the scope names none, otherwise the additive request. Keep
the catalog row's kind and capability unchanged.

**TUI.** Delete the `AgentFinished` consolidation task and `App::memory_auto_consolidate`'s
use for consolidation. Route `/memory-consolidate` through the command path in every mode;
delete the local branch that reads `App::memory_store`.

## 7. Ordered work packages

**WP1 — topic key and supersede.** Accept: two consolidations of identical messages produce
one effective record and one superseded predecessor; the link points old→new; a third run
adds nothing.

**WP2 — persistence and filtering.** Accept: a superseded record survives save/reload, is
absent from `search_scoped`, `get_scoped` and the effective list, and is pruned beyond three
per topic.

**WP3 — one routine, one core, two entry points.** Accept: a completed turn with the flag
on and a manual `/memory-consolidate` over the same messages produce the same records under
the `ProjectId` namespace, and `--standalone` agrees because it delegates to the same core.

**WP4 — request, policy, effect row.** Accept: `/memory-consolidate` answers in both
transport modes;
no session → `NeedsSession`; a foreign session → refused; the catalog version is unchanged.

**WP5 — remove the TUI path and add the tests in §10.**

## 8. Failure, cancellation, restart, contention semantics

- A consolidation failure is logged with a count and never surfaced as a turn failure. The
  terminal event has already been published.
- Shutdown cancels the spawned task; an interrupted save leaves the previous file intact
  because the write is a synced temporary file plus rename.
- Two concurrent consolidations for one session are possible if two turns finish together.
  The topic key plus identical-content no-op makes the second harmless; M005's writer lease
  makes a cross-process second writer refuse rather than interleave.
- A failed message read is a logged skip, not an empty consolidation.

## 9. Compatibility and migration

The request variant is additive. Existing path-keyed records stay readable through M001 and
are not moved. The record format is unchanged; `topic` is decoded from the title, so a file
written by an older build still participates in de-duplication. Older clients that never send
`MemoryConsolidate` are unaffected, and `/memory-consolidate` remains the only user entry.

## 10. Required tests

- Core: topic key equality across both directions; supersede direction; identical-content
  no-op; pruning bound; superseded persistence and filtering.
- Core: a record whose title prefix is unknown still participates via whole-title key.
- Daemon: successful terminal consolidates once; failed/cancelled terminal does not.
- Daemon: flag false → no consolidation; flag true → consolidation.
- Daemon: a second identical run adds nothing.
- Both cores: the same message fixture produces the same effective records.
- Command: `/memory-consolidate` with no session → `NeedsSession`; with a session → count.
- Security: a session outside the caller's authority is refused without enumeration.

## 11. Required verification commands

```bash
cargo test -p codegg-core -- memory
cargo test -p codegg --test agent_loop -- memory
cargo test -p codegg --lib -- core::daemon_commands
scripts/verify.sh scoped
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/memory.md`: describe the single consolidation routine, the topic key, the
old→new supersede direction, the pruning bound, the ProjectId write identity and the
configuration flag. `architecture/core.md` or the command-surface doc: record that
`/memory-consolidate` is a daemon effect served by the one core in every transport mode.

## 13. Acceptance criteria (externally observable)

1. With the flag enabled, a completed turn in daemon-client mode adds project memory.
2. `memory_search(scope=current_project)` returns that memory in a later turn.
3. Re-running consolidation on the same session adds no record.
4. `/memory-consolidate` reports a count in `--standalone` and in daemon-client mode.
5. A superseded record is retained on disk and excluded from every read.
6. No TUI process writes project memory.

## 14. Stop conditions

- Stop if the core has no post-turn hook that can run this work without delaying or
  rewriting the terminal event.
- Stop for an ADR if the request cannot be an additive variant in the Ops family, or if the
  policy descriptor needs a new `Capability` variant.
- Stop if consolidation would have to run synchronously on the terminal path to be correct.
- Stop if a session's `ProjectId` cannot be resolved by the daemon; report rather than
  falling back to the workspace path as the write identity.

## 15. Closure evidence required

- The §10 test results, labelled by core.
- A measured before/after on one fixture: record count on the first, second and third run.
- `scripts/verify.sh quick` green.
- The recorded additive-protocol note required by §6.

## 16. Handoff notes

The de-duplication bug is not 'the key has a typo'. The two sides are built from different
fields — one from a rendered title, one from a pattern type and matched text — so any fix
that only normalizes case will still never match. Build one function and call it twice.

Do not delete the TUI's `App::memory_store` field here. M005 owns the deletion; this
milestone removes the consolidation use and the local `/memory-consolidate` branch only.