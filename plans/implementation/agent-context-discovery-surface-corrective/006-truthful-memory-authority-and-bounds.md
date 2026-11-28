# Agent Context Discovery Corrective M006 — Truthful Memory Authority and Bounds

Status: draft — not ready for handoff
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`

Source roadmap: `plans/subsystems/agent-context-discovery-surface-corrective-addendum.md#m006`
Long-term requirements: `plans/000-long-term-specification.md` §§24, 27, 29
Applicable ADRs: none. §14 names the ADR stop conditions.
Primary class: invariant

## 1. Objective

Make the memory request surface say what it means and enforce it: a caller reads only the
namespaces its binding authorizes, a request is bounded, and a refused namespace is refused
rather than ignored or silently dropped.

## 2. Why this milestone is ready

M001 supplies the authorized namespace set and the resolver. The daemon already receives an
authority context and an authorization decision for every Ops request; this milestone uses
them instead of discarding them. No new capability vocabulary is required for the recommended
design.

## 3. Current implementation evidence

- The authorization policy describes every memory operation as `ScopeKind::Global` with no
  capability, under a comment stating that memory namespaces are caller-scoped and carry no
  project-keyed data. The records are keyed by project namespace, so the comment is false.
- `handle_ops_request` ignores its authority and authorization arguments.
- `MemoryList` takes a namespace string from the request and lists it directly. `MemoryRemember`
  takes one and writes it. `MemorySearch` ignores scope entirely and calls the unscoped
  `search`, which returns every namespace, including superseded records, with no limit.
- The command table's `memory_list` row passes the raw argument through as a namespace, and
  `memory_list` is unbounded. `memory_remember` accepts text of any size.
- `save_unlocked` silently skips an unsafe namespace, while `MemoryRemember` returns success,
  so a memory filed under an unsafe name is acknowledged and never persisted.
- `memory_search` and `memory_get` report `truncated` by comparing the formatted snippet's
  length with the content's; the formatter appends a three-byte ellipsis, so content one to
  three bytes over the limit reports `false`.
- `get` increments `access_count` in memory. Nothing persists it reliably and no ranking uses
  it.

## 4. Invariants that must not regress

1. A caller reads or deletes only records in a namespace derived from its resolved binding; a
   caller-supplied string selects a scope kind, never an arbitrary namespace.
2. A refused namespace is refused with a typed code and reveals nothing about existence.
3. Every request and every result is bounded; an over-limit request is refused before any
   work, and an over-limit result is truncated with an honest flag.
4. The model-facing tools keep their host-derived scope and never accept a namespace.
5. Memory content stays untrusted data; no result loses its provenance marking.
6. A write that cannot be persisted returns an error and is never acknowledged as success.

## 5. Scope

In: the policy description, the four request handlers, the additive binding field, the command
table's memory rows, the bounds, the truncation flag, the `access_count` disposition and the
unsafe-namespace refusal.

Out: the read resolver (M001), supersede filtering and the effective list (M002), the file
format (M004), the root and lease (M005), and any new capability variant.

## 6. Required production changes

**Policy description.** Correct the comment and the descriptors to say that memory is
user-owned and project-keyed, and that the request must name the project whose namespaces it
reads. Keep `ScopeKind::Global` only if the handler performs the project check itself;
otherwise move the read operations to `ViaSession`/`ViaProject` with the narrowest existing
read capability. A new capability variant is an ADR stop.

**Binding on the request.** Add one optional, serde-defaulted `project_id` field to the memory
variants that need project scope (`MemoryList`, `MemorySearch`, `MemoryForget`). An older
client that omits it is served the user namespace only. This is an additive DTO change; record
it with the consolidation variant as one protocol note.

**Namespace validation.** One function resolves the caller's admitted namespace set from the
principal and the named project (the same authority the daemon already computes for project
reads). A `namespace` in the request is accepted only if it is a member; otherwise the handler
returns `memory_namespace_not_authorized` with no detail. `MemoryRemember` admits
`user/preferences` only — the request path does not create project memory; consolidation does.

**Scoped search.** `MemorySearch` uses `search_scoped` over the admitted set with a limit of
`MAX_SEARCH_RESULTS`, and returns superseded-free results. It never calls unscoped `search`.

**Command table.** `memory`/`memory_list` take an optional scope selector (`user` or
`project`), not a namespace. An unrecognized argument is `UnreadableArgument`. The row passes
the resolved project from the command context, not from the argument.

