# Agent Context Discovery Surface — Persistent Memory Corrective Addendum

Status: proposed
Decisions: D1–D4 accepted by the owner on 2026-11-28 (§10).

Planning baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538` (2026-11-28, worktree
`feat-auto-20261128-8e1a8de3`). Revalidate current source before implementing any milestone.

Corrects: `plans/subsystems/agent-context-discovery-surface-roadmap.md` (closed; M001 and M002
closed). This addendum does not reopen either milestone's status; it records where the shipped
behaviour diverges from what M002 claimed and brings the subsystem back to its own invariants.

Evidence: the 2026-11-28 persistent-memory audit, findings MEM1–MEM13 in `agentfindings.md`
(git-ignored, never committed). That file is evidence, not authority; this addendum is the
authority for scope. An independent `verifier` pass confirmed every finding before this
document was written.

Long-term references:
- `plans/000-long-term-specification.md` §§4, 24, 26, 27, 29
- `plans/001-terminology-and-domain-model.md` (project identity, workspace binding)
- `plans/002-long-term-roadmap.md`
- `plans/003-planning-process.md`

Related ADRs: none reopened. No ADR is required to begin. §10 names the three conditions that
stop a milestone for an ADR instead of improvising.

## 1. Purpose and ownership boundary

The closed roadmap's M002 exposed the curated `MemoryStore` to the model through deferred
`memory_search` and `memory_get`, scoped to the user preference namespace and the current
authorized project namespace. The shipped read scope and the shipped writer disagree about
what a project *is*: consolidation files memories under a digest of the workspace path, while
the tools read a digest of the durable `ProjectId`. Nothing writes the namespace the tools
read, so the capability M002 claimed does not hold end to end. The same subsystem also
carries a consolidation de-duplication path that cannot fire, a record format that does not
round-trip, a store root outside `DaemonPaths`, and an authorization comment that contradicts
the data model.

Ownership is unchanged and not renegotiated here:

- `codegg-core::memory` owns the store, the record format and the read scope.
- The core runtime owns effects. `InprocCoreClient` is a delegate of `CoreDaemon`, not a
  second implementation: it constructs one and forwards `CoreClient::request`, so an effect
  added to the core exists in every transport mode. The divergence this addendum must avoid
  is TUI-vs-core, not daemon-vs-inproc.
- TUI and desktop present only. They may not hold a second store for a root another process
  owns.

Out of scope, and not to be pulled in by a milestone:

- the MCP resource and prompt projection owned by the closed roadmap's M001;
- the habit candidate store and the memory-to-skill promotion pipeline
  (`plans/subsystems/memory-skill-promotion-roadmap.md`, closed). The audit found that store
  bounded, testable and sound; it is not part of this corrective.

## 2. Work classification

### Invariants

- **I1 — one project identity for writes.** New project memory is written under the durable
  `ProjectId` namespace. A path-derived namespace is a read-only compatibility source so
  memories written before the cut-over do not disappear.
- **I2 — one writer per root.** A `MemoryStore` root has at most one process permitted to
  write it. A second writer refuses rather than overwriting another process's namespaces.
- **I3 — a record round-trips exactly.** For any content, saving and reloading returns the
  same bytes and the same record boundaries. No content can forge or truncate a record.
- **I4 — authority comes from the binding.** A memory read or write is scoped by the caller's
  resolved project/workspace/session binding, never by a string in the request.
- **I5 — a read is bounded and effective.** Every read returns at most its declared limit and
  never returns a superseded record as an effective result.

### Capabilities

- Consolidated project memory is retrievable by the model on demand (M001, M002).
- Consolidation and `/memory-consolidate` work in every runtime mode, not only in-process
  standalone (M002).
- The prompt carries a deterministic, bounded memory block (M003).

### Infrastructure

- The identity resolver (M001), the single consolidation routine (M002), the record format
  version (M004) and the writer lease (M005).

### Polish

- `access_count` disposition, the `truncated` boundary, and fallback diagnostics (M006).

## 3. Non-goals

- **The habit and promotion store.** Closed and sound; not reopened.
- **Semantic, vector, transcript or team memory.** The closed roadmap's §13 defers these.
  This addendum does not add an index, an embedding store or a second database.
- **A new storage engine.** Records stay Markdown under the memory root.
- **Changing `ProjectId` derivation.** The identity is opaque and durable; the namespace is a
  function of it, not a replacement for it.
- **Destructive path-to-ProjectId migration.** D1 accepts a read-through fallback; a
  milestone must not delete a path-keyed namespace on first sight.
- **A memory browser beyond the existing commands.**
- **`access_count` as a ranking signal.** It may be recorded as reserved; making it
  authoritative is a product decision, not a corrective.
- **Any claim about Windows paths.** Nothing here asserts platform coverage beyond what the
  code does.

## 4. Current state (evidence, no fragile line numbers)

**Storage.** One `MemoryStore` holds every memory from every namespace in one `HashMap` and
persists one `MEMORY.md` per namespace, records concatenated with `---` delimiters. A save
takes an `flock` on the root lock file, writes a synced temporary file and renames it.
Every save rewrites every namespace from that process's snapshot.

**Writers.** Two, and they disagree:

- `MemoryRemember` writes `user/preferences`. The command table hardcodes that namespace, so
  a human cannot create a project memory by hand.
- TUI `AgentFinished` consolidation writes `project/{sha256(workspace path)}`. It requires
  `App::memory_store` and `experimental.memory_auto_consolidate`, which defaults to false.
  In daemon-client mode — the default runtime mode — the CLI builds that store as `None`, so
  automatic consolidation cannot run at all.

**Readers.** Three:

- Prompt injection reads `user/preferences`, takes ten entries in `HashMap` order, and does
  not sort or filter. `get_memory_summary`, the sorted and filtered summary that
  `architecture/memory.md` names as the injection path, has no caller.
- `memory_search` and `memory_get` derive their scope from `ProjectId` and cannot see the
  path-keyed records consolidation writes. `MemoryReadScope::for_project` maps one identity
  to its SHA-256 namespace and that same identity's legacy MD5 namespace; it is not a
  path-to-`ProjectId` crosswalk, and no such crosswalk exists.
- The TUI's `/memory` and `/memory-search` handlers read the local or daemon store unscoped,
  so they show every project's records including superseded ones.

**Defects that follow from the above**, each recorded with evidence in `agentfindings.md`:

1. project memory is write-only for the model (MEM1, MEM2);
2. the M002 plan's required path-compatibility fallback was never built (MEM2);
3. de-duplication cannot fire, the supersede direction is inverted, and superseded records are
   dropped on save (MEM3, MEM12);
4. prompt content is nondeterministic and user-only (MEM4);
5. automatic consolidation is unavailable in the default mode (MEM5);
6. content containing a blank line and `---` truncates a record, and a file ending at the
   closing delimiter panics the parser (MEM6);
7. the store root bypasses `DaemonPaths` and the tests write the developer's real memory
   directory (MEM7);
8. the empty-root `Default` is a latent working-directory write (MEM8);
9. memory authorization declares global, caller-scoped access for project-keyed data
   (MEM9, MEM11, MEM13);
10. the store and the request surface are unbounded (MEM10).

**Also measured.** `/memory-consolidate` is already declared `CommandKind::DaemonEffect` with
`CommandCapability::CommandExecute` in the catalog, but the daemon effect table has no row for
it, so the catalog advertises an effect the daemon refuses. `InprocCoreClient` delegates to `CoreDaemon`, so a single effect-table row serves every
transport mode; the missing row is the only defect.

## 5. Target architecture

**One resolver.** A single `MemoryScope`, built from the turn's resolved `ProjectId` and
`ExecutionContext::workspace_root`, yields a bounded ordered set of namespaces with a tag per
source: `user`, `current_project` (ProjectId), `current_project_path` (read-only
compatibility), `current_project_legacy` (MD5 of each). `search_scoped` and `get_scoped` read
the set; nothing writes it. The model still selects only a scope kind, never a namespace.

**One write identity.** `/memory-remember` keeps `user/preferences`. Consolidation writes
`current_project` only. The path namespace stops receiving new records once M002 lands; its
existing records remain readable through M001's fallback.

**One consolidation routine.** A single core function takes a session id, the durable
`ProjectId`, the workspace root and the message list, and performs detect → score → topic-key
→ supersede → prune → save. Both cores call it at a successful terminal transition. The TUI
stops running its own copy.

**One prompt selector.** A deterministic, bounded selector returns at most N entries and M
bytes, ordered by importance, then recency, then id, with superseded records excluded and
titles sanitized to one line. The same input always produces the same block.

**One record format.** Each record carries a format version and an explicit content length,
so the reader never guesses a boundary; legacy records remain readable and are rewritten on
the next save.

**One writer per root.** The root comes from `DaemonPaths`, and a writer holds a process-lifetime
lease. A second writer refuses writes with a typed error and continues to read.

**Truthful authority.** Memory requests are scoped to the caller's own user namespace and the
project namespaces its binding authorizes. A namespace string the caller supplies is validated
against that set, or refused.

## 6. Dependency graph

```
M001 identity resolvers ──┬── M002 daemon-owned consolidation
                          ├── M003 deterministic prompt
                          └── M006 truthful authority and bounds
