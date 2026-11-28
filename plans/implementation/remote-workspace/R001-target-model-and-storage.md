# Remote Workspace Milestone R001 — Target model and storage

Status: ready for handoff (ADR-0067 accepted 2026-11-28)

Repository baseline: `77f32ebed` (`origin/feat/auto-20261126-cae46b00`)

Source roadmap:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` §7 R001

Long-term requirements:

- `plans/000-long-term-specification.md` — product goal 8
- `plans/002-long-term-roadmap.md` — Phase 14 exit criteria ("remote paths are never
  interpreted as local paths")

Applicable ADRs:

- `plans/adrs/ADR-0067-remote-workspace-target-identity-and-node-execution-boundary.md`
  (**proposed** — must be accepted before implementation opens)

Primary class: **invariant**

## 1. Objective

Introduce an execution **target** on the workspace record, and a remote root that cannot
become a local `PathBuf`, so that every later milestone compiles against a type boundary
instead of relying on a runtime check. **No behaviour change:** no SSH code, no node, and a
remote workspace remains refused by every existing entry point.

## 2. Why this milestone is ready

It is not ready yet, and this record says so rather than implying it: ADR-0067 is
`proposed`. Nothing else gates it. It has no dependency on R002 or R003a, so it can run as
one of three parallel first tracks.

## 3. Current implementation evidence

At baseline `77f32ebed`:

- `crates/codegg-core/src/workspace.rs` — `WorkspaceRecord` holds
  `canonical_root: PathBuf`; `WorkspaceRegistry::get_or_register` funnels every
  registration through `canonicalize_workspace_root`, which requires an absolute,
  existing, non-symlink directory and then calls `tokio::fs::canonicalize`. **A remote path
  cannot pass this function**, which is why the local rule is currently airtight.
- The same module defines `ExecutionContext` with `workspace_root`, `working_directory`,
  `allowed_read_roots` and `allowed_write_roots` all as `PathBuf`, and the
  `resolve_relative_cwd` / `resolve_read_path` / `resolve_write_path` helpers that
  canonicalize against the local disk.
- `crates/codegg-core/src/session/schema.rs` — the `workspace` table declares
  `canonical_root TEXT NOT NULL UNIQUE`. Migrations are `migrate_v{N}` functions
  dispatched from a version match and recorded by `migrate_and_record`; the highest is
  `migrate_v95`, and a test asserts the resulting version is `95`.
- `crates/codegg-core/src/storage/mod.rs` — `STORAGE_LAYOUT_VERSION: u32 = 95`.
- `crates/codegg-core/src/project_catalog.rs` — `Locator::Ssh` exists with no
  `workspace_id`, `summary()` deliberately omits the remote path, and `attach_locator`
  stores only placeholder data for the remote arms.
- `scripts/check_project_catalog_invariants.py` fails the build if a remote locator gains a
  `&Path`/`PathBuf` accessor or starts populating `canonical_root`. It supports
  `--self-test`.
- Thirteen tool families are constructed from one workspace root via
  `with_allowed_root` in `src/tool/mod.rs`.

## 4. Invariants that must not regress

- **A remote path is never interpreted as a local path.** After this milestone it must be
  impossible to obtain a `Path`/`PathBuf` from a remote root, not merely discouraged.
- **The local uniqueness rule is preserved verbatim**: two local workspaces cannot share a
  canonical root.
- **One authority, one daemon.** No new store, no new scheduler, no new authority.
- **Existing workspaces are unchanged after migration**: same ids, same roots, same bindings.
- The project-catalog guard keeps its teeth; it is **rewritten into its successor**, never
  deleted.

## 5. Scope

### In scope

- `WorkspaceTarget` (kind plus, for SSH, a host reference) and `TargetRoot` in
  `codegg-core`.
- The target dimension on `WorkspaceRecord` and in the `workspace` table, with
  target-qualified uniqueness.
- `ExecutionContext` carrying a target, with the remote arm holding no `PathBuf`.
- One additive migration and the `STORAGE_LAYOUT_VERSION` bump.
- The guard rewrite and its non-vacuity proof.
- Documentation and catalog regeneration.

### Explicitly out of scope

- Any `ssh` invocation, any process spawn, any new dependency.
- The node role, the wire, a host table, a DTO field, a TUI surface.
- Worktree binding, checkpoint and writer-permit keying for a remote root.
- Deciding what an artifact store means for a remote workspace.
- Making any remote entry point succeed. Registration still refuses at the end of this
  milestone.

## 6. Required production changes

### Core/domain

- A `WorkspaceTarget` value: `Local` or `Ssh { host: RemoteHostRef, root: TargetRoot }`.
  It is a *domain* type, so it belongs in `codegg-core` and carries no transport.
- `TargetRoot`: an opaque, bounded, validated string wrapper. It exposes a string view and
  shape predicates only. It implements **no** `AsRef<Path>`, `Deref<Target = Path>` or
  conversion into `PathBuf`, and its constructor rejects a relative path, a NUL, control
  characters and an over-length value.
- `WorkspaceRecord` gains a target; the local arm keeps `canonical_root: PathBuf` so that
  existing code paths stay honest about what they hold.
- `ExecutionContext` gains a target, and the three resolve helpers become target-aware:
  the local arm behaves exactly as today, and the remote arm resolves by textual join plus a
  containment predicate against the target's own allowed roots, returning a target-scoped
  value rather than a `PathBuf`.

### Storage and migrations

- `migrate_v96`: add the target kind and the host reference to `workspace`, backfill every
  existing row as local, and replace the inline unique constraint with a unique index over
  (target kind, host reference, canonical root).
- SQLite cannot drop an inline `UNIQUE`; the migration must rebuild the table inside the
  existing transaction pattern (create, copy, drop, rename), preserving foreign keys and
  indexes. **This rebuild is the highest-risk step in the milestone** and is why §10 requires
  a populated-database migration test rather than a greenfield one.
- `STORAGE_LAYOUT_VERSION` becomes 96, and the existing version-assertion test is updated in
  the same change.

### Protocol and DTOs

- None in this milestone. The target reaches the frontend in R007 as an additive field. A
  protocol change here would be scope expansion.

### Runtime and concurrency

- Every construction site of `ExecutionContext` must choose a target explicitly; the
  compiler is the check that none was forgotten.
- `get_or_register` gains a sibling for the remote arm rather than a branch inside the local
  canonicalizer. The existing function keeps its name and its refusals.
- Concurrent registration of the same target resolves to one row: the unique index is the
  arbiter, and the losing caller re-reads and returns the existing id.

### Frontend or operator surface

- None. `/workspace` keeps rendering the local shape; the badge is R007.

### Security and authorization

- No new request variant exists at the end of this milestone, so no authorization descriptor
  changes. The remote arm must be unreachable from every authenticated request, and a test
  asserts that rather than assuming it.
- Host references are opaque identifiers; **no credential material** enters a domain type, a
  log line or a debug rendering.

### Documentation and static guards

- Rewrite `scripts/check_project_catalog_invariants.py`'s remote-locator assertion into its
  successor: the invariant is "a remote root is never coerced into a local path", so the guard
  must fail on any accessor or conversion, on either `Locator` or `TargetRoot`. Prove
  non-vacuity with `--self-test`.
- Update `architecture/workspace.md`, `architecture/storage-catalog.md`,
  `architecture/project_catalog.md` and `docs/tools.md`, all of which state the local-only
  rule today and would otherwise become false.
- Regenerate the storage catalog rather than hand-editing it.

## 7. Ordered work packages

### Work package A — The type boundary

Intent: make the illegal state unrepresentable before touching storage.

Required changes: `TargetRoot`, `WorkspaceTarget`, and their validation; unit tests for
the constructor's refusals.

Acceptance evidence: a unit test per rejection (relative, NUL, control character,
over-length); a source-level assertion in the guard that no conversion exists; and a test
asserting the type's public surface has no path accessor.

### Work package B — Storage and migration

Intent: persist the target without changing what any existing row means.

Required changes: the columns, the table rebuild, the unique index, the layout bump, the
version-assertion update.

Acceptance evidence: a migration test that opens a populated v95 database, migrates, and
asserts row count, ids, canonical roots, foreign keys and indexes are preserved; a second test
that a duplicate (kind, host, root) is refused and a duplicate root on two different hosts is
accepted.

### Work package C — Registry and execution context

Intent: thread the target through construction so the compiler finds every site.

Required changes: `WorkspaceRecord`, the remote sibling of `get_or_register`, the
target-aware resolvers, and every `ExecutionContext` construction site.

Acceptance evidence: the workspace test family green; a test proving the local resolvers are
behaviour-identical; a test proving the remote arm's resolver refuses an escape from its own
allowed roots.

### Work package D — Guard and documentation

Intent: leave the invariant enforceable after the activation.

Required changes: the guard rewrite, the catalog regeneration, the four documents.

Acceptance evidence: the guard passes on the tree, fails on an injected accessor, and
`--self-test` passes; the documents state the successor invariant in the same words the guard
enforces.

## 8. Failure, cancellation, restart, and contention semantics

- **Migration failure** leaves the recorded version at 95 and the original table intact,
  because the rebuild happens inside one transaction; a partial rebuild is a bug, not a
  recoverable state.
- **Crash mid-migration** is the same case: the next start retries from 95.
- **Concurrent registration** of the same target: one insert wins, the other re-reads and
  returns the same id. No caller observes a transient duplicate.
- **Restart**: a session bound to a target reloads with the same target; a target whose host
  reference no longer resolves is a typed refusal at resolve time, never a panic and never a
  fallback to a local interpretation.
- **No cancellation path is added in this milestone.** A remote resolve is synchronous text
  work; there is no deadline to honour yet.

## 9. Compatibility and migration

- Additive columns with a local default; every pre-existing row is a local workspace and
  behaves identically.
- The unique index preserves the local rule and narrows nothing else.
- An older binary opening a v96 database is refused by the existing layout guard rather than
  misreading it; that is established behaviour and is not changed here.
- No durable payload shape changes, so no serde compatibility work is required.

## 10. Required tests

### Focused unit tests

- `TargetRoot` constructor refusals and acceptances.
- `WorkspaceTarget` local/remote distinction; the remote arm exposes no path.

### Integration tests

- The workspace family: register, re-register, resolve, refuse.
- A remote target is unreachable from every existing request entry point.

### Restart and recovery tests

- Migrate a populated v95 database, reopen, and resolve an existing local workspace
  identically.
- Reopen a database holding a remote-target row and confirm the target survives.

### Contention tests

- Two concurrent registrations of the same target produce one row.
- Two hosts with the same path produce two rows.

### Security and negative tests

- A remote root containing a NUL, a control character, a relative path or an excessive length
  is refused before any storage write.
- The guard's injected-accessor case fails.

### Migration and compatibility tests

- Row, id, root, foreign-key and index preservation across v95 to v96.
- A duplicate local root is still refused after the rebuild.

## 11. Required verification commands

```bash
cargo test -p codegg-core --lib workspace
cargo test -p codegg-core
python3 scripts/check_project_catalog_invariants.py
python3 scripts/check_project_catalog_invariants.py --self-test
cargo fmt --all
./scripts/verify.sh quick
```

Run what is applicable to the final shape and record the exact commands in the closure; no
closure may cite a command it did not run.

## 12. Documentation updates

- `architecture/workspace.md` — target-scoped root; the local rule preserved.
- `architecture/storage-catalog.md` — regenerated with the new migration.
- `architecture/project_catalog.md` — the successor invariant for remote locators.
- `docs/tools.md` — the thirteen rooted families now say what they are rooted *in*.
- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` §12 status.