**Bounds.** `MAX_REMEMBER_BYTES` 8 KiB, `MAX_NAMESPACE_BYTES` 256, `MAX_LIST_RESULTS` 100,
`MAX_SEARCH_RESULTS` 50. Reuse M004's `MAX_FILE_BYTES` rather than declaring a second file
limit. Refuse an over-limit request before touching the store.

**Honest flags.** Compute `truncated` from the pre-format length (`content.len() > limit`),
not from the formatted string.

**`access_count`.** Stop incrementing it in `get`. Keep parsing and writing the field for
format compatibility and record it as reserved; do not build a ranking on it in this
corrective.

**Unsafe namespaces.** Validate at `add`/`remember` with `is_safe_namespace` and return a typed
error. Keep the writer's defensive skip, but never as the only check.

## 7. Ordered work packages

**WP1 — admitted set.** Accept: user, current project, path-compat and legacy namespaces are
admitted; a foreign project's namespace and a traversal string are refused.

**WP2 — handlers.** Accept: list/search/forget honour the set; the raw search is no longer
reachable; an omitted `project_id` yields user-only.

**WP3 — bounds and flags.** Accept: each over-limit input is refused with its code; the
truncation flag is correct at limit+1..limit+3.

**WP4 — command rows.** Accept: `/memory` and `/memory-list` take a scope selector; an
unrecognized argument is `argument_unreadable`; no raw namespace reaches the store.

**WP5 — access_count and unsafe-namespace refusal.**

## 8. Failure, cancellation, restart semantics

A refused namespace and a missing record return the same code and message, so a caller cannot
enumerate another project's namespaces. A limit refusal happens before any read. A store that
is absent keeps the existing `missing_memory_store` answer. None of these paths writes.

## 9. Compatibility and migration

`project_id` is optional with a serde default, so existing clients keep working with user-only
scope. The command table's argument meaning changes from 'namespace' to 'scope selector'; the
old values are still readable as selectors or refused with a fixable code. No stored record
changes.

## 10. Required tests

- Unit: admitted-set resolution for a principal with and without a project binding.
- Unit: traversal, absolute and foreign namespaces are refused identically to a missing id.
- Unit: list and search honour their limits; an over-limit remember is refused before a write.
- Unit: `truncated` is true at limit+1 and false at limit.
- Unit: `get` no longer changes `access_count`.
- Integration: `/memory-search` returns only the caller's scopes.
- Integration: `/memory-list` with `project` and with `user`; an unknown argument is refused.
- Security: a second principal cannot read the first's project namespace by hash.

## 11. Required verification commands

```bash
cargo test -p codegg-core -- memory
cargo test -p codegg-core -- authorization
cargo test -p codegg --lib -- core::daemon_ops
cargo test -p codegg --test agent_loop -- memory
scripts/verify.sh scoped
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/memory.md`: state the authority model (user-owned, project-keyed, binding-derived
scope), the bounds, and that a caller cannot name a namespace. `architecture/authorization.md`:
correct the memory rows and their scope.

## 13. Acceptance criteria (externally observable)

1. A request naming another project's namespace is refused with one code, indistinguishable
   from a missing record.
2. `memory_search` and `/memory-search` return only the caller's scopes, bounded.
3. An 9 KiB remember is refused before it reaches the store.
4. A 101st list result and a 51st search result do not appear.
5. A record one byte over the snippet limit reports `truncated: true`.
6. A memory filed under an unsafe namespace returns an error, not success.

## 14. Stop conditions

- Stop for an ADR if validation needs a new `Capability` variant, a new request family, or a
  change to an existing variant that is not serde-defaulted and additive.
- Stop if the daemon cannot resolve a caller's project authority from the request; do not
  accept a caller-supplied project id without an authorization check.
- Stop if `MAX_FILE_BYTES` must differ from M004's value; report both requirements rather than
  declaring a second constant.

## 15. Closure evidence required

- The §10 results, including the cross-principal refusal.
- The corrected policy text and its diff.
- `scripts/verify.sh quick` green.

## 16. Handoff notes

The cheapest wrong fix is to keep the namespace string and add a prefix check. A caller can
compute the same digest for any project it knows the path of, so the check must be membership
in a set the daemon derived, not a syntactic test.

Do not add a capability variant to make the descriptor look tidy. If the handler performs the
project check, the descriptor's global scope is honest about the authentication requirement;
what must change is the comment and the false claim about what the data is.