M004 record format        (independent)
M005 one writer per root  (independent; its TUI-store deletion follows M002)
```

- **Hard:** M002, M003 and M006 consume M001's resolver as an interface, not an implementation
  detail. Landing them first would duplicate the namespace logic this addendum exists to
  unify.
- **Soft:** M005's root and lease work is independent; deleting the TUI's store clone waits on
  M002 so no mode is left without an owner.
- **None:** M004 touches the file format only and can land first, last, or alone.

## 7. Milestones

### M001 — One project-memory identity for reads (invariant)

Plan: `plans/implementation/agent-context-discovery-surface-corrective/001-project-memory-identity.md`.
Objective: a bounded read scope that includes the ProjectId namespace, the path-derived
namespace read-only, and the legacy MD5 form, with a stable order and a tagged source.
Dependencies: none. Exit: a memory written under the path namespace is returned by
`memory_search(scope=current_project)` on a turn whose `ProjectId` differs, a foreign
project's record is not returned, and no write targets the path namespace.

### M002 — The core owns consolidation (capability)

Plan: `plans/implementation/agent-context-discovery-surface-corrective/002-daemon-owned-consolidation.md`.
Objective: one consolidation routine called by the core at a successful terminal, writing
the ProjectId namespace, with a working topic key, a correct supersede direction, bounded
history, and a `/memory-consolidate` effect-table row that works in every mode.
Dependencies: M001. Exit: enabling the flag consolidates in daemon-client mode; a repeated
run on unchanged messages adds nothing; `/memory-consolidate` answers in `--standalone` and in
daemon-client mode; the TUI no longer consolidates.

### M003 — A deterministic, bounded memory prompt (capability)

Plan: `plans/implementation/agent-context-discovery-surface-corrective/003-deterministic-memory-prompt.md`.
Objective: replace the unordered `.take(10)` with a selector that excludes superseded records,
covers user and current-project scope, and is stable across process starts.
Dependencies: M001. Exit: two stores with identical records produce byte-identical blocks
regardless of insertion order; a superseded record never appears; the block respects its
entry and byte budget.

### M004 — A record format that round-trips (invariant)

Plan: `plans/implementation/agent-context-discovery-surface-corrective/004-round-trip-record-format.md`.
Objective: versioned records with an explicit content length, bounds-checked parsing that
cannot panic, symmetric title escaping, and a legacy reader that rewrites on next save.
Dependencies: none. Exit: a property test round-trips delimiter-bearing, quoted, unicode and
empty content; a file ending at the closing delimiter loads as a record rather than panicking.

### M005 — One writer per memory root (infrastructure)

Plan: `plans/implementation/agent-context-discovery-surface-corrective/005-one-writer-per-memory-root.md`.
Objective: derive the root from `DaemonPaths`, add a root-injectable constructor, remove the
empty-root default, hold a process-lifetime writer lease, and isolate every test.
Dependencies: none (the TUI-store deletion follows M002). Exit: no production or test path
writes outside its declared root; a second writer is refused with a typed error and does not
clobber; deleting the store in one process cannot remove another's records.

**Landed (2026-11-29).** The root is `DaemonPaths::config_root().join("memory")` via
`from_paths`, `with_root` refuses a non-absolute or non-directory root, `impl Default` is gone
so the empty-root working-directory write cannot recur, and the CLI's fallbacks pass `None` with
one warning instead of substituting a working-looking empty store. The writer lease is
`flock(LOCK_EX | LOCK_NB)` on `root/.writer`, taken on the first write and held for the store's
lifetime: a second store still reads, its write is refused with
`MemoryError::RootOwnedElsewhere`, and the first store's index stays byte-identical.
`scripts/check_memory_test_isolation.py` keeps it that way and self-tests both injected defects,
and it runs in `verify.sh quick` and in CI. WP5 was already discharged by M002, which deleted the
TUI store.

### M006 — Truthful memory authority and bounds (invariant)

Plan: `plans/implementation/agent-context-discovery-surface-corrective/006-truthful-memory-authority-and-bounds.md`.
Objective: correct the authorization description, validate a caller namespace against the
resolved binding, make daemon search scoped, and bound every request and file read.
Dependencies: M001. Exit: a namespace outside the caller's authorized set is refused;
`/memory-search` returns only the caller's scopes, bounded; oversize remember, list and file
reads are refused with a typed error.

## 8. Cross-cutting requirements

**Storage.** One root policy (`DaemonPaths`), one record format version, one writer lease.
No migration deletes data; legacy records are readable and rewritten in place.

**Protocol.** One additive `CoreRequest::MemoryConsolidate { session_id }` in the existing Ops
family is the only protocol change. It adds no family, changes no existing variant and changes
no DTO shape. If implementation needs a new family, a changed existing variant or a new
capability variant, stop for an ADR.

**Security.** Memory content is untrusted data: every read keeps the existing provenance and
`trust` marking. Authority is the caller's binding. A refused namespace reveals nothing about
what exists.

**Concurrency.** The writer lease is process-lifetime and released on death. Reads take no
lease. Consolidation runs off the terminal path and must not delay `TurnCompleted` or
`TurnFailed`.

**Observability.** A fallback read that answers from the path namespace emits one debug event
with the session, the project id and the count. A refused write emits a typed error the command
renders. No memory content enters a log.

**Documentation.** `architecture/memory.md` is corrected for the storage root, the injection
path, the supersede semantics, the identity split and the authority model. The closed
roadmap gains a §14 pointer to this addendum; no milestone status changes.

## 9. Verification strategy

- Unit: resolver namespaces and order; topic key; supersede direction; selector determinism;
  format round-trip (property test); namespace validation; bounds.
- Integration: a turn in daemon-client mode consolidates under `ProjectId`;
  `memory_search(scope=current_project)` finds the result; `/memory-consolidate` answers in
  every transport mode; a foreign namespace is refused.
- Restart: save, drop the store, reload, compare records byte for byte.
- Contention: two stores on one root — the second writer refuses and the first's records
  survive; a killed writer releases its lease.
- Security: a caller-supplied namespace outside the binding is refused without enumeration;
  the model cannot select a namespace, only a scope kind.
- Commands: `cargo test -p codegg-core -- memory`, the owning families for the tool and
  daemon tests, `scripts/verify.sh scoped`, then `scripts/verify.sh quick`.
- Recurrence guards: a test-isolation guard that fails when a test constructs the production
  store, and a round-trip property test that includes the delimiter case. Registered in
  `scripts/verify.sh` so neither depends on memory.

## 10. Risks and decision points

**D1 — Long-term project identity.** **Accepted 2026-11-28.** `ProjectId` is the write authority
and the path namespace is read-only compatibility, as M002 §B required. Rejected: a destructive
path-to-ProjectId migration (loses records on a worktree rename); making `ProjectId`
path-derived (changes a durable identity; ADR).

**D2 — Superseded records.** **Accepted 2026-11-28.** Superseded records persist, are filtered
from every read, and are pruned beyond three per topic. Rejected: delete on replace (loses
history and falsifies the record format's linked-record field); keep unbounded (grows the file
without limit).

**D3 — A second writer.** **Accepted 2026-11-28.** One writer lease per root; a second process
reads and refuses writes with a typed error. Rejected: merge-on-save (needs deletion tombstones
and a storage redesign); last-writer-wins (today's silent loss).

**D4 — Prompt scope and payload.** **Accepted 2026-11-28.** User plus current project, title
plus a one-line bounded snippet, 10 entries / 2 KiB. Rejected: user only (leaves project memory
unreachable without a tool call); titles only (an id and a title rarely carry the fact).

**ADR stop conditions.** (a) The consolidation request cannot be an additive variant in the
existing Ops family. (b) Namespace validation needs a new `Capability` variant. (c) A durable
migration must delete or rename existing records. In each case the milestone stops and reports
rather than choosing.

**Risk — a second core.** The first read said `InprocCoreClient` was a separate core. It is
not: it constructs a `CoreDaemon` and forwards requests. The risk that remains is a milestone
implementing consolidation in the TUI (where the store and the flag currently live) instead of
the core, which would leave daemon-client mode unable to consolidate at all. Every milestone's
acceptance is therefore written against the core path.

**Risk — prompt churn.** Adding project memories to the prompt changes prompt content for
every session. The selector's stability and byte budget are the mitigation; the block label
must stay constant so a stable prefix remains cacheable.

## 11. Completion definition

This corrective is complete when:

- consolidated project memory is retrievable by the model, from the write to the read, with no
  second namespace derivation;
- consolidation runs in every runtime mode and is idempotent on unchanged messages;
- the prompt block is deterministic, bounded, superseded-free and covers project scope;
- the record format round-trips arbitrary content without truncation or panic;
- one process writes a root, the root comes from `DaemonPaths`, and no test writes user data;
- a caller cannot read or write a namespace its binding does not authorize;
- `architecture/memory.md` matches the code on root, injection, supersede and authority.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| M001 one project-memory identity | closing | `plans/implementation/agent-context-discovery-surface-corrective/001-project-memory-identity.md` | — | none |
| M002 core-owned consolidation | closing | `plans/implementation/agent-context-discovery-surface-corrective/002-daemon-owned-consolidation.md` | — | M001 |
| M003 deterministic prompt | closing | `plans/implementation/agent-context-discovery-surface-corrective/003-deterministic-memory-prompt.md` | — | M001 |
| M004 round-trip record format | closing | `plans/implementation/agent-context-discovery-surface-corrective/004-round-trip-record-format.md` | — | none |
| M005 one writer per root | closing — root, lease and guard landed | `plans/implementation/agent-context-discovery-surface-corrective/005-one-writer-per-memory-root.md` | — | none |
| M006 authority and bounds | ready | `plans/implementation/agent-context-discovery-surface-corrective/006-truthful-memory-authority-and-bounds.md` | — | M001 |

M001–M005 have landed and are **closing**; none is `closed`, because no
`plans/closure/agent-context-discovery-surface-corrective/00N-status.md` exists and a landed
commit is not closure evidence. Reads resolve through one `MemoryReadScope`, consolidation is
core-owned with the TUI store gone, the prompt selector is deterministic and bounded at 10
entries / 2 KiB, and the record format carries `format_version` and `content_bytes` with
escaping, a 4 MiB bound and a directory sync. Evidence: `cargo test -p codegg-core -- memory`
and `cargo test -p codegg --test agent_loop -- memory`; audit coverage added `memory_consolidate`
at `01cdd599f`, and local `scripts/verify.sh quick` is green there. M005 then took the root off
the hardcoded `dirs::config_dir()` path, removed the empty-root `Default`, and added the writer
lease with its isolation guard, so the root defect described above is closed by code; M006's
authority and bounds defects still stand.