## 13. Acceptance criteria

1. A remote root cannot be converted into a `PathBuf` anywhere in the tree, and the guard
   fails when an accessor is added.
2. Every pre-existing local workspace resolves identically after migration, proven on a
   populated database.
3. Two workspaces on one host cannot share a path; two hosts may hold the same path.
4. A remote target cannot be created through any existing request entry point.
5. `scripts/verify.sh quick` passes, and no test was skipped to make it pass.

## 14. Stop conditions

Stop and report rather than improvise when:

- the `workspace` table rebuild cannot be done safely inside the migration framework, or
  would require a nullable root (both are ADR-0067 D4 territory);
- a `ExecutionContext` construction site cannot choose a target without inventing behaviour
  that belongs to R002 or R005;
- the guard's successor invariant cannot be expressed without weakening it;
- the change requires a DTO, protocol or frontend edit — that is R007 or R003, and doing it
  here enlarges scope;
- any existing local workspace would change its resolved root.

## 15. Closure evidence required

- The migration test output against a populated v95 database, with row and index counts.
- The guard's pass, its injected-failure output, and `--self-test`.
- The list of `ExecutionContext` construction sites and how each chose a target.
- The exact verification commands run, labelled local, with anything unrun named.
- A statement of what this milestone does **not** do: no SSH, no node, no user-visible change.

## 16. Handoff notes

- The table rebuild is the whole risk. Write the migration test first, against a database
  created by the v95 code path, and watch it fail before the migration exists.
- `codegg-core` must stay free of process, sandbox and transport concerns; a crate boundary
  check enforces it. If the target type starts needing an SSH detail, the design has drifted.
- `STORAGE_LAYOUT_VERSION` and the catalog are checked by a guard; they change together or
  the build fails.
- Do not add a second canonicalizer for local paths. The existing one is the guarantee.
