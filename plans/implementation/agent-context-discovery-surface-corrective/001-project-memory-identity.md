# Agent Context Discovery Corrective M001 — One Project-Memory Identity for Reads

Status: draft — not ready for handoff
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`

Source roadmap: `plans/subsystems/agent-context-discovery-surface-corrective-addendum.md#m001`
Long-term requirements: `plans/000-long-term-specification.md` §§24, 27, 29
Applicable ADRs: none reopened. §14 names the ADR stop conditions.
Primary class: invariant

## 1. Objective

Make the model-facing project scope resolve one host-derived binding to a bounded ordered set
of namespaces — the durable `ProjectId`, the workspace path as read-only compatibility, and
the legacy MD5 form — so project memories written before the identity cut-over are
retrievable, and record which source answered.

## 2. Why this milestone is ready

No hard dependency. Both inputs already reach the construction site: the durable identity
arrives as `TurnRunInput.project_id` (the session's stored projection), and the resolved root
arrives as `ExecutionContext::workspace_root`, which every tool executor is required to use
instead of the process working directory. The store already implements scoped reads over a
namespace list. D1 is accepted (2026-11-28): `ProjectId` is the write authority and the path
namespace is read-only compatibility, which is exactly the read source this milestone adds.

## 3. Current implementation evidence

- `MemoryReadScope::for_project(Option<&str>)` maps one identity to
  `project/{sha256(identity)}` and `project/{md5(identity)}`. The second member is the legacy
  hash of the same identity, not a second identity, so it cannot bridge a path-keyed record
  to a `ProjectId`-keyed read.
- `src/tool/mod.rs` builds the scope from `ToolRegistryOptions.project_identity`, which the
  turn sets to the `ProjectId` when the session has one and to the workspace root only when
  `ProjectId::parse` fails.
- Consolidation writes `project_namespace(active_workspace_root)` from the TUI
  (`crates/codegg-tui/src/runtime/app_events.rs` and `crates/codegg-tui/src/app/mod.rs`).
- No read path derives a path namespace, so path-keyed records cannot be returned by
  `memory_search` or `memory_get`.
- `search_scoped` already excludes superseded records, sorts by importance then recency then
  source then id, and truncates to its limit. `get_scoped` checks namespace membership before
  calling `get`, so a foreign id is neither observable nor counted.

## 4. Invariants that must not regress

1. The model selects a scope kind (`user`, `current_project`, `both`), never a namespace or a
   path.
2. Every namespace in the set derives from the turn's resolved binding. A tool argument can
   never add one.
3. The path namespace is read-only for the model-facing path. The transitional TUI writer is
   the only remaining writer and M002 removes it; this milestone must not add another.
4. Every read stays bounded by its limit and excludes superseded records.
5. A record belonging to another project is never returned, and its existence is not
   inferable from a refusal.
6. `MemoryReadScope` remains host-derived and is not constructible from tool input.

## 5. Scope

In: the scope type and resolver, the read merge and ordering, the tool-registry call site, the
TUI's read-only display paths, one diagnostic, and the tests named in §10.

Out: the consolidation trigger and its write identity (M002), the record format (M004), the
prompt selector (M003), the store root and writer lease (M005), authorization and bounds
(M006). This milestone does not change what any writer writes.

## 6. Required production changes

**Core (`crates/codegg-core/src/memory/mod.rs`).** Replace `for_project` with a single
resolver that takes the durable identity and the resolved workspace root and yields a
`MemoryReadScope` whose entries carry a source tag:

```
user                    -> user/preferences
current_project         -> project/{sha256(ProjectId)}
current_project_path    -> project/{sha256(resolved workspace root)}   (read-only)
current_project_legacy  -> project/{md5(each identity above)}          (read-only)
```

- Order is fixed as above; the sort's source tie-break uses the declaration order, not the tag
  string.
- `search_scoped` returns at most one entry per memory id. Two ids are distinct records even
  when their text matches; M002's topic key is what collapses those, not this milestone.
- `get_scoped` checks every admitted namespace before incrementing `access_count`.
- A lookup answered only by `current_project_path` or `current_project_legacy` records a
  bounded counter the caller can read for diagnostics; it never logs content.

**Tool construction (`src/tool/mod.rs`, `src/tool/factory.rs`).** Build the scope once from
the `ProjectId` and `ExecutionContext::workspace_root` already passed to
`build_session_tool_registry`. Do not add a second identity source, and do not read the
process working directory.

**TUI read paths (`crates/codegg-tui/src/commands/memory.rs`).** Where the command already
computes a project namespace for display, derive it through the same resolver so the
dashboard and the model agree about which namespaces a project has. This is presentation; it
adds no store and no write.

**Diagnostics.** One debug-level event per fallback-answered read: session id, project id,
count, and which source answered. No memory content, no path, no title.

## 7. Ordered work packages

**WP1 — scope type and resolver.** Introduce the tagged entries and the resolver; keep a
`user_only()` constructor for callers with no project binding. Acceptance: a unit test asserts
the exact entry set and order for (identity, root), for (identity, no root), and for (no
identity, root).

**WP2 — read paths.** Teach `search_scoped` and `get_scoped` to consume the set. Acceptance:
a record in each admitted namespace is found; a record in a foreign project is not; a
superseded record is not; the limit is honoured across the merged set, not per namespace.

**WP3 — registry call site.** Build the scope in `build_session_tool_registry` from the two
authoritative inputs. Acceptance: a registry built for a session with a `ProjectId` and a
different workspace path admits both namespaces; a registry built with no store registers no
memory tool, as today.

**WP4 — TUI display.** Route the dashboard's project namespace through the resolver.
Acceptance: the dashboard and the model list the same records for the same project.

**WP5 — diagnostics and regression tests.** Add the counter and the tests in §10.

## 8. Failure, cancellation, restart semantics

- A missing workspace root removes `current_project_path` and its legacy form from the set;
  the scope remains valid and user-only reads still work. It is not an error.
- A malformed record in one file must not abort the other namespaces; loading is already
  best-effort, and M004 removes the panic path.
- Reads are synchronous over an in-memory map; there is no cancellation surface and no
  partial result. A restart reloads from disk with no in-flight state.

## 9. Compatibility and migration

No file-format change and no data movement. Existing path-keyed records become readable
where they were not; nothing is deleted or rewritten. `current_project_legacy` keeps the
MD5-era records readable. Once M002 lands, new records stop appearing under the path
namespace and the fallback quietly ages out.

## 10. Required tests

- Unit: resolver entry set and order for the three binding shapes.
- Unit: merged search honours one global limit and one global order.
- Unit: a foreign project's record is absent from both search and `get_scoped`.
- Unit: a superseded record is absent even when it exists in the path namespace.
- Unit: `access_count` is not incremented for a foreign id.
- Integration: a store containing a path-keyed record and a `ProjectId`-keyed record returns
  both to `memory_search(scope=current_project)`, each with its own `source_scope`.
- Regression: no call site constructs a scope from a string the model can supply.

## 11. Required verification commands

```bash
cargo test -p codegg-core -- memory
cargo test -p codegg --test agent_loop -- memory
scripts/verify.sh scoped
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/memory.md`: replace the single-identity namespace description with the four
admitted sources, mark the path and legacy forms read-only, and state that the model selects a
scope kind only. Do not restate the resolution order in two places.

## 13. Acceptance criteria (externally observable)

1. A record written under `project/{sha256(workspace path)}` is returned by
   `memory_search(scope=current_project)` on a turn whose `ProjectId` is different.
2. Its `source_scope` is `current_project_path`; a `ProjectId`-keyed record reports
   `current_project`.
3. A record in another project's namespace is never returned.
4. Merged results respect the requested limit and exclude superseded records.
5. No new write targets the path namespace.

## 14. Stop conditions

- Stop if the only available workspace root on some construction path is a model-supplied or
  process-CWD-derived path. The fallback must be derived from daemon-resolved authority;
  report the path instead of widening the scope.
- Stop if admitting the path namespace would let a session read a checkout outside its
  workspace binding. That is an authority change and needs an ADR.
- Stop if a second identity source is required to satisfy §13; report rather than adding one.

## 15. Closure evidence required

- The test list in §10 with observed results.
- `scripts/verify.sh quick` green.
- The `architecture/memory.md` diff.
- A short note naming every remaining caller that derives a project namespace, and whether it
  is a writer that M002 removes or a reader that uses this resolver.

## 16. Handoff notes

This milestone deliberately changes no writer. Landing it alone leaves consolidation writing
the path namespace, which the new read path now admits — that is the intended transitional
state, and M002 is what ends it. Do not 'fix' the writer here; the two changes have different
failure modes and different tests.

The temptation to dedupe path-keyed and `ProjectId`-keyed records by text belongs to M002's
topic key. Here, dedupe by id only.